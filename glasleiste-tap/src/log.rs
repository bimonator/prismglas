//! Tiny append-only logger: `%LOCALAPPDATA%\glasleiste\tap.log`. Never fails, never panics.

use std::io::Write;

const MAX_BYTES: u64 = 256 * 1024;

pub fn log(msg: &str) {
    let _ = try_log(msg);
}

fn log_dir() -> std::io::Result<std::path::PathBuf> {
    let dir = match crate::config::override_dir() {
        Some(d) => d,
        None => std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(std::io::ErrorKind::NotFound)?).join("glasleiste"),
    };
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Diagnostic element tree (`type|name|handle|parent`), `start-tree.log`; stops growing at 2 MB.
pub fn trace(line: &str) {
    let _ = (|| -> std::io::Result<()> {
        let path = log_dir()?.join("start-tree.log");
        if std::fs::metadata(&path).map(|m| m.len() > 2 * 1024 * 1024).unwrap_or(false) {
            return Ok(());
        }
        writeln!(std::fs::OpenOptions::new().create(true).append(true).open(path)?, "{line}")
    })();
}

fn try_log(msg: &str) -> std::io::Result<()> {
    let path = log_dir()?.join("tap.log");
    let big = std::fs::metadata(&path).map(|m| m.len() > MAX_BYTES).unwrap_or(false);
    let mut f = std::fs::OpenOptions::new().create(true).append(!big).write(big).truncate(big).open(path)?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    writeln!(f, "[{secs}] {msg}")
}
