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

/// The server drops a mode without a word if it comes with more colours than `colors_max`, and some drivers (G203 Lightsync)
/// never set that: their coloured modes cannot be used at all. `colored` = we send a colour, else the mode goes back as it came.
fn accepted(m: &Mode, colored: bool) -> bool {
    m.flags & FLAG_MODE_COLOR == 0 || m.colors_max as usize >= if colored { 1 } else { m.colors.len() }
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
        for (j, m) in z.modes.iter().enumerate() {
            o += &format!("  zone mode {j}{} '{}' flags={:#x} color_mode={} {:?}\n", if j as i32 == z.active_mode { "*" } else { "" }, m.name, m.flags, m.color_mode, m.colors);
        }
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

/// Plan for a mode list (device or zone) with `n_leds` LEDs behind it.
pub fn plan(modes: &[Mode], n_leds: usize, effect: Effect, brightness: u8) -> Result<Plan, String> {
    plan_by(modes, n_leds, effect, brightness, None)
}

/// Like `plan`, `names` overrides which native modes are tried first (identify wants "Flashing").
pub fn plan_by(modes: &[Mode], n_leds: usize, effect: Effect, brightness: u8, names: Option<&[&str]>) -> Result<Plan, String> {
    let (default_names, color, speed): (&[&str], Option<Rgb>, u8) = match effect {
        Effect::Off => (&["Off"], Some(Rgb(0, 0, 0)), 0),
        Effect::Static(c) => (STATIC, Some(c), 0),
        Effect::Breathing { color, speed } => (&["Breathing", "Pulse", "Pulsing"], Some(color), speed),
        Effect::ColorCycle { speed } => (&["Color Cycle", "Color Shift", "Spectrum Cycle", "Flashing", "Flash"], None, speed),
        Effect::Rainbow { speed } => (&["Rainbow", "Rainbow Wave", "Spectrum Cycle", "Color Cycle"], None, speed),
    };
    let names = names.unwrap_or(default_names);
    // Short names of the same effects (Logitech). Only without a colour of their own: elsewhere "Wave" is one in a single colour.
    let short: &[&str] = match effect {
        Effect::ColorCycle { .. } => &["Cycle"],
        Effect::Rainbow { .. } => &["Wave", "Color Wave", "Cycle"],
        _ => &[],
    };
    let native = find(modes, names).filter(|&i| accepted(&modes[i], color.is_some())).or_else(|| find(modes, short).filter(|&i| modes[i].flags & FLAG_MODE_COLOR == 0));
    // Missing native mode: fall back to a static color, not an error.
    let (idx, color) = match native {
        Some(i) => (i, color),
        None => {
            let fallback = match effect {
                Effect::ColorCycle { .. } | Effect::Rainbow { .. } => Rgb(255, 255, 255),
                _ => color.unwrap_or(Rgb(0, 0, 0)),
            };
            let i = STATIC
                .iter()
                .find_map(|n| find(modes, &[n]).filter(|&i| accepted(&modes[i], true)))
                .or_else(|| modes.iter().position(|m| m.flags & (FLAG_PER_LED | FLAG_MODE_COLOR) != 0 && accepted(m, true)))
                .ok_or("device has no usable mode")?;
            (i, Some(fallback))
        }
    };
    let mut m = modes[idx].clone();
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
            leds = Some(vec![c; n_leds]);
        }
    }
    Ok(Plan { mode_index: idx as u32, mode: m, leds })
}

/// Colour a zone gets when only a per-LED colour can be shown: effects fall back to their colour, cycle/rainbow to white.
fn flat_color(effect: Effect, brightness: u8) -> Color {
    match effect {
        Effect::Off => [0; 3],
        Effect::Static(c) | Effect::Breathing { color: c, .. } => scale(c, brightness),
        Effect::ColorCycle { .. } | Effect::Rainbow { .. } => scale(Rgb(255, 255, 255), brightness),
    }
}

/// One colour per LED of the whole device: zone `i` shows `own[i]` (effect, brightness) if present, else `base`.
pub fn flat_leds(ctrl: &Controller, base: (Effect, u8), own: &[(usize, Effect, u8)]) -> Vec<Color> {
    let mut out = vec![[0; 3]; ctrl.colors.len()];
    let mut first = 0;
    for (i, z) in ctrl.zones.iter().enumerate() {
        let (e, b) = own.iter().find(|o| o.0 == i).map_or(base, |o| (o.1, o.2));
        let end = (first + z.leds_count as usize).min(out.len());
        out[first.min(end)..end].fill(flat_color(e, b));
        first += z.leds_count as usize;
    }
    out
}

/// One colour LED by LED in the mode "Direct", which devices never store. None without it.
pub fn direct(ctrl: &Controller, color: Rgb, brightness: u8) -> Option<Plan> {
    let idx = find(&ctrl.modes, &["Direct"]).filter(|&i| ctrl.modes[i].flags & FLAG_PER_LED != 0)?;
    let mut mode = ctrl.modes[idx].clone();
    mode.color_mode = COLOR_MODE_PER_LED;
    Some(Plan { mode_index: idx as u32, mode, leds: Some(vec![scale(color, brightness); ctrl.colors.len()]) })
}

/// Device without zone modes: one per-LED mode (Direct preferred) plus a colour per LED, so zones can differ. None if the device has no per-LED mode.
pub fn flat_plan(ctrl: &Controller, base: (Effect, u8), own: &[(usize, Effect, u8)]) -> Option<Plan> {
    let per_led = |m: &Mode| m.flags & FLAG_PER_LED != 0;
    let idx = find(&ctrl.modes, &["Direct"]).filter(|&i| per_led(&ctrl.modes[i])).or_else(|| ctrl.modes.iter().position(per_led))?;
    let mut mode = ctrl.modes[idx].clone();
    mode.color_mode = COLOR_MODE_PER_LED;
    Some(Plan { mode_index: idx as u32, mode, leds: Some(flat_leds(ctrl, base, own)) })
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

    fn plan_c(c: &Controller, e: Effect, b: u8) -> Result<Plan, String> {
        plan(&c.modes, c.colors.len(), e, b)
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
    fn often_changing_colours_only_in_direct_mode() {
        let mut c = ctrl();
        let p = direct(&c, Rgb(200, 100, 0), 50).unwrap();
        assert_eq!((p.mode.name.as_str(), p.leds), ("Direct", Some(vec![[100, 50, 0]; 3])));
        c.modes.remove(0);
        assert!(direct(&c, Rgb(1, 2, 3), 50).is_none(), "a stored mode would wear the device out");
    }

    #[test]
    fn static_uses_static_mode_with_native_brightness() {
        let p = plan_c(&ctrl(), Effect::Static(Rgb(255, 128, 0)), 50).unwrap();
        assert_eq!(p.mode.name, "Static");
        assert_eq!(p.mode.colors, vec![[255, 128, 0]]);
        assert_eq!(p.mode.brightness, 50);
        assert!(p.leds.is_none());
    }

    #[test]
    fn breathing_scales_color_and_speed_and_clamps() {
        let p = plan_c(&ctrl(), Effect::Breathing { color: Rgb(200, 100, 0), speed: 255 }, 50).unwrap();
        assert_eq!(p.mode.speed, 4);
        assert_eq!(p.mode.colors, vec![[100, 50, 0]]);
    }

    /// Modes as OpenRGB 1.1 reports them for this mouse: `colors_max` is 0 although "Static" and "Breathing" have a colour.
    #[test]
    fn g203_lightsync() {
        let animated = FLAG_SPEED | FLAG_BRIGHTNESS;
        let m = |name, flags| Mode { speed_min: 20000, speed_max: 1000, brightness_max: 20, colors_min: 0, colors_max: 0, colors: vec![[0; 3]; usize::from(flags & FLAG_MODE_COLOR != 0)], ..mode(name, flags) };
        let c = Controller {
            modes: vec![
                m("Direct", FLAG_PER_LED), m("Off", 0), m("Static", FLAG_MODE_COLOR), m("Cycle", animated),
                m("Breathing", animated | FLAG_MODE_COLOR), m("Wave", animated), m("Colormixing", animated),
            ],
            colors: vec![[0; 3]; 3],
            ..Controller::default()
        };
        let red = Rgb(200, 0, 0);
        for e in [Effect::Static(red), Effect::Breathing { color: red, speed: 50 }] {
            let p = plan_c(&c, e, 50).unwrap();
            assert_eq!((p.mode.name.as_str(), p.mode.color_mode, p.leds), ("Direct", COLOR_MODE_PER_LED, Some(vec![[100, 0, 0]; 3])), "the server would ignore the native one");
        }
        let (a, b) = (plan_c(&c, Effect::ColorCycle { speed: 0 }, 50).unwrap(), plan_c(&c, Effect::Rainbow { speed: 100 }, 100).unwrap());
        assert_eq!((a.mode.name.as_str(), a.mode.speed, a.mode.brightness), ("Cycle", 20000, 10));
        assert_eq!((b.mode.name.as_str(), b.mode.speed, b.mode.brightness), ("Wave", 1000, 20));
        assert_eq!(plan_c(&c, Effect::Off, 100).unwrap().mode.name, "Off");
    }

    #[test]
    fn a_wave_in_one_colour_is_no_rainbow() {
        let mut c = ctrl();
        c.modes.push(mode("Wave", FLAG_MODE_COLOR | FLAG_SPEED));
        assert_eq!(plan_c(&c, Effect::Rainbow { speed: 10 }, 100).unwrap().mode.name, "Static");
    }

    #[test]
    fn missing_rainbow_falls_back_to_static_white() {
        let p = plan_c(&ctrl(), Effect::Rainbow { speed: 10 }, 200).unwrap();
        assert_eq!(p.mode.name, "Static");
        assert_eq!(p.mode.colors, vec![[255, 255, 255]]);
    }

    #[test]
    fn off_without_off_mode_is_black_direct() {
        let mut c = ctrl();
        c.modes.remove(1);
        c.modes.remove(1);
        let p = plan_c(&c, Effect::Off, 100).unwrap();
        assert_eq!(p.mode.name, "Direct");
        assert_eq!(p.leds.unwrap(), vec![[0, 0, 0]; 3]);
    }

    #[test]
    fn zone_plan_uses_zone_modes_and_led_count() {
        let zmodes = vec![mode("Direct", FLAG_PER_LED), mode("Flashing", FLAG_MODE_COLOR | FLAG_SPEED)];
        let p = plan(&zmodes, 4, Effect::Static(Rgb(0, 0, 255)), 100).unwrap();
        assert_eq!((p.mode_index, p.leds.unwrap()), (0, vec![[0, 0, 255]; 4]));
        let p = plan_by(&zmodes, 4, Effect::Breathing { color: Rgb(255, 255, 255), speed: 100 }, 100, Some(&["Flashing", "Blinking"])).unwrap();
        assert_eq!((p.mode.name.as_str(), p.mode.speed), ("Flashing", 4));
        assert!(plan(&[], 4, Effect::Off, 100).is_err());
    }

    #[test]
    fn flat_leds_per_zone() {
        let z = |n| Zone { leds_count: n, ..Zone::default() };
        let c = Controller { zones: vec![z(2), z(0), z(1)], colors: vec![[0; 3]; 3], ..Controller::default() };
        let own = [(0, Effect::Static(Rgb(255, 0, 0)), 100), (2, Effect::Rainbow { speed: 5 }, 50)];
        assert_eq!(flat_leds(&c, (Effect::Static(Rgb(0, 255, 0)), 100), &own), vec![[255, 0, 0], [255, 0, 0], [127, 127, 127]]);
        assert_eq!(flat_leds(&c, (Effect::Off, 100), &[]), vec![[0; 3]; 3]);
    }

    #[test]
    fn flat_plan_needs_per_led_mode() {
        let z = Zone { leds_count: 3, ..Zone::default() };
        let mut c = Controller { zones: vec![z], ..ctrl() };
        let p = flat_plan(&c, (Effect::Static(Rgb(1, 2, 3)), 100), &[]).unwrap();
        assert_eq!((p.mode.name.as_str(), p.mode.color_mode, p.leds.unwrap()), ("Direct", COLOR_MODE_PER_LED, vec![[1, 2, 3]; 3]));
        c.modes.remove(0);
        assert!(flat_plan(&c, (Effect::Off, 100), &[]).is_none());
    }

    #[test]
    fn inverted_speed_range() {
        assert_eq!(lerp(10, 0, 100), 0);
        assert_eq!(lerp(10, 0, 0), 10);
    }
}
