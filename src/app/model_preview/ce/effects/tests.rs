// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_sim::effects::halo1::random::CeRandom;
#[allow(unused_imports)]
use blam_sim::math::color_math::rgb_colors_interpolate;
#[allow(unused_imports)]
use blam_sim::math::color_math::RgbInterpolation;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::function_slot_of;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Image;
#[allow(unused_imports)]
use blam_sim::physics::point_physics::PointPhysics;
#[allow(unused_imports)]
use blam_sim::render::render_view::ViewFrame;
#[allow(unused_imports)]
use blam_sim::render::render_view::posed_on;
#[allow(unused_imports)]
use blam_sim::effects::halo1::lights::CeEffectLightDef;
#[allow(unused_imports)]
use blam_sim::effects::halo1::lights::CeLight;
#[allow(unused_imports)]
use blam_sim::effects::halo1::lights::read_effect_light;
#[allow(unused_imports)]
use blam_sim::effects::halo1::particle_systems::CePctlDef;
#[allow(unused_imports)]
use blam_sim::effects::halo1::particle_systems::CePctlQuad;
#[allow(unused_imports)]
use blam_sim::effects::halo1::particle_systems::CeRunningSystem;
#[allow(unused_imports)]
use blam_sim::effects::halo1::particle_systems::MOST_SYSTEM_PARTICLES;
#[allow(unused_imports)]
use blam_sim::effects::halo1::particle_systems::UnattachedStart;
#[allow(unused_imports)]
use blam_sim::effects::halo1::particle_systems::new_unattached;
#[allow(unused_imports)]
use blam_sim::effects::halo1::particle_systems::read_pctl_def;
#[allow(unused_imports)]
use blam_sim::effects::halo1::particle_systems::unattached_quads;
#[allow(unused_imports)]
use blam_sim::effects::halo1::particle_systems::update_unattached;
#[allow(unused_imports)]
use blam_sim::effects::halo1::blend::FramebufferBlend;
#[allow(unused_imports)]
use blam_sim::effects::halo1::sprite_sheet::CeSecondaryDraw;
#[allow(unused_imports)]
use blam_sim::effects::halo1::sprite_sheet::CeSecondaryMap;
#[allow(unused_imports)]
use blam_sim::effects::halo1::sprite_sheet::CeSpriteFrame;
#[allow(unused_imports)]
use blam_sim::effects::halo1::sprite_sheet::CeSpriteSheet;
#[allow(unused_imports)]
use blam_sim::effects::halo1::sprite_sheet::read_secondary_map;
#[allow(unused_imports)]
use blam_sim::effects::halo1::sprite_sheet::read_sprite_sheet;
#[allow(unused_imports)]
use blam_sim::effects::halo1::ticks::CeTicks;
#[allow(unused_imports)]
use blam_sim::effects::halo1::ticks::PRE_ROLL;
#[allow(unused_imports)]
use blam_sim::effects::halo1::ticks::STEP;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::argb;
#[allow(unused_imports)]
use blam_sim::math::real_math::perpendicular;
#[allow(unused_imports)]
use blam_sim::math::real_math::cross;
#[allow(unused_imports)]
use blam_sim::math::real_math::dot;
#[allow(unused_imports)]
use blam_sim::math::real_math::unit_or_unchanged;
#[allow(unused_imports)]
use blam_sim::effects::halo1::effects::read::*;
#[allow(unused_imports)]
use blam_sim::effects::halo1::effects::place::*;
#[allow(unused_imports)]
use blam_sim::effects::halo1::effects::events::*;
#[allow(unused_imports)]
use blam_sim::effects::halo1::effects::sim::*;
#[allow(unused_imports)]
use blam_sim::effects::halo1::effects::draw::sprite_basis as ce_sprite_basis;
#[allow(unused_imports)]
use blam_sim::effects::halo1::effects::draw::*;

use blam_sim::effects::halo1::options::ParticleOrientation;

/// `effect_update`'s byte: truncated, then its low eight bits.
#[test]
fn an_event_particle_count_wraps_as_the_byte_it_is_kept_in() {
    assert_eq!(event_particle_count(12.9), 12.0);
    assert_eq!(event_particle_count(255.5), 255.0);
    assert_eq!(
        event_particle_count(256.0),
        0.0,
        "past a byte it comes round"
    );
    assert_eq!(event_particle_count(300.0), 44.0);
}

/// `effects_update` runs per 30 Hz tick however the frames fall: a 120
/// fps frame owes a quarter of one, and the tick lands on the fourth.
#[test]
fn effects_tick_at_30_whatever_the_frame_rate() {
    let inputs = |_| CeObjectInputs {
        outputs: [0.0; 4],
        active: [false; 4],
        change_colors: [[0.0; 3]; 4],
    };
    let mut field = CeParticleField::default();
    field.advance(&[], &CeEventPlays::default(), inputs, CeAdvanceTo { bones: None, ground: 0.0, time: 10.0, load: 0 }, 0);
    let settled = field.tick;
    let mut ticks = Vec::new();
    for frame in 1..=8 {
        field.advance(
            &[],
            &CeEventPlays::default(),
            inputs,
            CeAdvanceTo {
                bones: None,
                ground: 0.0,
                time: 10.0 + frame as f32 / 120.0,
                load: 0,
            },
            0,
        );
        ticks.push(field.tick - settled);
    }
    assert_eq!(ticks, [0, 0, 0, 1, 1, 1, 1, 2]);
}

#[test]
fn a_sprite_turns_as_build_sprite_compute_basis_turns_it() {
    let view = ViewFrame {
        eye: [0.0; 3],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, -1.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };
    // Parallel: across along the way it goes, up square to it and the eye.
    let (across, up) = sprite_basis(ParticleOrientation::ParallelToDirection, [0.0, 2.0, 0.0], [1.0, 0.0, 0.0], &view);
    assert_eq!(across, [0.0, 1.0, 0.0]);
    assert_eq!(up, [0.0, 0.0, 1.0]);
    // Perpendicular, falling: square to world left, not to the eye.
    let (across, up) = sprite_basis(ParticleOrientation::PerpendicularToDirection, [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], &view);
    assert_eq!(across, [1.0, 0.0, 0.0]);
    assert!(dot(up, across).abs() < 1e-6 && dot(up, [0.0, 0.0, 1.0]).abs() < 1e-6);
    // Perpendicular, level: square to world up.
    let (across, _) = sprite_basis(ParticleOrientation::PerpendicularToDirection, [1.0, 0.0, 0.0], [1.0, 0.0, 0.0], &view);
    assert_eq!(across, [0.0, -1.0, 0.0]);
}

#[test]
fn an_event_lets_go_its_particles_along_its_distribution() {
    use Distribution::*;
    assert_eq!(integral(Start, 0.0), 1.0);
    assert_eq!(integral(End, 0.5), 0.0);
    assert_eq!(integral(End, 1.0), 1.0);
    assert_eq!(integral(Constant, 0.25), 0.25);
    assert_eq!(integral(Buildup, 0.5), 0.25);
    assert_eq!(integral(Falloff, 0.5), 0.75);
    assert_eq!(integral(BuildupAndFalloff, 0.5), 0.5);
    assert_eq!(integral(Constant, -1.0), 0.0);
}

/// With `BLAM_TEST_HCEEK`: the Scorpion's cannon has no model, so it stays
/// hidden in the tank and `weapon_effect_new` plays its firing on the tank,
/// object 0, though the triggers are the cannon's, object 1:
/// both triggers fire, and the shell's effect goes at the tank's own
/// markers, `primary trigger` among them, where the barrel is. Its muzzle
/// flash still lights: `light_reconnect_to_map` puts it at the gun's origin,
/// on the tank where the gun is held.
#[test]
fn a_hidden_vehicle_gun_fires_at_the_vehicles_markers() {
    use crate::app::model_preview::harness::kit::{kit_preview, kit_root};
    use crate::core::game::GameId;
    let Some(root) = kit_root(GameId::HaloCe) else {
        return;
    };
    let data = kit_preview(
        &root,
        GameId::HaloCe,
        "vehicles\\scorpion\\scorpion",
        "vehicle",
        *b"vehi",
    );
    let firing = &data.preview.ce.firing;
    assert_eq!(firing.len(), 1, "the cannon's triggers are read");
    assert_eq!(firing[0].object, 1);
    assert_eq!(firing[0].triggers.len(), 2);
    let fire =
        data.preview
            .ce
            .effects
            .iter()
            .find(|effect| {
                effect.object == 0
                    && effect.event.as_ref().is_some_and(|event| {
                        event.path == "vehicles\\scorpion\\scorpion cannon fire"
                    })
            })
            .expect("the cannon's firing effect is listed");
    let markers = &data.preview.markers;
    let at = |position: &[f32; 3], name: Option<&str>| {
        markers.iter().any(|marker| {
            marker.position == *position && name.is_none_or(|name| marker.name == name)
        })
    };
    let placed: Vec<[f32; 3]> = fire
        .locations
        .iter()
        .flatten()
        .map(|location| location.position)
        .collect();
    assert!(
        placed.iter().all(|position| at(position, None)),
        "{placed:?} are not all the tank's markers"
    );
    assert!(
        placed
            .iter()
            .any(|position| at(position, Some("primary trigger"))),
        "{placed:?} misses the barrel"
    );
    assert!(
        data.preview.ce.lights.iter().any(|light| light.object == 1),
        "the cannon's muzzle flash is read"
    );
    // And a shot lights it, as the held rifle's does.
    use blam_sim::effects::halo1::firing::CeShots;
    use blam_sim::effects::halo1::firing::fired_input;
    let functions = data.ce.attached[0]
        .functions
        .as_ref()
        .expect("the cannon's functions");
    let flash = functions
        .output_named("muzzle flash")
        .expect("the cannon's muzzle flash function");
    let mut shots = CeShots::new();
    let lit = |shots: &CeShots, time: f32| {
        let fired = fired_input(firing, shots, data.geometry_id, 1, time);
        let inputs = functions.with_fired(
            functions.inputs_for(&Default::default(), (data.geometry_id, 1)),
            fired,
        );
        functions.outputs(&inputs, time)[flash]
    };
    assert_eq!(lit(&shots, 10.0), 0.0, "unfired, the muzzle is dark");
    shots
        .entry((data.geometry_id, 1))
        .or_default()
        .fire(&firing[0], 0, 1.0, 10.0)
        .expect("the main trigger has a firing effect");
    assert!(lit(&shots, 10.01) > 0.0, "the shot lights the muzzle");
}

/// The effects a step reads are the object's own and then the spawned ones,
/// numbered as one list. Reading them in place must number them exactly as
/// the joined copy did.
#[test]
fn spawned_effects_are_numbered_after_the_objects_own_without_a_copy() {
    let own = [10, 11, 12];
    let spawned = [20, 21];
    let list = blam_sim::effects::halo1::effects::sim::Chained::new(&own, &spawned);
    let joined: Vec<i32> = own.iter().chain(&spawned).copied().collect();
    for (index, want) in joined.iter().enumerate() {
        assert_eq!(list.get(index), Some(want));
    }
    assert_eq!(list.get(joined.len()), None);
    assert_eq!(list.iter().copied().collect::<Vec<_>>(), joined);
    let none: [i32; 0] = [];
    assert_eq!(blam_sim::effects::halo1::effects::sim::Chained::new(&none, &spawned).get(1), Some(&21));
}

/// A particle's effect carries its velocity per tick; what it makes inherits
/// it per second, systems and particles alike.
#[test]
fn a_spawned_effect_hands_on_its_velocity_per_second() {
    let spawn = blam_sim::effects::halo1::effects::place::CeSpawn {
        scales: [1.0; 2],
        color: [1.0; 3],
        velocity: [0.1, 0.0, -0.2],
    };
    let [x, y, z] = spawn.velocity_per_second();
    assert!((x - 3.0).abs() < 1e-4 && y == 0.0 && (z + 6.0).abs() < 1e-4);
}

/// With `BLAM_TEST_HCEEK`: drawing is no step of the simulation. A tiled
/// snapshot draws one frame once per tile on the same slot, so drawing a
/// frame twice and then stepping on must leave the effects' particles and
/// systems, and the object's particle systems, where drawing it once does:
/// a system particle's first sprite is picked from a draw seed of its own,
/// and a particle's undrawn frames count once per clock time.
#[test]
fn drawing_a_frame_twice_leaves_the_simulation_where_drawing_it_once_does() {
    use blam_sim::effects::halo1::particle_systems::CeParticleSystemField;
    use crate::app::model_preview::harness::kit::{kit_preview, kit_root};
    use crate::core::game::GameId;
    let Some(root) = kit_root(GameId::HaloCe) else {
        return;
    };
    let data = kit_preview(
        &root,
        GameId::HaloCe,
        "vehicles\\pelican\\pelican_crashing",
        "vehicle",
        *b"vehi",
    );
    let effects = &data.preview.ce.effects;
    let systems = &data.preview.ce.particle_systems;
    let view = ViewFrame {
        eye: [-20.0, 0.0, 2.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, -1.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };
    let inputs = |_| CeObjectInputs {
        outputs: [1.0; 4],
        active: [true; 4],
        change_colors: [[1.0; 3]; 4],
    };
    let system_inputs = |_| ([1.0; 4], [true; 4], [[1.0; 3]; 4]);
    let plays = CeEventPlays::default();
    // Sprites drawn, and the fields' Debug text after the next frame.
    let run = |draws: usize, size: f32| {
        let mut field = CeParticleField::default();
        let mut pctl = CeParticleSystemField::default();
        let to = |time| CeAdvanceTo {
            bones: None,
            ground: -1000.0,
            time,
            load: 0,
        };
        let mut drawn = 0;
        for frame in 0..40 {
            let time = 10.0 + frame as f32 / 30.0;
            field.advance(effects, &plays, inputs, to(time), 0);
            pctl.advance(systems, system_inputs, to(time), 0);
            for _ in 0..draws {
                drawn += field.quads(effects, None, &view, |_, radius| radius * size).len();
                drawn += field.system_quads(effects, &view, |_| 0.001).len();
                drawn += pctl.quads(systems, &view, |_| 0.001).len();
            }
        }
        (drawn, format!("{field:?}\n{pctl:?}"))
    };
    // Large on screen, and too small to draw, which counts undrawn frames.
    for size in [1000.0, 0.0] {
        let (once_drawn, once) = run(1, size);
        let (twice_drawn, twice) = run(2, size);
        if size > 0.0 {
            assert!(once_drawn > 0, "the crashing pelican draws nothing to test with");
        }
        assert_eq!(twice_drawn, 2 * once_drawn, "at size {size}");
        assert!(once == twice, "drawing twice moved the simulation on, at size {size}");
    }
}

/// With `BLAM_TEST_HCEEK`: one object load reads each effect and particle
/// system once. The attached effects and the event effects used to read
/// through caches of their own, and particle systems through none, so one
/// named twice was decoded twice and its maps uploaded twice (the textures
/// are kept by the definition's `Arc`).
#[test]
fn an_effect_or_system_named_twice_is_read_once() {
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    let Some(source) = kit_source(GameId::HaloCe) else {
        return;
    };
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let mut cache = CeEffectCache::default();
    let effect = "weapons\\flamethrower\\effects\\flame thrower jet";
    let first = cache.effect(&reader, effect).expect("the flamethrower's jet");
    let again = cache.effect(&reader, effect).unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &again));
    let system = "effects\\particle systems\\steam";
    let first = cache.system(&reader, system).expect("the steam system");
    let again = cache.system(&reader, system).unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &again));
}

/// CE-FX-AUDIT: `create in` per location (`sub_526210`, `sub_525640` with
/// `scenario_location_underwater`): air only is made out of the water,
/// water only in it, any anywhere, space only never. Control: with no
/// water sampler (an object preview) air only is made and water only is
/// not.
#[test]
fn create_in_follows_the_water_at_the_location() {
    let below = |point: [f32; 3]| point[2] < 0.0;
    // The object's own location is dry whatever the point: its cluster's fog is no water.
    let water = CeWater { underwater: std::sync::Arc::new(below), located: std::sync::Arc::new(|_| false), current: std::sync::Arc::new(below) };
    let (wet, dry) = ([0.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
    assert!(!CreateIn::AirOnly.allows(Some(&water), wet, true) && CreateIn::AirOnly.allows(Some(&water), dry, true));
    assert!(CreateIn::WaterOnly.allows(Some(&water), wet, true) && !CreateIn::WaterOnly.allows(Some(&water), dry, true));
    assert!(CreateIn::Any.allows(Some(&water), wet, true) && CreateIn::Any.allows(Some(&water), dry, true));
    assert!(!CreateIn::SpaceOnly.allows(Some(&water), dry, true));
    assert!(CreateIn::AirOnly.allows(None, wet, true) && !CreateIn::WaterOnly.allows(None, wet, true), "control: a preview has no water");
    // An effect the object holds asks with the object's location: the
    // same wet point is not under water there (a spawned one, above, is).
    assert!(CreateIn::AirOnly.allows(Some(&water), wet, false) && !CreateIn::WaterOnly.allows(Some(&water), wet, false), "the object's location decides");
}

/// CE-FX-AUDIT, with `BLAM_TEST_HCEEK`: an event's parts run in the tag's
/// order (`effect_generate_parts`, MCC tag_test `sub_526210`: parts outer,
/// location instances inner), so a particle system's and a decal's draws
/// from the effects' random come as the tag lists them. The frag grenade's
/// explosion lists its parts as the tag reads them; control: that order is
/// not the kind-by-kind one (lights, systems, decals) it used to run in.
#[test]
fn an_events_parts_run_in_the_tags_order() {
    use super::read::CePartRef;
    use blam_sim::tag_files::tag_fields::elements;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    let Some(source) = kit_source(GameId::HaloCe) else {
        return;
    };
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let path = "weapons\\frag grenade\\effects\\explosion";
    let def = CeEffectCache::default().effect(&reader, path).expect("the frag grenade's explosion");
    let tag = reader.load(path, "effect", *b"effe").expect("the tag");
    let mut differs = false;
    for (event, read) in elements(tag.root(), "events").iter().zip(&def.events) {
        let kinds: Vec<&str> = elements(*event, "parts")
            .iter()
            .filter_map(|part| part.read_tag_ref_with_group("type").filter(|(_, path)| !path.is_empty()).map(|(group, _)| group))
            .filter_map(|group| match &group.to_be_bytes() {
                b"ligh" => Some("light"),
                b"pctl" => Some("system"),
                b"deca" => Some("decal"),
                _ => None,
            })
            .collect();
        let ours: Vec<&str> = read
            .order
            .iter()
            .map(|part| match part {
                CePartRef::Light(_) => "light",
                CePartRef::System(_) => "system",
                CePartRef::Decal(_) => "decal",
            })
            .collect();
        println!("tag {kinds:?}, ours {ours:?}");
        assert_eq!(ours, kinds, "the parts in the tag's order");
        let mut grouped = ours.clone();
        grouped.sort_by_key(|kind| match *kind {
            "light" => 0,
            "system" => 1,
            _ => 2,
        });
        differs |= grouped != ours;
    }
    assert!(differs, "control: the tag's order is not the kind-by-kind one");
}
