//! What the BIOS writes down about the hardware (SMBIOS): memory speed and whether this is a laptop.

use windows::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ram {
    /// "DDR4", empty if the BIOS does not say.
    pub kind: &'static str,
    pub sticks: u32,
    /// Speed now and the speed the sticks are sold with, in the MHz printed on the box.
    pub now: u32,
    pub rated: u32,
}

impl Ram {
    /// XMP / EXPO is on (or not needed): the sticks run as fast as they were bought.
    pub fn full_speed(&self) -> bool {
        self.now * 100 >= self.rated * 97
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bios {
    pub ram: Option<Ram>,
    pub laptop: bool,
}

pub fn read() -> Bios {
    // SAFETY: first call asks for the size, the second fills a buffer of that size.
    let raw = unsafe {
        let n = GetSystemFirmwareTable(RSMB, 0, None);
        let mut b = vec![0u8; n as usize];
        let n = GetSystemFirmwareTable(RSMB, 0, Some(&mut b));
        b.truncate(n as usize);
        b
    };
    parse(raw.get(8..).unwrap_or_default()) // 8 bytes header of Windows
}

/// Common speeds, for the number inside names like `CMK32GX4M2E3200C16`.
const SPEEDS: [u32; 24] = [2133, 2400, 2666, 2800, 2933, 3000, 3200, 3333, 3466, 3600, 3733, 3866, 4000, 4266, 4400, 4800, 5200, 5600, 6000, 6400, 6800, 7200, 7600, 8000];

fn speed_in_name(name: &str) -> u32 {
    name.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).find(|n| SPEEDS.contains(n)).unwrap_or(0)
}

fn parse(mut t: &[u8]) -> Bios {
    let mut out = Bios::default();
    let mut ram = Ram::default();
    while t.len() >= 4 && t[1] >= 4 && t.len() >= t[1] as usize {
        let (kind, len) = (t[0], t[1] as usize);
        let (s, text) = t.split_at(len);
        let end = text.windows(2).position(|w| w == [0, 0]).map_or(text.len(), |i| i + 2);
        let word = |o: usize| s.get(o..o + 2).map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]])));
        let string = |o: usize| match s.get(o) {
            Some(&n) if n > 0 => text[..end].split(|b| *b == 0).nth(n as usize - 1).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default(),
            _ => String::new(),
        };
        match kind {
            3 => out.laptop = matches!(s.get(5).map(|c| c & 0x7F), Some(8..=10 | 14 | 30..=32)),
            17 if word(0x0C) != 0 => {
                ram.sticks += 1;
                ram.kind = match s.get(0x12) {
                    Some(24) => "DDR3",
                    Some(26) => "DDR4",
                    Some(30) => "LPDDR4",
                    Some(34) => "DDR5",
                    Some(35) => "LPDDR5",
                    _ => "",
                };
                let (max, now) = (word(0x15), word(0x20));
                let now = if now == 0 || now == 0xFFFF { max } else { now };
                // The slowest stick sets the pace.
                ram.now = if ram.sticks == 1 { now } else { ram.now.min(now) };
                ram.rated = ram.rated.max(if max == 0xFFFF { 0 } else { max }).max(speed_in_name(&string(0x1A))).max(now);
            }
            127 => break,
            _ => {}
        }
        t = &text[end..];
    }
    out.ram = (ram.now > 0).then_some(ram);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stick(max: u16, now: u16) -> Vec<u8> {
        let mut s = vec![0u8; 0x28];
        (s[0], s[1], s[0x12], s[0x1A]) = (17, 0x28, 26, 2);
        s[0x0C..0x0E].copy_from_slice(&16384u16.to_le_bytes());
        s[0x15..0x17].copy_from_slice(&max.to_le_bytes());
        s[0x20..0x22].copy_from_slice(&now.to_le_bytes());
        s.extend(b"Corsair\0CMK32GX4M2E3200C16\0\0");
        s
    }

    #[test]
    fn memory_and_case() {
        let case = |c| [vec![3, 9, 0, 0, 0, c, 0, 0, 0], vec![0, 0]].concat();
        let on = parse(&[case(3), stick(2133, 3200), stick(2133, 3200)].concat());
        assert_eq!(on.ram, Some(Ram { kind: "DDR4", sticks: 2, now: 3200, rated: 3200 }));
        assert!(on.ram.unwrap().full_speed() && !on.laptop);
        let off = parse(&[case(10), stick(2133, 2133)].concat());
        assert!(!off.ram.unwrap().full_speed() && off.laptop);
        assert_eq!(parse(&[17, 200, 0]), Bios::default(), "cut off table");
    }
}
