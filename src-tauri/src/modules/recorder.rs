use crate::models::{
    AudioDeviceInfo, DisplayInfo, ExportMediaRequest, ExportProgressEvent, MediaRecord,
    RecordingDraft, RecordingRegion, RecordingState, StagedImageInfo, StartRecordingRequest,
};
use crate::platform;
use crate::state::AppState;
use chrono::Utc;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::io::{BufRead, BufReader};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use uuid::Uuid;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn hide_console(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

const REGION_FRAME_LABEL: &str = "region-frame";

pub fn open_region_frame_window(
    app: &AppHandle,
    region: &RecordingRegion,
    scale_factor: f64,
) -> Result<(), String> {
    close_region_frame_window(app);
    let sf = scale_factor.max(1.0);
    // Place the ultra-thin 1.5px highlight border 2px OUTSIDE the captured area
    let pad = 2.0;
    let fx = (region.x as f64 / sf) - pad;
    let fy = (region.y as f64 / sf) - pad;
    let fw = (region.width as f64 / sf) + pad * 2.0;
    let fh = (region.height as f64 / sf) + pad * 2.0;

    let win = WebviewWindowBuilder::new(
        app,
        REGION_FRAME_LABEL,
        WebviewUrl::App("index.html?window=region-frame".into()),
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

/// If the floating recorder bar overlaps the custom recording region, automatically move it
/// just outside the captured rectangle (keeping it within the target display bounds).
fn relocate_recorder_bar_outside_region(
    app: &AppHandle,
    reg: &RecordingRegion,
    disp: &DisplayInfo,
) {
    let Some(win) = app.get_webview_window("recorder-bar") else {
        return;
    };
    let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) else {
        return;
    };

    let bw = size.width as i32;
    let bh = size.height as i32;
    let bx = pos.x;
    let by = pos.y;

    let rx1 = reg.x;
    let ry1 = reg.y;
    let rx2 = reg.x + reg.width as i32;
    let ry2 = reg.y + reg.height as i32;

    let pad = 12;
    let overlaps = |x: i32, y: i32| -> bool {
        x < rx2 + pad && (x + bw) > rx1 - pad && y < ry2 + pad && (y + bh) > ry1 - pad
    };

    if !overlaps(bx, by) {
        return;
    }

    let dx1 = disp.x + 8;
    let dy1 = disp.y + 8;
    let dx2 = disp.x + disp.width as i32 - 8;
    let dy2 = disp.y + disp.height as i32 - 48; // leave room for taskbar

    let clamp_x = |x: i32| x.clamp(dx1, (dx2 - bw).max(dx1));
    let clamp_y = |y: i32| y.clamp(dy1, (dy2 - bh).max(dy1));

    let center_x = clamp_x(rx1 + (reg.width as i32 - bw) / 2);
    let align_y = clamp_y(ry1);

    let candidates = [
        (center_x, ry2 + pad + 4),       // Below region
        (center_x, ry1 - bh - pad - 4),  // Above region
        (rx2 + pad + 4, align_y),        // Right of region
        (rx1 - bw - pad - 4, align_y),   // Left of region
    ];

    let chosen = candidates
        .into_iter()
        .find(|&(cx, cy)| {
            cx >= dx1 && (cx + bw) <= dx2 && cy >= dy1 && (cy + bh) <= dy2 && !overlaps(cx, cy)
        })
        .unwrap_or(((dx2 - bw).max(dx1), (dy2 - bh).max(dy1)));

    let _ = win.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(
        chosen.0, chosen.1,
    )));
}

pub fn open_recorder_bar_window(app: &AppHandle, mode: &str) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window("recorder-bar") {
        let _ = existing.show();
        let _ = existing.set_focus();
        let _ = existing.emit("recorder-bar-shown", mode);
        return Ok(());
    }
    let url = format!("index.html?window=recorder-bar&mode={mode}");
    let win = WebviewWindowBuilder::new(app, "recorder-bar", WebviewUrl::App(url.into()))
        .title("MortisBox Recorder")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .resizable(false)
        .browser_accelerator_keys(false)
        .zoom_hotkeys_enabled(false)
        .devtools(false)
        .inner_size(378.0, 408.0)
        .center()
        .build()
        .map_err(|e| e.to_string())?;

    // Exclude floating recorder bar from screen capture on both Windows & macOS
    platform::exclude_window_from_capture(&win);
    let _ = win.set_focus();
    Ok(())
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

    if is_screen {
        if let Some(ref reg) = request.region {
            let _ = open_region_frame_window(&app, reg, target_display.scale_factor);
            relocate_recorder_bar_outside_region(&app, reg, &target_display);
        }
    }

    let initial_state = RecordingState {
        active: true,
        paused: false,
        mode: Some(request.mode.clone()),
        session_id: Some(session_id.clone()),
        elapsed_ms: 0,
        rms_level: 0.0,
        width,
        height,
        fps,
    };

    *state.active_recorder.lock() = Some(handle);
    *state.recording_state.lock() = initial_state.clone();
    let _ = app.emit("recording-state", &initial_state);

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
        *state.recording_state.lock() = idle.clone();
        let _ = app.emit("recording-state", &idle);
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
    let src_abs = state.storage.read().resolve_media_path(&request.temp_rel_path)?;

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
    let (rel_out, stem) =
        crate::storage::allocate_timestamped_rel_path(&data_root, folder, prefix, &ext);
    let abs_out = data_root.join(&rel_out);

    let effective_dur_sec = (request.trim_end_sec - request.trim_start_sec).max(0.1);

    if request.fast_native_save && request.overlays.is_empty() {
        let _ = app.emit(
            "export-progress",
            ExportProgressEvent {
                session_id: request.session_id.clone(),
                percent: 50.0,
                stage: crate::state::tr("原生秒存移动中...", "Fast-saving native file...").into(),
            },
        );
        // If audio master is WAV and user asked for fast native m4a, only fast-move when extensions match
        let src_ext = src_abs
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if src_ext == ext {
            fs::rename(&src_abs, &abs_out)
                .or_else(|_| fs::copy(&src_abs, &abs_out).map(|_| ()))
                .map_err(|e| format!("{}: {e}", crate::state::tr("保存文件失败", "Failed to save file")))?;
        } else {
            let app_c = app.clone();
            let root_c = data_root.clone();
            let src_c = src_abs.clone();
            let out_c = abs_out.clone();
            let req_c = request.clone();
            tokio::task::spawn_blocking(move || {
                run_ffmpeg_export(&app_c, &root_c, &src_c, &out_c, &req_c)
            })
            .await
            .map_err(|e| format!("{}: {e}", crate::state::tr("转码线程异常", "Transcode task failed")))??;
        }
    } else {
        let app_c = app.clone();
        let root_c = data_root.clone();
        let src_c = src_abs.clone();
        let out_c = abs_out.clone();
        let req_c = request.clone();
        tokio::task::spawn_blocking(move || {
            run_ffmpeg_export(&app_c, &root_c, &src_c, &out_c, &req_c)
        })
        .await
        .map_err(|e| format!("{}: {e}", crate::state::tr("转码线程异常", "Transcode task failed")))??;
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
            hide_console(&mut th_cmd);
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

    let byte_size = fs::metadata(&abs_out).map(|m| m.len()).unwrap_or(0);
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
) -> Result<(), String> {
    let ffmpeg = crate::modules::asr::find_ffmpeg_binary(data_root).ok_or_else(|| {
        crate::state::tr(
            "尚未安装 FFmpeg 扩展组件，请先前往「设置 → 可选扩展组件」按需下载 FFmpeg（用于裁剪、视频插入图片、降级压缩与 GIF 导出）",
            "FFmpeg extension is not installed. Please download FFmpeg in Settings → Optional Extensions (needed for trimming, image overlays, downscaling, and GIF export)",
        )
        .to_string()
    })?;

    let mut cmd = Command::new(&ffmpeg);
    hide_console(&mut cmd);
    cmd.arg("-y");

    // Input 0: source master with precise `-ss <start> -i <src> -t <duration>` so output timestamps always begin at t = 0
    if req.trim_start_sec > 0.01 {
        cmd.args(["-ss", &format!("{:.3}", req.trim_start_sec)]);
    }
    cmd.arg("-i").arg(src_abs);
    if req.trim_end_sec > req.trim_start_sec + 0.05 {
        let dur = (req.trim_end_sec - req.trim_start_sec).max(0.1);
        cmd.args(["-t", &format!("{:.3}", dur)]);
    }

    if req.mode == "audio" {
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
        // Attach each overlay image as additional FFmpeg input (-i img_k)
        let mut valid_overlays = Vec::new();
        for ov in &req.overlays {
            let img_abs = if Path::new(&ov.image_path).is_absolute() {
                PathBuf::from(&ov.image_path)
            } else {
                data_root.join(&ov.image_path)
            };
            if img_abs.exists() {
                cmd.arg("-i").arg(&img_abs);
                valid_overlays.push(ov);
            }
        }

        // Build filter_complex: scale -> fps -> timed image overlays -> (optional GIF palette)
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
        if base_chain.is_empty() {
            base_chain.push("null".into());
        }

        let mut current_label = "v0".to_string();
        filters.push(format!("[0:v]{}[{current_label}]", base_chain.join(",")));

        let out_w = req.target_width.unwrap_or(1920) as f64;
        let out_h = req.target_height.unwrap_or(1080) as f64;

        for (idx, ov) in valid_overlays.iter().enumerate() {
            let input_idx = idx + 1;
            let ov_w = ((ov.w_ratio * out_w).round() as i32).max(2);
            let ov_h = ((ov.h_ratio * out_h).round() as i32).max(2);
            let ov_x = (ov.x_ratio * out_w).round() as i32;
            let ov_y = (ov.y_ratio * out_h).round() as i32;

            // Align overlay timestamps relative to trimmed video start
            let rel_start = (ov.start_sec - req.trim_start_sec).max(0.0);
            let rel_end = (ov.end_sec - req.trim_start_sec).max(rel_start + 0.05);
            let alpha = ov.opacity.clamp(0.05, 1.0);

            let scaled_label = format!("ov_{idx}");
            let next_label = format!("v{}", idx + 1);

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
            cmd.args(["-map", "[vout]", "-loop", "0"]);
        } else {
            let crf = match req.quality.as_str() {
                "high" => "19",
                "medium" => "24",
                _ => "29",
            };
            cmd.args(["-filter_complex", &filters.join(";")]);
            cmd.args(["-map", &format!("[{current_label}]"), "-map", "0:a?"]);
            cmd.args([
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
                "-c:a",
                "aac",
                "-b:a",
                "128k",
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
