use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleSwitches {
    pub screenshot: bool,
    pub screen_recorder: bool,
    pub audio_recorder: bool,
    pub clipboard: bool,
    pub notes: bool,
    pub reminders: bool,
    #[serde(default = "default_true")]
    pub qrcode: bool,
    pub scroll_reverse: bool,
    #[serde(default = "default_true")]
    pub proxy: bool,
}

impl Default for ModuleSwitches {
    fn default() -> Self {
        Self {
            screenshot: true,
            screen_recorder: true,
            audio_recorder: true,
            clipboard: true,
            notes: true,
            reminders: true,
            qrcode: true,
            scroll_reverse: true,
            proxy: true,
        }
    }
}

fn default_toggle_main_window_hotkey() -> String {
    "F3".to_string()
}

fn default_toggle_screen_record_hotkey() -> String {
    "F2".to_string()
}

fn default_deskpin_hotkey() -> String {
    "F4".to_string()
}

fn default_open_clipboard_url_hotkey() -> String {
    "Ctrl+O".to_string()
}

fn default_open_clipboard_hotkey() -> String {
    #[cfg(target_os = "macos")]
    {
        "Cmd+Shift+C".to_string()
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Ctrl+Shift+C".to_string()
    }
}

fn default_open_qrcode_hotkey() -> String {
    "Ctrl+Q".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeySettings {
    /// Defaults: screenshot "F1", toggle_screen_record "F2", toggle_main_window "F3", open_clipboard "Cmd/Ctrl+Shift+C", open_clipboard_url "Ctrl+O"; all others ""
    pub screenshot: String,
    #[serde(default = "default_toggle_main_window_hotkey")]
    pub toggle_main_window: String,
    #[serde(default = "default_toggle_screen_record_hotkey")]
    pub toggle_screen_record: String,
    #[serde(default = "default_deskpin_hotkey")]
    pub deskpin: String,
    pub toggle_audio_record: String,
    pub toggle_scroll_reverse: String,
    pub toggle_pins_visibility: String,
    pub quick_note: String,
    #[serde(default = "default_open_clipboard_hotkey")]
    pub open_clipboard: String,
    #[serde(default = "default_open_clipboard_url_hotkey")]
    pub open_clipboard_url: String,
    #[serde(default = "default_open_qrcode_hotkey")]
    pub open_qrcode: String,
    #[serde(default)]
    pub toggle_proxy: String,
    pub paused: bool,
}

impl Default for HotkeySettings {
    fn default() -> Self {
        Self {
            screenshot: "F1".to_string(),
            toggle_main_window: default_toggle_main_window_hotkey(),
            toggle_screen_record: default_toggle_screen_record_hotkey(),
            deskpin: default_deskpin_hotkey(),
            toggle_audio_record: String::new(),
            toggle_scroll_reverse: String::new(),
            toggle_pins_visibility: String::new(),
            quick_note: String::new(),
            open_clipboard: default_open_clipboard_hotkey(),
            open_clipboard_url: default_open_clipboard_url_hotkey(),
            open_qrcode: default_open_qrcode_hotkey(),
            toggle_proxy: String::new(),
            paused: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardSettings {
    pub max_items: u32,
    pub paused: bool,
    pub max_image_mb: u32,
    #[serde(default)]
    pub ignored_apps: Vec<String>,
    #[serde(default = "default_true")]
    pub url_popup_enabled: bool,
    #[serde(default = "default_true")]
    pub url_hotkey_enabled: bool,
}

impl Default for ClipboardSettings {
    fn default() -> Self {
        Self {
            max_items: 100,
            paused: false,
            max_image_mb: 20,
            ignored_apps: Vec::new(),
            url_popup_enabled: true,
            url_hotkey_enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardUrlPopupState {
    pub url: String,
    pub hotkey: String,
    pub duration_ms: u64,
    pub seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecorderSettings {
    pub default_resolution: String,
    pub default_fps: u32,
    pub record_system_audio: bool,
    pub record_mic_audio: bool,
    pub mic_device_id: String,
    pub audio_format: String,
}

impl Default for RecorderSettings {
    fn default() -> Self {
        Self {
            default_resolution: "native".into(),
            default_fps: 60,
            record_system_audio: true,
            record_mic_audio: false,
            mic_device_id: "default".into(),
            audio_format: "m4a".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrollReverseSettings {
    pub enabled: bool,
    pub reverse_horizontal: bool,
    pub mouse_only: bool,
}

impl Default for ScrollReverseSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            reverse_horizontal: false,
            mouse_only: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReminderSettings {
    pub ringtone: String,
    pub custom_ringtone_path: String,
    pub sound_enabled: bool,
}

impl Default for ReminderSettings {
    fn default() -> Self {
        Self {
            ringtone: "crystal".into(),
            custom_ringtone_path: String::new(),
            sound_enabled: true,
        }
    }
}

fn default_proxy_port() -> u16 {
    8888
}
fn default_proxy_max_items() -> usize {
    2000
}
fn default_proxy_mem_budget_mb() -> u64 {
    64
}
fn default_proxy_inline_kb() -> u64 {
    3072
}
fn default_proxy_disk_limit_mb() -> u64 {
    30
}
fn default_proxy_disk_quota_mb() -> u64 {
    500
}
fn default_upstream_mode() -> String {
    "auto".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxySettings {
    #[serde(default = "default_proxy_port")]
    pub port: u16,
    #[serde(default = "default_true")]
    pub allow_lan: bool,
    #[serde(default)]
    pub decrypt_https: bool,
    #[serde(default = "default_true")]
    pub auto_system_proxy: bool,
    #[serde(default = "default_proxy_max_items")]
    pub max_items: usize,
    #[serde(default = "default_proxy_mem_budget_mb")]
    pub memory_body_budget_mb: u64,
    #[serde(default = "default_proxy_inline_kb")]
    pub inline_body_limit_kb: u64,
    #[serde(default = "default_proxy_disk_limit_mb")]
    pub disk_body_limit_mb: u64,
    #[serde(default = "default_proxy_disk_quota_mb")]
    pub disk_quota_mb: u64,
    /// "auto" (chain original system proxy) | "direct" | "custom"
    #[serde(default = "default_upstream_mode")]
    pub upstream_mode: String,
    #[serde(default)]
    pub custom_upstream: String,
    #[serde(default)]
    pub show_process_name: bool,
    #[serde(default = "default_true")]
    pub lan_device_popup_enabled: bool,
}

impl Default for ProxySettings {
    fn default() -> Self {
        Self {
            port: default_proxy_port(),
            allow_lan: true,
            decrypt_https: false,
            auto_system_proxy: true,
            max_items: default_proxy_max_items(),
            memory_body_budget_mb: default_proxy_mem_budget_mb(),
            inline_body_limit_kb: default_proxy_inline_kb(),
            disk_body_limit_mb: default_proxy_disk_limit_mb(),
            disk_quota_mb: default_proxy_disk_quota_mb(),
            upstream_mode: default_upstream_mode(),
            custom_upstream: String::new(),
            show_process_name: false,
            lan_device_popup_enabled: true,
        }
    }
}

fn default_mcp_port() -> u16 {
    18888
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolGroups {
    #[serde(default = "default_true")]
    pub proxy: bool,
    #[serde(default = "default_true")]
    pub media: bool,
    #[serde(default = "default_true")]
    pub reminders: bool,
    #[serde(default = "default_true")]
    pub notes: bool,
    #[serde(default = "default_true")]
    pub clipboard: bool,
}

impl Default for McpToolGroups {
    fn default() -> Self {
        Self {
            proxy: true,
            media: true,
            reminders: true,
            notes: true,
            clipboard: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_mcp_port")]
    pub port: u16,
    #[serde(default)]
    pub token: String,
    #[serde(default = "default_true")]
    pub mask_sensitive_headers: bool,
    #[serde(default)]
    pub tool_groups: McpToolGroups,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: default_mcp_port(),
            token: String::new(),
            mask_sensitive_headers: true,
            tool_groups: McpToolGroups::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    pub running: bool,
    pub port: u16,
    pub endpoint_url: String,
    pub last_error: Option<String>,
}

fn default_language() -> String {
    "zh".into()
}

pub const DEFAULT_WORKSPACE_ORDER: [&str; 6] = [
    "clipboard",
    "notes",
    "reminders",
    "media",
    "qrcode",
    "proxy",
];

/// Bump this `YYYYMMDDHHmm` timestamp to trigger a one-time reset of selected settings for existing users.
pub const SETTINGS_DEFAULTS_RESET_AT: u64 = 202612291135;

pub fn default_workspace_order() -> Vec<String> {
    DEFAULT_WORKSPACE_ORDER.iter().map(|s| (*s).to_string()).collect()
}

pub fn normalize_workspace_order(order: &[String]) -> Vec<String> {
    let mut result = Vec::with_capacity(DEFAULT_WORKSPACE_ORDER.len());
    for item in order {
        if DEFAULT_WORKSPACE_ORDER.contains(&item.as_str()) && !result.iter().any(|x| x == item) {
            result.push(item.clone());
        }
    }
    for &default_item in &DEFAULT_WORKSPACE_ORDER {
        if !result.iter().any(|x| x == default_item) {
            result.push(default_item.to_string());
        }
    }
    result
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub defaults_reset_at: u64,
    pub theme: String,
    #[serde(default = "default_language")]
    pub language: String,
    pub launch_at_startup: bool,
    pub silent_startup: bool,
    pub close_to_tray: bool,
    pub always_on_top: bool,
    #[serde(default)]
    pub include_prerelease: bool,
    #[serde(default = "default_true")]
    pub auto_silent_update: bool,
    pub modules: ModuleSwitches,
    #[serde(default = "default_workspace_order")]
    pub workspace_order: Vec<String>,
    pub hotkeys: HotkeySettings,
    pub clipboard: ClipboardSettings,
    pub recorder: RecorderSettings,
    pub scroll_reverse: ScrollReverseSettings,
    pub reminders: ReminderSettings,
    #[serde(default)]
    pub proxy: ProxySettings,
    #[serde(default)]
    pub mcp: McpSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            defaults_reset_at: SETTINGS_DEFAULTS_RESET_AT,
            theme: "system".into(),
            language: default_language(),
            launch_at_startup: true,
            silent_startup: true,
            close_to_tray: true,
            always_on_top: false,
            include_prerelease: false,
            auto_silent_update: true,
            modules: ModuleSwitches::default(),
            workspace_order: default_workspace_order(),
            hotkeys: HotkeySettings::default(),
            clipboard: ClipboardSettings::default(),
            recorder: RecorderSettings::default(),
            scroll_reverse: ScrollReverseSettings::default(),
            reminders: ReminderSettings::default(),
            proxy: ProxySettings::default(),
            mcp: McpSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageInitStatus {
    pub data_root: String,
    pub is_portable: bool,
    pub needs_user_selection: bool,
    pub exe_dir_writable: bool,
    pub suggested_fallback_root: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderUsage {
    pub key: String,
    pub label: String,
    pub rel_path: String,
    pub abs_path: String,
    pub bytes: u64,
    pub file_count: u64,
    pub cleanable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageSummary {
    pub data_root: String,
    pub is_portable: bool,
    pub total_bytes: u64,
    pub folders: Vec<FolderUsage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TempOrphanItem {
    pub id: String,
    pub kind: String,
    pub rel_path: String,
    pub abs_path: String,
    pub byte_size: u64,
    pub created_at: i64,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardItem {
    pub id: String,
    pub kind: String,
    pub content_text: String,
    pub file_rel_path: String,
    pub thumb_rel_path: String,
    pub byte_size: u64,
    pub is_pinned: bool,
    pub source_app: String,
    pub created_at: i64,
    #[serde(default)]
    pub detected_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteAttachment {
    pub id: String,
    pub note_id: String,
    pub kind: String,
    pub file_name: String,
    pub rel_path: String,
    pub thumb_rel_path: String,
    pub byte_size: u64,
    pub duration_ms: u64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteItem {
    pub id: String,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub is_pinned: bool,
    pub is_deleted: bool,
    pub deleted_at: Option<i64>,
    pub attachments: Vec<NoteAttachment>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertNotePayload {
    pub id: Option<String>,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub is_pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReminderItem {
    pub id: String,
    pub title: String,
    pub description: String,
    pub note_id: Option<String>,
    pub trigger_at: i64,
    pub repeat_rule: String,
    pub interval_minutes: u32,
    pub status: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertReminderPayload {
    pub id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub note_id: Option<String>,
    pub trigger_at: i64,
    pub repeat_rule: String,
    pub interval_minutes: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaFolder {
    pub id: String,
    pub name: String,
    pub is_pinned: bool,
    pub sort_order: i32,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaRecord {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub rel_path: String,
    pub thumb_rel_path: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub duration_ms: u64,
    pub byte_size: u64,
    pub transcript_text: String,
    #[serde(default)]
    pub folder_id: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayInfo {
    pub id: String,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub refresh_rate_hz: u32,
    pub is_primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureWindowRect {
    /// Physical pixels relative to the captured display origin (display_x, display_y)
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSessionPayload {
    pub session_id: String,
    pub temp_rel_path: String,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub display_x: i32,
    pub display_y: i32,
    #[serde(default)]
    pub mode: String, // "screenshot" | "region"
    #[serde(default)]
    pub windows: Vec<CaptureWindowRect>,
    #[serde(default)]
    pub cursor_x: Option<i32>,
    #[serde(default)]
    pub cursor_y: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveScreenshotCropPayload {
    pub session_id: String,
    pub png_base64: String,
    pub width: u32,
    pub height: u32,
    pub action: String, // "copy" | "save" | "pin" | "note"
    #[serde(default)]
    pub pin_x: Option<f64>,
    #[serde(default)]
    pub pin_y: Option<f64>,
    #[serde(default)]
    pub logical_width: Option<f64>,
    #[serde(default)]
    pub logical_height: Option<f64>,
    #[serde(default)]
    pub pin_physical_x: Option<i32>,
    #[serde(default)]
    pub pin_physical_y: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrResult {
    pub text: String,
    pub engine: String,
    pub language_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QrDecodeResult {
    pub text: String,
    pub texts: Vec<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartRecordingRequest {
    pub mode: String, // "screen" | "audio"
    pub display_id: Option<String>,
    pub region: Option<RecordingRegion>,
    pub resolution: String,
    pub fps: u32,
    pub record_system_audio: bool,
    pub record_mic_audio: bool,
    pub mic_device_id: Option<String>,
    pub audio_format: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingState {
    pub active: bool,
    pub paused: bool,
    pub mode: Option<String>,
    pub session_id: Option<String>,
    pub region: Option<RecordingRegion>,
    pub elapsed_ms: u64,
    pub rms_level: f32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

impl Default for RecordingState {
    fn default() -> Self {
        Self {
            active: false,
            paused: false,
            mode: None,
            session_id: None,
            region: None,
            elapsed_ms: 0,
            rms_level: 0.0,
            width: 0,
            height: 0,
            fps: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingDraft {
    pub session_id: String,
    pub mode: String,
    pub temp_rel_path: String,
    pub byte_size: u64,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub has_audio: bool,
    #[serde(default)]
    pub target_folder_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoImageOverlay {
    pub id: String,
    pub image_path: String,
    pub x_ratio: f64,
    pub y_ratio: f64,
    pub w_ratio: f64,
    pub h_ratio: f64,
    pub start_sec: f64,
    pub end_sec: f64,
    pub opacity: f64,
}

fn default_one_f64() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoTrackClip {
    pub id: String,
    pub source_path: String,
    pub title: String,
    pub source_duration_sec: f64,
    #[serde(default)]
    pub trim_in_sec: f64,
    pub start_sec: f64,
    pub end_sec: f64,
    pub x_ratio: f64,
    pub y_ratio: f64,
    pub w_ratio: f64,
    pub h_ratio: f64,
    #[serde(default = "default_one_f64")]
    pub opacity: f64,
    #[serde(default = "default_one_f64")]
    pub volume: f64,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub has_audio: bool,
    #[serde(default)]
    pub audio_detached: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTrackClip {
    pub id: String,
    pub source_path: String,
    pub title: String,
    pub source_duration_sec: f64,
    #[serde(default)]
    pub trim_in_sec: f64,
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default = "default_one_f64")]
    pub volume: f64,
    #[serde(default)]
    pub muted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbedMediaInfo {
    pub rel_path: String,
    pub title: String,
    pub mode: String,
    pub byte_size: u64,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub has_audio: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportMediaRequest {
    pub session_id: String,
    pub mode: String,
    pub temp_rel_path: String,
    pub format: String,
    pub target_width: Option<u32>,
    pub target_height: Option<u32>,
    pub target_fps: Option<u32>,
    pub quality: String,
    pub trim_start_sec: f64,
    pub trim_end_sec: f64,
    #[serde(default)]
    pub main_offset_sec: f64,
    #[serde(default)]
    pub main_trim_in_sec: f64,
    #[serde(default)]
    pub main_duration_sec: f64,
    pub overlays: Vec<VideoImageOverlay>,
    #[serde(default)]
    pub video_tracks: Vec<VideoTrackClip>,
    #[serde(default)]
    pub audio_tracks: Vec<AudioTrackClip>,
    #[serde(default)]
    pub main_audio_muted: bool,
    #[serde(default = "default_one_f64")]
    pub main_audio_volume: f64,
    pub title: Option<String>,
    pub fast_native_save: bool,
    #[serde(default)]
    pub folder_id: Option<String>,
    #[serde(default)]
    pub dest_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProgressEvent {
    pub session_id: String,
    pub percent: f32,
    pub stage: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedImageInfo {
    pub rel_path: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionStatus {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub path: String,
    pub byte_size: u64,
    pub description: String,
    pub estimated_download_mb: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionItem {
    pub key: String,
    pub label: String,
    pub granted: bool,
    pub required_for: String,
    pub hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformPermissions {
    pub platform: String,
    pub items: Vec<PermissionItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub latest_tag: Option<String>,
    #[serde(default)]
    pub building_version: Option<String>,
    pub has_update: bool,
    pub badge_visible: bool,
    pub checking: bool,
    pub updating: bool,
    pub download_percent: f32,
    #[serde(default)]
    pub downloaded_bytes: u64,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub download_speed_bps: u64,
    pub stage: String,
    pub error_message: Option<String>,
    pub release_url: String,
    pub download_url: Option<String>,
    pub install_kind: String,
    pub last_checked_at: Option<i64>,
}

// ==================== Network Proxy & MITM ====================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyStatus {
    pub running: bool,
    pub paused: bool,
    pub port: u16,
    pub allow_lan: bool,
    pub decrypt_https: bool,
    pub lan_ip: Option<String>,
    pub cert_download_url: Option<String>,
    pub system_proxy_enabled: bool,
    pub ca_exists: bool,
    pub ca_trusted: bool,
    pub ca_fingerprint: String,
    pub ca_cert_path: String,
    pub upstream_effective: Option<String>,
    pub captured_count: usize,
    pub mem_body_bytes: u64,
    pub disk_body_bytes: u64,
    pub active_rule_count: usize,
    pub has_sysproxy_backup: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyHeaderEntry {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyExchangeSummary {
    pub id: String,
    pub seq: u64,
    pub started_at: i64,
    pub duration_ms: u64,
    pub method: String,
    pub scheme: String,
    pub host: String,
    pub path: String,
    pub url: String,
    pub status: u16,
    pub content_type: String,
    pub req_size: u64,
    pub res_size: u64,
    pub client_app: String,
    pub client_ip: String,
    pub is_https: bool,
    pub matched_rules: Vec<String>,
    pub rewritten_url: Option<String>,
    pub has_rewrite: bool,
    pub is_mocked: bool,
    pub error: Option<String>,
    /// "empty" | "inline" | "spilled" | "omitted" | "evicted"
    pub req_body_state: String,
    pub res_body_state: String,
    /// Optional simulated fault label e.g. "status=503" | "timeout" | "reset"
    #[serde(default)]
    pub injected_fault: Option<String>,
    /// Artificial delay injected in milliseconds (0 when none)
    #[serde(default)]
    pub added_delay_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyRewriteDiff {
    pub original_url: String,
    pub rewritten_url: String,
    pub original_req_headers: Vec<ProxyHeaderEntry>,
    pub rewritten_req_headers: Vec<ProxyHeaderEntry>,
    pub original_res_headers: Vec<ProxyHeaderEntry>,
    pub rewritten_res_headers: Vec<ProxyHeaderEntry>,
    pub matched_rules: Vec<String>,
    pub is_mocked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyBodyPayload {
    /// "empty" | "inline" | "spilled" | "omitted" | "evicted"
    pub state: String,
    pub total_bytes: u64,
    pub loaded_bytes: u64,
    pub truncated: bool,
    pub is_binary: bool,
    pub is_image: bool,
    pub content_type: String,
    pub text: Option<String>,
    pub base64: Option<String>,
    pub spill_expired: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyExchangeDetail {
    pub summary: ProxyExchangeSummary,
    pub req_headers: Vec<ProxyHeaderEntry>,
    pub res_headers: Vec<ProxyHeaderEntry>,
    pub req_body: ProxyBodyPayload,
    pub res_body: ProxyBodyPayload,
    pub diff: Option<ProxyRewriteDiff>,
    pub curl_command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyRuleGroup {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub sort_order: i32,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyHeaderOp {
    /// "request" | "response"
    pub target: String,
    /// "set" | "append" | "remove"
    pub action: String,
    pub name: String,
    #[serde(default)]
    pub value: String,
}

fn default_fault_rate() -> f32 {
    100.0
}

fn default_fault_mode() -> String {
    "status".into()
}

fn default_fault_status() -> u16 {
    503
}

fn default_fault_timeout_sec() -> f64 {
    30.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyRuleFault {
    #[serde(default)]
    pub enabled: bool,
    /// Manual delay in seconds (supports 2 decimal places, 0..=60)
    #[serde(default)]
    pub delay_sec: f64,
    #[serde(default)]
    pub error_enabled: bool,
    #[serde(default = "default_fault_rate")]
    pub error_rate_pct: f32,
    /// "status" | "timeout" | "reset"
    #[serde(default = "default_fault_mode")]
    pub error_mode: String,
    #[serde(default = "default_fault_status")]
    pub error_status: u16,
    #[serde(default)]
    pub error_body: String,
    #[serde(default = "default_fault_timeout_sec")]
    pub timeout_sec: f64,
}

impl Default for ProxyRuleFault {
    fn default() -> Self {
        Self {
            enabled: false,
            delay_sec: 0.0,
            error_enabled: false,
            error_rate_pct: 100.0,
            error_mode: "status".into(),
            error_status: 503,
            error_body: String::new(),
            timeout_sec: 30.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyFaultConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Manual delay in seconds (supports 2 decimal places, 0..=60)
    #[serde(default)]
    pub delay_sec: f64,
    #[serde(default)]
    pub error_enabled: bool,
    #[serde(default = "default_fault_rate")]
    pub error_rate_pct: f32,
    /// "status" | "timeout" | "reset"
    #[serde(default = "default_fault_mode")]
    pub error_mode: String,
    #[serde(default = "default_fault_status")]
    pub error_status: u16,
    #[serde(default)]
    pub error_body: String,
    #[serde(default = "default_fault_timeout_sec")]
    pub timeout_sec: f64,
    #[serde(default = "default_true")]
    pub bypass_localhost: bool,
    #[serde(default = "default_true")]
    pub bypass_options: bool,
    #[serde(default)]
    pub apply_to_mock: bool,
}

impl Default for ProxyFaultConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            delay_sec: 0.0,
            error_enabled: false,
            error_rate_pct: 100.0,
            error_mode: "status".into(),
            error_status: 503,
            error_body: String::new(),
            timeout_sec: 30.0,
            bypass_localhost: true,
            bypass_options: true,
            apply_to_mock: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyRule {
    pub id: String,
    pub group_id: String,
    pub name: String,
    pub enabled: bool,
    pub sort_order: i32,
    pub match_pattern: String,
    /// "wildcard" | "regex" | "contains"
    pub match_type: String,
    pub methods: Vec<String>,
    /// "map_remote" | "header" | "mock" | "map_local" | "fault"
    pub rule_kind: String,
    pub map_remote_url: String,
    pub rewrite_host: bool,
    pub rewrite_cookie: bool,
    pub auto_cors: bool,
    pub skip_tls_verify: bool,
    pub header_ops: Vec<ProxyHeaderOp>,
    pub mock_status: u16,
    pub mock_content_type: String,
    pub mock_body: String,
    pub map_local_path: String,
    #[serde(default)]
    pub fault: Option<ProxyRuleFault>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyFilterConfig {
    /// "all" | "whitelist" | "blacklist"
    pub app_mode: String,
    pub app_list: Vec<String>,
    /// "all" | "whitelist" | "blacklist"
    pub url_mode: String,
    pub url_list: Vec<String>,
    pub builtin_passthrough_enabled: bool,
    pub rules_override_filter: bool,
    pub full_capture_patterns: Vec<String>,
}

impl Default for ProxyFilterConfig {
    fn default() -> Self {
        Self {
            app_mode: "all".into(),
            app_list: Vec::new(),
            url_mode: "all".into(),
            url_list: Vec::new(),
            builtin_passthrough_enabled: true,
            rules_override_filter: true,
            full_capture_patterns: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyReplayRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<ProxyHeaderEntry>,
    pub body_text: Option<String>,
    #[serde(default)]
    pub force_full_capture: bool,
    #[serde(default)]
    pub skip_tls_verify: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningAppInfo {
    pub name: String,
    pub seen_in_proxy: bool,
    #[serde(default)]
    pub device_label: Option<String>,
    #[serde(default)]
    pub device_kind: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyLanDeviceInfo {
    pub ip: String,
    /// Matches existing clientApp filter format: "LAN (<ip>)"
    pub client_app: String,
    /// "phone" | "tablet" | "desktop" | "unknown"
    pub device_kind: String,
    /// Raw compact device label from headers (no built-in model dictionary), e.g. "iPhone", "iPad", "Android · V2309A", "Windows", "macOS", "Linux"
    pub device_label: String,
    pub model: String,
    pub os: String,
    /// 0=unknown/CONNECT, 1=coarse, 2=platform/device, 3=platform/device+model
    pub confidence: u8,
    /// "connect" | "ua" | "client_hints" | "cert_portal"
    pub source: String,
    pub first_seen_at: i64,
    pub last_target: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyLanPopupState {
    pub devices: Vec<ProxyLanDeviceInfo>,
    pub seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyNavigatePayload {
    /// "traffic" | "filters"
    pub sub_view: String,
    #[serde(default)]
    pub highlight_apps: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_workspace_order_dedups_and_fills_missing() {
        let input = vec![
            "proxy".to_string(),
            "unknown".to_string(),
            "notes".to_string(),
            "proxy".to_string(),
        ];
        assert_eq!(
            normalize_workspace_order(&input),
            vec!["proxy", "notes", "clipboard", "reminders", "media", "qrcode"]
        );
    }

    #[test]
    fn legacy_settings_without_workspace_order_defaults_cleanly() {
        let mut value = serde_json::to_value(AppSettings::default()).unwrap();
        value.as_object_mut().unwrap().remove("workspaceOrder");
        let parsed: AppSettings = serde_json::from_value(value).unwrap();
        assert_eq!(parsed.workspace_order, default_workspace_order());
    }
}
