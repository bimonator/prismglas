//! Prismglas-Setup.exe: one file that installs, updates and (`/uninstall`) removes everything for the current user.
//! The programs go to Program Files (one admin prompt): parts of them run elevated later, so no other program may be able to swap them.
//! Everything per user happens without admin rights; `/files` and `/remove-files` are the elevated halves. Fan driver, fan service and lighting come along (`bundle.rs`); `/drivers` (elevated, from the app) sets up the fans again.
//! A normal start shows the window in `wizard.rs`.
//! `/quiet` skips the questions; with `/open` (update from the app) the window opens again and errors are shown.
#![windows_subsystem = "windows"]

mod bundle;
mod wizard;

use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS};
use windows::Win32::Storage::FileSystem::{GetFileAttributesW, MoveFileExW, FILE_ATTRIBUTE_REPARSE_POINT, INVALID_FILE_ATTRIBUTES, MOVEFILE_DELAY_UNTIL_REBOOT};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::ProcessStatus::K32EnumProcesses;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_DWORD, REG_SZ, RRF_RT_ANY, RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, INFINITE, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE};
use windows::Win32::UI::Shell::{
    FOLDERID_LocalAppData, FOLDERID_ProgramFiles, FOLDERID_Programs, FOLDERID_RoamingAppData, IShellLinkW, SHGetKnownFolderPath, ShellExecuteExW, ShellLink, KF_FLAG_DEFAULT,
    SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, MessageBoxW, IDOK, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_OKCANCEL, MB_SETFOREGROUND,
    SW_HIDE,
};

use bundle::{own_folder, target};

include!(concat!(env!("OUT_DIR"), "/files.rs"));

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const ENTRY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Prismglas");
/// Where the programs are. Written by the elevated half and only believed from here: the elevated removal empties that folder.
const PLACE: PCWSTR = w!("Software\\Prismglas");
const DLL: &str = "glasleiste_tap.dll";
const SETUP: &str = "Prismglas-Setup.exe";
/// Payload folder of the battery widget.
const BATTERY: &str = "WirelessBattery\\";
/// Exit code of `/files`: done, and these bits say what else. Windows still holds the old DLL.
const DLL_IN_USE: u8 = 2;
const REBOOT: u8 = 4;
const DRIVER_FAILED: u8 = 8;
const SERVICE_FAILED: u8 = 16;
const LIGHT_FAILED: u8 = 32;
const DONE: u8 = DLL_IN_USE | REBOOT | DRIVER_FAILED | SERVICE_FAILED | LIGHT_FAILED;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

type Res<T> = Result<T, String>;

#[derive(Clone)]
struct Dirs {
    /// Programs, only writable for administrators. Not the folder of the fan service: that one deletes its own when it goes.
    bin: PathBuf,
    /// Where the programs were until 0.4.1 (writable for every program of the user).
    old_bin: PathBuf,
    /// Battery widget (payload folder `WirelessBattery`), also where its own installer puts it.
    battery: PathBuf,
    /// Settings, logs, lighting engine: removed on uninstall.
    data: [PathBuf; 4],
    shortcut: PathBuf,
}

fn known(id: &windows::core::GUID) -> Res<PathBuf> {
    // SAFETY: the returned string is NUL-terminated and freed exactly once after the copy.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(|e| e.to_string())?;
        let s = p.to_string();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from).map_err(|e| e.to_string())
    }
}

fn program_files() -> Res<PathBuf> {
    known(&FOLDERID_ProgramFiles)
}

/// The folder of the installation, None before 0.9.
fn installed_dir() -> Option<PathBuf> {
    let mut b = [0u16; 1024];
    let mut len = std::mem::size_of_val(&b) as u32;
    // SAFETY: buffer and its size in bytes belong together; on success it holds a NUL-terminated string.
    unsafe { (RegGetValueW(HKEY_LOCAL_MACHINE, PLACE, w!("InstallDir"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr().cast()), Some(&mut len)) == ERROR_SUCCESS).then(|| PCWSTR(b.as_ptr()).to_string().ok())? }.map(PathBuf::from)
}

fn dirs() -> Res<Dirs> {
    let get = known;
    let (local, roaming) = (get(&FOLDERID_LocalAppData)?, get(&FOLDERID_RoamingAppData)?);
    Ok(Dirs {
        bin: match installed_dir() {
            Some(p) => p,
            None => own_folder(&program_files()?),
        },
        old_bin: local.join("glasleiste").join("bin"),
        battery: local.join("Programs").join("WirelessBattery"),
        data: [local.join("glasleiste"), local.join("prismglas"), roaming.join("glasleiste"), roaming.join("prismglas")],
        shortcut: get(&FOLDERID_Programs)?.join("Prismglas.lnk"),
    })
}

/// The language of the app, before the first start that of Windows.
fn de() -> bool {
    static DE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DE.get_or_init(|| {
        if cfg!(debug_assertions) && std::env::var_os("PRISMGLAS_PREVIEW").is_some_and(|v| v == "de") {
            return true;
        }
        let app = known(&FOLDERID_RoamingAppData).ok().and_then(|d| std::fs::read_to_string(d.join("prismglas").join("app.txt")).ok());
        // SAFETY: no arguments. The low ten bits are the language, 7 = German.
        app.and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix("lang=").map(|l| l == "de"))).unwrap_or_else(|| unsafe { GetUserDefaultUILanguage() } & 0x3FF == 7)
    })
}

fn tr(d: &'static str, e: &'static str) -> &'static str {
    if de() { d } else { e }
}

fn main() -> ExitCode {
    // Windows parts loaded later must not come from the download folder: this may run elevated.
    // SAFETY: process-wide setting before anything else is loaded.
    let _ = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x.eq_ignore_ascii_case(a));
    let (quiet, open) = (has("/quiet"), has("/open"));
    // Nobody may change, rename or delete this file while it runs: Windows asks for this one, and it copies itself. 1 = others may only read.
    // Not for the removal: that runs from the program folder and renames itself.
    let _held = (!has("/uninstall") && !has("/remove-files")).then(|| std::env::current_exe().and_then(|me| std::fs::OpenOptions::new().read(true).share_mode(1).open(me)));
    // SAFETY: process-wide setting before the first window; sharp text on scaled displays.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE) };
    // SAFETY: first COM use of this thread, stays initialised until the process ends.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let r = dirs().and_then(|mut d| {
        if has("/files") {
            if let Some(to) = args.iter().skip_while(|a| !a.eq_ignore_ascii_case("/files")).find(|a| !a.starts_with('/')) {
                d.bin = to.into();
            }
            return write_files(&d);
        }
        if has("/drivers") {
            // Only the installed copy: it stands where nobody else can write.
            let ok = bundle::fans(&d.bin) & (DRIVER_FAILED | SERVICE_FAILED) == 0;
            return Ok(u8::from(!ok));
        }
        if has("/remove-files") {
            return remove_files(&d).map(|()| 0);
        }
        if has("/uninstall") { uninstall(&d, quiet) } else { install(&d, quiet, open) }.map(|()| 0)
    });
    match r {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            if (!quiet || open) && !e.is_empty() {
                say(&format!("{}\n\n{e}", tr("Das hat nicht geklappt:", "That did not work:")), MB_OK | MB_ICONERROR);
            }
            ExitCode::FAILURE
        }
    }
}

fn say(text: &str, style: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE) -> bool {
    // SAFETY: both strings live for the whole call.
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Prismglas"), style | MB_SETFOREGROUND) == IDOK }
}

fn install(d: &Dirs, quiet: bool, open: bool) -> Res<()> {
    if !quiet {
        return wizard::run(d.clone(), d.old_bin.is_dir() || d.bin.join("prismglas.exe").is_file());
    }
    let flags = perform(d, if open { "/files" } else { "/files /quiet" })?;
    if open {
        let _ = Command::new(d.bin.join("prismglas.exe")).spawn();
        if flags & !DLL_IN_USE != 0 {
            say(&wizard::notes(flags), MB_OK | MB_ICONINFORMATION);
        }
    }
    Ok(())
}

/// Everything after the questions. The bits of `/files`.
fn perform(d: &Dirs, files: &str) -> Res<u8> {
    let moving = d.old_bin.is_dir();
    stop_programs(d);
    let done = replace(d, files, moving);
    if done.is_err() {
        // The version from before goes on.
        let _ = start(d, if moving && d.old_bin.is_dir() { &d.old_bin } else { &d.bin });
        return done;
    }
    start(d, &d.bin)?;
    done
}

fn replace(d: &Dirs, files: &str, moving: bool) -> Res<u8> {
    let flags = match elevated(&format!("{files} \"{}\"", d.bin.display())) {
        Some(f) if f & !DONE == 0 => f,
        None => return Err(tr("Ohne Administratorrechte kann Prismglas nicht installiert werden.", "Prismglas cannot be installed without administrator rights.").into()),
        Some(_) => return Err(tr("Die Dateien konnten nicht geschrieben werden.", "The files could not be written.").into()),
    };
    for (name, bytes) in FILES {
        if let Some(rest) = name.strip_prefix(BATTERY) {
            let to = d.battery.join(rest);
            put(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))?;
        }
    }
    register(d, &d.bin.join(SETUP))?;
    if moving || flags & DLL_IN_USE != 0 {
        restart_shell();
    }
    if moving {
        remove_tree(&d.old_bin);
    }
    if flags & LIGHT_FAILED == 0 {
        remove_tree(&d.data[1].join("openrgb")); // downloaded by the app until 0.8
    }
    Ok(flags)
}

/// The elevated half of the installation.
fn write_files(d: &Dirs) -> Res<u8> {
    // Before 0.9 nothing came along, so an update brings it too. Later only what is still there gets renewed: the user may have removed the fan part.
    // SAFETY: no data requested, only whether the value exists.
    let first = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, PLACE, w!("Version"), RRF_RT_ANY, None, None, None) } != ERROR_SUCCESS;
    let d = &Dirs { bin: bundle::prepare(d)?, ..d.clone() };
    // Right away: after a failure the next try finds its folder again.
    set_sz(HKEY_LOCAL_MACHINE, PLACE, w!("InstallDir"), &d.bin.display().to_string())?;
    let mut flags = 0;
    for (name, bytes) in FILES.iter().filter(|f| !f.0.starts_with(BATTERY) && ![bundle::OPENRGB, bundle::PAWNIO].contains(&f.0)) {
        let to = d.bin.join(name);
        if put(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))? && *name == DLL {
            flags |= DLL_IN_USE;
        }
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let setup = d.bin.join(SETUP);
    if me != setup {
        std::fs::copy(&me, &setup).map_err(|e| format!("{}: {e}", setup.display()))?;
    }
    flags |= bundle::lighting(&d.bin);
    if first || fan_service() {
        flags |= bundle::fans(&d.bin);
    }
    set_sz(HKEY_LOCAL_MACHINE, PLACE, w!("Version"), env!("CARGO_PKG_VERSION"))?;
    Ok(flags)
}

/// Runs this program again with administrator rights and waits. Its exit code, None if the prompt was declined.
fn elevated(args: &str) -> Option<u8> {
    let me = std::env::current_exe().ok()?;
    let (file, args) = (HSTRING::from(me.as_os_str()), HSTRING::from(args));
    let mut i = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    let mut code = 1u32;
    // SAFETY: all strings outlive the call; the returned process handle is closed once.
    unsafe {
        ShellExecuteExW(&mut i).ok()?;
        if i.hProcess.is_invalid() {
            return None;
        }
        WaitForSingleObject(i.hProcess, INFINITE);
        let _ = GetExitCodeProcess(i.hProcess, &mut code);
        let _ = CloseHandle(i.hProcess);
    }
    u8::try_from(code).ok()
}

/// Write one file. A file in use (the DLL inside Explorer) can be renamed but not overwritten: move it aside.
/// True if that was necessary.
fn put(to: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    for i in 0..20 {
        let _ = std::fs::remove_file(to.with_extension(format!("old{i}"))); // left by earlier updates
    }
    if std::fs::read(to).is_ok_and(|old| old == bytes) {
        return Ok(false);
    }
    std::fs::create_dir_all(to.parent().unwrap_or(Path::new(".")))?;
    if std::fs::write(to, bytes).is_ok() {
        return Ok(false);
    }
    let aside = (0..20).map(|i| to.with_extension(format!("old{i}"))).find(|p| !p.exists()).ok_or(std::io::ErrorKind::AlreadyExists)?;
    std::fs::rename(to, &aside)?;
    if let Err(e) = std::fs::write(to, bytes) {
        let _ = std::fs::remove_file(to);
        std::fs::rename(&aside, to)?;
        return Err(e);
    }
    Ok(true)
}

fn register(d: &Dirs, setup: &Path) -> Res<()> {
    set_sz(HKEY_CURRENT_USER, RUN, w!("glasleiste"), &format!("conhost.exe --headless \"{}\" run", d.bin.join("glasleiste.exe").display()))?;
    set_sz(HKEY_CURRENT_USER, RUN, w!("WirelessBattery"), &format!("\"{}\"", d.battery.join("WirelessBattery.exe").display()))?;
    set_sz(HKEY_CURRENT_USER, ENTRY, w!("DisplayName"), "Prismglas")?;
    set_sz(HKEY_CURRENT_USER, ENTRY, w!("DisplayVersion"), env!("CARGO_PKG_VERSION"))?;
    set_sz(HKEY_CURRENT_USER, ENTRY, w!("Publisher"), "bimonator")?;
    set_sz(HKEY_CURRENT_USER, ENTRY, w!("DisplayIcon"), &d.bin.join("prismglas.exe").display().to_string())?;
    set_sz(HKEY_CURRENT_USER, ENTRY, w!("InstallLocation"), &d.bin.display().to_string())?;
    set_sz(HKEY_CURRENT_USER, ENTRY, w!("UninstallString"), &format!("\"{}\" /uninstall", setup.display()))?;
    for (k, v) in [(w!("NoModify"), 1u32), (w!("NoRepair"), 1), (w!("EstimatedSize"), (size(&d.bin) / 1024) as u32)] {
        // SAFETY: the pointer is to a 4-byte value that outlives the call.
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, ENTRY, k, REG_DWORD.0, Some((&raw const v).cast()), 4) }.ok().map_err(|e| e.to_string())?;
    }
    // SAFETY: COM is initialised on this thread; all strings outlive their calls.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        link.SetPath(&HSTRING::from(d.bin.join("prismglas.exe").as_os_str())).map_err(|e| e.to_string())?;
        link.cast::<IPersistFile>().and_then(|f| f.Save(&HSTRING::from(d.shortcut.as_os_str()), true)).map_err(|e| e.to_string())
    }
}

fn size(p: &Path) -> u64 {
    std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.metadata().map_or(0, |m| if m.is_dir() { size(&e.path()) } else { m.len() })).sum()
}

fn set_sz(root: HKEY, key: PCWSTR, name: PCWSTR, value: &str) -> Res<()> {
    let v = HSTRING::from(value);
    // SAFETY: HSTRING is NUL-terminated; the size includes the terminator.
    unsafe { RegSetKeyValueW(root, key, name, REG_SZ.0, Some(v.as_ptr().cast()), (v.len() as u32 + 1) * 2) }.ok().map_err(|e| e.to_string())
}

fn start(d: &Dirs, bin: &Path) -> Res<()> {
    let starter = bin.join("glasleiste.exe");
    // Not through `conhost --headless` as at logon: that ends at once without the standard handles a window program lacks.
    Command::new(&starter).arg("run").creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("{}: {e}", starter.display()))?;
    // The widget is an extra: without it the glass still works.
    let _ = Command::new(d.battery.join("WirelessBattery.exe")).spawn();
    Ok(())
}

/// Every running program whose file lies in one of our folders (never others with the same name).
fn stop_programs(d: &Dirs) {
    let me = std::process::id();
    let stopped = kill(|pid, path| pid != me && [&d.bin, &d.old_bin, &d.battery, &d.data[1]].iter().any(|dir| inside(path, dir)));
    if stopped {
        // The DLL notices that the starter is gone and gives Windows its original look back.
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn inside(path: &Path, dir: &Path) -> bool {
    let low = |p: &Path| p.to_string_lossy().to_lowercase();
    low(path).starts_with(&(low(dir) + "\\"))
}

fn kill(pick: impl Fn(u32, &Path) -> bool) -> bool {
    let mut pids = vec![0u32; 8192];
    let mut bytes = 0;
    // SAFETY: the size in bytes matches the buffer.
    if !unsafe { K32EnumProcesses(pids.as_mut_ptr(), (pids.len() * 4) as u32, &mut bytes) }.as_bool() {
        return false;
    }
    let mut any = false;
    for &pid in &pids[..bytes as usize / 4] {
        // SAFETY: the handle is closed at the end of the block; the buffer length is passed correctly.
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) else { continue };
            let (mut buf, mut len) = ([0u16; 1024], 1024u32);
            if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok()
                && pick(pid, Path::new(&String::from_utf16_lossy(&buf[..len as usize])))
                && TerminateProcess(h, 0).is_ok()
            {
                WaitForSingleObject(h, 5000);
                any = true;
            }
            let _ = CloseHandle(h);
        }
    }
    any
}

fn shell_pid() -> u32 {
    let mut pid = 0;
    // SAFETY: plain queries; `pid` outlives the call.
    unsafe {
        if let Ok(h) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            GetWindowThreadProcessId(h, Some(&mut pid));
        }
    }
    pid
}

/// Explorer and the Start menu, search and Settings processes hold the old DLL. Windows starts them again by itself.
fn restart_shell() {
    let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
    const HOSTS: [&str; 4] = ["explorer.exe", "StartMenuExperienceHost.exe", "SearchHost.exe", "SystemSettings.exe"];
    kill(|_, p| inside(p, &windows) && HOSTS.iter().any(|n| p.file_name().is_some_and(|f| f.eq_ignore_ascii_case(n))));
    let t = Instant::now();
    while shell_pid() == 0 {
        if t.elapsed() > Duration::from_secs(8) {
            let _ = Command::new(windows.join("explorer.exe")).spawn();
            std::thread::sleep(Duration::from_secs(3));
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn uninstall(d: &Dirs, quiet: bool) -> Res<()> {
    let ask = tr(
        "Prismglas entfernen?\n\nWindows sieht danach aus wie vorher. Die Taskleiste verschwindet kurz, offene Ordnerfenster werden geschlossen und deine Prismglas-Einstellungen gelöscht.",
        "Remove Prismglas?\n\nWindows will look as before. The taskbar disappears for a moment, open folder windows are closed and your Prismglas settings are deleted.",
    );
    if !quiet && !say(ask, MB_OKCANCEL | MB_ICONQUESTION) {
        return Ok(());
    }
    stop_programs(d);
    restart_shell(); // lets go of the DLL
    if elevated(if quiet { "/remove-files /quiet" } else { "/remove-files" }) != Some(0) {
        let _ = start(d, &d.bin);
        return Err(tr("Zum Entfernen braucht es einmal Administratorrechte. Prismglas ist noch installiert.", "Removing needs administrator rights once. Prismglas is still installed.").into());
    }
    for name in [w!("glasleiste"), w!("WirelessBattery")] {
        // SAFETY: static strings; a missing value only returns an error.
        let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, name) };
    }
    let _ = std::fs::remove_file(&d.shortcut);
    let left: Vec<String> = d.data.iter().chain([&d.battery]).filter(|p| !remove_tree(p)).map(|p| p.display().to_string()).collect();
    // SAFETY: static string; a missing key only returns an error.
    let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, ENTRY) };
    if !left.is_empty() {
        return Err(format!("{}\n{}", tr("Diese Ordner sind noch in Benutzung, du kannst sie später löschen:", "These folders are still in use, you can delete them later:"), left.join("\n")));
    }
    if !quiet {
        say(tr("Prismglas ist entfernt.", "Prismglas is removed."), MB_OK | MB_ICONINFORMATION);
    }
    Ok(())
}

/// Deletes one of our folders. Not through a link: that would empty whatever it points to.
fn remove_tree(p: &Path) -> bool {
    // SAFETY: the string outlives the call.
    let a = unsafe { GetFileAttributesW(&HSTRING::from(p.as_os_str())) };
    if a == INVALID_FILE_ATTRIBUTES {
        return true;
    }
    if a & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return false;
    }
    (0..10).any(|_| {
        let gone = std::fs::remove_dir_all(p).is_ok() || !p.exists();
        if !gone {
            std::thread::sleep(Duration::from_millis(500));
        }
        gone
    })
}

fn fan_service() -> bool {
    let key = w!("SYSTEM\\CurrentControlSet\\Services\\PrismglasFan");
    // SAFETY: no data requested, only whether the value exists.
    unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key, w!("ImagePath"), RRF_RT_ANY, None, None, None) == ERROR_SUCCESS }
}

/// The elevated half of the removal: first the fan service (it gives the fans back to the BIOS), then the programs.
fn remove_files(d: &Dirs) -> Res<()> {
    if !bundle::removable(&d.bin) {
        return Err(format!("{}\n{}", tr("Dieser Ordner gehört nicht mehr Prismglas und bleibt unberührt:", "This folder no longer belongs to Prismglas and is left alone:"), d.bin.display()));
    }
    if fan_service() {
        let exe = d.bin.join("prismglas-fansvc.exe");
        let ok = Command::new(&exe).arg("uninstall").creation_flags(CREATE_NO_WINDOW).status().is_ok_and(|s| s.success());
        if !ok {
            return Err(tr("Die Lüftersteuerung ließ sich nicht entfernen.", "The fan control could not be removed.").into());
        }
    }
    clear(&d.bin);
    // SAFETY: static strings; what is missing only returns an error. While the folder is still there (until Windows restarts), it stays known.
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_LOCAL_MACHINE, PLACE, w!("Version"));
        if !d.bin.exists() {
            let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, PLACE);
        }
    }
    Ok(())
}

/// Empties and deletes the program folder. What still runs (this program) gets a new name and goes at the next start of Windows;
/// the new name keeps a fresh installation before that safe.
fn clear(dir: &Path) {
    let later = |p: &Path| {
        // SAFETY: the string outlives the call; no target means delete.
        let _ = unsafe { MoveFileExW(&HSTRING::from(p.as_os_str()), PCWSTR::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
    };
    for (i, e) in std::fs::read_dir(dir).into_iter().flatten().flatten().enumerate() {
        let p = e.path();
        if p.is_dir() {
            remove_tree(&p);
        } else if std::fs::remove_file(&p).is_err() {
            let gone = dir.join(format!("removed-{}-{i}", std::process::id()));
            if std::fs::rename(&p, &gone).is_ok() {
                later(&gone);
            }
        }
    }
    if std::fs::remove_dir(dir).is_err() {
        later(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_folders() {
        let d = Path::new("C:\\Users\\a\\AppData\\Local\\glasleiste\\bin");
        assert!(inside(Path::new("c:\\users\\A\\appdata\\local\\Glasleiste\\bin\\x.exe"), d));
        assert!(!inside(Path::new("C:\\Users\\a\\AppData\\Local\\glasleiste\\bin2\\x.exe"), d));
    }

    #[test]
    fn replaces_a_file_in_use() {
        let dir = std::env::temp_dir().join(format!("prismglas-setup-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("w.exe");
        // A running program is locked exactly like a loaded DLL.
        std::fs::copy("C:\\Windows\\System32\\waitfor.exe", &exe).unwrap();
        let mut own = Command::new(&exe).args(["/t", "5", "PrismglasNever"]).spawn().unwrap();
        assert!(put(&exe, b"new").unwrap());
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert!(!put(&exe, b"new").unwrap());
        let _ = own.kill();
        let _ = own.wait();
        assert!(remove_tree(&dir));
    }

    #[test]
    fn clears_the_folder_around_a_running_program() {
        let dir = std::env::temp_dir().join(format!("prismglas-clear-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let exe = dir.join("w.exe");
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::copy("C:\\Windows\\System32\\waitfor.exe", &exe).unwrap();
        let mut own = Command::new(&exe).args(["/t", "5", "PrismglasNever2"]).spawn().unwrap();
        clear(&dir);
        let left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(left.len() == 1 && left[0].starts_with("removed-"), "{left:?}");
        let _ = own.kill();
        let _ = own.wait();
        assert!(remove_tree(&dir));
    }
}
