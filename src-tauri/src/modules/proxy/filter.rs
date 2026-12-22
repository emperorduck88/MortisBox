use crate::models::ProxyFilterConfig;

/// Common SSL-pinned / OS telemetry hosts that break or spam if decrypted blindly.
pub const BUILTIN_PASSTHROUGH_HOSTS: &[&str] = &[
    "*.apple.com",
    "*.icloud.com",
    "*.mzstatic.com",
    "*.windowsupdate.com",
    "*.update.microsoft.com",
    "*.mp.microsoft.com",
    "*.push.apple.com",
    "ocsp.*",
    "crl.*",
];

/// Case-insensitive wildcard matcher supporting `*` and `?`.
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.trim().to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.trim().to_ascii_lowercase().chars().collect();
    if p.is_empty() {
        return false;
    }
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn normalize_app_token(s: &str) -> String {
    s.trim()
        .to_ascii_lowercase()
        .trim_end_matches(".exe")
        .to_string()
}

fn app_matches_entry(client_app: &str, entry: &str) -> bool {
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains('*') || trimmed.contains('?') {
        return wildcard_match(trimmed, client_app);
    }
    normalize_app_token(client_app) == normalize_app_token(trimmed)
}

/// Extract host-level pattern from a user URL/domain entry.
/// E.g., `https://api.prod.com/v1/*` -> `api.prod.com`, `*.example.com` -> `*.example.com`.
fn extract_host_pattern(entry: &str) -> Option<(String, bool)> {
    let s = entry.trim();
    if s.is_empty() {
        return None;
    }
    let without_scheme = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .or_else(|| s.strip_prefix("*://"))
        .unwrap_or(s);
    if let Some((host_port, rest)) = without_scheme.split_once('/') {
        let has_specific_path = !rest.is_empty() && rest != "*";
        let host = host_port.split(':').next().unwrap_or(host_port);
        Some((host.to_string(), has_specific_path))
    } else {
        let host = without_scheme.split(':').next().unwrap_or(without_scheme);
        Some((host.to_string(), false))
    }
}

fn url_matches_entry(url: &str, host: &str, entry: &str) -> bool {
    let s = entry.trim();
    if s.is_empty() {
        return false;
    }
    if s.contains("://") || s.contains('/') {
        if s.contains('*') || s.contains('?') {
            wildcard_match(s, url)
        } else {
            url.to_ascii_lowercase().contains(&s.to_ascii_lowercase())
        }
    } else if s.contains('*') || s.contains('?') {
        wildcard_match(s, host) || wildcard_match(&format!("*{s}*"), url)
    } else {
        let low = s.to_ascii_lowercase();
        let host_low = host.to_ascii_lowercase();
        host_low == low || host_low.ends_with(&format!(".{low}")) || url.to_ascii_lowercase().contains(&low)
    }
}

pub fn app_allowed_by_filter(cfg: &ProxyFilterConfig, client_app: &str) -> bool {
    match cfg.app_mode.as_str() {
        "whitelist" => {
            if cfg.app_list.is_empty() {
                return true;
            }
            cfg.app_list
                .iter()
                .any(|entry| app_matches_entry(client_app, entry))
        }
        "blacklist" => !cfg
            .app_list
            .iter()
            .any(|entry| app_matches_entry(client_app, entry)),
        _ => true,
    }
}

/// Decide at HTTPS `CONNECT` time whether this tunnel should be decrypted (MITM) or passed through untouched.
/// Passing excluded apps / excluded domains directly through raw TCP avoids breaking SSL-pinned clients!
pub fn should_mitm_connect(
    cfg: &ProxyFilterConfig,
    decrypt_https: bool,
    client_app: &str,
    host: &str,
    has_rule_for_host: bool,
) -> bool {
    if !decrypt_https {
        return false;
    }
    // Never MITM our own cert download magic host
    if host.eq_ignore_ascii_case("mortisbox.proxy") {
        return false;
    }
    // If an active rewrite/mock rule targets this host and rules override filter, always MITM
    if cfg.rules_override_filter && has_rule_for_host {
        return true;
    }
    if !app_allowed_by_filter(cfg, client_app) {
        return false;
    }
    if cfg.builtin_passthrough_enabled
        && BUILTIN_PASSTHROUGH_HOSTS
            .iter()
            .any(|p| wildcard_match(p, host))
    {
        return false;
    }
    match cfg.url_mode.as_str() {
        "whitelist" => {
            if cfg.url_list.is_empty() {
                return true;
            }
            cfg.url_list.iter().any(|entry| {
                if let Some((host_pat, _)) = extract_host_pattern(entry) {
                    if host_pat.contains('*') || host_pat.contains('?') {
                        wildcard_match(&host_pat, host)
                    } else {
                        let low = host_pat.to_ascii_lowercase();
                        let h = host.to_ascii_lowercase();
                        h == low || h.ends_with(&format!(".{low}"))
                    }
                } else {
                    false
                }
            })
        }
        "blacklist" => {
            // Only passthrough at CONNECT time if the blacklist entry excludes the entire domain (no path restriction)
            !cfg.url_list.iter().any(|entry| {
                if let Some((host_pat, has_path)) = extract_host_pattern(entry) {
                    if has_path {
                        return false;
                    }
                    if host_pat.contains('*') || host_pat.contains('?') {
                        wildcard_match(&host_pat, host)
                    } else {
                        let low = host_pat.to_ascii_lowercase();
                        let h = host.to_ascii_lowercase();
                        h == low || h.ends_with(&format!(".{low}"))
                    }
                } else {
                    false
                }
            })
        }
        _ => true,
    }
}

/// Decide at HTTP request level whether to record this exchange into the capture list.
pub fn should_record_exchange(
    cfg: &ProxyFilterConfig,
    client_app: &str,
    url: &str,
    host: &str,
    matched_any_rule: bool,
) -> bool {
    if matched_any_rule && cfg.rules_override_filter {
        return true;
    }
    if !app_allowed_by_filter(cfg, client_app) {
        return false;
    }
    match cfg.url_mode.as_str() {
        "whitelist" => {
            if cfg.url_list.is_empty() {
                return true;
            }
            cfg.url_list
                .iter()
                .any(|entry| url_matches_entry(url, host, entry))
        }
        "blacklist" => !cfg
            .url_list
            .iter()
            .any(|entry| url_matches_entry(url, host, entry)),
        _ => true,
    }
}

pub fn should_force_full_capture(cfg: &ProxyFilterConfig, url: &str, host: &str) -> bool {
    cfg.full_capture_patterns
        .iter()
        .any(|pat| url_matches_entry(url, host, pat))
}
