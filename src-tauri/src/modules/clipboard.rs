use crate::models::{ClipboardItem, ClipboardUrlPopupState, NoteItem, UpsertNotePayload};
use crate::platform;
use crate::state::AppState;
use arboard::{Clipboard, ImageData};
use chrono::Utc;
use image::{ImageBuffer, Rgba};
use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt;
use uuid::Uuid;

static LAST_IMAGE_HASH: AtomicU64 = AtomicU64::new(0);
static LAST_TEXT_HASH: AtomicU64 = AtomicU64::new(0);
static URL_POPUP_SEQ: AtomicU64 = AtomicU64::new(0);
/// Serializes all `arboard` clipboard accesses process-wide.
/// On Windows, `clipboard-win` calls `OpenClipboard(NULL)`, which is NOT mutually exclusive across
/// threads within the same process; concurrent `GetClipboardData` calls corrupt the heap (`0xc0000374`).
static CLIPBOARD_LOCK: parking_lot::Mutex<()> = parking_lot::const_mutex(());
/// Coalesces rapid `WM_CLIPBOARDUPDATE` bursts onto a single background worker instead of spawning
/// one concurrent blocking task per notification.
static WATCHER_PENDING: AtomicBool = AtomicBool::new(false);
static WATCHER_RUNNING: AtomicBool = AtomicBool::new(false);
/// Tracks whether the current popup WebView has finished rendering its first frame and been revealed.
/// Prevents a duplicate clipboard event from prematurely showing an unrendered window.
static URL_POPUP_READY: AtomicBool = AtomicBool::new(false);
/// Serializes popup get-or-create. Tauri's duplicate-label check runs BEFORE the native window is
/// created and registered, so two concurrent builds both pass it: the second registration overwrites
/// the first and leaves an orphan popup that Tauri can no longer close or talk to.
static URL_POPUP_GUARD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static CLIPBOARD_HISTORY_POPUP_GUARD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static CLIPBOARD_HISTORY_POPUP_VISIBLE: AtomicBool = AtomicBool::new(false);
static CLIPBOARD_HISTORY_POPUP_DESIRED_VISIBLE: AtomicBool = AtomicBool::new(false);

pub const URL_POPUP_LABEL: &str = "clipboard-url-popup";
pub const CLIPBOARD_HISTORY_POPUP_LABEL: &str = "clipboard-history-popup";
const URL_POPUP_DURATION_MS: u64 = 3000;

const COMMON_WEB_TLDS: &[&str] = &[
    "com", "cn", "net", "org", "edu", "gov", "io", "co", "ai", "dev", "app", "me", "tv", "gg",
    "xyz", "top", "vip", "info", "biz", "site", "online", "tech", "store", "cloud", "pro", "club",
    "icu", "fun", "live", "wiki", "blog", "news", "shop", "link", "im", "to", "uk", "jp", "kr",
    "de", "fr", "ca", "au", "hk", "tw", "sg", "eu", "us", "ly", "be", "gl", "so", "fm", "la",
    "cc", "ac", "asia", "mobi", "name", "tel", "page", "win", "wang", "xin", "ren", "red", "pub",
    "ltd", "group", "team", "zone", "world", "space", "life", "today", "plus", "show", "video",
    "music", "game", "games", "chat", "social", "design", "studio", "digital", "media", "network",
    "systems", "solutions", "center", "company", "services", "support", "academy", "software",
    "tools", "run", "codes", "wtf", "moe", "in", "ru", "it", "nl", "se", "ch", "es", "br", "pl",
    "cz", "id", "vn", "th", "my", "ph", "nz", "mx", "tr", "ua", "il", "za", "at", "dk", "no",
    "fi", "ie", "pt", "gr", "hu", "ro", "sk", "bg", "hr", "si", "ee", "lv", "lt", "is", "lu",
    "mt", "cy",
];

const DISALLOWED_FILE_EXTS: &[&str] = &[
    "md", "txt", "js", "ts", "py", "go", "rb", "ps1", "bat", "cmd", "exe", "dll", "png", "jpg",
    "jpeg", "gif", "webp", "svg", "mp3", "mp4", "wav", "m4a", "pdf", "doc", "docx", "xls", "xlsx",
    "ppt", "pptx", "zip", "rar", "7z", "tar", "gz", "json", "yaml", "yml", "toml", "xml", "html",
    "htm", "css", "scss", "vue", "jsx", "tsx", "java", "kt", "swift", "cpp", "hpp", "cs", "php",
    "sql", "db", "log", "ini", "cfg", "conf", "env", "lock", "map", "bak", "tmp", "iso", "dmg",
    "pkg", "msi", "apk",
];

fn is_url_body_char(c: char) -> bool {
    c.is_ascii_graphic() && !matches!(c, '"' | '\'' | '<' | '>' | '`' | '{' | '}' | '|' | '\\' | '^')
}

fn trim_trailing_url_punct(raw: &str) -> &str {
    let mut s = raw;
    while let Some(last) = s.chars().last() {
        let strip = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '>' => true,
            ')' => s.matches('(').count() < s.matches(')').count(),
            ']' => s.matches('[').count() < s.matches(']').count(),
            _ => false,
        };
        if strip {
            s = &s[..s.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    s
}

fn split_authority_and_rest(s: &str) -> (&str, &str) {
    match s.find(['/', '?', '#']) {
        Some(pos) => (&s[..pos], &s[pos..]),
        None => (s, ""),
    }
}

fn split_host_and_port(authority: &str) -> Option<(&str, Option<u16>)> {
    if authority.is_empty() {
        return None;
    }
    if let Some((host, port_str)) = authority.rsplit_once(':') {
        if !host.is_empty() && !port_str.is_empty() && port_str.bytes().all(|b| b.is_ascii_digit())
        {
            let port = port_str.parse::<u16>().ok()?;
            if port == 0 {
                return None;
            }
            return Some((host, Some(port)));
        }
        return None;
    }
    Some((authority, None))
}

fn is_valid_domain_labels(host: &str) -> bool {
    if host.len() > 253 || !host.contains('.') {
        return false;
    }
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        if label.starts_with('-') || label.ends_with('-') {
            return false;
        }
        if !label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return false;
        }
    }
    true
}

fn is_valid_explicit_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if host.parse::<Ipv4Addr>().is_ok() {
        return true;
    }
    if !is_valid_domain_labels(host) {
        return false;
    }
    let Some(tld) = host.rsplit('.').next() else {
        return false;
    };
    tld.len() >= 2 && tld.len() <= 24 && tld.bytes().all(|b| b.is_ascii_alphabetic())
}

fn normalize_bare_candidate(candidate: &str) -> Option<String> {
    if candidate.contains('@') {
        return None;
    }
    let (authority, rest) = split_authority_and_rest(candidate);
    let (host, port) = split_host_and_port(authority)?;

    if host.eq_ignore_ascii_case("localhost") {
        if port.is_some() {
            return Some(format!("http://{candidate}"));
        }
        return None;
    }

    if host.parse::<Ipv4Addr>().is_ok() {
        if port.is_some() {
            return Some(format!("http://{candidate}"));
        }
        return None;
    }

    if !is_valid_domain_labels(host) {
        return None;
    }

    let tld_lower = host.rsplit('.').next()?.to_ascii_lowercase();
    if tld_lower.len() < 2
        || tld_lower.len() > 24
        || !tld_lower.bytes().all(|b| b.is_ascii_alphabetic())
    {
        return None;
    }

    let host_lower = host.to_ascii_lowercase();
    let label_count = host_lower.split('.').count();
    let is_www = host_lower.starts_with("www.") && label_count >= 3;
    let is_known_tld = COMMON_WEB_TLDS.contains(&tld_lower.as_str());
    let is_path_dev_tld = matches!(tld_lower.as_str(), "rs" | "sh") && rest.starts_with('/');

    if is_www && !DISALLOWED_FILE_EXTS.contains(&tld_lower.as_str()) {
        return Some(format!("https://{candidate}"));
    }
    if is_known_tld || is_path_dev_tld {
        return Some(format!("https://{candidate}"));
    }

    None
}

/// Extract the first HTTP(S) URL or bare web domain contained anywhere in `text`.
/// Bare domains (e.g. `www.bilibili.com`, `github.com/user/repo`) are normalized with `https://`,
/// while `localhost:PORT` and `IPv4:PORT` are normalized with `http://`.
pub fn extract_first_url(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        let ch = text[i..].chars().next()?;
        let prev_char = if i == 0 {
            None
        } else {
            text[..i].chars().next_back()
        };

        // 1. Explicit http:// or https://
        let rest_bytes = &bytes[i..];
        let explicit_scheme_len = if rest_bytes
            .get(..8)
            .is_some_and(|b| b.eq_ignore_ascii_case(b"https://"))
        {
            Some(8)
        } else if rest_bytes
            .get(..7)
            .is_some_and(|b| b.eq_ignore_ascii_case(b"http://"))
        {
            Some(7)
        } else {
            None
        };

        if let Some(scheme_len) = explicit_scheme_len {
            let valid_left = prev_char
                .map(|p| !(p.is_ascii_alphanumeric() || p == '_' || p == '-'))
                .unwrap_or(true);
            if valid_left {
                let mut end = i + scheme_len;
                for c in text[end..].chars() {
                    if is_url_body_char(c) {
                        end += c.len_utf8();
                    } else {
                        break;
                    }
                }
                let raw = trim_trailing_url_punct(&text[i..end]);
                if raw.len() > scheme_len {
                    let after_scheme = &raw[scheme_len..];
                    let (authority, _) = split_authority_and_rest(after_scheme);
                    let host_port = authority.rsplit_once('@').map(|(_, hp)| hp).unwrap_or(authority);
                    if let Some((host, _)) = split_host_and_port(host_port) {
                        if is_valid_explicit_host(host) {
                            let scheme_lower = raw[..scheme_len].to_ascii_lowercase();
                            return Some(format!("{scheme_lower}{after_scheme}"));
                        }
                    }
                }
            }
        }

        // 2. Bare domain / localhost:port / ipv4:port
        if ch.is_ascii_alphanumeric() {
            let valid_left = prev_char
                .map(|p| {
                    !(p.is_ascii_alphanumeric()
                        || matches!(p, '_' | '-' | '.' | '/' | '\\' | ':' | '@'))
                })
                .unwrap_or(true);
            if valid_left {
                let mut end = i;
                for c in text[i..].chars() {
                    if is_url_body_char(c) {
                        end += c.len_utf8();
                    } else {
                        break;
                    }
                }
                let raw = trim_trailing_url_punct(&text[i..end]);
                if raw.contains('.') || raw.contains(':') {
                    if let Some(normalized) = normalize_bare_candidate(raw) {
                        return Some(normalized);
                    }
                }
                i = end.max(i + ch.len_utf8());
                continue;
            }
        }

        i += ch.len_utf8();
    }

    None
}

fn validate_http_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(crate::state::tr("网址为空", "URL is empty").into());
    }
    if let Some(extracted) = extract_first_url(trimmed) {
        if extracted.starts_with("http://") || extracted.starts_with("https://") {
            return Ok(extracted);
        }
    }
    Err(crate::state::tr("仅支持打开 http/https 网址", "Only http/https URLs are supported").into())
}

pub fn open_url_in_default_browser(app: &AppHandle, url: &str) -> Result<(), String> {
    let normalized = validate_http_url(url)?;
    app.opener()
        .open_url(&normalized, None::<&str>)
        .map_err(|e| e.to_string())
}

/// Close the URL popup. Always executed on the main (UI) thread no matter who calls it
/// (hotkey worker, clipboard watcher, or IPC command), so every caller shares one code path.
pub fn close_clipboard_url_popup(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        *state.url_popup_state.lock() = None;
    }
    let app_c = app.clone();
    let _ = app.run_on_main_thread(move || {
        // A newer popup may have been requested between scheduling and running; keep it.
        if let Some(state) = app_c.try_state::<AppState>() {
            if state.url_popup_state.lock().is_some() {
                return;
            }
        }
        if let Some(win) = app_c.get_webview_window(URL_POPUP_LABEL) {
            URL_POPUP_READY.store(false, Ordering::SeqCst);
            // Hide first so the popup disappears instantly even if WebView teardown lags.
            platform::hide_window_native(&win);
            let _ = win.destroy();
        }
    });
}

/// Single shared flow for BOTH the popup "Open" button and the global hotkey:
/// close the popup first, then launch the browser on the main (STA COM) thread.
pub fn open_url_and_close_popup(app: &AppHandle, url: &str) -> Result<(), String> {
    let normalized = validate_http_url(url)?;
    close_clipboard_url_popup(app);
    let app_c = app.clone();
    app.run_on_main_thread(move || {
        let _ = app_c.opener().open_url(&normalized, None::<&str>);
    })
    .map_err(|e| e.to_string())
}

fn active_url_hotkey_label(state: &AppState) -> String {
    let settings = state.settings.read();
    if settings.hotkeys.paused || !settings.clipboard.url_hotkey_enabled {
        String::new()
    } else {
        settings.hotkeys.open_clipboard_url.trim().to_string()
    }
}

pub fn show_clipboard_url_popup(app: &AppHandle, url: String) {
    let state = app.state::<AppState>();
    let seq = URL_POPUP_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    let payload = ClipboardUrlPopupState {
        url,
        hotkey: active_url_hotkey_label(&state),
        duration_ms: URL_POPUP_DURATION_MS,
        seq,
    };
    *state.url_popup_state.lock() = Some(payload);

    let app_c = app.clone();
    tauri::async_runtime::spawn(async move {
        let _guard = URL_POPUP_GUARD.lock().await;
        // Re-read latest state in case the popup was already dismissed or superseded while waiting.
        let Some(latest_payload) = app_c
            .try_state::<AppState>()
            .and_then(|st| st.url_popup_state.lock().clone())
        else {
            return;
        };
        if let Some(win) = app_c.get_webview_window(URL_POPUP_LABEL) {
            let _ = win.emit("clipboard-url-popup-update", &latest_payload);
            // Only show immediately if the frontend already painted its first frame;
            // otherwise let `present_clipboard_url_popup` reveal it once ready.
            if URL_POPUP_READY.load(Ordering::SeqCst) {
                let win_c = win.clone();
                let _ = app_c.run_on_main_thread(move || {
                    platform::show_window_no_activate(&win_c);
                });
            }
            return;
        }

        URL_POPUP_READY.store(false, Ordering::SeqCst);

        let win_w = 348.0;
        let win_h = 114.0;
        let margin_right = 16.0;
        let margin_bottom = 16.0;

        let (pos_x, pos_y) = if let Ok(Some(mon)) = app_c.primary_monitor() {
            let sf = mon.scale_factor().max(1.0);
            let wa = mon.work_area();
            let wa_x = (wa.position.x as f64) / sf;
            let wa_y = (wa.position.y as f64) / sf;
            let wa_w = (wa.size.width as f64) / sf;
            let wa_h = (wa.size.height as f64) / sf;
            let x = (wa_x + wa_w - win_w - margin_right).max(wa_x + 12.0);
            let y = (wa_y + wa_h - win_h - margin_bottom).max(wa_y + 12.0);
            (x, y)
        } else {
            (1000.0, 620.0)
        };

        // Build hidden; `present_clipboard_url_popup` reveals it once the frontend has rendered its
        // first frame so Windows never flashes an empty transparent bordered box while WebView loads.
        if let Ok(win) = WebviewWindowBuilder::new(
            &app_c,
            URL_POPUP_LABEL,
            WebviewUrl::App("index.html?window=clipboard-url-popup".into()),
        )
        .title(crate::state::tr("MortisBox 快捷链接", "MortisBox Quick Link"))
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .browser_accelerator_keys(false)
        .zoom_hotkeys_enabled(false)
        .devtools(false)
        .inner_size(win_w, win_h)
        .position(pos_x, pos_y)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build()
        {
            // If dismissed while the WebView was still initializing, clean it up immediately.
            let still_wanted = app_c
                .try_state::<AppState>()
                .map(|st| st.url_popup_state.lock().is_some())
                .unwrap_or(false);
            if !still_wanted {
                let win_c = win.clone();
                let _ = app_c.run_on_main_thread(move || {
                    platform::hide_window_native(&win_c);
                    let _ = win_c.destroy();
                });
            } else {
                // Cloak + mark visible so WebView2 composites its first GPU frame off-screen
                // with zero visible transparent box or native shadow until frontend calls present.
                let win_c = win.clone();
                let _ = app_c.run_on_main_thread(move || {
                    platform::prepare_window_cloaked_for_paint(&win_c);
                });
            }
        }
    });
}

/// Returns the latest clipboard URL recorded by the clipboard listener
/// (falling back to inspecting the current clipboard once if unobserved since startup).
pub fn get_latest_clipboard_url(app: &AppHandle) -> Option<String> {
    let state = app.state::<AppState>();
    let cached = state.latest_clipboard_url.lock().clone();

    match cached {
        Some(url_opt) => url_opt,
        None => {
            // Unobserved since startup: inspect current system clipboard text once
            let _cb_guard = CLIPBOARD_LOCK.lock();
            Clipboard::new()
                .ok()
                .and_then(|mut cb| {
                    if cb.get_image().is_ok() {
                        return None;
                    }
                    let text = cb.get_text().ok()?;
                    extract_first_url(&text)
                })
        }
    }
}

/// Triggered by the global hotkey (default Ctrl+O): opens the latest clipboard URL in the default browser.
pub fn open_latest_clipboard_url(app: &AppHandle) {
    if let Some(url) = get_latest_clipboard_url(app) {
        let _ = open_url_and_close_popup(app, &url);
    }
}

struct ClipboardHistoryPopupLayout {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

fn clipboard_history_popup_position(
    app: &AppHandle,
    anchor: Option<tauri::Rect>,
) -> ClipboardHistoryPopupLayout {
    const DEFAULT_WIDTH: f64 = 380.0;
    const DEFAULT_HEIGHT: f64 = 560.0;
    let margin = 12.0;
    let tray = anchor.map(|rect| {
        (rect.position.to_physical::<f64>(1.0), rect.size.to_physical::<f64>(1.0))
    });
    let Some(mon) = tray
        .as_ref()
        .and_then(|(pos, _)| app.monitor_from_point(pos.x, pos.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten())
    else {
        return ClipboardHistoryPopupLayout {
            x: 1000.0,
            y: 120.0,
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
        };
    };
    let sf = mon.scale_factor().max(1.0);
    let wa = mon.work_area();
    let origin = wa.position.to_logical::<f64>(sf);
    let size = wa.size.to_logical::<f64>(sf);
    let width = DEFAULT_WIDTH.min((size.width - margin * 2.0).max(1.0));
    let height = DEFAULT_HEIGHT.min((size.height - margin * 2.0).max(1.0));
    let min_x = origin.x + margin;
    let min_y = origin.y + margin;
    let max_x = (origin.x + size.width - width - margin).max(min_x);
    let max_y = (origin.y + size.height - height - margin).max(min_y);
    let (x, y) = if let Some((pos, size)) = tray {
        let y = if cfg!(target_os = "macos") {
            (pos.y + size.height) / sf + 6.0
        } else {
            pos.y / sf - height - 6.0
        };
        ((pos.x + size.width) / sf - width, y)
    } else if cfg!(target_os = "macos") {
        (max_x, origin.y + 28.0)
    } else {
        (max_x, max_y)
    };
    ClipboardHistoryPopupLayout {
        x: x.clamp(min_x, max_x),
        y: y.clamp(min_y, max_y),
        width,
        height,
    }
}

pub fn toggle_clipboard_history_popup(app: &AppHandle, anchor: Option<tauri::Rect>) {
    let app_c = app.clone();
    tauri::async_runtime::spawn(async move {
        let _guard = CLIPBOARD_HISTORY_POPUP_GUARD.lock().await;
        if let Some(win) = app_c.get_webview_window(CLIPBOARD_HISTORY_POPUP_LABEL) {
            if CLIPBOARD_HISTORY_POPUP_VISIBLE.load(Ordering::SeqCst) {
                close_clipboard_history_popup(app_c.clone());
            } else {
                CLIPBOARD_HISTORY_POPUP_DESIRED_VISIBLE.store(true, Ordering::SeqCst);
                if let Some(anchor) = anchor {
                    let layout = clipboard_history_popup_position(&app_c, Some(anchor));
                    let _ = win.set_position(tauri::LogicalPosition::new(layout.x, layout.y));
                    let _ = win.set_size(tauri::LogicalSize::new(layout.width, layout.height));
                }
                present_clipboard_history_popup(app_c.clone());
            }
            return;
        }

        CLIPBOARD_HISTORY_POPUP_DESIRED_VISIBLE.store(true, Ordering::SeqCst);
        let layout = clipboard_history_popup_position(&app_c, anchor);
        let Ok(_win) = WebviewWindowBuilder::new(
            &app_c,
            CLIPBOARD_HISTORY_POPUP_LABEL,
            WebviewUrl::App("index.html?window=clipboard-history-popup".into()),
        )
        .title(crate::state::tr("MortisBox 剪贴板", "MortisBox Clipboard"))
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .browser_accelerator_keys(false)
        .zoom_hotkeys_enabled(false)
        .devtools(false)
        .inner_size(layout.width, layout.height)
        .position(layout.x, layout.y)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build()
        else {
            CLIPBOARD_HISTORY_POPUP_DESIRED_VISIBLE.store(false, Ordering::SeqCst);
            return;
        };
    });
}

#[tauri::command]
pub fn present_clipboard_history_popup(app: AppHandle) {
    let app_c = app.clone();
    let _ = app.run_on_main_thread(move || {
        if !CLIPBOARD_HISTORY_POPUP_DESIRED_VISIBLE.load(Ordering::SeqCst) {
            return;
        }
        if let Some(win) = app_c.get_webview_window(CLIPBOARD_HISTORY_POPUP_LABEL) {
            // Windows hides this popup with DWM cloaking. Uncloak it before focusing so a
            // previously closed popup can be shown again.
            platform::show_window_no_activate(&win);
            platform::focus_window(&win);
            CLIPBOARD_HISTORY_POPUP_VISIBLE.store(true, Ordering::SeqCst);
            let _ = app_c.emit("clipboard-history-popup-presented", ());
        }
    });
}

#[tauri::command]
pub fn close_clipboard_history_popup(app: AppHandle) {
    CLIPBOARD_HISTORY_POPUP_DESIRED_VISIBLE.store(false, Ordering::SeqCst);
    CLIPBOARD_HISTORY_POPUP_VISIBLE.store(false, Ordering::SeqCst);
    let _ = app.emit("clipboard-history-popup-hidden", ());
    if let Some(win) = app.get_webview_window(CLIPBOARD_HISTORY_POPUP_LABEL) {
        platform::hide_window_native(&win);
    }
}

#[tauri::command]
pub fn get_clipboard_url_popup_state(
    state: tauri::State<'_, AppState>,
) -> Option<ClipboardUrlPopupState> {
    state.url_popup_state.lock().clone()
}

#[tauri::command]
pub fn open_url_in_browser(app: AppHandle, url: String) -> Result<(), String> {
    open_url_in_default_browser(&app, &url)
}

/// Popup "Open" button: exactly the same backend flow as the global hotkey.
#[tauri::command]
pub fn open_clipboard_popup_url(app: AppHandle, url: String) -> Result<(), String> {
    open_url_and_close_popup(&app, &url)
}

#[tauri::command]
pub fn present_clipboard_url_popup(app: AppHandle) {
    let app_c = app.clone();
    let _ = app.run_on_main_thread(move || {
        let should_show = app_c
            .try_state::<AppState>()
            .map(|st| st.url_popup_state.lock().is_some())
            .unwrap_or(false);
        if !should_show {
            return;
        }
        if let Some(win) = app_c.get_webview_window(URL_POPUP_LABEL) {
            URL_POPUP_READY.store(true, Ordering::SeqCst);
            platform::show_window_no_activate(&win);
        }
    });
}

#[tauri::command]
pub fn dismiss_clipboard_url_popup(app: AppHandle) {
    close_clipboard_url_popup(&app);
}

pub fn start_clipboard_watcher(app: AppHandle) {
    platform::start_clipboard_listener(app.clone(), move || {
        // Offload clipboard reading off the Win32 WndProc thread and coalesce bursts onto a
        // single worker so we never stall the system clipboard chain or race on the clipboard.
        WATCHER_PENDING.store(true, Ordering::SeqCst);
        if WATCHER_RUNNING
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let app_clone = app.clone();
        tauri::async_runtime::spawn_blocking(move || loop {
            WATCHER_PENDING.store(false, Ordering::SeqCst);
            // Brief settle delay: source apps on Windows may still hold the clipboard or emit
            // several back-to-back updates for a single copy.
            std::thread::sleep(Duration::from_millis(60));
            if WATCHER_PENDING.swap(false, Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(40));
            }
            WATCHER_PENDING.store(false, Ordering::SeqCst);

            handle_clipboard_change(&app_clone);

            if WATCHER_PENDING.load(Ordering::SeqCst) {
                continue;
            }
            WATCHER_RUNNING.store(false, Ordering::SeqCst);
            // Re-check after clearing RUNNING to avoid missing an event that arrived in between.
            if WATCHER_PENDING.load(Ordering::SeqCst)
                && WATCHER_RUNNING
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
            {
                continue;
            }
            break;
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

fn hash_text(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    // Reserve 0 as "unset" sentinel
    hasher.finish().max(1)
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

    let now = Utc::now().timestamp_millis();

    for attempt in 0..4 {
        let Some((img_opt, text_opt, files_opt)) = ({
            let _cb_guard = CLIPBOARD_LOCK.lock();
            Clipboard::new().ok().map(|mut cb| {
                let img_opt = cb.get_image().ok();
                let text_opt = cb.get_text().ok().filter(|t| !t.trim().is_empty());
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
                (img_opt, text_opt, files_opt)
            })
        }) else {
            std::thread::sleep(Duration::from_millis(45));
            continue;
        };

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
                    LAST_TEXT_HASH.store(0, Ordering::SeqCst);

                    let id = Uuid::new_v4().to_string();
                    let data_root = state.storage.read().data_root.clone();
                    let (rel, _) = crate::storage::allocate_timestamped_rel_path(
                        &data_root,
                        "clipboard",
                        "image",
                        "png",
                    );
                    let abs = data_root.join(&rel);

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
                            let thumb_rel = crate::storage::save_image_thumbnail(
                                &data_root,
                                &image::DynamicImage::ImageRgba8(rgba),
                                "clipboard",
                                360,
                                220,
                            )
                            .unwrap_or_default();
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
                                detected_url: None,
                            };
                            persist_clipboard_item(app, &state, &item, settings.clipboard.max_items);
                            *state.latest_clipboard_url.lock() = Some(None);
                            close_clipboard_url_popup(app);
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
            LAST_TEXT_HASH.store(0, Ordering::SeqCst);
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
                detected_url: None,
            };
            persist_clipboard_item(app, &state, &item, settings.clipboard.max_items);
            *state.latest_clipboard_url.lock() = Some(None);
            close_clipboard_url_popup(app);
            return;
        }

        // 3. Save Text
        if let Some(text) = text_opt {
            LAST_IMAGE_HASH.store(0, Ordering::SeqCst);
            // Ignore duplicate text updates caused by Windows delayed-rendering clipboard flushes
            // (e.g. closing Chrome/Edge triggers OleFlushClipboard -> WM_CLIPBOARDUPDATE with the
            // exact same URL text) or multi-format copy bursts.
            let text_hash = hash_text(&text);
            if LAST_TEXT_HASH.swap(text_hash, Ordering::SeqCst) == text_hash {
                return;
            }
            let detected_url = extract_first_url(&text);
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
                detected_url: detected_url.clone(),
            };
            persist_clipboard_item(app, &state, &item, settings.clipboard.max_items);
            *state.latest_clipboard_url.lock() = Some(detected_url.clone());
            if let Some(url) = detected_url {
                if settings.clipboard.url_popup_enabled {
                    show_clipboard_url_popup(app, url);
                }
            } else {
                close_clipboard_url_popup(app);
            }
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
    preview: bool,
) -> Result<Vec<ClipboardItem>, String> {
    let db = state.db();
    let rows = db.list_clipboard_items(&query, &kind, preview)?;
    let storage = state.storage.read();
    let mut alive = Vec::with_capacity(rows.len());
    for mut item in rows {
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
        if !preview && item.kind == "text" {
            item.detected_url = extract_first_url(&item.content_text);
        }
        alive.push(item);
    }
    Ok(alive)
}

pub fn write_rgba_to_clipboard(img: image::RgbaImage) -> Result<(), String> {
    let (w, h) = img.dimensions();
    let _cb_guard = CLIPBOARD_LOCK.lock();
    let mut cb = Clipboard::new().map_err(|e| e.to_string())?;
    cb.set_image(ImageData {
        width: w as usize,
        height: h as usize,
        bytes: Cow::Owned(img.into_raw()),
    })
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn copy_clipboard_item(state: tauri::State<'_, AppState>, id: String) -> Result<(), String> {
    let item = state
        .db()
        .get_clipboard_item(&id)?
        .ok_or_else(|| crate::state::tr("剪贴板记录不存在", "Clipboard item not found").to_string())?;

    let (url_after_copy, text_hash_after_copy) = if item.kind == "text" {
        (extract_first_url(&item.content_text), hash_text(&item.content_text))
    } else {
        (None, 0)
    };

    state.clipboard_self_write.store(true, Ordering::SeqCst);
    let write_res: Result<(), String> = (|| {
        if item.kind == "image" {
            let abs = state.storage.read().data_root.join(&item.file_rel_path);
            let img = image::open(&abs).map_err(|e| e.to_string())?.into_rgba8();
            write_rgba_to_clipboard(img)?;
        } else if item.kind == "files" {
            let paths: Vec<PathBuf> = item
                .content_text
                .lines()
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.exists())
                .collect();
            let _cb_guard = CLIPBOARD_LOCK.lock();
            let mut cb = Clipboard::new().map_err(|e| e.to_string())?;
            if !paths.is_empty() {
                cb.set().file_list(&paths).map_err(|e| e.to_string())?;
            } else {
                cb.set_text(item.content_text).map_err(|e| e.to_string())?;
            }
        } else {
            let _cb_guard = CLIPBOARD_LOCK.lock();
            let mut cb = Clipboard::new().map_err(|e| e.to_string())?;
            cb.set_text(item.content_text).map_err(|e| e.to_string())?;
        }
        Ok(())
    })();

    if write_res.is_err() {
        state.clipboard_self_write.store(false, Ordering::SeqCst);
    } else {
        LAST_IMAGE_HASH.store(0, Ordering::SeqCst);
        LAST_TEXT_HASH.store(text_hash_after_copy, Ordering::SeqCst);
        *state.latest_clipboard_url.lock() = Some(url_after_copy);
    }
    write_res
}

#[tauri::command]
pub fn toggle_pin_clipboard_item(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<bool, String> {
    let pinned = state.db().toggle_pin_clipboard_item(&id)?;
    let _ = app.emit("clipboard-updated", ());
    Ok(pinned)
}

#[tauri::command]
pub fn delete_clipboard_item(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    let files = state.db().delete_clipboard_item(&id)?;
    let storage = state.storage.read();
    for f in files {
        storage.delete_rel_file(&f);
    }
    let _ = app.emit("clipboard-updated", ());
    Ok(())
}

#[tauri::command]
pub fn clear_clipboard_history(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let files = state.db().clear_unpinned_clipboard()?;
    let storage = state.storage.read();
    for f in files {
        storage.delete_rel_file(&f);
    }
    let _ = app.emit("clipboard-updated", ());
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

#[cfg(test)]
mod url_tests {
    use super::extract_first_url;

    #[test]
    fn extracts_explicit_and_embedded_urls() {
        assert_eq!(
            extract_first_url("https://github.com/tauri-apps/tauri"),
            Some("https://github.com/tauri-apps/tauri".into())
        );
        assert_eq!(
            extract_first_url("推荐一个视频 https://b23.tv/abc123 快来看看"),
            Some("https://b23.tv/abc123".into())
        );
        assert_eq!(
            extract_first_url("看这里https://example.com/a?x=1&y=2。真不错"),
            Some("https://example.com/a?x=1&y=2".into())
        );
        assert_eq!(
            extract_first_url("(https://en.wikipedia.org/wiki/Rust_(programming_language))"),
            Some("https://en.wikipedia.org/wiki/Rust_(programming_language)".into())
        );
        assert_eq!(
            extract_first_url("先看 first.com 再看 https://second.com"),
            Some("https://first.com".into())
        );
        assert_eq!(
            extract_first_url("先看 https://first.com 再看 second.com"),
            Some("https://first.com".into())
        );
    }

    #[test]
    fn extracts_bare_domains_and_localhost_ports() {
        assert_eq!(
            extract_first_url("www.bilibili.com"),
            Some("https://www.bilibili.com".into())
        );
        assert_eq!(
            extract_first_url("去 github.com/emperorduck/MortisBox 看看！"),
            Some("https://github.com/emperorduck/MortisBox".into())
        );
        assert_eq!(
            extract_first_url("打开 docs.rs/tauri/latest 查看文档"),
            Some("https://docs.rs/tauri/latest".into())
        );
        assert_eq!(
            extract_first_url("本地预览 localhost:1420/settings 即可"),
            Some("http://localhost:1420/settings".into())
        );
        assert_eq!(
            extract_first_url("服务地址 127.0.0.1:8080/api"),
            Some("http://127.0.0.1:8080/api".into())
        );
    }

    #[test]
    fn ignores_non_urls_filenames_and_emails() {
        assert_eq!(extract_first_url("联系 user@example.com 咨询"), None);
        assert_eq!(extract_first_url("修改 src/main.rs 和 README.md"), None);
        assert_eq!(extract_first_url("版本号 v1.2.3 或 3.14"), None);
        assert_eq!(extract_first_url("C:\\Users\\demo\\report.pdf"), None);
        assert_eq!(extract_first_url("file://C:/Users/demo/test.com"), None);
        assert_eq!(extract_first_url("console.log(window.location)"), None);
    }
}
