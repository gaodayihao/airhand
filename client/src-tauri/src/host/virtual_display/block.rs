//! 防窥模式时挡住本机的键盘鼠标：低级键盘、鼠标钩子（`WH_KEYBOARD_LL` / `WH_MOUSE_LL`）丢掉本机的输入，
//! 只放过被控端自己注入的（带着 [`INJECTED`] 记号的，见 `host::input`）。
//!
//! * 不用 `BlockInput`：它只放过调用它的那个线程注入的输入，按 Ctrl+Alt+Del、切换桌面时系统还会自己解除；
//! * 钩子只管装它的线程所在的桌面。UAC 确认框、锁屏在安全桌面上：输入桌面换了就卸下钩子、换过去、重新装上
//!   （线程上有钩子时不能切换桌面，见 `host::desktop`）。被控端以 SYSTEM 身份运行，安全桌面上也装得上；
//! * 松开键盘按键放过去，但本机鼠标按键抬起仅在开启屏蔽前已按住时放行一次（避免 `WM_RBUTTONUP` 触发 `WM_CONTEXTMENU` 弹出右键菜单）；
//! * 拦不住 Ctrl+Alt+Del（系统的安全注意序列，不经过钩子）。按了也只是切到安全桌面，本机的显示器都撤下了，看不到；
//! * 挡下了本机的人按键、点鼠标、滚滚轮（移动鼠标不算：桌子被碰一下也会动）时告诉 `host::ending`：本机有人要用电脑，
//!   断线的控制端不再等它重连（见 `ending::local_input`）；
//! * 钩子的回调在这个线程的消息循环里调用：回调很快就返回（只记一下有没有人按过，消息循环里再告诉 `ending`），
//!   系统也就不会因为超时把钩子摘掉。

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use tracing::{info, warn};
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WAIT_TIMEOUT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_F12, VK_LBUTTON, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
    VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_SHIFT, VK_XBUTTON1,
    VK_XBUTTON2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW,
    PostThreadMessageW, QS_ALLINPUT, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_NULL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

use crate::host::input::{INJECTED, touch_recently_injected};

const MI_WP_SIGNATURE: usize = 0xFF51_5700;
const MI_WP_SIGNATURE_MASK: usize = 0xFFFF_FF00;

fn is_our_mouse_event(flags: u32, extra_info: usize, touch_recent: bool) -> bool {
    if flags & LLMHF_INJECTED == 0 {
        return false;
    }
    if extra_info == INJECTED {
        return true;
    }
    touch_recent && (extra_info & MI_WP_SIGNATURE_MASK) == MI_WP_SIGNATURE
}

/// 挡下了本机的人按键、点鼠标、滚滚轮：钩子里只记一下，消息循环里再告诉 `ending`（见模块说明）
static PRESSED: AtomicBool = AtomicBool::new(false);
/// 本机按下紧急退出热键 `Ctrl+Alt+Shift+F12`：钩子里只置位，消息循环里在独立线程执行回调
static EMERGENCY: AtomicBool = AtomicBool::new(false);
/// 钩子自维护的修饰键按下位掩码（低 6 位分别对应左右 Ctrl/Alt/Shift），与 `GetAsyncKeyState` 互备
static MODS: AtomicU8 = AtomicU8::new(0);
/// 安装钩子瞬间本机鼠标已按住的按键位掩码：只允许这些按键各释放一次，防粘键又防 `WM_RBUTTONUP` 弹菜单
static HELD_MOUSE_BUTTONS: AtomicU8 = AtomicU8::new(0);

const BTN_LEFT: u8 = 1 << 0;
const BTN_RIGHT: u8 = 1 << 1;
const BTN_MIDDLE: u8 = 1 << 2;
const BTN_X1: u8 = 1 << 3;
const BTN_X2: u8 = 1 << 4;

fn snapshot_held_mouse_buttons() -> u8 {
    let mut mask = 0u8;
    unsafe {
        if GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 {
            mask |= BTN_LEFT;
        }
        if GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0 {
            mask |= BTN_RIGHT;
        }
        if GetAsyncKeyState(VK_MBUTTON.0 as i32) < 0 {
            mask |= BTN_MIDDLE;
        }
        if GetAsyncKeyState(VK_XBUTTON1.0 as i32) < 0 {
            mask |= BTN_X1;
        }
        if GetAsyncKeyState(VK_XBUTTON2.0 as i32) < 0 {
            mask |= BTN_X2;
        }
    }
    mask
}

fn mouse_up_bit(msg: u32, mouse_data: u32) -> u8 {
    match msg {
        WM_LBUTTONUP => BTN_LEFT,
        WM_RBUTTONUP => BTN_RIGHT,
        WM_MBUTTONUP => BTN_MIDDLE,
        WM_XBUTTONUP => match (mouse_data >> 16) as u16 {
            1 => BTN_X1,
            2 => BTN_X2,
            _ => 0,
        },
        _ => 0,
    }
}

fn consume_held_mouse_button(held: &AtomicU8, bit: u8) -> bool {
    if bit == 0 {
        return false;
    }
    (held.fetch_and(!bit, Ordering::AcqRel) & bit) != 0
}

type EmergencyHandler = Arc<dyn Fn() + Send + Sync>;
static EMERGENCY_HANDLER: LazyLock<Mutex<Option<EmergencyHandler>>> =
    LazyLock::new(|| Mutex::new(None));

const MOD_LCTRL: u8 = 1 << 0;
const MOD_RCTRL: u8 = 1 << 1;
const MOD_LALT: u8 = 1 << 2;
const MOD_RALT: u8 = 1 << 3;
const MOD_LSHIFT: u8 = 1 << 4;
const MOD_RSHIFT: u8 = 1 << 5;

/// 注册本机紧急退出热键（`Ctrl+Alt+Shift+F12`）触发时的回调。
#[allow(dead_code)]
pub(crate) fn set_emergency_handler(f: impl Fn() + Send + Sync + 'static) {
    *EMERGENCY_HANDLER.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(f));
}

fn mod_bit(vk: u32) -> u8 {
    if vk == VK_LCONTROL.0 as u32 {
        MOD_LCTRL
    } else if vk == VK_RCONTROL.0 as u32 {
        MOD_RCTRL
    } else if vk == VK_LMENU.0 as u32 {
        MOD_LALT
    } else if vk == VK_RMENU.0 as u32 {
        MOD_RALT
    } else if vk == VK_LSHIFT.0 as u32 {
        MOD_LSHIFT
    } else if vk == VK_RSHIFT.0 as u32 {
        MOD_RSHIFT
    } else if vk == VK_CONTROL.0 as u32 {
        MOD_LCTRL | MOD_RCTRL
    } else if vk == VK_MENU.0 as u32 {
        MOD_LALT | MOD_RALT
    } else if vk == VK_SHIFT.0 as u32 {
        MOD_LSHIFT | MOD_RSHIFT
    } else {
        0
    }
}

fn update_mod_mask(mask: u8, vk: u32, down: bool) -> u8 {
    let bit = mod_bit(vk);
    if bit == 0 {
        return mask;
    }
    if down { mask | bit } else { mask & !bit }
}

fn is_emergency_combo(
    vk: u32,
    down: bool,
    tracked_mask: u8,
    async_ctrl: bool,
    async_alt: bool,
    async_shift: bool,
) -> bool {
    if !down || vk != VK_F12.0 as u32 {
        return false;
    }
    let ctrl = (tracked_mask & (MOD_LCTRL | MOD_RCTRL)) != 0 || async_ctrl;
    let alt = (tracked_mask & (MOD_LALT | MOD_RALT)) != 0 || async_alt;
    let shift = (tracked_mask & (MOD_LSHIFT | MOD_RSHIFT)) != 0 || async_shift;
    ctrl && alt && shift
}

fn trigger_emergency_exit() {
    warn!("local emergency exit hotkey (Ctrl+Alt+Shift+F12) triggered");
    let handler = EMERGENCY_HANDLER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let _ = std::thread::Builder::new()
        .name("airhand-emergency-exit".into())
        .spawn(move || {
            if let Some(cb) = handler {
                cb();
            } else {
                crate::host::privacy_overlay::stop();
                crate::host::virtual_display::release_privacy();
            }
        });
}

// USB HID 的事件和本机硬件一样，不带 INJECTED。装钩子之前切回有记号的输入，卸完才切回来。
static BLOCKING: AtomicBool = AtomicBool::new(false);

pub(crate) fn blocking_input() -> bool {
    BLOCKING.load(Ordering::Acquire)
}

/// 本机的输入被挡住了（[`Blocker`] 开着期间）。Drop 时放开
pub(crate) struct Blocker {
    stop: Arc<AtomicBool>,
    thread_id: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl Blocker {
    pub fn start() -> Self {
        BLOCKING.store(true, Ordering::Release);
        let stop = Arc::new(AtomicBool::new(false));
        let thread_id = Arc::new(AtomicU32::new(0));
        let (s, t) = (stop.clone(), thread_id.clone());
        let thread = std::thread::Builder::new()
            .name("airhand-privacy-input".into())
            .spawn(move || run(&s, &t))
            .map_err(|e| warn!("can't block the local input: {e}"))
            .ok();
        info!("blocking the local keyboard and mouse");
        Self {
            stop,
            thread_id,
            thread,
        }
    }
}

impl Drop for Blocker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let id = self.thread_id.load(Ordering::Acquire);
        if id != 0 {
            // 叫醒它的消息循环
            let _ = unsafe { PostThreadMessageW(id, WM_NULL, WPARAM(0), LPARAM(0)) };
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        BLOCKING.store(false, Ordering::Release);
        info!("the local keyboard and mouse work again");
    }
}

/// 装着的两个钩子
struct Hooks(Vec<HHOOK>);

impl Hooks {
    fn install() -> Self {
        let module = unsafe { GetModuleHandleW(None) }
            .ok()
            .map(|m| HINSTANCE(m.0));
        let mut hooks = Vec::new();
        for (kind, proc) in [
            (
                WH_KEYBOARD_LL,
                keyboard as unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT,
            ),
            (WH_MOUSE_LL, mouse),
        ] {
            match unsafe { SetWindowsHookExW(kind, Some(proc), module, 0) } {
                Ok(h) => hooks.push(h),
                Err(e) => warn!("can't block the local input ({kind:?}): {e}"),
            }
        }
        Self(hooks)
    }
}

impl Hooks {
    fn install_and_snapshot() -> Self {
        let installed = Self::install();
        HELD_MOUSE_BUTTONS.store(snapshot_held_mouse_buttons(), Ordering::Release);
        installed
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        for h in self.0.drain(..) {
            let _ = unsafe { UnhookWindowsHookEx(h) };
        }
    }
}

fn run(stop: &AtomicBool, thread_id: &AtomicU32) {
    thread_id.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
    // 上一次防窥留下的不算
    PRESSED.store(false, Ordering::Relaxed);
    EMERGENCY.store(false, Ordering::Relaxed);
    MODS.store(0, Ordering::Relaxed);
    HELD_MOUSE_BUTTONS.store(0, Ordering::Relaxed);
    let mut hooks: Option<Hooks> = None;
    while !stop.load(Ordering::Acquire) {
        if !crate::host::desktop::on_input_desktop() {
            // 换到安全桌面（或者从它回来）：先卸下钩子才能切换
            hooks = None;
            MODS.store(0, Ordering::Relaxed);
            HELD_MOUSE_BUTTONS.store(0, Ordering::Relaxed);
            crate::host::desktop::follow();
        }
        if hooks.is_none() {
            hooks = Some(Hooks::install_and_snapshot());
        }
        let r = unsafe {
            MsgWaitForMultipleObjects(
                None,
                false,
                Duration::from_millis(250).as_millis() as u32,
                QS_ALLINPUT,
            )
        };
        if r != WAIT_TIMEOUT {
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&msg) };
            }
        }
        if EMERGENCY.swap(false, Ordering::AcqRel) {
            trigger_emergency_exit();
        }
        if PRESSED.swap(false, Ordering::Relaxed) {
            crate::host::ending::local_input();
        }
    }
    drop(hooks);
}

/// 放过：被控端自己注入的，或者松开（按着的键不会一直按着）
unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let ours = k.flags.contains(LLKHF_INJECTED) && k.dwExtraInfo == INJECTED;
        let msg = wparam.0 as u32;
        let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
        let release = matches!(msg, WM_KEYUP | WM_SYSKEYUP);
        if !ours {
            if down || release {
                let prev = MODS.load(Ordering::Relaxed);
                let next = update_mod_mask(prev, k.vkCode, down);
                if next != prev {
                    MODS.store(next, Ordering::Relaxed);
                }
            }
            if down {
                let tracked = MODS.load(Ordering::Relaxed);
                let async_ctrl = unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) < 0 };
                let async_alt = unsafe { GetAsyncKeyState(VK_MENU.0 as i32) < 0 };
                let async_shift = unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 };
                if is_emergency_combo(k.vkCode, true, tracked, async_ctrl, async_alt, async_shift) {
                    EMERGENCY.store(true, Ordering::Release);
                    return LRESULT(1);
                }
            }
            if !release {
                if down {
                    PRESSED.store(true, Ordering::Relaxed);
                }
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let m = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let ours = is_our_mouse_event(m.flags, m.dwExtraInfo, touch_recently_injected());
        if !ours {
            let msg = wparam.0 as u32;
            let up_bit = mouse_up_bit(msg, m.mouseData);
            if up_bit != 0 && consume_held_mouse_button(&HELD_MOUSE_BUTTONS, up_bit) {
                return unsafe { CallNextHookEx(None, code, wparam, lparam) };
            }
            if matches!(
                msg,
                WM_LBUTTONDOWN
                    | WM_RBUTTONDOWN
                    | WM_MBUTTONDOWN
                    | WM_XBUTTONDOWN
                    | WM_MOUSEWHEEL
                    | WM_MOUSEHWHEEL
            ) {
                PRESSED.store(true, Ordering::Relaxed);
            }
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emergency_combo_detection() {
        let mut mask = 0u8;
        mask = update_mod_mask(mask, VK_LCONTROL.0 as u32, true);
        mask = update_mod_mask(mask, VK_LMENU.0 as u32, true);
        assert!(!is_emergency_combo(
            VK_F12.0 as u32,
            true,
            mask,
            false,
            false,
            false
        ));

        mask = update_mod_mask(mask, VK_RSHIFT.0 as u32, true);
        assert!(is_emergency_combo(
            VK_F12.0 as u32,
            true,
            mask,
            false,
            false,
            false
        ));
        assert!(!is_emergency_combo(
            VK_F12.0 as u32,
            false,
            mask,
            false,
            false,
            false
        ));
        assert!(!is_emergency_combo(
            b'A' as u32,
            true,
            mask,
            false,
            false,
            false
        ));

        mask = update_mod_mask(mask, VK_LMENU.0 as u32, false);
        assert!(!is_emergency_combo(
            VK_F12.0 as u32,
            true,
            mask,
            false,
            false,
            false
        ));
        // GetAsyncKeyState 兜底覆盖漏记的修饰键状态
        assert!(is_emergency_combo(
            VK_F12.0 as u32,
            true,
            mask,
            false,
            true,
            false
        ));
    }

    #[test]
    fn mouse_hook_recognizes_sendinput_and_recent_touch_promotion() {
        assert!(is_our_mouse_event(LLMHF_INJECTED, INJECTED, false));
        assert!(is_our_mouse_event(
            LLMHF_INJECTED,
            MI_WP_SIGNATURE | 0x01,
            true
        ));
        assert!(!is_our_mouse_event(
            LLMHF_INJECTED,
            MI_WP_SIGNATURE | 0x01,
            false
        ));
        assert!(!is_our_mouse_event(0, MI_WP_SIGNATURE | 0x01, true));
        assert!(!is_our_mouse_event(LLMHF_INJECTED, 0x1234, true));
    }

    #[test]
    fn mouse_up_only_passes_for_buttons_held_before_block() {
        let held = AtomicU8::new(0);
        assert!(!consume_held_mouse_button(
            &held,
            mouse_up_bit(WM_RBUTTONUP, 0)
        ));

        let held = AtomicU8::new(BTN_RIGHT);
        assert!(consume_held_mouse_button(
            &held,
            mouse_up_bit(WM_RBUTTONUP, 0)
        ));
        assert!(!consume_held_mouse_button(
            &held,
            mouse_up_bit(WM_RBUTTONUP, 0)
        ));

        let held = AtomicU8::new(BTN_X2);
        assert!(!consume_held_mouse_button(
            &held,
            mouse_up_bit(WM_XBUTTONUP, 1u32 << 16)
        ));
        assert!(consume_held_mouse_button(
            &held,
            mouse_up_bit(WM_XBUTTONUP, 2u32 << 16)
        ));
    }
}
