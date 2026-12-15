//! Halo 2 objects posed as they rest in a still level (G-H2c): the engine's
//! rule (`object_rest_pose_halo2`: a unit's `combat:<class>:<type>:idle`,
//! or its `landing_dead` 4 frames from the end when placed dead; scenery's
//! `idle`; a device's `device:position` at its position) resolved against
//! the object's graph, decoded and sampled by the object preview's own
//! animation path (`list_model_animations`, `decode_held_animation`, then
//! `animation_skinning_rows` at the rule's frame), and the model's vertices
//! skinned on the CPU, as `model.vert`'s `skinned_pose` places them
//! (`skin_point`), into the level's rigid vertex records.
//!
//! A unit's clip is found by the graph's `mode:class:type` search
//! (`UnitWeapons::find_clip`: the type, the class, then the mode falling
//! back to `any`); a clip the search reaches in a parent graph ends it with
//! nothing, as the object preview's search does. No clip found keeps the
//! default pose. The search goes by the slot's clip, whatever it is called:
//! live unarmed elites and grunts find `combat:unarmed:any`'s `idle`,
//! whose clip is not named `combat:unarmed:idle` (G-H2e,
//! `unarmed_elites_and_grunts_pose`). Markers follow the pose through `objects::posed_markers`
//! (G-H2d). A vehicle (no base clip on its search) lays its overlays at
//! rest over its default pose (G-H2f, [`vehicle_rest_skinning`]:
//! `vehicles.cpp` S `0xA3AB30`'s six by name and ratio, each `vehicle
//! suspension` at the byte its ground ray reads, S `0xA369A0`, then the seat
//! acceleration overlays), through the object preview's
//! `decode_overlays_at_rest`. What the rest pose does not move: a unit's
//! weapon objects (not composed), overlays over a base clip, a device's
//! power overlay.

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::objects::object_rest_pose_halo2::{Halo2RestClip, Halo2RestPose};
use blam_tags::TagFile;

use blam_sim::animations::animation_pose::DecodedAnimationPose;
use blam_sim::animations::animation_playback::PreviewAnimationEntry;
use blam_sim::animations::animation_pose::PreviewAnimationPose;
use blam_sim::animations::animation_pose::PreviewNodeTransform;
use crate::app::model_preview::animation::RestOverlay;
use crate::app::model_preview::animation::animation_skinning_rows;
use crate::app::model_preview::animation::decode_held_animation;
use crate::app::model_preview::animation::decode_overlays_at_rest;
use crate::app::model_preview::animation::list_model_animations;
use crate::app::model_preview::animation::skin_point;
use blam_sim::tag_files::tag_fields::elements;
use blam_sim::tag_files::tag_fields::holder_of;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use blam_sim::math::bounds::normalize;
use blam_sim::math::bounds::transform_point;
use blam_sim::math::bounds::transform_vector;
use blam_sim::math::real_math::rotate_by_rows;
use blam_sim::game::game_time::TICKS_PER_SECOND;
use crate::app::model_preview::data::{ModelPreviewData, RenderModelPreviewVertex};
use crate::app::model_preview::state::ModelPreviewState;
use crate::core::source::{TagEntry, TagSource};

/// The clip of `clips` the rest pose names: a named clip by its name (what
/// follows a `%` aside), a unit's action by the graph's search over `graph`
/// (the unit's `UnitWeapons`). Only a playable clip.
pub(in crate::app::model_preview) fn rest_clip_index(clips: &[PreviewAnimationEntry], graph: Option<&crate::app::model_preview::weapons::UnitWeapons>, rest: &Halo2RestPose) -> Option<usize> {
    let base = |entry: &PreviewAnimationEntry| entry.name.split('%').next().unwrap_or_default().to_owned();
    let name = match &rest.clip {
        Halo2RestClip::Named(name) => (*name).to_owned(),
        Halo2RestClip::UnitAction { mode, class, kind, action } => {
            let names: Vec<&str> = clips.iter().map(|entry| entry.name.as_str()).collect();
            let found = graph?.find_clip(&names, mode, class, kind, action)?;
            found.split('%').next().unwrap_or_default().to_owned()
        }
    };
    clips.iter().position(|entry| entry.playable && base(entry) == name)
}

/// What [`rest_skinning`] found: the skinning rows and the clip it sampled.
pub(in crate::app::model_preview) struct RestSkinning {
    /// Three rows per preview node (`world × inverse bind`).
    pub(in crate::app::model_preview) rows: Vec<[f32; 4]>,
    pub(in crate::app::model_preview) clip: String,
    pub(in crate::app::model_preview) frame: f32,
}

/// The skinning rows of `data` (loaded from `tag` at `entry`) in `rest`:
/// the clip chosen, decoded, mapped onto the preview's nodes by name (as the
/// object preview's decode handler maps it) and sampled at the rule's frame
/// through `state`'s player. `Err` says why it stays in the default pose.
pub(in crate::app::model_preview) fn rest_skinning(source: &TagSource, entry: &TagEntry, tag: &TagFile, data: &ModelPreviewData, state: &mut ModelPreviewState, rest: &Halo2RestPose) -> Result<RestSkinning, String> {
    let clips = list_model_animations(source, entry)?;
    let graph = match &rest.clip {
        Halo2RestClip::UnitAction { .. } => {
            let reader = crate::app::model_preview::load::TagReader::new(source);
            Some(crate::app::model_preview::weapons::unit_weapons(&reader, tag, None))
        }
        Halo2RestClip::Named(_) => None,
    };
    let index = rest_clip_index(&clips, graph.as_ref(), rest).ok_or_else(|| format!("no clip for {}", rest.key()))?;
    let decoded = decode_held_animation(source, entry, index, &[])?;
    let (rows, frame) = sample_decoded(decoded, data, state, index, &clips[index].name, |frames| rest.frame.frame(frames))?;
    Ok(RestSkinning { rows, clip: clips[index].name.clone(), frame })
}

/// `decoded` (animation `index`, called `name`) mapped onto `data`'s
/// preview nodes by name (as the object preview's decode handler maps it)
/// and sampled through `state`'s player at the frame `frame_of` picks from
/// its frame count: the skinning rows and that frame.
fn sample_decoded(
    decoded: DecodedAnimationPose,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    index: usize,
    name: &str,
    frame_of: impl FnOnce(usize) -> f32,
) -> Result<(Vec<[f32; 4]>, f32), String> {
    let nodes = &data.preview.nodes;
    let by_name: HashMap<&str, usize> = decoded.skeleton_names.iter().enumerate().map(|(i, name)| (name.as_str(), i)).collect();
    let sources: Vec<Option<usize>> = nodes.iter().map(|node| by_name.get(node.name.as_str()).copied()).collect();
    let frames: Vec<Vec<PreviewNodeTransform>> = decoded
        .frames
        .iter()
        .map(|frame| {
            nodes
                .iter()
                .zip(&sources)
                .map(|(node, at)| {
                    at.and_then(|at| frame.get(at).copied())
                        .unwrap_or(PreviewNodeTransform { rotation: node.bind_rotation, translation: node.bind_translation, scale: 1.0 })
                })
                .collect()
        })
        .collect();
    if frames.is_empty() {
        return Err(format!("{name}: no frames"));
    }
    let frame = frame_of(frames.len());
    let pose = PreviewAnimationPose { loop_frame: decoded.loop_frame, solvers: decoded.solvers, ..PreviewAnimationPose::new(index, frames, nodes) };
    let playback = &mut state.animation;
    playback.pose = Some(Arc::new(pose));
    playback.stopped = false;
    playback.playing = false;
    playback.looped = false;
    playback.interpolate = true;
    playback.time = frame / TICKS_PER_SECOND;
    let rows = animation_skinning_rows(data, state).ok_or("the skeleton is not drawn posed")?;
    Ok((rows, frame))
}

/// A Halo 2 vehicle's overlays at rest and the ratio each plays at, in the
/// order `vehicles.cpp` S `0xA3AB30` lays them (each at weight 1; the six
/// are looked up once per graph by `animation_manager_get_overlay` S
/// `0x747120` under the channel's mode, class and type). Their names are
/// the string ids it asks for, read from Sapien's string table:
/// `steering` (0x08000078) at the vehicle's steering (+932, zeroed by
/// `vehicle_new` S `0xA3B520`): 0; `roll` (0x04000079) at `0.5 +` the
/// angular velocity about the forward axis `/ 2·max` (+660): 0.5 at rest;
/// `throttle` (0x0800007A) at `0.5 +` the throttle (+924) `/ 2·max`: 0.5;
/// `velocity` (0x0800007B) at `0.5 +` the forward speed `/ 2·max`: 0.5;
/// `ground_speed` (0x0C00007D) at its speed (+936) over the definition's
/// maximum (+684): 0; and 0x110000D5 at +940 over the same maximum: 0
/// (`ground_speed_rear` `[inferred: the id's 17 characters and the kit
/// warthog graph's overlays; the id is not in the string table read]`).
pub const VEHICLE_OVERLAYS_AT_REST: [(&str, f32); 6] =
    [("steering", 0.0), ("roll", 0.5), ("throttle", 0.5), ("velocity", 0.5), ("ground_speed", 0.0), ("ground_speed_rear", 0.0)];

/// The unit's seat acceleration overlays S `0xA3AB30` lays last (looked
/// up by `sub_7467B0` with ids 0x0E000044, 0x0E000045, 0x0B000046, read
/// from the string table), each at `clamp(0.5·a + 0.5)` of the unit's
/// smoothed seat acceleration (+656..+664, `units.cpp` S `0x9EE010`: the
/// zero vector for a unit at rest): 0.5 each.
pub const SEAT_ACCELERATION_OVERLAYS: [&str; 3] = ["acc_front_back", "acc_left_right", "acc_up_down"];
/// The ratio [`SEAT_ACCELERATION_OVERLAYS`] play at for a unit at rest.
pub const SEAT_ACCELERATION_AT_REST: f32 = 0.5;

/// One entry of a graph's `vehicle suspension` block (at most 8,
/// `MAXIMUM_NUMBER_OF_SUSPENSION_ANIMATIONS`): its overlay (the graph's own
/// clip; none for one in another graph), the marker its ground ray starts
/// at, and the ray's depths (the undestroyed set).
#[derive(Debug, Clone, PartialEq)]
pub struct Halo2Suspension {
    pub clip: Option<String>,
    pub marker: String,
    pub mass_point_offset: f32,
    pub full_extension: f32,
    pub full_compression: f32,
}

/// The `vehicle suspension` entries of `graph` (in order, at most 8).
pub(in crate::app::model_preview) fn halo2_suspensions(graph: &TagFile) -> Vec<Halo2Suspension> {
    let names: Vec<String> = holder_of(graph.root(), "animations")
        .map(|holder| elements(holder, "animations"))
        .unwrap_or_default()
        .iter()
        .map(|animation| animation.read_string_id("name").unwrap_or_default())
        .collect();
    let Some(holder) = holder_of(graph.root(), "vehicle suspension") else { return Vec::new() };
    elements(holder, "vehicle suspension")
        .into_iter()
        .take(8)
        .map(|entry| {
            let clip = entry.descend("animation").and_then(|reference| {
                // Only the graph's own: what `graph index` names lies in another.
                if reference.read_int_any("graph index").is_some_and(|graph| graph >= 0) {
                    return None;
                }
                names.get(usize::try_from(reference.read_block_index("animation")).ok()?).cloned()
            });
            Halo2Suspension {
                clip,
                marker: entry.read_string_id("marker name").unwrap_or_default(),
                mass_point_offset: entry.read_real("mass point offset").unwrap_or(0.0),
                full_extension: entry.read_real("full extension ground_depth").unwrap_or(0.0),
                full_compression: entry.read_real("full compression ground_depth").unwrap_or(0.0),
            }
        })
        .collect()
}

/// What a suspension's ground ray found: where along it it hit (`t` in
/// `[0, 1]`), and, with no hit, whether its start is inside the structure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundRay {
    pub hit: Option<f32>,
    pub start_in_solid: bool,
}

/// A suspension's ratio from its ground ray (`vehicles.cpp` S `0xA369A0`):
/// a hit at depth `t · full extension` reads `1 − (depth − compression) /
/// (extension − compression)`, clamped to `[0, 1]` (1 fully compressed);
/// no hit reads 1 when the ray starts inside the structure
/// (`collision_test_point` S `0x5CCED0`), else 0 (fully extended). Equal
/// depths read 0 `[guard: the game divides by their difference]`.
pub fn suspension_ratio(ray: GroundRay, full_extension: f32, full_compression: f32) -> f32 {
    match ray.hit {
        Some(t) => {
            let span = full_extension - full_compression;
            if span.abs() <= f32::EPSILON {
                return 0.0;
            }
            let ratio = 1.0 - (t * full_extension - full_compression) / span;
            if ratio >= 0.0 { ratio.min(1.0) } else { 0.0 }
        }
        None if ray.start_in_solid => 1.0,
        None => 0.0,
    }
}

/// The byte a suspension ratio is kept in (+992; `real_to_byte` S
/// `0x586960` over `[0, 1]`: the largest byte not past it), and the ratio
/// S `0xA3AB30` reads back (255 is 1).
pub fn suspension_byte(ratio: f32) -> u8 {
    (ratio.clamp(0.0, 1.0) * 255.0) as u8
}

/// [`suspension_byte`] read back as S `0xA3AB30` reads it.
pub fn suspension_byte_ratio(byte: u8) -> f32 {
    if byte == u8::MAX { 1.0 } else { f32::from(byte) / 255.0 }
}

/// Each suspension's byte for a vehicle placed by `transform` (model to
/// world): its ray from the first marker of its name (`markers`, the
/// default pose, model space) moved along the vehicle's up by the mass
/// point offset, down the full extension (`vehicles.cpp` S `0xA369A0`),
/// cast by `ground` (world start, world vector). A suspension whose marker
/// the model lacks keeps `vehicle_new`'s 0.
pub(in crate::app::model_preview) fn suspension_bytes(
    suspensions: &[Halo2Suspension],
    markers: &[RenderModelPreviewMarker],
    transform: &[f32; 12],
    ground: &mut dyn FnMut([f32; 3], [f32; 3]) -> GroundRay,
) -> Vec<u8> {
    let up = normalize(transform_vector(transform, [0.0, 0.0, 1.0]));
    suspensions
        .iter()
        .map(|suspension| {
            let Some(marker) = markers.iter().find(|marker| !suspension.marker.is_empty() && marker.name.eq_ignore_ascii_case(&suspension.marker)) else {
                return 0;
            };
            let at = transform_point(transform, marker.position);
            let start = std::array::from_fn(|k| at[k] + up[k] * suspension.mass_point_offset);
            let vector = up.map(|v| -v * suspension.full_extension);
            suspension_byte(suspension_ratio(ground(start, vector), suspension.full_extension, suspension.full_compression))
        })
        .collect()
}

/// The graph a unit or vehicle definition `tag` animates by (its
/// `.model`'s `animation`).
fn object_graph(source: &TagSource, tag: &TagFile) -> Option<TagFile> {
    let model = holder_of(tag.root(), "model")?.read_tag_ref_path("model").filter(|path| !path.is_empty())?;
    let model = crate::app::export::load_referenced_tag_from_source(source, &model, "model", *b"hlmt").ok()?;
    let graph = model.root().read_tag_ref_path("animation").filter(|path| !path.is_empty())?;
    crate::app::export::load_referenced_tag_from_source(source, &graph, "model_animation_graph", *b"jmad").ok()
}

/// A vehicle's overlays at rest over its default pose (G-H2f): with no
/// base clip on the rest's search (the vehicle case,
/// `object_rest_pose_halo2`), [`VEHICLE_OVERLAYS_AT_REST`] the graph's
/// search finds under the rest's mode, class and type, then each
/// `vehicle suspension` overlay at its byte (`suspension_bytes`, placed by
/// `transform`, cast by `ground`), then [`SEAT_ACCELERATION_OVERLAYS`], laid
/// in that order by `decode_overlays_at_rest` and sampled through `state`'s
/// player. A rest whose search finds a base clip is [`rest_skinning`]'s
/// (overlays over a base clip are not composed `[not done]`). `Err` says
/// why it stays in the default pose. The skinning's `clip` lists what was
/// laid (`name@ratio`, joined by ` + `).
#[allow(clippy::too_many_arguments)]
pub(in crate::app::model_preview) fn vehicle_rest_skinning(
    source: &TagSource,
    entry: &TagEntry,
    tag: &TagFile,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    rest: &Halo2RestPose,
    transform: &[f32; 12],
    ground: &mut dyn FnMut([f32; 3], [f32; 3]) -> GroundRay,
) -> Result<RestSkinning, String> {
    if let Ok(based) = rest_skinning(source, entry, tag, data, state, rest) {
        return Ok(based);
    }
    let Halo2RestClip::UnitAction { mode, class, kind, .. } = &rest.clip else {
        return Err(format!("{}: not a unit's rest", rest.key()));
    };
    let clips = list_model_animations(source, entry)?;
    let names: Vec<&str> = clips.iter().map(|entry| entry.name.as_str()).collect();
    let reader = crate::app::model_preview::load::TagReader::new(source);
    let weapons = crate::app::model_preview::weapons::unit_weapons(&reader, tag, None);
    let index_of = |clip: &str| {
        let clip = clip.split('%').next().unwrap_or_default();
        clips.iter().position(|entry| entry.playable && entry.name.split('%').next().unwrap_or_default() == clip)
    };
    let mut layers: Vec<(String, f32)> = Vec::new();
    for (label, ratio) in VEHICLE_OVERLAYS_AT_REST {
        if let Some(clip) = weapons.find_clip(&names, mode, class, kind, label) {
            layers.push((clip, ratio));
        }
    }
    if let Some(graph) = object_graph(source, tag) {
        let suspensions = halo2_suspensions(&graph);
        let bytes = suspension_bytes(&suspensions, &data.preview.markers, transform, ground);
        for (suspension, byte) in suspensions.iter().zip(bytes) {
            if let Some(clip) = &suspension.clip {
                layers.push((clip.clone(), suspension_byte_ratio(byte)));
            }
        }
    }
    for label in SEAT_ACCELERATION_OVERLAYS {
        if let Some(clip) = weapons.find_clip(&names, mode, class, kind, label) {
            layers.push((clip, SEAT_ACCELERATION_AT_REST));
        }
    }
    let overlays: Vec<RestOverlay> = layers.iter().filter_map(|(clip, ratio)| Some(RestOverlay { animation_index: index_of(clip)?, ratio: *ratio })).collect();
    let Some(first) = overlays.first().map(|overlay| overlay.animation_index) else {
        return Err(format!("no clip or overlay for {}", rest.key()));
    };
    let laid = layers.iter().map(|(clip, ratio)| format!("{clip}@{ratio}")).collect::<Vec<_>>().join(" + ");
    let (rows, frame) = overlay_skinning(source, entry, data, state, &overlays, first, &laid)?;
    Ok(RestSkinning { rows, clip: laid, frame })
}

/// `overlays` over `entry`'s default pose (`decode_overlays_at_rest`),
/// sampled through `state`'s player as animation `index` (called `name`).
fn overlay_skinning(
    source: &TagSource,
    entry: &TagEntry,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    overlays: &[RestOverlay],
    index: usize,
    name: &str,
) -> Result<(Vec<[f32; 4]>, f32), String> {
    let decoded = decode_overlays_at_rest(source, entry, overlays)?;
    sample_decoded(decoded, data, state, index, name, |_| 0.0)
}

/// `direction` turned by its influences' rows, weighted as [`skin_point`]
/// weighs the position, then made unit; unchanged where the weights sum to
/// nothing.
fn skin_direction(direction: [f32; 3], indices: [f32; 4], weights: [f32; 4], rows: &[[f32; 4]]) -> [f32; 3] {
    let total: f32 = weights.iter().sum();
    if total <= 0.0001 {
        return direction;
    }
    let mut out = [0.0; 3];
    for (&index, &weight) in indices.iter().zip(&weights) {
        if weight <= 0.0 {
            continue;
        }
        let Some(node) = crate::app::model_preview::animation::node_rows(rows, (index + 0.5) as usize) else { continue };
        let turned = rotate_by_rows(node, direction);
        for axis in 0..3 {
            out[axis] += weight * turned[axis];
        }
    }
    let length = (out[0] * out[0] + out[1] * out[1] + out[2] * out[2]).sqrt();
    if length > 1e-6 { out.map(|axis| axis / length) } else { direction }
}

/// `vertices` placed by `rows` (positions by [`skin_point`], the normal and
/// tangent frame turned with them), and their bounds.
pub(in crate::app::model_preview) fn skin_vertices(vertices: &[RenderModelPreviewVertex], rows: &[[f32; 4]]) -> (Vec<RenderModelPreviewVertex>, [f32; 3], [f32; 3]) {
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    let out: Vec<RenderModelPreviewVertex> = vertices
        .iter()
        .map(|v| {
            let position = skin_point(v.position, v.node_indices, v.node_weights, Some(rows));
            for axis in 0..3 {
                min[axis] = min[axis].min(position[axis]);
                max[axis] = max[axis].max(position[axis]);
            }
            RenderModelPreviewVertex {
                position,
                normal: skin_direction(v.normal, v.node_indices, v.node_weights, rows),
                tangent: skin_direction(v.tangent, v.node_indices, v.node_weights, rows),
                binormal: skin_direction(v.binormal, v.node_indices, v.node_weights, rows),
                ..*v
            }
        })
        .collect();
    if out.is_empty() {
        return (out, [0.0; 3], [0.0; 3]);
    }
    (out, min, max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::objects::object_rest_pose_halo2::Halo2RestFrame;

    fn entry(name: &str, playable: bool) -> PreviewAnimationEntry {
        PreviewAnimationEntry { name: name.to_owned(), frame_count: 10, kind: "JMM", playable }
    }

    #[test]
    fn named_clips_match_their_whole_name_and_must_play() {
        let clips = [entry("device:position_old", true), entry("device:position", false), entry("device:position%1", true)];
        let rest = Halo2RestPose { clip: Halo2RestClip::Named("device:position"), frame: Halo2RestFrame::Ratio(1.0) };
        assert_eq!(rest_clip_index(&clips, None, &rest), Some(2), "the playable one, `%` aside");
        let idle = Halo2RestPose { clip: Halo2RestClip::Named("idle"), frame: Halo2RestFrame::First };
        assert_eq!(rest_clip_index(&clips, None, &idle), None, "no idle: the default pose");
        // A unit's action with no graph finds nothing.
        let unit = Halo2RestPose {
            clip: Halo2RestClip::UnitAction { mode: "combat".into(), class: "unarmed".into(), kind: "any".into(), action: "idle" },
            frame: Halo2RestFrame::First,
        };
        assert_eq!(rest_clip_index(&[entry("combat:unarmed:idle", true)], None, &unit), None);
    }

    fn vertex(position: [f32; 3], node: f32) -> RenderModelPreviewVertex {
        RenderModelPreviewVertex {
            position,
            normal: [0.0, 0.0, 1.0],
            texcoord: [0.0; 2],
            tangent: [1.0, 0.0, 0.0],
            binormal: [0.0, 1.0, 0.0],
            node_indices: [node, 0.0, 0.0, 0.0],
            node_weights: [1.0, 0.0, 0.0, 0.0],
        }
    }

    #[test]
    fn skinning_moves_and_turns_what_a_node_holds() {
        // Node 0 stays; node 1 turns a quarter about z and moves 1 along x.
        let rows = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let (out, min, max) = skin_vertices(&[vertex([1.0, 0.0, 0.0], 0.0), vertex([1.0, 0.0, 0.0], 1.0)], &rows);
        assert_eq!(out[0].position, [1.0, 0.0, 0.0], "node 0 holds it in place");
        assert_eq!(out[1].position, [1.0, 1.0, 0.0]);
        assert_eq!(out[1].tangent, [0.0, 1.0, 0.0], "the frame turns with it");
        assert_eq!(out[1].normal, [0.0, 0.0, 1.0]);
        assert_eq!((min, max), ([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]));
        // The control: weightless vertices stay where they were.
        let mut loose = vertex([2.0, 3.0, 4.0], 1.0);
        loose.node_weights = [0.0; 4];
        assert_eq!(skin_vertices(&[loose], &rows).0[0].position, [2.0, 3.0, 4.0]);
    }

    /// Live unarmed elites and grunts rest in `combat:unarmed:any:idle`:
    /// both kit graphs have that entry with an `idle` action (the engine's
    /// `halo2_rest_search`, `blam-sim/tests/halo2_rest_search.rs`). Its slot
    /// names a clip that is not called `combat:unarmed:idle` (the elite's
    /// came from `combat:sword:idle`, renamed when it was imported), so the
    /// clip is found through the slot, not by its name. Each unit's search
    /// finds a clip (printed), its rows skin vertices away from the default
    /// pose. The control (must disagree): an action no graph has finds no
    /// clip and the unit keeps its default pose.
    #[test]
    fn unarmed_elites_and_grunts_pose() {
        use blam_sim::objects::object_placement::ObjectType;
        use blam_sim::objects::object_rest_pose_halo2::halo2_rest_pose;
        use blam_tags::game::GameId;

        use crate::app::model_preview::load::{PreviewLoadSettings, load_model_preview};
        use crate::app::model_preview::selection::{default_variant_index, reset_model_preview_selection};
        use crate::core::format::{TagNameIndex, TagNameIndexExt as _};
        use crate::core::source::{TagEntryLocation, intern_group_name};

        let tags = crate::core::test_kits::h2ek_tags();
        let definitions = crate::core::bundled::locate_definitions_root();
        let source = TagSource::LooseFolder { root: tags.clone(), game: Some(GameId::Halo2), definitions_root: definitions.clone() };
        let mut checked = 0usize;
        for path in ["objects\\characters\\elite\\elite", "objects\\characters\\grunt\\grunt"] {
            let file = tags.join(format!("{}.biped", path.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                continue;
            }
            let names = TagNameIndex::load_game(&definitions, GameId::Halo2).expect("tag names");
            let tag = crate::app::export::load_referenced_tag_from_source(&source, path, "biped", *b"bipd").unwrap_or_else(|e| panic!("{path}: {e:#}"));
            let key = format!("{path}.biped");
            let entry = TagEntry {
                display_path: key.clone(),
                group_tag: u32::from_be_bytes(*b"bipd"),
                group_name: Some(intern_group_name("biped")),
                location: TagEntryLocation::LooseFile(file),
                key,
            };
            let data = load_model_preview(&tag, &entry, &names, Some(&source), &PreviewLoadSettings::default()).unwrap_or_else(|e| panic!("{path}: {e}"));
            let mut state = ModelPreviewState::default();
            reset_model_preview_selection(&mut state, &data, default_variant_index(&data));
            let rest = halo2_rest_pose(ObjectType::Biped, false, None, None).expect("a unit rests");
            let skinning = rest_skinning(&source, &entry, &tag, &data, &mut state, &rest).unwrap_or_else(|why| panic!("{path}: keeps its default pose: {why}"));
            let (posed, _, _) = skin_vertices(&data.preview.vertices, &skinning.rows);
            let moved = posed
                .iter()
                .zip(&data.preview.vertices)
                .filter(|(a, b)| (0..3).any(|axis| (a.position[axis] - b.position[axis]).abs() > 1e-3))
                .count();
            println!("{path}: {} rests in {} at frame {}; {moved} of {} vertices leave the default pose", rest.key(), skinning.clip, skinning.frame, posed.len());
            assert!(moved > 0, "{path}: the rest pose moves nothing");
            let nothing = Halo2RestPose {
                clip: Halo2RestClip::UnitAction { mode: "combat".into(), class: "unarmed".into(), kind: "any".into(), action: "no_such_action" },
                frame: Halo2RestFrame::First,
            };
            assert!(rest_skinning(&source, &entry, &tag, &data, &mut state, &nothing).is_err(), "{path}: an action no graph has found a clip");
            checked += 1;
        }
        println!("{checked} of 2 units checked");
    }

    /// A suspension's ratio (S `0xA369A0`): a hit at the full compression
    /// depth reads 1, at the full extension 0, halfway between 0.5; past
    /// either end it clamps; no hit reads 0, or 1 from inside the
    /// structure. Its byte is the largest not past it and reads back the
    /// same; 255 is 1. The control (must disagree): a hit halfway does not
    /// read as no hit.
    #[test]
    fn suspension_rays_read_as_the_game() {
        let hit = |t: f32| GroundRay { hit: Some(t), start_in_solid: false };
        // Extension 1, compression 0.2: depth t.
        assert!((suspension_ratio(hit(0.2), 1.0, 0.2) - 1.0).abs() < 1e-6);
        assert!(suspension_ratio(hit(1.0), 1.0, 0.2).abs() < 1e-6);
        assert!((suspension_ratio(hit(0.6), 1.0, 0.2) - 0.5).abs() < 1e-6);
        assert_eq!(suspension_ratio(hit(0.0), 1.0, 0.2), 1.0);
        assert_eq!(suspension_ratio(GroundRay { hit: None, start_in_solid: false }, 1.0, 0.2), 0.0);
        assert_eq!(suspension_ratio(GroundRay { hit: None, start_in_solid: true }, 1.0, 0.2), 1.0);
        assert_eq!(suspension_ratio(hit(0.5), 0.3, 0.3), 0.0, "equal depths");
        assert_eq!(suspension_byte(0.5), 127);
        assert_eq!(suspension_byte(1.0), 255);
        assert_eq!(suspension_byte_ratio(255), 1.0);
        assert_eq!(suspension_byte_ratio(0), 0.0);
        assert!(suspension_byte_ratio(suspension_byte(0.5)) <= 0.5);
        assert_ne!(suspension_ratio(hit(0.6), 1.0, 0.2), suspension_ratio(GroundRay { hit: None, start_in_solid: false }, 1.0, 0.2));
    }

    /// Each suspension's ray starts at its marker, placed by the vehicle,
    /// moved up by the mass point offset, and goes down the full extension
    /// along the vehicle's up; a missing marker keeps 0. The control: a
    /// ground the ray does not reach reads 0.
    #[test]
    fn suspension_rays_start_at_their_markers() {
        let marker = RenderModelPreviewMarker {
            name: "lf_wheel".to_owned(),
            node_index: 0,
            position: [1.0, 2.0, 0.0],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            scale: 1.0,
            only_under: None,
        };
        let suspension = |name: &str| Halo2Suspension {
            clip: Some("suspension:left:front".to_owned()),
            marker: name.to_owned(),
            mass_point_offset: 0.5,
            full_extension: 1.0,
            full_compression: 0.0,
        };
        // Moved to (10, 0, 5), not turned.
        let transform = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 10.0, 0.0, 5.0];
        let mut seen = Vec::new();
        // Ground at z = 5: the ray from z 5.5 down 1 meets it halfway.
        let mut ground = |start: [f32; 3], vector: [f32; 3]| {
            seen.push((start, vector));
            let t = (start[2] - 5.0) / -vector[2];
            GroundRay { hit: (0.0..=1.0).contains(&t).then_some(t), start_in_solid: false }
        };
        let bytes = suspension_bytes(&[suspension("LF_WHEEL"), suspension("no_marker")], std::slice::from_ref(&marker), &transform, &mut ground);
        assert_eq!(seen, vec![([11.0, 2.0, 5.5], [0.0, 0.0, -1.0])]);
        assert_eq!(bytes, vec![suspension_byte(0.5), 0]);
        let mut far = |_: [f32; 3], _: [f32; 3]| GroundRay { hit: None, start_in_solid: false };
        assert_eq!(suspension_bytes(&[suspension("lf_wheel")], &[marker], &transform, &mut far), vec![0]);
    }

    /// A Halo 2 vehicle at rest (G-H2f): no base clip on its search, so its
    /// overlays (`steering` at 0, the ground speeds at 0, each suspension at
    /// its byte; here no ground, every byte 0) lay over the default pose,
    /// and some vertices leave it (printed: what was laid). The control
    /// (must disagree): no overlays over the same default pose move no
    /// vertex.
    #[test]
    fn a_vehicle_at_rest_lays_its_overlays() {
        use blam_sim::objects::object_placement::ObjectType;
        use blam_sim::objects::object_rest_pose_halo2::halo2_rest_pose;
        use blam_tags::game::GameId;

        use crate::app::model_preview::load::{PreviewLoadSettings, load_model_preview};
        use crate::app::model_preview::selection::{default_variant_index, reset_model_preview_selection};
        use crate::core::format::{TagNameIndex, TagNameIndexExt as _};
        use crate::core::source::{TagEntryLocation, intern_group_name};

        let tags = crate::core::test_kits::h2ek_tags();
        let definitions = crate::core::bundled::locate_definitions_root();
        let source = TagSource::LooseFolder { root: tags.clone(), game: Some(GameId::Halo2), definitions_root: definitions.clone() };
        let path = "objects\\vehicles\\warthog\\warthog";
        let file = tags.join(format!("{}.vehicle", path.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let names = TagNameIndex::load_game(&definitions, GameId::Halo2).expect("tag names");
        let tag = crate::app::export::load_referenced_tag_from_source(&source, path, "vehicle", *b"vehi").unwrap_or_else(|e| panic!("{path}: {e:#}"));
        let key = format!("{path}.vehicle");
        let entry = TagEntry {
            display_path: key.clone(),
            group_tag: u32::from_be_bytes(*b"vehi"),
            group_name: Some(intern_group_name("vehicle")),
            location: TagEntryLocation::LooseFile(file),
            key,
        };
        let data = load_model_preview(&tag, &entry, &names, Some(&source), &PreviewLoadSettings::default()).unwrap_or_else(|e| panic!("{path}: {e}"));
        let mut state = ModelPreviewState::default();
        reset_model_preview_selection(&mut state, &data, default_variant_index(&data));
        let rest = halo2_rest_pose(ObjectType::Vehicle, false, None, None).expect("a vehicle rests");
        assert!(rest_skinning(&source, &entry, &tag, &data, &mut state, &rest).is_err(), "{path}: a base clip on the rest's search");
        let suspensions = object_graph(&source, &tag).map(|graph| halo2_suspensions(&graph)).unwrap_or_default();
        println!("{path}: {} suspensions: {suspensions:?}", suspensions.len());
        let mut no_ground = |_: [f32; 3], _: [f32; 3]| GroundRay { hit: None, start_in_solid: false };
        let skinning = vehicle_rest_skinning(&source, &entry, &tag, &data, &mut state, &rest, &blam_sim::math::bounds::IDENTITY_TRANSFORM, &mut no_ground)
            .unwrap_or_else(|why| panic!("{path}: keeps its default pose: {why}"));
        let moved = |rows: &[[f32; 4]]| {
            let (posed, _, _) = skin_vertices(&data.preview.vertices, rows);
            posed.iter().zip(&data.preview.vertices).filter(|(a, b)| (0..3).any(|axis| (a.position[axis] - b.position[axis]).abs() > 1e-3)).count()
        };
        let laid = moved(&skinning.rows);
        println!("{path}: lays {}; {laid} of {} vertices leave the default pose", skinning.clip, data.preview.vertices.len());
        assert!(skinning.clip.contains("steering"), "{path}: no steering overlay laid: {}", skinning.clip);
        assert!(laid > 0, "{path}: the overlays at rest move nothing");
        let (bare, _) = overlay_skinning(&source, &entry, &data, &mut state, &[], 0, "none").unwrap_or_else(|why| panic!("{path}: {why}"));
        let unlaid = moved(&bare);
        println!("{path}: with no overlays {unlaid} vertices leave the default pose");
        assert_eq!(unlaid, 0, "{path}: the default pose without overlays moved vertices");
    }
}
