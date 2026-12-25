//! Lights that change by themselves, without a window: the colour of the running game, or always that of the screen,
//! and the moving effects of a keyboard that cannot move by itself.
//! `prismglas.exe --apply` stays for this if it is switched on. The lighting server only runs while there is something to show.

use crate::config::{self, Follow, Kind, Light, Prefs, RgbState};
use crate::{rgbwork, Paths};
use prismglas_rgb::{keyboard, Device, Rgb, RgbManager};
use prismglas_sys::{games, picture, screen};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;

/// Between two looks at the screen; the colour glides there in `STEPS`.
const LOOK: Duration = Duration::from_millis(1000);
const STEPS: u32 = 5;
/// While waiting for a game.
const IDLE: Duration = Duration::from_secs(3);
/// Sent again now and then: a device may have been plugged in or woken up.
const AGAIN: Duration = Duration::from_secs(60);
const LIST: Duration = Duration::from_secs(30);

/// Between two pictures of a moving keyboard effect.
const FRAME: Duration = Duration::from_millis(50);

/// The automatic colour is on the lights: the keyboard effect waits.
static PAUSED: AtomicBool = AtomicBool::new(false);

type Color = [u8; 3];

/// The look of the keyboard, if somebody has to move it.
pub fn moving(s: &RgbState) -> Option<Light> {
    s.device(keyboard::NAME).map(|d| d.light).filter(|l| keyboard::moves(l.effect()))
}

/// In the background, with the files of this window. A second one ends at once, and each ends by itself when there is nothing left to do.
pub fn start(p: &Paths) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--follow").arg("--rgb-config").arg(&p.rgb).arg("--openrgb-dir").arg(&p.openrgb).spawn();
    }
}

/// Plays the keyboard effect picture by picture, until the process ends.
fn play(rgb: &Path) {
    let start = Instant::now();
    let (mut look, mut read) = (None, None::<Instant>);
    loop {
        if read.is_none_or(|r| r.elapsed() > Duration::from_millis(500)) {
            (look, read) = (config::load_rgb(rgb).map_or(look, |s| moving(&s)), Some(Instant::now()));
        }
        std::thread::sleep(match look.filter(|_| !PAUSED.load(SeqCst)) {
            Some(l) if keyboard::play(l.effect(), l.brightness, start.elapsed()).is_ok() => FRAME,
            Some(_) => IDLE, // pulled out
            None => 5 * FRAME,
        });
    }
}

fn far(a: Color, b: Color) -> bool {
    a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 10)
}

/// `k` of `n` steps on the way from `a` to `b`.
fn between(a: Color, b: Color, k: u32, n: u32) -> Color {
    std::array::from_fn(|i| ((u32::from(a[i]) * (n - k) + u32::from(b[i]) * k) / n) as u8)
}

struct Lights {
    openrgb: PathBuf,
    server: Option<(RgbManager, Vec<(Device, String)>)>,
    /// When the device list was read.
    read: Instant,
}

impl Lights {
    fn start(&mut self) {
        // Looked at again now and then: a wireless mouse may have woken up.
        let m = match self.server.take() {
            Some(s) if self.read.elapsed() < LIST => return self.server = Some(s),
            Some((m, _)) => Ok(m),
            None => RgbManager::start(&self.openrgb),
        };
        self.read = Instant::now();
        self.server = m.and_then(|m| m.devices().map(|d| (config::device_keys(&d), d, m))).ok().map(|(k, d, m)| (m, d.into_iter().zip(k).collect()));
    }

    /// `live` = the colour changes often: only devices that do not store it.
    fn show(&mut self, saved: &RgbState, c: Color, live: bool) -> bool {
        self.start();
        let Some((m, devices)) = &self.server else { return false };
        if !PAUSED.swap(true, SeqCst) {
            std::thread::sleep(2 * FRAME); // a picture may be on its way
        }
        let mut ok = true;
        for (d, key) in devices {
            // Only what the user set up here, and what is off stays off.
            let Some(cfg) = saved.device(key).filter(|c| c.light.kind != Kind::Off) else { continue };
            ok &= if live {
                let sizes: Vec<(String, u32)> = cfg.zones.iter().filter_map(|z| Some((z.name.clone(), z.leds?))).collect();
                m.paint(d.index, Rgb(c[0], c[1], c[2]), cfg.light.brightness, &sizes).is_ok()
            } else {
                // Has to stay without the server.
                let mut cfg = cfg.clone();
                (cfg.light.kind, cfg.light.color) = (Kind::Static, c);
                cfg.zones.iter_mut().filter(|z| z.name != keyboard::EDGE).for_each(|z| z.own = None); // its colours are fixed
                rgbwork::apply_state(m, d.index, &cfg).is_ok()
            };
        }
        if !ok {
            self.server = None; // the window took its server along when it closed: start our own next time
        }
        ok
    }

    /// Everything as the user set it.
    fn back(&mut self, saved: &RgbState) {
        self.start();
        if let Some((m, devices)) = self.server.take() {
            for (d, key) in &devices {
                if let Some(cfg) = saved.device(key) {
                    let _ = rgbwork::apply_state(&m, d.index, cfg);
                }
            }
            std::thread::sleep(Duration::from_secs(1)); // the hardware needs a moment
        }
        PAUSED.store(false, SeqCst);
    }
}

/// Runs until the switch is off. A second one ends at once.
pub fn run(p: &Paths) {
    // SAFETY: static string; the handle lives until the process ends.
    let _one = unsafe {
        let m = CreateMutexW(None, false, w!("Local\\PrismglasFollow"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        m
    };
    let mut lights = Lights { openrgb: p.openrgb.clone(), server: None, read: Instant::now() };
    let mut folders = (games::folders(), Instant::now());
    let mut cover: Option<(u32, Option<Color>)> = None;
    let mut shown: Option<(Color, Instant)> = None;
    let mut before = RgbState::default();
    let rgb = p.rgb.clone();
    std::thread::spawn(move || play(&rgb));
    loop {
        let mode = Prefs::load(&p.prefs).follow;
        let saved = config::load_rgb(&p.rgb).unwrap_or_else(|| before.clone());
        if mode == Follow::Off {
            if shown.take().is_some() {
                lights.back(&saved);
            }
            if moving(&saved).is_none() {
                return;
            }
            std::thread::sleep(LOOK);
            continue;
        }
        // Set anew in the window, which showed it at once.
        let changed = saved != before;
        before = saved.clone();
        let steam = (mode == Follow::Game).then(games::running).flatten();
        if let Some(id) = steam.filter(|id| cover.is_none_or(|c| c.0 != *id)) {
            cover = Some((id, games::cover_of(id).and_then(|f| picture::load(&f, 128)).and_then(|x| picture::main_color(&x.px))));
        }
        if folders.1.elapsed() > Duration::from_secs(900) {
            folders = (games::folders(), Instant::now());
        }
        let own = steam.and(cover).and_then(|c| c.1);
        // Games of other shops have no cover here: then the screen decides.
        let playing = mode == Follow::Screen || steam.is_some() || screen::front_program().is_some_and(|f| folders.0.iter().any(|g| f.starts_with(g)));
        let live = own.is_none();
        let want = match own {
            Some(c) => Some(c),
            None if playing => screen::small().and_then(|px| picture::main_color(&px)).or(shown.map(|s| s.0)),
            None => None,
        };
        let Some(want) = want else {
            if shown.take().is_some() {
                lights.back(&saved);
            }
            std::thread::sleep(if playing { LOOK } else { IDLE });
            continue;
        };
        let pause = if live { LOOK } else { IDLE };
        let due = match shown {
            Some((c, at)) => changed || far(c, want) || (live && at.elapsed() > AGAIN),
            None => true,
        };
        if !due {
            std::thread::sleep(pause);
            continue;
        }
        let from = shown.map(|s| s.0).filter(|c| live && far(*c, want));
        let steps = if from.is_some() { STEPS } else { 1 };
        for k in 1..=steps {
            let c = from.map_or(want, |f| between(f, want, k, steps));
            if !lights.show(&saved, c, live) {
                break;
            }
            std::thread::sleep(pause / steps);
        }
        shown = Some((want, Instant::now()));
        if lights.server.is_none() {
            shown = None;
            PAUSED.store(false, SeqCst);
            std::thread::sleep(IDLE); // no server, try again
        } else if !live {
            // One colour for the whole game: nobody has to keep the server for it.
            std::thread::sleep(Duration::from_secs(1));
            lights.server = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_moving_keyboard_is_played() {
        let mut s = RgbState::default();
        s.device_mut("B760 GAMING X DDR4").light.kind = Kind::Rainbow;
        assert!(moving(&s).is_none(), "the board moves by itself");
        s.device_mut(keyboard::NAME).light.kind = Kind::Static;
        assert!(moving(&s).is_none());
        s.device_mut(keyboard::NAME).light.kind = Kind::Breathing;
        assert_eq!(moving(&s).map(|l| l.kind), Some(Kind::Breathing));
    }

    #[test]
    fn colours_glide() {
        let (a, b) = ([0, 100, 255], [255, 100, 0]);
        assert_eq!((between(a, b, 0, 5), between(a, b, 5, 5), between(a, b, 1, 5)), (a, b, [51, 100, 204]));
        assert!(far(a, b) && !far([10, 10, 10], [15, 5, 10]));
    }
}
