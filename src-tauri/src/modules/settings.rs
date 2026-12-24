use crate::models::{AppSettings, HotkeySettings, RecorderSettings};
#[cfg(target_os = "macos")]
use crate::platform;
use crate::state::AppState;
use std::fs;
use std::path::Path;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

pub fn load_settings_from_disk(path: &Path) -> AppSettings {
    let mut loaded = fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<AppSettings>(&raw).ok())
        .unwrap_or_default();
    loaded.workspace_order = crate::models::normalize_workspace_order(&loaded.workspace_order);
    loaded
}

pub fn write_settings_to_disk(path: &Path, settings: &AppSettings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| e.to_string())
}

pub fn apply_runtime_settings(app: &AppHandle, settings: &AppSettings) -> Result<(), String> {
    crate::state::set_backend_language(&settings.language);
    let state = app.state::<AppState>();

    // 1. Autostart sync
    let autostart = app.autolaunch();
    if settings.launch_at_startup {
        let _ = autostart.enable();
    } else {
        let _ = autostart.disable();
    }

    // 2. Scroll reverser sync
    apply_scroll_reverser(
        &state,
        settings.modules.scroll_reverse && settings.scroll_reverse.enabled,
        settings.scroll_reverse.reverse_horizontal,
        settings.scroll_reverse.mouse_only,
    )?;

    // 3. Enforce clipboard capacity limit immediately
    let evicted = state
        .db()
        .enforce_clipboard_limit(settings.clipboard.max_items)?;
    if !evicted.is_empty() {
        let storage = state.storage.read();
        for f in evicted {
            storage.delete_rel_file(&f);
        }
    }

    // 4. Re-register global hotkeys (non-fatal for other settings if a custom hotkey conflicts)
    let hotkey_res = crate::modules::hotkeys::sync_hotkeys(
        app,
        &settings.hotkeys,
        &settings.modules,
        &settings.clipboard,
    );

    // 4.5 Sync proxy runtime (shuts down & frees all RAM/temp files immediately if module disabled)
    crate::modules::proxy::sync_settings(app, &state, settings.modules.proxy, &settings.proxy);

    // 4.6 Sync local MCP server (disabled by default; binds 127.0.0.1 only when enabled)
    crate::modules::mcp::sync_settings(app, &state, &settings.mcp);

    // 5. Refresh system tray labels & checkmarks (syncs language, screenshot hotkey, and toggles)
    crate::refresh_system_tray(app, settings);

    // 6. Broadcast settings update to open windows
    let _ = app.emit("settings-changed", settings);
    hotkey_res
}

pub fn apply_scroll_reverser(
    state: &AppState,
    enabled: bool,
    reverse_horizontal: bool,
    mouse_only: bool,
) -> Result<(), String> {
    let mut guard = state.scroll_reverser.lock();
    if let Some(mut handle) = guard.take() {
        handle.stop();
    }
    #[cfg(target_os = "macos")]
    {
        if enabled {
            let handle = platform::start_scroll_reverser(reverse_horizontal, mouse_only)?;
            *guard = Some(handle);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (enabled, reverse_horizontal, mouse_only);
    }
    Ok(())
}

#[tauri::command]
pub fn get_settings(state: tauri::State<'_, AppState>) -> AppSettings {
    state.settings.read().clone()
}

#[tauri::command]
pub async fn save_settings(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    mut settings: AppSettings,
) -> Result<AppSettings, String> {
    settings.clipboard.max_items = settings.clipboard.max_items.clamp(1, 50);
    settings.workspace_order = crate::models::normalize_workspace_order(&settings.workspace_order);
    settings.mcp.port = settings.mcp.port.clamp(1024, 65535);
    if settings.mcp.enabled && settings.mcp.token.trim().is_empty() {
        settings.mcp.token = crate::modules::mcp::generate_mcp_token();
    }
    let path = state.storage.read().settings_path();
    write_settings_to_disk(&path, &settings)?;
    *state.settings.write() = settings.clone();
    apply_runtime_settings(&app, &settings)?;
    Ok(settings)
}

#[tauri::command]
pub async fn reset_default_hotkeys(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<AppSettings, String> {
    let mut next = state.settings.read().clone();
    next.hotkeys = HotkeySettings::default(); // screenshot = "F1", toggle_screen_record = "F2", toggle_main_window = "F3", open_clipboard_url = "Ctrl+O"
    save_settings(app, state, next).await
}

#[tauri::command]
pub async fn toggle_scroll_reverse(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    enabled: Option<bool>,
) -> Result<bool, String> {
    let mut next = state.settings.read().clone();
    let target = enabled.unwrap_or(!next.scroll_reverse.enabled);
    next.scroll_reverse.enabled = target;
    let path = state.storage.read().settings_path();
    write_settings_to_disk(&path, &next)?;
    *state.settings.write() = next.clone();

    // Only update scroll reverser & tray checkmark directly (no UI freeze or hotkey churn)
    apply_scroll_reverser(
        &state,
        next.modules.scroll_reverse && next.scroll_reverse.enabled,
        next.scroll_reverse.reverse_horizontal,
        next.scroll_reverse.mouse_only,
    )?;
    #[cfg(target_os = "macos")]
    if let Some(item) = state.tray_scroll_item.lock().as_ref() {
        let _ = item.set_checked(next.scroll_reverse.enabled);
    }
    let _ = app.emit("settings-changed", &next);
    Ok(next.scroll_reverse.enabled)
}

/// Lightweight update for recorder defaults (persists last used RecorderBar options without re-registering hotkeys).
#[tauri::command]
pub fn save_recorder_settings(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    recorder: RecorderSettings,
) -> Result<(), String> {
    let mut next = state.settings.read().clone();
    next.recorder = recorder;
    let path = state.storage.read().settings_path();
    write_settings_to_disk(&path, &next)?;
    *state.settings.write() = next.clone();
    let _ = app.emit("settings-changed", &next);
    Ok(())
}

/// Lightweight update for sidebar workspace tab order (avoids re-registering hotkeys or restarting proxy).
#[tauri::command]
pub fn save_workspace_order(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    workspace_order: Vec<String>,
) -> Result<Vec<String>, String> {
    let normalized = crate::models::normalize_workspace_order(&workspace_order);
    let mut next = state.settings.read().clone();
    next.workspace_order = normalized.clone();
    let path = state.storage.read().settings_path();
    write_settings_to_disk(&path, &next)?;
    *state.settings.write() = next.clone();
    let _ = app.emit("settings-changed", &next);
    Ok(normalized)
}

#[tauri::command]
pub fn set_window_always_on_top(app: AppHandle, always_on_top: bool) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        win.set_always_on_top(always_on_top)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
