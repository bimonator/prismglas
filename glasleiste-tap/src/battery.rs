//! `%APPDATA%\glasleiste\battery.txt` (next to the config): lines `headset=<0-100>[,charging][,name=<text>]` and
//! `mouse=...`. A missing line = device offline, missing/empty file = show nothing. Unknown fields are ignored
//! (so the format can grow); the name never contains a comma or a line break (the writer replaces them).

use std::path::PathBuf;

const ICONS: [&str; 2] = ["\u{1F3A7}", "\u{1F5B1}"]; // headset, mouse
const CHARGING: &str = "\u{26A1}";
const FALLBACK_NAMES: [&str; 2] = ["Headset", "Maus"];

/// What the taskbar shows: `text` is the visible line, `tip` the tooltip (one line per device).
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Battery {
    pub text: String,
    pub tip: String,
}

impl Battery {
    pub const EMPTY: Battery = Battery { text: String::new(), tip: String::new() };
}

pub fn path() -> Option<PathBuf> {
    Some(crate::config::config_dir()?.join("battery.txt"))
}

/// Text and tooltip for the taskbar; both empty = nothing to show. Unknown or broken lines are skipped.
pub fn format(text: &str) -> Battery {
    let mut parts: [Option<(String, String)>; 2] = [None, None];
    for raw in text.lines() {
        let Some((key, value)) = raw.trim().trim_start_matches('\u{feff}').split_once('=') else { continue };
        let i = match key.trim().to_ascii_lowercase().as_str() {
            "headset" => 0,
            "mouse" => 1,
            _ => continue,
        };
        let mut fields = value.split(',');
        let Ok(pct) = fields.next().unwrap_or("").trim().parse::<u32>() else { continue };
        let pct = pct.min(100);
        let (mut charging, mut name) = (false, "");
        for f in fields {
            let f = f.trim();
            if f.eq_ignore_ascii_case("charging") {
                charging = true;
            } else if let Some(n) = f.get(..5).filter(|k| k.eq_ignore_ascii_case("name=")).map(|_| f[5..].trim()) {
                name = n;
            }
        }
        let name = if name.is_empty() { FALLBACK_NAMES[i] } else { name };
        parts[i] = Some((
            format!("{} {pct}%{}", ICONS[i], if charging { CHARGING } else { "" }),
            format!("{name}: {pct} %{}", if charging { " (l\u{e4}dt)" } else { "" }),
        ));
    }
    let (texts, tips): (Vec<_>, Vec<_>) = parts.into_iter().flatten().unzip();
    Battery { text: texts.join("  "), tip: tips.join("\n") }
}

/// Current battery view; unreadable file = empty.
pub fn load() -> Battery {
    path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| format(&t)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::format;

    #[test]
    fn formats() {
        let b = format("headset=50\nmouse=88\n");
        assert_eq!(b.text, "\u{1F3A7} 50%  \u{1F5B1} 88%");
        assert_eq!(b.tip, "Headset: 50 %\nMaus: 88 %");
        assert_eq!(format("mouse=88,charging\r\n").text, "\u{1F5B1} 88%\u{26A1}");
        assert_eq!(format("\u{feff}Headset = 5 , Charging\nmouse=300").text, "\u{1F3A7} 5%\u{26A1}  \u{1F5B1} 100%");
    }

    #[test]
    fn names_and_unknown_fields() {
        let b = format("headset=48,charging,name=PRO X Wireless Gaming Headset\nmouse=88,future=1,NAME= PRO 2 Lightspeed Maus ,charging");
        assert_eq!(b.tip, "PRO X Wireless Gaming Headset: 48 % (l\u{e4}dt)\nPRO 2 Lightspeed Maus: 88 % (l\u{e4}dt)");
        // empty name -> fallback; line order does not matter; non-ASCII name survives
        assert_eq!(format("mouse=7,name=\nheadset=1,name=\u{e4}\u{1F3A7}").tip, "\u{e4}\u{1F3A7}: 1 %\nMaus: 7 %");
    }

    #[test]
    fn empty_and_broken() {
        for t in ["", "\n", "headset=x\nmouse=\nfoo=1\nnonsense\n", "headset=-3"] {
            let b = format(t);
            assert!(b.text.is_empty() && b.tip.is_empty(), "{t:?}");
        }
    }
}
