use crate::platform::CapturedScreen;
use std::mem::size_of;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS,
    SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

fn display_geometry(display_id: Option<&str>) -> (i32, i32, i32, i32, f64) {
    let displays = super::list_displays().unwrap_or_default();
    if let Some(d) = display_id
        .and_then(|id| displays.iter().find(|d| d.id == id))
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
        bmi.bmiHeader.biHeight = height; // positive = bottom-up BMP matching header
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 24;
        bmi.bmiHeader.biCompression = BI_RGB.0;

        let lines = if blt_ok {
            GetDIBits(
                hdc_mem,
                hbm,
                0,
                height as u32,
                Some(buf[54..].as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        SelectObject(hdc_mem, old_obj);
        let _ = DeleteObject(hbm);
        let _ = DeleteDC(hdc_mem);
        ReleaseDC(None, hdc_screen);

        if lines == 0 {
            return Err(crate::state::tr(
                "屏幕位图抓取失败 (GetDIBits)",
                "Failed to capture screen bitmap (GetDIBits)",
            )
            .into());
        }
    }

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
