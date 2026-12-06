use futures_util::StreamExt;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, DigitallySignedStruct, DistinguishedName, Error as RustlsError, SignatureScheme,
};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::error::GlideSendError;
use crate::model::FileSource;

const CERT_FILE_NAME: &str = "cert.der";
const KEY_FILE_NAME: &str = "key.pkcs8.der";

#[derive(Debug, Clone)]
pub struct TlsIdentity {
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
    /// Uppercase SHA-256 hex digest of `cert_der`, matching upstream LocalSend v1.19.0.
    pub fingerprint: String,
}

// Upstream LocalSend uses `ring` for Android portability; rustls 0.23.48+ marks it deprecated for PQ.
#[allow(deprecated)]
pub fn ring_crypto_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

// Kept on `ring` for seamless Android NDK cross-compilation and parity with upstream LocalSend.
#[allow(deprecated)]
pub fn ensure_rustls_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// `bytes` as lowercase hex, the form file checksums are sent in.
pub fn lower_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Uppercase SHA-256 hex digest of certificate DER, matching upstream `fingerprint_from_cert_der`.
pub fn cert_fingerprint_sha256(cert_der: &[u8]) -> String {
    let digest = Sha256::digest(cert_der);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02X}");
    }
    out
}

/// Constant-time ASCII case-insensitive comparison for hex digests and tokens.
pub fn constant_time_hex_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (ba, bb) in a.bytes().zip(b.bytes()) {
        diff |= ba.to_ascii_lowercase() ^ bb.to_ascii_lowercase();
    }
    diff == 0
}

/// Constant-time exact byte comparison for PIN verification.
pub fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut diff = ab.len() ^ bb.len();
    let max_len = ab.len().max(bb.len());
    for i in 0..max_len {
        let x = ab.get(i).copied().unwrap_or(0);
        let y = bb.get(i).copied().unwrap_or(0);
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

pub fn generate_tls_identity(alias: &str) -> Result<TlsIdentity, GlideSendError> {
    ensure_rustls_crypto_provider();
    let alias_dns: String = alias.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    let san = ["localhost".to_string(), "localsend.local".to_string(), alias_dns]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();

    let rcgen::CertifiedKey { cert, key_pair } = rcgen::generate_simple_self_signed(san)?;
    let cert_der = cert.der().to_vec();
    let key_der = key_pair.serialize_der();
    let fingerprint = cert_fingerprint_sha256(&cert_der);

    Ok(TlsIdentity { cert_der, key_der, fingerprint })
}

/// Loads a persisted TLS certificate and private key from `dir` (with `0600` permissions on Unix),
/// or generates and saves a fresh identity if missing or corrupt.
pub fn load_or_create_tls_identity(dir: &Path) -> Result<TlsIdentity, GlideSendError> {
    ensure_rustls_crypto_provider();
    std::fs::create_dir_all(dir)?;

    let cert_path = dir.join(CERT_FILE_NAME);
    let key_path = dir.join(KEY_FILE_NAME);

    if let (Ok(cert_der), Ok(key_der)) = (std::fs::read(&cert_path), std::fs::read(&key_path)) {
        if !cert_der.is_empty() && !key_der.is_empty() {
            let candidate =
                TlsIdentity { fingerprint: cert_fingerprint_sha256(&cert_der), cert_der, key_der };
            if build_rustls_server_config(&candidate).is_ok() {
                return Ok(candidate);
            }
        }
    }

    let created = generate_tls_identity("glidesend")?;
    write_private_file(&cert_path, &created.cert_der)?;
    write_private_file(&key_path, &created.key_der)?;
    Ok(created)
}

fn write_private_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f =
            std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        f.write_all(data)?;
        f.sync_all()?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(())
    }

    #[cfg(not(unix))]
    {
        std::fs::write(path, data)
    }
}

/// Builds an HTTP/1.1-only TLS server configuration (client auth not required so Web Share
/// browsers and plain test clients can connect).
pub fn build_rustls_server_config(
    identity: &TlsIdentity,
) -> Result<Arc<rustls::ServerConfig>, GlideSendError> {
    ensure_rustls_crypto_provider();
    let cert = CertificateDer::from(identity.cert_der.clone());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(identity.key_der.clone()));

    let mut cfg = rustls::ServerConfig::builder().with_no_client_auth().with_single_cert(vec![cert], key)?;
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(cfg))
}

/// Builds the HTTP/1.1 TLS server configuration that also asks the sender for its certificate,
/// as upstream LocalSend does, without requiring one (browsers and plain clients still connect).
/// Any self-signed certificate is accepted; the handshake proves the sender holds its key, so
/// the certificate's SHA-256 identifies the sender.
pub fn build_rustls_server_config_asking_client_cert(
    identity: &TlsIdentity,
) -> Result<Arc<rustls::ServerConfig>, GlideSendError> {
    ensure_rustls_crypto_provider();
    let cert = CertificateDer::from(identity.cert_der.clone());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(identity.key_der.clone()));
    let verifier =
        Arc::new(AnyClientCert { supported_algs: ring_crypto_provider().signature_verification_algorithms });
    let mut cfg = rustls::ServerConfig::builder()
        .with_client_cert_verifier(verifier)
        .with_single_cert(vec![cert], key)?;
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(cfg))
}

/// Accepts any client certificate (LocalSend's are self-signed) but checks the handshake
/// signature, so a sender cannot present a certificate whose key it does not hold.
#[derive(Debug)]
struct AnyClientCert {
    supported_algs: WebPkiSupportedAlgorithms,
}

impl ClientCertVerifier for AnyClientCert {
    fn client_auth_mandatory(&self) -> bool {
        false
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, RustlsError> {
        if end_entity.as_ref().is_empty() {
            return Err(RustlsError::InvalidCertificate(CertificateError::BadEncoding));
        }
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        verify_tls12_signature(message, cert, dss, &self.supported_algs)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        verify_tls13_signature(message, cert, dss, &self.supported_algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.supported_algs.supported_schemes()
    }
}

/// Custom `rustls` certificate verifier that verifies handshake signatures with `ring` and pins
/// the server's end-entity certificate SHA-256 fingerprint (case-insensitively).
#[derive(Debug)]
pub struct PinnedServerCertVerifier {
    expected_fingerprint: Option<String>,
    observed_fingerprint: Arc<Mutex<Option<String>>>,
    supported_algs: WebPkiSupportedAlgorithms,
}

impl PinnedServerCertVerifier {
    pub fn pinned(expected_fingerprint: String) -> Self {
        Self {
            expected_fingerprint: Some(expected_fingerprint),
            observed_fingerprint: Arc::new(Mutex::new(None)),
            supported_algs: ring_crypto_provider().signature_verification_algorithms,
        }
    }

    pub fn unpinned_recording() -> (Self, Arc<Mutex<Option<String>>>) {
        let slot = Arc::new(Mutex::new(None));
        let verifier = Self {
            expected_fingerprint: None,
            observed_fingerprint: slot.clone(),
            supported_algs: ring_crypto_provider().signature_verification_algorithms,
        };
        (verifier, slot)
    }
}

impl ServerCertVerifier for PinnedServerCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        if end_entity.as_ref().is_empty() {
            return Err(RustlsError::InvalidCertificate(CertificateError::BadEncoding));
        }
        let actual_fp = cert_fingerprint_sha256(end_entity.as_ref());
        if let Ok(mut guard) = self.observed_fingerprint.lock() {
            *guard = Some(actual_fp.clone());
        }
        if let Some(expected) = &self.expected_fingerprint {
            if !constant_time_hex_eq(expected, &actual_fp) {
                return Err(RustlsError::InvalidCertificate(
                    CertificateError::ApplicationVerificationFailure,
                ));
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        verify_tls12_signature(message, cert, dss, &self.supported_algs)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        verify_tls13_signature(message, cert, dss, &self.supported_algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.supported_algs.supported_schemes()
    }
}

/// Builds an HTTP/1.1 mTLS `rustls::ClientConfig` presenting `identity` as client certificate
/// and verifying the peer certificate with `verifier`.
pub fn build_rustls_client_config(
    identity: &TlsIdentity,
    verifier: Arc<PinnedServerCertVerifier>,
) -> Result<rustls::ClientConfig, GlideSendError> {
    ensure_rustls_crypto_provider();
    let cert = CertificateDer::from(identity.cert_der.clone());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(identity.key_der.clone()));

    let mut cfg = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_client_auth_cert(vec![cert], key)?;
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(cfg)
}

/// Streams a `FileSource` in bounded chunks to compute lowercase SHA-256 for file content.
pub async fn compute_source_sha256(
    source: &FileSource,
    chunk_bytes: usize,
) -> Result<String, GlideSendError> {
    let mut stream = source.open_stream(chunk_bytes.max(64 * 1024), 4).await?;
    let mut hasher = Sha256::new();
    while let Some(chunk) = stream.next().await {
        hasher.update(&chunk?);
    }
    Ok(lower_hex(&hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_uppercase_fingerprint_and_constant_time_comparisons() {
        let id = generate_tls_identity("Swift Falcon").expect("cert generation");
        assert_eq!(id.fingerprint.len(), 64);
        assert!(id.fingerprint.chars().all(|c| c.is_ascii_digit() || ('A'..='F').contains(&c)));
        assert!(constant_time_hex_eq(&id.fingerprint, &id.fingerprint.to_ascii_lowercase()));
        assert!(!constant_time_hex_eq(&id.fingerprint, &"0".repeat(64)));
        assert!(constant_time_str_eq("4321", "4321"));
        assert!(!constant_time_str_eq("4321", "4322"));
        assert!(!constant_time_str_eq("4321", "432"));
    }
}
