//! glasleiste TAP: loaded into explorer.exe by XAML Diagnostics. Finds the taskbar's
//! `BackgroundFill` rectangle and swaps its Fill for an AcrylicBrush (config-driven).
//! Every entry point is wrapped in `guard` (catch_unwind): a panic must never reach Explorer.

mod battery;
mod config;
mod folder;
mod ifaces;
mod log;
mod winui;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard};

use windows::core::{implement, w, Error, Interface, Ref, Result, BOOL, GUID, HRESULT, HSTRING, PCWSTR};
use windows::core::{IInspectable, IUnknown};
use windows::Win32::Foundation::{
    CloseHandle, CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, E_POINTER, HANDLE, S_FALSE, S_OK,
};
use windows::Win32::Storage::FileSystem::{
    FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
use windows::Win32::System::Ole::{IObjectWithSite, IObjectWithSite_Impl};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenEventW, OpenProcess, SetEvent, Sleep, WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE, PROCESS_SYNCHRONIZE,
};
use windows::Win32::System::WinRT::{RoActivateInstance, RoGetActivationFactory};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_APP};
use windows::System::{DispatcherQueue, DispatcherQueueHandler};

use config::{Config, Mode};
use ifaces::*;
use log::{log, trace};

/// Keep in sync with the starter exe.
const CLSID_TAP: GUID = GUID::from_u128(0x6f3a9c1e_52d4_4b7a_9e08_31c5a7d2b4f6);
const RECTANGLE_TYPE: &str = "Windows.UI.Xaml.Shapes.Rectangle";
const FRAME_TYPE: &str = "Taskbar.TaskbarFrame";
const BORDER_TYPE: &str = "Windows.UI.Xaml.Controls.Border";
/// Start menu (StartMenuExperienceHost): the Border whose Background is the menu's acrylic.
const START_BORDER: &str = "AcrylicBorder";
/// Tint layer above it (Start menu); made transparent so our tint alone decides the look.
const START_OVERLAY: &str = "AcrylicOverlay";
/// Search UI (SearchHost): the page that anchors it. Its results list is a transparent WebView2, so the
/// grey comes from these Borders: acrylic ones get our brush, solid layers above them are cleared.
const SEARCH_PAGE_TYPE: &str = "Cortana.UI.Views.TaskbarSearchPage";
const SEARCH_GLASS: [&str; 2] = ["AppBorder", "AccentAppBorder"];
const SEARCH_LAYERS: [&str; 3] = ["LayerBorder", "AccentLayerBorder", "TaskbarSearchBackground"];
/// Panel in the tray area that gets the battery text as first child.
const TRAY_GRID_TYPE: &str = "Windows.UI.Xaml.Controls.StackPanel";
const TRAY_GRID_NAME: &str = "SystemTrayFrameGrid";
/// Settings window (SystemSettings): the Grid that fills it, title bar included. No background of its own (Mica is behind it).
const SETTINGS_GRID: &str = "RootPageGrid";
const GRID_TYPE: &str = "Windows.UI.Xaml.Controls.Grid";
/// Window class of WirelessBattery.exe and its "readout clicked" message (WM_WIDGET_CLICK): opens its menu at the cursor.
const BATTERY_WND: PCWSTR = w!("WirelessBatteryWnd");
const BATTERY_CLICK: u32 = WM_APP + 3;
/// Held while at least one battery readout is in the tree; the old widget hides its overlay then.
const EMBEDDED_MUTEX: &str = "Local\\glasleiste-battery-embedded";

static CONFIG: Mutex<Config> = Mutex::new(Config::DEFAULT);
/// True while a starter process is alive; false = hands off, original fill restored.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Bumped on every SetSite; a starter-exit watcher only acts if its generation is still current.
static GEN: AtomicU32 = AtomicU32::new(0);
/// UI-thread dispatcher queues of every thread that owns a taskbar background.
static QUEUES: Mutex<Vec<DispatcherQueue>> = Mutex::new(Vec::new());
/// element handle -> (parent handle, anchor). Needed to prove an element sits in a taskbar / the search page.
static TREE: Mutex<BTreeMap<InstanceHandle, (InstanceHandle, Anchor)>> = Mutex::new(BTreeMap::new());
/// (watcher advised?, config watcher started?)
/// Diagnostic mode: log every Add event to start-tree.log.
static TRACE: AtomicBool = AtomicBool::new(false);
static STARTED: Mutex<(bool, bool)> = Mutex::new((false, false));
/// Battery readout as XAML (see battery.rs); empty = nothing to show.
static BATTERY: Mutex<String> = Mutex::new(String::new());
/// (battery readouts currently in a tree, raw handle of the `EMBEDDED_MUTEX`, 0 = none)
static EMBEDDED: Mutex<(usize, usize)> = Mutex::new((0, 0));

thread_local! {
    /// XAML objects have thread affinity: each UI thread keeps its own backgrounds.
    static BGS: RefCell<Vec<Background>> = const { RefCell::new(Vec::new()) };
    static QUEUE_REGISTERED: Cell<bool> = const { Cell::new(false) };
    /// Tray panels of this UI thread (battery text lives in them).
    static PANELS: RefCell<Vec<TrayPanel>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone, Copy, PartialEq)]
enum Anchor {
    None,
    /// `Taskbar.TaskbarFrame`
    Taskbar,
    /// `Cortana.UI.Views.TaskbarSearchPage` (SearchHost)
    Search,
}

/// Which window a styled element belongs to (decides whose config values apply).
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Taskbar,
    Start,
    Search,
    Settings,
}

/// Taskbar: Rectangle (`Fill`). Start menu/search: Border (`Background`). Settings: Grid (`Background`).
enum Target {
    Shape(IShape),
    Border(IBorder),
    Panel(IPanel),
}

impl Target {
    fn get(&self) -> Result<Option<IBrush>> {
        let mut p: *mut c_void = null_mut();
        // SAFETY: `p` is a valid out slot; a non-null result is an owned reference we adopt.
        unsafe {
            match self {
                Target::Shape(s) => s.get_Fill(&mut p).ok()?,
                Target::Border(b) => b.get_Background(&mut p).ok()?,
                Target::Panel(g) => g.get_Background(&mut p).ok()?,
            }
            Ok(if p.is_null() { None } else { Some(IBrush::from_raw(p)) })
        }
    }

    /// `brush` null clears the property.
    fn put(&self, brush: *mut c_void) -> Result<()> {
        // SAFETY: `brush` is null or a live IBrush the caller holds for the duration of the call.
        unsafe {
            match self {
                Target::Shape(s) => s.put_Fill(brush).ok(),
                Target::Border(b) => b.put_Background(brush).ok(),
                Target::Panel(g) => g.put_Background(brush).ok(),
            }
        }
    }
}

struct Background {
    handle: InstanceHandle,
    target: Target,
    kind: Kind,
    /// Start menu tint layer: cleared instead of replaced by the acrylic brush.
    overlay: bool,
    /// Taskbar top line (`BackgroundStroke`): only hidden, never replaced by glass.
    stroke: bool,
    original: Option<IBrush>,
    applied: bool,
}

/// A `SystemTrayFrameGrid` plus our battery readout (created on first use, kept while the panel lives).
struct TrayPanel {
    handle: InstanceHandle,
    children: IUIElementVector,
    block: Option<Block>,
    inserted: bool,
    shown: String,
}

/// The readout (a XAML Button) with its event registrations; dropping it unregisters the handlers.
struct Block {
    ui: IUIElement,
    /// EventRegistrationTokens (None = that click is not available).
    tapped: Option<i64>,
    right: Option<i64>,
}

impl Drop for Block {
    fn drop(&mut self) {
        // SAFETY: the tokens came from `add_*` on this very element and are removed exactly once.
        unsafe {
            if let Some(t) = self.tapped.take() {
                let _ = self.ui.remove_Tapped(t);
            }
            if let Some(t) = self.right.take() {
                let _ = self.ui.remove_RightTapped(t);
            }
        }
    }
}

/// Click on the readout: WirelessBattery.exe opens its menu, as with its own overlay. Posted, so Explorer never waits.
fn open_battery_menu() {
    // SAFETY: plain Win32 calls with a static class name and a valid out pointer.
    unsafe {
        let Ok(h) = FindWindowW(BATTERY_WND, PCWSTR::null()) else { return log("WirelessBattery window not found") };
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid); // otherwise its menu would not close on a click elsewhere
        if let Err(e) = PostMessageW(Some(h), BATTERY_CLICK, WPARAM(0), LPARAM(0)) {
            log(&format!("battery click failed: {e}"));
        }
    }
}

#[implement(ITappedEventHandler)]
struct TapHandler;

impl ITappedEventHandler_Impl for TapHandler_Impl {
    unsafe fn Invoke(&self, _sender: *mut c_void, _args: *mut c_void) -> HRESULT {
        guard("tapped", E_FAIL, || {
            open_battery_menu();
            S_OK
        })
    }
}

#[implement(IRightTappedEventHandler)]
struct RightTapHandler;

impl IRightTappedEventHandler_Impl for RightTapHandler_Impl {
    unsafe fn Invoke(&self, _sender: *mut c_void, args: *mut c_void) -> HRESULT {
        guard("right tapped", E_FAIL, || {
            // SAFETY: `args` is the event's IRightTappedRoutedEventArgs, borrowed for this call.
            if let Some(a) = unsafe { IRightTappedRoutedEventArgs::from_raw_borrowed(&args) } {
                let _ = unsafe { a.put_Handled(true) }; // no taskbar menu on top of ours
            }
            open_battery_menu();
            S_OK
        })
    }
}

impl Drop for TrayPanel {
    fn drop(&mut self) {
        if self.inserted {
            embedded_sub();
        }
    }
}

/// Count battery readouts in the tree and hold the named mutex while there is one.
fn embedded_add() {
    let mut e = lock(&EMBEDDED);
    e.0 += 1;
    if e.1 == 0 {
        // SAFETY: valid NUL-terminated name; the handle is kept until the last block is gone.
        match unsafe { CreateMutexW(None, false, &HSTRING::from(EMBEDDED_MUTEX)) } {
            Ok(h) => e.1 = h.0 as usize,
            Err(err) => log(&format!("cannot create {EMBEDDED_MUTEX}: {err}")),
        }
    }
}

fn embedded_sub() {
    let mut e = lock(&EMBEDDED);
    e.0 = e.0.saturating_sub(1);
    if e.0 == 0 && e.1 != 0 {
        // SAFETY: the handle was created in `embedded_add` and is closed exactly once.
        unsafe {
            let _ = CloseHandle(HANDLE(e.1 as *mut c_void));
        }
        e.1 = 0;
    }
}

/// Wrapper to move COM pointers into a thread. SAFETY (at use sites): the XAML diagnostics
/// objects are free-threaded proxies; TranslucentTB does the same hand-off.
struct SendBox<T>(T);
// SAFETY: see the type comment; only used for the one-shot hand-offs below.
unsafe impl<T> Send for SendBox<T> {}
impl<T> SendBox<T> {
    fn into_inner(self) -> T {
        self.0
    }
    fn get(&self) -> &T {
        &self.0
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn guard<T>(what: &str, fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        log(&format!("panic caught in {what}"));
        fallback
    })
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    let r = std::thread::Builder::new().name(name.into()).stack_size(128 * 1024).spawn(move || guard("thread", (), f));
    if let Err(e) = r {
        log(&format!("cannot spawn {name}: {e}"));
    }
}

// ---------------------------------------------------------------- COM exports

/// # Safety
/// Standard COM contract: `rclsid`/`riid` readable GUID pointers, `ppv` writable.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(rclsid: *const GUID, riid: *const GUID, ppv: *mut *mut c_void) -> HRESULT {
    guard("DllGetClassObject", E_FAIL, || {
        if rclsid.is_null() || riid.is_null() || ppv.is_null() {
            return E_POINTER;
        }
        // SAFETY: pointers checked non-null above; caller guarantees validity per COM contract.
        unsafe {
            *ppv = null_mut();
            if *rclsid != CLSID_TAP && *rclsid != winui::CLSID_WINUI {
                return CLASS_E_CLASSNOTAVAILABLE;
            }
            let factory: IClassFactory = Factory { winui: *rclsid == winui::CLSID_WINUI }.into();
            factory.query(riid, ppv)
        }
    })
}

/// The DLL is pinned by XAML Diagnostics and owns threads: never unload.
#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

#[implement(IClassFactory)]
struct Factory {
    winui: bool,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<'_, IUnknown>, riid: *const GUID, ppv: *mut *mut c_void) -> Result<()> {
        guard("CreateInstance", Err(E_FAIL.into()), || {
            if !outer.is_null() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let site: IObjectWithSite = TapSite { winui: self.winui, site: Mutex::default() }.into();
            // SAFETY: riid/ppv come straight from the COM caller, which owns their validity.
            unsafe { site.query(riid, ppv).ok() }
        })
    }

    fn LockServer(&self, _lock: BOOL) -> Result<()> {
        Ok(())
    }
}

#[implement(IObjectWithSite)]
struct TapSite {
    /// Site of File Explorer's WinUI library instead of the system XAML.
    winui: bool,
    site: Mutex<Option<IUnknown>>,
}

impl IObjectWithSite_Impl for TapSite_Impl {
    fn SetSite(&self, punksite: Ref<'_, IUnknown>) -> Result<()> {
        guard("SetSite", Err(E_FAIL.into()), || {
            let site = punksite.as_ref().cloned();
            *lock(&self.site) = site.clone();
            match site {
                Some(s) if self.winui => winui::site(&s).inspect_err(|e| log(&format!("WinUI attach failed: {e}"))),
                Some(s) => attach(&s).inspect_err(|e| log(&format!("attach failed: {e}"))),
                None => Ok(()),
            }
        })
    }

    fn GetSite(&self, riid: *const GUID, ppvsite: *mut *mut c_void) -> Result<()> {
        guard("GetSite", Err(E_FAIL.into()), || {
            let site = lock(&self.site).clone().ok_or_else(|| Error::from(E_FAIL))?;
            // SAFETY: riid/ppvsite come straight from the COM caller.
            unsafe { site.query(riid, ppvsite).ok() }
        })
    }
}

// ---------------------------------------------------------------- attach / lifecycle

fn attach(site: &IUnknown) -> Result<()> {
    let diag: IXamlDiagnostics = site.cast()?;
    let Init { pid, trace, handle, config } = read_init(&diag)?;
    config::set_override(config);
    TRACE.store(trace, SeqCst);
    let gen = GEN.fetch_add(1, SeqCst) + 1;
    reload_config();
    reload_battery();
    watch_starter(pid, handle, gen)?;
    ACTIVE.store(true, SeqCst);
    log(&format!("attached, starter pid {pid}, config {:?}", *lock(&CONFIG)));

    let (first, first_cfg) = {
        let mut s = lock(&STARTED);
        let r = (!s.0, !s.1);
        *s = (true, true);
        r
    };
    folder_windows(&lock(&CONFIG).clone());
    if first_cfg {
        spawn("glasleiste-config", watch_config);
    }
    if first {
        let cb: IVisualTreeServiceCallback2 = Watcher { diag: diag.clone() }.into();
        let job = SendBox((diag, cb));
        // Advise from a separate thread: avoids hangs seen with the in-call variant.
        spawn("glasleiste-advise", move || {
            let (diag, cb) = job.into_inner();
            let r = diag.cast::<IVisualTreeAdvise>().and_then(|svc| {
                // SAFETY: `cb` is a live IVisualTreeServiceCallback2; the service AddRefs it.
                unsafe { svc.AdviseVisualTreeChange(cb.as_raw()).ok() }
            });
            match r {
                Ok(()) => log("AdviseVisualTreeChange ok"),
                Err(e) => log(&format!("AdviseVisualTreeChange failed: {e}")),
            }
            signal_ready(pid);
        });
    } else {
        // Re-run while pinned: the existing watcher keeps working, just re-apply.
        broadcast(&lock(&CONFIG).clone());
        signal_ready(pid);
    }
    Ok(())
}

/// Initialization data from the starter: `pid`, or `pid;trace(0|1);handle;config path (may be empty)`.
/// `handle` (0 = none): starter process handle (SYNCHRONIZE) duplicated into this process by the starter;
/// needed in an AppContainer (SearchHost), which may not open the starter itself.
#[derive(Debug, PartialEq)]
struct Init {
    pid: u32,
    trace: bool,
    handle: usize,
    config: Option<std::path::PathBuf>,
}

fn parse_init(s: &str) -> Option<Init> {
    let mut it = s.trim().splitn(4, ';');
    let pid = it.next()?.trim().parse().ok()?;
    let trace = it.next().is_some_and(|t| t.trim() == "1");
    let handle = it.next().and_then(|h| h.trim().parse().ok()).unwrap_or(0);
    let config = it.next().map(str::trim).filter(|p| !p.is_empty()).map(Into::into);
    Some(Init { pid, trace, handle, config })
}

fn read_init(diag: &IXamlDiagnostics) -> Result<Init> {
    let mut data = windows::core::BSTR::new();
    // SAFETY: `data` is a valid out slot; the service allocates a BSTR we then own.
    unsafe { diag.GetInitializationData(&mut data).ok()? };
    parse_init(&data.to_string()).ok_or_else(|| Error::from(E_INVALIDARG))
}

fn signal_ready(pid: u32) {
    let name = HSTRING::from(format!("Local\\glasleiste-ready-{pid}-{}", std::process::id()));
    // SAFETY: plain Win32 calls with a valid name and an owned handle that is closed again.
    unsafe {
        // No event = the starter does not wait for it (non-Explorer hosts).
        if let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, &name) {
            let _ = SetEvent(h);
            let _ = CloseHandle(h);
        }
    }
}

/// When the starter dies, put the original fill back (on the UI threads) and stop applying.
fn watch_starter(pid: u32, handle: usize, gen: u32) -> Result<()> {
    // SAFETY: OpenProcess with SYNCHRONIZE only; handle closed by the waiter thread. A non-zero `handle`
    // was duplicated into this process for us (see `Init`) and is ours to close.
    let raw = if handle != 0 { handle } else { unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid)? }.0 as usize };
    spawn("glasleiste-starter-wait", move || {
        let h = HANDLE(raw as *mut c_void);
        // SAFETY: `h` is the process handle opened above, owned by this thread.
        unsafe {
            WaitForSingleObject(h, INFINITE);
            let _ = CloseHandle(h);
        }
        if GEN.load(SeqCst) == gen {
            ACTIVE.store(false, SeqCst);
            log("starter gone, restoring original fill");
            broadcast(&Config::DEFAULT);
        }
    });
    Ok(())
}

fn reload_config() -> bool {
    match Config::load() {
        Ok(new) => {
            let mut cur = lock(&CONFIG);
            let changed = *cur != new;
            *cur = new;
            changed
        }
        Err(e) => {
            log(&format!("config error (keeping previous): {e}"));
            false
        }
    }
}

fn reload_battery() -> bool {
    let new = battery::load();
    let mut cur = lock(&BATTERY);
    let changed = *cur != new;
    *cur = new;
    changed
}

/// Event-driven (no polling): sleep until the config directory changes.
fn watch_config() {
    let Some(dir) = config::config_dir() else {
        log("APPDATA not set, no live reload");
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    let h = match unsafe {
        FindFirstChangeNotificationW(
            PCWSTR(wide.as_ptr()),
            false,
            FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE,
        )
    } {
        Ok(h) => h,
        Err(e) => {
            log(&format!("cannot watch {}: {e}", dir.display()));
            return;
        }
    };
    log("config watcher running");
    // Logs may live in this directory (--config): only act when the config file itself changed.
    let stamp = || config::config_path().and_then(|p| std::fs::metadata(p).ok()).map(|m| (m.modified().ok(), m.len()));
    let mut last = stamp();
    loop {
        // SAFETY: `h` is a valid change-notification handle for the whole loop.
        unsafe {
            if WaitForSingleObject(h, INFINITE).0 != 0 {
                break;
            }
            Sleep(100); // editors write in bursts
            let _ = FindNextChangeNotification(h);
        }
        let now = stamp();
        let cfg_changed = now != last && reload_config();
        last = now;
        let cfg = *lock(&CONFIG);
        let battery_changed = reload_battery();
        if cfg_changed && ACTIVE.load(SeqCst) {
            log(&format!("config changed: {cfg:?}"));
            broadcast(&cfg);
        } else if battery_changed && ACTIVE.load(SeqCst) {
            dispatch(&cfg, battery_all);
        }
    }
    log("config watcher stopped");
}

// ---------------------------------------------------------------- applying (UI threads only)

fn broadcast(cfg: &Config) {
    folder_windows(cfg);
    dispatch(cfg, |c| {
        apply_all(c);
        battery_all(c);
    });
}

/// File Explorer windows: only the Explorer process has them (this module also runs in Start, Search and Settings).
/// shortcut: whole-window glass (`folder`, `winui`) is off, it fell back to grey or black on focus changes; until that is fixed the
/// starter's glass tab and address bar are all there is.
fn folder_windows(cfg: &Config) {
    if std::env::current_exe().is_ok_and(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("explorer.exe"))) {
        const WHOLE_WINDOW: bool = false;
        folder::set(cfg.explorer_look().filter(|_| WHOLE_WINDOW));
    }
}

/// Run `job` on every registered UI thread.
fn dispatch(cfg: &Config, job: fn(&Config)) {
    let queues = lock(&QUEUES).clone();
    for q in queues {
        let cfg = *cfg;
        let handler = DispatcherQueueHandler::new(move || {
            guard("apply", (), || job(&cfg));
            Ok(())
        });
        if let Err(e) = q.TryEnqueue(&handler) {
            log(&format!("TryEnqueue failed: {e}"));
        }
    }
}

fn apply_all(cfg: &Config) {
    BGS.with(|b| match b.try_borrow_mut() {
        Ok(mut list) => {
            log(&format!("apply_all: {} backgrounds, mode {:?}", list.len(), cfg.mode));
            for bg in list.iter_mut() {
                if let Err(e) = apply(bg, cfg) {
                    log(&format!("apply failed for handle {}: {e}", bg.handle));
                }
            }
        }
        Err(_) => log("apply skipped: backgrounds busy"),
    });
}

/// Battery text on every tray panel of this thread: shown while `battery=on` and there is something to show.
fn battery_all(cfg: &Config) {
    let bat = lock(&BATTERY).clone();
    let show = cfg.battery && !bat.is_empty();
    PANELS.with(|p| match p.try_borrow_mut() {
        Ok(mut list) => {
            for panel in list.iter_mut() {
                if let Err(e) = apply_battery(panel, show.then_some(&bat)) {
                    log(&format!("battery apply failed for handle {}: {e}", panel.handle));
                }
            }
        }
        Err(_) => log("battery skipped: panels busy"),
    });
}

/// `Some(xaml)` = show it (first child), `None` = remove it again.
fn apply_battery(p: &mut TrayPanel, xaml: Option<&String>) -> Result<()> {
    // Where the current readout sits (None = not in the panel).
    let mut at = None;
    if let (true, Some(b)) = (p.inserted, &p.block) {
        let (mut index, mut found) = (0u32, false);
        // SAFETY: `b.ui` is a live UIElement pointer, out slots are valid.
        unsafe { p.children.IndexOf(b.ui.as_raw(), &mut index, &mut found).ok()? };
        at = found.then_some(index);
    }
    let Some(xaml) = xaml else {
        if let Some(i) = at {
            // SAFETY: index just returned by IndexOf on this thread.
            unsafe { p.children.RemoveAt(i).ok()? };
        }
        if p.inserted {
            p.inserted = false;
            embedded_sub();
        }
        p.block = None;
        return Ok(());
    };
    if at.is_some() && p.shown == *xaml {
        return Ok(());
    }
    let new = make_block(xaml)?;
    // SAFETY: `new.ui` is a live UIElement pointer; the vector AddRefs it. Replacing in place = no gap, no flicker.
    unsafe {
        match at {
            Some(i) => p.children.SetAt(i, new.ui.as_raw()).ok()?,
            None => p.children.InsertAt(0, new.ui.as_raw()).ok()?,
        }
    }
    p.block = Some(new);
    p.shown.clone_from(xaml);
    if !p.inserted {
        p.inserted = true;
        embedded_add();
    }
    Ok(())
}

fn make_block(xaml: &str) -> Result<Block> {
    let mut out: *mut c_void = null_mut();
    let h = HSTRING::from(xaml);
    // SAFETY: `h` is a valid HSTRING that outlives the call; a successful Load returns an owned IInspectable we adopt.
    let ui: IUIElement = unsafe {
        let reader: IXamlReaderStatics = RoGetActivationFactory(&HSTRING::from("Windows.UI.Xaml.Markup.XamlReader"))?;
        reader.Load(std::mem::transmute_copy(&h), &mut out).ok()?;
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        IInspectable::from_raw(out).cast()?
    };
    let (tap, right): (ITappedEventHandler, IRightTappedEventHandler) = (TapHandler.into(), RightTapHandler.into());
    let (mut t1, mut t2) = (0i64, 0i64);
    // Clicks are optional: without them the readout is still shown.
    // SAFETY: live element and handlers (the element AddRefs them), valid token slots.
    let (r1, r2) = unsafe { (ui.add_Tapped(tap.as_raw(), &mut t1), ui.add_RightTapped(right.as_raw(), &mut t2)) };
    if r1.is_err() || r2.is_err() {
        log(&format!("battery clicks: {r1:?} {r2:?}"));
    }
    Ok(Block { ui, tapped: r1.is_ok().then_some(t1), right: r2.is_ok().then_some(t2) })
}

fn restore(bg: &mut Background) -> Result<()> {
    if bg.applied {
        let orig = bg.original.as_ref().map_or(null_mut(), |b| b.as_raw());
        bg.target.put(orig)?;
        bg.applied = false;
    }
    Ok(())
}

fn apply(bg: &mut Background, cfg: &Config) -> Result<()> {
    if bg.stroke {
        // Hidden while the taskbar is styled and `line=off`; same recipe as TranslucentTB (transparent brush).
        if cfg.mode == Mode::Default || cfg.line {
            return restore(bg);
        }
        if !bg.applied {
            bg.original = bg.target.get()?;
            if bg.original.is_none() {
                return Ok(());
            }
        }
        bg.target.put(make_brush(&Config { mode: Mode::Clear, ..*cfg }, bg.kind)?.as_raw())?;
        bg.applied = true;
        return Ok(());
    }
    // Each element kind has its own effective mode/tint (see `Config::*_look`).
    let (mode, tint) = match bg.kind {
        Kind::Search => cfg.search_look(),
        Kind::Start => cfg.start_look(),
        Kind::Taskbar => cfg.taskbar_look(),
        Kind::Settings => cfg.settings_look(),
    };
    let mode = if bg.overlay && mode != Mode::Default { Mode::Clear } else { mode };
    let cfg = &Config { mode, tint, ..*cfg };
    if cfg.mode == Mode::Default {
        return restore(bg);
    }
    if !bg.applied {
        // Capture lazily: the property can still be null when the element is first seen.
        bg.original = bg.target.get().inspect_err(|e| log(&format!("step get original: {e}")))?;
        if bg.original.is_none() && bg.kind != Kind::Settings {
            log("fill still null, not touching it yet");
            return Ok(());
        }
    }
    let brush = make_brush(cfg, bg.kind)?;
    log("brush made, applying");
    bg.target.put(brush.as_raw()).inspect_err(|e| log(&format!("step put brush: {e}")))?;
    bg.applied = true;
    Ok(())
}

fn make_brush(cfg: &Config, kind: Kind) -> Result<IBrush> {
    // Settings sits on opaque Mica: only acrylic that samples the desktop can look through, so `clear` = no tint there.
    let settings = kind == Kind::Settings;
    let clear = cfg.mode == Mode::Clear;
    let [r, g, b, a] = if clear { [0; 4] } else { cfg.tint };
    let color = Color { a, r, g, b };
    // SAFETY: RoActivateInstance on a system class; interface methods called on the objects it returned.
    unsafe {
        if clear && !settings {
            let obj = RoActivateInstance(&HSTRING::from("Windows.UI.Xaml.Media.SolidColorBrush"))?;
            obj.cast::<ISolidColorBrush>()?.put_Color(Color { a: 0, r: 0, g: 0, b: 0 }).ok()?;
            obj.cast()
        } else {
            // Backdrop (not HostBackdrop) keeps the effect alive while the taskbar is inactive.
            let factory: IAcrylicBrushFactory = RoGetActivationFactory(&HSTRING::from("Windows.UI.Xaml.Media.AcrylicBrush"))
                .inspect_err(|e| log(&format!("step factory: {e}")))?;
            let (mut inner, mut out): (*mut c_void, *mut c_void) = (null_mut(), null_mut());
            factory.CreateInstance(null_mut(), &mut inner, &mut out).ok().inspect_err(|e| log(&format!("step CreateInstance: {e}")))?;
            if !inner.is_null() {
                drop(IInspectable::from_raw(inner)); // we only need the outer object
            }
            let acrylic = IAcrylicBrush::from_raw(out);
            acrylic.put_BackgroundSource(if settings { ACRYLIC_HOST_BACKDROP } else { ACRYLIC_BACKDROP }).ok().inspect_err(|e| log(&format!("step put_BackgroundSource: {e}")))?;
            acrylic.put_TintColor(color).ok().inspect_err(|e| log(&format!("step put_TintColor: {e}")))?;
            acrylic.cast().inspect_err(|e| log(&format!("step cast brush: {e}")))
        }
    }
}

// ---------------------------------------------------------------- visual tree watcher

#[implement(IVisualTreeServiceCallback2)]
struct Watcher {
    diag: IXamlDiagnostics,
}

impl IVisualTreeServiceCallback_Impl for Watcher_Impl {
    unsafe fn OnVisualTreeChange(&self, relation: ParentChildRelation, element: VisualElement, mutation: i32) -> HRESULT {
        guard("OnVisualTreeChange", E_FAIL, || {
            // BSTRs in `element` are ours and freed on drop, also when we return early.
            self.on_change(&relation, &element, mutation);
            S_OK
        })
    }
}

impl IVisualTreeServiceCallback2_Impl for Watcher_Impl {
    unsafe fn OnElementStateChanged(&self, _element: InstanceHandle, _state: i32, _context: PCWSTR) -> HRESULT {
        S_OK
    }
}

impl Watcher_Impl {
    fn on_change(&self, rel: &ParentChildRelation, el: &VisualElement, mutation: i32) {
        match mutation {
            MUTATION_ADD => {
                let ty = String::from_utf16_lossy(&el.type_name);
                let name = String::from_utf16_lossy(&el.name);
                if TRACE.load(SeqCst) {
                    trace(&format!("{ty}|{name}|{}|{}", el.handle, rel.parent));
                }
                let anchor = if ty == FRAME_TYPE || name == "TaskbarFrame" {
                    Anchor::Taskbar
                } else if ty == SEARCH_PAGE_TYPE {
                    Anchor::Search
                } else {
                    Anchor::None
                };
                lock(&TREE).insert(el.handle, (rel.parent, anchor));
                if ty == RECTANGLE_TYPE && (name == "BackgroundFill" || name == "BackgroundStroke") {
                    if in_tree(rel.parent, Anchor::Taskbar) {
                        register_taskbar(&self.diag, el.handle, &name);
                    } else {
                        self.retry_taskbar(el.handle, name);
                    }
                } else if ty == TRAY_GRID_TYPE && name == TRAY_GRID_NAME {
                    if in_tree(rel.parent, Anchor::Taskbar) {
                        if let Err(e) = self.register_panel(el.handle) {
                            log(&format!("register tray panel {} failed: {e}", el.handle));
                        }
                    } else {
                        log(&format!("{name} {} outside a TaskbarFrame, ignored", el.handle));
                    }
                } else if ty == BORDER_TYPE && (name == START_BORDER || name == START_OVERLAY) {
                    if let Err(e) = register(&self.diag, el.handle, &name, Kind::Start, name == START_OVERLAY, false) {
                        log(&format!("register start {name} {} failed: {e}", el.handle));
                    }
                } else if ty == BORDER_TYPE
                    && (SEARCH_GLASS.contains(&name.as_str()) || SEARCH_LAYERS.contains(&name.as_str()))
                    && in_tree(rel.parent, Anchor::Search)
                {
                    if let Err(e) = register(&self.diag, el.handle, &name, Kind::Search, SEARCH_LAYERS.contains(&name.as_str()), false) {
                        log(&format!("register search {name} {} failed: {e}", el.handle));
                    }
                } else if ty == GRID_TYPE && name == SETTINGS_GRID {
                    if let Err(e) = register(&self.diag, el.handle, &name, Kind::Settings, false, false) {
                        log(&format!("register settings {name} {} failed: {e}", el.handle));
                    }
                }
            }
            MUTATION_REMOVE => {
                lock(&TREE).remove(&el.handle);
                BGS.with(|b| {
                    if let Ok(mut list) = b.try_borrow_mut() {
                        list.retain(|bg| bg.handle != el.handle);
                    }
                });
                // The tree is being rebuilt: forget the panel, a later Add inserts the text again.
                PANELS.with(|p| {
                    if let Ok(mut list) = p.try_borrow_mut() {
                        list.retain(|panel| panel.handle != el.handle);
                    }
                });
            }
            _ => {}
        }
    }

    /// Runs on the UI thread that owns the panel. The insert itself is deferred: changing the tree
    /// from inside its own change callback is asking for trouble.
    fn register_panel(&self, handle: InstanceHandle) -> Result<()> {
        let mut p: *mut c_void = null_mut();
        // SAFETY: valid out slot; on success we own the returned IInspectable reference.
        let obj = unsafe {
            self.diag.GetIInspectableFromHandle(handle, &mut p).ok()?;
            IInspectable::from_raw(p)
        };
        let panel: IPanel = obj.cast()?;
        let mut v: *mut c_void = null_mut();
        // SAFETY: valid out slot; a non-null result is an owned IVector<UIElement> reference we adopt.
        let children = unsafe {
            panel.get_Children(&mut v).ok()?;
            if v.is_null() {
                return Err(E_POINTER.into());
            }
            IUIElementVector::from_raw(v)
        };
        ensure_queue()?;
        log(&format!("found tray panel {handle}"));
        PANELS.with(|p| match p.try_borrow_mut() {
            Ok(mut list) => {
                list.retain(|x| x.handle != handle);
                list.push(TrayPanel { handle, children, block: None, inserted: false, shown: String::new() });
            }
            Err(_) => log("register panel skipped: panels busy"),
        });
        let handler = DispatcherQueueHandler::new(|| {
            guard("battery", (), || {
                let cfg = if ACTIVE.load(SeqCst) { *lock(&CONFIG) } else { Config::DEFAULT };
                battery_all(&cfg);
            });
            Ok(())
        });
        let queue = DispatcherQueue::GetForCurrentThread()?;
        if !queue.TryEnqueue(&handler)? {
            log("TryEnqueue refused (battery)");
        }
        Ok(())
    }

    /// A taskbar created later (second monitor connected or woken up) reports its background before its parents:
    /// look again once the current layout pass is through and the whole branch is known.
    fn retry_taskbar(&self, handle: InstanceHandle, name: String) {
        let diag = SendBox(self.diag.clone());
        let handler = DispatcherQueueHandler::new(move || {
            guard("retry", (), || {
                let parent = lock(&TREE).get(&handle).map(|t| t.0);
                if parent.is_some_and(|p| in_tree(p, Anchor::Taskbar)) {
                    register_taskbar(diag.get(), handle, &name);
                } else {
                    log(&format!("{name} {handle} outside a TaskbarFrame, ignored"));
                }
            });
            Ok(())
        });
        if let Err(e) = DispatcherQueue::GetForCurrentThread().and_then(|q| q.TryEnqueue(&handler)) {
            log(&format!("TryEnqueue failed (retry): {e}"));
        }
    }
}

fn register_taskbar(diag: &IXamlDiagnostics, handle: InstanceHandle, name: &str) {
    if let Err(e) = register(diag, handle, name, Kind::Taskbar, false, name == "BackgroundStroke") {
        log(&format!("register {name} {handle} failed: {e}"));
    }
}

/// Runs on the UI thread that owns the element.
fn register(diag: &IXamlDiagnostics, handle: InstanceHandle, name: &str, kind: Kind, overlay: bool, stroke: bool) -> Result<()> {
    // SearchHost replays the Add events each time the window is shown: keep the first record (it holds the original brush).
    if BGS.with(|b| b.try_borrow().is_ok_and(|l| l.iter().any(|x| x.handle == handle))) {
        return Ok(());
    }
    let mut p: *mut c_void = null_mut();
    // SAFETY: valid out slot; on success we own the returned IInspectable reference.
    let obj = unsafe {
        diag.GetIInspectableFromHandle(handle, &mut p).ok()?;
        IInspectable::from_raw(p)
    };
    let target = match kind {
        Kind::Taskbar => Target::Shape(obj.cast()?),
        Kind::Start | Kind::Search => Target::Border(obj.cast()?),
        Kind::Settings => Target::Panel(obj.cast()?),
    };
    let original = target.get()?;
    let class = original.as_ref().and_then(|b| b.cast::<IInspectable>().ok()?.GetRuntimeClassName().ok());
    log(&format!("found {} {name} {handle}, original brush: {class:?}", if kind == Kind::Taskbar { "taskbar" } else { "host background" }));

    ensure_queue()?;
    let mut bg = Background { handle, target, kind, overlay, stroke, original, applied: false };
    if ACTIVE.load(SeqCst) {
        let cfg = *lock(&CONFIG);
        if let Err(e) = apply(&mut bg, &cfg) {
            log(&format!("initial apply failed: {e}"));
        }
    }
    BGS.with(|b| match b.try_borrow_mut() {
        Ok(mut list) => list.push(bg),
        Err(_) => log("register skipped: backgrounds busy"),
    });
    Ok(())
}

/// Remember this UI thread's dispatcher queue for later broadcasts.
fn ensure_queue() -> Result<()> {
    if !QUEUE_REGISTERED.get() {
        lock(&QUEUES).push(DispatcherQueue::GetForCurrentThread()?);
        QUEUE_REGISTERED.set(true);
    }
    Ok(())
}

/// Walk up from `parent`; true if an element of kind `want` is an ancestor.
fn in_tree(mut cur: InstanceHandle, want: Anchor) -> bool {
    let tree = lock(&TREE);
    for _ in 0..256 {
        match tree.get(&cur) {
            Some(&(_, a)) if a == want => return true,
            Some(&(parent, _)) => cur = parent,
            None => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_data() {
        assert_eq!(parse_init("42"), Some(Init { pid: 42, trace: false, handle: 0, config: None }));
        assert_eq!(parse_init("42;1;88;C:\\a;b\\c.txt"), Some(Init { pid: 42, trace: true, handle: 88, config: Some("C:\\a;b\\c.txt".into()) }));
        assert_eq!(parse_init("7;0;0;"), Some(Init { pid: 7, trace: false, handle: 0, config: None }));
        assert_eq!(parse_init("x;1;"), None);
    }
}
