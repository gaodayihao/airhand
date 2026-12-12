//! 独立文件管理器与传输限速协议（见三期实施计划 Task 1）。
//!
//! 目录浏览、新建、重命名、删除、下载/上传准备走 [`FsRequest`] / [`FsEvent`]
//! （包装在 `HostMsg::FileManager` / `ControllerMsg::FileManager`）；实际文件字节流
//! 复用 `crate::files` 的 `Offer / Fetch / Credit / SessionLane::File`（通过 `job_id` 与剪贴板隔离）。

use minicbor::{Decode, Encode};
use serde::{Deserialize, Serialize};

use crate::SessionLane;
use crate::cbor::open_enum;
use crate::files::{FileError, FileKind};

open_enum! {
    /// 远端/本地常用根目录类型
    pub enum FsRootKind {
        Desktop = 0 => "desktop",
        Documents = 1 => "documents",
        Downloads = 2 => "downloads",
        Home = 3 => "home",
        Drive = 4 => "drive",
        Volume = 5 => "volume",
    }
}

open_enum! {
    /// 文件名冲突处理策略
    #[derive(Default)]
    pub enum FsConflict {
        #[default]
        Overwrite = 0 => "overwrite",
        Skip = 1 => "skip",
        Rename = 2 => "rename",
    }
}

open_enum! {
    /// 文件背景流限速档位（同步作用于剪贴板与独立文件浏览器）
    #[derive(Default)]
    pub enum FileRateLimit {
        #[default]
        Auto = 0 => "auto",
        Limit2M = 1 => "2m",
        Limit5M = 2 => "5m",
        Limit10M = 3 => "10m",
        Unlimited = 4 => "unlimited",
    }
}

open_enum! {
    /// 远端文件操作错误码
    pub enum FsError {
        NotFound = 0 => "notFound",
        Denied = 1 => "denied",
        AlreadyExists = 2 => "alreadyExists",
        NotEmpty = 3 => "notEmpty",
        InvalidPath = 4 => "invalidPath",
        Io = 5 => "io",
        Busy = 6 => "busy",
        TooLarge = 7 => "tooLarge",
        Unsupported = 8 => "unsupported",
        Cancelled = 9 => "cancelled",
    }
}

open_enum! {
    /// 传输任务状态
    pub enum FsTransferState {
        Active = 0 => "active",
        Completed = 1 => "completed",
        Cancelled = 2 => "cancelled",
        Failed = 3 => "failed",
    }
}

open_enum! {
    /// 文件流传输方向（本端视角）
    pub enum TransferDirection {
        Send = 0 => "send",
        Receive = 1 => "receive",
    }
}

/// 根目录入口（盘符、常用目录）
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FsRoot {
    #[n(0)]
    pub id: String,
    #[n(1)]
    pub name: String,
    #[n(2)]
    pub path: String,
    #[n(3)]
    pub kind: FsRootKind,
    #[n(4)]
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[n(5)]
    #[serde(default)]
    pub free_bytes: Option<u64>,
}

/// 单个目录内的条目（单层名称，减少线上传输冗余）
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FsEntry {
    #[n(0)]
    pub name: String,
    #[n(1)]
    pub kind: FileKind,
    #[n(2)]
    pub size: u64,
    #[n(3)]
    #[serde(default)]
    pub mtime: Option<u64>,
    #[n(4)]
    #[serde(default)]
    pub readonly: bool,
}

/// 单文件实时传输进度事件（悬浮进度卡片与文件队列共用）
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TransferProgress {
    #[n(0)]
    pub clip: u32,
    #[n(1)]
    pub fetch: u32,
    #[n(2)]
    #[serde(default)]
    pub job_id: Option<u64>,
    #[n(3)]
    pub direction: TransferDirection,
    #[n(4)]
    pub file_name: String,
    #[n(5)]
    pub done_bytes: u64,
    #[n(6)]
    pub total_bytes: u64,
    #[n(7)]
    pub speed_bps: u64,
    #[n(8)]
    pub state: FsTransferState,
    #[n(9)]
    #[serde(default)]
    pub error: Option<FileError>,
}

/// 控制端 → 被控端的文件管理请求
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum FsRequest {
    #[n(0)]
    ListRoots {
        #[n(0)]
        req: u32,
    },
    #[n(1)]
    ListDir {
        #[n(0)]
        req: u32,
        #[n(1)]
        path: String,
        #[n(2)]
        #[serde(default)]
        cursor: Option<String>,
    },
    #[n(2)]
    Mkdir {
        #[n(0)]
        req: u32,
        #[n(1)]
        parent: String,
        #[n(2)]
        name: String,
    },
    #[n(3)]
    Rename {
        #[n(0)]
        req: u32,
        #[n(1)]
        path: String,
        #[n(2)]
        new_name: String,
    },
    #[n(4)]
    Delete {
        #[n(0)]
        req: u32,
        #[n(1)]
        paths: Vec<String>,
    },
    /// 选中远端多个文件或目录准备下载：被控端校验后发出独立 `FileMsg::Offer` 并回传 `DownloadPrepared`
    #[n(5)]
    PrepareDownload {
        #[n(0)]
        req: u32,
        #[n(1)]
        paths: Vec<String>,
    },
    /// 登记上传目标目录与冲突策略，随后控制端用独立 `Files::offer_managed` 发出清单
    #[n(6)]
    PrepareUpload {
        #[n(0)]
        req: u32,
        #[n(1)]
        dest_dir: String,
        #[n(2)]
        conflict: FsConflict,
    },
    #[n(7)]
    CancelJob {
        #[n(0)]
        job_id: u64,
    },
    #[n(8)]
    SetRateLimit {
        #[n(0)]
        limit: FileRateLimit,
    },
}

/// 被控端 → 控制端的文件管理事件
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum FsEvent {
    #[n(0)]
    Roots {
        #[n(0)]
        req: u32,
        #[n(1)]
        roots: Vec<FsRoot>,
        #[n(2)]
        #[serde(default)]
        error: Option<FsError>,
        #[n(3)]
        #[serde(default)]
        detail: Option<String>,
    },
    #[n(1)]
    DirPage {
        #[n(0)]
        req: u32,
        #[n(1)]
        path: String,
        #[n(2)]
        #[serde(default)]
        parent: Option<String>,
        #[n(3)]
        entries: Vec<FsEntry>,
        #[n(4)]
        #[serde(default)]
        next_cursor: Option<String>,
        #[n(5)]
        total: u32,
        #[n(6)]
        #[serde(default)]
        error: Option<FsError>,
        #[n(7)]
        #[serde(default)]
        detail: Option<String>,
    },
    #[n(2)]
    OpResult {
        #[n(0)]
        req: u32,
        #[n(1)]
        ok: bool,
        #[n(2)]
        #[serde(default)]
        error: Option<FsError>,
        #[n(3)]
        #[serde(default)]
        detail: Option<String>,
    },
    #[n(3)]
    DownloadPrepared {
        #[n(0)]
        req: u32,
        #[n(1)]
        clip: u32,
        #[n(2)]
        total_files: u32,
        #[n(3)]
        total_bytes: u64,
        #[n(4)]
        #[serde(default)]
        error: Option<FsError>,
        #[n(5)]
        #[serde(default)]
        detail: Option<String>,
    },
    #[n(4)]
    UploadProgress {
        #[n(0)]
        job_id: u64,
        #[n(1)]
        file_name: String,
        #[n(2)]
        done_files: u32,
        #[n(3)]
        total_files: u32,
        #[n(4)]
        done_bytes: u64,
        #[n(5)]
        total_bytes: u64,
        #[n(6)]
        speed_bps: u64,
        #[n(7)]
        state: FsTransferState,
        #[n(8)]
        #[serde(default)]
        error: Option<FsError>,
    },
    #[n(5)]
    RateLimitState {
        #[n(0)]
        limit: FileRateLimit,
    },
}

impl FsRequest {
    /// 大批量路径请求走大块通道，避免超过控制通道 64 KiB 帧上限；其余走控制通道
    pub fn lane(&self) -> SessionLane {
        match self {
            FsRequest::PrepareDownload { paths, .. } | FsRequest::Delete { paths, .. }
                if paths.len() > 32 =>
            {
                SessionLane::Bulk
            }
            _ => SessionLane::Control,
        }
    }
}

impl FsEvent {
    /// 目录分页与根目录列表可能较大，走大块通道；其余状态与操作回执走控制通道
    pub fn lane(&self) -> SessionLane {
        match self {
            FsEvent::Roots { .. } | FsEvent::DirPage { .. } => SessionLane::Bulk,
            FsEvent::OpResult { .. }
            | FsEvent::DownloadPrepared { .. }
            | FsEvent::UploadProgress { .. }
            | FsEvent::RateLimitState { .. } => SessionLane::Control,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fs_requests_roundtrip_and_pick_lanes() {
        let many_paths: Vec<String> = (0..33).map(|i| format!("C:\\tmp\\f{i}")).collect();
        let cases = [
            (FsRequest::ListRoots { req: 1 }, SessionLane::Control),
            (
                FsRequest::ListDir {
                    req: 2,
                    path: "C:\\Users".into(),
                    cursor: Some("512".into()),
                },
                SessionLane::Control,
            ),
            (
                FsRequest::Mkdir {
                    req: 3,
                    parent: "C:\\Users".into(),
                    name: "docs".into(),
                },
                SessionLane::Control,
            ),
            (
                FsRequest::Rename {
                    req: 4,
                    path: "C:\\Users\\a.txt".into(),
                    new_name: "b.txt".into(),
                },
                SessionLane::Control,
            ),
            (
                FsRequest::Delete {
                    req: 5,
                    paths: vec!["C:\\Users\\b.txt".into()],
                },
                SessionLane::Control,
            ),
            (
                FsRequest::Delete {
                    req: 6,
                    paths: many_paths.clone(),
                },
                SessionLane::Bulk,
            ),
            (
                FsRequest::PrepareDownload {
                    req: 7,
                    paths: vec!["C:\\Users\\c.zip".into()],
                },
                SessionLane::Control,
            ),
            (
                FsRequest::PrepareDownload {
                    req: 8,
                    paths: many_paths,
                },
                SessionLane::Bulk,
            ),
            (
                FsRequest::PrepareUpload {
                    req: 9,
                    dest_dir: "C:\\Upload".into(),
                    conflict: FsConflict::Rename,
                },
                SessionLane::Control,
            ),
            (FsRequest::CancelJob { job_id: 99 }, SessionLane::Control),
            (
                FsRequest::SetRateLimit {
                    limit: FileRateLimit::Limit5M,
                },
                SessionLane::Control,
            ),
        ];

        for (req, expected_lane) in cases {
            assert_eq!(req.lane(), expected_lane);
            let wire = minicbor::to_vec(&req).unwrap();
            let back: FsRequest = minicbor::decode(&wire).unwrap();
            assert_eq!(back, req);
            let json = serde_json::to_value(&req).unwrap();
            let from_json: FsRequest = serde_json::from_value(json).unwrap();
            assert_eq!(from_json, req);
        }
    }

    #[test]
    fn fs_events_roundtrip_and_pick_lanes() {
        let cases = [
            (
                FsEvent::Roots {
                    req: 1,
                    roots: vec![FsRoot {
                        id: "c".into(),
                        name: "Local Disk (C:)".into(),
                        path: "C:\\".into(),
                        kind: FsRootKind::Drive,
                        total_bytes: Some(500_000_000_000),
                        free_bytes: Some(120_000_000_000),
                    }],
                    error: None,
                    detail: None,
                },
                SessionLane::Bulk,
            ),
            (
                FsEvent::DirPage {
                    req: 2,
                    path: "C:\\".into(),
                    parent: None,
                    entries: vec![FsEntry {
                        name: "Users".into(),
                        kind: FileKind::Dir,
                        size: 0,
                        mtime: Some(1_700_000_000_000),
                        readonly: false,
                    }],
                    next_cursor: Some("512".into()),
                    total: 1000,
                    error: None,
                    detail: None,
                },
                SessionLane::Bulk,
            ),
            (
                FsEvent::OpResult {
                    req: 3,
                    ok: false,
                    error: Some(FsError::Denied),
                    detail: Some("access denied".into()),
                },
                SessionLane::Control,
            ),
            (
                FsEvent::DownloadPrepared {
                    req: 4,
                    clip: 7,
                    total_files: 3,
                    total_bytes: 1024,
                    error: None,
                    detail: None,
                },
                SessionLane::Control,
            ),
            (
                FsEvent::UploadProgress {
                    job_id: 12,
                    file_name: "demo.iso".into(),
                    done_files: 1,
                    total_files: 2,
                    done_bytes: 512,
                    total_bytes: 1024,
                    speed_bps: 2048,
                    state: FsTransferState::Active,
                    error: None,
                },
                SessionLane::Control,
            ),
            (
                FsEvent::RateLimitState {
                    limit: FileRateLimit::Auto,
                },
                SessionLane::Control,
            ),
        ];

        for (ev, expected_lane) in cases {
            assert_eq!(ev.lane(), expected_lane);
            let wire = minicbor::to_vec(&ev).unwrap();
            let back: FsEvent = minicbor::decode(&wire).unwrap();
            assert_eq!(back, ev);
            let json = serde_json::to_value(&ev).unwrap();
            let from_json: FsEvent = serde_json::from_value(json).unwrap();
            assert_eq!(from_json, ev);
        }
    }

    #[test]
    fn transfer_progress_roundtrip() {
        let p = TransferProgress {
            clip: 5,
            fetch: 9,
            job_id: Some(42),
            direction: TransferDirection::Send,
            file_name: "archive.tar.gz".into(),
            done_bytes: 64 * 1024,
            total_bytes: 128 * 1024,
            speed_bps: 10_000_000,
            state: FsTransferState::Active,
            error: None,
        };
        let wire = minicbor::to_vec(&p).unwrap();
        let back: TransferProgress = minicbor::decode(&wire).unwrap();
        assert_eq!(back, p);
        let json = serde_json::to_value(&p).unwrap();
        let from_json: TransferProgress = serde_json::from_value(json).unwrap();
        assert_eq!(from_json, p);
    }
}
