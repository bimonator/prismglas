//! `explorer=on`: the parts of folder windows made with WinUI 3 (command bar, Home, Gallery). Same XAML Diagnostics as for the
//! taskbar, only served by the WinUI library that File Explorer itself has loaded. Brushes are made and set through the
//! diagnostics service, so no WinUI interface has to be declared here.

#![allow(non_snake_case, dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::sync::Mutex;

use windows::core::{implement, interface, s, w, Interface, Result, BSTR, GUID, HRESULT, HSTRING, PCWSTR};
use windows::core::{IInspectable, IUnknown, IUnknown_Vtbl};
use windows::Win32::Foundation::{E_FAIL, HMODULE, S_OK};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW, GetProcAddress, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};

use crate::ifaces::*;
use crate::log::log;

pub const CLSID_WINUI: GUID = GUID::from_u128(0x6f3a9c1e_52d4_4b7a_9e08_31c5a7d2b4f7);

type InitFn = unsafe extern "system" fn(PCWSTR, u32, PCWSTR, PCWSTR, GUID, PCWSTR) -> HRESULT;

/// Once per process, as soon as a folder window is there (before that its WinUI library is not loaded).
pub fn attach() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        crate::spawn("glasleiste-winui", || {
            for _ in 0..40 {
                match connect() {
                    Some(hr) if hr.is_ok() => return,
                    Some(hr) => log(&format!("WinUI diagnostics: {hr:?}")),
                    None => {}
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            log("WinUI diagnostics: gave up, the command bar stays as it is");
        });
    });
}

fn connect() -> Option<HRESULT> {
    // SAFETY: only libraries that are loaded already; the export has this signature (xamlOM.idl); all strings live until the call returns.
    unsafe {
        GetModuleHandleW(w!("Microsoft.UI.Xaml.dll")).ok()?;
        let m = GetModuleHandleW(w!("Microsoft.Internal.FrameworkUdk.dll")).ok()?;
        let init: InitFn = std::mem::transmute(GetProcAddress(m, s!("InitializeXamlDiagnosticsEx"))?);
        let mut me = HMODULE::default();
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(attach as *const () as *const u16),
            &mut me,
        )
        .ok()?;
        let mut path = [0u16; 1024];
        GetModuleFileNameW(Some(me), &mut path);
        static N: AtomicU32 = AtomicU32::new(0);
        let name = HSTRING::from(format!("WinUIVisualDiagConnection{}", N.fetch_add(1, SeqCst) + 1));
        Some(init(PCWSTR(name.as_ptr()), std::process::id(), w!(""), PCWSTR(path.as_ptr()), CLSID_WINUI, PCWSTR::null()))
    }
}

/// The diagnostics site of the WinUI library (from `TapSite::SetSite`).
pub fn site(site: &IUnknown) -> Result<()> {
    let svc = crate::SendBox(site.cast::<ITreeService>()?);
    crate::spawn("glasleiste-winui-advise", move || {
        let svc = svc.into_inner();
        let cb: IVisualTreeServiceCallback2 = Watcher { svc: svc.clone() }.into();
        // SAFETY: `cb` is a live callback object; the service AddRefs it.
        let hr = unsafe { svc.AdviseVisualTreeChange(cb.as_raw()) };
        log(&format!("WinUI tree: {hr:?}"));
    });
    Ok(())
}

/// Controls whose first Grid paints the opaque background.
const PAGES: [&str; 4] = ["CommandBarControl", "HomeView", "Gallery", "DetailsPane"];

fn is_page(type_name: &str) -> bool {
    type_name.strip_prefix("FileExplorerExtensions.").is_some_and(|t| PAGES.iter().any(|p| t.starts_with(p)))
}

struct Panel {
    svc: ITreeService,
    handle: InstanceHandle,
    /// Tool bar on top of a page: only made transparent.
    bar: bool,
    /// Index of the `Background` property and the brush it had (None = not changed at the moment). The object is kept, its
    /// handle alone would be forgotten by the service once nothing uses the brush any more.
    index: u32,
    original: Option<IInspectable>,
}

/// Wanted colour as `#AARRGGBB` text, empty = original look; the number grows with every change.
static WANT: Mutex<(u32, String)> = Mutex::new((0, String::new()));
static CHANGE: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// XAML objects belong to the thread of their window.
    static PAGES_SEEN: RefCell<BTreeSet<InstanceHandle>> = const { RefCell::new(BTreeSet::new()) };
    /// Not dropped with the thread: XAML is gone by then, and letting go of its objects could crash Explorer.
    static PANELS: ManuallyDrop<RefCell<Vec<Panel>>> = const { ManuallyDrop::new(RefCell::new(Vec::new())) };
    static DONE: Cell<u32> = const { Cell::new(0) };
}

/// Any thread; the windows take it over the next time they draw (`sync`).
pub fn set(argb: Option<u32>) {
    let mut w = crate::lock(&WANT);
    *w = (w.0 + 1, argb.map(|c| format!("#{c:08X}")).unwrap_or_default());
    CHANGE.store(w.0, SeqCst);
}

/// Called whenever a window thread draws: cheap unless something changed.
pub fn sync() {
    let now = CHANGE.load(SeqCst);
    if DONE.get() != now {
        DONE.set(now);
        let want = crate::lock(&WANT).1.clone();
        PANELS.with(|p| {
            if let Ok(mut list) = p.try_borrow_mut() {
                for panel in list.iter_mut() {
                    paint(panel, &want);
                }
            }
        });
    }
}

fn paint(p: &mut Panel, want: &str) {
    // SAFETY: handles came from this service on this thread; BSTRs are taken over by the callee; out slots are valid.
    let r = unsafe {
        if want.is_empty() {
            let Some(old) = p.original.take() else { return };
            let mut h = 0;
            p.svc.cast::<IXamlDiagnostics>().and_then(|d| d.GetHandleFromIInspectable(old.as_raw(), &mut h).ok()).and_then(|()| p.svc.SetProperty(p.handle, h, p.index).ok())
        } else {
            (|| {
                if p.original.is_none() {
                    p.svc.GetPropertyIndex(p.handle, if p.bar { w!("Microsoft.UI.Xaml.Controls.Control.Background") } else { w!("Microsoft.UI.Xaml.Controls.Panel.Background") }, &mut p.index).ok()?;
                    let (mut h, mut obj) = (0, std::ptr::null_mut());
                    p.svc.GetProperty(p.handle, p.index, &mut h).ok()?;
                    p.svc.cast::<IXamlDiagnostics>()?.GetIInspectableFromHandle(h, &mut obj).ok()?;
                    p.original = Some(IInspectable::from_raw(obj));
                }
                let mut brush = 0;
                p.svc.CreateInstance(BSTR::from("Microsoft.UI.Xaml.Media.SolidColorBrush"), BSTR::from(if p.bar { "#00000000" } else { want }), &mut brush).ok()?;
                p.svc.SetProperty(p.handle, brush, p.index).ok()
            })()
        }
    };
    if let Err(e) = r {
        log(&format!("WinUI background {}: {e}", p.handle));
    }
}

#[implement(IVisualTreeServiceCallback2)]
struct Watcher {
    svc: ITreeService,
}

impl IVisualTreeServiceCallback_Impl for Watcher_Impl {
    /// Runs on the thread of the window.
    unsafe fn OnVisualTreeChange(&self, rel: ParentChildRelation, el: VisualElement, mutation: i32) -> HRESULT {
        crate::guard("WinUI tree change", E_FAIL, || {
            if mutation == MUTATION_REMOVE {
                PAGES_SEEN.with_borrow_mut(|s| s.remove(&el.handle));
                PANELS.with(|l| l.borrow_mut().retain(|p| p.handle != el.handle));
            } else if mutation == MUTATION_ADD {
                let ty = String::from_utf16_lossy(&el.type_name);
                if is_page(&ty) {
                    PAGES_SEEN.with_borrow_mut(|s| s.insert(el.handle));
                    return S_OK;
                }
                let bar = ty == "Microsoft.UI.Xaml.Controls.CommandBar" && matches!(&*String::from_utf16_lossy(&el.name), "FileExplorerCommandBar" | "FileExplorerSecondaryCommandBar");
                if bar || (ty == "Microsoft.UI.Xaml.Controls.Grid" && PAGES_SEEN.with_borrow(|s| s.contains(&rel.parent))) {
                    let mut panel = Panel { svc: self.svc.clone(), handle: el.handle, bar, index: 0, original: None };
                    let want = crate::lock(&WANT).1.clone();
                    paint(&mut panel, &want);
                    log(&format!("folder page {} {want}", el.handle));
                    PANELS.with(|l| l.borrow_mut().push(panel));
                }
            }
            S_OK
        })
    }
}

impl IVisualTreeServiceCallback2_Impl for Watcher_Impl {
    unsafe fn OnElementStateChanged(&self, _: InstanceHandle, _: i32, _: PCWSTR) -> HRESULT {
        S_OK
    }
}

/// IVisualTreeService3 (which contains 1 and 2) up to the last method used here.
#[interface("0E79C6E0-85A0-4BE8-B41A-655CF1FD19BD")]
unsafe trait ITreeService: IUnknown {
    fn AdviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
    fn UnadviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
    fn GetEnums(&self, count: *mut u32, enums: *mut *mut c_void) -> HRESULT;
    fn CreateInstance(&self, type_name: BSTR, value: BSTR, out: *mut InstanceHandle) -> HRESULT;
    fn GetPropertyValuesChain(&self, h: InstanceHandle, ns: *mut u32, s: *mut *mut c_void, np: *mut u32, p: *mut *mut c_void) -> HRESULT;
    fn SetProperty(&self, h: InstanceHandle, value: InstanceHandle, index: u32) -> HRESULT;
    fn ClearProperty(&self, h: InstanceHandle, index: u32) -> HRESULT;
    fn GetCollectionCount(&self, h: InstanceHandle, count: *mut u32) -> HRESULT;
    fn GetCollectionElements(&self, h: InstanceHandle, start: u32, count: *mut u32, items: *mut *mut c_void) -> HRESULT;
    fn AddChild(&self, parent: InstanceHandle, child: InstanceHandle, index: u32) -> HRESULT;
    fn RemoveChild(&self, parent: InstanceHandle, index: u32) -> HRESULT;
    fn ClearChildren(&self, parent: InstanceHandle) -> HRESULT;
    fn GetPropertyIndex(&self, h: InstanceHandle, name: PCWSTR, index: *mut u32) -> HRESULT;
    fn GetProperty(&self, h: InstanceHandle, index: u32, value: *mut InstanceHandle) -> HRESULT;
}

#[cfg(test)]
mod tests {
    #[test]
    fn pages() {
        assert!(super::is_page("FileExplorerExtensions.CommandBarControl_Wave1") && super::is_page("FileExplorerExtensions.HomeViewControl_Wave2"));
        assert!(!super::is_page("FileExplorerExtensions.NavigationBarControl") && !super::is_page("Microsoft.UI.Xaml.Controls.Grid"));
    }
}
