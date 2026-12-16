//! RGB control through a hidden OpenRGB server.
//!
//! Public API contract (the GUI codes against this; keep signatures stable):
//! blocking calls, no async, no panics across the API.

mod plan;
mod proto;

use proto::*;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// 8-bit RGB color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// Simple, "idiot-proof" effects. `speed` is 0..=100 (higher = faster).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Off,
    Static(Rgb),
    Breathing { color: Rgb, speed: u8 },
    ColorCycle { speed: u8 },
    Rainbow { speed: u8 },
}

#[derive(Clone, Debug)]
pub struct Device {
    pub index: u32,
    /// e.g. "B760 GAMING X DDR4"
    pub name: String,
    /// "Motherboard", "Keyboard", "Mouse", "Other" (best effort)
    pub kind: String,
    /// Names of the effects this device supports natively.
    pub native_modes: Vec<String>,
}

/// One zone (connector/header) of a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneInfo {
    pub index: u32,
    pub name: String,
    /// "single", "linear" or "matrix"
    pub kind: String,
    pub leds_min: u32,
    pub leds_max: u32,
    pub leds_count: u32,
}

impl ZoneInfo {
    /// Zone size can be changed (addressable header).
    pub fn resizable(&self) -> bool {
        self.leds_min != self.leds_max
    }
}

#[derive(Debug)]
pub struct RgbError(pub String);
impl std::fmt::Display for RgbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for RgbError {}

const ADDR: &str = "127.0.0.1:6742";
const START_TIMEOUT: Duration = Duration::from_secs(20);

fn err(e: impl std::fmt::Display) -> RgbError {
    RgbError(e.to_string())
}

fn addr() -> SocketAddr {
    ADDR.parse().expect("constant address")
}

fn port_open() -> bool {
    TcpStream::connect_timeout(&addr(), Duration::from_millis(300)).is_ok()
}

/// One short-lived SDK connection.
struct Client {
    s: TcpStream,
    proto: u32,
}

impl Client {
    fn connect() -> Result<Self, RgbError> {
        let s = TcpStream::connect_timeout(&addr(), Duration::from_secs(2)).map_err(err)?;
        let t = Some(Duration::from_secs(5));
        s.set_read_timeout(t).map_err(err)?;
        s.set_write_timeout(t).map_err(err)?;
        let mut c = Client { s, proto: 0 };
        c.send(0, PKT_SET_CLIENT_NAME, b"prismglas\0")?;
        c.send(0, PKT_PROTOCOL_VERSION, &MAX_PROTO.to_le_bytes())?;
        let r = c.recv(PKT_PROTOCOL_VERSION)?;
        let server = r.get(..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| err("short version reply"))?;
        c.proto = server.min(MAX_PROTO);
        Ok(c)
    }

    fn send(&mut self, device: u32, id: u32, payload: &[u8]) -> Result<(), RgbError> {
        self.s.write_all(&packet(device, id, payload)).map_err(err)
    }

    /// Read packets until one with `want` arrives (skips async notifications).
    fn recv(&mut self, want: u32) -> Result<Vec<u8>, RgbError> {
        for _ in 0..64 {
            let mut h = [0u8; 16];
            self.s.read_exact(&mut h).map_err(err)?;
            let (_, id, size) = parse_header(&h).map_err(err)?;
            if size > 16 << 20 {
                return Err(err("oversized packet"));
            }
            let mut body = vec![0; size as usize];
            self.s.read_exact(&mut body).map_err(err)?;
            if id == want {
                return Ok(body);
            }
        }
        Err(err("no reply from OpenRGB"))
    }

    fn count(&mut self) -> Result<u32, RgbError> {
        self.send(0, PKT_CONTROLLER_COUNT, &[])?;
        let r = self.recv(PKT_CONTROLLER_COUNT)?;
        r.get(..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| err("short count reply"))
    }

    fn controller(&mut self, index: u32) -> Result<Controller, RgbError> {
        self.send(index, PKT_CONTROLLER_DATA, &self.proto.to_le_bytes())?;
        let r = self.recv(PKT_CONTROLLER_DATA)?;
        parse_controller(&r, self.proto).map_err(err)
    }

    fn controller_checked(&mut self, index: u32) -> Result<Controller, RgbError> {
        if index >= self.count()? {
            return Err(err(format!("no device with index {index}")));
        }
        self.controller(index)
    }
}

fn zone_infos(ctrl: &Controller) -> Vec<ZoneInfo> {
    ctrl.zones
        .iter()
        .enumerate()
        .map(|(i, z)| ZoneInfo {
            index: i as u32,
            name: z.name.clone(),
            kind: ["single", "linear", "matrix"].get(z.kind as usize).copied().unwrap_or("?").into(),
            leds_min: z.leds_min,
            leds_max: z.leds_max,
            leds_count: z.leds_count,
        })
        .collect()
}

fn kind_name(t: u32) -> &'static str {
    match t {
        0 => "Motherboard",
        5 => "Keyboard",
        6 => "Mouse",
        _ => "Other",
    }
}

fn config_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("prismglas").join("openrgb-config")
}

pub struct RgbManager {
    child: Option<Child>,
}

impl Drop for RgbManager {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl RgbManager {
    /// Start (or attach to) a hidden OpenRGB server. `openrgb_dir` contains `OpenRGB.exe`.
    pub fn start(openrgb_dir: &Path) -> Result<Self, RgbError> {
        let mut mgr = RgbManager { child: None };
        if !port_open() {
            let exe = openrgb_dir.join("OpenRGB.exe");
            if !exe.is_file() {
                return Err(err(format!("OpenRGB.exe not found in {}", openrgb_dir.display())));
            }
            let cfg = config_dir();
            std::fs::create_dir_all(&cfg).map_err(err)?;
            // `--server` without `--gui` runs headless: no window, no tray icon.
            let mut cmd = Command::new(&exe);
            cmd.current_dir(openrgb_dir)
                .args(["--server", "--noautoconnect", "--config"])
                .arg(&cfg)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            #[cfg(windows)]
            std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000); // CREATE_NO_WINDOW
            mgr.child = Some(cmd.spawn().map_err(err)?);
        }
        let deadline = Instant::now() + START_TIMEOUT;
        while !port_open() {
            if let Some(c) = mgr.child.as_mut() {
                if let Ok(Some(st)) = c.try_wait() {
                    return Err(err(format!("OpenRGB exited early ({st})")));
                }
            }
            if Instant::now() > deadline {
                return Err(err("OpenRGB server did not start in time"));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        // Hardware detection can finish after the port opens: wait for the first device.
        while Instant::now() < deadline {
            if Client::connect().and_then(|mut c| c.count()).map(|n| n > 0).unwrap_or(false) {
                break;
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        Ok(mgr)
    }

    /// Devices currently known to the server.
    pub fn devices(&self) -> Result<Vec<Device>, RgbError> {
        let mut c = Client::connect()?;
        (0..c.count()?)
            .map(|i| {
                let d = c.controller(i)?;
                Ok(Device {
                    index: i,
                    name: d.name,
                    kind: kind_name(d.kind).into(),
                    native_modes: d.modes.into_iter().map(|m| m.name).collect(),
                })
            })
            .collect()
    }

    /// Apply an effect. `brightness` is 0..=100 (scales the colors).
    pub fn apply(&self, device: u32, effect: Effect, brightness: u8) -> Result<(), RgbError> {
        self.apply_sized(device, effect, brightness, &[])
    }

    /// Like `apply`, but first sets the LED count of resizable zones (addressable headers) by zone name.
    /// Counts are clamped to the zone's limits; unknown or fixed-size zones are skipped. Without a count an
    /// addressable header has 0 LEDs and nothing lights up on it.
    pub fn apply_sized(&self, device: u32, effect: Effect, brightness: u8, sizes: &[(String, u32)]) -> Result<(), RgbError> {
        let mut c = Client::connect()?;
        let mut ctrl = c.controller_checked(device)?;
        let mut resized = false;
        for (i, z) in ctrl.zones.iter().enumerate() {
            let want = sizes.iter().find(|(n, _)| *n == z.name).map(|(_, n)| (*n).clamp(z.leds_min, z.leds_max));
            if let Some(n) = want.filter(|&n| z.leds_min != z.leds_max && n != z.leds_count) {
                c.send(device, PKT_RESIZE_ZONE, &resize_zone_payload(i as u32, n))?;
                resized = true;
            }
        }
        if resized {
            ctrl = c.controller(device)?; // LED list changed: plan against the new one
        }
        let p = plan::plan(&ctrl, effect, brightness).map_err(err)?;
        c.send(device, PKT_UPDATE_MODE, &update_mode_payload(p.mode_index, &p.mode, c.proto))?;
        if let Some(leds) = p.leds {
            c.send(device, PKT_UPDATE_LEDS, &update_leds_payload(&leds))?;
        }
        // Round-trip so the server has processed everything before we disconnect.
        c.controller(device).map(|_| ())
    }

    /// Human-readable current state of a device (active mode, colors), read back from the server.
    pub fn state(&self, device: u32) -> Result<String, RgbError> {
        let ctrl = Client::connect()?.controller_checked(device)?;
        let m = ctrl.modes.get(ctrl.active_mode as usize).ok_or_else(|| err("active mode out of range"))?;
        Ok(format!(
            "mode={} speed={} brightness={} color_mode={} mode_colors={:?} led_colors={:?}",
            m.name, m.speed, m.brightness, m.color_mode, m.colors, ctrl.colors
        ))
    }

    /// Zones (connectors) of a device with their LED counts.
    pub fn zones(&self, device: u32) -> Result<Vec<ZoneInfo>, RgbError> {
        let ctrl = Client::connect()?.controller_checked(device)?;
        Ok(zone_infos(&ctrl))
    }

    /// Set the LED count of one zone (index from `zones`); the device itself checks nothing, so stay in `leds_min..=leds_max`.
    pub fn resize_zone(&self, device: u32, zone: u32, count: u32) -> Result<(), RgbError> {
        let mut c = Client::connect()?;
        let ctrl = c.controller_checked(device)?;
        let z = ctrl.zones.get(zone as usize).ok_or_else(|| err(format!("no zone {zone}")))?;
        if count < z.leds_min || count > z.leds_max {
            return Err(err(format!("zone '{}': {count} LEDs outside {}..={}", z.name, z.leds_min, z.leds_max)));
        }
        c.send(device, PKT_RESIZE_ZONE, &resize_zone_payload(zone, count))?;
        c.controller(device).map(|_| ())
    }

    /// Full dump of a device (zones, LEDs, modes with flags) for diagnosis.
    pub fn describe(&self, device: u32) -> Result<String, RgbError> {
        let ctrl = Client::connect()?.controller_checked(device)?;
        Ok(plan::describe(&ctrl))
    }

    /// Stop the server we started (no-op if we only attached).
    pub fn stop(self) {}
}
