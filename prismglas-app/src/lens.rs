//! Real glass inside the window: what was painted below a surface is read back, bent at the rim like in a lens, frosted and
//! painted again. egui paints in order, so it is enough to add the shape after the things it lies on.

use eframe::egui::{self, Color32, PaintCallback, Rect, Shape};
use eframe::egui_glow::{CallbackFn, ShaderVersion};
use eframe::glow::{self, HasContext};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub struct Lens {
    pub radius: f32,
    /// Frost in points, 0 = clear.
    pub blur: f32,
    /// Width of the rim that bends the picture, in points.
    pub rim: f32,
    /// Laid over the frosted picture.
    pub tint: Color32,
}

/// The graphics driver cannot do it (seen once, stays so): `shape` gives a plain surface then.
static BROKEN: AtomicBool = AtomicBool::new(false);

pub fn shape(rect: Rect, l: Lens) -> Shape {
    if BROKEN.load(Relaxed) {
        let solid = |c: u8| c.max(if l.tint.r() > 128 { 236 } else { 40 });
        return Shape::rect_filled(rect, l.radius, Color32::from_rgb(solid(l.tint.r()), solid(l.tint.g()), solid(l.tint.b())));
    }
    Shape::Callback(PaintCallback {
        rect,
        callback: Arc::new(CallbackFn::new(move |info, painter| {
            thread_local!(static GPU: RefCell<Option<Gpu>> = const { RefCell::new(None) });
            GPU.with_borrow_mut(|g| {
                // SAFETY: the context is current inside a paint callback and is the only one of this thread.
                unsafe {
                    if g.is_none() && !BROKEN.load(Relaxed) {
                        *g = Gpu::new(painter.gl());
                        BROKEN.store(g.is_none(), Relaxed);
                    }
                    if let Some(g) = g {
                        g.draw(painter.gl(), &info, l);
                    }
                }
            });
        })),
    })
}

struct Gpu {
    program: glow::Program,
    vao: glow::VertexArray,
    tex: glow::Texture,
}

const VERTEX: &str = "void main() { gl_Position = vec4(vec2((gl_VertexID << 1) & 2, gl_VertexID & 2) * 2.0 - 1.0, 0.0, 1.0); }";

/// Colours are premultiplied, and alpha counts: the window itself is see-through.
const FRAGMENT: &str = "
uniform sampler2D u_tex;
uniform vec4 u_rect;
uniform vec4 u_copy;
uniform vec4 u_tint;
uniform vec3 u_lens; // radius, blur, rim
out vec4 color;
float dist(vec2 p) {
    vec2 q = abs(p) - u_rect.zw * 0.5 + u_lens.x;
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - u_lens.x;
}
vec4 at(vec2 p, float lod) { return textureLod(u_tex, (p - u_copy.xy) / u_copy.zw, lod); }
void main() {
    vec2 f = gl_FragCoord.xy;
    vec2 p = f - u_rect.xy - u_rect.zw * 0.5;
    float d = dist(p);
    vec2 n = normalize(vec2(dist(p + vec2(1.0, 0.0)) - dist(p - vec2(1.0, 0.0)), dist(p + vec2(0.0, 1.0)) - dist(p - vec2(0.0, 1.0))) + 1e-5);
    float k = clamp(1.0 + d / u_lens.z, 0.0, 1.0);
    vec2 q = f - n * k * k * k * u_lens.z * (u_lens.y < 0.5 ? 0.5 : 1.4);
    vec4 c = vec4(0.0);
    if (u_lens.y < 0.5) {
        // Clear glass splits the colours a little at the rim.
        vec2 s = n * k * k * 1.5;
        vec4 m = at(q, 0.0);
        c = vec4(at(q + s, 0.0).r, m.g, at(q - s, 0.0).b, m.a);
    } else {
        float lod = log2(1.0 + u_lens.y * 0.3);
        for (int i = 0; i < 24; i++) {
            float a = float(i) * 2.39996;
            c += at(q + sqrt((float(i) + 0.5) / 24.0) * u_lens.y * vec2(cos(a), sin(a)), lod);
        }
        c /= 24.0;
        // Frost washes colours out, glass does not.
        c.rgb = clamp(mix(vec3(dot(c.rgb, vec3(0.299, 0.587, 0.114))), c.rgb, 1.35), 0.0, c.a);
    }
    c = u_tint + c * (1.0 - u_tint.a);
    // Light from the top left catches the edge, and a little of it leaves at the opposite one.
    float edge = smoothstep(-2.0, -0.5, d);
    float l = dot(n, normalize(vec2(-0.5, 1.0)));
    float shine = edge * (0.10 + 0.42 * pow(max(l, 0.0), 2.0) + 0.20 * pow(max(-l, 0.0), 3.0));
    c += (1.0 - c) * shine;
    color = mix(at(f, 0.0), c, clamp(0.5 - d, 0.0, 1.0));
}";

impl Gpu {
    unsafe fn new(gl: &glow::Context) -> Option<Gpu> {
        let v = ShaderVersion::get(gl);
        if !v.is_new_shader_interface() {
            return None;
        }
        let head = format!("{}\n{}", v.version_declaration(), if v.is_embedded() { "precision highp float;\n" } else { "" });
        let program = gl.create_program().ok()?;
        for (kind, body) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
            let s = gl.create_shader(kind).ok()?;
            gl.shader_source(s, &format!("{head}{body}"));
            gl.compile_shader(s);
            gl.attach_shader(program, s);
            gl.delete_shader(s); // goes with the program
        }
        gl.link_program(program); // fails too if a shader did not compile
        if !gl.get_program_link_status(program) {
            eprintln!("glass shader: {}", gl.get_program_info_log(program));
            gl.delete_program(program);
            return None;
        }
        Some(Gpu { program, vao: gl.create_vertex_array().ok()?, tex: gl.create_texture().ok()? })
    }

    unsafe fn draw(&self, gl: &glow::Context, info: &egui::PaintCallbackInfo, l: Lens) {
        let (px, v) = (info.pixels_per_point, info.viewport_in_pixels());
        // A bit more than the surface, but never outside the window: there is nothing to read.
        let more = (l.blur * px) as i32 + 2;
        let [sw, sh] = info.screen_size_px.map(|x| x as i32);
        let (x0, y0) = ((v.left_px - more).clamp(0, sw), (v.from_bottom_px - more).clamp(0, sh));
        let (x1, y1) = ((v.left_px + v.width_px + more).clamp(0, sw), (v.from_bottom_px + v.height_px + more).clamp(0, sh));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(self.tex));
        gl.copy_tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8, x0, y0, x1 - x0, y1 - y0, 0);
        for (k, val) in [
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, k, val as i32);
        }
        gl.generate_mipmap(glow::TEXTURE_2D);
        gl.use_program(Some(self.program));
        let at = |n: &str| gl.get_uniform_location(self.program, n);
        let (w, h) = (v.width_px as f32, v.height_px as f32);
        gl.uniform_1_i32(at("u_tex").as_ref(), 0);
        gl.uniform_4_f32(at("u_rect").as_ref(), v.left_px as f32, v.from_bottom_px as f32, w, h);
        gl.uniform_4_f32(at("u_copy").as_ref(), x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32);
        let [r, g, b, a] = l.tint.to_array().map(|c| f32::from(c) / 255.0);
        gl.uniform_4_f32(at("u_tint").as_ref(), r, g, b, a);
        gl.uniform_3_f32(at("u_lens").as_ref(), (l.radius * px).min(w.min(h) / 2.0), l.blur * px, (l.rim * px).max(1.0));
        // The shader mixes with what was there itself. egui sets its own state again after a callback.
        gl.disable(glow::BLEND);
        gl.bind_vertex_array(Some(self.vao));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.bind_vertex_array(None);
        gl.bind_texture(glow::TEXTURE_2D, None);
    }
}
