//! Worker thread for all `prismglas_rgb` calls (they block): the UI only sends commands and polls results.

use crate::config::DeviceCfg;
use prismglas_rgb::{Device, RgbError, RgbManager, ZoneEffect, ZoneInfo};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;

pub enum Cmd {
    Apply { device: u32, cfg: DeviceCfg },
    /// Only this connector blinks, until the next `Apply` of the device.
    Identify { device: u32, zone: u32 },
    Quit,
}

pub enum Msg {
    /// Server is up, these devices exist (Motherboard first).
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
    let zones = mgr.zones(device)?;
    let own: Vec<ZoneEffect> = zones.iter().filter_map(|z| cfg.zone(&z.name)?.own.map(|l| ZoneEffect { zone: z.name.clone(), effect: l.effect(), brightness: l.brightness })).collect();
    mgr.apply_zones(device, cfg.light.effect(), cfg.light.brightness, &cfg.sizes_for(&zones), &own)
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
            let mut mgr = match RgbManager::start(&dir).and_then(|m| m.devices().map(|d| (m, d))) {
                Ok((m, d)) => {
                    let zones = d.iter().filter_map(|d| m.zones(d.index).ok().map(|z| (d.index, z))).collect();
                    send(Msg::Ready(sort_devices(d)));
                    send(Msg::Zones(zones));
                    m
                }
                Err(e) => return send(Msg::Failed(e.to_string())),
            };
            let mut queue: Vec<Cmd> = Vec::new();
            loop {
                if queue.is_empty() {
                    match cmd_rx.recv() {
                        Ok(c) => queue.push(c),
                        Err(_) => break,
                    }
                }
                queue.extend(cmd_rx.try_iter());
                let cmd = queue.remove(0);
                // Slider drags queue many commands: only the newest one per device matters.
                let newer = |d: u32| queue.iter().any(|c| matches!(c, Cmd::Apply { device, .. } | Cmd::Identify { device, .. } if *device == d));
                let run = |mgr: &RgbManager| match &cmd {
                    Cmd::Apply { device, cfg } => apply_state(mgr, *device, cfg),
                    Cmd::Identify { device, zone } => mgr.identify(*device, *zone),
                    Cmd::Quit => Ok(()),
                };
                match &cmd {
                    Cmd::Quit => break,
                    Cmd::Apply { device, .. } | Cmd::Identify { device, .. } if newer(*device) => continue,
                    _ => {}
                }
                let mut r = run(&mgr);
                // The server may have been that of the automatic lights, which ended it: once more with an own one.
                if r.is_err() {
                    if let Ok(m) = RgbManager::start(&dir) {
                        mgr = m;
                        r = run(&mgr);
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

