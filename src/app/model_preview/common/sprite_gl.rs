//! The sprite and flare program every game's sprite pass draws through: its
//! GLSL, how it links, and the quads and occlusion it draws flares with.

use eframe::glow::{self, HasContext as _};

use super::super::gl::buffer::slice_bytes;
use super::super::gl::glsl::{VIEW_DEPTH, fill};
use super::super::{ModelGpuCamera, clip_position, link_pass_program};
use crate::app::model_preview::common;

/// The vertex stream of Halo CE's lens flares: clip position, then texcoord.
pub(in crate::app::model_preview) const SPRITE_STRIDE: i32 = 6 * 4;

pub(in crate::app::model_preview) const SPRITE_VERTEX: &str = include_str!("shaders/flare.vert");

pub(in crate::app::model_preview) fn sprite_fragment() -> String {
    fill(
        include_str!("shaders/flare.frag"),
        &[("view_depth", &VIEW_DEPTH)],
    )
}

/// What every game's camera-facing quads draw with (flares, antennas, effect
/// sprites), made on first use.
pub(in crate::app::model_preview) struct SpriteGl {
    pub(in crate::app::model_preview) program: glow::NativeProgram,
    pub(in crate::app::model_preview) vertex_array: glow::NativeVertexArray,
    pub(in crate::app::model_preview) buffer: glow::NativeBuffer,
    pub(in crate::app::model_preview) color: Option<glow::NativeUniformLocation>,
    pub(in crate::app::model_preview) highlight: Option<glow::NativeUniformLocation>,
    pub(in crate::app::model_preview) tint: Option<glow::NativeUniformLocation>,
    pub(in crate::app::model_preview) map: Option<glow::NativeUniformLocation>,
    /// Reach's light volumes': the `circular` albedo and the depth fade.
    pub(in crate::app::model_preview) circular: Option<glow::NativeUniformLocation>,
    pub(in crate::app::model_preview) fade: Option<glow::NativeUniformLocation>,
    pub(in crate::app::model_preview) depth: Option<glow::NativeUniformLocation>,
    pub(in crate::app::model_preview) scene_depth: Option<glow::NativeUniformLocation>,
    /// A patch's samples past the depth buffer, and in all.
    pub(in crate::app::model_preview) queries: [glow::NativeQuery; 2],
}

/// A sprite's four corners, all at the depth of its center.
pub(in crate::app::model_preview) fn sprite_quad(
    camera: &ModelGpuCamera,
    view: &common::view::ViewFrame,
    sprite: &crate::app::model_preview::common::flares::FlareSprite,
) -> [[f32; 6]; 4] {
    let (sine, cosine) = sprite.rotation.sin_cos();
    let center = sprite.center;
    let depth = clip_position(camera, center);
    [
        [0.0, 0.0, -1.0, -1.0],
        [1.0, 0.0, 1.0, -1.0],
        [0.0, 1.0, -1.0, 1.0],
        [1.0, 1.0, 1.0, 1.0],
    ]
    .map(|[u, v, x, y]| {
        let across = x * sprite.extent[0];
        let upward = y * sprite.extent[1];
        let (right, up) = (
            across * cosine - upward * sine,
            across * sine + upward * cosine,
        );
        let corner = std::array::from_fn(|axis| {
            center[axis] + view.right[axis] * right + view.up[axis] * up
        });
        let clip = clip_position(camera, corner);
        let scale = corner_scale(depth[3], clip[3]);
        [
            clip[0] * scale,
            clip[1] * scale,
            depth[2],
            depth[3],
            u,
            1.0 - v,
        ]
    })
}

/// What brings a corner at clip `w` of `corner_w` to the center's `w`. A
/// sprite wider than its distance from the eye puts a corner at or behind
/// the eye plane, where dividing by its `w` would give an infinite or
/// mirrored corner; it is held at the near limit the camera keeps instead.
fn corner_scale(center_w: f32, corner_w: f32) -> f32 {
    center_w / corner_w.max(super::camera::PERSPECTIVE_NEAR_FRACTION)
}

/// How much of `patch` the model leaves showing, if any of it is on screen.
pub(in crate::app::model_preview) unsafe fn sprite_occlusion(
    gl: &glow::Context,
    flares: &SpriteGl,
    camera: &ModelGpuCamera,
    view: &common::view::ViewFrame,
    patch: &crate::app::model_preview::common::flares::FlareSprite,
) -> Option<f32> {
    unsafe {
        let vertices = sprite_quad(camera, view, patch);
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            slice_bytes(&vertices),
            glow::STREAM_DRAW,
        );
        gl.enable(glow::DEPTH_TEST);
        gl.color_mask(false, false, false, false);
        let mut samples = [0.0; 2];
        for (sample, (query, compare)) in samples.iter_mut().zip([
            (flares.queries[0], glow::LEQUAL),
            (flares.queries[1], glow::ALWAYS),
        ]) {
            gl.depth_func(compare);
            gl.begin_query(glow::SAMPLES_PASSED, query);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.end_query(glow::SAMPLES_PASSED);
            *sample = super::super::gl::query::samples_passed(gl, query) as f32;
        }
        gl.disable(glow::DEPTH_TEST);
        gl.color_mask(true, true, true, false);
        (samples[1] > 0.0).then(|| samples[0] / samples[1])
    }
}

pub(in crate::app::model_preview) unsafe fn draw_flare_sprites(
    gl: &glow::Context,
    flares: &SpriteGl,
    camera: &ModelGpuCamera,
    view: &common::view::ViewFrame,
    sprites: &[crate::app::model_preview::common::flares::FlareSprite],
    textures: &[Option<glow::NativeTexture>],
) {
    unsafe {
        for sprite in sprites {
            let Some(texture) = textures.get(sprite.image).copied().flatten() else {
                continue;
            };
            let vertices = sprite_quad(camera, view, sprite);
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                slice_bytes(&vertices),
                glow::STREAM_DRAW,
            );
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            let [red, green, blue] = sprite.color;
            gl.uniform_4_f32(flares.color.as_ref(), red, green, blue, sprite.alpha);
            gl.uniform_1_f32(flares.highlight.as_ref(), sprite.highlight.unwrap_or(-1.0));
            let [modulation, power] = sprite.tint.unwrap_or([0.0; 2]);
            gl.uniform_2_f32(flares.tint.as_ref(), modulation, power);
            if sprite.depth_tested {
                gl.enable(glow::DEPTH_TEST);
                gl.depth_func(glow::LEQUAL);
            }
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.disable(glow::DEPTH_TEST);
        }
    }
}

pub(in crate::app::model_preview) unsafe fn link_sprite_gl(
    gl: &glow::Context,
    main: glow::NativeProgram,
) -> Option<SpriteGl> {
    unsafe {
        let program = link_pass_program(gl, main, SPRITE_VERTEX, &sprite_fragment())
            .map_err(|error| eprintln!("model preview: {error}"))
            .ok()?;
        // Each step that fails deletes what the earlier ones made, so a
        // failed link leaves nothing behind.
        let Ok(vertex_array) = gl.create_vertex_array() else {
            gl.delete_program(program);
            return None;
        };
        let Ok(buffer) = gl.create_buffer() else {
            gl.delete_vertex_array(vertex_array);
            gl.delete_program(program);
            return None;
        };
        let queries = match (gl.create_query(), gl.create_query()) {
            (Ok(first), Ok(second)) => [first, second],
            (first, second) => {
                for query in [first, second].into_iter().flatten() {
                    gl.delete_query(query);
                }
                gl.delete_buffer(buffer);
                gl.delete_vertex_array(vertex_array);
                gl.delete_program(program);
                return None;
            }
        };
        gl.bind_vertex_array(Some(vertex_array));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 4, glow::FLOAT, false, SPRITE_STRIDE, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, SPRITE_STRIDE, 16);
        Some(SpriteGl {
            program,
            vertex_array,
            buffer,
            color: gl.get_uniform_location(program, "u_color"),
            highlight: gl.get_uniform_location(program, "u_highlight"),
            tint: gl.get_uniform_location(program, "u_tint"),
            map: gl.get_uniform_location(program, "u_map"),
            circular: gl.get_uniform_location(program, "u_circular"),
            fade: gl.get_uniform_location(program, "u_fade"),
            depth: gl.get_uniform_location(program, "u_depth"),
            scene_depth: gl.get_uniform_location(program, "u_scene_depth"),
            queries,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_corner_at_or_behind_the_eye_is_held_finite_and_unmirrored() {
        assert_eq!(corner_scale(2.0, 1.0), 2.0);
        assert!(corner_scale(1.0, 0.0).is_finite());
        assert!(corner_scale(1.0, -0.5) > 0.0, "a corner behind the eye is not mirrored");
        assert_eq!(corner_scale(1.0, -0.5), corner_scale(1.0, 0.0));
    }
    use crate::app::model_preview::gl::glslang::assert_compiles_under_glslang;

    /// The flare program, which Reach's light volumes' disc and depth fade
    /// share, as the particle program is checked.
    #[test]
    fn the_flare_program_compiles_under_glslang() {
        assert_compiles_under_glslang(
            "flare",
            &[("vert", SPRITE_VERTEX), ("frag", &sprite_fragment())],
        );
    }
}
