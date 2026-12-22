//! Standalone vehicle controls share the model's editable function inputs.

use blam_sim::models::models::LoadedObject;
use blam_sim::objects::object_functions::{FunctionName, ObjectFunctions};
use blam_sim::objects::object_placement::ObjectIndex;
use blam_sim::units::vehicle_type_human_jeep::{JeepDrive, JeepEngine, JeepExports};
use blam_tags::game::GameId;
use eframe::egui::{Slider, Ui};

use super::cards::{EVERY_GAME, ObjectCard, ObjectCardCx};
use super::{CardRows, name_cell, name_column_width};
use crate::app::model_preview::ce::panel::{VehicleInputs, draw_vehicle_simulation};
use crate::app::model_preview::functions::{input, set_input};
use crate::app::model_preview::next::host::clock::WorldMoments;
use crate::app::model_preview::next::host::sidebar::{CardDef, CardId, CardReset};
use crate::app::ui_kit::button_icons::ButtonIcon;
use crate::app::ui_kit::railed_slider;

const ROOT: ObjectIndex = ObjectIndex(0);

pub(in crate::app) const SIMULATION: ObjectCard = CardDef {
    id: CardId("simulation"),
    title: "Simulation",
    icon: ButtonIcon::Play,
    games: EVERY_GAME,
    default_open: true,
    needs_level: false,
    header: None,
    body: draw,
    menu: None,
    reset: Some(CardReset { changed, reset }),
    shown: Some(|cx| cx.loaded().and_then(|object| vehicle(object)).is_some()),
};

/// The driver sample stays with the tab and is sampled against the engine
/// currently shown. Both the shift and fake audio speed use world ticks.
#[derive(Clone, Copy, Default)]
pub(in crate::app) struct JeepSimulation {
    drive: JeepDrive,
}

impl JeepSimulation {
    pub(in crate::app::model_preview) fn advance(&mut self, engine: &JeepEngine, moments: &WorldMoments) {
        for moment in moments.iter() {
            let ticks = moment.step.ticks();
            self.drive.advance(ticks, moment.step.tick_rate);
            if let Some(speed) = engine.audio_speed {
                speed.advance(&mut self.drive, ticks);
            }
        }
    }

    pub(in crate::app::model_preview) fn exports(&self, engine: &JeepEngine, tick_rate: f32) -> JeepExports {
        engine.sample(self.drive, tick_rate)
    }

    pub(super) fn moves(&self, engine: &JeepEngine) -> bool {
        let mut next = self.drive;
        if let Some(speed) = engine.audio_speed {
            speed.advance(&mut next, 1);
        }
        self.drive.shift_counter.is_some() || self.drive != next
    }
}

pub(in crate::app::model_preview) fn jeep_engine(object: &LoadedObject) -> Option<&JeepEngine> {
    let definition = object.objects.definition_of(ROOT)?;
    if definition.game == GameId::Halo2 {
        return None;
    }
    object.jeep.as_ref()
}

enum Vehicle<'a> {
    Ce(VehicleInputs),
    Halo2(&'a JeepEngine),
    Jeep(&'a JeepEngine),
}

fn controls() -> [FunctionName; 2] {
    [JeepExports::CONTROL, JeepExports::RPM].map(FunctionName::of)
}

fn vehicle(object: &LoadedObject) -> Option<Vehicle<'_>> {
    let definition = object.objects.definition_of(ROOT)?;
    match definition.functions.as_deref()? {
        ObjectFunctions::Ce(functions) => VehicleInputs::of(functions).map(Vehicle::Ce),
        ObjectFunctions::Named(functions) => {
            let engine = object.jeep.as_ref()?;
            let [control, rpm] = controls();
            if definition.game == GameId::Halo2 {
                return functions.functions.iter()
                    .any(|row| row.turn_off_with == control && row.import == rpm)
                    .then_some(Vehicle::Halo2(engine));
            }
            functions.functions.iter()
                .any(|row| row.turn_off_with == control && engine.drives(row.import.as_str()))
                .then_some(Vehicle::Jeep(engine))
        }
    }
}

/// Give the stock vehicle the Simulation card's Drive inputs while the
/// benchmark measures the viewport.
#[cfg(test)]
pub(in crate::app) fn drive_benchmark_vehicle(state: &mut crate::app::model_preview::state::ModelPreviewState) -> bool {
    let Some(object) = state.loaded_object().cloned() else { return false };
    match vehicle(&object) {
        Some(Vehicle::Ce(vehicle)) => vehicle.drive(&mut state.inputs),
        Some(Vehicle::Halo2(engine)) => {
            for (name, value) in controls().into_iter().zip(halo2_drive(engine.maximum_angular_velocity)) {
                set_input(&mut state.inputs, ROOT, name, Some(value));
            }
        }
        Some(Vehicle::Jeep(engine)) => drive_jeep(&mut state.jeep.get_or_insert_with(JeepSimulation::default).drive, engine),
        None => return false,
    }
    true
}

fn changed(cx: &ObjectCardCx<'_, '_>) -> bool {
    let state = &cx.tab.object;
    match cx.loaded().and_then(|object| vehicle(object)) {
        Some(Vehicle::Ce(vehicle)) => vehicle.changed(&state.inputs),
        Some(Vehicle::Halo2(_)) => controls().into_iter().any(|name| input(&state.inputs, ROOT, name).is_some()),
        Some(Vehicle::Jeep(_)) => state.jeep.is_some(),
        None => false,
    }
}

fn reset(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    match cx.loaded().and_then(|object| vehicle(object)) {
        Some(Vehicle::Ce(vehicle)) => vehicle.reset(&mut cx.tab.object.inputs),
        Some(Vehicle::Halo2(_)) => {
            for name in controls() {
                set_input(&mut cx.tab.object.inputs, ROOT, name, None);
            }
        }
        Some(Vehicle::Jeep(_)) => cx.tab.object.jeep = None,
        None => return,
    }
    ui.ctx().request_repaint();
}

fn draw(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    match cx.loaded().and_then(|object| vehicle(object)) {
        Some(Vehicle::Ce(vehicle)) => {
            let Some(states) = cx.states() else { return };
            let drawn = vehicle.read(states);
            draw_vehicle_simulation(ui, vehicle, &mut cx.tab.object.inputs, drawn);
            return;
        }
        Some(Vehicle::Halo2(engine)) => draw_halo2(ui, cx, engine.maximum_angular_velocity),
        Some(Vehicle::Jeep(engine)) => {
            let mut simulation = cx.tab.object.jeep.unwrap_or_default();
            let before = simulation.drive;
            let drive = &mut simulation.drive;
            match actions(ui) {
                Some(Action::Drive) => drive_jeep(drive, engine),
                Some(Action::Idle) => {
                    drive.controlled = true;
                    drive.seat_power = 1.0;
                    drive.angular_velocity = 0.0;
                    drive.velocity = [0.0; 3];
                    drive.boost = false;
                    drive.throttle = [0.0; 2];
                }
                Some(Action::Release) => {
                    drive.controlled = false;
                    drive.seat_power = 0.0;
                    drive.velocity = [0.0; 3];
                    drive.boost = false;
                    drive.throttle = [0.0; 2];
                    if engine.audio_speed.is_some() {
                        drive.angular_velocity = 0.0;
                    }
                }
                None => {}
            }
            let tick_rate = cx.tab.clock.moments().last().map_or(30.0, |moment| moment.step.tick_rate);
            draw_engine(ui, engine, tick_rate, drive);
            if cx.tab.object.inputs.functions.get(&ROOT).is_some_and(|inputs| {
                inputs.iter().any(|(name, _)| {
                    matches!(name.as_str(), JeepExports::CONTROL | JeepExports::SEAT | "sound_engine_power")
                        || engine.drives(name.as_str())
                })
            }) {
                ui.weak("Object Functions overrides take priority.");
            }
            if before != simulation.drive {
                cx.tab.object.jeep = Some(simulation);
                ui.ctx().request_repaint();
            }
        }
        None => return,
    }
    if !crate::app::audio::scene::enabled(ui.ctx()) {
        ui.weak("Enable Scene sound to hear the vehicle.");
    }
}

#[derive(Clone, Copy)]
enum Action {
    Drive,
    Idle,
    Release,
}

fn actions(ui: &mut Ui) -> Option<Action> {
    ui.horizontal_wrapped(|ui| {
        [
            ("Drive", Action::Drive),
            ("Idle", Action::Idle),
            ("Release driver", Action::Release),
        ]
        .into_iter()
        .filter_map(|(label, action)| ui.button(label).clicked().then_some(action))
        .last()
    }).inner
}

fn drive_jeep(drive: &mut JeepDrive, engine: &JeepEngine) {
    drive.controlled = true;
    drive.seat_power = 1.0;
    drive.angular_velocity = engine.maximum_angular_velocity * 0.5;
    drive.gear = engine.gear_ratios.iter().position(|ratio| *ratio > 0.0);
    drive.throttle = [0.5, 0.0];
    if let Some(speed) = engine.audio_speed.filter(|speed| speed.runs()) {
        drive.velocity = [speed.max_speed_scale * 0.5, 0.0, 0.0];
    }
}

fn halo2_drive(maximum: f32) -> [f32; 2] {
    [1.0, if maximum > 0.0 { 0.5 } else { 0.0 }]
}

fn draw_halo2(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>, maximum: f32) {
    let names = controls();
    let before = names.map(|name| {
        input(&cx.tab.object.inputs, ROOT, name)
            .or_else(|| cx.states().map(|states| states.function(ROOT, name).value))
            .unwrap_or(0.0)
    });
    let [mut controller, mut ratio] = before;
    match actions(ui) {
        Some(Action::Drive) => [controller, ratio] = halo2_drive(maximum),
        Some(Action::Idle) => [controller, ratio] = [1.0, 0.0],
        Some(Action::Release) => controller = 0.0,
        None => {}
    }
    let width = name_column_width(ui, ["Angular velocity", "Engine RPM"], ui.available_width());
    let mut rows = CardRows::default();
    rows.row(ui, |ui| {
        let mut angular = ratio * maximum;
        if angular_velocity(ui, width, &mut angular, maximum) {
            ratio = if maximum > 0.0 { angular / maximum } else { 0.0 };
        }
    });
    rows.row(ui, |ui| {
        name_cell(ui, "Engine RPM", width);
        let status = if controller > 0.0 { "Controlled" } else { "No driver" };
        ui.label(format!("{:.1}% · {status}", ratio * 100.0));
    });
    for ((name, old), value) in names.into_iter().zip(before).zip([controller, ratio]) {
        if old != value {
            set_input(&mut cx.tab.object.inputs, ROOT, name, Some(value));
            ui.ctx().request_repaint();
        }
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

fn draw_engine(ui: &mut Ui, engine: &JeepEngine, tick_rate: f32, drive: &mut JeepDrive) {
    let fake_speed = engine.audio_speed.filter(|speed| speed.runs());
    let mut rows = CardRows::default();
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
        let sample = engine.sample(*drive, tick_rate);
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
        }
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use blam_sim::units::vehicle_type_human_jeep::FakeAudioSpeed;

    use super::*;
    use crate::app::model_preview::next::host::clock::PreviewClock;

    #[test]
    fn jeep_uses_every_accepted_world_tick_and_resamples_on_reload() {
        let engine = JeepEngine {
            maximum_angular_velocity: 8.0,
            audio_speed: Some(FakeAudioSpeed {
                max_speed_scale: 10.0,
                increase: 0.01,
                non_boost_limit: 1.0,
                ..Default::default()
            }),
            gear_ratios: vec![],
            exports_throttle: true,
        };
        let drive = JeepDrive { angular_velocity: 4.0, velocity: [5.0, 0.0, 0.0], ..Default::default() };
        let mut simulation = JeepSimulation { drive };
        let mut clock = PreviewClock::for_game(Some(GameId::Halo4));
        let interval = Some(Duration::from_millis(150));
        clock.tick(1.0, 1, interval);
        let moments = clock.tick(1.2, 2, interval);
        assert!(moments.len() > 1);
        let ticks = moments.iter().map(|moment| moment.step.ticks()).sum();
        let mut expected = drive;
        engine.audio_speed.expect("test engine").advance(&mut expected, ticks);
        simulation.advance(&engine, &moments);
        assert_eq!(simulation.drive, expected);

        let edited = JeepEngine { maximum_angular_velocity: 16.0, ..engine.clone() };
        let rate = moments[0].step.tick_rate;
        assert_eq!(simulation.exports(&engine, rate).rpm, 0.5);
        assert_eq!(simulation.exports(&edited, rate).rpm, 0.25);
        assert_eq!(simulation.exports(&engine, rate).audio_speed, simulation.exports(&edited, rate).audio_speed);
    }

    #[test]
    fn a_settled_jeep_does_not_keep_the_page_awake() {
        let engine = JeepEngine {
            maximum_angular_velocity: 8.0,
            audio_speed: Some(FakeAudioSpeed { max_speed_scale: 10.0, decrease: 0.05, ..Default::default() }),
            gear_ratios: vec![],
            exports_throttle: true,
        };
        assert!(!JeepSimulation::default().moves(&engine));
        let sim = JeepSimulation { drive: JeepDrive { rtpc_audio_speed: 0.05, ..Default::default() } };
        assert!(sim.moves(&engine), "the prior tick's sound sample has not settled");
        let disabled = JeepEngine { audio_speed: Some(FakeAudioSpeed::default()), ..engine };
        assert!(!sim.moves(&disabled), "a disabled accumulator does not move");
    }
}
