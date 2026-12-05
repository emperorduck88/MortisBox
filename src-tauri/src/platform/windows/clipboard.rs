use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use std::thread;
use tauri::AppHandle;
use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, GetClipboardSequenceNumber, RemoveClipboardFormatListener,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    PostThreadMessageW, RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CLIPBOARDUPDATE, WM_QUIT, WNDCLASSW,
};

static CALLBACK: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static LAST_SEQ: AtomicU32 = AtomicU32::new(0);
static LISTENER_TID: AtomicU32 = AtomicU32::new(0);

/// Event-driven zero-CPU Windows clipboard watcher using `AddClipboardFormatListener`
/// on a lightweight hidden `HWND_MESSAGE` window.
pub fn start_listener<F>(_app: AppHandle, on_change: F)
where
    F: Fn() + Send + Sync + 'static,
{
    let _ = CALLBACK.set(Box::new(on_change));

    let _ = thread::Builder::new()
        .name("mortisbox-win-clipboard".into())
        .spawn(|| unsafe {
            LISTENER_TID.store(GetCurrentThreadId(), Ordering::SeqCst);

            let hmod = GetModuleHandleW(None).unwrap_or_default();
            let class_name = w!("MortisBoxClipboardSink");

            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: HINSTANCE(hmod.0),
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let Ok(hwnd) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("MortisBoxClipboardSink"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                HINSTANCE(hmod.0),
                None,
            ) else {
                LISTENER_TID.store(0, Ordering::SeqCst);
                return;
            };

            LAST_SEQ.store(GetClipboardSequenceNumber(), Ordering::SeqCst);

            if AddClipboardFormatListener(hwnd).is_err() {
                let _ = DestroyWindow(hwnd);
                LISTENER_TID.store(0, Ordering::SeqCst);
                return;
            }

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = RemoveClipboardFormatListener(hwnd);
            let _ = DestroyWindow(hwnd);
            LISTENER_TID.store(0, Ordering::SeqCst);
        });
}

/// Gracefully signal the clipboard sink thread to unhook and exit on app shutdown.
pub fn stop_listener() {
    let tid = LISTENER_TID.swap(0, Ordering::SeqCst);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLIPBOARDUPDATE {
        let seq = GetClipboardSequenceNumber();
        let prev = LAST_SEQ.swap(seq, Ordering::SeqCst);
        if seq == 0 || seq != prev {
            if let Some(cb) = CALLBACK.get() {
                cb();
            }
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
