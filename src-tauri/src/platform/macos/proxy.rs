use crate::platform::{MacOsServiceProxyState, SystemProxySnapshot};
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::Path;
use std::process::Command;

fn list_macos_network_services() -> Vec<String> {
    let Ok(out) = Command::new("networksetup")
        .arg("-listallnetworkservices")
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .skip(1)
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty() && !l.starts_with('*'))
        .collect()
}

fn parse_networksetup_proxy_output(raw: &str) -> (bool, String, u16) {
    let mut enabled = false;
    let mut server = String::new();
    let mut port = 0u16;
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(v) = trimmed.strip_prefix("Enabled:") {
            enabled = v.trim().eq_ignore_ascii_case("yes");
        } else if let Some(v) = trimmed.strip_prefix("Server:") {
            server = v.trim().to_string();
        } else if let Some(v) = trimmed.strip_prefix("Port:") {
            port = v.trim().parse().unwrap_or(0);
        }
    }
    (enabled, server, port)
}

pub fn read_system_proxy() -> Result<SystemProxySnapshot, String> {
    let services = list_macos_network_services();
    let mut states = Vec::new();
    let mut primary_enabled = false;
    let mut primary_server = String::new();

    for svc in services {
        let web = Command::new("networksetup")
            .args(["-getwebproxy", &svc])
            .output()
            .ok()
            .map(|o| parse_networksetup_proxy_output(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or((false, String::new(), 0));
        let secure = Command::new("networksetup")
            .args(["-getsecurewebproxy", &svc])
            .output()
            .ok()
            .map(|o| parse_networksetup_proxy_output(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or((false, String::new(), 0));

        if !primary_enabled && web.0 && !web.1.is_empty() && web.2 > 0 {
            primary_enabled = true;
            primary_server = format!("{}:{}", web.1, web.2);
        } else if !primary_enabled && secure.0 && !secure.1.is_empty() && secure.2 > 0 {
            primary_enabled = true;
            primary_server = format!("{}:{}", secure.1, secure.2);
        }

        states.push(MacOsServiceProxyState {
            service: svc,
            http_enabled: web.0,
            http_server: web.1,
            http_port: web.2,
            https_enabled: secure.0,
            https_server: secure.1,
            https_port: secure.2,
        });
    }

    Ok(SystemProxySnapshot {
        platform: "macos".into(),
        enabled: primary_enabled,
        server: primary_server,
        override_list: String::new(),
        macos_services: states,
    })
}

pub fn set_system_proxy(port: u16) -> Result<(), String> {
    let services = list_macos_network_services();
    if services.is_empty() {
        return Err("No active macOS network services found".into());
    }
    let port_str = port.to_string();
    let mut any_ok = false;
    for svc in &services {
        let r1 = Command::new("networksetup")
            .args(["-setwebproxy", svc, "127.0.0.1", &port_str])
            .status();
        let r2 = Command::new("networksetup")
            .args(["-setsecurewebproxy", svc, "127.0.0.1", &port_str])
            .status();
        let _ = Command::new("networksetup")
            .args(["-setwebproxystate", svc, "on"])
            .status();
        let _ = Command::new("networksetup")
            .args(["-setsecurewebproxystate", svc, "on"])
            .status();
        if r1.map(|s| s.success()).unwrap_or(false) || r2.map(|s| s.success()).unwrap_or(false) {
            any_ok = true;
        }
    }
    if any_ok {
        Ok(())
    } else {
        Err("Failed to configure macOS system proxy via networksetup".into())
    }
}

pub fn restore_system_proxy(snapshot: &SystemProxySnapshot) -> Result<(), String> {
    let services: Vec<MacOsServiceProxyState> = if snapshot.macos_services.is_empty() {
        list_macos_network_services()
            .into_iter()
            .map(|service| MacOsServiceProxyState {
                service,
                http_enabled: false,
                http_server: String::new(),
                http_port: 0,
                https_enabled: false,
                https_server: String::new(),
                https_port: 0,
            })
            .collect()
    } else {
        snapshot.macos_services.clone()
    };

    for st in services {
        if st.http_enabled && !st.http_server.is_empty() && st.http_port > 0 {
            let p = st.http_port.to_string();
            let _ = Command::new("networksetup")
                .args(["-setwebproxy", &st.service, &st.http_server, &p])
                .status();
            let _ = Command::new("networksetup")
                .args(["-setwebproxystate", &st.service, "on"])
                .status();
        } else {
            let _ = Command::new("networksetup")
                .args(["-setwebproxystate", &st.service, "off"])
                .status();
        }

        if st.https_enabled && !st.https_server.is_empty() && st.https_port > 0 {
            let p = st.https_port.to_string();
            let _ = Command::new("networksetup")
                .args(["-setsecurewebproxy", &st.service, &st.https_server, &p])
                .status();
            let _ = Command::new("networksetup")
                .args(["-setsecurewebproxystate", &st.service, "on"])
                .status();
        } else {
            let _ = Command::new("networksetup")
                .args(["-setsecurewebproxystate", &st.service, "off"])
                .status();
        }
    }
    Ok(())
}

pub fn is_root_ca_trusted(fingerprint_hex: &str) -> bool {
    let target = fingerprint_hex.trim().to_ascii_lowercase().replace(':', "");
    let Ok(out) = Command::new("security")
        .args(["find-certificate", "-c", "MortisBox Proxy Root CA", "-Z"])
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let stdout = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
    if !target.is_empty() {
        let compact: String = stdout.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        if compact.contains(&target) {
            return true;
        }
    }
    stdout.contains("mortisbox proxy root ca")
}

pub fn install_root_ca(cert_path: &Path) -> Result<(), String> {
    let keychain = dirs::home_dir()
        .map(|h| h.join("Library/Keychains/login.keychain-db"))
        .unwrap_or_else(|| Path::new("/Library/Keychains/System.keychain").to_path_buf());
    let out = Command::new("security")
        .arg("add-trusted-cert")
        .arg("-r")
        .arg("trustRoot")
        .arg("-k")
        .arg(&keychain)
        .arg(cert_path)
        .output()
        .map_err(|e| format!("Failed to invoke security CLI: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn uninstall_root_ca() -> Result<(), String> {
    let _ = Command::new("security")
        .args(["delete-certificate", "-c", "MortisBox Proxy Root CA"])
        .output();
    Ok(())
}

pub fn lookup_client_app_by_peer(peer: SocketAddr, _proxy_port: u16) -> String {
    if !peer.ip().is_loopback() {
        return format!("LAN ({})", peer.ip());
    }
    let arg = format!("-iTCP:{}", peer.port());
    if let Ok(out) = Command::new("lsof")
        .args(["-nP", &arg, "-sTCP:ESTABLISHED", "-F", "c"])
        .output()
    {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                if let Some(name) = line.strip_prefix('c') {
                    let trimmed = name.trim();
                    if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("mortisbox") {
                        return trimmed.to_string();
                    }
                }
            }
        }
    }
    "Local".into()
}

pub fn list_running_app_names() -> Vec<String> {
    let mut set = BTreeSet::new();
    if let Ok(out) = Command::new("ps").args(["-eo", "comm="]).output() {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let name = Path::new(line.trim())
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if !name.is_empty() {
                    set.insert(name);
                }
            }
        }
    }
    set.into_iter().collect()
}
