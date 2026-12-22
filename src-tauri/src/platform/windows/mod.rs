pub mod capture;
pub mod clipboard;
pub mod deskpin;
pub mod ocr;
pub mod proxy;
pub mod recorder;

use crate::models::{DisplayInfo, PermissionItem, PlatformPermissions};
use std::collections::HashMap;
use std::ffi::OsString;
use std::mem::size_of;
use std::os::windows::ffi::OsStringExt;
use std::process::Command;
use tauri::WebviewWindow;
use windows::core::PCWSTR;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
    DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{BOOL, CloseHandle, ERROR_SUCCESS, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, DEVMODEW, ENUM_CURRENT_SETTINGS,
    HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, GetAncestor, GetClassNameW, GetForegroundWindow,
    GetWindowThreadProcessId, IsIconic, SetForegroundWindow, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindow, ASFW_ANY, GA_ROOT, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE,
};

struct ActiveDisplayMeta {
    friendly_name: String,
    refresh_hz: u32,
}

fn wide_slice_to_string(slice: &[u16]) -> String {
    let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    OsString::from_wide(&slice[..len])
        .to_string_lossy()
        .trim()
        .to_string()
}

/// Normalize fractional refresh rates (e.g. 59.94 -> 60, 143.98 -> 144, 164.8 -> 165, 239.76 -> 240).
fn normalize_refresh_hz(raw: f64) -> u32 {
    if !raw.is_finite() || raw <= 1.0 {
        return 0;
    }
    let rounded = raw.round() as u32;
    match rounded {
        59 => 60,
        119 => 120,
        143 => 144,
        164 => 165,
        179 => 180,
        239 => 240,
        359 => 360,
        other => other,
    }
}

/// Query Windows CCD (QueryDisplayConfig) for active monitors' real EDID model names
/// (e.g. "P2512S", "内置屏幕") and exact rational refresh rates keyed by GDI device name.
fn query_active_display_meta() -> HashMap<String, ActiveDisplayMeta> {
    let mut grouped: HashMap<String, Vec<(String, u32)>> = HashMap::new();

    unsafe {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            != ERROR_SUCCESS
            || path_count == 0
        {
            return HashMap::new();
        }

        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        ) != ERROR_SUCCESS
        {
            return HashMap::new();
        }

        for path in &paths[..path_count as usize] {
            let mut src_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src_name.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src_name.header.adapterId = path.sourceInfo.adapterId;
            src_name.header.id = path.sourceInfo.id;

            if DisplayConfigGetDeviceInfo(&mut src_name.header) != 0 {
                continue;
            }
            let gdi_name = wide_slice_to_string(&src_name.viewGdiDeviceName);
            if gdi_name.is_empty() {
                continue;
            }

            let mut tgt_name = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            tgt_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tgt_name.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            tgt_name.header.adapterId = path.targetInfo.adapterId;
            tgt_name.header.id = path.targetInfo.id;

            let mut friendly = String::new();
            if DisplayConfigGetDeviceInfo(&mut tgt_name.header) == 0 {
                friendly = wide_slice_to_string(&tgt_name.monitorFriendlyDeviceName);
            }
            if friendly.is_empty() {
                let tech = path.targetInfo.outputTechnology;
                if tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
                    || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
                    || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
                {
                    friendly = crate::state::tr("内置屏幕", "Built-in Display").to_string();
                }
            }

            let num = path.targetInfo.refreshRate.Numerator;
            let den = path.targetInfo.refreshRate.Denominator;
            let exact_hz = if den > 0 {
                normalize_refresh_hz((num as f64) / (den as f64))
            } else {
                0
            };

            grouped
                .entry(gdi_name)
                .or_default()
                .push((friendly, exact_hz));
        }
    }

    let mut out = HashMap::new();
    for (gdi_name, entries) in grouped {
        let mut names: Vec<String> = Vec::new();
        let mut best_hz = 0u32;
        for (name, hz) in entries {
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
            if hz > best_hz {
                best_hz = hz;
            }
        }
        out.insert(
            gdi_name,
            ActiveDisplayMeta {
                friendly_name: names.join(" + "),
                refresh_hz: best_hz,
            },
        );
    }
    out
}

pub fn list_displays() -> Result<Vec<DisplayInfo>, String> {
    struct EnumCtx {
        list: Vec<DisplayInfo>,
        meta: HashMap<String, ActiveDisplayMeta>,
    }

    unsafe extern "system" fn enum_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let ctx = &mut *(data.0 as *mut EnumCtx);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut _ as *mut _).as_bool() {
            let mut dev = DEVMODEW {
                dmSize: size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            let device_name = PCWSTR(info.szDevice.as_ptr());
            let _ = EnumDisplaySettingsW(device_name, ENUM_CURRENT_SETTINGS, &mut dev);

            let mut dpi_x = 96u32;
            let mut dpi_y = 96u32;
            let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);

            let gdi_name = wide_slice_to_string(&info.szDevice);
            let rc = info.monitorInfo.rcMonitor;
            let width = if dev.dmPelsWidth > 0 {
                dev.dmPelsWidth
            } else {
                (rc.right - rc.left).unsigned_abs()
            };
            let height = if dev.dmPelsHeight > 0 {
                dev.dmPelsHeight
            } else {
                (rc.bottom - rc.top).unsigned_abs()
            };

            let fallback_hz = if dev.dmDisplayFrequency > 1 {
                normalize_refresh_hz(dev.dmDisplayFrequency as f64)
            } else {
                60
            };

            let (friendly_name, refresh_hz) = if let Some(m) = ctx.meta.get(&gdi_name) {
                let label = if m.friendly_name.is_empty() {
                    format!("{} {}", crate::state::tr("显示器", "Display"), ctx.list.len() + 1)
                } else {
                    m.friendly_name.clone()
                };
                let hz = if m.refresh_hz > 1 {
                    m.refresh_hz
                } else {
                    fallback_hz
                };
                (label, hz)
            } else {
                (
                    format!("{} {}", crate::state::tr("显示器", "Display"), ctx.list.len() + 1),
                    fallback_hz,
                )
            };

            ctx.list.push(DisplayInfo {
                id: gdi_name,
                name: friendly_name,
                x: rc.left,
                y: rc.top,
                width,
                height,
                scale_factor: (dpi_x as f64) / 96.0,
                refresh_rate_hz: refresh_hz.max(30),
                is_primary: (info.monitorInfo.dwFlags & 1) != 0,
            });
        }
        BOOL(1)
    }

    let mut ctx = EnumCtx {
        list: Vec::new(),
        meta: query_active_display_meta(),
    };
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(enum_proc),
            LPARAM(&mut ctx as *mut _ as isize),
        );
    }
    // Always place primary display first
    ctx.list.sort_by_key(|a| std::cmp::Reverse(a.is_primary));
    Ok(ctx.list)
}

pub fn get_frontmost_app_name() -> Option<String> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let path_str = OsString::from_wide(&buf[..len as usize])
            .to_string_lossy()
            .to_string();
        std::path::Path::new(&path_str)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
    }
}

/// Atomically move and resize a window in physical screen pixels on Windows.
/// Re-applies once if crossing monitors with different DPI triggers WM_DPICHANGED resizing.
pub fn set_window_physical_bounds(
    win: &WebviewWindow,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    topmost: bool,
) {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, SWP_NOZORDER};
    if let Ok(hwnd_raw) = win.hwnd() {
        let w = width.max(1) as i32;
        let h = height.max(1) as i32;
        let (insert_after, flags) = if topmost {
            (HWND_TOPMOST, SWP_NOACTIVATE)
        } else {
            (HWND::default(), SWP_NOACTIVATE | SWP_NOZORDER)
        };
        unsafe {
            let hwnd = HWND(hwnd_raw.0 as _);
            let _ = SetWindowPos(hwnd, insert_after, x, y, w, h, flags);
            let mut rc = RECT::default();
            if GetWindowRect(hwnd, &mut rc).is_ok()
                && (rc.left != x
                    || rc.top != y
                    || (rc.right - rc.left) != w
                    || (rc.bottom - rc.top) != h)
            {
                let _ = SetWindowPos(hwnd, insert_after, x, y, w, h, flags);
            }
        }
    }
}

pub fn exclude_window_from_capture(win: &WebviewWindow) {
    if let Ok(hwnd_raw) = win.hwnd() {
        unsafe {
            let hwnd = HWND(hwnd_raw.0 as _);
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
    }
}

fn set_window_cloaked(hwnd: HWND, cloaked: bool) {
    let val: BOOL = if cloaked { BOOL(1) } else { BOOL(0) };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            (&val as *const BOOL).cast(),
            size_of::<BOOL>() as u32,
        );
    }
}

/// Make a freshly created popup window "visible" to WebView2/Chromium so it paints its first GPU
/// frame immediately, while DWM cloaking keeps both the window and its native shadow 100% invisible
/// (and non-interactive) until `show_window_no_activate` reveals it.
pub fn prepare_window_cloaked_for_paint(win: &WebviewWindow) {
    if let Ok(hwnd_raw) = win.hwnd() {
        unsafe {
            let hwnd = HWND(hwnd_raw.0 as _);
            set_window_cloaked(hwnd, true);
            let _ = EnableWindow(hwnd, false);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

/// Show an auxiliary floating popup window without stealing keyboard focus from the active app.
pub fn show_window_no_activate(win: &WebviewWindow) {
    if let Ok(hwnd_raw) = win.hwnd() {
        unsafe {
            let hwnd = HWND(hwnd_raw.0 as _);
            let _ = EnableWindow(hwnd, true);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            set_window_cloaked(hwnd, false);
        }
    } else {
        let _ = win.show();
    }
}

/// Counterpart of `show_window_no_activate`: hide via raw Win32 so it mirrors how the window was shown
/// (tao never learned the window became visible, so `win.hide()` alone may be a no-op).
pub fn hide_window_native(win: &WebviewWindow) {
    if let Ok(hwnd_raw) = win.hwnd() {
        unsafe {
            let hwnd = HWND(hwnd_raw.0 as _);
            set_window_cloaked(hwnd, true);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
    let _ = win.hide();
}

/// Reliably bring a window to the Windows foreground even when triggered from a background hotkey
/// or async task, working with Windows foreground lock rules cleanly.
pub fn focus_window(win: &WebviewWindow) {
    let _ = win.unminimize();
    let _ = win.show();
    if let Ok(hwnd_raw) = win.hwnd() {
        unsafe {
            let hwnd = HWND(hwnd_raw.0 as _);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = AllowSetForegroundWindow(ASFW_ANY);

            let win_tid = GetWindowThreadProcessId(hwnd, None);
            let fg = GetForegroundWindow();
            let fg_tid = if !fg.0.is_null() {
                GetWindowThreadProcessId(fg, None)
            } else {
                0
            };
            let cur_tid = GetCurrentThreadId();
            let attach_fg = fg_tid != 0
                && fg_tid != cur_tid
                && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
            let attach_win = win_tid != 0
                && win_tid != cur_tid
                && win_tid != fg_tid
                && AttachThreadInput(cur_tid, win_tid, true).as_bool();

            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);

            if attach_win {
                let _ = AttachThreadInput(cur_tid, win_tid, false);
            }
            if attach_fg {
                let _ = AttachThreadInput(cur_tid, fg_tid, false);
            }
        }
    }
    let _ = win.set_focus();
}

/// Returns true if `win` is already actively in front of the user (owns foreground/child WebView2 focus,
/// or foreground is merely the Windows taskbar/desktop so no other app is covering it).
pub fn is_window_in_front(win: &WebviewWindow) -> bool {
    let Ok(hwnd_raw) = win.hwnd() else {
        return win.is_focused().unwrap_or(false);
    };
    unsafe {
        let target = HWND(hwnd_raw.0 as _);
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return true;
        }
        if fg == target || GetAncestor(fg, GA_ROOT) == target {
            return true;
        }
        // If user clicked the taskbar or desktop wallpaper, the window is still unobstructed on screen
        let mut cls_buf = [0u16; 64];
        let len = GetClassNameW(fg, &mut cls_buf) as usize;
        if len > 0 {
            let cls = wide_slice_to_string(&cls_buf[..len]);
            if matches!(
                cls.as_str(),
                "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW"
            ) {
                return true;
            }
        }
    }
    win.is_focused().unwrap_or(false)
}

pub fn check_permissions() -> PlatformPermissions {
    let ocr_ready = ocr::is_winrt_ocr_available();
    PlatformPermissions {
        platform: "windows".into(),
        items: vec![
            PermissionItem {
                key: "ocr_language".into(),
                label: crate::state::tr("Windows 系统离线 OCR 语言包", "Windows Offline OCR Language Pack").into(),
                granted: ocr_ready,
                required_for: crate::state::tr("截图零体积离线 OCR 文字提取", "Zero-footprint offline screenshot OCR").into(),
                hint: if ocr_ready {
                    crate::state::tr("已检测到可用系统 OCR 语言引擎", "System OCR language engine is ready").into()
                } else {
                    crate::state::tr(
                        "请前往「设置 → 时间和语言 → 语言」确认已安装中文/英文语言包",
                        "Check Settings → Time & Language → Language to ensure English/Chinese language packs are installed",
                    )
                    .into()
                },
            },
            PermissionItem {
                key: "microphone".into(),
                label: crate::state::tr("桌面应用麦克风访问权限", "Desktop Microphone Access").into(),
                granted: true,
                required_for: crate::state::tr("录音与录屏旁白", "Voice recording & narration").into(),
                hint: crate::state::tr(
                    "若录音无声音，请确认 Windows 隐私设置已允许桌面应用访问麦克风",
                    "If mic audio is silent, ensure desktop apps are allowed in Windows Privacy → Microphone",
                )
                .into(),
            },
        ],
    }
}

pub fn open_permission_settings(key: &str) -> Result<(), String> {
    let uri = match key {
        "ocr_language" => "ms-settings:regionlanguage",
        "microphone" => "ms-settings:privacy-microphone",
        _ => "ms-settings:privacy",
    };
    Command::new("cmd")
        .args(["/C", "start", "", uri])
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

// ==================== System Wake & Clock Change Listener ====================

static WAKE_CALLBACK: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();
static WAKE_LISTENER_TID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Listens for `WM_POWERBROADCAST` (sleep/hibernate resume) and `WM_TIMECHANGE` (manual/NTP clock jumps)
/// using a hidden top-level window (required because `HWND_MESSAGE` does not receive system broadcasts).
/// Zero polling, 0% idle CPU.
pub fn start_system_wake_listener<F>(on_wake: F)
where
    F: Fn() + Send + Sync + 'static,
{
    use std::sync::atomic::Ordering;
    use windows::core::w;
    use windows::Win32::Foundation::{HINSTANCE, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        RegisterClassW, TranslateMessage, MSG, WM_POWERBROADCAST, WM_TIMECHANGE, WNDCLASSW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    const PBT_APMRESUMESUSPEND: u32 = 0x0007;
    const PBT_APMRESUMEAUTOMATIC: u32 = 0x0012;

    if WAKE_CALLBACK.set(Box::new(on_wake)).is_err() {
        return;
    }

    let _ = std::thread::Builder::new()
        .name("mortisbox-win-wake".into())
        .spawn(|| unsafe {
            WAKE_LISTENER_TID.store(GetCurrentThreadId(), Ordering::SeqCst);

            let Ok(hmod) = GetModuleHandleW(None) else {
                WAKE_LISTENER_TID.store(0, Ordering::SeqCst);
                return;
            };
            let hinst = HINSTANCE(hmod.0);
            let class_name = w!("MortisBoxWakeSink");

            unsafe extern "system" fn wnd_proc(
                hwnd: HWND,
                msg: u32,
                wparam: WPARAM,
                lparam: LPARAM,
            ) -> LRESULT {
                match msg {
                    WM_POWERBROADCAST => {
                        let ev = wparam.0 as u32;
                        if ev == PBT_APMRESUMEAUTOMATIC || ev == PBT_APMRESUMESUSPEND {
                            if let Some(cb) = WAKE_CALLBACK.get() {
                                cb();
                            }
                        }
                        LRESULT(1)
                    }
                    WM_TIMECHANGE => {
                        if let Some(cb) = WAKE_CALLBACK.get() {
                            cb();
                        }
                        LRESULT(0)
                    }
                    _ => DefWindowProcW(hwnd, msg, wparam, lparam),
                }
            }

            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst,
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let Ok(hwnd) = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name,
                w!("MortisBoxWakeSink"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                hinst,
                None,
            ) else {
                WAKE_LISTENER_TID.store(0, Ordering::SeqCst);
                return;
            };

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let _ = DestroyWindow(hwnd);
            WAKE_LISTENER_TID.store(0, Ordering::SeqCst);
        });
}

pub fn stop_system_wake_listener() {
    use std::sync::atomic::Ordering;
    use windows::Win32::Foundation::WPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};

    let tid = WAKE_LISTENER_TID.swap(0, Ordering::SeqCst);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

/// Shared Win32 window frame & visibility helpers reused by DeskPin picker and Screenshot window detection.
pub(crate) unsafe fn get_window_frame_rect(hwnd: HWND) -> Option<RECT> {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

    let clamp_to_monitor = |mut rect: RECT| -> RECT {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if !mon.is_invalid() {
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(mon, &mut mi).as_bool() {
                let work = mi.rcMonitor;
                if rect.left < work.left && (work.left - rect.left) <= 16 {
                    rect.left = work.left;
                }
                if rect.top < work.top && (work.top - rect.top) <= 16 {
                    rect.top = work.top;
                }
                if rect.right > work.right && (rect.right - work.right) <= 16 {
                    rect.right = work.right;
                }
                if rect.bottom > work.bottom && (rect.bottom - work.bottom) <= 16 {
                    rect.bottom = work.bottom;
                }
            }
        }
        rect
    };

    let mut rect = RECT::default();
    let res = DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        &mut rect as *mut RECT as *mut _,
        size_of::<RECT>() as u32,
    );
    if res.is_ok() && rect.right > rect.left && rect.bottom > rect.top {
        return Some(clamp_to_monitor(rect));
    }
    if GetWindowRect(hwnd, &mut rect).is_ok() && rect.right > rect.left && rect.bottom > rect.top {
        return Some(clamp_to_monitor(rect));
    }
    None
}

pub(crate) unsafe fn is_window_cloaked(hwnd: HWND) -> bool {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    let mut cloaked: u32 = 0;
    let res = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut _,
        size_of::<u32>() as u32,
    );
    res.is_ok() && cloaked != 0
}

pub(crate) unsafe fn get_window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = GetClassNameW(hwnd, &mut buf) as usize;
    if len == 0 {
        return String::new();
    }
    wide_slice_to_string(&buf[..len])
}

pub(crate) fn is_ignored_system_class_name(class_name: &str, allow_taskbar: bool) -> bool {
    if !allow_taskbar && matches!(class_name, "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
        return true;
    }
    matches!(
        class_name,
        "Progman"
            | "WorkerW"
            | "NotifyIconOverflowWindow"
            | "Windows.UI.Core.CoreWindow"
            | "ForegroundStaging"
            | "ApplicationManager_DesktopShellWindow"
            | "ApplicationManager_ImmersiveShellWindow"
            | "MultitaskingViewFrame"
            | "TaskListThumbnailWnd"
            | "TopLevelWindowForOverflowXamlIsland"
            | "EdgeUiInputTopWndClass"
            | "DummyDWMListenerWindow"
            | "Shell_InputSwitchTopLevelWindow"
            | "tooltips_class32"
            | "ToolTip"
            | "MortisBoxDeskPinBorder"
            | "MortisBoxDeskPinPicker"
            | "MortisBoxDeskPinControl"
    )
}

pub(crate) unsafe fn is_transparent_clickthrough_layered(hwnd: HWND, ex_style: u32) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetLayeredWindowAttributes, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, WS_EX_LAYERED,
        WS_EX_TRANSPARENT,
    };

    if (ex_style & WS_EX_LAYERED.0) == 0 {
        return false;
    }
    if (ex_style & WS_EX_TRANSPARENT.0) != 0 {
        return true;
    }
    let mut alpha: u8 = 255;
    let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
    GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_ok()
        && (flags & LWA_ALPHA) != LAYERED_WINDOW_ATTRIBUTES_FLAGS(0)
        && alpha == 0
}
