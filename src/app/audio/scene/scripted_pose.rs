//! Scripted Halo 2 auditions use the pose of the clip supplying the cues.
//! The worker belongs to one Play request. Replacing it or stopping drops
//! the receiver, so a late decode can never start a different audition.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, Weak};

use blam_sim::animations::animation_sound_pose::AnimationSoundPose;
use blam_sim::objects::object_definitions::tag_ref;
use blam_sim::tag_files::tag_fields::object_struct;
use blam_sim::tag_files::{BackendTags, TagLoadError, normalize_tag_path};
use blam_tags::game::GameId;
use blam_tags::math::matrix_math::compose;
use blam_tags::paths::tag_ref_path;
use blam_tags::{TagFile, TagStruct};
use blam_tags_definitions::runtime::TagReference;

use super::{
    AnimationAudition, AnimationClip, ClipPlay, OwnerId, OwnerInputs, OwnerPose, OwnerRef,
    SoundWorld, child_poses, egui, spawn_worker,
};

const GRAPH_GROUP: &str = "model_animation_graph";
const MAX_GRAPH_CHAIN: usize = 32;

#[derive(Debug)]
struct Dependency {
    group: String,
    path: String,
    read: Result<Arc<TagFile>, TagLoadError>,
    // Many units can compare the same dependency across two preparations.
    // Keep the last result without retaining the other snapshot or its bytes.
    compared: Mutex<Option<(Weak<Dependency>, bool)>>,
}

impl Dependency {
    fn same_as(self: &Arc<Self>, other: &Arc<Self>) -> bool {
        if Arc::ptr_eq(self, other) {
            return true;
        }
        if self.group != other.group || self.path != other.path {
            return false;
        }
        let (left, right) = match (&self.read, &other.read) {
            (Ok(left), Ok(right)) if Arc::ptr_eq(left, right) => return true,
            (Ok(left), Ok(right)) => (left, right),
            (Err(left), Err(right)) => return left == right,
            _ => return false,
        };
        let other = Arc::downgrade(other);
        let mut compared = self
            .compared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((previous, same)) = &*compared
            && Weak::ptr_eq(previous, &other)
        {
            return *same;
        }
        // Shared live documents and cached reads are covered by pointer
        // identity. For separate parses, compare their exact wire bytes;
        // headers and stamps don't describe unsaved edits.
        let same = left.write_to_bytes().ok().is_some_and(|bytes| {
            right
                .write_to_bytes()
                .is_ok_and(|other_bytes| bytes == other_bytes)
        });
        *compared = Some((other, same));
        same
    }

    fn overlay(&self, tags: BackendTags) -> BackendTags {
        match &self.read {
            Ok(tag) => tags.with_shared_document(&self.group, &self.path, Arc::clone(tag)),
            Err(error) => tags.with_read_failure(&self.group, &self.path, error.clone()),
        }
    }
}

/// The accepted plan's inputs to the pose decoder. Playback never reopens
/// them by path: disk changes and editor overlays belong to the next plan.
#[derive(Debug)]
pub(super) struct Source {
    definition: TagReference,
    dependencies: Vec<Arc<Dependency>>,
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        self.definition == other.definition
            && self.dependencies.len() == other.dependencies.len()
            && self
                .dependencies
                .iter()
                .zip(&other.dependencies)
                .all(|(left, right)| left.same_as(right))
    }
}

impl Source {
    pub(super) fn tags(&self) -> BackendTags {
        self.dependencies
            .iter()
            .fold(BackendTags::documents_only(GameId::Halo2), |tags, input| {
                input.overlay(tags)
            })
    }
}

/// Share pinned reads across units using the same inputs.
#[derive(Default)]
pub(super) struct Sources {
    inputs: HashMap<(String, String), Arc<Dependency>>,
    units: HashMap<TagReference, Arc<Source>>,
}

impl Sources {
    /// Feed the captured inputs back into the planner as overlays, so even
    /// a loose tag edited during preparation cannot split cues and poses.
    pub(super) fn overlay(&self, tags: BackendTags) -> BackendTags {
        self.inputs
            .values()
            .fold(tags, |tags, input| input.overlay(tags))
    }

    pub(super) fn capture(&mut self, tags: &BackendTags, definition: &TagReference) -> Arc<Source> {
        if let Some(source) = self.units.get(definition) {
            return Arc::clone(source);
        }
        let mut dependencies = Vec::new();
        let mut captured = HashSet::new();
        let mut read = |group: &str, path: &str| {
            let key = (group.to_owned(), normalize_tag_path(path));
            let input = self.inputs.entry(key.clone()).or_insert_with(|| {
                Arc::new(Dependency {
                    group: key.0.clone(),
                    path: key.1.clone(),
                    read: tags.read_tag_shared(group, path),
                    compared: Mutex::default(),
                })
            });
            if captured.insert(key) {
                dependencies.push(Arc::clone(input));
            }
            input.read.as_ref().ok().cloned()
        };
        if let Some(object) = read(tags.group_name(definition), &definition.path)
            && let Some(model) = object_struct(&object).and_then(|object| tag_ref(&object, "model"))
            && let Some(model) = read(tags.group_name(&model), &model.path)
        {
            let root = model.root();
            if let Some(render) = tag_ref(&root, "render model") {
                read(tags.group_name(&render), &render.path);
            }
            // The cue reader strips extensions; the pose decoder follows the
            // raw references. Pin both lookups if their paths differ.
            for cues in [false, true] {
                let mut graph = if cues {
                    tag_ref(&root, "animation").map(|reference| reference.path)
                } else {
                    tag_ref_path(&root, "animation")
                };
                let mut seen = HashSet::new();
                while let Some(path) = graph.filter(|path| {
                    seen.len() < MAX_GRAPH_CHAIN && seen.insert(normalize_tag_path(path))
                }) {
                    graph = read(GRAPH_GROUP, &path).and_then(|tag| {
                        if cues {
                            cue_parent(tag.root())
                        } else {
                            pose_parent(tag.root())
                        }
                    });
                }
            }
        }
        let source = Arc::new(Source {
            definition: definition.clone(),
            dependencies,
        });
        self.units.insert(definition.clone(), Arc::clone(&source));
        source
    }
}

/// The pose decoder uses the parent next to the animation block. Capture
/// only that reference without indexing all the animation payloads.
fn pose_parent(root: TagStruct<'_>) -> Option<String> {
    let owner = ["definitions", "resources"]
        .into_iter()
        .filter_map(|name| root.field(name)?.as_struct())
        .find(|owner| owner.field("animations").is_some())?;
    owner.field("animations")?.as_block()?;
    tag_ref_path(&owner, "parent animation graph")
}

/// Match the cue reader's parent lookup, including its group and path rules.
fn cue_parent(root: TagStruct<'_>) -> Option<String> {
    fn holder(root: TagStruct<'_>, depth: usize) -> Option<TagStruct<'_>> {
        if root.field("parent animation graph").is_some() {
            return Some(root);
        }
        let depth = depth.checked_sub(1)?;
        root.fields()
            .filter_map(|field| field.as_struct())
            .find_map(|inner| holder(inner, depth))
    }
    tag_ref(&holder(root, 2)?, "parent animation graph")
        .filter(|reference| reference.group == Some(u32::from_be_bytes(*b"jmad")))
        .map(|reference| reference.path)
}

#[derive(Debug)]
pub(super) struct Playback {
    pub(super) variant: Option<String>,
    pub(super) source: Option<Arc<Source>>,
    job: Receiver<Result<AnimationSoundPose, String>>,
    pose: Option<AnimationSoundPose>,
    speed: Option<f32>,
    cue_start: Option<f32>,
}

impl Playback {
    pub(super) fn start(
        ctx: &egui::Context,
        source: Arc<Source>,
        variant: Option<String>,
        clip: AnimationClip,
    ) -> Self {
        let (tx, job) = mpsc::channel();
        let selected = variant.clone().unwrap_or_default();
        let input = Arc::clone(&source);
        spawn_worker(
            &tx,
            ctx,
            move || AnimationSoundPose::load(&input.tags(), &input.definition, &selected, &clip),
            |panic| Err(format!("decoding markers failed: {panic}")),
        );
        Self::waiting(variant, Some(source), job)
    }

    pub(super) fn waiting(
        variant: Option<String>,
        source: Option<Arc<Source>>,
        job: Receiver<Result<AnimationSoundPose, String>>,
    ) -> Self {
        Self {
            variant,
            source,
            job,
            pose: None,
            speed: None,
            cue_start: None,
        }
    }

    pub(super) fn loading(&self) -> bool {
        self.pose.is_none()
    }

    pub(super) fn hold(&mut self) {
        self.cue_start = None;
        self.speed = None;
    }

    pub(super) fn ready(&mut self) -> Result<bool, String> {
        self.cue_start = None;
        if self.loading() {
            match self.job.try_recv() {
                Ok(result) => self.pose = Some(result?),
                Err(TryRecvError::Empty) => return Ok(false),
                Err(TryRecvError::Disconnected) => {
                    return Err("the animation worker stopped".into());
                }
            }
        }
        Ok(true)
    }

    pub(super) fn advanced(&mut self, clip: &ClipPlay, crossed_cue: bool) {
        self.cue_start = crossed_cue.then_some(clip.from);
        self.speed = self
            .pose
            .as_ref()
            .and_then(|pose| pose.speed(clip.from, clip.to, clip.frame_count, clip.loop_frame));
    }
}

/// Keep the host's live transform, function changes and teleport bit. A
/// standing unit may receive no pose from the level for many updates.
/// Restore its markers once after a stop, including a switch to ordinary Play.
pub(super) fn poses<'a>(
    world: &mut SoundWorld,
    inputs: &[OwnerInputs],
    auditions: &[AnimationAudition],
    previous: &mut Vec<OwnerId>,
    host: &'a [OwnerPose],
) -> Cow<'a, [OwnerPose]> {
    let mut poses = Cow::Borrowed(host);
    let ready = |a: &AnimationAudition| a.scripted.as_ref().is_some_and(|pose| !pose.loading());
    world.set_placed_user_animations(auditions.iter().filter(|a| ready(a)).map(|a| a.owner));
    if previous.is_empty() && !auditions.iter().any(ready) {
        return poses;
    }
    let mut posed = Vec::new();
    let mut starts = Vec::new();
    for (index, id) in world.placed_owner_ids() {
        let current = auditions.iter().find(|a| a.owner == index && ready(a));
        if current.is_none() && !previous.contains(&id) {
            continue;
        }
        let key = OwnerRef::LevelObject(index);
        let incoming = host.iter().find(|pose| pose.owner == key);
        let Some(transform) = incoming
            .map(|pose| pose.transform)
            .or_else(|| world.placed_transform(index))
        else {
            continue;
        };
        let (markers, node_zero, speed) = if let Some(audition) = current {
            let Some(playback) = &audition.scripted else {
                continue;
            };
            let Some(clip) = &playback.pose else { continue };
            // The channel callbacks see one pre-advance pose, even across a
            // wrap. Trackers see the matrices written later in the same tick.
            if let Some(frame) = playback.cue_start {
                starts.push((index, clip.sample(frame, &transform)));
            }
            let (markers, zero) = clip.sample(audition.position, &transform);
            posed.push(id);
            (markers, zero, playback.speed)
        } else {
            let Some(owner) = world
                .plan()
                .owners
                .iter()
                .find(|o| o.level_object == Some(index))
            else {
                continue;
            };
            let markers = owner
                .markers
                .iter()
                .map(|(name, local)| (name.clone(), compose(&transform, local)))
                .collect();
            (
                markers,
                owner.node_zero.map(|node| compose(&transform, &node)),
                None,
            )
        };
        let teleported = incoming.is_some_and(|pose| pose.teleported);
        let poses = poses.to_mut();
        if let Some(wanted) = inputs
            .iter()
            .find(|input| input.level_object == Some(index))
        {
            for child in child_poses(&transform, &markers, &[], &wanted.children, teleported) {
                replace_pose(poses, child);
            }
        }
        replace_pose(
            poses,
            OwnerPose {
                owner: key,
                transform,
                markers,
                functions: Vec::new(),
                node_zero,
                teleported,
                speed,
            },
        );
    }
    for (index, (markers, node_zero)) in starts {
        world.set_placed_animation_cue_pose(index, markers, node_zero);
    }
    *previous = posed;
    poses
}

fn replace_pose(poses: &mut Vec<OwnerPose>, mut pose: OwnerPose) {
    if let Some(old) = poses.iter_mut().find(|old| old.owner == pose.owner) {
        pose.functions = std::mem::take(&mut old.functions);
        pose.teleported |= old.teleported;
        *old = pose;
    } else {
        poses.push(pose);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::sound::game_sound::read_animation_sounds;
    use blam_tags::{TagFieldData, TagReferenceData};

    #[test]
    fn scripted_snapshot_pins_missing_parent_and_shares_graph_tags() {
        let schemas = crate::core::bundled::definitions_root().join("halo2_mcc");
        let tag = |group| TagFile::new(schemas.join(format!("{group}.json"))).unwrap();
        let set_reference = |tag: &mut TagFile, field, group: [u8; 4], path: &str| {
            tag.root_mut()
                .field_path_mut(field)
                .unwrap()
                .set(TagFieldData::TagReference(TagReferenceData {
                    group_tag_and_name: Some((u32::from_be_bytes(group), path.to_owned())),
                }))
                .unwrap();
        };
        let unit = TagReference {
            group: Some(u32::from_be_bytes(*b"bipd")),
            path: "unit".to_owned(),
        };
        let mut object = tag("biped");
        let mut model = tag("model");
        let mut graph = tag(GRAPH_GROUP);
        set_reference(&mut object, "unit/object/model", *b"hlmt", "model");
        set_reference(&mut model, "animation", *b"jmad", "graph");
        set_reference(
            &mut graph,
            "resources/parent animation graph",
            *b"jmad",
            r"Graphs\Parent",
        );
        let graph = Arc::new(graph);
        let tags = BackendTags::documents_only(GameId::Halo2)
            .with_document("biped", &unit.path, object)
            .with_document("model", "model", model)
            .with_shared_document(GRAPH_GROUP, "graph", Arc::clone(&graph));

        let mut sources = Sources::default();
        let source = sources.capture(&tags, &unit);
        assert_eq!(
            tags.take_reads(),
            [
                r"biped:unit",
                r"model:model",
                r"model_animation_graph:graph",
                r"model_animation_graph:Graphs\Parent"
            ]
        );
        let failure = tags
            .read_tag_shared(GRAPH_GROUP, r"Graphs\Parent")
            .unwrap_err();
        let parent = Arc::new(tag(GRAPH_GROUP));
        let tags = tags.with_shared_document(GRAPH_GROUP, "graphs/parent", Arc::clone(&parent));
        let refreshed = Sources::default().capture(&tags, &unit);
        assert_ne!(source, refreshed);
        assert!(Arc::ptr_eq(
            &parent,
            &refreshed
                .tags()
                .read_tag_shared(GRAPH_GROUP, "graphs/parent")
                .unwrap()
        ));

        let planning = sources.overlay(tags);
        let decoding = source.tags();
        for snapshot in [&planning, &decoding] {
            assert!(Arc::ptr_eq(
                &graph,
                &snapshot.read_tag_shared(GRAPH_GROUP, "Graph").unwrap()
            ));
            assert_eq!(
                snapshot
                    .read_tag_shared(GRAPH_GROUP, "graphs/parent")
                    .unwrap_err(),
                failure
            );
        }
        let sounds = read_animation_sounds(&planning, "graph");
        assert!(
            sounds
                .notes
                .iter()
                .any(|note| note.contains(&failure.to_string()))
        );
    }
}
