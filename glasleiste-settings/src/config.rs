//! Read/write `config.txt` (same format as glasleiste-tap/src/config.rs): `key=value`, `#` comment.
//! Lenient on read (bad lines ignored), atomic on write (temp file + rename), unknown keys kept.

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub mode: Mode,
    pub rgb: [u8; 3],
    pub alpha: u8,
    pub start: bool,
    /// Show the thin line on top of the taskbar (default off = hidden).
    pub line: bool,
    /// Show the battery text in the taskbar (default on).
    pub battery: bool,
    /// Lines of keys this app does not know (e.g. `blur=2`), written back unchanged.
    extra: Vec<String>,
}

impl Default for Settings {
    /// Same defaults as the DLL: original taskbar, black tint at 50 %.
    fn default() -> Self {
        Settings { mode: Mode::Default, rgb: [0, 0, 0], alpha: 0x80, start: false, line: false, battery: true, extra: Vec::new() }
    }
}

impl Settings {
    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for raw in text.lines() {
            let line = raw.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, value) = (key.trim(), value.trim());
            match key.to_ascii_lowercase().as_str() {
                "" => {}
                "mode" => {
                    if let Some(m) = Mode::parse(value) {
                        s.mode = m;
                    }
                }
                "tint" => {
                    if let Some([r, g, b, a]) = parse_tint(value) {
                        s.rgb = [r, g, b];
                        s.alpha = a;
                    }
                }
                "start" => match value.to_ascii_lowercase().as_str() {
                    "on" => s.start = true,
                    "off" => s.start = false,
                    _ => {}
                },
                "line" => match value.to_ascii_lowercase().as_str() {
                    "on" => s.line = true,
                    "off" => s.line = false,
                    _ => {}
                },
                "battery" => match value.to_ascii_lowercase().as_str() {
                    "on" => s.battery = true,
                    "off" => s.battery = false,
                    _ => {}
                },
                _ => s.extra.push(format!("{key}={value}")),
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        let [r, g, b] = self.rgb;
        let mut t = format!(
            "# glasleiste config\nmode={}\ntint={r:02X}{g:02X}{b:02X}{:02X}\nstart={}\nline={}\nbattery={}\n",
            self.mode.name(),
            self.alpha,
            if self.start { "on" } else { "off" },
            if self.line { "on" } else { "off" },
            if self.battery { "on" } else { "off" }
        );
        for l in &self.extra {
            t.push_str(l);
            t.push('\n');
        }
        t
    }
}

fn parse_tint(s: &str) -> Option<[u8; 4]> {
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(u32::from_str_radix(s, 16).ok()?.to_be_bytes())
}

/// 0..=100 % -> 0..=255 (0 % = fully see-through tint). Input above 100 is clamped.
pub fn pct_to_alpha(p: u8) -> u8 {
    ((p.min(100) as u32 * 255 + 50) / 100) as u8
}

pub fn alpha_to_pct(a: u8) -> u8 {
    ((a as u32 * 100 + 127) / 255) as u8
}

/// Missing, unreadable or non-UTF-8 file = defaults. Never fails.
pub fn load(path: &Path) -> Settings {
    std::fs::read_to_string(path).map(|t| Settings::parse(&t)).unwrap_or_default()
}

/// Atomic write: temp file next to the target, then rename over it. Unknown keys are re-read from the
/// current file so a key another tool added meanwhile survives.
pub fn save(path: &Path, s: &Settings) -> std::io::Result<()> {
    let mut out = s.clone();
    out.extra = load(path).extra;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = OsString::from(path.as_os_str());
    tmp.push(".tmp");
    std::fs::write(&tmp, out.to_text())?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("glasleiste-settings-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("config.txt")
    }

    #[test]
    fn roundtrip() {
        let p = tmp("roundtrip");
        let s = Settings { mode: Mode::Acrylic, rgb: [0x12, 0xAB, 0xFF], alpha: 0x40, start: true, line: true, battery: false, extra: vec![] };
        save(&p, &s).unwrap();
        assert_eq!(load(&p), s);
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.starts_with("# glasleiste config\n"));
        assert!(text.contains("tint=12ABFF40") && text.contains("line=on\n") && text.contains("battery=off\n"));
        assert!(!p.with_file_name("config.txt.tmp").exists());
    }

    #[test]
    fn missing_file_is_default() {
        assert_eq!(load(&tmp("missing")), Settings::default());
    }

    #[test]
    fn broken_file_does_not_panic() {
        let s = Settings::parse("\u{feff}garbage\nmode=glass\ntint=12\nstart=maybe\nline=maybe\nbattery=maybe\n=\n\0\0\nmode=clear\n");
        assert_eq!(s.mode, Mode::Clear);
        assert_eq!((s.rgb, s.alpha, s.start, s.line, s.battery), ([0, 0, 0], 0x80, false, false, true));
        let p = tmp("binary");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, [0xff, 0xfe, 0x00, 0x80]).unwrap();
        assert_eq!(load(&p), Settings::default());
    }

    #[test]
    fn unknown_keys_survive() {
        let p = tmp("unknown");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "# old\nmode=blur\nblur=2.5\nfoo = bar\n").unwrap();
        let mut s = load(&p);
        assert_eq!(s.mode, Mode::Blur);
        s.mode = Mode::Clear;
        s.start = true;
        s.line = true;
        s.battery = false;
        save(&p, &s).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("blur=2.5\n") && text.contains("foo=bar\n"), "{text}");
        assert!(text.contains("mode=clear\n") && text.contains("start=on\n") && text.contains("line=on\n") && text.contains("battery=off\n"));
    }

    #[test]
    fn percent_alpha_mapping() {
        assert_eq!((pct_to_alpha(0), pct_to_alpha(100), pct_to_alpha(200)), (0, 255, 255));
        assert_eq!((alpha_to_pct(0), alpha_to_pct(255), alpha_to_pct(0x80)), (0, 100, 50));
        for p in 0..=100 {
            assert_eq!(alpha_to_pct(pct_to_alpha(p)), p);
        }
    }
}
