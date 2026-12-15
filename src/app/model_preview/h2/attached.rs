//! What hangs on a Halo 2 object, its own or one attached to another.

use blam_sim::objects::cloth::ClothGame;
use crate::app::model_preview::load::LoadCx;
use crate::app::model_preview::data::RenderModelPreview;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use crate::app::model_preview::load::TagReader;
use blam_sim::objects::object_attachments::named;
use blam_sim::objects::object_markers::MarkerFrame;
use blam_tags::TagFile;
use std::sync::Arc;

/// What hangs on a Halo 2 object, its own or one attached to another: its
/// flares and lights, antennas (its own only), particle systems, light
/// volumes, contrails, liquids, cloth and extension weapons, at `cx`'s markers
/// as its frame places them. An attached object's carry its name, which its
/// owner's panel plays its event effects by.
pub(in crate::app::model_preview) fn read_h2_features<
    F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
>(
    cx: &LoadCx<'_, F>,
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
    // Without Game Shaders, the cloth alone (`TagReader::game_shaders`).
    if !reader.game_shaders() {
        crate::app::model_preview::cloth::read_cloth(cx, preview, ClothGame::Halo2, [0.0; 3]);
        return;
    }
    extend_h2_flares(cx, preview);
    // `object_attach_antennas` runs for the object itself; what it holds
    // brings none.
    if name.is_none() {
        preview.antennas =
            blam_sim::objects::antennas::read_antennas(reader, object, markers, frame, None);
        // The object's own effects' decal parts, which only a level places.
        preview.h2.effect_decals = blam_sim::effects::decals_halo2::read_h2_effect_decals(reader, object, markers, frame);
    }
    // Particle systems carry the held object's event effects (`firing
    // effect` and the rest), which its owner's panel plays by name.
    let particles = blam_sim::effects::particles::read_particles(reader, object, owner, markers, frame);
    preview
        .particles
        .extend(named(particles, name).map(Arc::new));
    extend_h2_volumes_and_contrails(cx, preview);
    let liquids = blam_sim::effects::liquid_halo2::read_h2_liquids(reader, object, owner, markers, frame);
    preview.h2.liquids.extend(named(liquids, name));
    crate::app::model_preview::cloth::read_cloth(cx, preview, ClothGame::Halo2, [0.0; 3]);
    crate::app::model_preview::weapons::attached::read_extension_weapons(cx, preview);
}

/// `cx`'s object's flares, point lights and gel lights, under its name.
fn extend_h2_flares<F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize)>(
    cx: &LoadCx<'_, F>,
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
    let blam_sim::objects::lights_halo2::H2LightsFound {
        flares,
        points,
        gels,
    } = blam_sim::objects::lights_halo2::read_h2_flares(reader, object, owner, markers, frame);
    preview.h2.flares.extend(named(flares, name));
    preview.h2.point_lights.extend(named(points, name));
    preview.h2.gel_lights.extend(named(gels, name));
}

/// `cx`'s object's light volumes and contrails, under its name.
fn extend_h2_volumes_and_contrails<F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize)>(
    cx: &LoadCx<'_, F>,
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
    let volumes =
        blam_sim::effects::light_volumes_halo2::read_h2_light_volumes(reader, object, owner, markers, frame);
    preview.h2.light_volumes.extend(named(volumes, name));
    let contrails = blam_sim::effects::contrails_halo2::read_h2_contrails(reader, object, owner, markers, frame);
    preview.h2.contrails.extend(named(contrails, name));
}

/// What a Halo 2 unit's `extension of parent` weapon (`cx`'s object) plays at
/// the unit's markers: its particles, flares and lights, light volumes and
/// contrails, under the name `cx` gives.
pub(in crate::app::model_preview) fn read_h2_extension_weapon_features<
    F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
>(
    cx: &LoadCx<'_, F>,
    preview: &mut RenderModelPreview,
) {
    let LoadCx {
        reader,
        object: weapon,
        owner,
        markers,
        frame,
        name: within,
    } = *cx;
    // Game Shaders' alone (`TagReader::game_shaders`).
    if !reader.game_shaders() {
        return;
    }
    let particles = blam_sim::effects::particles::read_particles(reader, weapon, owner, markers, frame);
    preview
        .particles
        .extend(named(particles, within).map(Arc::new));
    extend_h2_flares(cx, preview);
    extend_h2_volumes_and_contrails(cx, preview);
}

/// A Halo 2 object's own flares, lights, antennas, particles, light volumes,
/// contrails, liquids, cloth and extension weapons.
pub(in crate::app::model_preview) fn read_h2_object_features(
    reader: &TagReader,
    model_tag: &TagFile,
    preview: &mut RenderModelPreview,
) {
    let markers = std::mem::take(&mut preview.markers);
    let frame = blam_sim::objects::object_markers::own_marker_frame;
    let cx = crate::app::model_preview::load::LoadCx::own(reader, model_tag, &markers, &frame);
    read_h2_features(&cx, preview);
    preview.markers = markers;
}
