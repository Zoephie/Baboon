//! The cards beside an opened object: what each draws from
//! ([`ObjectCardCx`]) and their order ([`OBJECT_REGISTRY`]). They are the
//! same [`CardDef`]s a level's sidebar has, drawn by the same
//! [`draw_sidebar`], so folding, moving, hiding and Reset work alike.
//!
//! A card reads the drawn values from the object states and writes what the
//! user chose into `tab.object`; `object_feed::feed` carries that into the
//! states at the next app frame.
//!
//! [`draw_sidebar`]: crate::app::model_preview::next::host::sidebar::draw_sidebar

use std::sync::Arc;

use blam_sim::models::models::LoadedObject;
use blam_sim::objects::object_states::ObjectStates;
use blam_sim::objects::object_types::object_type_from_group_tag;
use blam_sim::tag_files::TagKit;
use blam_tags::TagFile;
use blam_tags::game::GameSet;
use eframe::egui::{self, Ui};

use super::games::StudioRules;
use super::notes::draw_notes;
use crate::app::audio::scene::draw_scene_sound;
use crate::app::editor::FieldEditContext;
use crate::app::kits::kit::KitId;
use crate::app::model_preview::next::host::sidebar::{CardDef, CardId, SidebarCx, SidebarState};
use crate::app::model_preview::next::host::toolbar::ToolbarMenu;
use crate::app::model_preview::prefs::ViewportPrefs;
use crate::app::model_preview::state::PreviewTab;
use crate::app::ui_kit::button_icons::ButtonIcon;
use crate::app::{GameId, TagEntry, TagNameIndex};
use crate::core::document::ContentStamp;

/// What an object card draws from.
pub(in crate::app) struct ObjectCardCx<'a, 'e> {
    pub(in crate::app) ctx: egui::Context,
    pub(in crate::app) kit: KitId,
    pub(in crate::app) key: &'a str,
    pub(in crate::app) entry: &'a TagEntry,
    pub(in crate::app) names: &'a TagNameIndex,
    pub(in crate::app) tag: &'a Arc<TagFile>,
    pub(in crate::app) stamp: ContentStamp,
    /// `None`: a single file without a kit.
    pub(in crate::app) tags: Option<&'a TagKit>,
    pub(in crate::app) game: Option<GameId>,
    pub(in crate::app) tab: &'a mut PreviewTab,
    pub(in crate::app) prefs: &'a mut ViewportPrefs,
    pub(in crate::app) edit: &'a mut FieldEditContext<'e>,
}

impl ObjectCardCx<'_, '_> {
    pub(in crate::app) fn loaded(&self) -> Option<&Arc<LoadedObject>> {
        self.tab.shown()?.object.as_ref()
    }

    /// The drawn values: what sliders and readouts show.
    pub(in crate::app) fn states(&self) -> Option<&ObjectStates> {
        self.tab.shown().map(|shown| &*shown.world.objects)
    }

    pub(in crate::app) fn rules(&self) -> &'static StudioRules {
        StudioRules::of(self.game)
    }
}

/// A card's header controls, its body, or its Reset.
pub(in crate::app) type ObjectCardFn = for<'a, 'e> fn(&mut Ui, &mut ObjectCardCx<'a, 'e>);
pub(in crate::app) type ObjectCardMenuFn = for<'a, 'e> fn(&mut Ui, ToolbarMenu, &mut ObjectCardCx<'a, 'e>);
/// Whether a card has something to show, or something to reset.
pub(in crate::app) type ObjectCardCheck = for<'a, 'e> fn(&ObjectCardCx<'a, 'e>) -> bool;
pub(in crate::app) type ObjectCard = CardDef<ObjectCardFn, ObjectCardMenuFn, ObjectCardCheck>;

impl SidebarCx for ObjectCardCx<'_, '_> {
    type Body = ObjectCardFn;
    type Menu = ObjectCardMenuFn;
    type Check = ObjectCardCheck;

    fn sidebar(&mut self) -> &mut SidebarState {
        &mut self.tab.object.sidebar
    }

    fn game(&self) -> Option<GameId> {
        self.game
    }

    fn ready(&self) -> bool {
        self.loaded().is_some()
    }

    fn draw(&mut self, ui: &mut Ui, body: ObjectCardFn) {
        body(ui, self);
    }

    fn menu(&mut self, ui: &mut Ui, at: ToolbarMenu, menu: ObjectCardMenuFn) {
        menu(ui, at, self);
    }

    fn check(&self, check: ObjectCardCheck) -> bool {
        check(self)
    }
}

/// Every game a tag can be from: an object's cards ask the object itself
/// ([`CardDef::shown`]), not the game's name.
pub(in crate::app::model_preview) const EVERY_GAME: GameSet = GameSet::ALL.with(GameId::CampaignEvolved).with(GameId::Halo5);

/// Every card of an object, first to last. A vehicle's driving controls come
/// first: its list of permutations is long.
pub(in crate::app) const OBJECT_REGISTRY: &[ObjectCard] = &[
    super::vehicle::SIMULATION,
    super::decorators::TYPES,
    super::decorators::LAYOUT,
    super::decorators::DISTANCE,
    super::decorators::LIGHTING,
    super::decorators::WIND,
    super::variants::PERMUTATIONS,
    super::functions::MATERIALS,
    super::weapons::WEAPONS,
    super::functions::EFFECTS,
    super::functions::OBJECT_FUNCTIONS,
    SCENE_SOUND,
    NOTES,
];

/// The sound of the object as it stands: what a level's Sound card shows of
/// a scene. Only an object owns sound; a bare model, render model or
/// structure does not.
pub(in crate::app) const SCENE_SOUND: ObjectCard = CardDef {
    id: CardId("scene_sound"),
    title: "Scene Sound",
    icon: ButtonIcon::Volume,
    games: EVERY_GAME,
    default_open: true,
    needs_level: false,
    header: None,
    body: scene_sound,
    menu: None,
    reset: None,
    shown: Some(has_scene_sound),
};

fn scene_sound(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    draw_scene_sound(ui, &mut cx.tab.object.sound, cx.game);
}

fn has_scene_sound(cx: &ObjectCardCx<'_, '_>) -> bool {
    cx.tags.is_some() && owns_sound(cx.game, cx.entry.group_tag)
}

/// Whether a tag of `group` is an object of `game`, whose attachments sound.
pub(super) fn owns_sound(game: Option<GameId>, group: u32) -> bool {
    game.is_some_and(|game| object_type_from_group_tag(game, group.to_be_bytes()).is_some())
}

/// What was not drawn, or only in part, and why. The line under the picture
/// opens it.
pub(in crate::app) const NOTES: ObjectCard = CardDef {
    id: CardId("notes"),
    title: "Notes",
    icon: ButtonIcon::Warning,
    games: EVERY_GAME,
    default_open: true,
    needs_level: false,
    header: None,
    body: notes,
    menu: None,
    reset: None,
    shown: Some(has_notes),
};

fn notes(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    draw_notes(ui, &cx.tab.notes);
}

fn has_notes(cx: &ObjectCardCx<'_, '_>) -> bool {
    !cx.tab.notes.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sidebar keeps a card's place and whether it is open by its id.
    #[test]
    fn every_card_has_an_id_of_its_own() {
        for (index, card) in OBJECT_REGISTRY.iter().enumerate() {
            assert!(OBJECT_REGISTRY[..index].iter().all(|other| other.id != card.id), "{}", card.title);
        }
    }

    /// A biped sounds, a bare render model does not, and no game means no
    /// sound rules to play by.
    #[test]
    fn only_an_object_owns_sound() {
        let group = |tag: &[u8; 4]| u32::from_be_bytes(*tag);
        assert!(owns_sound(Some(GameId::Halo3), group(b"bipd")));
        assert!(!owns_sound(Some(GameId::Halo3), group(b"mode")));
        assert!(!owns_sound(None, group(b"bipd")));
    }
}
