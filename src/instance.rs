//! Opening YaziVer while it already runs shows the management page of the running copy
//! instead of a second tray icon that cannot use the ports.
//!
//! The new copy sends `POST /open` to the service port. The running copy answers only if both
//! use the same config file (so never for another user of the computer). Websites cannot send
//! this: the header needs a CORS preflight, which is not answered.

use axum::http::{HeaderMap, StatusCode};
use axum::routing::{post, MethodRouter};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

const HEADER: &str = "x-yaziver-open";

type Opener = Box<dyn Fn() + Send + Sync>;
static OPENER: OnceLock<Opener> = OnceLock::new();

/// Called by the tray app. `open` shows the management page.
pub fn set_opener(open: impl Fn() + Send + Sync + 'static) {
    let _ = OPENER.set(Box::new(open));
}

/// Identifies the config file without sending its path.
fn id(config: &Path) -> String {
    let path = config.canonicalize().unwrap_or_else(|_| config.into());
    hex::encode(Sha256::digest(path.to_string_lossy().as_bytes()))
}

/// `POST /open` of the running copy.
pub fn route<S: Clone + Send + Sync + 'static>(config: &Path) -> MethodRouter<S> {
    let id = id(config);
    post(move |headers: HeaderMap| async move {
        match OPENER.get() {
            Some(open) if headers.get(HEADER).is_some_and(|h| h == id.as_str()) => {
                open();
                StatusCode::NO_CONTENT
            }
            _ => StatusCode::CONFLICT,
        }
    })
}

/// Asks a copy that listens on `listen` to show its page. False if there is none, or it uses
/// another config, or it is a version without `/open`.
pub fn hand_over(listen: SocketAddr, config: &Path) -> bool {
    let ip = match listen.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        ip => ip,
    };
    let ask = || -> std::io::Result<bool> {
        // Every normal start waits for this too: Windows is slow to report a closed port.
        let addr = SocketAddr::new(ip, listen.port());
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(300))?;
        s.set_read_timeout(Some(Duration::from_secs(2)))?;
        s.set_write_timeout(Some(Duration::from_secs(2)))?;
        write!(
            s,
            "POST /open HTTP/1.1\r\nHost: localhost:{}\r\n{HEADER}: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            listen.port(),
            id(config)
        )?;
        let mut status = [0u8; 12];
        s.read_exact(&mut status)?;
        Ok(&status == b"HTTP/1.1 204")
    };
    ask().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn only_a_copy_with_the_same_config_opens_the_page() {
        static OPENED: AtomicUsize = AtomicUsize::new(0);
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let other = dir.path().join("other.toml");
        std::fs::write(&config, "").unwrap();
        std::fs::write(&other, "").unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = axum::Router::new().route("/open", route::<()>(&config));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let ask = |addr, path: &Path| {
            let path = path.to_path_buf();
            tokio::task::spawn_blocking(move || hand_over(addr, &path))
        };

        // `yaziver run` has no page to show.
        assert!(!ask(addr, &config).await.unwrap());
        set_opener(|| {
            OPENED.fetch_add(1, Ordering::SeqCst);
        });
        assert!(!ask(addr, &other).await.unwrap());
        assert_eq!(OPENED.load(Ordering::SeqCst), 0);
        assert!(ask(addr, &config).await.unwrap());
        // The config lists addresses like 0.0.0.0, which cannot be connected to everywhere.
        let any = SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), addr.port());
        assert!(ask(any, &config).await.unwrap());
        assert_eq!(OPENED.load(Ordering::SeqCst), 2);

        server.abort();
        let _ = server.await;
        assert!(!ask(addr, &config).await.unwrap(), "nothing listens");
    }
}
