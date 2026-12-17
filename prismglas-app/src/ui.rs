//! Look of the app: Windows 11 acrylic window, iOS 26 feel, calm graphite chrome with one blue accent.
//! Design rules after unslop by Damir Sokolovsky (CC BY 4.0): 4 px grid, one neutral ramp, three text roles,
//! hairlines instead of glows, nested radii, one ease-out curve (<= 200 ms, only on state changes, nothing loops).
//! Everything is painted by hand on a semi-transparent window; egui repaints only while an animation runs.

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Frame, Mesh, Painter,
    Rect, Response, Sense, Shadow, Shape, Stroke, StrokeKind, Ui,
};
use crate::fans::{curve_percent, drag_point, Curve, MIN_PCT, T_MAX, T_MIN};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::sync::Arc;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{CallWindowProcW, DefWindowProcW, SetWindowLongPtrW, GWLP_WNDPROC, WM_NCACTIVATE, WNDPROC};

/// The one accent: blue near iOS #0A84FF, darkened so white text on it reaches 4.5:1.
pub const ACCENT: Color32 = Color32::from_rgb(0, 114, 230);
/// Status dot only (connected / active), never a control color.
pub const OK: Color32 = Color32::from_rgb(48, 209, 88);
pub const ERR: Color32 = Color32::from_rgb(255, 120, 112);
/// Text roles: white at 92 % / 62 % / 45 %.
pub const TEXT: Color32 = Color32::from_rgba_premultiplied(235, 235, 235, 235);
pub const TEXT2: Color32 = Color32::from_rgba_premultiplied(158, 158, 158, 158);
pub const TEXT3: Color32 = Color32::from_rgba_premultiplied(115, 115, 115, 115);
const ANIM: f32 = 0.18;
const FAST: f32 = 0.12;
pub const SEMIBOLD: &str = "semibold";

/// White with `a`/255 opacity: surface steps and hairlines (card 7 %, hairline 9 %).
pub fn w(a: u8) -> Color32 {
    Color32::from_white_alpha(a)
}

/// Window background tint: graphite at ~44 % over the acrylic (keeps text readable on bright wallpapers);
/// solid when the system has no backdrop.
pub fn bg(acrylic: bool) -> Color32 {
    if acrylic {
        Color32::from_rgba_unmultiplied(14, 15, 18, 112)
    } else {
        Color32::from_rgb(20, 20, 23)
    }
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
    set(20, 1); // DWMWA_USE_IMMERSIVE_DARK_MODE
    set(33, 2); // DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND
    let ok = set(38, 3) || set(38, 2); // DWMWA_SYSTEMBACKDROP_TYPE: 3 = acrylic (transient), 2 = Mica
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

    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = Color32::from_rgba_unmultiplied(24, 25, 28, 245);
    v.window_stroke = Stroke::new(1.0, w(30));
    v.window_corner_radius = 16.into();
    v.menu_corner_radius = 12.into();
    v.extreme_bg_color = Color32::from_black_alpha(70);
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = ACCENT;
    let wd = &mut v.widgets;
    for (s, a) in [(&mut wd.inactive, 20), (&mut wd.hovered, 32), (&mut wd.active, 44), (&mut wd.open, 32)] {
        s.weak_bg_fill = w(a);
        s.bg_fill = w(a);
        s.bg_stroke = Stroke::new(1.0, w(26));
        s.fg_stroke = Stroke::new(1.0, TEXT);
        s.corner_radius = 10.into();
    }
    wd.noninteractive.bg_stroke = Stroke::new(1.0, w(23));
    wd.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    wd.noninteractive.corner_radius = 10.into();
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 12.0);
        s.spacing.button_padding = vec2(12.0, 4.0);
        s.spacing.interact_size.y = 32.0;
        s.spacing.scroll = egui::style::ScrollStyle::floating();
        s.animation_time = ANIM;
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

/// Eased 0..1 animation toward `v`: the one curve used everywhere (ease-out).
fn anim(ui: &Ui, id: egui::Id, v: bool, secs: f32) -> f32 {
    ui.ctx().animate_bool_with_time_and_easing(id, v, secs, egui::emath::easing::cubic_out)
}

/// What was clicked gives way while held and eases back: `by` px at full press.
fn pressed(ui: &Ui, resp: &Response, rect: Rect, by: f32) -> Rect {
    rect.shrink(by * anim(ui, resp.id.with("press"), resp.is_pointer_button_down_on(), FAST))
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
        p.rect_stroke(rect.expand(2.0), rad + 2.0, Stroke::new(2.0, TEXT), StrokeKind::Outside);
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
    let slot = ui.painter().add(Shape::Noop);
    let out = Frame::new().inner_margin(16).show(ui, |ui| {
        let width = ui.available_width();
        ui.set_width(width);
        add(ui)
    });
    let rect = out.response.rect;
    ui.painter().set(slot, Shape::Vec(vec![Shape::rect_filled(rect, 16, w(18)), Shape::rect_stroke(rect, 16, Stroke::new(1.0, w(23)), StrokeKind::Inside)]));
    out.inner
}

/// Secondary text (62 %).
pub fn dim(t: &str) -> egui::RichText {
    egui::RichText::new(t).color(TEXT2)
}

/// Meta text (45 %).
pub fn muted(t: &str) -> egui::RichText {
    egui::RichText::new(t).color(TEXT3)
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

fn knob(p: &Painter, c: egui::Pos2, r: f32) {
    let rect = Rect::from_center_size(c, vec2(2.0 * r, 2.0 * r));
    p.add(Shadow { offset: [0, 1], blur: 4, spread: 0, color: Color32::from_black_alpha(70) }.as_shape(rect, r));
    p.circle_filled(c, r, Color32::WHITE);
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
    knob(p, pos2(r.left() + 12.0 + 20.0 * t, r.center().y), 10.0);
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
    knob(p, pos2(kx, cy), kr);
    if resp.has_focus() {
        p.circle_stroke(pos2(kx, cy), 12.0, Stroke::new(2.0, TEXT));
    }
    num_text(p, pos2(rect.right(), cy), &format!("{v} %"), 14.0, TEXT2);
    resp
}

/// (height, segment widths) of a segmented control.
fn seg_dims<'a>(ui: &Ui, labels: impl Iterator<Item = &'a str>, big: bool) -> (f32, Vec<f32>) {
    let ws = labels.map(|l| ui.painter().layout_no_wrap(l.to_string(), FontId::proportional(14.0), TEXT).size().x.ceil() + 32.0).collect();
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
    p.rect_filled(rect, h / 2.0, Color32::from_black_alpha(56));
    p.rect_stroke(rect, h / 2.0, Stroke::new(1.0, w(23)), StrokeKind::Inside);
    p.rect_filled(thumb, ih / 2.0, if enabled { w(36) } else { w(22) });
    p.rect_stroke(thumb, ih / 2.0, Stroke::new(1.0, w(46)), StrokeKind::Inside);
    for (i, (_, label)) in items.iter().enumerate() {
        let k = ks[i].max(if resps[i].hovered() && enabled { 0.5 } else { 0.0 });
        p.text(segs[i].center(), Align2::CENTER_CENTER, label, FontId::proportional(14.0), TEXT2.lerp_to_gamma(TEXT, k));
        focus_ring(p, &resps[i], segs[i], ih / 2.0);
    }
    changed
}

/// Button: radius 10, hover lighter, press slightly smaller. `primary` = accent fill with white text; `min_w` = minimum width.
pub fn pill_button(ui: &mut Ui, text: &str, primary: bool, min_w: f32) -> Response {
    let col = if primary { Color32::WHITE } else { TEXT };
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
    let r = if resp.is_pointer_button_down_on() { 9.0 } else { 10.0 };
    let en = ui.is_enabled();
    let p = ui.painter();
    p.circle_filled(rect.center(), r, Color32::from_rgb(c[0], c[1], c[2]));
    p.circle_stroke(rect.center(), r, Stroke::new(1.0, w(if resp.hovered() { 110 } else { 50 })));
    if t > 0.0 {
        p.circle_stroke(rect.center(), 13.0, Stroke::new(2.0, if en { ACCENT } else { w(110) }.gamma_multiply(t)));
    }
    if resp.has_focus() {
        p.circle_stroke(rect.center(), 14.5, Stroke::new(1.5, TEXT));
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
}

pub fn icon(ui: &mut Ui, i: Icon, c: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
    let (p, s) = (ui.painter(), Stroke::new(1.5, c));
    let at = |x: f32, y: f32| rect.min + vec2(x, y);
    let line = |v: &[(f32, f32)]| _ = p.add(Shape::line(v.iter().map(|q| at(q.0, q.1)).collect(), s));
    let frame = |x: f32, y: f32, w: f32, h: f32, r: f32| _ = p.rect_stroke(Rect::from_min_size(at(x, y), vec2(w, h)), r, s, StrokeKind::Middle);
    let arc = |x: f32, y: f32, r: f32, a: f32, b: f32| {
        let v: Vec<(f32, f32)> = (0..=12).map(|k| (a + (b - a) * k as f32 / 12.0).to_radians()).map(|t| (x + r * t.cos(), y + r * t.sin())).collect();
        line(&v);
    };
    match i {
        Icon::Check => {
            p.circle_stroke(at(12.0, 12.0), 9.0, s);
            line(&[(8.0, 12.5), (11.0, 15.5), (16.0, 9.5)]);
        }
        Icon::Warn => {
            p.circle_stroke(at(12.0, 12.0), 9.0, s);
            line(&[(12.0, 7.5), (12.0, 13.0)]);
            p.circle_filled(at(12.0, 16.0), 1.0, c);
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
            p.circle_filled(at(12.0, 18.5), 1.5, c);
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
            p.circle_filled(at(17.0, 12.0), 1.25, c);
        }
        Icon::Battery => {
            frame(3.0, 7.5, 15.5, 9.0, 2.0);
            line(&[(21.0, 10.5), (21.0, 13.5)]);
            p.rect_filled(Rect::from_min_size(at(5.5, 10.0), vec2(7.0, 4.0)), 1, c);
        }
    }
}

/// Thin horizontal bar, `v` 0..=1; `bad` = needs attention.
pub fn bar(ui: &mut Ui, v: f32, bad: bool) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
    ui.painter().rect_filled(r, 2, w(28));
    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * v.clamp(0.0, 1.0), r.height())), 2, if bad { ERR } else { ACCENT });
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
        p.text(pos2(plot.left() - 8.0, y), Align2::RIGHT_CENTER, format!("{v:.0} {unit}"), font.clone(), TEXT3);
    }
    p.text(pos2(plot.left(), plot.bottom() + 6.0), Align2::LEFT_TOP, format!("-{:.0} min", span / 60.0), font.clone(), TEXT3);
    p.text(pos2(plot.right(), plot.bottom() + 6.0), Align2::RIGHT_TOP, now, font, TEXT3);
    p.add(Shape::line(pts.iter().map(|x| at(*x)).collect(), Stroke::new(2.0, ACCENT)));
    if let Some(x) = pts.last() {
        p.circle_filled(at(*x), 4.0, TEXT);
    }
}

/// Fan curve plot: x = temperature 20..100 C, y = fan 0..100 %, five points. `edit` = points can be dragged
/// (mouse, or arrow keys while focused); otherwise the curve is shown grey. `live` = current temperature marker.
/// `seen` = lowest and highest temperature of the last minutes, shown as a band: that part of the curve matters.
/// True if the curve changed.
pub fn curve_plot(ui: &mut Ui, c: &mut Curve, edit: bool, live: Option<f32>, seen: Option<(f32, f32)>) -> bool {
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
        p.text(pos2(x, plot.bottom() + 6.0), Align2::CENTER_TOP, format!("{t} °C"), font.clone(), TEXT3);
    }
    for pct in (0..=100).step_by(25) {
        let y = to_pos(0.0, pct as f32).y;
        p.line_segment([pos2(plot.left(), y), pos2(plot.right(), y)], Stroke::new(1.0, w(14)));
        p.text(pos2(plot.left() - 8.0, y), Align2::RIGHT_CENTER, format!("{pct} %"), font.clone(), TEXT3);
    }
    let col = if edit { ACCENT } else { w(90) };
    let mut line = vec![to_pos(f32::from(T_MIN), f32::from(c[0].1))];
    line.extend(c.iter().map(|q| to_pos(f32::from(q.0), f32::from(q.1))));
    line.push(to_pos(f32::from(T_MAX), f32::from(c[4].1)));
    p.add(Shape::line(line, Stroke::new(2.0, col)));
    if let Some(t) = live {
        let t = t.clamp(f32::from(T_MIN), f32::from(T_MAX));
        let at = to_pos(t, f32::from(curve_percent(c, t)));
        p.line_segment([pos2(at.x, plot.top()), pos2(at.x, plot.bottom())], Stroke::new(1.0, w(30)));
        p.circle_filled(at, 4.0, TEXT);
    }
    for (i, q) in c.iter().enumerate() {
        let at = to_pos(f32::from(q.0), f32::from(q.1));
        p.circle_filled(at, 5.0, col);
        p.circle_stroke(at, 5.0, Stroke::new(1.0, w(60)));
        if focus == Some(i) {
            p.circle_stroke(at, 9.0, Stroke::new(2.0, TEXT));
        }
    }
    *c != before
}

#[cfg(test)]
mod tests {
    use super::*;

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
