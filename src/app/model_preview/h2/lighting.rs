//! Halo 2's own lights over its passes: `render_lights`' sphere lights and
//! its gel lights, each drawn over the layers it lights.

use crate::app::model_preview::dx9::draw::Dx9Batches;
use eframe::glow::{self, HasContext as _};

use crate::app::model_preview::common::features::paths;
use crate::app::model_preview::dx9::passes::{
    Dx9Compare, Dx9DrawPass, Dx9Layer, Dx9Light, PASS_GLSL_VERSION, shadow_pass,
};
use crate::app::model_preview::dx9::stage::Dx9VertexStage;
use crate::app::model_preview::gl::glsl::fill;
use crate::app::model_preview::{frame::ModelGpuFrame, renderer::RenderCore};
use super::prt::H2Binds;

/// Draw the object's sphere lights over `order`, each over its diffuse and
/// specular layers.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn draw_h2_point_lights(
    core: &mut RenderCore,
    gl: &glow::Context,
    frame: &ModelGpuFrame,
    slot: usize,
    order: &[usize],
) {
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe {
        // `render_lights`: real lights draw whichever rig stands behind them.
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        for (index, point) in frame.preview.h2.point_lights.iter().enumerate() {
            if !frame.shown.is(paths::H2_POINT_LIGHTS, index) {
                continue;
            }
            let values = frame.function_values_of_object(point.object);
            let onsets = &mut core.slots[slot].simulations.effect_onsets;
            let onset = onsets.of(point.object, point.scale_name(), values, frame.time);
            let Some(light) = point.lit(values, bones, frame.time, onset) else {
                continue;
            };
            let (light, draws) = super::lights::overbrighten(&light);
            let specular = Dx9Light {
                color: light.specular,
                ..light
            };
            for _ in 0..draws {
                for (layer, light) in [
                    (point.diffuse_layer(), &light),
                    (Dx9Layer::LightSpecular, &specular),
                ] {
                    core.draw_dx9_layer(gl, Dx9Batches { frame, slot, order }, layer, Some(light), &H2Binds);
                }
            }
        }
    }
}

/// Draw the object's gel lights over `order`, with their `gels` maps, by
/// `h2.gel_lights`: a specular one masks first, and the mask is cleared after.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn draw_h2_gel_lights(
    core: &mut RenderCore,
    gl: &glow::Context,
    frame: &ModelGpuFrame,
    slot: usize,
    order: &[usize],
    gels: &[Option<glow::NativeTexture>],
) {
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe {
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let mut masked = false;
        for (index, gel) in frame.preview.h2.gel_lights.iter().enumerate() {
            if !frame.shown.is(paths::H2_GEL_LIGHTS, index) {
                continue;
            }
            let values = frame.function_values_of_object(gel.object);
            let onsets = &mut core.slots[slot].simulations.effect_onsets;
            let onset = onsets.of(gel.object, gel.scale_name(), values, frame.time);
            let Some((light, rows)) = gel.lit(values, bones, frame.time, onset) else {
                continue;
            };
            let specular = super::lights::has_specular(&light);
            let (light, draws) = super::lights::overbrighten(&light);
            core.dx9.gel_now = Some((gels.get(index).copied().flatten(), rows.rows));
            if specular {
                core.draw_dx9_layer(
                    gl,
                    Dx9Batches { frame, slot, order },
                    Dx9Layer::GelMask,
                    Some(&light),
                    &H2Binds,
                );
                masked = true;
            }
            let layer = if specular {
                Dx9Layer::LightFrustum
            } else {
                Dx9Layer::LightGel
            };
            for _ in 0..draws {
                core.draw_dx9_layer(gl, Dx9Batches { frame, slot, order }, layer, Some(&light), &H2Binds);
            }
            core.dx9.gel_now = None;
        }
        if masked {
            gl.color_mask(false, false, false, true);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.color_mask(true, true, true, true);
        }
    }
}

/// The gel mask a frustum light with a gel draws first: the gel's alpha into
/// the target's, where the lit pass is.
pub(in crate::app::model_preview) fn gel_mask_pass() -> (Dx9Layer, Dx9DrawPass) {
    (
        Dx9Layer::GelMask,
        Dx9DrawPass {
            channels: [false, false, false, true],
            ..shadow_pass(
                Dx9VertexStage::LightGel,
                fill(
                    include_str!("shaders/gel_mask.frag"),
                    &[("version", &PASS_GLSL_VERSION)],
                ),
                Dx9Compare::Equal,
                false,
            )
        },
    )
}
