//! Worker thread for all `prismglas_rgb` calls (they block): the UI only sends commands and polls results.

use crate::config::RgbState;
use prismglas_rgb::{Device, RgbError, RgbManager, ZoneInfo};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::thread::JoinHandle;

pub enum Cmd {
    Apply { device: u32, state: RgbState },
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

/// Saved state onto a device: LED counts of the addressable connectors first, then the effect.
pub fn apply_state(mgr: &RgbManager, device: u32, state: &RgbState) -> Result<(), RgbError> {
    let sizes = state.sizes_for(&mgr.zones(device)?);
    mgr.apply_sized(device, state.effect(), state.brightness, &sizes)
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
            let mgr = match RgbManager::start(&dir).and_then(|m| m.devices().map(|d| (m, d))) {
                Ok((m, d)) => {
                    let zones = d.iter().filter_map(|d| m.zones(d.index).ok().map(|z| (d.index, z))).collect();
                    send(Msg::Ready(sort_devices(d)));
                    send(Msg::Zones(zones));
                    m
                }
                Err(e) => return send(Msg::Failed(e.to_string())),
            };
            'outer: while let Ok(first) = cmd_rx.recv() {
                // Slider drags queue many commands: only the newest Apply matters.
                let mut cmd = first;
                loop {
                    match cmd_rx.try_recv() {
                        Ok(next) => cmd = next,
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => break 'outer,
                    }
                }
                match cmd {
                    Cmd::Quit => break,
                    Cmd::Apply { device, state } => send(Msg::Applied(apply_state(&mgr, device, &state).err().map(|e| e.to_string()))),
                }
            }
            mgr.stop();
        });
        Worker { tx, rx, handle: handle.ok() }
    }

    pub fn apply(&self, device: u32, state: RgbState) {
        let _ = self.tx.send(Cmd::Apply { device, state });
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

