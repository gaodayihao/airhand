//! Windows 按需透明光标抑制（解决拖动/缩放窗口或软件光标模式下的“双光标”）。
//!
//! 平时完全不触碰系统光标（硬件光标本来就不在 DXGI 画面里，DXGI 正常同步所有光标形状）；
//! 仅在采集检测到进入 [`CursorVisibility::InFrame`](airhand_proto::session::CursorVisibility::InFrame)
//! 时，先用 `LoadCursorW` + `CopyIcon` 备份 13 个标准系统光标句柄并临时替换为 32×32 全透明光标，
//! 退出 `InFrame` 或采集器销毁时立刻通过 `SetSystemCursor` 逐个还原（零 `WM_SETTINGCHANGE` 广播卡顿，
//! 且在 `SYSTEM` 服务下也能完整保留用户的自定义光标主题）。

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, Once};
use std::time::{Duration, Instant};

use airhand_proto::session::CursorShape;
use tracing::{debug, warn};
use windows::Win32::UI::WindowsAndMessaging::{
    CopyIcon, CreateCursor, DestroyCursor, DestroyIcon, HCURSOR, HICON, LoadCursorW,
    OCR_APPSTARTING, OCR_CROSS, OCR_HAND, OCR_IBEAM, OCR_NO, OCR_NORMAL, OCR_SIZEALL, OCR_SIZENESW,
    OCR_SIZENS, OCR_SIZENWSE, OCR_SIZEWE, OCR_UP, OCR_WAIT, SPI_SETCURSORS, SPIF_SENDCHANGE,
    SYSTEM_CURSOR_ID, SetSystemCursor, SystemParametersInfoW,
};
use windows::core::PCWSTR;

/// 恢复后忽略全透明 `CursorShape` 的防抖窗口，防止刚恢复瞬间的排队位图把控制端本地光标刷没。
const TRANSPARENT_SHAPE_IGNORE_WINDOW: Duration = Duration::from_millis(500);

const STANDARD_CURSORS: &[SYSTEM_CURSOR_ID] = &[
    OCR_NORMAL,
    OCR_IBEAM,
    OCR_WAIT,
    OCR_CROSS,
    OCR_UP,
    OCR_SIZENWSE,
    OCR_SIZENESW,
    OCR_SIZEWE,
    OCR_SIZENS,
    OCR_SIZEALL,
    OCR_NO,
    OCR_HAND,
    OCR_APPSTARTING,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SavedCursor {
    id: SYSTEM_CURSOR_ID,
    raw: isize,
}

trait CursorBackend {
    fn apply_transparent(&mut self) -> Result<Vec<SavedCursor>, ()>;
    fn restore_saved(&mut self, backups: Vec<SavedCursor>) -> bool;
    fn restore_spi(&mut self);
}

struct WinCursorBackend;

impl CursorBackend for WinCursorBackend {
    fn apply_transparent(&mut self) -> Result<Vec<SavedCursor>, ()> {
        let mut backups = Vec::with_capacity(STANDARD_CURSORS.len());
        unsafe {
            for &id in STANDARD_CURSORS {
                let Ok(cur) = LoadCursorW(None, PCWSTR(id.0 as usize as *const u16)) else {
                    continue;
                };
                if cur.is_invalid() {
                    continue;
                }
                if let Ok(copy) = CopyIcon(HICON(cur.0))
                    && !copy.is_invalid()
                {
                    backups.push(SavedCursor {
                        id,
                        raw: copy.0 as isize,
                    });
                }
            }
            if backups.is_empty() {
                warn!("cursor_suppress: failed to backup any standard system cursor");
                return Err(());
            }

            let and_mask = [0xFFu8; 128];
            let xor_mask = [0x00u8; 128];
            let Ok(blank) = CreateCursor(
                None,
                0,
                0,
                32,
                32,
                and_mask.as_ptr().cast(),
                xor_mask.as_ptr().cast(),
            ) else {
                warn!("cursor_suppress: CreateCursor failed");
                destroy_saved(backups);
                return Err(());
            };
            if blank.is_invalid() {
                warn!("cursor_suppress: CreateCursor returned invalid handle");
                destroy_saved(backups);
                return Err(());
            }

            let mut applied = 0usize;
            for &id in STANDARD_CURSORS {
                let Ok(copy) = CopyIcon(HICON(blank.0)) else {
                    continue;
                };
                if copy.is_invalid() {
                    continue;
                }
                let hcur = HCURSOR(copy.0);
                if SetSystemCursor(hcur, id).is_ok() {
                    // SetSystemCursor 成功时接管了 hcur 所有权，不可再 DestroyIcon
                    applied += 1;
                } else {
                    let _ = DestroyIcon(copy);
                }
            }
            let _ = DestroyCursor(blank);

            if applied == 0 {
                warn!("cursor_suppress: SetSystemCursor failed for all standard cursors");
                let _ = self.restore_saved(backups);
                return Err(());
            }
            debug!(applied, backed_up = backups.len(), "suppressed system cursors for InFrame");
            Ok(backups)
        }
    }

    fn restore_saved(&mut self, backups: Vec<SavedCursor>) -> bool {
        if backups.is_empty() {
            return false;
        }
        let mut all_ok = true;
        unsafe {
            for saved in backups {
                let hcur = HCURSOR(saved.raw as *mut core::ffi::c_void);
                if SetSystemCursor(hcur, saved.id).is_err() {
                    all_ok = false;
                    let _ = DestroyIcon(HICON(saved.raw as *mut core::ffi::c_void));
                }
            }
        }
        all_ok
    }

    fn restore_spi(&mut self) {
        restore_system_cursors();
    }
}

unsafe fn destroy_saved(backups: Vec<SavedCursor>) {
    for saved in backups {
        unsafe {
            let _ = DestroyIcon(HICON(saved.raw as *mut core::ffi::c_void));
        }
    }
}

#[derive(Default)]
struct SuppressorState {
    in_frame_displays: HashSet<u8>,
    suppressed: bool,
    backups: Vec<SavedCursor>,
    last_restored: Option<Instant>,
}

impl SuppressorState {
    fn set_in_frame(&mut self, display: u8, in_frame: bool, backend: &mut impl CursorBackend) -> bool {
        if in_frame {
            self.in_frame_displays.insert(display);
            if !self.suppressed {
                match backend.apply_transparent() {
                    Ok(backups) => {
                        self.backups = backups;
                        self.suppressed = true;
                    }
                    Err(()) => {
                        self.in_frame_displays.remove(&display);
                        self.suppressed = false;
                        return false;
                    }
                }
            }
            true
        } else {
            self.in_frame_displays.remove(&display);
            if self.in_frame_displays.is_empty() && self.suppressed {
                self.restore_locked(backend);
            }
            false
        }
    }

    fn restore_locked(&mut self, backend: &mut impl CursorBackend) {
        let backups = std::mem::take(&mut self.backups);
        if !backend.restore_saved(backups) {
            warn!("cursor_suppress: SetSystemCursor restore incomplete, falling back to SPI_SETCURSORS");
            backend.restore_spi();
        } else {
            debug!("restored system cursors after InFrame");
        }
        self.suppressed = false;
        self.last_restored = Some(Instant::now());
    }

    fn shutdown(&mut self, backend: &mut impl CursorBackend) {
        self.in_frame_displays.clear();
        if self.suppressed {
            self.restore_locked(backend);
        }
    }

    fn should_ignore_transparent_shape(&self, now: Instant) -> bool {
        self.suppressed
            || self
                .last_restored
                .is_some_and(|t| now.saturating_duration_since(t) < TRANSPARENT_SHAPE_IGNORE_WINDOW)
    }
}

static STATE: LazyLock<Mutex<SuppressorState>> = LazyLock::new(Default::default);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static PANIC_HOOK: Once = Once::new();

/// 更新指定显示器的 `InFrame` 状态，返回当前是否成功处于透明抑制中。
///
/// 任一显示器进入 `InFrame` 时备份标准系统光标并置透明；全部退出时立刻按备份还原。
pub fn set_in_frame(display: u8, in_frame: bool) -> bool {
    // 快速路径：未抑制且通知退出，直接无锁返回
    if !in_frame && !ACTIVE.load(Ordering::Acquire) {
        return false;
    }
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut backend = WinCursorBackend;
    let active = st.set_in_frame(display, in_frame, &mut backend);
    ACTIVE.store(st.suppressed, Ordering::Release);
    active
}

/// 当前是否正处于透明光标抑制态。
pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

/// 当前（或刚退出后的短暂防抖窗口内）是否应忽略全透明 `CursorShape`。
pub fn should_ignore_transparent_shape() -> bool {
    if ACTIVE.load(Ordering::Acquire) {
        return true;
    }
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.should_ignore_transparent_shape(Instant::now())
}

/// 判断光标位图是否全透明（所有像素 Alpha == 0）。
pub fn is_fully_transparent(shape: &CursorShape) -> bool {
    !shape.rgba.is_empty() && shape.rgba.chunks_exact(4).all(|px| px[3] == 0)
}

/// 调用 `SPI_SETCURSORS` 从注册表重新加载系统光标方案（异常兜底用）。
pub fn restore_system_cursors() {
    unsafe {
        if let Err(e) = SystemParametersInfoW(SPI_SETCURSORS, 0, None, SPIF_SENDCHANGE) {
            warn!("cursor_suppress: SPI_SETCURSORS failed: {e}");
        }
    }
}

/// 启动阶段调用：安装一次性 panic hook，并切到当前输入桌面兜底恢复一次上次强杀可能残留的系统光标。
pub fn recover_on_startup() {
    PANIC_HOOK.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if ACTIVE.swap(false, Ordering::AcqRel) {
                restore_system_cursors();
            }
            prev(info);
        }));
    });
    // 在独立阻塞线程执行：跟着输入桌面先清理可能残留的透明光标
    let _ = crate::host::desktop::follow();
    restore_system_cursors();
}

/// 进程/服务退出前调用：清空活跃屏记录并立刻还原系统光标。
pub fn shutdown() {
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut backend = WinCursorBackend;
    st.shutdown(&mut backend);
    ACTIVE.store(false, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct MockBackend {
        fail_apply: bool,
        fail_restore: bool,
        apply_calls: usize,
        restore_saved_calls: usize,
        restore_spi_calls: usize,
    }

    impl CursorBackend for MockBackend {
        fn apply_transparent(&mut self) -> Result<Vec<SavedCursor>, ()> {
            self.apply_calls += 1;
            if self.fail_apply {
                return Err(());
            }
            Ok(vec![
                SavedCursor {
                    id: OCR_NORMAL,
                    raw: 101,
                },
                SavedCursor {
                    id: OCR_IBEAM,
                    raw: 102,
                },
            ])
        }

        fn restore_saved(&mut self, backups: Vec<SavedCursor>) -> bool {
            self.restore_saved_calls += 1;
            !self.fail_restore && !backups.is_empty()
        }

        fn restore_spi(&mut self) {
            self.restore_spi_calls += 1;
        }
    }

    #[test]
    fn single_display_enter_exit_and_idempotency() {
        let mut st = SuppressorState::default();
        let mut backend = MockBackend::default();

        // 平时未进入 InFrame，退出调用空操作
        assert!(!st.set_in_frame(0, false, &mut backend));
        assert_eq!(backend.apply_calls, 0);
        assert_eq!(backend.restore_saved_calls, 0);

        // 进入 InFrame：只替换一次，重复报告幂等
        assert!(st.set_in_frame(0, true, &mut backend));
        assert!(st.suppressed);
        assert!(st.set_in_frame(0, true, &mut backend));
        assert_eq!(backend.apply_calls, 1);

        // 退出 InFrame：立刻恢复且不触发 SPI 兜底
        assert!(!st.set_in_frame(0, false, &mut backend));
        assert!(!st.suppressed);
        assert_eq!(backend.restore_saved_calls, 1);
        assert_eq!(backend.restore_spi_calls, 0);
        assert!(st.last_restored.is_some());
    }

    #[test]
    fn multi_display_ref_counting() {
        let mut st = SuppressorState::default();
        let mut backend = MockBackend::default();

        assert!(st.set_in_frame(0, true, &mut backend));
        assert!(st.set_in_frame(1, true, &mut backend));
        assert_eq!(backend.apply_calls, 1);

        // 屏 0 退出但屏 1 仍在 InFrame，保持抑制不恢复
        assert!(!st.set_in_frame(0, false, &mut backend));
        assert!(st.suppressed);
        assert_eq!(backend.restore_saved_calls, 0);

        // 屏 1 也退出，立刻恢复
        assert!(!st.set_in_frame(1, false, &mut backend));
        assert!(!st.suppressed);
        assert_eq!(backend.restore_saved_calls, 1);
    }

    #[test]
    fn apply_failure_rolls_back_and_reports_unsuppressed() {
        let mut st = SuppressorState::default();
        let mut backend = MockBackend {
            fail_apply: true,
            ..Default::default()
        };

        assert!(!st.set_in_frame(0, true, &mut backend));
        assert!(!st.suppressed);
        assert!(st.in_frame_displays.is_empty());
    }

    #[test]
    fn incomplete_restore_falls_back_to_spi() {
        let mut st = SuppressorState::default();
        let mut backend = MockBackend {
            fail_restore: true,
            ..Default::default()
        };

        assert!(st.set_in_frame(0, true, &mut backend));
        assert!(!st.set_in_frame(0, false, &mut backend));
        assert!(!st.suppressed);
        assert_eq!(backend.restore_saved_calls, 1);
        assert_eq!(backend.restore_spi_calls, 1);
    }

    #[test]
    fn shutdown_clears_all_displays_and_restores() {
        let mut st = SuppressorState::default();
        let mut backend = MockBackend::default();

        assert!(st.set_in_frame(0, true, &mut backend));
        assert!(st.set_in_frame(2, true, &mut backend));
        st.shutdown(&mut backend);

        assert!(!st.suppressed);
        assert!(st.in_frame_displays.is_empty());
        assert_eq!(backend.restore_saved_calls, 1);
    }

    #[test]
    fn ignore_transparent_shape_window_and_pixel_check() {
        let mut st = SuppressorState::default();
        let mut backend = MockBackend::default();
        let t0 = Instant::now();

        assert!(!st.should_ignore_transparent_shape(t0));
        assert!(st.set_in_frame(0, true, &mut backend));
        assert!(st.should_ignore_transparent_shape(t0));
        assert!(!st.set_in_frame(0, false, &mut backend));

        let restored_at = st.last_restored.unwrap();
        assert!(st.should_ignore_transparent_shape(restored_at + Duration::from_millis(200)));
        assert!(!st.should_ignore_transparent_shape(restored_at + Duration::from_millis(600)));

        let blank = CursorShape {
            width: 2,
            height: 2,
            hot_x: 0,
            hot_y: 0,
            rgba: vec![0, 0, 0, 0, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        };
        assert!(is_fully_transparent(&blank));

        let visible = CursorShape {
            width: 2,
            height: 1,
            hot_x: 0,
            hot_y: 0,
            rgba: vec![0, 0, 0, 0, 255, 255, 255, 255],
        };
        assert!(!is_fully_transparent(&visible));
        assert!(!is_fully_transparent(&CursorShape {
            width: 0,
            height: 0,
            hot_x: 0,
            hot_y: 0,
            rgba: vec![],
        }));
    }
}
