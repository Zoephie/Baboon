// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_tags::math::real_math::perpendicular;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::function_slot_of;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::FunctionValues;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::MarkerFrame;
#[allow(unused_imports)]
use blam_tags::math::real_math::cross;
#[allow(unused_imports)]
use blam_tags::math::real_math::dot;
#[allow(unused_imports)]
use blam_tags::math::real_math::unit_by_reciprocal;
#[allow(unused_imports)]
use blam_sim::effects::effects::times::*;
#[allow(unused_imports)]
use blam_sim::effects::effects::parts::*;
#[allow(unused_imports)]
use blam_sim::effects::effects::object::*;
#[allow(unused_imports)]
use blam_sim::effects::effects::events::*;
#[allow(unused_imports)]
use blam_sim::effects::effects::placement::*;

use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use blam_tags::{TagFieldData, TagFile};

fn location() -> MarkerFrame {
    // Facing +Y, its left along -X.
    MarkerFrame {
        axes: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        position: [1.0, 2.0, 3.0],
        node: 4,
        bind: None,
    }
}

fn times(events: &[([f32; 2], [f32; 2])], loop_start: usize, parallel: bool) -> EffectTimes {
    let events = events
        .iter()
        .map(|(delay, duration)| EventTime::of(*delay, *duration))
        .collect();
    EffectTimes {
        events,
        loop_start,
        parallel,
        once: false,
        offset: 0.0,
        rolls: None,
    }
}

/// A part asked to be nonviolent is not made, whether it says so in its
/// `violence mode` or, in Halo 2, in its second `create in`.
#[test]
fn a_nonviolent_part_is_not_made_in_either_naming() {
    for (game, violence) in [("halo2_mcc", "create in#1"), ("halo3_mcc", "violence mode")] {
        let mut tag = TagFile::new(
            crate::core::bundled::locate_definitions_root()
                .join(game)
                .join("effect.json"),
        )
        .unwrap_or_else(|error| panic!("{game} effect: {error:?}"));
        for block in ["events", "events[0]/parts"] {
            let mut root = tag.root_mut();
            let mut field = root
                .field_path_mut(block)
                .unwrap_or_else(|| panic!("{game}: {block}"));
            field.as_block_mut().unwrap().add_element();
        }
        let runs = |tag: &TagFile| {
            let part = tag.root().descend("events[0]/parts[0]").unwrap();
            assert_eq!(part_violence(part), violence, "{game}");
            part_runs(part)
        };
        for (value, made) in [(2, false), (0, true)] {
            let path = format!("events[0]/parts[0]/{violence}");
            let mut root = tag.root_mut();
            let mut field = root
                .field_path_mut(&path)
                .unwrap_or_else(|| panic!("{game}: {path}"));
            field
                .set(TagFieldData::ShortEnum { value, name: None })
                .unwrap();
            assert_eq!(runs(&tag), made, "{game}: violence {value}");
        }
    }
}

/// An instant response's transition effect plays at the marker its response
/// names, which the effect's `replace` locations take: `effect marker name`,
/// or in Reach the generic or specific effect marker.
#[test]
fn an_instant_responses_effect_takes_the_marker_named_beside_it() {
    for (game, effect, marker) in [
        ("halo2_mcc", "transition effect", "effect marker name"),
        ("halo3_mcc", "transition effect (generic)", "effect marker name"),
        ("halo3_mcc", "transition effect (specific)", "effect marker name"),
        ("halo3odst_mcc", "delay effect", "delay effect marker name"),
        ("haloreach_mcc", "transition effect (generic)", "generic effect marker"),
        ("haloreach_mcc", "transition effect (specific)", "specific effect marker"),
    ] {
        let mut tag = TagFile::new(
            crate::core::bundled::locate_definitions_root()
                .join(game)
                .join("model.json"),
        )
        .unwrap_or_else(|error| panic!("{game} model: {error:?}"));
        // Reach keeps its instant responses in its own `damage info`.
        let info = if game == "haloreach_mcc" {
            "damage info"
        } else {
            "new damage info"
        };
        let response = format!("{info}[0]/damage sections[0]/instant responses[0]");
        for block in [
            info.to_owned(),
            format!("{info}[0]/damage sections"),
            format!("{info}[0]/damage sections[0]/instant responses"),
        ] {
            let mut root = tag.root_mut();
            let mut field = root
                .field_path_mut(&block)
                .unwrap_or_else(|| panic!("{game}: {block}"));
            if let Some(mut block) = field.as_block_mut() {
                block.add_element();
            }
        }
        let set = |tag: &mut TagFile, field: &str, data: TagFieldData| {
            let path = format!("{response}/{field}");
            let mut root = tag.root_mut();
            root.field_path_mut(&path)
                .unwrap_or_else(|| panic!("{game}: {path}"))
                .set(data)
                .unwrap_or_else(|error| panic!("{game}: {path}: {error:?}"));
        };
        set(
            &mut tag,
            effect,
            TagFieldData::TagReference(blam_tags::TagReferenceData {
                group_tag_and_name: Some((u32::from_be_bytes(*b"effe"), r"fx\boom".to_owned())),
            }),
        );
        set(
            &mut tag,
            marker,
            TagFieldData::StringId(blam_tags::StringIdData {
                string: "damage_marker".to_owned(),
            }),
        );
        let mut found = Vec::new();
        collect_event_effects(tag.root(), &mut found);
        let found = found
            .iter()
            .find(|found| found.field == effect)
            .unwrap_or_else(|| panic!("{game}: {effect} in {found:?}"));
        assert_eq!(found.marker, "damage_marker", "{game}: {effect}");
    }
}

#[test]
fn an_effect_restarts_each_time_its_function_comes_on() {
    let mut onsets = EffectOnsets::default();
    let values = |value: f32| FunctionValues::from([("on".to_owned(), value)]);
    let of =
        |onsets: &mut EffectOnsets, value, time| onsets.of(0, "on", Some(&values(value)), time);
    assert_eq!(of(&mut onsets, 1.0, 5.0), 0.0, "on from the start");
    assert_eq!(of(&mut onsets, 0.0, 6.0), 0.0);
    assert_eq!(of(&mut onsets, 1.0, 7.0), 7.0);
    assert_eq!(of(&mut onsets, 1.0, 8.0), 7.0);
    assert_eq!(of(&mut onsets, 1.0, 2.0), 0.0, "the clock went back");
    assert_eq!(onsets.of(0, "", None, 9.0), 0.0);
}

#[test]
fn seconds_run_from_an_events_delay_and_a_tick_runs_from_the_start() {
    let two = times(
        &[([1.0, 1.0], [2.0, 2.0]), ([0.0, 0.0], [3.0, 3.0])],
        0,
        false,
    );
    assert_eq!(two.elapsed(0, 0.5), None);
    assert_eq!(two.elapsed(0, 2.5), Some(1.5));
    assert_eq!(two.elapsed(1, 4.0), Some(1.0));
    let tick = times(&[([0.0, 0.0], [0.0, 0.0])], 0, false);
    assert_eq!(tick.elapsed(0, 7.0), Some(7.0));
}

#[test]
fn a_delayed_tick_of_an_event_is_found_however_late_it_was_played() {
    let delayed = EffectTimes {
        once: true,
        ..times(&[([0.1, 0.1], [0.0, 0.0])], 0, false)
    };
    let inside = delayed.begins_within(0, 0.05, 0.11).unwrap();
    assert!(delayed.age(0, inside).is_some());
    // However late it was played, the step that holds its tick, taken from
    // the clock as the onset's offsets, still finds it: the times are
    // compared relative to the onset, never as onset plus delay.
    for at in 0..3000 {
        let onset = 100.0 + at as f32 * 0.1169;
        let (from, to) = ((onset + 0.05) - onset, (onset + 0.11) - onset);
        assert!(
            delayed.begins_within(0, from, to).is_some(),
            "played at {onset}: {from}..{to}"
        );
    }
}

#[test]
fn a_step_longer_than_an_event_still_sees_it_begin() {
    let two = times(
        &[([0.0, 0.0], [0.0, 0.0]), ([0.0, 0.0], [0.0, 0.0])],
        0,
        false,
    );
    assert_eq!(two.begins_within(1, 0.0, 0.05), Some(ONE_TICK * 1.5));
    assert_eq!(two.begins_within(0, -0.01, 0.05), Some(ONE_TICK * 0.5));
    // Run once, an event that has begun does not begin again.
    let once = EffectTimes { once: true, ..two };
    assert_eq!(once.begins_within(1, 0.05, 0.1), None);
    assert_eq!(once.begins_within(0, 0.0, 0.05), None, "already begun");
}

/// A looping one-tick event begins again every cycle, and a frame longer
/// than the tick it lasts still sees each of those onsets, not only the
/// first.
#[test]
fn a_looping_one_tick_event_is_seen_on_every_cycle_by_a_long_frame() {
    // A tick after a delay of 0.2 s, then a second event of 0.3 s, looping
    // from the second: the first runs in the first pass only.
    let looping = times(
        &[([0.2, 0.2], [0.0, 0.0]), ([0.1, 0.1], [0.0, 0.0])],
        0,
        false,
    );
    let cycle = looping.once();
    let dt = 1.0 / 30.0;
    // Stepping at 30 fps across three cycles, the event is found each cycle.
    let mut found = 0;
    let mut from = 0.0f32;
    while from < cycle * 3.0 {
        if let Some(inside) = looping.begins_within(1, from, from + dt) {
            assert!(looping.age(1, inside).is_some(), "{inside} is inside the event");
            found += 1;
        }
        from += dt;
    }
    assert_eq!(found, 3);
    let from_second = times(
        &[([0.2, 0.2], [0.0, 0.0]), ([0.1, 0.1], [0.0, 0.0])],
        1,
        false,
    );
    let first = from_second.once();
    assert!(from_second.begins_within(0, first, first + 10.0).is_none(), "before the loop start: once");
    assert!(from_second.begins_within(1, first, first + 0.2).is_some());
}

/// With a loop start, `since_begun` and `elapsed` walk the cycles as `age`
/// does: whenever `age` says the event runs, both say it has begun.
#[test]
fn since_begun_and_elapsed_follow_the_loop_start_as_age_does() {
    let looping = times(
        &[([0.0, 0.0], [1.0, 1.0]), ([0.5, 0.5], [2.0, 2.0])],
        1,
        false,
    );
    for step in 0..400 {
        let time = step as f32 * 0.025;
        if looping.age(1, time).is_some() {
            let since = looping.since_begun(1, time);
            assert!(since.is_some(), "{time}: running, so begun");
            let elapsed = looping.elapsed(1, time).unwrap();
            assert!(elapsed <= 2.0 + 1e-3, "{time}: {elapsed} within its duration");
            assert!((since.unwrap() - elapsed).abs() < 1e-3, "{time}");
        }
    }
}

/// A cheap particle part is made out of the environment, violence and
/// camera it asks for, and kept out only when disabled; any other part
/// keeps all four tests.
#[test]
fn a_cheap_particle_part_skips_all_but_the_disabled_test() {
    let volume = u32::from_be_bytes(*b"ltvl");
    assert!(
        part_made(CHEAP_PARTICLE_EMITTER, false, false),
        "under water, first person: still made"
    );
    assert!(!part_made(volume, false, false), "another part is not");
    assert!(
        !part_made(CHEAP_PARTICLE_EMITTER, true, true),
        "disabled for debugging"
    );
    assert!(part_made(volume, true, false));
}

#[test]
fn a_named_vector_sits_at_the_object_and_points_its_way() {
    let down = part_markers(&[], "gravity", true);
    assert_eq!(down[0].position, [0.0; 3]);
    assert_eq!(down[0].axes[0], [0.0, 0.0, -1.0]);
    assert_eq!(part_markers(&[], "up", true)[0].axes[0], [0.0, 0.0, 1.0]);
    assert_eq!(
        part_markers(&[], "backward", true)[0].axes[0],
        [-1.0, 0.0, 0.0]
    );
}

#[test]
fn a_looping_effect_needs_its_marker_unless_it_asks_for_the_root() {
    assert!(part_markers(&[], "fx_vent", false).is_empty());
    assert_eq!(part_markers(&[], "root", false).len(), 1);
}

#[test]
fn a_real_marker_of_that_name_wins() {
    let marker = RenderModelPreviewMarker {
        name: "up".to_owned(),
        node_index: 3,
        position: [1.0, 2.0, 3.0],
        axes: axes_of_vector([1.0, 0.0, 0.0]),
        scale: 1.0,
        only_under: None,
    };
    assert_eq!(
        part_markers(&[marker], "up", true)[0].position,
        [1.0, 2.0, 3.0]
    );
}

fn attachment(vectors: bool) -> ObjectEffect {
    ObjectEffect {
        path: String::new(),
        marker: "fx_anchor".to_owned(),
        scale_by: String::new(),
        secondary_by: String::new(),
        change_color: None,
        once: false,
        vectors,
        vectors_at_origin: false,
        vector_up_in_world: false,
        offset: 0.0,
    }
}

fn named(name: &str, node_index: i16, position: [f32; 3]) -> RenderModelPreviewMarker {
    RenderModelPreviewMarker {
        name: name.to_owned(),
        node_index,
        position,
        axes: WORLD_AXES,
        scale: 1.0,
        only_under: None,
    }
}

fn at_rest(marker: &RenderModelPreviewMarker) -> (MarkerFrame, usize) {
    (
        MarkerFrame {
            axes: marker.axes,
            position: marker.position,
            node: marker.node_index,
            bind: None,
        },
        0,
    )
}

/// Reach's `build_gravity_effect_vectors` in the at-marker mode (an event's
/// `effect_new_attached_from_marker_name`): `up` and `gravity` sit at the
/// attachment's marker, on its node, facing up and down, even where the
/// model has a marker of that name; H3's attachment has no vectors.
#[test]
fn a_reach_attachment_finds_its_vectors_at_its_marker_before_any_marker() {
    let markers = [
        named("fx_anchor", 2, [1.0, 2.0, 3.0]),
        named("gravity", 1, [4.0, 5.0, 6.0]),
    ];
    let up = attachment(true).locations(&markers[..1], "up", &at_rest);
    assert_eq!(up.len(), 1);
    assert_eq!((up[0].position, up[0].node_index), ([1.0, 2.0, 3.0], 2));
    assert_eq!(
        up[0].axes,
        [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        "forward, left, up"
    );
    let down = attachment(true).locations(&markers, "gravity", &at_rest);
    assert_eq!(
        down[0].position,
        [1.0, 2.0, 3.0],
        "the vector, not the `gravity` marker"
    );
    assert_eq!(
        down[0].axes,
        [[0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]]
    );
    assert!(
        attachment(false)
            .locations(&markers, "up", &at_rest)
            .is_empty(),
        "H3: a looping effect needs its marker"
    );
    assert_eq!(
        attachment(false).locations(&markers, "gravity", &at_rest)[0].position,
        [4.0, 5.0, 6.0]
    );
    assert_eq!(
        attachment(true).locations(&markers, "fx_anchor", &at_rest)[0].axes,
        WORLD_AXES,
        "a marker is a marker"
    );
}

/// The vector is the world's: on an object turned onto its side it is
/// turned back into the object's space, so it still faces world up.
#[test]
fn a_vector_faces_the_worlds_way_on_a_turned_object() {
    // The object's x stays, its y is the world's z and its z the world's -y.
    let turn = |[x, y, z]: [f32; 3]| [x, -z, y];
    let turned = |marker: &RenderModelPreviewMarker| {
        (
            MarkerFrame {
                axes: marker.axes.map(turn),
                position: turn(marker.position),
                node: 0,
                bind: None,
            },
            0,
        )
    };
    let up = attachment(true).locations(&[], "up", &turned);
    assert_eq!(
        up[0].axes[0],
        [0.0, 1.0, 0.0],
        "the object's y is the world's up"
    );
    assert_eq!(turned(&up[0]).0.axes[0], [0.0, 0.0, 1.0]);
}

#[test]
fn an_events_effect_runs_once_and_an_attachment_loops() {
    let looped = times(&[([0.0, 0.0], [2.0, 2.0])], 0, false);
    assert!(looped.age(0, 3.0).is_some());
    let once = EffectTimes {
        once: true,
        ..times(&[([0.0, 0.0], [2.0, 2.0])], 0, false)
    };
    assert!(once.age(0, 1.0).is_some());
    assert_eq!(once.age(0, 3.0), None);
    assert!(once.moves());
}

#[test]
fn an_attached_objects_event_effect_moves_to_its_owner_and_a_function_of_its_own_does_not() {
    let (mut function, mut object) = ("firing effect: firing".to_owned(), 3);
    adopt_event_function("gun", &mut function, &mut object);
    assert_eq!(
        (function.as_str(), object),
        ("gun: firing effect: firing", 0)
    );
    assert!(is_event_function("gun: firing effect: firing"));
    let (mut function, mut object) = ("power".to_owned(), 3);
    adopt_event_function("gun", &mut function, &mut object);
    assert_eq!((function.as_str(), object), ("power", 3));
}

#[test]
fn an_events_effect_is_named_by_its_field_and_tag() {
    assert_eq!(
        event_function_name("firing effect", "objects\\weapons\\fx\\firing"),
        "firing effect: firing"
    );
}

/// Each game's effect postprocess, by game: Halo 3's, ODST's and Halo 2
/// Anniversary MP's bake a duration that can be 0 to a tick, and Reach's
/// scrubber does too (`s_effect_scrubber::build_flags`, the 360's
/// 0x83082A30, though its `fix_events` is empty: REACH-FX-AUDIT batch 4);
/// Halo 4's leaves it as authored.
#[test]
fn each_game_bakes_event_durations_as_its_postprocess_does() {
    
    use crate::core::game::GameId;
    let bakes = |game| crate::app::model_preview::load::rules(Some(game)).sim.particles.bakes_event_durations;
    assert!(bakes(GameId::Halo3));
    assert!(bakes(GameId::Halo3Odst));
    assert!(bakes(GameId::Halo2Amp));
    assert!(bakes(GameId::HaloReach));
    assert!(!bakes(GameId::Halo4));
}

/// With `BLAM_TEST_HREK` and `BLAM_TEST_H3EK`: a kit effect read through
/// `EffectTimes::read` takes its game's bake, event by event.
#[test]
fn a_kit_effects_durations_follow_its_games_bake() {
    use crate::app::export::geometry::load_referenced_tag_from_source;
    
    use crate::core::game::GameId;
    for (game, path) in [
        (GameId::HaloReach, r"objects\equipment\armor_lockup\fx\looping"),
        (GameId::Halo3, r"objects\weapons\support_low\brute_shot\fx\detonation"),
    ] {
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(game) else {
            eprintln!("skipped {game:?}: no kit");
            continue;
        };
        let effect = load_referenced_tag_from_source(&source, path, "effect", *b"effe").unwrap();
        let baked = crate::app::model_preview::load::rules(Some(game)).sim.particles.bakes_event_durations;
        let times = EffectTimes::read(effect.root(), baked);
        let events = elements(effect.root(), "events");
        assert_eq!(times.events.len(), events.len(), "{game:?}");
        for (at, event) in events.iter().enumerate() {
            let bounds = |name: &str| {
                let bounds = event.read_real_bounds(name);
                [bounds.lower, bounds.upper]
            };
            let (delay, duration) = (bounds("delay bounds"), bounds("duration bounds"));
            let expected = if baked {
                EventTime::of(delay, duration)
            } else {
                EventTime::unbaked(delay, duration)
            };
            assert_eq!(times.events[at].duration, expected.duration, "{game:?} event {at}");
        }
    }
}

#[test]
fn reach_rolls_a_duration_that_can_be_zero_as_authored() {
    assert_eq!(EventTime::unbaked([0.0; 2], [0.0, 3.0]).duration, 1.5);
    assert_eq!(
        EventTime::unbaked([0.0; 2], [0.0, 0.0]).duration,
        ONE_TICK,
        "an instant is an update"
    );
    assert_eq!(
        EventTime::of([0.0; 2], [0.0, 3.0]).duration,
        ONE_TICK,
        "Halo 3 bakes it"
    );
}

#[test]
fn a_duration_that_can_be_zero_bakes_to_a_tick_and_stays_at_age_zero() {
    let effect = times(&[([0.0; 2], [0.0; 2])], 0, false);
    assert_eq!(effect.events[0].duration, ONE_TICK);
    for time in [0.0, 0.001, 7.3] {
        assert_eq!(effect.age(0, time), Some(0.0));
    }
    assert!(!effect.moves());
    assert_eq!(EventTime::of([0.0; 2], [0.0, 3.0]).duration, ONE_TICK);
    assert_eq!(EventTime::of([0.0; 2], [1.0, 3.0]).duration, 2.0);
}

#[test]
fn an_event_waits_out_its_delay_then_ages_across_its_duration() {
    let effect = times(&[([1.0; 2], [2.0; 2])], 0, false);
    assert_eq!(effect.age(0, 0.5), None);
    assert_eq!(effect.age(0, 2.0), Some(0.5));
    assert_eq!(effect.age(0, 3.5), None, "looped round into its delay");
    assert_eq!(effect.age(0, 5.0), Some(0.5));
    assert!(effect.moves());
}

#[test]
fn events_follow_each_other_and_loop_from_the_loop_start() {
    let effect = times(&[([0.0; 2], [1.0; 2]), ([0.0; 2], [2.0; 2])], 1, false);
    assert_eq!(effect.age(0, 0.5), Some(0.5));
    assert_eq!(effect.age(1, 0.5), None);
    assert_eq!(effect.age(1, 2.0), Some(0.5));
    assert_eq!(
        effect.age(0, 3.5),
        None,
        "the first event never comes round again"
    );
    assert_eq!(effect.age(1, 3.5), Some(0.25));
}

#[test]
fn parallel_events_run_together_and_restart_when_the_longest_is_done() {
    let effect = times(&[([0.0; 2], [1.0; 2]), ([0.0; 2], [2.0; 2])], 0, true);
    assert_eq!(effect.age(0, 0.5), Some(0.5));
    assert_eq!(effect.age(1, 0.5), Some(0.25));
    assert_eq!(effect.age(0, 1.5), None);
    assert_eq!(effect.age(1, 1.5), Some(0.75));
    assert_eq!(effect.age(0, 2.5), Some(0.5));
}

#[test]
fn a_part_with_no_placement_is_its_location() {
    let frame = part_frame(&location(), [0.0; 3], 0.0, 0.0);
    assert_eq!(frame.position, [1.0, 2.0, 3.0]);
    assert_eq!(frame.axes, location().axes);
    assert_eq!(frame.node, 4);
}

#[test]
fn an_offset_runs_along_the_locations_axes_not_the_worlds() {
    let frame = part_frame(&location(), [0.5, 0.0, 0.0], 0.0, 0.0);
    assert_eq!(frame.position, [1.0, 2.5, 3.0]);
    let frame = part_frame(&location(), [0.0, 0.5, 0.0], 0.0, 0.0);
    assert_eq!(frame.position, [0.5, 2.0, 3.0]);
}

#[test]
fn yaw_turns_toward_left_and_pitch_toward_up() {
    let quarter = std::f32::consts::FRAC_PI_2;
    let [forward, _, _] = part_rotation(quarter, 0.0);
    assert!((forward[1] - 1.0).abs() < 1e-6 && forward[0].abs() < 1e-6);
    let [forward, _, up] = part_rotation(0.0, quarter);
    assert!((forward[2] - 1.0).abs() < 1e-6 && forward[0].abs() < 1e-6);
    assert!((up[0] + 1.0).abs() < 1e-6);
}

/// WP19-a-S4-01: a nested effect begins when the outer event that names it
/// does (after the events before it and its own delay; parallel events
/// after their own delay alone), and nothing of it runs before.
#[test]
fn a_nested_effect_waits_for_the_event_that_makes_it() {
    let outer = times(
        &[([0.0, 0.0], [1.0, 1.0]), ([0.5, 0.5], [1.0, 1.0]), ([2.0, 2.0], [1.0, 1.0])],
        0,
        false,
    );
    assert_eq!(outer.begins_at(0), Some(0.0));
    assert_eq!(outer.begins_at(1), Some(1.5));
    assert_eq!(outer.begins_at(2), Some(4.5), "1 + 1.5 before it, then its 2 s delay");
    let parallel = times(
        &[([0.0, 0.0], [1.0, 1.0]), ([0.5, 0.5], [1.0, 1.0]), ([2.0, 2.0], [1.0, 1.0])],
        0,
        true,
    );
    assert_eq!(parallel.begins_at(2), Some(2.0));
    let nested = EffectTimes {
        once: true,
        offset: outer.begins_at(2).unwrap(),
        ..times(&[([0.0, 0.0], [1.0, 1.0])], 0, false)
    };
    assert_eq!(nested.age(0, 0.0), None, "not with the outer effect's first event");
    assert_eq!(nested.age(0, 4.0), None);
    assert_eq!(nested.age(0, 5.0), Some(0.5));
    assert!(!nested.is_over(5.0) && nested.is_over(5.5));
    assert_eq!(nested.since_begun(0, 4.0), None);
    let found = nested.begins_within(0, 4.0, 4.6).unwrap();
    assert!((found - (4.5 + ONE_TICK * 0.5)).abs() < 1e-6, "{found}");
    assert_eq!(nested.begins_within(0, 0.0, 0.1), None);
    // Nested twice: the offsets add.
    let inner = nested_effect(
        &ObjectEffect {
            offset: 4.5,
            ..attachment(false)
        },
        "inner".to_owned(),
        String::new(),
        1.5,
    );
    assert_eq!((inner.offset, inner.once), (6.0, true));
}

/// A looping effect with no offset still runs before its onset, as a
/// pre-roll steps it from there (the nested-effect offset of WP19-a-S4-01
/// once cut every looping run off below 0, and Halo 4's power core lost its
/// pre-rolled crackle).
#[test]
fn a_looping_run_without_an_offset_runs_before_its_onset() {
    let parallel = times(&[([0.0, 0.0], [1.0, 1.0]), ([0.0, 0.0], [1.0, 1.0])], 0, true);
    assert!(parallel.age(1, -5.5).is_some());
    assert!(parallel.since_begun(1, -5.5).is_some());
}

/// With `BLAM_TEST_H3EK`: Halo 3's `event_generate_part` (halo3.dll
/// 0x180154288) has no case for an `effect` part, so the 020 duct sections'
/// destruction effect plays its own parts and not the two effects they name.
/// Control: the same tag read under Reach's rules (untraced, the preview's
/// old reading) nests both.
#[test]
fn kit_halo3_effect_parts_naming_effects_play_nothing() {
    use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
    use crate::app::model_preview::load::TagReader;
    use crate::core::game::GameId;
    let Some(root) = kit_root(GameId::Halo3) else { return };
    let outer = ObjectEffect {
        path: "objects\\levels\\solo\\020_base\\duct_sections\\fx\\duct_sections_destruction".to_owned(),
        marker: String::new(),
        scale_by: String::new(),
        secondary_by: String::new(),
        change_color: None,
        once: true,
        vectors: false,
        vectors_at_origin: false,
        vector_up_in_world: false,
        offset: 0.0,
    };
    let nested = |game: GameId| {
        let source = kit_source_at(&root, game);
        let reader = TagReader::new(&source);
        with_nested_effects(&reader, vec![outer.clone()]).len()
    };
    assert_eq!(nested(GameId::Halo3), 1, "Halo 3 makes no effect part");
    assert_eq!(nested(GameId::HaloReach), 3, "control: the preview's nesting finds both");
}

/// With `BLAM_TEST_H3EK` (FX-AUDIT): s3d_turf's `sparks_medium` (one
/// looping event, no delay, a duration of 0.2 to 2.5 s) rolls each pass's
/// duration from the effect's seed (`effect_start_event`'s
/// `effect_real_random_range_forced`), the first the seed's first draw;
/// its three systems draw their seeds after it, once, on the first pass.
/// Control: the unrolled reading keeps every pass at the middle, 1.35 s.
#[test]
#[allow(clippy::neg_cmp_op_on_partial_ord, reason = "the negated compare is meant: NaN takes the other branch")]
fn kit_halo3_event_durations_roll_from_the_effect_seed() {
    use blam_sim::math::random_math::Random;
    use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
    use crate::core::game::GameId;
    let Some(root) = kit_root(GameId::Halo3) else { return };
    let source = kit_source_at(&root, GameId::Halo3);
    let path = "levels\\multi\\s3d_turf\\fx\\sparks_medium\\sparks_medium";
    let tag = crate::app::export::load_referenced_tag_from_source(&source, path, "effect", *b"effe").expect(path);
    let seed = effect_seed(tag.root(), path);
    let rolled = EffectTimes::read(tag.root(), true).rolled(tag.root(), seed, true);
    let plain = EffectTimes::read(tag.root(), true);
    let origin = -blam_sim::effects::particles::PRE_ROLL;
    let mut random = Random(seed);
    let first = random.range(0.2, 2.5);
    // The first pass, from the effect's making.
    assert!(rolled.age(0, origin + first * 0.5).is_some_and(|age| (age - 0.5).abs() < 1e-3), "half through the rolled first pass");
    assert_eq!(rolled.begins_within(0, origin + first - 0.001, origin + first + 0.001).map(|t| (t - origin - first - ONE_TICK * 0.5).abs() < 1e-4), Some(true), "the second pass begins where the first ends");
    let seeds: Vec<u32> = (0..3).map(|_| (random.range(0.0, 1.0) * 4_294_967_295.0) as u32).collect();
    assert_eq!((0..3).map(|system| rolled.system_seed(0, system)).collect::<Vec<_>>(), seeds.iter().map(|&seed| Some(seed)).collect::<Vec<_>>(), "then the systems' seeds");
    assert!(rolled.moves());
    // Control: the middle.
    assert!(plain.begins_within(0, 1.35 - 0.001, 1.35 + 0.001).is_some(), "unrolled: every 1.35 s");
    assert!(!((first - 1.35).abs() < 1e-3), "the roll is not the middle");
}

/// The Reach kit's `path` effect, with the kit's source.
#[cfg(test)]
fn reach_effect(path: &str) -> Option<TagFile> {
    use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
    use crate::core::game::GameId;
    let root = kit_root(GameId::HaloReach)?;
    let source = kit_source_at(&root, GameId::HaloReach);
    Some(crate::app::export::load_referenced_tag_from_source(&source, path, "effect", *b"effe").expect(path))
}

/// With `BLAM_TEST_HREK` (REACH-FX-AUDIT): Reach rolls its events as Halo 3
/// does, and a parallel effect restarts every event each cycle
/// (`effect_restart_all_events`, the 360's 0x82EB2548): no skip draw, since
/// `effect_get_next_event_index` (0x82EB15B0) is never asked ("Should not
/// change events on a parallel effect!"). The large ceiling dust is
/// parallel, so its skip fractions (0.67, 0.67, 0.33) never apply: every
/// event runs every cycle. Control: the same events run in sequence skip,
/// the dust (0.33) more often running than the debris (0.67).
#[test]
fn kit_reach_parallel_ceiling_dust_never_skips() {
    use super::rolls::{EventDraws, RolledPass, Rolls};
    let path = "fx\\fx_library\\ambient\\ceiling_dust\\human_dust_fall_large\\human_dust_fall_large";
    let Some(tag) = reach_effect(path) else { return };
    let root = tag.root();
    let seed = effect_seed(root, path);
    let scrub = Scrub { disabled: true, deterministic_parts: true, lights: true, relocates: true, ..Scrub::default() };
    let rolled = EffectTimes::read(root, false).rolled_by(root, seed, false, scrub, &reach_is_a);
    let passes = rolled.rolls.as_ref().expect("rolled").passes_to(60.0);
    let count = |passes: &[RolledPass], event: usize| passes.iter().filter(|pass| pass.event == event).count();
    assert!(count(&passes, 0) > 10, "the dust loops");
    assert_eq!((count(&passes, 0), count(&passes, 1)), (count(&passes, 2), count(&passes, 2)), "parallel: every event every cycle");
    let draws: Vec<EventDraws> = elements(root, "events").iter().map(|event| event_draws(*event, root, false, scrub)).collect();
    assert_eq!(draws.iter().map(|draw| draw.skip).collect::<Vec<_>>(), vec![0.67, 0.67, 0.33]);
    let sequential = Rolls::new(seed, draws, false, 0, true, true, 0.0).passes_to(60.0);
    assert!(count(&sequential, 2) > count(&sequential, 0), "the control: in sequence the debris skips more: {} against {}", count(&sequential, 2), count(&sequential, 0));
}

/// With `BLAM_TEST_HREK` (REACH-FX-AUDIT): Reach's scrubber deletes a
/// `disabled for debugging` system, so it draws no seed: m70's smelter's
/// systems 0 and 1 draw none, the other four do. Control: unscrubbed (Halo
/// 3's runtime refusal) all six draw.
#[test]
fn kit_reach_scrubbed_systems_draw_no_seed() {
    let path = "levels\\solo\\m70\\fx\\smelters\\smelter01_base_01";
    let Some(tag) = reach_effect(path) else { return };
    let event = elements(tag.root(), "events")[0];
    let scrubbed = event_draws(event, tag.root(), false, Scrub { disabled: true, deterministic_parts: true, lights: true, relocates: true, ..Scrub::default() });
    assert_eq!(scrubbed.systems, vec![2, 3, 4, 5]);
    let kept = event_draws(event, tag.root(), false, Scrub::default());
    assert_eq!(kept.systems, vec![0, 1, 2, 3, 4, 5], "the control: unscrubbed, all draw");
}

/// With `BLAM_TEST_HREK` (REACH-FX-AUDIT): an effect with a light part must
/// be deterministic (`effect_part_deterministic`): m10's warthog fire. Its
/// gravlift's light volume part makes 35_island's heat vent not, and its
/// location draws a speed, a cone fraction (the cone is 0: no direction)
/// and a seed, and no offset radius.
#[test]
fn kit_reach_deterministic_effects_and_location_draws() {
    let scrub = Scrub { disabled: true, deterministic_parts: true, lights: true, relocates: true, ..Scrub::default() };
    let Some(fire) = reach_effect("levels\\solo\\m10\\fx\\warthog_fire\\warthog_fire") else { return };
    assert!(must_be_deterministic(fire.root(), scrub, &reach_is_a), "a light part");
    let vent = reach_effect("objects\\levels\\multi\\35_island\\covy_heat_vent\\fx\\gravlift").expect("kit");
    assert!(!must_be_deterministic(vent.root(), scrub, &reach_is_a), "a light volume part is not deterministic");
    let draws = event_draws(elements(vent.root(), "events")[0], vent.root(), false, scrub);
    assert_eq!(draws.part_draws, vec![blam_sim::effects::effects::rolls::PartDraw::Location { cone: false }]);
}

/// With `BLAM_TEST_H2EK` (H2-FX-AUDIT): Halo 2's rules roll an event's delay
/// and duration each pass (`sub_7D1C00`, `sub_7D28C0`, MCC halo2_mcc_tool).
/// `sparking_light` (delay 0.5–1, duration 0.1–0.25, one looping event)
/// begins its passes at gaps that vary within the bounds; control: the
/// same effect unrolled begins them every 0.925 s (the middles).
#[test]
fn kit_halo2_event_times_roll_each_pass() {
    use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
    use crate::core::game::GameId;
    assert!(crate::app::model_preview::load::rules(Some(GameId::Halo2)).sim.particles.rolls_event_times, "Halo 2 rolls");
    let Some(root) = kit_root(GameId::Halo2) else { return };
    let source = kit_source_at(&root, GameId::Halo2);
    let path = "effects\\scenery\\sparks\\sparking_light";
    let tag = crate::app::export::load_referenced_tag_from_source(&source, path, "effect", *b"effe").expect(path);
    let gaps = |times: &EffectTimes| {
        let mut begins = Vec::new();
        let mut at = 0.0f32;
        while at < 20.0 {
            if let Some(begin) = times.begins_within(0, at, at + 0.01)
                && begins.last().is_none_or(|last: &f32| begin - *last > 0.05) {
                    begins.push(begin);
                }
            at += 0.01;
        }
        begins.windows(2).map(|pair| pair[1] - pair[0]).collect::<Vec<f32>>()
    };
    let rolled = gaps(&EffectTimes::read(tag.root(), true).rolled(tag.root(), effect_seed(tag.root(), path), true));
    let plain = gaps(&EffectTimes::read(tag.root(), true));
    println!("rolled gaps {rolled:?}\nplain gaps {plain:?}");
    assert!(rolled.len() > 5 && rolled.iter().all(|gap| (0.55..=1.3).contains(gap)), "each pass within its bounds");
    let spread = rolled.iter().cloned().fold(f32::MIN, f32::max) - rolled.iter().cloned().fold(f32::MAX, f32::min);
    assert!(spread > 0.05, "the gaps vary: {spread}");
    assert!(plain.len() > 5 && plain.windows(2).all(|pair| (pair[0] - pair[1]).abs() < 0.02), "control: unrolled, one gap");
}

/// With `BLAM_TEST_HREK` (REACH-FX-AUDIT): Reach's scrubber deletes a
/// `disabled for debugging` event (`scrub_events`, the 360's 0x830821C8).
/// The Stalwart frigate's engines keep `basic_engines` (light volumes,
/// thrust) and lose `lights` (its `gldf` engine glows), so the effect is one
/// event long and no cheap light of it is placed. Control: unscrubbed (Halo
/// 3's reading) it has both.
#[test]
fn kit_reach_scrubbed_events_are_gone() {
    let Some(tag) = reach_effect("objects\\\\vehicles\\\\human\\\\unsc_fleet\\\\unsc_stalwart_class_frigate\\\\fx\\\\engines") else { return };
    let root = tag.root();
    let kept = effect_events(root, true);
    assert_eq!(kept.iter().map(|event| event.read_string_id("event name").unwrap_or_default()).collect::<Vec<_>>(), vec!["basic_engines".to_owned()]);
    assert_eq!(EffectTimes::read_scrubbed(root, true, true).events.len(), 1);
    let gldf = u32::from_be_bytes(*b"gldf");
    let cheap_lights = |events: &[blam_tags::TagStruct<'_>]| events.iter().flat_map(|event| elements(*event, "parts")).filter(|part| part.read_tag_ref_with_group("type").is_some_and(|(group, _)| group == gldf)).count();
    assert_eq!(cheap_lights(&kept), 0, "no engine glow is placed");
    let all = effect_events(root, false);
    assert_eq!((all.len(), cheap_lights(&all)), (2, 1), "the control: unscrubbed, both events and the glow");
}

/// REACH-MCC: Halo 3, ODST and Reach make their effect draws as MCC does,
/// the high bits times the `f32` 1/65535 with the seed wrapping
/// (halo3.dll 0x18014EAC0, atlas_tag_test 0x140498030, haloreach.dll
/// 0x18011A850). Control: Halo 2, whose map is not traced, keeps the
/// quotient.
#[test]
fn gen3_effect_draws_multiply_by_the_inverse_of_65535() {
    use super::rolls::DrawMap;
    use crate::core::game::GameId;
    let map = |game| Scrub::of(&crate::app::model_preview::load::rules(Some(game)).sim.particles).draws;
    for game in [GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach] {
        assert_eq!(map(game), DrawMap::Product, "{game:?}");
    }
    assert_eq!(map(GameId::Halo2), DrawMap::Quotient, "the control: Halo 2's is untraced");
}

/// With `BLAM_TEST_HREK` (REACH-MCC): the MCC Reach tool's scrubber
/// (tool.exe 0x140DD6520, 0x140DD62C0) marks an effect deterministic for a
/// part whose runtime base group is `obje` (the mine tank's `bloc` part) and
/// for an event with an acceleration (the ghost's firing, otherwise sounds
/// and particles), and deletes invalid systems: the jet pack's have no
/// location, so they draw no seed. Controls: the heat vent's light volume is
/// not deterministic; unscrubbed, the jet pack's systems draw.
#[test]
fn kit_reach_tool_scrub_marks_object_parts_and_accelerations() {
    let scrub = Scrub { disabled: true, deterministic_parts: true, lights: true, relocates: true, ..Scrub::default() };
    let Some(tank) = reach_effect("objects\\scenery\\human\\industrial\\mine_tank_small\\fx\\destruction_tank") else { return };
    assert!(must_be_deterministic(tank.root(), scrub, &reach_is_a), "a `bloc` part is an `obje`");
    let ghost = reach_effect("objects\\vehicles\\covenant\\ghost\\fx\\weapon\\firing").expect("kit");
    assert!(must_be_deterministic(ghost.root(), scrub, &reach_is_a), "an acceleration");
    let vent = reach_effect("objects\\levels\\multi\\35_island\\covy_heat_vent\\fx\\gravlift").expect("kit");
    assert!(!must_be_deterministic(vent.root(), scrub, &reach_is_a), "the control: a light volume part");
    let jet = reach_effect("objects\\equipment\\jet_pack\\feedback\\jet_pack_activate").expect("kit");
    let event = elements(jet.root(), "events")[0];
    assert!(event_draws(event, jet.root(), false, scrub).systems.is_empty(), "no location: deleted");
    assert!(!event_draws(event, jet.root(), false, Scrub::default()).systems.is_empty(), "the control: unscrubbed, they draw");
}

/// With `BLAM_TEST_H3EK` (REACH-MCC): Halo 3's tool marks an effect
/// deterministic (flag 0x800, `effect_validate_event_parts`, MCC tool.exe
/// 0x140A82B20) for a part whose base group is `obje` (100lc's window
/// `bloc`), but not for a light (010la's cigar light). Control: Reach's
/// rule, which counts lights, marks the cigar.
#[test]
fn kit_halo3_tool_marks_object_parts_but_not_lights() {
    use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
    use crate::core::game::GameId;
    let Some(root) = kit_root(GameId::Halo3) else { return };
    let source = kit_source_at(&root, GameId::Halo3);
    let load = |path: &str| crate::app::export::load_referenced_tag_from_source(&source, path, "effect", *b"effe").expect(path);
    let halo3 = Scrub::of(&crate::app::model_preview::load::rules(Some(GameId::Halo3)).sim.particles);
    assert!(halo3.deterministic_parts && !halo3.lights);
    let window = load("fx\\cinematics\\100lc_miranda\\01\\shot_2\\window_destroyed_topright");
    assert!(must_be_deterministic(window.root(), halo3, &reach_is_a), "a `bloc` part");
    let cigar = load("fx\\cinematics\\010la_jungle_intro\\02\\light_cigar");
    assert!(!must_be_deterministic(cigar.root(), halo3, &reach_is_a), "a light alone");
    assert!(must_be_deterministic(cigar.root(), Scrub { lights: true, ..halo3 }, &reach_is_a), "the control: Reach's rule counts it");
}

/// With `BLAM_TEST_HREK` (REACH-MCC): Reach's scrubber moves a part with no
/// location to a location named `up` (MCC tool.exe `scrub_event_parts`
/// 0x140DD62C0, string id 237 in `g_constant_string_id_table`): 045la's
/// smoke tunnel part (location none). Controls: unscrubbed (Halo 3's tool
/// deletes it) the part has none; the heat vent's placed part keeps its own.
#[test]
fn kit_reach_scrubber_moves_an_unplaced_part_up() {
    let Some(tunnel) = reach_effect("cinematics\\045la_blastoff\\fx\\005\\smoke_tunnel") else { return };
    let locations = elements(tunnel.root(), "locations");
    let part = elements(elements(tunnel.root(), "events")[0], "parts")[0];
    assert_eq!(part.read_block_index("location"), -1);
    assert_eq!(part_location(&locations, part, true).map(|at| at.is_err()), Some(true), "moved to `up`");
    assert!(part_location(&locations, part, false).is_none(), "the control: unscrubbed, dropped");
    let vent = reach_effect("objects\\levels\\multi\\35_island\\covy_heat_vent\\fx\\gravlift").expect("kit");
    let locations = elements(vent.root(), "locations");
    let placed = elements(elements(vent.root(), "events")[0], "parts")[0];
    assert!(matches!(part_location(&locations, placed, true), Some(Ok(_))), "the control: a placed part stays");
}

/// With `BLAM_TEST_H3EK` (REACH-MCC): Halo 3's postprocess deletes a
/// `disabled for debugging` system (MCC tool.exe `effect_validate_events`
/// 0x140A82D60), so it draws no seed: 040lb's secondary explosion keeps
/// systems 0, 1, 4, 5 and 6. Control: the old rule (refused at creation,
/// after the seed) draws for 2 and 3 too.
#[test]
fn kit_halo3_postprocess_deletes_disabled_systems() {
    use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
    use crate::core::game::GameId;
    let Some(root) = kit_root(GameId::Halo3) else { return };
    let source = kit_source_at(&root, GameId::Halo3);
    let path = "fx\\cinematics\\040lb_cov_flee\\01\\secondary_explosion";
    let tag = crate::app::export::load_referenced_tag_from_source(&source, path, "effect", *b"effe").expect(path);
    let halo3 = Scrub::of(&crate::app::model_preview::load::rules(Some(GameId::Halo3)).sim.particles);
    assert!(halo3.disabled && !halo3.relocates);
    let event = elements(tag.root(), "events")[0];
    let scrubbed = event_draws(event, tag.root(), false, halo3).systems;
    assert!(!scrubbed.contains(&2) && !scrubbed.contains(&3), "{scrubbed:?}");
    let old = event_draws(event, tag.root(), false, Scrub { disabled: false, ..halo3 }).systems;
    assert!(old.contains(&2) || old.contains(&3), "the control: the old rule draws for them: {old:?}");
}

/// Reach's group hierarchy, which both games' scrubs ask.
fn reach_is_a(group: u32, ancestor: u32) -> bool {
    crate::core::group_hierarchy::bundled_group_hierarchy(Some(crate::core::game::GameId::HaloReach)).is_a(group, ancestor)
}
