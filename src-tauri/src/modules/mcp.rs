use crate::models::{
    McpSettings, McpStatus, McpToolGroups, MediaRecord, ProxyBodyPayload, ProxyExchangeSummary,
    ProxyFaultConfig, ProxyHeaderEntry, ProxyHeaderOp, ProxyReplayRequest, ProxyRewriteDiff,
    ProxyRule, ProxyRuleFault, ProxyRuleGroup, UpsertNotePayload, UpsertReminderPayload,
};
use crate::modules::{proxy, recorder};
use crate::platform;
use crate::state::{tr, AppState};
use base64::Engine as _;
use bytes::Bytes;
use chrono::Utc;
use http::{header, HeaderMap, Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use parking_lot::RwLock;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener as StdTcpListener};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use uuid::Uuid;

const MAX_REQUEST_BYTES: usize = 12 * 1024 * 1024;
const DEFAULT_BODY_LIMIT_CHARS: usize = 16_384;
const MAX_BODY_LIMIT_CHARS: usize = 262_144;
const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

#[derive(Debug, Clone)]
struct McpLiveConfig {
    token: String,
    mask_sensitive_headers: bool,
}

pub struct McpRuntime {
    shutdown_tx: Option<oneshot::Sender<()>>,
    port: u16,
    live_cfg: Arc<RwLock<McpLiveConfig>>,
    last_error: Option<String>,
}

impl McpRuntime {
    fn stop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

pub fn generate_mcp_token() -> String {
    format!("mb_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

pub fn build_status(state: &AppState) -> McpStatus {
    let settings_port = state.settings.read().mcp.port.clamp(1024, 65535);
    let guard = state.mcp.lock();
    if let Some(rt) = guard.as_ref() {
        let running = rt.shutdown_tx.is_some();
        McpStatus {
            running,
            port: rt.port,
            endpoint_url: format!("http://127.0.0.1:{}/mcp", rt.port),
            last_error: rt.last_error.clone(),
        }
    } else {
        McpStatus {
            running: false,
            port: settings_port,
            endpoint_url: format!("http://127.0.0.1:{settings_port}/mcp"),
            last_error: None,
        }
    }
}

pub fn shutdown_mcp_runtime(state: &AppState) {
    if let Some(mut rt) = state.mcp.lock().take() {
        rt.stop();
    }
}

/// Synchronize the optional local MCP HTTP server with AppSettings.
/// Binds strictly to `127.0.0.1:<port>` and updates token/masking live without dropping connections.
pub fn sync_settings(app: &AppHandle, state: &AppState, cfg: &McpSettings) {
    let desired_port = cfg.port.clamp(1024, 65535);

    if !cfg.enabled {
        let had_runtime = state.mcp.lock().take().map(|mut rt| rt.stop()).is_some();
        if had_runtime {
            let _ = app.emit("mcp-status-changed", build_status(state));
        }
        return;
    }

    let token = if cfg.token.trim().is_empty() {
        let generated = generate_mcp_token();
        let mut all = state.settings.write();
        all.mcp.token = generated.clone();
        all.mcp.port = desired_port;
        let path = state.storage.read().settings_path();
        let _ = crate::modules::settings::write_settings_to_disk(&path, &all);
        generated
    } else {
        cfg.token.trim().to_string()
    };

    // Fast path: already listening on the same port -> hot-update live config only
    {
        let mut guard = state.mcp.lock();
        if let Some(rt) = guard.as_mut() {
            if rt.shutdown_tx.is_some() && rt.port == desired_port {
                let mut live = rt.live_cfg.write();
                live.token = token;
                live.mask_sensitive_headers = cfg.mask_sensitive_headers;
                rt.last_error = None;
                drop(live);
                drop(guard);
                let _ = app.emit("mcp-status-changed", build_status(state));
                return;
            }
            rt.stop();
        }
        *guard = None;
    }

    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), desired_port);
    let std_listener = match StdTcpListener::bind(bind_addr) {
        Ok(l) => {
            if let Err(e) = l.set_nonblocking(true) {
                let err_msg = format!(
                    "{}: {e}",
                    tr("无法初始化本地 MCP 服务", "Failed to configure local MCP listener")
                );
                *state.mcp.lock() = Some(McpRuntime {
                    shutdown_tx: None,
                    port: desired_port,
                    live_cfg: Arc::new(RwLock::new(McpLiveConfig {
                        token,
                        mask_sensitive_headers: cfg.mask_sensitive_headers,
                    })),
                    last_error: Some(err_msg),
                });
                let _ = app.emit("mcp-status-changed", build_status(state));
                return;
            }
            l
        }
        Err(e) => {
            let err_msg = format!(
                "{} {desired_port}: {e}",
                tr("绑定 MCP 端口失败", "Failed to bind MCP port")
            );
            *state.mcp.lock() = Some(McpRuntime {
                shutdown_tx: None,
                port: desired_port,
                live_cfg: Arc::new(RwLock::new(McpLiveConfig {
                    token,
                    mask_sensitive_headers: cfg.mask_sensitive_headers,
                })),
                last_error: Some(err_msg),
            });
            let _ = app.emit("mcp-status-changed", build_status(state));
            return;
        }
    };

    let live_cfg = Arc::new(RwLock::new(McpLiveConfig {
        token,
        mask_sensitive_headers: cfg.mask_sensitive_headers,
    }));
    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

    *state.mcp.lock() = Some(McpRuntime {
        shutdown_tx: Some(shutdown_tx),
        port: desired_port,
        live_cfg: live_cfg.clone(),
        last_error: None,
    });

    let app_handle = app.clone();
    let cfg_ref = live_cfg;
    tauri::async_runtime::spawn(async move {
        let listener = match TcpListener::from_std(std_listener) {
            Ok(l) => l,
            Err(e) => {
                let st = app_handle.state::<AppState>();
                if let Some(rt) = st.mcp.lock().as_mut() {
                    if rt.port == desired_port {
                        rt.shutdown_tx = None;
                        rt.last_error = Some(format!(
                            "{}: {e}",
                            tr("启动 MCP 监听失败", "Failed to start MCP listener")
                        ));
                    }
                }
                let _ = app_handle.emit("mcp-status-changed", build_status(&st));
                return;
            }
        };

        loop {
            tokio::select! {
                _ = &mut shutdown_rx => {
                    break;
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, _peer)) => {
                            let conn_app = app_handle.clone();
                            let conn_cfg = cfg_ref.clone();
                            tauri::async_runtime::spawn(async move {
                                let io = TokioIo::new(stream);
                                let service = service_fn(move |req: Request<Incoming>| {
                                    let a = conn_app.clone();
                                    let c = conn_cfg.clone();
                                    async move {
                                        Ok::<_, Infallible>(handle_http_request(a, c, req).await)
                                    }
                                });
                                let _ = http1::Builder::new().serve_connection(io, service).await;
                            });
                        }
                        Err(_) => {
                            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                        }
                    }
                }
            }
        }
    });

    let _ = app.emit("mcp-status-changed", build_status(state));
}

#[tauri::command]
pub fn mcp_get_status(state: tauri::State<'_, AppState>) -> McpStatus {
    build_status(&state)
}

#[tauri::command]
pub fn mcp_regenerate_token(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<crate::models::AppSettings, String> {
    let mut next = state.settings.read().clone();
    next.mcp.token = generate_mcp_token();
    let path = state.storage.read().settings_path();
    crate::modules::settings::write_settings_to_disk(&path, &next)?;
    *state.settings.write() = next.clone();
    sync_settings(&app, &state, &next.mcp);
    let _ = app.emit("settings-changed", &next);
    Ok(next)
}

// ==================== HTTP & Security Guards ====================

fn plain_response(status: StatusCode, body: &str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Full::new(Bytes::from(body.to_string())))
        .unwrap()
}

fn json_response(status: StatusCode, value: &Value) -> Response<Full<Bytes>> {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Full::new(Bytes::from(body)))
        .unwrap()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_loopback_host(host_header: &str) -> bool {
    let trimmed = host_header.trim();
    if trimmed.is_empty() {
        return false;
    }
    let host_only = if let Some(rest) = trimmed.strip_prefix('[') {
        match rest.split_once(']') {
            Some((ipv6, suffix)) if suffix.is_empty() || suffix.starts_with(':') => ipv6,
            _ => return false,
        }
    } else {
        trimmed.split(':').next().unwrap_or("")
    };
    matches!(
        host_only.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

fn is_json_content_type(headers: &HeaderMap) -> bool {
    let Some(raw) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let media_type = raw.split(';').next().unwrap_or("").trim();
    media_type.eq_ignore_ascii_case("application/json")
}

fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    let raw = headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .trim();
    let (scheme, token) = raw.split_once(' ')?;
    if scheme.eq_ignore_ascii_case("bearer") {
        let trimmed = token.trim();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    None
}

async fn handle_http_request(
    app: AppHandle,
    live_cfg: Arc<RwLock<McpLiveConfig>>,
    req: Request<Incoming>,
) -> Response<Full<Bytes>> {
    let path = req.uri().path();
    if path != "/mcp" && path != "/mcp/" {
        return plain_response(StatusCode::NOT_FOUND, "Not Found");
    }

    // Reject browser cross-origin calls unconditionally (also blocks simple requests)
    if req.headers().contains_key(header::ORIGIN) {
        return plain_response(StatusCode::FORBIDDEN, "Browser Origin header is rejected");
    }

    // Validate Host header against DNS rebinding
    if let Some(host_val) = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()) {
        if !is_loopback_host(host_val) {
            return plain_response(StatusCode::FORBIDDEN, "Invalid Host header");
        }
    }

    // Constant-time Bearer Token check
    let (expected_token, mask_sensitive_headers) = {
        let cfg = live_cfg.read();
        (cfg.token.clone(), cfg.mask_sensitive_headers)
    };
    let provided = extract_bearer_token(req.headers());
    let authorized = !expected_token.is_empty()
        && provided
            .map(|t| constant_time_eq(t.as_bytes(), expected_token.as_bytes()))
            .unwrap_or(false);
    if !authorized {
        return Response::builder()
            .status(StatusCode::UNAUTHORIZED)
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .header(header::WWW_AUTHENTICATE, r#"Bearer realm="mortisbox-mcp""#)
            .header(header::CACHE_CONTROL, "no-store")
            .body(Full::new(Bytes::from("Unauthorized")))
            .unwrap();
    }

    if *req.method() != Method::POST {
        return Response::builder()
            .status(StatusCode::METHOD_NOT_ALLOWED)
            .header(header::ALLOW, "POST")
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(Full::new(Bytes::from("Method Not Allowed")))
            .unwrap();
    }

    if !is_json_content_type(req.headers()) {
        return plain_response(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Content-Type must be application/json",
        );
    }

    let collected = match Limited::new(req.into_body(), MAX_REQUEST_BYTES)
        .collect()
        .await
    {
        Ok(c) => c.to_bytes(),
        Err(_) => {
            return plain_response(StatusCode::PAYLOAD_TOO_LARGE, "Request body too large");
        }
    };

    let payload: Value = match serde_json::from_slice(&collected) {
        Ok(v) => v,
        Err(e) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &jsonrpc_error(Value::Null, -32700, &format!("Parse error: {e}")),
            );
        }
    };

    let state = app.state::<AppState>();
    if let Some(batch) = payload.as_array() {
        if batch.is_empty() {
            return json_response(
                StatusCode::BAD_REQUEST,
                &jsonrpc_error(Value::Null, -32600, "Invalid Request: empty batch"),
            );
        }
        let mut responses = Vec::new();
        for msg in batch {
            if let Some(resp) = handle_jsonrpc_message(&app, &state, mask_sensitive_headers, msg).await
            {
                responses.push(resp);
            }
        }
        if responses.is_empty() {
            return Response::builder()
                .status(StatusCode::ACCEPTED)
                .header(header::CACHE_CONTROL, "no-store")
                .body(Full::new(Bytes::new()))
                .unwrap();
        }
        return json_response(StatusCode::OK, &Value::Array(responses));
    }

    match handle_jsonrpc_message(&app, &state, mask_sensitive_headers, &payload).await {
        Some(resp) => json_response(StatusCode::OK, &resp),
        None => Response::builder()
            .status(StatusCode::ACCEPTED)
            .header(header::CACHE_CONTROL, "no-store")
            .body(Full::new(Bytes::new()))
            .unwrap(),
    }
}

// ==================== JSON-RPC & MCP Dispatch ====================

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

fn tool_group_of(name: &str) -> Option<&'static str> {
    if name.starts_with("proxy_") {
        Some("proxy")
    } else if name.starts_with("media_") {
        Some("media")
    } else if name.starts_with("reminders_") {
        Some("reminders")
    } else if name.starts_with("notes_") {
        Some("notes")
    } else if name.starts_with("clipboard_") {
        Some("clipboard")
    } else {
        None
    }
}

fn is_group_enabled(groups: &McpToolGroups, group: &str) -> bool {
    match group {
        "proxy" => groups.proxy,
        "media" => groups.media,
        "reminders" => groups.reminders,
        "notes" => groups.notes,
        "clipboard" => groups.clipboard,
        _ => false,
    }
}

fn build_instructions(groups: &McpToolGroups) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if groups.proxy {
        parts.push("HTTP/HTTPS MITM proxy capture, inspection, replay, rewrite/mock/map_local, and fault injection");
    }
    if groups.media {
        parts.push("media library search/import/move");
    }
    if groups.reminders {
        parts.push("reminders");
    }
    if groups.notes {
        parts.push("notes");
    }
    if groups.clipboard {
        parts.push("read-only clipboard history");
    }
    if parts.is_empty() {
        return "MortisBox local MCP server (all tool groups are currently disabled in Settings)."
            .to_string();
    }
    format!("MortisBox local MCP server exposing {}.", parts.join("; "))
}

async fn handle_jsonrpc_message(
    app: &AppHandle,
    state: &AppState,
    mask_sensitive_headers: bool,
    msg: &Value,
) -> Option<Value> {
    let Some(obj) = msg.as_object() else {
        return Some(jsonrpc_error(
            Value::Null,
            -32600,
            "Invalid Request: expected JSON object",
        ));
    };

    let has_id = obj.contains_key("id");
    let id = obj.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = obj.get("method").and_then(|v| v.as_str()) else {
        return if has_id {
            Some(jsonrpc_error(id, -32600, "Invalid Request: missing method"))
        } else {
            None
        };
    };

    // Notifications (no `id`) receive HTTP 202 Accepted with no JSON-RPC body
    if !has_id {
        return None;
    }

    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
    let tool_groups = state.settings.read().mcp.tool_groups.clone();

    match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("2025-03-26");
            let protocol_version = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
                requested
            } else {
                "2025-03-26"
            };
            Some(jsonrpc_ok(
                id,
                json!({
                    "protocolVersion": protocol_version,
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": "mortisbox",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "instructions": build_instructions(&tool_groups)
                }),
            ))
        }
        "ping" => Some(jsonrpc_ok(id, json!({}))),
        "tools/list" => {
            let filtered: Vec<Value> = tool_definitions()
                .into_iter()
                .filter(|tool| {
                    tool.get("name")
                        .and_then(|v| v.as_str())
                        .and_then(tool_group_of)
                        .map(|g| is_group_enabled(&tool_groups, g))
                        .unwrap_or(false)
                })
                .collect();
            Some(jsonrpc_ok(id, json!({ "tools": filtered })))
        }
        "tools/call" => {
            let Some(name) = params.get("name").and_then(|v| v.as_str()) else {
                return Some(jsonrpc_error(id, -32602, "Missing tool name"));
            };
            if let Some(group) = tool_group_of(name) {
                if !is_group_enabled(&tool_groups, group) {
                    return Some(jsonrpc_ok(
                        id,
                        json!({
                            "content": [{
                                "type": "text",
                                "text": format!("MCP tool group '{group}' is disabled in MortisBox Settings.")
                            }],
                            "isError": true
                        }),
                    ));
                }
            }
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match call_tool(app, state, mask_sensitive_headers, name, &args).await {
                Ok(val) => {
                    let text = serde_json::to_string(&val)
                        .unwrap_or_else(|_| val.to_string());
                    Some(jsonrpc_ok(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "isError": false
                        }),
                    ))
                }
                Err(err) => Some(jsonrpc_ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": err }],
                        "isError": true
                    }),
                )),
            }
        }
        _ => Some(jsonrpc_error(
            id,
            -32601,
            &format!("Method not found: {method}"),
        )),
    }
}

fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "proxy_get_status",
            "description": "Get MortisBox HTTP/HTTPS proxy status (running, paused, port, system proxy, HTTPS decryption, CA trust, captured count, active rules).",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "name": "proxy_set_running",
            "description": "Start/stop the proxy server or toggle capture pause. If already running and port/allowLan/enableSystemProxy is passed, restarts listener while preserving captured exchanges.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "running": { "type": "boolean" },
                    "port": { "type": "integer", "minimum": 1024, "maximum": 65535 },
                    "allowLan": { "type": "boolean" },
                    "enableSystemProxy": { "type": "boolean", "description": "Override OS system proxy takeover on start." },
                    "paused": { "type": "boolean" }
                },
                "required": ["running"]
            }
        }),
        json!({
            "name": "proxy_search_exchanges",
            "description": "Search captured proxy exchanges in memory by keyword, method, host, path, client app, content type, status range, time range, error/mock/rewrite flags, or seq cursors (beforeSeq/afterSeq). Returns compact items (omitting scheme/host/path/isHttps duplicates and default falsy/empty/normal body states; clientIp omitted for localhost) plus total, returned, hasMore, latestSeq, nextBeforeSeq, and nextAfterSeq.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Full-text keyword query across URL, headers, rules, client app, and inline bodies." },
                    "method": { "type": "string", "description": "Filter by HTTP method (e.g. GET, POST)." },
                    "host": { "type": "string", "description": "Case-insensitive substring match against host." },
                    "path": { "type": "string", "description": "Case-insensitive substring match against request path." },
                    "clientApp": { "type": "string", "description": "Case-insensitive exact or substring match against source client app/process name." },
                    "contentType": { "type": "string", "description": "Case-insensitive substring match against response Content-Type (e.g. json, event-stream, image)." },
                    "onlyErrors": { "type": "boolean", "description": "When true, return only network errors, status 0, or HTTP status >= 400." },
                    "onlyMocked": { "type": "boolean", "description": "When true, return only mocked exchanges." },
                    "onlyRewritten": { "type": "boolean", "description": "When true, return only exchanges modified by rules." },
                    "sinceTs": { "type": "integer", "description": "Minimum startedAt timestamp in Unix milliseconds (inclusive)." },
                    "untilTs": { "type": "integer", "description": "Maximum startedAt timestamp in Unix milliseconds (inclusive)." },
                    "statusMin": { "type": "integer", "description": "Minimum HTTP status code (inclusive)." },
                    "statusMax": { "type": "integer", "description": "Maximum HTTP status code (inclusive)." },
                    "beforeSeq": { "type": "integer", "minimum": 1, "description": "Return only exchanges with seq < beforeSeq (drift-free cursor for paging older items)." },
                    "afterSeq": { "type": "integer", "minimum": 0, "description": "Return only exchanges with seq > afterSeq (drift-free cursor for paging or waiting for newer items)." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Max items to return (default 50)." },
                    "newestFirst": { "type": "boolean", "description": "Sort newest exchanges first (default true)." },
                    "waitMs": { "type": "integer", "minimum": 0, "maximum": 15000, "description": "Optional wait in milliseconds (0-15000). Polls every 200ms and returns immediately once at least one matching exchange is found." }
                }
            }
        }),
        json!({
            "name": "proxy_get_exchange",
            "description": "Inspect one captured exchange (compact summary fields, flattened headers with template noise filtered, incremental rewrite diff with unfiltered header changes, and request/response bodies). Empty bodies, default falsy metadata, and cURL are omitted. Large text bodies are paginated via bodyOffset/bodyLimit. Sensitive headers may be redacted per user setting.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Exchange ID from proxy_search_exchanges." },
                    "side": { "type": "string", "enum": ["both", "request", "response"], "description": "Which body to include (default both)." },
                    "bodyOffset": { "type": "integer", "minimum": 0, "description": "Character offset into text body for pagination (default 0)." },
                    "bodyLimit": { "type": "integer", "minimum": 1, "maximum": 262144, "description": "Max characters per text body (default 16384)." }
                },
                "required": ["id"]
            }
        }),
        json!({
            "name": "proxy_list_rules",
            "description": "List all proxy rule groups and compact rewrite/mock/map_local/map_remote/header/fault rules (only fields relevant to each ruleKind or non-default options are emitted; mockBody is included in full).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "groupId": { "type": "string", "description": "Optional rule group ID filter." }
                }
            }
        }),
        json!({
            "name": "proxy_upsert_rule",
            "description": "Create or update a proxy rule (hot-reloaded immediately) and return a compact acknowledgement without echoing mockBody. When updating by id, omitted fields keep previous values (matchPattern is only required on create). Field mapping by ruleKind: mock -> mockStatus/mockContentType/mockBody; map_local -> mapLocalPath (plus optional mockStatus/mockContentType); map_remote -> mapRemoteUrl (plus rewriteHost/rewriteCookie); header -> headerOps; fault -> fault (pass null to clear).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Existing rule ID to update; omit to create." },
                    "groupId": { "type": "string", "description": "Defaults to first/default group." },
                    "name": { "type": "string" },
                    "enabled": { "type": "boolean" },
                    "sortOrder": { "type": "integer" },
                    "matchPattern": { "type": "string", "description": "e.g. '*://example.com/api/*'. Required on create." },
                    "matchType": { "type": "string", "enum": ["wildcard", "regex", "contains"] },
                    "methods": { "type": "array", "items": { "type": "string" }, "description": "Case-insensitive; empty matches all." },
                    "ruleKind": { "type": "string", "enum": ["mock", "map_local", "map_remote", "header", "fault"] },
                    "mapRemoteUrl": { "type": "string" },
                    "rewriteHost": { "type": "boolean" },
                    "rewriteCookie": { "type": "boolean" },
                    "autoCors": { "type": "boolean" },
                    "skipTlsVerify": { "type": "boolean" },
                    "headerOps": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "enum": ["request", "response"] },
                                "action": { "type": "string", "enum": ["set", "append", "remove"] },
                                "name": { "type": "string" },
                                "value": { "type": "string" }
                            },
                            "required": ["target", "action", "name"]
                        }
                    },
                    "mockStatus": { "type": "integer", "minimum": 100, "maximum": 599 },
                    "mockContentType": { "type": "string" },
                    "mockBody": { "type": "string" },
                    "mapLocalPath": { "type": "string", "description": "Absolute local file path." },
                    "fault": {
                        "type": ["object", "null"],
                        "properties": {
                            "enabled": { "type": "boolean" },
                            "delaySec": { "type": "number", "minimum": 0, "maximum": 60 },
                            "errorEnabled": { "type": "boolean" },
                            "errorRatePct": { "type": "number", "minimum": 0, "maximum": 100 },
                            "errorMode": { "type": "string", "enum": ["status", "timeout", "reset"] },
                            "errorStatus": { "type": "integer", "minimum": 100, "maximum": 599 },
                            "errorBody": { "type": "string" },
                            "timeoutSec": { "type": "number", "minimum": 0.1, "maximum": 120 }
                        }
                    }
                }
            }
        }),
        json!({
            "name": "proxy_delete_rule",
            "description": "Delete a proxy rule by ID and hot-reload active rules.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" }
                },
                "required": ["id"]
            }
        }),
        json!({
            "name": "proxy_replay_request",
            "description": "Replay a captured exchange (by exchangeId, preserving original headers internally) or send a custom HTTP request through MortisBox.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "exchangeId": { "type": "string", "description": "Optional source exchange ID to copy method, URL, headers, and body from." },
                    "method": { "type": "string", "description": "HTTP method override (default GET or source method)." },
                    "url": { "type": "string", "description": "Target URL (required if exchangeId is omitted)." },
                    "headers": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string" },
                                "value": { "type": "string" }
                            },
                            "required": ["name", "value"]
                        }
                    },
                    "bodyText": { "type": ["string", "null"], "description": "Optional request body string." },
                    "forceFullCapture": { "type": "boolean" },
                    "skipTlsVerify": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "proxy_get_filter_config",
            "description": "Get capture-layer filter config (app/URL whitelist or blacklist, built-in passthrough, rules override, full-capture patterns). Whitelist/blacklist controls HTTPS CONNECT decryption itself, not just UI hiding.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "name": "proxy_save_filter_config",
            "description": "Update capture-layer filter config. Omitted fields keep current values, but array fields (appList/urlList/fullCapturePatterns) replace the existing list wholesale—call proxy_get_filter_config first if preserving entries. Use appMode='whitelist' with appList (e.g. ['chrome.exe']) to decrypt/capture only specific apps.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "appMode": { "type": "string", "enum": ["all", "whitelist", "blacklist"] },
                    "appList": { "type": "array", "items": { "type": "string" }, "description": "Replaces existing list; supports wildcards (*, ?), .exe suffix optional." },
                    "urlMode": { "type": "string", "enum": ["all", "whitelist", "blacklist"] },
                    "urlList": { "type": "array", "items": { "type": "string" }, "description": "Replaces existing list." },
                    "builtinPassthroughEnabled": { "type": "boolean" },
                    "rulesOverrideFilter": { "type": "boolean" },
                    "fullCapturePatterns": { "type": "array", "items": { "type": "string" }, "description": "Replaces existing list." }
                }
            }
        }),
        json!({
            "name": "proxy_get_fault_config",
            "description": "Get global proxy latency / error fault-injection configuration.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "name": "proxy_set_fault_config",
            "description": "Update global proxy latency / error fault-injection configuration (omitted fields keep current values).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "enabled": { "type": "boolean" },
                    "delaySec": { "type": "number", "minimum": 0, "maximum": 60 },
                    "errorEnabled": { "type": "boolean" },
                    "errorRatePct": { "type": "number", "minimum": 0, "maximum": 100 },
                    "errorMode": { "type": "string", "enum": ["status", "timeout", "reset"] },
                    "errorStatus": { "type": "integer", "minimum": 100, "maximum": 599 },
                    "errorBody": { "type": "string" },
                    "timeoutSec": { "type": "number", "minimum": 0.1, "maximum": 120 },
                    "bypassLocalhost": { "type": "boolean" },
                    "bypassOptions": { "type": "boolean" },
                    "applyToMock": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "proxy_list_running_apps",
            "description": "List running process/app names and whether each app has already appeared in captured proxy traffic (seenInProxy).",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "name": "proxy_clear_exchanges",
            "description": "Clear all captured proxy exchanges in memory and temp spill files.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "name": "proxy_save_body_to_file",
            "description": "Save the decoded request or response body of a captured exchange to a local file path (useful before binding map_local).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Exchange ID." },
                    "side": { "type": "string", "enum": ["request", "response"], "description": "Which body to save." },
                    "targetPath": { "type": "string", "description": "Destination file path." }
                },
                "required": ["id", "side", "targetPath"]
            }
        }),
        json!({
            "name": "proxy_upsert_rule_group",
            "description": "Create or update a proxy rule group (rename, toggle entire group on/off, reorder). Omitted fields keep existing values when id matches.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Omit to create." },
                    "name": { "type": "string", "description": "Required on create." },
                    "enabled": { "type": "boolean" },
                    "sortOrder": { "type": "integer" }
                }
            }
        }),
        json!({
            "name": "proxy_delete_rule_group",
            "description": "Delete a proxy rule group by ID and hot-reload active rules.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" }
                },
                "required": ["id"]
            }
        }),
        json!({
            "name": "proxy_exchange_to_note",
            "description": "Save a captured exchange (URL, status, cURL, and body snippets) as a permanent MortisBox note tagged 'proxy'.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Exchange ID to save as a note." }
                },
                "required": ["id"]
            }
        }),
        json!({
            "name": "media_list",
            "description": "List MortisBox media library records (screenshots, recordings, audio) and folders. Returns total, returned, offset, hasMore, nextOffset, local absPath, folderName, dimensions, durationMs, and transcript preview.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Matches title or transcript text." },
                    "kind": { "type": "string", "enum": ["all", "screenshot", "recording", "audio"], "description": "Default all." },
                    "folder": { "type": "string", "description": "Folder name filter, or 'ungrouped' for items without a folder." },
                    "offset": { "type": "integer", "minimum": 0, "description": "Items to skip for pagination (default 0)." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Default 20." }
                }
            }
        }),
        json!({
            "name": "media_save",
            "description": "Copy a local image/video/audio file (or base64 image) into MortisBox Media Library with optional display title and folder (reuses existing folder or creates it if new; omit for ungrouped).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "filePath": { "type": "string", "description": "Absolute local file path (source file is copied, not removed)." },
                    "imageBase64": { "type": "string", "description": "Raw or data-URL base64 image bytes (prefer filePath for large images)." },
                    "ext": { "type": "string", "description": "Image extension for imageBase64 (default png)." },
                    "title": { "type": "string", "description": "Display name shown in Media Library." },
                    "folder": { "type": "string", "description": "Target folder name (auto-created if missing; omit or empty for ungrouped)." }
                }
            }
        }),
        json!({
            "name": "media_move",
            "description": "Move one or more Media Library items to a target folder (reuses existing or creates new folder; omit/empty folder moves to ungrouped).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ids": { "type": "array", "items": { "type": "string" }, "minItems": 1 },
                    "folder": { "type": "string", "description": "Target folder name (auto-created if missing; omit or empty for ungrouped)." }
                },
                "required": ["ids"]
            }
        }),
        json!({
            "name": "reminders_list",
            "description": "List MortisBox reminders by status. Returns total, returned, offset, hasMore, nextOffset, and items.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "status": { "type": "string", "enum": ["pending", "snoozed", "done", "all"], "description": "Default pending." },
                    "offset": { "type": "integer", "minimum": 0, "description": "Items to skip for pagination (default 0)." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Default 50." }
                }
            }
        }),
        json!({
            "name": "reminders_upsert",
            "description": "Create or update a MortisBox reminder (omitted fields keep existing values on update). Syncs live to the Reminders UI.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Omit to create." },
                    "title": { "type": "string" },
                    "description": { "type": "string" },
                    "noteId": { "type": "string" },
                    "triggerAt": { "type": "integer", "description": "Unix timestamp in milliseconds." },
                    "repeatRule": { "type": "string", "enum": ["none", "daily", "workday", "weekly", "monthly", "interval"] },
                    "intervalMinutes": { "type": "integer", "minimum": 0 },
                    "status": { "type": "string", "enum": ["pending", "snoozed", "done"] }
                }
            }
        }),
        json!({
            "name": "notes_list",
            "description": "List or read notes. Pass id for one note with contentOffset/contentLimit pagination, or query/tag to search with offset/limit pagination. Use includeContent=false to scan titles/tags cheaply. Returns total, returned, offset, hasMore, nextOffset, and items.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "query": { "type": "string", "description": "Searches title, content, tags, attachment names." },
                    "tag": { "type": "string" },
                    "includeTrash": { "type": "boolean", "description": "True lists Trash only (default false)." },
                    "includeContent": { "type": "boolean", "description": "Default true." },
                    "contentOffset": { "type": "integer", "minimum": 0 },
                    "contentLimit": { "type": "integer", "minimum": 1, "maximum": 131072, "description": "Default 8192." },
                    "offset": { "type": "integer", "minimum": 0, "description": "Items to skip for list pagination (default 0)." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Default 20." }
                }
            }
        }),
        json!({
            "name": "notes_upsert",
            "description": "Create or update a note by id (omitted fields keep existing values). Warning: content and tags replace the existing value wholesale (not append)—read via notes_list first if appending. Syncs live to the Notes UI.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Omit to create." },
                    "title": { "type": "string" },
                    "content": { "type": "string", "description": "Plain text or editor HTML; replaces full body." },
                    "tags": { "type": "array", "items": { "type": "string" }, "description": "Replaces existing tags." },
                    "isPinned": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "notes_soft_delete",
            "description": "Move a MortisBox note to Trash (reversible soft delete; permanent deletion is not exposed).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Note ID to move to Trash." }
                },
                "required": ["id"]
            }
        }),
        json!({
            "name": "clipboard_list",
            "description": "Read-only access to MortisBox clipboard history items (text, files, and image metadata). Returns total, returned, offset, hasMore, nextOffset, and items.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional keyword filter." },
                    "kind": { "type": "string", "enum": ["all", "text", "image", "files"], "description": "Item kind filter (default all)." },
                    "offset": { "type": "integer", "minimum": 0, "description": "Items to skip for pagination (default 0)." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Max items to return (default 20)." }
                }
            }
        }),
    ]
}

// ==================== Tool Execution ====================

async fn call_tool(
    app: &AppHandle,
    state: &AppState,
    mask_sensitive_headers: bool,
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    match name {
        "proxy_get_status" => serde_json::to_value(proxy::build_status(state)).map_err(|e| e.to_string()),
        "proxy_set_running" => tool_proxy_set_running(app, state, args).await,
        "proxy_search_exchanges" => tool_proxy_search_exchanges(state, args).await,
        "proxy_get_exchange" => tool_proxy_get_exchange(state, mask_sensitive_headers, args),
        "proxy_list_running_apps" => {
            let items = proxy::list_running_apps_internal(state);
            Ok(json!({ "returned": items.len(), "items": items }))
        }
        "proxy_clear_exchanges" => {
            let st = proxy::clear_exchanges_internal(app, state);
            serde_json::to_value(st).map_err(|e| e.to_string())
        }
        "proxy_save_body_to_file" => tool_proxy_save_body_to_file(state, args),
        "proxy_list_rules" => tool_proxy_list_rules(state, args),
        "proxy_upsert_rule_group" => tool_proxy_upsert_rule_group(app, state, args),
        "proxy_delete_rule_group" => tool_proxy_delete_rule_group(app, state, args),
        "proxy_upsert_rule" => tool_proxy_upsert_rule(app, state, args),
        "proxy_delete_rule" => tool_proxy_delete_rule(app, state, args),
        "proxy_exchange_to_note" => tool_proxy_exchange_to_note(app, state, args),
        "proxy_replay_request" => tool_proxy_replay_request(app, state, args).await,
        "proxy_get_filter_config" => {
            let cfg = state.db().get_proxy_filter_config()?;
            serde_json::to_value(cfg).map_err(|e| e.to_string())
        }
        "proxy_save_filter_config" => tool_proxy_save_filter_config(app, state, args),
        "proxy_get_fault_config" => {
            let cfg = state.db().get_proxy_fault_config()?;
            serde_json::to_value(cfg).map_err(|e| e.to_string())
        }
        "proxy_set_fault_config" => tool_proxy_set_fault_config(app, state, args),
        "media_list" => tool_media_list(state, args),
        "media_save" => tool_media_save(app, state, args),
        "media_move" => tool_media_move(app, state, args),
        "reminders_list" => tool_reminders_list(state, args),
        "reminders_upsert" => tool_reminders_upsert(app, state, args),
        "notes_list" => tool_notes_list(state, args),
        "notes_upsert" => tool_notes_upsert(app, state, args),
        "notes_soft_delete" => tool_notes_soft_delete(app, state, args),
        "clipboard_list" => tool_clipboard_list(state, args),
        _ => Err(format!("Unknown tool: {name}")),
    }
}

async fn tool_proxy_set_running(
    app: &AppHandle,
    state: &AppState,
    args: &Value,
) -> Result<Value, String> {
    let running = args
        .get("running")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| "Missing required boolean argument 'running'".to_string())?;
    let paused = args.get("paused").and_then(|v| v.as_bool());

    let status = if running {
        let port = args
            .get("port")
            .and_then(|v| v.as_u64())
            .map(|p| p.clamp(1024, 65535) as u16);
        let allow_lan = args.get("allowLan").and_then(|v| v.as_bool());
        let enable_sys = args.get("enableSystemProxy").and_then(|v| v.as_bool());

        let needs_start = !proxy::is_proxy_running(state)
            || port.is_some()
            || allow_lan.is_some()
            || enable_sys.is_some();

        let st = if needs_start {
            proxy::start_proxy_internal(app, state, port, allow_lan, enable_sys).await?
        } else {
            proxy::build_status(state)
        };
        if let Some(p) = paused {
            proxy::set_paused_internal(app, state, p)
        } else {
            st
        }
    } else {
        proxy::stop_proxy_internal(app, state)
    };

    serde_json::to_value(status).map_err(|e| e.to_string())
}

#[derive(Default)]
struct ExchangeSearchFilters {
    method: Option<String>,
    host: Option<String>,
    path: Option<String>,
    client_app: Option<String>,
    content_type: Option<String>,
    only_errors: bool,
    only_mocked: bool,
    only_rewritten: bool,
    since_ts: Option<i64>,
    until_ts: Option<i64>,
    status_min: Option<u16>,
    status_max: Option<u16>,
    before_seq: Option<u64>,
    after_seq: Option<u64>,
}

fn matches_exchange_filters(s: &ProxyExchangeSummary, f: &ExchangeSearchFilters) -> bool {
    if let Some(ref m) = f.method {
        if !s.method.eq_ignore_ascii_case(m) {
            return false;
        }
    }
    if let Some(ref h) = f.host {
        if !s.host.to_ascii_lowercase().contains(h) {
            return false;
        }
    }
    if let Some(ref p) = f.path {
        if !s.path.to_ascii_lowercase().contains(p) {
            return false;
        }
    }
    if let Some(ref app_q) = f.client_app {
        if !s.client_app.to_ascii_lowercase().contains(app_q) {
            return false;
        }
    }
    if let Some(ref ct) = f.content_type {
        if !s.content_type.to_ascii_lowercase().contains(ct) {
            return false;
        }
    }
    if f.only_errors && s.error.is_none() && s.status > 0 && s.status < 400 {
        return false;
    }
    if f.only_mocked && !s.is_mocked {
        return false;
    }
    if f.only_rewritten && !s.has_rewrite {
        return false;
    }
    if let Some(min_ts) = f.since_ts {
        if s.started_at < min_ts {
            return false;
        }
    }
    if let Some(max_ts) = f.until_ts {
        if s.started_at > max_ts {
            return false;
        }
    }
    if let Some(min_s) = f.status_min {
        if s.status < min_s {
            return false;
        }
    }
    if let Some(max_s) = f.status_max {
        if s.status > max_s {
            return false;
        }
    }
    if let Some(b_seq) = f.before_seq {
        if s.seq >= b_seq {
            return false;
        }
    }
    if let Some(a_seq) = f.after_seq {
        if s.seq <= a_seq {
            return false;
        }
    }
    true
}

async fn tool_proxy_search_exchanges(state: &AppState, args: &Value) -> Result<Value, String> {
    let query = args
        .get("query")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let filters = ExchangeSearchFilters {
        method: args
            .get("method")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty()),
        host: args
            .get("host")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty()),
        path: args
            .get("path")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty()),
        client_app: args
            .get("clientApp")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty()),
        content_type: args
            .get("contentType")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty()),
        only_errors: args
            .get("onlyErrors")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        only_mocked: args
            .get("onlyMocked")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        only_rewritten: args
            .get("onlyRewritten")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        since_ts: args.get("sinceTs").and_then(|v| v.as_i64()),
        until_ts: args.get("untilTs").and_then(|v| v.as_i64()),
        status_min: args
            .get("statusMin")
            .and_then(|v| v.as_u64())
            .map(|n| n as u16),
        status_max: args
            .get("statusMax")
            .and_then(|v| v.as_u64())
            .map(|n| n as u16),
        before_seq: args.get("beforeSeq").and_then(|v| v.as_u64()),
        after_seq: args.get("afterSeq").and_then(|v| v.as_u64()),
    };
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(50)
        .clamp(1, 200) as usize;
    let newest_first = args
        .get("newestFirst")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let wait_ms = args
        .get("waitMs")
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
        .clamp(0, 15_000);

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
    loop {
        let result = run_proxy_search(state, query, &filters, limit, newest_first);
        let returned = result
            .get("returned")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if returned > 0 || wait_ms == 0 || tokio::time::Instant::now() >= deadline {
            return Ok(result);
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let step = remaining.min(std::time::Duration::from_millis(200));
        tokio::time::sleep(step).await;
    }
}

fn run_proxy_search(
    state: &AppState,
    query: &str,
    filters: &ExchangeSearchFilters,
    limit: usize,
    newest_first: bool,
) -> Value {
    let (latest_seq, mut matched): (Option<u64>, Vec<ProxyExchangeSummary>) = {
        let guard = state.proxy.lock();
        let Some(rt) = guard.as_ref() else {
            return json!({
                "total": 0,
                "returned": 0,
                "hasMore": false,
                "latestSeq": null,
                "nextBeforeSeq": null,
                "nextAfterSeq": null,
                "items": [],
            });
        };
        let store = rt.ctx.store.lock();
        let latest = store.items.back().map(|e| e.summary.seq);
        let id_filter: Option<std::collections::HashSet<String>> = if query.is_empty() {
            None
        } else {
            Some(store.search_exchange_ids(query).into_iter().collect())
        };
        let list = store
            .items
            .iter()
            .filter_map(|entry| {
                let s = &entry.summary;
                if let Some(ref set) = id_filter {
                    if !set.contains(&s.id) {
                        return None;
                    }
                }
                if !matches_exchange_filters(s, filters) {
                    return None;
                }
                Some(s.clone())
            })
            .collect();
        (latest, list)
    };

    if newest_first {
        matched.reverse();
    }
    let total = matched.len();
    let has_more = total > limit;
    matched.truncate(limit);
    let returned = matched.len();
    let next_before_seq = if newest_first && has_more {
        matched.last().map(|s| s.seq)
    } else {
        None
    };
    let next_after_seq = if !newest_first && has_more {
        matched.last().map(|s| s.seq)
    } else {
        None
    };
    let items: Vec<Value> = matched.iter().map(compact_exchange_summary).collect();

    json!({
        "total": total,
        "returned": returned,
        "hasMore": has_more,
        "latestSeq": latest_seq,
        "nextBeforeSeq": next_before_seq,
        "nextAfterSeq": next_after_seq,
        "items": items,
    })
}

fn tool_proxy_save_body_to_file(state: &AppState, args: &Value) -> Result<Value, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing required argument 'id'".to_string())?;
    let side = args
        .get("side")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing required argument 'side'".to_string())?;
    let target_path = args
        .get("targetPath")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing required argument 'targetPath'".to_string())?;
    let saved_bytes = proxy::save_body_to_file_internal(state, id, side, target_path)?;
    Ok(json!({
        "savedBytes": saved_bytes,
        "targetPath": target_path,
        "side": side,
        "id": id,
    }))
}

fn tool_proxy_upsert_rule_group(
    app: &AppHandle,
    state: &AppState,
    args: &Value,
) -> Result<Value, String> {
    let db = state.db();
    let req_id = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let existing = if let Some(id) = req_id {
        db.ensure_default_proxy_group()?
            .into_iter()
            .find(|g| g.id == id)
    } else {
        None
    };

    let mut group = existing.unwrap_or_else(|| ProxyRuleGroup {
        id: req_id.unwrap_or("").to_string(),
        name: String::new(),
        enabled: true,
        sort_order: 0,
        created_at: 0,
        updated_at: 0,
    });

    if let Some(v) = args.get("name").and_then(|v| v.as_str()) {
        group.name = v.trim().to_string();
    }
    if let Some(v) = args.get("enabled").and_then(|v| v.as_bool()) {
        group.enabled = v;
    }
    if let Some(v) = args.get("sortOrder").and_then(|v| v.as_i64()) {
        group.sort_order = v as i32;
    }
    if group.name.trim().is_empty() {
        return Err("Missing required field 'name'".to_string());
    }

    let saved = proxy::upsert_rule_group_internal(app, state, group)?;
    serde_json::to_value(saved).map_err(|e| e.to_string())
}

fn tool_proxy_delete_rule_group(
    app: &AppHandle,
    state: &AppState,
    args: &Value,
) -> Result<Value, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing required argument 'id'".to_string())?;
    proxy::delete_rule_group_internal(app, state, id)?;
    Ok(json!({ "deleted": true, "id": id }))
}

fn tool_proxy_exchange_to_note(
    app: &AppHandle,
    state: &AppState,
    args: &Value,
) -> Result<Value, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing required argument 'id'".to_string())?;
    let note = proxy::exchange_to_note_internal(app, state, id)?;
    // Return metadata only so raw headers inside the saved note's cURL do not bypass redaction settings.
    Ok(json!({
        "saved": true,
        "noteId": note.id,
        "title": note.title,
        "tags": note.tags,
        "isPinned": note.is_pinned,
        "createdAt": note.created_at,
        "updatedAt": note.updated_at,
    }))
}

fn tool_proxy_get_exchange(
    state: &AppState,
    mask_sensitive_headers: bool,
    args: &Value,
) -> Result<Value, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing required argument 'id'".to_string())?;
    let side = args
        .get("side")
        .and_then(|v| v.as_str())
        .unwrap_or("both");
    let body_offset = args
        .get("bodyOffset")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let body_limit = args
        .get("bodyLimit")
        .and_then(|v| v.as_u64())
        .unwrap_or(DEFAULT_BODY_LIMIT_CHARS as u64)
        .clamp(1, MAX_BODY_LIMIT_CHARS as u64) as usize;

    let (mut detail, req_loaded, res_loaded) = {
        let guard = state.proxy.lock();
        let rt = guard
            .as_ref()
            .ok_or_else(|| "Proxy runtime is not initialized".to_string())?;
        let store = rt.ctx.store.lock();
        let d = store
            .get_detail(id)
            .ok_or_else(|| format!("Captured exchange not found: {id}"))?;
        let req_l = if side != "response" && d.req_body.state == "spilled" {
            store.load_body_on_demand(id, "request", false).ok()
        } else {
            None
        };
        let res_l = if side != "request" && d.res_body.state == "spilled" {
            store.load_body_on_demand(id, "response", false).ok()
        } else {
            None
        };
        (d, req_l, res_l)
    };

    if let Some(p) = req_loaded {
        detail.req_body = p;
    }
    if let Some(p) = res_loaded {
        detail.res_body = p;
    }

    if mask_sensitive_headers {
        detail.req_headers = mask_headers(&detail.req_headers);
        detail.res_headers = mask_headers(&detail.res_headers);
        detail.diff = detail.diff.map(|d| mask_diff(&d));
    }

    let req_body_json = if side == "response" {
        None
    } else {
        compact_body_window(&detail.req_body, body_offset, body_limit)
    };
    let res_body_json = if side == "request" {
        None
    } else {
        compact_body_window(&detail.res_body, body_offset, body_limit)
    };

    let mut out = match compact_exchange_summary(&detail.summary) {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    if res_body_json
        .as_ref()
        .and_then(|v| v.get("contentType"))
        .is_some()
    {
        out.remove("contentType");
    }
    out.insert("headersMasked".into(), Value::Bool(mask_sensitive_headers));
    let req_headers = flatten_headers(&detail.req_headers, Some(true));
    if !req_headers.is_empty() {
        out.insert("reqHeaders".into(), Value::Object(req_headers));
    }
    let res_headers = flatten_headers(&detail.res_headers, Some(false));
    if !res_headers.is_empty() {
        out.insert("resHeaders".into(), Value::Object(res_headers));
    }
    if let Some(body) = req_body_json {
        out.insert("reqBody".into(), body);
    }
    if let Some(body) = res_body_json {
        out.insert("resBody".into(), body);
    }
    if let Some(diff) = detail.diff.as_ref().and_then(compact_diff) {
        out.insert("diff".into(), diff);
    }
    Ok(Value::Object(out))
}

fn tool_proxy_list_rules(state: &AppState, args: &Value) -> Result<Value, String> {
    let group_id = args
        .get("groupId")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let db = state.db();
    let groups = db.ensure_default_proxy_group()?;
    let rules = db.list_proxy_rules(group_id)?;
    let compact_rules: Vec<Value> = rules.iter().map(compact_rule).collect();
    Ok(json!({
        "groups": groups,
        "rules": compact_rules,
    }))
}

fn tool_proxy_upsert_rule(
    app: &AppHandle,
    state: &AppState,
    args: &Value,
) -> Result<Value, String> {
    let db = state.db();
    let groups = db.ensure_default_proxy_group()?;
    let default_group_id = groups
        .first()
        .map(|g| g.id.clone())
        .unwrap_or_else(|| "default".into());

    let req_id = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let existing = if let Some(id) = req_id {
        db.list_proxy_rules(None)?.into_iter().find(|r| r.id == id)
    } else {
        None
    };

    let mut rule = existing.unwrap_or_else(|| ProxyRule {
        id: req_id.unwrap_or("").to_string(),
        group_id: default_group_id,
        name: String::new(),
        enabled: true,
        sort_order: 0,
        match_pattern: String::new(),
        match_type: "wildcard".into(),
        methods: Vec::new(),
        rule_kind: "mock".into(),
        map_remote_url: String::new(),
        rewrite_host: true,
        rewrite_cookie: false,
        auto_cors: false,
        skip_tls_verify: false,
        header_ops: Vec::new(),
        mock_status: 200,
        mock_content_type: "application/json; charset=utf-8".into(),
        mock_body: String::new(),
        map_local_path: String::new(),
        fault: None,
        created_at: 0,
        updated_at: 0,
    });

    if let Some(v) = args.get("groupId").and_then(|v| v.as_str()) {
        if !v.trim().is_empty() {
            rule.group_id = v.trim().to_string();
        }
    }
    if let Some(v) = args.get("name").and_then(|v| v.as_str()) {
        rule.name = v.to_string();
    }
    if let Some(v) = args.get("enabled").and_then(|v| v.as_bool()) {
        rule.enabled = v;
    }
    if let Some(v) = args.get("sortOrder").and_then(|v| v.as_i64()) {
        rule.sort_order = v as i32;
    }
    if let Some(v) = args.get("matchPattern").and_then(|v| v.as_str()) {
        rule.match_pattern = v.trim().to_string();
    }
    if let Some(v) = args.get("matchType").and_then(|v| v.as_str()) {
        if !matches!(v, "wildcard" | "regex" | "contains") {
            return Err(format!("Invalid matchType '{v}'"));
        }
        rule.match_type = v.to_string();
    }
    if let Some(v) = args.get("methods") {
        let parsed: Vec<String> = serde_json::from_value(v.clone())
            .map_err(|e| format!("Invalid 'methods' array: {e}"))?;
        rule.methods = parsed
            .into_iter()
            .map(|m| m.trim().to_ascii_uppercase())
            .filter(|m| !m.is_empty())
            .collect();
    }
    if let Some(v) = args.get("ruleKind").and_then(|v| v.as_str()) {
        if !matches!(v, "mock" | "map_local" | "map_remote" | "header" | "fault") {
            return Err(format!("Invalid ruleKind '{v}'"));
        }
        rule.rule_kind = v.to_string();
    }
    if let Some(v) = args.get("mapRemoteUrl").and_then(|v| v.as_str()) {
        rule.map_remote_url = v.trim().to_string();
    }
    if let Some(v) = args.get("rewriteHost").and_then(|v| v.as_bool()) {
        rule.rewrite_host = v;
    }
    if let Some(v) = args.get("rewriteCookie").and_then(|v| v.as_bool()) {
        rule.rewrite_cookie = v;
    }
    if let Some(v) = args.get("autoCors").and_then(|v| v.as_bool()) {
        rule.auto_cors = v;
    }
    if let Some(v) = args.get("skipTlsVerify").and_then(|v| v.as_bool()) {
        rule.skip_tls_verify = v;
    }
    if let Some(v) = args.get("headerOps") {
        let ops: Vec<ProxyHeaderOp> = serde_json::from_value(v.clone())
            .map_err(|e| format!("Invalid 'headerOps': {e}"))?;
        rule.header_ops = ops;
    }
    if let Some(v) = args.get("mockStatus").and_then(|v| v.as_u64()) {
        rule.mock_status = v.clamp(100, 599) as u16;
    }
    if let Some(v) = args.get("mockContentType").and_then(|v| v.as_str()) {
        rule.mock_content_type = v.to_string();
    }
    if let Some(v) = args.get("mockBody").and_then(|v| v.as_str()) {
        rule.mock_body = v.to_string();
    }
    if let Some(v) = args.get("mapLocalPath").and_then(|v| v.as_str()) {
        rule.map_local_path = v.trim().to_string();
    }
    if let Some(v) = args.get("fault") {
        let fault: Option<ProxyRuleFault> =
            serde_json::from_value(v.clone()).map_err(|e| format!("Invalid 'fault': {e}"))?;
        rule.fault = fault;
    }

    if rule.match_pattern.trim().is_empty() {
        return Err("Missing required field 'matchPattern'".to_string());
    }
    if rule.rule_kind == "map_local" && rule.map_local_path.trim().is_empty() {
        return Err("map_local rule requires 'mapLocalPath'".to_string());
    }
    if rule.rule_kind == "map_remote" && rule.map_remote_url.trim().is_empty() {
        return Err("map_remote rule requires 'mapRemoteUrl'".to_string());
    }
    if rule.name.trim().is_empty() {
        rule.name = format!("[{}] {}", rule.rule_kind, rule.match_pattern);
    }

    let saved = proxy::upsert_rule_internal(app, state, rule)?;
    Ok(compact_rule_ack(&saved))
}

fn tool_proxy_delete_rule(
    app: &AppHandle,
    state: &AppState,
    args: &Value,
) -> Result<Value, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing required argument 'id'".to_string())?;
    proxy::delete_rule_internal(app, state, id)?;
    Ok(json!({ "deleted": true, "id": id }))
}

async fn tool_proxy_replay_request(
    app: &AppHandle,
    state: &AppState,
    args: &Value,
) -> Result<Value, String> {
    let exchange_id = args
        .get("exchangeId")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut req = if let Some(id) = exchange_id {
        let detail = state
            .proxy
            .lock()
            .as_ref()
            .and_then(|rt| rt.ctx.store.lock().get_detail(id))
            .ok_or_else(|| format!("Source exchange not found: {id}"))?;
        let filtered_headers: Vec<ProxyHeaderEntry> = detail
            .req_headers
            .into_iter()
            .filter(|h| !h.name.eq_ignore_ascii_case("content-length") && !h.name.eq_ignore_ascii_case("host"))
            .collect();
        ProxyReplayRequest {
            method: detail.summary.method,
            url: detail.summary.url,
            headers: filtered_headers,
            body_text: detail.req_body.text,
            force_full_capture: false,
            skip_tls_verify: false,
        }
    } else {
        ProxyReplayRequest {
            method: "GET".into(),
            url: String::new(),
            headers: Vec::new(),
            body_text: None,
            force_full_capture: false,
            skip_tls_verify: false,
        }
    };

    if let Some(v) = args.get("method").and_then(|v| v.as_str()) {
        if !v.trim().is_empty() {
            req.method = v.trim().to_ascii_uppercase();
        }
    }
    if let Some(v) = args.get("url").and_then(|v| v.as_str()) {
        if !v.trim().is_empty() {
            req.url = v.trim().to_string();
        }
    }
    if let Some(v) = args.get("headers") {
        let parsed: Vec<ProxyHeaderEntry> =
            serde_json::from_value(v.clone()).map_err(|e| format!("Invalid 'headers': {e}"))?;
        req.headers = parsed;
    }
    if let Some(v) = args.get("bodyText") {
        req.body_text = if v.is_null() {
            None
        } else {
            Some(v.as_str().unwrap_or("").to_string())
        };
    }
    if let Some(v) = args.get("forceFullCapture").and_then(|v| v.as_bool()) {
        req.force_full_capture = v;
    }
    if let Some(v) = args.get("skipTlsVerify").and_then(|v| v.as_bool()) {
        req.skip_tls_verify = v;
    }

    if req.url.trim().is_empty() {
        return Err("Either 'exchangeId' or 'url' is required".to_string());
    }

    let summary = proxy::replay_request_internal(app, state, req).await?;
    Ok(compact_exchange_summary(&summary))
}

fn tool_proxy_save_filter_config(
    app: &AppHandle,
    state: &AppState,
    args: &Value,
) -> Result<Value, String> {
    let mut cfg = state.db().get_proxy_filter_config()?;
    if let Some(v) = args.get("appMode").and_then(|v| v.as_str()) {
        if !matches!(v, "all" | "whitelist" | "blacklist") {
            return Err(format!("Invalid appMode '{v}'"));
        }
        cfg.app_mode = v.to_string();
    }
    if let Some(v) = args.get("appList") {
        let list: Vec<String> = serde_json::from_value(v.clone())
            .map_err(|e| format!("Invalid 'appList': {e}"))?;
        cfg.app_list = list
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    if let Some(v) = args.get("urlMode").and_then(|v| v.as_str()) {
        if !matches!(v, "all" | "whitelist" | "blacklist") {
            return Err(format!("Invalid urlMode '{v}'"));
        }
        cfg.url_mode = v.to_string();
    }
    if let Some(v) = args.get("urlList") {
        let list: Vec<String> = serde_json::from_value(v.clone())
            .map_err(|e| format!("Invalid 'urlList': {e}"))?;
        cfg.url_list = list
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    if let Some(v) = args.get("builtinPassthroughEnabled").and_then(|v| v.as_bool()) {
        cfg.builtin_passthrough_enabled = v;
    }
    if let Some(v) = args.get("rulesOverrideFilter").and_then(|v| v.as_bool()) {
        cfg.rules_override_filter = v;
    }
    if let Some(v) = args.get("fullCapturePatterns") {
        let list: Vec<String> = serde_json::from_value(v.clone())
            .map_err(|e| format!("Invalid 'fullCapturePatterns': {e}"))?;
        cfg.full_capture_patterns = list
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }

    let saved = proxy::save_filter_config_internal(app, state, cfg)?;
    let mut val = serde_json::to_value(saved).map_err(|e| e.to_string())?;
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "note".into(),
            Value::String(
                "Filter changes apply immediately to new connections. Existing TLS/HTTP2 keep-alive connections must reload the page or open a new tab to re-run HTTPS CONNECT filtering.".into(),
            ),
        );
    }
    Ok(val)
}

fn tool_proxy_set_fault_config(
    app: &AppHandle,
    state: &AppState,
    args: &Value,
) -> Result<Value, String> {
    let mut cfg: ProxyFaultConfig = state.db().get_proxy_fault_config()?;
    if let Some(v) = args.get("enabled").and_then(|v| v.as_bool()) {
        cfg.enabled = v;
    }
    if let Some(v) = args.get("delaySec").and_then(|v| v.as_f64()) {
        cfg.delay_sec = v.clamp(0.0, 60.0);
    }
    if let Some(v) = args.get("errorEnabled").and_then(|v| v.as_bool()) {
        cfg.error_enabled = v;
    }
    if let Some(v) = args.get("errorRatePct").and_then(|v| v.as_f64()) {
        cfg.error_rate_pct = (v as f32).clamp(0.0, 100.0);
    }
    if let Some(v) = args.get("errorMode").and_then(|v| v.as_str()) {
        if !matches!(v, "status" | "timeout" | "reset") {
            return Err(format!("Invalid errorMode '{v}'"));
        }
        cfg.error_mode = v.to_string();
    }
    if let Some(v) = args.get("errorStatus").and_then(|v| v.as_u64()) {
        cfg.error_status = v.clamp(100, 599) as u16;
    }
    if let Some(v) = args.get("errorBody").and_then(|v| v.as_str()) {
        cfg.error_body = v.to_string();
    }
    if let Some(v) = args.get("timeoutSec").and_then(|v| v.as_f64()) {
        cfg.timeout_sec = v.clamp(0.1, 120.0);
    }
    if let Some(v) = args.get("bypassLocalhost").and_then(|v| v.as_bool()) {
        cfg.bypass_localhost = v;
    }
    if let Some(v) = args.get("bypassOptions").and_then(|v| v.as_bool()) {
        cfg.bypass_options = v;
    }
    if let Some(v) = args.get("applyToMock").and_then(|v| v.as_bool()) {
        cfg.apply_to_mock = v;
    }

    let saved = proxy::save_fault_config_internal(app, state, cfg)?;
    serde_json::to_value(saved).map_err(|e| e.to_string())
}

fn tool_notes_list(state: &AppState, args: &Value) -> Result<Value, String> {
    let note_id = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
    let tag = args.get("tag").and_then(|v| v.as_str()).unwrap_or("");
    let include_trash = args
        .get("includeTrash")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let include_content = args
        .get("includeContent")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let content_offset = args
        .get("contentOffset")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let content_limit = args
        .get("contentLimit")
        .and_then(|v| v.as_u64())
        .unwrap_or(8_192)
        .clamp(1, 131_072) as usize;
    let offset = args
        .get("offset")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(20)
        .clamp(1, 100) as usize;

    let rows = if let Some(id) = note_id {
        match state.db().get_note(id)? {
            Some(note) => vec![note],
            None => return Err(format!("Note not found: {id}")),
        }
    } else {
        state.db().list_notes(query, tag, include_trash)?
    };

    let total = rows.len();
    let items: Vec<Value> = rows
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|n| {
            let mut obj = json!({
                "id": n.id,
                "title": n.title,
                "tags": n.tags,
                "isPinned": n.is_pinned,
                "isDeleted": n.is_deleted,
                "attachmentCount": n.attachments.len(),
                "createdAt": n.created_at,
                "updatedAt": n.updated_at,
            });
            if include_content {
                let (slice, total_chars, has_more, next_offset) =
                    slice_text_window(&n.content, content_offset, content_limit);
                if let Some(m) = obj.as_object_mut() {
                    m.insert("content".into(), Value::String(slice));
                    m.insert("contentOffset".into(), json!(content_offset));
                    m.insert("totalContentChars".into(), json!(total_chars));
                    m.insert("hasMoreContent".into(), json!(has_more));
                    m.insert("nextContentOffset".into(), json!(next_offset));
                }
            }
            obj
        })
        .collect();
    let (has_more, next_offset) = paginate_bounds(total, offset, items.len());

    Ok(json!({
        "total": total,
        "returned": items.len(),
        "offset": offset,
        "hasMore": has_more,
        "nextOffset": next_offset,
        "items": items,
    }))
}

fn tool_notes_upsert(
    app: &AppHandle,
    state: &AppState,
    args: &Value,
) -> Result<Value, String> {
    let req_id = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let existing = if let Some(id) = req_id {
        state.db().get_note(id)?
    } else {
        None
    };

    let mut payload = match existing {
        Some(n) => UpsertNotePayload {
            id: Some(n.id),
            title: n.title,
            content: n.content,
            tags: n.tags,
            is_pinned: n.is_pinned,
        },
        None => UpsertNotePayload {
            id: req_id.map(str::to_string),
            title: String::new(),
            content: String::new(),
            tags: Vec::new(),
            is_pinned: false,
        },
    };

    if let Some(v) = args.get("title").and_then(|v| v.as_str()) {
        payload.title = v.to_string();
    }
    if let Some(v) = args.get("content").and_then(|v| v.as_str()) {
        payload.content = v.to_string();
    }
    if let Some(v) = args.get("tags") {
        let tags: Vec<String> = serde_json::from_value(v.clone())
            .map_err(|e| format!("Invalid 'tags': {e}"))?;
        payload.tags = tags
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    if let Some(v) = args.get("isPinned").and_then(|v| v.as_bool()) {
        payload.is_pinned = v;
    }

    if payload.title.trim().is_empty() && payload.content.trim().is_empty() {
        return Err("At least one of 'title' or 'content' must be non-empty".to_string());
    }

    let saved = state.db().upsert_note(&payload)?;
    let _ = app.emit("notes-updated", ());
    Ok(json!({
        "id": saved.id,
        "title": saved.title,
        "tags": saved.tags,
        "isPinned": saved.is_pinned,
        "contentChars": saved.content.chars().count(),
        "createdAt": saved.created_at,
        "updatedAt": saved.updated_at,
    }))
}

fn tool_notes_soft_delete(
    app: &AppHandle,
    state: &AppState,
    args: &Value,
) -> Result<Value, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing required argument 'id'".to_string())?;
    if state.db().get_note(id)?.is_none() {
        return Err(format!("Note not found: {id}"));
    }
    state.db().soft_delete_note(id)?;
    let _ = app.emit("notes-updated", ());
    Ok(json!({
        "deleted": true,
        "movedToTrash": true,
        "id": id,
    }))
}

fn resolve_or_create_media_folder(
    db: &crate::storage::db::Database,
    raw_folder: Option<&str>,
) -> Result<(Option<String>, Option<String>), String> {
    let trimmed = raw_folder.map(str::trim).unwrap_or("");
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("ungrouped")
        || trimmed.eq_ignore_ascii_case("__ungrouped__")
    {
        return Ok((None, None));
    }
    let folders = db.list_media_folders()?;
    if let Some(existing) = folders
        .into_iter()
        .find(|f| f.name.eq_ignore_ascii_case(trimmed))
    {
        return Ok((Some(existing.id), Some(existing.name)));
    }
    let created = db.create_media_folder(trimmed)?;
    Ok((Some(created.id), Some(created.name)))
}

fn tool_media_list(state: &AppState, args: &Value) -> Result<Value, String> {
    let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
    let kind = args.get("kind").and_then(|v| v.as_str()).unwrap_or("all");
    if !matches!(kind, "all" | "screenshot" | "recording" | "audio") {
        return Err(format!("Invalid kind '{kind}'"));
    }
    let folder_filter = args
        .get("folder")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let offset = args
        .get("offset")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(20)
        .clamp(1, 100) as usize;

    let folders = state.db().list_media_folders()?;
    let folder_map: HashMap<String, String> = folders
        .iter()
        .map(|f| (f.id.clone(), f.name.clone()))
        .collect();
    let target_folder_id: Option<Option<String>> = match folder_filter {
        None => None,
        Some(f) if f.eq_ignore_ascii_case("ungrouped") || f.eq_ignore_ascii_case("__ungrouped__") => {
            Some(None)
        }
        Some(name) => {
            let found = folders
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case(name))
                .map(|f| f.id.clone());
            match found {
                Some(fid) => Some(Some(fid)),
                None => {
                    return Ok(json!({
                        "folders": folders.iter().map(|f| json!({ "id": f.id, "name": f.name })).collect::<Vec<_>>(),
                        "total": 0,
                        "returned": 0,
                        "offset": offset,
                        "hasMore": false,
                        "nextOffset": null,
                        "items": []
                    }));
                }
            }
        }
    };

    let data_root = state.storage.read().data_root.clone();
    let rows = state.db().list_media_records(kind, query)?;
    let mut total = 0usize;
    let mut items = Vec::new();
    for rec in rows {
        if let Some(ref want) = target_folder_id {
            if rec.folder_id.as_ref() != want.as_ref() {
                continue;
            }
        }
        if total >= offset && items.len() < limit {
            let abs_path = data_root.join(&rec.rel_path).to_string_lossy().to_string();
            let folder_name = rec
                .folder_id
                .as_ref()
                .and_then(|fid| folder_map.get(fid).cloned());
            let transcript_preview: String = rec.transcript_text.chars().take(400).collect();
            items.push(json!({
                "id": rec.id,
                "kind": rec.kind,
                "title": rec.title,
                "folderId": rec.folder_id,
                "folderName": folder_name,
                "absPath": abs_path,
                "width": rec.width,
                "height": rec.height,
                "fps": rec.fps,
                "durationMs": rec.duration_ms,
                "byteSize": rec.byte_size,
                "transcriptPreview": transcript_preview,
                "createdAt": rec.created_at,
            }));
        }
        total += 1;
    }
    let (has_more, next_offset) = paginate_bounds(total, offset, items.len());

    Ok(json!({
        "folders": folders.iter().map(|f| json!({ "id": f.id, "name": f.name })).collect::<Vec<_>>(),
        "total": total,
        "returned": items.len(),
        "offset": offset,
        "hasMore": has_more,
        "nextOffset": next_offset,
        "items": items,
    }))
}

fn tool_media_save(app: &AppHandle, state: &AppState, args: &Value) -> Result<Value, String> {
    let file_path = args
        .get("filePath")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let image_b64 = args
        .get("imageBase64")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if file_path.is_none() && image_b64.is_none() {
        return Err("Provide either 'filePath' or 'imageBase64'".to_string());
    }
    let title_arg = args
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let folder_arg = args.get("folder").and_then(|v| v.as_str());

    let data_root = state.storage.read().data_root.clone();
    let (kind, dir, prefix, ext, rel_path, abs_out, stem, default_title, width, height, fps, duration_ms, byte_size) =
        if let Some(fp) = file_path {
            let src = Path::new(fp);
            if !src.is_file() {
                return Err(format!("File not found: {fp}"));
            }
            let ext = src
                .extension()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let (kind, dir, prefix) = match ext.as_str() {
                "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" => ("screenshot", "screenshots", "shot"),
                "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" | "flv" | "ts" | "wmv" => {
                    ("recording", "recordings", "video")
                }
                "mp3" | "m4a" | "wav" | "ogg" | "flac" | "aac" => ("audio", "audio", "audio"),
                _ => return Err(format!("Unsupported media extension '.{ext}'")),
            };
            let (rel, stem) =
                crate::storage::allocate_timestamped_rel_path(&data_root, dir, prefix, &ext);
            let abs = data_root.join(&rel);
            fs::copy(src, &abs).map_err(|e| format!("Failed to copy media file: {e}"))?;
            let size = fs::metadata(&abs).map(|m| m.len()).unwrap_or(0);
            let default_title = src
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| stem.clone());
            let (w, h, fps, dur) = if kind == "screenshot" {
                let (iw, ih) = image::image_dimensions(&abs).unwrap_or((0, 0));
                (iw, ih, 0, 0)
            } else {
                let meta = recorder::probe_media_meta(&data_root, &abs);
                (meta.width, meta.height, meta.fps, meta.duration_ms)
            };
            (kind, dir, prefix, ext, rel, abs, stem, default_title, w, h, fps, dur, size)
        } else {
            let raw = image_b64.unwrap();
            let (inferred_ext, payload) = if let Some(rest) = raw.strip_prefix("data:") {
                let (hdr, b64) = rest
                    .split_once(",")
                    .ok_or_else(|| "Invalid data URL in 'imageBase64'".to_string())?;
                let ie = if hdr.contains("jpeg") || hdr.contains("jpg") {
                    "jpg"
                } else if hdr.contains("webp") {
                    "webp"
                } else if hdr.contains("bmp") {
                    "bmp"
                } else if hdr.contains("gif") {
                    "gif"
                } else {
                    "png"
                };
                (ie.to_string(), b64.trim())
            } else {
                ("png".to_string(), raw)
            };
            let ext = args
                .get("ext")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().trim_start_matches('.').to_lowercase())
                .filter(|s| !s.is_empty())
                .unwrap_or(inferred_ext);
            if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif") {
                return Err(format!("Unsupported image extension '.{ext}'"));
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(payload)
                .map_err(|e| format!("Failed to decode 'imageBase64': {e}"))?;
            let (w, h) = image::load_from_memory(&bytes)
                .map(|img| (img.width(), img.height()))
                .unwrap_or((0, 0));
            let (rel, stem) = crate::storage::allocate_timestamped_rel_path(
                &data_root,
                "screenshots",
                "shot",
                &ext,
            );
            let abs = data_root.join(&rel);
            fs::write(&abs, &bytes).map_err(|e| format!("Failed to save image: {e}"))?;
            let size = bytes.len() as u64;
            ("screenshot", "screenshots", "shot", ext, rel, abs, stem.clone(), stem, w, h, 0, 0, size)
        };

    let _ = (dir, ext);

    let mut thumb_rel = String::new();
    if kind == "recording" {
        if let Some(ffmpeg) = crate::modules::asr::find_ffmpeg_binary(&data_root) {
            let (t_rel, _) =
                crate::storage::allocate_timestamped_rel_path(&data_root, "thumbs", prefix, "jpg");
            let t_abs = data_root.join(&t_rel);
            let mut th_cmd = Command::new(ffmpeg);
            platform::configure_background_command(&mut th_cmd);
            let _ = th_cmd
                .args(["-y", "-i"])
                .arg(&abs_out)
                .args(["-vframes", "1", "-vf", "scale=480:-2", "-q:v", "4"])
                .arg(&t_abs)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if t_abs.exists() {
                thumb_rel = t_rel;
            }
        }
    }

    let (folder_id, folder_name) = resolve_or_create_media_folder(&state.db(), folder_arg)?;
    let id = Uuid::new_v4().to_string();
    let title = title_arg.unwrap_or(default_title);
    let rec = MediaRecord {
        id: id.clone(),
        kind: kind.to_string(),
        title: title.clone(),
        rel_path,
        thumb_rel_path: thumb_rel,
        width,
        height,
        fps,
        duration_ms,
        byte_size,
        transcript_text: String::new(),
        folder_id: folder_id.clone(),
        created_at: Utc::now().timestamp_millis(),
    };
    let _ = stem;
    state.db().insert_media_record(&rec)?;
    let _ = app.emit("media-updated", ());

    Ok(json!({
        "id": rec.id,
        "kind": rec.kind,
        "title": rec.title,
        "folderId": folder_id,
        "folderName": folder_name,
        "absPath": abs_out.to_string_lossy(),
        "width": rec.width,
        "height": rec.height,
        "fps": rec.fps,
        "durationMs": rec.duration_ms,
        "byteSize": rec.byte_size,
        "createdAt": rec.created_at,
    }))
}

fn tool_media_move(app: &AppHandle, state: &AppState, args: &Value) -> Result<Value, String> {
    let ids: Vec<String> = args
        .get("ids")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if ids.is_empty() {
        return Err("Missing required non-empty array 'ids'".to_string());
    }
    let folder_arg = args.get("folder").and_then(|v| v.as_str());
    let (folder_id, folder_name) = resolve_or_create_media_folder(&state.db(), folder_arg)?;
    let moved = state
        .db()
        .move_media_records_to_folder(&ids, folder_id.as_deref())?;
    let _ = app.emit("media-updated", ());
    Ok(json!({
        "moved": moved,
        "folderId": folder_id,
        "folderName": folder_name,
    }))
}

fn tool_reminders_list(state: &AppState, args: &Value) -> Result<Value, String> {
    let status = args
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("pending");
    if !matches!(status, "pending" | "snoozed" | "done" | "all") {
        return Err(format!("Invalid status '{status}'"));
    }
    let offset = args
        .get("offset")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(50)
        .clamp(1, 100) as usize;
    let all = state.db().list_reminders(status)?;
    let total = all.len();
    let items: Vec<_> = all.into_iter().skip(offset).take(limit).collect();
    let returned = items.len();
    let (has_more, next_offset) = paginate_bounds(total, offset, returned);
    Ok(json!({
        "total": total,
        "returned": returned,
        "offset": offset,
        "hasMore": has_more,
        "nextOffset": next_offset,
        "items": items,
    }))
}

fn tool_reminders_upsert(
    app: &AppHandle,
    state: &AppState,
    args: &Value,
) -> Result<Value, String> {
    let id_opt = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let existing = if let Some(ref id) = id_opt {
        state.db().get_reminder(id)?
    } else {
        None
    };

    let title = args
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| existing.as_ref().map(|r| r.title.clone()))
        .ok_or_else(|| "Missing required string argument 'title'".to_string())?;
    let description = args
        .get("description")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| existing.as_ref().map(|r| r.description.clone()))
        .unwrap_or_default();
    let note_id = if args.get("noteId").is_some() {
        args.get("noteId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    } else {
        existing.as_ref().and_then(|r| r.note_id.clone())
    };
    let trigger_at = args
        .get("triggerAt")
        .and_then(|v| v.as_i64())
        .or_else(|| existing.as_ref().map(|r| r.trigger_at))
        .ok_or_else(|| "Missing required integer argument 'triggerAt' (unix ms)".to_string())?;
    let repeat_rule = args
        .get("repeatRule")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| existing.as_ref().map(|r| r.repeat_rule.clone()))
        .unwrap_or_else(|| "none".to_string());
    if !matches!(
        repeat_rule.as_str(),
        "none" | "daily" | "workday" | "weekly" | "monthly" | "interval"
    ) {
        return Err(format!("Invalid repeatRule '{repeat_rule}'"));
    }
    let interval_minutes = args
        .get("intervalMinutes")
        .and_then(|v| v.as_u64())
        .map(|v| v as u32)
        .or_else(|| existing.as_ref().map(|r| r.interval_minutes))
        .unwrap_or(0);

    let mut saved = state.db().upsert_reminder(&UpsertReminderPayload {
        id: id_opt,
        title,
        description,
        note_id,
        trigger_at,
        repeat_rule,
        interval_minutes,
    })?;

    if let Some(st) = args.get("status").and_then(|v| v.as_str()) {
        if !matches!(st, "pending" | "snoozed" | "done") {
            return Err(format!("Invalid status '{st}'"));
        }
        saved = state
            .db()
            .update_reminder_schedule(&saved.id, saved.trigger_at, st)?;
    }

    state.reminder_notify.notify_one();
    let _ = app.emit("reminders-updated", ());
    serde_json::to_value(saved).map_err(|e| e.to_string())
}

fn tool_clipboard_list(state: &AppState, args: &Value) -> Result<Value, String> {
    let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
    let kind = args.get("kind").and_then(|v| v.as_str()).unwrap_or("all");
    if !matches!(kind, "all" | "text" | "image" | "files") {
        return Err(format!("Invalid kind '{kind}'"));
    }
    let offset = args
        .get("offset")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(20)
        .clamp(1, 100) as usize;

    let rows = state.db().list_clipboard_items(query, kind, false)?;
    let storage = state.storage.read();
    let mut total = 0usize;
    let mut items = Vec::with_capacity(rows.len().min(limit));
    for item in rows {
        if item.kind == "image"
            && !item.file_rel_path.is_empty()
            && !storage.data_root.join(&item.file_rel_path).is_file()
        {
            continue;
        }
        if total >= offset && items.len() < limit {
            items.push(json!({
                "id": item.id,
                "kind": item.kind,
                "contentText": item.content_text,
                "fileRelPath": item.file_rel_path,
                "byteSize": item.byte_size,
                "isPinned": item.is_pinned,
                "sourceApp": item.source_app,
                "createdAt": item.created_at,
            }));
        }
        total += 1;
    }
    let (has_more, next_offset) = paginate_bounds(total, offset, items.len());

    Ok(json!({
        "total": total,
        "returned": items.len(),
        "offset": offset,
        "hasMore": has_more,
        "nextOffset": next_offset,
        "items": items,
    }))
}

// ==================== Redaction & Body Pagination ====================

fn is_sensitive_header_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    low == "authorization"
        || low == "proxy-authorization"
        || low == "cookie"
        || low == "set-cookie"
        || low == "x-api-key"
        || low == "x-auth-token"
        || low == "x-access-token"
        || low == "x-csrf-token"
        || low == "x-xsrf-token"
        || low.contains("authorization")
        || low.contains("cookie")
        || low.contains("api-key")
}

fn mask_headers(headers: &[ProxyHeaderEntry]) -> Vec<ProxyHeaderEntry> {
    headers
        .iter()
        .map(|h| ProxyHeaderEntry {
            name: h.name.clone(),
            value: if is_sensitive_header_name(&h.name) {
                "<redacted>".to_string()
            } else {
                h.value.clone()
            },
        })
        .collect()
}

fn mask_diff(diff: &ProxyRewriteDiff) -> ProxyRewriteDiff {
    ProxyRewriteDiff {
        original_url: diff.original_url.clone(),
        rewritten_url: diff.rewritten_url.clone(),
        original_req_headers: mask_headers(&diff.original_req_headers),
        rewritten_req_headers: mask_headers(&diff.rewritten_req_headers),
        original_res_headers: mask_headers(&diff.original_res_headers),
        rewritten_res_headers: mask_headers(&diff.rewritten_res_headers),
        matched_rules: diff.matched_rules.clone(),
        is_mocked: diff.is_mocked,
    }
}

fn is_noise_header_name(name: &str, is_request: bool) -> bool {
    let low = name.trim().to_ascii_lowercase();
    if is_request {
        low.starts_with("sec-ch-ua")
            || matches!(
                low.as_str(),
                "sec-fetch-site"
                    | "sec-fetch-mode"
                    | "sec-fetch-dest"
                    | "sec-fetch-user"
                    | "host"
                    | "content-length"
                    | "connection"
                    | "proxy-connection"
                    | "keep-alive"
                    | "upgrade-insecure-requests"
                    | "te"
                    | "priority"
                    | "dnt"
                    | "pragma"
            )
    } else {
        matches!(
            low.as_str(),
            "content-length"
                | "connection"
                | "keep-alive"
                | "transfer-encoding"
                | "date"
                | "alt-svc"
                | "accept-ranges"
                | "strict-transport-security"
                | "x-content-type-options"
                | "x-xss-protection"
                | "nel"
                | "report-to"
                | "reporting-endpoints"
        )
    }
}

fn flatten_headers(
    headers: &[ProxyHeaderEntry],
    filter_noise_is_request: Option<bool>,
) -> serde_json::Map<String, Value> {
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for h in headers {
        if let Some(is_request) = filter_noise_is_request {
            if is_noise_header_name(&h.name, is_request) {
                continue;
            }
        }
        grouped
            .entry(h.name.trim().to_ascii_lowercase())
            .or_default()
            .push(h.value.clone());
    }
    let mut out = serde_json::Map::new();
    for (k, mut vals) in grouped {
        if vals.len() == 1 {
            out.insert(k, Value::String(vals.remove(0)));
        } else {
            out.insert(k, Value::Array(vals.into_iter().map(Value::String).collect()));
        }
    }
    out
}

fn diff_header_maps(orig: &[ProxyHeaderEntry], rewritten: &[ProxyHeaderEntry]) -> Option<Value> {
    let before = flatten_headers(orig, None);
    let after = flatten_headers(rewritten, None);
    let mut added = serde_json::Map::new();
    let mut removed = serde_json::Map::new();
    let mut changed = serde_json::Map::new();

    for (k, v_before) in &before {
        match after.get(k) {
            None => {
                removed.insert(k.clone(), v_before.clone());
            }
            Some(v_after) if v_after != v_before => {
                changed.insert(k.clone(), json!({ "from": v_before, "to": v_after }));
            }
            _ => {}
        }
    }
    for (k, v_after) in &after {
        if !before.contains_key(k) {
            added.insert(k.clone(), v_after.clone());
        }
    }

    let mut obj = serde_json::Map::new();
    if !added.is_empty() {
        obj.insert("added".into(), Value::Object(added));
    }
    if !removed.is_empty() {
        obj.insert("removed".into(), Value::Object(removed));
    }
    if !changed.is_empty() {
        obj.insert("changed".into(), Value::Object(changed));
    }
    (!obj.is_empty()).then_some(Value::Object(obj))
}

fn compact_diff(diff: &ProxyRewriteDiff) -> Option<Value> {
    let mut obj = serde_json::Map::new();
    if !diff.rewritten_url.is_empty() && diff.rewritten_url != diff.original_url {
        obj.insert("originalUrl".into(), Value::String(diff.original_url.clone()));
        obj.insert("rewrittenUrl".into(), Value::String(diff.rewritten_url.clone()));
    }
    if let Some(req_diff) = diff_header_maps(&diff.original_req_headers, &diff.rewritten_req_headers) {
        obj.insert("reqHeaders".into(), req_diff);
    }
    if let Some(res_diff) = diff_header_maps(&diff.original_res_headers, &diff.rewritten_res_headers) {
        obj.insert("resHeaders".into(), res_diff);
    }
    (!obj.is_empty()).then_some(Value::Object(obj))
}

fn is_non_normal_body_state(state: &str, size: u64) -> bool {
    state != "inline" && !(state == "empty" && size == 0)
}

fn compact_exchange_summary(s: &ProxyExchangeSummary) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("id".into(), Value::String(s.id.clone()));
    m.insert("seq".into(), json!(s.seq));
    m.insert("startedAt".into(), json!(s.started_at));
    m.insert("durationMs".into(), json!(s.duration_ms));
    m.insert("method".into(), Value::String(s.method.clone()));
    m.insert("url".into(), Value::String(s.url.clone()));
    m.insert("status".into(), json!(s.status));
    if !s.content_type.is_empty() {
        m.insert("contentType".into(), Value::String(s.content_type.clone()));
    }
    m.insert("reqSize".into(), json!(s.req_size));
    m.insert("resSize".into(), json!(s.res_size));
    if !s.client_app.is_empty() {
        m.insert("clientApp".into(), Value::String(s.client_app.clone()));
    }
    if !s.client_ip.is_empty()
        && !matches!(s.client_ip.as_str(), "127.0.0.1" | "::1" | "localhost")
    {
        m.insert("clientIp".into(), Value::String(s.client_ip.clone()));
    }
    if !s.matched_rules.is_empty() {
        m.insert("matchedRules".into(), json!(s.matched_rules));
    }
    if let Some(ref u) = s.rewritten_url {
        if !u.is_empty() {
            m.insert("rewrittenUrl".into(), Value::String(u.clone()));
        }
    }
    if s.has_rewrite {
        m.insert("hasRewrite".into(), Value::Bool(true));
    }
    if s.is_mocked {
        m.insert("isMocked".into(), Value::Bool(true));
    }
    if let Some(ref err) = s.error {
        m.insert("error".into(), Value::String(err.clone()));
    }
    if is_non_normal_body_state(&s.req_body_state, s.req_size) {
        m.insert("reqBodyState".into(), Value::String(s.req_body_state.clone()));
    }
    if is_non_normal_body_state(&s.res_body_state, s.res_size) {
        m.insert("resBodyState".into(), Value::String(s.res_body_state.clone()));
    }
    if let Some(ref fault) = s.injected_fault {
        m.insert("injectedFault".into(), Value::String(fault.clone()));
    }
    if s.added_delay_ms > 0 {
        m.insert("addedDelayMs".into(), json!(s.added_delay_ms));
    }
    Value::Object(m)
}

fn compact_rule(r: &ProxyRule) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("id".into(), Value::String(r.id.clone()));
    m.insert("groupId".into(), Value::String(r.group_id.clone()));
    m.insert("name".into(), Value::String(r.name.clone()));
    m.insert("enabled".into(), Value::Bool(r.enabled));
    if r.sort_order != 0 {
        m.insert("sortOrder".into(), json!(r.sort_order));
    }
    m.insert("matchPattern".into(), Value::String(r.match_pattern.clone()));
    if r.match_type != "wildcard" {
        m.insert("matchType".into(), Value::String(r.match_type.clone()));
    }
    if !r.methods.is_empty() {
        m.insert("methods".into(), json!(r.methods));
    }
    m.insert("ruleKind".into(), Value::String(r.rule_kind.clone()));
    if r.auto_cors {
        m.insert("autoCors".into(), Value::Bool(true));
    }
    if r.skip_tls_verify {
        m.insert("skipTlsVerify".into(), Value::Bool(true));
    }
    if r.rule_kind == "map_remote" || !r.map_remote_url.is_empty() {
        m.insert("mapRemoteUrl".into(), Value::String(r.map_remote_url.clone()));
        if !r.rewrite_host {
            m.insert("rewriteHost".into(), Value::Bool(false));
        }
        if r.rewrite_cookie {
            m.insert("rewriteCookie".into(), Value::Bool(true));
        }
    }
    if !r.header_ops.is_empty() {
        m.insert("headerOps".into(), json!(r.header_ops));
    }
    if r.rule_kind == "mock" || (r.rule_kind == "map_local" && r.mock_status != 200) {
        m.insert("mockStatus".into(), json!(r.mock_status));
    }
    if (r.rule_kind == "mock" || r.rule_kind == "map_local") && !r.mock_content_type.is_empty() {
        m.insert("mockContentType".into(), Value::String(r.mock_content_type.clone()));
    }
    if r.rule_kind == "mock" || !r.mock_body.is_empty() {
        m.insert("mockBody".into(), Value::String(r.mock_body.clone()));
    }
    if r.rule_kind == "map_local" || !r.map_local_path.is_empty() {
        m.insert("mapLocalPath".into(), Value::String(r.map_local_path.clone()));
    }
    if let Some(ref fault) = r.fault {
        m.insert("fault".into(), json!(fault));
    }
    Value::Object(m)
}

fn compact_rule_ack(r: &ProxyRule) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("id".into(), Value::String(r.id.clone()));
    m.insert("groupId".into(), Value::String(r.group_id.clone()));
    m.insert("name".into(), Value::String(r.name.clone()));
    m.insert("ruleKind".into(), Value::String(r.rule_kind.clone()));
    m.insert("enabled".into(), Value::Bool(r.enabled));
    m.insert("matchPattern".into(), Value::String(r.match_pattern.clone()));
    if r.rule_kind == "mock" || !r.mock_body.is_empty() {
        m.insert("mockBodyChars".into(), json!(r.mock_body.chars().count()));
    }
    if !r.map_local_path.is_empty() {
        m.insert("mapLocalPath".into(), Value::String(r.map_local_path.clone()));
    }
    if !r.map_remote_url.is_empty() {
        m.insert("mapRemoteUrl".into(), Value::String(r.map_remote_url.clone()));
    }
    m.insert("updatedAt".into(), json!(r.updated_at));
    Value::Object(m)
}

fn paginate_bounds(total: usize, offset: usize, returned: usize) -> (bool, Option<usize>) {
    let end = offset.saturating_add(returned);
    if end < total {
        (true, Some(end))
    } else {
        (false, None)
    }
}

fn slice_text_window(text: &str, offset: usize, limit: usize) -> (String, usize, bool, Option<usize>) {
    let total_chars = text.chars().count();
    if offset >= total_chars {
        return (String::new(), total_chars, false, None);
    }
    let slice: String = text.chars().skip(offset).take(limit).collect();
    let end = offset + slice.chars().count();
    let has_more = end < total_chars;
    let next_offset = if has_more { Some(end) } else { None };
    (slice, total_chars, has_more, next_offset)
}

fn compact_body_window(payload: &ProxyBodyPayload, offset: usize, limit: usize) -> Option<Value> {
    if let Some(ref text) = payload.text {
        let (window, total_chars, has_more, next_offset) = slice_text_window(text, offset, limit);
        let mut m = serde_json::Map::new();
        if payload.state != "inline" {
            m.insert("state".into(), Value::String(payload.state.clone()));
        }
        if !payload.content_type.is_empty() {
            m.insert("contentType".into(), Value::String(payload.content_type.clone()));
        }
        let include_sizes = payload.state != "inline"
            || payload.truncated
            || payload.is_binary
            || payload.is_image
            || payload.loaded_bytes != payload.total_bytes
            || payload.total_bytes != text.len() as u64;
        if include_sizes {
            m.insert("totalBytes".into(), json!(payload.total_bytes));
            if payload.loaded_bytes != payload.total_bytes {
                m.insert("loadedBytes".into(), json!(payload.loaded_bytes));
            }
        }
        if payload.truncated {
            m.insert("truncatedByStore".into(), Value::Bool(true));
        }
        if payload.is_binary {
            m.insert("isBinary".into(), Value::Bool(true));
        }
        if payload.is_image {
            m.insert("isImage".into(), Value::Bool(true));
        }
        if payload.spill_expired {
            m.insert("spillExpired".into(), Value::Bool(true));
        }
        if offset > 0 {
            m.insert("offset".into(), json!(offset));
        }
        if has_more || offset > 0 {
            m.insert("returnedChars".into(), json!(window.chars().count()));
            m.insert("totalChars".into(), json!(total_chars));
        }
        if has_more {
            m.insert("hasMore".into(), Value::Bool(true));
        }
        if let Some(next) = next_offset {
            m.insert("nextOffset".into(), json!(next));
        }
        m.insert("text".into(), Value::String(window));
        Some(Value::Object(m))
    } else {
        if payload.state == "empty" && payload.total_bytes == 0 {
            return None;
        }
        let mut m = serde_json::Map::new();
        m.insert("state".into(), Value::String(payload.state.clone()));
        if !payload.content_type.is_empty() {
            m.insert("contentType".into(), Value::String(payload.content_type.clone()));
        }
        m.insert("totalBytes".into(), json!(payload.total_bytes));
        if payload.loaded_bytes > 0 && payload.loaded_bytes != payload.total_bytes {
            m.insert("loadedBytes".into(), json!(payload.loaded_bytes));
        }
        if payload.truncated {
            m.insert("truncatedByStore".into(), Value::Bool(true));
        }
        if payload.is_binary {
            m.insert("isBinary".into(), Value::Bool(true));
        }
        if payload.is_image {
            m.insert("isImage".into(), Value::Bool(true));
        }
        if payload.spill_expired {
            m.insert("spillExpired".into(), Value::Bool(true));
        }
        Some(Value::Object(m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_host_validation_blocks_rebinding() {
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("127.0.0.1:18888"));
        assert!(is_loopback_host("localhost:18888"));
        assert!(is_loopback_host("LOCALHOST"));
        assert!(is_loopback_host("[::1]:18888"));
        assert!(is_loopback_host("[::1]"));
        assert!(!is_loopback_host(""));
        assert!(!is_loopback_host("evil.com"));
        assert!(!is_loopback_host("localhost.evil.com:18888"));
        assert!(!is_loopback_host("127.0.0.1.nip.io:18888"));
    }

    #[test]
    fn constant_time_compare_works() {
        assert!(constant_time_eq(b"mb_abc123", b"mb_abc123"));
        assert!(!constant_time_eq(b"mb_abc123", b"mb_abc124"));
        assert!(!constant_time_eq(b"mb_abc", b"mb_abc123"));
    }

    #[test]
    fn masks_sensitive_headers() {
        let headers = vec![
            ProxyHeaderEntry {
                name: "Authorization".into(),
                value: "Bearer secret-jwt".into(),
            },
            ProxyHeaderEntry {
                name: "Cookie".into(),
                value: "sid=123".into(),
            },
            ProxyHeaderEntry {
                name: "Content-Type".into(),
                value: "application/json".into(),
            },
            ProxyHeaderEntry {
                name: "X-Custom-Api-Key".into(),
                value: "sk-test".into(),
            },
        ];
        let masked = mask_headers(&headers);
        assert_eq!(masked[0].value, "<redacted>");
        assert_eq!(masked[1].value, "<redacted>");
        assert_eq!(masked[2].value, "application/json");
        assert_eq!(masked[3].value, "<redacted>");
    }

    #[test]
    fn compacts_headers_diff_summary_body_and_rules() {
        let req_headers = vec![
            ProxyHeaderEntry { name: "Host".into(), value: "api.example.com".into() },
            ProxyHeaderEntry { name: "Sec-CH-UA".into(), value: "\"Chromium\";v=\"130\"".into() },
            ProxyHeaderEntry { name: "Sec-Fetch-Site".into(), value: "same-origin".into() },
            ProxyHeaderEntry { name: "Content-Length".into(), value: "20".into() },
            ProxyHeaderEntry { name: "Connection".into(), value: "keep-alive".into() },
            ProxyHeaderEntry { name: "Content-Type".into(), value: "application/json".into() },
            ProxyHeaderEntry { name: "Authorization".into(), value: "<redacted>".into() },
            ProxyHeaderEntry { name: "Sign".into(), value: "abc123".into() },
        ];
        let flat_req = flatten_headers(&req_headers, Some(true));
        assert!(!flat_req.contains_key("host"));
        assert!(!flat_req.contains_key("sec-ch-ua"));
        assert!(!flat_req.contains_key("sec-fetch-site"));
        assert!(!flat_req.contains_key("content-length"));
        assert!(!flat_req.contains_key("connection"));
        assert_eq!(flat_req.get("content-type"), Some(&json!("application/json")));
        assert_eq!(flat_req.get("authorization"), Some(&json!("<redacted>")));
        assert_eq!(flat_req.get("sign"), Some(&json!("abc123")));

        let res_headers = vec![
            ProxyHeaderEntry { name: "Date".into(), value: "Tue, 29 Dec 2026 03:00:00 GMT".into() },
            ProxyHeaderEntry { name: "X-Content-Type-Options".into(), value: "nosniff".into() },
            ProxyHeaderEntry { name: "Strict-Transport-Security".into(), value: "max-age=31536000".into() },
            ProxyHeaderEntry { name: "Set-Cookie".into(), value: "<redacted>".into() },
            ProxyHeaderEntry { name: "Set-Cookie".into(), value: "<redacted>".into() },
            ProxyHeaderEntry { name: "Content-Type".into(), value: "application/json; charset=utf-8".into() },
        ];
        let flat_res = flatten_headers(&res_headers, Some(false));
        assert!(!flat_res.contains_key("date"));
        assert!(!flat_res.contains_key("x-content-type-options"));
        assert!(!flat_res.contains_key("strict-transport-security"));
        assert_eq!(flat_res.get("set-cookie"), Some(&json!(["<redacted>", "<redacted>"])));
        assert_eq!(flat_res.get("content-type"), Some(&json!("application/json; charset=utf-8")));

        // Diff preserves unfiltered header changes (including noise headers like pragma)
        let diff = ProxyRewriteDiff {
            original_url: "https://api.example.com/a".into(),
            rewritten_url: "https://api.example.com/b".into(),
            original_req_headers: vec![
                ProxyHeaderEntry { name: "Content-Type".into(), value: "application/json".into() },
                ProxyHeaderEntry { name: "Pragma".into(), value: "no-cache".into() },
            ],
            rewritten_req_headers: vec![
                ProxyHeaderEntry { name: "Content-Type".into(), value: "application/json".into() },
                ProxyHeaderEntry { name: "Pragma".into(), value: "cache".into() },
                ProxyHeaderEntry { name: "X-Env".into(), value: "staging".into() },
            ],
            original_res_headers: vec![
                ProxyHeaderEntry { name: "X-Old".into(), value: "1".into() },
            ],
            rewritten_res_headers: vec![],
            matched_rules: vec!["r1".into()],
            is_mocked: false,
        };
        let cd = compact_diff(&diff).unwrap();
        assert_eq!(cd.get("rewrittenUrl"), Some(&json!("https://api.example.com/b")));
        assert_eq!(
            cd.get("reqHeaders"),
            Some(&json!({
                "added": { "x-env": "staging" },
                "changed": { "pragma": { "from": "no-cache", "to": "cache" } }
            }))
        );
        assert_eq!(cd.get("resHeaders"), Some(&json!({ "removed": { "x-old": "1" } })));

        // Summary omits duplicates and defaults, keeps abnormal body states
        let normal = ProxyExchangeSummary {
            id: "ex-1".into(),
            seq: 12,
            started_at: 1_735_441_500_123,
            duration_ms: 86,
            method: "GET".into(),
            scheme: "https".into(),
            host: "api.example.com".into(),
            path: "/v1/users".into(),
            url: "https://api.example.com/v1/users".into(),
            status: 200,
            content_type: "application/json; charset=utf-8".into(),
            req_size: 0,
            res_size: 34,
            client_app: "chrome.exe".into(),
            client_ip: "127.0.0.1".into(),
            is_https: true,
            matched_rules: vec![],
            rewritten_url: None,
            has_rewrite: false,
            is_mocked: false,
            error: None,
            req_body_state: "empty".into(),
            res_body_state: "inline".into(),
            injected_fault: None,
            added_delay_ms: 0,
        };
        let cs = compact_exchange_summary(&normal);
        let obj = cs.as_object().unwrap();
        assert!(!obj.contains_key("scheme"));
        assert!(!obj.contains_key("host"));
        assert!(!obj.contains_key("path"));
        assert!(!obj.contains_key("isHttps"));
        assert!(!obj.contains_key("clientIp"));
        assert!(!obj.contains_key("matchedRules"));
        assert!(!obj.contains_key("reqBodyState"));
        assert!(!obj.contains_key("resBodyState"));

        let mut spilled = normal.clone();
        spilled.res_body_state = "spilled".into();
        spilled.client_ip = "192.168.1.25".into();
        let cs2 = compact_exchange_summary(&spilled);
        assert_eq!(cs2.get("resBodyState"), Some(&json!("spilled")));
        assert_eq!(cs2.get("clientIp"), Some(&json!("192.168.1.25")));

        // Body window omits empty body and default metadata on normal inline text
        let empty_body = ProxyBodyPayload {
            state: "empty".into(),
            total_bytes: 0,
            loaded_bytes: 0,
            truncated: false,
            is_binary: false,
            is_image: false,
            content_type: String::new(),
            text: None,
            base64: None,
            spill_expired: false,
        };
        assert!(compact_body_window(&empty_body, 0, 16_384).is_none());

        let small_text = ProxyBodyPayload {
            state: "inline".into(),
            total_bytes: 12,
            loaded_bytes: 12,
            truncated: false,
            is_binary: false,
            is_image: false,
            content_type: "application/json".into(),
            text: Some("{\"code\":0}\n!".into()),
            base64: None,
            spill_expired: false,
        };
        let bw = compact_body_window(&small_text, 0, 16_384).unwrap();
        assert_eq!(bw, json!({ "contentType": "application/json", "text": "{\"code\":0}\n!" }));

        let paged = compact_body_window(&small_text, 2, 5).unwrap();
        assert_eq!(paged.get("offset"), Some(&json!(2)));
        assert_eq!(paged.get("returnedChars"), Some(&json!(5)));
        assert_eq!(paged.get("totalChars"), Some(&json!(12)));
        assert_eq!(paged.get("hasMore"), Some(&json!(true)));
        assert_eq!(paged.get("nextOffset"), Some(&json!(7)));

        // Rules keep full mockBody on list, omit unrelated fields, and ack omits mockBody
        let mock_rule = ProxyRule {
            id: "r-1".into(),
            group_id: "g-1".into(),
            name: "mock users".into(),
            enabled: true,
            sort_order: 0,
            match_pattern: "*://api.example.com/v1/users*".into(),
            match_type: "wildcard".into(),
            methods: vec!["GET".into()],
            rule_kind: "mock".into(),
            map_remote_url: String::new(),
            rewrite_host: true,
            rewrite_cookie: false,
            auto_cors: false,
            skip_tls_verify: false,
            header_ops: vec![],
            mock_status: 200,
            mock_content_type: "application/json".into(),
            mock_body: "{\"ok\":true}".into(),
            map_local_path: String::new(),
            fault: None,
            created_at: 100,
            updated_at: 200,
        };
        let cr = compact_rule(&mock_rule);
        let cro = cr.as_object().unwrap();
        assert_eq!(cro.get("mockBody"), Some(&json!("{\"ok\":true}")));
        assert!(!cro.contains_key("mapRemoteUrl"));
        assert!(!cro.contains_key("mapLocalPath"));
        assert!(!cro.contains_key("headerOps"));
        assert!(!cro.contains_key("fault"));
        assert!(!cro.contains_key("createdAt"));
        assert!(!cro.contains_key("updatedAt"));

        let ack = compact_rule_ack(&mock_rule);
        let acko = ack.as_object().unwrap();
        assert!(!acko.contains_key("mockBody"));
        assert_eq!(acko.get("mockBodyChars"), Some(&json!(11)));
        assert_eq!(acko.get("updatedAt"), Some(&json!(200)));
    }

    #[test]
    fn slices_utf8_text_window_cleanly() {
        let sample = "你好世界abcdef";
        let (part1, total, more1, next1) = slice_text_window(sample, 0, 3);
        assert_eq!(part1, "你好世");
        assert_eq!(total, 10);
        assert!(more1);
        assert_eq!(next1, Some(3));

        let (part2, _, more2, next2) = slice_text_window(sample, 3, 10);
        assert_eq!(part2, "界abcdef");
        assert!(!more2);
        assert_eq!(next2, None);

        let (part3, _, more3, next3) = slice_text_window(sample, 99, 10);
        assert_eq!(part3, "");
        assert!(!more3);
        assert_eq!(next3, None);
    }

    #[test]
    fn bearer_and_content_type_parsing() {
        let mut h = HeaderMap::new();
        h.insert(header::AUTHORIZATION, "bearer mb_token".parse().unwrap());
        assert_eq!(extract_bearer_token(&h), Some("mb_token"));
        h.insert(
            header::CONTENT_TYPE,
            "application/json; charset=utf-8".parse().unwrap(),
        );
        assert!(is_json_content_type(&h));
        h.insert(header::CONTENT_TYPE, "text/plain".parse().unwrap());
        assert!(!is_json_content_type(&h));
    }

    #[test]
    fn exchange_filters_match_app_path_flags_type_and_time() {
        let sample = ProxyExchangeSummary {
            id: "ex-1".into(),
            seq: 1,
            started_at: 1_700_000_000_000,
            duration_ms: 42,
            method: "POST".into(),
            scheme: "https".into(),
            host: "api.example.com".into(),
            path: "/v1/orders/create".into(),
            url: "https://api.example.com/v1/orders/create".into(),
            status: 500,
            content_type: "application/json; charset=utf-8".into(),
            req_size: 100,
            res_size: 200,
            client_app: "Chrome.exe".into(),
            client_ip: "127.0.0.1".into(),
            is_https: true,
            matched_rules: vec!["mock-500".into()],
            rewritten_url: None,
            has_rewrite: true,
            is_mocked: true,
            error: None,
            req_body_state: "inline".into(),
            res_body_state: "inline".into(),
            injected_fault: None,
            added_delay_ms: 0,
        };

        assert!(matches_exchange_filters(
            &sample,
            &ExchangeSearchFilters {
                client_app: Some("chrome".into()),
                path: Some("/orders/".into()),
                content_type: Some("json".into()),
                only_errors: true,
                only_mocked: true,
                only_rewritten: true,
                since_ts: Some(1_699_999_999_999),
                until_ts: Some(1_700_000_000_001),
                ..Default::default()
            }
        ));
        assert!(!matches_exchange_filters(
            &sample,
            &ExchangeSearchFilters {
                client_app: Some("firefox".into()),
                ..Default::default()
            }
        ));
        assert!(!matches_exchange_filters(
            &sample,
            &ExchangeSearchFilters {
                since_ts: Some(1_700_000_000_001),
                ..Default::default()
            }
        ));
        assert!(matches_exchange_filters(
            &sample,
            &ExchangeSearchFilters {
                before_seq: Some(2),
                after_seq: Some(0),
                ..Default::default()
            }
        ));
        assert!(!matches_exchange_filters(
            &sample,
            &ExchangeSearchFilters {
                before_seq: Some(1),
                ..Default::default()
            }
        ));
        assert!(!matches_exchange_filters(
            &sample,
            &ExchangeSearchFilters {
                after_seq: Some(1),
                ..Default::default()
            }
        ));
    }

    #[test]
    fn paginate_bounds_computes_has_more_and_next_offset() {
        assert_eq!(paginate_bounds(500, 0, 100), (true, Some(100)));
        assert_eq!(paginate_bounds(500, 400, 100), (false, None));
        assert_eq!(paginate_bounds(500, 450, 50), (false, None));
        assert_eq!(paginate_bounds(500, 600, 0), (false, None));
        assert_eq!(paginate_bounds(0, 0, 0), (false, None));
    }
}
