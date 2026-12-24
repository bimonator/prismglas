//! Sharkoon SKILLER SGK25: colours over the cable. OpenRGB leaves keyboards with this USB id (258A:0049) alone, because many
//! different ones share it and a wrong *settings* report destroys some of them.
//! So: only the keyboard that calls itself SKILLER SGK25, and only report 8, the live picture of its LEDs. It lives in the
//! keyboard's memory until the power goes, nothing is stored. Reports 5 and 6 (settings, firmware) are never sent.
//! Layout of report 8 after github.com/slimani-dev/k631 and github.com/Saka-CS/redragon-ks82b-rgb.

use crate::{Effect, Rgb, RgbError};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::HSTRING;
use windows::Win32::Devices::DeviceAndDriverInstallation::{CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS};
use windows::Win32::Devices::HumanInterfaceDevice::{HidD_FreePreparsedData, HidD_GetHidGuid, HidD_GetPreparsedData, HidD_GetProductString, HidD_SetFeature, HidP_GetCaps, HidP_GetValueCaps, HidP_Feature, HIDP_CAPS, HIDP_VALUE_CAPS, PHIDP_PREPARSED_DATA};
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

/// Kept open: it belongs to the checked keyboard and dies when that is pulled out. Asking for the name before every picture failed now and then.
static OPEN: Mutex<Option<Handle>> = Mutex::new(None);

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
    interfaces().into_iter().find(|p| p.to_ascii_lowercase().contains("vid_258a&pid_0049&mi_01") && open(p, 0).is_some_and(|h| is_ours(&h)))
}

/// The name, and exactly one feature report: number 8 with 381 bytes on the maker's own page.
fn is_ours(h: &Handle) -> bool {
    let mut name = [0u16; 126];
    let mut data = PHIDP_PREPARSED_DATA::default();
    // While it takes pictures it sometimes does not answer at once.
    // SAFETY: the buffer is passed with its size.
    let named = (0..3).any(|i| {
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
        String::from_utf16_lossy(&name[..end]).trim() == NAME && (caps.UsagePage, caps.FeatureReportByteLength as usize, n) == (0xFF00, LEN, 1) && values[0].ReportID == REPORT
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
        // SAFETY: the report has the length the keyboard asked for (checked in `find`).
        if !unsafe { HidD_SetFeature(h.0, f.as_ptr().cast(), LEN as u32) } {
            return Err(bad("did not take the colours")); // the handle is dropped: next time it is looked for again
        }
    }
    *open_one = Some(h);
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
