//! Halo 3's devices posed by their `device:position` animation: every
//! device (machine, control, terminal) rests at its placement's position, and
//! a `gear` machine (the cyberdyne jump fans) runs round and round on the
//! level's clock while it has power, as Sapien shows it.
//!
//! The rules, read from Ares and MCC `halo3_sapien.exe`:
//!
//! - **Rest.** `device_place` (Ares `devices.cpp:932`) takes the position
//!   from the position group, else 1 when placed `initially open`, else 0
//!   ([`super::objects::device_rest`]), sets up the position channel by the
//!   name `position` (`device_setup_position_animation_channel`,
//!   `devices.cpp:1572`: the graph's `device:position`), and forces the first
//!   update, which sets the channel to the position as a playback ratio,
//!   `1 − position` when the placement says `position reversed`
//!   (`device_update`, `devices.cpp:326`; [`device_rest_ratio`]).
//! - **Velocity.** The device postprocess (`0x1409E0EF0`) turns each of
//!   `position transition time` and `depowered position transition time`
//!   (seconds) into a rate: `1 / max(t, 1/30)` when `t` is not 0, else 0
//!   ([`device_position_velocity`]).
//! - **Position.** The machine update (`0x1409B4050`, `machine_update` in
//!   Ares `device_machines.cpp:386`), for a machine of type `gear` (2): the
//!   velocity is `power · powered + (1 − power) · depowered`; when its
//!   magnitude is above 0.0001, each tick adds `velocity · tick length` to
//!   the position and takes 1 off it once it reaches 1 ([`gear_position`]).
//!   On the level clock from the placement's position at 0 s, that is
//!   `fract(position + velocity · t)`.
//! - **Pose.** The device's position channel is set to the position as a
//!   playback ratio (`set_frame_position_from_playback_ratio`, `0x1406D42A0`
//!   → `0x1405D3430`): frame `clamp(ratio · (frame count − 1), 0, frame
//!   count − 1)` ([`device_frame_position`]), sampled between its two whole
//!   frames (subframe accurate, nlerp as the object preview blends).
//!
//! The clip is the object preview's decode of the machine's `device:position`
//! (`decode_held_animation`: an overlay over the model's default pose), by
//! node name onto the model's nodes. A device whose graph has no such clip
//! keeps its default pose. A device at rest has its pose built into its
//! vertices (the stored-pose path: [`super::objects::Halo3LevelObject::pose`]),
//! so its shadow and picking take it too; a turning gear's pose is set per
//! draw (its shadow caster keeps the rest pose of frame 0).
//!
//! Halo 3 and ODST (one compose path), Reach and Halo 4 (their composes call
//! [`halo3_device_poses`] and set [`DeviceAnimations`] on their object
//! materials). Reach's and Halo 4's rules are the same in MCC: device
//! postprocess Reach Sapien `0x141158650`, Halo 4 Sapien `0x1412F2B40`;
//! gear branch of the machine update Reach `0x1411337C0`, Halo 4
//! `0x1412D7100` (`cmp word [def+284h], 2` at `0x1412D730E`, position at
//! `+488h` wrapped at 1).
//!
//! Not done: the `power` channel (`device:power`, left at its first frame by
//! the game at rest: `device_update` sets it only while the power moves;
//! only `bfg`, `bfg_turret` and `bfg_turret_lake` carry one in the kit);
//! the tick (a gear's pose follows the clock between ticks).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::animations::animation_pose::{PreviewNodeTransform, blend_transforms};
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::tag_files::{TagProvider, TagRef};

use crate::app::model_preview::data::RenderModelPreviewNode;

use super::objects::Halo3LevelObjects;

/// The animation a device's position plays (`device:position`).
pub const DEVICE_POSITION_ANIMATION: &str = "device:position";

/// The magnitude a gear's velocity must pass before it moves
/// (`k_real_epsilon`, 0.0001 in the MCC update).
const GEAR_VELOCITY_EPSILON: f32 = 0.000_1;

/// A device transition time (seconds) as the postprocess leaves it: the rate
/// `1 / max(t, 1/30)`, or 0 for a time of 0 (MCC `0x1409E0EF0`).
pub fn device_position_velocity(seconds: f32) -> f32 {
    if seconds == 0.0 { 0.0 } else { 1.0 / seconds.max(1.0 / 30.0) }
}

/// A gear's velocity at `power` (`power · powered + (1 − power) · depowered`,
/// both postprocessed rates).
pub fn gear_velocity(power: f32, powered: f32, depowered: f32) -> f32 {
    power * powered + (1.0 - power) * depowered
}

/// A gear's position `time` seconds after it stood at `start`, moving at
/// `velocity`: `fract(start + velocity · t)`; `start` when the velocity is
/// within the update's epsilon.
pub fn gear_position(start: f32, velocity: f32, time: f32) -> f32 {
    if velocity.abs() <= GEAR_VELOCITY_EPSILON || !time.is_finite() {
        return start;
    }
    let position = (start + velocity * time).rem_euclid(1.0);
    if position >= 1.0 { 0.0 } else { position }
}

/// The playback ratio a device at rest shows: its position, `1 − position`
/// when reversed.
pub fn device_rest_ratio(rest: &super::objects::DeviceRest) -> f32 {
    if rest.reversed { 1.0 - rest.position } else { rest.position }
}

/// The frame a playback `ratio` names in a clip of `frame_count` frames:
/// `clamp(ratio · (frame count − 1), 0, frame count − 1)`.
pub fn device_frame_position(ratio: f32, frame_count: usize) -> f32 {
    let last = frame_count.max(1) as f32 - 1.0;
    (ratio * last).max(0.0).min(last)
}

/// A gear machine's turning pose.
pub struct DeviceAnimation {
    /// The model's nodes (the vertices' node indices name these).
    nodes: Vec<RenderModelPreviewNode>,
    /// Per frame, per model node: its parent-local transform (`None`: the
    /// clip has no node of its name; it holds its bind pose).
    frames: Vec<Vec<Option<PreviewNodeTransform>>>,
    /// The position at 0 s.
    start: f32,
    /// Position per second.
    velocity: f32,
    /// The last time asked and its rows (all the object's draws ask at one
    /// time each frame).
    last: Mutex<Option<(u32, Arc<Vec<[f32; 4]>>)>>,
}

impl std::fmt::Debug for DeviceAnimation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceAnimation")
            .field("frames", &self.frames.len())
            .field("start", &self.start)
            .field("velocity", &self.velocity)
            .finish()
    }
}

impl DeviceAnimation {
    /// `frames` (skeleton order, named by `skeleton_names`) laid onto
    /// `nodes` by name.
    pub fn new(nodes: &[RenderModelPreviewNode], skeleton_names: &[String], frames: &[Vec<PreviewNodeTransform>], start: f32, velocity: f32) -> Self {
        let by_name: HashMap<&str, usize> = skeleton_names.iter().enumerate().map(|(i, name)| (name.as_str(), i)).collect();
        let sources: Vec<Option<usize>> = nodes.iter().map(|node| by_name.get(node.name.as_str()).copied()).collect();
        let frames = frames.iter().map(|frame| sources.iter().map(|at| at.and_then(|at| frame.get(at).copied())).collect()).collect();
        Self { nodes: nodes.to_vec(), frames, start, velocity, last: Mutex::new(None) }
    }

    /// The position at scene time `time` ([`gear_position`]).
    pub fn position_at(&self, time: f32) -> f32 {
        gear_position(self.start, self.velocity, time)
    }

    /// The model's skinning rows at scene time `time` (three a node,
    /// `world × inverse bind`, object space).
    pub fn rows_at(&self, time: f32) -> Arc<Vec<[f32; 4]>> {
        let key = time.to_bits();
        if let Some((at, rows)) = self.last.lock().unwrap_or_else(PoisonError::into_inner).as_ref()
            && *at == key
        {
            return Arc::clone(rows);
        }
        let frame = device_frame_position(self.position_at(time), self.frames.len());
        let whole = (frame.floor() as usize).min(self.frames.len().saturating_sub(1));
        let next = (whole + 1).min(self.frames.len().saturating_sub(1));
        let blend = frame - whole as f32;
        let (a, b) = (self.frames.get(whole), self.frames.get(next));
        let rows = Arc::new(crate::app::model_preview::next::games::halo_ce::sky_animation::skin_rows(&self.nodes, |index, node| {
            let at = |f: Option<&Vec<Option<PreviewNodeTransform>>>| f.and_then(|f| f.get(index).copied().flatten());
            blend_transforms(at(a).as_ref(), at(b).as_ref(), blend, node)
        }));
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some((key, Arc::clone(&rows)));
        rows
    }
}

/// A level's turning devices by object index ([`halo3_device_poses`]), as
/// its object materials look them up per draw.
pub type DeviceAnimations = Arc<[Option<Arc<DeviceAnimation>>]>;

/// The pose rows a draw of the object `pick` names takes at scene time
/// `time`: its turning device's ([`DeviceAnimation::rows_at`]), else none
/// (the default pose, or the pose built into its vertices).
pub fn device_pose_for(animations: Option<&[Option<Arc<DeviceAnimation>>]>, pick: Option<crate::app::model_preview::next::scene::PickId>, time: f32) -> Vec<[f32; 4]> {
    use crate::app::model_preview::next::scene::instance::Picked;
    let Some(Picked::Object(index)) = pick.map(|p| p.decode()) else { return Vec::new() };
    match animations.and_then(|a| a.get(index as usize)).and_then(Option::as_ref) {
        Some(animation) => animation.rows_at(time).to_vec(),
        None => Vec::new(),
    }
}

/// A machine definition's gear rates (powered, depowered), or none for a
/// machine of another type.
fn gear_rates(p: &mut dyn TagProvider, definition: &TagRef) -> Option<(f32, f32)> {
    let tag = p.read_tag(&definition.group, &definition.path).ok()?;
    let root = tag.root();
    if root.read_enum_option("type").as_deref() != Some("gear") {
        return None;
    }
    let device = root.field("device")?.as_struct()?;
    let rate = |name: &str| device_position_velocity(device.read_real(name).unwrap_or(0.0));
    Some((rate("position transition time"), rate("depowered position transition time")))
}

/// A decoded `device:position`: its skeleton's node names and frames.
type PositionClip = Arc<(Vec<String>, Vec<Vec<PreviewNodeTransform>>)>;

/// The group tag of a device definition group, for the object preview's
/// entry (`obje` for one not listed).
fn device_group_tag(group: &str) -> [u8; 4] {
    match group {
        "device_machine" => *b"mach",
        "device_control" => *b"ctrl",
        "device_terminal" => *b"term",
        "device_arg_device" => *b"argd",
        _ => *b"obje",
    }
}

/// The decoded `device:position` clip of the device `definition`; `Ok(None)`
/// when its graph has none (the game sets up no channel then).
fn position_clip(source: &crate::core::source::TagSource, definition: &TagRef) -> Result<Option<PositionClip>, String> {
    use crate::app::model_preview::animation::{decode_held_animation, list_model_animations};
    let entry = super::objects::loose_definition_entry(source, definition, device_group_tag(&definition.group))?;
    let Ok(clips) = list_model_animations(source, &entry) else { return Ok(None) };
    let Some(index) = clips.iter().position(|clip| clip.playable && clip.name == DEVICE_POSITION_ANIMATION) else { return Ok(None) };
    let decoded = decode_held_animation(source, &entry, index, &[])?;
    if decoded.frames.is_empty() {
        return Err(format!("`{DEVICE_POSITION_ANIMATION}` has no frames"));
    }
    Ok(Some(Arc::new((decoded.skeleton_names, decoded.frames))))
}

/// Pose `objects`' devices (module doc): each device at rest gets its pose
/// at its rest ratio built in ([`super::objects::Halo3LevelObject::pose`]);
/// each powered gear machine whose velocity moves it is returned, by object
/// index, to pose per draw. Each definition is read and decoded once; what
/// cannot be decoded is noted and keeps the default pose.
pub fn halo3_device_poses(source: &crate::core::source::TagSource, p: &mut dyn TagProvider, objects: &mut Halo3LevelObjects, notes: &mut Vec<String>) -> Vec<Option<Arc<DeviceAnimation>>> {
    let mut rates: HashMap<TagRef, Option<(f32, f32)>> = HashMap::new();
    let mut clips: HashMap<TagRef, Option<PositionClip>> = HashMap::new();
    let mut out = vec![None; objects.objects.len()];
    for index in 0..objects.objects.len() {
        let object = &objects.objects[index];
        let Some(device) = object.device else { continue };
        if object.pose.is_some() {
            continue;
        }
        let Some(model) = object.model.and_then(|m| objects.models.get(m as usize)) else { continue };
        let Some(definition) = objects.definition_of(index) else { continue };
        let tag = definition.tag.clone();
        let clip = clips.entry(tag.clone()).or_insert_with(|| match position_clip(source, &tag) {
            Ok(clip) => clip,
            Err(why) => {
                notes.push(format!("device pose: {}: {why}", tag.path));
                None
            }
        });
        let Some(clip) = clip.clone() else { continue };
        // A gear turns with the clock from its position (the machine update
        // reads the position as it is, never reversed).
        let gear = if object.kind == ObjectType::Machine { *rates.entry(tag.clone()).or_insert_with(|| gear_rates(p, &tag)) } else { None };
        let velocity = gear.map_or(0.0, |(powered, depowered)| gear_velocity(device.power, powered, depowered));
        if velocity.abs() > GEAR_VELOCITY_EPSILON {
            out[index] = Some(Arc::new(DeviceAnimation::new(&model.nodes, &clip.0, &clip.1, device.position, velocity)));
            continue;
        }
        let rest = DeviceAnimation::new(&model.nodes, &clip.0, &clip.1, device_rest_ratio(&device), 0.0);
        let rows = rest.rows_at(0.0);
        objects.objects[index].pose = Some(Arc::from(rows.as_slice()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The postprocess: a time becomes its rate, floored at a tick (1/30 s);
    /// 0 stays 0. The cyberdyne fan's 0.6 s is 5/3 a second.
    #[test]
    fn transition_times_become_rates() {
        assert!((device_position_velocity(0.6) - 1.0 / 0.6).abs() < 1e-6);
        assert_eq!(device_position_velocity(0.0), 0.0);
        assert!((device_position_velocity(0.01) - 30.0).abs() < 1e-3, "floored at a tick");
        assert!((gear_velocity(1.0, 2.0, 0.5) - 2.0).abs() < 1e-6);
        assert!((gear_velocity(0.0, 2.0, 0.5) - 0.5).abs() < 1e-6);
    }

    /// A gear's position runs from its start and wraps at 1; a velocity
    /// within the epsilon holds it. The frame is the ratio of the last frame,
    /// clamped.
    #[test]
    fn a_gear_turns_round_and_frames_follow_the_ratio() {
        let v = device_position_velocity(0.6);
        assert_eq!(gear_position(0.0, v, 0.0), 0.0);
        assert!((gear_position(0.0, v, 0.3) - 0.5).abs() < 1e-5);
        assert!((gear_position(0.0, v, 0.9) - 0.5).abs() < 1e-5, "wrapped once");
        assert!((gear_position(0.25, v, 0.0) - 0.25).abs() < 1e-6);
        assert_eq!(gear_position(0.25, 0.000_05, 100.0), 0.25, "too slow to move");
        assert_eq!(device_frame_position(0.5, 100), 49.5);
        assert_eq!(device_frame_position(1.5, 100), 99.0);
        assert_eq!(device_frame_position(-1.0, 100), 0.0);
    }

    /// The rows turn with the clock: a two-node model whose child spins a
    /// quarter turn a frame over five frames moves its child's rows between
    /// two times, and the root's stay put. The control: at velocity 0 the
    /// rows at both times are the same.
    #[test]
    fn rows_follow_the_clock() {
        use blam_tags::math::RealQuaternion;
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let node = |name: &str, parent: i16| RenderModelPreviewNode { name: name.to_owned(), parent, bind_rotation: [0.0, 0.0, 0.0, 1.0], bind_translation: [0.0; 3], inverse_bind: identity };
        let nodes = vec![node("fan_cage", -1), node("fan", 0)];
        let names = vec!["fan_cage".to_owned(), "fan".to_owned()];
        let turn = |k: f32| {
            let half = k * std::f32::consts::FRAC_PI_4;
            let q = RealQuaternion { i: 0.0, j: 0.0, k: half.sin(), w: half.cos() };
            PreviewNodeTransform { rotation: q.to_array(), translation: [0.0; 3], scale: 1.0 }
        };
        let rest = PreviewNodeTransform { rotation: [0.0, 0.0, 0.0, 1.0], translation: [0.0; 3], scale: 1.0 };
        let frames: Vec<Vec<PreviewNodeTransform>> = (0..5).map(|f| vec![rest, turn(f as f32)]).collect();
        let moving = DeviceAnimation::new(&nodes, &names, &frames, 0.0, 1.0);
        let (early, late) = (moving.rows_at(0.0), moving.rows_at(0.25));
        assert_eq!(early[..3], late[..3], "the cage stays");
        assert!((early[3][0] - 1.0).abs() < 1e-5, "frame 0 is the bind pose: {early:?}");
        // A quarter of the way is frame 1: a quarter turn, x onto y.
        assert!(late[3][0].abs() < 1e-5 && (late[4][0] - 1.0).abs() < 1e-5, "{late:?}");
        let still = DeviceAnimation::new(&nodes, &names, &frames, 0.0, 0.0);
        assert_eq!(still.rows_at(0.0), still.rows_at(0.25), "control: no velocity, no turn");
    }

    /// With `BLAM_TEST_H3EK`: cyberdyne's two jump fans turn (gear machines
    /// at 5/3 a second, their `device:position` decoded), and their rows
    /// differ between two moments a fifth of a turn apart. The control: a
    /// brute target (a machine of another type) gets none.
    #[test]
    fn cyberdyne_jump_fans_turn() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/cyberdyne/cyberdyne.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\cyberdyne\\cyberdyne", None, &CreationOptions::default()).expect("cyberdyne loads");
        let mut objects = super::super::objects::halo3_level_objects(&level, &Default::default(), &mut provider);
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let mut notes = Vec::new();
        let animations = halo3_device_poses(&source, &mut provider, &mut objects, &mut notes);
        let path = |i: usize| objects.definition_of(i).map_or(String::new(), |d| d.tag.path.clone());
        let fans: Vec<usize> = (0..objects.objects.len()).filter(|&i| path(i).ends_with("jump_fan")).collect();
        assert_eq!(fans.len(), 2, "two jump fans; notes {notes:?}");
        for &fan in &fans {
            let animation = animations[fan].as_ref().unwrap_or_else(|| panic!("fan {fan} turns; notes {notes:?}"));
            assert!((animation.velocity - 1.0 / 0.6).abs() < 1e-4, "{animation:?}");
            assert!((animation.position_at(0.12) - 0.2).abs() < 1e-4);
            assert_ne!(animation.rows_at(0.0), animation.rows_at(0.12), "the blades move");
            assert!(objects.objects[fan].pose.is_none(), "a turning gear's pose is set per draw, not built in");
        }
        let targets: Vec<usize> = (0..objects.objects.len()).filter(|&i| path(i).ends_with("brute_target")).collect();
        assert!(!targets.is_empty() && targets.iter().all(|&t| animations[t].is_none()), "control: not a gear");
    }

    /// With `BLAM_TEST_H3EK`: a door (`waste_door_small`, type door) rests
    /// at its position's frame: placed open its rows differ from placed
    /// closed (the control), and open but reversed rests as closed does.
    #[test]
    fn a_door_rests_open_or_closed_by_its_placement() {
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let path = "objects\\levels\\solo\\070_waste\\waste_door_small\\waste_door_small";
        let file = tags.join(format!("{}.device_machine", path.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let tag = TagRef { group: "device_machine".to_owned(), path: path.to_owned() };
        let mut warnings = Vec::new();
        let (_, model) = super::super::objects::halo3_object_definition(&mut provider, &tag, &mut warnings).expect("the door reads");
        let model = model.expect("the door has a model");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let clip = position_clip(&source, &tag).expect("decodes").expect("the door has a `device:position`");
        let rest = |position: f32, reversed: bool| {
            let ratio = device_rest_ratio(&super::super::objects::DeviceRest { position, power: 1.0, reversed });
            DeviceAnimation::new(&model.nodes, &clip.0, &clip.1, ratio, 0.0).rows_at(0.0)
        };
        let (closed, open) = (rest(0.0, false), rest(1.0, false));
        assert_ne!(closed, open, "control: open and closed rest apart");
        assert_eq!(rest(1.0, true), closed, "open but reversed rests as closed");
        assert_eq!(rest(0.0, true), open);
    }

    /// With `game`'s kit: the gear machine `path` reads as a gear at
    /// `1 / seconds` a second, decodes its `device:position`, and its rows
    /// move between two moments; the control: at velocity 0 they hold.
    fn a_kit_gear_turns(game: crate::core::game::GameId, path: &str, seconds: f32) {
        use crate::app::model_preview::next::level::provider::SourceProvider;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.device_machine", path.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("kit"), &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, game, &definitions);
        let tag = TagRef { group: "device_machine".to_owned(), path: path.to_owned() };
        let (powered, _) = gear_rates(&mut provider, &tag).expect("a gear");
        assert!((powered - 1.0 / seconds).abs() < 1e-6, "{powered}");
        let mut warnings = Vec::new();
        let (_, model) = super::super::objects::halo3_object_definition(&mut provider, &tag, &mut warnings).expect("the machine reads");
        let model = model.expect("a model");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, game);
        let clip = position_clip(&source, &tag).expect("decodes").expect("a `device:position`");
        let turning = DeviceAnimation::new(&model.nodes, &clip.0, &clip.1, 0.0, powered);
        assert_ne!(turning.rows_at(0.0), turning.rows_at(seconds * 0.25), "it turns");
        let still = DeviceAnimation::new(&model.nodes, &clip.0, &clip.1, 0.0, 0.0);
        assert_eq!(still.rows_at(0.0), still.rows_at(seconds * 0.25), "control: no velocity, no turn");
    }

    /// Reach (same rules, Sapien `0x141158650`, `0x1411337C0`): the small
    /// wind turbine, a gear at 3 s a turn.
    #[test]
    fn a_reach_gear_turns() {
        a_kit_gear_turns(crate::core::game::GameId::HaloReach, "objects\\props\\human\\pioneer\\farm\\wind_turbine_small\\wind_turbine_small", 3.0);
    }

    /// Halo 4 (Sapien `0x1412F2B40`, `0x1412D7100`): deadlycrossing's
    /// spinning asteroid, a gear at 350 s a turn.
    #[test]
    fn a_halo4_gear_turns() {
        a_kit_gear_turns(crate::core::game::GameId::Halo4, "levels\\dlc\\ca_deadlycrossing\\objects\\ca_deadlycrossing_asteroidspin_a\\ca_deadlycrossing_asteroidspin_a", 350.0);
    }
}
