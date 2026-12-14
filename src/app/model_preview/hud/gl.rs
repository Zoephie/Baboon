//! Drawing a [`HudScene`] with the kit's own HUD shaders: each widget a
//! quad whose corners the vertex shader moves onto the virtual screen,
//! bends through the curvature and fits to the safe area. [`Look::Bitmaps`]
//! draws each bitmap as it is instead, flat, with a shader of our own.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui;
use eframe::glow::{self, HasContext as _};

use super::layout::{curvature_basis, safe_area};
use super::scene::{Blend, HudQuad, HudScene, Look, quad_mesh};
use crate::app::model_preview::gl::program::Linked;

/// What the HUD keeps on the GPU between frames, for one GL context.
struct HudGl {
    context_id: usize,
    vertex_array: glow::NativeVertexArray,
    /// Each quad's mesh in turn: position and texture coordinate both its
    /// local point, 0 to 1 across the sprite.
    mesh: glow::NativeBuffer,
    /// By shader file; a program that failed to link is not tried again.
    programs: HashMap<String, Option<Linked>>,
    /// By bitmap path and image index.
    textures: HashMap<(String, usize), Option<glow::NativeTexture>>,
}

thread_local! {
    static HUD_GL: RefCell<Option<HudGl>> = const { RefCell::new(None) };
}

const POSITION: u32 = 0;
const TEXCOORD: u32 = 1;

/// The field of view, in radians, of the sphere Halo 3's shaders are given
/// to draw a widget flat.
const FLAT_SPHERE_FOV: f32 = 0.05;

/// What [`Look::Bitmaps`] programs are kept under: no shader file has it.
const BITMAPS: &str = "<bitmaps>";

/// [`Look::Bitmaps`]: the quad placed as the HUD's own vertex shader
/// places it, without the curvature, taking the same uniforms.
const BITMAPS_VERTEX: &str = "#version 410 core
in vec2 a_POSITION0;
in vec2 a_TEXCOORD0;
uniform vec4 chud_screen_size;
uniform vec4 chud_screen_scale_and_offset;
uniform vec4 chud_widget_transform1;
uniform vec4 chud_widget_transform2;
uniform vec4 chud_texture_transform;
uniform vec4 chud_basis_01;
uniform vec4 chud_basis_23;
uniform vec4 chud_basis_45;
uniform vec4 chud_basis_67;
uniform vec4 chud_basis_8;
out vec2 v_uv;
void main() {
    vec4 local = vec4(a_POSITION0, 0.0, 1.0);
    vec2 share = vec2(dot(local, chud_widget_transform1), dot(local, chud_widget_transform2)) / chud_screen_size.zw;
    // Bent through the curvature's basis, as the game's shaders bend it
    // (a flat basis leaves it as it is).
    float x = 2.0 * share.x - 1.0;
    float y = 2.0 * share.y - 1.0;
    vec2 bent = x * x * y * y * chud_basis_01.xy + x * x * y * chud_basis_01.zw
        + x * x * chud_basis_23.xy + x * y * y * chud_basis_23.zw
        + x * y * chud_basis_45.xy + x * chud_basis_45.zw
        + y * y * chud_basis_67.xy + y * chud_basis_67.zw + chud_basis_8.xy;
    vec2 pixel = chud_screen_scale_and_offset.xz + chud_screen_scale_and_offset.yw * (1.0 + bent);
    gl_Position = vec4(2.0 * pixel.x / chud_screen_size.x - 1.0, 1.0 - 2.0 * pixel.y / chud_screen_size.y, 0.0, 1.0);
    v_uv = a_TEXCOORD0 * chud_texture_transform.xy + chud_texture_transform.zw;
}
";

/// [`Look::Bitmaps`]: the bitmap's own colour, faded by the widget's alpha.
const BITMAPS_PIXEL: &str = "#version 410 core
in vec2 v_uv;
uniform sampler2D u_bitmap;
uniform vec4 chud_scalar_output_EF;
layout(location = 0) out vec4 o_target0;
void main() {
    vec4 color = texture(u_bitmap, v_uv);
    o_target0 = vec4(color.rgb, color.a * chud_scalar_output_EF.w);
}
";

/// # Safety
///
/// `gl` must be current on this thread.
unsafe fn create(gl: &glow::Context, context_id: usize) -> Option<HudGl> {
    // SAFETY: the GL context is current: this function's contract.
    unsafe {
        let vertex_array = gl.create_vertex_array().ok()?;
        let quad = gl.create_buffer().ok()?;
        gl.bind_vertex_array(Some(vertex_array));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(quad));

        gl.enable_vertex_attrib_array(POSITION);
        gl.vertex_attrib_pointer_f32(POSITION, 2, glow::FLOAT, false, 16, 0);
        gl.enable_vertex_attrib_array(TEXCOORD);
        gl.vertex_attrib_pointer_f32(TEXCOORD, 2, glow::FLOAT, false, 16, 8);
        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        Some(HudGl {
            context_id,
            vertex_array,
            mesh: quad,
            programs: HashMap::new(),
            textures: HashMap::new(),
        })
    }
}

impl HudGl {
    /// # Safety
    ///
    /// The context must be current on this thread.
    unsafe fn program(&mut self, gl: &glow::Context, quad: &HudQuad, look: Look) -> Option<&Linked> {
        let (file, vertex, pixel) = match (look, &quad.shader) {
            (Look::Bitmaps, _) => (BITMAPS, BITMAPS_VERTEX, BITMAPS_PIXEL),
            (Look::Game, Some((file, pass))) => (file.as_str(), pass.vertex.as_str(), pass.pixel.as_str()),
            // Halo 2's, drawn as their bitmaps for now.
            (Look::Game, None) => (BITMAPS, BITMAPS_VERTEX, BITMAPS_PIXEL),
        };
        self.programs
            .entry(file.to_owned())
            .or_insert_with(|| {
                let stages = [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, pixel)];
                let attributes = [(POSITION, "a_POSITION0"), (TEXCOORD, "a_TEXCOORD0")];
                // SAFETY: the GL context is current: this method's contract.
                match unsafe { crate::app::model_preview::gl::link::link(gl, &stages, &attributes) } {
                    Ok(program) => Some(Linked::new(program)),
                    Err(error) => {
                        eprintln!("hud preview: {file}: {error}");
                        None
                    }
                }
            })
            .as_ref()
    }

    /// # Safety
    ///
    /// The context must be current on this thread.
    unsafe fn texture(&mut self, gl: &glow::Context, quad: &HudQuad) -> Option<glow::NativeTexture> {
        let image = quad.image.as_ref()?;
        *self.textures.entry(image.key.clone()).or_insert_with(|| {
            let (decoded, texels, mips) = &image.bitmap;
            // SAFETY: the GL context is current: this method's contract.
            unsafe {
                let texture = crate::app::model_preview::gl::texture::upload_image_linear(
                    gl,
                    decoded,
                    *texels,
                    mips.as_deref(),
                    None,
                )?;
                // A sprite's neighbours on the sheet stay out of its edges.
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
                // A long strip drawn squashed (the compass) shrinks far more
                // one way than the other: filtered evenly, it blurs along
                // its length too.
                gl.tex_parameter_f32(glow::TEXTURE_2D, glow::TEXTURE_MAX_ANISOTROPY, 8.0);
                Some(texture)
            }
        })
    }
}

/// # Safety
///
/// The context must be current on this thread.
unsafe fn set_blend(gl: &glow::Context, blend: Blend) {
    // SAFETY: the GL context is current: this function's contract.
    unsafe {
        if blend == Blend::Opaque {
            gl.disable(glow::BLEND);
            return;
        }
        gl.enable(glow::BLEND);
        gl.blend_equation(glow::FUNC_ADD);
        let (source, destination) = match blend {
            Blend::Additive => (glow::ONE, glow::ONE),
            Blend::Multiply => (glow::DST_COLOR, glow::ZERO),
            Blend::DoubleMultiply => (glow::DST_COLOR, glow::SRC_COLOR),
            Blend::PremultipliedAlpha => (glow::ONE, glow::ONE_MINUS_SRC_ALPHA),
            Blend::Alpha | Blend::Opaque => (glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA),
        };
        gl.blend_func_separate(source, destination, glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
    }
}

/// Paints `scene` over the callback's whole viewport.
pub(crate) fn paint_hud(info: &egui::PaintCallbackInfo, painter: &eframe::egui_glow::Painter, scene: &HudScene) {
    let gl = painter.gl();
    let context_id = Arc::as_ptr(gl) as usize;
    // The whole screen in pixels, past the window's edges when zoomed in
    // (egui's own viewport stops at them, which would squash it); the
    // scissor keeps the drawing to the preview.
    let pixels = info.pixels_per_point;
    let whole = info.viewport;
    let (left, top) = ((whole.min.x * pixels).round() as i32, (whole.min.y * pixels).round() as i32);
    let (width, height) = ((whole.width() * pixels).round() as i32, (whole.height() * pixels).round() as i32);
    let from_bottom = info.screen_size_px[1] as i32 - top - height;
    let clip = info.clip_rect_in_pixels();
    let screen = [width as f32, height as f32];
    if screen[0] <= 0.0 || screen[1] <= 0.0 {
        return;
    }
    let [area_left, area_top, area_width, area_height] = safe_area(screen, &scene.curvature);
    let bent = curvature_basis(&scene.curvature.points);
    let flat = curvature_basis(&super::read::Curvature::flat().points);
    // Halo 3's shaders bend by its sphere; flat, by one narrow enough that
    // it bends under a fifth of a pixel at the screen's edges. Not much
    // narrower: the shaders turn between its corners by `acos` of their dot
    // product about their cross product, and corners a thousandth of a
    // radian apart left both to rounding, turning sprites askew.
    let sphere = scene.curvature.sphere;
    let flat_sphere = super::read::Sphere::of(FLAT_SPHERE_FOV, 1.0, 0.0, [1.0, 1.0]);
    HUD_GL.with(|cell| {
        let mut cached = cell.borrow_mut();
        if cached.as_ref().is_none_or(|cached| cached.context_id != context_id) {
            // SAFETY: egui runs paint callbacks with its context current.
            *cached = unsafe { create(gl, context_id) };
        }
        let Some(hud) = cached.as_mut() else {
            return;
        };
        // SAFETY: egui runs paint callbacks with its context current.
        unsafe {
            gl.viewport(left, from_bottom, width, height);
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(clip.left_px, clip.from_bottom_px, clip.width_px, clip.height_px);
            let [red, green, blue] = scene.background;
            gl.clear_color(red, green, blue, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.bind_vertex_array(Some(hud.vertex_array));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(hud.mesh));
            let mut bytes = Vec::new();
            for quad in &scene.quads {
                let mesh = quad_mesh(&quad.transform, scene.curvature.virtual_size, quad.flat, quad.extend);
                if mesh.is_empty() {
                    continue;
                }
                let texture = hud.texture(gl, quad);
                let Some(linked) = hud.program(gl, quad, scene.look) else {
                    continue;
                };
                gl.use_program(Some(linked.program));
                let set = |name: &str, value: [f32; 4]| {
                    if let Some(location) = linked.location(gl, name) {
                        gl.uniform_4_f32_slice(Some(&location), &value);
                    }
                };
                set("chud_screen_size", [screen[0], screen[1], scene.curvature.virtual_size[0], scene.curvature.virtual_size[1]]);
                set(
                    "chud_screen_scale_and_offset",
                    [area_left, area_width * 0.5, area_top, area_height * 0.5],
                );
                set("chud_screenshot_info", [1.0, 1.0, 0.0, 0.0]);
                let basis = if quad.flat { &flat } else { &bent };
                for (name, pair) in [("chud_basis_01", 0), ("chud_basis_23", 2), ("chud_basis_45", 4), ("chud_basis_67", 6)] {
                    set(name, [basis[pair][0], basis[pair][1], basis[pair + 1][0], basis[pair + 1][1]]);
                }
                set("chud_basis_8", [basis[8][0], basis[8][1], 0.0, 0.0]);
                if let Some(sphere) = sphere {
                    let sphere = if quad.flat { &flat_sphere } else { &sphere };
                    // The shaders count the virtual screen up from the bottom
                    // (`1 - y / height`) and the preview down from the top,
                    // so their top corners are given the bottom ones.
                    let [top_left, top_right, bottom_right, bottom_left] = sphere.basis;
                    let turned_over = [bottom_left, bottom_right, top_right, top_left];
                    for (name, [x, y, z]) in ["chud_basis_0", "chud_basis_1", "chud_basis_2", "chud_basis_3"].iter().zip(turned_over) {
                        set(name, [x, y, z, 0.0]);
                    }
                    set("chud_project_scale_and_offset", sphere.project);
                }
                set("chud_widget_offset", [0.0; 4]);
                set("chud_widget_mirror", [1.0, 1.0, 1.0, 1.0]);
                let transform = quad.transform;
                set("chud_widget_transform1", [transform.x[0], transform.x[1], 0.0, transform.x[2]]);
                set("chud_widget_transform2", [transform.y[0], transform.y[1], 0.0, transform.y[2]]);
                set("chud_widget_transform3", [0.0, 0.0, 1.0, 0.0]);
                set(
                    "chud_texture_transform",
                    quad.image.as_ref().map_or([1.0, 1.0, 0.0, 0.0], |image| image.uv),
                );
                for (letter, color) in ["A", "B", "C", "D", "E", "F"].iter().zip(quad.colors) {
                    set(&format!("chud_color_output_{letter}"), color);
                }
                let scalars = quad.scalars;
                set("chud_scalar_output_ABCD", [scalars[0], scalars[1], scalars[2], scalars[3]]);
                // `w`: the widget's alpha, its animation's fade.
                set("chud_scalar_output_EF", [scalars[4], scalars[5], 0.0, quad.alpha]);
                set("g_exposure", [1.0; 4]);
                for (register, value) in &quad.constants {
                    set(&format!("c{register}"), *value);
                }
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, texture);
                // The widget's one bitmap, on every sampler the shader has.
                let bind = |name: &str| {
                    if let Some(location) = linked.location(gl, name) {
                        gl.uniform_1_i32(Some(&location), 0);
                    }
                };
                match quad.shader.as_ref().filter(|_| scene.look == Look::Game) {
                    Some((_, pass)) => pass.textures.iter().for_each(|(name, _)| bind(name)),
                    None => bind("u_bitmap"),
                }
                // A sliding window repeats across its bitmap (the compass
                // past north); others stay off their neighbours.
                let wrap = if quad.wraps { glow::REPEAT } else { glow::CLAMP_TO_EDGE };
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, wrap as i32);
                set_blend(gl, quad.blend);
                // Each point's position, then its texture coordinate: held
                // to the sprite's edge where an extended border stretches.
                bytes.clear();
                bytes.extend(
                    mesh.iter()
                        .flat_map(|&[u, v]| [u, v, u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)])
                        .flat_map(f32::to_ne_bytes),
                );
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STREAM_DRAW);
                gl.draw_arrays(glow::TRIANGLES, 0, i32::try_from(mesh.len()).unwrap_or(i32::MAX));
            }
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.bind_vertex_array(None);
            gl.use_program(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    });
}
