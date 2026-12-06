//! What hangs on a Reach object attached to another.

use crate::app::model_preview::cloth::ClothGame;
use crate::app::model_preview::gen3::attached::{
    cloth_alone, read_gen3_particles_and_strips, read_gen3_screen_effects,
};
use crate::app::model_preview::load::LoadCx;
use crate::app::model_preview::data::{RenderModelPreview, RenderModelPreviewMarker};
use crate::app::model_preview::common::attached::named;
use crate::app::model_preview::common::marker::MarkerFrame;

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
    let LoadCx {
        reader,
        object,
        owner,
        markers,
        frame,
        name,
    } = *cx;
    if cloth_alone(cx, preview, ClothGame::Reach, center) {
        return;
    }
    let flares =
        crate::app::model_preview::gen3::effects::flares::read_h3_flares(reader, object, owner, markers, frame);
    preview.gen3.flares.extend(named(flares, name));
    let (lights, cheap) =
        super::lights::read_reach_lights(reader, object, owner, markers, frame);
    preview.reach.lights.extend(named(lights, name));
    preview.reach.cheap_lights.extend(named(cheap, name));
    let volumes = crate::app::model_preview::gen3::effects::light_volumes::read_h3_light_volumes(
        reader, object, owner, markers, frame,
    );
    preview.gen3.light_volumes.extend(named(volumes, name));
    let cheap = crate::app::model_preview::particles::cheap::read_reach_cheap_emitters(
        reader, object, owner, markers, frame,
    );
    preview.gen3.cheap_emitters.extend(named(cheap, name));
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
        preview.reach.screen_noise = super::composite::read_reach_screen_noise(reader);
    }
    preview
        .antennas
        .extend(super::antennas::read_reach_antennas(
            reader, object, markers, frame, name,
        ));
    crate::app::model_preview::cloth::read_cloth(cx, preview, ClothGame::Reach, center);
    super::light_pass::read_reach_light_passes(reader, preview);
}
