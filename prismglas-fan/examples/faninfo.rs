//! READ-ONLY: prints chip, fan speeds and temperatures.
//! `faninfo [--json] [--modules <dir>]`  (needs PawnIO installed; may need an administrator shell)

use prismglas_fan::{FanHardware, FanReading};
use std::path::PathBuf;

fn json_row(r: &FanReading) -> String {
    let n = |o: Option<String>| o.unwrap_or_else(|| "null".into());
    format!(
        "{{\"id\":\"{}\",\"name\":\"{}\",\"rpm\":{},\"percent\":{},\"temp_c\":{}}}",
        r.id,
        r.name,
        n(r.rpm.map(|v| v.to_string())),
        n(r.percent.map(|v| v.to_string())),
        n(r.temp_c.map(|v| format!("{v:.1}")))
    )
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.iter().any(|a| a == "--json");
    let dir = args.iter().position(|a| a == "--modules").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let hw = match FanHardware::open(dir.as_deref()) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("ERROR: {}\nFEHLER: {}\n{e:?}", e.en(), e.de());
            std::process::exit(1);
        }
    };
    let rows = match hw.read_all() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("ERROR: {}\nFEHLER: {}\n{e:?}", e.en(), e.de());
            std::process::exit(1);
        }
    };
    if json {
        let list: Vec<String> = rows.iter().map(json_row).collect();
        println!("{{\"chip\":\"{}\",\"readings\":[{}]}}", hw.sio.info, list.join(","));
        return;
    }
    println!("Chip: {}", hw.sio.info);
    if let Err(e) = hw.cpu_read() {
        println!("CPU: {}  [{e:?}]", e.en());
    }
    for r in &rows {
        let mut s = format!("{:<6}", r.name);
        if let Some(v) = r.rpm {
            s += &format!(" {v:>5} rpm");
        }
        if let Some(v) = r.percent {
            s += &format!(" {v:>3} %");
        }
        if let Some(v) = r.temp_c {
            s += &format!(" {v:.1} C");
        }
        println!("{s}");
    }
}
