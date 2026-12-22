//! What of an object page's choices takes a load, and how much of one
//! ([`ObjectChoices`]).

use std::sync::Arc;

use blam_render::main::preview_load::{ForeignModel, LoadOptions, ObjectRequest, VideoSettings};
use blam_sim::decorators::decorator_placement_reach::Layout;
use blam_sim::objects::object_placement::{ObjectIndex, ObjectPicks};
use blam_sim::tag_files::object_load::ObjectLoadSettings;
use blam_tags::TagKey;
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
    /// How a decorator set's patch is filled. How it moves and fades is no
    /// part of a load: `fade`, `sway` and `level` are the defaults here.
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
        let Layout { size, count, seed, light, .. } = state.decorator_layout;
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
            decorators: Layout { size, count, seed, light, ..Layout::default() },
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
