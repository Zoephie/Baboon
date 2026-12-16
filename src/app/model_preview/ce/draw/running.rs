//! Whether Halo CE's played events and weapon shots still run on a model, so
//! the view keeps drawing.

use blam_render::effects::effects_halo1::ce_events_running;

/// Whether a played event effect or a weapon's shots still run on `data` at
/// `time`, so the view keeps drawing.
pub(in crate::app::model_preview) fn runs_on(
    data: &crate::app::model_preview::data::ModelPreviewData,
    state: &crate::app::model_preview::state::ModelPreviewState,
    time: f32,
) -> bool {
    let firing = blam_sim::items::weapons_halo1::shots_moving(
        &data.model.ce.firing,
        &state.ce.shots,
        data.geometry_id,
        time,
    );
    ce_events_running(data.geometry_id) || firing
}
