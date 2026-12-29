use crate::models::{
    AppSettings, CaptureSessionPayload, ClipboardUrlPopupState, ProxyLanPopupState,
    ProxyNavigatePayload, RecordingDraft, RecordingState, UpdateStatus,
};
use crate::platform::{ActiveRecorderHandle, ScrollReverserHandle};
use crate::storage::db::Database;
use crate::storage::StorageManager;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

static BACKEND_IS_ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_backend_language(lang: &str) {
    BACKEND_IS_ENGLISH.store(lang == "en", Ordering::Relaxed);
}

pub fn is_english() -> bool {
    BACKEND_IS_ENGLISH.load(Ordering::Relaxed)
}

pub fn tr<'a>(zh: &'a str, en: &'a str) -> &'a str {
    if is_english() {
        en
    } else {
        zh
    }
}

pub struct AppState {
    pub storage: RwLock<StorageManager>,
    pub db: RwLock<Arc<Database>>,
    pub settings: RwLock<AppSettings>,
    pub pending_scroll_png: tokio::sync::Mutex<Option<Vec<u8>>>,
    pub scroll_capture: Mutex<Option<Arc<crate::modules::scroll_capture::Session>>>,
    pub capture_sessions: Mutex<HashMap<String, CaptureSessionPayload>>,
    /// Transient in-memory screenshot buffer (cleared to 0 bytes as soon as capture closes)
    pub capture_image_cache: Mutex<HashMap<String, (Vec<u8>, &'static str)>>,
    /// Transient text content for pinned clipboard text cards (cleared when pin closes)
    pub pin_text_cache: Mutex<HashMap<String, String>>,
    /// Tracks active pin windows (`label -> (rel_path, text_key)`) for cleanup on OS close / Alt+F4
    pub pin_window_meta: Mutex<HashMap<String, (String, Option<String>)>>,
    /// Session-scoped external local media files explicitly picked by user for zero-copy streaming
    pub external_media_map: Mutex<HashMap<String, PathBuf>>,
    pub recording_state: Mutex<RecordingState>,
    pub active_recorder: Mutex<Option<Box<dyn ActiveRecorderHandle>>>,
    pub recording_drafts: Mutex<HashMap<String, RecordingDraft>>,
    pub scroll_reverser: Mutex<Option<Box<dyn ScrollReverserHandle>>>,
    pub clipboard_self_write: AtomicBool,
    pub pins_hidden: AtomicBool,
    pub hotkeys_recording_suspended: AtomicBool,
    #[cfg(target_os = "macos")]
    pub tray_scroll_item: Mutex<Option<tauri::menu::CheckMenuItem<tauri::Wry>>>,
    pub tray_pause_hk_item: Mutex<Option<tauri::menu::CheckMenuItem<tauri::Wry>>>,
    pub reminder_notify: Arc<tokio::sync::Notify>,
    /// Latest URL extracted from the most recent clipboard item:
    /// `None` = unobserved since startup, `Some(None)` = latest item is not a URL, `Some(Some(url))` = latest URL
    pub latest_clipboard_url: Mutex<Option<Option<String>>>,
    /// Active payload for the bottom-right clipboard URL quick-open popup
    pub url_popup_state: Mutex<Option<ClipboardUrlPopupState>>,
    /// Active payload for the persistent bottom-right external LAN device popup
    pub lan_popup_state: Mutex<Option<ProxyLanPopupState>>,
    /// Pending navigation directive when waking/rebuilding the main window into ProxyView
    pub pending_proxy_nav: Mutex<Option<ProxyNavigatePayload>>,
    /// Cached application version / update check state across window rebuilds
    pub update_status: Mutex<UpdateStatus>,
    /// Release tag whose sidebar red-dot badge has already been dismissed in this session
    pub update_badge_dismissed_tag: Mutex<Option<String>>,
    /// Lazy-initialized network proxy & MITM runtime (`None` until first started; zero overhead when off)
    pub proxy: Mutex<Option<crate::modules::proxy::ProxyRuntime>>,
    /// Optional local MCP HTTP server runtime (`None` when disabled)
    pub mcp: Mutex<Option<crate::modules::mcp::McpRuntime>>,
}

impl AppState {
    pub fn new() -> Result<Self, String> {
        let storage = StorageManager::init();
        let db = Arc::new(Database::open(&storage.db_path())?);
        let settings = crate::modules::settings::load_settings_from_disk(&storage.settings_path());
        set_backend_language(&settings.language);

        Ok(Self {
            storage: RwLock::new(storage),
            db: RwLock::new(db),
            settings: RwLock::new(settings),
            pending_scroll_png: tokio::sync::Mutex::new(None),
            scroll_capture: Mutex::new(None),
            capture_sessions: Mutex::new(HashMap::new()),
            capture_image_cache: Mutex::new(HashMap::new()),
            pin_text_cache: Mutex::new(HashMap::new()),
            pin_window_meta: Mutex::new(HashMap::new()),
            external_media_map: Mutex::new(HashMap::new()),
            recording_state: Mutex::new(RecordingState::default()),
            active_recorder: Mutex::new(None),
            recording_drafts: Mutex::new(HashMap::new()),
            scroll_reverser: Mutex::new(None),
            clipboard_self_write: AtomicBool::new(false),
            pins_hidden: AtomicBool::new(false),
            hotkeys_recording_suspended: AtomicBool::new(false),
            #[cfg(target_os = "macos")]
            tray_scroll_item: Mutex::new(None),
            tray_pause_hk_item: Mutex::new(None),
            reminder_notify: Arc::new(tokio::sync::Notify::new()),
            latest_clipboard_url: Mutex::new(None),
            url_popup_state: Mutex::new(None),
            lan_popup_state: Mutex::new(None),
            pending_proxy_nav: Mutex::new(None),
            update_status: Mutex::new(crate::modules::updater::default_update_status()),
            update_badge_dismissed_tag: Mutex::new(None),
            proxy: Mutex::new(None),
            mcp: Mutex::new(None),
        })
    }

    pub fn db(&self) -> Arc<Database> {
        self.db.read().clone()
    }
}
