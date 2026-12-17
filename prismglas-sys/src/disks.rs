//! Physical disks without admin: `\\.\PhysicalDriveN` opened with access 0, only property queries (no serial number read).

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Disk {
    pub index: u32,
    pub model: String,
    pub firmware: String,
    pub size: u64,
    pub letters: Vec<char>,
    pub usb: bool,
    pub ssd: bool,
    /// 100 - percentage used (NVMe only).
    pub health: Option<u8>,
    pub temp: Option<i32>,
    pub hours: Option<u64>,
    /// Bytes written (NVMe only).
    pub written: Option<u64>,
    pub spare: Option<u8>,
    pub warning: bool,
}

const IOCTL_QUERY: u32 = 0x002D_1400; // IOCTL_STORAGE_QUERY_PROPERTY
const IOCTL_GEOMETRY_EX: u32 = 0x0007_00A0;
const IOCTL_EXTENTS: u32 = 0x0056_0000; // IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS
const P_DEVICE: u32 = 0;
const P_SEEK: u32 = 7;
const P_PROTO: u32 = 50;
const P_TEMP: u32 = 52;
const BUS_USB: u32 = 7;
const BUS_NVME: u32 = 17;
const LOG_LEN: usize = 512;

struct H(HANDLE);

impl Drop for H {
    fn drop(&mut self) {
        // SAFETY: handle came from CreateFileW and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn open(path: &str) -> Option<H> {
    let w: Vec<u16> = path.encode_utf16().chain([0]).collect();
    // SAFETY: `w` is NUL terminated and outlives the call; access 0 = no data access, only IOCTL queries.
    unsafe { CreateFileW(PCWSTR(w.as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None) }.ok().map(H)
}

/// Returns the number of bytes the driver wrote into `out`, clamped to its length.
fn ioctl(h: &H, code: u32, inp: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut got = 0u32;
    // SAFETY: both slices are valid for their stated lengths for the whole call.
    unsafe { DeviceIoControl(h.0, code, Some(inp.as_ptr().cast()), inp.len() as u32, Some(out.as_mut_ptr().cast()), out.len() as u32, Some(&mut got), None) }.ok()?;
    Some((got as usize).min(out.len()))
}

fn query(h: &H, id: u32, extra: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut q = [0u8; 8].to_vec(); // PropertyId, QueryType = standard (0)
    q[..4].copy_from_slice(&id.to_le_bytes());
    q.extend_from_slice(if extra.is_empty() { &[0u8; 4] } else { extra });
    ioctl(h, IOCTL_QUERY, &q, out)
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o.checked_add(4)?)?.try_into().ok()?))
}

fn u128_at(b: &[u8], o: usize) -> Option<u64> {
    let v = u128::from_le_bytes(b.get(o..o.checked_add(16)?)?.try_into().ok()?);
    Some(u64::try_from(v).unwrap_or(u64::MAX))
}

/// NUL terminated ASCII at the offset stored in the descriptor.
fn text_at(b: &[u8], field: usize) -> String {
    let o = match u32_at(b, field) {
        Some(o) if o != 0 => o as usize,
        _ => return String::new(),
    };
    let s = b.get(o..).unwrap_or(&[]);
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..n]).trim().to_string()
}

#[derive(Debug, PartialEq)]
pub struct Nvme {
    pub warn: u8,
    pub temp: Option<i32>,
    pub spare: u8,
    pub threshold: u8,
    pub used: u8,
    pub written: Option<u64>,
    pub hours: Option<u64>,
}

/// NVMe SMART / health log page (log 2), starting at byte 0 of the log.
pub fn parse_nvme(b: &[u8]) -> Option<Nvme> {
    let k = u16::from_le_bytes([*b.get(1)?, *b.get(2)?]);
    Some(Nvme {
        warn: *b.first()?,
        temp: (k != 0).then(|| k as i32 - 273),
        spare: *b.get(3)?,
        threshold: *b.get(4)?,
        used: *b.get(5)?,
        written: u128_at(b, 48).map(|u| u.saturating_mul(512_000)),
        hours: u128_at(b, 128),
    })
}

fn build(index: u32) -> Option<Disk> {
    let h = open(&format!("\\\\.\\PhysicalDrive{index}"))?;
    let mut d = Disk { index, ..Default::default() };
    let mut buf = [0u8; 1024];
    let n = query(&h, P_DEVICE, &[], &mut buf)?;
    let b = &buf[..n];
    let bus = u32_at(b, 28).unwrap_or(0);
    d.model = format!("{} {}", text_at(b, 12), text_at(b, 16)).trim().to_string();
    d.firmware = text_at(b, 20);
    d.usb = bus == BUS_USB;
    let mut g = [0u8; 64];
    if let Some(n) = ioctl(&h, IOCTL_GEOMETRY_EX, &[], &mut g) {
        d.size = g.get(24..n.min(32)).and_then(|s| s.try_into().ok()).map_or(0, u64::from_le_bytes);
    }
    let mut s = [0u8; 16];
    d.ssd = bus == BUS_NVME || (query(&h, P_SEEK, &[], &mut s).is_some_and(|n| n > 8) && s[8] == 0);
    if bus == BUS_NVME {
        // ProtocolType nvme(3), DataType log page(2), log id 2, sub 0, data offset 40, length 512.
        let mut x = [0u8; 40];
        for (i, v) in [3u32, 2, 2, 0, 40, LOG_LEN as u32].iter().enumerate() {
            x[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        let mut out = [0u8; 48 + LOG_LEN];
        if let Some(n) = query(&h, P_PROTO, &x, &mut out) {
            if let Some(v) = out.get(48..n).and_then(parse_nvme) {
                d.health = Some(100u8.saturating_sub(v.used));
                d.temp = v.temp;
                d.hours = v.hours;
                d.written = v.written;
                d.spare = Some(v.spare);
                d.warning = v.warn != 0 || v.spare < v.threshold;
            }
        }
    } else if !d.usb {
        // Info 0 of the temperature descriptor: Temperature (i16) at 24 + 2.
        let mut t = [0u8; 64];
        if let Some(n) = query(&h, P_TEMP, &[], &mut t) {
            let cnt = t.get(12..14).map_or(0, |c| u16::from_le_bytes([c[0], c[1]]));
            d.temp = (cnt > 0 && n >= 28).then(|| i16::from_le_bytes([t[26], t[27]]) as i32).filter(|&c| c > 0 && c < 150);
        }
    }
    Some(d)
}

fn letters(disks: &mut [Disk]) {
    for i in 0..26u32 {
        let c = (b'A' + i as u8) as char;
        let Some(h) = open(&format!("\\\\.\\{c}:")) else { continue };
        let mut e = [0u8; 256];
        let Some(n) = ioctl(&h, IOCTL_EXTENTS, &[], &mut e) else { continue };
        let cnt = u32_at(&e[..n], 0).unwrap_or(0) as usize;
        for k in 0..cnt.min(8) {
            if let Some(num) = u32_at(&e[..n], 8 + k * 24) {
                if let Some(d) = disks.iter_mut().find(|d| d.index == num) {
                    if !d.letters.contains(&c) {
                        d.letters.push(c);
                    }
                }
            }
        }
    }
}

pub fn list() -> Vec<Disk> {
    let mut v: Vec<Disk> = (0..32).filter_map(build).collect();
    letters(&mut v);
    v.sort_by_key(|d| d.index);
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    fn log() -> Vec<u8> {
        let mut b = vec![0u8; 512];
        b[1..3].copy_from_slice(&316u16.to_le_bytes());
        b[3] = 100;
        b[4] = 5;
        b[5] = 16;
        b[48..52].copy_from_slice(&1000u32.to_le_bytes());
        b[128..132].copy_from_slice(&4606u32.to_le_bytes());
        b
    }
    #[test]
    fn full() {
        let v = parse_nvme(&log()).unwrap();
        assert_eq!((v.temp, v.used, v.hours, v.written), (Some(43), 16, Some(4606), Some(512_000_000)));
    }
    #[test]
    fn truncated() {
        let b = log();
        assert!(parse_nvme(&b[..5]).is_none());
        let v = parse_nvme(&b[..64]).unwrap();
        assert_eq!((v.hours, v.written.is_some()), (None, true));
        assert!(parse_nvme(&[]).is_none());
    }
    #[test]
    fn huge_counter_saturates() {
        let mut b = log();
        b[48..64].fill(0xFF);
        assert_eq!(parse_nvme(&b).unwrap().written, Some(u64::MAX));
    }
}
