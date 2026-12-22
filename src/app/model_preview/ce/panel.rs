//! Halo CE's function labels and the controls for its sampled vehicle inputs.

use std::collections::HashMap;

use blam_render::render::render_world::WorldId;
use blam_sim::objects::object_functions::FunctionName;
use blam_sim::objects::object_functions::object_functions_halo1::{CE_EVENT_SCALES, CeObjectFunctions, OUTPUTS, struct_chain};
use blam_sim::objects::object_placement::ObjectIndex;
use blam_sim::tag_files::LoadedTag;
use eframe::egui::Ui;

use crate::app::model_preview::panel::{CardRows, name_cell, name_column_width, value_slider};
use crate::app::model_preview::state::ObjectInputsOfLoad;
use crate::app::ui_kit::button_icons::ButtonIcon;

pub(in crate::app) struct CePanelState {
    pub(in crate::app::model_preview) event_scales: [f32; 2],
    trigger: Option<TriggerPress>,
}

struct TriggerPress {
    world: WorldId,
    key: (ObjectIndex, usize),
    rate: f32,
}

impl CePanelState {
    pub(in crate::app::model_preview) fn fire(&mut self, world: WorldId, object: ObjectIndex, trigger: usize) {
        self.trigger = Some(TriggerPress { world, key: (object, trigger), rate: self.event_scales[0] });
    }

    pub(in crate::app::model_preview) fn fire_pending(&self, world: WorldId) -> bool {
        self.trigger.as_ref().is_some_and(|press| press.world == world)
    }

    pub(in crate::app::model_preview) fn reset_effects(&mut self) {
        self.trigger = None;
        self.event_scales = CE_EVENT_SCALES;
    }

    /// Feed a single simulation tick. A queued press names the weapon row of
    /// this world only; it cannot become a shot from a replacement weapon.
    pub(in crate::app::model_preview) fn take_trigger(&mut self, world: WorldId, ticks: bool) -> Option<((ObjectIndex, usize), f32)> {
        if !self.fire_pending(world) {
            self.trigger = None;
        }
        if ticks {
            self.trigger.take().map(|press| (press.key, press.rate))
        } else {
            None
        }
    }
}

impl Default for CePanelState {
    fn default() -> Self {
        Self { event_scales: CE_EVENT_SCALES, trigger: None }
    }
}

pub(in crate::app::model_preview) fn output_labels(tag: Option<&LoadedTag>) -> HashMap<FunctionName, String> {
    let Some(chain) = tag.and_then(|tag| struct_chain(tag)) else { return HashMap::new() };
    let Some(root) = chain.last() else { return HashMap::new() };
    OUTPUTS.into_iter().zip(root.elements("functions")).filter_map(|(name, row)| {
        let usage = row.read_string("usage")?;
        let usage = usage.trim();
        (!usage.is_empty()).then(|| (FunctionName::of(name), format!("{name}: {usage}")))
    }).collect()
}

pub(in crate::app::model_preview) fn is_output(option: &str) -> bool {
    OUTPUTS.iter().any(|output| output.eq_ignore_ascii_case(option))
}

pub(in crate::app::model_preview) fn draw_scales(ui: &mut Ui, rows: &mut CardRows, scales: &mut [f32; 2]) -> bool {
    let names = ["Scale A", "Scale B"];
    let width = name_column_width(ui, names, ui.available_width());
    let mut changed = false;
    for (name, scale) in names.into_iter().zip(scales) {
        changed |= rows.row(ui, |ui| {
            name_cell(ui, name, width);
            value_slider(ui, scale, true)
                .on_hover_text("Manual firing effects take these scales. Other authored events use zero for both.")
                .changed()
        });
    }
    changed
}

pub(in crate::app::model_preview) fn event_scale_names() -> [FunctionName; 2] {
    use std::sync::LazyLock;
    static NAMES: LazyLock<[FunctionName; 2]> = LazyLock::new(|| {
        ["baboon preview effect scale a", "baboon preview effect scale b"].map(FunctionName::of)
    });
    *NAMES
}

#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct VehicleInputs {
    power: FunctionName,
    engine: FunctionName,
}

impl VehicleInputs {
    /// CE `unit_export_function_values` (0x8D4620) and
    /// `vehicle_export_function_values` (0x8E2D40).
    pub(in crate::app::model_preview) fn of(functions: &CeObjectFunctions) -> Option<Self> {
        let power = FunctionName::of("driver seat power");
        let engine = FunctionName::of("engine hack");
        let reads = |name| functions.inputs.iter().any(|source| source.name() == Some(name));
        (reads(power) && reads(engine)).then_some(Self { power, engine })
    }

    pub(in crate::app::model_preview) fn changed(self, inputs: &ObjectInputsOfLoad) -> bool {
        use crate::app::model_preview::functions::input;
        [self.power, self.engine].into_iter().any(|name| input(inputs, ObjectIndex(0), name).is_some())
    }

    pub(in crate::app::model_preview) fn reset(self, inputs: &mut ObjectInputsOfLoad) {
        use crate::app::model_preview::functions::set_input;
        for name in [self.power, self.engine] {
            set_input(inputs, ObjectIndex(0), name, None);
        }
    }

    pub(in crate::app::model_preview) fn drive(self, inputs: &mut ObjectInputsOfLoad) {
        use crate::app::model_preview::functions::set_input;
        set_input(inputs, ObjectIndex(0), self.power, Some(1.0));
        set_input(inputs, ObjectIndex(0), self.engine, Some(0.5));
    }
}

pub(in crate::app::model_preview) fn draw_vehicle_simulation(
    ui: &mut Ui,
    vehicle: VehicleInputs,
    inputs: &mut ObjectInputsOfLoad,
    drawn: [f32; 2],
) {
    use crate::app::model_preview::functions::{input, set_input};
    use crate::app::ui_kit::button_icons::icon_text_button;

    let object = ObjectIndex(0);
    let mut rows = CardRows::default();
    rows.row(ui, |ui| {
        if icon_text_button(ui, ButtonIcon::Play, "Drive", true).clicked() {
            vehicle.drive(inputs);
            ui.ctx().request_repaint();
        }
        if ui.button("Release driver").clicked() {
            set_input(inputs, object, vehicle.power, Some(0.0));
            ui.ctx().request_repaint();
        }
    });
    let width = name_column_width(ui, ["Driver seat power", "Engine input"], ui.available_width());
    for ((name, label), fallback) in [(vehicle.power, "Driver seat power"), (vehicle.engine, "Engine input")].into_iter().zip(drawn) {
        let mut value = input(inputs, object, name).unwrap_or(fallback);
        if rows.row(ui, |ui| {
            name_cell(ui, label, width);
            value_slider(ui, &mut value, true).changed()
        }) {
            set_input(inputs, object, name, Some(value));
            ui.ctx().request_repaint();
        }
    }
    if !crate::app::audio::scene::enabled(ui.ctx()) {
        ui.weak("Enable Scene sound to hear the vehicle.");
    }
}

impl VehicleInputs {
    pub(in crate::app::model_preview) fn read(self, states: &blam_sim::objects::object_states::ObjectStates) -> [f32; 2] {
        [self.power, self.engine].map(|name| states.function(ObjectIndex(0), name).value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ce_trigger_waits_for_a_tick_and_is_consumed_once() {
        let mut panel = CePanelState::default();
        let world = WorldId::next();
        let object = ObjectIndex(2);
        panel.fire(world, object, 1);
        assert!(panel.take_trigger(world, false).is_none());
        assert_eq!(panel.take_trigger(world, true), Some(((object, 1), CE_EVENT_SCALES[0])));
        assert!(panel.take_trigger(world, true).is_none());
    }

    #[test]
    fn replacing_the_world_drops_a_press_for_its_old_weapon() {
        let mut panel = CePanelState::default();
        let world = WorldId::next();
        panel.fire(world, ObjectIndex(2), 0);
        assert!(panel.take_trigger(WorldId::next(), true).is_none());
        assert!(!panel.fire_pending(world));
    }
}
