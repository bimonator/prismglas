//! Minimal OpenRGB SDK wire format (little endian). Pure functions, no I/O.
//! Written from the public protocol description; we negotiate protocol version <= 3.

pub const MAX_PROTO: u32 = 3;

pub const PKT_CONTROLLER_COUNT: u32 = 0;
pub const PKT_CONTROLLER_DATA: u32 = 1;
pub const PKT_PROTOCOL_VERSION: u32 = 40;
pub const PKT_SET_CLIENT_NAME: u32 = 50;
pub const PKT_RESIZE_ZONE: u32 = 1000;
pub const PKT_UPDATE_LEDS: u32 = 1050;
pub const PKT_UPDATE_MODE: u32 = 1101;

pub const FLAG_SPEED: u32 = 1 << 0;
pub const FLAG_BRIGHTNESS: u32 = 1 << 4;
pub const FLAG_PER_LED: u32 = 1 << 5;
pub const FLAG_MODE_COLOR: u32 = 1 << 6;

pub const COLOR_MODE_PER_LED: u32 = 1;
pub const COLOR_MODE_SPECIFIC: u32 = 2;

pub type Color = [u8; 3];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mode {
    pub name: String,
    pub value: u32,
    pub flags: u32,
    pub speed_min: u32,
    pub speed_max: u32,
    pub brightness_min: u32,
    pub brightness_max: u32,
    pub colors_min: u32,
    pub colors_max: u32,
    pub speed: u32,
    pub brightness: u32,
    pub direction: u32,
    pub color_mode: u32,
    pub colors: Vec<Color>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Zone {
    pub name: String,
    /// 0 single, 1 linear, 2 matrix
    pub kind: u32,
    pub leds_min: u32,
    pub leds_max: u32,
    pub leds_count: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Led {
    pub name: String,
    pub value: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Controller {
    pub kind: u32,
    pub name: String,
    pub active_mode: u32,
    pub modes: Vec<Mode>,
    pub zones: Vec<Zone>,
    pub leds: Vec<Led>,
    /// Current LED colors (one per LED).
    pub colors: Vec<Color>,
}

pub fn packet(device: u32, id: u32, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(16 + payload.len());
    v.extend_from_slice(b"ORGB");
    v.extend_from_slice(&device.to_le_bytes());
    v.extend_from_slice(&id.to_le_bytes());
    v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    v.extend_from_slice(payload);
    v
}

/// Returns (device, id, payload size) of a 16-byte header.
pub fn parse_header(h: &[u8; 16]) -> Result<(u32, u32, u32), String> {
    if &h[0..4] != b"ORGB" {
        return Err("bad packet magic".into());
    }
    let u = |i: usize| u32::from_le_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]);
    Ok((u(4), u(8), u(12)))
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.p.checked_add(n).filter(|&e| e <= self.b.len());
        let end = end.ok_or("controller data truncated")?;
        let s = &self.b[self.p..end];
        self.p = end;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, String> {
        let s = self.take(2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    /// u16 length (incl. trailing NUL) + bytes.
    fn string(&mut self) -> Result<String, String> {
        let n = self.u16()? as usize;
        let s = self.take(n)?;
        let s = s.strip_suffix(&[0]).unwrap_or(s);
        Ok(String::from_utf8_lossy(s).into_owned())
    }
    fn color(&mut self) -> Result<Color, String> {
        let s = self.take(4)?;
        Ok([s[0], s[1], s[2]])
    }
}

/// Parse the payload of a REQUEST_CONTROLLER_DATA reply.
pub fn parse_controller(data: &[u8], proto: u32) -> Result<Controller, String> {
    let mut r = Reader { b: data, p: 0 };
    r.u32()?; // data size
    let kind = r.u32()?;
    let name = r.string()?;
    if proto >= 1 {
        r.string()?; // vendor
    }
    for _ in 0..4 {
        r.string()?; // description, version, serial, location
    }
    let num_modes = r.u16()? as usize;
    let active_mode = r.u32()?;
    let mut modes = Vec::with_capacity(num_modes);
    for _ in 0..num_modes {
        modes.push(parse_mode(&mut r, proto)?);
    }
    let mut zones = Vec::new();
    for _ in 0..r.u16()? {
        // zone: name, type, leds min/max/count, matrix blob
        let name = r.string()?;
        let (kind, leds_min, leds_max, leds_count) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
        let matrix = r.u16()? as usize;
        r.take(matrix)?;
        if proto >= 4 {
            return Err("protocol >= 4 not supported".into());
        }
        zones.push(Zone { name, kind, leds_min, leds_max, leds_count });
    }
    let mut leds = Vec::new();
    for _ in 0..r.u16()? {
        leds.push(Led { name: r.string()?, value: r.u32()? });
    }
    let n = r.u16()? as usize;
    let colors = (0..n).map(|_| r.color()).collect::<Result<Vec<_>, _>>()?;
    Ok(Controller { kind, name, active_mode, modes, zones, leds, colors })
}

fn parse_mode(r: &mut Reader, proto: u32) -> Result<Mode, String> {
    let mut m = Mode { name: r.string()?, value: r.u32()?, flags: r.u32()?, ..Mode::default() };
    m.speed_min = r.u32()?;
    m.speed_max = r.u32()?;
    if proto >= 3 {
        m.brightness_min = r.u32()?;
        m.brightness_max = r.u32()?;
    }
    m.colors_min = r.u32()?;
    m.colors_max = r.u32()?;
    m.speed = r.u32()?;
    if proto >= 3 {
        m.brightness = r.u32()?;
    }
    m.direction = r.u32()?;
    m.color_mode = r.u32()?;
    let n = r.u16()? as usize;
    m.colors = (0..n).map(|_| r.color()).collect::<Result<Vec<_>, _>>()?;
    Ok(m)
}

fn put_u16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn put_u32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn put_str(v: &mut Vec<u8>, s: &str) {
    put_u16(v, (s.len() + 1) as u16);
    v.extend_from_slice(s.as_bytes());
    v.push(0);
}
fn put_colors(v: &mut Vec<u8>, colors: &[Color]) {
    put_u16(v, colors.len() as u16);
    for c in colors {
        v.extend_from_slice(&[c[0], c[1], c[2], 0]);
    }
}

/// Payload of RGBCONTROLLER_UPDATEMODE: size, mode index, mode description.
pub fn update_mode_payload(index: u32, m: &Mode, proto: u32) -> Vec<u8> {
    let mut v = vec![0; 4];
    put_u32(&mut v, index);
    put_str(&mut v, &m.name);
    put_u32(&mut v, m.value);
    put_u32(&mut v, m.flags);
    put_u32(&mut v, m.speed_min);
    put_u32(&mut v, m.speed_max);
    if proto >= 3 {
        put_u32(&mut v, m.brightness_min);
        put_u32(&mut v, m.brightness_max);
    }
    put_u32(&mut v, m.colors_min);
    put_u32(&mut v, m.colors_max);
    put_u32(&mut v, m.speed);
    if proto >= 3 {
        put_u32(&mut v, m.brightness);
    }
    put_u32(&mut v, m.direction);
    put_u32(&mut v, m.color_mode);
    put_colors(&mut v, &m.colors);
    let n = v.len() as u32;
    v[0..4].copy_from_slice(&n.to_le_bytes());
    v
}

/// Payload of RGBCONTROLLER_RESIZEZONE: zone index, new LED count.
pub fn resize_zone_payload(zone: u32, count: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity(8);
    put_u32(&mut v, zone);
    put_u32(&mut v, count);
    v
}

/// Payload of RGBCONTROLLER_UPDATELEDS: size, color count, colors.
pub fn update_leds_payload(colors: &[Color]) -> Vec<u8> {
    let mut v = vec![0; 4];
    put_colors(&mut v, colors);
    let n = v.len() as u32;
    v[0..4].copy_from_slice(&n.to_le_bytes());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &mut Vec<u8>, t: &str) {
        put_str(v, t)
    }

    /// Hand-built controller reply (proto 3): 1 mode, 1 zone, 2 LEDs.
    fn sample() -> Vec<u8> {
        let mut v = vec![0; 4];
        put_u32(&mut v, 0); // motherboard
        s(&mut v, "Board");
        for t in ["Vendor", "Desc", "Ver", "Serial", "Loc"] {
            s(&mut v, t);
        }
        put_u16(&mut v, 1);
        put_u32(&mut v, 0);
        // mode
        s(&mut v, "Static");
        for x in [1, 0x51, 0, 100, 1, 9, 1, 1, 50, 7, 0, 2] {
            put_u32(&mut v, x);
        }
        put_colors(&mut v, &[[1, 2, 3]]);
        // zone
        put_u16(&mut v, 1);
        s(&mut v, "Z");
        for x in [1, 2, 2, 2] {
            put_u32(&mut v, x);
        }
        put_u16(&mut v, 0);
        // leds
        put_u16(&mut v, 2);
        for n in ["L0", "L1"] {
            s(&mut v, n);
            put_u32(&mut v, 0);
        }
        put_colors(&mut v, &[[10, 20, 30], [40, 50, 60]]);
        let n = v.len() as u32;
        v[0..4].copy_from_slice(&n.to_le_bytes());
        v
    }

    #[test]
    fn header_roundtrip() {
        let p = packet(2, 1101, &[9, 9]);
        assert_eq!(&p[..4], b"ORGB");
        let h: [u8; 16] = p[..16].try_into().unwrap();
        assert_eq!(parse_header(&h).unwrap(), (2, 1101, 2));
        assert!(parse_header(&[0; 16]).is_err());
    }

    #[test]
    fn parses_controller() {
        let c = parse_controller(&sample(), 3).unwrap();
        assert_eq!((c.kind, c.name.as_str()), (0, "Board"));
        let m = &c.modes[0];
        assert_eq!((m.name.as_str(), m.flags, m.speed_max, m.brightness_max), ("Static", 0x51, 100, 9));
        assert_eq!((m.colors_max, m.speed, m.brightness, m.color_mode), (1, 50, 7, 2));
        assert_eq!(m.colors, vec![[1, 2, 3]]);
        assert_eq!(c.colors, vec![[10, 20, 30], [40, 50, 60]]);
        assert_eq!(c.zones, vec![Zone { name: "Z".into(), kind: 1, leds_min: 2, leds_max: 2, leds_count: 2 }]);
        assert_eq!(c.leds.len(), 2);
        assert_eq!(c.leds[1].name, "L1");
    }

    #[test]
    fn resize_payload() {
        assert_eq!(resize_zone_payload(3, 24), [3, 0, 0, 0, 24, 0, 0, 0]);
    }

    #[test]
    fn truncated_is_error_not_panic() {
        let d = sample();
        for n in 0..d.len() {
            assert!(parse_controller(&d[..n], 3).is_err());
        }
    }

    #[test]
    fn mode_payload_matches_parser_layout() {
        let c = parse_controller(&sample(), 3).unwrap();
        let p = update_mode_payload(0, &c.modes[0], 3);
        assert_eq!(u32::from_le_bytes(p[0..4].try_into().unwrap()) as usize, p.len());
        assert_eq!(u32::from_le_bytes(p[4..8].try_into().unwrap()), 0);
        // after size+index the mode block parses identically
        let mut r = Reader { b: &p, p: 8 };
        assert_eq!(parse_mode(&mut r, 3).unwrap(), c.modes[0]);
        assert_eq!(r.p, p.len());
    }

    #[test]
    fn leds_payload() {
        let p = update_leds_payload(&[[1, 2, 3], [4, 5, 6]]);
        assert_eq!(p.len(), 4 + 2 + 8);
        assert_eq!(u32::from_le_bytes(p[0..4].try_into().unwrap()), 14);
        assert_eq!(&p[6..10], &[1, 2, 3, 0]);
    }
}
