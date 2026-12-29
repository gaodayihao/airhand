//! 控制端服务：维护与服务器的连接（自动重连），管理多个并发会话。
//!
//! 与界面无关。三种界面（桌面版的 WebView、网页控制台的浏览器、Android）用同一套接口：
//!
//! * 界面 → 服务：[`ControllerService::connect`] 开始会话（[`ConnectOptions`]），之后都是 [`Command`]（JSON 形状三边一样）；
//! * 服务 → 界面：会话的画面、光标、声音是媒体包（[`airhand_proto::media`]，原样转交），
//!   其它是 [`SessionEvent`]（JSON），都交给 [`SessionUi`]。
//!
//! 界面的 JSON 全都是 camelCase：字段名、枚举值（`"h264"`、`"android"`、`"quickSettings"`）、
//! 带字段的枚举用一个字段标明是哪一种（命令 `cmd`、事件和输入 `type`、问题和提示 `kind`）。
//! 样例见 `crates/airhand-link/tests/protocol.json`，三种界面的测试都读它。
//!
//! 界面和本服务可以在同一台电脑上（桌面版、Android），也可以是经网络连过来的浏览器（网页版），
//! 区别见 [`Frontend`]。
//!
//! # 被控端掉线后的重连
//!
//! 会话断了由控制台决定是否重连（再调用一次 [`ControllerService::connect`]）。连上时得到的重连凭证
//!（[`SessionInfo::resume`]，见 `airhand_proto::signal` 模块说明）由控制台保管，重连时带上：
//! 这样的重连不会被服务器当成猜码而限速。被控端不在线时 `connect` 返回 [`Problem::HostOffline`]，
//! 被控端重新上线时服务器通知，本服务调用 [`HostOnline`]，控制台这时再连一次即可，等待期间不需要反复尝试。
//! 与服务器的连接断过之后服务器不再记得谁在等谁，控制台在重新连上服务器时再连一次（还不在线的话会重新登记）。
//!
//! 凭证作废了（被控端的用户断开过所有控制端，或者换了控制码）时 `connect` 返回 [`Problem::Kicked`]：
//! 自动重连就此停下；用户自己要连的（例如从"我的设备"打开）就不带凭证再连一次。
//!
//! # 端到端加密
//!
//! `connect` 发起会话时就带着握手的第一条消息（[`crate::secure::initiate`]，协议见 `airhand_proto::handshake`），
//! 服务器批准之后在控制通道上做完（[`establish`]），之后每条通道的每一帧都是密文。本机的身份（[`Identity`]）由平台保存，
//! 启动服务时给进来；被控端的公钥由界面保管（"我的设备"，和重连凭证一样，见 [`ConnectOptions::host_key`]）：
//!
//! * 第一次连（界面没有它的公钥）：记下对方的公钥（[`SessionInfo::host_key`]），界面保存下来；
//! * 之后只认它：对不上返回 [`Problem::HostKeyChanged`]，不自动重连，由用户决定要不要相信新的身份
//!   （不带公钥再连一次）；
//! * 被控端要求配对时返回 [`Problem::PairingRequired`]：界面请用户输入对方托盘里的配对码，带着它再连一次
//!   （[`ConnectOptions::pairing`]）。配对之后被控端记住本机，以后不用再输；
//! * [`SessionInfo::safety`] 是安全码：被控端显示的是同一个，第一次连接时两边的人可以对一下。
//!
//! # 通道和数据报
//!
//! 一条服务器连接上可能有好几个会话：连接的 [`Router`] 按会话 ID 把被控端的通道（单向流）和数据报
//! （声音、控制数据报）交给对应的会话（见 [`crate::lanes`]），会话的 [`HostReceiver`] 把它们解密、交出来。
//!
//! # 直连
//!
//! 会话开始之后被控端发来候选地址，控制端从连服务器的那个 endpoint 连过去（见 [`crate::direct`]）。
//! 直连接上不等于媒体走直连；只有被控端把画面、声音换过去时 [`SessionEvent::Stats`] 的 `direct` 才是 true。
//!
//! # 麦克风
//!
//! 被控端用 [`SessionEvent::Mic`] 说明它能不能接麦克风。
//! 界面打开麦克风（[`Command::Mic`]）之后自己采集、编码，把打好的声音包交给 [`ControllerService::mic`]：
//! 这里带上之前几包的副本、加密，发成声音数据报（走画面来的那条路）。界面不知道有冗余、有几条路。
//!
//! # 手柄
//!
//! 被控端用 [`SessionEvent::Gamepad`] 说明它能不能接手柄（见 `airhand_proto::session` 的"手柄"），能接时界面把本机
//! 手柄的状态当作输入发过去（`{"type":"gamepad","pad":0,...}`、拔掉时 `gamepadRemoved`，和键盘鼠标在同一个
//! [`Command::Input`] 里），游戏让手柄震动时收到 [`SessionEvent::Rumble`]。同一个手柄只有摇杆、扳机变了的相邻几个状态
//! 在排队时合并；不在原位的手柄每隔一会儿再发一次，丢掉排着的输入时补上每个手柄现在的样子：被控端放回原位之后
//! 按着不动的不会一直是松开的（见 [`queue`]）。
//!
//! # 防窥模式
//!
//! 被控端用 [`SessionEvent::Privacy`] 说明它能不能开、开着没有（见 `airhand_proto::session` 的"防窥模式"），
//! 界面用 [`Command::Privacy`] 切换模式与预设。断线重连时界面在连接选项里带上它（[`ConnectOptions::privacy_mode`]）：
//! 被控端一开始就保持着，本机屏幕不会在重连的间隙露出来。
//!
//! # 远程终端
//!
//! 连接选项里带上 [`ConnectOptions::terminal`] 是终端会话（见 `airhand_proto::terminal`）：对方不传画面，界面用
//! [`Command::TerminalOpen`] 开终端，输入是 [`Command::TerminalInput`]，输出是 [`SessionEvent::TerminalOutput`]（解好的文字）。
//! 界面显示了多少就用 [`Command::TerminalAck`] 确认多少：对方发出去、没确认的输出有上限，界面处理不过来时不会在中间越积越多。
//! 会话断了照常重连，带着 [`SessionEvent::TerminalOpened`] 给的 `token` 和收到了哪里再开，就接回原来的终端。

mod cursor;
pub(crate) mod link;
mod queue;
mod receiver;
mod session;

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::direct;
use crate::files::{Files, Provider, RemoteOffer};
use crate::lanes::Router;
use crate::secure::{self, Identity, InitiatorParams};
use crate::tasks::OwnedTask;
use crate::wire::{read_msg, write_msg};
use airhand_proto::files::FileMsg;
use airhand_proto::framing;
use airhand_proto::handshake::{
    ControllerIntro, DeviceAction, ExtensionPosition, PublicKey, SEAL_OVERHEAD, SessionMode,
};
use airhand_proto::media;
use airhand_proto::session::{
    Annotation, ControllerMsg, DeviceActionStatus, HostMsg, InputEvent, MAX_CLIPBOARD_TEXT,
    PathMode, PrivacyMode, QualitySettings, StreamView, VirtualDisplaySettings, VirtualMonitor,
    sanitize_privacy_preset,
};
use airhand_proto::signal::{
    ClientMsg, PresenceTarget, PresenceUpdate, ResumeToken, ServerMsg, SessionGrant,
    connect_outcome,
};
use airhand_proto::terminal::{MAX_INPUT, Resume, TermRequest, TermSize};
use airhand_proto::{MAX_SIGNAL_MSG, Role};
use anyhow::{Result, anyhow};
use bytes::Bytes;
use quinn::{Connection, Endpoint};
use serde::{Deserialize, Serialize};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use tokio::task::{AbortHandle, JoinHandle};
use tracing::{debug, info, warn};

use crate::net::{self, LinkConfig, Reconnect, Report};
use crate::{Problem, ServerState};
pub use link::{Established, establish};
pub use receiver::{FromHost, HostReceiver};
pub use session::{AvailableTerminal, NoticeView, SessionEvent, SessionUi, UiClosed};

/// 桌面版检查本机剪贴板变化的间隔
pub const CLIPBOARD_POLL: Duration = Duration::from_millis(300);

/// 大块通道（剪贴板）最多排着这么多条：网络慢的时候再复制，丢掉的是这一次（之前排着的发完了就轮到下一次）
const BULK_QUEUE: usize = 4;
/// 麦克风的声音包最多排着这么多个没发出去（约 320 ms），再多就丢：本来就是数据报
const MIC_QUEUE: usize = 16;
/// 本机刚公告了文件时，输入最多扣住这么久等被控端放好（见 [`ControllerService::command`] 的输入）
const HOLD_INPUT: Duration = Duration::from_secs(1);

/// 发给被控端的文件消息（见 [`crate::files::Peer`]）：控制通道上的经命令队列，大块通道上的（公告、列表）经大块通道。
/// 会话结束时（[`Files::close`]）放开它们
struct ControllerPeer(Mutex<Option<(queue::Sender, mpsc::Sender<Bytes>)>>);

impl crate::files::Peer for ControllerPeer {
    fn send(&self, msg: FileMsg) -> bool {
        let Some((tx, bulk)) = self.0.lock().unwrap().clone() else {
            return false;
        };
        let msg = ControllerMsg::Files(Some(msg));
        match msg.lane() {
            airhand_proto::SessionLane::Bulk => {
                let b = framing::encode_with_spare(&msg, SEAL_OVERHEAD);
                b.len() <= airhand_proto::MAX_BULK_MSG && bulk.try_send(Bytes::from(b)).is_ok()
            }
            _ => tx.send(msg).is_ok(),
        }
    }

    fn close(&self) {
        self.0.lock().unwrap().take();
    }
}

/// 本机剪贴板里有了什么（[`ClipboardSync::poll`]）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Clip {
    Text(String),
    /// 图片本身：多个会话共用一次后台 PNG 编码与像素哈希（哈希只用来抑制本机回声，不发给对方）。
    Image {
        png: Bytes,
        pixel_hash: u64,
    },
    /// 复制了文件（用户选中的那几个路径，见 [`crate::files`]）
    Files(Vec<std::path::PathBuf>),
}

/// 本机剪贴板的双向同步（桌面版；实现见客户端的 `clipboard.rs`）。
pub trait ClipboardSync: Send + 'static {
    /// 切换观看权限时丢掉上一次同步状态，恢复后只转发新复制的内容。
    fn reset(&mut self);
    /// 每隔 [`CLIPBOARD_POLL`] 调用一次，只取已完成的读取结果；不得执行或等待系统剪贴板 IO。
    fn poll(&mut self) -> Option<Clip>;
    /// 写入被控端复制的文本
    fn apply(&self, text: String);
    /// 被控端复制了文件：放进本机剪贴板，本机有程序粘贴时才去取（见 [`crate::files`]）。放好了（放不了也要）调用
    /// [`RemoteOffer::ready`]。默认：这个平台放不了
    fn apply_files(&self, offer: RemoteOffer) {
        offer.ready();
    }
}

/// 控制台在哪里。
pub enum Frontend {
    /// 桌面控制台：本服务同步这台电脑的剪贴板
    Desktop {
        clipboard: Box<dyn ClipboardSync>,
        /// 是否同步剪贴板（之后可用 [`Command::ClipboardSync`] 切换）
        sync: bool,
    },
    /// 剪贴板由界面自己同步（网页控制台的浏览器、Android）：被控端复制的文本作为
    /// [`SessionEvent::Clipboard`] 交给界面，界面复制的文本用 [`Command::Clipboard`] 发给被控端。
    ///
    /// 不管哪种界面，画面都由界面在最后一段（IPC / 网络）之后确认（[`Command::Ack`]），
    /// 被控端的在途帧控制因此把这一段也算进去，这段慢的时候画面不会在中间越积越多。
    Browser,
}

/// 服务器通知：控制码为 `code` 的被控端重新上线了，在等它的会话（[`Problem::HostOffline`]）现在重连
pub type HostOnline = Arc<dyn Fn(u32) + Send + Sync>;

/// 服务器推送：已订阅设备的实时在线状态变更
pub type PresenceHandler = Arc<dyn Fn(Vec<PresenceUpdate>) + Send + Sync>;

/// 界面对一个会话的操作。JSON：`{"cmd": "input", "sid": 1, "events": [{"type": "releaseAll"}]}`，三种界面一样
/// （桌面版和网页版经 WebSocket，见 [`crate::console`]；Android 经 JNI）。
#[derive(Clone, PartialEq, Deserialize)]
#[serde(tag = "cmd", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Command {
    /// 输入事件（同一批里相邻的鼠标移动会合并）
    Input {
        sid: u32,
        events: Vec<InputEvent>,
    },
    Settings {
        sid: u32,
        settings: QualitySettings,
    },
    /// 请被控端马上给第 `stream` 路画面编一个关键帧（解码器出错、刚切回这个会话）
    Keyframe {
        sid: u32,
        #[serde(default)]
        stream: u8,
    },
    /// 应用会话：选择一个窗口、停止采集并刷新列表，或调整已选窗口的大小。
    Application {
        sid: u32,
        window: Option<u32>,
        size: Option<[u32; 2]>,
    },
    /// 只看被控端的第 `index` 个显示器（这一路画面的大小只看画质设置）
    Display {
        sid: u32,
        index: u8,
    },
    /// 看被控端的哪几个显示器：第 `i` 项是第 `i` 路画面，带着它按显示的大小要的短边上限
    /// （见 `airhand_proto::session` 的"多屏"）
    View {
        sid: u32,
        streams: Vec<StreamView>,
    },
    /// 开启 / 关闭被控端的声音
    Audio {
        sid: u32,
        enabled: bool,
    },
    /// 切换仅观看模式（true 进入仅观看，false 请求恢复控制）
    ViewOnly {
        sid: u32,
        on: bool,
    },
    /// 打开 / 关闭本机的麦克风（见模块说明的"麦克风"）：打开之后界面把声音包交给 [`ControllerService::mic`]。
    /// 被控端不支持时什么也不做
    Mic {
        sid: u32,
        enabled: bool,
    },
    Annotate {
        sid: u32,
        generation: u32,
        action: Annotation,
    },
    Camera {
        sid: u32,
        generation: u32,
    },
    /// 设置被控端的防窥模式与隐私屏保预设（见模块说明的"防窥模式"）。被控端不支持时什么也不做
    Privacy {
        sid: u32,
        mode: PrivacyMode,
        #[serde(default)]
        preset: String,
    },
    /// 兼容旧控制台的桌面内开关。独立扩展屏用 [`ConnectOptions::extension`]。
    Extend {
        sid: u32,
        on: bool,
    },
    OrientExtension {
        sid: u32,
        landscape: bool,
    },
    PositionExtension {
        sid: u32,
        position: ExtensionPosition,
    },
    VirtualDisplay {
        sid: u32,
        settings: VirtualDisplaySettings,
    },
    VirtualLayout {
        sid: u32,
        monitors: Vec<VirtualMonitor>,
    },
    /// 把界面复制的文本发给被控端（网页版、Android：剪贴板由界面自己读）。走大块通道，网络慢、
    /// 前面还排着好几次没发完时丢掉这一次
    Clipboard {
        sid: u32,
        text: String,
    },
    /// 打开 / 关闭剪贴板同步（桌面版：由本服务同步这台电脑的剪贴板）
    ClipboardSync {
        sid: u32,
        enabled: bool,
    },
    /// 界面这边的剪贴板换成了文字以外的东西、清空了（网页版、Android：界面自己读剪贴板）：之前公告的文件不再是最新的
    /// （公告文件见 [`ControllerService::offer_files`]）
    ClipboardCleared {
        sid: u32,
    },
    /// 界面收到了第 `stream` 路画面的第 `seq` 帧（累积确认），见 [`SessionUi::packet`]
    Ack {
        sid: u32,
        seq: u32,
        #[serde(default)]
        stream: u8,
    },
    /// 断开会话（先松开所有按着的键）
    Disconnect {
        sid: u32,
    },
    /// 远程终端（见模块说明的"远程终端"）：开第 `term` 个终端（编号由界面分配，一个会话里不重复；不叫 `id`：
    /// 控制台的命令里 `id` 是请求的编号）。带着 `resume` 是接回断线前的那个
    TerminalOpen {
        sid: u32,
        term: u32,
        size: TermSize,
        #[serde(default)]
        resume: Option<TerminalResume>,
    },
    /// 终端的输入（键盘、粘贴），长的分几条发（最多 [`MAX_TERMINAL_INPUT`] 字节）
    TerminalInput {
        sid: u32,
        term: u32,
        data: String,
    },
    /// 终端的大小变了
    TerminalResize {
        sid: u32,
        term: u32,
        size: TermSize,
    },
    /// 界面显示了到 `offset` 为止的输出（累积：`TerminalOpened` 的 `offset` 加上之后每条输出的 `bytes`）
    TerminalAck {
        sid: u32,
        term: u32,
        offset: u64,
    },
    /// 关掉终端（结束里面的程序）
    TerminalClose {
        sid: u32,
        term: u32,
    },
    /// 锁屏一键登录：向被控端发送密码并在安全桌面上注入
    Unlock {
        sid: u32,
        password: String,
    },
    /// 下发安全配置（自动静音 / 断开恢复音量 / 结束锁屏）
    SecurityConfig {
        sid: u32,
        host_mute: bool,
        restore_audio_on_end: bool,
        lock_on_end: bool,
    },
    /// 独立文件管理器操作（列目录 / 新建 / 重命名 / 删除 / 准备上传下载 / 取消 / 限速）
    FileManager {
        sid: u32,
        req: airhand_proto::fs::FsRequest,
    },
    /// 切换媒体连接路径偏好（自动 / 优先锁定直连 / 强制中继）
    PathMode { sid: u32, mode: PathMode },
}

impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Input { sid, events } => f
                .debug_struct("Input")
                .field("sid", sid)
                .field("events", events)
                .finish(),
            Self::Settings { sid, settings } => f
                .debug_struct("Settings")
                .field("sid", sid)
                .field("settings", settings)
                .finish(),
            Self::Keyframe { sid, stream } => f
                .debug_struct("Keyframe")
                .field("sid", sid)
                .field("stream", stream)
                .finish(),
            Self::Display { sid, index } => f
                .debug_struct("Display")
                .field("sid", sid)
                .field("index", index)
                .finish(),
            Self::View { sid, streams } => f
                .debug_struct("View")
                .field("sid", sid)
                .field("streams", streams)
                .finish(),
            Self::Application { sid, window, size } => f
                .debug_struct("Application")
                .field("sid", sid)
                .field("window", window)
                .field("size", size)
                .finish(),
            Self::Audio { sid, enabled } => f
                .debug_struct("Audio")
                .field("sid", sid)
                .field("enabled", enabled)
                .finish(),
            Self::ViewOnly { sid, on } => f
                .debug_struct("ViewOnly")
                .field("sid", sid)
                .field("on", on)
                .finish(),
            Self::Mic { sid, enabled } => f
                .debug_struct("Mic")
                .field("sid", sid)
                .field("enabled", enabled)
                .finish(),
            Self::Privacy { sid, mode, preset } => f
                .debug_struct("Privacy")
                .field("sid", sid)
                .field("mode", mode)
                .field("preset", preset)
                .finish(),
            Self::Extend { sid, on } => f
                .debug_struct("Extend")
                .field("sid", sid)
                .field("on", on)
                .finish(),
            Self::OrientExtension { sid, landscape } => f
                .debug_struct("OrientExtension")
                .field("sid", sid)
                .field("landscape", landscape)
                .finish(),
            Self::PositionExtension { sid, position } => f
                .debug_struct("PositionExtension")
                .field("sid", sid)
                .field("position", position)
                .finish(),
            Self::VirtualDisplay { sid, settings } => f
                .debug_struct("VirtualDisplay")
                .field("sid", sid)
                .field("settings", settings)
                .finish(),
            Self::VirtualLayout { sid, monitors } => f
                .debug_struct("VirtualLayout")
                .field("sid", sid)
                .field("monitors", monitors)
                .finish(),
            Self::Clipboard { sid, text } => f
                .debug_struct("Clipboard")
                .field("sid", sid)
                .field("text", text)
                .finish(),
            Self::ClipboardSync { sid, enabled } => f
                .debug_struct("ClipboardSync")
                .field("sid", sid)
                .field("enabled", enabled)
                .finish(),
            Self::ClipboardCleared { sid } => {
                f.debug_struct("ClipboardCleared").field("sid", sid).finish()
            }
            Self::Ack { sid, seq, stream } => f
                .debug_struct("Ack")
                .field("sid", sid)
                .field("seq", seq)
                .field("stream", stream)
                .finish(),
            Self::Disconnect { sid } => f.debug_struct("Disconnect").field("sid", sid).finish(),
            Self::TerminalOpen {
                sid,
                term,
                size,
                resume,
            } => f
                .debug_struct("TerminalOpen")
                .field("sid", sid)
                .field("term", term)
                .field("size", size)
                .field("resume", resume)
                .finish(),
            Self::TerminalInput { sid, term, data } => f
                .debug_struct("TerminalInput")
                .field("sid", sid)
                .field("term", term)
                .field("data", data)
                .finish(),
            Self::TerminalResize { sid, term, size } => f
                .debug_struct("TerminalResize")
                .field("sid", sid)
                .field("term", term)
                .field("size", size)
                .finish(),
            Self::TerminalAck { sid, term, offset } => f
                .debug_struct("TerminalAck")
                .field("sid", sid)
                .field("term", term)
                .field("offset", offset)
                .finish(),
            Self::TerminalClose { sid, term } => f
                .debug_struct("TerminalClose")
                .field("sid", sid)
                .field("term", term)
                .finish(),
            Self::Unlock { sid, .. } => f
                .debug_struct("Unlock")
                .field("sid", sid)
                .field("password", &"<redacted>")
                .finish(),
            Self::SecurityConfig {
                sid,
                host_mute,
                restore_audio_on_end,
                lock_on_end,
            } => f
                .debug_struct("SecurityConfig")
                .field("sid", sid)
                .field("host_mute", host_mute)
                .field("restore_audio_on_end", restore_audio_on_end)
                .field("lock_on_end", lock_on_end)
                .finish(),
            Self::FileManager { sid, req } => f
                .debug_struct("FileManager")
                .field("sid", sid)
                .field("req", req)
                .finish(),
            Self::PathMode { sid, mode } => f
                .debug_struct("PathMode")
                .field("sid", sid)
                .field("mode", mode)
                .finish(),
            Self::Annotate {
                sid,
                generation,
                action,
            } => f
                .debug_struct("Annotate")
                .field("sid", sid)
                .field("generation", generation)
                .field("action", action)
                .finish(),
            Self::Camera { sid, generation } => f
                .debug_struct("Camera")
                .field("sid", sid)
                .field("generation", generation)
                .finish(),
        }
    }
}

/// 接回断线前的终端（[`Command::TerminalOpen`]）：`token` 是 [`SessionEvent::TerminalOpened`] 给的，
/// `offset` 是界面收到了哪里
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalResume {
    pub token: String,
    pub offset: u64,
}

/// 一次 [`Command::TerminalInput`] 最多这么多字节（粘贴太大的不发）
pub const MAX_TERMINAL_INPUT: usize = 1 << 20;

impl Command {
    /// 这个命令针对的会话
    pub fn sid(&self) -> u32 {
        match self {
            Command::Input { sid, .. }
            | Command::Settings { sid, .. }
            | Command::Keyframe { sid, .. }
            | Command::Display { sid, .. }
            | Command::Application { sid, .. }
            | Command::View { sid, .. }
            | Command::Audio { sid, .. }
            | Command::ViewOnly { sid, .. }
            | Command::Mic { sid, .. }
            | Command::Annotate { sid, .. }
            | Command::Camera { sid, .. }
            | Command::Privacy { sid, .. }
            | Command::Extend { sid, .. }
            | Command::OrientExtension { sid, .. }
            | Command::PositionExtension { sid, .. }
            | Command::VirtualDisplay { sid, .. }
            | Command::VirtualLayout { sid, .. }
            | Command::Clipboard { sid, .. }
            | Command::ClipboardSync { sid, .. }
            | Command::ClipboardCleared { sid }
            | Command::Ack { sid, .. }
            | Command::Disconnect { sid }
            | Command::TerminalOpen { sid, .. }
            | Command::TerminalInput { sid, .. }
            | Command::TerminalResize { sid, .. }
            | Command::TerminalAck { sid, .. }
            | Command::TerminalClose { sid, .. }
            | Command::Unlock { sid, .. }
            | Command::SecurityConfig { sid, .. }
            | Command::FileManager { sid, .. }
            | Command::PathMode { sid, .. } => *sid,
        }
    }
}

type Pending = Arc<Mutex<HashMap<u32, oneshot::Sender<Result<SessionGrant, Problem>>>>>;

/// 怎样连这台被控端（除了控制码），开始时的画质和声音。界面保管这些，下次连时带上。
///
/// JSON 是 camelCase，三种界面一样：`connect` 命令是它的字段加上 `code`（和各自的通道需要的，例如网页版的 `ch`）
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectOptions {
    /// 重连凭证：之前连上这个控制码时得到的（[`SessionInfo::resume`]），第一次连接时为 `None`
    #[serde(default)]
    pub resume: Option<ResumeToken>,
    /// 之前记下的被控端公钥（[`SessionInfo::host_key`]，64 位十六进制）：只认它（见模块说明的"端到端加密"）
    #[serde(default)]
    pub host_key: Option<String>,
    /// 配对码（被控端要求配对时用户输入的，6 位数字）
    #[serde(default)]
    pub pairing: Option<String>,
    /// 开始时的画质：在端到端握手里交给被控端，它一开始就按这个建编码器
    #[serde(default)]
    pub settings: QualitySettings,
    /// 开始时要不要声音（同上）
    #[serde(default)]
    pub audio: bool,
    /// 开始时看哪几个显示器（同上，见 [`Command::View`]）；空的是只看主显示器
    #[serde(default)]
    pub view: Vec<StreamView>,
    /// 开始时目标防窥模式（见模块说明的"防窥模式"）：重连或自动开启时带上界面现在的模式
    #[serde(default)]
    pub privacy_mode: PrivacyMode,
    /// 开始时隐私屏保预设 ID（空字符串回退 `"black"`）
    #[serde(default)]
    pub privacy_preset: String,
    /// 开始时是否自动静音被控端
    #[serde(default)]
    pub host_mute: bool,
    /// 远程结束后是否恢复被控端音量
    #[serde(default)]
    pub restore_audio_on_end: bool,
    /// 远程结束后是否锁屏
    #[serde(default)]
    pub lock_on_end: bool,
    /// 终端会话（见模块说明的"远程终端"）：不要画面和声音，只开终端
    #[serde(default)]
    pub terminal: bool,
    /// 无画面独立文件传输会话（见 `airhand_proto::fs`）：不采屏、不采音、不开隐私屏
    #[serde(default)]
    pub file_transfer: bool,
    #[serde(default)]
    pub application: bool,
    /// 以仅观看开始桌面会话。
    #[serde(default)]
    pub view_only: bool,
    /// 独立扩展屏会话；首次连接和重连都在握手中传入像素尺寸。
    #[serde(default)]
    pub extension: Option<airhand_proto::handshake::ExtensionResolution>,
    /// 连接路径偏好（自动 / 优先锁定直连 / 强制中继）
    #[serde(default)]
    pub path_mode: PathMode,
    #[serde(default)]
    pub extension_position: Option<ExtensionPosition>,
}

#[derive(Clone)]
struct Live {
    conn: Connection,
    /// 连服务器的 endpoint：直连也从它发起（同一个 socket，见 [`crate::direct`]）
    endpoint: Endpoint,
    punch: direct::Punch,
    /// 被控端的通道、数据报按会话交给会话
    router: Arc<Router>,
    tx: mpsc::Sender<ClientMsg>,
    pending: Pending,
    /// 一次粘贴经中转最多传多少（服务器在版本握手里说的，见 `airhand_proto::files`）
    file_limit: Option<u64>,
}

struct SessionHandle {
    tx: queue::Sender,
    terminal: bool,
    /// 大块通道（剪贴板）：编码好的消息
    bulk: mpsc::Sender<Bytes>,
    task: AbortHandle,
    /// 桌面版：是否同步剪贴板
    clipboard: Option<Arc<AtomicBool>>,
    /// 每一路画面的帧什么时候到的：确认时带上（见 [`session::Arrivals`]）
    arrivals: Arc<Mutex<Vec<session::Arrivals>>>,
    /// 画面确认（控制数据报）
    feedback: Arc<session::Feedback>,
    mic: Mic,
    camera: crate::camera::Feed,
    files: Files,
    /// 本机刚公告了文件、对方还没放好时扣住的输入（见 [`ControllerService::command`] 的输入）
    held: Arc<Mutex<Option<VecDeque<ControllerMsg>>>>,
    /// 被控端剪贴板里最新的文件（网页版、Android 从这里取，见 [`ControllerService::remote_files`]）
    remote: Arc<Mutex<Option<RemoteOffer>>>,
    /// 控制端活跃状态观测（供 `FilePacer` 在控屏上传时自动让路）
    activity: Arc<session::ControllerActivity>,
    /// 本会话的连接路径偏好与直连诊断状态（供会话内切换时同步更新）
    path_mode: tokio::sync::watch::Sender<PathMode>,
    diagnostics: direct::controller::Diagnostics,
}

/// 一个会话的麦克风
struct Mic {
    tx: mpsc::Sender<Bytes>,
    /// 界面打开了麦克风（[`Command::Mic`]）：关着的时候交过来的包不发
    on: AtomicBool,
}

struct Inner {
    cfg: Arc<LinkConfig>,
    /// 本机的身份（端到端握手里的静态密钥）：被控端据此认出配对过的控制端
    identity: Identity,
    rt: Handle,
    live: Mutex<Option<Live>>,
    sessions: Mutex<HashMap<u32, SessionHandle>>,
    next_req: AtomicU32,
    next_sid: AtomicU32,
    host_online: HostOnline,
    presence_handler: Mutex<Option<PresenceHandler>>,
    watched_presence: Mutex<Vec<PresenceTarget>>,
}

/// Parse once at the service boundary; never try the other transport on
/// failure. In particular a malformed control code cannot cause a LAN dial.
#[derive(Clone, Copy)]
enum Target {
    Relay(u32),
    Lan(SocketAddr),
}

impl Target {
    fn parse(text: &str, lan: bool) -> Result<Self, Problem> {
        if lan {
            crate::lan::parse_address(text)
                .map(Self::Lan)
                .map_err(Problem::failed)
        } else {
            airhand_proto::parse_code(text)
                .map(Self::Relay)
                .ok_or(Problem::InvalidCode)
        }
    }
}

struct Opened {
    link: Established,
    code: String,
    session_id: u64,
    host_name: String,
    host_os: String,
    resume: Option<ResumeToken>,
    file_limit: Option<u64>,
    relay: Option<(Live, SocketAddr)>,
}

pub struct ControllerService {
    inner: Arc<Inner>,
    task: Option<JoinHandle<()>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub sid: u32,
    pub code: String,
    pub host_name: String,
    pub host_os: String,
    /// 重连凭证：中转会话断了之后重连时交给 [`ControllerService::connect`]；LAN 按公钥重连为 `None`
    pub resume: Option<ResumeToken>,
    /// 被控端的公钥（64 位十六进制）：界面保存下来，之后连它时带上（[`ConnectOptions::host_key`]）
    pub host_key: String,
    /// 安全码（见模块说明的"端到端加密"）
    pub safety: String,
}

impl ControllerService {
    /// 在 `rt` 上启动服务：连接服务器并在掉线后自动重连，连接状态的变化通过 `report` 通知，
    /// 在等的被控端上线了通过 `host_online` 通知。`identity` 是本机的身份（平台保存，见模块说明的"端到端加密"）。
    /// 服务被 drop 时断开所有会话和连接。
    pub fn start(
        cfg: Arc<LinkConfig>,
        rt: Handle,
        report: Report,
        host_online: HostOnline,
        identity: Identity,
    ) -> Self {
        let next_sid = if cfg.is_lan() {
            crate::lan::SID_BASE
        } else {
            0
        };
        let inner = Arc::new(Inner {
            cfg,
            identity,
            rt: rt.clone(),
            live: Mutex::default(),
            sessions: Mutex::default(),
            next_req: AtomicU32::new(0),
            next_sid: AtomicU32::new(next_sid),
            host_online,
            presence_handler: Mutex::default(),
            watched_presence: Mutex::default(),
        });
        let task = if inner.cfg.is_lan() {
            // Ready for an explicit LAN dial. No socket, DNS, polling or
            // server connection is required while the controller is idle.
            report(ServerState::Connected);
            None
        } else {
            Some(rt.spawn(run(inner.clone(), report)))
        };
        Self { inner, task }
    }

    /// 设置设备在线状态变更回调
    pub fn set_presence_handler(&self, cb: PresenceHandler) {
        *self.inner.presence_handler.lock().unwrap() = Some(cb);
    }

    /// 订阅一组已保存设备的在线状态（连接期间自动保持与重连后重发）
    pub fn watch_presence(&self, targets: Vec<PresenceTarget>) {
        if self.inner.cfg.is_lan() {
            return;
        }
        *self.inner.watched_presence.lock().unwrap() = targets.clone();
        if let Some(live) = self.inner.live.lock().unwrap().clone() {
            let _ = live.tx.try_send(ClientMsg::WatchPresence { targets });
        }
    }

    /// 连接控制码为 `code` 的被控端（用户输入的样子，允许空格 / 短横线）。
    /// `opts`：重连凭证、记下的被控端公钥、配对码、开始时的画质和声音（见 [`ConnectOptions`]）
    pub async fn connect(
        &self,
        code: &str,
        opts: ConnectOptions,
        ui: Arc<dyn SessionUi>,
        frontend: Frontend,
    ) -> Result<SessionInfo, Problem> {
        let target = Target::parse(code, self.inner.cfg.is_lan())?;
        if matches!(target, Target::Lan(_)) && opts.resume.is_some() {
            return Err(Problem::failed("unexpected relay credential for LAN"));
        }
        let pairing = match opts.pairing.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(p) => Some(airhand_proto::parse_pairing(p).ok_or(Problem::PairingFailed)?),
        };
        let host_key = match opts.host_key.as_deref() {
            None | Some("") => None,
            Some(k) => {
                Some(secure::unhex32(k).ok_or_else(|| Problem::failed("invalid saved host key"))?)
            }
        };
        // 端到端握手的第一条消息随请求一起发给服务器，它转给被控端（见模块说明的"端到端加密"）。
        // 开始时的画质和声音在介绍里：被控端一开始就按它建编码器，不用先按默认设置建一个再重建
        let mut intro = secure::controller_intro(
            &self.inner.cfg.name,
            &self.inner.cfg.os,
            opts.settings,
            opts.audio,
            opts.view,
            if opts.view_only || opts.extension.is_some() {
                PrivacyMode::Off
            } else {
                opts.privacy_mode.or_off()
            },
        );
        intro.privacy_preset = if opts.view_only || opts.extension.is_some() || opts.privacy_preset.is_empty() {
            String::new()
        } else {
            sanitize_privacy_preset(&opts.privacy_preset).to_string()
        };
        intro.host_mute = !opts.view_only && opts.extension.is_none() && opts.host_mute;
        intro.restore_audio_on_end = !opts.view_only && opts.extension.is_none() && opts.restore_audio_on_end;
        intro.lock_on_end = !opts.view_only && opts.extension.is_none() && opts.lock_on_end;
        intro.file_transfer = opts.file_transfer;
        intro.path_mode = opts.path_mode.or_auto();
        intro.mode = match (
            opts.terminal,
            opts.application,
            opts.view_only,
            opts.extension,
        ) {
            (false, false, false, None) => SessionMode::Desktop,
            (true, false, false, None) => SessionMode::Terminal,
            (false, true, false, None) => SessionMode::Application,
            (false, false, true, None) => SessionMode::ViewOnly,
            (false, false, false, Some(size)) => {
                if !size.valid() {
                    return Err(Problem::failed("invalid extension resolution"));
                }
                intro.extension_position = opts.extension_position;
                SessionMode::Extension(size)
            }
            _ => return Err(Problem::failed("conflicting session modes")),
        };
        if opts.file_transfer && intro.mode != SessionMode::Desktop {
            return Err(Problem::failed("conflicting session modes"));
        }
        let opened = self
            .open_link(target, host_key, pairing.as_deref(), opts.resume, &intro)
            .await?;
        self.start_session(
            opened,
            ui,
            frontend,
            !opts.file_transfer && !opts.terminal,
            intro.mode,
            intro.path_mode,
        )
    }

    /// 只连已配对的设备一次。不建可重连的会话，不接入剪贴板；断线时不能推断成功，也不能重发。
    pub async fn device_action(
        &self,
        code: &str,
        host_key: &str,
        resume: Option<ResumeToken>,
        action: DeviceAction,
    ) -> Result<DeviceActionStatus, Problem> {
        let target = Target::parse(code, self.inner.cfg.is_lan())?;
        let key = secure::unhex32(host_key).ok_or(Problem::PairingRequired)?;
        let mut intro = secure::controller_intro(
            &self.inner.cfg.name,
            &self.inner.cfg.os,
            QualitySettings::default(),
            false,
            Vec::new(),
            PrivacyMode::Off,
        );
        intro.mode = SessionMode::DeviceAction(action);
        tokio::time::timeout(Duration::from_secs(20), async {
            let mut opened = self
                .open_link(target, Some(key), None, resume, &intro)
                .await?;
            match opened.link.receiver.recv().await {
                Ok(FromHost::Control(HostMsg::DeviceAction(status))) => Ok(status),
                Ok(FromHost::Control(HostMsg::Bye(reason))) => Err(reason.into()),
                _ => Err(Problem::HostEnded),
            }
        })
        .await
        .unwrap_or(Err(Problem::HostUnresponsive))
    }

    /// 普通会话和一次性设备操作使用相同的中转授权（或 LAN 直连）、公钥校验和端到端握手。
    async fn open_link(
        &self,
        target: Target,
        host_key: Option<PublicKey>,
        pairing: Option<&str>,
        resume: Option<ResumeToken>,
        intro: &ControllerIntro,
    ) -> Result<Opened, Problem> {
        let code = match target {
            Target::Relay(code) => code,
            Target::Lan(address) => {
                if resume.is_some() {
                    return Err(Problem::failed("unexpected relay credential for LAN"));
                }
                let (conn, id, init) =
                    crate::lan::dial(address, &self.inner.identity, host_key, pairing, intro)
                        .await?;
                let mut link = link::establish_on(None, &conn, id, init)
                    .await
                    .map_err(|e| crate::lan::setup_error(e, conn.close_reason()))?;
                let (host_name, host_os) = link
                    .host
                    .take()
                    .ok_or_else(|| Problem::failed("missing LAN identity"))?;
                return Ok(Opened {
                    link,
                    code: address.to_string(),
                    session_id: id,
                    host_name,
                    host_os,
                    resume: None,
                    file_limit: None,
                    relay: None,
                });
            }
        };
        let (initiator, init) = secure::initiate(InitiatorParams {
            code,
            me: &self.inner.identity,
            host_key,
            pairing,
            intro,
        })
        .map_err(Problem::failed)?;
        let live = self
            .inner
            .live
            .lock()
            .unwrap()
            .clone()
            .ok_or(Problem::NotConnected)?;
        let req_id = self.inner.next_req.fetch_add(1, Ordering::Relaxed);
        let (otx, orx) = oneshot::channel();
        {
            let mut pending = live.pending.lock().unwrap();
            if pending.len() >= 64 {
                return Err(Problem::failed("too many pending connections"));
            }
            pending.insert(req_id, otx);
        }
        // Also remove cancelled requests, not just requests that time out.
        struct RequestGuard(Pending, u32);
        impl Drop for RequestGuard {
            fn drop(&mut self) {
                self.0.lock().unwrap().remove(&self.1);
            }
        }
        let _request = RequestGuard(live.pending.clone(), req_id);
        live.tx
            .try_send(ClientMsg::Connect {
                req_id,
                code,
                resume,
                init,
            })
            .map_err(|_| server_gone())?;
        let grant = match tokio::time::timeout(Duration::from_secs(10), orx).await {
            Ok(Ok(Ok(g))) => g,
            Ok(Ok(Err(e))) => return Err(e),
            Ok(Err(_)) => return Err(server_gone()),
            Err(_) => {
                live.pending.lock().unwrap().remove(&req_id);
                return Err(Problem::ServerTimeout);
            }
        };

        // 在控制通道上做完握手：确认对方的身份、让对方确认本机
        let link = establish(&live.router, &live.conn, grant.session_id, initiator)
            .await
            .map_err(|e| Problem::from_error(e, Problem::failed))?;
        Ok(Opened {
            link,
            code: airhand_proto::format_code(code),
            session_id: grant.session_id,
            host_name: grant.host_name,
            host_os: grant.host_os,
            resume: Some(grant.resume),
            file_limit: live.file_limit,
            relay: Some((live, grant.observed)),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn start_session(
        &self,
        opened: Opened,
        ui: Arc<dyn SessionUi>,
        frontend: Frontend,
        media_active: bool,
        session_mode: SessionMode,
        path_mode: PathMode,
    ) -> Result<SessionInfo, Problem> {
        let Opened {
            link,
            code,
            session_id,
            host_name,
            host_os,
            resume,
            file_limit,
            relay,
        } = opened;
        let (peer, safety) = (link.peer, link.safety.clone());
        let arrivals = Arc::new(Mutex::new(session::arrivals()));

        let sid = self.inner.next_sid.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = queue::channel();
        let (bulk_tx, bulk_rx) = mpsc::channel(BULK_QUEUE);
        let (mic_tx, mic_rx) = mpsc::channel(MIC_QUEUE);
        let camera = crate::camera::Feed::new();
        let mic = Mic {
            tx: mic_tx,
            on: AtomicBool::new(false),
        };
        let (file_keys, file_streams) = link.files;
        let (files, files_task) = Files::start(
            session_id,
            link.paths.clone(),
            file_keys,
            file_limit,
            ControllerPeer(Mutex::new(Some((tx.clone(), bulk_tx.clone())))),
            file_streams,
        );
        let terminal = session_mode == SessionMode::Terminal;
        let view_only = session_mode == SessionMode::ViewOnly;
        tx.set_view_only(view_only);
        files.set_paused(view_only);
        let activity = session::ControllerActivity::new(media_active);
        {
            let act = activity.clone();
            files.set_flow_probe(Arc::new(move || act.snapshot()));
        }
        let remote: Arc<Mutex<Option<RemoteOffer>>> = Arc::default();
        // Ping、画面确认：控制数据报，中转上发、直连通着时直连上也发
        let feedback = Arc::new(session::Feedback::new(link.datagrams));
        let (path_mode_tx, path_mode_rx) = tokio::sync::watch::channel(path_mode.or_auto());
        let (diagnostics, direct) = match relay {
            Some((live, observed)) => {
                // 直连：等被控端发来候选地址
                let (offers_tx, offers) = mpsc::channel(4);
                let answer = tx.clone();
                let diagnostics = direct::controller::Diagnostics::new(path_mode);
                let direct_fut = direct::controller::run(direct::controller::Session {
                    diagnostics: diagnostics.clone(),
                    path_mode: path_mode_rx,
                    endpoint: live.endpoint.clone(),
                    punch: live.punch.clone(),
                    session_id,
                    observed,
                    paths: link.paths.clone(),
                    feed: link.feed,
                    offers,
                    answer: Box::new(move |offer| {
                        let _ = answer.send(ControllerMsg::Direct(offer));
                    }),
                });
                (
                    diagnostics.clone(),
                    Some(session::Direct {
                        diagnostics,
                        offers: offers_tx,
                        task: Box::pin(direct_fut),
                    }),
                )
            }
            None => (
                direct::controller::Diagnostics::lan(link.paths.primary().remote_address()),
                None,
            ),
        };
        let (mode, clipboard) = match frontend {
            Frontend::Desktop { clipboard, sync } => {
                let enabled = Arc::new(AtomicBool::new(sync));
                let mode = session::Mode::Desktop {
                    clip: Arc::new(Mutex::new(clipboard)),
                    enabled: enabled.clone(),
                };
                (mode, Some(enabled))
            }
            Frontend::Browser => (session::Mode::Browser, None),
        };
        let io = session::SessionIo {
            control: link.control,
            bulk: (link.bulk.0, bulk_rx, link.bulk.1),
            bulk_tx: bulk_tx.clone(),
            recv: link.receiver,
            ui,
            mode,
            arrivals: arrivals.clone(),
            feedback: feedback.clone(),
            paths: link.paths,
            direct,
            mic: (session_id, mic_rx, link.mic),
            camera: (camera.clone(), link.camera),
            files: (files.clone(), files_task),
            remote: remote.clone(),
            activity: activity.clone(),
        };
        let registration = link.registration;
        let inner = self.inner.clone();
        let tx2 = tx.clone();
        // Hold the registry lock until insertion; a fast EOF must not remove a
        // not-yet-inserted entry and leave a dead handle behind.
        let mut sessions = self.inner.sessions.lock().unwrap();
        let handle = self.inner.rt.spawn(async move {
            // 会话结束或者被中止时随之注销
            let _registration = registration;
            session::run(sid, io, tx2, rx).await;
            inner.sessions.lock().unwrap().remove(&sid);
        });
        sessions.insert(
            sid,
            SessionHandle {
                tx,
                terminal,
                bulk: bulk_tx,
                task: handle.abort_handle(),
                clipboard,
                arrivals,
                feedback,
                mic,
                camera,
                files,
                held: Arc::default(),
                remote,
                activity,
                path_mode: path_mode_tx,
                diagnostics,
            },
        );
        info!(sid, lan = resume.is_none(), host = %host_name, %safety, "session established");
        Ok(SessionInfo {
            sid,
            code,
            host_name,
            host_os,
            resume,
            host_key: secure::hex(&peer),
            safety,
        })
    }

    /// 执行界面的命令
    pub fn command(&self, cmd: Command) -> Result<(), Problem> {
        let msg = match cmd {
            Command::Input { sid, events } => return self.input(sid, queue::input(events)),
            Command::Settings { sid, settings } => {
                (sid, ControllerMsg::Settings(settings.sanitized()))
            }
            Command::Keyframe { sid, stream } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                // 没有这一路（界面的毛病）：不要
                let Some(after) = s
                    .arrivals
                    .lock()
                    .unwrap()
                    .get(stream as usize)
                    .map(|a| a.last())
                else {
                    return Ok(());
                };
                return s.tx.send(ControllerMsg::RequestKeyframe { after, stream });
            }
            Command::Display { sid, index } => (sid, ControllerMsg::SelectDisplay { index }),
            Command::Application { sid, window, size } => {
                (sid, ControllerMsg::Application { id: window, size })
            }
            Command::View { sid, mut streams } => {
                streams.truncate(airhand_proto::MAX_STREAMS as usize);
                (sid, ControllerMsg::View { streams })
            }
            Command::Audio { sid, enabled } => (sid, ControllerMsg::Audio { enabled }),
            Command::Annotate {
                sid,
                generation,
                action,
            } => {
                if generation == 0 || !action.valid() {
                    return Ok(());
                }
                (sid, ControllerMsg::Annotate { generation, action })
            }
            Command::ViewOnly { sid, on } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                // 切入立即停止，切出必须等被控端确认。
                if on {
                    s.tx.set_view_only(true);
                    s.files.set_paused(true);
                    s.mic.on.store(false, Ordering::Relaxed);
                    s.camera.request(0);
                }
                return s.tx.send(ControllerMsg::ViewOnly { on });
            }
            Command::Privacy { sid, mode, preset } => (
                sid,
                ControllerMsg::Privacy {
                    mode: mode.or_off(),
                    preset: sanitize_privacy_preset(&preset).to_string(),
                },
            ),
            Command::Extend { sid, on } => (sid, ControllerMsg::Extend { on }),
            Command::OrientExtension { sid, landscape } => {
                (sid, ControllerMsg::OrientExtension { landscape })
            }
            Command::PositionExtension { sid, position } => {
                (sid, ControllerMsg::PositionExtension(position))
            }
            Command::VirtualDisplay { sid, settings } => {
                (sid, ControllerMsg::VirtualDisplay(settings))
            }
            Command::VirtualLayout { sid, monitors } => {
                if !airhand_proto::session::valid_virtual_layout(&monitors) {
                    return Ok(());
                }
                (sid, ControllerMsg::VirtualLayout(monitors))
            }
            Command::Mic { sid, enabled } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                s.mic.on.store(enabled, Ordering::Relaxed);
                return s.tx.send(ControllerMsg::Mic { enabled });
            }
            Command::Camera { sid, generation } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                if s.tx.view_only() || s.terminal {
                    return Ok(());
                }
                s.camera.request(generation);
                return s.tx.send(ControllerMsg::Camera { generation });
            }
            Command::Clipboard { sid, text } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                if s.tx.view_only() {
                    return Ok(());
                }
                // 文字取代之前公告的文件
                s.files.withdraw();
                send_clipboard(&s.bulk, text);
                return Ok(());
            }
            Command::ClipboardSync { sid, enabled } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                // 网页版、Android 没有这个开关：剪贴板由界面自己决定发不发
                if let Some(c) = &s.clipboard {
                    c.store(enabled, Ordering::Relaxed);
                    if !enabled {
                        // 不让正在取回的图片在关闭同步之后才写进本机剪贴板。
                        s.files.remote_cleared();
                    }
                }
                return Ok(());
            }
            Command::ClipboardCleared { sid } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                s.files.withdraw();
                return Ok(());
            }
            Command::Ack { sid, seq, stream } => return self.ack(sid, stream, seq),
            Command::Disconnect { sid } => {
                self.disconnect(sid);
                return Ok(());
            }
            Command::TerminalOpen {
                sid,
                term: id,
                size,
                resume,
            } => {
                let resume = match resume {
                    None => None,
                    Some(r) => Some(Resume {
                        token: secure::unhex(&r.token)
                            .ok_or_else(|| Problem::failed("invalid terminal token"))?,
                        offset: r.offset,
                    }),
                };
                let size = size.sanitized();
                (sid, terminal(TermRequest::Open { id, size, resume }))
            }
            Command::TerminalInput {
                sid,
                term: id,
                data,
            } => {
                if data.len() > MAX_TERMINAL_INPUT {
                    return Err(Problem::failed("the terminal input is too large"));
                }
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                for chunk in data.as_bytes().chunks(MAX_INPUT) {
                    let data = chunk.to_vec();
                    s.tx.send(terminal(TermRequest::Input { id, data }))?;
                }
                return Ok(());
            }
            Command::TerminalResize {
                sid,
                term: id,
                size,
            } => {
                let size = size.sanitized();
                (sid, terminal(TermRequest::Resize { id, size }))
            }
            Command::TerminalAck {
                sid,
                term: id,
                offset,
            } => (sid, terminal(TermRequest::Ack { id, offset })),
            Command::TerminalClose { sid, term: id } => (sid, terminal(TermRequest::Close { id })),
            Command::Unlock { sid, password } => (sid, ControllerMsg::Unlock { password }),
            Command::SecurityConfig {
                sid,
                host_mute,
                restore_audio_on_end,
                lock_on_end,
            } => (
                sid,
                ControllerMsg::SecurityConfig {
                    host_mute,
                    restore_audio_on_end,
                    lock_on_end,
                },
            ),
            Command::FileManager { sid, req } => {
                let sessions = self.inner.sessions.lock().unwrap();
                let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
                if let airhand_proto::fs::FsRequest::SetRateLimit { limit } = req {
                    s.files.set_rate_limit(limit);
                } else if let airhand_proto::fs::FsRequest::CancelJob { job_id } = req {
                    s.files.cancel_job(job_id);
                }
                let msg = ControllerMsg::FileManager(Some(req));
                if msg.lane() == airhand_proto::SessionLane::Bulk {
                    let b = framing::encode_with_spare(&msg, SEAL_OVERHEAD);
                    if b.len() > airhand_proto::MAX_BULK_MSG {
                        return Err(Problem::failed("file manager message exceeds bulk limit"));
                    }
                    s.bulk
                        .try_send(Bytes::from(b))
                        .map_err(|_| Problem::failed("session bulk queue is full"))?;
                    return Ok(());
                }
                return s.tx.send(msg);
            }
            Command::PathMode { sid, mode } => {
                let mode = mode.or_auto();
                if let Some(s) = self.inner.sessions.lock().unwrap().get(&sid) {
                    s.path_mode.send_replace(mode);
                    s.diagnostics.set_mode(mode);
                }
                (sid, ControllerMsg::PathMode(mode))
            }
        };
        self.send(msg.0, msg.1)
    }

    fn send(&self, sid: u32, msg: ControllerMsg) -> Result<(), Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        s.tx.send(msg)
    }

    /// 一批输入。本机刚公告了文件、被控端还没放好时（最多 [`HOLD_INPUT`]）先扣住，之后的输入也排在后面：
    /// 公告走大块通道、输入走控制通道，刚复制完就在远端按粘贴的话，粘贴键不能赶在公告前面
    /// （见 `airhand_proto::files` 的"公告"）
    fn input(&self, sid: u32, msg: ControllerMsg) -> Result<(), Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        s.activity.note_activity();
        let mut held = s.held.lock().unwrap();
        if let Some(q) = held.as_mut() {
            q.push_back(msg);
            return Ok(());
        }
        if !s.files.awaiting_ready() {
            drop(held);
            return s.tx.send(msg);
        }
        *held = Some(VecDeque::from([msg]));
        let (files, held, tx) = (s.files.clone(), s.held.clone(), s.tx.clone());
        self.inner.rt.spawn(async move {
            if !files.await_ready(HOLD_INPUT).await {
                debug!(
                    "the host didn't confirm the clipboard files in time, sending the input anyway"
                );
            }
            // 按顺序发出去；发的时候又来了的也排在后面一起发，空了才不再扣
            loop {
                let next = {
                    let mut held = held.lock().unwrap();
                    match held.as_mut().and_then(VecDeque::pop_front) {
                        Some(m) => m,
                        None => {
                            *held = None;
                            break;
                        }
                    }
                };
                if tx.send(next).is_err() {
                    held.lock().unwrap().take();
                    break;
                }
            }
        });
        Ok(())
    }

    /// 界面这边复制了文件（由 `provider` 读）：公告给被控端，它粘贴时才来取。
    pub fn offer_files(&self, sid: u32, provider: Arc<dyn Provider>) -> Result<(), Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        s.files.offer(provider);
        Ok(())
    }

    /// 独立文件管理器发起受管文件上传公告（不写入系统剪贴板）。
    pub fn offer_managed_files(
        &self,
        sid: u32,
        provider: Arc<dyn Provider>,
        job_id: u64,
    ) -> Result<Option<u32>, Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        Ok(s.files.offer_managed(provider, job_id))
    }

    /// 独立文件管理器取出远端受管下载公告（按 `clip` 从受管槽位取）。
    pub fn managed_remote_files(&self, sid: u32, clip: u32) -> Result<RemoteOffer, Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        s.files
            .managed_offer(clip)
            .ok_or_else(|| Problem::failed("managed file offer not found"))
    }

    /// 取消单次文件传输（剪贴板或独立文件管理器任务）
    pub fn cancel_transfer(
        &self,
        sid: u32,
        direction: airhand_proto::fs::TransferDirection,
        fetch: u32,
        job_id: Option<u64>,
    ) -> Result<(), Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        s.files.cancel_transfer(direction, fetch, job_id);
        Ok(())
    }

    /// 被控端剪贴板里最新的文件（网页版、Android：界面收到 [`SessionEvent::ClipboardFiles`] 之后从这里取）。
    /// 编号不是 `clip` 的（已经被新的取代了）不给
    pub fn remote_files(&self, sid: u32, clip: u32) -> Result<RemoteOffer, Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        let offer = s.remote.lock().unwrap().clone();
        offer
            .filter(|o| o.clip() == clip)
            .ok_or_else(|| Problem::failed("these clipboard files are no longer available"))
    }

    /// 界面收到了第 `stream` 路的这一帧（[`Command::Ack`]；Android 每帧走一次 JNI，不经过 JSON）。确认是累积的，
    /// 带着这一帧开始从网络上到达的时刻，发成控制数据报（见 `ControllerDatagram::Ack`）
    pub fn ack(&self, sid: u32, stream: u8, seq: u32) -> Result<(), Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        let arrived = s
            .arrivals
            .lock()
            .unwrap()
            .get_mut(stream as usize)
            .and_then(|a| a.take(seq));
        let Some(arrived) = arrived else {
            // 不是这个会话交出去的帧（界面的毛病），或者已经确认过了：确认是累积的，不用再发
            debug!(
                sid,
                stream, seq, "ignoring an acknowledgement for an unknown frame"
            );
            return Ok(());
        };
        s.feedback.ack(stream, seq, arrived);
        Ok(())
    }

    /// 界面采集、编码好的一个麦克风声音包（`airhand_proto::media` 格式：头 + Opus 包，见模块说明的"麦克风"）。
    /// 麦克风没打开、包不对、网络跟不上（排满了）时丢掉。
    pub fn mic(&self, sid: u32, packet: Bytes) -> Result<(), Problem> {
        let sessions = self.inner.sessions.lock().unwrap();
        let s = sessions.get(&sid).ok_or(Problem::NoSession)?;
        if s.tx.view_only() || !s.mic.on.load(Ordering::Relaxed) {
            return Ok(());
        }
        if packet.len() > media::MAX_AUDIO_PACKET || media::AudioHeader::decode(&packet).is_none() {
            debug!(
                sid,
                len = packet.len(),
                "ignoring a malformed microphone packet"
            );
            return Ok(());
        }
        if let Err(mpsc::error::TrySendError::Full(_)) = s.mic.tx.try_send(packet) {
            debug!(sid, "the microphone queue is full, dropping a packet");
        }
        Ok(())
    }

    /// 不允许持有旧会话或旧开关代号的采集回调继续送图。
    pub fn camera(&self, sid: u32, generation: u32, jpeg: Bytes) {
        if let Some(s) = self.inner.sessions.lock().unwrap().get(&sid)
            && !s.tx.view_only()
        {
            s.camera.push(generation, jpeg);
        }
    }

    /// 断开会话（[`Command::Disconnect`]）
    pub fn disconnect(&self, sid: u32) {
        if let Some(s) = self.inner.sessions.lock().unwrap().remove(&sid) {
            // 关掉终端标签后马上再开，不必等旧连接超时才能看到它。意外断线由被控端的 Drop 兜底。
            let _ = s.tx.send(if s.terminal {
                terminal(TermRequest::DetachAll)
            } else {
                queue::input(vec![InputEvent::ReleaseAll])
            });
            // 给写任务一点时间把最后的请求发出去
            let task = s.task;
            self.inner.rt.spawn(async move {
                tokio::time::sleep(Duration::from_millis(150)).await;
                task.abort();
            });
        }
    }
}

/// 把剪贴板文本排进大块通道（见 [`Command::Clipboard`]）。太大的、空的不发；前面还排着好几次没发完时丢掉这一次
fn send_clipboard(bulk: &mpsc::Sender<Bytes>, text: String) {
    if text.is_empty() || text.len() > MAX_CLIPBOARD_TEXT {
        return;
    }
    let msg = framing::encode_with_spare(&ControllerMsg::Clipboard { text }, SEAL_OVERHEAD);
    if let Err(mpsc::error::TrySendError::Full(_)) = bulk.try_send(Bytes::from(msg)) {
        warn!("the clipboard lane is busy (slow network), dropped this clipboard update");
    }
}

/// 远程终端的一条请求
fn terminal(r: TermRequest) -> ControllerMsg {
    ControllerMsg::Terminal(Some(r))
}

/// 等待连接结果时与服务器的连接断了
fn server_gone() -> Problem {
    Problem::ServerLost {
        detail: "the connection closed while waiting for the answer".into(),
    }
}

impl Drop for ControllerService {
    fn drop(&mut self) {
        for (_, s) in self.inner.sessions.lock().unwrap().drain() {
            s.task.abort();
        }
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

async fn run(inner: Arc<Inner>, report: Report) {
    let mut reconnect = Reconnect::new(report.clone());
    loop {
        reconnect.begin();
        // 控制端不会主动要求重连：控制流正常结束也算掉线
        let result = connect_once(&inner, &report)
            .await
            .and_then(|()| Err(anyhow!("the server closed the control stream")));
        let live = inner.live.lock().unwrap().take();
        if let Some(live) = live {
            // 让所有等待中的连接请求立即失败
            live.pending.lock().unwrap().clear();
        }
        reconnect.end("controller", result).await;
    }
}

async fn connect_once(inner: &Arc<Inner>, report: &Report) -> Result<()> {
    let sig = net::connect_signal(&inner.cfg, Role::Controller, None).await?;
    let (tx, mut rx) = mpsc::channel::<ClientMsg>(64);
    let pending: Pending = Arc::default();
    // 被控端的通道、数据报按会话 ID 交给会话（见模块说明的"通道和数据报"）
    let (router, _router): (_, OwnedTask<()>) = Router::start(&sig.conn);
    let initial_watch = inner.watched_presence.lock().unwrap().clone();
    if !initial_watch.is_empty() {
        let _ = tx.try_send(ClientMsg::WatchPresence {
            targets: initial_watch,
        });
    }
    *inner.live.lock().unwrap() = Some(Live {
        conn: sig.conn.clone(),
        endpoint: sig.endpoint.clone(),
        punch: sig.punch.clone(),
        router,
        tx,
        pending: pending.clone(),
        file_limit: sig.file_limit,
    });
    report(ServerState::Connected);
    info!("controller connected to the server");

    let mut send = sig.send;
    let mut recv = sig.recv;
    let inner = inner.clone();
    let writer = async move {
        while let Some(m) = rx.recv().await {
            write_msg(&mut send, &m).await?;
        }
        anyhow::Ok(())
    };
    let reader = async move {
        let mut buf = Vec::new();
        while let Some(m) = read_msg::<_, ServerMsg>(&mut recv, MAX_SIGNAL_MSG, &mut buf).await? {
            match m {
                ServerMsg::ConnectResult {
                    req_id,
                    grant,
                    error,
                } => {
                    if let Some(tx) = pending.lock().unwrap().remove(&req_id) {
                        let _ = tx.send(connect_outcome(grant, error).map_err(Problem::from));
                    }
                }
                ServerMsg::HostOnline { code } => {
                    info!(code, "a host we were waiting for is back");
                    (inner.host_online)(code);
                }
                ServerMsg::Presence { updates } => {
                    let cb = inner.presence_handler.lock().unwrap().clone();
                    if let Some(cb) = cb {
                        cb(updates);
                    }
                }
                other => warn!("ignoring server message: {other:?}"),
            }
        }
        anyhow::Ok(())
    };
    tokio::select! {
        r = reader => r,
        r = writer => r,
        e = sig.conn.closed() => Err(anyhow!(e)),
    }
}
