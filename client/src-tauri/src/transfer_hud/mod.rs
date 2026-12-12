//! 原生 Win32 右下角悬浮文件传输进度卡片（见三期实施计划 Task 4）。
//!
//! 同时服务于：
//! 1. 被控端接收/发送文件（含普通进程模式与 `winsvc` 服务模式经命名管道转发至托盘渲染）；
//! 2. 桌面控制端会话内的剪贴板与独立文件浏览器传输。
//!
//! 隐私红线：当被控端正处于 `PrivacyMode::Overlay` 防窥遮罩状态时，卡片自动抑制并隐藏，
//! 避免向屏幕旁人暴露正在传输的文件名与进度。

#[cfg(windows)]
mod window;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use airhand_link::files::{Files, TransferProgressEvent};
use airhand_proto::fs::{FsTransferState, TransferDirection};
use tokio::sync::broadcast::error::RecvError;

static PRIVACY_SUPPRESSED: AtomicBool = AtomicBool::new(false);
static NEXT_WATCH_ID: AtomicU64 = AtomicU64::new(1);
static HOST_FILES: LazyLock<Mutex<HashMap<u64, Files>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// 更新或显示右下角传输进度卡片。
///
/// 仅在真实传输阶段调用；被控端处于防窥遮罩时会被抑制。
pub(crate) fn update(
    event: TransferProgressEvent,
    on_cancel: Option<Arc<dyn Fn() + Send + Sync>>,
) {
    if is_privacy_suppressed() {
        hide();
        return;
    }
    #[cfg(windows)]
    window::update(event, on_cancel);
    #[cfg(not(windows))]
    let _ = (event, on_cancel);
}

/// 立即隐藏悬浮进度卡片（不销毁消息线程）。
pub(crate) fn hide() {
    #[cfg(windows)]
    window::hide();
}

/// 进程/服务退出前调用，销毁窗口并等待消息线程退出。
pub(crate) fn shutdown() {
    #[cfg(windows)]
    window::shutdown();
}

/// 切换防窥遮罩抑制状态。开启防窥遮罩时立即隐藏所有本地/托盘卡片。
pub(crate) fn set_privacy_suppressed(suppressed: bool) {
    PRIVACY_SUPPRESSED.store(suppressed, Ordering::Release);
    if suppressed {
        hide();
        #[cfg(windows)]
        if crate::winsvc::is_agent() {
            crate::winsvc::clip::hud_hide();
        }
    }
}

/// 当前是否因防窥遮罩而抑制悬浮卡片显示。
pub(crate) fn is_privacy_suppressed() -> bool {
    PRIVACY_SUPPRESSED.load(Ordering::Acquire)
}

/// 注册并订阅被控端会话的 `Files::progress()` 事件流，驱动本机（或服务模式托盘）悬浮卡片。
pub(crate) fn watch_host_files(files: Files) -> tokio::task::JoinHandle<()> {
    let watch_id = NEXT_WATCH_ID.fetch_add(1, Ordering::Relaxed);
    HOST_FILES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(watch_id, files.clone());

    let mut rx = files.progress();
    tokio::spawn(async move {
        struct Guard(u64);
        impl Drop for Guard {
            fn drop(&mut self) {
                HOST_FILES
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&self.0);
            }
        }
        let _guard = Guard(watch_id);
        let mut last_active: Option<TransferProgressEvent> = None;

        loop {
            match rx.recv().await {
                Ok(ev) => {
                    if ev.state == FsTransferState::Active {
                        last_active = Some(ev.clone());
                    } else if last_active
                        .as_ref()
                        .is_some_and(|a| a.clip == ev.clip && a.fetch == ev.fetch && a.job_id == ev.job_id)
                    {
                        last_active = None;
                    }
                    if is_privacy_suppressed() {
                        hide();
                        #[cfg(windows)]
                        if crate::winsvc::is_agent() {
                            crate::winsvc::clip::hud_hide();
                        }
                        continue;
                    }
                    #[cfg(windows)]
                    if crate::winsvc::is_agent() {
                        crate::winsvc::clip::hud_progress(ev);
                        continue;
                    }
                    let files_c = files.clone();
                    let dir = ev.direction;
                    let fetch = ev.fetch;
                    let job_id = ev.job_id;
                    let cancel: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                        files_c.cancel_transfer(dir, fetch, job_id);
                    });
                    update(ev, Some(cancel));
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            }
        }
        if let Some(mut ev) = last_active.take() {
            ev.state = FsTransferState::Failed;
            ev.speed_bps = 0;
            ev.error = Some(airhand_proto::files::FileError::Closed);
            if !is_privacy_suppressed() {
                #[cfg(windows)]
                if crate::winsvc::is_agent() {
                    crate::winsvc::clip::hud_progress(ev);
                    return;
                }
                update(ev, None);
            }
        }
    })
}

/// Windows 服务模式（托盘点击卡片取消按钮）由被控端执行实际传输取消。
#[cfg(windows)]
pub(crate) fn trigger_host_cancel(
    direction: TransferDirection,
    fetch: u32,
    job_id: Option<u64>,
) {
    let list: Vec<Files> = HOST_FILES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .cloned()
        .collect();
    for files in list {
        files.cancel_transfer(direction, fetch, job_id);
    }
}

pub(crate) fn progress_percent(done: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    ((done.min(total) as u128 * 100) / total as u128).min(100) as u8
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * KB;
    const GB: f64 = 1024.0 * MB;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub(crate) fn format_speed(bps: u64) -> String {
    format!("{}/s", format_bytes(bps))
}

pub(crate) fn hud_title(
    direction: TransferDirection,
    is_clipboard: bool,
    state: FsTransferState,
) -> String {
    match state {
        FsTransferState::Completed => tr!("文件传输已完成", "Transfer complete"),
        FsTransferState::Cancelled => tr!("文件传输已取消", "Transfer cancelled"),
        FsTransferState::Failed => tr!("文件传输失败", "Transfer failed"),
        _ => match (direction, is_clipboard) {
            (TransferDirection::Receive, true) => {
                tr!("正在接收剪贴板文件", "Receiving clipboard file")
            }
            (TransferDirection::Send, true) => tr!("正在发送剪贴板文件", "Sending clipboard file"),
            (TransferDirection::Receive, false) => tr!("正在接收文件", "Receiving file"),
            (TransferDirection::Send, false) => tr!("正在发送文件", "Sending file"),
            (_, true) => tr!("正在传输剪贴板文件", "Transferring clipboard file"),
            (_, false) => tr!("正在传输文件", "Transferring file"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{self, Lang};

    #[test]
    fn formats_bytes_and_speeds_cleanly() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(10 * 1024), "10 KB");
        assert_eq!(format_bytes(25 * 1024 * 1024 + 512 * 1024), "25.5 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");

        assert_eq!(format_speed(0), "0 B/s");
        assert_eq!(format_speed(25 * 1024 * 1024 + 512 * 1024), "25.5 MB/s");
    }

    #[test]
    fn percent_handles_zero_and_clamps() {
        assert_eq!(progress_percent(0, 0), 0);
        assert_eq!(progress_percent(50, 0), 0);
        assert_eq!(progress_percent(0, 1000), 0);
        assert_eq!(progress_percent(680, 1000), 68);
        assert_eq!(progress_percent(1500, 1000), 100);
    }

    #[test]
    fn titles_reflect_direction_clipboard_and_state() {
        let prev = i18n::current();
        i18n::set(Lang::En);
        assert_eq!(
            hud_title(TransferDirection::Receive, true, FsTransferState::Active),
            "Receiving clipboard file"
        );
        assert_eq!(
            hud_title(TransferDirection::Send, false, FsTransferState::Active),
            "Sending file"
        );
        assert_eq!(
            hud_title(TransferDirection::Receive, true, FsTransferState::Completed),
            "Transfer complete"
        );
        assert_eq!(
            hud_title(TransferDirection::Receive, true, FsTransferState::Cancelled),
            "Transfer cancelled"
        );
        assert_eq!(
            hud_title(TransferDirection::Receive, true, FsTransferState::Failed),
            "Transfer failed"
        );
        i18n::set(Lang::Zh);
        assert_eq!(
            hud_title(TransferDirection::Receive, true, FsTransferState::Active),
            "正在接收剪贴板文件"
        );
        assert_eq!(
            hud_title(TransferDirection::Send, true, FsTransferState::Active),
            "正在发送剪贴板文件"
        );
        i18n::set(prev);
    }

    #[test]
    fn privacy_suppression_toggles_cleanly() {
        set_privacy_suppressed(false);
        assert!(!is_privacy_suppressed());
        set_privacy_suppressed(true);
        assert!(is_privacy_suppressed());
        set_privacy_suppressed(false);
        assert!(!is_privacy_suppressed());
    }
}
