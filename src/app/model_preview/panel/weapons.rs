//! The Weapons card: what an opened unit holds, in either hand.

use std::cell::RefCell;
use std::sync::{Arc, Weak};

use blam_sim::units::units::{Equippable, UnitHolds};
use blam_tags::game::GameId;
use eframe::egui::{RichText, Ui};

use super::cards::{EVERY_GAME, ObjectCard, ObjectCardCx};
use super::rows::{CardRows, name_cell, name_column_width};
use super::variants::{draw_region_rows, selection_shown};
use crate::app::model_preview::next::host::sidebar::{CardDef, CardId, CardReset};
use crate::app::model_preview::state::ModelPreviewState;
use crate::app::ui_kit::button_icons::ButtonIcon;
use crate::app::ui_kit::picker::{PickerButton, PickerSearch, picker_searchable_when};
use crate::app::ui_kit::style::{subtle_dark, text_dark};
use crate::core::tag_path;

pub(super) const WEAPONS: ObjectCard = CardDef {
    id: CardId("weapons"),
    title: "Weapons",
    icon: ButtonIcon::MarkersLookup,
    games: EVERY_GAME,
    default_open: true,
    needs_level: false,
    header: None,
    body: draw_weapons,
    menu: None,
    reset: Some(CardReset { changed: holds_a_weapon, reset: empty_hands }),
    shown: Some(can_hold),
};

/// How tall the list of weapons grows before it scrolls.
const LIST_HEIGHT: f32 = 300.0;

fn can_hold(cx: &ObjectCardCx<'_, '_>) -> bool {
    cx.loaded().and_then(|object| object.holds.as_ref())
        .is_some_and(|holds| !cx.tab.object.permutation_memo.weapons.primaries(holds).is_empty())
}

fn holds_a_weapon(cx: &ObjectCardCx<'_, '_>) -> bool {
    cx.tab.object.weapon.is_some() || cx.tab.object.secondary_weapon.is_some()
}

fn empty_hands(_: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    cx.tab.object.weapon = None;
    cx.tab.object.secondary_weapon = None;
}

#[derive(Default)]
pub(super) struct WeaponMemo(RefCell<Listed>);

#[derive(Default)]
struct Listed {
    source: Weak<UnitHolds>,
    primary: Arc<[Equippable]>,
    secondary: Option<(Option<String>, Arc<[Equippable]>)>,
}

impl WeaponMemo {
    fn primaries(&self, holds: &Arc<UnitHolds>) -> Arc<[Equippable]> {
        let mut listed = self.0.borrow_mut();
        if listed.source.as_ptr() != Arc::as_ptr(holds) {
            *listed = Listed {
                source: Arc::downgrade(holds),
                primary: holds.primaries().into_iter().cloned().collect(),
                secondary: None,
            };
        }
        Arc::clone(&listed.primary)
    }

    fn secondaries(&self, holds: &Arc<UnitHolds>, current: Option<&str>) -> Arc<[Equippable]> {
        let primary = self.primaries(holds);
        let mut listed = self.0.borrow_mut();
        if let Some((held, secondaries)) = &listed.secondary
            && same_weapon(held.as_deref(), current)
        {
            return Arc::clone(secondaries);
        }
        let secondaries = current
            .and_then(|path| primary.iter().find(|weapon| is_weapon(weapon, path)))
            .map(|weapon| holds.secondaries(weapon).into_iter().cloned().collect::<Arc<[_]>>())
            .unwrap_or_default();
        listed.secondary = Some((current.map(str::to_owned), Arc::clone(&secondaries)));
        secondaries
    }
}

/// A dropdown for each hand, and under it the regions of what the hand holds.
/// Another weapon is loaded with the object; the picture stays until it lands.
fn draw_weapons(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    let Some(object) = cx.loaded().cloned() else { return };
    let Some(holds) = &object.holds else { return };
    // Halo CE's units have one hand for weapons.
    let primary_label = if cx.game == Some(GameId::HaloCe) { "Weapon" } else { "Primary" };
    let label_width = name_column_width(ui, [primary_label, "Secondary"], ui.available_width());
    let mut rows = CardRows::default();
    let hand = Hand { label: primary_label, label_width, salt: ("primary_weapon_picker", cx.key) };
    let held = cx.tab.object.weapon.as_deref();
    let primaries = cx.tab.object.permutation_memo.weapons.primaries(holds);
    if let Some(choice) = draw_hand(ui, &mut rows, &hand, &primaries, held)
        && !same_weapon(choice.as_deref(), held)
    {
        hold_primary(&mut cx.tab.object, holds, choice);
    }
    draw_held_regions(ui, cx, &object, 0, &mut rows);
    let secondaries = cx.tab.object.permutation_memo.weapons.secondaries(holds, cx.tab.object.weapon.as_deref());
    if secondaries.is_empty() {
        return;
    }
    let hand = Hand { label: "Secondary", label_width, salt: ("secondary_weapon_picker", cx.key) };
    let held = cx.tab.object.secondary_weapon.as_deref();
    if let Some(choice) = draw_hand(ui, &mut rows, &hand, &secondaries, held)
        && !same_weapon(choice.as_deref(), held)
    {
        cx.tab.object.secondary_weapon = choice;
    }
    draw_held_regions(ui, cx, &object, 1, &mut rows);
}

/// The regions of the weapon in a hand (`0` right, `1` left), by their own
/// names.
fn draw_held_regions(
    ui: &mut Ui,
    cx: &mut ObjectCardCx<'_, '_>,
    object: &std::sync::Arc<blam_sim::models::models::LoadedObject>,
    hand: usize,
    rows: &mut CardRows,
) {
    let shown = selection_shown(&cx.tab.object, object);
    if let Some((region, pick)) = draw_region_rows(ui, cx.key, &shown, shown.regions.held(hand), rows) {
        cx.tab.object.pick_region(&region, pick);
    }
}

/// Take `weapon` into the right hand (`None`: nothing). What the left hand
/// holds is let go unless the two are held together.
fn hold_primary(state: &mut ModelPreviewState, holds: &Arc<UnitHolds>, weapon: Option<String>) {
    let pairs = state.permutation_memo.weapons.secondaries(holds, weapon.as_deref());
    let second = state.secondary_weapon.take();
    state.secondary_weapon = second.filter(|second| pairs.iter().any(|pair| is_weapon(pair, second)));
    state.weapon = weapon;
}

fn is_weapon(weapon: &Equippable, path: &str) -> bool {
    same_path(&weapon.option.path, path)
}

fn same_weapon(one: Option<&str>, other: Option<&str>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => same_path(one, other),
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

fn same_path(a: &str, b: &str) -> bool {
    let normalize = |byte: u8| if byte == b'/' { b'\\' } else { byte.to_ascii_lowercase() };
    a.bytes().map(normalize).eq(b.bytes().map(normalize))
}

/// The row of one hand.
struct Hand<'a> {
    label: &'static str,
    label_width: f32,
    salt: (&'static str, &'a str),
}

/// A hand's row: its label and a dropdown of `weapons`, under a heading for
/// each class. `held` is the path of what it holds. What was picked: `None`
/// inside is an empty hand.
fn draw_hand(ui: &mut Ui, rows: &mut CardRows, hand: &Hand<'_>, weapons: &[Equippable], held: Option<&str>) -> Option<Option<String>> {
    rows.row(ui, |ui| {
        name_cell(ui, hand.label, hand.label_width);
        let popup_id = ui.make_persistent_id(hand.salt);
        let row_height = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
        let button = PickerButton {
            popup_id,
            label: held.map_or("None", tag_path::name),
            count: Some(weapons.len()),
            width: ui.available_width().max(60.0),
            foreground: text_dark(),
            enabled: true,
        };
        let search = PickerSearch {
            salt: "entry_search",
            hint: "search weapons…",
            max_height: LIST_HEIGHT,
            empty: "No weapons match.",
            clear_on_open: false,
        };
        // A list that is seen whole has nothing to search.
        let picked = picker_searchable_when(ui, button, search, scrolls(weapons, row_height), |ui, search| {
            let mut choice = None;
            let mut shown = 0;
            if search.matches_lower("none") {
                shown += 1;
                // At the top, so it never needs scrolling to.
                let row = ui.selectable_label(held.is_none(), "None");
                if search.pick(ui, &row, false) {
                    choice = Some(None);
                }
            }
            let mut class = "";
            for weapon in weapons.iter().filter(|weapon| matches(weapon, &search.query)) {
                shown += 1;
                if weapon.class != class {
                    class = &weapon.class;
                    ui.label(RichText::new(class).color(subtle_dark()));
                }
                let is_held = held.is_some_and(|held| is_weapon(weapon, held));
                let row = ui.selectable_label(is_held, tag_path::name(&weapon.option.path));
                if search.pick(ui, &row, is_held) {
                    choice = Some(Some(weapon.option.path.clone()));
                }
            }
            (choice, shown)
        });
        picked.choice
    })
}

/// Whether the list overflows its popup: `None`, a heading for each class, and
/// a row for each weapon.
fn scrolls(weapons: &[Equippable], row_height: f32) -> bool {
    let classes = weapons.chunk_by(|one, other| one.class == other.class).filter(|group| !group[0].class.is_empty()).count();
    (1 + classes + weapons.len()) as f32 * row_height > LIST_HEIGHT
}

/// A weapon's row survives a search for its own name or its class's.
fn matches(weapon: &Equippable, query: &str) -> bool {
    tag_path::name(&weapon.option.path).to_lowercase().contains(query) || weapon.class.to_lowercase().contains(query)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags_definitions::runtime::TagReference;

    fn weapon(path: &str, class: &str) -> Equippable {
        let option = TagReference { group: Some(u32::from_be_bytes(*b"weap")), path: path.to_owned() };
        Equippable { option, kind: String::new(), class: class.to_owned(), dual: false, only_dual: false }
    }

    #[test]
    fn a_search_finds_a_weapon_by_its_name_or_its_class() {
        let sword = weapon("objects\\weapons\\melee\\energy_blade\\energy_blade", "Sword");
        assert!(matches(&sword, "blade") && matches(&sword, "sword") && matches(&sword, ""));
        assert!(!matches(&sword, "melee"), "not by its folder");
    }

    /// The list has a search field only once it scrolls; a class's heading
    /// takes a row too, one without a name does not.
    #[test]
    fn a_list_that_is_seen_whole_does_not_scroll() {
        let rifles: Vec<Equippable> = (0..8).map(|at| weapon(&format!("rifle_{at}"), "rifle")).collect();
        let unnamed: Vec<Equippable> = (0..9).map(|at| weapon(&format!("rifle_{at}"), "")).collect();
        let row = LIST_HEIGHT / 10.0;
        assert!(!scrolls(&rifles, row));
        assert!(scrolls(&rifles, row + 1.0));
        assert!(!scrolls(&unnamed, row));
    }

    #[test]
    fn the_same_weapon_path_keeps_the_current_pairing() {
        assert!(same_weapon(Some("Weapons\\Rifle"), Some("weapons/rifle")));
        assert!(!same_weapon(Some("Weapons\\Rifle"), Some("weapons\\pistol")));
    }
}
