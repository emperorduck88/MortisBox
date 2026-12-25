use crate::models::{
    ProxyExchangeSummary, ProxyFaultConfig, ProxyFilterConfig, ProxyHeaderEntry,
    ProxyLanDeviceInfo, ProxyReplayRequest, ProxyRewriteDiff, ProxySettings,
};
use crate::modules::proxy::ca::CertificateAuthority;
use crate::modules::proxy::fault::{
    default_error_body_for_status, resolve_effective_fault, should_trigger_error,
};
use crate::modules::proxy::filter::{
    should_force_full_capture, should_mitm_connect, should_record_exchange,
};
use crate::modules::proxy::lan;
use crate::modules::proxy::rules::{apply_response_rewrites, CompiledRuleSet};
use crate::modules::proxy::store::{
    is_streaming_media_type, ExchangeStore, StoredBody, StoredExchange,
};
use bytes::Bytes;
use chrono::Utc;
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode, Uri};
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context as TaskContext, Poll};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_rustls::TlsAcceptor;
use uuid::Uuid;

pub type ProxyBoxBody = UnsyncBoxBody<Bytes, std::io::Error>;

pub struct ProxySharedContext {
    pub app: AppHandle,
    pub port: u16,
    pub lan_ip: Option<IpAddr>,
    pub ca: Arc<CertificateAuthority>,
    pub settings: RwLock<ProxySettings>,
    pub rules: RwLock<CompiledRuleSet>,
    pub filter: RwLock<ProxyFilterConfig>,
    pub fault: RwLock<ProxyFaultConfig>,
    pub store: Mutex<ExchangeStore>,
    pub paused: AtomicBool,
    pub ca_trusted: AtomicBool,
    pub upstream_url: RwLock<Option<String>>,
    pub clients: RwLock<(reqwest::Client, reqwest::Client)>,
    pub pending_emit: Mutex<Vec<ProxyExchangeSummary>>,
    /// External client IPs already notified during the current start -> stop cycle
    pub seen_lan_ips: Mutex<HashSet<String>>,
    /// Passively enriched external LAN device metadata (`ip -> ProxyLanDeviceInfo`)
    pub lan_devices: Mutex<HashMap<String, ProxyLanDeviceInfo>>,
}

impl ProxySharedContext {
    pub fn build_clients(upstream: Option<&str>) -> Result<(reqwest::Client, reqwest::Client), String> {
        let make = |insecure: bool| -> Result<reqwest::Client, String> {
            let mut builder = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(15))
                .pool_idle_timeout(Duration::from_secs(60))
                .danger_accept_invalid_certs(insecure);
            if let Some(u) = upstream {
                let normalized = normalize_upstream_url(u);
                if !normalized.is_empty() {
                    let proxy = reqwest::Proxy::all(&normalized)
                        .map_err(|e| format!("Invalid upstream proxy '{normalized}': {e}"))?;
                    builder = builder.proxy(proxy);
                }
            }
            builder
                .build()
                .map_err(|e| format!("Failed to build upstream HTTP client: {e}"))
        };
        Ok((make(false)?, make(true)?))
    }

    pub fn push_summary_for_emit(&self, summary: ProxyExchangeSummary) {
        self.pending_emit.lock().push(summary);
    }
}

pub fn normalize_upstream_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Windows ProxyServer may look like "http=127.0.0.1:7890;https=127.0.0.1:7890"
    if trimmed.contains('=') {
        for part in trimmed.split(';') {
            let p = part.trim();
            if let Some(v) = p.strip_prefix("http=") {
                return format!("http://{}", v.trim());
            }
            if let Some(v) = p.strip_prefix("https=") {
                return format!("http://{}", v.trim());
            }
            if let Some(v) = p.strip_prefix("socks=") {
                return format!("socks5://{}", v.trim());
            }
        }
    }
    if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    }
}

pub struct RunningServerHandle {
    pub shutdown_tx: Option<oneshot::Sender<()>>,
    pub emitter_stop: Arc<AtomicBool>,
}

impl RunningServerHandle {
    pub fn stop(&mut self) {
        self.emitter_stop.store(true, Ordering::SeqCst);
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

pub async fn start_proxy_listener(
    ctx: Arc<ProxySharedContext>,
    bind_addr: SocketAddr,
) -> Result<RunningServerHandle, String> {
    let listener = TcpListener::bind(bind_addr).await.map_err(|e| {
        format!(
            "Failed to bind proxy port {}: {e}",
            bind_addr.port()
        )
    })?;

    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();
    let emitter_stop = Arc::new(AtomicBool::new(false));

    // Background 100ms batch emitter to avoid IPC flooding on heavy web pages
    let emit_ctx = ctx.clone();
    let emit_flag = emitter_stop.clone();
    tauri::async_runtime::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_millis(100));
        loop {
            ticker.tick().await;
            if emit_flag.load(Ordering::Relaxed) {
                break;
            }
            let batch: Vec<ProxyExchangeSummary> = {
                let mut q = emit_ctx.pending_emit.lock();
                if q.is_empty() {
                    continue;
                }
                std::mem::take(&mut *q)
            };
            let _ = emit_ctx.app.emit("proxy-exchanges-batch", &batch);
        }
    });

    // Main TCP accept loop
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => {
                    break;
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, peer_addr)) => {
                            let conn_ctx = ctx.clone();
                            tauri::async_runtime::spawn(async move {
                                handle_tcp_connection(conn_ctx, stream, peer_addr).await;
                            });
                        }
                        Err(_) => {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    }
                }
            }
        }
    });

    Ok(RunningServerHandle {
        shutdown_tx: Some(shutdown_tx),
        emitter_stop,
    })
}

async fn handle_tcp_connection(
    ctx: Arc<ProxySharedContext>,
    stream: TcpStream,
    peer_addr: SocketAddr,
) {
    let port = ctx.port;
    let local_ip = stream.local_addr().ok().map(|a| a.ip());
    let peer_canonical = canonical_ip(peer_addr.ip());
    let client_ip = peer_canonical.to_string();
    let is_external = lan::is_external_lan_ip(peer_canonical, local_ip, ctx.lan_ip);
    if is_external {
        lan::on_external_connection(&ctx, &client_ip);
    }
    let client_app = tokio::task::spawn_blocking(move || {
        crate::platform::lookup_client_app_by_peer(peer_addr, port)
    })
    .await
    .unwrap_or_else(|_| {
        if peer_addr.ip().is_loopback() {
            "Local".into()
        } else {
            format!("LAN ({})", peer_addr.ip())
        }
    });

    let io = TokioIo::new(stream);
    let svc_ctx = ctx.clone();
    let app_name = client_app.clone();
    let ip_str = client_ip.clone();

    let service = service_fn(move |req: Request<Incoming>| {
        let c = svc_ctx.clone();
        let app_n = app_name.clone();
        let ip_s = ip_str.clone();
        async move {
            if req.method() == Method::CONNECT {
                Ok::<_, Infallible>(handle_connect(c, req, app_n, ip_s, local_ip).await)
            } else {
                Ok::<_, Infallible>(
                    handle_http_request(c, req, "http", None, app_n, ip_s, local_ip).await,
                )
            }
        }
    });

    let _ = http1::Builder::new()
        .preserve_header_case(true)
        .title_case_headers(true)
        .serve_connection(io, service)
        .with_upgrades()
        .await;
}

fn empty_body() -> ProxyBoxBody {
    Full::new(Bytes::new())
        .map_err(|never| match never {})
        .boxed_unsync()
}

fn full_body(bytes: impl Into<Bytes>) -> ProxyBoxBody {
    Full::new(bytes.into())
        .map_err(|never| match never {})
        .boxed_unsync()
}

fn plain_response(status: StatusCode, body: impl Into<Bytes>) -> Response<ProxyBoxBody> {
    Response::builder()
        .status(status)
        .header("Content-Type", "text/plain; charset=utf-8")
        .body(full_body(body))
        .unwrap_or_else(|_| Response::new(empty_body()))
}

struct FailFirstStream {
    failed: bool,
}

impl futures_util::Stream for FailFirstStream {
    type Item = Result<Frame<Bytes>, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut TaskContext<'_>) -> Poll<Option<Self::Item>> {
        if self.failed {
            Poll::Ready(None)
        } else {
            self.failed = true;
            Poll::Ready(Some(Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "MortisBox simulated connection reset",
            ))))
        }
    }
}

fn reset_connection_response() -> Response<ProxyBoxBody> {
    // Declare a non-zero Content-Length then fail immediately so hyper aborts the socket
    // and clients (fetch/axios/curl) reliably reject with a network error.
    Response::builder()
        .status(StatusCode::BAD_GATEWAY)
        .header("Content-Length", "1")
        .body(StreamBody::new(FailFirstStream { failed: false }).boxed_unsync())
        .unwrap_or_else(|_| Response::new(empty_body()))
}

fn split_host_port(authority: &str, default_port: u16) -> (String, u16) {
    let trimmed = authority.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some((host, after)) = rest.split_once(']') {
            let port = after
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok())
                .unwrap_or(default_port);
            return (host.to_string(), port);
        }
    }
    if let Some((host, p)) = trimmed.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            return (host.to_string(), port);
        }
    }
    (trimmed.to_string(), default_port)
}

struct SseTeeStream<S> {
    inner: S,
    ctx: Arc<ProxySharedContext>,
    exchange_id: String,
    timer: Instant,
    content_type: String,
    content_encoding: String,
    force_full: bool,
    max_capture_bytes: usize,
    buf: Vec<u8>,
    total_bytes: u64,
    last_flush: Instant,
    finished: bool,
}

impl<S> SseTeeStream<S> {
    fn flush_snapshot(&mut self, is_final: bool) {
        if self.finished {
            return;
        }
        if is_final {
            self.finished = true;
        }
        let bytes = if is_final {
            std::mem::take(&mut self.buf)
        } else {
            self.buf.clone()
        };
        let summary = {
            let mut store = self.ctx.store.lock();
            store.update_streamed_response(
                &self.exchange_id,
                bytes,
                self.total_bytes,
                self.timer.elapsed().as_millis() as u64,
                &self.content_type,
                &self.content_encoding,
                self.force_full,
            )
        };
        if let Some(s) = summary {
            let _ = self.ctx.app.emit("proxy-exchange-updated", &s);
        }
        self.last_flush = Instant::now();
    }
}

impl<S> Drop for SseTeeStream<S> {
    fn drop(&mut self) {
        if !self.finished && self.total_bytes > 0 {
            self.flush_snapshot(true);
        }
    }
}

impl<S> futures_util::Stream for SseTeeStream<S>
where
    S: futures_util::Stream<Item = Result<Bytes, reqwest::Error>> + Unpin,
{
    type Item = Result<Frame<Bytes>, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Option<Self::Item>> {
        let me = self.as_mut().get_mut();
        match Pin::new(&mut me.inner).poll_next(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Some(Ok(chunk))) => {
                me.total_bytes += chunk.len() as u64;
                if me.buf.len() < me.max_capture_bytes {
                    let remain = me.max_capture_bytes - me.buf.len();
                    let take = remain.min(chunk.len());
                    me.buf.extend_from_slice(&chunk[..take]);
                }
                // Periodically publish live SSE snapshot every ~800ms so user can inspect mid-stream
                if me.last_flush.elapsed() >= Duration::from_millis(800) {
                    me.flush_snapshot(false);
                }
                Poll::Ready(Some(Ok(Frame::data(chunk))))
            }
            Poll::Ready(Some(Err(e))) => {
                me.flush_snapshot(true);
                Poll::Ready(Some(Err(std::io::Error::new(std::io::ErrorKind::Other, e))))
            }
            Poll::Ready(None) => {
                me.flush_snapshot(true);
                Poll::Ready(None)
            }
        }
    }
}

fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        IpAddr::V4(_) => ip,
    }
}

fn is_self_target(
    host: &str,
    port: u16,
    proxy_port: u16,
    local_ip: Option<IpAddr>,
    lan_ip: Option<IpAddr>,
) -> bool {
    if port != proxy_port {
        return false;
    }
    let h = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if h == "127.0.0.1" || h == "localhost" || h == "::1" || h == "0.0.0.0" {
        return true;
    }
    if let Ok(parsed) = h.parse::<IpAddr>() {
        let target = canonical_ip(parsed);
        if target.is_loopback() || target.is_unspecified() {
            return true;
        }
        if local_ip.map(canonical_ip) == Some(target)
            || lan_ip.map(canonical_ip) == Some(target)
        {
            return true;
        }
    }
    false
}

async fn handle_connect(
    ctx: Arc<ProxySharedContext>,
    req: Request<Incoming>,
    client_app: String,
    client_ip: String,
    local_ip: Option<IpAddr>,
) -> Response<ProxyBoxBody> {
    let Some(authority) = req.uri().authority().map(|a| a.as_str().to_string()) else {
        return plain_response(StatusCode::BAD_REQUEST, "CONNECT requires host:port");
    };
    let (host, port) = split_host_port(&authority, 443);
    if is_self_target(&host, port, ctx.port, local_ip, ctx.lan_ip) {
        return plain_response(StatusCode::BAD_GATEWAY, "Proxy loop prevented");
    }

    if client_ip
        .parse::<IpAddr>()
        .map(|ip| lan::is_external_lan_ip(ip, local_ip, ctx.lan_ip))
        .unwrap_or(false)
    {
        lan::on_external_connect_target(&ctx, &client_ip, &host, port);
    }

    let decrypt_https = ctx.settings.read().decrypt_https;
    // Safety guard: never MITM local traffic when local OS does not trust our Root CA
    // (LAN mobile devices manage their own trust store, so only gate loopback traffic)
    let is_local_client = client_ip == "127.0.0.1" || client_ip == "::1";
    let effective_decrypt =
        decrypt_https && (!is_local_client || ctx.ca_trusted.load(Ordering::Relaxed));
    let has_rule = ctx.rules.read().might_match_host(&host);
    let do_mitm = {
        let filter = ctx.filter.read();
        should_mitm_connect(&filter, effective_decrypt, &client_app, &host, has_rule)
    };

    let ctx_clone = ctx.clone();
    tauri::async_runtime::spawn(async move {
        match hyper::upgrade::on(req).await {
            Ok(upgraded) => {
                if do_mitm {
                    run_mitm_tunnel(ctx_clone, upgraded, host, port, client_app, client_ip, local_ip).await;
                } else {
                    run_passthrough_tunnel(ctx_clone, upgraded, host, port).await;
                }
            }
            Err(_) => {}
        }
    });

    Response::builder()
        .status(StatusCode::OK)
        .body(empty_body())
        .unwrap_or_else(|_| Response::new(empty_body()))
}

async fn connect_tcp_via_upstream_or_direct(
    upstream: Option<String>,
    host: &str,
    port: u16,
) -> Result<TcpStream, String> {
    if let Some(up) = upstream {
        let norm = normalize_upstream_url(&up);
        if norm.starts_with("http://") || norm.starts_with("https://") {
            if let Ok(uri) = norm.parse::<Uri>() {
                if let Some(auth) = uri.authority() {
                    let (up_host, up_port) = split_host_port(auth.as_str(), 8080);
                    let mut stream = TcpStream::connect((up_host.as_str(), up_port))
                        .await
                        .map_err(|e| format!("Upstream connect failed: {e}"))?;
                    let connect_req = format!(
                        "CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\nProxy-Connection: Keep-Alive\r\n\r\n"
                    );
                    stream
                        .write_all(connect_req.as_bytes())
                        .await
                        .map_err(|e| e.to_string())?;
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).await.map_err(|e| e.to_string())?;
                    let head = String::from_utf8_lossy(&buf[..n]);
                    if head.contains(" 200 ") || head.contains(" 200\r") {
                        return Ok(stream);
                    }
                    return Err(format!("Upstream CONNECT rejected: {}", head.lines().next().unwrap_or("")));
                }
            }
        }
    }
    TcpStream::connect((host, port))
        .await
        .map_err(|e| format!("Direct connect {host}:{port} failed: {e}"))
}

async fn run_passthrough_tunnel(
    ctx: Arc<ProxySharedContext>,
    upgraded: hyper::upgrade::Upgraded,
    host: String,
    port: u16,
) {
    let upstream = ctx.upstream_url.read().clone();
    let Ok(mut server) = connect_tcp_via_upstream_or_direct(upstream, &host, port).await else {
        return;
    };
    let mut client = TokioIo::new(upgraded);
    let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
}

async fn run_mitm_tunnel(
    ctx: Arc<ProxySharedContext>,
    upgraded: hyper::upgrade::Upgraded,
    host: String,
    port: u16,
    client_app: String,
    client_ip: String,
    local_ip: Option<IpAddr>,
) {
    let Ok(server_cfg) = ctx.ca.server_config_for_host(&host) else {
        return;
    };
    let acceptor = TlsAcceptor::from(server_cfg);
    let client_io = TokioIo::new(upgraded);
    let Ok(tls_stream) = acceptor.accept(client_io).await else {
        return;
    };

    let authority = if port == 443 {
        host.clone()
    } else {
        format!("{host}:{port}")
    };

    let svc_ctx = ctx.clone();
    let service = service_fn(move |req: Request<Incoming>| {
        let c = svc_ctx.clone();
        let auth = authority.clone();
        let app_n = client_app.clone();
        let ip_s = client_ip.clone();
        async move {
            Ok::<_, Infallible>(
                handle_http_request(c, req, "https", Some(auth), app_n, ip_s, local_ip).await,
            )
        }
    });

    let _ = http1::Builder::new()
        .preserve_header_case(true)
        .title_case_headers(true)
        .serve_connection(TokioIo::new(tls_stream), service)
        .await;
}

fn is_cert_portal_target(
    scheme: &str,
    uri: &Uri,
    host_header: &str,
    connect_authority: Option<&str>,
    proxy_port: u16,
    local_ip: Option<IpAddr>,
    lan_ip: Option<IpAddr>,
) -> bool {
    if scheme != "http" || connect_authority.is_some() {
        return false;
    }
    let uri_host = uri.host().unwrap_or("");
    let (header_host, header_port) = split_host_port(host_header, 80);
    if header_host.eq_ignore_ascii_case("mortisbox.proxy")
        || uri_host.eq_ignore_ascii_case("mortisbox.proxy")
    {
        return true;
    }
    // Direct HTTP visit to proxy listener IP:port (origin-form URI like `GET /ca.crt`)
    if uri.scheme().is_none() {
        if header_port == proxy_port {
            return true;
        }
    } else {
        // Proxy-form absolute URI (e.g. `GET http://10.x.x.x:8888/`), when mobile configures Wi-Fi proxy before scanning QR
        let target_port = uri.port_u16().unwrap_or(80);
        if is_self_target(uri_host, target_port, proxy_port, local_ip, lan_ip) {
            return true;
        }
    }
    false
}

fn is_cert_portal_request(
    req: &Request<Incoming>,
    scheme: &str,
    connect_authority: Option<&str>,
    proxy_port: u16,
    local_ip: Option<IpAddr>,
    lan_ip: Option<IpAddr>,
) -> bool {
    let host_header = req
        .headers()
        .get("host")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    is_cert_portal_target(
        scheme,
        req.uri(),
        host_header,
        connect_authority,
        proxy_port,
        local_ip,
        lan_ip,
    )
}

fn serve_cert_portal(ctx: &ProxySharedContext, path: &str) -> Response<ProxyBoxBody> {
    if path.starts_with("/ca.pem") {
        return Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", "application/x-x509-ca-cert")
            .header(
                "Content-Disposition",
                "attachment; filename=\"MortisBox-Root-CA.pem\"",
            )
            .header("Cache-Control", "no-store")
            .body(full_body(ctx.ca.cert_pem.clone().into_bytes()))
            .unwrap_or_else(|_| Response::new(empty_body()));
    }
    if path.starts_with("/ca.crt")
        || path.starts_with("/cert")
        || path.starts_with("/ssl")
    {
        return Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", "application/x-x509-ca-cert")
            .header(
                "Content-Disposition",
                "attachment; filename=\"MortisBox-Root-CA.crt\"",
            )
            .header("Cache-Control", "no-store")
            .body(full_body(ctx.ca.cert_der.clone()))
            .unwrap_or_else(|_| Response::new(empty_body()));
    }

    let lan = ctx
        .lan_ip
        .map(|ip| ip.to_string())
        .or_else(crate::platform::detect_lan_ipv4)
        .unwrap_or_else(|| "127.0.0.1".into());
    let html = format!(
        r#"<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width,initial-scale=1" />
  <title>MortisBox Proxy CA Certificate</title>
  <style>
    body{{font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif;background:#1c1c1e;color:#f5f5f7;margin:0;padding:24px;display:flex;justify-content:center}}
    .card{{max-width:460px;width:100%;background:#2c2c2e;border:1px solid rgba(255,255,255,.1);border-radius:16px;padding:24px;box-shadow:0 12px 32px rgba(0,0,0,.35)}}
    h1{{margin:0 0 8px;font-size:20px}}
    p{{color:#aeaeb2;font-size:14px;line-height:1.6}}
    .btn{{display:block;text-align:center;background:#0a84ff;color:#fff;text-decoration:none;font-weight:600;padding:12px 16px;border-radius:10px;margin:18px 0}}
    code{{background:#1c1c1e;padding:2px 6px;border-radius:6px;font-size:12px;word-break:break-all}}
    ol{{padding-left:20px;color:#d1d1d6;font-size:13px;line-height:1.7}}
  </style>
</head>
<body>
  <div class="card">
    <h1>MortisBox Proxy Root CA</h1>
    <p>代理地址 / Proxy: <code>{lan}:{}</code><br/>SHA-256: <code>{}</code></p>
    <a class="btn" href="/ca.crt">下载 CA 证书 / Download CA Certificate</a>
    <ol>
      <li><strong>iOS</strong>：下载描述文件 → 设置 → 通用 → VPN与设备管理 → 安装 → 设置 → 通用 → 关于本机 → 证书信任设置 → 启用完全信任。</li>
      <li><strong>Android</strong>：下载后进入 设置 → 安全/加密与凭据 → 安装证书 → CA 证书，选择刚下载的文件。</li>
    </ol>
  </div>
</body>
</html>"#,
        ctx.port, ctx.ca.fingerprint
    );

    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "text/html; charset=utf-8")
        .header("Cache-Control", "no-store")
        .body(full_body(html.into_bytes()))
        .unwrap_or_else(|_| Response::new(empty_body()))
}

fn headers_to_entries(map: &HeaderMap) -> Vec<ProxyHeaderEntry> {
    let mut out = Vec::with_capacity(map.len());
    for (k, v) in map.iter() {
        out.push(ProxyHeaderEntry {
            name: k.as_str().to_string(),
            value: String::from_utf8_lossy(v.as_bytes()).into_owned(),
        });
    }
    out
}

fn header_value_ci(entries: &[ProxyHeaderEntry], name: &str) -> String {
    entries
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case(name))
        .map(|h| h.value.clone())
        .unwrap_or_default()
}

fn is_hop_by_hop(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "connection"
            | "proxy-connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    )
}

fn build_full_url(req: &Request<Incoming>, scheme: &str, connect_authority: Option<&str>) -> String {
    if req.uri().scheme().is_some() {
        return req.uri().to_string();
    }
    let host = connect_authority
        .map(|s| s.to_string())
        .or_else(|| {
            req.headers()
                .get("host")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "localhost".into());
    let pq = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str())
        .unwrap_or("/");
    format!("{scheme}://{host}{pq}")
}

fn extract_host_and_path(url: &str) -> (String, String) {
    if let Ok(uri) = url.parse::<Uri>() {
        let host = uri
            .authority()
            .map(|a| a.as_str().to_string())
            .unwrap_or_default();
        let path = uri
            .path_and_query()
            .map(|p| p.as_str().to_string())
            .unwrap_or_else(|| "/".into());
        return (host, path);
    }
    (String::new(), "/".into())
}

async fn handle_http_request(
    ctx: Arc<ProxySharedContext>,
    req: Request<Incoming>,
    scheme: &str,
    connect_authority: Option<String>,
    client_app: String,
    client_ip: String,
    local_ip: Option<IpAddr>,
) -> Response<ProxyBoxBody> {
    let is_external_lan = client_ip
        .parse::<IpAddr>()
        .map(|ip| lan::is_external_lan_ip(ip, local_ip, ctx.lan_ip))
        .unwrap_or(false);

    if is_cert_portal_request(
        &req,
        scheme,
        connect_authority.as_deref(),
        ctx.port,
        local_ip,
        ctx.lan_ip,
    ) {
        if is_external_lan {
            let target_hint = format!("GET {}", req.uri().path());
            lan::on_external_http_headers(&ctx, &client_ip, req.headers(), true, &target_hint);
        }
        return serve_cert_portal(&ctx, req.uri().path());
    }

    let started_at = Utc::now().timestamp_millis();
    let timer = Instant::now();
    let method = req.method().as_str().to_string();
    let original_url = build_full_url(&req, scheme, connect_authority.as_deref());
    if is_external_lan {
        let target_hint = format!("{method} {original_url}");
        lan::on_external_http_headers(&ctx, &client_ip, req.headers(), false, &target_hint);
    }
    let original_req_headers = headers_to_entries(req.headers());
    let (orig_host, orig_path) = extract_host_and_path(&original_url);

    // Prevent proxy self-loop
    if let Ok(parsed) = original_url.parse::<Uri>() {
        let p = parsed
            .port_u16()
            .unwrap_or(if scheme == "https" { 443 } else { 80 });
        if is_self_target(parsed.host().unwrap_or(""), p, ctx.port, local_ip, ctx.lan_ip) {
            return plain_response(StatusCode::BAD_GATEWAY, "Proxy loop prevented");
        }
    }

    // Evaluate rules (Map Remote, Header Rewrite, Auto-CORS, Mock, Map Local)
    let eval = {
        let rules = ctx.rules.read();
        rules.evaluate_request(&method, &original_url, &original_req_headers)
    };

    let matched_any = !eval.matched_rule_names.is_empty();
    let is_paused = ctx.paused.load(Ordering::Relaxed);
    let (should_record, force_full) = {
        let filter = ctx.filter.read();
        let rec = !is_paused
            && should_record_exchange(&filter, &client_app, &original_url, &orig_host, matched_any);
        let full = should_force_full_capture(&filter, &original_url, &orig_host);
        (rec, full)
    };

    // Collect request body (bounded for normal uploads; standard dev requests fit easily)
    let req_ct = header_value_ci(&original_req_headers, "content-type");
    let req_enc = header_value_ci(&original_req_headers, "content-encoding");
    let req_body_bytes = match req.into_body().collect().await {
        Ok(collected) => collected.to_bytes().to_vec(),
        Err(e) => {
            return plain_response(
                StatusCode::BAD_REQUEST,
                format!("Failed to read request body: {e}"),
            );
        }
    };
    let req_size = req_body_bytes.len() as u64;

    let exchange_id = Uuid::new_v4().to_string();
    let mut matched_rule_names = eval.matched_rule_names.clone();

    // Evaluate effective delay / fault injection (per-rule overrides global)
    let effective_fault = {
        let global_fault = ctx.fault.read();
        resolve_effective_fault(
            &global_fault,
            eval.fault.as_ref(),
            eval.fault_source.as_deref(),
            eval.explicit_options_match,
            &method,
            &orig_host,
            eval.short_circuit_is_mock,
        )
    };

    let mut added_delay_ms: u64 = 0;
    if let Some(eff) = effective_fault {
        if !matched_rule_names.contains(&eff.source_label) {
            matched_rule_names.push(eff.source_label.clone());
        }
        if eff.delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(eff.delay_ms)).await;
            added_delay_ms = eff.delay_ms;
        }
        if should_trigger_error(&eff) {
            match eff.error_mode.as_str() {
                "timeout" => {
                    tokio::time::sleep(Duration::from_millis(eff.timeout_ms)).await;
                    added_delay_ms = added_delay_ms.saturating_add(eff.timeout_ms);
                    let err_msg = "Simulated timeout".to_string();
                    let body_bytes =
                        format!("MortisBox Proxy simulated timeout ({}ms)", eff.timeout_ms)
                            .into_bytes();
                    let mut res_headers = vec![
                        ProxyHeaderEntry {
                            name: "Content-Type".into(),
                            value: "text/plain; charset=utf-8".into(),
                        },
                        ProxyHeaderEntry {
                            name: "X-MortisBox-Fault".into(),
                            value: "timeout".into(),
                        },
                    ];
                    apply_response_rewrites(&mut res_headers, &original_req_headers, &eval);
                    res_headers.push(ProxyHeaderEntry {
                        name: "Content-Length".into(),
                        value: body_bytes.len().to_string(),
                    });
                    if should_record {
                        let diff = Some(ProxyRewriteDiff {
                            original_url: original_url.clone(),
                            rewritten_url: eval.target_url.clone(),
                            original_req_headers: original_req_headers.clone(),
                            rewritten_req_headers: eval.headers.clone(),
                            original_res_headers: Vec::new(),
                            rewritten_res_headers: res_headers.clone(),
                            matched_rules: matched_rule_names.clone(),
                            is_mocked: false,
                        });
                        record_completed_exchange(
                            &ctx,
                            RecordParams {
                                id: exchange_id,
                                started_at,
                                duration_ms: timer.elapsed().as_millis() as u64,
                                method,
                                scheme: scheme.to_string(),
                                host: orig_host,
                                path: orig_path,
                                url: original_url,
                                rewritten_url: (!eval.target_url.is_empty())
                                    .then_some(eval.target_url),
                                status: 504,
                                content_type: "text/plain; charset=utf-8".into(),
                                req_size,
                                res_size: body_bytes.len() as u64,
                                client_app,
                                client_ip,
                                is_https: scheme == "https",
                                matched_rules: matched_rule_names,
                                has_rewrite: true,
                                is_mocked: false,
                                error: Some(err_msg),
                                req_headers: eval.headers,
                                res_headers: res_headers.clone(),
                                req_body_raw: req_body_bytes,
                                req_ct,
                                req_enc,
                                res_body_raw: Some(body_bytes.clone()),
                                res_enc: String::new(),
                                force_full,
                                diff,
                                injected_fault: Some("timeout".into()),
                                added_delay_ms,
                            },
                        );
                    }
                    let mut builder = Response::builder().status(StatusCode::GATEWAY_TIMEOUT);
                    for h in &res_headers {
                        if let (Ok(hn), Ok(hv)) = (
                            HeaderName::from_bytes(h.name.as_bytes()),
                            HeaderValue::from_str(&h.value),
                        ) {
                            builder = builder.header(hn, hv);
                        }
                    }
                    return builder
                        .body(full_body(body_bytes))
                        .unwrap_or_else(|_| Response::new(empty_body()));
                }
                "reset" => {
                    if should_record {
                        let diff = Some(ProxyRewriteDiff {
                            original_url: original_url.clone(),
                            rewritten_url: eval.target_url.clone(),
                            original_req_headers: original_req_headers.clone(),
                            rewritten_req_headers: eval.headers.clone(),
                            original_res_headers: Vec::new(),
                            rewritten_res_headers: Vec::new(),
                            matched_rules: matched_rule_names.clone(),
                            is_mocked: false,
                        });
                        record_completed_exchange(
                            &ctx,
                            RecordParams {
                                id: exchange_id,
                                started_at,
                                duration_ms: timer.elapsed().as_millis() as u64,
                                method,
                                scheme: scheme.to_string(),
                                host: orig_host,
                                path: orig_path,
                                url: original_url,
                                rewritten_url: (!eval.target_url.is_empty())
                                    .then_some(eval.target_url),
                                status: 0,
                                content_type: String::new(),
                                req_size,
                                res_size: 0,
                                client_app,
                                client_ip,
                                is_https: scheme == "https",
                                matched_rules: matched_rule_names,
                                has_rewrite: true,
                                is_mocked: false,
                                error: Some("Simulated connection reset".into()),
                                req_headers: eval.headers,
                                res_headers: Vec::new(),
                                req_body_raw: req_body_bytes,
                                req_ct,
                                req_enc,
                                res_body_raw: None,
                                res_enc: String::new(),
                                force_full,
                                diff,
                                injected_fault: Some("reset".into()),
                                added_delay_ms,
                            },
                        );
                    }
                    return reset_connection_response();
                }
                _ => {
                    let status_code = eff.error_status.clamp(100, 599);
                    let fault_tag = format!("status={status_code}");
                    let raw_body = if eff.error_body.trim().is_empty() {
                        default_error_body_for_status(status_code)
                    } else {
                        eff.error_body.clone()
                    };
                    let ct = if raw_body.trim_start().starts_with('{')
                        || raw_body.trim_start().starts_with('[')
                    {
                        "application/json; charset=utf-8"
                    } else {
                        "text/plain; charset=utf-8"
                    };
                    let body_bytes = raw_body.into_bytes();
                    let mut res_headers = vec![
                        ProxyHeaderEntry {
                            name: "Content-Type".into(),
                            value: ct.into(),
                        },
                        ProxyHeaderEntry {
                            name: "X-MortisBox-Fault".into(),
                            value: fault_tag.clone(),
                        },
                    ];
                    apply_response_rewrites(&mut res_headers, &original_req_headers, &eval);
                    res_headers.push(ProxyHeaderEntry {
                        name: "Content-Length".into(),
                        value: body_bytes.len().to_string(),
                    });

                    let mut builder = Response::builder().status(status_code);
                    for h in &res_headers {
                        if let (Ok(hn), Ok(hv)) = (
                            HeaderName::from_bytes(h.name.as_bytes()),
                            HeaderValue::from_str(&h.value),
                        ) {
                            builder = builder.header(hn, hv);
                        }
                    }
                    let res_size = body_bytes.len() as u64;
                    if should_record {
                        let diff = Some(ProxyRewriteDiff {
                            original_url: original_url.clone(),
                            rewritten_url: eval.target_url.clone(),
                            original_req_headers: original_req_headers.clone(),
                            rewritten_req_headers: eval.headers.clone(),
                            original_res_headers: Vec::new(),
                            rewritten_res_headers: res_headers.clone(),
                            matched_rules: matched_rule_names.clone(),
                            is_mocked: false,
                        });
                        record_completed_exchange(
                            &ctx,
                            RecordParams {
                                id: exchange_id,
                                started_at,
                                duration_ms: timer.elapsed().as_millis() as u64,
                                method,
                                scheme: scheme.to_string(),
                                host: orig_host,
                                path: orig_path,
                                url: original_url,
                                rewritten_url: (!eval.target_url.is_empty())
                                    .then_some(eval.target_url),
                                status: status_code,
                                content_type: ct.into(),
                                req_size,
                                res_size,
                                client_app,
                                client_ip,
                                is_https: scheme == "https",
                                matched_rules: matched_rule_names,
                                has_rewrite: true,
                                is_mocked: false,
                                error: None,
                                req_headers: eval.headers,
                                res_headers: res_headers.clone(),
                                req_body_raw: req_body_bytes,
                                req_ct,
                                req_enc,
                                res_body_raw: Some(body_bytes.clone()),
                                res_enc: String::new(),
                                force_full,
                                diff,
                                injected_fault: Some(fault_tag),
                                added_delay_ms,
                            },
                        );
                    }
                    return builder
                        .body(full_body(body_bytes))
                        .unwrap_or_else(|_| Response::new(empty_body()));
                }
            }
        }
    }

    let has_rewrite = matched_any
        || eval.target_url != original_url
        || eval.short_circuit.is_some()
        || added_delay_ms > 0;

    // 1. Short-circuit path: Mock / Map Local / Auto-CORS OPTIONS preflight
    if let Some(sc) = eval.short_circuit.clone() {
        let mut res_headers = Vec::new();
        if !sc.content_type.is_empty() {
            res_headers.push(ProxyHeaderEntry {
                name: "Content-Type".into(),
                value: sc.content_type.clone(),
            });
        }
        res_headers.extend(sc.extra_headers.clone());
        apply_response_rewrites(&mut res_headers, &original_req_headers, &eval);
        res_headers.push(ProxyHeaderEntry {
            name: "Content-Length".into(),
            value: sc.body.len().to_string(),
        });

        let mut builder = Response::builder().status(sc.status);
        for h in &res_headers {
            if let (Ok(hn), Ok(hv)) = (
                HeaderName::from_bytes(h.name.as_bytes()),
                HeaderValue::from_str(&h.value),
            ) {
                builder = builder.header(hn, hv);
            }
        }
        let body_bytes = sc.body;
        let res_size = body_bytes.len() as u64;

        if should_record {
            let diff = Some(ProxyRewriteDiff {
                original_url: original_url.clone(),
                rewritten_url: eval.target_url.clone(),
                original_req_headers: original_req_headers.clone(),
                rewritten_req_headers: eval.headers.clone(),
                original_res_headers: Vec::new(),
                rewritten_res_headers: res_headers.clone(),
                matched_rules: matched_rule_names.clone(),
                is_mocked: true,
            });
            record_completed_exchange(
                &ctx,
                RecordParams {
                    id: exchange_id,
                    started_at,
                    duration_ms: timer.elapsed().as_millis() as u64,
                    method,
                    scheme: scheme.to_string(),
                    host: orig_host,
                    path: orig_path,
                    url: original_url,
                    rewritten_url: (eval.target_url != "").then_some(eval.target_url),
                    status: sc.status,
                    content_type: sc.content_type,
                    req_size,
                    res_size,
                    client_app,
                    client_ip,
                    is_https: scheme == "https",
                    matched_rules: matched_rule_names,
                    has_rewrite: true,
                    is_mocked: true,
                    error: None,
                    req_headers: eval.headers,
                    res_headers,
                    req_body_raw: req_body_bytes,
                    req_ct,
                    req_enc,
                    res_body_raw: Some(body_bytes.clone()),
                    res_enc: String::new(),
                    force_full,
                    diff,
                    injected_fault: None,
                    added_delay_ms,
                },
            );
        }

        return builder
            .body(full_body(body_bytes))
            .unwrap_or_else(|_| Response::new(empty_body()));
    }

    // 2. Forward to upstream server (or chained upstream proxy)
    let client = {
        let pair = ctx.clients.read();
        if eval.skip_tls_verify {
            pair.1.clone()
        } else {
            pair.0.clone()
        }
    };

    let req_method = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut up_builder = client.request(req_method, &eval.target_url);
    for h in &eval.headers {
        if is_hop_by_hop(&h.name) || h.name.eq_ignore_ascii_case("content-length") {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            reqwest::header::HeaderName::from_bytes(h.name.as_bytes()),
            reqwest::header::HeaderValue::from_str(&h.value),
        ) {
            up_builder = up_builder.header(hn, hv);
        }
    }
    if !req_body_bytes.is_empty() {
        up_builder = up_builder.body(req_body_bytes.clone());
    }

    let upstream_res = match up_builder.send().await {
        Ok(r) => r,
        Err(e) => {
            let err_msg = e.to_string();
            if should_record {
                let diff = has_rewrite.then(|| ProxyRewriteDiff {
                    original_url: original_url.clone(),
                    rewritten_url: eval.target_url.clone(),
                    original_req_headers: original_req_headers.clone(),
                    rewritten_req_headers: eval.headers.clone(),
                    original_res_headers: Vec::new(),
                    rewritten_res_headers: Vec::new(),
                    matched_rules: matched_rule_names.clone(),
                    is_mocked: false,
                });
                record_completed_exchange(
                    &ctx,
                    RecordParams {
                        id: exchange_id,
                        started_at,
                        duration_ms: timer.elapsed().as_millis() as u64,
                        method,
                        scheme: scheme.to_string(),
                        host: orig_host,
                        path: orig_path,
                        url: original_url,
                        rewritten_url: if eval.target_url != "" {
                            Some(eval.target_url)
                        } else {
                            None
                        },
                        status: 502,
                        content_type: "text/plain".into(),
                        req_size,
                        res_size: 0,
                        client_app,
                        client_ip,
                        is_https: scheme == "https",
                        matched_rules: matched_rule_names,
                        has_rewrite,
                        is_mocked: false,
                        error: Some(err_msg.clone()),
                        req_headers: eval.headers,
                        res_headers: Vec::new(),
                        req_body_raw: req_body_bytes,
                        req_ct,
                        req_enc,
                        res_body_raw: None,
                        res_enc: String::new(),
                        force_full,
                        diff,
                        injected_fault: None,
                        added_delay_ms,
                    },
                );
            }
            return plain_response(
                StatusCode::BAD_GATEWAY,
                format!("MortisBox Proxy upstream error: {err_msg}"),
            );
        }
    };

    let status_u16 = upstream_res.status().as_u16();
    let original_res_headers: Vec<ProxyHeaderEntry> = upstream_res
        .headers()
        .iter()
        .map(|(k, v)| ProxyHeaderEntry {
            name: k.as_str().to_string(),
            value: String::from_utf8_lossy(v.as_bytes()).into_owned(),
        })
        .collect();

    let mut final_res_headers = original_res_headers.clone();
    apply_response_rewrites(&mut final_res_headers, &original_req_headers, &eval);

    let res_ct = header_value_ci(&final_res_headers, "content-type");
    let res_enc = header_value_ci(&final_res_headers, "content-encoding");
    let announced_len = upstream_res.content_length();
    let disk_limit = ctx.settings.read().disk_body_limit_mb.clamp(1, 200) * 1024 * 1024;

    let res_ct_low = res_ct.to_ascii_lowercase();
    let is_sse = res_ct_low.contains("text/event-stream") || res_ct_low.contains("ndjson");
    let should_stream_direct = !should_record
        || is_sse
        || (!force_full && is_streaming_media_type(&res_ct))
        || (!force_full && announced_len.map(|l| l > disk_limit).unwrap_or(false));

    if should_stream_direct {
        // Streaming passthrough: for SSE/NDJSON we also tee-capture chunks without delaying output!
        let mut builder = Response::builder().status(status_u16);
        for h in &final_res_headers {
            if is_hop_by_hop(&h.name) {
                continue;
            }
            if let (Ok(hn), Ok(hv)) = (
                HeaderName::from_bytes(h.name.as_bytes()),
                HeaderValue::from_str(&h.value),
            ) {
                builder = builder.header(hn, hv);
            }
        }

        let tee_id = exchange_id.clone();
        let tee_ct = res_ct.clone();
        let tee_enc = res_enc.clone();

        if should_record {
            let diff = has_rewrite.then(|| ProxyRewriteDiff {
                original_url: original_url.clone(),
                rewritten_url: eval.target_url.clone(),
                original_req_headers: original_req_headers.clone(),
                rewritten_req_headers: eval.headers.clone(),
                original_res_headers: original_res_headers.clone(),
                rewritten_res_headers: final_res_headers.clone(),
                matched_rules: matched_rule_names.clone(),
                is_mocked: false,
            });
            record_completed_exchange(
                &ctx,
                RecordParams {
                    id: exchange_id,
                    started_at,
                    duration_ms: timer.elapsed().as_millis() as u64,
                    method,
                    scheme: scheme.to_string(),
                    host: orig_host,
                    path: orig_path,
                    url: original_url,
                    rewritten_url: (eval.target_url != "").then_some(eval.target_url),
                    status: status_u16,
                    content_type: res_ct,
                    req_size,
                    res_size: announced_len.unwrap_or(0),
                    client_app,
                    client_ip,
                    is_https: scheme == "https",
                    matched_rules: matched_rule_names,
                    has_rewrite,
                    is_mocked: false,
                    error: None,
                    req_headers: eval.headers,
                    res_headers: final_res_headers,
                    req_body_raw: req_body_bytes,
                    req_ct,
                    req_enc,
                    res_body_raw: None,
                    res_enc,
                    force_full: false,
                    diff,
                    injected_fault: None,
                    added_delay_ms,
                },
            );
        }

        let byte_stream = upstream_res.bytes_stream();
        let boxed: ProxyBoxBody = if should_record && is_sse {
            let tee = SseTeeStream {
                inner: Box::pin(byte_stream),
                ctx: ctx.clone(),
                exchange_id: tee_id,
                timer,
                content_type: tee_ct,
                content_encoding: tee_enc,
                force_full,
                max_capture_bytes: (disk_limit as usize).min(8 * 1024 * 1024),
                buf: Vec::new(),
                total_bytes: 0,
                last_flush: Instant::now(),
                finished: false,
            };
            StreamBody::new(tee).boxed_unsync()
        } else {
            let mapped = futures_util::StreamExt::map(byte_stream, |chunk| {
                chunk
                    .map(Frame::data)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
            });
            StreamBody::new(mapped).boxed_unsync()
        };
        return builder
            .body(boxed)
            .unwrap_or_else(|_| Response::new(empty_body()));
    }

    // Buffered capture path (<= disk_limit or force_full): store inline (<=1MB) or spill to temp/proxy/ (1MB..20MB)
    let res_bytes = match upstream_res.bytes().await {
        Ok(b) => b.to_vec(),
        Err(e) => {
            return plain_response(
                StatusCode::BAD_GATEWAY,
                format!("Failed reading upstream response: {e}"),
            );
        }
    };
    let res_size = res_bytes.len() as u64;

    let mut builder = Response::builder().status(status_u16);
    for h in &final_res_headers {
        if is_hop_by_hop(&h.name) || h.name.eq_ignore_ascii_case("content-length") {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(h.name.as_bytes()),
            HeaderValue::from_str(&h.value),
        ) {
            builder = builder.header(hn, hv);
        }
    }
    builder = builder.header("Content-Length", res_size.to_string());

    if should_record {
        let diff = has_rewrite.then(|| ProxyRewriteDiff {
            original_url: original_url.clone(),
            rewritten_url: eval.target_url.clone(),
            original_req_headers: original_req_headers.clone(),
            rewritten_req_headers: eval.headers.clone(),
            original_res_headers,
            rewritten_res_headers: final_res_headers.clone(),
            matched_rules: matched_rule_names.clone(),
            is_mocked: false,
        });
        record_completed_exchange(
            &ctx,
            RecordParams {
                id: exchange_id,
                started_at,
                duration_ms: timer.elapsed().as_millis() as u64,
                method,
                scheme: scheme.to_string(),
                host: orig_host,
                path: orig_path,
                url: original_url,
                rewritten_url: (eval.target_url != "").then_some(eval.target_url),
                status: status_u16,
                content_type: res_ct,
                req_size,
                res_size,
                client_app,
                client_ip,
                is_https: scheme == "https",
                matched_rules: matched_rule_names,
                has_rewrite,
                is_mocked: false,
                error: None,
                req_headers: eval.headers,
                res_headers: final_res_headers,
                req_body_raw: req_body_bytes,
                req_ct,
                req_enc,
                res_body_raw: Some(res_bytes.clone()),
                res_enc,
                force_full,
                diff,
                injected_fault: None,
                added_delay_ms,
            },
        );
    }

    builder
        .body(full_body(res_bytes))
        .unwrap_or_else(|_| Response::new(empty_body()))
}

struct RecordParams {
    id: String,
    started_at: i64,
    duration_ms: u64,
    method: String,
    scheme: String,
    host: String,
    path: String,
    url: String,
    rewritten_url: Option<String>,
    status: u16,
    content_type: String,
    req_size: u64,
    res_size: u64,
    client_app: String,
    client_ip: String,
    is_https: bool,
    matched_rules: Vec<String>,
    has_rewrite: bool,
    is_mocked: bool,
    error: Option<String>,
    req_headers: Vec<ProxyHeaderEntry>,
    res_headers: Vec<ProxyHeaderEntry>,
    req_body_raw: Vec<u8>,
    req_ct: String,
    req_enc: String,
    res_body_raw: Option<Vec<u8>>,
    res_enc: String,
    force_full: bool,
    diff: Option<ProxyRewriteDiff>,
    injected_fault: Option<String>,
    added_delay_ms: u64,
}

fn record_completed_exchange(ctx: &ProxySharedContext, p: RecordParams) -> ProxyExchangeSummary {
    let mut store = ctx.store.lock();
    let seq = store.allocate_seq();
    let req_body = store.store_body_bytes(
        &p.id,
        "req",
        p.req_body_raw,
        &p.req_ct,
        &p.req_enc,
        p.force_full,
    );
    let res_body = match p.res_body_raw {
        Some(bytes) => store.store_body_bytes(
            &p.id,
            "res",
            bytes,
            &p.content_type,
            &p.res_enc,
            p.force_full,
        ),
        None => {
            if p.res_size > 0 {
                StoredBody::Omitted {
                    total_bytes: p.res_size,
                }
            } else {
                StoredBody::Empty
            }
        }
    };

    let rewritten = p
        .rewritten_url
        .filter(|u| !u.is_empty() && u != &p.url);

    let summary = ProxyExchangeSummary {
        id: p.id,
        seq,
        started_at: p.started_at,
        duration_ms: p.duration_ms,
        method: p.method,
        scheme: p.scheme,
        host: p.host,
        path: p.path,
        url: p.url,
        status: p.status,
        content_type: p.content_type,
        req_size: p.req_size,
        res_size: p.res_size,
        client_app: p.client_app,
        client_ip: p.client_ip,
        is_https: p.is_https,
        matched_rules: p.matched_rules,
        rewritten_url: rewritten,
        has_rewrite: p.has_rewrite,
        is_mocked: p.is_mocked,
        error: p.error,
        req_body_state: req_body.state_str().into(),
        res_body_state: res_body.state_str().into(),
        injected_fault: p.injected_fault,
        added_delay_ms: p.added_delay_ms,
    };

    let stored = StoredExchange {
        summary,
        req_headers: p.req_headers,
        res_headers: p.res_headers,
        req_body,
        res_body,
        diff: p.diff,
    };

    let pushed = store.push(stored);
    drop(store);
    ctx.push_summary_for_emit(pushed.clone());
    pushed
}

/// Replay or compose an HTTP/HTTPS request directly and record it into the capture list.
pub async fn execute_replay(
    ctx: Arc<ProxySharedContext>,
    req: ProxyReplayRequest,
) -> Result<ProxyExchangeSummary, String> {
    let started_at = Utc::now().timestamp_millis();
    let timer = Instant::now();
    let method_str = if req.method.trim().is_empty() {
        "GET".to_string()
    } else {
        req.method.trim().to_ascii_uppercase()
    };
    let parsed_uri: Uri = req
        .url
        .trim()
        .parse()
        .map_err(|e| format!("Invalid URL: {e}"))?;
    let scheme = parsed_uri.scheme_str().unwrap_or("http").to_string();
    let (host, path) = extract_host_and_path(req.url.trim());

    let client = {
        let pair = ctx.clients.read();
        if req.skip_tls_verify {
            pair.1.clone()
        } else {
            pair.0.clone()
        }
    };

    let req_method =
        reqwest::Method::from_bytes(method_str.as_bytes()).map_err(|e| e.to_string())?;
    let mut up = client.request(req_method, req.url.trim());
    for h in &req.headers {
        let name = h.name.trim();
        if name.is_empty()
            || is_hop_by_hop(name)
            || name.eq_ignore_ascii_case("content-length")
            || name.eq_ignore_ascii_case("host")
        {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            reqwest::header::HeaderName::from_bytes(name.as_bytes()),
            reqwest::header::HeaderValue::from_str(&h.value),
        ) {
            up = up.header(hn, hv);
        }
    }

    let body_bytes = req
        .body_text
        .as_deref()
        .unwrap_or("")
        .as_bytes()
        .to_vec();
    let req_size = body_bytes.len() as u64;
    if !body_bytes.is_empty() {
        up = up.body(body_bytes.clone());
    }

    let exchange_id = Uuid::new_v4().to_string();
    let req_ct = header_value_ci(&req.headers, "content-type");
    let req_enc = header_value_ci(&req.headers, "content-encoding");

    match up.send().await {
        Ok(res) => {
            let status_u16 = res.status().as_u16();
            let res_headers: Vec<ProxyHeaderEntry> = res
                .headers()
                .iter()
                .map(|(k, v)| ProxyHeaderEntry {
                    name: k.as_str().to_string(),
                    value: String::from_utf8_lossy(v.as_bytes()).into_owned(),
                })
                .collect();
            let res_ct = header_value_ci(&res_headers, "content-type");
            let res_enc = header_value_ci(&res_headers, "content-encoding");
            let res_bytes = res.bytes().await.map(|b| b.to_vec()).unwrap_or_default();
            let res_size = res_bytes.len() as u64;

            let summary = record_completed_exchange(
                &ctx,
                RecordParams {
                    id: exchange_id,
                    started_at,
                    duration_ms: timer.elapsed().as_millis() as u64,
                    method: method_str,
                    scheme: scheme.clone(),
                    host,
                    path,
                    url: req.url.trim().to_string(),
                    rewritten_url: None,
                    status: status_u16,
                    content_type: res_ct,
                    req_size,
                    res_size,
                    client_app: "MortisBox Replay".into(),
                    client_ip: "127.0.0.1".into(),
                    is_https: scheme == "https",
                    matched_rules: if req.force_full_capture {
                        vec!["Replay (Full)".into()]
                    } else {
                        vec!["Replay".into()]
                    },
                    has_rewrite: false,
                    is_mocked: false,
                    error: None,
                    req_headers: req.headers,
                    res_headers,
                    req_body_raw: body_bytes,
                    req_ct,
                    req_enc,
                    res_body_raw: Some(res_bytes),
                    res_enc,
                    force_full: req.force_full_capture,
                    diff: None,
                    injected_fault: None,
                    added_delay_ms: 0,
                },
            );
            Ok(summary)
        }
        Err(e) => {
            let err_msg = e.to_string();
            let summary = record_completed_exchange(
                &ctx,
                RecordParams {
                    id: exchange_id,
                    started_at,
                    duration_ms: timer.elapsed().as_millis() as u64,
                    method: method_str,
                    scheme: scheme.clone(),
                    host,
                    path,
                    url: req.url.trim().to_string(),
                    rewritten_url: None,
                    status: 0,
                    content_type: String::new(),
                    req_size,
                    res_size: 0,
                    client_app: "MortisBox Replay".into(),
                    client_ip: "127.0.0.1".into(),
                    is_https: scheme == "https",
                    matched_rules: vec!["Replay".into()],
                    has_rewrite: false,
                    is_mocked: false,
                    error: Some(err_msg.clone()),
                    req_headers: req.headers,
                    res_headers: Vec::new(),
                    req_body_raw: body_bytes,
                    req_ct,
                    req_enc,
                    res_body_raw: None,
                    res_enc: String::new(),
                    force_full: false,
                    diff: None,
                    injected_fault: None,
                    added_delay_ms: 0,
                },
            );
            let _ = summary;
            Err(err_msg)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cert_portal_matches_direct_and_proxy_form_lan_requests() {
        let lan: IpAddr = "10.240.190.167".parse().unwrap();
        let local: IpAddr = "10.240.190.167".parse().unwrap();
        let loopback: IpAddr = "127.0.0.1".parse().unwrap();

        // Direct origin-form request
        let direct: Uri = "/ca.crt".parse().unwrap();
        assert!(is_cert_portal_target(
            "http",
            &direct,
            "10.240.190.167:8888",
            None,
            8888,
            Some(local),
            Some(lan),
        ));

        // Proxy-form absolute URI when phone configured Wi-Fi proxy before scanning QR
        let proxy_root: Uri = "http://10.240.190.167:8888/".parse().unwrap();
        assert!(is_cert_portal_target(
            "http",
            &proxy_root,
            "10.240.190.167:8888",
            None,
            8888,
            Some(local),
            Some(lan),
        ));

        // PC visiting its own LAN cert URL via loopback proxy
        let proxy_crt: Uri = "http://10.240.190.167:8888/ca.crt".parse().unwrap();
        assert!(is_cert_portal_target(
            "http",
            &proxy_crt,
            "10.240.190.167:8888",
            None,
            8888,
            Some(loopback),
            Some(lan),
        ));

        // Magic hostname (with or without explicit port)
        let magic: Uri = "http://mortisbox.proxy/".parse().unwrap();
        assert!(is_cert_portal_target(
            "http",
            &magic,
            "mortisbox.proxy",
            None,
            8888,
            Some(local),
            Some(lan),
        ));
        assert!(is_cert_portal_target(
            "http",
            &direct,
            "mortisbox.proxy:80",
            None,
            8888,
            Some(local),
            Some(lan),
        ));

        // Must NOT intercept different port on LAN IP or external host on same port
        let other_port: Uri = "http://10.240.190.167:3000/api".parse().unwrap();
        assert!(!is_cert_portal_target(
            "http",
            &other_port,
            "10.240.190.167:3000",
            None,
            8888,
            Some(local),
            Some(lan),
        ));
        let external: Uri = "http://example.com:8888/".parse().unwrap();
        assert!(!is_cert_portal_target(
            "http",
            &external,
            "example.com:8888",
            None,
            8888,
            Some(local),
            Some(lan),
        ));
        // Must NOT intercept inside HTTPS MITM tunnel
        assert!(!is_cert_portal_target(
            "https",
            &direct,
            "10.240.190.167:8888",
            Some("10.240.190.167:8888"),
            8888,
            Some(local),
            Some(lan),
        ));
    }

    #[test]
    fn self_target_handles_ipv4_mapped_ipv6_and_ports() {
        let lan: IpAddr = "10.240.190.167".parse().unwrap();
        let mapped: IpAddr = "::ffff:10.240.190.167".parse().unwrap();
        assert!(is_self_target("10.240.190.167", 8888, 8888, Some(mapped), None));
        assert!(is_self_target("10.240.190.167", 8888, 8888, None, Some(lan)));
        assert!(is_self_target("[::1]", 8888, 8888, None, None));
        assert!(!is_self_target("10.240.190.167", 3000, 8888, Some(lan), Some(lan)));
    }
}
