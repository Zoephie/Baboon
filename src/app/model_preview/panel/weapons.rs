//! The weapon pickers: what a unit holds, in either hand.

use crate::app::ui_kit::style::{subtle_dark, text_dark};
use super::rows::{CardRows, name_cell, name_column_width};
use super::variants::{draw_region_rows, weapon_region};
use crate::app::model_preview::{data::ModelPreviewData, state::ModelPreviewState};
use crate::app::ui_kit::picker::{PickerButton, PickerSearch, picker_searchable_when};
use eframe::egui;
use eframe::egui::{RichText, Ui};

pub(in crate::app::model_preview) const WEAPON_PICKER_HEIGHT: f32 = 300.0;

/// Whether the weapon list overflows its popup: `None`, a heading per class,
/// and a row per weapon.
pub(in crate::app::model_preview) fn weapon_picker_scrolls(
    weapons: &[&blam_sim::units::units::WeaponOption],
    row_height: f32,
) -> bool {
    let classes = weapons.chunk_by(|a, b| a.class == b.class).filter(|group| !group[0].class.is_empty()).count();
    (1 + classes + weapons.len()) as f32 * row_height > WEAPON_PICKER_HEIGHT
}

/// A weapon's row survives a search by its own name or its class's.
pub(in crate::app::model_preview) fn weapon_matches(
    weapon: &blam_sim::units::units::WeaponOption,
    query: &str,
) -> bool {
    weapon.name.to_lowercase().contains(query) || weapon.class.to_lowercase().contains(query)
}

/// A hand's pick in a weapon dropdown: empty, or the weapon at a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app::model_preview) enum HandPick {
    Empty,
    Weapon(String),
}

impl HandPick {
    /// The weapon's path, as the state's held weapons keep it: `None` for
    /// empty hands.
    pub(in crate::app::model_preview) fn into_path(self) -> Option<String> {
        match self {
            Self::Empty => None,
            Self::Weapon(path) => Some(path),
        }
    }
}

/// What a weapon dropdown did this frame.
pub(in crate::app::model_preview) struct WeaponPick {
    /// What was picked, if anything was.
    pub(in crate::app::model_preview) chosen: Option<HandPick>,
    /// Whether it opened, which is when its weapons are first listed.
    pub(in crate::app::model_preview) opened: bool,
}

/// A row of `label` and a dropdown of `weapons`, or of none yet, while
/// `None`: they are listed once it first opens. `held` is the held weapon's
/// path, shown by its tag's name until the list has its own. The search
/// shows only for a list that scrolls.
pub(in crate::app::model_preview) fn weapon_dropdown(
    ui: &mut Ui,
    rows: &mut CardRows,
    label: &str,
    label_width: f32,
    salt: (&str, &str),
    weapons: Option<&[&blam_sim::units::units::WeaponOption]>,
    held: Option<&str>,
) -> WeaponPick {
    let mut pick = WeaponPick { chosen: None, opened: false };
    let held_name = held.map_or("None", |path| {
        weapons
            .into_iter()
            .flatten()
            .find(|weapon| weapon.path == path)
            .map_or(crate::core::tag_path::name(path), |weapon| weapon.name.as_str())
    });
    rows.row(ui, |ui| {
        name_cell(ui, label, label_width);
        let popup_id = ui.make_persistent_id(salt);
        let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
        let width = ui.available_width().max(60.0);
        let row_height = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
        let searchable = weapons.is_some_and(|weapons| weapon_picker_scrolls(weapons, row_height));
        let picked = picker_searchable_when(
            ui,
            PickerButton {
                popup_id,
                label: held_name,
                count: weapons.map(<[_]>::len),
                width,
                foreground: text_dark(),
                enabled: true,
            },
            PickerSearch {
                salt: "entry_search",
                hint: "search weapons…",
                max_height: WEAPON_PICKER_HEIGHT,
                empty: "No weapons match.",
                clear_on_open: false,
            },
            searchable,
            |ui, search| {
                let Some(weapons) = weapons else {
                    ui.label(RichText::new("Listing weapons…").color(subtle_dark()));
                    return (None, 1);
                };
                let mut choice = None;
                let mut shown = 0;
                if search.matches_lower("none") {
                    shown += 1;
                    // At the top, so it never needs scrolling to.
                    let row = ui.selectable_label(held.is_none(), "None");
                    if search.pick(ui, &row, false) {
                        choice = Some(HandPick::Empty);
                    }
                }
                let mut class = None;
                for &weapon in weapons {
                    if !weapon_matches(weapon, &search.query) {
                        continue;
                    }
                    shown += 1;
                    if !weapon.class.is_empty() && class != Some(&weapon.class) {
                        class = Some(&weapon.class);
                        ui.label(RichText::new(&weapon.class).color(subtle_dark()));
                    }
                    let is_held = held == Some(weapon.path.as_str());
                    let row = ui.selectable_label(is_held, &weapon.name);
                    if search.pick(ui, &row, is_held) {
                        choice = Some(HandPick::Weapon(weapon.path.clone()));
                    }
                }
                (choice, shown)
            },
        );
        pick.opened = picked.response.clicked() && !open;
        pick.chosen = picked.choice;
    });
    pick
}

/// Note what should outlive the reload a weapon change or the Game Shaders
/// toggle makes.
pub(in crate::app::model_preview) fn carry_through_reload(
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
) {
    state.remember_selection();
    state.reload_carry = Some((data.geometry_id, state.region_selections.clone()));
}

/// A Halo 2 unit's two hands. The left only opens for what can pair, and
/// a primary that cannot pair empties it.
pub(in crate::app::model_preview) fn draw_unit_weapon_pickers(
    ui: &mut Ui,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
) {
    let Some(weapons) = data.weapons.as_ref().filter(|weapons| weapons.can_hold()) else {
        return;
    };
    let primaries = weapons.primaries();
    let mut rows = CardRows::default();
    let labels = ["Primary", "Secondary"];
    let label_width = name_column_width(ui, labels, ui.available_width());
    let salt = ("primary_weapon_picker", data.render_model_path.as_str());
    let held = state.weapon.clone();
    let pick = weapon_dropdown(
        ui,
        &mut rows,
        labels[0],
        label_width,
        salt,
        primaries.as_deref(),
        held.as_deref(),
    );
    if pick.opened && primaries.is_none() {
        state.list_weapons = true;
    }
    if let Some(choice) = pick.chosen.map(HandPick::into_path).filter(|choice| *choice != state.weapon) {
        carry_through_reload(data, state);
        let pairs = weapons.secondaries(choice.as_deref());
        if !pairs
            .iter()
            .any(|weapon| Some(&weapon.path) == state.secondary_weapon.as_ref())
        {
            state.secondary_weapon = None;
        }
        state.weapon = choice;
    }
    let primary = state.loaded.weapon.clone();
    draw_held_regions(ui, data, state, &mut rows, primary.as_deref());
    let secondaries = weapons.secondaries(state.weapon.as_deref());
    if secondaries.is_empty() {
        return;
    }
    let salt = ("secondary_weapon_picker", data.render_model_path.as_str());
    let held = state.secondary_weapon.clone();
    if let Some(choice) = weapon_dropdown(
        ui,
        &mut rows,
        labels[1],
        label_width,
        salt,
        Some(&secondaries),
        held.as_deref(),
    )
    .chosen
    .map(HandPick::into_path)
    .filter(|choice| *choice != state.secondary_weapon)
    {
        carry_through_reload(data, state);
        state.secondary_weapon = choice;
    }
    let secondary = state.loaded.secondary_weapon.clone();
    draw_held_regions(ui, data, state, &mut rows, secondary.as_deref());
}

/// The regions of the weapon at `path` the preview holds, as rows under its
/// dropdown, by their own names.
pub(in crate::app::model_preview) fn draw_held_regions(
    ui: &mut Ui,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    rows: &mut CardRows,
    path: Option<&str>,
) {
    let Some(path) = path else {
        return;
    };
    let weapon = crate::core::tag_path::name(path);
    let regions: Vec<(usize, &str)> = data
        .model
        .regions
        .iter()
        .enumerate()
        .filter_map(|(index, region)| Some((index, weapon_region(&region.name, weapon)?)))
        .collect();
    draw_region_rows(ui, data, state, rows, &regions);
}
