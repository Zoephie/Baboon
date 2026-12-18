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
//! The objects-layer rebuild of PLAN §3.4 (an element added or removed) is
//! the fallback reload until every game has a single-object builder: pick
//! ids are the creation order, so an added or removed object renumbers every
//! object after it.
//!
//! **The fallback reload** keeps the camera and the level clock
//! ([`LiveSync::begin_reload`] / [`LiveSync::adopt`]); the selection is the
//! tab's editor state, which no load touches.
//!
//! **Drag preview.** [`LiveSync::set_override`] holds a pose per subject
//! while a gizmo drag is in flight; [`LiveSync::frame_scene`] draws them on
//! a copy and [`LiveSync::fix_visible`] keeps them in the visible set. They
//! stay until the gizmo drops them (Esc, or its commit settled:
//! [`LiveSync::settle_overrides`]), not when the stamp moves: the stamp also
//! moves when a resource tag the commit waits for opens, a frame or more
//! before the commit lands, and dropping the preview then drew the object
//! back at its old place until the commit's patch came (round 16).

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::objects::object_placement::CreationOptions;
use blam_sim::scenario::scenario::Placement;
use blam_sim::scenario::scenario_edit_sync::same_debug;
use blam_sim::scenario::scenario_subjects::{SubjectTable, read_subjects_merged};
use blam_sim::tag_files::BackendTags;

use blam_render::render::render_picking_placements::PlacementIndex;
use blam_sim::scenario::scenario_subjects::SubjectRef;
use {blam_sim::camera::flying_camera::FlyingCamera, blam_sim::render::render_view::View};
use blam_render::render::render_layer_filter::{LayerFilter, LevelLayers};
use blam_render::render::render::LevelClock;
use blam_render::render::render_visibility::VisibleLevel;
use blam_render::main::main_game::LoadedLevel;
use blam_render::render::render_scene_patch::{ObjectBuilder, PlacementPose, fix_visible, object_placements, override_scene, patch_level};
use blam_sim::scenario::scenario_edit_sync::{plan_sync, read_document_model};
use blam_render::render::render_scene::Scene;

/// A document's `(id, edit revision)`: `FieldEditContext::document_revision`.
pub type DocumentStamp = (u64, u64);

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
    touched: Vec<u32>,
}

/// One tab's live sync: in `LevelViewInner::live`.
#[derive(Default)]
pub struct LiveSync {
    /// The level and the document stamp the view reflects.
    reflected: Option<(u64, DocumentStamp)>,
    /// The stamp the load in flight was started from.
    loading: Option<DocumentStamp>,
    reloading: Option<Reloading>,
    carry: Option<Carry>,
    base: Option<Base>,
    patch: Option<Arc<LivePatch>>,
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
    /// A load of the document as it stands at `stamp` started (the tab's
    /// first, or a zone-set change): the level it brings reflects `stamp`.
    pub fn load_started(&mut self, stamp: Option<DocumentStamp>) {
        self.loading = stamp;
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
        self.base = None;
        self.subjects = None;
        self.drag = None;
        self.overrides.clear();
        self.generation = self.generation.wrapping_add(1);
        self.reflected = self.loading.take().map(|stamp| (level, stamp));
        self.carry.take().map(|carry| (carry.camera, carry.clock))
    }

    /// A load failed; the view keeps `level` (if it has one) at the stamp
    /// the reload was asked for, so it is not asked again every frame.
    pub fn load_failed(&mut self, level: Option<u64>) {
        let stamp = self.loading.take();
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
                by_placement: Arc::new(object_placements(&loaded.level, &loaded.scene)),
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
        let overlays = self.refresh_subjects(loaded, &provider, &mut step);
        let plan = plan_sync(level, &document, creation);
        self.timings.extend(plan.timings.iter().copied());
        step(&mut self.timings, "plan_sync (all)");
        if let Some(why) = plan.reload {
            return SyncResponse::Reload { why };
        }
        if plan.changes.is_empty() {
            if self.patch.take().is_some() {
                return SyncResponse::Patched { subjects: 0 };
            }
            return if overlays { SyncResponse::Overlays } else { SyncResponse::Unchanged };
        }
        let (index, by_placement) = self.base(loaded);
        step(&mut self.timings, "base index (once a level)");
        let patched = patch_level(loaded, &index, &by_placement, &plan.changes, &plan.created, builder);
        if let Ok(patched) = &patched {
            self.timings.extend(patched.timings.iter().copied());
        }
        step(&mut self.timings, "patch_level (all)");
        match patched {
            Ok(patched) => {
                self.notes.extend(patched.notes);
                let subjects = plan.changes.len();
                let deleted = plan.changes.iter().filter(|c| matches!(c.kind, blam_sim::scenario::scenario_edit_sync::PatchKind::Retire)).map(|c| c.placement).collect();
                self.patch = Some(Arc::new(LivePatch {
                    level: loaded.id,
                    scene: Arc::new(patched.scene),
                    index: Arc::new(patched.index),
                    placements: patched.placements,
                    touched: patched.touched,
                    retired: patched.retired,
                    clusters: patched.clusters,
                    deleted,
                }));
                SyncResponse::Patched { subjects }
            }
            Err(why) => SyncResponse::Reload { why },
        }
    }

    /// Re-read the merged subject table; whether it changed from the one
    /// shown. `step` records the read's and the comparison's time.
    fn refresh_subjects(
        &mut self,
        loaded: &LoadedLevel,
        provider: &BackendTags,
        step: &mut impl FnMut(&mut Vec<(&'static str, std::time::Duration)>, &'static str),
    ) -> bool {
        let read = read_subjects_merged(provider, &loaded.level.scenario.path);
        step(&mut self.timings, "subjects read");
        let Ok(table) = read else { return false };
        let shown = self.subjects(loaded);
        let same = shown.as_deref().is_some_and(|shown| same_subjects(shown, &table));
        step(&mut self.timings, "subjects compared");
        if same {
            return false;
        }
        self.subjects = Some((loaded.id, Arc::new(table)));
        true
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
    pub fn frame_scene(&mut self, loaded: &LoadedLevel) -> Option<Arc<Scene>> {
        let patch = self.patch(loaded).cloned();
        if self.overrides.is_empty() {
            return patch.map(|p| Arc::clone(&p.scene));
        }
        if let Some(drag) = &self.drag
            && drag.level == loaded.id
            && drag.generation == self.generation
        {
            return Some(Arc::clone(&drag.scene));
        }
        let (index, _) = self.base(loaded);
        let game = loaded.level.scenario.game;
        let (scene, touched) = match &patch {
            Some(p) => override_scene(game, &p.scene, &p.index, &p.placements, &self.overrides),
            None => override_scene(game, &loaded.scene.scene, &index, &loaded.level.scenario.placements, &self.overrides),
        };
        let scene = Arc::new(scene);
        self.drag = Some(DragFrame { level: loaded.id, generation: self.generation, scene: Arc::clone(&scene), touched });
        Some(scene)
    }

    /// Correct a walk of the loaded scene for what [`Self::frame_scene`]
    /// draws (call it after `frame_scene`, before the hierarchy's and the
    /// object filters): the patch's moved, appended and retired instances
    /// by their clusters, the drag's by the frustum, then `layers` again over
    /// what came back.
    pub fn fix_visible(&self, loaded: &LoadedLevel, visible: &mut VisibleLevel, view: &View, all_clusters: bool, layers: LevelLayers) {
        let patch = self.patch(loaded);
        let drag = self.drag.as_ref().filter(|d| d.level == loaded.id && d.generation == self.generation && !self.overrides.is_empty());
        if let Some(p) = patch {
            fix_visible(&p.scene, visible, view, &p.touched, &p.retired, Some(&p.clusters), all_clusters);
        }
        if let Some(d) = drag {
            fix_visible(&d.scene, visible, view, &d.touched, &[], None, all_clusters);
        }
        let drawn = drag.map(|d| &d.scene).or(patch.map(|p| &p.scene));
        if let Some(scene) = drawn {
            LayerFilter::new(&loaded.scene, layers).filter_visible(scene, &mut visible.visible);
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
            let mut roots = 0;
            for (i, (now, was)) in patch.scene.instances.iter().zip(&base.instances).enumerate() {
                if own.contains(&(i as u32)) {
                    assert!(near(&now.transform, &compose(&delta, &was.transform), 1e-4), "{scenario}: instance {i} moved with its object");
                    if near(&was.transform, &placement_transform_of(game, loaded_placement), 1e-3) {
                        assert!(near(&now.transform, &placement_transform_of(game, moved), 1e-3), "{scenario}: its root sits at the new placement");
                        roots += 1;
                    }
                } else {
                    assert_eq!(now.transform, was.transform, "{scenario}: instance {i} is not the object's and must not move");
                    assert_eq!(now.mesh, was.mesh);
                }
            }
            assert!(roots > 0);
            assert_eq!(patch.scene.instances.len(), base.instances.len(), "a move appends nothing");
            assert_eq!(live.index(&loaded).position_of(&subject), Some(moved.position.to_array()));
            println!("{scenario}: {} instances moved ({roots} at the placement), {} others unchanged", own.len(), base.instances.len() - own.len());

            // Every cluster drawn: the fix-up gives the moved instances as a
            // cull of the patched scene does.
            let target = Aabb { min: moved.position.to_array().map(|v| v - 3.0), max: moved.position.to_array().map(|v| v + 3.0) };
            let view = aim_at_bounds(&target).view([640, 400]);
            let mut walked = VisibleLevel { visible: cull(base, &view, None), clusters: Vec::new(), start: None, overflowed: false };
            live.fix_visible(&loaded, &mut walked, &view, true, LevelLayers::default());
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
        fn m60_follows_the_document() {
            gate(GameId::HaloReach, "BLAM_TEST_HREK", "levels\\solo\\m60\\m60");
        }

        #[test]
        fn warhouse_follows_the_document() {
            gate(GameId::Halo4, "BLAM_TEST_H4EK", "levels\\multi\\ca_warhouse\\ca_warhouse");
        }
    }
}
