//! What used the processor and the memory over the last days, per program. The tray program writes it down while the PC is on,
//! the app only reads. Stays on this PC, 30 days, one small text file.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::{CloseHandle, HWND, STATUS_INFO_LENGTH_MISMATCH};
use windows::Win32::Security::WinTrust::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{GetCurrentThread, OpenProcess, QueryFullProcessImageNameW, SetThreadPriority, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, THREAD_MODE_BACKGROUND_BEGIN};

const EVERY: Duration = Duration::from_secs(30);
/// Samples between two writes: 5 minutes, that is the most a crash can lose.
const SAVE: u32 = 10;
pub const DAYS: i64 = 30;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Use {
    /// Processor time in seconds, over all cores.
    pub cpu: f64,
    /// Memory in MB added up over the samples, and the most at once.
    pub mem: f64,
    pub peak: u32,
    /// Samples in which it was running.
    pub seen: u32,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Day {
    /// Days since 1970.
    pub day: i64,
    /// Samples while the PC was on.
    pub seen: u32,
    pub apps: HashMap<String, Use>,
}

/// One program over a span of days.
#[derive(Clone, Debug, PartialEq)]
pub struct Total {
    pub name: String,
    pub cpu: f64,
    /// Part of the processor time of all programs together, 0..1.
    pub share: f32,
    /// Average while it was running, in MB.
    pub mem: u32,
    pub peak: u32,
    /// Part of the time the PC was on, 0..1.
    pub with_pc: f32,
    pub path: String,
}

/// Days since 1970 of a calendar date (Howard Hinnant's days_from_civil).
fn day_number(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

pub fn today() -> i64 {
    // SAFETY: no arguments.
    let t = unsafe { GetLocalTime() };
    day_number(i64::from(t.wYear), i64::from(t.wMonth), i64::from(t.wDay))
}

/// `day=<number>|<samples>`, then `app=<name>|<cpu>|<mem>|<peak>|<samples>|<path>` for each program of it. Bad lines are skipped.
pub fn parse(text: &str) -> Vec<Day> {
    let mut out: Vec<Day> = Vec::new();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let f: Vec<&str> = v.split('|').collect();
        match (k, &f[..], out.last_mut()) {
            ("day", [d, n], _) => {
                if let (Ok(day), Ok(seen)) = (d.parse(), n.parse()) {
                    out.push(Day { day, seen, apps: HashMap::new() });
                }
            }
            ("app", [name, cpu, mem, peak, seen, path], Some(d)) => {
                let num = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0);
                if let (Some(cpu), Some(mem), Ok(peak), Ok(seen)) = (num(cpu), num(mem), peak.parse(), seen.parse()) {
                    d.apps.insert(name.to_string(), Use { cpu, mem, peak, seen, path: path.to_string() });
                }
            }
            _ => {}
        }
    }
    out
}

fn text(days: &[Day]) -> String {
    let mut o = String::new();
    for d in days {
        o += &format!("day={}|{}\n", d.day, d.seen);
        // Hundreds of helpers do next to nothing: they would only make the file big.
        for (n, u) in d.apps.iter().filter(|(_, u)| u.cpu >= 2.0 || u.peak >= 80) {
            o += &format!("app={n}|{:.1}|{:.0}|{}|{}|{}\n", u.cpu, u.mem, u.peak, u.seen, u.path);
        }
    }
    o
}

pub fn load(file: &Path) -> Vec<Day> {
    std::fs::read_to_string(file).map(|t| parse(&t)).unwrap_or_default()
}

/// The last `days` days up to `today`, the hungriest first.
pub fn totals(all: &[Day], today: i64, days: i64) -> Vec<Total> {
    let (mut sum, mut seen) = (HashMap::<&str, Use>::new(), 0u32);
    for d in all.iter().filter(|d| d.day > today - days && d.day <= today) {
        seen += d.seen;
        for (n, u) in &d.apps {
            let s = sum.entry(n).or_default();
            (s.cpu, s.mem, s.seen, s.peak) = (s.cpu + u.cpu, s.mem + u.mem, s.seen + u.seen, s.peak.max(u.peak));
            if !u.path.is_empty() {
                s.path.clone_from(&u.path);
            }
        }
    }
    let cpu: f64 = sum.values().map(|u| u.cpu).sum();
    let mut v: Vec<Total> = sum
        .into_iter()
        .map(|(n, u)| Total {
            name: n.into(),
            cpu: u.cpu,
            share: if cpu > 0.0 { (u.cpu / cpu) as f32 } else { 0.0 },
            mem: (u.mem / f64::from(u.seen.max(1))) as u32,
            peak: u.peak,
            with_pc: u.seen as f32 / seen.max(1) as f32,
            path: u.path,
        })
        .collect();
    v.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then_with(|| a.name.cmp(&b.name)));
    v
}

/// Samples of the PC in this span: 30 s each.
pub fn hours(all: &[Day], today: i64, days: i64) -> f32 {
    all.iter().filter(|d| d.day > today - days && d.day <= today).map(|d| d.seen).sum::<u32>() as f32 * EVERY.as_secs_f32() / 3600.0
}

struct Proc {
    pid: usize,
    born: i64,
    name: String,
    /// 100 ns
    cpu: i64,
    /// Bytes that belong to it alone, as the Task Manager shows them.
    mem: i64,
}

/// All processes with one question to Windows, also those of the system. No handles, a few milliseconds.
fn processes() -> Vec<Proc> {
    let mut buf: Vec<u64> = vec![0; 128 * 1024];
    let mut need = 0u32;
    loop {
        // SAFETY: the buffer is as long as said, and aligned for the 64-bit fields in it.
        let r = unsafe { NtQuerySystemInformation(SystemProcessInformation, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut need) };
        if r == STATUS_INFO_LENGTH_MISMATCH && buf.len() < 8 << 20 {
            buf = vec![0; (need as usize / 8 + 16 * 1024).max(buf.len() * 2)];
            continue;
        }
        if r.is_err() {
            return Vec::new();
        }
        break;
    }
    let base = buf.as_ptr().cast::<u8>();
    let (len, mut at, mut out) = (buf.len() * 8, 0usize, Vec::new());
    // Layout of SYSTEM_PROCESS_INFORMATION on 64-bit Windows, 256 bytes before its threads.
    while at + 256 <= len {
        // SAFETY: `at` stays inside the buffer (checked above); reads are unaligned-safe. The name lies in the same buffer.
        unsafe {
            let p = base.add(at);
            let i64_at = |o: usize| p.add(o).cast::<i64>().read_unaligned();
            let (chars, name) = (p.add(56).cast::<u16>().read_unaligned() as usize / 2, p.add(64).cast::<*const u16>().read_unaligned());
            let pid = p.add(80).cast::<usize>().read_unaligned();
            let start = (name as usize).wrapping_sub(base as usize);
            if pid != 0 {
                let name = if !name.is_null() && start < len && start + chars * 2 <= len { String::from_utf16_lossy(std::slice::from_raw_parts(name, chars)) } else { "System".into() };
                out.push(Proc { pid, born: i64_at(32), name: clean(name.strip_suffix(".exe").unwrap_or(&name)), cpu: i64_at(40) + i64_at(48), mem: i64_at(8) });
            }
            let next = p.cast::<u32>().read_unaligned() as usize;
            if next == 0 {
                break;
            }
            at += next;
        }
    }
    out
}

/// `|` and line breaks would break the file.
fn clean(s: &str) -> String {
    s.chars().filter(|c| *c != '|' && !c.is_control()).collect()
}

fn path_of(pid: usize) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    // SAFETY: the handle is closed; the buffer is as long as said.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid as u32).ok()?;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(h);
        r.ok()?;
    }
    Some(clean(&String::from_utf16_lossy(&buf[..n as usize])))
}

/// Adds one sample to the day. `old` = processor time per process (id, birth) at the sample before.
fn add(day: &mut Day, now: &[Proc], old: &HashMap<(usize, i64), i64>, path: impl Fn(usize) -> Option<String>) {
    day.seen += 1;
    let mut mem = HashMap::<&str, i64>::new();
    for p in now {
        *mem.entry(&p.name).or_default() += p.mem;
        // New since the last sample: everything it used so far belongs to it.
        let used = (p.cpu - old.get(&(p.pid, p.born)).copied().unwrap_or(0)).max(0) as f64 / 1e7;
        let u = day.apps.entry(p.name.clone()).or_default();
        u.cpu += used;
        if u.path.is_empty() && used > 0.1 {
            u.path = path(p.pid).unwrap_or_default();
        }
    }
    for (n, m) in mem {
        let mb = (m >> 20).max(0) as u32;
        if let Some(u) = day.apps.get_mut(n) {
            (u.mem, u.peak, u.seen) = (u.mem + f64::from(mb), u.peak.max(mb), u.seen + 1);
        }
    }
}

/// Runs for good, one sample every 30 s with the lowest priority. `wanted` = the user's switch.
pub fn record(file: &Path, wanted: impl Fn() -> bool) {
    // SAFETY: only this thread.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
    let mut days = load(file);
    let mut old: Option<HashMap<(usize, i64), i64>> = None;
    let (mut n, mut saved) = (0u32, file.is_file());
    loop {
        if wanted() {
            let now = processes();
            // The first look only sets the mark: what ran before was not watched.
            if let Some(old) = &old {
                if saved && !file.is_file() {
                    (days, saved) = (Vec::new(), false); // the user deleted it
                }
                let t = today();
                if days.last().is_none_or(|d| d.day != t) {
                    days.retain(|d| d.day > t - DAYS && d.day < t);
                    days.push(Day { day: t, ..Day::default() });
                }
                if let Some(d) = days.last_mut() {
                    add(d, &now, old, path_of);
                }
                n += 1;
                // Soon the first time, so that there is something to see.
                if n % SAVE == 0 || !saved {
                    let tmp = file.with_extension("tmp");
                    saved |= file.parent().is_none_or(|p| std::fs::create_dir_all(p).is_ok()) && std::fs::write(&tmp, text(&days)).is_ok() && std::fs::rename(&tmp, file).is_ok();
                }
            }
            old = Some(now.iter().map(|p| ((p.pid, p.born), p.cpu)).collect());
        } else {
            old = None;
        }
        std::thread::sleep(EVERY);
    }
}

/// The file carries a valid signature of its maker. Offline: no question to the internet.
pub fn signed(path: &str) -> bool {
    let name = HSTRING::from(path);
    let mut f = WINTRUST_FILE_INFO { cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(name.as_ptr()), ..Default::default() };
    let mut d = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut f },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        ..Default::default()
    };
    let mut id = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: both structures and the path outlive the two calls; the second one frees what the first one kept.
    unsafe {
        let ok = WinVerifyTrust(HWND::default(), &mut id, (&raw mut d).cast()) == 0;
        d.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(HWND::default(), &mut id, (&raw mut d).cast());
        ok
    }
}

/// Somewhere programs do not normally live: the folder for downloads or for temporary files.
pub fn odd_place(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.contains(r"\downloads\") || p.contains(r"\temp\") || p.contains(r"\$recycle.bin\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!((day_number(1970, 1, 1), day_number(2000, 3, 1), day_number(2026, 12, 24)), (0, 11_017, 20_811));
        assert_eq!(day_number(2027, 1, 1) - day_number(2026, 12, 31), 1);
    }

    #[test]
    fn samples_add_up() {
        let p = |pid, name: &str, cpu: i64, mem: i64| Proc { pid, born: 1, name: name.into(), cpu: cpu * 10_000_000, mem: mem << 20 };
        let mut d = Day { day: 5, ..Day::default() };
        let old = HashMap::from([((1, 1), 10 * 10_000_000)]);
        add(&mut d, &[p(1, "game", 40, 1000), p(2, "game", 6, 200), p(3, "idle", 0, 10)], &old, |id| Some(format!("C:\\{id}.exe")));
        let g = &d.apps["game"];
        assert_eq!((g.cpu, g.mem, g.peak, g.seen, g.path.as_str()), (36.0, 1200.0, 1200, 1, r"C:\1.exe"), "two processes, one program");
        assert_eq!(d.apps["idle"].path, "", "not asked for");
        // An id used again by a new process does not count backwards.
        add(&mut d, &[p(1, "game", 2, 1000)], &HashMap::from([((1, 0), 99 * 10_000_000)]), |_| None);
        assert_eq!((d.apps["game"].cpu, d.apps["game"].seen, d.seen), (38.0, 2, 2));
        let back = parse(&text(&[d.clone()]));
        assert_eq!((back.len(), back[0].apps.len(), &back[0].apps["game"]), (1, 1, &d.apps["game"]), "the idle one is left out");
    }

    #[test]
    fn spans_and_broken_lines() {
        let t = "app=lost|1|1|1|1|\nday=x|1\nday=10|100\napp=A|30|1000|50|10|C:\\a.exe\napp=B|NaN|1|1|1|\napp=short|1\nday=16|100\napp=A|10|3000|90|10|\napp=C|60|100|20|100|\n";
        let d = parse(t);
        assert_eq!((d.len(), d[0].apps.len(), d[1].apps.len()), (2, 1, 2));
        let week = totals(&d, 17, 7);
        assert_eq!(week.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["C", "A"]);
        assert_eq!((week[1].mem, week[1].peak, week[0].with_pc), (300, 90, 1.0));
        let month = totals(&d, 17, 30);
        assert_eq!((month[1].cpu, month[1].mem, month[1].path.as_str(), month[1].with_pc), (40.0, 200, r"C:\a.exe", 0.1));
        assert!((month[1].share - 0.4).abs() < 1e-6 && totals(&d, 17, 1).is_empty());
    }

    #[test]
    fn this_pc() {
        let v = processes();
        let me = std::process::id() as usize;
        let own = v.iter().find(|p| p.pid == me).expect("this test runs");
        assert!(own.name.starts_with("prismglas_sys") && own.mem > 0 && v.len() > 20, "{}", own.name);
        assert!(path_of(me).unwrap().to_ascii_lowercase().ends_with(".exe"));
        assert!(!signed(&path_of(me).unwrap()) && !signed(r"C:\no\such.exe"));
        assert!(odd_place(r"C:\Users\x\Downloads\a.exe") && !odd_place(r"C:\Program Files\a.exe"));
    }
}
