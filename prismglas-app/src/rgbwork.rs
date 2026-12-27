//! Worker thread for all `prismglas_rgb` calls (they block): the UI only sends commands and polls results.

use crate::config::{device_keys, DeviceCfg, Kind};
use prismglas_rgb::{keyboard, Device, Rgb, RgbError, RgbManager, ZoneEffect, ZoneInfo};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

/// How often to look for new devices while there is nothing else to do.
const LOOK: Duration = Duration::from_secs(2);

pub enum Cmd {
    Apply { device: u32, cfg: DeviceCfg },
    /// Only this connector blinks, until the next `Apply` of the device.
    Identify { device: u32, zone: u32 },
    Quit,
}

pub enum Msg {
    /// These devices exist (Motherboard first). Comes again when one was plugged in, woke up or went.
    Ready(Vec<Device>),
    /// Zones (connectors) per device index.
    Zones(Vec<(u32, Vec<ZoneInfo>)>),
    /// Start or device query failed; the worker has ended.
    Failed(String),
    /// Result of the newest `Apply` (None = ok).
    Applied(Option<String>),
}

pub struct Worker {
    tx: Sender<Cmd>,
    pub rx: Receiver<Msg>,
    handle: Option<JoinHandle<()>>,
}

/// Saved state onto a device: LED counts of the addressable connectors first, then the looks.
pub fn apply_state(mgr: &RgbManager, device: u32, cfg: &DeviceCfg) -> Result<(), RgbError> {
    if cfg.light.kind == Kind::Picture && !cfg.keys.is_empty() {
        let side = cfg.light_of(keyboard::EDGE);
        let side = keyboard::edge(side.effect(), side.brightness); // before the picture, see there
        return mgr.picture(device, &cfg.keys.iter().map(|c| Rgb(c[0], c[1], c[2])).collect::<Vec<_>>(), cfg.light.brightness).and(side);
    }
    let zones = mgr.zones(device)?;
    let own: Vec<ZoneEffect> = zones.iter().filter_map(|z| cfg.zone(&z.name)?.own.map(|l| ZoneEffect { zone: z.name.clone(), effect: l.effect(), brightness: l.brightness })).collect();
    mgr.apply_zones(device, cfg.light.effect(), cfg.light.brightness, &cfg.sizes_for(&zones), &own)
}

/// Number and key of every device, as the server lists them now.
fn numbers(d: &[Device]) -> Vec<(u32, String)> {
    d.iter().map(|d| d.index).zip(device_keys(d)).collect()
}

/// Another server may list the devices in another order: the new number of the one that was `i`. None = gone.
fn moved(old: &[(u32, String)], new: &[(u32, String)], i: u32) -> Option<u32> {
    let key = &old.iter().find(|o| o.0 == i)?.1;
    new.iter().find(|n| n.1 == *key).map(|n| n.0)
}

pub fn sort_devices(mut d: Vec<Device>) -> Vec<Device> {
    d.sort_by_key(|d| (!d.kind.eq_ignore_ascii_case("motherboard"), d.index));
    d
}

impl Worker {
    /// `repaint` wakes the UI after every message.
    pub fn spawn(dir: PathBuf, repaint: impl Fn() + Send + 'static) -> Worker {
        let (tx, cmd_rx) = channel::<Cmd>();
        let (msg_tx, rx) = channel::<Msg>();
        let handle = std::thread::Builder::new().name("prismglas-rgb".into()).spawn(move || {
            let send = |m: Msg| {
                let _ = msg_tx.send(m);
                repaint();
            };
            let tell = |m: &RgbManager, d: Vec<Device>| {
                let zones = d.iter().filter_map(|d| m.zones(d.index).ok().map(|z| (d.index, z))).collect();
                send(Msg::Zones(zones));
                send(Msg::Ready(d));
            };
            let start = || RgbManager::start(&dir).and_then(|m| m.devices().map(|d| (m, d)));
            let (mut mgr, mut known) = match start() {
                Ok((m, d)) => {
                    let known = numbers(&d);
                    tell(&m, d);
                    (m, known)
                }
                Err(e) => return send(Msg::Failed(e.to_string())),
            };
            let mut ids = mgr.ids().unwrap_or_default();
            let mut queue: Vec<Cmd> = Vec::new();
            loop {
                if queue.is_empty() {
                    match cmd_rx.recv_timeout(LOOK) {
                        Ok(c) => queue.push(c),
                        Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {
                            if let Some(now) = mgr.ids().ok().filter(|now| *now != ids) {
                                if let Ok(d) = mgr.devices() {
                                    (ids, known) = (now, numbers(&d));
                                    tell(&mgr, d);
                                }
                            }
                            continue;
                        }
                    }
                }
                queue.extend(cmd_rx.try_iter());
                let mut cmd = queue.remove(0);
                // Slider drags queue many commands: only the newest one per device matters.
                let newer = |d: u32| queue.iter().any(|c| matches!(c, Cmd::Apply { device, .. } | Cmd::Identify { device, .. } if *device == d));
                let run = |mgr: &RgbManager, cmd: &Cmd| match cmd {
                    Cmd::Apply { device, cfg } => apply_state(mgr, *device, cfg),
                    Cmd::Identify { device, zone } => mgr.identify(*device, *zone),
                    Cmd::Quit => Ok(()),
                };
                match &cmd {
                    Cmd::Quit => break,
                    Cmd::Apply { device, .. } | Cmd::Identify { device, .. } if newer(*device) => continue,
                    _ => {}
                }
                let mut r = run(&mgr, &cmd);
                // The server may have been that of the automatic lights, which ended it: once more with an own one.
                if r.is_err() && mgr.ids().is_err() {
                    if let Ok((m, d)) = start() {
                        mgr = m;
                        ids = mgr.ids().unwrap_or_default();
                        let new = numbers(&d);
                        let here = |c: &mut Cmd| match c {
                            Cmd::Apply { device, .. } | Cmd::Identify { device, .. } => moved(&known, &new, *device).map(|i| *device = i).is_some(),
                            Cmd::Quit => true,
                        };
                        queue.retain_mut(here);
                        if here(&mut cmd) {
                            r = run(&mgr, &cmd);
                        }
                        known = new;
                        tell(&mgr, d);
                    }
                }
                send(Msg::Applied(r.err().map(|e| e.to_string())));
            }
            mgr.stop();
        });
        Worker { tx, rx, handle: handle.ok() }
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_stays_with_its_device_after_a_restart() {
        let v = |l: &[&str]| l.iter().zip(0..).map(|(k, i)| (i, k.to_string())).collect::<Vec<_>>();
        let (old, new) = (v(&["Board", "Mouse", "Mat"]), v(&["Board", "Mat", "Mouse"]));
        assert_eq!((moved(&old, &new, 0), moved(&old, &new, 1), moved(&old, &new, 2)), (Some(0), Some(2), Some(1)));
        assert_eq!(moved(&old, &new[..2], 1), None, "not on another device instead");
    }
}
