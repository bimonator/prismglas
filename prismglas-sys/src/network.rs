//! How this PC reaches the internet: adapter, VPN, DNS server and answer time.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use windows::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GetBestInterfaceEx, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, ICMP_ECHO_REPLY, IP_ADAPTER_ADDRESSES_LH};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, IN6_ADDR, IN6_ADDR_0, IN_ADDR, IN_ADDR_0, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6};

/// Only used to ask for the way out and for the answer time.
const FAR: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);
/// For connections without IPv4.
const FAR6: Ipv6Addr = Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Net {
    /// Name of the adapter that leads out, empty = no connection.
    pub adapter: String,
    /// How the PC itself is connected, also below a VPN.
    pub link: Link,
    pub router: Option<IpAddr>,
    /// The traffic goes through a VPN, with its name.
    pub vpn: Option<String>,
    pub dns: Option<IpAddr>,
    /// The DNS server sits in the router or in the same network.
    pub dns_near: Near,
    /// Milliseconds there and back; `None` = no answer.
    pub ping: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Link {
    #[default]
    Cable,
    Wifi,
    Mobile,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Near {
    #[default]
    No,
    Router,
    Network,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dns {
    /// The own router, which passes on to the internet provider.
    Router,
    /// Another device at home or in the company, like a Pi-hole.
    Network,
    Vpn,
    /// Known service; true = says it keeps no personal logs.
    Known(&'static str, bool),
    Other,
}

pub fn dns_kind(ip: IpAddr, vpn: bool, near: Near) -> Dns {
    let local = match ip {
        IpAddr::V4(a) => a.is_private() || a.is_link_local() || a.is_loopback() || (a.octets()[0] == 100 && a.octets()[1] & 0xC0 == 64),
        IpAddr::V6(a) => a.segments()[0] & 0xFE00 == 0xFC00 || a.segments()[0] & 0xFFC0 == 0xFE80 || a.is_loopback(),
    };
    let t = ip.to_string();
    let known = |list: &[&str]| list.iter().any(|p| t.starts_with(p));
    match () {
        // A service that also has the address of the router in front (some boards do that) is still the router.
        _ if near == Near::Router => Dns::Router,
        _ if local && vpn && near == Near::No => Dns::Vpn,
        _ if local && near == Near::Network => Dns::Network,
        _ if local => Dns::Router,
        _ if known(&["1.1.1.", "1.0.0.", "2606:4700:4700:"]) => Dns::Known("Cloudflare", true),
        _ if known(&["9.9.9.", "149.112.112.", "2620:fe::"]) => Dns::Known("Quad9", true),
        _ if known(&["194.242.2.", "2a07:e340::"]) => Dns::Known("Mullvad", true),
        _ if known(&["94.140.14.", "94.140.15.", "2a10:50c0:"]) => Dns::Known("AdGuard", true),
        _ if known(&["86.54.11.", "2a13:1001::86:54:11:"]) => Dns::Known("DNS4EU", true),
        _ if known(&["76.76.2.", "76.76.10.", "2606:1a40:"]) => Dns::Known("Control D", true),
        _ if known(&["176.9.93.198", "176.9.1.117", "2a01:4f8:151:34aa::198", "2a01:4f8:141:316d::117"]) => Dns::Known("dnsforge", true),
        _ if known(&["5.9.164.112", "2a01:4f8:251:554::2"]) => Dns::Known("Digitalcourage", true),
        _ if known(&["45.90.28.", "45.90.30.", "2a07:a8c0:", "2a07:a8c1:"]) => Dns::Known("NextDNS", true),
        _ if known(&["185.228.168.", "185.228.169.", "2a0d:2a00:"]) => Dns::Known("CleanBrowsing", false),
        _ if known(&["8.8.8.8", "8.8.4.4", "2001:4860:4860:"]) => Dns::Known("Google", false),
        _ if known(&["208.67.222.", "208.67.220.", "2620:119:35:", "2620:119:53:"]) => Dns::Known("OpenDNS", false),
        _ => Dns::Other,
    }
}

/// Name of the VPN behind an adapter, if it is one.
fn vpn_name(name: &str, description: &str, if_type: u32) -> Option<String> {
    let t = format!("{name} {description}").to_ascii_lowercase();
    for (key, label) in [("mullvad", "Mullvad"), ("nord", "NordVPN"), ("proton", "Proton VPN"), ("tailscale", "Tailscale"), ("surfshark", "Surfshark"), ("expressvpn", "ExpressVPN"), ("cloudflare", "Cloudflare WARP"), ("cyberghost", "CyberGhost"), ("windscribe", "Windscribe"), ("private internet access", "Private Internet Access"), ("mozilla", "Mozilla VPN"), ("anyconnect", "Cisco"), ("fortinet", "FortiClient"), ("pangp", "GlobalProtect"), ("zerotier", "ZeroTier"), ("wireguard", "WireGuard"), ("openvpn", "OpenVPN")] {
        if t.contains(key) {
            return Some(label.into());
        }
    }
    // 23 = PPP, 131 = tunnel: what Windows' own VPN and unknown programs use.
    (matches!(if_type, 23 | 131) || ["wintun", "tap-windows", "vpn"].iter().any(|k| t.contains(k))).then(|| name.to_string())
}

/// Index of the adapter that leads out, `None` = no way out. With IPv4 if there is some.
fn best() -> Option<u32> {
    let v4 = SOCKADDR_IN { sin_family: AF_INET, sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: u32::from_ne_bytes(FAR.octets()) } }, ..Default::default() };
    let v6 = SOCKADDR_IN6 { sin6_family: AF_INET6, sin6_addr: IN6_ADDR { u: IN6_ADDR_0 { Byte: FAR6.octets() } }, ..Default::default() };
    [(&raw const v4).cast::<SOCKADDR>(), (&raw const v6).cast::<SOCKADDR>()].into_iter().find_map(|a| {
        let mut i = 0u32;
        // SAFETY: each address has the size its family says and outlives the call.
        (unsafe { GetBestInterfaceEx(a, &mut i) } == 0 && i != 0).then_some(i)
    })
}

/// Both in one home network: the first 24 bits (IPv4) or 64 bits (IPv6) are the same.
fn same_net(a: IpAddr, b: IpAddr) -> bool {
    match (a, b) {
        (IpAddr::V4(a), IpAddr::V4(b)) => a.octets()[..3] == b.octets()[..3],
        (IpAddr::V6(a), IpAddr::V6(b)) => a.segments()[..4] == b.segments()[..4],
        _ => false,
    }
}

/// Routers often announce themselves as DNS server with another address than the one they route with.
fn near(dns: IpAddr, gates: &[IpAddr], own: &[IpAddr]) -> Near {
    match dns {
        _ if gates.contains(&dns) => Near::Router,
        // IPv6 of the own home network: nobody but the router hands out such a server.
        IpAddr::V6(_) if own.iter().any(|o| same_net(*o, dns)) => Near::Router,
        _ if own.iter().any(|o| same_net(*o, dns)) => Near::Network,
        _ => Near::No,
    }
}

pub fn read() -> Net {
    let Some(best) = best() else { return Net::default() };
    let mut len = 32 * 1024u32;
    let mut out = Net::default();
    for _ in 0..3 {
        let mut buf = vec![0u64; len as usize / 8 + 1]; // u64: the structures need that alignment
        // SAFETY: the lists live in `buf`, every pointer in them is checked and only read while `buf` exists.
        unsafe {
            let first = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            match GetAdaptersAddresses(AF_UNSPEC.0 as u32, GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST, None, Some(first), &mut len) {
                0 => {}
                111 => continue, // buffer too small, `len` now says how much
                _ => return out,
            }
            let (mut a, mut way, mut real) = (first, None, None);
            while let Some(x) = a.as_ref() {
                let (name, about) = (x.FriendlyName.to_string().unwrap_or_default(), x.Description.to_string().unwrap_or_default());
                let vpn = vpn_name(&name, &about, x.IfType);
                if x.Anonymous1.Anonymous.IfIndex == best || x.Ipv6IfIndex == best {
                    out.adapter = name;
                    out.vpn = vpn.clone();
                    way = Some(x);
                }
                // What the VPN itself runs over: an adapter that is up and has a router.
                if vpn.is_none() && x.OperStatus == IfOperStatusUp && !x.FirstGatewayAddress.is_null() && real.is_none() {
                    real = Some(x);
                }
                a = x.Next;
            }
            let Some(way) = way else { break };
            let real = if out.vpn.is_some() { real } else { Some(way) };
            let (mut gates, mut own) = (Vec::new(), Vec::new());
            if let Some(x) = real {
                out.link = match x.IfType {
                    71 => Link::Wifi,
                    243 | 244 => Link::Mobile,
                    _ => Link::Cable,
                };
                let mut g = x.FirstGatewayAddress;
                while let Some(n) = g.as_ref() {
                    gates.extend(ip(n.Address.lpSockaddr));
                    g = n.Next;
                }
                let mut u = x.FirstUnicastAddress;
                while let Some(n) = u.as_ref() {
                    own.extend(ip(n.Address.lpSockaddr));
                    u = n.Next;
                }
            }
            out.router = gates.iter().find(|g| g.is_ipv4()).or(gates.first()).copied();
            out.dns = way.FirstDnsServerAddress.as_ref().and_then(|d| ip(d.Address.lpSockaddr));
            out.dns_near = out.dns.map_or(Near::No, |d| near(d, &gates, &own));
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
        let k = |s: &str, vpn| dns_kind(s.parse().unwrap(), vpn, Near::No);
        assert_eq!((k("192.168.178.1", false), k("10.64.0.1", true), k("fe80::1", false)), (Dns::Router, Dns::Vpn, Dns::Router));
        assert_eq!((k("9.9.9.9", false), k("8.8.8.8", true), k("62.1.1.1", false)), (Dns::Known("Quad9", true), Dns::Known("Google", false), Dns::Other));
    }

    #[test]
    fn who_is_the_dns_server() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let (gates, own) = ([ip("192.168.178.1"), ip("fe80::1")], [ip("192.168.178.20"), ip("2003:e1:2:3::20"), ip("fe80::20")]);
        let kind = |s: &str, vpn| dns_kind(ip(s), vpn, near(ip(s), &gates, &own));
        assert_eq!((kind("192.168.178.1", false), kind("2003:e1:2:3::1", false)), (Dns::Router, Dns::Router));
        assert_eq!((kind("192.168.178.5", false), kind("192.168.178.5", true)), (Dns::Network, Dns::Network), "a Pi-hole");
        assert_eq!((kind("10.64.0.1", true), kind("86.54.11.1", false)), (Dns::Vpn, Dns::Known("DNS4EU", true)));
    }

    #[test]
    fn vpn_adapters() {
        assert_eq!(vpn_name("Mullvad", "Mullvad Tunnel", 53).as_deref(), Some("Mullvad"));
        assert_eq!(vpn_name("Work", "WAN Miniport", 23).as_deref(), Some("Work"));
        assert_eq!(vpn_name("Ethernet", "Realtek Gaming 2.5GbE Family Controller", 6), None);
    }
}
