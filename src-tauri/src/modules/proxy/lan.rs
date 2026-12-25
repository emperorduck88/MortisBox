use crate::models::{
    ProxyFilterConfig, ProxyLanDeviceInfo, ProxyLanPopupState, ProxyNavigatePayload,
};
use crate::modules::proxy::save_filter_config_internal;
use crate::modules::proxy::server::ProxySharedContext;
use crate::platform;
use crate::state::AppState;
use chrono::Utc;
use http::HeaderMap;
use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::LazyLock;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tokio::sync::Mutex as AsyncMutex;

pub const LAN_POPUP_LABEL: &str = "proxy-lan-popup";

static LAN_POPUP_GUARD: LazyLock<AsyncMutex<()>> = LazyLock::new(|| AsyncMutex::new(()));
static LAN_POPUP_READY: AtomicBool = AtomicBool::new(false);
static LAN_POPUP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedDevice {
    device_kind: &'static str,
    base: String,
    model: String,
    os: String,
    confidence: u8,
    source: &'static str,
}

fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        IpAddr::V4(_) => ip,
    }
}

pub fn is_external_lan_ip(ip: IpAddr, local_ip: Option<IpAddr>, lan_ip: Option<IpAddr>) -> bool {
    let target = canonical_ip(ip);
    if target.is_loopback() || target.is_unspecified() {
        return false;
    }
    if local_ip.map(canonical_ip) == Some(target) {
        return false;
    }
    if lan_ip.map(canonical_ip) == Some(target) {
        return false;
    }
    true
}

fn clean_header_value(headers: &HeaderMap, name: &str) -> String {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().trim_matches('"').trim().to_string())
        .unwrap_or_default()
}

fn extract_version_after(haystack: &str, prefix: &str, sep_underscore: bool) -> String {
    let low = haystack.to_ascii_lowercase();
    let p_low = prefix.to_ascii_lowercase();
    let Some(idx) = low.find(&p_low) else {
        return String::new();
    };
    let rest = &haystack[idx + prefix.len()..];
    let mut out = String::new();
    for ch in rest.chars() {
        if ch.is_ascii_digit() || ch == '.' || (sep_underscore && ch == '_') {
            out.push(if sep_underscore && ch == '_' { '.' } else { ch });
        } else {
            break;
        }
    }
    out.trim_matches('.').to_string()
}

fn is_ignored_android_model_token(tok: &str) -> bool {
    let t = tok.trim();
    if t.is_empty() || t.len() <= 1 {
        return true;
    }
    let low = t.to_ascii_lowercase();
    if matches!(low.as_str(), "k" | "u" | "wv" | "mobile" | "linux" | "android") {
        return true;
    }
    if low.starts_with("android ") || low.starts_with("harmonyos") || low.starts_with("openharmony")
    {
        return true;
    }
    // Skip locale tokens like "zh-cn", "en-us", "zh_CN"
    if t.len() == 5 && (t.as_bytes()[2] == b'-' || t.as_bytes()[2] == b'_') {
        return true;
    }
    false
}

/// Extract raw Android model token from User-Agent parentheses (e.g. `Android 14; V2309A Build/...` -> `V2309A`).
/// Deliberately does NOT maintain any built-in marketing-name mapping dictionary.
fn extract_raw_android_model_from_ua(ua: &str) -> String {
    let Some(start) = ua.find('(') else {
        return String::new();
    };
    let Some(end_rel) = ua[start + 1..].find(')') else {
        return String::new();
    };
    let inside = &ua[start + 1..start + 1 + end_rel];
    let parts: Vec<&str> = inside.split(';').map(|s| s.trim()).collect();

    // First pass: segment explicitly followed by "Build/" (standard Android UA convention)
    for part in &parts {
        if let Some(pos) = part.to_ascii_lowercase().find(" build/") {
            let candidate = part[..pos].trim();
            if !is_ignored_android_model_token(candidate) {
                return candidate.to_string();
            }
        }
    }

    // Second pass: non-trivial token right after "Android ..." segment
    let mut after_android = false;
    for part in &parts {
        let low = part.to_ascii_lowercase();
        if low.starts_with("android") {
            after_android = true;
            continue;
        }
        if after_android && !is_ignored_android_model_token(part) {
            if !low.starts_with("applewebkit")
                && !low.starts_with("version/")
                && !low.starts_with("rv:")
                && !low.starts_with("webkit")
            {
                return (*part).to_string();
            }
        }
    }

    String::new()
}

fn parse_device_from_headers(headers: &HeaderMap, from_cert_portal: bool) -> Option<ParsedDevice> {
    let ua = clean_header_value(headers, "user-agent");
    let ch_platform = clean_header_value(headers, "sec-ch-ua-platform");
    let ch_model = clean_header_value(headers, "sec-ch-ua-model");
    let ch_mobile = clean_header_value(headers, "sec-ch-ua-mobile");

    let ua_low = ua.to_ascii_lowercase();
    let plat_low = ch_platform.to_ascii_lowercase();
    let is_ch_mobile = ch_mobile == "?1";
    let used_ch = !ch_model.is_empty() || !ch_platform.is_empty();

    let source = if from_cert_portal {
        "cert_portal"
    } else if used_ch {
        "client_hints"
    } else {
        "ua"
    };

    let device_kind: &'static str;
    let base: String;
    let mut os = String::new();
    let mut model = String::new();

    if ua_low.contains("ipad") {
        device_kind = "tablet";
        base = "iPad".into();
        let ver = extract_version_after(&ua, "CPU OS ", true);
        os = if ver.is_empty() {
            "iPadOS".into()
        } else {
            format!("iPadOS {ver}")
        };
    } else if ua_low.contains("iphone") {
        device_kind = "phone";
        base = "iPhone".into();
        let ver = extract_version_after(&ua, "iPhone OS ", true);
        os = if ver.is_empty() {
            "iOS".into()
        } else {
            format!("iOS {ver}")
        };
    } else if ua_low.contains("harmonyos") || ua_low.contains("openharmony") {
        let is_open = ua_low.contains("openharmony");
        let is_tablet = ua_low.contains("tablet") || ua_low.contains("pad");
        device_kind = if is_tablet { "tablet" } else { "phone" };
        base = if is_open { "OpenHarmony" } else { "HarmonyOS" }.into();
        let ver = if is_open {
            extract_version_after(&ua, "OpenHarmony ", false)
        } else {
            extract_version_after(&ua, "HarmonyOS ", false)
        };
        os = if ver.is_empty() {
            base.clone()
        } else {
            format!("{base} {ver}")
        };
        model = if !ch_model.is_empty() {
            ch_model.clone()
        } else {
            extract_raw_android_model_from_ua(&ua)
        };
    } else if ua_low.contains("android") || plat_low == "android" {
        let is_tablet = ua_low.contains("tablet") || ua_low.contains("pad");
        device_kind = if is_tablet && !is_ch_mobile {
            "tablet"
        } else {
            "phone"
        };
        base = "Android".into();
        let ver = extract_version_after(&ua, "Android ", false);
        os = if ver.is_empty() {
            "Android".into()
        } else {
            format!("Android {ver}")
        };
        model = if !ch_model.is_empty() {
            ch_model.clone()
        } else {
            extract_raw_android_model_from_ua(&ua)
        };
    } else if ua_low.contains("windows phone") {
        device_kind = "phone";
        base = "Windows Phone".into();
        os = "Windows Phone".into();
    } else if ua_low.contains("windows nt") || plat_low == "windows" {
        device_kind = "desktop";
        base = "Windows".into();
        os = "Windows".into();
        if !ch_model.is_empty() {
            model = ch_model.clone();
        }
    } else if ua_low.contains("macintosh")
        || ua_low.contains("mac os x")
        || plat_low == "macos"
    {
        device_kind = "desktop";
        base = "macOS".into();
        os = "macOS".into();
        if !ch_model.is_empty() {
            model = ch_model.clone();
        }
    } else if ua_low.contains("cros") || plat_low == "chrome os" || plat_low == "chromeos" {
        device_kind = "desktop";
        base = "ChromeOS".into();
        os = "ChromeOS".into();
        if !ch_model.is_empty() {
            model = ch_model.clone();
        }
    } else if ua_low.contains("linux") || ua_low.contains("x11") || plat_low == "linux" {
        device_kind = "desktop";
        base = "Linux".into();
        os = "Linux".into();
        if !ch_model.is_empty() {
            model = ch_model.clone();
        }
    } else if !ch_model.is_empty() {
        device_kind = if is_ch_mobile { "phone" } else { "unknown" };
        base = if is_ch_mobile {
            "Mobile".into()
        } else {
            String::new()
        };
        model = ch_model;
    } else if is_ch_mobile {
        device_kind = "phone";
        base = "Mobile".into();
    } else {
        return None;
    }

    let confidence = if !base.is_empty() && !model.is_empty() {
        3
    } else if device_kind != "unknown" && !base.is_empty() && base != "Mobile" {
        2
    } else if !base.is_empty() || !model.is_empty() {
        1
    } else {
        0
    };

    if confidence == 0 {
        return None;
    }

    Some(ParsedDevice {
        device_kind,
        base,
        model,
        os,
        confidence,
        source,
    })
}

fn format_device_label(base: &str, model: &str) -> String {
    let b = base.trim();
    let m = model.trim();
    if b.is_empty() {
        return m.to_string();
    }
    if m.is_empty() {
        return b.to_string();
    }
    if b.to_ascii_lowercase().contains(&m.to_ascii_lowercase()) {
        return b.to_string();
    }
    format!("{b} · {m}")
}

fn make_unknown_device(ip: &str, target: &str) -> ProxyLanDeviceInfo {
    ProxyLanDeviceInfo {
        ip: ip.to_string(),
        client_app: format!("LAN ({ip})"),
        device_kind: "unknown".into(),
        device_label: String::new(),
        model: String::new(),
        os: String::new(),
        confidence: 0,
        source: "connect".into(),
        first_seen_at: Utc::now().timestamp_millis(),
        last_target: target.to_string(),
    }
}

fn merge_parsed_into_device(existing: &mut ProxyLanDeviceInfo, parsed: ParsedDevice) -> bool {
    let incoming_label = format_device_label(&parsed.base, &parsed.model);
    let mut changed = false;

    if parsed.confidence > existing.confidence {
        existing.device_kind = parsed.device_kind.into();
        existing.device_label = incoming_label;
        if !parsed.model.is_empty() {
            existing.model = parsed.model;
        }
        if !parsed.os.is_empty() {
            existing.os = parsed.os;
        }
        existing.confidence = parsed.confidence;
        existing.source = parsed.source.into();
        changed = true;
    } else if parsed.confidence == existing.confidence {
        // Fill missing model or OS without flickering already-resolved labels
        if existing.model.is_empty() && !parsed.model.is_empty() {
            existing.model = parsed.model;
            existing.device_label = incoming_label;
            existing.source = parsed.source.into();
            changed = true;
        } else if existing.os.is_empty() && !parsed.os.is_empty() {
            existing.os = parsed.os;
            changed = true;
        } else if existing.device_kind == "unknown" && parsed.device_kind != "unknown" {
            existing.device_kind = parsed.device_kind.into();
            changed = true;
        }
    } else if existing.model.is_empty() && !parsed.model.is_empty() {
        existing.model = parsed.model;
        existing.device_label = format_device_label(
            if existing.device_label.is_empty() {
                &parsed.base
            } else {
                &existing.device_label
            },
            &existing.model,
        );
        existing.confidence = existing.confidence.max(3);
        existing.source = parsed.source.into();
        changed = true;
    }

    changed
}

/// Called once per incoming TCP connection from an external (non-local) IP.
pub fn on_external_connection(ctx: &ProxySharedContext, ip: &str) {
    let (info, is_first_this_cycle) = {
        let mut devices = ctx.lan_devices.lock();
        let entry = devices
            .entry(ip.to_string())
            .or_insert_with(|| make_unknown_device(ip, ""));
        let info = entry.clone();
        drop(devices);

        let is_first = ctx.seen_lan_ips.lock().insert(ip.to_string());
        (info, is_first)
    };

    if is_first_this_cycle {
        let _ = ctx.app.emit("proxy-lan-device-updated", &info);
        if ctx.settings.read().lan_device_popup_enabled {
            show_or_merge_lan_popup(&ctx.app, info);
        }
    }
}

/// Update `last_target` on HTTPS CONNECT when we haven't recorded a target yet.
pub fn on_external_connect_target(ctx: &ProxySharedContext, ip: &str, host: &str, port: u16) {
    let target = format!("CONNECT {host}:{port}");
    let updated = {
        let mut devices = ctx.lan_devices.lock();
        if let Some(entry) = devices.get_mut(ip) {
            if entry.last_target.is_empty() {
                entry.last_target = target;
                Some(entry.clone())
            } else {
                None
            }
        } else {
            None
        }
    };
    if let Some(info) = updated {
        sync_device_info_to_popup(&ctx.app, &info);
    }
}

/// Passively inspect HTTP / decrypted HTTPS / cert-portal request headers to upgrade device info.
pub fn on_external_http_headers(
    ctx: &ProxySharedContext,
    ip: &str,
    headers: &HeaderMap,
    from_cert_portal: bool,
    target_hint: &str,
) {
    let parsed = parse_device_from_headers(headers, from_cert_portal);
    let updated = {
        let mut devices = ctx.lan_devices.lock();
        let entry = devices
            .entry(ip.to_string())
            .or_insert_with(|| make_unknown_device(ip, target_hint));
        let mut changed = false;
        if entry.last_target.is_empty() && !target_hint.is_empty() {
            entry.last_target = target_hint.to_string();
            changed = true;
        }
        if let Some(p) = parsed {
            if merge_parsed_into_device(entry, p) {
                changed = true;
            }
        }
        if changed {
            Some(entry.clone())
        } else {
            None
        }
    };

    if let Some(info) = updated {
        let _ = ctx.app.emit("proxy-lan-device-updated", &info);
        sync_device_info_to_popup(&ctx.app, &info);
    }
}

fn sync_device_info_to_popup(app: &AppHandle, updated: &ProxyLanDeviceInfo) {
    let payload_opt = {
        let Some(state) = app.try_state::<AppState>() else {
            return;
        };
        let mut guard = state.lan_popup_state.lock();
        if let Some(cur) = guard.as_mut() {
            if let Some(d) = cur.devices.iter_mut().find(|d| d.ip == updated.ip) {
                *d = updated.clone();
                cur.seq = LAN_POPUP_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
                Some(cur.clone())
            } else {
                None
            }
        } else {
            None
        }
    };

    if let Some(payload) = payload_opt {
        if let Some(win) = app.get_webview_window(LAN_POPUP_LABEL) {
            let _ = win.emit("proxy-lan-popup-update", &payload);
        }
    }
}

pub fn close_proxy_lan_popup(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        *state.lan_popup_state.lock() = None;
    }
    let app_c = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(state) = app_c.try_state::<AppState>() {
            if state.lan_popup_state.lock().is_some() {
                return;
            }
        }
        if let Some(win) = app_c.get_webview_window(LAN_POPUP_LABEL) {
            LAN_POPUP_READY.store(false, Ordering::SeqCst);
            platform::hide_window_native(&win);
            let _ = win.destroy();
        }
    });
}

pub fn show_or_merge_lan_popup(app: &AppHandle, device: ProxyLanDeviceInfo) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let seq = LAN_POPUP_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    {
        let mut guard = state.lan_popup_state.lock();
        if let Some(cur) = guard.as_mut() {
            if let Some(existing) = cur.devices.iter_mut().find(|d| d.ip == device.ip) {
                *existing = device;
            } else {
                cur.devices.push(device);
            }
            cur.seq = seq;
        } else {
            *guard = Some(ProxyLanPopupState {
                devices: vec![device],
                seq,
            });
        }
    }

    let app_c = app.clone();
    tauri::async_runtime::spawn(async move {
        let _guard = LAN_POPUP_GUARD.lock().await;
        let Some(latest_payload) = app_c
            .try_state::<AppState>()
            .and_then(|st| st.lan_popup_state.lock().clone())
        else {
            return;
        };

        if let Some(win) = app_c.get_webview_window(LAN_POPUP_LABEL) {
            let _ = win.emit("proxy-lan-popup-update", &latest_payload);
            if LAN_POPUP_READY.load(Ordering::SeqCst) {
                let win_c = win.clone();
                let _ = app_c.run_on_main_thread(move || {
                    platform::show_window_no_activate(&win_c);
                });
            }
            return;
        }

        LAN_POPUP_READY.store(false, Ordering::SeqCst);

        let win_w = 392.0;
        let win_h = 186.0;
        let margin_right = 16.0;
        // Stack cleanly above ClipboardUrlPopup when it is currently open
        let url_popup_open = app_c
            .get_webview_window(crate::modules::clipboard::URL_POPUP_LABEL)
            .is_some();
        let margin_bottom = if url_popup_open { 142.0 } else { 16.0 };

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
            (960.0, 560.0)
        };

        if let Ok(win) = WebviewWindowBuilder::new(
            &app_c,
            LAN_POPUP_LABEL,
            WebviewUrl::App("index.html?window=proxy-lan-popup".into()),
        )
        .title(crate::state::tr(
            "MortisBox 新连接设备",
            "MortisBox New LAN Device",
        ))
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
            let still_wanted = app_c
                .try_state::<AppState>()
                .map(|st| st.lan_popup_state.lock().is_some())
                .unwrap_or(false);
            if !still_wanted {
                let win_c = win.clone();
                let _ = app_c.run_on_main_thread(move || {
                    platform::hide_window_native(&win_c);
                    let _ = win_c.destroy();
                });
            } else {
                let win_c = win.clone();
                let _ = app_c.run_on_main_thread(move || {
                    platform::prepare_window_cloaked_for_paint(&win_c);
                });
            }
        }
    });
}

fn collect_popup_ips(state: &AppState, passed_ips: Vec<String>) -> Vec<String> {
    let source = if !passed_ips.is_empty() {
        passed_ips
    } else {
        state
            .lan_popup_state
            .lock()
            .as_ref()
            .map(|p| p.devices.iter().map(|d| d.ip.clone()).collect())
            .unwrap_or_default()
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for ip in source {
        let trimmed = ip.trim().to_string();
        if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
            out.push(trimmed);
        }
    }
    out
}

// ==================== Tauri Commands ====================

#[tauri::command]
pub fn proxy_get_lan_popup_state(state: tauri::State<'_, AppState>) -> Option<ProxyLanPopupState> {
    state.lan_popup_state.lock().clone()
}

#[tauri::command]
pub fn proxy_present_lan_popup(app: AppHandle) {
    let app_c = app.clone();
    let _ = app.run_on_main_thread(move || {
        let should_show = app_c
            .try_state::<AppState>()
            .map(|st| st.lan_popup_state.lock().is_some())
            .unwrap_or(false);
        if !should_show {
            return;
        }
        if let Some(win) = app_c.get_webview_window(LAN_POPUP_LABEL) {
            LAN_POPUP_READY.store(true, Ordering::SeqCst);
            platform::show_window_no_activate(&win);
        }
    });
}

#[tauri::command]
pub fn proxy_dismiss_lan_popup(app: AppHandle) {
    close_proxy_lan_popup(&app);
}

#[tauri::command]
pub fn proxy_lan_popup_only_devices(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    ips: Vec<String>,
) -> Result<ProxyFilterConfig, String> {
    let target_ips = collect_popup_ips(&state, ips);
    let highlight_apps: Vec<String> = target_ips.iter().map(|ip| format!("LAN ({ip})")).collect();

    let mut cfg = state.db().get_proxy_filter_config()?;
    cfg.app_mode = "whitelist".into();
    cfg.app_list = highlight_apps.clone();
    let saved = save_filter_config_internal(&app, &state, cfg)?;

    close_proxy_lan_popup(&app);
    crate::show_main_window_and_navigate_proxy(
        &app,
        ProxyNavigatePayload {
            sub_view: "traffic".into(),
            highlight_apps,
        },
    );
    Ok(saved)
}

#[tauri::command]
pub fn proxy_lan_popup_open_filters(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    ips: Vec<String>,
) {
    let target_ips = collect_popup_ips(&state, ips);
    let highlight_apps: Vec<String> = target_ips.iter().map(|ip| format!("LAN ({ip})")).collect();

    close_proxy_lan_popup(&app);
    crate::show_main_window_and_navigate_proxy(
        &app,
        ProxyNavigatePayload {
            sub_view: "filters".into(),
            highlight_apps,
        },
    );
}

#[tauri::command]
pub fn proxy_list_lan_devices(state: tauri::State<'_, AppState>) -> Vec<ProxyLanDeviceInfo> {
    let Some(rt) = state.proxy.lock().as_ref().map(|rt| rt.ctx.clone()) else {
        return Vec::new();
    };
    let mut list: Vec<ProxyLanDeviceInfo> = rt.lan_devices.lock().values().cloned().collect();
    list.sort_by(|a, b| b.first_seen_at.cmp(&a.first_seen_at));
    list
}

#[tauri::command]
pub fn proxy_take_pending_nav(state: tauri::State<'_, AppState>) -> Option<ProxyNavigatePayload> {
    state.pending_proxy_nav.lock().take()
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;

    fn headers_with(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (k, v) in pairs {
            map.insert(
                http::header::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        map
    }

    #[test]
    fn parses_android_raw_model_and_client_hints() {
        let h = headers_with(&[(
            "user-agent",
            "Mozilla/5.0 (Linux; Android 14; V2309A Build/UP1A.231005.007; wv) AppleWebKit/537.36 Mobile Safari/537.36",
        )]);
        let d = parse_device_from_headers(&h, false).unwrap();
        assert_eq!(d.device_kind, "phone");
        assert_eq!(d.base, "Android");
        assert_eq!(d.model, "V2309A");
        assert_eq!(d.os, "Android 14");
        assert_eq!(d.confidence, 3);

        // Frozen Chrome Android UA ("K") with Sec-CH-UA-Model
        let h_ch = headers_with(&[
            (
                "user-agent",
                "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 Chrome/126.0.0.0 Mobile Safari/537.36",
            ),
            ("sec-ch-ua-platform", "\"Android\""),
            ("sec-ch-ua-mobile", "?1"),
            ("sec-ch-ua-model", "\"V2324A\""),
        ]);
        let d_ch = parse_device_from_headers(&h_ch, false).unwrap();
        assert_eq!(d_ch.device_kind, "phone");
        assert_eq!(d_ch.model, "V2324A");
        assert_eq!(d_ch.source, "client_hints");
        assert_eq!(d_ch.confidence, 3);
    }

    #[test]
    fn parses_iphone_ipad_and_desktop() {
        let iphone = headers_with(&[(
            "user-agent",
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148 Safari/604.1",
        )]);
        let d1 = parse_device_from_headers(&iphone, true).unwrap();
        assert_eq!(d1.device_kind, "phone");
        assert_eq!(d1.base, "iPhone");
        assert_eq!(d1.os, "iOS 18.1");
        assert_eq!(d1.source, "cert_portal");

        let ipad = headers_with(&[(
            "user-agent",
            "Mozilla/5.0 (iPad; CPU OS 17_6 like Mac OS X) AppleWebKit/605.1.15 Safari/604.1",
        )]);
        let d2 = parse_device_from_headers(&ipad, false).unwrap();
        assert_eq!(d2.device_kind, "tablet");
        assert_eq!(d2.base, "iPad");

        let win = headers_with(&[(
            "user-agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36",
        )]);
        let d3 = parse_device_from_headers(&win, false).unwrap();
        assert_eq!(d3.device_kind, "desktop");
        assert_eq!(d3.base, "Windows");
    }

    #[test]
    fn upgrades_from_unknown_to_coarse_to_model_without_flicker() {
        let mut dev = make_unknown_device("192.168.1.23", "");
        assert_eq!(dev.confidence, 0);

        // Coarse library UA does not resolve
        let coarse = headers_with(&[("user-agent", "okhttp/4.12.0")]);
        assert!(parse_device_from_headers(&coarse, false).is_none());

        // Frozen Android UA upgrades 0 -> 2
        let frozen = headers_with(&[(
            "user-agent",
            "Mozilla/5.0 (Linux; Android 10; K) Mobile Safari/537.36",
        )]);
        assert!(merge_parsed_into_device(
            &mut dev,
            parse_device_from_headers(&frozen, false).unwrap()
        ));
        assert_eq!(dev.device_label, "Android");
        assert_eq!(dev.confidence, 2);

        // Model upgrades 2 -> 3
        let with_model = headers_with(&[
            (
                "user-agent",
                "Mozilla/5.0 (Linux; Android 14; V2309A Build/UP1A) Mobile Safari/537.36",
            ),
        ]);
        assert!(merge_parsed_into_device(
            &mut dev,
            parse_device_from_headers(&with_model, false).unwrap()
        ));
        assert_eq!(dev.device_label, "Android · V2309A");
        assert_eq!(dev.confidence, 3);

        // Later lower-confidence UA does not overwrite
        assert!(!merge_parsed_into_device(
            &mut dev,
            parse_device_from_headers(&frozen, false).unwrap()
        ));
        assert_eq!(dev.device_label, "Android · V2309A");
    }

    #[test]
    fn excludes_loopback_and_self_lan_ip() {
        let lan: IpAddr = "192.168.1.10".parse().unwrap();
        assert!(!is_external_lan_ip("127.0.0.1".parse().unwrap(), Some(lan), Some(lan)));
        assert!(!is_external_lan_ip("::1".parse().unwrap(), Some(lan), Some(lan)));
        assert!(!is_external_lan_ip(lan, Some(lan), Some(lan)));
        assert!(!is_external_lan_ip("::ffff:192.168.1.10".parse().unwrap(), None, Some(lan)));
        assert!(is_external_lan_ip("192.168.1.23".parse().unwrap(), Some(lan), Some(lan)));
    }
}
