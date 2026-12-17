//! Overview tab, non-UI part: what the PC tells about itself, read on background threads.

use crate::lightsetup::{system_tool, CREATE_NO_WINDOW};
use prismglas_sys::{disks, drivers, rivals};
use std::os::windows::process::CommandExt;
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

/// NVIDIA's own tool comes with the driver; without it (AMD, Intel) there is no graphics line.
#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub temp: u32,
    pub load: u32,
    /// Video memory in MB: used, installed.
    pub used: u32,
    pub total: u32,
}

/// One CSV line: name, temperature, load, memory used, memory total.
fn parse_gpu(text: &str) -> Option<Gpu> {
    let mut f = text.lines().next()?.split(',').map(str::trim);
    let name = f.next()?.to_string();
    let mut n = || f.next()?.parse::<f32>().ok().map(|v| v.round() as u32); // some drivers answer "43.61"
    Some(Gpu { name, temp: n()?, load: n()?, used: n()?, total: n()? })
}

fn gpu() -> Option<Gpu> {
    let o = std::process::Command::new(system_tool("nvidia-smi.exe"))
        .args(["--query-gpu=name,temperature.gpu,utilization.gpu,memory.used,memory.total", "--format=csv,noheader,nounits"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    o.status.success().then(|| parse_gpu(&String::from_utf8_lossy(&o.stdout)))?
}

#[derive(Clone, Default, PartialEq)]
pub struct Pc {
    pub cpu: String,
    pub board: String,
    /// Bytes.
    pub ram_used: u64,
    pub ram_total: u64,
    pub uptime_min: u64,
    pub gpu: Option<Gpu>,
}

fn pc() -> Pc {
    let (cpu, total, free, uptime_min) = drivers::machine();
    Pc { cpu, board: drivers::board().model, ram_used: total.saturating_sub(free), ram_total: total, uptime_min, gpu: gpu() }
}

#[derive(Clone, Default, PartialEq)]
pub struct Snap {
    pub pc: Pc,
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
    Snap { pc: pc(), disks: disks::list(), batteries: parse_batteries(&std::fs::read_to_string(battery).unwrap_or_default()), rivals: rivals::running() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_line() {
        let g = parse_gpu("NVIDIA GeForce RTX 4060, 40.61, 3, 812, 8188\n").unwrap();
        assert_eq!((g.name.as_str(), g.temp, g.load, g.used, g.total), ("NVIDIA GeForce RTX 4060", 41, 3, 812, 8188));
        assert_eq!(parse_gpu("NVIDIA-SMI has failed"), None);
    }

    #[test]
    fn battery_file() {
        let t = "item\tE7F6\t86%\tcharging\ntip\tLogitech PRO X: Headset: 86%, charging\ntip\tPRO 2: 79%\ntip\tbad: x%\ntip\tbad: 200%\ntip\tnone\n";
        let b = |n: &str, pct, charging| Battery { name: n.into(), pct, charging };
        assert_eq!(parse_batteries(t), [b("Logitech PRO X: Headset", 86, true), b("PRO 2", 79, false)]);
    }
}
