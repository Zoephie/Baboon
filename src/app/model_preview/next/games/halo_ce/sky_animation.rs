//! Halo CE's animated sky (G-CE2): the sky's `animations` overlays run on
//! its model's nodes each frame (`render_sky` MCC `0x831FC0`), so a sky's
//! draws take per-draw bones instead of the bind pose.
//!
//! The rules, read from MCC (`haloce_mcc_tag_test.exe`):
//!
//! - **Entries.** For entry `k` of the sky's `animations` (36 bytes:
//!   `animation index` short, `period` float) whose index lies inside the
//!   graph's `animations` and whose period is not 0, the game takes the
//!   graph's animation **`k`** (`tag_block_get_element_with_size(antr +
//!   116, k, 180)`: the entry's position, not its index, which the game only
//!   range-checks), and only when that animation's node count (+44) is the
//!   model's (+184). Ported as the game does it.
//! - **Phase.** `phase_k = fmod(dt / period + phase_k, 1)` from 0 at the
//!   level's start: on the scene clock that is `fract(t / period)`
//!   ([`sky_phase`]). No wall clock: a still view (the scene's time held)
//!   holds one moment.
//! - **Pose** (`sub_7D8C00`): applied only for an `overlay` (+32 = 1; any
//!   other type leaves the orientations alone) at the fractional frame
//!   `frame count × phase`, between frame `⌊f⌋` and the next (frame 0 after
//!   the last), each node's delta interpolated by `f − ⌊f⌋` then applied over
//!   the orientations so far (`sub_7BAFB0` rotation, translation added,
//!   scale multiplied). Every entry applies in turn over the model's default
//!   orientations (`sub_7DBC70`). Interpolating the delta then applying it
//!   equals applying both frames' deltas and interpolating the results
//!   (the application is linear in the delta's quaternion, translation and
//!   scale), which is what [`CeSkyAnimation::bones_at`] does with the
//!   engine's integer-frame `runtime_overlay_frame`.
//! - **Matrices** (`sub_7DBE40`): each node matrix pre-multiplied by the
//!   sky's placement (scale 1/1024, `0.99902344 × eye`); here the bones are
//!   model-space skinning rows (`world × inverse bind`, as the object
//!   preview's) and the placement stays the material's object rows
//!   (`materials::sky_transform`), which is the same product.
//!
//! The decode is the object preview's (`ce::animation`): the extractor's
//! skeleton, the gbxmodel's rest pose conjugated and the clip inverted, the
//! overlay applied as `runtime_overlay_frame`.
//!
//! Level scenery with an animation graph loops one too
//! ([`CeSkyAnimation::read_scenery`]): `scenery_new` (HCEX X360 build
//! named, read) starts a permutation of the graph's animation 0 and sets
//! object flag 0x80 when the graph has animations;
//! `object_compute_node_matrices` (MCC tag_test `0x800F70`, read) then
//! poses the nodes from that
//! animation at frame `(object handle + game time) mod frame count` (ticks,
//! 30 a second; whole frames, no interpolation) through
//! `animation_get_node_orientations` (MCC `0x7D7360`) over nothing else.
//! `object_update` (MCC `0x8072E0`, renamed), run each tick by
//! `objects_update` (`0x809920`, renamed) for every active object, recomputes
//! the nodes (and the bounding centre at object + 92, node 0 × the
//! definition's `bounding offset`) each tick: the pose is per frame, and so
//! are the CPU readers of it here (picking, [`CeSkyAnimation::bones_at`]).
//!
//! **Which animation** ([`scenery_permutation`]): `scenery_new` (MCC
//! `0x80A790`) takes `animation_choose_random_permutation_internal(1, graph,
//! 0)` (MCC `0x7D67E0`): a draw `r` of the game-state random seed (MCC
//! `dword_5544534`, the network game's seed, so not reproducible here), then
//! from animation 0 along `next animation` the first whose cumulative weight
//! (+68, written by `animation_graph_build_permutation_weights`, MCC
//! `0x7D5BE0`, renamed) is at least `r`. The preview draws `r` from the
//! game's generator seeded by the object's index ([`scenery_draw`]): a
//! deterministic stand-in, not the game's value.

use std::sync::{Arc, Mutex, PoisonError};

use blam_tags::animation::AnimationType;
use blam_tags::animation::classic::CeAnimations;
use blam_tags::math::{Matrix4, RealPoint3d, RealQuaternion, RealVector3d};
use blam_tags::{AnimationClip, JmaKind, NodeTransform, Skeleton};

use crate::app::model_preview::ce::animation::{ce_inverted_clip, ce_jma_kind, ce_rest_pose};
use crate::app::model_preview::data::RenderModelPreviewNode;
use crate::app::model_preview::load::TagReader;

/// The phase of an entry of `period` seconds at scene time `time`
/// (`fmod(dt / period + phase, 1)` accumulated from 0): in `[0, 1)`; 0 for a
/// period of 0 (the game skips such an entry).
pub fn sky_phase(time: f32, period: f32) -> f32 {
    if period == 0.0 || !period.is_finite() || !time.is_finite() {
        return 0.0;
    }
    let phase = (time / period).rem_euclid(1.0);
    if phase >= 1.0 { 0.0 } else { phase }
}

/// The two frames and the fraction `sub_7D8C00` reads at `phase` of a clip
/// of `frame_count` frames: `⌊f⌋`, the next (0 after the last) and `f − ⌊f⌋`.
pub fn sky_frames(frame_count: u16, phase: f32) -> (usize, usize, f32) {
    let count = usize::from(frame_count.max(1));
    let frame = f32::from(frame_count.max(1)) * phase.clamp(0.0, 1.0);
    let whole = (frame.floor().max(0.0) as usize).min(count - 1);
    let fraction = if frame.floor() as usize >= count { 1.0 } else { frame - frame.floor() };
    let next = if whole + 1 >= count { 0 } else { whole + 1 };
    (whole, next, fraction)
}

/// One applied entry: its overlay clip and period.
struct SkyTrack {
    clip: AnimationClip,
    period: f32,
}

/// Game ticks a second (`game_time_get` counts these).
const TICKS_PER_SECOND: f32 = 30.0;

/// A scenery's looping animation: each frame's parent-local pose (skeleton
/// order) and the object's tick offset.
#[derive(Clone)]
struct LoopedClip {
    frames: Arc<Vec<Vec<NodeTransform>>>,
    offset: u64,
    /// The graph's animation it is.
    animation: usize,
}

impl LoopedClip {
    /// The frame shown at scene time `time`: `(offset + ticks) mod frames`.
    fn frame_at(&self, time: f32) -> usize {
        let ticks = if time.is_finite() && time > 0.0 { (time * TICKS_PER_SECOND).floor() as u64 } else { 0 };
        ((self.offset + ticks) % self.frames.len().max(1) as u64) as usize
    }
}

/// A sky's animation: the overlays its entries run, and the model's nodes
/// the bones are for.
pub struct CeSkyAnimation {
    skeleton: Skeleton,
    /// The skeleton's rest pose, conjugated (the preview's convention).
    rest: Vec<NodeTransform>,
    tracks: Vec<SkyTrack>,
    /// A level scenery's looping animation (none for a sky).
    looped: Option<LoopedClip>,
    /// The model's nodes (the vertices' node indices name these).
    nodes: Vec<RenderModelPreviewNode>,
    /// Per model node: its skeleton node, by name.
    map: Vec<Option<usize>>,
    /// The last time asked and its bones (the sky's parts all draw at one
    /// time each frame).
    last: Mutex<LastBones>,
}

/// The last time's bits and its bones.
type LastBones = Option<(u32, Arc<Vec<[f32; 4]>>)>;

impl std::fmt::Debug for CeSkyAnimation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CeSkyAnimation").field("tracks", &self.tracks.len()).field("nodes", &self.nodes.len()).finish()
    }
}

/// What reading a sky's animation found.
pub enum SkyAnimationRead {
    /// Entries the game applies.
    Animated(Box<CeSkyAnimation>),
    /// None it applies, and why (the sky draws its default orientations).
    Still(String),
}

impl CeSkyAnimation {
    /// The sky of `model` (gbxmodel path, its `nodes` from the object
    /// preview's load) animated by `graph` (model_animations path) through
    /// `entries` (`(animation index, period)`), as `render_sky` picks them
    /// (module doc).
    pub(in crate::app::model_preview) fn read(reader: &TagReader, model: &str, graph: &str, entries: &[(i16, f32)], nodes: &[RenderModelPreviewNode]) -> Result<SkyAnimationRead, String> {
        let antr = reader.load(graph, "model_animations", *b"antr").map_err(|error| error.to_string())?;
        let gbxmodel = reader.load(model, "gbxmodel", *b"mod2").ok();
        let animations = CeAnimations::new(&antr);
        let skeleton = blam_tags::extract::animation::ce_skeleton(&animations, &antr, gbxmodel.as_deref());
        let mut tracks = Vec::new();
        let mut skipped = Vec::new();
        for (k, &(index, period)) in entries.iter().enumerate() {
            if index < 0 || usize::try_from(index).is_ok_and(|i| i >= animations.len()) || period == 0.0 {
                skipped.push(format!("entry {k} (index {index}, period {period}) is skipped by the game"));
                continue;
            }
            // The game reads the graph's animation at the entry's position.
            let Some(animation) = animations.get(k) else {
                skipped.push(format!("entry {k}: the graph has no animation {k}"));
                continue;
            };
            if animation.node_count != nodes.len() {
                skipped.push(format!("entry {k}: animation `{}` animates {} nodes, the model has {}", animation.name.as_deref().unwrap_or("?"), animation.node_count, nodes.len()));
                continue;
            }
            if animation.kind() != AnimationType::Overlay {
                skipped.push(format!("entry {k}: animation `{}` is no overlay (`sub_7D8C00` applies only overlays)", animation.name.as_deref().unwrap_or("?")));
                continue;
            }
            if animation.frame_count == 0 {
                skipped.push(format!("entry {k}: animation `{}` has no frames", animation.name.as_deref().unwrap_or("?")));
                continue;
            }
            tracks.push(SkyTrack { clip: ce_inverted_clip(animation), period });
        }
        if tracks.is_empty() {
            return Ok(SkyAnimationRead::Still(if skipped.is_empty() { "no animations".to_owned() } else { skipped.join("; ") }));
        }
        let mut rest = ce_rest_pose(&skeleton, gbxmodel.as_deref());
        for transform in &mut rest {
            transform.rotation = transform.rotation.conjugate();
        }
        let map = nodes.iter().map(|node| skeleton.nodes.iter().position(|s| s.name == node.name)).collect();
        Ok(SkyAnimationRead::Animated(Box::new(Self { skeleton, rest, tracks, looped: None, nodes: nodes.to_vec(), map, last: Mutex::new(None) })))
    }

    /// A level scenery of `model` (gbxmodel path, its `nodes`) whose
    /// definition names `graph` (model_animations path), looping the
    /// graph's animation 0 as `scenery_new` and
    /// `object_compute_node_matrices` run it (module doc). `offset` stands in for the object's
    /// datum handle, which the game adds to the clock: a preview cannot know
    /// the handle's salt, so the caller passes the object's index (the
    /// order the game creates them in). `index` is the permutation of
    /// animation 0 the object runs ([`scenery_permutation`]).
    pub(in crate::app::model_preview) fn read_scenery(reader: &TagReader, model: &str, graph: &str, nodes: &[RenderModelPreviewNode], offset: u64, index: usize) -> Result<SkyAnimationRead, String> {
        let antr = reader.load(graph, "model_animations", *b"antr").map_err(|error| error.to_string())?;
        let gbxmodel = reader.load(model, "gbxmodel", *b"mod2").ok();
        let animations = CeAnimations::new(&antr);
        let Some(animation) = animations.get(index) else { return Ok(SkyAnimationRead::Still(format!("the graph has no animation {index}"))) };
        if animation.frame_count == 0 {
            return Ok(SkyAnimationRead::Still(format!("animation `{}` has no frames", animation.name.as_deref().unwrap_or("?"))));
        }
        let skeleton = blam_tags::extract::animation::ce_skeleton(&animations, &antr, gbxmodel.as_deref());
        let mut rest = ce_rest_pose(&skeleton, gbxmodel.as_deref());
        for transform in &mut rest {
            transform.rotation = transform.rotation.conjugate();
        }
        let clip = ce_inverted_clip(animation);
        let count = usize::from(clip.frame_count.max(1));
        let frames = match ce_jma_kind(animation) {
            JmaKind::Jmo => (0..count).map(|frame| clip.runtime_overlay_frame(&skeleton, &rest, frame)).collect(),
            JmaKind::Jmr => (0..count).map(|frame| clip.replacement_frame(&skeleton, &rest, frame)).collect(),
            _ => clip.pose(&skeleton, Some(&rest)).frames,
        };
        let map = nodes.iter().map(|node| skeleton.nodes.iter().position(|s| s.name == node.name)).collect();
        let looped = Some(LoopedClip { frames: Arc::new(frames), offset, animation: index });
        Ok(SkyAnimationRead::Animated(Box::new(Self { skeleton, rest, tracks: Vec::new(), looped, nodes: nodes.to_vec(), map, last: Mutex::new(None) })))
    }

    /// A scenery's animation at another object's clock offset (the decoded
    /// frames shared); `None` for a sky's.
    pub fn with_offset(&self, offset: u64) -> Option<Self> {
        let looped = self.looped.as_ref()?;
        Some(Self {
            skeleton: self.skeleton.clone(),
            rest: self.rest.clone(),
            tracks: Vec::new(),
            looped: Some(LoopedClip { frames: Arc::clone(&looped.frames), offset, animation: looped.animation }),
            nodes: self.nodes.clone(),
            map: self.map.clone(),
            last: Mutex::new(None),
        })
    }

    /// Model node 0's parent-local `(rotation, translation)` at scene time
    /// `time`, and at rest: what `object_compute_node_matrices` composes the
    /// object's root matrix with (the bounding centre's node).
    pub fn root_now_and_at_rest(&self, time: f32) -> Option<((RealQuaternion, RealVector3d), (RealQuaternion, RealVector3d))> {
        let node = self.nodes.first()?;
        let rest = bind_local(node);
        let now = match self.map[0].and_then(|s| self.locals_at(time).get(s).copied()) {
            Some(t) => (finite_rotation(t.rotation), RealVector3d { i: t.translation.x, j: t.translation.y, k: t.translation.z }),
            None => (rest.0, rest.1),
        };
        Some((now, (rest.0, rest.1)))
    }

    /// How far node 0 at scene time `time` carries `offset` (a point in
    /// node 0, the definition's `bounding offset`) from where the rest pose
    /// carries it, in the object's frame: the bounding centre's move.
    pub fn root_shift(&self, offset: [f32; 3], time: f32) -> [f32; 3] {
        let Some(((qa, ta), (qr, tr))) = self.root_now_and_at_rest(time) else { return [0.0; 3] };
        let v = RealVector3d { i: offset[0], j: offset[1], k: offset[2] };
        let a = (qa * v) + ta;
        let r = (qr * v) + tr;
        [a.i - r.i, a.j - r.j, a.k - r.k]
    }

    /// The skinning rows of every frame of a scenery's loop (none for a
    /// sky's): what bounds the pose over the whole loop.
    pub fn every_frame_bones(&self) -> Vec<Vec<[f32; 4]>> {
        let Some(looped) = &self.looped else { return Vec::new() };
        looped.frames.iter().map(|locals| self.rows_of(locals)).collect()
    }

    /// The skinning rows of skeleton-order parent-local `locals`.
    fn rows_of(&self, locals: &[NodeTransform]) -> Vec<[f32; 4]> {
        skin_rows(&self.nodes, |index, node| match self.map[index].and_then(|s| locals.get(s)) {
            Some(transform) => (finite_rotation(transform.rotation), RealVector3d { i: transform.translation.x, j: transform.translation.y, k: transform.translation.z }, if transform.scale.is_finite() { transform.scale } else { 1.0 }),
            None => bind_local(node),
        })
    }

    /// The graph's animation a scenery loops (0 for a sky).
    pub fn animation_index(&self) -> usize {
        self.looped.as_ref().map_or(0, |looped| looped.animation)
    }

    /// The entries applied.
    pub fn tracks(&self) -> usize {
        self.tracks.len()
    }

    /// Each skeleton node's parent-local transform at scene time `time`:
    /// a scenery's looping frame (else the rest pose), then every entry's
    /// overlay over it in turn.
    pub fn locals_at(&self, time: f32) -> Vec<NodeTransform> {
        let mut base = match &self.looped {
            Some(looped) => looped.frames.get(looped.frame_at(time)).cloned().unwrap_or_else(|| self.rest.clone()),
            None => self.rest.clone(),
        };
        for track in &self.tracks {
            let (whole, next, fraction) = sky_frames(track.clip.frame_count, sky_phase(time, track.period));
            let a = track.clip.runtime_overlay_frame(&self.skeleton, &base, whole);
            let b = track.clip.runtime_overlay_frame(&self.skeleton, &base, next);
            base = a.iter().zip(&b).map(|(a, b)| blend(a, b, fraction)).collect();
        }
        base
    }

    /// The model's skinning rows at scene time `time` (three rows a model
    /// node, `world × inverse bind`; an unanimated node lands on its bind
    /// pose).
    pub fn bones_at(&self, time: f32) -> Arc<Vec<[f32; 4]>> {
        let key = time.to_bits();
        if let Some((at, bones)) = self.last.lock().unwrap_or_else(PoisonError::into_inner).as_ref()
            && *at == key
        {
            return Arc::clone(bones);
        }
        let bones = Arc::new(self.rows_of(&self.locals_at(time)));
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some((key, Arc::clone(&bones)));
        bones
    }
}

/// The game's random draw (`real_random` in
/// `animation_choose_random_permutation_internal`, MCC `0x7D67E0`): the seed
/// stepped by `1664525 × seed + 1013904223`, its high 16 bits ÷ 65535. Seeded
/// here by the object's index ([`scenery_permutation`]'s stand-in for the
/// game-state seed).
pub fn scenery_draw(object: u64) -> f32 {
    let seed = (object as u32).wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    f32::from((seed >> 16) as u16) * 0.000_015_259_022
}

/// The permutation of animation 0 a scenery runs for the draw `r` (module
/// doc): `animation_graph_build_permutation_weights` (MCC `0x7D5BE0`) walks
/// animation 0's `next animation` chain summing each `|weight|` (1 where it
/// is under 0.0001) and stores each member's running sum ÷ the total; a
/// chain that comes back to a member already counted is cut after its head,
/// which then stands alone (its own `|weight|` the total). The pick is the
/// first member whose share is at least `r`, else the chain's end (`NONE`
/// in the game, which leaves the object unanimated: `None` here). `weights`
/// is each animation's (`weight`, `next animation`).
pub fn scenery_permutation(weights: &[(f32, i16)], r: f32) -> Option<usize> {
    let share = |w: f32| if (w - 0.0).abs() >= 0.000_1 { w.abs() } else { 1.0 };
    let mut chain = vec![0usize];
    let mut total = share(weights.first()?.0);
    let mut cut = false;
    while let Some(next) = usize::try_from(weights[*chain.last()?].1).ok().filter(|&n| n < weights.len()) {
        if chain.contains(&next) {
            cut = true;
            break;
        }
        total += share(weights[next].0);
        chain.push(next);
    }
    if cut {
        chain.truncate(1);
        total = weights[0].0.abs();
    }
    let mut sum = 0.0;
    chain.into_iter().find(|&k| {
        sum += share(weights[k].0);
        sum / total >= r
    })
}

/// Each animation's (`weight`, `next animation`) of a model_animations tag
/// (what [`scenery_permutation`] walks).
pub fn animation_weights(antr: &blam_tags::TagFile) -> Vec<(f32, i16)> {
    let Some(block) = antr.root().field("animations").and_then(|f| f.as_block()) else { return Vec::new() };
    block.iter().map(|a| (a.read_real("weight").unwrap_or(0.0), a.read_block_index("next animation"))).collect()
}

/// A rotation the matrices can take: a non-finite one stands as identity
/// (as the preview's `PreviewNodeTransform` takes it).
fn finite_rotation(rotation: RealQuaternion) -> RealQuaternion {
    let q = rotation.normalized();
    if [q.i, q.j, q.k, q.w].iter().all(|v| v.is_finite()) { q } else { RealQuaternion::IDENTITY }
}

/// `a` to `b` by `t`: the rotation by nlerp on the shorter arc, translation
/// and scale linearly.
fn blend(a: &NodeTransform, b: &NodeTransform, t: f32) -> NodeTransform {
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    NodeTransform {
        rotation: a.rotation.nlerp(b.rotation, t).normalized(),
        translation: RealPoint3d { x: lerp(a.translation.x, b.translation.x), y: lerp(a.translation.y, b.translation.y), z: lerp(a.translation.z, b.translation.z) },
        scale: lerp(a.scale, b.scale),
    }
}

/// A model node's bind (parent-local) transform.
fn bind_local(node: &RenderModelPreviewNode) -> (RealQuaternion, RealVector3d, f32) {
    let [i, j, k, w] = node.bind_rotation;
    let [x, y, z] = node.bind_translation;
    (finite_rotation(RealQuaternion { i, j, k, w }), RealVector3d { i: x, j: y, k: z }, 1.0)
}

/// The skinning rows of `nodes` posed by `local` (parent-local rotation,
/// translation, scale per node): world transforms parents first (as the
/// preview's `world_pose`), each times its node's inverse bind, three rows
/// a node.
pub(in crate::app::model_preview) fn skin_rows(nodes: &[RenderModelPreviewNode], mut local: impl FnMut(usize, &RenderModelPreviewNode) -> (RealQuaternion, RealVector3d, f32)) -> Vec<[f32; 4]> {
    let mut world: Vec<(RealQuaternion, RealVector3d, f32)> = Vec::with_capacity(nodes.len());
    let mut rows = Vec::with_capacity(nodes.len() * 3);
    for (index, node) in nodes.iter().enumerate() {
        let (rotation, translation, scale) = local(index, node);
        let placed = match usize::try_from(node.parent).ok().and_then(|parent| world.get(parent)).copied() {
            Some((parent_rotation, parent_translation, parent_scale)) => {
                ((parent_rotation * rotation).normalized(), parent_translation + (parent_rotation * (translation * parent_scale)), parent_scale * scale)
            }
            None => (rotation, translation, scale),
        };
        world.push(placed);
        let (r, t, s) = placed;
        let matrix = Matrix4::from_loc_rot_scale(RealPoint3d { x: t.i, y: t.j, z: t.k }, r, s);
        let inverse_bind = Matrix4 { m: [node.inverse_bind[0], node.inverse_bind[1], node.inverse_bind[2], [0.0, 0.0, 0.0, 1.0]] };
        let skin = matrix * inverse_bind;
        rows.extend([skin.m[0], skin.m[1], skin.m[2]]);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The phase runs from 0 over each period and wraps; a period of 0
    /// holds 0; the frames are the floor, the next and the fraction, the
    /// last frame's next frame 0.
    #[test]
    fn the_phase_wraps_each_period_and_frames_interpolate() {
        assert_eq!(sky_phase(0.0, 200.0), 0.0);
        assert!((sky_phase(50.0, 200.0) - 0.25).abs() < 1e-6);
        assert!((sky_phase(250.0, 200.0) - 0.25).abs() < 1e-6, "one period on is the same moment");
        assert_eq!(sky_phase(10.0, 0.0), 0.0);
        assert!((sky_phase(-50.0, 200.0) - 0.75).abs() < 1e-6);
        assert_eq!(sky_frames(10, 0.0), (0, 1, 0.0));
        let (whole, next, fraction) = sky_frames(10, 0.25);
        assert_eq!((whole, next), (2, 3));
        assert!((fraction - 0.5).abs() < 1e-5);
        let (whole, next, _) = sky_frames(10, 0.95);
        assert_eq!((whole, next), (9, 0), "after the last frame comes frame 0");
        // The control: a clip of one frame interpolates frame 0 with itself.
        assert_eq!(sky_frames(1, 0.5).0, 0);
        assert_eq!(sky_frames(1, 0.5).1, 0);
    }

    /// The permutation walk (`animation_graph_build_permutation_weights`,
    /// `animation_choose_random_permutation_internal`): animation 0 → 2 → 3
    /// weighing 1, 2 and 1 (a weight of 0 counts 1) splits the draw at
    /// 0.25 and 0.75; a chain that comes back on itself stands as its head
    /// alone. The control: the old rule (always animation 0) is right only
    /// for a draw under 0.25. The draw is the game's generator, seeded per
    /// object: the same object draws the same, two objects differ.
    #[test]
    fn a_scenery_picks_its_permutation_by_weight() {
        let chain = [(1.0, 2), (5.0, -1), (2.0, 3), (0.0, -1)];
        assert_eq!(scenery_permutation(&chain, 0.1), Some(0));
        assert_eq!(scenery_permutation(&chain, 0.25), Some(0));
        assert_eq!(scenery_permutation(&chain, 0.3), Some(2), "the control: not animation 0");
        assert_eq!(scenery_permutation(&chain, 0.8), Some(3));
        assert_eq!(scenery_permutation(&chain, 1.0), Some(3));
        assert_eq!(scenery_permutation(&[(1.0, -1)], 0.99), Some(0), "one animation is always taken");
        let looped = [(2.0, 1), (1.0, 0)];
        assert_eq!(scenery_permutation(&looped, 0.9), Some(0), "a looping chain is its head alone");
        assert_eq!(scenery_permutation(&[], 0.5), None);
        assert_eq!(scenery_draw(7), scenery_draw(7));
        assert_ne!(scenery_draw(7), scenery_draw(8));
        assert!((0..1000).map(scenery_draw).all(|r| (0.0..=1.0).contains(&r)));
    }

    fn node(name: &str, parent: i16, translation: [f32; 3]) -> RenderModelPreviewNode {
        // Bind: identity rotation, so the inverse bind undoes the summed
        // translation.
        RenderModelPreviewNode { name: name.to_owned(), parent, bind_rotation: [0.0, 0.0, 0.0, 1.0], bind_translation: translation, inverse_bind: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] }
    }

    /// The bind pose skins to identity rows; a child carries its parent's
    /// move. The control: a moved root moves both nodes' rows.
    #[test]
    fn skin_rows_follow_the_parents() {
        let mut nodes = vec![node("root", -1, [0.0; 3]), node("child", 0, [1.0, 0.0, 0.0])];
        nodes[1].inverse_bind = [[1.0, 0.0, 0.0, -1.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let still = skin_rows(&nodes, |_, node| bind_local(node));
        for (row, expect) in still.iter().zip([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]].iter().cycle()) {
            for k in 0..4 {
                assert!((row[k] - expect[k]).abs() < 1e-5, "{still:?}");
            }
        }
        let moved = skin_rows(&nodes, |index, node| {
            let (r, t, s) = bind_local(node);
            if index == 0 { (r, RealVector3d { i: 0.0, j: 0.0, k: 2.0 }, s) } else { (r, t, s) }
        });
        assert!((moved[2][3] - 2.0).abs() < 1e-5 && (moved[5][3] - 2.0).abs() < 1e-5, "{moved:?}");
    }

    /// With `BLAM_TEST_HCEEK`: the kit's one animated sky
    /// (`sky\sky_x10\space_x10`: entry 0, a 200 s period) reads as an
    /// overlay on its model's nodes; its bones move between two moments of
    /// the period and are the same one whole period on. Prints the counts.
    #[test]
    fn the_x10_sky_turns_over_its_period() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("the_x10_sky_turns_over_its_period: kit skipped (no Halo CE kit)");
            return;
        };
        let mut builder = super::super::level_objects::CeObjectBuilder::new(&source);
        let model = "sky\\sky_x10\\sky_x10";
        let nodes = builder.nodes(model).expect("the x10 sky model loads");
        let read = CeSkyAnimation::read(builder.reader(), model, model, &[(0, 200.0)], &nodes).expect("the graph reads");
        let animation = match read {
            SkyAnimationRead::Animated(animation) => animation,
            SkyAnimationRead::Still(why) => panic!("the x10 sky applies nothing: {why}"),
        };
        let (a, b, again) = (animation.bones_at(0.0), animation.bones_at(50.0), animation.bones_at(250.0));
        let largest = |x: &[[f32; 4]], y: &[[f32; 4]]| x.iter().zip(y).flat_map(|(p, q)| p.iter().zip(q).map(|(u, v)| (u - v).abs())).fold(0.0f32, f32::max);
        eprintln!("NOTE x10 sky: {} nodes, {} tracks; bones 0 s vs 50 s differ by {}, 50 s vs 250 s by {}", nodes.len(), animation.tracks(), largest(&a, &b), largest(&b, &again));
        assert_eq!(a.len(), nodes.len() * 3);
        assert!(largest(&a, &b) > 1e-3, "a quarter period on, the sky has turned");
        assert!(largest(&b, &again) < 1e-4, "one period on is the same moment");
        // The control: a period of 0 is skipped, and the sky stands still.
        let still = CeSkyAnimation::read(builder.reader(), model, model, &[(0, 0.0)], &nodes).expect("the graph reads");
        assert!(matches!(still, SkyAnimationRead::Still(_)), "a period of 0 applies nothing");
    }

    /// The animated sky gate (CE kit and a GPU): the x10 sky alone in a
    /// scene, drawn by the level's sky stage from the eye in six directions,
    /// at scene times 0 s and 50 s (a quarter period): the pictures differ;
    /// at 50 s and 250 s (one period on) they are the same, and the same
    /// time drawn twice is the same picture (a still view holds one moment).
    /// The control, which must agree where the animated pictures differ: the
    /// sky's materials without the animation draw 0 s and 50 s alike.
    #[test]
    fn the_x10_sky_moves_on_the_gpu() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::gpu::{DEPTH_CLEAR, SceneTargets};
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::harness::shot::shoot_into;
        use crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM;
        use crate::app::model_preview::next::scene::{DrawableTags, FadeRange, Instance, InstanceLighting, PickId, Scene, VisibleSet};
        use crate::app::model_preview::next::stages::desc::{ClearValues, StageKind, TargetRef, TargetSet};
        use crate::app::model_preview::next::stages::{FrameDesc, StageDesc, run_frame};
        use crate::core::game::GameId;
        use super::super::materials::CeObjectValues;
        use super::super::structure::{ce_frame_targets, ce_sky_stage};
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("the_x10_sky_moves_on_the_gpu: kit skipped (no Halo CE kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("the_x10_sky_moves_on_the_gpu") else { return };
        let mut builder = super::super::level_objects::CeObjectBuilder::new(&source);
        let model = "sky\\sky_x10\\sky_x10";
        let mut scene = Scene::default();
        let mesh = builder.mesh(&mut scene, model, true).expect("the x10 sky meshes");
        scene.instances.push(Instance {
            mesh,
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: DrawableTags::SKY,
            pick: PickId::new(super::super::level_objects::SKY_PICK_KIND, 0),
        });
        let nodes = builder.nodes(model).expect("the x10 sky model loads");
        let animation: Arc<CeSkyAnimation> = match CeSkyAnimation::read(builder.reader(), model, model, &[(0, 200.0)], &nodes).expect("the graph reads") {
            SkyAnimationRead::Animated(animation) => Arc::from(animation),
            SkyAnimationRead::Still(why) => panic!("the x10 sky applies nothing: {why}"),
        };
        let set = |animated: bool| {
            for material in &builder.materials {
                material.set_object(CeObjectValues { sky: true, animation: animated.then(|| Arc::clone(&animation)), ..CeObjectValues::default() });
            }
        };
        const SIZE: [u32; 2] = [320, 240];
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let targets = SceneTargets::new(gpu, SIZE);
        let all = VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() };
        let mut draw = |scene: &mut Scene, time: f32, yaw: f32, pitch: f32| {
            scene.constants.view.time = time;
            let scene: &Scene = scene;
            let camera = FreeCamera { position: blam_tags::math::RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw, pitch, fov_y: 1.4, speed: 1.0 };
            let view = camera.view(SIZE);
            let clear = StageDesc {
                name: "clear",
                kind: StageKind::Clear,
                targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
                clear: Some(ClearValues { color: Some([0.0, 0.0, 0.0, 1.0]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
                ..StageDesc::default()
            };
            let frame = FrameDesc { targets: ce_frame_targets(), stages: vec![clear, ce_sky_stage(view, &[0])], shaders: Vec::new() };
            let mut last = None;
            for _ in 0..8 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, scene, &all, &mut caches, &view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = Some((shot.ldr, shot.stats));
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            let (pixels, stats) = last.expect("a round");
            assert!(stats.pipelines_failed == 0 && stats.errors.is_empty() && stats.layout_mismatches == 0, "{:?}", stats.errors);
            pixels
        };
        let differ = |a: &[u8], b: &[u8]| a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(x, y)| x[..3].iter().zip(&y[..3]).any(|(p, q)| p.abs_diff(*q) > 2)).count();
        let directions = [(0.0f32, 0.0f32), (std::f32::consts::FRAC_PI_2, 0.0), (std::f32::consts::PI, 0.0), (3.0 * std::f32::consts::FRAC_PI_2, 0.0), (0.0, 1.4), (0.0, -1.4)];
        let (mut moved, mut period, mut held, mut still) = (0, 0, 0, 0);
        for (yaw, pitch) in directions {
            set(true);
            let start = draw(&mut scene, 0.0, yaw, pitch);
            let quarter = draw(&mut scene, 50.0, yaw, pitch);
            let again = draw(&mut scene, 50.0, yaw, pitch);
            let later = draw(&mut scene, 250.0, yaw, pitch);
            moved += differ(&start, &quarter);
            held += differ(&quarter, &again);
            period += differ(&quarter, &later);
            set(false);
            let a = draw(&mut scene, 0.0, yaw, pitch);
            let b = draw(&mut scene, 50.0, yaw, pitch);
            still += differ(&a, &b);
        }
        eprintln!("NOTE x10 sky on the GPU: 0 s vs 50 s {moved} pixels; 50 s twice {held}; 50 s vs 250 s {period}; unanimated 0 s vs 50 s {still}");
        assert!(moved > 50, "a quarter period on, the sky's picture moved ({moved} pixels)");
        assert_eq!(held, 0, "one time drawn twice is one picture");
        assert_eq!(period, 0, "one period on is the same moment (fract(250 / 200) = fract(50 / 200))");
        assert_eq!(still, 0, "without the animation the sky stands still (the control)");
    }
}
