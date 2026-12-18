//! Fan speeds and temperatures through the PawnIO driver. READ-ONLY by default.
//!
//! Flow: `PawnIOLib.dll` (loaded at run time) -> executor -> module blob (`LpcIO.bin`, `IntelMSR.bin`,
//! from namazso/PawnIO.Modules, LGPL-2.1, fetched by `scripts/get-pawnio-modules.ps1`, never in git).
//! The ITE register map follows LibreHardwareMonitor's / Linux it87's *behaviour* (own code, nothing copied).
//! Writing exists only for the control service: `SuperIo::detect_control` / `FanHardware::open_control`; everything else stays read only.
//! `state` = fans.json model + curves, `control` = the safe control loop, `proto` = the pipe line format.

/// Version of the fan service. The app asks for an update only when this changes, so raise it only with the service.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod control;
pub mod gpu;
pub mod proto;
pub mod state;

use std::cell::Cell;
use std::ffi::{c_void, CStr, CString};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, FreeLibrary, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::Win32::UI::Shell::{SHGetKnownFolderPath, FOLDERID_ProgramData, FOLDERID_ProgramFiles, KF_FLAG_DEFAULT};

// ---------------------------------------------------------------- errors

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FanError {
    /// `PawnIOLib.dll` missing or the PawnIO service is not installed/running.
    DriverMissing(String),
    /// Opening the driver was refused (HRESULT): needs an elevated (admin) process.
    AccessDenied(i32),
    /// Module `.bin` not found in the module folder.
    ModuleNotFound(PathBuf),
    /// Driver refused the module (e.g. `IntelMSR` on a non-Intel CPU).
    ModuleRejected { module: String, hr: i32 },
    /// No Super-I/O answered on 0x2E / 0x4E, or the chip id is not an ITE chip.
    ChipNotFound,
    /// ITE chip recognised but its register layout is not implemented here.
    ChipNotSupported(u16),
    /// Environment controller base address / vendor id did not pass the sanity checks.
    Hwm(&'static str),
    /// ISA bus mutex could not be taken (another monitor tool is using the chip).
    BusLock(String),
    /// This handle was opened read only.
    WriteDisabled,
    BadArgument(&'static str),
    /// A driver call returned a failing HRESULT.
    Call { func: String, hr: i32 },
}

pub type Result<T> = std::result::Result<T, FanError>;

fn hr_hex(hr: i32) -> String {
    format!("0x{:08X}", hr as u32)
}

impl FanError {
    pub fn en(&self) -> String {
        match self {
            FanError::DriverMissing(w) => format!("PawnIO driver not found ({w}). Install PawnIO first."),
            FanError::AccessDenied(hr) => format!("Access denied ({}): run as administrator.", hr_hex(*hr)),
            FanError::ModuleNotFound(p) => format!("PawnIO module not found: {}. Run scripts/get-pawnio-modules.ps1.", p.display()),
            FanError::ModuleRejected { module, hr } => format!("Driver rejected module {module} ({}).", hr_hex(*hr)),
            FanError::ChipNotFound => "No ITE Super-I/O chip found.".into(),
            FanError::ChipNotSupported(id) => format!("ITE chip 0x{id:04X} is not supported yet."),
            FanError::Hwm(w) => format!("Hardware monitor check failed: {w}."),
            FanError::BusLock(w) => format!("ISA bus busy: {w}."),
            FanError::WriteDisabled => "Fan control is not enabled for this handle.".into(),
            FanError::BadArgument(w) => format!("Bad argument: {w}."),
            FanError::Call { func, hr } => format!("Driver call {func} failed ({}){}.", hr_hex(*hr), nt_hint(*hr, false)),
        }
    }

    pub fn de(&self) -> String {
        match self {
            FanError::DriverMissing(w) => format!("PawnIO-Treiber nicht gefunden ({w}). Bitte zuerst PawnIO installieren."),
            FanError::AccessDenied(hr) => format!("Zugriff verweigert ({}): als Administrator starten.", hr_hex(*hr)),
            FanError::ModuleNotFound(p) => format!("PawnIO-Modul nicht gefunden: {}. scripts/get-pawnio-modules.ps1 ausführen.", p.display()),
            FanError::ModuleRejected { module, hr } => format!("Treiber lehnt Modul {module} ab ({}).", hr_hex(*hr)),
            FanError::ChipNotFound => "Kein ITE-Super-I/O-Chip erkannt.".into(),
            FanError::ChipNotSupported(id) => format!("ITE-Chip 0x{id:04X} wird noch nicht unterstützt."),
            FanError::Hwm(w) => format!("Prüfung des Hardware-Monitors fehlgeschlagen: {w}."),
            FanError::BusLock(w) => format!("ISA-Bus belegt: {w}."),
            FanError::WriteDisabled => "Die Lüftersteuerung ist für dieses Handle nicht freigegeben.".into(),
            FanError::BadArgument(w) => format!("Ungültiges Argument: {w}."),
            FanError::Call { func, hr } => format!("Treiberaufruf {func} fehlgeschlagen ({}){}.", hr_hex(*hr), nt_hint(*hr, true)),
        }
    }
}

/// HRESULT_FROM_NT(0xC0000022) is 0xD0000022: the *module* denied a port/MSR, not the device open.
fn nt_hint(hr: i32, de: bool) -> &'static str {
    match (hr as u32, de) {
        (0xD000_0022, false) => ", module denied this port/MSR",
        (0xD000_0022, true) => ", Modul verweigert diesen Port/MSR",
        (0xD000_00A3, false) => ", module not ready",
        (0xD000_00A3, true) => ", Modul nicht bereit",
        _ => "",
    }
}

impl fmt::Display for FanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.en())
    }
}
impl std::error::Error for FanError {}

// ---------------------------------------------------------------- data

#[derive(Debug, Clone, PartialEq)]
pub struct FanReading {
    pub id: String,
    pub name: String,
    pub rpm: Option<u32>,
    pub percent: Option<u8>,
    pub temp_c: Option<f32>,
}

fn fan_row(i: usize, rpm: Option<u32>, percent: Option<u8>) -> FanReading {
    FanReading { id: format!("fan{}", i + 1), name: format!("Fan{}", i + 1), rpm, percent, temp_c: None }
}

fn temp_row(id: &str, name: &str, t: f32) -> FanReading {
    FanReading { id: id.into(), name: name.into(), rpm: None, percent: None, temp_c: Some(t) }
}

pub const MIN_PERCENT: u8 = 20;
pub const MAX_PERCENT: u8 = 100;

/// Tach counter (16 bit) -> RPM. <= 0x3F = no signal, 0xFFFF = stalled (0 rpm). RPM = 1.35e6 / (2 * count).
pub fn rpm_from_tach(v: u16) -> Option<u32> {
    match v {
        0xFFFF => Some(0),
        0..=0x3F => None,
        _ => Some((1_350_000.0 / (f64::from(v) * 2.0)).round() as u32),
    }
}

/// Duty register (0..=255) -> percent.
pub fn duty_to_percent(d: u8) -> u8 {
    ((u32::from(d) * 100 + 127) / 255) as u8
}

/// Percent -> duty register; percent is clamped to 20..=100 first.
pub fn percent_to_duty(p: u8) -> u8 {
    ((u32::from(clamp_percent(p)) * 255 + 50) / 100) as u8
}

pub fn clamp_percent(p: u8) -> u8 {
    p.clamp(MIN_PERCENT, MAX_PERCENT)
}

// ---------------------------------------------------------------- executor

/// Held while talking to the Super-I/O (the shared ISA bus mutex); released on drop.
pub struct BusLock(Option<HANDLE>);

impl BusLock {
    pub fn none() -> BusLock {
        BusLock(None)
    }
}

impl Drop for BusLock {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            // SAFETY: `h` is the mutex handle we created and own; released and closed exactly once here.
            unsafe {
                let _ = ReleaseMutex(h);
                let _ = CloseHandle(h);
            }
        }
    }
}

/// One loaded PawnIO module: call a public function with u64 arguments, get u64 results.
pub trait Executor {
    fn call(&self, name: &str, input: &[u64], out_len: usize) -> Result<Vec<u64>>;
    /// Take the cross-tool ISA bus mutex. Default: nothing to take (mock, MSR).
    fn bus_lock(&self) -> Result<BusLock> {
        Ok(BusLock::none())
    }
}

type OpenFn = unsafe extern "system" fn(*mut *mut c_void) -> i32;
type LoadFn = unsafe extern "system" fn(*mut c_void, *const u8, usize) -> i32;
type ExecFn = unsafe extern "system" fn(*mut c_void, *const u8, *const u64, usize, *mut u64, usize, *mut usize) -> i32;
type CloseFn = unsafe extern "system" fn(*mut c_void) -> i32;

pub struct PawnIo {
    lib: windows::Win32::Foundation::HMODULE,
    handle: *mut c_void,
    exec: ExecFn,
    close: CloseFn,
}

// SAFETY: `handle` is a kernel object handle for the driver executor; the driver serialises calls and
// the handle may be used from any thread. The function pointers are plain code addresses.
unsafe impl Send for PawnIo {}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `%ProgramFiles%` from the shell API (not from the environment: the service must not trust a variable).
pub fn program_files() -> Option<PathBuf> {
    known_folder(&FOLDERID_ProgramFiles)
}

/// `%ProgramData%` from the shell API.
pub fn program_data() -> Option<PathBuf> {
    known_folder(&FOLDERID_ProgramData)
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    // SAFETY: `id` is a valid KNOWNFOLDERID; the returned buffer is NUL-terminated, copied and freed once.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(PathBuf::from)
    }
}

fn default_dll() -> Option<PathBuf> {
    program_files().map(|p| p.join("PawnIO").join("PawnIOLib.dll")).filter(|p| p.is_file())
}

fn is_access_denied(hr: i32) -> bool {
    matches!(hr as u32, 0x8007_0005 | 0xD000_0022 | 0xC000_0022)
}

impl PawnIo {
    /// Open an executor and load `blob` (a module binary). `dll` = `None` -> `%ProgramFiles%\PawnIO\PawnIOLib.dll`.
    pub fn open(dll: Option<&Path>, module: &str, blob: &[u8]) -> Result<PawnIo> {
        let dll = match dll {
            Some(p) => p.to_path_buf(),
            None => default_dll().ok_or_else(|| FanError::DriverMissing("PawnIOLib.dll".into()))?,
        };
        let w = wide(&dll.to_string_lossy());
        // SAFETY: `w` is a NUL-terminated UTF-16 buffer that outlives the call.
        let lib = unsafe { LoadLibraryW(PCWSTR(w.as_ptr())) }
            .map_err(|e| FanError::DriverMissing(format!("{}: {e}", dll.display())))?;
        let fail = |e: FanError| {
            // SAFETY: `lib` was just loaded by us and is not used afterwards.
            unsafe {
                let _ = FreeLibrary(lib);
            }
            e
        };
        let sym = |name: &CStr| -> Result<usize> {
            // SAFETY: `lib` is a valid module handle, `name` a NUL-terminated ASCII name.
            unsafe { GetProcAddress(lib, PCSTR(name.as_ptr().cast())) }
                .map(|f| f as usize)
                .ok_or_else(|| FanError::DriverMissing(format!("{} lacks {}", dll.display(), name.to_string_lossy())))
        };
        let (open, load, exec, close) = match (sym(c"pawnio_open"), sym(c"pawnio_load"), sym(c"pawnio_execute"), sym(c"pawnio_close")) {
            (Ok(a), Ok(b), Ok(c), Ok(d)) => (a, b, c, d),
            (Err(e), ..) | (_, Err(e), ..) | (_, _, Err(e), _) | (_, _, _, Err(e)) => return Err(fail(e)),
        };
        // SAFETY: the addresses come from exports of PawnIOLib.dll whose C signatures (PawnIOLib.h, all
        // STDAPICALLTYPE = the x64 default) match the function pointer types above.
        let (open, load, exec, close) = unsafe {
            (
                std::mem::transmute::<usize, OpenFn>(open),
                std::mem::transmute::<usize, LoadFn>(load),
                std::mem::transmute::<usize, ExecFn>(exec),
                std::mem::transmute::<usize, CloseFn>(close),
            )
        };
        let mut handle: *mut c_void = std::ptr::null_mut();
        // SAFETY: `handle` is a valid out pointer.
        let hr = unsafe { open(&mut handle) };
        if hr < 0 {
            return Err(fail(match hr as u32 {
                0x8007_0002 | 0x8007_0003 | 0x8007_0424 | 0x8007_0426 => FanError::DriverMissing(format!("device open {}", hr_hex(hr))),
                _ if is_access_denied(hr) => FanError::AccessDenied(hr),
                _ => FanError::Call { func: "pawnio_open".into(), hr },
            }));
        }
        // SAFETY: `handle` came from pawnio_open; `blob` is a valid slice.
        let hr = unsafe { load(handle, blob.as_ptr(), blob.len()) };
        if hr < 0 {
            // SAFETY: valid handle from pawnio_open, closed once.
            unsafe { close(handle) };
            return Err(fail(FanError::ModuleRejected { module: module.into(), hr }));
        }
        Ok(PawnIo { lib, handle, exec, close })
    }

    /// Read `<dir>\<module>` and load it.
    pub fn open_module(dll: Option<&Path>, dir: &Path, module: &str) -> Result<PawnIo> {
        let path = dir.join(module);
        let blob = std::fs::read(&path).map_err(|_| FanError::ModuleNotFound(path))?;
        PawnIo::open(dll, module, &blob)
    }
}

impl Drop for PawnIo {
    fn drop(&mut self) {
        // SAFETY: `handle` is open and owned by us; the library stays loaded until after the close call.
        unsafe {
            (self.close)(self.handle);
            let _ = FreeLibrary(self.lib);
        }
    }
}

const ISA_MUTEX: &str = "Global\\Access_ISABUS.HTP.Method";

impl Executor for PawnIo {
    fn call(&self, name: &str, input: &[u64], out_len: usize) -> Result<Vec<u64>> {
        let cname = CString::new(name).map_err(|_| FanError::BadArgument("function name"))?;
        let mut out = vec![0u64; out_len];
        let mut ret = 0usize;
        // SAFETY: all pointers refer to live buffers of the stated element counts; the name is NUL-terminated.
        let hr = unsafe {
            (self.exec)(self.handle, cname.as_ptr().cast(), input.as_ptr(), input.len(), out.as_mut_ptr(), out.len(), &mut ret)
        };
        if hr < 0 {
            return Err(if hr as u32 == 0x8007_0005 {
                FanError::AccessDenied(hr)
            } else {
                FanError::Call { func: name.into(), hr }
            });
        }
        out.truncate(ret.min(out_len));
        Ok(out)
    }

    fn bus_lock(&self) -> Result<BusLock> {
        let w = wide(ISA_MUTEX);
        // SAFETY: `w` is a NUL-terminated UTF-16 buffer that outlives the call.
        let h = unsafe { CreateMutexW(None, false, PCWSTR(w.as_ptr())) }.map_err(|e| FanError::BusLock(e.to_string()))?;
        // SAFETY: `h` is a valid mutex handle we own.
        let r = unsafe { WaitForSingleObject(h, 1000) };
        if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
            Ok(BusLock(Some(h)))
        } else {
            // SAFETY: `h` is ours and not locked; close it.
            unsafe {
                let _ = CloseHandle(h);
            }
            Err(FanError::BusLock("timeout after 1 s".into()))
        }
    }
}

fn first(v: Vec<u64>) -> Result<u64> {
    v.first().copied().ok_or(FanError::Hwm("empty driver answer"))
}

// ---------------------------------------------------------------- Super-I/O (ITE)

/// (chip id, name, temps, fans, pwm controls). Only the IT8686/8688/8689 register family is implemented.
const CHIPS: &[(u16, &str, usize, usize, usize)] = &[
    (0x8613, "IT8613E", 4, 5, 4),
    (0x8620, "IT8620E", 3, 5, 5),
    (0x8628, "IT8628E", 6, 6, 6),
    (0x8686, "IT8686E", 6, 6, 5),
    (0x8688, "IT8688E", 6, 6, 5),
    (0x8689, "IT8689E", 6, 6, 6),
    (0x8696, "IT8696E", 6, 6, 6),
];
/// Known ITE ids with a different register layout (6th tach, bank select, 3 PWM...): detected, not read.
const OTHER_ITE: &[u16] = &[0x8625, 0x8631, 0x8638, 0x8655, 0x8665, 0x8695, 0x8705, 0x8712, 0x8716, 0x8718, 0x8720, 0x8721, 0x8726, 0x8728, 0x8733, 0x8771, 0x8772, 0x8790];

const TACH_LO: [u8; 6] = [0x0D, 0x0E, 0x0F, 0x80, 0x82, 0x4C];
const TACH_HI: [u8; 6] = [0x18, 0x19, 0x1A, 0x81, 0x83, 0x4D];
const PWM_CTRL: [u8; 6] = [0x15, 0x16, 0x17, 0x7F, 0xA7, 0xAF];
const PWM_EXT: [u8; 6] = [0x63, 0x6B, 0x73, 0x7B, 0xA3, 0xAB];
const REG_CONFIG: u8 = 0x00;
const REG_VENDOR: u8 = 0x58;
const REG_TACH16: u8 = 0x0C;
const REG_MAIN_CTRL: u8 = 0x13;
const REG_TEMP0: u8 = 0x29;
const ITE_VENDOR_IDS: [u8; 2] = [0x90, 0x7F];
const LDN_ENV: u64 = 0x04;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChipInfo {
    pub chip_id: u16,
    pub name: &'static str,
    pub revision: u8,
    pub config_port: u16,
    pub base: u16,
}

impl fmt::Display for ChipInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (id 0x{:04X}, rev 0x{:02X}, config port 0x{:02X}, base 0x{:04X})", self.name, self.chip_id, self.revision, self.config_port, self.base)
    }
}

/// Original state of a fan control, kept so it can be put back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Original {
    pub ctrl: u8,
    pub ext: u8,
    pub main_bit: Option<bool>,
}

pub struct SuperIo<E: Executor> {
    ex: E,
    pub info: ChipInfo,
    n_temps: usize,
    n_fans: usize,
    n_ctrl: usize,
    fan_on: [bool; 6],
    /// Only the control service may write (`detect_control`).
    write: bool,
    saved: [Cell<Option<Original>>; 6],
}

/// Leaves configuration mode (reg 0x02 = 0x02) on every path.
struct ConfigGuard<'a, E: Executor>(&'a E);
impl<E: Executor> Drop for ConfigGuard<'_, E> {
    fn drop(&mut self) {
        let _ = self.0.call("ioctl_superio_outb", &[0x02, 0x02], 0);
    }
}

fn sio_inb<E: Executor>(ex: &E, reg: u64) -> Result<u64> {
    first(ex.call("ioctl_superio_inb", &[reg], 1)?)
}
fn sio_inw<E: Executor>(ex: &E, reg: u64) -> Result<u64> {
    first(ex.call("ioctl_superio_inw", &[reg], 1)?)
}

impl<E: Executor> SuperIo<E> {
    /// Find an ITE chip on 0x2E, then (only if nothing there) on 0x4E, and check its hardware monitor.
    pub fn detect(ex: E) -> Result<SuperIo<E>> {
        Self::detect_with(ex, false)
    }

    /// Same, but the handle may write fan registers. Only the control service calls this.
    pub fn detect_control(ex: E) -> Result<SuperIo<E>> {
        Self::detect_with(ex, true)
    }

    fn detect_with(ex: E, write: bool) -> Result<SuperIo<E>> {
        let _bus = ex.bus_lock()?;
        for slot in 0u64..2 {
            // `?`: a failure on slot 0 (recognised chip, bad checks, denied) must not key port 0x4E afterwards.
            if let Some(info) = Self::probe(&ex, slot)? {
                return Self::finish(ex, info, write);
            }
        }
        Err(FanError::ChipNotFound)
    }

    fn probe(ex: &E, slot: u64) -> Result<Option<ChipInfo>> {
        let port: u16 = if slot == 0 { 0x2E } else { 0x4E };
        ex.call("ioctl_select_slot", &[slot], 0)?;
        // Slot 1: an already-entered chip answers without the key; entering twice gives a bogus id (LHM note).
        let pre = if slot == 1 { sio_inw(ex, 0x20)? as u16 } else { 0 };
        if slot == 0 || pre == 0 || pre == 0xFFFF {
            // ITE key: 0x87, 0x01, 0x55, then 0x55 (port 0x2E) or 0xAA (port 0x4E).
            let last = if slot == 0 { 0x55 } else { 0xAA };
            for b in [0x87u64, 0x01, 0x55, last] {
                ex.call("ioctl_pio_outb", &[u64::from(port), b], 0)?;
            }
        }
        let _exit = ConfigGuard(ex);
        let id = sio_inw(ex, 0x20)? as u16;
        if id == 0 || id == 0xFFFF {
            return Ok(None);
        }
        if OTHER_ITE.contains(&id) {
            return Err(FanError::ChipNotSupported(id));
        }
        let Some(&(_, name, ..)) = CHIPS.iter().find(|c| c.0 == id) else { return Ok(None) };
        ex.call("ioctl_find_bars", &[], 0)?; // module scans LDNs itself (writes reg 0x07), needed to allow base+5/+6
        ex.call("ioctl_superio_outb", &[0x07, LDN_ENV], 0)?;
        let base = sio_inw(ex, 0x60)? as u16;
        std::thread::sleep(Duration::from_millis(1));
        let verify = sio_inw(ex, 0x60)? as u16;
        let revision = sio_inb(ex, 0x22)? as u8;
        if base != verify || base < 0x100 || (base & 0xF007) != 0 {
            return Err(FanError::Hwm("invalid environment controller base address"));
        }
        Ok(Some(ChipInfo { chip_id: id, name, revision, config_port: port, base }))
    }

    fn finish(ex: E, info: ChipInfo, write: bool) -> Result<SuperIo<E>> {
        let &(_, _, n_temps, n_fans, n_ctrl) = CHIPS.iter().find(|c| c.0 == info.chip_id).ok_or(FanError::ChipNotFound)?;
        let s = SuperIo { ex, info, n_temps, n_fans, n_ctrl, fan_on: [true; 6], write, saved: Default::default() };
        let vendor = s.hwm_in(REG_VENDOR)?;
        if !ITE_VENDOR_IDS.contains(&vendor) {
            return Err(FanError::Hwm("vendor id is not ITE"));
        }
        if s.hwm_in(REG_CONFIG)? & 0x10 == 0 {
            return Err(FanError::Hwm("configuration bit 4 not set"));
        }
        // 16-bit tach: fans 4/5 need bits 4/5, fan 6 bit 2 of reg 0x0C (LHM: "disable fans that aren't set").
        let modes = s.hwm_in(REG_TACH16)?;
        let mut s = s;
        if n_fans >= 5 {
            s.fan_on[3] = modes & 0x10 != 0;
            s.fan_on[4] = modes & 0x20 != 0;
        }
        if n_fans >= 6 {
            s.fan_on[5] = modes & 0x04 != 0;
        }
        Ok(s)
    }

    fn hwm_in(&self, reg: u8) -> Result<u8> {
        let b = u64::from(self.info.base);
        self.ex.call("ioctl_pio_outb", &[b + 5, u64::from(reg)], 0)?;
        Ok(first(self.ex.call("ioctl_pio_inb", &[b + 6], 1)?)? as u8)
    }

    fn hwm_out(&self, reg: u8, val: u8) -> Result<()> {
        let b = u64::from(self.info.base);
        self.ex.call("ioctl_pio_outb", &[b + 5, u64::from(reg)], 0)?;
        self.ex.call("ioctl_pio_outb", &[b + 6, u64::from(val)], 0)?;
        Ok(())
    }

    fn tach(&self, i: usize) -> Result<Option<u32>> {
        let lo = u16::from(self.hwm_in(TACH_LO[i])?);
        let hi = u16::from(self.hwm_in(TACH_HI[i])?);
        Ok(rpm_from_tach(lo | hi << 8))
    }

    /// Duty in percent, `None` while the BIOS curve drives the fan (bit 7 of the control register).
    // shortcut: in automatic mode the ext duty register may still show the current duty; LHM reports None, so do we.
    fn duty(&self, i: usize) -> Result<Option<u8>> {
        if i >= self.n_ctrl || self.hwm_in(PWM_CTRL[i])? & 0x80 != 0 {
            return Ok(None);
        }
        Ok(Some(duty_to_percent(self.hwm_in(PWM_EXT[i])?)))
    }

    /// READ-ONLY: Fan1..FanN (rpm + duty) and Temp1..TempN, only entries that answer.
    pub fn read(&self) -> Result<Vec<FanReading>> {
        let _bus = self.ex.bus_lock()?;
        let mut v = Vec::new();
        for i in (0..self.n_fans).filter(|&i| self.fan_on[i]) {
            v.push(fan_row(i, self.tach(i)?, self.duty(i)?));
        }
        for i in 0..self.n_temps {
            let t = self.hwm_in(REG_TEMP0 + i as u8)? as i8;
            if t > 0 && t < i8::MAX {
                v.push(temp_row(&format!("temp{}", i + 1), &format!("Temp{}", i + 1), f32::from(t)));
            }
        }
        Ok(v)
    }

    // ------------------------------------------------ write path (only for `detect_control`)

    /// Number of PWM controls of this chip.
    pub fn n_ctrl(&self) -> usize {
        self.n_ctrl
    }

    /// Current registers of fan `i` (what the BIOS had set, as long as we have not written).
    pub fn read_original(&self, i: usize) -> Result<Original> {
        if i >= self.n_ctrl {
            return Err(FanError::BadArgument("fan index out of range"));
        }
        let _bus = self.ex.bus_lock()?;
        self.original_locked(i)
    }

    fn original_locked(&self, i: usize) -> Result<Original> {
        let main = if i < 3 { Some(self.hwm_in(REG_MAIN_CTRL)? & (1 << i) != 0) } else { None };
        Ok(Original { ctrl: self.hwm_in(PWM_CTRL[i])?, ext: self.hwm_in(PWM_EXT[i])?, main_bit: main })
    }

    /// Remember `o` as the state to restore (from `read_original`, or from the file after a hard kill).
    pub fn adopt_original(&self, i: usize, o: Original) {
        if i < self.n_ctrl {
            self.saved[i].set(Some(o));
        }
    }

    pub fn forget_original(&self, i: usize) {
        if i < 6 {
            self.saved[i].set(None);
        }
    }

    pub fn original(&self, i: usize) -> Option<Original> {
        self.saved.get(i).and_then(Cell::get)
    }

    /// Every fan with saved originals.
    pub fn originals(&self) -> Vec<(usize, Original)> {
        (0..6).filter_map(|i| self.original(i).map(|o| (i, o))).collect()
    }

    /// Fan `i` to a fixed duty (clamped to 20..=100 %). Order for the IT8689E (LHM writes ctrl 0x7F first, then the ext
    /// duty): here duty first, then main-control bit, then ctrl. While bit 7 is still set the BIOS curve drives the fan
    /// and ignores the duty register, so the fan jumps straight from the BIOS duty to ours; ctrl first would run it for
    /// a moment on whatever the ext register held (0x7F in legacy mode = full speed).
    // UNTESTED on hardware
    pub fn set_manual_percent(&mut self, fan_index: usize, percent: u8) -> Result<()> {
        if !self.write {
            return Err(FanError::WriteDisabled);
        }
        if fan_index >= self.n_ctrl {
            return Err(FanError::BadArgument("fan index out of range"));
        }
        let duty = percent_to_duty(percent);
        let _bus = self.ex.bus_lock()?;
        let ctrl_now = self.hwm_in(PWM_CTRL[fan_index])?;
        if self.saved[fan_index].get().is_none() {
            self.saved[fan_index].set(Some(self.original_locked(fan_index)?));
        }
        self.hwm_out(PWM_EXT[fan_index], duty)?;
        if fan_index < 3 {
            let m = self.hwm_in(REG_MAIN_CTRL)?;
            if m & (1 << fan_index) == 0 {
                self.hwm_out(REG_MAIN_CTRL, m | 1 << fan_index)?;
            }
        }
        let new_ctrl = if self.info.chip_id == 0x8689 { 0x7F } else { ctrl_now & 0x7F };
        self.hwm_out(PWM_CTRL[fan_index], new_ctrl)
    }

    /// Put every touched fan back: control register, main-control bit, ext duty (LHM order). Not gated:
    /// it only acts on state we saved ourselves. A fan whose restore failed stays saved.
    // UNTESTED on hardware
    pub fn restore_all(&mut self) -> Result<()> {
        if self.saved.iter().all(|s| s.get().is_none()) {
            return Ok(());
        }
        let _bus = self.ex.bus_lock()?;
        (0..6).try_for_each(|i| self.restore_locked(i))
    }

    pub fn restore_one(&mut self, i: usize) -> Result<()> {
        if i >= 6 || self.saved[i].get().is_none() {
            return Ok(());
        }
        let _bus = self.ex.bus_lock()?;
        self.restore_locked(i)
    }

    fn restore_locked(&self, i: usize) -> Result<()> {
        let Some(s) = self.saved[i].get() else { return Ok(()) };
        self.hwm_out(PWM_CTRL[i], s.ctrl)?;
        if let Some(was_on) = s.main_bit {
            let m = self.hwm_in(REG_MAIN_CTRL)?;
            if (m & (1 << i) != 0) != was_on {
                self.hwm_out(REG_MAIN_CTRL, m ^ (1 << i))?;
            }
        }
        self.hwm_out(PWM_EXT[i], s.ext)?;
        self.saved[i].set(None);
        Ok(())
    }
}

impl<E: Executor> Drop for SuperIo<E> {
    fn drop(&mut self) {
        let _ = self.restore_all();
    }
}

// ---------------------------------------------------------------- CPU package temperature (Intel)

const MSR_PACKAGE_THERM_STATUS: u64 = 0x1B1;
const MSR_TEMPERATURE_TARGET: u64 = 0x1A2;

pub struct CpuTemp<E: Executor> {
    ex: E,
}

impl<E: Executor> CpuTemp<E> {
    pub fn new(ex: E) -> Self {
        CpuTemp { ex }
    }

    /// TjMax (MSR 0x1A2 bits 23:16) minus the digital readout (MSR 0x1B1 bits 22:16; bit 31 is not a valid flag for the package MSR, so it is not checked).
    pub fn read(&self) -> Result<f32> {
        let st = first(self.ex.call("ioctl_read_msr", &[MSR_PACKAGE_THERM_STATUS], 1)?)?;
        let target = first(self.ex.call("ioctl_read_msr", &[MSR_TEMPERATURE_TARGET], 1)?)?;
        let tj = (target >> 16 & 0xFF) as i32;
        // shortcut: TjMax 0 (register empty) falls back to 100 C; upgrade if a CPU shows wrong values.
        let tj = if tj == 0 { 100 } else { tj };
        Ok((tj - (st >> 16 & 0x7F) as i32) as f32)
    }
}

// ---------------------------------------------------------------- everything together

/// Default module folder: `%LOCALAPPDATA%\prismglas\pawnio-modules`.
pub fn default_module_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
    base.join("prismglas").join("pawnio-modules")
}

/// ITE chip + optional CPU package sensor over real PawnIO.
pub struct FanHardware {
    pub sio: SuperIo<PawnIo>,
    pub cpu: std::result::Result<CpuTemp<PawnIo>, FanError>,
}

impl FanHardware {
    /// `modules` = folder with `LpcIO.bin`/`IntelMSR.bin` (`None` = [`default_module_dir`]).
    pub fn open(modules: Option<&Path>) -> Result<FanHardware> {
        Self::open_with(modules, false)
    }

    /// Like `open`, but the fan registers may be written. Only the control service calls this.
    pub fn open_control(modules: &Path) -> Result<FanHardware> {
        Self::open_with(Some(modules), true)
    }

    fn open_with(modules: Option<&Path>, write: bool) -> Result<FanHardware> {
        let dir = modules.map(Path::to_path_buf).unwrap_or_else(default_module_dir);
        let lpc = PawnIo::open_module(None, &dir, "LpcIO.bin")?;
        let sio = if write { SuperIo::detect_control(lpc)? } else { SuperIo::detect(lpc)? };
        let cpu = PawnIo::open_module(None, &dir, "IntelMSR.bin").map(CpuTemp::new);
        Ok(FanHardware { sio, cpu })
    }

    /// CPU package temperature, or why there is none (module missing, non-Intel CPU, MSR denied, ...).
    pub fn cpu_read(&self) -> Result<f32> {
        self.cpu.as_ref().map_err(Clone::clone)?.read()
    }

    /// Fans, board temperatures, then `CPU` (package) when available.
    pub fn read_all(&self) -> Result<Vec<FanReading>> {
        let mut v = self.sio.read()?;
        if let Ok(t) = self.cpu_read() {
            v.push(temp_row("cpu", "CPU", t));
        }
        Ok(v)
    }
}

// The app backend trait is `Send`; keep the hardware handle usable from a worker thread.
const _: () = {
    const fn send<T: Send>() {}
    send::<FanHardware>();
};

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod testmock;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testmock::Mock;

    fn ready() -> SuperIo<Mock> {
        let m = Mock::new(0x8689);
        m.set(0x0D, 0xA8);
        m.set(0x18, 0x0C); // fan1 = 0x0CA8
        m.set(0x0E, 0xFF);
        m.set(0x19, 0xFF); // fan2 stalled
        m.set(0x15, 0x80); // fan1 automatic
        m.set(0x16, 0x00);
        m.set(0x6B, 0x80); // fan2 manual 50 %
        m.set(0x29, 35);
        m.set(0x2A, 0xFF); // negative -> dropped
        SuperIo::detect(m).unwrap()
    }

    #[test]
    fn tach_to_rpm() {
        assert_eq!(rpm_from_tach(0x0CA8), Some(208));
        assert_eq!(rpm_from_tach(0x40), Some(10547));
        assert_eq!(rpm_from_tach(0x3F), None);
        assert_eq!(rpm_from_tach(0), None);
        assert_eq!(rpm_from_tach(0xFFFF), Some(0));
    }

    #[test]
    fn percent_duty_clamp() {
        assert_eq!(percent_to_duty(100), 255);
        assert_eq!(percent_to_duty(0), percent_to_duty(20));
        assert_eq!(percent_to_duty(250), 255);
        assert_eq!(percent_to_duty(20), 51);
        assert_eq!(duty_to_percent(255), 100);
        assert_eq!(duty_to_percent(0), 0);
        for p in 20..=100u8 {
            assert_eq!(duty_to_percent(percent_to_duty(p)), p);
        }
        assert_eq!((clamp_percent(5), clamp_percent(50), clamp_percent(200)), (20, 50, 100));
    }

    #[test]
    fn error_texts() {
        let a = FanError::AccessDenied(0x8007_0005u32 as i32);
        assert!(a.en().contains("0x80070005") && a.en().contains("administrator"));
        assert!(a.de().contains("Zugriff verweigert") && a.de().contains("Administrator"));
        assert!(FanError::ChipNotFound.de().contains("erkannt"));
        assert!(FanError::ModuleNotFound("x\\LpcIO.bin".into()).en().contains("LpcIO.bin"));
        assert!(FanError::DriverMissing("PawnIOLib.dll".into()).de().contains("PawnIO"));
        assert!(FanError::WriteDisabled.en().contains("not enabled"));
        let c = FanError::Call { func: "ioctl_pio_inb".into(), hr: 0xD000_0022u32 as i32 };
        assert!(c.en().contains("0xD0000022") && c.en().contains("denied"));
    }

    #[test]
    fn detects_it8689() {
        let s = ready();
        assert_eq!(s.info.chip_id, 0x8689);
        assert_eq!(s.info.name, "IT8689E");
        assert_eq!(s.info.base, 0xA30);
        assert_eq!(s.info.config_port, 0x2E);
        assert!(!s.ex.s.borrow().entered, "config mode left");
    }

    #[test]
    fn no_chip_and_unknown_chip() {
        assert_eq!(SuperIo::detect(Mock::new(0xFFFF)).err(), Some(FanError::ChipNotFound));
        assert_eq!(SuperIo::detect(Mock::new(0x1234)).err(), Some(FanError::ChipNotFound));
        assert_eq!(SuperIo::detect(Mock::new(0x8665)).err(), Some(FanError::ChipNotSupported(0x8665)));
    }

    #[test]
    fn rejects_foreign_vendor() {
        let m = Mock::new(0x8689);
        m.set(0x58, 0x12);
        assert!(matches!(SuperIo::detect(m).err(), Some(FanError::Hwm(_))));
    }

    #[test]
    fn reads_fans_and_temps() {
        let r = ready().read().unwrap();
        let f1 = &r[0];
        assert_eq!((f1.id.as_str(), f1.name.as_str(), f1.rpm, f1.percent), ("fan1", "Fan1", Some(208), None));
        let f2 = &r[1];
        assert_eq!((f2.rpm, f2.percent), (Some(0), Some(50)));
        // fan3 reads 0 -> no signal; fan4+5 enabled, fan6 disabled by reg 0x0C
        assert_eq!(r.iter().filter(|x| x.id.starts_with("fan")).count(), 5);
        let t = r.iter().find(|x| x.id == "temp1").unwrap();
        assert_eq!(t.temp_c, Some(35.0));
        assert!(r.iter().all(|x| x.id != "temp2"));
    }

    fn control() -> SuperIo<Mock> {
        let m = Mock::new(0x8689);
        m.set(0x15, 0x80);
        m.set(0x16, 0x00);
        m.set(0x6B, 0x80);
        SuperIo::detect_control(m).unwrap()
    }

    #[test]
    fn read_only_handle_cannot_write() {
        let mut s = ready();
        assert_eq!(s.set_manual_percent(0, 50), Err(FanError::WriteDisabled));
        assert!(s.ex.s.borrow().log.is_empty(), "nothing written");
    }

    #[test]
    fn write_then_restore() {
        let mut s = control();
        s.ex.set(0x13, 0x00);
        s.ex.set(0x63, 0x77);
        s.set_manual_percent(0, 5).unwrap(); // clamped to 20 % = 51
        assert_eq!(s.ex.reg(0x15), 0x7F);
        assert_eq!(s.ex.reg(0x63), 51);
        assert_eq!(s.ex.reg(0x13), 0x01);
        assert_eq!(s.set_manual_percent(6, 50), Err(FanError::BadArgument("fan index out of range")));
        s.restore_all().unwrap();
        assert_eq!((s.ex.reg(0x15), s.ex.reg(0x63), s.ex.reg(0x13)), (0x80, 0x77, 0x00));
    }

    #[test]
    fn duty_is_written_before_the_register_goes_manual() {
        let mut s = control();
        s.set_manual_percent(0, 50).unwrap();
        let log = s.ex.s.borrow().log.clone();
        let (duty, ctrl) = (log.iter().position(|w| w.0 == 0x63).unwrap(), log.iter().position(|w| w.0 == 0x15).unwrap());
        assert!(duty < ctrl, "{log:?}");
    }

    #[test]
    fn drop_restores() {
        let m = std::rc::Rc::new(Mock::new(0x8689));
        m.set(0x6B, 0x33);
        let mut s = SuperIo::detect_control(m.clone()).unwrap();
        s.set_manual_percent(1, 80).unwrap();
        assert_eq!(m.reg(0x6B), 204);
        drop(s);
        assert_eq!(m.reg(0x6B), 0x33);
    }

    struct MsrMock(u64, u64);
    impl Executor for MsrMock {
        fn call(&self, _n: &str, i: &[u64], _o: usize) -> Result<Vec<u64>> {
            Ok(vec![if i[0] == 0x1B1 { self.0 } else { self.1 }])
        }
    }

    #[test]
    fn cpu_temp() {
        // readout 40 below TjMax 100; bit 31 is not required
        assert_eq!(CpuTemp::new(MsrMock(40 << 16, 100 << 16)).read().unwrap(), 60.0);
        assert_eq!(CpuTemp::new(MsrMock(1 << 31 | 10 << 16, 0)).read().unwrap(), 90.0);
    }
}
