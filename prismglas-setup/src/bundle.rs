//! The parts of other makers that come along: OpenRGB (lighting) and PawnIO (fan driver), and the fan service on top.
//! All of this runs in the elevated half and only starts files from the program folder, which only administrators can write.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT};
use windows::Win32::Security::{IsWellKnownSid, WinBuiltinAdministratorsSid, WinLocalSystemSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{CreateDirectoryW, GetDriveTypeW};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;

use super::{program_files, put, remove_tree, tr, Dirs, Res, CREATE_NO_WINDOW, DRIVER_FAILED, FILES, LIGHT_FAILED, REBOOT, SERVICE_FAILED};

pub const OPENRGB: &str = "openrgb.zip";
pub const PAWNIO: &str = "PawnIO_setup.exe";
/// Version of the PawnIO in the payload.
const PAWNIO_VERSION: &str = "2.2.0";
/// Last part of every program folder: removing Prismglas empties it, so it must never be a folder with other things in it.
const OWN: &str = "Prismglas App";

fn payload(name: &str) -> Option<&'static [u8]> {
    FILES.iter().find(|f| f.0 == name).map(|f| f.1)
}

pub fn own_folder(p: &Path) -> PathBuf {
    let p: PathBuf = p.components().collect(); // without a backslash at the end, which would swallow the quote behind it on a command line
    if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(OWN)) { p } else { p.join(OWN) }
}

/// The folder for what the user typed, or why it cannot be used.
pub fn target(typed: &Path) -> Res<PathBuf> {
    let s = typed.to_string_lossy();
    let b = s.as_bytes();
    let plain = b.len() >= 3 && b[0].is_ascii_alphabetic() && &b[1..3] == b":\\" && !s[3..].contains(['"', '/', ':', '*', '?', '<', '>', '|']) && !s.split('\\').any(|p| p == "." || p == ".." || (p.len() > 1 && p.ends_with([' ', '.'])));
    if !plain {
        return Err(tr("Bitte gib einen ganzen Ordnerpfad an, zum Beispiel D:\\Programme.", "Please enter a full folder path, for example D:\\Programs.").into());
    }
    // SAFETY: the string outlives the call.
    if unsafe { GetDriveTypeW(&HSTRING::from(&s[..3])) } != 3 {
        return Err(tr("Bitte wähle eine eingebaute Festplatte, kein Netzlaufwerk und keinen USB-Stick.", "Please choose an internal drive, not a network drive or a USB stick.").into());
    }
    Ok(own_folder(typed))
}

/// A real folder (no link) that belongs to SYSTEM or the administrators: not made by a program without their rights.
fn trusted(dir: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    if !std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0) {
        return false;
    }
    let (mut owner, mut sd) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
    // SAFETY: the string and the out values outlive the calls; `sd` holds `owner` and is freed once at the end.
    unsafe {
        if GetNamedSecurityInfoW(&HSTRING::from(dir.as_os_str()), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, Some(&mut owner), None, None, None, &mut sd).is_err() {
            return false;
        }
        let ok = IsWellKnownSid(owner, WinLocalSystemSid).as_bool() || IsWellKnownSid(owner, WinBuiltinAdministratorsSid).as_bool();
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        ok
    }
}

/// The program folder may be emptied by the elevated half.
pub fn removable(dir: &Path) -> bool {
    target(dir).is_ok_and(|t| t == dir) && trusted(dir)
}

/// Creates the program folder and gives its checked path. Outside of Program Files it gets the same rights as there: parts of it run elevated later.
/// shortcut: a parent folder the user owns could still be renamed as a whole; only Program Files is safe against that.
pub fn prepare(d: &Dirs) -> Res<PathBuf> {
    let bin = target(&d.bin)?;
    let low = |p: &Path| p.to_string_lossy().to_lowercase();
    if low(&bin).starts_with(&(low(&program_files()?) + "\\")) || (super::installed_dir().is_some_and(|i| low(&i) == low(&bin)) && trusted(&bin)) {
        std::fs::create_dir_all(&bin).map_err(|e| format!("{}: {e}", bin.display()))?;
        return Ok(bin);
    }
    // An empty one is made anew: whoever made it could still have rights in it.
    if std::fs::symlink_metadata(&bin).is_ok() && std::fs::remove_dir(&bin).is_err() {
        return Err(format!("{}\n{}", tr("Dieser Ordner ist nicht leer, bitte wähle einen anderen:", "This folder is not empty, please choose another one:"), bin.display()));
    }
    std::fs::create_dir_all(bin.parent().unwrap_or(&bin)).map_err(|e| e.to_string())?;
    // SYSTEM and administrators: everything. Users and Store apps (the search window loads the DLL): read and run.
    let sddl = w!("O:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)(A;OICI;0x1200a9;;;AC)(A;OICI;0x1200a9;;;S-1-15-2-2)");
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: strings and structures outlive the calls; the descriptor is freed once afterwards.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, SDDL_REVISION_1, &mut sd, None).map_err(|e| e.to_string())?;
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        let r = CreateDirectoryW(&HSTRING::from(bin.as_os_str()), Some(&sa));
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        r.map_err(|e| format!("{}: {e}", bin.display()))?;
    }
    Ok(bin)
}

fn system_tool(name: &str) -> PathBuf {
    let mut b = [0u16; 260];
    // SAFETY: the buffer is passed with its length. Asked from Windows, because the environment can be changed by any program of the user.
    let n = unsafe { GetSystemDirectoryW(Some(&mut b)) } as usize;
    PathBuf::from(String::from_utf16_lossy(&b[..n.min(b.len())])).join(name)
}

fn run(exe: &Path, args: &[&std::ffi::OsStr]) -> Option<i32> {
    Command::new(exe).args(args).creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().ok()?.code()
}

/// Lighting. Flags of what went wrong.
pub fn lighting(bin: &Path) -> u8 {
    let (zip, new, dir) = (bin.join(OPENRGB), bin.join("openrgb-new"), bin.join("openrgb"));
    let ok = (|| {
        put(&zip, payload(OPENRGB)?).ok()?;
        remove_tree(&new).then_some(())?;
        std::fs::create_dir(&new).ok()?;
        (run(&system_tool("tar.exe"), &["-xf".as_ref(), zip.as_os_str(), "-C".as_ref(), new.as_os_str()])? == 0).then_some(())?;
        // The archive holds one folder with everything in it.
        let inner = std::fs::read_dir(&new).ok()?.flatten().map(|e| e.path()).find(|p| p.join("OpenRGB.exe").is_file())?;
        remove_tree(&dir).then_some(())?;
        std::fs::rename(inner, &dir).ok()
    })();
    let _ = std::fs::remove_file(&zip);
    remove_tree(&new);
    if ok.is_some() { 0 } else { LIGHT_FAILED }
}

fn numbers(v: &str) -> Vec<u32> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

fn pawnio_version() -> Option<String> {
    let mut b = [0u16; 64];
    let mut len = size_of_val(&b) as u32;
    // SAFETY: buffer and its size in bytes belong together.
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\PawnIO"), w!("DisplayVersion"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr().cast()), Some(&mut len)) };
    // SAFETY: on success the buffer holds a NUL-terminated string.
    r.is_ok().then(|| unsafe { PCWSTR(b.as_ptr()).to_string().ok() })?
}

/// Fan driver and fan service. The service leaves the fans to the BIOS until the user sets something.
pub fn fans(bin: &Path) -> u8 {
    let there = || program_files().is_ok_and(|p| p.join("PawnIO").join("PawnIOLib.dll").is_file());
    let mut flags = 0;
    if !there() || pawnio_version().is_some_and(|v| numbers(&v) < numbers(PAWNIO_VERSION)) {
        let exe = bin.join(PAWNIO);
        let code = payload(PAWNIO).filter(|b| put(&exe, b).is_ok()).and_then(|_| run(&exe, &["-install".as_ref(), "-silent".as_ref()]));
        let _ = std::fs::remove_file(&exe);
        match code {
            Some(3010) => flags |= REBOOT,
            Some(0) => {}
            // An older one that could not be replaced still works.
            _ if there() => {}
            _ => return DRIVER_FAILED,
        }
    }
    if run(&bin.join("prismglas-fansvc.exe"), &["install".as_ref()]) != Some(0) {
        flags |= SERVICE_FAILED;
    }
    flags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders() {
        assert_eq!(target(Path::new("C:\\Tools")).unwrap(), Path::new("C:\\Tools\\Prismglas App"));
        assert_eq!(target(Path::new("C:\\Tools\\prismglas app")).unwrap(), Path::new("C:\\Tools\\prismglas app"));
        assert_eq!(target(Path::new("C:\\Tools\\Prismglas App\\")).unwrap().as_os_str(), "C:\\Tools\\Prismglas App");
        assert_eq!(target(Path::new("C:\\")).unwrap(), Path::new("C:\\Prismglas App"));
        for bad in ["", "C:", "Tools", "\\\\server\\x", "C:\\a\\..\\Windows", "C:\\a\" /x", "C:/a", "C:\\a:b", "C:\\a. \\b", "\\\\?\\C:\\a", "ä:\\x"] {
            assert!(target(Path::new(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_our_trusted_folder_is_emptied() {
        let mine = std::env::temp_dir().join(format!("prismglas-own-{}", std::process::id())).join(OWN);
        std::fs::create_dir_all(&mine).unwrap();
        assert!(trusted(Path::new("C:\\ProgramData")) && !removable(Path::new("C:\\ProgramData")), "trusted, but not ours");
        assert!(!removable(&mine.with_file_name("gone").join(OWN)));
        // Tests run without administrator rights: then the folder belongs to the user.
        assert!(!removable(&mine));
        assert!(remove_tree(mine.parent().unwrap()));
    }

    #[test]
    fn versions() {
        assert!(numbers("2.1.0") < numbers(PAWNIO_VERSION) && numbers("2.2.0.0") >= numbers(PAWNIO_VERSION) && numbers("2.10") > numbers("2.9.9"));
    }

    #[test]
    fn unpacks_the_lighting() {
        let dir = std::env::temp_dir().join(format!("prismglas-light-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(lighting(&dir), 0);
        assert_eq!(lighting(&dir), 0, "again over the old one");
        assert!(dir.join("openrgb").join("OpenRGB.exe").is_file() && !dir.join(OPENRGB).exists() && !dir.join("openrgb-new").exists());
        assert!(remove_tree(&dir));
    }
}
