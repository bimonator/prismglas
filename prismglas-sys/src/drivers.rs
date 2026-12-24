//! Board info, installed non-Microsoft drivers, Windows Update driver search/install, vendor links.

use windows::core::{Interface, BSTR, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, VARIANT_BOOL};
use windows::Win32::System::Com::*;
use windows::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Registry::*;
use windows::Win32::System::UpdateAgent::*;

#[derive(Debug, Clone, Default)]
pub struct Board {
    pub maker: String,
    pub model: String,
    pub bios: String,
    pub bios_date: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Graphics,
    Audio,
    Network,
    Bluetooth,
    Chipset,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Driver {
    pub class: Class,
    pub name: String,
    pub maker: String,
    pub version: String,
    /// YYYY-MM-DD
    pub date: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub id: String,
    pub title: String,
    pub date: String,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fail {
    Offline,
    /// Windows Update disabled by policy or service.
    Blocked,
    Other(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Done {
    Ok,
    Reboot,
}

// ---- registry ----

pub(crate) fn reg_str(root: HKEY, path: &str, name: &str) -> Option<String> {
    let p: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let n: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut bytes = 0u32;
    // SAFETY: NUL terminated wide strings outlive both calls; the second call gets a buffer of exactly the size the first reported.
    unsafe {
        RegGetValueW(root, PCWSTR(p.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_REG_SZ, None, None, Some(&mut bytes)).ok().ok()?;
        let mut buf = vec![0u16; bytes as usize / 2 + 1];
        let mut cap = (buf.len() * 2) as u32;
        RegGetValueW(root, PCWSTR(p.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut cap)).ok().ok()?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]).trim().to_string())
    }
}

/// Processor name as the BIOS reports it, installed and free memory in bytes, minutes since the last start.
pub fn machine() -> (String, u64, u64, u64) {
    let cpu = reg_str(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_default();
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: `m` carries its size as the API requires.
    let _ = unsafe { GlobalMemoryStatusEx(&mut m) };
    // SAFETY: no arguments.
    let up = unsafe { GetTickCount64() } / 60_000;
    (cpu.trim().into(), m.ullTotalPhys, m.ullAvailPhys, up)
}

pub fn board() -> Board {
    let g = |n| reg_str(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\BIOS", n).unwrap_or_default();
    Board { maker: g("BaseBoardManufacturer"), model: g("BaseBoardProduct"), bios: g("BIOSVersion"), bios_date: reg_date(&g("BIOSReleaseDate").replace('/', "-")) }
}

/// Registry `M-D-YYYY` to `YYYY-MM-DD`; anything else is returned unchanged.
pub fn reg_date(s: &str) -> String {
    let p: Vec<u32> = s.split('-').filter_map(|x| x.trim().parse().ok()).collect();
    match p[..] {
        [m @ 1..=12, d @ 1..=31, y @ 1..=9999] if s.split('-').count() == 3 => format!("{y:04}-{m:02}-{d:02}"),
        _ => s.to_string(),
    }
}

// ---- installed drivers ----

fn dev_prop(set: HDEVINFO, d: &SP_DEVINFO_DATA, prop: SETUP_DI_REGISTRY_PROPERTY) -> Option<String> {
    let mut buf = [0u8; 512];
    // SAFETY: `d` was filled by SetupDiEnumDeviceInfo for `set`; `buf` is valid for its length.
    unsafe { SetupDiGetDeviceRegistryPropertyW(set, d, prop, None, Some(&mut buf), None) }.ok()?;
    let u: Vec<u16> = buf.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|&c| c != 0).collect();
    Some(String::from_utf16_lossy(&u))
}

fn class_of(name: &str) -> Option<Class> {
    Some(match name.to_ascii_lowercase().as_str() {
        "display" => Class::Graphics,
        "media" => Class::Audio,
        "net" => Class::Network,
        "bluetooth" => Class::Bluetooth,
        "system" => Class::Chipset,
        _ => return None,
    })
}

/// Drops identical entries, sorted by class. Of the system class only the chipset of Intel and AMD stays (one line per version),
/// the rest are helpers of other programs.
pub fn merge(v: Vec<Driver>) -> Vec<Driver> {
    let mut out: Vec<Driver> = Vec::new();
    for mut d in v {
        if d.class == Class::Chipset {
            let maker = d.maker.to_ascii_lowercase();
            let Some(who) = ["Intel", "AMD", "Advanced Micro Devices"].into_iter().find(|w| maker.starts_with(&w.to_ascii_lowercase())) else { continue };
            d.name = format!("{} chipset", if who == "Intel" { who } else { "AMD" });
        }
        if out.iter().any(|o| o.class == d.class && o.name == d.name && o.version == d.version) {
            continue;
        }
        out.push(d);
    }
    out.sort_by_key(|d| d.class as u8);
    out
}

pub fn installed() -> Vec<Driver> {
    let mut v = Vec::new();
    // SAFETY: the device set is destroyed below; SP_DEVINFO_DATA has its size set before each enumeration call.
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_ALLCLASSES) else { return v };
        let mut i = 0;
        loop {
            let mut d = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInfo(set, i, &mut d).is_err() {
                break;
            }
            i += 1;
            let Some(class) = dev_prop(set, &d, SPDRP_CLASS).and_then(|c| class_of(&c)) else { continue };
            let Some(key) = dev_prop(set, &d, SPDRP_DRIVER) else { continue };
            let path = format!(r"SYSTEM\CurrentControlSet\Control\Class\{key}");
            let g = |n| reg_str(HKEY_LOCAL_MACHINE, &path, n).unwrap_or_default();
            let maker = g("ProviderName");
            if maker.is_empty() || maker.to_ascii_lowercase().contains("microsoft") {
                continue;
            }
            let name = g("DriverDesc");
            if name.is_empty() {
                continue;
            }
            v.push(Driver { class, name, maker, version: g("DriverVersion"), date: reg_date(&g("DriverDate")) });
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    merge(v)
}

// ---- Windows Update ----

pub fn is_guid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() })
}

pub fn fail(hr: i32) -> Fail {
    match hr as u32 {
        0x80072EE2 | 0x80072EE7 | 0x80072EFD | 0x80072EFE | 0x80072F78 | 0x8024402C | 0x80244010 | 0x80244016 | 0x802440CE => Fail::Offline,
        0x80070422 | 0x8024001E | 0x80240437 | 0x8024500C | 0x80245003 => Fail::Blocked,
        _ => Fail::Other(hr),
    }
}

/// OLE automation DATE (days since 1899-12-30) to `YYYY-MM-DD`.
pub fn ole_date(d: f64) -> String {
    if !d.is_finite() || !(1.0..2_958_466.0).contains(&d) {
        return String::new();
    }
    let z = d.floor() as i64 - 25569 + 719_468; // days since 0000-03-01
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{m:02}-{day:02}", yoe + era * 400 + i64::from(m <= 2))
}

/// Balances CoInitializeEx. If another mode is already active on this thread it is used as is.
struct Com(bool);

impl Com {
    fn new() -> Result<Com, Fail> {
        // SAFETY: plain COM init for this thread; undone in Drop only when it succeeded.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            Ok(Com(true))
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Com(false))
        } else {
            Err(fail(hr.0))
        }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful CoInitializeEx in `new`; all COM objects are dropped before (callers nest them inside).
            unsafe { CoUninitialize() };
        }
    }
}

fn e(x: windows::core::Error) -> Fail {
    fail(x.code().0)
}

fn found(session: &IUpdateSession) -> Result<IUpdateCollection, Fail> {
    // SAFETY: COM calls on live interfaces from this thread.
    unsafe {
        let s = session.CreateUpdateSearcher().map_err(e)?;
        s.Search(&BSTR::from("IsInstalled=0 and IsHidden=0 and Type='Driver'")).map_err(e)?.Updates().map_err(e)
    }
}

fn session() -> Result<IUpdateSession, Fail> {
    // SAFETY: COM is initialised by the caller.
    unsafe { CoCreateInstance(&UpdateSession, None, CLSCTX_INPROC_SERVER) }.map_err(e)
}

fn id_of(u: &IUpdate) -> Result<String, Fail> {
    // SAFETY: COM calls on live interfaces.
    unsafe { Ok(u.Identity().map_err(e)?.UpdateID().map_err(e)?.to_string()) }
}

fn list_updates() -> Result<Vec<Update>, Fail> {
    let c = found(&session()?)?;
    let mut v = Vec::new();
    // SAFETY: COM calls on live interfaces; index is within Count.
    unsafe {
        for i in 0..c.Count().map_err(e)? {
            let u = c.get_Item(i).map_err(e)?;
            let size = u.MaxDownloadSize().map(|d| d.Anonymous2.Lo64).unwrap_or(0);
            // The device's own name says more than "Apple, Inc. USBDevice Driver Update (552.0.0.0)".
            let model = u.cast::<IWindowsDriverUpdate>().and_then(|d| d.DriverModel()).map(|t| t.to_string()).unwrap_or_default();
            let title = if model.trim().is_empty() { u.Title().map(|t| t.to_string()).unwrap_or_default() } else { model };
            v.push(Update { id: id_of(&u)?, title, date: ole_date(u.LastDeploymentChangeTime().unwrap_or(0.0)), size });
        }
    }
    Ok(v)
}

/// Blocking; may take a while and needs a connection.
pub fn search() -> Result<Vec<Update>, Fail> {
    let _c = Com::new()?;
    list_updates()
}

fn run_install(ids: &[String]) -> Result<Done, Fail> {
    let s = session()?;
    let all = found(&s)?;
    // SAFETY: COM calls on live interfaces; indices are within Count.
    unsafe {
        let pick: IUpdateCollection = CoCreateInstance(&UpdateCollection, None, CLSCTX_INPROC_SERVER).map_err(e)?;
        for i in 0..all.Count().map_err(e)? {
            let u = all.get_Item(i).map_err(e)?;
            let id = id_of(&u)?;
            if ids.iter().any(|x| x.eq_ignore_ascii_case(&id)) {
                if u.EulaAccepted().map_err(e)? == VARIANT_BOOL(0) {
                    u.AcceptEula().map_err(e)?;
                }
                pick.Add(&u).map_err(e)?;
            }
        }
        if pick.Count().map_err(e)? == 0 {
            return Err(Fail::Other(0x80240024u32 as i32)); // WU_E_NO_UPDATE
        }
        let dl = s.CreateUpdateDownloader().map_err(e)?;
        dl.SetUpdates(&pick).map_err(e)?;
        let r = dl.Download().map_err(e)?;
        // OperationResultCode: 2 = done, 3 = done with errors, 4 = failed, 5 = aborted.
        if !matches!(r.ResultCode().map_err(e)?.0, 2 | 3) {
            return Err(fail(r.HResult().unwrap_or(-1)));
        }
        let inst = s.CreateUpdateInstaller().map_err(e)?;
        inst.SetUpdates(&pick).map_err(e)?;
        let r = inst.Install().map_err(e)?;
        if r.ResultCode().map_err(e)?.0 != 2 {
            return Err(fail(r.HResult().unwrap_or(-1)));
        }
        Ok(if r.RebootRequired().map_err(e)? != VARIANT_BOOL(0) { Done::Reboot } else { Done::Ok })
    }
}

/// Needs an elevated process. Never reboots.
pub fn install(ids: &[String]) -> Result<Done, Fail> {
    if ids.is_empty() || !ids.iter().all(|i| is_guid(i)) {
        return Err(Fail::Other(0x80070057u32 as i32)); // E_INVALIDARG
    }
    let _c = Com::new()?;
    run_install(ids)
}

// ---- links ----

pub fn pct(s: &str) -> String {
    s.bytes().fold(String::new(), |mut o, b| {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
        o
    })
}

pub fn support_url(b: &Board) -> String {
    let m = pct(&b.model);
    let maker = b.maker.to_ascii_lowercase();
    if maker.contains("gigabyte") {
        format!("https://www.gigabyte.com/Search?kw={m}")
    } else if maker.contains("asus") {
        format!("https://www.asus.com/searchresult?searchType=support&searchKey={m}")
    } else if maker.contains("micro-star") || maker.contains("msi") {
        format!("https://www.msi.com/search/{m}")
    } else if maker.contains("asrock") {
        format!("https://www.asrock.com/search/?q={m}")
    } else {
        format!("https://www.bing.com/search?q={}", pct(&format!("{} {} drivers", b.maker, b.model)))
    }
}

/// (year, month)
pub fn today() -> (i32, i32) {
    // SAFETY: no arguments.
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    (i32::from(t.wYear), i32::from(t.wMonth))
}

/// The page with the BIOS versions of exactly this board. `None` = no known pattern (ready-made PCs, laptops, other makers).
pub fn bios_url(b: &Board) -> Option<String> {
    let maker = b.maker.to_ascii_lowercase();
    // "PRO B760-P DDR4 II (MS-7D98)": the part in brackets is not in the address.
    let model = b.model.split('(').next().unwrap_or_default().trim();
    if model.is_empty() {
        return None;
    }
    let dashes = pct(&model.split_whitespace().collect::<Vec<_>>().join("-"));
    if maker.contains("gigabyte") {
        // shortcut: revision 1.0, the boards themselves mostly say "x.x". Later ones are listed on the same page.
        Some(format!("https://www.gigabyte.com/Motherboard/{dashes}-rev-10/support#support-dl-bios"))
    } else if maker.contains("asus") {
        Some(format!("https://www.asus.com/supportonly/{}/helpdesk_bios/", pct(&model.to_ascii_lowercase())))
    } else if maker.contains("micro-star") || maker.contains("msi") {
        Some(format!("https://www.msi.com/Motherboard/{dashes}/support#bios"))
    } else if maker.contains("asrock") {
        let amd = machine().0.to_ascii_lowercase().contains("amd");
        Some(format!("https://www.asrock.com/mb/{}/{}/index.asp#BIOS", if amd { "AMD" } else { "Intel" }, pct(model)))
    } else {
        None
    }
}

/// Name of the update tool inside the BIOS.
pub fn flash_tool(b: &Board) -> &'static str {
    let maker = b.maker.to_ascii_lowercase();
    match () {
        _ if maker.contains("gigabyte") => "Q-Flash",
        _ if maker.contains("asus") => "EZ Flash",
        _ if maker.contains("micro-star") || maker.contains("msi") => "M-Flash",
        _ if maker.contains("asrock") => "Instant Flash",
        _ => "BIOS Update",
    }
}

/// Where a driver comes from: (whose site, address). Everything without a page of its own is on the board maker's.
pub fn source(d: &Driver, b: &Board) -> (String, String) {
    let maker = d.maker.to_ascii_lowercase();
    let (site, url) = match d.class {
        _ if maker.contains("nvidia") => ("nvidia.com", "https://www.nvidia.com/en-us/drivers/"),
        Class::Chipset if maker.contains("intel") => ("intel.com", "https://www.intel.com/content/www/us/en/download/19347/chipset-inf-utility.html"),
        _ if maker.contains("intel") => ("intel.com", "https://www.intel.com/content/www/us/en/download-center/home.html"),
        _ if maker.starts_with("amd") || maker.contains("advanced micro") => ("amd.com", "https://www.amd.com/en/support/download/drivers.html"),
        Class::Network if maker.contains("realtek") => ("realtek.com", "https://www.realtek.com/Download/List?cate_id=584"),
        _ if maker.contains("logitech") => ("logitech.com", "https://support.logi.com/"),
        _ if maker.contains("wireguard") => ("wireguard.com", "https://www.wireguard.com/install/"),
        _ => {
            let url = support_url(b);
            return (url.trim_start_matches("https://www.").split('/').next().unwrap_or_default().into(), url);
        }
    };
    (site.into(), url.into())
}

pub fn gpu_url(name: &str) -> Option<&'static str> {
    let n = name.to_ascii_lowercase();
    if n.contains("nvidia") || n.contains("geforce") {
        Some("https://www.nvidia.com/Download/index.aspx")
    } else if n.contains("amd") || n.contains("radeon") {
        Some("https://www.amd.com/en/support")
    } else if n.contains("intel") {
        Some("https://www.intel.com/content/www/us/en/download-center/home.html")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(class: Class, name: &str, maker: &str, ver: &str) -> Driver {
        Driver { class, name: name.into(), maker: maker.into(), version: ver.into(), date: String::new() }
    }
    #[test]
    fn guid() {
        assert!(is_guid("0123abcd-0123-ABCD-0123-0123456789ab"));
        assert!(!is_guid("0123abcd-0123-ABCD-0123-0123456789a"));
        assert!(!is_guid("0123abcd-0123-ABCD-0123-0123456789ag"));
        assert!(!is_guid("0123abcd_0123-ABCD-0123-0123456789ab"));
        assert!(!is_guid("é123abcd-0123-ABCD-0123-0123456789ab"));
        assert_eq!(install(&["x".into()]), Err(Fail::Other(0x80070057u32 as i32)));
    }
    #[test]
    fn dates() {
        assert_eq!(ole_date(44197.5), "2021-01-01");
        assert_eq!(ole_date(25569.0), "1970-01-01");
        assert_eq!(ole_date(0.0), "");
        assert_eq!(ole_date(f64::NAN), "");
        assert_eq!(reg_date("12-5-2023"), "2023-12-05");
        assert_eq!(reg_date("garbage"), "garbage");
        assert_eq!(reg_date("13-1-2023"), "13-1-2023");
    }
    #[test]
    fn urls() {
        assert_eq!(pct("B650 AORUS/é"), "B650%20AORUS%2F%C3%A9");
        let b = Board { maker: "Gigabyte Technology Co., Ltd.".into(), model: "B650 GAMING X".into(), ..Default::default() };
        assert_eq!(support_url(&b), "https://www.gigabyte.com/Search?kw=B650%20GAMING%20X");
        let bios = |maker: &str, model: &str| bios_url(&Board { maker: maker.into(), model: model.into(), ..Default::default() });
        assert_eq!(bios("Gigabyte Technology Co., Ltd.", "B760 GAMING X DDR4").unwrap(), "https://www.gigabyte.com/Motherboard/B760-GAMING-X-DDR4-rev-10/support#support-dl-bios");
        assert_eq!(bios("ASUSTeK COMPUTER INC.", "TUF GAMING B760-PLUS WIFI D4").unwrap(), "https://www.asus.com/supportonly/tuf%20gaming%20b760-plus%20wifi%20d4/helpdesk_bios/");
        assert_eq!(bios("Micro-Star International Co., Ltd.", "PRO B760-P DDR4 II (MS-7D98)").unwrap(), "https://www.msi.com/Motherboard/PRO-B760-P-DDR4-II/support#bios");
        assert_eq!((bios("LENOVO", "LNVNB161216"), bios("ASUS", "")), (None, None));
        assert!(bios("Gigabyte", "X\" & calc/../é").unwrap().bytes().all(|c| c.is_ascii_alphanumeric() || b":/.-_%#~".contains(&c)), "nothing of the name can leave its place");
        let o = Board { maker: "Foo".into(), model: "X&Y".into(), ..Default::default() };
        assert_eq!(support_url(&o), "https://www.bing.com/search?q=Foo%20X%26Y%20drivers");
        assert!(gpu_url("NVIDIA GeForce RTX 4070").is_some() && gpu_url("Matrox").is_none());
    }
    #[test]
    fn merging() {
        let v = merge(vec![
            d(Class::Chipset, "A", "AMD", "1"),
            d(Class::Chipset, "B", "AMD", "1"),
            d(Class::Chipset, "C", "AMD", "2"),
            d(Class::Audio, "Realtek", "Realtek", "6"),
            d(Class::Audio, "Realtek", "Realtek", "6"),
        ]);
        assert_eq!(v.len(), 3);
    }
    #[test]
    fn mapping() {
        assert_eq!(fail(0x80072EE7u32 as i32), Fail::Offline);
        assert_eq!(fail(0x80070422u32 as i32), Fail::Blocked);
        assert_eq!(fail(5), Fail::Other(5));
    }

    #[test]
    fn every_driver_has_a_site() {
        let b = Board { maker: "Gigabyte Technology Co., Ltd.".into(), model: "B760 GAMING X".into(), bios: String::new(), bios_date: String::new() };
        let d = |class, maker: &str| Driver { class, name: String::new(), maker: maker.into(), version: String::new(), date: String::new() };
        let site = |class, maker| source(&d(class, maker), &b).0;
        assert_eq!([site(Class::Chipset, "INTEL"), site(Class::Chipset, "AMD"), site(Class::Audio, "NVIDIA Corporation"), site(Class::Network, "Realtek")], ["intel.com", "amd.com", "nvidia.com", "realtek.com"]);
        assert_eq!(site(Class::Audio, "Realtek Semiconductor Corp."), "gigabyte.com", "board makers tune the sound driver");
    }
}
