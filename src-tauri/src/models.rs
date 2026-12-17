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

fn default_open_qrcode_hotkey() -> String {
    "Ctrl+Q".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeySettings {
    /// Defaults: screenshot "F1", toggle_screen_record "F2", toggle_main_window "F3", open_clipboard_url "Ctrl+O"; all others ""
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
    pub open_clipboard: String,
    #[serde(default = "default_open_clipboard_url_hotkey")]
    pub open_clipboard_url: String,
    #[serde(default = "default_open_qrcode_hotkey")]
    pub open_qrcode: String,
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
            open_clipboard: String::new(),
            open_clipboard_url: default_open_clipboard_url_hotkey(),
            open_qrcode: default_open_qrcode_hotkey(),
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
            max_items: 20,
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

fn default_language() -> String {
    "zh".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub theme: String,
    #[serde(default = "default_language")]
    pub language: String,
    pub launch_at_startup: bool,
    pub silent_startup: bool,
    pub close_to_tray: bool,
    pub always_on_top: bool,
    #[serde(default)]
    pub include_prerelease: bool,
    pub modules: ModuleSwitches,
    pub hotkeys: HotkeySettings,
    pub clipboard: ClipboardSettings,
    pub recorder: RecorderSettings,
    pub scroll_reverse: ScrollReverseSettings,
    pub reminders: ReminderSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            language: default_language(),
            launch_at_startup: true,
            silent_startup: true,
            close_to_tray: true,
            always_on_top: false,
            include_prerelease: false,
            modules: ModuleSwitches::default(),
            hotkeys: HotkeySettings::default(),
            clipboard: ClipboardSettings::default(),
            recorder: RecorderSettings::default(),
            scroll_reverse: ScrollReverseSettings::default(),
            reminders: ReminderSettings::default(),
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
    pub has_update: bool,
    pub badge_visible: bool,
    pub checking: bool,
    pub updating: bool,
    pub download_percent: f32,
    pub stage: String,
    pub error_message: Option<String>,
    pub release_url: String,
    pub download_url: Option<String>,
    pub install_kind: String,
    pub last_checked_at: Option<i64>,
}
