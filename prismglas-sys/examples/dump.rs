use prismglas_sys::{disks, drivers, rivals};
use std::time::Instant;

fn main() {
    for d in disks::list() {
        println!("{d:?}");
    }
    let b = drivers::board();
    println!("{b:?}\n{}", drivers::support_url(&b));
    let t = Instant::now();
    let v = drivers::installed();
    println!("drivers: {} in {:?}", v.len(), t.elapsed());
    for d in &v {
        println!("{d:?} {:?}", drivers::gpu_url(&d.name));
    }
    println!("rivals: {:?}", rivals::running());
    if std::env::args().any(|a| a == "updates") {
        println!("{:?}", drivers::search());
    }
}
