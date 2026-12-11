//! The DX9 self shadow: the shadow map, its light matrix and the shadow pass, which
//! Halo 2 draws and Halo 3 and ODST borrow.

use crate::app::model_preview::dx9::draw::Dx9Batches;
use crate::app::model_preview::common::math::cross;
use crate::app::model_preview::dx9::passes::{DEFAULT_LIGHTS, Dx9Layer, light_direction};
use crate::app::model_preview::gl::pass_state::PassState;
use crate::app::model_preview::gl::scope::PostScope;
use crate::app::model_preview::gl::target::{Made, Sampling, Texels};
use crate::app::model_preview::{
    frame::ModelGpuFrame, renderer::RenderCore, data::RenderModelPreview,
};
use super::binds::Dx9Binds;
use eframe::glow::{self, HasContext as _};

pub(in crate::app::model_preview) const SHADOW_MAP_SIZE: i32 = 2048;

/// Past the units a pass's own samplers take.
pub(in crate::app::model_preview) const SHADOW_MAP_UNIT: u32 = 8;

/// How a game draws the self shadow through these passes: Halo 2's own, or
/// Halo 3's and ODST's (`h3::shadow::h3_shadow_style`).
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct ShadowStyle {
    /// The square of the map the caster draws into.
    pub(in crate::app::model_preview) map_size: i32,
    /// The caster's polygon offset, slope then depth units; none draws it
    /// without.
    pub(in crate::app::model_preview) bias: Option<(f32, f32)>,
    /// Whether the model in view then marks the stencil against the map, as
    /// Halo 2 does. Without it the caller applies the map itself.
    pub(in crate::app::model_preview) stencil_mask: bool,
    /// The direction the shadow falls from, and the apply's strength.
    pub(in crate::app::model_preview) toward: [f32; 3],
    pub(in crate::app::model_preview) alpha: f32,
    /// The normals the apply reads, for a gen3 shadow: its own pipeline's,
    /// never another's.
    pub(in crate::app::model_preview) normal: Option<ShadowNormalTarget>,
}

impl ShadowStyle {
    /// The dx9 passes': the whole map, unbiased, masked in the stencil,
    /// from the key light.
    pub(in crate::app::model_preview) fn dx9(frame: &ModelGpuFrame) -> Self {
        let toward = if frame.default_lights {
            light_direction(&DEFAULT_LIGHTS[0])
        } else {
            frame.dx9_object_light()
        };
        Self {
            map_size: SHADOW_MAP_SIZE,
            bias: None,
            stencil_mask: true,
            toward,
            alpha: 1.0,
            normal: None,
        }
    }
}

/// The normals a gen3 albedo pass laid down, which a shadow apply reads, with
/// the unit to bind them on and the map size the apply samples by.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct ShadowNormalTarget {
    pub(in crate::app::model_preview) texture: glow::NativeTexture,
    pub(in crate::app::model_preview) unit: u32,
    pub(in crate::app::model_preview) map_size: i32,
}

/// A depth texture and the framebuffer to fill it through.
pub(in crate::app::model_preview) unsafe fn make_shadow_map(
    gl: &glow::Context,
) -> Option<(glow::NativeFramebuffer, glow::NativeTexture)> {
    unsafe {
        let draw = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
        let read = gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
        let mut made = Made::current(crate::app::model_preview::gl::current::CurrentGl::assume_current(gl));
        let size = [SHADOW_MAP_SIZE; 2];
        let map = made.depth(
            size,
            Texels::DEPTH24,
            Sampling::NEAREST_CLAMPED,
            glow::DEPTH_ATTACHMENT,
        );
        let complete = map
            .as_ref()
            .is_some_and(|map| made.complete(&[map.framebuffer]));
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, draw);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, read);
        let map = map.filter(|_| complete)?;
        made.keep();
        Some((map.framebuffer, map.texture))
    }
}

/// The view from the light, an orthographic box around the whole model.
pub(in crate::app::model_preview) fn shadow_matrix(
    preview: &RenderModelPreview,
    toward: [f32; 3],
) -> [f32; 16] {
    let center = crate::app::model_preview::common::camera::preview_center(preview);
    let radius = (0..3)
        .map(|axis| (preview.bounds_max[axis] - preview.bounds_min[axis]).powi(2))
        .sum::<f32>()
        .sqrt()
        .max(1e-4)
        * 0.55;
    let unit = |v: [f32; 3]| {
        let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
        [v[0] / length, v[1] / length, v[2] / length]
    };
    let forward = toward.map(|value| -value);
    let right = unit(cross(forward, [0.0, 0.0, 1.0]));
    let up = cross(right, forward);
    let dot = |a: [f32; 3]| a[0] * center[0] + a[1] * center[1] + a[2] * center[2];
    let row = |axis: [f32; 3]| {
        [
            axis[0] / radius,
            axis[1] / radius,
            axis[2] / radius,
            -dot(axis) / radius,
        ]
    };
    let [x, y, z] = [row(right), row(up), row(forward)];
    [
        x[0], y[0], z[0], 0.0, x[1], y[1], z[1], 0.0, x[2], y[2], z[2], 0.0, x[3], y[3], z[3], 1.0,
    ]
}

/// The caster's `matrix` ([`shadow_matrix`]) with `bias`'s constant (depth
/// units of a 24 bit map) added to its window depth, as a flat
/// `set_shadow_generate_mode` bias: 0.003 of window depth on the game's
/// `D24_UNORM_S8_UINT` `_surface_shadow_1` (Ares `rasterizer_states.cpp`
/// 2381, `rasterizer_render_targets.cpp` 127). A polygon offset's units are
/// not flat on a float map, where one unit is `2^(e - 23)` of the
/// primitive's largest depth exponent `e`. Apple's OpenGL on Metal behaves
/// as if it backs `DEPTH_COMPONENT24` with a float map: there
/// `glPolygonOffset`'s units biased light-facing receivers (window depth
/// below 0.5) by half or less of the game's, and GL drew acne the game does
/// not (switch-failures-3: the wgpu self shadow with its constant scaled by
/// that exponent rule matched GL at 99.91% (Warthog) and 99.98% (Master
/// Chief), against 94.85% flat; where the pictures differed GL was the
/// darker at 5330 pixels, wgpu at 9). The matrix is orthographic (w = 1), so
/// clip z plus `2b` is window depth plus `b` under GL's −1..1 clip depth.
/// Geometry within `b` of the far plane is clipped rather than clamped,
/// where it can shadow nothing past it. No bias leaves the matrix as it is
/// (Halo 2's caster).
pub(in crate::app::model_preview) fn caster_shadow_matrix(
    mut matrix: [f32; 16],
    bias: Option<(f32, f32)>,
) -> [f32; 16] {
    if let Some((_, units)) = bias {
        matrix[14] += 2.0 * units / crate::app::model_preview::common::camera::DEPTH_UNITS;
    }
    matrix
}

impl RenderCore {
    /// Mark in the stencil what the key light cannot reach: the shadow map
    /// from the light's side, then the model in view against it.
    pub(in crate::app::model_preview) unsafe fn draw_dx9_shadow(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        slot: usize,
        order: &[usize],
        style: ShadowStyle,
        own: &dyn Dx9Binds,
    ) -> bool {
        unsafe {
            let Some(&mut (framebuffer, _)) = self.dx9.shadow_map.get_or_try(|| make_shadow_map(gl)) else {
                return false;
            };
            // The passes bind the light from it, here and in a later apply.
            self.dx9.shadow = Some(style);
            let size = style.map_size;
            let state = PostScope::capture(crate::app::model_preview::gl::current::CurrentGl::assume_current(gl));
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            PassState::new()
                .disable(glow::SCISSOR_TEST)
                .depth_mask(true)
                .apply(gl);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.viewport(0, 0, size, size);
            // The slope only: the constant rides the caster's matrix
            // (`caster_shadow_matrix`).
            if let Some((slope, _)) = style.bias {
                PassState::new()
                    .enable(glow::POLYGON_OFFSET_FILL)
                    .polygon_offset(slope, 0.0)
                    .apply(gl);
            }
            self.draw_dx9_layer(gl, Dx9Batches { frame, slot, order }, Dx9Layer::ShadowCaster, None, own);
            PassState::new()
                .disable(glow::POLYGON_OFFSET_FILL)
                .apply(gl);
            state.restore(crate::app::model_preview::gl::current::CurrentGl::assume_current(gl));
            if !style.stencil_mask {
                return true;
            }
            gl.clear_stencil(0);
            gl.clear(glow::STENCIL_BUFFER_BIT);
            gl.enable(glow::STENCIL_TEST);
            gl.stencil_func(glow::ALWAYS, 1, 0xFF);
            gl.stencil_op(glow::KEEP, glow::KEEP, glow::REPLACE);
            self.draw_dx9_layer(gl, Dx9Batches { frame, slot, order }, Dx9Layer::ShadowMask, None, own);
            gl.disable(glow::STENCIL_TEST);
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::caster_shadow_matrix;
    use crate::app::model_preview::common::camera::DEPTH_UNITS;
    use crate::app::model_preview::h3::shadow::H3_SHADOW_DEPTH_BIAS;

    /// Window depth under GL's −1..1 clip depth of `point` through the
    /// column-major `matrix`.
    fn window_depth(matrix: &[f32; 16], point: [f32; 3]) -> f32 {
        let clip = |row: usize| matrix[row] * point[0] + matrix[4 + row] * point[1] + matrix[8 + row] * point[2] + matrix[12 + row];
        (clip(2) / clip(3) + 1.0) * 0.5
    }

    /// The caster's constant bias is a flat 0.003 of window depth wherever
    /// the point lies (a 24 bit map's `set_shadow_generate_mode` bias), on
    /// the caster's matrix alone. The control: no bias (Halo 2's) leaves
    /// the matrix as it is.
    #[test]
    fn the_casters_constant_bias_is_flat_window_depth() {
        let matrix: [f32; 16] = [0.5, 0.1, 0.3, 0.0, -0.2, 0.4, 0.6, 0.0, 0.1, -0.3, 0.2, 0.0, 0.05, -0.1, 0.15, 1.0];
        let bias = Some((1.414, H3_SHADOW_DEPTH_BIAS * DEPTH_UNITS));
        let biased = caster_shadow_matrix(matrix, bias);
        for point in [[0.0, 0.0, 0.0], [1.0, -0.5, 0.25], [-0.7, 0.9, -1.0]] {
            let moved = window_depth(&biased, point) - window_depth(&matrix, point);
            assert!((moved - H3_SHADOW_DEPTH_BIAS).abs() < 1e-6, "{point:?}: {moved}");
        }
        assert_eq!(caster_shadow_matrix(matrix, None), matrix, "the control: no bias");
    }
}
