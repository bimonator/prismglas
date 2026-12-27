//! RGB control through a hidden OpenRGB server.
//!
//! Public API contract (the GUI codes against this; keep signatures stable):
//! blocking calls, no async, no panics across the API.

pub mod keyboard;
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
    /// "Motherboard", "Keyboard", "Mouse", ... or "Other" (best effort)
    pub kind: String,
    /// Names of the effects this device supports natively.
    pub native_modes: Vec<String>,
    /// Zones can run their own native effect (OpenRGB protocol 6).
    pub zone_modes: bool,
    /// Cannot move by itself: `apply` skips moving effects, someone has to `keyboard::play` them.
    pub played: bool,
}

/// Own effect for one zone, see `RgbManager::apply_zones`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneEffect {
    /// Zone name as in `ZoneInfo::name`.
    pub zone: String,
    pub effect: Effect,
    pub brightness: u8,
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

/// Index of the keyboard Prismglas talks to itself (see `keyboard`), far behind those of the server.
const KEYBOARD: u32 = 1000;
const ADDR: &str = "127.0.0.1:6742";
const START_TIMEOUT: Duration = Duration::from_secs(20);
/// No new device for this long = the list is complete, but for sleeping wireless ones. A wireless mouse comes 1.3 s after the board.
const SETTLED: Duration = Duration::from_millis(2000);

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
        for _ in 0..256 {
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

    /// Unique ids of all controllers in list order; protocol < 6 has no ids, the index is the id.
    fn ids(&mut self) -> Result<Vec<u32>, RgbError> {
        self.send(0, PKT_CONTROLLER_COUNT, &[])?;
        let r = self.recv(PKT_CONTROLLER_COUNT)?;
        let word = |i: usize| r.get(i * 4..i * 4 + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let n = word(0).ok_or_else(|| err("short count reply"))?;
        if n > 4096 {
            return Err(err("implausible device count"));
        }
        if self.proto < 6 {
            return Ok((0..n).collect());
        }
        (1..=n as usize).map(|i| word(i).ok_or_else(|| err("short count reply"))).collect()
    }

    /// Controller by unique id (see `ids`).
    fn controller(&mut self, id: u32) -> Result<Controller, RgbError> {
        self.send(id, PKT_CONTROLLER_DATA, &self.proto.to_le_bytes())?;
        let r = self.recv(PKT_CONTROLLER_DATA)?;
        parse_controller(&r, self.proto).map_err(err)
    }

    /// Controller at list position `index`: (unique id, data).
    fn controller_checked(&mut self, index: u32) -> Result<(u32, Controller), RgbError> {
        let id = *self.ids()?.get(index as usize).ok_or_else(|| err(format!("no device with index {index}")))?;
        Ok((id, self.controller(id)?))
    }

    /// Send a planned device mode (+ per-LED colors).
    fn set_mode(&mut self, id: u32, p: &plan::Plan) -> Result<(), RgbError> {
        self.send(id, PKT_UPDATE_MODE, &update_mode_payload(p.mode_index, &p.mode, self.proto))?;
        if let Some(leds) = &p.leds {
            self.send(id, PKT_UPDATE_LEDS, &update_leds_payload(leds))?;
        }
        Ok(())
    }

    /// Send a planned mode for one zone (+ per-LED colors of that zone).
    fn set_zone_mode(&mut self, id: u32, zone: u32, p: &plan::Plan) -> Result<(), RgbError> {
        self.send(id, PKT_UPDATE_ZONE_MODE, &update_zone_mode_payload(zone, p.mode_index as i32, Some(&p.mode), self.proto))?;
        if let Some(leds) = &p.leds {
            self.send(id, PKT_UPDATE_ZONE_LEDS, &update_zone_leds_payload(zone, leds))?;
        }
        Ok(())
    }
}

fn zone_infos(ctrl: &Controller) -> Vec<ZoneInfo> {
    ctrl.zones
        .iter()
        .enumerate()
        .map(|(i, z)| ZoneInfo {
            index: i as u32,
            name: z.name.clone(),
            kind: ["single", "linear", "matrix", "linear", "matrix", "matrix", "linear"].get(z.kind as usize).copied().unwrap_or("?").into(),
            leds_min: z.leds_min,
            leds_max: z.leds_max,
            leds_count: z.leds_count,
        })
        .collect()
}

/// OpenRGB `device_type` enum.
fn kind_name(t: u32) -> &'static str {
    match t {
        0 => "Motherboard",
        1 => "Memory",
        2 => "Graphics card",
        3 => "Cooler",
        4 => "LED strip",
        5 => "Keyboard",
        6 => "Mouse",
        7 => "Mouse mat",
        8 => "Headset",
        9 => "Headset stand",
        10 => "Gamepad",
        11 => "Light",
        12 => "Speaker",
        14 => "Storage",
        15 => "Case",
        16 => "Microphone",
        17 => "Accessory",
        18 => "Keypad",
        19 => "Laptop",
        20 => "Monitor",
        _ => "Other",
    }
}

fn has_zone_modes(ctrl: &Controller) -> bool {
    ctrl.zones.iter().any(|z| !z.modes.is_empty())
}

/// Native modes tried first for `identify`.
const FLASH: &[&str] = &["Flashing", "Blinking", "Breathing"];

/// Set the LED count of addressable zones. Returns the controller as it is afterwards.
fn resize(c: &mut Client, id: u32, ctrl: Controller, sizes: &[(String, u32)]) -> Result<Controller, RgbError> {
    let mut resized = false;
    for (i, z) in ctrl.zones.iter().enumerate() {
        let want = sizes.iter().find(|(n, _)| *n == z.name).map(|(_, n)| (*n).max(z.leds_min).min(z.leds_max));
        if let Some(n) = want.filter(|&n| z.leds_min != z.leds_max && n != z.leds_count) {
            c.send(id, PKT_RESIZE_ZONE, &resize_zone_payload(i as u32, n))?;
            resized = true;
        }
    }
    if resized { c.controller(id) } else { Ok(ctrl) } // LED list changed: plan against the new one
}

/// Resize zones, then show `base` on the device and `own` (zone index, effect, brightness) on single zones.
fn run(c: &mut Client, id: u32, ctrl: Controller, base @ (be, bb): (Effect, u8), sizes: &[(String, u32)], own: &[(usize, Effect, u8)], identify: bool) -> Result<(), RgbError> {
    let ctrl = resize(c, id, ctrl, sizes)?;
    let shown = if has_zone_modes(&ctrl) {
        // A device-wide update does not clear zone modes: send every zone without own effect back to the device (-1).
        for (i, z) in ctrl.zones.iter().enumerate() {
            if z.active_mode != -1 && !own.iter().any(|o| o.0 == i) {
                c.send(id, PKT_UPDATE_ZONE_MODE, &update_zone_mode_payload(i as u32, -1, None, c.proto))?;
            }
        }
        let p = plan::plan(&ctrl.modes, ctrl.colors.len(), be, bb).map_err(err)?;
        c.set_mode(id, &p)?;
        for &(i, e, b) in own {
            let z = &ctrl.zones[i];
            if !z.modes.is_empty() {
                c.set_zone_mode(id, i as u32, &plan::plan_by(&z.modes, z.leds_count as usize, e, b, identify.then_some(FLASH)).map_err(err)?)?;
            }
        }
        p
    } else {
        let p = match Some(&own).filter(|o| !o.is_empty()).and_then(|o| plan::flat_plan(&ctrl, base, o)) {
            Some(p) => p,
            None if identify => return Err(err("device cannot light single zones")),
            None => plan::plan(&ctrl.modes, ctrl.colors.len(), be, bb).map_err(err)?,
        };
        c.set_mode(id, &p)?;
        p
    };
    // Round-trip so the server has processed everything before we disconnect. It does not say so when it drops a mode.
    if c.controller(id)?.active_mode != shown.mode_index {
        return Err(err(format!("{} did not take the effect \"{}\"", ctrl.name, shown.mode.name)));
    }
    Ok(())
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
        // Devices report one after the other (board at 0.3 s, a mouse at 0.6 s): wait until no new one has come for a moment.
        // Wireless ones can take longer, `ids` tells when they are there.
        let (mut known, mut since) = (Vec::new(), Instant::now());
        while Instant::now() < deadline {
            let now = mgr.ids().unwrap_or_default();
            if now != known {
                (known, since) = (now, Instant::now());
            } else if !known.is_empty() && (mgr.child.is_none() || since.elapsed() > SETTLED) {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Ok(mgr)
    }

    /// Changes whenever a device comes or goes. Much cheaper than `devices`.
    pub fn ids(&self) -> Result<Vec<u32>, RgbError> {
        let mut v = Client::connect()?.ids()?;
        v.extend(keyboard::find().map(|_| KEYBOARD));
        Ok(v)
    }

    /// Devices currently known to the server.
    pub fn devices(&self) -> Result<Vec<Device>, RgbError> {
        let mut c = Client::connect()?;
        let own = keyboard::find().map(|_| Device { index: KEYBOARD, name: keyboard::NAME.into(), kind: "Keyboard".into(), native_modes: vec!["Static".into()], zone_modes: false, played: true });
        let mut all: Vec<Device> = c
            .ids()?
            .into_iter()
            .zip(0..)
            .map(|(id, i)| {
                let d = c.controller(id)?;
                Ok(Device {
                    index: i,
                    kind: kind_name(d.kind).into(),
                    zone_modes: has_zone_modes(&d),
                    played: false,
                    name: d.name,
                    native_modes: d.modes.into_iter().map(|m| m.name).collect(),
                })
            })
            .collect::<Result<_, RgbError>>()?;
        all.extend(own);
        Ok(all)
    }

    /// Apply an effect. `brightness` is 0..=100 (scales the colors).
    pub fn apply(&self, device: u32, effect: Effect, brightness: u8) -> Result<(), RgbError> {
        self.apply_sized(device, effect, brightness, &[])
    }

    /// Like `apply`, but first sets the LED count of resizable zones (addressable headers) by zone name.
    /// Counts are clamped to the zone's limits; unknown or fixed-size zones are skipped. Without a count an
    /// addressable header has 0 LEDs and nothing lights up on it.
    pub fn apply_sized(&self, device: u32, effect: Effect, brightness: u8, sizes: &[(String, u32)]) -> Result<(), RgbError> {
        self.apply_zones(device, effect, brightness, sizes, &[])
    }

    /// Like `apply_sized`, but zones listed in `own` (matched by name, unknown names skipped) get their own effect;
    /// all other zones follow `base`. Zones with native modes (`Device::zone_modes`) run `own` natively; otherwise the
    /// whole device goes per-LED with one flat colour per zone (non-static effects reduced to their colour, cycle/rainbow to white).
    /// A listed zone that has no modes of its own on a zone-mode device just follows `base`.
    pub fn apply_zones(&self, device: u32, base: Effect, brightness: u8, sizes: &[(String, u32)], own: &[ZoneEffect]) -> Result<(), RgbError> {
        if device == KEYBOARD {
            // The side light first: the keyboard drops the picture of its keys when it is set. Its trouble must not keep the keys dark.
            let (e, b) = own.iter().find(|o| o.zone == keyboard::EDGE).map_or((base, brightness), |o| (o.effect, o.brightness));
            let side = keyboard::edge(e, b);
            return keyboard::apply(base, brightness).and(side);
        }
        let mut c = Client::connect()?;
        let (id, ctrl) = c.controller_checked(device)?;
        let own: Vec<_> = own.iter().filter_map(|o| Some((ctrl.zones.iter().position(|z| z.name == o.zone)?, o.effect, o.brightness))).collect();
        run(&mut c, id, ctrl, (base, brightness), sizes, &own, false)
    }

    /// A colour per key (order of `keyboard::KEYS`). Only for a device with `played`.
    pub fn picture(&self, device: u32, keys: &[Rgb], brightness: u8) -> Result<(), RgbError> {
        if device == KEYBOARD { keyboard::picture(keys, brightness) } else { Err(err("no single keys")) }
    }

    /// One colour on the whole device for lights that change often: LED by LED, which no device stores.
    /// False = it cannot do that, nothing was sent.
    pub fn paint(&self, device: u32, color: Rgb, brightness: u8, sizes: &[(String, u32)]) -> Result<bool, RgbError> {
        if device == KEYBOARD {
            return keyboard::play(Effect::Static(color), brightness, Duration::ZERO).map(|_| true);
        }
        let mut c = Client::connect()?;
        let (id, ctrl) = c.controller_checked(device)?;
        let ctrl = resize(&mut c, id, ctrl, sizes)?;
        let Some(p) = plan::direct(&ctrl, color, brightness) else { return Ok(false) };
        for (i, _) in ctrl.zones.iter().enumerate().filter(|(_, z)| z.active_mode != -1 && !z.modes.is_empty()) {
            c.send(id, PKT_UPDATE_ZONE_MODE, &update_zone_mode_payload(i as u32, -1, None, c.proto))?;
        }
        if ctrl.active_mode as u32 == p.mode_index {
            c.send(id, PKT_UPDATE_LEDS, &update_leds_payload(p.leds.as_deref().unwrap_or_default()))?;
        } else {
            c.set_mode(id, &p)?;
        }
        c.controller(id).map(|_| true)
    }

    /// Everything dark, zone `zone` (index from `zones`) flashes white (native flashing/breathing if the zone has it, else static white).
    /// The caller re-applies the saved state afterwards.
    pub fn identify(&self, device: u32, zone: u32) -> Result<(), RgbError> {
        if device == KEYBOARD {
            return Err(err("no zones"));
        }
        let mut c = Client::connect()?;
        let (id, ctrl) = c.controller_checked(device)?;
        if zone as usize >= ctrl.zones.len() {
            return Err(err(format!("no zone {zone}")));
        }
        let white = Effect::Breathing { color: Rgb(255, 255, 255), speed: 100 };
        run(&mut c, id, ctrl, (Effect::Off, 100), &[], &[(zone as usize, white, 100)], true)
    }

    /// Human-readable current state of a device (active mode, colors), read back from the server.
    pub fn state(&self, device: u32) -> Result<String, RgbError> {
        let ctrl = Client::connect()?.controller_checked(device)?.1;
        let m = ctrl.modes.get(ctrl.active_mode as usize).ok_or_else(|| err("active mode out of range"))?;
        Ok(format!(
            "mode={} speed={} brightness={} color_mode={} mode_colors={:?} led_colors={:?}",
            m.name, m.speed, m.brightness, m.color_mode, m.colors, ctrl.colors
        ))
    }

    /// Zones (connectors) of a device with their LED counts.
    pub fn zones(&self, device: u32) -> Result<Vec<ZoneInfo>, RgbError> {
        if device == KEYBOARD {
            let edge = ZoneInfo { index: 0, name: keyboard::EDGE.into(), kind: "linear".into(), leds_min: 16, leds_max: 16, leds_count: 16 };
            return Ok(keyboard::has_edge().then_some(edge).into_iter().collect());
        }
        let ctrl = Client::connect()?.controller_checked(device)?.1;
        Ok(zone_infos(&ctrl))
    }

    /// Set the LED count of one zone (index from `zones`); the device itself checks nothing, so stay in `leds_min..=leds_max`.
    pub fn resize_zone(&self, device: u32, zone: u32, count: u32) -> Result<(), RgbError> {
        let mut c = Client::connect()?;
        let (id, ctrl) = c.controller_checked(device)?;
        let z = ctrl.zones.get(zone as usize).ok_or_else(|| err(format!("no zone {zone}")))?;
        if count < z.leds_min || count > z.leds_max {
            return Err(err(format!("zone '{}': {count} LEDs outside {}..={}", z.name, z.leds_min, z.leds_max)));
        }
        c.send(id, PKT_RESIZE_ZONE, &resize_zone_payload(zone, count))?;
        c.controller(id).map(|_| ())
    }

    /// Full dump of a device (zones, LEDs, modes with flags) for diagnosis.
    pub fn describe(&self, device: u32) -> Result<String, RgbError> {
        let ctrl = Client::connect()?.controller_checked(device)?.1;
        Ok(plan::describe(&ctrl))
    }

    /// Stop the server we started (no-op if we only attached).
    pub fn stop(self) {}
}
