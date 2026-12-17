<img src="docs/img/logo.png" width="96" alt="Prismglas Logo">

# Prismglas

**Deutsch** · [English](#english)

Eine kleine App für Windows 11: **Glas-Taskleiste**, **Glas-Startmenü**, **Glas-Suche**, **RGB-Beleuchtung**, Lüfterkurven, SSD-Zustand, Akkustand und Treiber-Updates, alles in einem Fenster. Privates Projekt, gebaut mit Rust, wenig Speicher.

![Glas-Reiter](docs/img/glas.png)

## Was kann das?

| Reiter | Was du einstellst |
|---|---|
| **Überblick** | CPU-Temperatur der letzten 5 Minuten, Zustand jeder SSD (Restleben, Temperatur, Betriebsstunden) in klaren Worten, Akkus von Maus und Headset, auf Wunsch auch in der Taskleiste. Warnt, wenn ein anderes Programm dieselben Lüfter und Lichter steuert. |
| **Glas** | Bereich anklicken (Alles, Taskleiste, Startmenü, Suche, Windows-Einstellungen, Explorer), Aussehen wählen: Original, Klar oder Glas. Bilder zeigen, was passiert. Bei Glas kommen Stärke und Farbe dazu. Beim Datei-Explorer wird das **ganze Fenster** zu Glas, auch Dateiliste und Seitenleiste (nur im dunklen Modus). Die Suche bleibt immer lesbar, deshalb gibt es dort kein Klar. |
| **Beleuchtung** | Mainboard und alle Geräte, die OpenRGB kennt (Maus, Tastatur, Headset, RAM ...). Beim Mainboard bekommt jeder Anschluss seinen eigenen Effekt: **blinken lassen**, im Gehäusebild anklicken, wo es leuchtet, Farbe wählen. |
| **Lüfter** | BIOS (Standard), Leise, Normal, Volle Leistung oder eigene Kurve pro Lüfter (5 Punkte, nie unter 20 %). Diagramme zeigen Temperatur und Drehzahl, und welcher Teil der Kurve bei dir gerade zählt. Gilt auch bei geschlossenem Fenster. |
| **Treiber** | Sucht neue Treiber bei NVIDIA und Windows Update und installiert alle **mit einem Klick**: eine Windows-Abfrage, keine fremden Fenster, keine Website. Darunter stehen die installierten Treiber. Für AMD und Intel kommt der Treiber aus Windows Update, dazu ein Link zur neuesten Version. Kein BIOS-Update. |
| **Einstellungen** | Update installieren, Sprache (Englisch oder Deutsch), Logs. |

![Überblick](docs/img/overview.png)
![Beleuchtung](docs/img/lighting.png)
![Lüfter](docs/img/fans.png)
![Treiber](docs/img/drivers.png)

Alle Änderungen gelten **sofort**, ohne „Speichern". Die App startet auf Englisch, Deutsch stellst du unter **Settings** ein.

## Installieren

1. **`Prismglas-Setup.exe`** doppelklicken und bestätigen. Fertig, das Glas ist sofort da und startet ab jetzt mit Windows.
   Windows warnt eventuell („Der Computer wurde durch Windows geschützt"), weil die Datei nicht signiert ist: *Weitere Informationen* → *Trotzdem ausführen*.
2. **Öffnen:** über das Startmenü („Prismglas") oder per Doppelklick auf das Prismglas-Symbol im Infobereich der Taskleiste.
3. **Beleuchtung und Lüfter** richtest du bei Bedarf in der App mit je einem Knopf ein. Die Lüftersteuerung braucht den kostenlosen Treiber [PawnIO](https://pawnio.eu) und fragt einmal nach Administratorrechten.

**Aktualisieren:** Gibt es eine neue Version, zeigt die App **Update installieren**. Einstellungen bleiben. Ein neues Setup von Hand auszuführen geht auch. **Entfernen:** Einstellungen → Apps → Prismglas.

## Verbrauch

Gemessen am 17.12.2026 (Windows 11, i5-12400F), 60 Sekunden im Leerlauf. RAM = privater Speicher, CPU = Anteil eines Kerns.

| Teil | Läuft | RAM | CPU |
|---|---|---|---|
| Glas (Starter) | immer | 2,0 MB | 0,1 % |
| Akkuanzeige | immer | 3,9 MB | 0,05 % |
| Lüfterdienst | nur wenn eingerichtet | 7,5 MB | 0,03 % |
| **Zusammen im Hintergrund** | | **13,4 MB** | **unter 0,2 %** |
| Fenster *Prismglas* | nur solange es offen ist | 77 MB | 0,05 % |

Die Messwerte der CPU sind so klein, dass sie von Messung zu Messung schwanken. Der Starter lag vorher bei etwa 0,8 %: Er durchsucht jetzt nicht mehr alle 2 Sekunden die komplette Prozessliste. Das Beleuchtungsprogramm läuft nur, während du etwas einstellst; dauerhaft im Infobereich wären das noch einmal 31 MB und 0,5 %. Andere Einzelprogramme wurden nicht gemessen. Die kleine DLL im Explorer ist in der Tabelle nicht enthalten (Datei: 0,4 MB).

## Wie funktioniert das?

- **Glas:** Ein kleiner Starter (`glasleiste`) hängt eine winzige DLL in die Windows-Oberfläche (Explorer, Startmenü, Suche) und tauscht dort den Hintergrund-Pinsel gegen Acryl oder durchsichtig. Das Fenster *Prismglas* ist nur die Einstellung dafür und kann zu bleiben.
- **Beleuchtung:** Läuft unsichtbar im Hintergrund, nur solange du etwas einstellst (getestet: Gigabyte B760 GAMING X DDR4). Beim Anmelden wendet der Starter deinen gespeicherten Zustand einmal an.
- **Lüfter:** Ein kleiner Windows-Dienst regelt die Lüfter nach der CPU-Temperatur. Ab 90 °C laufen alle mit 100 %. Fehlt die Temperatur, bleibt ein Lüfter stehen oder wird der Dienst beendet, übernimmt wieder das BIOS. Unterstützt werden Boards mit ITE-Chip (getestet: IT8689E).

## Wenn etwas nicht klappt

| Problem | Lösung |
|---|---|
| Taskleiste bleibt normal | Prismglas öffnen, das startet auch das Glas. Hilft das nicht, steht in `%LOCALAPPDATA%\glasleiste\tap.log`, was passiert ist. |
| Beleuchtung fehlt | Im Reiter Beleuchtung auf **Beleuchtung einrichten** klicken. |
| Alles zurück auf Original | Oben im Reiter Glas auf **Original** klicken, oder im Tray **Beenden**. |

## Grenzen

- SSD-Zustand gibt es für NVMe-Laufwerke. SATA-Laufwerke zeigen höchstens die Temperatur.
- Manche Tastaturen und Mäuse geben ihr Licht nicht frei, sie fehlen dann in der Liste.
- Tasten-Belegung von Tastatur oder Maus ist nicht möglich, nur Beleuchtung.
- Systemsteuerung und Ordnerfenster in einem eigenen Prozess bekommen nur oben Glas.
- Beim NVIDIA-Treiber wird der Bildschirm während der Installation kurz schwarz, das ist normal.
- Windows-Updates können die Oberfläche ändern; dann muss die DLL angepasst werden.
- Adressierbare Anschlüsse (D_LED, 5 V, 3-polig) leuchten erst, wenn unter Beleuchtung die Anzahl der LEDs eingestellt ist (Standard 30). Effekte laufen über die Hardware-Modi des Mainboards (Einfarbig, Atmen, Farbwechsel); „Regenbogen“ ist dort ein Farbwechsel aller LEDs gleichzeitig. Ein echter Lauf-Regenbogen wäre nur per Software-Animation möglich und liefe nur, solange Prismglas offen ist (nicht eingebaut).
- Nur für den privaten Gebrauch auf dem eigenen PC.

---

# English

A small Windows 11 app: **glass taskbar**, **glass Start menu**, **glass search**, **RGB lighting**, fan curves, SSD health, battery levels and driver updates, all in one window. Private project, written in Rust, tiny memory footprint.

![Glass tab](docs/img/glas.png)

## Features

| Tab | What you set |
|---|---|
| **Overview** | CPU temperature of the last 5 minutes, health of every SSD (life left, temperature, hours in use) in plain words, batteries of mouse and headset, also in the taskbar if you like. Warns when another program controls the same fans and lights. |
| **Glass** | Click an area (everything, taskbar, Start menu, search, Windows Settings, File Explorer), pick a look: original, clear or glass. Pictures show what happens. Glass adds strength and color. File Explorer turns to glass as a **whole window**, file list and navigation pane included (dark mode only). Search always stays readable, so it has no clear look. |
| **Lighting** | Motherboard and every device OpenRGB knows (mouse, keyboard, headset, memory ...). Each motherboard connector gets its own effect: **let it blink**, click in the case picture where it shines, pick a color. |
| **Fans** | BIOS (default), Quiet, Normal, Full power or a custom curve per fan (5 points, never below 20 %). Diagrams show temperature and speed, and which part of the curve matters right now. Keeps working with the window closed. |
| **Drivers** | Looks for new drivers at NVIDIA and Windows Update and installs all of them **with one click**: one Windows prompt, no foreign windows, no website. The installed drivers are listed below. AMD and Intel drivers come from Windows Update, plus a link to the latest version. No BIOS updates. |
| **Settings** | Install updates, language (English or German), logs. |

![Overview](docs/img/overview.png)
![Lighting](docs/img/lighting.png)
![Fans](docs/img/fans.png)
![Drivers](docs/img/drivers.png)

Everything applies **instantly**, there is no "Save" button. The app starts in English, German is under **Settings**.

## Install

1. Double-click **`Prismglas-Setup.exe`** and confirm. Done: the glass is there at once and starts with Windows from now on.
   Windows may warn ("Windows protected your PC") because the file is not signed: *More info* → *Run anyway*.
2. **Open** it from the Start menu ("Prismglas") or with a double-click on the Prismglas icon in the taskbar tray.
3. **Lighting and fans** are set up in the app with one button each, if you want them. Fan control needs the free driver [PawnIO](https://pawnio.eu) and asks for administrator rights once.

**Update:** when there is a new version, the app shows **Install update**. Your settings stay. Running a new setup by hand works too. **Remove:** Settings → Apps → Prismglas.

## Footprint

Measured on 2026-12-17 (Windows 11, i5-12400F), 60 seconds idle. RAM = private memory, CPU = share of one core.

| Part | Runs | RAM | CPU |
|---|---|---|---|
| Glass (starter) | always | 2.0 MB | 0.1 % |
| Battery readout | always | 3.9 MB | 0.05 % |
| Fan service | only if set up | 7.5 MB | 0.03 % |
| **Background total** | | **13.4 MB** | **below 0.2 %** |
| *Prismglas* window | only while open | 77 MB | 0.05 % |

The CPU values are so small that they vary from run to run. The starter used about 0.8 % before: it no longer walks the whole process list every 2 seconds. The lighting program only runs while you change something; left in the tray it would add 31 MB and 0.5 %. Other single-purpose tools were not measured. The small DLL inside Explorer is not in the table (file: 0.4 MB).

## How it works

- **Glass:** A small starter (`glasleiste`) loads a tiny DLL into the Windows shell (Explorer, Start menu, search) and swaps the background brush for acrylic or transparent. The *Prismglas* window is only the settings UI and can stay closed.
- **Lighting:** Works invisibly in the background, only while you change something (tested: Gigabyte B760 GAMING X DDR4). At sign-in the starter applies your saved state once.
- **Fans:** A small Windows service drives the fans by CPU temperature. From 90 °C all run at 100 %. If the temperature is missing, a fan stops or the service ends, the BIOS takes over again. Boards with an ITE chip are supported (tested: IT8689E).

## Troubleshooting

| Problem | Fix |
|---|---|
| Taskbar stays normal | Open Prismglas, that starts the glass too. If that does not help, `%LOCALAPPDATA%\glasleiste\tap.log` tells what happened. |
| No lighting | Click **Set up lighting** in the Lighting tab. |
| Back to stock Windows | Click **Original** at the top of the Glass tab, or choose **Exit** in the tray. |

## Limits

- SSD health works for NVMe drives. SATA drives show their temperature at most.
- Some keyboards and mice do not let other programs control their light; they are missing from the list.
- Key remapping of keyboard or mouse is not possible, only lighting.
- Control Panel and folder windows in a process of their own only get glass at the top.
- The screen goes black for a moment while the NVIDIA driver installs, that is normal.
- Windows updates may change the shell; the DLL then needs an update.
- Addressable headers (D_LED, 5 V, 3-pin) only light up once the LED count is set under Lighting (default 30). Effects use the board's hardware modes (solid, breathing, color cycle); "Rainbow" there is a color cycle of all LEDs at once. A true moving rainbow would need a software animation that only runs while Prismglas is open (not built).
- For private use on your own PC only.

## Build it yourself

You need [Rust](https://rustup.rs) (toolchain `x86_64-pc-windows-gnu` with MinGW). `scripts\get-pawnio-modules.ps1` fetches the fan modules once (SHA256-checked), then `scripts\build-setup.ps1` writes `dist\Prismglas-Setup.exe`. The battery fork is expected next to the repository (`-Battery <folder>`).

## Releasing a new version

Raise `version` in `prismglas-app/Cargo.toml` and `prismglas-setup/Cargo.toml`, commit, push, then `scripts\release.ps1 -Notes "What is new"`. It builds the setup and publishes it as a GitHub release; installed copies offer it from then on. A commit alone does not reach anyone. While the repository is private, only someone signed in with the GitHub CLI (`gh`) sees updates.

## Credits

- Lighting engine: [OpenRGB](https://openrgb.org) (GPL-2.0), an unmodified separate program that the app downloads on request; it is not part of this repository.
- Battery readout: fork of [Wireless-Device-Battery-Monitor](https://github.com/krisgfx9/Wireless-Device-Battery-Monitor) (GPL-3.0); the setup contains its source code and the licence, plus the unmodified [HeadsetControl](https://github.com/Sapd/HeadsetControl) (GPL-3.0).
- Fan access: [PawnIO modules](https://github.com/namazso/PawnIO.Modules) (LGPL-2.1).
- Glass idea inspired by TranslucentTB; no code was copied.
- Built with [egui](https://github.com/emilk/egui) and the Rust `windows` crate.
- UI design rules after the *unslop* skill by Damir Sokolovsky ([heydamir.design/unslop](https://heydamir.design/unslop), CC BY 4.0).
