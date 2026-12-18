//! Site operations used by the UI: create (generate keys), add (paste a key), edit, delete.

use crate::config::{self, Config};
use crate::security;
use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use ed25519_dalek::SigningKey;
use std::{fs, path::Path};

/// An error shown in the UI. The page picks the localized text by `code`.
#[derive(Debug)]
pub struct UserError {
    pub code: &'static str,
    pub arg: String,
    message: String,
}

impl std::fmt::Display for UserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for UserError {}

pub(crate) fn user(
    code: &'static str,
    arg: impl ToString,
    message: impl Into<String>,
) -> anyhow::Error {
    UserError {
        code,
        arg: arg.to_string(),
        message: message.into(),
    }
    .into()
}

fn ensure_free(path: &Path, origins: &[String]) -> Result<()> {
    let cfg = Config::load(path)?;
    if let Some(s) = cfg.sites.iter().find(|s| origins.contains(&s.origin)) {
        let o = &s.origin;
        return Err(user("site_exists", o, format!("{o} is already defined")));
    }
    Ok(())
}

/// Turns the address typed by the user into a list of origins.
/// "mesutkurt.net" -> ["https://mesutkurt.net", "https://www.mesutkurt.net"]
pub fn origins_for(input: &str) -> Result<Vec<String>> {
    let input = input.trim().to_ascii_lowercase();
    if input.is_empty() {
        return Err(user(
            "address_empty",
            "",
            "Enter the site address, e.g. mesutkurt.net",
        ));
    }
    let (scheme, rest) = input.split_once("://").unwrap_or(("https", &input));
    if !matches!(scheme, "http" | "https") {
        return Err(user(
            "address_scheme",
            "",
            "The address must start with http:// or https://",
        ));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => {
            let n: u16 = p
                .parse()
                .map_err(|_| user("port_invalid", p, format!("Invalid port: {p}")))?;
            (h, Some(n))
        }
        None => (authority, None),
    };
    if !host.is_ascii() {
        return Err(user(
            "address_idn",
            "",
            "Enter internationalized domain names in their xn-- form",
        ));
    }
    let label_ok =
        |l: &str| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !host.split('.').all(label_ok) || (host != "localhost" && !host.contains('.')) {
        return Err(user(
            "address_invalid",
            authority,
            format!("'{authority}' is not a valid site address"),
        ));
    }
    // Browsers omit the default port from the Origin header.
    let default_port = if scheme == "https" { 443 } else { 80 };
    let suffix = match port {
        Some(p) if p != default_port => format!(":{p}"),
        _ => String::new(),
    };
    let mut hosts = vec![host.to_string()];
    let is_ip = host.parse::<std::net::Ipv4Addr>().is_ok();
    if host != "localhost" && !is_ip && port.is_none() {
        match host.strip_prefix("www.") {
            Some(bare) if bare.contains('.') => hosts.push(bare.to_string()),
            Some(_) => {}
            None => hosts.push(format!("www.{host}")),
        }
    }
    Ok(hosts
        .into_iter()
        .map(|h| format!("{scheme}://{h}{suffix}"))
        .collect())
}

/// Extracts the public key from a pasted key. 32 bytes: public, 64 bytes: private.
pub fn public_from_any(key: &str) -> Result<String> {
    let bytes = B64.decode(key.trim()).map_err(|_| {
        user(
            "key_unreadable",
            "",
            "The key could not be read. Make sure you copied all of it",
        )
    })?;
    match bytes.len() {
        32 => {
            security::parse_public_key(key)
                .map_err(|_| user("key_invalid", "", "Invalid public key"))?;
            Ok(key.trim().to_string())
        }
        64 => {
            let pair: [u8; 64] = bytes.try_into().expect("length was checked");
            let sk = SigningKey::from_keypair_bytes(&pair)
                .map_err(|_| user("key_invalid", "", "Invalid private key"))?;
            Ok(B64.encode(sk.verifying_key().to_bytes()))
        }
        n => Err(user(
            "key_invalid",
            "",
            format!("This is not a YaziVer key ({n} bytes)"),
        )),
    }
}

pub struct Defined {
    pub origins: Vec<String>,
    pub public: String,
    pub secret: String,
}

pub fn define(path: &Path, address: &str, printer: Option<&str>) -> Result<Defined> {
    let origins = origins_for(address)?;
    config::write_template(path)?;
    ensure_free(path, &origins)?;
    let (secret, public) = security::generate_keypair()?;
    config::append_sites(path, &origins, Some(&public), printer)?;
    Ok(Defined {
        origins,
        public,
        secret,
    })
}

pub fn add(path: &Path, address: &str, key: &str, printer: Option<&str>) -> Result<Vec<String>> {
    let origins = origins_for(address)?;
    let public = public_from_any(key)?;
    config::write_template(path)?;
    ensure_free(path, &origins)?;
    config::append_sites(path, &origins, Some(&public), printer)?;
    Ok(origins)
}

/// Updates existing entries. Without `address` the address is kept; without `key` the key is kept.
/// Without `printer` the site can print to all printers.
pub fn edit(
    path: &Path,
    origins: &[String],
    address: Option<&str>,
    key: Option<&str>,
    printer: Option<&str>,
) -> Result<()> {
    let public = key.map(public_from_any).transpose()?;
    let text = fs::read_to_string(path)?;
    let mut doc: toml_edit::DocumentMut = text.parse().context("could not parse config")?;
    let sites = doc
        .get_mut("sites")
        .and_then(|s| s.as_array_of_tables_mut())
        .ok_or_else(|| user("site_not_found", "", "Site to edit not found"))?;
    let origin_of =
        |t: &toml_edit::Table| t.get("origin").and_then(|o| o.as_str()).map(String::from);
    let is_target = |t: &toml_edit::Table| origin_of(t).is_some_and(|o| origins.contains(&o));
    let mut edited = sites
        .iter()
        .find(|t| is_target(t))
        .ok_or_else(|| user("site_not_found", "", "Site to edit not found"))?
        .clone();
    if let Some(k) = public {
        edited["public_key"] = toml_edit::value(k);
        edited["require_signature"] = toml_edit::value(true);
    }
    match printer {
        Some(p) => edited["printer"] = toml_edit::value(p),
        None => {
            edited.remove("printer");
        }
    }
    let new_origins = match address {
        Some(a) => origins_for(a)?,
        None => origins.to_vec(),
    };
    for t in sites.iter().filter(|t| !is_target(t)) {
        if let Some(o) = origin_of(t).filter(|o| new_origins.contains(o)) {
            return Err(user(
                "site_exists",
                &o,
                format!("{o} already exists in another entry"),
            ));
        }
    }
    sites.retain(|t| !is_target(t));
    for o in new_origins {
        let mut t = edited.clone();
        t["origin"] = toml_edit::value(o);
        sites.push(t);
    }
    let out = doc.to_string();
    let check: Config = toml::from_str(&out).context("the updated config would be invalid")?;
    check.validate()?;
    config::write_atomic(path, &out)
}

pub fn remove(path: &Path, origins: &[String]) -> Result<()> {
    config::write_template(path)?;
    let text = fs::read_to_string(path)?;
    let mut doc: toml_edit::DocumentMut = text.parse().context("could not parse config")?;
    let sites = doc
        .get_mut("sites")
        .and_then(|s| s.as_array_of_tables_mut())
        .ok_or_else(|| user("site_not_found", "", "Site to delete not found"))?;
    let before = sites.len();
    sites.retain(|t| {
        !t.get("origin")
            .and_then(|o| o.as_str())
            .is_some_and(|o| origins.iter().any(|x| x == o))
    });
    if sites.len() == before {
        return Err(user("site_not_found", "", "Site to delete not found"));
    }
    if sites.is_empty() {
        // Without the key the default (localhost) sites would come back.
        doc.insert("sites", toml_edit::value(toml_edit::Array::new()));
    }
    let out = doc.to_string();
    let check: Config = toml::from_str(&out).context("the updated config would be invalid")?;
    check.validate()?;
    config::write_atomic(path, &out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let o = |s| origins_for(s).unwrap();
        assert_eq!(
            o("mesutkurt.net"),
            ["https://mesutkurt.net", "https://www.mesutkurt.net"]
        );
        assert_eq!(
            o("https://WWW.mesutkurt.net/a?b"),
            ["https://www.mesutkurt.net", "https://mesutkurt.net"]
        );
        assert_eq!(o("http://depo.local:8080"), ["http://depo.local:8080"]);
        assert_eq!(o("192.168.1.9"), ["https://192.168.1.9"]);
        for bad in [
            "",
            "xxxx",
            "*.com",
            "https://*",
            "ftp://a.com",
            "a@b.com",
            "a..com",
            "şeker.com",
        ] {
            assert!(origins_for(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn private_key_is_reduced_to_public() {
        let (secret, public) = security::generate_keypair().unwrap();
        assert_eq!(public_from_any(&secret).unwrap(), public);
        assert_eq!(public_from_any(&public).unwrap(), public);
        assert!(public_from_any("hello").is_err());
    }

    #[test]
    fn editing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let d = define(&path, "mesutkurt.net", Some("Zebra")).unwrap();
        let find = |o: &str| {
            Config::load(&path)
                .unwrap()
                .sites
                .into_iter()
                .find(|s| s.origin == o)
        };
        // Only the printer changes; the key is kept.
        edit(&path, &d.origins, None, None, Some("HP")).unwrap();
        let s = find("https://mesutkurt.net").unwrap();
        assert_eq!(s.printer.as_deref(), Some("HP"));
        assert_eq!(s.public_key.as_deref(), Some(d.public.as_str()));
        // The address changes and the old one is gone.
        edit(&path, &d.origins, Some("yyyy.com"), None, None).unwrap();
        assert!(find("https://mesutkurt.net").is_none());
        let s = find("https://www.yyyy.com").unwrap();
        assert!(s.printer.is_none() && s.require_signature);
        // The key changes; even if a private key is given, only the public one is stored.
        let now = origins_for("yyyy.com").unwrap();
        let (secret, public) = security::generate_keypair().unwrap();
        edit(&path, &now, None, Some(&secret), None).unwrap();
        assert_eq!(find("https://yyyy.com").unwrap().public_key, Some(public));
        assert!(!fs::read_to_string(&path).unwrap().contains(&secret));
        // Cannot move onto another entry's address; on error the file is unchanged.
        define(&path, "zzzz.com", None).unwrap();
        let before = fs::read_to_string(&path).unwrap();
        assert!(edit(&path, &now, Some("zzzz.com"), None, None).is_err());
        assert!(edit(&path, &now, None, Some("bozuk"), None).is_err());
        assert_eq!(before, fs::read_to_string(&path).unwrap());
    }

    #[test]
    fn define_add_remove() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let d = define(&path, "mesutkurt.net", None).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains(&d.secret));
        assert!(add(&path, "mesutkurt.net", &d.public, None).is_err());
        remove(&path, &d.origins).unwrap();
        assert_eq!(Config::load(&path).unwrap().sites.len(), 2);
        add(&path, "mesutkurt.net", &d.secret, Some("Zebra")).unwrap();
        assert!(
            Config::load(&path)
                .unwrap()
                .sites
                .iter()
                .filter(|s| s.printer.as_deref() == Some("Zebra"))
                .count()
                == 2
        );
        assert!(!fs::read_to_string(&path).unwrap().contains(&d.secret));
        let all: Vec<_> = Config::load(&path)
            .unwrap()
            .sites
            .into_iter()
            .map(|s| s.origin)
            .collect();
        remove(&path, &all).unwrap();
        assert!(Config::load(&path).unwrap().sites.is_empty());
        // Must be possible to add again after everything was deleted.
        define(&path, "mesutkurt.net", None).unwrap();
    }
}
