//! 控制台（界面）和控制端服务之间的 WebSocket，桌面版和网页版共用：
//!
//! * 桌面版：控制台窗口（WebView）连本程序里只监听 127.0.0.1 的服务（客户端的 `console.rs`）；
//! * 网页版：浏览器连 airhand-web（`web/src/console.rs`）。
//!
//! 两边只是接受连接的方式不同（检查 Origin、令牌……），连上之后都交给 [`serve`]。每条连接就是一个控制台，
//! 有自己的控制端服务（[`ControllerService`]）和到中转服务器的连接，连接断了它的会话全部断开。
//!
//! 默认由 Worker（`client/src/lib/console-worker.ts`）接收和解码。启用本机 [`NativeVideo`] 后，
//! 第 0 路视频不经过 WebSocket，控制台只发送 `videoLayout`，接收 `nativeVideo` 状态。
//!
//! # 协议
//!
//! 控制台 → 服务：
//! * 文本（JSON，camelCase）：`{"id": 1, "cmd": "connect", ...参数}`，命令见 [`Call`]：`appInfo`、`connect`、`ping`，
//!   加上对会话的操作 [`Command`]（和 Android 一样）。带 `id` 的会收到回复；不带的（输入事件这类高频消息）不回复。
//!   一条连接上的命令按收到的先后执行（例如按下和松开）；
//! * 二进制，不走 JSON、不回复：
//!   * 画面确认（每帧都有）：`1u8 | sid u32 LE | seq u32 LE | 第几路 u8`（[`parse_ack`]；第 0 路可以不写最后一个字节）；
//!   * 麦克风的声音包（每 20 ms 一个，见 [`crate::controller`] 的"麦克风"）：`2u8 | sid u32 LE | 声音包`（[`parse_mic`]，
//!     声音包是 `airhand_proto::media` 的格式：头 + Opus 包）；
//!   * 剪贴板里的文件的内容（控制台这边复制的、被控端来取，见下面的"剪贴板里的文件"）：
//!     `3u8 | req u32 LE | 错误 u32 LE | 数据`（[`parse_file`]）。
//!
//! 服务 → 控制台：
//! * 文本（JSON），见 [`Out`]：
//!   * `{"type": "reply", "id": 1, "ok": 结果}` 或 `{"type": "reply", "id": 1, "err": Problem}`
//!   * `{"type": "server", "state": ServerState}`：与中转服务器的连接状态，连上时和有变化时发
//!   * `{"type": "event", "ch": 3, "event": SessionEvent}`：会话事件
//!   * `{"type": "hostOnline", "code": 123456}`：在等的被控端上线了（见 [`HostOnline`]）
//! * 二进制：`ch u32 LE | 媒体包`（`airhand_proto::media`）。`ch` 是 [`FILE_CHANNEL`] 的是剪贴板里的文件的内容：
//!   `FILE_CHANNEL | req u32 LE | 错误 u32 LE | 数据`（见下面的"剪贴板里的文件"）
//!
//! `ch` 是控制台在 `connect` 时自己选的编号：会话的第一批数据可能比 `connect` 的回复先到，控制台靠它认出是哪个会话的。
//!
//! # 剪贴板里的文件
//!
//! 见 [`crate::files`]。桌面版的本机剪贴板由本服务自己同步；网页版的文件在浏览器里，内容也经这条 WebSocket：
//!
//! * 控制台复制了文件（粘贴时、拖到画面上）：`offerFiles`（只有选中的那几项）。被控端来取时服务问控制台：
//!   `{"type": "fileList", "req", "path"}` 答 `fileListed`；`{"type": "fileRead", "req", "path", "offset", "len"}`
//!   答二进制的 `3u8 | req | 错误 | 数据`（比 `len` 短就是到末尾了）。错误是 `FileError` 的编号，没有错误是 `u32::MAX`；
//! * 被控端复制了文件（`SessionEvent::ClipboardFiles`），控制台要下载：`remoteList` 答 `{"entries", "error"}`；
//!   `remoteRead`（不带 id，带 `req`）答二进制的 `FILE_CHANNEL | req | 错误 | 数据`；读完了 `remoteClose`。
//!
//! 控制台收到画面后发确认（累积确认，连着到的几帧只确认最后一帧）；原生画面由会话入队时确认。

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use bytes::Bytes;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::runtime::Handle;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tokio::task::JoinSet;
use tracing::debug;

use crate::controller::{
    ClipboardSync, Command, ConnectOptions, ControllerService, Frontend, HostOnline, SessionEvent,
    SessionUi, UiClosed,
};
use crate::files::{LocalFs, Provider, RemoteFile, RemoteOffer};
use crate::net::Report;
use crate::secure::Identity;
use crate::{LinkConfig, Problem, ServerState};
use airhand_proto::files::{FileEntry, FileError, FileKind};
use airhand_proto::fs::{
    FileRateLimit, FsConflict, FsEntry, FsError, FsRequest, FsRoot, FsTransferState,
    TransferDirection,
};
use airhand_proto::media::VideoHeader;
use airhand_proto::session::Codec;
use airhand_proto::signal::{PresenceTarget, ResumeToken};

/// 控制台发来的单条消息上限（剪贴板文本最多 1 MiB，JSON 转义后可能变大）
pub const MAX_MESSAGE: usize = 4 << 20;
/// 发往控制台的消息最多排这么多条、这么多字节。被控端的在途帧控制让画面不会积压，
/// 排满了说明控制台那边已经停止接收（例如电脑睡眠了），直接断开
const OUTBOX: usize = 1024;
const OUTBOX_BYTES: usize = 32 << 20;
/// WebSocket 心跳：浏览器会自动回应（后台标签页也一样）
const PING_EVERY: Duration = Duration::from_secs(15);
/// 这么久没收到控制台的任何消息（包括心跳回应）就断开
const IDLE_TIMEOUT: Duration = Duration::from_secs(45);
/// 同时进行中的 `connect`
const MAX_CONNECTING: usize = 64;

/// 二进制消息的类型：画面确认
const BINARY_ACK: u8 = 1;
/// 二进制消息的类型：麦克风的声音包
const BINARY_MIC: u8 = 2;
/// 二进制消息的类型：控制台这边复制的文件的内容（见模块说明的"剪贴板里的文件"）
const BINARY_FILE: u8 = 3;
/// `4 | sid u32 LE | generation u32 LE | baseline JPEG`
const BINARY_CAMERA: u8 = 4;
/// 服务 → 控制台的二进制消息里，这个通道号是剪贴板里的文件的内容（控制台不会把它选做会话的通道）
pub const FILE_CHANNEL: u32 = u32::MAX;
/// 文件的内容里"没有错误"
const NO_ERROR: u32 = u32::MAX;
/// 控制台一次最多读这么多（两个方向一样）
const FILE_CHUNK: u32 = 1 << 20;
/// 等控制台回答（列目录、一块数据）最多这么久
const FILE_WAIT: Duration = Duration::from_secs(60);

/// WebSocket 的一条消息。两边用的 WebSocket 库不同，各自和它互相转换
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsMessage {
    Text(String),
    Binary(Bytes),
    /// 心跳（收到的 Ping、Pong 都是它）：只用来证明对方还在
    Ping,
    Close,
}

/// 控制端实时文件传输进度回调（桌面版用于驱动右下角悬浮卡片，附带一键取消闭包）
pub type TransferProgressCallback =
    Arc<dyn Fn(crate::files::TransferProgressEvent, Arc<dyn Fn() + Send + Sync>) + Send + Sync>;

/// 控制端本地分页目录结果（桌面版双栏文件浏览器左栏使用）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalDirPage {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FsEntry>,
    pub next_cursor: Option<String>,
    pub total: u32,
}

/// 控制端本地安全文件系统宿主机能力（桌面版注入，网页版为 `None`）
pub trait LocalFsHost: Send + Sync + 'static {
    fn list_roots(&self) -> Vec<FsRoot>;
    fn list_dir(&self, path: &str, cursor: Option<&str>) -> Result<LocalDirPage, (FsError, String)>;
    fn mkdir(&self, parent: &str, name: &str) -> Result<(), (FsError, String)>;
    fn rename(&self, path: &str, new_name: &str) -> Result<(), (FsError, String)>;
    fn delete(&self, paths: &[String]) -> Result<(), (FsError, String)>;
    fn resolve_existing_dir(&self, path: &str) -> Result<PathBuf, (FsError, String)>;
    fn resolve_existing_any(&self, path: &str) -> Result<PathBuf, (FsError, String)>;
    fn validate_single_name(&self, name: &str) -> Result<(), (FsError, String)>;
}

/// 一个控制台用到的、由宿主（桌面版 / 网页版）给的东西
pub struct Setup {
    pub link: Arc<LinkConfig>,
    /// 本机的身份（端到端加密，见 [`crate::controller`] 的"端到端加密"）
    pub identity: Identity,
    /// `appInfo` 的回答
    pub info: Value,
    /// 与中转服务器的连接状态除了告诉控制台，也告诉它（桌面版：托盘）
    pub report: Option<Report>,
    /// 桌面版：本服务同步这台电脑的剪贴板，每个会话一个（[`Frontend::Desktop`]）。
    /// `None`：控制台自己同步（浏览器，[`Frontend::Browser`]）
    pub clipboard: Option<fn() -> Box<dyn ClipboardSync>>,
    /// 每个会话从开始连接到结束（连不上、断开）一直拿着它返回的东西，例如 macOS 桌面版在远程控制期间暂停 AWDL
    /// （客户端的 `awdl.rs`）。`None`：没有要做的
    pub session: Option<fn() -> SessionGuard>,
    /// 桌面版可选：收到会话内文件传输进度时同步通知本机悬浮进度卡片
    pub on_transfer_progress: Option<TransferProgressCallback>,
    /// 桌面版可选：本地文件系统服务（双栏文件浏览器左栏与下载落盘 / 上传读取）
    pub local_fs: Option<Arc<dyn LocalFsHost>>,
    /// 桌面版可选的本机视频输出。每条控制台连接独立，不能跨服务器按 ch 找画面。
    pub video: Option<Arc<dyn NativeVideo>>,
    /// 仍用 WebView 显示，但由本机解开特定格式。网页控制台不启用，避免原始像素上网。
    pub local_decode: Option<LocalDecode>,
}

/// 每路一个解码器。只处理画面负载，保留原来的头和 Worker 的确认时机。
/// 失败时不写入任何字节，Worker 仍确认该帧并走缺帧恢复。
pub type DecodeFrame = Arc<dyn Fn(&VideoHeader, &[u8], &mut Vec<u8>) + Send + Sync>;

#[derive(Clone, Copy)]
pub struct LocalDecode {
    pub codec: Codec,
    pub open: fn() -> DecodeFrame,
}

/// 主窗口中第 0 路画面的位置，相对 WebView 左上角，按视口宽、高归一化。
#[derive(Clone, Copy, Debug, Deserialize)]
#[repr(C)]
pub struct VideoRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum VideoStatus {
    Prepared,
    Ready { width: u16, height: u16 },
    Stats { decode_ms: f32, presented_fps: f32 },
    Failed,
}

pub type VideoNotify = Arc<dyn Fn(VideoStatus) + Send + Sync>;

/// 仅控制台本地协议，不传给被控端。一个窗口同一时间只有一个前台会话。
pub trait NativeVideo: Send + Sync {
    fn layout(&self, ch: u32, generation: u32, rect: VideoRect, notify: VideoNotify);
    fn close(&self, ch: u32);
    fn submit(&self, ch: u32, header: &VideoHeader, packet: Vec<u8>) -> Result<(), Vec<u8>>;
}

/// 见 [`Setup::session`]：会话结束时放开（drop）
pub type SessionGuard = Box<dyn Send + Sync>;

/// 控制台发来的二进制画面确认 `1u8 | sid u32 LE | seq u32 LE | 第几路 u8` → `(sid, 第几路, seq)`。
/// 第 0 路可以不写最后一个字节
pub fn parse_ack(b: &[u8]) -> Option<(u32, u8, u32)> {
    let (head, stream) = match b.len() {
        10 => (&b[..9], b[9]),
        _ => (b, 0),
    };
    let [BINARY_ACK, s0, s1, s2, s3, q0, q1, q2, q3] = *head else {
        return None;
    };
    Some((
        u32::from_le_bytes([s0, s1, s2, s3]),
        stream,
        u32::from_le_bytes([q0, q1, q2, q3]),
    ))
}

/// 控制台发来的麦克风声音包 `2u8 | sid u32 LE | 声音包` → `(sid, 声音包)`（声音包对不对由会话检查）
pub fn parse_mic(b: &Bytes) -> Option<(u32, Bytes)> {
    let [BINARY_MIC, s0, s1, s2, s3, ..] = **b else {
        return None;
    };
    Some((u32::from_le_bytes([s0, s1, s2, s3]), b.slice(5..)))
}

fn parse_camera(b: &Bytes) -> Option<(u32, u32, Bytes)> {
    if b.first() != Some(&BINARY_CAMERA)
        || !(10..=9 + airhand_proto::session::MAX_CAMERA_JPEG).contains(&b.len())
    {
        return None;
    }
    let sid = u32::from_le_bytes(b[1..5].try_into().ok()?);
    let generation = u32::from_le_bytes(b[5..9].try_into().ok()?);
    Some((sid, generation, b.slice(9..)))
}

/// 控制台发来的文件内容 `3u8 | req u32 LE | 错误 u32 LE | 数据` → `(req, 结果)`
pub fn parse_file(b: &Bytes) -> Option<(u32, Result<Bytes, FileError>)> {
    let [BINARY_FILE, r0, r1, r2, r3, e0, e1, e2, e3, ..] = **b else {
        return None;
    };
    let req = u32::from_le_bytes([r0, r1, r2, r3]);
    Some((
        req,
        match u32::from_le_bytes([e0, e1, e2, e3]) {
            NO_ERROR => Ok(b.slice(9..)),
            code => Err(FileError::from_code(code)),
        },
    ))
}

/// 发给控制台的文件内容 `FILE_CHANNEL | req | 错误 | 数据`
fn file_message(req: u32, r: Result<&[u8], FileError>) -> Bytes {
    let (err, data) = match r {
        Ok(d) => (NO_ERROR, d),
        Err(e) => (e.code(), &[][..]),
    };
    let mut b = Vec::with_capacity(12 + data.len());
    b.extend_from_slice(&FILE_CHANNEL.to_le_bytes());
    b.extend_from_slice(&req.to_le_bytes());
    b.extend_from_slice(&err.to_le_bytes());
    b.extend_from_slice(data);
    Bytes::from(b)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsolePresenceTarget {
    code: String,
    resume: ResumeToken,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsolePresenceUpdate {
    code: String,
    online: bool,
}

/// 控制台 → 服务的命令
#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Call {
    AppInfo,
    VideoLayout {
        ch: u32,
        generation: u32,
        rect: Option<VideoRect>,
    },
    /// 连接被控端：`code`、`ch`、`clipboard`（桌面版：开始时是否同步剪贴板），加上 [`ConnectOptions`] 的字段
    /// （重连凭证、记下的对方公钥、配对码、开始时的画质和声音，和 Android 一样）
    Connect {
        code: String,
        ch: u32,
        #[serde(default)]
        clipboard: bool,
        #[serde(flatten)]
        opts: ConnectOptions,
    },
    /// 测量控制台到这里的往返时间
    Ping,
    /// 控制台这边复制了文件（用户选中的那几项）：公告给被控端（见模块说明的"剪贴板里的文件"）
    OfferFiles {
        sid: u32,
        items: Vec<FileEntry>,
    },
    /// 回答服务的 `fileList`
    FileListed {
        req: u32,
        #[serde(default)]
        entries: Vec<FileEntry>,
        #[serde(default)]
        error: Option<FileError>,
    },
    /// 被控端复制的文件（公告 `clip`）：列出目录
    RemoteList {
        sid: u32,
        clip: u32,
        path: Vec<String>,
        #[serde(default)]
        recursive: bool,
    },
    /// 被控端复制的文件：从 `offset` 开始读最多 `len` 字节（`file` 是控制台选的编号，一个文件一个：服务开着它接着读），
    /// 二进制地回答（`req`）
    RemoteRead {
        sid: u32,
        clip: u32,
        file: u32,
        req: u32,
        path: Vec<String>,
        size: u64,
        #[serde(default)]
        mtime: Option<u64>,
        offset: u64,
        len: u32,
    },
    /// 不再读这个文件了
    RemoteClose {
        sid: u32,
        file: u32,
    },
    /// 桌面控制端：列出本机根目录（桌面 / 下载 / 文档 / 主目录 / 磁盘盘符）
    FsListLocalRoots,
    /// 桌面控制端：分页列出本机目录
    FsListLocalDir {
        path: String,
        #[serde(default)]
        cursor: Option<String>,
    },
    /// 桌面控制端：本机新建文件夹
    FsLocalMkdir {
        parent: String,
        name: String,
    },
    /// 桌面控制端：本机重命名
    FsLocalRename {
        path: String,
        new_name: String,
    },
    /// 桌面控制端：本机删除文件或目录
    FsLocalDelete {
        paths: Vec<String>,
    },
    /// 桌面控制端：将远端受管公告 `clip` 下载并原子落盘到本机 `dest_dir`
    FsDownloadToLocal {
        sid: u32,
        clip: u32,
        dest_dir: String,
        #[serde(default)]
        conflict: FsConflict,
    },
    /// 桌面控制端：将本机路径 `local_paths` 作为受管文件传输发送给被控端
    FsUploadFromLocal {
        sid: u32,
        dest_dir: String,
        local_paths: Vec<String>,
        #[serde(default)]
        conflict: FsConflict,
    },
    /// 桌面控制端：取消指定文件传输任务（本地下载或远端上传）
    FsCancelJob {
        sid: u32,
        job_id: u64,
    },
    /// 桌面控制端：更新背景文件流限速档位
    FsSetRateLimit {
        sid: u32,
        limit: FileRateLimit,
    },
    /// 订阅已保存设备的在线状态
    WatchPresence {
        targets: Vec<ConsolePresenceTarget>,
    },
    /// 对会话的操作（输入、画质……）
    #[serde(untagged)]
    Session(Command),
}

#[derive(Debug, Deserialize)]
struct Request {
    #[serde(default)]
    id: Option<u32>,
    #[serde(flatten)]
    call: Call,
}

/// 服务 → 控制台的文本消息
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Out<'a> {
    NativeVideo {
        ch: u32,
        generation: u32,
        status: VideoStatus,
    },
    Reply {
        id: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        ok: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        err: Option<Problem>,
    },
    Server {
        state: &'a ServerState,
    },
    Event {
        ch: u32,
        event: &'a SessionEvent,
    },
    HostOnline {
        code: u32,
    },
    Presence {
        updates: Vec<ConsolePresenceUpdate>,
    },
    /// 被控端要控制台这边复制的文件：列出目录（答 `fileListed`）
    FileList {
        req: u32,
        path: Vec<String>,
    },
    /// 读一块（答二进制的 `3u8 | req | 错误 | 数据`）
    FileRead {
        req: u32,
        path: Vec<String>,
        offset: u64,
        len: u32,
    },
    /// 桌面控制端本地文件落盘 / 传输队列实时进度
    #[serde(rename_all = "camelCase")]
    LocalFsProgress {
        job_id: u64,
        sid: u32,
        direction: TransferDirection,
        file_name: String,
        dest_dir: String,
        done_files: u32,
        total_files: u32,
        done_bytes: u64,
        total_bytes: u64,
        speed_bps: u64,
        state: FsTransferState,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<FsError>,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
}

/// 和一个控制台的会话：直到 WebSocket 断开（或者控制台停止响应、不再接收）才返回。
/// 返回时控制端服务随之停止，会话全部断开。正常关闭返回 `Ok`
pub async fn serve<S, E>(socket: S, setup: Setup) -> Result<()>
where
    S: Stream<Item = Result<WsMessage, E>> + Sink<WsMessage, Error = E> + Send,
    E: std::fmt::Display,
{
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = mpsc::channel::<Queued>(OUTBOX);
    let overflow = Arc::new(Notify::new());
    let out = Outbox {
        tx,
        overflow: overflow.clone(),
        budget: Arc::new(Semaphore::new(OUTBOX_BYTES)),
    };

    let writer = async move {
        let mut ping = tokio::time::interval(PING_EVERY);
        ping.tick().await;
        loop {
            let (msg, _permit) = tokio::select! {
                m = rx.recv() => match m {
                    Some(m) => match m.prepare().await {
                        Ok((msg, permit)) => (msg, Some(permit)),
                        Err(_) => return,
                    },
                    None => return,
                },
                _ = ping.tick() => (WsMessage::Ping, None),
            };
            if let Err(e) = sink.send(msg).await {
                debug!("sending to the console failed: {e}");
                return;
            }
        }
    };

    let _ = out.json(&Out::Server {
        state: &ServerState::Connecting,
    });
    let report: Report = {
        let out = out.clone();
        let host = setup.report;
        let last = Mutex::new(ServerState::Connecting);
        Arc::new(move |s: ServerState| {
            if let Some(r) = &host {
                r(s.clone());
            }
            let mut last = last.lock().unwrap();
            if *last != s {
                let _ = out.json(&Out::Server { state: &s });
                *last = s;
            }
        })
    };
    let host_online: HostOnline = {
        let out = out.clone();
        Arc::new(move |code| {
            let _ = out.json(&Out::HostOnline { code });
        })
    };
    let lan_cfg = Arc::new(LinkConfig::lan(
        crate::lan::DEFAULT_PORT,
        setup.link.name.clone(),
        setup.link.os.clone(),
    ));
    let lan_identity = setup.identity.clone();
    let svc = Arc::new(ControllerService::start(
        setup.link,
        Handle::current(),
        report,
        host_online,
        setup.identity,
    ));
    let lan = Arc::new(ControllerService::start(
        lan_cfg,
        Handle::current(),
        Arc::new(|_| {}),
        Arc::new(|_| {}),
        lan_identity,
    ));
    {
        let out = out.clone();
        svc.set_presence_handler(Arc::new(move |updates| {
            let updates: Vec<ConsolePresenceUpdate> = updates
                .into_iter()
                .map(|u| ConsolePresenceUpdate {
                    code: format!("{:06}", u.code),
                    online: u.online,
                })
                .collect();
            let _ = out.json(&Out::Presence { updates });
        }));
    }
    let mut console = Console {
        svc,
        lan,
        local: Arc::new(LocalLink {
            out: out.clone(),
            next: std::sync::atomic::AtomicU32::new(1),
            pending: Mutex::default(),
        }),
        remote: Arc::default(),
        out,
        info: setup.info,
        clipboard: setup.clipboard,
        session: setup.session,
        on_transfer_progress: setup.on_transfer_progress,
        local_fs: setup.local_fs,
        video: setup.video,
        local_decode: setup.local_decode,
        next_fs_job: AtomicU64::new(1_000_000),
        active_downloads: Arc::default(),
        tasks: JoinSet::new(),
    };

    let reader = async {
        loop {
            let msg = match tokio::time::timeout(IDLE_TIMEOUT, stream.next()).await {
                Err(_) => bail!("the console stopped responding"),
                Ok(None) => return Ok(()),
                Ok(Some(Ok(m))) => m,
                // 多半是标签页被关掉、网络断了（没有正常的关闭握手），和正常关闭一样处理
                Ok(Some(Err(e))) => {
                    debug!("receiving from the console failed: {e}");
                    return Ok(());
                }
            };
            match msg {
                WsMessage::Text(text) => console.handle(&text),
                WsMessage::Binary(b) => {
                    if let Some((sid, stream, seq)) = parse_ack(&b) {
                        let _ = console.service_for(sid).ack(sid, stream, seq);
                    } else if let Some((sid, packet)) = parse_mic(&b) {
                        let _ = console.service_for(sid).mic(sid, packet);
                    } else if let Some((sid, generation, jpeg)) = parse_camera(&b) {
                        console.service_for(sid).camera(sid, generation, jpeg);
                    } else if let Some((req, data)) = parse_file(&b) {
                        console.local.reply(req, Reply::Data(data));
                    }
                }
                WsMessage::Close => return Ok(()),
                WsMessage::Ping => {}
            }
        }
    };

    tokio::select! {
        r = reader => r,
        () = writer => Ok(()),
        _ = overflow.notified() => Err(anyhow!("the console isn't receiving anymore")),
    }
    // console 在这里释放：中止进行中的 connect，断开所有会话和到中转服务器的连接
}

struct Queued {
    message: WsMessage,
    permit: OwnedSemaphorePermit,
    decode: Option<(VideoHeader, DecodeFrame)>,
}

impl Queued {
    /// 队列只存压缩包。轮到写本机 WebSocket 才展开一帧，不阻塞 QUIC 读循环，
    /// 也不会有多个解码任务乱序写同一份参考图。
    async fn prepare(self) -> Result<(WsMessage, OwnedSemaphorePermit), tokio::task::JoinError> {
        let message = match (self.message, self.decode) {
            (WsMessage::Binary(b), Some((header, decode))) => {
                tokio::task::spawn_blocking(move || {
                    // ch 后是已经通过 VideoHeader::decode 的媒体包，包括可选扩展。
                    let split = 4 + airhand_proto::media::header_len(&b[4..]).unwrap();
                    let mut out = b[..split].to_vec();
                    decode(&header, &b[split..], &mut out);
                    WsMessage::Binary(out.into())
                })
                .await?
            }
            (other, _) => other,
        };
        Ok((message, self.permit))
    }
}

#[derive(Clone)]
struct Outbox {
    tx: mpsc::Sender<Queued>,
    overflow: Arc<Notify>,
    /// 排着的字节数
    budget: Arc<Semaphore>,
}

impl Outbox {
    fn push(&self, message: WsMessage) -> Result<(), UiClosed> {
        self.enqueue(message, None)
    }

    fn enqueue(
        &self,
        message: WsMessage,
        decode: Option<(VideoHeader, DecodeFrame)>,
    ) -> Result<(), UiClosed> {
        let len = match &message {
            WsMessage::Text(t) => t.len(),
            WsMessage::Binary(b) => b.len(),
            WsMessage::Ping | WsMessage::Close => 0,
        };
        let permit = self
            .budget
            .clone()
            .try_acquire_many_owned(len.clamp(1, u32::MAX as usize) as u32)
            .map_err(|_| {
                self.overflow.notify_one();
                UiClosed
            })?;
        match self.tx.try_send(Queued {
            message,
            permit,
            decode,
        }) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => {
                self.overflow.notify_one();
                Err(UiClosed)
            }
            Err(TrySendError::Closed(_)) => Err(UiClosed),
        }
    }

    fn json(&self, v: &impl Serialize) -> Result<(), UiClosed> {
        let text = serde_json::to_string(v).map_err(|_| UiClosed)?;
        self.push(WsMessage::Text(text))
    }

    fn reply(&self, id: Option<u32>, result: Result<Value, Problem>) {
        let Some(id) = id else { return };
        let (ok, err) = match result {
            Ok(v) => (Some(v), None),
            Err(e) => (None, Some(e)),
        };
        let _ = self.json(&Out::Reply { id, ok, err });
    }
}

/// 一个会话的输出：带上控制台选的 `ch` 发给控制台
struct ConsoleUi {
    ch: u32,
    out: Outbox,
    svc: Arc<ControllerService>,
    sid: Arc<std::sync::atomic::AtomicU32>,
    on_transfer_progress: Option<TransferProgressCallback>,
    active_transfer: Mutex<Option<crate::files::TransferProgressEvent>>,
    video: Option<Arc<dyn NativeVideo>>,
    local_decode: Option<LocalDecode>,
    decoders: Mutex<[Option<DecodeFrame>; airhand_proto::MAX_STREAMS as usize]>,
    /// [`Setup::session`] 给的：会话（连接中的、连上了的）拿着界面，会话结束时界面和它一起放开
    _guard: Option<SessionGuard>,
}

impl ConsoleUi {
    fn fail_active_transfer(&self) {
        if let Some(mut ev) = self.active_transfer.lock().unwrap().take()
            && let Some(cb) = &self.on_transfer_progress
        {
            ev.state = FsTransferState::Failed;
            ev.speed_bps = 0;
            ev.error = Some(FileError::Closed);
            cb(ev, Arc::new(|| {}));
        }
    }
}

impl Drop for ConsoleUi {
    fn drop(&mut self) {
        self.fail_active_transfer();
        if let Some(video) = &self.video {
            video.close(self.ch);
        }
    }
}
impl SessionUi for ConsoleUi {
    fn native_video(&self, header: &VideoHeader, packet: Vec<u8>) -> Result<(), Vec<u8>> {
        match &self.video {
            Some(video) if header.stream == 0 => video.submit(self.ch, header, packet),
            _ => Err(packet),
        }
    }

    fn packet(&self, mut packet: Vec<u8>) -> Result<(), UiClosed> {
        let mut decode = None;
        if let Some(local) = self.local_decode
            && let Some(h) = VideoHeader::decode(&packet)
            && let Some(slot) = self.decoders.lock().unwrap().get_mut(h.stream as usize)
        {
            if h.codec == local.codec {
                decode = Some((h, slot.get_or_insert_with(local.open).clone()));
            } else {
                *slot = None;
            }
        }
        // 解密后原缓冲还留着标签和计数（24 字节）的容量，直接用它放通道号，避免再分配整包
        let len = packet.len();
        packet.resize(len + 4, 0);
        packet.copy_within(..len, 4);
        packet[..4].copy_from_slice(&self.ch.to_le_bytes());
        self.out
            .enqueue(WsMessage::Binary(Bytes::from(packet)), decode)
    }

    fn event(&self, event: SessionEvent) -> Result<(), UiClosed> {
        match event {
            SessionEvent::TransferProgress(ref ev) => {
                {
                    let mut active = self.active_transfer.lock().unwrap();
                    if ev.state == FsTransferState::Active {
                        *active = Some(ev.clone());
                    } else if active
                        .as_ref()
                        .is_some_and(|a| a.clip == ev.clip && a.fetch == ev.fetch && a.job_id == ev.job_id)
                    {
                        *active = None;
                    }
                }
                if let Some(cb) = &self.on_transfer_progress {
                    let svc = self.svc.clone();
                    let sid_cell = self.sid.clone();
                    let direction = ev.direction;
                    let fetch = ev.fetch;
                    let job_id = ev.job_id;
                    let cancel: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                        let sid = sid_cell.load(std::sync::atomic::Ordering::Acquire);
                        if sid != 0 {
                            let _ = svc.cancel_transfer(sid, direction, fetch, job_id);
                        }
                    });
                    cb(ev.clone(), cancel);
                }
            }
            SessionEvent::Closed { .. } => self.fail_active_transfer(),
            _ => {}
        }
        self.out.json(&Out::Event {
            ch: self.ch,
            event: &event,
        })
    }
}

struct Console {
    svc: Arc<ControllerService>,
    lan: Arc<ControllerService>,
    /// 控制台这边复制的文件：被控端来取时问控制台
    local: Arc<LocalLink>,
    /// 控制台在读的被控端复制的文件：(sid, 控制台选的编号) → 文件
    remote: Arc<Mutex<HashMap<(u32, u32), Arc<tokio::sync::Mutex<RemoteFile>>>>>,
    out: Outbox,
    info: Value,
    clipboard: Option<fn() -> Box<dyn ClipboardSync>>,
    session: Option<fn() -> SessionGuard>,
    on_transfer_progress: Option<TransferProgressCallback>,
    local_fs: Option<Arc<dyn LocalFsHost>>,
    video: Option<Arc<dyn NativeVideo>>,
    local_decode: Option<LocalDecode>,
    next_fs_job: AtomicU64,
    active_downloads: Arc<Mutex<HashMap<u64, watch::Sender<bool>>>>,
    /// 进行中的 `connect`；控制台关闭时一起中止
    tasks: JoinSet<()>,
}

impl Drop for Console {
    fn drop(&mut self) {
        for (_, cancel) in self.active_downloads.lock().unwrap().drain() {
            let _ = cancel.send(true);
        }
    }
}

/// 控制台对服务的请求的回答
enum Reply {
    Listed(Result<Vec<FileEntry>, FileError>),
    Data(Result<Bytes, FileError>),
}

/// 问控制台要它那边复制的文件（见模块说明的"剪贴板里的文件"）：发请求、阻塞地等回答
///（在 `spawn_blocking` 的线程上，见 [`Provider`]）
struct LocalLink {
    out: Outbox,
    next: std::sync::atomic::AtomicU32,
    pending: Mutex<HashMap<u32, std::sync::mpsc::Sender<Reply>>>,
}

impl LocalLink {
    fn call(&self, msg: impl FnOnce(u32) -> Out<'static>) -> Option<Reply> {
        let req = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending.lock().unwrap().insert(req, tx);
        let sent = self.out.json(&msg(req)).is_ok();
        let got = sent.then(|| rx.recv_timeout(FILE_WAIT).ok()).flatten();
        self.pending.lock().unwrap().remove(&req);
        got
    }

    fn reply(&self, req: u32, r: Reply) {
        if let Some(tx) = self.pending.lock().unwrap().remove(&req) {
            let _ = tx.send(r);
        }
    }
}

/// 控制台这边复制的文件（网页版：在浏览器里）：被控端来取时问控制台
struct ConsoleFiles {
    link: Arc<LocalLink>,
    items: Vec<FileEntry>,
    /// 列过的（打开时要它的大小、修改时间）：完整路径 → 样子
    known: Mutex<HashMap<Vec<String>, FileEntry>>,
}

impl Provider for ConsoleFiles {
    fn items(&self) -> Vec<FileEntry> {
        self.items.clone()
    }

    fn read_dir(&self, path: &[String]) -> Result<Vec<FileEntry>, FileError> {
        let p = path.to_vec();
        let got = self.link.call(|req| Out::FileList { req, path: p });
        let entries = match got {
            Some(Reply::Listed(r)) => r?,
            _ => return Err(FileError::Closed),
        };
        let mut known = self.known.lock().unwrap();
        for e in &entries {
            let mut full = path.to_vec();
            full.extend(e.path.iter().cloned());
            known.insert(full, e.clone());
        }
        Ok(entries)
    }

    fn open(
        &self,
        path: &[String],
        offset: u64,
    ) -> Result<(Box<dyn std::io::Read + Send>, FileEntry), FileError> {
        let entry = match path {
            [one] => self.items.iter().find(|i| i.name() == one).cloned(),
            _ => self.known.lock().unwrap().get(path).cloned(),
        }
        .ok_or(FileError::NotFound)?;
        let reader = ConsoleReader {
            link: self.link.clone(),
            path: path.to_vec(),
            pos: offset,
            size: entry.size,
        };
        Ok((
            Box::new(reader),
            FileEntry {
                path: vec![entry.name().to_string()],
                ..entry
            },
        ))
    }
}

/// 控制台这边的一个文件
struct ConsoleReader {
    link: Arc<LocalLink>,
    path: Vec<String>,
    pos: u64,
    size: u64,
}

impl std::io::Read for ConsoleReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() || self.pos >= self.size {
            return Ok(0);
        }
        let len = (buf.len() as u64)
            .min(FILE_CHUNK as u64)
            .min(self.size - self.pos) as u32;
        let (path, offset) = (self.path.clone(), self.pos);
        let got = self.link.call(|req| Out::FileRead {
            req,
            path,
            offset,
            len,
        });
        match got {
            Some(Reply::Data(Ok(data))) => {
                let n = data.len().min(buf.len());
                buf[..n].copy_from_slice(&data[..n]);
                self.pos += n as u64;
                Ok(n)
            }
            Some(Reply::Data(Err(FileError::Denied))) => {
                Err(std::io::ErrorKind::PermissionDenied.into())
            }
            _ => Err(std::io::Error::other("the console didn't give the file")),
        }
    }
}

impl Console {
    fn service_for(&self, sid: u32) -> &Arc<ControllerService> {
        if crate::lan::is_lan_sid(sid) {
            &self.lan
        } else {
            &self.svc
        }
    }

    fn handle(&mut self, text: &str) {
        let req: Request = match serde_json::from_str(text) {
            Ok(r) => r,
            Err(e) => {
                debug!("bad message from the console: {e}");
                // 能认出 id 的话告诉控制台，免得它一直等
                #[derive(Deserialize)]
                struct Id {
                    id: Option<u32>,
                }
                if let Ok(Id { id }) = serde_json::from_str(text) {
                    self.out.reply(id, Err(Problem::failed(e)));
                }
                return;
            }
        };
        let result = match req.call {
            Call::AppInfo => Ok(self.info.clone()),
            Call::VideoLayout {
                ch,
                generation,
                rect,
            } => {
                let out = self.out.clone();
                let notify = move |status| {
                    let _ = out.json(&Out::NativeVideo {
                        ch,
                        generation,
                        status,
                    });
                };
                match (&self.video, rect) {
                    (Some(video), Some(rect)) => {
                        video.layout(ch, generation, rect, Arc::new(notify))
                    }
                    (Some(video), None) => video.close(ch),
                    (None, Some(_)) => notify(VideoStatus::Failed),
                    (None, None) => {}
                }
                Ok(Value::Null)
            }
            Call::Connect {
                code,
                ch,
                clipboard,
                opts,
            } => {
                // 顺便回收已经结束的
                while self.tasks.try_join_next().is_some() {}
                if self.tasks.len() >= MAX_CONNECTING {
                    self.out
                        .reply(req.id, Err(Problem::failed("too many pending connections")));
                    return;
                }
                // 只有普通远程桌面需要本机剪贴板（终端、应用与独立文件传输会话不同步）。
                let frontend = match self.clipboard {
                    Some(new)
                        if !opts.terminal
                            && !opts.file_transfer
                            && !opts.application
                            && opts.extension.is_none() =>
                    {
                        Frontend::Desktop {
                            clipboard: new(),
                            sync: clipboard,
                        }
                    }
                    _ => Frontend::Browser,
                };
                let raw_code = code.trim();
                let lan_input = raw_code.strip_prefix("airhand://lan/").unwrap_or(raw_code);
                let lan_addr = crate::lan::parse_address(lan_input).ok();
                let (svc, code, opts, out) = if let Some(addr) = lan_addr {
                    let mut opts = opts;
                    opts.resume = None;
                    (self.lan.clone(), addr.to_string(), opts, self.out.clone())
                } else {
                    (self.svc.clone(), code, opts, self.out.clone())
                };
                let guard = self.session.map(|new| new());
                let on_transfer_progress = self.on_transfer_progress.clone();
                let video = self.video.clone();
                let local_decode = self.local_decode;
                self.tasks.spawn(async move {
                    let sid_cell = Arc::new(std::sync::atomic::AtomicU32::new(0));
                    let ui = Arc::new(ConsoleUi {
                        ch,
                        out: out.clone(),
                        svc: svc.clone(),
                        sid: sid_cell.clone(),
                        on_transfer_progress,
                        active_transfer: Mutex::default(),
                        video,
                        local_decode,
                        decoders: Mutex::default(),
                        _guard: guard,
                    });
                    let r = svc.connect(&code, opts, ui, frontend).await;
                    if let Ok(ref info) = r {
                        sid_cell.store(info.sid, std::sync::atomic::Ordering::Release);
                    }
                    out.reply(
                        req.id,
                        r.and_then(|info| serde_json::to_value(info).map_err(Problem::failed)),
                    );
                });
                return;
            }
            Call::Ping => Ok(Value::Null),
            Call::OfferFiles { sid, items } => {
                let files = ConsoleFiles {
                    link: self.local.clone(),
                    items,
                    known: Mutex::default(),
                };
                self.service_for(sid)
                    .offer_files(sid, Arc::new(files))
                    .map(|()| Value::Null)
            }
            Call::FileListed {
                req: r,
                entries,
                error,
            } => {
                self.local.reply(
                    r,
                    Reply::Listed(match error {
                        Some(e) => Err(e),
                        None => Ok(entries),
                    }),
                );
                return;
            }
            Call::RemoteList {
                sid,
                clip,
                path,
                recursive,
            } => {
                let offer = match self.service_for(sid).remote_files(sid, clip) {
                    Ok(o) => o,
                    Err(e) => return self.out.reply(req.id, Err(e)),
                };
                let out = self.out.clone();
                self.tasks.spawn(async move {
                    let (entries, error) = match offer.list(&path, recursive).await {
                        Ok(e) => (e, None),
                        Err(e) => (Vec::new(), Some(e)),
                    };
                    out.reply(
                        req.id,
                        Ok(serde_json::json!({ "entries": entries, "error": error })),
                    );
                });
                return;
            }
            Call::RemoteRead {
                sid,
                clip,
                file,
                req: r,
                path,
                size,
                mtime,
                offset,
                len,
            } => {
                let opened = {
                    let mut remote = self.remote.lock().unwrap();
                    match remote.get(&(sid, file)) {
                        Some(f) => Ok(f.clone()),
                        None => self.service_for(sid).remote_files(sid, clip).map(|o| {
                            let f = Arc::new(tokio::sync::Mutex::new(o.open(path, size, mtime)));
                            remote.insert((sid, file), f.clone());
                            f
                        }),
                    }
                };
                let out = self.out.clone();
                self.tasks.spawn(async move {
                    let Ok(f) = opened else {
                        let _ =
                            out.push(WsMessage::Binary(file_message(r, Err(FileError::Expired))));
                        return;
                    };
                    let mut f = f.lock().await;
                    f.seek(offset);
                    let mut buf = vec![0u8; len.min(FILE_CHUNK) as usize];
                    let mut got = 0;
                    let mut error = None;
                    while got < buf.len() {
                        match f.read(&mut buf[got..]).await {
                            Ok(0) => break,
                            Ok(n) => got += n,
                            Err(e) => {
                                error = Some(e);
                                break;
                            }
                        }
                    }
                    let msg = match error {
                        Some(e) => file_message(r, Err(e)),
                        None => file_message(r, Ok(&buf[..got])),
                    };
                    let _ = out.push(WsMessage::Binary(msg));
                });
                return;
            }
            Call::RemoteClose { sid, file } => {
                self.remote.lock().unwrap().remove(&(sid, file));
                Ok(Value::Null)
            }
            Call::FsListLocalRoots => {
                let Some(fs) = self.local_fs.clone() else {
                    return self.out.reply(
                        req.id,
                        Err(Problem::failed("local filesystem is unavailable")),
                    );
                };
                let out = self.out.clone();
                self.tasks.spawn(async move {
                    let res = tokio::task::spawn_blocking(move || fs.list_roots())
                        .await
                        .map_err(Problem::failed)
                        .map(|roots| serde_json::json!({ "roots": roots }));
                    out.reply(req.id, res);
                });
                return;
            }
            Call::FsListLocalDir { path, cursor } => {
                let Some(fs) = self.local_fs.clone() else {
                    return self.out.reply(
                        req.id,
                        Err(Problem::failed("local filesystem is unavailable")),
                    );
                };
                let out = self.out.clone();
                self.tasks.spawn(async move {
                    let res = tokio::task::spawn_blocking(move || {
                        fs.list_dir(&path, cursor.as_deref())
                    })
                    .await
                    .map_err(Problem::failed)
                    .and_then(|r| {
                        r.map_err(|(err, detail)| fs_err_problem(err, detail))
                            .and_then(|page| serde_json::to_value(page).map_err(Problem::failed))
                    });
                    out.reply(req.id, res);
                });
                return;
            }
            Call::FsLocalMkdir { parent, name } => {
                let Some(fs) = self.local_fs.clone() else {
                    return self.out.reply(
                        req.id,
                        Err(Problem::failed("local filesystem is unavailable")),
                    );
                };
                let out = self.out.clone();
                self.tasks.spawn(async move {
                    let res = tokio::task::spawn_blocking(move || fs.mkdir(&parent, &name))
                        .await
                        .map_err(Problem::failed)
                        .and_then(|r| r.map_err(|(err, detail)| fs_err_problem(err, detail)))
                        .map(|()| Value::Null);
                    out.reply(req.id, res);
                });
                return;
            }
            Call::FsLocalRename { path, new_name } => {
                let Some(fs) = self.local_fs.clone() else {
                    return self.out.reply(
                        req.id,
                        Err(Problem::failed("local filesystem is unavailable")),
                    );
                };
                let out = self.out.clone();
                self.tasks.spawn(async move {
                    let res = tokio::task::spawn_blocking(move || fs.rename(&path, &new_name))
                        .await
                        .map_err(Problem::failed)
                        .and_then(|r| r.map_err(|(err, detail)| fs_err_problem(err, detail)))
                        .map(|()| Value::Null);
                    out.reply(req.id, res);
                });
                return;
            }
            Call::FsLocalDelete { paths } => {
                let Some(fs) = self.local_fs.clone() else {
                    return self.out.reply(
                        req.id,
                        Err(Problem::failed("local filesystem is unavailable")),
                    );
                };
                let out = self.out.clone();
                self.tasks.spawn(async move {
                    let res = tokio::task::spawn_blocking(move || fs.delete(&paths))
                        .await
                        .map_err(Problem::failed)
                        .and_then(|r| r.map_err(|(err, detail)| fs_err_problem(err, detail)))
                        .map(|()| Value::Null);
                    out.reply(req.id, res);
                });
                return;
            }
            Call::FsDownloadToLocal {
                sid,
                clip,
                dest_dir,
                conflict,
            } => {
                let Some(fs) = self.local_fs.clone() else {
                    return self.out.reply(
                        req.id,
                        Err(Problem::failed("local filesystem is unavailable")),
                    );
                };
                let svc = self.service_for(sid).clone();
                let out = self.out.clone();
                let active_downloads = self.active_downloads.clone();
                let fallback_job = self.next_fs_job.fetch_add(1, Ordering::Relaxed);
                self.tasks.spawn(async move {
                    let dest_res = tokio::task::spawn_blocking({
                        let fs = fs.clone();
                        let dest_dir = dest_dir.clone();
                        move || fs.resolve_existing_dir(&dest_dir)
                    })
                    .await;
                    let dest_path = match dest_res {
                        Ok(Ok(p)) => p,
                        Ok(Err((err, detail))) => {
                            out.reply(req.id, Err(fs_err_problem(err, detail)));
                            return;
                        }
                        Err(e) => {
                            out.reply(req.id, Err(Problem::failed(e)));
                            return;
                        }
                    };

                    // Control 通道的 DownloadPrepared 可能先于 Bulk 通道的 FileMsg::Offer 到达，短暂轮询等待受管 Offer 就绪
                    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                    let offer = loop {
                        match svc.managed_remote_files(sid, clip) {
                            Ok(o) => break Ok(o),
                            Err(e) if tokio::time::Instant::now() < deadline => {
                                if matches!(e, Problem::NoSession) {
                                    break Err(e);
                                }
                                tokio::time::sleep(Duration::from_millis(20)).await;
                            }
                            Err(e) => break Err(e),
                        }
                    };
                    let offer = match offer {
                        Ok(o) => o,
                        Err(e) => {
                            out.reply(req.id, Err(e));
                            return;
                        }
                    };
                    let job_id = offer.job_id().unwrap_or(fallback_job);
                    let (cancel_tx, cancel_rx) = watch::channel(false);
                    active_downloads
                        .lock()
                        .unwrap()
                        .insert(job_id, cancel_tx);
                    out.reply(req.id, Ok(serde_json::json!({ "jobId": job_id })));
                    run_local_download(
                        job_id,
                        sid,
                        offer,
                        dest_path,
                        dest_dir,
                        conflict,
                        fs,
                        out,
                        cancel_rx,
                        active_downloads,
                    )
                    .await;
                });
                return;
            }
            Call::FsUploadFromLocal {
                sid,
                dest_dir: _,
                local_paths,
                conflict: _,
            } => {
                let Some(fs) = self.local_fs.clone() else {
                    return self.out.reply(
                        req.id,
                        Err(Problem::failed("local filesystem is unavailable")),
                    );
                };
                if local_paths.is_empty() {
                    return self.out.reply(
                        req.id,
                        Err(Problem::failed("upload path list cannot be empty")),
                    );
                }
                let svc = self.service_for(sid).clone();
                let out = self.out.clone();
                let job_id = self.next_fs_job.fetch_add(1, Ordering::Relaxed);
                self.tasks.spawn(async move {
                    let prep = tokio::task::spawn_blocking(move || {
                        let mut resolved = Vec::with_capacity(local_paths.len());
                        for p in &local_paths {
                            resolved.push(fs.resolve_existing_any(p)?);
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
                    let (local, total_files, total_bytes) = match prep {
                        Ok(Ok(v)) => v,
                        Ok(Err((err, detail))) => {
                            out.reply(req.id, Err(fs_err_problem(err, detail)));
                            return;
                        }
                        Err(e) => {
                            out.reply(req.id, Err(Problem::failed(e)));
                            return;
                        }
                    };
                    match svc.offer_managed_files(sid, Arc::new(local), job_id) {
                        Ok(Some(_clip)) => {
                            out.reply(
                                req.id,
                                Ok(serde_json::json!({
                                    "jobId": job_id,
                                    "totalFiles": total_files,
                                    "totalBytes": total_bytes,
                                })),
                            );
                        }
                        Ok(None) => {
                            out.reply(req.id, Err(Problem::failed("empty file offer")));
                        }
                        Err(e) => {
                            out.reply(req.id, Err(e));
                        }
                    }
                });
                return;
            }
            Call::FsCancelJob { sid, job_id } => {
                if let Some(cancel) = self.active_downloads.lock().unwrap().get(&job_id) {
                    let _ = cancel.send(true);
                }
                self.service_for(sid)
                    .command(Command::FileManager {
                        sid,
                        req: FsRequest::CancelJob { job_id },
                    })
                    .map(|()| Value::Null)
            }
            Call::FsSetRateLimit { sid, limit } => self
                .service_for(sid)
                .command(Command::FileManager {
                    sid,
                    req: FsRequest::SetRateLimit { limit },
                })
                .map(|()| Value::Null),
            Call::WatchPresence { targets } => {
                let parsed = targets
                    .into_iter()
                    .filter_map(|t| {
                        airhand_proto::parse_code(&t.code).map(|code| PresenceTarget {
                            code,
                            resume: t.resume,
                        })
                    })
                    .collect();
                self.svc.watch_presence(parsed);
                Ok(Value::Null)
            }
            Call::Session(c) => self.service_for(c.sid()).command(c).map(|()| Value::Null),
        };
        self.out.reply(req.id, result);
    }
}

const DOWNLOAD_CHUNK_BYTES: usize = 64 * 1024;
const DOWNLOAD_PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

fn fs_err_code(err: FsError) -> &'static str {
    match err {
        FsError::NotFound => "notFound",
        FsError::Denied => "denied",
        FsError::AlreadyExists => "alreadyExists",
        FsError::NotEmpty => "notEmpty",
        FsError::InvalidPath => "invalidPath",
        FsError::Io => "io",
        FsError::Busy => "busy",
        FsError::TooLarge => "tooLarge",
        FsError::Unsupported => "unsupported",
        FsError::Cancelled => "cancelled",
        FsError::Unknown(_) => "io",
    }
}

fn fs_err_problem(err: FsError, detail: String) -> Problem {
    let code = fs_err_code(err);
    Problem::failed(if detail.is_empty() {
        code.to_string()
    } else {
        format!("{code}: {detail}")
    })
}

fn map_io_error(e: &std::io::Error) -> FsError {
    match e.kind() {
        std::io::ErrorKind::NotFound => FsError::NotFound,
        std::io::ErrorKind::PermissionDenied => FsError::Denied,
        std::io::ErrorKind::AlreadyExists => FsError::AlreadyExists,
        std::io::ErrorKind::DirectoryNotEmpty => FsError::NotEmpty,
        _ => FsError::Io,
    }
}

fn map_file_error(e: FileError) -> FsError {
    match e {
        FileError::NotFound => FsError::NotFound,
        FileError::Denied => FsError::Denied,
        FileError::TooLarge => FsError::TooLarge,
        FileError::Invalid => FsError::InvalidPath,
        FileError::Busy | FileError::TooMany => FsError::Busy,
        FileError::Changed
        | FileError::Expired
        | FileError::Closed
        | FileError::Io
        | FileError::Unknown(_) => FsError::Io,
    }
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

fn resolve_conflict_rename(target: &Path) -> PathBuf {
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

fn part_path_for(target: &Path, job_id: u64) -> PathBuf {
    let parent = target.parent().unwrap_or_else(|| Path::new(""));
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    parent.join(format!(".{file_name}.{job_id}.airhand.part"))
}

fn cleanup_parts(parts: &[PathBuf]) {
    for p in parts {
        let _ = std::fs::remove_file(p);
    }
}

async fn wait_cancelled(cancel: &mut watch::Receiver<bool>) {
    if *cancel.borrow() {
        return;
    }
    let _ = cancel.wait_for(|v| *v).await;
}

#[allow(clippy::too_many_arguments)]
fn emit_local_progress(
    out: &Outbox,
    job_id: u64,
    sid: u32,
    file_name: String,
    dest_dir: &str,
    done_files: u32,
    total_files: u32,
    done_bytes: u64,
    total_bytes: u64,
    speed_bps: u64,
    state: FsTransferState,
    error: Option<FsError>,
    detail: Option<String>,
) {
    let _ = out.json(&Out::LocalFsProgress {
        job_id,
        sid,
        direction: TransferDirection::Receive,
        file_name,
        dest_dir: dest_dir.to_string(),
        done_files,
        total_files,
        done_bytes,
        total_bytes,
        speed_bps,
        state,
        error,
        detail,
    });
}

#[derive(Clone)]
struct DownloadItem {
    remote_path: Vec<String>,
    dest_path: PathBuf,
    size: u64,
    mtime: Option<u64>,
}

#[allow(clippy::too_many_arguments)]
async fn run_local_download(
    job_id: u64,
    sid: u32,
    offer: RemoteOffer,
    dest_path: PathBuf,
    dest_dir: String,
    conflict: FsConflict,
    fs: Arc<dyn LocalFsHost>,
    out: Outbox,
    mut cancel: watch::Receiver<bool>,
    active_downloads: Arc<Mutex<HashMap<u64, watch::Sender<bool>>>>,
) {
    struct DownloadGuard {
        job_id: u64,
        active: Arc<Mutex<HashMap<u64, watch::Sender<bool>>>>,
    }
    impl Drop for DownloadGuard {
        fn drop(&mut self) {
            self.active.lock().unwrap().remove(&self.job_id);
        }
    }
    let _guard = DownloadGuard {
        job_id,
        active: active_downloads,
    };

    let mut dirs_to_create: Vec<PathBuf> = Vec::new();
    let mut files_to_pull: Vec<DownloadItem> = Vec::new();
    let mut parts: Vec<PathBuf> = Vec::new();
    let mut total_bytes = 0u64;

    for item in offer.items() {
        if *cancel.borrow() {
            emit_local_progress(
                &out,
                job_id,
                sid,
                String::new(),
                &dest_dir,
                0,
                0,
                0,
                0,
                0,
                FsTransferState::Cancelled,
                Some(FsError::Cancelled),
                None,
            );
            return;
        }
        let Some(root_name) = item.path.first() else {
            continue;
        };
        if let Err((err, detail)) = fs.validate_single_name(root_name) {
            emit_local_progress(
                &out,
                job_id,
                sid,
                root_name.clone(),
                &dest_dir,
                0,
                0,
                0,
                0,
                0,
                FsTransferState::Failed,
                Some(err),
                Some(detail),
            );
            return;
        }
        match item.kind {
            FileKind::File => {
                total_bytes = total_bytes.saturating_add(item.size);
                files_to_pull.push(DownloadItem {
                    remote_path: item.path.clone(),
                    dest_path: dest_path.join(root_name),
                    size: item.size,
                    mtime: item.mtime,
                });
            }
            FileKind::Dir => {
                let root_dest = dest_path.join(root_name);
                dirs_to_create.push(root_dest.clone());
                let listed = tokio::select! {
                    res = offer.list(&item.path, true) => res,
                    _ = wait_cancelled(&mut cancel) => {
                        emit_local_progress(
                            &out,
                            job_id,
                            sid,
                            root_name.clone(),
                            &dest_dir,
                            0,
                            0,
                            0,
                            0,
                            0,
                            FsTransferState::Cancelled,
                            Some(FsError::Cancelled),
                            None,
                        );
                        return;
                    }
                };
                let tree = match listed {
                    Ok(t) => t,
                    Err(e) => {
                        emit_local_progress(
                            &out,
                            job_id,
                            sid,
                            root_name.clone(),
                            &dest_dir,
                            0,
                            0,
                            0,
                            0,
                            0,
                            FsTransferState::Failed,
                            Some(map_file_error(e)),
                            None,
                        );
                        return;
                    }
                };
                for entry in tree {
                    if let Err((err, detail)) = entry
                        .path
                        .iter()
                        .try_for_each(|s| fs.validate_single_name(s))
                    {
                        emit_local_progress(
                            &out,
                            job_id,
                            sid,
                            entry.name().to_string(),
                            &dest_dir,
                            0,
                            0,
                            0,
                            0,
                            0,
                            FsTransferState::Failed,
                            Some(err),
                            Some(detail),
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
                            files_to_pull.push(DownloadItem {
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

    for dir in dirs_to_create {
        if let Err(e) = tokio::fs::create_dir_all(&dir).await {
            emit_local_progress(
                &out,
                job_id,
                sid,
                dir.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string(),
                &dest_dir,
                0,
                u32::try_from(files_to_pull.len()).unwrap_or(u32::MAX),
                0,
                total_bytes,
                0,
                FsTransferState::Failed,
                Some(map_io_error(&e)),
                Some(e.to_string()),
            );
            return;
        }
    }

    let total_files = u32::try_from(files_to_pull.len()).unwrap_or(u32::MAX);
    let mut done_files = 0u32;
    let mut done_bytes = 0u64;
    let started_at = Instant::now();
    let mut last_emit = Instant::now() - DOWNLOAD_PROGRESS_INTERVAL;
    let mut buf = vec![0u8; DOWNLOAD_CHUNK_BYTES];

    if let Some(first) = files_to_pull.first() {
        let name = first
            .dest_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();
        emit_local_progress(
            &out,
            job_id,
            sid,
            name,
            &dest_dir,
            0,
            total_files,
            0,
            total_bytes,
            0,
            FsTransferState::Active,
            None,
            None,
        );
    }

    for item in files_to_pull {
        let file_name = item
            .dest_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();

        if *cancel.borrow() {
            cleanup_parts(&parts);
            emit_local_progress(
                &out,
                job_id,
                sid,
                file_name,
                &dest_dir,
                done_files,
                total_files,
                done_bytes,
                total_bytes,
                0,
                FsTransferState::Cancelled,
                Some(FsError::Cancelled),
                None,
            );
            return;
        }

        let target_check = item.dest_path.clone();
        let final_path = match tokio::task::spawn_blocking(move || {
            let exists = std::fs::symlink_metadata(&target_check).is_ok();
            match conflict {
                FsConflict::Skip if exists => None,
                FsConflict::Rename if exists => Some(resolve_conflict_rename(&target_check)),
                _ => Some(target_check),
            }
        })
        .await
        {
            Ok(Some(p)) => p,
            Ok(None) => {
                done_files = done_files.saturating_add(1);
                done_bytes = done_bytes.saturating_add(item.size);
                continue;
            }
            Err(_) => {
                cleanup_parts(&parts);
                emit_local_progress(
                    &out,
                    job_id,
                    sid,
                    file_name,
                    &dest_dir,
                    done_files,
                    total_files,
                    done_bytes,
                    total_bytes,
                    0,
                    FsTransferState::Failed,
                    Some(FsError::Io),
                    None,
                );
                return;
            }
        };

        if let Some(parent) = final_path.parent()
            && let Err(e) = tokio::fs::create_dir_all(parent).await
        {
            cleanup_parts(&parts);
            emit_local_progress(
                &out,
                job_id,
                sid,
                file_name,
                &dest_dir,
                done_files,
                total_files,
                done_bytes,
                total_bytes,
                0,
                FsTransferState::Failed,
                Some(map_io_error(&e)),
                Some(e.to_string()),
            );
            return;
        }

        let part_path = part_path_for(&final_path, job_id);
        parts.push(part_path.clone());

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
                emit_local_progress(
                    &out,
                    job_id,
                    sid,
                    file_name,
                    &dest_dir,
                    done_files,
                    total_files,
                    done_bytes,
                    total_bytes,
                    0,
                    FsTransferState::Failed,
                    Some(map_io_error(&e)),
                    Some(e.to_string()),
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
                    emit_local_progress(
                        &out,
                        job_id,
                        sid,
                        file_name,
                        &dest_dir,
                        done_files,
                        total_files,
                        done_bytes,
                        total_bytes,
                        0,
                        FsTransferState::Cancelled,
                        Some(FsError::Cancelled),
                        None,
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
                        emit_local_progress(
                            &out,
                            job_id,
                            sid,
                            file_name,
                            &dest_dir,
                            done_files,
                            total_files,
                            done_bytes,
                            total_bytes,
                            0,
                            FsTransferState::Failed,
                            Some(map_io_error(&e)),
                            Some(e.to_string()),
                        );
                        return;
                    }
                    written = written.saturating_add(n as u64);
                    done_bytes = done_bytes.saturating_add(n as u64);

                    let now = Instant::now();
                    if now.saturating_duration_since(last_emit) >= DOWNLOAD_PROGRESS_INTERVAL {
                        last_emit = now;
                        let elapsed = started_at.elapsed().as_secs_f64();
                        let speed_bps = if elapsed > 0.0 {
                            (done_bytes as f64 / elapsed).round() as u64
                        } else {
                            0
                        };
                        emit_local_progress(
                            &out,
                            job_id,
                            sid,
                            file_name.clone(),
                            &dest_dir,
                            done_files,
                            total_files,
                            done_bytes,
                            total_bytes,
                            speed_bps,
                            FsTransferState::Active,
                            None,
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
                    emit_local_progress(
                        &out,
                        job_id,
                        sid,
                        file_name,
                        &dest_dir,
                        done_files,
                        total_files,
                        done_bytes,
                        total_bytes,
                        0,
                        state,
                        Some(err),
                        None,
                    );
                    return;
                }
            }
        }

        if let Err(e) = file_handle.flush().await {
            drop(file_handle);
            cleanup_parts(&parts);
            emit_local_progress(
                &out,
                job_id,
                sid,
                file_name,
                &dest_dir,
                done_files,
                total_files,
                done_bytes,
                total_bytes,
                0,
                FsTransferState::Failed,
                Some(map_io_error(&e)),
                Some(e.to_string()),
            );
            return;
        }
        drop(file_handle);

        if written != item.size {
            cleanup_parts(&parts);
            emit_local_progress(
                &out,
                job_id,
                sid,
                file_name,
                &dest_dir,
                done_files,
                total_files,
                done_bytes,
                total_bytes,
                0,
                FsTransferState::Failed,
                Some(FsError::Io),
                Some(format!(
                    "downloaded byte count mismatch: expected {}, got {written}",
                    item.size
                )),
            );
            return;
        }

        let part_clone = part_path.clone();
        let final_clone = final_path.clone();
        match tokio::task::spawn_blocking(move || std::fs::rename(&part_clone, &final_clone)).await
        {
            Ok(Ok(())) => {
                parts.retain(|p| p != &part_path);
            }
            Ok(Err(e)) => {
                cleanup_parts(&parts);
                emit_local_progress(
                    &out,
                    job_id,
                    sid,
                    file_name,
                    &dest_dir,
                    done_files,
                    total_files,
                    done_bytes,
                    total_bytes,
                    0,
                    FsTransferState::Failed,
                    Some(map_io_error(&e)),
                    Some(e.to_string()),
                );
                return;
            }
            Err(_) => {
                cleanup_parts(&parts);
                emit_local_progress(
                    &out,
                    job_id,
                    sid,
                    file_name,
                    &dest_dir,
                    done_files,
                    total_files,
                    done_bytes,
                    total_bytes,
                    0,
                    FsTransferState::Failed,
                    Some(FsError::Io),
                    None,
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
    emit_local_progress(
        &out,
        job_id,
        sid,
        String::new(),
        &dest_dir,
        done_files,
        total_files,
        done_bytes,
        total_bytes,
        avg_bps,
        FsTransferState::Completed,
        None,
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use airhand_proto::session::{Codec, InputEvent, QualitySettings};
    use serde_json::json;
    use std::convert::Infallible;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    /// 前端（client/src/lib/ack.ts 的 ackMessage）发的二进制确认
    #[test]
    fn binary_acks() {
        assert_eq!(
            parse_ack(&[1, 3, 0, 0, 0, 0x2a, 1, 0, 0, 2]),
            Some((3, 2, 298))
        );
        // 第 0 路可以不写
        assert_eq!(
            parse_ack(&[1, 3, 0, 0, 0, 0x2a, 1, 0, 0]),
            Some((3, 0, 298))
        );
        assert_eq!(parse_ack(&[2, 3, 0, 0, 0, 0x2a, 1, 0, 0]), None);
        assert_eq!(parse_ack(&[2, 3, 0, 0, 0, 0x2a, 1, 0, 0, 0]), None);
        assert_eq!(parse_ack(&[1, 3, 0, 0, 0, 0x2a, 1, 0, 0, 0, 0]), None);
        assert_eq!(parse_ack(&[1, 3, 0, 0, 0]), None);
        assert_eq!(parse_ack(&[]), None);
    }

    /// 前端（client/src/lib/media.ts 的 micMessage）发的麦克风声音包：不拷贝，取后面的部分
    #[test]
    fn binary_mic_packets() {
        let b = Bytes::from_static(&[2, 3, 1, 0, 0, 9, 8, 7]);
        let (sid, packet) = parse_mic(&b).unwrap();
        assert_eq!((sid, &packet[..]), (259, &[9u8, 8, 7][..]));
        assert_eq!(packet.as_ptr(), b[5..].as_ptr());
        assert_eq!(
            parse_mic(&Bytes::from_static(&[2, 3, 0, 0, 0]))
                .unwrap()
                .1
                .len(),
            0
        );
        assert!(parse_mic(&Bytes::from_static(&[2, 3, 0, 0])).is_none());
        assert!(parse_mic(&Bytes::from_static(&[1, 3, 0, 0, 0, 1, 0, 0, 0])).is_none());
        assert!(parse_mic(&Bytes::new()).is_none());
    }

    /// 剪贴板里的文件的内容：控制台发来的 `3u8 | req | 错误 | 数据`，发给控制台的 `FILE_CHANNEL | req | 错误 | 数据`
    #[test]
    fn binary_file_data() {
        let b = Bytes::from_static(&[3, 7, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 1, 2]);
        let (req, data) = parse_file(&b).unwrap();
        assert_eq!((req, data.unwrap().as_ref()), (7, &[1u8, 2][..]));
        let b = Bytes::from_static(&[3, 7, 0, 0, 0, 4, 0, 0, 0]);
        assert_eq!(parse_file(&b).unwrap().1, Err(FileError::TooLarge));
        assert!(parse_file(&Bytes::from_static(&[3, 7, 0, 0, 0])).is_none());
        let m = file_message(9, Ok(b"ab"));
        assert_eq!(
            &m[..],
            [
                0xff, 0xff, 0xff, 0xff, 9, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, b'a', b'b'
            ]
        );
        let m = file_message(9, Err(FileError::Changed));
        assert_eq!(&m[8..], [2, 0, 0, 0]);
    }

    /// 被控端来取控制台这边复制的文件：服务问控制台（fileList、fileRead），控制台的回答交给在等的
    #[test]
    fn console_files_ask_the_console() {
        use airhand_proto::files::FileKind;
        let (out, mut rx) = outbox(16, 1 << 20);
        let link = Arc::new(LocalLink {
            out,
            next: std::sync::atomic::AtomicU32::new(1),
            pending: Mutex::default(),
        });
        let item = |path: &[&str], kind, size| FileEntry {
            path: path.iter().map(|s| s.to_string()).collect(),
            kind,
            size,
            mtime: None,
            target: None,
        };
        let files = Arc::new(ConsoleFiles {
            link: link.clone(),
            items: vec![item(&["d"], FileKind::Dir, 0)],
            known: Mutex::default(),
        });
        let f = files.clone();
        let worker = std::thread::spawn(move || {
            let listed = f.read_dir(&["d".to_string()]).unwrap();
            assert_eq!(listed[0].name(), "x.txt");
            let (mut r, e) = f.open(&["d".into(), "x.txt".into()], 1).unwrap();
            assert_eq!(e.size, 5);
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut r, &mut out).unwrap();
            out
        });
        let next = |rx: &mut mpsc::Receiver<Queued>| -> Value {
            let q = rx.blocking_recv().unwrap();
            let WsMessage::Text(t) = q.message else {
                panic!()
            };
            serde_json::from_str(&t).unwrap()
        };
        let m = next(&mut rx);
        assert_eq!(m["type"], "fileList");
        assert_eq!(m["path"], json!(["d"]));
        let req: Request = serde_json::from_value(json!({
            "cmd": "fileListed", "req": m["req"],
            "entries": [{ "path": ["x.txt"], "kind": "file", "size": 5, "mtime": null }]
        }))
        .unwrap();
        let Call::FileListed {
            req: r, entries, ..
        } = req.call
        else {
            panic!()
        };
        link.reply(r, Reply::Listed(Ok(entries)));
        let m = next(&mut rx);
        assert_eq!(
            (m["type"].as_str(), m["offset"].as_u64(), m["len"].as_u64()),
            (Some("fileRead"), Some(1), Some(4))
        );
        link.reply(
            m["req"].as_u64().unwrap() as u32,
            Reply::Data(Ok(Bytes::from_static(b"ello"))),
        );
        assert_eq!(worker.join().unwrap(), b"ello");
    }

    fn outbox(messages: usize, bytes: usize) -> (Outbox, mpsc::Receiver<Queued>) {
        let (tx, rx) = mpsc::channel(messages);
        let out = Outbox {
            tx,
            overflow: Arc::new(Notify::new()),
            budget: Arc::new(Semaphore::new(bytes)),
        };
        (out, rx)
    }

    #[tokio::test]
    async fn local_decode_keeps_the_envelope_order_and_per_stream_state() {
        use airhand_proto::media::frame;
        let (out, mut rx) = outbox(5, 1024);
        let ui = ConsoleUi {
            ch: 37,
            out,
            video: None,
            local_decode: Some(LocalDecode {
                codec: Codec::Riv,
                open: || {
                    let seen = std::sync::atomic::AtomicU8::new(0);
                    Arc::new(move |h, bytes, out| {
                        assert_eq!(bytes, &[h.seq as u8]);
                        out.push(seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
                    })
                },
            }),
            decoders: Mutex::default(),
            _guard: None,
        };
        for (seq, stream, codec, expected) in [
            (1, 0, Codec::Riv, 0),
            (1, 1, Codec::Riv, 0),
            (2, 0, Codec::Riv, 1),
            (3, 0, Codec::H264, 3),
            (4, 0, Codec::Riv, 0),
        ] {
            let h = VideoHeader {
                seq,
                stream,
                codec,
                key: seq != 2,
                reference: (seq == 2).then_some(1),
                ..Default::default()
            };
            // 控制端已解密并去掉媒体包的四字节长度前缀。
            ui.packet(frame(&h.encode(), &[&[seq as u8]])[4..].to_vec())
                .unwrap();
            let (WsMessage::Binary(b), _) = rx.recv().await.unwrap().prepare().await.unwrap()
            else {
                panic!()
            };
            assert_eq!(&b[..4], &37u32.to_le_bytes());
            assert_eq!(&b[4..], &frame(&h.encode(), &[&[expected]])[4..]);
        }
    }

    #[tokio::test]
    async fn media_envelope_reuses_the_decrypted_buffer() {
        let (out, mut rx) = outbox(1, 1024);
        let link = Arc::new(LinkConfig::new("127.0.0.1:9", "", "test", "test").unwrap());
        let svc = Arc::new(ControllerService::start(
            link,
            Handle::current(),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            Identity::generate(),
        ));
        let ui = ConsoleUi {
            ch: 7,
            out,
            svc,
            sid: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            on_transfer_progress: None,
            active_transfer: Mutex::default(),
            video: None,
            local_decode: None,
            decoders: Mutex::default(),
            _guard: None,
        };
        let mut packet = Vec::with_capacity(3 + airhand_proto::handshake::SEAL_OVERHEAD);
        packet.extend_from_slice(&[1, 2, 3]);
        let ptr = packet.as_ptr();
        ui.packet(packet).unwrap();
        let WsMessage::Binary(bytes) = rx.recv().await.unwrap().message else {
            panic!()
        };
        assert_eq!(bytes.as_ref(), &[7, 0, 0, 0, 1, 2, 3]);
        assert_eq!(bytes.as_ptr(), ptr);
    }

    #[test]
    fn native_video_is_scoped_to_a_console_channel_and_generation() {
        let req: Request = serde_json::from_value(json!({
            "cmd": "videoLayout", "ch": 7, "generation": 3,
            "rect": { "x": 0, "y": 0.1, "w": 1, "h": 0.9 }
        }))
        .unwrap();
        assert!(matches!(
            req.call,
            Call::VideoLayout {
                ch: 7,
                generation: 3,
                rect: Some(_)
            }
        ));
        let stats = Out::NativeVideo {
            ch: 7,
            generation: 3,
            status: VideoStatus::Stats {
                decode_ms: 2.5,
                presented_fps: 119.0,
            },
        };
        assert_eq!(
            serde_json::to_value(stats).unwrap(),
            json!({
                "type": "nativeVideo", "ch": 7, "generation": 3,
                "status": { "state": "stats", "decodeMs": 2.5, "presentedFps": 119.0 }
            })
        );
    }

    #[tokio::test]
    async fn outbox_limits_bytes_and_releases_budget_on_drop() {
        let (out, mut rx) = outbox(8, 10);
        let six = || WsMessage::Binary(Bytes::from_static(b"123456"));
        out.push(six()).unwrap();
        assert!(out.push(six()).is_err());
        drop(rx.recv().await);
        out.push(six()).unwrap();
    }

    #[test]
    fn parse_requests() {
        let r: Request = serde_json::from_value(json!({
            "id": 7, "cmd": "connect", "code": "123 456", "ch": 3, "audio": true, "clipboard": true,
            "settings": { "fps": 60, "bitrateKbps": 8000, "maxShort": 1080, "adaptive": true, "codec": "av1" }
        }))
        .unwrap();
        assert_eq!(r.id, Some(7));
        let Call::Connect {
            code,
            ch,
            clipboard,
            opts,
        } = r.call
        else {
            panic!("{:?}", r.call)
        };
        assert_eq!((code.as_str(), ch, clipboard), ("123 456", 3, true));
        assert_eq!(
            (opts.resume, opts.host_key, opts.pairing),
            (None, None, None)
        );
        assert_eq!(
            opts.settings,
            QualitySettings {
                fps: 60,
                bitrate_kbps: 8000,
                max_short: 1080,
                adaptive: true,
                codec: Codec::AV1,
                draw_cursor: false,
                video_paused: false,
                riv_video_mask: 0,
            }
        );
        assert!(opts.audio);

        // 重连：带上凭证。和 Android 共用的连接选项样例（tests/protocol.json）
        let fixture: Value = serde_json::from_str(include_str!("../tests/protocol.json")).unwrap();
        let mut connect = fixture["connectOptions"].clone();
        connect["id"] = json!(8);
        connect["cmd"] = json!("connect");
        connect["code"] = json!("123456");
        connect["ch"] = json!(4);
        let r: Request = serde_json::from_value(connect).unwrap();
        let Call::Connect {
            opts, clipboard, ..
        } = r.call
        else {
            panic!("{:?}", r.call)
        };
        assert!(!clipboard);
        assert_eq!(
            opts,
            serde_json::from_value::<ConnectOptions>(fixture["connectOptions"].clone()).unwrap()
        );
        assert!(opts.resume.is_some() && opts.host_key.is_some() && opts.pairing.is_some());

        // 不带 id：不回复
        let r: Request = serde_json::from_value(json!({
            "cmd": "input", "sid": 1,
            "events": [{ "type": "mouseMove", "x": 0.5, "y": 0.25 }, { "type": "mouseDelta", "dx": -2, "dy": 3 }, { "type": "releaseAll" }]
        }))
        .unwrap();
        assert_eq!(r.id, None);
        let Call::Session(Command::Input { sid: 1, events }) = r.call else {
            panic!("{:?}", r.call)
        };
        assert_eq!(
            events,
            vec![
                InputEvent::MouseMove {
                    x: 0.5,
                    y: 0.25,
                    stream: 0
                },
                InputEvent::MouseDelta { dx: -2, dy: 3 },
                InputEvent::ReleaseAll
            ]
        );

        let r: Request = serde_json::from_str(r#"{"id":1,"cmd":"appInfo"}"#).unwrap();
        assert!(matches!(r.call, Call::AppInfo));
        let r: Request = serde_json::from_str(r#"{"cmd":"ack","sid":2,"seq":99}"#).unwrap();
        assert!(matches!(
            r.call,
            Call::Session(Command::Ack {
                sid: 2,
                seq: 99,
                stream: 0
            })
        ));
        let r: Request = serde_json::from_str(r#"{"id":4,"cmd":"ping"}"#).unwrap();
        assert!(matches!(r.call, Call::Ping));
        assert!(serde_json::from_str::<Request>(r#"{"id":1,"cmd":"nope"}"#).is_err());

        // 和 Android 共用的命令样例
        for c in fixture["commands"].as_array().unwrap() {
            let mut with_id = c.clone();
            with_id["id"] = json!(9);
            let r: Request = serde_json::from_value(with_id).unwrap_or_else(|e| panic!("{c}: {e}"));
            assert_eq!(r.id, Some(9));
            assert!(matches!(r.call, Call::Session(_)), "{c}");
        }

        // 文件管理器桌面本地控制台命令
        assert!(matches!(
            serde_json::from_str::<Request>(r#"{"id":10,"cmd":"fsListLocalRoots"}"#)
                .unwrap()
                .call,
            Call::FsListLocalRoots
        ));
        assert!(matches!(
            serde_json::from_str::<Request>(r#"{"id":11,"cmd":"fsListLocalDir","path":"C:\\Users","cursor":"1:512"}"#)
                .unwrap()
                .call,
            Call::FsListLocalDir { .. }
        ));
        assert!(matches!(
            serde_json::from_str::<Request>(r#"{"id":12,"cmd":"fsLocalMkdir","parent":"C:\\Users","name":"docs"}"#)
                .unwrap()
                .call,
            Call::FsLocalMkdir { .. }
        ));
        assert!(matches!(
            serde_json::from_str::<Request>(r#"{"id":13,"cmd":"fsLocalRename","path":"C:\\a.txt","newName":"b.txt"}"#)
                .unwrap()
                .call,
            Call::FsLocalRename { .. }
        ));
        assert!(matches!(
            serde_json::from_str::<Request>(r#"{"id":14,"cmd":"fsLocalDelete","paths":["C:\\b.txt"]}"#)
                .unwrap()
                .call,
            Call::FsLocalDelete { .. }
        ));
        assert!(matches!(
            serde_json::from_str::<Request>(r#"{"id":15,"cmd":"fsDownloadToLocal","sid":1,"clip":2,"destDir":"C:\\Downloads","conflict":"rename"}"#)
                .unwrap()
                .call,
            Call::FsDownloadToLocal { sid: 1, clip: 2, conflict: FsConflict::Rename, .. }
        ));
        assert!(matches!(
            serde_json::from_str::<Request>(r#"{"id":16,"cmd":"fsUploadFromLocal","sid":1,"destDir":"D:\\Upload","localPaths":["C:\\a.txt"],"conflict":"overwrite"}"#)
                .unwrap()
                .call,
            Call::FsUploadFromLocal { sid: 1, conflict: FsConflict::Overwrite, .. }
        ));
        assert!(matches!(
            serde_json::from_str::<Request>(r#"{"id":17,"cmd":"fsCancelJob","sid":1,"jobId":42}"#)
                .unwrap()
                .call,
            Call::FsCancelJob { sid: 1, job_id: 42 }
        ));
        assert!(matches!(
            serde_json::from_str::<Request>(r#"{"id":18,"cmd":"fsSetRateLimit","sid":1,"limit":"5m"}"#)
                .unwrap()
                .call,
            Call::FsSetRateLimit { sid: 1, limit: FileRateLimit::Limit5M }
        ));
    }

    /// 前端（client/src/lib/console.ts）依赖这个 JSON 形状
    #[test]
    fn output_shape() {
        let v = |o: &Out| serde_json::to_value(o).unwrap();
        assert_eq!(
            v(&Out::Reply {
                id: 1,
                ok: Some(Value::Null),
                err: None
            }),
            json!({ "type": "reply", "id": 1, "ok": null })
        );
        assert_eq!(
            v(&Out::Reply {
                id: 2,
                ok: None,
                err: Some(Problem::CodeNotFound)
            }),
            json!({ "type": "reply", "id": 2, "err": { "kind": "codeNotFound" } })
        );
        assert_eq!(
            v(&Out::Server {
                state: &ServerState::Connected
            }),
            json!({ "type": "server", "state": { "state": "connected" } })
        );
        assert_eq!(
            v(&Out::Event {
                ch: 3,
                event: &SessionEvent::Clipboard { text: "x".into() }
            }),
            json!({ "type": "event", "ch": 3, "event": { "type": "clipboard", "text": "x" } })
        );
        assert_eq!(
            v(&Out::HostOnline { code: 123_456 }),
            json!({ "type": "hostOnline", "code": 123_456 })
        );
        assert_eq!(
            v(&Out::LocalFsProgress {
                job_id: 7,
                sid: 2,
                direction: TransferDirection::Receive,
                file_name: "a.bin".into(),
                dest_dir: "C:\\Downloads".into(),
                done_files: 1,
                total_files: 3,
                done_bytes: 512,
                total_bytes: 1024,
                speed_bps: 2048,
                state: FsTransferState::Active,
                error: None,
                detail: None,
            }),
            json!({
                "type": "localFsProgress",
                "jobId": 7,
                "sid": 2,
                "direction": "receive",
                "fileName": "a.bin",
                "destDir": "C:\\Downloads",
                "doneFiles": 1,
                "totalFiles": 3,
                "doneBytes": 512,
                "totalBytes": 1024,
                "speedBps": 2048,
                "state": "active",
            })
        );
    }

    /// 内存里的 WebSocket：测试往 `tx` 里放控制台发的，从 `rx` 里取服务发的
    struct Pipe {
        rx: mpsc::UnboundedReceiver<WsMessage>,
        tx: mpsc::UnboundedSender<WsMessage>,
    }

    impl Stream for Pipe {
        type Item = Result<WsMessage, Infallible>;
        fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            self.rx.poll_recv(cx).map(|m| m.map(Ok))
        }
    }

    impl Sink<WsMessage> for Pipe {
        type Error = Infallible;
        fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
            Poll::Ready(Ok(()))
        }
        fn start_send(self: Pin<&mut Self>, m: WsMessage) -> Result<(), Infallible> {
            let _ = self.tx.send(m);
            Ok(())
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
            Poll::Ready(Ok(()))
        }
        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
            Poll::Ready(Ok(()))
        }
    }

    /// 一条连接从头到尾：先告诉控制台服务器的状态，命令按顺序回复，坏消息能认出 id 的也回复，关闭时 serve 返回
    #[tokio::test]
    async fn serves_a_console() {
        let (to_console, mut from_service) = mpsc::unbounded_channel();
        let (to_service, from_console) = mpsc::unbounded_channel();
        let pipe = Pipe {
            rx: from_console,
            tx: to_console,
        };
        // 连不上的服务器：只会一直重试，不影响命令
        let link = Arc::new(LinkConfig::new("127.0.0.1:9", "", "test", "test").unwrap());
        let setup = Setup {
            link,
            identity: Identity::generate(),
            info: json!({ "version": "1" }),
            report: None,
            clipboard: None,
            session: None,
            on_transfer_progress: None,
            local_fs: None,
            video: None,
            local_decode: None,
        };
        let served = tokio::spawn(serve(pipe, setup));
        let mut next = async || match from_service.recv().await.unwrap() {
            WsMessage::Text(t) => serde_json::from_str::<Value>(&t).unwrap(),
            m => panic!("{m:?}"),
        };
        assert_eq!(
            next().await,
            json!({ "type": "server", "state": { "state": "connecting" } })
        );
        for m in [
            r#"{"id":1,"cmd":"appInfo"}"#,
            r#"{"id":2,"cmd":"ping"}"#,
            r#"{"id":3,"cmd":"keyframe","sid":9}"#,
            r#"{"id":4,"cmd":"nope"}"#,
            r#"{"cmd":"input","sid":9,"events":[]}"#,
            r#"{"id":5,"cmd":"ping"}"#,
        ] {
            to_service.send(WsMessage::Text(m.into())).unwrap();
        }
        to_service
            .send(WsMessage::Binary(Bytes::from_static(&[
                1, 9, 0, 0, 0, 1, 0, 0, 0,
            ])))
            .unwrap();
        let mut replies = Vec::new();
        while replies.len() < 5 {
            let m = next().await;
            if m["type"] == "reply" {
                replies.push(m);
            }
        }
        assert_eq!(
            replies[0],
            json!({ "type": "reply", "id": 1, "ok": { "version": "1" } })
        );
        assert_eq!(replies[1], json!({ "type": "reply", "id": 2, "ok": null }));
        assert_eq!(
            replies[2],
            json!({ "type": "reply", "id": 3, "err": { "kind": "noSession" } })
        );
        assert_eq!(
            (&replies[3]["id"], &replies[3]["err"]["kind"]),
            (&json!(4), &json!("failed"))
        );
        // 不带 id 的输入没有回复
        assert_eq!(replies[4], json!({ "type": "reply", "id": 5, "ok": null }));
        to_service.send(WsMessage::Close).unwrap();
        served.await.unwrap().unwrap();
    }

    /// [`Setup::session`]：每次 `connect` 拿一个，连不上时（这里：还没连上服务器）马上放开
    #[tokio::test]
    async fn session_guards_follow_connections() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static HELD: AtomicUsize = AtomicUsize::new(0);
        static MADE: AtomicUsize = AtomicUsize::new(0);
        struct Held;
        impl Drop for Held {
            fn drop(&mut self) {
                HELD.fetch_sub(1, Ordering::SeqCst);
            }
        }
        fn guard() -> SessionGuard {
            MADE.fetch_add(1, Ordering::SeqCst);
            HELD.fetch_add(1, Ordering::SeqCst);
            Box::new(Held)
        }

        let (to_console, mut from_service) = mpsc::unbounded_channel();
        let (to_service, from_console) = mpsc::unbounded_channel();
        let pipe = Pipe {
            rx: from_console,
            tx: to_console,
        };
        let link = Arc::new(LinkConfig::new("127.0.0.1:9", "", "test", "test").unwrap());
        let setup = Setup {
            link,
            identity: Identity::generate(),
            info: json!({}),
            report: None,
            clipboard: None,
            session: Some(guard),
            on_transfer_progress: None,
            local_fs: None,
            video: None,
            local_decode: None,
        };
        let served = tokio::spawn(serve(pipe, setup));
        to_service
            .send(WsMessage::Text(
                r#"{"id":1,"cmd":"connect","code":"123456","ch":1}"#.into(),
            ))
            .unwrap();
        let reply = loop {
            let WsMessage::Text(t) = from_service.recv().await.unwrap() else {
                continue;
            };
            let m: Value = serde_json::from_str(&t).unwrap();
            if m["type"] == "reply" {
                break m;
            }
        };
        assert_eq!(reply["err"]["kind"], json!("notConnected"));
        assert_eq!(MADE.load(Ordering::SeqCst), 1);
        assert_eq!(HELD.load(Ordering::SeqCst), 0);
        to_service.send(WsMessage::Close).unwrap();
        served.await.unwrap().unwrap();
    }
}
