//! 游标分页目录遍历与快照缓存（见三期实施计划 Task 3）。
//!
//! 单页上限 512 项，后台生成快照缓存（TTL 60s）按 `cursor` 翻页，避免万级目录阻塞 `SessionLane::Control`。

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use airhand_link::console::LocalDirPage;
use airhand_proto::files::FileKind;
use airhand_proto::fs::{FsEntry, FsError, FsEvent};

use super::{map_io_error, resolve_existing_dir, strip_verbatim_prefix};

pub const PAGE_SIZE: usize = 512;
const SNAPSHOT_TTL: Duration = Duration::from_secs(60);
const MAX_SNAPSHOTS: usize = 16;

struct Snapshot {
    path: PathBuf,
    display_path: String,
    parent: Option<String>,
    entries: Vec<FsEntry>,
    created_at: Instant,
}

#[derive(Default)]
pub(crate) struct ListingCache {
    snapshots: HashMap<String, Snapshot>,
    next_token: u64,
}

impl ListingCache {
    pub(crate) async fn list_dir(
        &mut self,
        req: u32,
        path: String,
        cursor: Option<String>,
    ) -> FsEvent {
        self.prune_expired();

        match cursor {
            None => self.list_first_page(req, path).await,
            Some(c) => self.list_next_page(req, path, &c).await,
        }
    }

    /// 同步分页列目录（供控制端本地 `LocalFsHost` 在 `spawn_blocking` 中调用）。
    pub(crate) fn list_dir_sync(
        &mut self,
        path: &str,
        cursor: Option<&str>,
    ) -> Result<LocalDirPage, (FsError, String)> {
        self.prune_expired();
        match cursor {
            None => {
                let (canonical, display_path, parent, entries) = scan_dir(path)?;
                Ok(self.build_first_page(canonical, display_path, parent, entries))
            }
            Some(c) => {
                let (token, offset) = parse_cursor(c).ok_or_else(|| {
                    (
                        FsError::InvalidPath,
                        format!("malformed directory cursor: {c:?}"),
                    )
                })?;
                if let Some(page) = self.page_from_snapshot(token, offset) {
                    return Ok(page);
                }
                let (canonical, display_path, parent, entries) = scan_dir(path)?;
                Ok(self.build_offset_page(canonical, display_path, parent, entries, offset))
            }
        }
    }

    pub(crate) fn invalidate(&mut self, dir: &Path) {
        self.snapshots.retain(|_, snap| snap.path != dir);
    }

    fn prune_expired(&mut self) {
        let now = Instant::now();
        self.snapshots
            .retain(|_, snap| now.saturating_duration_since(snap.created_at) < SNAPSHOT_TTL);
    }

    fn build_first_page(
        &mut self,
        canonical: PathBuf,
        display_path: String,
        parent: Option<String>,
        entries: Vec<FsEntry>,
    ) -> LocalDirPage {
        let total = u32::try_from(entries.len()).unwrap_or(u32::MAX);
        if entries.len() <= PAGE_SIZE {
            return LocalDirPage {
                path: display_path,
                parent,
                entries,
                next_cursor: None,
                total,
            };
        }
        let page = entries[..PAGE_SIZE].to_vec();
        let token = self.insert_snapshot(Snapshot {
            path: canonical,
            display_path: display_path.clone(),
            parent: parent.clone(),
            entries,
            created_at: Instant::now(),
        });
        LocalDirPage {
            path: display_path,
            parent,
            entries: page,
            next_cursor: Some(format!("{token}:{PAGE_SIZE}")),
            total,
        }
    }

    fn page_from_snapshot(&mut self, token: &str, offset: usize) -> Option<LocalDirPage> {
        let snap = self.snapshots.get(token)?;
        let total = u32::try_from(snap.entries.len()).unwrap_or(u32::MAX);
        let start = offset.min(snap.entries.len());
        let end = (start + PAGE_SIZE).min(snap.entries.len());
        let page = snap.entries[start..end].to_vec();
        let display_path = snap.display_path.clone();
        let parent = snap.parent.clone();
        let next_cursor = (end < snap.entries.len()).then(|| format!("{token}:{end}"));
        if next_cursor.is_none() {
            self.snapshots.remove(token);
        }
        Some(LocalDirPage {
            path: display_path,
            parent,
            entries: page,
            next_cursor,
            total,
        })
    }

    fn build_offset_page(
        &mut self,
        canonical: PathBuf,
        display_path: String,
        parent: Option<String>,
        entries: Vec<FsEntry>,
        offset: usize,
    ) -> LocalDirPage {
        let total = u32::try_from(entries.len()).unwrap_or(u32::MAX);
        let start = offset.min(entries.len());
        let end = (start + PAGE_SIZE).min(entries.len());
        let page = entries[start..end].to_vec();
        let next_cursor = if end < entries.len() {
            let new_token = self.insert_snapshot(Snapshot {
                path: canonical,
                display_path: display_path.clone(),
                parent: parent.clone(),
                entries,
                created_at: Instant::now(),
            });
            Some(format!("{new_token}:{end}"))
        } else {
            None
        };
        LocalDirPage {
            path: display_path,
            parent,
            entries: page,
            next_cursor,
            total,
        }
    }

    async fn list_first_page(&mut self, req: u32, raw_path: String) -> FsEvent {
        let scanned = tokio::task::spawn_blocking(move || scan_dir(&raw_path)).await;
        match scanned {
            Ok(Ok((canonical, display_path, parent, entries))) => {
                let page = self.build_first_page(canonical, display_path, parent, entries);
                FsEvent::DirPage {
                    req,
                    path: page.path,
                    parent: page.parent,
                    entries: page.entries,
                    next_cursor: page.next_cursor,
                    total: page.total,
                    error: None,
                    detail: None,
                }
            }
            Ok(Err((error, detail))) => FsEvent::DirPage {
                req,
                path: String::new(),
                parent: None,
                entries: Vec::new(),
                next_cursor: None,
                total: 0,
                error: Some(error),
                detail: Some(detail),
            },
            Err(e) => FsEvent::DirPage {
                req,
                path: String::new(),
                parent: None,
                entries: Vec::new(),
                next_cursor: None,
                total: 0,
                error: Some(FsError::Io),
                detail: Some(format!("list_dir task panicked: {e}")),
            },
        }
    }

    async fn list_next_page(&mut self, req: u32, raw_path: String, cursor: &str) -> FsEvent {
        let Some((token, offset)) = parse_cursor(cursor) else {
            return FsEvent::DirPage {
                req,
                path: raw_path,
                parent: None,
                entries: Vec::new(),
                next_cursor: None,
                total: 0,
                error: Some(FsError::InvalidPath),
                detail: Some(format!("malformed directory cursor: {cursor:?}")),
            };
        };

        if let Some(page) = self.page_from_snapshot(token, offset) {
            return FsEvent::DirPage {
                req,
                path: page.path,
                parent: page.parent,
                entries: page.entries,
                next_cursor: page.next_cursor,
                total: page.total,
                error: None,
                detail: None,
            };
        }

        // 快照过期或被淘汰时按路径重新扫描并从 `offset` 切片续传
        let scanned = tokio::task::spawn_blocking(move || scan_dir(&raw_path)).await;
        match scanned {
            Ok(Ok((canonical, display_path, parent, entries))) => {
                let page =
                    self.build_offset_page(canonical, display_path, parent, entries, offset);
                FsEvent::DirPage {
                    req,
                    path: page.path,
                    parent: page.parent,
                    entries: page.entries,
                    next_cursor: page.next_cursor,
                    total: page.total,
                    error: None,
                    detail: None,
                }
            }
            Ok(Err((error, detail))) => FsEvent::DirPage {
                req,
                path: String::new(),
                parent: None,
                entries: Vec::new(),
                next_cursor: None,
                total: 0,
                error: Some(error),
                detail: Some(detail),
            },
            Err(e) => FsEvent::DirPage {
                req,
                path: String::new(),
                parent: None,
                entries: Vec::new(),
                next_cursor: None,
                total: 0,
                error: Some(FsError::Io),
                detail: Some(format!("list_dir task panicked: {e}")),
            },
        }
    }

    fn insert_snapshot(&mut self, snapshot: Snapshot) -> String {
        if self.snapshots.len() >= MAX_SNAPSHOTS
            && let Some(oldest_key) = self
                .snapshots
                .iter()
                .min_by_key(|(_, s)| s.created_at)
                .map(|(k, _)| k.clone())
        {
            self.snapshots.remove(&oldest_key);
        }
        self.next_token = self.next_token.wrapping_add(1).max(1);
        let token = self.next_token.to_string();
        self.snapshots.insert(token.clone(), snapshot);
        token
    }
}

fn parse_cursor(cursor: &str) -> Option<(&str, usize)> {
    let (token, off_str) = cursor.split_once(':')?;
    if token.is_empty() {
        return None;
    }
    let offset = off_str.parse::<usize>().ok()?;
    Some((token, offset))
}

fn scan_dir(
    raw_path: &str,
) -> Result<(PathBuf, String, Option<String>, Vec<FsEntry>), (FsError, String)> {
    let dir = resolve_existing_dir(raw_path)?;
    let display_path = strip_verbatim_prefix(&dir);
    let parent = dir.parent().map(strip_verbatim_prefix);

    let read = std::fs::read_dir(&dir)
        .map_err(|e| (map_io_error(&e), format!("read_dir {}: {e}", dir.display())))?;

    let mut entries = Vec::new();
    for item in read {
        let Ok(item) = item else { continue };
        let Some(name) = item.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Ok(meta) = std::fs::symlink_metadata(item.path()) else {
            continue;
        };
        let ft = meta.file_type();
        let kind = if ft.is_symlink() {
            FileKind::Link
        } else if ft.is_dir() {
            FileKind::Dir
        } else {
            FileKind::File
        };
        let size = if kind == FileKind::File {
            meta.len()
        } else {
            0
        };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| u64::try_from(d.as_millis()).ok());
        let readonly = meta.permissions().readonly();
        entries.push(FsEntry {
            name,
            kind,
            size,
            mtime,
            readonly,
        });
    }

    entries.sort_by(compare_entry);
    Ok((dir, display_path, parent, entries))
}

fn compare_entry(a: &FsEntry, b: &FsEntry) -> Ordering {
    let a_dir = a.kind == FileKind::Dir;
    let b_dir = b.kind == FileKind::Dir;
    match (a_dir, b_dir) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => a
            .name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "airhand-fm-list-{name}-{}-{}",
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

    #[tokio::test]
    async fn cursor_pagination_reads_all_entries_continuously() {
        let tmp = TempDir::new("paging");
        let total_entries = PAGE_SIZE + 137;
        for i in 0..total_entries {
            std::fs::write(tmp.0.join(format!("file_{i:04}.txt")), b"x").unwrap();
        }
        let dir_str = strip_verbatim_prefix(&tmp.0);
        let mut cache = ListingCache::default();

        let FsEvent::DirPage {
            entries: p1,
            next_cursor: c1,
            total,
            error,
            ..
        } = cache.list_dir(1, dir_str.clone(), None).await
        else {
            panic!("expected DirPage");
        };
        assert_eq!(error, None);
        assert_eq!(total as usize, total_entries);
        assert_eq!(p1.len(), PAGE_SIZE);
        let c1 = c1.expect("first page must return cursor");

        let FsEvent::DirPage {
            entries: p2,
            next_cursor: c2,
            error,
            ..
        } = cache.list_dir(2, dir_str, Some(c1)).await
        else {
            panic!("expected DirPage");
        };
        assert_eq!(error, None);
        assert_eq!(p2.len(), 137);
        assert_eq!(c2, None);

        let mut names: Vec<String> = p1.into_iter().chain(p2).map(|e| e.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), total_entries);
    }
}
