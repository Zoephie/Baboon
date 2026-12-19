//! The Model Setup sidebar: a card per part of the object's setup, each
//! with a Reset in its header, and each shown only when the object has
//! something for it. A strip of tabs picks which part shows.

use crate::app::editor::fields::{BoxPart, draw_resettable_card};
use blam_sim::models::render_model_markers::ModelRegionSelection;
use crate::app::model_preview::{
    data::ModelPreviewData, state::{ModelPreviewState, SetupTab},
    selection::{compute_variant_selection, default_permutation, is_model_physics_overlay_region, reset_model_preview_selection},
    frame,
};
use super::rows::CardRows;
use super::setup::draw_scenario_setup;
use super::variants::{draw_variant_controls, draw_variant_selector};
use super::weapons::{carry_through_reload, draw_unit_weapon_pickers};
use crate::app::ui_kit::ButtonIcon;
use crate::app::ui_kit::dock::{RailIcon, RailTab};
use eframe::egui::Ui;

/// Which of the sidebar's sections the object has something for.
#[derive(Clone, Copy, Default)]
struct Sections {
    bsps: bool,
    decorators: bool,
    permutations: bool,
    materials: bool,
    weapons: bool,
    effects: bool,
    functions: bool,
    /// The object owns a scene sound world (its Scene Sound card).
    sound: bool,
}

impl Sections {
    /// The tabs for the sections there are, in the strip's order.
    fn tabs(self) -> Vec<RailTab<SetupTab>> {
        let model = if self.decorators {
            "Decorators"
        } else if self.bsps && !self.permutations {
            "Structure BSPs"
        } else {
            "Permutations"
        };
        [
            (self.bsps || self.decorators || self.permutations, SetupTab::Model, RailIcon::Tag(*b"mode"), model),
            (self.materials, SetupTab::Materials, RailIcon::Tag(*b"rmsh"), "Materials"),
            (self.weapons, SetupTab::Weapons, RailIcon::Tag(*b"weap"), "Weapons"),
            (self.effects, SetupTab::Effects, RailIcon::Tag(*b"effe"), "Effects"),
            (self.functions, SetupTab::Functions, RailIcon::Button(ButtonIcon::Function), "Object Functions"),
            (self.sound, SetupTab::Sound, RailIcon::Tag(*b"snd!"), "Scene Sound"),
        ]
        .into_iter()
        .filter(|(has, ..)| *has)
        .map(|(_, tab, icon, name)| RailTab { tab, icon, name })
        .collect()
    }
}

/// The tab the sidebar shows: `picked` when it is one of `tabs`, else the
/// first.
pub(in crate::app::model_preview) fn shown_tab(tabs: &[RailTab<SetupTab>], picked: SetupTab) -> SetupTab {
    if tabs.iter().any(|rail| rail.tab == picked) { picked } else { tabs.first().map_or(picked, |rail| rail.tab) }
}

/// What the object has for each section, with its effects' and functions'
/// names read: Game Shaders' alone (off, the load reads none).
fn sections(data: &ModelPreviewData, state: &ModelPreviewState, materials: bool, sound: bool, events: bool, sliders: bool) -> Sections {
    let own = crate::app::model_preview::panel::games::game_panel(data.model.game).object_controls;
    let shared_weapons = data.weapons.as_ref().is_some_and(|weapons| weapons.can_hold());
    let shaders = state.game_shaders;
    Sections {
        bsps: !data.scenario_bsps.is_empty(),
        decorators: data.model.decorators.is_some(),
        permutations: data.model.decorators.is_none() && has_permutations(data),
        materials: materials && names_materials(data),
        weapons: shared_weapons || (own.weapons.has)(data),
        effects: shaders && (events || (own.effects.has)(data)),
        functions: shaders && (sliders || (own.functions.has)(data)),
        sound,
    }
}

/// The sidebar's tabs while it is folded, its cards undrawn. The effect
/// events still settle, as they do with the cards drawn.
pub(in crate::app::model_preview) fn setup_tabs(
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    materials: bool,
    // The object owns a scene sound world: the Scene Sound tab shows.
    sound: bool,
) -> Vec<RailTab<SetupTab>> {
    let (events, sliders) = match data.object_functions.as_ref().filter(|_| state.game_shaders) {
        Some(functions) => {
            let shader_inputs = frame::shader_input_names(data, 0);
            let (events, sliders) = crate::app::model_preview::functions::function_names(functions, &shader_inputs);
            crate::app::model_preview::functions::settle_event_effects(&events, data.geometry_id, &mut state.function_inputs);
            (!events.is_empty(), !sliders.is_empty())
        }
        None => (false, false),
    };
    sections(data, state, materials, sound, events, sliders).tabs()
}

/// The sidebar's cards for `shown` (a tab's, or with `None` every one):
/// a scenario's BSPs, the permutations (with the variant picker and
/// `variant_actions` in its header), the materials, the weapons, and, with
/// Game Shaders on, the effects and the object's functions. A tab the
/// object has nothing for shows the first it has. The tabs there are.
pub(in crate::app::model_preview) fn draw_setup_body(
    ui: &mut Ui,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    // The game's materials are drawn: the Materials card shows.
    materials: bool,
    // The object owns a scene sound world: the Scene Sound tab shows (the
    // caller draws its card).
    sound: bool,
    shown: Option<SetupTab>,
    variant_actions: &mut dyn FnMut(&mut Ui, &mut ModelPreviewState),
) -> Vec<RailTab<SetupTab>> {
    let own = crate::app::model_preview::panel::games::game_panel(data.model.game).object_controls;
    let shader_inputs = frame::shader_input_names(data, 0);
    let (events, sliders) = match data.object_functions.as_ref().filter(|_| state.game_shaders) {
        Some(functions) => crate::app::model_preview::functions::function_names(functions, &shader_inputs),
        None => Default::default(),
    };
    let key = data.geometry_id;
    if state.game_shaders {
        crate::app::model_preview::functions::settle_event_effects(&events, key, &mut state.function_inputs);
    }
    let has = sections(data, state, materials, sound, !events.is_empty(), !sliders.is_empty());
    let tabs = has.tabs();
    // A picked tab the object has nothing for (Game Shaders turned off
    // under Effects) shows the first instead, and stays picked, to show
    // again when it's back.
    let shown = shown.map(|tab| shown_tab(&tabs, tab));
    let shows = |tab: SetupTab| shown.is_none_or(|shown| shown == tab);
    if shows(SetupTab::Model) {
        if has.bsps {
            let changed = !state.scenario_bsp_selection.is_empty();
            if setup_section(ui, "Structure BSPs", changed, |ui, part| {
                if part == BoxPart::Body {
                    draw_scenario_setup(ui, data, state);
                }
            }) {
                state.scenario_bsp_selection.clear();
            }
        }
        if has.decorators {
            super::decorators::draw_decorator_cards(ui, data, state);
        } else if has.permutations {
            let changed = permutations_changed(data, state);
            if setup_section(ui, "Permutations", changed, |ui, part| {
                if part == BoxPart::Body {
                    let mut rows = CardRows::default();
                    draw_variant_selector(ui, data, state, &mut rows, variant_actions);
                    draw_variant_controls(ui, data, state, &mut rows);
                }
            }) {
                reset_model_preview_selection(state, data, state.selected_variant);
            }
        }
    }
    draw_materials_card(ui, data, state, materials, shows(SetupTab::Materials));
    if has.weapons && shows(SetupTab::Weapons) {
        let changed = weapons_changed(state) || (own.weapons.changed)(data, state);
        if setup_section(ui, "Weapons", changed, |ui, part| {
            if part == BoxPart::Body {
                draw_unit_weapon_pickers(ui, data, state);
                if (own.weapons.has)(data) {
                    (own.weapons.draw)(ui, data, state);
                }
            }
        }) {
            reset_weapons(data, state);
            (own.weapons.reset)(data, state);
        }
    }
    if has.effects && shows(SetupTab::Effects) {
        let changed = held_inputs(state, key, &events)
            || state.shield_plays.contains_key(&key)
            || (own.effects.changed)(data, state);
        let mut pressed = Vec::new();
        if setup_section(ui, "Effects", changed, |ui, part| {
            if part == BoxPart::Body {
                let mut rows = CardRows::default();
                pressed = crate::app::model_preview::functions::draw_event_effects(
                    ui,
                    &mut rows,
                    &events,
                    key,
                    &mut state.function_inputs,
                );
                if (own.effects.has)(data) {
                    (own.effects.draw)(ui, data, state);
                }
            }
        }) {
            release_inputs(state, key, &events);
            state.shield_plays.remove(&key);
            (own.effects.reset)(data, state);
        }
        // A play of a shield effect runs the shield from now
        // (`functions::shield`).
        if let Some(rules) = data.shield.as_ref() {
            let now = frame::preview_clock(ui);
            for name in pressed {
                if let Some(play) = rules.play_of(name, now) {
                    state.shield_plays.insert(key, play);
                }
            }
        }
        // While the shield runs, the view keeps drawing.
        if let (Some(rules), Some(play)) = (data.shield.as_ref(), state.shield_plays.get(&key))
            && frame::preview_clock(ui) < play.at + rules.settles_after()
        {
            ui.ctx().request_repaint();
        }
    }
    if has.functions && shows(SetupTab::Functions) {
        let changed = held_inputs(state, key, &sliders) || (own.functions.changed)(data, state);
        if setup_section(ui, "Object Functions", changed, |ui, part| {
            if part != BoxPart::Body {
                return;
            }
            if let Some(functions) = data
                .object_functions
                .as_ref()
                .filter(|_| !sliders.is_empty())
            {
                // The viewport's own clock, so the card shows what the frame
                // draws however long the session has run.
                let time = frame::preview_clock(ui);
                let shielded = frame::shield_inputs(data, state, time);
                let values = frame::object_function_values(data, shielded.as_ref().unwrap_or(&state.function_inputs), time);
                crate::app::model_preview::functions::draw_function_controls(
                    ui,
                    functions,
                    &sliders,
                    key,
                    &mut state.function_inputs,
                    &values,
                    &shader_inputs,
                );
            }
            if (own.functions.has)(data) {
                (own.functions.draw)(ui, data, state);
            }
        }) {
            release_inputs(state, key, &sliders);
            (own.functions.reset)(data, state);
        }
    }
    tabs
}

/// Whether the model names any shader.
fn names_materials(data: &ModelPreviewData) -> bool {
    data.model.materials.iter().any(|material| !material.shader_path.trim().is_empty())
}

/// The Materials card: room for the Material Editor, which the tag pane
/// draws there once its own drawing is done. Shown, the editor is open;
/// hidden (another tab, or the sidebar folded), it lets go of the shaders
/// it holds that have no unsaved edits. Only for a game whose materials the
/// preview draws, and a model that names some.
fn draw_materials_card(ui: &mut Ui, data: &ModelPreviewData, state: &mut ModelPreviewState, materials: bool, shown: bool) {
    let live = ui.is_enabled();
    if !materials || !names_materials(data) {
        state.material_slot = None;
        if live {
            state.material_editor = None;
        }
        return;
    }
    if !shown {
        hide_materials(state, live);
        return;
    }
    let mut slot = None;
    crate::app::editor::fields::draw_foundation_card(ui, "Materials", ("model_setup_section", "Materials"), |ui, part| {
        if part == BoxPart::Body {
            // As tall as the editor drew last pass; its dropdown's height
            // before it has drawn.
            let height = state
                .material_content_height
                .unwrap_or(crate::app::model_preview::material_editor::MATERIAL_SLOT_PICKER_HEIGHT);
            let size = eframe::egui::vec2(ui.available_width(), height);
            let (rect, _) = ui.allocate_exact_size(size, eframe::egui::Sense::hover());
            slot = Some(crate::app::model_preview::material_editor::MaterialSlot {
                rect,
                clip: ui.clip_rect(),
                layer: ui.layer_id(),
                enabled: ui.is_enabled(),
            });
        }
    });
    state.material_slot = slot;
    // Still, while the model loads again: shown as it was, kept as it is.
    if live && state.material_editor.is_none() {
        state.material_editor = Some(state.material_editor_closed.take().unwrap_or_default());
    }
}

/// The Material Editor put away while its card doesn't show: kept as it
/// was, to show again when the card does.
pub(in crate::app::model_preview) fn hide_materials(state: &mut ModelPreviewState, live: bool) {
    state.material_slot = None;
    if !live {
        return;
    }
    if let Some(mut kept) = state.material_editor.take() {
        kept.hovered = None;
        kept.confirm_reset = None;
        state.material_editor_closed = Some(kept);
    }
}

/// A card titled `title`, boxed like a tag block, with a Reset at the
/// right of its header that is enabled when `changed`;
/// `contents` draws its other header controls and its body. Whether Reset
/// was pressed.
pub(in crate::app::model_preview) fn setup_section(
    ui: &mut Ui,
    title: &str,
    changed: bool,
    contents: impl FnMut(&mut Ui, BoxPart),
) -> bool {
    draw_resettable_card(ui, title, ("model_setup_section", title), changed, contents)
}

/// Whether any region shows in the Permutations section.
fn has_permutations(data: &ModelPreviewData) -> bool {
    data.model
        .regions
        .iter()
        .any(|region| !is_model_physics_overlay_region(data, region))
}

/// Whether any region is away from what the variant shown gives it.
pub(in crate::app::model_preview) fn permutations_changed(
    data: &ModelPreviewData,
    state: &ModelPreviewState,
) -> bool {
    let wanted = compute_variant_selection(data, state.selected_variant);
    data.model
        .regions
        .iter()
        .filter(|region| !is_model_physics_overlay_region(data, region))
        .any(|region| {
            // A region the panel has not drawn yet starts as it will be drawn.
            let live = state
                .region_selections
                .get(&region.name)
                .cloned()
                .unwrap_or_else(|| ModelRegionSelection {
                    enabled: !region.permutations.is_empty(),
                    permutation: default_permutation(region),
                });
            wanted.get(&region.name) != Some(&live)
        })
}

/// Whether the unit holds a weapon the panel gave it.
fn weapons_changed(state: &ModelPreviewState) -> bool {
    state.weapon.is_some() || state.secondary_weapon.is_some()
}

/// Empties both hands, carrying the selection through the reload.
fn reset_weapons(data: &ModelPreviewData, state: &mut ModelPreviewState) {
    if weapons_changed(state) {
        carry_through_reload(data, state);
        state.weapon = None;
        state.secondary_weapon = None;
    }
}

/// Whether the panel holds any of the object's inputs that a card shows as
/// `rows` (its event effects, or its sliders) off its rest. A name only an
/// earlier load read, carried through a reload, has no row and counts for
/// neither card, so a Reset is never lit for nothing the card shows.
pub(in crate::app::model_preview) fn held_inputs(state: &ModelPreviewState, key: u64, rows: &[&str]) -> bool {
    state.function_inputs.names_of(key).any(|name| rows.contains(&name))
}

/// Lets go of the inputs [`held_inputs`] finds.
pub(in crate::app::model_preview) fn release_inputs(state: &mut ModelPreviewState, key: u64, rows: &[&str]) {
    state.function_inputs.retain_of(key, |name| !rows.contains(&name));
}
