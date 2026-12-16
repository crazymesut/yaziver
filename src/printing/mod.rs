//! Printing: system printers (CUPS / Windows spooler) and network printers (raw TCP).

#[cfg(unix)]
mod cups;
#[cfg(unix)]
use cups as system;

#[cfg(windows)]
mod win;
#[cfg(windows)]
use win as system;

mod network;

use crate::config::Config;
use crate::protocol::ApiError;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const MAX_COPIES: u32 = 999;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrinterInfo {
    pub name: String,
    /// "system" or "network"
    pub kind: &'static str,
    pub is_default: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum DataEncoding {
    #[default]
    Plain,
    Base64,
    Hex,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawJob {
    pub printer: String,
    pub data: String,
    #[serde(default)]
    pub encoding: DataEncoding,
    /// For `plain` only: encode the text in this charset (e.g. "windows-1254").
    #[serde(default)]
    pub charset: Option<String>,
    #[serde(default = "one")]
    pub copies: u32,
    #[serde(default)]
    pub job_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PdfJob {
    pub printer: String,
    /// Base64 PDF (optionally prefixed with "data:application/pdf;base64,")
    pub data: String,
    #[serde(default = "one")]
    pub copies: u32,
    #[serde(default)]
    pub job_name: Option<String>,
    /// Platform-specific options. Linux/macOS: CUPS `-o key=value`.
    /// Windows: SumatraPDF `-print-settings` (true -> key only).
    #[serde(default)]
    pub options: BTreeMap<String, Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobResult {
    pub printer: String,
    pub bytes: usize,
    pub copies: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
}

fn one() -> u32 {
    1
}

enum Target {
    System(String),
    Network(String),
}

pub fn valid_tcp_address(addr: &str) -> bool {
    match addr.rsplit_once(':') {
        Some((host, port)) => {
            !host.is_empty()
                && !host.contains(['/', '@', ' '])
                && port.parse::<u16>().map(|p| p > 0).unwrap_or(false)
        }
        None => false,
    }
}

async fn blocking<T, F>(f: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce() -> anyhow::Result<T> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::new("internal", e.to_string()))?
        .map_err(|e| ApiError::new("print_failed", format!("{e:#}")))
}

pub async fn list(cfg: &Config) -> Result<Vec<PrinterInfo>, ApiError> {
    let (names, default) =
        blocking(|| Ok((system::list_printers()?, system::default_printer()?))).await?;
    let mut out: Vec<PrinterInfo> = names
        .into_iter()
        .map(|name| PrinterInfo {
            is_default: default.as_deref() == Some(name.as_str()),
            name,
            kind: "system",
            address: None,
        })
        .collect();
    out.extend(cfg.network_printers.iter().map(|p| PrinterInfo {
        name: p.name.clone(),
        kind: "network",
        is_default: false,
        address: Some(p.address.clone()),
    }));
    Ok(out)
}

pub async fn default_printer(_cfg: &Config) -> Result<Option<String>, ApiError> {
    blocking(system::default_printer).await
}

async fn resolve(cfg: &Config, printer: &str) -> Result<Target, ApiError> {
    if let Some(np) = cfg.network_printers.iter().find(|p| p.name == printer) {
        return Ok(Target::Network(np.address.clone()));
    }
    if let Some(addr) = printer.strip_prefix("tcp://") {
        if !cfg.allow_direct_network {
            return Err(ApiError::new(
                "direct_network_disabled",
                "Direct tcp:// addresses are disabled; define the printer under [[network_printers]] in the config",
            ));
        }
        if !valid_tcp_address(addr) {
            return Err(ApiError::new(
                "bad_params",
                "expected tcp://host:port",
            ));
        }
        return Ok(Target::Network(addr.to_string()));
    }
    let names = blocking(system::list_printers).await?;
    if names.iter().any(|n| n == printer) {
        Ok(Target::System(printer.to_string()))
    } else {
        Err(ApiError::new(
            "printer_not_found",
            format!("Printer not found: {printer}"),
        ))
    }
}

fn check_copies(copies: u32) -> Result<(), ApiError> {
    if (1..=MAX_COPIES).contains(&copies) {
        Ok(())
    } else {
        Err(ApiError::new(
            "bad_params",
            format!("copies must be 1..{MAX_COPIES}"),
        ))
    }
}

fn job_title(name: &Option<String>) -> String {
    let t: String = name
        .as_deref()
        .unwrap_or("YaziVer")
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    if t.trim().is_empty() {
        "YaziVer".into()
    } else {
        t
    }
}

pub fn decode_raw(job: &RawJob) -> Result<Vec<u8>, ApiError> {
    let bad = |m: String| ApiError::new("bad_data", m);
    match job.encoding {
        DataEncoding::Plain => match job.charset.as_deref().map(str::trim) {
            None | Some("") => Ok(job.data.as_bytes().to_vec()),
            Some(label) => {
                let enc = encoding_rs::Encoding::for_label(label.as_bytes())
                    .ok_or_else(|| bad(format!("Unknown charset: {label}")))?;
                let (bytes, _, had_errors) = enc.encode(&job.data);
                if had_errors {
                    return Err(bad(format!("The text contains characters that cannot be encoded in {label}")));
                }
                Ok(bytes.into_owned())
            }
        },
        DataEncoding::Base64 => B64
            .decode(job.data.trim())
            .map_err(|e| bad(format!("could not decode base64: {e}"))),
        DataEncoding::Hex => {
            let clean: String = job.data.chars().filter(|c| !c.is_whitespace()).collect();
            hex::decode(clean).map_err(|e| bad(format!("could not decode hex: {e}")))
        }
    }
}

pub async fn print_raw(cfg: &Config, job: RawJob) -> Result<JobResult, ApiError> {
    check_copies(job.copies)?;
    let data = decode_raw(&job)?;
    if data.is_empty() {
        return Err(ApiError::new("bad_data", "There is no data to send"));
    }
    let title = job_title(&job.job_name);
    let bytes = data.len();
    let copies = job.copies;
    let job_id = match resolve(cfg, &job.printer).await? {
        Target::Network(addr) => {
            network::send(&addr, &data, copies).await?;
            None
        }
        Target::System(name) => {
            blocking(move || system::print_raw(&name, &data, copies, &title)).await?
        }
    };
    Ok(JobResult {
        printer: job.printer,
        bytes,
        copies,
        job_id,
    })
}

fn pdf_options(options: &BTreeMap<String, Value>) -> Result<Vec<(String, String)>, ApiError> {
    let mut out = Vec::new();
    for (k, v) in options {
        if k.is_empty()
            || !k
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            return Err(ApiError::new(
                "bad_params",
                format!("Invalid option name: {k}"),
            ));
        }
        let val = match v {
            Value::String(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            _ => {
                return Err(ApiError::new(
                    "bad_params",
                    format!("{k}: value must be a string, a number or true/false"),
                ))
            }
        };
        if val.is_empty()
            || val
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == ',')
        {
            return Err(ApiError::new("bad_params", format!("{k}: invalid value")));
        }
        out.push((k.clone(), val));
    }
    Ok(out)
}

pub async fn print_pdf(cfg: &Config, job: PdfJob) -> Result<JobResult, ApiError> {
    check_copies(job.copies)?;
    let b64 = job
        .data
        .trim()
        .strip_prefix("data:application/pdf;base64,")
        .unwrap_or(job.data.trim());
    let pdf = B64
        .decode(b64)
        .map_err(|e| ApiError::new("bad_data", format!("could not decode base64: {e}")))?;
    if !pdf.starts_with(b"%PDF-") {
        return Err(ApiError::new(
            "bad_data",
            "The data is not a PDF (does not start with %PDF-)",
        ));
    }
    let options = pdf_options(&job.options)?;
    let title = job_title(&job.job_name);
    let bytes = pdf.len();
    let copies = job.copies;
    let pdf_cfg = cfg.pdf.clone();
    let job_id = match resolve(cfg, &job.printer).await? {
        // For network printers that accept PDF directly (most office printers do)
        Target::Network(addr) => {
            network::send(&addr, &pdf, copies).await?;
            None
        }
        Target::System(name) => {
            blocking(move || system::print_pdf(&name, &pdf, copies, &title, &options, &pdf_cfg))
                .await?
        }
    };
    Ok(JobResult {
        printer: job.printer,
        bytes,
        copies,
        job_id,
    })
}

/// For the CLI: simply lists the printers.
pub fn list_blocking() -> anyhow::Result<(Vec<String>, Option<String>)> {
    Ok((system::list_printers()?, system::default_printer()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(data: &str, encoding: DataEncoding, charset: Option<&str>) -> RawJob {
        RawJob {
            printer: "x".into(),
            data: data.into(),
            encoding,
            charset: charset.map(Into::into),
            copies: 1,
            job_name: None,
        }
    }

    #[test]
    fn decoding() {
        assert_eq!(
            decode_raw(&job("AB", DataEncoding::Plain, None)).unwrap(),
            b"AB"
        );
        assert_eq!(
            decode_raw(&job("1b40 0a", DataEncoding::Hex, None)).unwrap(),
            [0x1b, 0x40, 0x0a]
        );
        assert_eq!(
            decode_raw(&job("G0A=", DataEncoding::Base64, None)).unwrap(),
            [0x1b, 0x40]
        );
        // windows-1254 (Turkish): ş=0xFE, ğ=0xF0, İ=0xDD
        assert_eq!(
            decode_raw(&job("şğİ", DataEncoding::Plain, Some("windows-1254"))).unwrap(),
            [0xFE, 0xF0, 0xDD]
        );
        assert!(decode_raw(&job("€😀", DataEncoding::Plain, Some("iso-8859-9"))).is_err());
    }

    #[test]
    fn tcp_addresses() {
        assert!(valid_tcp_address("192.168.1.5:9100"));
        assert!(valid_tcp_address("zebra.local:9100"));
        assert!(!valid_tcp_address("192.168.1.5"));
        assert!(!valid_tcp_address(":9100"));
        assert!(!valid_tcp_address("a:0"));
    }

    #[test]
    fn option_validation() {
        let mut m = BTreeMap::new();
        m.insert("media".to_string(), Value::String("A4".into()));
        m.insert("fit-to-page".to_string(), Value::Bool(true));
        assert_eq!(pdf_options(&m).unwrap().len(), 2);
        m.insert("x".to_string(), Value::String("A4 sides=two".into()));
        assert!(pdf_options(&m).is_err());
    }
}
