//! Scenarios and structure BSPs: the BSP list, each BSP rebranded as one toggle, and their labels.

use crate::app::model_preview::data::ModelPreviewData;
use blam_sim::models::models::LoadedRenderModel;
use crate::app::model_preview::data::model_preview_data;
use crate::app::TagEntry;
use blam_tags::TagFile;
use blam_sim::models::render_models::zero_unreached_bounds;
use super::jobs::PreviewLoadSettings;
use super::merge::merge_preview_append;
use super::{TagReader, build_sbsp_preview, feature};

pub(in crate::app::model_preview) use blam_sim::scenario::scenario::{
    bsp_display_name, bsp_region_name, rebrand_model_region as rebrand_preview_region, scenario_bsp_paths,
};

/// A structure BSP previews its own geometry, layered into `render` /
/// `collision` / `portals` / `weather` regions so each is a toggle.
pub(super) fn load_structure_bsp(
    model_tag: &TagFile,
    entry: &TagEntry,
) -> Result<ModelPreviewData, String> {
    let mut notes = Vec::new();
    let preview = build_sbsp_preview(model_tag, false, &mut notes)?;
    let mut data = model_preview_data(
        entry.key.clone(),
        entry.display_path.clone(),
        preview,
        Vec::new(),
    );
    data.notes.extend(notes);
    Ok(data)
}

/// A scenario previews a composite of the structure BSPs the user has
/// checked — each selected BSP loads render-only and lands as one region,
/// so the region list doubles as the per-BSP toggle. Nothing loads until
/// something is checked: a campaign scenario's full BSP set is far too
/// much to parse unasked.
pub(super) fn load_scenario(
    model_tag: &TagFile,
    entry: &TagEntry,
    reader: Option<&TagReader>,
    settings: &PreviewLoadSettings,
) -> Result<ModelPreviewData, String> {
    let bsps = scenario_bsp_paths(model_tag);
    if bsps.is_empty() {
        return Err("This scenario lists no structure BSPs.".to_owned());
    }
    let mut preview = LoadedRenderModel::default();
    let mut notes = Vec::new();
    if !settings.scenario_selection.is_empty() {
        let Some(reader) = reader else {
            return Err("Scenario preview requires a loaded source.".to_owned());
        };
        preview.bounds_min = [f32::INFINITY; 3];
        preview.bounds_max = [f32::NEG_INFINITY; 3];
        for &index in &settings.scenario_selection {
            let Some(Some(reference)) = bsps.get(index) else {
                continue;
            };
            // One BSP that will not read leaves the rest showing.
            let read = || {
                let tag = reader
                    .load_once(reference, "scenario_structure_bsp", *b"sbsp")
                    .map_err(|error| format!("Could not load {reference}: {error}"))?;
                // Render only: no other layer is decoded, so none can fail.
                build_sbsp_preview(&tag, true, &mut Vec::new())
                    .map_err(|error| format!("{reference}: {error}"))
            };
            match feature(&mut notes, reference, || Some(read())) {
                Some(Ok(mut bsp_preview)) => {
                    rebrand_preview_region(&mut bsp_preview, &bsp_region_name(&bsps, index));
                    merge_preview_append(&mut preview, &bsp_preview);
                }
                Some(Err(error)) => notes.push(error),
                None => {}
            }
        }
        zero_unreached_bounds(&mut preview);
    }
    let mut data = model_preview_data(
        entry.key.clone(),
        entry.display_path.clone(),
        preview,
        Vec::new(),
    );
    data.scenario_bsps = bsps;
    data.notes = notes;
    Ok(data)
}
