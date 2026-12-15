//! What hangs on a Reach object attached to another.

use blam_sim::objects::cloth::ClothGame;
use crate::app::model_preview::gen3::attached::{
    cloth_alone, read_gen3_light_volumes, read_gen3_particles_and_strips, read_gen3_screen_effects,
    read_reach_antennas, read_reach_cheap_emitters,
};
use crate::app::model_preview::load::LoadCx;
use crate::app::model_preview::data::RenderModelPreview;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use blam_sim::objects::object_markers::MarkerFrame;

/// What hangs on a Reach object brought into the preview, or on the one
/// opened (`name` none): its flares, lights and cheap lights, and the
/// `light_apply` passes they are drawn with, its effects' volumes,
/// particles, cheap particles, strips and screen effects, and its antennas
/// and cloth. `center` is the middle of its bounding sphere, in its own
/// space.
pub(in crate::app::model_preview) fn read_reach_attached_features<
    F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
>(
    cx: &LoadCx<'_, F>,
    center: [f32; 3],
    preview: &mut RenderModelPreview,
) {
    let LoadCx { reader, object, owner, markers, frame, .. } = *cx;
    if cloth_alone(cx, preview, ClothGame::Reach, center) {
        return;
    }
    let flares =
        blam_sim::effects::lens_flares_gen3::read_h3_flares(reader, object, owner, markers, frame);
    preview.gen3.flares.extend(cx.named(flares));
    let (lights, cheap) =
        blam_sim::objects::object_lights_reach::read_reach_lights(reader, object, owner, markers, frame);
    preview.reach.lights.extend(cx.named(lights));
    preview.reach.cheap_lights.extend(cx.named(cheap));
    read_gen3_light_volumes(cx, preview);
    // Its effects' water ripple parts (`rwrd`: Reach's `event_generate_part`
    // 360 `0x82EB4FB8` makes them as Halo 3's does), which the level view
    // turns into ripples (`next::games::reach::ripples`).
    preview.gen3.ripples.extend(blam_sim::effects::ripples::read_h3_ripples(reader, object, markers, frame));
    read_reach_cheap_emitters(cx, preview);
    read_gen3_particles_and_strips(cx, preview);
    read_gen3_screen_effects(cx, preview);
    // The final composite's noise map, which only an area screen effect
    // that adds bright or dark noise reads. Every object's screen effects
    // come through here, held weapons' and variant children's too, so it is
    // read once whichever of them first adds noise.
    if preview.reach.screen_noise.is_none()
        && preview
            .gen3
            .screen_effects
            .iter()
            .any(|effect| effect.adds_noise())
    {
        preview.reach.screen_noise = super::screen_noise::read_reach_screen_noise(reader);
    }
    read_reach_antennas(cx, preview);
    crate::app::model_preview::cloth::read_cloth(cx, preview, ClothGame::Reach, center);
    super::light_programs::read_reach_light_passes(reader, preview);
}
