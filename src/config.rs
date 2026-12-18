use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

/// Template written by `yaziver setup`. Must match the defaults exactly
/// (see the `template_matches_defaults` test).
pub const TEMPLATE: &str = include_str!("../config.example.toml");

/// One day. Larger windows only make captured signatures reusable for longer.
const MAX_SKEW_SECS: i64 = 86_400;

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
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    // only the tray app checks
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
        if !(10..=MAX_SKEW_SECS).contains(&self.max_clock_skew_secs) {
            bail!("max_clock_skew_secs must be between 10 and {MAX_SKEW_SECS}");
        }
        if self.listen.port() == 0 {
            bail!("listen: a port is required (0 would pick a random one)");
        }
        if self.tls.enabled {
            if self.tls.listen.port() == 0 {
                bail!("[tls] listen: a port is required (0 would pick a random one)");
            }
            if self.tls.listen.port() == self.listen.port() {
                bail!("[tls] listen must use a different port than listen");
            }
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

    /// Settings that load but are probably not what was meant, or weaken security.
    /// They are logged when the service starts or reloads; they are not errors, so a
    /// config that worked before keeps working.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (name, addr) in [("listen", self.listen), ("[tls] listen", self.tls.listen)] {
            if (name == "listen" || self.tls.enabled) && !addr.ip().is_loopback() {
                out.push(format!(
                    "{name} = {addr} is reachable from other computers; any program that can reach it \
                     can claim to be an allowed site. Use 127.0.0.1 unless every site requires signatures"
                ));
            }
        }
        for (i, s) in self.sites.iter().enumerate() {
            if self.sites[..i].iter().any(|x| x.origin == s.origin) {
                out.push(format!(
                    "sites: {} is listed twice; only the first entry is used",
                    s.origin
                ));
            }
            if !s.require_signature && !is_loopback_pattern(&s.origin) {
                out.push(format!(
                    "sites: {} does not require signatures; any page on it (or a script injected into it) can print",
                    s.origin
                ));
            }
        }
        for (i, p) in self.network_printers.iter().enumerate() {
            if self.network_printers[..i].iter().any(|x| x.name == p.name) {
                out.push(format!(
                    "network_printers: '{}' is listed twice; only the first entry is used",
                    p.name
                ));
            }
        }
        if self.allow_direct_network {
            out.push(
                "allow_direct_network = true: allowed sites can send data to any host:port this computer can reach"
                    .into(),
            );
        }
        out
    }

    /// The printer an alias stands for, or the name itself.
    pub fn resolve_alias<'a>(&'a self, name: &'a str) -> &'a str {
        self.aliases
            .iter()
            .find(|a| a.name == name)
            .map_or(name, |a| a.printer.as_str())
    }
}

/// Patterns that can only match this computer (localhost, 127.0.0.1, [::1]).
fn is_loopback_pattern(origin: &str) -> bool {
    let rest = origin.split_once("://").map_or("", |(_, r)| r);
    let host = match rest.find(']') {
        Some(end) if rest.starts_with('[') => &rest[..=end],
        _ => rest.split(':').next().unwrap_or(""),
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "[::1]"
    )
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
        fs::create_dir_all(dir)
            .with_context(|| format!("{} could not be created", dir.display()))?;
    }
    // A partial template (full disk, crash) would stop the service from starting, so it
    // is written completely first. If another process created the file meanwhile, keep it.
    let tmp = filled_temp(path, TEMPLATE)?;
    match tmp.persist_noclobber(path) {
        Ok(_) => Ok(true),
        Err(e) if path.exists() => {
            drop(e);
            Ok(false)
        }
        Err(e) => Err(e.error).with_context(|| format!("{} could not be written", path.display())),
    }
}

/// A temporary file next to `path` holding `text`, flushed to disk.
fn filled_temp(path: &Path, text: &str) -> Result<tempfile::NamedTempFile> {
    use std::io::Write;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::Builder::new()
        .prefix(".config-")
        .suffix(".tmp")
        .tempfile_in(dir)
        .with_context(|| format!("could not create a temporary file in {}", dir.display()))?;
    tmp.write_all(text.as_bytes())
        .and_then(|_| tmp.as_file().sync_all())
        .with_context(|| format!("{} could not be written", path.display()))?;
    Ok(tmp)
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

/// Turns the daily update check on or off, keeping the rest of the file as it is.
pub fn set_check_updates(path: &Path, on: bool) -> Result<()> {
    write_template(path)?;
    let mut doc: toml_edit::DocumentMut = fs::read_to_string(path)?
        .parse()
        .context("could not parse config")?;
    doc["check_updates"] = toml_edit::value(on);
    let text = doc.to_string();
    let check: Config = toml::from_str(&text).context("the updated config would be invalid")?;
    check.validate()?;
    write_atomic(path, &text)
}

/// Writes next to the file and renames, so the running service never reads a partial file.
/// Each write uses its own uniquely named temporary file (two writers cannot mix their
/// contents), which is synced before the rename and removed if anything fails.
pub fn write_atomic(path: &Path, text: &str) -> Result<()> {
    filled_temp(path, text)?
        .persist(path)
        .map(|_| ())
        .map_err(|e| e.error)
        .with_context(|| format!("{} could not be written", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_check_setting_is_written_in_place() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        fs::write(
            &p,
            "# my comment\nlisten = \"127.0.0.1:8182\"\n\n[tls]\nenabled = false\n",
        )
        .unwrap();
        set_check_updates(&p, false).unwrap();
        let text = fs::read_to_string(&p).unwrap();
        let cfg = Config::load(&p).unwrap();
        assert!(!cfg.check_updates, "{text}");
        assert!(!cfg.tls.enabled, "{text}");
        assert!(text.starts_with("# my comment\n"), "{text}");
        set_check_updates(&p, true).unwrap();
        assert!(Config::load(&p).unwrap().check_updates);
        assert_eq!(
            fs::read_to_string(&p)
                .unwrap()
                .matches("check_updates")
                .count(),
            1
        );
        // A missing file is created from the template first.
        let q = d.path().join("new/config.toml");
        set_check_updates(&q, false).unwrap();
        assert!(!Config::load(&q).unwrap().check_updates);
    }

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
            &[
                "https://mesutkurt.net".into(),
                "https://www.mesutkurt.net".into(),
            ],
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
        assert!(normalize_origin("https://user@mesutkurt.net").is_err());
        assert!(normalize_origin("https://mesut kurt.net").is_err());
        assert!(normalize_origin("https://").is_err());
    }

    fn load_text(text: &str) -> Result<Config> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, text).unwrap();
        Config::load(&path)
    }

    fn err(text: &str) -> String {
        format!("{:#}", load_text(text).expect_err(text))
    }

    #[test]
    fn invalid_files_are_rejected_with_a_reason() {
        assert!(err("listen = ").contains("invalid"));
        assert!(err("[[sites]\norigin = 1").contains("invalid"));
        assert!(err("listen = \"127.0.0.1:99999\"").contains("invalid"));
        assert!(err("listen = \"300.0.0.1:8182\"").contains("invalid"));
        assert!(
            err("listen = \"localhost:8182\"").contains("invalid"),
            "a host name is not an IP"
        );
        assert!(err("listen = \"127.0.0.1:0\"").contains("port"));
        assert!(err("[tls]\nlisten = \"127.0.0.1:8182\"").contains("different port"));
        assert!(err("[tls]\nlisten = \"127.0.0.1:0\"").contains("port"));
        assert!(err("max_message_mb = 0").contains("max_message_mb"));
        assert!(err("max_message_mb = 2000").contains("max_message_mb"));
        assert!(err("max_clock_skew_secs = 5").contains("max_clock_skew_secs"));
        assert!(err("max_clock_skew_secs = 9223372036854775807").contains("max_clock_skew_secs"));
        assert!(err("max_clock_skew_secs = -1").contains("max_clock_skew_secs"));
        assert!(
            err("unknown_setting = 1").contains("invalid"),
            "typos are reported"
        );
        assert!(err("[tls]\ncert = \"a.pem\"").contains("together"));
        assert!(
            err("[[sites]]\norigin = \"https://a.com\"\nrequire_signature = true")
                .contains("public_key")
        );
        assert!(
            err("[[sites]]\norigin = \"https://a.com\"\npublic_key = \"eA==\"")
                .contains("public_key")
        );
        assert!(err("[[sites]]\norigin = \"a.com\"").contains("valid origin"));
        assert!(
            err("[[network_printers]]\nname = \"\"\naddress = \"1.2.3.4:9100\"").contains("name")
        );
        assert!(
            err("[[network_printers]]\nname = \"x\"\naddress = \"1.2.3.4\"").contains("host:port")
        );
        assert!(err("[[aliases]]\nname = \"a\"\nprinter = \"P\"\n[[aliases]]\nname = \"a\"\nprinter = \"Q\"")
            .contains("already used"));
        assert!(err("[[aliases]]\nname = \"a\"\nprinter = \"b\"\n[[aliases]]\nname = \"b\"\nprinter = \"Q\"")
            .contains("another alias"));
        assert!(err("[[aliases]]\nname = \"tcp://x\"\nprinter = \"Q\"").contains("not tcp://"));
        // TLS settings are not checked when TLS is off.
        load_text("[tls]\nenabled = false\nlisten = \"127.0.0.1:8182\"").unwrap();
    }

    #[test]
    fn missing_settings_use_defaults_and_old_files_still_load() {
        let empty = load_text("").unwrap();
        assert_eq!(empty.listen, Config::default().listen);
        assert_eq!(empty.sites, Config::default().sites);
        // A v0.1-style file: no aliases, network printers, tls, update or pdf sections.
        let old = load_text(
            "listen = \"127.0.0.1:8182\"\n\n[[sites]]\norigin = \"*://localhost:*\"\nrequire_signature = false\n",
        )
        .unwrap();
        assert!(old.aliases.is_empty() && old.network_printers.is_empty());
        assert!(old.tls.enabled && old.check_updates);
        // A missing file is not an error: defaults apply.
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::load(&dir.path().join("nope.toml")).unwrap();
        assert_eq!(cfg.base_dir, dir.path());
        assert_eq!(cfg.certs_dir(), dir.path().join("certs"));
    }

    #[test]
    fn warnings_for_risky_or_duplicate_settings() {
        assert!(Config::default().warnings().is_empty());
        assert!(load_text(TEMPLATE).unwrap().warnings().is_empty());
        let cfg = load_text(
            "listen = \"0.0.0.0:8182\"\nallow_direct_network = true\n\
             [[sites]]\norigin = \"https://a.com\"\n[[sites]]\norigin = \"https://a.com\"\n\
             [[sites]]\norigin = \"http://[::1]:*\"\n\
             [[network_printers]]\nname = \"P\"\naddress = \"1.2.3.4:9100\"\n\
             [[network_printers]]\nname = \"P\"\naddress = \"1.2.3.5:9100\"\n",
        )
        .unwrap();
        let w = cfg.warnings().join("\n");
        assert!(w.contains("0.0.0.0:8182 is reachable"), "{w}");
        assert!(!w.contains("127.0.0.1:8181"), "tls listen is loopback: {w}");
        assert!(w.contains("https://a.com is listed twice"), "{w}");
        assert!(
            w.contains("https://a.com does not require signatures"),
            "{w}"
        );
        assert!(!w.contains("[::1]"), "loopback sites are fine: {w}");
        assert!(w.contains("'P' is listed twice"), "{w}");
        assert!(w.contains("allow_direct_network"), "{w}");
        assert!(is_loopback_pattern("*://localhost:*"));
        assert!(is_loopback_pattern("http://127.0.0.1"));
        assert!(!is_loopback_pattern("http://localhost.evil.site"));
        assert!(!is_loopback_pattern("https://*.localhost"));
    }

    #[test]
    fn atomic_writes_leave_no_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert!(write_template(&path).unwrap());
        assert!(!write_template(&path).unwrap(), "an existing file is kept");
        write_atomic(&path, "listen = \"127.0.0.1:9000\"\n").unwrap();
        assert_eq!(Config::load(&path).unwrap().listen.port(), 9000);
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, ["config.toml"]);
        // A failed change keeps the old file intact.
        assert!(append_sites(&path, &["not an origin".into()], None, None).is_err());
        assert_eq!(Config::load(&path).unwrap().listen.port(), 9000);
        // Writing into a missing directory fails cleanly instead of panicking.
        assert!(write_atomic(&dir.path().join("missing/config.toml"), "").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_or_read_only_locations_fail_cleanly() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        write_template(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read(&path).is_ok(); // true when running as root
        if !readable {
            assert!(format!("{:#}", Config::load(&path).unwrap_err()).contains("could not be read"));
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
        if !readable {
            assert!(write_atomic(&path, "").is_err());
            assert!(Config::load(&path).is_ok(), "the old file is untouched");
        }
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    }
}
