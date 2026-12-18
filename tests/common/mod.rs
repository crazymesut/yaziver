//! Shared helpers: start the real yaziver binary with a temporary config, talk to it
//! over WebSocket and HTTP, and stand in for printers.
//!
//! On Unix, `lp` and `lpstat` are replaced by small scripts placed first on the
//! service's PATH. They record what would have been printed, so no physical printer
//! (or CUPS) is needed. Behaviour is switched with marker files in the spool directory:
//! `down` (CUPS unreachable), `fail` (lp refuses the job).
#![allow(dead_code)]

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use ed25519_dalek::{Signer, SigningKey};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpStream as StdTcp;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

pub type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub const BIN: &str = env!("CARGO_BIN_EXE_yaziver");

/// A port for a test service. Taken from 20000-29999, outside the ranges operating
/// systems use for ephemeral ports, so it cannot collide with the fake printers (which
/// bind port 0) or with another test's service in the same run.
pub fn free_port() -> u16 {
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let _ = NEXT.compare_exchange(
        0,
        20_000 + (std::process::id() % 400) as u16 * 20,
        Ordering::SeqCst,
        Ordering::SeqCst,
    );
    loop {
        let port = NEXT.fetch_add(1, Ordering::SeqCst);
        assert!(port < 30_000, "no free test port");
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

pub struct Keys {
    pub secret: String,
    pub public: String,
    pub signing: SigningKey,
}

pub fn keys() -> Keys {
    let out = Command::new(BIN).arg("keygen").output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let secret = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("YAZIVER_SECRET_KEY="))
        .unwrap()
        .to_string();
    let public = text
        .lines()
        .skip_while(|l| !l.starts_with("PUBLIC KEY"))
        .nth(1)
        .unwrap()
        .trim()
        .to_string();
    let bytes: [u8; 64] = B64.decode(&secret).unwrap().try_into().unwrap();
    Keys {
        signing: SigningKey::from_keypair_bytes(&bytes).unwrap(),
        secret,
        public,
    }
}

/// Signs exactly like the JavaScript client and the Laravel example do.
pub fn sign(key: &SigningKey, call: &str, id: &str, ts: i64, params: &str) -> String {
    let hash = hex::encode(Sha256::digest(params.as_bytes()));
    B64.encode(
        key.sign(format!("{call}\n{id}\n{ts}\n{hash}").as_bytes())
            .to_bytes(),
    )
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

pub struct Service {
    pub dir: tempfile::TempDir,
    pub config: PathBuf,
    pub spool: PathBuf,
    pub port: u16,
    pub child: Option<Child>,
    log: PathBuf,
}

impl Service {
    /// `body` is appended to a config that listens on a free port with TLS off.
    pub fn start(body: &str) -> Service {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Service {
            spool: dir.path().join("spool"),
            log: dir.path().join("service.log"),
            config: dir.path().join("config.toml"),
            port: 0,
            child: None,
            dir,
        };
        std::fs::create_dir_all(&s.spool).unwrap();
        // Another program on the machine can take a free port between the check and the
        // service's bind; then try another one.
        for attempt in 1..=3 {
            s.port = free_port();
            s.write_config(body);
            match s.try_spawn() {
                Ok(()) => return s,
                Err(log) if attempt < 3 && log.contains("could not listen on") => continue,
                Err(log) => panic!("{log}"),
            }
        }
        unreachable!()
    }

    pub fn command(&self) -> Command {
        let mut c = Command::new(BIN);
        c.env("RUST_LOG", "info");
        #[cfg(unix)]
        {
            let fake = fake_cups(self.dir.path());
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut dirs = vec![fake];
            dirs.extend(std::env::split_paths(&path));
            c.env("PATH", std::env::join_paths(dirs).unwrap());
            c.env("FAKE_SPOOL", &self.spool);
        }
        c
    }

    pub fn spawn(&mut self) {
        if let Err(e) = self.try_spawn() {
            panic!("{e}");
        }
    }

    fn try_spawn(&mut self) -> Result<(), String> {
        let log = std::fs::File::create(&self.log).unwrap();
        let child = self
            .command()
            .args(["run", "--config"])
            .arg(&self.config)
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        self.child = Some(child);
        // Wait for the service's own "ready" line, not just for something accepting on the
        // port, so a test never talks to another program by mistake.
        let ready = format!("ws://127.0.0.1:{}/ws ready", self.port);
        let deadline = Instant::now() + Duration::from_secs(15);
        while !self.log().contains(&ready) || StdTcp::connect(("127.0.0.1", self.port)).is_err() {
            if let Some(status) = self.child.as_mut().unwrap().try_wait().unwrap() {
                self.child = None;
                return Err(format!("service exited ({status}):\n{}", self.log()));
            }
            assert!(
                Instant::now() < deadline,
                "service did not start:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// Stops the service like systemd or `kill` would (SIGTERM) and returns its exit code.
    pub fn stop(&mut self) -> Option<i32> {
        let mut child = self.child.take()?;
        #[cfg(unix)]
        {
            let _ = Command::new("kill").arg(child.id().to_string()).status();
        }
        #[cfg(not(unix))]
        {
            let _ = child.kill();
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(s) = child.try_wait().unwrap() {
                return s.code();
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("service did not stop");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn write_config(&self, body: &str) {
        let text = format!(
            "listen = \"127.0.0.1:{}\"\ncheck_updates = false\n{body}",
            self.port
        );
        // Atomic, like the service itself does, so the watcher never sees half a file.
        let tmp = self.dir.path().join("config.toml.new");
        std::fs::write(&tmp, text).unwrap();
        std::fs::rename(&tmp, &self.config).unwrap();
    }

    pub async fn ws(&self, origin: Option<&str>) -> Ws {
        let mut req = format!("ws://127.0.0.1:{}/ws", self.port)
            .into_client_request()
            .unwrap();
        if let Some(o) = origin {
            req.headers_mut().insert("Origin", o.parse().unwrap());
        }
        match tokio_tungstenite::connect_async(req).await {
            Ok((ws, _)) => ws,
            Err(e) => panic!("connect to port {}: {e}\n{}", self.port, self.log()),
        }
    }

    /// Connects and returns the socket after the "hello" event.
    pub async fn client(&self, origin: &str) -> (Ws, Value) {
        let mut ws = self.ws(Some(origin)).await;
        let hello = next_json(&mut ws).await;
        assert_eq!(hello["event"], "hello", "{hello}");
        (ws, hello["data"].clone())
    }

    pub fn http(&self, request: &str) -> (u16, String) {
        http(self.port, request)
    }

    /// Jobs the fake `lp` received: (arguments, data).
    pub fn jobs(&self) -> Vec<(Vec<String>, Vec<u8>)> {
        let mut out: Vec<_> = std::fs::read_dir(&self.spool)
            .unwrap()
            .filter_map(|e| {
                let p = e.unwrap().path();
                let name = p.file_name()?.to_str()?.to_string();
                (name.starts_with("job.") && !name.ends_with(".data")).then_some(p)
            })
            .map(|p| {
                let args = std::fs::read_to_string(&p).unwrap();
                let data = std::fs::read(
                    p.with_extension(format!("{}.data", p.extension().unwrap().to_str().unwrap())),
                )
                .unwrap_or_default();
                let modified = std::fs::metadata(&p).unwrap().modified().unwrap();
                (modified, args.lines().map(String::from).collect(), data)
            })
            .collect();
        out.sort_by_key(|(m, _, _)| *m);
        out.into_iter().map(|(_, a, d)| (a, d)).collect()
    }

    pub fn marker(&self, name: &str, on: bool) {
        let p = self.spool.join(name);
        if on {
            std::fs::write(p, "").unwrap();
        } else {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// A child process that is killed when the test ends, also when an assertion fails.
pub struct KillOnDrop(pub Child);

impl std::ops::Deref for KillOnDrop {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl std::ops::DerefMut for KillOnDrop {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        end(&mut self.0);
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            end(&mut c);
        }
    }
}

/// Ends a service at the end of a test: SIGTERM first (a clean exit, which also lets a
/// coverage build write its data), SIGKILL if it is still running after 5 seconds.
/// Never panics, because it runs while a failed test unwinds.
fn end(child: &mut Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill").arg(child.id().to_string()).status();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub fn http(port: u16, request: &str) -> (u16, String) {
    let mut s = StdTcp::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(request.replace('\n', "\r\n").as_bytes())
        .unwrap();
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).into_owned();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let body = text
        .split_once("\r\n\r\n")
        .map_or("", |(_, b)| b)
        .to_string();
    (status, body)
}

pub async fn next_json(ws: &mut Ws) -> Value {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(20), ws.next())
            .await
            .expect("no message within 20 s")
            .expect("connection ended")
            .expect("websocket error");
        match msg {
            Message::Text(t) => return serde_json::from_str(t.as_str()).unwrap(),
            Message::Close(f) => panic!("closed: {f:?}"),
            _ => {}
        }
    }
}

/// Waits for the server to close the connection and returns the close code.
pub async fn close_code(ws: &mut Ws) -> Option<u16> {
    loop {
        match tokio::time::timeout(Duration::from_secs(20), ws.next()).await {
            Err(_) => panic!("connection was not closed within 20 s"),
            Ok(None) | Ok(Some(Err(_))) => return None,
            Ok(Some(Ok(Message::Close(f)))) => return f.map(|f| u16::from(f.code)),
            Ok(Some(Ok(_))) => {}
        }
    }
}

pub async fn send(ws: &mut Ws, text: String) {
    ws.send(Message::Text(text.into())).await.unwrap();
}

/// Sends an unsigned request and waits for its answer.
pub async fn call(ws: &mut Ws, id: &str, call: &str, params: Value) -> Value {
    send(
        ws,
        json!({"id": id, "call": call, "params": params}).to_string(),
    )
    .await;
    answer(ws, id).await
}

/// Sends a signed request and waits for its answer.
pub async fn signed(ws: &mut Ws, key: &SigningKey, id: &str, call: &str, params: Value) -> Value {
    let params = params.to_string();
    let ts = now_ms();
    let sig = sign(key, call, id, ts, &params);
    send(
        ws,
        format!(
            r#"{{"id":{},"call":{},"params":{params},"timestamp":{ts},"signature":"{sig}"}}"#,
            json!(id),
            json!(call)
        ),
    )
    .await;
    answer(ws, id).await
}

pub async fn answer(ws: &mut Ws, id: &str) -> Value {
    loop {
        let v = next_json(ws).await;
        if v["id"] == id {
            return v;
        }
    }
}

pub fn code(v: &Value) -> &str {
    v["error"]["code"].as_str().unwrap_or("ok")
}

/// A raw TCP "printer" that collects what each connection sends.
pub struct FakePrinter {
    pub addr: String,
    pub received: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
}

impl FakePrinter {
    /// `read_delay` slows every read, like a busy printer.
    pub async fn start(read_delay: Duration) -> FakePrinter {
        use tokio::io::AsyncReadExt;
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let received = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let r = received.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let r = r.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 64 * 1024];
                    loop {
                        tokio::time::sleep(read_delay).await;
                        match s.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => r.lock().unwrap().extend_from_slice(&buf[..n]),
                        }
                    }
                });
            }
        });
        FakePrinter { addr, received }
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.received.lock().unwrap().clone()
    }
}

/// Writes fake `lp` and `lpstat` into `<dir>/fakebin` and returns that directory.
#[cfg(unix)]
pub fn fake_cups(dir: &std::path::Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("fakebin");
    if bin.exists() {
        return bin;
    }
    std::fs::create_dir_all(&bin).unwrap();
    let lpstat = r#"#!/bin/sh
if [ -e "$FAKE_SPOOL/down" ]; then echo "lpstat: Unable to connect to server" >&2; exit 1; fi
case "$1" in
  -e) printf '%s\n' Zebra_ZD420 "HP_Ofis_Yazıcısı" ;;
  -d) echo "system default destination: Zebra_ZD420" ;;
esac
"#;
    let lp = r#"#!/bin/sh
f=$(mktemp "$FAKE_SPOOL/job.XXXXXX")
for a in "$@"; do printf '%s\n' "$a" >> "$f"; last="$a"; done
if [ "$last" != "raw" ] && [ -f "$last" ]; then cat "$last" > "$f.data"; else cat > "$f.data"; fi
if [ -e "$FAKE_SPOOL/fail" ]; then echo "lp: The printer or class does not exist." >&2; exit 1; fi
echo "request id is Zebra_ZD420-$(basename "$f" | cut -d. -f2) (1 file(s))"
"#;
    for (name, text) in [("lpstat", lpstat), ("lp", lp)] {
        let p = bin.join(name);
        std::fs::write(&p, text).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}
