//! `%APPDATA%\glasleiste\config.txt`: lines `key=value`, `#` starts a comment.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// `--config` of the starter: replaces `%APPDATA%\glasleiste\config.txt` (and the log directory).
static OVERRIDE: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn set_override(path: Option<PathBuf>) {
    *OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()) = path;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Acrylic,
    Blur,
    Clear,
    Default,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    pub mode: Mode,
    /// R, G, B, A
    pub tint: [u8; 4],
    /// Parsed but unused: `mode=blur` falls back to acrylic (see NOTES.md).
    pub blur: Option<f32>,
    /// `start=on`: Start menu / Search get the same background (default off).
    pub start: bool,
    /// `line=on`: keep the thin line on top of the taskbar (`BackgroundStroke`). Default off = hidden.
    pub line: bool,
    /// `battery=off`: no battery text in the taskbar (default on; needs `battery.txt`, see battery.rs).
    pub battery: bool,
    /// Optional per-element overrides (`start_mode`, `start_tint`, `search_mode`, `search_tint`); see `start_look`/`search_look`.
    pub start_mode: Option<Mode>,
    pub start_tint: Option<[u8; 4]>,
    pub search_mode: Option<Mode>,
    pub search_tint: Option<[u8; 4]>,
}

fn parse_mode(v: &str) -> Option<Mode> {
    match v.to_ascii_lowercase().as_str() {
        "acrylic" => Some(Mode::Acrylic),
        "blur" => Some(Mode::Blur),
        "clear" => Some(Mode::Clear),
        "default" => Some(Mode::Default),
        _ => None,
    }
}

impl Config {
    pub const DEFAULT: Config = Config {
        mode: Mode::Default,
        tint: [0, 0, 0, 0x80],
        blur: None,
        start: false,
        line: false,
        battery: true,
        start_mode: None,
        start_tint: None,
        search_mode: None,
        search_tint: None,
    };

    /// Effective (mode, tint) of the taskbar.
    pub fn taskbar_look(&self) -> (Mode, [u8; 4]) {
        (self.mode, self.tint)
    }

    /// Effective look of the Start menu; `start=off` = untouched.
    pub fn start_look(&self) -> (Mode, [u8; 4]) {
        if !self.start {
            return (Mode::Default, self.tint);
        }
        (self.start_mode.unwrap_or(self.mode), self.start_tint.unwrap_or(self.tint))
    }

    /// Effective look of the search UI: each missing key follows the effective Start menu value.
    pub fn search_look(&self) -> (Mode, [u8; 4]) {
        let (mode, tint) = self.start_look();
        if !self.start {
            return (mode, tint);
        }
        (self.search_mode.unwrap_or(mode), self.search_tint.unwrap_or(tint))
    }

    pub fn parse(text: &str) -> Result<Config, String> {
        let mut cfg = Config::DEFAULT;
        for (i, raw) in text.lines().enumerate() {
            let line = raw.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let err = |m: &str| format!("line {}: {m}", i + 1);
            let (key, value) = line.split_once('=').ok_or_else(|| err("expected key=value"))?;
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                k @ ("mode" | "start_mode" | "search_mode") => {
                    let m = parse_mode(value).ok_or_else(|| err(&format!("{k} must be acrylic|blur|clear|default")))?;
                    match k {
                        "mode" => cfg.mode = m,
                        "start_mode" => cfg.start_mode = Some(m),
                        _ => cfg.search_mode = Some(m),
                    }
                }
                k @ ("tint" | "start_tint" | "search_tint") => {
                    let t = parse_tint(value).ok_or_else(|| err(&format!("{k} must be RRGGBBAA hex")))?;
                    match k {
                        "tint" => cfg.tint = t,
                        "start_tint" => cfg.start_tint = Some(t),
                        _ => cfg.search_tint = Some(t),
                    }
                }
                "blur" => {
                    let v: f32 = value.parse().map_err(|_| err("blur must be a number"))?;
                    if !v.is_finite() || v < 0.0 {
                        return Err(err("blur must be >= 0"));
                    }
                    cfg.blur = Some(v);
                }
                "start" => {
                    cfg.start = match value.to_ascii_lowercase().as_str() {
                        "on" => true,
                        "off" => false,
                        _ => return Err(err("start must be on|off")),
                    }
                }
                "line" => {
                    cfg.line = match value.to_ascii_lowercase().as_str() {
                        "on" => true,
                        "off" => false,
                        _ => return Err(err("line must be on|off")),
                    }
                }
                "battery" => {
                    cfg.battery = match value.to_ascii_lowercase().as_str() {
                        "on" => true,
                        "off" => false,
                        _ => return Err(err("battery must be on|off")),
                    }
                }
                other => return Err(err(&format!("unknown key '{other}'"))),
            }
        }
        Ok(cfg)
    }

    /// Missing file = defaults. Other IO errors and parse errors are `Err`.
    pub fn load() -> Result<Config, String> {
        Config::load_from(&config_path().ok_or("APPDATA not set")?)
    }

    pub fn load_from(path: &Path) -> Result<Config, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Config::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::DEFAULT),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }
}

fn parse_tint(s: &str) -> Option<[u8; 4]> {
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(s, 16).ok()?;
    Some(n.to_be_bytes())
}

pub fn config_path() -> Option<PathBuf> {
    if let Some(p) = OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Some(p);
    }
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("glasleiste").join("config.txt"))
}

pub fn config_dir() -> Option<PathBuf> {
    config_path()?.parent().map(Path::to_path_buf)
}

/// Directory of an explicit `--config` file (logs go there too), `None` = default locations.
pub fn override_dir() -> Option<PathBuf> {
    OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.parent().map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid() {
        let c = Config::parse("# hi\nmode = Acrylic\ntint=11223344\nblur=2.5\n").unwrap();
        assert_eq!(c.mode, Mode::Acrylic);
        assert_eq!(c.tint, [0x11, 0x22, 0x33, 0x44]);
        assert_eq!(c.blur, Some(2.5));
        assert!(!c.start && !c.line && c.battery);
        assert!(!Config::parse("battery = OFF").unwrap().battery);
        assert!(Config::parse("battery=on").unwrap().battery);
        assert!(Config::parse("line = ON").unwrap().line);
        assert!(!Config::parse("line=off").unwrap().line);
        assert!(Config::parse("start = ON").unwrap().start);
        assert!(!Config::parse("start=off").unwrap().start);
        assert_eq!(Config::parse("tint=#00000000\nmode=clear").unwrap().mode, Mode::Clear);
    }

    #[test]
    fn broken() {
        for bad in ["mode=glass", "tint=123", "tint=gggggggg", "blur=-1", "blur=x", "start=yes", "start=", "line=yes", "line=", "battery=1", "battery=", "nonsense", "foo=1", "start_mode=glass", "start_mode=", "search_mode=x", "start_tint=123", "search_tint=gggggggg"] {
            assert!(Config::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn per_element_fallbacks() {
        let t = |s: &str| Config::parse(s).unwrap();
        // Old file: everything follows mode/tint.
        let c = t("mode=acrylic\ntint=11223344\nstart=on");
        assert_eq!(c.taskbar_look(), (Mode::Acrylic, [0x11, 0x22, 0x33, 0x44]));
        assert_eq!(c.start_look(), c.taskbar_look());
        assert_eq!(c.search_look(), c.taskbar_look());
        // start=off beats start_/search_ keys: both untouched.
        let c = t("mode=acrylic\nstart=off\nstart_mode=clear\nsearch_mode=blur\nsearch_tint=AABBCCDD");
        assert_eq!(c.start_look().0, Mode::Default);
        assert_eq!(c.search_look().0, Mode::Default);
        assert_eq!(c.taskbar_look().0, Mode::Acrylic);
        // Search follows the effective Start menu value (mode and tint).
        let c = t("mode=acrylic\ntint=11111111\nstart=on\nstart_mode=clear\nstart_tint=22222222");
        assert_eq!(c.start_look(), (Mode::Clear, [0x22; 4]));
        assert_eq!(c.search_look(), (Mode::Clear, [0x22; 4]));
        // Own search keys override independently.
        let c = t("mode=acrylic\ntint=11111111\nstart=on\nsearch_tint=33333333");
        assert_eq!(c.search_look(), (Mode::Acrylic, [0x33; 4]));
        let c = t("mode=acrylic\nstart=on\nstart_mode=clear\nsearch_mode=default");
        assert_eq!(c.search_look().0, Mode::Default);
        assert_eq!(c.start_look().0, Mode::Clear);
        // Taskbar default does not stop the Start menu from being styled.
        let c = t("start=on\nstart_mode=acrylic");
        assert_eq!((c.taskbar_look().0, c.start_look().0, c.search_look().0), (Mode::Default, Mode::Acrylic, Mode::Acrylic));
    }

    #[test]
    fn missing_or_empty_is_default() {
        assert_eq!(Config::parse("").unwrap(), Config::DEFAULT);
        assert!(!Config::parse("").unwrap().start);
        let missing = std::env::temp_dir().join("glasleiste-no-such-dir").join("config.txt");
        assert_eq!(Config::load_from(&missing).unwrap(), Config::DEFAULT);
        assert_eq!(Config::DEFAULT.mode, Mode::Default);
    }
}
