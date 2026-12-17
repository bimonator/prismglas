//! Prismglas-Setup.exe: one file that installs, updates and (`/uninstall`) removes everything for the current user.
//! No admin rights. The fan service is set up later from the app, OpenRGB is downloaded by the app on first use.
//! `/quiet` skips the questions; with `/open` (update from the app) the window opens again and errors are shown.
#![windows_subsystem = "windows"]

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS};
use windows::Win32::Storage::FileSystem::{GetFileAttributesW, FILE_ATTRIBUTE_REPARSE_POINT, INVALID_FILE_ATTRIBUTES};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::ProcessStatus::K32EnumProcesses;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_DWORD, REG_SZ, RRF_RT_ANY,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Shell::{
    FOLDERID_LocalAppData, FOLDERID_Programs, FOLDERID_RoamingAppData, IShellLinkW, SHGetKnownFolderPath, ShellExecuteExW, ShellLink, KF_FLAG_DEFAULT,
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
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

type Res<T> = Result<T, String>;

struct Dirs {
    /// Programs. Same folder as the manual installation so that both replace each other.
    bin: PathBuf,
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
        bin: local.join("glasleiste").join("bin"),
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x.eq_ignore_ascii_case(a));
    let (quiet, open) = (has("/quiet"), has("/open"));
    // SAFETY: process-wide setting before the first window; sharp text on scaled displays.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // SAFETY: first COM use of this thread, stays initialised until the process ends.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let r = dirs().and_then(|d| if has("/uninstall") { uninstall(&d, quiet, has("/from-temp")) } else { install(&d, quiet, open) });
    match r {
        Ok(()) => ExitCode::SUCCESS,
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
    let update = d.bin.join("prismglas.exe").is_file();
    let ask = if update {
        tr(
            "Prismglas aktualisieren?\n\nDie Taskleiste verschwindet kurz und offene Ordnerfenster werden geschlossen. Deine Einstellungen bleiben.",
            "Update Prismglas?\n\nThe taskbar disappears for a moment and open folder windows are closed. Your settings stay.",
        )
    } else {
        tr(
            "Prismglas installieren?\n\nEs startet danach mit Windows. Entfernen kannst du es jederzeit unter Einstellungen > Apps.",
            "Install Prismglas?\n\nIt will start with Windows. You can remove it any time in Settings > Apps.",
        )
    };
    if !quiet && !say(ask, MB_OKCANCEL | MB_ICONQUESTION) {
        return Ok(());
    }
    stop_programs(d);
    let mut dll_in_use = false;
    for (name, bytes) in FILES {
        let to = match name.strip_prefix("WirelessBattery\\") {
            Some(rest) => d.battery.join(rest),
            None => d.bin.join(name),
        };
        let replaced = put(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))?;
        dll_in_use |= replaced && *name == DLL;
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let setup = d.bin.join("Prismglas-Setup.exe");
    if me != setup {
        std::fs::copy(&me, &setup).map_err(|e| format!("{}: {e}", setup.display()))?;
    }
    register(d, &setup)?;
    if dll_in_use {
        restart_shell();
    }
    start(d)?;
    if !quiet || open {
        let _ = Command::new(d.bin.join("prismglas.exe")).spawn();
    }
    Ok(())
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

fn start(d: &Dirs) -> Res<()> {
    let starter = d.bin.join("glasleiste.exe");
    // Not through `conhost --headless` as at logon: that ends at once without the standard handles a window program lacks.
    Command::new(&starter).arg("run").creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("{}: {e}", starter.display()))?;
    // The widget is an extra: without it the glass still works.
    let _ = Command::new(d.battery.join("WirelessBattery.exe")).spawn();
    Ok(())
}

/// Every running program whose file lies in one of our folders (never others with the same name).
fn stop_programs(d: &Dirs) {
    let me = std::process::id();
    let stopped = kill(|pid, path| pid != me && [&d.bin, &d.battery, &d.data[1]].iter().any(|dir| inside(path, dir)));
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

fn uninstall(d: &Dirs, quiet: bool, from_temp: bool) -> Res<()> {
    if !from_temp {
        let ask = tr(
            "Prismglas entfernen?\n\nWindows sieht danach aus wie vorher. Die Taskleiste verschwindet kurz, offene Ordnerfenster werden geschlossen und deine Prismglas-Einstellungen gelöscht.",
            "Remove Prismglas?\n\nWindows will look as before. The taskbar disappears for a moment, open folder windows are closed and your Prismglas settings are deleted.",
        );
        if !quiet && !say(ask, MB_OKCANCEL | MB_ICONQUESTION) {
            return Ok(());
        }
        // A program cannot delete its own file: go on from a copy in the temp folder.
        let copy = std::env::temp_dir().join(format!("Prismglas-Uninstall-{}.exe", std::process::id()));
        std::fs::copy(std::env::current_exe().map_err(|e| e.to_string())?, &copy).map_err(|e| format!("{}: {e}", copy.display()))?;
        let mut c = Command::new(&copy);
        c.args(["/uninstall", "/from-temp"]).args(quiet.then_some("/quiet"));
        return c.spawn().map(|_| ()).map_err(|e| e.to_string());
    }
    remove_fan_service(d)?;
    stop_programs(d);
    for name in [w!("glasleiste"), w!("WirelessBattery")] {
        // SAFETY: static strings; a missing value only returns an error.
        let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, name) };
    }
    let _ = std::fs::remove_file(&d.shortcut);
    restart_shell();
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

/// The service lives in Program Files and puts the fans back to the BIOS when it goes. Needs one admin prompt.
fn remove_fan_service(d: &Dirs) -> Res<()> {
    let key = w!("SYSTEM\\CurrentControlSet\\Services\\PrismglasFan");
    // SAFETY: no data requested, only whether the value exists.
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key, w!("ImagePath"), RRF_RT_ANY, None, None, None) };
    if r != ERROR_SUCCESS {
        return Ok(()); // not installed
    }
    // Our own copy, not the installed one: that could not delete itself.
    let file = HSTRING::from(d.bin.join("prismglas-fansvc.exe").as_os_str());
    let mut i = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: w!("uninstall"),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: all strings outlive the call; the returned process handle is closed once.
    unsafe {
        ShellExecuteExW(&mut i).map_err(|_| tr("Die Lüftersteuerung braucht zum Entfernen einmal Administratorrechte. Es wurde nichts entfernt.", "Removing the fan control needs administrator rights once. Nothing was removed."))?;
        if !i.hProcess.is_invalid() {
            WaitForSingleObject(i.hProcess, 30_000);
            let _ = CloseHandle(i.hProcess);
        }
    }
    Ok(())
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
}
