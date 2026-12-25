//! Posing a skeleton by hand, for viewing: joints dragged in the viewport,
//! over the bind pose or over whatever an animation poses.
//!
//! What is chosen here (the joints, what the gizmo does, how many nodes
//! follow, whether limits hold, the pins) and the drag under way. The pose
//! itself is a `LocalPose`: a turn and a scale per node, and how far the
//! roots are moved, laid over the preview's pose after the animation and the
//! game's IK. It turns and reaches within the physics model's joint limits
//! (`blam_sim::animations::skeleton_pose`).
//!
//! Dragging a joint carries it across the plane through it that faces the
//! camera, turning the chain of nodes above it. Dragging the root moves the
//! whole skeleton; Alt-dragging a joint twists it about its bone. A pinned
//! joint stays where it was pinned, its own chain turned to hold it there
//! whatever else moves.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

use blam_sim::animations::animation_pose::{PosedSkeleton, SkeletonCache, pose_at_rest, pose_skeleton};
use blam_sim::animations::animation_pose_solver::JointLimit;
use blam_sim::animations::skeleton_pose::{DEFAULT_CHAIN, LocalPose};
use blam_sim::models::models::LoadedObject;
use blam_sim::models::render_model_markers::RenderModelPreviewNode;
use blam_sim::objects::object_placement::ObjectIndex;
use blam_sim::objects::object_states::ObjectStates;
use blam_tags::math::matrix_math::{affine_inverse, compose};
use blam_tags::math::real_math::{length, minus, plus};

use super::frame::object_feed::Fed;
use super::viewport::handles::{Handle, HandleDrag, HandleMove};

/// The hand pose, and the posing under way.
pub(in crate::app) struct PoseEdit {
    /// Whether a drag on a joint poses it rather than orbiting the camera.
    pub(in crate::app) on: bool,
    /// What is laid over the pose beneath. Shared with what draws it: a
    /// change makes another one.
    pub(in crate::app) laid: Arc<LocalPose>,
    /// The joint last picked, the active one, which carries the gizmo.
    pub(in crate::app) selected: Option<usize>,
    /// The other joints selected with it (Shift+click), which the gizmo's
    /// drags take along. See [`PoseEdit::joints`].
    pub(in crate::app) selection: BTreeSet<usize>,
    /// The drag under way.
    pub(in crate::app) dragging: Option<PoseDrag>,
    /// Each selected joint's scale at the press, which a scale drag scales
    /// from: every joint keeps its own proportion to the pointer, so one held
    /// at the end of the range comes back as it was. Empty with no drag under
    /// way.
    scales_at_press: BTreeMap<usize, f32>,
    /// How many nodes above a dragged joint turn to follow it: its parent
    /// alone at 1. Set in the pose strip, or while dragging with `[` and
    /// `]` or the wheel; a joint with fewer above it turns all it has.
    pub(in crate::app) chain: usize,
    /// Whether the physics model's joint limits hold.
    pub(in crate::app) limits: bool,
    /// What the selected joint's gizmo does.
    pub(in crate::app) gizmo: GizmoMode,
    /// Whether the gizmo runs along the active joint's own axes, as it is
    /// posed, rather than the model's.
    pub(in crate::app) local: bool,
    /// Each pinned joint and where it was pinned, in model space.
    pub(in crate::app) pins: BTreeMap<usize, [f32; 3]>,
    /// The skeleton the pose is for; `None` before the first one.
    skeleton: Option<PoseSkeleton>,
    drawn: Option<DrawnPose>,
    /// What the shown object was last given of the page's choices.
    pub(in crate::app::model_preview) fed: Fed,
    pub(in crate::app::model_preview) animation_list: AnimationList,
}

/// Keep the held-weapon filter until the clip list or the held weapons change.
#[derive(Default)]
pub(in crate::app::model_preview) struct AnimationList {
    object: Weak<LoadedObject>,
    primary: Option<String>,
    secondary: Option<String>,
    hidden: BTreeSet<usize>,
}

impl AnimationList {
    pub(in crate::app::model_preview) fn hidden(
        &mut self,
        object: Option<&Arc<LoadedObject>>,
        primary: Option<&str>,
        secondary: Option<&str>,
    ) -> &BTreeSet<usize> {
        let Some(object) = object else {
            *self = Self::default();
            return &self.hidden;
        };
        if self.object.as_ptr() != Arc::as_ptr(object)
            || self.primary.as_deref() != primary
            || self.secondary.as_deref() != secondary
        {
            self.object = Arc::downgrade(object);
            self.primary = primary.map(str::to_owned);
            self.secondary = secondary.map(str::to_owned);
            self.hidden = super::data::hidden_clips(object, primary, secondary);
        }
        &self.hidden
    }
}

/// A model's nodes, and what posing needs of them.
struct PoseSkeleton {
    nodes: Arc<[RenderModelPreviewNode]>,
    cache: SkeletonCache,
}

/// The joints displayed by the gizmo, reconstructed from the shared skinning
/// rows without sampling the clip, its overlays, or its IK a second time.
struct DrawnPose {
    skinning: Option<Arc<[[f32; 4]]>>,
    pose: Arc<PosedSkeleton>,
}

/// Whether two models have the same joints: a pose's node numbers mean the
/// same in both, whatever else a load changed.
fn same_joints(a: &[RenderModelPreviewNode], b: &[RenderModelPreviewNode]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.parent == b.parent && a.name == b.name)
}

/// A joint being dragged.
#[derive(Debug, Clone)]
pub(in crate::app) struct PoseDrag {
    pub(in crate::app) joint: usize,
    pub(in crate::app) by: PoseGrab,
    /// The gizmo's axes as the drag began, which a move keeps to while the
    /// joint moves under them.
    axes: Axes,
    /// Where the joint stood when the drag began, which a handle's line or
    /// plane runs through.
    anchor: [f32; 3],
    /// Where a handle last brought the joint, on its line or plane.
    held: [f32; 3],
    /// How far a ring has turned the joint so far, in radians.
    turned: f32,
}

/// What a press on the skeleton took.
#[derive(Debug, Clone)]
pub(in crate::app) enum PoseGrab {
    /// The joint itself, dragged across the plane facing the camera.
    Joint,
    /// The joint with Alt held: twisted about its bone.
    Twist,
    /// A handle of the active joint's gizmo.
    Handle(Handle, HandleDrag),
}

/// What a drag asks of the joint it holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app) enum PoseMove {
    /// To this place in model space.
    To([f32; 3]),
    /// Further about its bone, in radians.
    Twist(f32),
    /// What its handle asks for, all told since the press.
    Handle(HandleMove),
}

/// What the selected joint's gizmo does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::app) enum GizmoMode {
    /// Arrows and squares that move it.
    #[default]
    Move,
    /// Rings that turn it.
    Rotate,
    /// A circle that scales it, and what hangs below it.
    Scale,
}

/// The gizmo's three axes, x, y and z, each a unit vector in model space.
pub(in crate::app) type Axes = [[f32; 3]; 3];

/// The model's own axes: x forward, y left, z up.
pub(in crate::app) const GLOBAL_AXES: Axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// A node's own axes as it is posed: its world transform's x, y and z
/// (`PosedSkeleton::worlds`), as each node's frame runs forward, left, up.
fn axes_of(world: &[f32; 12]) -> Axes {
    std::array::from_fn(|axis| {
        let column = [world[3 * axis], world[3 * axis + 1], world[3 * axis + 2]];
        let long = length(column);
        if long < 1e-9 { GLOBAL_AXES[axis] } else { column.map(|value| value / long) }
    })
}

/// Where `joint` stands in `posed`.
fn place_of(posed: &PosedSkeleton, joint: usize) -> Option<[f32; 3]> {
    posed.worlds.get(joint).map(|world| [world[9], world[10], world[11]])
}

impl Default for PoseEdit {
    fn default() -> Self {
        Self {
            on: false,
            laid: Arc::default(),
            selected: None,
            selection: BTreeSet::new(),
            dragging: None,
            scales_at_press: BTreeMap::new(),
            chain: DEFAULT_CHAIN,
            limits: true,
            gizmo: GizmoMode::Move,
            local: false,
            pins: BTreeMap::new(),
            skeleton: None,
            drawn: None,
            fed: Fed::default(),
            animation_list: AnimationList::default(),
        }
    }
}

impl PoseEdit {
    /// Whether any node is turned or scaled, or the skeleton moved, from
    /// the pose beneath.
    pub(in crate::app) fn is_posed(&self) -> bool {
        self.laid.is_posed()
    }

    /// One more node above a dragged joint turning to follow it, or one
    /// fewer, from 1 to `most`.
    pub(in crate::app) fn step_chain(&mut self, more: bool, most: usize) {
        self.chain = if more { self.chain + 1 } else { self.chain.saturating_sub(1) }.clamp(1, most.max(1));
    }

    /// `joint`'s scale over the scale beneath: 1 unscaled.
    pub(in crate::app) fn scale_of(&self, joint: usize) -> f32 {
        self.laid.local.get(joint).map_or(1.0, |laid| laid.scale)
    }

    /// Scale `joint`, and what hangs below it, to `scale` over the scale
    /// beneath, held within the range a hand pose has; back to 1, it is
    /// unscaled.
    fn set_scale(&mut self, joint: usize, scale: f32) {
        let scale = if (scale - 1.0).abs() < 1e-4 { 1.0 } else { scale };
        Arc::make_mut(&mut self.laid).set_scale(joint, scale);
    }

    /// The pose is of a model with `nodes` from here on. The same skeleton
    /// loaded again (a weapon pick, Game Shaders, a level of detail) keeps
    /// it; another one starts unposed.
    pub(in crate::app) fn follow(&mut self, nodes: &Arc<[RenderModelPreviewNode]>) {
        let kept = match &self.skeleton {
            Some(skeleton) if Arc::ptr_eq(&skeleton.nodes, nodes) => return,
            Some(skeleton) => same_joints(&skeleton.nodes, nodes),
            None => false,
        };
        if !kept {
            *self = Self {
                on: self.on,
                chain: self.chain,
                limits: self.limits,
                gizmo: self.gizmo,
                local: self.local,
                fed: std::mem::take(&mut self.fed),
                animation_list: std::mem::take(&mut self.animation_list),
                ..Self::default()
            };
        }
        self.skeleton = Some(PoseSkeleton { nodes: Arc::clone(nodes), cache: SkeletonCache::of(nodes) });
        self.drawn = None;
    }

    /// The skeleton at rest; `None` before the first model with nodes.
    pub(in crate::app) fn skeleton(&self) -> Option<&SkeletonCache> {
        self.skeleton.as_ref().map(|skeleton| &skeleton.cache)
    }

    /// Every turn, scale, move and pin undone.
    pub(in crate::app) fn reset(&mut self) {
        Arc::make_mut(&mut self.laid).reset(None);
        self.pins.clear();
        self.release();
    }

    /// Scale each of `joints` to its scale at the press times `factor`:
    /// where the drag is depends only on the pointer, never on the way it
    /// came. A joint the press didn't note scales from where it is.
    fn scale_from_press(&mut self, joints: &[usize], factor: f32) {
        for &joint in joints {
            let from = self.scales_at_press.get(&joint).copied().unwrap_or_else(|| self.scale_of(joint));
            self.set_scale(joint, from * factor);
        }
    }

    /// Every selected joint, the active one among them, in node order.
    pub(in crate::app) fn joints(&self) -> Vec<usize> {
        let mut all = self.selection.clone();
        all.extend(self.selected);
        all.into_iter().collect()
    }

    /// Whether `joint` is selected, active or not.
    pub(in crate::app) fn is_selected(&self, joint: usize) -> bool {
        self.selected == Some(joint) || self.selection.contains(&joint)
    }

    /// `joint` made the active joint, the selection otherwise kept.
    fn activate(&mut self, joint: usize) {
        self.selection.extend(self.selected);
        self.selection.remove(&joint);
        self.selected = Some(joint);
    }

    /// `joint` alone selected, or nothing.
    pub(in crate::app) fn select_only(&mut self, joint: Option<usize>) {
        self.selection.clear();
        self.selected = joint;
    }

    /// Shift+click: `joint` added to the selection and made active, or, if
    /// it was selected, taken out of it; the active joint then falls to the
    /// last of the rest.
    pub(in crate::app) fn toggle_selected(&mut self, joint: usize) {
        if self.is_selected(joint) {
            self.selection.remove(&joint);
            if self.selected == Some(joint) {
                self.selected = self.selection.pop_last();
            }
        } else {
            self.selection.extend(self.selected);
            self.selected = Some(joint);
        }
    }

    /// Shift+double-click: `joint` and every node below it added to the
    /// selection, `joint` active.
    pub(in crate::app) fn select_below(&mut self, joint: usize) {
        self.selection.extend(self.selected);
        if let Some(skeleton) = &self.skeleton {
            self.selection.extend((0..skeleton.cache.len()).filter(|&node| skeleton.cache.descends(node, joint)));
        }
        self.selection.remove(&joint);
        self.selected = Some(joint);
    }

    /// Pin `joint` where it stands, or unpin it.
    pub(in crate::app) fn toggle_pin(&mut self, joint: usize, at: [f32; 3]) {
        if self.pins.remove(&joint).is_none() {
            self.pins.insert(joint, at);
        }
    }
}

// =============================================================================
// The drag
// =============================================================================

impl PoseEdit {
    /// Take hold of `joint`. A joint taken itself is selected alone, or, if
    /// it is selected already, takes the selection with it.
    pub(in crate::app) fn press(&mut self, joint: usize, by: PoseGrab) {
        let posed = self.posed();
        let Some(at) = place_of(&posed, joint) else {
            return;
        };
        match by {
            PoseGrab::Handle(..) => {}
            PoseGrab::Joint | PoseGrab::Twist if self.is_selected(joint) => self.activate(joint),
            PoseGrab::Joint | PoseGrab::Twist => self.select_only(Some(joint)),
        }
        self.scales_at_press = self.joints().into_iter().map(|joint| (joint, self.scale_of(joint))).collect();
        self.dragging = None;
        let axes = self.gizmo_axes(&posed);
        self.dragging = Some(PoseDrag { joint, by, axes, anchor: at, held: at, turned: 0.0 });
    }

    /// The drag is over.
    pub(in crate::app) fn release(&mut self) {
        self.dragging = None;
        self.scales_at_press.clear();
    }

    /// Bring the held joint, and the selection with it, where the drag asks,
    /// within the model's joint `limits`, and every pin back to where it was
    /// pinned. The caller asks for another frame: the object is given the
    /// pose at the start of one.
    pub(in crate::app) fn drag(&mut self, to: PoseMove, limits: &[JointLimit]) {
        let (Some(drag), Some(model)) = (self.dragging.clone(), self.beneath()) else {
            return;
        };
        let limits = if self.limits { model.bind_limits(limits) } else { Vec::new() };
        match to {
            // The gizmo's scale, turn and twist take every selected joint,
            // each about its own origin, nested ones adding up (a hand's
            // finger joints curl together).
            PoseMove::Handle(HandleMove::Scale(factor)) => {
                let joints = self.joints();
                self.scale_from_press(&joints, factor);
            }
            PoseMove::Handle(HandleMove::Rotate { axis, angle }) => {
                let own = match drag.by {
                    PoseGrab::Handle(Handle::Ring(ring), _) if self.local => Some(ring % 3),
                    PoseGrab::Handle(..) | PoseGrab::Joint | PoseGrab::Twist => None,
                };
                self.turn(&model, &limits, axis, own, angle - drag.turned);
                if let Some(drag) = &mut self.dragging {
                    drag.turned = angle;
                }
            }
            PoseMove::Twist(angle) => {
                for joint in self.joints() {
                    let posed = self.posed_over(&model);
                    if let Some(bone) = posed.bone(&model, joint) {
                        let by = posed.turn_about(&model, joint, bone, angle);
                        Arc::make_mut(&mut self.laid).rotate(joint, by, &limits);
                    }
                }
            }
            PoseMove::Handle(HandleMove::Translate(by)) => {
                self.carry(&model, &limits, drag.joint, plus(drag.anchor, by), Some(drag.held));
            }
            PoseMove::To(target) => self.carry(&model, &limits, drag.joint, target, None),
        }
        self.hold_pins(&model, &limits, Some(drag.joint));
    }

    /// Turn every selected joint by `angle` radians about `axis`, or each
    /// about its `own` axis of that number.
    fn turn(&mut self, model: &SkeletonCache, limits: &[JointLimit], axis: [f32; 3], own: Option<usize>, angle: f32) {
        for joint in self.joints() {
            let posed = self.posed_over(model);
            let Some(world) = posed.worlds.get(joint) else {
                continue;
            };
            let along = own.map_or(axis, |own| axes_of(world)[own]);
            let by = posed.turn_about(model, joint, along, angle);
            Arc::make_mut(&mut self.laid).rotate(joint, by, limits);
        }
    }

    /// Bring `joint` to `target` through its chain, or, `held` to a line or
    /// plane at that place, as far along it as the chain reaches. The other
    /// selected joints go as far as it did, each through its own chain.
    fn carry(&mut self, model: &SkeletonCache, limits: &[JointLimit], joint: usize, target: [f32; 3], held: Option<[f32; 3]>) {
        let before = self.posed_over(model);
        let Some(stood) = place_of(&before, joint) else {
            return;
        };
        let others: Vec<(usize, [f32; 3])> = moved_with(model, &self.joints(), joint)
            .into_iter()
            .filter_map(|other| Some((other, place_of(&before, other)?)))
            .collect();
        if model.parent(joint).is_none() {
            // The root: the whole skeleton moves with it, the others too.
            self.move_roots(model, minus(target, stood));
        } else {
            let laid = Arc::make_mut(&mut self.laid);
            match held {
                Some(from) => {
                    let reached = laid.reach_held(model, joint, self.chain, (from, target), limits);
                    if let Some(drag) = &mut self.dragging {
                        drag.held = reached;
                    }
                }
                None => laid.reach_by(model, joint, self.chain, target, limits),
            }
            let moved = place_of(&self.posed_over(model), joint).map_or([0.0; 3], |reached| minus(reached, stood));
            for &(other, from) in others.iter().filter(|(other, _)| model.parent(*other).is_some()) {
                Arc::make_mut(&mut self.laid).reach_by(model, other, self.chain, plus(from, moved), limits);
            }
        }
        // A pinned joint moved is pinned where it is moved to.
        let now = self.posed_over(model);
        for moved in std::iter::once(joint).chain(others.iter().map(|&(other, _)| other)) {
            if let (Some(pin), Some(at)) = (self.pins.get_mut(&moved), place_of(&now, moved)) {
                *pin = at;
            }
        }
    }

    /// Move the whole skeleton further by `by`, in model space.
    fn move_roots(&mut self, model: &SkeletonCache, by: [f32; 3]) {
        let laid = Arc::make_mut(&mut self.laid);
        for root in (0..model.len()).filter(|&node| model.parent(node).is_none()) {
            let from = laid.local.get(root).map_or([0.0; 3], |laid| laid.translation.to_array());
            laid.set_offset(root, plus(from, by));
        }
    }

    /// Each pin but `except` (the joint being dragged) held where it was
    /// pinned: its own chain of [`DEFAULT_CHAIN`] nodes turned to bring it
    /// back.
    fn hold_pins(&mut self, model: &SkeletonCache, limits: &[JointLimit], except: Option<usize>) {
        for (&joint, &at) in self.pins.iter().filter(|(joint, _)| Some(**joint) != except) {
            Arc::make_mut(&mut self.laid).reach_by(model, joint, DEFAULT_CHAIN, at, limits);
        }
    }

    /// The skeleton as it stands beneath the hand pose: at rest, or as the
    /// clip has it that the object was last given.
    fn beneath(&self) -> Option<SkeletonCache> {
        let skeleton = self.skeleton()?;
        Some(match self.fed.playing() {
            Some(play) => {
                let mut beneath = PosedSkeleton::default();
                pose_skeleton(skeleton, play, &mut beneath);
                skeleton.over(&beneath)
            }
            None => skeleton.clone(),
        })
    }

    pub(in crate::app::model_preview) fn sync_drawn(&mut self, states: &ObjectStates, object: ObjectIndex) {
        let Some(skeleton) = &self.skeleton else { return };
        let skinning = states.row(object).pose.as_ref();
        if self.drawn.as_ref().is_some_and(|drawn| match (&drawn.skinning, skinning) {
            (Some(before), Some(now)) => Arc::ptr_eq(before, now),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        }) {
            return;
        }
        let columns = |&[x, y, z]: &[[f32; 4]; 3]| {
            [x[0], y[0], z[0], x[1], y[1], z[1], x[2], y[2], z[2], x[3], y[3], z[3]]
        };
        let worlds = skeleton.nodes.iter().enumerate().map(|(node, bind)| {
            let rest = affine_inverse(&columns(&bind.inverse_bind));
            let rows = skinning.and_then(|rows| rows.get(node * 3..node * 3 + 3)).and_then(|rows| rows.try_into().ok());
            rows.map_or(rest, |rows| compose(&columns(rows), &rest))
        }).collect();
        self.drawn = Some(DrawnPose {
            skinning: skinning.cloned(),
            pose: Arc::new(PosedSkeleton { worlds, ..Default::default() }),
        });
    }

    /// Where the drawn joints stand, in model space.
    pub(in crate::app) fn posed(&self) -> Arc<PosedSkeleton> {
        if let Some(drawn) = &self.drawn {
            return Arc::clone(&drawn.pose);
        }
        #[cfg(test)]
        if let Some(model) = self.beneath() {
            return Arc::new(self.posed_over(&model));
        }
        Arc::default()
    }

    fn posed_over(&self, beneath: &SkeletonCache) -> PosedSkeleton {
        let mut posed = PosedSkeleton::default();
        pose_at_rest(beneath, Some(&self.laid), &mut posed);
        posed
    }

    /// The axes of the active joint's gizmo, its joints standing as in
    /// `posed`: the model's, or, with Local on, the joint's own. A move
    /// under way keeps to those it began with.
    pub(in crate::app) fn gizmo_axes(&self, posed: &PosedSkeleton) -> Axes {
        match &self.dragging {
            Some(PoseDrag { by: PoseGrab::Handle(Handle::Center | Handle::Axis(_) | Handle::Plane(_), _), axes, .. }) => *axes,
            Some(_) | None => self
                .selected
                .filter(|_| self.local)
                .and_then(|joint| posed.worlds.get(joint))
                .map_or(GLOBAL_AXES, axes_of),
        }
    }
}

/// The selected joints a move of `active` takes along by the same amount:
/// each not `active`, not above or below it, and not below another of
/// them, which rides along with that one. Moving a joint and one below it
/// both would set their chains fighting over the same bones.
fn moved_with(model: &SkeletonCache, joints: &[usize], active: usize) -> Vec<usize> {
    joints
        .iter()
        .copied()
        .filter(|&joint| joint != active && !model.descends(joint, active) && !model.descends(active, joint))
        .filter(|&joint| !joints.iter().any(|&other| other != joint && model.descends(joint, other)))
        .collect()
}

/// A parent counts only if it comes before its child, as the games store
/// skeletons. A malformed list ends rather than running in a circle.
pub(super) fn earlier_parent(node: &RenderModelPreviewNode, joint: usize) -> Option<usize> {
    usize::try_from(node.parent).ok().filter(|&parent| parent < joint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::animations::animation_pose_solver::{LimitKind, read_joint_limits};
    use blam_sim::animations::skeleton_pose::SCALE_RANGE;
    use blam_sim::models::render_models::skeleton_nodes;
    use blam_sim::tag_files::test_kits;
    use blam_tags::game::GameId;
    use blam_tags::math::RealQuaternion;
    use blam_tags::math::RealVector3d;
    use blam_tags::math::real_math::distance;
    use blam_tags::render_model::RenderModel;

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        distance(a, b) < 1e-3
    }

    /// Nodes by their parents and their offsets from them, none turned.
    fn nodes(bones: &[(i16, [f32; 3])]) -> Arc<[RenderModelPreviewNode]> {
        bones
            .iter()
            .enumerate()
            .map(|(index, &(parent, bind_translation))| RenderModelPreviewNode {
                name: format!("node {index}"),
                parent,
                bind_translation,
                bind_rotation: [0.0, 0.0, 0.0, 1.0],
                ..Default::default()
            })
            .collect()
    }

    /// Unposed, of a skeleton of `bones`.
    fn edit(bones: &[(i16, [f32; 3])]) -> PoseEdit {
        let mut edit = PoseEdit::default();
        edit.follow(&nodes(bones));
        edit
    }

    /// A straight chain of `count` nodes a unit apart along x.
    fn line(count: usize) -> Vec<(i16, [f32; 3])> {
        (0..count).map(|index| (index as i16 - 1, [if index == 0 { 0.0 } else { 1.0 }, 0.0, 0.0])).collect()
    }

    fn at(edit: &PoseEdit, joint: usize) -> [f32; 3] {
        place_of(&edit.posed(), joint).unwrap_or_else(|| panic!("no joint {joint}"))
    }

    fn chain_above(nodes: &[RenderModelPreviewNode], joint: usize, links: usize) -> Vec<usize> {
        let parent = |joint| earlier_parent(nodes.get(joint)?, joint);
        std::iter::successors(parent(joint), |&joint| parent(joint)).take(links).collect()
    }

    #[test]
    fn a_chain_stops_at_a_parent_that_does_not_come_before_its_child() {
        // Node 2 names node 3 as its parent, and node 3 names node 2.
        let nodes = nodes(&[(-1, [0.0; 3]), (0, [0.0; 3]), (3, [0.0; 3]), (2, [0.0; 3])]);
        assert_eq!(chain_above(&nodes, 2, 8), Vec::<usize>::new());
        assert_eq!(chain_above(&nodes, 3, 8), [2]);
        assert_eq!(chain_above(&nodes, 1, 8), [0]);
        assert_eq!(chain_above(&nodes, 1, 0), Vec::<usize>::new());
        assert_eq!(chain_above(&nodes, 9, 8), Vec::<usize>::new());
    }

    /// The chain steps a node at a time, never below 1 nor past the most
    /// the skeleton has.
    #[test]
    fn the_chain_steps_between_one_and_the_most() {
        let mut edit = PoseEdit::default();
        assert_eq!(edit.chain, DEFAULT_CHAIN);
        edit.step_chain(true, 3);
        edit.step_chain(true, 3);
        assert_eq!(edit.chain, 3);
        for _ in 0..5 {
            edit.step_chain(false, 3);
        }
        assert_eq!(edit.chain, 1);
    }

    /// Shift+click adds a joint and makes it active, and again takes it
    /// out, the active falling to another; Shift+double-click takes a
    /// joint and all below it; a plain click selects one alone.
    #[test]
    fn the_selection_adds_takes_out_and_takes_all_below() {
        let mut edit = edit(&line(3));
        edit.select_only(Some(0));
        edit.toggle_selected(2);
        assert_eq!((edit.selected, edit.joints()), (Some(2), vec![0, 2]));
        edit.toggle_selected(2);
        assert_eq!((edit.selected, edit.joints()), (Some(0), vec![0]));
        edit.select_only(None);
        edit.select_below(1);
        assert_eq!((edit.selected, edit.joints()), (Some(1), vec![1, 2]));
        // A joint of the selection taken itself takes the rest along.
        edit.press(2, PoseGrab::Joint);
        assert_eq!((edit.selected, edit.joints()), (Some(2), vec![1, 2]));
        edit.press(0, PoseGrab::Joint);
        assert_eq!((edit.selected, edit.joints()), (Some(0), vec![0]));
        edit.press(9, PoseGrab::Joint);
        assert_eq!(edit.selected, Some(0), "there is no such joint");
    }

    /// A move of one joint takes along the others selected, but none above
    /// or below it, and of two on one limb only the upper.
    #[test]
    fn a_move_takes_along_the_others_but_none_on_its_own_limb() {
        // 0 the root; 1 → 2 one limb, 3 → 4 another.
        let bones = [-1, 0, 1, 0, 3].map(|parent| (parent, [0.0; 3]));
        let model = SkeletonCache::of(&nodes(&bones));
        assert_eq!(moved_with(&model, &[2, 4], 2), vec![4]);
        assert_eq!(moved_with(&model, &[1, 2, 4], 2), vec![4], "not the joint above it");
        assert_eq!(moved_with(&model, &[2, 3, 4], 2), vec![3], "the upper of the other limb's two");
    }

    /// The other selected joint goes as far as the one that is dragged, and a
    /// pin on either is where it was taken to.
    #[test]
    fn a_dragged_joint_takes_the_selection_with_it() {
        let bones = [
            (-1, [0.0; 3]),
            (0, [0.0, 1.0, 1.0]),
            (1, [0.5, 0.0, -0.5]),
            (2, [-0.5, 0.0, -0.5]),
            (0, [0.0, -1.0, 1.0]),
            (4, [0.5, 0.0, -0.5]),
            (5, [-0.5, 0.0, -0.5]),
        ];
        let mut edit = edit(&bones);
        let (one, other) = (3, 6);
        let (from, other_from) = (at(&edit, one), at(&edit, other));
        edit.toggle_pin(other, other_from);
        edit.select_only(Some(other));
        edit.toggle_selected(one);
        edit.press(one, PoseGrab::Joint);
        let by = [0.1, 0.0, 0.2];
        edit.drag(PoseMove::To(plus(from, by)), &[]);
        assert!(near(at(&edit, one), plus(from, by)), "{:?}", at(&edit, one));
        assert!(near(at(&edit, other), plus(other_from, by)), "{:?}", at(&edit, other));
        assert!(near(edit.pins[&other], plus(other_from, by)));
        assert!(near(at(&edit, 1), [0.0, 1.0, 1.0]), "what the chains hang on stays");
    }

    /// Several joints scaled together each keep their own scale from the
    /// press: one held at the most comes back as it was once the drag
    /// returns, not the active joint's ratio applied to where it got stuck.
    #[test]
    fn joints_scaled_together_each_scale_from_the_press() {
        let mut edit = edit(&line(3));
        edit.set_scale(2, 10.0);
        edit.select_only(Some(1));
        edit.toggle_selected(2);
        edit.press(2, PoseGrab::Joint);
        let scale = |factor| PoseMove::Handle(HandleMove::Scale(factor));
        edit.drag(scale(3.0), &[]);
        assert_eq!(edit.scale_of(1), 3.0);
        assert_eq!(edit.scale_of(2), SCALE_RANGE[1], "held at the most");
        edit.drag(scale(1.0), &[]);
        assert_eq!((edit.scale_of(0), edit.scale_of(1)), (1.0, 1.0));
        assert_eq!(edit.scale_of(2), 10.0, "back as it was at the press");
        edit.reset();
        assert!(!edit.is_posed() && edit.dragging.is_none());
    }

    /// A ring asks for the whole turn since the press: the joint is turned by
    /// what is new of it, about the model's axis or each about its own.
    #[test]
    fn a_ring_turns_by_what_is_new() {
        let up = |angle| PoseMove::Handle(HandleMove::Rotate { axis: GLOBAL_AXES[2], angle });
        let mut edit = edit(&line(3));
        edit.select_only(Some(1));
        edit.press(1, PoseGrab::Joint);
        for angle in [0.5, 1.0, std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2] {
            edit.drag(up(angle), &[]);
        }
        assert!(near(at(&edit, 1), [1.0, 0.0, 0.0]) && near(at(&edit, 2), [1.0, 1.0, 0.0]), "{:?}", at(&edit, 2));
        // Lying over, its own forward is the model's left.
        let posed = edit.posed();
        assert_eq!(edit.gizmo_axes(&posed), GLOBAL_AXES);
        edit.local = true;
        let own = edit.gizmo_axes(&posed);
        assert!(near(own[0], [0.0, 1.0, 0.0]) && near(own[1], [-1.0, 0.0, 0.0]) && near(own[2], [0.0, 0.0, 1.0]), "{own:?}");
        let model = SkeletonCache::of(&nodes(&line(3)));
        edit.turn(&model, &[], GLOBAL_AXES[0], Some(1), std::f32::consts::FRAC_PI_2);
        assert!(near(at(&edit, 2), [1.0, 0.0, -1.0]), "about its own left: {:?}", at(&edit, 2));
    }

    /// A pinned joint stays where it was pinned when the root moves.
    #[test]
    fn a_pin_holds_when_the_root_moves() {
        // Bent, so the chain can take up a move toward the pin.
        let mut edit = edit(&[(-1, [0.0, 0.0, 2.0]), (0, [0.0, 0.5, -1.0]), (1, [0.0, -0.5, -1.0]), (2, [0.3, 0.0, 0.0])]);
        edit.toggle_pin(2, [0.0; 3]);
        edit.press(0, PoseGrab::Joint);
        for lowered in [1.9, 1.7] {
            edit.drag(PoseMove::To([0.0, 0.0, lowered]), &[]);
            assert!(near(at(&edit, 0), [0.0, 0.0, lowered]), "the root moved");
            assert!(distance(at(&edit, 2), [0.0; 3]) < 5e-3, "{:?}", at(&edit, 2));
        }
        edit.toggle_pin(2, [0.0; 3]);
        assert!(edit.pins.is_empty(), "a second toggle unpins");
    }

    /// Another skeleton's nodes start unposed; a reload of the same one keeps
    /// its pose, its bones as they are now.
    #[test]
    fn a_pose_belongs_to_its_skeleton() {
        let mut edit = edit(&line(2));
        edit.on = true;
        edit.set_scale(1, 2.0);
        edit.follow(&nodes(&[(-1, [0.0; 3]), (0, [3.0, 0.0, 0.0])]));
        assert!(edit.is_posed(), "loaded again: kept");
        assert!(near(at(&edit, 1), [3.0, 0.0, 0.0]));
        edit.follow(&nodes(&[(-1, [0.0; 3]), (-1, [3.0, 0.0, 0.0])]));
        assert!(!edit.is_posed() && edit.on, "the parents are part of it");
        edit.set_scale(1, 2.0);
        edit.follow(&nodes(&line(3)));
        assert!(!edit.is_posed(), "another skeleton starts unposed");
    }

    /// Each game's stock character: its physics model and render model.
    const STOCK_CHARACTERS: [(GameId, &str); 5] = [
        (GameId::Halo2, "objects\\characters\\masterchief\\masterchief"),
        (GameId::Halo3, "objects\\characters\\masterchief\\masterchief"),
        (GameId::Halo3Odst, "objects\\characters\\marine\\marine"),
        (GameId::HaloReach, "objects\\characters\\spartans\\spartans"),
        (GameId::Halo4, "objects\\characters\\storm_masterchief\\storm_masterchief"),
    ];

    /// A stock character's skeleton and its joint limits, read as its game
    /// reads them; `None` without the game's kit. With the kit set, a tag that
    /// will not load fails the test rather than skipping it.
    fn stock_rig(game: GameId, path: &str) -> Option<(SkeletonCache, Vec<JointLimit>)> {
        let tags = test_kits::kit(game)?.tags();
        let physics = tags.tag((b"phmo", path)).unwrap_or_else(|error| panic!("{game:?} {path}.physics_model: {error}"));
        let render = tags.tag((b"mode", path)).unwrap_or_else(|error| panic!("{game:?} {path}.render_model: {error}"));
        let render = RenderModel::from_tag(&render).unwrap_or_else(|error| panic!("{game:?} {path}.render_model: {error}"));
        let model = SkeletonCache::of(&skeleton_nodes(&render.nodes));
        let limits = model.bind_limits(&read_joint_limits(&physics, Some(game)));
        Some((model, limits))
    }

    /// `pose` laid over the skeleton at rest.
    fn standing(model: &SkeletonCache, pose: &LocalPose) -> PosedSkeleton {
        let mut posed = PosedSkeleton::default();
        pose_at_rest(model, Some(pose), &mut posed);
        posed
    }

    /// How a node is turned in the model.
    fn turn_of(world: &[f32; 12]) -> RealQuaternion {
        let [forward, left, up] = axes_of(world).map(|[i, j, k]| RealVector3d { i, j, k });
        RealQuaternion::from_basis_columns(forward, left, up).normalized()
    }

    /// The frames of a limit's two sides, B's in A's, with `pose` laid over
    /// the skeleton at rest.
    fn relative(model: &SkeletonCache, limit: &JointLimit, pose: &LocalPose) -> RealQuaternion {
        let posed = standing(model, pose);
        let frame = |name: &str, frame: RealQuaternion| {
            let node = model.find(name).unwrap_or_else(|| panic!("no {name}"));
            turn_of(&posed.worlds[node]) * frame
        };
        (frame(&limit.a, limit.frame_a).conjugate() * frame(&limit.b, limit.frame_b)).normalized()
    }

    /// `measure` of `node` turned about `axis` of the model: by the turn alone,
    /// and held to `limits`.
    fn measured(
        model: &SkeletonCache,
        limits: &[JointLimit],
        node: usize,
        (axis, angle): ([f32; 3], f32),
        measure: impl Fn(&LocalPose) -> f32,
    ) -> [f32; 2] {
        [&limits[..0], limits].map(|limits| {
            let mut pose = LocalPose::default();
            pose.rotate(node, standing(model, &pose).turn_about(model, node, axis, angle), limits);
            measure(&pose)
        })
    }

    /// The node below `node` that is furthest from it at rest.
    fn tip_of(model: &SkeletonCache, rest: &PosedSkeleton, node: usize) -> usize {
        let from = |other: usize| distance(place_of(rest, other).unwrap_or_default(), place_of(rest, node).unwrap_or_default());
        (0..model.len()).filter(|&other| model.descends(other, node)).max_by(|&a, &b| from(a).total_cmp(&from(b))).unwrap_or(node)
    }

    /// The two nodes of a limit, the one that hangs below the other first:
    /// Halo 4 and Halo 2's ragdolls name the child first, the others the
    /// parent.
    fn sides(model: &SkeletonCache, limit: &JointLimit) -> Option<(usize, usize)> {
        let (a, b) = (model.find(&limit.a)?, model.find(&limit.b)?);
        Some(if model.descends(a, b) { (a, b) } else { (b, a) })
    }

    /// With the kits set: every stock character's elbows and knees, read as
    /// its game reads them, bend the way they bend (an elbow bringing the
    /// hand forward, a knee taking the foot back) as far as 50° unhindered,
    /// and bent 40° the other way are held back. Reach and Halo 4 hand Havok
    /// their tags' ranges as they are, Halo 3 its negated; read Halo 3's way,
    /// Reach's and Halo 4's joints bent backward.
    #[test]
    fn every_games_elbows_and_knees_bend_the_way_they_bend() {
        for (game, path) in STOCK_CHARACTERS {
            let Some((model, limits)) = stock_rig(game, path) else { continue };
            let rest = standing(&model, &LocalPose::default());
            // Counted per game: one game's two elbows and two knees must not
            // stand in for another whose limits resolve none.
            let mut tried = 0;
            for limit in &limits {
                let LimitKind::Hinge { .. } = limit.kind else { continue };
                let Some((moving, still)) = sides(&model, limit) else { continue };
                let name = if model.find(&limit.a) == Some(moving) { &limit.a } else { &limit.b }.to_ascii_lowercase();
                let forward = if name.contains("forearm") {
                    1.0
                } else if name.contains("calf") {
                    -1.0
                } else {
                    continue;
                };
                let tip = tip_of(&model, &rest, moving);
                // The hinge's axis, up in the still side's frame.
                let frame = if model.find(&limit.a) == Some(still) { limit.frame_a } else { limit.frame_b };
                let up = RealVector3d { i: 0.0, j: 0.0, k: 1.0 };
                let axis = (turn_of(&rest.worlds[still]) * frame * up).to_array();
                // Which way round about the axis bends it as it bends.
                let mut probe = LocalPose::default();
                probe.rotate(moving, rest.turn_about(&model, moving, axis, 0.1), &[]);
                let ahead = |posed: &PosedSkeleton| posed.worlds[tip][9];
                let natural = (ahead(&standing(&model, &probe)) - ahead(&rest)).signum() * forward;
                // The turn of B's left from A's.
                let bend = |pose: &LocalPose| {
                    let left = relative(&model, limit, pose) * RealVector3d { i: 0.0, j: 1.0, k: 0.0 };
                    left.i.atan2(left.j).to_degrees()
                };
                let [free, held] = measured(&model, &limits, moving, (axis, natural * 50_f32.to_radians()), bend);
                assert!((held - free).abs() < 1.0, "{game:?} {name}: bent 50° the way it bends, held from {free:.1}° to {held:.1}°");
                let [free, held] = measured(&model, &limits, moving, (axis, -natural * 40_f32.to_radians()), bend);
                assert!((held - free).abs() > 10.0, "{game:?} {name}: bent 40° backward, left at {held:.1}°");
                tried += 1;
            }
            assert!(tried >= 4, "{game:?}: the elbows and knees were found: {tried}");
        }
    }

    /// With the kits set: Halo 3's, ODST's, Reach's and Halo 4's stock
    /// characters' legs splay outward 17° unhindered, and swung 17° inward
    /// across the other leg are held back; the pelvis stays put either way,
    /// though Halo 4 names the thigh first.
    #[test]
    fn every_games_legs_splay_outward_not_across() {
        for (game, path) in STOCK_CHARACTERS.into_iter().filter(|(game, _)| *game != GameId::Halo2) {
            let Some((model, limits)) = stock_rig(game, path) else { continue };
            let rest = standing(&model, &LocalPose::default());
            let mut hips = 0;
            for limit in &limits {
                let LimitKind::Ragdoll { .. } = limit.kind else { continue };
                let Some((moving, still)) = sides(&model, limit) else { continue };
                let name = if model.find(&limit.a) == Some(moving) { &limit.a } else { &limit.b }.to_ascii_lowercase();
                if !name.contains("thigh") {
                    continue;
                }
                // About forward a leg that hangs down swings to the left:
                // outward for the left leg, for the right one the other way.
                let outward = if name.contains("l_") { 0.3 } else { -0.3 };
                // How far B's forward is off the plane square to A's left.
                let plane = |pose: &LocalPose| {
                    let ahead = relative(&model, limit, pose) * RealVector3d { i: 1.0, j: 0.0, k: 0.0 };
                    ahead.j.clamp(-1.0, 1.0).asin().to_degrees()
                };
                let [free, held] = measured(&model, &limits, moving, (GLOBAL_AXES[0], outward), plane);
                assert!((held - free).abs() < 1.0, "{game:?} {name}: splayed outward, held from {free:.1}° to {held:.1}°");
                let [free, held] = measured(&model, &limits, moving, (GLOBAL_AXES[0], -outward), plane);
                assert!((held - free).abs() > 5.0, "{game:?} {name}: swung across, left at {held:.1}°");
                let mut pose = LocalPose::default();
                pose.rotate(moving, rest.turn_about(&model, moving, GLOBAL_AXES[0], -outward), &limits);
                assert_eq!(rest.worlds[still], standing(&model, &pose).worlds[still], "{game:?} {name}: the pelvis stays");
                hips += 1;
            }
            assert_eq!(hips, 2, "{game:?}: both hips");
        }
    }

    /// With `BLAM_TEST_H3EK`: the Chief, his feet pinned, lowered by his
    /// pelvis: his feet stay put, his knees bend.
    #[test]
    fn the_chief_crouches_on_pinned_feet() {
        let Some(kit) = test_kits::kit(GameId::Halo3) else {
            return;
        };
        let (tags, path) = (kit.tags(), "objects\\characters\\masterchief\\masterchief");
        let render = tags.tag((b"mode", path)).unwrap_or_else(|error| panic!("{path}: {error}"));
        let render = RenderModel::from_tag(&render).unwrap_or_else(|error| panic!("{path}: {error}"));
        let physics = tags.tag((b"phmo", path)).unwrap_or_else(|error| panic!("{path}: {error}"));
        let limits = read_joint_limits(&physics, Some(GameId::Halo3));
        let mut edit = PoseEdit::default();
        edit.follow(&skeleton_nodes(&render.nodes).into());
        let find = |edit: &PoseEdit, name: &str| edit.skeleton().and_then(|model| model.find(name)).unwrap_or_else(|| panic!("no {name}"));
        let feet = ["l_foot", "r_foot"].map(|name| find(&edit, name));
        let stood = feet.map(|foot| at(&edit, foot));
        for (foot, at) in feet.into_iter().zip(stood) {
            edit.toggle_pin(foot, at);
        }
        let pelvis = find(&edit, "pelvis");
        let from = at(&edit, pelvis);
        edit.press(pelvis, PoseGrab::Joint);
        edit.drag(PoseMove::To([from[0], from[1], from[2] - 0.05]), &limits);
        assert!(at(&edit, pelvis)[2] < from[2] - 0.04);
        for (foot, from) in feet.into_iter().zip(stood) {
            assert!(distance(at(&edit, foot), from) < 2e-3, "node {foot} slid");
        }
        for knee in ["l_calf", "r_calf"].map(|name| find(&edit, name)) {
            let turn = edit.laid.local.get(knee).map_or(RealQuaternion::IDENTITY, |laid| laid.rotation);
            assert!(turn.w.abs() < 0.999, "node {knee} bends: {turn:?}");
        }
    }
}
