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

use blam_sim::objects::object_placement::{CreatedObject, CreationOptions, object_placement_attach, objects_create_from_scenario};
use blam_sim::scenario::scenario::{Placement, ScenarioModel, scenario_load};
use blam_sim::scenario::scenario_constants::{BspIndex, LevelFamily};
use blam_sim::scenario::scenario_subjects::{SubjectTable, read_subjects_merged};
use blam_sim::scenario::scenario_zone_sets::{ZoneSetMode, scenario_postprocess_zone_sets};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::{TagProvider, TagRef};

use super::placement_index::PlacementIndex;
use super::subjects::SubjectRef;
use crate::app::model_preview::next::camera::{FreeCamera, View};
use crate::app::model_preview::next::host::layers::{LayerFilter, LevelLayers};
use crate::app::model_preview::next::level::debug_frame::{LevelClock, VisibleLevel};
use crate::app::model_preview::next::level::load::LoadedLevel;
use crate::app::model_preview::next::level::object_patch::{
    ObjectBuilder, PatchKind, PlacedChange, PlacementPose, fix_visible, object_placements, override_scene, patch_level,
};
use crate::app::model_preview::next::scene::Scene;

/// A document's `(id, edit revision)`: `FieldEditContext::document_revision`.
pub type DocumentStamp = (u64, u64);

/// The scenario as `level_load` starts from it: `scenario_load` (resources
/// or child scenarios merged) and the editor's zone-set postprocess.
pub fn read_document_model(provider: &mut dyn TagProvider, scenario: &str) -> Result<ScenarioModel, String> {
    let mut model = scenario_load(provider, scenario).map_err(|error| format!("{error:?}"))?;
    scenario_postprocess_zone_sets(&mut model, ZoneSetMode::Editor);
    Ok(model)
}

/// How one placement's change shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeClass {
    Same,
    /// Nothing drawn changes; `name` when the object name did.
    Metadata { name: bool },
    Transform,
    /// The scale (and maybe the position or rotation), nothing else:
    /// [`scale_patches_as_a_transform`] says how it shows.
    Scale,
    /// What changed, for the log.
    Rebuild(&'static str),
    /// Why it needs a reload.
    Reload(&'static str),
}

/// A field compared by its debug text: for the engine's value types without
/// `PartialEq`.
fn same_debug<T: std::fmt::Debug>(a: &T, b: &T) -> bool {
    format!("{a:?}") == format!("{b:?}")
}

/// How the change from `loaded` to `document` (one subject's two values)
/// shows. What the load computes and a document read does not (the attach
/// pass's `stored_can_attach`, the definition's `bounds`) is not compared.
pub fn classify_placement(loaded: &Placement, document: &Placement) -> ChangeClass {
    if !same_debug(&loaded.parent, &document.parent) {
        return ChangeClass::Reload("its parent changed");
    }
    let rebuild = if loaded.definition != document.definition {
        Some("type")
    } else if loaded.variant != document.variant {
        Some("variant")
    } else if loaded.change_colors != document.change_colors {
        Some("change colours")
    } else if !same_debug(&loaded.device, &document.device) {
        Some("device")
    } else if loaded.flags != document.flags {
        Some("flags")
    } else {
        None
    };
    if let Some(what) = rebuild {
        return ChangeClass::Rebuild(what);
    }
    if loaded.scale != document.scale {
        return ChangeClass::Scale;
    }
    if loaded.position != document.position || loaded.rotation != document.rotation {
        return ChangeClass::Transform;
    }
    let name = loaded.name != document.name;
    let metadata = name
        || loaded.editor_folder != document.editor_folder
        || loaded.unique_id != document.unique_id
        || loaded.origin_bsp != document.origin_bsp
        || loaded.id_source != document.id_source
        || loaded.manual_bsps != document.manual_bsps
        || loaded.bsp_policy != document.bsp_policy
        || !same_debug(&loaded.multiplayer, &document.multiplayer);
    if metadata { ChangeClass::Metadata { name } } else { ChangeClass::Same }
}

/// Whether a scale change in `family` patches as a transform: the placement
/// transform carries the scale (`placement_transform`: `frame(axes,
/// position, scale)`), so the object at its new scale is its loaded
/// instances under `T(new) ∘ T(loaded)⁻¹`, its casters, attachments and
/// children with them. Halo 3, ODST, Reach and Halo 4: their object lighting
/// is the load's sample either way (blam-sim's sampler reads the loaded
/// placement), so a rebuild would draw the same, in seconds instead of
/// microseconds. Halo 2's builder samples the object's lighting again
/// (`H2ObjectLighting`), so its scale rebuilds; Halo CE has no scale.
pub fn scale_patches_as_a_transform(family: LevelFamily) -> bool {
    matches!(family, LevelFamily::Halo3 | LevelFamily::Reach | LevelFamily::Halo4)
}

/// The first level field outside the placements that differs between two
/// models of the same scenario, by name.
pub fn level_data_change(loaded: &ScenarioModel, document: &ScenarioModel) -> Option<&'static str> {
    type Read = fn(&ScenarioModel) -> String;
    let fields: [(&'static str, Read); 18] = [
        ("BSP list", |m| format!("{:?}", m.bsps)),
        ("zone sets", |m| format!("{:?}", m.zone_sets)),
        ("zone set PVS", |m| format!("{:?}", m.zone_set_pvs)),
        ("skies", |m| format!("{:?}", m.skies)),
        ("device groups", |m| format!("{:?}", m.device_groups)),
        ("decals", |m| format!("{:?}", m.decals)),
        ("decorators", |m| format!("{:?}", m.decorators)),
        ("light volumes", |m| format!("{:?}", m.light_volumes)),
        ("cubemaps", |m| format!("{:?}", m.cubemaps)),
        ("cluster data", |m| format!("{:?}", m.cluster_data)),
        ("atmosphere palette", |m| format!("{:?}", m.atmosphere_palette)),
        ("camera fx palette", |m| format!("{:?}", m.camera_fx_palette)),
        ("weather palette", |m| format!("{:?}", m.weather_palette)),
        ("cutscene flags", |m| format!("{:?}", m.cutscene_flags)),
        ("structure seams", |m| format!("{:?}", m.structure_seams)),
        ("lightmap", |m| format!("{:?}", m.lightmap)),
        ("global lighting", |m| format!("{:?}", m.global_lighting)),
        ("structure metadata", |m| format!("{:?}", m.structure_meta)),
    ];
    fields.iter().find(|(_, read)| read(loaded) != read(document)).map(|(name, _)| *name)
}

/// What a document asks of the loaded level.
#[derive(Debug, Default)]
pub struct SyncPlan {
    /// The placements to patch or rebuild.
    pub changes: Vec<PlacedChange>,
    /// Placements whose change shows nothing.
    pub metadata: usize,
    /// Why the level must load again; `changes` are then moot.
    pub reload: Option<String>,
    /// The engine's creation over the document (the loaded set, when there
    /// are changes and no reload): what a rebuild's builder is handed.
    pub created: Vec<CreatedObject>,
    /// Wall time per step, in order.
    pub timings: Vec<(&'static str, std::time::Duration)>,
}

/// A placement's label for a reason.
fn label_of(placements: &[Placement], i: u32) -> String {
    placements.get(i as usize).map_or_else(|| format!("placement {i}"), |p| SubjectRef::of_placement(p).label())
}

/// What `document` (a model of the scenario `level` was loaded from) asks
/// of `level`, the tab loading with `creation`.
pub fn plan_sync(level: &Level, document: &ScenarioModel, creation: &CreationOptions) -> SyncPlan {
    let mut plan = SyncPlan::default();
    let mut since = std::time::Instant::now();
    let mut step = |plan: &mut SyncPlan, name: &'static str| {
        plan.timings.push((name, since.elapsed()));
        since = std::time::Instant::now();
    };
    // The load ran the attach pass over its model, which fills the skies'
    // `active on bsps` from the BSPs' clusters (Halo 3); the document is
    // compared after the same pass, so only what the document says counts.
    let mut attached = document.clone();
    object_placement_attach(&mut attached, level.active, &cluster_skies_of(level), &level.collision);
    step(&mut plan, "attach pass");
    let changed = level_data_change(&level.scenario, &attached);
    step(&mut plan, "level fields compared");
    if let Some(field) = changed {
        plan.reload = Some(format!("the scenario's {field} changed"));
        return plan;
    }
    let loaded = &level.scenario.placements;
    let edited = &document.placements;
    let keys = |list: &[Placement]| list.iter().map(SubjectRef::of_placement).collect::<Vec<_>>();
    let (before, after) = (keys(loaded.as_slice()), keys(edited.as_slice()));
    if before != after {
        plan.reload = Some(match (before.iter().find(|s| !after.contains(s)), after.iter().find(|s| !before.contains(s))) {
            (Some(gone), _) => format!("{} was removed", gone.label()),
            (None, Some(new)) => format!("{} was added", new.label()),
            (None, None) => "the placements were reordered".to_owned(),
        });
        return plan;
    }
    let parents = loaded.iter().chain(edited).any(|p| p.parent.is_some());
    for (i, (l, d)) in loaded.iter().zip(edited).enumerate() {
        let i = i as u32;
        match classify_placement(l, d) {
            ChangeClass::Same => {}
            ChangeClass::Metadata { name } => {
                if name && parents {
                    plan.reload = Some(format!("{}'s name changed and objects attach by name", label_of(loaded, i)));
                    return plan;
                }
                plan.metadata += 1;
            }
            ChangeClass::Transform => plan.changes.push(PlacedChange { placement: i, document: d.clone(), kind: PatchKind::Transform }),
            ChangeClass::Scale => {
                let kind = if scale_patches_as_a_transform(level.scenario.family) { PatchKind::Transform } else { PatchKind::Rebuild };
                plan.changes.push(PlacedChange { placement: i, document: d.clone(), kind });
            }
            ChangeClass::Rebuild(_) => plan.changes.push(PlacedChange { placement: i, document: d.clone(), kind: PatchKind::Rebuild }),
            ChangeClass::Reload(why) => {
                plan.reload = Some(format!("{}: {why}", label_of(loaded, i)));
                return plan;
            }
        }
    }
    step(&mut plan, "placements classified");
    if !plan.changes.is_empty() || plan.metadata > 0 {
        let created = creation_change(level, document, creation);
        step(&mut plan, "creation run again");
        match created {
            Ok((created, gone)) => {
                plan.created = created;
                // Sapien deletes an object an edit leaves on no active BSP
                // (`creation_change`): its instances retire.
                for placement in gone {
                    let document = edited[placement as usize].clone();
                    match plan.changes.iter_mut().find(|c| c.placement == placement) {
                        Some(change) => change.kind = PatchKind::Retire,
                        None => plan.changes.push(PlacedChange { placement, document, kind: PatchKind::Retire }),
                    }
                }
            }
            Err(why) => plan.reload = Some(why),
        }
    }
    plan
}

/// Each loaded BSP's clusters' skies, as the attach pass reads them.
fn cluster_skies_of(level: &Level) -> Vec<(BspIndex, Vec<Option<i16>>)> {
    level.bsps.iter().map(|b| (b.index, b.structure.clusters.iter().map(|c| c.sky).collect())).collect()
}

/// The engine's creation (`object_placement_attach`, then
/// `objects_create_from_scenario`) over `document` on `level`'s BSPs and
/// collision, and the loaded objects' placements it no longer creates.
///
/// Sapien runs that test again on every edit of an existing object
/// (`object_new_from_scenario_editor_mcc`, MCC halo3_sapien `0x14095F890`,
/// from the scenario blocks' field-change handler `0x1400BF620`): one that
/// is no longer in an active BSP (`scenario_object_in_active_bsp_mcc`
/// `0x1409618B0`: its position, its bounding centre, its sphere against the
/// collision) is deleted, so a move that sinks a placement's origin into
/// the ground takes it away. Refused, naming the placement, when the
/// document creates an object the load did not, or another order (pick
/// ids are the creation order). The definitions' bounding spheres the load
/// read are carried over by definition (a type no loaded placement uses has
/// none: the point test).
fn creation_change(level: &Level, document: &ScenarioModel, creation: &CreationOptions) -> Result<(Vec<CreatedObject>, Vec<u32>), String> {
    let bounds: HashMap<&TagRef, (blam_tags::math::RealPoint3d, f32)> =
        level.scenario.placements.iter().filter_map(|p| Some((p.definition.as_ref()?, p.bounds?))).collect();
    let mut model = document.clone();
    for p in &mut model.placements {
        p.bounds = p.definition.as_ref().and_then(|d| bounds.get(d).copied());
    }
    object_placement_attach(&mut model, level.active, &cluster_skies_of(level), &level.collision);
    let created = objects_create_from_scenario(&model, level.active, creation, &level.collision);
    let before: Vec<u32> = level.objects.iter().map(|o| o.placement).collect();
    let after: Vec<u32> = created.iter().map(|o| o.placement).collect();
    let placements = &level.scenario.placements;
    if let Some(&new) = after.iter().find(|p| !before.contains(p)) {
        return Err(format!("{} is now created", label_of(placements, new)));
    }
    let gone: Vec<u32> = before.iter().copied().filter(|p| !after.contains(p)).collect();
    let kept: Vec<u32> = before.iter().copied().filter(|p| !gone.contains(p)).collect();
    if kept != after {
        return Err("the objects are created in another order".to_owned());
    }
    Ok((created, gone))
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
    pub index: Arc<PlacementIndex>,
    pub placements: Vec<Placement>,
    pub touched: Vec<u32>,
    pub retired: Vec<u32>,
    pub clusters: HashMap<u32, Vec<(u8, u16)>>,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub subjects: usize,
}

/// A fallback reload in flight.
struct Reloading {
    from_level: u64,
}

/// What a fallback reload carries to the level it brings.
struct Carry {
    camera: Option<FreeCamera>,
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
    pub fn begin_reload(&mut self, from_level: u64, stamp: DocumentStamp, camera: Option<FreeCamera>, clock: LevelClock) {
        self.reloading = Some(Reloading { from_level });
        self.loading = Some(stamp);
        self.carry = Some(Carry { camera, clock });
    }

    /// A load finished with level `level`: it reflects the stamp its load
    /// started from, and every patch and override of the old one goes. The
    /// camera and clock a fallback reload carries, if it was one.
    pub fn adopt(&mut self, level: u64) -> Option<(Option<FreeCamera>, LevelClock)> {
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
        provider: impl FnOnce() -> Option<Box<dyn TagProvider>>,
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
        let Some(mut provider) = provider() else {
            return SyncResponse::Failed("no tag provider for the scenario's kit".to_owned());
        };
        let level = &loaded.level;
        let document = match read_document_model(provider.as_mut(), &level.scenario.path) {
            Ok(document) => document,
            Err(why) => {
                self.notes.push(format!("the scenario did not read: {why}"));
                return SyncResponse::Failed(why);
            }
        };
        step(&mut self.timings, "document read");
        let overlays = self.refresh_subjects(loaded, provider.as_mut(), &mut step);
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
                self.patch = Some(Arc::new(LivePatch {
                    level: loaded.id,
                    scene: Arc::new(patched.scene),
                    index: Arc::new(patched.index),
                    placements: patched.placements,
                    touched: patched.touched,
                    retired: patched.retired,
                    clusters: patched.clusters,
                    subjects,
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
        provider: &mut dyn TagProvider,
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
    use blam_sim::objects::object_placement::ObjectType;
    use blam_sim::scenario::scenario::{ParentRef, PlacementSource};
    use blam_tags::math::RealPoint3d;

    fn placement() -> Placement {
        Placement {
            kind: ObjectType::Scenery,
            definition: Some(TagRef { group: "scenery".to_owned(), path: "a".to_owned() }),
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

    /// Each field lands in its row of the table; what the load computes
    /// (attach flags, bounds) is no change at all (the control).
    #[test]
    fn each_placement_change_is_classified_by_what_it_changes() {
        let loaded = placement();
        let with = |f: fn(&mut Placement)| {
            let mut p = loaded.clone();
            f(&mut p);
            classify_placement(&loaded, &p)
        };
        assert_eq!(classify_placement(&loaded, &loaded), ChangeClass::Same);
        assert_eq!(with(|p| p.position.x += 2.0), ChangeClass::Transform);
        assert_eq!(with(|p| p.rotation.yaw = 1.0), ChangeClass::Transform);
        assert_eq!(with(|p| p.scale = 2.0), ChangeClass::Scale);
        assert_eq!(with(|p| p.definition = None), ChangeClass::Rebuild("type"));
        assert_eq!(with(|p| p.variant = Some("blue".to_owned())), ChangeClass::Rebuild("variant"));
        assert_eq!(with(|p| p.flags.dead = true), ChangeClass::Rebuild("flags"));
        // A scale moved too is a scale; a scale with a rebuild is the rebuild.
        assert_eq!(
            with(|p| {
                p.scale = 2.0;
                p.position.x = 9.0;
            }),
            ChangeClass::Scale
        );
        assert_eq!(
            with(|p| {
                p.scale = 2.0;
                p.variant = Some("blue".to_owned());
            }),
            ChangeClass::Rebuild("variant")
        );
        assert_eq!(with(|p| p.name = Some(4)), ChangeClass::Metadata { name: true });
        assert_eq!(with(|p| p.unique_id = 8), ChangeClass::Metadata { name: false });
        assert_eq!(with(|p| p.editor_folder = Some(1)), ChangeClass::Metadata { name: false });
        assert_eq!(with(|p| p.parent = Some(ParentRef { name: 1, ..Default::default() })), ChangeClass::Reload("its parent changed"));
        assert_eq!(with(|p| p.stored_can_attach.0 = 3), ChangeClass::Same);
        assert_eq!(with(|p| p.bounds = Some((RealPoint3d::default(), 2.0))), ChangeClass::Same);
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
        let camera = FreeCamera { position: RealPoint3d { x: 5.0, y: 6.0, z: 7.0 }, yaw: 1.0, pitch: -0.2, fov_y: 1.0, speed: 3.0 };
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

        use crate::app::model_preview::next::effects::scenery::placement_transform_of;
        use crate::app::model_preview::next::games::halo3::objects::compose;
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::level::object_patch::{object_builder, placement_delta};
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::app::model_preview::next::level::scene_build::aim_at_bounds;
        use crate::app::model_preview::next::scene::cull;
        use blam_sim::math::bounds::Aabb;
        use crate::app::model_preview::next::scene::DrawableTags;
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
            fn provider(&self, document: &TagFile) -> Box<dyn TagProvider> {
                Box::new(SourceProvider::loose(&self.tags, self.game, &self.definitions).with_document(&self.target.0, &self.target.1, document.clone()))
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
                let mut provider = SourceProvider::loose(&kit.tags, game, &kit.definitions);
                provider.read_tag("scenario", scenario).unwrap_or_else(|e| panic!("{scenario} reads: {e:?}"))
            };
            let request = LevelRequest {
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
                    let mut provider = SourceProvider::loose(&kit.tags, game, &kit.definitions);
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
                let mut provider = kit.provider(&tag);
                let Ok(model) = read_document_model(provider.as_mut(), scenario) else { continue };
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
