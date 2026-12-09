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
use super::scene::{Blend, HudQuad, HudScene, Look};
use crate::app::model_preview::gl::program::Linked;

/// What the HUD keeps on the GPU between frames, for one GL context.
struct HudGl {
    context_id: usize,
    vertex_array: glow::NativeVertexArray,
    /// One unit quad: position and texture coordinate both 0 to 1.
    _quad: glow::NativeBuffer,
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
out vec2 v_uv;
void main() {
    vec4 local = vec4(a_POSITION0, 0.0, 1.0);
    vec2 share = vec2(dot(local, chud_widget_transform1), dot(local, chud_widget_transform2)) / chud_screen_size.zw;
    vec2 pixel = chud_screen_scale_and_offset.xz + 2.0 * chud_screen_scale_and_offset.yw * share;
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
        let corners: [f32; 16] = [0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        let bytes: Vec<u8> = corners.iter().flat_map(|value| value.to_ne_bytes()).collect();
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
        gl.enable_vertex_attrib_array(POSITION);
        gl.vertex_attrib_pointer_f32(POSITION, 2, glow::FLOAT, false, 16, 0);
        gl.enable_vertex_attrib_array(TEXCOORD);
        gl.vertex_attrib_pointer_f32(TEXCOORD, 2, glow::FLOAT, false, 16, 8);
        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        Some(HudGl {
            context_id,
            vertex_array,
            _quad: quad,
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
            (Look::Game, None) => return None,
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
    let viewport = info.viewport_in_pixels();
    let clip = info.clip_rect_in_pixels();
    let screen = [viewport.width_px as f32, viewport.height_px as f32];
    if screen[0] <= 0.0 || screen[1] <= 0.0 {
        return;
    }
    let [area_left, area_top, area_width, area_height] = safe_area(screen, &scene.curvature);
    let bent = curvature_basis(&scene.curvature.points);
    let flat = curvature_basis(&super::read::Curvature::flat().points);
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
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(clip.left_px, clip.from_bottom_px, clip.width_px, clip.height_px);
            let [red, green, blue] = scene.background;
            gl.clear_color(red, green, blue, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.bind_vertex_array(Some(hud.vertex_array));
            for quad in &scene.quads {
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
                set_blend(gl, quad.blend);
                gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            }
            gl.bind_vertex_array(None);
            gl.use_program(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    });
}
