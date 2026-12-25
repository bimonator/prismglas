# Prismglas

**Eine kleine App für Windows 10 und 11 statt vieler Hersteller-Programme.** Glas-Look, RGB-Licht, Lüfter, Treiber und der Zustand deines PCs in einem Fenster.

**[Für Windows 10 und 11 herunterladen](https://github.com/bimonator/prismglas/releases/latest)** · [English](../README.md)

![Prismglas, Reiter Glas](img/glass.png)

## Warum

Jedes Teil im PC bringt sein eigenes Programm mit: eins fürs Mainboard, eins für die Grafikkarte, eins fürs Licht, eins für die Taskleiste. Sie sind groß, laufen alle im Hintergrund, und man muss wissen, wo man klickt.

Prismglas macht die Alltagsdinge an einem Ort. Bild anklicken, gilt sofort. Im Hintergrund braucht es etwa 13 MB Speicher und unter 0,2 % eines CPU-Kerns.

## Was drin ist

- **Glas** (Windows 11) für Taskleiste, Startmenü, Suche, Windows-Einstellungen und die Tab-Leiste im Datei-Explorer
- **Beleuchtung** für Mainboard und andere Geräte, die OpenRGB kann (auch PS4- und PS5-Controller), dazu die Sharkoon SKILLER SGK25, auf einem Bild deines Gehäuses. Auf dieser Tastatur malst du eigene Bilder, Taste für Taste, und stellst die Leiste an den Seiten ein (ihre Farben sind fest)
- **Farbe von selbst**: das Licht folgt dem laufenden Spiel oder dem Bildschirm
- **Lüfter**: leise, normal, volle Leistung oder eigene Kurve, fließend oder in Stufen, nach Prozessor oder der wärmeren Grafikkarte
- **Treiber**: NVIDIA und Windows Update mit einem Klick, ein Hinweis bei neuen, und die BIOS-Seite deines Mainboards
- **Zentrale**: eigene Kacheln für Temperaturen, Auslastung, was deine Laufwerke füllt (mit Aufräumen per Klick), Netzwerk, SSD-Zustand und Akkus
- **Was Leistung frisst**: welche Programme über Tage Prozessor und Speicher brauchten, mit Hinweis auf unbekannte, die viel rechnen
- **Spiele**: ein Steam-Spiel mit eigener Lichtfarbe und voller Kühlung starten
- **Mehr aus deinem PC**: kurze Aufgaben, die die App selbst prüft und einfach erklärt
- **Profile** (Spielen, Arbeit, Nacht) stellen Lüfter, Licht und Glas mit einem Klick um, in hellem oder dunklem Design

![Prismglas, Reiter Beleuchtung](img/lighting.png)

## Installieren

1. `Prismglas-Setup.exe` aus dem [neuesten Release](https://github.com/bimonator/prismglas/releases/latest) laden und starten. Alles ist dabei, auch OpenRGB fürs Licht und der Treiber PawnIO für die Lüfter. Windows fragt einmal nach Administratorrechten.
2. Meldet Windows „Der Computer wurde durch Windows geschützt" (die Datei ist nicht signiert): **Weitere Informationen**, dann **Trotzdem ausführen**.
3. **Prismglas** im Startmenü öffnen. Updates zeigt die App selbst an.

Entfernen unter Einstellungen, Apps. Zurück zum normalen Windows mit **Original** im Reiter Glas.

<details>
<summary><b>Grenzen</b></summary>

- Unter Windows 10 gibt es kein Glas, alles andere läuft gleich.
- Lüftersteuerung braucht ein Mainboard mit ITE-Chip (getestet: IT8689E). Die Prozessor-Temperatur wird nur bei Intel gelesen.
- Der Treiber [PawnIO](https://pawnio.eu) bleibt beim Entfernen von Prismglas da, weil andere Programme ihn nutzen können. Er hat einen eigenen Eintrag unter Einstellungen, Apps.
- Die Farbe von selbst bleibt im Hintergrund aktiv, solange sie an ist: etwa 5 MB, dazu etwa 30 MB für die Licht-Komponente, während eine Farbe vom Bildschirm gezeigt wird.
- Nicht jede Maus, Tastatur oder Headset lässt andere Programme ans Licht.
- Was ins Netz geht: die Suche nach Updates und Treibern, Downloads, die du startest, und ein Ping an 1.1.1.1 für die Antwortzeit in der Zentrale. Kein Konto, keine Statistik. Welche Programme Leistung brauchten, steht nur auf deinem PC, höchstens 30 Tage, und lässt sich abschalten.
- Beim Datei-Explorer werden nur Tab- und Adressleiste zu Glas.
- SSD-Zustand gibt es für NVMe-Laufwerke.
- Ein Windows-Update kann die Oberfläche ändern, dann braucht Prismglas ein Update.

</details>

<details>
<summary><b>Wie es funktioniert</b></summary>

Ein kleiner Starter hängt eine DLL in die Windows-Oberfläche und tauscht die Hintergründe gegen Glas. Das Licht läuft über [OpenRGB](https://openrgb.org), unsichtbar gestartet, während du etwas einstellst. Ein kleiner Windows-Dienst regelt die Lüfter nach der CPU-Temperatur; ab 90 °C laufen sie mit 100 %, und wenn etwas ausfällt, übernimmt das BIOS. Mehr in den [technischen Notizen](NOTES.md) (Englisch).

</details>

<details>
<summary><b>Selbst bauen</b></summary>

Rust mit Toolchain `x86_64-pc-windows-gnu` (MinGW). Einmal `scripts\get-pawnio-modules.ps1`, dann `scripts\build-setup.ps1`. Der Akku-Fork wird neben dem Repository erwartet (`-Battery <Ordner>`).

</details>

## Danke an

[OpenRGB](https://openrgb.org) (GPL-2.0, eigenes Programm, Quellcode liegt bei jedem Release) · [PawnIO](https://pawnio.eu) von namazso (GPL-2.0, signierter Treiber) · Akkuanzeige: Fork von [Wireless-Device-Battery-Monitor](https://github.com/krisgfx9/Wireless-Device-Battery-Monitor) (GPL-3.0, Quellcode und Lizenz liegen im Setup) mit [HeadsetControl](https://github.com/Sapd/HeadsetControl) (GPL-3.0) · [PawnIO modules](https://github.com/namazso/PawnIO.Modules) (LGPL-2.1) · Glas-Idee von TranslucentTB, kein Code übernommen · [egui](https://github.com/emilk/egui) · Gestaltungsregeln nach [unslop](https://heydamir.design/unslop) von Damir Sokolovsky (CC BY 4.0).

Für den eigenen PC gebaut und so geteilt, wie es ist, ohne Gewähr.
