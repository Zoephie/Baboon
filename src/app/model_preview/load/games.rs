//! The one place the loader names a game: what each game reads of an
//! object, a model and a Halo CE object of its own.

use blam_sim::models::models::LoadedRenderModel;
use blam_sim::animations::animation_pose::DecodedAnimationPose;
use blam_sim::animations::animation_playback::PreviewAnimationEntry;
use blam_sim::objects::object_markers::MarkerFrame;
use crate::app::{
    GameId, model_preview::data::{ModelPreviewData}, TagEntry, TagSource,
    editor::is_object_family_group,
};
use blam_tags::TagFile;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use super::jobs::PreviewLoadSettings;
use blam_sim::objects::objects::ObjectLoad;
use super::{GameRules, LoadCx, TagReader};
use crate::app::model_preview::panel::games::OwnViewSettings;

/// What the engine's object readers read through: the load's loader, its
/// game's load rules, and the per-game readers of what an attached object
/// brings, by game (every game's but Halo 4's the engine's own).
impl blam_sim::objects::objects::ObjectReader for TagReader {
    fn load_rules(&self) -> &blam_sim::game::game_rules::LoadRules {
        &self.rules().load
    }

    fn read_attached_features<F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize)>(
        cx: &LoadCx<'_, F>,
        attached: &LoadedRenderModel,
        preview: &mut LoadedRenderModel,
    ) {
        read_attached_features(cx, attached, preview);
    }

    fn read_extension_weapon_features<F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize)>(
        cx: &LoadCx<'_, F>,
        preview: &mut LoadedRenderModel,
    ) {
        read_extension_weapon_features(cx, preview);
    }
}

/// The kit's game's load rules: its own folder's.
pub(in crate::app::model_preview) fn rules(game: Option<GameId>) -> &'static GameRules {
    match game {
        Some(GameId::HaloCe) => &crate::app::model_preview::ce::rules::RULES,
        Some(GameId::Halo2) => &crate::app::model_preview::h2::rules::RULES,
        Some(GameId::Halo3) => &crate::app::model_preview::h3::rules::RULES,
        Some(GameId::Halo3Odst) => &crate::app::model_preview::h3::rules::ODST_RULES,
        Some(GameId::HaloReach) => &crate::app::model_preview::reach::rules::RULES,
        Some(GameId::Halo4) => &crate::app::model_preview::h4::rules::RULES,
        Some(GameId::Halo2Amp) => &crate::app::model_preview::h4::rules::H2AMP_RULES,
        Some(GameId::CampaignEvolved) => &crate::app::model_preview::campaign_evolved::rules::RULES,
        _ => &GameRules::DEFAULT,
    }
}

/// The object's change colors, functions and its game's own features, each
/// noted if its reader crashes, by the kit's game (the renderer's dispatch).
pub(super) fn read_object_features(
    object: &ObjectLoad<'_, TagReader>,
    data: &mut ModelPreviewData,
    notes: &mut Vec<String>,
) {
    blam_render::objects::object_load::read_object_features(object, &mut data.object, notes);
}

// An attached object's own features and what a unit's `extension of parent`
// weapon plays, by game: the renderer's dispatch.
pub(in crate::app::model_preview) use blam_render::objects::object_load::{read_attached_features, read_extension_weapon_features};

/// What a model's game reads of its own once its preview is built: Halo
/// 4's colour grading, for Game Shaders (the renderer's).
pub(super) fn read_model_features(reader: Option<&TagReader>, data: &mut ModelPreviewData) {
    if let Some(reader) = reader {
        blam_render::objects::object_load::read_model_features(reader, &mut data.object);
    }
}

/// The collision and physics overlays of an object whose game builds them
/// its own way: a Halo CE object's collision, through the gbxmodel it names.
/// `None` for any other tag.
pub(super) fn own_object_overlays(
    model: &TagFile,
    reader: &TagReader,
) -> Option<(super::overlays::Overlay, super::overlays::Overlay)> {
    let object = is_object_family_group(model.header.group_tag, reader.source().game());
    (blam_tags::game::Game::of(model) == blam_tags::game::Game::Halo1 && object).then(|| {
        (
            blam_sim::physics::collision_models_halo1::halo1_object_collision_overlay(model, reader),
            Ok(None),
        )
    })
}

/// The animations of a model whose game lists them its own way: a Halo CE
/// object's `model_animations`. `None` for any other tag.
pub(in crate::app::model_preview) fn list_own_animations(
    source: &TagSource,
    model: &TagFile,
) -> Option<Result<Vec<PreviewAnimationEntry>, String>> {
    (blam_tags::game::Game::of(model) == blam_tags::game::Game::Halo1)
        .then(|| crate::app::model_preview::ce::animation::list_ce_animations(source, model))
}

/// One of a model's animations, decoded, where its game decodes them its own
/// way: a Halo CE object's. `None` for any other tag.
pub(in crate::app::model_preview) fn decode_own_animation(
    source: &TagSource,
    model: &TagFile,
    animation_index: usize,
) -> Option<Result<DecodedAnimationPose, String>> {
    (blam_tags::game::Game::of(model) == blam_tags::game::Game::Halo1)
        .then(|| crate::app::model_preview::ce::animation::decode_ce_animation(source, model, animation_index))
}


/// Whether what a game keeps of its own on the opened object moves with
/// time alone: a Halo CE object's functions (and those of what is attached
/// to it) that move at rest, or Reach's shield while it shows at the frame's
/// `function_values`.
pub(in crate::app::model_preview) fn own_state_moves(
    data: &ModelPreviewData,
    function_values: Option<&blam_sim::objects::object_functions::FunctionValues>,
) -> bool {
    blam_sim::objects::objects_halo1::object_functions(&data.object).any(|functions| functions.move_at_rest())
        || data.model.reach.shield.as_ref().is_some_and(|shield| {
            let damage = function_values
                .and_then(|values| values.get(blam_sim::objects::damage_reach::SHIELD_DAMAGE))
                .copied()
                .unwrap_or(0.0);
            shield.settings.showing(damage)
        })
}

/// Whether the opened object's own shield (Reach's or Halo 4's) offers the
/// shield's damage among the sliders.
pub(in crate::app::model_preview) fn own_shield_gates(data: &ModelPreviewData) -> bool {
    data.model.reach.shield.is_some() || data.model.h4.shield.is_some()
}

/// What [`own_clip_after_listing`] picked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app::model_preview) enum OwnClip {
    /// Not a model whose game picks its own clip, or no clip was waiting:
    /// the selection is left to the rest.
    NotOwn,
    /// The game picks no clip.
    NoClip,
    /// The game picks this clip.
    Clip(usize),
}

/// Once the clips are listed after a weapon change, the clip to play where
/// the game picks it its own way: a Halo CE unit's, taking the `waiting`
/// one. [`OwnClip::NotOwn`] for any other model, or with no clip waiting.
pub(in crate::app::model_preview) fn own_clip_after_listing(
    data: &ModelPreviewData,
    waiting: &mut Option<String>,
    held: Option<&String>,
    clips: &[PreviewAnimationEntry],
) -> OwnClip {
    let Some(weapons) = data.ce.weapons.as_ref() else {
        return OwnClip::NotOwn;
    };
    let Some(clip) = waiting.take() else {
        return OwnClip::NotOwn;
    };
    match blam_sim::units::units_halo1::clip_after_listing(
        weapons,
        clips,
        &clip,
        held.map(String::as_str),
    ) {
        Some(index) => OwnClip::Clip(index),
        None => OwnClip::NoClip,
    }
}

/// An object whose game loads it its own way: a Halo CE object, which names
/// its gbxmodel itself. `None` for any other tag.
pub(super) fn load_own_object(
    model_tag: &TagFile,
    entry: &TagEntry,
    reader: Option<&TagReader>,
    settings: &PreviewLoadSettings,
) -> Option<Result<ModelPreviewData, String>> {
    let object = is_object_family_group(
        model_tag.header.group_tag,
        reader.and_then(|reader| reader.source().game()),
    );
    (blam_tags::game::Game::of(model_tag) == blam_tags::game::Game::Halo1 && object)
        .then(|| crate::app::model_preview::ce::object::load_ce_object(model_tag, entry, reader, settings))
}

/// The view menu's own settings for `tag`, where its game shows such a model
/// differently: a Campaign Evolved model drawn from its Unreal meshes.
pub(in crate::app::model_preview) fn own_view_settings(tag: &TagFile) -> Option<OwnViewSettings> {
    crate::app::model_preview::campaign_evolved::is_campaign_evolved_model(tag)
        .then_some(crate::app::model_preview::campaign_evolved::VIEW_SETTINGS)
}

/// A Halo: Campaign Evolved `.model`, which names no `render model`: its
/// geometry is the UE5 SkeletalMeshes its `DA_MeshSynchronization` reaches,
/// rebuilt as the cross-game `RenderModel` for the standard pipeline. `None`
/// for any other tag.
pub(super) fn load_unreal_model(
    model_tag: &TagFile,
    entry: &TagEntry,
    reader: Option<&TagReader>,
    settings: &PreviewLoadSettings,
) -> Option<Result<ModelPreviewData, String>> {
    crate::app::model_preview::campaign_evolved::load_campaign_evolved_preview(
        model_tag,
        entry,
        reader,
        settings.campaign_evolved.high_detail,
    )
}

