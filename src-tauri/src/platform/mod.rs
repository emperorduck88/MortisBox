use crate::models::{
    AudioDeviceInfo, CaptureWindowRect, DisplayInfo, OcrResult, PlatformPermissions,
    StartRecordingRequest,
};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, WebviewWindow};

#[cfg(windows)]
pub mod windows;

#[cfg(target_os = "macos")]
pub mod macos;

pub struct CapturedScreen {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub display_x: i32,
    pub display_y: i32,
}

pub struct StoppedRecording {
    pub output_path: PathBuf,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub has_audio: bool,
}

pub trait ScrollReverserHandle: Send + Sync {
    fn stop(&mut self);
}

pub trait ActiveRecorderHandle: Send + Sync {
    fn pause(&mut self) -> Result<(), String>;
    fn resume(&mut self) -> Result<(), String>;
    fn current_rms(&self) -> f32;
    fn stop(self: Box<Self>) -> Result<StoppedRecording, String>;
}

#[cfg(target_os = "macos")]
pub fn start_scroll_reverser(
    reverse_horizontal: bool,
    mouse_only: bool,
) -> Result<Box<dyn ScrollReverserHandle>, String> {
    macos::start_scroll_reverser(reverse_horizontal, mouse_only)
}

pub fn run_native_ocr(png_bytes: &[u8]) -> Result<OcrResult, String> {
    #[cfg(windows)]
    {
        windows::ocr::run_winrt_ocr(png_bytes)
    }
    #[cfg(target_os = "macos")]
    {
        macos::run_native_ocr(png_bytes)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = png_bytes;
        Err(crate::state::tr("当前平台暂不支持系统原生 OCR", "Native offline OCR is not supported on this platform").into())
    }
}

/// Fast in-memory screen capture returning `(metadata, image_bytes, ext, mime)` with zero PNG re-encoding on Windows.
pub fn capture_display_screen_memory(
    display_id: Option<&str>,
    temp_dir: &Path,
) -> Result<(CapturedScreen, Vec<u8>, &'static str, &'static str), String> {
    #[cfg(windows)]
    {
        let _ = temp_dir;
        windows::capture::capture_display_screen_bmp(display_id)
    }
    #[cfg(target_os = "macos")]
    {
        let tmp = temp_dir.join(format!("cap_mem_{}.png", uuid::Uuid::new_v4()));
        let meta = macos::capture_display_screen(display_id, &tmp)?;
        let bytes = std::fs::read(&tmp).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(&tmp);
        Ok((meta, bytes, "png", "image/png"))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (display_id, temp_dir);
        Err(crate::state::tr("当前平台暂不支持截屏", "Screen capture is not supported on this platform").into())
    }
}

/// Enumerate visible top-level windows on the captured display in Z-order (topmost first),
/// plus the current cursor position relative to the display origin in physical pixels.
pub fn list_capture_windows(
    display_x: i32,
    display_y: i32,
    display_w: u32,
    display_h: u32,
    scale_factor: f64,
) -> (Vec<CaptureWindowRect>, Option<(i32, i32)>) {
    #[cfg(windows)]
    {
        let _ = scale_factor;
        windows::capture::list_capture_windows(display_x, display_y, display_w, display_h)
    }
    #[cfg(target_os = "macos")]
    {
        macos::list_capture_windows(display_x, display_y, display_w, display_h, scale_factor)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (display_x, display_y, display_w, display_h, scale_factor);
        (Vec::new(), None)
    }
}

pub fn list_displays() -> Result<Vec<DisplayInfo>, String> {
    #[cfg(windows)]
    {
        windows::list_displays()
    }
    #[cfg(target_os = "macos")]
    {
        macos::list_displays()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Ok(Vec::new())
    }
}

pub fn list_audio_devices() -> Result<Vec<AudioDeviceInfo>, String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|d| d.name().ok())
        .unwrap_or_default();

    let mut out = vec![AudioDeviceInfo {
        id: "default".into(),
        name: if default_name.is_empty() {
            crate::state::tr("系统默认麦克风", "System Default Microphone").into()
        } else {
            format!("{} ({default_name})", crate::state::tr("默认", "Default"))
        },
        is_default: true,
    }];

    if let Ok(devices) = host.input_devices() {
        for dev in devices {
            if let Ok(name) = dev.name() {
                out.push(AudioDeviceInfo {
                    id: name.clone(),
                    name,
                    is_default: false,
                });
            }
        }
    }
    Ok(out)
}

pub fn start_media_recorder(
    req: &StartRecordingRequest,
    display: &DisplayInfo,
    width: u32,
    height: u32,
    fps: u32,
    output_path: &Path,
    ffmpeg_path: Option<&Path>,
) -> Result<Box<dyn ActiveRecorderHandle>, String> {
    #[cfg(windows)]
    {
        windows::recorder::start(req, display, width, height, fps, output_path, ffmpeg_path)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = ffmpeg_path;
        macos::start_media_recorder(req, display, width, height, fps, output_path)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (req, display, width, height, fps, output_path, ffmpeg_path);
        Err(crate::state::tr("当前平台暂不支持录制", "Recording is not supported on this platform").into())
    }
}

pub fn start_clipboard_listener<F>(app: AppHandle, on_change: F)
where
    F: Fn() + Send + Sync + 'static,
{
    #[cfg(windows)]
    {
        windows::clipboard::start_listener(app, on_change);
    }
    #[cfg(target_os = "macos")]
    {
        macos::start_clipboard_listener(app, on_change);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (app, on_change);
    }
}

pub fn stop_clipboard_listener() {
    #[cfg(windows)]
    {
        windows::clipboard::stop_listener();
    }
}

pub fn get_frontmost_app_name() -> Option<String> {
    #[cfg(windows)]
    {
        windows::get_frontmost_app_name()
    }
    #[cfg(target_os = "macos")]
    {
        macos::get_frontmost_app_name()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}

pub fn set_window_physical_bounds(
    win: &WebviewWindow,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    scale_factor: f64,
    topmost: bool,
) {
    #[cfg(windows)]
    {
        let _ = scale_factor;
        windows::set_window_physical_bounds(win, x, y, width, height, topmost);
    }
    #[cfg(not(windows))]
    {
        let _ = topmost;
        let sf = scale_factor.max(1.0);
        let _ = win.set_position(tauri::LogicalPosition::new((x as f64) / sf, (y as f64) / sf));
        let _ = win.set_size(tauri::LogicalSize::new((width as f64) / sf, (height as f64) / sf));
    }
}

pub fn exclude_window_from_capture(win: &WebviewWindow) {
    #[cfg(windows)]
    {
        windows::exclude_window_from_capture(win);
    }
    #[cfg(target_os = "macos")]
    {
        macos::exclude_window_from_capture(win);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = win;
    }
}

pub fn prepare_window_cloaked_for_paint(win: &WebviewWindow) {
    #[cfg(windows)]
    {
        windows::prepare_window_cloaked_for_paint(win);
    }
    #[cfg(not(windows))]
    {
        let _ = win;
    }
}

pub fn show_window_no_activate(win: &WebviewWindow) {
    #[cfg(windows)]
    {
        windows::show_window_no_activate(win);
    }
    #[cfg(not(windows))]
    {
        let _ = win.show();
    }
}

pub fn hide_window_native(win: &WebviewWindow) {
    #[cfg(windows)]
    {
        windows::hide_window_native(win);
    }
    #[cfg(not(windows))]
    {
        let _ = win.hide();
    }
}

pub fn focus_window(win: &WebviewWindow) {
    #[cfg(windows)]
    {
        windows::focus_window(win);
    }
    #[cfg(not(windows))]
    {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

pub fn is_window_in_front(win: &WebviewWindow) -> bool {
    #[cfg(windows)]
    {
        windows::is_window_in_front(win)
    }
    #[cfg(not(windows))]
    {
        win.is_focused().unwrap_or(false)
    }
}

pub fn check_permissions() -> PlatformPermissions {
    #[cfg(windows)]
    {
        windows::check_permissions()
    }
    #[cfg(target_os = "macos")]
    {
        macos::check_permissions()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        PlatformPermissions {
            platform: "linux".into(),
            items: Vec::new(),
        }
    }
}

pub fn open_permission_settings(key: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::open_permission_settings(key)
    }
    #[cfg(target_os = "macos")]
    {
        macos::open_permission_settings(key)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = key;
        Ok(())
    }
}

pub fn toggle_deskpin_picker() -> Result<bool, String> {
    #[cfg(windows)]
    {
        windows::deskpin::toggle_picker()
    }
    #[cfg(not(windows))]
    {
        Err(crate::state::tr(
            "窗口置顶（图钉）功能仅支持 Windows",
            "Window DeskPin is only supported on Windows",
        )
        .into())
    }
}

pub fn shutdown_deskpin() {
    #[cfg(windows)]
    {
        windows::deskpin::shutdown_deskpin();
    }
}

pub fn start_system_wake_listener<F>(on_wake: F)
where
    F: Fn() + Send + Sync + 'static,
{
    #[cfg(windows)]
    {
        windows::start_system_wake_listener(on_wake);
    }
    #[cfg(target_os = "macos")]
    {
        macos::start_system_wake_listener(on_wake);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = on_wake;
    }
}

pub fn stop_system_wake_listener() {
    #[cfg(windows)]
    {
        windows::stop_system_wake_listener();
    }
}

/// Suppress console window flashing when spawning background CLI tools (ffmpeg, asr, powershell) on Windows.
pub fn configure_background_command(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

// ==================== Network Proxy Platform Helpers ====================

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MacOsServiceProxyState {
    pub service: String,
    pub http_enabled: bool,
    pub http_server: String,
    pub http_port: u16,
    pub https_enabled: bool,
    pub https_server: String,
    pub https_port: u16,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SystemProxySnapshot {
    pub platform: String,
    pub enabled: bool,
    pub server: String,
    pub override_list: String,
    #[serde(default)]
    pub macos_services: Vec<MacOsServiceProxyState>,
}

pub fn read_system_proxy() -> Result<SystemProxySnapshot, String> {
    #[cfg(windows)]
    {
        windows::proxy::read_system_proxy()
    }
    #[cfg(target_os = "macos")]
    {
        macos::proxy::read_system_proxy()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Ok(SystemProxySnapshot::default())
    }
}

pub fn set_system_proxy(port: u16) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::proxy::set_system_proxy(port)
    }
    #[cfg(target_os = "macos")]
    {
        macos::proxy::set_system_proxy(port)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = port;
        Err("System proxy is not supported on this platform".into())
    }
}

pub fn restore_system_proxy(snapshot: &SystemProxySnapshot) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::proxy::restore_system_proxy(snapshot)
    }
    #[cfg(target_os = "macos")]
    {
        macos::proxy::restore_system_proxy(snapshot)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = snapshot;
        Ok(())
    }
}

pub fn is_root_ca_trusted(fingerprint_hex: &str) -> bool {
    #[cfg(windows)]
    {
        windows::proxy::is_root_ca_trusted(fingerprint_hex)
    }
    #[cfg(target_os = "macos")]
    {
        macos::proxy::is_root_ca_trusted(fingerprint_hex)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = fingerprint_hex;
        false
    }
}

pub fn install_root_ca(cert_path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::proxy::install_root_ca(cert_path)
    }
    #[cfg(target_os = "macos")]
    {
        macos::proxy::install_root_ca(cert_path)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = cert_path;
        Err("CA installation is not supported on this platform".into())
    }
}

pub fn uninstall_root_ca() -> Result<(), String> {
    #[cfg(windows)]
    {
        windows::proxy::uninstall_root_ca()
    }
    #[cfg(target_os = "macos")]
    {
        macos::proxy::uninstall_root_ca()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Ok(())
    }
}

pub fn lookup_client_app_by_peer(peer: std::net::SocketAddr, proxy_port: u16) -> String {
    #[cfg(windows)]
    {
        windows::proxy::lookup_client_app_by_peer(peer, proxy_port)
    }
    #[cfg(target_os = "macos")]
    {
        macos::proxy::lookup_client_app_by_peer(peer, proxy_port)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = proxy_port;
        if peer.ip().is_loopback() {
            "Local".into()
        } else {
            format!("LAN ({})", peer.ip())
        }
    }
}

pub fn list_running_app_names() -> Vec<String> {
    #[cfg(windows)]
    {
        windows::proxy::list_running_app_names()
    }
    #[cfg(target_os = "macos")]
    {
        macos::proxy::list_running_app_names()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Vec::new()
    }
}

/// Zero-packet kernel route probe to find the primary LAN IPv4 address for mobile QR certificate setup.
pub fn detect_lan_ipv4() -> Option<String> {
    for probe in ["8.8.8.8:80", "1.1.1.1:80", "192.168.1.1:80", "10.0.0.1:80"] {
        if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(probe).is_ok() {
                if let Ok(std::net::SocketAddr::V4(v4)) = sock.local_addr() {
                    let ip = *v4.ip();
                    if !ip.is_loopback() && !ip.is_unspecified() {
                        return Some(ip.to_string());
                    }
                }
            }
        }
    }
    None
}
