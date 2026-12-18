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
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

pub const MAX_COPIES: u32 = 999;

/// `status` of a job the operating system's print queue accepted. Whether paper came
/// out is not known to YaziVer: the printer may still be offline, out of paper or jammed.
pub const QUEUED: &str = "queued";
/// `status` of a job whose bytes were all written to a network printer's socket.
/// Again, not a confirmation that it printed.
pub const SENT: &str = "sent";

/// An external command (lp, lpstat, SumatraPDF) did not finish in time and was stopped.
/// The job may or may not have reached the queue, so it must not be retried blindly.
#[derive(Debug)]
pub struct TimedOut(pub String);

impl std::fmt::Display for TimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} did not finish in time and was stopped; check the print queue before printing again",
            self.0
        )
    }
}

impl std::error::Error for TimedOut {}

/// Runs `cmd`, feeding it `input`, and kills it if it is still running after `limit`.
/// A hung spooler would otherwise hold a worker thread and the request forever.
pub(crate) fn run_with_timeout(
    cmd: &mut Command,
    input: Option<Vec<u8>>,
    limit: Duration,
) -> anyhow::Result<Output> {
    use std::io::{Read, Write};
    let name = cmd.get_program().to_string_lossy().into_owned();
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let writer = child
        .stdin
        .take()
        .zip(input)
        .map(|(mut stdin, data)| std::thread::spawn(move || stdin.write_all(&data)));
    fn drain(r: Option<impl Read + Send + 'static>) -> Option<std::thread::JoinHandle<Vec<u8>>> {
        r.map(|mut r| {
            std::thread::spawn(move || {
                let mut v = Vec::new();
                let _ = r.read_to_end(&mut v);
                v
            })
        })
    }
    let (stdout, stderr) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let deadline = Instant::now() + limit;
    let mut pause = Duration::from_millis(1);
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(TimedOut(name).into());
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(50));
    };
    let join = |t: Option<std::thread::JoinHandle<Vec<u8>>>| {
        t.and_then(|t| t.join().ok()).unwrap_or_default()
    };
    let out = Output {
        status,
        stdout: join(stdout),
        stderr: join(stderr),
    };
    let written = writer.map(|t| t.join());
    if out.status.success() {
        match written {
            Some(Ok(Err(e))) => return Err(anyhow::anyhow!("could not write data to {name}: {e}")),
            Some(Err(_)) => return Err(anyhow::anyhow!("data writer thread panicked")),
            _ => {}
        }
    }
    Ok(out)
}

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
    /// [`QUEUED`] or [`SENT`]: how far the job got. Neither means it has printed.
    pub status: &'static str,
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
        .map_err(|e| {
            let code = if e.downcast_ref::<TimedOut>().is_some() {
                "print_timeout"
            } else {
                "print_failed"
            };
            ApiError::new(code, format!("{e:#}"))
        })
}

pub async fn list(cfg: &Config) -> Result<Vec<PrinterInfo>, ApiError> {
    // The default printer is a nicety; failing to read it must not hide the list.
    let system = blocking(|| {
        Ok((
            system::list_printers()?,
            system::default_printer().ok().flatten(),
        ))
    })
    .await;
    let (names, default) = match system {
        Ok(found) => found,
        // CUPS stopped or the spooler failing must not hide the network printers.
        Err(e) if !cfg.network_printers.is_empty() => {
            tracing::warn!("could not list system printers: {}", e.message);
            (Vec::new(), None)
        }
        Err(e) => return Err(e),
    };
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
            return Err(ApiError::new("bad_params", "expected tcp://host:port"));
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
                    return Err(bad(format!(
                        "The text contains characters that cannot be encoded in {label}"
                    )));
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
    let (job_id, status) = match resolve(cfg, &job.printer).await? {
        Target::Network(addr) => {
            network::send(&addr, &data, copies).await?;
            (None, SENT)
        }
        Target::System(name) => (
            blocking(move || system::print_raw(&name, &data, copies, &title)).await?,
            QUEUED,
        ),
    };
    Ok(JobResult {
        printer: job.printer,
        bytes,
        copies,
        job_id,
        status,
    })
}

pub(crate) fn pdf_options(
    options: &BTreeMap<String, Value>,
) -> Result<Vec<(String, String)>, ApiError> {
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
    let (job_id, status) = match resolve(cfg, &job.printer).await? {
        // For network printers that accept PDF directly (most office printers do)
        Target::Network(addr) => {
            network::send(&addr, &pdf, copies).await?;
            (None, SENT)
        }
        Target::System(name) => (
            blocking(move || system::print_pdf(&name, &pdf, copies, &title, &options, &pdf_cfg))
                .await?,
            QUEUED,
        ),
    };
    Ok(JobResult {
        printer: job.printer,
        bytes,
        copies,
        job_id,
        status,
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

    fn opts(json: &str) -> Result<Vec<(String, String)>, ApiError> {
        pdf_options(&serde_json::from_str(json).unwrap())
    }

    #[test]
    fn pdf_options_cannot_smuggle_arguments() {
        assert_eq!(
            opts(r#"{"media":"A4","copies":2,"fit-to-page":true,"x.y_z":"1"}"#).unwrap(),
            [
                ("copies".into(), "2".into()),
                ("fit-to-page".into(), "true".into()),
                ("media".into(), "A4".into()),
                ("x.y_z".into(), "1".into()),
            ]
        );
        for bad in [
            r#"{"":"x"}"#,
            r#"{"a b":"x"}"#,
            r#"{"a=b":"x"}"#,
            r#"{"ş":"x"}"#,
            r#"{"media":""}"#,
            r#"{"media":"A4,paper=letter"}"#,
            r#"{"media":"A4\n-o raw"}"#,
            r#"{"media":"A4\u0000"}"#,
            r#"{"media":null}"#,
            r#"{"media":["A4"]}"#,
            r#"{"media":{"a":1}}"#,
        ] {
            assert_eq!(opts(bad).unwrap_err().code, "bad_params", "{bad}");
        }
    }

    #[test]
    fn decoding_edge_cases() {
        let d = |data: &str, enc, cs: Option<&str>| decode_raw(&job(data, enc, cs));
        // UTF-8 passes through unchanged without a charset (ZPL ^CI28 expects UTF-8).
        assert_eq!(
            d("Çiğdem İş", DataEncoding::Plain, None).unwrap(),
            "Çiğdem İş".as_bytes()
        );
        assert_eq!(
            d("ü", DataEncoding::Plain, Some(" ")).unwrap(),
            "ü".as_bytes()
        );
        // Turkish code pages used by receipt printers.
        assert_eq!(
            d("ğüşıöçĞÜŞİÖÇ", DataEncoding::Plain, Some("iso-8859-9"))
                .unwrap()
                .len(),
            12
        );
        assert_eq!(
            d("Ş", DataEncoding::Plain, Some("ibm866"))
                .unwrap_err()
                .code,
            "bad_data"
        );
        assert_eq!(
            d("x", DataEncoding::Plain, Some("klingon"))
                .unwrap_err()
                .code,
            "bad_data"
        );
        assert_eq!(
            d("x", DataEncoding::Plain, Some("utf-16le")).unwrap(),
            b"x",
            "encoding_rs encodes UTF-16 labels as UTF-8"
        );
        // Hex: upper/lower case, whitespace and newlines.
        assert_eq!(
            d("1B 40\n0A\t0d", DataEncoding::Hex, None).unwrap(),
            [0x1b, 0x40, 0x0a, 0x0d]
        );
        assert_eq!(
            d("1b4", DataEncoding::Hex, None).unwrap_err().code,
            "bad_data"
        );
        assert_eq!(
            d("zz", DataEncoding::Hex, None).unwrap_err().code,
            "bad_data"
        );
        // Base64: surrounding whitespace is fine, broken input is not.
        assert_eq!(
            d(" G0A=\n", DataEncoding::Base64, None).unwrap(),
            [0x1b, 0x40]
        );
        assert_eq!(
            d("G0A", DataEncoding::Base64, None).unwrap_err().code,
            "bad_data"
        );
        assert_eq!(
            d("%%%%", DataEncoding::Base64, None).unwrap_err().code,
            "bad_data"
        );
        assert!(d("", DataEncoding::Base64, None).unwrap().is_empty());
    }

    #[test]
    fn job_titles_are_cleaned() {
        assert_eq!(job_title(&None), "YaziVer");
        assert_eq!(job_title(&Some("   ".into())), "YaziVer");
        assert_eq!(job_title(&Some("a\nb\u{7}c".into())), "abc");
        assert_eq!(job_title(&Some("ş".repeat(500))).chars().count(), 120);
    }

    fn test_cfg(network: &[(&str, &str)]) -> Config {
        Config {
            network_printers: network
                .iter()
                .map(|(n, a)| crate::config::NetworkPrinter {
                    name: n.to_string(),
                    address: a.to_string(),
                })
                .collect(),
            ..Config::default()
        }
    }

    async fn fake_printer() -> (String, tokio::task::JoinHandle<Vec<u8>>) {
        use tokio::io::AsyncReadExt;
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let task = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut got = Vec::new();
            s.read_to_end(&mut got).await.unwrap();
            got
        });
        (addr, task)
    }

    fn raw(printer: &str, json: serde_json::Value) -> RawJob {
        let mut v = json;
        v["printer"] = printer.into();
        serde_json::from_value(v).unwrap()
    }

    #[tokio::test]
    async fn raw_and_pdf_jobs_to_a_network_printer() {
        let (addr, printer) = fake_printer().await;
        let cfg = test_cfg(&[("Depo", &addr)]);
        let r = print_raw(
            &cfg,
            raw("Depo", serde_json::json!({"data": "^XA^XZ", "copies": 2})),
        )
        .await
        .unwrap();
        assert_eq!((r.bytes, r.copies, r.status, r.job_id), (6, 2, SENT, None));
        assert_eq!(printer.await.unwrap(), b"^XA^XZ^XA^XZ");

        let (addr, printer) = fake_printer().await;
        let cfg = test_cfg(&[("Ofis", &addr)]);
        let pdf = b"%PDF-1.4\n%%EOF\n";
        let job: PdfJob = serde_json::from_value(serde_json::json!({
            "printer": "Ofis",
            "data": format!("data:application/pdf;base64,{}", B64.encode(pdf)),
        }))
        .unwrap();
        let r = print_pdf(&cfg, job).await.unwrap();
        assert_eq!((r.bytes, r.status), (pdf.len(), SENT));
        assert_eq!(printer.await.unwrap(), pdf);
    }

    #[tokio::test]
    async fn invalid_jobs_are_rejected_before_anything_is_sent() {
        let cfg = test_cfg(&[("Depo", "127.0.0.1:9")]);
        let code = |r: Result<JobResult, ApiError>| r.unwrap_err().code;
        for copies in [0, MAX_COPIES + 1, u32::MAX] {
            let job = raw("Depo", serde_json::json!({"data": "x", "copies": copies}));
            assert_eq!(code(print_raw(&cfg, job).await), "bad_params");
        }
        let empty = raw("Depo", serde_json::json!({"data": ""}));
        assert_eq!(code(print_raw(&cfg, empty).await), "bad_data");
        let pdf = |data: &str| -> PdfJob {
            serde_json::from_value(serde_json::json!({"printer": "Depo", "data": data})).unwrap()
        };
        assert_eq!(code(print_pdf(&cfg, pdf("not base64!")).await), "bad_data");
        assert_eq!(code(print_pdf(&cfg, pdf("")).await), "bad_data");
        assert_eq!(
            code(print_pdf(&cfg, pdf(&B64.encode("<html>"))).await),
            "bad_data"
        );
        assert_eq!(
            code(print_pdf(&cfg, pdf(&B64.encode("%PD"))).await),
            "bad_data"
        );
        // Unknown fields are refused instead of being silently ignored.
        assert!(
            serde_json::from_str::<RawJob>(r#"{"printer":"a","data":"b","copise":2}"#).is_err()
        );
        assert!(
            serde_json::from_str::<PdfJob>(r#"{"printer":"a","data":"b","option":{}}"#).is_err()
        );
        assert!(
            serde_json::from_str::<RawJob>(r#"{"printer":"a","data":"b","encoding":"utf8"}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<RawJob>(r#"{"printer":"a","data":"b","copies":-1}"#).is_err()
        );
    }

    #[tokio::test]
    async fn direct_tcp_addresses_need_permission() {
        let (addr, printer) = fake_printer().await;
        let mut cfg = test_cfg(&[]);
        let job = || raw(&format!("tcp://{addr}"), serde_json::json!({"data": "x"}));
        assert_eq!(
            print_raw(&cfg, job()).await.unwrap_err().code,
            "direct_network_disabled"
        );
        cfg.allow_direct_network = true;
        for bad in [
            "tcp://",
            "tcp://host",
            "tcp://:9100",
            "tcp://a@b:1",
            "tcp://a/b:1",
        ] {
            let r = print_raw(&cfg, raw(bad, serde_json::json!({"data": "x"}))).await;
            assert_eq!(r.unwrap_err().code, "bad_params", "{bad}");
        }
        assert_eq!(print_raw(&cfg, job()).await.unwrap().status, SENT);
        assert_eq!(printer.await.unwrap(), b"x");
    }

    #[cfg(unix)]
    #[test]
    fn commands_are_stopped_after_the_time_limit() {
        let start = Instant::now();
        let e = run_with_timeout(
            Command::new("sleep").arg("10"),
            None,
            Duration::from_millis(200),
        )
        .unwrap_err();
        assert!(e.is::<TimedOut>(), "{e:#}");
        assert!(format!("{e}").contains("check the print queue"));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn command_output_input_and_failures() {
        let out = run_with_timeout(
            &mut Command::new("cat"),
            Some(b"\x00\xffdata".to_vec()),
            Duration::from_secs(10),
        )
        .unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, b"\x00\xffdata");
        let out = run_with_timeout(
            Command::new("sh").args(["-c", "echo oops >&2; exit 3"]),
            None,
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(out.stderr, b"oops\n");
        // A large payload to a program that exits without reading it.
        let out = run_with_timeout(
            Command::new("sh").args(["-c", "exit 0"]),
            Some(vec![0u8; 8 * 1024 * 1024]),
            Duration::from_secs(10),
        );
        assert!(
            out.is_err(),
            "unread data is reported, not silently dropped"
        );
        assert!(run_with_timeout(
            &mut Command::new("/nonexistent/yaziver-test"),
            None,
            Duration::from_secs(1)
        )
        .is_err());
    }
}
