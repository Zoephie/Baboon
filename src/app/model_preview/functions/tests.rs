// The imports the module these tests were written in had.
#[allow(unused_imports)]
use crate::app::model_preview::functions::read::*;
#[allow(unused_imports)]
use crate::app::model_preview::functions::change_colors::*;
#[allow(unused_imports)]
use crate::app::model_preview::functions::shield::*;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::halo3::DeviceRestValues;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::halo3::RestGame;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::halo3::halo3_rest_inputs;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::halo3::read_gen3_object_functions;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::halo3::halo3_test_functions;
#[allow(unused_imports)]
use crate::app::model_preview::functions::controls::*;

use blam_sim::objects::function_exports_halo2::DEVICE_EXPORTS;
use blam_sim::objects::function_exports_halo2::OBJECT_EXPORTS;
use blam_sim::objects::function_exports_halo2::TypeExports;
use super::*;
use crate::app::model_preview::harness::kit::kit_root;
use crate::core::game::GameId;
use blam_tags::tag_function::FunctionType;
use blam_tags::{TagFile, TagFunction};
use std::sync::Arc;

fn identity() -> Arc<TagFunction> {
    let mut function = blam_tags::tag_function::H2Function::new(FunctionType::Identity);
    function.set_clamp_range(0.0, 1.0).unwrap();
    let encoding = blam_tags::tag_function::FunctionEncoding::H2;
    Arc::new(TagFunction::parse_encoded(encoding, &function.to_bytes()).unwrap())
}

#[test]
fn an_events_function_goes_by_its_field_and_a_region_name_does_not() {
    use blam_sim::effects::effects::is_event_function;
    assert!(is_event_function("firing effect: firing"));
    assert!(is_event_function(
        "transition effect (generic): human_explosion_large"
    ));
    assert!(!is_event_function("headlights"));
    assert!(!is_event_function("turret: power"));
}

#[test]
fn only_what_reaches_something_drawn_counts() {
    let mut shield = function("current_shield_damage", "shield_hit");
    shield.scale_by = "scale".to_owned();
    let mut down = function("shield_depleted", "shield_down");
    down.turn_off_with = "body_vitality".to_owned();
    let chained = function("shield_hit", "glow");
    let functions = ObjectFunctions {
        functions: vec![shield, down, chained],
        ..Default::default()
    };
    let reached = functions.reaching(&["glow".to_owned()]);
    for name in ["glow", "shield_hit", "current_shield_damage", "scale"] {
        assert!(reached.iter().any(|known| known == name), "{name}");
    }
    for name in ["shield_down", "shield_depleted", "body_vitality"] {
        assert!(!reached.iter().any(|known| known == name), "{name}");
    }
}

fn function(import: &str, export: &str) -> ObjectFunction {
    ObjectFunction {
        flags: FunctionFlags::default(),
        import: import.to_owned(),
        export: export.to_owned(),
        turn_off_with: String::new(),
        range: String::new(),
        min_value: 0.0,
        function: identity(),
        scale_by: String::new(),
    }
}

fn value(functions: Vec<ObjectFunction>, name: &str, inputs: &[(&str, f32)]) -> f32 {
    let inputs = inputs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), *value))
        .collect();
    let functions = ObjectFunctions {
        functions,
        ..Default::default()
    };
    functions
        .value(name, &inputs, &FunctionValues::new(), Clock::default(), 0)
        .0
}

#[test]
fn a_script_sets_what_a_function_makes_and_what_it_reads() {
    let functions = vec![function("", "invincibility"), function("zero", "effects")];
    let functions = ObjectFunctions {
        functions,
        ..Default::default()
    };
    let none = FunctionValues::new();
    let scripted: FunctionValues = [("invincibility".to_owned(), 1.0)].into_iter().collect();
    assert_eq!(
        functions
            .value("invincibility", &none, &none, Clock::default(), 0)
            .0,
        0.0,
        "an empty import reads nothing"
    );
    assert_eq!(
        functions
            .value("invincibility", &none, &scripted, Clock::default(), 0)
            .0,
        1.0
    );
    let by_import: FunctionValues = [("zero".to_owned(), 0.75)].into_iter().collect();
    assert_eq!(
        functions
            .value("effects", &none, &by_import, Clock::default(), 0)
            .0,
        0.75,
        "the import's script value, unmapped"
    );
}

fn switch(switch: &str, export: &str, cases: &[([f32; 2], &str)]) -> FunctionSwitch {
    let cases = cases
        .iter()
        .map(|(bounds, function)| (*bounds, (*function).to_owned()))
        .collect();
    FunctionSwitch {
        switch: switch.to_owned(),
        export: export.to_owned(),
        cases,
    }
}

fn switched(
    functions: Vec<ObjectFunction>,
    switches: Vec<FunctionSwitch>,
    inputs: &[(&str, f32)],
) -> FunctionValues {
    let functions = ObjectFunctions {
        functions,
        switches,
        rules: FunctionRules::FirstOfNameAnswers,
        exports: None,
    };
    let inputs: FunctionInputs = inputs
        .iter()
        .map(|(name, value)| ((0, (*name).to_owned()), *value))
        .collect();
    functions.values(&inputs, 0, &[], 0.0, 0)
}

/// `ObjectFunctionSwitchDefinition::Evaluate`: the first case holding the
/// switch's value, bounds included, else 0.
#[test]
fn a_switch_answers_with_the_first_case_its_value_falls_in() {
    let functions = vec![function("red", "red_out"), function("blue", "blue_out")];
    let cases = [([0.0, 0.5], "red_out"), ([0.5, 1.0], "blue_out")];
    let switches = vec![switch("pick", "color", &cases)];
    let at = |pick: f32| {
        switched(
            functions.clone(),
            switches.clone(),
            &[("pick", pick), ("red", 0.25), ("blue", 0.75)],
        )["color"]
    };
    assert_eq!(at(0.0), 0.25);
    assert_eq!(at(0.5), 0.25, "both ends are in, and the first case wins");
    assert_eq!(at(0.8), 0.75);
    let gap = vec![switch("pick", "color", &[([0.0, 0.25], "red_out")])];
    assert_eq!(
        switched(functions.clone(), gap, &[("pick", 0.5), ("red", 0.25)])["color"],
        0.0
    );
}

/// Halo 4's `object_get_function_value` asks a switch only when no
/// function has the name, and the last switch of a name stands.
#[test]
fn a_function_beats_a_switch_and_the_last_switch_stands() {
    let functions = vec![
        function("red", "color"),
        function("blue", "blue_out"),
        function("red", "red_out"),
    ];
    let switches = vec![switch("", "color", &[([0.0, 1.0], "blue_out")])];
    assert_eq!(
        switched(
            functions.clone(),
            switches,
            &[("red", 0.25), ("blue", 0.75)]
        )["color"],
        0.25
    );
    let switches = vec![
        switch("", "shade", &[([0.0, 1.0], "red_out")]),
        switch("", "shade", &[([0.0, 1.0], "blue_out")]),
    ];
    assert_eq!(
        switched(functions, switches, &[("red", 0.25), ("blue", 0.75)])["shade"],
        0.75
    );
}

/// The panel offers what a switch reads, and not what it makes.
#[test]
fn a_switch_reads_its_switch_function_and_makes_its_export() {
    let functions = ObjectFunctions {
        functions: vec![function("red", "red_out")],
        switches: vec![switch("pick", "color", &[([0.0, 1.0], "red_out")])],
        ..Default::default()
    };
    let imports = functions.imports();
    assert!(
        imports.contains(&"pick") && imports.contains(&"red"),
        "{imports:?}"
    );
    assert!(functions.makes("color"));
    let reached = functions.reaching(&["color".to_owned()]);
    for name in ["pick", "red_out", "red"] {
        assert!(reached.iter().any(|known| known == name), "{name}");
    }
}

/// A switch's export gets its own row beside the functions', so it can be
/// seen and set as a script would.
#[test]
fn the_panel_lists_a_switch_export_beside_the_function_exports() {
    let functions = ObjectFunctions {
        functions: vec![function("red", "red_out"), function("blue", "red_out")],
        switches: vec![switch("pick", "color", &[([0.0, 1.0], "red_out")])],
        ..Default::default()
    };
    assert_eq!(functions.panel_exports(), ["red_out", "color"]);
}

/// With `BLAM_TEST_H4EK`: Cortana's hologram colors come from switches.
#[test]
fn halo_4_cortana_reads_her_function_switches() {
    let Some(root) = kit_root(GameId::Halo4) else {
        return;
    };
    let path =
        std::path::Path::new(&root).join("objects/characters/storm_cortana/storm_cortana.biped");
    let tag = TagFile::read(&path).unwrap();
    let functions = read_object_functions(&tag, None).unwrap();
    assert!(!functions.switches.is_empty());
    for switch in &functions.switches {
        assert!(
            !switch.export.is_empty() && !switch.switch.is_empty(),
            "{switch:?}"
        );
        assert!(
            switch
                .cases
                .iter()
                .all(|(_, function)| !function.is_empty()),
            "{switch:?}"
        );
        assert!(functions.makes(&switch.export), "{}", switch.export);
    }
    let values = functions.values(&FunctionInputs::new(), 0, &[], 0.0, 0);
    assert!(
        functions
            .switches
            .iter()
            .all(|switch| values.contains_key(&switch.export))
    );
}

#[test]
fn an_output_follows_what_it_imports() {
    assert_eq!(
        value(vec![function("speed", "glow")], "glow", &[("speed", 0.5)]),
        0.5
    );
    assert_eq!(
        value(vec![function("speed", "glow")], "glow", &[("speed", 0.0)]),
        0.0
    );
}

#[test]
fn nothing_named_reads_full_and_an_unknown_name_reads_nothing() {
    assert_eq!(value(Vec::new(), "", &[]), 1.0);
    assert_eq!(value(Vec::new(), "one", &[]), 1.0);
    assert_eq!(value(Vec::new(), "no_such_function", &[]), 0.0);
}

#[test]
fn invert_and_scale_by_shape_the_value() {
    let inverted = ObjectFunction {
        flags: FunctionFlags {
            invert: true,
            ..Default::default()
        },
        ..function("speed", "glow")
    };
    assert_eq!(value(vec![inverted], "glow", &[("speed", 0.25)]), 0.75);
    let scaled = ObjectFunction {
        scale_by: "power".to_owned(),
        ..function("speed", "glow")
    };
    assert_eq!(
        value(vec![scaled], "glow", &[("speed", 0.5), ("power", 0.5)]),
        0.25
    );
}

fn device(functions: Vec<ObjectFunction>) -> ObjectFunctions {
    let tables = &[OBJECT_EXPORTS, DEVICE_EXPORTS];
    let exports = TypeExports {
        tables,
        has_body: true,
        has_shield: false,
        variants: 4,
    };
    ObjectFunctions {
        functions,
        exports: Some(std::sync::Arc::new(exports)),
        ..Default::default()
    }
}

#[test]
fn what_the_type_exports_answers_before_a_function_of_its_name() {
    // A control with its own `position` function, as several kit
    // switches have: the device's exporter wins, idle at 0.
    let functions = device(vec![function("one", "position")]);
    let none = FunctionValues::new();
    assert_eq!(
        functions.value("position", &none, &none, Clock::default(), 0),
        (0.0, false)
    );
    assert!(
        !functions.makes("position"),
        "it is an input, the panel's to set"
    );
    let set = FunctionValues::from([("position".to_owned(), 0.5)]);
    assert_eq!(
        functions
            .value("position", &set, &none, Clock::default(), 0)
            .0,
        0.5
    );
}

#[test]
fn an_idle_object_reads_what_its_type_and_model_give() {
    let functions = device(Vec::new());
    assert_eq!(functions.idle("power"), 1.0, "a device starts powered");
    assert_eq!(functions.idle("loop"), 1.0);
    assert_eq!(functions.idle("body_vitality"), 1.0);
    assert_eq!(
        functions.idle("shield_vitality"),
        0.0,
        "this model has no shield"
    );
    assert_eq!(functions.idle("shield_depleted"), 1.0);
    assert_eq!(functions.idle("variant"), 0.25, "the first of four");
    assert_eq!(
        functions.idle("turned_on"),
        0.0,
        "a weapon's, which a device does not export"
    );
}

#[test]
fn without_known_exporters_the_functions_answer_first() {
    // Halo 3 and ODST, whose exporters this does not have.
    let functions = ObjectFunctions {
        functions: vec![function("one", "position")],
        ..Default::default()
    };
    let none = FunctionValues::new();
    assert_eq!(
        functions.value("position", &none, &none, Clock::default(), 0),
        (1.0, true)
    );
}

#[test]
fn a_min_value_keeps_a_function_off_below_it() {
    let held = ObjectFunction {
        min_value: 0.5,
        ..function("speed", "glow")
    };
    assert_eq!(value(vec![held.clone()], "glow", &[("speed", 0.25)]), 0.0);
    assert_eq!(value(vec![held], "glow", &[("speed", 0.75)]), 0.75);
}

#[test]
fn turn_off_with_needs_its_export_on() {
    let tied = ObjectFunction {
        turn_off_with: "alive".to_owned(),
        ..function("speed", "glow")
    };
    assert_eq!(
        value(
            vec![tied.clone()],
            "glow",
            &[("speed", 1.0), ("alive", 0.0)]
        ),
        0.0
    );
    assert_eq!(
        value(vec![tied], "glow", &[("speed", 1.0), ("alive", 1.0)]),
        1.0
    );
}

fn gen3(functions: Vec<ObjectFunction>, name: &str, inputs: &[(&str, f32)]) -> (f32, bool) {
    let inputs = inputs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), *value))
        .collect();
    let functions = ObjectFunctions {
        functions,
        rules: FunctionRules::FirstOfNameAnswers,
        ..Default::default()
    };
    functions.value(name, &inputs, &FunctionValues::new(), Clock::default(), 0)
}

#[test]
fn halo_3_and_reach_take_the_first_function_of_a_name() {
    let list = vec![function("speed", "glow"), function("power", "glow")];
    assert_eq!(
        gen3(list.clone(), "glow", &[("speed", 0.25), ("power", 0.75)]).0,
        0.25
    );
    assert_eq!(
        value(list, "glow", &[("speed", 0.25), ("power", 0.75)]),
        0.75,
        "Halo 2 the last"
    );
}

#[test]
fn halo_3_and_reach_look_turn_off_with_up_in_full_and_can_ask_its_magnitude() {
    // `alive` is made by a function here, which Halo 2's exported read misses.
    let made = function("power", "alive");
    let tied = ObjectFunction {
        turn_off_with: "alive".to_owned(),
        ..function("speed", "glow")
    };
    let inputs = [("speed", 1.0), ("power", 0.0)];
    assert_eq!(
        gen3(vec![tied.clone(), made.clone()], "glow", &inputs),
        (0.0, false)
    );
    assert_eq!(
        value(vec![tied.clone(), made.clone()], "glow", &inputs),
        1.0,
        "Halo 2 reads the idle export"
    );
    let inputs = [("speed", 1.0), ("power", 0.5)];
    assert_eq!(
        gen3(vec![tied.clone(), made.clone()], "glow", &inputs),
        (1.0, true)
    );
    // On, but by magnitude: a mapping that holds it active at 0.
    let held = ObjectFunction {
        flags: FunctionFlags {
            always_active: true,
            ..Default::default()
        },
        ..made
    };
    let magnitude = ObjectFunction {
        flags: FunctionFlags {
            turn_off_with_uses_magnitude: true,
            ..Default::default()
        },
        ..tied.clone()
    };
    let inputs = [("speed", 1.0), ("power", 0.0)];
    assert_eq!(
        gen3(vec![tied, held.clone()], "glow", &inputs),
        (1.0, true),
        "on is enough"
    );
    assert_eq!(
        gen3(vec![magnitude, held], "glow", &inputs),
        (0.0, false),
        "0 turns it off"
    );
}

#[test]
fn always_exports_value_keeps_its_value_while_off() {
    let held = ObjectFunction {
        min_value: 0.5,
        ..function("speed", "glow")
    };
    let exporting = ObjectFunction {
        flags: FunctionFlags {
            always_exports_value: true,
            ..Default::default()
        },
        ..held.clone()
    };
    assert_eq!(gen3(vec![held], "glow", &[("speed", 0.25)]), (0.0, false));
    assert_eq!(
        gen3(vec![exporting], "glow", &[("speed", 0.25)]),
        (0.25, false)
    );
}

#[test]
fn a_range_name_feeds_the_curves_range() {
    // A curve whose output is its range: a constant of 0 below, 1 above.
    let mut ranged = blam_tags::tag_function::H2Function::new(FunctionType::Constant);
    // A Halo 2 constant reads its range only with RANGE set; without it the
    // curve is 0 at every range.
    ranged.set_ranged(true);
    ranged.set_clamp_range(0.0, 1.0).unwrap();
    let encoding = blam_tags::tag_function::FunctionEncoding::H2;
    let curve = TagFunction::parse_encoded(encoding, &ranged.to_bytes()).unwrap();
    let low = curve.evaluate(0.5, 0.0);
    let high = curve.evaluate(0.5, 1.0);
    // Two ranges that drew alike would let a range that never arrives pass.
    assert_ne!(low.clamp(0.0, 1.0), high.clamp(0.0, 1.0), "the fixture's range must matter");
    let function = ObjectFunction {
        range: "heat".to_owned(),
        function: Arc::new(curve),
        ..function("speed", "glow")
    };
    assert_eq!(
        gen3(
            vec![function.clone()],
            "glow",
            &[("speed", 0.5), ("heat", 0.0)]
        )
        .0,
        low.clamp(0.0, 1.0)
    );
    assert_eq!(
        gen3(vec![function], "glow", &[("speed", 0.5), ("heat", 1.0)]).0,
        high.clamp(0.0, 1.0)
    );
}

/// The panel offers a range name as an input, and what it sets there
/// reaches the curve through `values`, as the game's value would.
#[test]
fn a_range_name_is_an_input_the_panel_sets() {
    let mut ranged = blam_tags::tag_function::H2Function::new(FunctionType::Constant);
    ranged.set_ranged(true);
    ranged.set_clamp_range(0.0, 1.0).unwrap();
    let encoding = blam_tags::tag_function::FunctionEncoding::H2;
    let curve = TagFunction::parse_encoded(encoding, &ranged.to_bytes()).unwrap();
    let functions = ObjectFunctions {
        functions: vec![ObjectFunction {
            range: "heat".to_owned(),
            function: Arc::new(curve.clone()),
            ..function("speed", "glow")
        }],
        ..Default::default()
    };
    assert!(functions.imports().contains(&"heat"));
    assert!(functions.reaching(&["glow".to_owned()]).iter().any(|name| name == "heat"));
    let glow = |heat: f32| {
        let mut inputs = FunctionInputs::new();
        inputs.insert(0, "speed", 0.5);
        inputs.insert(0, "heat", heat);
        functions.values(&inputs, 0, &[], 0.0, 0)["glow"]
    };
    assert_eq!(glow(0.0), curve.evaluate(0.5, 0.0).clamp(0.0, 1.0));
    assert_eq!(glow(1.0), curve.evaluate(0.5, 1.0).clamp(0.0, 1.0));
    assert_ne!(glow(0.0), glow(1.0), "the range moves the curve");
}

#[test]
fn the_last_function_of_a_name_stands_and_a_loop_ends() {
    let list = vec![function("speed", "glow"), function("power", "glow")];
    assert_eq!(
        value(list, "glow", &[("speed", 0.25), ("power", 0.75)]),
        0.75
    );
    let looped = ObjectFunction {
        scale_by: "glow".to_owned(),
        ..function("speed", "glow")
    };
    assert_eq!(value(vec![looped], "glow", &[("speed", 1.0)]), 0.0);
}

/// The panel's inputs are kept per object: a name reads back by borrowing
/// it, releasing an object's last input forgets the object, and a weapon
/// change carries the inputs over by name, leaving other objects alone.
#[test]
fn function_inputs_are_kept_per_object_and_carried_by_name() {
    let mut inputs = FunctionInputs::new();
    inputs.insert(7, "fire", 1.0);
    inputs.insert(7, "speed", 0.25);
    inputs.insert(8, "fire", 0.5);
    assert_eq!(inputs.get(7, "speed"), Some(0.25));
    assert_eq!(inputs.get(9, "speed"), None);
    inputs.carry(7, 9);
    assert_eq!(inputs.get(9, "fire"), Some(1.0));
    assert_eq!(inputs.get(8, "fire"), Some(0.5), "another object's went with it");
    inputs.retain_of(7, |name| name != "fire");
    assert_eq!(inputs.names_of(7).collect::<Vec<_>>(), ["speed"]);
    inputs.remove(7, "speed");
    assert_eq!(inputs.names_of(7).count(), 0);
    assert_eq!(inputs.len(), 3);
}

fn constant(value: f32) -> Arc<TagFunction> {
    let function = blam_tags::tag_function::H2Function::new_constant(value);
    let encoding = blam_tags::tag_function::FunctionEncoding::H2;
    Arc::new(TagFunction::parse_encoded(encoding, &function.to_bytes()).unwrap())
}

fn halo3_exports(kind: halo3::Halo3Kind, powered_seats: usize) -> halo3::Halo3TypeExports {
    halo3::Halo3TypeExports { game: halo3::RestGame::Halo3, kind, has_body: true, has_shield: false, variants: 2, powered_seats, magazines: [Some((32, 32)), None] }
}

fn halo3_object(kind: halo3::Halo3Kind, powered_seats: usize, functions: Vec<ObjectFunction>) -> ObjectFunctions {
    ObjectFunctions {
        functions,
        rules: FunctionRules::FirstOfNameAnswers,
        exports: Some(Arc::new(halo3_exports(kind, powered_seats))),
        ..Default::default()
    }
}

/// `object_compute_function_value` and the parts after it, at rest: alive,
/// whole, nobody aboard, a weapon on the ground turned on and full.
#[test]
fn a_halo_3_object_at_rest_reads_what_its_type_parts_give() {
    use halo3::Halo3Kind::*;
    let at_rest = |kind, seats, name: &str| halo3_object(kind, seats, Vec::new()).at_rest(name, &FunctionValues::new(), 2.0, 0);
    assert_eq!(at_rest(Plain, 0, "alive"), (1.0, true));
    assert_eq!(at_rest(Plain, 0, "body_vitality"), (1.0, true));
    assert_eq!(at_rest(Plain, 0, "shield_vitality"), (0.0, false), "the model has no shield");
    assert_eq!(at_rest(Plain, 0, "variant"), (0.5, true), "the first of two");
    assert_eq!(at_rest(Plain, 0, "electrical_power"), (1.0, true));
    assert_eq!(at_rest(Vehicle, 1, "driver_seat_power"), (0.0, false), "a parked banshee");
    assert_eq!(at_rest(Vehicle, 1, "can_blink"), (1.0, true));
    assert_eq!(at_rest(Vehicle, 1, "unit_open"), (1.0, true));
    assert_eq!(at_rest(Weapon, 0, "turned_on"), (1.0, true));
    assert_eq!(at_rest(Weapon, 0, "primary_ammunition"), (1.0, true));
    assert_eq!(at_rest(Weapon, 0, "primary_ammunition_tens"), (0.3, true), "32 rounds");
    assert_eq!(at_rest(Weapon, 0, "illumination"), (0.0, false), "not fired");
    assert_eq!(at_rest(Device, 0, "power"), (1.0, true));
    assert_eq!(at_rest(Plain, 0, "power"), (0.0, false), "scenery exports no power");
    assert_eq!(at_rest(Equipment, 0, "age"), (1.0, true));
}

/// A unit claims a seat's power only for a seat it powers; otherwise the
/// name falls to its functions.
#[test]
fn seat_power_is_claimed_only_for_a_powered_seat() {
    use halo3::Halo3Kind::Vehicle;
    let own = vec![ObjectFunction { function: constant(0.6), ..function("one", "driver_seat_power") }];
    let none = FunctionValues::new();
    assert_eq!(halo3_object(Vehicle, 1, own.clone()).at_rest("driver_seat_power", &none, 2.0, 0), (0.0, false));
    let (value, on) = halo3_object(Vehicle, 0, own).at_rest("driver_seat_power", &none, 2.0, 0);
    assert!(on && (value - 0.6).abs() < 1e-6, "{value}");
}

/// A function of a constant reads that constant at rest; its import, empty,
/// reads 1 in full (`object_get_function_value`), and one function feeds
/// another. Controls: a function of `driver_seat_power` reads 0 and off.
#[test]
fn a_halo_3_function_of_a_constant_reads_the_constant_at_rest() {
    use halo3::Halo3Kind::Vehicle;
    let functions = vec![
        ObjectFunction { function: constant(0.4), ..function("", "glow") },
        function("glow", "fed"),
        function("driver_seat_power", "engine"),
        ObjectFunction { function: constant(0.4), ..function("driver_seat_power", "gated") },
    ];
    let object = halo3_object(Vehicle, 1, functions);
    let none = FunctionValues::new();
    let close = |(value, on): (f32, bool), want: f32| on && (value - want).abs() < 1e-6;
    assert!(close(object.at_rest("glow", &none, 2.0, 0), 0.4), "{:?}", object.at_rest("glow", &none, 2.0, 0));
    assert!(close(object.at_rest("fed", &none, 2.0, 0), 0.4), "an export feeds an import");
    assert_eq!(object.at_rest("engine", &none, 2.0, 0), (0.0, false));
    // The constant maps the import whatever it is; the mapping decides
    // whether it is on (`mapping does not controls active` is unset).
    assert!(close(object.at_rest("gated", &none, 2.0, 0), 0.4), "a constant mapping turns it on");
    let values = object.values_at_rest(&none, &["missing".to_owned()], 2.0, 0);
    assert!((values["glow"] - 0.4).abs() < 1e-6 && values["engine"] == 0.0 && values["missing"] == 0.0);
}

/// What one placement adds: its variant, its device state, its hash.
#[test]
fn a_placement_gives_its_variant_device_and_random_constant() {
    use halo3::Halo3Kind::Device;
    let device = Some(DeviceRestValues { position: 1.0, power: 0.0 });
    let inputs = halo3_rest_inputs(5, Some((1, 2)), device);
    let object = halo3_object(Device, 0, Vec::new());
    assert_eq!(object.at_rest("variant", &inputs, 2.0, 5), (1.0, true));
    assert_eq!(object.at_rest("power", &inputs, 2.0, 5), (0.0, false));
    assert_eq!(object.at_rest("locked", &inputs, 2.0, 5), (1.0, true), "unpowered");
    assert_eq!(object.at_rest("loop", &inputs, 2.0, 5), (0.0, false), "open past 0.9");
    let random = object.at_rest("random_constant", &inputs, 2.0, 5).0;
    assert_eq!(random, ((1_664_525u32.wrapping_mul(5).wrapping_add(1_013_904_223)) >> 16) as f32 / 65_535.0);
    assert_ne!(random, object.at_rest("random_constant", &halo3_rest_inputs(6, None, None), 2.0, 6).0);
}

fn gen3_object(game: halo3::RestGame, kind: halo3::Halo3Kind, has_shield: bool) -> ObjectFunctions {
    ObjectFunctions {
        rules: FunctionRules::FirstOfNameAnswers,
        exports: Some(Arc::new(halo3::Halo3TypeExports { game, has_shield, ..halo3_exports(kind, 0) })),
        ..Default::default()
    }
}

/// Reach's and Halo 4's object parts claim their own names: both claim
/// `active_shield_vitality` (the object's shield; Halo 3 does not, the
/// control) and `cinematic_in_progress`; Halo 4 alone claims `age` for
/// every object (seconds over 5: 0.4 at the still's 2 s, where Halo 3's
/// scenery claims none) and the dissolve; Reach's object part does not
/// claim `jetpack_exhaust`, which Halo 3's does, but its biped part does.
/// The seats' power stays unclaimed with no powered seat in every game.
#[test]
fn reach_and_halo_4_objects_read_their_own_object_parts() {
    use halo3::Halo3Kind::*;
    use halo3::RestGame;
    let none = FunctionValues::new();
    let at_rest = |game, kind, shield, name: &str| gen3_object(game, kind, shield).at_rest(name, &none, 2.0, 0);
    for game in [RestGame::Reach, RestGame::Halo4] {
        assert_eq!(at_rest(game, Plain, true, "active_shield_vitality"), (1.0, true), "{game:?}");
        assert_eq!(at_rest(game, Plain, false, "active_shield_vitality"), (0.0, false), "{game:?}");
        assert_eq!(at_rest(game, Plain, false, "alive"), (1.0, true), "{game:?}");
        assert!(gen3_object(game, Plain, false).answers("cinematic_in_progress"), "{game:?}");
        assert_eq!(at_rest(game, Vehicle, false, "driver_seat_power"), (0.0, false), "{game:?}");
        assert!(!gen3_object(game, Vehicle, false).answers("driver_seat_power"), "{game:?}: no powered seat, unclaimed");
    }
    assert!(!gen3_object(RestGame::Halo3, Plain, true).answers("active_shield_vitality"), "Halo 3 claims no active shield");
    let (age, on) = at_rest(RestGame::Halo4, Plain, false, "age");
    assert!((age - 0.4).abs() < 1e-6 && on, "{age}");
    assert!(!gen3_object(RestGame::Reach, Plain, false).answers("age"), "Reach's scenery claims no age");
    assert!(gen3_object(RestGame::Halo4, Plain, false).answers("dissolving_amount"));
    assert!(gen3_object(RestGame::Halo3, Plain, false).answers("jetpack_exhaust"));
    assert!(!gen3_object(RestGame::Reach, Plain, false).answers("jetpack_exhaust"));
    assert!(gen3_object(RestGame::Reach, Biped, false).answers("jetpack_exhaust"));
}

/// Reach's `weapon_compute_function_value` (reach_tag_test 0x140DEC1B0,
/// string id 474, RH-FX): a weapon lying where it was placed is not
/// `turned_on`, since only a weapon in a unit's inventory is, so a loose
/// energy sword starts none of its `blade_effects` attachments (its light
/// volumes, effect and light). Control: Halo 3's loose weapon is turned on
/// (`weapon_compute_function_value`, Ares `items/weapons.cpp:1827`).
#[test]
fn a_loose_reach_weapon_is_not_turned_on() {
    use halo3::Halo3Kind::*;
    use halo3::RestGame;
    let none = FunctionValues::new();
    let (value, _) = gen3_object(RestGame::Reach, Weapon, false).at_rest("turned_on", &none, 2.0, 0);
    assert_eq!(value, 0.0, "Reach: a loose weapon is off");
    assert_eq!(gen3_object(RestGame::Halo3, Weapon, false).at_rest("turned_on", &none, 2.0, 0).0, 1.0, "control: Halo 3's is on");
}
