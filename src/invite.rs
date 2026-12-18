//! Adding a site from a shared link.
//!
//! A link can only *ask*: it leaves a pending request here. The request becomes a site
//! only when the user approves it on the management page, which is protected by a token
//! that websites do not know. Links carry an address and a public key, nothing else.

use crate::config::Config;
use crate::sites::{self, user};
use anyhow::Result;
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD as B64URL};
use base64::Engine;
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_secs(300);
const REOPEN_AFTER: Duration = Duration::from_secs(10);

#[derive(Clone, Serialize)]
pub struct Request {
    /// Approvals name the request they were shown, so it cannot be swapped underneath them.
    pub id: String,
    pub origins: Vec<String>,
    public: String,
}

type Opener = Box<dyn Fn() + Send>;

#[derive(Default)]
struct State {
    pending: Option<(Request, Instant)>,
    opener: Option<Opener>,
    opened: Option<Instant>,
}

static STATE: Mutex<State> = Mutex::new(State {
    pending: None,
    opener: None,
    opened: None,
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Called by modes that have a management page. `open` brings that page to the user.
pub fn set_opener(open: impl Fn() + Send + 'static) {
    state().opener = Some(Box::new(open));
}

pub(crate) fn public_key(key: &str) -> Result<String> {
    let bad = || {
        user(
            "key_invalid",
            "",
            "The link does not contain a valid public key",
        )
    };
    // Exactly 32 bytes: a private key (64 bytes) must never travel in a link.
    let bytes = B64URL.decode(key).map_err(|_| bad())?;
    if bytes.len() != 32 {
        return Err(bad());
    }
    let public = B64.encode(bytes);
    crate::security::parse_public_key(&public).map_err(|_| bad())?;
    Ok(public)
}

fn prepare(path: &Path, site: &str, key: &str) -> Result<Request> {
    let public = public_key(key)?;
    let origins = sites::origins_for(site)?;
    let cfg = Config::load(path)?;
    if let Some(s) = cfg.sites.iter().find(|s| origins.contains(&s.origin)) {
        return Err(user(
            "site_exists",
            &s.origin,
            format!("{} is already defined", s.origin),
        ));
    }
    let mut id = [0u8; 16];
    getrandom::fill(&mut id)
        .map_err(|e| anyhow::anyhow!("could not generate random bytes: {e}"))?;
    Ok(Request {
        id: hex::encode(id),
        origins,
        public,
    })
}

/// Stores a request from a link and brings up the management page.
pub fn submit(path: &Path, site: &str, key: &str) -> Result<()> {
    if state().opener.is_none() {
        return Err(user(
            "no_ui",
            "",
            "YaziVer is running without its management page",
        ));
    }
    let request = prepare(path, site, key)?;
    let mut st = state();
    st.pending = Some((request, Instant::now()));
    if st.opened.is_none_or(|t| t.elapsed() > REOPEN_AFTER) {
        st.opened = Some(Instant::now());
        if let Some(open) = &st.opener {
            open();
        }
    }
    Ok(())
}

pub fn pending() -> Option<Request> {
    let st = state();
    st.pending
        .as_ref()
        .filter(|(_, at)| at.elapsed() < TTL)
        .map(|(r, _)| r.clone())
}

fn take(id: &str) -> Result<Request> {
    let mut st = state();
    match &st.pending {
        Some((r, at)) if r.id == id && at.elapsed() < TTL => Ok(st.pending.take().unwrap().0),
        _ => Err(user(
            "invite_gone",
            "",
            "This request has expired or was replaced",
        )),
    }
}

pub fn accept(path: &Path, id: &str, printer: &str) -> Result<Vec<String>> {
    let r = take(id)?;
    let printer = Some(printer).filter(|p| !p.is_empty());
    sites::add(path, &r.origins[0], &r.public, printer)
}

pub fn reject(id: &str) -> Result<()> {
    take(id).map(|_| ())
}

/// The link another computer opens to add this site.
pub fn link(path: &Path, origin: &str) -> Result<String> {
    let cfg = Config::load(path)?;
    let site = cfg
        .sites
        .iter()
        .find(|s| s.origin == origin)
        .ok_or_else(|| user("site_not_found", "", "Site not found"))?;
    let key = site
        .public_key
        .as_deref()
        .filter(|_| site.require_signature)
        .ok_or_else(|| user("share_unsigned", "", "Only sites with a key can be shared"))?;
    let key = B64URL.encode(B64.decode(key.trim())?);
    Ok(format!(
        "http://localhost:{}/add#site={origin}&key={key}",
        cfg.listen.port()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_keys_for_new_sites() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let (secret, public) = crate::security::generate_keypair().unwrap();
        let url = |k: &str| B64URL.encode(B64.decode(k).unwrap());
        assert!(prepare(&path, "mesutkurt.net", &url(&public)).is_ok());
        assert!(
            prepare(&path, "mesutkurt.net", &url(&secret)).is_err(),
            "private key"
        );
        assert!(prepare(&path, "mesutkurt.net", "").is_err(), "no key");
        assert!(prepare(&path, "*.com", &url(&public)).is_err(), "wildcard");
        sites::add(&path, "mesutkurt.net", &public, None).unwrap();
        assert!(
            prepare(&path, "mesutkurt.net", &url(&public)).is_err(),
            "existing site"
        );
        let link = link(&path, "https://mesutkurt.net").unwrap();
        assert!(link.ends_with(&url(&public)) && !link.contains(&secret));
    }
}
