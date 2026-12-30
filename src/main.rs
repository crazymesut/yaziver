#[cfg(any(windows, target_os = "macos"))]
mod autostart;
mod certs;
mod config;
#[cfg(test)]
mod fuzz;
mod history;
mod i18n;
#[cfg(any(windows, target_os = "macos"))]
mod instance;
mod invite;
mod printers_cfg;
mod printing;
mod protocol;
mod security;
mod server;
mod sites;
#[cfg(any(windows, target_os = "macos"))]
mod tray;
mod ui;
mod update;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use config::Config;
use std::path::{Path, PathBuf};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(
    name = "yaziver",
    version,
    about = "Secure bridge from the browser to local and network printers"
)]
struct Cli {
    /// Config file. Default: config.toml next to the executable, otherwise the OS config directory.
    #[arg(long, short, global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start with a tray icon (the default on macOS/Windows)
    #[cfg(any(windows, target_os = "macos"))]
    App,
    /// Start the service without a UI
    Run,
    /// Start the service and print the management page URL (for systems without a tray)
    Ui,
    /// Machine setup: config file + TLS certificates + trusting the CA (once)
    Setup {
        /// Do not add the CA to the OS trust store
        #[arg(long)]
        skip_trust: bool,
    },
    /// Add a site: generates a signing key and writes the public key to the config
    AddSite {
        /// One or more origins, e.g. https://mesutkurt.net https://www.mesutkurt.net
        #[arg(required = true)]
        origins: Vec<String>,
        /// Do not generate a key, use this public key (for your other machines)
        #[arg(long, conflicts_with = "unsigned")]
        public_key: Option<String>,
        /// Allow unsigned requests (internal network / development only)
        #[arg(long)]
        unsigned: bool,
    },
    /// Only generate an Ed25519 key pair (does not touch the config)
    Keygen,
    /// List printers
    Printers,
    /// Add the local CA to the OS trust store
    TrustCa,
    /// Remove the local CA from the trust store
    UntrustCa,
    /// Show the location and status of config and certificate files
    Status,
}

#[allow(deprecated)] // ring provider: the portable choice
fn main() -> Result<()> {
    update::take_restart_flag();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();
    let _ = rustls::crypto::ring::default_provider().install_default();

    let cli = Cli::parse();
    let cfg_path = config::resolve_path(cli.config.as_deref())?;

    #[cfg(any(windows, target_os = "macos"))]
    let default_cmd = Cmd::App;
    #[cfg(not(any(windows, target_os = "macos")))]
    let default_cmd = Cmd::Run;
    // The tray event loop needs the main thread; tokio is started only where needed.
    let block_on = |f: std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>>>>| {
        tokio::runtime::Runtime::new()?.block_on(f)
    };
    let command = cli.command.unwrap_or(default_cmd);
    if is_service(&command) {
        // The previous version, if an update left it behind.
        update::cleanup_leftovers(&cfg_path);
        if update::restarted() {
            tracing::info!("updated to v{}", update::CURRENT);
        }
    }

    match command {
        #[cfg(any(windows, target_os = "macos"))]
        Cmd::App => tray::run(cfg_path, cli.config.is_some()),
        Cmd::Ui => block_on(Box::pin(async move {
            config::write_template(&cfg_path)?;
            let (base, token) = ui::start(cfg_path.clone()).await?;
            println!("{base}#{token}:sites");
            let page = format!("{base}#{token}:sites");
            invite::set_opener(move || println!("A site is waiting for your approval: {page}"));
            let updates = format!("{base}#{token}:update");
            update::spawn_periodic(cfg_path.clone(), move |v| {
                println!("YaziVer v{v} is available. To update: {updates}");
            });
            server::run(Config::load(&cfg_path)?, cfg_path).await
        })),
        Cmd::Run => {
            if !cfg_path.exists() {
                tracing::info!(
                    "{} not found, using defaults (create it with 'yaziver setup')",
                    cfg_path.display()
                );
            }
            block_on(Box::pin(async move {
                server::run(Config::load(&cfg_path)?, cfg_path).await
            }))
        }
        Cmd::Setup { skip_trust } => setup(&cfg_path, skip_trust),
        Cmd::AddSite {
            origins,
            public_key,
            unsigned,
        } => add_site(&cfg_path, &origins, public_key, unsigned),
        Cmd::Keygen => {
            let (secret, public) = security::generate_keypair()?;
            print_keys(&secret, &public);
            Ok(())
        }
        Cmd::Printers => {
            let cfg = Config::load(&cfg_path)?;
            let (names, default) = printing::list_blocking()?;
            if names.is_empty() && cfg.network_printers.is_empty() {
                println!("No printers found.");
            }
            for n in names {
                let mark = if default.as_deref() == Some(n.as_str()) {
                    " (default)"
                } else {
                    ""
                };
                println!("{n}{mark}");
            }
            for p in &cfg.network_printers {
                println!("{} (network: {})", p.name, p.address);
            }
            Ok(())
        }
        Cmd::TrustCa => {
            let cfg = Config::load(&cfg_path)?;
            let paths = certs::CertPaths::new(&cfg.certs_dir());
            certs::ensure(&paths)?;
            certs::trust_ca(&paths)
        }
        Cmd::UntrustCa => certs::untrust_ca(),
        Cmd::Status => status(&cfg_path),
    }
}

/// Commands that run the service (and may have been restarted by an update).
fn is_service(command: &Cmd) -> bool {
    match command {
        #[cfg(any(windows, target_os = "macos"))]
        Cmd::App => true,
        Cmd::Run | Cmd::Ui => true,
        _ => false,
    }
}

fn setup(cfg_path: &Path, skip_trust: bool) -> Result<()> {
    if config::write_template(cfg_path)? {
        println!("Config created: {}", cfg_path.display());
    } else {
        println!("Config already exists: {}", cfg_path.display());
    }
    let cfg = Config::load(cfg_path)?;
    let paths = certs::CertPaths::new(&cfg.certs_dir());
    let outcome = certs::ensure(&paths).context("could not create TLS certificates")?;
    println!(
        "TLS certificates ready: {} ({outcome:?})",
        paths.dir.display()
    );
    if skip_trust {
        println!("To trust the CA later: yaziver trust-ca");
    } else {
        certs::trust_ca(&paths)?;
    }
    println!();
    println!("Setup complete. To start: yaziver run");
    println!("To add a site:           yaziver add-site https://mesutkurt.net");
    Ok(())
}

fn add_site(
    cfg_path: &Path,
    origins: &[String],
    public_key: Option<String>,
    unsigned: bool,
) -> Result<()> {
    let origins = origins
        .iter()
        .map(|o| config::normalize_origin(o))
        .collect::<Result<Vec<_>>>()?;

    let (secret, public) = if unsigned {
        (None, None)
    } else if let Some(pk) = public_key {
        security::parse_public_key(&pk).context("invalid --public-key")?;
        (None, Some(pk.trim().to_string()))
    } else {
        let (s, p) = security::generate_keypair()?;
        (Some(s), Some(p))
    };

    config::append_sites(cfg_path, &origins, public.as_deref(), None)?;
    println!("{} updated:", cfg_path.display());
    for o in &origins {
        println!(
            "  + {o}{}",
            if unsigned { " (unsigned)" } else { " (signed)" }
        );
    }
    if let (Some(s), Some(p)) = (secret, public.as_deref()) {
        println!();
        print_keys(&s, p);
        println!();
        println!("To add it on other machines with the same public key:");
        println!("  yaziver add-site {} --public-key {p}", origins.join(" "));
        println!("(or copy this config.toml; it contains no secrets)");
    }
    println!();
    println!("A running service picks up the change automatically.");
    Ok(())
}

fn print_keys(secret: &str, public: &str) {
    println!("PRIVATE KEY — keep it on the server only (Laravel .env), never share it:");
    println!("  YAZIVER_SECRET_KEY={secret}");
    println!();
    println!("PUBLIC KEY — config.toml [[sites]] public_key:");
    println!("  {public}");
}

fn status(cfg_path: &Path) -> Result<()> {
    let cfg = Config::load(cfg_path)?;
    println!(
        "Config:      {}{}",
        cfg_path.display(),
        if cfg_path.exists() {
            ""
        } else {
            " (missing, using defaults)"
        }
    );
    println!("ws://        {}", cfg.listen);
    if cfg.tls.enabled {
        println!("wss://       {}", cfg.tls.listen);
        match (&cfg.tls.cert, &cfg.tls.key) {
            (Some(c), _) => println!("Certificate: {} (provided manually)", c.display()),
            _ => {
                let paths = certs::CertPaths::new(&cfg.certs_dir());
                println!("Certificates: {}", paths.dir.display());
                match certs::leaf_expiry(&paths) {
                    Some(exp) => println!(
                        "  localhost certificate expires: {} (renews automatically)",
                        exp.date()
                    ),
                    None => println!("  not created yet (created on first run)"),
                }
            }
        }
    } else {
        println!("wss://       disabled");
    }
    println!("Sites:");
    for s in &cfg.sites {
        println!(
            "  {} {}",
            s.origin,
            if s.require_signature {
                "(signed)"
            } else {
                "(unsigned)"
            }
        );
    }
    for p in &cfg.network_printers {
        println!("Network printer: {} -> {}", p.name, p.address);
    }
    Ok(())
}
