//! Read-only system facts for the app: disk health (`disks`), board + drivers + Windows Update (`drivers`), rival fan/RGB tools (`rivals`).
pub mod board;
pub mod disks;
pub mod drivers;
pub mod games;
pub mod network;
pub mod picture;
pub mod rivals;
pub mod screen;
pub mod space;
pub mod stats;
pub mod usage;

/// Build number of Windows, e.g. "26300"; empty if Windows does not tell.
pub fn windows_build() -> String {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut b = [0u16; 32];
    let mut len = std::mem::size_of_val(&b) as u32;
    // SAFETY: buffer and its size in bytes belong together; on failure it stays zero.
    unsafe {
        let _ = RegGetValueW(HKEY_LOCAL_MACHINE, w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"), w!("CurrentBuildNumber"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr().cast()), Some(&mut len));
    }
    String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)])
}

/// The glass needs the taskbar, Start menu and window backdrops of Windows 11. Unknown counts as 11.
pub fn windows_11() -> bool {
    static NEW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NEW.get_or_init(|| {
        if cfg!(debug_assertions) && std::env::var_os("PRISMGLAS_WINDOWS_10").is_some() {
            return false; // to look at the Windows 10 variant on Windows 11
        }
        is_11(&windows_build())
    })
}

fn is_11(build: &str) -> bool {
    build.parse().map_or(true, |b: u32| b >= 22000)
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_versions() {
        assert!(super::is_11("22000") && super::is_11("26300") && super::is_11(""));
        assert!(!super::is_11("19045") && !super::is_11("17763"));
    }
}
