//! Linux and macOS: CUPS command line tools (lpstat, lp).
//! Commands are run with an argument list, without a shell.

use super::run_with_timeout;
use crate::config::PdfConfig;
use anyhow::{bail, Context, Result};
use std::io::Write;
use std::process::{Command, Output};
use std::time::Duration;

/// lpstat answers in milliseconds; this only catches a hung CUPS.
const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
/// lp returns once CUPS has the job (not when it has printed).
const SUBMIT_TIMEOUT: Duration = Duration::from_secs(120);

fn cmd(program: &str) -> Command {
    let mut c = Command::new(program);
    // Disable localization, since we parse the output.
    c.env("LC_ALL", "C").env("LANG", "C");
    c
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim().to_string()
}

/// Runs a CUPS tool. A timeout is reported as such, anything else with a hint.
fn run(c: &mut Command, input: Option<Vec<u8>>, limit: Duration) -> Result<Output> {
    let name = c.get_program().to_string_lossy().into_owned();
    run_with_timeout(c, input, limit).map_err(|e| {
        if e.is::<super::TimedOut>() {
            e
        } else {
            e.context(format!(
                "{name} could not be run (is CUPS installed and running?)"
            ))
        }
    })
}

fn lpstat(arg: &str) -> Result<Output> {
    run(cmd("lpstat").arg(arg), None, QUERY_TIMEOUT)
}

pub fn list_printers() -> Result<Vec<String>> {
    let out = lpstat("-e")?;
    if !out.status.success() {
        let err = lossy(&out.stderr);
        if err.contains("No destinations") {
            return Ok(Vec::new());
        }
        bail!("lpstat failed: {err}");
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect())
}

pub fn default_printer() -> Result<Option<String>> {
    let out = lpstat("-d")?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.lines().find_map(|l| {
        l.strip_prefix("system default destination:")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(String::from)
    }))
}

pub fn print_raw(printer: &str, data: &[u8], copies: u32, title: &str) -> Result<Option<String>> {
    let mut c = cmd("lp");
    c.args([
        "-d",
        printer,
        "-n",
        &copies.to_string(),
        "-t",
        title,
        "-o",
        "raw",
    ]);
    let out = run(&mut c, Some(data.to_vec()), SUBMIT_TIMEOUT)?;
    if !out.status.success() {
        bail!("lp failed: {}", lossy(&out.stderr));
    }
    Ok(parse_job_id(&String::from_utf8_lossy(&out.stdout)))
}

pub fn print_pdf(
    printer: &str,
    pdf: &[u8],
    copies: u32,
    title: &str,
    options: &[(String, String)],
    _cfg: &PdfConfig,
) -> Result<Option<String>> {
    let mut file = tempfile::Builder::new()
        .prefix("yaziver-")
        .suffix(".pdf")
        .tempfile()
        .context("could not create a temporary file")?;
    file.write_all(pdf)
        .and_then(|_| file.flush())
        .context("could not write the temporary PDF (is the disk full?)")?;

    let mut c = cmd("lp");
    c.args(["-d", printer, "-n", &copies.to_string(), "-t", title]);
    for (k, v) in options {
        c.arg("-o").arg(format!("{k}={v}"));
    }
    c.arg(file.path());
    let out = run(&mut c, None, SUBMIT_TIMEOUT)?;
    if !out.status.success() {
        bail!("lp failed: {}", lossy(&out.stderr));
    }
    // lp has handed the file to CUPS, so the temporary file can be deleted now.
    Ok(parse_job_id(&String::from_utf8_lossy(&out.stdout)))
}

/// "request id is HP-42 (1 file(s))" -> "HP-42"
fn parse_job_id(out: &str) -> Option<String> {
    let rest = out.split("request id is ").nth(1)?;
    rest.split_whitespace().next().map(String::from)
}

#[cfg(test)]
mod tests {
    #[test]
    fn job_id() {
        assert_eq!(
            super::parse_job_id("request id is Zebra_ZD420-17 (1 file(s))\n").as_deref(),
            Some("Zebra_ZD420-17")
        );
        assert_eq!(super::parse_job_id(""), None);
    }
}
