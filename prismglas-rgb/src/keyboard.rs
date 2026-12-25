//! Sharkoon SKILLER SGK25: colours over the cable. OpenRGB leaves keyboards with this USB id (258A:0049) alone, because many
//! different ones share it and a wrong *settings* report destroys some of them.
//! So: only the keyboard that calls itself SKILLER SGK25. The keys take report 8, the live picture of their LEDs. It lives in the
//! keyboard's memory until the power goes, nothing is stored. The light at the sides is not in that picture, it is a setting:
//! see `edge`, the only place that sends reports 5 and 6, and only for the settings page.
//! Layout of report 8 after github.com/slimani-dev/k631 and github.com/Saka-CS/redragon-ks82b-rgb.

use crate::{Effect, Rgb, RgbError};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::HSTRING;
use windows::Win32::Devices::DeviceAndDriverInstallation::{CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS};
use windows::Win32::Devices::HumanInterfaceDevice::{HidD_FreePreparsedData, HidD_GetFeature, HidD_GetHidGuid, HidD_GetPreparsedData, HidD_GetProductString, HidD_SetFeature, HidP_GetCaps, HidP_GetValueCaps, HidP_Feature, HIDP_CAPS, HIDP_VALUE_CAPS, PHIDP_PREPARSED_DATA};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};

pub const NAME: &str = "SKILLER SGK25";
const REPORT: u8 = 8;
const LEN: usize = 382;
const LEDS: usize = 126;
/// The LEDs are numbered downwards, column by column.
const ROWS: usize = 6;
const COLUMNS: usize = 16;
/// While the keyboard plays an effect of its own, one picture is not shown, 20 in a row are; after that single ones are enough (tried on a real SGK25).
const FRAMES: u32 = 20;
const GAP: Duration = Duration::from_millis(50);

/// Name of the zone for the light at both sides.
pub const EDGE: &str = "Side light";
/// The settings page is flash at C600. The keyboard writes to ANY address it is told, its own program included (B600 on this
/// model, where sister models keep their settings): never make this a parameter.
const SETTINGS: u8 = 0xC6;
const SETTINGS_LEN: usize = 1032;
/// The keyboard answers with 8 bytes of header and 254 of the page, and fills in the rest of the page by itself when written.
const PAGE: std::ops::Range<usize> = 8..262;
/// Effect, colour, brightness, speed of the side light in that answer.
const EDGE_AT: std::ops::Range<usize> = 0x1C..0x20;

/// Kept open: it belongs to the checked keyboard and dies when that is pulled out. Asking for the name before every picture failed now and then.
static OPEN: Mutex<Option<Handle>> = Mutex::new(None);

/// One key: its LED, what is printed on it (German layout), and where it lies, in widths of a normal key.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub led: usize,
    pub name: &'static str,
    pub x: f32,
    pub y: f32,
    pub w: f32,
}

const fn k(led: usize, name: &'static str, x: f32, y: f32, w: f32) -> Key {
    Key { led, name, x, y, w }
}

/// The 81 keys after the drawing in the manual, row by row.
pub const KEYS: [Key; 81] = [
    k(0, "Esc", 0.0, 0.0, 1.0),
    k(12, "F1", 2.0, 0.0, 1.0),
    k(18, "F2", 3.0, 0.0, 1.0),
    k(24, "F3", 4.0, 0.0, 1.0),
    k(30, "F4", 5.0, 0.0, 1.0),
    k(36, "F5", 6.5, 0.0, 1.0),
    k(42, "F6", 7.5, 0.0, 1.0),
    k(48, "F7", 8.5, 0.0, 1.0),
    k(54, "F8", 9.5, 0.0, 1.0),
    k(60, "F9", 11.0, 0.0, 1.0),
    k(66, "F10", 12.0, 0.0, 1.0),
    k(72, "F11", 13.0, 0.0, 1.0),
    k(78, "F12", 14.0, 0.0, 1.0),
    k(1, "^", 0.0, 1.0, 1.0),
    k(7, "1", 1.0, 1.0, 1.0),
    k(13, "2", 2.0, 1.0, 1.0),
    k(19, "3", 3.0, 1.0, 1.0),
    k(25, "4", 4.0, 1.0, 1.0),
    k(31, "5", 5.0, 1.0, 1.0),
    k(37, "6", 6.0, 1.0, 1.0),
    k(43, "7", 7.0, 1.0, 1.0),
    k(49, "8", 8.0, 1.0, 1.0),
    k(55, "9", 9.0, 1.0, 1.0),
    k(61, "0", 10.0, 1.0, 1.0),
    k(67, "ß", 11.0, 1.0, 1.0),
    k(73, "´", 12.0, 1.0, 1.0),
    k(79, "←", 13.0, 1.0, 2.0),
    k(97, "Bild↑", 15.5, 1.0, 1.0),
    k(2, "Tab", 0.0, 2.0, 1.5),
    k(8, "Q", 1.5, 2.0, 1.0),
    k(14, "W", 2.5, 2.0, 1.0),
    k(20, "E", 3.5, 2.0, 1.0),
    k(26, "R", 4.5, 2.0, 1.0),
    k(32, "T", 5.5, 2.0, 1.0),
    k(38, "Z", 6.5, 2.0, 1.0),
    k(44, "U", 7.5, 2.0, 1.0),
    k(50, "I", 8.5, 2.0, 1.0),
    k(56, "O", 9.5, 2.0, 1.0),
    k(62, "P", 10.5, 2.0, 1.0),
    k(68, "Ü", 11.5, 2.0, 1.0),
    k(74, "+", 12.5, 2.0, 1.0),
    k(81, "Enter", 13.5, 2.0, 1.5),
    k(86, "Entf", 15.5, 2.0, 1.0),
    k(3, "Caps", 0.0, 3.0, 1.75),
    k(9, "A", 1.75, 3.0, 1.0),
    k(15, "S", 2.75, 3.0, 1.0),
    k(21, "D", 3.75, 3.0, 1.0),
    k(27, "F", 4.75, 3.0, 1.0),
    k(33, "G", 5.75, 3.0, 1.0),
    k(39, "H", 6.75, 3.0, 1.0),
    k(45, "J", 7.75, 3.0, 1.0),
    k(51, "K", 8.75, 3.0, 1.0),
    k(57, "L", 9.75, 3.0, 1.0),
    k(63, "Ö", 10.75, 3.0, 1.0),
    k(69, "Ä", 11.75, 3.0, 1.0),
    k(75, "#", 12.75, 3.0, 1.0),
    k(98, "Bild↓", 15.5, 3.0, 1.0),
    k(4, "Shift", 0.0, 4.0, 1.25),
    k(10, "<", 1.25, 4.0, 1.0),
    k(16, "Y", 2.25, 4.0, 1.0),
    k(22, "X", 3.25, 4.0, 1.0),
    k(28, "C", 4.25, 4.0, 1.0),
    k(34, "V", 5.25, 4.0, 1.0),
    k(40, "B", 6.25, 4.0, 1.0),
    k(46, "N", 7.25, 4.0, 1.0),
    k(52, "M", 8.25, 4.0, 1.0),
    k(58, ",", 9.25, 4.0, 1.0),
    k(64, ".", 10.25, 4.0, 1.0),
    k(70, "-", 11.25, 4.0, 1.0),
    k(82, "Shift", 12.25, 4.0, 1.75),
    k(94, "↑", 14.5, 4.0, 1.0),
    k(5, "Strg", 0.0, 5.0, 1.25),
    k(11, "Win", 1.25, 5.0, 1.25),
    k(17, "Alt", 2.5, 5.0, 1.25),
    k(35, " ", 3.75, 5.0, 6.25),
    k(53, "AltGr", 10.0, 5.0, 1.0),
    k(59, "Fn", 11.0, 5.0, 1.0),
    k(65, "Strg", 12.0, 5.0, 1.0),
    k(89, "←", 13.5, 5.0, 1.0),
    k(95, "↓", 14.5, 5.0, 1.0),
    k(101, "→", 15.5, 5.0, 1.0),
];

struct Handle(HANDLE);

// SAFETY: a file handle may be used from any thread.
unsafe impl Send for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateFileW and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn open(path: &str, access: u32) -> Option<Handle> {
    // SAFETY: the string outlives the call.
    unsafe { CreateFileW(&HSTRING::from(path), access, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) }.ok().map(Handle)
}

/// Path of the part of the keyboard that takes the picture. Only asks, sends nothing.
pub fn find() -> Option<String> {
    find_part(REPORT, LEN)
}

fn find_part(report: u8, len: usize) -> Option<String> {
    interfaces().into_iter().find(|p| p.to_ascii_lowercase().contains("vid_258a&pid_0049&mi_01") && open(p, 0).is_some_and(|h| is_ours(&h, report, len)))
}

/// The name, and exactly one feature report on the maker's own page: this one, with this length.
fn is_ours(h: &Handle, report: u8, len: usize) -> bool {
    let mut name = [0u16; 126];
    let mut data = PHIDP_PREPARSED_DATA::default();
    // While it takes pictures it sometimes does not answer at once.
    // SAFETY: the buffer is passed with its size.
    let named = (0..5).any(|i| {
        std::thread::sleep(GAP * i);
        unsafe { HidD_GetProductString(h.0, name.as_mut_ptr().cast(), size_of_val(&name) as u32) }
    });
    // SAFETY: buffers are passed with their size; the parsed data is freed after its last use.
    unsafe {
        if !named || !HidD_GetPreparsedData(h.0, &mut data) {
            return false;
        }
        let mut caps = HIDP_CAPS::default();
        let mut values = [HIDP_VALUE_CAPS::default(); 4];
        let mut n = values.len() as u16;
        let _ = HidP_GetCaps(data, &mut caps);
        let _ = HidP_GetValueCaps(HidP_Feature, values.as_mut_ptr(), &mut n, data);
        let _ = HidD_FreePreparsedData(data);
        let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
        String::from_utf16_lossy(&name[..end]).trim() == NAME && (caps.UsagePage, caps.FeatureReportByteLength as usize, n) == (0xFF00, len, 1) && values[0].ReportID == report
    }
}

fn hue(h: f32) -> Rgb {
    let ch = |o: f32| ((((h * 6.0 + o) % 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0) * 255.0) as u8;
    Rgb(ch(0.0), ch(4.0), ch(2.0))
}

/// The keyboard cannot move by itself: someone has to `play` these.
pub fn moves(effect: Effect) -> bool {
    matches!(effect, Effect::Breathing { .. } | Effect::ColorCycle { .. } | Effect::Rainbow { .. })
}

/// Where in its round (0..1) an effect is after `t`; `slow` and `fast` = seconds per round at speed 0 and 100.
fn round(t: Duration, speed: u8, slow: f64, fast: f64) -> f32 {
    (t.as_secs_f64() / (slow + (fast - slow) * f64::from(speed.min(100)) / 100.0)).fract() as f32
}

/// The picture of an effect at the time `t`.
fn frame(effect: Effect, brightness: u8, t: Duration) -> [u8; LEN] {
    let mut out = [0u8; LEN];
    out[..4].copy_from_slice(&[REPORT, 0x0A, 0x7A, 0x01]);
    let mut level = f32::from(brightness.min(100)) / 100.0;
    if let Effect::Breathing { speed, .. } = effect {
        // Squared: LEDs look bright early, so the eye sees an even breath.
        level *= ((1.0 - (round(t, speed, 8.0, 1.5) * std::f32::consts::TAU).cos()) / 2.0).powi(2);
    }
    for (i, led) in out[4..].as_chunks_mut::<3>().0.iter_mut().enumerate().take(LEDS) {
        let Rgb(r, g, b) = match effect {
            Effect::Off => Rgb(0, 0, 0),
            Effect::Static(c) | Effect::Breathing { color: c, .. } => c,
            Effect::ColorCycle { speed } => hue(round(t, speed, 24.0, 3.0)),
            Effect::Rainbow { speed } => hue((1.0 + (i / ROWS) as f32 / COLUMNS as f32 - round(t, speed, 12.0, 1.5)).fract()),
        };
        *led = [r, g, b].map(|c| (f32::from(c) * level) as u8);
    }
    out
}

/// Set for good, also while an effect of the keyboard is running. Takes a second. Moving effects are left to `play`.
pub fn apply(effect: Effect, brightness: u8) -> Result<(), RgbError> {
    if moves(effect) { Ok(()) } else { send(&frame(effect, brightness, Duration::ZERO), true) }
}

/// A colour per key, in the order of `KEYS`; missing ones stay dark.
pub fn picture(keys: &[Rgb], brightness: u8) -> Result<(), RgbError> {
    send(&picture_frame(keys, brightness), true)
}

fn picture_frame(keys: &[Rgb], brightness: u8) -> [u8; LEN] {
    let mut out = frame(Effect::Off, 0, Duration::ZERO);
    for (key, c) in KEYS.iter().zip(keys) {
        let at = 4 + 3 * key.led;
        out[at..at + 3].copy_from_slice(&[c.0, c.1, c.2].map(|c| (u32::from(c) * u32::from(brightness.min(100)) / 100) as u8));
    }
    out
}

/// One picture of an effect, for colours that change often. The first one goes the long way.
pub fn play(effect: Effect, brightness: u8, t: Duration) -> Result<(), RgbError> {
    send(&frame(effect, brightness, t), false)
}

fn send(f: &[u8; LEN], long: bool) -> Result<(), RgbError> {
    let bad = |t: &str| RgbError(format!("{NAME}: {t}"));
    let mut open_one = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    let known = open_one.take();
    let n = if long || known.is_none() { FRAMES } else { 1 };
    let h = known.or_else(|| find().and_then(|p| open(&p, GENERIC_READ.0 | GENERIC_WRITE.0))).ok_or_else(|| bad("not connected"))?;
    for i in 0..n {
        if i > 0 {
            std::thread::sleep(GAP);
        }
        // It says no now and then, above all right after storing the side light.
        let taken = (0..3).any(|i| {
            std::thread::sleep(GAP * i);
            // SAFETY: the report has the length the keyboard asked for (checked in `find`).
            unsafe { HidD_SetFeature(h.0, f.as_ptr().cast(), LEN as u32) }
        });
        if !taken {
            return Err(bad("did not take the colours")); // the handle is dropped: next time it is looked for again
        }
    }
    *open_one = Some(h);
    Ok(())
}

/// The side light as the keyboard's own setting. Its LEDs have fixed colours (one wire each, where a key has three): there is
/// only off, still, a wave and breathing.
fn edge_look(effect: Effect, brightness: u8) -> [u8; 4] {
    const WHITE: u8 = 6; // only the red part of this colour reaches the LEDs
    let fifth = |v: u8| (v.min(100) + 12) / 25;
    let (mode, speed) = match effect {
        Effect::Off => (0, 2),
        _ if brightness == 0 => (0, 2),
        Effect::Rainbow { speed } => (1, fifth(speed)),
        Effect::Static(_) | Effect::ColorCycle { .. } => (3, 2),
        Effect::Breathing { speed, .. } => (4, fifth(speed)),
    };
    [mode, WHITE, brightness.min(100).div_ceil(25), speed]
}

/// Is this the settings page as an SGK25 has it? Both marks, and values in the four places that make sense there.
fn is_settings(a: &[u8; SETTINGS_LEN]) -> bool {
    a[..8] == [6, 0x83, SETTINGS, 0, 0, 0, 0, 0] && a[0x0E..0x10] == [0x5A, 0xA5] && a[0x89..0x8B] == [0x5A, 0xA5] && a[EDGE_AT].iter().zip([4, 6, 4, 4]).all(|(v, max)| *v <= max)
}

/// The page back to the keyboard with nothing changed but the side light.
fn settings_with(answer: &[u8; SETTINGS_LEN], look: [u8; 4]) -> [u8; SETTINGS_LEN] {
    let mut out = [0u8; SETTINGS_LEN];
    out[..3].copy_from_slice(&[6, 0x03, SETTINGS]);
    out[PAGE].copy_from_slice(&answer[PAGE]);
    out[EDGE_AT].copy_from_slice(&look);
    out
}

struct Settings {
    ask: Handle,
    data: Handle,
}

impl Settings {
    fn open() -> Option<Settings> {
        let part = |report, len| find_part(report, len).and_then(|p| open(&p, GENERIC_READ.0 | GENERIC_WRITE.0));
        Some(Settings { ask: part(5, 6)?, data: part(6, SETTINGS_LEN)? })
    }

    /// `Ok(None)` = an answer, but not the page of an SGK25. `Err` = none at all: it is deaf now and then for up to a second,
    /// above all after pictures. Only counts if it comes twice alike: a picture for the keys may get in between.
    fn read(&self) -> Result<Option<[u8; SETTINGS_LEN]>, RgbError> {
        let once = || {
            let mut a = [0u8; SETTINGS_LEN];
            a[0] = 6;
            // SAFETY: both buffers have the length of their report (checked in `find_part`).
            unsafe {
                HidD_SetFeature(self.ask.0, [5u8, 0x83, SETTINGS, 0, 0, 0].as_ptr().cast(), 6) && {
                    std::thread::sleep(GAP);
                    HidD_GetFeature(self.data.0, a.as_mut_ptr().cast(), SETTINGS_LEN as u32)
                }
            }
            .then_some(a)
        };
        let mut answered = false;
        for i in 0..6 {
            std::thread::sleep(2 * GAP * i);
            if let Some(a) = once() {
                answered = true;
                if is_settings(&a) && once() == Some(a) {
                    return Ok(Some(a));
                }
            }
        }
        if answered { Ok(None) } else { Err(RgbError(format!("{NAME}: does not answer"))) }
    }
}

/// This keyboard has a side light we know how to set. Changes nothing.
pub fn has_edge() -> bool {
    static SEEN: AtomicBool = AtomicBool::new(false);
    if !SEEN.load(Relaxed) && Settings::open().is_some_and(|s| !matches!(s.read(), Ok(None))) {
        SEEN.store(true, Relaxed);
    }
    SEEN.load(Relaxed)
}

/// Sets the light at the sides. It is stored in the keyboard, so it is only written if it is not so already.
/// Afterwards the keyboard shows its own effect on the keys: send their picture after this, not before.
pub fn edge(effect: Effect, brightness: u8) -> Result<(), RgbError> {
    /// What was set last. Asking the keyboard every time a colour of the keys changes would only get in its way.
    static SHOWN: Mutex<Option<[u8; 4]>> = Mutex::new(None);
    let look = edge_look(effect, brightness);
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    if *shown == Some(look) {
        return Ok(());
    }
    let Some(s) = Settings::open() else { return Ok(()) };
    let Some(now) = s.read()? else { return Ok(()) }; // none that we know
    let new = settings_with(&now, look);
    // The keyboard uses one buffer for the cable and for storing by itself (after FN keys). If both meet, the page is lost and it
    // goes back to factory settings (seen once in 17 writes). Then the whole page is sent again: it holds the settings of the user.
    let mut ok = now[PAGE] == new[PAGE];
    for i in 0..3 {
        if ok {
            break;
        }
        std::thread::sleep(20 * GAP * i);
        // SAFETY: the buffer has the length of the report (checked in `find_part`).
        let sent = unsafe { HidD_SetFeature(s.data.0, new.as_ptr().cast(), SETTINGS_LEN as u32) };
        std::thread::sleep(6 * GAP); // it writes its flash
        ok = sent && matches!(s.read(), Ok(Some(a)) if a[PAGE] == new[PAGE]);
    }
    if !ok {
        return Err(RgbError(format!("{NAME}: did not take the side light")));
    }
    *shown = Some(look);
    Ok(())
}

fn interfaces() -> Vec<String> {
    // SAFETY: the buffer has the length the size call asked for.
    unsafe {
        let guid = HidD_GetHidGuid();
        let mut len = 0u32;
        if CM_Get_Device_Interface_List_SizeW(&mut len, &guid, None, CM_GET_DEVICE_INTERFACE_LIST_PRESENT) != CR_SUCCESS {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        if CM_Get_Device_Interface_ListW(&guid, None, &mut buf, CM_GET_DEVICE_INTERFACE_LIST_PRESENT) != CR_SUCCESS {
            return Vec::new();
        }
        buf.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_live_picture() {
        let s = Duration::from_secs;
        for e in [Effect::Off, Effect::Static(Rgb(200, 100, 0)), Effect::Rainbow { speed: 50 }] {
            assert_eq!(frame(e, 100, s(3))[..4], [8, 0x0A, 0x7A, 1], "never another report");
        }
        let f = frame(Effect::Static(Rgb(200, 100, 0)), 50, s(0));
        assert_eq!((&f[4..7], &f[379..]), (&[100, 50, 0][..], &[100, 50, 0][..]));
        let r = frame(Effect::Rainbow { speed: 0 }, 100, s(0));
        assert!(r[4..7] == r[4 + 15..7 + 15] && r[4..7] != r[4 + 18..7 + 18], "a column has one colour");
    }

    #[test]
    fn only_the_side_light_changes() {
        let mut a = [0u8; SETTINGS_LEN];
        for (i, b) in a[PAGE].iter_mut().enumerate() {
            *b = i as u8;
        }
        a[..8].copy_from_slice(&[6, 0x83, 0xC6, 0, 0, 0, 0, 0]);
        for at in [0x0E, 0x89] {
            a[at..at + 2].copy_from_slice(&[0x5A, 0xA5]);
        }
        a[EDGE_AT].copy_from_slice(&[4, 6, 1, 4]);
        assert!(is_settings(&a));
        let w = settings_with(&a, [3, 6, 4, 2]);
        assert_eq!(w[..8], [6, 3, 0xC6, 0, 0, 0, 0, 0], "never another address: it could be the program of the keyboard");
        let changed: Vec<usize> = PAGE.filter(|i| a[*i] != w[*i]).collect();
        assert_eq!(changed, [0x1C, 0x1E, 0x1F]);
        assert!(w[PAGE.end..].iter().all(|b| *b == 0));
        for (at, v) in [(2, 0xB6), (0x0E, 0), (0x89, 0), (0x1C, 5), (0x1D, 7)] {
            let mut b = a;
            b[at] = v;
            assert!(!is_settings(&b), "byte {at:02x}");
        }
    }

    #[test]
    fn side_light_looks() {
        let c = Rgb(0, 0, 255);
        assert_eq!(edge_look(Effect::Off, 100)[0], 0);
        assert_eq!(edge_look(Effect::Static(c), 0)[0], 0, "no brightness is off");
        assert_eq!(edge_look(Effect::Static(c), 1), [3, 6, 1, 2]);
        assert_eq!(edge_look(Effect::Rainbow { speed: 0 }, 100), [1, 6, 4, 0]);
        assert_eq!(edge_look(Effect::Breathing { color: c, speed: 255 }, 255), [4, 6, 4, 4]);
    }

    #[test]
    fn a_colour_per_key() {
        let mut leds: Vec<usize> = KEYS.iter().map(|k| k.led).collect();
        leds.sort_unstable();
        leds.dedup();
        assert!(leds.len() == KEYS.len() && leds[80] < LEDS, "every key has a LED of its own");
        for (a, b) in KEYS.iter().zip(&KEYS[1..]) {
            assert!(a.y < b.y || a.x + a.w <= b.x, "{} and {} overlap", a.name, b.name);
        }
        let f = picture_frame(&[Rgb(200, 0, 0), Rgb(0, 100, 0)], 50);
        assert_eq!((&f[..4], &f[4 + 3 * KEYS[0].led..][..3], &f[4 + 3 * KEYS[1].led..][..3]), (&[8, 0x0A, 0x7A, 1][..], &[100, 0, 0][..], &[0, 50, 0][..]));
        assert_eq!(f[4..].iter().filter(|b| **b != 0).count(), 2, "the others stay dark");
        assert_eq!(picture_frame(&[Rgb(1, 1, 1); 200], 100).len(), LEN, "too many colours are left out");
    }

    #[test]
    fn effects_move() {
        let s = Duration::from_secs;
        let at = |e, t| { let f = frame(e, 100, t); [f[4], f[5], f[6]] };
        let breath = Effect::Breathing { color: Rgb(200, 100, 0), speed: 0 };
        assert_eq!((at(breath, s(0)), at(breath, s(4)), at(breath, s(8))), ([0, 0, 0], [200, 100, 0], [0, 0, 0]));
        let cycle = Effect::ColorCycle { speed: 0 };
        assert_eq!((at(cycle, s(0)), at(cycle, s(8)), at(cycle, s(24 * 100_000))), ([255, 0, 0], [0, 255, 0], [255, 0, 0]), "also after a month");
        let f = frame(cycle, 100, s(5));
        assert_eq!(f[4..7], f[379..], "all keys alike");
        let rainbow = Effect::Rainbow { speed: 100 };
        assert_ne!(at(rainbow, s(0)), at(rainbow, Duration::from_millis(500)));
        assert!(moves(breath) && moves(cycle) && moves(rainbow) && !moves(Effect::Off) && !moves(Effect::Static(Rgb(1, 2, 3))));
    }
}
