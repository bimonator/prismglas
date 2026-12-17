//! `config.txt` of the DLL (`key=value`, `#` comment) and the small `rgb.json`.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glass {
    pub taskbar: Layer,
    pub start: Layer,
    pub search: Layer,
    pub settings: Layer,
    /// Main switch for Start menu + search (`start=`).
    pub start_on: bool,
    /// No `search_*` keys: the search looks like the Start menu.
    pub search_follows: bool,
    /// No `settings_*` keys: the Settings window looks like the Start menu.
    pub settings_follows: bool,
    /// Switch for the Windows Settings window (`settings=`).
    pub settings_on: bool,
    /// File Explorer windows: glass tab strip and address bar (`explorer=`), no own look.
    pub explorer_on: bool,
    pub line: bool,
    /// `battery=` is not shown in the GUI; the value is only kept (missing = on).
    pub battery: bool,
}

impl Default for Glass {
    fn default() -> Self {
        let l = Layer::default();
        Glass { taskbar: l, start: l, search: l, settings: l, start_on: false, search_follows: true, settings_follows: true, settings_on: false, explorer_on: false, line: false, battery: true }
    }
}

/// "Everything at once": one choice for taskbar, Start menu (with search), Settings window and File Explorer.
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
        let (taskbar, rest, on) = match self {
            Look::Original => (Layer::default(), Layer::default(), false),
            Look::Clear => (Layer { mode: Mode::Clear, ..Layer::default() }, acrylic(30), true),
            Look::Glass => (acrylic(60), acrylic(60), true),
        };
        g.taskbar = taskbar;
        (g.start, g.search, g.settings) = (rest, rest, rest);
        (g.search_follows, g.settings_follows) = (true, true);
        (g.start_on, g.settings_on, g.explorer_on) = (on, on, on);
    }

    /// The look the current values add up to; `None` = mixed. Surfaces that are switched off do not count.
    pub fn detect(g: &Glass) -> Option<Look> {
        let eq = |a: &Layer, b: &Layer| a.mode == b.mode && (matches!(a.mode, Mode::Default | Mode::Clear) || (a.rgb, a.alpha) == (b.rgb, b.alpha));
        let (search, settings) = (if g.search_follows { g.start } else { g.search }, if g.settings_follows { g.start } else { g.settings });
        Look::ALL.into_iter().find(|l| {
            let mut t = *g;
            l.apply(&mut t);
            (g.start_on, g.settings_on, g.explorer_on) == (t.start_on, t.settings_on, t.explorer_on)
                && eq(&g.taskbar, &t.taskbar)
                && (!g.start_on || (eq(&g.start, &t.start) && eq(&search, &t.search)))
                && (!g.settings_on || eq(&settings, &t.settings))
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

const MANAGED: [&str; 13] = [
    "mode", "tint", "start", "line", "battery", "start_mode", "start_tint", "search_mode", "search_tint", "settings", "settings_mode", "settings_tint", "explorer",
];

impl Glass {
    pub fn parse(text: &str) -> Glass {
        let mut g = Glass::default();
        let (mut start_mode, mut start_tint, mut search_mode, mut search_tint) = (None, None, None, None);
        let (mut settings_mode, mut settings_tint) = (None, None);
        for raw in text.lines() {
            let Some((k, v)) = kv(raw) else { continue };
            match k.as_str() {
                "mode" => g.taskbar.mode = Mode::parse(v).unwrap_or(g.taskbar.mode),
                "tint" => {
                    if let Some([r, gr, b, a]) = parse_tint(v) {
                        (g.taskbar.rgb, g.taskbar.alpha) = ([r, gr, b], a);
                    }
                }
                "start" => g.start_on = on_off(v).unwrap_or(g.start_on),
                "line" => g.line = on_off(v).unwrap_or(g.line),
                "battery" => g.battery = on_off(v).unwrap_or(g.battery),
                "settings" => g.settings_on = on_off(v).unwrap_or(g.settings_on),
                "explorer" => g.explorer_on = on_off(v).unwrap_or(g.explorer_on),
                "settings_mode" => settings_mode = Mode::parse(v).or(settings_mode),
                "settings_tint" => settings_tint = parse_tint(v).or(settings_tint),
                "start_mode" => start_mode = Mode::parse(v).or(start_mode),
                "start_tint" => start_tint = parse_tint(v).or(start_tint),
                "search_mode" => search_mode = Mode::parse(v).or(search_mode),
                "search_tint" => search_tint = parse_tint(v).or(search_tint),
                _ => {}
            }
        }
        // Missing start_* follows the taskbar, missing search_* follows the Start menu.
        let layer = |base: Layer, m: Option<Mode>, t: Option<[u8; 4]>| Layer {
            mode: m.unwrap_or(base.mode),
            rgb: t.map_or(base.rgb, |t| [t[0], t[1], t[2]]),
            alpha: t.map_or(base.alpha, |t| t[3]),
        };
        g.start = layer(g.taskbar, start_mode, start_tint);
        g.search = layer(g.start, search_mode, search_tint);
        g.search_follows = search_mode.is_none() && search_tint.is_none();
        g.settings = layer(g.start, settings_mode, settings_tint);
        g.settings_follows = settings_mode.is_none() && settings_tint.is_none();
        g
    }

    /// New text for the file: our keys replaced in place (appended if new), the rest of `old` untouched.
    pub fn render(&self, old: &str) -> String {
        let tint = |l: &Layer| format!("{:02X}{:02X}{:02X}{:02X}", l.rgb[0], l.rgb[1], l.rgb[2], l.alpha);
        let onoff = |b: bool| if b { "on" } else { "off" }.to_string();
        let s = (!self.search_follows).then_some(&self.search);
        let t = (!self.settings_follows).then_some(&self.settings);
        let want: [Option<String>; 13] = [
            Some(self.taskbar.mode.name().into()),
            Some(tint(&self.taskbar)),
            Some(onoff(self.start_on)),
            Some(onoff(self.line)),
            Some(onoff(self.battery)),
            Some(self.start.mode.name().into()),
            Some(tint(&self.start)),
            s.map(|l| l.mode.name().into()),
            s.map(tint),
            Some(onoff(self.settings_on)),
            t.map(|l| l.mode.name().into()),
            t.map(tint),
            Some(onoff(self.explorer_on)),
        ];
        let mut done = [false; 13];
        let mut out: Vec<String> = Vec::new();
        for raw in old.lines() {
            match kv(raw).and_then(|(k, _)| MANAGED.iter().position(|m| *m == k)) {
                None => out.push(raw.to_string()),
                // First occurrence is rewritten, duplicates and no-longer-wanted keys are dropped.
                Some(i) => {
                    if let (Some(v), false) = (&want[i], done[i]) {
                        out.push(format!("{}={v}", MANAGED[i]));
                    }
                    done[i] = true;
                }
            }
        }
        if old.trim().is_empty() {
            out.push("# glasleiste config".into());
        }
        for (i, w) in want.iter().enumerate() {
            if let (Some(v), false) = (w, done[i]) {
                out.push(format!("{}={v}", MANAGED[i]));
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

// ---------------------------------------------------------------- rgb.json

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Off,
    Static,
    Breathing,
    Cycle,
    Rainbow,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Off, Kind::Static, Kind::Breathing, Kind::Cycle, Kind::Rainbow];
    fn name(self) -> &'static str {
        match self {
            Kind::Off => "off",
            Kind::Static => "static",
            Kind::Breathing => "breathing",
            Kind::Cycle => "cycle",
            Kind::Rainbow => "rainbow",
        }
    }
    fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == s.to_ascii_lowercase())
    }
    pub fn uses_color(self) -> bool {
        matches!(self, Kind::Static | Kind::Breathing)
    }
    pub fn uses_speed(self) -> bool {
        matches!(self, Kind::Breathing | Kind::Cycle | Kind::Rainbow)
    }
}

/// Last lighting choice, kept for `--apply` at logon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbState {
    pub device_index: u32,
    pub device_name: String,
    pub kind: Kind,
    pub color: [u8; 3],
    pub speed: u8,
    pub brightness: u8,
    /// LED count per addressable connector (zone name -> count). Missing = `DEFAULT_LEDS`.
    pub zone_leds: Vec<(String, u32)>,
}

/// Count for an addressable header nobody configured yet (one LED strip).
pub const DEFAULT_LEDS: u32 = 30;

impl Default for RgbState {
    fn default() -> Self {
        RgbState { device_index: 0, device_name: String::new(), kind: Kind::Static, color: [0x7C, 0x5C, 0xFF], speed: 50, brightness: 100, zone_leds: Vec::new() }
    }
}

pub(crate) use prismglas_fan::state::{json_get, json_str};

impl RgbState {
    pub fn parse(text: &str) -> RgbState {
        let mut s = RgbState::default();
        let num = |k: &str| json_get(text, k).and_then(|v| v.parse::<u32>().ok());
        s.device_index = num("device_index").unwrap_or(s.device_index);
        s.device_name = json_get(text, "device_name").unwrap_or(s.device_name);
        s.kind = json_get(text, "effect").and_then(|v| Kind::parse(&v)).unwrap_or(s.kind);
        if let Some(c) = json_get(text, "color").and_then(|v| parse_tint(&format!("{}FF", v.trim_start_matches('#')))) {
            s.color = [c[0], c[1], c[2]];
        }
        s.speed = num("speed").map_or(s.speed, |v| v.min(100) as u8);
        s.brightness = num("brightness").map_or(s.brightness, |v| v.min(100) as u8);
        // "D_LED1=24,D_LED2=30"; bad entries are skipped.
        s.zone_leds = json_get(text, "zone_leds")
            .map(|v| v.split(',').filter_map(|e| e.split_once('=')).filter_map(|(n, c)| Some((n.trim().to_string(), c.trim().parse().ok()?))).collect())
            .unwrap_or_default();
        s
    }

    pub fn to_text(&self) -> String {
        let [r, g, b] = self.color;
        format!(
            "{{\"device_index\":{},\"device_name\":{},\"effect\":\"{}\",\"color\":\"{r:02X}{g:02X}{b:02X}\",\"speed\":{},\"brightness\":{},\"zone_leds\":{}}}\n",
            self.device_index,
            json_str(&self.device_name),
            self.kind.name(),
            self.speed,
            self.brightness,
            json_str(&self.zone_leds.iter().map(|(n, c)| format!("{n}={c}")).collect::<Vec<_>>().join(","))
        )
    }

    /// LED count of one connector as saved (or the default).
    pub fn leds_of(&self, zone: &str) -> u32 {
        self.zone_leds.iter().find(|(n, _)| n == zone).map_or(DEFAULT_LEDS, |e| e.1)
    }

    pub fn set_leds(&mut self, zone: &str, count: u32) {
        match self.zone_leds.iter_mut().find(|(n, _)| n == zone) {
            Some(e) => e.1 = count,
            None => self.zone_leds.push((zone.to_string(), count)),
        }
    }

    /// Counts to send for the resizable zones of a device (clamped to the device's limits).
    pub fn sizes_for(&self, zones: &[ZoneInfo]) -> Vec<(String, u32)> {
        zones.iter().filter(|z| z.resizable()).map(|z| (z.name.clone(), self.leds_of(&z.name).clamp(z.leds_min, z.leds_max))).collect()
    }

    pub fn effect(&self) -> Effect {
        let color = Rgb(self.color[0], self.color[1], self.color[2]);
        let speed = self.speed;
        match self.kind {
            Kind::Off => Effect::Off,
            Kind::Static => Effect::Static(color),
            Kind::Breathing => Effect::Breathing { color, speed },
            Kind::Cycle => Effect::ColorCycle { speed },
            Kind::Rainbow => Effect::Rainbow { speed },
        }
    }

    /// Device by saved name (the index can shift when hardware changes), else by saved index.
    pub fn resolve(&self, devs: &[Device]) -> Option<u32> {
        devs.iter()
            .find(|d| !self.device_name.is_empty() && d.name == self.device_name)
            .or_else(|| devs.iter().find(|d| d.index == self.device_index))
            .map(|d| d.index)
    }
}

/// `None` = no saved state (file missing/unreadable).
pub fn load_rgb(path: &Path) -> Option<RgbState> {
    std::fs::read_to_string(path).ok().map(|t| RgbState::parse(&t))
}

pub fn save_rgb(path: &Path, s: &RgbState) -> std::io::Result<()> {
    write_atomic(path, &s.to_text())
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
        let g = Glass::parse("mode=acrylic\ntint=11223344\nstart=on\n");
        assert_eq!(g.start, g.taskbar);
        assert_eq!(g.search, g.taskbar);
        assert!(g.search_follows && g.start_on);
        let g = Glass::parse("mode=acrylic\ntint=11223344\nstart_mode=clear\nsearch_tint=AABBCCDD\n");
        assert_eq!((g.start.mode, g.start.rgb, g.start.alpha), (Mode::Clear, [0x11, 0x22, 0x33], 0x44));
        assert_eq!((g.search.mode, g.search.rgb, g.search.alpha), (Mode::Clear, [0xAA, 0xBB, 0xCC], 0xDD));
        assert!(!g.search_follows);
    }

    #[test]
    fn roundtrip_keeps_comments_and_unknown_keys() {
        let p = tmp("roundtrip");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "# mine\nmode=blur\nblur=2.5\nfoo = bar\nstart=off\nMODE=clear\n# end\n").unwrap();
        let mut g = load_glass(&p);
        assert_eq!(g.taskbar.mode, Mode::Clear);
        g.taskbar.mode = Mode::Acrylic;
        g.start_on = true;
        g.search_follows = false;
        g.search = Layer { mode: Mode::Clear, rgb: [1, 2, 3], alpha: 4 };
        save_glass(&p, &g).unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(t.starts_with("# mine\nmode=acrylic\nblur=2.5\nfoo = bar\nstart=on\n# end\n"), "{t}");
        assert!(t.contains("battery=on\n"), "{t}"); // missing = on
        assert!(t.contains("settings=off\n") && !t.contains("settings_"), "{t}");
        assert!(t.contains("search_mode=clear\n") && t.contains("search_tint=01020304\n"), "{t}");
        assert_eq!(t.matches("mode=").count(), 3, "{t}"); // mode, start_mode, search_mode
        assert_eq!(load_glass(&p), g);
        assert!(!p.with_file_name("config.txt.tmp").exists());
        // search follows again: keys disappear
        g.search_follows = true;
        save_glass(&p, &g).unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(!t.contains("search_"), "{t}");
        assert!(t.contains("# mine\n") && t.contains("foo = bar\n"));
    }

    #[test]
    fn settings_keys_and_battery_kept() {
        let g = Glass::parse("start_mode=clear\nbattery=off\nsettings=on\n");
        assert!(g.settings_on && g.settings_follows && !g.battery);
        assert_eq!(g.settings, g.start);
        let g = Glass::parse("battery=off\nstart_tint=11223344\nsettings_mode=acrylic\nsettings_tint=AABBCCDD\n");
        assert_eq!((g.settings.mode, g.settings.rgb, g.settings.alpha, g.settings_follows), (Mode::Acrylic, [0xAA, 0xBB, 0xCC], 0xDD, false));
        let t = g.render("battery=off\n");
        assert!(t.starts_with("battery=off\n") && t.contains("settings=off\n") && t.contains("settings_mode=acrylic\nsettings_tint=AABBCCDD\n"), "{t}");
        assert_eq!(Glass::parse(&t), g);
        let d = Glass::parse("");
        assert!(d.battery && !d.settings_on && !d.explorer_on);
        assert!(Glass::parse("explorer=on").render("").contains("explorer=on\n"));
    }

    #[test]
    fn missing_and_broken_files() {
        assert_eq!(load_glass(&tmp("missing")), Glass::default());
        let g = Glass::parse("\u{feff}garbage\nmode=glass\ntint=12\nstart=maybe\n=\n\0\0\nstart_mode=zzz\nmode=clear\n");
        assert_eq!(g.taskbar.mode, Mode::Clear);
        assert_eq!((g.taskbar.alpha, g.start_on, g.search_follows), (0x80, false, true));
        let p = tmp("binary");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, [0xff, 0xfe, 0x00, 0x80]).unwrap();
        assert_eq!(load_glass(&p), Glass::default());
        // new file gets a header and all managed keys
        let t = Glass::default().render("");
        assert!(t.starts_with("# glasleiste config\nmode=default\ntint=00000080\n") && !t.contains("search_"), "{t}");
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
    fn zone_leds_old_file_and_sizes() {
        // file written before zone_leds existed
        let old = RgbState::parse("{\"device_index\":1,\"effect\":\"static\",\"color\":\"FF0000\",\"speed\":5,\"brightness\":9}");
        assert!(old.zone_leds.is_empty());
        assert_eq!(old.leds_of("D_LED1"), DEFAULT_LEDS);
        let z = |n: &str, min, max| ZoneInfo { index: 0, name: n.into(), kind: "linear".into(), leds_min: min, leds_max: max, leds_count: 0 };
        let zones = [z("D_LED1", 0, 1024), z("D_LED2", 0, 20), z("LED_C1", 1, 1)];
        let mut s = RgbState::parse("{\"zone_leds\":\"D_LED1=24, junk,D_LED2=x\"}");
        assert_eq!(s.sizes_for(&zones), vec![("D_LED1".to_string(), 24), ("D_LED2".to_string(), 20)]); // default 30 clamped to 20; fixed zone skipped
        s.set_leds("D_LED2", 8);
        s.set_leds("D_LED1", 0);
        assert_eq!(RgbState::parse(&s.to_text()).sizes_for(&zones), vec![("D_LED1".to_string(), 0), ("D_LED2".to_string(), 8)]);
    }

    #[test]
    fn rgb_state_roundtrip_and_tolerance() {
        let s = RgbState { device_index: 2, device_name: "B760 \"X\" \\ DDR4".into(), kind: Kind::Rainbow, color: [1, 2, 255], speed: 70, brightness: 30, zone_leds: vec![("D_LED1".into(), 24), ("D_LED2".into(), 0)] };
        assert_eq!(RgbState::parse(&s.to_text()), s);
        assert_eq!(RgbState::parse("not json at all"), RgbState::default());
        let b = RgbState::parse("{\"effect\":\"Breathing\",\"speed\":900,\"color\":\"#ff0000\"}");
        assert_eq!((b.kind, b.speed, b.color), (Kind::Breathing, 100, [255, 0, 0]));
        assert_eq!(b.effect(), Effect::Breathing { color: Rgb(255, 0, 0), speed: 100 });
        let devs = [Device { index: 5, name: "A".into(), kind: "Other".into(), native_modes: vec![] }, Device { index: 7, name: "B".into(), kind: "Motherboard".into(), native_modes: vec![] }];
        let by_name = RgbState { device_name: "B".into(), device_index: 5, ..RgbState::default() };
        assert_eq!(by_name.resolve(&devs), Some(7));
        assert_eq!(RgbState { device_index: 5, ..RgbState::default() }.resolve(&devs), Some(5));
        assert_eq!(RgbState { device_index: 9, ..RgbState::default() }.resolve(&devs), None);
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
        assert_eq!((g.taskbar.mode, g.taskbar.alpha, g.start_on, g.settings_on, g.explorer_on), (Mode::Acrylic, pct_to_alpha(60), true, true, true));
        assert_eq!(g.start.rgb, [0, 0, 0]);
        Look::Clear.apply(&mut g);
        assert_eq!((g.taskbar.mode, g.start.mode), (Mode::Clear, Mode::Acrylic));
        // mixed values: nothing selected
        let mut m = g;
        m.taskbar.mode = Mode::Acrylic;
        assert_eq!(Look::detect(&m), None);
        let mut m = g;
        m.start.alpha = 10;
        assert_eq!(Look::detect(&m), None);
        let mut m = g;
        m.explorer_on = false;
        assert_eq!(Look::detect(&m), None);
        // a switched-off surface does not count
        Look::Original.apply(&mut g);
        g.start.mode = Mode::Acrylic;
        assert_eq!(Look::detect(&g), Some(Look::Original));
    }
}
