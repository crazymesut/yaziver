//! WebSocket message format and call dispatch.
//!
//! Request:  `{"id":"1","call":"printers.list","params":{},"timestamp":..., "signature":"..."}`
//! Response: `{"id":"1","ok":true,"result":...}` or `{"id":"1","ok":false,"error":{"code":"...","message":"..."}}`
//! Event:  `{"event":"hello","data":{...}}`

use crate::config::Config;
use crate::history;
use crate::printing::{self, PdfJob, RawJob};
use crate::security::SignedParts;
use crate::server::AppState;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{json, Value};
use tracing::info;

#[derive(Debug, Clone, Serialize)]
pub struct ApiError {
    pub code: &'static str,
    pub message: String,
}

impl ApiError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

#[derive(Deserialize)]
struct Request<'a> {
    id: String,
    call: String,
    #[serde(borrow)]
    params: &'a RawValue,
    #[serde(default)]
    timestamp: Option<i64>,
    #[serde(default)]
    signature: Option<String>,
}

#[derive(Serialize)]
struct Response {
    id: Option<String>,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<ApiError>,
}

pub fn event(name: &str, data: Value) -> String {
    json!({ "event": name, "data": data }).to_string()
}

/// Handles an incoming text message and returns the reply to send.
pub async fn handle_text(state: &AppState, origin: &str, text: &str) -> String {
    let req: Request<'_> = match serde_json::from_str(text) {
        Ok(r) => r,
        Err(e) => {
            return reply(
                None,
                Err(ApiError::new(
                    "bad_request",
                    format!("Invalid request: {e}"),
                )),
            )
        }
    };
    if req.id.is_empty() || req.id.len() > 64 {
        return reply(
            None,
            Err(ApiError::new("bad_request", "id must be 1-64 characters")),
        );
    }
    // Calls are short ASCII names. Checked before anything is logged or signed, so a huge
    // or multi-line "call" cannot flood or forge log lines.
    if !valid_call(&req.call) {
        return reply(
            Some(req.id),
            Err(ApiError::new(
                "bad_request",
                "call must be 1-64 characters: a-z, 0-9, '.' or '_'",
            )),
        );
    }

    let parts = SignedParts {
        call: &req.call,
        id: &req.id,
        params_raw: req.params.get(),
        timestamp: req.timestamp,
        signature: req.signature.as_deref(),
    };
    let rules = match state.security.check(origin, &parts) {
        Ok(r) => r,
        Err(e) => {
            info!(%origin, call = %req.call, code = e.code, "request rejected");
            if req.call.starts_with("print.") {
                let printer = serde_json::from_str::<Value>(req.params.get())
                    .ok()
                    .and_then(|v| v.get("printer")?.as_str().map(String::from))
                    .unwrap_or_default();
                history::record(&state.cfg(), origin, &printer, Some(&e));
            }
            return reply(Some(req.id), Err(e));
        }
    };

    let allowed = rules.printer.as_deref();
    let result = dispatch(state, origin, allowed, &req.call, req.params.get()).await;
    reply(Some(req.id), result)
}

fn reply(id: Option<String>, result: Result<Value, ApiError>) -> String {
    let resp = match result {
        Ok(v) => Response {
            id,
            ok: true,
            result: Some(v),
            error: None,
        },
        Err(e) => Response {
            id,
            ok: false,
            result: None,
            error: Some(e),
        },
    };
    serde_json::to_string(&resp).expect("serializable response")
}

fn params<T: DeserializeOwned>(raw: &str) -> Result<T, ApiError> {
    serde_json::from_str(raw)
        .map_err(|e| ApiError::new("bad_params", format!("Invalid parameters: {e}")))
}

fn to_value<T: Serialize>(v: T) -> Result<Value, ApiError> {
    serde_json::to_value(v).map_err(|e| ApiError::new("internal", e.to_string()))
}

fn valid_call(call: &str) -> bool {
    (1..=64).contains(&call.len())
        && call
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'_')
}

/// A site limited to `allowed` may print to it, under its own name or through any alias:
/// what is compared is the printer the name finally stands for.
fn allow(cfg: &Config, allowed: Option<&str>, printer: &str) -> Result<(), ApiError> {
    match allowed {
        Some(only) if cfg.resolve_alias(only) != printer => Err(ApiError::new(
            "printer_not_allowed",
            format!("This site can only print to '{only}'"),
        )),
        _ => Ok(()),
    }
}

async fn dispatch(
    state: &AppState,
    origin: &str,
    allowed: Option<&str>,
    call: &str,
    raw: &str,
) -> Result<Value, ApiError> {
    let cfg = state.cfg();
    match call {
        "agent.info" => Ok(json!({
            "name": "YaziVer",
            "version": env!("CARGO_PKG_VERSION"),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
        })),
        "printers.list" => {
            let mut list = printing::list(&cfg).await?;
            if let Some(only) = allowed {
                // Limited to an alias: the site sees that alias, not the printer behind it.
                let is_alias = cfg.aliases.iter().any(|a| a.name == only);
                list.retain(|p| !is_alias && p.name == only);
                list.iter_mut().for_each(|p| p.is_default = true);
            }
            // Aliases are listed by name only; what they point to stays private.
            list.extend(
                cfg.aliases
                    .iter()
                    .filter(|a| allowed.is_none_or(|only| cfg.resolve_alias(only) == a.printer))
                    .map(|a| printing::PrinterInfo {
                        name: a.name.clone(),
                        kind: "alias",
                        is_default: false,
                        address: None,
                    }),
            );
            to_value(list)
        }
        "printers.default" => match allowed {
            Some(only) => Ok(json!(only)),
            None => to_value(printing::default_printer(&cfg).await?),
        },
        "print.raw" => {
            let mut job: RawJob = params(raw)?;
            let asked = job.printer.clone();
            job.printer = cfg.resolve_alias(&asked).to_string();
            let res = match allow(&cfg, allowed, &job.printer) {
                Ok(()) => printing::print_raw(&cfg, job).await,
                Err(e) => Err(e),
            };
            history::record(&cfg, origin, &asked, res.as_ref().err());
            let mut res = res?;
            info!(%origin, printer = %res.printer, bytes = res.bytes, copies = res.copies, "raw print");
            res.printer = asked;
            to_value(res)
        }
        "print.pdf" => {
            let mut job: PdfJob = params(raw)?;
            let asked = job.printer.clone();
            job.printer = cfg.resolve_alias(&asked).to_string();
            let res = match allow(&cfg, allowed, &job.printer) {
                Ok(()) => printing::print_pdf(&cfg, job).await,
                Err(e) => Err(e),
            };
            history::record(&cfg, origin, &asked, res.as_ref().err());
            let mut res = res?;
            info!(%origin, printer = %res.printer, bytes = res.bytes, copies = res.copies, "PDF print");
            res.printer = asked;
            to_value(res)
        }
        other => Err(ApiError::new(
            "unknown_call",
            format!("Unknown call: {other}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Alias, NetworkPrinter, SiteConfig};
    use crate::security::{generate_keypair, now_ms, signing_message};
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    use ed25519_dalek::{Signer, SigningKey};
    use tokio::io::AsyncReadExt;

    const SIGNED: &str = "https://shop.example";
    const LIMITED: &str = "https://depo.example";
    const LOCAL: &str = "http://localhost:3000";

    struct World {
        state: AppState,
        key: SigningKey,
        _dir: tempfile::TempDir,
        printer: tokio::task::JoinHandle<Vec<u8>>,
    }

    /// Two network printers ("Etiket" is real, "Kapali" refuses connections), an alias
    /// "label" -> "Etiket", a signed site, a site limited to "label", and localhost.
    async fn world() -> World {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let printer = tokio::spawn(async move {
            let mut got = Vec::new();
            while let Ok(Ok((mut s, _))) =
                tokio::time::timeout(std::time::Duration::from_millis(1500), l.accept()).await
            {
                s.read_to_end(&mut got).await.unwrap();
            }
            got
        });
        let (secret, public) = generate_keypair().unwrap();
        let key = SigningKey::from_keypair_bytes(&B64.decode(secret).unwrap().try_into().unwrap())
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let site = |origin: &str, key: Option<&str>, printer: Option<&str>| SiteConfig {
            origin: origin.into(),
            require_signature: key.is_some(),
            public_key: key.map(String::from),
            printer: printer.map(String::from),
        };
        let cfg = Config {
            base_dir: dir.path().into(),
            sites: vec![
                site(SIGNED, Some(&public), None),
                site(LIMITED, Some(&public), Some("label")),
                site("*://localhost:*", None, None),
            ],
            network_printers: vec![
                NetworkPrinter {
                    name: "Etiket".into(),
                    address: addr,
                },
                NetworkPrinter {
                    name: "Kapali".into(),
                    address: "127.0.0.1:1".into(),
                },
            ],
            aliases: vec![Alias {
                name: "label".into(),
                printer: "Etiket".into(),
            }],
            ..Config::default()
        };
        cfg.validate().unwrap();
        let state = AppState::new(cfg, dir.path().join("config.toml")).unwrap();
        World {
            state,
            key,
            _dir: dir,
            printer,
        }
    }

    impl World {
        async fn send(&self, origin: &str, text: &str) -> Value {
            serde_json::from_str(&handle_text(&self.state, origin, text).await).unwrap()
        }

        async fn call(&self, origin: &str, id: &str, call: &str, params: Value) -> Value {
            let params = params.to_string();
            let ts = now_ms();
            let sig = B64.encode(
                self.key
                    .sign(signing_message(call, id, ts, &params).as_bytes())
                    .to_bytes(),
            );
            let text = format!(
                r#"{{"id":{},"call":{},"params":{params},"timestamp":{ts},"signature":"{sig}"}}"#,
                json!(id),
                json!(call)
            );
            self.send(origin, &text).await
        }
    }

    fn code(v: &Value) -> &str {
        v["error"]["code"].as_str().unwrap_or("ok")
    }

    #[tokio::test]
    async fn malformed_messages_get_an_error_not_a_crash() {
        let w = world().await;
        for (text, want_id) in [
            ("", Value::Null),
            ("not json", Value::Null),
            ("[]", Value::Null),
            ("{}", Value::Null),
            (r#"{"id":"1","call":"agent.info"}"#, Value::Null),
            (r#"{"id":1,"call":"agent.info","params":{}}"#, Value::Null),
            (r#"{"id":"","call":"agent.info","params":{}}"#, Value::Null),
            (
                &format!(
                    r#"{{"id":"{}","call":"agent.info","params":{{}}}}"#,
                    "x".repeat(65)
                ),
                Value::Null,
            ),
            (r#"{"id":"1","call":"","params":{}}"#, json!("1")),
            (
                r#"{"id":"1","call":"agent.info\nINFO forged","params":{}}"#,
                json!("1"),
            ),
            (
                &format!(
                    r#"{{"id":"1","call":"{}","params":{{}}}}"#,
                    "a".repeat(100_000)
                ),
                json!("1"),
            ),
            (
                r#"{"id":"1","call":"agent.info","params":{},"timestamp":"now"}"#,
                Value::Null,
            ),
            (
                r#"{"id":"1","call":"agent.info","params":{},"timestamp":1e300}"#,
                Value::Null,
            ),
        ] {
            let r = w.send(LOCAL, text).await;
            assert_eq!(r["ok"], false, "{text:.80}");
            assert_eq!(code(&r), "bad_request", "{text:.80}");
            assert_eq!(r["id"], want_id, "{text:.80}");
            assert!(
                r["error"]["message"].as_str().unwrap().len() < 300,
                "errors do not echo input"
            );
        }
        let r = w
            .send(LOCAL, r#"{"id":"7","call":"no.such","params":{}}"#)
            .await;
        assert_eq!((code(&r), &r["id"]), ("unknown_call", &json!("7")));
    }

    #[tokio::test]
    async fn invalid_parameters() {
        let w = world().await;
        for params in [
            json!({}),
            json!({"printer": "Etiket"}),
            json!({"printer": 5, "data": "x"}),
            json!({"printer": "Etiket", "data": "x", "copies": "two"}),
            json!({"printer": "Etiket", "data": "x", "encoding": "rot13"}),
            json!({"printer": "Etiket", "data": "x", "extra": true}),
            json!([1, 2]),
            json!(null),
        ] {
            let r = w.call(LOCAL, "1", "print.raw", params.clone()).await;
            assert_eq!(code(&r), "bad_params", "{params}");
        }
    }

    #[tokio::test]
    async fn unsigned_local_site_lists_and_prints() {
        let w = world().await;
        let r = w
            .send(LOCAL, r#"{"id":"1","call":"agent.info","params":{}}"#)
            .await;
        assert_eq!(r["result"]["name"], "YaziVer");
        let list = w
            .send(LOCAL, r#"{"id":"2","call":"printers.list","params":{}}"#)
            .await;
        let names: Vec<_> = list["result"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap())
            .collect();
        assert!(
            names.contains(&"Etiket") && names.contains(&"label"),
            "{names:?}"
        );
        let alias = list["result"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "label")
            .unwrap();
        assert_eq!(alias["kind"], "alias");
        assert!(
            alias.get("address").is_none(),
            "aliases do not reveal the printer behind them"
        );
        let r = w
            .send(LOCAL, r#"{"id":"3","call":"print.raw","params":{"printer":"label","data":"^XA^FDşeker^FS^XZ"}}"#)
            .await;
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(
            r["result"]["printer"], "label",
            "the name the site used is echoed"
        );
        assert_eq!(r["result"]["status"], "sent");
        let r = w
            .send(
                LOCAL,
                r#"{"id":"4","call":"print.raw","params":{"printer":"Kapali","data":"x"}}"#,
            )
            .await;
        assert_eq!(code(&r), "network_error");
        let r = w
            .send(LOCAL, r#"{"id":"5","call":"print.raw","params":{"printer":"tcp://127.0.0.1:9","data":"x"}}"#)
            .await;
        assert_eq!(code(&r), "direct_network_disabled");
        drop(w.state);
        assert_eq!(w.printer.await.unwrap(), "^XA^FDşeker^FS^XZ".as_bytes());
    }

    #[tokio::test]
    async fn signed_site_requires_a_valid_signature() {
        let w = world().await;
        let unsigned = w
            .send(SIGNED, r#"{"id":"1","call":"printers.list","params":{}}"#)
            .await;
        assert_eq!(code(&unsigned), "signature_required");
        let r = w.call(SIGNED, "2", "printers.list", json!({})).await;
        assert_eq!(r["ok"], true, "{r}");
        // The same signed message cannot be sent twice.
        let params = r#"{"printer":"Etiket","data":"A"}"#;
        let ts = now_ms();
        let sig = B64.encode(
            w.key
                .sign(signing_message("print.raw", "3", ts, params).as_bytes())
                .to_bytes(),
        );
        let text = format!(
            r#"{{"id":"3","call":"print.raw","params":{params},"timestamp":{ts},"signature":"{sig}"}}"#
        );
        assert_eq!(w.send(SIGNED, &text).await["ok"], true);
        assert_eq!(code(&w.send(SIGNED, &text).await), "replay");
        // Changing a single byte of params (even whitespace) breaks the signature.
        let tampered = text.replacen(r#""data":"A""#, r#""data": "A""#, 1);
        assert_eq!(code(&w.send(SIGNED, &tampered).await), "signature_invalid");
        // A signature for one site works only on connections from allowed origins.
        assert_eq!(
            code(&w.send("https://evil.example", &text).await),
            "origin_rejected"
        );
        let history = crate::history::read(&w.state.cfg().base_dir);
        assert!(history.iter().any(|h| h.code.as_deref() == Some("replay")));
        assert!(history
            .iter()
            .any(|h| h.code.is_none() && h.printer == "Etiket"));
    }

    #[tokio::test]
    async fn limited_site_cannot_escape_its_printer() {
        let w = world().await;
        // Limited to the alias "label" (-> Etiket): both names reach the same printer.
        for asked in ["label", "Etiket"] {
            let r = w
                .call(
                    LIMITED,
                    asked,
                    "print.raw",
                    json!({"printer": asked, "data": "ok"}),
                )
                .await;
            assert_eq!(r["ok"], true, "{asked}: {r}");
        }
        // Anything else is refused before it reaches a printer.
        for (i, asked) in [
            "Kapali",
            "tcp://127.0.0.1:9",
            "LABEL",
            "label ",
            "Etiket\u{0}",
            "",
        ]
        .iter()
        .enumerate()
        {
            let id = format!("x{i}");
            let r = w
                .call(
                    LIMITED,
                    &id,
                    "print.raw",
                    json!({"printer": asked, "data": "no"}),
                )
                .await;
            assert_eq!(code(&r), "printer_not_allowed", "{asked:?}");
            let r = w
                .call(
                    LIMITED,
                    &format!("p{i}"),
                    "print.pdf",
                    json!({"printer": asked, "data": "JVBERi0="}),
                )
                .await;
            assert_eq!(code(&r), "printer_not_allowed", "{asked:?}");
        }
        // It sees only its alias, and that as its default.
        let list = w.call(LIMITED, "l", "printers.list", json!({})).await;
        assert_eq!(
            list["result"],
            json!([{"name": "label", "kind": "alias", "isDefault": false}])
        );
        let d = w.call(LIMITED, "d", "printers.default", json!({})).await;
        assert_eq!(d["result"], "label");
        drop(w.state);
        assert_eq!(w.printer.await.unwrap(), b"okok");
    }

    #[test]
    fn call_names() {
        for ok in ["agent.info", "print.raw", "a", "x_1.y"] {
            assert!(valid_call(ok), "{ok}");
        }
        for bad in [
            "",
            "Print.raw",
            "print raw",
            "print.raw\n",
            "ş",
            &"a".repeat(65),
        ] {
            assert!(!valid_call(bad), "{bad:?}");
        }
    }
}
