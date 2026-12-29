use crate::models::{ClipboardSettings, HotkeySettings, ModuleSwitches};
use crate::state::{is_english, tr, AppState};
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

/// Sync global shortcuts with settings.
/// Defaults: screenshot "F1", recording "F2", main window "F3", clipboard popup "Cmd/Ctrl+Shift+C", open first clipboard URL "Ctrl+O", quick QR code "Ctrl+Q"; empty hotkeys are skipped.
/// Registers every valid shortcut independently so one conflict never blocks other hotkeys.
pub fn sync_hotkeys(
    app: &AppHandle,
    hotkeys: &HotkeySettings,
    modules: &ModuleSwitches,
    clipboard: &ClipboardSettings,
) -> Result<(), String> {
    if let Some(state) = app.try_state::<AppState>() {
        state
            .hotkeys_recording_suspended
            .store(false, Ordering::SeqCst);
    }
    let mgr = app.global_shortcut();
    let _ = mgr.unregister_all();

    if hotkeys.paused {
        return Ok(());
    }

    let recorder_enabled = modules.screen_recorder || modules.audio_recorder;

    #[allow(unused_mut)]
    let mut bindings: Vec<(&str, &str, &str, bool)> = vec![
        (
            "screenshot",
            tr("区域截图", "Region Screenshot"),
            hotkeys.screenshot.as_str(),
            modules.screenshot,
        ),
        (
            "toggleMainWindow",
            tr("呼出/隐藏主窗口", "Show/Hide Main Window"),
            hotkeys.toggle_main_window.as_str(),
            true,
        ),
        (
            "toggleScreenRecord",
            tr("打开/停止录制", "Start/Stop Recording"),
            hotkeys.toggle_screen_record.as_str(),
            recorder_enabled,
        ),
        (
            "openClipboardUrl",
            tr("打开剪贴板首个网址", "Open First Clipboard URL"),
            hotkeys.open_clipboard_url.as_str(),
            modules.clipboard && clipboard.url_hotkey_enabled,
        ),
        (
            "openQrcode",
            tr("快捷生成二维码", "Quick QR Code"),
            hotkeys.open_qrcode.as_str(),
            modules.qrcode,
        ),
        (
            "toggleAudioRecord",
            tr("开始/停止录音", "Start/Stop Audio Recording"),
            hotkeys.toggle_audio_record.as_str(),
            recorder_enabled,
        ),
        (
            "togglePinsVisibility",
            tr("显隐全部贴图", "Show/Hide All Pins"),
            hotkeys.toggle_pins_visibility.as_str(),
            modules.screenshot,
        ),
        (
            "quickNote",
            tr("快速打开备忘录", "Quick Open Notes"),
            hotkeys.quick_note.as_str(),
            modules.notes,
        ),
        (
            "openClipboard",
            tr("快速打开剪贴板", "Quick Open Clipboard"),
            hotkeys.open_clipboard.as_str(),
            modules.clipboard,
        ),
        (
            "toggleProxy",
            tr("开启/停止网络代理", "Toggle Network Proxy"),
            hotkeys.toggle_proxy.as_str(),
            modules.proxy,
        ),
    ];

    #[cfg(windows)]
    bindings.push((
        "deskpin",
        tr("置顶窗口（图钉）", "Pin Window (DeskPin)"),
        hotkeys.deskpin.as_str(),
        true,
    ));

    #[cfg(target_os = "macos")]
    bindings.push((
        "toggleScrollReverse",
        tr("切换滚轮反转", "Toggle Reverse Scroll"),
        hotkeys.toggle_scroll_reverse.as_str(),
        modules.scroll_reverse,
    ));

    let mut seen: HashSet<u32> = HashSet::new();
    let mut errors: Vec<String> = Vec::new();
    let en = is_english();

    for (action, label, combo, enabled) in bindings {
        let trimmed = combo.trim();
        if !enabled || trimmed.is_empty() {
            continue;
        }

        let shortcut: Shortcut = match trimmed.parse() {
            Ok(s) => s,
            Err(e) => {
                errors.push(if en {
                    format!("Invalid hotkey \"{trimmed}\" for \"{label}\": {e:?}")
                } else {
                    format!("「{label}」无效快捷键「{trimmed}」: {e:?}")
                });
                continue;
            }
        };

        if !seen.insert(shortcut.id()) {
            errors.push(if en {
                format!("Hotkey conflict for \"{label}\": {trimmed} is already assigned")
            } else {
                format!("「{label}」快捷键冲突：{trimmed} 被重复绑定")
            });
            continue;
        }

        let action_owned = action.to_string();
        if let Err(e) = mgr.on_shortcut(shortcut, move |app_handle, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                dispatch_hotkey_action(app_handle, &action_owned);
            }
        }) {
            errors.push(if en {
                format!("Failed to register \"{trimmed}\" for \"{label}\" (may be in use by the OS or another app): {e}")
            } else {
                format!("「{label}」注册「{trimmed}」失败（可能已被系统或其他软件占用）: {e}")
            });
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(if en { "; " } else { "；" }))
    }
}

/// Temporarily suspend or resume global hotkeys while the user is recording a new key combo in UI.
#[tauri::command]
pub fn set_hotkeys_suspended(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    suspended: bool,
) -> Result<(), String> {
    state
        .hotkeys_recording_suspended
        .store(suspended, Ordering::SeqCst);
    if suspended {
        let _ = app.global_shortcut().unregister_all();
        Ok(())
    } else {
        let settings = state.settings.read().clone();
        sync_hotkeys(&app, &settings.hotkeys, &settings.modules, &settings.clipboard)
    }
}

pub fn dispatch_hotkey_action(app: &AppHandle, action: &str) {
    match action {
        "screenshot" => {
            let app_clone = app.clone();
            tauri::async_runtime::spawn(async move {
                let _ = crate::modules::capture::toggle_screenshot_flow(&app_clone);
            });
        }
        "toggleMainWindow" => {
            crate::toggle_or_rebuild_main_window(app);
        }
        "deskpin" => {
            #[cfg(windows)]
            {
                let _ = crate::platform::toggle_deskpin_picker();
            }
        }
        "toggleScreenRecord" => {
            let app_clone = app.clone();
            tauri::async_runtime::spawn(async move {
                let state = app_clone.state::<AppState>();
                let is_active = state.recording_state.lock().active;
                if is_active {
                    if let Ok(draft) = crate::modules::recorder::stop_recording_internal(&app_clone)
                    {
                        let _ = crate::modules::recorder::open_media_editor_window(&app_clone, draft);
                        crate::modules::recorder::close_recorder_bar_window(&app_clone);
                    }
                } else {
                    let _ = crate::modules::recorder::toggle_recorder_bar_window(&app_clone, "screen");
                }
            });
        }
        "toggleAudioRecord" => {
            let app_clone = app.clone();
            tauri::async_runtime::spawn(async move {
                let state = app_clone.state::<AppState>();
                let is_active = state.recording_state.lock().active;
                if is_active {
                    if let Ok(draft) = crate::modules::recorder::stop_recording_internal(&app_clone)
                    {
                        let _ = crate::modules::recorder::open_media_editor_window(&app_clone, draft);
                        crate::modules::recorder::close_recorder_bar_window(&app_clone);
                    }
                } else {
                    let _ = crate::modules::recorder::toggle_recorder_bar_window(&app_clone, "audio");
                }
            });
        }
        "toggleScrollReverse" => {
            #[cfg(target_os = "macos")]
            {
                let state = app.state::<AppState>();
                let mut next = state.settings.read().clone();
                next.scroll_reverse.enabled = !next.scroll_reverse.enabled;
                let path = state.storage.read().settings_path();
                if crate::modules::settings::write_settings_to_disk(&path, &next).is_ok() {
                    *state.settings.write() = next.clone();
                    let _ = crate::modules::settings::apply_runtime_settings(app, &next);
                }
            }
        }
        "togglePinsVisibility" => {
            let state = app.state::<AppState>();
            let currently_hidden = state.pins_hidden.fetch_xor(true, Ordering::SeqCst);
            for (label, win) in app.webview_windows() {
                if label.starts_with("pin-") {
                    if currently_hidden {
                        let _ = win.show();
                    } else {
                        let _ = win.hide();
                    }
                }
            }
        }
        "quickNote" => {
            crate::show_main_window_and_navigate(app, "notes");
        }
        "openClipboard" => {
            crate::modules::clipboard::toggle_clipboard_history_popup(app, None);
        }
        "openClipboardUrl" => {
            let app_clone = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                crate::modules::clipboard::open_latest_clipboard_url(&app_clone);
            });
        }
        "openQrcode" => {
            let app_clone = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let url = crate::modules::clipboard::get_latest_clipboard_url(&app_clone);
                crate::open_qrcode_in_main_window(&app_clone, url);
            });
        }
        "toggleProxy" => {
            let app_clone = app.clone();
            tauri::async_runtime::spawn(async move {
                let _ = crate::modules::proxy::toggle_proxy_quick(&app_clone).await;
            });
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::Shortcut;

    #[test]
    fn parses_macos_and_cross_platform_hotkeys() {
        let cases = [
            "F1",
            "F2",
            "F3",
            "Ctrl+O",
            "Cmd+Shift+A",
            "Cmd+1",
            "Cmd+Alt+S",
            "Ctrl+Shift+Space",
            "Alt+E",
            "Super+Shift+A",
            "Cmd+Backspace",
            "Ctrl+NumpadEnter",
        ];
        for combo in cases {
            assert!(
                combo.parse::<Shortcut>().is_ok(),
                "expected hotkey `{combo}` to parse cleanly"
            );
        }

        let cmd_a: Shortcut = "Cmd+Shift+A".parse().unwrap();
        let super_a: Shortcut = "Super+Shift+A".parse().unwrap();
        assert_eq!(cmd_a.id(), super_a.id());
    }
}
