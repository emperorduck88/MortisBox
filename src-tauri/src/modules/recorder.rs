use crate::models::{
    AudioDeviceInfo, DisplayInfo, ExportMediaRequest, ExportProgressEvent, MediaRecord,
    ProbedMediaInfo, RecordingDraft, RecordingRegion, RecordingState, StagedImageInfo,
    StartRecordingRequest,
};
use crate::platform;
use crate::state::AppState;
use chrono::Utc;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};
use uuid::Uuid;

const REGION_FRAME_LABEL: &str = "region-frame";
pub(crate) const RECORDER_BAR_LABEL: &str = "recorder-bar";
const SETUP_BAR_SIZE: LogicalSize<f64> = LogicalSize::new(378.0, 452.0);
const EXPANDED_BAR_SIZE: LogicalSize<f64> = LogicalSize::new(378.0, 170.0);
const COMPACT_BAR_SIZE: LogicalSize<f64> = LogicalSize::new(214.0, 44.0);

pub fn open_region_frame_window(
    app: &AppHandle,
    region: &RecordingRegion,
    scale_factor: f64,
) -> Result<(), String> {
    close_region_frame_window(app);
    show_region_border(app, region, scale_factor, REGION_FRAME_LABEL)
}

pub(super) fn show_region_border(
    app: &AppHandle,
    region: &RecordingRegion,
    scale_factor: f64,
    label: &str,
) -> Result<(), String> {
    let sf = scale_factor.max(1.0);
    // Place the ultra-thin 1.5px highlight border 2px OUTSIDE the captured area
    let pad = 2.0;
    let fx = (region.x as f64 / sf) - pad;
    let fy = (region.y as f64 / sf) - pad;
    let fw = (region.width as f64 / sf) + pad * 2.0;
    let fh = (region.height as f64 / sf) + pad * 2.0;

    let win = WebviewWindowBuilder::new(
        app,
        label,
        WebviewUrl::App(if label == REGION_FRAME_LABEL {
            "index.html?window=region-frame".into()
        } else {
            "index.html?window=region-frame&scroll".into()
        }),
    )
    .title("MortisBox Recording Region")
    .decorations(false)
    .shadow(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .browser_accelerator_keys(false)
    .zoom_hotkeys_enabled(false)
    .devtools(false)
    .resizable(false)
    .focused(false)
    .position(fx, fy)
    .inner_size(fw.max(16.0), fh.max(16.0))
    .build()
    .map_err(|e| e.to_string())?;

    let padding = (pad * sf).round() as i32;
    platform::set_window_physical_bounds(
        &win,
        region.x - padding,
        region.y - padding,
        region.width + 2 * padding as u32,
        region.height + 2 * padding as u32,
        sf,
        true,
    );
    // Completely click-through and excluded from screen capture
    let _ = win.set_ignore_cursor_events(true);
    platform::exclude_window_from_capture(&win);
    Ok(())
}

pub fn close_region_frame_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(REGION_FRAME_LABEL) {
        let _ = win.destroy();
    }
}

/// Keep the bar anchored when resizing. Avoid the recording region when placing it at startup.
fn resize_recorder_bar(
    win: &WebviewWindow,
    size: LogicalSize<f64>,
    recording_target: Option<(&RecordingRegion, &DisplayInfo)>,
) -> tauri::Result<()> {
    let current_monitor = win.current_monitor()?;
    let monitor = if let Some((region, display)) = recording_target {
        // Tao takes Quartz points on macOS and physical pixels on Windows.
        let coordinate_scale = if cfg!(target_os = "macos") {
            display.scale_factor
        } else {
            1.0
        };
        win.monitor_from_point(
            (region.x as f64 + region.width as f64 / 2.0) / coordinate_scale,
            (region.y as f64 + region.height as f64 / 2.0) / coordinate_scale,
        )?
        .or(current_monitor.as_ref().cloned())
    } else {
        current_monitor.clone()
    };
    let Some(monitor) = monitor else {
        return win.set_size(size);
    };
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let mut pos = win.outer_position()?;
    if cfg!(target_os = "macos") {
        let current_scale = current_monitor.as_ref().map_or(scale, |m| m.scale_factor());
        pos = pos.to_logical::<f64>(current_scale).to_physical(scale);
    }
    let physical_size = size.to_physical::<u32>(scale);
    let bw = physical_size.width as i32;
    let bh = physical_size.height as i32;

    let dx1 = area.position.x;
    let dy1 = area.position.y;
    let dx2 = dx1 + area.size.width as i32;
    let dy2 = dy1 + area.size.height as i32;

    let clamp_x = |x: i32| x.clamp(dx1, (dx2 - bw).max(dx1));
    let clamp_y = |y: i32| y.clamp(dy1, (dy2 - bh).max(dy1));

    let anchor = (clamp_x(pos.x), clamp_y(pos.y));
    let (x, y) = if let Some((region, _)) = recording_target {
        let rx1 = region.x;
        let ry1 = region.y;
        let rx2 = rx1 + region.width as i32;
        let ry2 = ry1 + region.height as i32;
        let gap = (6.0 * scale).round() as i32;
        let center_x = clamp_x(rx1 + (region.width as i32 - bw) / 2);
        let align_y = clamp_y(ry1);
        [
            (rx2 + gap, align_y),
            (center_x, ry2 + gap),
            (rx1 - bw - gap, align_y),
            (center_x, ry1 - bh - gap),
        ]
        .into_iter()
        .find(|&(x, y)| x >= dx1 && x + bw <= dx2 && y >= dy1 && y + bh <= dy2)
        .unwrap_or((clamp_x(dx2), clamp_y(dy2)))
    } else {
        anchor
    };

    let position = PhysicalPosition::new(x, y);
    if cfg!(windows) {
        // Move and resize together so crossing monitors cannot override the new size.
        platform::set_window_physical_bounds(
            win,
            position.x,
            position.y,
            physical_size.width,
            physical_size.height,
            scale,
            true,
        );
        Ok(())
    } else if cfg!(target_os = "macos") {
        win.set_size(size)?;
        win.set_position(position.to_logical::<f64>(scale))
    } else {
        win.set_position(position)?;
        win.set_size(physical_size)
    }
}

pub fn open_recorder_bar_window(app: &AppHandle, mode: &str) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(RECORDER_BAR_LABEL) {
        if !app.state::<AppState>().recording_state.lock().active {
            let _ = existing.set_size(SETUP_BAR_SIZE);
        }
        existing.show().map_err(|e| e.to_string())?;
        existing.set_focus().map_err(|e| e.to_string())?;
        let _ = existing.emit("recorder-bar-shown", mode);
        return Ok(());
    }
    let region_recording = app.state::<AppState>().recording_state.lock().region.is_some();
    let size = if region_recording {
        COMPACT_BAR_SIZE
    } else {
        SETUP_BAR_SIZE
    };
    let url = format!("index.html?window=recorder-bar&mode={mode}");
    let win = WebviewWindowBuilder::new(app, RECORDER_BAR_LABEL, WebviewUrl::App(url.into()))
        .title("MortisBox Recorder")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .resizable(false)
        .browser_accelerator_keys(false)
        .zoom_hotkeys_enabled(false)
        .devtools(false)
        .inner_size(size.width, size.height)
        .center()
        .build()
        .map_err(|e| e.to_string())?;

    // Exclude floating recorder bar from screen capture on both Windows & macOS
    platform::exclude_window_from_capture(&win);
    let _ = win.set_focus();
    Ok(())
}

pub fn close_recorder_bar_window(app: &AppHandle) {
    close_region_frame_window(app);
    if let Some(existing) = app.get_webview_window(RECORDER_BAR_LABEL) {
        let _ = existing.destroy();
    }
}

/// Toggle the floating recorder bar via hotkey: close/cancel if already open, otherwise open it.
pub fn toggle_recorder_bar_window(app: &AppHandle, mode: &str) -> Result<(), String> {
    let in_region_pick = app
        .get_webview_window("capture-overlay")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
        && app
            .state::<AppState>()
            .capture_sessions
            .lock()
            .values()
            .any(|s| s.mode == "region");

    if in_region_pick {
        // Destroy the hidden recorder bar first so closing the region overlay never flashes it back.
        close_recorder_bar_window(app);
        crate::modules::capture::cancel_capture_overlay(app);
        return Ok(());
    }

    if app.get_webview_window(RECORDER_BAR_LABEL).is_some() {
        close_recorder_bar_window(app);
        return Ok(());
    }

    open_recorder_bar_window(app, mode)
}

pub fn open_media_editor_window(app: &AppHandle, draft: RecordingDraft) -> Result<(), String> {
    let state = app.state::<AppState>();
    let sid = draft.session_id.clone();
    state.recording_drafts.lock().insert(sid.clone(), draft);

    let label = format!("editor-{}", &sid[..8.min(sid.len())]);
    let url = format!("index.html?window=editor&sessionId={sid}");
    let win = WebviewWindowBuilder::new(app, label, WebviewUrl::App(url.into()))
        .title(crate::state::tr("MortisBox 预览、裁剪与导出", "MortisBox Preview, Trim & Export"))
        .decorations(false)
        .shadow(true)
        .browser_accelerator_keys(false)
        .zoom_hotkeys_enabled(false)
        .devtools(false)
        .inner_size(980.0, 650.0)
        .min_inner_size(820.0, 560.0)
        .center()
        .build()
        .map_err(|e| e.to_string())?;
    let _ = win.set_focus();
    Ok(())
}

#[tauri::command]
pub fn list_displays() -> Result<Vec<DisplayInfo>, String> {
    platform::list_displays()
}

#[tauri::command]
pub fn list_audio_devices() -> Result<Vec<AudioDeviceInfo>, String> {
    platform::list_audio_devices()
}

#[tauri::command]
pub async fn open_recorder_bar(app: AppHandle, mode: String) -> Result<(), String> {
    open_recorder_bar_window(&app, &mode)
}

#[tauri::command]
pub async fn set_region_recorder_bar_compact(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    compact: bool,
) -> Result<(), String> {
    if state.recording_state.lock().region.is_some() {
        if let Some(win) = app.get_webview_window(RECORDER_BAR_LABEL) {
            let size = if compact {
                COMPACT_BAR_SIZE
            } else {
                EXPANDED_BAR_SIZE
            };
            resize_recorder_bar(&win, size, None).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[tauri::command]
pub fn get_recording_state(state: tauri::State<'_, AppState>) -> RecordingState {
    state.recording_state.lock().clone()
}

#[tauri::command]
pub async fn start_recording(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    request: StartRecordingRequest,
) -> Result<RecordingState, String> {
    if state.recording_state.lock().active {
        return Err(crate::state::tr("已有录制任务正在进行中", "A recording session is already in progress").into());
    }

    let session_id = Uuid::new_v4().to_string();
    let is_screen = request.mode == "screen";
    let data_root_init = state.storage.read().data_root.clone();
    let (temp_rel, _) = if is_screen {
        crate::storage::allocate_timestamped_rel_path(&data_root_init, "temp", "rec_master", "mp4")
    } else {
        crate::storage::allocate_timestamped_rel_path(&data_root_init, "temp", "audio_master", "wav")
    };
    let abs_out = data_root_init.join(&temp_rel);

    // Resolve target width/height from selected display + resolution preset
    let displays = platform::list_displays().unwrap_or_default();
    let target_display = request
        .display_id
        .as_ref()
        .and_then(|id| displays.iter().find(|d| &d.id == id))
        .or_else(|| displays.iter().find(|d| d.is_primary))
        .or_else(|| displays.first())
        .cloned()
        .unwrap_or(DisplayInfo {
            id: "primary".into(),
            name: "Primary".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
            refresh_rate_hz: 60,
            is_primary: true,
        });

    let (base_w, base_h) = if let Some(ref reg) = request.region {
        (((reg.width / 2) * 2).max(2), ((reg.height / 2) * 2).max(2))
    } else {
        (target_display.width, target_display.height)
    };
    let (width, height) = if is_screen {
        resolve_preset_dimensions(base_w, base_h, &request.resolution)
    } else {
        (0, 0)
    };
    let fps = if is_screen {
        request.fps.clamp(10, target_display.refresh_rate_hz.max(60))
    } else {
        0
    };

    let data_root = state.storage.read().data_root.clone();
    let req_clone = request.clone();
    let disp_clone = target_display.clone();
    let abs_out_clone = abs_out.clone();
    let handle = tokio::task::spawn_blocking(move || {
        let ffmpeg_opt = crate::modules::asr::find_ffmpeg_binary(&data_root);
        platform::start_media_recorder(
            &req_clone,
            &disp_clone,
            width,
            height,
            fps,
            &abs_out_clone,
            ffmpeg_opt.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("{}: {e}", crate::state::tr("启动录制线程异常", "Failed to start recording thread")))??;

    let region = request.region.filter(|_| is_screen);
    if let Some(ref reg) = region {
        let _ = open_region_frame_window(&app, reg, target_display.scale_factor);
        if let Some(win) = app.get_webview_window(RECORDER_BAR_LABEL) {
            if resize_recorder_bar(&win, COMPACT_BAR_SIZE, Some((reg, &target_display))).is_err() {
                let _ = win.set_size(COMPACT_BAR_SIZE);
            }
        }
    }

    let initial_state = RecordingState {
        active: true,
        paused: false,
        mode: Some(request.mode.clone()),
        session_id: Some(session_id.clone()),
        region,
        elapsed_ms: 0,
        rms_level: 0.0,
        width,
        height,
        fps,
    };

    *state.active_recorder.lock() = Some(handle);
    *state.recording_state.lock() = initial_state.clone();
    let _ = app.emit("recording-state", &initial_state);
    if initial_state.region.is_some() {
        let settings = state.settings.read().clone();
        crate::refresh_system_tray(&app, &settings);
    }

    // Spawn lightweight telemetry ticker (elapsed timer + live audio RMS meter)
    let app_tick = app.clone();
    let sid_tick = session_id;
    let started_at = Instant::now();
    tauri::async_runtime::spawn(async move {
        let mut paused_accum = Duration::ZERO;
        let mut pause_mark: Option<Instant> = None;
        let mut interval = tokio::time::interval(Duration::from_millis(120));
        loop {
            interval.tick().await;
            let st = app_tick.state::<AppState>();
            let rms = {
                let rec_guard = st.active_recorder.lock();
                match rec_guard.as_ref() {
                    Some(h) => h.current_rms(),
                    None => break,
                }
            };
            let mut rs = st.recording_state.lock();
            if !rs.active || rs.session_id.as_deref() != Some(sid_tick.as_str()) {
                break;
            }
            if rs.paused {
                if pause_mark.is_none() {
                    pause_mark = Some(Instant::now());
                }
            } else {
                if let Some(pm) = pause_mark.take() {
                    paused_accum += pm.elapsed();
                }
                rs.elapsed_ms = started_at
                    .elapsed()
                    .saturating_sub(paused_accum)
                    .as_millis() as u64;
            }
            rs.rms_level = rms;
            let snapshot = rs.clone();
            drop(rs);
            let _ = app_tick.emit("recording-state", &snapshot);
        }
    });

    Ok(initial_state)
}

#[tauri::command]
pub async fn pause_recording(app: AppHandle) -> Result<RecordingState, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        {
            let mut rs = state.recording_state.lock();
            rs.paused = true;
            let _ = app.emit("recording-state", &*rs);
        }
        let pause_res = if let Some(h) = state.active_recorder.lock().as_mut() {
            h.pause()
        } else {
            Ok(())
        };
        if let Err(err) = pause_res {
            let mut rs = state.recording_state.lock();
            rs.paused = false;
            let _ = app.emit("recording-state", &*rs);
            return Err(err);
        }
        let snapshot = state.recording_state.lock().clone();
        let _ = app.emit("recording-state", &snapshot);
        Ok(snapshot)
    })
    .await
    .map_err(|e| format!("{}: {e}", crate::state::tr("暂停录制任务异常", "Failed to pause recording")))?
}

#[tauri::command]
pub async fn resume_recording(app: AppHandle) -> Result<RecordingState, String> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        if let Some(h) = state.active_recorder.lock().as_mut() {
            h.resume()?;
        }
        let mut rs = state.recording_state.lock();
        rs.paused = false;
        let snapshot = rs.clone();
        drop(rs);
        let _ = app.emit("recording-state", &snapshot);
        Ok(snapshot)
    })
    .await
    .map_err(|e| format!("{}: {e}", crate::state::tr("继续录制任务异常", "Failed to resume recording")))?
}

pub fn stop_recording_internal(app: &AppHandle) -> Result<RecordingDraft, String> {
    close_region_frame_window(app);
    let state = app.state::<AppState>();
    let handle = state
        .active_recorder
        .lock()
        .take()
        .ok_or_else(|| crate::state::tr("当前没有正在进行的录制", "No active recording session").to_string())?;

    let prev_state = state.recording_state.lock().clone();
    let stopped_res = handle.stop();

    // Always reset recording state back to idle even if stop() fails, so the app never gets stuck in "recording"
    let idle = RecordingState::default();
    *state.recording_state.lock() = idle.clone();
    let _ = app.emit("recording-state", &idle);
    if prev_state.region.is_some() {
        let settings = state.settings.read().clone();
        crate::refresh_system_tray(app, &settings);
        if stopped_res.is_err() {
            let _ = open_recorder_bar_window(app, "screen");
        }
    }

    let stopped = stopped_res?;

    let data_root = state.storage.read().data_root.clone();
    let temp_rel = stopped
        .output_path
        .strip_prefix(&data_root)
        .unwrap_or(&stopped.output_path)
        .to_string_lossy()
        .replace('\\', "/");

    let byte_size = fs::metadata(&stopped.output_path)
        .map(|m| m.len())
        .unwrap_or(0);

    let draft = RecordingDraft {
        session_id: prev_state
            .session_id
            .unwrap_or_else(|| Uuid::new_v4().to_string()),
        mode: prev_state.mode.unwrap_or_else(|| "screen".into()),
        temp_rel_path: temp_rel,
        byte_size,
        duration_ms: stopped.duration_ms.max(prev_state.elapsed_ms),
        width: stopped.width.max(prev_state.width),
        height: stopped.height.max(prev_state.height),
        fps: stopped.fps.max(prev_state.fps),
        has_audio: stopped.has_audio,
        target_folder_id: None,
        title: None,
    };
    state
        .recording_drafts
        .lock()
        .insert(draft.session_id.clone(), draft.clone());
    Ok(draft)
}

#[tauri::command]
pub async fn stop_recording(app: AppHandle) -> Result<RecordingDraft, String> {
    tokio::task::spawn_blocking(move || stop_recording_internal(&app))
        .await
        .map_err(|e| format!("{}: {e}", crate::state::tr("停止录制任务异常", "Failed to stop recording")))?
}

#[tauri::command]
pub async fn cancel_recording(app: AppHandle) -> Result<(), String> {
    close_region_frame_window(&app);
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        if let Some(handle) = state.active_recorder.lock().take() {
            if let Ok(stopped) = handle.stop() {
                let _ = fs::remove_file(&stopped.output_path);
            }
        }
        let idle = RecordingState::default();
        let previous = std::mem::replace(&mut *state.recording_state.lock(), idle.clone());
        let _ = app.emit("recording-state", &idle);
        if previous.region.is_some() {
            let settings = state.settings.read().clone();
            crate::refresh_system_tray(&app, &settings);
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("{}: {e}", crate::state::tr("取消录制任务异常", "Failed to cancel recording")))?
}

#[tauri::command]
pub fn get_recording_draft(
    state: tauri::State<'_, AppState>,
    session_id: String,
) -> Result<RecordingDraft, String> {
    state
        .recording_drafts
        .lock()
        .get(&session_id)
        .cloned()
        .ok_or_else(|| crate::state::tr("找不到对应的录制草稿", "Recording draft not found").into())
}

#[tauri::command]
pub async fn open_media_editor(app: AppHandle, draft: RecordingDraft) -> Result<(), String> {
    open_media_editor_window(&app, draft)
}

fn resolve_editor_media_path(state: &AppState, rel_or_ext: &str) -> Result<PathBuf, String> {
    if let Some(token) = rel_or_ext.strip_prefix("ext/") {
        return state
            .external_media_map
            .lock()
            .get(token)
            .cloned()
            .filter(|p| p.is_file())
            .ok_or_else(|| {
                crate::state::tr("找不到导入的本地媒体文件", "Imported local media file not found")
                    .into()
            });
    }
    let raw = PathBuf::from(rel_or_ext);
    if raw.is_absolute() && raw.is_file() {
        return Ok(raw);
    }
    state.storage.read().resolve_media_path(rel_or_ext)
}

pub(crate) struct ProbedMeta {
    pub(crate) is_video: bool,
    pub(crate) duration_ms: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) fps: u32,
    pub(crate) has_audio: bool,
}

fn parse_hms_duration_ms(s: &str) -> Option<u64> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: f64 = parts[0].parse().ok()?;
    let m: f64 = parts[1].parse().ok()?;
    let sec: f64 = parts[2].parse().ok()?;
    Some(((h * 3600.0 + m * 60.0 + sec) * 1000.0).round().max(0.0) as u64)
}

pub(crate) fn probe_media_meta(data_root: &Path, abs_path: &Path) -> ProbedMeta {
    let ext = abs_path
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let ext_is_video = matches!(
        ext.as_str(),
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "flv" | "ts" | "wmv"
    );

    let mut meta = ProbedMeta {
        is_video: ext_is_video,
        duration_ms: 0,
        width: 0,
        height: 0,
        fps: if ext_is_video { 30 } else { 0 },
        has_audio: !ext_is_video,
    };

    let Some(ffmpeg) = crate::modules::asr::find_ffmpeg_binary(data_root) else {
        // Without FFmpeg we can still preview in WebView; assume video may have audio
        if ext_is_video {
            meta.has_audio = true;
        }
        return meta;
    };

    let mut cmd = Command::new(ffmpeg);
    platform::configure_background_command(&mut cmd);
    let Ok(output) = cmd
        .args(["-hide_banner", "-i"])
        .arg(abs_path)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
    else {
        return meta;
    };

    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut saw_video = false;
    let mut saw_audio = false;

    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Duration:") {
            if let Some(dur_tok) = rest.split(',').next() {
                if let Some(ms) = parse_hms_duration_ms(dur_tok) {
                    meta.duration_ms = ms;
                }
            }
        }
        if trimmed.starts_with("Stream #") && trimmed.contains("Video:") {
            // Skip attached album art / cover pics (e.g. mjpeg/png in MP3/M4A)
            if !trimmed.contains("(attached pic)") {
                saw_video = true;
                for token in trimmed.split(',') {
                    let tok = token.trim();
                    if meta.width == 0 {
                        // Look for WxH pattern (e.g. "1920x1080" or "1920x1080 [SAR 1:1 DAR 16:9]")
                        if let Some(dim_part) = tok.split_whitespace().next() {
                            if let Some((ws, hs)) = dim_part.split_once('x') {
                                if let (Ok(w), Ok(h)) = (ws.parse::<u32>(), hs.parse::<u32>()) {
                                    if w >= 16 && h >= 16 {
                                        meta.width = w;
                                        meta.height = h;
                                    }
                                }
                            }
                        }
                    }
                    if tok.ends_with(" fps") {
                        if let Some(num) = tok.strip_suffix(" fps") {
                            if let Ok(f) = num.trim().parse::<f64>() {
                                if (1.0..=240.0).contains(&f) {
                                    meta.fps = f.round() as u32;
                                }
                            }
                        }
                    }
                }
            }
        }
        if trimmed.starts_with("Stream #") && trimmed.contains("Audio:") {
            saw_audio = true;
        }
    }

    if saw_video || saw_audio {
        meta.is_video = saw_video;
        meta.has_audio = saw_audio;
    }
    meta
}

/// Zero-copy import of an external local video/audio file into a new Media Editor window.
#[tauri::command]
pub async fn import_local_media_for_editor(
    app: AppHandle,
    source_path: String,
    target_folder_id: Option<String>,
) -> Result<RecordingDraft, String> {
    let abs = PathBuf::from(&source_path);
    if !abs.is_file() {
        return Err(crate::state::tr("所选媒体文件不存在", "Selected media file does not exist").into());
    }
    let state = app.state::<AppState>();
    let data_root = state.storage.read().data_root.clone();
    let abs_c = abs.clone();
    let meta = tokio::task::spawn_blocking(move || probe_media_meta(&data_root, &abs_c))
        .await
        .map_err(|e| format!("{}: {e}", crate::state::tr("探测媒体信息失败", "Failed to probe media")))?;

    let token = Uuid::new_v4().to_string();
    state.external_media_map.lock().insert(token.clone(), abs.clone());

    let byte_size = fs::metadata(&abs).map(|m| m.len()).unwrap_or(0);
    let draft = RecordingDraft {
        session_id: Uuid::new_v4().to_string(),
        mode: if meta.is_video { "screen".into() } else { "audio".into() },
        temp_rel_path: format!("ext/{token}"),
        byte_size,
        duration_ms: meta.duration_ms,
        width: meta.width,
        height: meta.height,
        fps: meta.fps,
        has_audio: meta.has_audio,
        target_folder_id: target_folder_id.filter(|s| !s.trim().is_empty()),
        title: None,
    };
    open_media_editor_window(&app, draft.clone())?;
    Ok(draft)
}

/// Zero-copy registration of an external local video/audio file as an additional editor track.
#[tauri::command]
pub async fn stage_editor_track_media(
    app: AppHandle,
    source_path: String,
) -> Result<ProbedMediaInfo, String> {
    let abs = PathBuf::from(&source_path);
    if !abs.is_file() {
        return Err(crate::state::tr("所选媒体文件不存在", "Selected media file does not exist").into());
    }
    let state = app.state::<AppState>();
    let data_root = state.storage.read().data_root.clone();
    let abs_c = abs.clone();
    let meta = tokio::task::spawn_blocking(move || probe_media_meta(&data_root, &abs_c))
        .await
        .map_err(|e| format!("{}: {e}", crate::state::tr("探测媒体信息失败", "Failed to probe media")))?;

    let token = Uuid::new_v4().to_string();
    state.external_media_map.lock().insert(token.clone(), abs.clone());

    let byte_size = fs::metadata(&abs).map(|m| m.len()).unwrap_or(0);
    let title = abs
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "media".into());

    Ok(ProbedMediaInfo {
        rel_path: format!("ext/{token}"),
        title,
        mode: if meta.is_video { "screen".into() } else { "audio".into() },
        byte_size,
        duration_ms: meta.duration_ms,
        width: meta.width,
        height: meta.height,
        fps: meta.fps,
        has_audio: meta.has_audio,
    })
}

#[tauri::command]
pub fn release_external_media_tokens(
    state: tauri::State<'_, AppState>,
    tokens: Vec<String>,
) -> Result<(), String> {
    let mut map = state.external_media_map.lock();
    for raw in tokens {
        let key = raw.strip_prefix("ext/").unwrap_or(&raw);
        map.remove(key);
    }
    Ok(())
}

/// Copy a user-selected overlay image into `temp/` so WebView can preview it via `mortismedia://`
#[tauri::command]
pub fn stage_overlay_image(
    state: tauri::State<'_, AppState>,
    source_path: String,
) -> Result<StagedImageInfo, String> {
    let src = PathBuf::from(&source_path);
    if !src.exists() {
        return Err(crate::state::tr("所选图片不存在", "Selected image does not exist").into());
    }
    let ext = src
        .extension()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "png".into());
    let data_root = state.storage.read().data_root.clone();
    let (rel, _) =
        crate::storage::allocate_timestamped_rel_path(&data_root, "temp", "overlay", &ext);
    let dst = data_root.join(&rel);
    fs::copy(&src, &dst).map_err(|e| e.to_string())?;

    let (width, height) = image::image_dimensions(&dst).unwrap_or((300, 200));
    Ok(StagedImageInfo {
        rel_path: rel,
        width,
        height,
    })
}

/// Write a canvas-rendered overlay PNG (solid color block or text layer) into `temp/`
/// so FFmpeg can composite it via the exact same `overlays` pipeline.
#[tauri::command]
pub fn stage_overlay_png_base64(
    state: tauri::State<'_, AppState>,
    png_base64: String,
) -> Result<String, String> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(png_base64.trim())
        .map_err(|e| format!("{}: {e}", crate::state::tr("图片解码失败", "Failed to decode image")))?;
    let data_root = state.storage.read().data_root.clone();
    let (rel, _) =
        crate::storage::allocate_timestamped_rel_path(&data_root, "temp", "overlay", "png");
    let dst = data_root.join(&rel);
    fs::write(&dst, bytes).map_err(|e| e.to_string())?;
    Ok(rel)
}

/// Export recorded video or audio:
/// - Fast Native Save (no trim, no image overlays, native spec) -> instant `fs::rename`, 0 wait
/// - Trim / Image Overlays / Downscale / FPS change / GIF / Audio format -> FFmpeg filter_complex pipeline
#[tauri::command]
pub async fn export_recorded_media(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    request: ExportMediaRequest,
) -> Result<MediaRecord, String> {
    let data_root = state.storage.read().data_root.clone();
    let src_abs = resolve_editor_media_path(&state, &request.temp_rel_path)?;

    // Resolve all track source paths up front while we have AppState
    let mut resolved_video_tracks: Vec<(crate::models::VideoTrackClip, PathBuf)> = Vec::new();
    for vt in &request.video_tracks {
        if let Ok(p) = resolve_editor_media_path(&state, &vt.source_path) {
            resolved_video_tracks.push((vt.clone(), p));
        }
    }
    let mut resolved_audio_tracks: Vec<(crate::models::AudioTrackClip, PathBuf)> = Vec::new();
    for at in &request.audio_tracks {
        if let Ok(p) = resolve_editor_media_path(&state, &at.source_path) {
            resolved_audio_tracks.push((at.clone(), p));
        }
    }

    let is_screen = request.mode == "screen";
    let id = Uuid::new_v4().to_string();
    let ext = request.format.to_lowercase();
    let folder = if is_screen { "recordings" } else { "audio" };
    let prefix = if !is_screen {
        "audio"
    } else if ext == "gif" {
        "gif"
    } else {
        "video"
    };
    let custom_dest = request
        .dest_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let (rel_out, stem) =
        crate::storage::allocate_timestamped_rel_path(&data_root, folder, prefix, &ext);
    let abs_out = if let Some(ref dest) = custom_dest {
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        dest.clone()
    } else {
        data_root.join(&rel_out)
    };

    let effective_dur_sec = (request.trim_end_sec - request.trim_start_sec).max(0.1);
    let has_multitrack_or_audio_edits = !resolved_video_tracks.is_empty()
        || !resolved_audio_tracks.is_empty()
        || request.main_audio_muted
        || (request.main_audio_volume - 1.0).abs() > 0.01;

    let src_ext = src_abs
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let can_direct_copy = request.fast_native_save
        && request.overlays.is_empty()
        && request.main_offset_sec.abs() < 0.01
        && request.main_trim_in_sec.abs() < 0.01
        && request.main_duration_sec <= 0.01
        && !has_multitrack_or_audio_edits
        && src_ext == ext;

    if can_direct_copy {
        let _ = app.emit(
            "export-progress",
            ExportProgressEvent {
                session_id: request.session_id.clone(),
                percent: 50.0,
                stage: crate::state::tr("原生秒存移动中...", "Fast-saving native file...").into(),
            },
        );
        // Only rename transient temp/ drafts when saving into library; Save As always copies.
        if custom_dest.is_none() && request.temp_rel_path.starts_with("temp/") {
            fs::rename(&src_abs, &abs_out)
                .or_else(|_| fs::copy(&src_abs, &abs_out).map(|_| ()))
                .map_err(|e| {
                    format!("{}: {e}", crate::state::tr("保存文件失败", "Failed to save file"))
                })?;
        } else {
            let same_file = abs_out
                .canonicalize()
                .ok()
                .zip(src_abs.canonicalize().ok())
                .map(|(a, b)| a == b)
                .unwrap_or(false);
            if !same_file {
                fs::copy(&src_abs, &abs_out).map_err(|e| {
                    format!("{}: {e}", crate::state::tr("保存文件失败", "Failed to save file"))
                })?;
            }
        }
    } else {
        let app_c = app.clone();
        let root_c = data_root.clone();
        let src_c = src_abs.clone();
        let out_c = abs_out.clone();
        let req_c = request.clone();
        tokio::task::spawn_blocking(move || {
            run_ffmpeg_export(
                &app_c,
                &root_c,
                &src_c,
                &out_c,
                &req_c,
                &resolved_video_tracks,
                &resolved_audio_tracks,
            )
        })
        .await
        .map_err(|e| {
            format!("{}: {e}", crate::state::tr("转码线程异常", "Transcode task failed"))
        })??;
    }

    if let Some(dest) = custom_dest {
        let byte_size = fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
        let _ = app.emit(
            "export-progress",
            ExportProgressEvent {
                session_id: request.session_id,
                percent: 100.0,
                stage: crate::state::tr("导出完成", "Export complete").into(),
            },
        );
        return Ok(MediaRecord {
            id,
            kind: if is_screen { "recording".into() } else { "audio".into() },
            title: request
                .title
                .filter(|t| !t.trim().is_empty())
                .unwrap_or(stem),
            rel_path: dest.to_string_lossy().to_string(),
            thumb_rel_path: String::new(),
            width: request.target_width.unwrap_or(0),
            height: request.target_height.unwrap_or(0),
            fps: request.target_fps.unwrap_or(0),
            duration_ms: (effective_dur_sec * 1000.0) as u64,
            byte_size,
            transcript_text: String::new(),
            folder_id: None,
            created_at: Utc::now().timestamp_millis(),
        });
    }

    // Generate lightweight thumbnail for video recordings
    let mut thumb_rel = String::new();
    if is_screen {
        if let Some(ffmpeg) = crate::modules::asr::find_ffmpeg_binary(&data_root) {
            let (t_rel, _) = crate::storage::allocate_timestamped_rel_path(
                &data_root,
                "thumbs",
                prefix,
                "jpg",
            );
            let t_abs = data_root.join(&t_rel);
            let mut th_cmd = Command::new(ffmpeg);
            platform::configure_background_command(&mut th_cmd);
            th_cmd.arg("-y");
            if request.main_offset_sec > 0.05 && request.main_offset_sec < effective_dur_sec - 0.1 {
                let thumb_ss = (request.main_offset_sec + 0.05).min(effective_dur_sec - 0.05);
                th_cmd.args(["-ss", &format!("{:.3}", thumb_ss)]);
            }
            let _ = th_cmd
                .arg("-i")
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

    let byte_size = fs::metadata(&abs_out).map(|m| m.len()).unwrap_or(0);
    let valid_folder_id = request
        .folder_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|fid| {
            state
                .db()
                .get_media_folder(fid)
                .ok()
                .flatten()
                .map(|f| f.id)
        });

    let rec = MediaRecord {
        id,
        kind: if is_screen { "recording".into() } else { "audio".into() },
        title: request
            .title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(stem),
        rel_path: rel_out,
        thumb_rel_path: thumb_rel,
        width: request.target_width.unwrap_or(0),
        height: request.target_height.unwrap_or(0),
        fps: request.target_fps.unwrap_or(0),
        duration_ms: (effective_dur_sec * 1000.0) as u64,
        byte_size,
        transcript_text: String::new(),
        folder_id: valid_folder_id,
        created_at: Utc::now().timestamp_millis(),
    };

    state.db().insert_media_record(&rec)?;
    let _ = app.emit("media-updated", ());
    let _ = app.emit(
        "export-progress",
        ExportProgressEvent {
            session_id: request.session_id,
            percent: 100.0,
            stage: crate::state::tr("导出完成", "Export complete").into(),
        },
    );
    Ok(rec)
}

fn run_ffmpeg_export(
    app: &AppHandle,
    data_root: &Path,
    src_abs: &Path,
    abs_out: &Path,
    req: &ExportMediaRequest,
    video_tracks: &[(crate::models::VideoTrackClip, PathBuf)],
    audio_tracks: &[(crate::models::AudioTrackClip, PathBuf)],
) -> Result<(), String> {
    let ffmpeg = crate::modules::asr::find_ffmpeg_binary(data_root).ok_or_else(|| {
        crate::state::tr(
            "尚未安装 FFmpeg 扩展组件，请先前往「设置 → 可选扩展组件」按需下载 FFmpeg（用于裁剪、多轨合成、视频插入图片、降级压缩与 GIF 导出）",
            "FFmpeg extension is not installed. Please download FFmpeg in Settings → Optional Extensions (needed for trimming, multi-track mixing, image overlays, downscaling, and GIF export)",
        )
        .to_string()
    })?;

    let main_meta = probe_media_meta(data_root, src_abs);
    let main_offset = req.main_offset_sec.max(0.0);
    let main_src_dur = if main_meta.duration_ms > 0 {
        (main_meta.duration_ms as f64 / 1000.0).max(0.1)
    } else {
        (req.trim_end_sec - main_offset).max(0.1)
    };
    let main_trim_in = req.main_trim_in_sec.clamp(0.0, (main_src_dur - 0.05).max(0.0));
    let main_avail_after_in = (main_src_dur - main_trim_in).max(0.05);
    let main_clip_dur = if req.main_duration_sec > 0.01 {
        req.main_duration_sec.clamp(0.05, main_avail_after_in)
    } else {
        main_avail_after_in
    };
    let main_end = main_offset + main_clip_dur;
    let effective_dur_sec = (req.trim_end_sec - req.trim_start_sec).max(0.1);
    let main_ss = (main_trim_in + (req.trim_start_sec - main_offset).max(0.0))
        .clamp(0.0, (main_src_dur - 0.05).max(0.0));
    let main_t = (main_end.min(req.trim_end_sec) - main_offset.max(req.trim_start_sec))
        .clamp(0.05, main_avail_after_in);
    let lead_pad_sec = (main_offset - req.trim_start_sec).max(0.0);
    let trail_pad_sec = (req.trim_end_sec - main_end).max(0.0);
    let has_timeline_pad = lead_pad_sec > 0.01 || trail_pad_sec > 0.01;
    let lead_ms = (lead_pad_sec * 1000.0).round() as u64;

    let mut cmd = Command::new(&ffmpeg);
    platform::configure_background_command(&mut cmd);
    cmd.arg("-y");

    // Input 0: source master clipped to overlap with [trim_start_sec, trim_end_sec]
    if main_ss > 0.01 {
        cmd.args(["-ss", &format!("{:.3}", main_ss)]);
    }
    cmd.arg("-i").arg(src_abs);
    if main_t > 0.05 && (main_ss > 0.01 || main_t < main_src_dur - 0.05) {
        cmd.args(["-t", &format!("{:.3}", main_t)]);
    }
    let mut next_input_idx: usize = 1;

    if req.mode == "audio" {
        let mut audio_inputs: Vec<(usize, &crate::models::AudioTrackClip)> = Vec::new();
        for (at, abs_p) in audio_tracks {
            if at.muted || !abs_p.is_file() {
                continue;
            }
            let clip_dur = (at.end_sec - at.start_sec).max(0.1);
            if at.trim_in_sec > 0.01 {
                cmd.args(["-ss", &format!("{:.3}", at.trim_in_sec)]);
            }
            cmd.arg("-i").arg(abs_p);
            cmd.args(["-t", &format!("{:.3}", clip_dur)]);
            audio_inputs.push((next_input_idx, at));
            next_input_idx += 1;
        }

        let mut filters: Vec<String> = Vec::new();
        let mut mix_labels: Vec<String> = Vec::new();

        if !req.main_audio_muted && main_meta.has_audio {
            let vol = req.main_audio_volume.clamp(0.0, 3.0);
            let mut chain = format!("[0:a]asetpts=PTS-STARTPTS,volume={vol:.2}");
            if lead_ms > 0 {
                chain.push_str(&format!(",adelay={lead_ms}:all=1"));
            }
            if trail_pad_sec > 0.01 {
                chain.push_str(&format!(",apad=pad_dur={trail_pad_sec:.3}"));
            }
            chain.push_str("[amain]");
            filters.push(chain);
            mix_labels.push("[amain]".into());
        }

        for (i, (in_idx, at)) in audio_inputs.iter().enumerate() {
            let vol = at.volume.clamp(0.0, 3.0);
            let rel_ms = ((at.start_sec - req.trim_start_sec).max(0.0) * 1000.0).round() as u64;
            let lbl = format!("aat_{i}");
            if rel_ms > 0 {
                filters.push(format!(
                    "[{in_idx}:a]asetpts=PTS-STARTPTS,volume={vol:.2},adelay={rel_ms}:all=1[{lbl}]"
                ));
            } else {
                filters.push(format!(
                    "[{in_idx}:a]asetpts=PTS-STARTPTS,volume={vol:.2}[{lbl}]"
                ));
            }
            mix_labels.push(format!("[{lbl}]"));
        }

        if mix_labels.is_empty() {
            return Err(crate::state::tr(
                "所有音轨均已静音，无法导出音频",
                "All audio tracks are muted; cannot export audio",
            )
            .into());
        }

        let out_audio_label = if mix_labels.len() == 1 {
            mix_labels[0].clone()
        } else {
            filters.push(format!(
                "{}amix=inputs={}:duration=longest:dropout_transition=0:normalize=0[aout]",
                mix_labels.join(""),
                mix_labels.len()
            ));
            "[aout]".into()
        };

        cmd.args(["-filter_complex", &filters.join(";")]);
        cmd.args(["-map", &out_audio_label]);
        cmd.args(["-t", &format!("{:.3}", effective_dur_sec)]);

        match req.format.as_str() {
            "wav" => {
                cmd.args(["-c:a", "pcm_s16le"]);
            }
            "mp3" => {
                let br = match req.quality.as_str() {
                    "high" => "192k",
                    "medium" => "128k",
                    _ => "96k",
                };
                cmd.args(["-c:a", "libmp3lame", "-b:a", br]);
            }
            _ => {
                let br = match req.quality.as_str() {
                    "high" => "192k",
                    "medium" => "128k",
                    _ => "96k",
                };
                cmd.args(["-c:a", "aac", "-b:a", br]);
            }
        }
    } else {
        // 1. Attach image overlays
        let mut valid_overlays: Vec<(usize, &crate::models::VideoImageOverlay)> = Vec::new();
        for ov in &req.overlays {
            let img_abs = if Path::new(&ov.image_path).is_absolute() {
                PathBuf::from(&ov.image_path)
            } else {
                data_root.join(&ov.image_path)
            };
            if img_abs.exists() {
                cmd.arg("-i").arg(&img_abs);
                valid_overlays.push((next_input_idx, ov));
                next_input_idx += 1;
            }
        }

        // 2. Attach additional video tracks
        let mut valid_vtracks: Vec<(usize, &crate::models::VideoTrackClip, bool)> = Vec::new();
        for (vt, abs_p) in video_tracks {
            if !abs_p.is_file() {
                continue;
            }
            let clip_dur = (vt.end_sec - vt.start_sec).max(0.1);
            if vt.trim_in_sec > 0.01 {
                cmd.args(["-ss", &format!("{:.3}", vt.trim_in_sec)]);
            }
            cmd.arg("-i").arg(abs_p);
            cmd.args(["-t", &format!("{:.3}", clip_dur)]);
            let vt_has_audio = if !vt.muted && !vt.audio_detached && vt.has_audio {
                probe_media_meta(data_root, abs_p).has_audio
            } else {
                false
            };
            valid_vtracks.push((next_input_idx, vt, vt_has_audio));
            next_input_idx += 1;
        }

        // 3. Attach additional audio tracks (including detached audio tracks)
        let mut valid_atracks: Vec<(usize, &crate::models::AudioTrackClip)> = Vec::new();
        if req.format != "gif" {
            for (at, abs_p) in audio_tracks {
                if at.muted || !abs_p.is_file() {
                    continue;
                }
                if !probe_media_meta(data_root, abs_p).has_audio {
                    continue;
                }
                let clip_dur = (at.end_sec - at.start_sec).max(0.1);
                if at.trim_in_sec > 0.01 {
                    cmd.args(["-ss", &format!("{:.3}", at.trim_in_sec)]);
                }
                cmd.arg("-i").arg(abs_p);
                cmd.args(["-t", &format!("{:.3}", clip_dur)]);
                valid_atracks.push((next_input_idx, at));
                next_input_idx += 1;
            }
        }

        // Build video filter_complex: base scale/fps -> video tracks -> image overlays -> (optional GIF palette)
        let mut filters: Vec<String> = Vec::new();
        let mut base_chain = Vec::new();
        if let (Some(w), Some(h)) = (req.target_width, req.target_height) {
            if w > 0 && h > 0 {
                let even_w = (w / 2) * 2;
                let even_h = (h / 2) * 2;
                base_chain.push(format!("scale={even_w}:{even_h}:flags=lanczos"));
            }
        }
        if let Some(fps) = req.target_fps {
            if fps > 0 {
                base_chain.push(format!("fps={fps}"));
            }
        }
        if has_timeline_pad {
            base_chain.push(format!(
                "tpad=start_duration={lead_pad_sec:.3}:start_mode=add:color=black:stop_duration={trail_pad_sec:.3}:stop_mode=add,setpts=PTS-STARTPTS"
            ));
        }
        if base_chain.is_empty() {
            base_chain.push("null".into());
        }

        let mut current_label = "v0".to_string();
        filters.push(format!("[0:v]{}[{current_label}]", base_chain.join(",")));

        let out_w = req.target_width.unwrap_or(1920) as f64;
        let out_h = req.target_height.unwrap_or(1080) as f64;

        // Composite additional video tracks
        for (idx, (input_idx, vt, _)) in valid_vtracks.iter().enumerate() {
            let vw = (((vt.w_ratio * out_w).round() as i32) / 2 * 2).max(2);
            let vh = (((vt.h_ratio * out_h).round() as i32) / 2 * 2).max(2);
            let vx = (vt.x_ratio * out_w).round() as i32;
            let vy = (vt.y_ratio * out_h).round() as i32;
            let rel_start = (vt.start_sec - req.trim_start_sec).max(0.0);
            let rel_end = (vt.end_sec - req.trim_start_sec).max(rel_start + 0.05);
            let alpha = vt.opacity.clamp(0.05, 1.0);

            let clip_label = format!("vt_{idx}");
            let next_label = format!("v_vt_{idx}");
            filters.push(format!(
                "[{input_idx}:v]scale={vw}:{vh},format=rgba,colorchannelmixer=aa={alpha:.2},setpts=PTS-STARTPTS+{rel_start:.3}/TB[{clip_label}]"
            ));
            filters.push(format!(
                "[{current_label}][{clip_label}]overlay=x={vx}:y={vy}:eof_action=pass:enable='between(t,{rel_start:.3},{rel_end:.3})'[{next_label}]"
            ));
            current_label = next_label;
        }

        // Composite image overlays on top
        for (idx, (input_idx, ov)) in valid_overlays.iter().enumerate() {
            let ov_w = ((ov.w_ratio * out_w).round() as i32).max(2);
            let ov_h = ((ov.h_ratio * out_h).round() as i32).max(2);
            let ov_x = (ov.x_ratio * out_w).round() as i32;
            let ov_y = (ov.y_ratio * out_h).round() as i32;

            let rel_start = (ov.start_sec - req.trim_start_sec).max(0.0);
            let rel_end = (ov.end_sec - req.trim_start_sec).max(rel_start + 0.05);
            let alpha = ov.opacity.clamp(0.05, 1.0);

            let scaled_label = format!("ov_{idx}");
            let next_label = format!("v_ov_{idx}");

            filters.push(format!(
                "[{input_idx}:v]scale={ov_w}:{ov_h},format=rgba,colorchannelmixer=aa={alpha:.2}[{scaled_label}]"
            ));
            filters.push(format!(
                "[{current_label}][{scaled_label}]overlay=x={ov_x}:y={ov_y}:enable='between(t,{rel_start:.3},{rel_end:.3})'[{next_label}]"
            ));
            current_label = next_label;
        }

        if req.format == "gif" {
            filters.push(format!(
                "[{current_label}]split[s0][s1];[s0]palettegen=stats_mode=diff[p];[s1][p]paletteuse=dither=bayer:bayer_scale=3[vout]"
            ));
            cmd.args(["-filter_complex", &filters.join(";")]);
            cmd.args(["-map", "[vout]", "-t", &format!("{:.3}", effective_dur_sec), "-loop", "0"]);
        } else {
            // Build multi-track audio mix graph
            let mut audio_mix_labels: Vec<String> = Vec::new();
            if !req.main_audio_muted && main_meta.has_audio {
                let vol = req.main_audio_volume.clamp(0.0, 3.0);
                let mut chain = format!("[0:a]asetpts=PTS-STARTPTS,volume={vol:.2}");
                if lead_ms > 0 {
                    chain.push_str(&format!(",adelay={lead_ms}:all=1"));
                }
                if trail_pad_sec > 0.01 {
                    chain.push_str(&format!(",apad=pad_dur={trail_pad_sec:.3}"));
                }
                chain.push_str("[amain]");
                filters.push(chain);
                audio_mix_labels.push("[amain]".into());
            }
            for (idx, (input_idx, vt, vt_has_audio)) in valid_vtracks.iter().enumerate() {
                if !vt_has_audio {
                    continue;
                }
                let vol = vt.volume.clamp(0.0, 3.0);
                let rel_ms = ((vt.start_sec - req.trim_start_sec).max(0.0) * 1000.0).round() as u64;
                let lbl = format!("avt_{idx}");
                if rel_ms > 0 {
                    filters.push(format!(
                        "[{input_idx}:a]asetpts=PTS-STARTPTS,volume={vol:.2},adelay={rel_ms}:all=1[{lbl}]"
                    ));
                } else {
                    filters.push(format!(
                        "[{input_idx}:a]asetpts=PTS-STARTPTS,volume={vol:.2}[{lbl}]"
                    ));
                }
                audio_mix_labels.push(format!("[{lbl}]"));
            }
            for (idx, (input_idx, at)) in valid_atracks.iter().enumerate() {
                let vol = at.volume.clamp(0.0, 3.0);
                let rel_ms = ((at.start_sec - req.trim_start_sec).max(0.0) * 1000.0).round() as u64;
                let lbl = format!("aat_{idx}");
                if rel_ms > 0 {
                    filters.push(format!(
                        "[{input_idx}:a]asetpts=PTS-STARTPTS,volume={vol:.2},adelay={rel_ms}:all=1[{lbl}]"
                    ));
                } else {
                    filters.push(format!(
                        "[{input_idx}:a]asetpts=PTS-STARTPTS,volume={vol:.2}[{lbl}]"
                    ));
                }
                audio_mix_labels.push(format!("[{lbl}]"));
            }

            let final_audio_map: Option<String> = if audio_mix_labels.is_empty() {
                None
            } else if audio_mix_labels.len() == 1 {
                Some(audio_mix_labels[0].clone())
            } else {
                filters.push(format!(
                    "{}amix=inputs={}:duration=longest:dropout_transition=0:normalize=0[aout]",
                    audio_mix_labels.join(""),
                    audio_mix_labels.len()
                ));
                Some("[aout]".into())
            };

            let crf = match req.quality.as_str() {
                "high" => "19",
                "medium" => "24",
                _ => "29",
            };
            cmd.args(["-filter_complex", &filters.join(";")]);
            cmd.args(["-map", &format!("[{current_label}]")]);
            if let Some(amap) = final_audio_map {
                cmd.args(["-map", &amap, "-c:a", "aac", "-b:a", "128k"]);
            } else {
                cmd.arg("-an");
            }
            cmd.args([
                "-t",
                &format!("{:.3}", effective_dur_sec),
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                crf,
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ]);
        }
    }

    cmd.args(["-progress", "pipe:2", "-nostats"]).arg(abs_out);
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{}: {e}", crate::state::tr("启动 FFmpeg 转码进程失败", "Failed to launch FFmpeg transcode process")))?;

    let total_us = (req.trim_end_sec - req.trim_start_sec).max(0.1) * 1_000_000.0;
    if let Some(stderr) = child.stderr.take() {
        let reader = BufReader::new(stderr);
        for line in reader.lines().map_while(Result::ok) {
            if let Some(val) = line.strip_prefix("out_time_us=") {
                if let Ok(us) = val.trim().parse::<f64>() {
                    let pct = ((us / total_us) * 98.0).clamp(0.0, 99.0) as f32;
                    let _ = app.emit(
                        "export-progress",
                        ExportProgressEvent {
                            session_id: req.session_id.clone(),
                            percent: pct,
                            stage: crate::state::tr("正在渲染导出...", "Rendering export...").into(),
                        },
                    );
                }
            }
        }
    }

    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(crate::state::tr(
            "FFmpeg 导出失败，请检查源文件与导出参数",
            "FFmpeg export failed; please check the source file and export settings",
        )
        .into());
    }
    Ok(())
}

#[tauri::command]
pub fn finish_recording_editor(
    state: tauri::State<'_, AppState>,
    session_id: String,
    temp_rel_path: String,
    extra_temp_paths: Option<Vec<String>>,
) -> Result<(), String> {
    state.recording_drafts.lock().remove(&session_id);
    let storage = state.storage.read();
    if !temp_rel_path.is_empty() && temp_rel_path.starts_with("temp/") {
        storage.delete_rel_file(&temp_rel_path);
    }
    if let Some(extras) = extra_temp_paths {
        for rel in extras {
            if !rel.is_empty() && rel.starts_with("temp/") {
                storage.delete_rel_file(&rel);
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub fn list_media_records(
    state: tauri::State<'_, AppState>,
    kind: String,
    query: String,
) -> Result<Vec<MediaRecord>, String> {
    let db = state.db();
    let rows = db.list_media_records(&kind, &query)?;
    let storage = state.storage.read();
    let mut alive = Vec::with_capacity(rows.len());
    for rec in rows {
        let abs = storage.data_root.join(&rec.rel_path);
        if abs.is_file() {
            alive.push(rec);
        } else {
            // File was removed externally from disk: purge stale DB index and orphan thumbnail
            if let Ok(files) = db.delete_media_record(&rec.id) {
                for f in files {
                    storage.delete_rel_file(&f);
                }
            }
        }
    }
    Ok(alive)
}

#[tauri::command]
pub fn delete_media_record(state: tauri::State<'_, AppState>, id: String) -> Result<(), String> {
    let files = state.db().delete_media_record(&id)?;
    let storage = state.storage.read();
    for f in files {
        storage.delete_rel_file(&f);
    }
    Ok(())
}

#[tauri::command]
pub fn rename_media_record(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
    title: String,
) -> Result<MediaRecord, String> {
    let rec = state.db().rename_media_record(&id, &title)?;
    let _ = app.emit("media-updated", ());
    Ok(rec)
}

#[tauri::command]
pub fn list_media_folders(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<crate::models::MediaFolder>, String> {
    state.db().list_media_folders()
}

#[tauri::command]
pub fn create_media_folder(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    name: String,
) -> Result<crate::models::MediaFolder, String> {
    let folder = state.db().create_media_folder(&name)?;
    let _ = app.emit("media-updated", ());
    Ok(folder)
}

#[tauri::command]
pub fn rename_media_folder(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
    name: String,
) -> Result<crate::models::MediaFolder, String> {
    let folder = state.db().rename_media_folder(&id, &name)?;
    let _ = app.emit("media-updated", ());
    Ok(folder)
}

#[tauri::command]
pub fn toggle_pin_media_folder(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<crate::models::MediaFolder, String> {
    let folder = state.db().toggle_pin_media_folder(&id)?;
    let _ = app.emit("media-updated", ());
    Ok(folder)
}

#[tauri::command]
pub fn reorder_media_folders(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    ordered_ids: Vec<String>,
) -> Result<Vec<crate::models::MediaFolder>, String> {
    let folders = state.db().reorder_media_folders(&ordered_ids)?;
    let _ = app.emit("media-updated", ());
    Ok(folders)
}

#[tauri::command]
pub fn delete_media_folder(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<usize, String> {
    let moved = state.db().delete_media_folder(&id)?;
    let _ = app.emit("media-updated", ());
    Ok(moved)
}

#[tauri::command]
pub fn move_media_records_to_folder(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    ids: Vec<String>,
    folder_id: Option<String>,
) -> Result<usize, String> {
    let updated = state
        .db()
        .move_media_records_to_folder(&ids, folder_id.as_deref())?;
    let _ = app.emit("media-updated", ());
    Ok(updated)
}

fn resolve_preset_dimensions(native_w: u32, native_h: u32, preset: &str) -> (u32, u32) {
    let target_h = match preset {
        "4k" => 2160,
        "2k" => 1440,
        "1080p" => 1080,
        "720p" => 720,
        "480p" => 480,
        "360p" => 360,
        _ => return ((native_w / 2) * 2, (native_h / 2) * 2),
    };
    if target_h >= native_h {
        return ((native_w / 2) * 2, (native_h / 2) * 2);
    }
    let ratio = target_h as f64 / native_h as f64;
    let w = ((native_w as f64 * ratio).round() as u32 / 2) * 2;
    let h = (target_h / 2) * 2;
    (w.max(2), h.max(2))
}
