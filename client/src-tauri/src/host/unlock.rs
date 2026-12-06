//! Windows 锁屏界面「一键登录」：唤醒屏幕、掀开锁屏壁纸（或发送 SAS）、清空并注入密码后回车登录。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tracing::{debug, info, warn};
use windows::Win32::Foundation::FreeLibrary;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Power::{
    ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_A, VK_BACK,
    VK_CONTROL, VK_RETURN, VK_SPACE,
};
use windows::core::{BOOL, s, w};
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

use super::desktop;
use super::input::INJECTED;

/// 同一时刻只允许一个一键登录流程在跑，防止连点导致按键交错。
static UNLOCKING: AtomicBool = AtomicBool::new(false);

const SECURE_DESKTOP_WAIT: Duration = Duration::from_millis(1000);
const SECURE_DESKTOP_POLL: Duration = Duration::from_millis(50);
const LOGONUI_FOCUS_SETTLE: Duration = Duration::from_millis(250);
const CLEAR_BOX_SETTLE: Duration = Duration::from_millis(30);
const SUBMIT_SETTLE: Duration = Duration::from_millis(50);

/// 解锁执行结果（供会话决定是否向控制端下发提示）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnlockOutcome {
    /// 已在安全桌面上执行注入
    Attempted,
    /// 未以 SYSTEM 服务模式运行，无权限注入 `Winlogon`
    NeedsService,
    /// 上一次一键登录尚未结束，忽略本次并发请求
    Busy,
    /// 当前未处于锁屏状态，无需解锁
    NotLocked,
}

/// 持有明文密码并在离开作用域时立即清零底层字节缓冲区。
struct SecretPassword(String);

impl SecretPassword {
    fn new(s: String) -> Self {
        Self(s)
    }

    fn as_str(&self) -> &str {
        &self.0
    }

    fn zeroize(&mut self) {
        // SAFETY: 将 `String` 底层缓冲区按字节置 0，`0u8` 是合法的 UTF-8 字符序列。
        unsafe {
            self.0.as_bytes_mut().fill(0);
        }
        self.0.clear();
    }
}

impl Drop for SecretPassword {
    fn drop(&mut self) {
        self.zeroize();
    }
}

struct UnlockGuard;

impl UnlockGuard {
    fn try_acquire() -> Option<Self> {
        UNLOCKING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for UnlockGuard {
    fn drop(&mut self) {
        UNLOCKING.store(false, Ordering::Release);
    }
}

/// 在独立 OS 线程上执行解锁流程（避免 `SetThreadDesktop` 污染 tokio 线程池），并在所有路径下清零密码内存。
pub async fn run(password: String) -> UnlockOutcome {
    let secret = SecretPassword::new(password);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("airhand-unlock".into())
        .spawn(move || {
            let outcome = run_blocking(secret);
            let _ = tx.send(outcome);
        });
    if let Err(e) = spawned {
        warn!("failed to spawn unlock thread: {e}");
        return UnlockOutcome::NotLocked;
    }
    rx.await.unwrap_or(UnlockOutcome::NotLocked)
}

fn run_blocking(mut secret: SecretPassword) -> UnlockOutcome {
    if !crate::winsvc::is_agent() {
        secret.zeroize();
        return UnlockOutcome::NeedsService;
    }
    let Some(_guard) = UnlockGuard::try_acquire() else {
        secret.zeroize();
        debug!("ignoring concurrent unlock request");
        return UnlockOutcome::Busy;
    };
    if !desktop::is_session_locked() {
        secret.zeroize();
        return UnlockOutcome::NotLocked;
    }

    info!("starting lock-screen one-click unlock");
    unsafe {
        SetThreadExecutionState(ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
    }

    if requires_cad() {
        if !send_sas() {
            warn!("SendSAS failed; falling back to input desktop wake");
            dismiss_lock_overlay();
        }
    } else if !desktop::input_is_secure() {
        dismiss_lock_overlay();
    }

    wait_for_secure_desktop();
    std::thread::sleep(LOGONUI_FOCUS_SETTLE);

    if !desktop::follow() {
        warn!("unable to switch to input desktop before password injection");
        secret.zeroize();
        return UnlockOutcome::NeedsService;
    }

    // 先发送 Ctrl+A + Backspace，防止锁屏框原本已聚焦时因前面的 Space 残留空格或旧字符。
    clear_password_box();
    std::thread::sleep(CLEAR_BOX_SETTLE);

    inject_unicode_password(secret.as_str());
    secret.zeroize();

    std::thread::sleep(SUBMIT_SETTLE);
    send_key(VK_RETURN);

    UnlockOutcome::Attempted
}

fn wait_for_secure_desktop() {
    let deadline = std::time::Instant::now() + SECURE_DESKTOP_WAIT;
    while !desktop::input_is_secure() && std::time::Instant::now() < deadline {
        std::thread::sleep(SECURE_DESKTOP_POLL);
    }
}

fn requires_cad() -> bool {
    let Ok(key) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System")
    else {
        return false;
    };
    matches!(key.get_value::<u32, _>("DisableCAD"), Ok(0))
}

fn send_sas() -> bool {
    type SendSasFn = unsafe extern "system" fn(as_user: BOOL);
    unsafe {
        let Ok(module) = LoadLibraryW(w!("sas.dll")) else {
            return false;
        };
        let proc = GetProcAddress(module, s!("SendSAS"));
        let ok = if let Some(f) = proc {
            let send_sas: SendSasFn = std::mem::transmute(f);
            send_sas(BOOL(0));
            true
        } else {
            false
        };
        let _ = FreeLibrary(module);
        ok
    }
}

fn dismiss_lock_overlay() {
    if !desktop::follow() {
        return;
    }
    let batch = [
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 1,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_MOVE,
                    time: 0,
                    dwExtraInfo: INJECTED,
                },
            },
        },
        keybd_vk(VK_SPACE, KEYBD_EVENT_FLAGS(0)),
        keybd_vk(VK_SPACE, KEYEVENTF_KEYUP),
    ];
    send_inputs(&batch);
}

fn clear_password_box() {
    let batch = [
        keybd_vk(VK_CONTROL, KEYBD_EVENT_FLAGS(0)),
        keybd_vk(VK_A, KEYBD_EVENT_FLAGS(0)),
        keybd_vk(VK_A, KEYEVENTF_KEYUP),
        keybd_vk(VK_CONTROL, KEYEVENTF_KEYUP),
        keybd_vk(VK_BACK, KEYBD_EVENT_FLAGS(0)),
        keybd_vk(VK_BACK, KEYEVENTF_KEYUP),
    ];
    send_inputs(&batch);
}

fn inject_unicode_password(password: &str) {
    let mut batch: Vec<INPUT> = Vec::with_capacity(password.len() * 2);
    for unit in password.encode_utf16() {
        batch.push(keybd_scan(unit, KEYEVENTF_UNICODE));
        batch.push(keybd_scan(unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }
    if !batch.is_empty() {
        send_inputs(&batch);
    }
}

fn send_key(vk: VIRTUAL_KEY) {
    let batch = [
        keybd_vk(vk, KEYBD_EVENT_FLAGS(0)),
        keybd_vk(vk, KEYEVENTF_KEYUP),
    ];
    send_inputs(&batch);
}

fn send_inputs(batch: &[INPUT]) {
    crate::host::dpi_aware(|| unsafe {
        SendInput(batch, std::mem::size_of::<INPUT>() as i32);
    });
}

fn keybd_vk(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECTED,
            },
        },
    }
}

fn keybd_scan(scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECTED,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_password_zeroizes_underlying_buffer() {
        let mut s = SecretPassword::new("P@ssw0rd!123".to_string());
        let ptr = s.0.as_ptr();
        let cap = s.0.capacity();
        assert!(cap >= 12);
        s.zeroize();
        assert!(s.0.is_empty());
        // SAFETY: 仍在 `SecretPassword` 生命周期内，`0..12` 属于已分配容量。
        let wiped = unsafe { std::slice::from_raw_parts(ptr, 12) };
        assert!(wiped.iter().all(|&b| b == 0));
    }

    #[test]
    fn unlock_guard_prevents_concurrent_runs() {
        let g1 = UnlockGuard::try_acquire();
        assert!(g1.is_some());
        assert!(UnlockGuard::try_acquire().is_none());
        drop(g1);
        assert!(UnlockGuard::try_acquire().is_some());
    }
}
