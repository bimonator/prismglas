//! Overview tab, non-UI part: what the PC tells about itself, read on background threads.

use prismglas_sys::{disks, rivals};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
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
