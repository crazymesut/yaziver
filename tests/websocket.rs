//! End-to-end tests against the real binary: handshake, origin checks, signatures,
//! printing (to fake printers), limits, disconnects, config reloads and restarts.

mod common;

use common::*;
use futures_util::SinkExt;
use serde_json::json;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

const LOCAL: &str = "http://localhost:5173";
const SHOP: &str = "https://shop.example";

fn sites(public: &str) -> String {
    format!(
        "[[sites]]\norigin = \"*://localhost:*\"\n\n\
         [[sites]]\norigin = \"{SHOP}\"\nrequire_signature = true\npublic_key = \"{public}\"\n"
    )
}

#[tokio::test]
async fn handshake_and_origin_checks() {
    let svc = Service::start("[tls]\nenabled = false\n[[sites]]\norigin = \"*://localhost:*\"\n");
    let (_ws, hello) = svc.client(LOCAL).await;
    assert_eq!(hello["name"], "YaziVer");
    assert_eq!(hello["origin"], LOCAL);
    assert_eq!(hello["signatureRequired"], false);
    assert_eq!(hello["version"], env!("CARGO_PKG_VERSION"));

    // Other origins, a look-alike and no origin at all are closed with 4003 and a reason.
    for origin in [
        Some("https://evil.example"),
        Some("http://localhost.evil.example:80"),
        Some("null"),
        None,
    ] {
        let mut ws = svc.ws(origin).await;
        assert_eq!(close_code(&mut ws).await, Some(4003), "{origin:?}");
    }
}

#[tokio::test]
async fn http_endpoints_check_the_host_header() {
    let svc = Service::start("[tls]\nenabled = false\n");
    let p = svc.port;
    // DNS rebinding: a page on attacker.example resolving to 127.0.0.1 sends its own Host.
    for host in [
        "attacker.example",
        "localhost.attacker.example",
        "127.0.0.2",
        "",
    ] {
        let (status, _) = svc.http(&format!(
            "GET / HTTP/1.1\nHost: {host}\nConnection: close\n\n"
        ));
        assert_eq!(status, 403, "{host:?}");
    }
    let (status, _) = svc.http("GET / HTTP/1.0\n\n");
    assert_eq!(status, 403, "no Host header at all");
    for host in [
        format!("localhost:{p}"),
        format!("127.0.0.1:{p}"),
        "LOCALHOST".into(),
    ] {
        let (status, body) = svc.http(&format!(
            "GET / HTTP/1.1\nHost: {host}\nConnection: close\n\n"
        ));
        assert_eq!(status, 200, "{host}");
        assert!(body.contains("\"name\":\"YaziVer\""), "{body}");
    }
    let (status, body) = svc.http(&format!(
        "GET /yaziver.js HTTP/1.1\nHost: localhost:{p}\nConnection: close\n\n"
    ));
    assert_eq!(status, 200);
    assert!(body.contains("class YaziVer"));
    let (status, _) = svc.http(&format!(
        "GET /nope HTTP/1.1\nHost: localhost:{p}\nConnection: close\n\n"
    ));
    assert_eq!(status, 404);
}

#[tokio::test]
async fn add_request_only_from_the_services_own_page() {
    let svc = Service::start("[tls]\nenabled = false\n");
    let p = svc.port;
    let body = r#"{"site":"shop.example","key":"AAAA"}"#;
    let post = |origin: &str| {
        format!(
            "POST /add/request HTTP/1.1\nHost: localhost:{p}\n{origin}Content-Type: application/json\n\
             Content-Length: {}\nConnection: close\n\n{body}",
            body.len()
        )
    };
    // CSRF: another website, another local port, or no Origin at all.
    for origin in [
        "Origin: https://evil.example\n",
        &format!("Origin: http://localhost:{}\n", p + 1),
        "",
    ] {
        assert_eq!(svc.http(&post(origin)).0, 403, "{origin:?}");
    }
    // The service's own page may ask; `run` has no management page, so it says so.
    let (status, body) = svc.http(&post(&format!("Origin: http://localhost:{p}\n")));
    assert_eq!(status, 400);
    assert!(body.contains("no_ui"), "{body}");
}

#[tokio::test]
async fn signed_site_end_to_end() {
    let k = keys();
    let printer = FakePrinter::start(Duration::ZERO).await;
    let svc = Service::start(&format!(
        "[tls]\nenabled = false\n{}\n[[network_printers]]\nname = \"Depo\"\naddress = \"{}\"\n",
        sites(&k.public),
        printer.addr
    ));
    let (mut ws, hello) = svc.client(SHOP).await;
    assert_eq!(hello["signatureRequired"], true);

    let r = call(&mut ws, "1", "printers.list", json!({})).await;
    assert_eq!(code(&r), "signature_required");
    let r = signed(&mut ws, &k.signing, "2", "agent.info", json!({})).await;
    assert_eq!(r["ok"], true, "{r}");

    let r = signed(
        &mut ws,
        &k.signing,
        "3",
        "print.raw",
        json!({"printer": "Depo", "data": "^XA^XZ"}),
    )
    .await;
    assert_eq!(
        (r["ok"].clone(), r["result"]["status"].clone()),
        (json!(true), json!("sent")),
        "{r}"
    );

    // Replay of a captured message, also with the signature spelled differently.
    let params = json!({"printer": "Depo", "data": "PAID"}).to_string();
    let ts = now_ms();
    let sig = sign(&k.signing, "print.raw", "4", ts, &params);
    let msg = |sig: &str| {
        format!(
            r#"{{"id":"4","call":"print.raw","params":{params},"timestamp":{ts},"signature":{}}}"#,
            json!(sig)
        )
    };
    send(&mut ws, msg(&sig)).await;
    assert_eq!(answer(&mut ws, "4").await["ok"], true);
    for variant in [sig.clone(), format!(" {sig}"), format!("{sig}\n")] {
        send(&mut ws, msg(&variant)).await;
        assert_eq!(code(&answer(&mut ws, "4").await), "replay");
    }
    // Expired and future timestamps.
    for ts in [now_ms() - 3_600_000, now_ms() + 3_600_000] {
        let sig = sign(&k.signing, "agent.info", "5", ts, "{}");
        send(&mut ws, format!(r#"{{"id":"5","call":"agent.info","params":{{}},"timestamp":{ts},"signature":"{sig}"}}"#)).await;
        assert_eq!(code(&answer(&mut ws, "5").await), "signature_expired");
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(printer.bytes(), b"^XA^XZPAID", "replays printed nothing");
}

#[tokio::test]
async fn malformed_and_unknown_messages() {
    let svc = Service::start("[tls]\nenabled = false\n");
    let (mut ws, _) = svc.client(LOCAL).await;
    send(&mut ws, "{not json".into()).await;
    let r = next_json(&mut ws).await;
    assert_eq!(
        (code(&r), &r["id"]),
        ("bad_request", &serde_json::Value::Null)
    );
    let r = call(&mut ws, "1", "printers.delete", json!({})).await;
    assert_eq!(code(&r), "unknown_call");
    let r = call(&mut ws, "2", "print.raw", json!({"printer": "x"})).await;
    assert_eq!(code(&r), "bad_params");
    ws.send(Message::Binary(vec![1, 2, 3].into()))
        .await
        .unwrap();
    assert_eq!(code(&next_json(&mut ws).await), "bad_request");
    // Still usable afterwards.
    assert_eq!(
        call(&mut ws, "3", "agent.info", json!({})).await["ok"],
        true
    );
}

#[tokio::test]
async fn concurrent_requests_and_connections() {
    let printer = FakePrinter::start(Duration::ZERO).await;
    let svc = Service::start(&format!(
        "[tls]\nenabled = false\n[[network_printers]]\nname = \"Depo\"\naddress = \"{}\"\n",
        printer.addr
    ));
    // One connection, many requests in flight: every answer carries its own id.
    let (mut ws, _) = svc.client(LOCAL).await;
    for i in 0..40 {
        let (call, params) = if i % 2 == 0 {
            ("agent.info", json!({}))
        } else {
            ("print.raw", json!({"printer": "Depo", "data": "x"}))
        };
        send(
            &mut ws,
            json!({"id": i.to_string(), "call": call, "params": params}).to_string(),
        )
        .await;
    }
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..40 {
        let r = next_json(&mut ws).await;
        assert_eq!(r["ok"], true, "{r}");
        seen.insert(r["id"].as_str().unwrap().parse::<u32>().unwrap());
    }
    assert_eq!(seen.len(), 40);
    // Many connections at once.
    let mut tasks = Vec::new();
    for c in 0..20 {
        let port = svc.port;
        tasks.push(tokio::spawn(async move {
            let mut req =
                tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
                    format!("ws://127.0.0.1:{port}/ws"),
                )
                .unwrap();
            req.headers_mut().insert("Origin", LOCAL.parse().unwrap());
            let mut ws = tokio_tungstenite::connect_async(req).await.unwrap().0;
            next_json(&mut ws).await;
            for i in 0..10 {
                let r = call(
                    &mut ws,
                    &format!("{c}-{i}"),
                    "print.raw",
                    json!({"printer": "Depo", "data": "y"}),
                )
                .await;
                assert_eq!(r["ok"], true, "{r}");
            }
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let got = printer.bytes();
    assert_eq!(got.iter().filter(|&&b| b == b'x').count(), 20);
    assert_eq!(got.iter().filter(|&&b| b == b'y').count(), 200);
}

#[tokio::test]
async fn message_size_limit() {
    let printer = FakePrinter::start(Duration::ZERO).await;
    let svc = Service::start(&format!(
        "max_message_mb = 1\n[tls]\nenabled = false\n[[network_printers]]\nname = \"Depo\"\naddress = \"{}\"\n",
        printer.addr
    ));
    let (mut ws, _) = svc.client(LOCAL).await;
    let fits = "A".repeat(900 * 1024);
    let r = call(
        &mut ws,
        "1",
        "print.raw",
        json!({"printer": "Depo", "data": fits}),
    )
    .await;
    assert_eq!(r["ok"], true);
    // Over the limit: the connection is closed (1009 "message too big"), the service lives on.
    let big = json!({"id": "2", "call": "print.raw", "params": {"printer": "Depo", "data": "B".repeat(2 << 20)}});
    // The server may close while the frame is still being written ("broken pipe").
    if ws.send(Message::Text(big.to_string().into())).await.is_ok() {
        let closed = close_code(&mut ws).await;
        assert!(matches!(closed, Some(1009) | None), "{closed:?}");
    }
    let (mut ws, _) = svc.client(LOCAL).await;
    assert_eq!(
        call(&mut ws, "3", "agent.info", json!({})).await["ok"],
        true
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        printer.bytes().len(),
        900 * 1024,
        "the oversized job was not printed"
    );
}

#[tokio::test]
async fn client_disconnect_mid_job_does_not_cancel_or_crash() {
    let printer = FakePrinter::start(Duration::from_millis(30)).await;
    let svc = Service::start(&format!(
        "[tls]\nenabled = false\n[[network_printers]]\nname = \"Slow\"\naddress = \"{}\"\n",
        printer.addr
    ));
    let (mut ws, _) = svc.client(LOCAL).await;
    let job = "Z".repeat(2 * 1024 * 1024);
    send(
        &mut ws,
        json!({"id": "1", "call": "print.raw", "params": {"printer": "Slow", "data": job}})
            .to_string(),
    )
    .await;
    drop(ws); // the browser tab is closed while the label is being sent
    for _ in 0..200 {
        if printer.bytes().len() == job.len() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        printer.bytes().len(),
        job.len(),
        "the job that was accepted is finished"
    );
    let (mut ws, _) = svc.client(LOCAL).await;
    assert_eq!(
        call(&mut ws, "2", "agent.info", json!({})).await["ok"],
        true
    );
}

// Needs SIGTERM; Windows has no way to ask a console-less test child to stop gracefully.
#[cfg(unix)]
#[tokio::test]
async fn shutdown_waits_for_a_running_job() {
    let printer = FakePrinter::start(Duration::from_millis(20)).await;
    let mut svc = Service::start(&format!(
        "[tls]\nenabled = false\n[[network_printers]]\nname = \"Slow\"\naddress = \"{}\"\n",
        printer.addr
    ));
    let (mut ws, _) = svc.client(LOCAL).await;
    let job = "Q".repeat(1024 * 1024);
    send(
        &mut ws,
        json!({"id": "1", "call": "print.raw", "params": {"printer": "Slow", "data": job}})
            .to_string(),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(150)).await; // the job is now being written
    assert!(
        printer.bytes().len() < job.len(),
        "the job should still be running"
    );
    let code = tokio::task::spawn_blocking(move || {
        let c = svc.stop();
        (c, svc)
    })
    .await
    .unwrap();
    assert_eq!(code.0, Some(0), "clean exit:\n{}", code.1.log());
    // The job finished before the process exited; the slow printer may still be reading
    // what the operating system buffered for it.
    for _ in 0..200 {
        if printer.bytes().len() == job.len() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        printer.bytes().len(),
        job.len(),
        "the label was not cut off"
    );
    assert!(code.1.log().contains("shutting down"));
}

#[tokio::test]
async fn site_changes_apply_to_open_connections() {
    let k = keys();
    let svc = Service::start(&format!("[tls]\nenabled = false\n{}", sites(&k.public)));
    let (mut ws, _) = svc.client(SHOP).await;
    assert_eq!(
        signed(&mut ws, &k.signing, "1", "agent.info", json!({})).await["ok"],
        true
    );

    // New key: the open connection is closed; the old key no longer works.
    let k2 = keys();
    svc.write_config(&format!("[tls]\nenabled = false\n{}", sites(&k2.public)));
    assert_eq!(close_code(&mut ws).await, Some(1012));
    let (mut ws, _) = svc.client(SHOP).await;
    assert_eq!(
        code(&signed(&mut ws, &k.signing, "2", "agent.info", json!({})).await),
        "signature_invalid"
    );
    assert_eq!(
        signed(&mut ws, &k2.signing, "3", "agent.info", json!({})).await["ok"],
        true
    );

    // Revoked: closed with 4003 and refused afterwards.
    svc.write_config("[tls]\nenabled = false\n[[sites]]\norigin = \"*://localhost:*\"\n");
    assert_eq!(close_code(&mut ws).await, Some(4003));
    let mut ws = svc.ws(Some(SHOP)).await;
    assert_eq!(close_code(&mut ws).await, Some(4003));

    // A broken edit is ignored: the last good settings stay in effect.
    std::fs::write(&svc.config, "this is = not [valid toml").unwrap();
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let (mut ws, _) = svc.client(LOCAL).await;
    assert_eq!(
        call(&mut ws, "4", "agent.info", json!({})).await["ok"],
        true
    );
    assert!(
        svc.log().contains("keeping previous settings"),
        "{}",
        svc.log()
    );
}

#[tokio::test]
async fn restart_port_in_use_and_bad_config() {
    let mut svc = Service::start("[tls]\nenabled = false\n");
    // A second instance on the same port fails with a clear message instead of hanging.
    let out = svc
        .command()
        .args(["run", "--config"])
        .arg(&svc.config)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("port in use"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let code = svc.stop();
    if cfg!(unix) {
        assert_eq!(code, Some(0), "SIGTERM is a clean exit");
    }
    svc.spawn();
    let (mut ws, _) = svc.client(LOCAL).await;
    assert_eq!(
        call(&mut ws, "1", "agent.info", json!({})).await["ok"],
        true
    );
    drop(ws);
    svc.stop();

    std::fs::write(&svc.config, "listen = \"127.0.0.1:0\"\n").unwrap();
    let out = svc
        .command()
        .args(["run", "--config"])
        .arg(&svc.config)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("port is required"));
}

#[tokio::test]
async fn invalid_tls_certificate_keeps_ws_working() {
    let tls = free_port();
    let svc = Service::start(&format!(
        "[tls]\nlisten = \"127.0.0.1:{tls}\"\ncert = \"missing.pem\"\nkey = \"missing-key.pem\"\n"
    ));
    let (mut ws, _) = svc.client(LOCAL).await;
    assert_eq!(
        call(&mut ws, "1", "agent.info", json!({})).await["ok"],
        true
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        svc.log().contains("could not load the TLS certificate"),
        "{}",
        svc.log()
    );
}

/// wss:// with the automatically created certificate, verified by curl against the CA
/// (skipped where curl is not installed).
#[tokio::test]
async fn automatic_tls_certificate_is_valid_for_localhost() {
    if cfg!(windows) {
        eprintln!("Windows curl (schannel) does not take --cacert reliably; skipping");
        return;
    }
    let tls = free_port();
    let svc = Service::start(&format!("[tls]\nlisten = \"127.0.0.1:{tls}\"\n"));
    let ca = svc.dir.path().join("certs/yaziver-ca.crt");
    for _ in 0..100 {
        if ca.exists() && std::net::TcpStream::connect(("127.0.0.1", tls)).is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let curl = |http: &str, host: &str| {
        std::process::Command::new("curl")
            .args(["-sS", http, "--cacert"])
            .arg(&ca)
            .args(["--resolve", &format!("localhost:{tls}:127.0.0.1")])
            .arg(format!("https://{host}:{tls}/"))
            .output()
    };
    let Ok(out) = curl("--http1.1", "localhost") else {
        eprintln!("curl not found; skipping the TLS check");
        return;
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let body = String::from_utf8_lossy(&out.stdout);
    assert!(body.contains("YaziVer"), "{body:?}\n{}", svc.log());
    // HTTP/2 (what browsers negotiate over TLS) carries the host in :authority.
    let out = curl("--http2", "localhost").unwrap();
    let body = String::from_utf8_lossy(&out.stdout);
    if !String::from_utf8_lossy(&out.stderr).contains("not support") {
        assert!(body.contains("YaziVer"), "HTTP/2: {body:?}");
    }
    // The certificate is for localhost only.
    let out = std::process::Command::new("curl")
        .args(["-sS", "--cacert"])
        .arg(&ca)
        .args(["--resolve", &format!("yaziver.test:{tls}:127.0.0.1")])
        .arg(format!("https://yaziver.test:{tls}/"))
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "a certificate for another name must not verify"
    );
    // DNS rebinding over HTTP/2: the :authority is checked like the Host header.
    let out = std::process::Command::new("curl")
        .args(["-sk", "--http2", "-o", "/dev/null", "-w", "%{http_code}"])
        .args(["--resolve", &format!("attacker.example:{tls}:127.0.0.1")])
        .arg(format!("https://attacker.example:{tls}/"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "403");

    // The /add page served over https (HTTP/2) can submit its request: the origin is
    // compared with :authority, since there is no Host header.
    let add = |origin: &str| {
        let out = std::process::Command::new("curl")
            .args([
                "-sS",
                "--http2",
                "-o",
                "/dev/null",
                "-w",
                "%{http_code}",
                "--cacert",
            ])
            .arg(&ca)
            .args(["--resolve", &format!("localhost:{tls}:127.0.0.1")])
            .args(["-H", &format!("Origin: {origin}")])
            .args(["-H", "Content-Type: application/json"])
            .args([
                "--data",
                r#"{"site":"https://shop.example","key":"not-a-key"}"#,
            ])
            .arg(format!("https://localhost:{tls}/add/request"))
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert_eq!(
        add(&format!("https://localhost:{tls}")),
        "400",
        "checked, then refused for the bad key"
    );
    assert_eq!(add("https://attacker.example"), "403");
}
