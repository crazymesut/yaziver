//! Updates.
//!
//! - **Check**: asks the GitHub API which release is the latest. Done once a day when
//!   `check_updates = true`, or when the user clicks "Check now". Sends nothing but the request.
//! - **Install**: only when the user clicks "Update" on the management page. Downloads the
//!   package for this platform and the release's `SHA256SUMS.txt` over HTTPS, checks the
//!   checksum, unpacks it, checks that the new program runs and reports the expected version,
//!   then swaps it in. The previous files are kept (`*.yaziver-old-*`) until the next start,
//!   so a failed swap is rolled back. Then YaziVer restarts.
//!
//! Homebrew installs are left to `brew upgrade`. Network access uses the system's curl.

use crate::config::Config;
use crate::sites::user;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/crazymesut/yaziver/releases/latest";
const DOWNLOADS: &str = "https://github.com/crazymesut/yaziver/releases/download";
const RELEASE_PAGE: &str = "https://github.com/crazymesut/yaziver/releases";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Set for the process started after an update.
const RESTARTED_ENV: &str = "YAZIVER_UPDATED";
/// Previous files are renamed to `<name>.yaziver-old-<time>` and removed on the next start.
const OLD: &str = ".yaziver-old-";
/// Downloads are unpacked in `.yaziver-update-*` next to the install, on the same disk.
const STAGING: &str = ".yaziver-update-";
const MAX_DOWNLOAD_BYTES: &str = "209715200";
/// Public half of the release signing key (Ed25519, base64). The release workflow signs
/// `SHA256SUMS.txt` with the private half, kept as a secret of the `release` environment
/// on GitHub; an update is installed only if that signature verifies with this key.
const UPDATE_KEY: &str = "zqqCBXN52NsiBnZKLG275i8PSXvDfIeHM7+0bsug6fk=";

struct State {
    latest: Option<String>,
    checked_at: Option<u64>,
    error: Option<String>,
}

static STATE: Mutex<State> = Mutex::new(State {
    latest: None,
    checked_at: None,
    error: None,
});
static INSTALLING: AtomicBool = AtomicBool::new(false);
static RESTARTED: AtomicBool = AtomicBool::new(false);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Call first thing in `main`, before other threads start.
pub fn take_restart_flag() {
    if std::env::var_os(RESTARTED_ENV).is_some() {
        RESTARTED.store(true, Ordering::SeqCst);
        // Not passed on to the print commands this process starts.
        std::env::remove_var(RESTARTED_ENV);
    }
}

/// True in the process that was started by an update.
pub fn restarted() -> bool {
    RESTARTED.load(Ordering::SeqCst)
}

// ---- checking ------------------------------------------------------------------------------

fn curl() -> Command {
    let mut c = Command::new("curl");
    c.args([
        "-fsSL",
        "-A",
        concat!("YaziVer/", env!("CARGO_PKG_VERSION")),
    ]);
    // HTTPS only, also after redirects (GitHub redirects downloads to its CDN).
    // Tests serve packages from a local http:// server.
    #[cfg(not(test))]
    c.args(["--proto", "=https", "--proto-redir", "=https"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Asks GitHub for the latest version and remembers the answer for the management page.
/// Returns the version if it is newer than this one.
pub fn check_now() -> Result<Option<String>> {
    let result = fetch_latest();
    let mut s = state();
    s.checked_at = Some(now_ms());
    match result {
        Ok(v) => {
            s.error = None;
            s.latest = Some(v.clone());
            Ok(is_newer(&v, CURRENT).then_some(v))
        }
        Err(e) => {
            s.error = Some(format!("{e:#}"));
            Err(e)
        }
    }
}

fn fetch_latest() -> Result<String> {
    let out = curl()
        .args(["--max-time", "15", LATEST])
        .output()
        .context("curl could not be run")?;
    anyhow::ensure!(
        out.status.success(),
        "GitHub could not be reached ({})",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    latest_tag(&out.stdout).context("unexpected answer from GitHub")
}

/// Checks once a day while `check_updates` is on (the config is re-read every time).
pub fn spawn_periodic(path: PathBuf, notify: impl Fn(String) + Send + 'static) {
    std::thread::spawn(move || loop {
        if Config::load(&path).is_ok_and(|c| c.check_updates) {
            match check_now() {
                Ok(Some(v)) => notify(v),
                Ok(None) => {}
                Err(e) => tracing::info!("update check: {e:#}"),
            }
        }
        std::thread::sleep(Duration::from_secs(24 * 3600));
    });
}

fn parse(v: &str) -> Option<[u64; 3]> {
    let mut parts = v.split('.').map(|p| p.parse::<u64>().ok());
    let v = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(v)
}

fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parse(candidate), parse(current)), (Some(a), Some(b)) if a > b)
}

/// The version of the release's tag, only if it is exactly `MAJOR.MINOR.PATCH`: it becomes
/// part of a download URL, so nothing else may pass.
fn latest_tag(body: &[u8]) -> Option<String> {
    let json: Value = serde_json::from_slice(body).ok()?;
    let tag = json.get("tag_name")?.as_str()?;
    let version = tag.strip_prefix('v')?;
    let [a, b, c] = parse(version)?;
    let canonical = format!("{a}.{b}.{c}");
    (canonical == version).then_some(canonical)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

// ---- where and how this copy is installed ---------------------------------------------------

#[derive(Debug, PartialEq)]
pub enum Install {
    /// `…/YaziVer.app` (macOS): the whole bundle is replaced.
    MacApp(PathBuf),
    /// The folder of `yaziver.exe` (Windows): the files of the package are replaced.
    WindowsDir(PathBuf),
    /// The `yaziver` binary (Linux x64): only the binary is replaced.
    LinuxBinary(PathBuf),
    /// Installed with Homebrew: `brew upgrade --cask yaziver`.
    Homebrew,
    /// Cannot update itself; the reason is a key of the page's texts (`u_<reason>`).
    Unsupported(&'static str),
}

fn kind_for(os: &str, arch: &str, exe: &Path, homebrew: bool) -> Install {
    match os {
        "macos" => {
            let macos_dir = exe.parent();
            let bundle = macos_dir.and_then(Path::parent).and_then(Path::parent);
            match (macos_dir, bundle) {
                (Some(d), Some(b))
                    if d.ends_with("Contents/MacOS")
                        && b.extension().is_some_and(|e| e == "app") =>
                {
                    // The cask owns the installed app: Homebrew has to update it.
                    if homebrew {
                        Install::Homebrew
                    } else {
                        Install::MacApp(b.to_path_buf())
                    }
                }
                _ => Install::Unsupported("not_app"),
            }
        }
        "windows" if matches!(arch, "x86_64" | "aarch64") => match exe.parent() {
            Some(d) => Install::WindowsDir(d.to_path_buf()),
            None => Install::Unsupported("not_app"),
        },
        "linux" if arch == "x86_64" => Install::LinuxBinary(exe.to_path_buf()),
        _ => Install::Unsupported("platform"),
    }
}

fn asset_for(kind: &Install) -> Option<&'static str> {
    match kind {
        Install::MacApp(_) => Some("YaziVer-macos.zip"),
        Install::WindowsDir(_) => Some("YaziVer-windows-x64.zip"),
        Install::LinuxBinary(_) => Some("YaziVer-linux-x64.tar.gz"),
        _ => None,
    }
}

fn homebrew_installed() -> bool {
    cfg!(target_os = "macos")
        && [
            "/opt/homebrew/Caskroom/yaziver",
            "/usr/local/Caskroom/yaziver",
        ]
        .iter()
        .any(|p| Path::new(p).exists())
}

/// How this copy can be updated. `config` is the config file in use: if it lives inside
/// the app bundle, replacing the bundle would lose it.
pub fn install_kind(config: &Path) -> Install {
    let Ok(exe) = std::env::current_exe() else {
        return Install::Unsupported("not_app");
    };
    let exe = exe.canonicalize().unwrap_or(exe);
    let kind = kind_for(
        std::env::consts::OS,
        std::env::consts::ARCH,
        &exe,
        homebrew_installed(),
    );
    match &kind {
        Install::MacApp(bundle) if config.starts_with(bundle) => {
            Install::Unsupported("config_inside")
        }
        _ => kind,
    }
}

/// What the management page shows.
pub fn status(config: &Path) -> Value {
    let s = state();
    let (method, note) = match install_kind(config) {
        Install::MacApp(_) | Install::WindowsDir(_) | Install::LinuxBinary(_) => ("app", None),
        Install::Homebrew => ("homebrew", None),
        Install::Unsupported(why) => ("manual", Some(why)),
    };
    json!({
        "current": CURRENT,
        "latest": s.latest,
        "newer": s.latest.as_deref().is_some_and(|v| is_newer(v, CURRENT)),
        "checkedAt": s.checked_at,
        "error": s.error,
        "method": method,
        "note": note,
        "installing": INSTALLING.load(Ordering::SeqCst),
        "restarted": restarted(),
        "page": match &s.latest {
            Some(v) => format!("{RELEASE_PAGE}/tag/v{v}"),
            None => format!("{RELEASE_PAGE}/latest"),
        },
    })
}

// ---- installing ----------------------------------------------------------------------------

/// Installs the newer version found by the last check. Returns the program to start.
pub fn install(config: &Path) -> Result<PathBuf> {
    let version = state()
        .latest
        .clone()
        .filter(|v| is_newer(v, CURRENT))
        .ok_or_else(|| user("update_none", "", "No newer version is known; check first"))?;
    if INSTALLING.swap(true, Ordering::SeqCst) {
        return Err(user(
            "update_busy",
            "",
            "An update is already being installed",
        ));
    }
    let result = install_from(DOWNLOADS, &version, &install_kind(config), &release_key());
    match &result {
        Ok(_) => tracing::info!("v{version} installed"),
        Err(e) => {
            tracing::warn!("update to v{version} failed: {e:#}");
            INSTALLING.store(false, Ordering::SeqCst);
        }
    }
    result
}

fn release_key() -> [u8; 32] {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(UPDATE_KEY)
        .ok()
        .and_then(|k| k.try_into().ok())
        .expect("UPDATE_KEY is 32 bytes of base64")
}

/// Checks that `sums` (the bytes of `SHA256SUMS.txt`) carry the release signature
/// (`SHA256SUMS.txt.sig`: base64 of a 64-byte Ed25519 signature).
fn verify_sums(sums: &[u8], sig: &str, key: &[u8; 32]) -> Result<(), String> {
    use base64::Engine;
    use ed25519_dalek::{Signature, VerifyingKey};
    let key = VerifyingKey::from_bytes(key).map_err(|e| format!("bad key: {e}"))?;
    let sig = base64::engine::general_purpose::STANDARD
        .decode(sig.trim())
        .map_err(|e| format!("the signature is not base64: {e}"))?;
    let sig = Signature::from_slice(&sig).map_err(|e| format!("not a signature: {e}"))?;
    key.verify_strict(sums, &sig)
        .map_err(|_| "the checksums are not signed with the release key".to_string())
}

fn install_from(base: &str, version: &str, kind: &Install, key: &[u8; 32]) -> Result<PathBuf> {
    let (dir, asset) = match (kind, asset_for(kind)) {
        (Install::Homebrew, _) => {
            return Err(user(
                "update_homebrew",
                "",
                "Installed with Homebrew: run brew upgrade --cask yaziver",
            ))
        }
        (Install::MacApp(p) | Install::LinuxBinary(p), Some(a)) => (p.parent(), a),
        (Install::WindowsDir(d), Some(a)) => (Some(d.as_path()), a),
        (_, _) => {
            return Err(user(
                "update_unsupported",
                "",
                "This installation cannot update itself",
            ))
        }
    };
    let dir = dir.context("the install folder is unknown")?;
    let no_access = |e: std::io::Error| {
        user(
            "update_permission",
            dir.display(),
            format!("{} is not writable: {e}", dir.display()),
        )
    };
    let staging = tempfile::Builder::new()
        .prefix(STAGING)
        .tempdir_in(dir)
        .map_err(no_access)?;
    let url = |name: &str| format!("{base}/v{version}/{name}");

    let sums = staging.path().join("SHA256SUMS.txt");
    download(&url("SHA256SUMS.txt"), &sums)?;
    // The checksums must be signed with the release key before anything else is trusted.
    let signature = staging.path().join("SHA256SUMS.txt.sig");
    download(&url("SHA256SUMS.txt.sig"), &signature).map_err(|_| {
        user(
            "update_signature",
            version,
            "the release has no SHA256SUMS.txt.sig",
        )
    })?;
    verify_sums(
        &std::fs::read(&sums)?,
        &std::fs::read_to_string(&signature).unwrap_or_default(),
        key,
    )
    .map_err(|why| user("update_signature", version, why))?;
    let package = staging.path().join(asset);
    download(&url(asset), &package)?;
    let expected = expected_sum(&std::fs::read_to_string(&sums).unwrap_or_default(), asset)
        .ok_or_else(|| {
            user(
                "update_checksum",
                asset,
                "the release has no checksum for it",
            )
        })?;
    if sha256_file(&package)? != expected {
        return Err(user(
            "update_checksum",
            asset,
            "the download does not match the release checksum",
        ));
    }

    let unpacked = staging.path().join("new");
    std::fs::create_dir(&unpacked)?;
    unpack(kind, &package, &unpacked, version)?;
    let invalid = |why: String| user("update_invalid", version, why);

    match kind {
        Install::MacApp(bundle) => {
            let new = unpacked.join("YaziVer.app");
            check_version(&new.join("Contents/MacOS/yaziver"), version).map_err(invalid)?;
            swap(bundle, &new).map_err(no_access)?;
            Ok(bundle.join("Contents/MacOS/yaziver"))
        }
        Install::WindowsDir(dir) => {
            let new = unpacked.join("YaziVer");
            check_version(&new.join("yaziver-cli.exe"), version).map_err(invalid)?;
            replace_files(dir, &new).map_err(no_access)?;
            let exe = std::env::current_exe()?;
            Ok(dir.join(exe.file_name().context("no program name")?))
        }
        Install::LinuxBinary(exe) => {
            let new = unpacked.join("YaziVer/yaziver");
            check_version(&new, version).map_err(invalid)?;
            swap(exe, &new).map_err(no_access)?;
            Ok(exe.clone())
        }
        Install::Homebrew | Install::Unsupported(_) => unreachable!("handled above"),
    }
}

fn download(url: &str, to: &Path) -> Result<()> {
    let out = curl()
        .args(["--max-time", "900", "--retry", "2"])
        .args(["--max-filesize", MAX_DOWNLOAD_BYTES, "-o"])
        .arg(to)
        .arg(url)
        .output()
        .context("curl could not be run")?;
    if out.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(user("update_download", &why, format!("{url}: {why}")))
}

/// The checksum listed for `name` in a `sha256sum` file.
fn expected_sum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let (hash, file) = (parts.next()?, parts.next()?);
        let ok = file.trim_start_matches('*') == name
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit());
        ok.then(|| hash.to_ascii_lowercase())
    })
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn unpack(kind: &Install, package: &Path, into: &Path, version: &str) -> Result<()> {
    let mut c = match kind {
        Install::MacApp(_) => {
            // ditto keeps the bundle's permissions and signature intact.
            let mut c = Command::new("ditto");
            c.args(["-x", "-k"]).arg(package).arg(into);
            c
        }
        // Windows 10+ ships bsdtar, which also reads zip files.
        Install::WindowsDir(_) => {
            let mut c = Command::new("tar");
            c.arg("-xf").arg(package).arg("-C").arg(into);
            c
        }
        _ => {
            let mut c = Command::new("tar");
            c.arg("-xzf").arg(package).arg("-C").arg(into);
            c
        }
    };
    let out = crate::printing::run_with_timeout(&mut c, None, Duration::from_secs(120))
        .map_err(|e| user("update_invalid", version, format!("{e:#}")))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(user(
            "update_invalid",
            version,
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
    }
}

/// The new program must run and say exactly which version it is.
fn check_version(exe: &Path, version: &str) -> Result<(), String> {
    let mut c = Command::new(exe);
    c.arg("--version").stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = crate::printing::run_with_timeout(&mut c, None, Duration::from_secs(30))
        .map_err(|e| format!("{} does not run: {e:#}", exe.display()))?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() && said == format!("yaziver {version}") {
        Ok(())
    } else {
        Err(format!("{} says {said:?}", exe.display()))
    }
}

fn old_name(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!("{OLD}{}", now_ms()));
    PathBuf::from(name)
}

/// Puts `new` in place of `target` (a file or a folder). The old one stays next to it
/// until the next start; if the second rename fails, the first is undone.
fn swap(target: &Path, new: &Path) -> std::io::Result<()> {
    let old = old_name(target);
    std::fs::rename(target, &old)?;
    if let Err(e) = std::fs::rename(new, target) {
        let _ = std::fs::rename(&old, target);
        return Err(e);
    }
    Ok(())
}

/// Windows: replaces every file of the package in `dir`. A running program can be renamed
/// but not overwritten, so each old file is renamed first. Files that are not in the
/// package (config.toml, certs, history) are not touched. All or nothing.
fn replace_files(dir: &Path, new_dir: &Path) -> std::io::Result<()> {
    replace_files_with(dir, new_dir, |from, to| std::fs::rename(from, to))
}

fn replace_files_with(
    dir: &Path,
    new_dir: &Path,
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(new_dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            files.push(entry.path());
        }
    }
    files.sort();
    let mut replaced: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut added: Vec<PathBuf> = Vec::new();
    let mut result = Ok(());
    for file in &files {
        let Some(name) = file.file_name() else {
            continue;
        };
        let target = dir.join(name);
        let mut step = || {
            if target.exists() {
                let old = old_name(&target);
                rename(&target, &old)?;
                replaced.push((target.clone(), old));
            } else {
                added.push(target.clone());
            }
            rename(file, &target)
        };
        if let Err(e) = step() {
            result = Err(e);
            break;
        }
    }
    if result.is_err() {
        for t in &added {
            let _ = std::fs::remove_file(t);
        }
        for (target, old) in replaced.iter().rev() {
            let _ = std::fs::remove_file(target);
            let _ = std::fs::rename(old, target);
        }
    }
    result
}

/// Removes what an earlier update left behind: the previous version and unfinished
/// downloads. Only names this module creates are touched.
pub fn cleanup_leftovers(config: &Path) {
    let dir = match install_kind(config) {
        Install::MacApp(p) | Install::LinuxBinary(p) => p.parent().map(Path::to_path_buf),
        Install::WindowsDir(d) => Some(d),
        _ => None,
    };
    if let Some(dir) = dir {
        cleanup_in(&dir);
    }
}

fn cleanup_in(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.contains(OLD) || name.starts_with(STAGING)) {
            continue;
        }
        let path = entry.path();
        // A program that is still running (Windows) cannot be removed yet: next time.
        let _ = if path.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
    }
}

/// Waits until the previous process has let go of the ports (after an update restart).
pub async fn wait_for_ports(addrs: &[SocketAddr]) {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    for addr in addrs {
        while std::net::TcpListener::bind(addr).is_err() && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

/// Starts the new version with the same arguments and ends this process.
pub fn restart(exe: &Path) -> Result<()> {
    let mut c = Command::new(exe);
    c.args(std::env::args_os().skip(1))
        .env(RESTARTED_ENV, "1")
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c.spawn()
        .with_context(|| format!("{} could not be started", exe.display()))?;
    tracing::info!("restarting as the new version");
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_tags() {
        let tag = |t: &str| format!(r#"{{"tag_name":"{t}"}}"#).into_bytes();
        assert_eq!(latest_tag(&tag("v0.10.0")).as_deref(), Some("0.10.0"));
        for bad in [
            "0.10.0",
            "v1.2",
            "v1.2.3.4",
            "v01.2.3",
            "v1.2.3-rc1",
            "v1.2.3/../x",
            "nightly",
        ] {
            assert_eq!(latest_tag(&tag(bad)), None, "{bad}");
        }
        assert_eq!(latest_tag(b"rate limited"), None);
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("x", "0.2.0"));
    }

    #[test]
    fn install_kinds() {
        let p = Path::new;
        assert_eq!(
            kind_for(
                "macos",
                "aarch64",
                p("/Applications/YaziVer.app/Contents/MacOS/yaziver"),
                false
            ),
            Install::MacApp(p("/Applications/YaziVer.app").into())
        );
        assert_eq!(
            kind_for(
                "macos",
                "x86_64",
                p("/Applications/YaziVer.app/Contents/MacOS/yaziver"),
                true
            ),
            Install::Homebrew
        );
        assert_eq!(
            kind_for(
                "macos",
                "aarch64",
                p("/Users/me/src/target/release/yaziver"),
                false
            ),
            Install::Unsupported("not_app")
        );
        // A copy run from elsewhere is not the cask's app, even if the cask is installed.
        assert_eq!(
            kind_for(
                "macos",
                "aarch64",
                p("/Users/me/src/target/release/yaziver"),
                true
            ),
            Install::Unsupported("not_app")
        );
        assert_eq!(
            kind_for("windows", "x86_64", p("C:/YaziVer/yaziver.exe"), false),
            Install::WindowsDir(p("C:/YaziVer").into())
        );
        assert_eq!(
            kind_for("linux", "x86_64", p("/opt/yaziver/yaziver"), false),
            Install::LinuxBinary(p("/opt/yaziver/yaziver").into())
        );
        assert_eq!(
            kind_for("linux", "aarch64", p("/opt/yaziver/yaziver"), false),
            Install::Unsupported("platform")
        );
        assert_eq!(
            kind_for("freebsd", "x86_64", p("/usr/local/bin/yaziver"), false),
            Install::Unsupported("platform")
        );
    }

    #[test]
    fn checksum_file() {
        let h = "a".repeat(64);
        let sums = format!(
            "{h}  YaziVer-macos.zip\n{}  YaziVer-linux-x64.tar.gz\n",
            "B".repeat(64)
        );
        assert_eq!(expected_sum(&sums, "YaziVer-macos.zip"), Some(h.clone()));
        assert_eq!(
            expected_sum(&sums, "YaziVer-linux-x64.tar.gz"),
            Some("b".repeat(64))
        );
        assert_eq!(
            expected_sum(&format!("{h} *YaziVer-macos.zip"), "YaziVer-macos.zip"),
            Some(h)
        );
        assert_eq!(expected_sum(&sums, "YaziVer-windows-x64.zip"), None);
        assert_eq!(
            expected_sum("xyz  YaziVer-macos.zip", "YaziVer-macos.zip"),
            None
        );
        assert_eq!(expected_sum("", "YaziVer-macos.zip"), None);
    }

    #[test]
    fn windows_style_replacement_keeps_other_files_and_cleans_up() {
        let d = tempfile::tempdir().unwrap();
        let (install, new) = (d.path().join("YaziVer"), d.path().join("new"));
        std::fs::create_dir_all(&install).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        for (name, text) in [
            ("yaziver.exe", "old exe"),
            ("README.md", "old"),
            ("config.toml", "mine"),
        ] {
            std::fs::write(install.join(name), text).unwrap();
        }
        for (name, text) in [
            ("yaziver.exe", "new exe"),
            ("README.md", "new"),
            ("LICENSE", "new"),
        ] {
            std::fs::write(new.join(name), text).unwrap();
        }
        replace_files(&install, &new).unwrap();
        let read = |n: &str| std::fs::read_to_string(install.join(n)).unwrap();
        assert_eq!(read("yaziver.exe"), "new exe");
        assert_eq!(read("LICENSE"), "new");
        assert_eq!(
            read("config.toml"),
            "mine",
            "files not in the package are left alone"
        );
        let leftovers = |dir: &Path| {
            std::fs::read_dir(dir)
                .unwrap()
                .filter(|e| {
                    e.as_ref()
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .contains(OLD)
                })
                .count()
        };
        assert_eq!(
            leftovers(&install),
            2,
            "old yaziver.exe and README.md are kept for now"
        );
        cleanup_in(&install);
        assert_eq!(leftovers(&install), 0);
        assert_eq!(read("config.toml"), "mine");
    }

    #[test]
    fn failed_replacement_is_rolled_back() {
        let d = tempfile::tempdir().unwrap();
        let (install, new) = (d.path().join("YaziVer"), d.path().join("new"));
        std::fs::create_dir_all(&install).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(install.join("a.exe"), "old a").unwrap();
        std::fs::write(install.join("config.toml"), "mine").unwrap();
        for f in ["a.exe", "b.dll", "c.exe"] {
            std::fs::write(new.join(f), format!("new {f}")).unwrap();
        }
        // a.exe is replaced and b.dll added, then putting c.exe in place fails.
        let mut calls = 0;
        let r = replace_files_with(&install, &new, |from, to| {
            calls += 1;
            if to.ends_with("c.exe") {
                return Err(std::io::Error::other("locked"));
            }
            std::fs::rename(from, to)
        });
        assert!(r.is_err());
        assert_eq!(calls, 4);
        let mut names: Vec<_> = std::fs::read_dir(&install)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["a.exe", "config.toml"]);
        assert_eq!(
            std::fs::read_to_string(install.join("a.exe")).unwrap(),
            "old a"
        );
        assert_eq!(
            std::fs::read_to_string(install.join("config.toml")).unwrap(),
            "mine"
        );
    }

    /// Serves files over plain HTTP for the download tests.
    #[cfg(unix)]
    fn serve(files: Vec<(String, Vec<u8>)>) -> String {
        use std::io::Write;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                match files
                    .iter()
                    .find(|(name, _)| path.ends_with(&format!("/{name}")))
                {
                    Some((_, body)) => {
                        let _ = write!(
                            s,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = s.write_all(body);
                    }
                    None => {
                        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                }
            }
        });
        format!("http://{addr}/download")
    }

    /// A stand-in program that answers `--version` like yaziver does.
    #[cfg(unix)]
    fn fake_program(path: &Path, version: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("#!/bin/sh\necho 'yaziver {version}'\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    fn run(cmd: &mut Command) {
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// Builds the package for this platform from `src` (which holds YaziVer.app or YaziVer/).
    #[cfg(unix)]
    fn package(kind: &Install, src: &Path, out: &Path) {
        match kind {
            Install::MacApp(_) => run(Command::new("ditto")
                .args(["-c", "-k", "--keepParent"])
                .arg(src.join("YaziVer.app"))
                .arg(out)),
            _ => run(Command::new("tar")
                .arg("-czf")
                .arg(out)
                .arg("-C")
                .arg(src)
                .arg("YaziVer")),
        }
    }

    /// An installed copy of version 0.0.1 and a package of 9.9.9, in a temporary folder.
    #[cfg(unix)]
    fn setup(dir: &Path, package_version: &str) -> (Install, Vec<u8>, PathBuf) {
        let src = dir.join("src");
        let (kind, installed_exe, new_exe) = if cfg!(target_os = "macos") {
            let bundle = dir.join("Applications/YaziVer.app");
            (
                Install::MacApp(bundle.clone()),
                bundle.join("Contents/MacOS/yaziver"),
                src.join("YaziVer.app/Contents/MacOS/yaziver"),
            )
        } else {
            let exe = dir.join("opt/yaziver");
            (
                Install::LinuxBinary(exe.clone()),
                exe,
                src.join("YaziVer/yaziver"),
            )
        };
        fake_program(&installed_exe, "0.0.1");
        fake_program(&new_exe, package_version);
        let pkg = dir.join("pkg");
        package(&kind, &src, &pkg);
        (kind, std::fs::read(pkg).unwrap(), installed_exe)
    }

    #[cfg(unix)]
    fn says(exe: &Path) -> String {
        String::from_utf8(Command::new(exe).arg("--version").output().unwrap().stdout)
            .unwrap()
            .trim()
            .to_string()
    }

    /// Key pair for the tests (the real private key is never in the repository).
    fn test_signer() -> ed25519_dalek::SigningKey {
        ed25519_dalek::SigningKey::from_bytes(&[7u8; 32])
    }

    fn test_key() -> [u8; 32] {
        test_signer().verifying_key().to_bytes()
    }

    fn sign(data: &[u8], signer: &ed25519_dalek::SigningKey) -> Vec<u8> {
        use base64::Engine;
        use ed25519_dalek::Signer;
        base64::engine::general_purpose::STANDARD
            .encode(signer.sign(data).to_bytes())
            .into_bytes()
    }

    /// `SHA256SUMS.txt` and its signature, as the release workflow publishes them.
    #[cfg(unix)]
    fn signed_sums(sums: String) -> Vec<(String, Vec<u8>)> {
        let sig = sign(sums.as_bytes(), &test_signer());
        vec![
            ("SHA256SUMS.txt".into(), sums.into_bytes()),
            ("SHA256SUMS.txt.sig".into(), sig),
        ]
    }

    #[test]
    fn the_release_key_is_valid() {
        assert!(ed25519_dalek::VerifyingKey::from_bytes(&release_key()).is_ok());
        assert_ne!(release_key(), test_key());
    }

    #[test]
    fn the_release_workflow_checks_the_same_key() {
        let workflow = include_str!("../.github/workflows/build.yml");
        assert!(
            workflow.contains(&format!("UPDATE_PUBLIC_KEY: {UPDATE_KEY}")),
            "build.yml must compare the signing secret with UPDATE_KEY"
        );
    }

    #[test]
    fn checksums_must_carry_the_release_signature() {
        let sums = b"abc  YaziVer-macos.zip\n";
        let good = String::from_utf8(sign(sums, &test_signer())).unwrap();
        assert_eq!(verify_sums(sums, &good, &test_key()), Ok(()));
        assert_eq!(verify_sums(sums, &format!("{good}\n"), &test_key()), Ok(()));
        // Changed checksums, another key, the real key, garbage, nothing.
        assert!(verify_sums(b"abd  YaziVer-macos.zip\n", &good, &test_key()).is_err());
        let other = ed25519_dalek::SigningKey::from_bytes(&[8u8; 32]);
        let foreign = String::from_utf8(sign(sums, &other)).unwrap();
        assert!(verify_sums(sums, &foreign, &test_key()).is_err());
        assert!(verify_sums(sums, &good, &release_key()).is_err());
        assert!(verify_sums(sums, "not base64!", &test_key()).is_err());
        assert!(verify_sums(sums, "AAAA", &test_key()).is_err());
        assert!(verify_sums(sums, "", &test_key()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn unsigned_or_wrongly_signed_releases_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let (kind, pkg, exe) = setup(d.path(), "9.9.9");
        let asset = asset_for(&kind).unwrap();
        let sums = format!("{}  {asset}\n", hex::encode(Sha256::digest(&pkg)));
        let other = ed25519_dalek::SigningKey::from_bytes(&[8u8; 32]);
        for (what, sig) in [
            ("no signature", None),
            ("another key", Some(sign(sums.as_bytes(), &other))),
            (
                "other content",
                Some(sign(b"something else", &test_signer())),
            ),
            ("garbage", Some(b"???".to_vec())),
        ] {
            let mut files = vec![
                ("SHA256SUMS.txt".to_string(), sums.clone().into_bytes()),
                (asset.to_string(), pkg.clone()),
            ];
            if let Some(sig) = sig {
                files.push(("SHA256SUMS.txt.sig".into(), sig));
            }
            let base = serve(files);
            let e = install_from(&base, "9.9.9", &kind, &test_key()).unwrap_err();
            assert_eq!(code(e), "update_signature", "{what}");
            assert_eq!(says(&exe), "yaziver 0.0.1", "{what}: nothing changed");
        }
    }

    #[cfg(unix)]
    fn code(e: anyhow::Error) -> &'static str {
        e.downcast_ref::<crate::sites::UserError>()
            .map_or("other", |u| u.code)
    }

    #[cfg(unix)]
    #[test]
    fn install_downloads_checks_and_swaps() {
        let d = tempfile::tempdir().unwrap();
        let (kind, pkg, exe) = setup(d.path(), "9.9.9");
        let asset = asset_for(&kind).unwrap();
        let sum = hex::encode(Sha256::digest(&pkg));
        let mut files = signed_sums(format!("{sum}  {asset}\n"));
        files.push((asset.into(), pkg));
        let base = serve(files);
        let started = install_from(&base, "9.9.9", &kind, &test_key()).unwrap();
        assert_eq!(started, exe);
        assert_eq!(says(&exe), "yaziver 9.9.9");
        let dir = exe
            .ancestors()
            .find(|p| p.ends_with("Applications") || p.ends_with("opt"))
            .unwrap();
        let names = || -> Vec<String> {
            std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        };
        assert!(
            names().iter().any(|n| n.contains(OLD)),
            "the old version is kept until the next start: {:?}",
            names()
        );
        assert!(
            !names().iter().any(|n| n.starts_with(STAGING)),
            "the download folder is removed"
        );
        cleanup_in(dir);
        assert_eq!(names().len(), 1, "{:?}", names());
    }

    #[cfg(unix)]
    #[test]
    fn bad_downloads_change_nothing() {
        let d = tempfile::tempdir().unwrap();
        let (kind, pkg, exe) = setup(d.path(), "9.9.9");
        let asset = asset_for(&kind).unwrap();
        let good = hex::encode(Sha256::digest(&pkg));
        let sums = |s: &str| signed_sums(format!("{s}  {asset}\n"));
        let with = |mut files: Vec<(String, Vec<u8>)>, extra: Vec<(String, Vec<u8>)>| {
            files.extend(extra);
            files
        };

        // Wrong checksum.
        let base = serve(with(
            sums(&"0".repeat(64)),
            vec![(asset.into(), pkg.clone())],
        ));
        assert_eq!(
            code(install_from(&base, "9.9.9", &kind, &test_key()).unwrap_err()),
            "update_checksum"
        );
        // No checksum for this package.
        let base = serve(with(
            signed_sums(String::new()),
            vec![(asset.into(), pkg.clone())],
        ));
        assert_eq!(
            code(install_from(&base, "9.9.9", &kind, &test_key()).unwrap_err()),
            "update_checksum"
        );
        // Missing file.
        let base = serve(sums(&good));
        assert_eq!(
            code(install_from(&base, "9.9.9", &kind, &test_key()).unwrap_err()),
            "update_download"
        );
        // The package holds another version than the release says.
        let base = serve(with(sums(&good), vec![(asset.into(), pkg.clone())]));
        assert_eq!(
            code(install_from(&base, "9.9.8", &kind, &test_key()).unwrap_err()),
            "update_invalid"
        );
        // Not an archive at all.
        let junk = b"not an archive".to_vec();
        let base = serve(with(
            sums(&hex::encode(Sha256::digest(&junk))),
            vec![(asset.into(), junk)],
        ));
        assert_eq!(
            code(install_from(&base, "9.9.9", &kind, &test_key()).unwrap_err()),
            "update_invalid"
        );

        assert_eq!(
            says(&exe),
            "yaziver 0.0.1",
            "the installed version still runs"
        );
        let dir = exe
            .ancestors()
            .find(|p| p.ends_with("Applications") || p.ends_with("opt"))
            .unwrap();
        let names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1, "nothing left behind: {names:?}");
    }

    #[test]
    fn homebrew_and_unsupported_installs_are_refused() {
        let e = install_from(
            "http://127.0.0.1:1",
            "9.9.9",
            &Install::Homebrew,
            &test_key(),
        )
        .unwrap_err();
        assert_eq!(
            e.downcast_ref::<crate::sites::UserError>().unwrap().code,
            "update_homebrew"
        );
        let e = install_from(
            "http://127.0.0.1:1",
            "9.9.9",
            &Install::Unsupported("platform"),
            &test_key(),
        )
        .unwrap_err();
        assert_eq!(
            e.downcast_ref::<crate::sites::UserError>().unwrap().code,
            "update_unsupported"
        );
    }

    #[cfg(unix)]
    #[test]
    fn read_only_install_folder() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let (kind, _, exe) = setup(d.path(), "9.9.9");
        let dir = exe
            .ancestors()
            .find(|p| p.ends_with("Applications") || p.ends_with("opt"))
            .unwrap()
            .to_path_buf();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let r = install_from("http://127.0.0.1:1", "9.9.9", &kind, &test_key());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        if nix_is_root() {
            return; // root can write anyway
        }
        assert_eq!(code(r.unwrap_err()), "update_permission");
    }

    #[cfg(unix)]
    fn nix_is_root() -> bool {
        Command::new("id")
            .arg("-u")
            .output()
            .is_ok_and(|o| o.stdout.starts_with(b"0\n"))
    }
}
