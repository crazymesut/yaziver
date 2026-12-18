//! The command line, the management page API and printing through the system queue.
//! System printing uses fake `lp`/`lpstat` (Unix only); no real printer is involved.

mod common;

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use common::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

#[cfg(unix)]
const LOCAL: &str = "http://localhost:5173";

fn run(args: &[&str], config: &std::path::Path) -> (bool, String, String) {
    let out = Command::new(BIN)
        .args(args)
        .arg("--config")
        .arg(config)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn version_keygen_and_add_site() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("sub/config.toml");
    let (ok, out, _) = run(&["--version"], &cfg);
    assert!(ok && out.contains(env!("CARGO_PKG_VERSION")));

    let (ok, out, _) = run(
        &[
            "add-site",
            "https://shop.example/",
            "https://www.shop.example",
        ],
        &cfg,
    );
    assert!(ok, "{out}");
    let secret = out
        .lines()
        .find_map(|l| l.trim().strip_prefix("YAZIVER_SECRET_KEY="))
        .unwrap();
    let text = std::fs::read_to_string(&cfg).unwrap();
    assert!(
        text.contains("origin = \"https://shop.example\""),
        "trailing / removed"
    );
    assert!(
        !text.contains(secret),
        "the private key is never written to the config"
    );
    assert_eq!(B64.decode(secret).unwrap().len(), 64);

    let (ok, _, err) = run(&["add-site", "https://shop.example"], &cfg);
    assert!(!ok && err.contains("already defined"), "{err}");
    let (ok, _, err) = run(&["add-site", "shop.example"], &cfg);
    assert!(!ok && err.contains("not a valid origin"), "{err}");
    let (ok, _, err) = run(
        &["add-site", "https://x.example", "--public-key", "AAAA"],
        &cfg,
    );
    assert!(!ok && err.contains("--public-key"), "{err}");
    let (ok, out, _) = run(&["add-site", "http://intranet.example", "--unsigned"], &cfg);
    assert!(ok && out.contains("(unsigned)"));
    let k = keys();
    let (ok, out, _) = run(
        &[
            "add-site",
            "https://kasa.example",
            "--public-key",
            &k.public,
        ],
        &cfg,
    );
    assert!(ok && !out.contains("PRIVATE KEY"), "{out}");

    let (ok, out, _) = run(&["status"], &cfg);
    assert!(ok, "{out}");
    for want in [
        "https://shop.example (signed)",
        "http://intranet.example (unsigned)",
        "wss://",
    ] {
        assert!(out.contains(want), "{want}: {out}");
    }
}

#[test]
fn setup_creates_certificates_without_touching_the_trust_store() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("config.toml");
    let (ok, out, err) = run(&["setup", "--skip-trust"], &cfg);
    assert!(ok, "{out}{err}");
    assert!(out.contains("Setup complete"));
    for f in [
        "yaziver-ca.crt",
        "yaziver-ca.key",
        "localhost.crt",
        "localhost.key",
    ] {
        assert!(dir.path().join("certs").join(f).exists(), "{f}");
    }
    let (ok, out, _) = run(&["setup", "--skip-trust"], &cfg);
    assert!(
        ok && out.contains("already exists") && out.contains("Unchanged"),
        "{out}"
    );
    let (ok, out, _) = run(&["status"], &cfg);
    assert!(ok && out.contains("renews automatically"), "{out}");
}

#[test]
fn broken_config_is_reported_not_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("config.toml");
    std::fs::write(&cfg, "[[sites]]\norigin = 5\n").unwrap();
    for cmd in [
        &["status"][..],
        &["run"],
        &["add-site", "https://a.example"],
    ] {
        let (ok, _, err) = run(cmd, &cfg);
        assert!(!ok, "{cmd:?}");
        assert!(err.contains("is invalid"), "{cmd:?}: {err}");
        assert!(!err.contains("panicked"), "{err}");
    }
}

#[cfg(unix)]
mod system_printers {
    use super::*;

    fn svc(extra: &str) -> Service {
        Service::start(&format!(
            "[tls]\nenabled = false\n[[aliases]]\nname = \"label\"\nprinter = \"Zebra_ZD420\"\n{extra}"
        ))
    }

    #[test]
    fn cli_lists_system_and_network_printers() {
        let s = svc("[[network_printers]]\nname = \"Depo\"\naddress = \"10.0.0.5:9100\"\n");
        let out = s
            .command()
            .args(["printers", "--config"])
            .arg(&s.config)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&out.stdout);
        assert!(out.contains("Zebra_ZD420 (default)"), "{out}");
        assert!(out.contains("HP_Ofis_Yazıcısı"), "{out}");
        assert!(out.contains("Depo (network: 10.0.0.5:9100)"), "{out}");
    }

    #[tokio::test]
    async fn listing() {
        let s = svc("");
        let (mut ws, _) = s.client(LOCAL).await;
        let r = call(&mut ws, "1", "printers.list", json!({})).await;
        assert_eq!(
            r["result"],
            json!([
                {"name": "Zebra_ZD420", "kind": "system", "isDefault": true},
                {"name": "HP_Ofis_Yazıcısı", "kind": "system", "isDefault": false},
                {"name": "label", "kind": "alias", "isDefault": false},
            ])
        );
        let r = call(&mut ws, "2", "printers.default", json!({})).await;
        assert_eq!(r["result"], "Zebra_ZD420");
    }

    #[tokio::test]
    async fn raw_jobs_reach_the_queue_unchanged() {
        let s = svc("");
        let (mut ws, _) = s.client(LOCAL).await;
        // Turkish receipt text in windows-1254, three copies, through the alias.
        let r = call(
            &mut ws,
            "1",
            "print.raw",
            json!({"printer": "label", "data": "Çay 2×₺? no: Çay ŞĞÜİ", "charset": "windows-1254", "copies": 3,
                   "jobName": "Fiş -o raw\n#42"}),
        )
        .await;
        assert_eq!(
            code(&r),
            "bad_data",
            "₺ and × do not exist in windows-1254: {r}"
        );
        let r = call(
            &mut ws,
            "2",
            "print.raw",
            json!({"printer": "label", "data": "Çay ŞĞÜİ", "charset": "windows-1254", "copies": 3,
                   "jobName": "Fiş -o raw\n#42"}),
        )
        .await;
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["result"]["status"], "queued");
        assert_eq!(r["result"]["printer"], "label");
        assert!(r["result"]["jobId"]
            .as_str()
            .unwrap()
            .starts_with("Zebra_ZD420-"));
        // ESC/POS as hex, ZPL as UTF-8, PCL as base64.
        let escpos = call(
            &mut ws,
            "3",
            "print.raw",
            json!({"printer": "Zebra_ZD420", "data": "1b40 1b7412 0a 1d5600", "encoding": "hex"}),
        )
        .await;
        assert_eq!(escpos["ok"], true);
        let zpl = "^XA^CI28^FO50,50^A0N,40,40^FDŞeker İçin^FS^XZ";
        assert_eq!(
            call(
                &mut ws,
                "4",
                "print.raw",
                json!({"printer": "HP_Ofis_Yazıcısı", "data": zpl})
            )
            .await["ok"],
            true
        );
        let pcl = b"\x1bE\x1b&l0OHello\x0c\x1bE";
        let r = call(
            &mut ws,
            "5",
            "print.raw",
            json!({"printer": "Zebra_ZD420", "data": B64.encode(pcl), "encoding": "base64"}),
        )
        .await;
        assert_eq!(r["ok"], true);

        let jobs = s.jobs();
        assert_eq!(jobs.len(), 4);
        let (args, data) = &jobs[0];
        assert_eq!(
            args,
            &[
                "-d",
                "Zebra_ZD420",
                "-n",
                "3",
                "-t",
                "Fiş -o raw#42",
                "-o",
                "raw"
            ]
        );
        assert_eq!(data, &[0xC7, b'a', b'y', b' ', 0xDE, 0xD0, 0xDC, 0xDD]);
        assert_eq!(
            jobs[1].1,
            [0x1b, 0x40, 0x1b, 0x74, 0x12, 0x0a, 0x1d, 0x56, 0x00]
        );
        assert_eq!(jobs[2].0[1], "HP_Ofis_Yazıcısı");
        assert_eq!(jobs[2].1, zpl.as_bytes());
        assert_eq!(jobs[3].1, pcl);
    }

    #[tokio::test]
    async fn pdf_jobs_and_options() {
        let s = svc("");
        let (mut ws, _) = s.client(LOCAL).await;
        let pdf = b"%PDF-1.4\n1 0 obj<<>>endobj\n%%EOF\n";
        let r = call(
            &mut ws,
            "1",
            "print.pdf",
            json!({"printer": "Zebra_ZD420", "data": B64.encode(pdf), "copies": 2,
                   "options": {"media": "A4", "fit-to-page": true}}),
        )
        .await;
        assert_eq!(r["ok"], true, "{r}");
        let jobs = s.jobs();
        let (args, data) = &jobs[0];
        assert_eq!(
            &args[..6],
            ["-d", "Zebra_ZD420", "-n", "2", "-t", "YaziVer"]
        );
        assert!(args.windows(2).any(|w| w == ["-o", "media=A4"]), "{args:?}");
        assert!(
            args.windows(2).any(|w| w == ["-o", "fit-to-page=true"]),
            "{args:?}"
        );
        assert_eq!(data, pdf);
        // The temporary file is gone once lp has the job.
        let tmp = std::path::Path::new(args.last().unwrap());
        assert!(!tmp.exists(), "{tmp:?} was left behind");
        let r = call(
            &mut ws,
            "2",
            "print.pdf",
            json!({"printer": "Zebra_ZD420", "data": B64.encode(b"<html>")}),
        )
        .await;
        assert_eq!(code(&r), "bad_data");
        assert_eq!(s.jobs().len(), 1, "a broken PDF never reaches the queue");
    }

    #[tokio::test]
    async fn queue_errors() {
        let printer = FakePrinter::start(Duration::ZERO).await;
        let s = svc(&format!(
            "[[network_printers]]\nname = \"Depo\"\naddress = \"{}\"\n",
            printer.addr
        ));
        let (mut ws, _) = s.client(LOCAL).await;
        let r = call(
            &mut ws,
            "1",
            "print.raw",
            json!({"printer": "Yok", "data": "x"}),
        )
        .await;
        assert_eq!(code(&r), "printer_not_found");
        s.marker("fail", true);
        let r = call(
            &mut ws,
            "2",
            "print.raw",
            json!({"printer": "Zebra_ZD420", "data": "x"}),
        )
        .await;
        assert_eq!(code(&r), "print_failed");
        assert!(
            r["error"]["message"]
                .as_str()
                .unwrap()
                .contains("does not exist"),
            "{r}"
        );
        s.marker("fail", false);
        // CUPS stopped: network printers are still listed and still print.
        s.marker("down", true);
        let r = call(&mut ws, "3", "printers.list", json!({})).await;
        let names: Vec<_> = r["result"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].clone())
            .collect();
        assert_eq!(names, [json!("Depo"), json!("label")]);
        let r = call(
            &mut ws,
            "4",
            "print.raw",
            json!({"printer": "Zebra_ZD420", "data": "x"}),
        )
        .await;
        assert_eq!(code(&r), "print_failed");
        assert!(
            r["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Unable to connect"),
            "{r}"
        );
        assert_eq!(
            call(
                &mut ws,
                "5",
                "print.raw",
                json!({"printer": "Depo", "data": "net"})
            )
            .await["ok"],
            true
        );
        // Without network printers the error is reported as before.
        s.write_config("[tls]\nenabled = false\n");
        tokio::time::sleep(Duration::from_millis(1200)).await;
        let (mut ws, _) = s.client(LOCAL).await;
        assert_eq!(
            code(&call(&mut ws, "6", "printers.list", json!({})).await),
            "print_failed"
        );
    }
}

/// `yaziver ui`: the management API, its token and Host checks, and the "add from a
/// link" flow from the public /add page to approval.
#[tokio::test]
async fn management_page_api_and_invite_flow() {
    let printer = FakePrinter::start(Duration::ZERO).await;
    let svc = Service::start(&format!(
        "[tls]\nenabled = false\n[[network_printers]]\nname = \"Depo\"\naddress = \"{}\"\n",
        printer.addr
    ));
    // Run `ui` mode on the same config instead of the plain service.
    let mut svc = svc;
    svc.stop();
    let mut child = KillOnDrop(
        svc.command()
            .args(["ui", "--config"])
            .arg(&svc.config)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let url = lines.next().unwrap().unwrap();
    let (base, token) = url.trim_end_matches(":sites").split_once("/#").unwrap();
    let ui_port: u16 = base.rsplit(':').next().unwrap().parse().unwrap();
    for _ in 0..200 {
        if std::net::TcpStream::connect(("127.0.0.1", svc.port)).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let api = |path: &str, body: Value, token: &str, host: &str| -> (u16, Value) {
        let body = body.to_string();
        let (status, text) = http(
            ui_port,
            &format!(
                "POST /api/{path} HTTP/1.1\nHost: {host}\nX-YaziVer-Token: {token}\nContent-Type: application/json\n\
                 Content-Length: {}\nConnection: close\n\n{body}",
                body.len()
            ),
        );
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    };
    let host = format!("127.0.0.1:{ui_port}");
    let ok = |path: &str, body: Value| {
        let (status, v) = api(path, body, token, &host);
        assert_eq!(status, 200, "{path}: {v}");
        v
    };
    // Token and Host are both required.
    assert_eq!(api("sites", json!({}), "wrong", &host).0, 401);
    assert_eq!(api("sites", json!({}), "", &host).0, 401);
    assert_eq!(
        api("sites", json!({}), token, &format!("localhost:{ui_port}")).0,
        403
    );
    assert_eq!(api("sites", json!({}), token, "evil.example").0, 403);

    // Create a site: the secret is shown once and never stored.
    let d = ok(
        "define",
        json!({"address": "shop.example", "printer": "Depo"}),
    );
    let secret = d["secret"].as_str().unwrap();
    assert!(!std::fs::read_to_string(&svc.config)
        .unwrap()
        .contains(secret));
    let sites = ok("sites", json!({}));
    assert!(sites
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["origin"] == "https://www.shop.example" && s["printer"] == "Depo"));
    let (status, e) = api("define", json!({"address": "shop.example"}), token, &host);
    assert_eq!((status, e["code"].as_str()), (400, Some("site_exists")));
    let link = ok("share", json!({"origin": "https://shop.example"}))["link"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(link.contains(&format!(
        "localhost:{}/add#site=https://shop.example&key=",
        svc.port
    )));

    // Printers, aliases, test page and history.
    ok("alias/set", json!({"name": "label", "printer": "Depo"}));
    assert_eq!(
        ok("config", json!({}))["aliases"],
        json!([{"name": "label", "printer": "Depo"}])
    );
    ok("test", json!({"printer": "Depo"}));
    ok(
        "network/add",
        json!({"name": "Kasa", "address": "10.1.2.3"}),
    );
    let (status, e) = api("network/remove", json!({"name": "Depo"}), token, &host);
    assert_eq!((status, e["code"].as_str()), (400, Some("printer_in_use")));
    ok("alias/remove", json!({"name": "label"}));
    ok("network/remove", json!({"name": "Kasa"}));
    let (status, e) = api(
        "network/probe",
        json!({"address": "127.0.0.1:1"}),
        token,
        &host,
    );
    assert_eq!((status, e["code"].as_str()), (400, Some("unreachable")));
    assert!(ok("history", json!({})).as_array().is_some());
    ok("history/clear", json!({}));

    // Updates: the running version is shown, the automatic check can be switched, and
    // nothing is installed while no newer version is known. (No request goes to GitHub.)
    let u = ok("update", json!({}));
    assert_eq!(u["current"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        (u["newer"].as_bool(), u["autoCheck"].as_bool()),
        (Some(false), Some(false))
    );
    assert_eq!(ok("update/auto", json!({"on": true}))["autoCheck"], true);
    assert!(std::fs::read_to_string(&svc.config)
        .unwrap()
        .contains("check_updates = true"));
    assert_eq!(ok("update/auto", json!({"on": false}))["autoCheck"], false);
    let (status, e) = api("update/install", json!({}), token, &host);
    assert_eq!((status, e["code"].as_str()), (400, Some("update_none")));
    assert_eq!(api("update", json!({}), "wrong", &host).0, 401);

    // A link opened in the browser leaves a request; nothing is added until approval.
    let k = keys();
    let url_key =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(B64.decode(&k.public).unwrap());
    let body = json!({"site": "kasa.example", "key": url_key}).to_string();
    let p = svc.port;
    let (status, _) = http(
        p,
        &format!(
            "POST /add/request HTTP/1.1\nHost: localhost:{p}\nOrigin: http://localhost:{p}\n\
             Content-Type: application/json\nContent-Length: {}\nConnection: close\n\n{body}",
            body.len()
        ),
    );
    assert_eq!(status, 200);
    // Log lines share stdout; the approval notice follows within a few lines.
    assert!(
        lines
            .by_ref()
            .take(50)
            .any(|l| l.unwrap().contains("waiting for your approval")),
        "the user is told about the request"
    );
    let req = ok("invite", json!({}))["request"].clone();
    assert_eq!(
        req["origins"],
        json!(["https://kasa.example", "https://www.kasa.example"])
    );
    assert!(!std::fs::read_to_string(&svc.config)
        .unwrap()
        .contains("kasa.example"));
    let (status, e) = api(
        "invite/accept",
        json!({"id": "forged", "printer": ""}),
        token,
        &host,
    );
    assert_eq!((status, e["code"].as_str()), (400, Some("invite_gone")));
    ok("invite/accept", json!({"id": req["id"], "printer": ""}));
    assert!(std::fs::read_to_string(&svc.config)
        .unwrap()
        .contains("kasa.example"));
    let (status, _) = api(
        "invite/accept",
        json!({"id": req["id"], "printer": ""}),
        token,
        &host,
    );
    assert_eq!(status, 400, "a request is used only once");

    // The new site works right away, signed with its own key.
    let mut req = tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
        format!("ws://127.0.0.1:{p}/ws"),
    )
    .unwrap();
    req.headers_mut()
        .insert("Origin", "https://kasa.example".parse().unwrap());
    tokio::time::sleep(Duration::from_millis(800)).await;
    let mut ws = tokio_tungstenite::connect_async(req).await.unwrap().0;
    assert_eq!(next_json(&mut ws).await["data"]["signatureRequired"], true);
    assert_eq!(
        signed(&mut ws, &k.signing, "1", "agent.info", json!({})).await["ok"],
        true
    );

    // Edit and remove.
    ok(
        "edit",
        json!({"origins": ["https://kasa.example", "https://www.kasa.example"], "printer": "Depo"}),
    );
    ok(
        "remove",
        json!({"origins": ["https://kasa.example", "https://www.kasa.example"]}),
    );
    assert!(!std::fs::read_to_string(&svc.config)
        .unwrap()
        .contains("kasa.example"));

    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(String::from_utf8_lossy(&printer.bytes()).contains("YaziVer test page"));
}
