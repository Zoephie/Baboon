//! Preview tag loading: the engine loads a tag that is its own geometry
//! (`blam_sim::tag_files::object_load`); objects, `.model`s and Campaign
//! Evolved models are loaded here until their readers move, and the preview
//! keeps the result with its own state (drawing it is the renderer's).

use crate::app::{model_preview::data::ModelPreviewData, TagEntry, TagNameIndex, TagSource};
use blam_tags::TagFile;
use model::load_model;
use std::sync::Arc;

pub(in crate::app::model_preview) mod reader;
pub(in crate::app) use reader::TagReader;
pub(in crate::app::model_preview) mod derived;
#[cfg(test)]
mod errors_tests;
pub(in crate::app::model_preview) use derived::*;
mod merge;
pub(in crate::app::model_preview) use merge::*;
mod scenario;
pub(in crate::app::model_preview) use scenario::*;
mod jobs;
mod live;
pub(in crate::app::model_preview) mod overlays;
pub(in crate::app::model_preview) use jobs::*;
mod guard;
pub(in crate::app::model_preview) use guard::{feature, feature_into};
#[cfg(test)]
mod detail;
mod stand_in;
mod imposter;
mod decorators;
pub(in crate::app::model_preview) use decorators::{
    DECORATOR_SET_GROUP, DETAIL_OBJECT_COLLECTION_GROUP,
};
mod render_model;
pub(in crate::app) use render_model::build_render_preview;
pub(in crate::app) use jobs::MergedOverlays;
pub(in crate::app::model_preview) use render_model::*;
mod games;
use games::{load_own_object, load_unreal_model};
use blam_sim::tag_files::object_load::{ObjectLoadName, ObjectLoadOptions, load_geometry_tag};
pub(in crate::app::model_preview) use games::{
    decode_own_animation, has_vertex_stream, list_own_animations,
    OwnClip, own_clip_after_listing, own_load_start, own_shield_gates, own_state_moves, own_view_settings,
    pad_vertex_streams, read_attached_features, read_extension_weapon_features, read_pose_solvers,
    resolve_own_shader, rules, shadow_passes,
};
mod rules;
pub(in crate::app::model_preview) use rules::GameRules;
pub(in crate::app::model_preview) use rules::ObjectControls;
pub(in crate::app::model_preview) use rules::OwnViewSettings;
pub(in crate::app::model_preview) use rules::SectionControls;
#[allow(unused_imports)]
use blam_sim::game::game_rules::SimRules;
mod object;
pub(in crate::app::model_preview) use object::*;
mod model;
mod cx;
pub(in crate::app::model_preview) use cx::*;

pub(super) fn load_model_preview(
    model_tag: &TagFile,
    entry: &TagEntry,
    names: &TagNameIndex,
    source: Option<&TagSource>,
    settings: &PreviewLoadSettings,
) -> Result<ModelPreviewData, String> {
    // One load, one reader: what it reads is read once, and dropped with it.
    let reader = source.map(|source| {
        TagReader::with_game_shaders(source, settings.game_shaders).with_kit_root(settings.kit_root.clone())
    });
    let reader = reader.as_ref();
    let mut data = load_tag_preview(model_tag, entry, names, reader, settings)?;
    data.object.set_game_of(model_tag, source.and_then(TagSource::game));
    // The passes its lights and flares draw through: the renderer's, kept
    // beside the load's preview.
    if let Some(reader) = reader {
        data.passes = Arc::new(crate::app::model_preview::passes::compile_object_passes(reader, &data.model));
    }
    games::read_model_features(reader, &mut data);
    // What readers with no notes of their own left out (`TagLoader::note`).
    if let Some(reader) = reader {
        data.object.take_notes_of(reader);
    }
    Ok(data)
}

/// The preview of `model_tag`, by its group: a tag that is its own geometry
/// (a particle model, a render tag, an imposter, a decorator set,
/// collision, physics, a structure BSP, a scenario's chosen BSPs) is the
/// engine's to load (`object_load::load_geometry_tag`); an object reads its
/// model and then its own features; a Campaign Evolved model reads its
/// Unreal meshes; and any other `.model` previews the render model it names.
fn load_tag_preview(
    model_tag: &TagFile,
    entry: &TagEntry,
    names: &TagNameIndex,
    reader: Option<&TagReader>,
    settings: &PreviewLoadSettings,
) -> Result<ModelPreviewData, String> {
    let reference = crate::app::references::dependency_entry_reference_path(entry, names);
    let stored_reference =
        || reader.and_then(|reader| crate::app::export::geometry::entry_reference_path(reader.source(), entry));
    let scenario_selection: Vec<usize> = settings.scenario_selection.iter().copied().collect();
    let name = ObjectLoadName { path: &entry.display_path, reference: &reference, stored_reference: &stored_reference };
    let options = ObjectLoadOptions {
        detail_level: settings.detail_level,
        decorator_layout: settings.decorator_layout,
        scenario_selection: &scenario_selection,
    };
    if let Some(result) = load_geometry_tag(model_tag, &name, reader.map(|reader| &**reader), &options) {
        return result.map(|object| ModelPreviewData::of(entry.key.clone(), object));
    }
    if let Some(result) = load_own_object(model_tag, entry, reader, settings) {
        return result;
    }
    if crate::app::editor::is_object_family_group(
        model_tag.header.group_tag,
        reader.and_then(|reader| reader.source().game()),
    ) {
        return load_object(model_tag, entry, names, reader, settings);
    }
    if let Some(result) = load_unreal_model(model_tag, entry, reader, settings) {
        return result;
    }
    load_model(model_tag, entry, names, reader, settings.detail_level)
}

#[cfg(test)]
mod tests;
