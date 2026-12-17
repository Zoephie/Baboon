//! Listing a model's animations: the engine's
//! (`animations::model_animations`), read through the kit's source.

use crate::app::{TagEntry, TagSource};
use crate::app::{export::load_referenced_tag_from_source, model_preview::load::preview_model_tag};
use blam_sim::animations::animation_playback::PreviewAnimationEntry;

/// The engine's tag reads, through `source` as the export reads it.
pub(super) fn read_of(source: &TagSource) -> impl Fn(&str, &str, [u8; 4]) -> anyhow::Result<blam_tags::TagFile> + '_ {
    move |path, extension, group| load_referenced_tag_from_source(source, path, extension, group)
}

pub(in crate::app::model_preview) fn list_model_animations(
    source: &TagSource,
    entry: &TagEntry,
) -> Result<Vec<PreviewAnimationEntry>, String> {
    let model =
        crate::core::source::read_entry(source, entry).map_err(|error| error.to_string())?;
    // A game whose objects list their animations their own way (Halo CE's
    // name a `model_animations`); Halo 2 and the Halo 3 family name a
    // `model_animation_graph` from the `.model`.
    if let Some(listed) = crate::app::model_preview::load::list_own_animations(source, &model) {
        return listed;
    }
    let model = preview_model_tag(source, &model)?.unwrap_or(model);
    blam_sim::animations::model_animations::list_model_animations(&read_of(source), &model)
}
