//! What the network card and the space card are based on, on this PC. Read-only.
fn main() {
    let n = prismglas_sys::network::read();
    println!("{n:?}\n  -> {:?}", n.dns.map(|d| prismglas_sys::network::dns_kind(d, n.vpn.is_some(), n.dns_near)));
    println!("game running: {:?}", prismglas_sys::games::running());
    for f in prismglas_sys::games::folders() {
        println!("games in {}", f.display());
    }
    let t = std::time::Instant::now();
    for (c, p) in prismglas_sys::space::scan(&prismglas_sys::stats::drives()).drives {
        println!("{c}: {:?} GB (windows, programs, games, pictures, files, temp, bin, rest)", p.map(|b| b >> 30));
    }
    println!("{:?}", t.elapsed());
}
