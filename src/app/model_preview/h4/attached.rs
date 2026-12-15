//! What hangs on a Halo 4 object attached to another.

use blam_sim::objects::cloth::ClothGame;
use crate::app::model_preview::gen3::attached::{
    cloth_alone, read_gen3_light_volumes, read_reach_antennas, read_reach_cheap_emitters,
};
use crate::app::model_preview::load::LoadCx;
use crate::app::model_preview::data::RenderModelPreview;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use blam_sim::objects::object_markers::MarkerFrame;
use std::sync::Arc;

/// What a Halo 4 object brings of its own so far: its lights, cheap lights
/// and lens flares and the passes they draw with
/// (`docs/h4-preview-research/lights.md`), its particles, light volumes and
/// tracers, which draw through their materials (`particles.md`,
/// `tracers.md`), its cheap particles, and antennas and cloth, whose
/// definitions are Reach's (`objects.md` §3.10).
pub(in crate::app::model_preview) fn read_h4_attached_features<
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
    // A weapon opened on its own has no parent to hold it.
    let lone_weapon = name.is_none() && object.group().tag == u32::from_be_bytes(*b"weap");
    let (lights, cheap) = blam_sim::objects::object_lights_halo4::read_h4_lights(
        reader,
        object,
        owner,
        markers,
        frame,
        lone_weapon,
    );
    preview.h4.lights.extend(cx.named(lights));
    preview.h4.cheap_lights.extend(cx.named(cheap));
    crate::app::model_preview::h4::light_programs::read_h4_light_passes(reader, preview);
    let particles = blam_sim::effects::particles::read_particles(reader, object, owner, markers, frame);
    preview
        .particles
        .extend(cx.named(particles).map(Arc::new));
    read_gen3_light_volumes(cx, preview);
    let tracers = crate::app::model_preview::h4::tracers::read_h4_tracers(reader, object, owner, markers, frame);
    preview.h4.tracers.extend(cx.named(tracers));
    read_reach_cheap_emitters(cx, preview);
    let flares = crate::app::model_preview::h4::flares::read_h4_flares(reader, object, owner, markers, frame);
    preview.h4.flares.extend(cx.named(flares));
    if !preview.h4.flares.is_empty() && preview.h4.flare_pass.is_none() {
        preview.h4.flare_pass = crate::app::model_preview::h4::flares::h4_flare_pass(reader)
            .map_err(|error| reader.note(format!("Halo 4 lens flare pass not translated: {error}")))
            .ok()
            .map(Arc::new);
    }
    read_reach_antennas(cx, preview);
    crate::app::model_preview::cloth::read_cloth(cx, preview, ClothGame::Reach, center);
}
