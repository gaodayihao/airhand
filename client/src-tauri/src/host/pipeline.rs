//! 编码管线（每个会话的每一路画面一个线程，见 `airhand_proto::session` 的"多屏"）：取最新帧 → 节流 → 在途控制 → 编码 → 发送。
//!
//! 低延迟的关键：
//! * 永远只编码**最新**的一帧，旧帧直接丢弃，不排队；
//! * 帧率按画面的时间戳节流（见 [`super::pace`]），处理花的时间不会累积成延迟；
//! * 在途（已发送未确认）字节受限，网络变慢时编码器等待而不是把数据堆进缓冲区；
//! * 码率按网络上的排队和带宽估计每帧调整（见 [`airhand_link::flow`]）；
//! * 每一帧参考哪一帧写进画面包头；控制端等不到帧时，编码器支持长期参考帧就从控制端有的那一帧恢复（参考帧失效），
//!   不支持就编关键帧（见 [`airhand_link::refs`]）。
//!
//! 画面停下来之后补画质：画面大面积变化（切换窗口、滚动）时，码率控制只能给这一帧分到大约一帧的码率，
//! 文字是糊的；采集只在画面变化时才有新帧，不补的话控制端就一直停在这一帧上。把最后一帧再编几次，
//! 编码器只需要补残差，几帧之内就接近原画（实测 VideoToolbox H.264、4 Mbps、2880×1800 缩到 1080p 的文字：
//! 42 dB → 58 dB，补的几帧一共约 40 KB）。编码器偶尔丢掉的帧（返回空）也靠这一步补发。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use airhand_link::flow::Flow;
use airhand_link::host::{Outbox, SendError};
use airhand_link::refs::Plan;
use airhand_proto::media::{self, VideoHeader};
use airhand_proto::session::{Codec, HostMsg, Notice, QualitySettings};
use bytes::Bytes;
use tokio::sync::mpsc;
use tracing::{info, warn};

use super::capture::{self, Frame, SlotWaker};
use super::cursor::{Reported, SharedCursor};
use super::encoder::{Encoder, LtrControl};
use super::pace::Pacer;

/// 画面停下来之后，同一帧最多再编这么多次
const REFINE_FRAMES: u8 = 8;
/// 画面静止这么久之后才开始补：画面还在连续变化（打字、播放）时不和新画面抢编码器
const REFINE_AFTER: Duration = Duration::from_millis(200);
/// 补的这一帧不到这么大，说明已经没什么可补的了
const REFINE_DONE_BYTES: usize = 512;
/// 关键帧之后快速补画质的最大帧数：让低延迟码控在低帧率下也能迅速排空 VBV、补齐文字残差
const KEY_REFINE_FRAMES: u8 = 6;
/// 关键帧之后补画质的间隔：比 `REFINE_AFTER` 短得多，又比 30 fps 的帧间隔（33 ms）长，
/// 低帧率（0~15 fps）时主动补帧，30~60 fps 滚动、动画时不和新画面抢编码器
const KEY_REFINE_INTERVAL: Duration = Duration::from_millis(45);

/// 补画质的状态
struct Refine {
    /// 画面停下来之后还要补几次
    left: u8,
    /// 关键帧之后快速补画质还剩几次
    key_left: u8,
    /// 连续多少帧小于 `REFINE_DONE_BYTES`
    small_streak: u8,
    /// 最早什么时候补
    due: Instant,
}

impl Refine {
    fn new() -> Self {
        Self {
            left: 0,
            key_left: 0,
            small_streak: 0,
            due: Instant::now(),
        }
    }

    fn clear(&mut self) {
        self.left = 0;
        self.key_left = 0;
        self.small_streak = 0;
    }

    fn pending(&self) -> bool {
        self.left > 0
    }

    fn is_due(&self, now: Instant) -> bool {
        self.left > 0 && now >= self.due
    }

    /// 编码一帧之前记账：新画面、关键帧之后从头开始补；补的帧本身只减次数
    fn before_encode(&mut self, started: Instant, fresh: bool, force: bool) {
        if force {
            self.key_left = KEY_REFINE_FRAMES;
            self.left = REFINE_FRAMES;
            self.small_streak = 0;
            self.due = started + KEY_REFINE_INTERVAL;
        } else if fresh {
            self.left = REFINE_FRAMES;
            self.small_streak = 0;
            if self.key_left > 0 {
                // 关键帧之后的快速收敛窗口：新画面也在推进码控
                self.key_left -= 1;
                self.due = started
                    + if self.key_left > 0 {
                        KEY_REFINE_INTERVAL
                    } else {
                        REFINE_AFTER
                    };
            } else {
                self.due = started + REFINE_AFTER;
            }
        } else {
            self.key_left = self.key_left.saturating_sub(1);
            self.left = self.left.saturating_sub(1);
            if self.key_left > 0 {
                self.due = started + KEY_REFINE_INTERVAL;
            }
        }
    }

    /// 连续 2 帧小于 `REFINE_DONE_BYTES` 才提前停止补画质，并跳过关键帧后前 2 帧，
    /// 避免大 IDR 后的 VBV 偿债小帧过早掐断补画质
    fn after_encode(&mut self, fresh: bool, force: bool, bytes: usize) {
        if fresh || force {
            return;
        }
        if self.key_left >= KEY_REFINE_FRAMES.saturating_sub(2) {
            self.small_streak = 0;
            return;
        }
        if bytes < REFINE_DONE_BYTES {
            self.small_streak = self.small_streak.saturating_add(1);
            if self.small_streak >= 2 {
                self.clear();
            }
        } else {
            self.small_streak = 0;
        }
    }
}

pub struct Pipeline {
    ctrl: Arc<Ctrl>,
    thread: Option<std::thread::JoinHandle<()>>,
}

struct Ctrl {
    settings: Mutex<QualitySettings>,
    settings_ver: AtomicU64,
    force_key: AtomicBool,
    /// 最近发出去的关键帧的序号（0：还没有）：控制端要的关键帧已经在路上了就不再编（见 [`Pipeline::request_keyframe`]）
    last_key: AtomicU32,
    stop: AtomicBool,
    /// 编码线程当前在等的那一路画面槽位：停止时唤醒它，不用等满 `wait_change` 的超时
    waker: Mutex<Option<SlotWaker>>,
    flow: Arc<Flow>,
    /// 会话的光标（整个会话一份，几路画面谁报的算数见 [`SharedCursor`]）
    cursor: Arc<Mutex<SharedCursor>>,
}

/// 一路画面的编码管线要的东西
pub struct Config {
    /// 第几路画面（写进画面包头和编码器信息）
    pub stream: u8,
    /// 看哪个显示器
    pub display: capture::Source,
    /// 这一路的画质（短边上限已经和这一路按显示的大小要的取了较严的）
    pub settings: QualitySettings,
    /// 这一路画面的发送队列
    pub video: mpsc::Sender<Bytes>,
    /// 控制消息（编码器、采集失败和光标状态走控制通道，光标图像走大块通道：形状图像有几十 KB，不能挡控制消息）
    pub out: Outbox,
    /// 这一路的在途控制和码率（会话一开始就建好，换显示器时接着用）
    pub flow: Arc<Flow>,
    pub cursor: Arc<Mutex<SharedCursor>>,
}

impl Pipeline {
    pub fn start(config: Config) -> Self {
        debug_assert!(!config.settings.video_paused);
        let Config {
            stream,
            display,
            settings,
            video,
            out,
            flow,
            cursor,
        } = config;
        let ctrl = Arc::new(Ctrl {
            settings: Mutex::new(settings),
            settings_ver: AtomicU64::new(0),
            force_key: AtomicBool::new(true),
            last_key: AtomicU32::new(0),
            stop: AtomicBool::new(false),
            waker: Mutex::new(None),
            flow,
            cursor,
        });
        let c = ctrl.clone();
        let thread = std::thread::Builder::new()
            .name(format!("airhand-encoder-{stream}"))
            .spawn(move || run(c, stream, display, video, out))
            .expect("spawn encoder");
        Self {
            ctrl,
            thread: Some(thread),
        }
    }

    pub fn update_settings(&self, s: QualitySettings) {
        debug_assert!(!s.video_paused);
        *self.ctrl.settings.lock().unwrap() = s;
        self.ctrl.settings_ver.fetch_add(1, Ordering::Release);
    }

    /// 要一个关键帧。`after`：控制端收到的最后一帧：在那之后已经发过关键帧（还在路上）就不再编。
    /// 解码出错、换路缺了帧、界面切回来各自会要，一个往返里的几次请求只编一个；`None`：一定要编
    pub fn request_keyframe(&self, after: Option<u32>) {
        let sent = self.ctrl.last_key.load(Ordering::Acquire);
        if let Some(after) = after
            && sent != 0
            && sent.wrapping_sub(after) as i32 > 0
        {
            return;
        }
        self.ctrl.force_key.store(true, Ordering::Release);
    }

    /// Join off the async worker before replacing a pipeline: old encoded frames
    /// must not interleave with the new encoder's keyframe.
    pub async fn stop(mut self) {
        self.ctrl.request_stop();
        if let Some(thread) = self.thread.take() {
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
    }

    /// 暂停或不再看这一路：先等编码线程退出（释放采集订阅），再清在途帧，
    /// 否则最后一帧可能在清空后才记账，触发确认超时。保留序号，恢复时新管线从关键帧开始。
    pub async fn suspend(slot: &mut Option<Self>) {
        if let Some(p) = slot.take() {
            let flow = p.ctrl.flow.clone();
            p.stop().await;
            flow.stopped();
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        self.ctrl.request_stop();
    }
}

impl Ctrl {
    fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.flow.wake();
        if let Some(w) = self.waker.lock().unwrap().as_ref() {
            w.wake();
        }
    }
}

// ───────────────────────────── 编码线程 ─────────────────────────────

fn send_cancellable(out: &mpsc::Sender<Bytes>, stop: &AtomicBool, mut bytes: Bytes) -> bool {
    loop {
        if stop.load(Ordering::Acquire) {
            return false;
        }
        match out.try_send(bytes) {
            Ok(()) => return true,
            Err(mpsc::error::TrySendError::Closed(_)) => return false,
            Err(mpsc::error::TrySendError::Full(b)) => {
                bytes = b;
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/// 发一条控制消息；控制通道排满了（网络跟不上）就等着，直到管线被停下
fn send_msg_cancellable(out: &Outbox, stop: &AtomicBool, msg: &HostMsg) -> bool {
    let msg = Outbox::encode(msg);
    loop {
        if stop.load(Ordering::Acquire) {
            return false;
        }
        match out.send_encoded(msg.clone()) {
            Ok(()) => return true,
            Err(SendError::Closed | SendError::TooLarge) => return false,
            Err(SendError::Full) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

/// 关掉编码器。卡住了的硬件编码器关掉时可能要等一会儿（这期间这一路画面停着）：太久的记一笔
fn drop_encoder(enc: &mut Option<Encoder>) {
    let started = Instant::now();
    *enc = None;
    let took = started.elapsed();
    if took > Duration::from_millis(500) {
        warn!(
            took_ms = took.as_millis() as u64,
            "closing the encoder took long"
        );
    }
}

/// 编码器移交给后台线程释放：Media Foundation 编码器的 `Shutdown` 常要 100~500 ms。
/// 只在编码线程已经不会再编码、发送任何帧之后才这样用
struct Deferred(Option<Encoder>, Option<Arc<Frame>>);

// 编码器只在释放时换了线程。硬件 MFT 是 MTA 里的自由线程对象（后台线程释放前也先进 MTA），
// 其余后端的编码器本来就能在线程之间移动
unsafe impl Send for Deferred {}

fn drop_encoder_async(enc: &mut Option<Encoder>, last_frame: &mut Option<Arc<Frame>>) {
    let Some(e) = enc.take() else { return };
    // 编码器可能引用着采集的 GPU 设备：最后一帧一起交给后台线程，保证先释放编码器再释放画面
    let deferred = Deferred(Some(e), last_frame.take());
    let _ = std::thread::Builder::new()
        .name("airhand-encoder-drop".into())
        .spawn(move || {
            #[cfg(windows)]
            unsafe {
                use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let mut deferred = deferred;
            let started = Instant::now();
            drop(deferred.0.take());
            drop(deferred.1.take());
            let took = started.elapsed();
            if took > Duration::from_millis(500) {
                warn!(
                    took_ms = took.as_millis() as u64,
                    "closing the encoder took long"
                );
            }
        });
}

#[derive(Default)]
struct EncoderFailures {
    hardware: u32,
    gpu: u32,
    // NVENC 直接调用失败不代表系统硬件编码器不可用。仅停用这一路采集的 RIV GPU。
    riv_source: Option<u64>,
}

impl EncoderFailures {
    fn allow_gpu(&self, codec: Codec, source: Option<u64>) -> bool {
        self.gpu < 2 && !(codec == Codec::Riv && source.is_some() && source == self.riv_source)
    }

    /// 只调整本次重建使用的设置。RIV 的 GPU 失败后尝试内存路径，
    /// 视频软编也失败时用无损会话，不能强行切换到未声明的普通 H.264。
    fn failed(
        &mut self,
        settings: &mut QualitySettings,
        codec: Codec,
        hardware: bool,
        gpu_source: Option<u64>,
    ) {
        if let Some(source) = gpu_source {
            if codec == Codec::Riv {
                self.riv_source = Some(source);
            } else {
                self.gpu += 1;
            }
        } else if hardware {
            self.hardware += 1;
        } else if codec == Codec::Riv {
            settings.riv_video_mask = 0;
        } else if codec == Codec::AV1High {
            settings.codec = Codec::H264;
        }
    }
}

fn run(
    ctrl: Arc<Ctrl>,
    stream: u8,
    screen: capture::Source,
    video: mpsc::Sender<Bytes>,
    out: Outbox,
) {
    capture::raise_priority();
    // 先读版本，避免恢复时紧跟着的画质更新落在读设置和读版本之间而被漏掉。
    let mut ver = ctrl.settings_ver.load(Ordering::Acquire);
    let mut settings = *ctrl.settings.lock().unwrap();
    // 控制端的游戏模式要光标画进画面：读带光标的那一路（见 capture 的"带光标的画面"）
    let mut draw = settings.draw_cursor;
    let mut sub = screen.subscribe(settings.fps, settings.max_short, draw);
    *ctrl.waker.lock().unwrap() = Some(sub.waker());
    let mut enc: Option<Encoder> = None;
    // 硬件编码器连续失败时改用软件编码；GPU 零拷贝连续失败时硬件编码器改用内存里的画面
    let mut failures = EncoderFailures::default();
    let (mut frame_seq, mut cursor_seq, mut shape_seq) = (0u64, 0u64, 0u64);
    // 光标有变化还没发出去（大块通道的队列满了）：下一轮再发最新的
    let mut cursor_pending = false;
    let mut last_frame: Option<Arc<Frame>> = None;
    let mut pacer = Pacer::new(settings.fps);
    // 码率估计属于会话（换显示器重建管线时接着用），画质设置里的码率是上限
    ctrl.flow
        .set_target(settings.bitrate_kbps, settings.adaptive);
    let mut reported_error: Option<String> = None;
    // 补画质：还要补几次、最早什么时候补
    let mut refine = Refine::new();
    info!(
        stream,
        screen = sub.index(),
        ?settings,
        "encoding pipeline started"
    );

    // 控制通道的队列满了（网络跟不上）就等着，直到管线被停下
    let send = |msg: &HostMsg| send_msg_cancellable(&out, &ctrl.stop, msg);
    let notice = |n: Notice| send(&HostMsg::Notice(Some(n)));

    'main: while !ctrl.stop.load(Ordering::Acquire) {
        let v = ctrl.settings_ver.load(Ordering::Acquire);
        if v != ver {
            ver = v;
            let prev_short = settings.max_short;
            settings = *ctrl.settings.lock().unwrap();
            if settings.codec != Codec::Riv {
                failures.riv_source = None;
            }
            // 只有 macOS 在采集时缩放，其余平台改分辨率不用换采集
            let resized = cfg!(target_os = "macos") && settings.max_short != prev_short;
            if resized || settings.draw_cursor != draw {
                // 换一路采集：旧的画面不再用，等新的一路的第一帧（采集一开始就会给）；光标状态重新发。
                // 只是要不要光标变了：画面只差一个光标，接着编增量帧，不用关键帧
                info!(
                    max_short = settings.max_short,
                    draw = settings.draw_cursor,
                    "switching the capture"
                );
                if resized {
                    ctrl.force_key.store(true, Ordering::Release);
                }
                draw = settings.draw_cursor;
                sub = screen.subscribe(settings.fps, settings.max_short, draw);
                *ctrl.waker.lock().unwrap() = Some(sub.waker());
                (frame_seq, cursor_seq, shape_seq) = (0, 0, 0);
                last_frame = None;
                refine.clear();
            }
            sub.set_fps(settings.fps);
            pacer.set_fps(settings.fps);
            ctrl.flow
                .set_target(settings.bitrate_kbps, settings.adaptive);
            if let Some(e) = &mut enc {
                e.set_bitrate(ctrl.flow.bitrate_kbps());
                // 需要重建编码器（例如换了编码格式）：用上一帧马上重建，画面静止时也立即生效，
                // 控制端也能马上收到新的 HostMsg::Encoder（界面上显示的是实际在用的格式）
                if let Some(f) = &last_frame
                    && !e.compatible(f, &settings)
                {
                    ctrl.force_key.store(true, Ordering::Release);
                }
            }
            info!(?settings, "quality settings updated");
        }

        let wait = if refine.pending() {
            refine
                .due
                .saturating_duration_since(Instant::now())
                .clamp(Duration::from_millis(1), Duration::from_millis(40))
        } else {
            Duration::from_millis(40)
        };
        let slot = sub.slot();
        let (fs, cs) = slot.wait_change_or_stop(frame_seq, cursor_seq, wait, draw, &ctrl.stop);

        // 光标变化：可见性和形状引用走控制通道（只留最新值）；控制端还没有的形状（动画光标第一次转到的帧）
        // 先把图像排进大块通道，和剪贴板共用：队列满了不等，下一轮再发最新形状（见 CursorCache）。
        // 同时看好几个显示器时只听光标所在的那一路（见 SharedCursor）
        if cs > cursor_seq {
            cursor_seq = cs;
            cursor_pending = true;
        }
        if cursor_pending {
            let c = slot.cursor();
            let shape = match &c.shape {
                Some(s) if c.shape_seq > shape_seq => Some(s.as_ref()),
                _ => None,
            };
            let reported =
                ctrl.cursor
                    .lock()
                    .unwrap()
                    .report(stream, c.here, &out, c.visibility, shape);
            match reported {
                Ok(Reported::Sent) => {
                    shape_seq = c.shape_seq;
                    cursor_pending = false;
                }
                // 不归这一路管：之后归它管的时候形状要重发一遍（别的一路可能换过形状）
                Ok(Reported::Ignored) => {
                    shape_seq = 0;
                    cursor_pending = false;
                }
                Err(e) => {
                    // 没发出去的图像由 CursorCache 忘掉；可见性已经独立发送。
                    if matches!(e, SendError::Closed | SendError::TooLarge) {
                        break;
                    }
                }
            }
        }

        let force = ctrl.force_key.load(Ordering::Acquire);
        if fs <= frame_seq {
            if let Some(err) = slot.error()
                && reported_error.as_ref() != Some(&err)
            {
                if !notice(Notice::CaptureFailed {
                    detail: err.clone(),
                }) {
                    break;
                }
                reported_error = Some(err);
            }
            // 画面静止但控制端需要关键帧（例如解码器重置）、等不到帧了要恢复，或者该补画质了：重新编码上一帧
            let refining = refine.is_due(Instant::now());
            let recover = ctrl.flow.recovering();
            if !((force || refining || recover) && last_frame.is_some()) {
                continue;
            }
        } else if reported_error.take().is_some() {
            // 报告过采集失败，现在又有新画面了：让控制端撤下提示
            if !notice(Notice::CaptureRecovered) {
                break;
            }
        }

        // 帧率节流：按画面的时间戳排时间线（见 pace），不按上一帧编完的时刻
        let wait = pacer.wait(Instant::now());
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
        // 在途控制：网络跟不上时在这里等待（期间新的画面会覆盖旧画面，不会排队）
        while !ctrl
            .flow
            .wait_window(settings.fps, &ctrl.stop, Duration::from_millis(50))
        {
            if ctrl.stop.load(Ordering::Acquire) {
                break 'main;
            }
        }
        // 取等待期间到达的最新一帧；没有的话重新编码上一帧（关键帧、补画质）
        let (frame, fresh) = match slot.try_newer(frame_seq, draw) {
            Some((s, f)) => {
                frame_seq = s;
                (f, true)
            }
            None => match &last_frame {
                Some(f) => (f.clone(), false),
                None => continue,
            },
        };
        let started = Instant::now();
        pacer.done(if fresh { frame.captured } else { started });

        let mut force = ctrl.force_key.swap(false, Ordering::AcqRel);
        if !enc
            .as_ref()
            .is_some_and(|e| e.compatible(&frame, &settings))
        {
            drop_encoder(&mut enc);
            match Encoder::new(
                &frame,
                &settings,
                ctrl.flow.bitrate_kbps(),
                failures.hardware < 3,
                failures.allow_gpu(settings.codec, frame.gpu.as_ref().map(|g| g.source())),
            ) {
                Ok(e) => {
                    let mut info = e.info().clone();
                    info.stream = stream;
                    if !send(&HostMsg::Encoder(info)) {
                        break;
                    }
                    enc = Some(e);
                    force = true;
                }
                Err(e) => {
                    warn!("can't create the encoder: {e:#}");
                    ctrl.force_key.store(true, Ordering::Release);
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
            }
        }
        let e = enc.as_mut().unwrap();
        // 不自适应时就是画质设置里的码率；编码器自己会跳过没变的
        e.set_bitrate(ctrl.flow.bitrate_kbps());
        // 参考帧：控制端等不到帧时从它有的长期参考帧恢复（做不到就编关键帧），平时隔一阵标一个长期参考帧
        let plan = ctrl.flow.plan(e.ltr_slots());
        force |= plan.key;
        let plan = if force {
            Plan {
                key: true,
                ..Plan::default()
            }
        } else {
            if plan.mark.is_some() || plan.recover.is_some() {
                e.set_ltr(LtrControl {
                    mark: plan.mark,
                    recover: plan.recover,
                });
            }
            plan
        };

        refine.before_encode(started, fresh, force);
        if fresh || force {
            // RIV 只试一次无损回填，失败时保留视频，不反复提交相同的画面。
            if e.info().codec == Codec::Riv {
                refine.key_left = 0;
                refine.left = 1;
                refine.due = started + REFINE_AFTER;
            }
        } else if !e.request_refinement() {
            refine.clear();
            continue;
        }
        match e.encode(&frame, force) {
            Ok(Some(ef)) => {
                if ctrl.stop.load(Ordering::Acquire) {
                    break;
                }
                let size = media::HEADER_LEN + ef.data.len();
                if size > media::MAX_VIDEO_PACKET {
                    notice(Notice::CaptureFailed {
                        detail: "encoded frame exceeds the video budget".into(),
                    });
                    break;
                }
                while !ctrl
                    .flow
                    .wait_room(size, &ctrl.stop, Duration::from_millis(50))
                {
                    if ctrl.stop.load(Ordering::Acquire) {
                        break 'main;
                    }
                }
                let (seq, reference) = ctrl.flow.sent_frame(size, ef.key, plan, ef.ltr);
                if ef.key {
                    ctrl.last_key.store(seq, Ordering::Release);
                }
                let info = e.info();
                let len = ef.data.len();
                refine.after_encode(fresh, force, len);
                let header = VideoHeader {
                    seq,
                    stream,
                    key: ef.key,
                    codec: info.codec,
                    width: info.width as u16,
                    height: info.height as u16,
                    // 重新编码的上一帧就是现在的画面（画面一直没变），采集时间记为现在：
                    // 控制端按采集时间做音画同步，用旧的时间会以为这一帧严重滞后，让声音跟着多等
                    capture_us: super::clock::us(if fresh { frame.captured } else { started }),
                    reference,
                };
                let packet = Bytes::from(media::frame(&header.encode(), &[&ef.data]));
                if !send_cancellable(&video, &ctrl.stop, packet) {
                    ctrl.flow.discard(seq);
                    break;
                }
            }
            Ok(None) => {
                if force {
                    ctrl.force_key.store(true, Ordering::Release);
                }
            }
            Err(err) => {
                warn!(
                    gpu = e.uses_gpu(),
                    "encoding failed, recreating the encoder: {err:#}"
                );
                failures.failed(
                    &mut settings,
                    e.info().codec,
                    e.info().hardware,
                    frame
                        .gpu
                        .as_ref()
                        .filter(|_| e.uses_gpu())
                        .map(|g| g.source()),
                );
                drop_encoder(&mut enc);
                ctrl.force_key.store(true, Ordering::Release);
            }
        }
        last_frame = Some(frame);
    }
    // 编码循环已经退出，不会再发任何帧：编码器放到后台线程慢慢关，不挡着切换显示器
    drop_encoder_async(&mut enc, &mut last_frame);
    *ctrl.waker.lock().unwrap() = None;
    info!(stream, screen = sub.index(), "encoding pipeline stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 关键帧之后即使画面只有 5 fps（每 200 ms 一帧新画面），也按 KEY_REFINE_INTERVAL 补画质
    #[test]
    fn keyframe_refines_quickly_at_low_frame_rate() {
        let t0 = Instant::now();
        let mut r = Refine::new();
        r.before_encode(t0, true, true);
        assert_eq!((r.left, r.key_left), (REFINE_FRAMES, KEY_REFINE_FRAMES));
        assert!(!r.is_due(t0));
        assert!(r.is_due(t0 + KEY_REFINE_INTERVAL));
        // 补画质的帧一直补满收敛窗口，期间间隔都是 KEY_REFINE_INTERVAL
        let mut now = t0;
        for _ in 0..KEY_REFINE_FRAMES {
            now += KEY_REFINE_INTERVAL;
            assert!(r.is_due(now));
            r.before_encode(now, false, false);
        }
        assert_eq!(r.key_left, 0);
        // 5 fps 的新画面（200 ms 间隔）不会把快速收敛饿死：窗口里的新画面也推进计数
        let mut r = Refine::new();
        r.before_encode(t0, true, true);
        let fresh_at = t0 + Duration::from_millis(200);
        r.before_encode(fresh_at, true, false);
        assert_eq!(r.key_left, KEY_REFINE_FRAMES - 1);
        assert_eq!(r.due, fresh_at + KEY_REFINE_INTERVAL);
        // 窗口用完之后回到常规的静止补画质
        r.key_left = 1;
        r.before_encode(fresh_at, true, false);
        assert_eq!(r.key_left, 0);
        assert_eq!(r.due, fresh_at + REFINE_AFTER);
        r.before_encode(fresh_at, true, false);
        assert_eq!(r.due, fresh_at + REFINE_AFTER);
    }

    /// 关键帧后前 2 帧不因字节少提前终止，之后需连续 2 帧小于 REFINE_DONE_BYTES 才停止
    #[test]
    fn refine_requires_two_small_frames_and_skips_early_key_refine() {
        let t0 = Instant::now();
        let mut r = Refine::new();
        r.before_encode(t0, true, true);
        r.after_encode(true, true, 100);
        // 第 1、2 帧快速补画质：即使极小（VBV 偿债帧）也不累计、不终止
        for i in 1..=2u64 {
            let t = t0 + KEY_REFINE_INTERVAL * i as u32;
            r.before_encode(t, false, false);
            r.after_encode(false, false, 100);
            assert!(r.pending());
            assert_eq!(r.small_streak, 0);
        }
        // 第 3 帧小帧：累计为 1，不停止
        r.before_encode(t0 + KEY_REFINE_INTERVAL * 3, false, false);
        r.after_encode(false, false, 100);
        assert!(r.pending());
        assert_eq!(r.small_streak, 1);
        // 中间出现大帧：清零连续计数
        r.before_encode(t0 + KEY_REFINE_INTERVAL * 4, false, false);
        r.after_encode(false, false, 2000);
        assert!(r.pending());
        assert_eq!(r.small_streak, 0);
        // 连续 2 个小帧：停止补画质
        r.before_encode(t0 + KEY_REFINE_INTERVAL * 5, false, false);
        r.after_encode(false, false, 100);
        assert!(r.pending());
        r.before_encode(t0 + KEY_REFINE_INTERVAL * 6, false, false);
        r.after_encode(false, false, 100);
        assert!(!r.pending());
    }

    #[test]
    fn riv_gpu_failure_only_disables_the_failed_source() {
        let mut failures = EncoderFailures::default();
        let mut settings = QualitySettings {
            codec: Codec::Riv,
            riv_video_mask: riv_hybrid::VideoSet::ALL.bits(),
            ..Default::default()
        };
        failures.failed(&mut settings, Codec::Riv, true, Some(12));
        assert_eq!(settings.riv_video_mask, riv_hybrid::VideoSet::ALL.bits());
        assert!(!failures.allow_gpu(Codec::Riv, Some(12)));
        assert!(failures.allow_gpu(Codec::Riv, Some(13)));
        assert!(failures.allow_gpu(Codec::AV1, Some(12)));
        failures.failed(&mut settings, Codec::Riv, false, None);
        assert_eq!((settings.codec, settings.riv_video_mask), (Codec::Riv, 0));
        assert_eq!((failures.hardware, failures.gpu), (0, 0));
    }

    #[test]
    fn stopping_encoder_interrupts_a_full_output_queue() {
        let (tx, _rx) = mpsc::channel(1);
        tx.try_send(Bytes::from_static(b"old")).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread =
            std::thread::spawn(move || send_cancellable(&tx, &flag, Bytes::from_static(b"new")));
        stop.store(true, Ordering::Release);
        assert!(!thread.join().unwrap());
    }

    /// 控制通道排满了：编码线程等着，直到有空位或者管线被停下；写任务不在了就不等了
    #[test]
    fn control_messages_wait_for_room_or_stop() {
        use airhand_link::host::queue;
        use airhand_proto::session::Notice;
        let (out, mut control, _bulk) = queue::channel();
        let n = HostMsg::Notice(Some(Notice::NoDisplays));
        while out.send(&n).is_ok() {}
        let stop = Arc::new(AtomicBool::new(false));
        let (o, s) = (out.clone(), stop.clone());
        let waiting = std::thread::spawn(move || send_msg_cancellable(&o, &s, &n));
        std::thread::sleep(Duration::from_millis(30));
        assert!(!waiting.is_finished());
        // 写任务发走了一条：放进去了
        assert!(control.try_recv().is_some());
        assert!(waiting.join().unwrap());

        let n = HostMsg::Notice(Some(Notice::NoDisplays));
        let (o, s) = (out.clone(), stop.clone());
        let waiting = std::thread::spawn(move || send_msg_cancellable(&o, &s, &n));
        std::thread::sleep(Duration::from_millis(30));
        stop.store(true, Ordering::Release);
        assert!(!waiting.join().unwrap());

        drop(control);
        stop.store(false, Ordering::Release);
        assert!(!send_msg_cancellable(&out, &stop, &HostMsg::Notice(None)));
    }
}
