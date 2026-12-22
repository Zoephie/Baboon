//! Loading tag sources into kits and keeping their tag index current: every
//! source loader (folders, Campaign Evolved containers, monolithic blobs,
//! recents), the full scan, the timed and folder-watch index refreshes and
//! rebuilding the browser from them, dropping tag files on Baboon to open
//! them, and saving the index.

use super::*;

/// How often a loaded loose folder's entry index is checked against disk
/// when nothing tells Baboon the folder changed.
const ENTRY_INDEX_REFRESH_INTERVAL_SECS: f64 = 30.0;
/// The same, for a kit whose folder watch reports changes as they land and
/// has been heard from lately: the timed scan is only a backstop.
const WATCHED_ENTRY_INDEX_REFRESH_INTERVAL_SECS: f64 = 300.0;
/// The least time between two refreshes the folder watch asks for. A
/// refresh rescans the whole folder (about 3 s for H3EK's 57,000 tags, off
/// the UI thread), and Tool writing steadily for minutes would otherwise
/// keep one running back to back.
const WATCHED_REFRESH_GAP: std::time::Duration = std::time::Duration::from_secs(5);

/// Large snapshots own several strings per tag and per folder. Reclaim them
/// outside the frame that publishes the replacement, including no-change scans.
fn retire_catalog(count: usize, snapshot: impl Send + 'static) {
    if count >= 4096 {
        crate::app::shell::worker::spawn_background("retiring tag catalog", move || drop(snapshot));
    }
}

impl IndexJobs {
    /// How long a refresh the folder watch asks for waits, so it starts
    /// [`WATCHED_REFRESH_GAP`] after the last one ended.
    fn watched_refresh_wait(&self) -> std::time::Duration {
        self.last_refresh_ended
            .map_or(std::time::Duration::ZERO, |ended| WATCHED_REFRESH_GAP.saturating_sub(ended.elapsed()))
    }

    /// The error a full scan failed with at `generation`, if one did.
    pub(in crate::app) fn scan_failure_at(&self, generation: u64) -> Option<&str> {
        self.scan_failed
            .as_ref()
            .filter(|(failed_at, _)| *failed_at == generation)
            .map(|(_, error)| error.as_str())
    }
}

/// Run `load` on a worker and land its result in `kit` as
/// `WorkerMessage::SourceLoaded`, remembering `recent_path` on success.
///
/// Through `spawn_worker`: a loader that panicked used to send nothing,
/// leaving the kit reserved for this load ("starting up") for good.
pub(in crate::app) fn spawn_source_load(
    tx: &Sender<WorkerMessage>,
    ctx: &egui::Context,
    kit: KitId,
    recent_path: Option<PathBuf>,
    load: impl FnOnce() -> Result<LoadedSourceData, String> + Send + 'static,
) {
    spawn_worker(
        tx,
        ctx,
        move || WorkerMessage::SourceLoaded {
            kit,
            result: load().map(Box::new),
            recent_path,
        },
        move |error| WorkerMessage::SourceLoaded {
            kit,
            result: Err(format!("Loading failed: {error}")),
            recent_path: None,
        },
    );
}

impl Baboon {
    /// Applies `WorkerMessage::SourceLoaded`, including source reset and follow-up index work.
    pub(in crate::app) fn handle_source_loaded(
        &mut self,
        kit: KitId,
        result: Result<LoadedSourceData, String>,
        recent_path: Option<PathBuf>,
        ctx: &egui::Context,
    ) {
        // A load targets the kit it was started for. If that kit closed while
        // the load was in flight the result is dropped rather than landing in
        // whichever kit happens to be active now.
        let Some(index) = self.model.resolve_kit(kit) else {
            self.settle_restored_kit(kit);
            return;
        };
        // The install is addressed to `index` throughout and leaves `active`
        // where the user put it: completion must not select a workspace tab
        // or dismiss Home.
        let loaded = result.is_ok();
        self.install_source_load_result(index, kit, result, recent_path, ctx);
        // Copy to Another Kit opened this kit: its Import Tags follows.
        self.continue_copy_into_kit(kit, loaded, ctx);
        // Session restore is an explicit focus plan, applied only once all
        // restored workspaces have settled, rather than on each arriving load.
        self.settle_restored_kit(kit);
    }

    /// Install a finished load into kit `index`, which need not have focus.
    fn install_source_load_result(
        &mut self,
        index: usize,
        kit: KitId,
        result: Result<LoadedSourceData, String>,
        recent_path: Option<PathBuf>,
        ctx: &egui::Context,
    ) {
        let mut loaded = match result {
            Ok(loaded) => loaded,
            Err(error) => {
                self.release_source_load(kit);
                self.model.error(error);
                return;
            }
        };
        // Check the outgoing project to disk before its source is replaced, and
        // refuse the switch if that fails rather than losing its edits.
        if self.model.current_source_is_campaign_project_capable(index)
            && let Err(error) =
                self.checkpoint_campaign_project(index, ctx.input(|input| input.time))
        {
            self.model.error(format!(
                "Could not switch sources because the Campaign Evolved project checkpoint failed: {error}"
            ));
            return;
        }
        // Order matters: `install_loaded_source` rebuilds the kit from empty,
        // which is what replaces the old explicit clearing of document state.
        // Everything scoped to the new source must therefore be applied after
        // it, not before, or it would be wiped on the way in.
        let runtime_source_changed =
            loaded.source.is_container_set()
                || self.model.kits[index]
                    .source
                    .as_ref()
                    .is_some_and(|source| {
                        source.source.is_container_set()
                    });
        let initial_tag = loaded.initial_tag.take();
        let game = loaded.game;
        if let Some(path) = recent_path {
            self.remember_recent_folder(&path);
        }
        if runtime_source_changed {
            self.reset_runtime_poke_source_state();
        }
        self.model.info(loaded_source_status(&loaded));
        self.install_loaded_source_in(index, loaded);
        // Every tag of the kit's old source is gone; another kit's popups
        // are not.
        self.close_tag_popups(kit, |_| true);
        self.apply_loaded_source_identity(index, game);
        if let Some((key, tag)) = initial_tag {
            let mut kit = self.kit_and_view(index);
            kit.kit.parsed_tags.insert(key.clone(), TagDocument::clean(tag));
            kit.open_tag_pane(&key);
        }
        let installed = index;
        self.apply_pending_campaign_project(installed, ctx.input(|input| input.time), ctx);
        self.refresh_favorite_entries_for(installed);
        self.model.kits[installed].generation = self.model.kits[installed].generation.wrapping_add(1);
        let campaign_evolved = self.model.kits[installed]
            .source
            .as_ref()
            .is_some_and(|source| source.source.is_container_set());
        if campaign_evolved {
            if let Some(TagSource::IoStoreContainerSet { containers, .. }) = self.model.kits[installed]
                .source
                .as_ref()
                .map(|source| &source.source)
            {
                crate::app::model_preview::prewarm_ce_mesh_sync_index(containers.clone());
            }
            // Tags is the primary Campaign Evolved workspace. Chimp still
            // mounts eagerly when enabled so it is ready if the user selects
            // it, but loading a project must not switch surfaces implicitly.
            self.views[self.model.kits[installed].id].surface = campaign_evolved_surface_on_load();
            if self.model.prefs.enable_chimp {
                self.begin_chimp_mount(installed, &ctx.clone());
            }
        }
        // A fresh source for this kit: none of its old index work applies.
        // Other kits' jobs are theirs, and are left running.
        self.model.kits[installed].index_jobs = IndexJobs::default();
        let installed_source = self.model.kits[installed].source.as_ref();
        let loose_folder_source = installed_source.is_some_and(|source| {
            source.game.is_some() && source.source.is_loose_folder()
        });
        let has_cached_entries = installed_source.is_some_and(|source| !source.all_entries.is_empty());
        if loose_folder_source {
            if has_cached_entries {
                self.begin_refresh_entry_index_in(installed, &ctx.clone());
            } else {
                self.begin_scan_all_entries_in(installed, &ctx.clone(), "Indexing tags...");
            }
        } else {
            self.schedule_next_entry_index_refresh(installed, ctx);
        }
        self.finish_pending_session_restore(installed, &ctx.clone());
        self.finish_pending_command_line_launch(installed, &ctx.clone());
    }

    /// Put what any kit's source went past ([`SourceNotices`]) on the status
    /// line: a game's group names that would not load, an index row that
    /// could not be written. Each frame, as an index write reports from its
    /// own thread; the latest shows, with how many came with it.
    ///
    /// [`SourceNotices`]: crate::core::source::SourceNotices
    pub(in crate::app) fn show_source_notices(&mut self) {
        let mut notices = Vec::new();
        for kit in &self.model.kits {
            if let Some(source) = &kit.source {
                notices.extend(source.notices.take());
            }
        }
        let Some(last) = notices.pop() else { return };
        self.model.warning(match notices.len() {
            0 => last,
            1 => format!("{last} (and 1 more)"),
            more => format!("{last} (and {more} more)"),
        });
    }

    /// Apply the per-kit identity that follows from the freshly installed
    /// source: where its terminal runs, whether the terminal starts open for
    /// this game, and which keyword sidecar it uses. `kit_index` is the kit
    /// the source was installed in, not necessarily the focused one.
    fn apply_loaded_source_identity(&mut self, kit_index: usize, game: Option<GameId>) {
        let terminal_open = game.is_some_and(|game| self.model.prefs.terminal_open_games.contains(&game));
        let kit = &mut self.model.kits[kit_index];
        let view = &mut self.views[kit.id];
        view.terminal.work_dir = kit
            .source
            .as_ref()
            .and_then(LoadedSourceData::kit_layout)
            .map(|layout| layout.root);
        view.terminal.open = terminal_open;
        kit.keywords.load_for_game(game.map(GameId::as_str));
        // Keywords from before the shared list, or added by another Baboon,
        // join its end.
        let found = kit.keywords.all_keywords();
        self.model
            .keyword_catalog_mut()
            .ensure_all(found.iter().map(|(keyword, _)| keyword.as_str()));
    }

    /// Closes the Indexing window unless a kit is still scanning, or building
    /// the reference index that follows a scan. It is one window, drawn for
    /// whichever kit has focus, so one kit's scan ending or failing must not
    /// take it away while another's is still running.
    pub(in crate::app) fn close_indexing_notice_when_idle(&mut self) {
        let busy = self
            .model
            .kits
            .iter()
            .any(|kit| kit.scanning_entries || kit.index_jobs.references_for_entry_index);
        if !busy {
            self.dialogs.close::<IndexingNotice>();
        }
    }

    /// Applies `WorkerMessage::AllEntriesScanned`, rejecting stale source generations.
    pub(in crate::app) fn handle_all_entries_scanned(
        &mut self,
        stamp: KitStamp,
        result: Result<Vec<TagEntry>, String>,
        ctx: &egui::Context,
    ) {
        // A scan refuses to start while another runs, so this is the only one:
        // it is over whatever became of its source. Cleared only for a current
        // result, a refresh during the scan left every later scan refused and
        // everything waiting on one -- Find All, the libraries -- waiting.
        if let Some(kit_index) = self.model.resolve_kit(stamp.kit) {
            self.model.kits[kit_index].scanning_entries = false;
            self.model.kits[kit_index].index_jobs.entry_progress = None;
            self.model.kits[kit_index].index_jobs.scan_cancel = None;
            if self.tag_ops.folder_refactor.is_some() {
                // As a refresh does: a refactor owns the catalog. The scan
                // runs again, over the folder as the refactor leaves it.
                self.model.kits[kit_index].index_jobs.scan_after_refactor = true;
                self.close_indexing_notice_when_idle();
                return;
            }
            if self.model.resolve_stamp(stamp).is_none() {
                // Whatever asked for the whole folder still needs it, now as
                // the folder stands.
                self.begin_scan_all_entries_in(kit_index, &ctx.clone(), "Indexing tags...");
                return;
            }
        }
        let Some(kit_index) = self.model.resolve_stamp(stamp) else {
            return;
        };
        match result {
            Ok(scanned) => {
                let mut build_reference_index = false;
                let n = scanned.len();
                // Moves the generation too: a folder pane only rebuilds its
                // tree (positions in the lazy list, just cleared) on a new one.
                // Done before the jobs below take their stamps.
                let browser_refresh_error = self.install_complete_entry_set(kit_index, scanned);
                let kit = &mut self.model.kits[kit_index];
                if let Some(source) = kit.source.as_mut() {
                    source.reverse_dependencies = None;
                    // A field, not `Model::info`: `kit` still borrows the kits.
                    self.model.status = browser_refresh_error.map_or_else(
                        || Status::info(format!("Tag index complete: {n} tags; building reference index...")),
                        |error| Status::error(format!("Tag index complete, but browser refresh failed: {error}")),
                    );
                    build_reference_index = true;
                    if let (Some(game), Some(root)) = (source.game, source.source.loose_root()) {
                        let root = root.to_path_buf();
                        let entries = source.all_entries.shared();
                        let tx = self.tx.clone();
                        let ctx = ctx.clone();
                        let stamp = KitStamp {
                            kit: kit.id,
                            generation: kit.generation,
                        };
                        let path = crate::core::source::index_db_path();
                        let panic_path = path.clone();
                        spawn_worker(
                            &tx,
                            &ctx,
                            move || WorkerMessage::EntryIndexSaved {
                                stamp,
                                path,
                                result: crate::core::source::save_entry_index(game.as_str(), &root, &entries)
                                    .map_err(|error| error.to_string()),
                            },
                            move |error| WorkerMessage::EntryIndexSaved {
                                stamp,
                                path: panic_path,
                                result: Err(format!("saving the index crashed: {error}")),
                            },
                        );
                    }
                }
                self.schedule_next_entry_index_refresh(kit_index, ctx);
                if build_reference_index {
                    self.begin_build_reverse_dependencies_for_entry_index(kit_index, &ctx.clone());
                } else {
                    self.close_indexing_notice_when_idle();
                }
            }
            Err(e) => {
                self.close_indexing_notice_when_idle();
                let kit = &mut self.model.kits[kit_index];
                self.model.status = Status::error(format!("Scan failed: {e}"));
                kit.index_jobs.scan_failed = Some((kit.generation, e));
            }
        }
    }

    /// Applies `WorkerMessage::EntryIndexScanProgress`, rejecting stale or inactive scans.
    pub(in crate::app) fn handle_entry_index_scan_progress(
        &mut self,
        stamp: KitStamp,
        processed: usize,
        total: usize,
        matched: usize,
        ctx: &egui::Context,
    ) {
        let Some(kit_index) = self.model.resolve_stamp(stamp) else {
            return;
        };
        if !self.model.kits[kit_index].scanning_entries {
            return;
        }
        if let Some(progress) = self.model.kits[kit_index].index_jobs.entry_progress.as_mut() {
            progress.processed = processed;
            progress.total = total;
            progress.matched = matched;
        }
        ctx.request_repaint();
    }

    /// Applies `WorkerMessage::EntryIndexRefreshed`, rejecting stale source generations.
    pub(in crate::app) fn handle_entry_index_refreshed(
        &mut self,
        stamp: KitStamp,
        source_session: u64,
        result: Result<PreparedEntryIndexRefresh, String>,
        ctx: &egui::Context,
    ) {
        let Some(kit_index) = self.model.resolve_kit(stamp.kit) else {
            return;
        };
        // A generation change within this source needs a retry; a replacement
        // source owns its own jobs and reference index.
        if self.model.kits[kit_index].source_session != source_session {
            return;
        }
        self.model.kits[kit_index].index_jobs.refreshing = false;
        self.model.kits[kit_index].index_jobs.last_refresh_ended = Some(std::time::Instant::now());
        if self.model.resolve_stamp(stamp).is_none() {
            // Stale for its entry list, but the worker already wrote its rows
            // and fresh fingerprints, so the next refresh would find nothing
            // to do and these changes would never land. What is keyed by tag
            // key still holds across the generation change; the entry set is
            // reinstalled by a refresh forced to run now.
            if let Ok(PreparedEntryIndexRefresh { refresh, .. }) = &result {
                self.apply_refresh_keyed_by_tag(kit_index, refresh);
            }
            let jobs = &mut self.model.kits[kit_index].index_jobs;
            jobs.refresh_browser = true;
            jobs.next_refresh_at = 0.0;
            return;
        }
        if self.tag_ops.folder_refactor.is_some() {
            // A refactor owns both the catalog and the old-to-new tab map.
            // Installing a scan here advances generation and makes its pending
            // completion look stale, leaving open panes at deleted paths.
            let jobs = &mut self.model.kits[kit_index].index_jobs;
            jobs.refresh_browser = true;
            jobs.next_refresh_at = 0.0;
            // The scan may already have persisted its rows. Force a browser
            // refresh on retry even if the next scan reports no disk changes.
            return;
        }
        self.schedule_next_entry_index_refresh(kit_index, ctx);
        let refresh_browser = std::mem::take(&mut self.model.kits[kit_index].index_jobs.refresh_browser);
        // The scan found a change the folder watch never reported, though
        // anything it reports refreshes the browser within a moment: the
        // watch has stopped.
        if let Ok(PreparedEntryIndexRefresh { refresh, .. }) = &result
            && refresh.changed
            && let Some(folder) = &self.model.kits[kit_index].disk.folder
            && folder.silent_for(std::time::Duration::from_secs_f64(ENTRY_INDEX_REFRESH_INTERVAL_SECS))
        {
            self.restart_silent_folder_watch(kit_index, ctx);
        }
        match result {
            Ok(PreparedEntryIndexRefresh { mut refresh, catalog })
                if refresh.changed || refresh_browser =>
            {
                // A definition or option written by anything but a Baboon
                // save (a recompile, an import, a new file) reaches the
                // shader grid here.
                let game = self.model.kits[kit_index].source.as_ref().and_then(|source| source.game);
                if refresh_touches_render_methods(&refresh) {
                    self.views[self.model.kits[kit_index].id].caches.forget_render_methods();
                } else if refresh_touches_shader_templates(&refresh, game) {
                    self.views[self.model.kits[kit_index].id].caches.forget_shader_templates();
                }
                refresh.changed |= refresh_browser;
                self.apply_prepared_entry_index_refresh(kit_index, refresh, catalog, ctx);
            }
            Ok(unused) => retire_catalog(unused.refresh.entries.len(), unused),
            Err(error) => self.model.error(format!("Index refresh failed: {error}")),
        }
    }
}

impl Baboon {
    /// The parts of a refresh that are keyed by tag key, not by the entry
    /// list: the reference patches and the shader caches' invalidation. Valid
    /// for a result whose entry list went stale.
    fn apply_refresh_keyed_by_tag(&mut self, kit_index: usize, refresh: &EntryIndexRefresh) {
        let game = self.model.kits[kit_index].source.as_ref().and_then(|source| source.game);
        if refresh_touches_render_methods(refresh) {
            self.views[self.model.kits[kit_index].id].caches.forget_render_methods();
        } else if refresh_touches_shader_templates(refresh, game) {
            self.views[self.model.kits[kit_index].id].caches.forget_shader_templates();
        }
        for key in &refresh.removed_keys {
            self.model.kits[kit_index].set_tag_references(key, None);
        }
        for (key, deps) in &refresh.touched_dependencies {
            self.model.kits[kit_index].set_tag_references(key, Some(deps.clone()));
        }
    }
}

/// Whether a refresh added, changed or removed a render-method definition or
/// option. Removed tags are known only by key, which for a loose file ends in
/// its extension.
fn refresh_touches_render_methods(refresh: &EntryIndexRefresh) -> bool {
    refresh
        .touched_entries()
        .any(|entry| is_render_method_layout_group(entry.group_tag))
        || refresh.removed_keys.iter().any(|key| {
            let key = key.to_ascii_lowercase();
            key.ends_with(".render_method_definition") || key.ends_with(".render_method_option")
        })
}

/// Whether a refresh wrote or removed a render method, which may be a
/// template other shaders' grids read.
fn refresh_touches_shader_templates(refresh: &EntryIndexRefresh, game: Option<GameId>) -> bool {
    refresh.touched_entries().any(|entry| is_shader_grid_template_group(entry.group_tag, game))
        || refresh.removed_keys.iter().any(|key| {
            crate::core::tag_path::split_extension(key)
                .and_then(|(_, extension)| {
                    crate::core::document::value::extension_to_group_tag_in_game(extension, game)
                })
                .is_some_and(|group_tag| is_shader_grid_template_group(group_tag, game))
        })
}

fn campaign_evolved_surface_on_load() -> KitSurface {
    KitSurface::Tags
}

pub(in crate::app) fn loaded_source_status(source: &LoadedSourceData) -> String {
    match &source.source {
        TagSource::LooseFolder { .. } if source.all_entries.is_empty() => {
            format!("Browsing tags from {}", source.label)
        }
        TagSource::LooseFolder { .. } => {
            format!(
                "Found {} tag(s) in {}",
                source.all_entries.len(),
                source.label
            )
        }
        // A mounted mod overrides the game's own tags, exactly as it does in
        // game, so the browser is showing its values rather than the shipped
        // ones. Say which mods, at the one moment the user is looking: silently
        // serving a mod's tags as the base game is indistinguishable from the
        // base game having those values.
        TagSource::IoStoreContainerSet { containers, .. }
            if containers.iter().any(|container| container.is_mod) =>
        {
            let mods = containers
                .iter()
                .filter(|container| container.is_mod)
                .map(|container| container.chunk_label.as_str())
                .collect::<Vec<_>>();
            format!(
                "Loaded {} tag(s) from {} — overridden by mounted mod(s): {}",
                source.entries.len(),
                source.label,
                mods.join(", ")
            )
        }
        _ => format!(
            "Loaded {} tag(s) from {}",
            source.entries.len(),
            source.label
        ),
    }
}

impl Baboon {
    /// Switch to the kit already showing `path`, saying so: `true` when one
    /// was, and the load is not needed.
    fn switch_to_kit_for(&mut self, path: &Path) -> bool {
        if !self.open_kit_for(path) {
            return false;
        }
        self.model.info(format!("Switched to {}", path.display()));
        true
    }

    /// What a loader hands its worker: the channel, the kit the load lands in
    /// (the active one, reserved by [`Self::open_kit_for`]), and the default
    /// tag names.
    pub(in crate::app) fn source_load_parts(&self) -> (Sender<WorkerMessage>, KitId, Arc<TagNameIndex>) {
        (self.tx.clone(), self.model.active_kit_id(), self.model.default_names.clone())
    }

    pub(in crate::app) fn begin_load_single(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new().set_title("Load Tag").pick_file() else {
            return;
        };
        self.begin_load_single_path(path, ctx);
    }

    /// Loads the tag file at `path` into a reserved kit on a worker; the
    /// result lands through `handle_source_loaded`.
    pub(in crate::app) fn begin_load_single_path(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.switch_to_kit_for(&path) {
            return;
        }
        let (tx, kit, names) = self.source_load_parts();
        self.model.info(format!("Loading {}", path.display()));
        spawn_source_load(&tx, ctx, kit, None, move || {
            load_single_file(path, &names).map_err(|e| e.to_string())
        });
    }

    pub(in crate::app) fn begin_load_folder(&mut self, ctx: egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Load Folder")
            .pick_folder()
        else {
            return;
        };
        self.begin_load_folder_path(path, ctx);
    }

    /// Loads the folder at `path` into a reserved kit on a worker; the result
    /// lands through `handle_source_loaded`.
    pub(in crate::app) fn begin_load_folder_path(&mut self, path: PathBuf, ctx: egui::Context) {
        // A UE5 `Paks` directory (Halo: Campaign Evolved) is mounted as a
        // container set rather than walked as loose files.
        if let Some(paks) = paks_dir_for_folder(&path, &self.model.prefs.ek_folder_aliases) {
            // Remember the folder the user picked, not the container directory
            // found inside it — the same way a loose kit remembers its root
            // rather than the `tags/` subfolder it actually scans.
            self.begin_load_iostore_container_set_path(paks, &path, &ctx);
            return;
        }
        // A kit's own tags folder opens that kit, with the data folder and
        // tool options it names, rather than as a bare folder whose data
        // folder would be guessed.
        if let Some(profile) = self.profile_using_chosen_tags_folder(&path) {
            self.load_custom_editing_kit_profile(profile, ctx);
            return;
        }
        if self.switch_to_kit_for(&path) {
            return;
        }
        let (tx, kit, names) = self.source_load_parts();
        let definitions_root = locate_definitions_root();
        let ek_folder_aliases = self.model.prefs.ek_folder_aliases.clone();
        let folder_info = match resolve_folder_root(&path, &ek_folder_aliases) {
            Ok(info) => info,
            Err(error) => {
                self.release_source_load(kit);
                self.model.error(error.to_string());
                return;
            }
        };
        self.model.info(match folder_info.game {
            Some(game) => format!("Indexing {} as {game}", folder_info.scan_root.display()),
            None => format!("Indexing {}", folder_info.scan_root.display()),
        });
        let recent_path = clean_recent_path(&path);
        spawn_source_load(&tx, &ctx, kit, Some(recent_path), move || {
            load_folder(&path, &names, &definitions_root, &ek_folder_aliases)
                .map_err(|e| e.to_string())
        });
    }

    /// The profile that chose `path` as its tags folder, if any. Read from the
    /// validated layouts already cached, so asking costs no disk access.
    pub(in crate::app) fn profile_using_chosen_tags_folder(&self, path: &Path) -> Option<CustomEditingKitProfile> {
        let path = canonical_or_clean(path);
        self.model.prefs
            .custom_editing_kit_profiles
            .iter()
            .filter(|profile| profile.has_chosen_folders())
            .find(|profile| {
                self.kit_tools.editing_kit_validation
                    .custom(&profile.id)
                    .is_ok_and(|layout| same_recent_path(&layout.tags, &path))
            })
            .cloned()
    }

    pub(in crate::app) fn begin_load_monolithic(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Load Monolithic blob_index.dat")
            .add_filter("blob index", &["dat"])
            .pick_file()
        else {
            return;
        };
        self.begin_load_monolithic_path(path, ctx);
    }

    /// Loads the cache file at `path` into a reserved kit on a worker; the
    /// result lands through `handle_source_loaded`.
    pub(in crate::app) fn begin_load_monolithic_path(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.switch_to_kit_for(&path) {
            return;
        }
        let (tx, kit, names) = self.source_load_parts();
        self.model.info(format!("Opening {}", path.display()));
        let recent_path = clean_recent_path(&path);
        spawn_source_load(&tx, ctx, kit, Some(recent_path), move || {
            load_monolithic_blob_index(&path, &names).map_err(|e| e.to_string())
        });
    }

    pub(in crate::app) fn begin_load_iostore_container(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Open Halo: Campaign Evolved container (.utoc)")
            .add_filter("IoStore TOC", &["utoc"])
            .pick_file()
        else {
            return;
        };
        self.begin_load_iostore_container_path(path, ctx);
    }

    /// Mounts a single IoStore container (`.utoc`) off the UI thread; completion
    /// is reported through `WorkerMessage::SourceLoaded` like the other loaders.
    pub(in crate::app) fn begin_load_iostore_container_path(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.switch_to_kit_for(&path) {
            return;
        }
        let (tx, kit, names) = self.source_load_parts();
        let definitions_root = locate_definitions_root();
        // Mount the container against the install's `Paks` directory. A mod
        // installed in `Paks/~mods` carries no directory index of its own, and
        // only the base containers it overrides can name its chunks.
        let pak_root = self.model.campaign_evolved_pak_root();
        self.model.info(format!("Mounting {}", path.display()));
        let recent_path = clean_recent_path(&path);
        spawn_source_load(&tx, ctx, kit, Some(recent_path), move || {
            load_iostore_container(path, pak_root, &names, &definitions_root)
                .map_err(|e| e.to_string())
        });
    }

    /// Mount every container in `paks_dir` as one merged set. `requested` is the folder the user
    /// actually picked — usually the game's install root, with `paks_dir`
    /// discovered inside it — and is what the kit is remembered and matched by,
    /// so reopening the install switches to it instead of adding a second kit.
    pub(in crate::app) fn begin_load_iostore_container_set_path(
        &mut self,
        paks_dir: PathBuf,
        requested: &Path,
        ctx: &egui::Context,
    ) {
        if self.switch_to_kit_for(requested) {
            return;
        }
        let (tx, kit, names) = self.source_load_parts();
        let definitions_root = locate_definitions_root();
        self.model.info(format!("Mounting containers in {}", paks_dir.display()));
        let recent_path = clean_recent_path(requested);
        spawn_source_load(&tx, ctx, kit, Some(recent_path), move || {
            load_iostore_container_set(paks_dir, &names, &definitions_root)
                .map_err(|e| e.to_string())
        });
    }

    pub(in crate::app) fn load_recent_folder(&mut self, path: PathBuf, ctx: egui::Context) {
        if !path.exists() {
            self.model.warning(format!("Folder not found: {}", path.display()));
            self.remove_recent_folder(&path);
            return;
        }
        // A recent is reopened with the loader that recorded it: a single
        // IoStore container is remembered by its `.utoc`, which the monolithic
        // loader refuses ("expected blob_index.dat").
        if path.is_dir() {
            self.begin_load_folder_path(path, ctx);
        } else if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("utoc"))
        {
            self.begin_load_iostore_container_path(path, &ctx);
        } else {
            self.begin_load_monolithic_path(path, &ctx);
        }
    }

    pub(in crate::app) fn remember_recent_folder(&mut self, path: &Path) {
        let path = clean_recent_path(path);
        self.model.prefs
            .recent_folders
            .retain(|existing| !same_recent_path(existing, &path));
        self.model.prefs.recent_folders.insert(0, path);
        self.model.prefs.recent_folders.truncate(MAX_RECENT_FOLDERS);
    }

    pub(in crate::app) fn remove_recent_folder(&mut self, path: &Path) {
        self.model.prefs
            .recent_folders
            .retain(|existing| !same_recent_path(existing, path));
    }

    pub(in crate::app) fn open_dropped_files(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        if paths.is_empty() {
            return;
        }

        // Every dropped file is tried: the first one opened, or the first
        // refused, used to end the drop, and the rest were skipped unsaid.
        let count = paths.len();
        let mut opened = 0;
        let mut refused = 0;
        let mut reasons: Vec<String> = Vec::new();
        for path in paths {
            match self.open_dropped_file(&path, ctx) {
                Ok(true) => opened += 1,
                Ok(false) => {}
                Err(error) => {
                    refused += 1;
                    // One reason per kind: "load a kit first" for every file
                    // says nothing new after the first.
                    if !reasons.contains(&error) {
                        reasons.push(error);
                    }
                }
            }
        }

        match (opened, refused) {
            // One tag opened: opening it said what there was to say.
            (1, 0) if count == 1 => {}
            (0, 0) if count == 1 => self.model.warning("Dropped file is not a supported tag"),
            (0, 0) => self.model.warning("No supported tag files were dropped"),
            (0, _) if reasons.len() == 1 => self.model.warning(reasons.remove(0)),
            (opened, 0) => self.model.info(format!("Opened {opened} dropped tag(s)")),
            (opened, refused) => {
                self.model.warning(format!(
                    "Opened {opened} dropped tag(s); skipped {refused}: {}",
                    reasons.join("; ")
                ));
            }
        }
    }

    pub(in crate::app) fn open_dropped_file(&mut self, path: &Path, ctx: &egui::Context) -> Result<bool, String> {
        if !path.is_file() {
            return Ok(false);
        }

        let Some(source) = self.model.source() else {
            return Err("Load an editing-kit tags folder before dropping tag files".to_owned());
        };
        let Some(root) = source.source.loose_root() else {
            return Err("Drop-to-open requires a loaded loose tags folder".to_owned());
        };

        // Compared canonically, but keyed under the root as the source spells
        // it: a canonical root (`\\?\` on Windows, `/private/var` for `/var`,
        // a resolved symlink) gave the new entry a key no scan of the source
        // ever makes, so the next refresh lost or duplicated its tab.
        let canonical_root = fs::canonicalize(root)
            .map_err(|error| format!("Could not resolve loaded tags folder: {error}"))?;
        let canonical_path = fs::canonicalize(path)
            .map_err(|error| format!("Could not resolve dropped file: {error}"))?;
        let Ok(relative) = canonical_path.strip_prefix(&canonical_root) else {
            return Err(format!(
                "Dropped tag must be inside the loaded tags folder: {}",
                root.display()
            ));
        };
        let root = root.to_path_buf();
        let path = root.join(relative);

        if let Some(key) = self.model.key_for_loose_path(&path) {
            self.select_entry(key, ctx);
            return Ok(true);
        }

        let Some(entry) = loose_file_entry(&root, &path, &source.names)
            .map_err(|error| format!("Could not inspect dropped tag: {error:#}"))?
        else {
            return Ok(false);
        };

        let key = entry.key.clone();
        let folder_seeds = self.model.kits[self.model.active].folder_seeds();
        if let Some(source) = self.source_mut() {
            source.upsert_entry(entry, &folder_seeds);
        }
        self.model.kits[self.model.active].generation = self.model.kits[self.model.active].generation.wrapping_add(1);
        self.select_entry(key, ctx);
        Ok(true)
    }

    /// Scans the active kit's folder; see [`Self::begin_scan_all_entries_in`].
    pub(in crate::app) fn begin_scan_all_entries_with_label(
        &mut self,
        ctx: &egui::Context,
        label: impl Into<String>,
    ) {
        self.begin_scan_all_entries_in(self.model.active, ctx, label);
    }

    /// Trigger a background full recursive scan of `kit_index`'s loose folder,
    /// so that Groups mode and search work without expanding every tree node
    /// first. No-op if already scanning or the source is not a loose folder.
    ///
    /// The kit need not be the focused one: the Model
    /// and Bitmap Libraries ask for their own kit's scan. They used to call the
    /// active-kit version, which scanned whichever kit had focus and left
    /// theirs waiting for a scan it had recorded as requested.
    pub(in crate::app) fn begin_scan_all_entries_in(
        &mut self,
        kit_index: usize,
        ctx: &egui::Context,
        label: impl Into<String>,
    ) {
        let kit = &self.model.kits[kit_index];
        if kit.scanning_entries {
            return;
        }
        let Some(source) = kit.source.as_ref() else {
            return;
        };
        let Some(root) = source.source.loose_root().map(Path::to_path_buf) else {
            return; // monolithic/single-file already have all entries
        };
        if self.tag_ops.folder_refactor.is_some() {
            // Starting moves the generation, which makes the refactor's
            // completion look stale; it starts once the refactor ends.
            self.model.kits[kit_index].index_jobs.scan_after_refactor = true;
            return;
        }
        let names = source.names.clone();
        let tx = self.tx.clone();
        let kit = &mut self.model.kits[kit_index];
        kit.index_jobs.refreshing = false;
        kit.generation = kit.generation.wrapping_add(1);
        kit.field_index.invalidate();
        let stamp = KitStamp {
            kit: kit.id,
            generation: kit.generation,
        };
        let label = label.into();
        kit.scanning_entries = true;
        let (cancel, abandoned) = ScanCancel::new();
        kit.index_jobs.scan_cancel = Some(cancel);
        kit.index_jobs.entry_progress = Some(EntryIndexProgressState {
            label: label.clone(),
            processed: 0,
            total: 0,
            matched: 0,
        });
        self.dialogs.open(IndexingNotice);
        self.model.info(label);
        let progress_ctx = ctx.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let result = scan_folder_subtree_entries_with_progress(
                    &root,
                    std::path::Path::new(""),
                    &names,
                    move |progress| {
                        scan_still_wanted(&abandoned)?;
                        let _ = tx.send(WorkerMessage::EntryIndexScanProgress {
                            stamp,
                            processed: progress.processed,
                            total: progress.total,
                            matched: progress.matched,
                        });
                        progress_ctx.request_repaint();
                        Ok(())
                    },
                )
                .map_err(|e| e.to_string());
                WorkerMessage::AllEntriesScanned { stamp, result }
            },
            move |error| WorkerMessage::AllEntriesScanned {
                stamp,
                result: Err(error),
            },
        );
    }

    /// Load the complete tag list for the bulk Extract menu, which offers
    /// this only while the catalogue is incomplete. A complete catalogue is
    /// installed at once; otherwise the progress-reporting scan that indexing
    /// uses runs on a worker. This scans paths and types; extraction reads the
    /// payloads.
    pub(in crate::app) fn begin_load_extraction_catalog(&mut self, ctx: &egui::Context) {
        let kit_index = self.model.active;
        if self.model.kits[kit_index].scanning_entries {
            self.model.warning("A folder scan is already running");
            return;
        }
        let Some(source) = self.model.kits[kit_index].source.as_ref() else {
            return;
        };
        if source.source.loose_root().is_none() {
            return;
        }
        if !source.complete_scan {
            self.begin_scan_all_entries_with_label(ctx, "Loading Folder...");
            return;
        }
        let entries = source.all_entries.iter().cloned().collect();
        self.install_folder_extractables(kit_index, Path::new(""), entries);
        self.model.info("Loaded the entire Tags folder for extraction");
    }

    /// Merge a recursively-scanned scope into the lazy entry list and replace
    /// that scope in every browser tree whose root overlaps it.
    pub(in crate::app) fn install_folder_extractables(
        &mut self,
        kit_index: usize,
        rel_path: &Path,
        scanned: Vec<TagEntry>,
    ) {
        let kit = &mut self.model.kits[kit_index];
        let view = &mut self.views[kit.id];
        let Some(source) = kit.source.as_mut() else {
            return;
        };
        let mut known: HashSet<String> = source
            .entries
            .iter()
            .map(|entry| entry.key.clone())
            .collect();
        source.entries.extend(
            scanned
                .into_iter()
                .filter(|entry| known.insert(entry.key.clone())),
        );
        replace_loaded_tree_scope(&mut source.tree, Path::new(""), rel_path, &source.entries);
        source.group_tree = crate::core::source::build_group_tree(&source.entries);
        let new_generation = kit.generation.wrapping_add(1);
        for pane in view.browser.folder_browsers.values_mut() {
            replace_loaded_tree_scope(&mut pane.tree, &pane.rel_path, rel_path, &source.entries);
            // Keep the materialized tree installed above. Marking it stale
            // caused the next frame to replace it with a direct-only lazy tree.
            pane.cached_generation = new_generation;
            pane.group_tree_for = None;
            pane.filter_cache = FilterCache::default();
        }
        kit.generation = new_generation;
    }

    /// The per-frame refresh check, for every kit whose refresh is due. Only
    /// the active kit used to be checked, so a kit beside it in a split view
    /// never refreshed, though its folder watch asked for it.
    pub(in crate::app) fn maybe_refresh_entry_index(&mut self, ctx: &egui::Context) {
        if self.tag_ops.folder_refactor.is_some() {
            return;
        }
        for kit_index in 0..self.model.kits.len() {
            if std::mem::take(&mut self.model.kits[kit_index].index_jobs.scan_after_refactor) {
                self.begin_scan_all_entries_in(kit_index, ctx, "Indexing tags...");
            }
        }
        for kit_index in 0..self.model.kits.len() {
            self.maybe_refresh_entry_index_in(kit_index, ctx);
        }
    }

    fn maybe_refresh_entry_index_in(&mut self, kit_index: usize, ctx: &egui::Context) {
        let kit = &self.model.kits[kit_index];
        if kit.scanning_entries || kit.index_jobs.refreshing || kit.index_jobs.building_references {
            return;
        }
        let now = ctx.input(|input| input.time);
        if now < kit.index_jobs.next_refresh_at {
            return;
        }
        // Gated on the completed scan rather than on its finding something:
        // a kit whose scan found no tags (a fresh tags folder Tool is filling)
        // was never refreshed again, whatever its folder watch reported. A
        // folder of no known game refreshes too, once something has scanned
        // it whole: its folder watch kept reporting changes that nothing
        // applied. Its refresh rescans the folder, having no index to check.
        let should_refresh = kit.source.as_ref().is_some_and(|source| {
            source.complete_scan && source.source.is_loose_folder()
        });
        if should_refresh {
            self.begin_refresh_entry_index_in(kit_index, &ctx.clone());
        } else {
            self.schedule_next_entry_index_refresh(kit_index, ctx);
        }
    }

    pub(in crate::app) fn begin_refresh_entry_index(&mut self, ctx: &egui::Context) {
        self.begin_refresh_entry_index_in(self.model.active, ctx);
    }

    /// Refresh `kit_index`'s entry index off the UI thread.
    pub(in crate::app) fn begin_refresh_entry_index_in(&mut self, kit_index: usize, ctx: &egui::Context) {
        if self.tag_ops.folder_refactor.is_some()
            || self.model.kits[kit_index].scanning_entries || self.model.kits[kit_index].index_jobs.refreshing {
            return;
        }
        let kit = &self.model.kits[kit_index];
        let stamp = KitStamp { kit: kit.id, generation: kit.generation };
        let source_session = kit.source_session;
        let Some(source) = kit.source.as_ref() else {
            return;
        };
        let Some(root) = source.source.loose_root().map(Path::to_path_buf) else {
            return;
        };
        let game = source.game;
        let names = source.names.clone();
        let tag_source = source.source.clone();
        self.model.kits[kit_index].index_jobs.refreshing = true;
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::EntryIndexRefreshed {
                stamp,
                source_session,
                result: (if let Some(game) = game {
                    crate::core::source::refresh_entry_index(game.as_str(), &root, &names)
                        .map(|refresh| persist_entry_index_changes(game.as_str(), &root, &tag_source, refresh))
                        .map_err(|e| e.to_string())
                } else {
                    crate::core::source::scan_folder_subtree_entries(&root, Path::new(""), &names)
                        .map(|entries| EntryIndexRefresh {
                            entries, changed: true, added: 0, updated: 0, removed: 0,
                            touched: Vec::new(), removed_keys: Vec::new(), touched_dependencies: Vec::new(), errors: Vec::new(),
                        }).map_err(|error| error.to_string())
                }).map(PreparedEntryIndexRefresh::new),
            },
            move |error| WorkerMessage::EntryIndexRefreshed {
                stamp,
                source_session,
                result: Err(error),
            },
        );
    }

    pub(in crate::app) fn schedule_next_entry_index_refresh(&mut self, kit: usize, ctx: &egui::Context) {
        let now = ctx.input(|input| input.time);
        let kit = &mut self.model.kits[kit];
        let interval = if kit.disk.trusted() {
            WATCHED_ENTRY_INDEX_REFRESH_INTERVAL_SECS
        } else {
            ENTRY_INDEX_REFRESH_INTERVAL_SECS
        };
        kit.index_jobs.next_refresh_at = if std::mem::take(&mut kit.index_jobs.refresh_again) {
            let wait = kit.index_jobs.watched_refresh_wait();
            ctx.request_repaint_after(wait);
            now + wait.as_secs_f64()
        } else {
            now + interval
        };
    }

    /// The kit's folder changed: refresh its browser at the next chance, or
    /// after the refresh already running, leaving [`WATCHED_REFRESH_GAP`]
    /// after the last one.
    pub(in crate::app) fn refresh_entry_index_soon(&mut self, kit: usize, ctx: &egui::Context) {
        // A full scan blocks refreshes too, and the schedule it sets when it
        // lands would push a "soon" deadline out to the backstop interval;
        // the request waits for it the way it waits for a refresh.
        let scanning = self.model.kits[kit].scanning_entries;
        let jobs = &mut self.model.kits[kit].index_jobs;
        if jobs.refreshing || scanning {
            jobs.refresh_again = true;
            return;
        }
        let wait = jobs.watched_refresh_wait();
        let now = ctx.input(|input| input.time);
        jobs.next_refresh_at = jobs.next_refresh_at.min(now + wait.as_secs_f64());
        ctx.request_repaint_after(wait);
    }

    #[cfg(test)]
    pub(in crate::app) fn apply_entry_index_refresh(
        &mut self,
        kit_index: usize,
        refresh: EntryIndexRefresh,
        ctx: &egui::Context,
    ) {
        let PreparedEntryIndexRefresh { refresh, catalog } = PreparedEntryIndexRefresh::new(refresh);
        self.apply_prepared_entry_index_refresh(kit_index, refresh, catalog, ctx);
    }

    fn apply_prepared_entry_index_refresh(
        &mut self,
        kit_index: usize,
        refresh: EntryIndexRefresh,
        catalog: PreparedEntryCatalog,
        ctx: &egui::Context,
    ) {
        let EntryIndexRefresh {
            entries,
            changed,
            added,
            updated,
            removed,
            removed_keys,
            touched_dependencies,
            errors,
            ..
        } = refresh;
        let PreparedEntryCatalog { group_tree, folders, keys } = catalog;
        self.follow_letter_case_renames(kit_index, &entries, &keys, ctx);
        // A sound player's clip that had nothing to preview may read a
        // `.sound` that this change wrote.
        if changed {
            crate::app::editor::forget_unplayable_previews(ctx);
        }
        // An open tag whose file is not in the refreshed set keeps its
        // entry, so its tab stays open, marked missing, and can still be
        // saved. A held document (a Material Editor shader with no tab) is
        // as open as a tab: without its entry, Save could only fail.
        {
            let kit = &mut self.model.kits[kit_index];
            let lost: Vec<TagEntry> = kit
                .open_tabs
                .iter()
                .chain(kit.held_documents.keys())
                .filter(|key| kit.disk.missing_entry(key).is_none())
                .filter(|key| kit.parsed_tags.get(*key).is_some_and(|doc| doc.disk.is_some()))
                .filter(|key| !keys.contains(&entries, key))
                .filter_map(|key| kit.entry_for_key(key).cloned())
                .filter(|entry| matches!(entry.location, TagEntryLocation::LooseFile(_)))
                .collect();
            for entry in lost {
                kit.disk.notices.insert(entry.key.clone(), DiskNotice::Missing(entry));
            }
        }
        let n = entries.len();
        let initialized = self.model.kits[kit_index].source.as_ref()
            .is_some_and(|source| source.complete_scan && source.all_entries.len() == n);
        let browser_refresh_error = if changed || !initialized {
            let error = self.install_prepared_entry_set(kit_index, entries, group_tree, folders);
            crate::app::browser::invalidate_browser_navigation(ctx);
            let kit = &self.model.kits[kit_index];
            let browser = &self.views[kit.id].browser;
            let valid_selection = |key: &String| {
                if let Some(folder) = key.strip_prefix(crate::app::browser::FOLDER_PANE_PREFIX) {
                    self.model.loaded_tags_root_for(kit_index)
                        .is_some_and(|root| root.join(tag_path::to_relative(folder)).is_dir())
                } else {
                    kit.source.as_ref().is_some_and(|source| keys.contains(&source.all_entries, key))
                }
            };
            if browser.views().any(|view| view.selected_tag.as_ref().is_some_and(|key| !valid_selection(key)))
                || browser.folder_browsers.values().any(|pane| pane.selected_tag.as_ref().is_some_and(|key| !valid_selection(key))) {
                let kit_id = kit.id;
                self.clear_browser_selection_for(kit_id, ctx);
            }
            error
        } else {
            None
        };
        // Patched, not dropped: the worker read the changed tags' references
        // and already wrote them (and the index rows) to disk. Dropping it, as
        // this used to, left "References to" unavailable until a manual
        // rebuild after any change the refresh noticed, including the user's
        // own saves.
        for key in &removed_keys {
            self.model.kits[kit_index].set_tag_references(key, None);
        }
        // A favourite whose file went outside Baboon would otherwise stay
        // listed until the next kit load, offering a tag that is not there.
        if removed > 0 {
            self.refresh_favorite_entries_for(kit_index);
        }
        for (key, deps) in touched_dependencies {
            self.model.kits[kit_index].set_tag_references(&key, Some(deps));
        }
        self.model.set_status(browser_refresh_error.map_or_else(
            || {
                Status::info(format!(
                    "Index updated: {n} tags ({added} added, {updated} changed, {removed} removed)"
                ))
            },
            |error| Status::error(format!("Index updated, but browser refresh failed: {error}")),
        ));
        if let Some(first) = errors.first() {
            self.model.error(format!(
                "{}; {} tag(s) could not be indexed, first {first}",
                self.model.status,
                errors.len()
            ));
        }
    }

    /// Move each open tag whose folders or name changed only in letter case
    /// onto the key the refreshed `entries` give its file, carrying its
    /// document, undo history and tabs with it.
    ///
    /// Windows and macOS find a file in any case, so after a folder is renamed
    /// from `bitmaps` to `Bitmaps` outside Baboon the open tag's path still
    /// opens it, but the scan now keys it by the new spelling. The tab kept the
    /// old key, which the refreshed source no longer had: it read "This tag is
    /// no longer in the source" (Windows, which counted the file as present),
    /// or was marked missing although it was there (macOS). The test is the
    /// file system's own: the old path must still reach a file, which on a
    /// case-sensitive one it does only when the old name is still there, and
    /// then it is still listed under its own key and nothing moves.
    fn follow_letter_case_renames(&mut self, kit_index: usize, entries: &[TagEntry], keys: &EntryKeys, ctx: &egui::Context) {
        let kit = &self.model.kits[kit_index];
        let held: Vec<String> = kit
            .open_tabs
            .iter()
            .chain(kit.parsed_tags.keys())
            .filter(|key| !keys.contains_exact(entries, key))
            .filter(|key| crate::core::tag_key::file_key_path(key).is_some_and(Path::is_file))
            .cloned()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if held.is_empty() {
            return;
        }
        let mut by_identity: HashMap<String, Option<&str>> = HashMap::new();
        for entry in entries {
            by_identity
                .entry(crate::core::tag_key::key_identity(&entry.key))
                .and_modify(|key| *key = None)
                .or_insert(Some(entry.key.as_str()));
        }
        let moves: Vec<(String, String)> = held
            .into_iter()
            .filter_map(|old| {
                // Two listed files a key could mean (a case-sensitive folder)
                // is not a rename, and neither is a key something already
                // holds.
                let new = by_identity.get(&crate::core::tag_key::key_identity(&old)).copied().flatten()?;
                (!kit.parsed_tags.contains_key(new) && !kit.open_tabs.iter().any(|tab| tab == new))
                    .then(|| (old, new.to_owned()))
            })
            .collect();
        if moves.is_empty() {
            return;
        }
        let KitMut { kit, view } = self.kit_and_view(kit_index);
        let pairs: Vec<(&str, &str)> = moves.iter().map(|(old, new)| (old.as_str(), new.as_str())).collect();
        let in_flight = crate::app::tag_ops::rename_in_place::rekey_tags_in_kit(kit, view, &pairs);
        let rereads: Vec<(String, bool)> = moves
            .iter()
            .zip(in_flight)
            .filter_map(|((_, new), reload)| Some((new.clone(), reload?)))
            .collect();
        for (new, reload) in rereads {
            self.reread_rekeyed_tag(kit_index, &new, reload, ctx);
        }
        self.remap_favorites_for_folders(kit_index, &moves.into_iter().collect(), &[]);
    }

    /// Adopt a complete entry set for a kit: the full list and its group tree,
    /// preserving the lazy folders already loaded, and advancing its generation.
    /// Shared by the full scan and the periodic refresh, which used to do this
    /// separately and had drifted (only one of them moved the generation).
    /// Returns the browser reset's error, if it failed.
    pub(in crate::app) fn install_complete_entry_set(
        &mut self,
        kit_index: usize,
        entries: Vec<TagEntry>,
    ) -> Option<String> {
        let group_tree = crate::core::source::build_group_tree(&entries);
        let folders = IndexedFolders::new(&entries);
        self.install_prepared_entry_set(kit_index, entries, group_tree, folders)
    }

    fn install_prepared_entry_set(
        &mut self,
        kit_index: usize,
        entries: Vec<TagEntry>,
        group_tree: TagTree,
        folders: IndexedFolders,
    ) -> Option<String> {
        let kit = &mut self.model.kits[kit_index];
        let source = kit.source.as_mut()?;
        let old_groups = std::mem::replace(&mut source.group_tree, group_tree);
        let old_entries = std::mem::replace(&mut source.all_entries, entries.into());
        source.complete_scan = true;
        let new_generation = kit.generation.wrapping_add(1);
        let browser = &mut self.views[kit.id].browser;
        let error = if let Some(root) = source.source.loose_root() {
            // Stage the complete browser before replacing it: even one frame
            // with unloaded descendants clamps the scroll area back to the top.
            let rebuilt = (|| -> Result<_, String> {
                let mut rebuild = MaterializedFolderRefresh::new(root, &source.all_entries, &folders);
                let tree = rebuild.tree(Path::new(""), &source.tree)?;
                let mut panes = Vec::new();
                for (key, pane) in &browser.folder_browsers {
                    let tree = if root.join(&pane.rel_path).exists() {
                        rebuild.tree(&pane.rel_path, &pane.tree)?
                    } else {
                        TagTree::default()
                    };
                    panes.push((key.clone(), tree));
                }
                Ok((tree, rebuild.entries, panes))
            })();
            match rebuilt {
                Ok((tree, entries, panes)) => {
                    source.tree = tree;
                    *source.entries = entries;
                    for (key, tree) in panes {
                        let pane = browser.folder_browsers.get_mut(&key).unwrap();
                        pane.tree = tree;
                        pane.cached_generation = new_generation;
                        pane.group_tree_for = None;
                    }
                    None
                }
                Err(error) => Some(error),
            }
        } else {
            None
        };
        retire_catalog(old_entries.len().max(source.all_entries.len()), (old_entries, old_groups, folders));
        kit.field_index.invalidate();
        kit.generation = new_generation;
        self.refresh_recent_entries_for(kit_index);
        error
    }
}

/// The container directory a picked folder opens as, if it is one. A folder
/// in an editing kit (told by the kit folder's name, as the loader tells its
/// game) is a loose kit and holds no containers, so it is not searched: the
/// search lists every directory four levels down, which took 31 ms on the
/// H3EK root and 85 ms on its tags folder, on the UI thread, to find nothing.
pub(in crate::app) fn paks_dir_for_folder(path: &Path, aliases: &[EkFolderAlias]) -> Option<PathBuf> {
    if crate::core::source::editing_kit_named_in(path, aliases).is_some() {
        return None;
    }
    crate::core::source::find_paks_dir(path)
}

/// The refresh worker's index snapshot, with the work that depends only on
/// its entry list already done. A manual refresh can join an in-flight scan
/// even if nothing on disk changed, so every successful reply carries this.
pub(in crate::app) struct PreparedEntryIndexRefresh {
    refresh: EntryIndexRefresh,
    catalog: PreparedEntryCatalog,
}

impl PreparedEntryIndexRefresh {
    pub(in crate::app) fn new(refresh: EntryIndexRefresh) -> Self {
        let entries = &refresh.entries;
        let catalog = PreparedEntryCatalog {
            group_tree: crate::core::source::build_group_tree(entries),
            folders: IndexedFolders::new(entries),
            keys: EntryKeys::new(entries),
        };
        Self { refresh, catalog }
    }
}

struct PreparedEntryCatalog {
    group_tree: TagTree,
    folders: IndexedFolders,
    keys: EntryKeys,
}

/// Positions sorted by exact entry key, with the scan's own entry order intact
/// for the group tree and folder buckets.
struct EntryKeys(Vec<usize>);

impl EntryKeys {
    fn new(entries: &[TagEntry]) -> Self {
        let mut keys: Vec<usize> = (0..entries.len()).collect();
        keys.sort_unstable_by(|&a, &b| entries[a].key.cmp(&entries[b].key));
        Self(keys)
    }

    fn contains_exact(&self, entries: &[TagEntry], key: &str) -> bool {
        self.0.binary_search_by(|&index| entries[index].key.as_str().cmp(key)).is_ok()
    }

    fn contains(&self, entries: &[TagEntry], key: &str) -> bool {
        self.contains_exact(entries, key)
            || (cfg!(windows) && entries.iter().any(|entry| crate::core::tag_key::same_entry_key(&entry.key, key)))
    }
}

/// Folder buckets indexed into the same snapshot as the group tree. Match
/// exact spelling first so `bitmaps` and `Bitmaps` remain separate on
/// case-sensitive volumes; folded spelling is only a rename fallback.
struct IndexedFolders {
    exact: HashMap<String, Vec<usize>>,
    folded: HashMap<String, Vec<String>>,
}

impl IndexedFolders {
    fn new(indexed: &[TagEntry]) -> Self {
        let mut exact: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, entry) in indexed.iter().enumerate() {
            let key = folder_key_of(&entry.display_path);
            if let Some(indices) = exact.get_mut(key.as_ref()) {
                indices.push(index);
            } else {
                exact.insert(key.into_owned(), vec![index]);
            }
        }
        let mut folded: HashMap<String, Vec<String>> = HashMap::new();
        for key in exact.keys() {
            folded.entry(key.to_ascii_lowercase()).or_default().push(key.clone());
        }
        Self { exact, folded }
    }
}

/// Rebuild just the folders the live browser has loaded. Directory listings
/// include empty folders, while tag rows come from the prepared snapshot.
struct MaterializedFolderRefresh<'a> {
    root: &'a Path,
    indexed: &'a [TagEntry],
    folders: &'a IndexedFolders,
    entry_indices: HashMap<&'a str, usize>,
    entries: Vec<TagEntry>,
}

/// [`exact_folder_key`] of the folder the tag at `display_path` is in. A path
/// spelled plainly (`\`-separated, no empty, `.` or drive segments) is its
/// own key up to its last separator, borrowed; any other goes the long way,
/// through a relative path. Bucket construction runs on the refresh worker.
fn folder_key_of(display_path: &str) -> std::borrow::Cow<'_, str> {
    let plain = !display_path.contains(['/', ':'])
        && !display_path.starts_with(tag_path::SEPARATOR)
        && !display_path.ends_with(tag_path::SEPARATOR)
        && display_path.split(tag_path::SEPARATOR).all(|segment| !segment.is_empty() && segment != ".");
    if plain {
        return std::borrow::Cow::Borrowed(tag_path::parent(display_path).unwrap_or(""));
    }
    let relative = tag_path::to_relative(display_path);
    std::borrow::Cow::Owned(exact_folder_key(relative.parent().unwrap_or_else(|| Path::new(""))))
}

/// A folder's relative path as spelled, the way [`extraction_scope_key`]
/// spells it before folding its case.
fn exact_folder_key(path: &Path) -> String {
    tag_path::relative_tag_path(path)
        .trim_matches(tag_path::SEPARATOR)
        .to_owned()
}

/// The loaded and expanded flags of the folders a tree had, kept across the
/// rebuild: by exact spelling, and case-folded as the fallback.
#[derive(Default)]
struct LoadedFolderFlags {
    exact: HashMap<String, (bool, bool)>,
    folded: HashMap<String, (bool, bool)>,
}

impl LoadedFolderFlags {
    fn remember(&mut self, nodes: &[TagTreeNode]) {
        for node in nodes {
            let flags = (node.children_loaded, node.entries_loaded);
            let exact = exact_folder_key(&node.rel_path);
            self.folded.entry(exact.to_ascii_lowercase()).or_insert(flags);
            self.exact.insert(exact, flags);
            self.remember(&node.children);
        }
    }

    fn get(&self, folder: &Path) -> Option<(bool, bool)> {
        let exact = exact_folder_key(folder);
        self.exact
            .get(&exact)
            .or_else(|| self.folded.get(&exact.to_ascii_lowercase()))
            .copied()
    }
}

impl<'a> MaterializedFolderRefresh<'a> {
    fn new(root: &'a Path, indexed: &'a [TagEntry], folders: &'a IndexedFolders) -> Self {
        Self { root, indexed, folders, entry_indices: HashMap::new(), entries: Vec::new() }
    }

    fn direct_entries(&mut self, folder: &Path) -> Vec<usize> {
        let exact = exact_folder_key(folder);
        let keys = if self.folders.exact.contains_key(&exact) {
            std::slice::from_ref(&exact)
        } else {
            self.folders.folded.get(&exact.to_ascii_lowercase()).map(Vec::as_slice).unwrap_or_default()
        };
        let mut indices = Vec::new();
        for key in keys {
            for &source_index in &self.folders.exact[key] {
                let entry = &self.indexed[source_index];
                let index = if let Some(&index) = self.entry_indices.get(entry.key.as_str()) {
                    index
                } else {
                    let index = self.entries.len();
                    self.entries.push(entry.clone());
                    self.entry_indices.insert(entry.key.as_str(), index);
                    index
                };
                indices.push(index);
            }
        }
        indices
    }

    fn directories(&self, folder: &Path) -> Result<TagTree, String> {
        let mut tree = crate::core::source::build_folder_directory_tree(&self.root.join(folder))
            .map_err(|error| error.to_string())?;
        for node in &mut tree.children {
            node.rel_path = folder.join(&node.rel_path);
        }
        Ok(tree)
    }

    /// `folder`'s tree with its own tags, re-expanding the folders `previous`
    /// had loaded.
    fn tree(&mut self, folder: &Path, previous: &TagTree) -> Result<TagTree, String> {
        let mut loaded = LoadedFolderFlags::default();
        loaded.remember(&previous.children);
        let mut tree = self.directories(folder)?;
        tree.entries = self.direct_entries(folder);
        self.restore(&mut tree.children, &loaded)?;
        Ok(tree)
    }

    fn restore(&mut self, nodes: &mut [TagTreeNode], loaded: &LoadedFolderFlags) -> Result<(), String> {
        for node in nodes {
            let Some((children_loaded, entries_loaded)) = loaded.get(&node.rel_path) else { continue; };
            if entries_loaded {
                node.entries = self.direct_entries(&node.rel_path);
                node.entries_loaded = true;
            }
            if children_loaded {
                node.children = self.directories(&node.rel_path)?.children;
                node.children_loaded = true;
                self.restore(&mut node.children, loaded)?;
            }
        }
        Ok(())
    }
}
pub(in crate::app) fn extraction_scope_key(path: &Path) -> String {
    tag_path::relative_tag_path(path)
        .trim_matches(tag_path::SEPARATOR)
        .to_ascii_lowercase()
}

pub(in crate::app) fn scope_contains(parent: &str, child: &str) -> bool {
    parent.is_empty() || tag_path::is_within(child, parent)
}

pub(in crate::app) fn mark_tree_loaded(tree: &mut TagTree) {
    fn mark(node: &mut TagTreeNode) {
        node.children_loaded = true;
        node.entries_loaded = true;
        for child in &mut node.children {
            mark(child);
        }
    }
    for node in &mut tree.children {
        mark(node);
    }
}

pub(in crate::app) fn find_tree_node_mut<'a>(
    nodes: &'a mut [TagTreeNode],
    wanted: &str,
) -> Option<&'a mut TagTreeNode> {
    for node in nodes {
        if extraction_scope_key(&node.rel_path) == wanted {
            return Some(node);
        }
        if let Some(found) = find_tree_node_mut(&mut node.children, wanted) {
            return Some(found);
        }
    }
    None
}

/// Replace the overlap between a browser tree rooted at `tree_root` and one
/// recursively loaded extraction scope. Entry indices continue to address the
/// shared lazy `entries` vector.
pub(in crate::app) fn replace_loaded_tree_scope(
    tree: &mut TagTree,
    tree_root: &Path,
    loaded_scope: &Path,
    entries: &[TagEntry],
) {
    let root_key = extraction_scope_key(tree_root);
    let scope_key = extraction_scope_key(loaded_scope);
    if scope_contains(&scope_key, &root_key) {
        *tree = crate::core::source::build_tree_beneath(entries, tree_root);
        mark_tree_loaded(tree);
    } else if scope_contains(&root_key, &scope_key) {
        let mut replacement = crate::core::source::build_tree_beneath(entries, loaded_scope);
        mark_tree_loaded(&mut replacement);
        if let Some(node) = find_tree_node_mut(&mut tree.children, &scope_key) {
            node.children = replacement.children;
            node.entries = replacement.entries;
            node.children_loaded = true;
            node.entries_loaded = true;
        }
    }
}

pub(in crate::app) fn loose_entry_key_for_canonical_path<'a>(
    mut entries: impl Iterator<Item = &'a TagEntry>,
    canonical_path: &Path,
) -> Option<String> {
    entries.find_map(|entry| match &entry.location {
        TagEntryLocation::LooseFile(entry_path)
            if fs::canonicalize(entry_path)
                .ok()
                .is_some_and(|path| path == canonical_path) =>
        {
            Some(entry.key.clone())
        }
        _ => None,
    })
}

/// Write what a refresh found into the on-disk indexes, row by row, and read
/// the references of the tags that changed. Runs on the refresh worker.
///
/// A refresh used to hand the whole entry list back to the UI, which dropped
/// the reference index and spawned a rewrite of every index row, a stat per
/// tag although the refresh had just taken them all. Only the tags that
/// changed are touched now.
pub(in crate::app) fn persist_entry_index_changes(
    game: &str,
    root: &Path,
    tag_source: &TagSource,
    mut refresh: EntryIndexRefresh,
) -> EntryIndexRefresh {
    // One connection for the whole refresh. `None` when the folder has no
    // index yet, which writes nothing, as the per-tag calls did.
    let mut writer = if refresh.removed_keys.is_empty() && refresh.touched.is_empty() {
        None
    } else {
        match crate::core::source::EntryIndexWriter::open(game, root) {
            Ok(writer) => writer,
            Err(error) => {
                refresh.errors.push(format!("could not open the index: {error:#}"));
                None
            }
        }
    };
    for key in &refresh.removed_keys {
        if let Some(writer) = writer.as_mut()
            && let Err(error) = writer.delete_with_dependencies(key)
        {
            refresh.errors.push(format!("{key}: {error:#}"));
        }
    }
    // Each tag's row (its fingerprint) and its references go in one
    // transaction. Written apart with the errors dropped, a failure between
    // them left a current fingerprint over stale references, and no later
    // refresh would look at that tag again.
    // Gathered apart and appended after: the loop borrows `refresh` for its
    // entries.
    let mut touched_dependencies = Vec::with_capacity(refresh.touched.len());
    let mut errors = Vec::new();
    for entry in refresh.touched_entries() {
        // Stat before reading: the row's fingerprint must not be newer than
        // the references it is written with.
        let stamp = crate::core::source::ReadStamp::take(entry);
        let references = read_entry_dependencies(tag_source, entry);
        // References that could not be read leave the old ones in place, so
        // the row goes in without a fingerprint: a current one would tell the
        // next refresh the tag is up to date and keep the stale references.
        let stamp = if references.is_ok() { stamp } else { crate::core::source::ReadStamp::unknown() };
        let written = match writer.as_mut() {
            Some(writer) => writer.upsert_with_dependencies(root, entry, references.as_deref().ok(), stamp),
            None => Ok(()),
        };
        if let Err(error) = written {
            errors.push(format!("{}: {error:#}", entry.display_path));
        }
        match references {
            Ok(references) => touched_dependencies.push((entry.key.clone(), references)),
            Err(error) => errors.push(format!(
                "{}: could not read its references: {error}",
                entry.display_path
            )),
        }
    }
    refresh.errors.append(&mut errors);
    refresh.touched_dependencies.append(&mut touched_dependencies);
    refresh
}

impl Model {
    /// The `Paks` directory of the Campaign Evolved install this session is
    /// working with — an already-mounted container set's own root, else the
    /// install configured in Settings. `None` when neither is known, which is
    /// the only case where a container has to be mounted on its own.
    pub(in crate::app) fn campaign_evolved_pak_root(&self) -> Option<PathBuf> {
        let mounted = self.kits.iter().find_map(|kit| {
            match kit.source.as_ref().map(|source| &source.source) {
                Some(TagSource::IoStoreContainerSet { root, .. }) => Some(root.clone()),
                _ => None,
            }
        });
        mounted.or_else(|| {
            self.prefs
                .custom_editing_kit_profiles
                .iter()
                .filter(|profile| profile.is_campaign_evolved())
                .find_map(|profile| crate::core::source::find_paks_dir(&profile.root))
        })
    }

    /// The key of the listed tag at `path`, spelled under the source's own
    /// root. Matched by key, with no file system call: canonicalizing every
    /// entry that was not byte-equal cost two calls per tag, tens of
    /// thousands on a drop of a tag not yet listed.
    pub(in crate::app) fn key_for_loose_path(&self, path: &Path) -> Option<String> {
        let source = self.source()?;
        let wanted = crate::core::tag_key::file_entry_key(path);
        source
            .entries
            .iter()
            .chain(source.all_entries.iter())
            .find_map(|entry| {
                let TagEntryLocation::LooseFile(existing) = &entry.location else {
                    return None;
                };
                (existing == path || crate::core::tag_key::same_entry_key(&entry.key, &wanted))
                    .then(|| entry.key.clone())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::kits::loading::replace_loaded_tree_scope;
    use crate::app::references::dependencies::tests::entry;

    /// A held document whose file was deleted keeps its entry through an
    /// index refresh and is marked missing, as an open tab is.
    #[test]
    fn a_held_document_whose_file_went_is_marked_missing_by_a_refresh() {
        use crate::app::loose_fixture::{LooseKit, app, ctx};
        let fixture = LooseKit::new("held-missing", "halo3_mcc");
        fixture.write_mcc("shaders\\crate", "shader", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let key = fixture.hold(&mut app, "shaders\\crate.shader", "material editor");
        std::fs::remove_file(fixture.path("shaders\\crate.shader")).unwrap();
        let entries = crate::core::source::scan_folder_subtree_entries(&fixture.root, Path::new(""), &fixture.names()).unwrap();
        app.apply_entry_index_refresh(
            0,
            EntryIndexRefresh { removed: 1, ..EntryIndexRefresh::changed(entries) },
            &ctx(),
        );
        assert!(app.model.kits[0].disk.missing_entry(&key).is_some(), "the held tag is marked missing");
    }

    /// A folder in an editing kit is never searched for containers, even
    /// one holding a `Paks` folder of them; the same folder anywhere else
    /// still opens as the container set it holds.
    #[test]
    fn a_folder_in_an_editing_kit_is_not_searched_for_containers() {
        let guard = crate::core::test_kits::guarded_temp_dir("baboon-paks-in-kit");
        let root = guard.path().to_path_buf();
        for parent in ["H3EK", "Elsewhere"] {
            let paks = root.join(parent).join("mods").join("Paks");
            std::fs::create_dir_all(&paks).unwrap();
            std::fs::write(paks.join("pakchunk0-WinGDK.utoc"), b"").unwrap();
        }
        assert_eq!(paks_dir_for_folder(&root.join("H3EK"), &[]), None);
        assert_eq!(paks_dir_for_folder(&root.join("H3EK").join("mods"), &[]), None, "a folder inside the kit");
        assert_eq!(
            paks_dir_for_folder(&root.join("Elsewhere"), &[]),
            Some(root.join("Elsewhere").join("mods").join("Paks")),
        );
    }

    /// The borrowed folder key of a plainly spelled tag path is the one the
    /// relative-path round trip gives, and an unusual spelling still takes
    /// the round trip.
    #[test]
    fn a_tags_folder_key_is_the_round_trips() {
        let long_way = |display: &str| {
            let relative = tag_path::to_relative(display);
            exact_folder_key(relative.parent().unwrap_or_else(|| Path::new("")))
        };
        for display in [
            r"objects\weapons\rifle\assault_rifle.weapon",
            "crate.scenery",
            r"Objects\Mixed Case\ünïcode.bitmap",
            r"objects\\doubled\x.weapon",
            r"\leading\x.weapon",
            r"objects/forward/x.weapon",
            r"objects\.\x.weapon",
            r"a\..\x.weapon",
        ] {
            assert_eq!(folder_key_of(display), long_way(display), "{display}");
        }
        assert!(matches!(folder_key_of(r"objects\x.weapon"), std::borrow::Cow::Borrowed("objects")));
        assert!(matches!(folder_key_of(r"objects/x.weapon"), std::borrow::Cow::Owned(_)));
    }

    /// On a case-sensitive volume, two folders differing only in letter case
    /// each list their own tags after a refresh, not both folders' tags.
    #[test]
    fn case_twin_folders_each_list_only_their_own_tags() {
        let kit = crate::app::loose_fixture::LooseKit::new("case-twin-folders", "halo3_mcc");
        kit.write_mcc(r"twin\lower", "weapon", |_| {});
        kit.write_mcc(r"TWIN\upper", "weapon", |_| {});
        let root = kit.path("twin").parent().expect("the tags folder").to_path_buf();
        let folders = std::fs::read_dir(&root).map(|read| read.count()).unwrap_or(0);
        if folders < 2 {
            eprintln!("skipped: {} is not case-sensitive, so the twin folders are one", root.display());
            return;
        }
        let entries = kit.entries();
        let folders = IndexedFolders::new(&entries);
        let mut rebuild = MaterializedFolderRefresh::new(&root, &entries, &folders);
        let tree = rebuild.tree(Path::new(""), &TagTree::default()).expect("list the folders");
        assert_eq!(tree.children.len(), 2);
        for node in &tree.children {
            let listed = rebuild.direct_entries(&node.rel_path);
            assert_eq!(listed.len(), 1, "{} lists {} tags", node.rel_path.display(), listed.len());
        }
    }

    /// Dropping several tags opens every one of them, not just the first.
    #[test]
    fn every_dropped_tag_is_opened() {
        let kit = crate::app::loose_fixture::LooseKit::new("drop-several", "halo3_mcc");
        let first = kit.write_mcc(r"objects\first", "weapon", |_| {});
        let second = kit.write_mcc(r"objects\second", "weapon", |_| {});
        let mut app = Baboon::for_test();
        kit.install(&mut app);
        let ctx = egui::Context::default();
        app.open_dropped_files(vec![first, second], &ctx);
        let id = app.model.kits[app.model.active].id;
        for rel in [r"objects\first.weapon", r"objects\second.weapon"] {
            let key = kit.key(rel);
            assert!(app.views[id].has_pane(&key), "{rel} was not opened");
        }
        assert_eq!(app.model.status, "Opened 2 dropped tag(s)");
    }

    /// A change the folder watch reports while a full scan runs is not lost:
    /// once the scan lands, the next refresh is due within the watched gap,
    /// not at the backstop interval.
    #[test]
    fn a_change_reported_during_a_full_scan_is_refreshed_soon_after_it() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        app.model.kits[0].scanning_entries = true;
        app.refresh_entry_index_soon(0, &ctx);
        app.model.kits[0].scanning_entries = false;
        // What a landing scan does to the schedule.
        app.schedule_next_entry_index_refresh(0, &ctx);
        assert!(
            app.model.kits[0].index_jobs.next_refresh_at <= WATCHED_REFRESH_GAP.as_secs_f64(),
            "next refresh at {}",
            app.model.kits[0].index_jobs.next_refresh_at
        );
    }

    /// A kit whose completed scan found no tags is still refreshed, and a
    /// tag created in it joins its complete entry list.
    #[test]
    fn an_empty_fully_scanned_kit_is_still_refreshed_and_gains_new_tags() {
        let kit = crate::app::loose_fixture::LooseKit::new("empty-kit-refresh", "halo3_mcc");
        kit.write_mcc(r"objects\later", "weapon", |_| {});
        let later = kit.entries().into_iter().next().expect("the written tag");
        let mut source = kit.source();
        source.all_entries.clear();
        source.entries.clear();
        source.tree = TagTree::default();
        source.group_tree = TagTree::default();
        source.complete_scan = true;
        let mut app = Baboon::for_test();
        app.install_loaded_source(source);
        let ctx = egui::Context::default();
        app.model.kits[0].index_jobs.next_refresh_at = 0.0;
        app.maybe_refresh_entry_index(&ctx);
        assert!(app.model.kits[0].index_jobs.refreshing, "the empty kit refreshes");

        let source = app.model.kits[0].source.as_mut().unwrap();
        source.upsert_entry(later.clone(), &[]);
        assert!(source.all_entries.iter().any(|entry| entry.key == later.key));
    }

    /// A loose folder of no known game, once scanned whole, is refreshed
    /// like any other, so what its folder watch reports is picked up.
    #[test]
    fn a_fully_scanned_folder_of_no_known_game_is_refreshed() {
        let kit = crate::app::loose_fixture::LooseKit::new("unknown-game-refresh", "halo3_mcc");
        let mut source = kit.source();
        source.game = None;
        source.complete_scan = true;
        let mut app = Baboon::for_test();
        app.install_loaded_source(source);
        let ctx = egui::Context::default();
        app.model.kits[0].index_jobs.next_refresh_at = 0.0;
        app.maybe_refresh_entry_index(&ctx);
        assert!(app.model.kits[0].index_jobs.refreshing, "the folder refreshes");
    }

    /// A failed scan in one kit leaves the Indexing window up while another
    /// kit is still scanning; once none is, it closes.
    #[test]
    fn one_kits_failed_scan_leaves_the_indexing_window_to_another_still_scanning() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        let failed = KitStamp { kit: app.model.kits[0].id, generation: app.model.kits[0].generation };
        app.model.kits[0].scanning_entries = true;
        let other = app.add_kit();
        let other_index = app.model.kit_index(other).unwrap();
        app.model.kits[other_index].scanning_entries = true;
        app.dialogs.open(IndexingNotice);
        app.handle_all_entries_scanned(failed, Err("unreadable".to_owned()), &ctx);
        assert!(app.dialogs.get::<IndexingNotice>().is_some(), "the other kit is still scanning");

        app.model.kits[other_index].scanning_entries = false;
        app.close_indexing_notice_when_idle();
        assert!(app.dialogs.get::<IndexingNotice>().is_none());
    }

    /// A full scan wanted while a folder refactor runs -- one asked for, or
    /// one that finishes -- installs nothing and moves no generation under
    /// the refactor; it runs once the refactor ends.
    #[test]
    fn a_full_scan_waits_for_a_running_folder_refactor() {
        use crate::app::loose_fixture::{LooseKit, pump_until};
        let kit = LooseKit::new("scan-waits-for-refactor", "halo2_mcc");
        kit.write_mcc(r"ui\a", "bitmap", |_| {});
        let mut source = kit.source();
        source.complete_scan = false;
        source.all_entries.clear();
        let mut app = Baboon::for_test();
        app.install_loaded_source(source);
        let ctx = egui::Context::default();
        app.model.kits[0].scanning_entries = false;
        app.tag_ops.folder_refactor = Some(crate::app::shell::FolderRefactorUiState {
            kind: crate::app::shell::LockKind::Folder,
            label: "Moving".to_owned(),
            phase: "Moving files".to_owned(),
            progress: None,
        });
        let generation = app.model.kits[0].generation;
        app.begin_scan_all_entries_in(0, &ctx, "Indexing tags...");
        assert!(!app.model.kits[0].scanning_entries, "no scan starts under a refactor");
        assert_eq!(app.model.kits[0].generation, generation, "the refactor's stamp still holds");
        assert!(app.model.kits[0].index_jobs.scan_after_refactor);

        // One already running when the refactor started finishes under it.
        app.model.kits[0].index_jobs.scan_after_refactor = false;
        app.model.kits[0].scanning_entries = true;
        let stamp = KitStamp { kit: app.model.kits[0].id, generation };
        app.handle_all_entries_scanned(stamp, Ok(Vec::new()), &ctx);
        assert!(!app.model.kits[0].scanning_entries);
        assert_eq!(app.model.kits[0].generation, generation, "nothing was installed");
        assert!(!app.model.kits[0].source.as_ref().unwrap().complete_scan);
        assert!(app.model.kits[0].index_jobs.scan_after_refactor);

        app.tag_ops.folder_refactor = None;
        app.maybe_refresh_entry_index(&ctx);
        assert!(!app.model.kits[0].index_jobs.scan_after_refactor);
        pump_until(&mut app, "the scan after the refactor", |app| {
            app.model.kits[0].source.as_ref().is_some_and(|source| source.complete_scan)
        });
    }

    #[test]
    fn extract_load_folder_builds_the_complete_catalogue_without_opening_tabs() {
        use crate::app::loose_fixture::{LooseKit, pump_until};
        let kit = LooseKit::new("extract-load-catalogue", "halo2_mcc");
        kit.write_mcc(r"ui\a", "bitmap", |_| {});
        kit.write_mcc(r"ui\nested\b", "bitmap", |_| {});
        let mut source = kit.source();
        source.complete_scan = false;
        source.all_entries.clear();
        source.entries.clear();
        source.tree = TagTree::default();
        source.group_tree = TagTree::default();
        let mut app = Baboon::for_test();
        app.install_loaded_source(source);
        app.begin_load_extraction_catalog(&egui::Context::default());
        pump_until(&mut app, "complete extraction catalogue", |app| {
            app.model.kits[0]
                .source
                .as_ref()
                .is_some_and(|source| source.complete_scan)
        });
        let source = app.model.kits[0].source.as_ref().unwrap();
        assert_eq!(source.full_entry_set().len(), 2);
        assert!(app.model.kits[0].parsed_tags.is_empty());
    }

    /// A refresh that saw a definition or option change, appear or go asks
    /// the shader grid to re-read them; one that saw only other tags does not.
    #[test]
    fn a_refresh_notices_render_method_changes() {
        let entry = |group: &[u8; 4], key: &str| TagEntry {
            key: key.to_owned(),
            display_path: key.to_owned(),
            group_tag: u32::from_be_bytes(*group),
            group_name: None,
            location: TagEntryLocation::LooseFile(PathBuf::from(key)),
        };
        let refresh = |touched: Vec<TagEntry>, removed: Vec<&str>| EntryIndexRefresh {
            removed_keys: removed.into_iter().map(str::to_owned).collect(),
            ..EntryIndexRefresh::all_touched(touched)
        };
        assert!(!refresh_touches_render_methods(&refresh(
            vec![entry(b"hlmt", "file:a.model")],
            vec!["file:b.weapon"],
        )));
        assert!(refresh_touches_render_methods(&refresh(
            vec![entry(b"rmdf", "file:shaders/shader.render_method_definition")],
            Vec::new(),
        )));
        assert!(refresh_touches_render_methods(&refresh(
            Vec::new(),
            vec!["file:shaders/bump.render_method_option"],
        )));
    }

    #[test]
    fn campaign_evolved_projects_open_on_tags() {
        assert_eq!(campaign_evolved_surface_on_load(), KitSurface::Tags);
    }

    /// A notice a source reports reaches the status line once, and a frame
    /// with none leaves the status line alone.
    #[test]
    fn a_source_notice_reaches_the_status_line_once() {
        let mut app = loose_kit_at(Path::new("/notices/tags"));
        app.model.info("loaded");
        app.show_source_notices();
        assert_eq!(app.model.status.text(), "loaded", "no notice, no change");

        let notices = app.model.kits[0].source.as_ref().unwrap().notices.clone();
        notices.push("first");
        notices.push("second");
        app.show_source_notices();
        assert_eq!(app.model.status.text(), "second (and 1 more)");
        assert!(app.model.status.kind() == crate::app::status::StatusKind::Warning);

        app.model.info("later");
        app.show_source_notices();
        assert_eq!(app.model.status.text(), "later", "a notice shows once");
    }

    fn loose_kit_at(tags: &Path) -> Baboon {
        loose_kit_with(tags, "halo3_mcc", None)
    }

    fn loose_kit_with(tags: &Path, game: &str, chosen: Option<KitLayout>) -> Baboon {
        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "test".to_owned(),
            game: GameId::from_id(game),
            complete_scan: false,
            chosen_kit_layout: chosen,
            ..LoadedSourceData::for_test(TagSource::LooseFolder {
                root: tags.to_path_buf(),
                game: GameId::from_id(game),
                definitions_root: PathBuf::new(),
            }, Vec::new())
        });
        app.apply_loaded_source_identity(app.model.active, GameId::from_id(game));
        app
    }

    /// A kit whose profile chose its folders uses exactly those: its data
    /// folder is the chosen one, not the root's `data`, and its Halo CE tools
    /// are told where both are.
    #[test]
    fn a_kit_with_chosen_folders_uses_them_everywhere() {
        let ek = PathBuf::from("/ek/HCEEK");
        let chosen = KitLayout {
            root: ek.clone(),
            tags: ek.join("tags_moda"),
            data: ek.join("data_moda"),
        };
        let app = loose_kit_with(&chosen.tags, "haloce_mcc", Some(chosen.clone()));
        assert_eq!(app.model.kit_layout_for(0), Some(chosen.clone()));
        assert_eq!(app.model.loaded_data_root(), Some(ek.join("data_moda")));
        assert_eq!(app.views[app.model.kits[0].id].terminal.work_dir, Some(ek.clone()));
        assert_eq!(
            app.model.active_kit_tool_folder_options(),
            vec![
                ("-tags_dir", ek.join("tags_moda")),
                ("-data_dir", ek.join("data_moda")),
            ]
        );
        // The same folders opened as a Halo 3 kit get no options: its tools
        // can't take them.
        let halo3 = loose_kit_with(&chosen.tags.clone(), "halo3_mcc", Some(chosen));
        assert!(halo3.model.active_kit_tool_folder_options().is_empty());
    }

    /// Opening a profile's chosen tags folder as a folder opens the profile,
    /// so its data folder and tool options come with it.
    #[test]
    fn a_chosen_tags_folder_belongs_to_its_profile() {
        let outer = crate::core::test_kits::unique_temp_dir("chosen-tags-profile");
        let root = outer.join("H2EK");
        for folder in ["tags", "data", "tags_moda", "data_moda"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let mut app = Baboon::for_test();
        let profile = |id: &str, tags: Option<&str>| CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: false,
            git_tracked: false,
            id: id.to_owned(),
            name: id.to_owned(),
            game: GameId::Halo2,
            root: root.clone(),
            icon: None,
            tags_folder: tags.map(PathBuf::from),
            data_folder: tags.map(|_| PathBuf::from("data_moda")),
        };
        app.model.prefs.custom_editing_kit_profiles =
            vec![profile("stock", None), profile("moda", Some("tags_moda"))];
        app.refresh_editing_kit_validation();
        let moda = app.profile_using_chosen_tags_folder(&root.join("tags_moda"));
        let stock = app.profile_using_chosen_tags_folder(&root.join("tags"));
        let _ = std::fs::remove_dir_all(&outer);
        assert_eq!(moda.map(|profile| profile.id).as_deref(), Some("moda"));
        // The stock kit opens as a folder, as it always has.
        assert_eq!(stock, None);
    }

    /// Every way the app asks where a loaded kit's root and data folder are
    /// answers from the one layout, so they cannot drift apart again.
    #[test]
    fn a_loaded_kits_folders_all_come_from_its_layout() {
        let ek = PathBuf::from("/ek/H3EK");
        let app = loose_kit_at(&ek.join("tags"));
        assert_eq!(app.model.editing_kit_root(), Some(ek.clone()));
        assert_eq!(app.model.loaded_data_root(), Some(ek.join("data")));
        assert_eq!(app.views[app.model.kits[0].id].terminal.work_dir, Some(ek.clone()));
        assert_eq!(app.model.kit_tool_path("sapien.exe"), Some(ek.join("sapien.exe")));
    }

    /// A loose folder with another name used to be its own kit root for tool
    /// launches and Open Data Folder, while the terminal and sound extraction
    /// used its parent. Now all of them use the parent.
    #[test]
    fn a_folder_not_named_tags_has_its_parent_for_a_root_everywhere() {
        let app = loose_kit_at(Path::new("/ek/H3EK/tags_moda"));
        let ek = PathBuf::from("/ek/H3EK");
        assert_eq!(app.model.editing_kit_root(), Some(ek.clone()));
        assert_eq!(app.model.loaded_data_root(), Some(ek.join("data")));
        assert_eq!(app.views[app.model.kits[0].id].terminal.work_dir, Some(ek));
    }

    /// The read-only check now starts from the tags folder, which is under the
    /// kit root, so a read-only profile still covers the kit it names.
    #[test]
    fn a_read_only_profile_still_covers_its_kit() {
        let mut app = loose_kit_at(Path::new("/ek/H3EK/tags"));
        app.model.prefs.custom_editing_kit_profiles = vec![CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: true,
            git_tracked: false,
            id: "00000000-0000-4000-8000-000000000001".to_owned(),
            name: "H3EK".to_owned(),
            game: GameId::Halo3,
            root: PathBuf::from("/ek/H3EK"),
            icon: None,
            tags_folder: None,
            data_folder: None,
        }];
        assert!(app.model.editing_kit_is_read_only(0));
        app.model.prefs.custom_editing_kit_profiles[0].root = PathBuf::from("/ek/other");
        assert!(!app.model.editing_kit_is_read_only(0));
    }

    /// A container opened with Open container is remembered by its `.utoc`,
    /// and reopening it from the recents used to hand it to the monolithic
    /// loader, which refused it every time.
    #[test]
    fn a_recent_utoc_reopens_as_an_iostore_container() {
        let dir = crate::core::test_kits::unique_temp_dir("baboon-recent-utoc");
        let utoc = dir.join("pakchunk0-Windows.utoc");
        std::fs::write(&utoc, b"").unwrap();
        let mut app = Baboon::for_test();
        app.load_recent_folder(utoc, egui::Context::default());
        let status = app.model.status.clone();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(status.text().starts_with("Mounting "), "{status}");
    }

    /// The per-frame import check used to refuse on every frame a read-only
    /// kit had focus, import or not, so its message replaced every other
    /// status. It refuses only an import that was asked for.
    #[test]
    fn a_read_only_kit_leaves_the_status_alone_until_an_import_is_asked_for() {
        let mut app = loose_kit_at(Path::new("/ek/H3EK/tags"));
        app.model.prefs.custom_editing_kit_profiles = vec![CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: true,
            git_tracked: false,
            id: "00000000-0000-4000-8000-000000000001".to_owned(),
            name: "H3EK".to_owned(),
            game: GameId::Halo3,
            root: PathBuf::from("/ek/H3EK"),
            icon: None,
            tags_folder: None,
            data_folder: None,
        }];
        let ctx = egui::Context::default();
        app.model.info("Saved");
        app.process_pending_tool_import(&ctx);
        app.process_pending_tool_import(&ctx);
        assert_eq!(app.model.status, "Saved");

        app.kit_tools.pending_tool_import = Some(crate::app::editor::state::ToolImportRequest {
            verb: "render",
            source_dir: "objects\\a".to_owned(),
        });
        app.process_pending_tool_import(&ctx);
        assert!(app.model.status.text().contains("read-only"));
        assert!(app.kit_tools.pending_tool_import.is_none());
    }

    /// A finished scan replaces the lists folder panes index into, so it has
    /// to move the generation the panes rebuild on.
    #[test]
    fn a_finished_scan_moves_the_kit_generation() {
        let root = crate::core::test_kits::unique_temp_path("scan-generation");
        std::fs::create_dir_all(&root).unwrap();
        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "test".to_owned(),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::LooseFolder {
                root: root.clone(),
                game: None,
                definitions_root: PathBuf::new(),
            }, Vec::new())
        });
        let before = app.model.kits[0].generation;
        let stamp = app.model.kit_stamp();
        // Not empty: an empty scan leaves the reference build thinking the
        // scan is unfinished, and it starts another scan, which bumps the
        // generation on its own and would hide a missing bump here.
        let scanned = vec![TagEntry {
            key: "file:objects/a.model".to_owned(),
            display_path: "objects/a.model".to_owned(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            group_name: None,
            location: TagEntryLocation::LooseFile(root.join("objects/a.model")),
        }];

        app.handle_all_entries_scanned(stamp, Ok(scanned), &egui::Context::default());
        assert!(!app.model.kits[0].scanning_entries, "no second scan was started");

        std::fs::remove_dir_all(&root).unwrap();
        assert_ne!(app.model.kits[0].generation, before);
    }

    /// A load finishing in a background kit does not steal focus, select its
    /// tab or dismiss Home.
    #[test]
    fn background_source_completion_preserves_the_focused_workspace_and_home() {
        let source = || LoadedSourceData {
            label: "Loading kit".to_owned(),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::SingleFile { path: PathBuf::from("second.model") }, Vec::new())
        };
        for success in [false, true] {
            for home in [false, true] {
                let mut app = Baboon::for_test();
                app.install_loaded_source(source());
                let first = app.model.active_kit_id();
                let second = KitId(first.0 + 1);
                let mut loading = Kit::empty(second, TagNameIndex::default());
                loading.requested_path = Some(PathBuf::from("second.model"));
                loading.loading_label = Some("Loading kit".to_owned());
                app.push_kit(loading);
                app.windows.active_mut().kit_tree = egui_tiles::Tree::new_tabs(egui::Id::unique("background_load_focus"), vec![first, second]);
                app.focus_kit(0);
                app.shell.home_open = home;
                let selected_tab = |app: &Baboon| match app.windows.active().kit_tree.tiles.get(app.windows.active().kit_tree.root().unwrap()) {
                    Some(egui_tiles::Tile::Container(egui_tiles::Container::Tabs(tabs))) => tabs.active,
                    _ => panic!("workspace tab group"),
                };
                let before = selected_tab(&app);
                let result = if success { Ok(source()) } else { Err("load failed".to_owned()) };
                app.handle_source_loaded(second, result, None, &egui::Context::default());
                assert_eq!(app.model.active_kit_id(), first, "completion cannot steal keyboard focus");
                assert_eq!(selected_tab(&app), before, "completion cannot select a workspace tab");
                assert_eq!(app.shell.home_open, home, "completion cannot dismiss Home");
                assert_eq!(app.model.kits[1].source.is_some(), success);
            }
        }
    }

    /// Loading a source into one kit leaves another kit's index work alone.
    /// The flags were app-wide, so any kit finishing a load cleared another
    /// kit's running reference build (and its progress bar), which let a
    /// second build start over it.
    #[test]
    fn loading_one_kit_leaves_another_kits_index_build_running() {
        let mut app = Baboon::for_test();
        app.model.kits[0].index_jobs.building_references = true;
        let second = KitId(app.model.kits[0].id.0 + 1);
        app.push_kit(Kit::empty(second, TagNameIndex::default()));

        app.handle_source_loaded(
            second,
            Ok(LoadedSourceData {
                label: "second".to_owned(),
                complete_scan: false,
                ..LoadedSourceData::for_test(TagSource::SingleFile {
                    path: PathBuf::from("second.model"),
                }, Vec::new())
            }),
            None,
            &egui::Context::default(),
        );

        assert!(app.model.kits[0].index_jobs.building_references);
    }

    /// An empty tags folder scans to nothing, and that is a finished scan.
    /// The reference build used to read the empty list as "not scanned yet"
    /// and start another scan, which landed empty and started another.
    #[test]
    fn an_empty_folder_is_scanned_once() {
        let root = crate::core::test_kits::unique_temp_path("empty-scan");
        std::fs::create_dir_all(&root).unwrap();
        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "test".to_owned(),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::LooseFolder {
                root: root.clone(),
                game: None,
                definitions_root: PathBuf::new(),
            }, Vec::new())
        });
        let stamp = app.model.kit_stamp();

        app.handle_all_entries_scanned(stamp, Ok(Vec::new()), &egui::Context::default());

        std::fs::remove_dir_all(&root).unwrap();
        assert!(!app.model.kits[0].scanning_entries, "no second scan was started");
        let index = app.model.kits[0]
            .source
            .as_ref()
            .unwrap()
            .reverse_dependencies
            .as_ref();
        assert!(
            index.is_some(),
            "an empty folder has an empty reference graph"
        );
    }

    /// The scan that lands for one game builds that game's reference index,
    /// even with another game focused. The build used to read the focus: the
    /// scanned game's index was cleared and never rebuilt, and the focused one
    /// started a scan nobody asked for.
    #[test]
    fn a_scan_builds_its_own_kits_reference_index_not_the_focused_ones() {
        let root = crate::core::test_kits::unique_temp_path("scan-kit");
        std::fs::create_dir_all(&root).unwrap();
        let loose = |root: &Path| LoadedSourceData {
            label: "test".to_owned(),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::LooseFolder {
                root: root.to_path_buf(),
                game: None,
                definitions_root: PathBuf::new(),
            }, Vec::new())
        };
        let mut app = Baboon::for_test();
        app.install_loaded_source(loose(&root));
        let scanned = app.model.kit_stamp();
        app.add_kit();
        app.install_loaded_source(loose(&root));
        assert_eq!(app.model.active, 1, "the other game has focus when the scan lands");

        app.handle_all_entries_scanned(scanned, Ok(Vec::new()), &egui::Context::default());

        std::fs::remove_dir_all(&root).unwrap();
        let index = |app: &Baboon, kit: usize| {
            app.model.kits[kit].source.as_ref().unwrap().reverse_dependencies.is_some()
        };
        assert!(index(&app, 0), "the scanned game has its reference index");
        assert!(!index(&app, 1), "the focused game's is untouched");
        assert!(!app.model.kits[1].scanning_entries, "and it was not sent scanning");
    }

    fn sound(path: &str) -> TagEntry {
        TagEntry {
            key: path.to_owned(),
            display_path: format!("{path}.sound"),
            group_tag: u32::from_be_bytes(*b"snd!"),
            group_name: Some("sound".into()),
            location: TagEntryLocation::LooseFile(
                PathBuf::from("C:/kit/tags").join(tag_path::to_relative(&format!("{path}.sound"))),
            ),
        }
    }

    #[test]
    fn loading_an_extraction_scope_materializes_its_nested_tags() {
        let entries = vec![sound(r"sound\a"), sound(r"sound\sub\b")];
        let mut tree = TagTree {
            children: vec![TagTreeNode {
                label: "sound".to_owned(),
                rel_path: PathBuf::from("sound"),
                children_loaded: true,
                entries_loaded: true,
                ..Default::default()
            }],
            entries: Vec::new(),
        };

        replace_loaded_tree_scope(&mut tree, Path::new(""), Path::new("sound"), &entries);

        let sound_node = &tree.children[0];
        assert!(sound_node.children_loaded && sound_node.entries_loaded);
        assert_eq!(
            crate::app::browser::collect_sound_keys(sound_node, &entries),
            vec![r"sound\a".to_owned(), r"sound\sub\b".to_owned()]
        );
    }

    // Lazily listed tags have to be keyed exactly as the full scan keys them:
    // an index refresh drops the lazy entries, and a tab whose key the full
    // index spells differently is orphaned with "no longer in the source".
    // A folder path restored from a session holds '/', so on Windows, where
    // both separators work, a path joined as it was came out mixed.

    /// A loose kit holding one shader directly in `objects/characters/brute`
    /// and one beneath it in `shaders`, installed with nothing scanned yet.
    fn lazy_shader_kit(forward_slash_root: bool) -> (Baboon, crate::core::test_kits::TempDirGuard, TagFile) {
        let mut root = crate::core::test_kits::unique_temp_path("tag-key-refresh");
        if forward_slash_root {
            root = PathBuf::from(root.to_string_lossy().replace('\\', "/"));
        }
        let cleanup = crate::core::test_kits::TempDirGuard::adopt(root.clone());
        let brute = root.join("objects").join("characters").join("brute");
        let tag = TagFile::new(crate::app::test_definition_path("halo2_mcc/shader.json")).unwrap();
        for folder in [brute.clone(), brute.join("shaders")] {
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("brute.shader"), tag.write_to_bytes().unwrap()).unwrap();
        }
        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "test".to_owned(),
            tree: crate::core::source::build_folder_directory_tree(&root).unwrap(),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::LooseFolder {
                root: root.clone(),
                game: None,
                definitions_root: PathBuf::new(),
            }, Vec::new())
        });
        (app, cleanup, tag)
    }

    #[test]
    fn f5_refresh_keeps_the_loaded_view_and_selection_and_relists_empty_folders() {
        let (mut app, cleanup, tag) = lazy_shader_kit(false);
        let root = cleanup.to_path_buf();
        let ctx = egui::Context::default();
        let kit_id = app.model.kits[0].id;
        {
            let source = app.model.kits[0].source.as_mut().unwrap();
            for path in ["objects", "objects/characters", "objects/characters/brute"] {
                let node = find_tree_node_mut(&mut source.tree.children, &extraction_scope_key(Path::new(path))).unwrap();
                crate::core::source::load_folder_node_entries(&root, node, &mut source.entries, &source.names).unwrap();
            }
        }
        let selected = app.model.kits[0].source.as_ref().unwrap().entries[0].key.clone();
        app.views[kit_id].browser.home_view_mut().selected_tag = Some(selected.clone());
        // F5 during an existing index job joins that job instead of clearing
        // the browser or starting a second worker.
        app.model.kits[0].index_jobs.refreshing = true;
        let stamp = app.model.kit_stamp();
        let before = app.model.kits[0].source.as_ref().unwrap().entries.len();
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::F5, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE,
            }], ..Default::default()
        }, |_| app.handle_browser_selection_input(&ctx));
        assert_eq!(app.model.kits[0].source.as_ref().unwrap().entries.len(), before);
        assert_eq!(app.views[kit_id].browser.home_view().selected_tag.as_deref(), Some(selected.as_str()));
        assert!(app.model.kits[0].index_jobs.refresh_browser);
        std::fs::create_dir_all(root.join("empty_new_folder")).unwrap();
        let scan = || crate::core::source::scan_folder_subtree_entries(&root, Path::new(""), &TagNameIndex::default()).unwrap();
        let refresh = EntryIndexRefresh::of;
        let source_session = app.model.kits[0].source_session;
        let result = Ok(PreparedEntryIndexRefresh::new(refresh(scan(), false)));
        app.handle_entry_index_refreshed(stamp, source_session, result, &ctx);
        let source = app.model.kits[0].source.as_mut().unwrap();
        assert!(source.tree.children.iter().any(|node| node.label == "empty_new_folder"));
        let node = find_tree_node_mut(&mut source.tree.children, &extraction_scope_key(Path::new("objects/characters/brute"))).unwrap();
        assert!(node.entries_loaded && node.children_loaded);
        assert_eq!(app.views[kit_id].browser.home_view().selected_tag.as_deref(), Some(selected.as_str()));
        std::fs::write(root.join("objects/characters/brute/external.shader"), tag.write_to_bytes().unwrap()).unwrap();
        std::fs::write(root.join("external_root.shader"), tag.write_to_bytes().unwrap()).unwrap();
        app.apply_entry_index_refresh(0, refresh(scan(), true), &ctx.clone());
        assert!(app.model.kits[0].source.as_ref().unwrap().entries.iter().any(|entry| entry.display_path.ends_with("external.shader")));
        let source = app.model.kits[0].source.as_ref().unwrap();
        assert!(source.tree.entries.iter().any(|&index| source.entries[index].display_path == "external_root.shader"));
        let removed_path = app.model.kits[0].source.as_ref().unwrap().all_entries.iter().find(|entry| entry.key == selected).unwrap().location.clone();
        let TagEntryLocation::LooseFile(path) = removed_path else { panic!("expected loose file") };
        std::fs::remove_file(path).unwrap();
        app.apply_entry_index_refresh(0, refresh(scan(), true), &ctx.clone());
        assert!(app.views[kit_id].browser.home_view().selected_tag.is_none());
    }

    /// A refresh that finds files gone rebuilds the favourites it lists, so
    /// one deleted outside Baboon does not stay in Favorites.
    #[test]
    fn an_index_refresh_that_removes_tags_refreshes_the_favourites() {
        let (mut app, cleanup, _tag) = lazy_shader_kit(false);
        let root = cleanup.to_path_buf();
        let ctx = egui::Context::default();
        let gone = TagEntry {
            key: crate::core::tag_key::file_entry_key(&root.join("gone.shader")),
            display_path: "gone.shader".to_owned(),
            group_tag: u32::from_be_bytes(*b"rmsh"),
            group_name: Some("shader".into()),
            location: TagEntryLocation::LooseFile(root.join("gone.shader")),
        };
        app.model.kits[0].active_favorite_entries = vec![gone];
        let scan = crate::core::source::scan_folder_subtree_entries(&root, Path::new(""), &TagNameIndex::default()).unwrap();
        app.apply_entry_index_refresh(0, EntryIndexRefresh { removed: 1, ..EntryIndexRefresh::changed(scan) }, &ctx);
        assert!(app.model.kits[0].active_favorite_entries.is_empty());
    }

    #[test]
    fn repeated_index_refreshes_preserve_loaded_sidebar_and_folder_pane_trees() {
        let (mut app, cleanup, tag) = lazy_shader_kit(false);
        let root = cleanup.to_path_buf();
        let ctx = egui::Context::default();
        let scan = || crate::core::source::scan_folder_subtree_entries(&root, Path::new(""), &TagNameIndex::default()).unwrap();
        let refresh = EntryIndexRefresh::of;
        let stamp = app.model.kit_stamp();
        let source_session = app.model.kits[0].source_session;
        let result = Ok(PreparedEntryIndexRefresh::new(refresh(scan(), true)));
        // The user loads folders and opens a pane while the prepared result
        // is in flight. Publication must use those live trees.
        {
            let source = app.model.kits[0].source.as_mut().unwrap();
            for path in ["objects", "objects/characters", "objects/characters/brute", "objects/characters/brute/shaders"] {
                let node = find_tree_node_mut(&mut source.tree.children, &extraction_scope_key(Path::new(path))).unwrap();
                crate::core::source::load_folder_node_entries(&root, node, &mut source.entries, &source.names).unwrap();
            }
        }
        app.handle_browser_action(crate::app::browser::BrowserAction::OpenFolderBrowser {
            rel_path: PathBuf::from("objects/characters/brute"), label: "brute".to_owned(), open_in_new_tab: false
        }, ctx.clone());
        let kit_id = app.model.kits[0].id;
        let pane_key = app.views[kit_id].browser.folder_browsers.keys().next().unwrap().clone();
        app.refresh_folder_browser_pane(0, &pane_key, &ctx);
        {
            let source = app.model.kits[0].source.as_mut().unwrap();
            let pane = app.views[kit_id].browser.folder_browsers.get_mut(&pane_key).unwrap();
            crate::core::source::load_folder_node_entries(&root, &mut pane.tree.children[0], &mut source.entries, &source.names).unwrap();
        }
        app.apply_worker_message(WorkerMessage::EntryIndexRefreshed { stamp, source_session, result }, &ctx);
        assert!(app.views[kit_id].browser.folder_browsers[&pane_key].tree.children[0].entries_loaded);
        let generation = app.model.kits[0].generation;
        let snapshot = app.model.kits[0].source.as_ref().unwrap().all_entries.as_ptr();
        for _ in 0..3 {
            app.apply_entry_index_refresh(0, refresh(scan(), false), &ctx.clone());
            assert_eq!(app.model.kits[0].generation, generation);
            assert_eq!(app.model.kits[0].source.as_ref().unwrap().all_entries.as_ptr(), snapshot);
        }
        std::fs::write(root.join("objects/characters/brute/another.shader"), tag.write_to_bytes().unwrap()).unwrap();
        app.apply_entry_index_refresh(0, refresh(scan(), true), &ctx.clone());
        let source = app.model.kits[0].source.as_mut().unwrap();
        assert_eq!(source.entries.len(), 3, "loaded entries stay materialized without pane duplicates");
        let node = find_tree_node_mut(&mut source.tree.children, &extraction_scope_key(Path::new("objects/characters/brute/shaders"))).unwrap();
        assert!(node.entries_loaded && node.children_loaded);
        assert_eq!(node.entries.len(), 1);
        let pane = &app.views[kit_id].browser.folder_browsers[&pane_key];
        assert_eq!(pane.cached_generation, app.model.kits[0].generation);
        assert_eq!(pane.tree.entries.len(), 2, "new tags appear in the loaded folder");
        assert!(pane.tree.children[0].entries_loaded);
        assert_eq!(pane.tree.children[0].entries.len(), 1);
    }

    #[test]
    fn a_prepared_index_refresh_cannot_land_on_a_replaced_source() {
        let (mut app, cleanup, _) = lazy_shader_kit(false);
        let entries = crate::core::source::scan_folder_subtree_entries(
            cleanup.path(),
            Path::new(""),
            &TagNameIndex::default(),
        ).unwrap();
        assert!(!entries.is_empty());
        let stamp = app.model.kit_stamp();
        let source_session = app.model.kits[0].source_session;
        let result = Ok(PreparedEntryIndexRefresh::new(EntryIndexRefresh::changed(entries)));

        let replacement = crate::app::loose_fixture::LooseKit::new("replacement-index", "halo3_mcc");
        replacement.install(&mut app);
        app.model.kits[0].index_jobs.refreshing = true;
        let new_stamp = app.model.kit_stamp();
        app.apply_worker_message(
            WorkerMessage::EntryIndexRefreshed { stamp, source_session, result },
            &egui::Context::default(),
        );

        let kit = &app.model.kits[0];
        assert_eq!(app.model.kit_stamp(), new_stamp);
        assert!(kit.index_jobs.refreshing, "the replacement's refresh is still in flight");
        assert!(!kit.index_jobs.refresh_browser, "the old source cannot request a retry");
        assert!(kit.source.as_ref().unwrap().all_entries.is_empty());
    }

    /// A background replacement must not briefly reduce the scrollable height.
    #[test]
    fn refreshing_a_scrolled_browser_does_not_clamp_it_back_to_the_top() {
        let (mut app, cleanup, tag) = lazy_shader_kit(false);
        let root = cleanup.to_path_buf();
        let bytes = tag.write_to_bytes().unwrap();
        for index in 0..80 {
            std::fs::write(root.join(format!("objects/characters/brute/tag_{index:03}.shader")), &bytes).unwrap();
        }
        {
            let source = app.model.kits[0].source.as_mut().unwrap();
            for path in ["objects", "objects/characters", "objects/characters/brute"] {
                let node = find_tree_node_mut(&mut source.tree.children, &extraction_scope_key(Path::new(path))).unwrap();
                crate::core::source::load_folder_node_entries(&root, node, &mut source.entries, &source.names).unwrap();
            }
        }
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let draw = |app: &Baboon, offset: Option<f32>| {
            let mut scroll = 0.0;
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(400.0, 240.0))),
                ..Default::default()
            }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let source = app.model.kits[0].source.as_ref().unwrap();
                    let mut area = ScrollArea::vertical().id_salt("refresh_scroll_test").auto_shrink([false, false]);
                    if let Some(offset) = offset { area = area.vertical_scroll_offset(offset); }
                    let shown = area.show(ui, |ui| {
                        crate::app::browser::draw_tree(ui, &source.tree, crate::app::browser::TreeDrawCx { entries: &source.entries, selected: None, show_prefixes: false, double_click_to_open: false, sort: crate::app::browser::BrowserSort::Natural, folders_before_tags: false, favorite_keys: None, game: None, is_container: false, groups_mode: false }, crate::app::browser::FolderOpening::AllOpen, None);
                    });
                    scroll = shown.state.clamped_offset().y;
                });
            });
            scroll
        };
        draw(&app, Some(500.0));
        let before = draw(&app, Some(500.0));
        assert!(before > 400.0, "the test browser must actually be scrolled");
        let entries = crate::core::source::scan_folder_subtree_entries(&root, Path::new(""), &TagNameIndex::default()).unwrap();
        app.apply_entry_index_refresh(0, EntryIndexRefresh::changed(entries), &ctx.clone());
        let after = draw(&app, None);
        assert!((before - after).abs() <= 1.0, "refresh moved the browser from {before} to {after}");
    }

    /// The key the full scan gives the tag at `rel`.
    fn full_scan_key(root: &Path, rel: &str) -> String {
        crate::core::source::scan_folder_subtree_entries(root, Path::new(""), &TagNameIndex::default())
            .unwrap()
            .into_iter()
            .find(|entry| entry.display_path == tag_path::from_input(rel))
            .unwrap_or_else(|| panic!("the full scan has no {rel}"))
            .key
    }

    /// Open `key` with an unsaved edit, refresh the index twice, and check the
    /// tab and its edit are still there.
    fn assert_open_tag_survives_refresh(app: &mut Baboon, root: &Path, key: &str, tag: TagFile) {
        let bytes = tag.write_to_bytes().unwrap();
        let document = TagDocument::modified(tag);
        let stamp = document.content_stamp();
        app.model.kits[0].parsed_tags.insert(key.to_owned(), document);
        let ctx = egui::Context::default();
        app.select_entry(key.to_owned(), &ctx);
        for _ in 0..2 {
            let entries = crate::core::source::scan_folder_subtree_entries(
                root,
                Path::new(""),
                &TagNameIndex::default(),
            )
            .unwrap();
            app.apply_entry_index_refresh(
                0,
                EntryIndexRefresh::changed(entries),
                &ctx.clone(),
            );
            let source = app.model.kits[0].source.as_ref().unwrap();
            assert!(source.entries.iter().all(|entry|
                source.all_entries.iter().any(|indexed| indexed.key == entry.key)),
                "materialized browser entries must still belong to the refreshed index");
            assert!(
                app.model.entry_for_key_in(0, key).is_some(),
                "the full index still resolves the open tab"
            );
            assert!(app.model.kits[0].open_tabs.iter().any(|tab| tab == key));
            let document = &app.model.kits[0].parsed_tags[key];
            assert_eq!(document.content_stamp(), stamp, "refresh must not reload unsaved edits");
            assert!(document.dirty.is_set());
            assert_eq!(document.tag().write_to_bytes().unwrap(), bytes);
        }
    }

    /// A folder renamed outside Baboon only in letter case, while a tag in it
    /// is open with an unsaved edit: the refresh moves the tab and its edit
    /// onto the key the scan now gives the file, rather than leaving it under
    /// a key the source no longer has ("This tag is no longer in the source"
    /// on Windows, a false missing banner on macOS). Only where the file
    /// system ignores case: on one that does not, the old path names no file
    /// after the rename, and the tag is honestly missing.
    #[test]
    fn a_letter_case_rename_outside_baboon_carries_the_open_tag_to_its_new_key() {
        let (mut app, cleanup, tag) = lazy_shader_kit(false);
        let root = cleanup.to_path_buf();
        let old_key = full_scan_key(&root, r"objects\characters\brute\brute.shader");
        let bytes = tag.write_to_bytes().unwrap();
        let ctx = egui::Context::default();
        app.model.kits[0].parsed_tags.insert(old_key.clone(), TagDocument::modified(tag));
        app.select_entry(old_key.clone(), &ctx.clone());

        std::fs::rename(root.join("objects").join("characters"), root.join("objects").join("Characters")).unwrap();
        if !crate::core::tag_key::file_key_path(&old_key).unwrap().is_file() {
            return;
        }
        let new_key = full_scan_key(&root, r"objects\Characters\brute\brute.shader");
        assert_ne!(old_key, new_key, "the scan spells the renamed folder");
        let entries = crate::core::source::scan_folder_subtree_entries(&root, Path::new(""), &TagNameIndex::default()).unwrap();
        app.apply_entry_index_refresh(
            0,
            EntryIndexRefresh::changed(entries),
            &ctx,
        );

        let kit = &app.model.kits[0];
        assert_eq!(kit.open_tabs, vec![new_key.clone()], "the tab follows the file");
        assert_eq!(kit.selected_key.as_deref(), Some(new_key.as_str()));
        assert!(kit.entry_for_key(&new_key).is_some(), "and finds its entry");
        assert!(kit.disk.missing_entry(&new_key).is_none(), "which is not missing");
        assert!(!kit.parsed_tags.contains_key(&old_key));
        let document = &kit.parsed_tags[&new_key];
        assert!(document.dirty.is_set(), "the unsaved edit came along");
        assert_eq!(document.tag().write_to_bytes().unwrap(), bytes);
    }

    /// Expanding a folder: its node path is held with '/', and its children
    /// are joined with the platform's separator.
    #[cfg(windows)]
    fn assert_expanded_tag_survives_refresh(forward_slash_root: bool) {
        let (mut app, cleanup, tag) = lazy_shader_kit(forward_slash_root);
        let root = cleanup.to_path_buf();
        let mut node = crate::core::source::TagTreeNode {
            rel_path: PathBuf::from("objects/characters/brute").join("shaders"),
            ..Default::default()
        };
        let source = app.model.kits[0].source.as_mut().unwrap();
        let names = source.names.clone();
        crate::core::source::load_folder_node_entries(&root, &mut node, &mut source.entries, &names)
            .unwrap();
        let key = source.entries[0].key.clone();
        assert_eq!(key, full_scan_key(&root, "objects/characters/brute/shaders/brute.shader"));
        assert_eq!(
            node.rel_path,
            PathBuf::from("objects").join("characters").join("brute").join("shaders")
        );
        assert_open_tag_survives_refresh(&mut app, &root, &key, tag);
    }

    // Only Windows accepts both separators; elsewhere the path has one
    // spelling and the mismatch cannot arise.
    #[cfg(windows)]
    #[test]
    fn an_expanded_folders_tag_keeps_its_tab_through_a_refresh() {
        assert_expanded_tag_survives_refresh(false);
    }

    #[cfg(windows)]
    #[test]
    fn a_forward_slash_root_keeps_its_spelling_through_a_refresh() {
        assert_expanded_tag_survives_refresh(true);
    }

    /// A folder tab restored from the last session: its path comes back with
    /// '/', and the tags directly in it are listed by
    /// `build_lazy_folder_tree_beneath` rather than by expanding a node. Run
    /// everywhere; only on Windows can the two spellings differ.
    #[test]
    fn a_restored_folder_tabs_own_tag_keeps_its_tab_through_a_refresh() {
        let (mut app, cleanup, tag) = lazy_shader_kit(false);
        let root = cleanup.to_path_buf();
        let source = app.model.kits[0].source.as_mut().unwrap();
        let names = source.names.clone();
        let tree = crate::core::source::build_lazy_folder_tree_beneath(
            &root,
            Path::new("objects/characters/brute"),
            &mut source.entries,
            &names,
        )
        .unwrap();
        assert_eq!(tree.entries.len(), 1, "the folder's own tag, not the nested one");
        let key = source.entries[tree.entries[0]].key.clone();
        assert_eq!(key, full_scan_key(&root, "objects/characters/brute/brute.shader"));
        assert!(
            tree.children
                .iter()
                .all(|child| child.rel_path == child.rel_path.components().collect::<PathBuf>()),
            "child folders are respelled too"
        );
        assert_open_tag_survives_refresh(&mut app, &root, &key, tag);
    }

    fn loose_source_with_counts(label: &str, entries: Vec<TagEntry>) -> LoadedSourceData {
        LoadedSourceData {
            label: label.to_owned(),
            game: Some(GameId::Halo3),
            all_entries: entries.into(),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::LooseFolder {
                root: PathBuf::from("C:/kit/tags"),
                game: Some(GameId::Halo3),
                definitions_root: PathBuf::from("C:/kit/definitions"),
            }, Vec::new())
        }
    }

    #[test]
    fn loose_folder_status_does_not_report_zero_loaded_tags_before_scan() {
        let source = loose_source_with_counts("H3EK/tags (halo3_mcc)", Vec::new());

        assert_eq!(
            loaded_source_status(&source),
            "Browsing tags from H3EK/tags (halo3_mcc)"
        );
    }

    #[test]
    fn loose_folder_status_uses_recursive_index_when_available() {
        let shader = parse_group_tag("rmsh").unwrap();
        let source = loose_source_with_counts(
            "H3EK/tags (halo3_mcc)",
            vec![
                entry("objects\\a.shader", shader),
                entry("objects\\b.shader", shader),
            ],
        );

        assert_eq!(
            loaded_source_status(&source),
            "Found 2 tag(s) in H3EK/tags (halo3_mcc)"
        );
    }

    /// A refresh patches the reference index with what changed. It used to
    /// drop it, so "References to" said the index was unavailable until a
    /// manual rebuild after any change the refresh noticed.
    #[test]
    fn a_refresh_patches_the_reference_index_instead_of_dropping_it() {
        let target = TagDependency {
            group_tag: u32::from_be_bytes(*b"bitm"),
            rel_path: "shared\\texture".to_owned(),
        };
        let mut index = TagDependencies::default();
        index.set_tag_dependencies("file:kept".to_owned(), vec![target.clone()]);
        index.set_tag_dependencies("file:gone".to_owned(), vec![target.clone()]);
        let root = std::env::temp_dir();
        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "test".to_owned(),
            reverse_dependencies: Some(std::sync::Arc::new(index)),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::SingleFile {
                path: root.join("x"),
            }, Vec::new())
        });

        app.apply_entry_index_refresh(
            0,
            EntryIndexRefresh {
                added: 1,
                removed: 1,
                removed_keys: vec!["file:gone".to_owned()],
                touched_dependencies: vec![("file:new".to_owned(), vec![target.clone()])],
                ..EntryIndexRefresh::changed(Vec::new())
            },
            &egui::Context::default(),
        );

        let index = app.model.kits[0]
            .source
            .as_ref()
            .and_then(|source| source.reverse_dependencies.as_ref())
            .expect("the reference index survives a refresh");
        let mut referrers = index
            .dependents_for(target.group_tag, &target.rel_path)
            .to_vec();
        referrers.sort();
        assert_eq!(referrers, ["file:kept", "file:new"]);
    }
}
