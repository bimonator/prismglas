//! Running programs that also control fans or RGB, found by process name (services are processes too). No admin needed.

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::*;

const TABLE: &[(&str, &str)] = &[
    ("gcc.exe", "Gigabyte Control Center"),
    ("easytuneengineservice.exe", "Gigabyte Control Center"),
    ("rgbfusion.exe", "RGB Fusion"),
    ("fancontrol.exe", "Fan Control"),
    ("signalrgb.exe", "SignalRGB"),
    ("icue.exe", "iCUE"),
    ("msi.centralserver.exe", "MSI Center"),
    ("msi center.exe", "MSI Center"),
    ("armourycrate.service.exe", "Armoury Crate"),
];

pub(crate) fn names() -> Vec<String> {
    let mut v = Vec::new();
    // SAFETY: snapshot handle is closed below; `e` is initialised with its size as the API requires.
    unsafe {
        let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return v };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(s, &mut e).is_ok();
        while ok {
            let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            v.push(String::from_utf16_lossy(&e.szExeFile[..n]));
            ok = Process32NextW(s, &mut e).is_ok();
        }
        let _ = CloseHandle(s);
    }
    v
}

fn find(procs: &[String]) -> Vec<&'static str> {
    let mut out = Vec::new();
    for (exe, label) in TABLE {
        if !out.contains(label) && procs.iter().any(|p| p.eq_ignore_ascii_case(exe)) {
            out.push(*label);
        }
    }
    out
}

pub fn running() -> Vec<&'static str> {
    find(&names())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gigabyte_once_openrgb_ignored() {
        let p: Vec<String> = ["GCC.exe", "EasyTuneEngineService.exe", "OpenRGB.exe", "iCUE.exe"].map(String::from).into();
        assert_eq!(find(&p), ["Gigabyte Control Center", "iCUE"]);
    }
}
