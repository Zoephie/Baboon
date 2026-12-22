//! preview application state.
//! It owns state types only; drawing them and acting on them belong to the feature's other modules.

use crate::app::model_preview::data::ModelPreviewData;
use blam_sim::animations::animation_playback::PreviewAnimationPlayback;
use std::collections::HashMap;

/// The Model Setup sidebar's width, in points, before it is dragged.
pub(in crate::app) const DEFAULT_MODEL_SETUP_WIDTH: f32 = 360.0;
/// The narrowest the sidebar is dragged to, and the widest it is saved at.
pub(in crate::app) const MIN_MODEL_SETUP_WIDTH: f32 = 240.0;
pub(in crate::app) const MAX_MODEL_SETUP_WIDTH: f32 = 1200.0;

/// Cross-frame model selection and camera state.
/// `loaded_key` prevents data and variant choices from being reused for a newly
/// selected document whose preview has not yet been resolved.
pub(in crate::app) struct ModelPreviewState {
    /// A `chud_definition` page's HUD Preview tab.
    pub(in crate::app) hud: crate::app::model_preview::hud::HudPreviewState,
    /// The new renderer's claim on its view (`next::host::state::GpuOwner`):
    /// dropped with this state (its tab closed), the view's state and what
    /// only it took from the shared GPU caches are freed.
    pub(in crate::app) gpu_owner: crate::app::model_preview::next::host::state::GpuOwner,
    pub(in crate::app) loaded_key: Option<String>,
    /// Identifies the base geometry/variant build currently running. A newer
    /// request replaces it; late worker replies are ignored by id.
    pub(in crate::app) preview_load_id: Option<u64>,
    pub(in crate::app) data: Option<Result<ModelPreviewData, String>>,
    /// The model as it was before a settings change (Game Shaders, a weapon)
    /// began loading it again: the page keeps drawing from it, and only the
    /// viewport waits on the load.
    pub(in crate::app) reloading: Option<ReloadingPreview>,
    /// The page as it was before that reload, still drawn beside the new
    /// model's viewport while what follows the load (its materials, its
    /// collision and physics, its weapons, its clip) arrives, so the
    /// sidebar and player change once, not card by card.
    pub(in crate::app) settling: Option<SettlingPreview>,
    /// The loose tag files the shown model was built from, by every job
    /// behind it: its tag, render model, shaders, bitmaps, overlays, weapons
    /// and clips. A new load starts a new list.
    pub(in crate::app) reads: crate::core::source::reads::ReadFiles,
    /// One of `reads` changed on disk (saved in Baboon, or outside it):
    /// load again, keeping the page up meanwhile as a settings change does.
    pub(in crate::app) reads_changed: bool,
    /// View > Show Unsaved Edits: draw other open tags' unsaved edits
    /// rather than their files. The tag pane keeps it in step with
    /// `GuiPrefs::model_preview_unsaved_edits`.
    pub(in crate::app) show_unsaved_edits: bool,
    /// Open tags' edits that differ from what the model was drawn with, and
    /// since when (UI clock): it loads again once they stop changing.
    pub(in crate::app) edits_seen: Option<(u64, f64)>,
    /// The open documents and reads (in short) when they were last found
    /// to match what was drawn: nothing to compare until either changes.
    pub(in crate::app) edits_checked: Option<u64>,
    pub(in crate::app) active_tab: ModelTagPanelTab,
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
    /// Campaign Evolved's settings.
    pub(in crate::app) campaign_evolved: super::campaign_evolved::CampaignEvolvedState,
    /// Bipeds: the weapon held, by path. They start with none.
    pub(in crate::app) weapon: Option<String>,
    /// Halo 2 and later bipeds: what the left hand holds.
    pub(in crate::app) secondary_weapon: Option<String>,
    /// The settings the cached `data` was built with: any changed, the
    /// preview reads again.
    pub(in crate::app) loaded: LoadSettings,
    /// Halo CE's and Halo 2's level of detail picked, lowest first; `None`
    /// for the highest. A view setting: never written to the tag.
    pub(in crate::app) detail_level: Option<usize>,
    /// The weapon picker opened before the unit's weapons were listed: the
    /// pane lists them on a worker (`maybe_request_unit_weapons`).
    pub(in crate::app) list_weapons: bool,
    /// Whether that listing is running.
    pub(in crate::app) weapons_pending: bool,
    /// What outlives the reload a weapon change or the Game Shaders toggle
    /// makes: the old geometry's id, for its function inputs, and the region
    /// selections. A variant pick's reload (a unit holding a weapon) carries
    /// the id alone ([`Self::carry_inputs_through_variant_reload`]).
    pub(in crate::app) reload_carry: Option<(u64, HashMap<String, ModelRegionSelection>)>,
    /// The clip selected before a reload, picked again by name once listed.
    pub(in crate::app) clip_after_load: Option<String>,
    /// The variant selected before a reload, or one just created, chosen
    /// again by name once loaded.
    pub(in crate::app) variant_after_load: Option<String>,
    /// The permutations picked by hand before a reload (those that differ
    /// from what the selected variant gives), picked again by name once
    /// loaded ([`super::selection::restore_region_picks`]).
    pub(in crate::app) regions_after_load: Option<HashMap<String, ModelRegionSelection>>,
    /// `.model` tags only: draw the collision overlay. A draw-time filter,
    /// not a rebuild — the overlay geometry is built once on a worker when
    /// the preview loads, so toggling is instant in both directions.
    pub(in crate::app) show_collision: bool,
    /// `.model` tags only: draw the physics overlay. Same contract.
    pub(in crate::app) show_physics: bool,
    /// A worker is building collision/physics overlays for the geometry with
    /// this id. Kept as the id, not a flag, so a reply for geometry a reload
    /// replaced cannot clear the request the reload's own load made.
    pub(in crate::app) overlays_pending: Option<u64>,
    /// The overlays are merged into `data` (or were found absent), so no
    /// further request is needed for this load.
    pub(in crate::app) overlays_loaded: bool,
    /// Scenario tags only: which entries of the `structure bsps` block are
    /// loaded into the composite preview. Empty until the user picks some —
    /// loading every BSP of a campaign scenario unasked would stall the pane.
    pub(in crate::app) scenario_bsp_selection: std::collections::BTreeSet<usize>,
    /// Decorator sets only: the patch their placements fill. Changing it lays
    /// the patch out again in place, with no load.
    pub(in crate::app) decorator_layout: super::decorators::Layout,
    pub(in crate::app) render_mode: ModelRenderMode,
    pub(in crate::app) show_backfaces: bool,
    /// Draw materials through the game's own passes.
    pub(in crate::app) game_shaders: bool,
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
    /// What the panel has set of a Halo 2 or later object's functions.
    pub(in crate::app) function_inputs: blam_sim::objects::object_functions::FunctionInputs,
    pub(in crate::app) jeep: Option<super::panel::vehicle::JeepSimulation>,
    /// The last play of each object's shield effects (by `geometry_id`),
    /// which runs its shield (`functions::shield`).
    pub(in crate::app) shield_plays: std::collections::HashMap<u64, blam_sim::objects::object_functions::ShieldPlay>,
    /// A texture-resolve job is running for the loaded model.
    pub(in crate::app) textures_pending: bool,
    /// `.model` overlays only: draw the render model itself. Off leaves just
    /// the collision/physics layers on screen — a frame-level filter, so
    /// toggling never rebuilds geometry.
    pub(in crate::app) show_render: bool,
    /// Draw the model's stand-in (Halo 3's and ODST's LOD render model).
    pub(in crate::app) show_lod_model: bool,
    /// Draw the model's imposter (Reach, Halo 2 Anniversary).
    pub(in crate::app) show_imposter: bool,
    /// Perspective projection (the default) instead of orthographic. A fixed
    /// 60° lens whose eye dollies toward the orbit point as the zoom grows,
    /// placed so the focus plane matches the orthographic framing exactly —
    /// toggling never jumps, and the zoom slider keeps one meaning in both.
    /// The tag pane keeps it in step with `GuiPrefs::model_preview_perspective`.
    pub(in crate::app) perspective: bool,
    /// Animation playback (selection, clock, decoded pose) for `.model`
    /// previews.
    pub(in crate::app) animation: PreviewAnimationPlayback,
    /// Scene sound's world clock and what the clip did since its last step
    /// (`panel::animation::publish_object_sound`).
    pub(in crate::app) scene_sound: crate::app::audio::scene::ObjectSoundState,
    /// Draw the world-unit ground grid at z = 0 under the geometry.
    pub(in crate::app) show_grid: bool,
    /// What the viewport is cleared to. The tag pane keeps it in step with
    /// `GuiPrefs::model_preview_background`.
    pub(in crate::app) background: ModelPreviewBackground,
    /// The footer's About button was pressed; the tag pane opens the Model
    /// Preview help page and clears it.
    pub(in crate::app) help_requested: bool,
    pub(in crate::app) scale: f32,
    pub(in crate::app) yaw: f32,
    pub(in crate::app) pitch: f32,
    /// World-space offset of the orbit point from the geometry's bounds
    /// center. Panning moves this, so the camera always orbits and zooms
    /// around what the user framed — screen-space panning made orbiting a
    /// BSP's far corner swing it offscreen.
    pub(in crate::app) focus: [f32; 3],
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
    /// The snapshot's scale over the viewport's size, as the preferences
    /// keep it.
    pub(in crate::app) snapshot_scale: f32,
    /// What the viewport drew last pass, for a snapshot of the frame on
    /// screen.
    pub(in crate::app) snapshot_source: Option<super::snapshot::SnapshotSource>,
    pub(in crate::app) snapshot: super::snapshot::SnapshotPhase,
    /// What a snapshot has to say, for the status bar.
    pub(in crate::app) snapshot_message: Option<crate::app::status::Status>,
    /// The shading the preferences keep has been taken, once, as the
    /// preview was made.
    pub(in crate::app) shading_from_prefs: bool,
    /// A shading was picked from the menu this pass, for the preferences to
    /// keep. A game's own fallback (Solid where it draws no textures) isn't.
    pub(in crate::app) shading_picked: bool,
    /// What keeps the materials as the Material Editor's shaders have them.
    pub(in crate::app) material_live: super::material_editor::MaterialLive,
    pub(in crate::app) material_note_memo: super::panel::MaterialNoteMemo,
    pub(in crate::app) permutation_memo: super::panel::PermutationMemo,
    /// Mesh identity and availability of its collision and physics layers.
    pub(in crate::app) overlay_layer_memo: Option<(u64, bool, bool)>,
}

/// The last loaded model and how its player stood, drawn while the same
/// model loads again with new settings.
pub(in crate::app) struct ReloadingPreview {
    pub(in crate::app) data: ModelPreviewData,
    pub(in crate::app) animation: blam_sim::animations::animation_playback::PreviewAnimationPlayback,
}

/// A reload's page before it, held until the new model's page is complete.
pub(in crate::app) struct SettlingPreview {
    pub(in crate::app) page: ReloadingPreview,
    /// When the panel first drew it, by the UI clock.
    pub(in crate::app) since: Option<f64>,
}

/// The longest the old page stands in for the new one, in seconds: what
/// follows a load can fail, and the page must not stay still for good.
const MAX_SETTLE_SECONDS: f64 = 3.0;

impl Default for ModelPreviewState {
    fn default() -> Self {
        Self {
            hud: Default::default(),
            gpu_owner: Default::default(),
            loaded_key: None,
            preview_load_id: None,
            reloading: None,
            reads: Default::default(),
            reads_changed: false,
            show_unsaved_edits: false,
            edits_seen: None,
            edits_checked: None,
            settling: None,
            data: None,
            active_tab: ModelTagPanelTab::Fields,
            new_variant_name: String::new(),
            selected_variant: None,
            region_selections: HashMap::new(),
            show_markers: false,
            show_errors: false,
            show_non_critical_errors: false,
            show_armature: false,
            pose: Default::default(),
            show_bounding_sphere: false,
            bounding_sphere: None,
            marker_filter: String::new(),
            campaign_evolved: Default::default(),
            weapon: None,
            secondary_weapon: None,
            loaded: LoadSettings::default(),
            detail_level: None,
            list_weapons: false,
            weapons_pending: false,
            reload_carry: None,
            clip_after_load: None,
            variant_after_load: None,
            regions_after_load: None,
            show_collision: false,
            show_physics: false,
            overlays_pending: None,
            overlays_loaded: false,
            scenario_bsp_selection: std::collections::BTreeSet::new(),
            decorator_layout: Default::default(),
            render_mode: ModelRenderMode::Textured,
            show_backfaces: false,
            game_shaders: false,
            default_lights: false,
            light_follows_camera: true,
            active_camo: false,
            bloom: true,
            self_shadow: false,
            prt: true,
            visr: false,
            ce: Default::default(),
            function_inputs: Default::default(),
            jeep: None,
            shield_plays: Default::default(),
            textures_pending: false,
            show_render: true,
            show_lod_model: false,
            show_imposter: false,
            perspective: true,
            animation: PreviewAnimationPlayback::default(),
            scene_sound: Default::default(),
            show_grid: true,
            background: ModelPreviewBackground::Theme,
            help_requested: false,
            scale: 1.0,
            yaw: DEFAULT_YAW,
            pitch: DEFAULT_PITCH,
            focus: [0.0; 3],
            material_editor: None,
            material_editor_closed: None,
            material_slot: None,
            material_content_height: None,
            snapshot_scale: 1.0,
            snapshot_source: None,
            snapshot: Default::default(),
            snapshot_message: None,
            shading_from_prefs: false,
            shading_picked: false,
            material_live: Default::default(),
            material_note_memo: Default::default(),
            permutation_memo: Default::default(),
            overlay_layer_memo: None,
        }
    }
}

/// The camera's yaw a fresh preview, or a reset view, starts at.
pub(in crate::app::model_preview) const DEFAULT_YAW: f32 = -0.45;
/// The camera's pitch a fresh preview, or a reset view, starts at.
pub(in crate::app::model_preview) const DEFAULT_PITCH: f32 = 0.25;

impl ModelPreviewState {
    /// The camera back where a fresh preview starts: its default angle,
    /// focused on the origin, at scale 1.
    pub(in crate::app::model_preview) fn reset_view(&mut self) {
        self.yaw = DEFAULT_YAW;
        self.pitch = DEFAULT_PITCH;
        self.focus = [0.0; 3];
        self.scale = 1.0;
    }

    /// Forget the loaded preview and any load in flight, so the next frame
    /// rebuilds from the document as it is now. Dropping the pending load
    /// matters after an edit: its worker is parsing the bytes from before it.
    pub(in crate::app) fn invalidate_load(&mut self) {
        self.remember_selection();
        self.loaded_key = None;
        self.data = None;
        self.reloading = None;
        self.settling = None;
        self.preview_load_id = None;
        // The last frame drawn belongs to the model being replaced: a
        // snapshot must not copy it, and it holds that model's geometry.
        self.snapshot_source = None;
        self.material_note_memo = Default::default();
        self.permutation_memo = Default::default();
        self.overlay_layer_memo = None;
    }

    /// Keep what the panel set of the load of `from` for `data`, which reads
    /// the same object again: Halo CE's inputs, the later games' by name (a
    /// name only the old weapon had is carried too, and reads nothing) and
    /// the vehicle simulation. Each load makes a new geometry id, and all of
    /// it is keyed by that.
    pub(in crate::app::model_preview) fn carry_function_inputs(&mut self, from: u64, data: &ModelPreviewData) {
        self.ce.carry_function_inputs(from, data.geometry_id);
        self.function_inputs.carry(from, data.geometry_id);
        super::panel::vehicle::carry_jeep(self, from, data);
    }

    /// Drop the function inputs of every object but those `live` names (the
    /// loaded geometry, and the settling page's while it still draws): an
    /// earlier load's geometry id is never drawn again, so what was set for
    /// it is read by nothing.
    pub(in crate::app::model_preview) fn forget_function_inputs_except(&mut self, live: &[u64]) {
        self.function_inputs.retain_objects(live);
        if self.jeep.is_some_and(|jeep| !live.contains(&jeep.geometry)) {
            self.jeep = None;
        }
        self.ce.function_inputs.retain(|(geometry_id, _), _| live.contains(geometry_id));
    }

    /// Whether the new model's page, `data`, has what the old one showed:
    /// its materials (which the Object Functions card reads), its
    /// collision and physics, its weapons and its clip. At `now`, a page
    /// held past [`MAX_SETTLE_SECONDS`] counts as settled.
    pub(in crate::app) fn page_settled(
        &self,
        settling: &SettlingPreview,
        data: &ModelPreviewData,
        now: f64,
    ) -> bool {
        if settling.since.is_some_and(|since| now - since > MAX_SETTLE_SECONDS) {
            return true;
        }
        let had_overlays = settling.page.data.model.batches.iter().any(|batch| {
            matches!(batch.layer, blam_sim::models::models::RenderModelLayer::Collision | blam_sim::models::models::RenderModelLayer::Physics)
        });
        let materials = !self.render_mode.uses_textures()
            || data.model.materials.is_empty()
            || data.textures_for(self.game_shaders).is_some();
        let overlays = !had_overlays || self.overlays_loaded;
        let weapons = !self.list_weapons && !self.weapons_pending;
        let clip = !self.animation.resume_on_decode;
        materials && overlays && weapons && clip
    }

    /// Note the clip, variant and hand-picked permutations selected, by
    /// name, for the reload to choose again; what is noted already (a
    /// weapon change's clip, a variant just created) stays. The page's
    /// function inputs ride the reload too ([`Self::reload_carry`]): a
    /// refresh of the same model keeps what the user set.
    pub(in crate::app) fn remember_selection(&mut self) {
        let Some(Ok(data)) = &self.data else {
            return;
        };
        let animations = data.animations.as_deref().map_or(&[][..], Vec::as_slice);
        let clip = self
            .animation
            .selected
            .and_then(|index| Some(animations.get(index)?.name.clone()));
        let variant = self
            .selected_variant
            .and_then(|index| Some(data.variants.get(index)?.name.clone()));
        if self.clip_after_load.is_none() {
            self.clip_after_load = clip;
        }
        if self.variant_after_load.is_none() {
            self.variant_after_load = variant;
        }
        if self.regions_after_load.is_none() {
            self.regions_after_load =
                Some(super::selection::picks_beyond_variant(data, self.selected_variant, &self.region_selections));
        }
        if self.reload_carry.is_none() {
            self.reload_carry = Some((data.geometry_id, HashMap::new()));
        }
    }

    /// The selection on a load of `data` landing: the variant noted before
    /// a reload, by name, else the canonical one (named `default`, else the
    /// first); then the permutations picked by hand, by name, where the
    /// model still has them. Opening a model fresh notes nothing, so it
    /// starts at its default.
    pub(in crate::app::model_preview) fn choose_selection_after_load(&mut self, data: &ModelPreviewData) {
        let remembered = self
            .variant_after_load
            .take()
            .and_then(|name| data.variants.iter().position(|variant| variant.name == name));
        let variant = remembered.or_else(|| super::selection::default_variant_index(data));
        super::selection::reset_model_preview_selection(self, data, variant);
        if let Some(picks) = self.regions_after_load.take() {
            super::selection::restore_region_picks(data, &mut self.region_selections, picks);
        }
    }

    /// Before a load of the same model read with `weapon_variant`
    /// ([`Self::weapon_variant`]): when that differs from the variant the
    /// held weapons were last attached under (a variant picked while a unit
    /// holds a weapon, which reloads it to attach them there again), the
    /// page's function inputs ride the reload as a weapon change's do
    /// ([`Self::reload_carry`], read when the load lands: Halo 2's
    /// `function_inputs` are keyed by the geometry id each load makes new,
    /// so without the carry the Object Functions card and the sound would
    /// fall back to rest). No region selections are carried: the pick's own
    /// stand. A carry already noted (a weapon change, the Game Shaders
    /// toggle) is kept as it is.
    pub(in crate::app) fn carry_inputs_through_variant_reload(&mut self, weapon_variant: Option<&str>) {
        if self.reload_carry.is_some() || self.loaded.weapon_variant.as_deref() == weapon_variant {
            return;
        }
        let Some(Ok(data)) = &self.data else {
            return;
        };
        self.reload_carry = Some((data.geometry_id, HashMap::new()));
    }

    /// The variant a held weapon is attached under: the picked variant's
    /// name (`""` for the base selection, which the attach takes as the
    /// object's default), while a weapon is held; `None` while none is.
    /// The hand marker is found among that variant's markers, as the sound
    /// plan finds it for the same pick, so a variant picked after the load
    /// asks for a load that attaches the weapons there again
    /// (`ObjectLoad::attach_unit_weapons`). While no loaded page is in
    /// `data` (a load in flight) the last load's answer stands, so the
    /// request is not asked for twice.
    pub(in crate::app) fn weapon_variant(&self) -> Option<String> {
        if self.weapon.is_none() && self.secondary_weapon.is_none() {
            return None;
        }
        match &self.data {
            Some(Ok(data)) => Some(self.selected_variant.and_then(|index| Some(data.variants.get(index)?.name.clone())).unwrap_or_default()),
            _ => self.loaded.weapon_variant.clone(),
        }
    }

    /// Whether the cached preview no longer matches what the panel should
    /// show — a different tag, or a load-affecting setting that changed.
    /// One predicate for the panel's spinner gate and the loader's early
    /// return, so the two can never disagree about what needs a rebuild.
    pub(in crate::app) fn needs_preview_load(&self, entry_key: &str) -> bool {
        self.data.is_none() || !self.load_settings_match(entry_key)
    }

    /// Whether the last load asked for was of `entry_key` with every
    /// setting as it is now. The loader asks this before starting one, so
    /// a setting that marks the page out of date always starts its load.
    pub(in crate::app) fn load_settings_match(&self, entry_key: &str) -> bool {
        self.loaded_key.as_deref() == Some(entry_key)
            && !self.reads_changed
            && self.campaign_evolved.loaded_as_set()
            && self.loaded.is_requested_by(self)
            && self.ce_marker_picks_match()
    }

    /// Whether a Halo CE object's markers were found under the permutations
    /// the panel shows: `object_get_marker_by_name` finds only theirs.
    fn ce_marker_picks_match(&self) -> bool {
        match &self.data {
            Some(Ok(data)) => data.ce.marker_picks.as_ref().is_none_or(|loaded| {
                blam_sim::objects::object_markers_halo1::picks_match(loaded, &self.region_selections)
            }),
            _ => true,
        }
    }
}

/// What a load is read with, of the settings the panel changes: the held
/// weapons, Game Shaders (`TagReader::game_shaders`), the level of detail and
/// a scenario's BSPs.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::app) struct LoadSettings {
    pub(in crate::app) weapon: Option<String>,
    pub(in crate::app) secondary_weapon: Option<String>,
    pub(in crate::app) game_shaders: bool,
    pub(in crate::app) detail_level: Option<usize>,
    pub(in crate::app) scenario_selection: std::collections::BTreeSet<usize>,
    /// The variant the held weapons were attached under
    /// ([`ModelPreviewState::weapon_variant`]); `None` while none is held.
    pub(in crate::app) weapon_variant: Option<String>,
}

impl LoadSettings {
    /// Whether these are what `state` asks for now.
    pub(in crate::app) fn is_requested_by(&self, state: &ModelPreviewState) -> bool {
        self.weapon == state.weapon
            && self.secondary_weapon == state.secondary_weapon
            && self.weapon_variant == state.weapon_variant()
            && self.game_shaders == state.game_shaders
            && self.detail_level == state.detail_level
            && self.scenario_selection == state.scenario_bsp_selection
    }
}

#[cfg(test)]
impl ModelPreviewState {
    /// A state showing an empty preview of `entry_key` as loaded, for a test
    /// that draws the panel around it.
    pub(in crate::app) fn loaded_empty_for_test(entry_key: &str) -> Self {
        // One region, so the sidebar has its Permutations card.
        let preview = blam_sim::models::models::LoadedRenderModel {
            regions: vec![blam_sim::models::render_model_markers::RenderModelPreviewRegion {
                name: "body".into(),
                permutations: vec!["base".into()],
            }],
            ..Default::default()
        };
        let data = crate::app::model_preview::data::model_preview_data(
            entry_key.to_owned(),
            entry_key.to_owned(),
            preview,
            Vec::new(),
        );
        let mut state = Self {
            active_tab: ModelTagPanelTab::ModelPreview,
            loaded_key: Some(entry_key.to_owned()),
            data: Some(Ok(data)),
            ..Self::default()
        };
        state.campaign_evolved.loaded_high_detail = state.campaign_evolved.high_detail;
        state
    }

    /// The Material Editor open on the first material the preview lists, as
    /// picking it from the dropdown leaves it.
    pub(in crate::app) fn open_material_editor_for_test(&mut self) {
        let first = match &self.data {
            Some(Ok(data)) => super::material_editor::editor_materials(&data.model).first().map(|material| material.key.clone()),
            _ => None,
        };
        self.material_editor = Some(super::material_editor::MaterialEditorState { selected: first, ..Default::default() });
    }

    /// [`Self::loaded_empty_for_test`], drawing a part with each of
    /// `shaders`, `(group, path)`, under its own region.
    pub(in crate::app) fn loaded_with_shaders_for_test(entry_key: &str, shaders: &[(&[u8; 4], &str)]) -> Self {
        let mut state = Self::loaded_empty_for_test(entry_key);
        let Some(Ok(data)) = state.data.as_mut() else { unreachable!() };
        let mut preview = (*data.model).clone();
        for (index, (group, path)) in shaders.iter().enumerate() {
            preview.materials.push(blam_sim::models::models::RenderModelMaterial {
                shader_path: (*path).to_owned(),
                shader_group: u32::from_be_bytes(**group),
                ..Default::default()
            });
            preview.batches.push(blam_sim::models::models::RenderModelBatch {
                region_name: "body".to_owned(),
                permutation_name: "base".to_owned(),
                material_index: index as u16,
                ..Default::default()
            });
        }
        data.model = std::sync::Arc::new(preview);
        state
    }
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

impl From<ModelRenderMode> for blam_render::render::render::RenderMode {
    fn from(mode: ModelRenderMode) -> Self {
        use blam_render::render::render::RenderMode;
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum ModelTagPanelTab {
    Fields,
    ModelPreview,
    /// A weapon, vehicle or biped's HUD.
    HudPreview,
}

use blam_sim::models::render_model_markers::ModelRegionSelection;

#[cfg(test)]
mod tests {
    use super::*;

    /// A Halo CE object's markers are found under the permutations shown,
    /// so a pick in a region it found them under loads it again; one
    /// elsewhere does not.
    #[test]
    fn a_pick_that_moves_a_ce_marker_asks_for_a_load() {
        let mut state = ModelPreviewState::loaded_empty_for_test("x.vehicle");
        let pick = |permutation: &str| ModelRegionSelection {
            enabled: true,
            permutation: permutation.to_owned(),
        };
        state.region_selections.insert("body".into(), pick("base"));
        state.region_selections.insert("arm".into(), pick("base"));
        if let Some(Ok(data)) = &mut state.data {
            data.ce.marker_picks = Some(vec![("body".into(), Some("base".into()))]);
        }
        assert!(state.load_settings_match("x.vehicle"));
        state.region_selections.insert("arm".into(), pick("other"));
        assert!(
            state.load_settings_match("x.vehicle"),
            "the arm moves no marker"
        );
        state
            .region_selections
            .insert("body".into(), pick("damaged"));
        assert!(!state.load_settings_match("x.vehicle"));
    }

    /// A snapshot source is the frame of the geometry it was drawn from: a
    /// reload's frame is not it, and a reload drops it.
    #[test]
    fn a_reload_retires_the_snapshot_source_of_the_model_it_replaces() {
        let frame_of = |state: &ModelPreviewState| {
            let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
            let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(64.0, 64.0));
            crate::app::model_preview::frame::build_frame(data, state, rect, 0.0, [0.0; 3], &[])
        };
        let mut state = ModelPreviewState::loaded_empty_for_test("x.vehicle");
        let old = frame_of(&state);
        let source = crate::app::model_preview::snapshot::SnapshotSource {
            frame: std::sync::Arc::new(old.clone()),
            points: eframe::egui::vec2(64.0, 64.0),
            pixels_per_point: 1.0,
            helpers: Vec::new(),
        };
        assert!(source.shows(old.geometry_id, old.textures_id));
        let reloaded = frame_of(&ModelPreviewState::loaded_empty_for_test("x.vehicle"));
        assert!(!source.shows(reloaded.geometry_id, reloaded.textures_id));
        state.snapshot_source = Some(source);
        state.invalidate_load();
        assert!(state.snapshot_source.is_none());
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
        use blam_render::render::render::RenderMode;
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

    /// A model with a `body` region of `permutations` and an `arm` region,
    /// and `variants` (name, the `arm` permutation each picks), as a load
    /// of it gives.
    fn model_of(permutations: &[&str], variants: &[(&str, &str)]) -> ModelPreviewData {
        use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
        let region = |name: &str, permutations: &[&str]| RenderModelPreviewRegion {
            name: name.to_owned(),
            permutations: permutations.iter().map(|permutation| (*permutation).to_owned()).collect(),
        };
        let preview = blam_sim::models::models::LoadedRenderModel {
            regions: vec![region("body", permutations), region("arm", &["base", "other"])],
            ..Default::default()
        };
        let variant = |name: &str, arm: &str| blam_sim::models::models::ModelVariant {
            name: name.to_owned(),
            regions: [("arm".to_owned(), arm.to_owned())].into_iter().collect(),
            hidden_regions: Default::default(),
            muted_nodes: Vec::new(),
        };
        crate::app::model_preview::data::model_preview_data(
            "x.model".to_owned(),
            "x.render_model".to_owned(),
            preview,
            variants.iter().map(|(name, arm)| variant(name, arm)).collect(),
        )
    }

    fn two_region_model(permutations: &[&str]) -> ModelPreviewData {
        model_of(permutations, &[("default", "base"), ("mp", "other")])
    }

    /// Pick `variant` as the Permutations card does.
    fn pick_variant(state: &mut ModelPreviewState, variant: usize) {
        let data = match &state.data {
            Some(Ok(data)) => data.clone(),
            _ => unreachable!(),
        };
        crate::app::model_preview::selection::reset_model_preview_selection(state, &data, Some(variant));
    }

    /// `x.model` loaded as `data`, its selection chosen as a load landing
    /// chooses it.
    fn loaded(data: ModelPreviewData) -> ModelPreviewState {
        let mut state = ModelPreviewState { loaded_key: Some("x.model".to_owned()), ..Default::default() };
        state.choose_selection_after_load(&data);
        state.data = Some(Ok(data));
        state
    }

    /// The same model reloaded (a bitmap it reads recompiled, Refresh):
    /// `data`, its selection chosen as the load landing chooses it.
    fn reload(state: &mut ModelPreviewState, data: ModelPreviewData) {
        state.invalidate_load();
        state.choose_selection_after_load(&data);
        state.data = Some(Ok(data));
    }

    fn variant_name(state: &ModelPreviewState) -> Option<String> {
        let Some(Ok(data)) = &state.data else { unreachable!() };
        state.selected_variant.map(|index| data.variants[index].name.clone())
    }

    /// A reload of the same model keeps the variant and the permutations
    /// picked by hand, by name, though the reload lists them in another
    /// order; the function inputs ride it too.
    #[test]
    fn a_reload_keeps_the_picked_variant_and_permutations_by_name() {
        let mut state = loaded(two_region_model(&["base", "damaged"]));
        assert_eq!(variant_name(&state).as_deref(), Some("default"), "a fresh model starts at its default");
        assert!(state.regions_after_load.is_none() && state.variant_after_load.is_none(), "nothing noted for a fresh model");
        assert_eq!(state.region_selections["body"].permutation, "base");
        // Pick `mp`, then `body`'s `damaged` by hand.
        let Some(Ok(data)) = &state.data else { unreachable!() };
        let geometry_id = data.geometry_id;
        pick_variant(&mut state, 1);
        state.region_selections.get_mut("body").unwrap().permutation = "damaged".to_owned();

        // The reload lists `body`'s permutations, and the variants, anew.
        reload(&mut state, model_of(&["base", "burnt", "damaged"], &[("mp", "other"), ("default", "base")]));
        assert_eq!(variant_name(&state).as_deref(), Some("mp"));
        assert_eq!(state.region_selections["arm"].permutation, "other", "the variant's own pick");
        assert_eq!(state.region_selections["body"].permutation, "damaged", "the hand pick");
        assert!(state.region_selections.values().all(|selection| selection.enabled));
        assert_eq!(state.reload_carry.as_ref().map(|(id, _)| *id), Some(geometry_id), "the old geometry's function inputs ride the reload");
    }

    /// A permutation picked by hand that the reload no longer has (renamed
    /// or removed) falls back to what the variant gives; a region hidden by
    /// hand stays hidden; a region gone is dropped.
    #[test]
    fn a_reload_drops_a_pick_the_model_no_longer_has() {
        let mut state = loaded(two_region_model(&["base", "damaged"]));
        state.region_selections.get_mut("body").unwrap().permutation = "damaged".to_owned();
        state.region_selections.get_mut("arm").unwrap().enabled = false;
        reload(&mut state, two_region_model(&["base", "broken"]));
        assert_eq!(variant_name(&state).as_deref(), Some("default"));
        assert_eq!(state.region_selections["body"], ModelRegionSelection { enabled: true, permutation: "base".to_owned() }, "the default permutation");
        assert!(!state.region_selections["arm"].enabled, "hidden by hand");

        // A variant the reload no longer has: the default.
        let mut state = loaded(two_region_model(&["base"]));
        pick_variant(&mut state, 1);
        reload(&mut state, model_of(&["base"], &[("default", "base"), ("multiplayer", "other")]));
        assert_eq!(variant_name(&state).as_deref(), Some("default"));
        assert_eq!(state.region_selections["arm"].permutation, "base", "the mp variant's pick is not the user's");
    }
}
