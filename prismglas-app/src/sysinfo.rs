//! Overview tab, non-UI part: what the PC tells about itself, read on background threads.

use crate::lightsetup::{system_tool, CREATE_NO_WINDOW};
use prismglas_sys::{board, disks, drivers, network, rivals, stats};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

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
    /// Clock of the video memory in MHz, if the driver tells.
    pub mem_mhz: Option<u32>,
}

/// One CSV line: name, temperature, load, memory used, memory total, memory clock.
fn parse_gpu(text: &str) -> Option<Gpu> {
    let mut f = text.lines().next()?.split(',').map(str::trim);
    let name = f.next()?.to_string();
    let mut n = || f.next()?.parse::<f32>().ok().map(|v| v.round() as u32); // some drivers answer "43.61"
    Some(Gpu { name, temp: n()?, load: n()?, used: n()?, total: n()?, mem_mhz: n() })
}

fn gpu() -> Option<Gpu> {
    let o = std::process::Command::new(system_tool("nvidia-smi.exe"))
        .args(["--query-gpu=name,temperature.gpu,utilization.gpu,memory.used,memory.total,clocks.mem", "--format=csv,noheader,nounits"])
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
    pub bios: board::Bios,
}

fn pc() -> Pc {
    static BIOS: OnceLock<board::Bios> = OnceLock::new(); // does not change while the PC runs
    let (cpu, total, free, uptime_min) = drivers::machine();
    Pc { cpu, board: drivers::board().model, ram_used: total.saturating_sub(free), ram_total: total, uptime_min, gpu: gpu(), bios: BIOS.get_or_init(board::read).clone() }
}

#[derive(Clone, Default, PartialEq)]
pub struct Snap {
    pub pc: Pc,
    pub disks: Vec<disks::Disk>,
    pub batteries: Vec<Battery>,
    /// Running programs that control the same fans or lights.
    pub rivals: Vec<&'static str>,
    /// Since the reading before: processor load in percent, network bytes per second (down, up).
    pub load: u8,
    pub net: (u64, u64),
    pub way: network::Net,
    /// (letter, free, size)
    pub drives: Vec<(char, u64, u64)>,
    /// Programs with the most memory in use.
    pub top: Vec<(String, u64)>,
}

const TICK: Duration = Duration::from_secs(2);

/// Load and traffic every 2 s, the slower rest every third time, only while the control center is open; dropped = thread ends.
pub struct SysWorker {
    pub rx: Receiver<Snap>,
    _stop: Sender<()>,
}

impl SysWorker {
    pub fn spawn(battery: PathBuf, repaint: impl Fn() + Send + 'static) -> SysWorker {
        let ((tx, rx), (stop, stopped)) = (channel(), channel::<()>());
        std::thread::spawn(move || {
            let (mut snap, mut sent) = (Snap::default(), None);
            let (mut cpu, mut net) = (stats::cpu_times(), stats::net_bytes());
            let mut wait = Duration::from_millis(300); // a first load value right away
            let mut last = Instant::now();
            for n in 0u64.. {
                if n % 3 == 0 {
                    read(&battery, &mut snap);
                }
                if stopped.recv_timeout(wait) != Err(RecvTimeoutError::Timeout) {
                    break;
                }
                let (c, t) = (stats::cpu_times(), stats::net_bytes());
                snap.load = load(cpu, c);
                let per_s = |new: u64, old: u64| (new.saturating_sub(old) as f64 / last.elapsed().as_secs_f64()) as u64;
                snap.net = (per_s(t.0, net.0), per_s(t.1, net.1));
                (cpu, net, wait, last) = (c, t, TICK, Instant::now());
                if sent.as_ref() != Some(&snap) {
                    sent = Some(snap.clone());
                    if tx.send(snap.clone()).is_err() {
                        break;
                    }
                    repaint();
                }
            }
        });
        SysWorker { rx, _stop: stop }
    }
}

/// Busy share of the processor time that passed between two `cpu_times` readings.
fn load(old: (u64, u64), new: (u64, u64)) -> u8 {
    let (idle, total) = (new.0.saturating_sub(old.0), new.1.saturating_sub(old.1));
    (100 * total.saturating_sub(idle)).checked_div(total).unwrap_or(0).min(100) as u8
}

fn read(battery: &Path, s: &mut Snap) {
    s.pc = pc();
    s.disks = disks::list();
    s.batteries = parse_batteries(&std::fs::read_to_string(battery).unwrap_or_default());
    s.rivals = rivals::running();
    s.drives = stats::drives();
    s.top = stats::top_memory(5);
    s.way = network::read();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processor_load() {
        assert_eq!((load((0, 0), (75, 100)), load((10, 100), (10, 200)), load((5, 5), (5, 5))), (25, 100, 0));
    }

    #[test]
    fn gpu_line() {
        let g = parse_gpu("NVIDIA GeForce RTX 4060, 40.61, 3, 812, 8188, 8501\n").unwrap();
        assert_eq!((g.name.as_str(), g.temp, g.load, g.used, g.total, g.mem_mhz), ("NVIDIA GeForce RTX 4060", 41, 3, 812, 8188, Some(8501)));
        assert_eq!(parse_gpu("X, 40, 3, 812, 8188, [N/A]").unwrap().mem_mhz, None);
        assert_eq!(parse_gpu("NVIDIA-SMI has failed"), None);
    }

    #[test]
    fn battery_file() {
        let t = "item\tE7F6\t86%\tcharging\ntip\tLogitech PRO X: Headset: 86%, charging\ntip\tPRO 2: 79%\ntip\tbad: x%\ntip\tbad: 200%\ntip\tnone\n";
        let b = |n: &str, pct, charging| Battery { name: n.into(), pct, charging };
        assert_eq!(parse_batteries(t), [b("Logitech PRO X: Headset", 86, true), b("PRO 2", 79, false)]);
    }
}
