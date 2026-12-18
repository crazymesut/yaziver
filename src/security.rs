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
use std::sync::{Mutex, MutexGuard, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// Upper bound of remembered signatures. Only valid signatures are stored, so reaching it
/// takes the site's private key; the limit keeps even that from using unbounded memory.
const MAX_SEEN: usize = 100_000;

/// A signature as verified: replay protection works on these bytes, never on the text,
/// so other spellings of the same signature (e.g. with whitespace) are the same entry.
type SigBytes = [u8; 64];

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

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
    seen: Mutex<HashMap<SigBytes, i64>>,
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
            // Config::validate bounds the setting, this only guards direct construction.
            max_skew_ms: cfg.max_clock_skew_secs.saturating_mul(1000),
            seen: Mutex::new(HashMap::new()),
        })
    }

    /// Replaces the site list. Seen signatures are kept, so replay protection holds.
    pub fn reload(&self, cfg: &Config) -> Result<()> {
        let sites = Self::load_sites(cfg)?;
        *self.sites.write().unwrap_or_else(|e| e.into_inner()) = sites;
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
        let sites = self.sites.read().unwrap_or_else(|e| e.into_inner());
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
            return Err(ApiError::new(
                "origin_rejected",
                "This site is no longer allowed",
            ));
        };
        if !rules.require_signature {
            return Ok(rules);
        }
        // load_sites refuses such a site; this keeps a broken invariant from panicking.
        let Some(key) = rules.key else {
            return Err(ApiError::new("internal", "The site has no public key"));
        };
        let (Some(ts), Some(sig_b64)) = (req.timestamp, req.signature) else {
            return Err(ApiError::new(
                "signature_required",
                "Requests from this site must be signed (timestamp + signature)",
            ));
        };
        let now = now_ms();
        // abs_diff cannot overflow, whatever the client sends (i64::MIN included).
        if now.abs_diff(ts) > self.max_skew_ms.unsigned_abs() {
            return Err(ApiError::new(
                "signature_expired",
                "Invalid signature timestamp; check the computer's clock",
            ));
        }
        let sig_bytes = B64
            .decode(sig_b64.trim())
            .map_err(|_| ApiError::new("signature_invalid", "Signature is not base64"))?;
        let sig_arr: SigBytes = sig_bytes
            .as_slice()
            .try_into()
            .map_err(|_| ApiError::new("signature_invalid", "Signature must be 64 bytes"))?;
        let message = signing_message(req.call, req.id, ts, req.params_raw);
        // verify_strict rejects non-canonical S and small-order points, so a signature has
        // exactly one valid byte form and the cache below cannot be bypassed by malleability.
        key.verify_strict(message.as_bytes(), &Signature::from_bytes(&sig_arr))
            .map_err(|_| ApiError::new("signature_invalid", "Signature verification failed"))?;

        let mut seen = lock(&self.seen);
        seen.retain(|_, exp| *exp > now);
        if seen.contains_key(&sig_arr) {
            return Err(ApiError::new("replay", "This signature was already used"));
        }
        if seen.len() >= MAX_SEEN {
            return Err(ApiError::new(
                "busy",
                "Too many signed requests in a short time; try again shortly",
            ));
        }
        // Kept until the timestamp can no longer pass the window above.
        seen.insert(
            sig_arr,
            ts.saturating_add(self.max_skew_ms).saturating_add(1),
        );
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
///
/// Runs in O(pattern × origin) time: the Origin header comes from the client, and the
/// earlier backtracking version took polynomial time per `*` with patterns like `*-*-*`.
pub fn origin_matches(pattern: &str, origin: &str) -> bool {
    let (p, o) = (pattern.as_bytes(), origin.as_bytes());
    let in_label = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
    // reach[j]: the pattern read so far can end exactly at origin position j.
    let mut reach = vec![false; o.len() + 1];
    reach[0] = true;
    for &c in p {
        let mut next = vec![false; o.len() + 1];
        if c == b'*' {
            // One or more label characters after any reachable position.
            for j in 0..o.len() {
                if (reach[j] || next[j]) && in_label(o[j]) {
                    next[j + 1] = true;
                }
            }
        } else {
            for j in 0..o.len() {
                if reach[j] && c.eq_ignore_ascii_case(&o[j]) {
                    next[j + 1] = true;
                }
            }
        }
        reach = next;
        if !reach.contains(&true) {
            return false;
        }
    }
    reach[o.len()]
}

pub fn parse_public_key(b64: &str) -> Result<VerifyingKey> {
    let bytes = B64
        .decode(b64.trim())
        .map_err(|_| anyhow!("public_key is not base64"))?;
    let arr: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("public_key must be 32 bytes (Ed25519), got {}", bytes.len()))?;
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
        assert!(origin_matches(
            "https://mesutkurt.net",
            "https://mesutkurt.net"
        ));
        assert!(origin_matches(
            "https://mesutkurt.net",
            "HTTPS://MesutKurt.net"
        ));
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
        assert!(!origin_matches(
            "https://*.mesutkurt.net",
            "https://mesutkurt.net"
        ));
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
            .err()
            .unwrap()
            .code,
            "signature_invalid"
        );
        sec.check(idx, &parts(Some(sig), params, ts)).unwrap();
        assert_eq!(
            sec.check(idx, &parts(Some(sig), params, ts))
                .err()
                .unwrap()
                .code,
            "replay"
        );
        assert_eq!(
            sec.check(idx, &parts(Some(sig), params, ts - 3_600_000))
                .err()
                .unwrap()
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
            sec.check(idx, &parts(Some(sig), params, ts))
                .err()
                .unwrap()
                .code,
            "replay"
        );
        cfg.sites.clear();
        sec.reload(&cfg).unwrap();
        assert_eq!(
            sec.check(idx, &parts(Some(sig), params, ts))
                .err()
                .unwrap()
                .code,
            "origin_rejected"
        );
    }

    const SITE: &str = "https://mesutkurt.net";

    fn sign(sk: &SigningKey, call: &str, id: &str, ts: i64, params: &str) -> String {
        B64.encode(
            sk.sign(signing_message(call, id, ts, params).as_bytes())
                .to_bytes(),
        )
    }

    fn check(
        sec: &Security,
        id: &str,
        ts: Option<i64>,
        sig: Option<&str>,
    ) -> Result<Rules, ApiError> {
        sec.check(
            SITE,
            &SignedParts {
                call: "print.raw",
                id,
                params_raw: "{}",
                timestamp: ts,
                signature: sig,
            },
        )
    }

    fn code(r: Result<Rules, ApiError>) -> &'static str {
        r.err().map_or("ok", |e| e.code)
    }

    #[test]
    fn replay_with_another_spelling_of_the_same_signature_is_rejected() {
        let (sec, sk) = signed_security();
        let ts = now_ms();
        let sig = sign(&sk, "print.raw", "1", ts, "{}");
        assert_eq!(code(check(&sec, "1", Some(ts), Some(&sig))), "ok");
        // Same 64 bytes, different text: surrounding whitespace is ignored by the decoder.
        for variant in [format!(" {sig}"), format!("{sig}\n"), format!("\t{sig} ")] {
            assert_eq!(
                code(check(&sec, "1", Some(ts), Some(&variant))),
                "replay",
                "{variant:?}"
            );
        }
        // Non-canonical base64 (trailing bits set, missing padding) is never accepted.
        let unpadded = sig.trim_end_matches('=');
        assert_eq!(
            code(check(&sec, "1", Some(ts), Some(unpadded))),
            "signature_invalid"
        );
        let mut tweaked = sig.clone().into_bytes();
        let last = tweaked.len() - 3; // the character before "=="
        tweaked[last] = if tweaked[last] == b'A' { b'B' } else { b'A' };
        let tweaked = String::from_utf8(tweaked).unwrap();
        assert_ne!(code(check(&sec, "1", Some(ts), Some(&tweaked))), "ok");
    }

    #[test]
    fn timestamps_at_the_integer_limits_do_not_panic() {
        let (sec, sk) = signed_security();
        for ts in [i64::MIN, i64::MIN + 1, -1, 0, i64::MAX - 1, i64::MAX] {
            let sig = sign(&sk, "print.raw", "1", ts, "{}");
            assert_eq!(
                code(check(&sec, "1", Some(ts), Some(&sig))),
                "signature_expired",
                "{ts}"
            );
        }
    }

    #[test]
    fn timestamp_window_edges() {
        let (sec, sk) = signed_security();
        let skew = Config::default().max_clock_skew_secs * 1000;
        let now = now_ms();
        let cases = [
            (now - skew + 5_000, "ok"),
            (now + skew - 5_000, "ok"),
            (now - skew - 5_000, "signature_expired"),
            (now + skew + 5_000, "signature_expired"),
        ];
        for (i, (ts, want)) in cases.into_iter().enumerate() {
            let id = i.to_string();
            let sig = sign(&sk, "print.raw", &id, ts, "{}");
            assert_eq!(
                code(check(&sec, &id, Some(ts), Some(&sig))),
                want,
                "offset {}",
                ts - now
            );
        }
    }

    #[test]
    fn malformed_and_missing_signatures() {
        let (sec, sk) = signed_security();
        let ts = now_ms();
        let good = sign(&sk, "print.raw", "1", ts, "{}");
        assert_eq!(
            code(check(&sec, "1", None, Some(&good))),
            "signature_required"
        );
        assert_eq!(code(check(&sec, "1", Some(ts), None)), "signature_required");
        for bad in [
            "",
            "not base64!",
            "AAAA",
            &B64.encode([0u8; 63]),
            &B64.encode([0u8; 65]),
        ] {
            assert_eq!(
                code(check(&sec, "1", Some(ts), Some(bad))),
                "signature_invalid",
                "{bad:?}"
            );
        }
        // All-zero signature (small-order R, zero S) must not verify.
        assert_eq!(
            code(check(&sec, "1", Some(ts), Some(&B64.encode([0u8; 64])))),
            "signature_invalid"
        );
        // Signed for another call, id or timestamp.
        assert_eq!(
            code(check(&sec, "2", Some(ts), Some(&good))),
            "signature_invalid"
        );
        assert_eq!(
            code(check(&sec, "1", Some(ts + 1), Some(&good))),
            "signature_invalid"
        );
        let other_call = sign(&sk, "print.pdf", "1", ts, "{}");
        assert_eq!(
            code(check(&sec, "1", Some(ts), Some(&other_call))),
            "signature_invalid"
        );
        // Signed by another key.
        let (other, _) = generate_keypair().unwrap();
        let other: [u8; 64] = B64.decode(other).unwrap().try_into().unwrap();
        let other = SigningKey::from_keypair_bytes(&other).unwrap();
        assert_eq!(
            code(check(
                &sec,
                "1",
                Some(ts),
                Some(&sign(&other, "print.raw", "1", ts, "{}"))
            )),
            "signature_invalid"
        );
        // Unknown origin.
        let parts = SignedParts {
            call: "print.raw",
            id: "1",
            params_raw: "{}",
            timestamp: Some(ts),
            signature: Some(&good),
        };
        assert_eq!(
            code(sec.check("https://evil.site", &parts)),
            "origin_rejected"
        );
        assert_eq!(code(sec.check("", &parts)), "origin_rejected");
    }

    #[test]
    fn key_change_takes_effect_immediately() {
        let (sec, old) = signed_security();
        let (new_secret, new_public) = generate_keypair().unwrap();
        let new: [u8; 64] = B64.decode(new_secret).unwrap().try_into().unwrap();
        let new = SigningKey::from_keypair_bytes(&new).unwrap();
        let cfg = Config {
            sites: vec![SiteConfig {
                origin: SITE.into(),
                require_signature: true,
                public_key: Some(new_public),
                printer: Some("Zebra".into()),
            }],
            ..Config::default()
        };
        sec.reload(&cfg).unwrap();
        let ts = now_ms();
        assert_eq!(
            code(check(
                &sec,
                "1",
                Some(ts),
                Some(&sign(&old, "print.raw", "1", ts, "{}"))
            )),
            "signature_invalid"
        );
        let rules = check(
            &sec,
            "2",
            Some(ts),
            Some(&sign(&new, "print.raw", "2", ts, "{}")),
        )
        .unwrap();
        assert_eq!(rules.printer.as_deref(), Some("Zebra"));
    }

    #[test]
    fn unsigned_sites_need_no_signature_but_are_still_origin_bound() {
        let sec = Security::from_config(&Config::default()).unwrap();
        let parts = SignedParts {
            call: "printers.list",
            id: "1",
            params_raw: "{}",
            timestamp: None,
            signature: None,
        };
        assert!(sec.check("http://localhost:3000", &parts).is_ok());
        assert!(sec.check("http://127.0.0.1:8080", &parts).is_ok());
        assert_eq!(
            code(sec.check("http://localhost", &parts)),
            "origin_rejected"
        );
        assert_eq!(
            code(sec.check("https://localhost.evil.site:80", &parts)),
            "origin_rejected"
        );
        assert_eq!(code(sec.check("null", &parts)), "origin_rejected");
        // A site that requires signatures without a key is refused at load time.
        let cfg = Config {
            sites: vec![SiteConfig {
                origin: SITE.into(),
                require_signature: true,
                public_key: None,
                printer: None,
            }],
            ..Config::default()
        };
        assert!(Security::from_config(&cfg).is_err());
    }

    #[test]
    fn replay_cache_is_bounded() {
        let (sec, sk) = signed_security();
        let ts = now_ms();
        {
            let mut seen = sec.seen.lock().unwrap();
            for i in 0..MAX_SEEN {
                let mut k = [0u8; 64];
                k[..8].copy_from_slice(&(i as u64).to_le_bytes());
                seen.insert(k, ts + 60_000);
            }
        }
        let sig = sign(&sk, "print.raw", "1", ts, "{}");
        assert_eq!(code(check(&sec, "1", Some(ts), Some(&sig))), "busy");
        // Expired entries are dropped, which makes room again.
        sec.seen
            .lock()
            .unwrap()
            .values_mut()
            .for_each(|exp| *exp = ts - 1);
        assert_eq!(code(check(&sec, "1", Some(ts), Some(&sig))), "ok");
        assert_eq!(sec.seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn wildcards_stay_inside_one_label() {
        let m = origin_matches;
        assert!(m(
            "https://app-*.mesutkurt.net",
            "https://app-eu.mesutkurt.net"
        ));
        assert!(!m(
            "https://app-*.mesutkurt.net",
            "https://app-.mesutkurt.net"
        ));
        assert!(m("http://localhost:*", "http://localhost:8080"));
        assert!(!m("http://localhost:*", "http://localhost:80@evil.site"));
        assert!(!m("http://localhost:*", "http://localhost:80/x"));
        assert!(m("*://*:*", "http://localhost:1"));
        assert!(!m("*://*:*", "http://a.b:1"));
        assert!(!m("https://*.mesutkurt.net", "https://.mesutkurt.net"));
        assert!(!m(
            "https://*.mesutkurt.net",
            "https://evil_site.mesutkurt.net"
        ));
        assert!(!m("", "https://mesutkurt.net"));
        assert!(!m("https://mesutkurt.net", ""));
        assert!(m("", ""));
    }

    #[test]
    fn wildcard_matching_is_not_exponential() {
        // Many '*' separated by '-' used to backtrack through every split.
        let pattern = "https://*-*-*-*-*-*-*-*.example.org";
        let origin = format!("https://{}a.example.com", "a-".repeat(4000));
        let start = std::time::Instant::now();
        assert!(!origin_matches(pattern, &origin));
        assert!(
            start.elapsed() < std::time::Duration::from_secs(1),
            "{:?}",
            start.elapsed()
        );
    }
}
