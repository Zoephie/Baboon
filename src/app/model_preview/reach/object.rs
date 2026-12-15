//! A Reach object's own features, read when it opens.

use blam_sim::objects::object_markers::own_marker_frame_on;
use crate::app::model_preview::data::RenderModelPreview;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use crate::app::model_preview::load::TagReader;
use blam_tags::TagFile;

/// A Reach object's own shield, camo, shadow caster and IK markers, then
/// what hangs on it: its lights, flares, light volumes, effects, antennas
/// and cloth (`read_reach_attached_features`).
pub(in crate::app::model_preview) fn read_reach_object_features(
    reader: &TagReader,
    model_tag: &TagFile,
    model: &TagFile,
    preview: &mut RenderModelPreview,
) {
    // Game Shaders' alone (`TagReader::game_shaders`).
    if reader.game_shaders() {
        preview.reach.shield = blam_sim::render::render_shield_reach::read_reach_shield(reader, model);
        preview.reach.camo =
            blam_sim::render::render_active_camo_reach::ReachCamo::read(reader).map(std::sync::Arc::new);
        preview.reach.shadow_caster =
            blam_sim::render::render_lightmap_shadows_reach::reach_shadow_caster(model_tag, model);
    }
    let (markers, center) = crate::app::model_preview::load::own_load_start(preview);
    // Its own markers carry their nodes' binds, which a `use parent position
    // but world orientation` effect part is laid out by (WP19-a-S4-03).
    let nodes = preview.nodes.clone();
    let frame = |marker: &RenderModelPreviewMarker| own_marker_frame_on(marker, &nodes);
    let cx = crate::app::model_preview::load::LoadCx::own(reader, model_tag, &markers, &frame);
    super::attached::read_reach_attached_features(&cx, center, preview);
}
