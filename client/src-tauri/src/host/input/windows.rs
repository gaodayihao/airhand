//! Windows `SendInput` 注入。
//!
//! 注入在一个专用线程上进行：`SendInput` 只对调用线程所在的桌面有效，这个线程每次注入前都切到当前的输入桌面
//!（UAC 确认框、锁屏所在的安全桌面也一样，见 [`crate::host::desktop`]）。所有会话共用这个线程，事件按顺序注入。

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::sync::mpsc;

use airhand_proto::session::{DisplayInfo, InputEvent, MAX_TOUCH_POINTS, MouseButton, TouchPhase};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Controls::{
    HSYNTHETICPOINTERDEVICE, POINTER_FEEDBACK_DEFAULT, POINTER_FEEDBACK_MODE, POINTER_TYPE_INFO,
    POINTER_TYPE_INFO_0,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE,
    MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, GetKeyState, SendInput, VK_NUMLOCK,
    VIRTUAL_KEY,
};
use windows::Win32::UI::Input::Pointer::{
    POINTER_FLAG_CANCELED, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE,
    POINTER_FLAG_UP, POINTER_FLAG_UPDATE, POINTER_FLAGS, POINTER_INFO, POINTER_TOUCH_INFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, POINTER_INPUT_TYPE, PT_TOUCH, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, TOUCH_FLAG_NONE, TOUCH_MASK_CONTACTAREA,
    TOUCH_MASK_ORIENTATION, TOUCH_MASK_PRESSURE,
};
use windows::core::{BOOL, s, w};

use super::keymap::{self, Key};

/// 注入的每个事件都带着的记号（`dwExtraInfo`）：防窥模式挡住本机键盘鼠标时，只放过带着它的注入输入
/// （见 `host::virtual_display` 的 `block`）。别的程序也能注入输入（屏幕键盘、按键精灵），只看"是不是注入的"不够
pub(crate) const INJECTED: usize = 0x4169_7248; // "AirH"

static TOUCH_EPOCH: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);
static LAST_TOUCH_INJECT_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const TOUCH_MOUSE_PROMOTION_WINDOW_MS: u64 = 500;

fn mark_touch_injected() {
    let ms = TOUCH_EPOCH.elapsed().as_millis().min(u64::MAX as u128) as u64;
    LAST_TOUCH_INJECT_MS.store(ms.max(1), std::sync::atomic::Ordering::Release);
}

pub(crate) fn touch_recently_injected() -> bool {
    let last = LAST_TOUCH_INJECT_MS.load(std::sync::atomic::Ordering::Acquire);
    if last == 0 {
        return false;
    }
    let now = TOUCH_EPOCH.elapsed().as_millis().min(u64::MAX as u128) as u64;
    now.saturating_sub(last) <= TOUCH_MOUSE_PROMOTION_WINDOW_MS
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ActiveTouch {
    px: i32,
    py: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TouchFramePoint {
    id: u32,
    flags: u32,
    px: i32,
    py: i32,
}

enum WinJob {
    SendInput(Vec<INPUT>),
    TouchFrame(Vec<TouchFramePoint>),
}

type CreateSyntheticPointerDeviceFn = unsafe extern "system" fn(
    pointer_type: POINTER_INPUT_TYPE,
    max_count: u32,
    mode: POINTER_FEEDBACK_MODE,
) -> HSYNTHETICPOINTERDEVICE;
type InjectSyntheticPointerInputFn = unsafe extern "system" fn(
    device: HSYNTHETICPOINTERDEVICE,
    pointer_info: *const POINTER_TYPE_INFO,
    count: u32,
) -> BOOL;
type DestroySyntheticPointerDeviceFn =
    unsafe extern "system" fn(device: HSYNTHETICPOINTERDEVICE);

struct SyntheticTouchApi {
    create: CreateSyntheticPointerDeviceFn,
    inject: InjectSyntheticPointerInputFn,
    destroy: DestroySyntheticPointerDeviceFn,
}

static SYNTHETIC_TOUCH_API: LazyLock<Option<SyntheticTouchApi>> = LazyLock::new(|| unsafe {
    let module = GetModuleHandleW(w!("user32.dll"))
        .or_else(|_| LoadLibraryW(w!("user32.dll")))
        .ok()?;
    let create = GetProcAddress(module, s!("CreateSyntheticPointerDevice"))?;
    let inject = GetProcAddress(module, s!("InjectSyntheticPointerInput"))?;
    let destroy = GetProcAddress(module, s!("DestroySyntheticPointerDevice"))?;
    Some(SyntheticTouchApi {
        create: std::mem::transmute(create),
        inject: std::mem::transmute(inject),
        destroy: std::mem::transmute(destroy),
    })
});

/// 当前系统是否支持 Win10 1809+ Synthetic Pointer Injection（用于 `HostHello::touch` 能力宣告）。
pub fn synthetic_touch_supported() -> bool {
    SYNTHETIC_TOUCH_API.is_some()
}

#[derive(Default)]
pub struct WinInjector {
    keys: HashSet<Key>,
    buttons: HashSet<MouseButton>,
    active_touches: HashMap<u8, ActiveTouch>,
    batch: Vec<INPUT>,
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECTED,
            },
        },
    }
}

fn keybd(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECTED,
            },
        },
    }
}

fn key_input(k: Key, down: bool) -> INPUT {
    let up = if down {
        KEYBD_EVENT_FLAGS(0)
    } else {
        KEYEVENTF_KEYUP
    };
    match k {
        Key::Scan(sc, ext) => {
            let ext = if ext {
                KEYEVENTF_EXTENDEDKEY
            } else {
                KEYBD_EVENT_FLAGS(0)
            };
            keybd(0, sc, KEYEVENTF_SCANCODE | ext | up)
        }
        Key::Vk(vk) => keybd(vk, 0, up),
    }
}

/// 被控端现在的 NumLock 是不是打开的（切换状态在返回值的低位，见 `GetKeyState` 文档）。
///
/// 会话建立时用它决定要不要注入一次 NumLock：Mac 控制端没有 NumLock 键，只有这里能保证
/// 小键盘数字到 Windows 上不会被当成 Home / 方向键。
pub(crate) fn numlock_on() -> bool {
    unsafe { GetKeyState(VK_NUMLOCK.0 as i32) & 1 != 0 }
}

fn button_flags(b: MouseButton, down: bool) -> (MOUSE_EVENT_FLAGS, u32) {
    match (b, down) {
        (MouseButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
        (MouseButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
        (MouseButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
        (MouseButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
        (MouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
        (MouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
        (MouseButton::Back, true) => (MOUSEEVENTF_XDOWN, 1),
        (MouseButton::Back, false) => (MOUSEEVENTF_XUP, 1),
        (MouseButton::Forward, true) => (MOUSEEVENTF_XDOWN, 2),
        (MouseButton::Forward, false) => (MOUSEEVENTF_XUP, 2),
        // 不会用到：不认识的按钮不注入（见 handle）
        (MouseButton::Unknown(_), _) => (MOUSE_EVENT_FLAGS(0), 0),
    }
}

/// 把显示器内的归一化坐标换算为虚拟桌面物理像素坐标。
fn to_pixel(d: &DisplayInfo, x: f32, y: f32) -> (i32, i32) {
    let px = d.x as f64 + x.clamp(0.0, 1.0) as f64 * (d.width.max(1) - 1) as f64;
    let py = d.y as f64 + y.clamp(0.0, 1.0) as f64 * (d.height.max(1) - 1) as f64;
    (px.round() as i32, py.round() as i32)
}

/// 把显示器内的归一化坐标换算为 SendInput 使用的虚拟桌面绝对坐标（0..=65535）。
fn to_absolute(d: &DisplayInfo, x: f32, y: f32) -> (i32, i32) {
    let (vx, vy, vw, vh) = crate::host::dpi_aware(|| unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2),
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2),
        )
    });
    let px = d.x as f64 + x.clamp(0.0, 1.0) as f64 * (d.width.max(1) - 1) as f64;
    let py = d.y as f64 + y.clamp(0.0, 1.0) as f64 * (d.height.max(1) - 1) as f64;
    let nx = ((px - vx as f64) * 65535.0 / (vw - 1) as f64).round() as i32;
    let ny = ((py - vy as f64) * 65535.0 / (vh - 1) as f64).round() as i32;
    (nx.clamp(0, 65535), ny.clamp(0, 65535))
}

impl WinInjector {
    pub fn handle(&mut self, events: &[InputEvent], display: &DisplayInfo) {
        self.batch.clear();
        for ev in events {
            match ev {
                InputEvent::MouseMove { x, y, .. } => {
                    let (nx, ny) = to_absolute(display, *x, *y);
                    self.batch.push(mouse(
                        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                        nx,
                        ny,
                        0,
                    ));
                }
                // 相对移动：和真鼠标一样注入（游戏读原始输入或者光标的位移都对得上），
                // 光标的移动按系统的指针速度 / 加速设置走
                InputEvent::MouseDelta { dx, dy } => {
                    self.batch.push(mouse(MOUSEEVENTF_MOVE, *dx, *dy, 0));
                }
                InputEvent::MouseButton { button, down } => {
                    // 不认识的按钮（对方版本新增的）HostStreams 已经滤掉了，这里再防一手
                    if !button.is_known() {
                        continue;
                    }
                    if *down {
                        self.buttons.insert(*button);
                    } else {
                        self.buttons.remove(button);
                    }
                    let (f, data) = button_flags(*button, *down);
                    self.batch.push(mouse(f, 0, 0, data));
                }
                InputEvent::Wheel { dx, dy } => {
                    if *dy != 0 {
                        self.batch
                            .push(mouse(MOUSEEVENTF_WHEEL, 0, 0, *dy as i32 as u32));
                    }
                    if *dx != 0 {
                        self.batch
                            .push(mouse(MOUSEEVENTF_HWHEEL, 0, 0, *dx as i32 as u32));
                    }
                }
                InputEvent::Key { code, down } => {
                    let Some(k) = keymap::lookup(code) else {
                        continue;
                    };
                    if *down {
                        self.keys.insert(k);
                    } else if !self.keys.remove(&k) {
                        // 没按下过的键不发送抬起，避免干扰本地用户
                        continue;
                    }
                    self.batch.push(key_input(k, *down));
                }
                InputEvent::Text { text } => {
                    for unit in text.encode_utf16() {
                        self.batch.push(keybd(0, unit, KEYEVENTF_UNICODE));
                        self.batch
                            .push(keybd(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                    }
                }
                InputEvent::ReleaseAll => self.push_release_all(),
                InputEvent::Touch { .. } => {
                    // 触摸帧走独立的 Synthetic Pointer 通道，先刷掉前面的键鼠批次以保持顺序
                    self.flush();
                    let frame = self.build_touch_frame(events, display);
                    if !frame.is_empty() {
                        let _ = INJECTOR.send(WinJob::TouchFrame(frame));
                    }
                    return;
                }
                // 桌面被控端不声明系统操作（HostHello），控制端不会发；手柄由会话交给虚拟手柄（见 gamepad），不到这里
                InputEvent::System { .. }
                | InputEvent::Gamepad { .. }
                | InputEvent::GamepadRemoved { .. } => {}
            }
        }
        self.flush();
    }

    /// 把同一帧的一批 `InputEvent::Touch` 合并成完整的活跃触点帧（Windows 要求每帧包含全部未抬起触点）。
    fn build_touch_frame(
        &mut self,
        events: &[InputEvent],
        display: &DisplayInfo,
    ) -> Vec<TouchFramePoint> {
        const TOUCH_ACTIVE_FLAGS: u32 =
            POINTER_FLAG_UPDATE.0 | POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0;
        const TOUCH_DOWN_FLAGS: u32 =
            POINTER_FLAG_DOWN.0 | POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0;
        const TOUCH_UP_FLAGS: u32 = POINTER_FLAG_UP.0;
        const TOUCH_CANCEL_FLAGS: u32 = POINTER_FLAG_UP.0 | POINTER_FLAG_CANCELED.0;

        let mut frame_flags: HashMap<u8, u32> = HashMap::new();
        let mut ended_ids: Vec<u8> = Vec::new();

        for ev in events {
            let InputEvent::Touch {
                id, phase, x, y, ..
            } = ev
            else {
                continue;
            };
            if *id >= MAX_TOUCH_POINTS || !phase.is_known() {
                continue;
            }
            let (px, py) = to_pixel(display, *x, *y);
            match phase {
                TouchPhase::Down => {
                    self.active_touches.insert(*id, ActiveTouch { px, py });
                    frame_flags.insert(*id, TOUCH_DOWN_FLAGS);
                }
                TouchPhase::Move => {
                    let was_active = self.active_touches.insert(*id, ActiveTouch { px, py }).is_some();
                    let flag = if was_active {
                        TOUCH_ACTIVE_FLAGS
                    } else {
                        TOUCH_DOWN_FLAGS
                    };
                    frame_flags.entry(*id).or_insert(flag);
                }
                TouchPhase::Up => {
                    if let Some(entry) = self.active_touches.get_mut(id) {
                        *entry = ActiveTouch { px, py };
                        frame_flags.insert(*id, TOUCH_UP_FLAGS);
                        ended_ids.push(*id);
                    }
                }
                TouchPhase::Cancel => {
                    if let Some(entry) = self.active_touches.get_mut(id) {
                        *entry = ActiveTouch { px, py };
                        frame_flags.insert(*id, TOUCH_CANCEL_FLAGS);
                        ended_ids.push(*id);
                    }
                }
                TouchPhase::Unknown(_) => {}
            }
        }

        if frame_flags.is_empty() {
            return Vec::new();
        }

        let mut ids: Vec<u8> = self.active_touches.keys().copied().collect();
        ids.sort_unstable();
        let points = ids
            .into_iter()
            .filter_map(|id| {
                let touch = self.active_touches.get(&id)?;
                let flags = frame_flags.get(&id).copied().unwrap_or(TOUCH_ACTIVE_FLAGS);
                Some(TouchFramePoint {
                    id: id as u32,
                    flags,
                    px: touch.px,
                    py: touch.py,
                })
            })
            .collect();

        for id in ended_ids {
            self.active_touches.remove(&id);
        }
        points
    }

    fn take_cancel_touch_frame(&mut self) -> Vec<TouchFramePoint> {
        if self.active_touches.is_empty() {
            return Vec::new();
        }
        const TOUCH_CANCEL_FLAGS: u32 = POINTER_FLAG_UP.0 | POINTER_FLAG_CANCELED.0;
        let mut entries: Vec<(u8, ActiveTouch)> = self.active_touches.drain().collect();
        entries.sort_unstable_by_key(|(id, _)| *id);
        entries
            .into_iter()
            .map(|(id, touch)| TouchFramePoint {
                id: id as u32,
                flags: TOUCH_CANCEL_FLAGS,
                px: touch.px,
                py: touch.py,
            })
            .collect()
    }

    fn push_release_all(&mut self) {
        for k in std::mem::take(&mut self.keys) {
            self.batch.push(key_input(k, false));
        }
        for b in std::mem::take(&mut self.buttons) {
            let (f, data) = button_flags(b, false);
            self.batch.push(mouse(f, 0, 0, data));
        }
        let touch_cancel = self.take_cancel_touch_frame();
        if !touch_cancel.is_empty() {
            let _ = INJECTOR.send(WinJob::TouchFrame(touch_cancel));
        }
    }

    pub fn release_all(&mut self) {
        self.batch.clear();
        self.push_release_all();
        self.flush();
    }

    fn flush(&mut self) {
        if self.batch.is_empty() {
            return;
        }
        let _ = INJECTOR.send(WinJob::SendInput(std::mem::take(&mut self.batch)));
    }
}

fn to_pointer_type_info(p: &TouchFramePoint) -> POINTER_TYPE_INFO {
    let mut info = POINTER_TYPE_INFO {
        r#type: PT_TOUCH,
        Anonymous: POINTER_TYPE_INFO_0 {
            touchInfo: POINTER_TOUCH_INFO {
                pointerInfo: POINTER_INFO {
                    pointerType: PT_TOUCH,
                    pointerId: p.id,
                    frameId: 0,
                    pointerFlags: POINTER_FLAGS(p.flags),
                    sourceDevice: Default::default(),
                    hwndTarget: Default::default(),
                    ptPixelLocation: POINT { x: p.px, y: p.py },
                    ptHimetricLocation: POINT::default(),
                    ptPixelLocationRaw: POINT { x: p.px, y: p.py },
                    ptHimetricLocationRaw: POINT::default(),
                    dwTime: 0,
                    historyCount: 0,
                    InputData: 0,
                    dwKeyStates: 0,
                    PerformanceCount: 0,
                    ButtonChangeType: Default::default(),
                },
                touchFlags: TOUCH_FLAG_NONE,
                touchMask: TOUCH_MASK_CONTACTAREA | TOUCH_MASK_ORIENTATION | TOUCH_MASK_PRESSURE,
                rcContact: RECT {
                    left: p.px - 2,
                    top: p.py - 2,
                    right: p.px + 2,
                    bottom: p.py + 2,
                },
                rcContactRaw: RECT {
                    left: p.px - 2,
                    top: p.py - 2,
                    right: p.px + 2,
                    bottom: p.py + 2,
                },
                orientation: 90,
                pressure: 512,
            },
        },
    };
    let _ = &mut info;
    info
}

unsafe fn inject_touch_frame(
    api: &SyntheticTouchApi,
    touch_dev: &mut Option<HSYNTHETICPOINTERDEVICE>,
    points: &[TouchFramePoint],
) {
    if points.is_empty() {
        return;
    }
    let infos: Vec<POINTER_TYPE_INFO> = points.iter().map(to_pointer_type_info).collect();
    if touch_dev.is_none() {
        let dev = unsafe {
            (api.create)(
                PT_TOUCH,
                MAX_TOUCH_POINTS as u32,
                POINTER_FEEDBACK_DEFAULT,
            )
        };
        if !dev.is_invalid() {
            *touch_dev = Some(dev);
        }
    }
    let Some(dev) = *touch_dev else {
        return;
    };
    mark_touch_injected();
    let ok = unsafe { (api.inject)(dev, infos.as_ptr(), infos.len() as u32) };
    if !ok.as_bool() {
        // 常见于桌面切换（Default <-> Winlogon/UAC）后旧句柄失效：销毁并重建重试一次
        unsafe { (api.destroy)(dev) };
        *touch_dev = None;
        let fresh = unsafe {
            (api.create)(
                PT_TOUCH,
                MAX_TOUCH_POINTS as u32,
                POINTER_FEEDBACK_DEFAULT,
            )
        };
        if !fresh.is_invalid() {
            *touch_dev = Some(fresh);
            mark_touch_injected();
            unsafe {
                let _ = (api.inject)(fresh, infos.as_ptr(), infos.len() as u32);
            }
        }
    }
}

/// 注入线程（第一次使用时启动，随进程退出）
static INJECTOR: LazyLock<mpsc::Sender<WinJob>> = LazyLock::new(|| {
    let (tx, rx) = mpsc::channel::<WinJob>();
    std::thread::Builder::new()
        .name("airhand-input".into())
        .spawn(move || {
            let mut touch_dev: Option<HSYNTHETICPOINTERDEVICE> = None;
            while let Ok(job) = rx.recv() {
                crate::host::desktop::follow();
                match job {
                    WinJob::SendInput(batch) => {
                        crate::host::dpi_aware(|| unsafe {
                            SendInput(&batch, std::mem::size_of::<INPUT>() as i32);
                        });
                    }
                    WinJob::TouchFrame(points) => {
                        if let Some(api) = SYNTHETIC_TOUCH_API.as_ref() {
                            crate::host::dpi_aware(|| unsafe {
                                inject_touch_frame(api, &mut touch_dev, &points);
                            });
                        }
                    }
                }
            }
            if let (Some(api), Some(dev)) = (SYNTHETIC_TOUCH_API.as_ref(), touch_dev.take()) {
                unsafe { (api.destroy)(dev) };
            }
        })
        .expect("spawn input thread");
    tx
});

#[cfg(test)]
mod tests {
    use super::*;

    fn display() -> DisplayInfo {
        DisplayInfo {
            index: 1,
            name: "second".into(),
            x: 1920,
            y: 100,
            width: 1001,
            height: 501,
            primary: false,
            label: None,
        }
    }

    fn touch(id: u8, phase: TouchPhase, x: f32, y: f32) -> InputEvent {
        InputEvent::Touch {
            id,
            phase,
            x,
            y,
            stream: 1,
        }
    }

    #[test]
    fn touch_frame_keeps_stationary_fingers_and_clears_ended() {
        let mut inj = WinInjector::default();
        let d = display();

        // 指 0 按下，指 1 按下
        let f1 = inj.build_touch_frame(
            &[
                touch(0, TouchPhase::Down, 0.0, 0.0),
                touch(1, TouchPhase::Down, 1.0, 1.0),
            ],
            &d,
        );
        assert_eq!(f1.len(), 2);
        assert_eq!(f1[0].id, 0);
        assert_eq!((f1[0].px, f1[0].py), (1920, 100));
        assert_eq!(
            f1[0].flags,
            POINTER_FLAG_DOWN.0 | POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0
        );
        assert_eq!(f1[1].id, 1);
        assert_eq!((f1[1].px, f1[1].py), (2920, 600));

        // 仅指 0 移动：指 1 必须作为活跃触点一起下发 UPDATE|INRANGE|INCONTACT
        let f2 = inj.build_touch_frame(&[touch(0, TouchPhase::Move, 0.5, 0.5)], &d);
        assert_eq!(f2.len(), 2);
        assert_eq!(f2[0].id, 0);
        assert_eq!((f2[0].px, f2[0].py), (2420, 350));
        assert_eq!(
            f2[0].flags,
            POINTER_FLAG_UPDATE.0 | POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0
        );
        assert_eq!(f2[1].id, 1);
        assert_eq!(
            f2[1].flags,
            POINTER_FLAG_UPDATE.0 | POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0
        );

        // 指 0 抬起：本帧带 UP，指 1 仍按住；下一帧只剩指 1
        let f3 = inj.build_touch_frame(&[touch(0, TouchPhase::Up, 0.5, 0.5)], &d);
        assert_eq!(f3.len(), 2);
        assert_eq!(f3[0].flags, POINTER_FLAG_UP.0);
        assert_eq!(inj.active_touches.len(), 1);

        // 越界 id >= MAX_TOUCH_POINTS 应被忽略，release_all 取消残余指 1
        let f_bad = inj.build_touch_frame(&[touch(MAX_TOUCH_POINTS, TouchPhase::Down, 0.5, 0.5)], &d);
        assert!(f_bad.is_empty());

        let cancel = inj.take_cancel_touch_frame();
        assert_eq!(cancel.len(), 1);
        assert_eq!(cancel[0].id, 1);
        assert_eq!(cancel[0].flags, POINTER_FLAG_UP.0 | POINTER_FLAG_CANCELED.0);
        assert!(inj.active_touches.is_empty());
    }
}
