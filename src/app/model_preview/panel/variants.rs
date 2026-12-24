//! The Permutations card: the variant an object shows, the permutations picked
//! over it, and the actions that write a variant into the tag.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Weak};

use blam_sim::models::models::{LoadedObject, ModelVariant};
use blam_sim::models::render_model_markers::ModelRegionSelection;
use blam_sim::objects::object_placement::ObjectIndex;
use eframe::egui;
use eframe::egui::Ui;

use super::cards::{EVERY_GAME, ObjectCard, ObjectCardCx};
use super::rows::{CardRows, name_cell, name_column_width};
use crate::app::editor::{BlockConfirm, FieldEditContext};
use crate::app::model_preview::data::Offered;
use crate::app::model_preview::frame::object_feed::{PickedKind, picked_objects, picked_sheets};
use blam_sim::objects::object_attachments::CarriedSource;
use crate::app::model_preview::next::host::sidebar::{CardDef, CardId, CardReset};
use crate::app::model_preview::state::ModelPreviewState;
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu, icon_button, icon_text_button, icon_text_dropdown_button};
use crate::app::ui_kit::checkbox::CheckboxUi as _;
use crate::app::ui_kit::picker::{PickerButton, PickerSearch, searchable_picker};
use crate::app::ui_kit::style::{ICON_BUTTON_SIZE, text_dark};
use crate::app::ui_kit::wheel::{combo_scroll_next_index, dropdown_wheel_step};
use crate::core::document::ops::{BlockEdit, ModelVariantOp, ModelVariantRegionChoice};

/// What the object is made of. A decorator set's types have a card of their
/// own.
pub(super) const PERMUTATIONS: ObjectCard = CardDef {
    id: CardId("permutations"),
    title: "Permutations",
    icon: ButtonIcon::Model,
    games: EVERY_GAME,
    default_open: true,
    needs_level: false,
    header: None,
    body: draw_permutations,
    menu: None,
    reset: Some(CardReset { changed: permutations_changed, reset: reset_permutations }),
    shown: Some(has_permutations),
};

fn has_permutations(cx: &ObjectCardCx<'_, '_>) -> bool {
    !super::decorators::is_decorator_set(cx)
        && cx.loaded().is_some_and(|object| {
            let regions = &selection_shown(&cx.tab.object, object).regions;
            !regions.own.is_empty() || !regions.attached.is_empty() || !regions.sheets.is_empty()
        })
}

/// Whether any region is away from what the variant shown gives it.
fn permutations_changed(cx: &ObjectCardCx<'_, '_>) -> bool {
    cx.loaded().is_some_and(|object| selection_shown(&cx.tab.object, object).changed)
}

fn reset_permutations(_: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    let Some(selected) = cx.loaded().map(|object| selection_shown(&cx.tab.object, object).selected) else { return };
    cx.tab.object.pick_variant(selected);
}

fn draw_permutations(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    let Some(object) = cx.loaded().cloned() else { return };
    let shown = selection_shown(&cx.tab.object, &object);
    let mut rows = CardRows::default();
    draw_variant_selector(ui, cx, &object, &shown, &mut rows);
    let own = draw_region_rows(ui, cx.key, &shown, &shown.regions.own, &mut rows);
    let attached = draw_region_rows(ui, cx.key, &shown, &shown.regions.attached, &mut rows);
    let sheets = draw_region_rows(ui, cx.key, &shown, &shown.regions.sheets, &mut rows);
    if let Some((region, pick)) = own.or(attached).or(sheets) {
        cx.tab.object.pick_region(&region, pick);
    }
}

// ------------------------------------------------ what is selected

/// A region that a card has a row for.
pub(super) struct RegionRow {
    /// What its pick is kept by: the region's name, for a held weapon's or an
    /// attached child's under that object's name.
    key: String,
    /// What the row calls it.
    name: String,
    permutations: Vec<String>,
    /// How it is drawn with nothing picked.
    given: ModelRegionSelection,
}

/// The regions of an opened object, of what is in its hands and of what its
/// variant attaches.
#[derive(Default)]
pub(super) struct RegionRows {
    own: Vec<RegionRow>,
    held: [Vec<RegionRow>; 2],
    /// Of the children that the variant attaches.
    attached: Vec<RegionRow>,
    /// The cloth sheets these wear, each a row of its own with one
    /// permutation: whether it is drawn.
    sheets: Vec<RegionRow>,
}

impl RegionRows {
    fn of(object: &LoadedObject) -> Self {
        let root = ObjectIndex(0);
        let mut own = rows_of_model(object, root, None);
        if own.is_empty()
            && let Some(mesh) = &object.mesh
        {
            let regions = mesh.regions.iter();
            own = regions
                .map(|region| {
                    let first = first_permutation(&region.permutations);
                    RegionRow {
                        key: region.name.clone(),
                        name: region.name.clone(),
                        permutations: region.permutations.clone(),
                        given: ModelRegionSelection { enabled: true, permutation: first },
                    }
                })
                .collect();
        }
        let mut held: [Vec<RegionRow>; 2] = Default::default();
        let mut attached = Vec::new();
        for picked in picked_objects(&object.objects) {
            let rows = rows_of_model(object, picked.index, Some(picked.name.as_str()));
            match picked.kind {
                PickedKind::Held(hand) => {
                    if let Some(slot) = held.get_mut(hand) {
                        *slot = rows;
                    }
                }
                // Under the child's name, as the object's own regions are
                // in the same list.
                PickedKind::Attached => attached.extend(rows.into_iter().map(|row| RegionRow { name: row.key.clone(), ..row })),
            }
        }
        // A sheet the object was made without (its markers not drawn) has
        // no row.
        let worn = |wearer: ObjectIndex, sheet: u16| {
            object.carried.cloths.iter().any(|cloth| cloth.at.object == wearer && cloth.source == CarriedSource::Widget { index: sheet })
        };
        let sheets = picked_sheets(&object.objects)
            .into_iter()
            .filter(|sheet| worn(sheet.object, sheet.sheet))
            .map(|sheet| RegionRow {
                key: sheet.key,
                name: sheet.name,
                permutations: vec![SHEET.to_owned()],
                given: ModelRegionSelection { enabled: true, permutation: SHEET.to_owned() },
            })
            .collect();
        Self { own, held, attached, sheets }
    }

    /// The rows of what the hand (`0` right, `1` left) holds.
    pub(super) fn held(&self, hand: usize) -> &[RegionRow] {
        self.held.get(hand).map_or(&[], Vec::as_slice)
    }
}

/// The one permutation of a sheet's row.
const SHEET: &str = "cloth";

/// A row for each region of the model of object `of`, kept under `weapon`'s
/// name (a held weapon's or an attached child's).
fn rows_of_model(object: &LoadedObject, of: ObjectIndex, weapon: Option<&str>) -> Vec<RegionRow> {
    let (Some(model), Some(drawn)) = (object.objects.model_of(of), object.objects.get(of)) else { return Vec::new() };
    let drawn = drawn.permutations.iter().copied().chain(std::iter::repeat(None));
    let regions = model.regions.iter().zip(drawn);
    regions
        .map(|(region, drawn)| {
            let permutations: Vec<String> = region.permutations.iter().map(|permutation| permutation.name.clone()).collect();
            let drawn = drawn.and_then(|index| permutations.get(usize::from(index)).cloned());
            RegionRow {
                key: weapon.map_or_else(|| region.name.clone(), |weapon| format!("{weapon}: {}", region.name)),
                name: region.name.clone(),
                given: ModelRegionSelection {
                    enabled: drawn.is_some(),
                    permutation: drawn.unwrap_or_else(|| first_permutation(&permutations)),
                },
                permutations,
            }
        })
        .collect()
}

/// What a hidden region shows once it is shown: an ordinary permutation, as a
/// name starting `~` keeps one out of the game's choosing.
fn first_permutation(permutations: &[String]) -> String {
    let ordinary = permutations.iter().find(|name| !name.starts_with('~'));
    ordinary.or(permutations.first()).cloned().unwrap_or_default()
}

/// Which variant the permutations picked are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ActiveVariant {
    /// `<None>`: the base selection, no variant.
    Base,
    /// The variant at this index.
    Variant(usize),
    /// No variant's: "(custom)".
    Custom,
}

impl ActiveVariant {
    /// The variant `choice` names: none for the base selection.
    fn of(choice: Option<usize>) -> Self {
        choice.map_or(Self::Base, Self::Variant)
    }

    /// The choice it is, as `selected_variant` holds it; none when custom.
    fn choice(self) -> Option<Option<usize>> {
        match self {
            Self::Base => Some(None),
            Self::Variant(index) => Some(Some(index)),
            Self::Custom => None,
        }
    }
}

/// The selection as the cards show it.
pub(super) struct SelectionShown {
    pub(super) regions: Arc<RegionRows>,
    /// The variant selected.
    selected: Option<usize>,
    /// The variant that `picks` are.
    active: ActiveVariant,
    picks: HashMap<String, ModelRegionSelection>,
    /// A region is away from what the selected variant gives it.
    changed: bool,
}

impl SelectionShown {
    fn pick<'a>(&'a self, row: &'a RegionRow) -> &'a ModelRegionSelection {
        self.picks.get(&row.key).unwrap_or(&row.given)
    }

    /// The permutation of each region that draws one, for writing a variant.
    fn variant_regions(&self) -> Vec<ModelVariantRegionChoice> {
        let drawn = self.regions.own.iter().map(|row| (row, self.pick(row)));
        drawn
            .filter(|(row, pick)| pick.enabled && !pick.permutation.is_empty() && row.permutations.contains(&pick.permutation))
            .map(|(row, pick)| ModelVariantRegionChoice { region_name: row.name.clone(), permutation_name: pick.permutation.clone() })
            .collect()
    }
}

/// What a [`SelectionShown`] was worked out of. The picks are changed from
/// several places, so they are compared themselves.
struct SelectionFrom {
    object: Weak<LoadedObject>,
    selected: Option<usize>,
    picks: HashMap<String, ModelRegionSelection>,
    waiting: (Option<String>, Option<HashMap<String, ModelRegionSelection>>),
}

impl SelectionFrom {
    fn holds(&self, state: &ModelPreviewState, object: &Arc<LoadedObject>) -> bool {
        self.object.as_ptr() == Arc::as_ptr(object)
            && self.selected == state.selected_variant
            && self.picks == state.region_selections
            && self.waiting.0 == state.next_picks.variant
            && self.waiting.1 == state.next_picks.regions
    }
}

/// The last [`selection_shown`], worked out again when something of it changed.
#[derive(Default)]
pub(super) struct SelectionMemo(RefCell<Option<(SelectionFrom, Arc<SelectionShown>)>>);

/// What `state` selects of `object`. A pick that waits for the object's
/// missing parts already counts: the cards show what was picked, the picture
/// what is there.
pub(super) fn selection_shown(state: &ModelPreviewState, object: &Arc<LoadedObject>) -> Arc<SelectionShown> {
    let mut memo = state.permutation_memo.selection.0.borrow_mut();
    let same_object = memo.as_ref().filter(|(from, _)| from.object.as_ptr() == Arc::as_ptr(object));
    let regions = same_object.map(|(_, shown)| Arc::clone(&shown.regions));
    if let Some((from, shown)) = &*memo
        && from.holds(state, object)
    {
        return Arc::clone(shown);
    }
    let offered = Offered::by(object);
    let waiting = (state.next_picks.variant.clone(), state.next_picks.regions.clone());
    let (selected, mut picks) = match &waiting.0 {
        Some(name) => {
            let selected = offered.variant_named(name);
            (selected, offered.selection(selected))
        }
        None => (state.selected_variant, state.region_selections.clone()),
    };
    picks.extend(waiting.1.iter().flatten().map(|(region, pick)| (region.clone(), pick.clone())));
    let regions = regions.unwrap_or_else(|| Arc::new(RegionRows::of(object)));
    let mut made_with = regions.held.iter().flatten().chain(&regions.attached).chain(&regions.sheets);
    let held_changed = made_with.any(|row| picks.get(&row.key).is_some_and(|pick| *pick != row.given));
    let shown = Arc::new(SelectionShown {
        selected,
        active: active_variant(selected, variants_of(object).len(), |choice| gives(&offered.selection(choice), &picks)),
        changed: held_changed || !gives(&offered.selection(selected), &picks),
        regions,
        picks,
    });
    let from = SelectionFrom {
        object: Arc::downgrade(object),
        selected: state.selected_variant,
        picks: state.region_selections.clone(),
        waiting,
    };
    *memo = Some((from, Arc::clone(&shown)));
    shown
}

fn variants_of(object: &LoadedObject) -> &[ModelVariant] {
    object.objects.definition_of(ObjectIndex(0)).map_or(&[], |definition| &definition.variants)
}

/// Whether `picks` are what a variant gives the model's regions, whatever is
/// picked of what is in the hands. A region that nobody has picked yet is as
/// it is given.
fn gives(given: &HashMap<String, ModelRegionSelection>, picks: &HashMap<String, ModelRegionSelection>) -> bool {
    given.iter().all(|(region, given)| picks.get(region).is_none_or(|pick| pick == given))
}

/// Which of an object's `count` variants the picks match. The selected one is
/// asked first, so that an exact match stays put, then the base selection.
fn active_variant(selected: Option<usize>, count: usize, matches: impl Fn(Option<usize>) -> bool) -> ActiveVariant {
    let others = std::iter::once(None).chain((0..count).map(Some)).filter(|choice| *choice != selected);
    std::iter::once(selected).chain(others).find(|choice| matches(*choice)).map_or(ActiveVariant::Custom, ActiveVariant::of)
}

// ------------------------------------------------ the regions

/// A row for each of `regions`: whether it draws, its name in a shared column,
/// and its permutations between arrows that step through them. What was picked,
/// by the region's key.
pub(super) fn draw_region_rows(
    ui: &mut Ui,
    page: &str,
    shown: &SelectionShown,
    regions: &[RegionRow],
    rows: &mut CardRows,
) -> Option<(String, ModelRegionSelection)> {
    let row_width = ui.available_width().max(1.0);
    // Past the checkbox: the names share a column, which gives way first in
    // a narrow card, leaving the checkbox, the arrows and some of the picker.
    let fixed = 2.0 * ICON_BUTTON_SIZE.x + 20.0 + 4.0 * 6.0 + 60.0;
    let name_width =
        name_column_width(ui, regions.iter().map(|region| region.name.as_str()), row_width).min((row_width - fixed).max(30.0));
    let mut picked = None;
    for region in regions {
        let selection = shown.pick(region);
        let current = region.permutations.iter().position(|permutation| *permutation == selection.permutation);
        let count = region.permutations.len();
        rows.row(ui, |ui| {
            let mut enabled = selection.enabled;
            if ui.baboon_checkbox(&mut enabled, "").changed() {
                picked = Some((region.key.clone(), ModelRegionSelection { enabled, permutation: selection.permutation.clone() }));
            }
            name_cell(ui, &region.name, name_width);
            let mut stepped = None;
            if icon_button(ui, ButtonIcon::Left, "Previous permutation", current.is_some_and(|at| at > 0), text_dark()).clicked() {
                stepped = current.and_then(|at| at.checked_sub(1));
            }
            let arrow = ICON_BUTTON_SIZE.x + ui.spacing().item_spacing.x;
            let width = (ui.available_width() - arrow).max(40.0);
            let salt = (page, region.key.as_str());
            let (choice, wheeled) =
                draw_permutation_picker(ui, salt, &selection.permutation, current, &region.permutations, width);
            let has_next = current.map_or(count > 0, |at| at + 1 < count);
            if icon_button(ui, ButtonIcon::Right, "Next permutation", has_next, text_dark()).clicked() {
                stepped = Some(current.map_or(0, |at| at + 1));
            }
            let stepped = stepped.or(wheeled).and_then(|next| region.permutations.get(next).cloned());
            if let Some(permutation) = choice.or(stepped) {
                picked = Some((region.key.clone(), ModelRegionSelection { enabled: true, permutation }));
            }
        });
    }
    picked
}

/// A region's permutations as the app's searchable dropdown: the chosen
/// permutation, if one was picked, and the index a wheel turn over the closed
/// button steps to (none at the end of the list, which leaves the wheel to
/// the panel).
fn draw_permutation_picker(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    selected: &str,
    current: Option<usize>,
    permutations: &[String],
    width: f32,
) -> (Option<String>, Option<usize>) {
    let popup_id = ui.make_persistent_id(("model_preview_permutation", salt));
    let picked = searchable_picker(
        ui,
        PickerButton {
            popup_id,
            label: selected,
            count: Some(permutations.len()),
            width,
            foreground: text_dark(),
            enabled: !permutations.is_empty(),
        },
        PickerSearch {
            salt: "entry_search",
            hint: "search permutations…",
            max_height: 300.0,
            empty: "No permutations match.",
            clear_on_open: false,
        },
        |ui, rows| {
            let mut choice = None;
            let mut shown = 0;
            for permutation in permutations {
                if !rows.matches(permutation) {
                    continue;
                }
                shown += 1;
                let current = permutation == selected;
                let row = ui.selectable_label(current, permutation);
                if rows.pick(ui, &row, current) {
                    choice = Some(permutation.clone());
                }
            }
            (choice, shown)
        },
    );
    let (choice, response, popup_open) = (picked.choice, picked.response, picked.popup_open);
    let wheeled = dropdown_wheel_step(ui, &response, popup_open, |delta| {
        combo_scroll_next_index(current.unwrap_or(0), permutations.len(), delta)
    });
    (choice, wheeled)
}

/// Search variants without losing the `<None>` reset or wheel navigation:
/// the variant picked, if one was, and the one a wheel turn over the closed
/// button steps to. Either is [`ActiveVariant::Base`] or
/// [`ActiveVariant::Variant`], never custom.
fn draw_variant_picker(
    ui: &mut Ui,
    page: &str,
    selected_label: &str,
    variants: &[ModelVariant],
    selected: Option<usize>,
    width: f32,
) -> (Option<ActiveVariant>, Option<ActiveVariant>) {
    let popup_id = ui.make_persistent_id(("model_preview_variant", page));
    let picked = searchable_picker(
        ui,
        PickerButton {
            popup_id,
            label: selected_label,
            count: Some(variants.len()),
            width,
            foreground: text_dark(),
            enabled: true,
        },
        PickerSearch {
            salt: "entry_search",
            hint: "search variants…",
            max_height: 300.0,
            empty: "No variants match.",
            clear_on_open: false,
        },
        |ui, rows| {
            let mut choice = None;
            let mut shown = 0;
            if rows.matches_lower("<none>") {
                shown += 1;
                // The reset row sits at the top, so it never needs scrolling to.
                let row = ui.selectable_label(selected.is_none(), "<None>");
                if rows.pick(ui, &row, false) {
                    choice = Some(ActiveVariant::Base);
                }
            }
            for (index, variant) in variants.iter().enumerate() {
                let label = format!("{index}. {}", variant.name);
                if !rows.matches(&label) {
                    continue;
                }
                shown += 1;
                let row = ui.selectable_label(selected == Some(index), label);
                if rows.pick(ui, &row, selected == Some(index)) {
                    choice = Some(ActiveVariant::Variant(index));
                }
            }
            (choice, shown)
        },
    );
    let (choice, response, popup_open) = (picked.choice, picked.response, picked.popup_open);
    // Entry 0 is "no variant", so variant i sits at i + 1.
    let current = selected.map_or(0, |index| index + 1);
    let wheeled = dropdown_wheel_step(ui, &response, popup_open, |delta| {
        combo_scroll_next_index(current, variants.len() + 1, delta).map(|next| ActiveVariant::of(next.checked_sub(1)))
    });
    (choice, wheeled)
}

// ------------------------------------------------ the variant

/// The card's first row: the variant between arrows that step through them,
/// and Save and Delete at the row's right end.
fn draw_variant_selector(
    ui: &mut Ui,
    cx: &mut ObjectCardCx<'_, '_>,
    object: &LoadedObject,
    shown: &SelectionShown,
    rows: &mut CardRows,
) {
    let variants = variants_of(object);
    // Permutations picked by hand that come to be a variant's select it, so
    // that Update and Delete are for the variant shown. Not from a still page:
    // its variants are the old model's.
    let waits = cx.tab.object.next_picks.variant.is_some() || cx.tab.object.next_picks.regions.is_some();
    if let Some(choice) = shown.active.choice()
        && ui.is_enabled()
        && !waits
    {
        cx.tab.object.selected_variant = choice;
    }
    let selected = shown.active.choice().unwrap_or(shown.selected);
    let can_write = cx.tab.rows_ready() && cx.edit.editable;
    let has_actions = holds_variants(cx.entry.group_tag);
    rows.row(ui, |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if has_actions {
                draw_variant_actions(ui, &mut cx.tab.object, cx.edit, variants, selected, shown, can_write);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if let Some(choice) = draw_variant_stepper(ui, cx.key, variants, selected, shown.active) {
                    cx.tab.object.pick_variant(choice);
                }
            });
        });
    });
}

/// Whether a page of group `group_tag` holds the variants it shows, so that
/// Save, Update and Delete have a block to write: only a `.model` does. An
/// object shows its `.model`'s variants but holds none.
fn holds_variants(group_tag: u32) -> bool {
    group_tag == u32::from_be_bytes(*b"hlmt")
}

/// The variant picker between its arrows, filling the width it is given. What
/// was picked: `Some(None)` is the base selection.
fn draw_variant_stepper(
    ui: &mut Ui,
    page: &str,
    variants: &[ModelVariant],
    selected: Option<usize>,
    active: ActiveVariant,
) -> Option<Option<usize>> {
    let mut picked = None;
    let previous = selected.and_then(|index| index.checked_sub(1));
    if icon_button(ui, ButtonIcon::Left, "Previous variant", previous.is_some(), text_dark()).clicked() {
        picked = Some(previous);
    }
    let named = |index: usize| variants.get(index).map(|variant| format!("{index}. {}", variant.name));
    let label = match active {
        ActiveVariant::Base => None,
        ActiveVariant::Variant(index) => named(index),
        ActiveVariant::Custom => Some("(custom)".to_owned()),
    };
    let label = label.as_deref().unwrap_or("<None>");
    let arrow = ICON_BUTTON_SIZE.x + ui.spacing().item_spacing.x;
    let width = (ui.available_width() - arrow).max(100.0);
    let (choice, wheeled) = draw_variant_picker(ui, page, label, variants, selected, width);
    picked = choice.or(wheeled).and_then(ActiveVariant::choice).or(picked);
    let next = selected.map_or(0, |index| index + 1);
    if icon_button(ui, ButtonIcon::Right, "Next variant", next < variants.len(), text_dark()).clicked() {
        picked = Some(Some(next));
    }
    picked
}

/// Delete and Save, drawn right to left from the row's end.
fn draw_variant_actions(
    ui: &mut Ui,
    state: &mut ModelPreviewState,
    edit: &mut FieldEditContext<'_>,
    variants: &[ModelVariant],
    selected: Option<usize>,
    shown: &SelectionShown,
    can_write: bool,
) {
    // Icon-only, so the variant picker keeps its room in a narrow sidebar.
    let can_delete = can_write && selected.is_some();
    let delete = icon_button(ui, ButtonIcon::Garbage, "Delete selected variant", can_delete, text_dark()).clicked();
    if let Some(index) = selected.filter(|_| delete) {
        edit.out.block_confirm = Some(BlockConfirm {
            opened_at: None,
            kit: None,
            tag_key: edit.tag_key.to_owned(),
            path: "variants".to_owned(),
            kind: BlockEdit::Delete(index),
            message: format!("Delete element {index} of {} from this block?", variants.len()),
            confirm_label: "Delete".to_owned(),
        });
    }
    // Where the row is too narrow for Save's label beside a readable
    // variant picker, Save is its icon and arrow alone.
    let compact = ui.available_width() < COMPACT_SAVE_BELOW;
    let save = icon_text_dropdown_button(ui, ButtonIcon::Save, if compact { "" } else { "Save" }, |ui| {
        ui.set_min_width(240.0);
        ui.label("New Variant Name");
        ui.add_enabled(
            can_write,
            crate::app::ui_kit::singleline_text_edit(&mut state.new_variant_name).desired_width(220.0),
        );
        let regions = shown.variant_regions();
        let name = new_variant_name(&state.new_variant_name, variants);
        let can_create = can_write && name.is_some() && !regions.is_empty();
        let create = icon_text_button(ui, ButtonIcon::Add, "Save as New Variant", can_create)
            .on_hover_text("Create a .model variant using the visible region selections.")
            .clicked();
        if let Some(name) = name.filter(|_| create) {
            state.next_picks.variant = Some(name.clone());
            edit.ops.model_variant_ops.push(ModelVariantOp::Create { name, regions: regions.clone() });
            state.new_variant_name.clear();
            close_menu(ui);
        }
        let can_update = can_write && selected.is_some() && !regions.is_empty();
        let update = ui
            .add_enabled(can_update, egui::Button::new("Update Selected Variant"))
            .on_hover_text("Replace the selected variant's region permutations.")
            .clicked();
        if let Some(variant_index) = selected.filter(|_| update) {
            edit.ops.model_variant_ops.push(ModelVariantOp::Update { variant_index, regions });
            close_menu(ui);
        }
    });
    if compact {
        save.response.on_hover_text("Save variant");
    }
}

/// The room left of Delete below which Save drops its label: Save's own
/// width, the variant arrows, and some 170 points of picker.
const COMPACT_SAVE_BELOW: f32 = 320.0;

/// The name a new variant is saved under: `typed`, unless it is empty or a
/// variant has it.
fn new_variant_name(typed: &str, variants: &[ModelVariant]) -> Option<String> {
    let name = typed.trim();
    let taken = variants.iter().any(|variant| variant.name.eq_ignore_ascii_case(name));
    (!name.is_empty() && !taken).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ui_kit::style::{foundation_fonts, foundation_style};
    use eframe::egui::Vec2;

    /// The flag's sheet has a row of its own beside the model's regions, named
    /// as each game names the tag (Reach's with `.cloth`), with Game Shaders
    /// on and off alike; it is no region a variant writes.
    #[test]
    fn a_worn_sheet_has_a_row_of_its_own() {
        use blam_sim::tag_files::object_load::{ObjectLoadSettings, load_object};
        use blam_tags::game::GameId;
        use blam_tags_definitions::runtime::TagReference;
        for (game, name) in [(GameId::HaloReach, "flag.cloth"), (GameId::Halo3, "flag")] {
            let Some(kit) = blam_sim::tag_files::test_kits::kit(game) else { continue };
            let tag = TagReference { group: Some(u32::from_be_bytes(*b"weap")), path: "objects\\weapons\\multiplayer\\flag\\flag".to_owned() };
            for game_shaders in [true, false] {
                let settings = ObjectLoadSettings { game_shaders, ..ObjectLoadSettings::default() };
                let object = load_object(&tag, &settings, &kit.tags()).expect("the flag");
                let rows = RegionRows::of(&object);
                let names: Vec<&str> = rows.sheets.iter().map(|row| row.name.as_str()).collect();
                assert_eq!(names, [name], "{game:?}, game shaders {game_shaders}");
                assert_eq!(rows.sheets[0].permutations, [SHEET]);
                assert!(rows.own.iter().all(|row| row.key != rows.sheets[0].key), "{game:?}: a sheet's key is no region's");
            }
        }
    }

    /// The selected variant stays while the picks are its own, though another
    /// gives the same; picks that are no variant's are custom.
    #[test]
    fn picks_are_the_selected_variant_s_first_then_the_base_then_any_other() {
        let matching = |all: &'static [Option<usize>]| move |choice: Option<usize>| all.contains(&choice);
        assert_eq!(active_variant(Some(1), 3, matching(&[None, Some(0), Some(1)])), ActiveVariant::Variant(1));
        assert_eq!(active_variant(Some(1), 3, matching(&[None, Some(0)])), ActiveVariant::Base);
        assert_eq!(active_variant(None, 3, matching(&[Some(2)])), ActiveVariant::Variant(2));
        assert_eq!(active_variant(Some(1), 3, matching(&[])), ActiveVariant::Custom);
    }

    /// An object page shows its `.model`'s variants but has no variants block
    /// to write them to, so only a `.model` page has the variant actions.
    #[test]
    fn only_a_model_page_writes_variants() {
        assert!(holds_variants(u32::from_be_bytes(*b"hlmt")));
        for group in [*b"bipd", *b"vehi", *b"weap", *b"scen", *b"mode", *b"mod2"] {
            assert!(!holds_variants(u32::from_be_bytes(group)));
        }
    }

    /// Picks are a variant's when they agree with what selecting it gives on every region of the model: a different permutation or a
    /// region shown or hidden otherwise is not, a region nobody picked yet is as given, and a pick of a held object's region (keyed
    /// by the object) is not the model's to compare.
    #[test]
    fn a_selection_matches_a_variant_as_its_built_selection_does() {
        let of = |rows: &[(&str, bool, &str)]| {
            rows.iter()
                .map(|(region, enabled, permutation)| {
                    ((*region).to_owned(), ModelRegionSelection { enabled: *enabled, permutation: (*permutation).to_owned() })
                })
                .collect::<HashMap<_, _>>()
        };
        let burnt = of(&[("body", true, "burnt"), ("head", true, "helmet")]);
        let damaged = of(&[("body", true, "damaged"), ("head", false, "helmet")]);
        assert!(gives(&burnt, &burnt));
        assert!(!gives(&burnt, &damaged) && !gives(&damaged, &burnt));

        let mut hidden = burnt.clone();
        hidden.get_mut("body").expect("picked").enabled = false;
        assert!(!gives(&burnt, &hidden), "a region hidden by hand");

        assert!(gives(&burnt, &of(&[("body", true, "burnt")])), "the head is as given");
        assert!(!gives(&damaged, &of(&[("body", true, "burnt")])));

        let mut held = burnt.clone();
        held.insert("weapon barrel".to_owned(), ModelRegionSelection { enabled: true, permutation: "base".to_owned() });
        assert!(gives(&burnt, &held), "what the hands hold is not the model's");
    }

    #[test]
    fn a_new_variant_needs_a_name_of_its_own() {
        let variants = [ModelVariant { name: "Major".to_owned(), ..Default::default() }];
        assert_eq!(new_variant_name("  minor ", &variants), Some("minor".to_owned()));
        assert_eq!(new_variant_name("major", &variants), None);
        assert_eq!(new_variant_name("  ", &variants), None);
    }

    #[test]
    fn variant_picker_filters_and_preserves_none_and_original_indices() {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        ctx.set_global_style(foundation_style());
        let variants = ["minor", "major", "special veteran"]
            .into_iter()
            .map(|name| ModelVariant { name: name.to_owned(), ..Default::default() })
            .collect::<Vec<_>>();
        let frame = |events| {
            let mut result = None;
            let mut popup_id = None;
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1000.0, 800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        popup_id = Some(ui.make_persistent_id(("model_preview_variant", "test")));
                        result = Some(draw_variant_picker(
                            ui,
                            "test",
                            "0. minor",
                            &variants,
                            Some(0),
                            150.0,
                        ));
                    });
                },
            );
            (result.unwrap().0, output, popup_id.unwrap())
        };
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(Vec::new());
        let pos = egui::pos2(70.0, 18.0);
        frame(vec![egui::Event::PointerMoved(pos), pointer(pos, true)]);
        frame(vec![pointer(pos, false)]);
        frame(Vec::new());
        let (_, output, popup_id) = frame(vec![egui::Event::Text("VETERAN".to_owned())]);
        let row_pos = |output: &egui::FullOutput, text: &str| {
            output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(shape) if shape.galley.text() == text => {
                        Some(shape.pos + shape.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("picker row")
        };
        let pos = row_pos(&output, "2. special veteran");
        frame(vec![egui::Event::PointerMoved(pos), pointer(pos, true)]);
        assert_eq!(frame(vec![pointer(pos, false)]).0, Some(ActiveVariant::Variant(2)));
        ctx.data_mut(|data| data.insert_temp(popup_id.with("entry_search"), String::new()));
        egui::Popup::open_id(&ctx, popup_id);
        frame(Vec::new());
        let (_, output, _) = frame(Vec::new());
        let pos = row_pos(&output, "<None>");
        frame(vec![egui::Event::PointerMoved(pos), pointer(pos, true)]);
        assert_eq!(frame(vec![pointer(pos, false)]).0, Some(ActiveVariant::Base));
    }
}
