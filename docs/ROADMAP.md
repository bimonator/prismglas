# Roadmap

Leitidee: ein Klick stellt den ganzen PC um. Profile sind der Kleber zwischen Lüftern, Licht, Glas und Energieplan.

## Reihenfolge

Fertig seit 0.4: Profile (Spielen, Arbeit, Nacht), Kontrollzentrale mit wählbaren Kacheln, Hell/Dunkel, GPU-Temperatur in der Lüfterkurve.

| Version | Inhalt | Nutzen | Aufwand |
|---|---|---|---|
| 0.5 | **Sicherung**: Einstellungen und Profile als eine Datei speichern und laden | mittel | klein |
| 0.5 | **Ersteinrichtung** in 3 Klicks (Aussehen, Licht, Lüfter) | hoch für Freunde | mittel |
| 0.5 | **Autostart-Manager** (an/aus, nichts löschen) | hoch | mittel |
| fertig | **Lichtfarbe automatisch** nach Spiel oder Bildschirm (statt eines Profils pro Spiel) | hoch | mittel |
| 0.6 | **Verlauf** für CPU, RAM, Grafikkarte; **Meldungen** bei heißer oder kranker SSD | mittel | mittel |
| 1.0 | **Öffentlich**: Signatur, Repo öffentlich, Tests auf fremden PCs, Knopf „PC-Bericht kopieren“ | Voraussetzung | Signatur kostet Geld |

## Eigene Ideen

- „Alles wie vorher“: ein Knopf setzt Glas, Licht und Lüfter auf Windows und BIOS zurück.
- Profile auch im Tray-Menü.
- Licht aus, wenn der Bildschirm gesperrt ist.
- Nachtprofil nach Uhrzeit.
- Grafiktreiber davor schützen, dass Windows Update ihn zurückdreht.

## Später, erst bei echtem Bedarf

- FPS, Frametimes und 1%-Lows (über PresentMon, ohne Eingriff ins Spiel). Ein Overlay im Spiel kann Anti-Cheat auslösen.
- App-Lautstärke und Gerätewechsel. Windows kann das schon ordentlich.

## Bewusst nicht

- **Theme-Marktplatz und Plugins**: fremder Code in einer App mit Dienst mit Systemrechten, dazu laufende Pflege. Presets als Datei importieren reicht.
- **Equalizer**: braucht einen Audiotreiber.
- **Desktop-Widgets**: kosten dauerhaft Speicher, die Zentrale in der App reicht.
- **Windows-„Optimierungen“, RAM- und Registry-Cleaner**: kaum Nutzen, machen Dinge kaputt.
- **Mica und Ganzfenster-Glas** ausbauen, bevor der Explorer-Fehler gelöst ist.
