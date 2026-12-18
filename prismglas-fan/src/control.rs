//! The safe control loop behind the service: one `tick` per 2 s reads the chip and writes fan duties.
//! Rules (each has a test below): never below 20 %, CPU >= 90 C = 100 %; no usable temperature or chip errors for 3 ticks =
//! BIOS gets the fans back; a fan that stops while we drive it goes to 100 %, then back to the BIOS; mode off / stop / panic
//! restore the originals; the originals are written to `originals.txt` (with a boot id) BEFORE the first write, so a
//! hard-killed process does not mistake our manual values for the BIOS state; after sleep the register is checked every tick.

use crate::state::{curve_percent, step_percent, FanState, Preset};
use crate::{clamp_percent, Executor, FanError, FanReading, Original, Result, SuperIo};
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

/// Ticks of silence (the machine slept, the process was frozen) after which all history is dropped.
const GAP_MS: u64 = 10_000;
/// Same boot = boot time within this many seconds (clock corrections move it a little).
const BOOT_TOL: i64 = 30;
const HOT_C: f32 = 90.0;
/// Ticks without writing after the fans were handed back (30 s), then the next try.
const HOLDOFF: u8 = 15;
/// Step mode goes down a level only this far below the point that raised it.
const HYSTERESIS_C: f32 = 4.0;
/// From here on no smoothing.
const WARM_C: f32 = 80.0;
const BAD_TICKS: u8 = 3;
const BOOST_AT: u8 = 3;
const GIVE_UP_AT: u8 = BOOST_AT + 5;

#[derive(Clone, Debug, PartialEq)]
pub struct FanStatus {
    pub id: String,
    pub rpm: Option<u32>,
    pub percent: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// Only fans that have spun at least once.
    pub fans: Vec<FanStatus>,
    /// The temperature the curves follow: CPU package, else the hottest board sensor.
    pub temp: Option<f32>,
    /// German, English.
    pub error: Option<(String, String)>,
}

#[derive(Clone, Copy, Default)]
struct Fan {
    seen: bool,
    written: Option<u8>,
    stall: u8,
    gave_up: bool,
    /// Raised each time the fan stopped at a low duty, so it does not swing between standstill and 100 %.
    floor: u8,
}

pub struct Controller<E: Executor> {
    sio: SuperIo<E>,
    file: PathBuf,
    boot: i64,
    fans: [Fan; 6],
    last_ms: Option<u64>,
    chip_bad: u8,
    temp_bad: u8,
    holdoff: u8,
    /// Smoothed temperature the curves follow.
    smooth: Option<f32>,
    error: Option<(String, String)>,
    last: Status,
}

fn plausible(t: &f32) -> bool {
    t.is_finite() && (1.0..=110.0).contains(t)
}

/// Going up: at once. Going down: at most 4 points per tick. Moves smaller than 2 points are ignored (no hunting);
/// 100 % is always taken.
fn ramp(prev: Option<u8>, raw: u8) -> u8 {
    match prev {
        None => raw,
        Some(p) if raw > p => {
            if raw - p < 2 && raw < 100 {
                p
            } else {
                raw
            }
        }
        Some(p) if p - raw < 2 => p,
        Some(p) => raw.max(p - 4),
    }
}

/// CPU spikes of a second or two (opening a program) must not make the fans howl: follow with about 6 s delay.
/// Step mode follows twice as slowly. From 80 C and on the first value there is no delay.
fn smooth(prev: Option<f32>, t: f32, steps: bool) -> f32 {
    match prev {
        Some(p) if t < WARM_C => p + (t - p) * if steps { 0.15 } else { 0.3 },
        _ => t,
    }
}

/// Boot time in seconds since 1601 (system time minus tick count; the tick count keeps running in sleep).
pub fn boot_secs() -> i64 {
    use windows::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, GetTickCount64};
    // SAFETY: both calls take no pointers except the returned FILETIME value.
    let (ft, tick) = unsafe { (GetSystemTimeAsFileTime(), GetTickCount64()) };
    let now = (u64::from(ft.dwHighDateTime) << 32 | u64::from(ft.dwLowDateTime)) / 10_000_000;
    now as i64 - (tick / 1000) as i64
}

pub fn same_boot(a: i64, b: i64) -> bool {
    (a - b).abs() <= BOOT_TOL
}

fn encode_originals(boot: i64, v: &[(usize, Original)]) -> String {
    let mut s = format!("boot={boot}\n");
    for (i, o) in v {
        let m = match o.main_bit {
            Some(true) => '1',
            Some(false) => '0',
            None => '-',
        };
        s += &format!("{i},{},{},{m}\n", o.ctrl, o.ext);
    }
    s
}

fn parse_originals(t: &str) -> Option<(i64, Vec<(usize, Original)>)> {
    let mut lines = t.lines();
    let boot = lines.next()?.strip_prefix("boot=")?.parse().ok()?;
    let mut v = Vec::new();
    for l in lines {
        let f: Vec<&str> = l.split(',').collect();
        let [i, ctrl, ext, m] = f[..] else { return None };
        let i: usize = i.parse().ok().filter(|i| *i < 6)?;
        let main_bit = match m {
            "1" => Some(true),
            "0" => Some(false),
            "-" => None,
            _ => return None,
        };
        v.push((i, Original { ctrl: ctrl.parse().ok()?, ext: ext.parse().ok()?, main_bit }));
    }
    Some((boot, v))
}

fn fan_index(r: &FanReading) -> Option<usize> {
    r.id.strip_prefix("fan")?.parse::<usize>().ok()?.checked_sub(1).filter(|i| *i < 6)
}

impl<E: Executor> Controller<E> {
    /// `file` = `originals.txt`, `boot` = [`boot_secs`]. A file from this boot (a hard-killed predecessor) is adopted:
    /// those are the real BIOS values, not what is in the chip now. A file from another boot is stale and removed.
    pub fn new(sio: SuperIo<E>, file: PathBuf, boot: i64) -> Self {
        let c = Controller { sio, file, boot, fans: [Fan::default(); 6], last_ms: None, chip_bad: 0, temp_bad: 0, holdoff: 0, smooth: None, error: None, last: Status::default() };
        match std::fs::read_to_string(&c.file).ok().and_then(|t| parse_originals(&t)) {
            Some((b, list)) if same_boot(b, boot) => list.into_iter().for_each(|(i, o)| c.sio.adopt_original(i, o)),
            _ => {
                let _ = std::fs::remove_file(&c.file);
            }
        }
        c
    }

    pub fn status(&self) -> &Status {
        &self.last
    }

    /// One control step. `cpu` = CPU package temperature if the sensor works, `now_ms` = a clock that runs during sleep.
    pub fn tick(&mut self, st: &FanState, cpu: Option<f32>, now_ms: u64) -> Status {
        if self.last_ms.is_some_and(|l| now_ms.saturating_sub(l) > GAP_MS) {
            self.reset_history();
        }
        self.last_ms = Some(now_ms);
        match self.step(st, cpu) {
            Ok(()) => self.chip_bad = 0,
            Err(e) => {
                self.chip_bad += 1;
                if self.chip_bad >= BAD_TICKS {
                    self.hand_back(e.de(), e.en());
                }
            }
        }
        self.last.error = self.error.clone();
        self.last.clone()
    }

    fn reset_history(&mut self) {
        for f in &mut self.fans {
            f.written = None;
            f.stall = 0;
        }
        self.chip_bad = 0;
        self.temp_bad = 0;
        self.smooth = None;
    }

    fn step(&mut self, st: &FanState, cpu: Option<f32>) -> Result<()> {
        let rows = self.sio.read()?;
        let board = rows.iter().filter(|r| r.id.starts_with("temp")).filter_map(|r| r.temp_c).filter(plausible).fold(None, |m: Option<f32>, t| Some(m.map_or(t, |m| m.max(t))));
        let temp = cpu.filter(plausible).or(board);
        for r in &rows {
            if let Some(i) = fan_index(r) {
                self.fans[i].seen |= r.rpm.is_some_and(|v| v > 0);
            }
        }
        self.last = Status {
            fans: rows.iter().filter(|r| fan_index(r).is_some_and(|i| self.fans[i].seen)).map(|r| FanStatus { id: r.id.clone(), rpm: r.rpm, percent: r.percent }).collect(),
            temp,
            error: None,
        };
        if st.preset == Preset::Off {
            self.error = None;
            self.temp_bad = 0;
            self.holdoff = 0;
            self.fans.iter_mut().for_each(|f| (f.gave_up, f.stall, f.floor) = (false, 0, 0));
            if !self.sio.originals().is_empty() {
                self.restore()?;
            }
            return Ok(());
        }
        if self.holdoff > 0 {
            self.holdoff -= 1;
            return self.restore();
        }
        let Some(temp) = temp else {
            self.temp_bad += 1;
            if self.temp_bad >= BAD_TICKS {
                self.hand_back("Keine brauchbare Temperatur, die Lüfter sind wieder beim BIOS", "No usable temperature, the fans are back with the BIOS");
            }
            return Ok(());
        };
        self.temp_bad = 0;
        let calm = smooth(self.smooth, temp, st.steps);
        self.smooth = Some(calm);
        if !self.fans.iter().any(|f| f.gave_up) {
            self.error = None;
        }
        for i in 0..self.sio.n_ctrl().min(6) {
            if !self.fans[i].seen || self.fans[i].gave_up {
                continue;
            }
            let id = format!("fan{}", i + 1);
            let row = rows.iter().find(|r| r.id == id);
            let (rpm, pct) = row.map_or((None, None), |r| (r.rpm, r.percent));
            let f = &mut self.fans[i];
            if let Some(w) = f.written {
                f.stall = if rpm.unwrap_or(0) == 0 { f.stall.saturating_add(1) } else { 0 };
                if f.stall == BOOST_AT {
                    f.floor = (w + 10).min(100);
                }
            }
            if f.stall >= GIVE_UP_AT {
                f.gave_up = true;
                self.error = Some((format!("Lüfter {} dreht nicht und ist wieder beim BIOS", i + 1), format!("Fan {} does not spin and is back with the BIOS", i + 1)));
                self.sio.restore_one(i)?;
                f_reset(&mut self.fans[i]);
                continue;
            }
            let curve = st.active_curve(&id);
            let wanted = if st.steps {
                // Stay where we are while that is between "level for this temperature" and "level for a bit warmer".
                let up = step_percent(&curve, calm);
                f.written.unwrap_or(up).clamp(up, step_percent(&curve, calm + HYSTERESIS_C))
            } else {
                curve_percent(&curve, calm)
            };
            let raw = if temp >= HOT_C || f.stall >= BOOST_AT { 100 } else { wanted.max(f.floor) };
            let target = clamp_percent(ramp(f.written, raw));
            // Same duty and the register is still in manual mode: nothing to do. A BIOS reset (sleep) shows as `pct == None`.
            if f.written == Some(target) && pct.is_some() {
                continue;
            }
            self.write(i, target)?;
        }
        Ok(())
    }

    /// Save the originals to disk first, then write.
    fn write(&mut self, i: usize, target: u8) -> Result<()> {
        if self.sio.original(i).is_none() {
            let o = self.sio.read_original(i)?;
            self.sio.adopt_original(i, o);
            if self.persist().is_err() {
                self.sio.forget_original(i);
                self.error = Some(("Zustand konnte nicht gespeichert werden, Lüfter bleiben beim BIOS".into(), "Could not save the state, fans stay with the BIOS".into()));
                return Ok(());
            }
        }
        self.sio.set_manual_percent(i, target)?;
        self.fans[i].written = Some(target);
        Ok(())
    }

    fn persist(&self) -> std::io::Result<()> {
        if let Some(d) = self.file.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = self.file.with_extension("tmp");
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(encode_originals(self.boot, &self.sio.originals()).as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, &self.file)
    }

    fn hand_back(&mut self, de: impl Into<String>, en: impl Into<String>) {
        let _ = self.restore(); // if the chip does not answer, the originals stay saved and the hold-off ticks retry
        self.error = Some((de.into(), en.into()));
        self.holdoff = HOLDOFF;
        self.reset_history();
    }

    /// Every fan back to the saved originals, then the file goes. Called on mode off, service stop, shutdown, panic.
    pub fn restore(&mut self) -> Result<()> {
        self.sio.restore_all()?;
        self.fans.iter_mut().for_each(f_reset);
        let _ = std::fs::remove_file(&self.file);
        Ok(())
    }

    /// Runs `f`; a panic inside it hands the fans back and gives `None`.
    pub fn guarded<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        match catch_unwind(AssertUnwindSafe(|| f(&mut *self))) {
            Ok(r) => Some(r),
            Err(_) => {
                let _ = self.restore();
                None
            }
        }
    }
}

fn f_reset(f: &mut Fan) {
    f.written = None;
    f.stall = 0;
}

impl<E: Executor> Drop for Controller<E> {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

/// Friendlier text for "the chip is not on this board".
pub fn is_unsupported(e: &FanError) -> bool {
    matches!(e, FanError::ChipNotFound | FanError::ChipNotSupported(_))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::preset_curve;
    use crate::testmock::Mock;
    use std::rc::Rc;

    const TACH: [(usize, usize); 3] = [(0x0D, 0x18), (0x0E, 0x19), (0x0F, 0x1A)];

    fn set_rpm(m: &Mock, fan: usize, rpm: Option<u32>) {
        let c: u16 = match rpm {
            Some(0) => 0xFFFF,
            Some(r) => (1_350_000 / (2 * r)) as u16,
            None => 0,
        };
        m.set(TACH[fan].0, c as u8);
        m.set(TACH[fan].1, (c >> 8) as u8);
    }

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("prismglas-fan-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn state(p: Preset) -> FanState {
        FanState { preset: p, ..Default::default() }
    }

    /// Fan 1 + 2 spin, fan 3 absent; BIOS curve on both (ctrl 0x80), board temp 40 C.
    fn rig(tag: &str) -> (Rc<Mock>, Controller<Rc<Mock>>, PathBuf) {
        let m = Rc::new(Mock::new(0x8689));
        set_rpm(&m, 0, Some(1000));
        set_rpm(&m, 1, Some(800));
        m.set(0x15, 0x80);
        m.set(0x16, 0x80);
        m.set(0x63, 0x77);
        m.set(0x6B, 0x66);
        m.set(0x29, 40);
        let f = dir(tag).join("originals.txt");
        let c = Controller::new(SuperIo::detect_control(m.clone()).unwrap(), f.clone(), 1000);
        (m, c, f)
    }

    fn writes(m: &Mock, reg: u8) -> Vec<u8> {
        m.s.borrow().log.iter().filter(|w| w.0 == reg).map(|w| w.1).collect()
    }

    #[test]
    fn ramp_rules() {
        assert_eq!(ramp(None, 33), 33);
        assert_eq!(ramp(Some(30), 60), 60, "up at once");
        assert_eq!(ramp(Some(60), 30), 56, "down 4 per tick");
        assert_eq!(ramp(Some(60), 59), 60, "small move ignored");
        assert_eq!(ramp(Some(60), 61), 60);
        assert_eq!(ramp(Some(99), 100), 100, "100 is always taken");
        assert_eq!(ramp(Some(60), 58), 58);
    }

    #[test]
    fn safety_1_never_below_20_and_hot_is_100() {
        let (m, mut c, _) = rig("s1");
        let mut ms = 0;
        for t in (0..120).step_by(3).chain([95, 120]) {
            ms += 2000;
            c.tick(&state(Preset::Quiet), Some(t as f32), ms);
        }
        let all: Vec<u8> = [0x63, 0x6B].iter().flat_map(|r| writes(&m, *r)).collect();
        assert!(!all.is_empty() && all.iter().all(|d| *d >= 51), "{all:?}"); // 51 = 20 %
        // cool, then CPU 90: Quiet says 80 %, rule says 100 %
        let (m, mut c, _) = rig("s1b");
        c.tick(&state(Preset::Quiet), Some(30.0), 2000);
        assert_eq!(m.reg(0x63), 51);
        c.tick(&state(Preset::Quiet), Some(90.0), 4000);
        assert_eq!((m.reg(0x63), m.reg(0x6B)), (255, 255));
        // a hand-made curve below 20 % cannot get through either
        let mut s = state(Preset::Custom);
        s.curves.push(("fan1".into(), [(30, 0), (40, 0), (50, 0), (60, 0), (70, 0)]));
        let (m, mut c, _) = rig("s1c");
        c.tick(&s, Some(35.0), 2000);
        assert_eq!(m.reg(0x63), 51);
    }

    #[test]
    fn safety_2_no_temperature_hands_back() {
        let (m, mut c, f) = rig("s2");
        let s = state(Preset::Normal);
        c.tick(&s, Some(50.0), 2000);
        assert_eq!(m.reg(0x15), 0x7F);
        assert!(f.is_file());
        m.set(0x29, 0); // board sensor gone too
        for (n, bad) in [None, Some(200.0), Some(f32::NAN)].into_iter().enumerate() {
            let st = c.tick(&s, bad, 4000 + 2000 * n as u64);
            assert_eq!(st.error.is_some(), n == 2, "error only after the third bad tick");
        }
        assert_eq!((m.reg(0x15), m.reg(0x63)), (0x80, 0x77));
        assert!(!f.exists(), "file removed after a successful restore");
        let n = m.s.borrow().log.len();
        c.tick(&s, Some(50.0), 12_000);
        assert_eq!(m.s.borrow().log.len(), n, "hold-off: nothing written");
        for k in 0..HOLDOFF as u64 + 1 {
            c.tick(&s, Some(50.0), 14_000 + 2000 * k);
        }
        assert_eq!(m.reg(0x15), 0x7F, "retried later");
        assert!(c.status().error.is_none());
    }

    #[test]
    fn safety_2_chip_errors_hand_back() {
        let (m, mut c, _) = rig("s2b");
        let s = state(Preset::Normal);
        c.tick(&s, Some(50.0), 2000);
        m.s.borrow_mut().fail = true;
        let errs: Vec<bool> = (0..3).map(|k| c.tick(&s, Some(50.0), 4000 + 2000 * k).error.is_some()).collect();
        assert_eq!(errs, [false, false, true]);
        assert_eq!(m.reg(0x15), 0x7F, "chip dead: restore could not run yet");
        m.s.borrow_mut().fail = false;
        c.tick(&s, Some(50.0), 12_000);
        assert_eq!((m.reg(0x15), m.reg(0x63)), (0x80, 0x77), "restore retried as soon as the chip answers");
    }

    #[test]
    fn safety_3_stalled_fan_goes_to_100_then_back_to_bios() {
        let (m, mut c, _) = rig("s3");
        let s = state(Preset::Normal);
        let mut ms = 2000;
        c.tick(&s, Some(40.0), ms);
        assert_eq!(m.reg(0x63), 84); // 33 %
        set_rpm(&m, 0, Some(0));
        for k in 1..=3 {
            ms += 2000;
            c.tick(&s, Some(40.0), ms);
            assert_eq!(m.reg(0x63) == 255, k == 3, "tick {k}");
        }
        for _ in 0..4 {
            ms += 2000;
            c.tick(&s, Some(40.0), ms);
            assert_eq!(m.reg(0x15), 0x7F, "still driven");
        }
        ms += 2000;
        let st = c.tick(&s, Some(40.0), ms); // 5th tick after the boost
        assert_eq!((m.reg(0x15), m.reg(0x63)), (0x80, 0x77));
        assert!(st.error.as_ref().is_some_and(|e| e.1.contains("Fan 1")));
        let n = writes(&m, 0x15).len();
        ms += 2000;
        c.tick(&s, Some(40.0), ms);
        assert_eq!(writes(&m, 0x15).len(), n, "not taken again");
        assert_eq!(m.reg(0x16), 0x7F, "fan 2 keeps running under control");
        // a fan that comes back before the limit resets the count
        let (m, mut c, _) = rig("s3b");
        c.tick(&s, Some(40.0), 2000);
        set_rpm(&m, 0, None);
        c.tick(&s, Some(40.0), 4000);
        c.tick(&s, Some(40.0), 6000);
        set_rpm(&m, 0, Some(900));
        c.tick(&s, Some(40.0), 8000);
        set_rpm(&m, 0, Some(0));
        c.tick(&s, Some(40.0), 10_000);
        c.tick(&s, Some(40.0), 12_000);
        assert_ne!(m.reg(0x63), 255);
    }

    #[test]
    fn safety_4_off_stop_and_panic_restore() {
        let originals = |m: &Mock| (m.reg(0x15), m.reg(0x63), m.reg(0x16), m.reg(0x6B));
        let s = state(Preset::Normal);
        // mode off
        let (m, mut c, f) = rig("s4a");
        c.tick(&s, Some(50.0), 2000);
        assert_eq!(m.reg(0x15), 0x7F);
        c.tick(&state(Preset::Off), Some(50.0), 4000);
        assert_eq!(originals(&m), (0x80, 0x77, 0x80, 0x66));
        assert!(!f.exists());
        // service stop / shutdown: restore()
        let (m, mut c, f) = rig("s4b");
        c.tick(&s, Some(50.0), 2000);
        c.restore().unwrap();
        assert_eq!(originals(&m), (0x80, 0x77, 0x80, 0x66));
        assert!(!f.exists());
        // panic inside the guarded loop
        let (m, mut c, _) = rig("s4c");
        let r = c.guarded(|c| {
            c.tick(&s, Some(50.0), 2000);
            assert_eq!(m.reg(0x15), 0x7F);
            panic!("boom");
        });
        assert!(r.is_none());
        assert_eq!(originals(&m), (0x80, 0x77, 0x80, 0x66));
        // plain drop
        let (m, mut c, _) = rig("s4d");
        c.tick(&s, Some(50.0), 2000);
        drop(c);
        assert_eq!(originals(&m), (0x80, 0x77, 0x80, 0x66));
    }

    #[test]
    fn mode_off_writes_nothing() {
        let (m, mut c, f) = rig("off");
        for k in 0..5 {
            c.tick(&state(Preset::Off), Some(95.0), 2000 * (k + 1));
        }
        assert!(m.s.borrow().log.is_empty() && !f.exists());
        assert_eq!(c.status().fans.len(), 2, "still reports the fans");
    }

    #[test]
    fn safety_5_hard_kill_keeps_the_real_originals() {
        let (m, mut c, f) = rig("s5");
        c.tick(&state(Preset::Normal), Some(50.0), 2000);
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.starts_with("boot=1000\n") && text.contains("0,128,119,0\n") && text.contains("1,128,102,0\n"), "{text}");
        std::mem::forget(c); // killed: no Drop, the chip keeps OUR values
        assert_eq!(m.reg(0x15), 0x7F);
        // same boot (small clock drift): a fresh process takes the file as originals; mode off restores them
        let mut c2 = Controller::new(SuperIo::detect_control(m.clone()).unwrap(), f.clone(), 1010);
        c2.tick(&state(Preset::Off), Some(50.0), 2000);
        assert_eq!((m.reg(0x15), m.reg(0x63), m.reg(0x16), m.reg(0x6B)), (0x80, 0x77, 0x80, 0x66));
        assert!(!f.exists());
        // another boot: the file is stale and removed, nothing adopted
        let (m, mut c, f) = rig("s5b");
        c.tick(&state(Preset::Normal), Some(50.0), 2000);
        std::mem::forget(c);
        let c3 = Controller::new(SuperIo::detect_control(m.clone()).unwrap(), f.clone(), 99_999);
        assert!(!f.exists() && c3.sio.originals().is_empty());
        std::mem::forget(c3);
        assert!(same_boot(1000, 1030) && !same_boot(1000, 1031));
    }

    #[test]
    fn safety_5_no_write_before_the_file_is_saved() {
        let (m, c0, f) = rig("s5c");
        drop(c0);
        // a file where the folder should be: persist must fail
        let blocked = f.parent().unwrap().join("block");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&blocked, "x").unwrap();
        let mut c = Controller::new(SuperIo::detect_control(m.clone()).unwrap(), blocked.join("originals.txt"), 1000);
        let st = c.tick(&state(Preset::Normal), Some(50.0), 2000);
        assert!(m.s.borrow().log.is_empty(), "nothing written");
        assert!(st.error.is_some());
    }

    #[test]
    fn originals_file_roundtrip_and_garbage() {
        let v = vec![(0, Original { ctrl: 0x80, ext: 7, main_bit: Some(true) }), (4, Original { ctrl: 1, ext: 2, main_bit: None })];
        assert_eq!(parse_originals(&encode_originals(5, &v)), Some((5, v)));
        for bad in ["", "boot=x\n", "boot=1\n9,1,2,1\n", "boot=1\n0,1,2\n", "boot=1\n0,300,2,1\n", "boot=1\n0,1,2,x\n", "0,1,2,1\n"] {
            assert_eq!(parse_originals(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn safety_6_resume_rewrites_and_gap_drops_history() {
        let (m, mut c, _) = rig("s6");
        let s = state(Preset::Normal);
        c.tick(&s, Some(40.0), 2000);
        let duty = m.reg(0x63);
        // the BIOS reset the chip during sleep
        m.set(0x15, 0x80);
        m.set(0x63, 0x10);
        c.tick(&s, Some(40.0), 4000);
        assert_eq!((m.reg(0x15), m.reg(0x63)), (0x7F, duty), "written again");
        c.restore().unwrap();
        assert_eq!((m.reg(0x15), m.reg(0x63)), (0x80, 0x77), "the saved originals were not replaced");
        // history: 100 % at 95 C, then cool: -4 per tick; after a gap > 10 s the ramp is gone
        let (m, mut c, _) = rig("s6b");
        c.tick(&s, Some(95.0), 2000);
        c.tick(&s, Some(30.0), 4000);
        assert_eq!(m.reg(0x63), percent_to_duty_t(96));
        c.tick(&s, Some(30.0), 4000 + 10_001);
        assert_eq!(m.reg(0x63), percent_to_duty_t(25), "straight to the curve value");
    }

    fn percent_to_duty_t(p: u8) -> u8 {
        crate::percent_to_duty(p)
    }

    #[test]
    fn only_fans_that_spun_are_controlled() {
        let (m, mut c, _) = rig("seen");
        set_rpm(&m, 1, Some(0)); // fan 2 has never turned
        let st = c.tick(&state(Preset::Full), Some(50.0), 2000);
        assert_eq!(st.fans.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["fan1"]);
        assert_eq!((writes(&m, 0x16).len(), writes(&m, 0x17).len(), writes(&m, 0x15).len()), (0, 0, 1));
        set_rpm(&m, 1, Some(700)); // now it turns
        let st = c.tick(&state(Preset::Full), Some(50.0), 4000);
        assert_eq!(st.fans.len(), 2);
        assert_eq!(m.reg(0x16), 0x7F);
    }

    #[test]
    fn ticks_follow_the_ramp() {
        let (m, mut c, _) = rig("ramp");
        let s = state(Preset::Custom);
        let mut s2 = s.clone();
        s2.set_curve("fan1", [(30, 20), (40, 40), (50, 60), (60, 80), (70, 100)]);
        c.tick(&s2, Some(60.0), 2000);
        assert_eq!(m.reg(0x63), percent_to_duty_t(80));
        c.tick(&s2, Some(30.0), 4000);
        assert_eq!(m.reg(0x63), percent_to_duty_t(76));
        for k in 3..40 {
            c.tick(&s2, Some(59.0), k * 2000);
        }
        let n = writes(&m, 0x63).len();
        c.tick(&s2, Some(59.0), 80_000);
        assert_eq!(writes(&m, 0x63).len(), n, "no write when nothing changed");
        assert_eq!(preset_curve(Preset::Normal)[0], (30, 25));
    }

    #[test]
    fn spikes_are_smoothed_but_not_heat() {
        assert_eq!(smooth(None, 60.0, false), 60.0);
        assert_eq!(smooth(Some(40.0), 70.0, false), 49.0);
        assert_eq!(smooth(Some(40.0), 80.0, false), 80.0);
        let t = (0..10).fold(40.0, |p, _| smooth(Some(p), 70.0, false));
        assert!(t > 69.0, "20 s of load are followed: {t}");
    }

    #[test]
    fn a_fan_that_stopped_gets_a_higher_floor() {
        let (m, mut c, _) = rig("floor");
        let mut s = state(Preset::Custom);
        s.set_curve("fan1", [(30, 20), (40, 20), (50, 60), (60, 80), (70, 100)]);
        c.tick(&s, Some(35.0), 2000);
        assert_eq!(m.reg(0x63), percent_to_duty_t(20));
        set_rpm(&m, 0, Some(0));
        (2..5).for_each(|k| drop(c.tick(&s, Some(35.0), k * 2000)));
        assert_eq!(m.reg(0x63), 255);
        set_rpm(&m, 0, Some(900));
        (5..60).for_each(|k| drop(c.tick(&s, Some(35.0), k * 2000)));
        assert_eq!(m.reg(0x63), percent_to_duty_t(30), "not back to the duty at which it stopped");
    }

    #[test]
    fn board_temperature_is_the_fallback() {
        let (m, mut c, _) = rig("board");
        m.set(0x2A, 70);
        m.set(0x2B, 0xE0); // negative: dropped
        let st = c.tick(&state(Preset::Normal), None, 2000);
        assert_eq!(st.temp, Some(70.0));
        let st = c.tick(&state(Preset::Normal), Some(50.0), 4000);
        assert_eq!(st.temp, Some(50.0));
    }

    #[test]
    fn step_mode_does_not_flap() {
        let c = preset_curve(Preset::Normal); // 50 C raises to 40 %
        let level = |prev: u8, t: f32| prev.clamp(step_percent(&c, t), step_percent(&c, t + HYSTERESIS_C));
        assert_eq!([level(25, 49.0), level(25, 50.0), level(40, 47.0), level(40, 45.0)], [25, 40, 40, 25]);
    }
}
