//! What a frame holds of Halo CE's is the engine's
//! ([`CeFrame`](blam_sim::objects::objects_halo1::CeFrame)); the preview fills
//! it from the open model and the panel. Its point lights are the renderer's
//! (`blam_render::render::render_lights_halo1::object`).

use crate::app::model_preview::data::ModelPreviewData;
use blam_sim::objects::objects_halo1::{CeFrame, event_plays, object_states};

/// What `panel` shows of `data` at `time`, without the point lights, which
/// [`prepare`](blam_render::render::render_halo1::prepare) lights once the
/// rest of the frame is set.
pub(in crate::app::model_preview) fn ce_frame_of(
    data: &ModelPreviewData,
    panel: &super::panel::CePanelState,
    time: f32,
) -> CeFrame {
    CeFrame {
        objects: object_states(&data.object, data.geometry_id, &panel.function_inputs, &panel.shots, time),
        points: Vec::new(),
        plays: event_plays(&data.object, data.geometry_id, &panel.event_counts, panel.event_scales),
    }
}
