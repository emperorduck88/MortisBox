pub mod db;

use crate::models::{FolderUsage, StorageInitStatus, StorageSummary, TempOrphanItem};
use chrono::Local;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

static NAME_ALLOC_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

/// Allocate a collision-free relative file path inside `data_root`:
/// `{rel_dir}/{prefix}-{YYYYMMDD}-{HHMMSS}.{ext}`, appending `-2`, `-3`, ... on conflict.
/// Returns `(rel_path, stem)` where `stem` is e.g. `image-20261205-235220` or `image-20261205-235220-2`.
pub fn allocate_timestamped_rel_path(
    data_root: &Path,
    rel_dir: &str,
    prefix: &str,
    ext: &str,
) -> (String, String) {
    let _guard = NAME_ALLOC_LOCK.get_or_init(|| Mutex::new(())).lock();
    let dir_clean = rel_dir.trim_matches('/');
    let ext_clean = ext.trim_start_matches('.').to_lowercase();
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let target_dir = if dir_clean.is_empty() {
        data_root.to_path_buf()
    } else {
        data_root.join(dir_clean)
    };
    let _ = fs::create_dir_all(&target_dir);

    let mut suffix = 1u32;
    loop {
        let stem = if suffix == 1 {
            format!("{prefix}-{stamp}")
        } else {
            format!("{prefix}-{stamp}-{suffix}")
        };
        let file_name = if ext_clean.is_empty() {
            stem.clone()
        } else {
            format!("{stem}.{ext_clean}")
        };
        if !target_dir.join(&file_name).exists() {
            let rel = if dir_clean.is_empty() {
                file_name
            } else {
                format!("{dir_clean}/{file_name}")
            };
            return (rel, stem);
        }
        suffix += 1;
    }
}

/// Save a PNG thumbnail into `thumbs/` and return its relative path on success.
pub fn save_image_thumbnail(
    data_root: &Path,
    img: &image::DynamicImage,
    prefix: &str,
    max_w: u32,
    max_h: u32,
) -> Option<String> {
    let (rel, _) = allocate_timestamped_rel_path(data_root, "thumbs", prefix, "png");
    if img.thumbnail(max_w, max_h).save(data_root.join(&rel)).is_ok() {
        Some(rel)
    } else {
        None
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BootstrapPointer {
    data_root: String,
    is_portable: bool,
}

#[derive(Debug, Clone)]
pub struct StorageManager {
    pub data_root: PathBuf,
    pub is_portable: bool,
    pub needs_user_selection: bool,
    pub exe_dir_writable: bool,
    pub suggested_fallback_root: PathBuf,
}

pub const SUBDIRS: &[(&str, &str, &str, bool)] = &[
    ("temp", "临时缓存（未保存录制、抓包大包缓存等）", "Temporary cache (unsaved recordings, large proxy bodies)", true),
    ("thumbs", "缩略图缓存（图片 / 视频列表封面）", "Thumbnail cache (image / video previews)", true),
    ("clipboard", "剪贴板临时缓存（1–200条）", "Clipboard image cache (1–200 items)", true),
    ("notes", "备忘录永久存储与媒体附件", "Permanent notes and media attachments", false),
    ("screenshots", "原生截图目录", "Saved native screenshots", false),
    ("recordings", "录屏 MP4 / GIF 目录", "Exported MP4 / GIF recordings", false),
    ("audio", "录音与转写目录", "Audio recordings and transcripts", false),
    ("models", "可选离线扩展（FFmpeg / 语音模型）", "Optional offline extensions (FFmpeg / ASR)", true),
    ("config", "本地数据库、配置与代理证书", "Local SQLite database, settings, and proxy CA", false),
];

impl StorageManager {
    pub fn init() -> Self {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

        let suggested_fallback = dirs::document_dir()
            .or_else(dirs::data_local_dir)
            .unwrap_or_else(|| exe_dir.clone())
            .join("MortisBoxData");

        let pointer_path = Self::bootstrap_pointer_path();

        if let Some(ptr) = Self::read_pointer(&pointer_path) {
            let root = PathBuf::from(&ptr.data_root);
            let mgr = Self {
                data_root: root,
                is_portable: ptr.is_portable,
                needs_user_selection: false,
                exe_dir_writable: Self::is_dir_writable(&exe_dir),
                suggested_fallback_root: suggested_fallback,
            };
            let _ = mgr.ensure_subdirs();
            return mgr;
        }

        let exe_writable = Self::is_dir_writable(&exe_dir);
        if exe_writable {
            let portable_root = exe_dir.join("MortisBoxData");
            let mgr = Self {
                data_root: portable_root,
                is_portable: true,
                needs_user_selection: false,
                exe_dir_writable: true,
                suggested_fallback_root: suggested_fallback,
            };
            let _ = mgr.ensure_subdirs();
            return mgr;
        }

        let mgr = Self {
            data_root: suggested_fallback.clone(),
            is_portable: false,
            needs_user_selection: true,
            exe_dir_writable: false,
            suggested_fallback_root: suggested_fallback,
        };
        let _ = mgr.ensure_subdirs();
        mgr
    }

    fn bootstrap_pointer_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("MortisBox")
            .join("bootstrap.json")
    }

    fn read_pointer(path: &Path) -> Option<BootstrapPointer> {
        let raw = fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    fn write_pointer(ptr: &BootstrapPointer) -> Result<(), String> {
        let path = Self::bootstrap_pointer_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(ptr).map_err(|e| e.to_string())?;
        fs::write(&path, json).map_err(|e| e.to_string())
    }

    pub fn is_dir_writable(dir: &Path) -> bool {
        #[cfg(target_os = "macos")]
        {
            if dir.to_string_lossy().contains(".app/Contents") {
                return false;
            }
        }
        let probe = dir.join(format!(".mortisbox_write_probe_{}", std::process::id()));
        match fs::write(&probe, b"ok") {
            Ok(_) => {
                let _ = fs::remove_file(&probe);
                true
            }
            Err(_) => false,
        }
    }

    pub fn ensure_subdirs(&self) -> Result<(), String> {
        fs::create_dir_all(&self.data_root).map_err(|e| e.to_string())?;
        for (key, _, _, _) in SUBDIRS {
            fs::create_dir_all(self.data_root.join(key)).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn status(&self) -> StorageInitStatus {
        StorageInitStatus {
            data_root: self.data_root.to_string_lossy().to_string(),
            is_portable: self.is_portable,
            needs_user_selection: self.needs_user_selection,
            exe_dir_writable: self.exe_dir_writable,
            suggested_fallback_root: self.suggested_fallback_root.to_string_lossy().to_string(),
        }
    }

    pub fn set_root(
        &mut self,
        new_root: PathBuf,
        migrate: bool,
    ) -> Result<StorageInitStatus, String> {
        fs::create_dir_all(&new_root).map_err(|e| e.to_string())?;
        if !Self::is_dir_writable(&new_root) {
            return Err(crate::state::tr(
                "所选目录不可写，请选择其他文件夹",
                "Selected folder is not writable; please choose another folder",
            )
            .into());
        }

        if migrate && self.data_root != new_root && self.data_root.exists() {
            for (sub, _, _, _) in SUBDIRS {
                let src = self.data_root.join(sub);
                let dst = new_root.join(sub);
                if src.exists() {
                    copy_dir_recursive(&src, &dst)?;
                }
            }
        }

        self.data_root = new_root;
        self.is_portable = false;
        self.needs_user_selection = false;
        self.ensure_subdirs()?;
        Self::write_pointer(&BootstrapPointer {
            data_root: self.data_root.to_string_lossy().to_string(),
            is_portable: false,
        })?;
        Ok(self.status())
    }

    pub fn dir(&self, key: &str) -> PathBuf {
        self.data_root.join(key)
    }

    pub fn db_path(&self) -> PathBuf {
        self.dir("config").join("mortisbox.db")
    }

    pub fn settings_path(&self) -> PathBuf {
        self.dir("config").join("settings.json")
    }

    pub fn proxy_config_dir(&self) -> PathBuf {
        self.dir("config").join("proxy")
    }

    pub fn proxy_temp_dir(&self) -> PathBuf {
        self.dir("temp").join("proxy")
    }

    pub fn proxy_sysproxy_backup_path(&self) -> PathBuf {
        self.proxy_config_dir().join("sysproxy-backup.json")
    }

    pub fn resolve_media_path(&self, rel: &str) -> Result<PathBuf, String> {
        let trimmed = rel.trim_start_matches('/');
        if let Some(abs_part) = trimmed.strip_prefix("abs:") {
            let p = PathBuf::from(abs_part);
            if p.exists() && p.is_file() {
                return Ok(p);
            }
            return Err("File not found".into());
        }

        let mut clean = PathBuf::new();
        for comp in Path::new(trimmed).components() {
            match comp {
                Component::Normal(c) => clean.push(c),
                Component::CurDir => {}
                _ => return Err("Invalid relative path".into()),
            }
        }
        let full = self.data_root.join(clean);
        let canon_root = self
            .data_root
            .canonicalize()
            .unwrap_or_else(|_| self.data_root.clone());
        let canon_file = full
            .canonicalize()
            .map_err(|_| "File not found".to_string())?;
        if !canon_file.starts_with(&canon_root) {
            return Err("Path escapes data root".into());
        }
        Ok(canon_file)
    }

    pub fn summary(&self) -> StorageSummary {
        let mut folders = Vec::new();
        let mut total_bytes = 0u64;

        for (key, label_zh, label_en, cleanable) in SUBDIRS {
            let abs = self.dir(key);
            let (bytes, file_count) = measure_dir(&abs);
            total_bytes += bytes;
            folders.push(FolderUsage {
                key: (*key).to_string(),
                label: crate::state::tr(label_zh, label_en).to_string(),
                rel_path: (*key).to_string(),
                abs_path: abs.to_string_lossy().to_string(),
                bytes,
                file_count,
                cleanable: *cleanable,
            });
        }

        StorageSummary {
            data_root: self.data_root.to_string_lossy().to_string(),
            is_portable: self.is_portable,
            total_bytes,
            folders,
        }
    }

    pub fn scan_temp_orphans(&self) -> Vec<TempOrphanItem> {
        let temp_dir = self.dir("temp");
        let mut out = Vec::new();
        let Ok(entries) = fs::read_dir(&temp_dir) else {
            return out;
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let kind = if name.starts_with("rec_master") && name.ends_with(".mp4") {
                "recording"
            } else if name.starts_with("audio_master")
                && (name.ends_with(".m4a") || name.ends_with(".wav") || name.ends_with(".mp3"))
            {
                "audio"
            } else {
                continue;
            };

            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            if meta.len() < 1024 {
                continue;
            }
            let created_at = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);

            out.push(TempOrphanItem {
                id: name.clone(),
                kind: kind.to_string(),
                rel_path: format!("temp/{name}"),
                abs_path: path.to_string_lossy().to_string(),
                byte_size: meta.len(),
                created_at,
                duration_ms: 0,
                width: 1920,
                height: 1080,
                fps: 60,
            });
        }

        out
    }

    pub fn clean_temp_dir(&self) -> Result<u64, String> {
        let temp_dir = self.dir("temp");
        clear_dir_contents(&temp_dir)
    }

    pub fn clean_thumbs_dir(&self) -> Result<u64, String> {
        let thumbs_dir = self.dir("thumbs");
        clear_dir_contents(&thumbs_dir)
    }

    pub fn clean_models_dir(&self) -> Result<u64, String> {
        let models_dir = self.dir("models");
        clear_dir_contents(&models_dir)
    }

    pub fn delete_rel_file(&self, rel: &str) -> u64 {
        if rel.is_empty() {
            return 0;
        }
        let rel_path = Path::new(rel);
        // Never allow absolute paths or parent traversal outside MortisBoxData
        if rel_path.is_absolute()
            || rel_path
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return 0;
        }
        let path = self.data_root.join(rel_path);
        let Ok(canon_root) = self.data_root.canonicalize() else {
            return 0;
        };
        let Ok(canon_target) = path.canonicalize() else {
            return 0;
        };
        if !canon_target.starts_with(&canon_root) || !canon_target.is_file() {
            return 0;
        }
        let size = fs::metadata(&canon_target).map(|m| m.len()).unwrap_or(0);
        let _ = fs::remove_file(&canon_target);
        size
    }
}

pub fn measure_dir(dir: &Path) -> (u64, u64) {
    let mut bytes = 0u64;
    let mut count = 0u64;
    let Ok(entries) = fs::read_dir(dir) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let (b, c) = measure_dir(&path);
            bytes += b;
            count += c;
        } else if let Ok(meta) = entry.metadata() {
            bytes += meta.len();
            count += 1;
        }
    }
    (bytes, count)
}

pub fn clear_dir_contents(dir: &Path) -> Result<u64, String> {
    let mut freed = 0u64;
    if !dir.exists() {
        return Ok(0);
    }
    let entries = fs::read_dir(dir).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let (b, _) = measure_dir(&path);
            fs::remove_dir_all(&path).map_err(|e| e.to_string())?;
            freed += b;
        } else {
            let b = entry.metadata().map(|m| m.len()).unwrap_or(0);
            fs::remove_file(&path).map_err(|e| e.to_string())?;
            freed += b;
        }
    }
    Ok(freed)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive(&p, &target)?;
        } else {
            fs::copy(&p, &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::allocate_timestamped_rel_path;
    use std::fs;

    #[test]
    fn allocates_collision_free_timestamped_names() {
        let dir = std::env::temp_dir().join(format!(
            "mortisbox_name_test_{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();

        let (r1, s1) = allocate_timestamped_rel_path(&dir, "screenshots", "image", "png");
        fs::write(dir.join(&r1), b"a").unwrap();
        let (r2, s2) = allocate_timestamped_rel_path(&dir, "screenshots", "image", "png");
        fs::write(dir.join(&r2), b"b").unwrap();
        let (r3, s3) = allocate_timestamped_rel_path(&dir, "screenshots", "image", "png");

        assert!(r1.starts_with("screenshots/image-"));
        assert!(r1.ends_with(".png"));
        // Same-second calls increment suffix `-2`, `-3` (or if second rolled over, remain distinct valid paths)
        assert_ne!(r1, r2);
        assert_ne!(r2, r3);
        if s2.starts_with(&s1) {
            assert_eq!(s2, format!("{s1}-2"));
        }
        if s3.starts_with(&s1) {
            assert_eq!(s3, format!("{s1}-3"));
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
