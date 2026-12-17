//! `%APPDATA%\glasleiste\battery.txt` (next to the config), written by WirelessBattery.exe: exactly what its own overlay
//! draws. Tab-separated lines: `item <glyph hex> <text> [charging] [dim] [low]` and `tip <line>`.
//! No valid item / missing file = show nothing; unknown lines and flags are ignored.
//!
//! The result is XAML that Explorer parses, so every field is treated as untrusted: glyphs only from the icon
//! font's private-use range, text escaped and cut.

use std::fmt::Write;
use std::path::PathBuf;

const MAX_ITEMS: usize = 8;
const MAX_TEXT: usize = 16;
const MAX_TIP: usize = 1000;

pub fn path() -> Option<PathBuf> {
    Some(crate::config::config_dir()?.join("battery.txt"))
}

/// Attribute value: XML-escaped, `{}` in front so a leading `{` is not read as a markup extension.
fn attr(s: &str, max: usize) -> String {
    let mut o = String::from("{}");
    for c in s.chars().take(max) {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\n' => o.push_str("&#10;"),
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => o.push(' '), // not allowed in XML
            c => o.push(c),
        }
    }
    o
}

/// The readout as one XAML Button (hover plate and tooltip are built in); empty = nothing to show.
/// Sizes, gaps and colours are those of the overlay (`Layout`/`Paint` in widget.cpp).
/// shortcut: hover, low and charging colours are the dark-taskbar ones; add the light set if a light theme is used.
pub fn format(text: &str) -> String {
    let (mut items, mut tips, mut n) = (String::new(), Vec::new(), 0);
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f[..] {
            ["tip", tip] => tips.push(tip),
            ["item", glyph, label, ref flags @ ..] if n < MAX_ITEMS => {
                let Some(g) = u32::from_str_radix(glyph, 16).ok().filter(|g| (0xE000..=0xF8FF).contains(g)) else { continue };
                let has = |k: &str| flags.contains(&k);
                let opacity = if has("dim") { "0.47" } else { "1" };
                let gap = if n > 0 { 14 } else { 0 };
                let _ = write!(items, r#"<StackPanel Orientation="Horizontal" Opacity="{opacity}" Margin="{gap},0,0,0">{}"#, icon(g, 16, ""));
                if !label.is_empty() {
                    let color = if has("low") { r##" Foreground="#FF5A5A""## } else { "" };
                    let _ = write!(items, r#"<TextBlock FontFamily="Segoe UI Variable Text, Segoe UI" FontSize="13" Margin="5,0,0,0" VerticalAlignment="Center"{color} Text="{}"/>"#, attr(label, MAX_TEXT));
                }
                if has("charging") {
                    items.push_str(&icon(0xE945, 11, r##" Margin="2,0,0,0" Foreground="#60CDFF""##));
                }
                items.push_str("</StackPanel>");
                n += 1;
            }
            _ => {}
        }
    }
    if n == 0 {
        return String::new();
    }
    let tip = attr(&tips.join("\n"), MAX_TIP);
    format!(
        r##"<Button xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml" Background="Transparent" BorderThickness="0" CornerRadius="4" Padding="8,0" Margin="0,4,2,4" MinWidth="0" MinHeight="0" VerticalAlignment="Stretch" IsTabStop="False" AutomationProperties.Name="{tip}" ToolTipService.ToolTip="{tip}"><Button.Resources><SolidColorBrush x:Key="ButtonBackgroundPointerOver" Color="#1AFFFFFF"/><SolidColorBrush x:Key="ButtonBackgroundPressed" Color="#14FFFFFF"/></Button.Resources><StackPanel Orientation="Horizontal">{items}</StackPanel></Button>"##
    )
}

fn icon(glyph: u32, size: u32, extra: &str) -> String {
    format!(r#"<TextBlock FontFamily="Segoe Fluent Icons, Segoe MDL2 Assets" FontSize="{size}" VerticalAlignment="Center"{extra} Text="&#x{glyph:X};"/>"#)
}

/// Current readout; unreadable file = empty.
pub fn load() -> String {
    path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| format(&t)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::format;

    #[test]
    fn items_flags_and_tip() {
        let x = format("item\tE7F6\t18%\tlow\nitem\tE962\t81%\tcharging\tdim\ntip\tHeadset: 18%\ntip\tMaus: 81%, charging\n");
        assert_eq!(x.matches("<TextBlock").count(), 5); // 2 icons, 2 texts, 1 bolt
        assert!(x.contains("&#xE7F6;") && x.contains("&#xE962;") && x.contains("&#xE945;"));
        assert!(x.contains(r##"Foreground="#FF5A5A" Text="{}18%""##) && x.contains(r#"Opacity="0.47""#));
        assert!(x.contains(r#"ToolTip="{}Headset: 18%&#10;Maus: 81%, charging""#));
    }

    #[test]
    fn untrusted_fields_stay_text() {
        let x = format("item\tE7F6\t\"/><Evil a=\"\ntip\t{Binding} <b> & \"q\" \u{1}\n");
        assert!(!x.contains("<Evil") && !x.contains("<b>") && !x.contains('\u{1}'));
        assert!(x.contains(r#"ToolTip="{}{Binding} &lt;b&gt; &amp; &quot;q&quot;  ""#), "{x}");
        assert!(format(&"item\tE7F6\t1%\n".repeat(50)).matches("E7F6").count() == 8);
    }

    #[test]
    fn empty_and_broken() {
        for t in ["", "\n", "tip\tx", "item\t41\t5%", "item\tzz\t5%", "item\tE7F6", "headset=50,name=old format"] {
            assert!(format(t).is_empty(), "{t:?}");
        }
    }
}
