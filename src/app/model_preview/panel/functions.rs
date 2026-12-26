//! The cards of what an object draws with and does: its shaders (Materials),
//! the effects its events play (Effects) and the functions all of it reads
//! (Object Functions).

use std::cell::RefCell;
use std::sync::{Arc, Weak};

use blam_render::main::preview_load::LoadError;
use blam_render::render::render_world::{LevelAssets, WorldId};
use blam_sim::effects::effects::definition::{EffectTrigger, EventEffect};
use blam_sim::effects::effects::started::{EffectHost, RunId};
use blam_sim::models::models::LoadedObject;
use blam_sim::objects::object_attachments::Scales;
use blam_sim::objects::object_definitions::{ObjectModel, ObjectRole};
use blam_sim::objects::object_functions::object_functions_halo1::CE_EVENT_SCALES;
use blam_sim::objects::object_functions::{FunctionName, ShieldEvent, ShieldPlay};
use blam_sim::objects::object_markers::{Follow, MarkerAt, MarkerRule, MarkerUse};
use blam_sim::objects::object_placement::{LevelObjects, ObjectIndex};
use blam_sim::objects::object_states::ObjectStates;
use blam_sim::tag_files::Tags;
use blam_tags::game::GameId;
use blam_tags::math::matrix_math::IDENTITY_TRANSFORM;
use eframe::egui::{RichText, Ui};

use super::cards::{EVERY_GAME, ObjectCard, ObjectCardCx};
use super::games::draws_textures;
use super::rows::{CardRows, play_row};
use super::variants::SelectionMemo;
use crate::app::editor::CardSlot;
use crate::app::model_preview::ce::panel::{draw_scales, event_scale_names};
use crate::app::model_preview::functions::{
    FunctionRows, draw_function_rows, function_rows, functions_set, input, names_shaders_read, release_functions, set_input,
};
use crate::app::model_preview::load::job::{JobKind, LoadJob};
use crate::app::model_preview::material_editor::{MATERIAL_SLOT_PICKER_HEIGHT, editor_materials_of, read_slots, shaders_of_objects};
use crate::app::model_preview::next::host::sidebar::{CardDef, CardId, CardReset};
use crate::app::model_preview::state::ModelShading;
use crate::app::ui_kit::button_icons::{ButtonIcon, icon_text_button};
use crate::app::ui_kit::style::materials_warning_text;
use crate::core::tag_path;

/// What the object cards keep from one frame to the next. It goes with the
/// object's page.
#[derive(Default)]
pub(in crate::app) struct PermutationMemo {
    pub(super) selection: SelectionMemo,
    pub(super) decorators: super::decorators::DecoratorMemo,
    pub(super) weapons: super::weapons::WeaponMemo,
    found: RefCell<Option<Found>>,
    /// Effects played again while their switch was on: it is off since this
    /// second of the world, and comes on once a step has seen that.
    restarts: Vec<(ObjectIndex, FunctionName, f64)>,
    materials: MaterialsDrawn,
    played: Option<(WorldId, Vec<ManualRun>)>,
}

impl PermutationMemo {
    /// What the cards keep once another load lands: nothing, but what the
    /// last objects were found doing, which [`doing`] carries over to a load
    /// of the same objects (a level of detail) until its own reading answers.
    /// That reading of the old objects is dropped.
    pub(in crate::app) fn landed(&mut self) {
        let found = self.found.take().map(|found| Found { reader: None, ..found });
        *self = Self { found: RefCell::new(found), ..Self::default() };
    }
}

struct ManualRun {
    id: RunId,
    scaled: Option<ObjectIndex>,
}

// ------------------------------------------------ materials

/// Room for the Material Editor, which the tag pane draws there once its own
/// drawing is done. Open, the editor is; closed, it lets go of the shaders it
/// holds that have no unsaved edits. Only for a game whose materials the
/// preview draws, and an object that names some.
pub(super) const MATERIALS: ObjectCard = CardDef {
    id: CardId("materials"),
    title: "Materials",
    icon: ButtonIcon::MaterialsLookup,
    games: EVERY_GAME,
    needs_level: false,
    header: None,
    body: draw_materials,
    menu: None,
    reset: None,
    shown: Some(has_materials),
};

/// How far the Materials card is with an open editor.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum MaterialsDrawn {
    #[default]
    Not,
    /// The editor was opened from elsewhere, and the card has been asked for.
    AskedFor,
    Drawn,
}

/// Whether the object draws with any shader tag; or, with another shading
/// than Game Shaders, which may read none of them, whether it has a model or
/// a mesh naming shaders, so the card stays there to switch from.
fn has_materials(cx: &ObjectCardCx<'_, '_>) -> bool {
    draws_textures(cx.game)
        && cx.tab.shown().is_some_and(|shown| {
            if !editor_materials_of(shown).is_empty() {
                return true;
            }
            !cx.tab.object.game_shaders && shown.object.as_ref().is_some_and(|object| {
                object.objects.model_of(ObjectIndex(0)).is_some()
                    || object.mesh.as_ref().is_some_and(|mesh| mesh.materials.iter().any(|material| !material.shader_path.trim().is_empty()))
            })
        })
}

/// The editor follows the card, after the sidebar drew (`shown`: the card
/// drew, unfolded): closed with it, and kept as it was to show again; an
/// editor that something else opened opens the card. A still page (`ui`
/// disabled), while the model loads again, keeps both.
pub(super) fn follow_card(ui: &Ui, cx: &mut ObjectCardCx<'_, '_>, shown: bool) {
    if !ui.is_enabled() || shown {
        return;
    }
    let state = &mut cx.tab.object;
    match (state.material_editor.is_some(), state.permutation_memo.materials) {
        (false, _) => state.permutation_memo.materials = MaterialsDrawn::Not,
        (true, MaterialsDrawn::Not) => {
            state.permutation_memo.materials = MaterialsDrawn::AskedFor;
            state.sidebar.reveal = Some(MATERIALS.id);
            ui.ctx().request_repaint();
        }
        (true, MaterialsDrawn::AskedFor) => {}
        (true, MaterialsDrawn::Drawn) => {
            let mut closed = state.material_editor.take();
            if let Some(closed) = &mut closed {
                closed.hovered = None;
                closed.confirm_reset = None;
            }
            state.material_editor_closed = closed;
            state.material_slot = None;
            state.permutation_memo.materials = MaterialsDrawn::Not;
        }
    }
}

fn draw_materials(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    if !cx.tab.object.game_shaders {
        draw_shading_note(ui, cx);
        if cx.tab.shown().is_none_or(|shown| editor_materials_of(shown).is_empty()) {
            cx.tab.object.material_slot = None;
            return;
        }
        ui.add_space(6.0);
    }
    let waiting = cx.tags.zip(cx.tab.shown()).is_some_and(|(tags, shown)| !read_slots(ui.ctx(), shown, tags));
    let state = &mut cx.tab.object;
    if ui.is_enabled() {
        if state.material_editor.is_none() {
            state.material_editor = Some(state.material_editor_closed.take().unwrap_or_default());
        }
        state.permutation_memo.materials = MaterialsDrawn::Drawn;
    }
    if waiting {
        ui.weak("Reading material slots…");
        return;
    }
    // As tall as the editor drew last pass; its dropdown's height before it
    // has drawn.
    let height = state.material_content_height.unwrap_or(MATERIAL_SLOT_PICKER_HEIGHT);
    state.material_slot = Some(CardSlot::reserve(ui, height));
}

/// Over the card while the preview draws without the game's shaders: a note
/// saying so, and a button to switch to them. With no shaders listed, the
/// card is this alone.
fn draw_shading_note(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    ui.label(
        RichText::new("Switch to Game Shaders to see this object's shaders, and your changes to them, as the game draws them.")
            .color(materials_warning_text()),
    );
    ui.add_space(4.0);
    if icon_text_button(ui, ButtonIcon::MaterialsLookup, "Use Game Shaders", ui.is_enabled()).clicked() {
        cx.prefs.shading = ModelShading::GameShaders;
        cx.tab.object.set_shading(ModelShading::GameShaders);
    }
}

// ------------------------------------------------ what the objects do

/// What the Effects and Object Functions cards show of a load.
#[derive(Clone)]
struct Doing {
    effects: Arc<[EffectRow]>,
    triggers: Arc<[TriggerRow]>,
    equipment: Arc<[(ObjectIndex, String)]>,
    functions: Arc<[FunctionRows]>,
}

struct TriggerRow {
    object: ObjectIndex,
    trigger: usize,
    label: String,
}

/// An effect that something an object does plays.
struct EffectRow {
    object: ObjectIndex,
    label: String,
    effect: EventEffect,
    start: EffectStart,
}

/// How a Play button starts an effect.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EffectStart {
    /// It is one of the shield's: the shield plays, which makes it.
    Shield(ShieldEvent),
    /// By its switch, a function that is on until Reset: what loops goes on
    /// till then.
    Switch,
    /// Each press makes another, at the scales the card gives. Halo CE's.
    ByHand,
}

/// [`Doing`] of the world on show.
struct Found {
    object: Weak<LoadedObject>,
    assets: Weak<LevelAssets>,
    /// The definition of each of the object's objects, by index.
    definitions: Vec<Option<String>>,
    doing: Doing,
    reader: Option<LoadJob<Doing>>,
}

/// The definition of each object of `objects`, by index.
fn definitions_of(objects: &LevelObjects) -> Vec<Option<String>> {
    objects.iter().map(|(object, _)| objects.definition_of(object).map(|definition| definition.tag.path.to_ascii_lowercase())).collect()
}

/// Whether `objects` are made of the definitions `found` was read from: a
/// load of other details of the same objects (a level of detail, say), whose
/// events play the same effects. Its own reading replaces them all the same.
fn same_definitions(found: &Found, objects: &LevelObjects) -> bool {
    found.definitions == definitions_of(objects)
}

/// What the objects on show do, found once for their load. Which functions
/// their shaders read is found by a job: until it is back all may be read.
/// `None` with Game Shaders off, when nothing is drawn that a function or an
/// effect changes.
fn doing(cx: &ObjectCardCx<'_, '_>) -> Option<Doing> {
    let state = &cx.tab.object;
    if !state.loaded_with.as_ref().map_or(state.game_shaders, |loaded| loaded.options.game_shaders) {
        return None;
    }
    let shown = cx.tab.shown()?;
    let object = shown.object.as_ref()?;
    let assets = &shown.world.assets;
    let mut memo = state.permutation_memo.found.borrow_mut();
    let of_object = |found: &Found| found.object.as_ptr() == Arc::as_ptr(object);
    let mut found = match memo.take() {
        Some(found) if of_object(&found) && found.assets.as_ptr() == Arc::as_ptr(assets) => found,
        last => {
            // Another load of the same objects keeps their effects on show
            // until its own are read: the card does not go and come back.
            let carried = last.as_ref().filter(|last| same_definitions(last, &object.objects)).map(|last| Arc::clone(&last.doing.effects));
            let doing = last.filter(of_object).map(|last| last.doing).unwrap_or_else(|| Doing {
                effects: carried.unwrap_or_default(),
                triggers: trigger_rows(&object.objects).into(),
                equipment: equipment_rows(&object.objects).into(),
                functions: function_rows(object, None, None).into(),
            });
            let reader = cx.tags.map(|kit| {
                let (kit, shaders) = (kit.clone(), shaders_of_objects(&shown.world));
                let loaded = Arc::clone(object);
                let triggers = Arc::clone(&doing.triggers);
                let equipment = Arc::clone(&doing.equipment);
                LoadJob::start(&cx.ctx, JobKind::Small, true, move |job| {
                    let tags = kit.tags();
                    let read = names_shaders_read(&shaders, &tags, &job.cancel);
                    if job.cancel.is_set() {
                        return Err(LoadError::Cancelled);
                    }
                    Ok(Doing {
                        effects: effect_rows(&loaded.objects, &tags).into(),
                        triggers,
                        equipment,
                        functions: function_rows(&loaded, Some(&read), Some(&tags)).into(),
                    })
                })
            });
            Found { object: Arc::downgrade(object), assets: Arc::downgrade(assets), definitions: definitions_of(&object.objects), doing, reader }
        }
    };
    if let Some(answer) = found.reader.as_mut().and_then(LoadJob::poll) {
        found.reader = None;
        if let Ok(doing) = answer {
            found.doing = doing;
        }
    }
    let doing = found.doing.clone();
    *memo = Some(found);
    Some(doing)
}

fn equipment_rows(objects: &LevelObjects) -> Vec<(ObjectIndex, String)> {
    objects.iter().filter_map(|(object, _)| {
        let definition = objects.definition_of(object)?;
        let ObjectRole::Equipment(_) = &definition.role else { return None };
        Some((object, format!("Use {}", tag_path::name(&definition.tag.path))))
    }).collect()
}

fn trigger_rows(objects: &LevelObjects) -> Vec<TriggerRow> {
    if objects.game != GameId::HaloCe {
        return Vec::new();
    }
    let mut rows = Vec::new();
    for (object, _) in objects.iter() {
        let Some(definition) = objects.definition_of(object) else { continue };
        let ObjectRole::Weapon(weapon) = &definition.role else { continue };
        for (trigger, name) in (0..weapon.triggers.len()).zip(["primary trigger", "secondary trigger"]) {
            let label = if object == ObjectIndex(0) {
                format!("Fire {name}")
            } else {
                format!("Fire {}: {name}", tag_path::name(&definition.tag.path))
            };
            rows.push(TriggerRow { object, trigger, label });
        }
    }
    rows
}

/// The effects of every object of a load, those of the opened one by their
/// own names.
fn effect_rows(objects: &LevelObjects, tags: &Tags) -> Vec<EffectRow> {
    let mut rows = Vec::new();
    for (object, _) in objects.iter() {
        let Some(definition) = objects.definition_of(object) else { continue };
        for effect in definition.effects.events(tags).iter() {
            let label = if object == ObjectIndex(0) {
                effect.name.clone()
            } else {
                format!("{}: {}", tag_path::name(&definition.tag.path), effect.name)
            };
            let shield = match effect.trigger {
                EffectTrigger::Shield(event) => {
                    let own = definition.shield.as_ref().and_then(|shield| shield.effect(event));
                    own.is_some_and(|own| own.path.eq_ignore_ascii_case(&effect.effect.path)).then_some(event)
                }
                EffectTrigger::Attachment
                | EffectTrigger::Fire { .. }
                | EffectTrigger::Melee
                | EffectTrigger::Equipment
                | EffectTrigger::Device(_)
                | EffectTrigger::Death
                | EffectTrigger::Named => None,
            };
            let start = match shield {
                Some(event) => EffectStart::Shield(event),
                None if objects.game == GameId::HaloCe => EffectStart::ByHand,
                None => EffectStart::Switch,
            };
            rows.push(EffectRow { object, label, effect: effect.clone(), start });
        }
    }
    rows
}

// ------------------------------------------------ effects

pub(super) const EFFECTS: ObjectCard = CardDef {
    id: CardId("effects"),
    title: "Effects",
    icon: ButtonIcon::Play,
    games: EVERY_GAME,
    needs_level: false,
    header: Some(settle_effects),
    body: draw_effects,
    menu: None,
    reset: Some(CardReset { changed: effects_played, reset: stop_effects }),
    shown: Some(has_effects),
};

fn has_effects(cx: &ObjectCardCx<'_, '_>) -> bool {
    doing(cx).is_some_and(|doing| !doing.effects.is_empty() || !doing.triggers.is_empty() || !doing.equipment.is_empty())
}

/// Switches on again what was switched off to be played anew, and lets go of
/// the triggers that have fired. Whether the card is open or not, or a press
/// would hold an effect off or a trigger down.
fn settle_effects(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    let Some(time) = cx.states().map(ObjectStates::time) else { return };
    let state = &mut cx.tab.object;
    let inputs = &mut state.inputs;
    state.permutation_memo.restarts.retain(|(object, switch, off_since)| {
        let waits = time == *off_since;
        if !waits {
            set_input(inputs, *object, *switch, Some(1.0));
            ui.ctx().request_repaint();
        }
        waits
    });
    let mut played = state.permutation_memo.played.take();
    if let Some(shown) = state.shown()
        && let Some((id, runs)) = &mut played
        && *id == shown.world.id
    {
        let mut ended = Vec::new();
        runs.retain(|run| {
            let active = shown.world.sim.effects.started.get(run.id).is_some_and(|effect| effect.ended.is_none());
            if !active {
                ended.extend(run.scaled);
            }
            active
        });
        for object in ended.into_iter().filter(|object| !runs.iter().any(|run| run.scaled == Some(*object))) {
            set_event_scales(&mut state.inputs, object, None);
        }
        state.permutation_memo.played = played;
    }
}

fn draw_effects(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    let (Some(doing), Some(time)) = (doing(cx), cx.states().map(ObjectStates::time)) else { return };
    let mut rows = CardRows::default();
    let given = !doing.triggers.is_empty() || doing.effects.iter().any(|row| row.start == EffectStart::ByHand);
    if given {
        let Some(world) = cx.tab.shown().map(|shown| shown.world.id) else { return };
        let state = &mut cx.tab.object;
        if draw_scales(ui, &mut rows, &mut state.ce.event_scales)
            && let Some((at, runs)) = &state.permutation_memo.played
            && *at == world
        {
            for object in runs.iter().filter_map(|run| run.scaled) {
                set_event_scales(&mut state.inputs, object, Some(state.ce.event_scales));
            }
        }
        for row in doing.triggers.iter() {
            if play_row(ui, &mut rows, ButtonIcon::Play, &row.label, "Fire this trigger once") {
                state.ce.fire(world, row.object, row.trigger);
                ui.ctx().request_repaint();
            }
        }
    }
    for row in doing.effects.iter() {
        if play_row(ui, &mut rows, ButtonIcon::Play, &row.label, "Play this effect") {
            play(cx, row, time);
            ui.ctx().request_repaint();
        }
    }
    use crate::app::ui_kit::checkbox::CheckboxUi as _;
    for (object, label) in doing.equipment.iter() {
        let mut in_use = cx.tab.object.inputs.equipment.contains(object);
        if rows.row(ui, |ui| ui.baboon_checkbox(&mut in_use, label).changed()) {
            if in_use {
                cx.tab.object.inputs.equipment.insert(*object);
            } else {
                cx.tab.object.inputs.equipment.remove(object);
            }
            ui.ctx().request_repaint();
        }
    }
}

fn play(cx: &mut ObjectCardCx<'_, '_>, row: &EffectRow, time: f64) {
    let state = &mut cx.tab.object;
    match row.start {
        EffectStart::Shield(kind) => {
            state.inputs.shields.insert(row.object, ShieldPlay { kind, at: time });
        }
        EffectStart::Switch => {
            // It starts when its switch comes on. One that is on has to be
            // seen off first.
            let switch = row.effect.function;
            if input(&state.inputs, row.object, switch).is_none() {
                set_input(&mut state.inputs, row.object, switch, Some(1.0));
            } else {
                set_input(&mut state.inputs, row.object, switch, None);
                state.permutation_memo.restarts.push((row.object, switch, time));
            }
        }
        EffectStart::ByHand => {
            let firing = matches!(row.effect.trigger, EffectTrigger::Fire { .. });
            let zero = FunctionName::of("zero");
            let [primary, secondary] = if firing { event_scale_names() } else { [zero; 2] };
            let scales = Scales { primary, secondary };
            let Some(shown) = state.shown_mut() else { return };
            let host = EffectHost::Object(marker_or_origin(shown.world.objects.objects(), row.object, &row.effect.marker));
            let world = shown.world.id;
            if let Some(id) = shown.world.sim.effects.started.play(&row.effect.effect, host, row.effect.trigger, scales, time) {
                if firing {
                    set_event_scales(&mut state.inputs, row.object, Some(state.ce.event_scales));
                }
                let played = &mut state.permutation_memo.played;
                if played.as_ref().is_none_or(|(id, _)| *id != world) {
                    *played = Some((world, Vec::new()));
                }
                if let Some((_, runs)) = played {
                    runs.push(ManualRun { id, scaled: firing.then_some(row.object) });
                }
            }
        }
    }
}

fn set_event_scales(
    inputs: &mut crate::app::model_preview::state::ObjectInputsOfLoad,
    object: ObjectIndex,
    scales: Option<[f32; 2]>,
) {
    for (index, name) in event_scale_names().into_iter().enumerate() {
        set_input(inputs, object, name, scales.map(|scales| scales[index]));
    }
}

/// The first marker of `name` on `object`; its origin without one.
fn marker_or_origin(objects: &LevelObjects, object: ObjectIndex, name: &str) -> MarkerAt {
    let permutations = objects.get(object).map(|object| &*object.permutations).unwrap_or_default();
    let without = ObjectModel::default();
    let model = objects.model_of(object).map_or(&without, |model| &**model);
    let found = model.find(object, name, permutations, MarkerRule::of(objects.game, MarkerUse::EffectLocation)).into_iter().next();
    found.unwrap_or(MarkerAt { object, marker: None, node: 0, local: IDENTITY_TRANSFORM, follow: Follow::Node })
}

/// Whether the card holds or runs something: a switch, a shield, an effect
/// that is not through, a trigger, or scales of its own.
fn effects_played(cx: &ObjectCardCx<'_, '_>) -> bool {
    let state = &cx.tab.object;
    let Some(doing) = doing(cx) else { return false };
    let held = |row: &EffectRow| match row.start {
        EffectStart::Shield(_) => state.inputs.shields.contains_key(&row.object),
        EffectStart::Switch => input(&state.inputs, row.object, row.effect.function).is_some(),
        EffectStart::ByHand => false,
    };
    doing.effects.iter().any(held)
        || !state.inputs.equipment.is_empty()
        || !state.permutation_memo.restarts.is_empty()
        || cx.tab.shown().is_some_and(|shown| state.ce.fire_pending(shown.world.id))
        || state.ce.event_scales != CE_EVENT_SCALES
        || state.permutation_memo.played.as_ref().is_some_and(|(_, runs)| !runs.is_empty())
}

fn stop_effects(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    let (Some(doing), Some(time)) = (doing(cx), cx.states().map(ObjectStates::time)) else { return };
    let state = &mut cx.tab.object;
    for row in doing.effects.iter() {
        match row.start {
            EffectStart::Shield(_) => {
                state.inputs.shields.remove(&row.object);
            }
            EffectStart::Switch => set_input(&mut state.inputs, row.object, row.effect.function, None),
            EffectStart::ByHand => {}
        }
    }
    state.permutation_memo.restarts.clear();
    state.inputs.equipment.clear();
    state.ce.reset_effects();
    let played = state.permutation_memo.played.take();
    if let (Some(shown), Some((world, runs))) = (state.shown_mut(), played)
        && shown.world.id == world
    {
        for run in &runs {
            shown.world.sim.effects.started.stop(run.id, time);
        }
        for object in runs.into_iter().filter_map(|run| run.scaled) {
            set_event_scales(&mut state.inputs, object, None);
        }
    }
    ui.ctx().request_repaint();
}

// ------------------------------------------------ functions

pub(super) const OBJECT_FUNCTIONS: ObjectCard = CardDef {
    id: CardId("object_functions"),
    title: "Object Functions",
    icon: ButtonIcon::Function,
    games: EVERY_GAME,
    needs_level: false,
    header: None,
    body: draw_functions,
    menu: None,
    reset: Some(CardReset { changed: sets_functions, reset: reset_functions }),
    shown: Some(has_functions),
};

fn has_functions(cx: &ObjectCardCx<'_, '_>) -> bool {
    doing(cx).is_some_and(|doing| !doing.functions.is_empty())
}

fn sets_functions(cx: &ObjectCardCx<'_, '_>) -> bool {
    doing(cx).is_some_and(|doing| functions_set(&cx.tab.object.inputs, &doing.functions))
}

fn reset_functions(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    if let Some(doing) = doing(cx) {
        release_functions(&mut cx.tab.object.inputs, &doing.functions);
        ui.ctx().request_repaint();
    }
}

fn draw_functions(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    let Some(doing) = doing(cx) else { return };
    // Out of the page while the drawn values are read from it.
    let mut inputs = std::mem::take(&mut cx.tab.object.inputs);
    if let Some(states) = cx.states() {
        draw_function_rows(ui, states, &mut inputs, &doing.functions);
    }
    cx.tab.object.inputs = inputs;
}
