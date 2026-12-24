//! `config.txt` of the DLL (`key=value`, `#` comment) the lighting (`lights.txt`) and the app's own settings (`app.txt`).
//! Read: tolerant (bad lines ignored). Write: atomic (temp + rename), every line we do not manage
//! (comments, unknown keys, order) stays exactly as it was.

use prismglas_rgb::{Device, Effect, Rgb, ZoneInfo};
use std::ffi::OsString;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Acrylic,
    Blur,
    Clear,
    Default,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Acrylic => "acrylic",
            Mode::Blur => "blur",
            Mode::Clear => "clear",
            Mode::Default => "default",
        }
    }
    fn parse(s: &str) -> Option<Mode> {
        Some(match s.to_ascii_lowercase().as_str() {
            "acrylic" => Mode::Acrylic,
            "blur" => Mode::Blur,
            "clear" => Mode::Clear,
            "default" => Mode::Default,
            _ => return None,
        })
    }
}

/// Look of one surface: mode + tint (`alpha` = glass strength).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer {
    pub mode: Mode,
    pub rgb: [u8; 3],
    pub alpha: u8,
}

impl Default for Layer {
    /// Same defaults as the DLL: original look, black tint at 50 %.
    fn default() -> Self {
        Layer { mode: Mode::Default, rgb: [0, 0, 0], alpha: 0x80 }
    }
}

/// One look per surface; `Mode::Default` = untouched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glass {
    pub taskbar: Layer,
    pub start: Layer,
    pub search: Layer,
    pub settings: Layer,
    pub explorer: Layer,
    /// Thin line on top of the taskbar.
    pub line: bool,
    /// Battery levels in the taskbar (`battery=`, missing = on).
    pub battery: bool,
}

impl Default for Glass {
    fn default() -> Self {
        let l = Layer::default();
        Glass { taskbar: l, start: l, search: l, settings: l, explorer: l, line: false, battery: true }
    }
}

/// The search is nothing but text: the DLL never draws it weaker than this, so the app does not offer it either.
pub const SEARCH_MIN_PCT: u8 = 35;

/// "Everything at once": one choice for all five surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Original,
    Clear,
    Glass,
}

impl Look {
    pub const ALL: [Look; 3] = [Look::Original, Look::Clear, Look::Glass];

    pub fn apply(self, g: &mut Glass) {
        let acrylic = |pct: u8| Layer { mode: Mode::Acrylic, rgb: [0, 0, 0], alpha: pct_to_alpha(pct) };
        let clear = Layer { mode: Mode::Clear, ..Layer::default() };
        let (windows, menus) = match self {
            Look::Original => (Layer::default(), Layer::default()),
            // Menus lie over anything: always a little tint, or their text gets lost.
            Look::Clear => (clear, acrylic(SEARCH_MIN_PCT)),
            Look::Glass => (acrylic(60), acrylic(60)),
        };
        (g.taskbar, g.settings, g.explorer) = (windows, windows, windows);
        (g.start, g.search) = (menus, menus);
    }

    /// The look the current modes add up to (strength and colour are free); `None` = mixed.
    pub fn detect(g: &Glass) -> Option<Look> {
        let modes = |g: &Glass| [g.taskbar, g.start, g.search, g.settings, g.explorer].map(|l| l.mode);
        Look::ALL.into_iter().find(|l| {
            let mut t = *g;
            l.apply(&mut t);
            modes(g) == modes(&t)
        })
    }
}

fn parse_tint(s: &str) -> Option<[u8; 4]> {
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(u32::from_str_radix(s, 16).ok()?.to_be_bytes())
}

fn on_off(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// `(lowercase key, value)` of a `key=value` line; None for comments, blanks and junk.
fn kv(raw: &str) -> Option<(String, &str)> {
    let line = raw.trim().trim_start_matches('\u{feff}');
    if line.starts_with('#') {
        return None;
    }
    let (k, v) = line.split_once('=')?;
    let k = k.trim();
    (!k.is_empty()).then(|| (k.to_ascii_lowercase(), v.trim()))
}

const KEYS: usize = 15;
const MANAGED: [&str; KEYS] = [
    "mode", "tint", "start", "line", "battery", "start_mode", "start_tint", "search_mode", "search_tint", "settings", "settings_mode", "settings_tint",
    "explorer", "explorer_mode", "explorer_tint",
];

impl Glass {
    pub fn parse(text: &str) -> Glass {
        let (mut mode, mut tint) = ([None; 5], [None; 5]);
        let (mut start, mut settings, mut explorer) = (false, false, false);
        let mut g = Glass::default();
        for raw in text.lines() {
            let Some((k, v)) = kv(raw) else { continue };
            let surface = match k.split_once('_').map_or("", |x| x.0) {
                "" => 0,
                "start" => 1,
                "search" => 2,
                "settings" => 3,
                "explorer" => 4,
                _ => continue,
            };
            match k.rsplit('_').next().unwrap_or_default() {
                "mode" => mode[surface] = Mode::parse(v).or(mode[surface]),
                "tint" => tint[surface] = parse_tint(v).or(tint[surface]),
                "start" => start = on_off(v).unwrap_or(start),
                "settings" => settings = on_off(v).unwrap_or(settings),
                "explorer" => explorer = on_off(v).unwrap_or(explorer),
                "line" => g.line = on_off(v).unwrap_or(g.line),
                "battery" => g.battery = on_off(v).unwrap_or(g.battery),
                _ => {}
            }
        }
        // Missing keys as in the DLL: start_* follows the taskbar, search_* and settings_* follow the Start menu.
        let layer = |i: usize, base: Layer| Layer {
            mode: mode[i].unwrap_or(base.mode),
            rgb: tint[i].map_or(base.rgb, |t| [t[0], t[1], t[2]]),
            alpha: tint[i].map_or(base.alpha, |t| t[3]),
        };
        let only = |on: bool, l: Layer| if on { l } else { Layer { mode: Mode::Default, ..l } };
        g.taskbar = layer(0, Layer::default());
        let s = layer(1, g.taskbar);
        g.start = only(start, s);
        g.search = only(start, layer(2, s));
        g.settings = only(settings, layer(3, s));
        g.explorer = only(explorer, layer(4, Layer { mode: Mode::Acrylic, rgb: [0; 3], alpha: pct_to_alpha(45) }));
        if g.search.mode == Mode::Clear {
            g.search = Layer { mode: Mode::Acrylic, rgb: [0; 3], alpha: 0 };
        }
        g.search.alpha = g.search.alpha.max(pct_to_alpha(SEARCH_MIN_PCT));
        g
    }

    /// New text for the file: our keys replaced in place (appended if new), the rest of `old` untouched.
    pub fn render(&self, old: &str) -> String {
        let tint = |l: &Layer| format!("{:02X}{:02X}{:02X}{:02X}", l.rgb[0], l.rgb[1], l.rgb[2], l.alpha);
        let onoff = |b: bool| if b { "on" } else { "off" }.to_string();
        let on = |l: &Layer| l.mode != Mode::Default;
        let want: [String; KEYS] = [
            self.taskbar.mode.name().into(),
            tint(&self.taskbar),
            onoff(on(&self.start) || on(&self.search)),
            onoff(self.line),
            onoff(self.battery),
            self.start.mode.name().into(),
            tint(&self.start),
            self.search.mode.name().into(),
            tint(&self.search),
            onoff(on(&self.settings)),
            self.settings.mode.name().into(),
            tint(&self.settings),
            onoff(on(&self.explorer)),
            self.explorer.mode.name().into(),
            tint(&self.explorer),
        ];
        let mut done = [false; KEYS];
        let mut out: Vec<String> = Vec::new();
        for raw in old.lines() {
            match kv(raw).and_then(|(k, _)| MANAGED.iter().position(|m| *m == k)) {
                None => out.push(raw.to_string()),
                // First occurrence is rewritten, duplicates are dropped.
                Some(i) => {
                    if !done[i] {
                        out.push(format!("{}={}", MANAGED[i], want[i]));
                    }
                    done[i] = true;
                }
            }
        }
        if old.trim().is_empty() {
            out.push("# glasleiste config".into());
        }
        for (i, w) in want.iter().enumerate() {
            if !done[i] {
                out.push(format!("{}={w}", MANAGED[i]));
            }
        }
        out.join("\n") + "\n"
    }
}

/// 0..=100 % <-> 0..=255 alpha.
pub fn pct_to_alpha(p: u8) -> u8 {
    ((p.min(100) as u32 * 255 + 50) / 100) as u8
}
pub fn alpha_to_pct(a: u8) -> u8 {
    ((a as u32 * 100 + 127) / 255) as u8
}

pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = OsString::from(path.as_os_str());
    tmp.push(".tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Missing, unreadable or non-UTF-8 file = defaults. Never fails.
pub fn load_glass(path: &Path) -> Glass {
    std::fs::read_to_string(path).map(|t| Glass::parse(&t)).unwrap_or_default()
}

/// Re-reads the file first so keys another tool changed meanwhile survive.
pub fn save_glass(path: &Path, g: &Glass) -> std::io::Result<()> {
    let old = std::fs::read_to_string(path).unwrap_or_default();
    write_atomic(path, &g.render(&old))
}

// ---------------------------------------------------------------- lights.txt

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Off,
    Static,
    Breathing,
    Cycle,
    Rainbow,
    /// Own colour for every key (`DeviceCfg::keys`), only on a keyboard that can do it.
    Picture,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Off, Kind::Static, Kind::Breathing, Kind::Cycle, Kind::Rainbow, Kind::Picture];
    fn name(self) -> &'static str {
        match self {
            Kind::Off => "off",
            Kind::Static => "static",
            Kind::Breathing => "breathing",
            Kind::Cycle => "cycle",
            Kind::Rainbow => "rainbow",
            Kind::Picture => "picture",
        }
    }
    fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == s.to_ascii_lowercase())
    }
    pub fn uses_color(self) -> bool {
        matches!(self, Kind::Static | Kind::Breathing | Kind::Picture)
    }
    pub fn uses_speed(self) -> bool {
        matches!(self, Kind::Breathing | Kind::Cycle | Kind::Rainbow)
    }
}

/// One look: effect, color, speed, brightness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Light {
    pub kind: Kind,
    pub color: [u8; 3],
    pub speed: u8,
    pub brightness: u8,
}

impl Default for Light {
    fn default() -> Self {
        Light { kind: Kind::Static, color: [0x7C, 0x5C, 0xFF], speed: 50, brightness: 100 }
    }
}

impl Light {
    pub fn effect(&self) -> Effect {
        let color = Rgb(self.color[0], self.color[1], self.color[2]);
        let speed = self.speed;
        match self.kind {
            Kind::Off => Effect::Off,
            Kind::Static | Kind::Picture => Effect::Static(color),
            Kind::Breathing => Effect::Breathing { color, speed },
            Kind::Cycle => Effect::ColorCycle { speed },
            Kind::Rainbow => Effect::Rainbow { speed },
        }
    }

    /// `static|7C5CFF|50|100`; bad parts keep their default.
    fn parse<'a>(mut f: impl Iterator<Item = &'a str>) -> Option<Light> {
        let mut l = Light { kind: Kind::parse(f.next()?)?, ..Light::default() };
        if let Some(c) = f.next().and_then(|v| parse_tint(&format!("{v}FF"))) {
            l.color = [c[0], c[1], c[2]];
        }
        let mut pct = |d: u8| f.next().and_then(|v| v.parse::<u32>().ok()).map_or(d, |v| v.min(100) as u8);
        l.speed = pct(l.speed);
        l.brightness = pct(l.brightness);
        Some(l)
    }

    fn text(&self) -> String {
        let [r, g, b] = self.color;
        format!("{}|{r:02X}{g:02X}{b:02X}|{}|{}", self.kind.name(), self.speed, self.brightness)
    }
}

/// Where a connector shines in the case picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Top,
    Rear,
    Cooler,
    Memory,
    Graphics,
    Front,
    Bottom,
}

impl Place {
    pub const ALL: [Place; 7] = [Place::Top, Place::Rear, Place::Cooler, Place::Memory, Place::Graphics, Place::Front, Place::Bottom];
    fn name(self) -> &'static str {
        match self {
            Place::Top => "top",
            Place::Rear => "rear",
            Place::Cooler => "cooler",
            Place::Memory => "memory",
            Place::Graphics => "graphics",
            Place::Front => "front",
            Place::Bottom => "bottom",
        }
    }
}

/// One connector of a device; nothing set = not configured yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ZoneCfg {
    pub name: String,
    /// LED count of an addressable connector. Missing = `DEFAULT_LEDS`.
    pub leds: Option<u32>,
    pub place: Option<Place>,
    /// Own look; `None` = like the device.
    pub own: Option<Light>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceCfg {
    /// Name, from the second device with the same name on with " #2" (two memory sticks).
    pub key: String,
    pub light: Light,
    pub zones: Vec<ZoneCfg>,
    /// Painted keys, in the order of `prismglas_rgb::keyboard::KEYS`. Kept while another effect is on.
    pub keys: Vec<[u8; 3]>,
}

/// More would not be a keyboard.
const MAX_KEYS: usize = 256;

/// `FF0000000000...`, six digits per key. Anything else = nothing painted.
fn parse_keys(s: &str) -> Vec<[u8; 3]> {
    if s.len() % 6 != 0 || s.len() > MAX_KEYS * 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Vec::new();
    }
    s.as_bytes().as_chunks::<6>().0.iter().map(|c| std::array::from_fn(|i| std::str::from_utf8(&c[2 * i..2 * i + 2]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0))).collect()
}

impl DeviceCfg {
    pub fn zone(&self, name: &str) -> Option<&ZoneCfg> {
        self.zones.iter().find(|z| z.name == name)
    }

    pub fn zone_mut(&mut self, name: &str) -> &mut ZoneCfg {
        let i = self.zones.iter().position(|z| z.name == name).unwrap_or_else(|| {
            self.zones.push(ZoneCfg { name: name.into(), ..ZoneCfg::default() });
            self.zones.len() - 1
        });
        &mut self.zones[i]
    }

    /// LED count of one connector as saved (or the default).
    pub fn leds_of(&self, zone: &str) -> u32 {
        self.zone(zone).and_then(|z| z.leds).unwrap_or(DEFAULT_LEDS)
    }

    /// Counts to send for the resizable zones of a device (clamped to the device's limits).
    pub fn sizes_for(&self, zones: &[ZoneInfo]) -> Vec<(String, u32)> {
        zones.iter().filter(|z| z.resizable()).map(|z| (z.name.clone(), self.leds_of(&z.name).clamp(z.leds_min, z.leds_max))).collect()
    }

    /// What a connector shows: its own look or that of the device.
    pub fn light_of(&self, zone: &str) -> Light {
        self.zone(zone).and_then(|z| z.own).unwrap_or(self.light)
    }
}

/// Last lighting choice, kept for `--apply` at logon. Holds only devices the user has set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RgbState {
    pub devices: Vec<DeviceCfg>,
}

/// Count for an addressable header nobody configured yet (one LED strip).
pub const DEFAULT_LEDS: u32 = 30;

pub(crate) use prismglas_fan::state::json_get;

/// Keys for a device list, in its order.
pub fn device_keys(devs: &[Device]) -> Vec<String> {
    devs.iter()
        .enumerate()
        .map(|(i, d)| match devs[..i].iter().filter(|e| e.name == d.name).count() {
            0 => field(&d.name),
            n => format!("{} #{}", field(&d.name), n + 1),
        })
        .collect()
}

/// Names come from the hardware; `|` and line breaks would break the file format.
fn field(s: &str) -> String {
    s.chars().map(|c| if c == '|' || c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string()
}

impl RgbState {
    pub fn device(&self, key: &str) -> Option<&DeviceCfg> {
        self.devices.iter().find(|d| d.key == key)
    }

    pub fn device_mut(&mut self, key: &str) -> &mut DeviceCfg {
        let i = self.devices.iter().position(|d| d.key == key).unwrap_or_else(|| {
            self.devices.push(DeviceCfg { key: key.into(), ..DeviceCfg::default() });
            self.devices.len() - 1
        });
        &mut self.devices[i]
    }

    /// `device=<name>|<look>`, then `zone=<name>|<leds>|<place>|<own look>` per connector of it. Bad lines are skipped.
    pub fn parse(text: &str) -> RgbState {
        let mut s = RgbState::default();
        for line in text.lines() {
            let Some((k, v)) = line.trim().split_once('=') else { continue };
            let mut f = v.split('|');
            let name = f.next().unwrap_or_default().to_string();
            match (k, s.devices.last_mut()) {
                _ if name.is_empty() => {}
                ("device", _) => s.devices.push(DeviceCfg { key: name, light: Light::parse(f).unwrap_or_default(), zones: Vec::new(), keys: Vec::new() }),
                ("keys", Some(d)) => d.keys = parse_keys(&name),
                ("zone", Some(d)) => {
                    let leds = f.next().and_then(|v| v.parse().ok());
                    let place = f.next().and_then(|v| Place::ALL.into_iter().find(|p| p.name() == v));
                    d.zones.push(ZoneCfg { name, leds, place, own: Light::parse(f) });
                }
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        let mut o = String::new();
        for d in &self.devices {
            o += &format!("device={}|{}\n", d.key, d.light.text());
            if !d.keys.is_empty() {
                o += &format!("keys={}\n", d.keys.iter().map(|[r, g, b]| format!("{r:02X}{g:02X}{b:02X}")).collect::<String>());
            }
            for z in &d.zones {
                let leds = z.leds.map(|n| n.to_string()).unwrap_or_default();
                o += &format!("zone={}|{leds}|{}|{}\n", z.name, z.place.map_or("", Place::name), z.own.map(|l| l.text()).unwrap_or_default());
            }
        }
        o
    }

    /// `rgb.json` of version 0.1: one device, one look.
    fn parse_v1(text: &str) -> Option<RgbState> {
        let get = |k: &str| json_get(text, k);
        let parts = [get("effect")?, get("color").unwrap_or_default(), get("speed").unwrap_or_default(), get("brightness").unwrap_or_default()];
        let mut d = DeviceCfg { key: field(&get("device_name")?), light: Light::parse(parts.iter().map(String::as_str))?, zones: Vec::new(), keys: Vec::new() };
        for (n, c) in get("zone_leds").unwrap_or_default().split(',').filter_map(|e| e.split_once('=')) {
            d.zone_mut(n.trim()).leds = c.trim().parse().ok();
        }
        Some(RgbState { devices: vec![d] })
    }
}

/// `None` = no saved state. Without `path` the file of version 0.1 next to it is read.
pub fn load_rgb(path: &Path) -> Option<RgbState> {
    match std::fs::read_to_string(path) {
        Ok(t) => Some(RgbState::parse(&t)),
        Err(_) => RgbState::parse_v1(&std::fs::read_to_string(path.with_file_name("rgb.json")).ok()?),
    }
}

pub fn save_rgb(path: &Path, s: &RgbState) -> std::io::Result<()> {
    write_atomic(path, &s.to_text())
}

// ---------------------------------------------------------------- app.txt

/// Tiles of the control center, in the order they are offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Widget {
    Profiles,
    Games,
    Learn,
    Usage,
    Temp,
    Cpu,
    Memory,
    Gpu,
    Space,
    Fans,
    Network,
    Programs,
    Disks,
    Batteries,
    Pc,
}

impl Widget {
    pub const ALL: [Widget; 15] = [Widget::Profiles, Widget::Games, Widget::Learn, Widget::Cpu, Widget::Memory, Widget::Gpu, Widget::Usage, Widget::Temp, Widget::Space, Widget::Fans, Widget::Network, Widget::Programs, Widget::Disks, Widget::Batteries, Widget::Pc];
    /// Shown until the user picks: without the three that are for the curious.
    pub const DEFAULT: [Widget; 13] = [Widget::Profiles, Widget::Games, Widget::Learn, Widget::Cpu, Widget::Memory, Widget::Gpu, Widget::Usage, Widget::Temp, Widget::Space, Widget::Network, Widget::Disks, Widget::Batteries, Widget::Pc];

    pub fn key(self) -> &'static str {
        match self {
            Widget::Profiles => "profiles",
            Widget::Games => "games",
            Widget::Learn => "learn",
            Widget::Usage => "usage",
            Widget::Temp => "temp",
            Widget::Cpu => "cpu",
            Widget::Memory => "memory",
            Widget::Gpu => "gpu",
            Widget::Space => "space",
            Widget::Fans => "fans",
            Widget::Network => "network",
            Widget::Programs => "programs",
            Widget::Disks => "disks",
            Widget::Batteries => "batteries",
            Widget::Pc => "pc",
        }
    }
}

/// What the lights follow by themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Follow {
    Off,
    /// The game that is running.
    Game,
    /// Always what is on the screen.
    Screen,
}

impl Follow {
    pub const ALL: [Follow; 3] = [Follow::Off, Follow::Game, Follow::Screen];
    fn name(self) -> &'static str {
        match self {
            Follow::Off => "off",
            Follow::Game => "game",
            Follow::Screen => "screen",
        }
    }
}

/// Settings of the app itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub german: bool,
    /// Look for a new version when the app opens.
    pub updates: bool,
    pub light: bool,
    /// The lights stay on while the PC is off or asleep. The starter (`glasleiste`) reads this line too.
    pub keep_lights: bool,
    /// The user wants the starter at login. Off = Home does not remind again.
    pub autostart: bool,
    /// The last search found nothing to light: no Lighting tab.
    pub no_lights: bool,
    /// Water cooling instead of a fan on the processor, for the case picture.
    pub aio: bool,
    /// The lights change by themselves. The starter reads this line too.
    pub follow: Follow,
    /// The tray program writes down what uses the processor and the memory.
    pub usage: bool,
    /// Version whose news were shown last, empty on the first start.
    pub seen: String,
    /// Control center tiles that are on, top to bottom.
    pub widgets: Vec<Widget>,
}

impl Prefs {
    pub fn load(path: &Path) -> Prefs {
        let t = std::fs::read_to_string(path).unwrap_or_default().to_ascii_lowercase();
        let has = |s: &str| t.lines().any(|l| l.trim() == s);
        let widgets = t.lines().find_map(|l| l.trim().strip_prefix("widgets=")).map_or_else(
            || Widget::DEFAULT.to_vec(),
            |v| {
                let mut out = Vec::new();
                for w in v.split(',').filter_map(|k| Widget::ALL.into_iter().find(|w| w.key() == k.trim())) {
                    if !out.contains(&w) {
                        out.push(w);
                    }
                }
                out
            },
        );
        let seen = t.lines().find_map(|l| l.trim().strip_prefix("seen=")).unwrap_or_default().to_string();
        Prefs { german: has("lang=de"), updates: !has("updates=off"), light: has("theme=light"), keep_lights: has("lights_when_off=on"), autostart: !has("autostart=off"), no_lights: has("lights=none"), aio: has("cooler=water"), follow: Follow::ALL.into_iter().find(|f| has(&format!("lights_follow={}", f.name()))).unwrap_or(Follow::Off), usage: !has("usage=off"), seen, widgets }
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let widgets: Vec<&str> = self.widgets.iter().map(|w| w.key()).collect();
        let (lang, updates) = (if self.german { "de" } else { "en" }, if self.updates { "on" } else { "off" });
        let theme = if self.light { "light" } else { "dark" };
        let keep = if self.keep_lights { "on" } else { "off" };
        let autostart = if self.autostart { "on" } else { "off" };
        let lights = if self.no_lights { "none" } else { "on" };
        let cooler = if self.aio { "water" } else { "fan" };
        write_atomic(path, &format!("lang={lang}\nupdates={updates}\ntheme={theme}\nlights_when_off={keep}\nautostart={autostart}\nlights={lights}\ncooler={cooler}\nlights_follow={}\nusage={}\nseen={}\nwidgets={}\n", self.follow.name(), if self.usage { "on" } else { "off" }, self.seen, widgets.join(",")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("prismglas-app-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("config.txt")
    }

    #[test]
    fn fallback_chain() {
        let g = Glass::parse("mode=acrylic\ntint=11223388\nstart=on\n");
        assert_eq!((g.start, g.search), (g.taskbar, g.taskbar));
        assert_eq!((g.settings.mode, g.explorer.mode), (Mode::Default, Mode::Default));
        let g = Glass::parse("mode=acrylic\ntint=11223344\nstart=on\nstart_mode=clear\nsearch_mode=acrylic\nsearch_tint=AABBCCDD\n");
        assert_eq!(g.start, Layer { mode: Mode::Clear, rgb: [0x11, 0x22, 0x33], alpha: 0x44 });
        assert_eq!(g.search, Layer { mode: Mode::Acrylic, rgb: [0xAA, 0xBB, 0xCC], alpha: 0xDD });
        // Switched off in the file = original, whatever the other keys say.
        let g = Glass::parse("start=off\nstart_mode=clear\nsearch_mode=acrylic\nsettings_mode=clear\nexplorer_mode=clear\n");
        assert_eq!([g.start.mode, g.search.mode, g.settings.mode, g.explorer.mode], [Mode::Default; 4]);
        assert_eq!(Glass::parse("explorer=on").explorer.mode, Mode::Acrylic, "files of older versions");
    }

    #[test]
    fn search_is_always_readable() {
        for t in ["mode=clear\nstart=on", "start=on\nstart_mode=acrylic\nstart_tint=00000000", "start=on\nsearch_mode=clear"] {
            let s = Glass::parse(t).search;
            assert!(s.mode == Mode::Acrylic && alpha_to_pct(s.alpha) >= SEARCH_MIN_PCT, "{t}: {s:?}");
        }
    }

    #[test]
    fn roundtrip_keeps_comments_and_unknown_keys() {
        let p = tmp("roundtrip");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "# mine\nmode=blur\nblur=2.5\nfoo = bar\nstart=off\nMODE=clear\n# end\n").unwrap();
        let mut g = load_glass(&p);
        assert_eq!(g.taskbar.mode, Mode::Clear);
        g.taskbar.mode = Mode::Acrylic;
        g.search = Layer { mode: Mode::Acrylic, rgb: [1, 2, 3], alpha: 200 };
        g.explorer.mode = Mode::Clear;
        save_glass(&p, &g).unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(t.starts_with("# mine\nmode=acrylic\nblur=2.5\nfoo = bar\nstart=on\n# end\n"), "{t}"); // search alone needs start=on
        for line in ["battery=on", "start_mode=default", "search_mode=acrylic", "search_tint=010203C8", "settings=off", "explorer=on", "explorer_mode=clear"] {
            assert!(t.lines().any(|l| l == line), "{line} missing in {t}");
        }
        assert_eq!(t.matches("\nmode=").count(), 1, "{t}");
        assert_eq!(load_glass(&p), g);
        assert!(!p.with_file_name("config.txt.tmp").exists());
    }

    #[test]
    fn missing_and_broken_files() {
        assert_eq!(load_glass(&tmp("missing")), Glass::default());
        let g = Glass::parse("\u{feff}garbage\nmode=glass\ntint=12\nstart=maybe\n=\n\0\0\nstart_mode=zzz\nmode=clear\n");
        assert_eq!(g.taskbar.mode, Mode::Clear);
        assert_eq!((g.taskbar.alpha, g.start.mode), (0x80, Mode::Default));
        let p = tmp("binary");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, [0xff, 0xfe, 0x00, 0x80]).unwrap();
        assert_eq!(load_glass(&p), Glass::default());
        // new file gets a header and all managed keys
        let t = Glass::default().render("");
        assert!(t.starts_with("# glasleiste config\nmode=default\ntint=00000080\n") && t.contains("explorer=off\n"), "{t}");
    }

    #[test]
    fn percent_alpha_mapping() {
        assert_eq!((pct_to_alpha(0), pct_to_alpha(100), pct_to_alpha(200)), (0, 255, 255));
        assert_eq!((alpha_to_pct(0), alpha_to_pct(255), alpha_to_pct(0x80)), (0, 100, 50));
        for p in 0..=100 {
            assert_eq!(alpha_to_pct(pct_to_alpha(p)), p);
        }
    }

    #[test]
    fn lights_roundtrip_and_tolerance() {
        let own = Light { kind: Kind::Rainbow, color: [1, 2, 255], speed: 70, brightness: 30 };
        let mut s = RgbState::default();
        let d = s.device_mut("B760 GAMING X DDR4");
        d.light.kind = Kind::Off;
        *d.zone_mut("D_LED1") = ZoneCfg { name: "D_LED1".into(), leds: Some(24), place: Some(Place::Front), own: Some(own) };
        d.zone_mut("LED_C1").place = Some(Place::Top);
        s.device_mut("RAM #2");
        s.device_mut("SKILLER SGK25").keys = vec![[1, 2, 255], [0, 0, 0]];
        s.device_mut("SKILLER SGK25").light.kind = Kind::Picture;
        assert_eq!(RgbState::parse(&s.to_text()), s);
        for bad in ["12345", "GG0000", "é0000"] {
            assert!(RgbState::parse(&format!("device=K|picture\nkeys={bad}\n")).devices[0].keys.is_empty(), "{bad}");
        }
        let d = s.device("B760 GAMING X DDR4").unwrap();
        assert_eq!((d.light_of("D_LED1"), d.light_of("LED_C1").kind), (own, Kind::Off));
        let t = RgbState::parse("zone=lost|1\njunk\ndevice=A|breathing|FF0000|900\nzone=Z|x|moon|nope\ndevice=\n");
        assert_eq!((t.devices.len(), t.devices[0].light.speed, t.devices[0].light.color), (1, 100, [255, 0, 0]));
        assert_eq!(t.devices[0].zones, vec![ZoneCfg { name: "Z".into(), ..ZoneCfg::default() }]);
        assert_eq!(t.devices[0].light.effect(), Effect::Breathing { color: Rgb(255, 0, 0), speed: 100 });
    }

    #[test]
    fn version_1_file_is_taken_over() {
        let p = tmp("v1").with_file_name("lights.txt");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        assert_eq!(load_rgb(&p), None);
        std::fs::write(p.with_file_name("rgb.json"), "{\"device_index\":0,\"device_name\":\"B760\",\"effect\":\"breathing\",\"color\":\"0102FF\",\"speed\":70,\"brightness\":30,\"zone_leds\":\"D_LED1=24,junk,D_LED2=0\"}\n").unwrap();
        let s = load_rgb(&p).unwrap();
        let d = s.device("B760").unwrap();
        assert_eq!(d.light, Light { kind: Kind::Breathing, color: [1, 2, 255], speed: 70, brightness: 30 });
        assert_eq!((d.leds_of("D_LED1"), d.leds_of("D_LED2"), d.leds_of("D_LED3")), (24, 0, DEFAULT_LEDS));
        save_rgb(&p, &s).unwrap();
        assert_eq!(load_rgb(&p), Some(s));
    }

    #[test]
    fn counts_and_keys() {
        let z = |n: &str, min, max| ZoneInfo { index: 0, name: n.into(), kind: "linear".into(), leds_min: min, leds_max: max, leds_count: 0 };
        let d = RgbState::parse("device=A|static\nzone=D_LED1|24").devices.remove(0);
        // default 30 clamped to 20, fixed zone skipped
        assert_eq!(d.sizes_for(&[z("D_LED1", 0, 1024), z("D_LED2", 0, 20), z("LED_C1", 1, 1)]), vec![("D_LED1".to_string(), 24), ("D_LED2".to_string(), 20)]);
        let dev = |i, n: &str| Device { index: i, name: n.into(), kind: "Other".into(), native_modes: vec![], zone_modes: false, played: false };
        assert_eq!(device_keys(&[dev(0, "RAM"), dev(1, "A|B"), dev(2, "RAM")]), ["RAM", "A B", "RAM #2"]);
    }

    #[test]
    fn prefs_default_to_english() {
        let p = tmp("prefs");
        assert_eq!(Prefs::load(&p), Prefs { german: false, updates: true, light: false, keep_lights: false, autostart: true, no_lights: false, aio: false, follow: Follow::Off, usage: true, seen: String::new(), widgets: Widget::DEFAULT.to_vec() });
        let g = Prefs { german: true, updates: false, light: true, keep_lights: true, autostart: false, no_lights: true, aio: true, follow: Follow::Game, usage: false, seen: "0.5.0".into(), widgets: vec![Widget::Network, Widget::Temp] };
        g.save(&p).unwrap();
        assert_eq!(Prefs::load(&p), g);
    }

    #[test]
    fn looks_apply_detect_and_survive_the_file() {
        assert_eq!(Look::detect(&Glass::default()), Some(Look::Original), "a fresh install is Original");
        for look in Look::ALL {
            let mut g = Glass { line: true, ..Glass::default() };
            look.apply(&mut g);
            assert_eq!(Look::detect(&g), Some(look));
            let back = Glass::parse(&g.render(""));
            assert_eq!(Look::detect(&back), Some(look), "after save and load: {look:?}");
            assert!(back.line, "other settings stay");
        }
        let mut g = Glass::default();
        Look::Glass.apply(&mut g);
        assert_eq!(g.taskbar, Layer { mode: Mode::Acrylic, rgb: [0; 3], alpha: pct_to_alpha(60) });
        Look::Clear.apply(&mut g);
        assert_eq!((g.taskbar.mode, g.start.mode, g.explorer.mode), (Mode::Clear, Mode::Acrylic, Mode::Clear));
        // mixed values: nothing selected
        for f in [|g: &mut Glass| g.taskbar.mode = Mode::Acrylic, |g: &mut Glass| g.start.mode = Mode::Clear, |g: &mut Glass| g.explorer.mode = Mode::Default] {
            let mut m = g;
            f(&mut m);
            assert_eq!(Look::detect(&m), None);
        }
    }
}
