//! glasleiste starter: injects glasleiste_tap.dll into Explorer via XAML Diagnostics.
//!   glasleiste run      inject, re-inject after Explorer restarts (stays running)
//!   glasleiste restore  write `mode=default` into the config (taskbar returns to normal)
//!   glasleiste tray-test  only the tray icon (no injection); ends via the menu entry "Beenden"
//! Options: `--config <path>` (config file instead of %APPDATA%), `--trace` (DLL logs the element tree),
//! `--process <exe>` (diagnostics: inject into all processes of that name instead of the taskbar).
//! `run` also styles the Start menu and the search window (SearchHost, an AppContainer) while `start=on`.

mod folders;
mod tray;

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::time::{Duration, Instant};

use windows::core::{Error, HRESULT, HSTRING, PCWSTR, PWSTR, GUID, w, s};
use windows::Win32::Foundation::{CloseHandle, DuplicateHandle, GetLastError, DUPLICATE_HANDLE_OPTIONS, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::ProcessStatus::K32EnumProcesses;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, GetCurrentProcess, OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, INFINITE,
    PROCESS_DUP_HANDLE, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};

/// Keep in sync with the DLL.
const CLSID_TAP: GUID = GUID::from_u128(0x6f3a9c1e_52d4_4b7a_9e08_31c5a7d2b4f6);
const DEFAULT_CONFIG: &str = "# glasleiste config\n# mode: acrylic | blur | clear | default\nmode=acrylic\n# tint: RRGGBBAA\ntint=00000080\n# start: on | off (same look for the Start menu)\nstart=off\n# line: on | off (thin line on top of the taskbar)\nline=off\n# battery: on | off (headset/mouse battery text in the taskbar, data from battery.txt)\nbattery=on\n";
const RESTART_WINDOW: Duration = Duration::from_secs(30);
/// Processes that draw the Start menu and the search panel (injected while `start=on`). SearchHost is an
/// AppContainer: it needs the ACL grant from `grant_app_packages` and a duplicated starter handle.
const START_PROCESSES: [&str; 2] = ["StartMenuExperienceHost.exe", "SearchHost.exe"];
/// The Windows Settings window (injected while `settings=on`).
const SETTINGS_PROCESS: &str = "SystemSettings.exe";
/// XAML Diagnostics connection names must be unique per attempt, process-wide.
static CONN: AtomicU32 = AtomicU32::new(0);

#[derive(Default)]
struct Opts {
    config: Option<PathBuf>,
    trace: bool,
    process: Option<String>,
}

fn parse_opts(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--config" => o.config = Some(it.next().ok_or("--config needs a path")?.into()),
            "--process" => o.process = Some(it.next().ok_or("--process needs an exe name")?.clone()),
            "--trace" => o.trace = true,
            other => return Err(format!("unknown option '{other}'")),
        }
    }
    Ok(o)
}

type InitXamlDiag = unsafe extern "system" fn(PCWSTR, u32, PCWSTR, PCWSTR, GUID, PCWSTR) -> HRESULT;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opts = parse_opts(args.get(1..).unwrap_or_default());
    let result = match (args.first().map(String::as_str), opts) {
        (Some("run"), Ok(o)) => run(&o),
        (Some("restore"), Ok(o)) => restore(&o),
        (Some("__inject"), _) => inject_child(&args),
        (Some("tray-test"), _) => {
            tray::run_loop(None);
            Err("tray window ended".into())
        }
        (Some("install"), _) => install(),
        (Some("uninstall"), _) => uninstall(),
        (Some("run" | "restore"), Err(e)) => Err(e),
        _ => Err("usage: glasleiste run | restore [--config <path>] [--trace] [--process <exe>] | install | uninstall | tray-test".to_string()),
    };
    tray::remove();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("glasleiste: {e}");
            ExitCode::FAILURE
        }
    }
}

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

/// Copy the programs to `%LOCALAPPDATA%\glasleiste\bin` and start `run` at logon.
/// `conhost --headless` keeps the console window away; shortcut: reg.exe instead of the registry API.
fn install() -> Result<(), String> {
    let src = std::env::current_exe().map_err(|e| e.to_string())?.parent().ok_or("no exe folder")?.to_path_buf();
    let dst = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA not set")?).join("glasleiste").join("bin");
    std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    if src != dst {
        for f in ["glasleiste.exe", "glasleiste_tap.dll", "glasleiste-settings.exe", "prismglas.exe"] {
            let from = src.join(f);
            if from.exists() {
                std::fs::copy(&from, dst.join(f)).map_err(|e| format!("copy {f}: {e} (stop `glasleiste run` and restart Explorer first)"))?;
            }
        }
    }
    let cmd = format!("conhost.exe --headless \"{}\" run", dst.join("glasleiste.exe").display());
    reg(&["add", RUN_KEY, "/v", "glasleiste", "/t", "REG_SZ", "/d", &cmd, "/f"])?;
    println!("installed to {}; starts at logon", dst.display());
    Ok(())
}

fn uninstall() -> Result<(), String> {
    reg(&["delete", RUN_KEY, "/v", "glasleiste", "/f"])?;
    println!("autostart removed (files stay in %LOCALAPPDATA%\\glasleiste\\bin)");
    Ok(())
}

fn reg(args: &[&str]) -> Result<(), String> {
    let out = std::process::Command::new("reg").args(args).output().map_err(|e| format!("reg.exe: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("reg.exe failed: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

fn config_path(opts: &Opts) -> Result<PathBuf, String> {
    if let Some(p) = &opts.config {
        return std::path::absolute(p).map_err(|e| format!("{}: {e}", p.display()));
    }
    let appdata = std::env::var_os("APPDATA").ok_or("APPDATA not set")?;
    Ok(PathBuf::from(appdata).join("glasleiste").join("config.txt"))
}

fn restore(opts: &Opts) -> Result<(), String> {
    let path = config_path(opts)?;
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let mut found = false;
    let mut lines: Vec<String> = old
        .lines()
        .map(|l| {
            let key = l.split('=').next().unwrap_or("").trim();
            if l.contains('=') && key.eq_ignore_ascii_case("mode") {
                found = true;
                "mode=default".to_string()
            } else {
                l.to_string()
            }
        })
        .collect();
    if !found {
        lines.push("mode=default".to_string());
    }
    std::fs::create_dir_all(path.parent().ok_or("bad config path")?).map_err(|e| e.to_string())?;
    std::fs::write(&path, lines.join("\r\n") + "\r\n").map_err(|e| format!("{}: {e}", path.display()))?;
    println!("mode=default written to {}", path.display());
    Ok(())
}

fn run(opts: &Opts) -> Result<(), String> {
    let dll = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("glasleiste_tap.dll");
    if !dll.is_file() {
        return Err(format!("{} not found", dll.display()));
    }
    let cfg = config_path(opts)?;
    if !cfg.exists() {
        std::fs::create_dir_all(cfg.parent().ok_or("bad config path")?).map_err(|e| e.to_string())?;
        std::fs::write(&cfg, DEFAULT_CONFIG).map_err(|e| format!("{}: {e}", cfg.display()))?;
    }
    grant_app_packages(dll.parent(), false);
    grant_app_packages(cfg.parent(), opts.trace || opts.process.is_some());
    let me = std::process::id();
    // pid;trace;starter handle (0 = none, the child fills it in for hosts);config path. Path only with --config,
    // otherwise the target reads %APPDATA% itself.
    let trace = u8::from(opts.trace || opts.process.is_some());
    let data = format!("{me};{trace};0;{}", opts.config.as_ref().map_or(String::new(), |_| cfg.display().to_string()));

    if let Some(name) = &opts.process {
        println!("diagnostics: injecting into every {name} (Ctrl+C to stop), tree -> start-tree.log next to the config");
        let _ = std::fs::remove_file(cfg.with_file_name("start-tree.log"));
        watch_processes(&dll, &data, std::slice::from_ref(name), &cfg, None);
        return Ok(());
    }

    // SAFETY: static name; the handle stays open until the process ends, which frees the name.
    let first = unsafe { CreateMutexW(None, false, w!("Local\\glasleiste-run")).is_ok() && GetLastError() != ERROR_ALREADY_EXISTS };
    if !first {
        return Ok(()); // one starter is enough (the app starts one every time it opens)
    }
    tray::spawn(opts.config.clone());
    folders::spawn(&cfg);
    apply_rgb();
    // Hosts always get the explicit config path (an AppContainer cannot rely on %APPDATA%); logs then go next to it.
    let (dll2, data2, cfg2) = (dll.clone(), format!("{me};{trace};0;{}", cfg.display()), cfg.clone());
    // Own thread: Settings is often suspended in the background and must not hold up the Start menu.
    let (dll3, data3, cfg3) = (dll2.clone(), data2.clone(), cfg2.clone());
    std::thread::spawn(move || watch_processes(&dll2, &data2, &START_PROCESSES.map(String::from), &cfg2, Some("start")));
    std::thread::spawn(move || watch_processes(&dll3, &data3, &[SETTINGS_PROCESS.to_string()], &cfg3, Some("settings")));

    let mut last_pid = 0u32;
    let mut last_restart: Option<Instant> = None;
    loop {
        let pid = wait_for_explorer(last_pid)?;
        if last_pid != 0 {
            let now = Instant::now();
            if last_restart.is_some_and(|t| now.duration_since(t) < RESTART_WINDOW) {
                return Err("Explorer restarted twice within 30 s, giving up (taskbar stays as Explorer restored it)".into());
            }
            last_restart = Some(now);
        }
        last_pid = pid;
        inject_via_child(pid, &dll, &data, true)?;
        println!("injected into explorer pid {pid}");
        wait_exit(pid);
        println!("explorer pid {pid} ended, waiting for the new one");
    }
}

/// Once at start: `prismglas.exe --apply` restores the saved lighting (headless, ends itself). Only if a state was
/// saved; fire-and-forget so it never delays the injection.
fn apply_rgb() {
    let Some(appdata) = std::env::var_os("APPDATA") else { return };
    let dir = PathBuf::from(appdata).join("prismglas");
    // rgb.json: written by version 0.1, still understood.
    if !["lights.txt", "rgb.json"].iter().any(|f| dir.join(f).is_file()) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let app = exe.with_file_name("prismglas.exe");
    if app.is_file() {
        let mut cmd = std::process::Command::new(app);
        cmd.arg("--apply");
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000); // CREATE_NO_WINDOW
        if let Err(e) = cmd.spawn() {
            eprintln!("glasleiste: cannot start prismglas.exe --apply: {e}");
        }
    }
}

/// AppContainer hosts (SearchHost) can only load the DLL / read the config if "ALL APPLICATION PACKAGES" and
/// "ALL RESTRICTED APPLICATION PACKAGES" may read the folders (`write`: also create logs there, diagnostics only).
/// Best effort; shortcut: icacls.exe instead of the security API.
fn grant_app_packages(dir: Option<&Path>, write: bool) {
    let Some(dir) = dir else { return };
    let perm = if write { "(OI)(CI)(M)" } else { "(OI)(CI)(RX)" };
    let ok = std::process::Command::new("icacls")
        .arg(dir)
        .args(["/grant", &format!("*S-1-15-2-1:{perm}"), &format!("*S-1-15-2-2:{perm}")])
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("glasleiste: could not grant app-package access on {} (Search window stays unstyled)", dir.display());
    }
}

fn enabled(cfg: &Path, key: &str) -> bool {
    std::fs::read_to_string(cfg).is_ok_and(|t| {
        t.lines().any(|l| {
            l.split_once('=').is_some_and(|(k, v)| k.trim().eq_ignore_ascii_case(key) && v.trim().eq_ignore_ascii_case("on"))
        })
    })
}

/// Injects into every new process with one of `names`; a restarted host gets a fresh injection.
/// Polls every 2 s (cheap snapshot) because these hosts start and stop on their own.
/// `gate`: only while the config says `<gate>=on`.
fn watch_processes(dll: &Path, data: &str, names: &[String], cfg: &Path, gate: Option<&str>) {
    let mut seen: Vec<u32> = Vec::new();
    let mut failed: Vec<u32> = Vec::new(); // reported once
    let (mut known, mut wanted): (Vec<u32>, Vec<u32>) = Default::default();
    loop {
        let on = gate.is_none_or(|k| enabled(cfg, k));
        let all = if on { all_pids() } else { Vec::new() };
        // Only ids that are new since the last poll need a look at their name.
        let hit = |p: &u32| exe_name(*p).is_some_and(|e| names.iter().any(|n| n.eq_ignore_ascii_case(&e)));
        wanted.retain(|p| all.contains(p));
        wanted.extend(all.iter().filter(|p| !known.contains(p)).filter(|p| hit(p)));
        let pids = wanted.clone();
        known = all;
        seen.retain(|p| pids.contains(p));
        failed.retain(|p| pids.contains(p));
        let new: Vec<u32> = pids.into_iter().filter(|p| !seen.contains(p)).collect();
        for pid in new {
            // One try per poll: a fresh host has no XAML window yet (0x80070490) and gets it later.
            match inject_via_child(pid, dll, data, false) {
                Ok(()) => {
                    seen.push(pid);
                    println!("injected into pid {pid}");
                }
                Err(e) if !failed.contains(&pid) => {
                    failed.push(pid);
                    eprintln!("glasleiste: pid {pid}: {e} (retrying every 2 s)");
                }
                Err(_) => {}
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// `InitializeXamlDiagnosticsEx` only works for the first target of a process (a second call returns
/// 0x80070490, verified live), so every Start-host injection runs in a short-lived child of this exe.
/// The DLL still watches the long-lived starter (its pid is in `data`).
fn inject_via_child(pid: u32, dll: &Path, data: &str, wait_ready: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let out = std::process::Command::new(exe)
        .args(["__inject", &pid.to_string(), data, if wait_ready { "1" } else { "0" }])
        .env("GLASLEISTE_DLL", dll)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().trim_start_matches("glasleiste: ").to_string())
    }
}

/// `glasleiste __inject <pid> <data> <wait 0|1>`: internal, see `inject_via_child`.
fn inject_child(args: &[String]) -> Result<(), String> {
    let pid: u32 = args.get(1).and_then(|p| p.parse().ok()).ok_or("__inject: bad pid")?;
    let data = args.get(2).ok_or("__inject: missing data")?;
    let dll = std::env::var_os("GLASLEISTE_DLL").map(PathBuf::from).ok_or("__inject: GLASLEISTE_DLL not set")?;
    // The DLL signals `ready-<starter pid>-<target pid>`: the starter pid is the first field of `data`.
    let starter: u32 = data.split(';').next().and_then(|p| p.trim().parse().ok()).ok_or("__inject: bad data")?;
    let wait_ready = args.get(3).is_some_and(|w| w == "1");
    // Hosts may be AppContainers (SearchHost): they cannot open the starter, so hand them a handle.
    let data = if wait_ready { data.clone() } else { with_starter_handle(data, starter, pid)? };
    inject(load_init()?, pid, &dll, &data, starter, wait_ready)
}

/// Duplicates a SYNCHRONIZE handle of the starter into `target` and writes its value into field 3 of `data`.
fn with_starter_handle(data: &str, starter: u32, target: u32) -> Result<String, String> {
    let mut f: Vec<&str> = data.splitn(4, ';').collect();
    if f.len() != 4 {
        return Err("__inject: bad data".into());
    }
    let mut out = HANDLE::default();
    // SAFETY: both handles are closed before returning; `out` is a handle value valid in `target`
    // (the DLL owns and closes it); a failed call leaves it unused.
    let r = unsafe {
        let src = OpenProcess(PROCESS_SYNCHRONIZE, false, starter).map_err(|e| format!("open starter: {e}"))?;
        let dst = OpenProcess(PROCESS_DUP_HANDLE, false, target).inspect_err(|_| _ = CloseHandle(src)).map_err(|e| format!("open target: {e}"))?;
        let r = DuplicateHandle(GetCurrentProcess(), src, dst, &mut out, PROCESS_SYNCHRONIZE.0, false, DUPLICATE_HANDLE_OPTIONS(0));
        let _ = CloseHandle(src);
        let _ = CloseHandle(dst);
        r
    };
    r.map_err(|e| format!("duplicate handle: {e}"))?;
    let h = (out.0 as usize).to_string();
    f[2] = &h;
    Ok(f.join(";"))
}

/// All process ids. Much cheaper than a Toolhelp snapshot, which is why `watch_processes` polls with it.
fn all_pids() -> Vec<u32> {
    let mut buf = vec![0u32; 4096];
    let mut bytes = 0;
    // SAFETY: the size in bytes matches the buffer; `bytes` outlives the call.
    let ok = unsafe { K32EnumProcesses(buf.as_mut_ptr(), (buf.len() * 4) as u32, &mut bytes) }.as_bool();
    buf.truncate(if ok { bytes as usize / 4 } else { 0 });
    buf
}

fn load_init() -> Result<InitXamlDiag, String> {
    // SAFETY: loading a system DLL by name from System32 only; the library stays loaded on purpose
    // (it hosts the diagnostics endpoint for as long as we run).
    unsafe {
        let wux = LoadLibraryExW(w!("Windows.UI.Xaml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).map_err(|e| e.to_string())?;
        let f = GetProcAddress(wux, s!("InitializeXamlDiagnosticsEx")).ok_or("InitializeXamlDiagnosticsEx not found")?;
        // SAFETY (transmute): the exported function has exactly this signature (xamlOM.idl).
        Ok(std::mem::transmute::<unsafe extern "system" fn() -> isize, InitXamlDiag>(f))
    }
}

/// File name of the process image; None if the process is gone or protected.
fn exe_name(pid: u32) -> Option<String> {
    // SAFETY: query-only process handle, closed before returning; buffer length passed correctly.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        let path = ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))?;
        path.rsplit('\\').next().map(str::to_string)
    }
}

fn is_explorer(pid: u32) -> bool {
    exe_name(pid).is_some_and(|n| n.eq_ignore_ascii_case("explorer.exe"))
}

/// Bounded retry (2 min), only used while Explorer is not up yet. `not_pid` = the one that just died.
fn wait_for_explorer(not_pid: u32) -> Result<u32, String> {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        // SAFETY: FindWindowW with a static class name; GetWindowThreadProcessId with a valid out pointer.
        let pid = unsafe {
            FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).ok().map(|hwnd| {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                pid
            })
        };
        if let Some(pid) = pid.filter(|&p| p != 0 && p != not_pid && is_explorer(p)) {
            return Ok(pid);
        }
        if Instant::now() > deadline {
            return Err("no Explorer taskbar window found within 120 s".into());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// `wait_ready` (Explorer only): retry 60 x 500 ms and wait for the DLL's ready event. Other hosts:
/// one try, fire-and-forget (the caller polls).
fn inject(init: InitXamlDiag, pid: u32, dll: &Path, data: &str, me: u32, wait_ready: bool) -> Result<(), String> {
    // SAFETY: plain event creation; closed at the end of this function.
    let ready = unsafe { CreateEventW(None, true, false, &HSTRING::from(format!("Local\\glasleiste-ready-{me}-{pid}"))) }
        .map_err(|e| e.to_string())?;
    let dll_w: Vec<u16> = dll.as_os_str().encode_wide().chain(Some(0)).collect();
    let data = HSTRING::from(data);
    let mut last = Error::empty();
    let tries = if wait_ready { 60 } else { 1 };
    for _ in 0..tries {
        let name = HSTRING::from(format!("VisualDiagConnection{}", CONN.fetch_add(1, SeqCst) + 1));
        let (dll_w, data) = (dll_w.clone(), data.clone());
        // InitializeXamlDiagnosticsEx works once per thread: use a fresh thread per attempt.
        let hr = std::thread::spawn(move || {
            // SAFETY: all pointers are NUL-terminated and live until the call returns; a null
            // second argument selects the default diagnostics DLL (same as TranslucentTB).
            unsafe { init(PCWSTR(name.as_ptr()), pid, PCWSTR::null(), PCWSTR(dll_w.as_ptr()), CLSID_TAP, PCWSTR(data.as_ptr())) }
        })
        .join()
        .map_err(|_| "injection thread panicked".to_string())?;
        if hr.is_ok() {
            // SAFETY: `ready` is the event created above.
            let got = if wait_ready { unsafe { WaitForSingleObject(ready, 35_000) } } else { WAIT_OBJECT_0 };
            if got != WAIT_OBJECT_0 {
                eprintln!("glasleiste: no ready signal from the TAP in 35 s (see %LOCALAPPDATA%\\glasleiste\\tap.log)");
            }
            // SAFETY: closing our own handle.
            let _ = unsafe { CloseHandle(ready) };
            return Ok(());
        }
        last = Error::from(hr);
        std::thread::sleep(Duration::from_millis(500));
    }
    // SAFETY: closing our own handle.
    let _ = unsafe { CloseHandle(ready) };
    Err(format!("InitializeXamlDiagnosticsEx failed {tries}x: {last}"))
}

/// Sleeps (no polling) until the process ends.
fn wait_exit(pid: u32) {
    // SAFETY: SYNCHRONIZE-only handle, closed after the wait.
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(h, INFINITE);
            let _ = CloseHandle(h);
        }
    }
}
