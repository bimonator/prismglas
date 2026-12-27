# Technical notes

How Prismglas works inside, and what was learned on the way. The project began as "glasleiste" (glass taskbar), a rebuild of TranslucentTB's
core idea in Rust (own code, the GPL source was only read); the starter, its DLL and its config folder still carry that name.

## Folders
| Folder | What it is |
|---|---|
| `prismglas-app` | the window, `prismglas.exe`; also applies and follows the lights in the background |
| `glasleiste` | starter with the tray icon, always running; also writes down the power use |
| `glasleiste-tap` | DLL inside the Windows shell that paints the glass |
| `prismglas-rgb` | lighting: OpenRGB client and the SGK25 keyboard |
| `prismglas-fan`, `prismglas-fansvc` | fan control and its Windows service |
| `prismglas-sys` | what the app reads from the PC: drives, drivers, network, games, power use |
| `prismglas-setup` | installer, a workspace of its own |
| `scripts` | build, release, downloads |

## Starter and DLL
- `glasleiste-tap` (cdylib `glasleiste_tap.dll`): loaded into explorer.exe by XAML Diagnostics.
  Exports `DllGetClassObject`, `DllCanUnloadNow` (always S_FALSE). `TapSite` (IObjectWithSite) ->
  `Watcher` (IVisualTreeServiceCallback2).
- `glasleiste` (exe): `run` (inject + re-inject after Explorer restarts), `restore` (writes `mode=default`).
- Config: `%APPDATA%\glasleiste\config.txt` (`mode=acrylic|blur|clear|default`, `tint=RRGGBBAA`, `blur=<n>`, `start=on|off`, `line=on|off`, `battery=on|off`, `settings=on|off`, `explorer=on|off`; battery default off).
  Created with defaults by `run` if missing. Missing file / `mode=default` = original taskbar.
- Log: `%LOCALAPPDATA%\glasleiste\tap.log` (DLL side; Start menu/search hosts: next to the config, see "Search window"). Starter messages go to stderr/stdout.

## Config
`%APPDATA%\glasleiste\config.txt`, `key=value`, `#` comment, invalid value/unknown key = whole file rejected (previous config kept).
- `mode=acrylic|blur|clear|default`, `tint=RRGGBBAA`: taskbar.
- `start=on|off` (default off): master switch. Off = Start menu AND search untouched, whatever `start_*`/`search_*` say.
- Optional per element, same value formats: `start_mode`, `start_tint` (Start menu), `search_mode`, `search_tint` (search).
- Fallback (per key): `start_mode`/`start_tint` missing -> `mode`/`tint`. `search_mode`/`search_tint` missing -> the
  effective Start menu value (so search follows `start_*`, which follows `mode`/`tint`). Old files keep working.
- An element whose effective mode is `default` is not touched (original restored). Taskbar `mode=default` does not
  stop Start/search from being styled (`start=on` + `start_mode=acrylic`); line/battery still follow the taskbar mode.
- Code: `Config::{taskbar,start,search}_look()` (config.rs); `apply` picks by `Background.start/search`.

## Binding decision
`windows` 0.62.2 has no `Windows.UI.Xaml` (AcrylicBrush, Shapes.Rectangle) and no xamlOM
(IXamlDiagnostics, IVisualTreeService*). So: own `#[interface]` definitions in `ifaces.rs`
with IIDs and vtable order taken from the Windows SDK 10.0.26100 headers
(`um/xamlOM.idl`, `winrt/windows.ui.xaml.shapes.h`, `winrt/windows.ui.xaml.media.h`).

Values are set through the WinRT ABI (activate `AcrylicBrush` with `RoActivateInstance`, then
`IAcrylicBrush::put_BackgroundSource/put_TintColor`, `IShape::put_Fill`), NOT through
`IVisualTreeService::CreateInstance/SetProperty`. Reason: typed, header-verified slots versus
string formats for `CreateInstance` (Color/enum) that cannot be verified without a live test.
Only the vtable prefixes that are actually called are declared.
- `#[interface]` cannot derive from `IInspectable` (windows-core has no `IInspectable_Impl`), so WinRT
  interfaces derive from `IUnknown` and list the three IInspectable slots themselves.
- `windows-core` is a direct dependency only because the macros name the crate; same version as `windows` pulls in.
- `IVisualTreeAdvise` uses the IID of `IVisualTreeService3` with only the first two methods declared.

## Detection of the taskbar background
Every Add event: remember `handle -> (parent, is_frame)` (`is_frame` = Type `Taskbar.TaskbarFrame`
or Name `TaskbarFrame`). A rectangle with Type `Windows.UI.Xaml.Shapes.Rectangle` and Name
`BackgroundFill` counts if walking its parents reaches a frame. Same names as TranslucentTB's
visualtreewatcher.cpp (which uses VisualTreeHelper::GetParent instead of the map).
Each match is logged (`found taskbar BackgroundFill ...`), so the log shows whether detection works.

## Flow
1. `run` finds Explorer via `Shell_TrayWnd`, calls `InitializeXamlDiagnosticsEx` (one try per child process, repeated
   while that Explorer lives: after a refusal every further try of the same process fails) with Explorer's PID, the DLL path, `CLSID_TAP`, and
   its own PID as initialization data.
2. DLL: `SetSite` -> reads starter PID -> `AdviseVisualTreeChange` (separate thread) -> signals
   `Local\glasleiste-ready-<starterPid>`.
3. Config changes: `FindFirstChangeNotificationW` watcher thread -> `DispatcherQueue::TryEnqueue`
   on every UI thread that owns a taskbar background -> apply there.
4. Starter exit (process handle wait in the DLL) -> original fill restored, DLL goes idle. A new `run`
   re-attaches to the pinned DLL (second SetSite just updates starter and re-applies).
5. Explorer exit -> `run` waits (process handle), then polls up to 2 min for the new `Shell_TrayWnd`.
   Second restart within 30 s -> `run` aborts with an error.

## Known limits / skipped
- `mode=blur` falls back to the same AcrylicBrush; `blur=` is parsed but unused. A real Gaussian blur needs
  a `XamlCompositionBrushBase` subclass plus effect interfaces (TranslucentTB: XamlBlurBrush.cpp).
- `mode=clear` = transparent SolidColorBrush (tint ignored).
- No `FillProperty` change callback (if Explorer replaces the Fill
  later, our brush is gone until the next config write), no WM_PAINT black-fill subclass that
  TranslucentTB installs (EnsureSubclass). If the taskbar shows odd artifacts, look there first.
- Cargo cannot set `panic` per package: the whole workspace keeps `panic=unwind` (needed for `catch_unwind`
  in the DLL). The exe is therefore not `panic=abort`.
- Toolchain here is `x86_64-pc-windows-gnu` (no MSVC installed); DLL links the UCRT, fine for Explorer.

## Top line (`line=`)
Rectangle `BackgroundStroke` under a TaskbarFrame (same detection as `BackgroundFill`). While `mode != default`
and `line=off` (default) its Fill becomes a transparent SolidColorBrush; original restored on `line=on`,
`mode=default` and starter exit (TranslucentTB: `SetTaskbarBorderVisibility`, also uses Fill). Log line:
`found taskbar BackgroundStroke ...` - if missing in tap.log on a new build, the element name changed.

## Tray icon (starter, `glasleiste/src/tray.rs`)
`run` spawns a thread with a hidden top-level window (not message-only: needs the `TaskbarCreated` broadcast),
classic `Shell_NotifyIconW` callbacks, icon = icon 1 of the exe. Double click or
menu "Settings" starts `prismglas.exe` (same folder; `--config` passed on; `run` also starts `prismglas.exe --apply` once if lights.txt or the old rgb.json exists), "Quit" =
`process::exit` (DLL restores the taskbar). `glasleiste tray-test` shows only the tray icon (no injection).

## Battery readout in the taskbar (`battery=on|off`, DLL default off, the app writes on)
Looks and behaves like the overlay of WirelessBattery.exe, but is a real XAML element (child 0 of every `SystemTrayFrameGrid`),
so it slides with the taskbar instead of popping up. Shown on every monitor that has a taskbar.
- Data: `%APPDATA%\glasleiste\battery.txt`, written by `WriteReadout` in the fork's `widget.cpp` (atomic), tab-separated:
  `item <glyph hex> <text> [charging] [dim] [low]`, `tip <line>`. Both programs must be updated together (old `headset=` format = nothing shown).
- `battery.rs` turns it into one XAML `Button` (hover plate + tooltip built in), `make_block` loads it with `XamlReader.Load`. Fields are
  untrusted (device names): escaped, cut, glyphs only U+E000..F8FF. Changed content = new Button via `SetAt` in place (no gap).
- Left/right click: `open_battery_menu` posts `WM_APP+3` to window class `WirelessBatteryWnd` (= click on the overlay, opens its menu).
  Right click sets `Handled`, otherwise the taskbar menu opens too.
- Mutex `Local\glasleiste-battery-embedded` is held while a readout is in a tree: the overlay hides. If the XAML fails to load, the
  mutex is missing and the overlay simply stays.
- `battery=off`: the starter holds the same mutex (`folders.rs`, 2 s timer), otherwise the overlay would come back.
- shortcut: colours are the dark-taskbar ones (`shortcut:` comment in battery.rs).

## Second monitor
A taskbar created later (monitor connected/woken up) reports `BackgroundFill` BEFORE its parents, so `in_tree` failed
("outside a TaskbarFrame, ignored") and the bar stayed opaque. `retry_taskbar` looks again via the DispatcherQueue.
Test: toggle "taskbar on all displays"; the log must show `found tray panel`, then `found taskbar BackgroundFill`.

## Windows Settings (SystemSettings.exe), `settings=on`
`settings_mode`/`settings_tint` (missing = `start_*`, then `mode`/`tint`; independent of `start`). Target: Grid `RootPageGrid`, no background of
its own, opaque Mica behind it. Hence AcrylicBrush with **HostBackdrop** (desktop behind the window), not Backdrop; `clear` = acrylic
without tint. Without focus Windows turns host acrylic off; `keep_glass` in the starter prevents that (see next section). Injected by an own poll thread (2 s), because a
suspended Settings process must not hold up the Start menu.

## File Explorer windows (`glasleiste/src/folders.rs`, `glasleiste-tap/src/folder.rs`, `winui.rs`)
**Whole-window glass is switched off since 0.3.2** (`WHOLE_WINDOW` in `glasleiste-tap/src/lib.rs`): on the owner's PC it fell back to grey or black
whenever another window came up, sometimes until Explorer windows were reopened. Cause not found yet. Only the starter's header glass is active.
- Backdrop: the starter sets `DWMWA_SYSTEMBACKDROP_TYPE` = 3 on every `CabinetWClass` window (`EVENT_OBJECT_SHOW`, config switch by a 2 s timer).
  Off / tray "Quit" sets Explorer's own value 4 again.
- File list, navigation pane, status bar are GDI. The DLL replaces `BitBlt`, `FillRect` and `EndBufferedPaint` in the import tables of six system
  libraries: pixels of the plain dark backgrounds (`DARK`) become the premultiplied glass colour, all others opaque. No code is patched. Dark theme only.
- Command bar, Home, Gallery, details pane are WinUI 3: a second XAML Diagnostics connection in the same process
  (`Microsoft.Internal.FrameworkUdk.dll`, endpoint `WinUIVisualDiagConnectionN`). `GetPropertyIndex` wants full names
  (`Microsoft.UI.Xaml.Controls.Panel.Background`). The old brush is kept as an object: its handle alone is forgotten once nothing uses it.
- Control Panel and folder windows in a process of their own are not reached: glass only at the top. The strip of the navigation scrollbar stays dark.
- Keys: `explorer=on|off`, `explorer_mode`, `explorer_tint`.

## Glass without focus (`keep_glass` in `folders.rs`, `stay_active` in the app's `ui.rs`)
Windows replaces glass with a plain colour in inactive windows. On every foreground change the starter sends (now, +15 ms, +150 ms; only
notify messages, no hooks): folder windows `WM_NCACTIVATE(1)`, the inner CoreWindow of Settings `WM_ACTIVATE(WA_ACTIVE)`. Real focus and keyboard
are not touched. Side effect: the window buttons of inactive folder windows look active. Screen captures show at most one plain frame.

## Search window (SearchHost.exe, Win+S / typing in the Start menu), `start=on`
Own look via `search_mode`/`search_tint` (default: follows the Start menu); gated by `start` (see "Config"). Restored on `start=off`, `mode=default`, starter exit.
- **Why it never loaded before:** SearchHost is an **AppContainer** (low IL, token `IsAppContainer=1`; the Start host is a normal
  medium-IL process). `InitializeXamlDiagnosticsEx` returned S_OK, but the AppContainer could not read the DLL (no ACE for
  `ALL APPLICATION PACKAGES`), so nothing loaded and nothing was logged. Next problem after the ACL: the DLL could not
  `OpenProcess` the (medium-IL) starter -> `attach failed: Zugriff verweigert`.
- **ACL:** `run` calls `icacls <dir> /grant *S-1-15-2-1:(OI)(CI)(RX) *S-1-15-2-2:(OI)(CI)(RX)` (ALL APPLICATION PACKAGES + ALL
  RESTRICTED APPLICATION PACKAGES) on the DLL folder and the config folder (`(M)` instead of `(RX)` with `--trace`/`--process`, so
  logs can be written). Best effort, message on stderr if it fails. Needs `(OI)(CI)` so a replaced DLL inherits it.
- **Starter liveness:** the `__inject` child duplicates a SYNCHRONIZE handle of the starter into the target
  (`DuplicateHandle`) and sends its value in the init data: `pid;trace;handle;config path` (handle `0` = DLL opens the starter
  itself, used for Explorer). Old DLL + new starter (or vice versa) do not understand each other: replace both together.
- **Config path:** hosts (Start menu + search) always get the explicit config path (an AppContainer cannot rely on `%APPDATA%`).
  Side effect: `tap.log` of those hosts is written next to `config.txt` (`%APPDATA%\glasleiste`), not `%LOCALAPPDATA%`. An
  AppContainer cannot write there without the `(M)` grant -> no log from SearchHost in normal mode.
- **Injection:** `START_PROCESSES` now contains `SearchHost.exe` (poll every 2 s, only while `start=on`). A freshly started
  SearchHost is plain until the next poll (<= 2 s + attach).
- **Tree (`--trace`):** `Window "Suche"` > ... > `Cortana.UI.Views.TaskbarSearchPage` > `RootGrid` > `OuterBorderGrid` > `BorderGrid`
  > Borders `AppBorder`, `AccentAppBorder` (AcrylicBrush = the grey), `LayerBorder`, `AccentLayerBorder`,
  `TaskbarSearchBackground` (SolidColorBrush layers), `dropshadow` (no brush, left alone). The results list is a
  `HostedWebView2Control` (WebView2) with a transparent page, so it needs no change and stays readable.
- **Targets:** `Anchor::Search` marks the `TaskbarSearchPage`; Borders below it: `AppBorder`/`AccentAppBorder` get the brush,
  `LayerBorder`/`AccentLayerBorder`/`TaskbarSearchBackground` are cleared (like `AcrylicOverlay`). Gated by `start`.
  If both `AppBorder` and `AccentAppBorder` are visible (accent colour on surfaces) the glass is doubled.
- SearchHost replays the Add events each time the window is shown (same handles, no Remove): `register` keeps the first record
  per handle, otherwise it would take our own brush as the "original".
- Test recipe (no Explorer): `glasleiste run --process SearchHost.exe --trace --config <dir>\config.txt`, open with Win+S
  (toggles! check the foreground process is SearchHost), compare screenshots for `mode=default` / `acrylic` / `start=off`.

## prismglas-app (`prismglas.exe`, egui/eframe glow)
Window with the tabs Home / Glass / Lighting / Fans / Drivers / Settings. Writes
`config.txt` (150 ms debounce, atomic, comments + unknown keys kept; keys `mode tint start line battery (kept, default on) start_mode
start_tint search_mode search_tint settings settings_mode settings_tint explorer`; no `search_*` keys = "search follows Start menu"). Lighting state:
`%APPDATA%\prismglas\rgb.json`; UI language: `%APPDATA%\prismglas\app.txt`. All `prismglas_rgb` calls run in one worker thread.
OpenRGB: `%LOCALAPPDATA%\prismglas\openrgb` (`scripts\get-openrgb.ps1`) or `--openrgb-dir`.
Options: `--apply` (headless, errors -> `%LOCALAPPDATA%\prismglas\apply.log`; `glasleiste run` starts it once if lights.txt or the old rgb.json exists),
`--config`, `--rgb-config`, `--openrgb-dir`, `--fan-config`, `--tab overview|glass|lighting|fans|drivers|settings`, `--lang de|en`, `--demo` (fake devices).
Single instance via `Local\Prismglas` + window class `Window Class` (winit default) / title `Prismglas`.
No own manifest (rustc already embeds one; a second one breaks the link); winit sets per-monitor DPI at runtime.
Addressable headers (Gigabyte D_LED1/2: type linear, min 0, max 1024, count 0 until resized): `RgbManager::apply_sized` sends RESIZEZONE per zone name, re-reads the controller, then plans the native mode as before. LED counts per zone name live in rgb.json (`zone_leds`, default 30); worker and `--apply` share `rgbwork::apply_state`. `rgbtest zones|live N1 N2` for diagnosis. No Direct/30 fps animation (Direct and native modes are exclusive per controller).
Look (`prismglas-app/src/ui.rs`): iOS-26 "Liquid Glass" on real window acrylic. Transparent eframe window + `DwmSetWindowAttribute` (backdrop type 3 acrylic, fallback 2 Mica, else solid dark panel; dark mode, round corners, `DwmExtendFrameIntoClientArea -1`). Panels are semi-transparent white on a ~44 % dark tint (`ui::bg`). All widgets (toggle, slider, segmented, pill button, swatch, tile, card) are hand-painted in ui.rs; Segoe UI Variable is read from `%WINDIR%\Fonts` at run time (nothing embedded). Hidden flag `--test-instance` skips the single-instance mutex (tests only).
UI rules (after unslop by Damir Sokolovsky, CC BY 4.0; credit also in `ui.rs` and README): graphite ramp (cards white 7 % + hairline 9 %, no gradients/glows), ONE accent `#0072E6` (white text on it >= 4.5:1; green only for status dots), text roles 92/62/45 % white, weights regular + semibold for titles only, 4 px grid, radii card 16 / control 10 / tab bar + switch + segmented pill, one ease-out curve <= 180 ms, no looping motion, 2 px focus ring (`has_focus`), numbers with fixed-width digits (`ui::num_text`), disabled = grey fill (not only transparent). Test: `--demo --test-instance --config app-test\j\config.txt` (window must be active, else acrylic turns flat grey).
Window: 940x700 start size, min 760x560, not maximized/fullscreen; no eframe persistence (nothing about the window is saved). Tab content scrolls (`ScrollArea::vertical`).
Fans tab (`fans.rs` + `ui::curve_plot`): mode Quiet / Normal / Full power / Custom (custom starts from Normal) in `%APPDATA%\prismglas\fans.json` (`--fan-config`), hand-written flat JSON like rgb.json: `{"mode":"custom","curves":"CPU_FAN=30:25,50:40,...;SYS_FAN1=..."}` (`curves` optional, `*` = shared curve while no fan is known). 5 points, x 20-100 C strictly rising, y rising, never below `MIN_PCT` 20 (`normalize`, `drag_point`, `curve_percent`). The app talks to the fan service through `fansvc.rs`. Test: `--demo --test-instance --config app-test\k\config.txt --fan-config app-test\k\fans.json --tab fans`.

## Fans: PawnIO (`prismglas-fan`, library, read-only by default)
Install PawnIO yourself (admin, Microsoft-signed driver, works with HVCI). Opening the device needs an **elevated** process
(`pawnio_open` -> `0x80070005` otherwise = `FanError::AccessDenied`). Modules (`LpcIO.bin`, `IntelMSR.bin`, `COPYING`; LGPL-2.1, never in git):
`scripts\get-pawnio-modules.ps1` (release 0.2.12, SHA256 `09698897ce19b92f1043a2e322cfcf0b1fe823e0b576971b178a65244fb0af9d`)
-> `%LOCALAPPDATA%\prismglas\pawnio-modules` (`FanHardware::open(Some(dir))` overrides). `PawnIOLib.dll` is loaded at run time
from `%ProgramFiles%\PawnIO`. Test: `target\release\examples\faninfo.exe [--json] [--modules dir]`; as admin: `scripts\faninfo-admin.ps1` -> `app-test\faninfo.txt`.
- Module API (source: PawnIO.Modules `LpcIO.p`/`IntelMSR.p`): LpcIO `ioctl_select_slot[0|1]` (0x2E/0x4E), `ioctl_pio_outb[port,val]`/`ioctl_pio_inb[port]`
  (only register port, 0x25C/D and BARs found by `ioctl_find_bars`), `ioctl_superio_inb/inw[reg]`, `ioctl_superio_outb[reg,val]`;
  IntelMSR `ioctl_read_msr[msr]` (allow-list, 0x1B1/0x1A2 ok). The module does NOT send the ITE entry key: we do (`87 01 55 55`, 0x4E ends `AA`) via `pio_outb`,
  read id (0x20/0x21), `find_bars` (it selects every LDN = unavoidable writes to reg 0x07), LDN 4 base (0x60), exit (reg 0x02 = 0x02, also on error paths).
- Hardware monitor at base+5 (index) / base+6 (data) through the BAR. Only IT8613/8620/8628/8686/8688/8689/8696 (same register family; 8689E: 6 fans, 6 temps, 6 PWM);
  other ITE ids -> `ChipNotSupported`. 16-bit tach regs `0D 0E 0F 80 82 4C` + `18 19 1A 81 83 4D`, RPM = 1.35e6/(2*count), fans 4-6 gated by reg 0x0C bits 4/5/2;
  temps `0x29+i`; PWM ctrl `15 16 17 7F A7 AF` (bit 7 = BIOS curve, duty not shown), duty `63 6B 73 7B A3 AB`. CPU: `TjMax(0x1A2 bits 23:16) - 0x1B1 bits 22:16`.
- Shared ISA bus mutex `Global\Access_ISABUS.HTP.Method` is taken around each chip access (OpenRGB/other tools).
- Writing only through `open_control` (fan service); see "Fan service".

## Fan steps
`"steps":"on"` in fans.json turns the curves into stairs: a level is kept until the temperature is 4 C below the point that raised it, and the
smoothing is twice as slow. Written only when on, so older files stay valid.

## Lights after shutdown
The board's controller keeps the last color on standby power, and Windows starts no program during shutdown. The fix is the BIOS setting
"LEDs in Sleep, Hibernation, and Soft Off States" (Gigabyte); the Lighting tab says so.

## Control center, profiles, light mode
The first tab is made of tiles (`prismglas-app/src/app/center.rs`); order and visibility are `widgets=` in app.txt. `sysinfo.rs` reads load and
traffic every 2 s and the rest every 6 s, only while that tab is open and not minimized. A profile is a folder
`%APPDATA%\prismglas\profiles\<play|work|night>` with copies of fans.json, lights.txt and config.txt. Light mode (`theme=light`) is one palette in
`ui.rs` that cross-fades; only Prismglas, not Windows. With `"gpu":"on"` the fan service follows the warmer of CPU and card (`prismglas-fan/src/gpu.rs`,
nvml.dll from System32 only).

## Fan service (`prismglas-fansvc`, service `PrismglasFan`, LocalSystem)
`install`/`uninstall` (elevated, started by the app) copy to `%ProgramFiles%\Prismglas`, because a SYSTEM service must never load code or modules from a
user-writable folder. State in `%ProgramData%\Prismglas` (`fans.json`, `originals.txt`; users read only). Pipe `\\.\pipe\PrismglasFan`:
`get` / `set <fans.json>`, one line each, strictly parsed. Rules and their tests: `prismglas-fan/src/control.rs`.
- **Confirmed on the board (IT8689E, 2026-12-17):** quiet 21 % = 532 rpm, full = 1790 rpm, ramp down 4 points per tick, off = BIOS again within one tick.
- Only with the mock: stalled fan, missing temperature, hard kill (`originals.txt`), sleep/resume. Uninstall not run yet.
- The version decides about the "update" button: raise the versions of app, fansvc and setup together.

## Setup (`prismglas-setup`, own workspace; `scripts/build-setup.ps1`)
One exe with all files embedded. It starts itself again elevated for the programs in `%ProgramFiles%\Prismglas App` (`/files`, `/remove-files`), since parts of them
(fan service setup, driver installation) run elevated later; registry, shortcut, battery widget and autostart stay unelevated. Until 0.4.1 the programs were in
`%LOCALAPPDATA%\glasleiste\bin`, the update moves them. Files in use (DLL in Explorer) are renamed to `*.oldN`, then Explorer and the hosts are restarted. Starts `glasleiste run` directly
with no window: `conhost --headless` ends at once when started from a window program without standard handles. Update tested live; a first install on a
clean PC and `/uninstall` are not tested.

**Since 0.9** a normal start shows a wizard (`wizard.rs`: Welcome, folder, progress, done; an update skips the folder). `/files <dir>` also unpacks OpenRGB to `<dir>\openrgb`,
runs the unchanged PawnIO installer (`-install -silent`, skipped if 2.2.0 or newer is there) and `prismglas-fansvc.exe install` (`bundle.rs`). The service leaves the fans to the
BIOS until a mode is chosen. Its exit code is a set of bits (`DLL_IN_USE`, `REBOOT`, `*_FAILED`): a failed driver does not stop the rest, the app offers it again (`/drivers`).
- `HKLM\Software\Prismglas`: `InstallDir` (the elevated removal empties that folder, so it is never taken from HKCU) and `Version` (missing = first time with drivers; later updates renew
  the fan part only if its service is still there, so a user who removed it is left alone).
- The folder always ends in `Prismglas App`. Outside of Program Files it is created with rights like there; a folder with other things in it is refused.
- While Windows asks for administrator rights the setup keeps its own file open without write/delete sharing, so it cannot be swapped.
- Look at the wizard without installing: debug build with `PRISMGLAS_PREVIEW=1` (`de` = German).
- Licences: `assets/THIRD_PARTY.txt`; `release.ps1` uploads the source archives of `get-bundled.ps1` next to the setup.

- The setup only runs elevated from its own locked file. Left open: `bcryptprimitives.dll` and `userenv.dll` are linked by Rust's standard library and are looked for
  next to the exe first (GNU ld has no `/DEPENDENTLOADFLAG`). Not tested yet: first install and removal on a clean PC, anything on a real Windows 10.

## Load of the open window (measured 2026-12-25, Home tab, processor time)
| | before | 0.9 |
|---|---|---|
| first 10 s | 14.5 s | 3.3 s |
| afterwards | about 120 ms per second | 34 ms per second |

Causes: every start read all drives (15 s of one core), now `space.txt` keeps the result for a day (`space::cached`); and the load bars glided on every
small change, each step drawing the whole window at full frame rate (`ui::bar`). To find such things: `ctx.repaint_causes()`.

## Windows 10 (`prismglas_sys::windows_11`)
No glass: the taskbar there is not XAML and has no `Taskbar.TaskbarFrame`, folder windows have no system backdrop. The starter injects nothing and only keeps tray, lights and the
power history, the app hides the Glass tab and paints a solid window. Look at it on Windows 11: debug build with `PRISMGLAS_WINDOWS_10=1`.

## Lighting per connector (`prismglas-rgb`, OpenRGB SDK protocol 6)
Since protocol 6 every zone has its own mode list (`UPDATEZONEMODE` 1103), on RGB Fusion 2 boards as a hardware effect. Controllers are addressed by
unique id, not index. A device-wide mode does not clear zone modes: zones without an own look are reset with mode index -1 first.
`lights.txt`: `device=<name>|<effect>|<RRGGBB>|<speed>|<brightness>`, `zone=<name>|<leds>|<place>|<own look or empty>`; "#2" = second device of that name.
Without it the app reads `rgb.json` of version 0.1. The board cannot know where a strip is, so the user places it (`identify` blinks one zone).
**Sharkoon SKILLER SGK25** (258A:0049, `prismglas-rgb/src/keyboard.rs`): the id is shared by many keyboards and wrong *settings* reports (5 and 6) destroy some of
them. The keys take only feature report 8, the live picture of the LEDs (126 x RGB, not stored), and only on a keyboard that names itself so and declares exactly this
report. Written after two open projects for sister models; tried on the real keyboard on 2026-12-24: a single picture is lost while an effect of its own runs, 20 in a row (50 ms apart) stay, after that single ones are enough. The device is opened once, asking for its name before every picture failed now and then. FN + right arrow brings its own effects back. It appears as device 1000 behind those of the server and shows
only still pictures by itself (`Device::played`). Breathing, color cycle and rainbow are played by the background process (`follow.rs`, 20 pictures a second, `--follow`, or `--apply` stays);
it reads `lights.txt` twice a second, waits while the automatic color is on, and ends itself once the effect no longer moves. Watched on the real keyboard on 2026-12-24: smooth, typing unaffected.

**Side light of the SGK25** (`keyboard::edge`, zone "Side light", worked out on 2026-12-25 by reading the keyboard's own program): 16 LEDs, 8 per side, outside of
the live picture. The program puts out three wires per key but only one (red) for these, so their colours are fixed and only the brightness of each can change: no
own colour, by no software. They follow four bytes of the settings page. Read: SET feature 5 `05 83 C6 00 00 00`, GET feature 6 (1032 bytes; 8 header, then 254 of the
page). Bytes 1C..1F of the answer: effect (0 off, 1 wave, 2 colour cycle, 3 still, 4 breathing), colour 0..6 (6 = white; one without red stays dark), brightness 0..4,
speed 0..4. Write: SET feature 6 `06 03 C6 00 00 00 00 00` + the 254 bytes + zeros; it takes effect at once and is stored in flash. FN + AltGr changes the same byte.
**The keyboard writes to any address it is told: B6, the settings page of sister models, is program code here. Only ever C6.** A lost page (seen once: its buffer is
shared with its own storing after FN keys) makes it load factory settings, so a failed write is repeated with the whole page. After pictures it is deaf for up to a
second (error 31). A write drops the picture of the keys, so the side light goes first.

**Modes the server drops** (0.9.1): OpenRGB 1.1 checks every mode it is sent (`SetModeValuesFromMode`) and ignores it without an answer if it has more colours than
`colors_max`. 13 of its drivers, the Logitech G203 Lightsync among them, never set that, so their "Static" and "Breathing" cannot be used: `plan::accepted` leaves them out and
the colour goes LED by LED through "Direct" (breathing is a still colour there). `run` reads the active mode back and reports a dropped one. Not tried on a real G203 yet.
A wireless mouse (PRO 2 LIGHTSPEED) reports 1.3 s after the board, hence `SETTLED` = 2 s.
Open: Radeon RX 7600 XT with subsystem 1458:242A (OpenRGB only knows 1458:2418, also in its newest source on 2026-12-27), and the keyboard 258A:0049 that calls itself
"Gaming Keyboard" (model unknown, nothing is sent to it).

## Automatic colour (`prismglas-app/src/follow.rs`)
`lights_follow=off|game|screen` in app.txt. `--apply` (at login) stays as a background process if it is on, the window starts `--follow`; a mutex keeps it single, it
ends itself when the switch is off. Game: Steam's `RunningAppID` and the main colour of the cover, set once, then the server ends. Other shops and "screen": GDI copy
of the main screen in 96 x 54 once a second, sent through "Direct" only (`RgbManager::paint`), because other modes may be stored in the device. Exclusive full
screen can come out black, then the last colour stays. Measured: about 0.5 % of one core, 3 MB private.

## Glass inside the window (`prismglas-app/src/lens.rs`)
A paint callback copies the framebuffer below a surface into a texture (`glCopyTexImage2D`), a shader bends it at the rim, blurs and tints it. Used for the tab bar,
the selection of segmented controls, pop-ups and a dragged tile. Without GLSL 1.30 a plain surface is drawn. `ui::wiggle` follows Windows' switch "Animation effects".

## What counts as a game (`games::folders`)
Steam's `libraryfolders.vdf`, Epic's manifests, the registry of GOG and Ubisoft, uninstall entries of Blizzard, Riot, EA and Rockstar, `.GamingRoot` of the Xbox app,
and folders with the usual names right on a drive (`NAMES` in space.rs). Only used to add up sizes and to recognize a running game, nothing is deleted there.

## Overview and drivers (`prismglas-sys`)
NVMe health log through `IOCTL_STORAGE_QUERY_PROPERTY` with access 0: no administrator rights. SATA SMART would need them, so only the temperature.
Drivers only through the Windows Update Agent; installing starts `prismglas.exe --install-drivers <GUIDs>` elevated, it searches again and installs only
what Windows Update offers for this PC. The Gigabyte site answers automated requests with 403, so there is only a link. No BIOS updates on purpose.
NVIDIA (`prismglas-app/src/gpu.rs`): the driver search behind nvidia.com (undocumented, may change; then the card says "does not answer"). The installer must
come from `*.download.nvidia.com`; the elevated side copies it to `%ProgramFiles%\Prismglas`, checks the signature of that copy and runs it with
`-s -noreboot Display.Driver HDAudio.Driver Display.PhysX` (only these parts, else NVIDIA adds its app; 0 = done, 1 = restart needed). Windows' 32.0.16.1088 = NVIDIA's 610.88. `driverjob.rs` joins both: one search, one administrator prompt.

## Logo
`assets/logo.png` is the owner's picture, only the letter, the rest transparent. `assets/prismglas.ico` goes into every exe through
`assets/icon.rs` (build scripts, `windres`). `assets/icon64.rgba` is the window icon.

## Updates (`prismglas-app/src/update.rs`, `scripts/release.ps1`)
`releases/latest` of the repository -> tag newer than the app -> `Prismglas-Setup.exe`, SHA256 compared with the `digest` GitHub publishes -> setup with
`/quiet /open`. Anonymous first; a private repository answers 404, then `gh` (signed-in developer) is asked. The hash protects against broken or swapped
downloads, not against a taken-over GitHub account: keep 2FA on.
`prismglas_fan::VERSION` is the version of the fan service. Raise it only when the service changes, otherwise every update asks for administrator rights.

## Power use over time (`prismglas-sys/src/usage.rs`)
`glasleiste.exe run` has a thread of the lowest priority: every 30 s one `NtQuerySystemInformation` (about 2 ms), added up per program name and day.
- `%LOCALAPPDATA%\prismglas\usage.txt`: `day=<days since 1970>|<samples>`, then `app=<name>|<cpu s>|<MB summed>|<peak MB>|<samples>|<path>`. 30 days, written every 5 min.
- `usage=off` in `app.txt` stops it. Deleting the file starts over. No graphics card load per program.
- A warning needs a minute of computing, 5 % of all of it, and Downloads/Temp or an unsigned file below `\Users\`. Programs in `\Windows\` are signed by catalogue, `signed` says no there, so they are left out.

## Painted keyboard
`KEYS` in `prismglas-rgb/src/keyboard.rs` maps key -> LED slot. Not checked key by key yet: left half after the sister model (`row + 6 * column`), arrows, right column and ISO keys are guessed.
Saved as `keys=<RRGGBB per key>` below the `device=` line in `lights.txt`.

## BIOS page
The makers lock out programs (403, captcha), so the app never learns the newest version. `drivers::bios_url` builds the address from the board name; checked in a browser: Gigabyte, ASUS, MSI. ASRock unchecked.
