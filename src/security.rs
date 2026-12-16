//! Origin allowlist and Ed25519 request signatures.
//!
//! Signed text (lines separated by `\n`):
//! ```text
//! <call>
//! <id>
//! <timestamp (ms)>
//! <sha256_hex(params JSON text)>
//! ```
//! `params` is hashed byte for byte as the client sent it, which avoids
//! any JSON canonicalization problem.

use crate::config::Config;
use crate::protocol::ApiError;
use anyhow::{anyhow, bail, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use ed25519_dalek::{Signature, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// The rules that apply to an origin.
#[derive(Clone, PartialEq)]
pub struct Rules {
    pub require_signature: bool,
    pub key: Option<VerifyingKey>,
    pub printer: Option<String>,
}

pub struct Site {
    pub printer: Option<String>,
    pub pattern: String,
    pub require_signature: bool,
    pub key: Option<VerifyingKey>,
}

pub struct Security {
    sites: RwLock<Vec<Site>>,
    max_skew_ms: i64,
    /// Recently seen signatures (replay protection) -> expiry (ms).
    seen: Mutex<HashMap<String, i64>>,
}

pub struct SignedParts<'a> {
    pub call: &'a str,
    pub id: &'a str,
    pub params_raw: &'a str,
    pub timestamp: Option<i64>,
    pub signature: Option<&'a str>,
}

impl Security {
    pub fn from_config(cfg: &Config) -> Result<Self> {
        Ok(Self {
            sites: RwLock::new(Self::load_sites(cfg)?),
            max_skew_ms: cfg.max_clock_skew_secs * 1000,
            seen: Mutex::new(HashMap::new()),
        })
    }

    /// Replaces the site list. Seen signatures are kept, so replay protection holds.
    pub fn reload(&self, cfg: &Config) -> Result<()> {
        let sites = Self::load_sites(cfg)?;
        *self.sites.write().unwrap() = sites;
        Ok(())
    }

    fn load_sites(cfg: &Config) -> Result<Vec<Site>> {
        let mut sites = Vec::new();
        for s in &cfg.sites {
            let key = s.public_key.as_deref().map(parse_public_key).transpose()?;
            if s.require_signature && key.is_none() {
                bail!("{}: signature required but no public_key", s.origin);
            }
            sites.push(Site {
                pattern: s.origin.trim_end_matches('/').to_string(),
                require_signature: s.require_signature,
                key,
                printer: s.printer.clone(),
            });
        }
        Ok(sites)
    }

    /// Rules of the first site entry matching the origin. `None` if not allowed.
    pub fn site_for_origin(&self, origin: &str) -> Option<Rules> {
        if origin.is_empty() {
            return None;
        }
        let sites = self.sites.read().unwrap();
        let s = sites.iter().find(|s| origin_matches(&s.pattern, origin))?;
        Some(Rules {
            require_signature: s.require_signature,
            key: s.key,
            printer: s.printer.clone(),
        })
    }

    /// Verifies a request; returns the site's rules if it is valid.
    pub fn check(&self, origin: &str, req: &SignedParts<'_>) -> Result<Rules, ApiError> {
        let Some(rules) = self.site_for_origin(origin) else {
            return Err(ApiError::new("origin_rejected", "This site is no longer allowed"));
        };
        if !rules.require_signature {
            return Ok(rules);
        }
        let key = rules.key.expect("validated config");
        let (Some(ts), Some(sig_b64)) = (req.timestamp, req.signature) else {
            return Err(ApiError::new(
                "signature_required",
                "Requests from this site must be signed (timestamp + signature)",
            ));
        };
        let now = now_ms();
        if (now - ts).abs() > self.max_skew_ms {
            return Err(ApiError::new(
                "signature_expired",
                "Invalid signature timestamp; check the computer's clock",
            ));
        }
        let sig_bytes = B64
            .decode(sig_b64.trim())
            .map_err(|_| ApiError::new("signature_invalid", "Signature is not base64"))?;
        let sig_arr: [u8; 64] = sig_bytes
            .as_slice()
            .try_into()
            .map_err(|_| ApiError::new("signature_invalid", "Signature must be 64 bytes"))?;
        let message = signing_message(req.call, req.id, ts, req.params_raw);
        key.verify_strict(message.as_bytes(), &Signature::from_bytes(&sig_arr))
            .map_err(|_| ApiError::new("signature_invalid", "Signature verification failed"))?;

        let mut seen = self.seen.lock().unwrap();
        seen.retain(|_, exp| *exp > now);
        if seen.contains_key(sig_b64) {
            return Err(ApiError::new("replay", "This signature was already used"));
        }
        seen.insert(sig_b64.to_string(), now + 2 * self.max_skew_ms);
        Ok(rules)
    }
}

pub fn signing_message(call: &str, id: &str, timestamp: i64, params_raw: &str) -> String {
    let hash = hex::encode(Sha256::digest(params_raw.as_bytes()));
    format!("{call}\n{id}\n{timestamp}\n{hash}")
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// `*` matches a single segment made of letters, digits and `-`
/// (scheme, one subdomain level, or port). It never covers `.`, `/` or `@`,
/// so tricks like "https://mesutkurt.net.evil.site" do not match.
pub fn origin_matches(pattern: &str, origin: &str) -> bool {
    fn go(p: &[u8], o: &[u8]) -> bool {
        match p.split_first() {
            None => o.is_empty(),
            Some((b'*', rest)) => {
                let mut i = 0;
                while i < o.len() && (o[i].is_ascii_alphanumeric() || o[i] == b'-') {
                    i += 1;
                    if go(rest, &o[i..]) {
                        return true;
                    }
                }
                false
            }
            Some((c, rest)) => !o.is_empty() && c.eq_ignore_ascii_case(&o[0]) && go(rest, &o[1..]),
        }
    }
    go(pattern.as_bytes(), origin.as_bytes())
}

pub fn parse_public_key(b64: &str) -> Result<VerifyingKey> {
    let bytes = B64
        .decode(b64.trim())
        .map_err(|_| anyhow!("public_key is not base64"))?;
    let arr: [u8; 32] = bytes.as_slice().try_into().map_err(|_| {
        anyhow!(
            "public_key must be 32 bytes (Ed25519), got {}",
            bytes.len()
        )
    })?;
    VerifyingKey::from_bytes(&arr).map_err(|e| anyhow!("invalid public_key: {e}"))
}

/// (private key, public key), both base64.
/// The private key is in libsodium format (64 bytes: seed + public) and can be
/// passed directly to PHP's `sodium_crypto_sign_detached()`.
pub fn generate_keypair() -> Result<(String, String)> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| anyhow!("could not generate random bytes: {e}"))?;
    let sk = SigningKey::from_bytes(&seed);
    Ok((
        B64.encode(sk.to_keypair_bytes()),
        B64.encode(sk.verifying_key().to_bytes()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SiteConfig;
    use ed25519_dalek::Signer;

    #[test]
    fn origin_patterns() {
        assert!(origin_matches("https://mesutkurt.net", "https://mesutkurt.net"));
        assert!(origin_matches("https://mesutkurt.net", "HTTPS://MesutKurt.net"));
        assert!(!origin_matches(
            "https://mesutkurt.net",
            "https://mesutkurt.net:8443"
        ));
        assert!(!origin_matches(
            "https://mesutkurt.net",
            "https://mesutkurt.net.evil.site"
        ));
        assert!(origin_matches("*://localhost:*", "http://localhost:3000"));
        assert!(origin_matches("*://localhost:*", "https://localhost:8181"));
        assert!(!origin_matches("*://localhost:*", "http://localhost"));
        assert!(!origin_matches(
            "*://localhost:*",
            "http://localhost.evil.site:80"
        ));
        assert!(origin_matches(
            "https://*.mesutkurt.net",
            "https://panel.mesutkurt.net"
        ));
        assert!(!origin_matches(
            "https://*.mesutkurt.net",
            "https://a.b.mesutkurt.net"
        ));
        assert!(!origin_matches(
            "https://*.mesutkurt.net",
            "https://evil.site/.mesutkurt.net"
        ));
        assert!(!origin_matches("https://*.mesutkurt.net", "https://mesutkurt.net"));
    }

    fn signed_security() -> (Security, SigningKey) {
        let (secret, public) = generate_keypair().unwrap();
        let bytes: [u8; 64] = B64.decode(secret).unwrap().try_into().unwrap();
        let sk = SigningKey::from_keypair_bytes(&bytes).unwrap();
        let cfg = Config {
            sites: vec![SiteConfig {
                origin: "https://mesutkurt.net".into(),
                require_signature: true,
                public_key: Some(public),
                printer: None,
            }],
            ..Config::default()
        };
        (Security::from_config(&cfg).unwrap(), sk)
    }

    #[test]
    fn signature_flow() {
        let (sec, sk) = signed_security();
        let idx = "https://mesutkurt.net";
        assert!(sec.site_for_origin(idx).is_some());
        let params = r#"{"printer":"Zebra","data":"^XA^XZ"}"#;
        let ts = now_ms();
        let sig = B64.encode(
            sk.sign(signing_message("print.raw", "1", ts, params).as_bytes())
                .to_bytes(),
        );
        let parts = |sig: Option<&'static str>, params: &'static str, ts: i64| SignedParts {
            call: "print.raw",
            id: "1",
            params_raw: params,
            timestamp: Some(ts),
            signature: sig,
        };
        let sig: &'static str = Box::leak(sig.into_boxed_str());

        assert_eq!(
            sec.check(idx, &parts(None, params, ts)).err().unwrap().code,
            "signature_required"
        );
        // Changing the params breaks the signature.
        assert_eq!(
            sec.check(
                idx,
                &parts(Some(sig), r#"{"printer":"Baska","data":"^XA^XZ"}"#, ts)
            )
            .err().unwrap()
            .code,
            "signature_invalid"
        );
        sec.check(idx, &parts(Some(sig), params, ts)).unwrap();
        assert_eq!(
            sec.check(idx, &parts(Some(sig), params, ts))
                .err().unwrap()
                .code,
            "replay"
        );
        assert_eq!(
            sec.check(idx, &parts(Some(sig), params, ts - 3_600_000))
                .err().unwrap()
                .code,
            "signature_expired"
        );
        // A reload keeps replay protection; a deleted site is rejected immediately.
        let rules = sec.site_for_origin(idx).unwrap();
        let mut cfg = Config {
            sites: vec![SiteConfig {
                origin: idx.into(),
                require_signature: true,
                public_key: Some(B64.encode(rules.key.unwrap().to_bytes())),
                printer: None,
            }],
            ..Config::default()
        };
        sec.reload(&cfg).unwrap();
        assert_eq!(
            sec.check(idx, &parts(Some(sig), params, ts)).err().unwrap().code,
            "replay"
        );
        cfg.sites.clear();
        sec.reload(&cfg).unwrap();
        assert_eq!(
            sec.check(idx, &parts(Some(sig), params, ts)).err().unwrap().code,
            "origin_rejected"
        );
    }
}
