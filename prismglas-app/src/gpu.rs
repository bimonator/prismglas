//! NVIDIA graphics driver without the website: asks NVIDIA's own driver search, downloads the installer, checks its signature
//! and runs it without any window of its own.

use crate::lightsetup::{run, system_tool, CREATE_NO_WINDOW};
use prismglas_fan::state::json_get;
use prismglas_sys::drivers::{self, Class, Driver};
use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// "621.47"
    pub version: String,
    url: String,
    /// "1.04 GB"
    pub size: String,
}

pub fn card(list: &[Driver]) -> Option<&Driver> {
    list.iter().find(|d| d.class == Class::Graphics && d.name.starts_with("NVIDIA"))
}

/// Windows calls NVIDIA's 610.88 "32.0.16.1088": the last five digits count.
fn installed(windows: &str) -> Option<u32> {
    let d: String = windows.chars().filter(char::is_ascii_digit).collect();
    d.get(d.len().checked_sub(5)?..)?.parse().ok()
}

/// "621.47" as 62147.
fn number(v: &str) -> Option<u32> {
    let (a, b) = v.split_once('.')?;
    (a.len() == 3 && b.len() == 2 && [a, b].iter().all(|p| p.bytes().all(|c| c.is_ascii_digit()))).then(|| format!("{a}{b}").parse().ok())?
}

/// The latest driver if it is newer than the installed one. `None` = NVIDIA does not answer or does not know the card.
pub fn look() -> Option<Option<Release>> {
    let list = drivers::installed();
    let d = card(&list)?;
    let (series, product) = product(&get_url("https://www.nvidia.com/Download/API/lookupValueSearch.aspx?TypeID=3")?, &d.name)?;
    // 135 = Windows 11, dch=1 = the kind of driver Windows has used since 2018.
    let url = format!("https://gfwsl.geforce.com/services_toolkit/services/com/nvidia/services/AjaxDriverService.php?func=DriverManualLookup&psfid={series}&pfid={product}&osID=135&languageCode=1033&beta=0&isWHQL=1&dltype=-1&dch=1&upCRD=0&qnf=0&sort1=0&numberOfResults=1");
    let r = release(&get_url(&url)?)?;
    let have = installed(&d.version)?;
    Some((number(&r.version)? > have).then_some(r))
}

/// Is `r` (or something newer) installed now?
pub fn arrived(r: &Release) -> bool {
    card(&drivers::installed()).and_then(|d| installed(&d.version)) >= number(&r.version)
}

fn get_url(url: &str) -> Option<String> {
    let o = Command::new(system_tool("curl.exe")).args(["--fail", "--silent", "--proto", "=https", "--max-time", "20", url]).creation_flags(CREATE_NO_WINDOW).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Series and product number of a card in NVIDIA's list. Both go into a URL: digits only.
fn product(xml: &str, name: &str) -> Option<(u32, u32)> {
    let plain = |s: &str| s.trim().trim_start_matches("NVIDIA ").to_lowercase();
    xml.split("<LookupValue ").find_map(|e| {
        let between = |a: &str, b: &str| e.split_once(a)?.1.split_once(b).map(|x| x.0);
        if plain(between("<Name>", "</Name>")?) != plain(name) {
            return None;
        }
        Some((between("ParentID=\"", "\"")?.parse().ok()?, between("<Value>", "</Value>")?.parse().ok()?))
    })
}

fn release(json: &str) -> Option<Release> {
    let (version, url) = (json_get(json, "Version")?, json_get(json, "DownloadURL")?);
    let host = url.strip_prefix("https://")?.split_once('/')?.0;
    let safe = url.bytes().all(|b| b.is_ascii_alphanumeric() || b":/._-".contains(&b)) && url.ends_with(".exe");
    number(&version)?;
    (safe && host.ends_with(".download.nvidia.com")).then(|| Release { version, url, size: json_get(json, "DownloadURLFileSize").unwrap_or_default() })
}

const PARTS: [&str; 5] = ["-s", "-noreboot", "Display.Driver", "HDAudio.Driver", "Display.PhysX"];

pub fn file(dir: &Path) -> PathBuf {
    dir.join("nvidia-driver.exe")
}

/// The elevated side: copies the download to a folder only administrators can write to, checks the signature of that copy and runs it.
/// So nobody can swap the file between check and start. `Ok(true)` = restart needed.
pub fn install_elevated(download: &Path) -> Result<bool, ()> {
    let dir = prismglas_fan::program_files().ok_or(())?.join("Prismglas");
    std::fs::create_dir_all(&dir).map_err(|_| ())?;
    let f = dir.join("nvidia-driver.exe");
    let ok = std::fs::copy(download, &f).is_ok() && signed_by_nvidia(&f);
    // Silent, and it never restarts the PC on its own. Only the driver, HDMI sound and PhysX: without names NVIDIA's installer
    // adds its own app too. NVIDIA's codes: 0 = done, 1 = done, restart needed.
    let code = if ok { Command::new(&f).args(PARTS).status().ok().and_then(|s| s.code()) } else { None };
    let _ = std::fs::remove_file(&f);
    match code {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(()),
    }
}

pub fn fetch(r: &Release, dir: &Path, f: &Path) -> bool {
    let o = OsStr::new;
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::remove_file(f);
    // Gives up when less than 1 KB/s arrives for a minute, however long the whole file takes.
    run("curl.exe", &[o("--fail"), o("--silent"), o("--proto"), o("=https"), o("--speed-time"), o("60"), o("--speed-limit"), o("1000"), o("-o"), f.as_os_str(), o(&r.url)])
        && signed_by_nvidia(f)
}

/// The path travels as an environment variable, never as script text.
fn signed_by_nvidia(f: &Path) -> bool {
    // Loaded by full path: this may run elevated, and the user's own module folder would come first.
    const SCRIPT: &str = "Import-Module ($PSHOME + '\\Modules\\Microsoft.PowerShell.Security\\Microsoft.PowerShell.Security.psd1') -ErrorAction Stop; $s = Microsoft.PowerShell.Security\\Get-AuthenticodeSignature -LiteralPath $env:PRISMGLAS_FILE; if ($s.Status -eq 'Valid' -and $s.SignerCertificate.Subject -match '(^|, )O=NVIDIA Corporation(,|$)') { exit 0 }; exit 1";
    Command::new(system_tool("WindowsPowerShell\\v1.0\\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        // Elevated, .NET would load whatever a program of the user put into its environment (COR_PROFILER), PowerShell its modules.
        .env_clear()
        .env("SystemRoot", system_tool("").ancestors().nth(1).unwrap_or(Path::new(r"C:\Windows")))
        .env("PRISMGLAS_FILE", f)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(installed("32.0.16.1088"), Some(61088));
        assert_eq!(number("621.47"), Some(62147));
        for bad in ["", "621", "62.147", "621.4x", "+21.47"] {
            assert_eq!(number(bad), None, "{bad}");
        }
        assert_eq!(installed("1.2"), None);
    }

    #[test]
    fn finds_the_card() {
        let x = r#"<a><LookupValue ParentID="127"><Name>NVIDIA GeForce RTX 4060 Ti</Name><Value>1022</Value></LookupValue><LookupValue ParentID="127"><Name>GeForce RTX 4060</Name><Value>1023</Value></LookupValue></a>"#;
        assert_eq!(product(x, "NVIDIA GeForce RTX 4060"), Some((127, 1023)));
        assert_eq!(product(x, "NVIDIA GeForce RTX 4070"), None);
        assert_eq!(product(&x.replace("1023", "1&x=2"), "NVIDIA GeForce RTX 4060"), None);
    }

    #[test]
    fn only_nvidias_own_files() {
        let j = r#"{"Version" : "621.47", "DownloadURL" : "https://us.download.nvidia.com/Windows/621.47/a-b.exe", "DownloadURLFileSize" : "1.04 GB"}"#;
        assert_eq!(release(j).unwrap().size, "1.04 GB");
        for (a, b) in [("us.download.nvidia.com", "evil.com"), ("us.download.nvidia.com/", "evil.com/.download.nvidia.com/"), ("https", "http"), (".exe", ".bat"), ("a-b", "a b"), ("us.", "x@evil.com:1/"), ("621.47\",", "x\",")] {
            assert_eq!(release(&j.replacen(a, b, 1)), None, "{b}");
        }
    }

    #[test]
    fn unsigned_is_refused() {
        assert!(install_elevated(Path::new(r"C:\no\such\file.exe")).is_err());
        assert!(!signed_by_nvidia(&std::env::current_exe().unwrap()));
        assert!(!signed_by_nvidia(Path::new(r"C:\Windows\System32\curl.exe"))); // signed, but by Microsoft
    }
}
