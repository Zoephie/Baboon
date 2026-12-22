use std::sync::Arc;

use blam_sim::game::world_clock::{StepEvents, WorldClock};
use blam_sim::objects::object_functions::{FunctionInputs, read_object_rest_definition};
use blam_sim::sound::sound_commands::{ListenerState, PlaybackFeedback, SilenceReason, SoundOp};
use blam_sim::sound::sound_ids::{OwnerId, ProducerKind, RequestId, WorldId};
use blam_sim::sound::sound_media::wwise_short_id;
use blam_sim::sound::sound_object_rtpcs::RtpcTarget;
use blam_sim::sound::sound_scene::{
    ObjectSceneInput, PrepareOptions, SceneInput, prepare_sound_scene,
};
use blam_sim::sound::sound_world::{OwnerPose, OwnerRef, SoundStep, SoundWorld};
use blam_tags::game::GameId;
use blam_sim::units::vehicle_type_human_jeep::{JeepDrive, JeepEngine};

use crate::core::{source::store::loose_tags, test_kits};

use super::owner_inputs;

const ENGINE_SLOT: u16 = 12;
const DRIVER: &str = "driver_seat_occupied";
const SOUND_POWER: &str = "sound_engine_power";
const AUDIO_SPEED: &str = "fake_audio_speed";
const ENGINE_RPM: &str = "engine_rpm";
const LOOPING_SCALE: &str = "looping_scale";
const ENGINE_RTPCS: [(u16, &str, &str); 6] = [
    (0, ENGINE_RPM, "veh_warthog_rpm"),
    (1, "veh_warthog_transmission", "veh_warthog_power"),
    (2, "abs_throttle", "abs_throttle"),
    (3, "in_reverse", "veh_engine_reverse"),
    (5, AUDIO_SPEED, "veh_fake_audio_speed"),
    (6, "engine_cruising", "veh_boost"),
];

struct Warthog {
    vehicle: &'static str,
    looping: &'static str,
    in_sound: &'static str,
    out_sound: &'static str,
    in_event: &'static str,
    out_event: &'static str,
}

#[test]
#[ignore = "read-only Halo 4 editing kit tags (BLAM_TEST_H4EK)"]
fn halo4_warthog_engine_events_and_rtpcs() {
    check_warthog(
        GameId::Halo4,
        &Warthog {
            vehicle: r"objects\vehicles\human\storm_warthog\storm_warthog",
            looping: r"sound\storm\vehicles\warthog\veh_warthog_engine",
            in_sound: r"sound\storm\vehicles\warthog\veh_warthog_engine_in",
            out_sound: r"sound\storm\vehicles\warthog\veh_warthog_engine_out",
            in_event: "play_vehicles_storm_warthog_nonplayer_engine_mikecav",
            out_event: "play_vehicles_storm_warthog_nonplayer_engine_out_mikecav",
        },
    );
}

#[test]
#[ignore = "read-only Halo 2: Anniversary editing kit tags (BLAM_TEST_H2AEK)"]
fn h2amp_warthog_engine_events_and_rtpcs() {
    check_warthog(
        GameId::Halo2Amp,
        &Warthog {
            vehicle: r"objects\vehicles\h2a_warthog\h2a_warthog",
            looping: r"sound\sway\vehicles\warthog\ca_vhcle_warthog_engine_lp_sl",
            in_sound: r"sound\sway\vehicles\warthog\ca_vhcle_warthog_engine_lp_start",
            out_sound: r"sound\sway\vehicles\warthog\ca_vhcle_warthog_engine_lp_stop",
            in_event: "ca_vhcle_warthog_engine_lp_start_nonplayer",
            out_event: "ca_vhcle_warthog_engine_lp_stop_nonplayer",
        },
    );
}

fn check_warthog(game: GameId, fixture: &Warthog) {
    const GEOMETRY_ID: u64 = 1;

    let root = test_kits::kit_tags(game);
    let vehicle_file = root.join(format!("{}.vehicle", fixture.vehicle.replace('\\', "/")));
    if !vehicle_file.is_file() {
        test_kits::skip_missing(test_kits::kit_var(game).unwrap(), &vehicle_file);
        return;
    }
    let tags = loose_tags(&root, game, test_kits::definitions());
    let vehicle = tags
        .read_tag_shared("vehicle", fixture.vehicle)
        .expect("read the Warthog");
    let functions = read_object_rest_definition(&tags, &vehicle, game)
        .functions
        .expect("read the Warthog's function graph");
    let jeep = JeepEngine::read(game, &vehicle).unwrap();
    let params = jeep.audio_speed.unwrap();
    assert_eq!(jeep.gear_ratios, [-0.5, 0.75, 1.0, 1.2]);
    let transmission = functions.functions.iter().find(|f| f.export == "veh_warthog_transmission").unwrap();
    assert_eq!(transmission.import, "speed_absolute");
    let engine = functions
        .functions
        .iter()
        .find(|function| function.export == SOUND_POWER)
        .expect("read the authored sound engine function");
    assert_eq!(engine.import, AUDIO_SPEED);
    assert_eq!(engine.turn_off_with, DRIVER);
    assert!(engine.flags.always_active);

    let plan = prepare_sound_scene(
        &tags,
        SceneInput::Object(ObjectSceneInput {
            group: "vehicle",
            path: fixture.vehicle,
            loaded: None,
            variant: None,
            animation_graph: None,
            held_weapons: [None; 2],
        }),
        &PrepareOptions::default(),
    )
    .expect("prepare the Warthog's sound scene")
    .plan;
    let owner = plan
        .owners
        .iter()
        .find(|owner| owner.definition.as_deref() == Some(fixture.vehicle))
        .expect("plan the Warthog's owner");
    let attachment = owner
        .attachments
        .iter()
        .find(|attachment| attachment.ordinal == ENGINE_SLOT)
        .expect("plan the Warthog's engine attachment");
    assert_eq!(attachment.looping, fixture.looping);
    assert_eq!(attachment.marker.as_deref(), Some("engine"));
    assert_eq!(attachment.primary_scale.as_deref(), Some(SOUND_POWER));
    assert_eq!(attachment.primary_rest, None);
    assert_eq!(attachment.turn_off_with.as_deref(), Some(DRIVER));
    // Its `secondary scale` (`engine_rpm`) and the engine's `load and cruise
    // sound` rows never reach a Wwise loop.
    assert_eq!(attachment.alternate_function, None);

    let looping = plan
        .looping(fixture.looping)
        .expect("plan engine looping sound");
    assert!(looping.wwise);
    let [track] = looping.tracks.as_slice() else {
        panic!("expected a single Warthog engine track");
    };
    assert_eq!(track.r#in.as_deref(), Some(fixture.in_sound));
    assert_eq!(track.r#loop, None);
    assert_eq!(track.out.as_deref(), Some(fixture.out_sound));
    for (sound, event) in [
        (fixture.in_sound, fixture.in_event),
        (fixture.out_sound, fixture.out_event),
    ] {
        assert_eq!(plan.sounds[sound].events.event.as_deref(), Some(event));
    }

    let host_inputs = owner_inputs(&plan);
    let names = &host_inputs
        .iter()
        .find(|inputs| inputs.level_object.is_none())
        .expect("the standalone host asks for functions")
        .functions;
    for name in [SOUND_POWER, ENGINE_RPM] {
        assert!(names.iter().any(|input| input == name), "missing {name}");
    }
    let engine_rtpcs: Vec<_> = plan.object_rtpcs[&owner.locator]
        .iter()
        .filter(|row| row.target == RtpcTarget::Attachment(ENGINE_SLOT))
        .map(|row| {
            assert!(names.contains(&row.function), "missing {}", row.function);
            assert_eq!(row.parameter, wwise_short_id(&row.name));
            (row.row, row.function.as_str(), row.name.as_str())
        })
        .collect();
    assert_eq!(engine_rtpcs, ENGINE_RTPCS);

    let mut clock = WorldClock::for_game(game);
    let mut world = SoundWorld::new(WorldId::default(), Arc::clone(&plan));
    let events = StepEvents::default();
    let step = |world: &mut SoundWorld,
                clock: &mut WorldClock,
                inputs: &FunctionInputs,
                occupied,
                power| {
        let values =
            functions.values_with_activity(inputs, GEOMETRY_ID, names, clock.seconds() as f32, 0);
        // The gate itself, which the host isn't asked for.
        let gate = functions.values_with_activity(inputs, GEOMETRY_ID, &[DRIVER.to_owned()], clock.seconds() as f32, 0);
        assert_eq!(gate[0].2, occupied, "{DRIVER}");
        let (_, value, active) = values
            .iter()
            .find(|(name, ..)| name == SOUND_POWER)
            .expect("evaluate the engine's primary scale");
        assert_eq!(*active, occupied, "{SOUND_POWER} = {value}");
        assert_near(*value, power, SOUND_POWER);

        let pose = OwnerPose {
            owner: OwnerRef::Root,
            transform: owner.transform,
            markers: Vec::new(),
            functions: values
                .into_iter()
                .map(|(name, value, active)| {
                    let sample = inputs.sound_value(GEOMETRY_ID, &name, value, active);
                    (name, sample)
                })
                .collect(),
            node_zero: owner.node_zero,
            teleported: false,
            speed: None,
        };
        world
            .advance(&SoundStep {
                step: clock.advance_ticks(1),
                listener: ListenerState {
                    position: [-5.0, 0.0, 0.0],
                    ..ListenerState::default()
                },
                listener_teleported: false,
                listener_cluster: Default::default(),
                owners: std::slice::from_ref(&pose),
                removed: &[],
                skipped: &[],
                events: &events,
                weather: None,
                raining: None,
                underwater: None,
            })
            .ops
    };

    let mut inputs = FunctionInputs::new();
    let empty = step(&mut world, &mut clock, &inputs, false, 0.0);
    assert!(engine_posts(&empty).next().is_none(), "{empty:?}");
    let mut drive = JeepDrive { velocity: [3.0, 0.0, 4.0], ..Default::default() };
    params.advance(&mut drive, 100);
    inputs.set_jeep(GEOMETRY_ID, Some(jeep.sample(drive, clock.tick_rate())));
    let unoccupied = step(&mut world, &mut clock, &inputs, false, 0.0);
    assert!(engine_posts(&unoccupied).next().is_none(), "{unoccupied:?}");

    drive = JeepDrive { controlled: true, seat_power: 1.0, ..Default::default() };
    inputs.set_jeep(GEOMETRY_ID, Some(jeep.sample(drive, clock.tick_rate())));
    let activated = step(&mut world, &mut clock, &inputs, true, 0.0);
    let (start, emitter, _) = assert_engine_post(&activated, fixture.in_event);
    let root_id = world
        .snapshot()
        .owners
        .into_iter()
        .find(|snapshot| snapshot.locator == owner.locator)
        .expect("the Warthog is in the sound world")
        .owner;
    assert_ne!(
        emitter, root_id,
        "the engine loop has its own Wwise game object"
    );
    // Supply successful admission at the event boundary; the kit packages
    // need not contain playable recordings for these producer checks.
    world.feedback(&[PlaybackFeedback::WwisePosted {
        request: start,
        frame: 0,
    }]);

    drive.velocity = [3.0, 0.0, 4.0];
    drive.gear = Some(1);
    drive.angular_velocity = 4.75;
    drive.throttle = [-0.6, 0.8];
    drive.cruising_to_loaded = 0.25;
    for tick in 1..=150 {
        drive.boost = tick > 100;
        let previous = drive.fake_audio_speed;
        params.advance(&mut drive, 1);
        inputs.set_jeep(GEOMETRY_ID, Some(jeep.sample(drive, clock.tick_rate())));
        let speed = drive.fake_audio_speed;
        assert_near(speed, tick as f32 * 0.002, AUDIO_SPEED);
        let updated = step(&mut world, &mut clock, &inputs, true, speed);
        assert!(engine_posts(&updated).next().is_none(), "{updated:?}");
        assert_parameter(&updated, emitter, LOOPING_SCALE, speed);
        if tick == 1 {
            assert_parameter(&updated, emitter, "veh_warthog_rpm", 0.5);
            assert_parameter(&updated, emitter, "veh_warthog_power", transmission.function.evaluate(0.3125, 1.0));
            assert_parameter(&updated, emitter, "abs_throttle", 1.0);
            assert_parameter(&updated, emitter, "veh_engine_reverse", 1.0);
            assert_parameter(&updated, emitter, "veh_boost", 0.375);
        } else {
            assert_parameter(&updated, emitter, "veh_fake_audio_speed", previous);
        }
        if matches!(tick,1|100|150) {
            eprintln!("{game:?} tick {tick}, boost {}, scale {speed}, previous {previous}, {updated:?}", drive.boost);
        }
    }

    // Keep the engine inputs nonzero while removing the enabling seat.
    drive.velocity = [0.0; 3];
    drive.throttle = [0.0; 2];
    drive.boost = false;
    params.advance(&mut drive, 1);
    inputs.set_jeep(GEOMETRY_ID, Some(jeep.sample(drive, clock.tick_rate())));
    let running = step(&mut world, &mut clock, &inputs, true, 0.28);
    assert!(engine_posts(&running).next().is_none(), "{running:?}");
    assert_parameter(&running, emitter, LOOPING_SCALE, 0.28);
    assert_parameter(&running, emitter, "veh_fake_audio_speed", 0.3);
    assert_parameter(&running, emitter, "abs_throttle", 0.0);
    assert_parameter(&running, emitter, "veh_engine_reverse", 0.0);
    drive.controlled = false;
    inputs.set_jeep(GEOMETRY_ID, Some(jeep.sample(drive, clock.tick_rate())));
    let released = step(&mut world, &mut clock, &inputs, false, 0.0);
    let (out, out_emitter, out_at) = assert_engine_post(&released, fixture.out_event);
    assert_eq!(out_emitter, emitter);
    assert_ne!(out, start);
    assert_parameter(&released[..out_at], emitter, LOOPING_SCALE, 0.0);
    world.feedback(&[
        PlaybackFeedback::WwisePosted {
            request: out,
            frame: 0,
        },
        PlaybackFeedback::Ended {
            request: out,
            reason: SilenceReason::NaturalEnd,
            frame: 0,
        },
        PlaybackFeedback::Ended {
            request: start,
            reason: SilenceReason::NaturalEnd,
            frame: 0,
        },
    ]);
    let held = step(&mut world, &mut clock, &inputs, false, 0.0);
    assert!(engine_posts(&held).next().is_none(), "{held:?}");

    drive.controlled = true;
    inputs.set_jeep(GEOMETRY_ID, Some(jeep.sample(drive, clock.tick_rate())));
    let reactivated = step(&mut world, &mut clock, &inputs, true, 0.28);
    let (restart, _, _) = assert_engine_post(&reactivated, fixture.in_event);
    assert_ne!(restart, start);
    inputs.set_jeep(GEOMETRY_ID, None);
    let reset = step(&mut world, &mut clock, &inputs, false, 0.0);
    let (_, target, at) = assert_engine_post(&reset, fixture.out_event);
    assert_parameter(&reset[..at], target, LOOPING_SCALE, 0.0);
    assert!(engine_posts(&step(&mut world, &mut clock, &inputs, false, 0.0)).next().is_none());
    inputs.set_jeep(GEOMETRY_ID, Some(jeep.sample(drive, clock.tick_rate())));
    let reactivated = step(&mut world, &mut clock, &inputs, true, 0.28);
    let (restart, _, _) = assert_engine_post(&reactivated, fixture.in_event);
    let retired = world.retire();
    assert!(
        retired
            .ops
            .iter()
            .any(|op| matches!(op, SoundOp::Cancel { request, .. } if *request == restart)),
        "retiring the preview did not cancel the engine: {:?}",
        retired.ops,
    );

    let mut reset_world = SoundWorld::new(
        WorldId {
            generation: 1,
            ..WorldId::default()
        },
        Arc::clone(&plan),
    );
    let reset = step(
        &mut reset_world,
        &mut WorldClock::for_game(game),
        &FunctionInputs::new(),
        false,
        0.0,
    );
    assert!(engine_posts(&reset).next().is_none(), "{reset:?}");
}

fn engine_posts(ops: &[SoundOp]) -> impl Iterator<Item = (usize, &SoundOp)> {
    ops.iter().enumerate().filter(|(_, op)| {
        matches!(op, SoundOp::PostEvent { role, .. }
            if role.producer == ProducerKind::Attachment && role.ordinal == u32::from(ENGINE_SLOT))
    })
}

fn assert_engine_post(ops: &[SoundOp], event: &str) -> (RequestId, OwnerId, usize) {
    let mut posts = engine_posts(ops);
    let Some((
        at,
        SoundOp::PostEvent {
            request,
            role,
            event_name,
            event_id,
            ..
        },
    )) = posts.next()
    else {
        panic!("missing engine event {event}: {ops:?}");
    };
    assert_eq!(event_name, event);
    assert_eq!(*event_id, wwise_short_id(event));
    eprintln!("attachment {ENGINE_SLOT}: {event} ({event_id}) on {:?}", role.owner);
    assert!(posts.next().is_none(), "duplicate engine post: {ops:?}");
    (*request, role.owner, at)
}

fn assert_parameter(ops: &[SoundOp], emitter: OwnerId, name: &str, expected: f32) {
    let id = wwise_short_id(name);
    let values: Vec<_> = ops
        .iter()
        .filter_map(|op| match op {
            SoundOp::SetGameParameter {
                owner,
                parameter,
                value,
                ramp_ms,
            } if *parameter == id && (name != LOOPING_SCALE || *owner == Some(emitter)) => {
                Some((*owner, *value, *ramp_ms))
            }
            _ => None,
        })
        .collect();
    let [(target, value, ramp_ms)] = values.as_slice() else {
        panic!("expected one {name} update, got {values:?}");
    };
    assert_eq!(*target, Some(emitter), "{name}");
    assert_eq!(*ramp_ms, 0.0, "{name}");
    assert_near(*value, expected, name);
}

fn assert_near(value: f32, expected: f32, name: &str) {
    assert!(
        (value - expected).abs() < 1e-5,
        "{name} = {value}, expected {expected}"
    );
}
