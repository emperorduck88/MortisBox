use crate::models::{ProxyFaultConfig, ProxyRuleFault};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_DELAY_SEC: f64 = 60.0;
pub const MAX_TIMEOUT_SEC: f64 = 120.0;
pub const DEFAULT_TIMEOUT_SEC: f64 = 30.0;
pub const DEFAULT_ERROR_STATUS: u16 = 503;

static RNG_STATE: OnceLock<AtomicU64> = OnceLock::new();

fn next_u64() -> u64 {
    let state = RNG_STATE.get_or_init(|| {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        AtomicU64::new(seed ^ 0xA076_1D64_78BD_642F)
    });
    // SplitMix64 step (zero extra crate dependencies)
    let mut z = state.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn next_unit_f32() -> f32 {
    ((next_u64() >> 40) as f32) / ((1u64 << 24) as f32)
}

/// Clamp seconds to `0.0..=max_sec` and round to 2 decimal places (10ms precision).
pub fn normalize_seconds(raw: f64, max_sec: f64) -> f64 {
    if !raw.is_finite() || raw <= 0.0 {
        return 0.0;
    }
    let clamped = raw.min(max_sec);
    (clamped * 100.0).round() / 100.0
}

/// Convert seconds (rounded to 2 decimal places) into exact milliseconds.
pub fn delay_sec_to_ms(raw: f64) -> u64 {
    if !raw.is_finite() || raw <= 0.0 {
        return 0;
    }
    let clamped = raw.min(MAX_DELAY_SEC);
    let centiseconds = (clamped * 100.0).round() as u64;
    centiseconds * 10
}

pub fn timeout_sec_to_ms(raw: f64) -> u64 {
    let normalized = normalize_seconds(raw, MAX_TIMEOUT_SEC);
    let effective = if normalized <= 0.0 {
        DEFAULT_TIMEOUT_SEC
    } else {
        normalized
    };
    (effective * 100.0).round() as u64 * 10
}

fn normalize_mode(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "timeout" => "timeout".into(),
        "reset" => "reset".into(),
        _ => "status".into(),
    }
}

fn normalize_rate(raw: f32) -> f32 {
    if !raw.is_finite() {
        return 0.0;
    }
    raw.clamp(0.0, 100.0)
}

fn normalize_status(raw: u16) -> u16 {
    if (100..=599).contains(&raw) {
        raw
    } else {
        DEFAULT_ERROR_STATUS
    }
}

pub fn normalize_fault_config(mut cfg: ProxyFaultConfig) -> ProxyFaultConfig {
    cfg.delay_sec = normalize_seconds(cfg.delay_sec, MAX_DELAY_SEC);
    cfg.error_rate_pct = normalize_rate(cfg.error_rate_pct);
    cfg.error_mode = normalize_mode(&cfg.error_mode);
    cfg.error_status = normalize_status(cfg.error_status);
    let t = normalize_seconds(cfg.timeout_sec, MAX_TIMEOUT_SEC);
    cfg.timeout_sec = if t <= 0.0 { DEFAULT_TIMEOUT_SEC } else { t };
    cfg
}

pub fn normalize_rule_fault(fault: Option<ProxyRuleFault>) -> Option<ProxyRuleFault> {
    fault.map(|mut f| {
        f.delay_sec = normalize_seconds(f.delay_sec, MAX_DELAY_SEC);
        f.error_rate_pct = normalize_rate(f.error_rate_pct);
        f.error_mode = normalize_mode(&f.error_mode);
        f.error_status = normalize_status(f.error_status);
        let t = normalize_seconds(f.timeout_sec, MAX_TIMEOUT_SEC);
        f.timeout_sec = if t <= 0.0 { DEFAULT_TIMEOUT_SEC } else { t };
        f
    })
}

/// Checks whether a host (with optional `:port` or IPv6 brackets) points to localhost/loopback.
pub fn is_localhost_host(host: &str) -> bool {
    let trimmed = host.trim().to_ascii_lowercase();
    let stripped = if let Some(rest) = trimmed.strip_prefix('[') {
        rest.split(']').next().unwrap_or(rest)
    } else if let Some((h, p)) = trimmed.rsplit_once(':') {
        if p.chars().all(|c| c.is_ascii_digit()) {
            h
        } else {
            &trimmed
        }
    } else {
        &trimmed
    };
    matches!(stripped, "localhost" | "127.0.0.1" | "::1" | "0.0.0.0")
        || stripped.ends_with(".localhost")
}

#[derive(Debug, Clone)]
pub struct EffectiveFault {
    pub delay_ms: u64,
    pub error_enabled: bool,
    pub error_rate_pct: f32,
    pub error_mode: String,
    pub error_status: u16,
    pub error_body: String,
    pub timeout_ms: u64,
    pub source_label: String,
    pub from_rule: bool,
}

pub fn resolve_effective_fault(
    global: &ProxyFaultConfig,
    rule_fault: Option<&ProxyRuleFault>,
    rule_source: Option<&str>,
    explicit_options_match: bool,
    method: &str,
    host: &str,
    is_short_circuit_mock: bool,
) -> Option<EffectiveFault> {
    let is_options = method.eq_ignore_ascii_case("OPTIONS");

    // 1. Per-rule fault always overrides global (even if delay=0 & error off, acting as bypass)
    if let Some(rf) = rule_fault.filter(|f| f.enabled) {
        if is_options && !explicit_options_match {
            return None;
        }
        let delay_ms = delay_sec_to_ms(rf.delay_sec);
        if delay_ms == 0 && (!rf.error_enabled || rf.error_rate_pct <= 0.0) {
            return None;
        }
        return Some(EffectiveFault {
            delay_ms,
            error_enabled: rf.error_enabled && rf.error_rate_pct > 0.0,
            error_rate_pct: normalize_rate(rf.error_rate_pct),
            error_mode: normalize_mode(&rf.error_mode),
            error_status: normalize_status(rf.error_status),
            error_body: rf.error_body.clone(),
            timeout_ms: timeout_sec_to_ms(rf.timeout_sec),
            source_label: rule_source
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Rule Fault")
                .to_string(),
            from_rule: true,
        });
    }

    // 2. Fallback to global fault config
    if !global.enabled {
        return None;
    }
    if is_options && global.bypass_options {
        return None;
    }
    if global.bypass_localhost && is_localhost_host(host) {
        return None;
    }
    if !global.apply_to_mock && is_short_circuit_mock {
        return None;
    }
    let delay_ms = delay_sec_to_ms(global.delay_sec);
    let error_active = global.error_enabled && global.error_rate_pct > 0.0;
    if delay_ms == 0 && !error_active {
        return None;
    }

    Some(EffectiveFault {
        delay_ms,
        error_enabled: error_active,
        error_rate_pct: normalize_rate(global.error_rate_pct),
        error_mode: normalize_mode(&global.error_mode),
        error_status: normalize_status(global.error_status),
        error_body: global.error_body.clone(),
        timeout_ms: timeout_sec_to_ms(global.timeout_sec),
        source_label: "Global Fault".into(),
        from_rule: false,
    })
}

pub fn should_trigger_error(fault: &EffectiveFault) -> bool {
    if !fault.error_enabled || fault.error_rate_pct <= 0.0 {
        return false;
    }
    if fault.error_rate_pct >= 100.0 {
        return true;
    }
    next_unit_f32() * 100.0 < fault.error_rate_pct
}

pub fn default_error_body_for_status(status: u16) -> String {
    format!(r#"{{"error":"MortisBox simulated error","status":{status}}}"#)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_sec_rounds_to_two_decimals_and_clamps() {
        assert_eq!(delay_sec_to_ms(0.05), 50);
        assert_eq!(delay_sec_to_ms(0.3), 300);
        assert_eq!(delay_sec_to_ms(1.25), 1250);
        assert_eq!(delay_sec_to_ms(1.256), 1260);
        assert_eq!(delay_sec_to_ms(-3.0), 0);
        assert_eq!(delay_sec_to_ms(f64::NAN), 0);
        assert_eq!(delay_sec_to_ms(999.0), 60_000);
    }

    #[test]
    fn detects_localhost_variants() {
        assert!(is_localhost_host("localhost"));
        assert!(is_localhost_host("localhost:5173"));
        assert!(is_localhost_host("127.0.0.1:3000"));
        assert!(is_localhost_host("[::1]:8080"));
        assert!(is_localhost_host("dev.localhost:80"));
        assert!(!is_localhost_host("api.example.com"));
        assert!(!is_localhost_host("192.168.1.5:8080"));
    }

    #[test]
    fn rule_fault_overrides_global_including_bypass() {
        let global = ProxyFaultConfig {
            enabled: true,
            delay_sec: 1.5,
            error_enabled: true,
            error_rate_pct: 100.0,
            error_mode: "status".into(),
            error_status: 500,
            ..Default::default()
        };

        // Explicit zero/off rule bypasses global
        let bypass_rule = ProxyRuleFault {
            enabled: true,
            delay_sec: 0.0,
            error_enabled: false,
            ..Default::default()
        };
        assert!(resolve_effective_fault(
            &global,
            Some(&bypass_rule),
            Some("Allow Fast"),
            false,
            "GET",
            "api.example.com",
            false
        )
        .is_none());

        // Rule overrides delay & status even on localhost
        let override_rule = ProxyRuleFault {
            enabled: true,
            delay_sec: 0.25,
            error_enabled: true,
            error_rate_pct: 100.0,
            error_mode: "status".into(),
            error_status: 503,
            error_body: String::new(),
            timeout_sec: 30.0,
        };
        let eff = resolve_effective_fault(
            &global,
            Some(&override_rule),
            Some("Slow API"),
            false,
            "GET",
            "localhost:5173",
            true,
        )
        .expect("rule override should apply");
        assert_eq!(eff.delay_ms, 250);
        assert_eq!(eff.error_status, 503);
        assert!(eff.from_rule);
    }

    #[test]
    fn global_respects_bypass_flags() {
        let global = ProxyFaultConfig {
            enabled: true,
            delay_sec: 1.0,
            bypass_localhost: true,
            bypass_options: true,
            apply_to_mock: false,
            ..Default::default()
        };

        assert!(resolve_effective_fault(&global, None, None, false, "OPTIONS", "api.example.com", false).is_none());
        assert!(resolve_effective_fault(&global, None, None, false, "GET", "127.0.0.1:5173", false).is_none());
        assert!(resolve_effective_fault(&global, None, None, false, "GET", "api.example.com", true).is_none());
        assert!(resolve_effective_fault(&global, None, None, false, "GET", "api.example.com", false).is_some());
    }

    #[test]
    fn error_probability_boundaries() {
        let mut eff = EffectiveFault {
            delay_ms: 0,
            error_enabled: true,
            error_rate_pct: 0.0,
            error_mode: "status".into(),
            error_status: 503,
            error_body: String::new(),
            timeout_ms: 30_000,
            source_label: "test".into(),
            from_rule: false,
        };
        assert!(!should_trigger_error(&eff));
        eff.error_rate_pct = 100.0;
        assert!(should_trigger_error(&eff));
    }
}
