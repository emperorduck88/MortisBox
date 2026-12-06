use crate::models::{ClipboardItem, NoteItem, UpsertNotePayload};
use crate::platform;
use crate::state::AppState;
use arboard::{Clipboard, ImageData};
use chrono::Utc;
use image::{ImageBuffer, Rgba};
use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

static LAST_IMAGE_HASH: AtomicU64 = AtomicU64::new(0);

pub fn start_clipboard_watcher(app: AppHandle) {
    platform::start_clipboard_listener(app.clone(), move || {
        // Offload clipboard reading off the Win32 WndProc thread so we never stall the system clipboard chain
        let app_clone = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            handle_clipboard_change(&app_clone);
        });
    });
}

fn looks_like_url_or_path_only(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.contains('\n') {
        return false;
    }
    trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("file://")
        || trimmed.starts_with("data:image/")
        || (trimmed.len() >= 3 && trimmed.as_bytes()[1] == b':' && trimmed.contains('\\'))
}

fn is_spreadsheet_or_doc_app(app_name: &str) -> bool {
    let lower = app_name.to_lowercase();
    ["excel", "winword", "powerpnt", "wps", "et", "wpp", "numbers", "pages"]
        .iter()
        .any(|k| lower.contains(k))
}

fn hash_rgba_sample(width: usize, height: usize, bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    width.hash(&mut hasher);
    height.hash(&mut hasher);
    bytes.len().hash(&mut hasher);
    // Sample up to 4096 evenly spaced bytes for ultra-fast, collision-resistant dedup
    let step = (bytes.len() / 4096).max(1);
    for &b in bytes.iter().step_by(step) {
        b.hash(&mut hasher);
    }
    hasher.finish()
}

pub fn handle_clipboard_change(app: &AppHandle) {
    let state = app.state::<AppState>();

    // Skip changes triggered by MortisBox itself writing an existing history entry back to clipboard
    if state.clipboard_self_write.swap(false, Ordering::SeqCst) {
        return;
    }

    let settings = state.settings.read().clone();
    if !settings.modules.clipboard || settings.clipboard.paused {
        return;
    }

    let source_app = platform::get_frontmost_app_name().unwrap_or_default();

    // Respect user-configured ignored apps blacklist (case-insensitive substring match; empty by default)
    if !source_app.is_empty() && !settings.clipboard.ignored_apps.is_empty() {
        let source_lower = source_app.to_lowercase();
        let is_ignored = settings.clipboard.ignored_apps.iter().any(|entry| {
            let trimmed = entry.trim().to_lowercase();
            !trimmed.is_empty() && source_lower.contains(&trimmed)
        });
        if is_ignored {
            return;
        }
    }

    // Brief settle delay & retry: source apps on Windows may still hold OpenClipboard for ~20-80ms after WM_CLIPBOARDUPDATE
    std::thread::sleep(Duration::from_millis(40));

    let now = Utc::now().timestamp_millis();

    for attempt in 0..4 {
        let Ok(mut cb) = Clipboard::new() else {
            std::thread::sleep(Duration::from_millis(45));
            continue;
        };

        let img_opt = cb.get_image().ok();
        let text_opt = cb
            .get_text()
            .ok()
            .filter(|t| !t.trim().is_empty());
        let files_opt = cb
            .get()
            .file_list()
            .ok()
            .map(|list| {
                list.into_iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<String>>()
            })
            .filter(|v| !v.is_empty());

        // Prioritize image whenever clipboard holds a bitmap/PNG (WeChat/QQ/Chrome/Snipaste/MortisBox often also set CF_HDROP or URL text alongside image!).
        // Exception: Excel/Word/WPS copying cells/paragraphs also attaches a preview DIB; keep those as text.
        let prefer_text_over_image = match &text_opt {
            Some(txt) => {
                is_spreadsheet_or_doc_app(&source_app)
                    || (!looks_like_url_or_path_only(txt) && files_opt.is_none())
            }
            None => false,
        };

        // 1. Save Image
        if let Some(img) = img_opt {
            if !prefer_text_over_image && img.width > 0 && img.height > 0 {
                // Guard against absurd uncompressed buffers (> 256MB raw RGBA), while checking real PNG file size against `max_image_mb`
                if img.bytes.len() <= 256 * 1024 * 1024 {
                    let img_hash = hash_rgba_sample(img.width, img.height, &img.bytes);
                    if LAST_IMAGE_HASH.swap(img_hash, Ordering::SeqCst) == img_hash {
                        return;
                    }

                    let id = Uuid::new_v4().to_string();
                    let data_root = state.storage.read().data_root.clone();
                    let (rel, _) = crate::storage::allocate_timestamped_rel_path(
                        &data_root,
                        "clipboard",
                        "image",
                        "png",
                    );
                    let (thumb_rel, _) = crate::storage::allocate_timestamped_rel_path(
                        &data_root,
                        "thumbs",
                        "clipboard",
                        "png",
                    );

                    let abs = data_root.join(&rel);
                    let thumb_abs = data_root.join(&thumb_rel);

                    if let Some(rgba) = ImageBuffer::<Rgba<u8>, _>::from_raw(
                        img.width as u32,
                        img.height as u32,
                        img.bytes.into_owned(),
                    ) {
                        if rgba.save(&abs).is_ok() {
                            let byte_size = fs::metadata(&abs).map(|m| m.len()).unwrap_or(0);
                            let max_png_bytes =
                                (settings.clipboard.max_image_mb.max(5) as u64) * 1024 * 1024;
                            if byte_size > max_png_bytes {
                                let _ = fs::remove_file(&abs);
                                return;
                            }
                            let thumb = image::DynamicImage::ImageRgba8(rgba).thumbnail(360, 220);
                            let _ = thumb.save(&thumb_abs);
                            let item = ClipboardItem {
                                id,
                                kind: "image".into(),
                                content_text: format!("{} × {} px", img.width, img.height),
                                file_rel_path: rel,
                                thumb_rel_path: thumb_rel,
                                byte_size,
                                is_pinned: false,
                                source_app,
                                created_at: now,
                            };
                            persist_clipboard_item(app, &state, &item, settings.clipboard.max_items);
                            return;
                        }
                    }
                }
                return;
            }
        }

        // 2. Save Copied Files (CF_HDROP / NSFilenamesPboardType)
        if let Some(paths) = files_opt {
            LAST_IMAGE_HASH.store(0, Ordering::SeqCst);
            let joined = paths.join("\n");
            let total_bytes: u64 = paths
                .iter()
                .filter_map(|p| fs::metadata(p).ok().map(|m| m.len()))
                .sum();
            let item = ClipboardItem {
                id: Uuid::new_v4().to_string(),
                kind: "files".into(),
                content_text: joined,
                file_rel_path: String::new(),
                thumb_rel_path: String::new(),
                byte_size: total_bytes,
                is_pinned: false,
                source_app,
                created_at: now,
            };
            persist_clipboard_item(app, &state, &item, settings.clipboard.max_items);
            return;
        }

        // 3. Save Text
        if let Some(text) = text_opt {
            LAST_IMAGE_HASH.store(0, Ordering::SeqCst);
            let item = ClipboardItem {
                id: Uuid::new_v4().to_string(),
                kind: "text".into(),
                byte_size: text.len() as u64,
                content_text: text,
                file_rel_path: String::new(),
                thumb_rel_path: String::new(),
                is_pinned: false,
                source_app,
                created_at: now,
            };
            persist_clipboard_item(app, &state, &item, settings.clipboard.max_items);
            return;
        }

        if attempt < 3 {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn persist_clipboard_item(
    app: &AppHandle,
    state: &AppState,
    item: &ClipboardItem,
    max_items: u32,
) {
    if let Ok(evicted) = state.db().insert_clipboard_item(item, max_items) {
        if !evicted.is_empty() {
            let storage = state.storage.read();
            for rel in evicted {
                storage.delete_rel_file(&rel);
            }
        }
        let _ = app.emit("clipboard-updated", ());
    }
}

#[tauri::command]
pub fn list_clipboard_items(
    state: tauri::State<'_, AppState>,
    query: String,
    kind: String,
) -> Result<Vec<ClipboardItem>, String> {
    let db = state.db();
    let rows = db.list_clipboard_items(&query, &kind)?;
    let storage = state.storage.read();
    let mut alive = Vec::with_capacity(rows.len());
    for item in rows {
        if item.kind == "image" && !item.file_rel_path.is_empty() {
            let abs = storage.data_root.join(&item.file_rel_path);
            if !abs.is_file() {
                if let Ok(files) = db.delete_clipboard_item(&item.id) {
                    for f in files {
                        storage.delete_rel_file(&f);
                    }
                }
                continue;
            }
        }
        alive.push(item);
    }
    Ok(alive)
}

#[tauri::command]
pub fn copy_clipboard_item(
    state: tauri::State<'_, AppState>,
    id: String,
    plain_text_only: bool,
) -> Result<(), String> {
    let _ = plain_text_only;
    let item = state
        .db()
        .get_clipboard_item(&id)?
        .ok_or_else(|| crate::state::tr("剪贴板记录不存在", "Clipboard item not found").to_string())?;

    state.clipboard_self_write.store(true, Ordering::SeqCst);
    let write_res: Result<(), String> = (|| {
        let mut cb = Clipboard::new().map_err(|e| e.to_string())?;
        if item.kind == "image" {
            let abs = state.storage.read().data_root.join(&item.file_rel_path);
            let img = image::open(&abs).map_err(|e| e.to_string())?.to_rgba8();
            let (w, h) = img.dimensions();
            cb.set_image(ImageData {
                width: w as usize,
                height: h as usize,
                bytes: Cow::Owned(img.into_raw()),
            })
            .map_err(|e| e.to_string())?;
        } else if item.kind == "files" {
            let paths: Vec<PathBuf> = item
                .content_text
                .lines()
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.exists())
                .collect();
            if !paths.is_empty() {
                cb.set().file_list(&paths).map_err(|e| e.to_string())?;
            } else {
                cb.set_text(item.content_text).map_err(|e| e.to_string())?;
            }
        } else {
            cb.set_text(item.content_text).map_err(|e| e.to_string())?;
        }
        Ok(())
    })();

    if write_res.is_err() {
        state.clipboard_self_write.store(false, Ordering::SeqCst);
    }
    write_res
}

#[tauri::command]
pub fn toggle_pin_clipboard_item(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<ClipboardItem, String> {
    state.db().toggle_pin_clipboard_item(&id)
}

#[tauri::command]
pub fn delete_clipboard_item(state: tauri::State<'_, AppState>, id: String) -> Result<(), String> {
    let files = state.db().delete_clipboard_item(&id)?;
    let storage = state.storage.read();
    for f in files {
        storage.delete_rel_file(&f);
    }
    Ok(())
}

#[tauri::command]
pub fn clear_clipboard_history(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let files = state.db().clear_unpinned_clipboard()?;
    let storage = state.storage.read();
    for f in files {
        storage.delete_rel_file(&f);
    }
    Ok(())
}

#[tauri::command]
pub fn clipboard_item_to_note(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<NoteItem, String> {
    let item = state
        .db()
        .get_clipboard_item(&id)?
        .ok_or_else(|| crate::state::tr("剪贴板记录不存在", "Clipboard item not found").to_string())?;

    if item.kind == "image" {
        let note = state.db().upsert_note(&UpsertNotePayload {
            id: None,
            title: crate::state::tr("剪贴板图片备忘", "Clipboard Image Note").into(),
            content: String::new(),
            tags: vec![crate::state::tr("剪贴板", "Clipboard").into()],
            is_pinned: false,
        })?;
        let src = state.storage.read().data_root.join(&item.file_rel_path);
        let _ = crate::modules::notes::attach_file_to_note(&state, &note.id, &src)?;
        state
            .db()
            .get_note(&note.id)?
            .ok_or_else(|| crate::state::tr("创建备忘录失败", "Failed to create note").into())
    } else {
        let title: String = item
            .content_text
            .lines()
            .next()
            .unwrap_or_else(|| crate::state::tr("剪贴板摘录", "Clipboard Snippet"))
            .chars()
            .take(36)
            .collect();
        state.db().upsert_note(&UpsertNotePayload {
            id: None,
            title,
            content: item.content_text,
            tags: vec![crate::state::tr("剪贴板", "Clipboard").into()],
            is_pinned: false,
        })
    }
}
