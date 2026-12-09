//! 防窥模式统一门面：`Off` / `Overlay`（隐私屏保） / `DisplayOff`（关闭显示屏）三选一。
//!
//! * `DisplayOff` 由 [`virtual_display`]（MttVDD 虚拟显示器 + 撤下本机显示器）实现；
//! * `Overlay` 由 [`privacy_overlay`]（每块物理屏一个 `WDA_EXCLUDEFROMCAPTURE` 遮罩窗）实现，
//!   遮罩期间本机键鼠由 [`Blocker`](virtual_display::block::Blocker) 挡住；
//!   macOS 没有遮罩窗，`Overlay` 退化为 `virtual_display` 里的调黑遮罩；
//! * 两个模式互斥，热切换时先把新的做起来、再撤旧的（`Blocker` 不间断，本机不会在切换瞬间露出来）；
//! * 整台被控端一份状态，广播给所有会话（[`status`] / [`Lease`] 的 `changes`）。
//!
//! 结束语义和 `virtual_display` 一样：打开遮罩的会话都走了之后遮罩接着开着（`linger`），
//! 远程控制结束了才退出（[`release`]，见 `host::ending`）。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};

use airhand_proto::session::{PrivacyMode, PrivacyState, sanitize_privacy_preset};
use tokio::sync::watch;

use super::virtual_display::{self, Lease};

/// 发给控制端的防窥状态（`HostMsg::Privacy`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub state: PrivacyState,
    pub detail: Option<String>,
    pub mode: PrivacyMode,
    pub preset: String,
    pub overlay_supported: bool,
    pub display_off_supported: bool,
}

#[derive(Default)]
struct Inner {
    /// 要求隐私屏保的会话
    holders: std::collections::HashSet<u64>,
    /// 要求隐私屏保的会话都走了、还没到远程控制结束
    linger: bool,
    /// 最近一次选的预设（已过白名单）
    preset: String,
    /// 遮罩的实际状态（`Off` / `Starting` / `On` / `Failed`）
    state: Option<PrivacyState>,
    detail: Option<String>,
    /// 控制端刚选了 `DisplayOff`，遮罩要等虚拟显示器起来再撤
    handover_to_display_off: bool,
    /// 有一个整理线程在跑
    worker: bool,
    /// 有新的变化，整理线程再来一轮
    dirty: bool,
}

impl Inner {
    fn overlay_wanted(&self) -> bool {
        !self.holders.is_empty() || self.linger
    }

    fn overlay_state(&self) -> PrivacyState {
        self.state.unwrap_or(PrivacyState::Off)
    }
}

static INNER: LazyLock<Mutex<Inner>> = LazyLock::new(Mutex::default);
static CHANGES: LazyLock<watch::Sender<u64>> = LazyLock::new(|| watch::Sender::new(0));
static VERSION: AtomicU64 = AtomicU64::new(0);

fn inner() -> MutexGuard<'static, Inner> {
    INNER.lock().unwrap_or_else(|e| e.into_inner())
}

fn changed() {
    CHANGES.send_replace(VERSION.fetch_add(1, Ordering::Relaxed) + 1);
}

/// 遮罩的状态变了（会话据此重新算 [`status`]）
pub fn changes() -> watch::Receiver<u64> {
    CHANGES.subscribe()
}

fn allowed() -> bool {
    crate::config::settings().privacy_mode
}

#[cfg(windows)]
fn overlay_supported() -> bool {
    super::privacy_overlay::supported().is_ok()
}

#[cfg(not(windows))]
fn overlay_supported() -> bool {
    false
}

/// 现在的防窥状态（不管控制端是谁：整台被控端一份）。这个平台没有防窥时为 `None`
pub fn status(vd: &virtual_display::Privacy) -> Option<Status> {
    if !cfg!(any(windows, target_os = "macos")) {
        return None;
    }
    let g = inner();
    let preset = if g.preset.is_empty() {
        "black".to_string()
    } else {
        g.preset.clone()
    };
    let vd_available = vd.state != PrivacyState::Unavailable;
    let (overlay_ok, display_off_ok) = if cfg!(windows) {
        (overlay_supported(), vd_available)
    } else {
        // macOS：只有一种遮罩（调黑），当作隐私屏保
        (vd_available, false)
    };
    let (state, detail, mode) = if cfg!(windows) && matches!(g.overlay_state(), PrivacyState::On | PrivacyState::Starting)
    {
        (g.overlay_state(), None, PrivacyMode::Overlay)
    } else if matches!(vd.state, PrivacyState::On | PrivacyState::Starting) {
        let mode = if cfg!(windows) {
            PrivacyMode::DisplayOff
        } else {
            PrivacyMode::Overlay
        };
        (vd.state, vd.detail.clone(), mode)
    } else if !allowed() {
        (PrivacyState::NotAllowed, None, PrivacyMode::Off)
    } else if g.overlay_state() == PrivacyState::Failed {
        (PrivacyState::Failed, g.detail.clone(), PrivacyMode::Off)
    } else if vd.state == PrivacyState::Failed {
        (PrivacyState::Failed, vd.detail.clone(), PrivacyMode::Off)
    } else if overlay_ok || display_off_ok {
        (PrivacyState::Off, None, PrivacyMode::Off)
    } else {
        (PrivacyState::Unavailable, None, PrivacyMode::Off)
    };
    Some(Status {
        state,
        detail,
        mode,
        preset,
        overlay_supported: overlay_ok,
        display_off_supported: display_off_ok,
    })
}

/// 控制端选了防窥模式 / 预设（握手确认时、`Request::Privacy`）。不能用、不允许时什么也不做（状态里说了为什么）
pub fn set(lease: &Lease, session_id: u64, mode: PrivacyMode, preset: &str) {
    let preset = sanitize_privacy_preset(preset).to_string();
    if !allowed() {
        return;
    }
    // 不认识的模式当作不启用
    let mode = match mode {
        PrivacyMode::Overlay | PrivacyMode::DisplayOff => mode,
        _ => PrivacyMode::Off,
    };
    if !cfg!(windows) {
        // macOS：隐私屏保 / 关闭显示屏都是调黑遮罩
        lease.set_privacy(mode != PrivacyMode::Off);
        return;
    }
    {
        let mut g = inner();
        g.preset = preset;
        g.linger = false;
        g.handover_to_display_off = false;
        if g.state == Some(PrivacyState::Failed) {
            g.state = Some(PrivacyState::Off);
            g.detail = None;
        }
        match mode {
            PrivacyMode::Overlay => {
                g.holders.insert(session_id);
            }
            PrivacyMode::DisplayOff => {
                g.holders.clear();
                g.handover_to_display_off = g.state == Some(PrivacyState::On)
                    && virtual_display::privacy_now().state != PrivacyState::Unavailable;
            }
            _ => {
                g.holders.clear();
            }
        }
        if g.overlay_wanted() && g.state != Some(PrivacyState::On) {
            g.state = Some(PrivacyState::Starting);
        }
    }
    match mode {
        // 先做起来虚拟显示器，遮罩等它好了再撤
        PrivacyMode::DisplayOff => lease.set_privacy(true),
        // 遮罩做起来之后整理线程会关掉虚拟显示器（先开后关，Blocker 不间断）
        PrivacyMode::Overlay => {}
        _ => lease.set_privacy(false),
    }
    changed();
    spawn_worker();
}

/// 一个会话走了（会话结束时调用）：它要的遮罩接着开着，直到 [`release`]
pub fn session_left(session_id: u64) {
    let mut g = inner();
    if g.holders.remove(&session_id) && g.holders.is_empty() {
        g.linger = true;
    }
}

/// 远程控制结束了（见 `host::ending`）：没有会话要遮罩了就退出遮罩
pub fn release() {
    {
        let mut g = inner();
        if !g.holders.is_empty() || !g.linger {
            return;
        }
        g.linger = false;
    }
    spawn_worker();
}

/// 全部远程会话结束时调用（见 `host::ending` `Action::End`）：无论是否残余未释放的 holder/linger，一律退出遮罩并卸掉键鼠屏蔽
pub fn release_all() {
    let needs_stop = {
        let mut g = inner();
        let active = !g.holders.is_empty()
            || g.linger
            || g.handover_to_display_off
            || matches!(g.state, Some(PrivacyState::On | PrivacyState::Starting));
        g.holders.clear();
        g.linger = false;
        g.handover_to_display_off = false;
        active
    };
    if needs_stop {
        spawn_worker();
    }
}

/// 本机紧急退出（`Ctrl+Alt+Shift+F12`）、被控端停下来：不管谁开着，全部退出
pub fn force_off() {
    {
        let mut g = inner();
        g.holders.clear();
        g.linger = false;
        g.handover_to_display_off = false;
        g.state = Some(PrivacyState::Off);
        g.detail = None;
    }
    virtual_display::force_privacy_off();
    spawn_worker();
    // 本机的人在等：不拖到后台线程，这里等遮罩撤掉
    #[cfg(windows)]
    {
        super::privacy_overlay::stop();
        *blocker() = None;
    }
    changed();
}

/// 进程退出：撤掉遮罩
pub fn shutdown() {
    force_off();
}

fn spawn_worker() {
    #[cfg(windows)]
    {
        {
            let mut g = inner();
            g.dirty = true;
            if g.worker {
                return;
            }
            g.worker = true;
        }
        if std::thread::Builder::new()
            .name("airhand-privacy".into())
            .spawn(worker)
            .is_err()
        {
            inner().worker = false;
        }
    }
}

/// 遮罩开着期间挡住本机键鼠的钩子（整个进程一份，不随整理线程退出而放开）
#[cfg(windows)]
fn blocker() -> MutexGuard<'static, Option<super::virtual_display::block::Blocker>> {
    static B: LazyLock<Mutex<Option<super::virtual_display::block::Blocker>>> =
        LazyLock::new(|| Mutex::new(None));
    B.lock().unwrap_or_else(|e| e.into_inner())
}

/// 把遮罩的实际状态整理成想要的（Windows）
#[cfg(windows)]
fn worker() {
    use super::privacy_overlay as overlay;
    use super::virtual_display::block::Blocker;
    use std::time::{Duration, Instant};

    loop {
        let (wanted, preset, handover) = {
            let mut g = inner();
            if !g.dirty {
                g.worker = false;
                break;
            }
            g.dirty = false;
            (g.overlay_wanted(), g.preset.clone(), g.handover_to_display_off)
        };
        if wanted {
            blocker().get_or_insert_with(Blocker::start);
            let r = overlay::start(&preset);
            let mut g = inner();
            match r {
                // 期间又变了（撤掉、换预设）：下一轮再整理
                _ if g.dirty => {}
                Ok(()) => {
                    g.state = Some(PrivacyState::On);
                    g.detail = None;
                    drop(g);
                    // 隐私屏保起来了：关掉虚拟显示器的防窥（互斥）
                    virtual_display::force_privacy_off();
                    changed();
                }
                Err(e) => {
                    tracing::warn!("privacy overlay failed: {e}");
                    g.holders.clear();
                    g.linger = false;
                    g.state = Some(PrivacyState::Failed);
                    g.detail = Some(e);
                    drop(g);
                    overlay::stop();
                    *blocker() = None;
                    changed();
                }
            }
        } else {
            if handover {
                // 等虚拟显示器的防窥起来再撤遮罩（最多 3 秒），本机键鼠不间断
                let until = Instant::now() + Duration::from_secs(3);
                while Instant::now() < until
                    && virtual_display::privacy_now().state != PrivacyState::On
                {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            overlay::stop();
            *blocker() = None;
            let mut g = inner();
            g.handover_to_display_off = false;
            if g.state != Some(PrivacyState::Failed) {
                g.state = Some(PrivacyState::Off);
            }
            drop(g);
            changed();
        }
    }

}

/// 会话持有的守卫：丢掉时告诉门面这个会话走了
pub struct SessionGuard(pub u64);

impl Drop for SessionGuard {
    fn drop(&mut self) {
        session_left(self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linger_after_the_holder_leaves() {
        let mut g = Inner::default();
        g.holders.insert(1);
        assert!(g.overlay_wanted());
        g.holders.remove(&1);
        assert!(!g.overlay_wanted());
        g.linger = true;
        assert!(g.overlay_wanted());
        assert_eq!(g.overlay_state(), PrivacyState::Off);
    }

    #[test]
    fn multi_session_overlay_holders_stay_until_all_leave() {
        let mut g = Inner::default();
        g.holders.insert(1);
        g.holders.insert(2);
        assert!(g.overlay_wanted());
        // 会话 2 离开但会话 1 仍持有，不进入 linger 且仍想要遮罩
        if g.holders.remove(&2) && g.holders.is_empty() {
            g.linger = true;
        }
        assert!(g.overlay_wanted());
        assert!(!g.linger);
        // 会话 1 也离开后进入 linger，等 ending 收尾释放
        if g.holders.remove(&1) && g.holders.is_empty() {
            g.linger = true;
        }
        assert!(g.overlay_wanted());
        assert!(g.linger);
    }

    #[test]
    fn release_all_clears_stale_holders_and_linger() {
        let mut g = inner();
        g.holders.insert(99);
        g.linger = true;
        g.handover_to_display_off = true;
        g.state = Some(PrivacyState::On);
        drop(g);

        release_all();

        let mut g = inner();
        assert!(g.holders.is_empty());
        assert!(!g.linger);
        assert!(!g.handover_to_display_off);
        g.state = None;
        g.worker = false;
        g.dirty = false;
    }
}
