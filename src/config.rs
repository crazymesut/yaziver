use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

/// Template written by `yaziver setup`. Must match the defaults exactly
/// (see the `template_matches_defaults` test).
pub const TEMPLATE: &str = include_str!("../config.example.toml");

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_listen")]
    pub listen: SocketAddr,
    #[serde(default = "default_max_message_mb")]
    pub max_message_mb: usize,
    #[serde(default = "default_skew")]
    pub max_clock_skew_secs: i64,
    #[serde(default)]
    pub allow_direct_network: bool,
    #[serde(default = "yes")]
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))] // only the tray app checks
    pub check_updates: bool,
    #[serde(default)]
    pub tls: TlsConfig,
    #[serde(default)]
    pub pdf: PdfConfig,
    #[serde(default = "default_sites")]
    pub sites: Vec<SiteConfig>,
    #[serde(default)]
    pub network_printers: Vec<NetworkPrinter>,
    #[serde(default)]
    pub aliases: Vec<Alias>,

    /// Directory of the config file (certificates live in `certs/` below it).
    #[serde(skip)]
    pub base_dir: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TlsConfig {
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default = "default_tls_listen")]
    pub listen: SocketAddr,
    pub cert: Option<PathBuf>,
    pub key: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(not(windows), allow(dead_code))] // only used on Windows
pub struct PdfConfig {
    pub sumatra_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SiteConfig {
    pub origin: String,
    #[serde(default)]
    pub require_signature: bool,
    #[serde(default)]
    pub public_key: Option<String>,
    /// If set, the site sees only this printer and can print only to it.
    #[serde(default)]
    pub printer: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkPrinter {
    pub name: String,
    pub address: String,
}

/// A name that sites can print to, mapped to a printer of this computer.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alias {
    pub name: String,
    pub printer: String,
}

fn yes() -> bool {
    true
}
fn default_listen() -> SocketAddr {
    "127.0.0.1:8182".parse().unwrap()
}
fn default_tls_listen() -> SocketAddr {
    "127.0.0.1:8181".parse().unwrap()
}
fn default_max_message_mb() -> usize {
    64
}
fn default_skew() -> i64 {
    300
}
fn default_sites() -> Vec<SiteConfig> {
    ["*://localhost:*", "*://127.0.0.1:*"]
        .into_iter()
        .map(|o| SiteConfig {
            origin: o.into(),
            require_signature: false,
            public_key: None,
            printer: None,
        })
        .collect()
}

impl Default for TlsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            listen: default_tls_listen(),
            cert: None,
            key: None,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: default_listen(),
            max_message_mb: default_max_message_mb(),
            max_clock_skew_secs: default_skew(),
            allow_direct_network: false,
            check_updates: true,
            tls: TlsConfig::default(),
            pdf: PdfConfig::default(),
            sites: default_sites(),
            network_printers: Vec::new(),
            aliases: Vec::new(),
            base_dir: PathBuf::from("."),
        }
    }
}

/// Resolves the path of the config file:
/// 1) the one given with `--config`, 2) `config.toml` next to the executable
///    (portable install), 3) the operating system's config directory.
pub fn resolve_path(cli: Option<&Path>) -> Result<PathBuf> {
    if let Some(p) = cli {
        return Ok(p.to_path_buf());
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join("config.toml");
            if p.exists() {
                return Ok(p);
            }
        }
    }
    let dir = dirs::config_dir().context("OS config directory not found")?;
    Ok(dir.join("yaziver").join("config.toml"))
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let mut cfg: Config = if path.exists() {
            let text = fs::read_to_string(path)
                .with_context(|| format!("{} could not be read", path.display()))?;
            toml::from_str(&text).with_context(|| format!("{} is invalid", path.display()))?
        } else {
            Config::default()
        };
        cfg.base_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn certs_dir(&self) -> PathBuf {
        self.base_dir.join("certs")
    }

    pub fn validate(&self) -> Result<()> {
        if !(1..=1024).contains(&self.max_message_mb) {
            bail!("max_message_mb must be between 1 and 1024");
        }
        if self.max_clock_skew_secs < 10 {
            bail!("max_clock_skew_secs must be at least 10");
        }
        if self.tls.cert.is_some() != self.tls.key.is_some() {
            bail!("[tls] cert and key must be given together");
        }
        for s in &self.sites {
            validate_origin_pattern(&s.origin)?;
            if s.require_signature && s.public_key.is_none() {
                bail!(
                    "{}: require_signature = true requires a public_key",
                    s.origin
                );
            }
            if let Some(k) = &s.public_key {
                crate::security::parse_public_key(k)
                    .with_context(|| format!("{}: invalid public_key", s.origin))?;
            }
        }
        for p in &self.network_printers {
            if p.name.trim().is_empty() {
                bail!("network_printers: name cannot be empty");
            }
            if !crate::printing::valid_tcp_address(&p.address) {
                bail!("{}: address must be in 'host:port' form", p.name);
            }
        }
        for (i, a) in self.aliases.iter().enumerate() {
            let name = &a.name;
            if name.trim().is_empty() || name.starts_with("tcp://") || a.printer.trim().is_empty() {
                bail!("aliases: '{name}' needs a name (not tcp://) and a printer");
            }
            if self.aliases[..i].iter().any(|x| &x.name == name)
                || self.network_printers.iter().any(|p| &p.name == name)
            {
                bail!("aliases: the name '{name}' is already used");
            }
            if self.aliases.iter().any(|x| x.name == a.printer) {
                bail!("aliases: '{name}' cannot point to another alias");
            }
        }
        Ok(())
    }

    /// The printer an alias stands for, or the name itself.
    pub fn resolve_alias<'a>(&'a self, name: &'a str) -> &'a str {
        self.aliases
            .iter()
            .find(|a| a.name == name)
            .map_or(name, |a| a.printer.as_str())
    }
}

/// Validates an origin pattern and strips the trailing "/".
pub fn normalize_origin(origin: &str) -> Result<String> {
    let o = origin.trim().trim_end_matches('/').to_string();
    validate_origin_pattern(&o)?;
    Ok(o)
}

fn validate_origin_pattern(o: &str) -> Result<()> {
    let Some((scheme, rest)) = o.split_once("://") else {
        bail!("'{o}' is not a valid origin; example: https://mesutkurt.net");
    };
    if !matches!(scheme, "http" | "https" | "*") {
        bail!("'{o}': scheme must be http, https or *");
    }
    if rest.is_empty()
        || rest.contains('/')
        || rest.contains('@')
        || rest.contains(char::is_whitespace)
    {
        bail!("'{o}': an origin must be scheme://host[:port] only (no path)");
    }
    Ok(())
}

/// Writes the template if there is no config. Returns `true` if it wrote one.
pub fn write_template(path: &Path) -> Result<bool> {
    if path.exists() {
        return Ok(false);
    }
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(dir).with_context(|| format!("{} could not be created", dir.display()))?;
    }
    fs::write(path, TEMPLATE).with_context(|| format!("{} could not be written", path.display()))?;
    Ok(true)
}

/// Appends `[[sites]]` entries to the config file.
pub fn append_sites(
    path: &Path,
    origins: &[String],
    public_key: Option<&str>,
    printer: Option<&str>,
) -> Result<()> {
    write_template(path)?;
    let existing = Config::load(path)?;
    let mut text = fs::read_to_string(path)?;
    // If all sites were deleted the file has `sites = []`, which cannot coexist with [[sites]].
    let mut doc: toml_edit::DocumentMut = text.parse()?;
    if doc
        .get("sites")
        .and_then(|s| s.as_array())
        .is_some_and(|a| a.is_empty())
    {
        doc.remove("sites");
        text = doc.to_string();
    }
    if !text.ends_with('\n') {
        text.push('\n');
    }
    for origin in origins {
        if existing.sites.iter().any(|s| &s.origin == origin) {
            bail!(
                "{origin} is already defined in {}; edit the file to change it",
                path.display()
            );
        }
        text.push_str("\n[[sites]]\n");
        text.push_str(&format!(
            "origin = {}\n",
            toml::Value::String(origin.clone())
        ));
        match public_key {
            Some(k) => {
                text.push_str("require_signature = true\n");
                text.push_str(&format!(
                    "public_key = {}\n",
                    toml::Value::String(k.to_string())
                ));
            }
            None => text.push_str("require_signature = false\n"),
        }
        if let Some(p) = printer {
            text.push_str(&format!(
                "printer = {}\n",
                toml::Value::String(p.to_string())
            ));
        }
    }
    // Make sure the result is valid before writing it.
    let check: Config = toml::from_str(&text).context("the updated config would be invalid")?;
    check.validate()?;
    write_atomic(path, &text)
}

/// Writes next to the file and renames, so the running service never reads a partial file.
pub fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, text).with_context(|| format!("{} could not be written", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("{} could not be written", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_matches_defaults() {
        let t: Config = toml::from_str(TEMPLATE).unwrap();
        let d = Config::default();
        assert_eq!(t.listen, d.listen);
        assert_eq!(t.max_message_mb, d.max_message_mb);
        assert_eq!(t.max_clock_skew_secs, d.max_clock_skew_secs);
        assert_eq!(t.allow_direct_network, d.allow_direct_network);
        assert_eq!(t.check_updates, d.check_updates);
        assert_eq!(t.tls.enabled, d.tls.enabled);
        assert_eq!(t.tls.listen, d.tls.listen);
        assert_eq!(t.sites, d.sites);
        t.validate().unwrap();
    }

    #[test]
    fn append_sites_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let (_, public) = crate::security::generate_keypair().unwrap();
        append_sites(
            &path,
            &["https://mesutkurt.net".into(), "https://www.mesutkurt.net".into()],
            Some(&public),
            None,
        )
        .unwrap();
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.sites.len(), 4);
        assert!(cfg.sites[2].require_signature);
        assert_eq!(cfg.sites[3].public_key.as_deref(), Some(public.as_str()));
        assert!(append_sites(&path, &["https://mesutkurt.net".into()], None, None).is_err());
    }

    #[test]
    fn origin_normalization() {
        assert_eq!(
            normalize_origin("https://mesutkurt.net/").unwrap(),
            "https://mesutkurt.net"
        );
        assert!(normalize_origin("mesutkurt.net").is_err());
        assert!(normalize_origin("https://mesutkurt.net/yol").is_err());
        assert!(normalize_origin("ftp://mesutkurt.net").is_err());
    }
}
