//! Look of the app: Windows 11 acrylic window, iOS 26 feel, calm graphite chrome with one blue accent.
//! Design rules after unslop by Damir Sokolovsky (CC BY 4.0): 4 px grid, one neutral ramp, three text roles,
//! hairlines instead of glows, nested radii, one ease-out curve (<= 200 ms, only on state changes). Nothing loops except the skeleton while something loads.
//! By the owner's wish: glass surfaces really bend and frost what lies below them (`lens.rs`), and controls get a little wider while the pointer is on them.
//! Everything is painted by hand on a semi-transparent window; egui repaints only while an animation runs.

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Frame, Mesh, Painter,
    Rect, Response, Sense, Shadow, Shape, Stroke, StrokeKind, Ui,
};
use crate::lens::{self, Lens};
use crate::fans::{curve_percent, drag_point, step_percent, Curve, MIN_PCT, T_MAX, T_MIN};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::sync::Arc;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{CallWindowProcW, DefWindowProcW, SetWindowLongPtrW, GWLP_WNDPROC, WM_NCACTIVATE, WNDPROC};

/// The one accent: blue near iOS #0A84FF, darkened so white text on it reaches 4.5:1.
pub const ACCENT: Color32 = Color32::from_rgb(0, 114, 230);
/// Status dot only (connected / active), never a control color.
pub const OK: Color32 = Color32::from_rgb(48, 209, 88);
/// Text roles: 92 % / 62 % / 45 % of white, in the light theme of black.
pub fn text() -> Color32 {
    mix(Color32::from_white_alpha(235), Color32::from_black_alpha(232))
}
pub fn text2() -> Color32 {
    mix(Color32::from_white_alpha(158), Color32::from_black_alpha(170))
}
pub fn text3() -> Color32 {
    mix(Color32::from_white_alpha(115), Color32::from_black_alpha(138))
}
pub fn err() -> Color32 {
    mix(Color32::from_rgb(255, 120, 112), Color32::from_rgb(186, 36, 28))
}

/// 0 = dark, 1 = light, in between while the two cross-fade.
static LIGHT: AtomicU32 = AtomicU32::new(0);
static LIGHT_FRAME: AtomicBool = AtomicBool::new(false);
static WINDOW: AtomicIsize = AtomicIsize::new(0);

fn light() -> f32 {
    f32::from_bits(LIGHT.load(Relaxed))
}

fn mix(dark: Color32, light_col: Color32) -> Color32 {
    dark.lerp_to_gamma(light_col, light())
}
const ANIM: f32 = 0.18;
const FAST: f32 = 0.12;
pub const SEMIBOLD: &str = "semibold";

/// White (light theme: black) with `a`/255 opacity: surface steps and hairlines (card 7 %, hairline 9 %).
pub fn w(a: u8) -> Color32 {
    mix(Color32::from_white_alpha(a), Color32::from_black_alpha(a))
}

/// Window background tint over the acrylic (keeps text readable on any wallpaper); solid without a backdrop.
pub fn bg(acrylic: bool) -> Color32 {
    if acrylic {
        mix(Color32::from_rgba_unmultiplied(14, 15, 18, 112), Color32::from_rgba_unmultiplied(243, 244, 248, 160))
    } else {
        mix(Color32::from_rgb(20, 20, 23), Color32::from_rgb(243, 243, 245))
    }
}

/// Title bar and backdrop of the window in dark or light.
fn dark_frame(dark: bool) {
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
    let (h, val) = (WINDOW.load(Relaxed), i32::from(dark));
    if h != 0 {
        // SAFETY: the eframe window lives as long as the app; the pointer is to a 4-byte i32 that outlives the call.
        let _ = unsafe { DwmSetWindowAttribute(HWND(h as *mut _), DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const val).cast(), 4) };
    }
}

/// Call every frame: cross-fades the whole palette toward the chosen theme.
pub fn theme(ctx: &egui::Context, light_on: bool) {
    let t = ctx.animate_bool_with_time_and_easing(egui::Id::unique("theme"), light_on, 0.35, egui::emath::easing::cubic_out);
    if LIGHT_FRAME.swap(light_on, Relaxed) != light_on {
        dark_frame(!light_on);
        // eframe keeps the title bar in step with egui's theme.
        ctx.set_theme(if light_on { egui::ThemePreference::Light } else { egui::ThemePreference::Dark });
    }
    if t != light() {
        LIGHT.store(t.to_bits(), Relaxed);
        set_visuals(ctx);
    }
}

/// Both of egui's themes carry our palette, which one is picked only tells the window frame.
fn set_visuals(ctx: &egui::Context) {
    for t in [egui::Theme::Dark, egui::Theme::Light] {
        ctx.set_visuals_of(t, visuals());
    }
}

/// egui's own widgets (labels, popups, color picker) in the current palette.
fn visuals() -> egui::Visuals {
    let mut v = if light() > 0.5 { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = mix(Color32::from_rgba_unmultiplied(24, 25, 28, 245), Color32::from_rgba_unmultiplied(250, 250, 252, 248));
    v.window_stroke = Stroke::new(1.0, w(30));
    v.window_corner_radius = 16.into();
    v.menu_corner_radius = 12.into();
    v.extreme_bg_color = mix(Color32::from_black_alpha(70), Color32::from_white_alpha(230));
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = ACCENT;
    let wd = &mut v.widgets;
    for (s, a) in [(&mut wd.inactive, 20), (&mut wd.hovered, 32), (&mut wd.active, 44), (&mut wd.open, 32)] {
        s.weak_bg_fill = w(a);
        s.bg_fill = w(a);
        s.bg_stroke = Stroke::new(1.0, w(26));
        s.fg_stroke = Stroke::new(1.0, text());
        s.corner_radius = 10.into();
    }
    wd.noninteractive.bg_stroke = Stroke::new(1.0, w(23));
    wd.noninteractive.fg_stroke = Stroke::new(1.0, text());
    wd.noninteractive.corner_radius = 10.into();
    v
}

static ORIGINAL_PROC: AtomicIsize = AtomicIsize::new(0);

/// Windows turns the glass of a window off without the focus, so the frame always counts as active.
unsafe extern "system" fn stay_active(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let w = if msg == WM_NCACTIVATE { WPARAM(1) } else { w };
    // SAFETY: the value is the window procedure SetWindowLongPtrW returned; 0 (message before the store) is None, then the default one runs.
    unsafe {
        let old = std::mem::transmute::<isize, WNDPROC>(ORIGINAL_PROC.load(Relaxed));
        if old.is_some() { CallWindowProcW(old, h, msg, w, l) } else { DefWindowProcW(h, msg, w, l) }
    }
}

/// Windows 11: acrylic (fallback Mica) behind the transparent window, dark title bar, round corners.
/// False = no backdrop (older Windows): the caller paints a solid dark surface instead.
pub fn enable_backdrop(cc: &eframe::CreationContext<'_>) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Graphics::Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
    use windows::Win32::UI::Controls::MARGINS;
    let Ok(h) = cc.window_handle() else { return false };
    let RawWindowHandle::Win32(h) = h.as_raw() else { return false };
    let hwnd = HWND(h.hwnd.get() as *mut _);
    let set = |attr: i32, val: i32| {
        // SAFETY: hwnd is the live eframe window; the pointer is to a 4-byte i32 that outlives the call.
        unsafe { DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(attr), (&raw const val).cast(), 4).is_ok() }
    };
    WINDOW.store(hwnd.0 as isize, Relaxed);
    set(20, 1); // DWMWA_USE_IMMERSIVE_DARK_MODE, `theme` changes it
    set(33, 2); // DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND
    let ok = prismglas_sys::windows_11() && (set(38, 3) || set(38, 2)); // DWMWA_SYSTEMBACKDROP_TYPE: 3 = acrylic (transient), 2 = Mica
    if ok {
        let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        // SAFETY: same live window; m is a plain struct that outlives the call.
        let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &m) };
        // SAFETY: called on the thread that owns the window; `stay_active` has the WNDPROC signature and forwards everything.
        ORIGINAL_PROC.store(unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, stay_active as *const () as isize) }, Relaxed);
    }
    ok
}

/// Fonts (Segoe UI Variable, read at run time only if present), text sizes, widget colors.
pub fn setup(ctx: &egui::Context) {
    let mut fd = FontDefinitions::default();
    let dir = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
    let read = |names: &[&str]| names.iter().find_map(|n| std::fs::read(dir.join(n)).ok());
    let mut semi: Vec<String> = fd.families[&FontFamily::Proportional].clone();
    if let Some(b) = read(&["SegUIVar.ttf", "segoeui.ttf"]) {
        fd.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(b)));
        fd.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
        semi.insert(0, "segoe".into());
    }
    if let Some(b) = read(&["seguisb.ttf"]) {
        fd.font_data.insert("segoe-sb".into(), Arc::new(FontData::from_owned(b)));
        semi.insert(0, "segoe-sb".into());
    }
    fd.families.insert(FontFamily::Name(SEMIBOLD.into()), semi);
    ctx.set_fonts(fd);

    ctx.set_theme(egui::ThemePreference::Dark);
    set_visuals(ctx);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 12.0);
        s.spacing.button_padding = vec2(12.0, 4.0);
        s.spacing.interact_size.y = 32.0;
        s.spacing.scroll = egui::style::ScrollStyle::floating();
        s.animation_time = ANIM;
        s.interaction.tooltip_delay = 0.15;
        s.text_styles.insert(egui::TextStyle::Heading, FontId::new(16.0, FontFamily::Name(SEMIBOLD.into())));
        for (st, size) in [(egui::TextStyle::Body, 14.0), (egui::TextStyle::Button, 14.0), (egui::TextStyle::Small, 12.0)] {
            if let Some(f) = s.text_styles.get_mut(&st) {
                f.size = size;
            }
        }
    });
}

fn hand(ui: &Ui, r: &Response) {
    if r.hovered() && ui.is_enabled() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
}

/// Windows' own switch "Animation effects": off = nothing widens.
fn calm() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
    static CALM: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CALM.get_or_init(|| {
        let mut on = windows::core::BOOL(1);
        // SAFETY: the query writes one BOOL.
        let _ = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
        !on.as_bool()
    })
}

/// 0..1, eased: how much a control has opened up under the pointer. It widens calmly and stays so until the pointer leaves.
fn swell(ui: &Ui, r: &Response) -> f32 {
    let t = anim(ui, r.id.with("swell"), r.hovered() && ui.is_enabled(), 0.18);
    if calm() { 0.0 } else { t }
}

/// Frosted glass over whatever was painted before it.
pub fn frosted(rect: Rect, radius: f32) -> Shape {
    lens::shape(rect, Lens { radius, blur: 14.0, rim: 14.0, tint: mix(Color32::from_rgba_unmultiplied(26, 27, 32, 120), Color32::from_rgba_unmultiplied(250, 250, 253, 120)) })
}

/// Clear glass that slides over labels: only its rim bends them.
fn clear_glass(rect: Rect, bend: f32) -> Shape {
    lens::shape(rect, Lens { radius: rect.height() / 2.0, blur: 0.0, rim: (rect.height() * 0.2 * bend).max(0.01), tint: Color32::TRANSPARENT })
}

/// Eased 0..1 animation toward `v`: the one curve used everywhere (ease-out).
fn anim(ui: &Ui, id: egui::Id, v: bool, secs: f32) -> f32 {
    ui.ctx().animate_bool_with_time_and_easing(id, v, secs, egui::emath::easing::cubic_out)
}

/// Under the pointer a bit wider; what was clicked gives way while held and eases back: `by` px at full press.
fn pressed(ui: &Ui, resp: &Response, rect: Rect, by: f32) -> Rect {
    rect.expand2(vec2(3.0, 1.5) * swell(ui, resp)).shrink(by * anim(ui, resp.id.with("press"), resp.is_pointer_button_down_on(), FAST))
}

/// Content pops in (rises 12 px, fades) whenever `key` differs from the frame before. Not when it first appears.
pub fn enter<R>(ui: &mut Ui, id: &str, key: u64, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (id, now) = (ui.scope_id().with(id), ui.input(|i| i.time));
    let since = ui.data_mut(|d| {
        let s = d.get_temp_mut_or(id, (key, f64::NEG_INFINITY));
        if s.0 != key {
            *s = (key, now);
        }
        s.1
    });
    let t = ((now - since) as f32 / 0.22).clamp(0.0, 1.0);
    let e = egui::emath::easing::cubic_out(t);
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    ui.scope(|ui| {
        ui.multiply_opacity(e);
        ui.add_space((1.0 - e) * 12.0);
        add(ui)
    })
    .inner
}

/// Keyboard focus: 2 px ring, 2 px outside the control.
fn focus_ring(p: &Painter, r: &Response, rect: Rect, rad: f32) {
    if r.has_focus() {
        p.rect_stroke(rect.expand(2.0), rad + 2.0, Stroke::new(2.0, text()), StrokeKind::Outside);
    }
}

/// Rounded rectangle as a mesh with a color grid: `f(u, v)` = color at relative x / y (0..=1), `cols` >= 2 columns.
/// A mesh has no anti-aliased edge: draw a hairline over it.
pub fn rrect_grad(rect: Rect, r: f32, cols: usize, f: impl Fn(f32, f32) -> Color32) -> Shape {
    let (h, r) = (rect.height(), r.min(rect.width() / 2.0).min(rect.height() / 2.0));
    let mut ys: Vec<f32> = (0..=6).map(|k| r * k as f32 / 6.0).collect();
    ys.extend((0..=6).map(|k| h - r + r * k as f32 / 6.0));
    let mut m = Mesh::default();
    for &dy in &ys {
        let d = if dy < r { r - dy } else if dy > h - r { dy - (h - r) } else { 0.0 };
        let inset = r - (r * r - d * d).max(0.0).sqrt();
        for c in 0..cols {
            let u = c as f32 / (cols - 1) as f32;
            let x = rect.left() + inset + (rect.width() - 2.0 * inset) * u;
            m.colored_vertex(pos2(x, rect.top() + dy), f(u, dy / h));
        }
    }
    for row in 0..ys.len() as u32 - 1 {
        for c in 0..cols as u32 - 1 {
            let a = row * cols as u32 + c;
            let b = a + cols as u32;
            m.add_triangle(a, a + 1, b);
            m.add_triangle(a + 1, b, b + 1);
        }
    }
    Shape::mesh(m)
}

/// Card: flat surface (white 7 %), hairline 9 %, radius 16, padding 16. Depth only from the surface step.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    surface(ui, false, add)
}

/// Card that answers to the pointer: a little wider and lighter while it is on it.
pub fn card_live<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    surface(ui, true, add)
}

fn surface<R>(ui: &mut Ui, live: bool, add: impl FnOnce(&mut Ui) -> R) -> R {
    let slot = ui.painter().add(Shape::Noop);
    let out = Frame::new().inner_margin(16).show(ui, |ui| {
        let width = ui.available_width();
        ui.set_width(width);
        add(ui)
    });
    let rect = out.response.rect;
    let t = if live { anim(ui, out.response.id.with("live"), ui.rect_contains_pointer(rect), 0.18) } else { 0.0 };
    let rect = rect.expand2(vec2(4.0, 1.5) * if calm() { 0.0 } else { t });
    ui.painter().set(slot, Shape::Vec(vec![Shape::rect_filled(rect, 16, mix(Color32::from_white_alpha(18 + (8.0 * t) as u8), Color32::from_white_alpha(175 + (40.0 * t) as u8))), Shape::rect_stroke(rect, 16, Stroke::new(1.0, w(23 + (30.0 * t) as u8)), StrokeKind::Inside)]));
    out.inner
}

/// Line of a list that gets a soft, slightly wider field while the pointer is on it.
pub fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let slot = ui.painter().add(Shape::Noop);
    let r = ui.horizontal(add);
    let rect = r.response.rect;
    let t = anim(ui, r.response.id.with("row"), ui.rect_contains_pointer(rect), 0.14);
    if t > 0.0 {
        let grow = if calm() { 8.0 } else { 2.0 + 6.0 * t };
        ui.painter().set(slot, Shape::rect_filled(rect.expand2(vec2(grow, 2.0)), 8, w((18.0 * t) as u8)));
    }
    r.inner
}

/// Secondary text (62 %).
pub fn dim(t: &str) -> egui::RichText {
    egui::RichText::new(t).color(text2())
}

/// Meta text (45 %).
pub fn muted(t: &str) -> egui::RichText {
    egui::RichText::new(t).color(text3())
}

/// Small status dot (8 px) in a 16 px box; only for a real state.
pub fn status_dot(ui: &mut Ui, c: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, c);
}

/// Number right-aligned at `right` (vertically centered) with equal-width digits: the font has no tabular figures.
pub fn num_text(p: &Painter, right: egui::Pos2, s: &str, size: f32, color: Color32) {
    let font = FontId::proportional(size);
    let cell = p.layout_no_wrap("0".into(), font.clone(), color).size().x;
    let mut x = right.x;
    for c in s.chars().rev() {
        let g = p.layout_no_wrap(c.to_string(), font.clone(), color);
        let cw = if c.is_ascii_digit() { cell } else { g.size().x };
        x -= cw;
        p.galley(pos2(x + (cw - g.size().x) / 2.0, right.y - g.size().y / 2.0), g, color);
    }
}

fn knob(p: &Painter, c: egui::Pos2, r: f32, wider: f32) {
    let rect = Rect::from_center_size(c, vec2(2.0 * r + wider, 2.0 * r));
    p.add(Shadow { offset: [0, 1], blur: 4, spread: 0, color: Color32::from_black_alpha(70) }.as_shape(rect, r));
    p.rect_filled(rect, r, Color32::WHITE);
}

/// iOS switch, 44x24 pill. True in `Response::changed()` when flipped.
pub fn toggle(ui: &mut Ui, on: &mut bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    hand(ui, &resp);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *on, ""));
    let t = anim(ui, resp.id, *on, ANIM);
    let on_col = if ui.is_enabled() { ACCENT } else { w(90) }; // disabled: grey, not just see-through
    let r = if resp.is_pointer_button_down_on() { rect.shrink(1.0) } else { rect };
    let p = ui.painter();
    p.rect_filled(r, 12, w(40).lerp_to_gamma(on_col, t));
    p.rect_stroke(r, 12, Stroke::new(1.0, w(23)), StrokeKind::Inside);
    // Under the pointer the knob stretches towards the other side.
    let more = 5.0 * swell(ui, &resp);
    knob(p, pos2(r.left() + 12.0 + 20.0 * t + more * (0.5 - t), r.center().y), 10.0, more);
    focus_ring(p, &resp, rect, 12.0);
    resp
}

/// Switch with its label to the left of it, for use inside a right-to-left layout (right edge of a row).
pub fn toggle_end(ui: &mut Ui, label: &str, on: &mut bool) -> bool {
    let ch = toggle(ui, on).changed();
    ui.label(label);
    ch
}

/// Round slider 0..=100 with a 4 px track, value text ("NN %", fixed digits) at the right. `width` = track + knob.
pub fn slider(ui: &mut Ui, v: &mut u8, width: f32) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width + 52.0, 24.0), Sense::click_and_drag());
    let (x0, x1) = (rect.left() + 10.0, rect.left() + width - 10.0);
    if let Some(pos) = resp.interact_pointer_pos() {
        let nv = (((pos.x - x0) / (x1 - x0)).clamp(0.0, 1.0) * 100.0).round() as u8;
        if nv != *v {
            *v = nv;
            resp.mark_changed();
        }
    }
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
        let d = ui.input(|i| i32::from(i.key_pressed(egui::Key::ArrowRight)) - i32::from(i.key_pressed(egui::Key::ArrowLeft)));
        if d != 0 {
            *v = (i32::from(*v) + d).clamp(0, 100) as u8;
            resp.mark_changed();
        }
    }
    hand(ui, &resp);
    let fill = if ui.is_enabled() { ACCENT } else { w(90) }; // disabled: grey, not just see-through
    let (cy, kx) = (rect.center().y, x0 + (x1 - x0) * f32::from(*v) / 100.0);
    let kr = if resp.is_pointer_button_down_on() { 9.0 } else { 10.0 };
    let p = ui.painter();
    p.rect_filled(Rect::from_min_max(pos2(x0 - 10.0, cy - 2.0), pos2(x1 + 10.0, cy + 2.0)), 2, w(40));
    p.rect_filled(Rect::from_min_max(pos2(x0 - 10.0, cy - 2.0), pos2(kx, cy + 2.0)), 2, fill);
    knob(p, pos2(kx, cy), kr + 1.0 * swell(ui, &resp), 0.0);
    if resp.has_focus() {
        p.circle_stroke(pos2(kx, cy), 12.0, Stroke::new(2.0, text()));
    }
    num_text(p, pos2(rect.right(), cy), &format!("{v} %"), 14.0, text2());
    resp
}

/// (height, segment widths) of a segmented control.
/// The button padding decides how wide the segments are.
fn seg_dims<'a>(ui: &Ui, labels: impl Iterator<Item = &'a str>, big: bool) -> (f32, Vec<f32>) {
    let pad = 2.0 * ui.spacing().button_padding.x + 8.0;
    let ws = labels.map(|l| ui.painter().layout_no_wrap(l.to_string(), FontId::proportional(14.0), text()).size().x.ceil() + pad).collect();
    (if big { 40.0 } else { 32.0 }, ws)
}

/// Total width of `segmented` for these labels (to center / right-align it).
pub fn seg_width<'a>(ui: &Ui, labels: impl Iterator<Item = &'a str>, big: bool) -> f32 {
    seg_dims(ui, labels, big).1.iter().sum::<f32>() + 8.0
}

/// Pill with a sliding selection; every segment is its own focusable control. Click, or hold and slide. `big` = tab bar (40 high).
/// True if the selection changed.
pub fn segmented<T: Copy + PartialEq>(ui: &mut Ui, cur: &mut T, items: &[(T, &str)], big: bool) -> bool {
    let (h, ws) = seg_dims(ui, items.iter().map(|i| i.1), big);
    let (rect, base) = ui.allocate_exact_size(vec2(ws.iter().sum::<f32>() + 8.0, h), Sense::hover());
    let (mut starts, mut x) = (Vec::with_capacity(ws.len()), rect.left() + 4.0);
    for wd in &ws {
        starts.push(x);
        x += wd;
    }
    let (ih, mut changed) = (h - 8.0, false);
    let segs: Vec<Rect> = (0..ws.len()).map(|i| Rect::from_min_size(pos2(starts[i], rect.top() + 4.0), vec2(ws[i], ih))).collect();
    let resps: Vec<Response> = segs.iter().enumerate().map(|(i, r)| ui.interact(*r, base.id.with(i), Sense::click_and_drag())).collect();
    for (i, r) in resps.iter().enumerate() {
        hand(ui, r);
        if r.clicked() && items[i].0 != *cur {
            *cur = items[i].0;
            changed = true;
        }
    }
    // Held down: the selection follows the pointer, also outside the segment the drag began on.
    let drag = resps.iter().find(|r| r.dragged()).and_then(|r| r.interact_pointer_pos());
    if let Some(p) = drag {
        let i = starts.iter().rposition(|&s| p.x >= s).unwrap_or(0);
        if items[i].0 != *cur {
            *cur = items[i].0;
            changed = true;
        }
    }
    // Eased weights per segment (they sum to 1): the thumb slides, the labels cross-fade.
    let ks: Vec<f32> = items.iter().enumerate().map(|(i, it)| anim(ui, base.id.with(("k", i)), it.0 == *cur, ANIM)).collect();
    // The thumb slides to the selection, or sticks to the pointer while held. Offsets from the left edge: a resize moves it at once.
    let sel = items.iter().position(|it| it.0 == *cur).unwrap_or(0);
    let tw = ui.ctx().animate_value_with_time(base.id.with("w"), ws[sel], ANIM);
    let left = rect.left() + 4.0;
    let to = drag.map_or(starts[sel] - left, |p| (p.x - tw / 2.0 - left).clamp(0.0, (rect.width() - 8.0 - tw).max(0.0)));
    let tx = left + ui.ctx().animate_value_with_time(base.id.with("x"), to, if drag.is_some() { 0.0 } else { ANIM });
    let thumb = Rect::from_min_size(pos2(tx, rect.top() + 4.0), vec2(tw, ih));
    let enabled = ui.is_enabled();
    let p = ui.painter();
    // The tab bar already lies on glass.
    if !big {
        p.rect_filled(rect, h / 2.0, mix(Color32::from_black_alpha(56), Color32::from_black_alpha(16)));
        p.rect_stroke(rect, h / 2.0, Stroke::new(1.0, w(23)), StrokeKind::Inside);
    }
    p.rect_filled(thumb, ih / 2.0, mix(Color32::from_white_alpha(if enabled { 30 } else { 16 }), Color32::from_white_alpha(200)));
    for (i, (_, label)) in items.iter().enumerate() {
        // A soft field opens up behind the label the pointer is on.
        let hv = anim(ui, resps[i].id.with("h"), resps[i].hovered() && enabled, 0.18) * (1.0 - ks[i]);
        if hv > 0.0 {
            p.rect_filled(segs[i].shrink2(vec2(segs[i].width() * 0.18 * (1.0 - hv), 1.0)), ih / 2.0, w((18.0 * hv) as u8));
        }
        let col = text2().lerp_to_gamma(text(), ks[i].max(hv * 0.8));
        let g = p.layout_no_wrap((*label).into(), FontId::proportional(14.0), col);
        p.galley(segs[i].center() - g.size() / 2.0, g, col);
        focus_ring(p, &resps[i], segs[i], ih / 2.0);
    }
    // On top of the labels: they bend while it slides over them. At rest it must not touch them, the foot of a g reaches into the rim.
    let moving = if drag.is_some() { 1.0 } else { ((tx - left - to).abs() / 12.0).min(1.0) };
    p.add(clear_glass(thumb, moving));
    changed
}

/// Button: radius 10, hover lighter, press slightly smaller. `primary` = accent fill with white text; `min_w` = minimum width.
pub fn pill_button(ui: &mut Ui, text: &str, primary: bool, min_w: f32) -> Response {
    let col = if primary { Color32::WHITE } else { self::text() };
    let g = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(14.0), col);
    let (rect, resp) = ui.allocate_exact_size(vec2((g.size().x + 32.0).max(min_w), 32.0), Sense::click());
    hand(ui, &resp);
    let hov = anim(ui, resp.id, resp.hovered(), FAST);
    let r = pressed(ui, &resp, rect, 2.0);
    let fill = if primary { ACCENT.lerp_to_gamma(Color32::BLACK, hov * 0.12) } else { w(20 + (hov * 14.0) as u8) };
    let p = ui.painter();
    p.rect_filled(r, 10, fill);
    p.rect_stroke(r, 10, Stroke::new(1.0, w(if primary { 40 } else { 28 })), StrokeKind::Inside);
    p.galley(r.center() - g.size() / 2.0, g, col);
    focus_ring(p, &resp, rect, 10.0);
    resp
}

/// Round color dot (20 px) in a 28 px cell, accent ring when selected.
pub fn swatch(ui: &mut Ui, c: [u8; 3], selected: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    hand(ui, &resp);
    let t = anim(ui, resp.id, selected, ANIM);
    let r = if resp.is_pointer_button_down_on() { 9.0 } else { 10.0 + 1.5 * swell(ui, &resp) };
    let en = ui.is_enabled();
    let p = ui.painter();
    p.circle_filled(rect.center(), r, Color32::from_rgb(c[0], c[1], c[2]));
    p.circle_stroke(rect.center(), r, Stroke::new(1.0, w(if resp.hovered() { 110 } else { 50 })));
    if t > 0.0 {
        p.circle_stroke(rect.center(), 13.0, Stroke::new(2.0, if en { ACCENT } else { w(110) }.gamma_multiply(t)));
    }
    if resp.has_focus() {
        p.circle_stroke(rect.center(), 14.5, Stroke::new(1.5, text()));
    }
    resp
}

/// Selectable tile (effects, devices): raised surface step, selected = accent ring 2 px; `paint` draws the content.
pub fn tile(ui: &mut Ui, size: egui::Vec2, rad: f32, sel: bool, paint: impl FnOnce(&Painter, Rect)) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    hand(ui, &resp);
    let t = anim(ui, resp.id.with("s"), sel, ANIM);
    let hv = anim(ui, resp.id.with("h"), resp.hovered(), FAST);
    let r = pressed(ui, &resp, rect, 3.0);
    let p = ui.painter();
    p.rect_filled(r, rad, w(12 + (hv * 8.0) as u8 + (t * 4.0) as u8));
    p.rect_stroke(r, rad, Stroke::new(1.0, w(23)), StrokeKind::Inside);
    if t > 0.0 {
        p.rect_stroke(r, rad, Stroke::new(2.0, ACCENT.gamma_multiply(t)), StrokeKind::Inside);
    }
    paint(p, r);
    focus_ring(p, &resp, rect, rad);
    resp
}

/// Disk of radius `r` at `c` minus a disk of radius `rb` whose center is `d` away in direction `phi`: the two borders of the
/// crescent, same number of points, same end points. Only for overlapping disks.
fn crescent(c: egui::Pos2, r: f32, d: f32, phi: f32, rb: f32) -> (Vec<egui::Pos2>, Vec<egui::Pos2>) {
    let angle = |a: f32, b: f32, o: f32| ((d * d + a * a - b * b) / (2.0 * d * a)).clamp(-1.0, 1.0).acos() + o;
    let (al, be) = (angle(r, rb, 0.0), angle(rb, r, 0.0));
    let cb = c + d * egui::Vec2::angled(phi);
    let k = |i: usize| i as f32 / 24.0;
    let outer = (0..=24).map(|i| c + r * egui::Vec2::angled(phi + al + (std::f32::consts::TAU - 2.0 * al) * k(i))).collect();
    let inner = (0..=24).map(|i| cb + rb * egui::Vec2::angled(phi + std::f32::consts::PI - be + 2.0 * be * k(i))).collect();
    (outer, inner)
}

/// Round button: the moon turns into the sun and back, a ring spreads from the click. True when flipped.
pub fn theme_button(ui: &mut Ui, light_on: &mut bool, label: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
    hand(ui, &resp);
    let now = ui.input(|i| i.time);
    if resp.clicked() {
        *light_on = !*light_on;
        ui.data_mut(|d| d.insert_temp(resp.id, now));
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *light_on, label));
    let t = ui.ctx().animate_bool_with_time_and_easing(resp.id.with("m"), *light_on, 0.45, egui::emath::easing::cubic_in_out);
    let hv = anim(ui, resp.id.with("h"), resp.hovered(), FAST);
    let r = pressed(ui, &resp, rect, 3.0);
    let (c, k) = (r.center(), r.height() / 40.0);
    let p = ui.painter();
    p.circle_filled(c, r.height() / 2.0, w(14 + (hv * 14.0) as u8));
    p.circle_stroke(c, r.height() / 2.0, Stroke::new(1.0, w(23)));
    if let Some(at) = ui.data(|d| d.get_temp::<f64>(resp.id)) {
        let q = ((now - at) as f32 / 0.4).clamp(0.0, 1.0);
        if q < 1.0 {
            p.circle_stroke(c, 20.0 + 8.0 * egui::emath::easing::cubic_out(q), Stroke::new(2.0, ACCENT.gamma_multiply(1.0 - q)));
            ui.ctx().request_repaint();
        }
    }
    let col = Color32::from_rgb(150, 175, 255).lerp_to_gamma(Color32::from_rgb(232, 150, 20), t);
    // Disk shrinks, the bite that makes it a moon turns and slides off, rays grow while turning.
    let (rad, rb) = ((10.0 - 4.0 * t) * k, 8.5 * k);
    let (d, phi) = ((6.5 + (rad / k + 8.5 - 6.5) * t) * k, -0.7 - 1.6 * t);
    if d >= rad + rb - 0.1 {
        p.circle_filled(c, rad, col);
    } else {
        let (outer, inner) = crescent(c, rad, d, phi, rb);
        let mut m = Mesh::default();
        for i in 0..outer.len() {
            m.colored_vertex(outer[i], col);
            m.colored_vertex(inner[i], col);
        }
        for i in 0..outer.len() as u32 - 1 {
            m.add_triangle(2 * i, 2 * i + 1, 2 * i + 2);
            m.add_triangle(2 * i + 1, 2 * i + 3, 2 * i + 2);
        }
        p.add(Shape::mesh(m));
        p.add(Shape::closed_line(outer.into_iter().chain(inner.into_iter().rev()).collect(), Stroke::new(0.8, col)));
    }
    if t > 0.01 {
        for i in 0..8 {
            let v = egui::Vec2::angled(std::f32::consts::FRAC_PI_4 * i as f32 - (1.0 - t) * std::f32::consts::FRAC_PI_2);
            p.line_segment([c + v * 9.0 * k, c + v * (9.0 + 3.5 * t) * k], Stroke::new(1.6, col.gamma_multiply(t)));
        }
    }
    focus_ring(p, &resp, rect, 20.0);
    resp.clicked()
}

/// Round button with a cat like the one of GitHub. While the pointer is on it, it opens its eyes, blinks and wags its tail.
pub fn cat_button(ui: &mut Ui, label: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
    hand(ui, &resp);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let hv = anim(ui, resp.id.with("h"), resp.hovered(), ANIM);
    let awake = hv * f32::from(u8::from(!calm()));
    let time = ui.input(|i| i.time) as f32;
    if awake > 0.0 {
        ui.ctx().request_repaint();
    }
    let r = pressed(ui, &resp, rect, 3.0);
    let (c, k, p) = (r.center(), r.height() / 40.0, ui.painter());
    p.circle_filled(c, r.height() / 2.0, w(14 + (hv * 14.0) as u8));
    p.circle_stroke(c, r.height() / 2.0, Stroke::new(1.0, w(23)));
    let col = text2().lerp_to_gamma(mix(Color32::WHITE, Color32::BLACK), hv);
    // The head leans, the body stays.
    let lean = egui::emath::Rot2::from_angle(0.05 * awake * (time * 3.0).sin());
    let neck = vec2(0.0, 4.0);
    let head = |x: f32, y: f32| c + (lean * (vec2(x, y) - neck) + neck) * k;
    let tail: Vec<_> = (0..=10).map(|i| i as f32 / 10.0).map(|t| c + vec2(-4.0 - 8.5 * t, 11.0 - 1.0 * t - (5.0 + 2.5 * awake * (time * 9.0).sin()) * t * t) * k).collect();
    p.add(Shape::line(tail, Stroke::new(2.6 * k, col)));
    p.add(Shape::convex_polygon([(-3.6, 4.0), (3.6, 4.0), (5.2, 13.6), (-5.2, 13.6)].map(|q| c + vec2(q.0, q.1) * k).to_vec(), col, Stroke::NONE));
    for s in [-1.0, 1.0] {
        p.add(Shape::convex_polygon(vec![head(s * 9.4, -11.6 - 0.8 * awake), head(s * 9.6, -2.0), head(s * 2.6, -8.0)], col, Stroke::new(1.0, col)));
    }
    p.add(Shape::convex_polygon((0..36).map(|i| i as f32 * std::f32::consts::TAU / 36.0).map(|a| head(10.4 * a.cos(), -1.4 + 7.8 * a.sin())).collect(), col, Stroke::NONE));
    // Asleep two lines, awake two eyes that blink every two seconds.
    let open = hv * if awake > 0.0 && (time / 2.0).fract() > 0.93 { 0.1 } else { 1.0 };
    let eye = mix(Color32::from_rgb(30, 31, 36), Color32::from_rgb(250, 250, 252));
    for s in [-1.0, 1.0] {
        p.add(Shape::convex_polygon((0..16).map(|i| i as f32 * std::f32::consts::TAU / 16.0).map(|a| head(s * 4.6 + 1.7 * a.cos(), 0.2 + (0.5 + 2.2 * open) * a.sin())).collect(), eye, Stroke::NONE));
    }
    focus_ring(p, &resp, rect, 20.0);
    resp.on_hover_text(label).clicked()
}

/// Pill with the accent as its outline that pops up once `there`; takes no space before. True when clicked.
pub fn news_pill(ui: &mut Ui, there: bool, icon: Icon, text: &str) -> bool {
    let t = ui.ctx().animate_bool_with_time_and_easing(ui.scope_id().with("news"), there, 0.45, if calm() { egui::emath::easing::cubic_out } else { egui::emath::easing::back_out });
    if t <= 0.01 {
        return false;
    }
    let col = self::text();
    let g = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(14.0), col);
    let (rect, resp) = ui.allocate_exact_size(vec2(news_width(ui, text), 32.0), Sense::click());
    hand(ui, &resp);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
    let hv = anim(ui, resp.id.with("h"), resp.hovered(), FAST);
    let r = Rect::from_center_size(rect.center(), pressed(ui, &resp, rect, 2.0).size() * t);
    let p = ui.painter();
    p.rect_filled(r, 16, ACCENT.gamma_multiply(0.18 + 0.30 * hv));
    p.rect_stroke(r, 16, Stroke::new(2.0, ACCENT), StrokeKind::Inside);
    if t > 0.7 {
        icon_at(p, r.left_center() + vec2(10.0, -9.0), 0.75, icon, col);
        p.galley(pos2(r.left() + 34.0, r.center().y - g.size().y / 2.0), g, col);
    }
    focus_ring(p, &resp, rect, 16.0);
    resp.clicked()
}

pub fn news_width(ui: &Ui, text: &str) -> f32 {
    ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(14.0), Color32::WHITE).size().x.ceil() + 48.0
}

/// Line icons, drawn on a 24 x 24 grid.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Check,
    Warn,
    Download,
    Screen,
    Sound,
    Wifi,
    Chip,
    Board,
    Disk,
    Battery,
    Bug,
    Gauge,
    Ram,
    Broom,
    Power,
    Shield,
    Globe,
    Bulb,
    Game,
    Book,
    Folder,
    Gear,
    Search,
    Start,
    Taskbar,
    Router,
}

pub fn icon(ui: &mut Ui, i: Icon, c: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
    icon_at(ui.painter(), rect.min, 1.0, i, c);
}

/// The same with its top left corner at `min`, `k` times as big (24 px).
pub fn icon_at(p: &Painter, min: egui::Pos2, k: f32, i: Icon, c: Color32) {
    let s = Stroke::new(1.5, c);
    let at = |x: f32, y: f32| min + vec2(x, y) * k;
    let line = |v: &[(f32, f32)]| _ = p.add(Shape::line(v.iter().map(|q| at(q.0, q.1)).collect(), s));
    let frame = |x: f32, y: f32, w: f32, h: f32, r: f32| _ = p.rect_stroke(Rect::from_min_size(at(x, y), vec2(w, h) * k), r * k, s, StrokeKind::Middle);
    let arc = |x: f32, y: f32, r: f32, a: f32, b: f32| {
        let v: Vec<(f32, f32)> = (0..=12).map(|k| (a + (b - a) * k as f32 / 12.0).to_radians()).map(|t| (x + r * t.cos(), y + r * t.sin())).collect();
        line(&v);
    };
    match i {
        Icon::Check => {
            p.circle_stroke(at(12.0, 12.0), 9.0 * k, s);
            line(&[(8.0, 12.5), (11.0, 15.5), (16.0, 9.5)]);
        }
        Icon::Warn => {
            p.circle_stroke(at(12.0, 12.0), 9.0 * k, s);
            line(&[(12.0, 7.5), (12.0, 13.0)]);
            p.circle_filled(at(12.0, 16.0), 1.0 * k, c);
        }
        Icon::Download => {
            line(&[(12.0, 4.0), (12.0, 15.0)]);
            line(&[(7.5, 10.5), (12.0, 15.0), (16.5, 10.5)]);
            line(&[(4.0, 16.0), (4.0, 20.0), (20.0, 20.0), (20.0, 16.0)]);
        }
        Icon::Screen => {
            frame(3.0, 4.0, 18.0, 12.0, 2.0);
            line(&[(12.0, 16.0), (12.0, 20.0)]);
            line(&[(8.0, 20.0), (16.0, 20.0)]);
        }
        Icon::Sound => {
            line(&[(4.0, 9.5), (4.0, 14.5), (7.5, 14.5), (12.0, 18.5), (12.0, 5.5), (7.5, 9.5), (4.0, 9.5)]);
            arc(12.0, 12.0, 4.0, -50.0, 50.0);
            arc(12.0, 12.0, 8.0, -50.0, 50.0);
        }
        Icon::Wifi => {
            for r in [4.5, 8.5, 12.5] {
                arc(12.0, 18.5, r, -135.0, -45.0);
            }
            p.circle_filled(at(12.0, 18.5), 1.5 * k, c);
        }
        Icon::Chip => {
            frame(6.5, 6.5, 11.0, 11.0, 2.0);
            for k in [9.0, 12.0, 15.0] {
                line(&[(k, 3.0), (k, 6.5)]);
                line(&[(k, 17.5), (k, 21.0)]);
                line(&[(3.0, k), (6.5, k)]);
                line(&[(17.5, k), (21.0, k)]);
            }
        }
        Icon::Board => {
            frame(4.0, 3.0, 16.0, 18.0, 2.0);
            frame(7.5, 6.5, 5.0, 5.0, 1.0);
            line(&[(16.0, 6.0), (16.0, 12.0)]);
            line(&[(7.5, 15.0), (16.0, 15.0)]);
            line(&[(7.5, 18.0), (16.0, 18.0)]);
        }
        Icon::Disk => {
            frame(3.0, 7.0, 18.0, 10.0, 2.0);
            line(&[(6.5, 12.0), (12.0, 12.0)]);
            p.circle_filled(at(17.0, 12.0), 1.25 * k, c);
        }
        Icon::Battery => {
            frame(3.0, 7.5, 15.5, 9.0, 2.0);
            line(&[(21.0, 10.5), (21.0, 13.5)]);
            p.rect_filled(Rect::from_min_size(at(5.5, 10.0), vec2(7.0, 4.0)), 1, c);
        }
        Icon::Bug => {
            frame(7.5, 8.0, 9.0, 12.0, 4.5);
            line(&[(12.0, 11.0), (12.0, 20.0)]);
            line(&[(7.5, 11.0), (16.5, 11.0)]);
            for (y, d) in [(10.5, -2.5), (14.0, 0.0), (17.0, 2.5)] {
                line(&[(7.5, y), (3.5, y + d)]);
                line(&[(16.5, y), (20.5, y + d)]);
            }
            line(&[(9.5, 8.0), (7.5, 4.0)]);
            line(&[(14.5, 8.0), (16.5, 4.0)]);
        }
        Icon::Gauge => {
            arc(12.0, 14.0, 9.0, -200.0, 20.0);
            line(&[(12.0, 14.0), (16.0, 9.5)]);
            p.circle_filled(at(12.0, 14.0), 1.5 * k, c);
        }
        Icon::Ram => {
            frame(2.5, 7.0, 19.0, 9.0, 1.5);
            for x in [5.5, 10.5, 15.5] {
                frame(x, 9.5, 3.0, 3.5, 0.5);
            }
            for x in [5.0, 8.5, 15.5, 19.0] {
                line(&[(x, 16.0), (x, 18.5)]);
            }
        }
        Icon::Broom => {
            line(&[(19.0, 3.5), (12.5, 11.0)]);
            line(&[(9.5, 9.5), (15.0, 14.0), (12.0, 20.5), (4.0, 15.5), (9.5, 9.5)]);
            line(&[(8.0, 18.0), (10.0, 14.5)]);
        }
        Icon::Power => {
            line(&[(12.0, 3.0), (12.0, 11.5)]);
            arc(12.0, 13.0, 8.0, -52.0, 232.0);
        }
        Icon::Shield => {
            line(&[(12.0, 3.0), (19.0, 5.5), (19.0, 11.5), (16.5, 17.0), (12.0, 21.0), (7.5, 17.0), (5.0, 11.5), (5.0, 5.5), (12.0, 3.0)]);
            line(&[(9.0, 12.0), (11.3, 14.3), (15.2, 9.5)]);
        }
        Icon::Globe => {
            p.circle_stroke(at(12.0, 12.0), 9.0 * k, s);
            line(&[(3.0, 12.0), (21.0, 12.0)]);
            p.add(Shape::ellipse_stroke(at(12.0, 12.0), vec2(4.0, 9.0), s));
        }
        Icon::Bulb => {
            arc(12.0, 9.5, 6.0, 125.0, 415.0);
            line(&[(8.6, 14.5), (9.5, 17.5), (14.5, 17.5), (15.4, 14.5)]);
            line(&[(10.0, 20.5), (14.0, 20.5)]);
        }
        Icon::Router => {
            frame(3.0, 13.0, 18.0, 6.5, 2.0);
            line(&[(7.0, 13.0), (7.0, 5.5)]);
            line(&[(17.0, 13.0), (17.0, 5.5)]);
            for x in [7.0, 10.5] {
                p.circle_filled(at(x, 16.2), 1.0 * k, c);
            }
        }
        Icon::Folder => line(&[(3.0, 18.5), (3.0, 6.0), (9.0, 6.0), (11.0, 8.5), (21.0, 8.5), (21.0, 18.5), (3.0, 18.5)]),
        Icon::Gear => {
            p.circle_stroke(at(12.0, 12.0), 3.0 * k, s);
            p.circle_stroke(at(12.0, 12.0), 6.5 * k, s);
            for i in 0..8 {
                let v = egui::Vec2::angled(std::f32::consts::FRAC_PI_4 * i as f32);
                p.line_segment([at(12.0, 12.0) + v * 6.5 * k, at(12.0, 12.0) + v * 9.5 * k], Stroke::new(3.0 * k, c));
            }
        }
        Icon::Search => {
            p.circle_stroke(at(10.5, 10.5), 6.5 * k, s);
            line(&[(15.2, 15.2), (20.5, 20.5)]);
        }
        Icon::Start => {
            for (x, y) in [(4.0, 4.0), (13.0, 4.0), (4.0, 13.0), (13.0, 13.0)] {
                frame(x, y, 7.0, 7.0, 1.0);
            }
        }
        Icon::Taskbar => {
            frame(2.5, 4.0, 19.0, 16.0, 2.0);
            line(&[(2.5, 15.5), (21.5, 15.5)]);
            for x in [9.0, 12.0, 15.0] {
                p.circle_filled(at(x, 17.8), 0.9 * k, c);
            }
        }
        Icon::Game => {
            frame(2.5, 7.0, 19.0, 11.0, 5.5);
            line(&[(8.0, 10.2), (8.0, 14.8)]);
            line(&[(5.7, 12.5), (10.3, 12.5)]);
            p.circle_filled(at(15.0, 14.0), 1.25 * k, c);
            p.circle_filled(at(17.5, 11.2), 1.25 * k, c);
        }
        Icon::Book => {
            line(&[(12.0, 6.5), (9.0, 4.5), (3.0, 4.5), (3.0, 18.0), (9.0, 18.0), (12.0, 20.0), (15.0, 18.0), (21.0, 18.0), (21.0, 4.5), (15.0, 4.5), (12.0, 6.5), (12.0, 20.0)]);
        }
    }
}

/// Thin horizontal bar, `v` 0..=1; `bad` = needs attention.
pub fn bar(ui: &mut Ui, v: f32, bad: bool) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
    // Every step is a picture of the whole window: glide only for what one can see, only while somebody looks, and not for the
    // small ups and downs of a live number (with those the window was drawn anew all the time).
    let to = (v.clamp(0.0, 1.0) * 100.0).round() / 100.0;
    let looks = ui.input(|i| i.focused) && ui.is_rect_visible(r);
    let secs = ui.data_mut(|d| {
        let last = d.get_temp_mut_or(resp.id.with("to"), (to, 0.0f32));
        if last.0 != to {
            *last = (to, if (last.0 - to).abs() >= 0.1 { 0.3 } else { 0.0 });
        }
        if looks { last.1 } else { 0.0 }
    });
    let v = ui.ctx().animate_value_with_time(resp.id, to, secs);
    ui.painter().rect_filled(r, 2, w(28));
    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * v, r.height())), 2, if bad { err() } else { ACCENT });
}

/// Parts of a whole side by side, 2 px apart. The one under the pointer gets bigger at once and names itself, the others step back.
/// `hot` = the part to show so because the pointer is on it elsewhere. Returns the one under the pointer here.
pub fn stack(ui: &mut Ui, total: u64, parts: &[(u64, Color32, String)], hot: Option<usize>) -> Option<usize> {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    ui.painter().rect_filled(r, 4, w(20));
    let mut x = r.left();
    let (mut hit, mut top) = (None, None);
    let any = anim(ui, resp.id.with("any"), hot.is_some(), FAST);
    for (i, (n, c, _)) in parts.iter().enumerate() {
        let wide = r.width() * (*n as f64 / total.max(1) as f64) as f32;
        if wide >= 1.0 {
            let part = Rect::from_min_size(pos2(x, r.top()), vec2((wide - 2.0).max(1.0), r.height()));
            let big = anim(ui, resp.id.with(i), hot == Some(i), 0.14);
            if big > 0.0 {
                top = Some((part.expand2(vec2(4.0, 4.0) * if calm() { 0.0 } else { big }), *c));
            } else {
                ui.painter().rect_filled(part, 4.0f32.min(part.width() / 2.0), c.gamma_multiply(1.0 - 0.45 * any));
            }
            if resp.hover_pos().is_some_and(|p| p.x >= x && p.x < x + wide) {
                hit = Some(i);
            }
            x += wide;
        }
    }
    if let Some((part, c)) = top {
        ui.painter().rect_filled(part, 5.0f32.min(part.width() / 2.0), c);
    }
    if let Some(i) = hit {
        // No waiting: it follows the pointer like the bar does.
        egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), resp.id.with("tip"), egui::PopupAnchor::Pointer).gap(12.0).show(|ui| ui.label(&parts[i].2));
    }
    hit
}

/// Place holder while something loads: a lighter band runs across all of them together.
pub fn skeleton(ui: &mut Ui, size: egui::Vec2, rad: f32) {
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    let win = ui.ctx().content_rect();
    let x = win.left() - 160.0 + (win.width() + 320.0) * (ui.input(|i| i.time) / 1.5).fract() as f32;
    ui.painter().add(rrect_grad(r, rad, 24, |u, _| w(16 + (22.0 * (1.0 - (r.left() + r.width() * u - x).abs() / 160.0).max(0.0)) as u8)));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
}

/// A card that is still loading: a title and `n` lines.
pub fn skeleton_card(ui: &mut Ui, n: usize) {
    card(ui, |ui| {
        let w = ui.available_width();
        skeleton(ui, vec2(w * 0.3, 16.0), 4.0);
        for k in 0..n {
            skeleton(ui, vec2(w * [1.0, 0.86, 0.94][k % 3], 12.0), 4.0);
        }
    });
}

/// Open ring from bottom left to bottom right, `v` 0..=1 of it filled.
pub fn ring(p: &Painter, c: egui::Pos2, r: f32, v: f32, col: Color32) {
    let arc = |to: f32, col| {
        let v: Vec<_> = (0..=40).map(|k| (135.0 + 270.0 * to * k as f32 / 40.0).to_radians()).map(|a| c + r * vec2(a.cos(), a.sin())).collect();
        p.add(Shape::line(v, Stroke::new(6.0, col)));
    };
    arc(1.0, w(28));
    if v > 0.0 {
        arc(v.min(1.0), col);
    }
}

/// `n` cards below each other, in a wide window in two columns (the next one goes into the shorter column).
pub fn flow(ui: &mut Ui, n: usize, mut add: impl FnMut(&mut Ui, usize)) {
    if n < 2 || ui.available_width() < 1100.0 {
        for i in 0..n {
            add(ui, i);
            ui.add_space(4.0);
        }
        return;
    }
    ui.columns(2, |c| {
        for i in 0..n {
            let k = usize::from(c[1].min_rect().bottom() + 8.0 < c[0].min_rect().bottom());
            add(&mut c[k], i);
            c[k].add_space(4.0);
        }
    });
}

/// Question or explanation above everything else. true = closed with Esc or a click beside it.
pub fn modal<R>(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut Ui) -> R) -> (R, bool) {
    let m = egui::Modal::new(egui::Id::unique(id)).frame(Frame::new().inner_margin(24.0)).show(ctx, |ui| {
        let slot = ui.painter().add(Shape::Noop);
        ui.set_width(width);
        let out = enter(ui, "in", 1, add);
        ui.painter().set(slot, frosted(ui.min_rect().expand(24.0), 20.0));
        out
    });
    let close = m.should_close();
    (m.inner, close)
}

/// Line of the last `span` seconds, newest at the right. `pts` = (seconds ago, value), `range` = scale bottom and top.
pub fn history(ui: &mut Ui, pts: &[(f32, f32)], range: (f32, f32), unit: &str, span: f32, now: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 104.0), Sense::hover());
    let plot = Rect::from_min_max(rect.min + vec2(72.0, 8.0), rect.max - vec2(8.0, 24.0));
    let at = |(ago, v): (f32, f32)| pos2(plot.right() - plot.width() * ago / span, plot.bottom() - plot.height() * ((v - range.0) / (range.1 - range.0)).clamp(0.0, 1.0));
    let p = ui.painter();
    let font = FontId::proportional(11.0);
    for k in [0.0, 0.5, 1.0] {
        let v = range.0 + (range.1 - range.0) * k;
        let y = at((0.0, v)).y;
        p.line_segment([pos2(plot.left(), y), pos2(plot.right(), y)], Stroke::new(1.0, w(14)));
        p.text(pos2(plot.left() - 8.0, y), Align2::RIGHT_CENTER, format!("{v:.0} {unit}"), font.clone(), text3());
    }
    p.text(pos2(plot.left(), plot.bottom() + 6.0), Align2::LEFT_TOP, format!("-{:.0} min", span / 60.0), font.clone(), text3());
    p.text(pos2(plot.right(), plot.bottom() + 6.0), Align2::RIGHT_TOP, now, font, text3());
    p.add(Shape::line(pts.iter().map(|x| at(*x)).collect(), Stroke::new(2.0, ACCENT)));
    if let Some(x) = pts.last() {
        p.circle_filled(at(*x), 4.0, text());
    }
}

/// Fan curve plot: x = temperature 20..100 C, y = fan 0..100 %, five points. `edit` = points can be dragged
/// (mouse, or arrow keys while focused); otherwise the curve is shown grey. `live` = current temperature marker.
/// `seen` = lowest and highest temperature of the last minutes, shown as a band: that part of the curve matters.
/// True if the curve changed.
pub fn curve_plot(ui: &mut Ui, c: &mut Curve, edit: bool, steps: bool, live: Option<f32>, seen: Option<(f32, f32)>) -> bool {
    let (rect, base) = ui.allocate_exact_size(vec2(ui.available_width(), 176.0), Sense::hover());
    let plot = Rect::from_min_max(rect.min + vec2(44.0, 8.0), rect.max - vec2(24.0, 24.0));
    let span = f32::from(T_MAX - T_MIN);
    let to_pos = |t: f32, pct: f32| pos2(plot.left() + plot.width() * (t - f32::from(T_MIN)) / span, plot.bottom() - plot.height() * pct / 100.0);
    let before = *c;
    let mut focus = None;
    if edit {
        for i in 0..5 {
            let r = Rect::from_center_size(to_pos(f32::from(c[i].0), f32::from(c[i].1)), vec2(24.0, 24.0));
            let resp = ui.interact(r, base.id.with(i), Sense::click_and_drag());
            hand(ui, &resp);
            if let Some(pos) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
                let (t, pct) = (f32::from(T_MIN) + (pos.x - plot.left()) / plot.width() * span, (plot.bottom() - pos.y) / plot.height() * 100.0);
                drag_point(c, i, t, pct);
            }
            if resp.has_focus() {
                ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
                let key = |k| i32::from(ui.input(|s| s.key_pressed(k)));
                let (dt, dp) = (key(egui::Key::ArrowRight) - key(egui::Key::ArrowLeft), key(egui::Key::ArrowUp) - key(egui::Key::ArrowDown));
                if dt != 0 || dp != 0 {
                    drag_point(c, i, f32::from(c[i].0) + dt as f32, f32::from(c[i].1) + dp as f32);
                }
                focus = Some(i);
            }
        }
    }
    let p = ui.painter_at(rect);
    p.rect_filled(Rect::from_min_max(pos2(plot.left(), to_pos(0.0, f32::from(MIN_PCT)).y), plot.right_bottom()), 0, w(8)); // below the minimum: never written
    if let Some((lo, hi)) = seen {
        let x = |t: f32| to_pos(t.clamp(f32::from(T_MIN), f32::from(T_MAX)), 0.0).x;
        p.rect_filled(Rect::from_min_max(pos2(x(lo), plot.top()), pos2(x(hi), plot.bottom())), 0, w(16));
    }
    let font = FontId::proportional(11.0);
    for t in (T_MIN..=T_MAX).step_by(20) {
        let x = to_pos(f32::from(t), 0.0).x;
        p.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], Stroke::new(1.0, w(14)));
        p.text(pos2(x, plot.bottom() + 6.0), Align2::CENTER_TOP, format!("{t} °C"), font.clone(), text3());
    }
    for pct in (0..=100).step_by(25) {
        let y = to_pos(0.0, pct as f32).y;
        p.line_segment([pos2(plot.left(), y), pos2(plot.right(), y)], Stroke::new(1.0, w(14)));
        p.text(pos2(plot.left() - 8.0, y), Align2::RIGHT_CENTER, format!("{pct} %"), font.clone(), text3());
    }
    let col = if edit { ACCENT } else { w(90) };
    let mut line = vec![to_pos(f32::from(T_MIN), f32::from(c[0].1))];
    for (i, q) in c.iter().enumerate() {
        if steps && i > 0 {
            line.push(to_pos(f32::from(q.0), f32::from(c[i - 1].1)));
        }
        line.push(to_pos(f32::from(q.0), f32::from(q.1)));
    }
    line.push(to_pos(f32::from(T_MAX), f32::from(c[4].1)));
    p.add(Shape::line(line, Stroke::new(2.0, col)));
    if let Some(t) = live {
        let t = t.clamp(f32::from(T_MIN), f32::from(T_MAX));
        let at = to_pos(t, f32::from(if steps { step_percent(c, t) } else { curve_percent(c, t) }));
        p.line_segment([pos2(at.x, plot.top()), pos2(at.x, plot.bottom())], Stroke::new(1.0, w(30)));
        p.circle_filled(at, 4.0, text());
    }
    for (i, q) in c.iter().enumerate() {
        let at = to_pos(f32::from(q.0), f32::from(q.1));
        p.circle_filled(at, 5.0, col);
        p.circle_stroke(at, 5.0, Stroke::new(1.0, w(60)));
        if focus == Some(i) {
            p.circle_stroke(at, 9.0, Stroke::new(2.0, text()));
        }
    }
    *c != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crescent_borders_meet() {
        let (o, i) = crescent(pos2(0.0, 0.0), 10.0, 6.5, -0.7, 8.5);
        assert!((o[0] - i[0]).length() < 0.01 && (o[24] - i[24]).length() < 0.01, "{o:?} {i:?}");
    }

    #[test]
    fn pops_in_on_change_only() {
        let ctx = egui::Context::default();
        let run = |key| {
            let mut o = 0.0;
            ctx.run_ui(egui::RawInput::default(), |ui| o = enter(ui, "t", key, |ui| ui.opacity())).textures_delta.clear();
            o
        };
        assert_eq!((run(1), run(1)), (1.0, 1.0));
        assert!(run(2) < 1.0);
    }

    /// Press on the first segment, hold, move onto the last one: the selection goes along.
    #[test]
    fn hold_and_slide() {
        let ctx = egui::Context::default();
        let mut cur = 0;
        let mut run = |events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 100.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| _ = segmented(ui, &mut cur, &[(0, "Overview"), (1, "Glass"), (2, "Fans")], true)).textures_delta.clear();
            cur
        };
        let at = |x| egui::Event::PointerMoved(pos2(x, 28.0));
        let down = egui::Event::PointerButton { pos: pos2(20.0, 28.0), button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() };
        run(vec![]);
        run(vec![at(20.0)]);
        run(vec![down]);
        run(vec![at(130.0)]);
        assert_eq!(run(vec![]), 1);
        run(vec![at(390.0)]);
        assert_eq!(run(vec![]), 2);
    }
}
