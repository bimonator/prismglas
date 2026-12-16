//! Map a simple `Effect` onto the native modes of a controller. Pure, testable.

use crate::proto::*;
use crate::{Effect, Rgb};

pub struct Plan {
    pub mode_index: u32,
    pub mode: Mode,
    /// Per-LED colors to send afterwards (only for per-LED modes like "Direct").
    pub leds: Option<Vec<Color>>,
}

const STATIC: &[&str] = &["Static", "Direct"];

fn find(modes: &[Mode], names: &[&str]) -> Option<usize> {
    names.iter().find_map(|n| modes.iter().position(|m| m.name.eq_ignore_ascii_case(n)))
}

/// 0..=100 percent onto [min, max] (max < min is fine: inverted ranges).
fn lerp(min: u32, max: u32, pct: u8) -> u32 {
    let (a, b) = (min as i64, max as i64);
    (a + (b - a) * pct.min(100) as i64 / 100) as u32
}

fn scale(c: Rgb, pct: u8) -> Color {
    let s = |x: u8| (x as u32 * pct.min(100) as u32 / 100) as u8;
    [s(c.0), s(c.1), s(c.2)]
}

/// Readable dump of everything the server told us about a controller.
pub fn describe(c: &Controller) -> String {
    let mut o = format!("{} (type {}), active mode {}, {} LEDs\n", c.name, c.kind, c.active_mode, c.leds.len());
    for (i, z) in c.zones.iter().enumerate() {
        let first = c.zones[..i].iter().map(|z| z.leds_count as usize).sum::<usize>();
        o += &format!("zone {i} '{}' type={} min={} max={} count={} (LED {first}..{})\n", z.name, z.kind, z.leds_min, z.leds_max, z.leds_count, first + z.leds_count as usize);
    }
    for (i, l) in c.leds.iter().enumerate() {
        o += &format!("led {i} '{}' value={}\n", l.name, l.value);
    }
    for (i, m) in c.modes.iter().enumerate() {
        o += &format!(
            "mode {i}{} '{}' value={} flags={:#x} speed={}..{}={} bright={}..{}={} colors={}..{} dir={} color_mode={} {:?}\n",
            if i as u32 == c.active_mode { "*" } else { "" },
            m.name, m.value, m.flags, m.speed_min, m.speed_max, m.speed, m.brightness_min, m.brightness_max, m.brightness, m.colors_min, m.colors_max, m.direction, m.color_mode, m.colors
        );
    }
    o
}

pub fn plan(ctrl: &Controller, effect: Effect, brightness: u8) -> Result<Plan, String> {
    let (names, color, speed): (&[&str], Option<Rgb>, u8) = match effect {
        Effect::Off => (&["Off"], Some(Rgb(0, 0, 0)), 0),
        Effect::Static(c) => (STATIC, Some(c), 0),
        Effect::Breathing { color, speed } => (&["Breathing", "Pulse", "Pulsing"], Some(color), speed),
        Effect::ColorCycle { speed } => (&["Color Cycle", "Color Shift", "Spectrum Cycle", "Flashing", "Flash"], None, speed),
        Effect::Rainbow { speed } => (&["Rainbow", "Rainbow Wave", "Spectrum Cycle", "Color Cycle"], None, speed),
    };
    // Missing native mode: fall back to a static color, not an error.
    let (idx, color) = match find(&ctrl.modes, names) {
        Some(i) => (i, color),
        None => {
            let fallback = match effect {
                Effect::ColorCycle { .. } | Effect::Rainbow { .. } => Rgb(255, 255, 255),
                _ => color.unwrap_or(Rgb(0, 0, 0)),
            };
            let i = find(&ctrl.modes, STATIC)
                .or_else(|| ctrl.modes.iter().position(|m| m.flags & (FLAG_PER_LED | FLAG_MODE_COLOR) != 0))
                .ok_or("device has no usable mode")?;
            (i, Some(fallback))
        }
    };
    let mut m = ctrl.modes[idx].clone();
    let mut leds = None;
    // Brightness: native field if the mode has one, else dim the colors.
    let mut color_pct = brightness;
    if m.flags & FLAG_BRIGHTNESS != 0 {
        m.brightness = lerp(m.brightness_min, m.brightness_max, brightness);
        color_pct = 100;
    }
    if m.flags & FLAG_SPEED != 0 {
        m.speed = lerp(m.speed_min, m.speed_max, speed);
    }
    if let Some(c) = color {
        let c = scale(c, if matches!(effect, Effect::Off) { 100 } else { color_pct });
        if m.flags & FLAG_MODE_COLOR != 0 {
            let n = (m.colors_min.max(1)).min(m.colors_max.max(1)) as usize;
            m.color_mode = COLOR_MODE_SPECIFIC;
            m.colors = vec![c; n];
        } else if m.flags & FLAG_PER_LED != 0 {
            m.color_mode = COLOR_MODE_PER_LED;
            leds = Some(vec![c; ctrl.colors.len()]);
        }
    }
    Ok(Plan { mode_index: idx as u32, mode: m, leds })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(name: &str, flags: u32) -> Mode {
        Mode {
            name: name.into(),
            flags,
            speed_min: 0,
            speed_max: 4,
            brightness_min: 0,
            brightness_max: 100,
            colors_min: 1,
            colors_max: 1,
            ..Mode::default()
        }
    }

    fn ctrl() -> Controller {
        Controller {
            modes: vec![
                mode("Direct", FLAG_PER_LED),
                mode("Static", FLAG_MODE_COLOR | FLAG_BRIGHTNESS),
                mode("Breathing", FLAG_MODE_COLOR | FLAG_SPEED),
            ],
            colors: vec![[0; 3]; 3],
            ..Controller::default()
        }
    }

    #[test]
    fn static_uses_static_mode_with_native_brightness() {
        let p = plan(&ctrl(), Effect::Static(Rgb(255, 128, 0)), 50).unwrap();
        assert_eq!(p.mode.name, "Static");
        assert_eq!(p.mode.colors, vec![[255, 128, 0]]);
        assert_eq!(p.mode.brightness, 50);
        assert!(p.leds.is_none());
    }

    #[test]
    fn breathing_scales_color_and_speed_and_clamps() {
        let p = plan(&ctrl(), Effect::Breathing { color: Rgb(200, 100, 0), speed: 255 }, 50).unwrap();
        assert_eq!(p.mode.speed, 4);
        assert_eq!(p.mode.colors, vec![[100, 50, 0]]);
    }

    #[test]
    fn missing_rainbow_falls_back_to_static_white() {
        let p = plan(&ctrl(), Effect::Rainbow { speed: 10 }, 200).unwrap();
        assert_eq!(p.mode.name, "Static");
        assert_eq!(p.mode.colors, vec![[255, 255, 255]]);
    }

    #[test]
    fn off_without_off_mode_is_black_direct() {
        let mut c = ctrl();
        c.modes.remove(1);
        c.modes.remove(1);
        let p = plan(&c, Effect::Off, 100).unwrap();
        assert_eq!(p.mode.name, "Direct");
        assert_eq!(p.leds.unwrap(), vec![[0, 0, 0]; 3]);
    }

    #[test]
    fn inverted_speed_range() {
        assert_eq!(lerp(10, 0, 100), 0);
        assert_eq!(lerp(10, 0, 0), 10);
    }
}
