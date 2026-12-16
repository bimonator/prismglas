//! Worker thread for all `prismglas_rgb` calls (they block): the UI only sends commands and polls results.

use prismglas_rgb::{Device, Effect, RgbManager};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::thread::JoinHandle;

pub enum Cmd {
    Apply { device: u32, effect: Effect, brightness: u8 },
    Quit,
}

pub enum Msg {
    /// Server is up, these devices exist (Motherboard first).
    Ready(Vec<Device>),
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
                    send(Msg::Ready(sort_devices(d)));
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
                    Cmd::Apply { device, effect, brightness } => {
                        send(Msg::Applied(mgr.apply(device, effect, brightness).err().map(|e| e.to_string())))
                    }
                }
            }
            mgr.stop();
        });
        Worker { tx, rx, handle: handle.ok() }
    }

    pub fn apply(&self, device: u32, effect: Effect, brightness: u8) {
        let _ = self.tx.send(Cmd::Apply { device, effect, brightness });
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

