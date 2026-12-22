//! First use of the lighting: fetch the open-source lighting engine (same official file and the same pinned SHA256 as
//! `scripts/get-openrgb.ps1`) with Windows' own `curl.exe` and `tar.exe`, check the hash, then move it into place.
//! Runs in a background thread; no PowerShell, no extra dependency. A wrong hash deletes everything and installs nothing.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use windows::Win32::Security::Cryptography::{BCryptCloseAlgorithmProvider, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHashData, BCryptOpenAlgorithmProvider, BCRYPT_ALG_HANDLE, BCRYPT_HASH_HANDLE, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS, BCRYPT_SHA256_ALGORITHM};

const URL: &str = "https://codeberg.org/OpenRGB/OpenRGB/releases/download/release_1.1/OpenRGB_1.1_Windows_64_8e16de2.zip";
const SHA256: &str = "63291726c6fc84eb479ef2ee752e97e1187f6ce9c49fd27eee40ded588a8172a";
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fail {
    Download,
    /// The file is not the one we pin: nothing was installed.
    Hash,
    Unpack,
    Install,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setup {
    Idle,
    Running,
    Failed(Fail),
}

pub type SetupState = Arc<Mutex<Setup>>;

pub fn state() -> SetupState {
    Arc::new(Mutex::new(Setup::Idle))
}

pub fn get(s: &SetupState) -> Setup {
    *s.lock().unwrap_or_else(|e| e.into_inner())
}

/// Start the download into `dest` (the folder that will hold `OpenRGB.exe`). `repaint` wakes the window at the end.
pub fn start(dest: PathBuf, st: &SetupState, repaint: impl Fn() + Send + 'static) {
    let st = st.clone();
    *st.lock().unwrap_or_else(|e| e.into_inner()) = Setup::Running;
    let spawned = std::thread::Builder::new().name("prismglas-light-setup".into()).spawn({
        let st = st.clone();
        move || {
            let r = install(&dest);
            *st.lock().unwrap_or_else(|e| e.into_inner()) = r.err().map_or(Setup::Idle, Setup::Failed);
            repaint();
        }
    });
    if spawned.is_err() {
        *st.lock().unwrap_or_else(|e| e.into_inner()) = Setup::Failed(Fail::Download);
    }
}

pub fn system_tool(name: &str) -> PathBuf {
    let mut b = [0u16; 260];
    // Asked from Windows, not from the environment: every program of the user can change that, and this may run elevated.
    // SAFETY: the buffer is passed with its length.
    let n = unsafe { windows::Win32::System::SystemInformation::GetSystemDirectoryW(Some(&mut b)) } as usize;
    PathBuf::from(if n == 0 || n > b.len() { r"C:\Windows\System32".into() } else { String::from_utf16_lossy(&b[..n]) }).join(name)
}

pub fn run(tool: &str, args: &[&std::ffi::OsStr]) -> bool {
    Command::new(system_tool(tool)).args(args).creation_flags(CREATE_NO_WINDOW).status().is_ok_and(|s| s.success())
}

fn install(dest: &Path) -> Result<(), Fail> {
    let base = dest.parent().ok_or(Fail::Install)?;
    let work = base.join(format!("openrgb-setup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    let x = work.join("x");
    std::fs::create_dir_all(&x).map_err(|_| Fail::Install)?;
    let r = fetch_and_move(&work, &x, dest);
    let _ = std::fs::remove_dir_all(&work);
    r
}

fn fetch_and_move(work: &Path, x: &Path, dest: &Path) -> Result<(), Fail> {
    let zip = work.join("openrgb.zip");
    let o = std::ffi::OsStr::new;
    if !run("curl.exe", &[o("-L"), o("--fail"), o("--silent"), o("--show-error"), o("--proto"), o("=https"), o("--proto-redir"), o("=https"), o("--max-time"), o("900"), o("-o"), zip.as_os_str(), o(URL)]) {
        return Err(Fail::Download);
    }
    verify(&zip)?;
    if !run("tar.exe", &[o("-xf"), zip.as_os_str(), o("-C"), x.as_os_str()]) {
        return Err(Fail::Unpack);
    }
    let src = find_exe_dir(x, 3).ok_or(Fail::Unpack)?;
    if dest.exists() {
        std::fs::remove_dir_all(dest).map_err(|_| Fail::Install)?;
    }
    std::fs::rename(src, dest).map_err(|_| Fail::Install)
}

/// The downloaded file must be exactly the pinned one, otherwise it is deleted.
fn verify(zip: &Path) -> Result<(), Fail> {
    if sha256_hex(zip).map_err(|_| Fail::Download)? != SHA256 {
        let _ = std::fs::remove_file(zip);
        return Err(Fail::Hash);
    }
    Ok(())
}

/// The folder (at most `depth` levels down) that holds `OpenRGB.exe`.
fn find_exe_dir(dir: &Path, depth: u8) -> Option<PathBuf> {
    if dir.join("OpenRGB.exe").is_file() {
        return Some(dir.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).find_map(|e| find_exe_dir(&e.path(), depth - 1))
}

/// Lowercase hex SHA256 of a file (Windows CNG).
pub fn sha256_hex(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let (mut alg, mut hash) = (BCRYPT_ALG_HANDLE::default(), BCRYPT_HASH_HANDLE::default());
    let bad = |what: &str| std::io::Error::other(format!("BCrypt {what}"));
    let mut out = [0u8; 32];
    // SAFETY: handles are created and destroyed here only; every buffer is a live slice of the stated length; CNG allocates
    // the hash object itself when no buffer is given.
    unsafe {
        if BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_SHA256_ALGORITHM, None, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0)).is_err() {
            return Err(bad("open"));
        }
        let mut res = if BCryptCreateHash(alg, &mut hash, None, None, 0).is_err() { Err(bad("create")) } else { Ok(()) };
        if res.is_ok() {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match f.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if BCryptHashData(hash, &buf[..n], 0).is_err() {
                            res = Err(bad("hash"));
                            break;
                        }
                    }
                    Err(e) => {
                        res = Err(e);
                        break;
                    }
                }
            }
            if res.is_ok() && BCryptFinishHash(hash, &mut out, 0).is_err() {
                res = Err(bad("finish"));
            }
            let _ = BCryptDestroyHash(hash);
        }
        let _ = BCryptCloseAlgorithmProvider(alg, 0);
        res?;
    }
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("prismglas-ls-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn sha256_known_vectors() {
        let d = tmp("sha");
        std::fs::write(d.join("abc"), "abc").unwrap();
        std::fs::write(d.join("empty"), "").unwrap();
        assert_eq!(sha256_hex(&d.join("abc")).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sha256_hex(&d.join("empty")).unwrap(), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert!(sha256_hex(&d.join("missing")).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn pinned_hash_looks_right_and_matches_the_script() {
        assert_eq!(SHA256.len(), 64);
        let script = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../scripts/get-openrgb.ps1")).unwrap_or_default();
        if !script.is_empty() {
            assert!(script.contains(SHA256) && script.contains(URL), "script and app must pin the same file");
        }
    }

    #[test]
    fn finds_the_exe_folder_in_the_unpacked_archive() {
        let d = tmp("find");
        let deep = d.join("OpenRGB Windows 64-bit");
        std::fs::create_dir_all(deep.join("plugins")).unwrap();
        std::fs::write(deep.join("OpenRGB.exe"), "x").unwrap();
        assert_eq!(find_exe_dir(&d, 3), Some(deep));
        assert_eq!(find_exe_dir(&d.join("nope"), 3), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_wrong_hash_deletes_the_download() {
        let d = tmp("bad");
        std::fs::write(d.join("x.zip"), "not the archive").unwrap();
        assert_eq!(verify(&d.join("x.zip")), Err(Fail::Hash));
        assert!(!d.join("x.zip").exists());
        assert_eq!(verify(&d.join("x.zip")), Err(Fail::Download), "unreadable file");
        let _ = std::fs::remove_dir_all(&d);
    }
}
