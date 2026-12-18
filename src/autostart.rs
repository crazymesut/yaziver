//! Start at login (macOS LaunchAgent / Windows Run key).

use anyhow::{Context, Result};

#[cfg(target_os = "macos")]
fn plist_path() -> Result<std::path::PathBuf> {
    Ok(dirs::home_dir()
        .context("home directory not found")?
        .join("Library/LaunchAgents/net.mesutkurt.yaziver.agent.plist"))
}

#[cfg(target_os = "macos")]
fn plist(exe: &str) -> String {
    let exe = exe
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>net.mesutkurt.yaziver.agent</string>
  <key>ProgramArguments</key><array><string>{exe}</string><string>app</string></array>
  <key>RunAtLoad</key><true/>
  <key>ProcessType</key><string>Interactive</string>
</dict></plist>
"#
    )
}

#[cfg(target_os = "macos")]
pub fn is_enabled() -> bool {
    plist_path().map(|p| p.exists()).unwrap_or(false)
}

#[cfg(target_os = "macos")]
pub fn set(on: bool) -> Result<()> {
    let p = plist_path()?;
    if on {
        let exe = std::env::current_exe()?;
        std::fs::create_dir_all(p.parent().context("no parent directory")?)?;
        std::fs::write(&p, plist(&exe.to_string_lossy()))?;
    } else if p.exists() {
        std::fs::remove_file(&p)?;
    }
    Ok(())
}

#[cfg(windows)]
const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(windows)]
fn reg() -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new("reg");
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    c
}

#[cfg(windows)]
pub fn is_enabled() -> bool {
    reg()
        .args(["query", KEY, "/v", "YaziVer"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(windows)]
pub fn set(on: bool) -> Result<()> {
    let mut cmd = reg();
    if on {
        let exe = std::env::current_exe()?;
        let value = format!("\"{}\" app", exe.display());
        cmd.args([
            "add", KEY, "/v", "YaziVer", "/t", "REG_SZ", "/f", "/d", &value,
        ]);
    } else {
        cmd.args(["delete", KEY, "/v", "YaziVer", "/f"]);
    }
    let o = cmd.output().context("could not run reg")?;
    anyhow::ensure!(o.status.success(), "could not configure start at login");
    Ok(())
}
