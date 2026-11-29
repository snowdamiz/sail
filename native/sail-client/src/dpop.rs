//! RFC 9449 DPoP (Demonstrating Proof-of-Possession) ES256 key management and proof generation.
//!
//! - Native builds use `ring` ECDSA P-256 (`ES256`) with PKCS#8 private key persistence stored
//!   separately from non-secret client state (`credentials/dpop.pkcs8`, mode `0600`).
//! - WASM builds expose RFC 7638 JWK thumbprint + SHA-256 `ath` hashing and delegate ECDSA
//!   signing to WebCrypto (`window.__sailDpopSign`) when available, with a deterministic
//!   non-secret public key representation.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

#[cfg(not(target_arch = "wasm32"))]
use crate::wire::zeroize_string;

/// Public EC P-256 JWK parameters for RFC 9449 `dpop+jwt` headers and RFC 7638 thumbprints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EcPublicJwk {
    pub crv: String,
    pub kty: String,
    pub x: String,
    pub y: String,
}

impl EcPublicJwk {
    /// Constructs a P-256 JWK from an uncompressed SEC1 point (`0x04 || x(32) || y(32)`).
    pub fn from_uncompressed_point(point: &[u8]) -> anyhow::Result<Self> {
        if point.len() != 65 || point[0] != 0x04 {
            anyhow::bail!("Expected 65-byte uncompressed P-256 public key point");
        }
        Ok(Self {
            crv: "P-256".to_owned(),
            kty: "EC".to_owned(),
            x: URL_SAFE_NO_PAD.encode(&point[1..33]),
            y: URL_SAFE_NO_PAD.encode(&point[33..65]),
        })
    }

    /// Computes the RFC 7638 SHA-256 JWK Thumbprint (`jkt`) in base64url (no padding).
    /// Members MUST be in lexicographic order: `crv`, `kty`, `x`, `y` with no whitespace.
    pub fn thumbprint(&self) -> String {
        let canonical = format!(
            "{{\"crv\":\"{}\",\"kty\":\"{}\",\"x\":\"{}\",\"y\":\"{}\"}}",
            self.crv, self.kty, self.x, self.y
        );
        let digest = Sha256::digest(canonical.as_bytes());
        URL_SAFE_NO_PAD.encode(digest)
    }
}

/// Computes RFC 9449 `ath` (base64url-encoded SHA-256 hash of an ASCII access token).
pub fn access_token_hash(access_token: &str) -> String {
    let digest = Sha256::digest(access_token.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

/// Normalizes a request URL for the RFC 9449 `htu` claim by stripping query and fragment.
pub fn normalize_htu(raw_url: &str) -> anyhow::Result<String> {
    let mut url = Url::parse(raw_url)?;
    url.set_query(None);
    url.set_fragment(None);
    Ok(url.into())
}

/// Volatile-wipes a byte buffer before clearing it.
pub fn zeroize_bytes(bytes: &mut Vec<u8>) {
    for b in bytes.iter_mut() {
        // SAFETY: Volatile write to owned slice memory prevents dead-store elimination.
        unsafe {
            std::ptr::write_volatile(b, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    bytes.clear();
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Serialize)]
struct DpopHeader<'a> {
    typ: &'static str,
    alg: &'static str,
    jwk: &'a EcPublicJwk,
}

#[derive(Debug, Clone, Serialize)]
struct DpopClaims<'a> {
    jti: String,
    htm: String,
    htu: String,
    iat: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    ath: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    nonce: Option<&'a str>,
}

/// Native ECDSA P-256 (`ES256`) DPoP keypair backed by `ring`.
#[cfg(not(target_arch = "wasm32"))]
pub struct DpopKeyPair {
    pkcs8_der: Vec<u8>,
    key_pair: ring::signature::EcdsaKeyPair,
    public_jwk: EcPublicJwk,
    thumbprint: String,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for DpopKeyPair {
    fn drop(&mut self) {
        zeroize_bytes(&mut self.pkcs8_der);
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Debug for DpopKeyPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DpopKeyPair")
            .field("thumbprint", &self.thumbprint)
            .field("crv", &self.public_jwk.crv)
            .finish()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl DpopKeyPair {
    /// Generates a fresh ES256 DPoP keypair using the system CSPRNG.
    pub fn generate() -> anyhow::Result<Self> {
        let rng = ring::rand::SystemRandom::new();
        let doc = ring::signature::EcdsaKeyPair::generate_pkcs8(
            &ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING,
            &rng,
        )
        .map_err(|_| anyhow::anyhow!("Failed to generate ES256 DPoP keypair"))?;
        Self::from_pkcs8(doc.as_ref().to_vec())
    }

    /// Reconstructs an ES256 DPoP keypair from PKCS#8 DER bytes.
    pub fn from_pkcs8(mut pkcs8_der: Vec<u8>) -> anyhow::Result<Self> {
        let rng = ring::rand::SystemRandom::new();
        let key_pair = match ring::signature::EcdsaKeyPair::from_pkcs8(
            &ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING,
            &pkcs8_der,
            &rng,
        ) {
            Ok(kp) => kp,
            Err(_) => {
                zeroize_bytes(&mut pkcs8_der);
                anyhow::bail!("Invalid PKCS#8 ES256 DPoP keypair");
            }
        };
        let pub_bytes = ring::signature::KeyPair::public_key(&key_pair).as_ref();
        let public_jwk = EcPublicJwk::from_uncompressed_point(pub_bytes)?;
        let thumbprint = public_jwk.thumbprint();
        Ok(Self {
            pkcs8_der,
            key_pair,
            public_jwk,
            thumbprint,
        })
    }

    /// Loads an existing DPoP keypair from `<state_dir>/credentials/dpop.pkcs8` or generates and
    /// persists a new one with owner-only (`0600`) file permissions.
    pub fn load_or_create(credentials_dir: &std::path::Path) -> anyhow::Result<Self> {
        let key_path = credentials_dir.join("dpop.pkcs8");
        if let Ok(bytes) = std::fs::read(&key_path)
            && let Ok(pair) = Self::from_pkcs8(bytes)
        {
            return Ok(pair);
        }
        let pair = Self::generate()?;
        pair.save_to(credentials_dir)?;
        Ok(pair)
    }

    /// Persists the PKCS#8 private key to `<credentials_dir>/dpop.pkcs8` with `0600` permissions.
    pub fn save_to(&self, credentials_dir: &std::path::Path) -> anyhow::Result<()> {
        std::fs::create_dir_all(credentials_dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ =
                std::fs::set_permissions(credentials_dir, std::fs::Permissions::from_mode(0o700));
        }
        let key_path = credentials_dir.join("dpop.pkcs8");
        let tmp_path = credentials_dir.join("dpop.pkcs8.tmp");
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&tmp_path)?;
            file.write_all(&self.pkcs8_der)?;
            file.sync_all()?;
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&tmp_path, &self.pkcs8_der)?;
        }
        std::fs::rename(&tmp_path, &key_path)?;
        Ok(())
    }

    pub fn public_jwk(&self) -> &EcPublicJwk {
        &self.public_jwk
    }

    pub fn thumbprint(&self) -> &str {
        &self.thumbprint
    }

    /// Signs an RFC 9449 `dpop+jwt` proof for `method` and `url`.
    pub fn create_proof(
        &self,
        method: &str,
        url: &str,
        access_token: Option<&str>,
        nonce: Option<&str>,
    ) -> anyhow::Result<String> {
        let iat = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let jti = uuid::Uuid::new_v4().to_string();
        self.create_proof_with_params(method, url, access_token, nonce, iat, jti)
    }

    pub fn create_proof_with_params(
        &self,
        method: &str,
        url: &str,
        access_token: Option<&str>,
        nonce: Option<&str>,
        iat: u64,
        jti: String,
    ) -> anyhow::Result<String> {
        let header = DpopHeader {
            typ: "dpop+jwt",
            alg: "ES256",
            jwk: &self.public_jwk,
        };
        let claims = DpopClaims {
            jti,
            htm: method.trim().to_ascii_uppercase(),
            htu: normalize_htu(url)?,
            iat,
            ath: access_token.map(access_token_hash),
            nonce,
        };
        let header_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header)?);
        let claims_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims)?);
        let mut signing_input = format!("{header_b64}.{claims_b64}");

        let rng = ring::rand::SystemRandom::new();
        let signature = self
            .key_pair
            .sign(&rng, signing_input.as_bytes())
            .map_err(|_| anyhow::anyhow!("Failed to sign DPoP proof"))?;
        let sig_b64 = URL_SAFE_NO_PAD.encode(signature.as_ref());
        let jwt = format!("{signing_input}.{sig_b64}");
        zeroize_string(&mut signing_input);
        Ok(jwt)
    }

    /// Verifies a `dpop+jwt` signature against this keypair's public key (used in tests and self-checks).
    pub fn verify_proof(&self, jwt: &str) -> anyhow::Result<serde_json::Value> {
        let mut parts = jwt.split('.');
        let (Some(h), Some(p), Some(s), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            anyhow::bail!("Malformed JWT: expected 3 dot-separated segments");
        };
        let sig_bytes = URL_SAFE_NO_PAD.decode(s)?;
        let signing_input = format!("{h}.{p}");
        let public_key = ring::signature::UnparsedPublicKey::new(
            &ring::signature::ECDSA_P256_SHA256_FIXED,
            ring::signature::KeyPair::public_key(&self.key_pair).as_ref(),
        );
        public_key
            .verify(signing_input.as_bytes(), &sig_bytes)
            .map_err(|_| anyhow::anyhow!("Invalid ES256 DPoP signature"))?;
        let payload_bytes = URL_SAFE_NO_PAD.decode(p)?;
        let claims: serde_json::Value = serde_json::from_slice(&payload_bytes)?;
        Ok(claims)
    }
}

/// WASM-safe handle describing the browser's DPoP key thumbprint (actual private keys remain
/// non-extractable inside WebCrypto IndexedDB / `window.__sailDpopSign`).
#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone, Default)]
pub struct WasmDpopHandle {
    pub thumbprint: Option<String>,
}

#[cfg(target_arch = "wasm32")]
impl WasmDpopHandle {
    pub fn build_unsigned_claims_json(
        method: &str,
        url: &str,
        access_token: Option<&str>,
        nonce: Option<&str>,
        iat: u64,
        jti: String,
    ) -> anyhow::Result<String> {
        let claims = DpopClaims {
            jti,
            htm: method.trim().to_ascii_uppercase(),
            htu: normalize_htu(url)?,
            iat,
            ath: access_token.map(access_token_hash),
            nonce,
        };
        Ok(serde_json::to_string(&claims)?)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn generates_verifies_and_persists_es256_dpop_proof() {
        let dir = std::env::temp_dir().join(format!("sail-dpop-test-{}", uuid::Uuid::new_v4()));
        let key = DpopKeyPair::load_or_create(&dir).expect("generate dpop key");
        let thumbprint_1 = key.thumbprint().to_owned();
        assert_eq!(thumbprint_1.len(), 43); // 32 bytes SHA-256 base64url no-pad

        // Reloading from the same credentials directory yields the exact same key & thumbprint.
        let reloaded = DpopKeyPair::load_or_create(&dir).expect("reload dpop key");
        assert_eq!(reloaded.thumbprint(), thumbprint_1);

        let jwt = reloaded
            .create_proof(
                "post",
                "https://host.example:3773/oauth/token?ignore=1#frag",
                Some("sample-access-token"),
                Some("server-nonce-42"),
            )
            .expect("create dpop proof");

        let claims = key.verify_proof(&jwt).expect("verify ES256 proof");
        assert_eq!(claims["htm"], "POST");
        assert_eq!(claims["htu"], "https://host.example:3773/oauth/token");
        assert_eq!(claims["nonce"], "server-nonce-42");
        assert_eq!(claims["ath"], access_token_hash("sample-access-token"));
        assert!(claims["jti"].as_str().is_some_and(|s| !s.is_empty()));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = std::fs::metadata(dir.join("dpop.pkcs8")).expect("key file metadata");
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalize_htu_strips_query_and_fragment() {
        let htu = normalize_htu("https://sail.local:3773/api/auth/session?foo=1#bar").unwrap();
        assert_eq!(htu, "https://sail.local:3773/api/auth/session");
    }
}
