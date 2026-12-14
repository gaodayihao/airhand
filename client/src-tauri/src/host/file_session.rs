//! 无画面独立文件传输会话（`admitted.file_transfer == true`，见三期实施计划 Task 3）。
//!
//! 不采集屏幕、不采集声音、不触发自动静音、不启用防窥遮罩、不触发结束锁屏；
//! 仅发送精简 `HostHello` 并通过 [`FileManagerService`] 提供安全的目录浏览与双向传输能力。

use std::net::IpAddr;
use std::sync::Arc;

use airhand_link::files::{Files, RemoteOffer};
use airhand_link::host::{Acks, Admitted, Outbox, Platform, Request, Start};
use airhand_proto::fs::FsEvent;
use airhand_proto::session::{HostHello, HostMsg};
use anyhow::{Result, bail};
use tokio::sync::watch;
use tracing::info;

use super::file_manager::{self, FileManagerService};
use super::gate::DesktopGate;
use super::power;
use crate::config;

/// 无画面文件会话：没有视频确认，默认 `flow_snapshot()` 为非活跃，让 `FilePacer` 跑满带宽。
struct NoVideo;

impl Acks for NoVideo {
    fn ack(&self, _stream: u8, _seq: u32, _arrived: u64) {}
}

pub enum FileSessionEvent {
    Disabled,
    ManagedOffer(RemoteOffer),
}

pub struct FileSession {
    session_id: u64,
    out: Outbox,
    /// 控制端确认握手后才在托盘与状态中公布（同 `Desktop::identity` / `TerminalSession::identity`）
    identity: Option<(Arc<DesktopGate>, IpAddr, Admitted)>,
    allowed: watch::Receiver<bool>,
    file_manager: FileManagerService,
    hud_task: Option<tokio::task::JoinHandle<()>>,
    _up: Option<power::StayUp>,
}

impl FileSession {
    pub fn new(
        session_id: u64,
        out: Outbox,
        files: Option<Files>,
        identity: (Arc<DesktopGate>, IpAddr, Admitted),
    ) -> Self {
        let hud_task = files
            .as_ref()
            .map(|f| crate::transfer_hud::watch_host_files(f.clone()));
        let file_manager = FileManagerService::new(session_id, out.clone(), files);
        Self {
            session_id,
            out,
            identity: Some(identity),
            allowed: file_manager::subscribe_allowed(),
            file_manager,
            hud_task,
            _up: None,
        }
    }
}

async fn wait_disabled(allowed: &mut watch::Receiver<bool>) {
    loop {
        if !*allowed.borrow_and_update() {
            return;
        }
        if allowed.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

impl Platform for FileSession {
    type Event = FileSessionEvent;

    fn acks(&self) -> Arc<dyn Acks> {
        Arc::new(NoVideo)
    }

    fn confirmed(&mut self) {
        if let Some((gate, ip, admitted)) = self.identity.take() {
            gate.admitted(self.session_id, ip, &admitted);
        }
    }

    async fn start(&mut self, _start: Start) -> Result<()> {
        self._up = Some(power::stay_up());
        let (hostname, os) = crate::sysinfo::host_identity();
        info!(session_id = self.session_id, "headless file session starting");
        self.out.send(&HostMsg::Hello(HostHello {
            hostname,
            os,
            version: config::VERSION.to_string(),
            displays: Vec::new(),
            current_display: 0,
            codecs: Vec::new(),
            platform: super::session::PLATFORM,
            touch: false,
            actions: Vec::new(),
            shown: Vec::new(),
            streams: 0,
            capture_method: None,
            key_locks: false,
        }))?;
        self.out.send(&HostMsg::FileManager(Some(
            FsEvent::RateLimitState {
                limit: self.file_manager.current_rate_limit(),
            },
        )))?;
        Ok(())
    }

    async fn request(&mut self, req: Request) -> Result<()> {
        if let Request::FileManager(fs_req) = req {
            self.file_manager.handle_request(fs_req).await?;
        }
        Ok(())
    }

    async fn next_event(&mut self) -> Self::Event {
        tokio::select! {
            () = wait_disabled(&mut self.allowed) => FileSessionEvent::Disabled,
            offer = self.file_manager.next_event() => FileSessionEvent::ManagedOffer(offer),
        }
    }

    async fn event(
        &mut self,
        event: Self::Event,
    ) -> Result<Option<airhand_proto::session::ByeReason>> {
        match event {
            FileSessionEvent::Disabled => {
                bail!("standalone file transfer was turned off on this computer")
            }
            FileSessionEvent::ManagedOffer(offer) => {
                self.file_manager.handle_managed_offer(offer);
                Ok(None)
            }
        }
    }

    async fn stop(mut self) {
        if let Some(t) = self.hud_task.take() {
            t.abort();
        }
        self.file_manager.stop().await;
    }
}
