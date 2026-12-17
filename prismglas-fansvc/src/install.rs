//! `install` / `uninstall`: run elevated (the app starts them with "runas"). Errors go to `install.log`, exit code 1.

use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::System::Services::*;

pub const NAME: PCWSTR = w!("PrismglasFan");
const EXE: &str = "prismglas-fansvc.exe";

/// `%ProgramFiles%\Prismglas`, admin-only writable.
pub fn install_dir() -> Result<PathBuf, String> {
    prismglas_fan::program_files().map(|p| p.join("Prismglas")).ok_or_else(|| "Program Files folder not found".to_string())
}

pub fn state_dir() -> Result<PathBuf, String> {
    prismglas_fan::program_data().map(|p| p.join("Prismglas")).ok_or_else(|| "ProgramData folder not found".to_string())
}

pub fn run(f: fn() -> Result<(), String>) -> i32 {
    match f() {
        Ok(()) => 0,
        Err(e) => {
            if let Ok(d) = install_dir() {
                let _ = std::fs::create_dir_all(&d);
                let _ = std::fs::write(d.join("install.log"), format!("{e}\n"));
            }
            1
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Closes the service-control handle on drop.
struct Sc(SC_HANDLE);

impl Drop for Sc {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenSCManagerW / OpenServiceW / CreateServiceW and is closed exactly once.
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn open_scm() -> Result<Sc, String> {
    // SAFETY: null machine and database names mean "local, active database".
    unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ALL_ACCESS) }.map(Sc).map_err(|e| format!("OpenSCManager: {e}"))
}

fn open_service(scm: &Sc, access: u32) -> Option<Sc> {
    // SAFETY: valid manager handle, static service name.
    unsafe { OpenServiceW(scm.0, NAME, access) }.ok().map(Sc)
}

/// Stop and wait until it is gone (the exe is locked while it runs). A service that is not running is fine.
fn stop(svc: &Sc) {
    let mut st = SERVICE_STATUS::default();
    // SAFETY: valid service handle, `st` is a plain out struct.
    unsafe {
        let _ = ControlService(svc.0, SERVICE_CONTROL_STOP, &mut st);
        for _ in 0..120 {
            if QueryServiceStatus(svc.0, &mut st).is_err() || st.dwCurrentState == SERVICE_STOPPED {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

fn retry<T>(what: &str, mut f: impl FnMut() -> std::io::Result<T>) -> Result<T, String> {
    let mut last = None;
    for _ in 0..40 {
        match f() {
            Ok(v) => return Ok(v),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(Duration::from_millis(250)); // the stopped exe may be locked for a moment
    }
    Err(format!("{what}: {}", last.map_or_else(String::new, |e| e.to_string())))
}

fn copy_modules(from: &Path, to: &Path) -> Result<(), String> {
    if !from.join("LpcIO.bin").is_file() {
        return Err(format!("pawnio-modules\\LpcIO.bin not found next to the program ({})", from.display()));
    }
    std::fs::create_dir_all(to).map_err(|e| format!("create {}: {e}", to.display()))?;
    for e in std::fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
        let name = e.file_name();
        let n = name.to_string_lossy();
        if e.file_type().is_ok_and(|t| t.is_file()) && (n.ends_with(".bin") || n == "COPYING") {
            std::fs::copy(e.path(), to.join(&name)).map_err(|e| format!("copy {n}: {e}"))?;
        }
    }
    Ok(())
}

pub fn install() -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let (src, dest) = (me.parent().ok_or("no exe folder")?.to_path_buf(), install_dir()?);
    let dest_exe = dest.join(EXE);
    let scm = open_scm()?;
    if let Some(old) = open_service(&scm, SERVICE_STOP | SERVICE_QUERY_STATUS) {
        stop(&old); // update: the old exe must not run while it is replaced
    }
    std::fs::create_dir_all(&dest).map_err(|e| format!("create {}: {e}", dest.display()))?;
    if std::fs::canonicalize(&me).ok() != std::fs::canonicalize(&dest_exe).ok() {
        retry("copy exe", || std::fs::copy(&me, &dest_exe))?;
    }
    if std::fs::canonicalize(src.join("pawnio-modules")).ok() != std::fs::canonicalize(dest.join("pawnio-modules")).ok() {
        copy_modules(&src.join("pawnio-modules"), &dest.join("pawnio-modules"))?;
    }
    let path = wide(&format!("\"{}\" run", dest_exe.display())); // quoted: Program Files has a space
    let svc = match open_service(&scm, SERVICE_ALL_ACCESS) {
        // SAFETY: valid handle; `path` outlives the call; NO_CHANGE keeps the other fields, a null account = LocalSystem.
        Some(s) => unsafe {
            ChangeServiceConfigW(s.0, ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE), SERVICE_AUTO_START, SERVICE_ERROR(SERVICE_NO_CHANGE), PCWSTR(path.as_ptr()), PCWSTR::null(), None, PCWSTR::null(), PCWSTR::null(), PCWSTR::null(), w!("Prismglas Fan Control"))
                .map(|()| s)
                .map_err(|e| format!("ChangeServiceConfig: {e}"))?
        },
        // SAFETY: valid manager handle; all strings are NUL-terminated and outlive the call.
        None => unsafe {
            CreateServiceW(scm.0, NAME, w!("Prismglas Fan Control"), SERVICE_ALL_ACCESS, SERVICE_WIN32_OWN_PROCESS, SERVICE_AUTO_START, SERVICE_ERROR_NORMAL, PCWSTR(path.as_ptr()), PCWSTR::null(), None, PCWSTR::null(), PCWSTR::null(), PCWSTR::null())
                .map(Sc)
                .map_err(|e| format!("CreateService: {e}"))?
        },
    };
    let delayed = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: true.into() };
    let mut actions = [SC_ACTION { Type: SC_ACTION_RESTART, Delay: 1000 }; 3];
    let fail = SERVICE_FAILURE_ACTIONSW { dwResetPeriod: 86_400, lpRebootMsg: PWSTR::null(), lpCommand: PWSTR::null(), cActions: 3, lpsaActions: actions.as_mut_ptr() };
    let mut desc = wide("Keeps the fan curves of Prismglas running, also when the app is closed.");
    let d = SERVICE_DESCRIPTIONW { lpDescription: PWSTR(desc.as_mut_ptr()) };
    // SAFETY: valid handle; each pointer is to a live struct of the type the info level expects.
    unsafe {
        ChangeServiceConfig2W(svc.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some((&raw const delayed).cast())).map_err(|e| format!("delayed start: {e}"))?;
        ChangeServiceConfig2W(svc.0, SERVICE_CONFIG_FAILURE_ACTIONS, Some((&raw const fail).cast())).map_err(|e| format!("recovery: {e}"))?;
        let _ = ChangeServiceConfig2W(svc.0, SERVICE_CONFIG_DESCRIPTION, Some((&raw const d).cast()));
        match StartServiceW(svc.0, None) {
            Ok(()) => {}
            Err(e) if e.code() == windows::core::HRESULT::from_win32(1056) => {} // already running
            Err(e) => return Err(format!("StartService: {e}")),
        }
    }
    let _ = std::fs::remove_file(dest.join("install.log"));
    Ok(())
}

pub fn uninstall() -> Result<(), String> {
    let scm = open_scm()?;
    if let Some(s) = open_service(&scm, SERVICE_STOP | SERVICE_QUERY_STATUS | windows::Win32::Storage::FileSystem::DELETE.0) {
        stop(&s); // the service gives the fans back to the BIOS on stop
        // SAFETY: valid service handle with DELETE access.
        unsafe { DeleteService(s.0) }.map_err(|e| format!("DeleteService: {e}"))?;
    }
    let mut err = Vec::new();
    for d in [install_dir()?, state_dir()?] {
        if d.exists() {
            if let Err(e) = retry("remove folder", || std::fs::remove_dir_all(&d)) {
                err.push(format!("{}: {e}", d.display())); // running from the installed copy: its own exe stays
            }
        }
    }
    if err.is_empty() {
        Ok(())
    } else {
        Err(err.join("; "))
    }
}
