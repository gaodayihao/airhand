//! Windows 多屏隐私屏保遮罩窗口管理（独立 `dpi_aware` STA 线程）。
//!
//! 职责：
//! 1. `EnumDisplayMonitors` 为每块物理屏创建独立无边框置顶窗；
//! 2. 调用 `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` 并立即回读校验；
//! 3. `SetWinEventHook` + 定时对账 + `WM_DISPLAYCHANGE` 动态跟随热插拔与分辨率变化；
//! 4. 遮罩窗设置 `WS_EX_LAYERED | WS_EX_TRANSPARENT` 与 `WM_NCHITTEST -> HTTRANSPARENT` 穿透点击，
//!    不拦截远程键鼠/触控命中，也不触碰全局系统光标，避免污染 DXGI 采集。

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use airhand_proto::session::sanitize_privacy_preset;
use tracing::{info, warn};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, DeleteDC, DeleteObject, EndPaint, EnumDisplayMonitors,
    HBITMAP, HBRUSH, HDC, HGDIOBJ, HMONITOR, InvalidateRect, PAINTSTRUCT, SRCCOPY, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EVENT_OBJECT_REORDER,
    EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, GWLP_USERDATA, GetWindowDisplayAffinity, HCURSOR,
    HTTRANSPARENT, HWND_TOPMOST, LWA_ALPHA, MA_NOACTIVATE, MSG, MsgWaitForMultipleObjects,
    PM_REMOVE, PeekMessageW, PostQuitMessage, PostThreadMessageW, QS_ALLINPUT, RegisterClassExW,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetLayeredWindowAttributes,
    SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, TranslateMessage, UnregisterClassW,
    WDA_EXCLUDEFROMCAPTURE, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP,
    WM_DISPLAYCHANGE, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCCREATE, WM_NCHITTEST, WM_PAINT,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{BOOL, w};

use super::render::render_preset_dib;
use crate::host::desktop;

const CLASS_NAME: windows::core::PCWSTR = w!("AirhandPrivacyCover");
const WM_APP_STOP: u32 = WM_APP + 1;
const WM_APP_SET_PRESET: u32 = WM_APP + 2;
const RECONCILE_INTERVAL: Duration = Duration::from_secs(1);

pub(super) struct Handle {
    stop: Arc<AtomicBool>,
    thread_id: u32,
    pending_preset: Arc<std::sync::Mutex<&'static str>>,
    thread: Option<JoinHandle<()>>,
}

impl Handle {
    pub(super) fn update_preset(&self, preset: &'static str) -> bool {
        *self.pending_preset.lock().unwrap_or_else(|e| e.into_inner()) = preset;
        unsafe { PostThreadMessageW(self.thread_id, WM_APP_SET_PRESET, WPARAM(0), LPARAM(0)) }
            .is_ok()
    }

    pub(super) fn stop_and_join(mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_APP_STOP, WPARAM(0), LPARAM(0)) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub(super) fn spawn(
    initial_preset: &'static str,
    ready_tx: mpsc::Sender<Result<(), String>>,
) -> Result<Handle, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let pending_preset = Arc::new(std::sync::Mutex::new(initial_preset));
    let (tid_tx, tid_rx) = mpsc::channel();

    let stop_c = stop.clone();
    let preset_c = pending_preset.clone();
    let thread = std::thread::Builder::new()
        .name("airhand-privacy-overlay".into())
        .spawn(move || {
            crate::host::dpi_aware(|| run_thread(stop_c, preset_c, tid_tx, ready_tx));
        })
        .map_err(|e| format!("failed to spawn privacy overlay thread: {e}"))?;

    let thread_id = tid_rx
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| "timed out waiting for privacy overlay thread id".to_string())?;

    Ok(Handle {
        stop,
        thread_id,
        pending_preset,
        thread: Some(thread),
    })
}

struct MonitorWindow {
    hwnd: HWND,
    rect: RECT,
    bitmap: Option<HBITMAP>,
    bmp_size: (i32, i32),
    bmp_preset: &'static str,
}

impl MonitorWindow {
    fn width(&self) -> i32 {
        (self.rect.right - self.rect.left).max(1)
    }

    fn height(&self) -> i32 {
        (self.rect.bottom - self.rect.top).max(1)
    }

    fn ensure_bitmap(&mut self, preset: &'static str) {
        let w = self.width();
        let h = self.height();
        if self.bitmap.is_some() && self.bmp_size == (w, h) && self.bmp_preset == preset {
            return;
        }
        if let Some(old) = self.bitmap.take() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(old.0));
            }
        }
        self.bitmap = render_preset_dib(preset, w, h);
        self.bmp_size = (w, h);
        self.bmp_preset = preset;
    }

    fn destroy(mut self) {
        if let Some(bmp) = self.bitmap.take() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(bmp.0));
            }
        }
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

struct OverlayState {
    hinstance: HINSTANCE,
    preset: &'static str,
    windows: HashMap<isize, MonitorWindow>,
    was_secure: bool,
}

impl OverlayState {
    fn contains_hwnd(&self, hwnd: HWND) -> bool {
        self.windows.values().any(|w| w.hwnd == hwnd)
    }

    fn raise_all_topmost(&self) {
        for win in self.windows.values() {
            unsafe {
                let _ = SetWindowPos(
                    win.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
        }
    }

    fn invalidate_all(&mut self) {
        let preset = self.preset;
        for win in self.windows.values_mut() {
            win.ensure_bitmap(preset);
            unsafe {
                let _ = InvalidateRect(Some(win.hwnd), None, false);
            }
        }
    }

    fn reconcile(&mut self) -> Result<(), String> {
        let monitors = enumerate_monitors();
        if monitors.is_empty() {
            self.destroy_all();
            return Err("no active display monitors found for privacy overlay".to_string());
        }

        // 移除已拔出的显示器遮罩
        let stale: Vec<isize> = self
            .windows
            .keys()
            .copied()
            .filter(|k| !monitors.iter().any(|(m, _)| *m == *k))
            .collect();
        for k in stale {
            if let Some(win) = self.windows.remove(&k) {
                win.destroy();
            }
        }

        for (mon_key, rect) in monitors {
            let w = (rect.right - rect.left).max(1);
            let h = (rect.bottom - rect.top).max(1);
            if let Some(existing) = self.windows.get_mut(&mon_key) {
                if existing.rect != rect {
                    existing.rect = rect;
                    unsafe {
                        let _ = SetWindowPos(
                            existing.hwnd,
                            Some(HWND_TOPMOST),
                            rect.left,
                            rect.top,
                            w,
                            h,
                            SWP_NOACTIVATE,
                        );
                    }
                    existing.ensure_bitmap(self.preset);
                    unsafe {
                        let _ = InvalidateRect(Some(existing.hwnd), None, false);
                    }
                } else {
                    unsafe {
                        let _ = SetWindowPos(
                            existing.hwnd,
                            Some(HWND_TOPMOST),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                        );
                    }
                }
            } else {
                let mut win = create_monitor_window(self.hinstance, rect)?;
                win.ensure_bitmap(self.preset);
                unsafe {
                    let _ = InvalidateRect(Some(win.hwnd), None, false);
                }
                self.windows.insert(mon_key, win);
            }
        }
        Ok(())
    }

    fn destroy_all(&mut self) {
        let drained: Vec<_> = self.windows.drain().map(|(_, w)| w).collect();
        for w in drained {
            w.destroy();
        }
    }
}

thread_local! {
    static THREAD_STATE: RefCell<Option<OverlayState>> = const { RefCell::new(None) };
}

fn enumerate_monitors() -> Vec<(isize, RECT)> {
    unsafe extern "system" fn enum_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        lprc: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        if !lprc.is_null() {
            let list = unsafe { &mut *(lparam.0 as *mut Vec<(isize, RECT)>) };
            list.push((hmon.0 as isize, unsafe { *lprc }));
        }
        BOOL(1)
    }

    let mut list: Vec<(isize, RECT)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_proc),
            LPARAM((&mut list as *mut Vec<(isize, RECT)>) as isize),
        );
    }
    list
}

fn create_monitor_window(hinstance: HINSTANCE, rect: RECT) -> Result<MonitorWindow, String> {
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            CLASS_NAME,
            w!("Airhand Privacy Cover"),
            WS_POPUP,
            rect.left,
            rect.top,
            w,
            h,
            None,
            None,
            Some(hinstance),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW failed for privacy cover: {e}"))?;

    if let Err(e) = unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA) } {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return Err(format!("SetLayeredWindowAttributes failed for privacy cover: {e}"));
    }

    // 采集隐形强制校验：设置 WDA_EXCLUDEFROMCAPTURE (0x11) 并立即回读确认
    let affinity_res = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) };
    let mut actual = 0u32;
    let get_res = unsafe { GetWindowDisplayAffinity(hwnd, &mut actual) };

    if affinity_res.is_err() || get_res.is_err() || actual != WDA_EXCLUDEFROMCAPTURE.0 {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return Err(format!(
            "WDA_EXCLUDEFROMCAPTURE verification failed (set={affinity_res:?}, get={get_res:?}, actual={actual:#x})"
        ));
    }

    if let Err(e) = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            rect.left,
            rect.top,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    } {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return Err(format!("SetWindowPos failed for privacy cover: {e}"));
    }

    Ok(MonitorWindow {
        hwnd,
        rect,
        bitmap: None,
        bmp_size: (0, 0),
        bmp_preset: "",
    })
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    THREAD_STATE.with(|cell| {
        if let Some(st) = cell.borrow().as_ref()
            && !st.contains_hwnd(hwnd)
        {
            st.raise_all_topmost();
        }
    });
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            LRESULT(1)
        }
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            THREAD_STATE.with(|cell| {
                if let Some(st) = cell.borrow().as_ref()
                    && let Some(win) = st.windows.values().find(|w| w.hwnd == hwnd)
                    && let Some(bmp) = win.bitmap
                {
                    unsafe {
                        let mem_dc = CreateCompatibleDC(Some(hdc));
                        if !mem_dc.is_invalid() {
                            let prev = SelectObject(mem_dc, HGDIOBJ(bmp.0));
                            let _ = BitBlt(
                                hdc,
                                0,
                                0,
                                win.width(),
                                win.height(),
                                Some(mem_dc),
                                0,
                                0,
                                SRCCOPY,
                            );
                            SelectObject(mem_dc, prev);
                            let _ = DeleteDC(mem_dc);
                        }
                    }
                }
            });
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            THREAD_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut()
                    && let Err(e) = st.reconcile()
                {
                    warn!("privacy overlay display reconcile failed on WM_DISPLAYCHANGE: {e}");
                }
            });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn run_thread(
    stop: Arc<AtomicBool>,
    pending_preset: Arc<std::sync::Mutex<&'static str>>,
    tid_tx: mpsc::Sender<u32>,
    ready_tx: mpsc::Sender<Result<(), String>>,
) {
    let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
    let _ = tid_tx.send(tid);

    let hmodule = match unsafe { GetModuleHandleW(None) } {
        Ok(m) => HINSTANCE(m.0),
        Err(e) => {
            let _ = ready_tx.send(Err(format!("GetModuleHandleW failed: {e}")));
            return;
        }
    };

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hmodule,
        hCursor: HCURSOR::default(),
        hbrBackground: HBRUSH::default(),
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };

    if unsafe { RegisterClassExW(&wc) } == 0 {
        let _ = ready_tx.send(Err("RegisterClassExW failed for AirhandPrivacyCover".to_string()));
        return;
    }

    let initial_preset = sanitize_privacy_preset(
        *pending_preset.lock().unwrap_or_else(|e| e.into_inner()),
    );
    let mut initial_state = OverlayState {
        hinstance: hmodule,
        preset: initial_preset,
        windows: HashMap::new(),
        was_secure: desktop::input_is_secure(),
    };

    if let Err(e) = initial_state.reconcile() {
        initial_state.destroy_all();
        let _ = unsafe { UnregisterClassW(CLASS_NAME, Some(hmodule)) };
        let _ = ready_tx.send(Err(e));
        return;
    }

    THREAD_STATE.with(|cell| {
        *cell.borrow_mut() = Some(initial_state);
    });

    let hook_flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    let hook_fg = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(win_event_proc),
            0,
            0,
            hook_flags,
        )
    };
    let hook_show = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_REORDER,
            None,
            Some(win_event_proc),
            0,
            0,
            hook_flags,
        )
    };

    info!(preset = initial_preset, "privacy overlay windows activated");
    let _ = ready_tx.send(Ok(()));

    let mut last_reconcile = Instant::now();
    while !stop.load(Ordering::Acquire) {
        let _ = unsafe { MsgWaitForMultipleObjects(None, false, 250, QS_ALLINPUT) };
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_APP_STOP {
                stop.store(true, Ordering::Release);
                unsafe { PostQuitMessage(0) };
                break;
            }
            if msg.message == WM_APP_SET_PRESET {
                let next = sanitize_privacy_preset(
                    *pending_preset.lock().unwrap_or_else(|e| e.into_inner()),
                );
                THREAD_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut()
                        && st.preset != next
                    {
                        st.preset = next;
                        st.invalidate_all();
                        info!(preset = next, "privacy overlay preset updated");
                    }
                });
                continue;
            }
            let _ = unsafe { TranslateMessage(&msg) };
            unsafe { DispatchMessageW(&msg) };
        }
        if !stop.load(Ordering::Acquire) && last_reconcile.elapsed() >= RECONCILE_INTERVAL {
            last_reconcile = Instant::now();
            THREAD_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let secure_now = desktop::input_is_secure();
                    if st.was_secure && !secure_now {
                        if let Err(e) = st.reconcile() {
                            warn!("privacy overlay reconcile failed after secure desktop: {e}");
                        }
                    } else if let Err(e) = st.reconcile() {
                        warn!("privacy overlay periodic reconcile failed: {e}");
                    }
                    st.was_secure = secure_now;
                }
            });
        }
    }

    if !hook_fg.is_invalid() {
        let _ = unsafe { UnhookWinEvent(hook_fg) };
    }
    if !hook_show.is_invalid() {
        let _ = unsafe { UnhookWinEvent(hook_show) };
    }
    THREAD_STATE.with(|cell| {
        if let Some(mut st) = cell.borrow_mut().take() {
            st.destroy_all();
        }
    });
    let _ = unsafe { UnregisterClassW(CLASS_NAME, Some(hmodule)) };
    info!("privacy overlay windows destroyed");
}
