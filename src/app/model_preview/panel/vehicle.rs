//! Standalone vehicle controls share the model's editable function inputs.

use blam_sim::objects::function_exports_halo2::Halo2JeepEngine;
use blam_sim::objects::object_functions::{FunctionInputs, ObjectFunctions};
use blam_sim::game::world_clock::WorldClock;
use blam_sim::units::vehicle_type_human_jeep::{FakeAudioSpeed, JeepDrive, JeepEngine, JeepExports};
use eframe::egui::{Slider, Ui};

use super::{CardRows, name_cell, name_column_width, setup_section};
use crate::app::editor::fields::BoxPart;
use crate::app::ui_kit::railed_slider;
use crate::app::model_preview::{data::ModelPreviewData, state::ModelPreviewState, viewport::request_moving_frame};

#[derive(Clone, Copy)]
pub(in crate::app) struct JeepSimulation {
    pub(in crate::app::model_preview) geometry: u64,
    /// The geometry a reload carried it from, whose page shows it until the
    /// new one has settled.
    carried_from: Option<u64>,
    pub(super) drive: JeepDrive,
    clock: WorldClock,
    last_pass: u64,
}

impl JeepSimulation {
    fn advance(&mut self, engine: &JeepEngine, pass: u64, dt: f64) {
        if self.last_pass == pass {
            return;
        }
        self.last_pass = pass;
        let step = self.clock.accept(dt, 0.1);
        self.drive.advance(step.ticks(), self.clock.tick_rate());
        if let Some(speed) = engine.audio_speed {
            speed.advance(&mut self.drive, step.ticks());
        }
    }

    fn moving(&self, engine: &JeepEngine) -> bool {
        self.drive.shift_counter.is_some() || (engine.audio_speed.is_some_and(FakeAudioSpeed::runs)
            && (self.drive.fake_audio_speed > 0.0 || self.drive.rtpc_audio_speed > 0.0 || self.drive.velocity != [0.0; 3]))
    }

    fn publish(&self, engine: &JeepEngine, inputs: &mut FunctionInputs) {
        inputs.set_jeep(self.geometry, Some(engine.sample(self.drive, self.clock.tick_rate())));
    }
}

/// Keeps the simulation of the load of `from` for `data`, a reload of the
/// same vehicle: sampled again, since the reload may have read an edited
/// engine. Without a jeep engine in `data` it goes with the old geometry.
pub(in crate::app::model_preview) fn carry_jeep(state: &mut ModelPreviewState, from: u64, data: &ModelPreviewData) {
    let Some(engine) = &data.gen3_jeep else { return };
    let Some(sim) = state.jeep.as_mut().filter(|sim| sim.geometry == from) else { return };
    sim.carried_from = Some(from);
    sim.geometry = data.geometry_id;
    sim.publish(engine, &mut state.function_inputs);
}

/// Tick before the viewport reads the graph. This continues with scene audio
/// disabled and with the card collapsed, at most once per root frame.
pub(super) fn advance_jeep(ctx: &eframe::egui::Context, data: &ModelPreviewData, state: &mut ModelPreviewState) {
    let (Some(engine), Some(sim)) = (&data.gen3_jeep, state.jeep.as_mut()) else { return };
    if sim.geometry != data.geometry_id || !sim.moving(engine) {
        return;
    }
    sim.advance(engine, crate::app::ui_kit::frame_pass(ctx), ctx.input(|i| f64::from(i.stable_dt)));
    sim.publish(engine, &mut state.function_inputs);
    if sim.moving(engine) {
        request_moving_frame(ctx);
    }
}

fn angular_velocity(ui: &mut Ui, width: f32, angular: &mut f32, maximum: f32) -> bool {
    name_cell(ui, "Angular velocity", width);
    ui.add_enabled_ui(maximum > 0.0, |ui| {
        ui.spacing_mut().slider_width = (ui.available_width() - 64.0).max(40.0);
        let slider = Slider::new(angular, 0.0..=maximum).fixed_decimals(3);
        railed_slider(ui, slider, maximum > 0.0, |_| Vec::new()).changed()
    }).inner
}

pub(super) fn draw_gen3_jeep(ui: &mut Ui, engine: &JeepEngine, data: &ModelPreviewData, state: &mut ModelPreviewState) {
    let Some(game) = data.model.game else { return };
    let Some(functions) = &data.object_functions else { return };
    // Any engine export will do: a warthog maps its power or fake audio
    // speed, a mongoose its RPM.
    if !functions.functions.iter().any(|row| row.turn_off_with == JeepExports::CONTROL && engine.drives(&row.import)) {
        return;
    }
    let geometry = data.geometry_id;
    let fake_speed = engine.audio_speed.filter(|speed| speed.runs());
    let current = state.jeep.filter(|s| s.geometry == geometry || s.carried_from == Some(geometry));
    let mut sim = current.unwrap_or_else(|| JeepSimulation {
        geometry, carried_from: None, drive: JeepDrive::default(), clock: WorldClock::for_game(game),
        last_pass: crate::app::ui_kit::frame_pass(ui.ctx()),
    });
    let before = sim.drive;
    let reset = setup_section(ui, "Simulation", current.is_some(), |ui, part| {
        if part != BoxPart::Body { return; }
        let mut rows = CardRows::default();
        let drive = &mut sim.drive;
        rows.row(ui, |ui| {
            if ui.button("Drive").clicked() {
                drive.controlled = true;
                drive.seat_power = 1.0;
                drive.angular_velocity = engine.maximum_angular_velocity * 0.5;
                drive.gear = engine.gear_ratios.iter().position(|r| *r > 0.0);
                drive.throttle = [0.5, 0.0];
                if let Some(speed) = fake_speed {
                    drive.velocity = [speed.max_speed_scale * 0.5, 0.0, 0.0];
                }
            }
            if ui.button("Idle").clicked() {
                drive.controlled = true;
                drive.seat_power = 1.0;
                drive.angular_velocity = 0.0;
                drive.velocity = [0.0; 3];
                drive.boost = false;
                drive.throttle = [0.0; 2];
            }
            if ui.button("Release driver").clicked() {
                drive.controlled = false;
                drive.seat_power = 0.0;
                drive.velocity = [0.0; 3];
                drive.boost = false;
                drive.throttle = [0.0; 2];
                if engine.audio_speed.is_some() {
                    drive.angular_velocity = 0.0;
                }
            }
        });
        let width = name_column_width(ui, ["Angular velocity", "Driver seat power", "Engine power"], ui.available_width());
        rows.row(ui, |ui| {
            use crate::app::ui_kit::checkbox::CheckboxUi as _;
            ui.baboon_checkbox(&mut drive.controlled, "Driver control")
                .on_hover_text("Controls the driver_seat_occupied gate independently of seat power.");
        });
        if let Some(speed) = fake_speed {
            rows.row(ui, |ui| {
                name_cell(ui, "Velocity", width);
                ui.spacing_mut().slider_width = (ui.available_width() - 64.0).max(40.0);
                let slider = Slider::new(&mut drive.velocity[0], 0.0..=speed.max_speed_scale).fixed_decimals(3);
                railed_slider(ui, slider, true, |_| Vec::new()).on_hover_text("Forward velocity sample in world units per second.");
            });
            rows.row(ui, |ui| {
                use crate::app::ui_kit::checkbox::CheckboxUi as _;
                ui.baboon_checkbox(&mut drive.boost, "Boost")
                    .on_hover_text("Use the tag’s boost increment and bypass the non-boost audio speed limit.");
            });
        }
        if engine.exports_throttle {
            rows.row(ui, |ui| {
                name_cell(ui, "Throttle", width);
                ui.spacing_mut().slider_width = (ui.available_width() - 64.0).max(40.0);
                let slider = Slider::new(&mut drive.throttle[0], -1.0..=1.0).fixed_decimals(3);
                railed_slider(ui, slider, true, |_| Vec::new()).on_hover_text("Negative powered throttle activates the reverse parameter.");
            });
        }
        rows.row(ui, |ui| {
            name_cell(ui, "Gear ratio", width);
            let text = drive.gear.and_then(|i| engine.gear_ratios.get(i)).map_or_else(|| "Neutral".to_owned(), f32::to_string);
            eframe::egui::ComboBox::from_id_salt("jeep_gear").selected_text(text).show_ui(ui, |ui| {
                ui.selectable_value(&mut drive.gear, None, "Neutral");
                for (i, ratio) in engine.gear_ratios.iter().enumerate() {
                    ui.selectable_value(&mut drive.gear, Some(i), ratio.to_string());
                }
            });
        });
        rows.row(ui, |ui| {
            name_cell(ui, "Engine load", width);
            super::value_slider(ui, &mut drive.cruising_to_loaded, true)
                .on_hover_text("Cruising-to-loaded transition, which lowers engine_cruising and leaves RPM as it is.");
        });
        rows.row(ui, |ui| {
            name_cell(ui, "Driver seat power", width);
            super::value_slider(ui, &mut drive.seat_power, true)
                .on_hover_text("Powers the seat independently of driver control.");
        });
        rows.row(ui, |ui| {
            angular_velocity(ui, width, &mut drive.angular_velocity, engine.maximum_angular_velocity);
        });
        rows.row(ui, |ui| {
            let sample = engine.sample(*drive, sim.clock.tick_rate());
            if let Some(speed) = sample.audio_speed.filter(|_| fake_speed.is_some()) {
                name_cell(ui, "Audio speed", width);
                ui.label(format!("{:.1}%", speed * 100.0)).on_hover_text("The vehicle’s fake_audio_speed before the sound_engine_power curve.");
            } else {
                name_cell(ui, "Engine power", width);
                ui.label(format!("{:.1}%", sample.engine_power * 100.0));
            }
            if ui.add_enabled(drive.shift_counter.is_none(), eframe::egui::Button::new("Shift"))
                .on_hover_text("Audition a committed gear shift at the current angular velocity.").clicked()
            {
                drive.shift_counter = Some(0);
                sim.clock = WorldClock::for_game(game);
                sim.last_pass = crate::app::ui_kit::frame_pass(ui.ctx());
            }
        });
        if [JeepExports::CONTROL, JeepExports::SEAT, JeepExports::POWER, JeepExports::RPM, JeepExports::AUDIO_SPEED,
            JeepExports::SPEED, JeepExports::ABS_THROTTLE, JeepExports::IN_REVERSE, JeepExports::CRUISING, "sound_engine_power"]
            .iter().any(|name| state.function_inputs.contains(geometry, name))
        {
            ui.weak("Object Functions overrides take priority.");
        }
        if !crate::app::audio::scene::enabled(ui.ctx()) {
            ui.weak("Enable Scene sound to hear the vehicle.");
        }
    });
    if reset {
        state.jeep = None;
        state.function_inputs.set_jeep(geometry, None);
    } else if before != sim.drive {
        sim.publish(engine, &mut state.function_inputs);
        state.jeep = Some(sim);
    }
    if reset || before != sim.drive { ui.ctx().request_repaint(); }
}

pub(super) fn draw_halo2_jeep(
    ui: &mut Ui,
    engine: Halo2JeepEngine,
    functions: &ObjectFunctions,
    geometry: u64,
    inputs: &mut FunctionInputs,
) {
    let control = Halo2JeepEngine::CONTROL;
    let rpm = Halo2JeepEngine::RPM;
    if !functions.functions.iter().any(|row| row.import == rpm && row.turn_off_with == control) {
        return;
    }
    let maximum = engine.maximum_angular_velocity;
    let before = [control, rpm].map(|name| inputs.get(geometry, name).unwrap_or_else(|| functions.idle(name)));
    let [mut controller, mut ratio] = before;
    let changed = inputs.contains(geometry, control) || inputs.contains(geometry, rpm);
    let reset = setup_section(ui, "Simulation", changed, |ui, part| {
        if part != BoxPart::Body {
            return;
        }
        let mut rows = CardRows::default();
        rows.row(ui, |ui| {
            if ui.button("Drive").on_hover_text("Supply a controller and half the engine’s maximum angular velocity.").clicked() {
                controller = 1.0;
                ratio = engine.normalized_rpm(maximum * 0.5);
            }
            if ui.button("Idle").on_hover_text("Keep a controller at zero RPM.").clicked() {
                controller = 1.0;
                ratio = 0.0;
            }
            if ui.button("Release driver").on_hover_text("Remove control without changing engine speed.").clicked() {
                controller = 0.0;
            }
        });
        let width = name_column_width(ui, ["Angular velocity", "Engine RPM"], ui.available_width());
        rows.row(ui, |ui| {
            let mut angular = ratio * maximum;
            if angular_velocity(ui, width, &mut angular, maximum) {
                ratio = engine.normalized_rpm(angular);
            }
        });
        rows.row(ui, |ui| {
            name_cell(ui, "Engine RPM", width);
            let status = if controller > 0.0 { "Controlled" } else { "No driver" };
            ui.label(format!("{:.1}% · {status}", ratio * 100.0));
        });
        if !crate::app::audio::scene::enabled(ui.ctx()) {
            ui.weak("Enable Scene sound to hear the vehicle.");
        }
    });
    if reset {
        inputs.remove(geometry, control);
        inputs.remove(geometry, rpm);
    } else {
        for ((name, old), value) in [control, rpm].into_iter().zip(before).zip([controller, ratio]) {
            if old != value {
                inputs.insert(geometry, name, value);
            }
        }
    }
    if reset || before != [controller, ratio] {
        ui.ctx().request_repaint();
    }
}
