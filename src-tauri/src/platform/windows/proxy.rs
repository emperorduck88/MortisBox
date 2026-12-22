use crate::platform::SystemProxySnapshot;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::net::SocketAddr;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6TABLE_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
    TCP_TABLE_OWNER_PID_CONNECTIONS,
};
use windows::Win32::Networking::WinInet::{
    InternetSetOptionW, INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

const CREATE_NO_WINDOW: u32 = 0x08000000;
const INTERNET_SETTINGS_SUBKEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings";

fn to_wide_null(s: &str) -> Vec<u16> {
    OsString::from(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn wide_slice_to_string(slice: &[u16]) -> String {
    let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    OsString::from_wide(&slice[..len])
        .to_string_lossy()
        .trim()
        .to_string()
}

unsafe fn reg_read_dword(hkey: HKEY, name: &str) -> Option<u32> {
    let wide = to_wide_null(name);
    let mut ty = REG_VALUE_TYPE(0);
    let mut data = 0u32;
    let mut len = std::mem::size_of::<u32>() as u32;
    let status = RegQueryValueExW(
        hkey,
        PCWSTR(wide.as_ptr()),
        None,
        Some(&mut ty),
        Some(&mut data as *mut u32 as *mut u8),
        Some(&mut len),
    );
    if status.is_ok() && ty == REG_DWORD {
        Some(data)
    } else {
        None
    }
}

unsafe fn reg_read_string(hkey: HKEY, name: &str) -> Option<String> {
    let wide = to_wide_null(name);
    let mut ty = REG_VALUE_TYPE(0);
    let mut len = 0u32;
    let status = RegQueryValueExW(
        hkey,
        PCWSTR(wide.as_ptr()),
        None,
        Some(&mut ty),
        None,
        Some(&mut len),
    );
    if !status.is_ok() || len == 0 {
        return None;
    }
    let mut buf = vec![0u16; (len as usize + 1) / 2];
    let status2 = RegQueryValueExW(
        hkey,
        PCWSTR(wide.as_ptr()),
        None,
        Some(&mut ty),
        Some(buf.as_mut_ptr() as *mut u8),
        Some(&mut len),
    );
    if status2.is_ok() {
        Some(wide_slice_to_string(&buf))
    } else {
        None
    }
}

unsafe fn reg_write_dword(hkey: HKEY, name: &str, val: u32) -> Result<(), String> {
    let wide = to_wide_null(name);
    let bytes = val.to_le_bytes();
    RegSetValueExW(hkey, PCWSTR(wide.as_ptr()), 0, REG_DWORD, Some(&bytes))
        .ok()
        .map_err(|e| format!("RegSetValueExW({name}) failed: {e}"))
}

unsafe fn reg_write_string(hkey: HKEY, name: &str, val: &str) -> Result<(), String> {
    let wide_name = to_wide_null(name);
    let wide_val = to_wide_null(val);
    let bytes =
        std::slice::from_raw_parts(wide_val.as_ptr() as *const u8, wide_val.len() * 2);
    RegSetValueExW(hkey, PCWSTR(wide_name.as_ptr()), 0, REG_SZ, Some(bytes))
        .ok()
        .map_err(|e| format!("RegSetValueExW({name}) failed: {e}"))
}

unsafe fn reg_delete_value(hkey: HKEY, name: &str) {
    let wide_name = to_wide_null(name);
    let _ = RegDeleteValueW(hkey, PCWSTR(wide_name.as_ptr()));
}

fn notify_wininet_proxy_change() {
    unsafe {
        let _ = InternetSetOptionW(None, INTERNET_OPTION_SETTINGS_CHANGED, None, 0);
        let _ = InternetSetOptionW(None, INTERNET_OPTION_REFRESH, None, 0);
    }
}

pub fn read_system_proxy() -> Result<SystemProxySnapshot, String> {
    unsafe {
        let subkey = to_wide_null(INTERNET_SETTINGS_SUBKEY);
        let mut hkey = HKEY::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .ok()
        .map_err(|e| format!("RegOpenKeyExW failed: {e}"))?;

        let enabled = reg_read_dword(hkey, "ProxyEnable").unwrap_or(0) != 0;
        let server = reg_read_string(hkey, "ProxyServer").unwrap_or_default();
        let override_list = reg_read_string(hkey, "ProxyOverride").unwrap_or_default();
        let _ = RegCloseKey(hkey);

        Ok(SystemProxySnapshot {
            platform: "windows".into(),
            enabled,
            server,
            override_list,
            macos_services: Vec::new(),
        })
    }
}

pub fn set_system_proxy(port: u16) -> Result<(), String> {
    unsafe {
        let subkey = to_wide_null(INTERNET_SETTINGS_SUBKEY);
        let mut hkey = HKEY::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_WRITE,
            &mut hkey,
        )
        .ok()
        .map_err(|e| format!("RegOpenKeyExW(write) failed: {e}"))?;

        let server = format!("127.0.0.1:{port}");
        // `<-loopback>` instructs Chromium/Edge/WinInet to ALSO route localhost/127.0.0.1
        // through the local MITM proxy so local-to-prod Map Remote works seamlessly.
        let r1 = reg_write_dword(hkey, "ProxyEnable", 1);
        let r2 = reg_write_string(hkey, "ProxyServer", &server);
        let r3 = reg_write_string(hkey, "ProxyOverride", "<-loopback>");
        let _ = RegCloseKey(hkey);
        r1?;
        r2?;
        r3?;
    }
    notify_wininet_proxy_change();
    Ok(())
}

pub fn restore_system_proxy(snapshot: &SystemProxySnapshot) -> Result<(), String> {
    unsafe {
        let subkey = to_wide_null(INTERNET_SETTINGS_SUBKEY);
        let mut hkey = HKEY::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_WRITE,
            &mut hkey,
        )
        .ok()
        .map_err(|e| format!("RegOpenKeyExW(restore) failed: {e}"))?;

        let r1 = reg_write_dword(hkey, "ProxyEnable", if snapshot.enabled { 1 } else { 0 });
        if snapshot.server.is_empty() {
            reg_delete_value(hkey, "ProxyServer");
        } else {
            let _ = reg_write_string(hkey, "ProxyServer", &snapshot.server);
        }
        if snapshot.override_list.is_empty() {
            reg_delete_value(hkey, "ProxyOverride");
        } else {
            let _ = reg_write_string(hkey, "ProxyOverride", &snapshot.override_list);
        }
        let _ = RegCloseKey(hkey);
        r1?;
    }
    notify_wininet_proxy_change();
    Ok(())
}

pub fn is_root_ca_trusted(fingerprint_hex: &str) -> bool {
    let target = fingerprint_hex.trim().to_ascii_lowercase().replace(':', "");
    if target.is_empty() {
        return false;
    }
    let output = Command::new("certutil")
        .args(["-user", "-store", "Root", "MortisBox Proxy Root CA"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let Ok(out) = output else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let stdout = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
    let compact: String = stdout
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect();
    // Match SHA-1 (40 hex) or SHA-256 (64 hex) or subject presence
    if compact.contains(&target) {
        return true;
    }
    stdout.contains("mortisbox proxy root ca")
}

pub fn install_root_ca(cert_path: &Path) -> Result<(), String> {
    let out = Command::new("certutil")
        .arg("-user")
        .arg("-addstore")
        .arg("Root")
        .arg(cert_path)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to launch certutil: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Err(if !err.is_empty() { err } else { stdout })
    }
}

pub fn uninstall_root_ca() -> Result<(), String> {
    let _ = Command::new("certutil")
        .args(["-user", "-delstore", "Root", "MortisBox Proxy Root CA"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    Ok(())
}

fn process_name_from_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let full = OsString::from_wide(&buf[..len as usize])
            .to_string_lossy()
            .into_owned();
        Path::new(&full)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
    }
}

fn find_pid_by_local_port_v4(src_port: u16, dst_port: u16) -> Option<u32> {
    let src_be = src_port.to_be() as u32;
    let dst_be = dst_port.to_be() as u32;
    unsafe {
        let mut size = 0u32;
        let ret = GetExtendedTcpTable(
            None,
            &mut size,
            false.into(),
            AF_INET.0 as u32,
            TCP_TABLE_OWNER_PID_CONNECTIONS,
            0,
        );
        if ret != ERROR_INSUFFICIENT_BUFFER.0 && ret != NO_ERROR.0 {
            return None;
        }
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize + 1024];
        size = buf.len() as u32;
        let ret2 = GetExtendedTcpTable(
            Some(buf.as_mut_ptr() as *mut _),
            &mut size,
            false.into(),
            AF_INET.0 as u32,
            TCP_TABLE_OWNER_PID_CONNECTIONS,
            0,
        );
        if ret2 != NO_ERROR.0 {
            return None;
        }
        let table = &*(buf.as_ptr() as *const MIB_TCPTABLE_OWNER_PID);
        let count = table.dwNumEntries as usize;
        let rows = std::slice::from_raw_parts(table.table.as_ptr(), count);
        for row in rows {
            let local_port = row.dwLocalPort & 0xFFFF;
            let remote_port = row.dwRemotePort & 0xFFFF;
            if local_port == src_be && remote_port == dst_be {
                return Some(row.dwOwningPid);
            }
        }
        // Fallback: match local port only if remote port check missed during transition
        for row in rows {
            if (row.dwLocalPort & 0xFFFF) == src_be {
                return Some(row.dwOwningPid);
            }
        }
    }
    None
}

fn find_pid_by_local_port_v6(src_port: u16, dst_port: u16) -> Option<u32> {
    let src_be = src_port.to_be() as u32;
    let dst_be = dst_port.to_be() as u32;
    unsafe {
        let mut size = 0u32;
        let ret = GetExtendedTcpTable(
            None,
            &mut size,
            false.into(),
            AF_INET6.0 as u32,
            TCP_TABLE_OWNER_PID_CONNECTIONS,
            0,
        );
        if ret != ERROR_INSUFFICIENT_BUFFER.0 && ret != NO_ERROR.0 {
            return None;
        }
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize + 1024];
        size = buf.len() as u32;
        let ret2 = GetExtendedTcpTable(
            Some(buf.as_mut_ptr() as *mut _),
            &mut size,
            false.into(),
            AF_INET6.0 as u32,
            TCP_TABLE_OWNER_PID_CONNECTIONS,
            0,
        );
        if ret2 != NO_ERROR.0 {
            return None;
        }
        let table = &*(buf.as_ptr() as *const MIB_TCP6TABLE_OWNER_PID);
        let count = table.dwNumEntries as usize;
        let rows = std::slice::from_raw_parts(table.table.as_ptr(), count);
        for row in rows {
            let local_port = row.dwLocalPort & 0xFFFF;
            let remote_port = row.dwRemotePort & 0xFFFF;
            if local_port == src_be && remote_port == dst_be {
                return Some(row.dwOwningPid);
            }
        }
        for row in rows {
            if (row.dwLocalPort & 0xFFFF) == src_be {
                return Some(row.dwOwningPid);
            }
        }
    }
    None
}

pub fn lookup_client_app_by_peer(peer: SocketAddr, proxy_port: u16) -> String {
    if !peer.ip().is_loopback() {
        return format!("LAN ({})", peer.ip());
    }
    let pid = match peer {
        SocketAddr::V4(_) => find_pid_by_local_port_v4(peer.port(), proxy_port),
        SocketAddr::V6(_) => find_pid_by_local_port_v6(peer.port(), proxy_port),
    };
    pid.and_then(process_name_from_pid)
        .unwrap_or_else(|| "Local".into())
}

pub fn list_running_app_names() -> Vec<String> {
    let mut set = BTreeSet::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return Vec::new();
        };
        let mut entry = PROCESSENTRY32W::default();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let name = wide_slice_to_string(&entry.szExeFile);
                if !name.is_empty()
                    && !name.eq_ignore_ascii_case("System")
                    && !name.eq_ignore_ascii_case("Registry")
                    && !name.eq_ignore_ascii_case("Idle")
                {
                    set.insert(name);
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    set.into_iter().collect()
}
