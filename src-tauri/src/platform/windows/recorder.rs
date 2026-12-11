use crate::models::{DisplayInfo, StartRecordingRequest};
use crate::platform::{configure_background_command, ActiveRecorderHandle, StoppedRecording};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use hound::{SampleFormat, WavSpec, WavWriter};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
static PROBED_ENCODER: Mutex<Option<(PathBuf, &'static str)>> = Mutex::new(None);
static SUPPORTS_DDAGRAB: Mutex<Option<(PathBuf, bool)>> = Mutex::new(None);

type LaunchedFfmpegProcess = (Child, Arc<Mutex<VecDeque<String>>>);

/// Audio-only Windows recorder using CPAL (WASAPI microphone + WASAPI loopback system audio)
/// writing a real-time wall-clock-paced PCM WAV master to `temp/` with silence padding during
/// WASAPI loopback idle periods, channel/rate unification, live RMS metering, and pause/resume.
struct WindowsAudioRecorder {
    output_path: PathBuf,
    paused: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    rms_bits: Arc<AtomicU32>,
    primary_buf: Arc<Mutex<VecDeque<f32>>>,
    secondary_buf: Arc<Mutex<VecDeque<f32>>>,
    started_at: Instant,
    paused_accum: Duration,
    pause_mark: Option<Instant>,
    _streams: Vec<cpal::Stream>,
    mixer_thread: Option<std::thread::JoinHandle<()>>,
}

// `cpal::Stream` on Windows WASAPI is thread-confined in type signature; only owned inside Mutex and dropped on stop.
unsafe impl Send for WindowsAudioRecorder {}
unsafe impl Sync for WindowsAudioRecorder {}

impl WindowsAudioRecorder {
    fn shutdown_streams_and_mixer(&mut self) {
        self.paused.store(true, Ordering::SeqCst);
        self.stop_flag.store(true, Ordering::SeqCst);
        self._streams.clear();
        if let Some(handle) = self.mixer_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for WindowsAudioRecorder {
    fn drop(&mut self) {
        self.shutdown_streams_and_mixer();
    }
}

impl ActiveRecorderHandle for WindowsAudioRecorder {
    fn pause(&mut self) -> Result<(), String> {
        self.paused.store(true, Ordering::SeqCst);
        self.rms_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        if self.pause_mark.is_none() {
            self.pause_mark = Some(Instant::now());
        }
        Ok(())
    }

    fn resume(&mut self) -> Result<(), String> {
        self.primary_buf.lock().clear();
        self.secondary_buf.lock().clear();
        self.paused.store(false, Ordering::SeqCst);
        if let Some(pm) = self.pause_mark.take() {
            self.paused_accum += pm.elapsed();
        }
        Ok(())
    }

    fn current_rms(&self) -> f32 {
        f32::from_bits(self.rms_bits.load(Ordering::Relaxed))
    }

    fn stop(mut self: Box<Self>) -> Result<StoppedRecording, String> {
        if let Some(pm) = self.pause_mark.take() {
            self.paused_accum += pm.elapsed();
        }
        self.shutdown_streams_and_mixer();
        let elapsed = self
            .started_at
            .elapsed()
            .saturating_sub(self.paused_accum)
            .as_millis() as u64;
        Ok(StoppedRecording {
            output_path: self.output_path.clone(),
            duration_ms: elapsed,
            width: 0,
            height: 0,
            fps: 0,
            has_audio: true,
        })
    }
}

/// Locked video capture/encoding parameters so resumed segments share identical codec headers
/// and can be joined seamlessly via FFmpeg concat demuxer (`-c copy`).
#[derive(Clone)]
struct ScreenCaptureSpec {
    use_ddagrab: bool,
    encoder: &'static str,
    display: DisplayInfo,
    cap_x: i32,
    cap_y: i32,
    cap_w: u32,
    cap_h: u32,
    width: u32,
    height: u32,
    fps: u32,
}

/// High-FPS Windows screen recorder writing H.264+AAC MP4 master into `temp/`
/// (auto-selects DXGI `ddagrab` with `gdigrab` fallback, and GPU hardware encoder NVENC/AMF/QSV when available).
/// Supports true pause/resume via segmented capture and lossless `-c copy` concatenation on stop.
struct WindowsScreenRecorder {
    output_path: PathBuf,
    current_segment: Option<PathBuf>,
    segments: Vec<PathBuf>,
    next_segment_idx: usize,
    spec: ScreenCaptureSpec,
    child: Option<Child>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    audio_companion: Option<Box<WindowsAudioRecorder>>,
    audio_temp_path: Option<PathBuf>,
    ffmpeg_path: PathBuf,
    paused: Arc<AtomicBool>,
    rms_bits: Arc<AtomicU32>,
    started_at: Instant,
    paused_accum: Duration,
    pause_mark: Option<Instant>,
    width: u32,
    height: u32,
    fps: u32,
    has_audio: bool,
}

unsafe impl Send for WindowsScreenRecorder {}
unsafe impl Sync for WindowsScreenRecorder {}

impl WindowsScreenRecorder {
    fn segment_path(&self, idx: usize) -> PathBuf {
        self.output_path.with_extension(format!("part{idx}.mp4"))
    }

    /// Signal FFmpeg stdin with `q\n` immediately so frame capture stops right in sync with audio pause.
    fn send_quit_to_child(&mut self) {
        if let Some(child) = self.child.as_mut() {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(b"q\n");
                let _ = stdin.flush();
            }
        }
    }

    /// Gracefully finalize the active FFmpeg segment process and collect its file if valid.
    fn finalize_active_segment(&mut self, timeout: Duration) -> (bool, u64) {
        let mut video_ok = true;
        if let Some(mut child) = self.child.take() {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(b"q\n");
                let _ = stdin.flush();
            }
            video_ok = wait_child_bounded(&mut child, timeout);
        }
        let Some(seg_path) = self.current_segment.take() else {
            return (video_ok, 0);
        };
        let seg_size = std::fs::metadata(&seg_path).map(|m| m.len()).unwrap_or(0);
        if seg_size >= 1024 {
            self.segments.push(seg_path);
        } else {
            let _ = std::fs::remove_file(&seg_path);
        }
        (video_ok, seg_size)
    }

    fn cleanup_segment_files(&mut self) {
        if let Some(cur) = self.current_segment.take() {
            if cur != self.output_path {
                let _ = std::fs::remove_file(&cur);
            }
        }
        for seg in self.segments.drain(..) {
            if seg != self.output_path {
                let _ = std::fs::remove_file(&seg);
            }
        }
    }
}

impl ActiveRecorderHandle for WindowsScreenRecorder {
    fn pause(&mut self) -> Result<(), String> {
        if self.paused.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.paused.store(true, Ordering::SeqCst);
        if self.pause_mark.is_none() {
            self.pause_mark = Some(Instant::now());
        }
        // Signal FFmpeg to stop grabbing AND pause companion WASAPI audio simultaneously
        self.send_quit_to_child();
        if let Some(aud) = self.audio_companion.as_mut() {
            let _ = aud.pause();
        }
        self.finalize_active_segment(Duration::from_secs(15));
        // Move initial segment out of `output_path` so `output_path` stays free for final concat
        let part0 = self.segment_path(0);
        if let Some(first) = self.segments.first_mut() {
            if *first == self.output_path && std::fs::rename(&*first, &part0).is_ok() {
                *first = part0;
                if self.next_segment_idx == 0 {
                    self.next_segment_idx = 1;
                }
            }
        }
        Ok(())
    }

    fn resume(&mut self) -> Result<(), String> {
        if !self.paused.load(Ordering::SeqCst) {
            return Ok(());
        }
        let idx = self.next_segment_idx.max(self.segments.len());
        let next_path = self.segment_path(idx);
        let _ = std::fs::remove_file(&next_path);

        let audio_paused_flag = self.audio_companion.as_ref().map(|a| a.paused.clone());
        let audio_primary_buf = self.audio_companion.as_ref().map(|a| a.primary_buf.clone());
        let audio_secondary_buf = self
            .audio_companion
            .as_ref()
            .map(|a| a.secondary_buf.clone());
        let on_spawn = || {
            if let Some(ref p) = audio_primary_buf {
                p.lock().clear();
            }
            if let Some(ref s) = audio_secondary_buf {
                s.lock().clear();
            }
            if let Some(ref flag) = audio_paused_flag {
                flag.store(false, Ordering::SeqCst);
            }
        };

        let spawned = spawn_win_screen_ffmpeg(
            &self.ffmpeg_path,
            self.spec.use_ddagrab,
            self.spec.encoder,
            &self.spec.display,
            self.spec.cap_x,
            self.spec.cap_y,
            self.spec.cap_w,
            self.spec.cap_h,
            self.spec.width,
            self.spec.height,
            self.spec.fps,
            &next_path,
            80,
            Some(&on_spawn),
        );

        let (child, stderr_tail) = match spawned {
            Ok(pair) => pair,
            Err(err) => {
                if let Some(aud) = self.audio_companion.as_mut() {
                    let _ = aud.pause();
                }
                return Err(err);
            }
        };

        self.next_segment_idx = idx + 1;
        self.current_segment = Some(next_path);
        self.child = Some(child);
        self.stderr_tail = stderr_tail;

        // Reconcile audio pause bookkeeping (audio flag was already unpaused right at FFmpeg spawn)
        if let Some(aud) = self.audio_companion.as_mut() {
            if let Some(pm) = aud.pause_mark.take() {
                aud.paused_accum += pm.elapsed();
            }
        }
        self.paused.store(false, Ordering::SeqCst);
        if let Some(pm) = self.pause_mark.take() {
            self.paused_accum += pm.elapsed();
        }
        Ok(())
    }

    fn current_rms(&self) -> f32 {
        if let Some(aud) = self.audio_companion.as_ref() {
            aud.current_rms()
        } else {
            f32::from_bits(self.rms_bits.load(Ordering::Relaxed))
        }
    }

    fn stop(mut self: Box<Self>) -> Result<StoppedRecording, String> {
        if let Some(pm) = self.pause_mark.take() {
            self.paused_accum += pm.elapsed();
        }
        // Signal FFmpeg to stop grabbing AND pause companion audio simultaneously
        self.send_quit_to_child();
        if let Some(aud) = self.audio_companion.as_mut() {
            let _ = aud.pause();
        }

        // Gracefully signal active FFmpeg segment (if not already paused) to flush MP4 moov atom
        let (video_ok, last_seg_size) = self.finalize_active_segment(Duration::from_secs(20));

        if self.segments.is_empty() {
            let tail = self
                .stderr_tail
                .lock()
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(" | ");
            if let Some(aud) = self.audio_companion.take() {
                let boxed: Box<dyn ActiveRecorderHandle> = aud;
                let _ = boxed.stop();
            }
            if let Some(wav_path) = self.audio_temp_path.take() {
                let _ = std::fs::remove_file(&wav_path);
            }
            let _ = std::fs::remove_file(&self.output_path);
            return Err(if tail.is_empty() {
                if crate::state::is_english() {
                    format!("Recording output is invalid or empty (video_ok={video_ok}, size={last_seg_size})")
                } else {
                    format!("录屏输出文件无效或为空（video_ok={video_ok}, size={last_seg_size}）")
                }
            } else if crate::state::is_english() {
                format!("Screen recording encoder failed to produce a valid video: {tail}")
            } else {
                format!("录屏编码异常，未能生成有效视频：{tail}")
            });
        }

        // Assemble final video master at `self.output_path`
        if self.segments.len() == 1 {
            let only = self.segments.remove(0);
            if only != self.output_path {
                let _ = std::fs::remove_file(&self.output_path);
                if let Err(e) = std::fs::rename(&only, &self.output_path) {
                    let _ = std::fs::copy(&only, &self.output_path)
                        .map_err(|ce| format!("{}: {e} / {ce}", crate::state::tr("整理录屏文件失败", "Failed to finalize recording file")))?;
                    let _ = std::fs::remove_file(&only);
                }
            }
        } else {
            // Multiple pause/resume segments: lossless stream-copy concat
            let concat_list = self.output_path.with_extension("concat.txt");
            let mut list_body = String::new();
            for seg in &self.segments {
                list_body.push_str(&format_ffmpeg_concat_line(seg));
                list_body.push('\n');
            }
            std::fs::write(&concat_list, list_body)
                .map_err(|e| format!("{}: {e}", crate::state::tr("写入录屏分段清单失败", "Failed to write segment concat list")))?;

            let joined_tmp = self.output_path.with_extension("joined.mp4");
            let mut concat_cmd = Command::new(&self.ffmpeg_path);
            configure_background_command(&mut concat_cmd);
            let concat_ok = concat_cmd
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "concat",
                    "-safe",
                    "0",
                    "-i",
                ])
                .arg(&concat_list)
                .args(["-c", "copy"])
                .arg(&joined_tmp)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map(|mut c| wait_child_bounded(&mut c, Duration::from_secs(60)))
                .unwrap_or(false);

            let _ = std::fs::remove_file(&concat_list);
            self.cleanup_segment_files();

            let joined_size = std::fs::metadata(&joined_tmp).map(|m| m.len()).unwrap_or(0);
            if !concat_ok || joined_size < 1024 {
                let _ = std::fs::remove_file(&joined_tmp);
                if let Some(aud) = self.audio_companion.take() {
                    let boxed: Box<dyn ActiveRecorderHandle> = aud;
                    let _ = boxed.stop();
                }
                if let Some(wav_path) = self.audio_temp_path.take() {
                    let _ = std::fs::remove_file(&wav_path);
                }
                return Err(crate::state::tr(
                    "拼接暂停分段录屏失败",
                    "Failed to concatenate paused recording segments",
                )
                .into());
            }
            let _ = std::fs::remove_file(&self.output_path);
            std::fs::rename(&joined_tmp, &self.output_path)
                .map_err(|e| format!("{}: {e}", crate::state::tr("保存拼接录屏失败", "Failed to save concatenated recording")))?;
        }

        // Stop companion WASAPI audio track and mux cleanly into master MP4 if recorded
        if let Some(aud) = self.audio_companion.take() {
            let boxed: Box<dyn ActiveRecorderHandle> = aud;
            let _ = boxed.stop();
            if let Some(wav_path) = self.audio_temp_path.take() {
                let wav_size = std::fs::metadata(&wav_path).map(|m| m.len()).unwrap_or(0);
                if wav_size > 44 && self.output_path.exists() {
                    let muxed = self.output_path.with_extension("mux.mp4");
                    let mut mux_cmd = Command::new(&self.ffmpeg_path);
                    configure_background_command(&mut mux_cmd);
                    // Omit `-shortest` so video is never truncated even if audio ends slightly early
                    let ok = mux_cmd
                        .args(["-y", "-i"])
                        .arg(&self.output_path)
                        .arg("-i")
                        .arg(&wav_path)
                        .args([
                            "-c:v",
                            "copy",
                            "-c:a",
                            "aac",
                            "-b:a",
                            "160k",
                            "-movflags",
                            "+faststart",
                        ])
                        .arg(&muxed)
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                        .map(|mut c| wait_child_bounded(&mut c, Duration::from_secs(60)))
                        .unwrap_or(false);
                    let _ = std::fs::remove_file(&wav_path);
                    if ok && muxed.exists() && std::fs::metadata(&muxed).map(|m| m.len()).unwrap_or(0) > 1024 {
                        let _ = std::fs::rename(&muxed, &self.output_path);
                    } else {
                        let _ = std::fs::remove_file(&muxed);
                    }
                } else {
                    let _ = std::fs::remove_file(&wav_path);
                }
            }
        }

        let elapsed = self
            .started_at
            .elapsed()
            .saturating_sub(self.paused_accum)
            .as_millis() as u64;

        Ok(StoppedRecording {
            output_path: self.output_path.clone(),
            duration_ms: elapsed,
            width: self.width,
            height: self.height,
            fps: self.fps,
            has_audio: self.has_audio,
        })
    }
}

impl Drop for WindowsScreenRecorder {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.cleanup_segment_files();
    }
}

fn format_ffmpeg_concat_line(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    let escaped = normalized.replace('\'', "'\\''");
    format!("file '{escaped}'")
}

/// Wait for a child process up to `timeout`; forcibly kill & reap if it stalls so the app can never hang.
fn wait_child_bounded(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

pub fn start(
    request: &StartRecordingRequest,
    display: &DisplayInfo,
    width: u32,
    height: u32,
    fps: u32,
    output_path: &Path,
    ffmpeg_path: Option<&Path>,
) -> Result<Box<dyn ActiveRecorderHandle>, String> {
    if request.mode == "audio" {
        let aud = start_wasapi_audio(
            output_path,
            request.record_system_audio,
            request.record_mic_audio,
            request.mic_device_id.as_deref(),
            false,
        )?;
        return Ok(Box::new(aud));
    }

    let ffmpeg = ffmpeg_path.ok_or_else(|| {
        crate::state::tr(
            "Windows 录屏需要 FFmpeg 扩展组件，请先在「设置 → 可选扩展组件」按需下载 FFmpeg（或确保系统 PATH 中已安装 ffmpeg）",
            "Windows screen recording requires the FFmpeg extension. Please download FFmpeg in Settings → Optional Extensions (or install ffmpeg on your system PATH)",
        )
        .to_string()
    })?;

    let (cap_x, cap_y, cap_w, cap_h) = if let Some(reg) = &request.region {
        (
            reg.x,
            reg.y,
            ((reg.width / 2) * 2).max(2),
            ((reg.height / 2) * 2).max(2),
        )
    } else {
        (
            display.x,
            display.y,
            ((display.width / 2) * 2).max(2),
            ((display.height / 2) * 2).max(2),
        )
    };

    // Probe hardware encoder & ddagrab BEFORE opening audio so first-run probing never causes A/V lead
    let preferred_encoder = detect_best_win_h264_encoder(ffmpeg);
    let can_try_ddagrab = supports_ddagrab_filter(ffmpeg)
        && display.is_primary
        && cap_x >= display.x
        && cap_y >= display.y
        && ((cap_x - display.x) as u32).saturating_add(cap_w) <= display.width
        && ((cap_y - display.y) as u32).saturating_add(cap_h) <= display.height;

    let mut attempts: Vec<(bool, &'static str)> = Vec::new();
    if can_try_ddagrab {
        attempts.push((true, preferred_encoder));
        if preferred_encoder != "libx264" {
            attempts.push((true, "libx264"));
        }
    }
    attempts.push((false, preferred_encoder));
    if preferred_encoder != "libx264" {
        attempts.push((false, "libx264"));
    }

    let want_audio = request.record_system_audio || request.record_mic_audio;
    let mut audio_companion: Option<Box<WindowsAudioRecorder>> = None;
    let mut audio_temp_path: Option<PathBuf> = None;

    let mut launched: Option<(LaunchedFfmpegProcess, bool, &'static str)> = None;
    let mut last_err = String::new();

    for (use_dda, enc) in attempts {
        let _ = std::fs::remove_file(output_path);

        // Pre-warm WASAPI audio paused, then unpause at the exact moment FFmpeg spawns
        if want_audio {
            if let Some(old_aud) = audio_companion.take() {
                let boxed: Box<dyn ActiveRecorderHandle> = old_aud;
                let _ = boxed.stop();
            }
            if let Some(old_wav) = audio_temp_path.take() {
                let _ = std::fs::remove_file(&old_wav);
            }
            let wav_path = output_path.with_extension("aud.wav");
            if let Ok(aud) = start_wasapi_audio(
                &wav_path,
                request.record_system_audio,
                request.record_mic_audio,
                request.mic_device_id.as_deref(),
                true,
            ) {
                audio_companion = Some(Box::new(aud));
                audio_temp_path = Some(wav_path);
            }
        }

        let audio_paused_flag = audio_companion.as_ref().map(|a| a.paused.clone());
        let audio_primary_buf = audio_companion.as_ref().map(|a| a.primary_buf.clone());
        let audio_secondary_buf = audio_companion.as_ref().map(|a| a.secondary_buf.clone());
        let on_spawn = || {
            if let Some(ref p) = audio_primary_buf {
                p.lock().clear();
            }
            if let Some(ref s) = audio_secondary_buf {
                s.lock().clear();
            }
            if let Some(ref flag) = audio_paused_flag {
                flag.store(false, Ordering::SeqCst);
            }
        };

        let probe_ms = if use_dda { 260 } else { 180 };
        match spawn_win_screen_ffmpeg(
            ffmpeg,
            use_dda,
            enc,
            display,
            cap_x,
            cap_y,
            cap_w,
            cap_h,
            width,
            height,
            fps,
            output_path,
            probe_ms,
            Some(&on_spawn),
        ) {
            Ok(pair) => {
                if let Some(aud) = audio_companion.as_mut() {
                    aud.pause_mark = None;
                    aud.paused_accum = Duration::ZERO;
                    aud.started_at = Instant::now();
                }
                launched = Some((pair, use_dda, enc));
                break;
            }
            Err(err) => {
                last_err = err;
            }
        }
    }

    let ((child, stderr_tail), active_ddagrab, active_encoder) = match launched {
        Some(triple) => triple,
        None => {
            if let Some(aud) = audio_companion {
                let boxed: Box<dyn ActiveRecorderHandle> = aud;
                let _ = boxed.stop();
            }
            if let Some(ref wav) = audio_temp_path {
                let _ = std::fs::remove_file(wav);
            }
            return Err(if last_err.is_empty() {
                crate::state::tr(
                    "录屏编码器启动失败，请检查屏幕区域或 FFmpeg 组件",
                    "Failed to start screen recording encoder; please check capture region or FFmpeg extension",
                )
                .into()
            } else {
                last_err
            });
        }
    };

    Ok(Box::new(WindowsScreenRecorder {
        output_path: output_path.to_path_buf(),
        current_segment: Some(output_path.to_path_buf()),
        segments: Vec::new(),
        next_segment_idx: 0,
        spec: ScreenCaptureSpec {
            use_ddagrab: active_ddagrab,
            encoder: active_encoder,
            display: display.clone(),
            cap_x,
            cap_y,
            cap_w,
            cap_h,
            width,
            height,
            fps,
        },
        child: Some(child),
        stderr_tail,
        audio_companion,
        audio_temp_path,
        ffmpeg_path: ffmpeg.to_path_buf(),
        paused: Arc::new(AtomicBool::new(false)),
        rms_bits: Arc::new(AtomicU32::new(0)),
        started_at: Instant::now(),
        paused_accum: Duration::ZERO,
        pause_mark: None,
        width,
        height,
        fps,
        has_audio: want_audio,
    }))
}

#[allow(clippy::too_many_arguments)]
fn spawn_win_screen_ffmpeg(
    ffmpeg: &Path,
    use_ddagrab: bool,
    encoder: &str,
    display: &DisplayInfo,
    cap_x: i32,
    cap_y: i32,
    cap_w: u32,
    cap_h: u32,
    width: u32,
    height: u32,
    fps: u32,
    output_path: &Path,
    probe_ms: u64,
    on_spawned: Option<&dyn Fn()>,
) -> Result<LaunchedFfmpegProcess, String> {
    let mut cmd = Command::new(ffmpeg);
    configure_background_command(&mut cmd);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);

    if use_ddagrab {
        let rel_x = (cap_x - display.x).max(0);
        let rel_y = (cap_y - display.y).max(0);
        let mut graph = format!(
            "ddagrab=output_idx=0:framerate={fps}:offset_x={rel_x}:offset_y={rel_y}:video_size={cap_w}x{cap_h}:draw_mouse=1:dup_frames=1:allow_fallback=1,hwdownload,format=bgra"
        );
        if width != cap_w || height != cap_h {
            graph.push_str(&format!(",scale={width}:{height}:flags=fast_bilinear"));
        }
        graph.push_str(",format=yuv420p[v]");
        cmd.args(["-filter_complex", &graph, "-map", "[v]"]);
    } else {
        cmd.args([
            "-f",
            "gdigrab",
            "-framerate",
            &fps.to_string(),
            "-offset_x",
            &cap_x.to_string(),
            "-offset_y",
            &cap_y.to_string(),
            "-video_size",
            &format!("{cap_w}x{cap_h}"),
            "-draw_mouse",
            "1",
            "-i",
            "desktop",
        ]);
        if width != cap_w || height != cap_h {
            cmd.args(["-vf", &format!("scale={width}:{height}:flags=fast_bilinear")]);
        }
    }

    let gop = (fps.max(15) * 2).to_string();
    match encoder {
        "h264_nvenc" => {
            cmd.args([
                "-c:v", "h264_nvenc", "-preset", "p3", "-profile:v", "high", "-rc", "vbr", "-cq",
                "20", "-g", &gop,
            ]);
        }
        "h264_amf" => {
            cmd.args([
                "-c:v", "h264_amf", "-quality", "speed", "-profile:v", "high", "-g", &gop,
            ]);
        }
        "h264_qsv" => {
            cmd.args([
                "-c:v", "h264_qsv", "-preset", "veryfast", "-profile:v", "high", "-g", &gop,
            ]);
        }
        _ => {
            cmd.args([
                "-c:v", "libx264", "-preset", "ultrafast", "-profile:v", "high", "-crf", "18",
                "-g", &gop,
            ]);
        }
    }

    // Avoid `-movflags +faststart` on raw live capture so stopping large fullscreen recordings flushes moov instantly
    cmd.args(["-pix_fmt", "yuv420p"])
        .arg(output_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{}: {e}", crate::state::tr("启动 Windows 录屏编码进程失败", "Failed to spawn Windows screen encoder process")))?;

    if let Some(cb) = on_spawned {
        cb();
    }

    let stderr_tail: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::with_capacity(16)));
    if let Some(stderr) = child.stderr.take() {
        let tail_ref = stderr_tail.clone();
        let _ = std::thread::Builder::new()
            .name("mortisbox-ffmpeg-stderr".into())
            .spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().map_while(Result::ok) {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let mut q = tail_ref.lock();
                    if q.len() >= 12 {
                        q.pop_front();
                    }
                    q.push_back(trimmed.to_string());
                }
            });
    }

    // Brief liveness check so ddagrab/encoder failures immediately trigger clean fallback
    if probe_ms > 0 {
        std::thread::sleep(Duration::from_millis(probe_ms));
    }
    if let Ok(Some(status)) = child.try_wait() {
        std::thread::sleep(Duration::from_millis(30));
        let tail = stderr_tail
            .lock()
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(if crate::state::is_english() {
            format!(
                "Screen encoder ({encoder}) exited right after start (code {:?}){}",
                status.code(),
                if tail.is_empty() {
                    String::new()
                } else {
                    format!(": {tail}")
                }
            )
        } else {
            format!(
                "录屏编码器({})启动后退出（退出码 {:?}）{}",
                encoder,
                status.code(),
                if tail.is_empty() {
                    String::new()
                } else {
                    format!(": {tail}")
                }
            )
        });
    }

    Ok((child, stderr_tail))
}

fn supports_ddagrab_filter(ffmpeg: &Path) -> bool {
    if let Some((ref cached_path, supported)) = *SUPPORTS_DDAGRAB.lock() {
        if cached_path == ffmpeg {
            return supported;
        }
    }
    let mut cmd = Command::new(ffmpeg);
    configure_background_command(&mut cmd);
    let supported = cmd
        .args(["-hide_banner", "-filters"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).contains("ddagrab"))
        .unwrap_or(false);
    *SUPPORTS_DDAGRAB.lock() = Some((ffmpeg.to_path_buf(), supported));
    supported
}

/// Actively probe each GPU encoder with a tiny 50ms test frame so non-NVIDIA/AMD/Intel
/// machines never crash trying to open a missing hardware driver.
fn detect_best_win_h264_encoder(ffmpeg: &Path) -> &'static str {
    if let Some((ref cached_path, enc)) = *PROBED_ENCODER.lock() {
        if cached_path == ffmpeg {
            return enc;
        }
    }
    let mut chosen = "libx264";
    for candidate in ["h264_nvenc", "h264_qsv", "h264_amf"] {
        let mut probe = Command::new(ffmpeg);
        configure_background_command(&mut probe);
        let ok = probe
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=128x128:d=0.05",
                "-frames:v",
                "1",
                "-c:v",
                candidate,
                "-f",
                "null",
                "-",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|mut c| wait_child_bounded(&mut c, Duration::from_secs(4)))
            .unwrap_or(false);
        if ok {
            chosen = candidate;
            break;
        }
    }
    *PROBED_ENCODER.lock() = Some((ffmpeg.to_path_buf(), chosen));
    chosen
}

/// Stateful streaming channel mapper + linear resampler so two WASAPI devices with
/// different channel counts (e.g. 1ch mic + 2ch loopback) or sample rates (e.g. 16kHz/44.1kHz + 48kHz)
/// mix cleanly without pitch shift, slowdown, or chunk-boundary clicks.
struct AudioStreamConverter {
    src_channels: usize,
    dst_channels: usize,
    src_rate: u32,
    dst_rate: u32,
    phase: f64,
    prev_frame: Vec<f32>,
    has_prev: bool,
    scratch: Vec<f32>,
}

impl AudioStreamConverter {
    fn new(src_channels: usize, dst_channels: usize, src_rate: u32, dst_rate: u32) -> Self {
        let sc = src_channels.max(1);
        let dc = dst_channels.max(1);
        Self {
            src_channels: sc,
            dst_channels: dc,
            src_rate: src_rate.max(1),
            dst_rate: dst_rate.max(1),
            phase: 0.0,
            prev_frame: vec![0.0; dc],
            has_prev: false,
            scratch: Vec::new(),
        }
    }

    fn convert(&mut self, input: &[f32], out: &mut Vec<f32>) {
        out.clear();
        let n_in_frames = input.len() / self.src_channels;
        if n_in_frames == 0 {
            return;
        }

        // Fast path: identical channel count & sample rate
        if self.src_channels == self.dst_channels && self.src_rate == self.dst_rate {
            out.extend_from_slice(&input[..n_in_frames * self.src_channels]);
            return;
        }

        // Step 1: Channel conversion into `self.scratch` (or directly into `out` when rates match)
        let ch_buf: &mut Vec<f32> = if self.src_rate == self.dst_rate {
            out
        } else {
            self.scratch.clear();
            &mut self.scratch
        };
        ch_buf.reserve(n_in_frames * self.dst_channels);

        if self.src_channels == self.dst_channels {
            ch_buf.extend_from_slice(&input[..n_in_frames * self.src_channels]);
        } else if self.src_channels == 1 && self.dst_channels == 2 {
            for &s in &input[..n_in_frames] {
                ch_buf.push(s);
                ch_buf.push(s);
            }
        } else if self.dst_channels == 1 {
            let inv = 1.0 / self.src_channels as f32;
            for frame in input[..n_in_frames * self.src_channels].chunks_exact(self.src_channels) {
                let sum: f32 = frame.iter().copied().sum();
                ch_buf.push(sum * inv);
            }
        } else {
            for frame in input[..n_in_frames * self.src_channels].chunks_exact(self.src_channels) {
                for c in 0..self.dst_channels {
                    ch_buf.push(frame[c % self.src_channels]);
                }
            }
        }

        if self.src_rate == self.dst_rate {
            return;
        }

        // Step 2: Stateful linear interpolation resampling from `src_rate` to `dst_rate`
        let dc = self.dst_channels;
        let step = self.src_rate as f64 / self.dst_rate as f64;
        let est_frames = ((n_in_frames as f64) / step).ceil() as usize + 2;
        out.reserve(est_frames * dc);

        if !self.has_prev {
            self.prev_frame.copy_from_slice(&self.scratch[0..dc]);
            self.has_prev = true;
        }

        let n_in_f64 = n_in_frames as f64;
        while self.phase < n_in_f64 {
            let idx0 = self.phase.floor() as usize;
            let frac = (self.phase - idx0 as f64) as f32;
            let f0: &[f32] = if idx0 == 0 {
                &self.prev_frame
            } else {
                &self.scratch[(idx0 - 1) * dc..idx0 * dc]
            };
            let f1: &[f32] = &self.scratch[idx0 * dc..(idx0 + 1) * dc];
            for c in 0..dc {
                out.push(f0[c] + (f1[c] - f0[c]) * frac);
            }
            self.phase += step;
        }

        self.phase -= n_in_f64;
        let last_start = (n_in_frames - 1) * dc;
        self.prev_frame
            .copy_from_slice(&self.scratch[last_start..last_start + dc]);
    }
}

fn start_wasapi_audio(
    output_path: &Path,
    system_audio: bool,
    mic_audio: bool,
    mic_device_id: Option<&str>,
    start_paused: bool,
) -> Result<WindowsAudioRecorder, String> {
    let host = cpal::default_host();

    let mut targets: Vec<cpal::Device> = Vec::new();
    if mic_audio {
        let mic = if let Some(wanted) = mic_device_id.filter(|s| *s != "default" && !s.is_empty()) {
            host.input_devices()
                .ok()
                .and_then(|mut it| it.find(|d| d.name().ok().as_deref() == Some(wanted)))
                .or_else(|| host.default_input_device())
        } else {
            host.default_input_device()
        };
        if let Some(d) = mic {
            targets.push(d);
        }
    }
    if system_audio {
        // On Windows WASAPI, default output device opens as loopback capture stream in cpal
        if let Some(out_dev) = host.default_output_device() {
            targets.push(out_dev);
        }
    }
    if targets.is_empty() {
        if let Some(fallback) = host.default_input_device() {
            targets.push(fallback);
        }
    }
    if targets.is_empty() {
        return Err(crate::state::tr("未找到可用的音频采集设备", "No available audio capture device found").to_string());
    }

    let primary_cfg = targets[0]
        .default_input_config()
        .or_else(|_| targets[0].default_output_config())
        .map_err(|e| format!("{}: {e}", crate::state::tr("读取音频设备配置失败", "Failed to read audio device config")))?;

    let secondary_cfg = if targets.len() > 1 {
        targets[1]
            .default_output_config()
            .or_else(|_| targets[1].default_input_config())
            .ok()
    } else {
        None
    };

    // Unify output WAV format: preserve stereo & higher sample rate when mixing a mono/low-rate mic with stereo 48kHz system audio
    let out_channels: u16 = match secondary_cfg.as_ref() {
        Some(sc) => primary_cfg.channels().max(sc.channels()).clamp(1, 2),
        None => primary_cfg.channels().max(1),
    };
    let out_rate: u32 = match secondary_cfg.as_ref() {
        Some(sc) => primary_cfg.sample_rate().0.max(sc.sample_rate().0).max(8_000),
        None => primary_cfg.sample_rate().0.max(8_000),
    };

    let spec = WavSpec {
        channels: out_channels,
        sample_rate: out_rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };

    let mut writer = WavWriter::create(output_path, spec)
        .map_err(|e| format!("{}: {e}", crate::state::tr("创建临时录音 WAV 失败", "Failed to create temporary WAV file")))?;
    let paused = Arc::new(AtomicBool::new(start_paused));
    let stop_flag = Arc::new(AtomicBool::new(false));
    let rms_bits = Arc::new(AtomicU32::new(0));
    let primary_buf: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
    let secondary_buf: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
    // Cap per-source queues at ~250ms to prevent drift latency buildup between separate hardware clocks
    let max_queued_samples = ((out_rate as usize) * (out_channels as usize) / 4)
        .max(out_channels as usize * 1024);

    let mut streams = Vec::new();

    // Primary capture stream (mic or loopback) normalized into unified mix format
    let primary_stream = build_normalized_f32_stream(
        &targets[0],
        primary_cfg,
        out_channels as usize,
        out_rate,
        max_queued_samples,
        paused.clone(),
        primary_buf.clone(),
    )?;
    primary_stream
        .play()
        .map_err(|e| format!("{}: {e}", crate::state::tr("启动音频采集失败", "Failed to start audio capture")))?;
    streams.push(primary_stream);

    // Optional secondary stream (e.g., system loopback) normalized into unified mix format
    if let Some(sec_cfg) = secondary_cfg {
        if let Ok(sec_stream) = build_normalized_f32_stream(
            &targets[1],
            sec_cfg,
            out_channels as usize,
            out_rate,
            max_queued_samples,
            paused.clone(),
            secondary_buf.clone(),
        ) {
            if sec_stream.play().is_ok() {
                streams.push(sec_stream);
            }
        }
    }

    // Real-time wall-clock-paced mixer pump: guarantees continuous WAV timeline with clean silence
    // even when WASAPI loopback stops firing callbacks during desktop silence.
    let p_flag = paused.clone();
    let s_flag = stop_flag.clone();
    let r_bits = rms_bits.clone();
    let p_buf = primary_buf.clone();
    let s_buf = secondary_buf.clone();
    let ch_usize = out_channels as usize;

    let mixer_thread = std::thread::Builder::new()
        .name("mortisbox-audio-mixer".into())
        .spawn(move || {
            // Keep a 30ms jitter cushion behind wall-clock active time so 20ms WASAPI shared-mode
            // audio packets + OS scheduler jitter never underrun and inject zero-sample crackles.
            const JITTER_LAG: Duration = Duration::from_millis(30);
            let mut active_since: Option<Instant> = None;
            let mut accum_active = Duration::ZERO;
            let mut written_frames: u64 = 0;
            let max_frames_per_tick = (out_rate / 10).max(1) as u64;
            let mut p_chunk = Vec::<f32>::new();
            let mut s_chunk = Vec::<f32>::new();

            let mut flush_frames = |due_frames: usize,
                                    written: &mut u64,
                                    writer: &mut WavWriter<std::io::BufWriter<std::fs::File>>| {
                if due_frames == 0 {
                    return;
                }
                let due_samples = due_frames * ch_usize;
                p_chunk.clear();
                {
                    let mut q = p_buf.lock();
                    let take = q.len().min(due_samples);
                    p_chunk.extend(q.drain(..take));
                }
                s_chunk.clear();
                {
                    let mut q = s_buf.lock();
                    let take = q.len().min(due_samples);
                    s_chunk.extend(q.drain(..take));
                }

                let mut sum_sq = 0.0f32;
                for i in 0..due_samples {
                    let a = p_chunk.get(i).copied().unwrap_or(0.0);
                    let b = s_chunk.get(i).copied().unwrap_or(0.0);
                    let mixed = (a + b).clamp(-1.0, 1.0);
                    sum_sq += mixed * mixed;
                    let pcm = (mixed * f32::from(i16::MAX)) as i16;
                    let _ = writer.write_sample(pcm);
                }
                *written += due_frames as u64;
                let rms = (sum_sq / due_samples as f32).sqrt().min(1.0);
                r_bits.store(rms.to_bits(), Ordering::Relaxed);
            };

            while !s_flag.load(Ordering::SeqCst) {
                if p_flag.load(Ordering::SeqCst) {
                    if let Some(t) = active_since.take() {
                        accum_active += t.elapsed();
                        // Flush the final ~30ms jitter-buffered audio tail before pausing
                        let tail_target =
                            (accum_active.as_secs_f64() * f64::from(out_rate)).floor() as u64;
                        let tail_frames = tail_target
                            .saturating_sub(written_frames)
                            .min(max_frames_per_tick)
                            as usize;
                        flush_frames(tail_frames, &mut written_frames, &mut writer);
                    }
                    p_buf.lock().clear();
                    s_buf.lock().clear();
                    r_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                    std::thread::sleep(Duration::from_millis(8));
                    continue;
                }

                let base = *active_since.get_or_insert_with(Instant::now);
                let total_active = accum_active + base.elapsed();
                let paced_active = total_active.saturating_sub(JITTER_LAG);
                let target_frames =
                    (paced_active.as_secs_f64() * f64::from(out_rate)).floor() as u64;
                let due_frames = target_frames
                    .saturating_sub(written_frames)
                    .min(max_frames_per_tick) as usize;

                flush_frames(due_frames, &mut written_frames, &mut writer);
                std::thread::sleep(Duration::from_millis(8));
            }

            // Drain any remaining ~30ms jitter-buffered tail on stop so ending audio isn't clipped
            if let Some(t) = active_since.take() {
                accum_active += t.elapsed();
                let tail_target =
                    (accum_active.as_secs_f64() * f64::from(out_rate)).floor() as u64;
                let tail_frames = tail_target
                    .saturating_sub(written_frames)
                    .min(max_frames_per_tick) as usize;
                flush_frames(tail_frames, &mut written_frames, &mut writer);
            }
            let _ = writer.finalize();
        })
        .map_err(|e| format!("{}: {e}", crate::state::tr("启动音频混音线程失败", "Failed to start audio mixer thread")))?;

    Ok(WindowsAudioRecorder {
        output_path: output_path.to_path_buf(),
        paused,
        stop_flag,
        rms_bits,
        primary_buf,
        secondary_buf,
        started_at: Instant::now(),
        paused_accum: Duration::ZERO,
        pause_mark: if start_paused {
            Some(Instant::now())
        } else {
            None
        },
        _streams: streams,
        mixer_thread: Some(mixer_thread),
    })
}

fn build_normalized_f32_stream(
    device: &cpal::Device,
    cfg: cpal::SupportedStreamConfig,
    dst_channels: usize,
    dst_rate: u32,
    max_queued_samples: usize,
    paused: Arc<AtomicBool>,
    dest: Arc<Mutex<VecDeque<f32>>>,
) -> Result<cpal::Stream, String> {
    let fmt = cfg.sample_format();
    let src_channels = cfg.channels() as usize;
    let src_rate = cfg.sample_rate().0;
    let stream_cfg: cpal::StreamConfig = cfg.into();
    let err_fn = |_: cpal::StreamError| {};
    let mut converter = AudioStreamConverter::new(src_channels, dst_channels, src_rate, dst_rate);
    let mut converted = Vec::new();

    let mut push = move |samples: &[f32]| {
        if paused.load(Ordering::Relaxed) {
            return;
        }
        converter.convert(samples, &mut converted);
        if converted.is_empty() {
            return;
        }
        let mut buf = dest.lock();
        buf.extend(converted.iter().copied());
        if buf.len() > max_queued_samples {
            // Drop oldest full frames so channels always stay aligned
            let excess = buf.len() - max_queued_samples;
            let aligned_drop = excess.div_ceil(dst_channels) * dst_channels;
            let drop_count = aligned_drop.min(buf.len());
            buf.drain(..drop_count);
        }
    };
    match fmt {
        cpal::SampleFormat::F32 => device.build_input_stream(
            &stream_cfg,
            move |data: &[f32], _| push(data),
            err_fn,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_input_stream(
            &stream_cfg,
            move |data: &[i16], _| {
                let norm: Vec<f32> = data.iter().map(|&s| f32::from(s) / f32::from(i16::MAX)).collect();
                push(&norm);
            },
            err_fn,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_input_stream(
            &stream_cfg,
            move |data: &[u16], _| {
                let norm: Vec<f32> = data
                    .iter()
                    .map(|&s| (f32::from(s) / f32::from(u16::MAX)) * 2.0 - 1.0)
                    .collect();
                push(&norm);
            },
            err_fn,
            None,
        ),
        _ => return Err(crate::state::tr("不支持的音频采样格式", "Unsupported audio sample format").into()),
    }
    .map_err(|e| format!("{}: {e}", crate::state::tr("打开 WASAPI 音频流失败", "Failed to open WASAPI audio stream")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_mono_44100_to_stereo_48000_continuously() {
        let mut conv = AudioStreamConverter::new(1, 2, 44_100, 48_000);
        let mut out = Vec::new();
        let mut total_out_frames = 0usize;

        // Feed 10 chunks of 441 mono frames (= 0.1s at 44.1kHz -> expect ~4800 stereo frames at 48kHz)
        let freq = 440.0f32;
        let mut sample_idx = 0usize;
        for _ in 0..10 {
            let chunk: Vec<f32> = (0..441)
                .map(|_| {
                    let t = sample_idx as f32 / 44_100.0;
                    sample_idx += 1;
                    (2.0 * std::f32::consts::PI * freq * t).sin() * 0.5
                })
                .collect();
            conv.convert(&chunk, &mut out);
            assert_eq!(out.len() % 2, 0);
            for pair in out.as_chunks::<2>().0 {
                assert!((pair[0] - pair[1]).abs() < 1e-6);
            }
            total_out_frames += out.len() / 2;
        }
        assert!(
            (total_out_frames as isize - 4_800).abs() <= 2,
            "expected ~4800 frames, got {total_out_frames}"
        );
    }

    #[test]
    fn downmixes_stereo_48000_to_mono_16000() {
        let mut conv = AudioStreamConverter::new(2, 1, 48_000, 16_000);
        let mut out = Vec::new();
        let mut input = Vec::with_capacity(480 * 2);
        for _ in 0..480 {
            input.push(0.2);
            input.push(0.6);
        }
        conv.convert(&input, &mut out);
        assert_eq!(out.len(), 160);
        for s in out {
            assert!((s - 0.4).abs() < 1e-5);
        }
    }

    #[test]
    fn formats_ffmpeg_concat_line_with_forward_slashes_and_quotes() {
        let p = Path::new(r"D:\Users\demo's\temp\rec_master.part0.mp4");
        assert_eq!(
            format_ffmpeg_concat_line(p),
            "file 'D:/Users/demo'\\''s/temp/rec_master.part0.mp4'"
        );
    }
}
