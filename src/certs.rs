//! Automatic certificate management for wss://.
//!
//! - On first run a machine-specific local CA is generated (valid for 20 years).
//! - "Name Constraints" restrict the CA to issuing certificates for
//!   localhost / 127.0.0.1 / ::1 only. Even if its key is stolen, it cannot
//!   be used to impersonate other sites.
//! - The localhost certificate is valid for 820 days (under Apple's 825-day limit)
//!   and the service renews it automatically 60 days before it expires.
//!   The CA does not change, so browsers do not need to trust it again.

use anyhow::{bail, Context, Result};
use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DistinguishedName, DnType,
    ExtendedKeyUsagePurpose, GeneralSubtree, IsCa, KeyPair, KeyUsagePurpose, NameConstraints,
    SanType, SerialNumber,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use time::{Duration, OffsetDateTime};

pub const CA_NAME: &str = "YaziVer Local CA";
const CA_DAYS: i64 = 365 * 20;
const LEAF_DAYS: i64 = 820;
const RENEW_BEFORE_DAYS: i64 = 60;

#[derive(Debug, Clone)]
pub struct CertPaths {
    pub dir: PathBuf,
    pub ca_cert: PathBuf,
    pub ca_key: PathBuf,
    pub leaf_cert: PathBuf,
    pub leaf_key: PathBuf,
    meta: PathBuf,
}

impl CertPaths {
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            ca_cert: dir.join("yaziver-ca.crt"),
            ca_key: dir.join("yaziver-ca.key"),
            leaf_cert: dir.join("localhost.crt"),
            leaf_key: dir.join("localhost.key"),
            meta: dir.join("localhost.json"),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Meta {
    /// Expiry of the server certificate (unix seconds)
    not_after: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Unchanged,
    LeafRenewed,
    /// A new CA was generated: `yaziver trust-ca` is needed for browsers to trust it.
    CaCreated,
}

/// Creates what is missing and renews what is about to expire. Idempotent.
pub fn ensure(paths: &CertPaths) -> Result<Outcome> {
    fs::create_dir_all(&paths.dir)
        .with_context(|| format!("{} could not be created", paths.dir.display()))?;

    let (ca_key, created) = if paths.ca_key.exists() && paths.ca_cert.exists() {
        let pem = fs::read_to_string(&paths.ca_key).context("could not read the CA key")?;
        (
            KeyPair::from_pem(&pem).context("the CA key is corrupt")?,
            false,
        )
    } else {
        let key = KeyPair::generate()?;
        let cert = ca_params()?.self_signed(&key)?;
        write_private(&paths.ca_key, &key.serialize_pem())?;
        fs::write(&paths.ca_cert, cert.pem())?;
        let _ = fs::remove_file(&paths.meta);
        (key, true)
    };

    if created || leaf_needs_renewal(paths) {
        issue_leaf(paths, &ca_key)?;
        return Ok(if created {
            Outcome::CaCreated
        } else {
            Outcome::LeafRenewed
        });
    }
    Ok(Outcome::Unchanged)
}

pub fn leaf_expiry(paths: &CertPaths) -> Option<OffsetDateTime> {
    let meta: Meta = serde_json::from_str(&fs::read_to_string(&paths.meta).ok()?).ok()?;
    OffsetDateTime::from_unix_timestamp(meta.not_after).ok()
}

fn leaf_needs_renewal(paths: &CertPaths) -> bool {
    if !paths.leaf_cert.exists() || !paths.leaf_key.exists() {
        return true;
    }
    match leaf_expiry(paths) {
        Some(exp) => exp - OffsetDateTime::now_utc() < Duration::days(RENEW_BEFORE_DAYS),
        None => true,
    }
}

fn dn(cn: &str) -> DistinguishedName {
    let mut d = DistinguishedName::new();
    d.push(DnType::CommonName, cn);
    d.push(DnType::OrganizationName, "YaziVer");
    d
}

/// CA parameters. Name and key usage are fixed, so a CA re-signed with the stored
/// key has the same identity as the CA on disk (and in the trust store).
fn ca_params() -> Result<CertificateParams> {
    let mut p = CertificateParams::new(Vec::<String>::new())?;
    p.distinguished_name = dn(CA_NAME);
    p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    p.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    p.name_constraints = Some(NameConstraints {
        permitted_subtrees: vec![
            GeneralSubtree::DnsName("localhost".into()),
            GeneralSubtree::IpAddress(CidrSubnet::from_v4_prefix([127, 0, 0, 1], 32)),
            GeneralSubtree::IpAddress(CidrSubnet::from_v6_prefix(
                Ipv6Addr::LOCALHOST.octets(),
                128,
            )),
        ],
        excluded_subtrees: Vec::new(),
    });
    let now = OffsetDateTime::now_utc();
    p.not_before = now - Duration::days(1);
    p.not_after = now + Duration::days(CA_DAYS);
    p.serial_number = Some(random_serial()?);
    Ok(p)
}

fn issue_leaf(paths: &CertPaths, ca_key: &KeyPair) -> Result<()> {
    // The expiry record is written last. Removing it first means that if anything below
    // fails halfway (full disk, crash), the next start sees no record and issues again,
    // instead of trusting a key and certificate that may not belong together.
    match fs::remove_file(&paths.meta) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(e).context("could not update the certificate record")
        }
        _ => {}
    }
    let ca = ca_params()?.self_signed(ca_key)?;

    let mut p = CertificateParams::new(vec!["localhost".to_string()])?;
    p.subject_alt_names
        .push(SanType::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    p.subject_alt_names
        .push(SanType::IpAddress(IpAddr::V6(Ipv6Addr::LOCALHOST)));
    p.distinguished_name = dn("localhost");
    p.is_ca = IsCa::ExplicitNoCa;
    p.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    p.use_authority_key_identifier_extension = true;
    let now = OffsetDateTime::now_utc();
    p.not_before = now - Duration::days(1);
    p.not_after = now + Duration::days(LEAF_DAYS);
    p.serial_number = Some(random_serial()?);
    let not_after = p.not_after;

    let key = KeyPair::generate()?;
    let cert = p.signed_by(&key, &ca, ca_key)?;
    write_private(&paths.leaf_key, &key.serialize_pem())?;
    fs::write(&paths.leaf_cert, cert.pem())?;
    fs::write(
        &paths.meta,
        serde_json::to_string(&Meta {
            not_after: not_after.unix_timestamp(),
        })?,
    )?;
    Ok(())
}

fn random_serial() -> Result<SerialNumber> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("could not generate random bytes: {e}"))?;
    b[0] &= 0x7f; // keep it positive
    b[0] |= 0x01; // no leading zero byte
    Ok(SerialNumber::from_slice(&b))
}

fn write_private(path: &Path, content: &str) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("{} could not be written", path.display()))?;
        f.write_all(content.as_bytes())?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::write(path, content).with_context(|| format!("{} could not be written", path.display()))
    }
}

// --- Operating system trust store -------------------------------------------

fn run(program: &str, args: &[&str]) -> Result<()> {
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let status = command
        .args(args)
        .status()
        .with_context(|| format!("{program} could not be run"))?;
    if !status.success() {
        bail!("{program} failed ({status})");
    }
    Ok(())
}

/// Adds the local CA to the user's trust store.
pub fn trust_ca(paths: &CertPaths) -> Result<()> {
    let ca = paths.ca_cert.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        // User store: no admin rights needed; Windows shows a confirmation dialog.
        run("certutil", &["-user", "-addstore", "Root", &ca])?;
        println!("CA added to the Windows user trust store (used by Chrome and Edge).");
        println!("If Firefox does not recognize it: about:config -> security.enterprise_roots.enabled = true");
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let keychain = dirs::home_dir()
            .context("home directory not found")?
            .join("Library/Keychains/login.keychain-db");
        run(
            "security",
            &[
                "add-trusted-cert",
                "-r",
                "trustRoot",
                "-k",
                &keychain.to_string_lossy(),
                &ca,
            ],
        )?;
        println!("CA added to the macOS keychain (used by Safari and Chrome).");
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dbs = linux_nss_dbs()?;
        if dbs.is_empty() || which("certutil").is_none() {
            println!("Automatic installation on Linux requires 'certutil' (Debian/Ubuntu: sudo apt install libnss3-tools).");
        } else {
            for db in &dbs {
                let d = format!("sql:{}", db.display());
                let _ = run("certutil", &["-d", &d, "-D", "-n", CA_NAME]).ok();
                run(
                    "certutil",
                    &["-d", &d, "-A", "-t", "C,,", "-n", CA_NAME, "-i", &ca],
                )?;
                println!("CA added: {}", db.display());
            }
        }
        println!("System-wide (optional):");
        println!("  sudo cp '{ca}' /usr/local/share/ca-certificates/yaziver-ca.crt && sudo update-ca-certificates");
        Ok(())
    }
}

/// Removes the local CA from the trust store.
pub fn untrust_ca() -> Result<()> {
    #[cfg(windows)]
    {
        run("certutil", &["-user", "-delstore", "Root", CA_NAME])
    }
    #[cfg(target_os = "macos")]
    {
        let keychain = dirs::home_dir()
            .context("home directory not found")?
            .join("Library/Keychains/login.keychain-db");
        run(
            "security",
            &[
                "delete-certificate",
                "-c",
                CA_NAME,
                &keychain.to_string_lossy(),
            ],
        )
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for db in linux_nss_dbs()? {
            let d = format!("sql:{}", db.display());
            let _ = run("certutil", &["-d", &d, "-D", "-n", CA_NAME]);
        }
        Ok(())
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn which(cmd: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|p| p.join(cmd))
            .find(|p| p.is_file())
    })
}

/// NSS databases of Chrome (~/.pki/nssdb) and Firefox profiles.
#[cfg(all(unix, not(target_os = "macos")))]
fn linux_nss_dbs() -> Result<Vec<PathBuf>> {
    let home = dirs::home_dir().context("home directory not found")?;
    let mut dbs = Vec::new();
    let chrome = home.join(".pki/nssdb");
    if chrome.join("cert9.db").exists() {
        dbs.push(chrome);
    } else if which("certutil").is_some() {
        fs::create_dir_all(&chrome)?;
        let d = format!("sql:{}", chrome.display());
        if run("certutil", &["-d", &d, "-N", "--empty-password"]).is_ok() {
            dbs.push(chrome);
        }
    }
    for base in [".mozilla/firefox", "snap/firefox/common/.mozilla/firefox"] {
        if let Ok(entries) = fs::read_dir(home.join(base)) {
            for e in entries.flatten() {
                if e.path().join("cert9.db").exists() {
                    dbs.push(e.path());
                }
            }
        }
    }
    Ok(dbs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::client::danger::ServerCertVerifier;
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use std::sync::Arc;

    #[allow(deprecated)]
    fn verify(
        ca_pem: &Path,
        leaf_pem: &Path,
        host: &str,
    ) -> std::result::Result<(), rustls::Error> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut roots = rustls::RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_file(ca_pem).unwrap())
            .unwrap();
        let verifier =
            rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
                .build()
                .unwrap();
        let leaf = CertificateDer::from_pem_file(leaf_pem).unwrap();
        verifier
            .verify_server_cert(
                &leaf,
                &[],
                &ServerName::try_from(host.to_string()).unwrap(),
                &[],
                UnixTime::now(),
            )
            .map(|_| ())
    }

    #[test]
    fn generate_verify_and_renew_with_same_ca() {
        let dir = tempfile::tempdir().unwrap();
        let paths = CertPaths::new(dir.path());
        assert_eq!(ensure(&paths).unwrap(), Outcome::CaCreated);
        assert_eq!(ensure(&paths).unwrap(), Outcome::Unchanged);

        // Keep the first CA to stand in for the one added to the trust store.
        let trusted_ca = dir.path().join("trusted.crt");
        fs::copy(&paths.ca_cert, &trusted_ca).unwrap();
        verify(&trusted_ca, &paths.leaf_cert, "localhost").unwrap();
        verify(&trusted_ca, &paths.leaf_cert, "127.0.0.1").unwrap();
        assert!(verify(&trusted_ca, &paths.leaf_cert, "mesutkurt.net").is_err());

        // Pretend it is about to expire -> must renew and still verify against the old CA.
        let first_leaf = fs::read_to_string(&paths.leaf_cert).unwrap();
        let soon = OffsetDateTime::now_utc() + Duration::days(10);
        fs::write(
            &paths.meta,
            serde_json::to_string(&Meta {
                not_after: soon.unix_timestamp(),
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(ensure(&paths).unwrap(), Outcome::LeafRenewed);
        assert_ne!(first_leaf, fs::read_to_string(&paths.leaf_cert).unwrap());
        verify(&trusted_ca, &paths.leaf_cert, "localhost").unwrap();
        assert!(leaf_expiry(&paths).unwrap() > OffsetDateTime::now_utc() + Duration::days(800));
    }

    #[test]
    fn interrupted_renewal_is_repaired_on_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let paths = CertPaths::new(dir.path());
        ensure(&paths).unwrap();
        // As if a renewal stopped after writing the new key: record gone, cert stale.
        fs::remove_file(&paths.meta).unwrap();
        fs::write(&paths.leaf_key, "garbage").unwrap();
        assert_eq!(ensure(&paths).unwrap(), Outcome::LeafRenewed);
        verify(&paths.ca_cert, &paths.leaf_cert, "localhost").unwrap();
        // A missing CA is recreated (and reported, since it must be trusted again).
        fs::remove_file(&paths.ca_key).unwrap();
        assert_eq!(ensure(&paths).unwrap(), Outcome::CaCreated);
        // A corrupt CA key is an error, not a panic.
        fs::write(&paths.ca_key, "not a key").unwrap();
        assert!(ensure(&paths).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn private_keys_are_readable_only_by_the_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let paths = CertPaths::new(dir.path());
        ensure(&paths).unwrap();
        for key in [&paths.ca_key, &paths.leaf_key] {
            assert_eq!(
                fs::metadata(key).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn name_constraints_block_other_hosts() {
        // Even with a stolen CA key, a certificate for another domain must be useless.
        let dir = tempfile::tempdir().unwrap();
        let paths = CertPaths::new(dir.path());
        ensure(&paths).unwrap();
        let ca_key = KeyPair::from_pem(&fs::read_to_string(&paths.ca_key).unwrap()).unwrap();
        let ca = ca_params().unwrap().self_signed(&ca_key).unwrap();
        let mut p = CertificateParams::new(vec!["bank.example".to_string()]).unwrap();
        p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let key = KeyPair::generate().unwrap();
        let evil = p.signed_by(&key, &ca, &ca_key).unwrap();
        let evil_path = dir.path().join("evil.crt");
        fs::write(&evil_path, evil.pem()).unwrap();
        assert!(verify(&paths.ca_cert, &evil_path, "bank.example").is_err());
    }
}
