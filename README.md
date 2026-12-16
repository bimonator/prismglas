# Prismglas

**Deutsch** · [English](#english)

Eine kleine App für Windows 11: **Glas-Taskleiste**, **Glas-Startmenü**, **Glas-Suche**, Akkuanzeige für Headset und Maus und **RGB-Beleuchtung fürs Mainboard**, alles in einem Fenster. Privates Projekt, gebaut mit Rust, wenig Speicher.

![Glas-Reiter](docs/img/glass.png)

## Was kann das?

| Reiter | Was du einstellst |
|---|---|
| **Glas** | Taskleiste, Startmenü und Suche **einzeln**: Original, komplett durchsichtig oder Glas (Acryl). Stärke per Regler, Farbe per Klick. Die dünne Linie oben an der Taskleiste lässt sich ausblenden. |
| **Akku** | Akkustand von Headset und Maus als Text direkt in der Taskleiste. Mit der Maus drüberfahren zeigt den Gerätenamen, Klick öffnet die Bluetooth-Einstellungen. |
| **Beleuchtung** | Mainboard-RGB wie im Gigabyte Control Center: Aus, Einfarbig, Atmen, Farbwechsel, Regenbogen. Farbe, Helligkeit und Tempo per Klick. |
| **Über** | Ordner mit Einstellungen und Logs. |

![Beleuchtung](docs/img/lighting.png)
![Akku](docs/img/battery.png)

Alle Änderungen gelten **sofort**, ohne „Speichern". Ein Klick auf **DE / EN** unten links wechselt die Sprache.

## Einrichten (Schritt für Schritt)

Du brauchst: Windows 11, [Rust](https://rustup.rs) (Toolchain `x86_64-pc-windows-gnu` mit MinGW) und Git.

1. **Bauen**
   ```powershell
   cargo build --release --target-dir target
   ```
2. **Installieren** (kopiert alles nach `%LOCALAPPDATA%\glasleiste\bin` und trägt den Autostart ein)
   ```powershell
   .\target\release\glasleiste.exe install
   ```
3. **Beleuchtungsmotor laden** (OpenRGB, mit Prüfsumme; nur nötig für RGB)
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\get-openrgb.ps1
   ```
4. **Starten** (oder einfach neu anmelden)
   ```powershell
   conhost.exe --headless "$env:LOCALAPPDATA\glasleiste\bin\glasleiste.exe" run
   ```
5. **Öffnen:** Doppelklick auf das blaue Glas-Symbol im Infobereich der Taskleiste (zuerst unter dem Pfeil „Ausgeblendete Symbole", einmal herausziehen). Rechtsklick: Einstellungen / Beenden.

> Beim **ersten Mal** nach dem Installieren Explorer neu starten (Task-Manager → Windows-Explorer → Neu starten), damit die Glas-Datei geladen wird.

## Wie funktioniert das?

- **Glas:** Ein kleiner Starter (`glasleiste`, ca. 7 MB) hängt eine winzige DLL in die Windows-Oberfläche (Explorer, Startmenü, Suche) und tauscht dort den Hintergrund-Pinsel gegen Acryl oder durchsichtig. Das Fenster *Prismglas* ist nur die Einstellung dafür und kann zu bleiben.
- **Beleuchtung:** Prismglas startet bei Bedarf **OpenRGB unsichtbar** im Hintergrund und steuert darüber das Board (getestet: Gigabyte B760 GAMING X DDR4). Beim Anmelden wendet der Starter deinen gespeicherten Zustand einmal an.
- **Akku:** Das Programm [WirelessBattery](#credits) liefert die Werte in die Datei `battery.txt`, die Glasleiste zeigt sie als Text in der Taskleiste.

## Wenn etwas nicht klappt

| Problem | Lösung |
|---|---|
| Taskleiste bleibt normal | Läuft der Starter? (Tray-Symbol da?) Explorer einmal neu starten. In `%LOCALAPPDATA%\glasleiste\tap.log` steht, was passiert ist. |
| Beleuchtung „nicht verfügbar" | Schritt 3 (OpenRGB laden) vergessen? Ordner `%LOCALAPPDATA%\prismglas\openrgb` muss `OpenRGB.exe` enthalten. |
| Alles zurück auf Original | In der App überall **Aus (Original)** wählen, oder im Tray **Beenden**. Beides stellt Windows wieder her. |
| Deinstallieren | `glasleiste.exe uninstall` und den Ordner `%LOCALAPPDATA%\glasleiste` löschen. |

## Grenzen

- Tasten-Belegung von Tastatur oder Maus ist nicht möglich, nur Beleuchtung.
- Windows-Updates können die Oberfläche ändern; dann muss die DLL angepasst werden.
- Adressierbare Anschlüsse (D_LED, 5 V, 3-polig) leuchten erst, wenn unter Beleuchtung die Anzahl der LEDs eingestellt ist (Standard 30). Effekte laufen über die Hardware-Modi des Mainboards (Einfarbig, Atmen, Farbwechsel); „Regenbogen“ ist dort ein Farbwechsel aller LEDs gleichzeitig. Ein echter Lauf-Regenbogen wäre nur per Software-Animation möglich und liefe nur, solange Prismglas offen ist (nicht eingebaut).
- Nur für den privaten Gebrauch auf dem eigenen PC.

---

# English

A small Windows 11 app: **glass taskbar**, **glass Start menu**, **glass search**, battery readout for headset and mouse, and **motherboard RGB lighting**, all in one window. Private project, written in Rust, tiny memory footprint.

![Glass tab](docs/img/glass-en.png)

## Features

| Tab | What you set |
|---|---|
| **Glass** | Taskbar, Start menu and search **separately**: original, fully see-through, or glass (acrylic). Strength slider, one-click colors. The thin line on top of the taskbar can be hidden. |
| **Battery** | Headset and mouse battery as text inside the taskbar. Hover shows the device name, click opens the Bluetooth settings. |
| **Lighting** | Motherboard RGB, simple like Gigabyte Control Center: off, static, breathing, color cycle, rainbow. Color, brightness and speed in a click. |
| **About** | Folders with settings and logs. |

Everything applies **instantly**, there is no "Save" button. Use **DE / EN** at the bottom left to switch language.

## Setup (step by step)

You need: Windows 11, [Rust](https://rustup.rs) (toolchain `x86_64-pc-windows-gnu` with MinGW) and Git.

1. **Build**
   ```powershell
   cargo build --release --target-dir target
   ```
2. **Install** (copies everything to `%LOCALAPPDATA%\glasleiste\bin` and sets autostart)
   ```powershell
   .\target\release\glasleiste.exe install
   ```
3. **Get the lighting engine** (OpenRGB, checksum-verified; only needed for RGB)
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\get-openrgb.ps1
   ```
4. **Start** (or just sign in again)
   ```powershell
   conhost.exe --headless "$env:LOCALAPPDATA\glasleiste\bin\glasleiste.exe" run
   ```
5. **Open:** double-click the blue glass icon in the taskbar tray (first it sits under "Show hidden icons"; drag it out once). Right-click: Settings / Exit.

> The **first time** after installing, restart Explorer (Task Manager → Windows Explorer → Restart) so the glass DLL gets loaded.

## How it works

- **Glass:** A small starter (`glasleiste`, about 7 MB) loads a tiny DLL into the Windows shell (Explorer, Start menu, search) and swaps the background brush for acrylic or transparent. The *Prismglas* window is only the settings UI and can stay closed.
- **Lighting:** Prismglas launches **OpenRGB invisibly** in the background when needed and drives the board through it (tested: Gigabyte B760 GAMING X DDR4). At sign-in the starter applies your saved state once.
- **Battery:** The [WirelessBattery](#credits) program writes the values to `battery.txt`; Glasleiste draws them as text in the taskbar.

## Troubleshooting

| Problem | Fix |
|---|---|
| Taskbar stays normal | Is the starter running (tray icon visible)? Restart Explorer once. `%LOCALAPPDATA%\glasleiste\tap.log` tells what happened. |
| Lighting "not available" | Did you skip step 3? `%LOCALAPPDATA%\prismglas\openrgb` must contain `OpenRGB.exe`. |
| Back to stock Windows | Pick **Off (original)** everywhere in the app, or choose **Exit** in the tray. Both restore Windows. |
| Uninstall | `glasleiste.exe uninstall` and delete `%LOCALAPPDATA%\glasleiste`. |

## Limits

- Key remapping of keyboard or mouse is not possible, only lighting.
- Windows updates may change the shell; the DLL then needs an update.
- Addressable headers (D_LED, 5 V, 3-pin) only light up once the LED count is set under Lighting (default 30). Effects use the board's hardware modes (solid, breathing, color cycle); "Rainbow" there is a color cycle of all LEDs at once. A true moving rainbow would need a software animation that only runs while Prismglas is open (not built).
- For private use on your own PC only.

## Credits

- [OpenRGB](https://openrgb.org) (GPL-2.0) runs as a separate program and is downloaded by `scripts/get-openrgb.ps1`; it is not part of this repository.
- Glass idea inspired by TranslucentTB; no code was copied.
- Battery values come from a patched fork of *Wireless Device Battery Monitor*.
- Built with [egui](https://github.com/emilk/egui) and the Rust `windows` crate.
- UI design rules after the *unslop* skill by Damir Sokolovsky ([heydamir.design/unslop](https://heydamir.design/unslop), CC BY 4.0).
