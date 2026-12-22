//! The level view follows the scenario document without a reload (PLAN
//! §3.4). Owned by P3-C.
//!
//! **The stamp.** Each frame the panel hands [`LiveSync::sync`] the tab's
//! document stamp (`FieldEditContext::document_revision`: the document's id
//! and edit revision), which moves on the editor's own edits, undo and redo,
//! Tag Fields edits and reloads alike. When it moved from what the view
//! reflects, the document is read as the level load reads it
//! ([`read_document_model`]: `scenario_load` over a provider serving the
//! editor's copy, then `scenario_postprocess_zone_sets(Editor)`, the first
//! two steps of `level_load`; never the rest of `level_load`) and diffed
//! against the loaded level ([`plan_sync`]):
//!
//! | Change | Response |
//! |---|---|
//! | position / rotation | transform patch (`object_patch`) |
//! | scale (Halo 3 on: a transform, `scale_patches_as_a_transform`) | transform patch, else single-object rebuild |
//! | type, variant, change colours, device, flags | single-object rebuild (the game's builder; none: reload) |
//! | name, folder, unique id, origin BSP, id source, multiplayer | nothing drawn changes |
//! | parent; a child changed with its parent; a name while parents exist | reload |
//! | element added / removed / reordered | reload |
//! | an edited object is no longer created (Sapien deletes it) | its instances retire |
//! | the engine's creation rules create another object, or another order | reload |
//! | any other level field (BSPs, zone sets, PVS, skies, decals, decorators, light volumes, cubemaps, cluster data, palettes, lightmap, cutscene flags, device groups, Halo 4's structure metadata) | reload, naming it |
//! | markers, volumes, AI, comments | the subject table re-read ([`LiveSync::subjects`]) |
//!
//! A patched object's lights, lens flares and shadows, and the light and
//! shadow it takes from others, follow in the same patch (`Followers`).
//!
//! The objects-layer rebuild of PLAN §3.4 (an element added or removed) is
//! the fallback reload until every game has a single-object builder: pick
//! ids are the creation order, so an added or removed object renumbers every
//! object after it.
//!
//! **The fallback reload** keeps the camera and the level clock
//! ([`LiveSync::begin_reload`] / [`LiveSync::adopt`]); the selection is the
//! tab's editor state, which no load touches. ODST placement edits need a
//! reload that agrees with the refresh's creation result; the normal
//! startup/zone walks can otherwise bring back a retired placement.
//! ODST commits also enqueue the open document versions immediately. The
//! order matters even before a fallback starts: a later invalid edit may
//! retain the pose established by an earlier edit that the panel never drew.
//!
//! **Drag preview.** [`LiveSync::set_override`] holds a pose per subject
//! while a gizmo drag is in flight; [`LiveSync::frame_scene`] draws them on
//! a copy and [`LiveSync::fix_visible`] keeps them in the visible set. They
//! stay until the gizmo drops them (Esc, or its commit settled:
//! [`LiveSync::settle_overrides`]), not when the stamp moves: the stamp also
//! moves when a resource tag the commit waits for opens, a frame or more
//! before the commit lands, and dropping the preview then drew the object
//! back at its old place until the commit's patch came (round 16).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use blam_sim::objects::object_placement::CreationOptions;
use blam_sim::scenario::scenario::{Placement, ScenarioModel};
use blam_sim::scenario::scenario_edit_sync::same_debug;
use blam_sim::scenario::scenario_subjects::{SubjectTable, read_subjects_merged};
use blam_sim::tag_files::{BackendTags, normalize_tag_path};

use blam_render::render::render_picking_placements::{PlacementIndex, level_object_placements};
use blam_sim::scenario::scenario_subjects::SubjectRef;
use {blam_sim::camera::flying_camera::FlyingCamera, blam_sim::render::render_view::View};
use blam_render::render::render::LevelClock;
use blam_render::render::render_visibility::{VisibleLevel, drop_zero_fades};
use blam_render::render::render_visibility_publish::SceneEdits;
use blam_render::main::main_game::LoadedLevel;
use blam_render::render::render_objects_halo4::H4ReflectionEdits;
use blam_render::render::render_scene_followers::Followers;
use blam_render::render::render_scene_patch::{DragBase, DraggedScene, ObjectBuilder, PlacementPose, fix_visible, override_level, patch_level_with_reflections};
use blam_sim::scenario::scenario_edit_sync::{OdstPlacementRefresh, plan_sync_from, read_document_model};
use blam_render::render::render_scene::Scene;
use blam_tags::{TagFile, game::GameId};

mod commits;

use crate::app::editor::shader::OpenTags;
use crate::app::model_preview::next::level::load::{
    LightingDocument, initial_resource_documents, lighting_read_keys, referenced_resource_documents, uses_scenario_lighting,
};
use crate::core::document::{ContentStamp, TagDocument};

/// A document's `(id, edit revision)`: `FieldEditContext::document_revision`.
pub type DocumentStamp = (u64, u64);

/// The open tag versions for one ODST revision waiting to be applied.
/// Adjacent revisions share unchanged tags; the queue owns no loaded levels.
pub(in crate::app::model_preview::next) struct QueuedRevision {
    pub stamp: DocumentStamp,
    scenario_revision: DocumentStamp,
    pub scenario: Arc<TagFile>,
    resources: Vec<QueuedResource>,
    /// Captured before the new document's first merge log was available.
    before_merge: bool,
}

struct QueuedResource {
    version: ResourceVersion,
    tag: Arc<TagFile>,
}

struct ResourceVersion {
    group: String,
    path: String,
    revision: DocumentStamp,
}

struct InitialLoad {
    scenario_revision: DocumentStamp,
    resources: Vec<ResourceVersion>,
}

/// Translate the referenced resources at capture time to the merge ordinals
/// of the level that will apply them. Use the same inputs as `edit::level_stamp`.
fn merged_revision_stamp<'a>(
    scenario: DocumentStamp, loaded: &LoadedLevel, resources: impl Iterator<Item = &'a ResourceVersion>,
) -> DocumentStamp {
    let resources: HashMap<_, _> = resources.map(|resource| {
        ((resource.group.as_str(), normalize_tag_path(&resource.path)), resource.revision)
    }).collect();
    let merged = super::edit::merge_inputs(loaded).filter_map(|(source, group, path)| {
        let revision = resources.get(&(group, normalize_tag_path(path)))?;
        Some((source, *revision))
    });
    super::edit::level_stamp_for_sources(scenario, merged)
}

impl QueuedRevision {
    pub(in crate::app::model_preview::next) fn provider(&self, mut provider: BackendTags, scenario: &str) -> BackendTags {
        provider = provider.with_shared_document("scenario", scenario, Arc::clone(&self.scenario));
        for resource in &self.resources {
            provider = provider.with_shared_document(&resource.version.group, &resource.version.path, Arc::clone(&resource.tag));
        }
        provider
    }

    pub(in crate::app::model_preview::next) fn load_documents(&self) -> Vec<(String, String, TagFile)> {
        self.resources.iter().map(|res| (res.version.group.clone(), res.version.path.clone(), (*res.tag).clone())).collect()
    }
}

/// Whether two subject tables hold the same: their elements compared as
/// values (they are `PartialEq`), the rest (rows, merges, misses: small) by
/// their debug text. The same answer as comparing the whole tables' debug
/// text, without writing out every element of both each edit.
fn same_subjects(a: &SubjectTable, b: &SubjectTable) -> bool {
    a.game == b.game
        && a.blocks.len() == b.blocks.len()
        && a.blocks.iter().zip(&b.blocks).all(|(x, y)| (std::ptr::eq(x.row, y.row) || same_debug(x.row, y.row)) && x.elements == y.elements)
        && same_debug(&a.merges, &b.merges)
        && same_debug(&a.unresolved, &b.unresolved)
        && same_debug(&a.absent_in_layout, &b.absent_in_layout)
}

/// What a sync did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncResponse {
    /// The view already shows the document (or the change shows nothing).
    Unchanged,
    /// A fallback reload is loading; the view keeps the old level till then.
    Waiting,
    /// Only the markers' subject table changed: the overlays rebuild.
    Overlays,
    /// The scene was patched (`subjects` changed placements; 0 when the
    /// document came back to the loaded values and the patch was dropped):
    /// the panel takes [`LiveSync::index`] and walks again.
    Patched { subjects: usize },
    /// Load again (keeping the camera: [`LiveSync::begin_reload`]), and why
    /// (the log says "reloaded: <why>").
    Reload { why: String },
    /// The document would not read; the view keeps what it shows.
    Failed(String),
}

/// The patch the view shows over a loaded level.
pub struct LivePatch {
    pub level: u64,
    pub scene: Arc<Scene>,
    reflections: H4ReflectionEdits,
    /// The objects' lights, flares and shadows as the patch has them.
    followers: Option<Followers>,
    pub index: Arc<PlacementIndex>,
    pub placements: Vec<Placement>,
    pub touched: Vec<u32>,
    pub retired: Vec<u32>,
    pub clusters: HashMap<u32, Vec<(u8, u16)>>,
    /// Placements the edit deleted: Sapien deletes an object an edit leaves
    /// on no active BSP (`creation_change`; their changes are
    /// `PatchKind::Retire`). Scene sound retires their owners.
    pub deleted: Vec<u32>,
}

/// A fallback reload in flight.
struct Reloading {
    from_level: u64,
}

/// What a fallback reload carries to the level it brings.
struct Carry {
    camera: Option<FlyingCamera>,
    clock: LevelClock,
}

/// The loaded level's own index and object-to-placement list, once.
struct Base {
    level: u64,
    index: Arc<PlacementIndex>,
    by_placement: Arc<Vec<Option<u32>>>,
}

/// A drag preview built for an override generation.
struct DragFrame {
    level: u64,
    generation: u64,
    scene: Arc<Scene>,
    reflections: H4ReflectionEdits,
    /// The objects' lights, flares and shadows where the drag has them.
    followers: Option<Followers>,
    touched: Vec<u32>,
}

/// One tab's live sync: in `LevelViewInner::live`.
#[derive(Default)]
pub struct LiveSync {
    /// The level and the document stamp the view reflects.
    reflected: Option<(u64, DocumentStamp)>,
    /// The document actually used by the loaded level, before live patches.
    loaded_document: Option<(u64, DocumentStamp)>,
    /// The document's rows can address this level and its live patch.
    rows_current: bool,
    /// The stamp the load in flight was started from.
    loading: Option<DocumentStamp>,
    /// The actual inputs of a first load, or of a replacement document.
    initial_load: Option<InitialLoad>,
    failed_load: Option<DocumentStamp>,
    reloading: Option<Reloading>,
    carry: Option<Carry>,
    base: Option<Base>,
    patch: Option<Arc<LivePatch>>,
    odst: Option<(u64, OdstPlacementRefresh)>,
    /// Authored rows for the edit load, whose composed level may retain older poses.
    reload_document: Option<ScenarioModel>,
    queued: VecDeque<QueuedRevision>,
    /// The level's lighting inputs, which have no placement or merge ordinals.
    lighting_keys: Vec<String>,
    /// The unsaved lighting tags the level reflects, or was last asked to.
    reflected_lighting: Vec<ContentStamp>,
    /// What it reflected before it was asked, until that reload ends.
    lighting_before: Option<Vec<ContentStamp>>,
    lighting_references: super::edit::ScenarioLightingReferences,
    /// The load in flight's, the level's once it lands.
    loading_lighting: HashMap<String, ContentStamp>,
    loading_references: Option<super::edit::ScenarioLightingReferences>,
    /// The subject table re-read after a change, by level.
    subjects: Option<(u64, Arc<SubjectTable>)>,
    overrides: HashMap<SubjectRef, PlacementPose>,
    generation: u64,
    drag: Option<DragFrame>,
    /// What the last sync could not apply, for the log.
    pub notes: Vec<String>,
    /// The last sync's wall time per step, in order (none when the stamp
    /// had not moved).
    pub timings: Vec<(&'static str, std::time::Duration)>,
}

impl LiveSync {
    pub(in crate::app::model_preview::next) fn lighting_load_started(
        &mut self, game: GameId, scenario: &TagFile, documents: &[LightingDocument],
    ) {
        if uses_scenario_lighting(game) {
            self.loading_references = Some(super::edit::scenario_lighting_references(scenario));
            self.loading_lighting = documents.iter().map(|doc| (doc.key.clone(), doc.stamp)).collect();
        }
    }

    /// The contents of an open lighting tag do not change the scenario
    /// model. Compare the consumed tag versions before trying a placement
    /// patch, and recompose only when an actual input moved.
    pub(in crate::app::model_preview::next) fn lighting_change(
        &mut self,
        loaded: &LoadedLevel,
        stamp: DocumentStamp,
        scenario: &TagFile,
        documents: Option<&HashMap<String, TagDocument>>,
    ) -> Option<&'static str> {
        if !uses_scenario_lighting(loaded.level.scenario.game) {
            return None;
        }
        let open = || self.lighting_keys.iter().filter_map(move |key| documents?.get(key));
        // Once saved, the contents the level shows are the file's: closing
        // the tag changes nothing either.
        self.reflected_lighting.retain(|stamp| !open().any(|doc| doc.content_stamp() == *stamp && doc.matches_file()));
        let current: Vec<_> = open()
            .filter(|doc| doc.dirty.is_set() || self.reflected_lighting.contains(&doc.content_stamp()))
            .map(TagDocument::content_stamp)
            .collect();
        if current != self.reflected_lighting {
            // Record the attempt too, so a failed load doesn't retry every
            // frame. A successful load replaces this with its own versions.
            let before = std::mem::replace(&mut self.reflected_lighting, current);
            self.lighting_before.get_or_insert(before);
            self.rows_current = false;
            return Some("open scenario lighting inputs changed");
        }
        if self.reflected != Some((loaded.id, stamp))
            && self.lighting_references != super::edit::scenario_lighting_references(scenario)
        {
            self.rows_current = false;
            return Some("authored scenario lighting references changed");
        }
        None
    }

    /// Keep the document's rows for a reload [`Self::sync`] did not ask for:
    /// an ODST level can go on showing older poses than they say.
    pub(in crate::app::model_preview::next) fn keep_reload_document(
        &mut self, loaded: &LoadedLevel, provider: impl FnOnce() -> Option<BackendTags>,
    ) {
        let scenario = &loaded.level.scenario;
        if scenario.game == GameId::Halo3Odst {
            self.reload_document = provider().and_then(|provider| read_document_model(&provider, &scenario.path).ok());
        }
    }

    /// A load of the document as it stands at `stamp` started (the tab's
    /// first, or a zone-set change): the level it brings reflects `stamp`.
    pub fn load_started(&mut self, stamp: Option<DocumentStamp>) {
        if stamp.is_some_and(|stamp| self.document_replaced(stamp)) {
            self.rows_current = false;
        }
        self.loading = stamp;
        self.initial_load = None;
        self.failed_load = None;
        self.reloading = None;
        self.carry = None;
        self.reload_document = None;
        self.queued.clear();
    }

    /// Register the initial worker's inputs and return its resource copies.
    /// Before ODST has a merge log, commits use the authored references. The
    /// worker's baseline and the pending commits get real ordinals on adoption.
    pub(in crate::app::model_preview::next) fn initial_load_started(
        &mut self, stamp: Option<DocumentStamp>, scenario_revision: Option<DocumentStamp>,
        open: Option<&dyn OpenTags>, scenario: &TagFile, game: GameId,
    ) -> Vec<(String, String, TagFile)> {
        self.load_started(stamp);
        let Some(scenario_revision) = scenario_revision.filter(|revision| {
            game == GameId::Halo3Odst && stamp.is_some_and(|stamp| stamp.0 == revision.0)
        }) else {
            return initial_resource_documents(open, scenario, game);
        };
        let mut versions = Vec::new();
        let documents = referenced_resource_documents(open, scenario, game).into_iter().map(|(group, path, document)| {
            versions.push(ResourceVersion { group: group.clone(), path: path.clone(), revision: document.revision });
            (group, path, document.tag.clone())
        }).collect();
        self.initial_load = Some(InitialLoad { scenario_revision, resources: versions });
        documents
    }

    pub(in crate::app::model_preview::next) fn document_replaced(&self, stamp: DocumentStamp) -> bool {
        self.loading.or_else(|| self.reflected.map(|(_, stamp)| stamp)).is_some_and(|old| old.0 != stamp.0)
    }

    pub(in crate::app::model_preview::next) fn should_load_replacement(&self, stamp: DocumentStamp) -> bool {
        self.document_replaced(stamp) && self.failed_load != Some(stamp)
    }

    fn latest_revision(&self) -> Option<DocumentStamp> {
        self.queued.back().map(|revision| revision.stamp)
            .or(self.loading)
            .or_else(|| self.reflected.map(|(_, stamp)| stamp))
    }

    /// Save every distinct revision seen while an ODST edit load is
    /// pending, including a new revision on the frame the worker finishes.
    pub(in crate::app::model_preview::next) fn observe_revision(
        &mut self, loaded: &LoadedLevel, stamp: DocumentStamp, scenario_revision: DocumentStamp, scenario: &TagFile,
        merged: &[super::edit::MergedDocument<'_>],
    ) {
        if loaded.level.scenario.game != GameId::Halo3Odst
            || self.initial_load.is_some()
            || (self.reloading.as_ref().is_none_or(|reload| reload.from_level != loaded.id) && self.queued.is_empty())
            || self.latest_revision() == Some(stamp)
        {
            return;
        }
        let last = self.queued.back();
        let scenario = last.filter(|last| last.scenario_revision == scenario_revision)
            .map_or_else(|| Arc::new(scenario.clone()), |last| Arc::clone(&last.scenario));
        let resources = merged.iter().map(|doc| {
            let cached = last.and_then(|last| last.resources.iter().find(|resource| {
                resource.version.revision == doc.revision && resource.version.group == doc.group && resource.version.path == doc.path
            }));
            QueuedResource {
                version: ResourceVersion { group: doc.group.clone(), path: doc.path.clone(), revision: doc.revision },
                tag: cached.map_or_else(|| Arc::new(doc.tag.clone()), |cached| Arc::clone(&cached.tag)),
            }
        }).collect();
        self.queued.push_back(QueuedRevision { stamp, scenario_revision, scenario, resources, before_merge: false });
    }

    pub(in crate::app::model_preview::next) fn pop_revision(&mut self) -> Option<QueuedRevision> {
        self.queued.pop_front()
    }

    pub(in crate::app::model_preview::next) fn has_queued_revisions(&self) -> bool {
        !self.queued.is_empty()
    }

    /// ODST's editor refresh depends on the objects alive just before the
    /// change, including any retirements made by an earlier in-place patch.
    pub fn placement_refresh(&self, loaded: &LoadedLevel) -> Option<OdstPlacementRefresh> {
        self.odst.as_ref().filter(|(id, _)| *id == loaded.id).map(|(_, state)| state.clone())
            .or_else(|| OdstPlacementRefresh::capture(&loaded.level, None))
    }

    /// A fallback reload from `from_level` of the document at `stamp`
    /// started: the view's `camera` and `clock` carry over to it.
    pub fn begin_reload(&mut self, from_level: u64, stamp: DocumentStamp, camera: Option<FlyingCamera>, clock: LevelClock) {
        self.reloading = Some(Reloading { from_level });
        self.loading = Some(stamp);
        self.carry = Some(Carry { camera, clock });
    }

    /// A load finished with level `level`: it reflects the stamp its load
    /// started from, and every patch and override of the old one goes. The
    /// camera and clock a fallback reload carries, if it was one.
    pub fn adopt(&mut self, level: u64) -> Option<(Option<FlyingCamera>, LevelClock)> {
        self.reloading = None;
        self.patch = None;
        self.odst = None;
        self.base = None;
        self.subjects = None;
        self.drag = None;
        self.overrides.clear();
        self.generation = self.generation.wrapping_add(1);
        self.loaded_document = self.loading.take().map(|stamp| (level, stamp));
        self.reflected = self.loaded_document;
        self.rows_current = true;
        self.carry.take().map(|carry| (carry.camera, carry.clock))
    }

    pub(in crate::app::model_preview::next) fn adopt_loaded(&mut self, loaded: &LoadedLevel) -> Option<(Option<FlyingCamera>, LevelClock)> {
        if let Some(initial) = self.initial_load.take() {
            self.loading = Some(merged_revision_stamp(initial.scenario_revision, loaded, initial.resources.iter()));
        }
        for revision in self.queued.iter_mut().filter(|revision| revision.before_merge) {
            revision.stamp = merged_revision_stamp(revision.scenario_revision, loaded, revision.resources.iter().map(|resource| &resource.version));
        }
        self.lighting_keys = lighting_read_keys(loaded);
        self.reflected_lighting = self.lighting_keys.iter().filter_map(|key| self.loading_lighting.get(key).copied()).collect();
        self.loading_lighting.clear();
        self.lighting_before = None;
        if let Some(references) = self.loading_references.take() {
            self.lighting_references = references;
        }
        let carried = self.adopt(loaded.id);
        if let Some(document) = self.reload_document.take() {
            self.odst = OdstPlacementRefresh::capture_document(&loaded.level, &document).map(|state| (loaded.id, state));
        }
        carried
    }

    pub fn loaded_document(&self, level: u64) -> Option<DocumentStamp> {
        self.loaded_document.filter(|(id, _)| *id == level).map(|(_, stamp)| stamp)
    }

    pub fn rows_current(&self) -> bool {
        self.rows_current
    }

    /// A load failed; the view keeps `level` (if it has one) at the stamp
    /// the reload was asked for, so it is not asked again every frame.
    pub fn load_failed(&mut self, level: Option<u64>) {
        self.reload_document = None;
        self.loading_lighting.clear();
        self.loading_references = None;
        if self.initial_load.take().is_some() {
            self.queued.clear();
        }
        let stamp = self.loading.take();
        self.failed_load = stamp;
        // A zone set picked meanwhile replaced the reload that would have
        // shown the lighting asked for: ask again.
        if let Some(before) = self.lighting_before.take()
            && self.reloading.is_none()
        {
            self.reflected_lighting = before;
        }
        if self.reloading.take().is_some() {
            // A settled preview kept for the reload ([`Self::settle_overrides`]) goes with it.
            self.clear_overrides();
            if let (Some(level), Some(stamp)) = (level, stamp) {
                self.reflected = Some((level, stamp));
            }
        }
        self.carry = None;
    }

    fn base(&mut self, loaded: &LoadedLevel) -> (Arc<PlacementIndex>, Arc<Vec<Option<u32>>>) {
        if self.base.as_ref().is_none_or(|b| b.level != loaded.id) {
            self.base = Some(Base {
                level: loaded.id,
                index: Arc::new(PlacementIndex::build(&loaded.level, &loaded.scene)),
                by_placement: Arc::new(level_object_placements(&loaded.level, &loaded.scene)),
            });
        }
        let base = self.base.as_ref().expect("set above");
        (Arc::clone(&base.index), Arc::clone(&base.by_placement))
    }

    /// The patch shown over `loaded`, if any.
    pub fn patch(&self, loaded: &LoadedLevel) -> Option<&Arc<LivePatch>> {
        self.patch.as_ref().filter(|p| p.level == loaded.id)
    }

    /// Follow the document at `stamp` (module doc). `provider` serves the
    /// editor's copy of the scenario (asked for only when the stamp moved);
    /// `creation` is the tab's creation options; `builder` the level's
    /// single-object builder (`object_patch::object_builder`).
    pub fn sync(
        &mut self,
        loaded: &LoadedLevel,
        stamp: DocumentStamp,
        creation: &CreationOptions,
        provider: impl FnOnce() -> Option<BackendTags>,
        builder: Option<&mut (dyn ObjectBuilder + '_)>,
    ) -> SyncResponse {
        if self.reloading.as_ref().is_some_and(|r| r.from_level == loaded.id) {
            return SyncResponse::Waiting;
        }
        if self.reflected == Some((loaded.id, stamp)) {
            return SyncResponse::Unchanged;
        }
        // The stamp moved: a drag's release landed, or something else
        // changed (a merged tag opened). The preview stays (module doc); its
        // copy is made again over what this sync draws.
        self.drag = None;
        self.notes.clear();
        self.timings.clear();
        let mut since = std::time::Instant::now();
        let mut step = |timings: &mut Vec<(&'static str, std::time::Duration)>, name: &'static str| {
            timings.push((name, since.elapsed()));
            since = std::time::Instant::now();
        };
        self.reflected = Some((loaded.id, stamp));
        self.rows_current = false;
        let Some(provider) = provider() else {
            return SyncResponse::Failed("no tag provider for the scenario's kit".to_owned());
        };
        let level = &loaded.level;
        let document = match read_document_model(&provider, &level.scenario.path) {
            Ok(document) => document,
            Err(why) => {
                self.notes.push(format!("the scenario did not read: {why}"));
                return SyncResponse::Failed(why);
            }
        };
        step(&mut self.timings, "document read");
        let subjects = self.refreshed_subjects(loaded, &provider, &mut step);
        // The marker table can contain extra resources beyond the model's
        // list. Send an owner change through the same adoption/remap path
        // as a placement-resource change, even when the geometry is equal.
        let changed_owners = subjects.as_ref().is_some_and(|table| {
            matches!(level.scenario.game, GameId::Halo2 | GameId::Halo3 | GameId::Halo3Odst | GameId::HaloReach)
                && !super::edit::same_owners(super::edit::subject_merges(loaded), &table.merges)
        });
        let previous = self.odst.as_ref().filter(|(id, _)| *id == loaded.id).map(|(_, state)| state);
        let plan = plan_sync_from(level, &document, creation, previous, Some(&provider));
        self.timings.extend(plan.timings.iter().copied());
        step(&mut self.timings, "plan_sync (all)");
        if let Some(why) = plan.reload.or_else(|| changed_owners.then(|| "the scenario's marker resources changed".to_owned())) {
            self.reload_document = (level.scenario.game == GameId::Halo3Odst).then_some(document);
            return SyncResponse::Reload { why };
        }
        if plan.changes.is_empty() {
            let overlays = subjects.is_some();
            if let Some(table) = subjects {
                self.subjects = Some((loaded.id, table));
            }
            self.rows_current = true;
            self.odst = plan.odst_state.map(|state| (loaded.id, state));
            if self.patch.take().is_some() {
                return SyncResponse::Patched { subjects: 0 };
            }
            return if overlays { SyncResponse::Overlays } else { SyncResponse::Unchanged };
        }
        let (index, by_placement) = self.base(loaded);
        step(&mut self.timings, "base index (once a level)");
        let previous = self.patch(loaded).map(|patch| &patch.reflections);
        let patched = patch_level_with_reflections(loaded, &index, &by_placement, &plan.changes, &plan.created, builder, previous);
        if let Ok(patched) = &patched {
            self.timings.extend(patched.timings.iter().copied());
        }
        step(&mut self.timings, "patch_level (all)");
        match patched {
            Ok(patched) => {
                if let Some(table) = subjects {
                    self.subjects = Some((loaded.id, table));
                }
                self.rows_current = true;
                self.notes.extend(patched.notes);
                let subjects = plan.changes.len();
                let deleted = plan.changes.iter().filter(|c| matches!(c.kind, blam_sim::scenario::scenario_edit_sync::PatchKind::Retire)).map(|c| c.placement).collect();
                self.patch = Some(Arc::new(LivePatch {
                    level: loaded.id,
                    scene: Arc::new(patched.scene),
                    reflections: patched.reflections,
                    followers: patched.followers,
                    index: Arc::new(patched.index),
                    placements: patched.placements,
                    touched: patched.touched,
                    retired: patched.retired,
                    clusters: patched.clusters,
                    deleted,
                }));
                self.odst = plan.odst_state.map(|state| (loaded.id, state));
                SyncResponse::Patched { subjects }
            }
            Err(why) => {
                self.reload_document = (level.scenario.game == GameId::Halo3Odst).then_some(document);
                SyncResponse::Reload { why }
            }
        }
    }

    /// Stage the edited table. Publish it only when its matching scene
    /// is ready; a failed or pending reload still shows the old geometry.
    fn refreshed_subjects(
        &mut self,
        loaded: &LoadedLevel,
        provider: &BackendTags,
        step: &mut impl FnMut(&mut Vec<(&'static str, std::time::Duration)>, &'static str),
    ) -> Option<Arc<SubjectTable>> {
        let read = read_subjects_merged(provider, &loaded.level.scenario.path);
        step(&mut self.timings, "subjects read");
        let table = read.ok()?;
        let shown = self.subjects(loaded);
        let same = shown.as_deref().is_some_and(|shown| same_subjects(shown, &table));
        step(&mut self.timings, "subjects compared");
        (!same).then(|| Arc::new(table))
    }

    /// The subject table the overlays read: the one re-read after an edit,
    /// else the load's.
    pub fn subjects(&self, loaded: &LoadedLevel) -> Option<Arc<SubjectTable>> {
        match &self.subjects {
            Some((level, table)) if *level == loaded.id => Some(Arc::clone(table)),
            _ => loaded.subjects.clone(),
        }
    }

    /// The placement index of what the view shows: the patch's, else the
    /// loaded level's.
    pub fn index(&mut self, loaded: &LoadedLevel) -> Arc<PlacementIndex> {
        match self.patch(loaded) {
            Some(patch) => Arc::clone(&patch.index),
            None => self.base(loaded).0,
        }
    }

    /// A subject's pose as the view shows it (an override aside): the
    /// patch's value, else the loaded one.
    pub fn pose_of(&mut self, loaded: &LoadedLevel, subject: &SubjectRef) -> Option<PlacementPose> {
        let index = self.index(loaded);
        let placement = index.placement_of(subject)? as usize;
        let placements = self.patch(loaded).map_or(&loaded.level.scenario.placements[..], |p| &p.placements[..]);
        placements.get(placement).map(PlacementPose::of)
    }

    /// Show `subject` at `pose` until the gizmo drops it (a drag in flight,
    /// or its commit not yet drawn).
    pub fn set_override(&mut self, subject: SubjectRef, pose: PlacementPose) {
        if self.overrides.get(&subject) != Some(&pose) {
            self.overrides.insert(subject, pose);
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// Drop every override (a cancelled drag, or the edit landed).
    pub fn clear_overrides(&mut self) {
        if !self.overrides.is_empty() {
            self.overrides.clear();
            self.generation = self.generation.wrapping_add(1);
        }
        self.drag = None;
    }

    /// A gizmo commit settled (the session ran or refused it): drop the
    /// preview, unless a fallback reload is bringing the document, whose
    /// level drops it when it comes ([`Self::adopt`]; a failed one,
    /// [`Self::load_failed`]); until then the old level draws, and without
    /// the preview the object would show at its old place.
    pub fn settle_overrides(&mut self) {
        if self.reloading.is_none() {
            self.clear_overrides();
        }
    }

    pub fn has_overrides(&self) -> bool {
        !self.overrides.is_empty()
    }

    /// The scene to draw over `loaded`: the patch's with the overrides on
    /// a copy (made once per override change); `None` draws the level's own.
    /// The level's frame reads the lights, flares and shadows of the scene
    /// returned from here on ([`Followers::show`]).
    pub fn frame_scene(&mut self, loaded: &LoadedLevel) -> Option<Arc<Scene>> {
        let patch = self.patch(loaded).cloned();
        if !self.overrides.is_empty() && self.shown_drag(loaded).is_none() {
            let (index, by_placement) = self.base(loaded);
            let last = self.drag.as_ref().filter(|d| d.level == loaded.id).map(|d| &d.reflections);
            let base = match &patch {
                Some(p) => DragBase {
                    scene: &p.scene,
                    index: &p.index,
                    placements: &p.placements,
                    followers: p.followers.as_ref(),
                    reflections: last.or(Some(&p.reflections)),
                },
                None => DragBase { scene: &loaded.scene.scene, index: &index, placements: &loaded.level.scenario.placements, followers: None, reflections: last },
            };
            let DraggedScene { scene, touched, reflections, followers } = override_level(loaded, &base, &by_placement, &self.overrides);
            self.drag = Some(DragFrame { level: loaded.id, generation: self.generation, scene: Arc::new(scene), reflections, followers, touched });
        }
        let drag = self.shown_drag(loaded);
        Followers::show(&loaded.scene, drag.map_or_else(|| patch.as_ref().and_then(|p| p.followers.as_ref()), |d| d.followers.as_ref()));
        drag.map(|d| Arc::clone(&d.scene)).or_else(|| patch.map(|p| Arc::clone(&p.scene)))
    }

    /// Correct a walk of the loaded scene for what [`Self::frame_scene`]
    /// draws (call it after `frame_scene`, before the hidden types and the
    /// layers are taken out): the patch's moved, appended and retired
    /// instances by their clusters, the drag's by the frustum.
    pub fn fix_visible(&self, loaded: &LoadedLevel, visible: &mut VisibleLevel, view: &View, all_clusters: bool) {
        let patch = self.patch(loaded);
        let drag = self.shown_drag(loaded);
        if let Some(p) = patch {
            fix_visible(&p.scene, visible, view, &p.touched, &p.retired, Some(&p.clusters), all_clusters);
        }
        if let Some(d) = drag {
            fix_visible(&d.scene, visible, view, &d.touched, &[], None, all_clusters);
        }
        let drawn = drag.map(|d| &d.scene).or(patch.map(|p| &p.scene));
        if let Some(scene) = drawn {
            drop_zero_fades(loaded.level.scenario.game, scene, &loaded.scene.origins, &mut visible.visible);
        }
    }

    /// The drag [`Self::frame_scene`] draws now, if one is in flight.
    fn shown_drag(&self, loaded: &LoadedLevel) -> Option<&DragFrame> {
        self.drag.as_ref().filter(|d| d.level == loaded.id && d.generation == self.generation && !self.overrides.is_empty())
    }

    /// What the patch and the drag did to `loaded`'s scene, for everything
    /// but the draws themselves (`publish_visible`).
    pub fn scene_edits(&self, loaded: &LoadedLevel) -> SceneEdits {
        let mut edits = self.patch(loaded).map_or_else(SceneEdits::default, |patch| patch.edits());
        if let Some(drag) = self.shown_drag(loaded) {
            add_dragged(&mut edits, &drag.touched);
        }
        edits
    }
}

impl LivePatch {
    fn edits(&self) -> SceneEdits {
        // `clusters` leaves out an instance no cluster holds.
        let clusters = self.touched.iter().map(|index| (*index, self.clusters.get(index).cloned().unwrap_or_default())).collect();
        SceneEdits { touched: self.touched.clone(), retired: self.retired.clone(), clusters, deleted: self.deleted.clone() }
    }
}

/// Add the instances a drag moves to `edits`: where they are is not known
/// until the drag ends, so what a patch located them in no longer holds.
fn add_dragged(edits: &mut SceneEdits, dragged: &[u32]) {
    for index in dragged {
        edits.clusters.remove(index);
        if !edits.touched.contains(index) {
            edits.touched.push(*index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags_definitions::runtime::TagReference;
    use blam_sim::objects::object_placement::ObjectType;
    use blam_sim::scenario::scenario::PlacementSource;
    use blam_tags::math::RealPoint3d;

    fn placement() -> Placement {
        Placement {
            kind: ObjectType::Scenery,
            definition: Some(TagReference { group: Some(u32::from_be_bytes(*b"scen")), path: "a".to_owned() }),
            name: Some(3),
            position: RealPoint3d { x: 1.0, y: 2.0, z: 3.0 },
            rotation: Default::default(),
            scale: 1.0,
            flags: Default::default(),
            stored_can_attach: Default::default(),
            manual_bsps: Default::default(),
            origin_bsp: None,
            unique_id: 7,
            source: PlacementSource::Scenario,
            editor_folder: None,
            parent: None,
            variant: None,
            change_colors: None,
            device: None,
            multiplayer: None,
            id_source: None,
            bsp_policy: Default::default(),
            block_index: 0,
            bounds: None,
        }
    }

    /// A reload carries the camera and clock to the level it brings and
    /// records the stamp it loaded; a first load carries nothing; a failed
    /// reload stops asking (the stamp is recorded against the old level).
    #[test]
    fn a_reload_carries_the_camera_and_records_its_stamp() {
        let mut live = LiveSync::default();
        live.load_started(Some((1, 0)));
        assert_eq!(live.adopt(10), None, "a first load carries nothing");
        assert_eq!(live.reflected, Some((10, (1, 0))));
        let camera = FlyingCamera { position: RealPoint3d { x: 5.0, y: 6.0, z: 7.0 }, yaw: 1.0, pitch: -0.2, fov_y: 1.0, speed: 3.0 };
        let clock = LevelClock::default();
        live.begin_reload(10, (1, 4), Some(camera), clock);
        assert!(live.reloading.is_some());
        let carried = live.adopt(11).expect("a reload carries");
        assert_eq!(carried.0, Some(camera));
        assert_eq!(live.reflected, Some((11, (1, 4))));
        assert!(live.reloading.is_none());
        live.begin_reload(11, (1, 5), Some(camera), clock);
        live.load_failed(Some(11));
        assert_eq!(live.reflected, Some((11, (1, 5))), "not asked again for the same stamp");
        assert!(live.carry.is_none() && live.reloading.is_none());
    }

    /// A lighting edit's reload leaves the ODST document's rows as what the
    /// next edit is compared with; other games compare with the level.
    #[test]
    fn a_lighting_reload_keeps_the_odst_documents_rows() {
        use crate::app::loose_fixture::{LooseKit, definition};
        use crate::app::model_preview::next::level::load::load_level_in_store;

        for (layout, kept) in [("halo3odst_mcc", true), ("halo3_mcc", false)] {
            let kit = LooseKit::new("lighting-reload-rows", layout);
            let game = kit.game_id();
            let definitions_root = crate::core::bundled::locate_definitions_root();
            let scenario = TagFile::new(definition(layout, "scenario")).unwrap();
            let loaded = load_level_in_store(blam_render::main::main_game::LevelRequest {
                host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: kit.root.clone(), kit_root: None, game,
                definitions_root: definitions_root.clone(),
                scenario: "scene".to_owned(), document: Some(scenario.clone()), selection: None,
            }).unwrap();
            let mut live = LiveSync::default();
            live.load_started(Some((1, 0)));
            live.adopt_loaded(&loaded);
            assert!(live.odst.is_none(), "{layout}: a first load has no other rows");
            live.keep_reload_document(&loaded, || {
                let provider = crate::core::source::store::loose_tags(&kit.root, game, &definitions_root);
                Some(provider.with_document("scenario", "scene", scenario))
            });
            live.begin_reload(loaded.id, (1, 0), None, Default::default());
            live.adopt_loaded(&loaded);
            assert_eq!(live.odst.is_some(), kept, "{layout}");
        }
    }

    /// An override changes the generation only when it changes the pose;
    /// clearing drops them all.
    #[test]
    fn overrides_are_held_until_cleared() {
        let mut live = LiveSync::default();
        let subject = SubjectRef::of_placement(&placement());
        let pose = PlacementPose::of(&placement());
        live.set_override(subject, pose);
        let generation = live.generation;
        live.set_override(subject, pose);
        assert_eq!(live.generation, generation, "the same pose is no change");
        assert!(live.has_overrides());
        live.clear_overrides();
        assert!(!live.has_overrides());
        assert_ne!(live.generation, generation);
    }

    /// What everything but the draws is told of an edit: a moved instance in
    /// no cluster has an empty list, one a drag holds no list at all.
    #[test]
    fn a_patch_says_where_its_instances_are_and_a_drag_that_it_does_not_know() {
        let patch = LivePatch {
            level: 1,
            scene: Arc::default(),
            reflections: H4ReflectionEdits::default(),
            followers: None,
            index: Arc::default(),
            placements: Vec::new(),
            touched: vec![3, 9],
            retired: vec![4],
            clusters: HashMap::from([(9, vec![(0, 2)])]),
            deleted: vec![7],
        };
        let mut edits = patch.edits();
        assert_eq!((edits.touched.as_slice(), edits.retired.as_slice(), edits.deleted.as_slice()), ([3, 9].as_slice(), [4].as_slice(), [7].as_slice()));
        assert_eq!(edits.clusters, HashMap::from([(3, Vec::new()), (9, vec![(0, 2)])]));
        add_dragged(&mut edits, &[9, 12]);
        assert_eq!(edits.touched, [3, 9, 12]);
        assert_eq!(edits.clusters, HashMap::from([(3, Vec::new())]), "the dragged ones are not located yet");
    }

    /// Kit levels: a scripted move of one placement, through the Tag Fields
    /// edit path (`apply_deferred_ops`), patches that object's instances to
    /// the new placement and no other instance; the same edit made directly
    /// on the tag patches the same; the undo returns the loaded transforms
    /// bit for bit; a stamp that moved over an unchanged document changes
    /// nothing (the control on the comparison); a palette change rebuilds
    /// through the builder, or (none yet for the game) asks for a reload
    /// naming it.
    mod kits {
        use super::*;
        use std::path::PathBuf;

        use blam_sim::scenario::scenario_edit::{EditTag, TagRole, edit_tag_of, role_of, subject_paths};
        use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectBlockId, row};
        use blam_tags::TagFile;

        use blam_sim::effects::effect_scenery::placement_transform_of;
        use blam_tags::math::matrix_math::compose;
        use blam_render::main::main_game::{LevelRequest, load_level};
        use blam_render::render::render_scene_patch::{object_builder, placement_delta};
        use blam_render::render::render_structure::aim_at_bounds;
        use blam_render::render::render_visibility::cull;
        use blam_tags::math::real_math::Aabb;
        use blam_render::render::render_instance::DrawableTags;
        use blam_render::render::render_picking::Picked;
        use crate::core::document::TagDocument;
        use crate::core::document::apply::{DeferredOps, apply_deferred_ops, apply_field_edit_in_game};
        use crate::core::document::journal::StepState;
        use crate::core::document::ops::PendingFieldEdit;
        use crate::core::game::GameId;

        struct Kit {
            tags: PathBuf,
            definitions: PathBuf,
            game: GameId,
            /// The tag the edits are made in, `(group, path)`: the scenario,
            /// or the resource tag holding the moved placement (a mission's
            /// placements live in its `scenario_*_resource` tags).
            target: (String, String),
        }

        impl Kit {
            fn provider(&self, document: &TagFile) -> BackendTags {
                crate::core::source::store::loose_tags(&self.tags, self.game, &self.definitions).with_document(&self.target.0, &self.target.1, document.clone())
            }
        }

        /// Where `placement` is edited: its tag, and that tag's role.
        fn edit_target(level: &blam_sim::scenario::scenario_zone_state::Level, placement: &Placement) -> Option<(EditTag, TagRole)> {
            let tag = edit_tag_of(placement.source, &level.scenario.merges)?;
            let role = role_of(&tag)?;
            Some((tag, role))
        }

        fn near(a: &[f32; 12], b: &[f32; 12], slack: f32) -> bool {
            a.iter().zip(b).all(|(x, y)| (x - y).abs() <= slack)
        }

        fn edit(doc: &mut TagDocument, path: &str, input: String, game: GameId) {
            let ops = DeferredOps { pending: vec![PendingFieldEdit { path: path.to_owned(), input }], ..DeferredOps::default() };
            let applied = apply_deferred_ops(doc, ops, "Move", Some(game));
            assert!(applied.outcomes.iter().all(|o| o.result.is_ok()), "{path}: {:?}", applied.status);
        }

        fn gate(game: GameId, var: &str, scenario: &'static str) {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(var, &file);
                return;
            }
            let mut kit = Kit { tags, definitions: crate::core::bundled::locate_definitions_root(), game, target: ("scenario".to_owned(), scenario.to_owned()) };
            let original = {
                let provider = crate::core::source::store::loose_tags(&kit.tags, game, &kit.definitions);
                provider.read_tag("scenario", scenario).unwrap_or_else(|e| panic!("{scenario} reads: {e:?}"))
            };
            let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: kit.tags.clone(),
                kit_root: None,
                game,
                definitions_root: kit.definitions.clone(),
                scenario: scenario.to_owned(),
                document: Some(original.clone()),
                selection: None,
            };
            let loaded = load_level(request).unwrap_or_else(|e| panic!("{scenario} loads: {e}"));
            let creation = CreationOptions::default();
            let level = &loaded.level;
            let base = &loaded.scene.scene;
            let index = PlacementIndex::build(level, &loaded.scene);
            let placements = &level.scenario.placements;

            // The view as the load left it.
            let mut live = LiveSync::default();
            live.load_started(Some((1, 0)));
            live.adopt(loaded.id);
            assert_eq!(live.sync(&loaded, (1, 0), &creation, || Some(kit.provider(&original)), None), SyncResponse::Unchanged);
            // The control: the stamp moved, the document did not.
            let started = std::time::Instant::now();
            assert_eq!(live.sync(&loaded, (1, 1), &creation, || Some(kit.provider(&original)), None), SyncResponse::Unchanged, "{scenario}: an unchanged document changes nothing");
            println!("{scenario}: an unchanged sync took {:?}", started.elapsed());

            // A root placement, drawn, at its own placement matrix, with
            // nothing attached to it, whose tag (the scenario or its
            // resource) has paths for it.
            let editable = |placement: &Placement| {
                edit_target(level, placement).is_some_and(|(_, role)| subject_paths(game, SubjectBlockId::Object(placement.kind), role).is_some())
            };
            let candidate = level.objects.iter().map(|o| o.placement).find(|&p| {
                let placement = &placements[p as usize];
                let subject = SubjectRef::of_placement(placement);
                editable(placement)
                    && placement.parent.is_none()
                    && row(game, SubjectBlockId::Object(placement.kind)).is_some_and(|r| r.position.is_some() && r.palette.is_some())
                    && !placements.iter().any(|q| q.parent.as_ref().is_some_and(|r| Some(r.name) == placement.name))
                    && index.instances_of(&subject).iter().any(|&i| near(&base.instances[i as usize].transform, &placement_transform_of(game, placement), 1e-3))
            });
            let Some(candidate) = candidate else {
                // Which test refused each created placement, for the reason.
                let mut counts = [0usize; 5];
                let mut sample = Vec::new();
                for o in &level.objects {
                    let placement = &placements[o.placement as usize];
                    let subject = SubjectRef::of_placement(placement);
                    let steps = [
                        editable(placement),
                        placement.parent.is_none(),
                        row(game, SubjectBlockId::Object(placement.kind)).is_some_and(|r| r.position.is_some() && r.palette.is_some()),
                        !placements.iter().any(|q| q.parent.as_ref().is_some_and(|r| Some(r.name) == placement.name)),
                        !index.instances_of(&subject).is_empty(),
                    ];
                    match steps.iter().position(|ok| !ok) {
                        Some(k) => counts[k] += 1,
                        None => {
                            if sample.len() < 3 {
                                let drawn = index.instances_of(&subject).iter().map(|&i| base.instances[i as usize].transform).collect::<Vec<_>>();
                                sample.push(format!("{}: placed {:?} drawn {drawn:?}", subject.label(), placement_transform_of(game, placement)));
                            }
                        }
                    }
                }
                panic!("{scenario}: no root placement of the scenario's own to move; refused by [editable, parent, row, children, drawn] {counts:?} of {}; transform misses: {sample:#?}", level.objects.len())
            };
            let loaded_placement = &placements[candidate as usize];
            let subject = SubjectRef::of_placement(loaded_placement);
            let r = row(game, SubjectBlockId::Object(loaded_placement.kind)).expect("a row");
            let element = ElementIndex::new(&[loaded_placement.block_index]);
            // Edits go to the placement's own tag (the scenario's copy stays as loaded).
            let (tag, role) = edit_target(level, loaded_placement).expect("an editable placement");
            let original = match tag {
                EditTag::Scenario => original,
                EditTag::Merged { group, path } => {
                    let provider = crate::core::source::store::loose_tags(&kit.tags, game, &kit.definitions);
                    let resource = provider.read_tag(&group, &path).unwrap_or_else(|e| panic!("{path} reads: {e:?}"));
                    println!("{scenario}: the placement lives in {path}.{group}");
                    kit.target = (group, path);
                    resource
                }
            };
            let paths = subject_paths(game, SubjectBlockId::Object(loaded_placement.kind), role).expect("its paths");
            let position_path = paths.field_path(&element, r.position.expect("a position"));
            let p = loaded_placement.position;
            let input = format!("{}, {}, {}", p.x + 2.0, p.y, p.z);
            println!("{scenario}: moving {} ({position_path}) by 2 wu, {} instances", subject.label(), index.instances_of(&subject).len());

            // The Tag Fields edit path.
            let mut doc = TagDocument::clean(original.clone());
            edit(&mut doc, &position_path, input.clone(), game);
            assert_eq!(live.sync(&loaded, (1, 2), &creation, || Some(kit.provider(doc.tag())), None), SyncResponse::Patched { subjects: 1 });
            let patch = Arc::clone(live.patch(&loaded).expect("a patch"));
            let moved = &patch.placements[candidate as usize];
            assert!((moved.position.x - (p.x + 2.0)).abs() < 1e-4, "{scenario}: the patch reads the moved position");
            let delta = placement_delta(game, loaded_placement, moved);
            let own: std::collections::HashSet<u32> = index.instances_of(&subject).iter().copied().collect();
            let (mut roots, mut followers) = (0, 0);
            for (i, (now, was)) in patch.scene.instances.iter().zip(&base.instances).enumerate() {
                if own.contains(&(i as u32)) {
                    assert!(near(&now.transform, &compose(&delta, &was.transform), 1e-4), "{scenario}: instance {i} moved with its object");
                    if near(&was.transform, &placement_transform_of(game, loaded_placement), 1e-3) {
                        assert!(near(&now.transform, &placement_transform_of(game, moved), 1e-3), "{scenario}: its root sits at the new placement");
                        roots += 1;
                    }
                } else if now.transform != was.transform && matches!(was.pick.decode(), Picked::Other(..)) {
                    // Its shadow, lights and flares go with it, each checked
                    // by its own tests (`render_scene_followers`).
                    followers += 1;
                } else {
                    assert_eq!(now.transform, was.transform, "{scenario}: instance {i} is not the object's and must not move");
                    assert_eq!(now.mesh, was.mesh);
                }
            }
            assert!(roots > 0);
            println!("{scenario}: {followers} instances followed it");
            // The object draws with the instances it had. What its lights and
            // shadow newly reach may add copies for their own stages.
            let added = base.instances.len() as u32..patch.scene.instances.len() as u32;
            assert!(patch.touched.iter().all(|i| !added.contains(i)), "{scenario}: a move appends nothing of the object's own");
            assert_eq!(live.index(&loaded).position_of(&subject), Some(moved.position.to_array()));
            println!("{scenario}: {} instances moved ({roots} at the placement), {} others unchanged", own.len(), base.instances.len() - own.len());

            // Every cluster drawn: the fix-up gives the moved instances as a
            // cull of the patched scene does.
            let target = Aabb { min: moved.position.to_array().map(|v| v - 3.0), max: moved.position.to_array().map(|v| v + 3.0) };
            let view = aim_at_bounds(&target).view([640, 400]);
            let mut walked = VisibleLevel { visible: cull(base, &view, None), clusters: Vec::new(), start: None, overflowed: false };
            live.fix_visible(&loaded, &mut walked, &view, true);
            let culled = cull(&patch.scene, &view, None);
            let pick = |set: &[(u32, f32)]| {
                let mut out: Vec<u32> = set.iter().map(|&(i, _)| i).filter(|i| own.contains(i)).collect();
                out.sort_unstable();
                out
            };
            assert_eq!(pick(&walked.visible.instances), pick(&culled.instances), "{scenario}: the fix-up agrees with a cull of the patched scene");
            assert!(!pick(&culled.instances).is_empty(), "{scenario}: the view looks at the moved object");

            // The same edit made on the tag directly: the same patch.
            let mut direct = original.clone();
            apply_field_edit_in_game(&mut direct, &position_path, &input, Some(game)).expect("the direct edit");
            let mut other = LiveSync::default();
            other.load_started(Some((2, 0)));
            other.adopt(loaded.id);
            assert_eq!(other.sync(&loaded, (2, 1), &creation, || Some(kit.provider(&direct)), None), SyncResponse::Patched { subjects: 1 });
            let again = other.patch(&loaded).expect("a patch");
            assert!(again.scene.instances.iter().zip(&patch.scene.instances).all(|(a, b)| a.transform == b.transform), "{scenario}: the same field, the same patch");

            // Undo: back to the loaded transforms, the patch dropped.
            doc.journal.end_edit_window();
            let (state, _) = doc.journal_undo().expect("an undo step");
            let StepState::Tag(before) = state else { panic!("held as a tag") };
            doc.replace_shared(before);
            assert_eq!(live.sync(&loaded, (1, 3), &creation, || Some(kit.provider(doc.tag())), None), SyncResponse::Patched { subjects: 0 });
            assert!(live.frame_scene(&loaded).is_none(), "{scenario}: the level's own scene draws again");
            assert!(live.patch(&loaded).is_none());

            // A palette change: another entry with another type.
            let palette = r.palette.expect("a palette");
            let type_path = paths.field_path(&element, palette.index);
            let entries = original.root().field(palette.block).and_then(|f| f.as_block().map(|b| b.len())).unwrap_or(0);
            let mut retyped = None;
            for k in 0..entries {
                let mut tag = original.clone();
                if apply_field_edit_in_game(&mut tag, &type_path, &k.to_string(), Some(game)).is_err() {
                    continue;
                }
                let provider = kit.provider(&tag);
                let Ok(model) = read_document_model(&provider, scenario) else { continue };
                let definition = model.placements.iter().find(|q| SubjectRef::of_placement(q) == subject).and_then(|q| q.definition.clone());
                if definition.is_some() && definition != loaded_placement.definition {
                    retyped = Some(tag);
                    break;
                }
            }
            let Some(retyped) = retyped else {
                println!("{scenario}: its palette has no other type; palette case not run");
                return;
            };
            let mut builder = object_builder(&loaded);
            let has_builder = builder.is_some();
            let response = live.sync(&loaded, (1, 4), &creation, || Some(kit.provider(&retyped)), builder.as_deref_mut());
            match has_builder {
                true => {
                    assert_eq!(response, SyncResponse::Patched { subjects: 1 }, "{scenario}: a builder rebuilds the object");
                    let patch = live.patch(&loaded).expect("a patch");
                    assert!(own.iter().all(|&i| patch.scene.instances[i as usize].tags == DrawableTags(0)), "{scenario}: the old instances are retired");
                    assert!(!patch.touched.is_empty() && patch.touched.iter().all(|&i| i as usize >= base.instances.len()), "{scenario}: the new ones are appended");
                    let first_new_mesh = base.meshes.len() as u32;
                    assert!(patch.touched.iter().any(|&i| patch.scene.instances[i as usize].mesh.0 >= first_new_mesh), "{scenario}: the instance mesh changed");
                }
                false => match response {
                    SyncResponse::Reload { why } => {
                        assert!(why.contains("builder") || why.contains("created"), "{scenario}: {why}");
                        println!("{scenario}: palette change → reload: {why}");
                    }
                    other => panic!("{scenario}: a palette change with no builder must reload, not {other:?}"),
                },
            }
        }

        #[test]
        fn a10_follows_the_document() {
            gate(GameId::HaloCe, "BLAM_TEST_HCEEK", "levels\\a10\\a10");
        }

        #[test]
        fn high_charity_follows_the_document() {
            gate(GameId::Halo2, "BLAM_TEST_H2EK", "scenarios\\solo\\07a_highcharity\\07a_highcharity");
        }

        #[test]
        fn guardian_follows_the_document() {
            gate(GameId::Halo3, "BLAM_TEST_H3EK", "levels\\multi\\guardian\\guardian");
        }

        #[test]
        fn sc100_follows_the_document() {
            gate(GameId::Halo3Odst, "BLAM_TEST_ODSTEK", "levels\\atlas\\sc100\\sc100");
        }

        #[test]
        fn sc130_replays_observed_edits_during_an_odst_fallback_load() {
            use blam_render::main::main_game::load_level_through_refresh;
            use blam_sim::objects::object_placement::ObjectType;
            use blam_sim::scenario::scenario_edit::placement_paths;
            use blam_sim::scenario::scenario_zone_sets::BspSelection;
            use blam_tags::TagFieldData;
            use std::sync::atomic::AtomicBool;

            let game = GameId::Halo3Odst;
            let tags = crate::core::test_kits::kit_tags(game);
            let scenario = r"levels\atlas\sc130\sc130";
            let resource_path = r"levels\atlas\sc130\resources\sc130";
            let group = "scenario_effect_scenery_resource";
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_ODSTEK", &file);
                return;
            }
            let definitions = crate::core::bundled::locate_definitions_root();
            let provider = || crate::core::source::store::loose_tags(&tags, game, &definitions);
            let root = provider().read_tag("scenario", scenario).unwrap();
            let mut resource = provider().read_tag(group, resource_path).unwrap();
            let paths = placement_paths(resource.root().definition(), game, ObjectType::EffectScenery, TagRole::Resource(group)).unwrap();
            let request = LevelRequest {
                host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: tags.clone(),
                kit_root: None,
                game,
                definitions_root: definitions.clone(),
                scenario: scenario.into(),
                document: None,
                selection: Some(BspSelection::ZoneSet(0)),
            };
            let options = CreationOptions::default();
            let loaded = load_level(request.clone()).unwrap();
            let model = &loaded.level.scenario;
            let source = model.merges.sources.iter().position(|s| s.group == group && s.path == resource_path).unwrap() as u16;
            let placement = |row| model.placements.iter().position(|p| {
                p.source == PlacementSource::Merged(source) && p.kind == ObjectType::EffectScenery && p.block_index == row
            }).unwrap();
            let (waterfall, smoke, neighbor) = (placement(0), placement(2), placement(3));
            let original = model.placements[waterfall].position;
            let inside = model.placements[neighbor].position;
            let smoke_origin = model.placements[smoke].position;
            assert_ne!(original, inside);
            let set_position = |tag: &mut TagFile, row, point| {
                tag.root_mut().field_path_mut(&paths.field_path(row, paths.position)).unwrap().set(TagFieldData::RealPoint3d(point)).unwrap();
            };

            let mut live = LiveSync::default();
            live.load_started(Some((1, 0)));
            live.adopt_loaded(&loaded);
            set_position(&mut resource, 2, inside);
            let first_provider = || provider().with_document("scenario", scenario, root.clone()).with_document(group, resource_path, resource.clone());
            assert!(matches!(live.sync(&loaded, (1, 1), &options, || Some(first_provider()), None), SyncResponse::Reload { .. }));
            let first_refresh = live.placement_refresh(&loaded).unwrap();
            let first_documents = first_provider();
            live.begin_reload(loaded.id, (1, 1), None, LevelClock::default());

            // The worker is held at the first revision while three more arrive.
            let outside = RealPoint3d { x: 100_000.0, y: 100_000.0, z: 100_000.0 };
            for (revision, row, point) in [(2, 0, inside), (3, 0, outside), (4, 3, smoke_origin)] {
                set_position(&mut resource, row, point);
                let merged = [crate::app::model_preview::next::editor::edit::MergedDocument {
                    source: Some(source), group: group.into(), path: resource_path.into(), key: resource_path.into(), tag: &resource,
                    revision: (2, revision), layout: Default::default(),
                }];
                live.observe_revision(&loaded, (1, revision), (1, 0), &root, &merged);
                live.observe_revision(&loaded, (1, revision), (1, 0), &root, &merged);
            }
            assert_eq!(live.queued.len(), 3);
            assert!(Arc::ptr_eq(&live.queued[0].scenario, &live.queued[2].scenario));

            let reload = |tags, refresh: &OdstPlacementRefresh| {
                load_level_through_refresh(request.clone(), &options, &AtomicBool::new(false), tags, true, Some(refresh)).unwrap()
            };
            let mut loaded = reload(first_documents, &first_refresh);
            live.adopt_loaded(&loaded);
            assert_eq!(loaded.level.scenario.placements[waterfall].position, original);
            for revision in 2..=4 {
                let queued = live.pop_revision().unwrap();
                assert_eq!(queued.stamp, (1, revision));
                let response = live.sync(&loaded, queued.stamp, &options, || Some(queued.provider(provider(), scenario)), None);
                if revision == 3 {
                    assert!(matches!(response, SyncResponse::Unchanged | SyncResponse::Overlays), "{response:?}");
                } else {
                    assert!(matches!(response, SyncResponse::Reload { .. }), "{response:?}");
                    let refresh = live.placement_refresh(&loaded).unwrap();
                    live.begin_reload(loaded.id, queued.stamp, None, LevelClock::default());
                    loaded = reload(queued.provider(provider(), scenario), &refresh);
                    live.adopt_loaded(&loaded);
                }
                assert_eq!(loaded.level.scenario.placements[waterfall].position, inside);
                assert!(loaded.level.objects.iter().any(|object| object.placement as usize == waterfall));
            }
            assert!(!live.has_queued_revisions());
            live.begin_reload(loaded.id, (1, 5), None, LevelClock::default());
            live.observe_revision(&loaded, (1, 6), (1, 6), &root, &[]);
            assert!(live.has_queued_revisions());
            live.load_started(Some((1, 6))); // A zone selection supersedes the edit job.
            assert!(!live.has_queued_revisions());
            assert!(live.document_replaced((2, 0)));
            live.load_started(Some((2, 0)));
            live.observe_revision(&loaded, (2, 1), (2, 1), &root, &[]);
            assert!(!live.has_queued_revisions(), "a reset is a fresh load, not an edit replay");
        }

        #[test]
        fn sc130_replays_resource_commits_while_its_tab_is_hidden() {
            sc130_replays_resource_commits(false);
        }

        #[test]
        fn sc130_replays_resource_commits_during_initial_load() {
            sc130_replays_resource_commits(true);
        }

        fn sc130_replays_resource_commits(initial: bool) {
            use blam_render::main::main_game::load_level_through_refresh;
            use blam_sim::scenario::scenario_edit::placement_paths;
            use blam_sim::scenario::scenario_zone_sets::BspSelection;
            use crate::app::editor::shader::OpenDocuments;
            use crate::app::model_preview::next::editor::edit::{level_stamp, merged_documents};
            use crate::app::model_preview::next::host::{panel::LevelView, state::with_tab_state};
            use crate::app::model_preview::next::level::load::load_level_cancellable_with;
            use crate::core::document::apply::UndoStep;
            use crate::core::source::{LoadedSourceData, TagSource, path_spelled_on_disk};
            use crate::core::tag_key::file_entry_key;
            use std::sync::atomic::AtomicBool;

            let game = GameId::Halo3Odst;
            let tags = crate::core::test_kits::kit_tags(game);
            let scenario = r"levels\atlas\sc130\sc130";
            let resource_path = r"levels\atlas\sc130\resources\sc130";
            let group = "scenario_effect_scenery_resource";
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_ODSTEK", &file);
                return;
            }
            let definitions = crate::core::bundled::locate_definitions_root();
            let provider = || crate::core::source::store::loose_tags(&tags, game, &definitions);
            let root = provider().read_tag("scenario", scenario).unwrap();
            let resource = provider().read_tag(group, resource_path).unwrap();
            let paths = placement_paths(resource.root().definition(), game, ObjectType::EffectScenery, TagRole::Resource(group)).unwrap();
            let field = paths.field_path(0, paths.position);
            let request = LevelRequest {
                host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: tags.clone(),
                kit_root: None,
                game,
                definitions_root: definitions.clone(),
                scenario: scenario.into(),
                document: Some(root.clone()),
                selection: Some(BspSelection::ZoneSet(0)),
            };
            let loaded = load_level(request.clone()).unwrap();
            let model = &loaded.level.scenario;
            let source = model.merges.sources.iter().position(|s| s.group == group && s.path == resource_path).unwrap() as u16;
            let placement = |row| model.placements.iter().position(|p| {
                p.source == PlacementSource::Merged(source) && p.kind == ObjectType::EffectScenery && p.block_index == row
            }).unwrap();
            let waterfall = placement(0);
            let inside = model.placements[placement(3)].position;
            assert_ne!(model.placements[waterfall].position, inside);

            let mut app = crate::app::Baboon::for_test();
            let scenario_key = file_entry_key(&path_spelled_on_disk(&tags, &file));
            let resource_file = blam_tags::paths::resolve_tag_path(&tags, resource_path, group);
            let resource_key = file_entry_key(&path_spelled_on_disk(&tags, &resource_file));
            let kit = &mut app.model.kits[0];
            kit.source = Some(LoadedSourceData {
                game: Some(game),
                ..LoadedSourceData::for_test(TagSource::LooseFolder {
                    root: tags.clone(), game: Some(game), definitions_root: definitions.clone(),
                }, Vec::new())
            });
            let root = TagDocument::clean(root);
            let scenario_revision = (root.id, root.dirty.revision());
            kit.parsed_tags.insert(scenario_key.clone(), root);
            kit.parsed_tags.insert(resource_key.clone(), TagDocument::clean(resource));
            let open = OpenDocuments { documents: &kit.parsed_tags, root: &tags };
            let merged = merged_documents(Some(&open), Some(&loaded));
            assert!(merged.iter().any(|doc| doc.key == resource_key));
            let initial_stamp = level_stamp(scenario_revision, &merged);
            app.kit_and_view(0).open_tag_pane(&scenario_key);
            let view = with_tab_state::<LevelView, _>(&app.egui_ctx, &scenario_key, |view| view.clone());
            let initial_documents = {
                let mut view = view.0.lock().unwrap();
                if initial {
                    let kit = &app.model.kits[0];
                    let open = OpenDocuments { documents: &kit.parsed_tags, root: &tags };
                    let documents = view.live.initial_load_started(
                        Some(scenario_revision), Some(scenario_revision), Some(&open), kit.parsed_tags[&scenario_key].tag(), game,
                    );
                    assert!(documents.iter().any(|(kind, path, _)| kind == group && path == resource_path));
                    Some(documents)
                } else {
                    view.live.load_started(Some(initial_stamp));
                    view.live.adopt_loaded(&loaded);
                    view.loaded = Some(Arc::clone(&loaded));
                    None
                }
            };
            app.kit_and_view(0).open_tag_pane(&resource_key);
            assert_eq!(app.model.kits[0].selected_key.as_deref(), Some(resource_key.as_str()));

            // The two commits arrive without any scenario draw or fallback
            // worker between them, and share one typing undo step.
            let outside = RealPoint3d { x: 100_000.0, y: 100_000.0, z: 100_000.0 };
            let commit = |app: &mut crate::app::Baboon, point: RealPoint3d| {
                let ops = DeferredOps {
                    pending: vec![PendingFieldEdit { path: field.clone(), input: format!("{}, {}, {}", point.x, point.y, point.z) }],
                    ..DeferredOps::default()
                };
                let applied = app.apply_doc_ops(0, &resource_key, "Move", ops, UndoStep::Coalesce).unwrap();
                assert!(applied.outcomes.iter().all(|outcome| outcome.result.is_ok()), "{:?}", applied.status);
            };
            for point in [inside, outside] {
                commit(&mut app, point);
            }
            assert_eq!(app.model.kits[0].parsed_tags[&resource_key].journal.stacks().0.len(), 1);

            {
                let mut view = view.0.lock().unwrap();
                let live = &mut view.live;
                let options = CreationOptions::default();
                let cancel = AtomicBool::new(false);
                assert_eq!(live.queued.len(), 2, "both commits must be captured before drawing or adopting");
                let loaded = if let Some(documents) = initial_documents {
                    let first = load_level_cancellable_with(request.clone(), &options, &cancel, documents, None).unwrap();
                    live.adopt_loaded(&first);
                    assert_eq!(live.loaded_document(first.id), Some(initial_stamp));
                    first
                } else {
                    Arc::clone(&loaded)
                };
                let kit = &app.model.kits[0];
                let open = OpenDocuments { documents: &kit.parsed_tags, root: &tags };
                let merged = merged_documents(Some(&open), Some(&loaded));
                let current = level_stamp(scenario_revision, &merged);
                live.observe_revision(&loaded, current, scenario_revision, kit.parsed_tags[&scenario_key].tag(), &merged);
                assert_eq!(live.queued.len(), 2, "the first draw must not add a duplicate");
                let valid = live.pop_revision().unwrap();
                assert_ne!(valid.stamp, current);
                assert!(matches!(live.sync(&loaded, valid.stamp, &options, || Some(valid.provider(provider(), scenario)), None), SyncResponse::Reload { .. }));
                let refresh = live.placement_refresh(&loaded).unwrap();
                live.begin_reload(loaded.id, valid.stamp, None, LevelClock::default());
                let reloaded = load_level_through_refresh(request, &options, &cancel, valid.provider(provider(), scenario), true, Some(&refresh)).unwrap();
                live.adopt_loaded(&reloaded);
                let invalid = live.pop_revision().unwrap();
                assert_eq!(invalid.stamp, current);
                let response = live.sync(&reloaded, invalid.stamp, &options, || Some(invalid.provider(provider(), scenario)), None);
                assert!(matches!(response, SyncResponse::Unchanged | SyncResponse::Overlays), "{response:?}");
                assert_eq!(reloaded.level.scenario.placements[waterfall].position, inside);
                assert!(reloaded.level.objects.iter().any(|object| object.placement as usize == waterfall));
                assert!(!live.has_queued_revisions());
                view.loaded = Some(reloaded);
            }

            app.undo_current_tag();
            app.redo_current_tag();
            {
                let view = view.0.lock().unwrap();
                let revisions: Vec<_> = view.live.queued.iter().map(|revision| {
                    let resource = revision.resources.iter().find(|resource| resource.version.group == group && resource.version.path == resource_path).unwrap();
                    resource.tag.root().field_path(&field).unwrap().value().unwrap()
                }).collect();
                assert!(matches!(revisions.as_slice(), [blam_tags::TagFieldData::RealPoint3d(undo), blam_tags::TagFieldData::RealPoint3d(redo)]
                    if *undo == model.placements[waterfall].position && *redo == outside));
            }

            if initial {
                use crate::app::model_preview::next::host::state::free_tab;

                let root = TagDocument::clean(provider().read_tag("scenario", scenario).unwrap());
                let replacement = (root.id, root.dirty.revision());
                app.model.kits[0].parsed_tags.insert(scenario_key.clone(), root);
                commit(&mut app, inside);
                assert_eq!(view.0.lock().unwrap().live.queued.len(), 2, "an older level must not capture the replacement's commits");
                let start_replacement = |app: &crate::app::Baboon| {
                    let kit = &app.model.kits[0];
                    let open = OpenDocuments { documents: &kit.parsed_tags, root: &tags };
                    view.0.lock().unwrap().live.initial_load_started(
                        Some(replacement), Some(replacement), Some(&open), kit.parsed_tags[&scenario_key].tag(), game,
                    );
                };
                start_replacement(&app);
                commit(&mut app, outside);
                {
                    let mut view = view.0.lock().unwrap();
                    assert_eq!(view.live.queued.len(), 1);
                    let old_level = view.loaded.as_ref().unwrap().id;
                    view.live.load_failed(Some(old_level));
                    assert!(!view.live.has_queued_revisions());
                }
                commit(&mut app, inside);
                assert!(!view.0.lock().unwrap().live.has_queued_revisions(), "a failed replacement is no longer in flight");

                start_replacement(&app);
                app.kit_and_view(0).close_tag_pane(&scenario_key);
                assert!(free_tab(&app.egui_ctx, &scenario_key));
                commit(&mut app, outside);
                assert!(!view.0.lock().unwrap().live.has_queued_revisions(), "a closed preview does not capture commits");
            }
        }

        #[test]
        fn m60_follows_the_document() {
            gate(GameId::HaloReach, "BLAM_TEST_HREK", "levels\\solo\\m60\\m60");
        }

        #[test]
        fn warhouse_follows_the_document() {
            gate(GameId::Halo4, "BLAM_TEST_H4EK", "levels\\multi\\ca_warhouse\\ca_warhouse");
        }
    }
}
