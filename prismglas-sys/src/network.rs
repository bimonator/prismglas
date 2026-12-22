//! How this PC reaches the internet: adapter, VPN, DNS server and answer time.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use windows::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GetBestInterface, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, ICMP_ECHO_REPLY, IP_ADAPTER_ADDRESSES_LH};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6};

/// Only used to ask for the way out and for the answer time.
const FAR: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Net {
    pub adapter: String,
    pub wifi: bool,
    /// The traffic goes through a VPN, with its name.
    pub vpn: Option<String>,
    pub dns: Option<IpAddr>,
    /// Milliseconds there and back; `None` = no answer.
    pub ping: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dns {
    /// The own router, which passes on to the internet provider.
    Router,
    Vpn,
    /// Known company; true = says it keeps no personal logs.
    Known(&'static str, bool),
    Other,
}

pub fn dns_kind(ip: IpAddr, vpn: bool) -> Dns {
    let local = match ip {
        IpAddr::V4(a) => a.is_private() || a.is_link_local() || a.is_loopback() || (a.octets()[0] == 100 && a.octets()[1] & 0xC0 == 64),
        IpAddr::V6(a) => a.segments()[0] & 0xFE00 == 0xFC00 || a.segments()[0] & 0xFFC0 == 0xFE80 || a.is_loopback(),
    };
    let t = ip.to_string();
    let known = |list: &[&str]| list.iter().any(|p| t.starts_with(p));
    match () {
        _ if local => if vpn { Dns::Vpn } else { Dns::Router },
        _ if known(&["1.1.1.", "1.0.0.", "2606:4700:4700:"]) => Dns::Known("Cloudflare", true),
        _ if known(&["9.9.9.", "149.112.112.", "2620:fe::"]) => Dns::Known("Quad9", true),
        _ if known(&["194.242.2.", "2a07:e340::"]) => Dns::Known("Mullvad", true),
        _ if known(&["94.140.14.", "94.140.15.", "2a10:50c0:"]) => Dns::Known("AdGuard", true),
        _ if known(&["8.8.8.8", "8.8.4.4", "2001:4860:4860:"]) => Dns::Known("Google", false),
        _ if known(&["208.67.222.", "208.67.220."]) => Dns::Known("OpenDNS", false),
        _ => Dns::Other,
    }
}

/// Name of the VPN behind an adapter, if it is one.
fn vpn_name(name: &str, description: &str, if_type: u32) -> Option<String> {
    let t = format!("{name} {description}").to_ascii_lowercase();
    for (key, label) in [("mullvad", "Mullvad"), ("nord", "NordVPN"), ("proton", "Proton VPN"), ("tailscale", "Tailscale"), ("surfshark", "Surfshark"), ("expressvpn", "ExpressVPN"), ("cloudflare", "Cloudflare WARP"), ("wireguard", "WireGuard"), ("openvpn", "OpenVPN")] {
        if t.contains(key) {
            return Some(label.into());
        }
    }
    // 23 = PPP, 131 = tunnel: what Windows' own VPN and unknown programs use.
    (matches!(if_type, 23 | 131) || ["wintun", "tap-windows", "vpn"].iter().any(|k| t.contains(k))).then(|| name.to_string())
}

pub fn read() -> Net {
    let mut best = 0u32;
    // SAFETY: plain query with an out value.
    if unsafe { GetBestInterface(u32::from_ne_bytes(FAR.octets()), &mut best) } != 0 {
        return Net::default();
    }
    let mut len = 32 * 1024u32;
    let mut out = Net::default();
    for _ in 0..3 {
        let mut buf = vec![0u64; len as usize / 8 + 1]; // u64: the structures need that alignment
        // SAFETY: the list lives in `buf`, every pointer in it is checked and only read while `buf` exists.
        unsafe {
            let first = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            match GetAdaptersAddresses(AF_UNSPEC.0 as u32, GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST, None, Some(first), &mut len) {
                0 => {}
                111 => continue, // buffer too small, `len` now says how much
                _ => return out,
            }
            let mut a = first;
            while let Some(x) = a.as_ref() {
                if x.Anonymous1.Anonymous.IfIndex == best {
                    out.adapter = x.FriendlyName.to_string().unwrap_or_default();
                    out.wifi = x.IfType == 71;
                    out.vpn = vpn_name(&out.adapter, &x.Description.to_string().unwrap_or_default(), x.IfType);
                    out.dns = x.FirstDnsServerAddress.as_ref().and_then(|d| ip(d.Address.lpSockaddr));
                }
                a = x.Next;
            }
        }
        break;
    }
    out.ping = ping();
    out
}

unsafe fn ip(a: *const SOCKADDR) -> Option<IpAddr> {
    match a.as_ref()?.sa_family {
        AF_INET => Some(Ipv4Addr::from((*a.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr.to_ne_bytes()).into()),
        AF_INET6 => Some(Ipv6Addr::from((*a.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte).into()),
        _ => None,
    }
}

/// Best of three.
fn ping() -> Option<u32> {
    // SAFETY: the reply buffer is larger than one reply plus the data, the handle is closed.
    unsafe {
        let h = IcmpCreateFile().ok()?;
        let data = [0u8; 8];
        let mut best = None;
        for _ in 0..3 {
            let mut reply = [0u64; 16];
            let n = IcmpSendEcho(h, u32::from_ne_bytes(FAR.octets()), data.as_ptr().cast(), 8, None, reply.as_mut_ptr().cast(), 128, 400);
            let r = &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>();
            if n == 0 || r.Status != 0 {
                continue;
            }
            best = Some(best.map_or(r.RoundTripTime, |b: u32| b.min(r.RoundTripTime)));
        }
        let _ = IcmpCloseHandle(h);
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_answers_names() {
        let k = |s: &str, vpn| dns_kind(s.parse().unwrap(), vpn);
        assert_eq!((k("192.168.178.1", false), k("10.64.0.1", true), k("fe80::1", false)), (Dns::Router, Dns::Vpn, Dns::Router));
        assert_eq!((k("9.9.9.9", false), k("8.8.8.8", true), k("62.1.1.1", false)), (Dns::Known("Quad9", true), Dns::Known("Google", false), Dns::Other));
    }

    #[test]
    fn vpn_adapters() {
        assert_eq!(vpn_name("Mullvad", "Mullvad Tunnel", 53).as_deref(), Some("Mullvad"));
        assert_eq!(vpn_name("Work", "WAN Miniport", 23).as_deref(), Some("Work"));
        assert_eq!(vpn_name("Ethernet", "Realtek Gaming 2.5GbE Family Controller", 6), None);
    }
}
