//! Asks GitHub whether a newer release exists. Uses the system's curl, sends nothing
//! but the request itself, and can be turned off with `check_updates = false`.

const LATEST: &str = "https://api.github.com/repos/crazymesut/yaziver/releases/latest";
pub const PAGE: &str = "https://github.com/crazymesut/yaziver/releases/latest";

/// The newer version ("0.3.0"), or `None` if up to date or the check failed.
pub fn newer_version() -> Option<String> {
    let mut c = std::process::Command::new("curl");
    c.args(["-fsSL", "--max-time", "15", "-A", "YaziVer", LATEST]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = c.output().ok().filter(|o| o.status.success())?;
    pick(&out.stdout, env!("CARGO_PKG_VERSION"))
}

fn parse(v: &str) -> Option<[u64; 3]> {
    let mut parts = v.split('.').map(|p| p.parse::<u64>().ok());
    let v = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(v)
}

fn pick(body: &[u8], current: &str) -> Option<String> {
    let json: serde_json::Value = serde_json::from_slice(body).ok()?;
    let tag = json.get("tag_name")?.as_str()?;
    let version = tag.strip_prefix('v').unwrap_or(tag);
    (parse(version)? > parse(current)?).then(|| version.to_string())
}

#[cfg(test)]
mod tests {
    use super::pick;

    #[test]
    fn compares_versions() {
        let tag = |t: &str| format!(r#"{{"tag_name":"{t}"}}"#).into_bytes();
        assert_eq!(pick(&tag("v0.10.0"), "0.9.9").as_deref(), Some("0.10.0"));
        assert_eq!(pick(&tag("v0.2.0"), "0.2.0"), None);
        assert_eq!(pick(&tag("v0.1.0"), "0.2.0"), None);
        assert_eq!(pick(&tag("nightly"), "0.2.0"), None);
        assert_eq!(pick(b"rate limited", "0.2.0"), None);
    }
}
