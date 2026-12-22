//! Lights out when the PC goes off or to sleep: the board keeps its lighting chip powered, so whatever it shows last
//! stays on. Spoken to directly, because no new program may start while Windows shuts down.
//! shortcut: only the ITE chip of Gigabyte boards (048D), other boards keep the BIOS setting, add them when someone has one.

use std::ffi::c_void;
use std::path::PathBuf;

use windows::core::HSTRING;
use windows::Win32::Devices::DeviceAndDriverInstallation::{CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS};
use windows::Win32::Devices::HumanInterfaceDevice::{HidD_FreePreparsedData, HidD_GetHidGuid, HidD_GetPreparsedData, HidD_SetFeature, HidP_GetCaps, HIDP_CAPS, PHIDP_PREPARSED_DATA};
use windows::Win32::Foundation::{CloseHandle, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};

const CHIPS: [&str; 4] = ["vid_048d&pid_5702", "vid_048d&pid_5711", "vid_048d&pid_8297", "vid_048d&pid_8950"];
const REPORT: u8 = 0xCC;

/// Only if Prismglas controls the lights (it brings them back at the next start) and they are not meant to stay on.
pub fn wanted() -> bool {
    let Some(dir) = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("prismglas")) else { return false };
    dir.join("lights.txt").is_file() && !std::fs::read_to_string(dir.join("app.txt")).is_ok_and(|t| t.lines().any(|l| l.trim() == "lights_when_off=on"))
}

/// Feature reports that make every zone black: effects back to the chip, one black static effect per zone, take over.
fn black(pid_5711: bool) -> Vec<[u8; 64]> {
    let packet = |bytes: &[u8]| {
        let mut p = [0u8; 64];
        p[0] = REPORT;
        p[1..=bytes.len()].copy_from_slice(bytes);
        p
    };
    let mut out = vec![packet(&[0x32, 0])];
    for zone in 0..if pid_5711 { 11u8 } else { 8 } {
        let register = if zone < 8 { 0x20 + zone } else { 0x90 + zone - 8 };
        let mut p = packet(&[register]);
        p[2..6].copy_from_slice(&(1u32 << zone).to_le_bytes());
        p[11] = 1; // static, brightness and colour stay 0
        out.push(p);
    }
    out.push(packet(&[0x28, 0xFF, if pid_5711 { 7 } else { 0 }]));
    out
}

/// True if a chip was found and took everything.
pub fn off() -> bool {
    let mut done = false;
    for path in interfaces() {
        let low = path.to_ascii_lowercase();
        if !CHIPS.iter().any(|c| low.contains(c)) {
            continue;
        }
        // SAFETY: plain Win32 calls; the handle is closed below, the reports are 64 bytes as the chip expects.
        unsafe {
            let Ok(h) = CreateFileW(&HSTRING::from(&path), GENERIC_WRITE.0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) else { continue };
            if is_light_control(h) {
                done |= black(low.contains("pid_5711")).iter().all(|p| HidD_SetFeature(h, p.as_ptr() as *const c_void, p.len() as u32));
            }
            let _ = CloseHandle(h);
        }
    }
    done
}

/// The chip has two HID parts; only the vendor page FF89 usage CC takes the lighting reports.
unsafe fn is_light_control(h: HANDLE) -> bool {
    let mut data = PHIDP_PREPARSED_DATA::default();
    if !HidD_GetPreparsedData(h, &mut data) {
        return false;
    }
    let mut caps = HIDP_CAPS::default();
    let _ = HidP_GetCaps(data, &mut caps);
    let _ = HidD_FreePreparsedData(data);
    (caps.UsagePage, caps.Usage, caps.FeatureReportByteLength) == (0xFF89, 0xCC, 64)
}

fn interfaces() -> Vec<String> {
    // SAFETY: the buffer has the length the size call asked for.
    unsafe {
        let guid = HidD_GetHidGuid();
        let mut len = 0u32;
        if CM_Get_Device_Interface_List_SizeW(&mut len, &guid, None, CM_GET_DEVICE_INTERFACE_LIST_PRESENT) != CR_SUCCESS {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        if CM_Get_Device_Interface_ListW(&guid, None, &mut buf, CM_GET_DEVICE_INTERFACE_LIST_PRESENT) != CR_SUCCESS {
            return Vec::new();
        }
        buf.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_zone_goes_black_then_applies() {
        let p = super::black(false);
        assert_eq!(p.len(), 10);
        assert!(p.iter().all(|p| p[0] == 0xCC));
        assert_eq!((p[1][1], p[8][1], p[8][2]), (0x20, 0x27, 0x80));
        assert!(p[1..9].iter().all(|p| p[11] == 1 && p[12..].iter().all(|b| *b == 0)), "no brightness, no colour");
        assert_eq!(p[9][..4], [0xCC, 0x28, 0xFF, 0]);
        assert_eq!(super::black(true).len(), 13);
    }
}
