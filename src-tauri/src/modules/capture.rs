use crate::models::{
    CaptureSessionPayload, MediaRecord, OcrResult, QrDecodeResult, RecordingRegion,
    SaveScreenshotCropPayload, UpsertNotePayload,
};
use crate::platform;
use crate::state::AppState;
use base64::Engine;
use chrono::{Local, Utc};
use std::fs;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use uuid::Uuid;

const CAPTURE_WINDOW_LABEL: &str = "capture-overlay";

/// Pre-warm a blank hidden capture overlay WebView window so pressing F1 opens instantaneously (< 50ms).
pub fn prewarm_capture_overlay(app: &AppHandle) {
    if app.get_webview_window(CAPTURE_WINDOW_LABEL).is_some() {
        return;
    }
    let _ = WebviewWindowBuilder::new(
        app,
        CAPTURE_WINDOW_LABEL,
        WebviewUrl::App("index.html?window=capture".into()),
    )
    .title("MortisBox Capture")
    .decorations(false)
    .shadow(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .browser_accelerator_keys(false)
    .zoom_hotkeys_enabled(false)
    .devtools(false)
    .resizable(false)
    .visible(false)
    .inner_size(320.0, 240.0)
    .build();
}

fn open_capture_overlay_flow(
    app: &AppHandle,
    mode: &str,
    display_id: Option<&str>,
) -> Result<CaptureSessionPayload, String> {
    let state = app.state::<AppState>();

    if let Some(bar) = app.get_webview_window("scroll-capture") {
        let _ = bar.set_focus();
        return Err(crate::state::tr("请先完成滚动截图", "Finish scrolling capture first").into());
    }

    // Single-instance guard: if capture overlay is already visible in the same mode, focus it
    if let Some(existing_win) = app.get_webview_window(CAPTURE_WINDOW_LABEL) {
        if existing_win.is_visible().unwrap_or(false) {
            let existing = state.capture_sessions.lock().values().next().cloned();
            if let Some(sess) = existing.filter(|s| s.mode == mode) {
                platform::focus_window(&existing_win);
                return Ok(sess);
            }
        }
    }

    // Clear any stale sessions & RAM buffer before capturing
    cleanup_all_capture_sessions(&state);

    let temp_dir = state.storage.read().dir("temp");
    let (captured, img_bytes, ext, mime) =
        platform::capture_display_screen_memory(display_id, &temp_dir)?;
    let (windows, cursor_pos) = platform::list_capture_windows(
        captured.display_x,
        captured.display_y,
        captured.width,
        captured.height,
        captured.scale_factor,
    );

    let session_id = Uuid::new_v4().to_string();
    let mem_key = format!("capture_{session_id}.{ext}");
    let temp_rel = format!("mem/{mem_key}");

    state
        .capture_image_cache
        .lock()
        .insert(mem_key, (img_bytes, mime));

    let payload = CaptureSessionPayload {
        session_id: session_id.clone(),
        temp_rel_path: temp_rel,
        width: captured.width,
        height: captured.height,
        scale_factor: captured.scale_factor,
        display_x: captured.display_x,
        display_y: captured.display_y,
        mode: mode.to_string(),
        windows,
        cursor_x: cursor_pos.map(|(x, _)| x),
        cursor_y: cursor_pos.map(|(_, y)| y),
    };

    state
        .capture_sessions
        .lock()
        .insert(session_id.clone(), payload.clone());

    if let Some(win) = app.get_webview_window(CAPTURE_WINDOW_LABEL) {
        // Fast path: reuse warm hidden overlay window (< 40ms!)
        platform::set_window_physical_bounds(
            &win,
            captured.display_x,
            captured.display_y,
            captured.width,
            captured.height,
            captured.scale_factor,
            true,
        );
        let _ = win.emit("capture-session-start", &payload);
        platform::focus_window(&win);
    } else {
        let sf = captured.scale_factor.max(1.0);
        let logical_x = (captured.display_x as f64) / sf;
        let logical_y = (captured.display_y as f64) / sf;
        let logical_w = (captured.width as f64) / sf;
        let logical_h = (captured.height as f64) / sf;
        let url = format!("index.html?window=capture&sessionId={session_id}");
        let win = WebviewWindowBuilder::new(app, CAPTURE_WINDOW_LABEL, WebviewUrl::App(url.into()))
            .title("MortisBox Capture")
            .decorations(false)
            .shadow(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .browser_accelerator_keys(false)
            .zoom_hotkeys_enabled(false)
            .devtools(false)
            .resizable(false)
            .visible(false)
            .position(logical_x, logical_y)
            .inner_size(logical_w, logical_h)
            .build()
            .map_err(|e| e.to_string())?;
        platform::set_window_physical_bounds(
            &win,
            captured.display_x,
            captured.display_y,
            captured.width,
            captured.height,
            captured.scale_factor,
            true,
        );
        platform::focus_window(&win);
    }

    Ok(payload)
}

pub fn trigger_screenshot_flow(app: &AppHandle) -> Result<CaptureSessionPayload, String> {
    open_capture_overlay_flow(app, "screenshot", None)
}

/// Cancel & hide the capture overlay if it is currently visible (returns true if it was visible).
pub fn cancel_capture_overlay(app: &AppHandle) -> bool {
    let was_visible = app
        .get_webview_window(CAPTURE_WINDOW_LABEL)
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    if was_visible {
        let state = app.state::<AppState>();
        close_capture_session_internal(app, &state, None);
        return true;
    }
    false
}

/// Toggle screenshot overlay via hotkey: cancel/hide if already visible, otherwise start a new capture.
pub fn toggle_screenshot_flow(app: &AppHandle) -> Result<(), String> {
    if let Some(bar) = app.get_webview_window("scroll-capture") {
        return bar.emit("scroll-capture-finish", ()).map_err(|e| e.to_string());
    }
    if cancel_capture_overlay(app) {
        return Ok(());
    }
    trigger_screenshot_flow(app).map(|_| ())
}

#[tauri::command]
pub async fn start_screenshot_capture(app: AppHandle) -> Result<CaptureSessionPayload, String> {
    trigger_screenshot_flow(&app)
}

/// Launch the dim capture overlay in `region` mode so the user can drag a custom recording area.
#[tauri::command]
pub async fn pick_recording_region(
    app: AppHandle,
    display_id: Option<String>,
) -> Result<CaptureSessionPayload, String> {
    // Temporarily hide the floating recorder bar so it never obstructs dragging
    if let Some(bar) = app.get_webview_window("recorder-bar") {
        let _ = bar.hide();
    }
    tokio::time::sleep(std::time::Duration::from_millis(70)).await;
    match open_capture_overlay_flow(&app, "region", display_id.as_deref()) {
        Ok(payload) => Ok(payload),
        Err(err) => {
            if let Some(bar) = app.get_webview_window("recorder-bar") {
                let _ = bar.show();
                let _ = bar.set_focus();
            }
            Err(err)
        }
    }
}

#[tauri::command]
pub fn confirm_recording_region(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    session_id: String,
    region: RecordingRegion,
) -> Result<(), String> {
    if close_capture_session_internal(&app, &state, Some(&session_id)) {
        let _ = app.emit("recording-region-picked", &region);
    }
    Ok(())
}

#[tauri::command]
pub fn get_capture_session(
    state: tauri::State<'_, AppState>,
    session_id: String,
) -> Result<CaptureSessionPayload, String> {
    state
        .capture_sessions
        .lock()
        .get(&session_id)
        .cloned()
        .ok_or_else(|| crate::state::tr("截图会话已失效", "Screenshot session expired").into())
}

#[tauri::command]
pub fn get_active_capture_session(
    state: tauri::State<'_, AppState>,
) -> Option<CaptureSessionPayload> {
    state.capture_sessions.lock().values().next().cloned()
}

pub fn cleanup_all_capture_sessions(state: &AppState) -> bool {
    state.capture_image_cache.lock().clear();
    let mut guard = state.capture_sessions.lock();
    let was_region = guard.values().any(|s| s.mode == "region");
    let storage = state.storage.read();
    for (_, sess) in guard.drain() {
        if sess.temp_rel_path.starts_with("temp/") {
            storage.delete_rel_file(&sess.temp_rel_path);
        }
    }
    was_region
}

/// Native cancellation targets the visible overlay. A late WebView request must match its session.
pub(crate) fn close_capture_session_internal(
    app: &AppHandle,
    state: &AppState,
    session_id: Option<&str>,
) -> bool {
    let was_region_mode = if let Some(id) = session_id {
        let Some(sess) = state.capture_sessions.lock().remove(id) else {
            return false;
        };
        if let Some(key) = sess.temp_rel_path.strip_prefix("mem/") {
            state.capture_image_cache.lock().remove(key);
        } else if sess.temp_rel_path.starts_with("temp/") {
            state.storage.read().delete_rel_file(&sess.temp_rel_path);
        }
        sess.mode == "region"
    } else {
        cleanup_all_capture_sessions(state)
    };
    if let Some(win) = app.get_webview_window(CAPTURE_WINDOW_LABEL) {
        let _ = win.emit("capture-session-reset", ());
        let _ = win.hide();
    }
    if was_region_mode {
        if let Some(bar) = app.get_webview_window("recorder-bar") {
            let _ = bar.show();
            let _ = bar.set_focus();
        }
    }
    true
}

#[tauri::command]
pub fn close_capture_session(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    session_id: String,
) -> Result<(), String> {
    // Esc can arrive before the prewarmed WebView receives capture-session-start.
    let id = (!session_id.is_empty()).then_some(session_id.as_str());
    close_capture_session_internal(&app, &state, id);
    Ok(())
}

#[tauri::command]
pub async fn save_screenshot_crop(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    payload: SaveScreenshotCropPayload,
) -> Result<Option<MediaRecord>, String> {
    let png_bytes = base64::engine::general_purpose::STANDARD
        .decode(&payload.png_base64)
        .map_err(|e| format!("{}: {e}", crate::state::tr("截图解码失败", "Failed to decode screenshot")))?;

    close_capture_session_internal(&app, &state, Some(&payload.session_id));

    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let data_root = state.storage.read().data_root.clone();

    match payload.action.as_str() {
        "copy" => {
            write_png_bytes_to_clipboard(&png_bytes)?;
            Ok(None)
        }
        "pin" => {
            let (rel, _) =
                crate::storage::allocate_timestamped_rel_path(&data_root, "temp", "pin", "png");
            let abs = data_root.join(&rel);
            fs::write(&abs, &png_bytes).map_err(|e| e.to_string())?;
            let pos = match (payload.pin_x, payload.pin_y) {
                (Some(x), Some(y)) => Some((x, y)),
                _ => None,
            };
            let logical_size = match (payload.logical_width, payload.logical_height) {
                (Some(w), Some(h)) if w > 4.0 && h > 4.0 => Some((w, h)),
                _ => None,
            };
            let physical_rect = match (payload.pin_physical_x, payload.pin_physical_y) {
                (Some(px), Some(py)) if payload.width > 4 && payload.height > 4 => {
                    Some((px, py, payload.width, payload.height))
                }
                _ => None,
            };
            open_pin_window(
                &app,
                &rel,
                Some(payload.width),
                Some(payload.height),
                pos,
                logical_size,
                physical_rect,
            )?;
            Ok(None)
        }
        "save" => {
            let rec = save_png_to_media_library(
                &app,
                &state,
                &png_bytes,
                payload.width,
                payload.height,
                true,
                None,
                None,
            )?;
            Ok(Some(rec))
        }
        "note" => {
            let note = state.db().upsert_note(&UpsertNotePayload {
                id: None,
                title: format!("{} {stamp}", crate::state::tr("截图笔记", "Screenshot Note")),
                content: String::new(),
                tags: vec![crate::state::tr("截图", "Screenshot").into()],
                is_pinned: false,
            })?;
            let (temp_rel, _) =
                crate::storage::allocate_timestamped_rel_path(&data_root, "temp", "image", "png");
            let abs = data_root.join(&temp_rel);
            fs::write(&abs, &png_bytes).map_err(|e| e.to_string())?;
            let _ = crate::modules::notes::attach_file_to_note(&state, &note.id, &abs);
            let _ = fs::remove_file(&abs);
            Ok(None)
        }
        _ => Err(crate::state::tr("不支持的截图动作", "Unsupported screenshot action").into()),
    }
}

fn save_png_to_media_library(
    app: &AppHandle,
    state: &AppState,
    png_bytes: &[u8],
    width: u32,
    height: u32,
    copy_to_clipboard: bool,
    folder_id: Option<String>,
    custom_title: Option<String>,
) -> Result<MediaRecord, String> {
    let data_root = state.storage.read().data_root.clone();
    let decoded = image::load_from_memory(png_bytes).ok();
    let actual_w = decoded.as_ref().map(|i| i.width()).unwrap_or(width);
    let actual_h = decoded.as_ref().map(|i| i.height()).unwrap_or(height);

    let valid_folder_id = folder_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .and_then(|fid| {
            state
                .db()
                .list_media_folders()
                .ok()
                .and_then(|list| list.into_iter().find(|f| f.id == fid).map(|f| f.id))
        });

    let (rel, stem) =
        crate::storage::allocate_timestamped_rel_path(&data_root, "screenshots", "image", "png");
    let final_title = custom_title
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(stem);
    let abs = data_root.join(&rel);
    fs::write(&abs, png_bytes).map_err(|e| e.to_string())?;
    let thumb_rel = decoded
        .as_ref()
        .and_then(|img| crate::storage::save_image_thumbnail(&data_root, img, "image", 400, 260))
        .unwrap_or_default();

    let rec = MediaRecord {
        id: Uuid::new_v4().to_string(),
        kind: "screenshot".into(),
        title: final_title,
        rel_path: rel.clone(),
        thumb_rel_path: thumb_rel.clone(),
        width: actual_w,
        height: actual_h,
        fps: 0,
        duration_ms: 0,
        byte_size: png_bytes.len() as u64,
        transcript_text: String::new(),
        folder_id: valid_folder_id,
        created_at: Utc::now().timestamp_millis(),
    };
    if let Err(err) = state.db().insert_media_record(&rec) {
        let storage = state.storage.read();
        storage.delete_rel_file(&rel);
        if !thumb_rel.is_empty() {
            storage.delete_rel_file(&thumb_rel);
        }
        return Err(err);
    }
    if copy_to_clipboard {
        let _ = write_png_bytes_to_clipboard(png_bytes);
    }
    let _ = app.emit("media-updated", ());
    Ok(rec)
}

#[tauri::command]
pub async fn save_image_to_library(
    app: AppHandle,
    png_base64: String,
    width: u32,
    height: u32,
    copy_to_clipboard: Option<bool>,
    folder_id: Option<String>,
    source_key: Option<String>,
    title: Option<String>,
) -> Result<MediaRecord, String> {
    let do_copy = copy_to_clipboard.unwrap_or(false);
    tokio::task::spawn_blocking(move || {
        let png_bytes = base64::engine::general_purpose::STANDARD
            .decode(&png_base64)
            .map_err(|e| format!("{}: {e}", crate::state::tr("图片解码失败", "Failed to decode image")))?;
        let state = app.state::<AppState>();
        let rec = save_png_to_media_library(&app, &state, &png_bytes, width, height, do_copy, folder_id, title)?;
        if let Some(key) = source_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let _ = state.db().set_media_record_source_key(&rec.id, key);
        }
        Ok(rec)
    })
    .await
    .map_err(|e| format!("{}: {e}", crate::state::tr("保存图片任务异常", "Failed to save image")))?
}

#[tauri::command]
pub async fn save_image_file_to_library(
    app: AppHandle,
    rel_path: String,
    folder_id: Option<String>,
    source_key: Option<String>,
    title: Option<String>,
) -> Result<MediaRecord, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let (data_root, src) = {
            let storage = state.storage.read();
            (storage.data_root.clone(), storage.resolve_media_path(&rel_path)?)
        };
        let ext = src
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| matches!(s.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"))
            .unwrap_or_else(|| "png".into());

        let valid_folder_id = folder_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|fid| {
                state
                    .db()
                    .get_media_folder(fid)
                    .ok()
                    .flatten()
                    .map(|f| f.id)
            });

        let (rel, stem) =
            crate::storage::allocate_timestamped_rel_path(&data_root, "screenshots", "image", &ext);
        let abs = data_root.join(&rel);
        fs::copy(&src, &abs).map_err(|e| e.to_string())?;
        let byte_size = fs::metadata(&abs).map(|m| m.len()).unwrap_or(0);
        let decoded = image::open(&abs).ok();
        let (actual_w, actual_h) = decoded
            .as_ref()
            .map(|i| (i.width(), i.height()))
            .or_else(|| image::image_dimensions(&abs).ok())
            .unwrap_or((0, 0));
        let thumb_rel = decoded
            .as_ref()
            .and_then(|img| crate::storage::save_image_thumbnail(&data_root, img, "image", 400, 260))
            .unwrap_or_default();

        let final_title = title
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(stem);
        let rec = MediaRecord {
            id: Uuid::new_v4().to_string(),
            kind: "screenshot".into(),
            title: final_title,
            rel_path: rel.clone(),
            thumb_rel_path: thumb_rel.clone(),
            width: actual_w,
            height: actual_h,
            fps: 0,
            duration_ms: 0,
            byte_size,
            transcript_text: String::new(),
            folder_id: valid_folder_id,
            created_at: Utc::now().timestamp_millis(),
        };
        if let Err(err) = state.db().insert_media_record(&rec) {
            let storage = state.storage.read();
            storage.delete_rel_file(&rel);
            if !thumb_rel.is_empty() {
                storage.delete_rel_file(&thumb_rel);
            }
            return Err(err);
        }
        if let Some(key) = source_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let _ = state.db().set_media_record_source_key(&rec.id, key);
        }
        let _ = app.emit("media-updated", ());
        Ok(rec)
    })
    .await
    .map_err(|e| format!("{}: {e}", crate::state::tr("保存图片任务异常", "Failed to save image")))?
}

#[tauri::command]
pub fn has_media_source_saved(
    state: tauri::State<'_, AppState>,
    source_key: String,
) -> Result<bool, String> {
    state.db().has_media_record_by_source_key(&source_key)
}

fn rename_ext_to_png(file_name: &str) -> String {
    if file_name.to_lowercase().ends_with(".png") {
        return file_name.to_string();
    }
    let stem = std::path::Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("image");
    format!("{stem}.png")
}

#[tauri::command]
pub async fn overwrite_image_record(
    app: AppHandle,
    source_kind: String,
    source_id: String,
    png_base64: String,
    width: u32,
    height: u32,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let png_bytes = base64::engine::general_purpose::STANDARD
            .decode(&png_base64)
            .map_err(|e| format!("{}: {e}", crate::state::tr("图片解码失败", "Failed to decode image")))?;
        let decoded = image::load_from_memory(&png_bytes)
            .map_err(|e| format!("{}: {e}", crate::state::tr("图片解析失败", "Failed to parse image")))?;
        let actual_w = if decoded.width() > 0 { decoded.width() } else { width };
        let actual_h = if decoded.height() > 0 { decoded.height() } else { height };
        let byte_size = png_bytes.len() as u64;

        let state = app.state::<AppState>();
        let db = state.db();
        let data_root = state.storage.read().data_root.clone();

        // Write to a fresh timestamped path + thumbnail so `mortismedia://` 60s cache never serves stale bytes.
        match source_kind.as_str() {
            "clipboard" => {
                let Some(existing) = db.get_clipboard_item(&source_id)? else {
                    return Err(crate::state::tr("剪贴板记录不存在", "Clipboard item not found").into());
                };
                if existing.kind != "image" {
                    return Err(crate::state::tr("该剪贴板记录不是图片", "Clipboard item is not an image").into());
                }
                let (rel, _) = crate::storage::allocate_timestamped_rel_path(
                    &data_root,
                    "clipboard",
                    "image",
                    "png",
                );
                fs::write(data_root.join(&rel), &png_bytes).map_err(|e| e.to_string())?;
                let thumb_rel = crate::storage::save_image_thumbnail(
                    &data_root,
                    &decoded,
                    "clipboard",
                    360,
                    220,
                )
                .unwrap_or_default();
                let content_text = format!("{actual_w} × {actual_h} px");
                match db.update_clipboard_item_image(
                    &source_id,
                    &content_text,
                    &rel,
                    &thumb_rel,
                    byte_size,
                ) {
                    Ok((_, old_files)) => {
                        let storage = state.storage.read();
                        for f in old_files {
                            storage.delete_rel_file(&f);
                        }
                        let _ = app.emit("clipboard-updated", ());
                        Ok(())
                    }
                    Err(err) => {
                        let storage = state.storage.read();
                        storage.delete_rel_file(&rel);
                        if !thumb_rel.is_empty() {
                            storage.delete_rel_file(&thumb_rel);
                        }
                        Err(err)
                    }
                }
            }
            "media" => {
                let Some(existing) = db.get_media_record(&source_id)? else {
                    return Err(crate::state::tr("媒体记录不存在", "Media record not found").into());
                };
                if existing.kind != "screenshot" {
                    return Err(crate::state::tr("该媒体记录不是图片", "Media record is not an image").into());
                }
                let (rel, _) = crate::storage::allocate_timestamped_rel_path(
                    &data_root,
                    "screenshots",
                    "image",
                    "png",
                );
                fs::write(data_root.join(&rel), &png_bytes).map_err(|e| e.to_string())?;
                let thumb_rel = crate::storage::save_image_thumbnail(
                    &data_root,
                    &decoded,
                    "image",
                    400,
                    260,
                )
                .unwrap_or_default();
                match db.update_media_record_image(
                    &source_id,
                    &rel,
                    &thumb_rel,
                    actual_w,
                    actual_h,
                    byte_size,
                ) {
                    Ok((_, old_files)) => {
                        let storage = state.storage.read();
                        for f in old_files {
                            storage.delete_rel_file(&f);
                        }
                        let _ = app.emit("media-updated", ());
                        Ok(())
                    }
                    Err(err) => {
                        let storage = state.storage.read();
                        storage.delete_rel_file(&rel);
                        if !thumb_rel.is_empty() {
                            storage.delete_rel_file(&thumb_rel);
                        }
                        Err(err)
                    }
                }
            }
            "noteAttachment" => {
                let Some(existing) = db.get_note_attachment(&source_id)? else {
                    return Err(crate::state::tr("备忘录附件不存在", "Note attachment not found").into());
                };
                if existing.kind != "image" {
                    return Err(crate::state::tr("该附件不是图片", "Note attachment is not an image").into());
                }
                let rel_dir = format!("notes/{}", existing.note_id);
                let (rel, _) = crate::storage::allocate_timestamped_rel_path(
                    &data_root,
                    &rel_dir,
                    "image",
                    "png",
                );
                fs::write(data_root.join(&rel), &png_bytes).map_err(|e| e.to_string())?;
                let thumb_rel = crate::storage::save_image_thumbnail(
                    &data_root,
                    &decoded,
                    "note",
                    400,
                    280,
                )
                .unwrap_or_default();
                let next_file_name = rename_ext_to_png(&existing.file_name);
                match db.update_note_attachment_image(
                    &source_id,
                    &next_file_name,
                    &rel,
                    &thumb_rel,
                    byte_size,
                ) {
                    Ok((_, old_files)) => {
                        let storage = state.storage.read();
                        for f in old_files {
                            storage.delete_rel_file(&f);
                        }
                        let _ = app.emit("notes-updated", ());
                        Ok(())
                    }
                    Err(err) => {
                        let storage = state.storage.read();
                        storage.delete_rel_file(&rel);
                        if !thumb_rel.is_empty() {
                            storage.delete_rel_file(&thumb_rel);
                        }
                        Err(err)
                    }
                }
            }
            _ => Err(crate::state::tr("不支持的覆盖目标类型", "Unsupported overwrite target kind").into()),
        }
    })
    .await
    .map_err(|e| format!("{}: {e}", crate::state::tr("覆盖原图任务异常", "Failed to overwrite image")))?
}

fn write_png_bytes_to_clipboard(png_bytes: &[u8]) -> Result<(), String> {
    let img = image::load_from_memory(png_bytes)
        .map_err(|e| e.to_string())?
        .into_rgba8();
    // Do NOT suppress clipboard watcher here: newly copied screenshots should enter Clipboard History!
    crate::modules::clipboard::write_rgba_to_clipboard(img)
}

fn resolve_pin_pixel_dimensions(
    app: &AppHandle,
    rel_path: &str,
    width: Option<u32>,
    height: Option<u32>,
) -> (u32, u32) {
    if let (Some(w), Some(h)) = (width, height) {
        if w > 0 && h > 0 {
            return (w, h);
        }
    }
    let state = app.state::<AppState>();
    if let Ok(abs) = state.storage.read().resolve_media_path(rel_path) {
        if let Ok((w, h)) = image::image_dimensions(&abs) {
            if w > 0 && h > 0 {
                return (w, h);
            }
        }
    }
    (420, 280)
}

fn fit_pin_logical_size(raw_w: u32, raw_h: u32, sf: f64, max_w: f64, max_h: f64) -> (f64, f64) {
    let mut w = (raw_w.max(1) as f64) / sf;
    let mut h = (raw_h.max(1) as f64) / sf;

    // Scale down uniformly so aspect ratio is strictly preserved
    let down = (max_w / w).min(max_h / h).min(1.0);
    w *= down;
    h *= down;

    // Only scale up tiny images uniformly so they remain easy to grab
    let longest = w.max(h);
    if longest < 120.0 && longest > 0.0 {
        let up = (120.0 / longest).min(max_w / w).min(max_h / h);
        w *= up;
        h *= up;
    }

    (w.round().max(24.0), h.round().max(24.0))
}

pub fn open_pin_window(
    app: &AppHandle,
    rel_path: &str,
    width: Option<u32>,
    height: Option<u32>,
    position: Option<(f64, f64)>,
    logical_size: Option<(f64, f64)>,
    physical_rect: Option<(i32, i32, u32, u32)>,
) -> Result<(), String> {
    let id = Uuid::new_v4().to_string();
    let label = format!("pin-{}", &id[..8]);
    let monitor = app.primary_monitor().ok().flatten();
    let sf = monitor
        .as_ref()
        .map(|m| m.scale_factor())
        .unwrap_or(1.0)
        .max(1.0);
    let (max_w, max_h) = monitor
        .as_ref()
        .map(|m| {
            let sz = m.size();
            let mw = ((sz.width as f64) / sf * 0.8).clamp(320.0, 960.0);
            let mh = ((sz.height as f64) / sf * 0.8).clamp(240.0, 680.0);
            (mw, mh)
        })
        .unwrap_or((960.0, 680.0));

    let (w, h) = if let Some((lw, lh)) = logical_size {
        (lw.max(24.0), lh.max(24.0))
    } else {
        let (raw_w, raw_h) = resolve_pin_pixel_dimensions(app, rel_path, width, height);
        fit_pin_logical_size(raw_w, raw_h, sf, max_w, max_h)
    };

    let encoded = crate::modules::reminders::url_encode(rel_path);
    let url = format!("index.html?window=pin&relPath={encoded}");

    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
        .title("MortisBox Pin")
        .decorations(false)
        .shadow(true)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .browser_accelerator_keys(false)
        .zoom_hotkeys_enabled(false)
        .devtools(false)
        .resizable(true)
        .min_inner_size(24.0, 24.0)
        .inner_size(w, h);

    let use_win_physical = cfg!(windows) && physical_rect.is_some();

    if use_win_physical {
        builder = builder.visible(false);
    } else if let Some((px, py)) = position {
        // Place directly over the original cropped area on screen (Snipaste-style)
        builder = builder.position(px, py);
    } else {
        builder = builder.center();
    }

    let win = builder.build().map_err(|e| e.to_string())?;
    if use_win_physical {
        if let Some((px, py, pw, ph)) = physical_rect {
            platform::set_window_physical_bounds(&win, px, py, pw.max(24), ph.max(24), 1.0, true);
        }
    }
    app.state::<AppState>()
        .pin_window_meta
        .lock()
        .insert(label, (rel_path.to_string(), None));
    let _ = win.show();
    let _ = win.set_focus();
    Ok(())
}

#[tauri::command]
pub async fn open_pin_from_file(
    app: AppHandle,
    rel_path: String,
    width: Option<u32>,
    height: Option<u32>,
) -> Result<(), String> {
    open_pin_window(&app, &rel_path, width, height, None, None, None)
}

#[tauri::command]
pub async fn open_pin_from_base64(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    png_base64: String,
    width: Option<u32>,
    height: Option<u32>,
) -> Result<(), String> {
    let png_bytes = base64::engine::general_purpose::STANDARD
        .decode(&png_base64)
        .map_err(|e| format!("{}: {e}", crate::state::tr("图片解码失败", "Failed to decode image")))?;
    let data_root = state.storage.read().data_root.clone();
    let (rel, _) = crate::storage::allocate_timestamped_rel_path(&data_root, "temp", "pin", "png");
    fs::write(data_root.join(&rel), &png_bytes).map_err(|e| e.to_string())?;
    open_pin_window(&app, &rel, width, height, None, None, None)
}

#[tauri::command]
pub async fn open_pin_from_text(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    text: String,
) -> Result<(), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(crate::state::tr("文本为空，无法贴图", "Cannot pin empty text").into());
    }
    let key = Uuid::new_v4().to_string();
    state.pin_text_cache.lock().insert(key.clone(), text.clone());

    let label = format!("pin-{}", &key[..8]);
    let line_count = text.lines().count().clamp(1, 14) as f64;
    let longest_line = text
        .lines()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(20)
        .clamp(16, 60) as f64;
    let w = (longest_line * 9.0 + 48.0).clamp(240.0, 520.0);
    let h = (line_count * 22.0 + 56.0).clamp(110.0, 420.0);

    let url = format!("index.html?window=pin&textKey={key}");
    let win = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App(url.into()))
        .title("MortisBox Pin")
        .decorations(false)
        .shadow(true)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .browser_accelerator_keys(false)
        .zoom_hotkeys_enabled(false)
        .devtools(false)
        .resizable(true)
        .min_inner_size(160.0, 80.0)
        .inner_size(w, h)
        .center()
        .build()
        .map_err(|e| e.to_string())?;
    state
        .pin_window_meta
        .lock()
        .insert(label, (String::new(), Some(key)));
    let _ = win.show();
    let _ = win.set_focus();
    Ok(())
}

#[tauri::command]
pub fn get_pin_text(state: tauri::State<'_, AppState>, text_key: String) -> Option<String> {
    state.pin_text_cache.lock().get(&text_key).cloned()
}

#[tauri::command]
pub async fn copy_image_base64_to_clipboard(png_base64: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let png_bytes = base64::engine::general_purpose::STANDARD
            .decode(png_base64)
            .map_err(|e| format!("{}: {e}", crate::state::tr("图片解码失败", "Failed to decode image")))?;
        write_png_bytes_to_clipboard(&png_bytes)
    })
    .await
    .map_err(|e| format!("{}: {e}", crate::state::tr("复制图片失败", "Failed to copy image")))?
}

#[tauri::command]
pub fn save_image_base64_to_path(png_base64: String, dest_path: String) -> Result<(), String> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(&png_base64)
        .map_err(|e| format!("{}: {e}", crate::state::tr("图片解码失败", "Failed to decode image")))?;
    let dst = std::path::PathBuf::from(&dest_path);
    let ext = dst
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_else(|| "png".into());
    if ext == "jpg" || ext == "jpeg" || ext == "webp" || ext == "bmp" {
        let img = image::load_from_memory(&raw).map_err(|e| e.to_string())?;
        img.save(&dst).map_err(|e| e.to_string())?;
    } else {
        fs::write(&dst, &raw).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn cleanup_pin_window_meta(state: &AppState, label: &str) {
    if let Some((rel_path, text_key)) = state.pin_window_meta.lock().remove(label) {
        if rel_path.starts_with("temp/") {
            state.storage.read().delete_rel_file(&rel_path);
        }
        if let Some(key) = text_key {
            if !key.is_empty() {
                state.pin_text_cache.lock().remove(&key);
            }
        }
    }
}

#[tauri::command]
pub async fn close_pin_window(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    rel_path: String,
    text_key: Option<String>,
) -> Result<(), String> {
    let label = window.label().to_string();
    let _ = window.destroy();
    state.pin_window_meta.lock().remove(&label);
    if rel_path.starts_with("temp/") {
        state.storage.read().delete_rel_file(&rel_path);
    }
    if let Some(key) = text_key {
        if !key.is_empty() {
            state.pin_text_cache.lock().remove(&key);
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn run_native_ocr_on_base64(png_base64: String) -> Result<OcrResult, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&png_base64)
        .map_err(|e| format!("{}: {e}", crate::state::tr("图片解码失败", "Failed to decode image")))?;
    tokio::task::spawn_blocking(move || platform::run_native_ocr(&bytes))
        .await
        .map_err(|e| format!("{}: {e}", crate::state::tr("OCR 后台任务异常", "OCR background task error")))?
}

#[tauri::command]
pub async fn run_native_ocr_on_file(
    state: tauri::State<'_, AppState>,
    rel_path: String,
) -> Result<OcrResult, String> {
    let abs = state.storage.read().resolve_media_path(&rel_path)?;
    let bytes = fs::read(&abs).map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || platform::run_native_ocr(&bytes))
        .await
        .map_err(|e| format!("{}: {e}", crate::state::tr("OCR 后台任务异常", "OCR background task error")))?
}

fn scan_luma_for_qr(luma: &image::GrayImage, invert: bool) -> Vec<String> {
    let (w, h) = luma.dimensions();
    if w < 16 || h < 16 {
        return Vec::new();
    }
    let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(w as usize, h as usize, |x, y| {
        let p = luma.get_pixel(x as u32, y as u32)[0];
        if invert { 255u8.saturating_sub(p) } else { p }
    });
    let mut results = Vec::new();
    for grid in prepared.detect_grids() {
        if let Ok((_meta, content)) = grid.decode() {
            let trimmed = content.trim().to_string();
            if !trimmed.is_empty() && !results.contains(&trimmed) {
                results.push(trimmed);
            }
        }
    }
    results
}

fn decode_qr_from_bytes(bytes: &[u8]) -> Result<QrDecodeResult, String> {
    let mut img = image::load_from_memory(bytes)
        .map_err(|e| format!("{}: {e}", crate::state::tr("图片解码失败", "Failed to decode image")))?;
    let (w, h) = (img.width(), img.height());
    // Cap large screenshots to max 1600px on the longest edge to keep decoding fast and memory low
    const MAX_DIM: u32 = 1600;
    if w > MAX_DIM || h > MAX_DIM {
        img = img.resize(MAX_DIM, MAX_DIM, image::imageops::FilterType::Triangle);
    }
    let luma = img.to_luma8();
    let mut texts = scan_luma_for_qr(&luma, false);
    if texts.is_empty() {
        // Fallback for inverted (light-on-dark) QR codes
        texts = scan_luma_for_qr(&luma, true);
    }
    let text = texts.join("\n");
    let url = crate::modules::clipboard::extract_first_url(&text);
    Ok(QrDecodeResult { text, texts, url })
}

#[tauri::command]
pub async fn decode_qr_from_base64(png_base64: String) -> Result<QrDecodeResult, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&png_base64)
        .map_err(|e| format!("{}: {e}", crate::state::tr("图片解码失败", "Failed to decode image")))?;
    tokio::task::spawn_blocking(move || decode_qr_from_bytes(&bytes))
        .await
        .map_err(|e| format!("{}: {e}", crate::state::tr("扫码后台任务异常", "QR decode task error")))?
}

#[tauri::command]
pub async fn decode_qr_from_file(
    state: tauri::State<'_, AppState>,
    rel_path: String,
) -> Result<QrDecodeResult, String> {
    let abs = state.storage.read().resolve_media_path(&rel_path)?;
    let bytes = fs::read(&abs).map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || decode_qr_from_bytes(&bytes))
        .await
        .map_err(|e| format!("{}: {e}", crate::state::tr("扫码后台任务异常", "QR decode task error")))?
}

#[cfg(test)]
mod qr_tests {
    use super::decode_qr_from_bytes;
    use image::{GrayImage, ImageFormat, Luma};
    use std::io::Cursor;

    const SAMPLE_QR_25: &[&str] = &[
        "#######....###..#.#######",
        "#.....#...#..####.#.....#",
        "#.###.#.##.#..#...#.###.#",
        "#.###.#.#....###..#.###.#",
        "#.###.#.###..#..#.#.###.#",
        "#.....#.#..#..##..#.....#",
        "#######.#.#.#.#.#.#######",
        "........#.....#.#........",
        "#.#####.....#.....#####..",
        ".#..##..#.##.#...#.#...#.",
        "#####.#.##...####..#.#.##",
        "##.###..#.##.#.##.##....#",
        ".###..#....##.##.##.#.###",
        "#####...#.#.....#..#.#.#.",
        "#.....##..###..#..####.##",
        "#..#...#...#..#######...#",
        "#.#..##.####....#####.#..",
        "........##..#####...##...",
        "#######......##.#.#.#.###",
        "#.....#.##..##..#...##.#.",
        "#.###.#.###.#.#######.#.#",
        "#.###.#.#......#.##.#####",
        "#.###.#.#####..#.....##.#",
        "#.....#....#..#.##.###..#",
        "#######.##.#.....########",
    ];

    fn render_qr_png(invert: bool) -> Vec<u8> {
        let scale = 6u32;
        let quiet = 4u32;
        let n = SAMPLE_QR_25.len() as u32;
        let dim = (n + quiet * 2) * scale;
        let bg = if invert { 0u8 } else { 255u8 };
        let fg = if invert { 255u8 } else { 0u8 };
        let mut img = GrayImage::from_pixel(dim, dim, Luma([bg]));
        for (y, row) in SAMPLE_QR_25.iter().enumerate() {
            for (x, ch) in row.chars().enumerate() {
                if ch == '#' {
                    let px0 = (x as u32 + quiet) * scale;
                    let py0 = (y as u32 + quiet) * scale;
                    for dy in 0..scale {
                        for dx in 0..scale {
                            img.put_pixel(px0 + dx, py0 + dy, Luma([fg]));
                        }
                    }
                }
            }
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageLuma8(img)
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        png
    }

    #[test]
    fn decodes_normal_and_inverted_qr_pngs() {
        let res = decode_qr_from_bytes(&render_qr_png(false)).unwrap();
        assert_eq!(res.text, "https://example.com");
        assert_eq!(res.url.as_deref(), Some("https://example.com"));

        let inv = decode_qr_from_bytes(&render_qr_png(true)).unwrap();
        assert_eq!(inv.text, "https://example.com");
        assert_eq!(inv.url.as_deref(), Some("https://example.com"));
    }

    #[test]
    fn returns_empty_for_blank_image() {
        let img = GrayImage::from_pixel(120, 120, Luma([255u8]));
        let mut png = Vec::new();
        image::DynamicImage::ImageLuma8(img)
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let res = decode_qr_from_bytes(&png).unwrap();
        assert!(res.text.is_empty());
        assert!(res.texts.is_empty());
        assert!(res.url.is_none());
    }
}
