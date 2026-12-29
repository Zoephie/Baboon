//! What a preview tab holds between frames ([`PreviewTab`]), and the object page's part of it ([`ModelPreviewState`]): what the user
//! chose, what is loaded, and what moves over from one load to the next.
//! It owns state types only; drawing them and acting on them belong to the feature's other modules.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};

use blam_render::main::preview_load::{LoadedPreview, Refresh};
use blam_render::render::render_studio::RenderMode;
use blam_sim::animations::clip_poses::ClipPlay;
use blam_sim::camera::orbiting_camera::OrbitingCamera;
use blam_sim::models::models::{LoadedObject, LoadedRenderModel};
use blam_sim::models::render_model_markers::ModelRegionSelection;
use blam_sim::objects::object_functions::{FunctionInputs, ShieldPlay};
use blam_sim::objects::object_placement::{LevelObjects, ObjectIndex};
use blam_tags::TagReadList;
use blam_tags::math::RealRectangle2d;
use blam_tags::math::real_math::Aabb;
use eframe::egui;

use super::data::Offered;
use super::hud::HudPreviewState;
use super::load::changes::TagChanges;
use super::load::job::{LoadJob, drop_off_thread};
use super::load::jobs::{ErrorReports, HelpersRead, RefreshJob};
use super::load::settings::ObjectChoices;
use super::next::camera::{Focus, ViewCamera};
use super::next::host::clock::PreviewClock;
use super::next::host::level_tab::LevelTab;
use super::next::host::sidebar::SidebarState;
use super::next::host::view::ViewHost;
use super::panel::ObjectPageState;
use super::panel::notes::Notes;
use super::snapshot::SnapshotPhase;
use crate::app::audio::publisher::SceneSound;

/// The Model Setup sidebar's width, in points, before it is dragged.
pub(in crate::app) const DEFAULT_MODEL_SETUP_WIDTH: f32 = 360.0;
/// The narrowest the sidebar is dragged to, and the widest it is saved at.
pub(in crate::app) const MIN_MODEL_SETUP_WIDTH: f32 = 240.0;
pub(in crate::app) const MAX_MODEL_SETUP_WIDTH: f32 = 1200.0;

pub(in crate::app::model_preview) const OBJECT_PANE: &str = "object";

/// About what a level holds in main memory, for the thread that frees it.
const LEVEL_BYTES: usize = 256 << 20;

/// Everything of one preview tab, in `EditorCaches::model_previews`. Dropping it cancels its loads, frees its GPU state and drops its
/// worlds on a worker. A rename moves the value to the new key.
#[derive(Default)]
pub(in crate::app) struct PreviewTab {
    pub(in crate::app) views: ViewHost,
    pub(in crate::app) clock: PreviewClock,
    /// Fields, Model Preview or HUD Preview.
    pub(in crate::app) active_tab: ModelTagPanelTab,
    /// The object page: picks, clip, pose, materials.
    pub(in crate::app) object: ModelPreviewState,
    /// `Some` once a scenario or a `scenario_structure_bsp`'s level page was drawn.
    pub(in crate::app) level: Option<Box<LevelTab>>,
    pub(in crate::app) hud: HudPreviewState,
    pub(in crate::app) changes: TagChanges,
    pub(in crate::app) notes: Notes,
    pub(in crate::app) snapshot: SnapshotPhase,
    /// What the page asks of the app this frame; the pane takes them.
    pub(in crate::app) asks: PageAsks,
}

#[derive(Default)]
pub(in crate::app) struct PageAsks {
    pub(in crate::app) help: Option<PreviewHelp>,
    pub(in crate::app) status: Option<crate::app::status::Status>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum PreviewHelp {
    ModelPreview,
    HudPreview,
}

impl PreviewTab {
    /// The tag now comes from elsewhere (its source was replaced, a mod mounted): load all again. Not for edits: those arrive as
    /// [`TagChange`](blam_tags::TagChange)s.
    pub(in crate::app) fn source_changed(&mut self) {
        self.changes.all();
        self.object.job = None;
        self.object.load_changes.clear();
        self.object.complete = None;
        self.object.refresh = None;
        self.object.helpers = None;
        self.object.error_report_job = None;
        self.object.error_report_changes.clear();
        self.object.animation.decoding = None;
        self.object.adoption_failure = None;
        self.object.needs_load();
        if let Some(level) = &mut self.level {
            level.job = None;
        }
    }

    /// What the shown world was read from. HUD jobs keep their own read lists.
    pub(in crate::app) fn reads(&self) -> Option<&TagReadList> {
        self.shown().map(|shown| &shown.reads)
    }

    /// Import diagnostics have their own dependencies and refresh independently of the world.
    pub(in crate::app) fn error_report_reads(&self) -> Option<&TagReadList> {
        self.object.error_report_reads.as_ref()
    }

    /// The world on show, level or object.
    pub(in crate::app) fn shown(&self) -> Option<&LoadedPreview> {
        match &self.level {
            Some(level) => level.shown.as_ref(),
            None => self.object.shown(),
        }
    }

    /// Row indices from the preview can only address the document while the
    /// page is caught up with its changes.
    pub(in crate::app) fn rows_ready(&self) -> bool {
        match &self.level {
            Some(level) => level.rows_ready(),
            None => self.object.shown().is_some()
                && !self.object.load_again
                && self.object.job.is_none()
                && self.object.adoption.is_none()
                && self.object.asked_with.is_none()
                && self.object.refresh.is_none()
                && !self.changes.is_waiting(),
        }
    }
}

impl Drop for PreviewTab {
    fn drop(&mut self) {
        self.object.job = None;
        self.object.complete = None;
        self.object.refresh = None;
        self.object.helpers = None;
        self.object.error_report_job = None;
        self.object.animation.decoding = None;
        if let Some(data) = self.object.data.take() {
            drop_off_thread(data, 0);
        }
        if let Some(adoption) = self.object.adoption.take() {
            drop_off_thread(adoption, 0);
        }
        if let Some(level) = &mut self.level {
            level.job = None;
            if let Some(shown) = level.shown.take() {
                drop_off_thread(shown, LEVEL_BYTES);
            }
            if let Some(previous) = level.switch.take().and_then(|switch| switch.previous) {
                drop_off_thread(previous, LEVEL_BYTES);
            }
        }
    }
}

/// A replacement being drawn by the host, while the accepted world and its
/// editor and playback state still belong to the page.
pub(in crate::app::model_preview) struct ObjectAdoption {
    pub(in crate::app::model_preview) loaded: LoadedPreview,
    pub(in crate::app::model_preview) claimed: Vec<blam_tags::TagChange>,
}

/// What is chosen on an object's page and loaded for it.
pub(in crate::app) struct ModelPreviewState {
    /// The object on show, drawn until the next one lands, or why there is none.
    pub(in crate::app) data: Option<Result<LoadedPreview, String>>,
    /// The load on its way: the first one, or one with other choices.
    pub(in crate::app) job: Option<LoadJob<LoadedPreview>>,
    /// Tag changes claimed by `job`, or held after a renderer refusal until the next relevant change.
    pub(in crate::app::model_preview) load_changes: Vec<blam_tags::TagChange>,
    pub(in crate::app::model_preview) adoption: Option<ObjectAdoption>,
    /// Why a replacement could not be drawn. The accepted world is still live.
    pub(in crate::app::model_preview) adoption_failure: Option<String>,
    /// The parts of the object on show that its load left out.
    pub(in crate::app) complete: Option<LoadJob<Refresh>>,
    pub(in crate::app::model_preview) completion_failed: bool,
    /// Tag changes being taken into the object on show.
    pub(in crate::app::model_preview) refresh: Option<RefreshJob>,
    /// Its collision, physics and error meshes, once one of them is shown.
    pub(in crate::app) helpers: Option<LoadJob<Arc<LoadedRenderModel>>>,
    /// What `helpers` read, once it is done.
    pub(in crate::app::model_preview) helpers_read: Arc<OnceLock<HelpersRead>>,
    pub(in crate::app::model_preview) helper_changes: Vec<blam_tags::TagChange>,
    pub(in crate::app::model_preview) helpers_failed: bool,
    pub(in crate::app::model_preview) error_report_job: Option<LoadJob<ErrorReports>>,
    pub(in crate::app::model_preview) error_report_reads: Option<TagReadList>,
    pub(in crate::app::model_preview) error_report_changes: Vec<blam_tags::TagChange>,
    pub(in crate::app::model_preview) error_report_failed: bool,
    /// The choices the object on show was loaded with.
    pub(in crate::app::model_preview) loaded_with: Option<ObjectChoices>,
    /// The choices of `job`; without a job those that would not load, not tried again as they are.
    pub(in crate::app::model_preview) asked_with: Option<ObjectChoices>,
    /// Load again whatever the choices are: a tag changed in a way the object on show cannot take in, or comes from elsewhere now.
    pub(in crate::app::model_preview) load_again: bool,
    /// The frame of the app in which the tab's page was last drawn.
    pub(in crate::app::model_preview) drawn: Option<u64>,
    /// The open documents that were held for the tab then, by their keys.
    pub(in crate::app::model_preview) held: BTreeSet<String>,
    /// What the next object that lands, or the parts still missing of this one, are to show.
    pub(in crate::app) next_picks: AfterLoad,
    pub(in crate::app) camera: ViewCamera,
    pub(in crate::app::model_preview) page: ObjectPageState,
    /// What the panel has set of the objects' functions, shields, weapons and equipment.
    pub(in crate::app) inputs: ObjectInputsOfLoad,
    pub(in crate::app) new_variant_name: String,
    pub(in crate::app) selected_variant: Option<usize>,
    pub(in crate::app) region_selections: HashMap<String, ModelRegionSelection>,
    pub(in crate::app) show_markers: bool,
    /// Draw import-tool error geometry and expose each report on hover.
    pub(in crate::app) show_errors: bool,
    /// Include reports carrying the import tool's non-critical flag.
    pub(in crate::app) show_non_critical_errors: bool,
    /// The hand pose: joints dragged in the viewport (`pose`).
    pub(in crate::app) pose: super::pose::PoseEdit,
    /// Draw the model skeleton over the preview, with hoverable bone names.
    pub(in crate::app) show_armature: bool,
    /// Draw the object's bounding sphere, for a tag that has one.
    pub(in crate::app) show_bounding_sphere: bool,
    /// The object's `bounding radius` about its `bounding offset`, read from
    /// the open tag each pass so an edit shows at once. `None` for a tag
    /// that is no object.
    pub(in crate::app) bounding_sphere: Option<super::viewport::BoundingSphere>,
    /// Case-insensitive substring filter on marker names (empty = show all).
    /// Only applied while `show_markers` is on.
    pub(in crate::app) marker_filter: String,
    /// What the pointer finds in the viewport, and what of it is kept lit.
    pub(in crate::app) inspect: super::viewport::inspect::InspectState,
    /// Campaign Evolved's settings.
    pub(in crate::app) campaign_evolved: super::campaign_evolved::CampaignEvolvedState,
    /// Bipeds: the weapon held, by path. They start with none.
    pub(in crate::app) weapon: Option<String>,
    /// Halo 2 and later bipeds: what the left hand holds.
    pub(in crate::app) secondary_weapon: Option<String>,
    /// Halo CE's and Halo 2's level of detail picked, lowest first; `None`
    /// for the highest. A view setting: never written to the tag.
    pub(in crate::app) detail_level: Option<usize>,
    /// Draw the collision model.
    pub(in crate::app) show_collision: bool,
    /// Draw the physics model.
    pub(in crate::app) show_physics: bool,
    /// Decorator sets only: the patch their placements fill, and how it moves and fades.
    pub(in crate::app) decorator_layout: blam_sim::decorators::decorator_placement_reach::Layout,
    pub(in crate::app) render_mode: ModelRenderMode,
    pub(in crate::app) show_backfaces: bool,
    /// Draw materials through the game's own passes.
    pub(in crate::app) game_shaders: bool,
    /// The shading the preferences keep was taken ([`Self::open_with_shading`]).
    pub(in crate::app::model_preview) shading_opened: bool,
    /// Take the game's no-lightmap path, with its two default lights, instead
    /// of its path for an object in a level.
    pub(in crate::app) default_lights: bool,
    /// Keep the direct light of the object path beside the viewer.
    pub(in crate::app) light_follows_camera: bool,
    pub(in crate::app) active_camo: bool,
    pub(in crate::app) bloom: bool,
    pub(in crate::app) self_shadow: bool,
    pub(in crate::app) prt: bool,
    /// ODST's VISR over the object (the View menu's camera toggle): the
    /// player's vision mode, fully on.
    pub(in crate::app) visr: bool,
    /// What the panel has set and played of an opened Halo CE object.
    pub(in crate::app) ce: super::ce::panel::CePanelState,
    pub(in crate::app) jeep: Option<super::panel::vehicle::JeepSimulation>,
    /// Draw the render model itself. Off leaves just the collision and
    /// physics models on screen.
    pub(in crate::app) show_render: bool,
    /// Draw the model's stand-in (Halo 3's and ODST's LOD render model).
    pub(in crate::app) show_lod_model: bool,
    /// Draw the model's imposter (Reach, Halo 2 Anniversary).
    pub(in crate::app) show_imposter: bool,
    /// The play head: the clip picked, its time, and whether it runs.
    pub(in crate::app) animation: PreviewAnimationPlayback,
    pub(in crate::app) sound: SceneSound,
    /// Which cards are open, and their order.
    pub(in crate::app) sidebar: SidebarState,
    /// Draw the world-unit ground grid at z = 0 under the geometry.
    pub(in crate::app) show_grid: bool,
    /// The Material Editor, while the sidebar's Materials card is open: what
    /// it shows and what the pointer is over, which the viewport lights.
    pub(in crate::app) material_editor: Option<super::material_editor::MaterialEditorState>,
    /// The Material Editor as the Materials card was closed on: opened
    /// again, it shows what it did.
    pub(in crate::app) material_editor_closed: Option<super::material_editor::MaterialEditorState>,
    /// Where the Materials card left room for the editor this pass, for the
    /// tag pane to draw it in; taken when drawn.
    pub(in crate::app) material_slot: Option<crate::app::editor::CardSlot>,
    /// How tall the Material Editor drew last pass: the room the Materials
    /// card leaves it.
    pub(in crate::app) material_content_height: Option<f32>,
    /// What keeps the materials as the Material Editor's shaders have them.
    pub(in crate::app) material_live: super::material_editor::MaterialLive,
    pub(in crate::app) permutation_memo: super::panel::PermutationMemo,
}

/// What a load that is on its way is to show when it lands, by name: names are all that outlives the tags it reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct AfterLoad {
    /// The variant to select, `""` for none (the base selection).
    pub(in crate::app) variant: Option<String>,
    /// Permutations to pick over what the variant gives.
    pub(in crate::app) regions: Option<HashMap<String, ModelRegionSelection>>,
    /// The clip to select.
    pub(in crate::app) clip: Option<String>,
}

/// What the user set of the objects of one load. The next load of the same tag takes it over ([`Self::moved`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct ObjectInputsOfLoad {
    /// Values set for functions by name; what is not here is as the object is made with.
    pub(in crate::app) functions: BTreeMap<ObjectIndex, FunctionInputs>,
    /// The last play of each object's shield effects, which runs its shield.
    pub(in crate::app) shields: BTreeMap<ObjectIndex, ShieldPlay>,
    /// Weapons kept firing, by object and trigger: the rate of fire.
    pub(in crate::app) firing: BTreeMap<(ObjectIndex, usize), f32>,
    /// Equipment kept in use.
    pub(in crate::app) equipment: BTreeSet<ObjectIndex>,
}

/// How long a play of a shield goes on past its stun and recharge before nothing of it shows any more, in seconds.
const SHIELD_SETTLES: f32 = 1.0;

impl ObjectInputsOfLoad {
    /// The inputs for `to`, a load of the same tag as `from`, for whose objects these were set: the opened object keeps its own, and
    /// what hangs on it only if the same tag hangs at the same place again. A shield play that has run out at `time` is let go.
    pub(in crate::app::model_preview) fn moved(self, from: &LevelObjects, to: &LevelObjects, time: f64) -> Self {
        let kept = same_objects(from, to);
        let moved = |object: ObjectIndex| kept.get(&object).copied();
        let runs = |object: ObjectIndex, play: &ShieldPlay| {
            to.definition_of(object)
                .and_then(|definition| definition.shield.as_ref())
                .is_some_and(|rules| time - play.at <= f64::from(rules.stun + rules.recharge + SHIELD_SETTLES))
        };
        Self {
            functions: self.functions.into_iter().filter_map(|(object, inputs)| Some((moved(object)?, inputs))).collect(),
            shields: self
                .shields
                .into_iter()
                .filter_map(|(object, play)| Some((moved(object)?, play)))
                .filter(|(object, play)| runs(*object, play))
                .collect(),
            firing: self.firing.into_iter().filter_map(|((object, trigger), rate)| Some(((moved(object)?, trigger), rate))).collect(),
            equipment: self.equipment.into_iter().filter_map(moved).collect(),
        }
    }
}

/// Each object of `from` that `to` has too, and which one it is there.
fn same_objects(from: &LevelObjects, to: &LevelObjects) -> BTreeMap<ObjectIndex, ObjectIndex> {
    let mut kept = BTreeMap::new();
    // A parent comes before what hangs on it.
    for (index, object) in from.iter() {
        let Some(parent) = object.parent else {
            if to.get(index).is_some_and(|other| other.parent.is_none()) {
                kept.insert(index, index);
            }
            continue;
        };
        let Some(&parent) = kept.get(&parent) else { continue };
        let tag = from.definition_of(index).map(|definition| &definition.tag);
        let same = to.iter().find(|(other, object_there)| {
            object_there.parent == Some(parent)
                && object_there.origin == object.origin
                && to.definition_of(*other).map(|definition| &definition.tag) == tag
        });
        if let Some((other, _)) = same {
            kept.insert(index, other);
        }
    }
    kept
}

/// The play head over one clip of the opened object. What is posed with it is worked out in the object states.
pub(in crate::app) struct PreviewAnimationPlayback {
    /// The clip picked, by its place in [`LoadedObject::entries`].
    pub(in crate::app) selected: Option<usize>,
    pub(in crate::app) playing: bool,
    /// Stopped rather than paused: the model stands in its rest pose.
    pub(in crate::app) stopped: bool,
    pub(in crate::app) looped: bool,
    /// Blend between frames, as the game does. Off, the pose holds each frame whole, which is how an overlay is read frame by frame.
    pub(in crate::app) interpolate: bool,
    pub(in crate::app) speed: f32,
    /// Seconds into the clip.
    pub(in crate::app) time: f64,
    /// The picked clip, decoded, with what the weapons held lay over it.
    pub(in crate::app) clip: Option<ClipPlay>,
    /// `clip` is from before a load. It plays on until it has been decoded again.
    pub(in crate::app::model_preview) outdated: bool,
    /// The decode on its way, and the clip it is of.
    pub(in crate::app) decoding: Option<(usize, LoadJob<ClipPlay>)>,
    /// Why the picked clip cannot play. It is not decoded again until another is picked or the object is loaded again.
    pub(in crate::app) error: Option<String>,
    /// The next decode is of the clip that played before a load: go on as it was, at its time, not from the top.
    pub(in crate::app) resume_on_decode: bool,
}

impl Default for PreviewAnimationPlayback {
    fn default() -> Self {
        Self {
            selected: None,
            playing: false,
            stopped: false,
            looped: true,
            interpolate: true,
            speed: 1.0,
            time: 0.0,
            clip: None,
            outdated: false,
            decoding: None,
            error: None,
            resume_on_decode: false,
        }
    }
}

impl PreviewAnimationPlayback {
    /// The picked clip, if it wants a decode: none is on its way, none has landed for it and none failed.
    pub(in crate::app::model_preview) fn awaiting_decode(&self) -> Option<usize> {
        let wanted = self.clip.is_none() || self.outdated;
        (wanted && self.decoding.is_none() && self.error.is_none()).then_some(self.selected).flatten()
    }

    /// Pick a clip (`None`: none), which plays from the top once it is decoded.
    pub(in crate::app) fn pick(&mut self, clip: Option<usize>) {
        self.selected = clip;
        self.clip = None;
        self.outdated = false;
        self.decoding = None;
        self.error = None;
        self.resume_on_decode = false;
        self.playing &= clip.is_some();
    }

    /// Decode the picked clip again and go on where it is. The one that was decoded plays until then.
    pub(in crate::app::model_preview) fn decode_again(&mut self) {
        self.outdated = self.clip.is_some();
        self.decoding = None;
        self.error = None;
        self.resume_on_decode = self.selected.is_some();
    }

    /// A decode ended: its clip plays, from the top or on from where it was.
    pub(in crate::app::model_preview) fn decoded(&mut self, result: Result<ClipPlay, String>) {
        self.outdated = false;
        match result {
            Ok(clip) => {
                self.clip = Some(clip);
                if !std::mem::take(&mut self.resume_on_decode) {
                    self.time = 0.0;
                    self.playing = true;
                    self.stopped = false;
                }
            }
            Err(error) => {
                self.clip = None;
                self.error = Some(error);
                self.playing = false;
                self.resume_on_decode = false;
            }
        }
    }
}

impl Default for ModelPreviewState {
    fn default() -> Self {
        Self {
            data: None,
            job: None,
            load_changes: Vec::new(),
            adoption: None,
            adoption_failure: None,
            complete: None,
            completion_failed: false,
            refresh: None,
            helpers: None,
            helpers_read: Arc::default(),
            helper_changes: Vec::new(),
            helpers_failed: false,
            error_report_job: None,
            error_report_reads: None,
            error_report_changes: Vec::new(),
            error_report_failed: false,
            loaded_with: None,
            asked_with: None,
            load_again: false,
            drawn: None,
            held: BTreeSet::new(),
            next_picks: AfterLoad::default(),
            camera: opening_camera(),
            page: ObjectPageState::default(),
            inputs: ObjectInputsOfLoad::default(),
            new_variant_name: String::new(),
            selected_variant: None,
            region_selections: HashMap::new(),
            show_markers: false,
            show_errors: false,
            show_non_critical_errors: false,
            pose: Default::default(),
            show_armature: false,
            show_bounding_sphere: false,
            bounding_sphere: None,
            marker_filter: String::new(),
            inspect: Default::default(),
            campaign_evolved: Default::default(),
            weapon: None,
            secondary_weapon: None,
            detail_level: None,
            show_collision: false,
            show_physics: false,
            decorator_layout: Default::default(),
            render_mode: ModelRenderMode::Textured,
            show_backfaces: false,
            game_shaders: false,
            shading_opened: false,
            default_lights: false,
            light_follows_camera: true,
            active_camo: false,
            bloom: true,
            self_shadow: false,
            prt: true,
            visr: false,
            ce: Default::default(),
            jeep: None,
            show_render: true,
            show_lod_model: false,
            show_imposter: false,
            animation: PreviewAnimationPlayback::default(),
            sound: SceneSound::default(),
            sidebar: SidebarState::default(),
            show_grid: true,
            material_editor: None,
            material_editor_closed: None,
            material_slot: None,
            material_content_height: None,
            material_live: Default::default(),
            permutation_memo: Default::default(),
        }
    }
}

/// The camera's yaw a fresh preview, or a reset view, starts at.
pub(in crate::app::model_preview) const DEFAULT_YAW: f32 = -0.45;
/// The camera's pitch a fresh preview, or a reset view, starts at.
pub(in crate::app::model_preview) const DEFAULT_PITCH: f32 = 0.25;

/// The camera before anything is loaded to look at. Whether it draws in perspective is a preference, asked at each picture.
fn opening_camera() -> ViewCamera {
    ViewCamera::Orbit(OrbitingCamera {
        viewport: RealRectangle2d::default(),
        center: [0.0; 3],
        radius: 1.0,
        depth_radius: 1.0,
        yaw: DEFAULT_YAW,
        pitch: DEFAULT_PITCH,
        scale: 1.0,
        perspective: true,
    })
}

impl ModelPreviewState {
    /// The object on show.
    pub(in crate::app) fn shown(&self) -> Option<&LoadedPreview> {
        self.data.as_ref()?.as_ref().ok()
    }

    pub(in crate::app::model_preview) fn shown_mut(&mut self) -> Option<&mut LoadedPreview> {
        self.data.as_mut()?.as_mut().ok()
    }

    /// The object on show cannot take in what changed: load all of it again, though the choices are the same.
    pub(in crate::app::model_preview) fn needs_load(&mut self) {
        self.load_again = true;
        self.asked_with = None;
    }

    /// The simulation's side of the object on show; none of a mesh that is no tag.
    pub(in crate::app) fn loaded_object(&self) -> Option<&Arc<LoadedObject>> {
        self.shown()?.object.as_ref()
    }

    /// The camera back where a fresh preview starts: its default angle,
    /// with the whole object in the picture.
    pub(in crate::app) fn reset_view(&mut self) {
        self.camera = opening_camera();
        if let Some(bounds) = self.shown().map(|shown| shown.world.assets.bounds) {
            self.follow_bounds(None, bounds);
        }
    }

    /// Take the shading the preferences keep, once: what was last picked on any page is what a page opens with. Called before the
    /// page is first drawn or loaded; what is picked on it later is its own.
    pub(in crate::app) fn open_with_shading(&mut self, shading: ModelShading) {
        if !std::mem::replace(&mut self.shading_opened, true) && self.data.is_none() {
            self.set_shading(shading);
        }
    }

    /// Select a variant (`None`: the base selection), with the permutations it gives. While parts of the object are still missing it
    /// waits in [`Self::next_picks`], so that nothing appears piece by piece.
    pub(in crate::app) fn pick_variant(&mut self, variant: Option<usize>) {
        let Some((object, complete)) = self.shown().and_then(|shown| Some((shown.object.clone()?, shown.complete))) else { return };
        let offered = Offered::by(&object);
        if complete {
            self.selected_variant = variant;
            self.region_selections = offered.selection(variant);
            self.next_picks.variant = None;
        } else {
            self.next_picks.variant = Some(offered.variant_name(variant).to_owned());
        }
        // The variant says what every region shows.
        self.next_picks.regions = None;
    }

    /// Show or hide a region, or pick its permutation; waits as [`Self::pick_variant`] does.
    pub(in crate::app) fn pick_region(&mut self, region: &str, pick: ModelRegionSelection) {
        if self.shown().is_none_or(|shown| shown.complete) {
            self.region_selections.insert(region.to_owned(), pick);
        } else {
            self.next_picks.regions.get_or_insert_default().insert(region.to_owned(), pick);
        }
    }

    /// The parts that were missing are there: show the variant and the permutations that waited for them. A variant this object does not
    /// have waits on: it was just made, and comes with the next load.
    pub(in crate::app::model_preview) fn show_waiting_picks(&mut self) {
        let Some(object) = self.loaded_object().cloned() else { return };
        let offered = Offered::by(&object);
        if self.next_picks.variant.as_ref().is_some_and(|name| !name.is_empty() && offered.variant_named(name).is_none()) {
            return;
        }
        if let Some(name) = self.next_picks.variant.take() {
            self.selected_variant = offered.variant_named(&name);
            self.region_selections = offered.selection(self.selected_variant);
        }
        if let Some(picks) = self.next_picks.regions.take() {
            offered.pick_again(&mut self.region_selections, picks);
        }
    }

    /// The selection for `object`, which has just been loaded, chosen before it takes the place of the one on show: what
    /// [`Self::next_picks`] names, else what is selected now, by name; the default variant for the first load. A permutation picked by
    /// hand stays picked where the model still has it.
    pub(in crate::app::model_preview) fn choose_selection(&mut self, object: &LoadedObject) {
        let asked = (self.next_picks.variant.take(), self.next_picks.regions.take());
        let before = self.loaded_object().map(|before| Offered::by(before));
        let selected = Offered::by(object).carried_over(before, self.selected_variant, &self.region_selections, asked);
        (self.selected_variant, self.region_selections) = selected;
    }

    /// Point the camera at the bounds `now` of an object that takes the place of one with the bounds `before`. The first one comes into
    /// the picture whole; later the view stays where it was turned, moved and zoomed to, and goes along with the object's middle.
    pub(in crate::app::model_preview) fn follow_bounds(&mut self, before: Option<Aabb>, now: Aabb) {
        let Some(now) = Focus::of_boxes([now]) else { return };
        let before = before.and_then(|bounds| Focus::of_boxes([bounds]));
        let view = match &self.camera {
            ViewCamera::Orbit(camera) => before.map(|before| (camera.center, before.center, camera.scale)),
            ViewCamera::Fly(_) => None,
        };
        let game = self.shown().and_then(|shown| shown.world.assets.game);
        self.camera.frame(now, blam_sim::game::game_rules::GameRules::of(game).camera);
        if let (Some((center, middle, scale)), ViewCamera::Orbit(camera)) = (view, &mut self.camera) {
            camera.center = std::array::from_fn(|axis| center[axis] + now.center[axis] - middle[axis]);
            // The zoom counts from the object's size, so one that kept its size keeps its picture. Zoomed out, more depth is in it.
            camera.scale = scale;
            camera.depth_radius /= scale.max(f32::EPSILON);
        }
    }
}

/// What a page's viewport is cleared to behind an object. The theme's is the color of the panel around it, dark or light.
pub(in crate::app) fn backdrop(background: ModelPreviewBackground, visuals: &egui::Visuals) -> egui::Color32 {
    let theme = visuals.panel_fill;
    let [red, green, blue] = background.color([theme.r(), theme.g(), theme.b()].map(|value| f32::from(value) / 255.0));
    let byte = |value: f32| (value * 255.0).round() as u8;
    egui::Color32::from_rgb(byte(red), byte(green), byte(blue))
}

#[cfg(test)]
impl ModelPreviewState {
    /// A state showing an empty preview of `entry_key` as loaded, for a test
    /// that draws the panel around it. It asks for no load.
    pub(in crate::app) fn loaded_empty_for_test(entry_key: &str) -> Self {
        // One region, so the sidebar has its Permutations card.
        Self::showing_for_test(entry_key, one_region_for_test())
    }

    fn showing_for_test(entry_key: &str, model: LoadedRenderModel) -> Self {
        let key = key_for_test(entry_key);
        let object = LoadedObject::of_mesh(&key, model.clone());
        let loaded = blam_render::main::preview_load::PreviewLoad::mesh(&key, Arc::new(model), &Default::default());
        let mut loaded = loaded.expect("a mesh of a few regions");
        loaded.object = Some(Arc::new(object));
        loaded.complete = true;
        let mut state = Self::default();
        state.choose_selection(loaded.object.as_deref().expect("just put there"));
        state.data = Some(Ok(loaded));
        state.loaded_with = Some(ObjectChoices::of(&state));
        state
    }

    /// The Material Editor open on the first material the preview lists, as
    /// picking it from the dropdown leaves it.
    pub(in crate::app) fn open_material_editor_for_test(&mut self) {
        let first = self.shown().and_then(|shown| super::material_editor::editor_materials_of(shown).first().map(|material| material.key.clone()));
        self.material_editor = Some(super::material_editor::MaterialEditorState { selected: first, ..Default::default() });
        super::panel::show_setup_tab(self, None, "materials");
    }

    /// [`Self::loaded_empty_for_test`], drawing a part with each of
    /// `shaders`, `(group, path)`, under its own region.
    pub(in crate::app) fn loaded_with_shaders_for_test(entry_key: &str, shaders: &[(&[u8; 4], &str)]) -> Self {
        use blam_render::render_methods::material_refresh::MaterialOrigin;
        use blam_sim::models::models::{RenderModelBatch, RenderModelMaterial, RenderModelVertex};
        use blam_sim::render_methods::render_method_forms::MethodPlace;

        let mut model = one_region_for_test();
        // One triangle, drawn once with each shader.
        let corners = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        model.vertices = corners.into_iter().map(|position| RenderModelVertex { position, ..Default::default() }).collect();
        model.indices = Arc::from([0, 1, 2]);
        model.bounds_max = [1.0, 1.0, 0.0];
        for (index, (group, path)) in shaders.iter().enumerate() {
            model.materials.push(RenderModelMaterial {
                shader_path: (*path).to_owned(),
                shader_group: u32::from_be_bytes(**group),
                ..Default::default()
            });
            model.batches.push(RenderModelBatch {
                region_name: "body".to_owned(),
                permutation_name: "base".to_owned(),
                material_index: index as u16,
                index_count: 3,
                ..Default::default()
            });
        }
        let mut state = Self::showing_for_test(entry_key, model);
        // The plain look makes a material per slot, in their order.
        let store = key_for_test(entry_key).store;
        if let Some(shown) = state.shown_mut() {
            let assets = Arc::make_mut(&mut shown.world.assets);
            for (material, (group, path)) in assets.materials.iter_mut().zip(shaders) {
                let name = blam_tags::TagFileName::new(u32::from_be_bytes(**group), String::from_utf8_lossy(*group).trim_end(), *path);
                material.origin = Some(MaterialOrigin { shader: blam_tags::TagKey::of(store, &name), place: MethodPlace::Tag });
            }
        }
        state
    }
}

#[cfg(test)]
fn one_region_for_test() -> LoadedRenderModel {
    LoadedRenderModel {
        regions: vec![blam_sim::models::render_model_markers::RenderModelPreviewRegion {
            name: "body".into(),
            permutations: vec!["base".into()],
        }],
        ..Default::default()
    }
}

/// A name for the mesh of `entry_key`, in a store of its own, which has no files.
#[cfg(test)]
fn key_for_test(entry_key: &str) -> blam_tags::TagKey {
    let store = blam_tags::StoreId::of(std::path::Path::new("no kit"), None, None);
    let name = entry_key.rsplit_once('.').map_or(entry_key, |(name, _)| name);
    blam_tags::TagKey::of(store, &blam_tags::TagFileName::new(u32::from_be_bytes(*b"hlmt"), "model", name))
}

/// A menu's choices from one list: `ALL` in menu order and each one's
/// `label`, and, where each also names what the preferences keep it by,
/// `as_str` and `from_str` (the choice `as_str` names, if any).
macro_rules! choices {
    ($ty:ident { $($variant:ident => $label:literal),* $(,)? }) => {
        impl $ty {
            pub(in crate::app) const ALL: [Self; [$(stringify!($variant)),*].len()] =
                [$(Self::$variant),*];

            pub(in crate::app) fn label(self) -> &'static str {
                match self {
                    $(Self::$variant => $label,)*
                }
            }
        }
    };
    ($ty:ident { $($variant:ident => ($label:literal, $name:literal)),* $(,)? }) => {
        choices!($ty { $($variant => $label),* });

        impl $ty {
            /// The name the preferences keep it by.
            pub(in crate::app) fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }

            pub(in crate::app) fn from_str(name: &str) -> Option<Self> {
                Self::ALL.into_iter().find(|choice| choice.as_str() == name)
            }
        }
    };
}

choices!(ModelRenderMode {
    Solid => "Solid",
    Wireframe => "Wireframe",
    SolidWireframe => "Solid + Wireframe",
    Textured => "Textured",
    TexturedWireframe => "Textured + Wireframe",
});

choices!(ModelShading {
    Wireframe => ("Wireframe", "wireframe"),
    Solid => ("Solid", "solid"),
    Textured => ("Textured", "textured"),
    GameShaders => ("Game Shaders", "game_shaders"),
});

choices!(ModelPreviewBackground {
    Theme => ("Theme", "theme"),
    White => ("White", "white"),
    Black => ("Black", "black"),
    GreenScreen => ("Green Screen", "green_screen"),
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ModelRenderMode {
    Solid,
    Wireframe,
    SolidWireframe,
    Textured,
    TexturedWireframe,
}

impl From<ModelRenderMode> for RenderMode {
    fn from(mode: ModelRenderMode) -> Self {
        match mode {
            ModelRenderMode::Solid => RenderMode::Solid,
            ModelRenderMode::Wireframe => RenderMode::Wireframe,
            ModelRenderMode::SolidWireframe => RenderMode::SolidWireframe,
            ModelRenderMode::Textured => RenderMode::Textured,
            ModelRenderMode::TexturedWireframe => RenderMode::TexturedWireframe,
        }
    }
}

impl ModelRenderMode {
    pub(in crate::app) fn uses_textures(self) -> bool {
        matches!(self, Self::Textured | Self::TexturedWireframe)
    }

    pub(in crate::app) fn without_textures(self) -> Self {
        match self {
            Self::Textured => Self::Solid,
            Self::TexturedWireframe => Self::SolidWireframe,
            other => other,
        }
    }
}

/// The Shading menu's choice: how the model's surfaces are drawn. Each is a
/// render mode, and Game Shaders is Textured through the game's own passes;
/// the wireframe drawn over a shaded choice is a toggle of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ModelShading {
    Wireframe,
    Solid,
    Textured,
    GameShaders,
}

impl ModelShading {
    pub(in crate::app) fn uses_textures(self) -> bool {
        matches!(self, Self::Textured | Self::GameShaders)
    }
}

/// What the model viewport is cleared to behind the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ModelPreviewBackground {
    /// The page's own background, dark or light with the theme.
    Theme,
    White,
    Black,
    GreenScreen,
}

impl ModelPreviewBackground {
    /// The clear colour, `theme` being the page's own.
    pub(in crate::app) fn color(self, theme: [f32; 3]) -> [f32; 3] {
        match self {
            Self::Theme => theme,
            Self::White => [1.0; 3],
            Self::Black => [0.0; 3],
            // Chroma-key green, #00B140.
            Self::GreenScreen => [0.0, 177.0 / 255.0, 64.0 / 255.0],
        }
    }
}

impl ModelPreviewState {
    /// The Shading menu's choice the render mode and Game Shaders make.
    pub(in crate::app) fn shading(&self) -> ModelShading {
        match self.render_mode {
            ModelRenderMode::Wireframe => ModelShading::Wireframe,
            ModelRenderMode::Solid | ModelRenderMode::SolidWireframe => ModelShading::Solid,
            ModelRenderMode::Textured | ModelRenderMode::TexturedWireframe
                if self.game_shaders =>
            {
                ModelShading::GameShaders
            }
            ModelRenderMode::Textured | ModelRenderMode::TexturedWireframe => {
                ModelShading::Textured
            }
        }
    }

    /// Pick `shading`, keeping the wireframe drawn over it as it was.
    /// Returns whether Game Shaders turned on or off, which reads the
    /// preview again.
    pub(in crate::app) fn set_shading(&mut self, shading: ModelShading) -> bool {
        let overlay = self.wireframe_overlay();
        self.render_mode = match shading {
            ModelShading::Wireframe => ModelRenderMode::Wireframe,
            ModelShading::Solid if overlay => ModelRenderMode::SolidWireframe,
            ModelShading::Solid => ModelRenderMode::Solid,
            _ if overlay => ModelRenderMode::TexturedWireframe,
            _ => ModelRenderMode::Textured,
        };
        let game_shaders = shading == ModelShading::GameShaders;
        let changed = self.game_shaders != game_shaders;
        self.game_shaders = game_shaders;
        changed
    }

    /// Whether a wireframe is drawn over the shaded surfaces.
    pub(in crate::app) fn wireframe_overlay(&self) -> bool {
        matches!(
            self.render_mode,
            ModelRenderMode::SolidWireframe | ModelRenderMode::TexturedWireframe
        )
    }

    /// Draw a wireframe over the shaded surfaces, or stop. Wireframe shading
    /// is nothing but the wireframe, so it is left as it is.
    pub(in crate::app) fn set_wireframe_overlay(&mut self, on: bool) {
        use ModelRenderMode::*;
        self.render_mode = match (self.render_mode, on) {
            (Solid | SolidWireframe, true) => SolidWireframe,
            (Solid | SolidWireframe, false) => Solid,
            (Textured | TexturedWireframe, true) => TexturedWireframe,
            (Textured | TexturedWireframe, false) => Textured,
            (Wireframe, _) => Wireframe,
        };
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum ModelTagPanelTab {
    #[default]
    Fields,
    ModelPreview,
    /// A weapon, vehicle or biped's HUD.
    HudPreview,
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::render_debug::{background_is_dark, grid_line_color};

    #[test]
    fn the_theme_s_backdrop_is_the_panel_s_and_grid_lines_stay_visible_on_it() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let backdrop = backdrop(ModelPreviewBackground::Theme, &visuals);
            assert_eq!(backdrop, visuals.panel_fill);
            let backdrop = [backdrop.r(), backdrop.g(), backdrop.b()].map(|value| f32::from(value) / 255.0);
            assert_eq!(background_is_dark(backdrop), visuals.dark_mode);
            let line = grid_line_color(backdrop);
            assert!((line[0] - backdrop[0]).abs() > 0.05);
            assert_eq!(line[0] > backdrop[0], visuals.dark_mode);
        }
    }

    /// The first object comes into the picture whole. One that takes its place while the user has turned, moved and zoomed the view
    /// is seen from the same side and as large, its middle where the other's was.
    #[test]
    fn a_reload_keeps_the_view() {
        let bounds = |middle: f32, half: f32| Aabb { min: [middle - half; 3], max: [middle + half; 3] };
        let mut state = ModelPreviewState::default();
        state.follow_bounds(None, bounds(0.0, 1.0));
        let ViewCamera::Orbit(first) = state.camera.clone() else { panic!("an object is orbited") };
        assert_eq!((first.center, first.scale), ([0.0; 3], 1.0));

        let moved = OrbitingCamera { center: [0.5, 0.0, 0.0], yaw: 1.0, scale: 4.0, ..first };
        state.camera = ViewCamera::Orbit(moved);
        state.follow_bounds(Some(bounds(0.0, 1.0)), bounds(2.0, 1.0));
        let ViewCamera::Orbit(now) = state.camera.clone() else { panic!("an object is orbited") };
        assert_eq!((now.yaw, now.pitch, now.scale, now.radius), (1.0, first.pitch, 4.0, first.radius));
        assert_eq!(now.center, [2.5, 2.0, 2.0]);
        assert!((now.depth_radius - first.depth_radius / 4.0).abs() < 1e-6);
    }

    /// A clip that was picked plays from the top; one that is decoded again after a load goes on where it was; one that would not
    /// decode is not tried again.
    #[test]
    fn a_clip_decoded_again_goes_on_where_it_was() {
        let mut playback = PreviewAnimationPlayback::default();
        assert_eq!(playback.awaiting_decode(), None);
        playback.pick(Some(3));
        assert_eq!(playback.awaiting_decode(), Some(3));
        playback.time = 1.5;
        playback.decode_again();
        assert!(playback.resume_on_decode);
        assert_eq!((playback.awaiting_decode(), playback.time), (Some(3), 1.5));
        playback.decoded(Err("no such clip".to_owned()));
        assert_eq!(playback.awaiting_decode(), None);
        assert!(!playback.playing);
    }

    #[test]
    fn shading_choices_keep_the_wireframe_overlay() {
        let mut state = ModelPreviewState::default();
        assert_eq!(state.shading(), ModelShading::Textured);
        state.set_wireframe_overlay(true);
        assert_eq!(state.render_mode, ModelRenderMode::TexturedWireframe);
        assert!(state.set_shading(ModelShading::GameShaders), "Game Shaders turned on");
        assert_eq!(state.shading(), ModelShading::GameShaders);
        assert!(state.wireframe_overlay());
        assert!(state.set_shading(ModelShading::Solid), "Game Shaders turned off");
        assert_eq!(state.render_mode, ModelRenderMode::SolidWireframe);
        assert!(!state.game_shaders);
        state.set_shading(ModelShading::Wireframe);
        state.set_wireframe_overlay(false);
        assert_eq!(state.render_mode, ModelRenderMode::Wireframe);
        assert!(!state.set_shading(ModelShading::Textured));
        assert_eq!(state.render_mode, ModelRenderMode::Textured);
    }

    #[test]
    fn preview_backgrounds_round_trip_their_names() {
        for background in ModelPreviewBackground::ALL {
            assert_eq!(
                ModelPreviewBackground::from_str(background.as_str()),
                Some(background)
            );
        }
        let theme = [0.1, 0.2, 0.3];
        assert_eq!(ModelPreviewBackground::Theme.color(theme), theme);
    }

    #[test]
    fn model_render_modes_select_expected_passes() {
        // Non-critical import errors are opt-in.
        assert!(!ModelPreviewState::default().show_non_critical_errors);
        assert!(RenderMode::from(ModelRenderMode::Solid).draws_shading());
        assert!(!RenderMode::from(ModelRenderMode::Solid).draws_wireframe());
        assert!(!ModelRenderMode::Solid.uses_textures());

        assert!(!RenderMode::from(ModelRenderMode::Wireframe).draws_shading());
        assert!(RenderMode::from(ModelRenderMode::Wireframe).draws_wireframe());

        assert!(RenderMode::from(ModelRenderMode::SolidWireframe).draws_shading());
        assert!(RenderMode::from(ModelRenderMode::SolidWireframe).draws_wireframe());
        assert!(RenderMode::from(ModelRenderMode::Textured).draws_shading());
        assert!(!RenderMode::from(ModelRenderMode::Textured).draws_wireframe());
        assert!(ModelRenderMode::Textured.uses_textures());
        assert!(RenderMode::from(ModelRenderMode::TexturedWireframe).draws_shading());
        assert!(RenderMode::from(ModelRenderMode::TexturedWireframe).draws_wireframe());
        assert!(ModelRenderMode::TexturedWireframe.uses_textures());
        assert_eq!(
            ModelPreviewState::default().render_mode,
            ModelRenderMode::Textured
        );
    }

    #[test]
    fn unavailable_textures_keep_the_wireframe_choice() {
        assert_eq!(
            ModelRenderMode::Textured.without_textures(),
            ModelRenderMode::Solid
        );
        assert_eq!(
            ModelRenderMode::TexturedWireframe.without_textures(),
            ModelRenderMode::SolidWireframe
        );
        assert_eq!(
            ModelRenderMode::Wireframe.without_textures(),
            ModelRenderMode::Wireframe
        );
    }

    /// What the user set is kept per object. Through a load of the same tag the opened object keeps its own, and a weapon in its
    /// hands keeps its own where the same weapon is in the same hand again, wherever the load lists it; another weapon in that hand
    /// starts as it is made, and so does nothing of a weapon that is gone. `BLAM_TEST_H3EK` names the kit.
    #[test]
    fn function_inputs_are_kept_per_object_and_carried_by_name() {
        use blam_sim::objects::object_definitions::ObjectDefinition;
        use blam_sim::objects::object_functions::FunctionName;
        use blam_sim::objects::object_placement::{ObjectOrigin, test_placed_object};
        use blam_tags::game::GameId;
        use blam_tags::math::matrix_math::IDENTITY_TRANSFORM;

        let Some(kit) = blam_sim::tag_files::test_kits::kit(GameId::Halo3) else { return };
        let tags = kit.tags();
        let definition = |group: &[u8; 4], path: &str| {
            tags.runtime::<ObjectDefinition>((group, path), &()).unwrap_or_else(|why| panic!("{path}: {why}"))
        };
        let definitions = vec![
            definition(b"bipd", r"objects\characters\masterchief\masterchief"),
            definition(b"weap", r"objects\weapons\rifle\assault_rifle\assault_rifle"),
            definition(b"weap", r"objects\weapons\rifle\battle_rifle\battle_rifle"),
        ];
        const RIFLE: u32 = 1;
        const BATTLE_RIFLE: u32 = 2;
        // The chief, then what is in his hands: `(hand, definition)`, in the order the load lists them.
        let level = |held: &[(u8, u32)]| {
            let mut objects = LevelObjects { definitions: definitions.clone(), ..Default::default() };
            let mut root = test_placed_object(0, "", IDENTITY_TRANSFORM);
            root.origin = ObjectOrigin::Opened;
            objects.objects.push(root);
            for &(hand, definition) in held {
                let mut weapon = test_placed_object(definition, "", IDENTITY_TRANSFORM);
                weapon.origin = ObjectOrigin::Held { hand };
                weapon.parent = Some(ObjectIndex(0));
                objects.objects.push(weapon);
            }
            objects
        };
        let set = |name: &str, value: f32| {
            let mut inputs = FunctionInputs::default();
            inputs.set(FunctionName::of(name), Some(value));
            inputs
        };
        let read = |inputs: &ObjectInputsOfLoad, object: u32, name: &str| {
            inputs.functions.get(&ObjectIndex(object)).and_then(|inputs| inputs.get(FunctionName::of(name)))
        };
        let from = level(&[(0, RIFLE), (1, BATTLE_RIFLE)]);
        let inputs = ObjectInputsOfLoad {
            functions: BTreeMap::from([
                (ObjectIndex(0), set("glow", 0.25)),
                (ObjectIndex(1), set("fire", 1.0)),
                (ObjectIndex(2), set("fire", 0.5)),
            ]),
            ..Default::default()
        };

        let listed_otherwise = inputs.clone().moved(&from, &level(&[(1, BATTLE_RIFLE), (0, RIFLE)]), 0.0);
        assert_eq!(read(&listed_otherwise, 0, "glow"), Some(0.25), "the opened object's own");
        assert_eq!(read(&listed_otherwise, 2, "fire"), Some(1.0), "the rifle, listed second now");
        assert_eq!(read(&listed_otherwise, 1, "fire"), Some(0.5), "the battle rifle, listed first now");

        let changed = inputs.moved(&from, &level(&[(0, BATTLE_RIFLE)]), 0.0);
        assert_eq!(read(&changed, 0, "glow"), Some(0.25));
        assert_eq!(changed.functions.len(), 1, "neither weapon's inputs go to another: {:?}", changed.functions.keys());
    }
}
