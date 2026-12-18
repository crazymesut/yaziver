//! Windows: raw printing through the print spooler (winspool) API,
//! silent PDF printing through SumatraPDF.

use crate::config::PdfConfig;
use anyhow::{bail, Context, Result};
use std::ffi::OsStr;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::Command;
use std::ptr;
use std::time::Duration;
use windows_sys::Win32::Foundation::{GetLastError, HANDLE};
use windows_sys::Win32::Graphics::Printing::{
    ClosePrinter, EndDocPrinter, EndPagePrinter, EnumPrintersW, GetDefaultPrinterW, OpenPrinterW,
    StartDocPrinterW, StartPagePrinter, WritePrinter, DOC_INFO_1W, PRINTER_ENUM_CONNECTIONS,
    PRINTER_ENUM_LOCAL, PRINTER_INFO_4W,
};

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

unsafe fn from_wide_ptr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    while *p.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}

fn last_error() -> u32 {
    unsafe { GetLastError() }
}

pub fn list_printers() -> Result<Vec<String>> {
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    for _ in 0..3 {
        let mut needed = 0u32;
        let mut returned = 0u32;
        unsafe {
            EnumPrintersW(
                flags,
                ptr::null(),
                4,
                ptr::null_mut(),
                0,
                &mut needed,
                &mut returned,
            );
        }
        if needed == 0 {
            return Ok(Vec::new());
        }
        // u64 array: aligned buffer for PRINTER_INFO_4W
        let mut buf: Vec<u64> = vec![0; (needed as usize).div_ceil(8)];
        let ok = unsafe {
            EnumPrintersW(
                flags,
                ptr::null(),
                4,
                buf.as_mut_ptr() as *mut u8,
                needed,
                &mut needed,
                &mut returned,
            )
        };
        if ok == 0 {
            continue; // retry if the list grew between the two calls
        }
        let infos = unsafe {
            std::slice::from_raw_parts(buf.as_ptr() as *const PRINTER_INFO_4W, returned as usize)
        };
        return Ok(infos
            .iter()
            .map(|i| unsafe { from_wide_ptr(i.pPrinterName) })
            .collect());
    }
    bail!("EnumPrintersW failed (error {})", last_error())
}

pub fn default_printer() -> Result<Option<String>> {
    let mut len = 0u32;
    unsafe { GetDefaultPrinterW(ptr::null_mut(), &mut len) };
    if len == 0 {
        return Ok(None);
    }
    let mut buf = vec![0u16; len as usize];
    if unsafe { GetDefaultPrinterW(buf.as_mut_ptr(), &mut len) } == 0 {
        return Ok(None);
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Ok(Some(String::from_utf16_lossy(&buf[..end])))
}

struct Printer(HANDLE);

impl Drop for Printer {
    fn drop(&mut self) {
        unsafe { ClosePrinter(self.0) };
    }
}

fn open(printer: &str) -> Result<Printer> {
    let name = wide(printer);
    let mut h: HANDLE = ptr::null_mut();
    if unsafe { OpenPrinterW(name.as_ptr(), &mut h, ptr::null()) } == 0 {
        bail!("could not open {printer} (error {})", last_error());
    }
    Ok(Printer(h))
}

pub fn print_raw(printer: &str, data: &[u8], copies: u32, title: &str) -> Result<Option<String>> {
    let p = open(printer)?;
    let mut doc_name = wide(title);
    // v3 drivers want "RAW", XPS-based v4 drivers want "XPS_PASS".
    let mut job = 0u32;
    for datatype in ["RAW", "XPS_PASS"] {
        let mut dt = wide(datatype);
        let info = DOC_INFO_1W {
            pDocName: doc_name.as_mut_ptr(),
            pOutputFile: ptr::null_mut(),
            pDatatype: dt.as_mut_ptr(),
        };
        job = unsafe { StartDocPrinterW(p.0, 1, &info) };
        if job != 0 {
            break;
        }
    }
    if job == 0 {
        bail!("StartDocPrinter failed (error {})", last_error());
    }

    let result = (|| -> Result<()> {
        for _ in 0..copies {
            if unsafe { StartPagePrinter(p.0) } == 0 {
                bail!("StartPagePrinter failed (error {})", last_error());
            }
            let mut offset = 0usize;
            while offset < data.len() {
                let chunk = (data.len() - offset).min(u32::MAX as usize) as u32;
                let mut written = 0u32;
                let ok = unsafe {
                    WritePrinter(p.0, data.as_ptr().add(offset).cast(), chunk, &mut written)
                };
                if ok == 0 || written == 0 {
                    bail!("WritePrinter failed (error {})", last_error());
                }
                offset += written as usize;
            }
            unsafe { EndPagePrinter(p.0) };
        }
        Ok(())
    })();
    unsafe { EndDocPrinter(p.0) };
    result?;
    Ok(Some(job.to_string()))
}

/// SumatraPDF returns after it has rendered the job to the spooler; large documents on
/// slow drivers can take minutes. This only stops a hung process.
const SUMATRA_TIMEOUT: Duration = Duration::from_secs(300);

fn find_sumatra(cfg: &PdfConfig) -> Option<PathBuf> {
    if let Some(p) = &cfg.sumatra_path {
        return p.exists().then(|| p.clone());
    }
    let mut candidates = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(PathBuf::from))
    {
        candidates.push(dir.join("SumatraPDF.exe"));
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            candidates.push(
                PathBuf::from(base)
                    .join("SumatraPDF")
                    .join("SumatraPDF.exe"),
            );
        }
    }
    candidates.into_iter().find(|p| p.exists())
}

pub fn print_pdf(
    printer: &str,
    pdf: &[u8],
    copies: u32,
    title: &str,
    options: &[(String, String)],
    cfg: &PdfConfig,
) -> Result<Option<String>> {
    let _ = title; // SumatraPDF takes the job name from the file name
    let sumatra = find_sumatra(cfg).context(
        "SumatraPDF is required to print PDFs: put SumatraPDF.exe next to yaziver.exe \
         or set [pdf] sumatra_path in the config",
    )?;
    let mut file = tempfile::Builder::new()
        .prefix("yaziver-")
        .suffix(".pdf")
        .tempfile()
        .context("could not create a temporary file")?;
    file.write_all(pdf)
        .and_then(|_| file.flush())
        .context("could not write the temporary PDF (is the disk full?)")?;
    // Close the file handle so SumatraPDF can read it; the path is deleted on drop.
    let path = file.into_temp_path();

    let mut settings: Vec<String> = options
        .iter()
        .filter(|(_, v)| v != "false")
        .map(|(k, v)| {
            if v == "true" {
                k.clone()
            } else {
                format!("{k}={v}")
            }
        })
        .collect();
    settings.push(format!("{copies}x"));

    let mut command = Command::new(&sumatra);
    command
        .arg("-print-to")
        .arg(printer)
        .arg("-print-settings")
        .arg(settings.join(","))
        .arg("-silent")
        .arg(&*path);
    let out = super::run_with_timeout(&mut command, None, SUMATRA_TIMEOUT).map_err(|e| {
        if e.is::<super::TimedOut>() {
            e
        } else {
            e.context(format!("{} could not be run", sumatra.display()))
        }
    })?;
    if !out.status.success() {
        bail!("SumatraPDF failed ({})", out.status);
    }
    Ok(None)
}
