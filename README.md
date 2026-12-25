# Prismglas

**One small app for Windows 10 and 11 instead of a pile of vendor tools.** Glass look, RGB lighting, fans, drivers and your PC's health in one window.

**[Download for Windows 10 and 11](https://github.com/bimonator/prismglas/releases/latest)** · [Deutsch](docs/README.de.md)

![Prismglas, Glass tab](docs/img/glass.png)

## Why

Every part of a PC brings its own program: one for the board, one for the graphics card, one for the lights, one for the taskbar. They are big, they all run in the background, and you have to know where to click.

Prismglas does the everyday things in one place. Click a picture, it applies at once. In the background it needs about 13 MB of memory and below 0.2 % of one CPU core.

## What you get

- **Glass** (Windows 11) for taskbar, Start menu, search, Windows Settings and the tab bar of File Explorer
- **Lighting** for your motherboard and other devices OpenRGB supports (also PS4 and PS5 controllers), plus the Sharkoon SKILLER SGK25 keyboard, on a picture of your case. On that keyboard you can paint your own pictures, key by key, and set the light at its sides (its colors are fixed)
- **Automatic color**: the lights follow the running game or the screen
- **Fans**: quiet, normal, full power or your own curve, smooth or in steps, following the processor or the warmer graphics card
- **Drivers**: NVIDIA and Windows Update with one click, a hint when new ones are out, and the BIOS page of your board
- **Home**: your own tiles for temperatures, load, what fills your drives (with one-click cleanup), network, SSD health and batteries
- **What uses the power**: which programs needed the processor and memory over days, with a hint for unknown ones that work hard
- **Games**: start a Steam game with its own light color and full cooling
- **More from your PC**: short tasks the app checks itself, explained in plain words
- **Profiles** (gaming, work, night) switch fans, lights and glass in one click, in a dark or light app

![Prismglas, Lighting tab](docs/img/lighting.png)

## Install

1. Download `Prismglas-Setup.exe` from the [latest release](https://github.com/bimonator/prismglas/releases/latest) and run it. Everything is inside, also OpenRGB for the lights and the PawnIO driver for the fans. Windows asks for administrator rights once.
2. If Windows says "protected your PC" (the file is not signed): **More info**, then **Run anyway**.
3. Open **Prismglas** from the Start menu. Updates show up inside the app.

Remove it under Settings, Apps. Set everything back to stock Windows with **Original** in the Glass tab.

<details>
<summary><b>Limits</b></summary>

- On Windows 10 there is no glass, everything else works the same.
- Fan control needs a motherboard with an ITE chip (tested: IT8689E). The processor temperature is only read on Intel.
- The driver [PawnIO](https://pawnio.eu) stays when you remove Prismglas, because other programs may use it. It has its own entry in Settings, Apps.
- Automatic color stays in the background while it is on: about 5 MB, plus about 30 MB for the lighting engine while a color from the screen is shown.
- Not every mouse, keyboard or headset lets other programs control its light.
- What goes out: a look for updates and drivers, downloads you start, and a ping to 1.1.1.1 for the answer time on the Home tab. No account, no statistics. Which programs used the power is only written down on your PC, for 30 days, and can be switched off.
- File Explorer only gets glass in the tab and address bar.
- SSD health works for NVMe drives.
- A Windows update can change the shell, then the glass needs an update of Prismglas.

</details>

<details>
<summary><b>How it works</b></summary>

A small starter loads a DLL into the Windows shell and swaps the backgrounds for glass. Lighting runs through [OpenRGB](https://openrgb.org), started invisibly while you change something. A small Windows service drives the fans by CPU temperature; from 90 °C they run at 100 %, and if anything fails the BIOS takes over again. More in the [technical notes](docs/NOTES.md), plans in the [roadmap](docs/ROADMAP.md).

</details>

<details>
<summary><b>Build it yourself</b></summary>

Rust with the `x86_64-pc-windows-gnu` toolchain (MinGW). Run `scripts\get-pawnio-modules.ps1` once, then `scripts\build-setup.ps1`. The battery fork is expected next to the repository (`-Battery <folder>`).

</details>

## Credits

[OpenRGB](https://openrgb.org) (GPL-2.0, separate program, source code next to each release) · [PawnIO](https://pawnio.eu) by namazso (GPL-2.0, signed driver) · battery readout: fork of [Wireless-Device-Battery-Monitor](https://github.com/krisgfx9/Wireless-Device-Battery-Monitor) (GPL-3.0, source and licence are in the setup) with [HeadsetControl](https://github.com/Sapd/HeadsetControl) (GPL-3.0) · [PawnIO modules](https://github.com/namazso/PawnIO.Modules) (LGPL-2.1) · glass idea from TranslucentTB, no code copied · [egui](https://github.com/emilk/egui) · design rules after [unslop](https://heydamir.design/unslop) by Damir Sokolovsky (CC BY 4.0).

Made for my own PC and shared as is, without warranty.
