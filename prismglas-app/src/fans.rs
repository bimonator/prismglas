//! Fan tab, non-UI part: the model lives in `prismglas_fan::state` (shared with the service); here are the backends
//! (the service over its pipe, or the fake fans of `--demo`) and the polling worker.

pub use prismglas_fan::control::FanStatus;
pub use prismglas_fan::state::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Demo only: the service keeps the real file.
pub fn save(path: &std::path::Path, s: &FanState) -> std::io::Result<()> {
    write_atomic(path, &s.to_text())
}

/// Poll interval while the tab is open.
const POLL: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendStatus {
    /// PawnIO is not installed.
    NoDriver,
    /// Driver there, the service is not installed.
    NotInstalled,
    /// Service installed but not answering yet (or it has an error, see `Snapshot::error`).
    Starting,
    Running,
    /// This mainboard has no supported fan chip.
    Unsupported,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub status: BackendStatus,
    pub fans: Vec<FanStatus>,
    /// CPU package temperature (or the hottest board sensor).
    pub temp: Option<f32>,
    /// The service's saved setting.
    pub state: Option<FanState>,
    pub version: Option<String>,
    /// German, English.
    pub error: Option<(String, String)>,
}

impl Snapshot {
    fn only(status: BackendStatus) -> Snapshot {
        Snapshot { status, fans: Vec::new(), temp: None, state: None, version: None, error: None }
    }
}

pub trait FanBackend: Send {
    fn poll(&mut self) -> Snapshot;
    fn set(&mut self, state: &FanState) -> Result<(), String>;
}

/// The fan service over its pipe.
pub struct Real;

impl FanBackend for Real {
    fn poll(&mut self) -> Snapshot {
        if !crate::fansvc::driver_installed() {
            return Snapshot::only(BackendStatus::NoDriver);
        }
        match crate::fansvc::get() {
            Ok(a) => Snapshot {
                status: match a.hw {
                    prismglas_fan::proto::Hw::Run => BackendStatus::Running,
                    prismglas_fan::proto::Hw::Unsupported => BackendStatus::Unsupported,
                    prismglas_fan::proto::Hw::Wait => BackendStatus::Starting,
                },
                fans: a.fans,
                temp: a.temp,
                state: Some(a.state),
                version: Some(a.version),
                error: a.error,
            },
            Err(_) if crate::fansvc::service_installed() => Snapshot::only(BackendStatus::Starting),
            Err(_) => Snapshot::only(BackendStatus::NotInstalled),
        }
    }
    fn set(&mut self, state: &FanState) -> Result<(), String> {
        crate::fansvc::set(state).map(|_| ())
    }
}

/// Fake fans for `--demo`: the temperature drifts, the percent follows the chosen mode like the service would do it.
pub struct Demo {
    t0: Instant,
    state: FanState,
}

impl Demo {
    pub fn new() -> Demo {
        Demo { t0: Instant::now(), state: FanState::default() }
    }
}

impl FanBackend for Demo {
    fn poll(&mut self) -> Snapshot {
        let t = self.t0.elapsed().as_secs_f32();
        let temp = ((52.0 + 14.0 * (t / 7.0).sin()) * 10.0).round() / 10.0;
        let fans = (0..3)
            .map(|i| {
                let id = format!("fan{}", i + 1);
                let pct = self.state.target(&id, Some(temp));
                let shown = pct.unwrap_or(30 + 6 * i as u8);
                FanStatus { rpm: Some(u32::from(shown) * 22 + 40 + ((t * 3.0 + i as f32).sin().abs() * 30.0) as u32), percent: pct, id }
            })
            .collect();
        Snapshot { status: BackendStatus::Running, fans, temp: Some(temp), state: Some(self.state.clone()), version: Some(prismglas_fan::VERSION.into()), error: None }
    }
    fn set(&mut self, state: &FanState) -> Result<(), String> {
        self.state = state.clone();
        Ok(())
    }
}

pub fn backend(demo: bool) -> Box<dyn FanBackend> {
    if demo {
        Box::new(Demo::new())
    } else {
        Box::new(Real)
    }
}

// ---------------------------------------------------------------- worker

pub enum Msg {
    /// Only sent when something changed, so an idle tab causes no repaints.
    Snap(Box<Snapshot>),
    SetFailed(String),
}

enum Cmd {
    Set(FanState),
}

/// Polls the backend every 1.5 s on its own thread; lives only while the tab is open (dropped = thread ends).
/// While `paused` (window minimized) it does nothing.
pub struct FanWorker {
    tx: Sender<Cmd>,
    pub rx: Receiver<Msg>,
    paused: Arc<AtomicBool>,
}

impl FanWorker {
    pub fn spawn(mut be: Box<dyn FanBackend>, repaint: impl Fn() + Send + 'static) -> FanWorker {
        let (tx, cmd_rx) = channel::<Cmd>();
        let (msg_tx, rx) = channel::<Msg>();
        let paused = Arc::new(AtomicBool::new(false));
        let p = paused.clone();
        let _ = std::thread::Builder::new().name("prismglas-fans".into()).spawn(move || {
            let (mut last, mut next) = (None, Instant::now());
            loop {
                match cmd_rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                    Ok(Cmd::Set(state)) => {
                        if let Err(e) = be.set(&state) {
                            let _ = msg_tx.send(Msg::SetFailed(e));
                            repaint();
                        }
                        next = Instant::now(); // show the result at once
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        next = Instant::now() + POLL;
                        if p.load(Ordering::Relaxed) {
                            continue;
                        }
                        let s = be.poll();
                        if last.as_ref() != Some(&s) {
                            last = Some(s.clone());
                            if msg_tx.send(Msg::Snap(Box::new(s))).is_err() {
                                break;
                            }
                            repaint();
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        FanWorker { tx, rx, paused }
    }

    pub fn set(&self, s: &FanState) {
        let _ = self.tx.send(Cmd::Set(s.clone()));
    }

    pub fn set_paused(&self, p: bool) {
        self.paused.store(p, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_follows_the_mode() {
        let mut d = Demo::new();
        let s = d.poll();
        assert_eq!((s.status, s.fans.len()), (BackendStatus::Running, 3));
        assert!(s.fans.iter().all(|f| f.percent.is_none()), "mode off: the BIOS drives, no percent");
        d.set(&FanState { preset: Preset::Full, ..Default::default() }).unwrap();
        assert!(d.poll().fans.iter().all(|f| f.percent == Some(100)));
        assert_eq!(d.poll().state.unwrap().preset, Preset::Full);
    }

    #[test]
    fn worker_reports_changes_only_and_pauses() {
        let w = FanWorker::spawn(Box::new(Demo::new()), || {});
        let first = w.rx.recv_timeout(Duration::from_secs(3));
        assert!(matches!(first, Ok(Msg::Snap(_))));
        w.set(&FanState { preset: Preset::Full, ..Default::default() });
        let mut full = false;
        for _ in 0..4 {
            if let Ok(Msg::Snap(s)) = w.rx.recv_timeout(Duration::from_secs(3)) {
                full |= s.state.is_some_and(|s| s.preset == Preset::Full);
            }
        }
        assert!(full);
        w.set_paused(true);
        std::thread::sleep(POLL + Duration::from_millis(300));
        while w.rx.try_recv().is_ok() {}
        std::thread::sleep(POLL * 2);
        assert!(w.rx.try_recv().is_err(), "paused: no polling");
    }
}
