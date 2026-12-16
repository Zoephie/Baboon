//! Halo 3's devices posed by their `device:position` animation: every
//! device (machine, control, terminal) rests at its placement's position, and
//! a `gear` machine (the cyberdyne jump fans) runs round and round on the
//! level's clock while it has power, as Sapien shows it.
//!
//! The rules, read from Ares and MCC `halo3_sapien.exe`:
//!
//! - **Rest.** `device_place` (Ares `devices.cpp:932`) takes the position
//!   from the position group, else 1 when placed `initially open`, else 0
//!   ([`blam_sim::devices::devices::device_rest`]), sets up the position channel by the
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
//! vertices (the stored-pose path: [`blam_sim::objects::object_placement::LevelObject::pose`]),
//! so its shadow and picking take it too; a turning gear's pose is set per
//! draw, its shadow caster's too (`shadows::PosedShadowGenerate`).
//!
//! Halo 3 and ODST (one compose path), Reach and Halo 4 (their composes call
//! [`halo3_device_poses`] and set [`DeviceAnimations`] on their object
//! materials). Reach's and Halo 4's rules are the same in MCC: device
//! postprocess Reach Sapien `0x141158650`, Halo 4 Sapien `0x1412F2B40`;
//! gear branch of the machine update Reach `0x1411337C0`, Halo 4
//! `0x1412D7100` (`cmp word [def+284h], 2` at `0x1412D730E`, position at
//! `+488h` wrapped at 1).
//!
//! - **Power.** The `device:power` channel rests at its first frame over
//!   the position's pose, whatever the power ([`device_clip`]): an overlay
//!   adds onto it, a base animation replaces it ([`lay_power_rest_frame`]).
//!   Halo 3 and ODST (their kits' `bfg`, `bfg_turret`, `bfg_turret_lake`,
//!   `island_test`) and Halo 4 (control panels, cannons, rings: mostly base
//!   animations) ([`lays_power`]).
//! - **Function values.** A device exports `position` and `power` as they
//!   stand (`device_compute_function_value`, MCC `0x1409D7C50`; Halo 4
//!   `0x1412BBD00`), so a turning gear's `position` runs with it
//!   ([`device_function_values`]); the gear branch zeroes the position
//!   velocity, so `change_in_position` stays 0.
//!
//! Not done: the tick (a gear's pose follows the clock between ticks).

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::animations::animation_pose::PreviewNodeTransform;
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::tag_files::{BackendTags, TagRef};


use super::objects::Halo3LevelObjects;
use blam_sim::devices::devices::{DEVICE_POSITION_ANIMATION, DEVICE_POWER_ANIMATION, DeviceAnimation, GEAR_VELOCITY_EPSILON, gear_rates, gear_velocity, gear_wrap, device_rest_ratio, is_replacement, lay_base_frame};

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

/// A single-node gear whose rest pose is built into its vertices (Halo 2's
/// level objects, `halo2_compose`), turned by moving its instance
/// (`Scene::moving`): `placement ∘ S(t) ∘ S(rest)⁻¹`, `S` the node's
/// skinning matrix. Exact only while every vertex rides the one node.
pub struct BakedGearMotion {
    placement: [f32; 12],
    rest_inverse: [f32; 12],
    animation: DeviceAnimation,
}

/// Node 0's skinning rows (`world × inverse bind`, three) as a column-major
/// affine matrix; the identity without them.
fn node0_columns(rows: &[[f32; 4]]) -> [f32; 12] {
    match rows {
        [r0, r1, r2, ..] => [r0[0], r1[0], r2[0], r0[1], r1[1], r2[1], r0[2], r1[2], r2[2], r0[3], r1[3], r2[3]],
        _ => blam_sim::math::bounds::IDENTITY_TRANSFORM,
    }
}

impl BakedGearMotion {
    /// `animation` turning the instance placed at `placement`, whose vertices
    /// hold the rest pose `rest_rows` (empty: the default pose).
    pub fn new(placement: [f32; 12], rest_rows: &[[f32; 4]], animation: DeviceAnimation) -> Self {
        Self { placement, rest_inverse: blam_sim::math::bounds::affine_inverse(&node0_columns(rest_rows)), animation }
    }
}

impl crate::app::model_preview::next::scene::InstanceMotion for BakedGearMotion {
    fn transform_at(&self, time: f32) -> Option<[f32; 12]> {
        use blam_sim::math::bounds::compose;
        let turned = node0_columns(&self.animation.rows_at(time));
        Some(compose(&self.placement, &compose(&turned, &self.rest_inverse)))
    }
}

/// A decoded `device:position`: its skeleton's node names and frames.
pub(crate) type PositionClip = Arc<(Vec<String>, Vec<Vec<PreviewNodeTransform>>)>;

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
pub(crate) fn position_clip(source: &crate::core::source::TagSource, definition: &TagRef) -> Result<Option<PositionClip>, String> {
    device_clip(source, definition, false)
}

/// [`position_clip`], and when `power` the device's [`DEVICE_POWER_ANIMATION`]
/// laid over each of its frames at the power clip's first frame: the power
/// channel (set up by `device_place` at playback ratio 0, the channel
/// settings' default) is applied after the position channel
/// (`device_preprocess_node_orientations`), and `device_update` moves it only
/// while the power moves toward its group's value, which at rest it never
/// does (MCC `halo3_sapien.exe`: `device_place` `0x1409D8A80` sets the power
/// to its group's value; `device_update` `0x1409D9B20` touches the power
/// channel only when that value differs or the power velocity is not 0;
/// `device_preprocess_node_orientations` `0x1409D8C80`; settings constructor
/// `0x1404BAC30` ratio 0). How it lays: [`lay_power_rest_frame`]. A device
/// with a power clip and no position clip: its default pose with the power
/// laid over it, one frame.
pub(crate) fn device_clip(source: &crate::core::source::TagSource, definition: &TagRef, power: bool) -> Result<Option<PositionClip>, String> {
    use crate::app::model_preview::animation::{RestOverlay, decode_held_animation, decode_overlays_at_rest, list_model_animations};
    let entry = super::objects::loose_definition_entry(source, definition, device_group_tag(&definition.group))?;
    let Ok(clips) = list_model_animations(source, &entry) else { return Ok(None) };
    let find = |name: &str| clips.iter().position(|clip| clip.playable && clip.name == name);
    let power_clip = if power { find(DEVICE_POWER_ANIMATION).map(|index| (index, clips[index].kind)) } else { None };
    let decoded = match (find(DEVICE_POSITION_ANIMATION), power_clip) {
        (Some(index), _) => {
            let mut decoded = decode_held_animation(source, &entry, index, &[])?;
            if let Some((power, kind)) = power_clip {
                lay_power_rest_frame(source, &entry, power, kind, &decoded.skeleton_names, &mut decoded.frames)?;
            }
            decoded
        }
        (None, Some((power, "JMO"))) => decode_overlays_at_rest(source, &entry, &[RestOverlay { animation_index: power, ratio: 0.0 }])?,
        (None, Some((power, kind))) => {
            let mut decoded = decode_held_animation(source, &entry, power, &[])?;
            if is_replacement(kind) {
                return Err(format!("`{DEVICE_POWER_ANIMATION}` is a replacement ({kind}), not laid"));
            }
            decoded.frames.truncate(1);
            decoded
        }
        (None, None) => return Ok(None),
    };
    if decoded.frames.is_empty() {
        return Err(format!("`{DEVICE_POSITION_ANIMATION}` has no frames"));
    }
    Ok(Some(Arc::new((decoded.skeleton_names, decoded.frames))))
}

/// The power clip `power` (of JMA-family `kind`) at its first frame laid
/// over each of `frames` (rows named by `skeleton_names`), as the power
/// channel applies at full weight over the position channel's pose: an
/// overlay adds onto it (`lay_overlay_frame`, Halo 3's runtime overlay); a
/// base animation replaces every node it holds (the solver's blend method
/// for a non-overlay at full weight is no blend, a copy: Ares
/// `animation_compute_orientations.cpp:297`; MCC Halo 4 Sapien `0x14069EC40`
/// picks method 0 for an animation of type other than overlay (2) at weight
/// above 0.9999, by the channel apply `0x14063ED90` → `0x1406103D0`, at
/// weight 1 from `device_preprocess_node_orientations` `0x1412BD250`)
/// ([`lay_base_frame`]). A replacement is not laid (`Err`).
fn lay_power_rest_frame(
    source: &crate::core::source::TagSource,
    entry: &crate::core::source::TagEntry,
    power: usize,
    kind: &str,
    skeleton_names: &[String],
    frames: &mut [Vec<PreviewNodeTransform>],
) -> Result<(), String> {
    use crate::app::model_preview::animation::{decode_held_animation, lay_overlay_frame};
    if kind == "JMO" {
        return lay_overlay_frame(source, entry, power, 0, skeleton_names, frames);
    }
    if is_replacement(kind) {
        return Err(format!("`{DEVICE_POWER_ANIMATION}` is a replacement ({kind}), not laid"));
    }
    let base = decode_held_animation(source, entry, power, &[])?;
    let first = base.frames.first().ok_or_else(|| format!("`{DEVICE_POWER_ANIMATION}` has no frames"))?;
    lay_base_frame(skeleton_names, frames, &base.skeleton_names, first);
    Ok(())
}

/// Whether `source`'s devices lay their power channel's rest frame
/// ([`device_clip`]): Halo 3 and ODST, read in their MCC Sapien, and Halo 4
/// (`device_preprocess_node_orientations` `0x1412BD250`: the position
/// channel, then the power channel, each at weight 1; its `device:power`
/// clips are mostly base animations). Reach's and Halo 2's kits carry none
/// and their order is not read.
fn lays_power(source: &crate::core::source::TagSource) -> bool {
    use crate::core::game::GameId;
    matches!(source.game(), Some(GameId::Halo3 | GameId::Halo3Odst | GameId::Halo4))
}

/// Pose `objects`' devices (module doc): each device at rest gets its pose
/// at its rest ratio built in ([`blam_sim::objects::object_placement::LevelObject::pose`]);
/// each powered gear machine whose velocity moves it is returned, by object
/// index, to pose per draw. Each definition is read and decoded once; what
/// cannot be decoded is noted and keeps the default pose.
pub fn halo3_device_poses(source: &crate::core::source::TagSource, p: &BackendTags, objects: &mut Halo3LevelObjects, notes: &mut Vec<String>) -> Vec<Option<Arc<DeviceAnimation>>> {
    let mut rates: HashMap<TagRef, Option<(f32, f32, bool)>> = HashMap::new();
    let mut clips: HashMap<TagRef, Option<PositionClip>> = HashMap::new();
    let mut out = vec![None; objects.objects.len()];
    let power = lays_power(source);
    for index in 0..objects.objects.len() {
        let object = &objects.objects[index];
        let Some(device) = object.device else { continue };
        if object.pose.is_some() {
            continue;
        }
        let Some(model) = object.model.and_then(|m| objects.models.get(m as usize)) else { continue };
        let Some(definition) = objects.definition_of(index) else { continue };
        let tag = definition.tag.clone();
        // A power clip that cannot be laid leaves the position's pose.
        let clip = clips.entry(tag.clone()).or_insert_with(|| match device_clip(source, &tag, power) {
            Ok(clip) => clip,
            Err(why) => {
                notes.push(format!("device pose: {}: {why}", tag.path));
                if power { position_clip(source, &tag).ok().flatten() } else { None }
            }
        });
        let Some(clip) = clip.clone() else { continue };
        // A gear turns with the clock from its position (the machine update
        // reads the position as it is, never reversed).
        let gear = if object.kind == ObjectType::Machine { *rates.entry(tag.clone()).or_insert_with(|| gear_rates(p, &tag)) } else { None };
        let velocity = gear.map_or(0.0, |(powered, depowered, _)| gear_velocity(device.power, powered, depowered));
        if velocity.abs() > GEAR_VELOCITY_EPSILON {
            let wrap = gear_wrap(gear.is_some_and(|(_, _, drops)| drops), clip.1.len());
            out[index] = Some(Arc::new(DeviceAnimation::new(&model.nodes, &clip.0, &clip.1, device.position, velocity).with_wrap(wrap)));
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
    use blam_sim::devices::devices::DeviceFunctions;
    use blam_sim::models::render_model_markers::RenderModelPreviewNode;

    /// With `BLAM_TEST_H3EK`: cyberdyne's two jump fans turn (gear machines
    /// at 5/3 a second, their `device:position` decoded), and their rows
    /// differ between two moments a fifth of a turn apart. The control: a
    /// brute target (a machine of another type) gets none.
    #[test]
    fn cyberdyne_jump_fans_turn() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/cyberdyne/cyberdyne.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo3, &definitions);
        let level = level_load(&provider, "levels\\multi\\cyberdyne\\cyberdyne", None, &CreationOptions::default()).expect("cyberdyne loads");
        let mut objects = super::super::objects::halo3_level_objects(&level, &Default::default(), &provider);
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let mut notes = Vec::new();
        let animations = halo3_device_poses(&source, &provider, &mut objects, &mut notes);
        let path = |i: usize| objects.definition_of(i).map_or(String::new(), |d| d.tag.path.clone());
        let fans: Vec<usize> = (0..objects.objects.len()).filter(|&i| path(i).ends_with("jump_fan")).collect();
        assert_eq!(fans.len(), 2, "two jump fans; notes {notes:?}");
        for &fan in &fans {
            let animation = animations[fan].as_ref().unwrap_or_else(|| panic!("fan {fan} turns; notes {notes:?}"));
            assert!((animation.velocity() - 1.0 / 0.6).abs() < 1e-4, "{animation:?}");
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
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let path = "objects\\levels\\solo\\070_waste\\waste_door_small\\waste_door_small";
        let file = tags.join(format!("{}.device_machine", path.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo3, &definitions);
        let tag = TagRef { group: "device_machine".to_owned(), path: path.to_owned() };
        let mut warnings = Vec::new();
        let (_, model) = blam_sim::objects::object_definitions::halo3_object_definition(&provider, &tag, &mut warnings).expect("the door reads");
        let model = model.expect("the door has a model");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        let clip = position_clip(&source, &tag).expect("decodes").expect("the door has a `device:position`");
        let rest = |position: f32, reversed: bool| {
            let ratio = device_rest_ratio(&blam_sim::devices::devices::DeviceRest { position, power: 1.0, reversed });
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
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.device_machine", path.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("kit"), &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, game, &definitions);
        let tag = TagRef { group: "device_machine".to_owned(), path: path.to_owned() };
        let (powered, _, _) = gear_rates(&provider, &tag).expect("a gear");
        assert!((powered - 1.0 / seconds).abs() < 1e-6, "{powered}");
        let mut warnings = Vec::new();
        let (_, model) = blam_sim::objects::object_definitions::halo3_object_definition(&provider, &tag, &mut warnings).expect("the machine reads");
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

    /// A baked single-node gear's instance turns from its placement: at the
    /// rest moment it stands where it was placed (its vertices hold the rest
    /// pose), a quarter of the way on it has turned; the control, at
    /// velocity 0, never moves.
    #[test]
    fn a_baked_gear_moves_its_instance() {
        use crate::app::model_preview::next::scene::InstanceMotion;
        use blam_tags::math::RealQuaternion;
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let nodes = vec![RenderModelPreviewNode { name: "wheel".to_owned(), parent: -1, bind_rotation: [0.0, 0.0, 0.0, 1.0], bind_translation: [0.0; 3], inverse_bind: identity }];
        let names = vec!["wheel".to_owned()];
        let turn = |k: f32| {
            let half = k * std::f32::consts::FRAC_PI_4;
            PreviewNodeTransform { rotation: RealQuaternion { i: 0.0, j: 0.0, k: half.sin(), w: half.cos() }.to_array(), translation: [0.0; 3], scale: 1.0 }
        };
        let frames: Vec<Vec<PreviewNodeTransform>> = (0..5).map(|f| vec![turn(f as f32)]).collect();
        let placement = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 10.0, 20.0, 30.0];
        let rest = DeviceAnimation::new(&nodes, &names, &frames, 0.0, 0.0).rows_at(0.0);
        let motion = BakedGearMotion::new(placement, &rest, DeviceAnimation::new(&nodes, &names, &frames, 0.0, 1.0));
        let at_rest = motion.transform_at(0.0).expect("placed");
        assert!(at_rest.iter().zip(&placement).all(|(a, b)| (a - b).abs() < 1e-5), "{at_rest:?}");
        let turned = motion.transform_at(0.25).expect("placed");
        assert!(turned[0].abs() < 1e-5 && (turned[1] - 1.0).abs() < 1e-5, "a quarter turn: {turned:?}");
        assert_eq!(&turned[9..], &placement[9..], "it turns in place");
        let still = BakedGearMotion::new(placement, &rest, DeviceAnimation::new(&nodes, &names, &frames, 0.0, 0.0));
        assert_eq!(still.transform_at(0.25), still.transform_at(0.0), "control: no velocity");
    }

    /// With `BLAM_TEST_H2EK`: zanzibar's big wheel is a gear at 30 s a turn
    /// whose `device:position` decodes over one node (what `halo2_compose`
    /// turns by its instance); the control: the house gate, a door, is no
    /// gear.
    #[test]
    fn zanzibar_big_wheel_is_a_one_node_gear() {
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let wheel = "scenarios\\objects\\multi\\zanzibar\\big_wheel\\big_wheel";
        let file = tags.join(format!("{}.device_machine", wheel.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
        let tag = |path: &str| TagRef { group: "device_machine".to_owned(), path: path.to_owned() };
        let (powered, depowered, drops) = gear_rates(&provider, &tag(wheel)).expect("a gear");
        assert!((powered - 1.0 / 30.0).abs() < 1e-6 && depowered == 0.0 && !drops, "{powered} {depowered} {drops}");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo2);
        let clip = position_clip(&source, &tag(wheel)).expect("decodes").expect("a `device:position`");
        assert_eq!((clip.0.len(), clip.1.len()), (1, 5), "one node, five frames");
        assert_ne!(clip.1[0][0].rotation, clip.1[2][0].rotation, "the wheel turns over the clip");
        let gate = "scenarios\\objects\\multi\\zanzibar\\house_gate\\house_gate";
        assert!(gear_rates(&provider, &tag(gate)).is_none(), "control: the gate is no gear");
    }

    /// Halo 2 Anniversary (Sapien `0x1412F16C0`, gear branch `0x1412CC40A`):
    /// ca_zanzibar's centre wheel, a gear at 25 s a turn (its flags drop no
    /// frame).
    #[test]
    fn ca_zanzibar_center_wheel_turns() {
        a_kit_gear_turns(crate::core::game::GameId::Halo2Amp, "levels\\sway\\ca_zanzibar\\objects\\h2a_center_wheel\\h2a_center_wheel", 25.0);
    }

    /// A turning gear's level state reads its function values at the
    /// clock's position; the control, a gear at rest (no animation), keeps
    /// its rest values at every time.
    #[test]
    fn a_turning_gears_values_follow_the_clock() {
        use super::super::materials::Halo3LevelObjectState;
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let nodes = vec![RenderModelPreviewNode { name: "wheel".to_owned(), parent: -1, bind_rotation: [0.0, 0.0, 0.0, 1.0], bind_translation: [0.0; 3], inverse_bind: identity }];
        let rest = PreviewNodeTransform { rotation: [0.0, 0.0, 0.0, 1.0], translation: [0.0; 3], scale: 1.0 };
        let frames = vec![vec![rest]; 5];
        let device = Arc::new(DeviceFunctions::new(None, Default::default(), 1.0, 0));
        let turning = Halo3LevelObjectState {
            functions: Some(device.values_at(0.0, 0.0)),
            animation: Some(Arc::new(DeviceAnimation::new(&nodes, &["wheel".to_owned()], &frames, 0.0, 0.5))),
            device: Some(Arc::clone(&device)),
            ..Default::default()
        };
        let at = |state: &Halo3LevelObjectState, time: f32| state.functions_at(time).expect("values")["position"];
        assert_eq!(at(&turning, 0.0), 0.0);
        assert!((at(&turning, 1.0) - 0.5).abs() < 1e-6, "half a turn on at 1 s");
        assert!((at(&turning, 3.0) - 0.5).abs() < 1e-6, "wrapped");
        let still = Halo3LevelObjectState { functions: Some(device.values_at(0.0, 0.0)), ..Default::default() };
        assert_eq!(at(&still, 1.0), 0.0, "control: no animation, the rest value");
    }

    /// With `BLAM_TEST_H3EK`: the bfg's `device:power` (an overlay whose
    /// first frame turns a node) is laid at its first frame over the
    /// position's pose, so its rest rows differ from the position's alone;
    /// the control: the waste door, with no power clip, rests the same
    /// either way. The Halo 3 kit lays power ([`lays_power`]).
    #[test]
    fn a_bfg_rests_at_its_power_clips_first_frame() {
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let bfg = "objects\\levels\\shared\\bfg\\bfg";
        let file = tags.join(format!("{}.device_machine", bfg.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo3, &definitions);
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        assert!(lays_power(&source), "Halo 3 lays the power channel");
        let rows = |path: &str, power: bool| {
            let tag = TagRef { group: "device_machine".to_owned(), path: path.to_owned() };
            let mut warnings = Vec::new();
            let (_, model) = blam_sim::objects::object_definitions::halo3_object_definition(&provider, &tag, &mut warnings).expect("reads");
            let model = model.expect("a model");
            let clip = device_clip(&source, &tag, power).expect("decodes").expect("a device clip");
            DeviceAnimation::new(&model.nodes, &clip.0, &clip.1, 0.0, 0.0).rows_at(0.0)
        };
        assert_ne!(rows(bfg, true), rows(bfg, false), "the power clip's first frame moves the bfg");
        let door = "objects\\levels\\solo\\070_waste\\waste_door_small\\waste_door_small";
        assert_eq!(rows(door, true), rows(door, false), "control: no power clip, no change");
    }

    /// Reach's and Halo 4's level draws read their object's function values
    /// from the level's table: a turning gear's `position` on the clock; the
    /// controls: without a table (what they read before) and for a draw that
    /// is no object's, none.
    #[test]
    fn level_draws_read_their_objects_functions() {
        use super::super::materials::Halo3LevelObjectState;
        use crate::app::model_preview::next::scene::PickId;
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let nodes = vec![RenderModelPreviewNode { name: "wheel".to_owned(), parent: -1, bind_rotation: [0.0, 0.0, 0.0, 1.0], bind_translation: [0.0; 3], inverse_bind: identity }];
        let device = Arc::new(DeviceFunctions::new(None, Default::default(), 1.0, 1));
        let turning = Halo3LevelObjectState {
            functions: Some(device.values_at(0.0, 0.0)),
            animation: Some(Arc::new(DeviceAnimation::new(&nodes, &[], &[Vec::new()], 0.0, 0.25))),
            device: Some(device),
            ..Default::default()
        };
        let table = vec![Halo3LevelObjectState::default(), turning];
        let read = |objects: Option<&[Halo3LevelObjectState]>, pick: PickId| Halo3LevelObjectState::functions_for(objects, Some(pick), 2.0);
        let values = read(Some(&table), PickId::object(1)).expect("the gear's values");
        assert!((values["position"] - 0.5).abs() < 1e-6, "half a turn at 2 s: {values:?}");
        assert_eq!(values["power"], 1.0);
        assert!(read(None, PickId::object(1)).is_none(), "control: no table, no values");
        assert!(read(Some(&table), PickId::instance(1)).is_none(), "control: no object, no values");
    }

    /// With `BLAM_TEST_H4EK`: ff82_scurve's control panel has an overlay
    /// `device:position` and a base `device:power`; Halo 4 lays the power
    /// channel, and a base at full weight replaces the pose, so every rest
    /// frame is the power clip's first; the control: without the power
    /// channel the position's frames differ.
    #[test]
    fn a_halo4_control_panel_rests_at_its_base_power_frame() {
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let path = "levels\\firefight\\ff82_scurve\\device_machines\\dm_scurve_controlpanel\\dm_scurve_controlpanel";
        let file = tags.join(format!("{}.device_machine", path.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo4);
        assert!(lays_power(&source), "Halo 4 lays the power channel");
        let tag = TagRef { group: "device_machine".to_owned(), path: path.to_owned() };
        // Each frame as plain numbers (the transforms are not comparable).
        let frames = |power: bool| -> Vec<Vec<[f32; 8]>> {
            let clip = device_clip(&source, &tag, power).expect("decodes").expect("a clip");
            let row = |t: &PreviewNodeTransform| {
                let (r, p) = (t.rotation, t.translation);
                [r[0], r[1], r[2], r[3], p[0], p[1], p[2], t.scale]
            };
            clip.1.iter().map(|frame| frame.iter().map(row).collect()).collect()
        };
        let (powered, position) = (frames(true), frames(false));
        assert_eq!(powered.len(), position.len(), "one frame per position frame");
        assert!(powered.iter().all(|frame| *frame == powered[0]), "every frame is the power clip's first");
        assert!(position.iter().any(|frame| *frame != position[0]), "control: the position clip moves");
        assert_ne!(powered[0], position[0], "the power frame differs from the position's first");
    }

    /// With `BLAM_TEST_H4EK`, through the level's own path
    /// (`halo3_level_objects` then [`halo3_device_poses`] then
    /// `Halo3LevelObjectState::of_animated`, as `halo4_compose` runs them):
    /// ff82_scurve's control panels (placed `not automatically`: created
    /// with Sapien's option, as the app's) rest with the power-laid clip's
    /// rest rows built in, and their draws read their placed power (0,
    /// initially off) where the old `functions: None` read the idle 1. The
    /// power clip's first frame is near the bind pose, so the difference
    /// from the position's rows alone is printed, not asserted (the
    /// clip-level control is [`a_halo4_control_panel_rests_at_its_base_power_frame`]).
    #[test]
    fn ff82_control_panels_rest_posed_by_power_in_the_level() {
        use crate::app::model_preview::next::games::reach::attached_lights::tests::kit_objects_with;
        use crate::core::game::GameId;
        let options = blam_sim::objects::object_placement::CreationOptions { not_automatically: true, ..Default::default() };
        let Some((mut objects, source)) = kit_objects_with(GameId::Halo4, "levels\\firefight\\ff82_scurve\\ff82_scurve", None, &options) else { return };
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions);
        let panels: Vec<usize> = (0..objects.objects.len())
            .filter(|&i| objects.definition_of(i).is_some_and(|d| d.tag.path.to_ascii_lowercase().ends_with("dm_scurve_controlpanel")))
            .collect();
        assert!(!panels.is_empty(), "ff82_scurve places its control panels");
        let stored: Vec<bool> = panels.iter().map(|&i| objects.objects[i].pose.is_some()).collect();
        let mut notes = Vec::new();
        let animations = halo3_device_poses(&source, &provider, &mut objects, &mut notes);
        println!("notes: {notes:?}; stored poses before: {stored:?}");
        // The table `halo4_compose` hands the object materials: an initially
        // off panel's draws read `power` 0, where the old `functions: None`
        // fell back to the idle 1 (`object_input`).
        let states = super::super::materials::Halo3LevelObjectState::of_animated(&objects, &animations);
        for &i in &panels {
            let pick = crate::app::model_preview::next::scene::PickId::object(i as u32);
            let values = super::super::materials::Halo3LevelObjectState::functions_for(Some(&states), Some(pick), 0.0).expect("a device's values");
            let placed = objects.objects[i].device.expect("a device").power;
            assert_eq!(values["power"], placed, "panel {i} reads its placed power");
            println!("panel {i}: power {} (idle default {})", values["power"], blam_sim::objects::object_functions::object_input("power"));
        }
        for &i in &panels {
            let object = &objects.objects[i];
            let device = object.device.expect("a device");
            let model = &objects.models[object.model.expect("a model") as usize];
            let tag = objects.definition_of(i).expect("a definition").tag.clone();
            let ratio = device_rest_ratio(&device);
            let rows = |power: bool| {
                let clip = device_clip(&source, &tag, power).expect("decodes").expect("a clip");
                DeviceAnimation::new(&model.nodes, &clip.0, &clip.1, ratio, 0.0).rows_at(0.0)
            };
            let (powered, old) = (rows(true), rows(false));
            let pose = object.pose.as_ref().expect("the rest pose is built in");
            assert_eq!(&pose[..], &powered[..], "panel {i}: the power-laid rest rows are built in");
            let most = pose.iter().zip(old.iter()).flat_map(|(a, b)| (0..4).map(move |k| (a[k] - b[k]).abs())).fold(0.0f32, f32::max);
            println!("panel {i}: power {} position {} ratio {ratio}; largest row difference from the position alone {most}", device.power, device.position);
        }
    }
}
