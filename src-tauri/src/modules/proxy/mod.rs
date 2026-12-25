pub mod ca;
pub mod fault;
pub mod filter;
pub mod guard;
pub mod lan;
pub mod rules;
pub mod server;
pub mod store;

use crate::models::{
    ProxyBodyPayload, ProxyExchangeDetail, ProxyExchangeSummary, ProxyFaultConfig,
    ProxyFilterConfig, ProxyReplayRequest, ProxyRule, ProxyRuleGroup, ProxySettings, ProxyStatus,
    RunningAppInfo, UpsertNotePayload,
};
use crate::modules::proxy::ca::{inspect_ca_on_disk, CertificateAuthority};
use crate::modules::proxy::rules::CompiledRuleSet;
use crate::modules::proxy::server::{
    execute_replay, normalize_upstream_url, start_proxy_listener, ProxySharedContext,
    RunningServerHandle,
};
use crate::modules::proxy::store::{cleanup_proxy_temp_dir, ExchangeStore};
use crate::platform::{self, SystemProxySnapshot};
use crate::state::{tr, AppState};
use parking_lot::{Mutex, RwLock};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};

pub struct ProxyRuntime {
    pub ctx: Arc<ProxySharedContext>,
    pub server: Option<RunningServerHandle>,
    pub system_proxy_enabled: bool,
    pub original_sysproxy: Option<SystemProxySnapshot>,
}

impl ProxyRuntime {
    pub fn shutdown_and_restore(&mut self, backup_path: &Path) {
        if let Some(mut srv) = self.server.take() {
            srv.stop();
        }
        if self.system_proxy_enabled {
            let _ = restore_from_snapshot_or_disk(
                self.original_sysproxy.as_ref(),
                backup_path,
                self.ctx.port,
            );
            self.system_proxy_enabled = false;
            self.original_sysproxy = None;
        }
        self.ctx.store.lock().clear();
    }
}

fn read_backup_file(path: &Path) -> Option<SystemProxySnapshot> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn write_backup_file(path: &Path, snap: &SystemProxySnapshot) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(snap).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| e.to_string())
}

fn restore_from_snapshot_or_disk(
    in_memory: Option<&SystemProxySnapshot>,
    backup_path: &Path,
    self_port: u16,
) -> Result<(), String> {
    let raw_snap = in_memory
        .cloned()
        .or_else(|| read_backup_file(backup_path))
        .unwrap_or_default();
    let snap = guard::sanitize_backup_snapshot(raw_snap, self_port);
    let res = platform::restore_system_proxy(&snap);
    let _ = fs::remove_file(backup_path);
    guard::deactivate_guard();
    res
}

/// Called once on startup (even when module is disabled — a single cheap `exists()` check).
/// If a previous run crashed while holding the system proxy, restores the user's network immediately.
pub fn recover_crashed_system_proxy_if_needed(state: &AppState) {
    // Always reset global fault injection to disabled on app startup so forgotten delays/errors
    // never surprise users in a later session.
    state.db().reset_proxy_fault_enabled();
    let self_port = state.settings.read().proxy.port;
    let (backup_path, temp_dir) = {
        let storage = state.storage.read();
        (
            storage.proxy_sysproxy_backup_path(),
            storage.proxy_temp_dir(),
        )
    };
    if backup_path.exists() {
        let _ = restore_from_snapshot_or_disk(None, &backup_path, self_port);
    }
    // Also remove any stale spilled large-body temp files from a crashed run
    if temp_dir.exists() {
        cleanup_proxy_temp_dir(&temp_dir);
    }
}

/// Called on graceful app exit or when the user disables the proxy module in Settings.
pub fn shutdown_proxy_runtime(state: &AppState) {
    let self_port = state.settings.read().proxy.port;
    let backup_path = state.storage.read().proxy_sysproxy_backup_path();
    let temp_dir = state.storage.read().proxy_temp_dir();
    let mut guard = state.proxy.lock();
    if let Some(mut rt) = guard.take() {
        rt.shutdown_and_restore(&backup_path);
    } else if backup_path.exists() {
        let _ = restore_from_snapshot_or_disk(None, &backup_path, self_port);
    }
    if temp_dir.exists() {
        cleanup_proxy_temp_dir(&temp_dir);
    }
}

/// Called when user clicks "Clean temp folder" in StorageView.
pub fn on_temp_dir_cleaned(state: &AppState) {
    if let Some(rt) = state.proxy.lock().as_ref() {
        rt.ctx.store.lock().mark_spilled_expired();
    }
}

/// Called when AppSettings are updated.
pub fn sync_settings(app: &AppHandle, state: &AppState, enabled: bool, cfg: &ProxySettings) {
    if !enabled {
        lan::close_proxy_lan_popup(app);
        let was_running = state.proxy.lock().is_some();
        shutdown_proxy_runtime(state);
        if was_running {
            let _ = app.emit("proxy-status-changed", build_status(state));
        }
        return;
    }
    let guard = state.proxy.lock();
    if let Some(rt) = guard.as_ref() {
        *rt.ctx.settings.write() = cfg.clone();
        rt.ctx.store.lock().update_limits(cfg);
        let effective_up = resolve_effective_upstream(cfg, rt.original_sysproxy.as_ref(), rt.ctx.port);
        if let Ok(clients) = ProxySharedContext::build_clients(effective_up.as_deref()) {
            *rt.ctx.upstream_url.write() = effective_up;
            *rt.ctx.clients.write() = clients;
        }
    }
}

fn resolve_effective_upstream(
    cfg: &ProxySettings,
    original_sysproxy: Option<&SystemProxySnapshot>,
    self_port: u16,
) -> Option<String> {
    let candidate = match cfg.upstream_mode.as_str() {
        "direct" => None,
        "custom" => {
            let u = normalize_upstream_url(&cfg.custom_upstream);
            if u.is_empty() {
                None
            } else {
                Some(u)
            }
        }
        _ => original_sysproxy.and_then(|snap| {
            if snap.enabled && !snap.server.trim().is_empty() {
                let u = normalize_upstream_url(&snap.server);
                if u.is_empty() {
                    None
                } else {
                    Some(u)
                }
            } else {
                None
            }
        }),
    };

    // Guard against chaining back into ourselves
    candidate.filter(|u| {
        let self_1 = format!("127.0.0.1:{self_port}");
        let self_2 = format!("localhost:{self_port}");
        !u.contains(&self_1) && !u.contains(&self_2)
    })
}

pub(crate) fn reload_compiled_rules_into_runtime(state: &AppState) -> usize {
    let db = state.db();
    let groups = db.list_proxy_rule_groups().unwrap_or_default();
    let rules = db.list_proxy_rules(None).unwrap_or_default();
    let compiled = CompiledRuleSet::compile(&groups, &rules);
    let active = compiled.active_count();
    if let Some(rt) = state.proxy.lock().as_ref() {
        *rt.ctx.rules.write() = compiled;
    }
    active
}

pub fn set_paused_internal(app: &AppHandle, state: &AppState, paused: bool) -> ProxyStatus {
    if let Some(rt) = state.proxy.lock().as_ref() {
        rt.ctx.paused.store(paused, Ordering::Relaxed);
    }
    let status = build_status(state);
    let _ = app.emit("proxy-status-changed", &status);
    status
}

pub fn upsert_rule_internal(
    app: &AppHandle,
    state: &AppState,
    rule: ProxyRule,
) -> Result<ProxyRule, String> {
    let saved = state.db().upsert_proxy_rule(rule)?;
    reload_compiled_rules_into_runtime(state);
    let _ = app.emit("proxy-status-changed", build_status(state));
    let _ = app.emit("proxy-rules-changed", ());
    Ok(saved)
}

pub fn delete_rule_internal(app: &AppHandle, state: &AppState, id: &str) -> Result<(), String> {
    state.db().delete_proxy_rule(id)?;
    reload_compiled_rules_into_runtime(state);
    let _ = app.emit("proxy-status-changed", build_status(state));
    let _ = app.emit("proxy-rules-changed", ());
    Ok(())
}

pub fn save_fault_config_internal(
    app: &AppHandle,
    state: &AppState,
    config: ProxyFaultConfig,
) -> Result<ProxyFaultConfig, String> {
    let saved = state.db().save_proxy_fault_config(&config)?;
    if let Some(rt) = state.proxy.lock().as_ref() {
        *rt.ctx.fault.write() = saved.clone();
    }
    let _ = app.emit("proxy-fault-changed", &saved);
    Ok(saved)
}

pub async fn replay_request_internal(
    app: &AppHandle,
    state: &AppState,
    request: ProxyReplayRequest,
) -> Result<ProxyExchangeSummary, String> {
    // Ensure a runtime context exists even if listener is stopped so user can compose/replay anytime
    let ctx = {
        let mut guard = state.proxy.lock();
        if let Some(rt) = guard.as_ref() {
            rt.ctx.clone()
        } else {
            let proxy_cfg = state.settings.read().proxy.clone();
            let (config_dir, temp_dir) = {
                let st = state.storage.read();
                (st.proxy_config_dir(), st.proxy_temp_dir())
            };
            let ca = CertificateAuthority::load_or_create(&config_dir)?;
            let ca_trusted_now = platform::is_root_ca_trusted(&ca.fingerprint);
            let orig_snap = platform::read_system_proxy().ok();
            let eff = resolve_effective_upstream(&proxy_cfg, orig_snap.as_ref(), proxy_cfg.port);
            let clients = ProxySharedContext::build_clients(eff.as_deref())?;
            let db = state.db();
            let groups = db.ensure_default_proxy_group()?;
            let rules = db.list_proxy_rules(None)?;
            let compiled = CompiledRuleSet::compile(&groups, &rules);
            let filter_cfg = db.get_proxy_filter_config()?;
            let fault_cfg = db.get_proxy_fault_config()?;
            let lan_ip = platform::detect_lan_ipv4().and_then(|s| s.parse().ok());
            let ctx = Arc::new(ProxySharedContext {
                app: app.clone(),
                port: proxy_cfg.port,
                lan_ip,
                ca,
                settings: RwLock::new(proxy_cfg.clone()),
                rules: RwLock::new(compiled),
                filter: RwLock::new(filter_cfg),
                fault: RwLock::new(fault_cfg),
                store: Mutex::new(ExchangeStore::new(temp_dir, &proxy_cfg)),
                paused: AtomicBool::new(false),
                ca_trusted: AtomicBool::new(ca_trusted_now),
                upstream_url: RwLock::new(eff),
                clients: RwLock::new(clients),
                pending_emit: Mutex::new(Vec::new()),
                seen_lan_ips: Mutex::new(HashSet::new()),
                lan_devices: Mutex::new(HashMap::new()),
            });
            *guard = Some(ProxyRuntime {
                ctx: ctx.clone(),
                server: None,
                system_proxy_enabled: false,
                original_sysproxy: None,
            });
            ctx
        }
    };

    let summary = execute_replay(ctx.clone(), request).await?;
    // Flush batch immediately for responsive Replay UX
    let batch: Vec<ProxyExchangeSummary> = {
        let mut q = ctx.pending_emit.lock();
        std::mem::take(&mut *q)
    };
    if !batch.is_empty() {
        let _ = app.emit("proxy-exchanges-batch", &batch);
    }
    Ok(summary)
}

pub fn build_status(state: &AppState) -> ProxyStatus {
    let settings = state.settings.read().proxy.clone();
    let (config_dir, backup_path) = {
        let st = state.storage.read();
        (st.proxy_config_dir(), st.proxy_sysproxy_backup_path())
    };
    let ca_info = inspect_ca_on_disk(&config_dir);
    let ca_trusted = if ca_info.exists {
        platform::is_root_ca_trusted(&ca_info.fingerprint)
    } else {
        false
    };
    let lan_ip = platform::detect_lan_ipv4();
    let db = state.db();
    let active_rule_count = {
        let groups = db.list_proxy_rule_groups().unwrap_or_default();
        let rules = db.list_proxy_rules(None).unwrap_or_default();
        CompiledRuleSet::compile(&groups, &rules).active_count()
    };

    let guard = state.proxy.lock();
    if let Some(rt) = guard.as_ref() {
        let running = rt.server.is_some();
        let port = rt.ctx.port;
        let allow_lan = rt.ctx.settings.read().allow_lan;
        let decrypt_https = rt.ctx.settings.read().decrypt_https;
        let paused = rt.ctx.paused.load(Ordering::Relaxed);
        let upstream_effective = rt.ctx.upstream_url.read().clone();
        let (captured_count, mem_body_bytes, disk_body_bytes) = {
            let s = rt.ctx.store.lock();
            (s.items.len(), s.mem_body_bytes, s.disk_body_bytes)
        };
        let cert_download_url = if running {
            let host = if allow_lan {
                lan_ip.clone().unwrap_or_else(|| "127.0.0.1".into())
            } else {
                "127.0.0.1".into()
            };
            Some(format!("http://{host}:{port}/"))
        } else {
            None
        };
        ProxyStatus {
            running,
            paused,
            port,
            allow_lan,
            decrypt_https,
            lan_ip,
            cert_download_url,
            system_proxy_enabled: rt.system_proxy_enabled,
            ca_exists: ca_info.exists,
            ca_trusted,
            ca_fingerprint: ca_info.fingerprint,
            ca_cert_path: ca_info.cert_path.to_string_lossy().to_string(),
            upstream_effective,
            captured_count,
            mem_body_bytes,
            disk_body_bytes,
            active_rule_count,
            has_sysproxy_backup: backup_path.exists(),
        }
    } else {
        ProxyStatus {
            running: false,
            paused: false,
            port: settings.port,
            allow_lan: settings.allow_lan,
            decrypt_https: settings.decrypt_https,
            lan_ip,
            cert_download_url: None,
            system_proxy_enabled: false,
            ca_exists: ca_info.exists,
            ca_trusted,
            ca_fingerprint: ca_info.fingerprint,
            ca_cert_path: ca_info.cert_path.to_string_lossy().to_string(),
            upstream_effective: None,
            captured_count: 0,
            mem_body_bytes: 0,
            disk_body_bytes: 0,
            active_rule_count,
            has_sysproxy_backup: backup_path.exists(),
        }
    }
}

pub fn is_proxy_running(state: &AppState) -> bool {
    state
        .proxy
        .lock()
        .as_ref()
        .map(|rt| rt.server.is_some())
        .unwrap_or(false)
}

pub fn is_system_proxy_active(state: &AppState) -> bool {
    state
        .proxy
        .lock()
        .as_ref()
        .map(|rt| rt.system_proxy_enabled)
        .unwrap_or(false)
}

pub async fn start_proxy_internal(
    app: &AppHandle,
    state: &AppState,
    port_override: Option<u16>,
    allow_lan_override: Option<bool>,
    enable_system_proxy: Option<bool>,
) -> Result<ProxyStatus, String> {
    if !state.settings.read().modules.proxy {
        return Err(tr(
            "网络代理模块已在设置中关闭",
            "Network Proxy module is disabled in Settings",
        )
        .into());
    }

    // Stop any previous listener cleanly before starting on new port/bind
    let (prev_store_items, prev_lan_devices, was_paused) = {
        let backup_path = state.storage.read().proxy_sysproxy_backup_path();
        let mut guard = state.proxy.lock();
        if let Some(mut old) = guard.take() {
            let paused = old.ctx.paused.load(Ordering::Relaxed);
            if let Some(mut srv) = old.server.take() {
                srv.stop();
            }
            if old.system_proxy_enabled {
                let _ = restore_from_snapshot_or_disk(
                    old.original_sysproxy.as_ref(),
                    &backup_path,
                    old.ctx.port,
                );
            }
            let items = std::mem::take(&mut old.ctx.store.lock().items);
            let devices = std::mem::take(&mut *old.ctx.lan_devices.lock());
            (items, devices, paused)
        } else {
            (std::collections::VecDeque::new(), HashMap::new(), false)
        }
    };

    // Persist port/allow_lan overrides if changed
    let mut proxy_cfg = state.settings.read().proxy.clone();
    if let Some(p) = port_override {
        proxy_cfg.port = p.clamp(1024, 65535);
    }
    if let Some(lan) = allow_lan_override {
        proxy_cfg.allow_lan = lan;
    }
    {
        let mut all = state.settings.write();
        all.proxy = proxy_cfg.clone();
        let path = state.storage.read().settings_path();
        let _ = crate::modules::settings::write_settings_to_disk(&path, &all);
    }

    let (config_dir, temp_dir, backup_path) = {
        let st = state.storage.read();
        (
            st.proxy_config_dir(),
            st.proxy_temp_dir(),
            st.proxy_sysproxy_backup_path(),
        )
    };

    // Lazy-create Root CA in config/proxy/
    let ca = CertificateAuthority::load_or_create(&config_dir)?;
    let ca_trusted_now = platform::is_root_ca_trusted(&ca.fingerprint);

    // Read existing system proxy BEFORE taking over so we can chain it as upstream!
    // Sanitize out our own port in case a previous crashed run left `127.0.0.1:<port>` behind.
    let orig_snapshot = platform::read_system_proxy()
        .ok()
        .map(|s| guard::sanitize_backup_snapshot(s, proxy_cfg.port));
    let effective_upstream =
        resolve_effective_upstream(&proxy_cfg, orig_snapshot.as_ref(), proxy_cfg.port);
    let clients = ProxySharedContext::build_clients(effective_upstream.as_deref())?;

    let db = state.db();
    let groups = db.ensure_default_proxy_group()?;
    let rules = db.list_proxy_rules(None)?;
    let compiled_rules = CompiledRuleSet::compile(&groups, &rules);
    let filter_cfg = db.get_proxy_filter_config()?;
    let fault_cfg = db.get_proxy_fault_config()?;

    let mut store = ExchangeStore::new(temp_dir, &proxy_cfg);
    for item in prev_store_items {
        store.push(item);
    }

    let lan_ip = platform::detect_lan_ipv4().and_then(|s| s.parse().ok());
    let ctx = Arc::new(ProxySharedContext {
        app: app.clone(),
        port: proxy_cfg.port,
        lan_ip,
        ca,
        settings: RwLock::new(proxy_cfg.clone()),
        rules: RwLock::new(compiled_rules),
        filter: RwLock::new(filter_cfg),
        fault: RwLock::new(fault_cfg),
        store: Mutex::new(store),
        paused: AtomicBool::new(was_paused),
        ca_trusted: AtomicBool::new(ca_trusted_now),
        upstream_url: RwLock::new(effective_upstream),
        clients: RwLock::new(clients),
        pending_emit: Mutex::new(Vec::new()),
        // Fresh per start -> stop notification cycle
        seen_lan_ips: Mutex::new(HashSet::new()),
        lan_devices: Mutex::new(prev_lan_devices),
    });

    let bind_ip = if proxy_cfg.allow_lan {
        IpAddr::V4(Ipv4Addr::UNSPECIFIED)
    } else {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    };
    let bind_addr = SocketAddr::new(bind_ip, proxy_cfg.port);
    let server_handle = start_proxy_listener(ctx.clone(), bind_addr).await?;

    let want_sysproxy = enable_system_proxy.unwrap_or(proxy_cfg.auto_system_proxy);
    let mut sysproxy_active = false;
    let mut saved_snapshot = None;
    if want_sysproxy {
        let snap = orig_snapshot.unwrap_or_default();
        write_backup_file(&backup_path, &snap)?;
        if let Err(e) = platform::set_system_proxy(proxy_cfg.port) {
            let _ = fs::remove_file(&backup_path);
            let mut srv = server_handle;
            srv.stop();
            return Err(e);
        }
        sysproxy_active = true;
        saved_snapshot = Some(snap);
        guard::activate_guard(proxy_cfg.port, &backup_path);
    }

    *state.proxy.lock() = Some(ProxyRuntime {
        ctx,
        server: Some(server_handle),
        system_proxy_enabled: sysproxy_active,
        original_sysproxy: saved_snapshot,
    });

    let status = build_status(state);
    let _ = app.emit("proxy-status-changed", &status);
    let full_settings = state.settings.read().clone();
    crate::refresh_system_tray(app, &full_settings);
    Ok(status)
}

pub fn stop_proxy_internal(app: &AppHandle, state: &AppState) -> ProxyStatus {
    let backup_path = state.storage.read().proxy_sysproxy_backup_path();
    lan::close_proxy_lan_popup(app);
    {
        let mut guard = state.proxy.lock();
        if let Some(rt) = guard.as_mut() {
            if let Some(mut srv) = rt.server.take() {
                srv.stop();
            }
            // Reset per start -> stop external LAN popup dedup set
            rt.ctx.seen_lan_ips.lock().clear();
            if rt.system_proxy_enabled {
                let _ = restore_from_snapshot_or_disk(
                    rt.original_sysproxy.as_ref(),
                    &backup_path,
                    rt.ctx.port,
                );
                rt.system_proxy_enabled = false;
                rt.original_sysproxy = None;
            }
        }
    }
    let status = build_status(state);
    let _ = app.emit("proxy-status-changed", &status);
    let full_settings = state.settings.read().clone();
    crate::refresh_system_tray(app, &full_settings);
    status
}

pub async fn toggle_proxy_quick(app: &AppHandle) -> Result<ProxyStatus, String> {
    let state = app.state::<AppState>();
    if is_proxy_running(&state) {
        Ok(stop_proxy_internal(app, &state))
    } else {
        start_proxy_internal(app, &state, None, None, None).await
    }
}

// ==================== Tauri Commands ====================

#[tauri::command]
pub fn proxy_get_status(state: tauri::State<'_, AppState>) -> ProxyStatus {
    build_status(&state)
}

#[tauri::command]
pub async fn proxy_start(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    port: Option<u16>,
    allow_lan: Option<bool>,
    enable_system_proxy: Option<bool>,
) -> Result<ProxyStatus, String> {
    start_proxy_internal(&app, &state, port, allow_lan, enable_system_proxy).await
}

#[tauri::command]
pub fn proxy_stop(app: AppHandle, state: tauri::State<'_, AppState>) -> ProxyStatus {
    stop_proxy_internal(&app, &state)
}

#[tauri::command]
pub fn proxy_toggle_system_proxy(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    enabled: bool,
) -> Result<ProxyStatus, String> {
    let backup_path = state.storage.read().proxy_sysproxy_backup_path();
    {
        let mut guard = state.proxy.lock();
        let rt = guard.as_mut().ok_or_else(|| {
            tr("请先启动代理服务", "Please start the proxy server first").to_string()
        })?;
        if rt.server.is_none() {
            return Err(
                tr("请先启动代理服务", "Please start the proxy server first").to_string(),
            );
        }
        if enabled && !rt.system_proxy_enabled {
            let snap = platform::read_system_proxy()
                .ok()
                .map(|s| guard::sanitize_backup_snapshot(s, rt.ctx.port))
                .unwrap_or_default();
            write_backup_file(&backup_path, &snap)?;
            platform::set_system_proxy(rt.ctx.port)?;
            rt.system_proxy_enabled = true;
            rt.original_sysproxy = Some(snap.clone());
            guard::activate_guard(rt.ctx.port, &backup_path);
            // Refresh upstream chain based on newly captured snapshot
            let cfg = rt.ctx.settings.read().clone();
            let eff = resolve_effective_upstream(&cfg, Some(&snap), rt.ctx.port);
            if let Ok(clients) = ProxySharedContext::build_clients(eff.as_deref()) {
                *rt.ctx.upstream_url.write() = eff;
                *rt.ctx.clients.write() = clients;
            }
        } else if !enabled && rt.system_proxy_enabled {
            restore_from_snapshot_or_disk(
                rt.original_sysproxy.as_ref(),
                &backup_path,
                rt.ctx.port,
            )?;
            rt.system_proxy_enabled = false;
            rt.original_sysproxy = None;
        }
    }
    let status = build_status(&state);
    let _ = app.emit("proxy-status-changed", &status);
    let full_settings = state.settings.read().clone();
    crate::refresh_system_tray(&app, &full_settings);
    Ok(status)
}

#[tauri::command]
pub fn proxy_emergency_restore_system_proxy(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<ProxyStatus, String> {
    let backup_path = state.storage.read().proxy_sysproxy_backup_path();
    let (in_mem, self_port) = {
        let mut guard = state.proxy.lock();
        if let Some(rt) = guard.as_mut() {
            rt.system_proxy_enabled = false;
            (rt.original_sysproxy.take(), rt.ctx.port)
        } else {
            (None, state.settings.read().proxy.port)
        }
    };
    restore_from_snapshot_or_disk(in_mem.as_ref(), &backup_path, self_port)?;
    let status = build_status(&state);
    let _ = app.emit("proxy-status-changed", &status);
    let full_settings = state.settings.read().clone();
    crate::refresh_system_tray(&app, &full_settings);
    Ok(status)
}

#[tauri::command]
pub fn proxy_set_paused(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    paused: bool,
) -> ProxyStatus {
    set_paused_internal(&app, &state, paused)
}

#[tauri::command]
pub fn proxy_list_exchanges(state: tauri::State<'_, AppState>) -> Vec<ProxyExchangeSummary> {
    state
        .proxy
        .lock()
        .as_ref()
        .map(|rt| rt.ctx.store.lock().list_summaries())
        .unwrap_or_default()
}

#[tauri::command]
pub fn proxy_search_exchanges(
    state: tauri::State<'_, AppState>,
    query: String,
) -> Vec<String> {
    let guard = state.proxy.lock();
    let Some(rt) = guard.as_ref() else {
        return Vec::new();
    };
    let res = rt.ctx.store.lock().search_exchange_ids(&query);
    res
}

#[tauri::command]
pub fn proxy_get_exchange_detail(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<ProxyExchangeDetail, String> {
    state
        .proxy
        .lock()
        .as_ref()
        .and_then(|rt| rt.ctx.store.lock().get_detail(&id))
        .ok_or_else(|| tr("未找到该抓包记录", "Captured exchange not found").into())
}

#[tauri::command]
pub fn proxy_load_body(
    state: tauri::State<'_, AppState>,
    id: String,
    side: String,
    full: Option<bool>,
) -> Result<ProxyBodyPayload, String> {
    let guard = state.proxy.lock();
    let rt = guard
        .as_ref()
        .ok_or_else(|| tr("代理未初始化", "Proxy runtime is not active").to_string())?;
    let res = rt
        .ctx
        .store
        .lock()
        .load_body_on_demand(&id, &side, full.unwrap_or(false));
    res
}

pub fn save_body_to_file_internal(
    state: &AppState,
    id: &str,
    side: &str,
    target_path: &str,
) -> Result<u64, String> {
    if side != "request" && side != "response" {
        return Err(tr(
            "side 参数必须是 'request' 或 'response'",
            "Argument 'side' must be 'request' or 'response'",
        )
        .into());
    }
    let guard = state.proxy.lock();
    let rt = guard
        .as_ref()
        .ok_or_else(|| tr("代理未初始化", "Proxy runtime is not active").to_string())?;
    let res = rt
        .ctx
        .store
        .lock()
        .save_body_to_path(id, side, Path::new(target_path));
    res
}

pub fn clear_exchanges_internal(app: &AppHandle, state: &AppState) -> ProxyStatus {
    if let Some(rt) = state.proxy.lock().as_ref() {
        rt.ctx.store.lock().clear();
    } else {
        let temp_dir = state.storage.read().proxy_temp_dir();
        cleanup_proxy_temp_dir(&temp_dir);
    }
    let status = build_status(state);
    let _ = app.emit("proxy-status-changed", &status);
    let _ = app.emit("proxy-exchanges-cleared", ());
    status
}

pub fn exchange_to_note_internal(
    app: &AppHandle,
    state: &AppState,
    id: &str,
) -> Result<crate::models::NoteItem, String> {
    let detail = state
        .proxy
        .lock()
        .as_ref()
        .and_then(|rt| rt.ctx.store.lock().get_detail(id))
        .ok_or_else(|| tr("未找到该抓包记录", "Captured exchange not found").to_string())?;

    let s = &detail.summary;
    let title = format!("[{} {}] {}", s.method, s.status, s.path);
    let mut lines = Vec::new();
    lines.push(format!("URL: {}", s.url));
    if let Some(rw) = &s.rewritten_url {
        lines.push(format!("Rewritten -> {rw}"));
    }
    lines.push(format!(
        "Status: {} | Duration: {}ms | App: {}",
        s.status, s.duration_ms, s.client_app
    ));
    lines.push(String::new());
    lines.push("cURL:".into());
    lines.push(detail.curl_command.clone());

    if let Some(req_text) = &detail.req_body.text {
        if !req_text.is_empty() {
            lines.push(String::new());
            lines.push("Request Body:".into());
            let clipped: String = req_text.chars().take(4000).collect();
            lines.push(clipped);
        }
    }
    if let Some(res_text) = &detail.res_body.text {
        if !res_text.is_empty() {
            lines.push(String::new());
            lines.push("Response Body:".into());
            let clipped: String = res_text.chars().take(8000).collect();
            lines.push(clipped);
        }
    }

    let note = state.db().upsert_note(&UpsertNotePayload {
        id: None,
        title,
        content: lines.join("\n"),
        tags: vec!["proxy".into()],
        is_pinned: false,
    })?;
    let _ = app.emit("notes-updated", ());
    Ok(note)
}

pub fn upsert_rule_group_internal(
    app: &AppHandle,
    state: &AppState,
    group: ProxyRuleGroup,
) -> Result<ProxyRuleGroup, String> {
    let saved = state.db().upsert_proxy_rule_group(group)?;
    reload_compiled_rules_into_runtime(state);
    let _ = app.emit("proxy-status-changed", build_status(state));
    let _ = app.emit("proxy-rules-changed", ());
    Ok(saved)
}

pub fn delete_rule_group_internal(
    app: &AppHandle,
    state: &AppState,
    id: &str,
) -> Result<(), String> {
    state.db().delete_proxy_rule_group(id)?;
    let _ = state.db().ensure_default_proxy_group();
    reload_compiled_rules_into_runtime(state);
    let _ = app.emit("proxy-status-changed", build_status(state));
    let _ = app.emit("proxy-rules-changed", ());
    Ok(())
}

pub fn list_running_apps_internal(state: &AppState) -> Vec<RunningAppInfo> {
    let mut map: BTreeMap<String, RunningAppInfo> = BTreeMap::new();
    for name in platform::list_running_app_names() {
        map.entry(name.clone()).or_insert(RunningAppInfo {
            name,
            seen_in_proxy: false,
            device_label: None,
            device_kind: None,
        });
    }
    if let Some(rt) = state.proxy.lock().as_ref() {
        for seen in &rt.ctx.store.lock().seen_apps {
            let entry = map.entry(seen.clone()).or_insert(RunningAppInfo {
                name: seen.clone(),
                seen_in_proxy: true,
                device_label: None,
                device_kind: None,
            });
            entry.seen_in_proxy = true;
        }
        // Merge passively tracked external LAN devices even if HTTPS CONNECT was passthrough
        for dev in rt.ctx.lan_devices.lock().values() {
            let label = (!dev.device_label.is_empty()).then(|| dev.device_label.clone());
            let kind = (!dev.device_kind.is_empty()).then(|| dev.device_kind.clone());
            let entry = map
                .entry(dev.client_app.clone())
                .or_insert(RunningAppInfo {
                    name: dev.client_app.clone(),
                    seen_in_proxy: true,
                    device_label: label.clone(),
                    device_kind: kind.clone(),
                });
            entry.seen_in_proxy = true;
            entry.device_label = label;
            entry.device_kind = kind;
        }
    }
    let mut list: Vec<RunningAppInfo> = map.into_values().collect();
    list.sort_by(|a, b| {
        b.seen_in_proxy
            .cmp(&a.seen_in_proxy)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    list
}

#[tauri::command]
pub fn proxy_save_body_to_file(
    state: tauri::State<'_, AppState>,
    id: String,
    side: String,
    target_path: String,
) -> Result<u64, String> {
    save_body_to_file_internal(&state, &id, &side, &target_path)
}

#[tauri::command]
pub fn proxy_clear_exchanges(app: AppHandle, state: tauri::State<'_, AppState>) -> ProxyStatus {
    clear_exchanges_internal(&app, &state)
}

#[tauri::command]
pub async fn proxy_replay_request(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    request: ProxyReplayRequest,
) -> Result<ProxyExchangeSummary, String> {
    replay_request_internal(&app, &state, request).await
}

#[tauri::command]
pub fn proxy_exchange_to_note(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<crate::models::NoteItem, String> {
    exchange_to_note_internal(&app, &state, &id)
}

#[tauri::command]
pub fn proxy_install_ca(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<ProxyStatus, String> {
    let config_dir = state.storage.read().proxy_config_dir();
    let ca = CertificateAuthority::load_or_create(&config_dir)?;
    platform::install_root_ca(&ca.cert_path)?;
    let trusted = platform::is_root_ca_trusted(&ca.fingerprint);
    if trusted {
        // Auto-enable HTTPS decryption once Root CA is installed & trusted
        let updated_settings = {
            let mut all = state.settings.write();
            all.proxy.decrypt_https = true;
            let path = state.storage.read().settings_path();
            let _ = crate::modules::settings::write_settings_to_disk(&path, &all);
            all.clone()
        };
        if let Some(rt) = state.proxy.lock().as_ref() {
            rt.ctx.ca_trusted.store(true, Ordering::Relaxed);
            rt.ctx.settings.write().decrypt_https = true;
        }
        let _ = app.emit("settings-changed", &updated_settings);
    }
    let status = build_status(&state);
    let _ = app.emit("proxy-status-changed", &status);
    Ok(status)
}

#[tauri::command]
pub fn proxy_reset_ca(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<ProxyStatus, String> {
    let _ = platform::uninstall_root_ca();
    let config_dir = state.storage.read().proxy_config_dir();
    let _ = CertificateAuthority::regenerate(&config_dir)?;
    let updated_settings = {
        let mut all = state.settings.write();
        all.proxy.decrypt_https = false;
        let path = state.storage.read().settings_path();
        let _ = crate::modules::settings::write_settings_to_disk(&path, &all);
        all.clone()
    };
    if let Some(rt) = state.proxy.lock().as_ref() {
        rt.ctx.ca_trusted.store(false, Ordering::Relaxed);
        rt.ctx.settings.write().decrypt_https = false;
    }
    let _ = app.emit("settings-changed", &updated_settings);
    let status = build_status(&state);
    let _ = app.emit("proxy-status-changed", &status);
    Ok(status)
}

#[tauri::command]
pub fn proxy_list_rule_groups(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<ProxyRuleGroup>, String> {
    state.db().ensure_default_proxy_group()
}

#[tauri::command]
pub fn proxy_upsert_rule_group(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    group: ProxyRuleGroup,
) -> Result<ProxyRuleGroup, String> {
    upsert_rule_group_internal(&app, &state, group)
}

#[tauri::command]
pub fn proxy_delete_rule_group(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    delete_rule_group_internal(&app, &state, &id)
}

#[tauri::command]
pub fn proxy_list_rules(
    state: tauri::State<'_, AppState>,
    group_id: Option<String>,
) -> Result<Vec<ProxyRule>, String> {
    state.db().list_proxy_rules(group_id.as_deref())
}

#[tauri::command]
pub fn proxy_upsert_rule(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    rule: ProxyRule,
) -> Result<ProxyRule, String> {
    upsert_rule_internal(&app, &state, rule)
}

#[tauri::command]
pub fn proxy_delete_rule(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    delete_rule_internal(&app, &state, &id)
}

#[tauri::command]
pub fn proxy_get_filter_config(
    state: tauri::State<'_, AppState>,
) -> Result<ProxyFilterConfig, String> {
    state.db().get_proxy_filter_config()
}

pub fn save_filter_config_internal(
    app: &AppHandle,
    state: &AppState,
    config: ProxyFilterConfig,
) -> Result<ProxyFilterConfig, String> {
    state.db().save_proxy_filter_config(&config)?;
    if let Some(rt) = state.proxy.lock().as_ref() {
        *rt.ctx.filter.write() = config.clone();
    }
    let _ = app.emit("proxy-filter-changed", &config);
    Ok(config)
}

#[tauri::command]
pub fn proxy_save_filter_config(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    config: ProxyFilterConfig,
) -> Result<ProxyFilterConfig, String> {
    save_filter_config_internal(&app, &state, config)
}

#[tauri::command]
pub fn proxy_get_fault_config(
    state: tauri::State<'_, AppState>,
) -> Result<ProxyFaultConfig, String> {
    state.db().get_proxy_fault_config()
}

#[tauri::command]
pub fn proxy_save_fault_config(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    config: ProxyFaultConfig,
) -> Result<ProxyFaultConfig, String> {
    save_fault_config_internal(&app, &state, config)
}

#[tauri::command]
pub fn proxy_list_running_apps(state: tauri::State<'_, AppState>) -> Vec<RunningAppInfo> {
    list_running_apps_internal(&state)
}
