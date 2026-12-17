//! 本地桌面缩略图与缩略图风格持久化。
//!
//! 控制端 WebView 启用了 `.incognito(true)` 并在关窗时销毁临时数据目录，
//! 因此缩略图不能只存在 `localStorage` 里；这里统一落盘到用户可写的本地应用数据目录。

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_THUMBS: usize = 12;
const MAX_THUMB_BYTES: usize = 2 * 1024 * 1024;
const STYLE_FILE: &str = "style.txt";
const THUMB_EXT: &str = "dat";

pub fn sanitize_style(style: &str) -> &'static str {
    match style.trim() {
        "painting" => "painting",
        "frosted" => "frosted",
        "original" => "original",
        _ => "painting",
    }
}

fn valid_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())
}

fn valid_data_url(data_url: &str) -> bool {
    data_url.starts_with("data:image/") && data_url.len() <= MAX_THUMB_BYTES
}

pub fn thumbs_dir() -> Option<PathBuf> {
    #[cfg(all(windows, not(test)))]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(local).join("Airhand").join("thumbs"));
        }
        let exe = std::env::current_exe().ok()?;
        Some(exe.parent()?.join("thumbs"))
    }
    #[cfg(all(not(windows), not(test)))]
    {
        let base = dirs::data_local_dir().or_else(dirs::config_dir)?;
        #[cfg(target_os = "macos")]
        let dir = base.join("app.airhand.client");
        #[cfg(not(target_os = "macos"))]
        let dir = base.join("airhand");
        Some(dir.join("thumbs"))
    }
    #[cfg(test)]
    {
        None
    }
}

fn write_atomic(path: &Path, content: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, content.as_bytes())?;
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

pub fn load_thumb_style() -> String {
    let Some(dir) = thumbs_dir() else {
        return "painting".to_string();
    };
    load_thumb_style_in(&dir)
}

pub(crate) fn load_thumb_style_in(dir: &Path) -> String {
    let Ok(raw) = fs::read_to_string(dir.join(STYLE_FILE)) else {
        return "painting".to_string();
    };
    sanitize_style(&raw).to_string()
}

pub fn save_thumb_style(style: &str) -> io::Result<()> {
    let Some(dir) = thumbs_dir() else {
        return Ok(());
    };
    save_thumb_style_in(&dir, style)
}

pub(crate) fn save_thumb_style_in(dir: &Path, style: &str) -> io::Result<()> {
    write_atomic(&dir.join(STYLE_FILE), sanitize_style(style))
}

fn list_thumb_files(dir: &Path) -> Vec<(String, PathBuf, SystemTime)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some(THUMB_EXT) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !valid_code(stem) {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        items.push((stem.to_string(), path, modified));
    }
    items.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.0.cmp(&a.0)));
    items
}

pub fn load_device_thumbs() -> HashMap<String, String> {
    let Some(dir) = thumbs_dir() else {
        return HashMap::new();
    };
    load_device_thumbs_in(&dir)
}

pub(crate) fn load_device_thumbs_in(dir: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (code, path, _) in list_thumb_files(dir).into_iter().take(MAX_THUMBS) {
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        if valid_data_url(&content) {
            out.insert(code, content);
        }
    }
    out
}

pub fn save_device_thumb(code: &str, data_url: &str) -> io::Result<()> {
    let Some(dir) = thumbs_dir() else {
        return Ok(());
    };
    save_device_thumb_in(&dir, code, data_url)
}

pub(crate) fn save_device_thumb_in(dir: &Path, code: &str, data_url: &str) -> io::Result<()> {
    if !valid_code(code) || !valid_data_url(data_url) {
        return Ok(());
    }
    write_atomic(&dir.join(format!("{code}.{THUMB_EXT}")), data_url)?;
    for (_, path, _) in list_thumb_files(dir).into_iter().skip(MAX_THUMBS) {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

pub fn remove_device_thumb(code: &str) -> io::Result<()> {
    let Some(dir) = thumbs_dir() else {
        return Ok(());
    };
    remove_device_thumb_in(&dir, code)
}

pub(crate) fn remove_device_thumb_in(dir: &Path, code: &str) -> io::Result<()> {
    if !valid_code(code) {
        return Ok(());
    }
    match fs::remove_file(dir.join(format!("{code}.{THUMB_EXT}"))) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir() -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "airhand-thumbs-test-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn thumb_style_roundtrip_and_fallback() {
        let dir = temp_dir();
        assert_eq!(load_thumb_style_in(&dir), "painting");

        save_thumb_style_in(&dir, "frosted").unwrap();
        assert_eq!(load_thumb_style_in(&dir), "frosted");

        save_thumb_style_in(&dir, "original").unwrap();
        assert_eq!(load_thumb_style_in(&dir), "original");

        save_thumb_style_in(&dir, "invalid-style").unwrap();
        assert_eq!(load_thumb_style_in(&dir), "painting");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn device_thumbs_roundtrip_validation_and_eviction() {
        let dir = temp_dir();

        save_device_thumb_in(&dir, "../evil", "data:image/webp;base64,AAAA").unwrap();
        save_device_thumb_in(&dir, "12345", "data:image/webp;base64,AAAA").unwrap();
        save_device_thumb_in(&dir, "100001", "not-an-image").unwrap();
        assert!(load_device_thumbs_in(&dir).is_empty());

        save_device_thumb_in(&dir, "100001", "data:image/webp;base64,AAAA").unwrap();
        save_device_thumb_in(&dir, "100002", "data:image/png;base64,BBBB").unwrap();
        let loaded = load_device_thumbs_in(&dir);
        assert_eq!(loaded.get("100001").map(String::as_str), Some("data:image/webp;base64,AAAA"));
        assert_eq!(loaded.get("100002").map(String::as_str), Some("data:image/png;base64,BBBB"));

        remove_device_thumb_in(&dir, "100001").unwrap();
        let loaded = load_device_thumbs_in(&dir);
        assert!(!loaded.contains_key("100001"));
        assert!(loaded.contains_key("100002"));

        // Evicts excess beyond MAX_THUMBS
        for i in 0..(MAX_THUMBS + 4) {
            let code = format!("{:06}", 200000 + i);
            save_device_thumb_in(&dir, &code, "data:image/webp;base64,CCCC").unwrap();
        }
        assert_eq!(load_device_thumbs_in(&dir).len(), MAX_THUMBS);

        let _ = fs::remove_dir_all(&dir);
    }
}
