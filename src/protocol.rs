//! WebSocket message format and call dispatch.
//!
//! Request:  `{"id":"1","call":"printers.list","params":{},"timestamp":..., "signature":"..."}`
//! Response: `{"id":"1","ok":true,"result":...}` or `{"id":"1","ok":false,"error":{"code":"...","message":"..."}}`
//! Event:  `{"event":"hello","data":{...}}`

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
                Err(ApiError::new("bad_request", format!("Invalid request: {e}"))),
            )
        }
    };
    if req.id.is_empty() || req.id.len() > 64 {
        return reply(
            None,
            Err(ApiError::new("bad_request", "id must be 1-64 characters")),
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

fn allow(allowed: Option<&str>, printer: &str) -> Result<(), ApiError> {
    match allowed {
        Some(only) if only != printer => Err(ApiError::new(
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
                list.retain(|p| p.name == only);
                list.iter_mut().for_each(|p| p.is_default = true);
            }
            // Aliases are listed by name only; what they point to stays private.
            list.extend(
                cfg.aliases
                    .iter()
                    .filter(|a| allowed.is_none_or(|only| only == a.printer))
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
            let res = match allow(allowed, &job.printer) {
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
            let res = match allow(allowed, &job.printer) {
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
