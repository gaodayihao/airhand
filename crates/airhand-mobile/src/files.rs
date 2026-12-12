//! 剪贴板里的文件（见 `airhand_link::files`），给 Kotlin 用（`core/ClipFiles.kt`）：
//!
//! * 对方复制的文件：被控端（手机在被控）收到公告时发事件 `{"type":"clipboardFiles","key","items"}`；控制端收到
//!   会话事件 `clipboardFiles` 之后用 `remoteFiles` 命令换一个 `key`。Kotlin 用 `key` 把它们放进手机的剪贴板
//!   （content URI，由 `ClipFilesProvider` 提供），别的应用读的时候才经这里向对方取（[`list`]、[`open`]、[`read`]）；
//! * 手机这边的文件（分享给 Airhand 的）：Kotlin 打开每个文件、把文件描述符交过来（[`FdFiles`]），公告给对方，
//!   对方粘贴时从这些文件描述符读。只有文件，没有文件夹（分享菜单给不了文件夹）。

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Read, Write};
#[cfg(not(unix))]
use std::io::{Seek, SeekFrom};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use airhand_link::files::{Provider, RemoteFile, RemoteOffer};
use airhand_proto::files::{FileEntry, FileError, FileKind, valid_name};
use airhand_proto::fs::FsTransferState;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::watch;

/// 最多记着这么多个对方的公告
const KEEP: usize = 16;
const DOWNLOAD_CHUNK: usize = airhand_proto::files::CHUNK;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(150);

/// 按需通过 Kotlin SAF (`SafBridge.openFd`) 打开只读文件句柄
pub type FdOpener = Arc<dyn Fn(&str) -> Result<File, FileError> + Send + Sync>;

static FD_OPENER: OnceLock<Mutex<Option<FdOpener>>> = OnceLock::new();

pub fn set_fd_opener(opener: FdOpener) {
    *FD_OPENER.get_or_init(Mutex::default).lock().unwrap() = Some(opener);
}

pub fn fd_opener() -> Option<FdOpener> {
    FD_OPENER.get_or_init(Mutex::default).lock().unwrap().clone()
}

#[derive(Default)]
struct Registry {
    offers: Vec<(i64, RemoteOffer)>,
    files: HashMap<i64, Arc<Mutex<RemoteFile>>>,
}

fn registry() -> &'static Mutex<Registry> {
    static R: OnceLock<Mutex<Registry>> = OnceLock::new();
    R.get_or_init(Mutex::default)
}

static NEXT_FILE: AtomicI64 = AtomicI64::new(1);

/// 记下对方的一个公告，返回给 Kotlin 的 `key`（Kotlin 的 long：公告编号的低 63 位）
pub fn register(offer: RemoteOffer) -> i64 {
    let key = (offer.key() & i64::MAX as u64) as i64;
    let mut r = registry().lock().unwrap();
    r.offers.retain(|(k, _)| *k != key);
    r.offers.push((key, offer));
    while r.offers.len() > KEEP {
        r.offers.remove(0);
    }
    key
}

fn offer(key: i64) -> Option<RemoteOffer> {
    registry()
        .lock()
        .unwrap()
        .offers
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, o)| o.clone())
}

/// 公告给 Kotlin 的样子：`{"type":"clipboardFiles","key","items"}`
pub fn event(key: i64, offer: &RemoteOffer) -> String {
    json!({ "type": "clipboardFiles", "key": key, "items": offer.items() }).to_string()
}

/// 放进剪贴板了（放不了也要说）
pub fn ready(key: i64) {
    if let Some(o) = offer(key) {
        o.ready();
    }
}

/// 列目录：`{"entries":[...]}` 或 `{"error":"notFound"}`（阻塞的）
pub fn list(key: i64, path: &str, recursive: bool) -> String {
    let r = (|| {
        let path: Vec<String> = serde_json::from_str(path).map_err(|_| FileError::Invalid)?;
        offer(key)
            .ok_or(FileError::Expired)?
            .list_blocking(&path, recursive)
    })();
    match r {
        Ok(entries) => json!({ "entries": entries }).to_string(),
        Err(e) => json!({ "error": e }).to_string(),
    }
}

/// 打开对方的一个文件（读的时候才取），返回文件的编号；公告不在了是 0
pub fn open(key: i64, path: &str, size: i64, mtime: i64) -> i64 {
    let Ok(path) = serde_json::from_str::<Vec<String>>(path) else {
        return 0;
    };
    let Some(o) = offer(key) else { return 0 };
    let mtime = (mtime >= 0).then_some(mtime as u64);
    let f = o.open(path, size.max(0) as u64, mtime);
    let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    registry()
        .lock()
        .unwrap()
        .files
        .insert(id, Arc::new(Mutex::new(f)));
    id
}

/// 从 `offset` 开始读满 `buf`（到末尾为止），返回读了多少；出错是负数（`-1 - FileError 的编号`）。阻塞的
pub fn read(file: i64, offset: u64, buf: &mut [u8]) -> i64 {
    let Some(f) = registry().lock().unwrap().files.get(&file).cloned() else {
        return -1 - FileError::Closed.code() as i64;
    };
    let mut f = f.lock().unwrap();
    f.seek(offset);
    let mut got = 0;
    while got < buf.len() {
        match f.read_blocking(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) => return -1 - e.code() as i64,
        }
    }
    got as i64
}

pub fn close(file: i64) {
    registry().lock().unwrap().files.remove(&file);
}

/// Kotlin 交过来的手机上的一个文件
#[derive(Debug, Deserialize)]
pub struct FdFile {
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub mtime: Option<u64>,
    /// 打开着的文件描述符（`ParcelFileDescriptor.detachFd()`）：交给这里之后由这里关
    pub fd: i32,
}

/// 手机上分享给 Airhand 的文件（见模块说明）
pub struct FdFiles {
    files: Vec<(FileEntry, Arc<File>)>,
}

impl FdFiles {
    /// 名字不合规矩的、重名的不要（它们的文件描述符随之关掉）
    pub fn new(list: Vec<FdFile>) -> Self {
        let mut files: Vec<(FileEntry, Arc<File>)> = Vec::new();
        for f in list {
            // SAFETY: Kotlin 把文件描述符的所有权交过来了（detachFd）
            let file = unsafe { from_fd(f.fd) };
            if !valid_name(&f.name) || files.iter().any(|(e, _)| e.name() == f.name) {
                continue;
            }
            let entry = FileEntry {
                path: vec![f.name],
                kind: FileKind::File,
                size: f.size,
                mtime: f.mtime,
                target: None,
            };
            files.push((entry, Arc::new(file)));
        }
        Self { files }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

/// 接管 Kotlin 传来的已打开文件描述符（`ParcelFileDescriptor.detachFd()`），由 Rust 负责关闭。
///
/// # Safety
/// `fd` 必须是当前进程拥有的有效且尚未被其他对象接管的原始文件描述符。
pub unsafe fn file_from_fd(fd: i32) -> File {
    unsafe { from_fd(fd) }
}

#[cfg(unix)]
unsafe fn from_fd(fd: i32) -> File {
    use std::os::fd::FromRawFd;
    unsafe { File::from_raw_fd(fd) }
}

#[cfg(not(unix))]
unsafe fn from_fd(_fd: i32) -> File {
    unreachable!("only on Android")
}

/// 手机端 SAF 上传的单个文件元数据（不携带已打开 FD，按需回调 `FdOpener` 打开）
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileUploadEntry {
    pub relative_path: Vec<String>,
    pub size: u64,
    #[serde(default)]
    pub mtime: Option<u64>,
    pub uri: String,
}

#[derive(Debug, Clone)]
enum SafNode {
    Dir(BTreeMap<String, SafNode>),
    File {
        size: u64,
        mtime: Option<u64>,
        uri: String,
    },
}

/// 基于 SAF 元数据树的多文件/文件夹上传 Provider：
/// 仅在 `open()` 实际传输某文件时通过 `FdOpener` 打开单个 FD，读完随 `Reader` drop 自动关闭，
/// 彻底避免选定大文件夹时耗尽进程文件描述符上限（`EMFILE`）。
pub struct SafProvider {
    root: BTreeMap<String, SafNode>,
    opener: FdOpener,
}

impl SafProvider {
    pub fn new(entries: Vec<MobileUploadEntry>, opener: FdOpener) -> Self {
        let mut root = BTreeMap::new();
        for entry in entries {
            insert_saf_entry(&mut root, entry);
        }
        Self { root, opener }
    }

    pub fn is_empty(&self) -> bool {
        self.root.is_empty()
    }

    fn lookup(&self, path: &[String]) -> Option<&SafNode> {
        let mut cur = &self.root;
        for (idx, seg) in path.iter().enumerate() {
            let node = cur.get(seg)?;
            if idx + 1 == path.len() {
                return Some(node);
            }
            match node {
                SafNode::Dir(children) => cur = children,
                SafNode::File { .. } => return None,
            }
        }
        None
    }
}

fn insert_saf_entry(root: &mut BTreeMap<String, SafNode>, entry: MobileUploadEntry) {
    if entry.relative_path.is_empty()
        || entry.relative_path.len() > airhand_proto::files::MAX_DEPTH
        || !entry.relative_path.iter().all(|seg| valid_name(seg))
        || entry.uri.is_empty()
    {
        return;
    }

    let mut cur = root;
    let last_idx = entry.relative_path.len() - 1;
    for (idx, seg) in entry.relative_path.iter().enumerate() {
        if idx == last_idx {
            if cur.contains_key(seg) {
                return;
            }
            cur.insert(
                seg.clone(),
                SafNode::File {
                    size: entry.size,
                    mtime: entry.mtime,
                    uri: entry.uri,
                },
            );
            return;
        }
        let next = cur
            .entry(seg.clone())
            .or_insert_with(|| SafNode::Dir(BTreeMap::new()));
        match next {
            SafNode::Dir(children) => cur = children,
            SafNode::File { .. } => return,
        }
    }
}

fn node_to_entry(name: &str, node: &SafNode) -> FileEntry {
    match node {
        SafNode::Dir(_) => FileEntry {
            path: vec![name.to_string()],
            kind: FileKind::Dir,
            size: 0,
            mtime: None,
            target: None,
        },
        SafNode::File { size, mtime, .. } => FileEntry {
            path: vec![name.to_string()],
            kind: FileKind::File,
            size: *size,
            mtime: *mtime,
            target: None,
        },
    }
}

impl Provider for SafProvider {
    fn items(&self) -> Vec<FileEntry> {
        self.root
            .iter()
            .map(|(name, node)| node_to_entry(name, node))
            .collect()
    }

    fn read_dir(&self, path: &[String]) -> Result<Vec<FileEntry>, FileError> {
        let map = if path.is_empty() {
            &self.root
        } else {
            match self.lookup(path) {
                Some(SafNode::Dir(children)) => children,
                Some(SafNode::File { .. }) => return Err(FileError::Invalid),
                None => return Err(FileError::NotFound),
            }
        };
        Ok(map
            .iter()
            .map(|(name, node)| node_to_entry(name, node))
            .collect())
    }

    fn open(
        &self,
        path: &[String],
        offset: u64,
    ) -> Result<(Box<dyn Read + Send>, FileEntry), FileError> {
        let Some(name) = path.last() else {
            return Err(FileError::NotFound);
        };
        let Some(SafNode::File { size, mtime, uri }) = self.lookup(path) else {
            return Err(FileError::NotFound);
        };
        let file = (self.opener)(uri)?;
        let entry = FileEntry {
            path: vec![name.clone()],
            kind: FileKind::File,
            size: *size,
            mtime: *mtime,
            target: None,
        };
        Ok((
            Box::new(Reader {
                file: Arc::new(file),
                pos: offset,
            }),
            entry,
        ))
    }
}

/// 手机端流式下载的单个目标文件（`dest_fd` 由 Kotlin 打开并 `detachFd` 交由 Rust 写入与关闭）
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileDownloadTarget {
    pub remote_path: Vec<String>,
    pub size: u64,
    #[serde(default)]
    pub mtime: Option<u64>,
    pub dest_fd: i32,
}

/// 将受管远端文件列表流式写入已打开的本地目标 `File` 列表中（零 JVM 堆中转）。
pub fn run_download_job(
    sid: u32,
    job_id: u64,
    offer: RemoteOffer,
    targets: Vec<(Vec<String>, u64, Option<u64>, File)>,
    cancel: watch::Receiver<bool>,
    emit: impl Fn(Value) + Send + Sync,
) {
    let total_files = targets.len() as u32;
    let total_bytes: u64 = targets.iter().map(|(_, size, _, _)| *size).sum();
    let started_at = Instant::now();
    let mut last_emit = Instant::now() - PROGRESS_INTERVAL;
    let mut last_bytes = 0u64;
    let mut speed_bps = 0u64;
    let mut done_files = 0u32;
    let mut done_bytes = 0u64;
    let mut buf = vec![0u8; DOWNLOAD_CHUNK];

    let make_event = |file_name: &str,
                      done_files: u32,
                      done_bytes: u64,
                      speed_bps: u64,
                      state: FsTransferState,
                      error: Option<FileError>| {
        json!({
            "type": "fsDownloadProgress",
            "sid": sid,
            "jobId": job_id,
            "fileName": file_name,
            "doneFiles": done_files,
            "totalFiles": total_files,
            "doneBytes": done_bytes,
            "totalBytes": total_bytes,
            "speedBps": speed_bps,
            "state": state,
            "error": error,
        })
    };

    for (remote_path, size, mtime, dest_file) in targets {
        let mut dest_file = std::io::BufWriter::with_capacity(512 * 1024, dest_file);
        let file_name = remote_path.last().cloned().unwrap_or_default();
        if *cancel.borrow() {
            emit(make_event(
                &file_name,
                done_files,
                done_bytes,
                speed_bps,
                FsTransferState::Cancelled,
                None,
            ));
            return;
        }

        let mut rf = offer.open(remote_path, size, mtime);
        let mut file_done = 0u64;
        loop {
            if *cancel.borrow() {
                drop(rf);
                emit(make_event(
                    &file_name,
                    done_files,
                    done_bytes,
                    speed_bps,
                    FsTransferState::Cancelled,
                    None,
                ));
                return;
            }
            match rf.read_blocking(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Err(_e) = dest_file.write_all(&buf[..n]) {
                        drop(rf);
                        emit(make_event(
                            &file_name,
                            done_files,
                            done_bytes,
                            speed_bps,
                            FsTransferState::Failed,
                            Some(FileError::Io),
                        ));
                        return;
                    }
                    file_done += n as u64;
                    done_bytes += n as u64;
                    let now = Instant::now();
                    let dt = now.saturating_duration_since(last_emit);
                    if dt >= PROGRESS_INTERVAL {
                        let secs = dt.as_secs_f64();
                        if secs > 0.0 {
                            let inst = (done_bytes.saturating_sub(last_bytes)) as f64 / secs;
                            speed_bps = if speed_bps == 0 {
                                inst.round() as u64
                            } else {
                                (speed_bps as f64 * 0.5 + inst * 0.5).round() as u64
                            };
                        }
                        last_emit = now;
                        last_bytes = done_bytes;
                        emit(make_event(
                            &file_name,
                            done_files,
                            done_bytes,
                            speed_bps,
                            FsTransferState::Active,
                            None,
                        ));
                    }
                }
                Err(e) => {
                    if *cancel.borrow() {
                        emit(make_event(
                            &file_name,
                            done_files,
                            done_bytes,
                            speed_bps,
                            FsTransferState::Cancelled,
                            None,
                        ));
                    } else {
                        emit(make_event(
                            &file_name,
                            done_files,
                            done_bytes,
                            speed_bps,
                            FsTransferState::Failed,
                            Some(e),
                        ));
                    }
                    return;
                }
            }
        }
        if file_done < size {
            emit(make_event(
                &file_name,
                done_files,
                done_bytes,
                speed_bps,
                FsTransferState::Failed,
                Some(FileError::Io),
            ));
            return;
        }
        if let Err(_e) = dest_file.flush() {
            emit(make_event(
                &file_name,
                done_files,
                done_bytes,
                speed_bps,
                FsTransferState::Failed,
                Some(FileError::Io),
            ));
            return;
        }
        done_files += 1;
        last_emit = Instant::now();
        last_bytes = done_bytes;
        emit(make_event(
            &file_name,
            done_files,
            done_bytes,
            speed_bps,
            if done_files == total_files {
                FsTransferState::Completed
            } else {
                FsTransferState::Active
            },
            None,
        ));
    }

    if total_files == 0 {
        let elapsed = started_at.elapsed().as_secs_f64();
        let avg = if elapsed > 0.0 && done_bytes > 0 {
            (done_bytes as f64 / elapsed).round() as u64
        } else {
            0
        };
        emit(make_event(
            "",
            0,
            0,
            avg,
            FsTransferState::Completed,
            None,
        ));
    }
}

impl Provider for FdFiles {
    fn items(&self) -> Vec<FileEntry> {
        self.files.iter().map(|(e, _)| e.clone()).collect()
    }

    fn read_dir(&self, _path: &[String]) -> Result<Vec<FileEntry>, FileError> {
        Err(FileError::NotFound)
    }

    fn open(
        &self,
        path: &[String],
        offset: u64,
    ) -> Result<(Box<dyn Read + Send>, FileEntry), FileError> {
        let [name] = path else {
            return Err(FileError::NotFound);
        };
        let (entry, file) = self
            .files
            .iter()
            .find(|(e, _)| e.name() == name)
            .ok_or(FileError::NotFound)?;
        Ok((
            Box::new(Reader {
                file: file.clone(),
                pos: offset,
            }),
            entry.clone(),
        ))
    }
}

/// 同一个文件可能同时被取几次：各读各的位置（pread），不共用文件描述符的读写位置
struct Reader {
    file: Arc<File>,
    pos: u64,
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(&*self.file, buf, self.pos)?;
        #[cfg(not(unix))]
        let n = {
            let mut f = &*self.file;
            f.seek(SeekFrom::Start(self.pos))?;
            f.read(buf)?
        };
        self.pos += n as u64;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn list_answers_errors_as_json() {
        assert_eq!(list(12345, "[\"x\"]", false), r#"{"error":"expired"}"#);
        assert_eq!(list(12345, "not json", false), r#"{"error":"invalid"}"#);
        assert_eq!(open(12345, "[\"x\"]", 1, -1), 0);
        assert_eq!(
            read(999, 0, &mut [0u8; 4]),
            -1 - FileError::Closed.code() as i64
        );
    }

    #[test]
    fn saf_provider_tree_and_lazy_open() {
        let dir = std::env::temp_dir().join(format!("airhand_saf_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("hello.txt");
        std::fs::write(&file_path, b"abcdef012345").unwrap();

        let opened = Arc::new(AtomicUsize::new(0));
        let opened_clone = opened.clone();
        let file_path_clone = file_path.clone();
        let opener: FdOpener = Arc::new(move |uri| {
            opened_clone.fetch_add(1, Ordering::SeqCst);
            if uri == "content://test/hello" {
                File::open(&file_path_clone).map_err(|_| FileError::Io)
            } else {
                Err(FileError::NotFound)
            }
        });

        let entries = vec![
            MobileUploadEntry {
                relative_path: vec!["photos".into(), "2026".into(), "hello.txt".into()],
                size: 12,
                mtime: Some(1234),
                uri: "content://test/hello".into(),
            },
            MobileUploadEntry {
                relative_path: vec!["root.bin".into()],
                size: 4,
                mtime: None,
                uri: "content://test/root".into(),
            },
            // 非法路径必须被过滤
            MobileUploadEntry {
                relative_path: vec!["..".into(), "evil.txt".into()],
                size: 1,
                mtime: None,
                uri: "content://test/evil".into(),
            },
            MobileUploadEntry {
                relative_path: vec!["bad/name".into()],
                size: 1,
                mtime: None,
                uri: "content://test/bad".into(),
            },
            MobileUploadEntry {
                relative_path: vec![],
                size: 1,
                mtime: None,
                uri: "content://test/empty".into(),
            },
        ];

        let provider = SafProvider::new(entries, opener);
        assert!(!provider.is_empty());
        // 构造与列目录期间绝不提前打开任何 FD
        assert_eq!(opened.load(Ordering::SeqCst), 0);

        let top = provider.items();
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].name(), "photos");
        assert_eq!(top[0].kind, FileKind::Dir);
        assert_eq!(top[1].name(), "root.bin");
        assert_eq!(top[1].kind, FileKind::File);

        let sub = provider.read_dir(&["photos".into()]).unwrap();
        assert_eq!(sub.len(), 1);
        assert_eq!(sub[0].name(), "2026");
        assert_eq!(sub[0].kind, FileKind::Dir);

        let leaf_dir = provider
            .read_dir(&["photos".into(), "2026".into()])
            .unwrap();
        assert_eq!(leaf_dir.len(), 1);
        assert_eq!(leaf_dir[0].name(), "hello.txt");
        assert_eq!(leaf_dir[0].size, 12);
        assert_eq!(opened.load(Ordering::SeqCst), 0);

        // 只有 open() 时才回调打开一次，且支持 offset
        let (mut reader, entry) = provider
            .open(&["photos".into(), "2026".into(), "hello.txt".into()], 6)
            .unwrap();
        assert_eq!(opened.load(Ordering::SeqCst), 1);
        assert_eq!(entry.size, 12);
        let mut out = String::new();
        reader.read_to_string(&mut out).unwrap();
        assert_eq!(out, "012345");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
