use crate::models::{NoteAttachment, NoteItem, UpsertNotePayload};
use crate::state::AppState;
use base64::Engine;
use chrono::Utc;
use std::fs;
use std::path::Path;
use uuid::Uuid;

fn detect_attachment_kind(ext: &str) -> &'static str {
    match ext.to_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => "image",
        "mp4" | "mov" | "webm" | "mkv" | "avi" => "video",
        "mp3" | "m4a" | "wav" | "ogg" | "flac" | "aac" => "audio",
        _ => "file",
    }
}

fn persist_note_attachment(
    data_root: &Path,
    db: &crate::storage::db::Database,
    note_id: &str,
    file_name: String,
    kind: &str,
    ext: &str,
    write_payload: impl FnOnce(&Path) -> Result<(u64, Option<image::DynamicImage>), String>,
) -> Result<NoteAttachment, String> {
    let prefix = match kind {
        "image" => "image",
        "video" => "video",
        "audio" => "audio",
        _ => "file",
    };
    let rel_dir = format!("notes/{note_id}");
    let (rel_path, _) =
        crate::storage::allocate_timestamped_rel_path(data_root, &rel_dir, prefix, ext);
    let target_abs = data_root.join(&rel_path);
    let (byte_size, decoded_img) = write_payload(&target_abs)?;

    let thumb_rel_path = if kind == "image" {
        decoded_img
            .and_then(|img| crate::storage::save_image_thumbnail(data_root, &img, "note", 400, 280))
            .unwrap_or_default()
    } else {
        String::new()
    };

    let att = NoteAttachment {
        id: Uuid::new_v4().to_string(),
        note_id: note_id.to_string(),
        kind: kind.to_string(),
        file_name,
        rel_path,
        thumb_rel_path,
        byte_size,
        duration_ms: 0,
        created_at: Utc::now().timestamp_millis(),
    };
    db.insert_note_attachment(&att)?;
    Ok(att)
}

pub fn attach_file_to_note_with_root(
    data_root: &Path,
    db: &crate::storage::db::Database,
    note_id: &str,
    source_path: &Path,
) -> Result<NoteAttachment, String> {
    if !source_path.exists() {
        return Err(crate::state::tr("源文件不存在", "Source file does not exist").into());
    }
    let file_name = source_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "attachment.bin".into());
    let ext = source_path
        .extension()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "bin".into());
    let kind = detect_attachment_kind(&ext);

    persist_note_attachment(data_root, db, note_id, file_name, kind, &ext, |target_abs| {
        fs::copy(source_path, target_abs).map_err(|e| e.to_string())?;
        let byte_size = fs::metadata(target_abs).map(|m| m.len()).unwrap_or(0);
        let decoded = if kind == "image" {
            image::open(target_abs).ok()
        } else {
            None
        };
        Ok((byte_size, decoded))
    })
}

pub fn attach_file_to_note(
    state: &AppState,
    note_id: &str,
    source_path: &Path,
) -> Result<NoteAttachment, String> {
    let data_root = state.storage.read().data_root.clone();
    let db = state.db();
    attach_file_to_note_with_root(&data_root, &db, note_id, source_path)
}

#[tauri::command]
pub fn list_notes(
    state: tauri::State<'_, AppState>,
    query: String,
    tag: String,
    include_trash: bool,
) -> Result<Vec<NoteItem>, String> {
    state.db().list_notes(&query, &tag, include_trash)
}

#[tauri::command]
pub fn upsert_note(
    state: tauri::State<'_, AppState>,
    payload: UpsertNotePayload,
) -> Result<NoteItem, String> {
    state.db().upsert_note(&payload)
}

#[tauri::command]
pub async fn add_note_attachment_from_path(
    state: tauri::State<'_, AppState>,
    note_id: String,
    source_path: String,
) -> Result<NoteAttachment, String> {
    let data_root = state.storage.read().data_root.clone();
    let db = state.db();
    tokio::task::spawn_blocking(move || {
        attach_file_to_note_with_root(&data_root, &db, &note_id, Path::new(&source_path))
    })
    .await
    .map_err(|e| format!("{}: {e}", crate::state::tr("添加附件任务异常", "Failed to add attachment")))?
}

#[tauri::command]
pub async fn add_note_attachment_from_bytes(
    state: tauri::State<'_, AppState>,
    note_id: String,
    file_name: String,
    mime_type: String,
    bytes_base64: String,
) -> Result<NoteAttachment, String> {
    let data_root = state.storage.read().data_root.clone();
    let db = state.db();
    tokio::task::spawn_blocking(move || {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(&bytes_base64)
            .map_err(|e| format!("{}: {e}", crate::state::tr("Base64 解码失败", "Failed to decode Base64")))?;

        let ext = Path::new(&file_name)
            .extension()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| {
                mime_type
                    .split('/')
                    .nth(1)
                    .unwrap_or("bin")
                    .to_string()
            });
        let kind = if mime_type.starts_with("video/") {
            "video"
        } else if mime_type.starts_with("audio/") {
            "audio"
        } else {
            detect_attachment_kind(&ext)
        };

        persist_note_attachment(&data_root, &db, &note_id, file_name, kind, &ext, |abs| {
            fs::write(abs, &raw).map_err(|e| e.to_string())?;
            let decoded = if kind == "image" {
                image::load_from_memory(&raw).ok()
            } else {
                None
            };
            Ok((raw.len() as u64, decoded))
        })
    })
    .await
    .map_err(|e| format!("{}: {e}", crate::state::tr("保存附件任务异常", "Failed to save attachment")))?
}

#[tauri::command]
pub fn delete_note_attachment(
    state: tauri::State<'_, AppState>,
    attachment_id: String,
) -> Result<(), String> {
    let files = state.db().delete_note_attachment(&attachment_id)?;
    let storage = state.storage.read();
    for f in files {
        storage.delete_rel_file(&f);
    }
    Ok(())
}

#[tauri::command]
pub fn soft_delete_note(state: tauri::State<'_, AppState>, id: String) -> Result<(), String> {
    state.db().soft_delete_note(&id)
}

#[tauri::command]
pub fn restore_note(state: tauri::State<'_, AppState>, id: String) -> Result<(), String> {
    state.db().restore_note(&id)
}

#[tauri::command]
pub fn permanent_delete_note(state: tauri::State<'_, AppState>, id: String) -> Result<(), String> {
    let files = state.db().permanent_delete_note(&id)?;
    let storage = state.storage.read();
    for f in files {
        storage.delete_rel_file(&f);
    }
    let note_dir = storage.dir("notes").join(&id);
    if note_dir.exists() {
        let _ = fs::remove_dir_all(note_dir);
    }
    Ok(())
}

#[tauri::command]
pub fn empty_note_trash(state: tauri::State<'_, AppState>) -> Result<u64, String> {
    let files = state.db().empty_note_trash()?;
    let storage = state.storage.read();
    let mut freed = 0u64;
    for f in files {
        freed += storage.delete_rel_file(&f);
    }
    Ok(freed)
}

#[cfg(test)]
mod tests {
    use super::detect_attachment_kind;

    #[test]
    fn detects_media_and_generic_file_kinds() {
        assert_eq!(detect_attachment_kind("PNG"), "image");
        assert_eq!(detect_attachment_kind("mp4"), "video");
        assert_eq!(detect_attachment_kind("wav"), "audio");
        assert_eq!(detect_attachment_kind("pdf"), "file");
        assert_eq!(detect_attachment_kind("zip"), "file");
        assert_eq!(detect_attachment_kind(""), "file");
    }
}
