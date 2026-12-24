//! Installed Steam games with their covers, last played first.

use std::path::{Path, PathBuf};
use windows::core::w;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub id: u32,
    pub name: String,
    pub cover: Option<PathBuf>,
    played: u64,
}

/// Come with Steam but are no games: common files, Wallpaper Engine, Proton is not on Windows.
const NO_GAME: [u32; 2] = [228980, 431960];

/// First `"key" "value"` pair of Valve's text files (and of flat JSON).
pub(crate) fn value(t: &str, key: &str) -> Option<String> {
    let rest = t.split_once(&format!("\"{key}\""))?.1;
    let v = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ':').strip_prefix('"')?;
    Some(v[..v.find('"')?].replace("\\\\", "\\"))
}

fn steam() -> Option<PathBuf> {
    let mut b = [0u16; 512];
    let mut len = std::mem::size_of_val(&b) as u32;
    // SAFETY: buffer and its size in bytes belong together.
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Valve\Steam"), w!("SteamPath"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr().cast()), Some(&mut len)) } == ERROR_SUCCESS;
    let n = b.iter().position(|c| *c == 0)?;
    ok.then(|| PathBuf::from(String::from_utf16_lossy(&b[..n])))
}

pub(crate) fn libraries() -> Vec<PathBuf> {
    let Some(s) = steam() else { return vec![] };
    let t = std::fs::read_to_string(s.join(r"steamapps\libraryfolders.vdf")).unwrap_or_default();
    t.lines().filter_map(|l| value(l, "path")).map(PathBuf::from).collect()
}

fn parse(t: &str) -> Option<Game> {
    let id = value(t, "appid")?.parse().ok().filter(|id| !NO_GAME.contains(id))?;
    Some(Game { id, name: value(t, "name")?, cover: None, played: value(t, "LastPlayed").and_then(|x| x.parse().ok()).unwrap_or(0) })
}

/// Where games of every shop really are: Steam's own list, Epic's manifests, the registry entries of GOG, Ubisoft and others,
/// the mark the Xbox app leaves on a drive. Never a whole drive.
pub fn folders() -> Vec<PathBuf> {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE as LM;
    let mut v: Vec<PathBuf> = libraries().into_iter().map(|l| l.join("steamapps")).collect();
    let data = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_default();
    for e in std::fs::read_dir(data.join(r"Epic\EpicGamesLauncher\Data\Manifests")).into_iter().flatten().flatten() {
        if e.path().extension().is_some_and(|x| x == "item") {
            v.extend(std::fs::read_to_string(e.path()).ok().and_then(|t| value(&t, "InstallLocation")).map(PathBuf::from));
        }
    }
    for (key, name) in [(r"SOFTWARE\WOW6432Node\GOG.com\Games", "path"), (r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs", "InstallDir")] {
        v.extend(crate::space::subkeys(LM, key).iter().filter_map(|s| crate::drivers::reg_str(LM, &format!("{key}\\{s}"), name)).map(PathBuf::from));
    }
    // Shops without a list of their own still register every game for removal.
    for (root, key) in crate::space::UNINSTALL {
        for s in crate::space::subkeys(root, key) {
            let get = |n: &str| crate::drivers::reg_str(root, &format!("{key}\\{s}"), n);
            if get("Publisher").is_some_and(|p| MAKERS.iter().any(|m| p.to_ascii_lowercase().starts_with(m))) {
                v.extend(get("InstallLocation").map(|p| PathBuf::from(p.trim_matches('"'))));
            }
        }
    }
    for c in b'A'..=b'Z' {
        let root = PathBuf::from(format!("{}:\\", c as char));
        v.extend(std::fs::read(root.join(".GamingRoot")).ok().and_then(|b| gaming_root(&b)).map(|p| root.join(p)));
    }
    tidy(v)
}

const MAKERS: [&str; 5] = ["blizzard", "riot games", "electronic arts", "rockstar games", "ubisoft"];

/// `RGBX`, a count, then the folder as UTF-16.
fn gaming_root(b: &[u8]) -> Option<PathBuf> {
    let text: Vec<u16> = b.strip_prefix(b"RGBX")?.get(4..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    let p = PathBuf::from(String::from_utf16(&text).ok()?.trim_start_matches('\\'));
    (!p.as_os_str().is_empty() && p.components().all(|c| matches!(c, std::path::Component::Normal(_)))).then_some(p)
}

/// Lower case (Windows does not care, Steam mixes both), no doubles, none inside another one, none that is a whole drive.
fn tidy(v: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = v.into_iter().map(|p| PathBuf::from(p.to_string_lossy().replace('/', "\\").to_lowercase())).filter(|p| p.is_absolute() && p.file_name().is_some() && !p.components().any(|c| c == std::path::Component::ParentDir)).collect();
    v.sort();
    v.dedup();
    let all = v.clone();
    v.retain(|p| !all.iter().any(|o| o != p && p.starts_with(o)));
    v
}

/// Steam's game that runs right now.
pub fn running() -> Option<u32> {
    let (mut id, mut len) = (0u32, 4u32);
    // SAFETY: 4 byte buffer for a DWORD.
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Valve\Steam"), w!("RunningAppID"), RRF_RT_REG_DWORD, None, Some((&raw mut id).cast()), Some(&mut len)) } == ERROR_SUCCESS;
    (ok && id != 0 && !NO_GAME.contains(&id)).then_some(id)
}

/// Cover of one Steam game.
pub fn cover_of(id: u32) -> Option<PathBuf> {
    cover(&steam()?.join(r"appcache\librarycache").join(id.to_string()))
}

/// Upright cover if Steam has one, else the wide banner.
fn cover(dir: &Path) -> Option<PathBuf> {
    let list = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let mut all = list(dir);
    let inner: Vec<_> = all.iter().filter(|p| p.is_dir()).flat_map(|p| list(p)).collect();
    all.extend(inner);
    let named = |n: &str| all.iter().find(|p| p.file_name().is_some_and(|f| f.to_string_lossy().starts_with(n))).cloned();
    named("library_600x900").or_else(|| named("library_capsule")).or_else(|| named("header"))
}

pub fn installed() -> Vec<Game> {
    let art = steam().map(|s| s.join(r"appcache\librarycache")).unwrap_or_default();
    let mut v: Vec<Game> = Vec::new();
    for lib in libraries() {
        for e in std::fs::read_dir(lib.join("steamapps")).into_iter().flatten().flatten() {
            if e.path().extension().is_some_and(|x| x == "acf") {
                if let Some(g) = std::fs::read_to_string(e.path()).ok().and_then(|t| parse(&t)) {
                    if v.iter().all(|x| x.id != g.id) {
                        v.push(Game { cover: cover(&art.join(g.id.to_string())), ..g });
                    }
                }
            }
        }
    }
    v.sort_by_key(|g| std::cmp::Reverse(g.played));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_of_all_shops() {
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(tidy(vec![p("D:/Games/A"), p(r"d:\games\a\"), p(r"D:\Games\A\inner"), p(r"D:\"), p("rel"), p(r"C:\x\..\Windows")]), [p(r"d:\games\a")]);
        let mark = |s: &str| [b"RGBX\x01\0\0\0".to_vec(), s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()].concat();
        assert_eq!(gaming_root(&mark("XboxGames")), Some(p("XboxGames")));
        assert_eq!((gaming_root(&mark(r"..\Windows")), gaming_root(&mark("")), gaming_root(b"RGB")), (None, None, None));
    }

    #[test]
    fn valve_files() {
        let g = parse("\"AppState\"\n{\n\t\"appid\"\t\t\"739630\"\n\t\"name\"\t\t\"Phasmophobia\"\n\t\"LastPlayed\"\t\t\"12\"\n}").unwrap();
        assert_eq!((g.id, g.name.as_str(), g.played), (739630, "Phasmophobia", 12));
        assert_eq!(parse("\"appid\" \"228980\"\n\"name\" \"Steamworks\""), None);
        assert_eq!(parse("\"appid\" \"12&calc\"\n\"name\" \"x\""), None, "the number goes into a link");
        assert_eq!(value("\"path\"\t\t\"D:\\\\SteamLibrary\"", "path").as_deref(), Some("D:\\SteamLibrary"));
        assert_eq!(value("\"file\" : \"C:/a/b.pkg\"", "file").as_deref(), Some("C:/a/b.pkg"));
    }
}
