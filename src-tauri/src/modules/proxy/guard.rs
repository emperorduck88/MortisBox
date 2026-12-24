use crate::platform::{self, SystemProxySnapshot};
use parking_lot::Mutex;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

const GUARD_FLAG: &str = "--sysproxy-guard";

static ACTIVE_GUARD_TARGET: OnceLock<Mutex<Option<(u16, PathBuf)>>> = OnceLock::new();
static GUARD_CHILD: OnceLock<Mutex<Option<Child>>> = OnceLock::new();
static SIGNAL_HANDLER_INSTALLED: AtomicBool = AtomicBool::new(false);

fn active_target_slot() -> &'static Mutex<Option<(u16, PathBuf)>> {
    ACTIVE_GUARD_TARGET.get_or_init(|| Mutex::new(None))
}

fn guard_child_slot() -> &'static Mutex<Option<Child>> {
    GUARD_CHILD.get_or_init(|| Mutex::new(None))
}

/// Check whether a system proxy snapshot still points to our local loopback proxy port.
pub fn is_proxy_pointing_to_port(snap: &SystemProxySnapshot, port: u16) -> bool {
    let loopback_v4 = format!("127.0.0.1:{port}");
    let localhost = format!("localhost:{port}");

    if snap.platform == "macos" {
        return snap.macos_services.iter().any(|svc| {
            let http_ours = svc.http_enabled
                && svc.http_port == port
                && (svc.http_server.eq_ignore_ascii_case("127.0.0.1")
                    || svc.http_server.eq_ignore_ascii_case("localhost"));
            let https_ours = svc.https_enabled
                && svc.https_port == port
                && (svc.https_server.eq_ignore_ascii_case("127.0.0.1")
                    || svc.https_server.eq_ignore_ascii_case("localhost"));
            http_ours || https_ours
        });
    }

    if !snap.enabled {
        return false;
    }
    let srv = snap.server.trim().to_ascii_lowercase();
    if srv == loopback_v4 || srv == localhost {
        return true;
    }
    srv.split(';').any(|part| {
        let p = part.trim();
        let addr = p.split_once('=').map(|(_, v)| v.trim()).unwrap_or(p);
        addr == loopback_v4 || addr == localhost
    })
}

/// Strip our own `127.0.0.1:<port>` / `localhost:<port>` address out of a backup snapshot so a
/// stale proxy left behind by a crashed run can never poison `sysproxy-backup.json` into a loop.
pub fn sanitize_backup_snapshot(mut snap: SystemProxySnapshot, self_port: u16) -> SystemProxySnapshot {
    if snap.platform == "macos" {
        let mut primary_enabled = false;
        let mut primary_server = String::new();
        for svc in &mut snap.macos_services {
            if svc.http_enabled
                && svc.http_port == self_port
                && (svc.http_server.eq_ignore_ascii_case("127.0.0.1")
                    || svc.http_server.eq_ignore_ascii_case("localhost"))
            {
                svc.http_enabled = false;
                svc.http_server.clear();
                svc.http_port = 0;
            }
            if svc.https_enabled
                && svc.https_port == self_port
                && (svc.https_server.eq_ignore_ascii_case("127.0.0.1")
                    || svc.https_server.eq_ignore_ascii_case("localhost"))
            {
                svc.https_enabled = false;
                svc.https_server.clear();
                svc.https_port = 0;
            }
            if !primary_enabled && svc.http_enabled && !svc.http_server.is_empty() && svc.http_port > 0 {
                primary_enabled = true;
                primary_server = format!("{}:{}", svc.http_server, svc.http_port);
            } else if !primary_enabled
                && svc.https_enabled
                && !svc.https_server.is_empty()
                && svc.https_port > 0
            {
                primary_enabled = true;
                primary_server = format!("{}:{}", svc.https_server, svc.https_port);
            }
        }
        snap.enabled = primary_enabled;
        snap.server = primary_server;
        return snap;
    }

    if is_proxy_pointing_to_port(&snap, self_port) {
        snap.enabled = false;
        snap.server.clear();
        snap.override_list.clear();
    }
    snap
}

/// Restore system proxy from `backup_path` only if the backup still exists AND the current
/// system proxy still points at `127.0.0.1:<port>` (so we never clobber a proxy changed later).
pub fn restore_if_still_ours(port: u16, backup_path: &Path) -> bool {
    if !backup_path.exists() {
        return false;
    }
    let should_restore = match platform::read_system_proxy() {
        Ok(current) => is_proxy_pointing_to_port(&current, port),
        Err(_) => true,
    };
    if should_restore {
        let backup = fs::read_to_string(backup_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<SystemProxySnapshot>(&raw).ok())
            .map(|s| sanitize_backup_snapshot(s, port))
            .unwrap_or_default();
        let _ = platform::restore_system_proxy(&backup);
        let _ = fs::remove_file(backup_path);
        true
    } else {
        let _ = fs::remove_file(backup_path);
        false
    }
}

fn restore_active_target_nonblocking() {
    let target = active_target_slot()
        .try_lock()
        .and_then(|mut g| g.take());
    if let Some((port, backup_path)) = target {
        let _ = restore_if_still_ours(port, &backup_path);
    }
}

/// Register termination signal handlers (Layer 1):
/// - Windows: `SetConsoleCtrlHandler` (Ctrl+C, Break, Close Console, Logoff, Shutdown)
/// - Unix/macOS: `tokio::signal` (SIGINT, SIGTERM)
pub fn install_signal_handlers_once() {
    if SIGNAL_HANDLER_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }

    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Console::SetConsoleCtrlHandler;
        let _ = SetConsoleCtrlHandler(Some(windows_console_ctrl_handler), true);
    }

    #[cfg(unix)]
    {
        tauri::async_runtime::spawn(async move {
            #[cfg(target_os = "macos")]
            {
                let mut sigterm =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = async {
                        if let Some(ref mut s) = sigterm {
                            let _ = s.recv().await;
                        } else {
                            std::future::pending::<()>().await;
                        }
                    } => {}
                }
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = tokio::signal::ctrl_c().await;
            }
            restore_active_target_nonblocking();
            std::process::exit(0);
        });
    }
}

#[cfg(windows)]
unsafe extern "system" fn windows_console_ctrl_handler(ctrl_type: u32) -> windows::Win32::Foundation::BOOL {
    use windows::Win32::Foundation::BOOL;
    use windows::Win32::System::Console::{
        CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_C_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
    };
    if matches!(
        ctrl_type,
        CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT
    ) {
        restore_active_target_nonblocking();
    }
    // Return FALSE so Windows finishes terminating the process cleanly.
    BOOL(0)
}

/// Activate both Layer 1 (in-process signal target) and Layer 2 (short-lived watchdog child)
/// while OS system proxy takeover is active.
pub fn activate_guard(port: u16, backup_path: &Path) {
    deactivate_guard();
    *active_target_slot().lock() = Some((port, backup_path.to_path_buf()));

    let Ok(exe_path) = std::env::current_exe() else {
        return;
    };
    let mut cmd = Command::new(exe_path);
    platform::configure_background_command(&mut cmd);
    cmd.arg(GUARD_FLAG)
        .arg(std::process::id().to_string())
        .arg(port.to_string())
        .arg(backup_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    if let Ok(child) = cmd.spawn() {
        *guard_child_slot().lock() = Some(child);
    }
}

/// Clear active signal target and terminate any active watchdog child process.
pub fn deactivate_guard() {
    *active_target_slot().lock() = None;
    if let Some(mut child) = guard_child_slot().lock().take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Run the headless watchdog mode BEFORE Tauri or the single-instance plugin initializes.
/// Returns `true` if the current process was launched as `--sysproxy-guard` and has completed.
pub fn maybe_run_sysproxy_guard_from_args() -> bool {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let Some(flag_idx) = args.iter().position(|a| a == GUARD_FLAG) else {
        return false;
    };
    let Some(pid_os) = args.get(flag_idx + 1) else {
        return true;
    };
    let Some(port_os) = args.get(flag_idx + 2) else {
        return true;
    };
    let Some(backup_os) = args.get(flag_idx + 3) else {
        return true;
    };

    let Ok(parent_pid) = pid_os.to_string_lossy().parse::<u32>() else {
        return true;
    };
    let Ok(port) = port_os.to_string_lossy().parse::<u16>() else {
        return true;
    };
    let backup_path = PathBuf::from(backup_os);

    wait_for_parent_exit(parent_pid);
    let _ = restore_if_still_ours(port, &backup_path);
    true
}

#[cfg(windows)]
fn wait_for_parent_exit(parent_pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
    };
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) {
            let _ = WaitForSingleObject(handle, INFINITE);
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(unix)]
fn wait_for_parent_exit(parent_pid: u32) {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    let pid = parent_pid as i32;
    if pid <= 0 {
        return;
    }
    loop {
        let rc = unsafe { kill(pid, 0) };
        if rc != 0 {
            // ESRCH means process no longer exists; break out and check backup restore.
            let err = std::io::Error::last_os_error().raw_os_error();
            if err != Some(1) {
                // Not EPERM -> gone
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
}

#[cfg(not(any(windows, unix)))]
fn wait_for_parent_exit(_parent_pid: u32) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::MacOsServiceProxyState;

    #[test]
    fn detects_windows_proxy_pointing_to_our_port() {
        let ours = SystemProxySnapshot {
            platform: "windows".into(),
            enabled: true,
            server: "127.0.0.1:8888".into(),
            override_list: "<-loopback>".into(),
            macos_services: Vec::new(),
        };
        assert!(is_proxy_pointing_to_port(&ours, 8888));
        assert!(!is_proxy_pointing_to_port(&ours, 9999));

        let other = SystemProxySnapshot {
            platform: "windows".into(),
            enabled: true,
            server: "127.0.0.1:7890".into(),
            override_list: String::new(),
            macos_services: Vec::new(),
        };
        assert!(!is_proxy_pointing_to_port(&other, 8888));

        let off = SystemProxySnapshot {
            platform: "windows".into(),
            enabled: false,
            server: "127.0.0.1:8888".into(),
            override_list: String::new(),
            macos_services: Vec::new(),
        };
        assert!(!is_proxy_pointing_to_port(&off, 8888));

        let compound = SystemProxySnapshot {
            platform: "windows".into(),
            enabled: true,
            server: "http=127.0.0.1:8888;https=127.0.0.1:8888".into(),
            override_list: String::new(),
            macos_services: Vec::new(),
        };
        assert!(is_proxy_pointing_to_port(&compound, 8888));
    }

    #[test]
    fn detects_macos_proxy_pointing_to_our_port() {
        let ours = SystemProxySnapshot {
            platform: "macos".into(),
            enabled: true,
            server: "127.0.0.1:8888".into(),
            override_list: String::new(),
            macos_services: vec![MacOsServiceProxyState {
                service: "Wi-Fi".into(),
                http_enabled: true,
                http_server: "127.0.0.1".into(),
                http_port: 8888,
                https_enabled: false,
                https_server: String::new(),
                https_port: 0,
            }],
        };
        assert!(is_proxy_pointing_to_port(&ours, 8888));
        assert!(!is_proxy_pointing_to_port(&ours, 7890));
    }

    #[test]
    fn sanitizes_poisoned_self_loop_backup_snapshots() {
        let win_poisoned = SystemProxySnapshot {
            platform: "windows".into(),
            enabled: true,
            server: "127.0.0.1:8888".into(),
            override_list: "<-loopback>".into(),
            macos_services: Vec::new(),
        };
        let win_clean = sanitize_backup_snapshot(win_poisoned, 8888);
        assert!(!win_clean.enabled);
        assert!(win_clean.server.is_empty());
        assert!(win_clean.override_list.is_empty());

        let win_upstream = SystemProxySnapshot {
            platform: "windows".into(),
            enabled: true,
            server: "127.0.0.1:7890".into(),
            override_list: "localhost".into(),
            macos_services: Vec::new(),
        };
        let win_kept = sanitize_backup_snapshot(win_upstream, 8888);
        assert!(win_kept.enabled);
        assert_eq!(win_kept.server, "127.0.0.1:7890");
        assert_eq!(win_kept.override_list, "localhost");

        let mac_poisoned = SystemProxySnapshot {
            platform: "macos".into(),
            enabled: true,
            server: "127.0.0.1:8888".into(),
            override_list: String::new(),
            macos_services: vec![
                MacOsServiceProxyState {
                    service: "Wi-Fi".into(),
                    http_enabled: true,
                    http_server: "127.0.0.1".into(),
                    http_port: 8888,
                    https_enabled: true,
                    https_server: "127.0.0.1".into(),
                    https_port: 8888,
                },
                MacOsServiceProxyState {
                    service: "Ethernet".into(),
                    http_enabled: true,
                    http_server: "127.0.0.1".into(),
                    http_port: 7890,
                    https_enabled: false,
                    https_server: String::new(),
                    https_port: 0,
                },
            ],
        };
        let mac_clean = sanitize_backup_snapshot(mac_poisoned, 8888);
        assert!(!mac_clean.macos_services[0].http_enabled);
        assert!(!mac_clean.macos_services[0].https_enabled);
        assert!(mac_clean.macos_services[1].http_enabled);
        assert_eq!(mac_clean.macos_services[1].http_port, 7890);
        assert!(mac_clean.enabled);
        assert_eq!(mac_clean.server, "127.0.0.1:7890");
    }
}
