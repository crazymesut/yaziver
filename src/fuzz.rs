//! Randomized robustness tests for every parser that sees untrusted input.
//!
//! cargo-fuzz needs a nightly compiler and a library target; this crate is a single
//! binary, so these tests use a small deterministic generator instead and run with the
//! normal `cargo test`. They check that malformed input never panics, never hangs and
//! always produces a well-formed answer. Set `YAZIVER_FUZZ_ITERS` (and optionally
//! `YAZIVER_FUZZ_SEED`) for longer runs, e.g. `YAZIVER_FUZZ_ITERS=200000 cargo test fuzz`.

use crate::config::{Config, NetworkPrinter, SiteConfig};
use crate::printing::{self, DataEncoding, RawJob};
use crate::{invite, protocol, security, sites};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use std::time::{Duration, Instant};

/// xorshift64*: tiny, deterministic, good enough to explore inputs.
struct Rng(u64);

impl Rng {
    fn new(salt: u64) -> Self {
        let seed = std::env::var("YAZIVER_FUZZ_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0x9E37_79B9_7F4A_7C15u64);
        Rng((seed ^ salt.wrapping_mul(0x2545_F491_4F6C_DD1D)) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
    /// Bytes that matter to the parsers under test, plus random ones.
    fn byte(&mut self) -> u8 {
        const INTERESTING: &[u8] =
            b"{}[]\":,.*-_/@:\\ \n\t\r=+0123456789aAzZ%#?\x00\x7f\xff\xc5\x9f";
        if self.below(4) == 0 {
            self.next() as u8
        } else {
            *self.pick(INTERESTING)
        }
    }
    /// A mutated copy of `seed`: flips, inserts, deletes, duplicates and truncates.
    fn mutate(&mut self, seed: &[u8]) -> Vec<u8> {
        let mut v = seed.to_vec();
        for _ in 0..=self.below(6) {
            let at = self.below(v.len() + 1);
            match self.below(6) {
                0 if at < v.len() => v[at] = self.byte(),
                1 => v.insert(at, self.byte()),
                2 if at < v.len() => {
                    v.remove(at);
                }
                3 => {
                    let end = (at + self.below(16)).min(v.len());
                    let chunk = v[at..end].to_vec();
                    v.splice(at..at, chunk);
                }
                4 => v.truncate(at),
                _ => {
                    let n = self.below(64);
                    let junk: Vec<u8> = (0..n).map(|_| self.byte()).collect();
                    v.splice(at..at, junk);
                }
            }
        }
        v
    }
    fn mutate_str(&mut self, seed: &str) -> String {
        String::from_utf8_lossy(&self.mutate(seed.as_bytes())).into_owned()
    }
}

fn iterations(default: usize) -> usize {
    std::env::var("YAZIVER_FUZZ_ITERS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

/// The pre-1.0 recursive matcher, kept as the reference for differential testing.
fn reference_match(p: &[u8], o: &[u8]) -> bool {
    match p.split_first() {
        None => o.is_empty(),
        Some((b'*', rest)) => {
            let mut i = 0;
            while i < o.len() && (o[i].is_ascii_alphanumeric() || o[i] == b'-') {
                i += 1;
                if reference_match(rest, &o[i..]) {
                    return true;
                }
            }
            false
        }
        Some((c, rest)) => {
            !o.is_empty() && c.eq_ignore_ascii_case(&o[0]) && reference_match(rest, &o[1..])
        }
    }
}

#[test]
fn origin_matcher_agrees_with_the_reference() {
    let mut rng = Rng::new(1);
    const PATTERNS: &[&str] = &[
        "*://localhost:*",
        "https://*.mesutkurt.net",
        "https://app-*.example.com",
        "*://*:*",
        "http://127.0.0.1:*",
        "https://mesutkurt.net",
    ];
    const ORIGINS: &[&str] = &[
        "http://localhost:3000",
        "https://panel.mesutkurt.net",
        "https://app-eu.example.com",
        "https://mesutkurt.net",
        "http://127.0.0.1:8080",
    ];
    for _ in 0..iterations(20_000) {
        let p = {
            let seed = rng_pick(&mut rng, PATTERNS);
            rng.mutate(seed.as_bytes())
        };
        let o = {
            let seed = rng_pick(&mut rng, ORIGINS);
            rng.mutate(seed.as_bytes())
        };
        // Short inputs only: the reference is exponential in the worst case.
        let (p, o) = (&p[..p.len().min(40)], &o[..o.len().min(40)]);
        let (ps, os) = (String::from_utf8_lossy(p), String::from_utf8_lossy(o));
        assert_eq!(
            security::origin_matches(&ps, &os),
            reference_match(ps.as_bytes(), os.as_bytes()),
            "pattern {ps:?} origin {os:?}"
        );
    }
}

fn rng_pick<'a>(rng: &mut Rng, items: &[&'a str]) -> &'a str {
    rng.pick(items)
}

#[test]
fn decoders_never_panic() {
    let mut rng = Rng::new(2);
    let seeds = ["^XA^FDşeker^FS^XZ", "1b40 0a", "G0A=", "", "ZZ", "€😀"];
    let charsets = [
        None,
        Some("windows-1254"),
        Some("iso-8859-9"),
        Some("cp857"),
        Some("x"),
        Some(""),
    ];
    for _ in 0..iterations(20_000) {
        let job = RawJob {
            printer: "p".into(),
            data: {
                let seed = rng_pick(&mut rng, &seeds);
                rng.mutate_str(seed)
            },
            encoding: *rng.pick(&[DataEncoding::Plain, DataEncoding::Base64, DataEncoding::Hex]),
            charset: rng.pick(&charsets).map(String::from),
            copies: 1,
            job_name: None,
        };
        if let Err(e) = printing::decode_raw(&job) {
            assert_eq!(e.code, "bad_data");
        }
    }
}

#[test]
fn key_and_signature_parsers_never_panic() {
    let mut rng = Rng::new(3);
    let (secret, public) = security::generate_keypair().unwrap();
    let url_key =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(B64.decode(&public).unwrap());
    let seeds = [
        secret.as_str(),
        public.as_str(),
        url_key.as_str(),
        "",
        "AAAA",
    ];
    for _ in 0..iterations(5_000) {
        let s = {
            let seed = rng_pick(&mut rng, &seeds);
            rng.mutate_str(seed)
        };
        let _ = security::parse_public_key(&s);
        let _ = sites::public_from_any(&s);
        let _ = invite::public_key(&s);
    }
    // Signatures and timestamps at a signed site.
    let cfg = Config {
        sites: vec![SiteConfig {
            origin: "https://a.example".into(),
            require_signature: true,
            public_key: Some(public.clone()),
            printer: None,
        }],
        ..Config::default()
    };
    let sec = security::Security::from_config(&cfg).unwrap();
    let sig = B64.encode([7u8; 64]);
    for _ in 0..iterations(5_000) {
        let s = rng.mutate_str(&sig);
        let ts = match rng.below(4) {
            0 => i64::MIN,
            1 => i64::MAX,
            2 => security::now_ms(),
            _ => rng.next() as i64,
        };
        let parts = security::SignedParts {
            call: "print.raw",
            id: "1",
            params_raw: "{}",
            timestamp: Some(ts),
            signature: Some(&s),
        };
        // Nobody knows a signature over these random messages.
        assert!(sec.check("https://a.example", &parts).is_err());
    }
}

#[test]
fn site_addresses_and_origin_patterns_never_panic() {
    let mut rng = Rng::new(4);
    let seeds = [
        "mesutkurt.net",
        "https://www.mesutkurt.net:8443/a?b#c",
        "http://[::1]:80",
        "localhost",
        "192.168.1.9",
    ];
    for _ in 0..iterations(20_000) {
        let s = {
            let seed = rng_pick(&mut rng, &seeds);
            rng.mutate_str(seed)
        };
        if let Ok(origins) = sites::origins_for(&s) {
            // Whatever is accepted must be a valid, wildcard-free origin.
            for o in origins {
                crate::config::normalize_origin(&o).unwrap();
                assert!(!o.contains('*'), "{o}");
            }
        }
        let _ = crate::config::normalize_origin(&s);
        let _ = crate::printers_cfg::normalize_address(&s);
        let _ = printing::valid_tcp_address(&s);
    }
}

#[test]
fn config_parser_never_panics() {
    let mut rng = Rng::new(5);
    let seeds = [
        crate::config::TEMPLATE,
        "[[aliases]]\nname = \"a\"\nprinter = \"b\"\n[[network_printers]]\nname = \"n\"\naddress = \"1.2.3.4:9100\"\n",
        "listen = \"127.0.0.1:8182\"\n[tls]\nenabled = false\n",
    ];
    for _ in 0..iterations(3_000) {
        let text = {
            let seed = rng_pick(&mut rng, &seeds);
            rng.mutate_str(seed)
        };
        if let Ok(cfg) = toml::from_str::<Config>(&text) {
            if cfg.validate().is_ok() {
                let _ = cfg.warnings();
                security::Security::from_config(&cfg).unwrap();
            }
        }
        let _ = text.parse::<toml_edit::DocumentMut>();
    }
}

#[test]
fn print_option_parser_never_panics() {
    let mut rng = Rng::new(6);
    let seeds = [
        r#"{"media":"A4","fit-to-page":true,"copies":2}"#,
        r#"{"a":null}"#,
        "{}",
    ];
    for _ in 0..iterations(20_000) {
        let text = {
            let seed = rng_pick(&mut rng, &seeds);
            rng.mutate_str(seed)
        };
        if let Ok(job) = serde_json::from_str::<printing::PdfJob>(&format!(
            r#"{{"printer":"p","data":"","options":{text}}}"#
        )) {
            let _ = printing::pdf_options(&job.options);
        }
    }
}

#[tokio::test]
async fn protocol_handler_always_answers_with_valid_json() {
    let mut rng = Rng::new(7);
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        base_dir: dir.path().into(),
        // Only a closed network port: no fuzzed message can reach a real printer.
        network_printers: vec![NetworkPrinter {
            name: "N".into(),
            address: "127.0.0.1:1".into(),
        }],
        ..Config::default()
    };
    let state = crate::server::AppState::new(cfg, dir.path().join("config.toml")).unwrap();
    let seeds = [
        r#"{"id":"1","call":"agent.info","params":{}}"#,
        r#"{"id":"2","call":"print.raw","params":{"printer":"N","data":"1b40","encoding":"hex","copies":2}}"#,
        r#"{"id":"3","call":"print.pdf","params":{"printer":"N","data":"JVBERi0xLjQ=","options":{"media":"A4"}}}"#,
        r#"{"id":"4","call":"printers.default","params":{},"timestamp":1,"signature":"AA=="}"#,
    ];
    for _ in 0..iterations(3_000) {
        let text = {
            let seed = rng_pick(&mut rng, &seeds);
            rng.mutate_str(seed)
        };
        // Mutations that turn into a system printer name would ask CUPS; skip those
        // to keep the test fast and independent of the machine's printers.
        if text.contains("print.") && !text.contains(r#""printer":"N""#) {
            continue;
        }
        let started = Instant::now();
        let reply = protocol::handle_text(&state, "http://localhost:1", &text).await;
        // No message may make the handler hang (backtracking, a stuck lookup...).
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "slow on {text:?}"
        );
        let v: serde_json::Value =
            serde_json::from_str(&reply).unwrap_or_else(|e| panic!("{e}: {reply}"));
        assert!(v["ok"].is_boolean(), "{reply}");
        assert!(v["ok"] == true || v["error"]["code"].is_string(), "{reply}");
    }
}
