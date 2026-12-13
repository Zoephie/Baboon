//! Halo 3's and ODST's function exporters: what each object type's
//! `*_compute_function_value` gives a placed object at rest, and the values
//! one placement differs by.
//!
//! `object_get_function_value` (Ares `objects/objects.cpp:4022`; MCC
//! `halo3.dll` `sub_1803463B0`, read for this package and the same) asks, in
//! order: a script's value, `""`/`one` (1, on), `zero` (0, off), the type's
//! exporters (`object_type_compute_function_value`, `object_types.cpp:1726`:
//! each part of the type in turn, the object's first), the first function of
//! the name, and, for an object created with a parent (a model variant's
//! child), the parent; else 0 and off. An exporter's value is clamped to
//! [0, 1] and on when above 0.
//!
//! Reach and Halo 4 ask in the same order (the 360's symbolled builds:
//! Reach `object_get_function_value` 0x82B4B2C0, Halo 4 0x82A92870, which
//! asks its `function switches` after the functions, before the parent) and
//! hash `random_constant` the same way; their object parts claim names of
//! their own ([`RestGame`]: Reach `object_compute_function_value`
//! 0x82B52C00, Halo 4 0x82BD95E0). Their unit parts gate the seat powers as
//! Halo 3's does (Reach `unit_compute_function_value` 0x82BA2670, Halo 4
//! 0x82A7B660: claimed only with the seat's power-valid bit) and their
//! device parts read as Halo 3's (Reach `device_compute_function_value`
//! 0x82C30C88). Their other type parts keep Halo 3's tables: every name
//! they claim reads 0 at rest in either game, so a name one claims and the
//! other does not differs only for an object whose own function block
//! makes it.
//!
//! "At rest" is an object just placed and settled: alive, undamaged, nobody
//! in it or holding it, devices where their groups leave them, a few seconds
//! of game time gone (an equipment's `age` has run out).

use super::read::{FunctionValues, TypeExporter};
use crate::app::model_preview::common::fields::{elements, object_block};
use crate::app::model_preview::common::random::{high16_over_65535, lcg_step};
use blam_tags::TagFile;

/// Whose `object_compute_function_value` an object's own part follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RestGame {
    /// Halo 3 and ODST (`OBJECT_REST`).
    Halo3,
    /// Reach (`REACH_OBJECT_REST`).
    Reach,
    /// Halo 4 (`HALO4_OBJECT_REST`).
    Halo4,
}

impl RestGame {
    /// The rules of `game`, none for a game before Halo 3.
    pub(crate) fn of(game: blam_tags::game::GameId) -> Option<Self> {
        use blam_tags::game::GameId;
        match game {
            GameId::Halo3 | GameId::Halo3Odst => Some(Self::Halo3),
            GameId::HaloReach => Some(Self::Reach),
            GameId::Halo4 | GameId::Halo2Amp => Some(Self::Halo4),
            _ => None,
        }
    }
}

/// The game seconds an object has stood at rest when the level is still:
/// the still's moment ([`STILL_TIME`](crate::app::model_preview::next::effects::systems::STILL_TIME)).
const REST_SECONDS: f32 = crate::app::model_preview::next::effects::systems::STILL_TIME;

/// Which of the type parts an object's exporters run through: the object's
/// part always comes first (`object_types.cpp`, each type's
/// `part_definitions`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Halo3Kind {
    Biped,
    Vehicle,
    Weapon,
    Equipment,
    /// A machine, control or light fixture: the device part.
    Device,
    /// A terminal: the device part, then its own, whose names (string ids
    /// 1002–1012) are not read here.
    Terminal,
    Creature,
    /// A giant: the unit part; its own `giant_compute_function_value`
    /// claims its buckling only while above 0, which it is not at rest.
    Giant,
    /// Scenery, crates, effect and sound scenery: the object part alone
    /// (`crate_compute_function_value` and `machine_compute_function_value`
    /// claim nothing).
    Plain,
}

impl Halo3Kind {
    fn of_group(group: u32) -> Self {
        match &group.to_be_bytes() {
            b"bipd" => Self::Biped,
            b"vehi" => Self::Vehicle,
            b"weap" => Self::Weapon,
            b"eqip" => Self::Equipment,
            b"mach" | b"ctrl" | b"lifi" => Self::Device,
            b"term" => Self::Terminal,
            b"crea" => Self::Creature,
            b"gint" => Self::Giant,
            _ => Self::Plain,
        }
    }

    fn is_unit(self) -> bool {
        matches!(self, Self::Biped | Self::Vehicle | Self::Giant)
    }

    fn is_device(self) -> bool {
        matches!(self, Self::Device | Self::Terminal)
    }
}

/// `object_compute_function_value` (Ares `objects.cpp:5507`): every name it
/// claims, with its value at rest. The vitalities, `shield_depleted`,
/// `variant` and `random_constant` are the object's own
/// ([`Halo3TypeExports::idle`], [`halo3_rest_inputs`]).
/// Not followed: `compass` (the placement's facing against the scenario's
/// north), the wall-clock `time_*` and `holiday`, the game engine's
/// `oddball_effect`, `mp_goal_active` and teleporter values (no game engine
/// runs: 0), `flashlights_allowed` (0, as `game_flashlight_magnitude` gives
/// with the flashlight not allowed).
const OBJECT_REST: &[(&str, f32)] = &[
    ("zero", 0.0),
    ("one", 1.0),
    ("current_body_damage", 0.0),
    ("current_shield_damage", 0.0),
    ("body_vitality", 1.0),
    ("shield_depleted", 0.0),
    ("shield_vitality", 1.0),
    ("random_constant", 0.0),
    ("alive", 1.0),
    ("compass", 0.0),
    ("variant", 0.0),
    // `shield_vitality − 1`, clamped: 0 for a shield at full.
    ("object_overshield_amount", 0.0),
    // `compute_electrical_power`: always 1.
    ("electrical_power", 1.0),
    // `compute_all_quiet`: 1 with no loud noise yet.
    ("all_quiet", 1.0),
    ("time_hours", 0.0),
    ("time_minutes", 0.0),
    ("time_seconds", 0.0),
    // `compute_morse_code`: always 1.
    ("morse_code", 1.0),
    ("flashlights_allowed", 0.0),
    ("holiday", 0.0),
    ("oddball_effect", 0.0),
    ("mp_goal_active", 0.0),
    ("scripted_object_function_a", 0.0),
    ("scripted_object_function_b", 0.0),
    ("scripted_object_function_c", 0.0),
    ("scripted_object_function_d", 0.0),
    ("phantom_power", 0.0),
    ("phantom_speed", 0.0),
    ("phantom_on", 0.0),
    ("jetpack_exhaust", 0.0),
    ("teleporter_active", 0.0),
    ("teleporter_blocked", 0.0),
    ("teleporter_cannot_send", 0.0),
    ("teleporter_sent", 0.0),
];

/// Reach's `object_compute_function_value` (the 360's 0x82B52C00, names by
/// its constant string-id table): Halo 3's names but `jetpack_exhaust`
/// (Reach's biped part claims it), with `active_shield_vitality` (the
/// object's own), `cinematic_in_progress`, `in_phantom`,
/// `impending_reinforcement`, `rain_intensity` (the weather's, read 0 [no
/// weather runs]) and the animation functions (no animation plays at
/// rest). `compass` is not followed (0, as Halo 3's).
const REACH_OBJECT_REST: &[(&str, f32)] = &[
    ("zero", 0.0),
    ("one", 1.0),
    ("current_body_damage", 0.0),
    ("current_shield_damage", 0.0),
    ("body_vitality", 1.0),
    ("shield_vitality", 1.0),
    ("active_shield_vitality", 1.0),
    ("object_overshield_amount", 0.0),
    ("alive", 1.0),
    ("compass", 0.0),
    ("variant", 0.0),
    ("random_constant", 0.0),
    ("cinematic_in_progress", 0.0),
    ("shield_depleted", 0.0),
    ("phantom_speed", 0.0),
    ("phantom_power", 0.0),
    ("phantom_on", 0.0),
    ("in_phantom", 0.0),
    ("impending_reinforcement", 0.0),
    ("electrical_power", 1.0),
    ("all_quiet", 1.0),
    ("time_hours", 0.0),
    ("time_minutes", 0.0),
    ("time_seconds", 0.0),
    ("morse_code", 1.0),
    ("holiday", 0.0),
    ("rain_intensity", 0.0),
    ("flashlights_allowed", 0.0),
    ("scripted_object_function_a", 0.0),
    ("scripted_object_function_b", 0.0),
    ("scripted_object_function_c", 0.0),
    ("scripted_object_function_d", 0.0),
    ("animation_event_function_a", 0.0),
    ("animation_event_function_b", 0.0),
    ("animation_event_function_c", 0.0),
    ("animation_event_function_d", 0.0),
    ("animation_object_function_a", 0.0),
    ("animation_object_function_b", 0.0),
    ("animation_object_function_c", 0.0),
    ("animation_object_function_d", 0.0),
    ("oddball_effect", 0.0),
    ("mp_goal_active", 0.0),
    ("teleporter_active", 0.0),
    ("teleporter_blocked", 0.0),
    ("teleporter_cannot_send", 0.0),
    ("teleporter_sent", 0.0),
];

/// Halo 4's `object_compute_function_value` (the 360's 0x82BD95E0, names by
/// its constant string-id table): Reach's, less the game engine's
/// `oddball_effect` and `mp_goal_active` (Halo 4's engine values take
/// their place), with `age` for every object (seconds since its creation
/// over 5: [`Halo3TypeExports::own`]), the dissolve and Megalo values (no
/// dissolve, no Megalo script at rest), `language_over_50` (the visual
/// language's index over 50: 0, English), the clocks `time`, `render_time`
/// and `parent_time` (not followed: 0) and `self_illum_intensity` (the
/// object's self-illumination controller's, none at rest).
const HALO4_OBJECT_REST: &[(&str, f32)] = &[
    ("zero", 0.0),
    ("one", 1.0),
    ("dissolving_amount", 0.0),
    ("dissolving_or_camo", 0.0),
    ("megalo_object_function_0", 0.0),
    ("megalo_object_function_1", 0.0),
    ("megalo_object_function_2", 0.0),
    ("megalo_object_function_3", 0.0),
    ("megalo_object_function_4", 0.0),
    ("megalo_object_function_5", 0.0),
    ("megalo_object_function_6", 0.0),
    ("megalo_object_function_7", 0.0),
    ("megalo_timer_object_function", 0.0),
    ("megalo_timer_object_function_ones", 0.0),
    ("megalo_timer_object_function_tens", 0.0),
    ("megalo_timer_object_function_hundreds", 0.0),
    ("megalo_timer_object_function_present", 0.0),
    ("language_over_50", 0.0),
    ("time", 0.0),
    ("render_time", 0.0),
    ("parent_time", 0.0),
    ("current_body_damage", 0.0),
    ("current_shield_damage", 0.0),
    ("body_vitality", 1.0),
    ("shield_vitality", 1.0),
    ("active_shield_vitality", 1.0),
    ("object_overshield_amount", 0.0),
    ("alive", 1.0),
    ("compass", 0.0),
    ("variant", 0.0),
    ("age", 0.0),
    ("random_constant", 0.0),
    ("cinematic_in_progress", 0.0),
    ("shield_depleted", 0.0),
    ("phantom_speed", 0.0),
    ("phantom_power", 0.0),
    ("phantom_on", 0.0),
    ("in_phantom", 0.0),
    ("impending_reinforcement", 0.0),
    ("electrical_power", 1.0),
    ("all_quiet", 1.0),
    ("time_hours", 0.0),
    ("time_minutes", 0.0),
    ("time_seconds", 0.0),
    ("morse_code", 1.0),
    ("holiday", 0.0),
    ("rain_intensity", 0.0),
    ("flashlights_allowed", 0.0),
    ("self_illum_intensity", 0.0),
    ("scripted_object_function_a", 0.0),
    ("scripted_object_function_b", 0.0),
    ("scripted_object_function_c", 0.0),
    ("scripted_object_function_d", 0.0),
    ("animation_object_function_a", 0.0),
    ("animation_object_function_b", 0.0),
    ("animation_object_function_c", 0.0),
    ("animation_object_function_d", 0.0),
    ("engine_value_a", 0.0),
    ("engine_value_b", 0.0),
    ("engine_value_c", 0.0),
    ("engine_value_d", 0.0),
    ("teleporter_active", 0.0),
    ("teleporter_blocked", 0.0),
    ("teleporter_cannot_send", 0.0),
    ("teleporter_sent", 0.0),
];

/// Reach's and Halo 4's biped parts also claim `jetpack_exhaust` (1 while
/// the gravity scale is under 1: 0 at rest) and `flight_animation_mode`
/// (Reach `biped_compute_function_value` 0x82C04760).
const REACH_BIPED_EXTRA: &[(&str, f32)] = &[("jetpack_exhaust", 0.0), ("flight_animation_mode", 0.0)];

/// `unit_compute_function_value` (Ares `units/units.cpp:952`) for a unit
/// nobody controls. `driver_seat_power` and `gunner_seat_power` it claims
/// only for a unit with that many `powered seats` (`unit_new` sets
/// `seat_power_valid_flags`), so they are not here ([`Halo3TypeExports`]).
/// `weapon_illumination`, `barrel_spin` and `barrel_spin_rate` it passes to
/// a weapon in hand, and no initial weapon is created; the emblem names
/// need a player or the UI shell.
const UNIT_REST: &[(&str, f32)] = &[
    ("crouch", 0.0),
    ("active_camouflage", 0.0),
    ("emp_disabled", 0.0),
    ("boost", 0.0),
    ("aiming_change", 0.0),
    ("horizontal_aiming_change", 0.0),
    ("mouth_aperture", 0.0),
    ("integrated_light_power", 0.0),
    // Alive, and not told it cannot.
    ("can_blink", 1.0),
    ("driver_seat_occupied", 0.0),
    ("gunner_seat_occupied", 0.0),
    // `unit_get_open_amount`: 1 unless opening or closing.
    ("unit_open", 1.0),
    ("unit_closed", 0.0),
    ("vertical_thrust", 0.0),
];

/// `biped_compute_function_value` (Ares `units/bipeds.cpp:768`): `flight`
/// and `combat_status` it always claims. `stunned` only while stunned, and
/// `flying_speed` only for a biped that flies (not followed: not claimed).
const BIPED_REST: &[(&str, f32)] = &[("flight", 0.0), ("combat_status", 0.0)];

/// `vehicle_compute_function_value` (Ares `units/vehicles.cpp:869`), after
/// its physics type's own (`c_vehicle_type_*::compute_function_value`): all
/// at rest with the engine off and no seat powered (a jeep's, tank's or
/// chopper's `engine_power` is off with `seat_power[0]` at 0). The type
/// names are claimed here whatever the vehicle's physics type; a ghost's
/// `anti_gravity_engine_position` runs with the game clock and a hornet's
/// `gear_position` starts where its physics leaves it, both read 0
/// (not followed). `boost` the unit part claims first.
const VEHICLE_REST: &[(&str, f32)] = &[
    ("mean_antigrav", 0.0),
    ("jump", 0.0),
    ("wingtip_contrail", 0.0),
    ("emitting", 0.0),
    ("surge", 0.0),
    ("phase", 0.0),
    ("engine_power", 0.0),
    ("engine_power_left", 0.0),
    ("engine_power_right", 0.0),
    ("engine_rpm", 0.0),
    ("engine_cruising", 0.0),
    ("speed_absolute", 0.0),
    ("tread_grind", 0.0),
    ("left_tread_position", 0.0),
    ("right_tread_position", 0.0),
    ("left_tread_velocity", 0.0),
    ("right_tread_velocity", 0.0),
    ("front_left_tire_position", 0.0),
    ("front_right_tire_position", 0.0),
    ("back_left_tire_position", 0.0),
    ("back_right_tire_position", 0.0),
    ("front_left_tire_velocity", 0.0),
    ("front_right_tire_velocity", 0.0),
    ("back_left_tire_velocity", 0.0),
    ("back_right_tire_velocity", 0.0),
    ("turn_absolute", 0.0),
    ("thrust", 0.0),
    ("hover", 0.0),
    ("anti_gravity_strength", 0.0),
    ("anti_gravity_engine_position", 0.0),
    ("gear_position", 0.0),
    ("wingtip_contrail_new", 0.0),
];

/// `weapon_compute_function_value` (Ares `items/weapons.cpp:1827`) for a
/// weapon lying where it was placed: unpowered (`weapon_new` leaves
/// `current_power` 0), cold, not fired, not in a hand nor stowed, age 0, so
/// `turned_on`. Its ammunition is the magazines' ([`Halo3TypeExports`]).
const WEAPON_REST: &[(&str, f32)] = &[
    ("ready", 0.0),
    ("overheated", 0.0),
    ("power", 0.0),
    ("active_camouflage", 0.0),
    ("flashlight_intensity", 0.0),
    ("heat", 0.0),
    ("turned_on", 1.0),
    ("turning_on", 0.0),
    ("illumination", 0.0),
    ("primary_ammunition", 0.0),
    ("secondary_ammunition", 0.0),
    ("primary_ammunition_ones", 0.0),
    ("primary_ammunition_tens", 0.0),
    ("primary_ejection_port", 0.0),
    ("secondary_ejection_port", 0.0),
    ("primary_rate_of_fire", 0.0),
    ("secondary_rate_of_fire", 0.0),
    ("primary_barrel_firing", 0.0),
    ("secondary_barrel_firing", 0.0),
    ("primary_barrel_firing_single", 0.0),
    ("primary_barrel_firing_dual_left", 0.0),
    ("primary_barrel_firing_dual_right", 0.0),
    ("primary_firing", 0.0),
    ("secondary_firing", 0.0),
    ("primary_charged", 0.0),
    ("secondary_charged", 0.0),
    ("age", 0.0),
    ("primary_trigger_down", 0.0),
    ("secondary_trigger_down", 0.0),
    ("barrel_spin", 0.0),
    ("barrel_spin_rate", 0.0),
    ("weapon_battery_empty", 0.0),
    ("bomb_arming_amount", 0.0),
    ("bomb_is_unarmed", 0.0),
    ("bomb_is_arming", 0.0),
    ("bomb_is_armed", 0.0),
    ("warthog_chaingun_illumination", 0.0),
    ("stowed", 0.0),
];

/// `equipment_compute_function_value` (Ares `items/equipment.cpp:460`):
/// `age` is the seconds since creation over the birth period, run out at
/// rest. `death` only a proximity mine claims, once used.
const EQUIPMENT_REST: &[(&str, f32)] = &[("age", 1.0)];

/// `device_compute_function_value` (Ares `devices/devices.cpp:439`) for a
/// device standing still at its groups' values: `position`, `power`,
/// `locked` and `loop` follow them ([`halo3_rest_inputs`]); these are what
/// a placement with neither `initially open` nor `initially off` gives.
const DEVICE_REST: &[(&str, f32)] = &[
    ("position", 0.0),
    ("power", 1.0),
    ("change_in_power", 0.0),
    ("change_in_position", 0.0),
    ("locked", 0.0),
    ("delay", 0.0),
    ("loop", 1.0),
];

/// `creature_compute_function_value` (Ares `creatures/creatures.cpp:323`).
const CREATURE_REST: &[(&str, f32)] = &[("shooting", 0.0)];

/// What a Halo 3 or ODST object's type exports at rest: its parts' tables
/// and what of its definition and model decides the rest.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Halo3TypeExports {
    /// Whose object part comes first.
    pub(super) game: RestGame,
    pub(super) kind: Halo3Kind,
    /// The model's damage info has a body / a shield
    /// (`object_initialize_vitality`, Ares `damage.cpp:636`).
    pub(super) has_body: bool,
    pub(super) has_shield: bool,
    /// The model's variants.
    pub(super) variants: usize,
    /// The unit's `powered seats`.
    pub(super) powered_seats: usize,
    /// A weapon's first two magazines: rounds loaded at creation
    /// (`weapon_new`: `min(rounds total initial, rounds loaded maximum)`)
    /// and the maximum.
    pub(super) magazines: [Option<(i32, i32)>; 2],
}

impl Halo3TypeExports {
    /// For `object` of `game` (its group decides the parts) and its `model`.
    pub(super) fn of(game: RestGame, object: &TagFile, model: Option<&TagFile>) -> Self {
        let kind = Halo3Kind::of_group(object.header.group_tag);
        let damage = model.and_then(|model| elements(model.root(), "new damage info").first().copied());
        // Halo 3 holds the maximums in the damage info itself; Reach and
        // Halo 4 in its `body` and `shield` structs.
        let vitality = |field: &str, holder: &str| {
            damage
                .and_then(|damage| damage.read_real(field).or_else(|| damage.descend(holder).and_then(|s| s.read_real(field))))
                .unwrap_or(0.0)
        };
        let powered_seats = object_block(object, "powered seats").map_or(0, |holder| elements(holder, "powered seats").len());
        let magazines = object_block(object, "magazines").map(|holder| elements(holder, "magazines")).unwrap_or_default();
        let magazine = |index: usize| {
            let magazine = magazines.get(index)?;
            let maximum = magazine.read_int_any("rounds loaded maximum").unwrap_or(0) as i32;
            let initial = magazine.read_int_any("rounds total initial").unwrap_or(0) as i32;
            Some((initial.min(maximum), maximum))
        };
        Self {
            game,
            kind,
            has_body: vitality("maximum vitality", "body") > 0.0,
            has_shield: vitality("maximum shield vitality", "shield") > 0.0,
            variants: model.map_or(0, |model| elements(model.root(), "variants").len()),
            powered_seats,
            magazines: [magazine(0), magazine(1)],
        }
    }

    fn tables(&self) -> Vec<&'static [(&'static str, f32)]> {
        let mut tables = vec![match self.game {
            RestGame::Halo3 => OBJECT_REST,
            RestGame::Reach => REACH_OBJECT_REST,
            RestGame::Halo4 => HALO4_OBJECT_REST,
        }];
        if self.kind.is_unit() {
            tables.push(UNIT_REST);
        }
        match self.kind {
            Halo3Kind::Biped => {
                tables.push(BIPED_REST);
                if self.game != RestGame::Halo3 {
                    tables.push(REACH_BIPED_EXTRA);
                }
            }
            Halo3Kind::Vehicle => tables.push(VEHICLE_REST),
            Halo3Kind::Weapon => tables.push(WEAPON_REST),
            Halo3Kind::Equipment => tables.push(EQUIPMENT_REST),
            Halo3Kind::Creature => tables.push(CREATURE_REST),
            _ => {}
        }
        if self.kind.is_device() {
            tables.push(DEVICE_REST);
        }
        tables
    }

    /// What the object's own state gives a name its tables hold, where it
    /// is not the table's constant.
    fn own(&self, name: &str) -> Option<f32> {
        let flag = |on: bool| f32::from(u8::from(on));
        let ammunition = |magazine: Option<(i32, i32)>| match magazine {
            Some((loaded, maximum)) if maximum != 0 => (loaded as f32 / maximum as f32).clamp(0.0, 1.0),
            _ => 0.0,
        };
        let primary_rounds = self.magazines[0].map(|(loaded, _)| loaded);
        Some(match name {
            "body_vitality" => flag(self.has_body),
            "shield_vitality" | "active_shield_vitality" => flag(self.has_shield),
            // Halo 4's object part: seconds since creation over 5. Its
            // equipment's `age` is this one: the object part answers first.
            "age" if self.game == RestGame::Halo4 => REST_SECONDS / 5.0,
            // `variant_index` 0: `(0 + 1) / count`.
            "variant" if self.variants > 0 => 1.0 / self.variants as f32,
            // Reach's `weapon_compute_function_value` (reach_tag_test
            // 0x140DEC1B0, string id 474): `turned_on` is 1 only while the
            // weapon is in a unit's inventory (`sub_140E26470`: item state
            // 1, `inventory_unit_index` set), not holstered and done turning
            // on; a weapon lying where it was placed reads 0 (Halo 3's
            // `weapon_compute_function_value` gives it 1).
            "turned_on" if self.kind == Halo3Kind::Weapon && self.game == RestGame::Reach => 0.0,
            "primary_ammunition" if self.kind == Halo3Kind::Weapon => ammunition(self.magazines[0]),
            "secondary_ammunition" if self.kind == Halo3Kind::Weapon => ammunition(self.magazines[1]),
            "primary_ammunition_ones" if self.kind == Halo3Kind::Weapon => primary_rounds.map_or(0.0, |r| r.rem_euclid(10) as f32 * 0.1),
            "primary_ammunition_tens" if self.kind == Halo3Kind::Weapon => primary_rounds.map_or(0.0, |r| (r / 10).rem_euclid(10) as f32 * 0.1),
            _ => return None,
        })
    }
}

impl TypeExporter for Halo3TypeExports {
    fn idle(&self, name: &str) -> Option<f32> {
        if self.kind.is_unit() {
            let seat = match name {
                "driver_seat_power" => Some(0),
                "gunner_seat_power" => Some(1),
                _ => None,
            };
            if let Some(seat) = seat {
                // Nobody in it: unpowered, and claimed only for a seat the
                // unit powers.
                return (seat < self.powered_seats).then_some(0.0);
            }
        }
        let claimed = self.tables().into_iter().flat_map(|table| table.iter()).find(|(export, _)| *export == name)?;
        Some(self.own(name).unwrap_or(claimed.1).clamp(0.0, 1.0))
    }
}

/// A device's rest state, as [`halo3_rest_inputs`] reads it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DeviceRestValues {
    pub(crate) position: f32,
    pub(crate) power: f32,
}

/// What one placed object answers differently from its definition's other
/// objects at rest: `random_constant` (`((1664525 · object + 1013904223)
/// >> 16) / 65535`; the game hashes the object's datum handle, which the
/// preview has not got, so `object` stands in), `variant`
/// (`(variant_index + 1) / variants`, clamped), and a device's `position`,
/// `power`, `locked` (`power == 0`; a machine's own locks are not read) and
/// `loop` (`position <= 0.9`).
pub(crate) fn halo3_rest_inputs(object: u32, variant: Option<(usize, usize)>, device: Option<DeviceRestValues>) -> FunctionValues {
    let mut inputs = FunctionValues::new();
    inputs.insert("random_constant".to_owned(), high16_over_65535(lcg_step(object)));
    if let Some((index, count)) = variant
        && count > 0
    {
        inputs.insert("variant".to_owned(), ((index + 1).min(count) as f32 / count as f32).clamp(0.0, 1.0));
    }
    if let Some(device) = device {
        inputs.insert("position".to_owned(), device.position.clamp(0.0, 1.0));
        inputs.insert("power".to_owned(), device.power.clamp(0.0, 1.0));
        inputs.insert("locked".to_owned(), f32::from(u8::from(device.power == 0.0)));
        inputs.insert("loop".to_owned(), f32::from(u8::from(device.position <= 0.9)));
    }
    inputs
}

/// `object`'s functions with `game`'s exporters at rest, or none for a tag
/// with no `functions` block. `model` is the object's, for its damage info
/// and variants.
pub(crate) fn read_gen3_object_functions(game: RestGame, object: &TagFile, model: Option<&TagFile>) -> Option<super::ObjectFunctions> {
    let mut functions = super::read_object_functions(object, model)?;
    functions.rules = super::FunctionRules::FirstOfNameAnswers;
    functions.exports = Some(std::sync::Arc::new(Halo3TypeExports::of(game, object, model)));
    Some(functions)
}

/// For tests outside this module: an object of group `group` (its powered
/// seats `powered_seats`, one variant) whose functions are each
/// `(import, export, constant)`, a constant curve of its import.
#[cfg(test)]
pub(crate) fn halo3_test_functions(group: [u8; 4], powered_seats: usize, functions: &[(&str, &str, f32)]) -> super::ObjectFunctions {
    use super::read::{FunctionFlags, ObjectFunction};
    let constant = |value: f32| {
        let function = blam_tags::tag_function::H2Function::new_constant(value);
        let encoding = blam_tags::tag_function::FunctionEncoding::H2;
        std::sync::Arc::new(blam_tags::TagFunction::parse_encoded(encoding, &function.to_bytes()).expect("a constant parses"))
    };
    super::ObjectFunctions {
        functions: functions
            .iter()
            .map(|(import, export, value)| ObjectFunction {
                flags: FunctionFlags::default(),
                import: (*import).to_owned(),
                export: (*export).to_owned(),
                turn_off_with: String::new(),
                range: String::new(),
                min_value: 0.0,
                function: constant(*value),
                scale_by: String::new(),
            })
            .collect(),
        switches: Vec::new(),
        rules: super::FunctionRules::FirstOfNameAnswers,
        exports: Some(std::sync::Arc::new(Halo3TypeExports {
            game: RestGame::Halo3,
            kind: Halo3Kind::of_group(u32::from_be_bytes(group)),
            has_body: true,
            has_shield: false,
            variants: 1,
            powered_seats,
            magazines: [None, None],
        })),
    }
}
