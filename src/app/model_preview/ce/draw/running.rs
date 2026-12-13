//! Whether Halo CE's played events and weapon shots still run on a model, so
//! the view keeps drawing.

/// Whether a played event effect on `geometry_id` still needs frames: what
/// the object view's simulations found when its last frame stepped the
/// effects (`next::games::halo_ce::object_sprites::events_running`).
pub(in crate::app::model_preview) fn ce_events_running(geometry_id: u64) -> bool {
    crate::app::model_preview::next::games::halo_ce::object_sprites::events_running(geometry_id)
}

/// Whether a played event effect or a weapon's shots still run on `data` at
/// `time`, so the view keeps drawing.
pub(in crate::app::model_preview) fn runs_on(
    data: &crate::app::model_preview::data::ModelPreviewData,
    state: &crate::app::model_preview::state::ModelPreviewState,
    time: f32,
) -> bool {
    let firing = crate::app::model_preview::ce::firing::shots_moving(
        &data.preview.ce.firing,
        &state.ce.shots,
        data.geometry_id,
        time,
    );
    ce_events_running(data.geometry_id) || firing
}
