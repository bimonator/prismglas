//! Tile: what used the processor and the memory over days, and what one could do about it.

use super::*;
use prismglas_sys::usage::{self, Day, Total};

/// Everything the tile shows, read in the background.
pub struct Usage {
    days: Vec<Day>,
    today: i64,
    /// Path and whether it is signed, for programs in the user's own folders.
    signed: HashMap<String, bool>,
}

/// Seconds of computing below which nobody needs to care.
const WORK: f64 = 60.0;

/// Why a program is worth a look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// Lies where programs do not belong, or nobody signed it, and it works hard.
    Unknown,
    /// Always there and hungry: starting it only when needed saves something.
    Always,
}

fn look(t: &Total, signed: Option<bool>, hours: f32) -> Option<Look> {
    let p = t.path.to_ascii_lowercase();
    let own = p.contains(r"\windows\") || p.contains(r"\windowsapps\") || p.is_empty();
    if own || t.cpu < WORK {
        return None;
    }
    if t.share >= 0.05 && (usage::odd_place(&p) || (p.contains(r"\users\") && signed == Some(false))) {
        return Some(Look::Unknown);
    }
    // Only after some hours it is clear that it is always there.
    (hours >= 4.0 && t.with_pc >= 0.8 && (t.share >= 0.08 || t.mem >= 600)).then_some(Look::Always)
}

/// Names from Windows that say nothing to most people.
fn name(l: Lang, n: &str) -> String {
    match n.to_ascii_lowercase().as_str() {
        "msmpeng" => tr(l, "Windows Defender (Virenschutz)", "Windows Defender (virus protection)").into(),
        "svchost" => tr(l, "Windows-Dienste", "Windows services").into(),
        "dwm" => tr(l, "Windows-Bildschirmaufbau", "Windows screen drawing").into(),
        "system" | "registry" | "secure system" => tr(l, "Windows-Kern", "Windows core").into(),
        "memcompression" | "memory compression" => tr(l, "Windows-Speicherverdichtung", "Windows memory compression").into(),
        "searchindexer" => tr(l, "Windows-Suchindex", "Windows search index").into(),
        "tiworker" | "trustedinstaller" | "mousocoreworker" => "Windows Update".into(),
        "explorer" => tr(l, "Explorer und Taskleiste", "Explorer and taskbar").into(),
        _ => n.into(),
    }
}

/// 45 s, 12 min, 3 h 20 min.
fn time(s: f64) -> String {
    match s as u64 {
        s @ 0..60 => format!("{s} s"),
        s @ 60..3600 => format!("{} min", s / 60),
        s => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

fn mb(m: u32) -> String {
    center::size(u64::from(m) << 20)
}

/// `signed` = what is known already: checking means reading the whole file, and some have hundreds of MB.
fn read(file: &std::path::Path, mut signed: HashMap<String, bool>) -> Usage {
    let (days, today) = (usage::load(file), usage::today());
    for t in usage::totals(&days, today, usage::DAYS) {
        if t.cpu >= WORK && t.path.to_ascii_lowercase().contains(r"\users\") && !signed.contains_key(&t.path) {
            let ok = usage::signed(&t.path);
            signed.insert(t.path, ok);
        }
    }
    Usage { days, today, signed }
}

/// Made up, so that pictures of the demo show nobody's programs.
fn demo() -> Usage {
    let app = |cpu, mem: u32, seen, path: &str| usage::Use { cpu, mem: f64::from(mem) * f64::from(seen), peak: mem * 3 / 2, seen, path: path.into() };
    let day = |day, k: f64| Day {
        day,
        seen: 900,
        apps: [
            ("Rocket Garden", app(9000.0 * k, 4200, 280, r"D:\Games\rocket.exe")),
            ("Demo Browser", app(4100.0 * k, 1900, 860, r"C:\Program Files\Demo\browser.exe")),
            ("updatehelper", app(2300.0 * k, 240, 700, r"C:\Users\demo\AppData\Local\Temp\updatehelper.exe")),
            ("MsMpEng", app(900.0 * k, 260, 900, r"C:\Windows\defender.exe")),
            ("Demo Chat", app(700.0 * k, 720, 890, r"C:\Program Files\Demo\chat.exe")),
        ]
        .map(|(n, u)| (n.to_string(), u))
        .into(),
    };
    Usage { days: vec![day(99, 0.6), day(100, 1.0)], today: 100, signed: HashMap::new() }
}

impl App {
    pub(super) fn usage_card(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let (demo_on, file) = (self.demo, self.paths.logs.join("usage.txt"));
        // New numbers come every few minutes.
        if self.usage_read.is_none_or(|t| t.elapsed() > Duration::from_secs(120)) {
            self.usage_read = Some(Instant::now());
            self.usage_signed = self.usage.ready().map(|u| u.signed.clone()).unwrap_or_default();
            self.usage.reset();
        }
        let ctx = ui.ctx().clone();
        let (f, known) = (file.clone(), self.usage_signed.clone());
        let data = self.usage.get(&ctx, move || if demo_on { demo() } else { read(&f, known) });
        let (mut on, mut delete) = (self.usage_on, false);
        let mut span = self.usage_span;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(tr(l, "Was Leistung frisst", "What uses the power"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui::segmented(ui, &mut span, &[(1, tr(l, "Heute", "Today")), (7, tr(l, "7 Tage", "7 days")), (30, tr(l, "30 Tage", "30 days"))], false);
                });
            });
            let Some(u) = data else {
                return (0..4).for_each(|_| ui::skeleton(ui, vec2(ui.available_width(), 28.0), 6.0));
            };
            let (list, hours) = (usage::totals(&u.days, u.today, span), usage::hours(&u.days, u.today, span));
            if list.is_empty() {
                ui.label(dim(if on { tr(l, "Schreibt ab jetzt mit. Die ersten Zahlen kommen nach etwa einer Minute, richtig spannend wird es nach ein paar Tagen.", "Writes along from now on. The first numbers come after about a minute, it gets interesting after a few days.") } else { tr(l, "Ausgeschaltet", "Switched off") }));
            } else {
                ui.label(dim(&format!("{} {}", tr(l, "Der PC lief in dieser Zeit", "In this time the PC ran for"), time(f64::from(hours) * 3600.0))));
            }
            let top = list.first().map_or(1.0, |t| t.share).max(0.01);
            for t in list.iter().take(6) {
                let why = look(t, u.signed.get(&t.path).copied(), hours);
                ui::row(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.horizontal(|ui| {
                            if why == Some(Look::Unknown) {
                                ui::icon(ui, ui::Icon::Warn, ui::err());
                            }
                            ui.label(name(l, &t.name)).on_hover_text(if t.path.is_empty() { t.name.as_str() } else { t.path.as_str() });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(format!("{:.0} %", t.share * 100.0));
                                ui.label(dim(&format!("{} {}, {} {} RAM", time(t.cpu), tr(l, "Rechenzeit", "of computing"), tr(l, "im Schnitt", "on average"), mb(t.mem))));
                            });
                        });
                        ui::bar(ui, t.share / top, why == Some(Look::Unknown));
                        let (text, button) = match why {
                            Some(Look::Unknown) => (tr(l, "Kennst du das? Es rechnet viel und kommt von keinem geprüften Hersteller oder liegt an einem ungewöhnlichen Ort. Das muss nichts Schlimmes sein.", "Do you know this one? It works hard and has no verified maker or lies in an unusual place. That need not be anything bad."), tr(l, "Ordner zeigen", "Show folder")),
                            Some(Look::Always) => (tr(l, "Läuft fast immer mit. Brauchst du es nicht ständig, nimm es aus dem Autostart.", "Runs nearly all the time. If you do not always need it, take it out of the startup apps."), tr(l, "Autostart öffnen", "Open startup apps")),
                            None => return,
                        };
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui::pill_button(ui, button, false, 0.0).clicked() && !demo_on {
                                    match why {
                                        Some(Look::Unknown) => _ = std::path::Path::new(&t.path).parent().filter(|d| d.is_dir()).map(open_folder),
                                        _ => pages::open_url("ms-settings:startupapps"),
                                    }
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(dim(text)).wrap()));
                            });
                        });
                    });
                });
            }
            ui.horizontal(|ui| {
                ui.label(muted(tr(l, "Bleibt auf diesem PC, höchstens 30 Tage", "Stays on this PC, 30 days at most")));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui::toggle_end(ui, tr(l, "Mitschreiben", "Write along"), &mut on);
                    delete = !list.is_empty() && ui::pill_button(ui, tr(l, "Verlauf löschen", "Delete history"), false, 0.0).clicked();
                });
            });
        });
        self.usage_span = span;
        if delete && !self.demo {
            let _ = std::fs::remove_file(&file);
            self.usage_read = None;
        }
        if on != self.usage_on {
            self.usage_on = on;
            self.save_prefs();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_worth_a_look() {
        let t = |path: &str, cpu, share, mem, with_pc| Total { name: "x".into(), cpu, share, mem, peak: mem, with_pc, path: path.into() };
        let app = r"C:\Users\me\AppData\Local\App\app.exe";
        assert_eq!(look(&t(r"C:\Users\me\Downloads\miner.exe", 900.0, 0.4, 100, 0.3), Some(true), 1.0), Some(Look::Unknown));
        assert_eq!(look(&t(app, 900.0, 0.4, 100, 0.3), Some(false), 1.0), Some(Look::Unknown));
        assert_eq!(look(&t(app, 900.0, 0.4, 100, 0.3), Some(true), 1.0), None, "signed, not always there");
        assert_eq!(look(&t(app, 900.0, 0.01, 700, 0.9), Some(true), 9.0), Some(Look::Always));
        assert_eq!(look(&t(app, 900.0, 0.01, 700, 0.9), Some(true), 1.0), None, "too early to say always");
        assert_eq!(look(&t(app, 20.0, 0.5, 700, 0.9), Some(false), 9.0), None, "a minute of work is nothing");
        assert_eq!(look(&t(r"C:\Windows\System32\svchost.exe", 9e5, 0.5, 900, 1.0), None, 99.0), None);
    }

    #[test]
    fn times() {
        assert_eq!([time(45.9), time(720.0), time(12_000.0)], ["45 s", "12 min", "3 h 20 min"]);
    }
}
