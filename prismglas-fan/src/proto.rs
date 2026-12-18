//! Line protocol of the pipe `\\.\pipe\PrismglasFan`: one request line, one answer line per connection, at most 4096 bytes.
//!   request  `get`  |  `set <fans.json text in one line>`
//!   answer   `ok|<version>|<run|wait|unsupported>|<temp>|<error de>|<error en>|<fan1,rpm,pct;fan2,...>|<fans.json>`  |  `err|<text>`
//! Everything that comes in is validated here; anything odd gives `None` / `Err` and changes nothing.

use crate::control::FanStatus;
use crate::state::FanState;

pub const PIPE_NAME: &str = r"\\.\pipe\PrismglasFan";
pub const MAX_LINE: usize = 4096;
const MAX_FANS: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Hw {
    /// Driver / chip not opened yet.
    #[default]
    Wait,
    Run,
    /// No supported fan chip on this board.
    Unsupported,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub version: String,
    pub hw: Hw,
    pub temp: Option<f32>,
    pub error: Option<(String, String)>,
    pub fans: Vec<FanStatus>,
    pub state: FanState,
}

#[derive(Debug, PartialEq)]
pub enum Request {
    Get,
    Set(FanState),
}

fn clean(s: &str, max: usize) -> String {
    s.chars().map(|c| if c.is_control() || c == '|' || c == ';' { ' ' } else { c }).take(max).collect()
}

pub fn parse_request(line: &str) -> Result<Request, &'static str> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.len() > MAX_LINE {
        return Err("too long");
    }
    if line == "get" {
        return Ok(Request::Get);
    }
    let text = line.strip_prefix("set ").ok_or("unknown request")?;
    FanState::parse_strict(text).map(Request::Set).ok_or("invalid fan settings")
}

pub fn encode_set(s: &FanState) -> String {
    format!("set {}", s.to_text().trim_end())
}

pub fn err_line(msg: &str) -> String {
    format!("err|{}", clean(msg, 200))
}

pub fn encode_answer(a: &Answer) -> String {
    let hw = match a.hw {
        Hw::Wait => "wait",
        Hw::Run => "run",
        Hw::Unsupported => "unsupported",
    };
    let (de, en) = a.error.as_ref().map_or((String::new(), String::new()), |(d, e)| (clean(d, 300), clean(e, 300)));
    let fans: Vec<String> = a.fans.iter().take(MAX_FANS).map(|f| format!("{},{},{}", clean(&f.id, 24).replace(',', " "), f.rpm.map_or(String::new(), |v| v.to_string()), f.percent.map_or(String::new(), |v| v.to_string()))).collect();
    let temp = a.temp.map_or(String::new(), |t| format!("{t:.1}"));
    format!("ok|{}|{hw}|{temp}|{de}|{en}|{}|{}", clean(&a.version, 16), fans.join(";"), a.state.to_text().trim_end())
}

fn num<T: std::str::FromStr + PartialOrd>(s: &str, lo: T, hi: T) -> Option<Option<T>> {
    if s.is_empty() {
        return Some(None);
    }
    let v = s.parse::<T>().ok()?;
    (v >= lo && v <= hi).then_some(Some(v))
}

pub fn parse_answer(line: &str) -> Option<Answer> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.len() > 2 * MAX_LINE {
        return None;
    }
    let f: Vec<&str> = line.splitn(8, '|').collect();
    let ["ok", version, hw, temp, de, en, fans, json] = f[..] else { return None };
    if version.is_empty() || version.len() > 16 || !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let hw = match hw {
        "wait" => Hw::Wait,
        "run" => Hw::Run,
        "unsupported" => Hw::Unsupported,
        _ => return None,
    };
    let temp = num(temp, -50.0f32, 250.0)?;
    if [de, en].iter().any(|t| t.chars().any(char::is_control)) || de.is_empty() != en.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for e in fans.split(';').filter(|e| !e.is_empty()) {
        let p: Vec<&str> = e.split(',').collect();
        let [id, rpm, pct] = p[..] else { return None };
        if out.len() >= MAX_FANS || id.is_empty() || id.len() > 24 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        out.push(FanStatus { id: id.into(), rpm: num(rpm, 0u32, 100_000)?, percent: num(pct, 0u8, 100)? });
    }
    Some(Answer { version: version.into(), hw, temp, error: (!de.is_empty()).then(|| (de.into(), en.into())), fans: out, state: FanState::parse_strict(json)? })
}

/// "0.1.0" -> [0, 1, 0]; anything else = `None`.
pub fn version_parts(v: &str) -> Option<Vec<u32>> {
    v.split('.').map(|p| p.parse().ok()).collect()
}

/// The service is older than the app.
pub fn older(service: &str, app: &str) -> bool {
    matches!((version_parts(service), version_parts(app)), (Some(s), Some(a)) if s < a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Preset;

    fn answer() -> Answer {
        let mut s = FanState { preset: Preset::Custom, ..Default::default() };
        s.set_curve("fan1", crate::state::preset_curve(Preset::Quiet));
        Answer {
            version: "0.1.0".into(),
            hw: Hw::Run,
            temp: Some(52.5),
            error: Some(("Fehler | x".into(), "Error".into())),
            fans: vec![FanStatus { id: "fan1".into(), rpm: Some(930), percent: Some(40) }, FanStatus { id: "fan2".into(), rpm: Some(0), percent: None }],
            state: s,
        }
    }

    #[test]
    fn answer_roundtrip() {
        let mut a = answer();
        let line = encode_answer(&a);
        assert!(line.len() < MAX_LINE && !line.contains('\n'));
        a.error = Some(("Fehler   x".into(), "Error".into())); // separators are cleaned
        assert_eq!(parse_answer(&format!("{line}\r\n")), Some(a.clone()));
        a.error = None;
        a.hw = Hw::Unsupported;
        a.temp = None;
        a.fans.clear();
        assert_eq!(parse_answer(&encode_answer(&a)), Some(a));
    }

    #[test]
    fn answer_rejects_garbage() {
        let good = encode_answer(&answer());
        assert!(parse_answer(&good).is_some());
        for bad in [
            good.replace("ok|0.1.0", "ok|x"),
            good.replace("|run|", "|fly|"),
            good.replace("52.5", "9999"),
            good.replace("fan1,930,40", "fan1,930,101"),
            good.replace("fan1,930,40", "fan 1,930,40"),
            good.replace("fan1,930,40", "fan1,930"),
            good.replace("|Error|", "||"), // only one language
            good.replace("{\"mode\":\"custom\"", "{\"mode\":\"turbo\""),
            "err|x".to_string(),
            String::new(),
            "ok|0.1.0|run".to_string(),
        ] {
            assert_eq!(parse_answer(&bad), None, "{bad:?}");
        }
        let seven = (1..=7).map(|i| format!("fan{i},1,1")).collect::<Vec<_>>().join(";");
        assert_eq!(parse_answer(&format!("ok|0.1.0|run||||{seven}|{{\"mode\":\"off\",\"curves\":\"\"}}")), None);
    }

    #[test]
    fn requests() {
        assert_eq!(parse_request("get\r\n"), Ok(Request::Get));
        let s = FanState { preset: Preset::Full, ..Default::default() };
        assert_eq!(parse_request(&encode_set(&s)), Ok(Request::Set(s)));
        for bad in ["", "GET", "get x", "set", "set {}", "set junk", "reboot", "set {\"mode\":\"turbo\",\"curves\":\"\"}"] {
            assert!(parse_request(bad).is_err(), "{bad:?}");
        }
        assert!(parse_request(&format!("set {}", "x".repeat(MAX_LINE))).is_err());
    }

    #[test]
    fn versions() {
        assert!(older("0.1.0", "0.2.0") && older("0.1.9", "0.1.10") && !older("0.1.0", "0.1.0") && !older("1.0.0", "0.9.0"));
        assert!(!older("x", "0.1.0"));
    }
}
