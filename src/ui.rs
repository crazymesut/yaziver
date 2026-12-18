//! The management page opened from the tray menu.
//!
//! Runs on a random port, separate from the printing ports, on 127.0.0.1 only.
//! API calls require a token that is generated on every launch and known only to
//! the menu, so websites cannot add themselves to the allowlist.

use crate::config::Config;
use crate::{history, invite, printers_cfg, printing, sites, update};
use anyhow::{anyhow, Result};
use axum::extract::{Request, State};
use axum::http::{header::HOST, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone)]
struct Ui {
    path: PathBuf,
    token: Arc<str>,
    host: Arc<str>,
    lock: Arc<tokio::sync::Mutex<()>>,
}

/// Starts the server and returns the base URL and the token.
pub async fn start(path: PathBuf) -> Result<(String, String)> {
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).map_err(|e| anyhow!("could not generate random bytes: {e}"))?;
    let token = hex::encode(raw);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let host = listener.local_addr()?.to_string();
    let ui = Ui {
        path,
        token: token.as_str().into(),
        host: host.as_str().into(),
        lock: Arc::default(),
    };
    let api = Router::new()
        .route("/api/define", post(define))
        .route("/api/add", post(add))
        .route("/api/edit", post(edit))
        .route("/api/remove", post(remove))
        .route("/api/sites", post(list))
        .route("/api/printers", post(printers))
        .route("/api/test", post(test_print))
        .route("/api/config", post(printer_config))
        .route("/api/network/add", post(network_add))
        .route("/api/network/remove", post(network_remove))
        .route("/api/network/probe", post(network_probe))
        .route("/api/alias/set", post(alias_set))
        .route("/api/alias/remove", post(alias_remove))
        .route("/api/history", post(history_list))
        .route("/api/share", post(share))
        .route("/api/invite", post(invite_get))
        .route("/api/invite/accept", post(invite_accept))
        .route("/api/invite/reject", post(invite_reject))
        .route("/api/history/clear", post(history_clear))
        .route("/api/update", post(update_status))
        .route("/api/update/check", post(update_check))
        .route("/api/update/auto", post(update_auto))
        .route("/api/update/install", post(update_install))
        .layer(middleware::from_fn_with_state(ui.clone(), token_guard));
    let app = Router::new()
        .route(
            "/",
            get(|| async {
                (
                    [("cache-control", "no-store"), ("x-frame-options", "DENY")],
                    Html(crate::i18n::page(include_str!("../assets/ui.html"))),
                )
            }),
        )
        .merge(api)
        .layer(middleware::from_fn_with_state(ui.clone(), host_guard))
        .with_state(ui);
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::error!("management page stopped: {e}");
        }
    });
    Ok((format!("http://{host}/"), token))
}

async fn host_guard(State(ui): State<Ui>, req: Request, next: Next) -> Response {
    let ok = req.headers().get(HOST).and_then(|h| h.to_str().ok()) == Some(&*ui.host);
    if !ok {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(req).await
}

async fn token_guard(State(ui): State<Ui>, req: Request, next: Next) -> Response {
    let given = req.headers().get("x-yaziver-token").map(|h| h.as_bytes());
    if !given.is_some_and(|g| same_secret(g, ui.token.as_bytes())) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(req).await
}

/// Compares without stopping at the first difference, so response timing does not
/// reveal how much of a guessed token was right.
fn same_secret(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn out(r: Result<Value>) -> Response {
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => {
            let (code, arg) = if let Some(u) = e.downcast_ref::<sites::UserError>() {
                (u.code, u.arg.clone())
            } else if let Some(p) = e.downcast_ref::<printing_error::Wrapped>() {
                (p.0.code, p.0.message.clone())
            } else {
                ("unknown", format!("{e:#}"))
            };
            let body = json!({ "error": format!("{e:#}"), "code": code, "arg": arg });
            (StatusCode::BAD_REQUEST, Json(body)).into_response()
        }
    }
}

#[derive(Deserialize)]
struct Define {
    address: String,
    #[serde(default)]
    printer: Option<String>,
}
async fn define(State(ui): State<Ui>, Json(b): Json<Define>) -> Response {
    let _g = ui.lock.lock().await;
    out(sites::define(
        &ui.path,
        &b.address,
        b.printer.as_deref().filter(|p| !p.is_empty()),
    )
    .map(|d| json!({ "origins": d.origins, "public": d.public, "secret": d.secret })))
}

#[derive(Deserialize)]
struct Add {
    address: String,
    #[serde(default)]
    printer: Option<String>,
    key: String,
}
async fn add(State(ui): State<Ui>, Json(b): Json<Add>) -> Response {
    let _g = ui.lock.lock().await;
    out(sites::add(
        &ui.path,
        &b.address,
        &b.key,
        b.printer.as_deref().filter(|p| !p.is_empty()),
    )
    .map(|o| json!({ "origins": o })))
}

#[derive(Deserialize)]
struct Edit {
    origins: Vec<String>,
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    printer: Option<String>,
}
async fn edit(State(ui): State<Ui>, Json(b): Json<Edit>) -> Response {
    let _g = ui.lock.lock().await;
    let some = |v: &Option<String>| v.clone().filter(|s| !s.trim().is_empty());
    let (address, key, printer) = (some(&b.address), some(&b.key), some(&b.printer));
    out(sites::edit(
        &ui.path,
        &b.origins,
        address.as_deref(),
        key.as_deref(),
        printer.as_deref(),
    )
    .map(|_| json!({})))
}

#[derive(Deserialize)]
struct Remove {
    origins: Vec<String>,
}
async fn remove(State(ui): State<Ui>, Json(b): Json<Remove>) -> Response {
    let _g = ui.lock.lock().await;
    out(sites::remove(&ui.path, &b.origins).map(|_| json!({})))
}

async fn list(State(ui): State<Ui>) -> Response {
    out(Config::load(&ui.path).map(|c| {
        json!(c.sites.iter().map(|s| json!({ "origin": s.origin, "signed": s.require_signature, "printer": s.printer })).collect::<Vec<_>>())
    }))
}

async fn printers(State(ui): State<Ui>) -> Response {
    let r = async {
        let cfg = Config::load(&ui.path)?;
        let p = printing::list(&cfg)
            .await
            .map_err(printing_error::Wrapped)?;
        Ok(serde_json::to_value(p)?)
    };
    out(r.await)
}

async fn printer_config(State(ui): State<Ui>) -> Response {
    out(Config::load(&ui.path).map(|c| {
        json!({
            "network": c.network_printers.iter().map(|p| json!({ "name": p.name, "address": p.address })).collect::<Vec<_>>(),
            "aliases": c.aliases.iter().map(|a| json!({ "name": a.name, "printer": a.printer })).collect::<Vec<_>>(),
        })
    }))
}

#[derive(Deserialize)]
struct Named {
    name: String,
}
#[derive(Deserialize)]
struct NetworkAdd {
    name: String,
    address: String,
}
#[derive(Deserialize)]
struct Probe {
    address: String,
}
#[derive(Deserialize)]
struct AliasSet {
    name: String,
    printer: String,
}

async fn network_add(State(ui): State<Ui>, Json(b): Json<NetworkAdd>) -> Response {
    let _g = ui.lock.lock().await;
    out(printers_cfg::add_network(&ui.path, &b.name, &b.address).map(|_| json!({})))
}

async fn network_remove(State(ui): State<Ui>, Json(b): Json<Named>) -> Response {
    let _g = ui.lock.lock().await;
    out(printers_cfg::remove_network(&ui.path, &b.name).map(|_| json!({})))
}

/// Checks that something accepts connections at the address. Prints nothing.
async fn network_probe(Json(b): Json<Probe>) -> Response {
    let r = async {
        let addr = printers_cfg::normalize_address(&b.address)?;
        let connect = tokio::net::TcpStream::connect(addr.clone());
        match tokio::time::timeout(std::time::Duration::from_secs(5), connect).await {
            Ok(Ok(_)) => Ok(json!({ "address": addr })),
            _ => Err(sites::user(
                "unreachable",
                &addr,
                format!("could not connect to {addr}"),
            )),
        }
    };
    out(r.await)
}

async fn alias_set(State(ui): State<Ui>, Json(b): Json<AliasSet>) -> Response {
    let _g = ui.lock.lock().await;
    out(printers_cfg::set_alias(&ui.path, &b.name, &b.printer).map(|_| json!({})))
}

async fn alias_remove(State(ui): State<Ui>, Json(b): Json<Named>) -> Response {
    let _g = ui.lock.lock().await;
    out(printers_cfg::remove_alias(&ui.path, &b.name).map(|_| json!({})))
}

async fn history_list(State(ui): State<Ui>) -> Response {
    out(Config::load(&ui.path).map(|c| json!(history::read(&c.base_dir))))
}

async fn history_clear(State(ui): State<Ui>) -> Response {
    out(Config::load(&ui.path).and_then(|c| {
        history::clear(&c.base_dir)?;
        Ok(json!({}))
    }))
}

#[derive(Deserialize)]
struct Share {
    origin: String,
}
async fn share(State(ui): State<Ui>, Json(b): Json<Share>) -> Response {
    out(invite::link(&ui.path, &b.origin).map(|link| json!({ "link": link })))
}

async fn invite_get() -> Response {
    out(Ok(json!({ "request": invite::pending() })))
}

#[derive(Deserialize)]
struct Accept {
    id: String,
    /// Required: an empty string is the explicit choice "all printers".
    printer: String,
}
async fn invite_accept(State(ui): State<Ui>, Json(b): Json<Accept>) -> Response {
    let _g = ui.lock.lock().await;
    out(invite::accept(&ui.path, &b.id, &b.printer).map(|o| json!({ "origins": o })))
}

#[derive(Deserialize)]
struct Reject {
    id: String,
}
async fn invite_reject(Json(b): Json<Reject>) -> Response {
    out(invite::reject(&b.id).map(|_| json!({})))
}

fn update_info(path: &std::path::Path) -> Result<Value> {
    let cfg = Config::load(path)?;
    let mut v = update::status(path);
    v["autoCheck"] = json!(cfg.check_updates);
    Ok(v)
}

async fn update_status(State(ui): State<Ui>) -> Response {
    out(update_info(&ui.path))
}

/// Asks GitHub now. A failed check is not an error of this call: the page shows it.
async fn update_check(State(ui): State<Ui>) -> Response {
    let _ = tokio::task::spawn_blocking(update::check_now).await;
    out(update_info(&ui.path))
}

#[derive(Deserialize)]
struct On {
    on: bool,
}
async fn update_auto(State(ui): State<Ui>, Json(b): Json<On>) -> Response {
    let _g = ui.lock.lock().await;
    out(crate::config::set_check_updates(&ui.path, b.on).and_then(|_| update_info(&ui.path)))
}

/// Downloads, checks and installs the newer version, answers, then restarts: running
/// print jobs are finished first.
async fn update_install(State(ui): State<Ui>) -> Response {
    let path = ui.path.clone();
    let installed = tokio::task::spawn_blocking(move || update::install(&path))
        .await
        .map_err(|e| anyhow!("{e}"))
        .and_then(|r| r);
    let exe = match installed {
        Ok(exe) => exe,
        Err(e) => return out(Err(e)),
    };
    tokio::spawn(async move {
        // Give the answer time to reach the page.
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let drained = crate::server::drain(crate::server::DRAIN_TIMEOUT).await;
        if let Err(e) = update::restart(&exe) {
            // The new files are in place; they will be used on the next start.
            tracing::error!("{e:#}");
            if drained {
                crate::server::resume();
            }
        }
    });
    out(Ok(json!({ "restarting": true })))
}

#[derive(Deserialize)]
struct Test {
    printer: String,
}
async fn test_print(State(ui): State<Ui>, Json(b): Json<Test>) -> Response {
    let r = async {
        let cfg = Config::load(&ui.path)?;
        let text = "YaziVer test page";
        let result = if cfg.network_printers.iter().any(|p| p.name == b.printer) {
            let job = serde_json::from_value(
                json!({ "printer": b.printer, "data": format!("{text}\r\n\r\n") }),
            )?;
            printing::print_raw(&cfg, job).await
        } else {
            let job = serde_json::from_value(
                json!({ "printer": b.printer, "data": B64.encode(test_pdf(text)) }),
            )?;
            printing::print_pdf(&cfg, job).await
        };
        result.map_err(printing_error::Wrapped)?;
        Ok(json!({}))
    };
    out(r.await)
}

/// A one-page, one-line A4 PDF.
fn test_pdf(text: &str) -> Vec<u8> {
    let stream = format!("BT /F1 18 Tf 60 770 Td ({text}) Tj ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (i, o) in objects.iter().enumerate() {
        xref += &format!("{:010} 00000 n \n", pdf.len());
        pdf.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
    }
    let at = pdf.len();
    pdf.extend(
        format!(
            "{xref}trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{at}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    pdf
}

/// Carries the code of a printing error through to the page.
mod printing_error {
    #[derive(Debug)]
    pub struct Wrapped(pub crate::protocol::ApiError);

    impl std::fmt::Display for Wrapped {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0.message)
        }
    }

    impl std::error::Error for Wrapped {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_comparison() {
        assert!(same_secret(b"abc", b"abc"));
        assert!(!same_secret(b"abc", b"abd"));
        assert!(!same_secret(b"abc", b"ab"));
        assert!(!same_secret(b"", b"a"));
    }

    #[test]
    fn test_page_is_a_wellformed_pdf() {
        let pdf = test_pdf("YaziVer test page");
        let text = String::from_utf8(pdf.clone()).unwrap();
        assert!(text.starts_with("%PDF-1.4\n") && text.ends_with("%%EOF\n"));
        // Every xref offset points at the start of its object.
        let xref = text.find("xref\n").unwrap();
        let start: usize = text
            .rsplit("startxref\n")
            .next()
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(start, xref);
        for (i, line) in text[xref..].lines().skip(3).take(5).enumerate() {
            let at: usize = line[..10].parse().unwrap();
            assert!(
                text[at..].starts_with(&format!("{} 0 obj", i + 1)),
                "object {}",
                i + 1
            );
        }
    }
}
