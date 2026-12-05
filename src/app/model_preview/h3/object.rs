//! A Halo 3 or ODST object's own features, read when it opens.

use super::super::cloth::ClothGame;
use super::super::common::marker::own_marker_frame;
use super::super::{RenderModelPreview, TagReader};
use crate::app::model_preview::common::geometry::expand_preview_bounds_local;
use blam_tags::TagFile;
use std::sync::Arc;

/// A Halo 3 or ODST object's own shield, lights, flares, light volumes,
/// particles, strips, screen effects, antennas, cloth, extension weapons and
/// leaves; `model` is its `.model`. Without Game Shaders, its cloth alone
/// (`TagReader::game_shaders`).
pub(in crate::app::model_preview) fn read_h3_object_features(
    reader: &TagReader,
    model_tag: &TagFile,
    model: &TagFile,
    preview: &mut RenderModelPreview,
) {
    let frame = own_marker_frame;
    let markers = preview.markers.clone();
    let cx = super::super::load::LoadCx {
        reader,
        object: model_tag,
        owner: 0,
        markers: &markers,
        frame: &frame,
        name: None,
    };
    if super::super::gen3::attached::cloth_alone(&cx, preview, ClothGame::Halo3, [0.0; 3]) {
        return;
    }
    preview.h3.shield = model
        .root()
        .read_tag_ref_path("shield impact parameter override")
        .filter(|path| !path.is_empty())
        .and_then(|path| super::super::gen3::materials::read_shield_settings(reader, &path));
    preview.h3.object_shields = vec![super::super::gen3::shaders::Gen3ObjectShield::read(
        0,
        model_tag.header.group_tag.to_be_bytes(),
        Some(model.root()),
        preview.h3.shield.clone(),
    )];
    preview.h3.lights =
        super::super::h3::lights::read_h3_lights(reader, model_tag, 0, &preview.markers, frame);
    preview.gen3.flares = super::super::gen3::effects::flares::read_h3_flares(
        reader,
        model_tag,
        0,
        &preview.markers,
        frame,
    );
    preview
        .gen3
        .flares
        .extend(super::lights::light_flares(&preview.h3.lights));
    preview.gen3.light_volumes = super::super::gen3::effects::light_volumes::read_h3_light_volumes(
        reader,
        model_tag,
        0,
        &preview.markers,
        frame,
    );
    let systems =
        super::super::particles::read_particles(reader, model_tag, 0, &preview.markers, frame);
    preview.particles = systems.into_iter().map(Arc::new).collect();
    let strips = super::super::gen3::effects::strips::read_h3_strips(
        reader,
        model_tag,
        0,
        &preview.markers,
        frame,
    );
    preview.gen3.strips = strips.into_iter().map(Arc::new).collect();
    let carried = super::super::particles::carried_strips(&preview.particles);
    preview.gen3.strips.extend(carried);
    preview.gen3.screen_effects = super::super::gen3::effects::screen::read_h3_screen_effects(
        reader,
        model_tag,
        0,
        &preview.markers,
        frame,
    );
    super::super::gen3::effects::screen::add_screen_shader_materials(preview);
    preview.antennas =
        super::super::antennas::read_antennas(reader, model_tag, &preview.markers, &frame, None);
    super::super::cloth::read_cloth(&cx, preview, ClothGame::Halo3, [0.0; 3]);
    // Kept before the extension weapons and any later attachment, whose
    // screen effects read VISR with it.
    preview.h3.vision_class = Some(super::super::h3::vision::vision_class(model_tag));
    super::super::weapons::attached::read_extension_weapons(&cx, preview);
    // After the extension weapons, whose screen effects join the object's:
    // `screen_effect_sample` (ODST tag_test 0x14059A6D0) sums every live
    // screen effect at the camera whatever made it, and VISR and the suck
    // draw from that sum with settings from the globals.
    if preview.h3.vision.is_none()
        && preview
            .gen3
            .screen_effects
            .iter()
            .any(|effect| effect.turns_on_vision())
    {
        preview.h3.vision =
            super::super::h3::vision::read_h3_vision(reader, model_tag).map(Arc::new);
    }
    if preview
        .gen3
        .screen_effects
        .iter()
        .any(|effect| effect.sucks())
    {
        preview.h3.motion_blur = super::super::h3::vision::read_h3_motion_blur(reader);
    }
    let middle = crate::app::model_preview::preview_center(preview);
    let leaves = super::super::h3::leaves::read_h3_leaves(reader, model_tag, &markers, middle);
    // Framed by a null model alone, the eye sits among the leaves and
    // one passing the lens fills the view.
    for corner in leaves.iter().flat_map(|system| system.emission_corners()) {
        expand_preview_bounds_local(&mut preview.bounds_min, &mut preview.bounds_max, corner);
    }
    preview.h3.leaves = leaves.into_iter().map(Arc::new).collect();
}
