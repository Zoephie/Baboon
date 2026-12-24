//! From what the user chose on an object's page to the object states
//! ([`feed`]), once an app frame and before anything is drawn from them.
//!
//! The page holds choices ([`ModelPreviewState`]); the states work out what is
//! drawn, picked and heard ([`ObjectStates`]). This is the only place that
//! writes the first into the second. It gives what changed and nothing else
//! ([`Fed`]): whatever is given marks the object's row changed, and a page on
//! which nothing moves has to come to rest.
//!
//! What the user lets run over time runs here as well, by the world's clock:
//! the play head of a clip, and the engine of a jeep.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Weak};

use blam_sim::animations::animation_pose::{PosedSkeleton, SkeletonCache, pose_at_rest, pose_skeleton};
use blam_sim::animations::clip_poses::{ClipPlay, ClipPose, PlaybackClock};
use blam_sim::animations::skeleton_pose::LocalPose;
use blam_sim::game::game_time::AUTHORED_TICK_RATE;
use blam_sim::game::world_clock::Discontinuity;
use blam_sim::models::models::{LoadedObject, LoadedRenderModel};
use blam_sim::models::render_model_markers::{ModelRegionSelection, RenderModelPreviewNode, RenderModelPreviewRegion};
use blam_sim::models::render_models::SKINNING_NODE_LIMIT;
use blam_sim::objects::object_definitions::ObjectRole;
use blam_sim::objects::object_functions::{FunctionInputs, ShieldPlay};
use blam_sim::objects::object_placement::{LevelObjects, ObjectIndex, ObjectOrigin};
use blam_sim::objects::object_states::{ObjectAnimation, ObjectStateEdit, ObjectStates};
use blam_sim::units::vehicle_type_human_jeep::JeepExports;

use crate::app::audio::scene::{ClipMotion, HeardClip};
use crate::app::model_preview::next::host::clock::WorldMoments;
use crate::app::model_preview::panel::vehicle::jeep_engine;
use crate::app::model_preview::state::{ModelPreviewState, ObjectInputsOfLoad, PreviewAnimationPlayback};

/// The opened object, the first of its load.
const ROOT: ObjectIndex = ObjectIndex(0);

/// Clips are authored at this many frames a second, in every game.
const RATE: f64 = AUTHORED_TICK_RATE as f64;

/// In frames: a time made from a whole frame can come back a hair short of it.
const SLACK: f64 = 1e-6;

/// Give `states` what the page's choices changed since the last app frame, and
/// move its clip and its engine on by `moments`. Called once an app frame,
/// before `ViewHost::show`.
pub(in crate::app) fn feed(states: &mut ObjectStates, state: &mut ModelPreviewState, moments: &WorldMoments) {
    if ROOT.at() >= states.len() {
        return;
    }
    let mut fed = std::mem::take(&mut state.pose.fed);
    fed.begin(states, moments);
    match posed_nodes(states, fed.mesh.as_ref()) {
        Some(nodes) => state.pose.follow(nodes),
        None if state.pose.skeleton().is_some_and(|skeleton| !skeleton.is_empty()) => state.pose.follow(&Arc::default()),
        None => {}
    }
    fed.give_selection(states, state);
    let jeep = fed.run_jeep(state, moments);
    fed.give_inputs(states, &state.inputs.functions, jeep);
    fed.give_shields(states, &mut state.inputs.shields);
    fed.give_weapons(states, &state.inputs);
    fed.move_clip(state, moments);
    fed.give_animation(states, state);
    if state.pose.on {
        state.pose.sync_drawn(states, ROOT);
    }
    state.pose.fed = fed;
}

/// Note the mesh the opened object draws when no tag holds its render model,
/// for the next [`feed`], which has the object states alone. Called as the page
/// is drawn.
pub(in crate::app::model_preview) fn note_mesh(state: &mut ModelPreviewState) {
    let object = state.loaded_object();
    let loaded = object.map_or_else(Weak::new, Arc::downgrade);
    let mesh = object
        .filter(|object| object.objects.model_of(ROOT).is_none())
        .and_then(|object| object.mesh.clone());
    state.pose.fed.loaded = loaded;
    state.pose.fed.take_mesh(mesh.as_ref());
}

/// What the object states were last given of a page's choices.
#[derive(Default)]
pub(in crate::app::model_preview) struct Fed {
    /// The name of the clip being played, which its cues are listed by.
    pub(in crate::app::model_preview) clip_name: String,
    starts_clip: bool,
    mesh: Option<OwnMesh>,
    loaded: Weak<LoadedObject>,
    /// The objects that were given all the rest. Others have none of it yet.
    objects: Weak<LevelObjects>,
    /// The variant and the regions; `None`: not given yet.
    selection: Option<(Option<usize>, HashMap<String, ModelRegionSelection>)>,
    inputs: ObjectInputsOfLoad,
    jeep: Option<JeepExports>,
    /// The nodes a variant holds still, worked out once for each variant.
    muted: Option<(Option<usize>, Arc<[bool]>)>,
    stands: Stands,
}

/// What stands for the render model of an object whose model is no tag
/// (Campaign Evolved's Unreal meshes) and of a mesh opened alone.
struct OwnMesh {
    /// Which mesh this is of. The page's data keeps it.
    of: Weak<LoadedRenderModel>,
    regions: Vec<RenderModelPreviewRegion>,
    nodes: Arc<[RenderModelPreviewNode]>,
}

/// How the opened object was last told to stand.
#[derive(Default)]
enum Stands {
    /// Not told, or somebody else has told it something since.
    #[default]
    Unknown,
    /// As the game places it.
    Placed,
    /// In its bind pose.
    AtRest,
    /// In its bind pose, with this hand pose over it.
    Posed(Arc<LocalPose>),
    /// As this clip has it at its time, with the hand pose over it. `play` is
    /// without: posing by hand starts from what is beneath.
    Plays { play: Box<ClipPlay>, laid: Option<Arc<LocalPose>> },
}

impl Fed {
    /// The clip the object was last given, at its time and without the hand
    /// pose; `None` while it stands still.
    pub(in crate::app::model_preview) fn playing(&self) -> Option<&ClipPlay> {
        match &self.stands {
            Stands::Plays { play, .. } => Some(play),
            Stands::Unknown | Stands::Placed | Stands::AtRest | Stands::Posed(_) => None,
        }
    }

    /// Another clip, or the same one with something else in the hands, is
    /// there to be played.
    pub(in crate::app::model_preview) fn clip_changed(&mut self, starts_clip: bool) {
        self.stands = Stands::Unknown;
        self.starts_clip = starts_clip;
    }

    fn take_mesh(&mut self, mesh: Option<&Arc<LoadedRenderModel>>) {
        let known = match (&self.mesh, mesh) {
            (Some(known), Some(mesh)) => std::ptr::eq(known.of.as_ptr(), Arc::as_ptr(mesh)),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        if known {
            return;
        }
        self.mesh = mesh.map(|mesh| OwnMesh {
            of: Arc::downgrade(mesh),
            regions: mesh.regions.clone(),
            nodes: Arc::from(mesh.nodes.as_slice()),
        });
        self.selection = None;
        self.muted = None;
        self.stands = Stands::Unknown;
    }

    /// Objects of another load, or a world that begins anew, are at rest: they
    /// are given everything.
    fn begin(&mut self, states: &ObjectStates, moments: &WorldMoments) {
        let anew = moments
            .iter()
            .any(|moment| matches!(moment.step.discontinuity, Some(Discontinuity::Start | Discontinuity::Reload)));
        if anew || !std::ptr::eq(self.objects.as_ptr(), Arc::as_ptr(states.objects())) {
            *self = Self {
                clip_name: std::mem::take(&mut self.clip_name),
                starts_clip: self.starts_clip,
                mesh: self.mesh.take(),
                loaded: std::mem::take(&mut self.loaded),
                objects: Arc::downgrade(states.objects()),
                ..Self::default()
            };
        }
    }

    /// The variant, and over it each region as it is picked.
    fn give_selection(&mut self, states: &mut ObjectStates, state: &ModelPreviewState) {
        let (variant, picked) = (state.selected_variant, &state.region_selections);
        if self.selection.as_ref().is_some_and(|(given, regions)| *given == variant && regions == picked) {
            return;
        }
        let definition = states.objects().definition_of(ROOT).cloned();
        let name = variant.and_then(|index| Some(definition.as_ref()?.variants.get(index)?.name.as_str()));
        let mut regions: Vec<(Arc<str>, Option<Arc<str>>)> = picked
            .iter()
            .map(|(region, pick)| (Arc::from(region.as_str()), pick.enabled.then(|| Arc::from(pick.permutation.as_str()))))
            .collect();
        regions.sort_by(|a, b| a.0.cmp(&b.0));
        states.set_variant(ROOT, name, &regions);
        // What is in the hands and what the variant attaches, by the picks
        // kept under their names. One nothing was picked of stays as it was
        // made.
        let before = self.selection.as_ref().map(|(_, before)| before);
        for picked_object in picked_objects(states.objects()) {
            let now = picks_of(&picked_object.name, picked);
            if now != before.map(|before| picks_of(&picked_object.name, before)).unwrap_or_default() {
                states.set_variant(picked_object.index, None, &now);
            }
        }
        // Each sheet the page lists, shown unless its row is off.
        for sheet in picked_sheets(states.objects()) {
            let shown = picked.get(&sheet.key).is_none_or(|pick| pick.enabled);
            states.set_sheet_shown(sheet.object, sheet.sheet, shown);
        }
        // Without a render model the states do not know its regions.
        if let Some(mesh) = &self.mesh {
            let permutations = mesh.regions.iter().map(|region| picked_permutation(region, picked)).collect();
            states.apply(ROOT, ObjectStateEdit { permutations: Some(permutations), ..Default::default() });
        }
        self.selection = Some((variant, picked.clone()));
    }

    /// The function inputs set by hand, over what the engine of a jeep exports.
    fn give_inputs(&mut self, states: &mut ObjectStates, now: &BTreeMap<ObjectIndex, FunctionInputs>, jeep: Option<JeepExports>) {
        let given = &mut self.inputs.functions;
        let count = states.len();
        let mut freed = false;
        for (&object, inputs) in given.iter().filter(|(object, _)| object.at() < count) {
            let kept = now.get(&object);
            for (name, _) in inputs.iter() {
                if kept.and_then(|kept| kept.get(name)).is_none() {
                    states.set_input(object, name, None);
                    freed |= object == ROOT;
                }
            }
        }
        // The engine's numbers replace what is set by hand under the same
        // names, and one that is let go of is the engine's again.
        let engine_again = self.jeep != jeep || (freed && jeep.is_some());
        if engine_again {
            states.set_jeep(ROOT, jeep);
            self.jeep = jeep;
        }
        for (&object, inputs) in now.iter().filter(|(object, _)| object.at() < count) {
            let known = given.get(&object).filter(|_| !(engine_again && object == ROOT));
            for (name, value) in inputs.iter() {
                if known.and_then(|known| known.get(name)) != Some(value) {
                    states.set_input(object, name, Some(value));
                }
            }
        }
        if given != now {
            given.clone_from(now);
        }
    }

    /// The plays of shield effects. One that has settled is let go: nothing of
    /// it shows any more, and kept it would hold the page awake.
    fn give_shields(&mut self, states: &mut ObjectStates, now: &mut BTreeMap<ObjectIndex, ShieldPlay>) {
        let given = &mut self.inputs.shields;
        let count = states.len();
        now.retain(|object, play| {
            if object.at() >= count {
                return false;
            }
            let has_run = given.get(object) == Some(&*play) && states.time() > play.at;
            !has_run || (states.row(*object).shield_play == Some(*play)
                && !states.shield_state(*object).is_some_and(|shield| shield.is_over()))
        });
        for object in given.keys().filter(|object| object.at() < count && !now.contains_key(*object)) {
            let row = states.row(*object);
            if row.shield_play.is_some() {
                // Taken back while it ran: the shield is whole again.
                let body = row.body;
                states.set_vitality(*object, body, 1.0);
            }
        }
        for (&object, &play) in now.iter().filter(|(object, _)| object.at() < count) {
            if given.get(&object) != Some(&play) {
                states.play_shield(object, play);
            }
        }
        if given != now {
            given.clone_from(now);
        }
    }

    /// The weapons kept firing, and the equipment kept in use.
    fn give_weapons(&mut self, states: &mut ObjectStates, now: &ObjectInputsOfLoad) {
        let count = states.len();
        let given = &mut self.inputs;
        if given.firing != now.firing {
            // A weapon stops as a whole, so its other triggers start again.
            let stopped: BTreeSet<ObjectIndex> =
                given.firing.keys().filter(|trigger| !now.firing.contains_key(*trigger)).map(|(weapon, _)| *weapon).collect();
            for &weapon in stopped.iter().filter(|weapon| weapon.at() < count) {
                states.stop_fire(weapon);
            }
            for (&(weapon, trigger), &rate) in now.firing.iter().filter(|((weapon, _), _)| weapon.at() < count) {
                if stopped.contains(&weapon) || given.firing.get(&(weapon, trigger)) != Some(&rate) {
                    states.fire(weapon, trigger, rate);
                }
            }
            given.firing.clone_from(&now.firing);
        }
        if given.equipment != now.equipment {
            for &equipment in given.equipment.symmetric_difference(&now.equipment).filter(|equipment| equipment.at() < count) {
                states.use_equipment(equipment, now.equipment.contains(&equipment));
            }
            given.equipment.clone_from(&now.equipment);
        }
    }

    /// Move the clip that plays on, and leave what it passed over for the
    /// sound.
    fn move_clip(&mut self, state: &mut ModelPreviewState, moments: &WorldMoments) {
        // The object plays another clip for the Sound card: this one waits.
        if state.sound.auditioned(ROOT).is_some() {
            return;
        }
        let Some(span) = state.animation.clip.as_ref().map(|clip| ClipSpan::of(&clip.clip)) else {
            return;
        };
        // The first picture of a newly picked clip stands at frame zero.
        if std::mem::take(&mut self.starts_clip) {
            return;
        }
        let seconds = moments.iter().map(|moment| f64::from(moment.dt)).sum();
        if let Some(travel) = advance_play_head(&mut state.animation, span, seconds)
            && !self.clip_name.is_empty()
        {
            state.page.clip = ClipMotion::Played(span.heard(&self.clip_name, state.animation.looped, travel));
        }
    }

    /// How the opened object stands: in its clip, or still, with the hand pose
    /// over it.
    fn give_animation(&mut self, states: &mut ObjectStates, state: &ModelPreviewState) {
        // The Sound card's clip has the object. After it, it is told again.
        if state.sound.auditioned(ROOT).is_some() {
            self.stands = Stands::Unknown;
            return;
        }
        let playback = &state.animation;
        let laid = state.pose.is_posed().then_some(&state.pose.laid);
        let skeleton = state.pose.skeleton().filter(|skeleton| !skeleton.is_empty());
        let clip = playback.clip.as_ref().filter(|clip| !playback.stopped && clip.clip.frames > 0);
        match (clip, skeleton) {
            (Some(clip), Some(skeleton)) => {
                let muted = self.muted(states, state.selected_variant, skeleton);
                self.play(states, playback, clip, muted, skeleton, laid);
            }
            (None, Some(skeleton)) => self.stand(states, state, laid.map(|laid| (skeleton, laid))),
            (Some(_) | None, None) => self.stand(states, state, None),
        }
    }

    fn play(
        &mut self,
        states: &mut ObjectStates,
        playback: &PreviewAnimationPlayback,
        clip: &ClipPlay,
        muted: Arc<[bool]>,
        skeleton: &SkeletonCache,
        laid: Option<&Arc<LocalPose>>,
    ) {
        let time = ClipSpan::of(&clip.clip).position(playback) / RATE;
        let clock = if playback.looped { PlaybackClock::Loop } else { PlaybackClock::Once };
        match &mut self.stands {
            Stands::Plays { play, laid: before } if Arc::ptr_eq(&play.clip, &clip.clip) => {
                if play.time == time && play.clock == clock && Arc::ptr_eq(&play.muted, &muted) && same_pose(before.as_ref(), laid) {
                    return;
                }
                (play.time, play.clock, play.muted) = (time, clock, muted);
                *before = laid.cloned();
            }
            stands => {
                let play = ClipPlay { time, clock, muted, hand_pose: None, ..clip.clone() };
                *stands = Stands::Plays { play: Box::new(play), laid: laid.cloned() };
            }
        }
        let Some(play) = self.playing() else { return };
        let play = ClipPlay { hand_pose: laid.cloned(), ..play.clone() };
        let animation = if states.objects().model_of(ROOT).is_some() {
            ObjectAnimation::Clip(play)
        } else {
            // The states have no skeleton to pose it on.
            let mut posed = PosedSkeleton::default();
            pose_skeleton(skeleton, &play, &mut posed);
            ObjectAnimation::Rows(posed.rows.into())
        };
        states.set_animation(ROOT, animation);
    }

    /// The object plays nothing: `posed` is the hand pose, if it has one.
    fn stand(&mut self, states: &mut ObjectStates, state: &ModelPreviewState, posed: Option<(&SkeletonCache, &Arc<LocalPose>)>) {
        if let Some((skeleton, laid)) = posed {
            if !matches!(&self.stands, Stands::Posed(before) if Arc::ptr_eq(before, laid)) {
                let mut posed = PosedSkeleton::default();
                pose_at_rest(skeleton, Some(laid), &mut posed);
                states.set_animation(ROOT, ObjectAnimation::Rows(posed.rows.into()));
                self.stands = Stands::Posed(Arc::clone(laid));
            }
        } else if !state.animation.stopped
            && states.objects().definition_of(ROOT).is_some_and(|definition| matches!(&definition.role, ObjectRole::Device(_)))
        {
            // The device's position, including motion requested by Sound,
            // drives its animation whenever there is no explicit clip.
            if !matches!(self.stands, Stands::Placed) {
                states.set_animation(ROOT, ObjectAnimation::AsPlaced);
                self.stands = Stands::Placed;
            }
        } else if !matches!(self.stands, Stands::AtRest) {
            states.set_animation(ROOT, ObjectAnimation::DefaultPose);
            self.stands = Stands::AtRest;
        }
    }

    fn muted(&mut self, states: &ObjectStates, variant: Option<usize>, skeleton: &SkeletonCache) -> Arc<[bool]> {
        if let Some((of, muted)) = &self.muted
            && *of == variant
        {
            return Arc::clone(muted);
        }
        let definition = states.objects().definition_of(ROOT);
        let names = variant.and_then(|index| Some(definition?.variants.get(index)?.muted_nodes.as_slice()));
        let muted = skeleton.muted(names.unwrap_or_default());
        self.muted = Some((variant, Arc::clone(&muted)));
        muted
    }

    /// Run the engine the Simulation card drives against the object on show,
    /// even when that object has been borrowed out of the page for drawing.
    fn run_jeep(&self, state: &mut ModelPreviewState, moments: &WorldMoments) -> Option<JeepExports> {
        let object = self.loaded.upgrade()?;
        let engine = jeep_engine(&object)?;
        let simulation = state.jeep.as_mut()?;
        simulation.advance(engine, moments);
        Some(simulation.exports(engine, moments.last()?.step.tick_rate))
    }
}

/// The nodes the opened object is posed by: its model's, or those of the mesh
/// it draws without one. `None`: it has none, or more than can be posed.
fn posed_nodes<'a>(states: &'a ObjectStates, mesh: Option<&'a OwnMesh>) -> Option<&'a Arc<[RenderModelPreviewNode]>> {
    let nodes = match states.objects().model_of(ROOT) {
        Some(model) => &model.nodes,
        None => &mesh?.nodes,
    };
    (1..=SKINNING_NODE_LIMIT).contains(&nodes.len()).then_some(nodes)
}

/// What a pick on the page is for, past the opened object's own regions.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app::model_preview) enum PickedKind {
    /// The weapon in a hand (`0` right, `1` left).
    Held(usize),
    /// A child that a model variant attaches (the Phantom's plasma cannons,
    /// the Warthog's turret).
    Attached,
}

/// An object made with the opened one whose regions the page picks.
pub(in crate::app::model_preview) struct PickedObject {
    pub(in crate::app::model_preview) index: ObjectIndex,
    pub(in crate::app::model_preview) kind: PickedKind,
    /// What its picks are kept under: `"{name}: {region}"`.
    pub(in crate::app::model_preview) name: String,
}

/// The weapons in the opened object's hands and every child a variant
/// attaches, in the order of their rows. Two children of one tag name (a tag
/// on two markers, or two tags in different folders) keep their picks apart:
/// the second is `"{name} 2"`.
pub(in crate::app::model_preview) fn picked_objects(objects: &LevelObjects) -> Vec<PickedObject> {
    let name_of = |index: ObjectIndex| objects.definition_of(index).map(|definition| crate::core::tag_path::name(&definition.tag.path).to_owned());
    let mut picked = Vec::new();
    for hand in 0..2 {
        let held = objects.iter().find(|(_, held)| {
            held.parent == Some(ROOT) && matches!(held.origin, ObjectOrigin::Held { hand: other } if usize::from(other) == hand)
        });
        if let Some((index, name)) = held.and_then(|(index, _)| Some((index, name_of(index)?))) {
            picked.push(PickedObject { index, kind: PickedKind::Held(hand), name });
        }
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (index, _) in objects.iter().filter(|(_, object)| matches!(object.origin, ObjectOrigin::VariantChild { .. })) {
        let Some(base) = name_of(index) else { continue };
        let count = seen.entry(base.to_ascii_lowercase()).or_insert(0);
        *count += 1;
        let name = if *count == 1 { base } else { format!("{base} {count}") };
        picked.push(PickedObject { index, kind: PickedKind::Attached, name });
    }
    picked
}

/// A cloth sheet that the page shows or hides: one the opened object or a
/// child its variant attaches wears. No game hides one (the object states'
/// `set_sheet_shown`).
pub(in crate::app::model_preview) struct PickedSheet {
    pub(in crate::app::model_preview) object: ObjectIndex,
    /// Its place in the object's definition's `cloths`.
    pub(in crate::app::model_preview) sheet: u16,
    /// What its pick is kept under: the cloth tag's path, which no region is
    /// named, under the child's name for a child's (`"{name}: {path}"`).
    pub(in crate::app::model_preview) key: String,
    /// What its row calls it: the game's name for the sheet, under the
    /// child's name for a child's.
    pub(in crate::app::model_preview) name: String,
}

/// The sheets of the opened object, then of each child a variant attaches, in
/// the order of their definitions' `cloths`.
pub(in crate::app::model_preview) fn picked_sheets(objects: &LevelObjects) -> Vec<PickedSheet> {
    let children = picked_objects(objects).into_iter().filter(|picked| picked.kind == PickedKind::Attached);
    let owners = std::iter::once((ROOT, String::new())).chain(children.map(|picked| (picked.index, format!("{}: ", picked.name))));
    let mut sheets = Vec::new();
    for (object, prefix) in owners {
        let Some(definition) = objects.definition_of(object) else { continue };
        for (sheet, cloth) in (0u16..).zip(&definition.cloths) {
            let path = &cloth.tag.path;
            sheets.push(PickedSheet {
                object,
                sheet,
                key: format!("{prefix}{path}"),
                name: format!("{prefix}{}", cloth.rules.sheet_name(path)),
            });
        }
    }
    sheets
}

/// The picks kept under `name`, by the object's own region names, sorted.
fn picks_of(name: &str, picked: &HashMap<String, ModelRegionSelection>) -> Vec<(Arc<str>, Option<Arc<str>>)> {
    let prefix = format!("{name}: ");
    let mut regions: Vec<(Arc<str>, Option<Arc<str>>)> = picked
        .iter()
        .filter_map(|(key, pick)| {
            let region = key.strip_prefix(&prefix)?;
            Some((Arc::from(region), pick.enabled.then(|| Arc::from(pick.permutation.as_str()))))
        })
        .collect();
    regions.sort_by(|a, b| a.0.cmp(&b.0));
    regions
}

/// The number of the permutation picked for `region`; `None`: it is hidden.
fn picked_permutation(region: &RenderModelPreviewRegion, picked: &HashMap<String, ModelRegionSelection>) -> Option<u16> {
    let pick = picked.get(&region.name).filter(|pick| pick.enabled)?;
    let index = region.permutations.iter().position(|permutation| *permutation == pick.permutation)?;
    u16::try_from(index).ok()
}

fn same_pose(a: Option<&Arc<LocalPose>>, b: Option<&Arc<LocalPose>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

/// The frames of a clip, for its play head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app::model_preview) struct ClipSpan {
    pub(in crate::app::model_preview) frames: u16,
    loop_frame: u16,
}

/// How far a play head went in one step, in frames. `to` is not wrapped: a
/// step over the end of a loop runs past it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Travel {
    from: f64,
    to: f64,
    /// A clip that does not loop came to its end in this step.
    ended: bool,
}

impl ClipSpan {
    pub(in crate::app::model_preview) fn of(clip: &ClipPose) -> Self {
        Self { frames: clip.frames, loop_frame: clip.loop_frame }
    }

    pub(in crate::app::model_preview) fn last_frame(self) -> f64 {
        f64::from(self.frames.saturating_sub(1))
    }

    /// Where the loop goes on: a frame of the clip.
    fn loops_to(self) -> f64 {
        f64::from(self.loop_frame.min(self.frames.saturating_sub(1)))
    }

    /// `position` frames into a looping clip. The game plays to the end, then
    /// goes on from the clip's loop frame, or from frame 0 where that is 0;
    /// nothing blends the last frame into it.
    fn wrapped(self, position: f64) -> f64 {
        let count = f64::from(self.frames);
        if self.frames == 0 || position < count {
            return position;
        }
        let start = self.loops_to();
        start + (position - start) % (count - start)
    }

    /// Where the play head stands, in frames: past the end of a clip that does
    /// not loop its last one, and on a whole frame while frames are not
    /// blended.
    pub(in crate::app::model_preview) fn position(self, playback: &PreviewAnimationPlayback) -> f64 {
        let position = (playback.time * RATE).max(0.0);
        let position = if playback.interpolate { position } else { (position + SLACK).floor() };
        if playback.looped && self.frames > 1 {
            self.wrapped(position)
        } else {
            position.min(self.last_frame())
        }
    }

    fn heard(self, name: &str, looped: bool, travel: Travel) -> HeardClip {
        self.passed(name, looped, [travel.from, travel.to], false, travel.ended)
    }

    /// The play head dragged by hand, from one frame to another.
    pub(in crate::app::model_preview) fn scrubbed(self, name: &str, looped: bool, from: f64, to: f64) -> HeardClip {
        self.passed(name, looped, [from.min(to), from.max(to)], to < from, false)
    }

    fn passed(self, name: &str, looped: bool, [from, to]: [f64; 2], reverse: bool, ended: bool) -> HeardClip {
        let frame_count = f32::from(self.frames);
        HeardClip {
            name: name.to_owned(),
            from: from as f32,
            to: to as f32,
            frame_count,
            // One that does not loop goes on from its end: nowhere.
            loop_frame: if looped { self.loops_to() as f32 } else { frame_count },
            reverse,
            ended,
        }
    }
}

/// Move a play head that runs on by `seconds` of the world, back to the loop
/// frame past the end or, without a loop, to a stop on the last frame. `None`:
/// it did not move.
///
/// The step that stops it reports how far its time ran, past the end too: the
/// moments of its cues are measured on it, those of the last frame among them,
/// and none lies beyond (`HeardClip::ended`).
fn advance_play_head(playback: &mut PreviewAnimationPlayback, span: ClipSpan, seconds: f64) -> Option<Travel> {
    if !playback.playing || span.frames == 0 || seconds <= 0.0 || !playback.speed.is_finite() || playback.speed <= 0.0 {
        return None;
    }
    let from = playback.time * RATE;
    let to = from + seconds * f64::from(playback.speed) * RATE;
    let ended = !playback.looped && to >= span.last_frame();
    playback.time = if playback.looped { span.wrapped(to) } else { to.min(span.last_frame()) } / RATE;
    playback.playing = !ended;
    Some(Travel { from, to, ended })
}

/// Seconds until the play head of a clip shown frame by frame is on the next
/// one: nothing of it changes before. `None`: it stands still.
pub(in crate::app::model_preview) fn until_next_frame(playback: &PreviewAnimationPlayback, span: ClipSpan) -> Option<f64> {
    let speed = f64::from(playback.speed.max(0.0));
    if !playback.playing || span.frames == 0 || !speed.is_finite() || speed == 0.0 {
        return None;
    }
    let position = playback.time.max(0.0) * RATE;
    Some(((position + SLACK).floor() + 1.0 - position) / RATE / speed)
}

#[cfg(test)]
mod tests {
    use blam_sim::objects::object_functions::FunctionName;
    use blam_tags::game::GameId;

    use super::*;
    use crate::app::model_preview::next::host::clock::PreviewClock;

    const TEN: ClipSpan = ClipSpan { frames: 10, loop_frame: 4 };

    fn at_frame(frame: f64) -> PreviewAnimationPlayback {
        PreviewAnimationPlayback { playing: true, time: frame / RATE, ..Default::default() }
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    /// Past the end a loop goes on from the clip's loop frame, not from 0, and
    /// what it passed over is told unwrapped: the cues after the loop frame are
    /// found on the next lap.
    #[test]
    fn a_loop_goes_on_from_its_loop_frame() {
        let mut playback = at_frame(9.0);
        let travel = advance_play_head(&mut playback, TEN, 2.0 / RATE).expect("it plays");
        assert!(near(travel.from, 9.0) && near(travel.to, 11.0) && !travel.ended, "{travel:?}");
        // 4 + (11 - 4) % 6.
        assert!(near(TEN.position(&playback), 5.0), "{}", TEN.position(&playback));
        assert!(playback.playing);
        // Any number of laps in one step.
        let mut playback = at_frame(9.0);
        advance_play_head(&mut playback, TEN, 14.0 / RATE);
        assert!(near(TEN.position(&playback), 5.0), "{}", TEN.position(&playback));
    }

    /// One that does not loop stops on its last frame, once, and that step
    /// says it ended and how far its time ran.
    #[test]
    fn a_clip_without_a_loop_stops_at_its_end() {
        let mut playback = PreviewAnimationPlayback { looped: false, ..at_frame(8.5) };
        let travel = advance_play_head(&mut playback, TEN, 3.0 / RATE).expect("it plays");
        assert!(near(travel.from, 8.5) && near(travel.to, 11.5) && travel.ended, "{travel:?}");
        assert!(!playback.playing);
        assert!(near(TEN.position(&playback), 9.0));
        assert_eq!(advance_play_head(&mut playback, TEN, 1.0 / RATE), None, "it stands");
        let heard = TEN.heard("once", false, travel);
        assert_eq!((heard.frame_count, heard.loop_frame, heard.ended), (10.0, 10.0, true));
    }

    /// The speed scales the world's time; a step without time moves nothing.
    #[test]
    fn the_play_head_runs_by_the_worlds_time() {
        let mut playback = PreviewAnimationPlayback { speed: 0.5, ..at_frame(0.0) };
        assert_eq!(advance_play_head(&mut playback, TEN, 0.0), None);
        advance_play_head(&mut playback, TEN, 4.0 / RATE);
        assert!(near(TEN.position(&playback), 2.0));
    }

    /// Without blending the head shows whole frames: every frame that the
    /// scrubber can be put on is the frame shown, and the page is due again
    /// when the next one is.
    #[test]
    fn frame_by_frame_shows_whole_frames() {
        let long = ClipSpan { frames: 2000, loop_frame: 0 };
        for frame in 0..2000 {
            let playback = PreviewAnimationPlayback { interpolate: false, ..at_frame(f64::from(frame)) };
            assert_eq!(long.position(&playback), f64::from(frame));
        }
        let playback = PreviewAnimationPlayback { interpolate: false, speed: 0.5, ..at_frame(3.25) };
        assert_eq!(TEN.position(&playback), 3.0);
        assert!(near(until_next_frame(&playback, TEN).expect("it plays"), 0.75 / RATE / 0.5));
        assert_eq!(until_next_frame(&PreviewAnimationPlayback { playing: false, ..playback }, TEN), None);

        // Near the boundary, rounding up shows the loop frame, never a
        // nonexistent frame just past the end in the scrubber.
        let playback = PreviewAnimationPlayback { interpolate: false, ..at_frame(10.0 - SLACK / 2.0) };
        assert_eq!(TEN.position(&playback), 4.0);
    }

    /// Dragged back, a clip was passed over from the higher frame to the lower.
    #[test]
    fn a_scrub_says_which_way_it_went() {
        let heard = TEN.scrubbed("idle", true, 7.0, 2.0);
        assert_eq!((heard.from, heard.to, heard.reverse, heard.loop_frame), (2.0, 7.0, true, 4.0));
        assert!(!TEN.scrubbed("idle", true, 2.0, 7.0).reverse);
    }

    /// The Phantom's variant attaches two plasma cannons of one tag: each is
    /// picked under a name of its own, and a pick reaches that cannon alone.
    #[test]
    fn a_pick_reaches_the_attached_child_it_names() {
        use blam_sim::tag_files::object_load::{ObjectLoadSettings, load_object};
        use blam_tags_definitions::runtime::TagReference;
        let Some(kit) = blam_sim::tag_files::test_kits::kit(GameId::Halo3) else { return };
        let tag = TagReference { group: Some(u32::from_be_bytes(*b"vehi")), path: "objects\\vehicles\\phantom\\phantom".to_owned() };
        let object = load_object(&tag, &ObjectLoadSettings::default(), &kit.tags()).expect("the phantom");
        let picked = picked_objects(&object.objects);
        let cannons: Vec<&PickedObject> =
            picked.iter().filter(|picked| picked.kind == PickedKind::Attached && picked.name.starts_with("plasma_cannon")).collect();
        let [first, second] = cannons.as_slice() else { panic!("two plasma cannons, not {}", cannons.len()) };
        assert_eq!((first.name.as_str(), second.name.as_str()), ("plasma_cannon", "plasma_cannon 2"));
        let model = object.objects.model_of(second.index).expect("the cannon's model");
        let barrel = model.regions.iter().position(|region| region.name == "barrel").expect("the cannon's barrel");
        let mut states = ObjectStates::new(Arc::clone(&object.objects), &object.clips);
        assert!(states.row(second.index).permutations[barrel].is_some(), "the barrel is drawn as it is made");
        let mut state = ModelPreviewState::default();
        let hidden = ModelRegionSelection { enabled: false, permutation: String::new() };
        state.region_selections.insert("plasma_cannon 2: barrel".to_owned(), hidden);
        let mut fed = Fed::default();
        fed.give_selection(&mut states, &state);
        assert_eq!(states.row(second.index).permutations[barrel], None, "the second cannon's barrel is hidden");
        assert!(states.row(first.index).permutations[barrel].is_some(), "the first cannon is left alone");
        // Taken back: the barrel is drawn again.
        state.region_selections.clear();
        fed.give_selection(&mut states, &state);
        assert!(states.row(second.index).permutations[barrel].is_some(), "the barrel is back");
    }

    /// The Permutations card's row of a sheet hides that sheet in the object
    /// states and shows it again; the row is named as the game names the tag
    /// (Reach's keeps `.cloth`), and its pick reaches no region of the model.
    #[test]
    fn a_sheet_row_hides_its_sheet_alone() {
        use blam_sim::tag_files::object_load::{ObjectLoadSettings, load_object};
        use blam_tags_definitions::runtime::TagReference;
        let Some(kit) = blam_sim::tag_files::test_kits::kit(GameId::HaloReach) else { return };
        let tag = TagReference { group: Some(u32::from_be_bytes(*b"weap")), path: "objects\\weapons\\multiplayer\\flag\\flag".to_owned() };
        let object = load_object(&tag, &ObjectLoadSettings::default(), &kit.tags()).expect("the flag");
        let sheets = picked_sheets(&object.objects);
        let [sheet] = sheets.as_slice() else { panic!("one sheet, not {}", sheets.len()) };
        assert_eq!((sheet.object, sheet.sheet), (ROOT, 0));
        assert!(sheet.name.ends_with(".cloth"), "{}", sheet.name);
        let mut states = ObjectStates::new(Arc::clone(&object.objects), &object.clips);
        let permutations = states.row(ROOT).permutations.clone();
        let mut state = ModelPreviewState::default();
        state.region_selections.insert(sheet.key.clone(), ModelRegionSelection { enabled: false, permutation: "cloth".to_owned() });
        let mut fed = Fed::default();
        fed.give_selection(&mut states, &state);
        assert!(!states.sheet_shown(ROOT, 0), "the sheet is hidden");
        assert_eq!(states.row(ROOT).permutations, permutations, "no region of the model moved");
        state.region_selections.clear();
        fed.give_selection(&mut states, &state);
        assert!(states.sheet_shown(ROOT, 0), "and shown again");
    }

    /// A choice reaches the object once, and is taken back once; a page on
    /// which nothing changes leaves the object's row alone.
    #[test]
    fn only_a_change_is_given() {
        let mut state = ModelPreviewState::loaded_empty_for_test("objects\\thing\\thing.model");
        let Some(Ok(mut shown)) = state.data.take() else { panic!("an object") };
        let states = Arc::make_mut(&mut shown.world.objects);
        let mut clock = PreviewClock::for_game(Some(GameId::Halo3));
        let name = FunctionName::of("speed_absolute");
        let mut inputs = FunctionInputs::default();
        inputs.set(name, Some(0.5));
        state.inputs.functions.insert(ROOT, inputs);
        feed(states, &mut state, &clock.tick(10.0, 1, None));
        assert_eq!(states.input(ROOT, name), Some(0.5));
        let revision = states.revision(ROOT);
        feed(states, &mut state, &clock.tick(10.1, 2, None));
        assert_eq!(states.revision(ROOT), revision);
        state.inputs.functions.clear();
        feed(states, &mut state, &clock.tick(10.2, 3, None));
        assert_eq!(states.input(ROOT, name), None);
    }

    /// `path` of the kit, its states, and a page that knows its skeleton.
    fn opened(kit: &blam_sim::tag_files::TagKit, group: [u8; 4], path: &str) -> (LoadedObject, ObjectStates, ModelPreviewState) {
        use blam_sim::tag_files::object_load::{ObjectLoadSettings, load_object};
        use blam_tags_definitions::runtime::TagReference;
        let tag = TagReference { group: Some(u32::from_be_bytes(group)), path: path.to_owned() };
        let object = load_object(&tag, &ObjectLoadSettings::default(), &kit.tags()).unwrap_or_else(|why| panic!("{path}: {why}"));
        let states = ObjectStates::new(Arc::clone(&object.objects), &object.clips);
        let mut state = ModelPreviewState::default();
        state.pose.follow(&object.objects.model_of(ROOT).expect("a model").nodes);
        (object, states, state)
    }

    /// The clip `name` of `object` as the page decodes it, with empty hands.
    fn decoded(object: &LoadedObject, name: &str) -> ClipPlay {
        let chain = object.chain.as_ref().expect("an animation graph");
        let clip = chain.find(name).unwrap_or_else(|| panic!("no clip {name}"));
        let play = match &object.holds {
            Some(holds) => holds.play(&object.clips, chain, clip, None, None),
            None => object.clips.play(chain, clip, &object.objects.model_of(ROOT).expect("a model").nodes),
        };
        play.unwrap_or_else(|why| panic!("{name}: {why}"))
    }

    /// The page plays `play` at `frame`.
    fn play_at(state: &mut ModelPreviewState, play: &ClipPlay, frame: f64) {
        state.animation.clip = Some(play.clone());
        state.animation.playing = true;
        state.animation.stopped = false;
        state.animation.time = frame / RATE;
    }

    fn joints(states: &ObjectStates, nodes: usize) -> Vec<[f32; 3]> {
        (0..nodes as u16).map(|node| states.node_world(ROOT, node)).map(|world| [world[9], world[10], world[11]]).collect()
    }

    fn farthest(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
        a.iter().zip(b).flat_map(|(a, b)| (0..3).map(move |axis| (a[axis] - b[axis]).abs())).fold(0.0, f32::max)
    }

    /// The joints of the armature stand where the clip played poses the object, frame by frame, from the states the skin is drawn
    /// from too. `BLAM_TEST_H3EK` names the kit.
    #[test]
    fn armature_positions_follow_the_current_animation_pose() {
        let Some(kit) = blam_sim::tag_files::test_kits::kit(GameId::Halo3) else { return };
        let (object, mut states, mut state) = opened(&kit, *b"bipd", r"objects\characters\masterchief\masterchief");
        let nodes = object.objects.model_of(ROOT).expect("a model").nodes.len();
        let mut fed = Fed::default();
        fed.give_animation(&mut states, &state);
        let rest = joints(&states, nodes);

        let entry = object.entries.iter().find(|entry| entry.name.starts_with("combat:ball:melee_strike_1")).expect("the chief's melee");
        let play = decoded(&object, &entry.name);
        let middle = f64::from(entry.frame_count / 2);
        play_at(&mut state, &play, middle);
        fed.give_animation(&mut states, &state);
        let struck = joints(&states, nodes);
        assert!(farthest(&rest, &struck) > 0.01, "the melee moves the joints");
        play_at(&mut state, &play, 0.0);
        fed.give_animation(&mut states, &state);
        assert!(farthest(&struck, &joints(&states, nodes)) > 0.01, "another frame stands elsewhere");
    }

    /// Stopped, the object stands at rest again, and the clip stays picked and decoded: play goes on without reading it again.
    /// `BLAM_TEST_H3EK` names the kit.
    #[test]
    fn stop_restores_bind_pose_without_unloading_the_animation() {
        let Some(kit) = blam_sim::tag_files::test_kits::kit(GameId::Halo3) else { return };
        let (object, mut states, mut state) = opened(&kit, *b"bipd", r"objects\characters\masterchief\masterchief");
        let nodes = object.objects.model_of(ROOT).expect("a model").nodes.len();
        let mut fed = Fed::default();
        fed.give_animation(&mut states, &state);
        let rest = joints(&states, nodes);

        let (index, entry) =
            object.entries.iter().enumerate().find(|(_, entry)| entry.name.starts_with("combat:ball:melee_strike_1")).expect("the chief's melee");
        let play = decoded(&object, &entry.name);
        state.animation.selected = Some(index);
        play_at(&mut state, &play, f64::from(entry.frame_count / 2));
        fed.give_animation(&mut states, &state);
        assert!(farthest(&rest, &joints(&states, nodes)) > 0.01);

        state.animation.stopped = true;
        fed.give_animation(&mut states, &state);
        assert_eq!(joints(&states, nodes), rest, "at rest");
        assert_eq!(state.animation.selected, Some(index));
        assert!(state.animation.clip.as_ref().is_some_and(|kept| Arc::ptr_eq(&kept.clip, &play.clip)), "still decoded");
    }

    /// A node the variant mutes holds its own pose under its parent while the clip plays, as the skin does, since both are posed
    /// from the states' rows; without the variant it plays its own move. The Pelican's `m70_gunship_opaque_cockpit` holds its bay
    /// door. `BLAM_TEST_H4EK` names the kit.
    #[test]
    fn armature_holds_a_muted_node_where_the_skin_does() {
        use blam_tags::math::matrix_math::{affine_inverse, compose};
        let Some(kit) = blam_sim::tag_files::test_kits::kit(GameId::Halo4) else { return };
        let (object, mut states, mut state) = opened(&kit, *b"vehi", r"objects\vehicles\human\storm_pelican\storm_pelican");
        let model = Arc::clone(object.objects.model_of(ROOT).expect("a model"));
        let door = model.nodes.iter().position(|node| node.name == "b_bay_door").expect("a bay door") as u16;
        let parent = u16::try_from(model.nodes[usize::from(door)].parent).expect("the door hangs on a node");
        let variants = &object.objects.definition_of(ROOT).expect("a definition").variants;
        let cockpit = variants.iter().position(|variant| variant.name == "m70_gunship_opaque_cockpit").expect("the gunship variant");
        assert!(variants[cockpit].muted_nodes.iter().any(|name| name == "b_bay_door"));
        // The door's transform in its parent's space.
        let under_parent = |states: &ObjectStates| compose(&affine_inverse(&states.node_world(ROOT, parent)), &states.node_world(ROOT, door));
        let mut fed = Fed::default();
        let mut at = |state: &mut ModelPreviewState, play: &ClipPlay, frame: f64| {
            play_at(state, play, frame);
            fed.give_animation(&mut states, state);
            under_parent(&states)
        };
        let moved = |a: [f32; 12], b: [f32; 12]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max) > 1e-3;
        // A clip that moves the door under its parent: `vehicle:door_open_close`.
        let mut doors = object.entries.iter().filter(|entry| entry.playable && entry.frame_count > 1 && entry.name.contains("door"));
        let opening = doors.find_map(|entry| {
            let play = decoded(&object, &entry.name);
            let last = f64::from(entry.frame_count - 1);
            moved(at(&mut state, &play, 0.0), at(&mut state, &play, last)).then_some((play, last))
        });
        let (play, last) = opening.expect("a Pelican clip moves its bay door");

        state.selected_variant = Some(cockpit);
        let first = at(&mut state, &play, 0.0);
        let later = at(&mut state, &play, last);
        assert!(!moved(first, later), "muted, the door holds its pose under its parent");
    }
}
