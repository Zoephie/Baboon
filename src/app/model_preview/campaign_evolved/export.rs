//! A Campaign Evolved preview: the engine's load
//! (`blam_sim::models::models_campaign_evolved`) wrapped into the preview's data.

use crate::app::TagEntry;
use crate::app::model_preview::{data::ModelPreviewData, load::TagReader};
use blam_tags::TagFile;

pub(in crate::app) use blam_sim::models::models_campaign_evolved::campaign_evolved_render_jms;
pub(in crate::app::model_preview) use blam_sim::models::models_campaign_evolved::is_campaign_evolved_model;

/// Halo: Campaign Evolved model preview. Returns `None` when this isn't a CE
/// model (caller falls through to the classic render_model path); `Some(_)`
/// once we've recognized a CE `.model` (hlmt with a `skeleton model` ref
/// inside an IoStore container set), whether or not resolution succeeds.
pub(in crate::app::model_preview) fn load_campaign_evolved_preview(
    model_tag: &TagFile,
    entry: &TagEntry,
    reader: Option<&TagReader>,
    high_detail: bool,
) -> Option<Result<ModelPreviewData, String>> {
    let reader = reader?;
    blam_sim::models::models_campaign_evolved::load_campaign_evolved(
        model_tag,
        entry,
        reader.source(),
        high_detail,
    )
    .map(|loaded| loaded.map(|object| ModelPreviewData::of(entry.key.clone(), object)))
}
