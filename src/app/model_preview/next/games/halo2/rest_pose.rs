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
//! `unarmed_elites_and_grunts_pose`). Markers follow the pose through `object_rest_pose_halo2::posed_markers`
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

use blam_sim::objects::object_rest_pose_halo2::{
    GroundRay, Halo2RestClip, Halo2RestPose, SEAT_ACCELERATION_AT_REST, SEAT_ACCELERATION_OVERLAYS, VEHICLE_OVERLAYS_AT_REST, halo2_suspensions,
    rest_clip_index, suspension_byte_ratio, suspension_bytes,
};
use blam_tags::TagFile;

use blam_sim::animations::animation_pose::DecodedAnimationPose;
use blam_sim::animations::animation_pose::PreviewAnimationPose;
use blam_sim::animations::animation_pose::PreviewNodeTransform;
use crate::app::model_preview::animation::RestOverlay;
use crate::app::model_preview::animation::animation_skinning_rows;
use crate::app::model_preview::animation::decode_held_animation;
use crate::app::model_preview::animation::decode_overlays_at_rest;
use crate::app::model_preview::animation::list_model_animations;
use crate::app::model_preview::animation::skin_point;
use blam_sim::tag_files::tag_fields::holder_of;
use blam_tags::math::matrix_math::rotate_by_rows;
use blam_sim::game::game_time::AUTHORED_TICK_RATE;
use crate::app::model_preview::data::{ModelPreviewData};
use blam_sim::models::models::RenderModelVertex;
use crate::app::model_preview::state::ModelPreviewState;
use crate::core::source::{TagEntry, TagSource};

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
            Some(blam_sim::units::units::unit_weapons(&reader, tag, None))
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
    let nodes = &data.model.nodes;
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
    let pose = PreviewAnimationPose { loop_frame: decoded.loop_frame, solvers: decoded.solvers, movement: decoded.movement, ..PreviewAnimationPose::new(index, frames, nodes) };
    let playback = &mut state.animation;
    playback.pose = Some(Arc::new(pose));
    playback.stopped = false;
    playback.playing = false;
    playback.looped = false;
    playback.interpolate = true;
    playback.time = frame / AUTHORED_TICK_RATE;
    let rows = animation_skinning_rows(data, state).ok_or("the skeleton is not drawn posed")?;
    Ok((rows, frame))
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
    let weapons = blam_sim::units::units::unit_weapons(&reader, tag, None);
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
        let bytes = suspension_bytes(&suspensions, &data.model.markers, transform, ground);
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
pub(in crate::app::model_preview) fn skin_vertices(vertices: &[RenderModelVertex], rows: &[[f32; 4]]) -> (Vec<RenderModelVertex>, [f32; 3], [f32; 3]) {
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    let out: Vec<RenderModelVertex> = vertices
        .iter()
        .map(|v| {
            let position = skin_point(v.position, v.node_indices, v.node_weights, Some(rows));
            for axis in 0..3 {
                min[axis] = min[axis].min(position[axis]);
                max[axis] = max[axis].max(position[axis]);
            }
            RenderModelVertex {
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

    fn vertex(position: [f32; 3], node: f32) -> RenderModelVertex {
        RenderModelVertex {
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
            let (posed, _, _) = skin_vertices(&data.model.vertices, &skinning.rows);
            let moved = posed
                .iter()
                .zip(&data.model.vertices)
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
        let skinning = vehicle_rest_skinning(&source, &entry, &tag, &data, &mut state, &rest, &blam_tags::math::matrix_math::IDENTITY_TRANSFORM, &mut no_ground)
            .unwrap_or_else(|why| panic!("{path}: keeps its default pose: {why}"));
        let moved = |rows: &[[f32; 4]]| {
            let (posed, _, _) = skin_vertices(&data.model.vertices, rows);
            posed.iter().zip(&data.model.vertices).filter(|(a, b)| (0..3).any(|axis| (a.position[axis] - b.position[axis]).abs() > 1e-3)).count()
        };
        let laid = moved(&skinning.rows);
        println!("{path}: lays {}; {laid} of {} vertices leave the default pose", skinning.clip, data.model.vertices.len());
        assert!(skinning.clip.contains("steering"), "{path}: no steering overlay laid: {}", skinning.clip);
        assert!(laid > 0, "{path}: the overlays at rest move nothing");
        let (bare, _) = overlay_skinning(&source, &entry, &data, &mut state, &[], 0, "none").unwrap_or_else(|why| panic!("{path}: {why}"));
        let unlaid = moved(&bare);
        println!("{path}: with no overlays {unlaid} vertices leave the default pose");
        assert_eq!(unlaid, 0, "{path}: the default pose without overlays moved vertices");
    }
}
