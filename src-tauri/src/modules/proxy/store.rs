use crate::models::{
    ProxyBodyPayload, ProxyExchangeDetail, ProxyExchangeSummary, ProxyHeaderEntry,
    ProxyRewriteDiff, ProxySettings,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use flate2::read::{DeflateDecoder, GzDecoder};
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub enum StoredBody {
    Empty,
    Inline {
        bytes: Vec<u8>,
        content_encoding: String,
    },
    Spilled {
        path: PathBuf,
        total_bytes: u64,
        content_encoding: String,
    },
    Omitted {
        total_bytes: u64,
    },
    Evicted {
        total_bytes: u64,
    },
}

impl StoredBody {
    pub fn state_str(&self) -> &'static str {
        match self {
            StoredBody::Empty => "empty",
            StoredBody::Inline { .. } => "inline",
            StoredBody::Spilled { .. } => "spilled",
            StoredBody::Omitted { .. } => "omitted",
            StoredBody::Evicted { .. } => "evicted",
        }
    }

    pub fn mem_bytes(&self) -> u64 {
        match self {
            StoredBody::Inline { bytes, .. } => bytes.len() as u64,
            _ => 0,
        }
    }

    pub fn disk_bytes(&self) -> u64 {
        match self {
            StoredBody::Spilled { total_bytes, .. } => *total_bytes,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct StoredExchange {
    pub summary: ProxyExchangeSummary,
    pub req_headers: Vec<ProxyHeaderEntry>,
    pub res_headers: Vec<ProxyHeaderEntry>,
    pub req_body: StoredBody,
    pub res_body: StoredBody,
    pub diff: Option<ProxyRewriteDiff>,
}

pub struct ExchangeStore {
    pub items: VecDeque<StoredExchange>,
    pub next_seq: u64,
    pub mem_body_bytes: u64,
    pub disk_body_bytes: u64,
    pub seen_apps: HashSet<String>,
    pub temp_dir: PathBuf,
    pub max_items: usize,
    pub mem_budget_bytes: u64,
    pub inline_limit_bytes: u64,
    pub disk_limit_bytes: u64,
    pub disk_quota_bytes: u64,
}

impl ExchangeStore {
    pub fn new(temp_dir: PathBuf, cfg: &ProxySettings) -> Self {
        Self {
            items: VecDeque::new(),
            next_seq: 1,
            mem_body_bytes: 0,
            disk_body_bytes: 0,
            seen_apps: HashSet::new(),
            temp_dir,
            max_items: cfg.max_items.clamp(100, 10_000),
            mem_budget_bytes: cfg.memory_body_budget_mb.clamp(8, 512) * 1024 * 1024,
            inline_limit_bytes: cfg.inline_body_limit_kb.clamp(64, 16_384) * 1024,
            disk_limit_bytes: cfg.disk_body_limit_mb.clamp(1, 200) * 1024 * 1024,
            disk_quota_bytes: cfg.disk_quota_mb.clamp(20, 2048) * 1024 * 1024,
        }
    }

    pub fn update_limits(&mut self, cfg: &ProxySettings) {
        self.max_items = cfg.max_items.clamp(100, 10_000);
        self.mem_budget_bytes = cfg.memory_body_budget_mb.clamp(8, 512) * 1024 * 1024;
        self.inline_limit_bytes = cfg.inline_body_limit_kb.clamp(64, 16_384) * 1024;
        self.disk_limit_bytes = cfg.disk_body_limit_mb.clamp(1, 200) * 1024 * 1024;
        self.disk_quota_bytes = cfg.disk_quota_mb.clamp(20, 2048) * 1024 * 1024;
        self.enforce_quotas();
    }

    pub fn allocate_seq(&mut self) -> u64 {
        let s = self.next_seq;
        self.next_seq += 1;
        s
    }

    pub fn store_body_bytes(
        &mut self,
        exchange_id: &str,
        side: &str,
        raw_bytes: Vec<u8>,
        content_type: &str,
        content_encoding: &str,
        force_full_capture: bool,
    ) -> StoredBody {
        if raw_bytes.is_empty() {
            return StoredBody::Empty;
        }
        let len = raw_bytes.len() as u64;
        let skip_media = is_streaming_media_type(content_type) && !force_full_capture;
        if skip_media {
            return StoredBody::Omitted { total_bytes: len };
        }
        if len <= self.inline_limit_bytes {
            return StoredBody::Inline {
                bytes: raw_bytes,
                content_encoding: content_encoding.to_string(),
            };
        }
        if force_full_capture || len <= self.disk_limit_bytes {
            if fs::create_dir_all(&self.temp_dir).is_ok() {
                let file_path = self.temp_dir.join(format!("body-{exchange_id}-{side}.bin"));
                if fs::write(&file_path, &raw_bytes).is_ok() {
                    return StoredBody::Spilled {
                        path: file_path,
                        total_bytes: len,
                        content_encoding: content_encoding.to_string(),
                    };
                }
            }
        }
        StoredBody::Omitted { total_bytes: len }
    }

    pub fn push(&mut self, mut entry: StoredExchange) -> ProxyExchangeSummary {
        entry.summary.req_body_state = entry.req_body.state_str().to_string();
        entry.summary.res_body_state = entry.res_body.state_str().to_string();

        if !entry.summary.client_app.is_empty() {
            self.seen_apps.insert(entry.summary.client_app.clone());
        }

        self.mem_body_bytes += entry.req_body.mem_bytes() + entry.res_body.mem_bytes();
        self.disk_body_bytes += entry.req_body.disk_bytes() + entry.res_body.disk_bytes();

        let summary = entry.summary.clone();
        self.items.push_back(entry);
        self.enforce_quotas();
        summary
    }

    /// Update an already-recorded streaming (SSE / NDJSON) exchange with tee-captured chunks.
    pub fn update_streamed_response(
        &mut self,
        id: &str,
        raw_bytes: Vec<u8>,
        total_bytes: u64,
        duration_ms: u64,
        content_type: &str,
        content_encoding: &str,
        force_full: bool,
    ) -> Option<ProxyExchangeSummary> {
        let new_body = if raw_bytes.is_empty() {
            if total_bytes > 0 {
                StoredBody::Omitted { total_bytes }
            } else {
                StoredBody::Empty
            }
        } else {
            self.store_body_bytes(
                id,
                "res",
                raw_bytes,
                content_type,
                content_encoding,
                force_full,
            )
        };

        let mut updated_summary = None;
        for item in self.items.iter_mut() {
            if item.summary.id == id {
                self.mem_body_bytes = self
                    .mem_body_bytes
                    .saturating_sub(item.res_body.mem_bytes());
                if let StoredBody::Spilled {
                    path, total_bytes: old_disk, ..
                } = &item.res_body
                {
                    let _ = fs::remove_file(path);
                    self.disk_body_bytes = self.disk_body_bytes.saturating_sub(*old_disk);
                }
                self.mem_body_bytes += new_body.mem_bytes();
                self.disk_body_bytes += new_body.disk_bytes();
                item.res_body = new_body;
                item.summary.res_size = total_bytes;
                item.summary.duration_ms = duration_ms;
                item.summary.res_body_state = item.res_body.state_str().to_string();
                updated_summary = Some(item.summary.clone());
                break;
            }
        }
        if updated_summary.is_some() {
            self.enforce_quotas();
        }
        updated_summary
    }

    fn enforce_quotas(&mut self) {
        // 1. Ring buffer count cap
        while self.items.len() > self.max_items {
            if let Some(old) = self.items.pop_front() {
                self.reclaim_entry_resources(&old);
            }
        }

        // 2. Total inline body memory watermark: evict oldest bodies while preserving metadata
        if self.mem_body_bytes > self.mem_budget_bytes {
            for item in self.items.iter_mut() {
                if self.mem_body_bytes <= self.mem_budget_bytes {
                    break;
                }
                if let StoredBody::Inline { bytes, .. } = &item.res_body {
                    let freed = bytes.len() as u64;
                    self.mem_body_bytes = self.mem_body_bytes.saturating_sub(freed);
                    item.res_body = StoredBody::Evicted { total_bytes: freed };
                    item.summary.res_body_state = "evicted".into();
                }
                if self.mem_body_bytes <= self.mem_budget_bytes {
                    break;
                }
                if let StoredBody::Inline { bytes, .. } = &item.req_body {
                    let freed = bytes.len() as u64;
                    self.mem_body_bytes = self.mem_body_bytes.saturating_sub(freed);
                    item.req_body = StoredBody::Evicted { total_bytes: freed };
                    item.summary.req_body_state = "evicted".into();
                }
            }
        }

        // 3. Total temp/proxy disk spill quota: delete oldest spilled files
        if self.disk_body_bytes > self.disk_quota_bytes {
            for item in self.items.iter_mut() {
                if self.disk_body_bytes <= self.disk_quota_bytes {
                    break;
                }
                if let StoredBody::Spilled {
                    path, total_bytes, ..
                } = &item.res_body
                {
                    let freed = *total_bytes;
                    let _ = fs::remove_file(path);
                    self.disk_body_bytes = self.disk_body_bytes.saturating_sub(freed);
                    item.res_body = StoredBody::Evicted { total_bytes: freed };
                    item.summary.res_body_state = "evicted".into();
                }
                if self.disk_body_bytes <= self.disk_quota_bytes {
                    break;
                }
                if let StoredBody::Spilled {
                    path, total_bytes, ..
                } = &item.req_body
                {
                    let freed = *total_bytes;
                    let _ = fs::remove_file(path);
                    self.disk_body_bytes = self.disk_body_bytes.saturating_sub(freed);
                    item.req_body = StoredBody::Evicted { total_bytes: freed };
                    item.summary.req_body_state = "evicted".into();
                }
            }
        }
    }

    fn reclaim_entry_resources(&mut self, entry: &StoredExchange) {
        self.mem_body_bytes = self
            .mem_body_bytes
            .saturating_sub(entry.req_body.mem_bytes() + entry.res_body.mem_bytes());
        if let StoredBody::Spilled {
            path, total_bytes, ..
        } = &entry.req_body
        {
            let _ = fs::remove_file(path);
            self.disk_body_bytes = self.disk_body_bytes.saturating_sub(*total_bytes);
        }
        if let StoredBody::Spilled {
            path, total_bytes, ..
        } = &entry.res_body
        {
            let _ = fs::remove_file(path);
            self.disk_body_bytes = self.disk_body_bytes.saturating_sub(*total_bytes);
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.mem_body_bytes = 0;
        self.disk_body_bytes = 0;
        cleanup_proxy_temp_dir(&self.temp_dir);
    }

    /// Called when the user clicks "Clean temp cache" in StorageView while proxy is running.
    pub fn mark_spilled_expired(&mut self) {
        self.disk_body_bytes = 0;
        for item in self.items.iter_mut() {
            if let StoredBody::Spilled { total_bytes, .. } = &item.req_body {
                item.req_body = StoredBody::Evicted {
                    total_bytes: *total_bytes,
                };
                item.summary.req_body_state = "evicted".into();
            }
            if let StoredBody::Spilled { total_bytes, .. } = &item.res_body {
                item.res_body = StoredBody::Evicted {
                    total_bytes: *total_bytes,
                };
                item.summary.res_body_state = "evicted".into();
            }
        }
    }

    pub fn list_summaries(&self) -> Vec<ProxyExchangeSummary> {
        self.items.iter().map(|i| i.summary.clone()).collect()
    }

    /// Full-text search across URL, headers, client app, matched rules, and inline text bodies.
    pub fn search_exchange_ids(&self, raw_query: &str) -> Vec<String> {
        let q = raw_query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.items.iter().map(|i| i.summary.id.clone()).collect();
        }
        let mut matched = Vec::new();
        for entry in &self.items {
            if exchange_matches_query(entry, &q) {
                matched.push(entry.summary.id.clone());
            }
        }
        matched
    }

    pub fn get_detail(&self, id: &str) -> Option<ProxyExchangeDetail> {
        let entry = self.items.iter().find(|i| i.summary.id == id)?;
        let req_ct = header_value(&entry.req_headers, "content-type").unwrap_or_default();
        let res_ct = if !entry.summary.content_type.is_empty() {
            entry.summary.content_type.clone()
        } else {
            header_value(&entry.res_headers, "content-type").unwrap_or_default()
        };

        // By default, do NOT auto-load spilled large bodies (> inline limit) until user clicks "Load preview"
        let preview_limit = self.inline_limit_bytes as usize;
        let req_body = build_body_payload(&entry.req_body, &req_ct, false, preview_limit);
        let res_body = build_body_payload(&entry.res_body, &res_ct, false, preview_limit);
        let curl_command = build_curl_command(entry);

        Some(ProxyExchangeDetail {
            summary: entry.summary.clone(),
            req_headers: entry.req_headers.clone(),
            res_headers: entry.res_headers.clone(),
            req_body,
            res_body,
            diff: entry.diff.clone(),
            curl_command,
        })
    }

    pub fn load_body_on_demand(
        &self,
        id: &str,
        side: &str,
        full: bool,
    ) -> Result<ProxyBodyPayload, String> {
        let entry = self
            .items
            .iter()
            .find(|i| i.summary.id == id)
            .ok_or_else(|| "Exchange not found".to_string())?;
        let max_bytes = if full { usize::MAX } else { 1024 * 1024 };
        if side == "request" {
            let ct = header_value(&entry.req_headers, "content-type").unwrap_or_default();
            Ok(build_body_payload(&entry.req_body, &ct, true, max_bytes))
        } else {
            let ct = if !entry.summary.content_type.is_empty() {
                entry.summary.content_type.clone()
            } else {
                header_value(&entry.res_headers, "content-type").unwrap_or_default()
            };
            Ok(build_body_payload(&entry.res_body, &ct, true, max_bytes))
        }
    }

    pub fn save_body_to_path(&self, id: &str, side: &str, target: &Path) -> Result<u64, String> {
        let entry = self
            .items
            .iter()
            .find(|i| i.summary.id == id)
            .ok_or_else(|| "Exchange not found".to_string())?;
        let body = if side == "request" {
            &entry.req_body
        } else {
            &entry.res_body
        };
        let raw = read_raw_decoded_bytes(body)?;
        fs::write(target, &raw).map_err(|e| e.to_string())?;
        Ok(raw.len() as u64)
    }
}

pub fn cleanup_proxy_temp_dir(temp_dir: &Path) {
    if temp_dir.exists() {
        let _ = fs::remove_dir_all(temp_dir);
    }
}

fn header_value(headers: &[ProxyHeaderEntry], name: &str) -> Option<String> {
    headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case(name))
        .map(|h| h.value.clone())
}

fn body_matches_query(body: &StoredBody, content_type: &str, q_lower: &str) -> bool {
    if !is_text_content_type(content_type) {
        return false;
    }
    match body {
        StoredBody::Inline {
            bytes,
            content_encoding,
        } => {
            let decoded = decompress_bytes(bytes, content_encoding);
            if let Ok(text) = std::str::from_utf8(&decoded) {
                text.to_ascii_lowercase().contains(q_lower)
            } else {
                String::from_utf8_lossy(&decoded)
                    .to_ascii_lowercase()
                    .contains(q_lower)
            }
        }
        _ => false,
    }
}

fn exchange_matches_query(entry: &StoredExchange, q_lower: &str) -> bool {
    let s = &entry.summary;
    if s.url.to_ascii_lowercase().contains(q_lower)
        || s.method.to_ascii_lowercase().contains(q_lower)
        || s.status.to_string().contains(q_lower)
        || s.client_app.to_ascii_lowercase().contains(q_lower)
        || s.rewritten_url
            .as_deref()
            .map(|u| u.to_ascii_lowercase().contains(q_lower))
            .unwrap_or(false)
        || s.matched_rules
            .iter()
            .any(|r| r.to_ascii_lowercase().contains(q_lower))
    {
        return true;
    }
    for h in &entry.req_headers {
        if h.name.to_ascii_lowercase().contains(q_lower)
            || h.value.to_ascii_lowercase().contains(q_lower)
        {
            return true;
        }
    }
    for h in &entry.res_headers {
        if h.name.to_ascii_lowercase().contains(q_lower)
            || h.value.to_ascii_lowercase().contains(q_lower)
        {
            return true;
        }
    }
    let req_ct = header_value(&entry.req_headers, "content-type").unwrap_or_default();
    if body_matches_query(&entry.req_body, &req_ct, q_lower) {
        return true;
    }
    let res_ct = if !s.content_type.is_empty() {
        s.content_type.as_str()
    } else {
        ""
    };
    if body_matches_query(&entry.res_body, res_ct, q_lower) {
        return true;
    }
    false
}

pub fn is_streaming_media_type(content_type: &str) -> bool {
    let low = content_type.to_ascii_lowercase();
    low.starts_with("video/")
        || low.starts_with("audio/")
        || low.contains("mpegurl")
        || low.contains("dash+xml")
}

fn is_image_content_type(content_type: &str) -> bool {
    content_type
        .trim()
        .to_ascii_lowercase()
        .starts_with("image/")
}

fn is_text_content_type(content_type: &str) -> bool {
    let low = content_type.to_ascii_lowercase();
    low.is_empty()
        || low.starts_with("text/")
        || low.contains("json")
        || low.contains("javascript")
        || low.contains("ecmascript")
        || low.contains("xml")
        || low.contains("x-www-form-urlencoded")
        || low.contains("graphql")
        || low.contains("csv")
        || low.contains("yaml")
        || low.contains("svg")
}

pub fn decompress_bytes(raw: &[u8], content_encoding: &str) -> Vec<u8> {
    let enc = content_encoding.trim().to_ascii_lowercase();
    if enc.is_empty() || enc == "identity" {
        return raw.to_vec();
    }
    if enc.contains("gzip") {
        let mut decoder = GzDecoder::new(raw);
        let mut out = Vec::new();
        if decoder.read_to_end(&mut out).is_ok() {
            return out;
        }
    } else if enc.contains("br") {
        let mut decoder = brotli_decompressor::Decompressor::new(raw, 4096);
        let mut out = Vec::new();
        if decoder.read_to_end(&mut out).is_ok() {
            return out;
        }
    } else if enc.contains("deflate") {
        let mut decoder = DeflateDecoder::new(raw);
        let mut out = Vec::new();
        if decoder.read_to_end(&mut out).is_ok() {
            return out;
        }
    }
    raw.to_vec()
}

fn read_raw_decoded_bytes(body: &StoredBody) -> Result<Vec<u8>, String> {
    match body {
        StoredBody::Empty => Ok(Vec::new()),
        StoredBody::Inline {
            bytes,
            content_encoding,
        } => Ok(decompress_bytes(bytes, content_encoding)),
        StoredBody::Spilled {
            path,
            content_encoding,
            ..
        } => {
            let disk = fs::read(path).map_err(|_| "Cached body file was cleaned".to_string())?;
            Ok(decompress_bytes(&disk, content_encoding))
        }
        StoredBody::Omitted { .. } => Err("Body was omitted due to size or media type".into()),
        StoredBody::Evicted { .. } => Err("Body was evicted by cache quota".into()),
    }
}

fn build_body_payload(
    body: &StoredBody,
    content_type: &str,
    load_spilled: bool,
    max_preview_bytes: usize,
) -> ProxyBodyPayload {
    let is_image = is_image_content_type(content_type);
    match body {
        StoredBody::Empty => ProxyBodyPayload {
            state: "empty".into(),
            total_bytes: 0,
            loaded_bytes: 0,
            truncated: false,
            is_binary: false,
            is_image: false,
            content_type: content_type.to_string(),
            text: None,
            base64: None,
            spill_expired: false,
        },
        StoredBody::Omitted { total_bytes } => ProxyBodyPayload {
            state: "omitted".into(),
            total_bytes: *total_bytes,
            loaded_bytes: 0,
            truncated: false,
            is_binary: !is_text_content_type(content_type),
            is_image,
            content_type: content_type.to_string(),
            text: None,
            base64: None,
            spill_expired: false,
        },
        StoredBody::Evicted { total_bytes } => ProxyBodyPayload {
            state: "evicted".into(),
            total_bytes: *total_bytes,
            loaded_bytes: 0,
            truncated: false,
            is_binary: !is_text_content_type(content_type),
            is_image,
            content_type: content_type.to_string(),
            text: None,
            base64: None,
            spill_expired: false,
        },
        StoredBody::Spilled {
            path,
            total_bytes,
            content_encoding,
        } => {
            if !load_spilled {
                let exists = path.exists();
                return ProxyBodyPayload {
                    state: "spilled".into(),
                    total_bytes: *total_bytes,
                    loaded_bytes: 0,
                    truncated: false,
                    is_binary: !is_text_content_type(content_type),
                    is_image,
                    content_type: content_type.to_string(),
                    text: None,
                    base64: None,
                    spill_expired: !exists,
                };
            }
            match fs::read(path) {
                Ok(raw) => {
                    let decoded = decompress_bytes(&raw, content_encoding);
                    render_bytes_payload("spilled", decoded, content_type, max_preview_bytes)
                }
                Err(_) => ProxyBodyPayload {
                    state: "evicted".into(),
                    total_bytes: *total_bytes,
                    loaded_bytes: 0,
                    truncated: false,
                    is_binary: !is_text_content_type(content_type),
                    is_image,
                    content_type: content_type.to_string(),
                    text: None,
                    base64: None,
                    spill_expired: true,
                },
            }
        }
        StoredBody::Inline {
            bytes,
            content_encoding,
        } => {
            let decoded = decompress_bytes(bytes, content_encoding);
            render_bytes_payload("inline", decoded, content_type, max_preview_bytes)
        }
    }
}

fn render_bytes_payload(
    state: &str,
    decoded: Vec<u8>,
    content_type: &str,
    max_preview_bytes: usize,
) -> ProxyBodyPayload {
    let total_bytes = decoded.len() as u64;
    let is_image = is_image_content_type(content_type);

    if is_image {
        // Inline base64 for image preview & lightbox (up to 20MB when explicitly loaded)
        let b64 = BASE64.encode(&decoded);
        return ProxyBodyPayload {
            state: state.into(),
            total_bytes,
            loaded_bytes: total_bytes,
            truncated: false,
            is_binary: true,
            is_image: true,
            content_type: content_type.to_string(),
            text: None,
            base64: Some(b64),
            spill_expired: false,
        };
    }

    let looks_text = is_text_content_type(content_type)
        || std::str::from_utf8(&decoded[..decoded.len().min(2048)]).is_ok();

    if looks_text {
        let truncated = decoded.len() > max_preview_bytes;
        let slice = if truncated {
            &decoded[..max_preview_bytes]
        } else {
            &decoded[..]
        };
        let text = String::from_utf8_lossy(slice).into_owned();
        ProxyBodyPayload {
            state: state.into(),
            total_bytes,
            loaded_bytes: slice.len() as u64,
            truncated,
            is_binary: false,
            is_image: false,
            content_type: content_type.to_string(),
            text: Some(text),
            base64: None,
            spill_expired: false,
        }
    } else {
        ProxyBodyPayload {
            state: state.into(),
            total_bytes,
            loaded_bytes: 0,
            truncated: false,
            is_binary: true,
            is_image: false,
            content_type: content_type.to_string(),
            text: None,
            base64: None,
            spill_expired: false,
        }
    }
}

fn shell_escape_single(s: &str) -> String {
    s.replace('\'', "'\\''")
}

pub fn build_curl_command(entry: &StoredExchange) -> String {
    let mut parts = vec![format!(
        "curl -X {} '{}'",
        entry.summary.method,
        shell_escape_single(&entry.summary.url)
    )];

    for h in &entry.req_headers {
        let low = h.name.to_ascii_lowercase();
        if matches!(
            low.as_str(),
            "host" | "content-length" | "connection" | "proxy-connection" | "transfer-encoding"
        ) {
            continue;
        }
        parts.push(format!(
            "-H '{}: {}'",
            shell_escape_single(&h.name),
            shell_escape_single(&h.value)
        ));
    }

    if let StoredBody::Inline {
        bytes,
        content_encoding,
    } = &entry.req_body
    {
        let decoded = decompress_bytes(bytes, content_encoding);
        if !decoded.is_empty() && decoded.len() <= 256 * 1024 {
            if let Ok(text) = std::str::from_utf8(&decoded) {
                parts.push(format!("--data-raw '{}'", shell_escape_single(text)));
            }
        }
    }

    parts.join(" \\\n  ")
}
