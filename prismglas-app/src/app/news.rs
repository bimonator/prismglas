//! "What's new" after an update, and the bug report.

use super::*;
use crate::update::{REPO, VERSION};
use prismglas_sys::drivers::pct;

const NEWS: [(ui::Icon, &str, &str); 7] = [
    (ui::Icon::Bulb, "Die Leiste an den Seiten der Tastatur lässt sich ausschalten oder an die Tasten koppeln (SKILLER SGK25)", "The light at the sides of the keyboard can be switched off or go with the keys (SKILLER SGK25)"),
    (ui::Icon::Bulb, "Male eigene Bilder auf die Tastatur, Taste für Taste (SKILLER SGK25)", "Paint your own pictures on the keyboard, key by key (SKILLER SGK25)"),
    (ui::Icon::Chip, "Sieh über Tage, welche Programme Leistung fressen", "See over days which programs use the power"),
    (ui::Icon::Download, "Neue Treiber melden sich oben in der Leiste", "New drivers show up in the bar at the top"),
    (ui::Icon::Board, "Unter „Treiber“ geht es direkt zum passenden BIOS", "\"Drivers\" leads straight to the matching BIOS"),
    (ui::Icon::Game, "Das Licht folgt von selbst dem Spiel oder dem Bildschirm", "The lights follow the game or the screen by themselves"),
    (ui::Icon::Screen, "Ruhigere Knöpfe, und kabellose Mäuse werden sicher gefunden", "Calmer buttons, and wireless mice are found reliably"),
];

/// Windows cuts longer addresses.
const URL_MAX: usize = 2000;

/// New issue on GitHub with the text filled in; the user reads and sends it there. Everything typed is percent-encoded.
fn report_url(text: &str, windows: &str) -> String {
    let first = text.trim().lines().next().unwrap_or_default();
    let title: String = first.chars().take(60).collect();
    let start = format!("https://github.com/{REPO}/issues/new?title={}&body=", pct(&title));
    let end = pct(&format!("\n\nPrismglas {VERSION}, Windows {windows}"));
    let mut body = String::new();
    for c in text.trim().chars() {
        let c = pct(c.encode_utf8(&mut [0; 4]));
        if start.len() + body.len() + c.len() + end.len() > URL_MAX {
            break;
        }
        body += &c;
    }
    start + &body + &end
}

/// "26300"; empty if Windows does not tell.
fn build() -> String {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut b = [0u16; 32];
    let mut len = std::mem::size_of_val(&b) as u32;
    // SAFETY: buffer and its size in bytes belong together; on failure it stays zero.
    unsafe {
        let _ = RegGetValueW(HKEY_LOCAL_MACHINE, w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"), w!("CurrentBuildNumber"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr().cast()), Some(&mut len));
    }
    String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)])
}

impl App {
    /// Everything that opens above the page.
    pub(super) fn windows(&mut self, ctx: &egui::Context) {
        self.news_window(ctx);
        self.update_popup(ctx);
        self.clean_window(ctx);
        self.task_window(ctx);
        self.game_window(ctx);
    }

    fn news_window(&mut self, ctx: &egui::Context) {
        if !self.news {
            return;
        }
        let l = self.lang;
        let (ok, closed) = ui::modal(ctx, "news", 480.0, |ui| {
            ui.heading(format!("{} {VERSION}", tr(l, "Neu in Prismglas", "New in Prismglas")));
            ui.add_space(8.0);
            for (i, de, en) in NEWS {
                ui.horizontal(|ui| {
                    ui::icon(ui, i, ui::text2());
                    ui.add_space(4.0);
                    ui.label(tr(l, de, en));
                });
            }
            ui.add_space(8.0);
            ui::pill_button(ui, tr(l, "Alles klar", "Got it"), true, 0.0).clicked()
        });
        self.news = !(ok || closed);
    }

    pub(super) fn report_card(&mut self, ui: &mut Ui) {
        let l = self.lang;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::icon(ui, ui::Icon::Bug, ui::text2());
                ui.heading(tr(l, "Fehler melden", "Report a bug"));
            });
            let r = ui.add(egui::TextEdit::multiline(&mut self.report).desired_rows(4).desired_width(f32::INFINITY).char_limit(1200).hint_text(tr(l, "Was ist passiert, und was hast du davor gemacht?", "What happened, and what did you do before?")));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tr(l, "Fehler beschreiben", "Describe the bug")));
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!self.report.trim().is_empty(), |ui| {
                    if ui::pill_button(ui, tr(l, "Weiter auf GitHub", "Continue on GitHub"), true, 0.0).clicked() {
                        pages::open_url(&report_url(&self.report, &build()));
                    }
                });
                ui.label(dim(tr(l, "Öffentlich sichtbar. Bilder (JPG, PNG) ziehst du dort ins Textfeld.", "Visible to everyone. Drag pictures (JPG, PNG) into the text there.")));
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_cannot_leave_its_field() {
        let u = report_url("Licht & Glas?labels=x#y\n\"calc\" %00 ä", "26300");
        let (path, query) = u.split_once('?').unwrap();
        assert_eq!(path, "https://github.com/bimonator/prismglas/issues/new");
        assert_eq!(query.matches('&').count(), 1);
        assert!(query.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~%=&".contains(&b)), "{query}");
        assert!(report_url(&"ä€😀".repeat(400), "26300").len() <= URL_MAX);
    }
}
