//! Overview, Drivers and Settings tabs.

use super::*;
use crate::config::Prefs;
use crate::sysinfo::Battery;
use crate::update;
use prismglas_sys::{disks::Disk, drivers};
use crate::sysinfo::Pc;

/// A drive in words: what matters first, and what to do about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Good,
    Hot,
    Worn,
    Failing,
    Unknown,
}

fn verdict(d: &Disk) -> Verdict {
    match d {
        _ if d.warning || d.health == Some(0) => Verdict::Failing,
        Disk { health: Some(h), .. } if *h <= 10 => Verdict::Worn,
        Disk { temp: Some(t), .. } if *t >= 70 => Verdict::Hot,
        Disk { health: None, .. } => Verdict::Unknown,
        _ => Verdict::Good,
    }
}

fn verdict_text(l: Lang, v: Verdict) -> &'static str {
    match v {
        Verdict::Good => tr(l, "Gesund", "Healthy"),
        Verdict::Hot => tr(l, "Zu warm", "Too warm"),
        Verdict::Worn => tr(l, "Bald ersetzen", "Replace soon"),
        Verdict::Failing => tr(l, "Defekt, jetzt Daten sichern", "Failing, back up your data now"),
        Verdict::Unknown => tr(l, "Zustand unbekannt", "Health unknown"),
    }
}

/// 2 TB, 512 GB (as printed on the drive, powers of ten).
fn bytes(n: u64) -> String {
    match n {
        0..1_000_000 => format!("{} KB", n / 1000),
        1_000_000..1_000_000_000 => format!("{} MB", n / 1_000_000),
        1_000_000_000..1_000_000_000_000 => format!("{} GB", n / 1_000_000_000),
        _ => format!("{:.1} TB", n as f64 / 1e12),
    }
}

fn class_icon(c: drivers::Class) -> ui::Icon {
    match c {
        drivers::Class::Graphics => ui::Icon::Screen,
        drivers::Class::Audio => ui::Icon::Sound,
        drivers::Class::Network | drivers::Class::Bluetooth => ui::Icon::Wifi,
        drivers::Class::Chipset => ui::Icon::Chip,
    }
}

fn open_url(url: &str) {
    let _ = std::process::Command::new("explorer").arg(url).spawn();
}

/// Label above value, in five columns of equal width so that they line up between cards.
fn facts(ui: &mut Ui, items: &[(&str, String)]) {
    let w = ui.available_width() / 5.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    for (i, (k, v)) in items.iter().enumerate() {
        let at = rect.left_top() + vec2(w * i as f32, 0.0);
        ui.painter().text(at, Align2::LEFT_TOP, k, FontId::proportional(12.0), ui::TEXT2);
        ui.painter().text(at + vec2(0.0, 18.0), Align2::LEFT_TOP, v, FontId::proportional(16.0), ui::TEXT);
    }
}

impl App {
    pub(super) fn tab_overview(&mut self, ui: &mut Ui) {
        self.rival_card(ui);
        if matches!(update::get(&self.update), Update::Available(_) | Update::Installing) {
            self.update_card(ui);
            ui.add_space(4.0);
        }
        self.update_popup(ui.ctx());
        let d = driverjob::get(&self.driver_job);
        if d.nvidia.is_some() && matches!(d.step, Step::Ready | Step::Downloading | Step::Installing) {
            self.driver_job_card(ui);
            ui.add_space(4.0);
        }
        self.temperature_card(ui);
        let Some(s) = self.sys.clone() else { return };
        ui.add_space(4.0);
        self.pc_card(ui, &s.pc);
        for d in &s.disks {
            ui.add_space(4.0);
            self.disk_card(ui, d);
        }
        ui.add_space(4.0);
        self.battery_card(ui, &s.batteries);
    }

    fn pc_card(&self, ui: &mut Ui, pc: &Pc) {
        let l = self.lang;
        let gib = |b: u64| (b as f64 / f64::from(1u32 << 30)).round();
        let up = match pc.uptime_min {
            m @ 0..60 => format!("{m} min"),
            m @ 60..1440 => format!("{} h {} min", m / 60, m % 60),
            m => format!("{} {} {} h", m / 1440, tr(l, "T", "d"), m % 1440 / 60),
        };
        card(ui, |ui| {
            ui.heading(tr(l, "Dein PC", "Your PC"));
            let mut line = |name: &str, value: String| {
                ui.horizontal(|ui| {
                    ui.label(dim(name));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(value));
                });
            };
            line(tr(l, "Prozessor", "Processor"), pc.cpu.clone());
            if let Some(g) = &pc.gpu {
                line(tr(l, "Grafikkarte", "Graphics card"), g.name.clone());
                line(tr(l, "Grafikkarte jetzt", "Graphics card now"), format!("{} °C, {} % {}, {:.1} / {:.0} GB", g.temp, g.load, tr(l, "Last", "load"), f64::from(g.used) / 1024.0, f64::from(g.total) / 1024.0));
            }
            line(tr(l, "Arbeitsspeicher", "Memory"), format!("{} / {} GB {}", gib(pc.ram_used), gib(pc.ram_total), tr(l, "belegt", "in use")));
            line("Mainboard", pc.board.clone());
            line(tr(l, "Läuft seit", "Running for"), up);
        });
    }

    /// Another program for the same fans and lights is running.
    pub(super) fn rival_card(&self, ui: &mut Ui) {
        let l = self.lang;
        let Some(r) = self.sys.as_ref().map(|s| &s.rivals).filter(|r| !r.is_empty()) else { return };
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::icon(ui, ui::Icon::Warn, ui::ERR);
                ui.heading(format!("{} {}", r.join(", "), tr(l, "läuft gleichzeitig", "is running too")));
            });
            ui.label(tr(l, "Stört sich mit Prismglas, benutze nur eins von beiden", "Gets in the way of Prismglas, use only one of them"));
        });
        ui.add_space(4.0);
    }

    fn disk_card(&self, ui: &mut Ui, d: &Disk) {
        let l = self.lang;
        let v = verdict(d);
        let bad = matches!(v, Verdict::Worn | Verdict::Failing | Verdict::Hot);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let letters: String = d.letters.iter().map(|c| format!("{c}:  ")).collect();
                ui::icon(ui, ui::Icon::Disk, ui::TEXT2);
                ui.heading(format!("{letters}{}", d.model));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(egui::RichText::new(verdict_text(l, v)).color(if bad { ui::ERR } else { ui::TEXT2 }));
                    if v != Verdict::Unknown {
                        ui::status_dot(ui, if bad { ui::ERR } else { ui::OK });
                    }
                });
            });
            let mut f = Vec::new();
            if let Some(h) = d.health {
                f.push((tr(l, "Restleben", "Life left"), format!("{h} %")));
            }
            if let Some(t) = d.temp {
                f.push((tr(l, "Temperatur", "Temperature"), format!("{t} °C")));
            }
            if let Some(h) = d.hours {
                f.push((tr(l, "Betriebsstunden", "Hours in use"), format!("{h} h")));
            }
            if let Some(w) = d.written {
                f.push((tr(l, "Geschrieben", "Written"), bytes(w)));
            }
            f.push((tr(l, "Größe", "Size"), bytes(d.size)));
            facts(ui, &f);
            if let Some(h) = d.health {
                ui::bar(ui, f32::from(h) / 100.0, h <= 10);
            }
        });
    }

    fn battery_card(&mut self, ui: &mut Ui, b: &[Battery]) {
        let l = self.lang;
        let mut ch = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::icon(ui, ui::Icon::Battery, ui::TEXT2);
                ui.heading(tr(l, "Akkus", "Batteries"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ch = ui::toggle_end(ui, tr(l, "In der Taskleiste zeigen", "Show in the taskbar"), &mut self.glass.battery));
            });
            if b.is_empty() {
                ui.label(dim(tr(l, "Kein kabelloses Gerät mit Akku gefunden", "No wireless device with a battery found")));
            }
            for x in b {
                ui.horizontal(|ui| {
                    ui.label(&x.name);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(48.0, 24.0), Sense::hover());
                        ui::num_text(ui.painter(), pos2(rect.right(), rect.center().y), &format!("{} %", x.pct), 14.0, ui::TEXT);
                        if x.charging {
                            ui.label(dim(tr(l, "lädt", "charging")));
                        }
                    });
                });
                ui::bar(ui, f32::from(x.pct) / 100.0, x.pct <= 15 && !x.charging);
            }
        });
        if ch {
            self.glass_d.poke();
        }
    }

    // ------------------------------------------------------------ drivers

    pub(super) fn tab_drivers(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let d = driverjob::get(&self.driver_job);
        if !d.full && matches!(d.step, Step::Idle | Step::Ready) && !self.demo {
            self.search_drivers(ui.ctx(), true);
        }
        self.driver_job_card(ui);
        ui.add_space(4.0);
        let (board, list) = self.drivers.get_or_insert_with(|| (drivers::board(), drivers::installed())).clone();
        card(ui, |ui| {
            ui.heading(tr(l, "Installiert", "Installed"));
            for d in &list {
                ui.horizontal(|ui| {
                    ui::icon(ui, class_icon(d.class), ui::TEXT2);
                    ui.label(&d.name);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // Intel dates its chipset drivers 1968 on purpose, so that they never look newer than others.
                        let date = if d.date.as_str() < "1990" { String::new() } else { format!(", {}", d.date) };
                        ui.label(dim(&format!("{}{date}", d.version)));
                        // AMD and Intel have no public list of their drivers: Windows Update brings them, the newest ones are on their site.
                        if let Some(url) = drivers::gpu_url(&d.name).filter(|_| d.class == drivers::Class::Graphics && !d.name.starts_with("NVIDIA")) {
                            if ui::pill_button(ui, tr(l, "Neuesten holen", "Get the latest"), false, 0.0).clicked() {
                                open_url(url);
                            }
                        }
                    });
                });
            }
        });
        ui.add_space(4.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::icon(ui, ui::Icon::Board, ui::TEXT2);
                ui.label(&board.model);
                ui.label(dim(&format!("BIOS {}, {}", board.bios, board.bios_date)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui::pill_button(ui, tr(l, "Hersteller-Seite", "Maker's website"), false, 0.0).clicked() {
                        open_url(&drivers::support_url(&board));
                    }
                });
            });
        });
    }

    pub(super) fn search_drivers(&self, ctx: &egui::Context, full: bool) {
        let ctx = ctx.clone();
        driverjob::search(&self.driver_job, full, move || ctx.request_repaint());
    }

    /// State in one line, one button for everything, below it what is new.
    fn driver_job_card(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let d = driverjob::get(&self.driver_job);
        let dir = self.paths.logs.join("update");
        let skip = &mut self.driver_skip;
        let nvidia = d.nvidia.clone().filter(|r| !skip.contains(&r.version));
        let ids: Vec<String> = d.windows.iter().filter(|u| !skip.contains(&u.id)).map(|u| u.id.clone()).collect();
        let (n, all) = (ids.len() + usize::from(nvidia.is_some()), d.windows.len() + usize::from(d.nvidia.is_some()));
        let (title, note) = match d.step {
            Step::Idle | Step::Searching => (tr(l, "Suche nach Treibern", "Looking for drivers").into(), ""),
            Step::Ready if all > 0 => (if all == 1 { tr(l, "1 neuer Treiber", "1 new driver").into() } else { format!("{all} {}", tr(l, "neue Treiber", "new drivers")) }, ""),
            Step::Ready => match d.windows_error {
                None if d.nvidia_silent => (tr(l, "NVIDIA antwortet gerade nicht", "NVIDIA does not answer right now").into(), ""),
                None => (tr(l, "Alles aktuell", "Everything up to date").into(), ""),
                Some(drivers::Fail::Offline) => (tr(l, "Kein Internet", "No internet").into(), ""),
                Some(drivers::Fail::Blocked) => (tr(l, "Windows Update ist abgeschaltet", "Windows Update is turned off").into(), ""),
                Some(drivers::Fail::Other(_)) => (tr(l, "Windows Update antwortet gerade nicht", "Windows Update does not answer right now").into(), ""),
            },
            Step::Downloading => (tr(l, "Wird geladen", "Downloading").into(), ""),
            Step::Installing => (tr(l, "Wird installiert", "Installing").into(), tr(l, "Lass den PC an. Der Bildschirm kann kurz schwarz werden.", "Keep the PC on. The screen may go black briefly.")),
            Step::Done { reboot: true } => (tr(l, "Fertig, bitte den PC neu starten", "Done, please restart the PC").into(), ""),
            Step::Done { reboot: false } => (tr(l, "Fertig", "Done").into(), ""),
            Step::Declined => (tr(l, "Abgebrochen", "Cancelled").into(), tr(l, "Es wurde nichts verändert", "Nothing was changed")),
            Step::DownloadFailed => (tr(l, "Download fehlgeschlagen", "Download failed").into(), tr(l, "Es wurde nichts verändert", "Nothing was changed")),
            Step::Failed { nvidia: true, windows: false } => (tr(l, "NVIDIA-Treiber nicht installiert", "NVIDIA driver not installed").into(), tr(l, "Starte den PC neu und versuch es noch einmal", "Restart the PC and try again")),
            Step::Failed { .. } => (tr(l, "Nicht alles wurde installiert", "Not everything was installed").into(), tr(l, "Starte den PC neu und versuch es noch einmal", "Restart the PC and try again")),
        };
        let bad = matches!(d.step, Step::DownloadFailed | Step::Failed { .. }) || (d.step == Step::Ready && (d.windows_error.is_some() || d.nvidia_silent) && all == 0);
        let (mut go, mut search) = (false, false);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let (i, c) = match d.step {
                    _ if bad => (ui::Icon::Warn, ui::ERR),
                    Step::Ready if all > 0 => (ui::Icon::Download, ui::TEXT),
                    s if s.busy() || s == Step::Idle => (ui::Icon::Download, ui::TEXT3),
                    Step::Declined => (ui::Icon::Warn, ui::TEXT3),
                    _ => (ui::Icon::Check, ui::OK),
                };
                ui::icon(ui, i, c);
                ui.heading(title);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| match d.step {
                    s if s.busy() || s == Step::Idle => _ = ui.spinner(),
                    Step::Ready if all > 0 => {
                        ui.add_enabled_ui(n > 0, |ui| go = ui::pill_button(ui, if all == 1 { tr(l, "Installieren", "Install") } else if n == all { tr(l, "Alle installieren", "Install all") } else { tr(l, "Auswahl installieren", "Install selected") }, true, 0.0).clicked());
                    }
                    _ => search = ui::pill_button(ui, tr(l, "Erneut suchen", "Check again"), false, 0.0).clicked(),
                });
            });
            if !note.is_empty() {
                ui.label(dim(note));
            }
            if let (Step::Downloading, Some(r)) = (d.step, &d.nvidia) {
                ui.ctx().request_repaint_after(Duration::from_secs(1));
                let done = std::fs::metadata(gpu::file(&dir)).map_or(0, |m| m.len());
                let total = r.size.split(' ').next().and_then(|x| x.parse::<f32>().ok()).filter(|_| r.size.ends_with("GB")).map(|g| g * 1_073_741_824.0);
                if let Some(t) = total {
                    ui::bar(ui, done as f32 / t, false);
                }
                ui.label(dim(&format!("{} {} {}", bytes(done), tr(l, "von", "of"), r.size)));
            }
            if d.step != Step::Ready {
                return;
            }
            let mut row = |ui: &mut Ui, i: ui::Icon, name: &str, size: &str, id: &str| {
                let mut on = !skip.contains(id);
                ui.horizontal(|ui| {
                    ui::icon(ui, i, ui::TEXT2);
                    ui.label(name);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui::toggle(ui, &mut on).changed() && !skip.remove(id) {
                            skip.insert(id.into());
                        }
                        ui.label(dim(size));
                    });
                });
            };
            if let Some(r) = &d.nvidia {
                row(ui, ui::Icon::Screen, &format!("NVIDIA {}", r.version), &r.size, &r.version);
            }
            for u in &d.windows {
                row(ui, ui::Icon::Chip, &u.title, &bytes(u.size), &u.id);
            }
            if d.nvidia.is_some() {
                // Installing without NVIDIA's own window means accepting its licence here.
                if ui.add(egui::Label::new(muted(tr(l, "Mit dem Installieren gilt die Lizenz von NVIDIA", "Installing accepts NVIDIA's licence"))).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    open_url("https://www.nvidia.com/en-us/drivers/nvidia-license/");
                }
            }
        });
        if matches!(d.step, Step::Done { .. }) {
            self.drivers = None; // read the new versions
        }
        let ctx = ui.ctx().clone();
        if search {
            self.search_drivers(&ctx, true);
        } else if go {
            driverjob::install(&self.driver_job, ids, nvidia, dir, move || ctx.request_repaint());
        }
    }

    // ------------------------------------------------------------ settings

    pub(super) fn check_update(&self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        update::check(&self.update, move || ctx.request_repaint());
    }

    /// Once per start, over the Overview. "Later" leaves the card there.
    fn update_popup(&mut self, ctx: &egui::Context) {
        let Update::Available(r) = update::get(&self.update) else { return };
        if self.update_later {
            return;
        }
        let l = self.lang;
        let frame = Frame::new().fill(ctx.global_style().visuals.window_fill).corner_radius(16.0).inner_margin(24.0).stroke(Stroke::new(1.0, ui::w(24)));
        let m = egui::Modal::new(egui::Id::unique("update")).frame(frame).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading(format!("Prismglas {} {}", r.version(), tr(l, "ist da", "is out")));
            ui.label(tr(l, "Deine Einstellungen bleiben", "Your settings stay"));
            ui.label(dim(tr(l, "Die Taskleiste verschwindet kurz, offene Ordner werden geschlossen", "The taskbar disappears briefly, open folders are closed")));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let go = ui::pill_button(ui, tr(l, "Update installieren", "Install update"), true, 0.0).clicked();
                (go, ui::pill_button(ui, tr(l, "Später", "Later"), false, 0.0).clicked())
            })
            .inner
        });
        let (go, later) = m.inner;
        if go {
            let c = ctx.clone();
            update::install(&self.update, r, self.paths.logs.join("update"), move || c.request_repaint());
        }
        self.update_later = go || later || m.should_close();
    }

    fn update_card(&mut self, ui: &mut Ui) {
        let l = self.lang;
        let st = update::get(&self.update);
        let (mut go, mut check) = (None, false);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(match &st {
                    Update::Available(r) => format!("Version {} {}", r.version(), tr(l, "ist da", "is out")),
                    _ => format!("Prismglas {}", update::VERSION),
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| match &st {
                    Update::Available(r) => {
                        if ui::pill_button(ui, tr(l, "Update installieren", "Install update"), true, 0.0).clicked() {
                            go = Some(r.clone());
                        }
                    }
                    Update::Checking | Update::Installing => {}
                    _ => check = ui::pill_button(ui, tr(l, "Nach Updates suchen", "Check for updates"), false, 0.0).clicked(),
                });
            });
            let t = match &st {
                Update::Unknown => return,
                Update::Checking => tr(l, "Suche nach Updates", "Checking for updates"),
                Update::Current => tr(l, "Du hast die neueste Version", "You have the latest version"),
                Update::Unreachable => tr(l, "Gerade ist kein Update abrufbar", "No update available right now"),
                Update::Failed => tr(l, "Der Download hat nicht geklappt, es wurde nichts verändert", "The download failed, nothing was changed"),
                Update::Installing => tr(l, "Wird geladen, danach startet Prismglas neu", "Downloading, then Prismglas restarts"),
                Update::Available(_) => tr(l, "Die Taskleiste verschwindet kurz, offene Ordner werden geschlossen", "The taskbar disappears briefly, open folders are closed"),
            };
            ui.label(egui::RichText::new(t).color(if st == Update::Failed { ui::ERR } else { ui::TEXT2 }));
        });
        let ctx = ui.ctx().clone();
        if check {
            self.check_update(&ctx);
        }
        if let Some(r) = go {
            update::install(&self.update, r, self.paths.logs.join("update"), move || ctx.request_repaint());
        }
    }

    pub(super) fn tab_settings(&mut self, ui: &mut Ui) {
        let l = self.lang;
        self.update_card(ui);
        ui.add_space(4.0);
        let before = (self.lang, self.updates);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(tr(l, "Sprache", "Language"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui::segmented(ui, &mut self.lang, &[(Lang::En, "English"), (Lang::De, "Deutsch")], false));
            });
            ui.horizontal(|ui| {
                ui.label(tr(l, "Beim Öffnen nach Updates suchen", "Look for updates when opening"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui::toggle(ui, &mut self.updates));
            });
        });
        if (self.lang, self.updates) != before {
            let p = Prefs { german: self.lang == Lang::De, updates: self.updates };
            self.err = p.save(&self.paths.prefs).err().map(|e| format!("{}: {e}", self.paths.prefs.display()));
        }
        ui.add_space(4.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(tr(l, "Etwas klappt nicht?", "Something does not work?"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui::pill_button(ui, tr(l, "Log-Ordner öffnen", "Open log folder"), false, 0.0).clicked() {
                        open_folder(&self.paths.logs);
                    }
                });
            });
            // The licences ask for these names.
            ui.label(muted("OpenRGB GPL-2.0, PawnIO modules LGPL-2.1, WirelessBattery GPL-3.0, Unslop by Damir Sokolovsky CC BY 4.0"));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drives_in_words() {
        let d = |health, temp, warning| Disk { index: 0, model: String::new(), firmware: String::new(), size: 0, letters: vec![], usb: false, ssd: true, health, temp, hours: None, written: None, spare: None, warning };
        assert_eq!(verdict(&d(Some(82), Some(40), false)), Verdict::Good);
        assert_eq!(verdict(&d(Some(82), Some(75), false)), Verdict::Hot);
        assert_eq!(verdict(&d(Some(9), Some(75), false)), Verdict::Worn);
        assert_eq!(verdict(&d(Some(82), None, true)), Verdict::Failing);
        assert_eq!(verdict(&d(None, None, false)), Verdict::Unknown);
        assert_eq!((bytes(1_000_204_886_016).as_str(), bytes(512_110_190_592).as_str(), bytes(101_998).as_str()), ("1.0 TB", "512 GB", "101 KB"));
    }
}
