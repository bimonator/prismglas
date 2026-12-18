//! The service itself: SCM glue, the state folder and the control loop (one thread, one tick per 2 s).

use crate::install::{install_dir, state_dir};
use crate::pipe;
use prismglas_fan::control::{boot_secs, is_unsupported, Controller, Status};
use prismglas_fan::proto::{Hw, PIPE_NAME};
use prismglas_fan::gpu;
use prismglas_fan::state::FanState;
use prismglas_fan::{CpuTemp, FanHardware, PawnIo};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use windows::core::{w, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::{LocalFree, ERROR_ALREADY_EXISTS, ERROR_CALL_NOT_IMPLEMENTED, ERROR_SUCCESS, HANDLE, HLOCAL, NO_ERROR};
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT};
use windows::Win32::Security::{CreateWellKnownSid, EqualSid, WinBuiltinAdministratorsSid, WinLocalSystemSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, WELL_KNOWN_SID_TYPE};
use windows::Win32::Storage::FileSystem::CreateDirectoryW;
use windows::Win32::System::Services::*;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

const TICK: Duration = Duration::from_secs(2);
const RETRY_MS: u64 = 10_000;
const RETRY_UNSUPPORTED_MS: u64 = 300_000;
/// SYSTEM and Administrators full control, Users read only; protected = nothing inherited from ProgramData.
const STATE_SDDL: PCWSTR = w!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FR;;;BU)");

/// What the pipe thread and the loop share. The loop never waits for the pipe, it only takes the lock for a moment.
#[derive(Default)]
pub struct Shared {
    pub state: FanState,
    pub status: Status,
    pub hw: Hw,
    pub error: Option<(String, String)>,
}

pub type Sh = Arc<Mutex<Shared>>;

pub fn lock(sh: &Sh) -> MutexGuard<'_, Shared> {
    sh.lock().unwrap_or_else(|e| e.into_inner())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

// ---------------------------------------------------------------- state folder

fn owner_trusted(dir: &Path) -> bool {
    let p = wide(&dir.to_string_lossy());
    let (mut owner, mut sd) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
    // SAFETY: `p` is NUL-terminated; the out pointers are valid; `sd` owns `owner` and is freed once below.
    unsafe {
        if GetNamedSecurityInfoW(PCWSTR(p.as_ptr()), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, Some(&mut owner), None, None, None, &mut sd) != ERROR_SUCCESS {
            return false;
        }
        let known = |kind: WELL_KNOWN_SID_TYPE| {
            let mut buf = [0u8; 68]; // SECURITY_MAX_SID_SIZE
            let mut len = buf.len() as u32;
            CreateWellKnownSid(kind, None, Some(PSID(buf.as_mut_ptr().cast())), &mut len).is_ok() && EqualSid(owner, PSID(buf.as_mut_ptr().cast())).is_ok()
        };
        let ok = known(WinLocalSystemSid) || known(WinBuiltinAdministratorsSid);
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        ok
    }
}

/// Creates the folder with the explicit DACL in one call (no window in which it has the default one). A folder that
/// already exists must belong to SYSTEM or Administrators and not be a link, otherwise a normal user could have planted it.
pub fn ensure_state_dir(dir: &Path) -> Result<(), String> {
    let p = wide(&dir.to_string_lossy());
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: plain Win32 calls; `p`, `sa` and `sd` outlive them; the descriptor is freed afterwards.
    let r = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(STATE_SDDL, SDDL_REVISION_1, &mut sd, None).map_err(|e| e.to_string())?;
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        let r = CreateDirectoryW(PCWSTR(p.as_ptr()), Some(&sa));
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        r
    };
    match r {
        Ok(()) => Ok(()),
        Err(e) if e.code() == HRESULT::from_win32(ERROR_ALREADY_EXISTS.0) => {
            use std::os::windows::fs::MetadataExt;
            let link = std::fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
            if !link.is_dir() || link.file_attributes() & 0x400 != 0 {
                return Err(format!("{} is a link or not a folder", dir.display()));
            }
            owner_trusted(dir).then_some(()).ok_or_else(|| format!("{} belongs to someone else, refused", dir.display()))
        }
        Err(e) => Err(format!("create {}: {e}", dir.display())),
    }
}

// ---------------------------------------------------------------- SCM

static STATUS_H: AtomicUsize = AtomicUsize::new(0);
static STOP_EVT: AtomicUsize = AtomicUsize::new(0);
static STOP: AtomicBool = AtomicBool::new(false);

fn report(state: SERVICE_STATUS_CURRENT_STATE, accept: u32, hint: u32) {
    let st = SERVICE_STATUS { dwServiceType: SERVICE_WIN32_OWN_PROCESS, dwCurrentState: state, dwControlsAccepted: accept, dwWaitHint: hint, ..Default::default() };
    // SAFETY: the handle was returned by RegisterServiceCtrlHandlerExW and stays valid for the process life.
    unsafe {
        let _ = SetServiceStatus(SERVICE_STATUS_HANDLE(STATUS_H.load(Ordering::SeqCst) as *mut c_void), &st);
    }
}

const ACCEPT: u32 = SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_PRESHUTDOWN;

unsafe extern "system" fn handler(ctrl: u32, _ty: u32, _data: *mut c_void, _ctx: *mut c_void) -> u32 {
    match ctrl {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN | SERVICE_CONTROL_PRESHUTDOWN => {
            STOP.store(true, Ordering::SeqCst);
            report(SERVICE_STOP_PENDING, 0, 10_000);
            // SAFETY: the event handle stays open until the process ends.
            let _ = unsafe { SetEvent(HANDLE(STOP_EVT.load(Ordering::SeqCst) as *mut c_void)) };
            NO_ERROR.0
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR.0,
        _ => ERROR_CALL_NOT_IMPLEMENTED.0,
    }
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
    // SAFETY: static name; the handler is a plain function.
    let Ok(h) = (unsafe { RegisterServiceCtrlHandlerExW(w!("PrismglasFan"), Some(handler), None) }) else { return };
    STATUS_H.store(h.0 as usize, Ordering::SeqCst);
    report(SERVICE_START_PENDING, 0, 10_000);
    // SAFETY: plain event creation; kept open on purpose.
    if let Ok(e) = unsafe { CreateEventW(None, true, false, None) } {
        STOP_EVT.store(e.0 as usize, Ordering::SeqCst);
    }
    report(SERVICE_RUNNING, ACCEPT, 0);
    // A panic must not unwind out of an extern "system" function; the loop restores the fans itself.
    let _ = std::panic::catch_unwind(work);
    report(SERVICE_STOPPED, 0, 0);
}

/// Entry for `prismglas-fansvc.exe run`. 0 = the service ended normally.
pub fn run() -> i32 {
    let name = wide("PrismglasFan");
    let table = [SERVICE_TABLE_ENTRYW { lpServiceName: PWSTR(name.as_ptr() as *mut u16), lpServiceProc: Some(service_main) }, SERVICE_TABLE_ENTRYW::default()];
    // SAFETY: the table is NUL-terminated (last entry empty) and outlives the call, which blocks until the service stopped.
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }.map_or(1, |()| 0)
}

fn wait_stop(d: Duration) -> bool {
    let e = STOP_EVT.load(Ordering::SeqCst);
    if e == 0 {
        std::thread::sleep(d);
    } else {
        // SAFETY: the event handle stays open until the process ends.
        unsafe { WaitForSingleObject(HANDLE(e as *mut c_void), d.as_millis() as u32) };
    }
    STOP.load(Ordering::SeqCst)
}

// ---------------------------------------------------------------- control loop

type Hardware = (Controller<PawnIo>, Option<CpuTemp<PawnIo>>);

fn open_hw(modules: &Path, originals: PathBuf) -> Result<Hardware, prismglas_fan::FanError> {
    let FanHardware { sio, cpu } = FanHardware::open_control(modules)?;
    Ok((Controller::new(sio, originals, boot_secs()), cpu.ok()))
}

fn work() {
    let (dir, state) = match (install_dir(), state_dir()) {
        (Ok(d), Ok(s)) => (d, s),
        _ => return,
    };
    let sh: Sh = Arc::new(Mutex::new(Shared::default()));
    // Modules (code that runs in the driver) only from the admin-only install folder, never from next to a copy in a user folder.
    let here = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    let installed = here.is_some_and(|h| h.to_string_lossy().eq_ignore_ascii_case(&dir.to_string_lossy()));
    let state_ok = ensure_state_dir(&state);
    let fans_file = state.join("fans.json");
    if let (true, Ok(())) = (installed, &state_ok) {
        // Saved settings. A missing or damaged file means mode off (BIOS).
        lock(&sh).state = prismglas_fan::state::load(&fans_file);
        let (sh2, f2) = (sh.clone(), fans_file.clone());
        let _ = std::thread::Builder::new().name("pipe".into()).spawn(move || pipe::serve(PIPE_NAME, &sh2, &f2, &STOP));
    } else {
        let why = match (installed, state_ok) {
            (false, _) => "Der Dienst läuft nicht aus dem Installationsordner".to_string(),
            (_, Err(e)) => e,
            _ => String::new(),
        };
        lock(&sh).error = Some((why, "The service does not run from its install folder, or the state folder is not trusted".into()));
        wait_loop();
        return;
    }
    let (modules, originals) = (dir.join("pawnio-modules"), state.join("originals.txt"));
    let mut hw: Option<Hardware> = None;
    let mut retry_at = 0u64;
    loop {
        // SAFETY: no pointers.
        let now = unsafe { GetTickCount64() };
        if hw.is_none() && now >= retry_at {
            match open_hw(&modules, originals.clone()) {
                Ok(h) => hw = Some(h),
                Err(e) => {
                    let mut g = lock(&sh);
                    g.hw = if is_unsupported(&e) { Hw::Unsupported } else { Hw::Wait };
                    g.error = Some((e.de(), e.en()));
                    retry_at = now + if is_unsupported(&e) { RETRY_UNSUPPORTED_MS } else { RETRY_MS };
                }
            }
        }
        if let Some((ctl, cpu)) = hw.as_mut() {
            let st = lock(&sh).state.clone();
            let mut temp = cpu.as_ref().and_then(|c| c.read().ok());
            if st.gpu {
                temp = gpu::warmest(temp, gpu::temperature());
            }
            match ctl.guarded(|c| c.tick(&st, temp, now)) {
                Some(s) => {
                    let mut g = lock(&sh);
                    (g.hw, g.error, g.status) = (Hw::Run, s.error.clone(), s);
                }
                None => {
                    // A panic: the fans are already back with the BIOS. Start over later.
                    hw = None;
                    retry_at = now + RETRY_MS;
                    let mut g = lock(&sh);
                    (g.hw, g.error) = (Hw::Wait, Some(("Interner Fehler, die Lüfter sind wieder beim BIOS".into(), "Internal error, the fans are back with the BIOS".into())));
                }
            }
        }
        if wait_stop(TICK) {
            break;
        }
    }
    if let Some((mut ctl, _)) = hw {
        let _ = ctl.restore(); // stop, shutdown: BIOS first
    }
}

/// Stays alive without touching any hardware (not installed properly), so the manager does not restart it in a loop.
fn wait_loop() {
    while !wait_stop(Duration::from_secs(5)) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_folder_rules() {
        let d = std::env::temp_dir().join(format!("prismglas-state-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        ensure_state_dir(&d).expect("created with the explicit DACL");
        assert!(d.is_dir());
        // created by a normal user (tests run unelevated): a second call must refuse it, an elevated run accepts it
        let again = ensure_state_dir(&d);
        assert_eq!(again.is_ok(), owner_trusted(&d));
        let _ = std::fs::remove_dir_all(&d);
        // a folder owned by TrustedInstaller / SYSTEM
        assert!(!owner_trusted(Path::new(r"C:\Windows")), "TrustedInstaller is not SYSTEM or Administrators");
        assert!(owner_trusted(Path::new(r"C:\ProgramData")));
        let f = std::env::temp_dir().join(format!("prismglas-state-file-{}", std::process::id()));
        std::fs::write(&f, "x").unwrap();
        assert!(ensure_state_dir(&f).is_err(), "a file is not a folder");
        let _ = std::fs::remove_file(&f);
    }
}
