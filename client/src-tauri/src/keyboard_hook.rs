//! Windows 控制端低级键盘钩子（`WH_KEYBOARD_LL`）：
//! 在窗口模式与全屏模式下，只要远程画面聚焦且未打开本地弹窗/菜单，
//! 直接截获 `Win+*`、`Alt+Tab`、`Alt+Esc`、`Alt+Space`、`Ctrl+Esc`、`PrintScreen`
//! 等系统快捷键并经主窗口转发给远端，避免被本地 Windows 抢走。
//!
//! 关键约束：
//! - `hook_proc` 必须在微秒级非阻塞返回（绝不拿复杂锁、不调 Tauri `emit`），防止触及 Windows `LowLevelHooksTimeout`；
//! - 保留 `Ctrl+Alt+Shift+K` 作为本地逃生热键（暂停拦截、释放远端修饰键并提示）；
//! - `Alt+F4` 不列入拦截清单，交还本地窗口处理；
//! - 忽略带 `LLKHF_INJECTED` 标志的事件，防止本机自连循环注入。

#[cfg(windows)]
mod imp {
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
    use std::sync::{LazyLock, Mutex, OnceLock, mpsc};
    use std::thread::JoinHandle;

    use serde::Serialize;
    use tauri::{AppHandle, Emitter, Manager, Window};
    use tracing::{info, warn};
    use windows::Win32::Foundation::{
        ERROR_INSUFFICIENT_BUFFER, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_K, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        VK_SNAPSHOT, VK_SPACE, VK_TAB,
    };
    use windows::Win32::UI::Input::{
        GetRegisteredRawInputDevices, RAWINPUTDEVICE, RAWINPUTDEVICE_FLAGS, RIDEV_DEVNOTIFY,
        RIDEV_REMOVE, RegisterRawInputDevices,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetForegroundWindow, GetWindowThreadProcessId, HC_ACTION, HHOOK,
        IsWindow, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, LLKHF_EXTENDED, LLKHF_INJECTED,
        SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
        WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    #[derive(Debug, Clone)]
    enum HookMsg {
        Key {
            vk: u32,
            extended: bool,
            down: bool,
        },
        EscapeSuspended {
            suspended: bool,
        },
        Shutdown,
    }

    #[derive(Clone, Serialize)]
    struct HookKeyPayload {
        label: String,
        code: &'static str,
        down: bool,
    }

    #[derive(Clone, Serialize)]
    struct HookLabelPayload {
        label: String,
    }

    #[derive(Clone, Serialize)]
    struct HookSuspendedPayload {
        label: String,
        suspended: bool,
    }

    static HOOK_ENABLED: AtomicBool = AtomicBool::new(true);
    static CANVAS_FOCUSED: AtomicBool = AtomicBool::new(false);
    static WINDOW_FOCUSED: AtomicBool = AtomicBool::new(false);
    static ESCAPE_SUSPENDED: AtomicBool = AtomicBool::new(false);
    static TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
    static WIN_DOWN: AtomicBool = AtomicBool::new(false);
    static SWALLOW_ESCAPE_K_UP: AtomicBool = AtomicBool::new(false);

    #[allow(clippy::declare_interior_mutable_const)]
    const ATOMIC_FALSE: AtomicBool = AtomicBool::new(false);
    static SWALLOWED_VK: [AtomicBool; 256] = [ATOMIC_FALSE; 256];

    static STOP: AtomicBool = AtomicBool::new(false);
    static MAIN_HOOK: AtomicIsize = AtomicIsize::new(0);
    static OUR_PID: AtomicU32 = AtomicU32::new(0);
    static ACTIVE_LABEL: Mutex<Option<String>> = Mutex::new(None);
    static FOCUSED_CANVASES: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);
    #[derive(Clone, Copy)]
    struct SavedRawKb {
        usage_page: u16,
        usage: u16,
        flags: u32,
        hwnd_target: isize,
    }

    static SAVED_RAW_KB: Mutex<Option<SavedRawKb>> = Mutex::new(None);
    static MSG_TX: OnceLock<mpsc::SyncSender<HookMsg>> = OnceLock::new();
    static FWD_THREAD: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

    fn clear_vk_tracking() {
        WIN_DOWN.store(false, Ordering::Release);
        SWALLOW_ESCAPE_K_UP.store(false, Ordering::Release);
        for flag in &SWALLOWED_VK {
            flag.store(false, Ordering::Relaxed);
        }
    }

    fn set_swallowed(vk: u32, val: bool) {
        if let Some(slot) = SWALLOWED_VK.get(vk as usize) {
            slot.store(val, Ordering::Release);
        }
    }

    fn take_swallowed(vk: u32) -> bool {
        SWALLOWED_VK
            .get(vk as usize)
            .is_some_and(|slot| slot.swap(false, Ordering::AcqRel))
    }

    fn active_label_or_main() -> String {
        ACTIVE_LABEL
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| crate::CONSOLE.to_owned())
    }

    fn find_raw_keyboard() -> Result<Option<RAWINPUTDEVICE>, String> {
        let size = std::mem::size_of::<RAWINPUTDEVICE>() as u32;
        for _ in 0..3 {
            let mut count = 0u32;
            let status = unsafe { GetRegisteredRawInputDevices(None, &mut count, size) };
            if status == u32::MAX && unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
                return Err(format!("GetRegisteredRawInputDevices count: {:?}", unsafe {
                    GetLastError()
                }));
            }
            if count == 0 {
                return Ok(None);
            }
            let mut devices = vec![RAWINPUTDEVICE::default(); count as usize];
            let read = unsafe {
                GetRegisteredRawInputDevices(Some(devices.as_mut_ptr()), &mut count, size)
            };
            if read == u32::MAX {
                if unsafe { GetLastError() } == ERROR_INSUFFICIENT_BUFFER {
                    continue;
                }
                return Err(format!("GetRegisteredRawInputDevices read: {:?}", unsafe {
                    GetLastError()
                }));
            }
            return Ok(devices
                .into_iter()
                .take(read as usize)
                .find(|d| d.usUsagePage == 1 && d.usUsage == 6));
        }
        Err("GetRegisteredRawInputDevices retry exhausted".to_owned())
    }

    /// 暂挂 `tao/winit` 注册的全局 Raw Keyboard Input：否则前台命中本进程时 Windows 会绕过 `WH_KEYBOARD_LL`。
    fn suspend_raw_keyboard() {
        match find_raw_keyboard() {
            Ok(Some(dev)) => {
                let removal = RAWINPUTDEVICE {
                    usUsagePage: 1,
                    usUsage: 6,
                    dwFlags: RIDEV_REMOVE,
                    hwndTarget: HWND::default(),
                };
                let size = std::mem::size_of::<RAWINPUTDEVICE>() as u32;
                match unsafe { RegisterRawInputDevices(&[removal], size) } {
                    Ok(()) => {
                        *SAVED_RAW_KB.lock().unwrap() = Some(SavedRawKb {
                            usage_page: dev.usUsagePage,
                            usage: dev.usUsage,
                            flags: (dev.dwFlags | RIDEV_DEVNOTIFY).0,
                            hwnd_target: dev.hwndTarget.0 as isize,
                        });
                        info!("suspended tao/winit raw keyboard input registration for WH_KEYBOARD_LL");
                    }
                    Err(e) => {
                        warn!("failed to suspend raw keyboard registration: {e}");
                    }
                }
            }
            Ok(None) => {}
            Err(e) => warn!("find_raw_keyboard failed: {e}"),
        }
    }

    fn restore_raw_keyboard() {
        let Some(saved) = SAVED_RAW_KB.lock().unwrap().take() else {
            return;
        };
        if matches!(find_raw_keyboard(), Ok(Some(_))) {
            return;
        }
        let target = HWND(saved.hwnd_target as *mut core::ffi::c_void);
        if saved.hwnd_target != 0 && !unsafe { IsWindow(Some(target)) }.as_bool() {
            return;
        }
        let dev = RAWINPUTDEVICE {
            usUsagePage: saved.usage_page,
            usUsage: saved.usage,
            dwFlags: RAWINPUTDEVICE_FLAGS(saved.flags),
            hwndTarget: target,
        };
        let size = std::mem::size_of::<RAWINPUTDEVICE>() as u32;
        if let Err(e) = unsafe { RegisterRawInputDevices(&[dev], size) } {
            warn!("failed to restore raw keyboard registration: {e}");
        }
    }

    fn install_or_renew_on_main_thread() {
        if STOP.load(Ordering::Acquire) {
            return;
        }
        suspend_raw_keyboard();
        let module = unsafe { GetModuleHandleW(None) }
            .ok()
            .map(|m| HINSTANCE(m.0));
        match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), module, 0) } {
            Ok(next) => {
                let old = MAIN_HOOK.swap(next.0 as isize, Ordering::AcqRel);
                if old != 0 {
                    let _ = unsafe { UnhookWindowsHookEx(HHOOK(old as *mut core::ffi::c_void)) };
                } else {
                    info!("controller WH_KEYBOARD_LL hook installed on main UI thread");
                }
            }
            Err(e) => {
                if MAIN_HOOK.load(Ordering::Acquire) == 0 {
                    warn!("can't install controller WH_KEYBOARD_LL hook: {e}");
                }
            }
        }
    }

    fn uninstall_on_main_thread() {
        let old = MAIN_HOOK.swap(0, Ordering::AcqRel);
        if old != 0 {
            let _ = unsafe { UnhookWindowsHookEx(HHOOK(old as *mut core::ffi::c_void)) };
            info!("controller WH_KEYBOARD_LL hook uninstalled");
        }
        restore_raw_keyboard();
    }

    fn sync_hook_state(app: &AppHandle) {
        let should_install = !STOP.load(Ordering::Acquire)
            && HOOK_ENABLED.load(Ordering::Acquire)
            && CANVAS_FOCUSED.load(Ordering::Acquire)
            && WINDOW_FOCUSED.load(Ordering::Acquire);
        if should_install {
            let _ = app.run_on_main_thread(install_or_renew_on_main_thread);
        } else {
            let _ = app.run_on_main_thread(uninstall_on_main_thread);
        }
    }

    pub fn init(app: AppHandle) {
        let mut guard = FWD_THREAD.lock().unwrap();
        if guard.is_some() {
            return;
        }
        OUR_PID.store(unsafe { GetCurrentProcessId() }, Ordering::Relaxed);
        STOP.store(false, Ordering::Release);
        let (tx, rx) = mpsc::sync_channel::<HookMsg>(256);
        let _ = MSG_TX.set(tx);

        let app_fwd = app.clone();
        let fwd = std::thread::Builder::new()
            .name("airhand-kb-hook-fwd".into())
            .spawn(move || forward_loop(&app_fwd, rx))
            .expect("spawn keyboard hook forwarder");

        *guard = Some(fwd);
    }

    pub fn shutdown() {
        STOP.store(true, Ordering::Release);
        CANVAS_FOCUSED.store(false, Ordering::Release);
        WINDOW_FOCUSED.store(false, Ordering::Release);
        ESCAPE_SUSPENDED.store(false, Ordering::Release);
        TARGET_HWND.store(0, Ordering::Release);
        *ACTIVE_LABEL.lock().unwrap() = None;
        FOCUSED_CANVASES.lock().unwrap().clear();
        clear_vk_tracking();
        uninstall_on_main_thread();
        if let Some(tx) = MSG_TX.get() {
            let _ = tx.try_send(HookMsg::Shutdown);
        }
        if let Some(fwd) = FWD_THREAD.lock().unwrap().take() {
            let _ = fwd.join();
        }
    }

    pub fn set_enabled(app: &AppHandle, enabled: bool) {
        HOOK_ENABLED.store(enabled, Ordering::Release);
        if !enabled {
            ESCAPE_SUSPENDED.store(false, Ordering::Release);
            clear_vk_tracking();
            let label = active_label_or_main();
            let _ = app.emit_to(crate::CONSOLE, "hook-release", HookLabelPayload { label });
        }
        sync_hook_state(app);
    }

    pub fn set_canvas_focus(app: &AppHandle, label: &str, focused: bool) {
        if label != crate::CONSOLE && !label.starts_with("popout-") {
            return;
        }
        if focused {
            FOCUSED_CANVASES.lock().unwrap().insert(label.to_owned());
            if let Some(win) = app.get_webview_window(label) {
                if let Ok(hwnd) = win.hwnd() {
                    TARGET_HWND.store(hwnd.0 as isize, Ordering::Release);
                }
                if win.is_focused().unwrap_or(false) {
                    WINDOW_FOCUSED.store(true, Ordering::Release);
                }
            }
            *ACTIVE_LABEL.lock().unwrap() = Some(label.to_owned());
            ESCAPE_SUSPENDED.store(false, Ordering::Release);
            CANVAS_FOCUSED.store(true, Ordering::Release);
            sync_hook_state(app);
        } else {
            let mut canvases = FOCUSED_CANVASES.lock().unwrap();
            canvases.remove(label);
            let remaining = canvases.iter().next().cloned();
            drop(canvases);

            if let Some(next_label) = remaining {
                let mut active = ACTIVE_LABEL.lock().unwrap();
                if active.as_deref() == Some(label) {
                    *active = Some(next_label);
                }
            } else {
                CANVAS_FOCUSED.store(false, Ordering::Release);
                *ACTIVE_LABEL.lock().unwrap() = None;
                clear_vk_tracking();
                sync_hook_state(app);
            }
        }
    }

    pub fn on_window_focus(window: &Window) {
        let label = window.label();
        if label != crate::CONSOLE && !label.starts_with("popout-") {
            return;
        }
        if let Ok(hwnd) = window.hwnd() {
            TARGET_HWND.store(hwnd.0 as isize, Ordering::Release);
        }
        *ACTIVE_LABEL.lock().unwrap() = Some(label.to_owned());
        WINDOW_FOCUSED.store(true, Ordering::Release);
        sync_hook_state(window.app_handle());
    }

    pub fn on_window_blur(window: &Window) {
        let label = window.label();
        if label != crate::CONSOLE && !label.starts_with("popout-") {
            return;
        }
        // WebView2 子窗口抢走焦点时会触发外层 Tauri 窗口 WM_KILLFOCUS，但 OS 前台仍属 Airhand：忽略这种伪失焦
        let fg = unsafe { GetForegroundWindow() };
        let mut fg_pid = 0u32;
        if !fg.0.is_null() {
            unsafe { GetWindowThreadProcessId(fg, Some(&mut fg_pid)) };
        }
        let our_pid = OUR_PID.load(Ordering::Acquire);
        let own_hwnd = window.hwnd().ok().is_some_and(|h| h.0 == fg.0);
        if own_hwnd || (our_pid != 0 && fg_pid == our_pid) {
            return;
        }
        WINDOW_FOCUSED.store(false, Ordering::Release);
        ESCAPE_SUSPENDED.store(false, Ordering::Release);
        clear_vk_tracking();
        sync_hook_state(window.app_handle());
        let _ = window.app_handle().emit_to(
            crate::CONSOLE,
            "hook-release",
            HookLabelPayload {
                label: label.to_owned(),
            },
        );
    }

    pub fn on_window_destroyed(window: &Window) {
        let label = window.label();
        if label != crate::CONSOLE && !label.starts_with("popout-") {
            return;
        }
        let empty = {
            let mut canvases = FOCUSED_CANVASES.lock().unwrap();
            if label == crate::CONSOLE {
                canvases.clear();
            } else {
                canvases.remove(label);
            }
            canvases.is_empty()
        };
        if empty {
            CANVAS_FOCUSED.store(false, Ordering::Release);
            WINDOW_FOCUSED.store(false, Ordering::Release);
            ESCAPE_SUSPENDED.store(false, Ordering::Release);
            TARGET_HWND.store(0, Ordering::Release);
            *ACTIVE_LABEL.lock().unwrap() = None;
            clear_vk_tracking();
        }
        sync_hook_state(window.app_handle());
    }

    fn forward_loop(app: &AppHandle, rx: mpsc::Receiver<HookMsg>) {
        while let Ok(msg) = rx.recv() {
            match msg {
                HookMsg::Shutdown => break,
                HookMsg::Key { vk, extended, down } => {
                    let Some(code) = vk_to_w3c_code(vk, extended) else {
                        continue;
                    };
                    let label = active_label_or_main();
                    let _ = app.emit_to(
                        crate::CONSOLE,
                        "hook-key",
                        HookKeyPayload { label, code, down },
                    );
                }
                HookMsg::EscapeSuspended { suspended } => {
                    let label = active_label_or_main();
                    if suspended {
                        let _ = app.emit_to(
                            crate::CONSOLE,
                            "hook-release",
                            HookLabelPayload {
                                label: label.clone(),
                            },
                        );
                    }
                    let _ = app.emit_to(
                        crate::CONSOLE,
                        "hook-suspended",
                        HookSuspendedPayload { label, suspended },
                    );
                }
            }
        }
    }

    unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code != HC_ACTION as i32 {
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        }
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let msg = wparam.0 as u32;
        let is_down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
        let is_up = matches!(msg, WM_KEYUP | WM_SYSKEYUP);
        if !is_down && !is_up {
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        }
        let vk = kb.vkCode;
        let extended = kb.flags.contains(LLKHF_EXTENDED);

        // 仅忽略本程序自己注入的按键，防止自连循环；放过第三方改键工具注入的键
        if kb.flags.contains(LLKHF_INJECTED) && kb.dwExtraInfo == crate::host::input::INJECTED {
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        }

        // 先放行/收尾已经由钩子吞下过 Down 的逃生 K 键或系统键 Up，避免卡键或重复发送
        if is_up && vk == u32::from(VK_K.0) && SWALLOW_ESCAPE_K_UP.swap(false, Ordering::AcqRel) {
            return LRESULT(1);
        }
        if is_up && take_swallowed(vk) {
            if vk == u32::from(VK_LWIN.0) || vk == u32::from(VK_RWIN.0) {
                WIN_DOWN.store(false, Ordering::Release);
            }
            if let Some(tx) = MSG_TX.get() {
                let _ = tx.try_send(HookMsg::Key {
                    vk,
                    extended,
                    down: false,
                });
            }
            return LRESULT(1);
        }

        if !HOOK_ENABLED.load(Ordering::Acquire) || !CANVAS_FOCUSED.load(Ordering::Acquire) {
            WIN_DOWN.store(false, Ordering::Release);
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        }

        let fg = unsafe { GetForegroundWindow() };
        let mut fg_pid = 0u32;
        if !fg.0.is_null() {
            unsafe { GetWindowThreadProcessId(fg, Some(&mut fg_pid)) };
        }
        let target = TARGET_HWND.load(Ordering::Acquire);
        let our_pid = OUR_PID.load(Ordering::Relaxed);
        let fg_matches = !fg.0.is_null()
            && ((target != 0 && fg.0 as isize == target)
                || (our_pid != 0 && fg_pid == our_pid));
        if !fg_matches {
            clear_vk_tracking();
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        }

        let ctrl_down = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) } < 0;
        let shift_down = unsafe { GetAsyncKeyState(i32::from(VK_SHIFT.0)) } < 0;
        let alt_down =
            kb.flags.contains(LLKHF_ALTDOWN) || unsafe { GetAsyncKeyState(i32::from(VK_MENU.0)) } < 0;

        // 逃生组合键 Ctrl+Alt+Shift+K：临时挂起或恢复钩子
        if is_down && vk == u32::from(VK_K.0) && ctrl_down && alt_down && shift_down {
            let next = !ESCAPE_SUSPENDED.load(Ordering::Acquire);
            ESCAPE_SUSPENDED.store(next, Ordering::Release);
            WIN_DOWN.store(false, Ordering::Release);
            SWALLOW_ESCAPE_K_UP.store(true, Ordering::Release);
            if let Some(tx) = MSG_TX.get() {
                let _ = tx.try_send(HookMsg::EscapeSuspended { suspended: next });
            }
            return LRESULT(1);
        }

        if ESCAPE_SUSPENDED.load(Ordering::Acquire) {
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        }

        let is_win_key = vk == u32::from(VK_LWIN.0) || vk == u32::from(VK_RWIN.0);
        let win_still_down = if !is_win_key && WIN_DOWN.load(Ordering::Acquire) {
            let real_win = unsafe { GetAsyncKeyState(i32::from(VK_LWIN.0)) } < 0
                || unsafe { GetAsyncKeyState(i32::from(VK_RWIN.0)) } < 0;
            if !real_win {
                WIN_DOWN.store(false, Ordering::Release);
            }
            real_win
        } else {
            false
        };
        let intercept = if is_win_key {
            WIN_DOWN.store(is_down, Ordering::Release);
            true
        } else if win_still_down {
            true
        } else if alt_down
            && (vk == u32::from(VK_TAB.0)
                || vk == u32::from(VK_ESCAPE.0)
                || vk == u32::from(VK_SPACE.0))
        {
            true
        } else if ctrl_down && vk == u32::from(VK_ESCAPE.0) {
            true
        } else {
            vk == u32::from(VK_SNAPSHOT.0)
        };

        if intercept {
            if is_down {
                set_swallowed(vk, true);
            }
            if let Some(tx) = MSG_TX.get() {
                let _ = tx.try_send(HookMsg::Key {
                    vk,
                    extended,
                    down: is_down,
                });
            }
            return LRESULT(1);
        }

        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    /// 将 Windows 虚拟键码（含 `LLKHF_EXTENDED`）映射为与 `host::input::keymap` 一致的 W3C `KeyboardEvent.code`。
    pub(crate) fn vk_to_w3c_code(vk: u32, extended: bool) -> Option<&'static str> {
        let code = match vk {
            0x08 => "Backspace",
            0x09 => "Tab",
            0x0D => {
                if extended {
                    "NumpadEnter"
                } else {
                    "Enter"
                }
            }
            0x13 => "Pause",
            0x14 => "CapsLock",
            0x1B => "Escape",
            0x20 => "Space",
            0x21 => "PageUp",
            0x22 => "PageDown",
            0x23 => "End",
            0x24 => "Home",
            0x25 => "ArrowLeft",
            0x26 => "ArrowUp",
            0x27 => "ArrowRight",
            0x28 => "ArrowDown",
            0x2C => "PrintScreen",
            0x2D => "Insert",
            0x2E => "Delete",
            0x30 => "Digit0",
            0x31 => "Digit1",
            0x32 => "Digit2",
            0x33 => "Digit3",
            0x34 => "Digit4",
            0x35 => "Digit5",
            0x36 => "Digit6",
            0x37 => "Digit7",
            0x38 => "Digit8",
            0x39 => "Digit9",
            0x41 => "KeyA",
            0x42 => "KeyB",
            0x43 => "KeyC",
            0x44 => "KeyD",
            0x45 => "KeyE",
            0x46 => "KeyF",
            0x47 => "KeyG",
            0x48 => "KeyH",
            0x49 => "KeyI",
            0x4A => "KeyJ",
            0x4B => "KeyK",
            0x4C => "KeyL",
            0x4D => "KeyM",
            0x4E => "KeyN",
            0x4F => "KeyO",
            0x50 => "KeyP",
            0x51 => "KeyQ",
            0x52 => "KeyR",
            0x53 => "KeyS",
            0x54 => "KeyT",
            0x55 => "KeyU",
            0x56 => "KeyV",
            0x57 => "KeyW",
            0x58 => "KeyX",
            0x59 => "KeyY",
            0x5A => "KeyZ",
            0x5B => "MetaLeft",
            0x5C => "MetaRight",
            0x5D => "ContextMenu",
            0x60 => "Numpad0",
            0x61 => "Numpad1",
            0x62 => "Numpad2",
            0x63 => "Numpad3",
            0x64 => "Numpad4",
            0x65 => "Numpad5",
            0x66 => "Numpad6",
            0x67 => "Numpad7",
            0x68 => "Numpad8",
            0x69 => "Numpad9",
            0x6A => "NumpadMultiply",
            0x6B => "NumpadAdd",
            0x6C => "NumpadComma",
            0x6D => "NumpadSubtract",
            0x6E => "NumpadDecimal",
            0x6F => "NumpadDivide",
            0x70 => "F1",
            0x71 => "F2",
            0x72 => "F3",
            0x73 => "F4",
            0x74 => "F5",
            0x75 => "F6",
            0x76 => "F7",
            0x77 => "F8",
            0x78 => "F9",
            0x79 => "F10",
            0x7A => "F11",
            0x7B => "F12",
            0x7C => "F13",
            0x7D => "F14",
            0x7E => "F15",
            0x7F => "F16",
            0x80 => "F17",
            0x81 => "F18",
            0x82 => "F19",
            0x83 => "F20",
            0x84 => "F21",
            0x85 => "F22",
            0x86 => "F23",
            0x87 => "F24",
            0x90 => "NumLock",
            0x91 => "ScrollLock",
            0xA0 => "ShiftLeft",
            0xA1 => "ShiftRight",
            0xA2 => "ControlLeft",
            0xA3 => "ControlRight",
            0xA4 => "AltLeft",
            0xA5 => "AltRight",
            0xBA => "Semicolon",
            0xBB => "Equal",
            0xBC => "Comma",
            0xBD => "Minus",
            0xBE => "Period",
            0xBF => "Slash",
            0xC0 => "Backquote",
            0xDB => "BracketLeft",
            0xDC => "Backslash",
            0xDD => "BracketRight",
            0xDE => "Quote",
            0xE2 => "IntlBackslash",
            _ => return None,
        };
        Some(code)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::host::input::keymap;

        #[test]
        fn system_keys_and_all_mapped_codes_exist_in_keymap() {
            let expected = [
                (0x5B, true, "MetaLeft"),
                (0x5C, true, "MetaRight"),
                (0x09, false, "Tab"),
                (0x1B, false, "Escape"),
                (0x20, false, "Space"),
                (0x2C, true, "PrintScreen"),
                (0x44, false, "KeyD"),
                (0x45, false, "KeyE"),
                (0x4C, false, "KeyL"),
                (0x50, false, "KeyP"),
                (0x52, false, "KeyR"),
                (0x0D, false, "Enter"),
                (0x0D, true, "NumpadEnter"),
            ];
            for (vk, ext, code) in expected {
                assert_eq!(vk_to_w3c_code(vk, ext), Some(code));
                assert!(keymap::lookup(code).is_some(), "missing in keymap: {code}");
            }
            for vk in 0..=255u32 {
                for ext in [false, true] {
                    if let Some(code) = vk_to_w3c_code(vk, ext) {
                        assert!(
                            keymap::lookup(code).is_some(),
                            "vk {vk:#x} mapped to {code} which is missing in keymap"
                        );
                    }
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use tauri::{AppHandle, Window};

    pub fn init(_app: AppHandle) {}
    pub fn shutdown() {}
    pub fn set_enabled(_app: &AppHandle, _enabled: bool) {}
    pub fn set_canvas_focus(_app: &AppHandle, _label: &str, _focused: bool) {}
    pub fn on_window_focus(_window: &Window) {}
    pub fn on_window_blur(_window: &Window) {}
    pub fn on_window_destroyed(_window: &Window) {}
}

pub use imp::{
    init, on_window_blur, on_window_destroyed, on_window_focus, set_canvas_focus, set_enabled,
    shutdown,
};
