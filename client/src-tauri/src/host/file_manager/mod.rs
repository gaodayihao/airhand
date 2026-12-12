//! 被控端安全文件系统服务（见三期实施计划 Task 3）。
//!
//! 同时服务于无画面独立文件会话（`host::file_session::FileSession`）与常规控屏桌面会话
//! （`host::session::Desktop`），共用同一套路径安全校验、分页目录列举与原子落盘传输引擎。

pub(crate) mod listing;
pub(crate) mod transfer;

use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use airhand_link::files::{Files, RemoteOffer};
use airhand_link::host::Outbox;
use airhand_proto::fs::{FileRateLimit, FsError, FsEvent, FsRequest, FsRoot, FsRootKind};
use airhand_proto::session::HostMsg;
use anyhow::Result;
use tokio::sync::{broadcast, watch};
use tracing::{info, warn};

use crate::config;

/// 允许独立文件传输：启动时按 `config.toml` 的 `file_transfer`（默认开启）。
static ALLOWED: LazyLock<watch::Sender<bool>> =
    LazyLock::new(|| watch::Sender::new(config::settings().file_transfer));

/// 现在是否允许无画面独立文件传输会话（`DesktopGate` 据此决定握手是否放行）。
pub fn allowed() -> bool {
    *ALLOWED.borrow()
}

/// 订阅独立文件传输开关变化（`FileSession` 监听，被禁时立即结束会话）。
pub fn subscribe_allowed() -> watch::Receiver<bool> {
    ALLOWED.subscribe()
}

/// 更新内存中的独立文件传输开关（供测试或后续设置面板联动使用）。
#[allow(dead_code)]
pub fn set_allowed(on: bool) {
    ALLOWED.send_replace(on);
}

/// 校验单个文件/目录名称（不含路径分隔符、不含保留字与非法字符）。
pub(crate) fn validate_single_name(name: &str) -> std::result::Result<(), (FsError, String)> {
    if !airhand_proto::files::valid_name(name) {
        return Err((FsError::InvalidPath, format!("invalid entry name: {name:?}")));
    }
    #[cfg(windows)]
    {
        if name
            .chars()
            .any(|c| c < ' ' || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        {
            return Err((
                FsError::InvalidPath,
                format!("entry name contains forbidden Windows characters: {name:?}"),
            ));
        }
        if name.ends_with(['.', ' ']) {
            return Err((
                FsError::InvalidPath,
                format!("entry name cannot end with dot or space: {name:?}"),
            ));
        }
        let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit()
                && stem.as_bytes()[3] != b'0');
        if reserved {
            return Err((
                FsError::InvalidPath,
                format!("entry name uses reserved Windows device name: {name:?}"),
            ));
        }
    }
    Ok(())
}

/// 去掉 Windows `canonicalize` 产出的 `\\?\` / `\\?\UNC\` 前缀，并规范化末尾分隔符。
pub(crate) fn strip_verbatim_prefix(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    let cleaned = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.into_owned()
    };
    #[cfg(not(windows))]
    let cleaned = raw.into_owned();

    // 保留根路径本身（如 `C:\` 或 `/`），其余路径去掉多余末尾分隔符
    #[cfg(windows)]
    {
        let b = cleaned.as_bytes();
        if b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return format!("{cleaned}\\");
        }
        if b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
        {
            return format!("{}:\\", cleaned.chars().next().unwrap());
        }
        cleaned.trim_end_matches(['\\', '/']).to_string()
    }
    #[cfg(not(windows))]
    {
        if cleaned == "/" {
            cleaned
        } else {
            cleaned.trim_end_matches('/').to_string()
        }
    }
}

/// 对输入原始路径做静态安全校验（拒绝空路径、`\0`、`.` / `..`、UNC/设备路径与 NTFS ADS）。
pub(crate) fn validate_raw_path(raw: &str) -> std::result::Result<PathBuf, (FsError, String)> {
    if raw.is_empty() || raw.contains('\0') {
        return Err((FsError::InvalidPath, "empty path or null byte".into()));
    }
    for seg in raw.split(['/', '\\']) {
        if seg == "." || seg == ".." {
            return Err((
                FsError::InvalidPath,
                "path traversal segments '.' or '..' are forbidden".into(),
            ));
        }
    }

    #[cfg(windows)]
    let normalized = {
        if raw.starts_with(r"\\") || raw.starts_with("//") {
            return Err((
                FsError::InvalidPath,
                "UNC and Windows device paths are not allowed".into(),
            ));
        }
        let bytes = raw.as_bytes();
        if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
            return Err((
                FsError::InvalidPath,
                format!("path must be an absolute drive path: {raw:?}"),
            ));
        }
        // 拒绝 `C:foo` 相对盘符路径，仅接受 `C:`、`C:\...`、`C:/...`
        if bytes.len() > 2 && bytes[2] != b'\\' && bytes[2] != b'/' {
            return Err((
                FsError::InvalidPath,
                format!("drive-relative path is not allowed: {raw:?}"),
            ));
        }
        // 除第 2 个字符的盘符冒号外，其余位置一律禁止 `:`（拦截 NTFS ADS 备用数据流）
        if raw[2..].contains(':') {
            return Err((
                FsError::InvalidPath,
                format!("NTFS alternate data streams are forbidden: {raw:?}"),
            ));
        }
        if bytes.len() == 2 {
            format!("{raw}\\")
        } else {
            raw.replace('/', "\\")
        }
    };

    #[cfg(not(windows))]
    let normalized = {
        if !raw.starts_with('/') {
            return Err((
                FsError::InvalidPath,
                format!("path must be absolute: {raw:?}"),
            ));
        }
        raw.to_string()
    };

    let path = PathBuf::from(&normalized);
    for comp in path.components() {
        match comp {
            Component::CurDir | Component::ParentDir => {
                return Err((
                    FsError::InvalidPath,
                    "path traversal components are forbidden".into(),
                ));
            }
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {}
        }
    }
    Ok(path)
}

/// 逐段检查路径上是否存在符号链接/Reparse Point。
fn reject_intermediate_symlinks(
    path: &Path,
    reject_final_symlink: bool,
) -> std::result::Result<(), (FsError, String)> {
    let mut cur = PathBuf::new();
    let comps: Vec<_> = path.components().collect();
    for (idx, comp) in comps.iter().enumerate() {
        cur.push(comp.as_os_str());
        if matches!(comp, Component::Prefix(_) | Component::RootDir) {
            continue;
        }
        let is_last = idx + 1 == comps.len();
        if is_last && !reject_final_symlink {
            continue;
        }
        let meta = std::fs::symlink_metadata(&cur)
            .map_err(|e| (map_io_error(&e), format!("stat {}: {e}", cur.display())))?;
        if meta.file_type().is_symlink() {
            return Err((
                FsError::Denied,
                format!("symbolic links are not allowed along path: {}", cur.display()),
            ));
        }
    }
    Ok(())
}

/// 解析已存在的目录路径（拒绝符号链接穿越与非目录），返回规范化后的 `PathBuf`。
pub(crate) fn resolve_existing_dir(raw: &str) -> std::result::Result<PathBuf, (FsError, String)> {
    let parsed = validate_raw_path(raw)?;
    reject_intermediate_symlinks(&parsed, true)?;
    let meta = std::fs::symlink_metadata(&parsed)
        .map_err(|e| (map_io_error(&e), format!("stat {}: {e}", parsed.display())))?;
    if meta.file_type().is_symlink() {
        return Err((FsError::Denied, "directory cannot be a symbolic link".into()));
    }
    if !meta.is_dir() {
        return Err((
            FsError::InvalidPath,
            format!("not a directory: {}", parsed.display()),
        ));
    }
    let real = std::fs::canonicalize(&parsed)
        .map_err(|e| (map_io_error(&e), format!("canonicalize {}: {e}", parsed.display())))?;
    let stripped = PathBuf::from(strip_verbatim_prefix(&real));
    Ok(stripped)
}

/// 解析已存在的任意路径（文件/目录/最后一段自身是符号链接均不跟随），仅拒绝中间路径段中的符号链接。
pub(crate) fn resolve_existing_any(raw: &str) -> std::result::Result<PathBuf, (FsError, String)> {
    let parsed = validate_raw_path(raw)?;
    reject_intermediate_symlinks(&parsed, false)?;
    let _meta = std::fs::symlink_metadata(&parsed)
        .map_err(|e| (map_io_error(&e), format!("stat {}: {e}", parsed.display())))?;
    if let Some(parent) = parsed.parent() {
        let real_parent = std::fs::canonicalize(parent).map_err(|e| {
            (
                map_io_error(&e),
                format!("canonicalize parent {}: {e}", parent.display()),
            )
        })?;
        let mut clean = PathBuf::from(strip_verbatim_prefix(&real_parent));
        if let Some(name) = parsed.file_name() {
            clean.push(name);
        }
        Ok(clean)
    } else {
        Ok(PathBuf::from(strip_verbatim_prefix(&parsed)))
    }
}

/// 解析待新建的子项路径：先校验父目录存在且非链接，再校验单段文件名合法。
pub(crate) fn resolve_new_child(
    parent_raw: &str,
    name: &str,
) -> std::result::Result<PathBuf, (FsError, String)> {
    validate_single_name(name)?;
    let parent = resolve_existing_dir(parent_raw)?;
    Ok(parent.join(name))
}

/// 判断路径是否为磁盘根目录（如 `C:\` 或 `/`），禁止删除或重命名根目录。
pub(crate) fn is_root_path(path: &Path) -> bool {
    path.parent().is_none()
}

pub(crate) fn map_io_error(e: &std::io::Error) -> FsError {
    match e.kind() {
        std::io::ErrorKind::NotFound => FsError::NotFound,
        std::io::ErrorKind::PermissionDenied => FsError::Denied,
        std::io::ErrorKind::AlreadyExists => FsError::AlreadyExists,
        std::io::ErrorKind::DirectoryNotEmpty => FsError::NotEmpty,
        _ => FsError::Io,
    }
}

/// 枚举本机根目录入口（桌面 / 下载 / 文档 / 主目录 / 磁盘盘符）。
pub fn list_roots() -> Vec<FsRoot> {
    #[cfg(windows)]
    {
        list_roots_windows()
    }
    #[cfg(not(windows))]
    {
        list_roots_unix()
    }
}

#[cfg(windows)]
fn list_roots_windows() -> Vec<FsRoot> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::System::RemoteDesktop::{ProcessIdToSessionId, WTSQueryUserToken};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Profile,
        KNOWN_FOLDER_FLAG, SHGetKnownFolderPath,
    };
    use windows::core::{GUID, PCWSTR};

    const DRIVE_UNKNOWN: u32 = 0;
    const DRIVE_NO_ROOT_DIR: u32 = 1;

    struct OwnedToken(HANDLE);
    impl Drop for OwnedToken {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    // 服务模式（SYSTEM）下通过当前控制台会话令牌查真实登录用户的目录，避免落到 systemprofile。
    let user_token: Option<OwnedToken> = if crate::winsvc::is_agent() {
        let mut session_id = 0u32;
        let ok = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session_id) }.is_ok();
        if ok {
            let mut token = HANDLE::default();
            if unsafe { WTSQueryUserToken(session_id, &mut token) }.is_ok() && !token.is_invalid() {
                Some(OwnedToken(token))
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let known_folder = |folder_id: &GUID| -> Option<PathBuf> {
        // 服务模式下若当前无人登录（锁屏前注销），不再回退到 systemprofile。
        if crate::winsvc::is_agent() && user_token.is_none() {
            return None;
        }
        let token_handle = user_token.as_ref().map(|t| t.0);
        let raw = unsafe { SHGetKnownFolderPath(folder_id, KNOWN_FOLDER_FLAG(0), token_handle) }.ok()?;
        let text = unsafe { raw.to_string() }.ok();
        unsafe { CoTaskMemFree(Some(raw.0.cast())) };
        text.map(PathBuf::from).filter(|p| p.is_dir())
    };

    let mut roots = Vec::new();
    let known = [
        ("desktop", "Desktop", FsRootKind::Desktop, &FOLDERID_Desktop),
        (
            "downloads",
            "Downloads",
            FsRootKind::Downloads,
            &FOLDERID_Downloads,
        ),
        (
            "documents",
            "Documents",
            FsRootKind::Documents,
            &FOLDERID_Documents,
        ),
        ("home", "Home", FsRootKind::Home, &FOLDERID_Profile),
    ];

    let mut got_known = false;
    for (id, label, kind, guid) in known {
        if let Some(p) = known_folder(guid) {
            got_known = true;
            let clean = strip_verbatim_prefix(&p);
            roots.push(FsRoot {
                id: id.into(),
                name: label.into(),
                path: clean,
                kind,
                total_bytes: None,
                free_bytes: None,
            });
        }
    }

    if !got_known && !crate::winsvc::is_agent() {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let home = PathBuf::from(profile);
            for (id, label, kind, sub) in [
                ("desktop", "Desktop", FsRootKind::Desktop, Some("Desktop")),
                (
                    "downloads",
                    "Downloads",
                    FsRootKind::Downloads,
                    Some("Downloads"),
                ),
                (
                    "documents",
                    "Documents",
                    FsRootKind::Documents,
                    Some("Documents"),
                ),
                ("home", "Home", FsRootKind::Home, None),
            ] {
                let p = match sub {
                    Some(s) => home.join(s),
                    None => home.clone(),
                };
                if p.is_dir() {
                    roots.push(FsRoot {
                        id: id.into(),
                        name: label.into(),
                        path: strip_verbatim_prefix(&p),
                        kind,
                        total_bytes: None,
                        free_bytes: None,
                    });
                }
            }
        }
    }

    let mask = unsafe { GetLogicalDrives() };
    for bit in 0..26u8 {
        if (mask & (1u32 << bit)) == 0 {
            continue;
        }
        let letter = (b'A' + bit) as char;
        let drive_path = format!("{letter}:\\");
        let wide: Vec<u16> = drive_path.encode_utf16().chain(std::iter::once(0)).collect();
        let dtype = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        if dtype == DRIVE_UNKNOWN || dtype == DRIVE_NO_ROOT_DIR {
            continue;
        }

        let mut total_bytes = None;
        let mut free_bytes = None;
        let mut total = 0u64;
        let mut free = 0u64;
        if unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), None, Some(&mut total), Some(&mut free)) }.is_ok() {
            total_bytes = Some(total);
            free_bytes = Some(free);
        }

        let mut vol_buf = [0u16; 260];
        let label = if unsafe {
            GetVolumeInformationW(
                PCWSTR(wide.as_ptr()),
                Some(&mut vol_buf),
                None,
                None,
                None,
                None,
            )
        }
        .is_ok()
        {
            let end = vol_buf.iter().position(|&c| c == 0).unwrap_or(vol_buf.len());
            String::from_utf16_lossy(&vol_buf[..end]).trim().to_string()
        } else {
            String::new()
        };

        let name = if label.is_empty() {
            format!("Local Disk ({letter}:)")
        } else {
            format!("{label} ({letter}:)")
        };

        roots.push(FsRoot {
            id: format!("drive-{}", letter.to_ascii_lowercase()),
            name,
            path: drive_path,
            kind: FsRootKind::Drive,
            total_bytes,
            free_bytes,
        });
    }

    roots
}

#[cfg(not(windows))]
fn list_roots_unix() -> Vec<FsRoot> {
    let mut roots = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        let home_path = PathBuf::from(&home);
        for (id, name, kind, sub) in [
            ("desktop", "Desktop", FsRootKind::Desktop, Some("Desktop")),
            (
                "downloads",
                "Downloads",
                FsRootKind::Downloads,
                Some("Downloads"),
            ),
            (
                "documents",
                "Documents",
                FsRootKind::Documents,
                Some("Documents"),
            ),
            ("home", "Home", FsRootKind::Home, None),
        ] {
            let p = match sub {
                Some(s) => home_path.join(s),
                None => home_path.clone(),
            };
            if p.is_dir() {
                roots.push(FsRoot {
                    id: id.into(),
                    name: name.into(),
                    path: strip_verbatim_prefix(&p),
                    kind,
                    total_bytes: None,
                    free_bytes: None,
                });
            }
        }
    }
    roots.push(FsRoot {
        id: "root".into(),
        name: "/".into(),
        path: "/".into(),
        kind: FsRootKind::Drive,
        total_bytes: None,
        free_bytes: None,
    });
    roots
}

/// 会话级文件管理器服务：被 `FileSession` 与 `Desktop` 会话共用。
pub struct FileManagerService {
    session_id: u64,
    out: Outbox,
    files: Option<Files>,
    listing: listing::ListingCache,
    transfer: transfer::TransferManager,
    managed_offers: Option<broadcast::Receiver<RemoteOffer>>,
}

impl FileManagerService {
    pub fn new(session_id: u64, out: Outbox, files: Option<Files>) -> Self {
        let managed_offers = files.as_ref().map(Files::managed_offers);
        let transfer = transfer::TransferManager::new(out.clone(), files.clone());
        Self {
            session_id,
            out,
            files,
            listing: listing::ListingCache::default(),
            transfer,
            managed_offers,
        }
    }

    pub fn current_rate_limit(&self) -> FileRateLimit {
        self.files
            .as_ref()
            .map_or(FileRateLimit::Auto, Files::rate_limit)
    }

    fn send_event(&self, event: FsEvent) -> Result<()> {
        self.out.send(&HostMsg::FileManager(Some(event)))?;
        Ok(())
    }

    /// 处理控制端发来的 `FsRequest`。
    pub async fn handle_request(&mut self, req: FsRequest) -> Result<()> {
        match req {
            FsRequest::ListRoots { req } => {
                let roots = tokio::task::spawn_blocking(list_roots)
                    .await
                    .unwrap_or_default();
                self.send_event(FsEvent::Roots {
                    req,
                    roots,
                    error: None,
                    detail: None,
                })?;
            }
            FsRequest::ListDir { req, path, cursor } => {
                let ev = self.listing.list_dir(req, path, cursor).await;
                self.send_event(ev)?;
            }
            FsRequest::Mkdir { req, parent, name } => {
                let ev = match tokio::task::spawn_blocking(move || mkdir_blocking(&parent, &name))
                    .await
                {
                    Ok(Ok(parent_dir)) => {
                        self.listing.invalidate(&parent_dir);
                        FsEvent::OpResult {
                            req,
                            ok: true,
                            error: None,
                            detail: None,
                        }
                    }
                    Ok(Err((error, detail))) => FsEvent::OpResult {
                        req,
                        ok: false,
                        error: Some(error),
                        detail: Some(detail),
                    },
                    Err(e) => FsEvent::OpResult {
                        req,
                        ok: false,
                        error: Some(FsError::Io),
                        detail: Some(format!("mkdir task panicked: {e}")),
                    },
                };
                self.send_event(ev)?;
            }
            FsRequest::Rename {
                req,
                path,
                new_name,
            } => {
                let ev =
                    match tokio::task::spawn_blocking(move || rename_blocking(&path, &new_name))
                        .await
                    {
                        Ok(Ok(parent_dir)) => {
                            if let Some(dir) = parent_dir {
                                self.listing.invalidate(&dir);
                            }
                            FsEvent::OpResult {
                                req,
                                ok: true,
                                error: None,
                                detail: None,
                            }
                        }
                        Ok(Err((error, detail))) => FsEvent::OpResult {
                            req,
                            ok: false,
                            error: Some(error),
                            detail: Some(detail),
                        },
                        Err(e) => FsEvent::OpResult {
                            req,
                            ok: false,
                            error: Some(FsError::Io),
                            detail: Some(format!("rename task panicked: {e}")),
                        },
                    };
                self.send_event(ev)?;
            }
            FsRequest::Delete { req, paths } => {
                let ev = match tokio::task::spawn_blocking(move || delete_blocking(&paths)).await {
                    Ok(Ok(parents)) => {
                        for dir in parents {
                            self.listing.invalidate(&dir);
                        }
                        FsEvent::OpResult {
                            req,
                            ok: true,
                            error: None,
                            detail: None,
                        }
                    }
                    Ok(Err((error, detail))) => FsEvent::OpResult {
                        req,
                        ok: false,
                        error: Some(error),
                        detail: Some(detail),
                    },
                    Err(e) => FsEvent::OpResult {
                        req,
                        ok: false,
                        error: Some(FsError::Io),
                        detail: Some(format!("delete task panicked: {e}")),
                    },
                };
                self.send_event(ev)?;
            }
            FsRequest::PrepareDownload { req, paths } => {
                let ev = self.transfer.prepare_download(req, paths).await;
                self.send_event(ev)?;
            }
            FsRequest::PrepareUpload {
                req,
                dest_dir,
                conflict,
            } => {
                let ev = self.transfer.prepare_upload(req, dest_dir, conflict).await;
                self.send_event(ev)?;
            }
            FsRequest::CancelJob { job_id } => {
                self.transfer.cancel_job(job_id);
            }
            FsRequest::SetRateLimit { limit } => {
                if let Some(files) = &self.files {
                    files.set_rate_limit(limit);
                }
                info!(session_id = self.session_id, ?limit, "file rate limit updated");
                self.send_event(FsEvent::RateLimitState { limit })?;
            }
        }
        Ok(())
    }

    /// 等待下一条独立文件管理器的受管传输公告（控制端上传）。必须取消安全。
    pub async fn next_event(&mut self) -> RemoteOffer {
        let Some(rx) = self.managed_offers.as_mut() else {
            return std::future::pending().await;
        };
        loop {
            match rx.recv().await {
                Ok(offer) => return offer,
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    warn!(
                        session_id = self.session_id,
                        skipped,
                        "managed offer receiver lagged"
                    );
                }
                Err(broadcast::error::RecvError::Closed) => {
                    self.managed_offers = None;
                    return std::future::pending().await;
                }
            }
        }
    }

    /// 收到控制端上传的受管 `RemoteOffer`，启动异步原子落盘任务。
    pub fn handle_managed_offer(&mut self, offer: RemoteOffer) {
        self.transfer.start_upload(offer);
    }

    /// 正常结束会话前取消进行中的上传并清理残留 `.airhand.part`。
    pub async fn stop(&mut self) {
        self.transfer.stop().await;
    }
}

impl Drop for FileManagerService {
    fn drop(&mut self) {
        self.transfer.cleanup_sync();
    }
}

/// 桌面控制端本机文件浏览器宿主机实现（复用 `SafePath` 与分页快照缓存）。
#[derive(Default)]
pub struct DesktopLocalFs {
    listing: std::sync::Mutex<listing::ListingCache>,
}

impl DesktopLocalFs {
    pub fn new() -> Self {
        Self::default()
    }
}

impl airhand_link::console::LocalFsHost for DesktopLocalFs {
    fn list_roots(&self) -> Vec<FsRoot> {
        list_roots()
    }

    fn list_dir(
        &self,
        path: &str,
        cursor: Option<&str>,
    ) -> std::result::Result<airhand_link::console::LocalDirPage, (FsError, String)> {
        self.listing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .list_dir_sync(path, cursor)
    }

    fn mkdir(&self, parent: &str, name: &str) -> std::result::Result<(), (FsError, String)> {
        let parent_dir = mkdir_blocking(parent, name)?;
        self.listing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .invalidate(&parent_dir);
        Ok(())
    }

    fn rename(&self, path: &str, new_name: &str) -> std::result::Result<(), (FsError, String)> {
        if let Some(parent_dir) = rename_blocking(path, new_name)? {
            self.listing
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .invalidate(&parent_dir);
        }
        Ok(())
    }

    fn delete(&self, paths: &[String]) -> std::result::Result<(), (FsError, String)> {
        let parents = delete_blocking(paths)?;
        let mut cache = self.listing.lock().unwrap_or_else(|e| e.into_inner());
        for dir in parents {
            cache.invalidate(&dir);
        }
        Ok(())
    }

    fn resolve_existing_dir(&self, path: &str) -> std::result::Result<PathBuf, (FsError, String)> {
        resolve_existing_dir(path)
    }

    fn resolve_existing_any(&self, path: &str) -> std::result::Result<PathBuf, (FsError, String)> {
        resolve_existing_any(path)
    }

    fn validate_single_name(&self, name: &str) -> std::result::Result<(), (FsError, String)> {
        validate_single_name(name)
    }
}

fn mkdir_blocking(parent: &str, name: &str) -> std::result::Result<PathBuf, (FsError, String)> {
    let target = resolve_new_child(parent, name)?;
    let parent_dir = target
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| (FsError::InvalidPath, "missing parent directory".into()))?;
    std::fs::create_dir(&target).map_err(|e| (map_io_error(&e), format!("mkdir: {e}")))?;
    Ok(parent_dir)
}

fn rename_blocking(
    path: &str,
    new_name: &str,
) -> std::result::Result<Option<PathBuf>, (FsError, String)> {
    validate_single_name(new_name)?;
    let src = resolve_existing_any(path)?;
    if is_root_path(&src) {
        return Err((FsError::Denied, "cannot rename root directory".into()));
    }
    let parent = src
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| (FsError::Denied, "cannot rename root directory".into()))?;
    let dst = parent.join(new_name);
    if src == dst {
        return Ok(Some(parent));
    }
    // Windows 下允许仅修改大小写的原地重命名；其它情形若目标已存在则拒绝，避免静默覆盖。
    let case_only_windows = cfg!(windows)
        && src
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|old| old.eq_ignore_ascii_case(new_name));
    if !case_only_windows && std::fs::symlink_metadata(&dst).is_ok() {
        return Err((
            FsError::AlreadyExists,
            format!("destination already exists: {}", dst.display()),
        ));
    }
    std::fs::rename(&src, &dst).map_err(|e| (map_io_error(&e), format!("rename: {e}")))?;
    Ok(Some(parent))
}

fn delete_blocking(paths: &[String]) -> std::result::Result<Vec<PathBuf>, (FsError, String)> {
    if paths.is_empty() {
        return Err((FsError::InvalidPath, "delete paths cannot be empty".into()));
    }
    let mut resolved = Vec::with_capacity(paths.len());
    for raw in paths {
        let p = resolve_existing_any(raw)?;
        if is_root_path(&p) {
            return Err((
                FsError::Denied,
                format!("cannot delete root directory: {}", p.display()),
            ));
        }
        resolved.push(p);
    }

    let mut parents = Vec::new();
    for p in resolved {
        if let Some(parent) = p.parent() {
            let p_buf = parent.to_path_buf();
            if !parents.contains(&p_buf) {
                parents.push(p_buf);
            }
        }
        let meta = std::fs::symlink_metadata(&p)
            .map_err(|e| (map_io_error(&e), format!("stat {}: {e}", p.display())))?;
        if meta.file_type().is_symlink() {
            // 仅删除符号链接自身，绝不跟随删除目标目录内容
            if let Err(_e) = std::fs::remove_file(&p) {
                #[cfg(windows)]
                {
                    std::fs::remove_dir(&p)
                        .map_err(|e2| (map_io_error(&e2), format!("remove symlink: {e2}")))?;
                }
                #[cfg(not(windows))]
                {
                    return Err((map_io_error(&_e), format!("remove symlink: {_e}")));
                }
            }
        } else if meta.is_dir() {
            std::fs::remove_dir_all(&p)
                .map_err(|e| (map_io_error(&e), format!("remove_dir_all: {e}")))?;
        } else {
            std::fs::remove_file(&p)
                .map_err(|e| (map_io_error(&e), format!("remove_file: {e}")))?;
        }
    }
    Ok(parents)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "airhand-fm-{name}-{}-{}",
                std::process::id(),
                rand::random::<u32>()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn safepath_blocks_traversal_ads_and_reserved_names() {
        assert_eq!(validate_raw_path("").err().map(|e| e.0), Some(FsError::InvalidPath));
        assert_eq!(
            validate_raw_path("C:\\tmp\0file").err().map(|e| e.0),
            Some(FsError::InvalidPath)
        );
        assert_eq!(
            validate_raw_path("C:\\Users\\..\\Windows").err().map(|e| e.0),
            Some(FsError::InvalidPath)
        );
        assert_eq!(
            validate_raw_path("C:\\Users\\.\\Desktop").err().map(|e| e.0),
            Some(FsError::InvalidPath)
        );

        #[cfg(windows)]
        {
            assert_eq!(
                validate_raw_path("C:\\tmp\\a.txt:stream").err().map(|e| e.0),
                Some(FsError::InvalidPath)
            );
            assert_eq!(
                validate_raw_path("C:\\tmp\\::$DATA").err().map(|e| e.0),
                Some(FsError::InvalidPath)
            );
            assert_eq!(
                validate_raw_path("C:relative").err().map(|e| e.0),
                Some(FsError::InvalidPath)
            );
            assert_eq!(
                validate_raw_path(r"\\server\share\file").err().map(|e| e.0),
                Some(FsError::InvalidPath)
            );
            for bad in ["CON", "nul.txt", "COM1", "LPT9.log", "bad:name", "dot."] {
                assert_eq!(
                    validate_single_name(bad).err().map(|e| e.0),
                    Some(FsError::InvalidPath),
                    "{bad:?}"
                );
            }
            assert!(validate_single_name("COM0").is_ok());
            assert!(validate_single_name("normal_file.txt").is_ok());
        }
    }

    #[test]
    fn root_delete_and_rename_are_denied() {
        #[cfg(windows)]
        let root = "C:\\";
        #[cfg(not(windows))]
        let root = "/";

        assert_eq!(
            delete_blocking(&[root.to_string()]).err().map(|e| e.0),
            Some(FsError::Denied)
        );
        assert_eq!(
            rename_blocking(root, "renamed").err().map(|e| e.0),
            Some(FsError::Denied)
        );
    }

    #[test]
    fn mkdir_rename_and_delete_work_within_safe_dir() {
        let tmp = TempDir::new("ops");
        let parent = strip_verbatim_prefix(&tmp.0);
        mkdir_blocking(&parent, "sub").unwrap();
        let sub_path = tmp.0.join("sub");
        assert!(sub_path.is_dir());

        let sub_str = strip_verbatim_prefix(&sub_path);
        rename_blocking(&sub_str, "sub2").unwrap();
        let sub2_path = tmp.0.join("sub2");
        assert!(sub2_path.is_dir());
        assert!(!sub_path.exists());

        std::fs::write(sub2_path.join("hello.txt"), b"hi").unwrap();
        let sub2_str = strip_verbatim_prefix(&sub2_path);
        delete_blocking(&[sub2_str]).unwrap();
        assert!(!sub2_path.exists());
    }
}
