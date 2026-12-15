//! Whether Halo CE's effects sort in among the model's transparent parts.

use crate::app::model_preview::frame::ModelGpuFrame;

/// Whether Halo CE's effects sort in among the model's transparent parts, as
/// the game draws them, rather than after: a CE model's batches know where
/// they sort, and the transparents draw only when shading does.
pub(in crate::app::model_preview) fn ce_sorts_transparents(frame: &ModelGpuFrame) -> bool {
    frame.render_mode.draws_shading()
        && frame
            .preview
            .batches
            .iter()
            .any(|batch| batch.sort_position.is_some())
}
