//! 虚拟显示器（Windows）：被控端的显示器关了电源也能远程控制；防窥模式。macOS 上补屏（合上盖子、
//! 没接显示器时，见 [`mac`]），防窥模式不用虚拟显示器（见 [`curtain`]），状态和 Windows 一样在这里管。
//!
//! # 显示器关了电源
//!
//! 很多显示器（尤其是 DP 接口的）关了电源，线上的热插拔信号也就断了，Windows 把它从桌面上移走。一个显示器都不剩时
//! 没有桌面可以采集，控制端看到的是"没有显示器"、"屏幕采集失败"。有会话、本机却没有显示器在桌面上时，这里启用一块
//! 虚拟显示器补上（"补屏"）；显示器回来了就停用它。会话开始时没有显示器的话，会话等它出来再开始
//! （见 `host::session`）。
//!
//! # 显式虚拟屏布局
//!
//! 独占控制的普通桌面可以主动要求 1–4 块虚拟屏，不要求防窥或拔掉本机屏。
//! 不接管会话的视图，和本机的多块屏一样由控制端选看。正常结束或放弃控制时撤销。
//!
//! # 无线扩展屏
//!
//! 保留本机显示器和键鼠。申请的会话共用一块独立的虚拟显示器，只有这些会话自动切过去。最后一个使用者
//! 关闭或断开就回到正常的补屏策略（不为扩展屏等重连）。防窥优先，打开时取消所有扩展请求。
//!
//! # 防窥模式
//!
//! 控制端打开防窥模式时（见 `airhand_proto::session` 的"防窥模式"），启用虚拟显示器，只留它在桌面上、撤下本机所有的
//! 显示器（显示器没有信号，什么也看不到：开始菜单、UAC 确认框、锁屏、鼠标指针都在虚拟显示器上），挡住本机的键盘
//! 鼠标（[`block`]）。控制端看到、操作的是虚拟显示器。macOS 上控制端看到、操作的还是本机的显示器，本机的显示器
//! 调黑、盖上采集时去掉的黑窗口，挡住本机的键盘鼠标（见 [`curtain`]）。
//!
//! * 整台被控端一份：哪个控制端打开的都一样，哪一个都能关；
//! * 打开它的控制端都走了：接着开着，远程控制结束了才关掉（[`release_privacy`]，见 `host::ending`）——
//!   控制端断开了马上关（一个会话都不剩的话先锁屏），断线了等它重连一会儿（重连时在介绍里带着它，接着开着，
//!   本机屏幕不会在重连的间隙里露出来）。控制端断线之后本机有人按键、点鼠标（或者按了之后不久控制端
//!   断线了：手机上划掉了应用）就不等它重连，马上锁屏、关掉防窥（[`block`]、[`curtain`] 告诉 `host::ending`）。
//!   本机的人想结束还连着的控制端开的防窥：断开网络，过一会儿会话断了，再按一下键（锁着屏）；或者重启电脑；
//! * 关掉时停用虚拟显示器，按 Windows 记着的设置恢复本机的显示器（隔离布局不存进 Windows 的显示设置数据库，
//!   见 [`topology`]）。进程意外退出、断电重启之后，下次启动时恢复（[`recover`]）。macOS 上进程退出时系统自己
//!   恢复（gamma 表、窗口、事件监听都是这个进程的）；
//! * 被控端的 `config.toml` 里 `privacy_mode = false` 时不允许（[`PrivacyState::NotAllowed`]）。
//!
//! # 驱动
//!
//! 用的是 MttVDD（Virtual Display Driver），随安装包带着，为所有用户安装时问用户要不要装（见 [`device`]）。
//! 没装、或者 Airhand 不是为所有用户安装的（没有权限启用、停用设备）时都用不了：补屏不做，防窥是
//! [`PrivacyState::Unavailable`]。macOS 用系统自带的（私有的）`CGVirtualDisplay`，不用装什么；macOS 的防窥
//! 要"辅助功能"权限（挡住本机的键盘鼠标），没有时是 [`PrivacyState::Unavailable`]。Linux 没有防窥（不发防窥的
//! 状态，控制端不显示这个开关）。
//!
//! 别的地方用的是 [`join`] 得到的 [`Lease`]：每个会话一个，会话结束时丢掉。

#[cfg(windows)]
pub(crate) mod block;
#[cfg(windows)]
mod controls;
#[cfg(windows)]
pub(crate) use block::blocking_input;
#[cfg(target_os = "macos")]
mod curtain;
#[cfg(windows)]
pub(crate) mod device;
#[cfg(windows)]
pub(crate) mod gpu;
mod layout;
#[cfg(target_os = "macos")]
mod mac;
pub(super) use layout::ExtensionLayout;
#[cfg(windows)]
mod manager;
#[cfg_attr(not(windows), allow(dead_code))]
mod plan;
#[cfg(windows)]
mod topology;

use std::collections::{HashMap, HashSet};
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

use airhand_proto::handshake::{ExtensionPosition, ExtensionResolution};
use airhand_proto::session::{ExtensionState, PrivacyState};
use tokio::sync::watch;

#[cfg(windows)]
use plan::Capture;
/// 这个平台有防窥模式（告诉控制端它的状态，控制端才显示这个开关）
const HAS_PRIVACY: bool = cfg!(any(windows, target_os = "macos"));

/// 打开防窥的控制端都走了之后，防窥最多再开这么久。平时不到这么久就关了（[`release_privacy`]），这是兜底：
/// 万一没人叫它，本机的显示器也不会一直黑着、键盘鼠标一直不能用
const PRIVACY_HOLD_MAX: Duration = Duration::from_secs(90);
/// 最后一个会话结束之后，补屏的虚拟显示器再留这么久（等断线重连）
#[cfg(any(windows, target_os = "macos"))]
const SESSION_LINGER: Duration = Duration::from_secs(30);
/// 会话开始时没有显示器：最多等虚拟显示器这么久
pub const APPEAR_WAIT: Duration = Duration::from_secs(15);
/// 会话启动时每 300ms、之后每 2s 列一次屏。一次空列表可能只是切换显示模式；
/// 会话不再报告时也不能一直拿旧的空列表重启设备。
#[cfg(windows)]
const EMPTY_SETTLE: Duration = Duration::from_secs(1);
#[cfg(windows)]
const REPORT_EXPIRY: Duration = Duration::from_secs(5);

/// 像素尺寸和刷新率。逐屏 DPI 由管理线程在模式切换后单独处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub hz: u32,
}

impl Default for Mode {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            hz: 60,
        }
    }
}

/// 防窥模式现在怎么样（整台被控端一份，发给每个控制端：`HostMsg::Privacy`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Privacy {
    pub state: PrivacyState,
    pub detail: Option<String>,
}

struct Hub {
    wants: Mutex<Wanted>,
    /// 叫醒管理线程（[`Wanted::poked`]）、等它退出
    wake: Condvar,
    privacy: watch::Sender<Privacy>,
    /// 改过显示设置、启用停用过虚拟显示器就加一：会话据此马上重新列出显示器
    displays: watch::Sender<u64>,
}

/// 各会话枚举的是同一个桌面，只保留最近的报告。报告者退出、停止报告或看到本机屏就不再干预补屏。
#[cfg(windows)]
struct CaptureReport {
    session_id: u64,
    capture: Capture,
    since: Instant,
    last: Instant,
}

#[derive(Default)]
struct Wanted {
    #[cfg(windows)]
    controls: controls::Controls,
    /// 有哪些会话
    sessions: HashSet<u64>,
    #[cfg(windows)]
    report: Option<CaptureReport>,
    /// 要用扩展屏的会话。失败的只记着状态，不再占着屏
    extensions: HashMap<u64, Extension>,
    /// 第一个使用者决定布局，后来者只需尺寸相同。旧桌面开关不指定布局。
    extension_layout: Option<ExtensionLayout>,
    /// 只在建屏、转向、主动移动时排一次，不覆盖用户随后在系统设置中的微调。
    placement_pending: bool,
    /// 打开了防窥的会话
    holders: HashSet<u64>,
    /// 打开防窥的会话都结束了：接着开着，直到 [`release_privacy`]（最多到这个时刻，见模块说明）
    linger: Option<Instant>,
    /// 最后一个会话结束的时刻
    idle_since: Option<Instant>,
    /// 被控端在运行、开着"不自动睡眠"（macOS）：没有会话也预备着虚拟显示器（见 `set_ready`）
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    ready: bool,
    /// 开盖时已确认只有内建屏和预备镜像：记录熄屏状态，供合盖通知取走一次（#102）。
    #[cfg(any(target_os = "macos", test))]
    standby_asleep: Option<bool>,
    /// 上次没能打开防窥的原因（再打开、关掉时清掉）
    failed: Option<String>,
    /// 防窥开着（Windows：只留着虚拟显示器；macOS：调黑了、盖上了，由管理线程设置）
    on: bool,
    /// 能用虚拟显示器（每个会话加入时重新看一次：可能刚装上驱动）
    usable: bool,
    /// macOS 能开防窥：有"辅助功能"权限（会话加入时、管理线程每一轮重新看）
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    curtain: bool,
    /// 有事了，管理线程马上看一眼
    poked: bool,
    /// 管理线程在运行
    running: bool,
    /// 进程要退出了：管理线程恢复原样之后结束
    stopping: bool,
}

#[derive(Debug, Clone, Copy)]
enum Extension {
    Starting(Instant),
    On,
    Failed,
}

impl Wanted {
    fn privacy(&self, now: Instant) -> bool {
        !self.holders.is_empty() || self.linger.is_some_and(|t| now < t)
    }

    fn leave(&mut self, id: u64, now: Instant) {
        self.sessions.remove(&id);
        #[cfg(windows)]
        if self.controls.desktops.remove(&id) {
            displays_changed();
        }
        #[cfg(windows)]
        if self.report.as_ref().is_some_and(|r| r.session_id == id) {
            self.report = None;
        }
        self.extensions.remove(&id);
        if self.holders.remove(&id) && self.holders.is_empty() {
            // 打开防窥的都走了：接着开着，远程控制结束了才关（先锁屏，或者给断线的重连的时间，见 host::ending）
            self.linger = Some(now + PRIVACY_HOLD_MAX);
        }
        if self.sessions.is_empty() {
            self.idle_since = Some(now);
        }
    }
    fn extending(&self) -> bool {
        self.extensions
            .values()
            .any(|s| !matches!(s, Extension::Failed))
    }

    fn extension_shared(&self, id: u64) -> bool {
        self.extensions
            .iter()
            .any(|(&other, s)| other != id && !matches!(s, Extension::Failed))
    }

    /// 检查和变更在同一把锁里。不能挤掉刚加入的使用者，也不能用重复请求推迟建屏超时。
    fn adjust_extension(
        &mut self,
        id: u64,
        adjust: impl FnOnce(&mut ExtensionLayout),
        now: Instant,
    ) -> Option<ExtensionResolution> {
        let mut layout = self.extension_layout?;
        if !matches!(self.extensions.get(&id), Some(Extension::On))
            || self.extension_shared(id)
            || !self.usable
            || !self.running
            || self.stopping
            || self.privacy(now)
            || self.on
        {
            return None;
        }
        adjust(&mut layout);
        if self.extension_layout == Some(layout) {
            return None;
        }
        self.extension_layout = Some(layout);
        self.placement_pending = true;
        self.extensions.insert(id, Extension::Starting(now));
        Some(layout.size)
    }

    fn orient_extension(
        &mut self,
        id: u64,
        landscape: bool,
        now: Instant,
    ) -> Option<ExtensionResolution> {
        self.adjust_extension(
            id,
            |layout| {
                let size = &mut layout.size;
                if (size.width > size.height) != landscape {
                    std::mem::swap(&mut size.width, &mut size.height);
                }
            },
            now,
        )
    }

    fn position_extension(&mut self, id: u64, position: ExtensionPosition, now: Instant) -> bool {
        self.adjust_extension(id, |layout| layout.position = position, now)
            .is_some()
    }

    #[cfg(any(windows, target_os = "macos", test))]
    fn placed(&mut self, layout: ExtensionLayout) {
        if self.extension_layout == Some(layout) && self.placement_pending {
            self.placement_pending = false;
            displays_changed();
        }
    }

    fn set_extension(&mut self, id: u64, on: bool, layout: Option<ExtensionLayout>, now: Instant) {
        if !on {
            self.extensions.remove(&id);
            return;
        }
        if !self.sessions.contains(&id)
            || !self.usable
            || !self.running
            || self.privacy(now)
            || self.on
        {
            return;
        }
        #[cfg(windows)]
        if self.controls.layout.is_some() {
            self.extensions.insert(id, Extension::Failed);
            return;
        }
        // 重复的打开请求不能推迟超时
        if matches!(self.extensions.get(&id), None | Some(Extension::Failed)) {
            // 已经在用的屏不能改大小，否则会打断别的会话。旧控制端仍可加入任意尺寸。
            if !self.extending() {
                self.extension_layout = layout;
                self.placement_pending = layout.is_some();
                #[cfg(windows)]
                {
                    self.controls.extension_scale = 0;
                }
            } else if let Some(layout) = layout
                && self.extension_layout.map(|l| l.size) != Some(layout.size)
            {
                self.extensions.insert(id, Extension::Failed);
                return;
            }
            self.extensions.insert(id, Extension::Starting(now));
        }
    }

    /// 设备启用并不等于有第二块屏：采集列表里确认有独立的虚拟显示器才算成功。插拔时可能短暂消失。
    fn extension(&mut self, id: u64, ready: bool, now: Instant) -> ExtensionState {
        if !self.usable || !self.running {
            self.extensions.remove(&id);
            return ExtensionState::Unavailable;
        }
        if self.privacy(now) || self.on {
            return ExtensionState::Privacy;
        }
        let Some(state) = self.extensions.get_mut(&id) else {
            return ExtensionState::Off;
        };
        match *state {
            Extension::Failed => ExtensionState::Failed,
            _ if ready && !self.placement_pending => {
                *state = Extension::On;
                ExtensionState::On
            }
            Extension::Starting(start) if now.duration_since(start) >= APPEAR_WAIT => {
                tracing::warn!(session_id = id, "no independent virtual display appeared");
                *state = Extension::Failed;
                self.poke();
                ExtensionState::Failed
            }
            _ => {
                if matches!(state, Extension::On) {
                    *state = Extension::Starting(now);
                }
                ExtensionState::Starting
            }
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn sessions(&self, now: Instant) -> bool {
        !self.sessions.is_empty() || self.idle_since.is_some_and(|t| now < t + SESSION_LINGER)
    }

    /// 合盖、外接电源变化等都可能上报“盖子已合上”。不论亮灭都消费这一次开盖的记录；
    /// 等重连的 30 秒没有会话保持亮屏，不能用 `sessions(now)` 判断。
    #[cfg(any(target_os = "macos", test))]
    fn take_standby_wake(&mut self) -> bool {
        self.standby_asleep.take() == Some(true)
            && self.ready
            && !self.stopping
            && self.sessions.is_empty()
    }

    #[cfg(windows)]
    fn capture(&self, now: Instant) -> Capture {
        let Some(r) = &self.report else {
            return Capture::Other;
        };
        if self.stopping
            || !self.usable
            || self.privacy(now)
            || self.extending()
            || now.saturating_duration_since(r.last) >= REPORT_EXPIRY
            || (r.capture == Capture::Empty && r.last.duration_since(r.since) < EMPTY_SETTLE)
        {
            return Capture::Other;
        }
        r.capture
    }

    #[cfg(windows)]
    fn report_displays(&mut self, id: u64, capture: Capture, now: Instant) {
        let before = self.capture(now);
        if capture == Capture::Other || !self.usable || self.privacy(now) || self.extending() {
            self.report = None;
        } else if let Some(r) = &mut self.report
            && r.capture == capture
            && now.duration_since(r.last) < REPORT_EXPIRY
        {
            r.last = now;
            r.session_id = id;
        } else {
            self.report = Some(CaptureReport {
                session_id: id,
                capture,
                since: now,
                last: now,
            });
        }
        let after = self.capture(now);
        if before != after {
            tracing::info!(session_id = id, capture = ?after, "desktop capture availability changed");
            self.poke();
        }
    }

    /// 这台被控端现在能开防窥（不管设置允不允许）：Windows 要能用虚拟显示器，macOS 要有"辅助功能"权限
    fn privacy_possible(&self) -> bool {
        if cfg!(windows) {
            self.usable
        } else {
            cfg!(target_os = "macos") && self.curtain
        }
    }

    fn poke(&mut self) {
        self.poked = true;
        HUB.wake.notify_all();
    }
}

static HUB: LazyLock<Hub> = LazyLock::new(|| Hub {
    wants: Mutex::default(),
    wake: Condvar::new(),
    privacy: watch::Sender::new(Privacy {
        state: PrivacyState::Unavailable,
        detail: None,
    }),
    displays: watch::Sender::new(0),
});

/// 被控端的设置允许防窥模式
fn allowed() -> bool {
    crate::config::settings().privacy_mode
}

/// 按现在想要的、管理线程报告的，更新发给控制端的状态
fn publish(w: &Wanted) {
    let now = Instant::now();
    let (state, detail) = if !w.privacy_possible() {
        (PrivacyState::Unavailable, None)
    } else if !allowed() {
        (PrivacyState::NotAllowed, None)
    } else if w.privacy(now) {
        (
            if w.on {
                PrivacyState::On
            } else {
                PrivacyState::Starting
            },
            None,
        )
    } else if let Some(d) = &w.failed {
        (PrivacyState::Failed, Some(d.clone()))
    } else {
        (PrivacyState::Off, None)
    };
    let p = Privacy { state, detail };
    let changed = HUB.privacy.send_if_modified(|old| {
        let changed = *old != p;
        *old = p;
        changed
    });
    if changed {
        // 防窥也会改变扩展屏的可用性
        displays_changed();
    }
}

fn displays_changed() {
    HUB.displays.send_modify(|g| *g = g.wrapping_add(1));
}

/// 驱动、显示设置出错：只放弃扩展屏，不影响补屏和防窥
#[cfg(any(windows, target_os = "macos"))]
fn fail_extension() {
    let mut w = HUB.wants.lock().unwrap();
    for state in w.extensions.values_mut() {
        *state = Extension::Failed;
    }
    displays_changed();
}

/// 防窥没能打开（由管理线程调用）：不再要它，告诉控制端为什么
#[cfg(any(windows, target_os = "macos"))]
fn fail(detail: String) {
    tracing::warn!("privacy mode failed: {detail}");
    let mut w = HUB.wants.lock().unwrap();
    w.holders.clear();
    w.linger = None;
    w.failed = Some(detail);
    publish(&w);
}

/// 一个会话对虚拟显示器的需要（见模块说明）。丢掉时离开
pub struct Lease {
    session_id: u64,
}

pub fn available() -> bool {
    #[cfg(windows)]
    return device::usable();
    #[cfg(target_os = "macos")]
    return mac::usable();
    #[cfg(not(any(windows, target_os = "macos")))]
    false
}

/// 会话开始：有会话就要有显示器可看（补屏）
pub fn join(session_id: u64) -> Lease {
    let usable = available();
    #[cfg(windows)]
    let supports_layout = usable && device::supports_layout();
    #[cfg(target_os = "macos")]
    let privacy = curtain::usable();
    let mut w = HUB.wants.lock().unwrap();
    w.sessions.insert(session_id);
    w.idle_since = None;
    w.usable = usable;
    #[cfg(windows)]
    {
        w.controls.supports_layout = supports_layout;
    }
    #[cfg(target_os = "macos")]
    {
        w.curtain = privacy;
    }
    #[cfg(windows)]
    if usable && !w.running {
        w.running = true;
        w.stopping = false;
        manager::spawn();
    }
    // 补屏、防窥都在 mac 的管理线程上
    #[cfg(target_os = "macos")]
    if (usable || privacy) && !w.running {
        w.running = true;
        w.stopping = false;
        mac::spawn();
    }
    publish(&w);
    w.poke();
    Lease { session_id }
}

impl Lease {
    /// 登记确认桌面会话：同时连上的第二个桌面一定能看到第一个的决定。
    pub(super) fn confirm_desktop(&self) {
        #[cfg(windows)]
        {
            let mut w = HUB.wants.lock().unwrap();
            let first = w.controls.desktops.is_empty();
            w.controls.desktops.insert(self.session_id);
            if first {
                w.controls.reset_desktop();
            }
            displays_changed();
        }
    }

    /// 控制端打开 / 关闭防窥模式。不能用、不允许时什么也不做（状态里已经说了为什么）
    pub fn set_privacy(&self, on: bool) {
        let mut w = HUB.wants.lock().unwrap();
        if !w.privacy_possible() || !allowed() || !w.sessions.contains(&self.session_id) {
            return;
        }
        w.failed = None;
        w.linger = None;
        if on {
            w.extensions.clear();
            w.holders.insert(self.session_id);
        } else {
            w.holders.clear();
        }
        tracing::info!(
            session_id = self.session_id,
            on,
            "the controller switched privacy mode"
        );
        publish(&w);
        w.poke();
    }

    /// 转为仅观看时只撤销本会话的请求，不取消其他控制端的防窥。
    pub(super) fn release_control(&self) {
        let mut w = HUB.wants.lock().unwrap();
        w.holders.remove(&self.session_id);
        w.extensions.remove(&self.session_id);
        #[cfg(windows)]
        if w.controls.desktops.remove(&self.session_id) && w.controls.desktops.is_empty() {
            w.controls.reset_desktop();
        }
        publish(&w);
        w.poke();
        displays_changed();
    }

    /// 为这个会话申请 / 释放无线扩展屏。管理线程改显示设置，会话独立地确认自己能采集到它
    pub(super) fn set_extension(&self, on: bool, layout: Option<ExtensionLayout>) {
        let mut w = HUB.wants.lock().unwrap();
        w.set_extension(self.session_id, on, layout, Instant::now());
        w.poke();
        // 共用已有屏、尺寸冲突或防窥时可能没有系统显示事件。
        displays_changed();
    }

    pub fn extension_details(&self) -> (bool, Option<ExtensionPosition>) {
        let w = HUB.wants.lock().unwrap();
        if !matches!(
            w.extensions.get(&self.session_id),
            Some(Extension::On | Extension::Starting(_))
        ) {
            return (false, None);
        }
        (
            w.extension_shared(self.session_id),
            w.extension_layout.map(|layout| layout.position),
        )
    }

    pub fn position_extension(&self, position: ExtensionPosition) {
        let mut w = HUB.wants.lock().unwrap();
        if w.position_extension(self.session_id, position, Instant::now()) {
            w.poke();
            displays_changed();
        }
    }

    pub fn orient_extension(&self, landscape: bool) -> Option<ExtensionResolution> {
        let mut w = HUB.wants.lock().unwrap();
        let size = w.orient_extension(self.session_id, landscape, Instant::now())?;
        w.poke();
        displays_changed();
        Some(size)
    }

    pub fn extension(&self, ready: bool) -> Option<ExtensionState> {
        cfg!(any(windows, target_os = "macos")).then(|| {
            HUB.wants
                .lock()
                .unwrap()
                .extension(self.session_id, ready, Instant::now())
        })
    }

    /// 防窥模式的状态；这个平台没有防窥模式时为 `None`（不告诉控制端，它就不显示这个开关）
    pub fn privacy(&self) -> Option<Privacy> {
        HAS_PRIVACY.then(|| HUB.privacy.borrow().clone())
    }

    /// 防窥模式的状态变了
    pub fn privacy_changes(&self) -> watch::Receiver<Privacy> {
        HUB.privacy.subscribe()
    }

    /// 改过显示设置了（会话马上重新列出显示器）
    pub fn display_changes(&self) -> watch::Receiver<u64> {
        HUB.displays.subscribe()
    }

    /// 能补一块虚拟显示器（会话开始时没有显示器的话值得等它，见 [`APPEAR_WAIT`]）
    pub fn can_fill_in(&self) -> bool {
        HUB.wants.lock().unwrap().usable
    }

    /// 只报告实际枚举结果；驱动设置、启用和停用始终由管理线程串行处理。
    pub(super) fn report_displays(
        &self,
        _displays: Option<&[airhand_proto::session::DisplayInfo]>,
        _fill_in: Option<&str>,
    ) {
        #[cfg(windows)]
        {
            let capture = match _displays {
                Some([]) => Capture::Empty,
                Some([d]) if Some(d.name.as_str()) == _fill_in => Capture::VirtualOnly,
                _ => Capture::Other,
            };
            HUB.wants
                .lock()
                .unwrap()
                .report_displays(self.session_id, capture, Instant::now());
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let now = Instant::now();
        let mut w = HUB.wants.lock().unwrap();
        let extended = w.extensions.contains_key(&self.session_id);
        w.leave(self.session_id, now);
        if extended && w.extending() {
            displays_changed();
        }
        publish(&w);
        w.poke();
    }
}

/// 现在的防窥状态（DisplayOff / macOS 调黑遮罩）
pub fn privacy_now() -> Privacy {
    HUB.privacy.borrow().clone()
}

/// 不管谁开着，防窥马上关掉（隐私屏保接手、本机紧急退出）
pub fn force_privacy_off() {
    let mut w = HUB.wants.lock().unwrap();
    if w.holders.is_empty() && w.linger.is_none() {
        return;
    }
    w.holders.clear();
    w.linger = None;
    w.failed = None;
    publish(&w);
    w.poke();
}
/// 远程控制结束了（或者打开防窥的控制端走了、不会回来了，见 `host::ending`）：打开防窥的会话都不在的话，
/// 防窥马上关掉。还有会话开着它（例如断线的控制端带着它重连上了）时什么也不做
pub fn release_privacy() {
    let mut w = HUB.wants.lock().unwrap();
    #[cfg(windows)]
    if w.controls.desktops.is_empty() {
        w.controls.reset_desktop();
        w.poke();
    }
    if !w.holders.is_empty() || w.linger.is_none() {
        return;
    }
    w.linger = None;
    tracing::info!("privacy mode ends with the remote control");
    publish(&w);
    w.poke();
}

/// 被控端在运行、开着"不自动睡眠"（macOS，见 `power`）：没有会话时也预备着镜像的虚拟显示器，合上盖子之后
/// 连上来也有画面（虚拟显示器得在合盖之前就建好，见 [`mac`]）。笔记本才需要，台式机什么也不做
#[cfg(target_os = "macos")]
pub fn set_ready(on: bool) {
    let mut w = HUB.wants.lock().unwrap();
    if w.ready == on {
        return;
    }
    w.ready = on;
    if !on {
        w.standby_asleep = None;
    }
    if on && !w.running && crate::host::macos::lid_state().is_some() && mac::usable() {
        w.running = true;
        w.stopping = false;
        mac::spawn();
    }
    w.poke();
}

/// 本进程补屏的虚拟显示器的像素大小（macOS，见 [`mac`]）；`id` 不是它时为 `None`
#[cfg(target_os = "macos")]
pub fn pixels(id: u32) -> Option<(u32, u32)> {
    mac::pixels(id)
}

/// 补屏的虚拟显示器的模式变过就加一（macOS，见 [`mac`]）：在这之前打开的、采集它的流要重新打开
#[cfg(target_os = "macos")]
pub fn mode_generation() -> u64 {
    mac::mode_generation()
}

/// macOS：被控端起来看、换补屏的虚拟显示器的模式的子进程（本进程做不了，见 [`mac`]）。不是它的命令行时为 `None`，
/// 否则是退出码
#[cfg(target_os = "macos")]
pub fn cli() -> Option<i32> {
    mac::cli()
}

/// 防窥模式盖在本机显示器上的黑窗口（macOS，窗口编号，见 [`curtain`]）：采集时去掉它们
#[cfg(target_os = "macos")]
pub fn cover_windows() -> Vec<u32> {
    curtain::cover_windows()
}

/// 黑窗口变了就加一（macOS）：在这之前打开的采集要重新打开
#[cfg(target_os = "macos")]
pub fn cover_generation() -> u64 {
    curtain::cover_generation()
}

/// 和 `DisplayInfo::name` 一样的名字。不根据序号猜哪一块是我们的：用户可能同时插拔、重排其它屏。
#[derive(Default)]
pub struct VirtualScreen {
    pub fill_in: Option<String>,
    pub extension: Option<String>,
}

/// 要查显示设置，放在不挡异步任务的线程上调用。防窥的屏既不是补屏，也不是扩展屏。
pub fn virtual_screen() -> VirtualScreen {
    #[cfg(any(windows, target_os = "macos"))]
    let extending = {
        let w = HUB.wants.lock().unwrap();
        // 多块主动添加的屏都不是临时补屏。否则 follow_view 会把另一块虚拟屏误判为本机屏回来。
        #[cfg(windows)]
        if w.controls.layout.is_some() {
            return VirtualScreen::default();
        }
        if w.privacy(Instant::now()) || w.on {
            return VirtualScreen::default();
        }
        w.extending()
    };
    #[cfg(windows)]
    if extending {
        VirtualScreen {
            fill_in: None,
            extension: topology::extended_name(),
        }
    } else {
        VirtualScreen {
            fill_in: topology::virtual_name(),
            extension: None,
        }
    }
    #[cfg(target_os = "macos")]
    {
        VirtualScreen {
            fill_in: None,
            extension: mac::current()
                .filter(|_| extending)
                .map(|id| format!("Display {id}")),
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    VirtualScreen::default()
}

/// 进程启动时（还没有会话）、卸载时：上次意外退出没恢复的恢复掉（见模块说明）
pub fn recover() {
    #[cfg(windows)]
    if device::usable() {
        manager::recover();
    }
}

/// 进程退出：恢复原样（停用虚拟显示器、放回本机的显示器、放开键盘鼠标；macOS 撤掉补屏的虚拟显示器），最多等几秒
pub fn shutdown() {
    let mut w = HUB.wants.lock().unwrap();
    if !w.running {
        return;
    }
    w.stopping = true;
    w.poke();
    let _ = HUB
        .wake
        .wait_timeout_while(w, Duration::from_secs(5), |w| w.running)
        .unwrap();
}

/// 测试用：现在有哪些会话、各自打开了防窥没有
#[cfg(test)]
fn sessions() -> std::collections::HashMap<u64, bool> {
    let w = HUB.wants.lock().unwrap();
    w.sessions
        .iter()
        .map(|s| (*s, w.holders.contains(s)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wakes_only_a_sleeping_standby_mirror_once_per_close() {
        let mut w = Wanted {
            ready: true,
            ..Default::default()
        };
        assert!(!w.take_standby_wake(), "没有预备镜像");
        w.standby_asleep = Some(false);
        assert!(!w.take_standby_wake(), "亮着合盖");
        assert_eq!(w.standby_asleep, None);
        w.standby_asleep = Some(true);
        assert!(w.take_standby_wake());
        assert!(!w.take_standby_wake(), "重复通知、管理线程兜底不能再叫一次");

        w.sessions.insert(1);
        w.standby_asleep = Some(true);
        assert!(!w.take_standby_wake(), "会话自己负责唤醒");
        w.leave(1, Instant::now());
        assert!(!w.take_standby_wake(), "断开后不能重用上次合盖的状态");
        w.standby_asleep = Some(true);
        assert!(w.take_standby_wake(), "重新开盖又熄屏，正在等重连");
        w.ready = false;
        w.standby_asleep = Some(true);
        assert!(!w.take_standby_wake());
        w.ready = true;
        w.stopping = true;
        w.standby_asleep = Some(true);
        assert!(!w.take_standby_wake());
    }
    #[cfg(windows)]
    #[test]
    fn fill_recovery_requires_repeated_fresh_reports_from_live_sessions() {
        let mut w = Wanted {
            running: true,
            usable: true,
            sessions: HashSet::from([1, 2, 3, 4]),
            ..Wanted::default()
        };
        let t = Instant::now();
        w.report_displays(1, Capture::Empty, t);
        // 一次空列表再等多久也不算；另一个会话看到画面时撤回。
        assert_eq!(w.capture(t + EMPTY_SETTLE), Capture::Other);
        w.report_displays(1, Capture::Empty, t + EMPTY_SETTLE);
        assert!(w.poked);
        assert_eq!(w.capture(t + EMPTY_SETTLE), Capture::Empty);
        w.stopping = true;
        assert_eq!(w.capture(t + EMPTY_SETTLE), Capture::Other);
        w.stopping = false;
        w.holders.insert(2);
        assert_eq!(w.capture(t + EMPTY_SETTLE), Capture::Other);
        w.holders.clear();
        w.report_displays(2, Capture::Other, t + EMPTY_SETTLE);
        assert_eq!(w.capture(t + EMPTY_SETTLE), Capture::Other);
        let t = t + EMPTY_SETTLE;
        w.report_displays(1, Capture::Empty, t);
        w.report_displays(1, Capture::Empty, t + EMPTY_SETTLE);
        let t = t + EMPTY_SETTLE + REPORT_EXPIRY;
        assert_eq!(w.capture(t), Capture::Other);
        w.report_displays(1, Capture::Empty, t);
        assert_eq!(w.capture(t), Capture::Other);
        w.report_displays(1, Capture::Empty, t + EMPTY_SETTLE);
        let t = t + EMPTY_SETTLE;
        for id in 1..=4 {
            w.leave(id, t);
        }
        assert_eq!(w.capture(t), Capture::Other);
        assert!(w.sessions(t));
        assert!(!w.sessions(t + SESSION_LINGER));
    }
    #[test]
    fn extension_is_per_session_and_times_out_without_a_second_display() {
        let mut w = Wanted {
            running: true,
            usable: true,
            sessions: HashSet::from([1, 2]),
            ..Wanted::default()
        };
        let now = Instant::now();
        w.set_extension(3, true, None, now);
        assert!(!w.extending(), "not a live session");
        w.set_extension(1, true, None, now);
        assert_eq!(w.extension(1, false, now), ExtensionState::Starting);
        assert_eq!(w.extension(2, true, now), ExtensionState::Off);
        assert_eq!(w.extension(1, true, now), ExtensionState::On);
        w.set_extension(2, true, None, now);
        assert_eq!(w.extension(2, true, now), ExtensionState::On);
        w.set_extension(1, false, None, now);
        assert!(w.extending(), "second session is still using it");
        assert_eq!(w.extension(1, true, now), ExtensionState::Off);
        assert_eq!(w.extension(2, false, now), ExtensionState::Starting);
        w.set_extension(2, true, None, now + APPEAR_WAIT);
        assert_eq!(
            w.extension(2, false, now + APPEAR_WAIT),
            ExtensionState::Failed
        );
        assert!(!w.extending());
        assert_eq!(
            w.extension(2, true, now + APPEAR_WAIT),
            ExtensionState::Failed
        );
        w.set_extension(2, true, None, now + APPEAR_WAIT);
        assert_eq!(w.extension(2, true, now + APPEAR_WAIT), ExtensionState::On);
    }

    fn layout(width: u32, height: u32, position: ExtensionPosition) -> ExtensionLayout {
        ExtensionLayout {
            size: ExtensionResolution { width, height },
            position,
        }
    }

    #[test]
    fn shared_extension_keeps_its_layout_until_released() {
        let mut w = Wanted {
            running: true,
            usable: true,
            sessions: HashSet::from([1, 2]),
            ..Wanted::default()
        };
        let now = Instant::now();
        let portrait = layout(1080, 1920, ExtensionPosition::Left);
        let wide = layout(2560, 1440, ExtensionPosition::Right);
        w.set_extension(1, true, Some(portrait), now);
        w.placed(portrait);
        w.set_extension(2, true, Some(wide), now);
        assert_eq!(w.extension_layout, Some(portrait));
        assert_eq!(w.extension(2, true, now), ExtensionState::Failed);
        w.set_extension(
            2,
            true,
            Some(layout(1080, 1920, ExtensionPosition::Below)),
            now,
        );
        assert_eq!(w.extension(2, true, now), ExtensionState::On);
        assert!(!w.position_extension(2, ExtensionPosition::Above, now));
        assert_eq!(w.extension_layout, Some(portrait));
        w.set_extension(1, false, None, now);
        w.set_extension(2, false, None, now);
        w.set_extension(1, true, Some(wide), now);
        assert_eq!(w.extension_layout, Some(wide));
    }

    #[test]
    fn position_waits_for_the_manager_and_works_on_a_square_display() {
        let mut w = Wanted {
            running: true,
            usable: true,
            sessions: HashSet::from([1]),
            ..Wanted::default()
        };
        let now = Instant::now();
        let square = layout(900, 900, ExtensionPosition::Right);
        w.set_extension(1, true, Some(square), now);
        assert_eq!(w.extension(1, true, now), ExtensionState::Starting);
        assert!(!w.position_extension(1, ExtensionPosition::Above, now));
        w.placed(square);
        assert_eq!(w.extension(1, true, now), ExtensionState::On);
        assert!(!w.position_extension(2, ExtensionPosition::Above, now));
        assert!(!w.position_extension(1, ExtensionPosition::Right, now));
        assert_eq!(w.orient_extension(1, true, now), None);
        assert!(w.position_extension(1, ExtensionPosition::Above, now));
        w.placed(square);
        assert_eq!(w.extension(1, true, now), ExtensionState::Starting);
        w.placed(layout(900, 900, ExtensionPosition::Above));
        assert_eq!(w.extension(1, true, now), ExtensionState::On);
        w.on = true;
        assert!(!w.position_extension(1, ExtensionPosition::Below, now));
    }

    #[test]
    fn orientation_only_swaps_an_exclusive_ready_extension() {
        let mut w = Wanted {
            running: true,
            usable: true,
            sessions: HashSet::from([1, 2]),
            ..Wanted::default()
        };
        let now = Instant::now();
        let portrait = layout(1080, 2400, ExtensionPosition::Above);
        let landscape = layout(2400, 1080, ExtensionPosition::Above);
        w.set_extension(1, true, Some(portrait), now);
        assert_eq!(w.orient_extension(1, true, now), None);
        w.placed(portrait);
        assert_eq!(w.extension(1, true, now), ExtensionState::On);
        assert_eq!(w.orient_extension(2, true, now), None);
        assert_eq!(w.orient_extension(1, false, now), None);
        w.set_extension(2, true, Some(portrait), now);
        assert_eq!(w.orient_extension(1, true, now), None);
        assert_eq!(w.extension_layout, Some(portrait));
        w.leave(2, now);
        assert_eq!(w.orient_extension(1, true, now), Some(landscape.size));
        assert_eq!(w.extension(1, false, now), ExtensionState::Starting);
        assert_eq!(w.orient_extension(1, false, now), None);
        w.placed(landscape);
        assert_eq!(w.extension(1, true, now), ExtensionState::On);
        assert_eq!(w.orient_extension(1, false, now), Some(portrait.size));
        w.placed(portrait);
        assert_eq!(w.extension(1, true, now), ExtensionState::On);
        w.on = true;
        assert_eq!(w.orient_extension(1, true, now), None);
    }

    #[test]
    fn extension_cannot_override_privacy_or_use_a_missing_driver() {
        let now = Instant::now();
        let mut w = Wanted {
            running: true,
            sessions: HashSet::from([1]),
            ..Wanted::default()
        };
        w.set_extension(1, true, None, now);
        assert_eq!(w.extension(1, true, now), ExtensionState::Unavailable);
        w.usable = true;
        w.holders.insert(2);
        w.set_extension(1, true, None, now);
        assert_eq!(w.extension(1, true, now), ExtensionState::Privacy);
        w.holders.clear();
        w.linger = Some(now + PRIVACY_HOLD_MAX);
        w.set_extension(1, true, None, now);
        assert!(!w.extending());
        assert_eq!(
            w.extension(1, true, now + PRIVACY_HOLD_MAX),
            ExtensionState::Off
        );
    }

    /// 开不了防窥（Windows 没装驱动、没有权限，macOS 没有"辅助功能"权限）：开关防窥什么也不做，会话进出照常记着
    #[test]
    fn without_the_driver_nothing_happens() {
        let a = join(9001);
        let b = join(9002);
        if HUB.wants.lock().unwrap().privacy_possible() {
            // 这台电脑装了驱动、测试又有管理员权限（macOS：终端有辅助功能权限）：不在这里黑屏、挡住键盘鼠标
            return;
        }
        a.set_privacy(true);
        assert_eq!(sessions().get(&9001), Some(&false));
        assert_eq!(
            a.privacy().map(|p| p.state),
            HAS_PRIVACY.then_some(PrivacyState::Unavailable)
        );
        drop(a);
        assert!(!sessions().contains_key(&9001));
        assert!(sessions().contains_key(&9002));
        drop(b);
    }
}
