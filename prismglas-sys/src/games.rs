//! Installed Steam games with their covers, last played first.

use std::path::{Path, PathBuf};
use windows::core::w;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};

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
    fn valve_files() {
        let g = parse("\"AppState\"\n{\n\t\"appid\"\t\t\"739630\"\n\t\"name\"\t\t\"Phasmophobia\"\n\t\"LastPlayed\"\t\t\"12\"\n}").unwrap();
        assert_eq!((g.id, g.name.as_str(), g.played), (739630, "Phasmophobia", 12));
        assert_eq!(parse("\"appid\" \"228980\"\n\"name\" \"Steamworks\""), None);
        assert_eq!(parse("\"appid\" \"12&calc\"\n\"name\" \"x\""), None, "the number goes into a link");
        assert_eq!(value("\"path\"\t\t\"D:\\\\SteamLibrary\"", "path").as_deref(), Some("D:\\SteamLibrary"));
        assert_eq!(value("\"file\" : \"C:/a/b.pkg\"", "file").as_deref(), Some("C:/a/b.pkg"));
    }
}
