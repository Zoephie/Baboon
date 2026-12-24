//! What of an object page's choices takes a load, and how much of one
//! ([`ObjectChoices`]).

use std::sync::Arc;

use blam_render::main::preview_load::{ForeignModel, LoadOptions, ObjectRequest, VideoSettings};
use blam_sim::decorators::decorator_placement_reach::{Layout, TypeSet};
use blam_sim::decorators::decorator_set_patch::DECORATOR_SET_GROUP;
use blam_sim::objects::object_placement::{ObjectIndex, ObjectPicks};
use blam_sim::tag_files::object_load::ObjectLoadSettings;
use blam_tags::TagKey;
use blam_tags::game::GameId;
use blam_tags_definitions::runtime::TagReference;

use crate::app::TagSource;
use crate::app::model_preview::campaign_evolved::UnrealMeshes;
use crate::app::model_preview::data::Offered;
use crate::app::model_preview::state::ModelPreviewState;

const WEAPON: u32 = u32::from_be_bytes(*b"weap");

/// What the page wants loaded now. Compared with the choices the object on
/// show was loaded with.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct ObjectChoices {
    /// `game_shaders` off: no shader, effect, light, flare, particle or shader
    /// bitmap tag is read.
    pub(in crate::app) options: LoadOptions,
    /// Variant, held weapons, level of detail.
    pub(in crate::app) picks: ObjectPicks,
    /// How a decorator set's patch is filled, and what of its cards the load
    /// reads ([`decorators_to_load`]). The sway is no part of a load.
    pub(in crate::app) decorators: Layout,
    /// Campaign Evolved: its highest detail.
    pub(in crate::app) high_detail: bool,
}

/// What other choices than the loaded ones take.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum LoadNeed {
    Nothing,
    /// `PreviewLoad::object_again`: definitions, meshes and materials of the
    /// object on show are taken over.
    Again,
    /// `PreviewLoad::object`.
    All,
}

impl ObjectChoices {
    pub(in crate::app) fn of(state: &ModelPreviewState) -> Self {
        let held = |weapon: &str| TagReference { group: Some(WEAPON), path: weapon.to_owned() };
        let game = state.shown().and_then(|shown| shown.world.assets.game);
        Self {
            options: LoadOptions { game_shaders: state.game_shaders, video: VideoSettings::default() },
            picks: ObjectPicks {
                variant: variant_to_load(state),
                // Without a pick the hands are empty: a reference without a
                // path, where none at all is the unit's own weapon.
                primary: Some(held(state.weapon.as_deref().unwrap_or_default())),
                secondary: state.secondary_weapon.as_deref().map(held),
                equipment: None,
                detail_level: state.detail_level,
            },
            decorators: decorators_to_load(state.decorator_layout, game, state.game_shaders, hidden_types(state)),
            high_detail: state.campaign_evolved.high_detail,
        }
    }

    /// The load of `tag` from `source`. Collision and physics are no part of
    /// it: they are read when first shown (`load_helpers`).
    pub(in crate::app) fn request(&self, tag: &TagKey, source: &TagSource) -> ObjectRequest {
        ObjectRequest {
            tag: tag.clone(),
            settings: ObjectLoadSettings { game_shaders: self.options.game_shaders, picks: self.picks.clone() },
            decorators: self.decorators,
            options: self.options,
            foreign: foreign_model(source, self),
        }
    }

    /// What it takes to show these choices in place of `loaded`.
    pub(in crate::app) fn need_from(&self, loaded: &ObjectChoices) -> LoadNeed {
        let Self { options, picks, decorators, high_detail } = loaded;
        if self.options != *options || self.high_detail != *high_detail {
            LoadNeed::All
        } else if self.picks != *picks || self.decorators != *decorators {
            LoadNeed::Again
        } else {
            LoadNeed::Nothing
        }
    }
}

/// What of the decorator cards (`layout`) a load of `game` reads; the rest
/// is drawn by the page or by no one, and stays as it starts so that a change
/// of it asks for no load.
/// - The patch: size, count, seed and light, always.
/// - Fade with distance: Halo CE's and Halo 2's game draw bakes their types'
///   fades in at load (`structure_detail_objects_halo1::object`,
///   `decorators_halo2::faded`); the later games fade while drawing, by the
///   page's level (`viewport_size::studio_input`).
/// - The level: the plain model, Game Shaders off, is laid out at one level
///   (`decorator_set_patch::decorator_set_object`); the game's draw picks it
///   while drawing.
/// - The types the Types card hides: the game's draw from Halo 3 on packs
///   only the others (`decorator_placement_reach::shown_placements`); the
///   plain model hides them by region, as any model's permutations.
pub(in crate::app) fn decorators_to_load(layout: Layout, game: Option<GameId>, game_shaders: bool, hidden: TypeSet) -> Layout {
    let Layout { size, count, seed, light, fade, level, .. } = layout;
    let classic = matches!(game, Some(GameId::HaloCe | GameId::Halo2));
    Layout {
        size,
        count,
        seed,
        light,
        fade: fade && game_shaders && classic,
        level: if game_shaders { 0 } else { level },
        hidden: if game_shaders && !classic { hidden } else { TypeSet::default() },
        ..Layout::default()
    }
}

/// The types of an opened decorator set that the Types card hides: the
/// regions of its plain model, one for each type in order
/// (`decorator_set_model::bake_placements`), that are picked off.
fn hidden_types(state: &ModelPreviewState) -> TypeSet {
    let mut hidden = TypeSet::default();
    let set = u32::from_be_bytes(DECORATOR_SET_GROUP);
    let mesh = state.loaded_object().and_then(|object| object.mesh.as_deref());
    let Some(mesh) = mesh.filter(|mesh| mesh.materials.first().is_some_and(|material| material.shader_group == set)) else { return hidden };
    for (index, region) in mesh.regions.iter().enumerate() {
        if state.region_selections.get(&region.name).is_some_and(|pick| !pick.enabled) {
            hidden.insert(index);
        }
    }
    hidden
}

/// The variant to load the object with. The rows of an object that is loaded
/// take any variant as they are, so its own stays, but for two that a load
/// alone makes: the objects a variant hangs on its object, and a held weapon,
/// which hangs on a marker of the variant.
fn variant_to_load(state: &ModelPreviewState) -> Option<String> {
    let asked = state.next_picks.variant.as_deref();
    let Some(object) = state.loaded_object() else { return asked.map(str::to_owned) };
    let loaded = state.loaded_with.as_ref().and_then(|loaded| loaded.picks.variant.clone());
    let Some(definition) = object.objects.definition_of(ObjectIndex(0)) else { return loaded };
    let picked = asked.unwrap_or_else(|| Offered::by(object).variant_name(state.selected_variant));
    if asked.is_some_and(|name| !name.is_empty() && Offered::by(object).variant_named(name).is_none()) {
        return Some(picked.to_owned());
    }
    let before = loaded.as_deref().unwrap_or_default();
    // Several names stand for the default variant.
    let same = definition.variant_index(picked) == definition.variant_index(before);
    let made_by_a_load = state.weapon.is_some() || definition.variant_children(picked) != definition.variant_children(before);
    if !same && made_by_a_load { Some(picked.to_owned()) } else { loaded }
}

/// Campaign Evolved's Unreal meshes, for [`ObjectRequest::foreign`]; `None`
/// for every other game's source.
pub(in crate::app) fn foreign_model(source: &TagSource, choices: &ObjectChoices) -> Option<Arc<dyn ForeignModel>> {
    if !source.is_container_set() {
        return None;
    }
    Some(Arc::new(UnrealMeshes { source: source.clone(), high_detail: choices.high_detail }))
}
