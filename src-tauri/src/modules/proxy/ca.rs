use chrono::Datelike;
use parking_lot::Mutex;
use rcgen::{
    BasicConstraints, Certificate, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, SanType,
};
use rustls::ServerConfig;
use rustls_pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_CACHED_LEAF_CERTS: usize = 512;

pub struct CaInfo {
    pub exists: bool,
    pub cert_path: PathBuf,
    pub key_path: PathBuf,
    pub fingerprint: String,
    pub cert_pem: String,
}

pub struct CertificateAuthority {
    ca_cert: Certificate,
    ca_key: KeyPair,
    pub cert_pem: String,
    pub cert_der: Vec<u8>,
    pub fingerprint: String,
    pub cert_path: PathBuf,
    leaf_cache: Mutex<LeafCertCache>,
}

struct LeafCertCache {
    map: HashMap<String, Arc<ServerConfig>>,
    order: VecDeque<String>,
}

impl LeafCertCache {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&self, host: &str) -> Option<Arc<ServerConfig>> {
        self.map.get(host).cloned()
    }

    fn insert(&mut self, host: String, cfg: Arc<ServerConfig>) {
        if self.map.contains_key(&host) {
            self.map.insert(host, cfg);
            return;
        }
        while self.order.len() >= MAX_CACHED_LEAF_CERTS {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            }
        }
        self.order.push_back(host.clone());
        self.map.insert(host, cfg);
    }
}

#[allow(deprecated)]
pub fn ensure_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

pub fn inspect_ca_on_disk(proxy_config_dir: &Path) -> CaInfo {
    let cert_path = proxy_config_dir.join("ca-cert.pem");
    let key_path = proxy_config_dir.join("ca-key.pem");
    if cert_path.exists() && key_path.exists() {
        if let Ok(pem) = fs::read_to_string(&cert_path) {
            let fp = compute_pem_sha256(&pem).unwrap_or_default();
            return CaInfo {
                exists: true,
                cert_path,
                key_path,
                fingerprint: fp,
                cert_pem: pem,
            };
        }
    }
    CaInfo {
        exists: false,
        cert_path,
        key_path,
        fingerprint: String::new(),
        cert_pem: String::new(),
    }
}

fn compute_pem_sha256(pem: &str) -> Option<String> {
    let der = CertificateDer::from_pem_slice(pem.as_bytes()).ok()?;
    Some(format_sha256(der.as_ref()))
}

fn format_sha256(der: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(der);
    let digest = hasher.finalize();
    digest
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn restrict_private_key_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn leaf_validity_window(today: chrono::NaiveDate) -> (chrono::NaiveDate, chrono::NaiveDate) {
    (
        today - chrono::Duration::days(1),
        today + chrono::Duration::days(365),
    )
}

impl CertificateAuthority {
    pub fn load_or_create(proxy_config_dir: &Path) -> Result<Arc<Self>, String> {
        ensure_crypto_provider();
        fs::create_dir_all(proxy_config_dir).map_err(|e| e.to_string())?;
        let cert_path = proxy_config_dir.join("ca-cert.pem");
        let key_path = proxy_config_dir.join("ca-key.pem");

        if cert_path.exists() && key_path.exists() {
            if let Ok(loaded) = Self::load_from_files(&cert_path, &key_path) {
                return Ok(Arc::new(loaded));
            }
        }
        Self::generate_and_save(proxy_config_dir)
    }

    pub fn regenerate(proxy_config_dir: &Path) -> Result<Arc<Self>, String> {
        ensure_crypto_provider();
        fs::create_dir_all(proxy_config_dir).map_err(|e| e.to_string())?;
        let _ = fs::remove_file(proxy_config_dir.join("ca-cert.pem"));
        let _ = fs::remove_file(proxy_config_dir.join("ca-key.pem"));
        Self::generate_and_save(proxy_config_dir)
    }

    fn load_from_files(cert_path: &Path, key_path: &Path) -> Result<Self, String> {
        let cert_pem = fs::read_to_string(cert_path).map_err(|e| e.to_string())?;
        let key_pem = fs::read_to_string(key_path).map_err(|e| e.to_string())?;
        let ca_key = KeyPair::from_pem(&key_pem).map_err(|e| format!("Invalid CA key: {e}"))?;
        let params = CertificateParams::from_ca_cert_pem(&cert_pem)
            .map_err(|e| format!("Invalid CA cert PEM: {e}"))?;
        // Rebuild rcgen Certificate handle for signing leaf certs, while keeping exact stored PEM/DER
        let ca_cert = params
            .self_signed(&ca_key)
            .map_err(|e| format!("Failed to reconstruct CA signer: {e}"))?;
        let der = CertificateDer::from_pem_slice(cert_pem.as_bytes())
            .map_err(|e| format!("Invalid CA DER: {e}"))?;
        let cert_der = der.as_ref().to_vec();
        let fingerprint = format_sha256(&cert_der);

        Ok(Self {
            ca_cert,
            ca_key,
            cert_pem,
            cert_der,
            fingerprint,
            cert_path: cert_path.to_path_buf(),
            leaf_cache: Mutex::new(LeafCertCache::new()),
        })
    }

    fn generate_and_save(proxy_config_dir: &Path) -> Result<Arc<Self>, String> {
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        params
            .distinguished_name
            .push(DnType::CommonName, "MortisBox Proxy Root CA");
        params
            .distinguished_name
            .push(DnType::OrganizationName, "MortisBox Local Dev");
        params.not_before = rcgen::date_time_ymd(2024, 1, 1);
        params.not_after = rcgen::date_time_ymd(2036, 12, 31);

        let ca_key = KeyPair::generate().map_err(|e| format!("CA keygen failed: {e}"))?;
        let ca_cert = params
            .self_signed(&ca_key)
            .map_err(|e| format!("CA self-sign failed: {e}"))?;

        let cert_pem = ca_cert.pem();
        let key_pem = ca_key.serialize_pem();
        let cert_der = ca_cert.der().as_ref().to_vec();
        let fingerprint = format_sha256(&cert_der);

        let cert_path = proxy_config_dir.join("ca-cert.pem");
        let key_path = proxy_config_dir.join("ca-key.pem");
        fs::write(&cert_path, &cert_pem).map_err(|e| e.to_string())?;
        fs::write(&key_path, &key_pem).map_err(|e| e.to_string())?;
        restrict_private_key_permissions(&key_path);

        Ok(Arc::new(Self {
            ca_cert,
            ca_key,
            cert_pem,
            cert_der,
            fingerprint,
            cert_path,
            leaf_cache: Mutex::new(LeafCertCache::new()),
        }))
    }

    fn build_leaf_cert_and_key(
        &self,
        cache_key: &str,
    ) -> Result<(CertificateDer<'static>, PrivateKeyDer<'static>), String> {
        let mut params = CertificateParams::default();
        params
            .distinguished_name
            .push(DnType::CommonName, cache_key.to_string());
        params
            .distinguished_name
            .push(DnType::OrganizationName, "MortisBox Proxy");
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyEncipherment,
        ];
        params.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ServerAuth,
            ExtendedKeyUsagePurpose::ClientAuth,
        ];
        let (nb, na) = leaf_validity_window(chrono::Utc::now().date_naive());
        params.not_before = rcgen::date_time_ymd(nb.year(), nb.month() as u8, nb.day() as u8);
        params.not_after = rcgen::date_time_ymd(na.year(), na.month() as u8, na.day() as u8);

        if let Ok(ip) = cache_key.parse::<IpAddr>() {
            params.subject_alt_names = vec![SanType::IpAddress(ip)];
        } else if let Ok(dns) = cache_key.to_string().try_into() {
            params.subject_alt_names = vec![SanType::DnsName(dns)];
        }

        let leaf_key = KeyPair::generate().map_err(|e| format!("Leaf keygen failed: {e}"))?;
        let leaf_cert = params
            .signed_by(&leaf_key, &self.ca_cert, &self.ca_key)
            .map_err(|e| format!("Leaf cert sign failed: {e}"))?;

        let leaf_der = CertificateDer::from(leaf_cert.der().as_ref().to_vec());
        let key_der = PrivateKeyDer::try_from(leaf_key.serialize_der())
            .map_err(|e| format!("Leaf key DER invalid: {e}"))?;
        Ok((leaf_der, key_der))
    }

    pub fn server_config_for_host(&self, raw_host: &str) -> Result<Arc<ServerConfig>, String> {
        let host = raw_host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase();
        let cache_key = if host.is_empty() {
            "localhost".to_string()
        } else {
            host
        };

        if let Some(cached) = self.leaf_cache.lock().get(&cache_key) {
            return Ok(cached);
        }

        let (leaf_der, key_der) = self.build_leaf_cert_and_key(&cache_key)?;
        let ca_der = CertificateDer::from(self.cert_der.clone());

        let mut cfg = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![leaf_der, ca_der], key_der)
            .map_err(|e| format!("rustls ServerConfig failed: {e}"))?;
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];

        let arc = Arc::new(cfg);
        self.leaf_cache.lock().insert(cache_key, arc.clone());
        Ok(arc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn leaf_cert_validity_respects_ios_825_day_limit_and_matches_reloaded_ca() {
        let dir = std::env::temp_dir().join(format!("mortisbox-ca-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let ca1 = CertificateAuthority::generate_and_save(&dir).expect("generate ca");
        let ca2 = CertificateAuthority::load_or_create(&dir).expect("reload ca");
        assert_eq!(ca1.cert_der, ca2.cert_der);
        assert_eq!(ca1.fingerprint, ca2.fingerprint);

        let today = chrono::Utc::now().date_naive();
        let (nb, na) = leaf_validity_window(today);
        assert!((na - nb).num_days() <= 825);
        assert!((na - nb).num_days() <= 398);

        let (leaf_der, _) = ca2
            .build_leaf_cert_and_key("example.com")
            .expect("build leaf der");
        let nb_utc = nb.format("%y%m%d000000Z").to_string();
        let na_utc = na.format("%y%m%d000000Z").to_string();
        assert!(contains_bytes(leaf_der.as_ref(), nb_utc.as_bytes()));
        assert!(contains_bytes(leaf_der.as_ref(), na_utc.as_bytes()));

        let _cfg = ca2
            .server_config_for_host("example.com")
            .expect("sign leaf cert");
        let _ip_cfg = ca2
            .server_config_for_host("10.0.0.1")
            .expect("sign ip leaf cert");
        let _ = fs::remove_dir_all(&dir);
    }
}
