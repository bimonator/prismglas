//! Link to the fan service (`prismglas-fansvc.exe`, see `prismglas_fan::proto`): ask it over the pipe, and start its
//! `install` / `uninstall` through UAC ("runas") in a background thread. The app itself never touches the hardware.

use prismglas_fan::proto::{self, Answer, PIPE_NAME};
use prismglas_fan::state::FanState;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use windows::core::{w, HRESULT, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

const EXE: &str = "prismglas-fansvc.exe";
const PIPE_BUSY: i32 = 231;

pub fn driver_installed() -> bool {
    prismglas_fan::program_files().is_some_and(|p| p.join("PawnIO").join("PawnIOLib.dll").is_file())
}

/// The installed service copy (readable by everybody).
pub fn service_installed() -> bool {
    prismglas_fan::program_files().is_some_and(|p| p.join("Prismglas").join(EXE).is_file())
}

pub fn install_log() -> PathBuf {
    prismglas_fan::program_files().unwrap_or_default().join("Prismglas").join("install.log")
}

fn ask(line: &str) -> std::io::Result<String> {
    let mut f = None;
    for _ in 0..20 {
        match std::fs::OpenOptions::new().read(true).write(true).open(PIPE_NAME) {
            Ok(h) => {
                f = Some(h);
                break;
            }
            Err(e) if e.raw_os_error() == Some(PIPE_BUSY) => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(e) => return Err(e),
        }
    }
    let mut f = f.ok_or_else(|| std::io::Error::other("pipe busy"))?;
    f.write_all(format!("{line}\n").as_bytes())?;
    let (mut out, mut buf) = (Vec::new(), [0u8; 1024]);
    while !out.contains(&b'\n') && out.len() < 2 * proto::MAX_LINE + 64 {
        match f.read(&mut buf)? {
            0 => break,
            n => out.extend_from_slice(&buf[..n]),
        }
    }
    Ok(String::from_utf8_lossy(&out).trim_end().to_string())
}

fn answer(line: &str) -> Result<Answer, String> {
    let r = ask(line).map_err(|e| e.to_string())?;
    if let Some(e) = r.strip_prefix("err|") {
        return Err(e.to_string());
    }
    proto::parse_answer(&r).ok_or_else(|| "invalid answer from the fan service".to_string())
}

pub fn get() -> Result<Answer, String> {
    answer("get")
}

pub fn set(s: &FanState) -> Result<Answer, String> {
    answer(&proto::encode_set(s))
}

// ---------------------------------------------------------------- install / uninstall through UAC

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    Idle,
    /// Waiting for the Windows prompt and the work.
    Running,
    Declined,
    NoExe,
    Failed(String),
}

pub type JobState = Arc<Mutex<Job>>;

pub fn job_state() -> JobState {
    Arc::new(Mutex::new(Job::Idle))
}

pub fn job(s: &JobState) -> Job {
    s.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Runs `prismglas-fansvc.exe <verb>` next to this exe with administrator rights. Returns at once.
pub fn run_elevated(verb: &'static str, st: &JobState, repaint: impl Fn() + Send + 'static) {
    let st = st.clone();
    let set = move |j: Job| *st.lock().unwrap_or_else(|e| e.into_inner()) = j;
    let exe = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(EXE))).filter(|p| p.is_file());
    let Some(exe) = exe else {
        set(Job::NoExe);
        repaint();
        return;
    };
    set(Job::Running);
    let _ = std::thread::Builder::new().name("prismglas-fansvc-setup".into()).spawn(move || {
        set(match elevated(&exe, verb, 120_000) {
            Ok(0) => Job::Idle,
            Ok(code) => Job::Failed(format!("exit code {code}")),
            Err(j) => j,
        });
        repaint();
    });
}

/// Runs `exe <args>` with administrator rights and waits. The exit code, or why it did not run.
pub fn elevated(exe: &std::path::Path, args: &str, wait_ms: u32) -> Result<u32, Job> {
    let (file, args) = (wide(&exe.to_string_lossy()), wide(args));
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        // Our own helpers work unseen; a program without arguments is an installer with a window.
        nShow: if args.len() > 1 { SW_HIDE.0 } else { SW_SHOWNORMAL.0 },
        ..Default::default()
    };
    // SAFETY: SHELLEXECUTEINFOW is filled completely and the buffers outlive the call. The process handle is ours (NOCLOSEPROCESS)
    // and closed once below; the wait is limited.
    unsafe {
        match ShellExecuteExW(&mut sei) {
            Ok(()) if !sei.hProcess.is_invalid() => {}
            Ok(()) => return Err(Job::Failed("not started".into())),
            Err(e) if e.code() == HRESULT::from_win32(1223) => return Err(Job::Declined), // ERROR_CANCELLED
            Err(e) => return Err(Job::Failed(e.to_string())),
        }
        let h: HANDLE = sei.hProcess;
        WaitForSingleObject(h, wait_ms);
        let mut code = 1u32;
        let ok = GetExitCodeProcess(h, &mut code).is_ok();
        let _ = CloseHandle(h);
        if ok { Ok(code) } else { Err(Job::Failed("no exit code".into())) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_service_means_no_answer() {
        // The pipe only exists while the service runs; on a test machine without it the error is plain, not a hang.
        if !std::path::Path::new(PIPE_NAME).exists() {
            assert!(get().is_err());
        }
    }

    #[test]
    fn missing_exe_is_reported() {
        let st = job_state();
        let exe = std::env::current_exe().unwrap().parent().unwrap().join(EXE);
        if !exe.is_file() {
            run_elevated("install", &st, || {});
            assert_eq!(job(&st), Job::NoExe);
        }
    }
}
