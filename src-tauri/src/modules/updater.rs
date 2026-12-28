use crate::models::UpdateStatus;
use crate::state::{tr, AppState};
use chrono::Utc;
use parking_lot::Mutex;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
#[cfg(target_os = "macos")]
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

const REPO_SLUG: &str = "emperorduck88/MortisBox";
const LATEST_RELEASE_PAGE: &str = "https://github.com/emperorduck88/MortisBox/releases/latest";
const RELEASES_ATOM_FEED: &str = "https://github.com/emperorduck88/MortisBox/releases.atom";
const PARALLEL_DOWNLOAD_MIN_BYTES: u64 = 512 * 1024;
const PARALLEL_DOWNLOAD_CHUNKS: usize = 4;
const DOWNLOAD_RETRY_ATTEMPTS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
enum SelfProxyBypass {
    UseSystemProxy,
    BypassToDirect,
    BypassToUpstream(String),
}

struct CachedUpdaterClients {
    bypass: SelfProxyBypass,
    system_proxy_snapshot: String,
    no_redirect: reqwest::Client,
    follow_redirect: reqwest::Client,
}

#[cfg(windows)]
fn read_hkcu_internet_settings_snapshot() -> String {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD,
        REG_SZ,
    };

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn query_dword(hkey: HKEY, name: &str) -> Option<u32> {
        let wide_name = to_wide(name);
        let mut val: u32 = 0;
        let mut val_len: u32 = std::mem::size_of::<u32>() as u32;
        let mut val_type = REG_DWORD;
        let status = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(wide_name.as_ptr()),
                None,
                Some(&mut val_type),
                Some((&mut val as *mut u32).cast::<u8>()),
                Some(&mut val_len),
            )
        };
        if status.is_ok() {
            Some(val)
        } else {
            None
        }
    }

    fn query_string(hkey: HKEY, name: &str) -> Option<String> {
        let wide_name = to_wide(name);
        let mut buf_len: u32 = 0;
        let mut val_type = REG_SZ;
        let status = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(wide_name.as_ptr()),
                None,
                Some(&mut val_type),
                None,
                Some(&mut buf_len),
            )
        };
        if status.is_err() || buf_len == 0 {
            return None;
        }
        let mut buf: Vec<u8> = vec![0; buf_len as usize];
        let status = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(wide_name.as_ptr()),
                None,
                Some(&mut val_type),
                Some(buf.as_mut_ptr()),
                Some(&mut buf_len),
            )
        };
        if status.is_err() {
            return None;
        }
        let u16_slice: &[u16] =
            unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u16>(), buf.len() / 2) };
        let end = u16_slice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(u16_slice.len());
        Some(String::from_utf16_lossy(&u16_slice[..end]))
    }

    let subkey = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
    let mut hkey = HKEY::default();
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), 0, KEY_READ, &mut hkey) };
    if status.is_err() {
        return String::new();
    }
    let enable = query_dword(hkey, "ProxyEnable").unwrap_or(0);
    let server = query_string(hkey, "ProxyServer").unwrap_or_default();
    let override_list = query_string(hkey, "ProxyOverride").unwrap_or_default();
    let auto_config = query_string(hkey, "AutoConfigURL").unwrap_or_default();
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    format!("{enable}|{server}|{override_list}|{auto_config}")
}

fn snapshot_system_proxy() -> String {
    let mut parts = Vec::with_capacity(9);
    for key in [
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
    ] {
        parts.push(std::env::var(key).unwrap_or_default());
    }
    #[cfg(windows)]
    {
        parts.push(read_hkcu_internet_settings_snapshot());
    }
    parts.join("\x1f")
}

static UPDATER_CLIENTS: OnceLock<Mutex<Option<CachedUpdaterClients>>> = OnceLock::new();

fn resolve_self_proxy_bypass(app: &AppHandle) -> SelfProxyBypass {
    let state = app.state::<AppState>();
    let guard = state.proxy.lock();
    if let Some(rt) = guard.as_ref() {
        // Avoid routing self-update traffic through MortisBox's own local MITM capture proxy
        if rt.system_proxy_enabled && rt.server.is_some() {
            return match rt.ctx.upstream_url.read().clone() {
                Some(upstream) if !upstream.trim().is_empty() => {
                    SelfProxyBypass::BypassToUpstream(upstream)
                }
                _ => SelfProxyBypass::BypassToDirect,
            };
        }
    }
    SelfProxyBypass::UseSystemProxy
}

fn build_reqwest_client(
    bypass: &SelfProxyBypass,
    redirect: reqwest::redirect::Policy,
    connect_timeout: Duration,
    timeout: Duration,
    pool_max_idle: usize,
) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .redirect(redirect)
        .tcp_nodelay(true)
        .pool_max_idle_per_host(pool_max_idle)
        .connect_timeout(connect_timeout)
        .timeout(timeout)
        .user_agent(format!("MortisBox/{}", current_app_version()));

    match bypass {
        SelfProxyBypass::UseSystemProxy => {}
        SelfProxyBypass::BypassToDirect => {
            builder = builder.no_proxy();
        }
        SelfProxyBypass::BypassToUpstream(upstream) => {
            builder = builder.no_proxy();
            if let Ok(proxy) = reqwest::Proxy::all(upstream) {
                builder = builder.proxy(proxy);
            }
        }
    }

    builder.build().map_err(|e| e.to_string())
}

fn get_updater_clients(app: &AppHandle) -> Result<(reqwest::Client, reqwest::Client), String> {
    let bypass = resolve_self_proxy_bypass(app);
    let system_proxy_snapshot = snapshot_system_proxy();
    let cache = UPDATER_CLIENTS.get_or_init(|| Mutex::new(None));
    let mut guard = cache.lock();
    if let Some(existing) = guard.as_ref() {
        if existing.bypass == bypass && existing.system_proxy_snapshot == system_proxy_snapshot {
            return Ok((existing.no_redirect.clone(), existing.follow_redirect.clone()));
        }
    }

    let no_redirect = build_reqwest_client(
        &bypass,
        reqwest::redirect::Policy::none(),
        Duration::from_secs(8),
        Duration::from_secs(12),
        2,
    )?;
    let follow_redirect = build_reqwest_client(
        &bypass,
        reqwest::redirect::Policy::limited(10),
        Duration::from_secs(12),
        Duration::from_secs(300),
        6,
    )?;

    *guard = Some(CachedUpdaterClients {
        bypass,
        system_proxy_snapshot,
        no_redirect: no_redirect.clone(),
        follow_redirect: follow_redirect.clone(),
    });
    Ok((no_redirect, follow_redirect))
}

pub fn current_app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn default_update_status() -> UpdateStatus {
    UpdateStatus {
        current_version: current_app_version().to_string(),
        latest_version: None,
        latest_tag: None,
        building_version: None,
        has_update: false,
        badge_visible: false,
        checking: false,
        updating: false,
        download_percent: 0.0,
        downloaded_bytes: 0,
        total_bytes: None,
        download_speed_bps: 0,
        stage: "idle".to_string(),
        error_message: None,
        release_url: LATEST_RELEASE_PAGE.to_string(),
        download_url: None,
        install_kind: detect_install_kind().to_string(),
        last_checked_at: None,
    }
}

pub fn detect_install_kind() -> &'static str {
    #[cfg(windows)]
    {
        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                // NSIS installer places uninstall.exe right beside MortisBox.exe
                if exe_dir.join("uninstall.exe").is_file() {
                    return "windows_installer";
                }
                // Check writability of exe directory (MSI / Program Files is read-only)
                let probe = exe_dir.join(".mortisbox_update_probe");
                if fs::write(&probe, b"ok").is_ok() {
                    let _ = fs::remove_file(&probe);
                    return "windows_portable";
                }
                return "windows_installer";
            }
        }
        "windows_portable"
    }
    #[cfg(target_os = "macos")]
    {
        if resolve_macos_app_bundle().is_some() {
            "macos_app"
        } else {
            "unsupported"
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        "unsupported"
    }
}

#[cfg(target_os = "macos")]
fn resolve_macos_app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    for anc in exe.ancestors() {
        if anc.extension().and_then(|e| e.to_str()) == Some("app") {
            return Some(anc.to_path_buf());
        }
    }
    None
}

fn parse_tag_from_location(location: &str) -> Option<String> {
    let trimmed = location.trim();
    let (_, after_tag) = trimmed.rsplit_once("/tag/")?;
    let clean = after_tag
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_end_matches('/')
        .trim();
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_string())
    }
}

fn parse_semver(raw: &str) -> Option<((u64, u64, u64), Option<String>)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let (core, pre) = match trimmed.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (trimmed, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some(((major, minor, patch), pre))
}

fn compare_prerelease(cur: &str, lat: &str) -> std::cmp::Ordering {
    let mut c_parts = cur.split('.');
    let mut l_parts = lat.split('.');
    loop {
        match (c_parts.next(), l_parts.next()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(c), Some(l)) => {
                let ord = match (c.parse::<u64>(), l.parse::<u64>()) {
                    (Ok(cn), Ok(ln)) => cn.cmp(&ln),
                    (Ok(_), Err(_)) => std::cmp::Ordering::Less,
                    (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
                    (Err(_), Err(_)) => c.cmp(l),
                };
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Returns true if `latest` is strictly newer than `current` using semantic version rules.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let (Some((cur_core, cur_pre)), Some((lat_core, lat_pre))) =
        (parse_semver(current), parse_semver(latest))
    else {
        return false;
    };
    if lat_core != cur_core {
        return lat_core > cur_core;
    }
    match (cur_pre, lat_pre) {
        // Stable release is newer than a pre-release of the same core version
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (None, None) => false,
        (Some(c), Some(l)) => compare_prerelease(&c, &l) == std::cmp::Ordering::Less,
    }
}

fn build_download_url_for_version(
    tag: &str,
    asset_ver: &str,
    install_kind: &str,
) -> Option<String> {
    if asset_ver.is_empty() {
        return None;
    }
    let asset_name = match install_kind {
        "windows_portable" => format!("MortisBox_{asset_ver}_x64-portable.zip"),
        "windows_installer" => format!("MortisBox_{asset_ver}_x64-setup.exe"),
        "macos_app" => {
            let arch = if cfg!(target_arch = "aarch64") {
                "aarch64"
            } else {
                "x64"
            };
            format!("MortisBox_{asset_ver}_{arch}.dmg")
        }
        _ => return None,
    };
    Some(format!(
        "https://github.com/{REPO_SLUG}/releases/download/{tag}/{asset_name}"
    ))
}

fn build_download_url(tag: &str, install_kind: &str) -> Option<String> {
    let tag_ver = tag.trim_start_matches(['v', 'V']);
    build_download_url_for_version(tag, tag_ver, install_kind)
}

fn build_fallback_download_url(tag: &str, install_kind: &str) -> Option<String> {
    let tag_ver = tag.trim_start_matches(['v', 'V']);
    let (base_ver, _) = tag_ver.split_once('-')?;
    build_download_url_for_version(tag, base_ver, install_kind)
}

/// Extract all `/releases/tag/<tag>` links from GitHub's public `releases.atom` feed
/// (includes both stable releases and pre-releases; excludes drafts), deduplicated and
/// sorted from highest to lowest semantic version.
fn parse_sorted_tags_from_atom(xml: &str) -> Vec<String> {
    const MARKER: &str = "/releases/tag/";
    let mut tags: Vec<String> = Vec::new();
    let mut rest = xml;

    while let Some(idx) = rest.find(MARKER) {
        let after = &rest[idx + MARKER.len()..];
        let end = after
            .find(['"', '\'', '<', '>', '?', '#', ' ', '\t', '\r', '\n'])
            .unwrap_or(after.len());
        let candidate = after[..end].trim().trim_end_matches('/');
        if !candidate.is_empty()
            && parse_semver(candidate).is_some()
            && !tags.iter().any(|t| t == candidate)
        {
            tags.push(candidate.to_string());
        }
        rest = &after[end..];
    }

    tags.sort_by(|a, b| {
        if is_newer_version(a, b) {
            std::cmp::Ordering::Greater
        } else if is_newer_version(b, a) {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Equal
        }
    });
    tags
}

/// Resolve the latest release tag via GitHub's web 302 redirect (zero API calls, no 60/hr rate limit).
async fn fetch_latest_release_tag(client: &reqwest::Client) -> Result<String, String> {
    // Try lightweight HEAD first; fall back to GET (still no redirect) if a proxy blocks HEAD
    let resp = match client.head(LATEST_RELEASE_PAGE).send().await {
        Ok(r) if r.headers().contains_key(reqwest::header::LOCATION) => r,
        _ => client
            .get(LATEST_RELEASE_PAGE)
            .send()
            .await
            .map_err(|e| format!("{}: {e}", tr("无法连接 GitHub 检查更新", "Failed to reach GitHub")))?,
    };

    if let Some(loc) = resp
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(tag) = parse_tag_from_location(loc) {
            return Ok(tag);
        }
    }

    Err(tr(
        "未能解析最新版本号，请稍后重试",
        "Could not resolve latest release version, please retry later",
    )
    .to_string())
}

/// Resolve candidate published release tags (including pre-releases/betas) sorted highest-first
/// via GitHub's public Atom feed (zero REST API calls, no 60/hr anonymous rate limit).
async fn fetch_candidate_prerelease_tags(
    follow_client: &reqwest::Client,
    no_redirect_client: &reqwest::Client,
) -> Result<Vec<String>, String> {
    let resp = follow_client
        .get(RELEASES_ATOM_FEED)
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .map_err(|e| format!("{}: {e}", tr("无法连接 GitHub 检查更新", "Failed to reach GitHub")))?;

    if resp.status().is_success() {
        if let Ok(body) = resp.text().await {
            let tags = parse_sorted_tags_from_atom(&body);
            if !tags.is_empty() {
                return Ok(tags);
            }
        }
    }

    // Fallback to stable latest redirect if Atom feed is unavailable
    fetch_latest_release_tag(no_redirect_client)
        .await
        .map(|tag| vec![tag])
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AssetAvailability {
    Ready(String),
    Building,
    Unsupported,
}


#[derive(Debug, Clone, PartialEq, Eq)]
struct UpdateResolution {
    tag: String,
    availability: Option<AssetAvailability>,
    building_version: Option<String>,
}

/// Probe candidate tags (highest semver first) and select the highest version that is
/// already downloadable, recording the newest still-building tag if one was skipped.
async fn select_best_update_candidate<F, Fut>(
    candidates: Vec<String>,
    current_ver: &str,
    mut probe: F,
) -> Option<UpdateResolution>
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = AssetAvailability>,
{
    let highest_seen = candidates.first()?.clone();
    let newer: Vec<String> = candidates
        .into_iter()
        .filter(|tag| is_newer_version(current_ver, tag.trim_start_matches(['v', 'V'])))
        .collect();

    if newer.is_empty() {
        return Some(UpdateResolution {
            tag: highest_seen,
            availability: None,
            building_version: None,
        });
    }

    let mut first_building_tag: Option<String> = None;
    for tag in newer {
        match probe(tag.clone()).await {
            AssetAvailability::Building => {
                if first_building_tag.is_none() {
                    first_building_tag = Some(tag);
                }
            }
            avail => {
                let building_version = first_building_tag
                    .map(|t| t.trim_start_matches(['v', 'V']).to_string());
                return Some(UpdateResolution {
                    tag,
                    availability: Some(avail),
                    building_version,
                });
            }
        }
    }

    first_building_tag.map(|tag| UpdateResolution {
        tag,
        availability: Some(AssetAvailability::Building),
        building_version: None,
    })
}

async fn probe_asset_url(client: &reqwest::Client, url: &str) -> Option<bool> {
    let resp = client
        .head(url)
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .ok()?;
    let status = resp.status();
    if status.is_success() || status.is_redirection() {
        return Some(true);
    }
    if status == reqwest::StatusCode::NOT_FOUND {
        return Some(false);
    }
    // Some proxies reject HEAD (e.g. 405/501); treat as unknown so normal download still works
    None
}

async fn resolve_available_download_url(
    client: &reqwest::Client,
    tag: &str,
    install_kind: &str,
) -> AssetAvailability {
    let Some(primary) = build_download_url(tag, install_kind) else {
        return AssetAvailability::Unsupported;
    };
    let fallback = build_fallback_download_url(tag, install_kind);

    match probe_asset_url(client, &primary).await {
        Some(true) => AssetAvailability::Ready(primary),
        Some(false) => {
            if let Some(fb) = fallback {
                match probe_asset_url(client, &fb).await {
                    Some(true) => AssetAvailability::Ready(fb),
                    Some(false) => AssetAvailability::Building,
                    None => AssetAvailability::Ready(primary),
                }
            } else {
                AssetAvailability::Building
            }
        }
        None => AssetAvailability::Ready(primary),
    }
}

fn emit_update_status(app: &AppHandle, status: &UpdateStatus) {
    let _ = app.emit("update-status-changed", status);
}

/// Spawn a silent one-shot background update check shortly after startup.
pub fn spawn_startup_update_check(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let _ = run_update_check(&app, true).await;
        loop {
            tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
            if app.state::<AppState>().settings.read().auto_silent_update {
                let _ = run_update_check(&app, true).await;
            }
        }
    });
}

async fn run_update_check(app: &AppHandle, silent: bool) -> Result<UpdateStatus, String> {
    let state = app.state::<AppState>();
    {
        let mut st = state.update_status.lock();
        if st.updating || st.checking {
            return Ok(st.clone());
        }
        st.checking = true;
        st.stage = "checking".to_string();
        st.error_message = None;
        let snapshot = st.clone();
        drop(st);
        emit_update_status(app, &snapshot);
    }

    let include_prerelease = state.settings.read().include_prerelease;
    let install_kind = detect_install_kind().to_string();
    let resolution = async {
        let (no_redirect_client, follow_redirect_client) = get_updater_clients(app)?;
        let candidates = if include_prerelease {
            fetch_candidate_prerelease_tags(&follow_redirect_client, &no_redirect_client).await?
        } else {
            vec![fetch_latest_release_tag(&no_redirect_client).await?]
        };
        select_best_update_candidate(candidates, current_app_version(), |tag| {
            let client = no_redirect_client.clone();
            let kind = install_kind.clone();
            async move { resolve_available_download_url(&client, &tag, &kind).await }
        })
        .await
        .ok_or_else(|| {
            tr(
                "未能解析最新版本号，请稍后重试",
                "Could not resolve latest release version, please retry later",
            )
            .to_string()
        })
    }
    .await;
    let auto_install = {
        let settings = state.settings.read();
        settings.auto_silent_update && settings.include_prerelease == include_prerelease
    };
    let now = Utc::now().timestamp_millis();

    let mut st = state.update_status.lock();
    st.checking = false;
    st.last_checked_at = Some(now);

    // A one-click install may have started while this (e.g. silent on-mount) check was in flight.
    // Never clobber the in-progress download/install stage, otherwise the UI shows a full bar
    // with "installing" while the download is actually still running in the background.
    if st.updating {
        let snapshot = st.clone();
        drop(st);
        emit_update_status(app, &snapshot);
        return Ok(snapshot);
    }

    match resolution {
        Ok(UpdateResolution {
            tag,
            availability: asset_check,
            building_version,
        }) => {
            let latest_ver = tag.trim_start_matches(['v', 'V']).to_string();
            let has_update = is_newer_version(&st.current_version, &latest_ver);
            st.latest_tag = Some(tag.clone());
            st.latest_version = Some(latest_ver);
            st.building_version = building_version;
            st.has_update = has_update;
            st.install_kind = install_kind;
            st.release_url = format!("https://github.com/{REPO_SLUG}/releases/tag/{tag}");
            st.error_message = None;

            if has_update {
                match asset_check {
                    Some(AssetAvailability::Ready(url)) => {
                        st.download_url = Some(url);
                        st.stage = "available".to_string();
                        if silent {
                            let dismissed = state.update_badge_dismissed_tag.lock().clone();
                            st.badge_visible = dismissed.as_deref() != Some(tag.as_str());
                        } else {
                            // User manually triggered check inside Settings; badge stays hidden
                            *state.update_badge_dismissed_tag.lock() = Some(tag);
                            st.badge_visible = false;
                        }
                    }
                    Some(AssetAvailability::Building) => {
                        st.download_url = None;
                        st.stage = "building".to_string();
                        st.badge_visible = false;
                    }
                    _ => {
                        st.download_url = None;
                        st.stage = "available".to_string();
                        if silent {
                            let dismissed = state.update_badge_dismissed_tag.lock().clone();
                            st.badge_visible = dismissed.as_deref() != Some(tag.as_str());
                        } else {
                            *state.update_badge_dismissed_tag.lock() = Some(tag);
                            st.badge_visible = false;
                        }
                    }
                }
            } else {
                st.download_url = None;
                st.stage = "up_to_date".to_string();
                st.badge_visible = false;
            }

            let automatic = auto_install && has_update && st.download_url.is_some();
            if automatic {
                begin_download(&mut st);
            }
            let snapshot = st.clone();
            drop(st);
            emit_update_status(app, &snapshot);
            if automatic {
                let app = app.clone();
                let release = snapshot.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = install_release(app, release, true).await;
                });
            }
            Ok(snapshot)
        }
        Err(err) => {
            if silent {
                st.stage = if st.has_update {
                    "available".to_string()
                } else {
                    "idle".to_string()
                };
                st.error_message = None;
                if !st.has_update {
                    st.building_version = None;
                }
            } else {
                st.stage = "error".to_string();
                st.error_message = Some(err.clone());
            }
            let snapshot = st.clone();
            drop(st);
            emit_update_status(app, &snapshot);
            if silent {
                Ok(snapshot)
            } else {
                Err(err)
            }
        }
    }
}

fn compute_byte_ranges(total_len: u64, chunks: usize) -> Vec<(u64, u64)> {
    if total_len == 0 || chunks <= 1 {
        return if total_len == 0 {
            Vec::new()
        } else {
            vec![(0, total_len - 1)]
        };
    }
    let chunk_count = chunks.min(total_len as usize);
    let base = total_len / chunk_count as u64;
    let rem = total_len % chunk_count as u64;
    let mut ranges = Vec::with_capacity(chunk_count);
    let mut start = 0u64;
    for i in 0..chunk_count {
        let len = base + if (i as u64) < rem { 1 } else { 0 };
        let end = start + len - 1;
        ranges.push((start, end));
        start = end + 1;
    }
    ranges
}

fn emit_download_progress(
    app: &AppHandle,
    downloaded: u64,
    total: Option<u64>,
    started_at: Instant,
    force: bool,
    last_emit: &mut Instant,
    last_pct: &mut f32,
) {
    let pct = match total {
        Some(t) if t > 0 => ((downloaded as f64 / t as f64) * 100.0).min(100.0) as f32,
        _ => 0.0,
    };
    if !force && last_emit.elapsed() < Duration::from_millis(120) && (pct - *last_pct).abs() < 1.5 {
        return;
    }
    *last_emit = Instant::now();
    *last_pct = pct;
    let elapsed_secs = started_at.elapsed().as_secs_f64();
    let speed_bps = if elapsed_secs >= 0.15 {
        (downloaded as f64 / elapsed_secs).round().max(0.0) as u64
    } else {
        0
    };
    let state = app.state::<AppState>();
    let snapshot = {
        let mut st = state.update_status.lock();
        if st.updating && st.stage != "downloading" && st.stage != "extracting" && st.stage != "installing" {
            st.stage = "downloading".to_string();
        }
        st.download_percent = pct;
        st.downloaded_bytes = downloaded;
        st.total_bytes = total;
        st.download_speed_bps = speed_bps;
        st.clone()
    };
    emit_update_status(app, &snapshot);
}

struct CdnProbe {
    final_url: String,
    total_bytes: Option<u64>,
    supports_range: bool,
}

async fn probe_cdn_download_target(client: &reqwest::Client, url: &str) -> Option<CdnProbe> {
    let resp = client
        .head(url)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let final_url = resp.url().to_string();
    let total_bytes = resp
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&n| n > 0);
    let supports_range = resp
        .headers()
        .get(reqwest::header::ACCEPT_RANGES)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("bytes"))
        .unwrap_or(false);
    Some(CdnProbe {
        final_url,
        total_bytes,
        supports_range,
    })
}

struct ParallelDownloadCtx {
    app: AppHandle,
    client: reqwest::Client,
    url: String,
    total: u64,
    started_at: Instant,
    progress_counter: AtomicU64,
    progress_state: Mutex<(Instant, f32)>,
}

async fn download_range_part(
    ctx: &ParallelDownloadCtx,
    part_path: &Path,
    start: u64,
    end: u64,
) -> Result<(), String> {
    let expected_len = end - start + 1;
    let range_header = format!("bytes={start}-{end}");
    let mut last_err = String::new();

    for attempt in 0..DOWNLOAD_RETRY_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(350 * attempt as u64)).await;
        }
        let mut added: u64 = 0;
        let res: Result<(), String> = async {
            let mut resp = ctx
                .client
                .get(&ctx.url)
                .header(reqwest::header::RANGE, &range_header)
                .send()
                .await
                .map_err(|e| format!("{}: {e}", tr("下载更新包失败", "Failed to download update")))?;

            if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
                return Err(format!("range_unsupported: HTTP {}", resp.status().as_u16()));
            }

            let mut file = File::create(part_path).map_err(|e| e.to_string())?;
            while let Some(chunk) = resp
                .chunk()
                .await
                .map_err(|e| format!("{}: {e}", tr("下载中断", "Download interrupted")))?
            {
                file.write_all(&chunk).map_err(|e| e.to_string())?;
                let len = chunk.len() as u64;
                added += len;
                let total_dl = ctx.progress_counter.fetch_add(len, Ordering::Relaxed) + len;
                let (mut last_emit, mut last_pct) = *ctx.progress_state.lock();
                if last_emit.elapsed() >= Duration::from_millis(120) {
                    emit_download_progress(
                        &ctx.app,
                        total_dl,
                        Some(ctx.total),
                        ctx.started_at,
                        false,
                        &mut last_emit,
                        &mut last_pct,
                    );
                    *ctx.progress_state.lock() = (last_emit, last_pct);
                }
            }
            file.flush().map_err(|e| e.to_string())?;
            if added != expected_len {
                return Err(format!(
                    "{} ({added}/{expected_len})",
                    tr("分片大小不匹配", "Range chunk size mismatch")
                ));
            }
            Ok(())
        }
        .await;

        match res {
            Ok(()) => return Ok(()),
            Err(err) => {
                if added > 0 {
                    ctx.progress_counter.fetch_sub(added, Ordering::Relaxed);
                }
                let _ = fs::remove_file(part_path);
                if err.starts_with("range_unsupported:") {
                    return Err(err);
                }
                last_err = err;
            }
        }
    }

    Err(last_err)
}

async fn download_parallel_ranges(
    app: &AppHandle,
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    total: u64,
    started_at: Instant,
) -> Result<u64, String> {
    let ranges = compute_byte_ranges(total, PARALLEL_DOWNLOAD_CHUNKS);
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    let part_paths: Vec<std::path::PathBuf> = (0..ranges.len())
        .map(|i| parent.join(format!("update.part.{i}")))
        .collect();

    let ctx = Arc::new(ParallelDownloadCtx {
        app: app.clone(),
        client: client.clone(),
        url: url.to_string(),
        total,
        started_at,
        progress_counter: AtomicU64::new(0),
        progress_state: Mutex::new((Instant::now(), -1.0f32)),
    });

    let mut handles = Vec::with_capacity(ranges.len());
    for (idx, (start, end)) in ranges.into_iter().enumerate() {
        let ctx_c = Arc::clone(&ctx);
        let part_c = part_paths[idx].clone();
        handles.push(tauri::async_runtime::spawn(async move {
            download_range_part(&ctx_c, &part_c, start, end).await
        }));
    }

    let mut first_err: Option<String> = None;
    for handle in handles {
        match handle.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(e.to_string());
                }
            }
        }
    }

    if let Some(err) = first_err {
        for p in &part_paths {
            let _ = fs::remove_file(p);
        }
        return Err(err);
    }

    let mut out = File::create(dest).map_err(|e| e.to_string())?;
    let mut assembled = 0u64;
    for p in &part_paths {
        let mut part = File::open(p).map_err(|e| e.to_string())?;
        assembled += std::io::copy(&mut part, &mut out).map_err(|e| e.to_string())?;
        let _ = fs::remove_file(p);
    }
    out.flush().map_err(|e| e.to_string())?;
    if assembled != total {
        return Err(tr(
            "下载的更新包不完整或无效",
            "Downloaded update package appears incomplete or invalid",
        )
        .to_string());
    }
    Ok(assembled)
}

async fn download_single_stream(
    app: &AppHandle,
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    started_at: Instant,
) -> Result<(u64, Option<u64>), String> {
    let mut last_err = String::new();

    for attempt in 0..DOWNLOAD_RETRY_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(400 * attempt as u64)).await;
        }

        let res: Result<(u64, Option<u64>), String> = async {
            let mut resp = client
                .get(url)
                .send()
                .await
                .map_err(|e| format!("{}: {e}", tr("下载更新包失败", "Failed to download update")))?;

            if !resp.status().is_success() {
                return Err(format!(
                    "{} (HTTP {})",
                    tr("下载更新包失败", "Failed to download update"),
                    resp.status().as_u16()
                ));
            }

            let total = resp.content_length().filter(|&n| n > 0);
            let mut file = File::create(dest).map_err(|e| e.to_string())?;
            let mut downloaded: u64 = 0;
            let mut last_emit = Instant::now();
            let mut last_pct: f32 = -1.0;

            while let Some(chunk) = resp
                .chunk()
                .await
                .map_err(|e| format!("{}: {e}", tr("下载中断", "Download interrupted")))?
            {
                file.write_all(&chunk).map_err(|e| e.to_string())?;
                downloaded += chunk.len() as u64;
                emit_download_progress(
                    app,
                    downloaded,
                    total,
                    started_at,
                    false,
                    &mut last_emit,
                    &mut last_pct,
                );
            }

            file.flush().map_err(|e| e.to_string())?;
            if let Some(t) = total {
                if downloaded != t {
                    return Err(tr(
                        "下载的更新包不完整或无效",
                        "Downloaded update package appears incomplete or invalid",
                    )
                    .to_string());
                }
            }
            Ok((downloaded, total))
        }
        .await;

        match res {
            Ok(ok) => return Ok(ok),
            Err(err) => {
                let _ = fs::remove_file(dest);
                if err.contains("HTTP 404") {
                    return Err(err);
                }
                last_err = err;
            }
        }
    }

    Err(last_err)
}

async fn download_to_file_with_progress(
    app: &AppHandle,
    url: &str,
    dest: &Path,
) -> Result<u64, String> {
    let (_, client) = get_updater_clients(app)?;
    let started_at = Instant::now();

    let (downloaded, total) = if let Some(probe) = probe_cdn_download_target(&client, url).await {
        if probe.supports_range {
            if let Some(total_bytes) = probe
                .total_bytes
                .filter(|&n| n >= PARALLEL_DOWNLOAD_MIN_BYTES)
            {
                match download_parallel_ranges(
                    app,
                    &client,
                    &probe.final_url,
                    dest,
                    total_bytes,
                    started_at,
                )
                .await
                {
                    Ok(bytes) => (bytes, Some(total_bytes)),
                    Err(_) => {
                        download_single_stream(app, &client, &probe.final_url, dest, started_at)
                            .await?
                    }
                }
            } else {
                download_single_stream(app, &client, &probe.final_url, dest, started_at).await?
            }
        } else {
            download_single_stream(app, &client, &probe.final_url, dest, started_at).await?
        }
    } else {
        download_single_stream(app, &client, url, dest, started_at).await?
    };

    if downloaded < 100 * 1024 {
        return Err(tr(
            "下载的更新包不完整或无效",
            "Downloaded update package appears incomplete or invalid",
        )
        .to_string());
    }

    let mut last_emit = Instant::now();
    let mut last_pct = 0.0;
    emit_download_progress(
        app,
        downloaded,
        total.or(Some(downloaded)),
        started_at,
        true,
        &mut last_emit,
        &mut last_pct,
    );

    Ok(downloaded)
}

#[cfg(windows)]
fn verify_pe_header(path: &Path) -> Result<(), String> {
    let data = fs::read(path).map_err(|e| e.to_string())?;
    if data.len() < 100 * 1024 || &data[..2] != b"MZ" {
        return Err(tr(
            "更新文件校验失败（无效的可执行文件）",
            "Update verification failed (invalid Windows executable)",
        )
        .to_string());
    }
    Ok(())
}

#[cfg(windows)]
fn extract_portable_exe_from_zip(zip_path: &Path, out_exe: &Path) -> Result<(), String> {
    let file = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| format!("{}: {e}", tr("解压更新包失败", "Failed to extract update zip")))?;

    for idx in 0..archive.len() {
        let mut entry = archive.by_index(idx).map_err(|e| e.to_string())?;
        let name = entry.name().replace('\\', "/");
        let file_name = name.rsplit('/').next().unwrap_or("");
        if file_name.eq_ignore_ascii_case("MortisBox.exe") {
            let mut out = File::create(out_exe).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
            out.flush().map_err(|e| e.to_string())?;
            verify_pe_header(out_exe)?;
            return Ok(());
        }
    }

    Err(tr(
        "更新压缩包中未找到 MortisBox.exe",
        "MortisBox.exe not found inside the portable update zip",
    )
    .to_string())
}

#[cfg(windows)]
fn spawn_windows_hidden_powershell(script_path: &Path, extra_args: &[String]) -> Result<(), String> {
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
    ]);
    cmd.arg(script_path);
    for a in extra_args {
        cmd.arg(a);
    }
    crate::platform::configure_background_command(&mut cmd);
    cmd.spawn()
        .map_err(|e| format!("{}: {e}", tr("启动更新替换进程失败", "Failed to spawn updater helper")))?;
    Ok(())
}

#[cfg(windows)]
fn write_utf8_bom_script(path: &Path, content: &str) -> Result<(), String> {
    let mut bytes = Vec::with_capacity(3 + content.len());
    bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    bytes.extend_from_slice(content.as_bytes());
    fs::write(path, bytes).map_err(|e| e.to_string())
}

#[cfg(windows)]
fn apply_windows_portable_update(
    zip_path: &Path,
    temp_dir: &Path,
    target_exe: &Path,
    silent: bool,
) -> Result<(), String> {
    let new_exe = temp_dir.join("MortisBox.new.exe");
    extract_portable_exe_from_zip(zip_path, &new_exe)?;

    let script_path = temp_dir.join("apply-portable-update.ps1");
    let script = r#"param(
  [int]$OldPid,
  [string]$TargetExe,
  [string]$NewExe,
  [string]$TempDir
)
$ErrorActionPreference = 'Stop'
for ($i = 0; $i -lt 75; $i++) {
  if (-not (Get-Process -Id $OldPid -ErrorAction SilentlyContinue)) { break }
  Start-Sleep -Milliseconds 200
}
Start-Sleep -Milliseconds 350
$BackupExe = "$TargetExe.old"
try {
  if (Test-Path -LiteralPath $BackupExe) {
    Remove-Item -LiteralPath $BackupExe -Force -ErrorAction SilentlyContinue
  }
  Move-Item -LiteralPath $TargetExe -Destination $BackupExe -Force
  try {
    Move-Item -LiteralPath $NewExe -Destination $TargetExe -Force
  } catch {
    if (Test-Path -LiteralPath $BackupExe) {
      Move-Item -LiteralPath $BackupExe -Destination $TargetExe -Force -ErrorAction SilentlyContinue
    }
    throw
  }
  Unblock-File -LiteralPath $TargetExe -ErrorAction SilentlyContinue
  Remove-Item -LiteralPath $BackupExe -Force -ErrorAction SilentlyContinue
} finally {
  if (Test-Path -LiteralPath $TargetExe) {
    Start-Process -FilePath $TargetExe -WorkingDirectory (Split-Path -Parent $TargetExe) #RESTART_ARGS
  }
  Start-Sleep -Seconds 1
  Remove-Item -LiteralPath $TempDir -Recurse -Force -ErrorAction SilentlyContinue
}
"#;
    write_restart_script(&script_path, script, silent)?;

    let pid = std::process::id().to_string();
    spawn_windows_hidden_powershell(
        &script_path,
        &[
            "-OldPid".into(),
            pid,
            "-TargetExe".into(),
            target_exe.to_string_lossy().to_string(),
            "-NewExe".into(),
            new_exe.to_string_lossy().to_string(),
            "-TempDir".into(),
            temp_dir.to_string_lossy().to_string(),
        ],
    )
}

#[cfg(windows)]
fn write_restart_script(path: &Path, script: &str, silent: bool) -> Result<(), String> {
    let args = if silent { "-ArgumentList '--silent-update'" } else { "" };
    write_utf8_bom_script(path, &script.replace("#RESTART_ARGS", args))
}

#[cfg(windows)]
fn apply_windows_installer_update(
    setup_exe: &Path,
    temp_dir: &Path,
    target_exe: &Path,
    silent: bool,
) -> Result<(), String> {
    verify_pe_header(setup_exe)?;

    let script_path = temp_dir.join("apply-installer-update.ps1");
    let script = r#"param(
  [int]$OldPid,
  [string]$SetupExe,
  [string]$TargetExe,
  [string]$TempDir
)
for ($i = 0; $i -lt 75; $i++) {
  if (-not (Get-Process -Id $OldPid -ErrorAction SilentlyContinue)) { break }
  Start-Sleep -Milliseconds 200
}
Start-Sleep -Milliseconds 350
Unblock-File -LiteralPath $SetupExe -ErrorAction SilentlyContinue
try {
  Start-Process -FilePath $SetupExe -ArgumentList '/S' -Wait
} finally {
  if (Test-Path -LiteralPath $TargetExe) {
    Start-Process -FilePath $TargetExe -WorkingDirectory (Split-Path -Parent $TargetExe) #RESTART_ARGS
  }
  Start-Sleep -Seconds 1
  Remove-Item -LiteralPath $TempDir -Recurse -Force -ErrorAction SilentlyContinue
}
"#;
    write_restart_script(&script_path, script, silent)?;

    let pid = std::process::id().to_string();
    spawn_windows_hidden_powershell(
        &script_path,
        &[
            "-OldPid".into(),
            pid,
            "-SetupExe".into(),
            setup_exe.to_string_lossy().to_string(),
            "-TargetExe".into(),
            target_exe.to_string_lossy().to_string(),
            "-TempDir".into(),
            temp_dir.to_string_lossy().to_string(),
        ],
    )
}

#[cfg(target_os = "macos")]
fn apply_macos_dmg_update(dmg_path: &Path, temp_dir: &Path, silent: bool) -> Result<(), String> {
    let target_app = resolve_macos_app_bundle().ok_or_else(|| {
        tr(
            "未检测到当前 .app 运行路径，请前往发布页手动更新",
            "Could not locate current .app bundle; please update from the release page",
        )
        .to_string()
    })?;

    let script_path = temp_dir.join("apply-macos-update.sh");
    let script = r#"#!/usr/bin/env bash
set -euo pipefail
OLD_PID="$1"
DMG_PATH="$2"
TARGET_APP="$3"
TEMP_DIR="$4"
MOUNT_DIR="${TEMP_DIR}/mount"
mkdir -p "$MOUNT_DIR"

cleanup() {
  if mount | grep -Fq "$MOUNT_DIR"; then
    hdiutil detach "$MOUNT_DIR" -quiet || hdiutil detach "$MOUNT_DIR" -force -quiet || true
  fi
  rm -rf "$TEMP_DIR" || true
}
trap cleanup EXIT

for _ in $(seq 1 75); do
  if ! kill -0 "$OLD_PID" 2>/dev/null; then
    break
  fi
  sleep 0.2
done
sleep 0.4

hdiutil attach -nobrowse -readonly -mountpoint "$MOUNT_DIR" "$DMG_PATH" >/dev/null
SRC_APP="${MOUNT_DIR}/MortisBox.app"
if [[ ! -d "$SRC_APP" ]]; then
  exit 1
fi

BACKUP_APP="${TARGET_APP}.old"
rm -rf "$BACKUP_APP" || true
mv "$TARGET_APP" "$BACKUP_APP"
if ditto "$SRC_APP" "$TARGET_APP"; then
  xattr -cr "$TARGET_APP" 2>/dev/null || true
  rm -rf "$BACKUP_APP" || true
else
  rm -rf "$TARGET_APP" || true
  mv "$BACKUP_APP" "$TARGET_APP" || true
  exit 1
fi

if [[ "$5" == silent ]]; then
  open -gj -n "$TARGET_APP" --args --silent-update >/dev/null 2>&1 || true
else
  open -n "$TARGET_APP" >/dev/null 2>&1 || true
fi
"#;
    fs::write(&script_path, script).map_err(|e| e.to_string())?;

    std::process::Command::new("/bin/bash")
        .arg(&script_path)
        .arg(std::process::id().to_string())
        .arg(dmg_path)
        .arg(&target_app)
        .arg(temp_dir)
        .arg(if silent { "silent" } else { "normal" })
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("{}: {e}", tr("启动更新脚本失败", "Failed to spawn updater script")))?;
    Ok(())
}

#[tauri::command]
pub fn get_update_status(state: tauri::State<'_, AppState>) -> UpdateStatus {
    state.update_status.lock().clone()
}

#[tauri::command]
pub fn dismiss_update_badge(app: AppHandle, state: tauri::State<'_, AppState>) -> UpdateStatus {
    let mut st = state.update_status.lock();
    if let Some(tag) = st.latest_tag.clone() {
        *state.update_badge_dismissed_tag.lock() = Some(tag);
    }
    st.badge_visible = false;
    let snapshot = st.clone();
    drop(st);
    emit_update_status(&app, &snapshot);
    snapshot
}

#[tauri::command]
pub async fn check_for_updates(
    app: AppHandle,
    silent: Option<bool>,
) -> Result<UpdateStatus, String> {
    run_update_check(&app, silent.unwrap_or(false)).await
}

#[tauri::command]
pub async fn install_latest_update(app: AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();

    // Ensure we have latest release metadata
    let mut current_st = state.update_status.lock().clone();
    if current_st.updating {
        return Ok(());
    }
    if !current_st.has_update || current_st.download_url.is_none() {
        current_st = run_update_check(&app, false).await?;
    }
    if !current_st.has_update {
        return Err(tr("当前已是最新版本", "You are already on the latest version").to_string());
    }

    if current_st.download_url.is_none() {
        return Err(tr(
            "当前平台暂不支持一键更新，请前往发布页手动下载",
            "One-click update is not supported on this platform; please download from the release page",
        ).to_string());
    }
    {
        let mut st = state.update_status.lock();
        if st.updating || st.latest_tag != current_st.latest_tag {
            return Ok(());
        }
        begin_download(&mut st);
        let snapshot = st.clone();
        drop(st);
        emit_update_status(&app, &snapshot);
    }
    install_release(app, current_st, false).await
}

fn begin_download(st: &mut UpdateStatus) {
    st.updating = true;
    st.badge_visible = false;
    st.download_percent = 0.0;
    st.downloaded_bytes = 0;
    st.total_bytes = None;
    st.download_speed_bps = 0;
    st.stage = "downloading".to_string();
    st.error_message = None;
}

async fn install_release(app: AppHandle, current_st: UpdateStatus, silent: bool) -> Result<(), String> {
    let state = app.state::<AppState>();
    let download_url = current_st.download_url.clone().ok_or_else(|| {
        tr(
            "当前平台暂不支持一键更新，请前往发布页手动下载",
            "One-click update is not supported on this platform; please download from the release page",
        )
        .to_string()
    })?;
    let install_kind = current_st.install_kind.clone();
    let fallback_download_url = current_st
        .latest_tag
        .as_deref()
        .and_then(|tag| build_fallback_download_url(tag, &install_kind));

    let temp_dir = std::env::temp_dir().join(format!("mortisbox-update-{}", Uuid::new_v4()));
    let run_res: Result<(), String> = async {
        fs::create_dir_all(&temp_dir).map_err(|e| e.to_string())?;
        let file_name = download_url
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("MortisBox-update.bin");
        let downloaded_path = temp_dir.join(file_name);

        if let Err(primary_err) =
            download_to_file_with_progress(&app, &download_url, &downloaded_path).await
        {
            if primary_err.contains("HTTP 404") {
                let fallback_res = if let Some(fb_url) = fallback_download_url.as_deref() {
                    if fb_url != download_url {
                        download_to_file_with_progress(&app, fb_url, &downloaded_path).await
                    } else {
                        Err(primary_err)
                    }
                } else {
                    Err(primary_err)
                };
                if let Err(err) = fallback_res {
                    if err.contains("HTTP 404") {
                        return Err(tr(
                            "该版本安装包可能仍在构建中，请稍后重试或前往发布页查看 (HTTP 404)",
                            "Update package may still be building; please try again shortly or open the release page (HTTP 404)",
                        )
                        .to_string());
                    }
                    return Err(err);
                }
            } else {
                return Err(primary_err);
            }
        }

        // Don't restart during recording or while an unsaved recording is open.
        while silent && (state.recording_state.lock().active || !state.recording_drafts.lock().is_empty()) {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }

        {
            let mut st = state.update_status.lock();
            st.stage = if install_kind == "windows_portable" {
                "extracting".to_string()
            } else {
                "installing".to_string()
            };
            let snapshot = st.clone();
            drop(st);
            emit_update_status(&app, &snapshot);
        }

        #[cfg(windows)]
        {
            let target_exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let dl_clone = downloaded_path.clone();
            let tmp_clone = temp_dir.clone();
            let kind_clone = install_kind.clone();
            tokio::task::spawn_blocking(move || match kind_clone.as_str() {
                "windows_portable" => apply_windows_portable_update(&dl_clone, &tmp_clone, &target_exe, silent),
                "windows_installer" => apply_windows_installer_update(&dl_clone, &tmp_clone, &target_exe, silent),
                _ => Err(tr(
                    "暂不支持当前安装模式的一键更新",
                    "One-click update is not supported for this install mode",
                )
                .to_string()),
            })
            .await
            .map_err(|e| e.to_string())??;
        }

        #[cfg(target_os = "macos")]
        {
            let dl_clone = downloaded_path.clone();
            let tmp_clone = temp_dir.clone();
            tokio::task::spawn_blocking(move || apply_macos_dmg_update(&dl_clone, &tmp_clone, silent))
                .await
                .map_err(|e| e.to_string())??;
        }

        #[cfg(not(any(windows, target_os = "macos")))]
        {
            return Err(tr(
                "当前平台暂不支持一键更新",
                "One-click update is not supported on this platform",
            )
            .to_string());
        }

        Ok(())
    }
    .await;

    match run_res {
        Ok(()) => {
            {
                let mut st = state.update_status.lock();
                st.stage = "installing".to_string();
                let snapshot = st.clone();
                drop(st);
                emit_update_status(&app, &snapshot);
            }
            tokio::time::sleep(Duration::from_millis(220)).await;
            app.exit(0);
            Ok(())
        }
        Err(err) => {
            let _ = fs::remove_dir_all(&temp_dir);
            let mut st = state.update_status.lock();
            st.updating = false;
            st.download_percent = 0.0;
            st.downloaded_bytes = 0;
            st.total_bytes = None;
            st.download_speed_bps = 0;
            st.stage = "error".to_string();
            st.error_message = Some(err.clone());
            let snapshot = st.clone();
            drop(st);
            emit_update_status(&app, &snapshot);
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_download_url, build_fallback_download_url, compute_byte_ranges, is_newer_version,
        parse_sorted_tags_from_atom, parse_tag_from_location, select_best_update_candidate,
        AssetAvailability,
    };

    #[test]
    fn automatic_updates_default_on_but_explicit_opt_out_is_preserved() {
        let mut json = serde_json::to_value(crate::models::AppSettings::default()).unwrap();
        assert_eq!(json["autoSilentUpdate"], true);
        json.as_object_mut().unwrap().remove("autoSilentUpdate");
        let old_saved: crate::models::AppSettings = serde_json::from_value(json.clone()).unwrap();
        assert!(old_saved.auto_silent_update);
        json["autoSilentUpdate"] = false.into();
        let explicitly_disabled: crate::models::AppSettings = serde_json::from_value(json).unwrap();
        assert!(!explicitly_disabled.auto_silent_update);
    }

    #[test]
    fn download_reservation_clears_the_update_badge() {
        let mut status = super::default_update_status();
        status.badge_visible = true;
        super::begin_download(&mut status);
        assert!(status.updating);
        assert!(!status.badge_visible);
        assert_eq!(status.stage, "downloading");
    }

    #[test]
    fn parses_release_tag_from_github_redirect_location() {
        assert_eq!(
            parse_tag_from_location("https://github.com/emperorduck88/MortisBox/releases/tag/v0.5.0"),
            Some("v0.5.0".into())
        );
        assert_eq!(
            parse_tag_from_location("https://github.com/emperorduck88/MortisBox/releases/tag/v1.2.3-beta.1?foo=bar"),
            Some("v1.2.3-beta.1".into())
        );
        assert_eq!(
            parse_tag_from_location("https://github.com/emperorduck88/MortisBox/releases"),
            None
        );
    }

    #[test]
    fn compares_semantic_versions_accurately() {
        assert!(is_newer_version("0.4.0", "0.5.0"));
        assert!(is_newer_version("0.4.0", "v0.10.0"));
        assert!(is_newer_version("0.4.0", "1.0.0"));
        assert!(is_newer_version("0.5.0-beta.1", "0.5.0"));
        assert!(is_newer_version("0.5.8-beta.2", "0.5.8-beta.10"));
        assert!(is_newer_version("0.5.8-beta.9", "0.5.8-beta.10"));
        assert!(is_newer_version("0.5.8-alpha.1", "0.5.8-beta.1"));
        assert!(is_newer_version("0.5.8-beta.10", "0.5.8-rc.1"));
        assert!(!is_newer_version("0.5.8-beta.10", "0.5.8-beta.2"));
        assert!(!is_newer_version("0.4.0", "0.4.0"));
        assert!(!is_newer_version("0.5.0", "0.4.9"));
        assert!(!is_newer_version("0.5.0", "0.5.0-beta.1"));
    }

    #[test]
    fn builds_expected_asset_urls_for_all_install_kinds() {
        assert_eq!(
            build_download_url("v0.5.0", "windows_portable"),
            Some("https://github.com/emperorduck88/MortisBox/releases/download/v0.5.0/MortisBox_0.5.0_x64-portable.zip".into())
        );
        assert_eq!(
            build_download_url("v0.5.0", "windows_installer"),
            Some("https://github.com/emperorduck88/MortisBox/releases/download/v0.5.0/MortisBox_0.5.0_x64-setup.exe".into())
        );
        assert_eq!(
            build_download_url("v0.5.7-beta.1", "windows_portable"),
            Some("https://github.com/emperorduck88/MortisBox/releases/download/v0.5.7-beta.1/MortisBox_0.5.7-beta.1_x64-portable.zip".into())
        );
        assert_eq!(
            build_fallback_download_url("v0.5.7-beta.1", "windows_portable"),
            Some("https://github.com/emperorduck88/MortisBox/releases/download/v0.5.7-beta.1/MortisBox_0.5.7_x64-portable.zip".into())
        );
    }

    #[test]
    fn parses_sorted_unique_release_tags_including_betas_from_atom_feed() {
        let sample = r#"
          <feed>
            <entry><link rel="alternate" href="https://github.com/emperorduck88/MortisBox/releases/tag/v0.5.6"/></entry>
            <entry><link rel="alternate" href="https://github.com/emperorduck88/MortisBox/releases/tag/v0.5.7-beta.2"/></entry>
            <entry><link rel="alternate" href="https://github.com/emperorduck88/MortisBox/releases/tag/v0.5.7-beta.2"/></entry>
            <entry><link rel="alternate" href="https://github.com/emperorduck88/MortisBox/releases/tag/v0.5.7-beta.1"/></entry>
          </feed>
        "#;
        assert_eq!(
            parse_sorted_tags_from_atom(sample),
            vec![
                "v0.5.7-beta.2".to_string(),
                "v0.5.7-beta.1".to_string(),
                "v0.5.6".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn falls_back_to_ready_release_when_newest_is_still_building() {
        let candidates = vec![
            "v0.6.1-beta.8".to_string(),
            "v0.6.1-beta.7".to_string(),
            "v0.6.1-beta.6".to_string(),
        ];

        // v8 building, v7 ready -> selects v7 and records building_version = 0.6.1-beta.8
        let res = select_best_update_candidate(candidates.clone(), "0.6.1-beta.6", |tag| async move {
            if tag == "v0.6.1-beta.8" {
                AssetAvailability::Building
            } else {
                AssetAvailability::Ready(format!("https://example.com/{tag}"))
            }
        })
        .await
        .unwrap();
        assert_eq!(res.tag, "v0.6.1-beta.7");
        assert_eq!(
            res.availability,
            Some(AssetAvailability::Ready("https://example.com/v0.6.1-beta.7".into()))
        );
        assert_eq!(res.building_version, Some("0.6.1-beta.8".into()));

        // Both v8 and v7 building -> stays building on v8
        let res_all_building = select_best_update_candidate(candidates, "0.6.1-beta.6", |_| async {
            AssetAvailability::Building
        })
        .await
        .unwrap();
        assert_eq!(res_all_building.tag, "v0.6.1-beta.8");
        assert_eq!(res_all_building.availability, Some(AssetAvailability::Building));
        assert_eq!(res_all_building.building_version, None);
    }

    #[tokio::test]
    async fn returns_up_to_date_without_probing_when_no_newer_tags() {
        let candidates = vec!["v0.6.1-beta.7".to_string(), "v0.6.1-beta.6".to_string()];
        let mut probed = false;
        let res = select_best_update_candidate(candidates, "0.6.1-beta.7", |_| {
            probed = true;
            async { AssetAvailability::Building }
        })
        .await
        .unwrap();
        assert!(!probed);
        assert_eq!(res.tag, "v0.6.1-beta.7");
        assert_eq!(res.availability, None);
        assert_eq!(res.building_version, None);
    }

    #[test]
    fn computes_contiguous_byte_ranges_covering_full_payload() {
        assert_eq!(
            compute_byte_ranges(10, 4),
            vec![(0, 2), (3, 5), (6, 7), (8, 9)]
        );
        assert_eq!(compute_byte_ranges(100, 1), vec![(0, 99)]);
        assert_eq!(compute_byte_ranges(3, 4), vec![(0, 0), (1, 1), (2, 2)]);
        assert!(compute_byte_ranges(0, 4).is_empty());
    }
}
