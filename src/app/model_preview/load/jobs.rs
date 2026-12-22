//! The preview and overlay workers: the requests the UI starts and the handlers for what they send back.

use crate::app::Baboon;
use crate::app::kits::KitStamp;
use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::data::NEXT_MODEL_GEOMETRY_ID;
use blam_sim::models::models::LoadedRenderModel;
use crate::app::model_preview::state::ModelPreviewState;
use crate::app::model_preview::state::ModelTagPanelTab;
use blam_sim::animations::animation_playback::PreviewAnimationPlayback;
use crate::app::model_preview::selection::compute_variant_selection;
use crate::app::TagEntry;
use crate::app::TagSource;
use crate::app::shell::WorkerMessage;
use crate::app::shell::spawn_worker;
use crate::app::editor::is_object_family_group;
use crate::app::read_entry;
use blam_tags::TagFile;
use eframe::egui;
use super::load_model_preview;
use crate::core::source::TagEntryLocation;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use super::merge::merge_preview_append;
use blam_render::render_methods::render_method_submit::ResolvedMaterial;
use crate::app::model_preview::materials::resolve_model_textures;
use super::overlays::{Overlay, OverlaySkeleton, hlmt_collision_overlay, hlmt_physics_overlay};
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// A preview with its collision and physics overlays merged in, by the
/// worker that built them, and the preview it merged them into.
pub(in crate::app) struct MergedOverlays {
    pub(in crate::app) base: Arc<LoadedRenderModel>,
    pub(in crate::app) merged: Arc<LoadedRenderModel>,
}

#[cfg(test)]
impl MergedOverlays {
    /// What the worker sends for overlays built against `base`.
    pub(in crate::app::model_preview) fn for_test(
        base: &Arc<LoadedRenderModel>,
        collision: Option<&LoadedRenderModel>,
        physics: Option<&LoadedRenderModel>,
    ) -> Self {
        Self { base: Arc::clone(base), merged: Arc::new(merge_overlays(base, collision, physics)) }
    }
}

/// `preview` with `collision` and `physics` appended, and the physics model's
/// joint limits: what the worker merges.
fn merge_overlays(
    preview: &LoadedRenderModel,
    collision: Option<&LoadedRenderModel>,
    physics: Option<&LoadedRenderModel>,
) -> LoadedRenderModel {
    let mut merged = preview.clone();
    if let Some(overlay) = collision {
        merge_preview_append(&mut merged, overlay);
    }
    if let Some(overlay) = physics {
        merge_preview_append(&mut merged, overlay);
        merged.joint_limits.clone_from(&overlay.joint_limits);
    }
    merged
}

impl Baboon {
    /// Start building a loaded `.model` preview's collision/physics overlays
    /// on a worker, once per load.
    ///
    /// Building them inline froze the frame: every toggle re-read the
    /// collision and physics tags, re-walked the collision BSP, and
    /// re-tessellated the shapes — on the UI thread, in both directions.
    /// Built here instead, the merged geometry sits in memory for the
    /// document's lifetime and the toggles become draw-time filters.
    /// Idempotent and cheap to call every frame, like the texture request
    /// beside it.
    pub(in crate::app) fn maybe_request_model_overlays(
        &mut self,
        kit_index: usize,
        key: &str,
        ctx: &egui::Context,
    ) -> bool {
        let kit = &self.model.kits[kit_index];
        let view = &self.views[kit.id];
        let Some(state) = view.caches.model_previews.get(key) else {
            return false;
        };
        if state.overlays_loaded || state.overlays_pending.is_some() {
            return false;
        }
        let Some(Ok(data)) = state.data.as_ref() else {
            return false;
        };
        let geometry_id = data.geometry_id;
        // Merged on the worker: a deep copy of a big model is a hitch on the
        // UI thread, which then only swaps the result in.
        let base = Arc::clone(&data.model);
        let Some(entry) = kit.entry_for_key(key).cloned() else {
            return false;
        };
        if entry.group_tag != u32::from_be_bytes(*b"hlmt")
            && !is_object_family_group(
                entry.group_tag,
                kit.source.as_ref().and_then(|source| source.game),
            )
        {
            return false;
        }
        let Some(source) = kit.source.as_ref().map(|source| source.source.clone()) else {
            return false;
        };
        // Read as the base load reads it, unsaved edits and all.
        let edits = crate::app::model_preview::load::opened_tag(kit.parsed_tags.get(key));
        let stamp = KitStamp {
            kit: kit.id,
            generation: kit.generation,
        };
        if let Some(state) = self.views[self.model.kits[kit_index].id]
            .caches
            .model_previews
            .get_mut(key)
        {
            state.overlays_pending = Some(geometry_id);
        }

        // Through `spawn_worker` like every preview worker: a panicking tag
        // must still send its message or the pending flag sticks and the
        // overlays never arrive.
        let reads = self.model_preview_reads(kit_index, key);
        let (key, panic_key) = (key.to_owned(), key.to_owned());
        // A model that will not read again (changed since the base load) is
        // a note, not silently no overlays.
        let build = move || -> Result<Option<(Overlay, Overlay)>, String> {
            let model = crate::app::model_preview::load::read_opened_tag(&source, &entry, edits)
                .map_err(|error| format!("the collision and physics overlays: {error}"))?;
            // The overlays are a load of their own.
            let reader = crate::app::model_preview::load::TagReader::new(&source);
            if let Some(overlays) = super::games::own_object_overlays(&model, &reader) {
                return Ok(Some(overlays));
            }
            let model = crate::app::model_preview::load::preview_model_tag(&source, &model)
                .map_err(|error| format!("the collision and physics overlays: {error}"))?
                .map_or(model, Arc::new);
            // Classic models only: a Campaign Evolved hlmt previews
            // through Unreal geometry and hides the overlay toggles.
            if model.root().read_tag_ref_with_group("render model").is_none() {
                return Ok(None);
            }
            let skeleton = OverlaySkeleton::new();
            Ok(Some((
                hlmt_collision_overlay(&model, &reader, &skeleton),
                hlmt_physics_overlay(&model, &reader, &skeleton),
            )))
        };
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let _recording = crate::core::source::reads::record_reads(&reads);
                let mut notes = Vec::new();
                let (collision, physics) = match build() {
                    Ok(overlays) => overlays.unwrap_or((Ok(None), Ok(None))),
                    Err(error) => {
                        notes.push(error);
                        (Ok(None), Ok(None))
                    }
                };
                let mut kept = |overlay: Overlay| {
                    overlay.unwrap_or_else(|error| {
                        notes.push(error);
                        None
                    })
                };
                let (collision, physics) = (kept(collision), kept(physics));
                let merged = (collision.is_some() || physics.is_some()).then(|| {
                    let merged = merge_overlays(&base, collision.as_ref(), physics.as_ref());
                    MergedOverlays { base, merged: Arc::new(merged) }
                });
                WorkerMessage::ModelOverlaysBuilt {
                    stamp,
                    key,
                    geometry_id,
                    notes,
                    merged: merged.map(Box::new),
                }
            },
            move |panic| WorkerMessage::ModelOverlaysBuilt {
                stamp,
                key: panic_key,
                geometry_id,
                notes: vec![format!(
                    "the collision and physics overlays: the builder crashed ({panic})"
                )],
                merged: None,
            },
        );
        true
    }

    /// Tag files changed on disk (saved here, or seen by the folder watch):
    /// load again any of the kit's previews built from one of them. The page
    /// stays up while it loads, as it does for a settings change. A
    /// preview's own tag is left out: its document already carries it.
    pub(in crate::app) fn reload_previews_reading(
        &mut self,
        kit_index: usize,
        changed: &crate::core::source::reads::Changed,
        ctx: &egui::Context,
    ) {
        use crate::core::source::reads::file_key;
        let kit = &self.model.kits[kit_index];
        let mut any = false;
        for (key, state) in self.views[kit.id].caches.model_previews.iter_mut() {
            if state.reads_changed || state.loaded_key.as_deref() != Some(key.as_str()) {
                continue;
            }
            let own = kit.entry_for_key(key).and_then(|entry| match &entry.location {
                TagEntryLocation::LooseFile(path) => Some(file_key(path)),
                _ => None,
            });
            if state.reads.any_changed(changed, own.as_deref()) {
                state.reads_changed = true;
                any = true;
            }
        }
        if any {
            ctx.request_repaint();
        }
    }

    /// With View > Show Unsaved Edits on, load a preview again once the open
    /// tags it was drawn from have changed and then stayed put for a moment:
    /// edited further, or reverted, reloaded or closed (its edits discarded),
    /// so it never keeps drawing edits no tag holds any more.
    pub(in crate::app) fn check_previews_for_unsaved_edits(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|input| input.time);
        self.check_previews_for_unsaved_edits_at(now, ctx);
    }

    /// [`Self::check_previews_for_unsaved_edits`] at `now`, by the UI clock.
    pub(in crate::app) fn check_previews_for_unsaved_edits_at(&mut self, now: f64, ctx: &egui::Context) {
        use crate::core::source::reads::{OpenDocument, file_key};
        for kit_index in 0..self.model.kits.len() {
            let kit = &self.model.kits[kit_index];
            let previews = &mut self.views[kit.id].caches.model_previews;
            if !previews.values().any(|state| state.show_unsaved_edits) {
                continue;
            }
            let loose_file = |key: &str| match &kit.entry_for_key(key)?.location {
                TagEntryLocation::LooseFile(path) => Some(file_key(path)),
                _ => None,
            };
            // What the open documents hold, cheaply, so a preview already
            // checked against them is not compared again every frame.
            let documents = kit.parsed_tags.values().fold(kit.parsed_tags.len() as u64, |sum, document| {
                let mut hasher = DefaultHasher::new();
                (document.content_stamp(), document.dirty.is_set()).hash(&mut hasher);
                sum ^ hasher.finish()
            });
            let mut open: Option<HashMap<String, OpenDocument>> = None;
            for (key, state) in previews.iter_mut() {
                let settled = state.loaded_key.as_deref() == Some(key.as_str())
                    && state.data.is_some()
                    && state.preview_load_id.is_none();
                if !state.show_unsaved_edits || state.reads_changed || !settled {
                    state.edits_seen = None;
                    continue;
                }
                // Jobs that follow the load (textures, clips) add reads.
                let checked = documents ^ (state.reads.len() as u64).rotate_left(32);
                if state.edits_seen.is_none() && state.edits_checked == Some(checked) {
                    continue;
                }
                let open = open.get_or_insert_with(|| {
                    kit.parsed_tags
                        .iter()
                        .filter_map(|(key, document)| {
                            let stamp = document.content_stamp();
                            Some((loose_file(key)?, OpenDocument { stamp, dirty: document.dirty.is_set() }))
                        })
                        .collect()
                });
                let own = loose_file(key);
                let Some(difference) = state.reads.edits_out_of_date(open, own.as_deref()) else {
                    state.edits_seen = None;
                    state.edits_checked = Some(checked);
                    continue;
                };
                state.edits_checked = None;
                match state.edits_seen {
                    Some((seen, since)) if seen == difference => {
                        if now - since >= UNSAVED_EDITS_QUIET {
                            state.edits_seen = None;
                            state.reads_changed = true;
                            ctx.request_repaint();
                        }
                    }
                    _ => {
                        state.edits_seen = Some((difference, now));
                        ctx.request_repaint_after(std::time::Duration::from_secs_f64(UNSAVED_EDITS_QUIET + 0.05));
                    }
                }
            }
        }
    }

    /// The list a preview's jobs note their reads in. Each job turns it on
    /// for its own thread, so a save of any tag they read reloads the model.
    /// The files the load took from open documents are taken from them again,
    /// as they stand now (shared, not copied): the job drops them when done.
    pub(in crate::app) fn model_preview_reads(
        &self,
        kit_index: usize,
        key: &str,
    ) -> crate::core::source::reads::ReadFiles {
        let kit = &self.model.kits[kit_index];
        let Some(state) = self.views[kit.id].caches.model_previews.get(key) else {
            return Default::default();
        };
        let open: HashMap<String, &crate::app::TagDocument> = kit
            .parsed_tags
            .iter()
            .filter_map(|(key, document)| match &kit.entry_for_key(key)?.location {
                TagEntryLocation::LooseFile(path) => Some((crate::core::source::reads::file_key(path), document)),
                _ => None,
            })
            .collect();
        state.reads.with_tags_from(|file, taken| {
            use crate::core::source::reads::OpenTagState;
            let document = open.get(file)?;
            // A file the load read as a clean document is not read from
            // edits made since unless the load would have read them.
            match taken {
                OpenTagState::Clean(_) if document.dirty.is_set() => None,
                _ => open_tag(document),
            }
        })
    }

    /// The preview a worker's reply for `key` under `stamp` is for, and
    /// whether the reply is stale (its kit's generation moved on); none once
    /// the kit or the preview is gone. Every reply handler starts here.
    pub(in crate::app) fn model_preview_reply(
        &mut self,
        stamp: KitStamp,
        key: &str,
    ) -> Option<(&mut ModelPreviewState, bool)> {
        let kit_index = self.model.resolve_kit(stamp.kit)?;
        let stale = self.model.resolve_stamp(stamp).is_none();
        let state = self.views[self.model.kits[kit_index].id]
            .caches
            .model_previews
            .get_mut(key)?;
        Some((state, stale))
    }

    /// The loaded preview a worker's result lands in. Only a reply for that
    /// load clears its in-flight marker, including after a kit generation
    /// bump so the same request can be made again.
    fn landed_preview_result(
        &mut self,
        stamp: KitStamp,
        key: &str,
        belongs_to: impl FnOnce(&ModelPreviewData) -> bool,
        clear: impl FnOnce(&mut ModelPreviewState),
    ) -> Option<&mut ModelPreviewData> {
        let (state, stale) = self.model_preview_reply(stamp, key)?;
        if !belongs_to(state.data.as_ref()?.as_ref().ok()?) {
            return None;
        }
        clear(state);
        if stale {
            return None;
        }
        state.data.as_mut()?.as_mut().ok()
    }

    /// Merge a worker's overlay geometry into the preview it was built for.
    pub(in crate::app) fn handle_model_overlays_built(
        &mut self,
        stamp: KitStamp,
        key: &str,
        geometry_id: u64,
        notes: Vec<String>,
        merged: Option<MergedOverlays>,
    ) {
        let Some((state, stale)) = self.model_preview_reply(stamp, key) else {
            return;
        };
        // The in-flight marker is cleared before the staleness check, so a
        // result dropped for a generation bump still lets the overlays be
        // asked for again rather than waited on for good. A reply for other
        // geometry leaves a newer load's request alone: clearing it would
        // start a second build for that load while its first still runs, and
        // both would merge.
        if state.overlays_pending == Some(geometry_id) {
            state.overlays_pending = None;
        }
        if stale {
            return;
        }
        {
            let Some(Ok(data)) = state.data.as_mut() else {
                return;
            };
            if data.geometry_id != geometry_id {
                // The preview reloaded while this built; the reload re-armed
                // the request, so a fresh build is already on its way.
                return;
            }
            // Merged once already: a second merge would draw every overlay
            // face twice and count its notes twice.
            if state.overlays_loaded {
                return;
            }
            // The worker merged into the preview shown when it started; one
            // replaced since (same load, new geometry) would lose what replaced
            // it, so the overlays are asked for again instead.
            if merged.as_ref().is_some_and(|merged| !Arc::ptr_eq(&merged.base, &data.model)) {
                return;
            }
            state.overlays_loaded = true;
            data.notes.extend(notes);
            // `None`: nothing built, so nothing to merge.
            let Some(merged) = merged else {
                return;
            };
            data.model = merged.merged;
            data.mesh_id = NEXT_MODEL_GEOMETRY_ID.fetch_add(1, Ordering::Relaxed);
        }
        // The layer filter also consults region selection, so collision-only
        // regions need entries: what the selected variant gives them, so the
        // variant still reads as chosen. Shared names keep the render model's.
        if let Some(Ok(data)) = &state.data {
            for (region, selection) in compute_variant_selection(data, state.selected_variant) {
                state.region_selections.entry(region).or_insert(selection);
            }
        }
        // Textures are keyed by `textures_id`, which the merge leaves alone:
        // a resolve in flight still lands, and resolved ones stay uploaded.
    }
}

/// The load-affecting slice of [`ModelPreviewState`], snapshotted before the
/// parse so the loader never holds the mutable state alongside it.
#[derive(Clone)]
pub(in crate::app::model_preview) struct PreviewLoadSettings {
    pub(in crate::app::model_preview) campaign_evolved:
        crate::app::model_preview::campaign_evolved::CampaignEvolvedLoad,
    pub(in crate::app::model_preview) scenario_selection: std::collections::BTreeSet<usize>,
    /// The weapon a unit holds, by path.
    pub(in crate::app::model_preview) weapon: Option<String>,
    /// Halo CE's.
    pub(in crate::app::model_preview) ce: crate::app::model_preview::ce::weapons::CeLoadSettings,
    /// Halo 2 and later units: what the left hand holds, by path.
    pub(in crate::app::model_preview) secondary_weapon: Option<String>,
    /// Halo 2 and later units: their weapons, when an earlier load found them.
    pub(in crate::app::model_preview) equippable: Option<Vec<blam_sim::units::unit_animation::Equippable>>,
    /// What the load reads for: [`super::TagReader::game_shaders`].
    pub(in crate::app::model_preview) game_shaders: bool,
    /// The editing kit's root folder, as the kit names it: where Halo CE's
    /// Game Shaders find the kit's shader source. `None`: its tags folder's
    /// parent ([`super::TagReader::kit_root`]).
    pub(in crate::app::model_preview) kit_root: Option<std::path::PathBuf>,
    /// Halo CE's and Halo 2's level of detail, lowest first; `None` for the
    /// highest.
    pub(in crate::app::model_preview) detail_level: Option<usize>,
    /// A decorator set's patch (`model_preview::decorators`).
    pub(in crate::app::model_preview) decorator_layout: crate::app::model_preview::decorators::Layout,
    /// A placed object's variant, by name (`""`: the object's default, as
    /// the level draws it): only that variant's child objects attach, as
    /// the game creates only the chosen variant's (H2-HOLO). `None` attaches
    /// every variant's, each drawn under the variants naming it, for the
    /// object view's variant picker.
    pub(in crate::app::model_preview) variant_children: Option<String>,
    /// The variant picked in the panel while a unit holds a weapon, by name
    /// ([`ModelPreviewState::weapon_variant`]): its held weapons attach
    /// under it, before `variant_children`. `None`: none picked.
    pub(in crate::app::model_preview) weapon_variant: Option<String>,
}

/// A load of everything, Game Shaders' share too, as a test reads it.
impl Default for PreviewLoadSettings {
    fn default() -> Self {
        Self {
            campaign_evolved: Default::default(),
            scenario_selection: Default::default(),
            weapon: None,
            ce: Default::default(),
            secondary_weapon: None,
            equippable: None,
            game_shaders: true,
            kit_root: None,
            detail_level: None,
            decorator_layout: Default::default(),
            variant_children: None,
            weapon_variant: None,
        }
    }
}

impl PreviewLoadSettings {
    fn of(state: &ModelPreviewState) -> Self {
        // A unit's weapon list is read from its graph and every weapon in the
        // kit, so a reload a change to one of those caused lists them again:
        // the picker asks afresh, and the listing's files are watched anew.
        let relist = state.reads_changed;
        let mut ce = crate::app::model_preview::ce::weapons::CeLoadSettings::of(state.data.as_ref(), &state.region_selections);
        if relist {
            ce.equippable = None;
        }
        Self {
            campaign_evolved: crate::app::model_preview::campaign_evolved::CampaignEvolvedLoad::of(
                state.campaign_evolved,
            ),
            scenario_selection: state.scenario_bsp_selection.clone(),
            weapon: state.weapon.clone(),
            secondary_weapon: state.secondary_weapon.clone(),
            equippable: match &state.data {
                Some(Ok(data)) if !relist => data
                    .weapons
                    .as_ref()
                    .and_then(|weapons| weapons.equippable.clone()),
                _ => None,
            },
            ce,
            game_shaders: state.game_shaders,
            kit_root: None,
            detail_level: state.detail_level,
            decorator_layout: state.decorator_layout,
            variant_children: None,
            weapon_variant: state.weapon_variant(),
        }
    }
}

pub(super) static NEXT_MODEL_PREVIEW_LOAD_ID: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

impl Baboon {
    /// Start the expensive base geometry + variant build after the loading
    /// cards have had a frame to appear. Re-reading the tag on the worker is
    /// intentional: `TagFile` is not cloneable, and moving the open document
    /// away would make its Fields tab unavailable while the preview builds.
    pub(in crate::app) fn maybe_request_model_preview(
        &mut self,
        kit_index: usize,
        key: &str,
        ctx: &egui::Context,
    ) -> bool {
        let kit = &self.model.kits[kit_index];
        let view = &self.views[kit.id];
        let Some(state) = view.caches.model_previews.get(key) else {
            return false;
        };
        if state.active_tab != ModelTagPanelTab::ModelPreview {
            return false;
        }
        if state.load_settings_match(key)
            && (state.data.is_some() || state.preview_load_id.is_some())
        {
            return false;
        }

        let Some(entry) = kit.entry_for_key(key).cloned() else {
            return false;
        };
        let Some(source) = kit.source.as_ref().map(|source| source.source.clone()) else {
            return false;
        };
        let edits = opened_tag(kit.parsed_tags.get(key));
        // View > Show Unsaved Edits: other open tags' edits stand in for
        // their files. Clean open tags stand in for theirs either way,
        // shared rather than read and parsed again.
        let mut unsaved = other_open_tags(kit, key, &state.reads, state.show_unsaved_edits);
        // The preview's own Material Editor's shaders, whatever that says:
        // a load (Refresh Model, a weapon, Game Shaders) never drops them.
        unsaved.extend(held_open_tags(kit, key));
        // Which the load draws as they are now, and which the preview keeps
        // up to date itself from then on.
        // Each held document's key, content stamp, and loose file.
        type HeldDocument = (String, Option<crate::core::document::ContentStamp>, Option<std::path::PathBuf>);
        let held: Vec<HeldDocument> = kit
            .held_documents
            .iter()
            .filter(|(_, holders)| holders.contains(key))
            .map(|(document, _)| {
                let stamp = kit.parsed_tags.get(document).map(|document| document.content_stamp());
                let file = match kit.entry_for_key(document).map(|entry| &entry.location) {
                    Some(TagEntryLocation::LooseFile(path)) => Some(path.clone()),
                    _ => None,
                };
                (document.clone(), stamp, file)
            })
            .collect();
        let names = kit.names.clone();
        let stamp = KitStamp {
            kit: kit.id,
            generation: kit.generation,
        };
        let settings = PreviewLoadSettings {
            kit_root: kit.source.as_ref().and_then(|source| source.kit_layout()).map(|layout| layout.root),
            ..PreviewLoadSettings::of(state)
        };
        let request_id =
            NEXT_MODEL_PREVIEW_LOAD_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

        let state = self.views[self.model.kits[kit_index].id]
            .caches
            .model_previews
            .get_mut(key)
            .expect("preview state checked above");
        // The same model with new settings keeps its page on screen.
        let same_model = state.loaded_key.as_deref() == Some(key);
        state.loaded_key = Some(key.to_owned());
        settings
            .campaign_evolved
            .loading_into(&mut state.campaign_evolved);
        state.loaded.scenario_selection.clone_from(&settings.scenario_selection);
        state.loaded.weapon.clone_from(&settings.weapon);
        state.loaded.secondary_weapon.clone_from(&settings.secondary_weapon);
        // A variant picked while a unit holds a weapon reloads it: its
        // function inputs ride that reload too.
        if same_model {
            state.carry_inputs_through_variant_reload(settings.weapon_variant.as_deref());
        }
        state.loaded.weapon_variant.clone_from(&settings.weapon_variant);
        state.loaded.game_shaders = settings.game_shaders;
        state.loaded.detail_level = settings.detail_level;
        state.preview_load_id = Some(request_id);
        // What this load reads, from scratch: the last one's list described
        // the model being replaced.
        // The load takes the open documents; the preview keeps only which
        // files they stand in for, so an edit after the load is not a copy
        // of a version nothing reads again.
        let reads = crate::core::source::reads::ReadFiles::with_edits(unsaved);
        state.reads = reads.without_tags();
        // The shaders the live path keeps up to date; a held render model is
        // read from its edits, and its changes load the preview again.
        let shaders: std::collections::HashSet<&String> =
            state.material_live.documents.values().filter_map(|document| document.as_ref().ok()).collect();
        for (document, _, file) in &held {
            if let (Some(file), true) = (file, shaders.contains(document)) {
                state.reads.mark_live(file);
            }
        }
        state
            .material_live
            .restart(held.into_iter().map(|(document, stamp, _)| (document, stamp)).collect());
        state.reads_changed = false;
        state.edits_seen = None;
        state.edits_checked = None;
        state.remember_selection();
        let previous = match state.data.take() {
            Some(Ok(data)) if same_model => Some(crate::app::model_preview::state::ReloadingPreview {
                data,
                animation: state.animation.display_copy(),
            }),
            _ => None,
        };
        // A load asked for again (one dropped as stale) keeps what it showed,
        // and one asked for while the last settles keeps the page it holds.
        let settled_page = state.settling.take().map(|settling| settling.page);
        state.reloading = if same_model {
            settled_page.or(previous).or(state.reloading.take())
        } else {
            None
        };
        // A fresh base load orphans any overlay, material, or animation work
        // keyed to the old geometry. Their request hooks re-arm after this
        // worker result is accepted.
        state.overlays_pending = None;
        state.overlays_loaded = false;
        state.textures_pending = false;
        state.weapons_pending = false;
        // How the clip plays outlives the reload; the clip itself is picked
        // again by name once the new geometry lists its own.
        let kept = std::mem::take(&mut state.animation);
        state.animation = PreviewAnimationPlayback {
            playing: kept.playing,
            stopped: kept.stopped,
            looped: kept.looped,
            interpolate: kept.interpolate,
            speed: kept.speed,
            time: kept.time,
            // A clip that was picked is picked again by name; its decode
            // then resumes it as it was.
            resume_on_decode: kept.selected.is_some() || kept.resume_on_decode,
            ..PreviewAnimationPlayback::default()
        };

        let (worker_key, panic_key) = (key.to_owned(), key.to_owned());
        let load = move || -> Result<_, String> {
            let _recording = crate::core::source::reads::record_reads(&reads);
            // Each tag file the preview reads is read once (TAG-LOAD step 2).
            crate::core::source::store::scope(|| {
                let model_tag = read_opened_tag(&source, &entry, edits)?;
                load_model_preview(&model_tag, &entry, &names, Some(&source), &settings)
            })
        };
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::ModelPreviewLoaded {
                stamp,
                key: worker_key,
                request_id,
                result: load().map(Box::new),
            },
            move |panic| WorkerMessage::ModelPreviewLoaded {
                stamp,
                key: panic_key,
                request_id,
                result: Err(format!(
                    "Render model preview crashed while parsing this tag: {panic}"
                )),
            },
        );
        true
    }

    pub(in crate::app) fn handle_model_preview_loaded(
        &mut self,
        stamp: KitStamp,
        key: &str,
        request_id: u64,
        result: Result<ModelPreviewData, String>,
    ) {
        let Some((state, stale)) = self.model_preview_reply(stamp, key) else {
            return;
        };
        if state.preview_load_id != Some(request_id) {
            return;
        }
        // The request is answered before the staleness check, so a result
        // dropped for a generation bump still lets the pane ask again, rather
        // than sit on its loading shells, repainting every frame, with a
        // request "in flight" that never lands.
        state.preview_load_id = None;
        if stale {
            return;
        }
        // The page it stood in for is held until the new one is complete.
        let page = state.reloading.take();
        state.settling = page
            .filter(|_| result.is_ok())
            .map(|page| crate::app::model_preview::state::SettlingPreview { page, since: None });
        if let Ok(data) = &result {
            // The LOD Model swap only holds while there is one to swap in.
            if !data
                .model
                .lod_model
                .as_ref()
                .is_some_and(|lod| lod.missing.is_none())
            {
                state.show_lod_model = false;
            }
            // The variant chosen before the reload, by name, else the canonical
            // one (named `default`, else the first), so both cards arrive in
            // one consistent state.
            state.choose_selection_after_load(data);
            // A weapon change only swaps what the unit holds; Game Shaders
            // only what it reads.
            if let Some((geometry_id, regions)) = state.reload_carry.take() {
                for (region, selection) in regions {
                    if let Some(kept) = state.region_selections.get_mut(&region) {
                        *kept = selection;
                    }
                }
                state.carry_function_inputs(geometry_id, data);
            }
            // Inputs set for earlier loads are read by nothing once carried:
            // only the new geometry's and the settling page's stay, and the
            // settling page's go when it does.
            let settling = state.settling.as_ref().map(|settling| settling.page.data.geometry_id);
            let live: Vec<u64> = std::iter::once(data.geometry_id).chain(settling).collect();
            state.forget_function_inputs_except(&live);
            // Halo CE's: the picks its markers were found under, so the
            // panel shows what was loaded and asks for no load again.
            if let Some(picks) = &data.ce.picks {
                for (region, selection) in picks {
                    if let Some(kept) = state.region_selections.get_mut(region) {
                        *kept = selection.clone();
                    }
                }
            }
        }
        state.data = Some(result);
    }
}

impl Baboon {
    /// List a unit's weapons on a worker, once its picker asked
    /// (`ModelPreviewState::list_weapons`): listing reads every weapon in the
    /// kit, which no load waits for. Cheap to call every frame.
    pub(in crate::app) fn maybe_request_unit_weapons(
        &mut self,
        kit_index: usize,
        key: &str,
        ctx: &egui::Context,
    ) -> bool {
        let kit = &self.model.kits[kit_index];
        let Some(state) = self.views[kit.id].caches.model_previews.get(key) else {
            return false;
        };
        if !state.list_weapons || state.weapons_pending {
            return false;
        }
        let Some(Ok(data)) = state.data.as_ref() else {
            return false;
        };
        let geometry_id = data.geometry_id;
        let (Some(entry), Some(source)) = (
            kit.entry_for_key(key).cloned(),
            kit.source.as_ref().map(|source| source.source.clone()),
        ) else {
            return false;
        };
        // Read as the base load reads it, unsaved edits and all.
        let edits = opened_tag(kit.parsed_tags.get(key));
        let stamp = KitStamp {
            kit: kit.id,
            generation: kit.generation,
        };
        if let Some(state) = self.views[kit.id].caches.model_previews.get_mut(key) {
            state.list_weapons = false;
            state.weapons_pending = true;
        }
        let reads = self.model_preview_reads(kit_index, key);
        let (key, panic_key) = (key.to_owned(), key.to_owned());
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let _recording = crate::core::source::reads::record_reads(&reads);
                WorkerMessage::UnitWeaponsListed {
                    stamp,
                    key,
                    geometry_id,
                    listed: Some(crate::app::model_preview::weapons::list_weapons(&source, &entry, edits)),
                }
            },
            // The picker stops waiting, and lists nothing.
            move |_| WorkerMessage::UnitWeaponsListed {
                stamp,
                key: panic_key,
                geometry_id,
                listed: None,
            },
        );
        true
    }

    /// Put a worker's weapon list in the preview it was listed for: none,
    /// when the worker crashed.
    pub(in crate::app) fn handle_unit_weapons_listed(
        &mut self,
        stamp: KitStamp,
        key: &str,
        geometry_id: u64,
        listed: Option<crate::app::model_preview::weapons::ListedWeapons>,
    ) {
        let Some(data) = self.landed_preview_result(
            stamp,
            key,
            |data| data.geometry_id == geometry_id,
            |state| state.weapons_pending = false,
        ) else {
            return;
        };
        use crate::app::model_preview::weapons::ListedWeapons;
        match listed {
            Some(ListedWeapons::Unit(listed)) => {
                if let Some(weapons) = data.weapons.as_mut() {
                    weapons.equippable = Some(listed);
                }
            }
            Some(ListedWeapons::HaloCe(listed)) => {
                if let Some(weapons) = data.ce.weapons.as_mut() {
                    weapons.equippable = Some(listed);
                }
            }
            None => {
                if let Some(weapons) = data.weapons.as_mut() {
                    weapons.equippable.get_or_insert_with(Vec::new);
                }
                if let Some(weapons) = data.ce.weapons.as_mut() {
                    weapons.equippable.get_or_insert_with(Vec::new);
                }
            }
        }
    }

    /// Start resolving a loaded model's materials to textures, if it needs it.
    ///
    /// Idempotent and cheap to call every frame: it only spawns when a model is
    /// loaded, a textured mode is on, it has no textures resolved for Game
    /// Shaders as they are (`ModelPreviewData::textures_for`), and no job for
    /// it is already running.
    pub(in crate::app) fn maybe_request_model_textures(
        &mut self,
        kit_index: usize,
        key: &str,
        ctx: &egui::Context,
    ) -> bool {
        let Some(state) = self.views[self.model.kits[kit_index].id].caches.model_previews.get(key) else {
            return false;
        };
        if !state.render_mode.uses_textures() || state.textures_pending {
            return false;
        }
        let Some(Ok(data)) = state.data.as_ref() else {
            return false;
        };
        let game_shaders = state.game_shaders;
        if data.textures_for(game_shaders).is_some() || data.model.materials.is_empty() {
            return false;
        }
        let Some(source) = self.model.kits[kit_index]
            .source
            .as_ref()
            .map(|source| source.source.clone())
        else {
            return false;
        };
        let materials = data.model.materials.clone();
        let kit_root = self.model.kits[kit_index].source.as_ref().and_then(|source| source.kit_layout()).map(|layout| layout.root);
        let textures_id = data.textures_id;
        let stamp = KitStamp {
            kit: self.model.kits[kit_index].id,
            generation: self.model.kits[kit_index].generation,
        };
        if let Some(state) = self.views[self.model.kits[kit_index].id].caches.model_previews.get_mut(key) {
            state.textures_pending = true;
        }

        let reads = self.model_preview_reads(kit_index, key);
        let (key, panic_key) = (key.to_owned(), key.to_owned());
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let _recording = crate::core::source::reads::record_reads(&reads);
                WorkerMessage::ModelTexturesResolved {
                    stamp,
                    key,
                    textures_id,
                    game_shaders,
                    textures: resolve_model_textures(&source, kit_root, &materials, game_shaders),
                }
            },
            // No textures: the preview draws untextured, and stops waiting.
            move |_| WorkerMessage::ModelTexturesResolved {
                stamp,
                key: panic_key,
                textures_id,
                game_shaders,
                textures: Vec::new(),
            },
        );
        true
    }

    /// Put a worker's resolved textures in the preview they were resolved
    /// for, unless the model was reloaded while the worker ran.
    pub(in crate::app) fn handle_model_textures_resolved(
        &mut self,
        stamp: KitStamp,
        key: &str,
        textures_id: u64,
        game_shaders: bool,
        textures: Vec<ResolvedMaterial>,
    ) {
        // The textures are indexed against the materials they were built for.
        // An older reply must not re-arm a resolve the new load already started.
        let Some(data) = self.landed_preview_result(
            stamp,
            key,
            |data| data.textures_id == textures_id,
            |state| state.textures_pending = false,
        ) else {
            return;
        };
        data.set_textures(textures, game_shaders);
    }
}

/// The opened document as a worker reads it with [`read_opened_tag`]: its tag,
/// shared rather than serialized on the UI thread, when it has unsaved edits
/// or is a clean loose tag known to match its file; none otherwise, and the
/// worker reads the tag from its source.
pub(in crate::app::model_preview) fn opened_tag(
    document: Option<&crate::app::TagDocument>,
) -> Option<OpenedTag> {
    let document = document?;
    if document.dirty.is_set() {
        return Some(OpenedTag { tag: document.share().0, clean: None });
    }
    let disk = document.disk?;
    Some(OpenedTag { tag: document.share().0, clean: Some(disk) })
}

/// The previewed tag's document as [`opened_tag`] hands it to a worker.
pub(in crate::app::model_preview) struct OpenedTag {
    tag: Arc<TagFile>,
    /// For a clean document, the file as the document last matched it: the
    /// worker reads the file instead if it no longer looks that way.
    clean: Option<blam_tags::tag_files::tag_files_sync::TagFileStamp>,
}

/// The open loose tags other than `own` a preview's load reads in place of
/// their files, by file: clean ones, and with `unsaved` (View > Show Unsaved
/// Edits) those with unsaved edits too. Only those the preview's last load
/// read are taken, when it has one.
fn other_open_tags(
    kit: &crate::app::kits::Kit,
    own: &str,
    previous: &crate::core::source::reads::ReadFiles,
    unsaved: bool,
) -> HashMap<String, crate::core::source::reads::OpenTag> {
    let previous: std::collections::HashSet<String> = previous.keys().into_iter().collect();
    open_tags(kit, |key, file, document| {
        key != own && (unsaved || !document.dirty.is_set()) && (previous.is_empty() || previous.contains(file))
    })
}

/// The documents the preview of `holder` holds, its Material Editor's
/// shaders, edited or not.
pub(in crate::app::model_preview) fn held_open_tags(
    kit: &crate::app::kits::Kit,
    holder: &str,
) -> HashMap<String, crate::core::source::reads::OpenTag> {
    open_tags(kit, |key, _, _| kit.held_documents.get(key).is_some_and(|holders| holders.contains(holder)))
}

/// `kit`'s open loose tags that `wanted` takes (by key, file and document),
/// shared, keyed by file.
fn open_tags(
    kit: &crate::app::kits::Kit,
    wanted: impl Fn(&str, &str, &crate::app::TagDocument) -> bool,
) -> HashMap<String, crate::core::source::reads::OpenTag> {
    use crate::core::source::reads::file_key;
    kit.parsed_tags
        .iter()
        .filter_map(|(key, document)| {
            let TagEntryLocation::LooseFile(path) = &kit.entry_for_key(key)?.location else {
                return None;
            };
            let file = file_key(path);
            if !wanted(key, &file, document) {
                return None;
            }
            Some((file, open_tag(document)?))
        })
        .collect()
}

/// An open loose tag's document as work reads it in place of its file: its
/// unsaved edits (whether or not they would serialize, so a document that
/// cannot be saved is still drawn as edited, and noted at its stamp either
/// way), or a clean document known to match its file. None for a clean one
/// whose file is not known.
fn open_tag(document: &crate::app::TagDocument) -> Option<crate::core::source::reads::OpenTag> {
    use crate::core::source::reads::OpenTag;
    let (tag, stamp) = document.share();
    if document.dirty.is_set() {
        Some(OpenTag::edits(tag, stamp))
    } else {
        document.disk.map(|disk| OpenTag::clean(tag, disk))
    }
}

/// How long open tags' edits must stop changing before a preview showing
/// them loads again, in seconds: a dragged slider is one change, not fifty.
const UNSAVED_EDITS_QUIET: f64 = 0.3;

/// The opened tag as the editor holds it: the document from [`opened_tag`],
/// or the tag read from its source when there is none or the clean
/// document's file has changed since it matched.
pub(in crate::app::model_preview) fn read_opened_tag(
    source: &TagSource,
    entry: &TagEntry,
    opened: Option<OpenedTag>,
) -> Result<Arc<TagFile>, String> {
    use blam_tags::tag_files::tag_files_sync::TagFileCheck;
    if let Some(OpenedTag { tag, clean }) = opened {
        let current = match (clean, &entry.location) {
            (None, _) => true,
            (Some(disk), TagEntryLocation::LooseFile(path)) => {
                let same = disk.check(path) == TagFileCheck::Same;
                // A clean document stands in for its file, so the work is
                // noted as read from it, as reading the file would note it.
                if same {
                    crate::core::source::reads::note_read(path);
                }
                same
            }
            (Some(_), _) => false,
        };
        if current {
            return Ok(tag);
        }
    }
    read_entry(source, entry).map(Arc::new).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::models::models::{RenderModelLayer, RenderModelBatch};

    /// A weapon list is carried into a reload a setting caused, and listed
    /// again for one a changed file caused: the files it was read from.
    #[test]
    fn a_reload_for_a_changed_file_lists_the_weapons_again() {
        let mut state = ModelPreviewState::loaded_empty_for_test("characters\\cyborg\\cyborg.biped");
        if let Some(Ok(data)) = state.data.as_mut() {
            data.ce.weapons = Some(blam_sim::units::units_halo1::CeBipedWeapons {
                equippable: Some(vec![blam_sim::units::units_halo1::CeEquippable::for_test(
                    "weapons\\rifle\\rifle",
                )]),
                hidden_clips: Default::default(),
            });
        }
        assert!(PreviewLoadSettings::of(&state).ce.equippable.is_some(), "a setting's reload keeps the list");
        state.reads_changed = true;
        let settings = PreviewLoadSettings::of(&state);
        assert!(settings.ce.equippable.is_none(), "a read file's reload lists again");
        assert!(settings.equippable.is_none());
    }

    /// A reply for geometry a reload replaced leaves the reload's own overlay
    /// request in flight, and the current geometry's overlays merge once
    /// however many replies carry its id.
    #[test]
    fn an_old_overlay_reply_neither_restarts_the_request_nor_merges_twice() {
        let kit = crate::app::loose_fixture::LooseKit::new("overlay_replies", "halo3_mcc");
        let mut app = crate::app::loose_fixture::app();
        kit.install(&mut app);
        let key = "objects\\crate.model".to_owned();
        let active = app.model.active;
        let (id, stamp) = {
            let kit = &app.model.kits[active];
            (kit.id, KitStamp { kit: kit.id, generation: kit.generation })
        };
        let state = ModelPreviewState::loaded_empty_for_test(&key);
        let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
        let (current, shown) = (data.geometry_id, Arc::clone(&data.model));
        app.views[id].caches.model_previews.insert(key.clone(), state);
        app.views[id].caches.model_previews.get_mut(&key).unwrap().overlays_pending = Some(current);
        // One triangle: a batch with no indices is skipped by the merge.
        let overlay = || LoadedRenderModel {
            vertices: vec![Default::default(); 3],
            indices: vec![0, 1, 2],
            batches: vec![RenderModelBatch {
                layer: RenderModelLayer::Collision,
                index_count: 3,
                ..Default::default()
            }],
            ..Default::default()
        };
        let built = || Some(MergedOverlays::for_test(&shown, Some(&overlay()), None));
        app.handle_model_overlays_built(stamp, &key, current.wrapping_add(1_000_000), Vec::new(), built());
        let state = &app.views[id].caches.model_previews[&key];
        assert_eq!(state.overlays_pending, Some(current), "the old reply leaves the new request");
        let stale_stamp = KitStamp { generation: stamp.generation.wrapping_add(1), ..stamp };
        app.handle_model_overlays_built(stale_stamp, &key, current.wrapping_add(1_000_000), Vec::new(), None);
        let state = &app.views[id].caches.model_previews[&key];
        assert_eq!(state.overlays_pending, Some(current), "an old reply from another generation also leaves the new request");
        let batches = |app: &Baboon| {
            let state = &app.views[id].caches.model_previews[&key];
            let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
            data.model.batches.len()
        };
        let before = batches(&app);
        app.handle_model_overlays_built(stamp, &key.clone(), current, Vec::new(), built());
        assert_eq!(batches(&app), before + 1);
        app.handle_model_overlays_built(stamp, &key.clone(), current, Vec::new(), built());
        assert_eq!(batches(&app), before + 1, "merged once");
    }

    /// The worker's merged preview is swapped in, not merged again on the UI
    /// thread, while the preview it merged into is still the one shown; one
    /// replaced since is left alone and the overlays are asked for again.
    #[test]
    fn a_worker_merged_preview_is_swapped_in_only_over_the_preview_it_merged_into() {
        let kit = crate::app::loose_fixture::LooseKit::new("overlay_merged", "halo3_mcc");
        let mut app = crate::app::loose_fixture::app();
        kit.install(&mut app);
        let key = "objects\\crate.model".to_owned();
        let active = app.model.active;
        let (id, stamp) = {
            let kit = &app.model.kits[active];
            (kit.id, KitStamp { kit: kit.id, generation: kit.generation })
        };
        let state = ModelPreviewState::loaded_empty_for_test(&key);
        let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
        let (current, shown) = (data.geometry_id, Arc::clone(&data.model));
        app.views[id].caches.model_previews.insert(key.clone(), state);
        let overlay = LoadedRenderModel {
            vertices: vec![Default::default(); 3],
            indices: vec![0, 1, 2],
            batches: vec![RenderModelBatch {
                layer: RenderModelLayer::Collision,
                index_count: 3,
                ..Default::default()
            }],
            ..Default::default()
        };
        let merged = MergedOverlays::for_test(&shown, Some(&overlay), None).merged;
        // Built against a preview that has since been replaced: left alone.
        let elsewhere = Arc::new((*shown).clone());
        let stale = MergedOverlays { base: elsewhere, merged: Arc::clone(&merged) };
        app.handle_model_overlays_built(stamp, &key, current, Vec::new(), Some(stale));
        let state = &app.views[id].caches.model_previews[&key];
        let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
        assert!(Arc::ptr_eq(&data.model, &shown), "merged over a preview it was not built from");
        assert!(!state.overlays_loaded, "the overlays would never be asked for again");
        // Built against the preview shown: swapped in as it came.
        let fresh = MergedOverlays { base: shown, merged: Arc::clone(&merged) };
        app.handle_model_overlays_built(stamp, &key.clone(), current, Vec::new(), Some(fresh));
        let state = &app.views[id].caches.model_previews[&key];
        let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
        assert!(Arc::ptr_eq(&data.model, &merged), "the worker's merge was not swapped in");
        assert!(state.overlays_loaded);
    }

    /// Collision and physics overlays land while the model's textures are
    /// still resolving. The merge appends flat-coloured materials after the
    /// model's own, so the resolve in flight is still the right answer and
    /// has to be kept, not dropped and run again.
    #[test]
    fn an_overlay_merge_keeps_the_texture_resolve_in_flight() {
        let mut app = Baboon::for_test();
        let stamp = app.model.kit_stamp();
        let key = "file:a.model".to_owned();
        let preview = LoadedRenderModel {
            materials: vec![Default::default()],
            ..Default::default()
        };
        let data =
            crate::app::model_preview::data::model_preview_data(key.clone(), key.clone(), preview, Vec::new());
        let (geometry_id, textures_id) = (data.geometry_id, data.textures_id);
        let shown = Arc::clone(&data.model);
        let state = app.views[app.model.kits[0].id]
            .caches
            .model_previews
            .entry(key.clone())
            .or_default();
        state.data = Some(Ok(data));
        state.textures_pending = true;

        let overlay = LoadedRenderModel {
            materials: vec![Default::default()],
            ..Default::default()
        };
        app.handle_model_overlays_built(
            stamp,
            &key,
            geometry_id,
            Vec::new(),
            Some(MergedOverlays::for_test(&shown, Some(&overlay), None)),
        );
        let state = &app.views[app.model.kits[0].id].caches.model_previews[&key];
        assert!(
            state.textures_pending,
            "the resolve in flight is still awaited"
        );
        let Some(Ok(data)) = state.data.as_ref() else {
            panic!("preview data");
        };
        assert_ne!(data.mesh_id, geometry_id, "the mesh did change");
        assert_eq!(
            data.geometry_id, geometry_id,
            "the effects and inputs keep theirs"
        );

        app.handle_model_textures_resolved(stamp, &key.clone(), textures_id, false, vec![Default::default()]);
        let Some(Ok(data)) = app.views[app.model.kits[0].id].caches.model_previews[&key]
            .data
            .as_ref()
        else {
            panic!("preview data");
        };
        assert!(data.textures.is_some(), "and its result is kept");
    }

    /// A unit's weapons land in the preview whose picker asked for them, and the
    /// picker stops waiting; ones listed for an earlier load are dropped while
    /// the picker waits for its own reply.
    #[test]
    fn listed_weapons_land_in_the_load_that_asked_for_them() {
        use crate::app::model_preview::weapons::ListedWeapons;
        use blam_sim::units::units::UnitWeapons;
        let mut app = Baboon::for_test();
        let stamp = app.model.kit_stamp();
        let key = "file:a.biped".to_owned();
        let mut data = crate::app::model_preview::data::model_preview_data(
            key.clone(),
            key.clone(),
            LoadedRenderModel::default(),
            Vec::new(),
        );
        data.weapons = Some(UnitWeapons::default());
        let geometry_id = data.geometry_id;
        let state = app.views[app.model.kits[0].id]
            .caches
            .model_previews
            .entry(key.clone())
            .or_default();
        state.data = Some(Ok(data));
        let listed = |app: &Baboon| {
            let state = &app.views[app.model.kits[0].id].caches.model_previews[&key];
            let Some(Ok(data)) = state.data.as_ref() else {
                panic!("preview data");
            };
            let weapons = data.weapons.as_ref().expect("the unit's weapons");
            (state.weapons_pending, weapons.equippable.as_ref().map(Vec::len))
        };
        let id = app.model.kits[0].id;
        app.views[id].caches.model_previews.get_mut(&key).unwrap().weapons_pending = true;
        app.handle_unit_weapons_listed(
            stamp,
            &key.clone(),
            geometry_id + 1,
            Some(ListedWeapons::Unit(Vec::new())),
        );
        assert_eq!(listed(&app), (true, None), "another load's reply leaves this request pending");

        app.handle_unit_weapons_listed(stamp, &key.clone(), geometry_id, Some(ListedWeapons::Unit(Vec::new())));
        assert_eq!(listed(&app), (false, Some(0)), "its own lands");
    }

    /// A model preview's texture resolve that lands after a generation bump
    /// still clears `textures_pending`: a stale result left it set, and the
    /// preview showed "Loading shaders…" and repainted every frame for good.
    #[test]
    fn a_stale_texture_resolve_clears_textures_pending() {
        let mut app = Baboon::for_test();
        let stamp = app.model.kit_stamp();
        let state = app.views[app.model.kits[0].id]
            .caches.model_previews
            .entry("file:a.model".to_owned())
            .or_insert_with(|| ModelPreviewState::loaded_empty_for_test("file:a.model"));
        let textures_id = state.data.as_ref().unwrap().as_ref().unwrap().textures_id;
        state.textures_pending = true;
        app.model.kits[0].generation = app.model.kits[0].generation.wrapping_add(1);

        app.handle_model_textures_resolved(stamp, "file:a.model", textures_id, false, Vec::new());

        let state = &app.views[app.model.kits[0].id].caches.model_previews["file:a.model"];
        assert!(!state.textures_pending);
        assert!(state.data.as_ref().unwrap().as_ref().unwrap().textures.is_none());
    }

    #[test]
    fn a_texture_reply_for_the_previous_load_leaves_the_current_resolve_pending() {
        let mut app = Baboon::for_test();
        let stamp = app.model.kit_stamp();
        let kit = app.model.kits[0].id;
        let key = "file:objects\\characters\\jackal\\jackal.biped";
        let previous = ModelPreviewState::loaded_empty_for_test(key);
        let previous_id = previous.data.as_ref().unwrap().as_ref().unwrap().textures_id;
        let mut current = ModelPreviewState::loaded_empty_for_test(key);
        let current_id = current.data.as_ref().unwrap().as_ref().unwrap().textures_id;
        current.textures_pending = true;
        app.views[kit].caches.model_previews.insert(key.to_owned(), current);

        app.handle_model_textures_resolved(stamp, key, previous_id, true, Vec::new());
        let state = &app.views[kit].caches.model_previews[key];
        assert!(state.textures_pending);
        assert!(state.data.as_ref().unwrap().as_ref().unwrap().textures.is_none());

        app.handle_model_textures_resolved(stamp, key, current_id, true, vec![Default::default()]);
        let state = &app.views[kit].caches.model_previews[key];
        assert!(!state.textures_pending);
        let data = state.data.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(data.textures_for(true).unwrap().len(), 1);
    }
}
