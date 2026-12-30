pub mod models;
pub mod modules;
pub mod platform;
pub mod state;
pub mod storage;

use crate::models::{PlatformPermissions, StorageInitStatus, StorageSummary, TempOrphanItem};
use crate::state::{tr, AppState};
use crate::storage::db::Database;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::http::{header, Response, StatusCode};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;
use tauri_plugin_opener::OpenerExt;

static TRAY_LEFT_CLICK_SEQ: AtomicU64 = AtomicU64::new(0);
static TRAY_LAST_LEFT_CLICK_MS: AtomicU64 = AtomicU64::new(0);
static TRAY_SUPPRESS_NEXT_LEFT_UP: AtomicBool = AtomicBool::new(false);
const TRAY_DOUBLE_CLICK_WINDOW_MS: u64 = 280;

fn current_unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn handle_tray_left_click(app: &AppHandle, rect: tauri::Rect) {
    if !app.state::<AppState>().settings.read().modules.clipboard {
        modules::clipboard::close_clipboard_history_popup(app.clone());
        return;
    }
    let _ = app.emit("clipboard-history-popup-tray-click", ());
    let now = current_unix_millis();
    let previous = TRAY_LAST_LEFT_CLICK_MS.swap(now, Ordering::SeqCst);
    if previous > 0 && now.saturating_sub(previous) <= TRAY_DOUBLE_CLICK_WINDOW_MS {
        TRAY_LEFT_CLICK_SEQ.fetch_add(1, Ordering::SeqCst);
        modules::clipboard::close_clipboard_history_popup(app.clone());
        show_or_rebuild_main_window(app);
        return;
    }

    let seq = TRAY_LEFT_CLICK_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    let app_c = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(TRAY_DOUBLE_CLICK_WINDOW_MS)).await;
        if TRAY_LEFT_CLICK_SEQ.load(Ordering::SeqCst) == seq {
            modules::clipboard::toggle_clipboard_history_popup(&app_c, Some(rect));
        }
    });
}

pub fn show_or_rebuild_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        platform::focus_window(&win);
        return;
    }
    // Build on async runtime so Windows native/tray callbacks never deadlock WebView2 creation
    let app_c = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = build_main_window(&app_c);
    });
}

pub fn toggle_or_rebuild_main_window(app: &AppHandle) {
    let Some(win) = app.get_webview_window("main") else {
        return show_or_rebuild_main_window(app);
    };
    let always_on_top = app.state::<AppState>().settings.read().always_on_top;
    if win.is_visible().unwrap_or(false)
        && !win.is_minimized().unwrap_or(false)
        && (always_on_top || platform::is_window_in_front(&win))
    {
        let _ = win.minimize();
    } else {
        platform::focus_window(&win);
    }
}

pub fn show_main_window_and_navigate(app: &AppHandle, tab: &str) {
    if let Some(win) = app.get_webview_window("main") {
        platform::focus_window(&win);
        let _ = app.emit("navigate-tab", tab);
        return;
    }
    let app_c = app.clone();
    let tab_owned = tab.to_string();
    tauri::async_runtime::spawn(async move {
        if build_main_window(&app_c).is_ok() {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            let _ = app_c.emit("navigate-tab", tab_owned);
        }
    });
}

pub fn show_main_window_and_navigate_proxy(
    app: &AppHandle,
    payload: crate::models::ProxyNavigatePayload,
) {
    if let Some(st) = app.try_state::<AppState>() {
        *st.pending_proxy_nav.lock() = Some(payload.clone());
    }
    if let Some(win) = app.get_webview_window("main") {
        platform::focus_window(&win);
        let _ = app.emit("proxy-navigate", &payload);
        return;
    }
    let app_c = app.clone();
    tauri::async_runtime::spawn(async move {
        if build_main_window(&app_c).is_ok() {
            tokio::time::sleep(std::time::Duration::from_millis(280)).await;
            let _ = app_c.emit("navigate-tab", "proxy");
            let _ = app_c.emit("proxy-navigate", &payload);
        }
    });
}

pub fn open_qrcode_in_main_window(app: &AppHandle, url: Option<String>) {
    if let Some(win) = app.get_webview_window("main") {
        platform::focus_window(&win);
        let _ = app.emit("open-qrcode", url);
        return;
    }
    let app_c = app.clone();
    tauri::async_runtime::spawn(async move {
        if build_main_window(&app_c).is_ok() {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            let _ = app_c.emit("open-qrcode", url);
        }
    });
}

#[tauri::command]
fn open_note_in_main_window(app: AppHandle, note_id: String) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        platform::focus_window(&win);
        let _ = app.emit("open-note", note_id);
        return Ok(());
    }
    let app_c = app.clone();
    tauri::async_runtime::spawn(async move {
        if build_main_window(&app_c).is_ok() {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            let _ = app_c.emit("open-note", note_id);
        }
    });
    Ok(())
}

fn build_main_window(app: &AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        platform::focus_window(&win);
        return Ok(());
    }

    let state = app.state::<AppState>();
    let always_on_top = state.settings.read().always_on_top;

    let win = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("MortisBox")
        .decorations(false)
        .shadow(true)
        .browser_accelerator_keys(false)
        .zoom_hotkeys_enabled(false)
        .devtools(false)
        .inner_size(1080.0, 720.0)
        .min_inner_size(800.0, 520.0)
        .always_on_top(always_on_top)
        .center()
        .build()
        .map_err(|e| e.to_string())?;
    platform::focus_window(&win);
    Ok(())
}

// ==================== Storage & Permission Commands ====================

#[tauri::command]
fn get_storage_init_status(state: tauri::State<'_, AppState>) -> StorageInitStatus {
    state.storage.read().status()
}

#[tauri::command]
async fn set_data_root(
    app: AppHandle,
    new_root: String,
    migrate_existing: bool,
) -> Result<StorageInitStatus, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let status = state
            .storage
            .write()
            .set_root(PathBuf::from(new_root), migrate_existing)?;
        let new_db = Arc::new(Database::open(&state.storage.read().db_path())?);
        *state.db.write() = new_db;
        Ok(status)
    })
    .await
    .map_err(|e| format!("{}: {e}", tr("迁移数据目录线程异常", "Failed to migrate data folder")))?
}

#[tauri::command]
async fn get_storage_summary(app: AppHandle) -> Result<StorageSummary, String> {
    tokio::task::spawn_blocking(move || app.state::<AppState>().storage.read().summary())
        .await
        .map_err(|e| format!("{}: {e}", tr("统计存储空间异常", "Failed to calculate storage usage")))
}

#[tauri::command]
fn open_folder_in_explorer(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    abs_path: String,
) -> Result<(), String> {
    let trimmed = abs_path.trim();
    if trimmed.is_empty() {
        return Err(tr("路径为空", "Path is empty").into());
    }

    let raw_path = PathBuf::from(trimmed);
    let path = if raw_path.is_absolute() {
        #[cfg(windows)]
        {
            PathBuf::from(trimmed.replace('/', "\\"))
        }
        #[cfg(not(windows))]
        {
            raw_path
        }
    } else {
        state.storage.read().resolve_media_path(trimmed)?
    };

    if path.is_file() {
        // Reveal file in its parent folder (highlight item in Explorer / Finder)
        return app
            .opener()
            .reveal_item_in_dir(&path)
            .map_err(|e| e.to_string());
    }

    let open_dir = |dir: &std::path::Path| -> Result<(), String> {
        let dir_str = dir.to_string_lossy();
        #[cfg(windows)]
        let clean = dir_str.strip_prefix(r"\\?\").unwrap_or(&dir_str).to_string();
        #[cfg(not(windows))]
        let clean = dir_str.to_string();
        app.opener()
            .open_path(clean, None::<&str>)
            .map_err(|e| e.to_string())
    };

    if path.is_dir() {
        return open_dir(&path);
    }

    if let Some(parent) = path.parent() {
        if parent.is_dir() {
            return open_dir(parent);
        }
    }

    Err(format!("{}: {}", tr("路径不存在", "Path does not exist"), path.display()))
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalPathStatus {
    path: String,
    exists: bool,
    is_dir: bool,
    byte_size: u64,
}

fn normalize_local_path(state: &AppState, raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(tr("路径为空", "Path is empty").into());
    }
    let raw_path = PathBuf::from(trimmed);
    if raw_path.is_absolute() {
        #[cfg(windows)]
        {
            Ok(PathBuf::from(trimmed.replace('/', "\\")))
        }
        #[cfg(not(windows))]
        {
            Ok(raw_path)
        }
    } else {
        state.storage.read().resolve_media_path(trimmed)
    }
}

#[tauri::command]
fn inspect_local_paths(
    state: tauri::State<'_, AppState>,
    paths: Vec<String>,
) -> Vec<LocalPathStatus> {
    paths
        .into_iter()
        .map(|raw| {
            let Ok(p) = normalize_local_path(&state, &raw) else {
                return LocalPathStatus {
                    path: raw,
                    exists: false,
                    is_dir: false,
                    byte_size: 0,
                };
            };
            match std::fs::metadata(&p) {
                Ok(meta) => LocalPathStatus {
                    path: raw,
                    exists: true,
                    is_dir: meta.is_dir(),
                    byte_size: if meta.is_file() { meta.len() } else { 0 },
                },
                Err(_) => LocalPathStatus {
                    path: raw,
                    exists: false,
                    is_dir: false,
                    byte_size: 0,
                },
            }
        })
        .collect()
}

#[tauri::command]
fn open_local_path(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    path: String,
) -> Result<(), String> {
    let resolved = normalize_local_path(&state, &path)?;
    if !resolved.exists() {
        return Err(format!("{}: {}", tr("路径不存在", "Path does not exist"), resolved.display()));
    }
    let p_str = resolved.to_string_lossy();
    #[cfg(windows)]
    let clean = p_str.strip_prefix(r"\\?\").unwrap_or(&p_str).to_string();
    #[cfg(not(windows))]
    let clean = p_str.to_string();
    app.opener()
        .open_path(clean, None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_media_file_to_path(
    app: AppHandle,
    rel_path: String,
    dest_path: String,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let src = state.storage.read().resolve_media_path(&rel_path)?;
        let dest = PathBuf::from(dest_path.trim());
        if dest.as_os_str().is_empty() {
            return Err(tr("保存路径为空", "Destination path is empty").into());
        }
        if let Ok(canon_dest) = dest.canonicalize() {
            if canon_dest == src {
                return Ok(());
            }
        }
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        std::fs::copy(&src, &dest).map_err(|e| e.to_string())?;
        Ok(())
    })
    .await
    .map_err(|e| format!("{}: {e}", tr("保存文件任务异常", "Failed to save file")))?
}

#[tauri::command]
async fn clean_folder(app: AppHandle, folder_key: String) -> Result<u64, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        match folder_key.as_str() {
            "temp" => {
                let res = state.storage.read().clean_temp_dir();
                modules::proxy::on_temp_dir_cleaned(&state);
                res
            }
            "thumbs" => state.storage.read().clean_thumbs_dir(),
            "clipboard" => {
                let files = state.db().clear_unpinned_clipboard()?;
                let storage = state.storage.read();
                let mut freed = 0u64;
                for f in files {
                    freed += storage.delete_rel_file(&f);
                }
                Ok(freed)
            }
            "models" => state.storage.read().clean_models_dir(),
            _ => Err(tr(
                "该目录存放永久用户资料，不支持一键清空",
                "This folder stores permanent user data and cannot be bulk-cleared",
            )
            .into()),
        }
    })
    .await
    .map_err(|e| format!("{}: {e}", tr("清理目录线程异常", "Failed to clean folder")))?
}

#[tauri::command]
fn list_temp_orphans(state: tauri::State<'_, AppState>) -> Vec<TempOrphanItem> {
    state.storage.read().scan_temp_orphans()
}

#[tauri::command]
fn discard_temp_file(state: tauri::State<'_, AppState>, rel_path: String) -> Result<(), String> {
    if !rel_path.starts_with("temp/") {
        return Err(tr(
            "仅允许删除 temp/ 目录内的临时文件",
            "Only temporary files inside temp/ can be discarded",
        )
        .into());
    }
    state.storage.read().delete_rel_file(&rel_path);
    Ok(())
}

#[tauri::command]
fn get_permissions() -> PlatformPermissions {
    platform::check_permissions()
}

#[tauri::command]
fn open_permission_settings(permission_key: String) -> Result<(), String> {
    platform::open_permission_settings(&permission_key)
}

// ==================== Custom `mortismedia://` Range Streaming Protocol ====================

fn handle_mortismedia_request(
    app: &AppHandle,
    request: tauri::http::Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    // Support CORS preflight & cross-origin canvas/video/image access from localhost / tauri origins
    if request.method() == tauri::http::Method::OPTIONS {
        return Response::builder()
            .status(StatusCode::NO_CONTENT)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, HEAD, OPTIONS")
            .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range, Content-Type")
            .header(
                header::ACCESS_CONTROL_EXPOSE_HEADERS,
                "Content-Range, Accept-Ranges, Content-Length",
            )
            .body(Vec::new())
            .unwrap();
    }

    let raw_path = request.uri().path().trim_start_matches('/');
    let decoded = percent_decode(raw_path);
    let is_temp = decoded.starts_with("temp/");

    let state = app.state::<AppState>();

    // Fast in-memory path for transient screenshot overlay frames (`mem/<key>`)
    if let Some(mem_key) = decoded.strip_prefix("mem/") {
        if let Some((bytes, mime)) = state.capture_image_cache.lock().get(mem_key).cloned() {
            return Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, mime)
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .header("Cross-Origin-Resource-Policy", "cross-origin")
                .header(header::CACHE_CONTROL, "no-store")
                .header(header::CONTENT_LENGTH, bytes.len().to_string())
                .body(bytes)
                .unwrap();
        }
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(Vec::new())
            .unwrap();
    }

    let abs_path = if let Some(ext_token) = decoded.strip_prefix("ext/") {
        match state.external_media_map.lock().get(ext_token).cloned() {
            Some(p) if p.is_file() => p,
            _ => {
                return Response::builder()
                    .status(StatusCode::NOT_FOUND)
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(Vec::new())
                    .unwrap();
            }
        }
    } else {
        match state.storage.read().resolve_media_path(&decoded) {
            Ok(p) => p,
            Err(_) => {
                return Response::builder()
                    .status(StatusCode::NOT_FOUND)
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(Vec::new())
                    .unwrap();
            }
        }
    };

    let Ok(mut file) = File::open(&abs_path) else {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(Vec::new())
            .unwrap();
    };
    let total_len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mime = guess_mime(&abs_path);
    let cache_ctrl = if is_temp { "no-store" } else { "private, max-age=60" };

    if request.method() == tauri::http::Method::HEAD {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CACHE_CONTROL, cache_ctrl)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(
                header::ACCESS_CONTROL_EXPOSE_HEADERS,
                "Content-Range, Accept-Ranges, Content-Length",
            )
            .header("Cross-Origin-Resource-Policy", "cross-origin")
            .header(header::CONTENT_LENGTH, total_len.to_string())
            .body(Vec::new())
            .unwrap();
    }

    // RFC 9110 compliant HTTP Range support (handles open-ended `bytes=0-`, explicit `start-end`, and suffix `bytes=-N` for MP4 moov atoms)
    if let Some(range_hdr) = request
        .headers()
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
    {
        match parse_byte_range(range_hdr, total_len) {
            Some((start, end, is_open_ended)) => {
                let max_chunk = if is_open_ended {
                    4 * 1024 * 1024u64
                } else {
                    16 * 1024 * 1024u64
                };
                let chunk_len = (end - start + 1).min(max_chunk);
                let clamped_end = start + chunk_len - 1;
                let mut buf = vec![0u8; chunk_len as usize];
                if file.seek(SeekFrom::Start(start)).is_ok() && file.read_exact(&mut buf).is_ok() {
                    return Response::builder()
                        .status(StatusCode::PARTIAL_CONTENT)
                        .header(header::CONTENT_TYPE, mime)
                        .header(header::ACCEPT_RANGES, "bytes")
                        .header(header::CACHE_CONTROL, cache_ctrl)
                        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                        .header(
                            header::ACCESS_CONTROL_EXPOSE_HEADERS,
                            "Content-Range, Accept-Ranges, Content-Length",
                        )
                        .header("Cross-Origin-Resource-Policy", "cross-origin")
                        .header(
                            header::CONTENT_RANGE,
                            format!("bytes {start}-{clamped_end}/{total_len}"),
                        )
                        .header(header::CONTENT_LENGTH, chunk_len.to_string())
                        .body(buf)
                        .unwrap();
                }
            }
            None => {
                return Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{total_len}"))
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(Vec::new())
                    .unwrap();
            }
        }
    }

    // Standard 200 OK for non-Range requests (never send unsolicited 206 Partial Content, which breaks Chromium <video>)
    let mut buf = Vec::with_capacity(total_len.min(16 * 1024 * 1024) as usize);
    let _ = file.read_to_end(&mut buf);
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, cache_ctrl)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            "Content-Range, Accept-Ranges, Content-Length",
        )
        .header("Cross-Origin-Resource-Policy", "cross-origin")
        .header(header::CONTENT_LENGTH, buf.len().to_string())
        .body(buf)
        .unwrap()
}

/// Parse single HTTP Range specifier: `bytes=start-`, `bytes=start-end`, or `bytes=-suffix`.
/// Returns `(start, end_inclusive, is_open_ended)`.
fn parse_byte_range(hdr: &str, total: u64) -> Option<(u64, u64, bool)> {
    if total == 0 {
        return None;
    }
    let spec = hdr.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    let (s, e) = spec.split_once('-')?;
    let s = s.trim();
    let e = e.trim();
    if s.is_empty() {
        // Suffix byte range: `bytes=-N` (last N bytes of file)
        let suffix: u64 = e.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        return Some((start, total - 1, false));
    }
    let start: u64 = s.parse().ok()?;
    if start >= total {
        return None;
    }
    if e.is_empty() {
        Some((start, total - 1, true))
    } else {
        let end = e.parse::<u64>().ok()?.min(total - 1);
        if start <= end {
            Some((start, end, false))
        } else {
            None
        }
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn guess_mime(path: &std::path::Path) -> &'static str {
    match path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("bmp") => "image/bmp",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        Some("m4a") => "audio/mp4",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("ogg") => "audio/ogg",
        _ => "application/octet-stream",
    }
}

#[tauri::command]
async fn toggle_deskpin_picker(
    app: AppHandle,
    hide_main: Option<bool>,
) -> Result<bool, String> {
    if hide_main.unwrap_or(false) {
        if let Some(main_win) = app.get_webview_window("main") {
            let _ = main_win.hide();
            tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        }
    }
    platform::toggle_deskpin_picker()
}

// ==================== System Tray Setup ====================

fn build_tray_menu(
    app: &AppHandle,
    settings: &crate::models::AppSettings,
) -> Result<Menu<tauri::Wry>, Box<dyn std::error::Error>> {
    let state = app.state::<AppState>();
    let is_en = settings.language == "en";

    let open_label = if is_en {
        "Open MortisBox"
    } else {
        "打开 MortisBox 主窗口"
    };
    let clipboard_prefix = if is_en { "Clipboard" } else { "剪贴板" };
    let shot_prefix = if is_en {
        "Region Screenshot"
    } else {
        "区域截图"
    };
    let rec_prefix = if is_en {
        "Recorder"
    } else {
        "录制面板"
    };
    #[cfg(windows)]
    let deskpin_prefix = if is_en {
        "Pin Window"
    } else {
        "置顶窗口"
    };
    #[cfg(target_os = "macos")]
    let scroll_label = if is_en {
        "Reverse Mouse Scroll"
    } else {
        "开启鼠标滚轮反转"
    };
    let pause_hk_label = if is_en {
        "Pause All Hotkeys"
    } else {
        "暂停全部快捷键"
    };
    let open_dir_label = if is_en {
        "Open Data Folder"
    } else {
        "打开本地数据目录"
    };
    let settings_label = if is_en { "Settings" } else { "设置" };
    let quit_label = if is_en { "Quit" } else { "彻底退出" };

    let open_item = MenuItem::with_id(app, "tray_open", open_label, true, None::<&str>)?;
    let clipboard_item = MenuItem::with_id(
        app,
        "tray_clipboard",
        format!(
            "{clipboard_prefix}{}",
            if settings.hotkeys.open_clipboard.is_empty() {
                String::new()
            } else {
                format!(" ({})", settings.hotkeys.open_clipboard)
            }
        ),
        settings.modules.clipboard,
        None::<&str>,
    )?;
    let shot_item = MenuItem::with_id(
        app,
        "tray_screenshot",
        format!(
            "{shot_prefix}{}",
            if settings.hotkeys.screenshot.is_empty() {
                String::new()
            } else {
                format!(" ({})", settings.hotkeys.screenshot)
            }
        ),
        true,
        None::<&str>,
    )?;
    let rec_hotkey = if !settings.hotkeys.toggle_screen_record.is_empty() {
        &settings.hotkeys.toggle_screen_record
    } else {
        &settings.hotkeys.toggle_audio_record
    };
    let region_recording = state.recording_state.lock().region.is_some();
    let rec_label = if region_recording {
        if is_en {
            "Show Recording Controls"
        } else {
            "显示录制控制条"
        }
        .to_string()
    } else if rec_hotkey.is_empty() {
        rec_prefix.to_string()
    } else {
        format!("{rec_prefix} ({rec_hotkey})")
    };
    let rec_item = MenuItem::with_id(
        app,
        "tray_record",
        rec_label,
        true,
        None::<&str>,
    )?;
    #[cfg(windows)]
    let deskpin_item = MenuItem::with_id(
        app,
        "tray_deskpin",
        format!(
            "{deskpin_prefix}{}",
            if settings.hotkeys.deskpin.is_empty() {
                String::new()
            } else {
                format!(" ({})", settings.hotkeys.deskpin)
            }
        ),
        true,
        None::<&str>,
    )?;
    #[cfg(target_os = "macos")]
    let scroll_item = CheckMenuItem::with_id(
        app,
        "tray_scroll_reverse",
        scroll_label,
        true,
        settings.scroll_reverse.enabled,
        None::<&str>,
    )?;
    let pause_hk_item = CheckMenuItem::with_id(
        app,
        "tray_pause_hotkeys",
        pause_hk_label,
        true,
        settings.hotkeys.paused,
        None::<&str>,
    )?;
    let proxy_running = modules::proxy::is_proxy_running(&state);
    let proxy_label = if is_en {
        if proxy_running {
            "Network Proxy (Running)"
        } else {
            "Network Proxy"
        }
    } else if proxy_running {
        "网络代理（运行中）"
    } else {
        "网络代理"
    };
    let proxy_item = CheckMenuItem::with_id(
        app,
        "tray_toggle_proxy",
        proxy_label,
        true,
        proxy_running,
        None::<&str>,
    )?;
    let restore_net_label = if is_en {
        "Emergency Restore System Proxy"
    } else {
        "紧急恢复系统网络代理"
    };
    let restore_net_item = MenuItem::with_id(
        app,
        "tray_restore_sysproxy",
        restore_net_label,
        true,
        None::<&str>,
    )?;
    let show_restore_net = modules::proxy::is_system_proxy_active(&state)
        || state.storage.read().proxy_sysproxy_backup_path().exists();
    #[cfg(target_os = "macos")]
    {
        *state.tray_scroll_item.lock() = Some(scroll_item.clone());
    }
    *state.tray_pause_hk_item.lock() = Some(pause_hk_item.clone());
    let open_dir_item =
        MenuItem::with_id(app, "tray_open_dir", open_dir_label, true, None::<&str>)?;
    let settings_item =
        MenuItem::with_id(app, "tray_settings", settings_label, true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "tray_quit", quit_label, true, None::<&str>)?;

    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let mut items: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = Vec::new();
    items.push(&open_item);
    items.push(&clipboard_item);
    items.push(&sep1);
    items.push(&shot_item);
    items.push(&rec_item);
    #[cfg(windows)]
    items.push(&deskpin_item);
    items.push(&sep2);
    #[cfg(target_os = "macos")]
    items.push(&scroll_item);
    if settings.modules.proxy {
        items.push(&proxy_item);
        if show_restore_net {
            items.push(&restore_net_item);
        }
    }
    items.push(&pause_hk_item);
    items.push(&sep3);
    items.push(&open_dir_item);
    items.push(&settings_item);
    items.push(&quit_item);

    let menu = Menu::with_items(app, &items)?;

    Ok(menu)
}

pub fn refresh_system_tray(app: &AppHandle, settings: &crate::models::AppSettings) {
    if let Some(tray) = app.tray_by_id("main-tray") {
        if let Ok(menu) = build_tray_menu(app, settings) {
            let _ = tray.set_menu(Some(menu));
        }
        let tip = if settings.language == "en" {
            "MortisBox — Lightweight Desktop Utility Hub"
        } else {
            "MortisBox — 轻量桌面效率工具箱"
        };
        let _ = tray.set_tooltip(Some(tip));
    }
}

fn setup_system_tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let state = app.state::<AppState>();
    let settings = state.settings.read().clone();
    let menu = build_tray_menu(app, &settings)?;
    let tooltip = if settings.language == "en" {
        "MortisBox — Lightweight Desktop Utility Hub"
    } else {
        "MortisBox — 轻量桌面效率工具箱"
    };

    let mut builder = TrayIconBuilder::with_id("main-tray")
        .menu(&menu)
        .tooltip(tooltip)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "tray_open" => show_or_rebuild_main_window(app),
            "tray_clipboard" => modules::clipboard::toggle_clipboard_history_popup(app, None),
            "tray_screenshot" => {
                modules::hotkeys::dispatch_hotkey_action(app, "screenshot");
            }
            "tray_record" => {
                if app.state::<AppState>().recording_state.lock().region.is_some() {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = modules::recorder::open_recorder_bar_window(&app, "screen");
                    });
                } else {
                    modules::hotkeys::dispatch_hotkey_action(app, "toggleScreenRecord");
                }
            }
            "tray_deskpin" => {
                modules::hotkeys::dispatch_hotkey_action(app, "deskpin");
            }
            "tray_scroll_reverse" => {
                modules::hotkeys::dispatch_hotkey_action(app, "toggleScrollReverse");
            }
            "tray_toggle_proxy" => {
                modules::hotkeys::dispatch_hotkey_action(app, "toggleProxy");
            }
            "tray_restore_sysproxy" => {
                let st = app.state::<AppState>();
                let _ = modules::proxy::proxy_emergency_restore_system_proxy(app.clone(), st);
            }
            "tray_pause_hotkeys" => {
                let st = app.state::<AppState>();
                let mut next = st.settings.read().clone();
                next.hotkeys.paused = !next.hotkeys.paused;
                let path = st.storage.read().settings_path();
                if modules::settings::write_settings_to_disk(&path, &next).is_ok() {
                    *st.settings.write() = next.clone();
                    let _ = modules::settings::apply_runtime_settings(app, &next);
                }
            }
            "tray_open_dir" => {
                let root = app
                    .state::<AppState>()
                    .storage
                    .read()
                    .data_root
                    .to_string_lossy()
                    .to_string();
                let _ = app.opener().open_path(root, None::<&str>);
            }
            "tray_settings" => show_main_window_and_navigate(app, "settings"),
            "tray_quit" => {
                cleanup_on_exit(app);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    rect,
                    ..
                } => {
                    if !TRAY_SUPPRESS_NEXT_LEFT_UP.swap(false, Ordering::SeqCst) {
                        handle_tray_left_click(tray.app_handle(), rect);
                    }
                }
                TrayIconEvent::Click {
                    button: MouseButton::Right,
                    button_state: MouseButtonState::Up,
                    ..
                } => {
                    TRAY_LEFT_CLICK_SEQ.fetch_add(1, Ordering::SeqCst);
                }
                TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => {
                    TRAY_SUPPRESS_NEXT_LEFT_UP.store(true, Ordering::SeqCst);
                    TRAY_LEFT_CLICK_SEQ.fetch_add(1, Ordering::SeqCst);
                    modules::clipboard::close_clipboard_history_popup(tray.app_handle().clone());
                    show_or_rebuild_main_window(tray.app_handle());
                }
                _ => {}
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app)?;
    Ok(())
}

fn cleanup_on_exit(app: &AppHandle) {
    modules::recorder::close_region_frame_window(app);
    modules::proxy::lan::close_proxy_lan_popup(app);
    platform::shutdown_deskpin();
    platform::stop_system_wake_listener();
    platform::stop_clipboard_listener();
    if let Some(st) = app.try_state::<AppState>() {
        modules::mcp::shutdown_mcp_runtime(&st);
        modules::proxy::shutdown_proxy_runtime(&st);
    }
    let (scroll_handle, active_rec) = {
        let st = app.state::<AppState>();
        let s = st.scroll_reverser.lock().take();
        let r = st.active_recorder.lock().take();
        (s, r)
    };
    if let Some(mut h) = scroll_handle {
        h.stop();
    }
    if let Some(rec) = active_rec {
        let _ = rec.stop();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            // If launched again manually (without --silent), reveal & focus the existing instance
            if !argv.iter().any(|a| a == "--silent" || a == "--silent-update") {
                show_or_rebuild_main_window(app);
            }
        }))
        .plugin(
            tauri::plugin::Builder::<tauri::Wry, ()>::new("mortisbox-state")
                .setup(|app, _api| {
                    let app_state = AppState::new()
                        .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
                    app.manage(app_state);
                    Ok(())
                })
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--silent"]),
        ))
        .register_asynchronous_uri_scheme_protocol("mortismedia", |ctx, req, responder| {
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                let resp = handle_mortismedia_request(&app, req);
                responder.respond(resp);
            });
        })
        .setup(|app| {
            let handle = app.handle();
            setup_system_tray(handle)?;

            let state = app.state::<AppState>();
            // Fast single-stat check: if a previous crash left system proxy modified, restore it cleanly
            modules::proxy::recover_crashed_system_proxy_if_needed(&state);
            // Install Ctrl+C / console close / SIGTERM handlers to restore system proxy on exit
            modules::proxy::guard::install_signal_handlers_once();
            let settings = state.settings.read().clone();

            // Update restarts stay in the tray regardless of the login preference.
            let launched_silent = std::env::args().any(|a| {
                a == "--silent-update" || (a == "--silent" && settings.silent_startup)
            });
            if !launched_silent {
                let _ = build_main_window(handle);
            }

            // Apply initial runtime hooks (scroll reverse, F1 screenshot hotkey, autostart)
            let _ = modules::settings::apply_runtime_settings(handle, &settings);

            // Start ultra-low-footprint background listeners
            modules::clipboard::start_clipboard_watcher(handle.clone());
            modules::reminders::start_reminder_scheduler(handle.clone());
            modules::updater::spawn_startup_update_check(handle.clone());

            // Lazily pre-warm hidden capture overlay so even the very first F1 press opens in < 50ms
            if settings.modules.screenshot {
                let prewarm_handle = handle.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
                    modules::capture::prewarm_capture_overlay(&prewarm_handle);
                });
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            // Memory discipline: closing the main window destroys WebView while keeping tray resident
            if window.label() == "main" {
                match event {
                    WindowEvent::CloseRequested { api, .. } => {
                        let st = window.app_handle().state::<AppState>();
                        if st
                            .hotkeys_recording_suspended
                            .swap(false, Ordering::SeqCst)
                        {
                            let s = st.settings.read().clone();
                            let _ = modules::hotkeys::sync_hotkeys(
                                window.app_handle(),
                                &s.hotkeys,
                                &s.modules,
                                &s.clipboard,
                            );
                        }
                        let close_to_tray = st.settings.read().close_to_tray;
                        if close_to_tray {
                            api.prevent_close();
                            let _ = window.destroy();
                        }
                    }
                    WindowEvent::Destroyed => {
                        let st = window.app_handle().state::<AppState>();
                        if st
                            .hotkeys_recording_suspended
                            .swap(false, Ordering::SeqCst)
                        {
                            let s = st.settings.read().clone();
                            let _ = modules::hotkeys::sync_hotkeys(
                                window.app_handle(),
                                &s.hotkeys,
                                &s.modules,
                                &s.clipboard,
                            );
                        }
                    }
                    _ => {}
                }
            } else if window.label() == modules::recorder::RECORDER_BAR_LABEL {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    let state = window.app_handle().state::<AppState>();
                    if state.recording_state.lock().region.is_some() {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            } else if window.label() == "scroll-capture" {
                if let WindowEvent::Destroyed = event {
                    modules::scroll_capture::cleanup(window.app_handle());
                }
            } else if window.label() == "capture-overlay" {
                match event {
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        let state = window.app_handle().state::<AppState>();
                        modules::capture::close_capture_session_internal(window.app_handle(), &state, None);
                    }
                    WindowEvent::Destroyed => {
                        let state = window.app_handle().state::<AppState>();
                        modules::capture::cleanup_all_capture_sessions(&state);
                    }
                    _ => {}
                }
            } else if window.label() == modules::clipboard::CLIPBOARD_HISTORY_POPUP_LABEL {
                match event {
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        modules::clipboard::close_clipboard_history_popup(window.app_handle().clone());
                    }
                    _ => {}
                }
            } else if window.label().starts_with("pin-") {
                if let WindowEvent::Destroyed = event {
                    let state = window.app_handle().state::<AppState>();
                    modules::capture::cleanup_pin_window_meta(&state, window.label());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            // Storage & Permissions
            get_storage_init_status,
            set_data_root,
            get_storage_summary,
            open_folder_in_explorer,
            inspect_local_paths,
            open_local_path,
            save_media_file_to_path,
            clean_folder,
            list_temp_orphans,
            discard_temp_file,
            get_permissions,
            open_permission_settings,
            // Settings & Hotkeys
            modules::settings::get_settings,
            modules::settings::save_settings,
            modules::settings::save_recorder_settings,
            modules::settings::save_workspace_order,
            modules::settings::reset_default_hotkeys,
            modules::settings::toggle_scroll_reverse,
            modules::hotkeys::set_hotkeys_suspended,
            modules::settings::set_window_always_on_top,
            toggle_deskpin_picker,
            // Clipboard
            modules::clipboard::list_clipboard_items,
            modules::clipboard::copy_clipboard_item,
            modules::clipboard::toggle_pin_clipboard_item,
            modules::clipboard::delete_clipboard_item,
            modules::clipboard::clear_clipboard_history,
            modules::clipboard::clipboard_item_to_note,
            modules::clipboard::get_clipboard_url_popup_state,
            modules::clipboard::open_url_in_browser,
            modules::clipboard::open_clipboard_popup_url,
            modules::clipboard::present_clipboard_url_popup,
            modules::clipboard::dismiss_clipboard_url_popup,
            modules::clipboard::close_clipboard_history_popup,
            modules::clipboard::present_clipboard_history_popup,
            // Notes
            modules::notes::list_notes,
            modules::notes::upsert_note,
            modules::notes::add_note_attachment_from_path,
            modules::notes::add_note_attachment_from_bytes,
            modules::notes::delete_note_attachment,
            modules::notes::soft_delete_note,
            modules::notes::restore_note,
            modules::notes::permanent_delete_note,
            modules::notes::empty_note_trash,
            // Reminders
            modules::reminders::list_reminders,
            modules::reminders::upsert_reminder,
            modules::reminders::snooze_reminder,
            modules::reminders::complete_reminder,
            modules::reminders::delete_reminder,
            // Capture, Pin, Native OCR
            modules::capture::start_screenshot_capture,
            modules::capture::pick_recording_region,
            modules::capture::confirm_recording_region,
            modules::capture::get_capture_session,
            modules::capture::get_active_capture_session,
            modules::capture::close_capture_session,
            modules::capture::save_screenshot_crop,
            modules::scroll_capture::start_scroll_capture,
            modules::scroll_capture::poll_scroll_capture,
            modules::scroll_capture::copy_scroll_capture,
            modules::scroll_capture::edit_scroll_capture,
            modules::scroll_capture::take_scroll_capture_png,
            modules::capture::save_image_to_library,
            modules::capture::save_image_file_to_library,
            modules::capture::has_media_source_saved,
            modules::capture::overwrite_image_record,
            modules::capture::open_pin_from_file,
            modules::capture::open_pin_from_base64,
            modules::capture::open_pin_from_text,
            modules::capture::get_pin_text,
            modules::capture::copy_image_base64_to_clipboard,
            modules::capture::save_image_base64_to_path,
            modules::capture::close_pin_window,
            modules::capture::run_native_ocr_on_base64,
            modules::capture::run_native_ocr_on_file,
            modules::capture::decode_qr_from_base64,
            modules::capture::decode_qr_from_file,
            open_note_in_main_window,
            // Recording, Trim, Multi-track Video/Audio/Image Editor & Export
            modules::recorder::list_displays,
            modules::recorder::list_audio_devices,
            modules::recorder::open_recorder_bar,
            modules::recorder::set_region_recorder_bar_compact,
            modules::recorder::get_recording_state,
            modules::recorder::start_recording,
            modules::recorder::pause_recording,
            modules::recorder::resume_recording,
            modules::recorder::stop_recording,
            modules::recorder::cancel_recording,
            modules::recorder::get_recording_draft,
            modules::recorder::open_media_editor,
            modules::recorder::import_local_media_for_editor,
            modules::recorder::stage_editor_track_media,
            modules::recorder::release_external_media_tokens,
            modules::recorder::stage_overlay_image,
            modules::recorder::stage_overlay_png_base64,
            modules::recorder::export_recorded_media,
            modules::recorder::finish_recording_editor,
            modules::recorder::list_media_records,
            modules::recorder::rename_media_record,
            modules::recorder::delete_media_record,
            modules::recorder::list_media_folders,
            modules::recorder::create_media_folder,
            modules::recorder::rename_media_folder,
            modules::recorder::toggle_pin_media_folder,
            modules::recorder::reorder_media_folders,
            modules::recorder::delete_media_folder,
            modules::recorder::move_media_records_to_folder,
            // Optional Extensions & Offline ASR
            modules::asr::list_extensions,
            modules::asr::download_extension,
            modules::asr::uninstall_extension,
            modules::asr::transcribe_media_record,
            modules::asr::transcript_to_note,
            // App Updates
            modules::updater::get_update_status,
            modules::updater::dismiss_update_badge,
            modules::updater::check_for_updates,
            modules::updater::install_latest_update,
            // Network Proxy & MITM
            modules::proxy::proxy_get_status,
            modules::proxy::proxy_start,
            modules::proxy::proxy_stop,
            modules::proxy::proxy_toggle_system_proxy,
            modules::proxy::proxy_emergency_restore_system_proxy,
            modules::proxy::proxy_set_paused,
            modules::proxy::proxy_list_exchanges,
            modules::proxy::proxy_search_exchanges,
            modules::proxy::proxy_get_exchange_detail,
            modules::proxy::proxy_load_body,
            modules::proxy::proxy_save_body_to_file,
            modules::proxy::proxy_clear_exchanges,
            modules::proxy::proxy_replay_request,
            modules::proxy::proxy_exchange_to_note,
            modules::proxy::proxy_install_ca,
            modules::proxy::proxy_reset_ca,
            modules::proxy::proxy_list_rule_groups,
            modules::proxy::proxy_upsert_rule_group,
            modules::proxy::proxy_delete_rule_group,
            modules::proxy::proxy_list_rules,
            modules::proxy::proxy_upsert_rule,
            modules::proxy::proxy_delete_rule,
            modules::proxy::proxy_get_filter_config,
            modules::proxy::proxy_save_filter_config,
            modules::proxy::proxy_get_fault_config,
            modules::proxy::proxy_save_fault_config,
            modules::proxy::proxy_list_running_apps,
            modules::proxy::lan::proxy_get_lan_popup_state,
            modules::proxy::lan::proxy_present_lan_popup,
            modules::proxy::lan::proxy_dismiss_lan_popup,
            modules::proxy::lan::proxy_lan_popup_only_devices,
            modules::proxy::lan::proxy_lan_popup_open_filters,
            modules::proxy::lan::proxy_list_lan_devices,
            modules::proxy::lan::proxy_take_pending_nav,
            // Local MCP Server
            modules::mcp::mcp_get_status,
            modules::mcp::mcp_regenerate_token,
        ])
        .build(tauri::generate_context!())
        .expect("error while building MortisBox")
        .run(|app_handle, event| match event {
            tauri::RunEvent::ExitRequested { api, code, .. } => {
                // Keep tray resident when the last WebView window is destroyed to save RAM;
                // explicit `app.exit(0)` (e.g. tray_quit) passes `Some(0)` and exits cleanly.
                if code.is_none() {
                    let close_to_tray = app_handle
                        .try_state::<AppState>()
                        .map(|st| st.settings.read().close_to_tray)
                        .unwrap_or(true);
                    if close_to_tray {
                        api.prevent_exit();
                    }
                }
            }
            tauri::RunEvent::Exit => {
                cleanup_on_exit(app_handle);
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => {
                show_or_rebuild_main_window(app_handle);
            }
            _ => {}
        });
}

#[cfg(test)]
mod range_tests {
    use super::parse_byte_range;

    #[test]
    fn parses_open_explicit_and_suffix_byte_ranges() {
        assert_eq!(parse_byte_range("bytes=0-", 1000), Some((0, 999, true)));
        assert_eq!(parse_byte_range("bytes=100-199", 1000), Some((100, 199, false)));
        assert_eq!(parse_byte_range("bytes=500-9999", 1000), Some((500, 999, false)));
        assert_eq!(parse_byte_range("bytes=-200", 1000), Some((800, 999, false)));
        assert_eq!(parse_byte_range("bytes=-5000", 1000), Some((0, 999, false)));
        assert_eq!(parse_byte_range("bytes=1000-", 1000), None);
        assert_eq!(parse_byte_range("bytes=-0", 1000), None);
        assert_eq!(parse_byte_range("bytes=0-", 0), None);
    }
}
