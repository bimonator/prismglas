//! "Install update": newest release of the GitHub repository, its one setup file, checked against the SHA256 GitHub publishes.
//! While the repository is private the anonymous request finds nothing; then the GitHub CLI (`gh`) of a signed-in developer is
//! asked instead. No token is ever stored or read here.

use crate::lightsetup::{run, sha256_hex, system_tool, CREATE_NO_WINDOW};
use prismglas_fan::{proto::older, state::json_get};
use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

const REPO: &str = "bimonator/prismglas";
const FILE: &str = "Prismglas-Setup.exe";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// Git tag, e.g. "v0.2.0". Only digits and dots after the optional `v`.
    tag: String,
    sha256: String,
}

impl Release {
    pub fn version(&self) -> &str {
        self.tag.trim_start_matches('v')
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Update {
    Unknown,
    Checking,
    Current,
    Available(Release),
    Installing,
    /// No connection, or no release published yet.
    Unreachable,
    /// Download broken or not the published file: nothing was started.
    Failed,
}

pub type UpdateState = Arc<Mutex<Update>>;

pub fn get(s: &UpdateState) -> Update {
    s.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn work(st: &UpdateState, during: Update, f: impl FnOnce() -> Update + Send + 'static, repaint: impl Fn() + Send + 'static) {
    *st.lock().unwrap_or_else(|e| e.into_inner()) = during;
    let st = st.clone();
    std::thread::spawn(move || {
        let r = f();
        *st.lock().unwrap_or_else(|e| e.into_inner()) = r;
        repaint();
    });
}

pub fn check(st: &UpdateState, repaint: impl Fn() + Send + 'static) {
    work(st, Update::Checking, || latest().map_or(Update::Unreachable, |r| if older(VERSION, r.version()) { Update::Available(r) } else { Update::Current }), repaint);
}

/// Downloads and starts the setup. That one closes this program and opens the new version.
pub fn install(st: &UpdateState, r: Release, dir: PathBuf, repaint: impl Fn() + Send + 'static) {
    work(st, Update::Installing, move || if fetch(&r, &dir).is_some_and(|f| Command::new(f).args(["/quiet", "/open"]).spawn().is_ok()) { Update::Installing } else { Update::Failed }, repaint);
}

fn gh(args: &[&OsStr]) -> Option<String> {
    let o = Command::new("gh").args(args).creation_flags(CREATE_NO_WINDOW).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

fn latest() -> Option<Release> {
    let path = format!("repos/{REPO}/releases/latest");
    let url = format!("https://api.github.com/{path}");
    let o = Command::new(system_tool("curl.exe")).args(["--fail", "--silent", "--proto", "=https", "--max-time", "20", &url]).creation_flags(CREATE_NO_WINDOW).output().ok()?;
    let text = if o.status.success() { String::from_utf8_lossy(&o.stdout).into_owned() } else { gh(&["api".as_ref(), path.as_ref()])? };
    parse(&text)
}

/// Tag and hash go into a URL and a comparison, so anything unexpected means "no release".
fn parse(json: &str) -> Option<Release> {
    let tag = json_get(json, "tag_name")?;
    let v = tag.strip_prefix('v').unwrap_or(&tag);
    if v.is_empty() || v.len() > 20 || !v.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let asset = &json[json.find(&format!("\"{FILE}\""))?..];
    let sha256 = json_get(asset, "digest")?.strip_prefix("sha256:")?.to_ascii_lowercase();
    (sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit())).then_some(Release { tag, sha256 })
}

fn fetch(r: &Release, dir: &Path) -> Option<PathBuf> {
    std::fs::create_dir_all(dir).ok()?;
    let file = dir.join(FILE);
    let _ = std::fs::remove_file(&file);
    let url = format!("https://github.com/{REPO}/releases/download/{}/{FILE}", r.tag);
    let o = OsStr::new;
    if !run("curl.exe", &[o("-L"), o("--fail"), o("--silent"), o("--proto"), o("=https"), o("--proto-redir"), o("=https"), o("--max-time"), o("900"), o("-o"), file.as_os_str(), o(&url)]) {
        gh(&[o("release"), o("download"), o(&r.tag), o("-R"), o(REPO), o("-p"), o(FILE), o("-O"), file.as_os_str(), o("--clobber")])?;
    }
    if sha256_hex(&file).ok()? != r.sha256 {
        let _ = std::fs::remove_file(&file);
        return None;
    }
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_release() {
        let h = "ab".repeat(32);
        let ok = format!(r#"{{"url":"x","tag_name": "v0.10.0","assets":[{{"name": "other.zip","digest":"sha256:00"}},{{"name": "{FILE}","size":1,"digest": "sha256:{h}"}}],"body":"say \"{FILE}\""}}"#);
        let r = parse(&ok).unwrap();
        assert_eq!((r.version(), r.sha256.as_str()), ("0.10.0", h.as_str()));
        assert!(older("0.9.1", r.version()) && !older("0.10.0", r.version()));
        for bad in [ok.replace("v0.10.0", "v1/../../x"), ok.replace("v0.10.0", "v"), ok.replace(&h, "zz"), ok.replace("sha256:ab", "md5:ab"), "{}".into(), String::new()] {
            assert_eq!(parse(&bad), None, "{bad}");
        }
    }
}
