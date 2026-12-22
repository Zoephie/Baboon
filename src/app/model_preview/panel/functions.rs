//! The Model Setup sidebar: a card per part of the object's setup, each
//! collapsible with a Reset in its header, and each shown only when the
//! object has something for it.

use crate::app::editor::fields::{BoxPart, draw_resettable_box};
use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::state::ModelPreviewState;
use blam_sim::models::render_model_markers::ModelRegionSelection;
use crate::app::model_preview::selection::{
    ActiveVariant, compute_variant_selection, default_permutation_of, detect_active_variant,
};
use crate::app::model_preview::selection::is_model_physics_overlay_region;
use crate::app::model_preview::selection::reset_model_preview_selection;
use crate::app::model_preview::frame;
use super::rows::CardRows;
use super::setup::draw_scenario_setup;
use super::variants::{draw_variant_controls, draw_variant_selector};
use super::weapons::{carry_through_reload, draw_unit_weapon_pickers};
use eframe::egui::Ui;
use std::collections::HashMap;

type RegionSelections = HashMap<String, ModelRegionSelection>;

/// Variant definitions come from a load and overlay merges change `mesh_id`.
/// Live region selections are edited from several places, so reverse sync
/// checks the actual picks before reusing a result.
#[derive(Default)]
pub(in crate::app) struct PermutationMemo {
    defaults: Option<((u64, Option<usize>), RegionSelections)>,
    active: Option<ActivePermutation>,
}

struct ActivePermutation {
    key: (u64, Option<usize>),
    selections: RegionSelections,
    variant: ActiveVariant,
}

pub(super) fn active_variant(data: &ModelPreviewData, state: &mut ModelPreviewState) -> ActiveVariant {
    if super::frame_caches_off() {
        return detect_active_variant(data, state);
    }
    let key = (data.mesh_id, state.selected_variant);
    if let Some(active) = &state.permutation_memo.active
        && active.key == key
        && active.selections == state.region_selections
    {
        return active.variant;
    }
    let variant = detect_active_variant(data, state);
    state.permutation_memo.active = Some(ActivePermutation {
        key,
        selections: state.region_selections.clone(),
        variant,
    });
    variant
}

/// The sidebar's cards: a scenario's BSPs, the permutations (with the
/// variant picker and `variant_actions` in its header), the weapons, and,
/// with Game Shaders on, the effects and the object's functions.
pub(in crate::app::model_preview) fn draw_setup_body(
    ui: &mut Ui,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    // The game's materials are drawn: the Materials card shows.
    materials: bool,
    variant_actions: &mut dyn FnMut(&mut Ui, &mut ModelPreviewState),
) {
    let own = crate::app::model_preview::panel::games::game_panel(data.model.game).object_controls;
    if !data.scenario_bsps.is_empty() {
        let changed = !state.scenario_bsp_selection.is_empty();
        if setup_section(ui, "Structure BSPs", changed, |ui, part| {
            if part == BoxPart::Body {
                draw_scenario_setup(ui, data, state);
            }
        }) {
            state.scenario_bsp_selection.clear();
        }
    }
    // Keep the driving controls above the long vehicle permutation list.
    // They also drive scene sound when Game Shaders is off.
    if let Some(functions) = &data.ce.functions {
        crate::app::model_preview::ce::panel::draw_vehicle_simulation(ui, functions, data.geometry_id, &mut state.ce.function_inputs);
    }
    if let (Some(engine), Some(functions)) = (data.halo2_jeep, &data.object_functions) {
        super::vehicle::draw_halo2_jeep(ui, engine, functions, data.geometry_id, &mut state.function_inputs);
    }
    if let Some(engine) = &data.gen3_jeep {
        super::vehicle::draw_gen3_jeep(ui, engine, data, state);
    }
    if data.model.decorators.is_some() {
        super::decorators::draw_decorator_cards(ui, data, state);
    } else if has_permutations(data) {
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
    draw_materials_card(ui, data, state, materials);
    let shared_weapons = data
        .weapons
        .as_ref()
        .is_some_and(|weapons| weapons.can_hold());
    if shared_weapons || (own.weapons.has)(data) {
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
    if !state.game_shaders {
        return;
    }
    let mut shader_inputs = frame::shader_input_names(data, 0);
    // An engine export can be read only by sound. Enable its upstream
    // controls without changing the cached set used by the renderer.
    if (data.halo2_jeep.is_some() || data.gen3_jeep.is_some()) && !state.scene_sound.sent_functions.is_empty() {
        let mut readers = shader_inputs.to_vec();
        for (name, _) in &state.scene_sound.sent_functions {
            if !readers.contains(name) {
                readers.push(name.clone());
            }
        }
        shader_inputs = readers.into();
    }
    let (events, sliders) = data
        .object_functions
        .as_ref()
        .map(|functions| crate::app::model_preview::functions::function_names(functions, &shader_inputs))
        .unwrap_or_default();
    let key = data.geometry_id;
    crate::app::model_preview::functions::settle_event_effects(&events, key, &mut state.function_inputs);
    if !events.is_empty() || (own.effects.has)(data) {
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
    if !sliders.is_empty() || (own.functions.has)(data) {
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
}

/// The Materials card: room for the Material Editor, which the tag pane
/// draws there once its own drawing is done. Open, the editor is; closed,
/// it lets go of the shaders it holds that have no unsaved edits. Only for a
/// game whose materials the preview draws, and a model that names some.
fn draw_materials_card(ui: &mut Ui, data: &ModelPreviewData, state: &mut ModelPreviewState, materials: bool) {
    let live = ui.is_enabled();
    let names_some = data.model.materials.iter().any(|material| !material.shader_path.trim().is_empty());
    if !materials || !names_some {
        state.material_slot = None;
        if live {
            state.material_editor = None;
        }
        return;
    }
    let mut slot = None;
    let open = crate::app::editor::fields::draw_foundation_box_opened(
        ui,
        "Materials",
        ("model_setup_section", "Materials"),
        Some(state.material_editor.is_some()),
        |ui, part| {
            if part == BoxPart::Body {
                // As tall as the editor drew last pass; its dropdown's height
                // before it has drawn.
                let height = state
                    .material_content_height
                    .unwrap_or(crate::app::model_preview::material_editor::MATERIAL_SLOT_PICKER_HEIGHT);
                slot = Some(crate::app::editor::CardSlot::reserve(ui, height));
            }
        },
    );
    state.material_slot = slot;
    // Still, while the model loads again: shown as it was, kept as it is.
    // Closed, it is kept as it was, to show again when opened.
    if live {
        match (open, state.material_editor.is_some()) {
            (true, false) => {
                state.material_editor = Some(state.material_editor_closed.take().unwrap_or_default());
            }
            (false, true) => {
                let mut kept = state.material_editor.take();
                if let Some(kept) = kept.as_mut() {
                    kept.hovered = None;
                    kept.confirm_reset = None;
                }
                state.material_editor_closed = kept;
            }
            _ => {}
        }
    }
}

/// A card titled `title`, boxed like a tag block and open until collapsed,
/// with a Reset at the right of its header that is enabled when `changed`;
/// `contents` draws its other header controls and its body. Whether Reset
/// was pressed.
pub(in crate::app::model_preview) fn setup_section(
    ui: &mut Ui,
    title: &str,
    changed: bool,
    contents: impl FnMut(&mut Ui, BoxPart),
) -> bool {
    draw_resettable_box(ui, title, ("model_setup_section", title), changed, contents)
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
    state: &mut ModelPreviewState,
) -> bool {
    if super::frame_caches_off() {
        let wanted = compute_variant_selection(data, state.selected_variant);
        return picks_differ(data, &wanted, &state.region_selections);
    }
    let key = (data.mesh_id, state.selected_variant);
    let (cached_key, wanted) = state.permutation_memo.defaults.get_or_insert_with(|| {
        (key, compute_variant_selection(data, key.1))
    });
    if *cached_key != key {
        *cached_key = key;
        *wanted = compute_variant_selection(data, key.1);
    }
    picks_differ(data, wanted, &state.region_selections)
}

fn picks_differ(data: &ModelPreviewData, wanted: &RegionSelections, live: &RegionSelections) -> bool {
    data.model
        .regions
        .iter()
        .filter(|region| !is_model_physics_overlay_region(data, region))
        .any(|region| {
            // A region the panel has not drawn yet starts as it will be drawn.
            let Some(wanted) = wanted.get(&region.name) else {
                return true;
            };
            match live.get(&region.name) {
                Some(live) => wanted != live,
                None => wanted.enabled != !region.permutations.is_empty()
                    || wanted.permutation != default_permutation_of(region),
            }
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
