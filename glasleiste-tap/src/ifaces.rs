//! Hand-written COM/WinRT ABI definitions. The `windows` crate (0.62) has neither
//! xamlOM.h nor Windows.UI.Xaml. IIDs and slot order come from the Windows SDK
//! 10.0.26100 headers (um/xamlOM.idl, winrt/windows.ui.xaml.{shapes,media}.h).
//! Only the methods we call are declared; a vtable prefix is enough.
#![allow(non_snake_case, clippy::too_many_arguments)]

use std::ffi::c_void;
use windows_core::*;

pub type InstanceHandle = u64;

/// IVisualTreeServiceCallback structs are passed by value (x64: by hidden pointer, same as C++).
/// BSTRs are owned by the callee, so `BSTR` (frees on drop) is exactly right.
#[repr(C)]
pub struct SourceInfo {
    pub file_name: BSTR,
    pub line: u32,
    pub column: u32,
    pub char_position: u32,
    pub hash: BSTR,
}

#[repr(C)]
pub struct ParentChildRelation {
    pub parent: InstanceHandle,
    pub child: InstanceHandle,
    pub child_index: u32,
}

#[repr(C)]
pub struct VisualElement {
    pub handle: InstanceHandle,
    pub src_info: SourceInfo,
    pub type_name: BSTR,
    pub name: BSTR,
    pub num_children: u32,
}

pub const MUTATION_ADD: i32 = 0;
pub const MUTATION_REMOVE: i32 = 1;

#[interface("AA7A8931-80E4-4FEC-8F3B-553F87B4966E")]
pub unsafe trait IVisualTreeServiceCallback: IUnknown {
    pub fn OnVisualTreeChange(&self, relation: ParentChildRelation, element: VisualElement, mutation: i32) -> HRESULT;
}

#[interface("BAD9EB88-AE77-4397-B948-5FA2DB0A19EA")]
pub unsafe trait IVisualTreeServiceCallback2: IVisualTreeServiceCallback {
    pub fn OnElementStateChanged(&self, element: InstanceHandle, state: i32, context: PCWSTR) -> HRESULT;
}

/// IVisualTreeService3's IID with only the first two (IVisualTreeService) methods declared.
#[interface("0E79C6E0-85A0-4BE8-B41A-655CF1FD19BD")]
pub unsafe trait IVisualTreeAdvise: IUnknown {
    pub fn AdviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
    pub fn UnadviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
}

#[interface("18C9E2B6-3F43-4116-9F2B-FF935D7770D2")]
pub unsafe trait IXamlDiagnostics: IUnknown {
    pub fn GetDispatcher(&self, out: *mut *mut c_void) -> HRESULT;
    pub fn GetUiLayer(&self, out: *mut *mut c_void) -> HRESULT;
    pub fn GetApplication(&self, out: *mut *mut c_void) -> HRESULT;
    pub fn GetIInspectableFromHandle(&self, handle: InstanceHandle, out: *mut *mut c_void) -> HRESULT;
    pub fn GetHandleFromIInspectable(&self, obj: *mut c_void, out: *mut InstanceHandle) -> HRESULT;
    pub fn HitTest(&self, rect: windows::Win32::Foundation::RECT, count: *mut u32, handles: *mut *mut InstanceHandle) -> HRESULT;
    pub fn RegisterInstance(&self, obj: *mut c_void, out: *mut InstanceHandle) -> HRESULT;
    pub fn GetInitializationData(&self, out: *mut BSTR) -> HRESULT;
}

// The macro cannot derive from IInspectable (no IInspectable_Impl), so WinRT interfaces derive from
// IUnknown and declare the three IInspectable slots themselves.
// Windows.UI.Xaml.Shapes.IShape (get_Fill, put_Fill first)
#[interface("786f2b75-9aa0-454d-ae06-a2466e37c832")]
pub unsafe trait IShape: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    pub fn get_Fill(&self, value: *mut *mut c_void) -> HRESULT;
    pub fn put_Fill(&self, value: *mut c_void) -> HRESULT;
}

// Windows.UI.Xaml.Controls.IBorder (get_Background, put_Background; the by-value Thickness slots are
// never called, a pointer placeholder keeps the declaration compiling)
#[interface("797c4539-45bd-4633-a044-bfb02ef5170f")]
pub unsafe trait IBorder: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    pub fn get_BorderBrush(&self, value: *mut *mut c_void) -> HRESULT;
    pub fn put_BorderBrush(&self, value: *mut c_void) -> HRESULT;
    pub fn get_BorderThickness(&self, value: *mut c_void) -> HRESULT;
    pub fn put_BorderThickness(&self, value: *mut c_void) -> HRESULT;
    pub fn get_Background(&self, value: *mut *mut c_void) -> HRESULT;
    pub fn put_Background(&self, value: *mut c_void) -> HRESULT;
}

// Windows.UI.Xaml.Media.IBrush (only needed as a QI target / pointer type)
#[interface("8806a321-1e06-422c-a1cc-01696559e021")]
pub unsafe trait IBrush: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    pub fn get_Opacity(&self, value: *mut f64) -> HRESULT;
}

/// Windows.UI.Color: A, R, G, B bytes.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Color {
    pub a: u8,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// AcrylicBackgroundSource::Backdrop
pub const ACRYLIC_BACKDROP: i32 = 1;

#[interface("79bbcf4e-cd66-4f1b-a8b6-cd6d2977c18d")]
pub unsafe trait IAcrylicBrush: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    pub fn get_BackgroundSource(&self, value: *mut i32) -> HRESULT;
    pub fn put_BackgroundSource(&self, value: i32) -> HRESULT;
    pub fn get_TintColor(&self, value: *mut Color) -> HRESULT;
    pub fn put_TintColor(&self, value: Color) -> HRESULT;
}

// AcrylicBrush is composable: no default constructor, so RoActivateInstance gives E_NOTIMPL.
// Create it through its factory (Windows.UI.Xaml.Media.IAcrylicBrushFactory).
#[interface("81a32568-f6cc-4013-8363-928ae23b7a61")]
pub unsafe trait IAcrylicBrushFactory: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    pub fn CreateInstance(&self, base: *mut c_void, inner: *mut *mut c_void, value: *mut *mut c_void) -> HRESULT;
}

#[interface("9d850850-66f3-48df-9a8f-824bd5e070af")]
pub unsafe trait ISolidColorBrush: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    pub fn get_Color(&self, value: *mut Color) -> HRESULT;
    pub fn put_Color(&self, value: Color) -> HRESULT;
}


// ---- Battery text in the system tray (SDK 10.0.26100: windows.ui.xaml.h / windows.ui.xaml.controls.h).
// Slots we never call are `sNN` placeholders that only keep the vtable order intact.

/// Windows.UI.Xaml.Thickness (four doubles, passed by hidden pointer on x64 like in C++).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Thickness {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// Windows.UI.Xaml.IUIElement up to Tapped (also the pointer we hand to `IVector<UIElement>`).
#[interface("676d0be9-b65c-41c6-ba40-58cf87f201c1")]
pub unsafe trait IUIElement: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    // The 67 slots before add_Tapped (get_DesiredSize ... remove_PointerWheelChanged), SDK 10.0.26100 windows.ui.xaml.h.
    pub fn s00(&self) -> HRESULT;
    pub fn s01(&self) -> HRESULT;
    pub fn s02(&self) -> HRESULT;
    pub fn s03(&self) -> HRESULT;
    pub fn s04(&self) -> HRESULT;
    pub fn s05(&self) -> HRESULT;
    pub fn s06(&self) -> HRESULT;
    pub fn s07(&self) -> HRESULT;
    pub fn s08(&self) -> HRESULT;
    pub fn s09(&self) -> HRESULT;
    pub fn s10(&self) -> HRESULT;
    pub fn s11(&self) -> HRESULT;
    pub fn s12(&self) -> HRESULT;
    pub fn s13(&self) -> HRESULT;
    pub fn s14(&self) -> HRESULT;
    pub fn s15(&self) -> HRESULT;
    pub fn s16(&self) -> HRESULT;
    pub fn s17(&self) -> HRESULT;
    pub fn s18(&self) -> HRESULT;
    pub fn s19(&self) -> HRESULT;
    pub fn s20(&self) -> HRESULT;
    pub fn s21(&self) -> HRESULT;
    pub fn s22(&self) -> HRESULT;
    pub fn s23(&self) -> HRESULT;
    pub fn s24(&self) -> HRESULT;
    pub fn s25(&self) -> HRESULT;
    pub fn s26(&self) -> HRESULT;
    pub fn s27(&self) -> HRESULT;
    pub fn s28(&self) -> HRESULT;
    pub fn s29(&self) -> HRESULT;
    pub fn s30(&self) -> HRESULT;
    pub fn s31(&self) -> HRESULT;
    pub fn s32(&self) -> HRESULT;
    pub fn s33(&self) -> HRESULT;
    pub fn s34(&self) -> HRESULT;
    pub fn s35(&self) -> HRESULT;
    pub fn s36(&self) -> HRESULT;
    pub fn s37(&self) -> HRESULT;
    pub fn s38(&self) -> HRESULT;
    pub fn s39(&self) -> HRESULT;
    pub fn s40(&self) -> HRESULT;
    pub fn s41(&self) -> HRESULT;
    pub fn s42(&self) -> HRESULT;
    pub fn s43(&self) -> HRESULT;
    pub fn s44(&self) -> HRESULT;
    pub fn s45(&self) -> HRESULT;
    pub fn s46(&self) -> HRESULT;
    pub fn s47(&self) -> HRESULT;
    pub fn s48(&self) -> HRESULT;
    pub fn s49(&self) -> HRESULT;
    pub fn s50(&self) -> HRESULT;
    pub fn s51(&self) -> HRESULT;
    pub fn s52(&self) -> HRESULT;
    pub fn s53(&self) -> HRESULT;
    pub fn s54(&self) -> HRESULT;
    pub fn s55(&self) -> HRESULT;
    pub fn s56(&self) -> HRESULT;
    pub fn s57(&self) -> HRESULT;
    pub fn s58(&self) -> HRESULT;
    pub fn s59(&self) -> HRESULT;
    pub fn s60(&self) -> HRESULT;
    pub fn s61(&self) -> HRESULT;
    pub fn s62(&self) -> HRESULT;
    pub fn s63(&self) -> HRESULT;
    pub fn s64(&self) -> HRESULT;
    pub fn s65(&self) -> HRESULT;
    pub fn s66(&self) -> HRESULT;
    /// `token` is an EventRegistrationToken (one i64).
    pub fn add_Tapped(&self, handler: *mut c_void, token: *mut i64) -> HRESULT;
    pub fn remove_Tapped(&self, token: i64) -> HRESULT;
}

/// Windows.UI.Xaml.Input.ITappedEventHandler (delegate: we implement it, XAML calls `Invoke`).
#[interface("68d940cc-9ff0-49ce-b141-3f07ec477b97")]
pub unsafe trait ITappedEventHandler: IUnknown {
    pub fn Invoke(&self, sender: *mut c_void, args: *mut c_void) -> HRESULT;
}

/// Windows.UI.Xaml.IDependencyObject: QI target, `IToolTipServiceStatics::SetToolTip` takes this pointer.
#[interface("5c526665-f60e-4912-af59-5fe0680f089d")]
pub unsafe trait IDependencyObject: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
}

/// Windows.UI.Xaml.Controls.IToolTipServiceStatics (activation factory of `ToolTipService`), up to SetToolTip.
#[interface("86e649f8-e245-48aa-a8c8-d1073ed76319")]
pub unsafe trait IToolTipServiceStatics: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    // get_PlacementProperty, GetPlacement, SetPlacement, get_PlacementTargetProperty, GetPlacementTarget,
    // SetPlacementTarget, get_ToolTipProperty, GetToolTip
    pub fn s00(&self) -> HRESULT;
    pub fn s01(&self) -> HRESULT;
    pub fn s02(&self) -> HRESULT;
    pub fn s03(&self) -> HRESULT;
    pub fn s04(&self) -> HRESULT;
    pub fn s05(&self) -> HRESULT;
    pub fn s06(&self) -> HRESULT;
    pub fn s07(&self) -> HRESULT;
    /// `value` is an IInspectable (a boxed string).
    pub fn SetToolTip(&self, element: *mut c_void, value: *mut c_void) -> HRESULT;
}

/// Windows.UI.Xaml.Controls.IPanel (get_Children first)
#[interface("a50a4bbd-8361-469c-90da-e9a40c7474df")]
pub unsafe trait IPanel: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    pub fn get_Children(&self, value: *mut *mut c_void) -> HRESULT;
}

/// `IVector<UIElement>`: the vtable does not depend on T. The IID below is a dummy: instances are only
/// adopted with `from_raw` (the pointer comes from `IPanel::get_Children`), never queried.
#[interface("5d1b6f0e-3c2a-4e57-9a41-0b7e8f1c2d93")]
pub unsafe trait IUIElementVector: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    pub fn GetAt(&self, index: u32, item: *mut *mut c_void) -> HRESULT;
    pub fn get_Size(&self, size: *mut u32) -> HRESULT;
    pub fn GetView(&self, view: *mut *mut c_void) -> HRESULT;
    pub fn IndexOf(&self, value: *mut c_void, index: *mut u32, found: *mut bool) -> HRESULT;
    pub fn SetAt(&self, index: u32, item: *mut c_void) -> HRESULT;
    pub fn InsertAt(&self, index: u32, item: *mut c_void) -> HRESULT;
    pub fn RemoveAt(&self, index: u32) -> HRESULT;
}

/// Windows.UI.Xaml.IFrameworkElement up to Margin.
#[interface("a391d09b-4a99-4b7c-9d8d-6fa5d01f6fbf")]
pub unsafe trait IFrameworkElement: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    // Triggers, Resources x2, Tag x2, Language x2, ActualWidth/Height, Width x2, Height x2,
    // MinWidth x2, MaxWidth x2, MinHeight x2, MaxHeight x2
    pub fn s00(&self) -> HRESULT;
    pub fn s01(&self) -> HRESULT;
    pub fn s02(&self) -> HRESULT;
    pub fn s03(&self) -> HRESULT;
    pub fn s04(&self) -> HRESULT;
    pub fn s05(&self) -> HRESULT;
    pub fn s06(&self) -> HRESULT;
    pub fn s07(&self) -> HRESULT;
    pub fn s08(&self) -> HRESULT;
    pub fn s09(&self) -> HRESULT;
    pub fn s10(&self) -> HRESULT;
    pub fn s11(&self) -> HRESULT;
    pub fn s12(&self) -> HRESULT;
    pub fn s13(&self) -> HRESULT;
    pub fn s14(&self) -> HRESULT;
    pub fn s15(&self) -> HRESULT;
    pub fn s16(&self) -> HRESULT;
    pub fn s17(&self) -> HRESULT;
    pub fn s18(&self) -> HRESULT;
    pub fn s19(&self) -> HRESULT;
    pub fn s20(&self) -> HRESULT;
    pub fn get_HorizontalAlignment(&self, value: *mut i32) -> HRESULT;
    pub fn put_HorizontalAlignment(&self, value: i32) -> HRESULT;
    pub fn get_VerticalAlignment(&self, value: *mut i32) -> HRESULT;
    pub fn put_VerticalAlignment(&self, value: i32) -> HRESULT;
    pub fn get_Margin(&self, value: *mut Thickness) -> HRESULT;
    pub fn put_Margin(&self, value: Thickness) -> HRESULT;
}

/// VerticalAlignment::Center
pub const ALIGN_CENTER: i32 = 1;

/// Windows.UI.Xaml.Controls.ITextBlock up to Text.
#[interface("ae2d9271-3b4a-45fc-8468-f7949548f4d5")]
pub unsafe trait ITextBlock: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    pub fn get_FontSize(&self, value: *mut f64) -> HRESULT;
    pub fn put_FontSize(&self, value: f64) -> HRESULT;
    // FontFamily, FontWeight, FontStyle, FontStretch, CharacterSpacing (get/put each)
    pub fn s00(&self) -> HRESULT;
    pub fn s01(&self) -> HRESULT;
    pub fn s02(&self) -> HRESULT;
    pub fn s03(&self) -> HRESULT;
    pub fn s04(&self) -> HRESULT;
    pub fn s05(&self) -> HRESULT;
    pub fn s06(&self) -> HRESULT;
    pub fn s07(&self) -> HRESULT;
    pub fn s08(&self) -> HRESULT;
    pub fn s09(&self) -> HRESULT;
    pub fn get_Foreground(&self, value: *mut *mut c_void) -> HRESULT;
    pub fn put_Foreground(&self, value: *mut c_void) -> HRESULT;
    // TextWrapping, TextTrimming, TextAlignment (get/put each)
    pub fn s10(&self) -> HRESULT;
    pub fn s11(&self) -> HRESULT;
    pub fn s12(&self) -> HRESULT;
    pub fn s13(&self) -> HRESULT;
    pub fn s14(&self) -> HRESULT;
    pub fn s15(&self) -> HRESULT;
    /// `value` is an HSTRING handle (borrowed for the call).
    pub fn get_Text(&self, value: *mut *mut c_void) -> HRESULT;
    pub fn put_Text(&self, value: *mut c_void) -> HRESULT;
}

/// Windows.UI.Xaml.Controls.ITextBlock2 up to IsColorFontEnabled (false = monochrome emoji).
#[interface("45206a4c-0a4e-4fbf-aee9-335d5a205f6e")]
pub unsafe trait ITextBlock2: IUnknown {
    pub fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    pub fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    pub fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    // SelectionHighlightColor, MaxLines, TextLineBounds, OpticalMarginAlignment (get/put each)
    pub fn s00(&self) -> HRESULT;
    pub fn s01(&self) -> HRESULT;
    pub fn s02(&self) -> HRESULT;
    pub fn s03(&self) -> HRESULT;
    pub fn s04(&self) -> HRESULT;
    pub fn s05(&self) -> HRESULT;
    pub fn s06(&self) -> HRESULT;
    pub fn s07(&self) -> HRESULT;
    pub fn get_IsColorFontEnabled(&self, value: *mut bool) -> HRESULT;
    pub fn put_IsColorFontEnabled(&self, value: bool) -> HRESULT;
}
