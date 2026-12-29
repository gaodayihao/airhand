//! 控制端：在 [`airhand_link::controller::ControllerService`] 外面包一层给手机界面（Kotlin / Swift）用的接口。
//!
//! * 服务事件（与服务器的连接状态、等待的被控端上线了）：JSON 字符串，[`Ctl::poll_event`] 取：
//!   `{"type":"server","state":ServerState}`、`{"type":"hostOnline","code":123456}`（和网页控制台一样）；
//! * 会话数据：每个会话一个队列，[`Ctl::poll_session`] 取。画面 / 光标 / 声音是媒体包
//!   （`airhand_proto::media`，第一个字节是类型 1 / 2 / 3），会话事件是 JSON（第一个字节是 `{`）；
//! * 命令：JSON（[`Cmd`]：`connect` 加上和桌面版、网页版一样的 [`Command`]），[`Ctl::call`] 执行。
//!   画面的确认走单独的 [`Ctl::ack`]（每帧一次，不经过 JSON）。
//!
//! 和网页控制台一样用 [`Frontend::Browser`]：画面在 Kotlin 那边确认；默认送进解码器后确认，
//! 音画同步时进入有界等待队列后确认，避免主动等待被当成网络拥塞。剪贴板也由 Kotlin 自己处理。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use airhand_link::controller::{
    Command, ConnectOptions, ControllerService, Frontend, HostOnline, TerminalResume,
};
use airhand_link::net::{MemoryTrust, Report, TrustStore, format_fingerprint, parse_fingerprint};
use airhand_link::secure::{Identity, hex, unhex32};
use airhand_link::{LinkConfig, Problem, ServerState, lan};
use airhand_proto::fs::{FileRateLimit, FsConflict, FsRequest};
use airhand_proto::handshake::DeviceAction;
use airhand_proto::signal::{PresenceTarget, ResumeToken};
use airhand_proto::terminal::TermSize;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::watch;

use crate::queue::Queue;
use crate::rt::rt;
use crate::session_queue::SessionQueue;

/// 连接服务器用的配置（Kotlin 传来的 JSON）
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkSettings {
    pub server: String,
    /// 设置里填的证书指纹；空字符串表示第一次连上时记下（见 `airhand_link::net`）
    #[serde(default)]
    pub fingerprint: String,
    /// 之前第一次连上服务器时记下的指纹（Kotlin 保存在设置里，见 [`TRUST_EVENT`]）
    #[serde(default)]
    pub trust: Option<Learned>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub os: String,
    /// 本机的端到端加密身份：64 位十六进制的私钥（Kotlin 保存在应用的私有目录里）。
    /// 没有时生成一个，用 [`IDENTITY_EVENT`] 交给 Kotlin 保存。做被控端和做控制端用的是同一个
    #[serde(default)]
    pub identity: Option<String>,
}

/// 本机还没有身份、刚生成了一个：`{"type":"identity","key":"64 位十六进制的私钥"}`，
/// Kotlin 保存下来，下次启动时放在 [`LinkSettings::identity`] 里传回来
pub const IDENTITY_EVENT: &str = "identity";

/// 第一次连上服务器时记下的指纹
#[derive(Debug, Deserialize)]
pub struct Learned {
    pub server: String,
    pub fp: String,
}

/// 第一次连上服务器时发给 Kotlin 的事件：`{"type":"serverTrust","server":"...","fp":"64 位十六进制"}`，
/// Kotlin 保存下来，下次启动时放在 [`LinkSettings::trust`] 里传回来
pub const TRUST_EVENT: &str = "serverTrust";

/// 记下的指纹先放在内存里，同时交给 Kotlin 保存
struct EventTrust {
    mem: MemoryTrust,
    events: Arc<Queue<String>>,
}

impl TrustStore for EventTrust {
    fn load(&self, server: &str) -> Option<[u8; 32]> {
        self.mem.load(server)
    }

    fn save(&self, server: &str, fp: [u8; 32]) {
        self.mem.save(server, fp);
        self.events.push(
            json!({ "type": TRUST_EVENT, "server": server, "fp": format_fingerprint(&fp) })
                .to_string(),
        );
    }
}

impl LinkSettings {
    /// 本机的身份（见 [`LinkSettings::identity`]）。没有就生成一个，把它作为事件（[`IDENTITY_EVENT`]）放进 `events`
    pub fn identity(&self, events: &Queue<String>) -> Identity {
        if let Some(k) = self.identity.as_deref().and_then(unhex32) {
            return Identity::from_private(k);
        }
        let id = Identity::generate();
        events.push(json!({ "type": IDENTITY_EVENT, "key": hex(id.private()) }).to_string());
        id
    }

    /// `events`：第一次连上服务器时把记下的指纹作为事件（[`TRUST_EVENT`]）放进这里
    pub fn link(&self, events: Arc<Queue<String>>) -> Result<LinkConfig> {
        if self.server.trim() == lan::NAMESPACE {
            anyhow::ensure!(
                self.fingerprint.is_empty() && self.trust.is_none(),
                "LAN connections cannot use relay trust"
            );
            return Ok(LinkConfig::lan(lan::DEFAULT_PORT, &self.name, &self.os));
        }
        let learned = self.trust.as_ref().and_then(|t| {
            let fp = parse_fingerprint(&t.fp).ok()??;
            Some((t.server.trim(), fp))
        });
        let mem = match learned {
            Some((server, fp)) => MemoryTrust::with(server, Some(fp)),
            None => MemoryTrust::default(),
        };
        Ok(LinkConfig::new(
            self.server.trim(),
            &self.fingerprint,
            self.name.clone(),
            self.os.clone(),
        )?
        .with_store(Arc::new(EventTrust { mem, events })))
    }
}

/// 订阅单个已保存设备的在线状态（Kotlin 发来的 JSON）
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresenceTargetInput {
    pub code: String,
    pub resume: ResumeToken,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PresenceUpdateEvent {
    code: String,
    online: bool,
}

/// Kotlin 发来的命令
#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Cmd {
    /// 连接被控端（阻塞到有结果），回复 `SessionInfo`。`code` 加上 [`ConnectOptions`] 的字段：重连凭证、
    /// 记下的对方公钥、配对码、开始时的画质和声音（和桌面版、网页版一样）
    Connect {
        code: String,
        #[serde(flatten)]
        opts: ConnectOptions,
    },
    /// 已保存设备的一次性请求。必须指定对方公钥，不能在这里配对。
    DeviceAction {
        code: String,
        host_key: String,
        resume: Option<ResumeToken>,
        action: DeviceAction,
    },
    /// 被控端复制的文件（会话事件 `clipboardFiles` 的 `clip`）：回复给 Kotlin 用的 `key`（见 crate::files）
    RemoteFiles { sid: u32, clip: u32 },
    /// 手机上分享给 Airhand 的文件（打开着的文件描述符）：公告给被控端，它粘贴时才来取（见 crate::files）
    OfferFiles {
        sid: u32,
        files: Vec<crate::files::FdFile>,
    },
    /// 独立文件管理器协议请求（列目录 / 新建 / 重命名 / 删除 / 准备下载等）
    FsRequest {
        sid: u32,
        req: FsRequest,
    },
    /// 取出受管远端下载公告并注册到 `files`（返回 `{ key, items }`，供列出子目录再分配目标 FD）
    FsManagedOffer {
        sid: u32,
        clip: u32,
    },
    /// 将远端受管下载清单流式写入 Android 目标 FD（异步推 `fsDownloadProgress` 到 `poll_event`）
    FsDownload {
        sid: u32,
        clip: u32,
        #[serde(default)]
        job_id: Option<u64>,
        jobs: Vec<crate::files::MobileDownloadTarget>,
    },
    /// 将 Android SAF 选中的多文件/目录树上传到被控端 `dest_dir`（按需回调打开 FD，不爆 FD 上限）
    FsUpload {
        sid: u32,
        dest_dir: String,
        #[serde(default)]
        conflict: FsConflict,
        #[serde(default)]
        req: u32,
        entries: Vec<crate::files::MobileUploadEntry>,
    },
    /// 仅发送受管上传 Offer（需在 `PrepareUpload` 收到 `OpResult(ok=true)` 后调用，避免 Control/Bulk 跨流竞态）
    FsOfferUpload {
        sid: u32,
        entries: Vec<crate::files::MobileUploadEntry>,
    },
    /// 取消进行中的文件传输任务（本地下载或远端上传）
    FsCancelJob {
        sid: u32,
        job_id: u64,
    },
    /// 更新文件背景流限速档位
    FsSetRateLimit {
        sid: u32,
        limit: FileRateLimit,
    },
    /// Bind before sending Open: even the first prompt goes to the local emulator.
    OpenScreen {
        sid: u32,
        term: u32,
        screen: i64,
        size: TermSize,
        resume: Option<TerminalResume>,
    },
    /// 订阅已保存设备的在线状态
    WatchPresence {
        targets: Vec<PresenceTargetInput>,
    },
    /// 对会话的操作
    #[serde(untagged)]
    Session(Command),
}

pub struct Ctl {
    svc: ControllerService,
    is_lan: bool,
    events: Arc<Queue<String>>,
    sessions: Mutex<HashMap<u32, Arc<SessionQueue>>>,
    downloads: Arc<Mutex<HashMap<u64, (u32, watch::Sender<bool>)>>>,
    next_job_id: AtomicU64,
}

impl Ctl {
    pub fn start(cfg: &LinkSettings) -> Result<Arc<Ctl>> {
        let events = Arc::new(Queue::new(256));
        let link = Arc::new(cfg.link(events.clone())?);
        let is_lan = link.is_lan();
        let ev = events.clone();
        let report: Report = Arc::new(move |s: ServerState| {
            ev.push(json!({ "type": "server", "state": s }).to_string());
        });
        let ev = events.clone();
        let host_online: HostOnline = Arc::new(move |code: u32| {
            ev.push(json!({ "type": "hostOnline", "code": code }).to_string());
        });
        let identity = cfg.identity(&events);
        let svc =
            ControllerService::start(link, rt().handle().clone(), report, host_online, identity);
        {
            let ev = events.clone();
            svc.set_presence_handler(Arc::new(move |updates| {
                let updates: Vec<PresenceUpdateEvent> = updates
                    .into_iter()
                    .map(|u| PresenceUpdateEvent {
                        code: format!("{:06}", u.code),
                        online: u.online,
                    })
                    .collect();
                ev.push(json!({ "type": "presence", "updates": updates }).to_string());
            }));
        }
        Ok(Arc::new(Ctl {
            svc,
            is_lan,
            events,
            sessions: Mutex::default(),
            downloads: Arc::default(),
            next_job_id: AtomicU64::new(1),
        }))
    }

    pub fn poll_event(&self, timeout: Duration) -> Option<String> {
        self.events.pop(timeout)
    }

    /// 这个会话的信箱还在（会话结束、断开之后就不在了）
    pub fn has_session(&self, sid: u32) -> bool {
        self.sessions.lock().unwrap().contains_key(&sid)
    }

    pub fn poll_session(&self, sid: u32, timeout: Duration) -> Option<Vec<u8>> {
        let q = self.sessions.lock().unwrap().get(&sid).cloned()?;
        q.pop(timeout)
    }

    /// 界面收到了这一帧。Android 只看一个显示器：都是第 0 路画面
    pub fn ack(&self, sid: u32, seq: u32) {
        let _ = self.svc.ack(sid, 0, seq);
    }

    /// 界面采集、编码好的一个麦克风声音包（`airhand_proto::media` 的声音包：头 + Opus）。
    /// 先用 `mic` 命令打开；没打开、包不对、网络跟不上时丢掉
    pub fn mic(&self, sid: u32, packet: &[u8]) {
        let _ = self.svc.mic(sid, bytes::Bytes::copy_from_slice(packet));
    }

    /// 执行命令，返回 JSON：`{"ok": ...}` 或 `{"err": Problem}`
    pub fn call(&self, json: &str) -> String {
        let cmd: Cmd = match serde_json::from_str(json) {
            Ok(c) => c,
            Err(e) => return err(Problem::failed(format!("bad command: {e}"))),
        };
        let r = match cmd {
            Cmd::Connect { code, opts } => return self.connect(&code, opts),
            Cmd::DeviceAction {
                code,
                host_key,
                resume,
                action,
            } => {
                return match rt().block_on(self.svc.device_action(&code, &host_key, resume, action))
                {
                    Ok(status) => json!({ "ok": status }).to_string(),
                    Err(p) => err(p),
                };
            }
            Cmd::OpenScreen {
                sid,
                term,
                screen,
                size,
                resume,
            } => {
                let Some(screen) = crate::terminal::lookup(screen) else {
                    return err(Problem::failed("terminal screen closed"));
                };
                let Some(queue) = self.sessions.lock().unwrap().get(&sid).cloned() else {
                    return err(Problem::NoSession);
                };
                queue.bind(term, &screen);
                self.svc.command(Command::TerminalOpen {
                    sid,
                    term,
                    size,
                    resume,
                })
            }
            Cmd::RemoteFiles { sid, clip } => {
                return match self.svc.remote_files(sid, clip) {
                    Ok(o) => json!({ "ok": crate::files::register(o) }).to_string(),
                    Err(p) => err(p),
                };
            }
            Cmd::OfferFiles { sid, files } => {
                let provider = crate::files::FdFiles::new(files);
                if provider.is_empty() {
                    Ok(())
                } else {
                    self.svc.offer_files(sid, Arc::new(provider))
                }
            }
            Cmd::FsRequest { sid, req } => self.svc.command(Command::FileManager { sid, req }),
            Cmd::FsManagedOffer { sid, clip } => {
                return match self.svc.managed_remote_files(sid, clip) {
                    Ok(o) => {
                        let items = o.items().to_vec();
                        let key = crate::files::register(o);
                        json!({ "ok": { "key": key, "items": items } }).to_string()
                    }
                    Err(p) => err(p),
                };
            }
            Cmd::FsDownload {
                sid,
                clip,
                job_id,
                jobs,
            } => return self.fs_download(sid, clip, job_id, jobs),
            Cmd::FsUpload {
                sid,
                dest_dir,
                conflict,
                req,
                entries,
            } => return self.fs_upload(sid, dest_dir, conflict, req, entries),
            Cmd::FsOfferUpload { sid, entries } => return self.fs_offer_upload(sid, entries),
            Cmd::FsCancelJob { sid, job_id } => {
                if let Some((_, cancel)) = self.downloads.lock().unwrap().get(&job_id) {
                    let _ = cancel.send(true);
                }
                self.svc.command(Command::FileManager {
                    sid,
                    req: FsRequest::CancelJob { job_id },
                })
            }
            Cmd::FsSetRateLimit { sid, limit } => self.svc.command(Command::FileManager {
                sid,
                req: FsRequest::SetRateLimit { limit },
            }),
            Cmd::WatchPresence { targets } => {
                if self.is_lan {
                    return json!({ "ok": null }).to_string();
                }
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
                Ok(())
            }
            Cmd::Session(c) => {
                if let Command::TerminalClose { sid, term } = c
                    && let Some(q) = self.sessions.lock().unwrap().get(&sid)
                {
                    q.unbind(term);
                }
                if let Command::Disconnect { sid } = c {
                    if let Some(q) = self.sessions.lock().unwrap().remove(&sid) {
                        q.close();
                    }
                    self.cancel_downloads_for_session(sid);
                }
                self.svc.command(c)
            }
        };
        match r {
            Ok(()) => json!({ "ok": null }).to_string(),
            Err(p) => err(p),
        }
    }

    fn fs_download(
        &self,
        sid: u32,
        clip: u32,
        job_id: Option<u64>,
        jobs: Vec<crate::files::MobileDownloadTarget>,
    ) -> String {
        // 先接管所有 FD：即便后续检查失败或为空，drop 时也能立刻释放所有 FD 不泄漏
        let targets: Vec<(Vec<String>, u64, Option<u64>, std::fs::File)> = jobs
            .into_iter()
            .map(|j| {
                let file = unsafe { crate::files::file_from_fd(j.dest_fd) };
                (j.remote_path, j.size, j.mtime, file)
            })
            .collect();
        if targets.is_empty() {
            return err(Problem::failed("download target list is empty"));
        }
        let offer = match self.svc.managed_remote_files(sid, clip) {
            Ok(o) => o,
            Err(p) => return err(p),
        };
        let job_id = job_id.unwrap_or_else(|| self.next_job_id.fetch_add(1, Ordering::Relaxed));
        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.downloads
            .lock()
            .unwrap()
            .insert(job_id, (sid, cancel_tx));

        let events = self.events.clone();
        let downloads = self.downloads.clone();
        rt().spawn(async move {
            let events_for_task = events.clone();
            let res = tokio::task::spawn_blocking(move || {
                crate::files::run_download_job(sid, job_id, offer, targets, cancel_rx, move |v| {
                    events_for_task.push(v.to_string());
                });
            })
            .await;
            if let Err(e) = res {
                events.push(
                    json!({
                        "type": "fsDownloadProgress",
                        "sid": sid,
                        "jobId": job_id,
                        "fileName": "",
                        "doneFiles": 0,
                        "totalFiles": 0,
                        "doneBytes": 0,
                        "totalBytes": 0,
                        "speedBps": 0,
                        "state": "failed",
                        "error": format!("download task panicked: {e}"),
                    })
                    .to_string(),
                );
            }
            downloads.lock().unwrap().remove(&job_id);
        });
        json!({ "ok": { "jobId": job_id } }).to_string()
    }

    fn fs_upload(
        &self,
        sid: u32,
        dest_dir: String,
        conflict: FsConflict,
        req: u32,
        entries: Vec<crate::files::MobileUploadEntry>,
    ) -> String {
        let Some(opener) = crate::files::fd_opener() else {
            return err(Problem::failed("SAF bridge not initialized"));
        };
        let provider = crate::files::SafProvider::new(entries, opener);
        if provider.is_empty() {
            return err(Problem::failed("no valid upload files selected"));
        }
        if let Err(p) = self.svc.command(Command::FileManager {
            sid,
            req: FsRequest::PrepareUpload {
                req,
                dest_dir,
                conflict,
            },
        }) {
            return err(p);
        }
        let job_id = self.next_job_id.fetch_add(1, Ordering::Relaxed);
        match self
            .svc
            .offer_managed_files(sid, Arc::new(provider), job_id)
        {
            Ok(clip) => json!({ "ok": { "jobId": job_id, "clip": clip } }).to_string(),
            Err(p) => err(p),
        }
    }

    fn fs_offer_upload(&self, sid: u32, entries: Vec<crate::files::MobileUploadEntry>) -> String {
        let Some(opener) = crate::files::fd_opener() else {
            return err(Problem::failed("SAF bridge not initialized"));
        };
        let provider = crate::files::SafProvider::new(entries, opener);
        if provider.is_empty() {
            return err(Problem::failed("no valid upload files selected"));
        }
        let job_id = self.next_job_id.fetch_add(1, Ordering::Relaxed);
        match self
            .svc
            .offer_managed_files(sid, Arc::new(provider), job_id)
        {
            Ok(clip) => json!({ "ok": { "jobId": job_id, "clip": clip } }).to_string(),
            Err(p) => err(p),
        }
    }

    fn cancel_downloads_for_session(&self, sid: u32) {
        let downloads = self.downloads.lock().unwrap();
        for (_, (s, tx)) in downloads.iter() {
            if *s == sid {
                let _ = tx.send(true);
            }
        }
    }

    fn connect(&self, code: &str, mut opts: ConnectOptions) -> String {
        let target = if self.is_lan {
            opts.resume = None;
            code.trim().strip_prefix("airhand://lan/").unwrap_or(code.trim())
        } else {
            code
        };
        let queue = Arc::new(SessionQueue::default());
        let result = rt().block_on(
            self.svc
                .connect(target, opts, queue.clone(), Frontend::Browser),
        );
        match result {
            Ok(info) => {
                self.sessions.lock().unwrap().insert(info.sid, queue);
                json!({ "ok": info }).to_string()
            }
            Err(p) => err(p),
        }
    }
}

impl Drop for Ctl {
    fn drop(&mut self) {
        self.events.close();
        for (_, (_, tx)) in self.downloads.lock().unwrap().drain() {
            let _ = tx.send(true);
        }
        for (_, q) in self.sessions.lock().unwrap().drain() {
            q.close();
        }
    }
}

fn err(p: Problem) -> String {
    json!({ "err": p }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_parse() {
        // 和桌面版、网页版共用的命令样例（crates/airhand-link/tests/protocol.json）
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../airhand-link/tests/protocol.json")).unwrap();
        for c in fixture["commands"].as_array().unwrap() {
            let parsed: Cmd =
                serde_json::from_value(c.clone()).unwrap_or_else(|e| panic!("{c}: {e}"));
            assert!(matches!(parsed, Cmd::Session(_)), "{c}");
        }

        // connect：`code` 加上共用的连接选项（同一个样例）
        let mut connect = fixture["connectOptions"].clone();
        connect["cmd"] = json!("connect");
        connect["code"] = json!("123 456");
        let Cmd::Connect { code, opts } = serde_json::from_value(connect).unwrap() else {
            panic!("not a connect");
        };
        assert_eq!(code, "123 456");
        assert_eq!(
            opts,
            serde_json::from_value::<ConnectOptions>(fixture["connectOptions"].clone()).unwrap()
        );
        assert!(opts.audio && opts.resume.is_some_and(|r| r[15] == 16));
        // 第一次连：只有控制码
        let c: Cmd = serde_json::from_str(r#"{"cmd":"connect","code":"123456"}"#).unwrap();
        assert!(matches!(c, Cmd::Connect { opts, .. } if opts == ConnectOptions::default()));
        // Unlock 命令的 Debug 输出不得包含明文密码
        let u: Cmd = serde_json::from_str(r#"{"cmd":"unlock","sid":3,"password":"my-secret-pw"}"#).unwrap();
        assert!(!format!("{u:?}").contains("my-secret-pw"));
        // Privacy / SecurityConfig 与新版 ConnectOptions 解析
        let p: Cmd = serde_json::from_str(r#"{"cmd":"privacy","sid":3,"mode":"overlay","preset":"bsod"}"#).unwrap();
        assert!(matches!(
            p,
            Cmd::Session(Command::Privacy {
                sid: 3,
                mode: airhand_proto::session::PrivacyMode::Overlay,
                ref preset,
            }) if preset == "bsod"
        ));
        let sc: Cmd = serde_json::from_str(
            r#"{"cmd":"securityConfig","sid":3,"hostMute":true,"restoreAudioOnEnd":false,"lockOnEnd":true}"#,
        )
        .unwrap();
        assert!(matches!(
            sc,
            Cmd::Session(Command::SecurityConfig {
                sid: 3,
                host_mute: true,
                restore_audio_on_end: false,
                lock_on_end: true,
            })
        ));
        assert_eq!(opts.privacy_mode, airhand_proto::session::PrivacyMode::Overlay);
        assert_eq!(opts.privacy_preset, "black");
        assert!(opts.host_mute && opts.restore_audio_on_end && opts.lock_on_end);
    }

    #[test]
    fn device_actions_are_typed_and_require_a_host_key() {
        let mut cmd = json!({
            "cmd": "deviceAction", "code": "123456", "hostKey": "ab".repeat(32), "action": "lockScreen",
        });
        assert!(matches!(
            serde_json::from_value::<Cmd>(cmd.clone()).unwrap(),
            Cmd::DeviceAction {
                action: DeviceAction::LockScreen,
                resume: None,
                ..
            }
        ));
        cmd["action"] = json!("unknown");
        assert!(serde_json::from_value::<Cmd>(cmd.clone()).is_err());
        cmd["action"] = json!("shutdown");
        cmd["hostKey"] = json!(null);
        assert!(serde_json::from_value::<Cmd>(cmd).is_err());
    }

    #[test]
    fn bad_config_is_an_error() {
        let cfg = LinkSettings {
            server: "127.0.0.1:4433".into(),
            fingerprint: "zz".into(),
            trust: None,
            name: String::new(),
            os: String::new(),
            identity: None,
        };
        assert!(cfg.link(Arc::new(Queue::new(4))).is_err());
    }

    /// 第一次连上时记下的指纹：Kotlin 传回来的按服务器地址认，新记下的作为事件交给 Kotlin
    #[test]
    fn learned_fingerprint_roundtrip() {
        let cfg: LinkSettings = serde_json::from_str(&format!(
            r#"{{"server":" relay:4433 ","fingerprint":"","trust":{{"server":"relay:4433","fp":"{}"}}}}"#,
            "ab".repeat(32)
        ))
        .unwrap();
        let events = Arc::new(Queue::new(4));
        let link = cfg.link(events.clone()).unwrap();
        assert!(!link.pinned());
        let airhand_link::net::Trust::FirstUse(store) = &link.trust else {
            panic!("expected trust on first use");
        };
        assert_eq!(store.load("relay:4433"), Some([0xab; 32]));
        assert_eq!(store.load("other:4433"), None);
        store.save("other:4433", [1; 32]);
        let e: serde_json::Value =
            serde_json::from_str(&events.pop(Duration::ZERO).unwrap()).unwrap();
        assert_eq!(
            e,
            json!({ "type": "serverTrust", "server": "other:4433", "fp": "01".repeat(32) })
        );
        // 没有 trust 字段（之前的版本存的设置）也能用
        let old: LinkSettings =
            serde_json::from_str(r#"{"server":"relay:4433","fingerprint":""}"#).unwrap();
        assert!(old.trust.is_none());
    }

    #[test]
    fn invalid_code() {
        let ctl = Ctl::start(&LinkSettings {
            server: "127.0.0.1:1".into(),
            fingerprint: String::new(),
            trust: None,
            name: "test".into(),
            os: "test".into(),
            identity: Some("11".repeat(32)),
        })
        .unwrap();
        let r: serde_json::Value = serde_json::from_str(&ctl.call(
            r#"{"cmd":"connect","code":"12","resume":null,"settings":{"fps":30,"bitrateKbps":4000,"maxShort":1080,"adaptive":true,"codec":"h264"},"audio":false}"#,
        ))
        .unwrap();
        assert_eq!(r, json!({ "err": { "kind": "invalidCode" } }));
        // 没有这个会话
        let r: serde_json::Value =
            serde_json::from_str(&ctl.call(r#"{"cmd":"keyframe","sid":9}"#)).unwrap();
        assert_eq!(r, json!({ "err": { "kind": "noSession" } }));
        // 第一个事件是"正在连接服务器"
        let e: serde_json::Value =
            serde_json::from_str(&ctl.poll_event(Duration::from_secs(5)).unwrap()).unwrap();
        assert_eq!(
            e,
            json!({ "type": "server", "state": { "state": "connecting" } })
        );
    }

    #[test]
    fn file_manager_commands_parse() {
        let c: Cmd =
            serde_json::from_str(r#"{"cmd":"connect","code":"123456","fileTransfer":true}"#)
                .unwrap();
        assert!(matches!(c, Cmd::Connect { opts, .. } if opts.file_transfer && !opts.terminal));

        let r: Cmd = serde_json::from_str(
            r#"{"cmd":"fsRequest","sid":2,"req":{"type":"listDir","req":7,"path":"C:\\Users","cursor":"512"}}"#,
        )
        .unwrap();
        assert!(matches!(
            r,
            Cmd::FsRequest {
                sid: 2,
                req: FsRequest::ListDir { req: 7, .. }
            }
        ));

        let mo: Cmd =
            serde_json::from_str(r#"{"cmd":"fsManagedOffer","sid":2,"clip":4}"#).unwrap();
        assert!(matches!(mo, Cmd::FsManagedOffer { sid: 2, clip: 4 }));

        let dl: Cmd = serde_json::from_str(
            r#"{"cmd":"fsDownload","sid":2,"clip":4,"jobs":[{"remotePath":["a","b.txt"],"size":10,"mtime":123,"destFd":99}]}"#,
        )
        .unwrap();
        assert!(matches!(dl, Cmd::FsDownload { sid: 2, clip: 4, jobs, .. } if jobs.len() == 1));

        let ul: Cmd = serde_json::from_str(
            r#"{"cmd":"fsUpload","sid":2,"destDir":"D:\\Recv","conflict":"rename","req":9,"entries":[{"relativePath":["sub","pic.jpg"],"size":2048,"uri":"content://doc/1"}]}"#,
        )
        .unwrap();
        assert!(matches!(
            ul,
            Cmd::FsUpload {
                sid: 2,
                conflict: FsConflict::Rename,
                entries,
                ..
            } if entries.len() == 1 && entries[0].relative_path == vec!["sub", "pic.jpg"]
        ));

        let offer_ul: Cmd = serde_json::from_str(
            r#"{"cmd":"fsOfferUpload","sid":2,"entries":[{"relativePath":["pic.jpg"],"size":2048,"uri":"content://media/picker/1"}]}"#,
        )
        .unwrap();
        assert!(matches!(
            offer_ul,
            Cmd::FsOfferUpload { sid: 2, entries } if entries.len() == 1 && entries[0].relative_path == vec!["pic.jpg"]
        ));

        let cancel: Cmd =
            serde_json::from_str(r#"{"cmd":"fsCancelJob","sid":2,"jobId":42}"#).unwrap();
        assert!(matches!(cancel, Cmd::FsCancelJob { sid: 2, job_id: 42 }));

        let limit: Cmd =
            serde_json::from_str(r#"{"cmd":"fsSetRateLimit","sid":2,"limit":"5m"}"#).unwrap();
        assert!(matches!(
            limit,
            Cmd::FsSetRateLimit {
                sid: 2,
                limit: FileRateLimit::Limit5M
            }
        ));
    }

    #[test]
    fn lan_never_starts_relay_trust_or_presence() {
        let cfg: LinkSettings = serde_json::from_str(
            r#"{"server":"lan","name":"Phone","os":"Android 15"}"#,
        )
        .unwrap();
        let events = Arc::new(Queue::new(16));
        let link = cfg.link(events.clone()).unwrap();
        assert!(link.is_lan());
        assert!(events.pop(Duration::ZERO).is_none());

        let with_fp: LinkSettings = serde_json::from_str(
            r#"{"server":"lan","fingerprint":"0000000000000000000000000000000000000000000000000000000000000000"}"#,
        )
        .unwrap();
        assert!(with_fp.link(events.clone()).is_err());

        let with_trust: LinkSettings = serde_json::from_str(
            r#"{"server":"lan","trust":{"server":"lan","fp":"0000000000000000000000000000000000000000000000000000000000000000"}}"#,
        )
        .unwrap();
        assert!(with_trust.link(events).is_err());
    }
}
