//! A Halo 3 or ODST object's own features, read when it opens.

use blam_sim::models::models::LoadedRenderModel;
use blam_sim::objects::object_markers::own_marker_frame_on;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use crate::app::model_preview::{load::TagReader};
use blam_sim::models::render_models::expand_preview_bounds_local;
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
    preview: &mut LoadedRenderModel,
) {
    // Its own markers carry their nodes' binds, which a `use parent position
    // but world orientation` effect part is laid out by: Halo 3's
    // `effect_get_node_matrix` (Ares `effects.cpp:6588`) puts the location's
    // node-local frame on the node's origin with no turn and scale 1.
    let nodes = preview.nodes.clone();
    let frame = |marker: &RenderModelPreviewMarker| own_marker_frame_on(marker, &nodes);
    let markers = preview.markers.clone();
    let cx = crate::app::model_preview::load::LoadCx::own(reader, model_tag, &markers, &frame);
    // Kept first: the shared reader turns VISR on with it, as do the
    // extension weapons and any later attachment, whose screen effects read
    // VISR with the object's class.
    if reader.game_shaders() {
        preview.h3.vision_class = Some(blam_sim::render::render_hud_camera_view_odst::vision_class(model_tag));
    }
    // What hangs on any Halo 3 object, read as an attached one is, under no
    // name and on owner 0 (WP16b-06). The game has no fixed order between an
    // object's own contrails and those its particles carry -- the transparency
    // renderer sorts by layer and depth (Ares `render_transparents.cpp`
    // 582-680) -- so the shared reader keeps creation order: own strips first.
    super::attached::read_h3_attached_features(&cx, preview);
    // Without Game Shaders, its cloth alone, which the shared reader read.
    if !reader.game_shaders() {
        return;
    }
    // Its shield by the `.model` it opened with, which the shared reader
    // finds only through an object's `model` reference.
    preview.h3.shield = model
        .root()
        .read_tag_ref_path("shield impact parameter override")
        .filter(|path| !path.is_empty())
        .and_then(|path| crate::app::model_preview::gen3::materials::read_shield_settings(reader, &path));
    preview.h3.object_shields = vec![blam_sim::render_methods::render_method_types::Gen3ObjectShield::read(
        0,
        model_tag.header.group_tag.to_be_bytes(),
        Some(model.root()),
        preview.h3.shield.clone(),
        blam_sim::render_methods::render_method_types::Gen3BoundSphere::read(model_tag, &frame),
    )];
    crate::app::model_preview::weapons::attached::read_extension_weapons(&cx, preview);
    // After the extension weapons, whose screen effects join the object's:
    // `screen_effect_sample` (ODST tag_test 0x14059A6D0) sums every live
    // screen effect at the camera whatever made it, and VISR and the suck
    // draw from that sum with settings from the globals. VISR is read for
    // every object whose globals have a vision mode (ODST's; Halo 3's have
    // none), as the View menu's VISR toggle turns it on without an effect.
    if preview.h3.vision.is_none() {
        preview.h3.vision =
            blam_sim::render::render_hud_camera_view_odst::read_h3_vision(reader, model_tag).map(Arc::new);
    }
    if preview
        .gen3
        .screen_effects
        .iter()
        .any(|effect| effect.sucks())
    {
        preview.h3.motion_blur = blam_sim::render::render_hud_camera_view_odst::read_h3_motion_blur(reader);
    }
    let middle = crate::app::model_preview::common::camera::preview_center(preview);
    let leaves = blam_sim::effects::leaves_halo3::read_h3_leaves(reader, model_tag, &markers, middle);
    // Framed by a null model alone, the eye sits among the leaves and
    // one passing the lens fills the view.
    for corner in leaves.iter().flat_map(|system| system.emission_corners()) {
        expand_preview_bounds_local(&mut preview.bounds_min, &mut preview.bounds_max, corner);
    }
    preview.h3.leaves = leaves.into_iter().map(Arc::new).collect();
}
