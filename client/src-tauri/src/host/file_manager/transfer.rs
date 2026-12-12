//! 独立文件管理器下载准备与原子上传落盘引擎（见三期实施计划 Task 3）。
//!
//! 所有非剪贴板文件接收均先写入同目录临时文件 `.<file>.<job_id>.airhand.part`，
//! 收齐全部字节并校验长度一致后原子 `rename` 至目标路径；取消、失败或断连时立即清理 `.part`。

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use airhand_link::files::{Files, LocalFs, Provider, RemoteOffer};
use airhand_link::host::Outbox;
use airhand_proto::files::{FileError, FileKind};
use airhand_proto::fs::{FsConflict, FsError, FsEvent, FsTransferState};
use airhand_proto::session::HostMsg;
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tracing::warn;

use super::{
    map_io_error, resolve_existing_any, resolve_existing_dir, validate_single_name,
};

const PENDING_UPLOAD_TTL: Duration = Duration::from_secs(60);
const UPLOAD_CHUNK_BYTES: usize = 64 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// 冲突策略为 `Rename` 时生成不冲突的目标路径：`name (1).ext`、`name (2).ext`……
pub(crate) fn resolve_conflict_rename(target: &Path) -> PathBuf {
    if std::fs::symlink_metadata(target).is_err() {
        return target.to_path_buf();
    }
    let parent = target.parent().unwrap_or_else(|| Path::new(""));
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for n in 1u32.. {
        let candidate = parent.join(format!("{stem} ({n}){ext}"));
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
    unreachable!()
}

/// 生成同目录原子写入临时路径：`.<file>.<job_id>.airhand.part`
pub(crate) fn part_path_for(target: &Path, job_id: u64) -> PathBuf {
    let parent = target.parent().unwrap_or_else(|| Path::new(""));
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    parent.join(format!(".{file_name}.{job_id}.airhand.part"))
}

struct PendingUpload {
    dest_dir: PathBuf,
    conflict: FsConflict,
    created_at: Instant,
}

struct ActiveUpload {
    cancel: watch::Sender<bool>,
    parts: Arc<Mutex<Vec<PathBuf>>>,
    task: JoinHandle<()>,
}

pub(crate) struct TransferManager {
    out: Outbox,
    files: Option<Files>,
    next_job_id: u64,
    pending_uploads: VecDeque<PendingUpload>,
    active_uploads: HashMap<u64, ActiveUpload>,
}

impl TransferManager {
    pub(crate) fn new(out: Outbox, files: Option<Files>) -> Self {
        Self {
            out,
            files,
            next_job_id: 1,
            pending_uploads: VecDeque::new(),
            active_uploads: HashMap::new(),
        }
    }

    /// 校验控制端选中下载的远端路径，生成独立的受管 `Offer` 并回传 `DownloadPrepared`。
    pub(crate) async fn prepare_download(&mut self, req: u32, paths: Vec<String>) -> FsEvent {
        if paths.is_empty() {
            return FsEvent::DownloadPrepared {
                req,
                clip: 0,
                total_files: 0,
                total_bytes: 0,
                error: Some(FsError::InvalidPath),
                detail: Some("download path list cannot be empty".into()),
            };
        }
        let Some(files) = self.files.clone() else {
            return FsEvent::DownloadPrepared {
                req,
                clip: 0,
                total_files: 0,
                total_bytes: 0,
                error: Some(FsError::Unsupported),
                detail: Some("file channel is unavailable".into()),
            };
        };

        let job_id = self.alloc_job_id();
        let prep = tokio::task::spawn_blocking(move || {
            let mut resolved = Vec::with_capacity(paths.len());
            for raw in &paths {
                resolved.push(resolve_existing_any(raw)?);
            }
            let local = LocalFs::new(&resolved);
            if local.is_empty() {
                return Err((
                    FsError::NotFound,
                    "no readable files or directories found".to_string(),
                ));
            }
            let (total_files, total_bytes) = count_local_fs(&local);
            Ok((local, total_files, total_bytes))
        })
        .await;

        match prep {
            Ok(Ok((local, total_files, total_bytes))) => {
                let Some(clip) = files.offer_managed(Arc::new(local), job_id) else {
                    return FsEvent::DownloadPrepared {
                        req,
                        clip: 0,
                        total_files: 0,
                        total_bytes: 0,
                        error: Some(FsError::NotFound),
                        detail: Some("empty file offer".into()),
                    };
                };
                FsEvent::DownloadPrepared {
                    req,
                    clip,
                    total_files,
                    total_bytes,
                    error: None,
                    detail: None,
                }
            }
            Ok(Err((error, detail))) => FsEvent::DownloadPrepared {
                req,
                clip: 0,
                total_files: 0,
                total_bytes: 0,
                error: Some(error),
                detail: Some(detail),
            },
            Err(e) => FsEvent::DownloadPrepared {
                req,
                clip: 0,
                total_files: 0,
                total_bytes: 0,
                error: Some(FsError::Io),
                detail: Some(format!("prepare_download task panicked: {e}")),
            },
        }
    }

    /// 校验上传目标目录并登记冲突策略，等待控制端随后发来受管 `RemoteOffer`。
    pub(crate) async fn prepare_upload(
        &mut self,
        req: u32,
        dest_dir: String,
        conflict: FsConflict,
    ) -> FsEvent {
        self.gc();
        let resolved = tokio::task::spawn_blocking(move || resolve_existing_dir(&dest_dir)).await;
        match resolved {
            Ok(Ok(dir)) => {
                self.pending_uploads.push_back(PendingUpload {
                    dest_dir: dir,
                    conflict,
                    created_at: Instant::now(),
                });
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
                detail: Some(format!("prepare_upload task panicked: {e}")),
            },
        }
    }

    /// 收到控制端上传的受管 `RemoteOffer` 后，匹配最近登记的目标目录并启动后台原子写入任务。
    pub(crate) fn start_upload(&mut self, offer: RemoteOffer) {
        self.gc();
        let Some(job_id) = offer.job_id() else {
            return;
        };
        let Some(pending) = self.pending_uploads.pop_front() else {
            warn!(job_id, "received managed upload offer without PrepareUpload");
            let _ = self.out.send(&HostMsg::FileManager(Some(FsEvent::UploadProgress {
                job_id,
                file_name: String::new(),
                done_files: 0,
                total_files: 0,
                done_bytes: 0,
                total_bytes: 0,
                speed_bps: 0,
                state: FsTransferState::Failed,
                error: Some(FsError::InvalidPath),
            })));
            return;
        };

        let (cancel_tx, cancel_rx) = watch::channel(false);
        let parts = Arc::new(Mutex::new(Vec::new()));
        let task = tokio::spawn(run_upload_job(
            job_id,
            offer,
            pending.dest_dir,
            pending.conflict,
            self.out.clone(),
            cancel_rx,
            parts.clone(),
        ));
        self.active_uploads.insert(
            job_id,
            ActiveUpload {
                cancel: cancel_tx,
                parts,
                task,
            },
        );
    }

    pub(crate) fn cancel_job(&mut self, job_id: u64) {
        if let Some(files) = &self.files {
            files.cancel_job(job_id);
        }
        if let Some(job) = self.active_uploads.get(&job_id) {
            job.cancel.send_replace(true);
        }
        self.gc();
    }

    pub(crate) async fn stop(&mut self) {
        let jobs: Vec<(u64, ActiveUpload)> = self.active_uploads.drain().collect();
        for (job_id, job) in jobs {
            if let Some(files) = &self.files {
                files.cancel_job(job_id);
            }
            job.cancel.send_replace(true);
            let _ = job.task.await;
            cleanup_parts(&job.parts);
        }
        self.pending_uploads.clear();
    }

    /// `Drop` 路径下的同步兜底清理：中止未结束的上传任务并立即删掉所有 `.airhand.part`。
    pub(crate) fn cleanup_sync(&mut self) {
        let jobs: Vec<(u64, ActiveUpload)> = self.active_uploads.drain().collect();
        for (job_id, job) in jobs {
            if let Some(files) = &self.files {
                files.cancel_job(job_id);
            }
            job.cancel.send_replace(true);
            job.task.abort();
            cleanup_parts(&job.parts);
        }
        self.pending_uploads.clear();
    }

    fn alloc_job_id(&mut self) -> u64 {
        let id = self.next_job_id;
        self.next_job_id = self.next_job_id.wrapping_add(1).max(1);
        id
    }

    fn gc(&mut self) {
        let now = Instant::now();
        while self
            .pending_uploads
            .front()
            .is_some_and(|p| now.saturating_duration_since(p.created_at) > PENDING_UPLOAD_TTL)
        {
            self.pending_uploads.pop_front();
        }
        self.active_uploads.retain(|_, job| !job.task.is_finished());
    }
}

impl Drop for TransferManager {
    fn drop(&mut self) {
        self.cleanup_sync();
    }
}

fn cleanup_parts(parts: &Arc<Mutex<Vec<PathBuf>>>) {
    let paths: Vec<PathBuf> = std::mem::take(&mut *parts.lock().unwrap_or_else(|e| e.into_inner()));
    for p in paths {
        let _ = std::fs::remove_file(p);
    }
}

fn register_part(parts: &Arc<Mutex<Vec<PathBuf>>>, path: &Path) {
    parts
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(path.to_path_buf());
}

fn unregister_part(parts: &Arc<Mutex<Vec<PathBuf>>>, path: &Path) {
    parts
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|p| p != path);
}

fn count_local_fs(local: &LocalFs) -> (u32, u64) {
    let mut total_files = 0u32;
    let mut total_bytes = 0u64;
    let mut queue = VecDeque::new();

    for item in local.items() {
        match item.kind {
            FileKind::File => {
                total_files = total_files.saturating_add(1);
                total_bytes = total_bytes.saturating_add(item.size);
            }
            FileKind::Dir => queue.push_back(item.path),
            _ => {}
        }
    }

    while let Some(dir_path) = queue.pop_front() {
        let Ok(children) = local.read_dir(&dir_path) else {
            continue;
        };
        for child in children {
            let mut full = dir_path.clone();
            full.push(child.name().to_string());
            match child.kind {
                FileKind::File => {
                    total_files = total_files.saturating_add(1);
                    total_bytes = total_bytes.saturating_add(child.size);
                }
                FileKind::Dir => queue.push_back(full),
                _ => {}
            }
        }
    }

    (total_files, total_bytes)
}

#[derive(Clone)]
struct UploadItem {
    remote_path: Vec<String>,
    dest_path: PathBuf,
    size: u64,
    mtime: Option<u64>,
}

async fn run_upload_job(
    job_id: u64,
    offer: RemoteOffer,
    dest_dir: PathBuf,
    conflict: FsConflict,
    out: Outbox,
    mut cancel: watch::Receiver<bool>,
    parts: Arc<Mutex<Vec<PathBuf>>>,
) {
    let mut dirs_to_create: Vec<PathBuf> = Vec::new();
    let mut files_to_pull: Vec<UploadItem> = Vec::new();
    let mut total_bytes = 0u64;

    // 1. 展开受管 Offer 清单（文件夹递归列举），校验每一段文件名安全性
    for item in offer.items() {
        if *cancel.borrow() {
            cleanup_parts(&parts);
            emit_upload_progress(
                &out,
                job_id,
                String::new(),
                0,
                0,
                0,
                0,
                0,
                FsTransferState::Cancelled,
                Some(FsError::Cancelled),
            );
            return;
        }
        let Some(root_name) = item.path.first() else {
            continue;
        };
        if validate_single_name(root_name).is_err() {
            emit_upload_progress(
                &out,
                job_id,
                root_name.clone(),
                0,
                0,
                0,
                0,
                0,
                FsTransferState::Failed,
                Some(FsError::InvalidPath),
            );
            return;
        }
        match item.kind {
            FileKind::File => {
                total_bytes = total_bytes.saturating_add(item.size);
                files_to_pull.push(UploadItem {
                    remote_path: item.path.clone(),
                    dest_path: dest_dir.join(root_name),
                    size: item.size,
                    mtime: item.mtime,
                });
            }
            FileKind::Dir => {
                let root_dest = dest_dir.join(root_name);
                dirs_to_create.push(root_dest.clone());
                let listed = tokio::select! {
                    res = offer.list(&item.path, true) => res,
                    _ = wait_cancelled(&mut cancel) => {
                        cleanup_parts(&parts);
                        emit_upload_progress(
                            &out,
                            job_id,
                            root_name.clone(),
                            0,
                            0,
                            0,
                            0,
                            0,
                            FsTransferState::Cancelled,
                            Some(FsError::Cancelled),
                        );
                        return;
                    }
                };
                let tree = match listed {
                    Ok(t) => t,
                    Err(e) => {
                        emit_upload_progress(
                            &out,
                            job_id,
                            root_name.clone(),
                            0,
                            0,
                            0,
                            0,
                            0,
                            FsTransferState::Failed,
                            Some(map_file_error(e)),
                        );
                        return;
                    }
                };
                for entry in tree {
                    if entry.path.iter().any(|s| validate_single_name(s).is_err()) {
                        emit_upload_progress(
                            &out,
                            job_id,
                            entry.name().to_string(),
                            0,
                            0,
                            0,
                            0,
                            0,
                            FsTransferState::Failed,
                            Some(FsError::InvalidPath),
                        );
                        return;
                    }
                    let mut target = root_dest.clone();
                    for seg in &entry.path {
                        target.push(seg);
                    }
                    match entry.kind {
                        FileKind::Dir => dirs_to_create.push(target),
                        FileKind::File => {
                            let mut remote_path = item.path.clone();
                            remote_path.extend(entry.path.iter().cloned());
                            total_bytes = total_bytes.saturating_add(entry.size);
                            files_to_pull.push(UploadItem {
                                remote_path,
                                dest_path: target,
                                size: entry.size,
                                mtime: entry.mtime,
                            });
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    // 2. 创建目标目录树
    for dir in dirs_to_create {
        if let Err(e) = tokio::fs::create_dir_all(&dir).await {
            emit_upload_progress(
                &out,
                job_id,
                dir.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string(),
                0,
                files_to_pull.len() as u32,
                0,
                total_bytes,
                0,
                FsTransferState::Failed,
                Some(map_io_error(&e)),
            );
            return;
        }
    }

    let total_files = u32::try_from(files_to_pull.len()).unwrap_or(u32::MAX);
    let mut done_files = 0u32;
    let mut done_bytes = 0u64;
    let started_at = Instant::now();
    let mut last_emit = Instant::now() - PROGRESS_INTERVAL;
    let mut buf = vec![0u8; UPLOAD_CHUNK_BYTES];

    // 3. 逐个拉取文件并原子落盘（先写 .airhand.part 再 rename）
    for item in files_to_pull {
        let file_name = item
            .dest_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();

        if *cancel.borrow() {
            cleanup_parts(&parts);
            emit_upload_progress(
                &out,
                job_id,
                file_name,
                done_files,
                total_files,
                done_bytes,
                total_bytes,
                0,
                FsTransferState::Cancelled,
                Some(FsError::Cancelled),
            );
            return;
        }

        let target_check = item.dest_path.clone();
        let final_path = match tokio::task::spawn_blocking(move || {
            let exists = std::fs::symlink_metadata(&target_check).is_ok();
            match conflict {
                FsConflict::Skip if exists => Ok(None),
                FsConflict::Rename if exists => Ok(Some(resolve_conflict_rename(&target_check))),
                _ => Ok(Some(target_check)),
            }
        })
        .await
        {
            Ok(Ok(Some(p))) => p,
            Ok(Ok(None)) => {
                done_files = done_files.saturating_add(1);
                done_bytes = done_bytes.saturating_add(item.size);
                continue;
            }
            Ok(Err(e)) => {
                cleanup_parts(&parts);
                emit_upload_progress(
                    &out,
                    job_id,
                    file_name,
                    done_files,
                    total_files,
                    done_bytes,
                    total_bytes,
                    0,
                    FsTransferState::Failed,
                    Some(e),
                );
                return;
            }
            Err(_) => {
                cleanup_parts(&parts);
                emit_upload_progress(
                    &out,
                    job_id,
                    file_name,
                    done_files,
                    total_files,
                    done_bytes,
                    total_bytes,
                    0,
                    FsTransferState::Failed,
                    Some(FsError::Io),
                );
                return;
            }
        };

        if let Some(parent) = final_path.parent()
            && let Err(e) = tokio::fs::create_dir_all(parent).await
        {
            cleanup_parts(&parts);
            emit_upload_progress(
                &out,
                job_id,
                file_name,
                done_files,
                total_files,
                done_bytes,
                total_bytes,
                0,
                FsTransferState::Failed,
                Some(map_io_error(&e)),
            );
            return;
        }

        let part_path = part_path_for(&final_path, job_id);
        register_part(&parts, &part_path);

        let mut file_handle = match tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&part_path)
            .await
        {
            Ok(f) => tokio::io::BufWriter::with_capacity(512 * 1024, f),
            Err(e) => {
                cleanup_parts(&parts);
                emit_upload_progress(
                    &out,
                    job_id,
                    file_name,
                    done_files,
                    total_files,
                    done_bytes,
                    total_bytes,
                    0,
                    FsTransferState::Failed,
                    Some(map_io_error(&e)),
                );
                return;
            }
        };

        let mut remote = offer.open(item.remote_path, item.size, item.mtime);
        let mut written = 0u64;

        loop {
            let read_res = tokio::select! {
                res = remote.read(&mut buf) => res,
                _ = wait_cancelled(&mut cancel) => {
                    drop(file_handle);
                    drop(remote);
                    cleanup_parts(&parts);
                    emit_upload_progress(
                        &out,
                        job_id,
                        file_name,
                        done_files,
                        total_files,
                        done_bytes,
                        total_bytes,
                        0,
                        FsTransferState::Cancelled,
                        Some(FsError::Cancelled),
                    );
                    return;
                }
            };

            match read_res {
                Ok(0) => break,
                Ok(n) => {
                    if let Err(e) = file_handle.write_all(&buf[..n]).await {
                        drop(file_handle);
                        drop(remote);
                        cleanup_parts(&parts);
                        emit_upload_progress(
                            &out,
                            job_id,
                            file_name,
                            done_files,
                            total_files,
                            done_bytes,
                            total_bytes,
                            0,
                            FsTransferState::Failed,
                            Some(map_io_error(&e)),
                        );
                        return;
                    }
                    written = written.saturating_add(n as u64);
                    done_bytes = done_bytes.saturating_add(n as u64);

                    let now = Instant::now();
                    if now.saturating_duration_since(last_emit) >= PROGRESS_INTERVAL {
                        last_emit = now;
                        let elapsed = started_at.elapsed().as_secs_f64();
                        let speed_bps = if elapsed > 0.0 {
                            (done_bytes as f64 / elapsed).round() as u64
                        } else {
                            0
                        };
                        emit_upload_progress(
                            &out,
                            job_id,
                            file_name.clone(),
                            done_files,
                            total_files,
                            done_bytes,
                            total_bytes,
                            speed_bps,
                            FsTransferState::Active,
                            None,
                        );
                    }
                }
                Err(e) => {
                    drop(file_handle);
                    drop(remote);
                    cleanup_parts(&parts);
                    let (state, err) = if *cancel.borrow() {
                        (FsTransferState::Cancelled, FsError::Cancelled)
                    } else {
                        (FsTransferState::Failed, map_file_error(e))
                    };
                    emit_upload_progress(
                        &out,
                        job_id,
                        file_name,
                        done_files,
                        total_files,
                        done_bytes,
                        total_bytes,
                        0,
                        state,
                        Some(err),
                    );
                    return;
                }
            }
        }

        if let Err(e) = file_handle.flush().await {
            drop(file_handle);
            cleanup_parts(&parts);
            emit_upload_progress(
                &out,
                job_id,
                file_name,
                done_files,
                total_files,
                done_bytes,
                total_bytes,
                0,
                FsTransferState::Failed,
                Some(map_io_error(&e)),
            );
            return;
        }
        drop(file_handle);

        if written != item.size {
            cleanup_parts(&parts);
            emit_upload_progress(
                &out,
                job_id,
                file_name,
                done_files,
                total_files,
                done_bytes,
                total_bytes,
                0,
                FsTransferState::Failed,
                Some(FsError::Io),
            );
            return;
        }

        let part_clone = part_path.clone();
        let final_clone = final_path.clone();
        match tokio::task::spawn_blocking(move || std::fs::rename(&part_clone, &final_clone)).await
        {
            Ok(Ok(())) => {
                unregister_part(&parts, &part_path);
            }
            Ok(Err(e)) => {
                cleanup_parts(&parts);
                emit_upload_progress(
                    &out,
                    job_id,
                    file_name,
                    done_files,
                    total_files,
                    done_bytes,
                    total_bytes,
                    0,
                    FsTransferState::Failed,
                    Some(map_io_error(&e)),
                );
                return;
            }
            Err(_) => {
                cleanup_parts(&parts);
                emit_upload_progress(
                    &out,
                    job_id,
                    file_name,
                    done_files,
                    total_files,
                    done_bytes,
                    total_bytes,
                    0,
                    FsTransferState::Failed,
                    Some(FsError::Io),
                );
                return;
            }
        }

        done_files = done_files.saturating_add(1);
    }

    let elapsed = started_at.elapsed().as_secs_f64();
    let avg_bps = if elapsed > 0.0 && done_bytes > 0 {
        (done_bytes as f64 / elapsed).round() as u64
    } else {
        0
    };
    emit_upload_progress(
        &out,
        job_id,
        String::new(),
        done_files,
        total_files,
        done_bytes,
        total_bytes,
        avg_bps,
        FsTransferState::Completed,
        None,
    );
}

async fn wait_cancelled(cancel: &mut watch::Receiver<bool>) {
    loop {
        if *cancel.borrow() {
            return;
        }
        if cancel.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_upload_progress(
    out: &Outbox,
    job_id: u64,
    file_name: String,
    done_files: u32,
    total_files: u32,
    done_bytes: u64,
    total_bytes: u64,
    speed_bps: u64,
    state: FsTransferState,
    error: Option<FsError>,
) {
    let _ = out.send(&HostMsg::FileManager(Some(FsEvent::UploadProgress {
        job_id,
        file_name,
        done_files,
        total_files,
        done_bytes,
        total_bytes,
        speed_bps,
        state,
        error,
    })));
}

fn map_file_error(e: FileError) -> FsError {
    match e {
        FileError::NotFound => FsError::NotFound,
        FileError::Denied => FsError::Denied,
        FileError::TooLarge => FsError::TooLarge,
        FileError::TooMany | FileError::Busy => FsError::Busy,
        FileError::Invalid | FileError::Changed => FsError::InvalidPath,
        FileError::Expired | FileError::Closed | FileError::Io => FsError::Io,
        FileError::Unknown(_) => FsError::Unsupported,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "airhand-fm-xfer-{name}-{}-{}",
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
    fn conflict_rename_generates_numbered_variants() {
        let tmp = TempDir::new("rename");
        let base = tmp.0.join("report.txt");
        std::fs::write(&base, b"1").unwrap();
        let r1 = resolve_conflict_rename(&base);
        assert_eq!(r1, tmp.0.join("report (1).txt"));
        std::fs::write(&r1, b"2").unwrap();
        let r2 = resolve_conflict_rename(&base);
        assert_eq!(r2, tmp.0.join("report (2).txt"));

        let no_ext = tmp.0.join("README");
        std::fs::write(&no_ext, b"1").unwrap();
        assert_eq!(resolve_conflict_rename(&no_ext), tmp.0.join("README (1)"));

        let dotfile = tmp.0.join(".env");
        std::fs::write(&dotfile, b"1").unwrap();
        assert_eq!(resolve_conflict_rename(&dotfile), tmp.0.join(".env (1)"));
    }

    #[tokio::test]
    async fn part_files_are_cleaned_up_on_cancel_and_drop() {
        let tmp = TempDir::new("part");
        let target = tmp.0.join("archive.zip");
        let part = part_path_for(&target, 77);
        assert_eq!(part, tmp.0.join(".archive.zip.77.airhand.part"));
        std::fs::write(&part, b"partial").unwrap();
        assert!(part.exists());

        let (out, _ctl, _bulk) = airhand_link::host::queue::channel();
        let mut mgr = TransferManager::new(out, None);
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let parts = Arc::new(Mutex::new(vec![part.clone()]));
        let parts_task = parts.clone();
        let task = tokio::spawn(async move {
            wait_cancelled(&mut cancel_rx).await;
            cleanup_parts(&parts_task);
        });
        mgr.active_uploads.insert(
            77,
            ActiveUpload {
                cancel: cancel_tx,
                parts,
                task,
            },
        );

        mgr.stop().await;
        assert!(!part.exists());

        // 同样验证 Drop 同步兜底清理
        let part2 = part_path_for(&target, 88);
        std::fs::write(&part2, b"partial2").unwrap();
        let (out2, _ctl2, _bulk2) = airhand_link::host::queue::channel();
        let mut mgr2 = TransferManager::new(out2, None);
        let (cancel_tx2, _cancel_rx2) = watch::channel(false);
        let parts2 = Arc::new(Mutex::new(vec![part2.clone()]));
        let task2 = tokio::spawn(std::future::pending::<()>());
        mgr2.active_uploads.insert(
            88,
            ActiveUpload {
                cancel: cancel_tx2,
                parts: parts2,
                task: task2,
            },
        );
        drop(mgr2);
        assert!(!part2.exists());
    }
}
