pub mod proxy;

use crate::models::{
    CaptureWindowRect, DisplayInfo, OcrResult, PlatformPermissions, StartRecordingRequest,
};
use crate::platform::{
    ActiveRecorderHandle, CapturedScreen, ScrollReverserHandle, StoppedRecording,
};
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, WebviewWindow};

extern "C" {
    fn mb_free_string(ptr: *mut c_char);
    fn mb_scroll_start(reverse_horizontal: bool, mouse_only: bool) -> bool;
    fn mb_scroll_stop();
    fn mb_ocr_png_bytes(data: *const u8, len: usize) -> *mut c_char;
    fn mb_list_displays_json() -> *mut c_char;
    fn mb_capture_screen_png(display_id: *const c_char, out_path: *const c_char) -> *mut c_char;
    fn mb_list_capture_windows_json(
        display_x: i32,
        display_y: i32,
        display_w: u32,
        display_h: u32,
        scale_factor: f64,
    ) -> *mut c_char;
    fn mb_recorder_start(
        mode: *const c_char,
        display_id: *const c_char,
        width: u32,
        height: u32,
        fps: u32,
        has_region: bool,
        region_x: i32,
        region_y: i32,
        region_w: u32,
        region_h: u32,
        record_system_audio: bool,
        record_mic_audio: bool,
        out_path: *const c_char,
    ) -> bool;
    fn mb_recorder_pause();
    fn mb_recorder_resume();
    fn mb_recorder_rms() -> f32;
    fn mb_recorder_stop() -> *mut c_char;
    fn mb_frontmost_app_name() -> *mut c_char;
    fn mb_pasteboard_change_count() -> i64;
    fn mb_exclude_nswindow(ns_window: *mut c_void);
    fn mb_check_permissions_json() -> *mut c_char;
    fn mb_open_permission_pane(key: *const c_char) -> bool;
    fn mb_start_system_wake_observer(cb: extern "C" fn());
}

static MAC_WAKE_CALLBACK: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> =
    std::sync::OnceLock::new();

extern "C" fn mac_wake_trampoline() {
    if let Some(cb) = MAC_WAKE_CALLBACK.get() {
        cb();
    }
}

pub fn start_system_wake_listener<F>(on_wake: F)
where
    F: Fn() + Send + Sync + 'static,
{
    if MAC_WAKE_CALLBACK.set(Box::new(on_wake)).is_ok() {
        unsafe {
            mb_start_system_wake_observer(mac_wake_trampoline);
        }
    }
}

unsafe fn take_swift_string(ptr: *mut c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
    mb_free_string(ptr);
    Some(s)
}

pub struct MacScrollReverser;

impl ScrollReverserHandle for MacScrollReverser {
    fn stop(&mut self) {
        unsafe {
            mb_scroll_stop();
        }
    }
}

impl Drop for MacScrollReverser {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn start_scroll_reverser(
    reverse_horizontal: bool,
    mouse_only: bool,
) -> Result<Box<dyn ScrollReverserHandle>, String> {
    let ok = unsafe { mb_scroll_start(reverse_horizontal, mouse_only) };
    if ok {
        Ok(Box::new(MacScrollReverser))
    } else {
        Err(crate::state::tr(
            "开启 macOS 鼠标滚轮反转失败，请先在「系统设置 → 隐私与安全性 → 辅助功能」中授予 MortisBox 权限",
            "Failed to enable macOS mouse scroll reversal. Please grant Accessibility permission to MortisBox in System Settings → Privacy & Security → Accessibility",
        )
        .into())
    }
}

pub fn run_native_ocr(png_bytes: &[u8]) -> Result<OcrResult, String> {
    let text = unsafe { take_swift_string(mb_ocr_png_bytes(png_bytes.as_ptr(), png_bytes.len())) }
        .ok_or_else(|| crate::state::tr("Apple Vision OCR 调用失败", "Apple Vision OCR failed").to_string())?;
    Ok(OcrResult {
        text,
        engine: "Apple Vision Native OCR".into(),
        language_hint: Some("zh-Hans / en-US".into()),
    })
}

pub fn list_displays() -> Result<Vec<DisplayInfo>, String> {
    let json = unsafe { take_swift_string(mb_list_displays_json()) }
        .ok_or_else(|| crate::state::tr("获取 macOS 显示器列表失败", "Failed to list macOS displays").to_string())?;
    serde_json::from_str::<Vec<DisplayInfo>>(&json).map_err(|e| e.to_string())
}

#[derive(serde::Deserialize)]
struct MacCaptureMeta {
    width: u32,
    height: u32,
    scale_factor: f64,
    display_x: i32,
    display_y: i32,
}

pub fn capture_display_screen(
    display_id: Option<&str>,
    out_path: &Path,
) -> Result<CapturedScreen, String> {
    let c_disp = CString::new(display_id.unwrap_or("")).map_err(|e| e.to_string())?;
    let c_path = CString::new(out_path.to_string_lossy().as_ref()).map_err(|e| e.to_string())?;
    let json = unsafe { take_swift_string(mb_capture_screen_png(c_disp.as_ptr(), c_path.as_ptr())) }
        .ok_or_else(|| {
            crate::state::tr(
                "macOS 截屏失败，请检查「屏幕录制」权限是否已授予",
                "macOS screen capture failed. Please check that Screen Recording permission is granted",
            )
            .to_string()
        })?;
    let meta: MacCaptureMeta = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    Ok(CapturedScreen {
        width: meta.width,
        height: meta.height,
        scale_factor: meta.scale_factor,
        display_x: meta.display_x,
        display_y: meta.display_y,
    })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct MacCaptureWindowsPayload {
    #[serde(default)]
    windows: Vec<CaptureWindowRect>,
    cursor_x: Option<i32>,
    cursor_y: Option<i32>,
}

pub fn list_capture_windows(
    display_x: i32,
    display_y: i32,
    display_w: u32,
    display_h: u32,
    scale_factor: f64,
) -> (Vec<CaptureWindowRect>, Option<(i32, i32)>) {
    let json = unsafe {
        take_swift_string(mb_list_capture_windows_json(
            display_x,
            display_y,
            display_w,
            display_h,
            scale_factor,
        ))
    };
    if let Some(raw) = json {
        if let Ok(parsed) = serde_json::from_str::<MacCaptureWindowsPayload>(&raw) {
            let cursor = match (parsed.cursor_x, parsed.cursor_y) {
                (Some(x), Some(y)) => Some((x, y)),
                _ => None,
            };
            return (parsed.windows, cursor);
        }
    }
    (Vec::new(), None)
}

pub struct MacMediaRecorder {
    output_path: PathBuf,
    width: u32,
    height: u32,
    fps: u32,
    has_audio: bool,
}

#[derive(serde::Deserialize)]
struct MacStopMeta {
    duration_ms: u64,
}

impl ActiveRecorderHandle for MacMediaRecorder {
    fn pause(&mut self) -> Result<(), String> {
        unsafe {
            mb_recorder_pause();
        }
        Ok(())
    }

    fn resume(&mut self) -> Result<(), String> {
        unsafe {
            mb_recorder_resume();
        }
        Ok(())
    }

    fn current_rms(&self) -> f32 {
        unsafe { mb_recorder_rms() }
    }

    fn stop(self: Box<Self>) -> Result<StoppedRecording, String> {
        let json = unsafe { take_swift_string(mb_recorder_stop()) }
            .ok_or_else(|| crate::state::tr("停止 macOS 录制失败", "Failed to stop macOS recording").to_string())?;
        let meta = serde_json::from_str::<MacStopMeta>(&json).unwrap_or(MacStopMeta {
            duration_ms: 0,
        });
        Ok(StoppedRecording {
            output_path: self.output_path,
            duration_ms: meta.duration_ms,
            width: self.width,
            height: self.height,
            fps: self.fps,
            has_audio: self.has_audio,
        })
    }
}

pub fn start_media_recorder(
    request: &StartRecordingRequest,
    display: &DisplayInfo,
    width: u32,
    height: u32,
    fps: u32,
    output_path: &Path,
) -> Result<Box<dyn ActiveRecorderHandle>, String> {
    // On macOS, native AVAssetWriter outputs M4A directly for audio-only mode
    let actual_out = if request.mode == "audio" {
        output_path.with_extension("m4a")
    } else {
        output_path.to_path_buf()
    };

    let c_mode = CString::new(request.mode.as_str()).map_err(|e| e.to_string())?;
    let c_disp = CString::new(display.id.as_str()).map_err(|e| e.to_string())?;
    let c_out = CString::new(actual_out.to_string_lossy().as_ref()).map_err(|e| e.to_string())?;

    let (has_region, rx, ry, rw, rh) = if let Some(ref reg) = request.region {
        let sf = display.scale_factor.max(1.0);
        // Convert physical pixel coordinates to logical points relative to target display for ScreenCaptureKit sourceRect
        let lx = (((reg.x - display.x) as f64) / sf).round() as i32;
        let ly = (((reg.y - display.y) as f64) / sf).round() as i32;
        let lw = ((reg.width as f64) / sf).round().max(2.0) as u32;
        let lh = ((reg.height as f64) / sf).round().max(2.0) as u32;
        (true, lx.max(0), ly.max(0), lw, lh)
    } else {
        (false, 0, 0, 0, 0)
    };

    let ok = unsafe {
        mb_recorder_start(
            c_mode.as_ptr(),
            c_disp.as_ptr(),
            width,
            height,
            fps,
            has_region,
            rx,
            ry,
            rw,
            rh,
            request.record_system_audio,
            request.record_mic_audio,
            c_out.as_ptr(),
        )
    };
    if !ok {
        return Err(crate::state::tr(
            "启动 macOS ScreenCaptureKit / AVFoundation 录制失败，请检查屏幕录制与麦克风权限",
            "Failed to start macOS ScreenCaptureKit / AVFoundation recording. Please check Screen Recording and Microphone permissions",
        )
        .into());
    }

    Ok(Box::new(MacMediaRecorder {
        output_path: actual_out,
        width,
        height,
        fps,
        has_audio: request.record_system_audio || request.record_mic_audio,
    }))
}

pub fn start_clipboard_listener<F>(_app: AppHandle, on_change: F)
where
    F: Fn() + Send + Sync + 'static,
{
    let _ = thread::Builder::new()
        .name("mortisbox-mac-clipboard".into())
        .spawn(move || {
            let mut last = unsafe { mb_pasteboard_change_count() };
            loop {
                thread::sleep(Duration::from_millis(750));
                let cur = unsafe { mb_pasteboard_change_count() };
                if cur != last {
                    last = cur;
                    on_change();
                }
            }
        });
}

pub fn get_frontmost_app_name() -> Option<String> {
    unsafe { take_swift_string(mb_frontmost_app_name()) }
}

pub fn exclude_window_from_capture(win: &WebviewWindow) {
    if let Ok(ns_win) = win.ns_window() {
        unsafe {
            mb_exclude_nswindow(ns_win);
        }
    }
}

pub fn check_permissions() -> PlatformPermissions {
    let raw = unsafe { take_swift_string(mb_check_permissions_json()) }.unwrap_or_default();
    serde_json::from_str::<PlatformPermissions>(&raw).unwrap_or(PlatformPermissions {
        platform: "macos".into(),
        items: Vec::new(),
    })
}

pub fn open_permission_settings(key: &str) -> Result<(), String> {
    let c_key = CString::new(key).map_err(|e| e.to_string())?;
    let ok = unsafe { mb_open_permission_pane(c_key.as_ptr()) };
    if ok {
        Ok(())
    } else {
        Err(crate::state::tr("无法打开 macOS 系统隐私设置面板", "Failed to open macOS Privacy & Security settings").into())
    }
}

extern "C" {
    fn mb_scroll_capture_start(dx: i32, dy: i32, x: i32, y: i32, w: u32, h: u32) -> *mut c_void;
    fn mb_scroll_capture_wait(handle: *mut c_void) -> i32;
    fn mb_scroll_capture_read(handle: *mut c_void, rgb: *mut u8, len: usize) -> i32;
    fn mb_scroll_capture_stop(handle: *mut c_void);
}

pub struct ScrollSource {
    origin: (i32, i32),
    handle: *mut c_void,
}

// The Swift object owns a locked pixel buffer. The session mutex serializes
// reads and teardown even when Tokio schedules them on different threads.
unsafe impl Send for ScrollSource {}

impl ScrollSource {
    pub fn new(x: i32, y: i32) -> Self {
        Self { origin: (x, y), handle: std::ptr::null_mut() }
    }

    pub fn frame(&mut self, region: &crate::models::RecordingRegion) -> Result<Option<image::RgbImage>, String> {
        if self.handle.is_null() {
            self.handle = unsafe {
                mb_scroll_capture_start(
                    self.origin.0, self.origin.1, region.x - self.origin.0, region.y - self.origin.1,
                    region.width, region.height,
                )
            };
        }
        if self.handle.is_null() {
            return Err(crate::state::tr("无法截取选区，请检查屏幕录制权限", "Capture failed. Check Screen Recording permission.").into());
        }
        // Wait before allocating the RGB output buffer. Idle sampling now costs
        // only a condition wait instead of a fresh width*height allocation.
        let ready = unsafe { mb_scroll_capture_wait(self.handle) };
        if ready == 0 {
            return Ok(None);
        }
        if ready < 0 {
            self.stop();
            return Err(crate::state::tr("无法截取选区，请检查屏幕录制权限", "Capture failed. Check Screen Recording permission.").into());
        }
        let mut pixels = vec![0; (region.width * region.height * 3) as usize];
        let result = unsafe { mb_scroll_capture_read(self.handle, pixels.as_mut_ptr(), pixels.len()) };
        if result == 0 {
            return Ok(None);
        }
        if result < 0 {
            self.stop();
            return Err(crate::state::tr("无法截取选区，请检查屏幕录制权限", "Capture failed. Check Screen Recording permission.").into());
        }
        Ok(image::RgbImage::from_raw(region.width, region.height, pixels))
    }

    pub fn stop(&mut self) {
        if !self.handle.is_null() {
            unsafe { mb_scroll_capture_stop(self.handle) };
            self.handle = std::ptr::null_mut();
        }
    }
}

impl Drop for ScrollSource {
    fn drop(&mut self) {
        self.stop();
    }
}
