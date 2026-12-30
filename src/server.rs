use crate::certs::{self, CertPaths, Outcome};
use crate::config::Config;
use crate::protocol;
use crate::security::Security;
use anyhow::{Context, Result};
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Request, State};
use axum::http::header::{CONTENT_TYPE, HOST, ORIGIN};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use axum_server::tls_rustls::RustlsConfig;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Semaphore};
use tracing::{error, info, warn};

const CLIENT_JS: &str = include_str!("../assets/yaziver.js");
const DEMO_HTML: &str = include_str!("../assets/demo.html");
/// Maximum requests processed concurrently per connection.
const MAX_IN_FLIGHT: usize = 4;
/// Maximum open WebSocket connections. A browser tab normally uses one; the limit
/// bounds memory (each connection may hold `max_message_mb` of unprocessed data).
const MAX_CONNECTIONS: usize = 128;
/// Maximum requests processed at once across all connections.
const MAX_JOBS: usize = 32;
/// How long shutdown waits for print jobs that are already running.
pub const DRAIN_TIMEOUT: Duration = Duration::from_secs(15);
const RENEW_CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);

/// Requests being processed, shared by every server in the process. Shutdown takes all
/// permits, which waits for running jobs and keeps new ones from starting.
static JOBS: Semaphore = Semaphore::const_new(MAX_JOBS);

pub struct AppState {
    cfg: std::sync::RwLock<Arc<Config>>,
    pub security: Security,
    allowed_hosts: Vec<String>,
    path: std::path::PathBuf,
    connections: Arc<Semaphore>,
}

impl AppState {
    pub fn new(cfg: Config, path: std::path::PathBuf) -> Result<Self> {
        let security = Security::from_config(&cfg)?;
        let mut allowed_hosts = vec!["localhost".to_string(), "127.0.0.1".into(), "[::1]".into()];
        for addr in [cfg.listen, cfg.tls.listen] {
            if !addr.ip().is_unspecified() {
                allowed_hosts.push(match addr.ip() {
                    std::net::IpAddr::V6(ip) => format!("[{ip}]"),
                    ip => ip.to_string(),
                });
            }
        }
        Ok(Self {
            cfg: std::sync::RwLock::new(Arc::new(cfg)),
            security,
            allowed_hosts,
            path,
            connections: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
        })
    }

    /// The current config. Printers and aliases change while running.
    pub fn cfg(&self) -> Arc<Config> {
        self.cfg.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

fn log_warnings(cfg: &Config) {
    for w in cfg.warnings() {
        warn!("config: {w}");
    }
}

/// Waits (up to `limit`) for running requests to finish and keeps new ones from
/// starting. Called before the process exits so a label is not cut off halfway.
/// Returns true if every request finished (then [`resume`] undoes it).
pub async fn drain(limit: Duration) -> bool {
    match tokio::time::timeout(limit, JOBS.acquire_many(MAX_JOBS as u32)).await {
        Ok(Ok(all)) => {
            all.forget();
            true
        }
        Ok(Err(_)) => false,
        Err(_) => {
            warn!("some print jobs were still running at shutdown");
            false
        }
    }
}

/// Accepts requests again after a successful [`drain`] when the process did not exit.
pub fn resume() {
    JOBS.add_permits(MAX_JOBS);
}

/// Resolves on Ctrl+C, and on SIGTERM (systemd, launchd, `kill`) on Unix.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = term.recv() => {},
            },
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

pub async fn run(cfg: Config, path: std::path::PathBuf) -> Result<()> {
    log_warnings(&cfg);
    if crate::update::restarted() {
        // The previous version may still be letting go of the ports.
        let mut ports = vec![cfg.listen];
        if cfg.tls.enabled {
            ports.push(cfg.tls.listen);
        }
        crate::update::wait_for_ports(&ports).await;
    }
    let state = Arc::new(AppState::new(cfg.clone(), path.clone())?);

    let app = Router::new()
        .route("/", get(index))
        .route("/ws", get(ws_handler))
        .route("/yaziver.js", get(client_js))
        .route("/demo", get(demo))
        .route("/add", get(add_page))
        .route("/add/request", axum::routing::post(add_request));
    #[cfg(any(windows, target_os = "macos"))]
    let app = app.route("/open", crate::instance::route(&path));
    let app = app
        .layer(middleware::from_fn_with_state(state.clone(), host_guard))
        .with_state(state.clone());

    tokio::spawn(watch_config(state.clone(), path));

    let listener = tokio::net::TcpListener::bind(cfg.listen)
        .await
        .with_context(|| format!("could not listen on {} (is the port in use?)", cfg.listen))?;
    info!("ws://{}/ws ready", cfg.listen);
    let plain = axum::serve(listener, app.clone());

    let tls = start_tls(&cfg, app);
    info!(
        "YaziVer v{} running. Demo: http://localhost:{}/demo",
        env!("CARGO_PKG_VERSION"),
        cfg.listen.port()
    );

    tokio::select! {
        r = plain => r.context("ws server stopped")?,
        _ = tls => {},
        _ = shutdown_signal() => {
            info!("shutting down");
            drain(DRAIN_TIMEOUT).await;
        }
    }
    Ok(())
}

/// Watches the config file and applies site list changes without a restart.
/// If the file is invalid, the previous list stays in effect.
async fn watch_config(st: Arc<AppState>, path: std::path::PathBuf) {
    let mut last = std::fs::read(&path).ok();
    let mut every = tokio::time::interval(Duration::from_millis(500));
    loop {
        every.tick().await;
        let now = std::fs::read(&path).ok();
        if now == last {
            continue;
        }
        last = now;
        if last.is_none() {
            continue;
        }
        let applied = Config::load(&path).and_then(|mut c| {
            st.security.reload(&c)?;
            log_warnings(&c);
            // These are bound at startup and need a restart.
            let old = st.cfg();
            c.listen = old.listen;
            c.tls = old.tls.clone();
            c.max_message_mb = old.max_message_mb;
            c.max_clock_skew_secs = old.max_clock_skew_secs;
            *st.cfg.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(c);
            Ok(())
        });
        match applied {
            Ok(()) => info!("sites, printers and aliases reloaded"),
            Err(e) => error!("could not reload config, keeping previous settings: {e:#}"),
        }
    }
}

/// Starts the TLS server. Failures are only logged; ws:// keeps working.
async fn start_tls(cfg: &Config, app: Router) {
    if !cfg.tls.enabled {
        return std::future::pending().await;
    }
    let (cert, key, auto) = match (&cfg.tls.cert, &cfg.tls.key) {
        (Some(c), Some(k)) => (c.clone(), k.clone(), None),
        _ => {
            let paths = CertPaths::new(&cfg.certs_dir());
            let p = paths.clone();
            match tokio::task::spawn_blocking(move || certs::ensure(&p)).await {
                Ok(Ok(outcome)) => {
                    if outcome == Outcome::CaCreated {
                        warn!(
                            "A new local CA was created. For browsers to trust wss://, run \
                             'yaziver trust-ca' once (ws:// keeps working meanwhile)."
                        );
                    }
                }
                Ok(Err(e)) => {
                    error!("could not prepare the TLS certificate, wss:// disabled: {e:#}");
                    return std::future::pending().await;
                }
                Err(e) => {
                    error!("could not prepare the TLS certificate: {e}");
                    return std::future::pending().await;
                }
            }
            (paths.leaf_cert.clone(), paths.leaf_key.clone(), Some(paths))
        }
    };

    let rustls = match RustlsConfig::from_pem_file(&cert, &key).await {
        Ok(c) => c,
        Err(e) => {
            error!(
                "could not load the TLS certificate ({}), wss:// disabled: {e}",
                cert.display()
            );
            return std::future::pending().await;
        }
    };
    if let Some(paths) = auto {
        tokio::spawn(renew_loop(paths, rustls.clone()));
    }
    info!("wss://localhost:{}/ws ready", cfg.tls.listen.port());
    if let Err(e) = axum_server::bind_rustls(cfg.tls.listen, rustls)
        .serve(app.into_make_service())
        .await
    {
        error!("wss:// server stopped ({}): {e}", cfg.tls.listen);
    }
    std::future::pending().await
}

/// Checks the certificate periodically; renews and loads it without a restart.
async fn renew_loop(paths: CertPaths, rustls: RustlsConfig) {
    let mut every = tokio::time::interval(RENEW_CHECK_EVERY);
    every.tick().await; // the first tick fires immediately; already checked at startup
    loop {
        every.tick().await;
        let p = paths.clone();
        match tokio::task::spawn_blocking(move || certs::ensure(&p)).await {
            Ok(Ok(Outcome::Unchanged)) => {}
            Ok(Ok(outcome)) => {
                match rustls
                    .reload_from_pem_file(&paths.leaf_cert, &paths.leaf_key)
                    .await
                {
                    Ok(()) => info!("localhost certificate renewed and loaded"),
                    Err(e) => error!("could not load the renewed certificate: {e}"),
                }
                if outcome == Outcome::CaCreated {
                    warn!("CA files were missing and have been recreated; run 'yaziver trust-ca'");
                }
            }
            Ok(Err(e)) => error!("could not renew the certificate: {e:#}"),
            Err(e) => error!("certificate renewal task panicked: {e}"),
        }
    }
}

/// DNS rebinding protection: only answer requests addressed to localhost names.
/// The host the client addressed: the Host header (HTTP/1.1), or the URI authority
/// (HTTP/2, which browsers negotiate on the wss:// port and which has no Host header).
fn request_host<'a>(headers: &'a HeaderMap, uri: &'a Uri) -> &'a str {
    headers
        .get(HOST)
        .and_then(|h| h.to_str().ok())
        .or_else(|| uri.authority().map(|a| a.as_str()))
        .unwrap_or("")
}

async fn host_guard(State(st): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let host = request_host(req.headers(), req.uri());
    let name = if host.starts_with('[') {
        host.split_inclusive(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or("")
    };
    if !st
        .allowed_hosts
        .iter()
        .any(|h| h.eq_ignore_ascii_case(name))
    {
        return (StatusCode::FORBIDDEN, "Host not allowed").into_response();
    }
    next.run(req).await
}

async fn index(State(st): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(json!({
        "name": "YaziVer",
        "version": env!("CARGO_PKG_VERSION"),
        "ws": format!("ws://localhost:{}/ws", st.cfg().listen.port()),
        "wss": st.cfg().tls.enabled.then(|| format!("wss://localhost:{}/ws", st.cfg().tls.listen.port())),
    }))
}

async fn client_js() -> impl IntoResponse {
    (
        [(CONTENT_TYPE, "application/javascript; charset=utf-8")],
        CLIENT_JS,
    )
}

async fn demo() -> impl IntoResponse {
    ([(CONTENT_TYPE, "text/html; charset=utf-8")], DEMO_HTML)
}

async fn add_page() -> impl IntoResponse {
    (
        [
            ("content-type", "text/html; charset=utf-8"),
            ("x-frame-options", "DENY"),
            ("content-security-policy", "frame-ancestors 'none'"),
            ("cache-control", "no-store"),
        ],
        crate::i18n::page(include_str!("../assets/add.html")),
    )
}

#[derive(serde::Deserialize)]
struct AddRequest {
    site: String,
    key: String,
}

/// Leaves a request for the user to approve. Adds nothing by itself.
async fn add_request(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
    Json(body): Json<AddRequest>,
) -> Response {
    // Only our own /add page may ask, not scripts on other websites.
    let header = |name| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    };
    let origin = header(ORIGIN);
    let host = request_host(&headers, &uri);
    if origin != format!("http://{host}") && origin != format!("https://{host}") {
        return StatusCode::FORBIDDEN.into_response();
    }
    match crate::invite::submit(&st.path, &body.site, &body.key) {
        Ok(()) => Json(json!({})).into_response(),
        Err(e) => {
            let code = e
                .downcast_ref::<crate::sites::UserError>()
                .map_or("unknown", |u| u.code);
            (StatusCode::BAD_REQUEST, Json(json!({ "code": code }))).into_response()
        }
    }
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    State(st): State<Arc<AppState>>,
) -> Response {
    let origin = headers
        .get(ORIGIN)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let max = st.cfg().max_message_mb * 1024 * 1024;
    let ws = ws.max_message_size(max).max_frame_size(max);
    let Ok(slot) = st.connections.clone().try_acquire_owned() else {
        warn!(%origin, "too many open connections, refusing a new one");
        return (StatusCode::SERVICE_UNAVAILABLE, "Too many connections").into_response();
    };

    let Some(site) = st.security.site_for_origin(&origin) else {
        warn!(%origin, "rejected origin that is not allowed");
        // Accept and then close with a reason, so the client can see why.
        return ws.on_upgrade(move |mut socket| async move {
            let _slot = slot;
            let shown: String = origin.chars().take(80).collect();
            let _ = socket
                .send(Message::Close(Some(CloseFrame {
                    code: 4003,
                    reason: format!("Origin not allowed: {shown}").into(),
                })))
                .await;
        });
    };
    ws.on_upgrade(move |socket| async move {
        let _slot = slot;
        handle_socket(socket, st, site, origin).await
    })
}

async fn handle_socket(
    socket: WebSocket,
    st: Arc<AppState>,
    site: crate::security::Rules,
    origin: String,
) {
    info!(%origin, "connection opened");
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = mpsc::channel::<Message>(32);

    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            let closing = matches!(msg, Message::Close(_));
            if sink.send(msg).await.is_err() || closing {
                break;
            }
        }
        // Completes the close handshake instead of dropping the TCP connection.
        let _ = sink.close().await;
    });
    let text = |s: String| Message::Text(s.into());

    let hello = protocol::event(
        "hello",
        json!({
            "name": "YaziVer",
            "version": env!("CARGO_PKG_VERSION"),
            "origin": origin,
            "signatureRequired": site.require_signature,
        }),
    );
    let _ = tx.send(text(hello)).await;

    let limiter = Arc::new(Semaphore::new(MAX_IN_FLIGHT));
    let mut recheck = tokio::time::interval(Duration::from_millis(500));
    loop {
        let msg = tokio::select! {
            m = stream.next() => match m { Some(m) => m, None => break },
            _ = recheck.tick() => {
                // If the site was deleted or its rules changed, drop the open connection too.
                // The client reconnects and learns the new rules from the next "hello".
                let now = st.security.site_for_origin(&origin);
                if now.as_ref() != Some(&site) {
                    info!(%origin, "site settings changed, closing connection");
                    let (code, reason) = match now {
                        None => (4003, "Origin not allowed"),
                        Some(_) => (1012, "Site settings changed"),
                    };
                    let _ = tx
                        .send(Message::Close(Some(CloseFrame { code, reason: reason.into() })))
                        .await;
                    break;
                }
                continue;
            }
        };
        match msg {
            Ok(Message::Text(msg)) => {
                // Waiting here stops reading from this connection until a slot is free.
                let Ok(permit) = limiter.clone().acquire_owned().await else {
                    break;
                };
                let Ok(job) = JOBS.acquire().await else {
                    break;
                };
                let (st, tx, origin) = (st.clone(), tx.clone(), origin.clone());
                tokio::spawn(async move {
                    let reply = protocol::handle_text(&st, &origin, msg.as_str()).await;
                    let _ = tx.send(text(reply)).await;
                    drop((permit, job));
                });
            }
            Ok(Message::Binary(_)) => {
                let _ = tx
                    .send(text(
                        json!({"id": null, "ok": false, "error": {"code": "bad_request", "message": "Only text (JSON) messages are accepted"}})
                            .to_string(),
                    ))
                    .await;
            }
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => {}
        }
    }
    drop(tx);
    let _ = writer.await;
    info!(%origin, "connection closed");
}
