//! "Start with Windows": the Run entry of the starter (glass, lights, tray) and the switch Windows keeps beside it.
//! Task Manager and clean-up tools only flip that switch, then the entry is there and still nothing starts.

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_BINARY, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ};

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const APPROVED: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");
const NAME: PCWSTR = w!("glasleiste");

/// First byte of the Windows switch: even = on, odd = off. No value = never touched = on.
fn approved(value: Option<u8>) -> bool {
    value.is_none_or(|b| b & 1 == 0)
}

pub fn is_on() -> bool {
    let mut b = [0u8; 12];
    let mut len = b.len() as u32;
    // SAFETY: the buffer is 12 bytes, as `len` says; the Run entry is only checked for existence.
    unsafe {
        let entry = RegGetValueW(HKEY_CURRENT_USER, RUN, NAME, RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS;
        let switch = RegGetValueW(HKEY_CURRENT_USER, APPROVED, NAME, RRF_RT_REG_BINARY, None, Some(b.as_mut_ptr().cast()), Some(&mut len)) == ERROR_SUCCESS;
        entry && approved(switch.then_some(b[0]))
    }
}

pub fn set(on: bool) {
    let switch = [if on { 2u8 } else { 3 }, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    // SAFETY: both values are passed with their exact size in bytes; the string has its ending zero.
    unsafe {
        if on {
            let Ok(starter) = std::env::current_exe().map(|e| e.with_file_name("glasleiste.exe")) else { return };
            if !starter.is_file() {
                return; // started from the build folder: do not point Windows at nothing
            }
            let cmd: Vec<u16> = HSTRING::from(format!("conhost.exe --headless \"{}\" run", starter.display())).iter().copied().chain([0]).collect();
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ.0, Some(cmd.as_ptr().cast()), cmd.len() as u32 * 2);
        }
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, APPROVED, NAME, REG_BINARY.0, Some(switch.as_ptr().cast()), 12);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_switch() {
        assert!(super::approved(None) && super::approved(Some(2)) && super::approved(Some(6)));
        assert!(!super::approved(Some(3)) && !super::approved(Some(7)));
    }
}
