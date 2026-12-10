use crate::state::is_english;
use std::collections::HashMap;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{mpsc, OnceLock};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    BOOL, COLORREF, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateBitmap, CreateDIBSection, CreateSolidBrush, DeleteObject, EndPaint, FillRect,
    GetMonitorInfoW, InvalidateRect, MonitorFromWindow, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBRUSH, HDC, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyCursor, DestroyMenu, DestroyWindow, DispatchMessageW, EnumWindows, GetAncestor,
    GetClassNameW, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, KillTimer, LoadCursorW,
    PostMessageW, PostQuitMessage, RegisterClassW, SetCursor, SetForegroundWindow,
    SetLayeredWindowAttributes, SetTimer, SetWindowPos, ShowWindow, TrackPopupMenuEx,
    TranslateMessage, EVENT_SYSTEM_CAPTUREEND, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND,
    EVENT_SYSTEM_MOVESIZESTART, GA_ROOT, GWL_EXSTYLE, HCURSOR, HMENU, HWND_NOTOPMOST,
    HWND_TOPMOST, ICONINFO, IDC_CROSS, LWA_ALPHA, LWA_COLORKEY, MF_GRAYED, MF_STRING, MSG,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP,
    WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP,
    WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_APP_TOGGLE_PICKER: u32 = WM_APP + 101;
const WM_APP_UNPIN_ALL: u32 = WM_APP + 102;
const WM_APP_SHUTDOWN: u32 = WM_APP + 103;

/// One-shot post-event verification timer (immediately killed on fire — never runs periodically).
/// Catches async Z-order resets (e.g. NTQQ after drag/focus) and maximize/restore animations.
const TIMER_VERIFY_ID: usize = 1;
const TIMER_VERIFY_MS: u32 = 150;

const BORDER_THICKNESS: i32 = 3;

const CMD_CANCEL_OR_UNPIN_ONE: u32 = 1;
const CMD_UNPIN_ALL: u32 = 2;

/// Color key for transparent cutout interior of border overlay windows (pure black).
const COLORKEY_TRANSPARENT: COLORREF = COLORREF(0x0000_0000);
/// Accent blue (#3B82F6 -> BGR 0x00F6823B) for pinned windows and pin-preview.
const COLOR_ACCENT_BLUE: COLORREF = COLORREF(0x00F6_823B);
/// Soft red (#EF4444 -> BGR 0x004444EF) when hovering an already-pinned window in picker mode.
const COLOR_UNPIN_RED: COLORREF = COLORREF(0x0044_44EF);

struct DeskPinController {
    control_hwnd: AtomicIsize,
    picker_active: AtomicBool,
}

static CONTROLLER: OnceLock<DeskPinController> = OnceLock::new();

#[derive(Clone, Copy)]
struct PinnedEntry {
    border_hwnd: HWND,
    last_rect: RECT,
    visible: bool,
    moving: bool,
}

struct ThreadState {
    hinstance: HINSTANCE,
    control_hwnd: HWND,
    picker_hwnd: Option<HWND>,
    picker_cursor: Option<HCURSOR>,
    preview_hwnd: Option<HWND>,
    preview_target: Option<HWND>,
    preview_is_pinned: bool,
    menu_open: bool,
    pinned: HashMap<isize, PinnedEntry>,
    event_hooks: Vec<HWINEVENTHOOK>,
    verify_timer_armed: bool,
}

thread_local! {
    static THREAD_STATE: std::cell::RefCell<Option<ThreadState>> = const { std::cell::RefCell::new(None) };
}

fn ensure_controller() -> Result<&'static DeskPinController, String> {
    if let Some(ctrl) = CONTROLLER.get() {
        if ctrl.control_hwnd.load(Ordering::SeqCst) != 0 {
            return Ok(ctrl);
        }
    }

    let (tx, rx) = mpsc::channel::<Result<isize, String>>();
    std::thread::Builder::new()
        .name("mortisbox-deskpin".into())
        .spawn(move || {
            run_deskpin_thread(tx);
        })
        .map_err(|e| format!("Failed to spawn deskpin thread: {e}"))?;

    let hwnd_raw = rx
        .recv()
        .map_err(|e| format!("Deskpin thread initialization failed: {e}"))??;

    let ctrl = CONTROLLER.get_or_init(|| DeskPinController {
        control_hwnd: AtomicIsize::new(hwnd_raw),
        picker_active: AtomicBool::new(false),
    });
    ctrl.control_hwnd.store(hwnd_raw, Ordering::SeqCst);
    Ok(ctrl)
}

pub fn toggle_picker() -> Result<bool, String> {
    let ctrl = ensure_controller()?;
    let raw = ctrl.control_hwnd.load(Ordering::SeqCst);
    if raw == 0 {
        return Err("DeskPin controller is not available".into());
    }
    let was_active = ctrl.picker_active.load(Ordering::SeqCst);
    unsafe {
        let _ = PostMessageW(
            HWND(raw as *mut _),
            WM_APP_TOGGLE_PICKER,
            WPARAM(0),
            LPARAM(0),
        );
    }
    Ok(!was_active)
}

pub fn unpin_all() {
    if let Some(ctrl) = CONTROLLER.get() {
        let raw = ctrl.control_hwnd.load(Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    HWND(raw as *mut _),
                    WM_APP_UNPIN_ALL,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

pub fn shutdown_deskpin() {
    if let Some(ctrl) = CONTROLLER.get() {
        let raw = ctrl.control_hwnd.swap(0, Ordering::SeqCst);
        ctrl.picker_active.store(false, Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    HWND(raw as *mut _),
                    WM_APP_SHUTDOWN,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            // Brief wait to let the message loop restore HWND_NOTOPMOST before process exit.
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
    }
}

fn set_picker_active_flag(active: bool) {
    if let Some(ctrl) = CONTROLLER.get() {
        ctrl.picker_active.store(active, Ordering::SeqCst);
    }
}

fn run_deskpin_thread(tx: mpsc::Sender<Result<isize, String>>) {
    unsafe {
        let hmodule = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(e) => {
                let _ = tx.send(Err(format!("GetModuleHandleW failed: {e}")));
                return;
            }
        };
        let hinstance = HINSTANCE(hmodule.0);

        let control_class = w!("MortisBoxDeskPinControl");
        let border_class = w!("MortisBoxDeskPinBorder");
        let picker_class = w!("MortisBoxDeskPinPicker");

        let wc_ctrl = WNDCLASSW {
            lpfnWndProc: Some(control_wnd_proc),
            hInstance: hinstance,
            lpszClassName: control_class,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc_ctrl);

        let wc_border = WNDCLASSW {
            lpfnWndProc: Some(border_wnd_proc),
            hInstance: hinstance,
            lpszClassName: border_class,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc_border);

        let custom_cursor = create_pin_cursor();
        let wc_picker = WNDCLASSW {
            lpfnWndProc: Some(picker_wnd_proc),
            hInstance: hinstance,
            lpszClassName: picker_class,
            hCursor: custom_cursor
                .unwrap_or_else(|| LoadCursorW(None, IDC_CROSS).unwrap_or_default()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc_picker);

        let control_hwnd = match CreateWindowExW(
            WS_EX_TOOLWINDOW,
            control_class,
            w!("MortisBoxDeskPinControl"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            hinstance,
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                let _ = tx.send(Err(format!("CreateWindowExW control failed: {e}")));
                return;
            }
        };

        THREAD_STATE.with(|slot| {
            *slot.borrow_mut() = Some(ThreadState {
                hinstance,
                control_hwnd,
                picker_hwnd: None,
                picker_cursor: custom_cursor,
                preview_hwnd: None,
                preview_target: None,
                preview_is_pinned: false,
                menu_open: false,
                pinned: HashMap::new(),
                event_hooks: Vec::new(),
                verify_timer_armed: false,
            });
        });

        let _ = tx.send(Ok(control_hwnd.0 as isize));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // Cleanup on exit
        THREAD_STATE.with(|slot| {
            if let Some(mut st) = slot.borrow_mut().take() {
                close_picker_internal(&mut st);
                unpin_all_internal(&mut st);
                disarm_verify_timer(&mut st);
                uninstall_event_hooks(&mut st);
                if let Some(cursor) = st.picker_cursor.take() {
                    let _ = DestroyCursor(cursor);
                }
            }
        });
    }
}

unsafe fn install_event_hooks(st: &mut ThreadState) {
    if !st.event_hooks.is_empty() {
        return;
    }
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    let ranges = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_SYSTEM_CAPTUREEND, EVENT_SYSTEM_CAPTUREEND),
        (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
        (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
    ];
    for (min_ev, max_ev) in ranges {
        let hook = SetWinEventHook(min_ev, max_ev, None, Some(win_event_proc), 0, 0, flags);
        if !hook.is_invalid() {
            st.event_hooks.push(hook);
        }
    }
}

unsafe fn uninstall_event_hooks(st: &mut ThreadState) {
    for hook in st.event_hooks.drain(..) {
        let _ = UnhookWinEvent(hook);
    }
}

unsafe fn sync_event_hooks_state(st: &mut ThreadState) {
    if st.pinned.is_empty() {
        disarm_verify_timer(st);
        uninstall_event_hooks(st);
    } else {
        install_event_hooks(st);
    }
}

unsafe fn arm_verify_timer(st: &mut ThreadState) {
    if st.pinned.is_empty() {
        return;
    }
    SetTimer(st.control_hwnd, TIMER_VERIFY_ID, TIMER_VERIFY_MS, None);
    st.verify_timer_armed = true;
}

unsafe fn disarm_verify_timer(st: &mut ThreadState) {
    if st.verify_timer_armed {
        let _ = KillTimer(st.control_hwnd, TIMER_VERIFY_ID);
        st.verify_timer_armed = false;
    }
}

unsafe fn create_border_window(hinstance: HINSTANCE) -> Option<HWND> {
    let hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
        w!("MortisBoxDeskPinBorder"),
        w!(""),
        WS_POPUP,
        0,
        0,
        0,
        0,
        None,
        None,
        hinstance,
        None,
    )
    .ok()?;
    let _ = SetLayeredWindowAttributes(hwnd, COLORKEY_TRANSPARENT, 255, LWA_COLORKEY);
    Some(hwnd)
}

unsafe fn get_window_frame_rect(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    let res = DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        &mut rect as *mut RECT as *mut _,
        size_of::<RECT>() as u32,
    );
    if res.is_ok() && rect.right > rect.left && rect.bottom > rect.top {
        return Some(clamp_rect_to_monitor(hwnd, rect));
    }
    if GetWindowRect(hwnd, &mut rect).is_ok() && rect.right > rect.left && rect.bottom > rect.top {
        return Some(clamp_rect_to_monitor(hwnd, rect));
    }
    None
}

unsafe fn clamp_rect_to_monitor(hwnd: HWND, mut rect: RECT) -> RECT {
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
}

unsafe fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let res = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut _,
        size_of::<u32>() as u32,
    );
    res.is_ok() && cloaked != 0
}

unsafe fn is_ignored_system_class(hwnd: HWND) -> bool {
    let mut buf = [0u16; 128];
    let len = GetClassNameW(hwnd, &mut buf) as usize;
    if len == 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&buf[..len]);
    matches!(
        name.as_str(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "Windows.UI.Core.CoreWindow"
            | "ForegroundStaging"
            | "ApplicationManager_DesktopShellWindow"
            | "MultitaskingViewFrame"
            | "TaskListThumbnailWnd"
            | "TopLevelWindowForOverflowXamlIsland"
    )
}

unsafe fn find_target_window_at_point(pt: POINT) -> Option<HWND> {
    struct SearchCtx {
        pt: POINT,
        self_pid: u32,
        found: Option<HWND>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut SearchCtx);

        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == ctx.self_pid {
            return BOOL(1);
        }

        if is_window_cloaked(hwnd) || is_ignored_system_class(hwnd) {
            return BOOL(1);
        }

        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TRANSPARENT.0) != 0 && (ex_style & WS_EX_LAYERED.0) != 0 {
            return BOOL(1);
        }

        if let Some(rect) = get_window_frame_rect(hwnd) {
            if (rect.right - rect.left) < 24 || (rect.bottom - rect.top) < 24 {
                return BOOL(1);
            }
            if ctx.pt.x >= rect.left
                && ctx.pt.x < rect.right
                && ctx.pt.y >= rect.top
                && ctx.pt.y < rect.bottom
            {
                ctx.found = Some(hwnd);
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    let mut ctx = SearchCtx {
        pt,
        self_pid: std::process::id(),
        found: None,
    };
    let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut SearchCtx as isize));
    ctx.found
}

unsafe fn position_border_window(border_hwnd: HWND, rect: RECT, show: bool) {
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);
    let mut flags = SWP_NOACTIVATE;
    if show {
        flags |= SWP_SHOWWINDOW;
    }
    let _ = SetWindowPos(border_hwnd, HWND_TOPMOST, rect.left, rect.top, w, h, flags);
    let _ = InvalidateRect(border_hwnd, None, true);
}

unsafe fn pin_window_internal(st: &mut ThreadState, target: HWND) {
    let key = target.0 as isize;
    if st.pinned.contains_key(&key) {
        return;
    }
    if !IsWindow(target).as_bool() {
        return;
    }
    let _ = SetWindowPos(
        target,
        HWND_TOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
    );

    if let Some(border_hwnd) = create_border_window(st.hinstance) {
        let rect = get_window_frame_rect(target).unwrap_or_default();
        let visible = IsWindowVisible(target).as_bool() && !IsIconic(target).as_bool();
        if visible && rect.right > rect.left && rect.bottom > rect.top {
            position_border_window(border_hwnd, rect, true);
        }
        st.pinned.insert(
            key,
            PinnedEntry {
                border_hwnd,
                last_rect: rect,
                visible,
                moving: false,
            },
        );
        sync_event_hooks_state(st);
    }
}

unsafe fn unpin_window_internal(st: &mut ThreadState, target: HWND) {
    let key = target.0 as isize;
    if let Some(entry) = st.pinned.remove(&key) {
        if IsWindow(entry.border_hwnd).as_bool() {
            let _ = DestroyWindow(entry.border_hwnd);
        }
    }
    if IsWindow(target).as_bool() {
        let _ = SetWindowPos(
            target,
            HWND_NOTOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
    sync_event_hooks_state(st);
}

unsafe fn unpin_all_internal(st: &mut ThreadState) {
    let entries: Vec<(isize, PinnedEntry)> = st.pinned.drain().collect();
    for (raw, entry) in entries {
        if IsWindow(entry.border_hwnd).as_bool() {
            let _ = DestroyWindow(entry.border_hwnd);
        }
        let target = HWND(raw as *mut _);
        if IsWindow(target).as_bool() {
            let _ = SetWindowPos(
                target,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
    sync_event_hooks_state(st);
}

unsafe fn open_picker_internal(st: &mut ThreadState) {
    if st.picker_hwnd.is_some() {
        return;
    }

    let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
    let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);

    let Ok(picker_hwnd) = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        w!("MortisBoxDeskPinPicker"),
        w!(""),
        WS_POPUP,
        vx,
        vy,
        vw,
        vh,
        None,
        None,
        st.hinstance,
        None,
    ) else {
        return;
    };

    // Alpha = 1 makes the overlay invisible while still receiving mouse/keyboard input.
    let _ = SetLayeredWindowAttributes(picker_hwnd, COLORREF(0), 1, LWA_ALPHA);
    let _ = ShowWindow(picker_hwnd, SW_SHOWNOACTIVATE);
    let _ = SetWindowPos(picker_hwnd, HWND_TOPMOST, vx, vy, vw, vh, SWP_SHOWWINDOW);
    let _ = SetForegroundWindow(picker_hwnd);

    let preview_hwnd = create_border_window(st.hinstance);

    st.picker_hwnd = Some(picker_hwnd);
    st.preview_hwnd = preview_hwnd;
    st.preview_target = None;
    st.preview_is_pinned = false;
    st.menu_open = false;
    set_picker_active_flag(true);

    let mut pt = POINT::default();
    if GetCursorPos(&mut pt).is_ok() {
        update_picker_hover(st, pt);
    }
}

unsafe fn close_picker_internal(st: &mut ThreadState) {
    if let Some(preview) = st.preview_hwnd.take() {
        if IsWindow(preview).as_bool() {
            let _ = DestroyWindow(preview);
        }
    }
    if let Some(picker) = st.picker_hwnd.take() {
        if IsWindow(picker).as_bool() {
            let _ = DestroyWindow(picker);
        }
    }
    st.preview_target = None;
    st.preview_is_pinned = false;
    st.menu_open = false;
    set_picker_active_flag(false);
}

unsafe fn update_picker_hover(st: &mut ThreadState, pt: POINT) {
    if st.menu_open {
        return;
    }
    let target = find_target_window_at_point(pt);
    let is_pinned = target
        .map(|h| st.pinned.contains_key(&(h.0 as isize)))
        .unwrap_or(false);

    if st.preview_target == target && st.preview_is_pinned == is_pinned {
        return;
    }
    st.preview_target = target;
    st.preview_is_pinned = is_pinned;

    if let Some(preview_hwnd) = st.preview_hwnd {
        if let Some(t) = target {
            if let Some(rect) = get_window_frame_rect(t) {
                position_border_window(preview_hwnd, rect, true);
                return;
            }
        }
        let _ = ShowWindow(preview_hwnd, SW_HIDE);
    }
}

unsafe fn sync_single_pinned(raw: isize, entry: &mut PinnedEntry) -> bool {
    let target = HWND(raw as *mut _);
    if !IsWindow(target).as_bool() {
        return false;
    }

    let ex_style = GetWindowLongW(target, GWL_EXSTYLE) as u32;
    let reasserted_topmost = if (ex_style & WS_EX_TOPMOST.0) == 0 {
        // Re-assert TOPMOST for apps (e.g. NTQQ / Electron) that drop it on drag or focus change.
        let _ = SetWindowPos(
            target,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        true
    } else {
        false
    };

    if entry.moving {
        if entry.visible {
            let _ = ShowWindow(entry.border_hwnd, SW_HIDE);
            entry.visible = false;
        }
        return true;
    }

    let should_show = IsWindowVisible(target).as_bool()
        && !IsIconic(target).as_bool()
        && !is_window_cloaked(target);

    if !should_show {
        if entry.visible {
            let _ = ShowWindow(entry.border_hwnd, SW_HIDE);
            entry.visible = false;
        }
        return true;
    }

    if let Some(rect) = get_window_frame_rect(target) {
        let rect_changed = rect.left != entry.last_rect.left
            || rect.top != entry.last_rect.top
            || rect.right != entry.last_rect.right
            || rect.bottom != entry.last_rect.bottom;
        if rect_changed || !entry.visible || reasserted_topmost {
            position_border_window(entry.border_hwnd, rect, true);
            entry.last_rect = rect;
            entry.visible = true;
        }
    }
    true
}

unsafe fn sync_all_pinned_borders(st: &mut ThreadState) {
    let mut to_remove: Vec<isize> = Vec::new();
    for (&raw, entry) in st.pinned.iter_mut() {
        if !sync_single_pinned(raw, entry) {
            to_remove.push(raw);
        }
    }
    for raw in to_remove {
        if let Some(entry) = st.pinned.remove(&raw) {
            if IsWindow(entry.border_hwnd).as_bool() {
                let _ = DestroyWindow(entry.border_hwnd);
            }
        }
    }
    sync_event_hooks_state(st);
}

unsafe fn resolve_pinned_root(st: &ThreadState, hwnd: HWND) -> Option<isize> {
    if hwnd.0.is_null() {
        return None;
    }
    let raw = hwnd.0 as isize;
    if st.pinned.contains_key(&raw) {
        return Some(raw);
    }
    let root = GetAncestor(hwnd, GA_ROOT);
    if !root.0.is_null() {
        let root_raw = root.0 as isize;
        if st.pinned.contains_key(&root_raw) {
            return Some(root_raw);
        }
    }
    None
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    THREAD_STATE.with(|slot| {
        let Ok(mut guard) = slot.try_borrow_mut() else {
            return;
        };
        let Some(st) = guard.as_mut() else {
            return;
        };
        if st.pinned.is_empty() {
            return;
        }

        match event {
            EVENT_SYSTEM_MOVESIZESTART => {
                if let Some(key) = resolve_pinned_root(st, hwnd) {
                    if let Some(entry) = st.pinned.get_mut(&key) {
                        entry.moving = true;
                        if entry.visible {
                            let _ = ShowWindow(entry.border_hwnd, SW_HIDE);
                            entry.visible = false;
                        }
                    }
                }
            }
            EVENT_SYSTEM_MOVESIZEEND => {
                if let Some(key) = resolve_pinned_root(st, hwnd) {
                    if let Some(entry) = st.pinned.get_mut(&key) {
                        entry.moving = false;
                        let alive = sync_single_pinned(key, entry);
                        if !alive {
                            let removed = st.pinned.remove(&key);
                            if let Some(e) = removed {
                                if IsWindow(e.border_hwnd).as_bool() {
                                    let _ = DestroyWindow(e.border_hwnd);
                                }
                            }
                            sync_event_hooks_state(st);
                            return;
                        }
                    }
                    arm_verify_timer(st);
                }
            }
            EVENT_SYSTEM_MINIMIZESTART => {
                if let Some(key) = resolve_pinned_root(st, hwnd) {
                    if let Some(entry) = st.pinned.get_mut(&key) {
                        entry.moving = false;
                        if entry.visible {
                            let _ = ShowWindow(entry.border_hwnd, SW_HIDE);
                            entry.visible = false;
                        }
                    }
                }
            }
            EVENT_SYSTEM_MINIMIZEEND => {
                if let Some(key) = resolve_pinned_root(st, hwnd) {
                    if let Some(entry) = st.pinned.get_mut(&key) {
                        entry.moving = false;
                        let _ = sync_single_pinned(key, entry);
                    }
                    arm_verify_timer(st);
                }
            }
            EVENT_SYSTEM_CAPTUREEND => {
                // Covers maximize/restore button clicks, titlebar double-click, and custom titlebar drags (e.g. NTQQ/Electron).
                if let Some(key) = resolve_pinned_root(st, hwnd) {
                    if let Some(entry) = st.pinned.get_mut(&key) {
                        entry.moving = false;
                        let _ = sync_single_pinned(key, entry);
                    }
                    arm_verify_timer(st);
                }
            }
            EVENT_SYSTEM_FOREGROUND => {
                sync_all_pinned_borders(st);
                arm_verify_timer(st);
            }
            _ => {}
        }
    });
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn show_picker_context_menu(picker_hwnd: HWND) {
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);

    // Refresh target right under cursor before popping menu, then release RefCell borrow
    // before entering TrackPopupMenuEx's modal message loop (prevents RefCell re-entrancy panic).
    let (target, target_is_pinned, has_any_pinned) = THREAD_STATE.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(st) = guard.as_mut() else {
            return (None, false, false);
        };
        if st.menu_open {
            return (None, false, false);
        }
        let target = find_target_window_at_point(pt);
        let target_is_pinned = target
            .map(|h| st.pinned.contains_key(&(h.0 as isize)))
            .unwrap_or(false);
        let has_any_pinned = !st.pinned.is_empty();
        st.menu_open = true;
        (target, target_is_pinned, has_any_pinned)
    });

    let Ok(hmenu): Result<HMENU, _> = CreatePopupMenu() else {
        THREAD_STATE.with(|slot| {
            if let Some(st) = slot.borrow_mut().as_mut() {
                st.menu_open = false;
                close_picker_internal(st);
            }
        });
        return;
    };

    let en = is_english();
    let item1_text = if target_is_pinned {
        if en {
            "Unpin This Window"
        } else {
            "取消当前窗口置顶"
        }
    } else if en {
        "Cancel"
    } else {
        "取消操作"
    };
    let item2_text = if en {
        "Unpin All Windows"
    } else {
        "一键取消所有置顶"
    };

    let item1_wide = to_wide_null(item1_text);
    let item2_wide = to_wide_null(item2_text);

    let _ = AppendMenuW(
        hmenu,
        MF_STRING,
        CMD_CANCEL_OR_UNPIN_ONE as usize,
        PCWSTR(item1_wide.as_ptr()),
    );
    let flags2 = if has_any_pinned {
        MF_STRING
    } else {
        MF_STRING | MF_GRAYED
    };
    let _ = AppendMenuW(
        hmenu,
        flags2,
        CMD_UNPIN_ALL as usize,
        PCWSTR(item2_wide.as_ptr()),
    );

    let _ = SetForegroundWindow(picker_hwnd);
    let cmd = TrackPopupMenuEx(
        hmenu,
        (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY).0,
        pt.x,
        pt.y,
        picker_hwnd,
        None,
    );
    let _ = DestroyMenu(hmenu);

    THREAD_STATE.with(|slot| {
        if let Some(st) = slot.borrow_mut().as_mut() {
            st.menu_open = false;
            match cmd.0 as u32 {
                CMD_CANCEL_OR_UNPIN_ONE => {
                    if target_is_pinned {
                        if let Some(t) = target {
                            unpin_window_internal(st, t);
                        }
                    }
                    close_picker_internal(st);
                }
                CMD_UNPIN_ALL => {
                    unpin_all_internal(st);
                    close_picker_internal(st);
                }
                _ => {
                    close_picker_internal(st);
                }
            }
        }
    });
}

unsafe extern "system" fn control_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_TOGGLE_PICKER => {
            THREAD_STATE.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    if st.picker_hwnd.is_some() {
                        close_picker_internal(st);
                    } else {
                        open_picker_internal(st);
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_UNPIN_ALL => {
            THREAD_STATE.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    unpin_all_internal(st);
                }
            });
            LRESULT(0)
        }
        WM_APP_SHUTDOWN => {
            THREAD_STATE.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    close_picker_internal(st);
                    unpin_all_internal(st);
                    disarm_verify_timer(st);
                    uninstall_event_hooks(st);
                }
            });
            let _ = DestroyWindow(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_VERIFY_ID {
                THREAD_STATE.with(|slot| {
                    if let Some(st) = slot.borrow_mut().as_mut() {
                        // One-shot: kill immediately before syncing so no periodic wakeups occur.
                        disarm_verify_timer(st);
                        sync_all_pinned_borders(st);
                    }
                });
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn border_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetWindowRect(hwnd, &mut rc);
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;

            let bg_brush: HBRUSH = CreateSolidBrush(COLORKEY_TRANSPARENT);
            let full = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            FillRect(hdc, &full, bg_brush);
            let _ = DeleteObject(bg_brush);

            let border_color = THREAD_STATE.with(|slot| {
                if let Ok(guard) = slot.try_borrow() {
                    if let Some(st) = guard.as_ref() {
                        if st.preview_hwnd == Some(hwnd) && st.preview_is_pinned {
                            return COLOR_UNPIN_RED;
                        }
                    }
                }
                COLOR_ACCENT_BLUE
            });

            let border_brush: HBRUSH = CreateSolidBrush(border_color);
            let t = BORDER_THICKNESS;
            let top_rc = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: t,
            };
            let bottom_rc = RECT {
                left: 0,
                top: (h - t).max(0),
                right: w,
                bottom: h,
            };
            let left_rc = RECT {
                left: 0,
                top: 0,
                right: t,
                bottom: h,
            };
            let right_rc = RECT {
                left: (w - t).max(0),
                top: 0,
                right: w,
                bottom: h,
            };
            FillRect(hdc, &top_rc, border_brush);
            FillRect(hdc, &bottom_rc, border_brush);
            FillRect(hdc, &left_rc, border_brush);
            FillRect(hdc, &right_rc, border_brush);
            let _ = DeleteObject(border_brush);

            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn picker_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SETCURSOR => {
            let mut applied = false;
            THREAD_STATE.with(|slot| {
                if let Some(st) = slot.borrow().as_ref() {
                    if let Some(cursor) = st.picker_cursor {
                        SetCursor(cursor);
                        applied = true;
                    }
                }
            });
            if !applied {
                if let Ok(cursor) = LoadCursorW(None, IDC_CROSS) {
                    SetCursor(cursor);
                }
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                THREAD_STATE.with(|slot| {
                    if let Some(st) = slot.borrow_mut().as_mut() {
                        update_picker_hover(st, pt);
                    }
                });
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            THREAD_STATE.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    if st.menu_open {
                        return;
                    }
                    let target = find_target_window_at_point(pt);
                    close_picker_internal(st);
                    if let Some(t) = target {
                        let key = t.0 as isize;
                        if st.pinned.contains_key(&key) {
                            unpin_window_internal(st, t);
                        } else {
                            pin_window_internal(st, t);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let already_open = THREAD_STATE.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.menu_open))
                    .unwrap_or(true)
            });
            if !already_open {
                show_picker_context_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                THREAD_STATE.with(|slot| {
                    if let Some(st) = slot.borrow_mut().as_mut() {
                        close_picker_internal(st);
                    }
                });
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn sd_rounded_box(p: (f32, f32), center: (f32, f32), half: (f32, f32), radius: f32) -> f32 {
    let qx = (p.0 - center.0).abs() - (half.0 - radius);
    let qy = (p.1 - center.1).abs() - (half.1 - radius);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}

/// Build an anti-aliased 32x32 angled red pushpin HCURSOR with hotspot at the needle tip (3, 28).
unsafe fn create_pin_cursor() -> Option<HCURSOR> {
    const SIZE: i32 = 32;
    const INV_SQRT2: f32 = std::f32::consts::FRAC_1_SQRT_2;

    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: SIZE,
        biHeight: -SIZE, // top-down DIB
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };

    let mut bits_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
    let hbm_color = CreateDIBSection(
        HDC::default(),
        &bmi,
        DIB_RGB_COLORS,
        &mut bits_ptr,
        HANDLE::default(),
        0,
    )
    .ok()?;
    if bits_ptr.is_null() {
        let _ = DeleteObject(hbm_color);
        return None;
    }

    let pixels = std::slice::from_raw_parts_mut(bits_ptr as *mut u32, (SIZE * SIZE) as usize);
    let tip_x = 3.5_f32;
    let tip_y = 28.5_f32;

    for py in 0..SIZE {
        for px in 0..SIZE {
            let mut r_acc = 0.0_f32;
            let mut g_acc = 0.0_f32;
            let mut b_acc = 0.0_f32;
            let mut a_acc = 0.0_f32;

            // 4x4 supersampling for crisp anti-aliased edges
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = px as f32 + (sx as f32 + 0.5) * 0.25;
                    let y = py as f32 + (sy as f32 + 0.5) * 0.25;

                    let dx = x - tip_x;
                    let dy = tip_y - y;
                    let u = (dx + dy) * INV_SQRT2;
                    let v = (dx - dy) * INV_SQRT2;

                    // Slightly tapered metallic needle (u in [0.0, 12.2])
                    let t = (u / 12.2_f32).clamp(0.0, 1.0);
                    let cu = t * 12.2_f32;
                    let needle_r = 0.65_f32 + t * 0.50_f32;
                    let d_needle = (u - cu).hypot(v) - needle_r;

                    // Classic DeskPin red head: collar + waist + top cap
                    let d_collar = sd_rounded_box((u, v), (13.2, 0.0), (1.7, 6.2), 1.1);
                    let d_waist = sd_rounded_box((u, v), (18.4, 0.0), (4.0, 3.1), 0.8);
                    let d_cap = sd_rounded_box((u, v), (24.0, 0.0), (2.1, 5.5), 1.2);
                    let d_head = d_collar.min(d_waist).min(d_cap);

                    let d_all = d_head.min(d_needle);

                    let (r, g, b, a) = if d_head <= 0.0 {
                        if v < -0.6 {
                            (248.0, 113.0, 113.0, 1.0) // top highlight #F87171
                        } else if v > 1.6 {
                            (220.0, 38.0, 38.0, 1.0) // bottom shade #DC2626
                        } else {
                            (239.0, 68.0, 68.0, 1.0) // base red #EF4444
                        }
                    } else if d_needle <= 0.0 {
                        if v < 0.0 {
                            (51.0, 65.0, 85.0, 1.0) // #334155
                        } else {
                            (30.0, 41.0, 59.0, 1.0) // #1E293B
                        }
                    } else if d_all <= 1.25 {
                        (255.0, 255.0, 255.0, 1.0) // crisp white halo
                    } else if d_all <= 1.85 {
                        (15.0, 23.0, 42.0, 0.45) // subtle dark outer edge
                    } else {
                        (0.0, 0.0, 0.0, 0.0)
                    };

                    // Premultiply alpha for DWM 32-bit cursor compositing
                    r_acc += r * a;
                    g_acc += g * a;
                    b_acc += b * a;
                    a_acc += a;
                }
            }

            let inv = 1.0 / 16.0;
            let a = (a_acc * inv * 255.0).round().clamp(0.0, 255.0) as u32;
            let r = (r_acc * inv).round().clamp(0.0, 255.0) as u32;
            let g = (g_acc * inv).round().clamp(0.0, 255.0) as u32;
            let b = (b_acc * inv).round().clamp(0.0, 255.0) as u32;
            pixels[(py * SIZE + px) as usize] = (a << 24) | (r << 16) | (g << 8) | b;
        }
    }

    let mask_bits = [0u8; (SIZE * SIZE / 8) as usize];
    let hbm_mask = CreateBitmap(
        SIZE,
        SIZE,
        1,
        1,
        Some(mask_bits.as_ptr() as *const core::ffi::c_void),
    );
    if hbm_mask.is_invalid() {
        let _ = DeleteObject(hbm_color);
        return None;
    }

    let info = ICONINFO {
        fIcon: BOOL(0),
        xHotspot: 3,
        yHotspot: 28,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    let cursor = CreateIconIndirect(&info).ok().map(|hicon| HCURSOR(hicon.0));

    let _ = DeleteObject(hbm_color);
    let _ = DeleteObject(hbm_mask);
    cursor
}
