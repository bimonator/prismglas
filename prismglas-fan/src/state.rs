//! The fan setting shared by service and app: mode, curves, `fans.json` text. One implementation, one validation.

/// Value of `"key"` in a flat JSON object (string or bare token). Tolerant: None if absent or broken.
pub fn json_get(text: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let rest = text[text.find(&pat)? + pat.len()..].trim_start().strip_prefix(':')?.trim_start();
    if let Some(s) = rest.strip_prefix('"') {
        let (mut out, mut esc) = (String::new(), false);
        for c in s.chars() {
            match (esc, c) {
                (true, 'n') => out.push('\n'),
                (true, c) => out.push(c),
                (false, '\\') => {}
                (false, '"') => return Some(out),
                (false, c) => out.push(c),
            }
            esc = !esc && c == '\\';
        }
        None
    } else {
        Some(rest.split([',', '}', '\n']).next()?.trim().to_string())
    }
}

pub fn json_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
}


/// Safety limit: nothing below this is ever written to a fan (curve points are clamped to it).
pub const MIN_PCT: u8 = 20;
pub const T_MIN: u8 = 20;
pub const T_MAX: u8 = 100;
/// Curve key used while no fan is known (no driver): one shared curve.
pub const ALL: &str = "*";
/// Most curves / longest id a saved state may hold.
pub const MAX_CURVES: usize = 16;
pub const MAX_ID: usize = 24;

/// Five points (temperature in degrees C, fan in percent), both ascending.
pub type Curve = [(u8, u8); 5];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Preset {
    /// The BIOS controls the fans, nothing is written to the chip.
    Off,
    Quiet,
    Normal,
    Full,
    Custom,
}

impl Preset {
    pub fn name(self) -> &'static str {
        match self {
            Preset::Off => "off",
            Preset::Quiet => "quiet",
            Preset::Normal => "normal",
            Preset::Full => "full",
            Preset::Custom => "custom",
        }
    }
    pub fn parse(s: &str) -> Option<Preset> {
        [Preset::Off, Preset::Quiet, Preset::Normal, Preset::Full, Preset::Custom].into_iter().find(|p| p.name() == s.to_ascii_lowercase())
    }
}

/// Built-in curves; `Custom` starts from `Normal`.
pub fn preset_curve(p: Preset) -> Curve {
    match p {
        Preset::Quiet => [(30, 20), (50, 25), (65, 35), (80, 55), (90, 80)],
        Preset::Off | Preset::Normal | Preset::Custom => [(30, 25), (50, 40), (65, 55), (80, 75), (90, 100)],
        Preset::Full => [(30, 100), (50, 100), (65, 100), (80, 100), (90, 100)],
    }
}

/// Fan percent at `temp` (linear between points, flat outside), never below `MIN_PCT`. NaN gives the last point.
pub fn curve_percent(c: &Curve, temp: f32) -> u8 {
    let v = if temp <= f32::from(c[0].0) {
        f32::from(c[0].1)
    } else if let Some(w) = c.windows(2).find(|w| temp <= f32::from(w[1].0)) {
        let (x0, y0, x1, y1) = (f32::from(w[0].0), f32::from(w[0].1), f32::from(w[1].0), f32::from(w[1].1));
        y0 + (y1 - y0) * (temp - x0) / (x1 - x0).max(1.0)
    } else {
        f32::from(c[4].1)
    };
    (v.round() as u8).clamp(MIN_PCT, 100)
}

/// Step mode: the value of the last point reached, held flat until the next one.
pub fn step_percent(c: &Curve, temp: f32) -> u8 {
    c.iter().rev().find(|p| temp >= f32::from(p.0)).unwrap_or(&c[0]).1.clamp(MIN_PCT, 100)
}

/// Make any curve valid: x in range and strictly rising, y within `MIN_PCT..=100` and not falling.
pub fn normalize(c: &mut Curve) {
    for p in c.iter_mut() {
        p.0 = p.0.clamp(T_MIN, T_MAX);
    }
    for i in 1..5 {
        c[i].0 = c[i].0.max(c[i - 1].0 + 1);
    }
    c[4].0 = c[4].0.min(T_MAX);
    for i in (0..4).rev() {
        c[i].0 = c[i].0.min(c[i + 1].0 - 1);
    }
    c[0].1 = c[0].1.clamp(MIN_PCT, 100);
    for i in 1..5 {
        c[i].1 = c[i].1.clamp(c[i - 1].1, 100);
    }
}

/// Move point `i` to (`temp`, `pct`), held between its neighbours (and the global limits).
pub fn drag_point(c: &mut Curve, i: usize, temp: f32, pct: f32) {
    let lo_x = if i == 0 { T_MIN } else { c[i - 1].0 + 1 };
    let hi_x = if i == 4 { T_MAX } else { c[i + 1].0 - 1 };
    let lo_y = if i == 0 { MIN_PCT } else { c[i - 1].1 };
    let hi_y = if i == 4 { 100 } else { c[i + 1].1 };
    c[i].0 = (temp.round().max(f32::from(lo_x)).min(f32::from(hi_x))) as u8;
    c[i].1 = (pct.round().max(f32::from(lo_y)).min(f32::from(hi_y))) as u8;
}

// ---------------------------------------------------------------- fans.json

/// Saved choice: mode for all fans, plus an own curve per connector (only used in `Custom`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FanState {
    pub preset: Preset,
    pub curves: Vec<(String, Curve)>,
    /// Curves as stairs with hysteresis instead of straight lines.
    pub steps: bool,
    /// Follow the graphics card too when it is warmer than the processor.
    pub gpu: bool,
}

impl Default for FanState {
    fn default() -> Self {
        FanState { preset: Preset::Off, curves: Vec::new(), steps: false, gpu: false }
    }
}

/// `;`, `=` and `,` separate entries in the saved text.
fn clean_id(id: &str) -> String {
    id.replace([';', '=', ',', ':', '"', '\\', '|'], " ").chars().take(MAX_ID).collect()
}

impl FanState {
    /// Tolerant: missing/broken fields keep their defaults, so old files without `curves` still load.
    pub fn parse(text: &str) -> FanState {
        let mut s = FanState::default();
        s.preset = json_get(text, "mode").and_then(|v| Preset::parse(&v)).unwrap_or(s.preset);
        s.steps = json_get(text, "steps").is_some_and(|v| v == "on");
        s.gpu = json_get(text, "gpu").is_some_and(|v| v == "on");
        for e in json_get(text, "curves").unwrap_or_default().split(';') {
            let Some((id, pts)) = e.split_once('=') else { continue };
            let p: Vec<(u8, u8)> = pts.split(',').filter_map(|p| p.split_once(':')).filter_map(|(t, v)| Some((t.trim().parse().ok()?, v.trim().parse().ok()?))).collect();
            let id = id.trim();
            if let (Ok(mut c), false, true) = (Curve::try_from(p), id.is_empty(), s.curves.len() < MAX_CURVES || s.curves.iter().any(|e| e.0 == id)) {
                normalize(&mut c);
                s.set_curve(id, c);
            }
        }
        s
    }

    /// For text from the pipe: only exactly what `to_text` writes is accepted (bad mode, unrepaired curve, odd id,
    /// duplicate, extra field, control character: all differ after the round trip). `None` = reject, change nothing.
    pub fn parse_strict(text: &str) -> Option<FanState> {
        let text = text.trim_end_matches(['\r', '\n']);
        if text.len() > 4096 || text.contains('\n') {
            return None;
        }
        let s = FanState::parse(text);
        (s.to_text().trim_end() == text).then_some(s)
    }

    pub fn to_text(&self) -> String {
        let curves = self
            .curves
            .iter()
            .map(|(id, c)| format!("{}={}", clean_id(id), c.iter().map(|(t, p)| format!("{t}:{p}")).collect::<Vec<_>>().join(",")))
            .collect::<Vec<_>>()
            .join(";");
        // Only written when on, so files and clients without the field stay valid.
        let steps = if self.steps { ",\"steps\":\"on\"" } else { "" };
        let gpu = if self.gpu { ",\"gpu\":\"on\"" } else { "" };
        format!("{{\"mode\":\"{}\",\"curves\":{}{steps}{gpu}}}\n", self.preset.name(), json_str(&curves))
    }

    /// Own curve of a connector (Normal until the user changed it).
    pub fn curve_of(&self, id: &str) -> Curve {
        self.curves.iter().find(|(n, _)| n == id).map_or_else(|| preset_curve(Preset::Normal), |e| e.1)
    }

    pub fn set_curve(&mut self, id: &str, c: Curve) {
        match self.curves.iter_mut().find(|(n, _)| n == id) {
            Some(e) => e.1 = c,
            None => self.curves.push((id.to_string(), c)),
        }
    }

    /// Curve that is in effect for a connector in the current mode.
    pub fn active_curve(&self, id: &str) -> Curve {
        if self.preset == Preset::Custom {
            self.curve_of(id)
        } else {
            preset_curve(self.preset)
        }
    }

    /// Percent to write now (None = nothing to do: temperature unknown, except full power).
    pub fn target(&self, id: &str, temp: Option<f32>) -> Option<u8> {
        if self.preset == Preset::Off {
            return None;
        }
        match temp {
            Some(t) => Some(curve_percent(&self.active_curve(id), t)),
            None if self.preset == Preset::Full => Some(100),
            None => None,
        }
    }
}

pub fn load(path: &std::path::Path) -> FanState {
    std::fs::read_to_string(path).map(|t| FanState::parse(&t)).unwrap_or_default()
}

/// Atomic: temp file in the same folder, then rename.
pub fn write_atomic(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid(c: &Curve) -> bool {
        c.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 <= w[1].1) && c.iter().all(|p| (T_MIN..=T_MAX).contains(&p.0) && (MIN_PCT..=100).contains(&p.1))
    }

    #[test]
    fn presets_are_valid_and_match_spec() {
        for p in [Preset::Off, Preset::Quiet, Preset::Normal, Preset::Full, Preset::Custom] {
            assert!(valid(&preset_curve(p)), "{p:?}");
        }
        assert_eq!(preset_curve(Preset::Quiet)[3], (80, 55));
        assert_eq!(preset_curve(Preset::Custom), preset_curve(Preset::Normal));
        assert!(preset_curve(Preset::Full).iter().all(|p| p.1 == 100));
    }

    #[test]
    fn interpolation_and_clamp() {
        let c = preset_curve(Preset::Normal);
        assert_eq!(curve_percent(&c, 0.0), 25); // flat below the first point
        assert_eq!(curve_percent(&c, 30.0), 25);
        assert_eq!(curve_percent(&c, 40.0), 33); // halfway 25..40 = 32.5
        assert_eq!(curve_percent(&c, 90.0), 100);
        assert_eq!(curve_percent(&c, 120.0), 100); // flat above
        assert_eq!(curve_percent(&c, f32::NAN), 100);
        let low = [(30, 0), (40, 0), (50, 5), (60, 10), (70, 15)]; // never below MIN_PCT even for a bad curve
        assert_eq!(curve_percent(&low, 35.0), MIN_PCT);
    }

    #[test]
    fn steps_hold_until_the_next_point() {
        let c = preset_curve(Preset::Normal);
        assert_eq!([step_percent(&c, 10.0), step_percent(&c, 49.9), step_percent(&c, 50.0), step_percent(&c, 120.0)], [25, 25, 40, 100]);
        let s = FanState { preset: Preset::Quiet, steps: true, gpu: true, ..Default::default() };
        assert_eq!(FanState::parse_strict(&s.to_text()), Some(s));
    }

    #[test]
    fn normalize_repairs() {
        let mut c: Curve = [(90, 5), (10, 200), (10, 50), (200, 0), (0, 0)];
        normalize(&mut c);
        assert!(valid(&c), "{c:?}");
        let mut ok = preset_curve(Preset::Quiet);
        normalize(&mut ok);
        assert_eq!(ok, preset_curve(Preset::Quiet));
    }

    #[test]
    fn drag_stays_monotone() {
        let mut c = preset_curve(Preset::Normal);
        drag_point(&mut c, 2, 500.0, -50.0); // far right/down: held between neighbours
        assert_eq!(c[2], (79, 40));
        drag_point(&mut c, 0, -10.0, 0.0);
        assert_eq!(c[0], (T_MIN, MIN_PCT));
        drag_point(&mut c, 4, 999.0, 999.0);
        assert_eq!(c[4], (T_MAX, 100));
        assert!(valid(&c), "{c:?}");
    }

    #[test]
    fn json_roundtrip_and_old_files() {
        let mut s = FanState { preset: Preset::Custom, ..Default::default() };
        let mut c = preset_curve(Preset::Quiet);
        c[1] = (55, 30);
        s.set_curve("CPU_FAN", c);
        s.set_curve(ALL, preset_curve(Preset::Normal));
        assert_eq!(FanState::parse(&s.to_text()), s);
        assert_eq!(FanState::parse("{}"), FanState::default());
        assert_eq!(FanState::parse("{\"mode\":\"quiet\"}").preset, Preset::Quiet); // no curves field
        assert_eq!(FanState::parse("junk"), FanState::default());
        let bad = FanState::parse("{\"mode\":\"custom\",\"curves\":\"A=1:1,2:2,3:3,4:4,5:5;B=30:25;C=x\"}");
        assert!(bad.curves.len() == 1 && valid(&bad.curves[0].1), "{bad:?}"); // short/garbage entries dropped, bad values repaired
        assert_eq!(bad.curve_of("unknown"), preset_curve(Preset::Normal));
    }

    #[test]
    fn target_follows_mode() {
        let mut s = FanState::default();
        assert_eq!((s.preset, s.target("a", Some(30.0))), (Preset::Off, None)); // BIOS is the default
        s.preset = Preset::Normal;
        assert_eq!(s.target("a", Some(30.0)), Some(25));
        assert_eq!(s.target("a", None), None);
        s.preset = Preset::Full;
        assert_eq!(s.target("a", None), Some(100));
        s.preset = Preset::Custom;
        s.set_curve("a", preset_curve(Preset::Quiet));
        assert_eq!(s.target("a", Some(30.0)), Some(20));
        assert_eq!(s.target("b", Some(30.0)), Some(25)); // unknown connector: Normal
    }

    #[test]
    fn strict_accepts_only_canonical_text() {
        let mut s = FanState { preset: Preset::Custom, ..Default::default() };
        s.set_curve("fan1", preset_curve(Preset::Quiet));
        let t = s.to_text();
        assert_eq!(FanState::parse_strict(&t), Some(s.clone()));
        assert_eq!(FanState::parse_strict(&FanState::default().to_text()), Some(FanState::default()));
        let bad = [
            "{\"mode\":\"turbo\",\"curves\":\"\"}",
            "{\"mode\":\"custom\",\"curves\":\"fan1=30:25,50:40,65:55,80:75,200:100\"}", // would be repaired
            "{\"mode\":\"custom\",\"curves\":\"fan1=30:5,50:40,65:55,80:75,90:100\"}", // below 20 %
            "{\"mode\":\"custom\",\"curves\":\"fan1=30:25,50:40,65:55,80:75,90:100;fan1=30:25,50:40,65:55,80:75,90:100\"}",
            "{\"mode\":\"custom\",\"curves\":\"=30:25,50:40,65:55,80:75,90:100\"}",
            "{\"mode\":\"off\",\"curves\":\"\",\"x\":1}",
            "{\"mode\":\"off\"}",
            "junk",
            "",
            "{\"mode\":\"off\",\"curves\":\"\"}\n{\"mode\":\"full\",\"curves\":\"\"}",
        ];
        for b in bad {
            assert_eq!(FanState::parse_strict(b), None, "{b:?}");
        }
        assert_eq!(FanState::parse_strict(&format!("{{\"mode\":\"off\",\"curves\":\"{}\"}}", "x".repeat(5000))), None);
        let many = (0..MAX_CURVES + 1).map(|i| format!("f{i}=30:25,50:40,65:55,80:75,90:100")).collect::<Vec<_>>().join(";");
        assert_eq!(FanState::parse_strict(&format!("{{\"mode\":\"custom\",\"curves\":\"{many}\"}}")), None);
    }
}
