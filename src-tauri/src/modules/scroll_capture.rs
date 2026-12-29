//! Manual vertical scrolling. Only the thumbnail crosses the WebView boundary.
use super::{capture, clipboard, recorder};
use crate::{
    models::RecordingRegion,
    platform,
    state::{tr, AppState},
};
use base64::Engine;
use image::{codecs::png::PngEncoder, ImageEncoder, RgbImage};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

// Match the image editor's native PNG export limits in useImageAnnotation.ts.
const MAX_PIXELS: u32 = 50_000_000;
const MAX_OUTPUT_EDGE: u32 = 32_768;
const ACTIVE_FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 240);
const BASE_FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 120);
const IDLE_FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 60);
const BORDER: &str = "scroll-frame";
const BAR: &str = "scroll-capture";
const COLS: usize = 64;

#[derive(Debug, PartialEq)]
enum Motion {
    Still,
    Uncertain,
    Down(u32),
    Up(u32),
}

// Native frames and strips stay in GDI BGR (Windows) or RGB (macOS).
// Only normalize the pixels actually needed by a preview or export.
fn rgb(data: &[u8]) -> [u8; 3] {
    if cfg!(windows) {
        [data[2], data[1], data[0]]
    } else {
        [data[0], data[1], data[2]]
    }
}

// Sample inside the page, skipping the scrollbar. Keep native vertical resolution.
fn rows(img: &RgbImage) -> Vec<[u8; COLS]> {
    let width = img.width() as usize;
    sample_rows(img.as_raw(), width, width * 3)
}

fn sample_rows(data: &[u8], w: usize, stride: usize) -> Vec<[u8; COLS]> {
    let xs: [usize; COLS] = std::array::from_fn(|i| (i + 3) * w / (COLS + 5) * 3);
    let mut samples = Vec::with_capacity(data.len() / stride);
    for row in data.chunks_exact(stride) {
        let mut line = [0; COLS];
        for i in 0..COLS {
            let [r, g, b] = rgb(&row[xs[i]..]);
            line[i] = ((r as u32 * 77 + g as u32 * 150 + b as u32 * 29) >> 8) as u8;
        }
        samples.push(line);
    }
    samples
}

#[cfg(any(windows, test))]
fn packed_frame(data: &[u8], stride: usize, w: u32, h: u32) -> RgbImage {
    let row = w as usize * 3;
    let mut pixels = Vec::with_capacity(row * h as usize);
    if row == stride {
        pixels.extend_from_slice(data);
    } else {
        for line in data.chunks_exact(stride) {
            pixels.extend_from_slice(&line[..row]);
        }
    }
    RgbImage::from_raw(w, h, pixels).unwrap()
}

// Exact text lines usually survive scrolling. Unique rows vote for a signed
// displacement in linear time. Blank rows and repeating patterns get no vote.
fn exact_shift(old: &[[u8; COLS]], new: &[[u8; COLS]]) -> Option<i32> {
    let h = old.len();
    let mut index = HashMap::with_capacity(h);
    for (y, row) in old.iter().enumerate() {
        index.entry(row).and_modify(|j| *j = h).or_insert(y);
    }
    let mut votes = vec![0usize; h * 2];
    let mut best = 0;
    for (y, row) in new.iter().enumerate() {
        let Some(&j) = index.get(row) else { continue };
        if j == h || j == y || j.abs_diff(y) > h * 4 / 5 {
            continue;
        }
        let k = h + j - y;
        votes[k] += 1;
        if votes[k] > votes[best] {
            best = k;
        }
    }
    let count = votes[best];
    if count < 8 {
        return None;
    }
    votes[best] = 0;
    (count > votes.into_iter().max().unwrap_or(0) * 2).then_some(best as i32 - h as i32)
}

fn motion(old: &[[u8; COLS]], new: &[[u8; COLS]]) -> Motion {
    if old == new {
        return Motion::Still;
    }
    if let Some(d) = exact_shift(old, new) {
        let shift = d.unsigned_abs() as usize;
        // With less overlap, check closer to the seam. Still require the
        // independent verification below, even for exact row matches.
        let margin = (old.len() / 7).min((old.len() - shift) / 4);
        return verified_motion(old, new, d, margin);
    }
    fuzzy_motion(old, new)
}

fn fuzzy_motion(old: &[[u8; COLS]], new: &[[u8; COLS]]) -> Motion {
    let h = new.len();
    let margin = h / 7;
    let max_shift = if h >= 256 { h * 2 / 3 } else { h * 3 / 5 };
    // Choose changed, textured pixels. A flat white background must never win
    // simply because it occupies most of a page. Bound the work on 4K screens.
    let mut points = Vec::new();
    let mut changes = 0;
    for y in (margin..h - margin).step_by((h / 240).max(1)) {
        let mut count = 0;
        for i in 0..COLS {
            let x = (i * 23 + y) % COLS;
            let v = new[y][x];
            if v.abs_diff(old[y][x]) < 16 {
                continue;
            }
            changes += 1;
            if count < 4
                && (v.abs_diff(new[y - 1][x]) > 12
                    || v.abs_diff(new[y + 1][x]) > 12
                    || v.abs_diff(new[y][x ^ 1]) > 20)
            {
                points.push((y, x, v));
                count += 1;
            }
        }
    }
    if changes < 8 {
        return Motion::Still;
    }
    if points.len() < 18 {
        return Motion::Uncertain;
    }
    // Bound exhaustive work on animated and antialiased pages.
    if points.len() > 160 {
        points = (0..160).map(|i| points[i * points.len() / 160]).collect();
    }
    // Test both directions so scrolling up (including repeated rows) cannot
    // silently turn into a forward match. Penalize short/ambiguous overlaps.
    let mut best = (f32::MAX, 0);
    let mut second = f32::MAX;
    for d in -(max_shift as i32)..=max_shift as i32 {
        if d == 0 {
            continue;
        }
        let mut error = 0usize;
        let mut n = 0;
        let mut lo = h;
        let mut hi = 0;
        for &(y, x, v) in &points {
            let j = (y as i32 + d) as usize;
            if j < margin || j >= h - margin {
                continue;
            }
            let diff = old[j][x].abs_diff(v);
            error += diff.min(64) as usize;
            n += 1;
            if diff <= 12 {
                lo = lo.min(y);
                hi = hi.max(y);
            }
        }
        if n < 16.max(points.len() / 9) || hi.saturating_sub(lo) < h / 18 {
            continue;
        }
        let score = error as f32 / n as f32;
        if score < best.0 {
            second = best.0;
            best = (score, d);
        } else {
            second = second.min(score);
        }
    }
    if best.1 == 0 || best.0 > 15.0 || second - best.0 < 4.0 {
        return Motion::Uncertain;
    }
    verified_motion(old, new, best.1, margin)
}

fn verified_motion(old: &[[u8; COLS]], new: &[[u8; COLS]], d: i32, margin: usize) -> Motion {
    if d >= 0 {
        return verify(old, new, d as usize, margin);
    }
    match verify(new, old, d.unsigned_abs() as usize, margin) {
        Motion::Down(n) => Motion::Up(n),
        _ => Motion::Uncertain,
    }
}

fn verify(old: &[[u8; COLS]], new: &[[u8; COLS]], shift: usize, margin: usize) -> Motion {
    let h = old.len();
    // Re-check all columns and every row, including pixels not selected as
    // candidates. Repeated list layouts may align while their text does not.
    // Allow a small localized animation, but reject errors across many rows.
    let mut bad = 0;
    let mut errors = 0;
    let mut evidence = 0;
    let mut informative = 0;
    for y in margin..h - margin - shift {
        let mut changed = 0;
        let mut wrong = 0;
        for x in 0..COLS {
            if old[y][x].abs_diff(new[y][x]) > 24
                || old[y + shift][x].abs_diff(new[y + shift][x]) > 24
            {
                changed += 1;
                if new[y][x].abs_diff(old[y + shift][x]) > 24 {
                    wrong += 1;
                }
            }
        }
        errors += wrong;
        evidence += changed;
        if changed > 0 {
            informative += 1;
            if wrong >= 2 && wrong * 12 > changed {
                bad += 1;
            }
        }
    }
    if bad * 8 > informative || errors * 12 > evidence || informative < 6.max(h / 24) {
        return Motion::Uncertain;
    }
    Motion::Down(shift as u32)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    width: u32,
    height: u32,
    viewport_top: Option<u32>,
    viewport_height: u32,
    status: &'static str,
    preview: Option<String>,
}

// Keep the top half of frame 1, finalized strips, and the latest bottom half.
struct Stitch {
    prefix: Vec<u8>,
    frame: RgbImage,
    samples: Vec<[u8; COLS]>,
    // While looking back, track the visible area separately from the last joined frame.
    previous_view: Option<Vec<[u8; COLS]>>,
    viewport_top: Option<u32>,
    limited: bool,
    dirty: bool,
}

impl Stitch {
    fn new(frame: RgbImage) -> Self {
        let cut = (frame.height() / 2 * frame.width() * 3) as usize;
        Self {
            prefix: frame.as_raw()[..cut].to_vec(),
            samples: rows(&frame),
            previous_view: None,
            viewport_top: Some(0),
            frame,
            limited: false,
            dirty: true,
        }
    }

    fn height(&self) -> u32 {
        self.prefix.len() as u32 / (self.frame.width() * 3) + self.frame.height().div_ceil(2)
    }

    #[cfg(any(test, not(windows)))]
    fn push(&mut self, next: RgbImage, max_pixels: u32) -> Result<Progress, String> {
        self.observe(rows(&next), max_pixels, || next)
    }

    fn observe(
        &mut self,
        samples: Vec<[u8; COLS]>,
        max_pixels: u32,
        take_frame: impl FnOnce() -> RgbImage,
    ) -> Result<Progress, String> {
        let end = self.height() - self.frame.height();
        if let Some(previous) = &self.previous_view {
            if previous == &samples {
                return Ok(self.progress());
            }
            if let Some(top) = self.viewport_top {
                let next = match motion(previous, &samples) {
                    Motion::Still => Some(top),
                    Motion::Up(d) => top.checked_sub(d),
                    Motion::Down(d) => Some(top + d),
                    Motion::Uncertain => None,
                };
                if let Some(y) = next.filter(|y| *y < end) {
                    self.viewport_top = Some(y);
                    self.previous_view = Some(samples);
                    return Ok(self.progress());
                }
            }
        }
        // Only a verified match against the end may grow the image.
        self.previous_view = None;
        self.viewport_top = Some(end);
        let d = match motion(&self.samples, &samples) {
            Motion::Still => return Ok(self.progress()),
            Motion::Down(d) => d,
            other => {
                self.viewport_top = match other {
                    Motion::Up(d) => end.checked_sub(d),
                    _ => None,
                };
                self.previous_view = Some(samples);
                return Ok(self.progress());
            }
        };
        let w = self.frame.width();
        let limit = (max_pixels / w).min(MAX_OUTPUT_EDGE);
        if self.height() + d > limit {
            self.limited = true;
            return Ok(self.progress());
        }
        let next = take_frame();
        let stride = w as usize * 3;
        let mid = (next.height() / 2) as usize * stride;
        let before = (d / 2) as usize * stride;
        let after = d as usize * stride - before;
        let len = self.prefix.len();
        // Grow in bounded blocks instead of doubling a very long image.
        if self.prefix.capacity() < len + before + after {
            let target = (len + before + after + 4 * 1024 * 1024).min(max_pixels as usize * 3);
            self.prefix
                .try_reserve_exact(target - len)
                .map_err(|e| e.to_string())?;
        }
        // Meet halfway through the overlap, away from sticky bars at either edge.
        self.prefix
            .extend_from_slice(&self.frame.as_raw()[mid..mid + before]);
        self.prefix
            .extend_from_slice(&next.as_raw()[mid - after..mid]);
        self.frame = next;
        self.viewport_top = Some(end + d);
        self.samples = samples;
        self.limited = self.height() == limit;
        self.dirty = true;
        Ok(self.progress())
    }

    fn tail(&self) -> &[u8] {
        &self.frame.as_raw()[(self.frame.height() / 2 * self.frame.width() * 3) as usize..]
    }

    fn progress(&self) -> Progress {
        Progress {
            width: self.frame.width(),
            height: self.height(),
            viewport_top: self.viewport_top,
            viewport_height: self.frame.height(),
            status: if self.limited {
                "limit"
            } else if self.viewport_top.is_none() {
                "lost"
            } else {
                "ready"
            },
            preview: None,
        }
    }

    fn thumbnail(&mut self) -> Option<RgbImage> {
        if !std::mem::take(&mut self.dirty) {
            return None;
        }
        let w = self.frame.width();
        let h = self.height();
        let step = w.div_ceil(384).max(h.div_ceil(2048));
        let (tw, th) = (w.div_ceil(step), h.div_ceil(step));
        let mut pixels = Vec::with_capacity((tw * th * 3) as usize);
        let tail = self.tail();
        let row = w as usize * 3;
        for y in (0..h as usize).step_by(step as usize) {
            let offset = y * row;
            let line = if offset < self.prefix.len() {
                &self.prefix[offset..]
            } else {
                &tail[offset - self.prefix.len()..]
            };
            for x in (0..row).step_by(3 * step as usize) {
                pixels.extend_from_slice(&rgb(&line[x..]));
            }
        }
        RgbImage::from_raw(tw, th, pixels)
    }

    fn encode_png(&mut self) -> Result<Vec<u8>, String> {
        let w = self.frame.width();
        let h = self.height();
        let len = self.prefix.len();
        let mid = (self.frame.height() / 2 * w * 3) as usize;
        self.prefix
            .try_reserve_exact(self.tail().len())
            .map_err(|e| e.to_string())?;
        self.prefix.extend_from_slice(&self.frame.as_raw()[mid..]);
        if cfg!(windows) {
            for pixel in self.prefix.chunks_exact_mut(3) {
                pixel.swap(0, 2);
            }
        }
        let mut png = Vec::new();
        let encoded = PngEncoder::new(&mut png).write_image(
            &self.prefix,
            w,
            h,
            image::ExtendedColorType::Rgb8,
        );
        self.prefix.truncate(len);
        if cfg!(windows) {
            for pixel in self.prefix.chunks_exact_mut(3) {
                pixel.swap(0, 2);
            }
        }
        encoded.map_err(|e| e.to_string())?;
        Ok(png)
    }

    fn copy(&self) -> Result<(), String> {
        let w = self.frame.width();
        let h = self.height();
        let mut rgba = Vec::new();
        rgba.try_reserve_exact((w * h * 4) as usize)
            .map_err(|e| e.to_string())?;
        for pixel in self
            .prefix
            .chunks_exact(3)
            .chain(self.tail().chunks_exact(3))
        {
            let [r, g, b] = rgb(pixel);
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
        clipboard::write_rgba_to_clipboard(image::RgbaImage::from_raw(w, h, rgba).unwrap())
    }
}

// The window grows with the image, then the WebView scales the entire preview to fit.
struct PreviewLayout {
    x: i32,
    top: i32,
    bottom: i32,
    width: u32,
    height: u32,
    max_height: u32,
    scale: f64,
}

impl PreviewLayout {
    fn height_for(&self, w: u32, h: u32) -> u32 {
        // Match the preview's 4px frame and 28px caption.
        let inner = (self.width as f64 - 8. * self.scale).max(1.);
        (inner * h as f64 / w as f64 + 36. * self.scale)
            .ceil()
            .max(112. * self.scale)
            .min(self.max_height as f64) as u32
    }

    fn y(&self) -> i32 {
        self.top.min(self.bottom - self.height as i32)
    }
}

pub struct Session {
    region: RecordingRegion,
    preview: Mutex<PreviewLayout>,
    stitch: Mutex<Option<Stitch>>,
    running: AtomicBool,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    error: Mutex<Option<String>>,
    #[cfg(target_os = "macos")]
    source: Mutex<platform::macos::ScrollSource>,
}

pub fn cleanup(app: &AppHandle) {
    if let Some(session) = app.state::<AppState>().scroll_capture.lock().take() {
        // Window destruction runs on the UI thread. Stop and join off-thread.
        tauri::async_runtime::spawn_blocking(move || session.stop());
    }
    if let Some(border) = app.get_webview_window(BORDER) {
        let _ = border.destroy();
    }
}

fn session(app: &AppHandle) -> Result<Arc<Session>, String> {
    app.state::<AppState>()
        .scroll_capture
        .lock()
        .clone()
        .ok_or_else(|| tr("截图会话已失效", "Capture session expired").to_string())
}

#[tauri::command]
pub async fn start_scroll_capture(
    app: AppHandle,
    session_id: String,
    region: RecordingRegion,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let screen = capture::get_capture_session(state.clone(), session_id.clone())?;
    let x = i64::from(region.x) - i64::from(screen.display_x);
    let y = i64::from(region.y) - i64::from(screen.display_y);
    if screen.mode != "screenshot"
        || x < 0
        || y < 0
        || x + i64::from(region.width) > i64::from(screen.width)
        || y + i64::from(region.height) > i64::from(screen.height)
        || region.width < 96
        || region.height < 256
    {
        return Err(tr(
            "请在屏幕内选择至少 96 × 256 像素的区域",
            "Select at least 96 × 256 pixels within one display",
        )
        .into());
    }
    if region.width > MAX_OUTPUT_EDGE
        || region.height > MAX_OUTPUT_EDGE
        || region.width > MAX_PIXELS / region.height
    {
        return Err(tr("选区过大，请缩小截图区域", "Selection too large. Select a smaller area.").into());
    }
    let sf = screen.scale_factor.max(1.);
    let monitor = app
        .monitor_from_point(
            region.x as f64 + region.width as f64 / 2.,
            region.y as f64 + region.height as f64 / 2.,
        )
        .ok()
        .flatten();
    let (left, top, width, height) = monitor
        .as_ref()
        .map(|m| {
            let a = m.work_area();
            (a.position.x, a.position.y, a.size.width, a.size.height)
        })
        .unwrap_or((
            screen.display_x,
            screen.display_y,
            screen.width,
            screen.height,
        ));
    let gap = (10.0 * sf).round() as i32;
    let right = left + width as i32;
    let space_right = right - region.x - region.width as i32 - gap;
    let space_left = region.x - left - gap;
    let preferred = (264.0 * sf).round() as i32;
    let available = space_left.max(space_right);
    let bw = if available >= (190. * sf) as i32 {
        preferred.min(available)
    } else {
        preferred
    };
    let bx = if space_right >= bw {
        region.x + region.width as i32 + gap
    } else if space_left >= bw {
        region.x - gap - bw
    } else {
        right - gap - bw
    };
    let mut layout = PreviewLayout {
        x: bx,
        top: region.y.max(top + gap),
        bottom: top + height as i32 - gap,
        width: bw as u32,
        height: 0,
        max_height: (height as f64 * 0.82) as u32,
        scale: sf,
    };
    let bh = layout.height_for(region.width, region.height);
    layout.height = bh;
    let by = layout.y();
    {
        let mut active = state.scroll_capture.lock();
        if active.is_some() {
            return Err(tr("滚动截图进行中", "Scrolling capture is running").into());
        }
        *active = Some(Arc::new(Session {
            region: region.clone(),
            preview: Mutex::new(layout),
            stitch: Mutex::new(None),
            running: AtomicBool::new(false),
            worker: Mutex::new(None),
            error: Mutex::new(None),
            #[cfg(target_os = "macos")]
            source: Mutex::new(platform::macos::ScrollSource::new(
                screen.display_x,
                screen.display_y,
            )),
        }));
    }
    let setup = (|| -> Result<(), String> {
        recorder::show_region_border(&app, &region, sf, BORDER)?;
        let bar = WebviewWindowBuilder::new(
            &app,
            BAR,
            WebviewUrl::App("index.html?window=scroll-capture".into()),
        )
        .title("MortisBox Scroll Capture")
        .always_on_top(true)
        .skip_taskbar(true)
        .decorations(false)
        .resizable(false)
        .transparent(true)
        .shadow(false)
        .focused(false)
        .visible(false)
        .browser_accelerator_keys(false)
        .inner_size(bw as f64 / sf, bh as f64 / sf)
        .position(bx as f64 / sf, by as f64 / sf)
        .build()
        .map_err(|e| e.to_string())?;
        platform::exclude_window_from_capture(&bar);
        platform::set_window_physical_bounds(&bar, bx, by, bw as u32, bh, sf, true);
        if !capture::close_capture_session_internal(&app, &state, Some(&session_id)) {
            let _ = bar.destroy();
            return Err(tr("截图已取消", "Capture cancelled").into());
        }
        platform::show_window_no_activate(&bar);
        Ok(())
    })();
    if setup.is_err() {
        cleanup(&app);
    }
    setup
}

impl Session {
    // Sampling is independent of WebView timers, IPC and PNG encoding. There
    // is no frame queue: the worker compares each sample to the last good one.
    fn sample(
        &self,
        #[cfg(windows)] surface: &mut platform::windows::capture::ScrollSurface,
    ) -> Result<(bool, bool), String> {
        #[cfg(windows)]
        {
            let (data, stride) = surface.read()?;
            let (w, h) = (self.region.width, self.region.height);
            let samples = sample_rows(data, w as usize, stride);
            let frame = || packed_frame(data, stride, w, h);
            let mut current = self.stitch.lock();
            if let Some(stitch) = current.as_mut() {
                let before = (stitch.height(), stitch.viewport_top);
                stitch.observe(samples, MAX_PIXELS, frame)?;
                return Ok((stitch.limited, before != (stitch.height(), stitch.viewport_top)));
            }
            current.replace(Stitch::new(frame()));
            Ok((false, true))
        }
        #[cfg(target_os = "macos")]
        {
            let Some(frame) = self.source.lock().frame(&self.region)? else {
                return Ok((false, false));
            };
            let mut current = self.stitch.lock();
            if let Some(stitch) = current.as_mut() {
                let before = (stitch.height(), stitch.viewport_top);
                stitch.push(frame, MAX_PIXELS)?;
                return Ok((stitch.limited, before != (stitch.height(), stitch.viewport_top)));
            }
            current.replace(Stitch::new(frame));
            Ok((false, true))
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        Err("Unsupported platform".into())
    }

    fn start(self: &Arc<Self>) -> Result<(), String> {
        let mut worker = self.worker.lock();
        if worker.is_some() {
            return Ok(());
        }
        self.running.store(true, Ordering::Release);
        let weak = Arc::downgrade(self);
        *worker = Some(
            std::thread::Builder::new()
                .name("scroll-capture".into())
                .spawn(move || {
                    let mut idle_samples = 0u8;
                    let mut interval: Duration;
                    #[cfg(windows)]
                    let mut surface = {
                        let Some(s) = weak.upgrade() else {
                            return;
                        };
                        match platform::windows::capture::ScrollSurface::new(&s.region) {
                            Ok(surface) => surface,
                            Err(e) => {
                                *s.error.lock() = Some(e);
                                return;
                            }
                        }
                    };
                    while let Some(s) = weak.upgrade() {
                        if !s.running.load(Ordering::Acquire) {
                            break;
                        }
                        let start = Instant::now();
                        match s.sample(
                            #[cfg(windows)]
                            &mut surface,
                        ) {
                            Ok((limited, changed)) => {
                                if limited {
                                    break;
                                }
                                if changed {
                                    idle_samples = 0;
                                    interval = ACTIVE_FRAME_INTERVAL;
                                } else {
                                    idle_samples = idle_samples.saturating_add(1);
                                    interval = if idle_samples >= 8 {
                                        IDLE_FRAME_INTERVAL
                                    } else {
                                        BASE_FRAME_INTERVAL
                                    };
                                }
                            }
                            Err(err) => {
                                *s.error.lock() = Some(err);
                                break;
                            }
                        }
                        drop(s);
                        std::thread::park_timeout(interval.saturating_sub(start.elapsed()));
                    }
                    #[cfg(target_os = "macos")]
                    if let Some(s) = weak.upgrade() {
                        s.source.lock().stop();
                    }
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(())
    }

    fn stop(&self) {
        let mut worker = self.worker.lock();
        self.running.store(false, Ordering::Release);
        if let Some(thread) = worker.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }

    fn snapshot(&self) -> Result<Option<Progress>, String> {
        let (mut progress, thumb) = {
            let mut guard = self.stitch.lock();
            let Some(stitch) = guard.as_mut() else {
                return Ok(None);
            };
            (stitch.progress(), stitch.thumbnail())
        };
        // Compress after releasing the stitch lock so subsequent frames can proceed.
        if let Some(thumb) = thumb {
            let mut png = Vec::new();
            PngEncoder::new(&mut png)
                .write_image(
                    thumb.as_raw(),
                    thumb.width(),
                    thumb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(|e| e.to_string())?;
            progress.preview = Some(base64::engine::general_purpose::STANDARD.encode(png));
        }
        Ok(Some(progress))
    }
}

#[tauri::command]
pub async fn poll_scroll_capture(app: AppHandle) -> Result<Option<Progress>, String> {
    let s = session(&app)?;
    if !s.running.load(Ordering::Acquire) {
        if let Some(border) = app.get_webview_window(BORDER) {
            platform::show_window_no_activate(&border);
        }
    }
    tauri::async_runtime::spawn_blocking(move || {
        s.start()?;
        let error = s.error.lock().take();
        if let Some(err) = error {
            s.stop();
            return Err(err);
        }
        let progress = s.snapshot()?;
        if let Some(p) = progress.as_ref().filter(|p| p.preview.is_some()) {
            let mut layout = s.preview.lock();
            let height = layout.height_for(p.width, p.height);
            if height != layout.height {
                layout.height = height;
                if let Some(bar) = app.get_webview_window(BAR) {
                    platform::set_window_physical_bounds(
                        &bar,
                        layout.x,
                        layout.y(),
                        layout.width,
                        height,
                        layout.scale,
                        true,
                    );
                }
            }
        }
        Ok(progress)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn edit_scroll_capture(app: AppHandle) -> Result<(), String> {
    let s = session(&app)?;
    let state = app.state::<AppState>();
    // Reserve one slot through encoding. Only the editor consumes a waiting image.
    let mut pending = state.pending_scroll_png.lock().await;
    if pending.is_some() {
        return Err(tr("请先完成当前图片编辑", "Finish editing the current image first").into());
    }
    if let Some(border) = app.get_webview_window(BORDER) {
        platform::hide_window_native(&border);
    }
    let png = tauri::async_runtime::spawn_blocking(move || {
        s.stop();
        let mut guard = s.stitch.lock();
        let stitched = guard
            .as_mut()
            .ok_or_else(|| tr("尚未截图", "No image yet").to_string())?;
        stitched.encode_png()
    })
    .await
    .map_err(|e| e.to_string())??;
    *pending = Some(png);
    drop(pending);
    crate::show_or_rebuild_main_window(&app);
    let _ = app.emit_to("main", "scroll-image-ready", ());
    Ok(())
}

#[tauri::command]
pub async fn take_scroll_capture_png(app: AppHandle) -> tauri::ipc::Response {
    let state = app.state::<AppState>();
    let png = state.pending_scroll_png.lock().await.take();
    tauri::ipc::Response::new(png.unwrap_or_default())
}

#[tauri::command]
pub async fn copy_scroll_capture(app: AppHandle) -> Result<(), String> {
    let s = session(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        s.stop();
        let guard = s.stitch.lock();
        guard
            .as_ref()
            .ok_or_else(|| tr("尚未截图", "No image yet").to_string())?
            .copy()
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn page(x: u32, y: u32) -> Rgb<u8> {
        let a = (x * 197 + y * 773 + x * y * 7).wrapping_mul(2654435761);
        Rgb([(a >> 24) as u8, (a >> 17) as u8, (a >> 12) as u8])
    }
    fn frame(top: u32) -> RgbImage {
        RgbImage::from_fn(197, 301, |x, y| {
            if y < 32 {
                Rgb([23, 42, 56])
            } else if y >= 270 {
                Rgb([170, 140, 140])
            } else {
                page(x, top + y)
            }
        })
    }
    fn full(s: &Stitch) -> Vec<u8> {
        [s.prefix.as_slice(), s.tail()].concat()
    }
    #[test]
    fn preview_grows_then_fits_within_the_work_area() {
        let mut layout = PreviewLayout {
            x: 0,
            top: 520,
            bottom: 900,
            width: 396,
            height: 0,
            max_height: 720,
            scale: 1.5,
        };
        assert_eq!(layout.height_for(1280, 600), 234);
        assert_eq!(layout.height_for(1280, 1500), 504);
        layout.height = layout.height_for(1280, 12000);
        assert_eq!(layout.height, 720);
        assert_eq!(layout.y(), 180);
    }

    #[test]
    fn stitches_exact_rows_and_fixed_bars_once() {
        let mut s = Stitch::new(frame(0));
        for top in [1, 36, 109, 110, 248, 418] {
            let p = s.push(frame(top), MAX_PIXELS).unwrap();
            assert_eq!(p.height, 301 + top);
            assert!(s.thumbnail().is_some());
            assert!(s.thumbnail().is_none());
            let expected = RgbImage::from_fn(197, 301 + top, |x, y| {
                if y < 32 {
                    Rgb([23, 42, 56])
                } else if y >= 270 + top {
                    Rgb([170, 140, 140])
                } else {
                    page(x, y)
                }
            });
            assert!(full(&s) == expected.into_raw());
        }
    }
    #[test]
    fn preview_and_png_use_rgb_and_preserve_native_strips() {
        let mut s = Stitch::new(frame(0));
        s.push(frame(135), MAX_PIXELS).unwrap();
        let original = full(&s);
        let preview = s.thumbnail().unwrap();
        let png = s.encode_png().unwrap();
        let decoded = image::load_from_memory(&png).unwrap().into_rgb8();
        assert_eq!(preview, decoded);
        for (pixel, source) in decoded.pixels().zip(original.chunks_exact(3)) {
            #[cfg(windows)]
            assert_eq!(pixel.0, [source[2], source[1], source[0]]);
            #[cfg(not(windows))]
            assert_eq!(pixel.0, source);
        }
        assert!(original == full(&s));
    }

    #[test]
    fn padded_input_is_packed_only_for_accepted_motion() {
        let mut s = Stitch::new(frame(0));
        let next = frame(70);
        let mut data = Vec::new();
        for row in next.as_raw().chunks_exact(591) {
            data.extend_from_slice(row);
            data.push(0);
        }
        assert_eq!(sample_rows(&data, 197, 592), rows(&next));
        let samples = rows(&next);
        s.observe(samples.clone(), MAX_PIXELS, || {
            packed_frame(&data, 592, 197, 301)
        })
        .unwrap();
        assert_eq!(s.frame, next);
        s.observe(samples.clone(), MAX_PIXELS, || panic!("idle copy"))
            .unwrap();
        assert_eq!(s.height(), 371);
    }

    #[test]
    fn fast_scroll_uses_short_overlaps_without_skipping_rows() {
        let mut s = Stitch::new(RgbImage::from_fn(197, 600, page));
        for top in [480, 901, 1367, 1817] {
            let next = RgbImage::from_fn(197, 600, |x, y| page(x, y + top));
            assert_eq!(s.push(next, MAX_PIXELS).unwrap().height, top + 600);
        }
        assert!(full(&s) == RgbImage::from_fn(197, 2417, page).into_raw());
        let jump = RgbImage::from_fn(197, 600, |x, y| page(x, y + 2317));
        assert_eq!(s.push(jump, MAX_PIXELS).unwrap().status, "lost");
    }

    #[test]
    fn rejects_reverse_jumps_and_recovers() {
        let mut s = Stitch::new(frame(110));
        assert!(s.thumbnail().is_some());
        s.push(frame(110), MAX_PIXELS).unwrap();
        assert!(s.thumbnail().is_none());
        for top in [50, 800] {
            assert_eq!(s.push(frame(top), MAX_PIXELS).unwrap().status, "lost");
            assert!(full(&s) == frame(110).into_raw());
        }
        assert_eq!(s.push(frame(158), MAX_PIXELS).unwrap().height, 349);
    }
    #[test]
    fn tracks_viewport_back_through_captured_content_without_joining_it_twice() {
        let mut s = Stitch::new(frame(0));
        for top in [80, 195, 305, 432] {
            let p = s.push(frame(top), MAX_PIXELS).unwrap();
            assert_eq!(p.viewport_top, Some(top));
            assert_eq!(p.viewport_height, 301);
        }
        let before = full(&s);
        for top in [340, 220, 96, 0, 119, 246, 305, 432] {
            let p = s.push(frame(top), MAX_PIXELS).unwrap();
            assert_eq!(p.viewport_top, Some(top));
            assert_eq!(p.status, "ready");
            assert_eq!(full(&s), before);
        }
        assert_eq!(s.push(frame(491), MAX_PIXELS).unwrap().height, 792);
        assert_eq!(s.push(frame(1200), MAX_PIXELS).unwrap().viewport_top, None);
    }
    #[test]
    fn limit_does_not_discard_last_good_frame() {
        let mut s = Stitch::new(frame(0));
        let cap = 197 * 401;
        assert_eq!(s.push(frame(75), cap).unwrap().status, "ready");
        let before = full(&s);
        assert_eq!(s.push(frame(105), cap).unwrap().status, "limit");
        assert!(full(&s) == before);
        let mut s = Stitch::new(frame(0));
        assert_eq!(s.push(frame(100), cap).unwrap().status, "limit");
        assert_eq!(s.height(), 401);
    }
    #[test]
    fn rejects_ambiguous_patterns_and_featureless_content() {
        let repeated = |dy| rows(&RgbImage::from_fn(197, 301, |x, y| page(x, (y + dy) % 24)));
        assert_eq!(motion(&repeated(0), &repeated(7)), Motion::Uncertain);
        assert_eq!(
            motion(&[[0; COLS]; 301], &[[255; COLS]; 301]),
            Motion::Uncertain
        );
    }
    #[test]
    fn rejects_a_jump_to_similar_list_rows() {
        // Same template and line spacing, different identifiers in each row.
        let list = |top| {
            rows(&RgbImage::from_fn(640, 640, |x, y| {
                let line = (y + top) / 34;
                let row = (y + top) % 34;
                let column = if x > 350 && x < 430 { line } else { line % 4 };
                if row < 16 && x < 520 && page(x, column * 34 + row)[0] < 85 {
                    Rgb([25; 3])
                } else {
                    Rgb([250; 3])
                }
            }))
        };
        let old = list(99);
        assert_eq!(motion(&old, &list(99 + 97)), Motion::Down(97));
        assert_eq!(motion(&old, &list(99 + 800)), Motion::Uncertain);
    }

    #[test]
    fn sparse_text_and_minor_animation() {
        let text = |top| {
            rows(&RgbImage::from_fn(640, 480, |x, y| {
                if x < 35 && y > 150 && y < 190 {
                    return page(x, y + top * 3);
                }
                let y = y + top;
                if x < 400 && y % 24 < 13 && x % 10 < 8 && page(x, y)[0] < 85 {
                    Rgb([25; 3])
                } else {
                    Rgb([250; 3])
                }
            }))
        };
        for d in [2, 24, 107, 200] {
            assert_eq!(motion(&text(0), &text(d)), Motion::Down(d));
        }
    }
}
