//! Overview and Drivers tab, non-UI part: what the PC tells about itself, read on background threads.

use prismglas_sys::{disks, drivers, rivals};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// One line of `battery.txt`, written by the battery widget.
#[derive(Clone, Debug, PartialEq)]
pub struct Battery {
    pub name: String,
    pub pct: u8,
    pub charging: bool,
}

/// `tip<TAB>Name: 86%, charging`; other lines are drawing hints for the taskbar.
pub fn parse_batteries(text: &str) -> Vec<Battery> {
    text.lines()
        .filter_map(|l| {
            let (name, rest) = l.strip_prefix("tip\t")?.rsplit_once(": ")?;
            let (pct, more) = rest.split_once('%')?;
            Some(Battery { name: name.trim().into(), pct: pct.trim().parse::<u8>().ok().filter(|p| *p <= 100)?, charging: more.contains("charging") })
        })
        .collect()
}

#[derive(Clone, Default, PartialEq)]
pub struct Snap {
    pub disks: Vec<disks::Disk>,
    pub batteries: Vec<Battery>,
    /// Running programs that control the same fans or lights.
    pub rivals: Vec<&'static str>,
}

/// Reads every 5 s while the Overview is open; dropped = thread ends.
pub struct SysWorker {
    pub rx: Receiver<Snap>,
    _stop: Sender<()>,
}

impl SysWorker {
    pub fn spawn(battery: PathBuf, repaint: impl Fn() + Send + 'static) -> SysWorker {
        let ((tx, rx), (stop, stopped)) = (channel(), channel::<()>());
        std::thread::spawn(move || {
            let mut last = None;
            loop {
                let s = read(&battery);
                if last.as_ref() != Some(&s) {
                    last = Some(s.clone());
                    if tx.send(s).is_err() {
                        break;
                    }
                    repaint();
                }
                if stopped.recv_timeout(Duration::from_secs(5)) != Err(RecvTimeoutError::Timeout) {
                    break;
                }
            }
        });
        SysWorker { rx, _stop: stop }
    }
}

fn read(battery: &Path) -> Snap {
    Snap { disks: disks::list(), batteries: parse_batteries(&std::fs::read_to_string(battery).unwrap_or_default()), rivals: rivals::running() }
}

#[derive(Clone, PartialEq)]
pub enum Search {
    Idle,
    Running,
    Found(Vec<drivers::Update>),
    Failed(drivers::Fail),
    Installing,
    Installed { reboot: bool },
    /// The Windows prompt was declined.
    Declined,
    InstallFailed,
}

pub type SearchState = Arc<Mutex<Search>>;

pub fn search_state(s: &SearchState) -> Search {
    s.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn work(st: &SearchState, during: Search, f: impl FnOnce() -> Search + Send + 'static, repaint: impl Fn() + Send + 'static) {
    *st.lock().unwrap_or_else(|e| e.into_inner()) = during;
    let st = st.clone();
    std::thread::spawn(move || {
        let r = f();
        *st.lock().unwrap_or_else(|e| e.into_inner()) = r;
        repaint();
    });
}

pub fn search(st: &SearchState, repaint: impl Fn() + Send + 'static) {
    work(st, Search::Running, || drivers::search().map_or_else(Search::Failed, Search::Found), repaint);
}

/// Exit code "done, restart needed" (the one Windows installers use).
const REBOOT: u32 = 3010;
pub const INSTALL_ARG: &str = "--install-drivers";

/// This exe again, with administrator rights, only for the installation (see `install_elevated`).
pub fn install(st: &SearchState, ids: Vec<String>, repaint: impl Fn() + Send + 'static) {
    let f = move || {
        use crate::fansvc::{elevated, Job};
        let Ok(exe) = std::env::current_exe() else { return Search::InstallFailed };
        match elevated(&exe, &format!("{INSTALL_ARG} {}", ids.join(",")), 30 * 60_000) {
            Ok(0) => Search::Installed { reboot: false },
            Ok(REBOOT) => Search::Installed { reboot: true },
            Err(Job::Declined) => Search::Declined,
            _ => Search::InstallFailed,
        }
    };
    work(st, Search::Installing, f, repaint);
}

/// The elevated side. `prismglas_sys` only accepts GUIDs and installs only what Windows Update offers for this PC.
pub fn install_elevated(ids: &str) -> u32 {
    match drivers::install(&ids.split(',').map(String::from).collect::<Vec<_>>()) {
        Ok(drivers::Done::Ok) => 0,
        Ok(drivers::Done::Reboot) => REBOOT,
        Err(_) => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_file() {
        let t = "item\tE7F6\t86%\tcharging\ntip\tLogitech PRO X: Headset: 86%, charging\ntip\tPRO 2: 79%\ntip\tbad: x%\ntip\tbad: 200%\ntip\tnone\n";
        let b = |n: &str, pct, charging| Battery { name: n.into(), pct, charging };
        assert_eq!(parse_batteries(t), [b("Logitech PRO X: Headset", 86, true), b("PRO 2", 79, false)]);
    }
}
