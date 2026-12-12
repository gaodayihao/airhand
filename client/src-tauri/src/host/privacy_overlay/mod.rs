//! Windows 10 2004+ (Build 19041+) 多屏隐私屏保遮罩（`Overlay` 模式）。
//!
//! 在不改动显示器拓扑、不进行任何进程注入的前提下，为每块物理显示器创建独立全屏置顶遮罩窗，
//! 并调用 `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` 让远程 DXGI 采集完全穿透遮罩。

mod render;
mod window;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, Once, mpsc};
use std::time::Duration;

use airhand_proto::session::sanitize_privacy_preset;
use tracing::warn;
use windows::Win32::Graphics::Dwm::DwmIsCompositionEnabled;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
use windows::core::{BOOL, s, w};

const MIN_WIN10_BUILD: u32 = 19041;
const START_TIMEOUT: Duration = Duration::from_secs(3);

static PANIC_HOOK: Once = Once::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
static CONTROLLER: LazyLock<Mutex<Option<window::Handle>>> = LazyLock::new(|| Mutex::new(None));

#[repr(C)]
struct OsVersionInfoW {
    dw_os_version_info_size: u32,
    dw_major_version: u32,
    dw_minor_version: u32,
    dw_build_number: u32,
    dw_platform_id: u32,
    sz_csd_version: [u16; 128],
}

fn os_version() -> Option<(u32, u32)> {
    unsafe {
        let ntdll = GetModuleHandleW(w!("ntdll.dll")).ok()?;
        let proc = GetProcAddress(ntdll, s!("RtlGetVersion"))?;
        let rtl_get_version: unsafe extern "system" fn(*mut OsVersionInfoW) -> i32 =
            std::mem::transmute(proc);
        let mut info = OsVersionInfoW {
            dw_os_version_info_size: std::mem::size_of::<OsVersionInfoW>() as u32,
            dw_major_version: 0,
            dw_minor_version: 0,
            dw_build_number: 0,
            dw_platform_id: 0,
            sz_csd_version: [0; 128],
        };
        if rtl_get_version(&mut info) == 0 {
            Some((info.dw_major_version, info.dw_build_number))
        } else {
            None
        }
    }
}

pub(crate) fn evaluate_support(
    major: u32,
    build: u32,
    dwm_enabled: bool,
    remote_session: bool,
    d3d_fullscreen: bool,
) -> Result<(), String> {
    if major < 10 || (major == 10 && build < MIN_WIN10_BUILD) {
        return Err(format!(
            "privacy overlay requires Windows 10 2004+ (build >= {MIN_WIN10_BUILD}), got {major}.{build}"
        ));
    }
    if !dwm_enabled {
        return Err("DWM desktop composition is disabled".to_string());
    }
    if remote_session {
        return Err("privacy overlay is unavailable inside an RDP remote session".to_string());
    }
    if d3d_fullscreen {
        return Err(
            "exclusive Direct3D full-screen app is running; switch to borderless or use DisplayOff mode"
                .to_string(),
        );
    }
    Ok(())
}

/// 探测当前 Windows 主机是否满足多屏隐私屏保遮罩条件。
#[allow(dead_code)]
pub(crate) fn supported() -> Result<(), String> {
    let (major, build) = os_version().unwrap_or((0, 0));
    let dwm_enabled = unsafe { DwmIsCompositionEnabled() }
        .map(|b: BOOL| b.as_bool())
        .unwrap_or(false);
    let remote_session = unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0;
    let d3d_fullscreen = unsafe { SHQueryUserNotificationState() }
        .map(|st| st == QUNS_RUNNING_D3D_FULL_SCREEN)
        .unwrap_or(false);
    evaluate_support(major, build, dwm_enabled, remote_session, d3d_fullscreen)
}

fn install_panic_hook() {
    PANIC_HOOK.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            stop();
            prev(info);
        }));
    });
}

/// 启动多屏隐私屏保遮罩并应用预设；若已开启则直接切换预设。
#[allow(dead_code)]
pub(crate) fn start(preset: &str) -> Result<(), String> {
    let preset = sanitize_privacy_preset(preset);
    supported()?;
    install_panic_hook();

    let mut guard = CONTROLLER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(handle) = guard.as_ref() {
        if handle.update_preset(preset) {
            return Ok(());
        }
        if let Some(old) = guard.take() {
            old.stop_and_join();
        }
    }

    let (ready_tx, ready_rx) = mpsc::channel();
    let handle = window::spawn(preset, ready_tx)?;
    match ready_rx.recv_timeout(START_TIMEOUT) {
        Ok(Ok(())) => {
            ACTIVE.store(true, Ordering::Release);
            crate::transfer_hud::set_privacy_suppressed(true);
            *guard = Some(handle);
            Ok(())
        }
        Ok(Err(e)) => {
            ACTIVE.store(false, Ordering::Release);
            handle.stop_and_join();
            Err(e)
        }
        Err(_) => {
            ACTIVE.store(false, Ordering::Release);
            handle.stop_and_join();
            Err("timed out waiting for privacy overlay windows to initialize".to_string())
        }
    }
}

/// 实时切换当前隐私屏保预设（未开启时忽略）。
#[allow(dead_code)]
pub(crate) fn update_preset(preset: &str) {
    let preset = sanitize_privacy_preset(preset);
    let guard = CONTROLLER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(handle) = guard.as_ref()
        && !handle.update_preset(preset)
    {
        warn!("failed to send preset update to privacy overlay thread");
    }
}

/// 销毁所有隐私屏保遮罩窗并等待线程退出。
pub(crate) fn stop() {
    ACTIVE.store(false, Ordering::Release);
    crate::transfer_hud::set_privacy_suppressed(false);
    let handle = CONTROLLER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(h) = handle {
        h.stop_and_join();
    }
}

/// 进程/服务退出前调用，确保全部遮罩窗与钩子清理完成。
#[allow(dead_code)]
pub(crate) fn shutdown() {
    stop();
}

/// 当前是否处于隐私屏保遮罩激活状态。
#[allow(dead_code)]
pub(crate) fn is_active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_sanitization_falls_back_to_black() {
        assert_eq!(sanitize_privacy_preset("black"), "black");
        assert_eq!(sanitize_privacy_preset("bsod"), "bsod");
        assert_eq!(sanitize_privacy_preset("ai_terminal"), "ai_terminal");
        assert_eq!(sanitize_privacy_preset("overtime_desk"), "overtime_desk");
        assert_eq!(sanitize_privacy_preset("no_peeking"), "no_peeking");
        assert_eq!(sanitize_privacy_preset("coffee_coder"), "coffee_coder");
        assert_eq!(sanitize_privacy_preset(""), "black");
        assert_eq!(sanitize_privacy_preset("unknown_theme"), "black");
        assert_eq!(
            sanitize_privacy_preset("over_32_bytes_long_invalid_preset_id"),
            "black"
        );
    }

    #[test]
    fn evaluate_support_boundary_conditions() {
        assert!(evaluate_support(10, 19041, true, false, false).is_ok());
        assert!(evaluate_support(10, 22631, true, false, false).is_ok());
        assert!(evaluate_support(11, 26100, true, false, false).is_ok());

        assert!(evaluate_support(10, 19040, true, false, false).is_err());
        assert!(evaluate_support(6, 9600, true, false, false).is_err());
        assert!(evaluate_support(10, 19041, false, false, false).is_err());
        assert!(evaluate_support(10, 19041, true, true, false).is_err());
        assert!(evaluate_support(10, 19041, true, false, true).is_err());
    }
}
