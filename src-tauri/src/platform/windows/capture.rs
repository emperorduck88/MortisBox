use crate::models::CaptureWindowRect;
use crate::platform::CapturedScreen;
use std::ffi::OsString;
use std::mem::size_of;
use std::os::windows::ffi::OsStringExt;
use windows::Win32::Foundation::{BOOL, HANDLE, HWND, LPARAM, POINT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
    GdiFlush, GetDC, GetDIBits, GetMonitorInfoW, MonitorFromPoint, ReleaseDC, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetCursorPos, GetSystemMetrics, GetWindowLongW, GetWindowTextW, IsIconic,
    IsWindowVisible, GWL_EXSTYLE, SM_CXSCREEN, SM_CYSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    WS_EX_TOOLWINDOW,
};

fn cursor_display_gdi_name() -> Option<(String, POINT)> {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return None;
        }
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if hmon.is_invalid() {
            return None;
        }
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut _ as *mut _).as_bool() {
            return None;
        }
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let gdi_name = wide_buf_to_string(&info.szDevice, len);
        Some((gdi_name, pt))
    }
}

fn display_geometry(display_id: Option<&str>) -> (i32, i32, i32, i32, f64) {
    let displays = super::list_displays().unwrap_or_default();
    let matched = if let Some(id) = display_id {
        displays.iter().find(|d| d.id == id)
    } else if let Some((gdi_name, pt)) = cursor_display_gdi_name() {
        displays
            .iter()
            .find(|d| !gdi_name.is_empty() && d.id == gdi_name)
            .or_else(|| {
                displays.iter().find(|d| {
                    pt.x >= d.x
                        && pt.x < d.x + (d.width as i32)
                        && pt.y >= d.y
                        && pt.y < d.y + (d.height as i32)
                })
            })
    } else {
        None
    };

    if let Some(d) = matched
        .or_else(|| displays.iter().find(|d| d.is_primary))
        .or_else(|| displays.first())
    {
        (d.x, d.y, d.width as i32, d.height as i32, d.scale_factor)
    } else {
        unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXSCREEN).max(1),
                GetSystemMetrics(SM_CYSCREEN).max(1),
                1.0,
            )
        }
    }
}

/// Ultra-fast zero-compression in-memory 24-bit BMP capture (~10-20ms even on 4K displays).
/// Avoids pixel-by-pixel RGBA loops, PNG zlib compression, and temporary disk I/O.
pub fn capture_display_screen_bmp(
    display_id: Option<&str>,
) -> Result<(CapturedScreen, Vec<u8>, &'static str, &'static str), String> {
    let (x, y, width, height, scale) = display_geometry(display_id);
    let buf = capture_rect_bmp(x, y, width, height)?;
    Ok((
        CapturedScreen {
            width: width as u32,
            height: height as u32,
            scale_factor: scale,
            display_x: x,
            display_y: y,
        },
        buf,
        "bmp",
        "image/bmp",
    ))
}

// Created, used and dropped on the sampling thread. GDI writes directly to
// a reusable top-down buffer, so unchanged screens need no full-frame copy.
pub struct ScrollSurface {
    screen: HDC,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    region: crate::models::RecordingRegion,
    stride: usize,
}

impl ScrollSurface {
    pub fn new(region: &crate::models::RecordingRegion) -> Result<Self, String> {
        let mut surface = Self {
            screen: unsafe { GetDC(None) },
            dc: HDC::default(),
            bitmap: HBITMAP::default(),
            previous: HGDIOBJ::default(),
            bits: std::ptr::null_mut(),
            region: region.clone(),
            stride: (region.width as usize * 3 + 3) & !3,
        };
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: region.width as i32,
                biHeight: -(region.height as i32),
                biPlanes: 1,
                biBitCount: 24,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let error = || {
            crate::state::tr("无法初始化滚动截图", "Cannot initialize scrolling capture")
                .to_string()
        };
        unsafe {
            if surface.screen.is_invalid() {
                return Err(error());
            }
            surface.dc = CreateCompatibleDC(surface.screen);
            if surface.dc.is_invalid() {
                return Err(error());
            }
            let mut ptr = std::ptr::null_mut();
            surface.bitmap = CreateDIBSection(
                surface.screen,
                &info,
                DIB_RGB_COLORS,
                &mut ptr,
                HANDLE::default(),
                0,
            )
            .map_err(|e| e.to_string())?;
            surface.bits = ptr.cast();
            if surface.bits.is_null() {
                return Err(error());
            }
            surface.previous = SelectObject(surface.dc, surface.bitmap);
            if surface.previous.is_invalid() {
                return Err(error());
            }
        }
        Ok(surface)
    }

    pub fn read(&mut self) -> Result<(&[u8], usize), String> {
        let r = &self.region;
        unsafe {
            BitBlt(
                self.dc,
                0,
                0,
                r.width as i32,
                r.height as i32,
                self.screen,
                r.x,
                r.y,
                SRCCOPY | CAPTUREBLT,
            )
            .map_err(|e| e.to_string())?;
            if !GdiFlush().as_bool() {
                return Err(crate::state::tr("屏幕位图抓取失败", "Screen capture failed").into());
            }
            // DIB rows are DWORD aligned. The borrow ends before the next BitBlt.
            Ok((
                std::slice::from_raw_parts(self.bits, self.stride * r.height as usize),
                self.stride,
            ))
        }
    }
}

impl Drop for ScrollSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_invalid() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap);
            }
            if !self.dc.is_invalid() {
                let _ = DeleteDC(self.dc);
            }
            if !self.screen.is_invalid() {
                ReleaseDC(None, self.screen);
            }
        }
    }
}

fn capture_rect_bmp(x: i32, y: i32, width: i32, height: i32) -> Result<Vec<u8>, String> {
    let row_stride = ((width as usize) * 3 + 3) & !3;
    let pixel_bytes_len = row_stride * (height as usize);
    let total_size = 54 + pixel_bytes_len;

    let mut buf = vec![0u8; total_size];

    // 14-byte BITMAPFILEHEADER
    buf[0] = b'B';
    buf[1] = b'M';
    buf[2..6].copy_from_slice(&(total_size as u32).to_le_bytes());
    buf[10..14].copy_from_slice(&54u32.to_le_bytes());

    // 40-byte BITMAPINFOHEADER (bottom-up 24-bit BGR, universally decoded by WebView2/WKWebView)
    buf[14..18].copy_from_slice(&40u32.to_le_bytes());
    buf[18..22].copy_from_slice(&width.to_le_bytes());
    buf[22..26].copy_from_slice(&height.to_le_bytes());
    buf[26..28].copy_from_slice(&1u16.to_le_bytes()); // biPlanes
    buf[28..30].copy_from_slice(&24u16.to_le_bytes()); // biBitCount = 24
    buf[34..38].copy_from_slice(&(pixel_bytes_len as u32).to_le_bytes());

    capture_pixels(x, y, width, height, &mut buf[54..])?;
    Ok(buf)
}

fn capture_pixels(
    x: i32,
    y: i32,
    width: i32,
    dib_height: i32,
    pixels: &mut [u8],
) -> Result<(), String> {
    let height = dib_height.abs();
    assert_eq!(
        pixels.len(),
        ((width as usize * 3 + 3) & !3) * height as usize
    );
    unsafe {
        let hdc_screen = GetDC(None);
        if hdc_screen.is_invalid() {
            return Err(crate::state::tr(
                "无法获取屏幕绘制上下文 (GetDC)",
                "Failed to acquire screen device context (GetDC)",
            )
            .into());
        }
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let hbm = CreateCompatibleBitmap(hdc_screen, width, height);
        let old_obj = SelectObject(hdc_mem, hbm);

        let blt_ok = BitBlt(
            hdc_mem,
            0,
            0,
            width,
            height,
            hdc_screen,
            x,
            y,
            SRCCOPY | CAPTUREBLT,
        )
        .is_ok();

        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = width;
        bmi.bmiHeader.biHeight = dib_height;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 24;
        bmi.bmiHeader.biCompression = BI_RGB.0;

        SelectObject(hdc_mem, old_obj);
        let lines = if blt_ok {
            GetDIBits(
                hdc_mem,
                hbm,
                0,
                height as u32,
                Some(pixels.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        let _ = DeleteObject(hbm);
        let _ = DeleteDC(hdc_mem);
        ReleaseDC(None, hdc_screen);

        if lines != height {
            return Err(crate::state::tr(
                "屏幕位图抓取失败 (GetDIBits)",
                "Failed to capture screen bitmap (GetDIBits)",
            )
            .into());
        }
    }

    Ok(())
}

fn wide_buf_to_string(buf: &[u16], len: usize) -> String {
    let actual = len.min(buf.len());
    OsString::from_wide(&buf[..actual])
        .to_string_lossy()
        .trim()
        .to_string()
}

/// Enumerate visible top-level windows on the captured display in front-to-back Z-order
/// using DWM extended frame bounds (excluding invisible drop shadows and cloaked UWP apps),
/// plus the current cursor position relative to the display origin.
pub fn list_capture_windows(
    display_x: i32,
    display_y: i32,
    display_w: u32,
    display_h: u32,
) -> (Vec<CaptureWindowRect>, Option<(i32, i32)>) {
    struct EnumCtx {
        display_x: i32,
        display_y: i32,
        display_w: i32,
        display_h: i32,
        windows: Vec<CaptureWindowRect>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut EnumCtx);

        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }

        if super::is_window_cloaked(hwnd) {
            return BOOL(1);
        }

        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if super::is_transparent_clickthrough_layered(hwnd, ex_style) {
            return BOOL(1);
        }

        let class_name = super::get_window_class_name(hwnd);
        if super::is_ignored_system_class_name(&class_name, true) {
            return BOOL(1);
        }

        let mut title_buf = [0u16; 256];
        let title_len = GetWindowTextW(hwnd, &mut title_buf) as usize;
        let title = wide_buf_to_string(&title_buf, title_len);

        // Exclude our own capture overlay & recording frame windows
        if matches!(
            title.as_str(),
            "MortisBox Capture" | "MortisBox Region Frame"
        ) {
            return BOOL(1);
        }

        let is_taskbar = matches!(
            class_name.as_str(),
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        );

        // Skip untitled tool windows (IME popups, Chromium helper windows, hidden drag hosts)
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && title.is_empty() && !is_taskbar {
            return BOOL(1);
        }

        let Some(rect) = super::get_window_frame_rect(hwnd) else {
            return BOOL(1);
        };

        let disp_right = ctx.display_x + ctx.display_w;
        let disp_bottom = ctx.display_y + ctx.display_h;
        let left = rect.left.max(ctx.display_x);
        let top = rect.top.max(ctx.display_y);
        let right = rect.right.min(disp_right);
        let bottom = rect.bottom.min(disp_bottom);
        let w = right - left;
        let h = bottom - top;

        if w < 24 || h < 24 {
            return BOOL(1);
        }

        let rel_x = left - ctx.display_x;
        let rel_y = top - ctx.display_y;
        let uw = w as u32;
        let uh = h as u32;

        // Avoid pushing duplicate identical bounds from stacked wrapper windows
        if ctx
            .windows
            .iter()
            .any(|existing| existing.x == rel_x && existing.y == rel_y && existing.width == uw && existing.height == uh)
        {
            return BOOL(1);
        }

        ctx.windows.push(CaptureWindowRect {
            x: rel_x,
            y: rel_y,
            width: uw,
            height: uh,
            title,
        });

        BOOL(1)
    }

    let mut ctx = EnumCtx {
        display_x,
        display_y,
        display_w: display_w as i32,
        display_h: display_h as i32,
        windows: Vec::with_capacity(32),
    };

    let cursor = unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut EnumCtx as isize));
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok()
            && pt.x >= display_x
            && pt.x < display_x + (display_w as i32)
            && pt.y >= display_y
            && pt.y < display_y + (display_h as i32)
        {
            Some((pt.x - display_x, pt.y - display_y))
        } else {
            None
        }
    };

    // Append full-display fallback at lowest Z-order so hovering empty desktop highlights the whole screen
    if !ctx
        .windows
        .iter()
        .any(|w| w.x == 0 && w.y == 0 && w.width == display_w && w.height == display_h)
    {
        ctx.windows.push(CaptureWindowRect {
            x: 0,
            y: 0,
            width: display_w,
            height: display_h,
            title: String::new(),
        });
    }

    (ctx.windows, cursor)
}
