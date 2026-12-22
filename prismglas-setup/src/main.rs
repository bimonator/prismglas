//! Prismglas-Setup.exe: one file that installs, updates and (`/uninstall`) removes everything for the current user.
//! The programs go to Program Files (one admin prompt): parts of them run elevated later, so no other program may be able to swap them.
//! Everything per user happens without admin rights; `/files` and `/remove-files` are the elevated halves. The fan service is set up later from the app, OpenRGB is downloaded by the app on first use.
//! `/quiet` skips the questions; with `/open` (update from the app) the window opens again and errors are shown.
#![windows_subsystem = "windows"]

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS};
use windows::Win32::Storage::FileSystem::{GetFileAttributesW, MoveFileExW, FILE_ATTRIBUTE_REPARSE_POINT, INVALID_FILE_ATTRIBUTES, MOVEFILE_DELAY_UNTIL_REBOOT};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::ProcessStatus::K32EnumProcesses;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_DWORD, REG_SZ, RRF_RT_ANY,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, INFINITE, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Shell::{
    FOLDERID_LocalAppData, FOLDERID_ProgramFiles, FOLDERID_Programs, FOLDERID_RoamingAppData, IShellLinkW, SHGetKnownFolderPath, ShellExecuteExW, ShellLink, KF_FLAG_DEFAULT,
    SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, MessageBoxW, IDOK, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_OKCANCEL, MB_SETFOREGROUND,
    SW_HIDE,
};

include!(concat!(env!("OUT_DIR"), "/files.rs"));

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const ENTRY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Prismglas");
const DLL: &str = "glasleiste_tap.dll";
const SETUP: &str = "Prismglas-Setup.exe";
/// Payload folder of the battery widget.
const BATTERY: &str = "WirelessBattery\\";
/// Exit code of `/files`: done, but Windows still holds the old DLL.
const DLL_IN_USE: u8 = 2;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

type Res<T> = Result<T, String>;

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

fn dirs() -> Res<Dirs> {
    let get = |id| -> Res<PathBuf> {
        // SAFETY: the returned string is NUL-terminated and freed exactly once after the copy.
        unsafe {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(|e| e.to_string())?;
            let s = p.to_string();
            CoTaskMemFree(Some(p.0 as *const _));
            s.map(PathBuf::from).map_err(|e| e.to_string())
        }
    };
    let (local, roaming) = (get(&FOLDERID_LocalAppData)?, get(&FOLDERID_RoamingAppData)?);
    Ok(Dirs {
        bin: get(&FOLDERID_ProgramFiles)?.join("Prismglas App"),
        old_bin: local.join("glasleiste").join("bin"),
        battery: local.join("Programs").join("WirelessBattery"),
        data: [local.join("glasleiste"), local.join("prismglas"), roaming.join("glasleiste"), roaming.join("prismglas")],
        shortcut: get(&FOLDERID_Programs)?.join("Prismglas.lnk"),
    })
}

/// English unless the app is set to German.
fn de() -> bool {
    dirs().is_ok_and(|d| std::fs::read_to_string(d.data[3].join("app.txt")).is_ok_and(|t| t.lines().any(|l| l.trim() == "lang=de")))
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
    // SAFETY: process-wide setting before the first window; sharp text on scaled displays.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // SAFETY: first COM use of this thread, stays initialised until the process ends.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let r = dirs().and_then(|d| {
        if has("/files") {
            return write_files(&d).map(|dll_in_use| if dll_in_use { DLL_IN_USE } else { 0 });
        }
        if has("/remove-files") {
            return remove_files(&d).map(|()| 0);
        }
        if has("/uninstall") { uninstall(&d, quiet) } else { install(&d, quiet, open) }.map(|()| 0)
    });
    match r {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            if !quiet || open {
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
    let moving = d.old_bin.is_dir();
    let update = moving || d.bin.join("prismglas.exe").is_file();
    let ask = if update {
        tr(
            "Prismglas aktualisieren?\n\nDie Taskleiste verschwindet kurz und offene Ordnerfenster werden geschlossen. Deine Einstellungen bleiben.",
            "Update Prismglas?\n\nThe taskbar disappears for a moment and open folder windows are closed. Your settings stay.",
        )
    } else {
        tr(
            "Prismglas installieren?\n\nEs startet danach mit Windows. Windows fragt gleich einmal nach Administratorrechten. Entfernen kannst du es jederzeit unter Einstellungen > Apps.",
            "Install Prismglas?\n\nIt will start with Windows. Windows will ask for administrator rights once. You can remove it any time in Settings > Apps.",
        )
    };
    if !quiet && !say(ask, MB_OKCANCEL | MB_ICONQUESTION) {
        return Ok(());
    }
    stop_programs(d);
    let done = replace(d, quiet, open, moving);
    if done.is_err() {
        // The version from before goes on.
        let _ = start(d, if moving && d.old_bin.is_dir() { &d.old_bin } else { &d.bin });
        return done;
    }
    start(d, &d.bin)?;
    if !quiet || open {
        let _ = Command::new(d.bin.join("prismglas.exe")).spawn();
    }
    Ok(())
}

fn replace(d: &Dirs, quiet: bool, open: bool, moving: bool) -> Res<()> {
    let code = elevated(if quiet && !open { "/files /quiet" } else { "/files" });
    match code {
        Some(0 | DLL_IN_USE) => {}
        None => return Err(tr("Ohne Administratorrechte kann Prismglas nicht installiert werden.", "Prismglas cannot be installed without administrator rights.").into()),
        Some(_) => return Err(tr("Die Dateien konnten nicht geschrieben werden.", "The files could not be written.").into()),
    }
    for (name, bytes) in FILES {
        if let Some(rest) = name.strip_prefix(BATTERY) {
            let to = d.battery.join(rest);
            put(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))?;
        }
    }
    register(d, &d.bin.join(SETUP))?;
    if moving || code == Some(DLL_IN_USE) {
        restart_shell();
    }
    if moving {
        remove_tree(&d.old_bin);
    }
    Ok(())
}

/// The elevated half of the installation. True if the DLL was in use.
fn write_files(d: &Dirs) -> Res<bool> {
    let mut dll_in_use = false;
    for (name, bytes) in FILES.iter().filter(|f| !f.0.starts_with(BATTERY)) {
        let to = d.bin.join(name);
        let replaced = put(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))?;
        dll_in_use |= replaced && *name == DLL;
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let setup = d.bin.join(SETUP);
    if me != setup {
        std::fs::copy(&me, &setup).map_err(|e| format!("{}: {e}", setup.display()))?;
    }
    Ok(dll_in_use)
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
    set_sz(RUN, w!("glasleiste"), &format!("conhost.exe --headless \"{}\" run", d.bin.join("glasleiste.exe").display()))?;
    set_sz(RUN, w!("WirelessBattery"), &format!("\"{}\"", d.battery.join("WirelessBattery.exe").display()))?;
    set_sz(ENTRY, w!("DisplayName"), "Prismglas")?;
    set_sz(ENTRY, w!("DisplayVersion"), env!("CARGO_PKG_VERSION"))?;
    set_sz(ENTRY, w!("Publisher"), "bimonator")?;
    set_sz(ENTRY, w!("DisplayIcon"), &d.bin.join("prismglas.exe").display().to_string())?;
    set_sz(ENTRY, w!("InstallLocation"), &d.bin.display().to_string())?;
    set_sz(ENTRY, w!("UninstallString"), &format!("\"{}\" /uninstall", setup.display()))?;
    for (k, v) in [(w!("NoModify"), 1u32), (w!("NoRepair"), 1), (w!("EstimatedSize"), FILES.iter().map(|f| f.1.len() as u32).sum::<u32>() / 1024)] {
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

fn set_sz(key: PCWSTR, name: PCWSTR, value: &str) -> Res<()> {
    let v = HSTRING::from(value);
    // SAFETY: HSTRING is NUL-terminated; the size includes the terminator.
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(v.as_ptr().cast()), (v.len() as u32 + 1) * 2) }.ok().map_err(|e| e.to_string())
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

/// The elevated half of the removal: first the fan service (it gives the fans back to the BIOS), then the programs.
fn remove_files(d: &Dirs) -> Res<()> {
    let key = w!("SYSTEM\\CurrentControlSet\\Services\\PrismglasFan");
    // SAFETY: no data requested, only whether the value exists.
    let service = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key, w!("ImagePath"), RRF_RT_ANY, None, None, None) } == ERROR_SUCCESS;
    if service {
        let exe = d.bin.join("prismglas-fansvc.exe");
        let ok = Command::new(&exe).arg("uninstall").creation_flags(CREATE_NO_WINDOW).status().is_ok_and(|s| s.success());
        if !ok {
            return Err(tr("Die Lüftersteuerung ließ sich nicht entfernen.", "The fan control could not be removed.").into());
        }
    }
    clear(&d.bin);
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
