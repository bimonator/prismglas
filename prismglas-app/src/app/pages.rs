//! Overview, Drivers and Settings tabs.

use super::*;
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

/// Only for fixed addresses and ones whose variable parts are percent-encoded.
pub(super) fn open_url(url: &str) {
    use windows::core::{w, HSTRING, PCWSTR};
    // SAFETY: both strings live until the call returns; no window, no parameters.
    unsafe { windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), &HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL) };
}

/// Label above value, in five columns of equal width so that they line up between cards.
fn facts(ui: &mut Ui, items: &[(&str, String)]) {
    let w = ui.available_width() / 5.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    for (i, (k, v)) in items.iter().enumerate() {
        let at = rect.left_top() + vec2(w * i as f32, 0.0);
        ui.painter().text(at, Align2::LEFT_TOP, k, FontId::proportional(12.0), ui::text2());
        ui.painter().text(at + vec2(0.0, 18.0), Align2::LEFT_TOP, v, FontId::proportional(16.0), ui::text());
    }
}

/// "3 Monate" / "3 months" since a date like 2026-09-29.
fn age(l: Lang, date: &str, today: (i32, i32)) -> Option<(i32, String)> {
    let mut p = date.split('-').map(|x| x.parse::<i32>().ok());
    let months = (today.0 - p.next()??) * 12 + today.1 - p.next()??;
    Some((months, match months {
        ..=0 => tr(l, "neu", "new").into(),
        1 => tr(l, "1 Monat alt", "1 month old").into(),
        2..=23 => format!("{months} {}", tr(l, "Monate alt", "months old")),
        _ => format!("{} {}", months / 12, tr(l, "Jahre alt", "years old")),
    }))
}

/// The board, how old its BIOS is, and the page of exactly this board. The makers lock out programs, so which one is the newest
/// can only be read there, and installing it stays with the user: a BIOS that breaks off halfway can kill the board.
fn bios_card(ui: &mut Ui, l: Lang, board: &drivers::Board) {
    let now = drivers::today();
    let old = age(l, &board.bios_date, now);
    let page = drivers::bios_url(board);
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui::icon(ui, ui::Icon::Board, ui::text2());
            ui.heading(&board.model);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui::pill_button(ui, if page.is_some() { tr(l, "Passendes BIOS ansehen", "See the matching BIOS") } else { tr(l, "BIOS beim Hersteller suchen", "Look for the BIOS at the maker") }, true, 0.0).clicked() {
                    open_url(page.as_ref().unwrap_or(&drivers::support_url(board)));
                }
                // The address is put together from the name; for a board with an odd one the search helps.
                if page.is_some() && ui::pill_button(ui, tr(l, "Suchen", "Search"), false, 0.0).on_hover_text(tr(l, "Falls die Seite nicht gefunden wird", "In case the page is not found")).clicked() {
                    open_url(&drivers::support_url(board));
                }
            });
        });
        ui.label(format!("{} {}, {}{}", tr(l, "Dein BIOS:", "Your BIOS:"), board.bios, board.bios_date, old.as_ref().map(|a| format!(" ({})", a.1)).unwrap_or_default()));
        ui.label(dim(match old {
            Some((24.., _)) => tr(l, "Schon älter. Sieh nach, ob es für dein Board ein neueres gibt.", "Rather old. See whether there is a newer one for your board."),
            _ => tr(l, "Noch recht frisch. Ein Update lohnt nur, wenn etwas nicht läuft oder der Hersteller eine Sicherheitslücke schließt.", "Still quite fresh. An update only pays off if something does not work or the maker closes a security hole."),
        }));
        egui::CollapsingHeader::new(tr(l, "So geht das Update", "How to update")).show(ui, |ui| {
            for (i, t) in [
                format!("{} {}. {}", tr(l, "Auf der Seite die höchste Nummer nehmen, höher als", "On the page take the highest number, higher than"), board.bios, tr(l, "Buchstabe dahinter oder „Beta“ = Vorabversion, lieber auslassen.", "A letter behind it or \"beta\" = preview, better skip it.")),
                tr(l, "Herunterladen, entpacken und die Datei auf einen USB-Stick (FAT32) legen.", "Download, unpack and put the file on a USB stick (FAT32).").into(),
                format!("{} {}", tr(l, "Neu starten, beim Start Entf drücken und im BIOS öffnen:", "Restart, press Del while starting and open in the BIOS:"), drivers::flash_tool(board)),
                tr(l, "Den PC dabei nie ausschalten. Danach sind BIOS-Einstellungen wie XMP zurückgesetzt.", "Never switch the PC off meanwhile. Afterwards BIOS settings such as XMP are reset.").into(),
            ].iter().enumerate() {
                ui.label(format!("{}. {t}", i + 1));
            }
        });
    });
}

impl App {
    /// Above the control center, only when there is something to say.
    pub(super) fn notices(&mut self, ui: &mut Ui) {
        let l = self.lang;
        // A new version shows up as the button beside "Home".
        if update::get(&self.update) == Update::Installing {
            self.update_card(ui);
            ui.add_space(4.0);
        }
        if self.want_start && !self.starts {
            let (mut on, mut leave) = (false, false);
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui::icon(ui, ui::Icon::Power, ui::err());
                    ui.heading(tr(l, "Startet nicht mit Windows", "Does not start with Windows"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        on = ui::pill_button(ui, tr(l, "Einschalten", "Turn on"), true, 0.0).clicked();
                        leave = ui::pill_button(ui, tr(l, "So lassen", "Leave it"), false, 0.0).clicked();
                    });
                });
                ui.label(dim(if prismglas_sys::windows_11() { tr(l, "Licht und Glas kommen sonst erst, wenn du Prismglas öffnest", "Lights and glass only come back once you open Prismglas") } else { tr(l, "Das Licht kommt sonst erst, wenn du Prismglas öffnest", "The lights only come back once you open Prismglas") }));
            });
            ui.add_space(4.0);
            if on {
                self.set_start(true);
            } else if leave {
                self.want_start = false;
                self.save_prefs();
            }
        }
        let d = driverjob::get(&self.driver_job);
        if d.nvidia.is_some() && matches!(d.step, Step::Ready | Step::Downloading | Step::Installing) {
            self.driver_job_card(ui);
            ui.add_space(4.0);
        }
    }

    pub(super) fn pc_card(&self, ui: &mut Ui, pc: &Pc) {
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
                ui::row(ui, |ui| {
                    ui.label(dim(name));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(value));
                });
            };
            line(tr(l, "Prozessor", "Processor"), pc.cpu.clone());
            if let Some(g) = &pc.gpu {
                line(tr(l, "Grafikkarte", "Graphics card"), g.name.clone());
                line(tr(l, "Grafikkarte jetzt", "Graphics card now"), format!("{} °C, {} % {}, {:.1} / {:.0} GB", g.temp, g.load, tr(l, "Last", "load"), f64::from(g.used) / 1024.0, f64::from(g.total) / 1024.0));
            }
            if let Some(m) = pc.gpu.as_ref().and_then(|g| g.mem_mhz) {
                line(tr(l, "Grafikspeicher-Takt", "Video memory clock"), format!("{m} MHz"));
            }
            line(tr(l, "Arbeitsspeicher", "Memory"), format!("{} / {} GB {}", gib(pc.ram_used), gib(pc.ram_total), tr(l, "belegt", "in use")));
            if let Some(r) = &pc.bios.ram {
                // Slower than sold = the profile is off. JEDEC speed sticks have none, they simply are as fast as sold.
                let xmp = if r.full_speed() { tr(l, "voller Takt", "full speed").to_string() } else { format!("{} {} MHz", tr(l, "XMP aus, möglich", "XMP off, possible"), r.rated) };
                line(tr(l, "Speichertakt", "Memory speed"), format!("{} {} MHz, {xmp}", r.kind, r.now).trim_start().into());
            }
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
                ui::icon(ui, ui::Icon::Warn, ui::err());
                ui.heading(format!("{} {}", r.join(", "), tr(l, "läuft gleichzeitig", "is running too")));
            });
            ui.label(tr(l, "Stört sich mit Prismglas, benutze nur eins von beiden", "Gets in the way of Prismglas, use only one of them"));
        });
        ui.add_space(4.0);
    }

    pub(super) fn disk_card(&self, ui: &mut Ui, d: &Disk) {
        let l = self.lang;
        let v = verdict(d);
        let bad = matches!(v, Verdict::Worn | Verdict::Failing | Verdict::Hot);
        ui::card_live(ui, |ui| {
            ui.horizontal(|ui| {
                let letters: String = d.letters.iter().map(|c| format!("{c}:  ")).collect();
                ui::icon(ui, ui::Icon::Disk, ui::text2());
                ui.heading(format!("{letters}{}", d.model));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(egui::RichText::new(verdict_text(l, v)).color(if bad { ui::err() } else { ui::text2() }));
                    if v != Verdict::Unknown {
                        ui::status_dot(ui, if bad { ui::err() } else { ui::OK });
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

    pub(super) fn battery_card(&mut self, ui: &mut Ui, b: &[Battery]) {
        let l = self.lang;
        let mut ch = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::icon(ui, ui::Icon::Battery, ui::text2());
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
                        ui::num_text(ui.painter(), pos2(rect.right(), rect.center().y), &format!("{} %", x.pct), 14.0, ui::text());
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
        let ctx = ui.ctx().clone();
        let Some((board, list)) = self.drivers.get(&ctx, || (drivers::board(), drivers::installed())) else {
            return ui::skeleton_card(ui, 6);
        };
        // Chipsets come as several drivers of one name: each name once, the newest.
        let mut list: Vec<_> = list.iter().collect();
        list.sort_by(|a, b| (a.class as u8, &a.name, &b.date).cmp(&(b.class as u8, &b.name, &a.date)));
        list.dedup_by(|b, a| a.name == b.name);
        card(ui, |ui| {
            ui.heading(tr(l, "Installiert", "Installed"));
            for d in list {
                ui::row(ui, |ui| {
                    ui::icon(ui, class_icon(d.class), ui::text2());
                    ui.label(&d.name);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // Intel dates its chipset drivers 1968 on purpose, so that they never look newer than others.
                        let (site, url) = drivers::source(d, board);
                        if ui::pill_button(ui, &site, false, 128.0).on_hover_text(tr(l, "Seite des Herstellers", "The maker's page")).clicked() {
                            open_url(&url);
                        }
                        let date = if d.date.as_str() < "1990" { String::new() } else { format!(", {}", d.date) };
                        ui.label(dim(&format!("{}{date}", d.version)));
                    });
                });
            }
        });
        ui.add_space(4.0);
        bios_card(ui, l, board);
    }

    /// Drivers that wait to be installed, without the ones switched off.
    pub(super) fn new_drivers(&self) -> usize {
        let d = driverjob::get(&self.driver_job);
        if d.step != Step::Ready {
            return 0;
        }
        d.windows.iter().filter(|u| !self.driver_skip.contains(&u.id)).count() + usize::from(d.nvidia.is_some_and(|r| !self.driver_skip.contains(&r.version)))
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
                    _ if bad => (ui::Icon::Warn, ui::err()),
                    Step::Ready if all > 0 => (ui::Icon::Download, ui::text()),
                    s if s.busy() || s == Step::Idle => (ui::Icon::Download, ui::text3()),
                    Step::Declined => (ui::Icon::Warn, ui::text3()),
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
                    ui::icon(ui, i, ui::text2());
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
            self.drivers.reset(); // read the new versions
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

    pub(super) fn update_popup(&mut self, ctx: &egui::Context) {
        let Update::Available(r) = update::get(&self.update) else { return };
        if !self.update_ask {
            return;
        }
        let l = self.lang;
        let ((go, later), closed) = ui::modal(ctx, "update", 360.0, |ui| {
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
        if go && !self.demo {
            let c = ctx.clone();
            update::install(&self.update, r, self.paths.logs.join("update"), move || c.request_repaint());
        }
        self.update_ask = !(go || later || closed);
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
                    _ => {
                        check = ui::pill_button(ui, tr(l, "Nach Updates suchen", "Check for updates"), false, 0.0).clicked();
                        self.news |= ui::pill_button(ui, tr(l, "Was ist neu?", "What's new?"), false, 0.0).clicked();
                    }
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
            ui.label(egui::RichText::new(t).color(if st == Update::Failed { ui::err() } else { ui::text2() }));
        });
        let ctx = ui.ctx().clone();
        if check {
            self.check_update(&ctx);
        }
        if let Some(r) = go.filter(|_| !self.demo) {
            update::install(&self.update, r, self.paths.logs.join("update"), move || ctx.request_repaint());
        }
    }

    pub(super) fn tab_settings(&mut self, ui: &mut Ui) {
        let l = self.lang;
        self.update_card(ui);
        ui.add_space(4.0);
        let before = (self.lang, self.updates);
        let mut start = self.starts;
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
            self.save_prefs();
        }
        ui.add_space(4.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::icon(ui, ui::Icon::Power, ui::text2());
                ui.label(tr(l, "Mit Windows starten", "Start with Windows")).on_hover_text(if prismglas_sys::windows_11() { tr(l, "Licht, Glas und Akkuanzeige sind dann von selbst da", "Lights, glass and the battery display are then there by themselves") } else { tr(l, "Licht und Akkuanzeige sind dann von selbst da", "Lights and the battery display are then there by themselves") });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui::toggle(ui, &mut start));
            });
            if self.no_lights {
                ui.horizontal(|ui| {
                    ui::icon(ui, ui::Icon::Bulb, ui::text2());
                    ui.label(tr(l, "Keine Geräte mit Licht gefunden", "No devices with lights found"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui::pill_button(ui, tr(l, "Erneut suchen", "Look again"), false, 0.0).clicked() {
                            self.tab = Tab::Lighting;
                        }
                    });
                });
            } else {
                self.off_row(ui);
            }
        });
        if start != self.starts {
            self.set_start(start);
        }
        ui.add_space(4.0);
        self.report_card(ui);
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
    fn bios_age() {
        let a = |d| age(Lang::En, d, (2026, 12));
        assert_eq!(a("2026-09-29"), Some((3, "3 months old".into())));
        assert_eq!(a("2023-01-05").unwrap().1, "3 years old");
        assert_eq!((a("2026-12-01").unwrap().1.as_str(), a("garbage"), a("")), ("new", None, None));
    }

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
