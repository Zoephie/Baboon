//! Preview tag loading and render-model resolution: the data a preview
//! draws, read from its tags (drawing it is the renderer's).

use crate::app::{model_preview::data::ModelPreviewData, TagEntry, TagNameIndex, TagSource};
use blam_tags::TagFile;
use model::load_model;
use std::sync::Arc;

pub(in crate::app::model_preview) mod reader;
pub(in crate::app) use reader::TagReader;
mod variants;
pub(in crate::app::model_preview) use variants::*;
pub(in crate::app::model_preview) mod derived;
mod errors;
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
    DECORATOR_SET_GROUP, DETAIL_OBJECT_COLLECTION_GROUP, HALO_2_DECORATOR_SET_GROUP,
};
mod render_model;
pub(in crate::app) use render_model::build_render_preview;
pub(in crate::app) use jobs::MergedOverlays;
pub(in crate::app::model_preview) use render_model::*;
mod games;
use games::{add_overlay_shaders, load_own_object, load_unreal_model};
pub(in crate::app::model_preview) use games::{
    decode_own_animation, has_vertex_stream, list_own_animations,
    OwnClip, own_clip_after_listing, own_load_start, own_shield_gates, own_state_moves, own_view_settings,
    pad_vertex_streams, read_attached_features, read_extension_weapon_features, read_pose_solvers,
    resolve_own_shader, rules, shadow_passes, vertex_streams,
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
    let generation = blam_tags::game::Game::of(model_tag);
    let game = games::game_of(generation, source);
    // Just built: no other handle shares it, so this does not copy.
    let preview = Arc::make_mut(&mut data.preview);
    preview.game = game;
    preview.generation = Some(generation);
    // The passes its lights and flares draw through: the renderer's, kept
    // beside the load's preview.
    if let Some(reader) = reader {
        data.passes = Arc::new(crate::app::model_preview::passes::compile_object_passes(reader, &data.preview));
    }
    games::read_model_features(reader, &mut data);
    // What readers with no notes of their own left out (`TagReader::note`).
    if let Some(reader) = reader {
        for note in reader.take_notes() {
            if !data.notes.contains(&note) {
                data.notes.push(note);
            }
        }
    }
    Ok(data)
}

/// The preview of `model_tag`, by its group: a particle model or a render
/// tag is its own geometry; an object reads its model and then its own
/// features; collision, physics and structure BSPs derive theirs; a scenario
/// composes the BSPs chosen; a Campaign Evolved model reads its Unreal meshes;
/// and any other `.model` previews the render model it names.
fn load_tag_preview(
    model_tag: &TagFile,
    entry: &TagEntry,
    names: &TagNameIndex,
    reader: Option<&TagReader>,
    settings: &PreviewLoadSettings,
) -> Result<ModelPreviewData, String> {
    if blam_tags::is_particle_model_group(model_tag.header.group_tag) {
        return load_particle_model(model_tag, entry);
    }
    let group = model_tag.header.group_tag.to_be_bytes();
    if matches!(&group, b"mode" | b"mod2") {
        return load_render_tag(
            model_tag,
            entry,
            reader.and_then(|reader| reader.source().game()),
            settings.detail_level,
        );
    }
    if &group == b"impo" {
        return imposter::load_imposter_tag(model_tag, entry);
    }
    if group == DECORATOR_SET_GROUP {
        return decorators::load_decorator_set(model_tag, entry, names, reader, settings.decorator_layout);
    }
    if group == DETAIL_OBJECT_COLLECTION_GROUP {
        return decorators::load_detail_object_collection(model_tag, entry, names, reader, settings.decorator_layout);
    }
    if group == HALO_2_DECORATOR_SET_GROUP {
        return decorators::load_halo_2_decorator_set(model_tag, entry, reader, settings.decorator_layout);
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
    if matches!(&group, b"coll" | b"phmo") {
        return load_collision_or_physics(model_tag, entry, reader);
    }
    if &group == b"sbsp" {
        return load_structure_bsp(model_tag, entry);
    }
    if &group == b"scnr" {
        return load_scenario(model_tag, entry, reader, settings);
    }
    if let Some(result) = load_unreal_model(model_tag, entry, reader, settings) {
        return result;
    }
    load_model(model_tag, entry, names, reader, settings.detail_level)
}

#[cfg(test)]
mod tests;
