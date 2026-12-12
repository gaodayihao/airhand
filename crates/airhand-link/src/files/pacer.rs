//! 文件背景流动态让路限速器（LEDBAT 双向低延迟版）。
//!
//! 同时结合上层视频/输入活动状态与底层 QUIC 连接 RTT 排队探测（[`ConnRttTracker`]）：
//! - 非交互会话（无画面 `FileSession` / `TerminalSession`，`interactive_session = false`）或用户选择 `Unlimited` 时零延迟全速直通；
//! - 交互式控屏会话（`interactive_session = true`）下全程平滑限速整形，杜绝从空闲状态突写打爆路由器/中转缓冲区：
//!   - 初始平稳起步（`1 MiB/s`），单次突发上限 `64 KiB`（1 帧）；
//!   - 上层排队 > `10 ms` 或 QUIC RTT 抖动 > `12 ms` 时，画面活跃期或严重拥塞（> `25 ms`）立即乘性减半（`× 0.5`，常规保底 `128 KiB/s`，严重拥塞保底 `64 KiB/s`），静止期连续两次轻微高排队后温和降速（`× 0.7`）；
//!   - 画面/鼠标静止切回活跃瞬间立即收敛到 `<= 1.5 MiB/s` 让出优先级；
//!   - 画面/输入活跃期上限锁定在 `16 MiB/s`；静止期平滑爬坡至 `100 MiB/s`，始终受排队反馈约束；
//! - 固定档位（`2M / 5M / 10M`）使用令牌桶平滑整形。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use airhand_proto::fs::FileRateLimit;

use crate::flow::WindowMin;
use crate::paths::Paths;

/// 上层视频/控制流排队让路阈值（毫秒，远低于视频 `QUEUE_HIGH_MS = 30.0`）
const TARGET_VIDEO_QUEUE_MS: f64 = 10.0;
/// 上层视频/控制流恢复探测阈值（毫秒）
const LOW_VIDEO_QUEUE_MS: f64 = 5.0;
/// 底层 QUIC RTT 排队让路阈值（毫秒）
const TARGET_QUIC_QUEUE_MS: f64 = 12.0;
/// 底层 QUIC RTT 恢复探测阈值（毫秒）
const LOW_QUIC_QUEUE_MS: f64 = 6.0;
/// 严重拥塞阈值（毫秒）：单次即降速并允许下探到更低保底
const SEVERE_QUEUE_MS: f64 = 25.0;
/// 画面静止期过滤偶发无线抖动所需的连续高排队探测次数
const STANDING: u8 = 2;
/// 常规自动让路保底速率（128 KiB/s）
const MIN_AUTO_RATE_BPS: f64 = 128.0 * 1024.0;
/// 严重拥塞自动让路保底速率（64 KiB/s，约 1 帧/秒，远低于流超时）
const SEVERE_MIN_AUTO_RATE_BPS: f64 = 64.0 * 1024.0;
/// 交互式控屏会话下的平稳初始上限（1 MiB/s）
const INITIAL_INTERACTIVE_RATE_BPS: f64 = 1.0 * 1024.0 * 1024.0;
/// 画面或鼠标由静转动时的唤醒上限（1.5 MiB/s）
const ACTIVE_WAKE_CAP_BPS: f64 = 1.5 * 1024.0 * 1024.0;
/// 画面或鼠标活跃期间的最高允许文件速率（16 MiB/s）
const MAX_ACTIVE_VIDEO_RATE_BPS: f64 = 16.0 * 1024.0 * 1024.0;
/// 画面静止期平滑爬坡上限（100 MiB/s）
const MAX_AUTO_CAP_BPS: f64 = 100.0 * 1024.0 * 1024.0;
/// 画面活跃期加性恢复步长（+128 KiB/s / 100ms）
const ADDITIVE_ACTIVE_BPS: f64 = 128.0 * 1024.0;
/// 画面静止期加性恢复步长（+1 MiB/s / 100ms）
const ADDITIVE_IDLE_BPS: f64 = 1024.0 * 1024.0;
/// 采样间隔（100 ms）
const PROBE_INTERVAL: Duration = Duration::from_millis(100);
/// 令牌桶最大突发容量（64 KiB = 1 个分块，彻底消除突发排满队列）
const BURST_CAP: f64 = 64.0 * 1024.0;

/// 会话视频/输入活跃度与排队观测快照
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlowSnapshot {
    /// 是否是交互式控屏会话（`false` 表示无画面文件会话 / 终端会话）
    pub interactive_session: bool,
    /// 最近 500 ms 内是否有画面发送/接收或键鼠输入活动
    pub video_active: bool,
    /// 上层观测到的单向排队延迟（毫秒）
    pub max_queue_ms: f64,
}

impl FlowSnapshot {
    pub const fn inactive() -> Self {
        Self {
            interactive_session: false,
            video_active: false,
            max_queue_ms: 0.0,
        }
    }
}

/// 零额外报文的排队观测回调
pub type FlowProbe = Arc<dyn Fn() -> FlowSnapshot + Send + Sync>;

#[derive(Default)]
struct ConnRttTracker {
    conn_id: Option<usize>,
    min_rtt_ms: WindowMin,
}

impl ConnRttTracker {
    fn sample(&mut self, paths: &Option<Paths>, now: Instant) -> f64 {
        let Some(paths) = paths else {
            return 0.0;
        };
        let conn = paths.direct().unwrap_or_else(|| paths.relay().clone());
        let id = conn.stable_id();
        if self.conn_id != Some(id) {
            self.conn_id = Some(id);
            self.min_rtt_ms = WindowMin::default();
        }
        let cur_ms = conn.rtt().as_secs_f64() * 1000.0;
        self.min_rtt_ms.push(cur_ms, now);
        let base_ms = self.min_rtt_ms.get().unwrap_or(cur_ms);
        (cur_ms - base_ms).max(0.0)
    }
}

struct PacerState {
    limit: FileRateLimit,
    auto_rate_bps: Option<f64>,
    was_video_active: bool,
    high_queue_streak: u8,
    tokens: f64,
    last_refill: Instant,
    last_probe: Option<Instant>,
    probe: Option<FlowProbe>,
    paths: Option<Paths>,
    rtt: ConnRttTracker,
}

/// 背景文件发送流限速器（线程安全，供 `Files` 内部所有发送任务共享）
pub struct FilePacer {
    state: Mutex<PacerState>,
    interactive: AtomicBool,
}

impl Default for FilePacer {
    fn default() -> Self {
        Self::new(FileRateLimit::Auto)
    }
}

impl FilePacer {
    pub fn new(limit: FileRateLimit) -> Self {
        let now = Instant::now();
        Self {
            state: Mutex::new(PacerState {
                limit,
                auto_rate_bps: None,
                was_video_active: false,
                high_queue_streak: 0,
                tokens: BURST_CAP,
                last_refill: now,
                last_probe: None,
                probe: None,
                paths: None,
                rtt: ConnRttTracker::default(),
            }),
            interactive: AtomicBool::new(false),
        }
    }

    pub fn set_paths(&self, paths: Paths) {
        let mut st = self.state.lock().unwrap();
        st.paths = Some(paths);
        st.rtt = ConnRttTracker::default();
    }

    pub fn set_probe(&self, probe: FlowProbe) {
        let initial = probe();
        self.interactive
            .store(initial.interactive_session, Ordering::Relaxed);
        let mut st = self.state.lock().unwrap();
        st.probe = Some(probe);
        st.last_probe = None;
        st.high_queue_streak = 0;
        if initial.interactive_session && st.limit == FileRateLimit::Auto {
            st.auto_rate_bps = Some(INITIAL_INTERACTIVE_RATE_BPS);
        }
    }

    pub fn is_interactive(&self) -> bool {
        self.interactive.load(Ordering::Relaxed)
    }

    pub fn set_limit(&self, limit: FileRateLimit) {
        let mut st = self.state.lock().unwrap();
        st.limit = limit;
        if limit != FileRateLimit::Auto {
            st.auto_rate_bps = None;
        }
        st.tokens = st.tokens.min(BURST_CAP);
        st.last_refill = Instant::now();
        st.last_probe = None;
        st.high_queue_streak = 0;
    }

    pub fn limit(&self) -> FileRateLimit {
        self.state.lock().unwrap().limit
    }

    /// 在发送 `bytes` 字节前获取发送许可；返回需要等待时异步让出时间片
    pub async fn acquire(&self, bytes: usize) {
        let wait = self.step(Instant::now(), bytes);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    fn step(&self, now: Instant, bytes: usize) -> Duration {
        let mut st = self.state.lock().unwrap();
        let target_bps = match st.limit {
            FileRateLimit::Unlimited => {
                st.auto_rate_bps = None;
                return Duration::ZERO;
            }
            FileRateLimit::Limit2M => Some(2.0 * 1024.0 * 1024.0),
            FileRateLimit::Limit5M => Some(5.0 * 1024.0 * 1024.0),
            FileRateLimit::Limit10M => Some(10.0 * 1024.0 * 1024.0),
            FileRateLimit::Auto | FileRateLimit::Unknown(_) => {
                let due = st
                    .last_probe
                    .is_none_or(|t| now.saturating_duration_since(t) >= PROBE_INTERVAL);
                if due {
                    st.last_probe = Some(now);
                    if let Some(probe) = st.probe.clone() {
                        let snap = probe();
                        self.interactive
                            .store(snap.interactive_session, Ordering::Relaxed);
                        if !snap.interactive_session {
                            st.auto_rate_bps = None;
                            st.was_video_active = false;
                            st.high_queue_streak = 0;
                        } else {
                            let paths = st.paths.clone();
                            let quic_q = st.rtt.sample(&paths, now);
                            let high = snap.max_queue_ms > TARGET_VIDEO_QUEUE_MS
                                || quic_q > TARGET_QUIC_QUEUE_MS;
                            let severe =
                                snap.max_queue_ms > SEVERE_QUEUE_MS || quic_q > SEVERE_QUEUE_MS;
                            let low = snap.max_queue_ms < LOW_VIDEO_QUEUE_MS
                                && quic_q < LOW_QUIC_QUEUE_MS;

                            let mut cur = st.auto_rate_bps.unwrap_or(INITIAL_INTERACTIVE_RATE_BPS);
                            if snap.video_active && !st.was_video_active {
                                // 画面/键鼠由静转动：温和回落至唤醒上限，避免高带宽残留堵住新帧与鼠标
                                cur = cur.min(ACTIVE_WAKE_CAP_BPS);
                            }
                            st.was_video_active = snap.video_active;

                            let next = if high {
                                st.high_queue_streak = st.high_queue_streak.saturating_add(1);
                                if snap.video_active || severe || st.high_queue_streak >= STANDING {
                                    let floor = if severe {
                                        SEVERE_MIN_AUTO_RATE_BPS
                                    } else {
                                        MIN_AUTO_RATE_BPS
                                    };
                                    let factor = if severe || snap.video_active { 0.5 } else { 0.7 };
                                    (cur * factor).max(floor)
                                } else {
                                    cur
                                }
                            } else {
                                st.high_queue_streak = 0;
                                if low {
                                    if snap.video_active {
                                        (cur + ADDITIVE_ACTIVE_BPS).min(MAX_ACTIVE_VIDEO_RATE_BPS)
                                    } else {
                                        (cur + ADDITIVE_IDLE_BPS).min(MAX_AUTO_CAP_BPS)
                                    }
                                } else if snap.video_active {
                                    cur.min(MAX_ACTIVE_VIDEO_RATE_BPS)
                                } else {
                                    cur
                                }
                            };
                            st.auto_rate_bps = Some(next);
                        }
                    } else {
                        self.interactive.store(false, Ordering::Relaxed);
                        st.auto_rate_bps = None;
                        st.high_queue_streak = 0;
                    }
                }
                st.auto_rate_bps
            }
        };

        let Some(rate_bps) = target_bps else {
            st.last_refill = now;
            st.tokens = BURST_CAP;
            return Duration::ZERO;
        };

        let elapsed = now.saturating_duration_since(st.last_refill).as_secs_f64();
        st.last_refill = now;
        st.tokens = (st.tokens + elapsed * rate_bps).min(BURST_CAP);
        st.tokens -= bytes as f64;
        if st.tokens < 0.0 {
            Duration::from_secs_f64((-st.tokens) / rate_bps)
        } else {
            Duration::ZERO
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn auto_backs_off_under_high_queue_and_ramps_smoothly_when_idle() {
        let pacer = FilePacer::new(FileRateLimit::Auto);
        let interactive = Arc::new(AtomicBool::new(true));
        let active = Arc::new(AtomicBool::new(true));
        let queue_ms = Arc::new(Mutex::new(15.0_f64));
        {
            let interactive = interactive.clone();
            let active = active.clone();
            let queue_ms = queue_ms.clone();
            pacer.set_probe(Arc::new(move || FlowSnapshot {
                interactive_session: interactive.load(Ordering::Relaxed),
                video_active: active.load(Ordering::Relaxed),
                max_queue_ms: *queue_ms.lock().unwrap(),
            }));
        }
        assert!(pacer.is_interactive());

        let t0 = Instant::now();
        // 画面活跃期遇到高排队（15 ms > 10 ms）：立即乘以 0.5 降速（从 1 MiB/s 降至 512 KiB/s）
        let _ = pacer.step(t0, 64 * 1024);
        let r0 = pacer.state.lock().unwrap().auto_rate_bps.unwrap();
        assert!((r0 - INITIAL_INTERACTIVE_RATE_BPS * 0.5).abs() < 1.0);

        // 持续高排队（非严重拥塞 <= 25 ms）：降至常规保底 128 KiB/s
        let mut t = t0;
        for _ in 0..10 {
            t += Duration::from_millis(110);
            let _ = pacer.step(t, 64 * 1024);
        }
        let r_floor = pacer.state.lock().unwrap().auto_rate_bps.unwrap();
        assert!((r_floor - MIN_AUTO_RATE_BPS).abs() < 1.0);

        // 严重拥塞（> 25 ms）：下探到 64 KiB/s 保底
        *queue_ms.lock().unwrap() = 30.0;
        for _ in 0..5 {
            t += Duration::from_millis(110);
            let _ = pacer.step(t, 64 * 1024);
        }
        let r_severe = pacer.state.lock().unwrap().auto_rate_bps.unwrap();
        assert!((r_severe - SEVERE_MIN_AUTO_RATE_BPS).abs() < 1.0);
        // 保底速率下连续发送 64 KiB + 64 KiB 后应产生等待
        let w = pacer.step(t, 64 * 1024);
        assert!(w > Duration::ZERO);

        // 排队回落到 < 5 ms：画面活跃期加性恢复 (+128 KiB/s)
        *queue_ms.lock().unwrap() = 3.0;
        t += Duration::from_millis(110);
        let _ = pacer.step(t, 64 * 1024);
        let r_up = pacer.state.lock().unwrap().auto_rate_bps.unwrap();
        assert!((r_up - (SEVERE_MIN_AUTO_RATE_BPS + ADDITIVE_ACTIVE_BPS)).abs() < 1.0);

        // 画面静止（video_active = false）：平滑爬坡（+1 MiB/s / 100ms）
        active.store(false, Ordering::Relaxed);
        for _ in 0..10 {
            t += Duration::from_millis(110);
            let _ = pacer.step(t, 64 * 1024);
        }
        let r_idle = pacer.state.lock().unwrap().auto_rate_bps.unwrap();
        assert!(r_idle > ACTIVE_WAKE_CAP_BPS);

        // 画面静止期单次轻微高排队（<= 25 ms）仅累计 streak，连续第二次才乘 0.7 降速
        *queue_ms.lock().unwrap() = 15.0;
        t += Duration::from_millis(110);
        let _ = pacer.step(t, 64 * 1024);
        let r_idle_hold = pacer.state.lock().unwrap().auto_rate_bps.unwrap();
        assert!((r_idle_hold - r_idle).abs() < 1.0);
        t += Duration::from_millis(110);
        let _ = pacer.step(t, 64 * 1024);
        let r_idle_drop = pacer.state.lock().unwrap().auto_rate_bps.unwrap();
        assert!((r_idle_drop - r_idle * 0.7).abs() < 1.0);

        // 画面突然再次活跃：立即收敛回 ACTIVE_WAKE_CAP_BPS（并在低排队下加性恢复）
        *queue_ms.lock().unwrap() = 3.0;
        active.store(true, Ordering::Relaxed);
        t += Duration::from_millis(110);
        let _ = pacer.step(t, 64 * 1024);
        let r_wake = pacer.state.lock().unwrap().auto_rate_bps.unwrap();
        assert!((r_wake - (ACTIVE_WAKE_CAP_BPS + ADDITIVE_ACTIVE_BPS)).abs() < 1.0);

        // 非交互式会话（无画面 FileSession）：零延迟直通
        interactive.store(false, Ordering::Relaxed);
        t += Duration::from_millis(110);
        let w_headless = pacer.step(t, 64 * 1024);
        assert_eq!(w_headless, Duration::ZERO);
        assert!(pacer.state.lock().unwrap().auto_rate_bps.is_none());
    }

    #[test]
    fn fixed_limits_and_unlimited_behave_as_expected() {
        let pacer = FilePacer::new(FileRateLimit::Limit2M);
        let t0 = Instant::now();
        // 突发额度 64 KiB，第一次 64 KiB 放行，第二次需要等待约 31.25ms
        assert_eq!(pacer.step(t0, 64 * 1024), Duration::ZERO);
        let wait = pacer.step(t0, 64 * 1024);
        assert!(wait >= Duration::from_millis(29) && wait <= Duration::from_millis(34));

        pacer.set_limit(FileRateLimit::Limit5M);
        assert_eq!(pacer.limit(), FileRateLimit::Limit5M);
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(pacer.step(t1, 64 * 1024), Duration::ZERO);
        let wait5 = pacer.step(t1, 64 * 1024);
        assert!(wait5 >= Duration::from_millis(11) && wait5 <= Duration::from_millis(15));

        pacer.set_limit(FileRateLimit::Unlimited);
        assert_eq!(pacer.step(t1, 1024 * 1024), Duration::ZERO);
    }

    #[tokio::test]
    async fn acquire_completes_under_limit() {
        let pacer = FilePacer::new(FileRateLimit::Limit10M);
        pacer.acquire(64 * 1024).await;
        pacer.acquire(64 * 1024).await;
    }
}
