//! All drivers in one go: searches NVIDIA and Windows Update together, installs everything with one administrator prompt.

use crate::fansvc::{elevated, Job};
use crate::gpu::{self, Release};
use prismglas_sys::drivers::{self, Done, Fail, Update};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Idle,
    Searching,
    Ready,
    Downloading,
    Installing,
    Done { reboot: bool },
    /// The Windows prompt was declined.
    Declined,
    /// Download broken or not signed by NVIDIA: nothing was started.
    DownloadFailed,
    /// NVIDIA's installer / Windows Update reported an error.
    Failed { nvidia: bool, windows: bool },
}

impl Step {
    pub fn busy(self) -> bool {
        matches!(self, Step::Searching | Step::Downloading | Step::Installing)
    }
}

#[derive(Clone)]
pub struct Drivers {
    pub step: Step,
    /// Windows Update was asked too (takes up to a minute, so only once the tab is open).
    pub full: bool,
    pub nvidia: Option<Release>,
    pub nvidia_silent: bool,
    pub windows: Vec<Update>,
    pub windows_error: Option<Fail>,
}

impl Default for Drivers {
    fn default() -> Self {
        Drivers { step: Step::Idle, full: false, nvidia: None, nvidia_silent: false, windows: Vec::new(), windows_error: None }
    }
}

pub type State = Arc<Mutex<Drivers>>;

pub fn get(s: &State) -> Drivers {
    s.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn step(s: &State, to: Step) {
    s.lock().unwrap_or_else(|e| e.into_inner()).step = to;
}

/// `full` = Windows Update as well, otherwise only the quick question to NVIDIA.
pub fn search(st: &State, full: bool, repaint: impl Fn() + Send + 'static) {
    step(st, Step::Searching);
    let st = st.clone();
    std::thread::spawn(move || {
        let windows = full.then(|| std::thread::spawn(drivers::search));
        let nvidia = gpu::card(&drivers::installed()).map(|_| gpu::look());
        let (windows, windows_error) = match windows.map(|t| t.join().unwrap_or(Err(Fail::Other(0)))) {
            None => (Vec::new(), None),
            Some(Ok(v)) => (v, None),
            Some(Err(e)) => (Vec::new(), Some(e)),
        };
        let nvidia_silent = nvidia == Some(None);
        let nvidia = nvidia.flatten().flatten();
        // NVIDIA's own driver is newer than the one in Windows Update, two at once would get in each other's way.
        let windows = windows.into_iter().filter(|u| nvidia.is_none() || !u.title.starts_with("NVIDIA GeForce")).collect();
        *st.lock().unwrap_or_else(|e| e.into_inner()) = Drivers { step: Step::Ready, full, nvidia, nvidia_silent, windows, windows_error };
        repaint();
    });
}

pub const INSTALL_ARG: &str = "--install-drivers";
/// Exit codes of the elevated side: 3010 = done, restart needed (as Windows installers say it), 10 + which part failed.
const REBOOT: u32 = 3010;
const FAILED: u32 = 10;

fn outcome(code: u32) -> Step {
    match code {
        0 => Step::Done { reboot: false },
        REBOOT => Step::Done { reboot: true },
        _ => Step::Failed { nvidia: code == FAILED + 1 || code == FAILED + 3, windows: code != FAILED + 1 },
    }
}

/// Downloads NVIDIA's driver first, then one prompt, then everything installs without a window.
pub fn install(st: &State, ids: Vec<String>, nvidia: Option<Release>, dir: PathBuf, repaint: impl Fn() + Send + 'static) {
    step(st, if nvidia.is_some() { Step::Downloading } else { Step::Installing });
    let st = st.clone();
    std::thread::spawn(move || {
        let f = gpu::file(&dir);
        let r = (|| {
            if nvidia.as_ref().is_some_and(|r| !gpu::fetch(r, &dir, &f)) {
                return Step::DownloadFailed;
            }
            step(&st, Step::Installing);
            repaint();
            let Ok(exe) = std::env::current_exe() else { return Step::Failed { nvidia: false, windows: true } };
            let file = nvidia.as_ref().map(|_| format!(" \"{}\"", f.display())).unwrap_or_default(); // a path cannot contain quotes
            let s = match elevated(&exe, &format!("{INSTALL_ARG} {}{file}", if ids.is_empty() { "-".into() } else { ids.join(",") }), 60 * 60_000) {
                Ok(code) => outcome(code),
                Err(Job::Declined) => Step::Declined,
                Err(_) => Step::Failed { nvidia: nvidia.is_some(), windows: !ids.is_empty() },
            };
            // What counts is the version Windows uses now, not what the installer says.
            match (s, &nvidia) {
                (Step::Done { reboot: false }, Some(r)) if !gpu::arrived(r) => Step::Done { reboot: true },
                (s, _) => s,
            }
        })();
        let _ = std::fs::remove_file(&f); // 1 GB
        step(&st, r);
        repaint();
    });
}

/// The elevated side: `IDS|-` and optionally the downloaded NVIDIA installer. `prismglas_sys` only accepts GUIDs and installs only
/// what Windows Update offers for this PC, `gpu` only runs files signed by NVIDIA.
pub fn install_elevated(args: &[String]) -> u32 {
    let (mut reboot, mut failed) = (false, 0);
    if let Some(ids) = args.first().filter(|i| *i != "-") {
        match drivers::install(&ids.split(',').map(String::from).collect::<Vec<_>>()) {
            Ok(d) => reboot |= d == Done::Reboot,
            Err(_) => failed |= 2,
        }
    }
    if let Some(f) = args.get(1) {
        match gpu::install_elevated(Path::new(f)) {
            Ok(r) => reboot |= r,
            Err(()) => failed |= 1,
        }
    }
    match (failed, reboot) {
        (0, false) => 0,
        (0, true) => REBOOT,
        (n, _) => FAILED + n,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes() {
        assert_eq!(outcome(0), Step::Done { reboot: false });
        assert_eq!(outcome(REBOOT), Step::Done { reboot: true });
        assert_eq!(outcome(11), Step::Failed { nvidia: true, windows: false });
        assert_eq!(outcome(12), Step::Failed { nvidia: false, windows: true });
        assert_eq!(outcome(13), Step::Failed { nvidia: true, windows: true });
        assert_eq!(install_elevated(&["no-guid".into()]), FAILED + 2);
        assert_eq!(install_elevated(&["-".into()]), 0);
    }
}
