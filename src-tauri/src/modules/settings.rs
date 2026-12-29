use crate::models::{AppSettings, HotkeySettings, RecorderSettings, SETTINGS_DEFAULTS_RESET_AT};
#[cfg(target_os = "macos")]
use crate::platform;
use crate::state::AppState;
use std::fs;
use std::path::Path;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

fn apply_defaults_reset_if_needed(loaded: &mut AppSettings) -> bool {
    if loaded.defaults_reset_at >= SETTINGS_DEFAULTS_RESET_AT {
        return false;
    }

    let defaults = AppSettings::default();
    // Update & general switches
    loaded.include_prerelease = defaults.include_prerelease;
    loaded.auto_silent_update = defaults.auto_silent_update;
    loaded.launch_at_startup = defaults.launch_at_startup;
    loaded.silent_startup = defaults.silent_startup;
    loaded.close_to_tray = defaults.close_to_tray;
    // Module switches & global hotkeys
    loaded.modules = defaults.modules;
    loaded.hotkeys = defaults.hotkeys;
    // Clipboard limits & URL switches (preserve ignored_apps, paused, max_image_mb)
    loaded.clipboard.max_items = defaults.clipboard.max_items;
    loaded.clipboard.url_popup_enabled = defaults.clipboard.url_popup_enabled;
    loaded.clipboard.url_hotkey_enabled = defaults.clipboard.url_hotkey_enabled;
    // Proxy switches, upstream mode & memory/disk limits (preserve port, allow_lan, custom_upstream)
    loaded.proxy.decrypt_https = defaults.proxy.decrypt_https;
    loaded.proxy.auto_system_proxy = defaults.proxy.auto_system_proxy;
    loaded.proxy.show_process_name = defaults.proxy.show_process_name;
    loaded.proxy.lan_device_popup_enabled = defaults.proxy.lan_device_popup_enabled;
    loaded.proxy.upstream_mode = defaults.proxy.upstream_mode;
    loaded.proxy.max_items = defaults.proxy.max_items;
    loaded.proxy.memory_body_budget_mb = defaults.proxy.memory_body_budget_mb;
    loaded.proxy.inline_body_limit_kb = defaults.proxy.inline_body_limit_kb;
    loaded.proxy.disk_body_limit_mb = defaults.proxy.disk_body_limit_mb;
    loaded.proxy.disk_quota_mb = defaults.proxy.disk_quota_mb;

    loaded.defaults_reset_at = SETTINGS_DEFAULTS_RESET_AT;
    true
}

pub fn load_settings_from_disk(path: &Path) -> AppSettings {
    let parsed = fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<AppSettings>(&raw).ok());
    let mut loaded = match parsed {
        Some(s) => s,
        None => return AppSettings::default(),
    };
    loaded.workspace_order = crate::models::normalize_workspace_order(&loaded.workspace_order);
    if apply_defaults_reset_if_needed(&mut loaded) {
        let _ = write_settings_to_disk(path, &loaded);
    }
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
    if !settings.modules.clipboard {
        crate::modules::clipboard::close_clipboard_history_popup(app.clone());
    }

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
    settings.clipboard.max_items = settings.clipboard.max_items.clamp(1, 200);
    settings.workspace_order = crate::models::normalize_workspace_order(&settings.workspace_order);
    settings.mcp.port = settings.mcp.port.clamp(1024, 65535);
    if settings.defaults_reset_at == 0 {
        settings.defaults_reset_at = state
            .settings
            .read()
            .defaults_reset_at
            .max(SETTINGS_DEFAULTS_RESET_AT);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_reset_runs_once_for_legacy_settings_and_preserves_other_fields() {
        let dir = std::env::temp_dir().join(format!("mortisbox-settings-test-{}", uuid::Uuid::new_v4()));
        let path = dir.join("settings.json");

        let mut legacy = AppSettings::default();
        legacy.language = "en".into();
        legacy.theme = "light".into();
        legacy.include_prerelease = true;
        legacy.auto_silent_update = false;
        legacy.launch_at_startup = false;
        legacy.silent_startup = false;
        legacy.close_to_tray = false;
        legacy.modules.proxy = false;
        legacy.hotkeys.screenshot = "F9".into();
        legacy.hotkeys.paused = true;
        legacy.clipboard.max_items = 50;
        legacy.clipboard.url_popup_enabled = false;
        legacy.clipboard.url_hotkey_enabled = false;
        legacy.clipboard.ignored_apps = vec!["KeePass".into()];
        legacy.proxy.port = 9999;
        legacy.proxy.allow_lan = false;
        legacy.proxy.custom_upstream = "http://127.0.0.1:7890".into();
        legacy.proxy.upstream_mode = "custom".into();
        legacy.proxy.decrypt_https = true;
        legacy.proxy.auto_system_proxy = false;
        legacy.proxy.show_process_name = true;
        legacy.proxy.lan_device_popup_enabled = false;
        legacy.proxy.max_items = 500;
        legacy.proxy.memory_body_budget_mb = 16;
        legacy.proxy.inline_body_limit_kb = 1024;
        legacy.proxy.disk_body_limit_mb = 10;
        legacy.proxy.disk_quota_mb = 100;
        legacy.mcp.token = "mb_keep_token".into();

        let mut legacy_json = serde_json::to_value(&legacy).unwrap();
        legacy_json.as_object_mut().unwrap().remove("defaultsResetAt");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, serde_json::to_string_pretty(&legacy_json).unwrap()).unwrap();

        // First load triggers the one-time reset and persists the timestamp marker
        let migrated = load_settings_from_disk(&path);
        assert_eq!(migrated.defaults_reset_at, SETTINGS_DEFAULTS_RESET_AT);
        assert!(!migrated.include_prerelease);
        assert!(migrated.auto_silent_update);
        assert!(migrated.launch_at_startup);
        assert!(migrated.silent_startup);
        assert!(migrated.close_to_tray);
        assert!(migrated.modules.proxy);
        assert_eq!(migrated.hotkeys.screenshot, "F1");
        assert_eq!(migrated.hotkeys.toggle_screen_record, "F2");
        assert_eq!(migrated.hotkeys.toggle_main_window, "F3");
        assert_eq!(migrated.hotkeys.deskpin, "F4");
        assert_eq!(migrated.hotkeys.open_clipboard_url, "Ctrl+O");
        assert_eq!(migrated.hotkeys.open_qrcode, "Ctrl+Q");
        assert!(!migrated.hotkeys.paused);
        assert_eq!(migrated.clipboard.max_items, 100);
        assert!(migrated.clipboard.url_popup_enabled);
        assert!(migrated.clipboard.url_hotkey_enabled);
        assert!(!migrated.proxy.decrypt_https);
        assert!(migrated.proxy.auto_system_proxy);
        assert!(!migrated.proxy.show_process_name);
        assert!(migrated.proxy.lan_device_popup_enabled);
        assert_eq!(migrated.proxy.upstream_mode, "auto");
        assert_eq!(migrated.proxy.max_items, 2000);
        assert_eq!(migrated.proxy.memory_body_budget_mb, 64);
        assert_eq!(migrated.proxy.inline_body_limit_kb, 3072);
        assert_eq!(migrated.proxy.disk_body_limit_mb, 30);
        assert_eq!(migrated.proxy.disk_quota_mb, 500);
        // Unrelated user preferences remain untouched
        assert_eq!(migrated.language, "en");
        assert_eq!(migrated.theme, "light");
        assert_eq!(migrated.clipboard.ignored_apps, vec!["KeePass"]);
        assert_eq!(migrated.proxy.port, 9999);
        assert!(!migrated.proxy.allow_lan);
        assert_eq!(migrated.proxy.custom_upstream, "http://127.0.0.1:7890");
        assert_eq!(migrated.mcp.token, "mb_keep_token");

        // User changes values after migration; next load must NOT reset them again
        let mut customized = migrated;
        customized.include_prerelease = true;
        customized.proxy.decrypt_https = true;
        customized.clipboard.max_items = 42;
        customized.hotkeys.screenshot = "F8".into();
        customized.hotkeys.open_clipboard.clear();
        write_settings_to_disk(&path, &customized).unwrap();

        let reloaded = load_settings_from_disk(&path);
        assert_eq!(reloaded.defaults_reset_at, SETTINGS_DEFAULTS_RESET_AT);
        assert!(reloaded.include_prerelease);
        assert!(reloaded.proxy.decrypt_https);
        assert_eq!(reloaded.clipboard.max_items, 42);
        assert_eq!(reloaded.hotkeys.screenshot, "F8");
        assert!(reloaded.hotkeys.open_clipboard.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
