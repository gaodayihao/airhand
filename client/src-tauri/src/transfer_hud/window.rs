//! 原生 Win32 右下角悬浮传输进度卡片窗口（独立 DPI 感知 STA 线程）。
//!
//! 特点：
//! - `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED`：永不抢焦点、不占任务栏；
//! - `360 × 116 px`（按 `GetDpiForWindow` 缩放），定位在主显示器工作区右下角 `16 px` 内边距；
//! - 支持深/浅色系统主题跟随、圆角窗口、双缓冲 GDI 无闪烁绘制、悬停高亮与一键取消/关闭；
//! - 完成后停留 `2.5 秒`、取消/失败停留 `5 秒`，随后平滑淡出隐藏。

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use airhand_link::files::TransferProgressEvent;
use airhand_proto::fs::{FsTransferState, TransferDirection};
use tracing::warn;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateFontW, CreatePen, CreateRoundRectRgn, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_PITCH, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint, FF_DONTCARE, FW_BOLD, FW_NORMAL,
    FW_SEMIBOLD, FillRect, HBITMAP, HBRUSH, HDC, HFONT, HGDIOBJ, HPEN, InvalidateRect, LineTo,
    MoveToEx, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, PtInRect, RoundRect, SRCCOPY,
    SelectObject, SetBkMode, SetTextColor, SetWindowRgn, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    HCURSOR, HWND_TOPMOST, IDC_ARROW, IDC_HAND, KillTimer, LWA_ALPHA, LoadCursorW, MA_NOACTIVATE,
    MSG, PM_NOREMOVE, PeekMessageW, PostQuitMessage, PostThreadMessageW, RegisterClassExW,
    SPI_GETWORKAREA, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetCursor,
    SetLayeredWindowAttributes, SetTimer, SetWindowPos, SystemParametersInfoW, TranslateMessage,
    UnregisterClassW, WM_APP, WM_CLOSE, WM_DISPLAYCHANGE, WM_ERASEBKGND, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT, WM_SETCURSOR, WM_SETTINGCHANGE, WM_TIMER, WM_USER,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::{format_bytes, format_speed, hud_title, progress_percent};

const CLASS_NAME: PCWSTR = w!("AirhandTransferHud");
const BASE_WIDTH: i32 = 360;
const BASE_HEIGHT: i32 = 116;
const BASE_MARGIN: i32 = 16;

const WM_APP_UPDATE: u32 = WM_APP + 1;
const WM_APP_HIDE: u32 = WM_APP + 2;
const WM_APP_STOP: u32 = WM_APP + 3;

const TIMER_AUTO_HIDE: usize = 1;
const TIMER_FADE: usize = 2;
const TIMER_STALE: usize = 3;
const COMPLETED_HOLD_MS: u32 = 2500;
const FAILED_HOLD_MS: u32 = 5000;
const STALE_ACTIVE_MS: u32 = 15_000;
const FADE_INTERVAL_MS: u32 = 25;
const FADE_STEP: u8 = 26;

type CancelFn = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TransferKey {
    direction: TransferDirection,
    clip: u32,
    fetch: u32,
    job_id: Option<u64>,
}

impl From<&TransferProgressEvent> for TransferKey {
    fn from(ev: &TransferProgressEvent) -> Self {
        Self {
            direction: ev.direction,
            clip: ev.clip,
            fetch: ev.fetch,
            job_id: ev.job_id,
        }
    }
}

enum PendingCmd {
    Update {
        event: TransferProgressEvent,
        on_cancel: Option<CancelFn>,
    },
    Hide,
}

struct HudRuntime {
    thread_id: u32,
    pending: Arc<Mutex<Option<PendingCmd>>>,
    thread: Option<JoinHandle<()>>,
}

static RUNTIME: Mutex<Option<HudRuntime>> = Mutex::new(None);

fn ensure_runtime() -> Option<(u32, Arc<Mutex<Option<PendingCmd>>>)> {
    let mut guard = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(rt) = guard.as_ref() {
        return Some((rt.thread_id, rt.pending.clone()));
    }

    let pending = Arc::new(Mutex::new(None));
    let pending_c = pending.clone();
    let (tid_tx, tid_rx) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("airhand-transfer-hud".into())
        .spawn(move || {
            crate::host::dpi_aware(|| run_thread(pending_c, tid_tx));
        })
        .map_err(|e| warn!("failed to spawn transfer HUD thread: {e}"))
        .ok()?;

    let thread_id = match tid_rx.recv_timeout(Duration::from_secs(2)) {
        Ok(id) if id != 0 => id,
        _ => {
            warn!("timed out waiting for transfer HUD thread initialization");
            return None;
        }
    };

    *guard = Some(HudRuntime {
        thread_id,
        pending: pending.clone(),
        thread: Some(thread),
    });
    Some((thread_id, pending))
}

pub(super) fn update(event: TransferProgressEvent, on_cancel: Option<CancelFn>) {
    let Some((tid, pending)) = ensure_runtime() else {
        return;
    };
    *pending.lock().unwrap_or_else(|e| e.into_inner()) = Some(PendingCmd::Update {
        event,
        on_cancel,
    });
    unsafe {
        let _ = PostThreadMessageW(tid, WM_APP_UPDATE, WPARAM(0), LPARAM(0));
    }
}

pub(super) fn hide() {
    let guard = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    let Some(rt) = guard.as_ref() else {
        return;
    };
    *rt.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some(PendingCmd::Hide);
    unsafe {
        let _ = PostThreadMessageW(rt.thread_id, WM_APP_HIDE, WPARAM(0), LPARAM(0));
    }
}

pub(super) fn shutdown() {
    let rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(mut rt) = rt {
        unsafe {
            let _ = PostThreadMessageW(rt.thread_id, WM_APP_STOP, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = rt.thread.take() {
            let _ = t.join();
        }
    }
}

struct HudState {
    hwnd: HWND,
    event: Option<TransferProgressEvent>,
    on_cancel: Option<CancelFn>,
    cancels: HashMap<TransferKey, CancelFn>,
    dismissed_key: Option<TransferKey>,
    close_rect: RECT,
    close_hovered: bool,
    tracking_leave: bool,
    visible: bool,
    alpha: u8,
    fading: bool,
    dark: bool,
    win11_corners: bool,
}

thread_local! {
    static HUD_STATE: RefCell<Option<HudState>> = const { RefCell::new(None) };
}

impl HudState {
    fn scale(&self, px: i32) -> i32 {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        let dpi = if dpi == 0 { 96 } else { dpi as i32 };
        (px * dpi + 48) / 96
    }

    fn apply_position_and_show(&mut self, show: bool) {
        let w = self.scale(BASE_WIDTH);
        let h = self.scale(BASE_HEIGHT);
        let margin = self.scale(BASE_MARGIN);

        let mut area = RECT::default();
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&mut area as *mut RECT).cast()),
                Default::default(),
            )
        }
        .is_ok();
        let (x, y) = if ok {
            (area.right - w - margin, area.bottom - h - margin)
        } else {
            (margin, margin)
        };

        let btn_size = self.scale(24);
        let pad_x = self.scale(14);
        let pad_top = self.scale(10);
        self.close_rect = RECT {
            left: w - pad_x - btn_size,
            top: pad_top,
            right: w - pad_x,
            bottom: pad_top + btn_size,
        };

        if !self.win11_corners {
            let radius = self.scale(12);
            unsafe {
                let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, radius, radius);
                let _ = SetWindowRgn(self.hwnd, Some(rgn), true);
            }
        }

        let flags = if show {
            SWP_NOACTIVATE | SWP_SHOWWINDOW
        } else {
            SWP_NOACTIVATE
        };
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, flags);
        }
        if show {
            self.visible = true;
        }
    }

    fn stop_timers(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_AUTO_HIDE);
            let _ = KillTimer(Some(self.hwnd), TIMER_FADE);
            let _ = KillTimer(Some(self.hwnd), TIMER_STALE);
        }
        self.fading = false;
    }

    fn set_alpha(&mut self, alpha: u8) {
        self.alpha = alpha;
        unsafe {
            let _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), alpha, LWA_ALPHA);
        }
    }

    fn hide_now(&mut self) {
        self.stop_timers();
        self.visible = false;
        self.close_hovered = false;
        self.tracking_leave = false;
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn apply_update(&mut self, event: TransferProgressEvent, on_cancel: Option<CancelFn>) {
        let key = TransferKey::from(&event);
        if self.dismissed_key == Some(key) {
            return;
        }
        if self.dismissed_key.is_some() {
            self.dismissed_key = None;
        }
        if let Some(cb) = on_cancel {
            self.cancels.insert(key, cb.clone());
            self.on_cancel = Some(cb);
        } else {
            self.on_cancel = self.cancels.get(&key).cloned();
        }
        if event.state != FsTransferState::Active {
            self.cancels.remove(&key);
            if self.cancels.len() > 16 {
                self.cancels.clear();
            }
        }

        self.dark = system_dark();
        self.stop_timers();
        self.set_alpha(255);
        let state = event.state;
        self.event = Some(event);
        self.apply_position_and_show(true);

        match state {
            FsTransferState::Active => {
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_STALE, STALE_ACTIVE_MS, None);
                }
            }
            FsTransferState::Completed => {
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_AUTO_HIDE, COMPLETED_HOLD_MS, None);
                }
            }
            FsTransferState::Cancelled | FsTransferState::Failed => {
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_AUTO_HIDE, FAILED_HOLD_MS, None);
                }
            }
            _ => {}
        }

        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn start_fade(&mut self) {
        self.fading = true;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_AUTO_HIDE);
            SetTimer(Some(self.hwnd), TIMER_FADE, FADE_INTERVAL_MS, None);
        }
    }

    fn step_fade(&mut self) {
        if !self.fading {
            return;
        }
        if self.alpha <= FADE_STEP {
            self.hide_now();
        } else {
            self.set_alpha(self.alpha - FADE_STEP);
        }
    }

    fn trigger_cancel_or_close(&mut self) {
        let is_active = self
            .event
            .as_ref()
            .is_some_and(|e| e.state == FsTransferState::Active);
        if is_active {
            if let Some(cb) = self.on_cancel.take() {
                cb();
            }
            if let Some(ev) = self.event.as_mut() {
                let key = TransferKey::from(&*ev);
                self.dismissed_key = Some(key);
                self.cancels.remove(&key);
                ev.state = FsTransferState::Cancelled;
                ev.speed_bps = 0;
            }
            self.stop_timers();
            self.set_alpha(255);
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_AUTO_HIDE, COMPLETED_HOLD_MS, None);
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        } else {
            if let Some(ev) = self.event.as_ref() {
                self.dismissed_key = Some(TransferKey::from(ev));
            }
            self.hide_now();
        }
    }

    fn mark_stale_failed(&mut self) {
        let Some(ev) = self.event.as_mut() else {
            return;
        };
        if ev.state != FsTransferState::Active {
            return;
        }
        let key = TransferKey::from(&*ev);
        self.cancels.remove(&key);
        self.on_cancel = None;
        ev.state = FsTransferState::Failed;
        ev.speed_bps = 0;
        self.stop_timers();
        self.set_alpha(255);
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_AUTO_HIDE, FAILED_HOLD_MS, None);
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }
}

fn system_dark() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let Ok(key) = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
    else {
        return true;
    };
    let light: u32 = key.get_value("AppsUseLightTheme").unwrap_or(0);
    light == 0
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

struct Palette {
    bg: COLORREF,
    border: COLORREF,
    text: COLORREF,
    muted: COLORREF,
    track: COLORREF,
    accent: COLORREF,
    close_hover_bg: COLORREF,
    close_fg: COLORREF,
}

fn palette(dark: bool, state: FsTransferState) -> Palette {
    let accent = match state {
        FsTransferState::Completed => rgb(34, 197, 94),
        FsTransferState::Cancelled | FsTransferState::Failed => rgb(239, 68, 68),
        _ => rgb(59, 130, 246),
    };
    if dark {
        Palette {
            bg: rgb(28, 29, 34),
            border: rgb(56, 59, 68),
            text: rgb(243, 244, 246),
            muted: rgb(156, 163, 175),
            track: rgb(49, 52, 61),
            accent,
            close_hover_bg: rgb(55, 58, 68),
            close_fg: rgb(196, 201, 210),
        }
    } else {
        Palette {
            bg: rgb(252, 252, 253),
            border: rgb(220, 223, 230),
            text: rgb(24, 24, 27),
            muted: rgb(107, 114, 128),
            track: rgb(229, 231, 235),
            accent,
            close_hover_bg: rgb(236, 238, 242),
            close_fg: rgb(75, 85, 99),
        }
    }
}

fn make_font(height: i32, weight: i32) -> HFONT {
    let face: Vec<u16> = "Microsoft YaHei UI"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH.0 as u32 | FF_DONTCARE.0 as u32,
            PCWSTR(face.as_ptr()),
        )
    }
}

fn draw_text_line(hdc: HDC, text: &str, mut rect: RECT, color: COLORREF, flags: u32) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }
    unsafe {
        SetTextColor(hdc, color);
        let _ = DrawTextW(
            hdc,
            &mut wide,
            &mut rect,
            windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT(flags),
        );
    }
}

fn paint_hud(st: &HudState, hdc: HDC, client: RECT) {
    let w = (client.right - client.left).max(1);
    let h = (client.bottom - client.top).max(1);
    let mem_dc = unsafe { CreateCompatibleDC(Some(hdc)) };
    let bmp: HBITMAP = unsafe { CreateCompatibleBitmap(hdc, w, h) };
    let old_bmp = unsafe { SelectObject(mem_dc, HGDIOBJ(bmp.0)) };

    let state = st
        .event
        .as_ref()
        .map_or(FsTransferState::Active, |e| e.state);
    let pal = palette(st.dark, state);

    unsafe {
        let bg_brush = CreateSolidBrush(pal.bg);
        let border_pen = CreatePen(PS_SOLID, 1, pal.border);
        let old_brush = SelectObject(mem_dc, HGDIOBJ(bg_brush.0));
        let old_pen = SelectObject(mem_dc, HGDIOBJ(border_pen.0));
        FillRect(mem_dc, &client, bg_brush);
        let radius = st.scale(12);
        let _ = RoundRect(mem_dc, 0, 0, w, h, radius, radius);
        SelectObject(mem_dc, old_pen);
        SelectObject(mem_dc, old_brush);
        let _ = DeleteObject(HGDIOBJ(border_pen.0));
        let _ = DeleteObject(HGDIOBJ(bg_brush.0));
        SetBkMode(mem_dc, TRANSPARENT);
    }

    let pad_x = st.scale(16);
    let title_font = make_font(st.scale(13), FW_SEMIBOLD.0 as i32);
    let name_font = make_font(st.scale(13), FW_NORMAL.0 as i32);
    let meta_font = make_font(st.scale(11), FW_NORMAL.0 as i32);
    let badge_font = make_font(st.scale(11), FW_BOLD.0 as i32);

    // 1. 左上角状态圆点/箭头图标 + 标题
    let badge_size = st.scale(20);
    let badge_x = pad_x;
    let badge_y = st.scale(12);
    unsafe {
        let badge_brush = CreateSolidBrush(pal.accent);
        let badge_pen = CreatePen(PS_SOLID, 1, pal.accent);
        let old_b = SelectObject(mem_dc, HGDIOBJ(badge_brush.0));
        let old_p = SelectObject(mem_dc, HGDIOBJ(badge_pen.0));
        let _ = RoundRect(
            mem_dc,
            badge_x,
            badge_y,
            badge_x + badge_size,
            badge_y + badge_size,
            st.scale(6),
            st.scale(6),
        );
        SelectObject(mem_dc, old_p);
        SelectObject(mem_dc, old_b);
        let _ = DeleteObject(HGDIOBJ(badge_pen.0));
        let _ = DeleteObject(HGDIOBJ(badge_brush.0));
    }

    let glyph = match (state, st.event.as_ref().map(|e| e.direction)) {
        (FsTransferState::Completed, _) => "✓",
        (FsTransferState::Cancelled | FsTransferState::Failed, _) => "!",
        (_, Some(TransferDirection::Send)) => "↑",
        _ => "↓",
    };
    let old_font = unsafe { SelectObject(mem_dc, HGDIOBJ(badge_font.0)) };
    draw_text_line(
        mem_dc,
        glyph,
        RECT {
            left: badge_x,
            top: badge_y,
            right: badge_x + badge_size,
            bottom: badge_y + badge_size,
        },
        rgb(255, 255, 255),
        DT_SINGLELINE.0 | DT_VCENTER.0 | windows::Win32::Graphics::Gdi::DT_CENTER.0 | DT_NOPREFIX.0,
    );

    if let Some(ev) = &st.event {
        let title = hud_title(ev.direction, ev.job_id.is_none(), ev.state);
        unsafe { SelectObject(mem_dc, HGDIOBJ(title_font.0)) };
        draw_text_line(
            mem_dc,
            &title,
            RECT {
                left: badge_x + badge_size + st.scale(8),
                top: st.scale(11),
                right: st.close_rect.left - st.scale(8),
                bottom: st.scale(33),
            },
            pal.text,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
        );

        // 2. 文件名（单行省略）
        unsafe { SelectObject(mem_dc, HGDIOBJ(name_font.0)) };
        draw_text_line(
            mem_dc,
            &ev.file_name,
            RECT {
                left: pad_x,
                top: st.scale(40),
                right: w - pad_x,
                bottom: st.scale(62),
            },
            pal.muted,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
        );

        // 3. 进度条
        let bar_top = st.scale(68);
        let bar_h = st.scale(6);
        let bar_w = (w - pad_x * 2).max(1);
        let pct = match ev.state {
            FsTransferState::Completed => 100,
            _ => progress_percent(ev.done_bytes, ev.total_bytes),
        };
        unsafe {
            let track_brush = CreateSolidBrush(pal.track);
            let track_pen = CreatePen(PS_SOLID, 1, pal.track);
            let old_b = SelectObject(mem_dc, HGDIOBJ(track_brush.0));
            let old_p = SelectObject(mem_dc, HGDIOBJ(track_pen.0));
            let _ = RoundRect(
                mem_dc,
                pad_x,
                bar_top,
                pad_x + bar_w,
                bar_top + bar_h,
                bar_h,
                bar_h,
            );
            SelectObject(mem_dc, old_p);
            SelectObject(mem_dc, old_b);
            let _ = DeleteObject(HGDIOBJ(track_pen.0));
            let _ = DeleteObject(HGDIOBJ(track_brush.0));

            let fill_w = if ev.total_bytes == 0 && ev.state == FsTransferState::Active {
                bar_w / 3
            } else {
                ((bar_w as i64 * pct as i64) / 100) as i32
            };
            if fill_w > 0 {
                let fill_w = fill_w.max(bar_h).min(bar_w);
                let fill_brush = CreateSolidBrush(pal.accent);
                let fill_pen = CreatePen(PS_SOLID, 1, pal.accent);
                let old_b = SelectObject(mem_dc, HGDIOBJ(fill_brush.0));
                let old_p = SelectObject(mem_dc, HGDIOBJ(fill_pen.0));
                let _ = RoundRect(
                    mem_dc,
                    pad_x,
                    bar_top,
                    pad_x + fill_w,
                    bar_top + bar_h,
                    bar_h,
                    bar_h,
                );
                SelectObject(mem_dc, old_p);
                SelectObject(mem_dc, old_b);
                let _ = DeleteObject(HGDIOBJ(fill_pen.0));
                let _ = DeleteObject(HGDIOBJ(fill_brush.0));
            }
        }

        // 4. 底部左侧容量统计 & 右侧实时速率/百分比
        unsafe { SelectObject(mem_dc, HGDIOBJ(meta_font.0)) };
        let size_text = if ev.total_bytes > 0 {
            format!(
                "{} / {}",
                format_bytes(ev.done_bytes),
                format_bytes(ev.total_bytes)
            )
        } else {
            format_bytes(ev.done_bytes)
        };
        draw_text_line(
            mem_dc,
            &size_text,
            RECT {
                left: pad_x,
                top: st.scale(82),
                right: w / 2 + st.scale(20),
                bottom: st.scale(102),
            },
            pal.muted,
            DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0 | DT_NOPREFIX.0,
        );

        let right_text = match ev.state {
            FsTransferState::Completed => format!("{} · 100%", format_speed(ev.speed_bps)),
            FsTransferState::Cancelled => tr!("已取消", "Cancelled"),
            FsTransferState::Failed => tr!("失败", "Failed"),
            _ if ev.total_bytes > 0 => format!("{} · {}%", format_speed(ev.speed_bps), pct),
            _ => format_speed(ev.speed_bps),
        };
        draw_text_line(
            mem_dc,
            &right_text,
            RECT {
                left: w / 2 - st.scale(10),
                top: st.scale(82),
                right: w - pad_x,
                bottom: st.scale(102),
            },
            if matches!(
                ev.state,
                FsTransferState::Completed | FsTransferState::Cancelled | FsTransferState::Failed
            ) {
                pal.accent
            } else {
                pal.text
            },
            DT_RIGHT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0,
        );
    }

    // 5. 右上角取消/关闭按钮（×）
    unsafe {
        if st.close_hovered {
            let hover_brush = CreateSolidBrush(pal.close_hover_bg);
            let hover_pen = CreatePen(PS_SOLID, 1, pal.close_hover_bg);
            let old_b = SelectObject(mem_dc, HGDIOBJ(hover_brush.0));
            let old_p = SelectObject(mem_dc, HGDIOBJ(hover_pen.0));
            let _ = RoundRect(
                mem_dc,
                st.close_rect.left,
                st.close_rect.top,
                st.close_rect.right,
                st.close_rect.bottom,
                st.scale(6),
                st.scale(6),
            );
            SelectObject(mem_dc, old_p);
            SelectObject(mem_dc, old_b);
            let _ = DeleteObject(HGDIOBJ(hover_pen.0));
            let _ = DeleteObject(HGDIOBJ(hover_brush.0));
        }

        let x_pen: HPEN = CreatePen(PS_SOLID, st.scale(1).max(1), pal.close_fg);
        let old_p = SelectObject(mem_dc, HGDIOBJ(x_pen.0));
        let cx = (st.close_rect.left + st.close_rect.right) / 2;
        let cy = (st.close_rect.top + st.close_rect.bottom) / 2;
        let r = st.scale(4);
        let _ = MoveToEx(mem_dc, cx - r, cy - r, None);
        let _ = LineTo(mem_dc, cx + r + 1, cy + r + 1);
        let _ = MoveToEx(mem_dc, cx + r, cy - r, None);
        let _ = LineTo(mem_dc, cx - r - 1, cy + r + 1);
        SelectObject(mem_dc, old_p);
        let _ = DeleteObject(HGDIOBJ(x_pen.0));
    }

    unsafe {
        SelectObject(mem_dc, old_font);
        let _ = DeleteObject(HGDIOBJ(title_font.0));
        let _ = DeleteObject(HGDIOBJ(name_font.0));
        let _ = DeleteObject(HGDIOBJ(meta_font.0));
        let _ = DeleteObject(HGDIOBJ(badge_font.0));

        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem_dc);
    }
}

fn lparam_point(lparam: LPARAM) -> POINT {
    let raw = lparam.0 as usize as u32;
    POINT {
        x: (raw & 0xFFFF) as i16 as i32,
        y: ((raw >> 16) & 0xFFFF) as i16 as i32,
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            let over_close = HUD_STATE.with(|cell| {
                cell.borrow().as_ref().is_some_and(|st| st.close_hovered)
            });
            let id = if over_close { IDC_HAND } else { IDC_ARROW };
            if let Ok(cur) = unsafe { LoadCursorW(None, id) } {
                unsafe { SetCursor(Some(cur)) };
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEMOVE => {
            let pt = lparam_point(lparam);
            HUD_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if !st.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        if unsafe { TrackMouseEvent(&mut tme) }.is_ok() {
                            st.tracking_leave = true;
                        }
                    }
                    let hovered = unsafe { PtInRect(&st.close_rect, pt) }.as_bool();
                    if hovered != st.close_hovered {
                        st.close_hovered = hovered;
                        unsafe {
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            HUD_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.tracking_leave = false;
                    if st.close_hovered {
                        st.close_hovered = false;
                        unsafe {
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let pt = lparam_point(lparam);
            HUD_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut()
                    && unsafe { PtInRect(&st.close_rect, pt) }.as_bool()
                {
                    st.trigger_cancel_or_close();
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            HUD_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    match wparam.0 {
                        TIMER_AUTO_HIDE => st.start_fade(),
                        TIMER_FADE => st.step_fade(),
                        TIMER_STALE => st.mark_stale_failed(),
                        _ => {}
                    }
                }
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            HUD_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.hide_now();
                }
            });
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            HUD_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.dark = system_dark();
                    if st.visible {
                        st.apply_position_and_show(false);
                        unsafe {
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let mut client = RECT::default();
            unsafe {
                let _ = GetClientRect(hwnd, &mut client);
            }
            HUD_STATE.with(|cell| {
                if let Some(st) = cell.borrow().as_ref() {
                    paint_hud(st, hdc, client);
                }
            });
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn run_thread(pending: Arc<Mutex<Option<PendingCmd>>>, tid_tx: mpsc::Sender<u32>) {
    let mut msg = MSG::default();
    unsafe {
        // 先建立消息队列，再向外发线程 ID
        let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
    }

    let hmodule = match unsafe { GetModuleHandleW(None) } {
        Ok(m) => HINSTANCE(m.0),
        Err(e) => {
            warn!("transfer HUD GetModuleHandleW failed: {e}");
            let _ = tid_tx.send(0);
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
        warn!("RegisterClassExW failed for AirhandTransferHud");
        let _ = tid_tx.send(0);
        return;
    }

    let hwnd = match unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            CLASS_NAME,
            w!("Airhand File Transfer"),
            WS_POPUP,
            0,
            0,
            BASE_WIDTH,
            BASE_HEIGHT,
            None,
            None,
            Some(hmodule),
            None,
        )
    } {
        Ok(h) => h,
        Err(e) => {
            warn!("CreateWindowExW failed for AirhandTransferHud: {e}");
            unsafe {
                let _ = UnregisterClassW(CLASS_NAME, Some(hmodule));
            }
            let _ = tid_tx.send(0);
            return;
        }
    };

    let _ = unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA) };
    let corner = DWMWCP_ROUND;
    let win11_corners = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    }
    .is_ok();

    HUD_STATE.with(|cell| {
        *cell.borrow_mut() = Some(HudState {
            hwnd,
            event: None,
            on_cancel: None,
            cancels: HashMap::new(),
            dismissed_key: None,
            close_rect: RECT::default(),
            close_hovered: false,
            tracking_leave: false,
            visible: false,
            alpha: 255,
            fading: false,
            dark: system_dark(),
            win11_corners,
        });
    });

    let tid = unsafe { GetCurrentThreadId() };
    let _ = tid_tx.send(tid);

    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.hwnd.is_invalid() {
                match msg.message {
                    WM_APP_UPDATE | WM_APP_HIDE => {
                        let cmd = pending.lock().unwrap_or_else(|e| e.into_inner()).take();
                        if let Some(cmd) = cmd {
                            HUD_STATE.with(|cell| {
                                if let Some(st) = cell.borrow_mut().as_mut() {
                                    match cmd {
                                        PendingCmd::Update { event, on_cancel } => {
                                            st.apply_update(event, on_cancel);
                                        }
                                        PendingCmd::Hide => st.hide_now(),
                                    }
                                }
                            });
                        }
                        continue;
                    }
                    WM_APP_STOP => {
                        PostQuitMessage(0);
                        continue;
                    }
                    _ => {}
                }
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        HUD_STATE.with(|cell| {
            if let Some(mut st) = cell.borrow_mut().take() {
                st.stop_timers();
                let _ = DestroyWindow(st.hwnd);
            }
        });
        let _ = UnregisterClassW(CLASS_NAME, Some(hmodule));
    }
}
