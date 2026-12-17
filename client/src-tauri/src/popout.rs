//! 弹出窗口：控制台把对方的一个显示器放到单独的窗口里（多屏，见界面的 `client/src/lib/popout.ts`）。
//! 本机也有好几个显示器时，一个窗口放一个显示器，各自全屏。
//!
//! 界面用 `window.open("about:blank#popout-…")` 打开。Tauri 默认不让网页开新窗口，控制台窗口的
//! `on_new_window`（[`on_new_window`]）把它建成一个普通的 Tauri 窗口，和控制台共用同一个 WebView 环境：
//! 两边的网页互相能访问，窗口里的东西都由控制台建、控制台管（画面也还是控制台的 Worker 画的，
//! 不用另外连一次对方）。
//!
//! 网址 # 后面是界面选好的窗口 label：之后全屏、关闭都由控制台按它调这里的命令
//! （网页全屏不会让 WebView2 的窗口变大；`window.close()` 在 macOS 上没有反应，在 Linux 上只关掉网页、留下空窗口）。
//!
//! 弹出的窗口是无边框的（Windows / Linux：`decorations(false)`；macOS：Overlay 标题栏，红绿灯留在左上角），
//! 顶栏由界面自己画（`PopoutView.tsx`：显示器标签、信号、窗口按钮）。全屏就是窗口本身的全屏：没有控制台那样
//! 被拖动边缘改大小拦住顶端的问题（见 [`crate::fullscreen`]）。macOS 上是系统全屏（单独的桌面空间）。
//!
//! 拖出与拖回：
//! * 界面在主窗口的显示器标签上拖出时用 `popout-at-…` 开头的 label 开窗口（不用额外的命令，没有先后顺序的问题），
//!   新窗口居中放在松手时的鼠标位置（[`place_at`]），否则照旧放到副屏居中（[`place`]）；
//! * 在弹出窗口的顶栏上按下时界面调 [`start_dragging`]：系统接管窗口的移动，后台线程盯着鼠标：
//!   鼠标进入主窗口第二行（界面用 [`set_dock_hotzone`] 上报的矩形）时给控制台发 `popout-dock-hover`，松手时仍在里面就发
//!   `popout-dock-drop`（控制台把这个显示器放回主窗口）。热区全部换算成物理像素（主窗口和弹出窗口的缩放可能不同）；
//! * 窗口最小化 / 还原时给控制台发 `popout-minimized`（最小化的显示器不再向对方要画面）。
//! 显示器弹窗带系统标题栏。远程应用的画面本身已有标题栏，直接作为无边框的本地顶层窗口。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::webview::{Color, NewWindowFeatures, NewWindowResponse};
use tauri::{
    AppHandle, Emitter, Manager, Monitor, PhysicalPosition, PhysicalSize, Url, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tracing::warn;

/// 弹出窗口的 label 都以它开头（界面在网址的 # 后面给出完整的 label）
const PREFIX: &str = "popout-";
const APP_PREFIX: &str = "popout-app-";
/// 新窗口占它所在显示器可用区域的多少
const SHARE: f64 = 0.8;
/// label 里 `popout-` 后面以它开头：窗口放在鼠标位置（从标签拖出来的），不是副屏居中
const AT_CURSOR: &str = "at-";
/// 盯着拖动中的弹出窗口的间隔
const DRAG_POLL: Duration = Duration::from_millis(30);
/// 非 Windows：窗口位置停下来这么久就当作松手了
const DRAG_STILL: Duration = Duration::from_millis(300);
/// 非 Windows：按下之后一直没动，等这么久就放弃
const DRAG_IDLE: Duration = Duration::from_millis(1500);

/// 主窗口第二行的位置（CSS 像素，相对主窗口的客户区）：弹出窗口拖到这里松手就合并回主窗口
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct DockRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

static HOTZONE: Mutex<Option<DockRect>> = Mutex::new(None);
/// 正在被拖动的弹出窗口（同时只会拖一个）和上一次的命中状态
static DRAG: Mutex<Option<(String, bool)>> = Mutex::new(None);
/// 各弹出窗口上一次告诉控制台的最小化状态（变了才告诉）
static MINIMIZED: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);

#[derive(Clone, Serialize)]
struct DockHover<'a> {
    active: bool,
    label: &'a str,
}

#[derive(Clone, Serialize)]
struct DockDrop<'a> {
    label: &'a str,
}

#[derive(Clone, Serialize)]
struct MinimizedEvent<'a> {
    label: &'a str,
    minimized: bool,
}

/// 控制台窗口里的网页要开新窗口：只认界面开的弹出窗口（`about:blank#popout-…`），别的一律不开
pub fn on_new_window(
    app: &AppHandle,
    url: Url,
    features: NewWindowFeatures,
) -> NewWindowResponse<tauri::Wry> {
    let Some(label) = label_of(&url) else {
        warn!(%url, "refusing to open a window");
        return NewWindowResponse::Deny;
    };
    if app.get_webview_window(&label).is_some() {
        warn!(label, "popout window already exists");
        return NewWindowResponse::Deny;
    }
    let at_cursor = label
        .strip_prefix(PREFIX)
        .is_some_and(|r| r.starts_with(AT_CURSOR));
    let application = label.starts_with(APP_PREFIX);
    let size = features.size().filter(|_| application);
    let (min_w, min_h) = if application {
        (64., 40.)
    } else {
        (480., 300.)
    };
    // 先不显示：摆好位置再显示，免得先在控制台上面闪一下
    let builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(blank()))
        // 和控制台共用 WebView 的环境（Windows）、配置（macOS）、关联的 webview（Linux），界面才能访问它
        .window_features(features)
        .title("Airhand")
        .decorations(cfg!(target_os = "macos") && !application)
        .min_inner_size(min_w, min_h)
        .visible(false)
        .disable_drag_drop_handler()
        .background_color(Color(5, 6, 10, 255))
        .theme(Some(tauri::Theme::Dark))
        // 标题由界面写在网页的 <title> 里（哪台电脑的第几个显示器，跟着界面语言）
        .on_document_title_changed(|window, title| {
            let _ = window.set_title(&title);
        });
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);
    // 控制台是隐私模式（InPrivate）：弹出窗口要和它在同一个配置里，WebView2 才肯把它当作 window.open 的结果
    #[cfg(windows)]
    let builder = builder.incognito(true);
    match builder.build() {
        Ok(window) => {
            let cursor = (!application && at_cursor)
                .then(|| app.cursor_position().ok())
                .flatten();
            match cursor {
                Some(c) => place_at(&window, c.x, c.y),
                None => place(app, &window),
            }
            watch_events(app, &window);
            let _ = window.show();
            let _ = window.set_focus();
            NewWindowResponse::Create { window }
        }
        Err(e) => {
            warn!("can't open a popout window: {e}");
            NewWindowResponse::Deny
        }
    }
}

fn blank() -> Url {
    Url::parse("about:blank").expect("about:blank is a valid URL")
}

/// `about:blank#popout-xxx` 里的 label（只允许小写字母、数字和 -，不太长）
fn label_of(url: &Url) -> Option<String> {
    if url.scheme() != "about" || url.path() != "blank" {
        return None;
    }
    let label = url.fragment()?;
    let rest = label.strip_prefix(PREFIX)?;
    let ok = !rest.is_empty()
        && label.len() <= 64
        && rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    ok.then(|| label.to_owned())
}

/// 界面给的 label 对应的弹出窗口（不是弹出窗口的 label 一律当作没有：这些命令不能拿来操作控制台）
pub fn window(app: &AppHandle, label: &str) -> Option<WebviewWindow> {
    if !label.starts_with(PREFIX) {
        return None;
    }
    app.get_webview_window(label)
}

/// 关掉所有弹出窗口（控制台关掉了、程序退出）
pub fn close_all(app: &AppHandle) {
    for (label, window) in app.webview_windows() {
        if label.starts_with(PREFIX) {
            let _ = window.destroy();
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct CanvasRect {
    pub stream: u8,
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WindowCanvasTargets {
    pub label: String,
    pub rects: Vec<CanvasRect>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum GlobalPointerResult {
    Hit { stream: u8, x: f64, y: f64 },
    Overflow { stream: u8, nx: f64, ny: f64 },
}

#[derive(Debug, Clone)]
struct PhysicalCanvasRect<'a> {
    label: &'a str,
    stream: u8,
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}

fn locate_in_physical_rects(
    pt_x: f64,
    pt_y: f64,
    rects: &[PhysicalCanvasRect<'_>],
    source_label: Option<&str>,
    source_stream: Option<u8>,
) -> Option<GlobalPointerResult> {
    let mut source_rect: Option<&PhysicalCanvasRect<'_>> = None;
    for r in rects {
        if source_rect.is_none()
            && source_label.is_some_and(|l| l == r.label)
            && source_stream.is_none_or(|s| s == r.stream)
        {
            source_rect = Some(r);
        }
        let w = r.width.max(1.0);
        let h = r.height.max(1.0);
        if pt_x >= r.left && pt_x <= r.left + w && pt_y >= r.top && pt_y <= r.top + h {
            return Some(GlobalPointerResult::Hit {
                stream: r.stream,
                x: ((pt_x - r.left) / w).clamp(0.0, 1.0),
                y: ((pt_y - r.top) / h).clamp(0.0, 1.0),
            });
        }
    }
    let src = source_rect.or_else(|| {
        source_label.and_then(|l| rects.iter().find(|r| r.label == l))
    })?;
    let w = src.width.max(1.0);
    let h = src.height.max(1.0);
    Some(GlobalPointerResult::Overflow {
        stream: src.stream,
        nx: (pt_x - src.left) / w,
        ny: (pt_y - src.top) / h,
    })
}

/// 查询当前全局物理光标是否落在主窗或任意弹出窗口的远程画面矩形内，否则返回相对起始画布的未截断越界比例坐标。
#[cfg(windows)]
pub fn locate_global_pointer(
    app: &AppHandle,
    targets: &[WindowCanvasTargets],
    source_label: Option<&str>,
    source_stream: Option<u8>,
) -> Option<GlobalPointerResult> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut pt = POINT::default();
    unsafe { GetCursorPos(&mut pt) }.ok()?;

    let mut physical = Vec::new();
    for target in targets {
        if target.label != crate::CONSOLE && !target.label.starts_with(PREFIX) {
            continue;
        }
        let Some(win) = app.get_webview_window(&target.label) else {
            continue;
        };
        let Ok(pos) = win.inner_position() else {
            continue;
        };
        let Ok(scale) = win.scale_factor() else {
            continue;
        };
        for r in &target.rects {
            physical.push(PhysicalCanvasRect {
                label: &target.label,
                stream: r.stream,
                left: pos.x as f64 + r.left * scale,
                top: pos.y as f64 + r.top * scale,
                width: (r.width * scale).max(1.0),
                height: (r.height * scale).max(1.0),
            });
        }
    }

    locate_in_physical_rects(
        f64::from(pt.x),
        f64::from(pt.y),
        &physical,
        source_label,
        source_stream,
    )
}

#[cfg(not(windows))]
pub fn locate_global_pointer(
    _app: &AppHandle,
    _targets: &[WindowCanvasTargets],
    _source_label: Option<&str>,
    _source_stream: Option<u8>,
) -> Option<GlobalPointerResult> {
    None
}

/// 弹出窗口移动（拖动中的合并判断由 [`start_dragging`] 的线程做，这里不用管）、大小变了（最小化 / 还原）、关掉了
fn watch_events(app: &AppHandle, window: &WebviewWindow) {
    let handle = app.clone();
    let label = window.label().to_owned();
    let w = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Resized(_) => {
            let minimized = w.is_minimized().unwrap_or(false);
            let before = MINIMIZED
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(label.clone(), minimized)
                .unwrap_or(false);
            // 变了才告诉控制台（窗口刚建好时的第一个 Resized 是"没最小化"，不算变）
            if before != minimized {
                let _ = handle.emit_to(
                    crate::CONSOLE,
                    "popout-minimized",
                    MinimizedEvent {
                        label: &label,
                        minimized,
                    },
                );
            }
        }
        WindowEvent::Destroyed => {
            if let Some(all) = MINIMIZED
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut()
            {
                all.remove(&label);
            }
            let mut drag = DRAG.lock().unwrap_or_else(|e| e.into_inner());
            if drag.as_ref().is_some_and(|(l, _)| l == &label) {
                *drag = None;
                drop(drag);
                emit_hover(&handle, &label, false);
            }
        }
        _ => {}
    });
}

/// 控制台上报主窗口第二行的位置（CSS 像素，相对主窗口客户区）；没有（不在会话页、全屏收起）时传 `None`
pub fn set_dock_hotzone(rect: Option<DockRect>) {
    *HOTZONE.lock().unwrap_or_else(|e| e.into_inner()) = rect;
}

/// 光标（物理像素）在不在主窗口的热区里。热区是主窗口客户区里的 CSS 像素，按主窗口的缩放换算成物理像素
fn hotzone_hit(cursor: (f64, f64), main_origin: (f64, f64), scale: f64, rect: &DockRect) -> bool {
    let left = main_origin.0 + rect.left * scale;
    let top = main_origin.1 + rect.top * scale;
    let right = left + rect.width * scale;
    let bottom = top + rect.height * scale;
    cursor.0 >= left && cursor.0 <= right && cursor.1 >= top && cursor.1 <= bottom
}

/// 现在光标在不在主窗口的热区里
fn cursor_in_hotzone(app: &AppHandle) -> bool {
    let Some(rect) = *HOTZONE.lock().unwrap_or_else(|e| e.into_inner()) else {
        return false;
    };
    let Some(main) = app.get_webview_window(crate::CONSOLE) else {
        return false;
    };
    if main.is_minimized().unwrap_or(false) {
        return false;
    }
    let (Ok(cursor), Ok(origin), Ok(scale)) = (
        app.cursor_position(),
        main.inner_position(),
        main.scale_factor(),
    ) else {
        return false;
    };
    hotzone_hit(
        (cursor.x, cursor.y),
        (f64::from(origin.x), f64::from(origin.y)),
        scale,
        &rect,
    )
}

fn emit_hover(app: &AppHandle, label: &str, active: bool) {
    let _ = app.emit_to(crate::CONSOLE, "popout-dock-hover", DockHover { active, label });
}

/// 按下弹出窗口的顶栏：让系统拖动窗口，同时盯着鼠标（进出主窗口第二行、松手）
pub fn start_dragging(app: &AppHandle, label: &str) -> tauri::Result<()> {
    let Some(win) = window(app, label) else {
        return Ok(());
    };
    {
        let mut drag = DRAG.lock().unwrap_or_else(|e| e.into_inner());
        if drag.is_some() {
            return Ok(());
        }
        *drag = Some((label.to_owned(), false));
    }
    if let Err(e) = win.start_dragging() {
        *DRAG.lock().unwrap_or_else(|e| e.into_inner()) = None;
        return Err(e);
    }
    let app = app.clone();
    let label = label.to_owned();
    std::thread::spawn(move || watch_drag(&app, &win, &label));
    Ok(())
}

#[cfg(windows)]
fn button_down() -> Option<bool> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    // 最高位：现在按着
    Some(unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } < 0)
}

#[cfg(not(windows))]
fn button_down() -> Option<bool> {
    None
}

fn watch_drag(app: &AppHandle, win: &WebviewWindow, label: &str) {
    let started = Instant::now();
    let mut last_pos = win.outer_position().ok();
    let mut moved = false;
    let mut still_since = Instant::now();
    loop {
        std::thread::sleep(DRAG_POLL);
        if window(app, label).is_none() {
            break; // 窗口关掉了
        }
        let hit = cursor_in_hotzone(app);
        {
            let mut drag = DRAG.lock().unwrap_or_else(|e| e.into_inner());
            match drag.as_mut() {
                Some((l, last)) if l == label => {
                    if *last != hit {
                        *last = hit;
                        emit_hover(app, label, hit);
                    }
                }
                _ => return, // popout_finish_drag 已经收尾
            }
        }
        let released = match button_down() {
            // 刚按下时（系统还没接管）按键状态已经是按下
            Some(down) => !down && started.elapsed() > Duration::from_millis(100),
            None => {
                let pos = win.outer_position().ok();
                if pos != last_pos {
                    last_pos = pos;
                    moved = true;
                    still_since = Instant::now();
                }
                if moved {
                    still_since.elapsed() > DRAG_STILL
                } else {
                    started.elapsed() > DRAG_IDLE
                }
            }
        };
        if released {
            if finish_drag(app, label) {
                let _ = app.emit_to(crate::CONSOLE, "popout-dock-drop", DockDrop { label });
            }
            return;
        }
    }
    let mut drag = DRAG.lock().unwrap_or_else(|e| e.into_inner());
    if drag.as_ref().is_some_and(|(l, _)| l == label) {
        *drag = None;
        emit_hover(app, label, false);
    }
}

/// 拖动结束：现在还在热区里就返回 `true`（要合并回主窗口），并撤下主窗口的提示
pub fn finish_drag(app: &AppHandle, label: &str) -> bool {
    {
        let mut drag = DRAG.lock().unwrap_or_else(|e| e.into_inner());
        if drag.as_ref().is_some_and(|(l, _)| l == label) {
            *drag = None;
        }
    }
    let hit = cursor_in_hotzone(app);
    emit_hover(app, label, false);
    hit
}

/// 以 (x, y)（物理像素，通常是松手时的鼠标位置）为中心放窗口：占那一点所在显示器可用区域的 [`SHARE`]，不出屏
fn place_at(window: &WebviewWindow, x: f64, y: f64) {
    let monitors = window.available_monitors().unwrap_or_default();
    let work: Vec<(i32, i32, u32, u32)> = monitors
        .iter()
        .map(|m| {
            let a = m.work_area();
            (a.position.x, a.position.y, a.size.width, a.size.height)
        })
        .collect();
    let Some((px, py, w, h)) = place_rect(&work, x, y) else {
        return;
    };
    let _ = window.set_position(PhysicalPosition::new(px, py));
    let _ = window.set_size(PhysicalSize::new(w, h));
}

/// [`place_at`] 的计算：`areas` 是各显示器的可用区域（x, y, 宽, 高）。返回窗口的 (x, y, 宽, 高)
fn place_rect(areas: &[(i32, i32, u32, u32)], x: f64, y: f64) -> Option<(i32, i32, u32, u32)> {
    let contains = |a: &&(i32, i32, u32, u32)| {
        x >= f64::from(a.0)
            && x < f64::from(a.0) + f64::from(a.2)
            && y >= f64::from(a.1)
            && y < f64::from(a.1) + f64::from(a.3)
    };
    let area = areas.iter().find(contains).or_else(|| areas.first())?;
    let w = (f64::from(area.2) * SHARE).round() as u32;
    let h = (f64::from(area.3) * SHARE).round() as u32;
    let min_x = area.0;
    let max_x = area.0 + (area.2 - w) as i32;
    let min_y = area.1;
    let max_y = area.1 + (area.3 - h) as i32;
    let px = ((x - f64::from(w) / 2.0).round() as i32).clamp(min_x, max_x);
    let py = ((y - f64::from(h) / 2.0).round() as i32).clamp(min_y, max_y);
    Some((px, py, w, h))
}

/// 新窗口放在哪：本机有好几个显示器时放到控制台不在、也还没有弹出窗口的那个显示器上（都有了就是控制台不在的那个），
/// 只有一个显示器时放在控制台所在的显示器上。占那个显示器可用区域的 [`SHARE`]，居中
// WebView2 有时不传 window.open 的尺寸，有时给的是发起窗口的逻辑尺寸。
// 应用 label 带原始物理像素，按目标显示器的工作区等比限制，不做两次 DPI 换算。
fn app_size(label: &str) -> Option<[u32; 2]> {
    let (size, _) = label.strip_prefix(APP_PREFIX)?.split_once('-')?;
    let (width, height) = size.split_once('x')?;
    let size = [width.parse().ok()?, height.parse().ok()?];
    size.iter().all(|n| (1..=16384).contains(n)).then_some(size)
}

fn fit([width, height]: [u32; 2], area: PhysicalSize<u32>, max_scale: f64) -> PhysicalSize<u32> {
    let scale = max_scale
        .min(f64::from(area.width) / f64::from(width))
        .min(f64::from(area.height) / f64::from(height));
    PhysicalSize::new(
        ((f64::from(width) * scale).round() as u32).max(1),
        ((f64::from(height) * scale).round() as u32).max(1),
    )
}

/// 应用在控制台所在的显示器上打开；多屏桌面优先使用空闲的其他显示器。
fn place(app: &AppHandle, window: &WebviewWindow) {

    let monitors = window.available_monitors().unwrap_or_default();
    let console = app
        .get_webview_window(crate::CONSOLE)
        .and_then(|c| c.current_monitor().ok().flatten());
    let taken: Vec<Monitor> = app
        .webview_windows()
        .into_iter()
        .filter(|(label, _)| label.starts_with(PREFIX) && label != window.label())
        .filter_map(|(_, w)| w.current_monitor().ok().flatten())
        .collect();
    let same = |a: &Monitor, b: &Monitor| a.position() == b.position() && a.size() == b.size();
    let not_console = |m: &&Monitor| console.as_ref().is_none_or(|c| !same(m, c));
    let size = app_size(window.label());
    let target = size.and(console.as_ref()).or_else(|| {
        monitors
            .iter()
            .filter(not_console)
            .find(|m| !taken.iter().any(|t| same(m, t)))
            .or_else(|| monitors.iter().find(not_console))
            .or(console.as_ref())
    });
    let Some(target) = target else {
        return;
    };
    let area = target.work_area();
    let (w, h) = match size {
        Some(s) => {
            let available = PhysicalSize::new(area.size.width * 9 / 10, area.size.height * 9 / 10);
            let size = fit(s, available, 1.);
            (size.width, size.height)
        }
        _ => (
            (f64::from(area.size.width) * SHARE).round() as u32,
            (f64::from(area.size.height) * SHARE).round() as u32,
        ),
    };
    let x = area.position.x + (area.size.width.saturating_sub(w) / 2) as i32;
    let y = area.position.y + (area.size.height.saturating_sub(h) / 2) as i32;
    // 先挪过去再改大小：两个显示器的缩放不一样时，挪过去之后系统会按新的缩放改一次大小
    let _ = window.set_position(PhysicalPosition::new(x, y));
    let _ = window.set_size(PhysicalSize::new(w, h));
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(crate) enum AppAction {
    Drag,
    Minimize,
    Fit { size: [u32; 2], maximized: bool },
}

/// 操作的是弹出的应用，不是发起调用的控制台。远端不能指定本地屏幕位置。
pub(crate) fn app_action(app: &AppHandle, label: &str, action: AppAction) -> tauri::Result<()> {
    let Some(w) = window(app, label).filter(|_| label.starts_with(APP_PREFIX)) else {
        return Ok(());
    };
    match action {
        AppAction::Drag => w.start_dragging(),
        AppAction::Minimize => w.minimize(),
        AppAction::Fit { size, maximized } => {
            if !size.iter().all(|n| (1..=16384).contains(n)) || w.is_minimized()? {
                return Ok(());
            }
            let Some(monitor) = w.current_monitor()? else {
                return Ok(());
            };
            let area = monitor.work_area();
            let target = fit(size, area.size, if maximized { f64::INFINITY } else { 1. });
            // 两端工作区比例不同时，按实际画面占满一边，不裁掉按钮，也不把画面拉宽。
            if maximized && target == area.size {
                return w.maximize();
            }
            if w.is_maximized()? {
                w.unmaximize()?;
            }
            let pos = w.outer_position()?;
            let axis = |start: i32, current: i32, available: u32, used: u32| {
                let free = available.saturating_sub(used) as i32;
                if maximized {
                    start + free / 2
                } else {
                    current.clamp(start, start + free)
                }
            };
            let x = axis(area.position.x, pos.x, area.size.width, target.width);
            let y = axis(area.position.y, pos.y, area.size.height, target.height);
            if (x, y) != (pos.x, pos.y) {
                w.set_position(PhysicalPosition::new(x, y))?;
            }
            w.set_size(target)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_size_is_physical_and_fits_without_a_second_frame() {
        assert_eq!(app_size("popout-app-1244x972-k2x9-3"), Some([1244, 972]));
        assert_eq!(app_size("popout-1244x972-k2x9-3"), None);
        assert_eq!(app_size("popout-app-0x972-k2x9-3"), None);
        assert_eq!(app_size("popout-app-999999x972-k2x9-3"), None);
        let area = PhysicalSize::new(1920, 1080);
        assert_eq!(fit([1244, 972], area, 1.), PhysicalSize::new(1244, 972));
        assert_eq!(fit([2400, 1800], area, 1.), PhysicalSize::new(1440, 1080));
        assert_eq!(fit([1280, 720], area, f64::INFINITY), area);
    }

    #[test]
    fn only_popout_labels_are_accepted() {
        let label = |s: &str| label_of(&Url::parse(s).unwrap());
        assert_eq!(
            label("about:blank#popout-k2x9-3").as_deref(),
            Some("popout-k2x9-3")
        );
        assert_eq!(label("about:blank"), None);
        assert_eq!(label("about:blank#popout-"), None);
        assert_eq!(label("about:blank#main"), None);
        assert_eq!(
            label("about:blank#popout-at-k2x9-3").as_deref(),
            Some("popout-at-k2x9-3")
        );
        assert_eq!(label("about:blank#popout-A"), None);
        assert_eq!(label("about:blank#popout-a/b"), None);
        assert_eq!(label("https://example.com/#popout-a"), None);
        assert_eq!(
            label(&format!("about:blank#popout-{}", "a".repeat(64))),
            None
        );
    }

    #[test]
    fn hotzone_is_converted_to_physical_pixels() {
        // 主窗口在 150% 的屏上，客户区原点在物理 (100, 50)；第二行 CSS (0, 38, 1000, 36) -> 物理 (100, 107, 1500, 54)
        let rect = DockRect {
            left: 0.0,
            top: 38.0,
            width: 1000.0,
            height: 36.0,
        };
        let hit = |x, y| hotzone_hit((x, y), (100.0, 50.0), 1.5, &rect);
        assert!(hit(900.0, 130.0));
        assert!(hit(100.0, 107.0)); // 左上角
        assert!(hit(1600.0, 161.0)); // 右下角
        assert!(!hit(900.0, 100.0)); // 在第二行上面
        assert!(!hit(900.0, 170.0)); // 在第二行下面
        assert!(!hit(90.0, 130.0)); // 在窗口左边
        // 不能把 CSS 像素当物理像素：用 CSS 坐标 (900, 60) 去比不应该命中
        assert!(!hit(900.0, 60.0));
    }

    #[test]
    fn place_at_centers_on_the_cursor_and_stays_on_screen() {
        // 两个显示器：左边 1920×1040（工作区），右边 2560×1400，从 x = 1920 开始
        let areas = [(0, 0, 1920, 1040), (1920, 0, 2560, 1400)];
        // 窗口占 80%：左 1536×832，右 2048×1120
        assert_eq!(place_rect(&areas, 960.0, 520.0), Some((192, 104, 1536, 832)));
        // 在右边显示器中间松手
        assert_eq!(
            place_rect(&areas, 3200.0, 700.0),
            Some((2176, 140, 2048, 1120))
        );
        // 靠着屏幕角落：钳在可用区域里
        assert_eq!(place_rect(&areas, 5.0, 5.0), Some((0, 0, 1536, 832)));
        assert_eq!(
            place_rect(&areas, 4470.0, 1390.0),
            Some((2432, 280, 2048, 1120))
        );
        // 不在任何显示器上：放到第一个显示器里
        assert_eq!(place_rect(&areas, -500.0, 300.0), Some((0, 0, 1536, 832)));
        assert_eq!(place_rect(&[], 0.0, 0.0), None);
    }

    #[test]
    fn locate_hits_mixed_dpi_main_and_popout_and_overflows_gap() {
        // 主窗口在 150% DPI 屏上，物理原点 (0, 0)，画布 CSS (0, 0, 1000, 600) -> 物理 (0, 0, 1500, 900)
        // Popout 在 100% DPI 副屏上，物理原点 (1920, 0)，画布 CSS (0, 50, 1280, 720) -> 物理 (1920, 50, 1280, 720)
        let rects = vec![
            PhysicalCanvasRect {
                label: "main",
                stream: 0,
                left: 0.0,
                top: 0.0,
                width: 1000.0 * 1.5,
                height: 600.0 * 1.5,
            },
            PhysicalCanvasRect {
                label: "popout-1",
                stream: 1,
                left: 1920.0,
                top: 50.0,
                width: 1280.0,
                height: 720.0,
            },
        ];

        // 命中 Popout 中点
        assert_eq!(
            locate_in_physical_rects(2560.0, 410.0, &rects, Some("main"), Some(0)),
            Some(GlobalPointerResult::Hit {
                stream: 1,
                x: 0.5,
                y: 0.5,
            })
        );

        // 从 Popout 拖回主窗口内部
        assert_eq!(
            locate_in_physical_rects(750.0, 450.0, &rects, Some("popout-1"), Some(1)),
            Some(GlobalPointerResult::Hit {
                stream: 0,
                x: 0.5,
                y: 0.5,
            })
        );

        // 落在两窗口之间空白缝隙 (1650, 450)：相对主窗口 stream 0 的未截断比例为 nx = 1.1, ny = 0.5
        assert_eq!(
            locate_in_physical_rects(1650.0, 450.0, &rects, Some("main"), Some(0)),
            Some(GlobalPointerResult::Overflow {
                stream: 0,
                nx: 1.1,
                ny: 0.5,
            })
        );
    }
}
