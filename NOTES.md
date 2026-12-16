# glasleiste - Notes

Private Rust rebuild of TranslucentTB's core idea (own code, GPL reference only read).
Acrylic taskbar on Windows 11 (XAML taskbar) via XAML Diagnostics.

## Layout
- `glasleiste-tap` (cdylib `glasleiste_tap.dll`): loaded into explorer.exe by XAML Diagnostics.
  Exports `DllGetClassObject`, `DllCanUnloadNow` (always S_FALSE). `TapSite` (IObjectWithSite) ->
  `Watcher` (IVisualTreeServiceCallback2).
- `glasleiste` (exe): `run` (inject + re-inject after Explorer restarts), `restore` (writes `mode=default`).
- Config: `%APPDATA%\glasleiste\config.txt` (`mode=acrylic|blur|clear|default`, `tint=RRGGBBAA`, `blur=<n>`, `start=on|off`, `line=on|off`, `battery=on|off`).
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
- `glasleiste-settings` only knows the old keys; it keeps the new ones as unknown lines when saving.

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
1. `run` finds Explorer via `Shell_TrayWnd`, calls `InitializeXamlDiagnosticsEx` (60 x 500 ms, new
   thread and new endpoint name per attempt) with Explorer's PID, the DLL path, `CLSID_TAP`, and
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
classic `Shell_NotifyIconW` callbacks, icon drawn at runtime (32x32 DIB -> CreateIconIndirect). Double click or
menu "Einstellungen" starts `prismglas.exe` (fallback `glasleiste-settings.exe`; same folder; `--config` passed on; `run` also starts `prismglas.exe --apply` once if rgb.json exists), "Beenden" =
`process::exit` (DLL restores the taskbar). Settings app is single-instance (`Local\GlasleisteSettings` mutex,
raises the existing window). `glasleiste tray-test` shows only the tray icon (no injection).

## Battery text in the taskbar (`battery=on|off`, default on)
Real XAML `TextBlock` as child 0 of every `SystemTrayFrameGrid` (StackPanel under a TaskbarFrame), so it
slides with the taskbar (auto-hide) and sits on the glass. Data file `%APPDATA%\glasleiste\battery.txt`
(next to the config; written by WirelessBattery.exe, atomic via rename):
```
headset=50,name=PRO X Wireless Gaming Headset
mouse=88,charging,name=PRO 2 Lightspeed Maus
```
Value 0-100, then optional comma-separated fields: `charging` (appends a lightning bolt), `name=<text>` (tooltip; the writer
replaces commas/control characters with spaces, UTF-8). Unknown fields are ignored; old files without `name=` still work
(tooltip falls back to "Headset" / "Maus"). Missing line = device offline; missing/empty file = nothing shown.
Format `<headset-icon> 50%  <mouse-icon> 88%`. Parsing/format: `glasleiste-tap/src/battery.rs`.
- Same directory watcher as the config (no polling); the file content is compared, so rename/new file is caught.
- Shown only while `battery=on`, `mode != default`, starter alive, text not empty. Otherwise the TextBlock is removed
  again (`battery=off`, `mode=default`, starter exit).
- Created via `RoActivateInstance("...TextBlock")` on the UI thread of the panel; `IPanel::get_Children` gives the
  `IVector<UIElement>` (vtable independent of T, `IUIElementVector` in ifaces.rs, adopted with `from_raw`). The insert is
  enqueued on the thread's DispatcherQueue (not done inside the visual-tree callback). White `SolidColorBrush`, 13 pt,
  vertically centered, 8 px right margin, `IsColorFontEnabled=false` (monochrome emoji). Font family is not set.
- Panel removed by Explorer -> record dropped, next Add event inserts a new TextBlock.
- Mutex `Local\glasleiste-battery-embedded` is held while at least one TextBlock is in a tree, released when the last
  one is removed/dropped. The old widget hides its own overlay while it exists.
- **Interaction** (`lib.rs`, `ifaces.rs`): hover = native tooltip, `ToolTipService.SetToolTip(textBlock, boxed string)` via
  `IToolTipServiceStatics` (one line per device: `<name>: 48 % (lädt)`), updated when the file changes. Click =
  `IUIElement::add_Tapped` with our own `ITappedEventHandler` COM object (`TapHandler`, IID from `windows.ui.xaml.input.h`);
  the handler only spawns a thread that runs `ShellExecuteW("open", "ms-settings:bluetooth")` (never blocks the UI thread,
  inside `guard`). The `Tapped` token is removed (`remove_Tapped`) when the `Block` is dropped (panel removed / DLL reset).
  Chosen over `HyperlinkButton`: no template/style work, the TextBlock keeps look and layout. `IUIElement` declares 67 placeholder
  slots before `add_Tapped` (counted in the SDK header). Not handled: hover highlight, `Handled=true` on the event.
- Log: `found tray panel <handle>` per panel; errors only. If missing, the grid name/type changed (use `--trace`).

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
Window with tabs Glas / Akku / Beleuchtung / Über; replaces `glasleiste-settings` (stays as fallback). Writes
`config.txt` (150 ms debounce, atomic, comments + unknown keys kept; keys `mode tint start line battery start_mode
start_tint search_mode search_tint`; no `search_*` keys = "search follows Start menu"). Lighting state:
`%APPDATA%\prismglas\rgb.json`; UI language: `%APPDATA%\prismglas\app.txt`. All `prismglas_rgb` calls run in one worker thread.
OpenRGB: `%LOCALAPPDATA%\prismglas\openrgb` (`scripts\get-openrgb.ps1`) or `--openrgb-dir`.
Options: `--apply` (headless, errors -> `%LOCALAPPDATA%\prismglas\apply.log`; `glasleiste run` starts it once if rgb.json exists),
`--config`, `--rgb-config`, `--openrgb-dir`, `--tab glas|akku|licht|ueber`, `--lang de|en`, `--demo` (fake devices).
Single instance via `Local\Prismglas` + window class `Window Class` (winit default) / title `Prismglas`.
No own manifest (rustc already embeds one; a second one breaks the link); winit sets per-monitor DPI at runtime.
Addressable headers (Gigabyte D_LED1/2: type linear, min 0, max 1024, count 0 until resized): `RgbManager::apply_sized` sends RESIZEZONE per zone name, re-reads the controller, then plans the native mode as before. LED counts per zone name live in rgb.json (`zone_leds`, default 30); worker and `--apply` share `rgbwork::apply_state`. `rgbtest zones|live N1 N2` for diagnosis. No Direct/30 fps animation (Direct and native modes are exclusive per controller).
Look (`prismglas-app/src/ui.rs`): iOS-26 "Liquid Glass" on real window acrylic. Transparent eframe window + `DwmSetWindowAttribute` (backdrop type 3 acrylic, fallback 2 Mica, else solid dark panel; dark mode, round corners, `DwmExtendFrameIntoClientArea -1`). Panels are semi-transparent white on a ~44 % dark tint (`ui::bg`). All widgets (toggle, slider, segmented, pill button, swatch, tile, card) are hand-painted in ui.rs; Segoe UI Variable is read from `%WINDIR%\Fonts` at run time (nothing embedded). Hidden flag `--test-instance` skips the single-instance mutex (tests only).
UI rules (after unslop by Damir Sokolovsky, CC BY 4.0; credit also in `ui.rs` and README): graphite ramp (cards white 7 % + hairline 9 %, no gradients/glows), ONE accent `#0072E6` (white text on it >= 4.5:1; green only for status dots), text roles 92/62/45 % white, weights regular + semibold for titles only, 4 px grid, radii card 16 / control 10 / tab bar + switch + segmented pill, one ease-out curve <= 180 ms, no looping motion, 2 px focus ring (`has_focus`), numbers with fixed-width digits (`ui::num_text`), disabled = grey fill (not only transparent). Window icon is flat (no gradient). Test: `--demo --test-instance --config app-test\j\config.txt` (window must be active, else acrylic turns flat grey).
