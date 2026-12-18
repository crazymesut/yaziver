//! Print history shown on the management page: a small JSON-lines file next to the config.
//! Only metadata is kept (time, site, printer, outcome), never the printed data.

use crate::config::Config;
use crate::protocol::ApiError;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const KEEP: usize = 500;
const MAX_BYTES: u64 = 512 * 1024;

static LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Serialize, Deserialize)]
pub struct Entry {
    /// Unix time in milliseconds
    pub time: i64,
    pub origin: String,
    pub printer: String,
    /// `None` if the job was handed to the printer
    pub code: Option<String>,
    pub message: Option<String>,
}

fn file(dir: &Path) -> PathBuf {
    dir.join("history.jsonl")
}

fn short(s: &str) -> String {
    s.chars().take(200).collect()
}

/// Appends one entry. History is best effort and never fails a print job.
pub fn record(cfg: &Config, origin: &str, printer: &str, error: Option<&ApiError>) {
    let entry = Entry {
        time: crate::security::now_ms(),
        origin: short(origin),
        printer: short(printer),
        code: error.map(|e| e.code.to_string()),
        message: error.map(|e| short(&e.message)),
    };
    if let Err(e) = append(&file(&cfg.base_dir), &entry) {
        tracing::warn!("could not write print history: {e}");
    }
}

fn append(path: &Path, entry: &Entry) -> std::io::Result<()> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let text = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
        let lines: Vec<&str> = text.lines().collect();
        let mut kept = String::new();
        // Keep the newest entries, and at most half of the size limit.
        for line in lines.iter().rev().take(KEEP) {
            if kept.len() + line.len() > MAX_BYTES as usize / 2 {
                break;
            }
            kept.insert_str(0, &format!("{line}\n"));
        }
        // Atomic, so a crash while trimming cannot lose the whole history.
        crate::config::write_atomic(path, &kept).map_err(std::io::Error::other)?;
    }
    let mut line = serde_json::to_string(entry)?;
    line.push('\n');
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}

/// Newest first.
pub fn read(dir: &Path) -> Vec<Entry> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let text = std::fs::read(file(dir)).unwrap_or_default();
    String::from_utf8_lossy(&text)
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str(l).ok())
        .take(KEEP)
        .collect()
}

pub fn clear(dir: &Path) -> std::io::Result<()> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    match std::fs::remove_file(file(dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_newest_first_and_stays_small() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config {
            base_dir: dir.path().into(),
            ..Config::default()
        };
        record(&cfg, "https://a.test", "label", None);
        record(
            &cfg,
            "https://a.test",
            "label",
            Some(&ApiError::new("print_failed", "no paper")),
        );
        let all = read(dir.path());
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].code.as_deref(), Some("print_failed"));
        assert!(all[1].code.is_none());
        let long = "x".repeat(5000);
        for _ in 0..3000 {
            record(
                &cfg,
                &long,
                &long,
                Some(&ApiError::new("print_failed", long.clone())),
            );
        }
        assert!(std::fs::metadata(file(dir.path())).unwrap().len() < MAX_BYTES + 2048);
        clear(dir.path()).unwrap();
        assert!(read(dir.path()).is_empty());
    }
}
