//! Cheap live numbers for the control center: processor load, network traffic, free space, the programs using the most memory.

use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetSystemTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

/// (idle, total) processor time since boot; the load is the change between two calls.
pub fn cpu_times() -> (u64, u64) {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: three FILETIMEs that outlive the call.
    if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
        return (0, 0);
    }
    let n = |f: FILETIME| u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime);
    (n(idle), n(kernel) + n(user)) // kernel time contains idle time
}

/// Bytes (received, sent) since boot over real, connected network adapters.
pub fn net_bytes() -> (u64, u64) {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: Windows allocates the table; it is read within its row count and freed once.
    unsafe {
        if GetIfTable2(&mut table).is_err() {
            return (0, 0);
        }
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        // Bit 0 = hardware interface: leaves out VPNs and the filter layers that count the same bytes again.
        let sum = rows.iter().filter(|r| r.InterfaceAndOperStatusFlags._bitfield & 1 != 0 && r.OperStatus == IfOperStatusUp).fold((0, 0), |a, r| (a.0 + r.InOctets, a.1 + r.OutOctets));
        FreeMibTable(table as *const _);
        sum
    }
}

/// Fixed drives: (letter, free bytes, size in bytes).
pub fn drives() -> Vec<(char, u64, u64)> {
    // SAFETY: plain query.
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .filter_map(|(_, c)| {
            let root = HSTRING::from(format!("{c}:\\"));
            let (mut free, mut total) = (0, 0);
            // SAFETY: NUL-terminated path, out values outlive the calls. 3 = DRIVE_FIXED.
            unsafe {
                if GetDriveTypeW(&root) != 3 {
                    return None;
                }
                GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None).ok()?;
            }
            Some((c, free, total))
        })
        .collect()
}

/// The `n` programs with the most memory in use, processes of the same name added up. Only those we may look into.
pub fn top_memory(n: usize) -> Vec<(String, u64)> {
    let mut sum = std::collections::HashMap::<String, u64>::new();
    // SAFETY: both handles are closed; the structures carry their size as the API requires.
    unsafe {
        let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Vec::new() };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(s, &mut e).is_ok();
        while ok {
            if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) {
                let mut m = PROCESS_MEMORY_COUNTERS::default();
                if GetProcessMemoryInfo(h, &mut m, size_of::<PROCESS_MEMORY_COUNTERS>() as u32).is_ok() {
                    let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                    let name = String::from_utf16_lossy(&e.szExeFile[..len]);
                    *sum.entry(name.trim_end_matches(".exe").to_string()).or_default() += m.WorkingSetSize as u64;
                }
                let _ = CloseHandle(h);
            }
            ok = Process32NextW(s, &mut e).is_ok();
        }
        let _ = CloseHandle(s);
    }
    let mut v: Vec<(String, u64)> = sum.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.truncate(n);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pc_answers() {
        let (idle, total) = cpu_times();
        assert!(total > 0 && idle <= total);
        assert!(drives().iter().any(|d| d.1 <= d.2 && d.2 > 0));
        let top = top_memory(3);
        assert!(!top.is_empty() && top.len() <= 3 && top[0].1 > 0);
    }
}
