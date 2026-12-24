//! What fills the drives, and what can go without anybody missing it: the recycle bin and old temporary files.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_DWORD};
use windows::Win32::UI::Shell::{SHEmptyRecycleBinW, SHQueryRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHQUERYRBINFO};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Windows,
    Programs,
    Games,
    Pictures,
    Files,
    Temp,
    Bin,
    /// In use, but in none of the known places.
    Rest,
}

impl Part {
    pub const ALL: [Part; 8] = [Part::Windows, Part::Programs, Part::Games, Part::Pictures, Part::Files, Part::Temp, Part::Bin, Part::Rest];
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Space {
    /// Per drive: bytes in the order of `Part::ALL`.
    pub drives: Vec<(char, [u64; 8])>,
    /// What `clean` would remove now.
    pub temp: u64,
    pub bin: u64,
    /// Largest installed programs (name, bytes) and own files (path, bytes).
    pub programs: Vec<(String, u64)>,
    pub files: Vec<(PathBuf, u64)>,
}

/// Temporary files younger than this may still be in use.
const OLD: Duration = Duration::from_secs(7 * 24 * 3600);
/// Own files from this size on are worth a look.
const LARGE: u64 = 1 << 30;

/// Every file below `dir`, links are not followed. (path, size, newest of its dates)
fn walk(dir: &Path, f: &mut dyn FnMut(&Path, u64, SystemTime)) {
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue }; // comes with the listing, costs nothing extra
            if m.file_type().is_symlink() {
                continue;
            }
            if m.is_dir() {
                todo.push(e.path());
            } else {
                // Unpacked files keep the old date of the archive, so the day they came here counts too.
                let newest = [m.modified(), m.created(), m.accessed()].into_iter().flatten().max().unwrap_or_else(SystemTime::now);
                f(&e.path(), m.len(), newest);
            }
        }
    }
}

fn size(dir: &Path) -> u64 {
    let mut n = 0;
    walk(dir, &mut |_, s, _| n += s);
    n
}

fn env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Not %TEMP%: that can point anywhere, and `clean` deletes in here.
fn temp_dir() -> Option<PathBuf> {
    env("LOCALAPPDATA").map(|p| p.join("Temp"))
}

/// Takes its time (a full look at the big folders): call it on a thread of its own.
pub fn scan(drives: &[(char, u64, u64)]) -> Space {
    let games = &crate::games::folders();
    let mut out = std::thread::scope(|s| {
        let jobs: Vec<_> = drives.iter().map(|d| s.spawn(|| scan_drive(*d, games))).collect();
        jobs.into_iter().filter_map(|j| j.join().ok()).fold(Space::default(), |mut a, b| {
            a.drives.extend(b.drives);
            a.files.extend(b.files);
            (a.temp, a.bin) = (a.temp + b.temp, a.bin + b.bin);
            a
        })
    });
    out.files.sort_by_key(|f| std::cmp::Reverse(f.1));
    out.files.truncate(5);
    out.programs = programs();
    out
}

/// `games` = folders the shops named, in lower case.
fn scan_drive((c, free, total): (char, u64, u64), games: &[PathBuf]) -> Space {
    let mut out = Space::default();
    let mut p = [0u64; 8];
    let root = PathBuf::from(format!("{c}:\\"));
    let on = |p: &PathBuf| p.to_string_lossy().chars().next().is_some_and(|d| d.eq_ignore_ascii_case(&c));
    if let Some(w) = env("SystemRoot").filter(on) {
        p[0] = size(&w) + ["pagefile.sys", "hiberfil.sys", "swapfile.sys"].iter().filter_map(|f| root_file(&root, f)).sum::<u64>();
    }
    // What the shops say, and folders with the usual names for everything else.
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    let named: Vec<PathBuf> = NAMES.iter().map(|g| lower(&root.join(g))).collect();
    let mut own: Vec<PathBuf> = named.iter().chain(games.iter().filter(|g| on(g))).cloned().collect();
    let all = own.clone();
    own.retain(|p| !all.iter().any(|o| o != p && p.starts_with(o)));
    // Those inside a folder that is looked through below are sorted out there.
    let user_dir = env("USERPROFILE").map(|u| lower(&u)).unwrap_or_default();
    let walked = |g: &PathBuf| ["program files", "program files (x86)", "programdata"].iter().any(|d| g.starts_with(root.join(d).to_string_lossy().to_lowercase())) || g.starts_with(&user_dir);
    let (inside, outside): (Vec<PathBuf>, Vec<PathBuf>) = own.into_iter().partition(walked);
    for g in &outside {
        p[2] += size(g);
    }
    let shop = |path: &Path| !inside.is_empty() && { let l = lower(path); inside.iter().any(|g| l.starts_with(g)) };
    for d in ["Program Files", "Program Files (x86)", "ProgramData"] {
        walk(&root.join(d), &mut |path, n, _| p[if is_game(path) || shop(path) { 2 } else { 1 }] += n);
    }
    if let Some(user) = env("USERPROFILE").filter(on) {
        let (now, temp) = (SystemTime::now(), temp_dir().unwrap_or_default());
        walk(&user, &mut |path, n, date| {
            let below = path.strip_prefix(&user).ok().and_then(|x| x.components().next()).map(|x| x.as_os_str().to_ascii_lowercase()).unwrap_or_default();
            let part = match below.to_str() {
                _ if shop(path) => 2,
                Some("appdata") if path.starts_with(&temp) => {
                    out.temp += if old(now, date) { n } else { 0 };
                    5
                }
                Some("appdata") => 1,
                Some("pictures" | "videos") => 3,
                _ => 4,
            };
            p[part] += n;
            if n >= LARGE && matches!(part, 3 | 4) {
                out.files.push((path.to_path_buf(), n));
            }
        });
    }
    p[6] = bin(c);
    out.bin = p[6];
    p[7] = fit(&mut p, total.saturating_sub(free));
    out.drives.push((c, p));
    out
}

/// Usual names of game folders right on a drive.
const NAMES: [&str; 11] = ["SteamLibrary", "Steam", "Epic Games", "XboxGames", "Riot Games", "Games", "Spiele", "GOG Games", "EA Games", "Origin Games", "Ubisoft"];

/// Game shops that install below `Program Files`.
fn is_game(p: &Path) -> bool {
    p.components().skip(2).take(2).any(|c| ["steam", "epic games", "gog galaxy", "ea games", "ubisoft"].iter().any(|g| c.as_os_str().eq_ignore_ascii_case(g)))
}

/// Files with several names (Windows does that a lot) count more than once: shrink the parts to what is in use,
/// the answer is what is left over.
fn fit(p: &mut [u64; 8], used: u64) -> u64 {
    let sum: u64 = p[..7].iter().sum();
    if sum > used {
        for x in &mut p[..7] {
            *x = (u128::from(*x) * u128::from(used) / u128::from(sum)) as u64;
        }
        return 0;
    }
    used - sum
}

/// Page file and friends are locked, but their folder still tells the size.
fn root_file(root: &Path, name: &str) -> Option<u64> {
    std::fs::read_dir(root).ok()?.flatten().find(|e| e.file_name().eq_ignore_ascii_case(name))?.metadata().ok().map(|m| m.len())
}

fn old(now: SystemTime, date: SystemTime) -> bool {
    now.duration_since(date).is_ok_and(|d| d > OLD)
}

fn bin(c: char) -> u64 {
    let mut i = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    // SAFETY: NUL terminated path, the structure carries its size.
    let _ = unsafe { SHQueryRecycleBinW(&HSTRING::from(format!("{c}:\\")), &mut i) };
    i.i64Size.max(0) as u64
}

/// Empties the recycle bin and removes temporary files older than a week. For good: ask first. Files in use stay.
pub fn clean() {
    // SAFETY: no window, no path = all drives.
    let _ = unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) };
    // Not through a link: that would empty whatever it points to.
    if let Some(t) = temp_dir().filter(|t| std::fs::symlink_metadata(t).is_ok_and(|m| m.is_dir())) {
        clean_dir(&t, SystemTime::now());
    }
}

fn clean_dir(dir: &Path, now: SystemTime) {
    let mut gone = Vec::new();
    walk(dir, &mut |p, _, date| {
        if old(now, date) {
            gone.push(p.to_path_buf());
        }
    });
    for p in gone {
        if std::fs::remove_file(&p).is_ok() {
            // Folders this leaves empty; `remove_dir` refuses all others.
            let mut d = p.parent();
            while let Some(x) = d.filter(|x| *x != dir && std::fs::remove_dir(x).is_ok()) {
                d = x.parent();
            }
        }
    }
}

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
/// Where installed programs are listed.
pub(crate) const UNINSTALL: [(HKEY, &str); 3] = [(HKEY_LOCAL_MACHINE, KEY), (HKEY_LOCAL_MACHINE, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"), (HKEY_CURRENT_USER, KEY)];

/// Installed programs by the size they report themselves.
fn programs() -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = Vec::new();
    for (root, key) in UNINSTALL {
        for sub in subkeys(root, key) {
            let path = format!("{key}\\{sub}");
            let (mut kb, mut len) = (0u32, 4u32);
            // SAFETY: 4 byte buffer for a DWORD.
            let ok = unsafe { RegGetValueW(root, &HSTRING::from(&path), &HSTRING::from("EstimatedSize"), RRF_RT_REG_DWORD, None, Some((&raw mut kb).cast()), Some(&mut len)) }.is_ok();
            if let (true, Some(name)) = (ok, crate::drivers::reg_str(root, &path, "DisplayName")) {
                if !v.iter().any(|x| x.0 == name) {
                    v.push((name, u64::from(kb) * 1024));
                }
            }
        }
    }
    v.sort_by_key(|x| std::cmp::Reverse(x.1));
    v.truncate(6);
    v
}

pub(crate) fn subkeys(root: HKEY, path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut k = HKEY::default();
    // SAFETY: the key is closed; the name buffer has the documented maximum length.
    unsafe {
        if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut k).is_err() {
            return out;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut len = 256u32;
            if RegEnumKeyExW(k, i, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        let _ = RegCloseKey(k);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_files_go() {
        let d = std::env::temp_dir().join(format!("prismglas-space-{}", std::process::id()));
        std::fs::create_dir_all(d.join(r"a\b")).unwrap();
        std::fs::write(d.join(r"a\b\x"), [0; 10]).unwrap();
        std::fs::write(d.join("y"), [0; 5]).unwrap();
        assert_eq!(size(&d), 15);
        // An old date alone is not enough: the file came here just now.
        std::fs::File::options().write(true).open(d.join("y")).unwrap().set_modified(SystemTime::UNIX_EPOCH + OLD).unwrap();
        clean_dir(&d, SystemTime::now());
        assert_eq!(size(&d), 15, "all young");
        clean_dir(&d, SystemTime::now() + 2 * OLD);
        assert!(d.is_dir() && std::fs::read_dir(&d).unwrap().next().is_none(), "empty folders go too, the root stays");
        std::fs::remove_dir(&d).unwrap();
    }

    #[test]
    fn parts_never_exceed_the_drive() {
        let mut p = [60, 40, 0, 0, 0, 0, 0, 0];
        assert_eq!((fit(&mut p, 50), p[0], p[1]), (0, 30, 20));
        assert_eq!(fit(&mut p, 70), 20);
    }
}
