use crate::models::{ProxyHeaderEntry, ProxyHeaderOp, ProxyRule, ProxyRuleFault, ProxyRuleGroup};
use crate::modules::proxy::filter::wildcard_match;
use regex::Regex;
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct CompiledRule {
    pub raw: ProxyRule,
    regex: Option<Regex>,
}

#[derive(Debug, Clone, Default)]
pub struct CompiledRuleSet {
    pub rules: Vec<CompiledRule>,
}

#[derive(Debug, Clone)]
pub struct RequestEvalOutcome {
    pub matched_rule_names: Vec<String>,
    pub target_url: String,
    pub headers: Vec<ProxyHeaderEntry>,
    pub rewrite_cookie: bool,
    pub auto_cors: bool,
    pub skip_tls_verify: bool,
    pub response_header_ops: Vec<ProxyHeaderOp>,
    pub short_circuit: Option<ShortCircuitResponse>,
    pub short_circuit_is_mock: bool,
    pub fault: Option<ProxyRuleFault>,
    pub fault_source: Option<String>,
    pub explicit_options_match: bool,
}

#[derive(Debug, Clone)]
pub struct ShortCircuitResponse {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    pub extra_headers: Vec<ProxyHeaderEntry>,
}

impl CompiledRuleSet {
    pub fn compile(groups: &[ProxyRuleGroup], rules: &[ProxyRule]) -> Self {
        let enabled_groups: HashSet<&str> = groups
            .iter()
            .filter(|g| g.enabled)
            .map(|g| g.id.as_str())
            .collect();

        let mut compiled = Vec::new();
        for rule in rules {
            if !rule.enabled || !enabled_groups.contains(rule.group_id.as_str()) {
                continue;
            }
            if rule.match_pattern.trim().is_empty() {
                continue;
            }
            let regex = if rule.match_type == "regex" {
                Regex::new(&rule.match_pattern).ok()
            } else {
                None
            };
            compiled.push(CompiledRule {
                raw: rule.clone(),
                regex,
            });
        }

        Self { rules: compiled }
    }

    pub fn active_count(&self) -> usize {
        self.rules.len()
    }

    /// Quick check during HTTPS CONNECT to see if any active rule might target `host`.
    pub fn might_match_host(&self, host: &str) -> bool {
        let host_low = host.to_ascii_lowercase();
        for r in &self.rules {
            let pat = r.raw.match_pattern.trim();
            if pat == "*" || pat.is_empty() {
                return true;
            }
            if r.raw.match_type == "regex" {
                if let Some(re) = &r.regex {
                    if re.is_match(&format!("https://{host_low}/")) || re.is_match(&host_low) {
                        return true;
                    }
                }
                continue;
            }
            let pat_low = pat.to_ascii_lowercase();
            if pat_low.contains(&host_low) || wildcard_match(&pat_low, &format!("https://{host_low}/"))
            {
                return true;
            }
            let stripped = pat_low
                .strip_prefix("https://")
                .or_else(|| pat_low.strip_prefix("http://"))
                .or_else(|| pat_low.strip_prefix("*://"))
                .unwrap_or(&pat_low);
            let pat_host = stripped
                .split('/')
                .next()
                .unwrap_or(stripped)
                .split(':')
                .next()
                .unwrap_or(stripped);
            if wildcard_match(pat_host, &host_low) || host_low.contains(pat_host) {
                return true;
            }
        }
        false
    }

    pub fn evaluate_request(
        &self,
        method: &str,
        original_url: &str,
        original_headers: &[ProxyHeaderEntry],
    ) -> RequestEvalOutcome {
        let mut target_url = original_url.to_string();
        let mut headers = original_headers.to_vec();
        let mut matched_rule_names = Vec::new();
        let mut rewrite_cookie = false;
        let mut auto_cors = false;
        let mut skip_tls_verify = false;
        let mut response_header_ops = Vec::new();
        let mut short_circuit: Option<ShortCircuitResponse> = None;
        let mut short_circuit_is_mock = false;
        let mut fault: Option<ProxyRuleFault> = None;
        let mut fault_source: Option<String> = None;
        let mut explicit_options_match = false;

        for cr in &self.rules {
            let rule = &cr.raw;
            if !method_matches(&rule.methods, method) {
                continue;
            }
            if !url_matches_rule(cr, &target_url) && !url_matches_rule(cr, original_url) {
                continue;
            }

            let label = if rule.name.trim().is_empty() {
                rule.rule_kind.clone()
            } else {
                rule.name.clone()
            };
            if !matched_rule_names.contains(&label) {
                matched_rule_names.push(label.clone());
            }

            if rule.auto_cors {
                auto_cors = true;
            }
            if rule.skip_tls_verify {
                skip_tls_verify = true;
            }
            if rule.rewrite_cookie {
                rewrite_cookie = true;
            }
            if fault.is_none() {
                if let Some(rf) = &rule.fault {
                    if rf.enabled {
                        fault = Some(rf.clone());
                        fault_source = Some(label.clone());
                        explicit_options_match = rule
                            .methods
                            .iter()
                            .any(|m| m.eq_ignore_ascii_case("OPTIONS"));
                    }
                }
            }

            // Apply request header ops & collect response header ops
            for op in &rule.header_ops {
                if op.name.trim().is_empty() {
                    continue;
                }
                if op.target == "response" {
                    response_header_ops.push(op.clone());
                } else {
                    apply_header_op(&mut headers, op);
                }
            }

            match rule.rule_kind.as_str() {
                "map_remote" => {
                    if !rule.map_remote_url.trim().is_empty() {
                        let mapped = map_remote_url(&target_url, &rule.match_pattern, &rule.map_remote_url);
                        if rule.rewrite_host {
                            if let Ok(parsed) = mapped.parse::<http::Uri>() {
                                if let Some(authority) = parsed.authority() {
                                    let new_host = authority.as_str().to_string();
                                    set_header_ci(&mut headers, "Host", &new_host);
                                    let scheme = parsed.scheme_str().unwrap_or("http");
                                    let origin = format!("{scheme}://{new_host}");
                                    if has_header_ci(&headers, "Origin") {
                                        set_header_ci(&mut headers, "Origin", &origin);
                                    }
                                    if has_header_ci(&headers, "Referer") {
                                        set_header_ci(&mut headers, "Referer", &format!("{origin}/"));
                                    }
                                }
                            }
                        }
                        target_url = mapped;
                    }
                }
                "mock" => {
                    if short_circuit.is_none() {
                        let ct = if rule.mock_content_type.trim().is_empty() {
                            "application/json; charset=utf-8".to_string()
                        } else {
                            rule.mock_content_type.clone()
                        };
                        short_circuit = Some(ShortCircuitResponse {
                            status: rule.mock_status.clamp(100, 599),
                            content_type: ct,
                            body: rule.mock_body.as_bytes().to_vec(),
                            extra_headers: Vec::new(),
                        });
                        short_circuit_is_mock = true;
                    }
                }
                "map_local" => {
                    if short_circuit.is_none() && !rule.map_local_path.trim().is_empty() {
                        let path = Path::new(rule.map_local_path.trim());
                        match std::fs::read(path) {
                            Ok(bytes) => {
                                let ct = if !rule.mock_content_type.trim().is_empty() {
                                    rule.mock_content_type.clone()
                                } else {
                                    guess_mime_from_path(path).to_string()
                                };
                                short_circuit = Some(ShortCircuitResponse {
                                    status: if rule.mock_status >= 100 && rule.mock_status <= 599 {
                                        rule.mock_status
                                    } else {
                                        200
                                    },
                                    content_type: ct,
                                    body: bytes,
                                    extra_headers: Vec::new(),
                                });
                                short_circuit_is_mock = true;
                            }
                            Err(e) => {
                                short_circuit = Some(ShortCircuitResponse {
                                    status: 404,
                                    content_type: "text/plain; charset=utf-8".into(),
                                    body: format!("MortisBox Map Local failed: {e}").into_bytes(),
                                    extra_headers: Vec::new(),
                                });
                                short_circuit_is_mock = true;
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        // If Auto-CORS is enabled and request is an OPTIONS preflight, answer immediately with 204
        if auto_cors && method.eq_ignore_ascii_case("OPTIONS") && short_circuit.is_none() {
            let origin = get_header_ci(original_headers, "Origin")
                .unwrap_or("*")
                .to_string();
            let req_headers = get_header_ci(original_headers, "Access-Control-Request-Headers")
                .unwrap_or("*")
                .to_string();
            let req_method = get_header_ci(original_headers, "Access-Control-Request-Method")
                .unwrap_or("GET, POST, PUT, PATCH, DELETE, OPTIONS")
                .to_string();
            short_circuit = Some(ShortCircuitResponse {
                status: 204,
                content_type: String::new(),
                body: Vec::new(),
                extra_headers: vec![
                    ProxyHeaderEntry {
                        name: "Access-Control-Allow-Origin".into(),
                        value: origin,
                    },
                    ProxyHeaderEntry {
                        name: "Access-Control-Allow-Credentials".into(),
                        value: "true".into(),
                    },
                    ProxyHeaderEntry {
                        name: "Access-Control-Allow-Methods".into(),
                        value: req_method,
                    },
                    ProxyHeaderEntry {
                        name: "Access-Control-Allow-Headers".into(),
                        value: req_headers,
                    },
                    ProxyHeaderEntry {
                        name: "Access-Control-Max-Age".into(),
                        value: "86400".into(),
                    },
                ],
            });
        }

        RequestEvalOutcome {
            matched_rule_names,
            target_url,
            headers,
            rewrite_cookie,
            auto_cors,
            skip_tls_verify,
            response_header_ops,
            short_circuit,
            short_circuit_is_mock,
            fault,
            fault_source,
            explicit_options_match,
        }
    }
}

pub fn apply_response_rewrites(
    res_headers: &mut Vec<ProxyHeaderEntry>,
    original_req_headers: &[ProxyHeaderEntry],
    outcome: &RequestEvalOutcome,
) {
    // 1. User configured response header ops
    for op in &outcome.response_header_ops {
        apply_header_op(res_headers, op);
    }

    // 2. Rewrite Set-Cookie attributes so prod cookies work on http://localhost
    if outcome.rewrite_cookie {
        for h in res_headers.iter_mut() {
            if h.name.eq_ignore_ascii_case("set-cookie") {
                h.value = rewrite_set_cookie_for_local(&h.value);
            }
        }
    }

    // 3. Auto-CORS response headers
    if outcome.auto_cors {
        let origin = get_header_ci(original_req_headers, "Origin")
            .unwrap_or("*")
            .to_string();
        set_header_ci(res_headers, "Access-Control-Allow-Origin", &origin);
        set_header_ci(res_headers, "Access-Control-Allow-Credentials", "true");
        if !has_header_ci(res_headers, "Access-Control-Allow-Methods") {
            set_header_ci(
                res_headers,
                "Access-Control-Allow-Methods",
                "GET, POST, PUT, PATCH, DELETE, OPTIONS",
            );
        }
        if !has_header_ci(res_headers, "Access-Control-Allow-Headers") {
            let req_h = get_header_ci(original_req_headers, "Access-Control-Request-Headers")
                .unwrap_or("*");
            set_header_ci(res_headers, "Access-Control-Allow-Headers", req_h);
        }
    }
}

fn rewrite_set_cookie_for_local(raw: &str) -> String {
    let parts: Vec<String> = raw
        .split(';')
        .enumerate()
        .filter_map(|(idx, part)| {
            let trimmed = part.trim();
            if idx == 0 {
                return Some(trimmed.to_string());
            }
            let low = trimmed.to_ascii_lowercase();
            if low.starts_with("domain=") || low == "secure" {
                return None;
            }
            if low.starts_with("samesite=none") {
                return Some("SameSite=Lax".to_string());
            }
            Some(trimmed.to_string())
        })
        .collect();
    parts.join("; ")
}

fn method_matches(methods: &[String], method: &str) -> bool {
    if methods.is_empty() {
        return true;
    }
    methods
        .iter()
        .any(|m| m.eq_ignore_ascii_case("ALL") || m.eq_ignore_ascii_case(method))
}

fn url_matches_rule(cr: &CompiledRule, url: &str) -> bool {
    let pat = cr.raw.match_pattern.trim();
    match cr.raw.match_type.as_str() {
        "regex" => cr.regex.as_ref().map(|r| r.is_match(url)).unwrap_or(false),
        "contains" => url.to_ascii_lowercase().contains(&pat.to_ascii_lowercase()),
        _ => {
            if pat.contains('*') || pat.contains('?') {
                wildcard_match(pat, url)
            } else {
                url.to_ascii_lowercase().contains(&pat.to_ascii_lowercase())
            }
        }
    }
}

/// Map `url` matching `pattern` onto `target`.
/// Supports:
/// - Prefix wildcard: `https://prod.com/api/*` -> `http://127.0.0.1:3000/api/*` (or `http://127.0.0.1:3000`)
/// - Origin-only target: `https://prod.com/v1/user?a=1` + target `http://127.0.0.1:3000` -> `http://127.0.0.1:3000/v1/user?a=1`
fn map_remote_url(url: &str, pattern: &str, target: &str) -> String {
    let target_trim = target.trim();
    let pat_trim = pattern.trim();

    // Case 1: pattern ends with `*` (prefix mapping)
    if let Some(prefix) = pat_trim.strip_suffix('*') {
        let low_url = url.to_ascii_lowercase();
        let low_prefix = prefix.to_ascii_lowercase();
        if let Some(idx) = low_url.find(&low_prefix) {
            let tail = &url[idx + prefix.len()..];
            let target_base = target_trim.trim_end_matches('*');
            let joined = if target_base.ends_with('/') && tail.starts_with('/') {
                format!("{}{}", target_base.trim_end_matches('/'), tail)
            } else {
                format!("{target_base}{tail}")
            };
            return joined;
        }
    }

    // Case 2: target is an origin (no path or just `/`), preserve original path & query
    if let (Ok(orig_uri), Ok(tgt_uri)) = (url.parse::<http::Uri>(), target_trim.parse::<http::Uri>())
    {
        let tgt_path = tgt_uri.path();
        if tgt_path.is_empty() || tgt_path == "/" {
            let scheme = tgt_uri.scheme_str().unwrap_or("http");
            if let Some(auth) = tgt_uri.authority() {
                let pq = orig_uri
                    .path_and_query()
                    .map(|p| p.as_str())
                    .unwrap_or("/");
                return format!("{scheme}://{auth}{pq}");
            }
        }
    }

    target_trim.to_string()
}

pub fn apply_header_op(headers: &mut Vec<ProxyHeaderEntry>, op: &ProxyHeaderOp) {
    let name = op.name.trim();
    if name.is_empty() {
        return;
    }
    match op.action.as_str() {
        "remove" => {
            headers.retain(|h| !h.name.eq_ignore_ascii_case(name));
        }
        "append" => {
            headers.push(ProxyHeaderEntry {
                name: name.to_string(),
                value: op.value.clone(),
            });
        }
        _ => {
            set_header_ci(headers, name, &op.value);
        }
    }
}

pub fn set_header_ci(headers: &mut Vec<ProxyHeaderEntry>, name: &str, value: &str) {
    let mut found = false;
    headers.retain_mut(|h| {
        if h.name.eq_ignore_ascii_case(name) {
            if !found {
                h.value = value.to_string();
                found = true;
                true
            } else {
                false
            }
        } else {
            true
        }
    });
    if !found {
        headers.push(ProxyHeaderEntry {
            name: name.to_string(),
            value: value.to_string(),
        });
    }
}

pub fn has_header_ci(headers: &[ProxyHeaderEntry], name: &str) -> bool {
    headers.iter().any(|h| h.name.eq_ignore_ascii_case(name))
}

pub fn get_header_ci<'a>(headers: &'a [ProxyHeaderEntry], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

fn guess_mime_from_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("json") => "application/json; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("xml") => "application/xml; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_local_to_prod_and_prod_to_local() {
        assert_eq!(
            map_remote_url(
                "http://localhost:5173/api/v1/user?id=1",
                "http://localhost:5173/api/*",
                "https://api.prod.com/*"
            ),
            "https://api.prod.com/v1/user?id=1"
        );
        assert_eq!(
            map_remote_url(
                "https://prod.example.com/api/v1/user?id=1",
                "https://prod.example.com/api/*",
                "http://127.0.0.1:3000/api/*"
            ),
            "http://127.0.0.1:3000/api/v1/user?id=1"
        );
    }

    #[test]
    fn rewrites_set_cookie_for_localhost() {
        let raw = "sid=abc123; Path=/; Domain=.prod.com; HttpOnly; Secure; SameSite=None";
        let out = rewrite_set_cookie_for_local(raw);
        assert!(!out.to_ascii_lowercase().contains("domain="));
        assert!(!out.to_ascii_lowercase().contains("secure"));
        assert!(out.contains("SameSite=Lax"));
        assert!(out.contains("sid=abc123"));
    }
}
