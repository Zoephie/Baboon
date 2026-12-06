//! The sprite and flare program every game's sprite pass draws through: its
//! GLSL, how it links, and the quads and occlusion it draws flares with.

use eframe::glow::{self, HasContext as _};

use crate::app::model_preview::gl::buffer::{FloatStream, slice_bytes, stream_objects};
use crate::app::model_preview::gl::glsl::{VIEW_DEPTH, fill};
use crate::app::model_preview::{
    common::camera::{ModelGpuCamera, clip_position}, renderer::link_pass_program,
};
use crate::app::model_preview::common;

/// The vertex stream of Halo CE's lens flares: clip position, then texcoord.
const SPRITE_ATTRIBUTES: [i32; 2] = [4, 2];

/// [`SPRITE_ATTRIBUTES`] with a colour at each corner after them.
const COLORED_SPRITE_ATTRIBUTES: [i32; 3] = [4, 2, 4];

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
    /// The same buffer laid out with a colour at each corner
    /// ([`COLORED_SPRITE_ATTRIBUTES`]), for quads whose colour runs across
    /// them; none if the driver would not make it.
    pub(in crate::app::model_preview) colored_vertex_array: Option<glow::NativeVertexArray>,
    /// `u_vertex_color`: whether the quad's corners carry their colours.
    pub(in crate::app::model_preview) vertex_color: Option<glow::NativeUniformLocation>,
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

/// `patch` drawn into the depth buffer under `queries`, the samples past the
/// depth and then all of them, each query handed to `ended` once it ends.
///
/// # Safety
///
/// The context must be current on this thread, and the GL names used made in it.
unsafe fn draw_occlusion_patch(
    gl: &glow::Context,
    camera: &ModelGpuCamera,
    view: &common::view::ViewFrame,
    patch: &crate::app::model_preview::common::flares::FlareSprite,
    queries: [glow::NativeQuery; 2],
    mut ended: impl FnMut(usize, glow::NativeQuery),
) {
    unsafe {
        let vertices = sprite_quad(camera, view, patch);
        gl.buffer_data_u8_slice(
            glow::ARRAY_BUFFER,
            slice_bytes(&vertices),
            glow::STREAM_DRAW,
        );
        gl.enable(glow::DEPTH_TEST);
        gl.color_mask(false, false, false, false);
        for (index, (query, compare)) in queries
            .into_iter()
            .zip([glow::LEQUAL, glow::ALWAYS])
            .enumerate()
        {
            gl.depth_func(compare);
            gl.begin_query(glow::SAMPLES_PASSED, query);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.end_query(glow::SAMPLES_PASSED);
            ended(index, query);
        }
        gl.disable(glow::DEPTH_TEST);
        gl.color_mask(true, true, true, false);
    }
}

/// How much of `patch` the model leaves showing, if any of it is on screen,
/// each count waited for as its query ends: Halo CE's and Halo 2's flares.
///
/// # Safety
///
/// The context must be current on this thread, and the GL names used made in it.
pub(in crate::app::model_preview) unsafe fn sprite_occlusion(
    gl: &glow::Context,
    flares: &SpriteGl,
    camera: &ModelGpuCamera,
    view: &common::view::ViewFrame,
    patch: &crate::app::model_preview::common::flares::FlareSprite,
) -> Option<f32> {
    let mut samples = [0.0; 2];
    unsafe {
        draw_occlusion_patch(gl, camera, view, patch, flares.queries, |index, query| {
            samples[index] = crate::app::model_preview::gl::query::samples_passed(gl, query) as f32;
        });
    }
    (samples[1] > 0.0).then(|| samples[0] / samples[1])
}

/// [`sprite_occlusion`] read as Halo 3, ODST and Reach read it, a frame or
/// more late (see `gl::occlusion`): flare `key`'s patch drawn under its own
/// queries unless they are still out, and the share its last result showed;
/// 0 before the first, none when that result saw none of the patch.
///
/// # Safety
///
/// The context must be current on this thread, the GL names used made in it,
/// and no buffer bound to `GL_QUERY_BUFFER`.
pub(in crate::app::model_preview) unsafe fn sprite_occlusion_late(
    gl: &glow::Context,
    queries: &mut crate::app::model_preview::gl::occlusion::OcclusionQueries<glow::NativeQuery>,
    key: usize,
    camera: &ModelGpuCamera,
    view: &common::view::ViewFrame,
    patch: &crate::app::model_preview::common::flares::FlareSprite,
) -> Option<f32> {
    unsafe {
        let mut backend = crate::app::model_preview::gl::occlusion::GlQueries::new(gl);
        let counts = queries.sample(&mut backend, key, 2, |made| {
            draw_occlusion_patch(gl, camera, view, patch, [made[0], made[1]], |_, _| {});
        });
        match counts {
            None => Some(0.0),
            Some(&[passed, total]) => (total > 0).then(|| passed as f32 / total as f32),
            Some(_) => None,
        }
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
        let (vertex_array, buffer) = stream_objects(gl, program)?;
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
        FloatStream::lay_out(gl, vertex_array, buffer, &SPRITE_ATTRIBUTES);
        let colored_vertex_array = gl.create_vertex_array().ok();
        if let Some(colored) = colored_vertex_array {
            FloatStream::lay_out(gl, colored, buffer, &COLORED_SPRITE_ATTRIBUTES);
        }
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
            colored_vertex_array,
            vertex_color: gl.get_uniform_location(program, "u_vertex_color"),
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
