//! One loaded editing kit (tag source) and the state scoped to it.
//! It owns kit identity and per-source state; global preferences, dialogs, and process-level services belong on [`Baboon`].

use blam_tags::{ChangeCause, ChangedParts, TagChange, TagVersion};

use super::*;
use super::loading::retire_catalog;
use crate::app::browser::KitBrowser;
use crate::app::documents::changes::ChangeBatch;
use crate::app::mods::project::KitProject;
use crate::app::shell::session::RestorePlan;
use crate::core::source::{KitTagRow, KitValues};

/// Stable, never-reused identity for a loaded kit.
///
/// Allocated from a monotonic counter on [`Baboon`], never from a position in
/// `kits`. This is the load-bearing invariant of the multi-kit model: a stale
/// id left behind by a background job or a layout reference resolves to `None`
/// after its kit closes, where a positional index would silently retarget
/// whichever kit slid into that slot.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub(in crate::app) struct KitId(pub(in crate::app) u64);

/// Which kit a background job ran for, and against which revision of it.
///
/// Every kit-scoped [`WorkerMessage`] carries one. Validating it answers both
/// staleness questions at once — did the kit close while the job ran, and was
/// its source replaced underneath it — so no handler has to remember to check
/// them separately. A single global generation could not do this: reloading
/// one kit would have invalidated every other kit's in-flight work.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(in crate::app) struct KitStamp {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) generation: u64,
}

/// One editing kit: a tag source plus every piece of state scoped to it.
///
/// Baboon was historically single-source, with all of this living flat on
/// [`Baboon`] and keyed by a bare tag-key string. Holding it per kit is what
/// lets several kits be resident at once without their documents, caches, and
/// indices aliasing one another — which they genuinely would, since monolithic
/// (`cache:{group}:{name}`) and container (`ublock:{chunk}:{path}`) tag keys
/// are not unique across sources.
///
/// A kit with `source: None` is an empty workspace. [`Baboon::kits`] always
/// holds at least one kit, so an unloaded application is one empty kit rather
/// than an absent one; its empty maps then give every reader the right
/// behavior with no special-casing at the call site.
pub(in crate::app) struct Kit {
    pub(in crate::app) id: KitId,
    /// The loaded source and its source-relative browser/index state, or
    /// `None` for an empty workspace.
    pub(in crate::app) source: Option<LoadedSourceData>,
    /// This kit's tag-name index: the source's own names merged over the
    /// application defaults. Per-kit because group and field naming differs
    /// between games, and split view renders two kits in the same frame.
    pub(in crate::app) names: Arc<TagNameIndex>,

    // --- Open documents ---
    /// Parsed documents keyed by the stable [`TagEntry::key`] identity.
    pub(in crate::app) parsed_tags: HashMap<String, TagDocument>,
    /// Keys with an outstanding background load, preventing duplicate jobs.
    pub(in crate::app) loading_tags: HashSet<String>,
    /// Open tags whose files changed on disk: reads in flight because of it,
    /// and banners asking what to do about unsaved edits.
    pub(in crate::app) disk: DiskWatch,
    /// Invalidates reads started before a filesystem refactor.
    pub(in crate::app) tag_load_epoch: u64,
    /// Active document key. Selection may temporarily precede parsing while a
    /// matching key is present in `loading_tags`.
    pub(in crate::app) selected_key: Option<String>,
    /// The tab the user is on, folder panes included: what the browser
    /// highlights. `selected_key` is this when it is a tag, and `None` when
    /// it is a folder pane, which no tag action applies to.
    pub(in crate::app) current_pane: Option<String>,
    /// The open document keys in tab order: re-derived from the view's
    /// `tag_tree`, which owns the layout, by [`Baboon::sync_open_tabs`].
    pub(in crate::app) open_tabs: Vec<String>,
    /// Documents kept open without a tab, by key, with the keys of what holds
    /// them: the Model Preview tags whose Material Editor opened a shader.
    /// A held document is a document the user is working on, as a tab's is:
    /// its load lands, its file is checked for changes, and closing what
    /// holds it (or the kit, or the app) asks about its unsaved edits.
    /// Released when its last holder is dropped ([`KitMut::drop_document`]).
    pub(in crate::app) held_documents: HashMap<String, std::collections::BTreeSet<String>>,

    // --- Source generation and index state ---
    /// This kit's background index work. It lived on the app, shared by every
    /// kit: loading one kit reset another's in-flight reference build, and one
    /// kit's build or refresh blocked every other kit's.
    pub(in crate::app) index_jobs: IndexJobs,
    /// Moved whenever this kit gets another source or entries come and go
    /// ([`Kit::entries_changed`]), so caches and in-flight async results know
    /// to recompute or drop against fresh data. A tag's contents changing
    /// moves nothing here. Per kit, so reloading one kit cannot invalidate
    /// another's.
    pub(in crate::app) generation: u64,
    /// The searchable text and the listed facts of this kit's saved tags, by
    /// key: known or unknown for each, and only another source drops them all.
    pub(in crate::app) values: KitValues,
    /// Source replacement only; unlike generation, ordinary reindexing keeps it.
    pub(in crate::app) source_session: u64,
    pub(in crate::app) keywords: KeywordStore,
    /// The favourites the browser lists, resolved against this kit's source:
    /// tags as entries, folders as paths.
    pub(in crate::app) active_favorite_entries: Vec<TagEntry>,
    /// The keys of `active_favorite_entries`, which the browsers mark rows by:
    /// shared, and rebuilt by [`Kit::note_favorite_entries_changed`] when the
    /// entries change, rather than collected per browser per frame.
    pub(in crate::app) favorite_keys: std::sync::Arc<std::collections::HashSet<String>>,
    /// Shared, so each browser drawing them takes a handle each frame
    /// rather than a copy; changed through `Arc::make_mut`.
    pub(in crate::app) active_favorite_folders: std::sync::Arc<Vec<PathBuf>>,
    /// True while a background full-scan of this loose-folder source is running.
    pub(in crate::app) scanning_entries: bool,

    /// The path the user chose when opening this kit, as typed into the file
    /// dialog or the recents list — not the resolved scan root, which can
    /// differ (picking an editing-kit root scans its `tags/` subdirectory).
    /// Matching on the requested path is what lets a repeat open of the same
    /// folder focus this kit instead of loading a duplicate.
    pub(in crate::app) requested_path: Option<PathBuf>,
    /// Known display name while the source is loading in the background.
    pub(in crate::app) loading_label: Option<String>,
    /// First-class custom profile associated with this workspace, if any.
    pub(in crate::app) profile: Option<EditingKitProfileIdentity>,

    /// Folders the user made in a container source that no tag has landed in
    /// yet, as `/`-separated `display_path`-cased paths.
    ///
    /// Held here rather than on `LoadedSourceData` because that is rebuilt on
    /// every reload and snapshotted into worker threads, and a folder made to
    /// organise work into has to outlive both. `Baboon::rebuild_kit_tree` is the
    /// only place this is applied — every other tree rebuild routes through it,
    /// because a site that forgets it silently deletes the user's folders.
    pub(in crate::app) pending_container_folders: std::collections::BTreeSet<String>,

    /// Campaign Evolved only: Chimp, which edits the same containers' Unreal
    /// packages on a surface beside the tags (the view's `surface`).
    pub(in crate::app) chimp: ChimpState,

    /// What a restored session still has to put back once the kit's source
    /// loads: tags and folders, undo histories, Chimp packages, the libraries,
    /// and tags named on the command line.
    pub(in crate::app) restore: RestorePlan,
    /// This kit's Campaign Evolved recovery/project database, and project
    /// contents staged until its source finishes mounting.
    pub(in crate::app) project: KitProject,
}

impl Kit {
    /// An empty workspace: no source, default names, nothing open.
    pub(in crate::app) fn empty(id: KitId, names: TagNameIndex) -> Self {
        Self {
            id,
            source: None,
            names: Arc::new(names),
            parsed_tags: HashMap::new(),
            loading_tags: HashSet::new(),
            disk: DiskWatch::default(),
            tag_load_epoch: 0,
            selected_key: None,
            current_pane: None,
            open_tabs: Vec::new(),
            held_documents: HashMap::new(),
            index_jobs: IndexJobs::default(),
            generation: 0,
            source_session: 0,
            values: KitValues::default(),
            keywords: KeywordStore::default(),
            active_favorite_entries: Vec::new(),
            favorite_keys: std::sync::Arc::default(),
            active_favorite_folders: std::sync::Arc::default(),
            scanning_entries: false,
            requested_path: None,
            loading_label: None,
            profile: None,
            pending_container_folders: std::collections::BTreeSet::new(),
            chimp: ChimpState::default(),
            restore: RestorePlan {
                pending_restore_tags: Vec::new(),
                pending_restore_folders: Vec::new(),
                pending_restore_layout: None,
                pending_restore_selected: None,
                pending_restore_windows: Vec::new(),
                pending_history: HashMap::new(),
                pending_history_identity: HashMap::new(),
                pending_restore_chimp_packages: Vec::new(),
                pending_restore_bitmap_library: false,
                pending_restore_model_library: false,
                pending_restore_active_chimp_package: None,
                pending_launch_tags: None,
            },
            project: KitProject::default(),
        }
    }

    /// Whether the document at `key` belongs to something the user has open:
    /// a tab, or a holder such as a Material Editor. A load for a key with
    /// neither is dropped when it lands.
    pub(in crate::app) fn document_is_wanted(&self, key: &str) -> bool {
        self.open_tabs.iter().any(|tab| tab == key) || self.held_documents.contains_key(key)
    }

    /// Hold the document at `key` open for `holder`, with or without a tab.
    pub(in crate::app) fn hold_document(&mut self, key: &str, holder: &str) {
        self.held_documents
            .entry(key.to_owned())
            .or_default()
            .insert(holder.to_owned());
    }

    /// The document Undo (`redo` false) or Redo in the tab at `key` steps: a
    /// scenario tab edits the resource tags it holds as one level (its moves
    /// write into the tag that holds the placement), so its history is theirs
    /// and its own together, newest step first for Undo and the step undone
    /// last first for Redo. Any other tab steps its own document.
    pub(in crate::app) fn history_document(&self, key: &str, redo: bool) -> String {
        const SCENARIO: u32 = u32::from_be_bytes(*b"scnr");
        let Some(own) = self.parsed_tags.get(key).filter(|doc| doc.tag().header.group_tag == SCENARIO) else {
            return key.to_owned();
        };
        let order = |doc: &crate::core::document::TagDocument| if redo { doc.journal.redo_order() } else { doc.journal.undo_order() };
        let mut best = (key, order(own));
        for (held, holders) in &self.held_documents {
            if !holders.contains(key) {
                continue;
            }
            let Some(at) = self.parsed_tags.get(held).and_then(order) else { continue };
            let better = match best.1 {
                None => true,
                Some(current) => if redo { at < current } else { at > current },
            };
            if better {
                best = (held, Some(at));
            }
        }
        best.0.to_owned()
    }

    /// The documents with unsaved edits a scenario tab at `key` holds (the
    /// resource tags its moves wrote into), for its Save; none for any
    /// other tab.
    pub(in crate::app) fn dirty_scenario_documents_held_by(&self, key: &str) -> Vec<String> {
        const SCENARIO: u32 = u32::from_be_bytes(*b"scnr");
        if !self.parsed_tags.get(key).is_some_and(|doc| doc.tag().header.group_tag == SCENARIO) {
            return Vec::new();
        }
        let mut keys: Vec<String> = self
            .held_documents
            .iter()
            .filter(|(held, holders)| holders.contains(key) && self.parsed_tags.get(held.as_str()).is_some_and(|doc| doc.dirty.is_set()))
            .map(|(held, _)| held.clone())
            .collect();
        keys.sort();
        keys
    }

    /// The documents held only by holders `closing` names: closing those
    /// leaves them with nothing holding them.
    pub(in crate::app) fn documents_held_only_by(&self, closing: impl Fn(&str) -> bool) -> Vec<String> {
        let mut keys: Vec<String> = self
            .held_documents
            .iter()
            .filter(|(_, holders)| holders.iter().all(|holder| closing(holder)))
            .map(|(key, _)| key.clone())
            .collect();
        keys.sort();
        keys
    }

    /// The pending-folder set in the shape `build_tree_with_folders` wants.
    pub(in crate::app) fn folder_seeds(&self) -> Vec<String> {
        self.pending_container_folders.iter().cloned().collect()
    }

    /// Whether this workspace holds edits that are not written into the game:
    /// unsaved open documents, or tags stashed in its project.
    ///
    /// One predicate for both, because the tab's dot and its colour were
    /// computed separately and drifted apart — closing the last stashed tag
    /// left the dot showing while the colour went back to clean.
    pub(in crate::app) fn has_unwritten_modifications(&self) -> bool {
        self.parsed_tags
            .values()
            .any(|document| document.dirty.is_set())
            || self.chimp.documents.values().any(|document| document.dirty)
            || self
                .project.active
                .as_ref()
                .is_some_and(|project| !project.overlays.is_empty())
    }

    /// Whether this kit is an empty workspace rather than a loaded source.
    /// A lone empty kit is hidden by the kit strip, so an unloaded Baboon
    /// looks exactly as it did when it was single-source.
    pub(in crate::app) fn is_empty_workspace(&self) -> bool {
        self.source.is_none()
    }

    /// Whether this workspace is available to receive a new source load.
    ///
    /// Source loading reserves an empty kit by recording the requested path
    /// before the worker starts. It is still visually empty while that work
    /// is in flight, but it must not be reused for a different source.
    pub(in crate::app) fn can_accept_source_load(&self) -> bool {
        self.source.is_none() && self.requested_path.is_none()
    }

    /// Clear state staged for a source load that failed before installation.
    /// The source-less kit can then be reused without carrying the failed
    /// source's profile, restore windows, project target, or launch request.
    pub(in crate::app) fn release_source_load(&mut self) {
        if self.source.is_some() {
            return;
        }
        self.requested_path = None;
        self.loading_label = None;
        self.profile = None;
        self.restore.pending_restore_tags.clear();
        self.restore.pending_restore_folders.clear();
        self.restore.pending_restore_layout = None;
        self.restore.pending_restore_selected = None;
        self.restore.pending_restore_windows.clear();
        self.restore.pending_restore_chimp_packages.clear();
        self.restore.pending_restore_bitmap_library = false;
        self.restore.pending_restore_model_library = false;
        self.restore.pending_restore_active_chimp_package = None;
        self.restore.pending_launch_tags = None;
        self.project.forget_pending();
        // Folders belong to the source that was being loaded, so a reused kit
        // must not seed them into whatever mounts here next.
        self.pending_container_folders.clear();
    }
}

impl Baboon {

    /// Focus the kit a piece of navigation state belongs to, before acting on
    /// it. Navigation names tags by key, and a key only means something within
    /// its own kit — so a jump, reveal, or results row has to return to the kit
    /// it came from. Returns false when that kit has closed, in which case the
    /// navigation is dropped rather than applied to whichever kit is active.
    pub(in crate::app) fn focus_navigation_kit(&mut self, kit: KitId) -> bool {
        match self.model.kit_index(kit) {
            Some(index) => {
                self.focus_kit(index);
                true
            }
            None => false,
        }
    }

    /// Make the kit at `index` the one actions land on, and bring its
    /// workspace tab to the front.
    ///
    /// `active` decides where the File menu, Ctrl+S and the save prompt act;
    /// the kit tab bar decides which game the user is looking at. Setting one
    /// without the other sends an import or a save into a game in a background
    /// tab. A split needs no help — both panes are already visible, and
    /// `make_active` leaves a pane that is not in a tab group alone.
    ///
    /// In the window that shows the kit: the active one if it does, else the
    /// first that does, which becomes the active window.
    pub(in crate::app) fn focus_kit(&mut self, index: usize) {
        self.shell.home_open = false;
        self.model.active = index;
        let kit = self.model.kits[index].id;
        let Some(window) = self.windows.showing(kit) else {
            return;
        };
        self.windows.activate(window);
        let tree = &mut self.windows.active_mut().kit_tree;
        if let Some(group) = tree.tiles.iter().find_map(|(id, tile)| {
            matches!(tile, egui_tiles::Tile::Pane(open) if *open == kit)
                .then(|| tree.tiles.parent_of(*id)).flatten()
        }) {
            self.shell.home_groups.remove(&group);
        }
        tree.make_active(|_, tile| matches!(tile, egui_tiles::Tile::Pane(id) if *id == kit));
    }

    pub(in crate::app) fn source_mut(&mut self) -> Option<&mut LoadedSourceData> {
        self.model.kits[self.model.active].source.as_mut()
    }

    /// Allocate the next never-reused kit id.
    pub(in crate::app) fn next_kit_id(&mut self) -> KitId {
        let id = KitId(self.model.next_kit_id);
        self.model.next_kit_id = self.model.next_kit_id.wrapping_add(1);
        id
    }

    /// Add an empty kit carrying a fresh id and the application defaults,
    /// with the view a new workspace opens in. Every kit is made here so no
    /// path can miss the seeding and open in the wrong view.
    pub(in crate::app) fn push_empty_kit(&mut self) -> KitId {
        let id = self.next_kit_id();
        self.model.kits.push(Kit::empty(id, TagNameIndex::clone(&self.model.default_names)));
        self.views.insert(
            id,
            KitView::new(
                id,
                KitBrowser::new(
                    self.model.prefs.browser_mode,
                    self.model.prefs.browser_sort,
                    self.model.prefs.browser_search_scope,
                ),
            ),
        );
        id
    }

    /// Add an empty kit and make it active. The next load installs into it,
    /// so "open another game" is add-then-load rather than a separate path.
    pub(in crate::app) fn add_kit(&mut self) -> KitId {
        let id = self.push_empty_kit();
        // Insert while the previous kit still identifies the target split.
        self.sync_kit_tree();
        self.focus_kit(self.model.kits.len() - 1);
        id
    }

    /// Add `kit` as it is, with the view a new workspace opens in, for tests
    /// that build a kit by hand.
    #[cfg(test)]
    pub(in crate::app) fn push_kit(&mut self, kit: Kit) {
        self.views.insert(kit.id, KitView::new(kit.id, KitBrowser::default()));
        self.model.kits.push(kit);
    }

    /// Remove a kit, dropping its documents and caches. `kits` is never left
    /// empty — closing the last one leaves a fresh empty workspace, which is
    /// the same state Baboon starts in.
    pub(in crate::app) fn remove_kit(&mut self, id: KitId) {
        let Some(index) = self.model.kit_index(id) else {
            return;
        };
        self.close_auditions(id, None);
        let stay_on_home = self.shell.home_open;
        let home_groups = self.shell.home_groups.clone();
        self.remember_closed_tag_keys(index, self.views[id].tabs_from_tree());
        let closing_campaign_evolved = self.model.kits[index]
            .source
            .as_ref()
            .is_some_and(|source| source.source.is_container_set());
        if closing_campaign_evolved {
            self.reset_runtime_poke_source_state();
        }
        // Out of every window that shows it; the neighbour that takes focus is
        // the one in the window it was acted on in.
        let acted_in = self.windows.showing(id);
        let mut neighbour = None;
        for window in self.windows.iter_mut() {
            let tree = &mut window.kit_tree;
            let Some(pane) = tree.tiles.iter().find_map(|(tile, content)|
                matches!(content, egui_tiles::Tile::Pane(kit) if *kit == id).then_some(*tile))
            else {
                continue;
            };
            let group = tree.tiles.parent_of(pane);
            crate::app::shell::tab_selection::with_tab_neighbour_selection(tree,
                |tree| { tree.remove_recursively(pane); });
            let next = group.and_then(|group| match tree.tiles.get_container(group)? {
                egui_tiles::Container::Tabs(tabs) => tree.tiles.get_pane(&tabs.active?).copied(),
                _ => None,
            });
            if Some(window.id) == acted_in {
                neighbour = next;
            }
        }
        // Port Tags belongs to its kit: there is nothing left to port into,
        // and its staged conversion goes with it.
        self.dialogs.close_where::<crate::app::import::TagImportDialog>(|dialog| dialog.kit == id);
        // So does the Export Mod review, which compares against this kit's
        // containers and writes from its stash; and the Import Cache Folder
        // window reading this cache, unless a run is under way, which holds
        // what it needs and reports through its stamp.
        self.dialogs.close_where::<crate::app::mods::ModExportDialog>(|dialog| dialog.kit == id);
        self.dialogs
            .close_where::<crate::app::import::CacheImportDialog>(|dialog| dialog.kit == id && !dialog.running);
        let closing_active = self.model.active == index;
        // The focused kit's browser view is what the prefs remember and what
        // the next workspace is seeded with (`current_prefs`), so it outlives
        // the kit: without this a fresh workspace reopens in the view the app
        // started with, and the next prefs write records that instead.
        if closing_active {
            self.model.prefs.browser_mode = self.views[id].browser.home_view().mode;
            self.model.prefs.browser_sort = self.views[id].browser.home_view().sort;
        }
        // Out of the list, its running scan and refresh are told to stop, and
        // the next reconcile of the open documents finds this kit's gone.
        let closed = self.model.kits.remove(index);
        // A running command's output and its finish go to its own kit's
        // terminal; once that kit closes they have nowhere to show, so its
        // process stops with it rather than running on out of sight. The
        // view's previews stop their own loads as they are dropped.
        if let Some(view) = self.views.remove(id)
            && view.terminal.running
            && let Some(process) = view.terminal.process.as_ref()
        {
            process.stop_requested.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = crate::app::kits::terminal::stop_terminal_process(process);
        }
        self.let_go_of_source(closed);
        if self.model.kits.is_empty() {
            self.push_empty_kit();
        }
        // Tab order can differ from the kit store after a drag. Keep actions
        // focused on the same workspace the source tab group now displays.
        let next = neighbour.filter(|_| closing_active).and_then(|kit| self.model.kit_index(kit))
            .unwrap_or_else(|| active_after_removal(self.model.active, index, self.model.kits.len()));
        self.focus_kit(next);
        self.shell.home_open = stay_on_home;
        self.shell.home_groups = home_groups;
    }

    /// Route an open request for `path` to a kit.
    ///
    /// Opening a source that is already open focuses its kit rather than
    /// loading a second copy of it — the same gesture that switches to an
    /// already-open tab in an editor. Otherwise the current kit is reused only
    /// when it is an idle empty workspace, and a new kit is added if it is
    /// loaded or already reserved for another load, so opening a second game
    /// never silently discards the first.
    ///
    /// Returns `true` when the source was already open and no load is needed.
    pub(in crate::app) fn open_kit_for(&mut self, path: &Path) -> bool {
        let path = clean_recent_path(path);
        if let Some(index) = self
            .model.kits
            .iter()
            .position(|kit| requested_path_matches(kit, &path))
        {
            self.focus_kit(index);
            return true;
        }
        if !self.model.kits[self.model.active].can_accept_source_load() {
            self.add_kit();
        }
        self.model.kits[self.model.active].requested_path = Some(path);
        // A reserved workspace now owns the loading page, even when the
        // request reused the empty workspace behind Home.
        self.focus_kit(self.model.active);
        false
    }

    /// Release a source-load reservation after the worker or synchronous
    /// preflight fails. The kit may then be reused for a later open request.
    /// All state staged specifically for that failed load is discarded with
    /// the reservation so it cannot leak into the next source.
    pub(in crate::app) fn release_source_load(&mut self, kit: KitId) {
        let Some(index) = self.model.kit_index(kit) else {
            return;
        };
        self.model.kits[index].release_source_load();
    }

    /// [`Self::install_loaded_source_in`] the active kit: how a test puts a
    /// source in the kit it is working in.
    #[cfg(test)]
    pub(in crate::app) fn install_loaded_source(&mut self, source: LoadedSourceData) {
        self.install_loaded_source_in(self.model.active, source);
    }

    /// Install a freshly loaded source into kit `index`, replacing whatever
    /// it held. A worker's load reaches it through `handle_source_loaded`,
    /// addressed to the kit the load was started for, which need not have
    /// focus: nothing here reads or moves `active`.
    pub(in crate::app) fn install_loaded_source_in(&mut self, index: usize, source: LoadedSourceData) {
        // Something opened: what is open from now on is the session.
        self.shell.unrestored_session_kept = false;
        let mut names = source.names.clone();
        names.merge_missing(TagNameIndex::clone(&self.model.default_names));
        let id = self.model.kits[index].id;
        // The requested path outlives the load it started, so a later open of
        // the same folder can find this kit.
        let requested_path = self.model.kits[index].requested_path.clone();
        let profile = self.model.kits[index].profile.clone();
        // The whole restore plan, staged before the load, carries over.
        let restore = std::mem::take(&mut self.model.kits[index].restore);
        // A project staged for this source is still waiting for it; the
        // previous source's open project is not carried.
        let project = self.model.kits[index].project.for_next_source();
        // The browser view belongs to the workspace, not to the source in it:
        // reloading a kit — or restoring one, which stages the saved view
        // before the load lands — must not snap it back to the default.
        // The rest of the view starts over with the source.
        let browser = &self.views[id].browser;
        let browser = KitBrowser::new(browser.home_view().mode, browser.home_view().sort, browser.home_view().search_scope);
        self.views.insert(id, KitView::new(id, browser));
        // Carried, then moved on, never reset: a job stamped by the source
        // being replaced must not resolve against the new one. Rebuilding
        // from `Kit::empty` reset it to 0, and the load handler's bump then
        // gave every source in the kit generation 1, so a stale result from
        // the previous source passed `resolve_stamp`.
        let generation = self.model.kits[index].generation;
        let source_session = self.model.kits[index].source_session.wrapping_add(1);
        let tag_load_epoch = self.model.kits[index].tag_load_epoch.wrapping_add(1);
        let mut kit = Kit {
            source: Some(source),
            generation,
            source_session,
            tag_load_epoch,
            names: Arc::new(names),
            requested_path,
            profile,
            restore,
            project,
            // `names` above replaces the base's, so the base takes an empty
            // index rather than a second copy of the defaults.
            ..Kit::empty(id, TagNameIndex::default())
        };
        kit.entries_changed();
        let replaced = std::mem::replace(&mut self.model.kits[index], kit);
        self.let_go_of_source(replaced);
        // An open mod review describes the source just replaced: its rows,
        // names and diffs are about tags this workspace no longer holds, and
        // its Export would write nothing.
        self.dialogs.close_where::<crate::app::mods::ModExportDialog>(|dialog| dialog.kit == id);
        self.start_folder_watch(index);
    }

    /// What `kit`, closed or given another source, leaves behind: the tags and
    /// forms the process's tables keep for its source, its thumbnails, and
    /// its own lists and documents, which are freed on a worker. A whole kit
    /// is hundreds of thousands of allocations, and freeing them here held
    /// the frame it closed in.
    ///
    /// The tables are asked by store, so they are left alone while another
    /// workspace shows the same folder, the kit's own next source included.
    fn let_go_of_source(&mut self, kit: Kit) {
        let Kit { source, parsed_tags, values, index_jobs, .. } = kit;
        // First, so that no scan reads more of a source nobody shows.
        drop(index_jobs);
        let Some(source) = source else { return };
        let store = source.tags.store().id();
        let still_shown = self
            .model
            .kits
            .iter()
            .filter_map(|kit| kit.source.as_ref())
            .any(|open| open.tags.store().id() == store);
        let raw = if still_shown {
            Vec::new()
        } else {
            crate::core::source::store::forms().forget(store);
            self.thumbnails.forget_kit(store);
            crate::core::source::store::instances().take_store(store)
        };
        let entries = source.entries.len() + source.all_entries.len();
        retire_catalog(entries, (source, parsed_tags, values, raw));
    }

    /// Hears of every batch of changed tags. The rows of `batch`'s kit are of
    /// saved tags, so only what happened to a saved tag counts: one written,
    /// moved or mounted over from outside is unknown until a refresh or a
    /// search reads it again, one that is gone loses its row. An edit, and a
    /// save, whose row came with it ([`Kit::set_tag_row`]), change nothing.
    pub(in crate::app) fn kit_rows_changed(&mut self, batch: &ChangeBatch) {
        let Some(index) = self.model.kit_index(batch.kit) else {
            return;
        };
        let kit = &mut self.model.kits[index];
        let read_already = std::mem::take(&mut kit.index_jobs.rows_read_with_change);
        for (change, entry) in batch.changes.iter().zip(&batch.entries) {
            let Some(key) = entry.as_deref() else { continue };
            match row_after(change) {
                RowAfter::Kept => {}
                RowAfter::Unknown if read_already.contains(key) => {}
                RowAfter::Unknown => kit.values.forget(key),
                RowAfter::Gone => kit.forget_tag_row(key),
            }
        }
    }
}

/// What a change leaves of the row of the tag it happened to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowAfter {
    Kept,
    /// Read again by the next refresh or search.
    Unknown,
    Gone,
}

fn row_after(change: &TagChange) -> RowAfter {
    match change.cause {
        ChangeCause::Edit | ChangeCause::Undo | ChangeCause::Save | ChangeCause::Close => return RowAfter::Kept,
        ChangeCause::Disk | ChangeCause::Import | ChangeCause::Rename | ChangeCause::Delete | ChangeCause::Mount => {}
    }
    match change.to {
        // Unsaved: the saved tag is as it was.
        TagVersion::Document { .. } => RowAfter::Kept,
        TagVersion::Missing => RowAfter::Gone,
        TagVersion::File(..) | TagVersion::Packed(..) => match change.parts {
            ChangedParts::Nothing => RowAfter::Kept,
            ChangedParts::Fields(..) | ChangedParts::Whole => RowAfter::Unknown,
        },
    }
}

impl Kit {
    /// Whether `holder` holds a document `counts` names with no unsaved
    /// edits: one that [`KitMut::release_clean_documents_held_by`] would let
    /// go of. A holder whose held documents are all dirty has nothing to
    /// release, so asking every frame would only keep the app repainting.
    pub(in crate::app) fn holds_clean_document_for(&self, holder: &str, counts: impl Fn(&str) -> bool) -> bool {
        self.held_documents.iter().any(|(key, holders)| {
            holders.contains(holder)
                && counts(key)
                && !self.parsed_tags.get(key.as_str()).is_some_and(|doc| doc.dirty.is_set())
        })
    }

    /// Set one tag's references in the loaded reference index, or with `None`
    /// drop the tag from it. Every change made during a session goes through
    /// here, so a rebuild or a refresh running at the time can be told about
    /// it.
    pub(in crate::app) fn set_tag_references(&mut self, key: &str, references: Option<Vec<TagDependency>>) {
        if self.index_jobs.refreshing {
            self.index_jobs.rows_changed_during_refresh.insert(key.to_owned());
        }
        if let Some(index) = self
            .source
            .as_mut()
            .and_then(|source| source.reverse_dependencies.as_mut())
            .map(std::sync::Arc::make_mut)
        {
            match &references {
                Some(references) => index.set_tag_dependencies(key.to_owned(), references.clone()),
                None => index.clear_tag(key),
            }
        }
        if self.index_jobs.building_references {
            self.index_jobs
                .references_changed_during_build
                .insert(key.to_owned(), references);
        }
    }

    /// [`Self::set_tag_references`] for the tags a refresh read again, which
    /// after a checkout are thousands: the index sorts each list of referrers
    /// once for the lot.
    pub(in crate::app::kits) fn set_references_of_many(&mut self, tags: Vec<(String, Vec<TagDependency>)>) {
        if self.index_jobs.building_references {
            self.index_jobs
                .references_changed_during_build
                .extend(tags.iter().map(|(key, references)| (key.clone(), Some(references.clone()))));
        }
        if let Some(index) = self.source.as_mut().and_then(|source| source.reverse_dependencies.as_mut()) {
            std::sync::Arc::make_mut(index).set_many(tags);
        }
    }

    /// Take the row of a tag that was just saved, imported or rebuilt: its
    /// references, its text and its facts, made by whoever had the tag.
    pub(in crate::app) fn set_tag_row(&mut self, key: &str, row: KitTagRow) {
        self.set_tag_references(key, Some(row.references));
        self.values.set(key, row.values);
    }

    /// The tag at `key` left the kit: its row goes. Hits and thumbnails follow
    /// the change the caller queues for it.
    pub(in crate::app) fn forget_tag_row(&mut self, key: &str) {
        self.set_tag_references(key, None);
        self.values.remove(key);
    }

    /// The tag at `old` is at `new` now, the same tag: its row goes with it.
    pub(in crate::app) fn rename_tag_row(&mut self, old: &str, new: &str) {
        let references = self
            .source
            .as_ref()
            .and_then(|source| source.reverse_dependencies.as_ref())
            .filter(|index| index.contains_tag(old))
            .map(|index| index.dependencies_of(old).to_vec());
        // A build running now read the tag under its old key, if at all; what
        // it is told of the new one wins over that.
        let references = references.or_else(|| self.index_jobs.references_changed_during_build.get(old).cloned().flatten());
        self.set_tag_references(old, None);
        if let Some(references) = references {
            self.set_tag_references(new, Some(references));
        }
        self.values.rename(old, new);
    }

    /// Entries came or went: another source, a scan or refresh that found
    /// some, a new, moved or deleted tag, a container mounted or taken away.
    /// Moves [`Kit::generation`] on and nothing else.
    pub(in crate::app) fn entries_changed(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }
}

/// Whether `kit` already has (or is loading) the source a pick of `path`
/// would open.
///
/// The picked path alone is not the source: picking a kit's root and picking
/// its `tags` folder both scan the `tags` folder, and matching only the
/// picked paths opened the same kit twice, each with its own documents for
/// the same files. A loaded loose kit is matched on the folder it scans; one
/// still loading, on its picked path with or without the `tags` child. A
/// loaded kit is not matched through its picked path's `tags` child, since a
/// kit whose tags live elsewhere under the same root is a different kit.
fn requested_path_matches(kit: &Kit, path: &Path) -> bool {
    let Some(open) = kit.requested_path.as_deref() else {
        return false;
    };
    if same_recent_path(open, path) {
        return true;
    }
    let tags_child = path.join("tags");
    match kit.source.as_ref().map(|source| &source.source) {
        Some(TagSource::LooseFolder { root, .. }) => {
            same_recent_path(root, path) || same_recent_path(root, &tags_child)
        }
        Some(_) => false,
        None => same_recent_path(open, &tags_child) || same_recent_path(&open.join("tags"), path),
    }
}

fn kit_has_dirty_documents(kit: &Kit) -> bool {
    kit.parsed_tags.iter().any(|(key, document)| {
        document.dirty.is_set() && document_edits_are_saveable(kit, key, document)
    }) || kit.chimp.documents.values().any(|document| document.dirty)
}

/// Whether this kit's edits to `key` could be written back at all.
///
/// A monolithic build (and any other tag with no writer) is editable but never
/// saveable, so its dirty flag is not unsaved *work*: counting it as such would
/// raise a save prompt on every close whose only honest answer is Discard.
pub(in crate::app) fn document_edits_are_saveable(kit: &Kit, key: &str, document: &TagDocument) -> bool {
    // An entry the kit can no longer find is not one this can rule out.
    kit.entry_for_key(key)
        .is_none_or(|entry| is_saveable_tag(entry, document.tag()))
}

/// Label for a kit in the kit strip: the game's display name where one was
/// detected, otherwise the source label, otherwise an empty workspace.
pub(in crate::app) fn kit_strip_label(kit: &Kit) -> String {
    if let Some(profile) = &kit.profile {
        return profile.name.clone();
    }
    let Some(source) = kit.source.as_ref() else {
        return kit.loading_label.clone()
            .or_else(|| kit.requested_path.as_ref().and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "New workspace".to_owned());
    };
    match source.game {
        Some(game) => game.display_name().to_owned(),
        None => source.label.clone(),
    }
}

/// Where the active selection lands after the kit at `removed` is taken out of
/// a list that now has `new_len` entries.
///
/// Kits before the removed one keep their index; kits after it shift down by
/// one, so the active selection has to shift with them or it silently
/// retargets a neighbour. Without a layout neighbour, removing the active kit
/// selects its left neighbour, or the first surviving kit when closing index 0.
fn active_after_removal(active: usize, removed: usize, new_len: usize) -> usize {
    let shifted = if active >= removed { active.saturating_sub(1) } else { active };
    shifted.min(new_len.saturating_sub(1))
}

impl Kit {
    /// Rebuild [`Kit::favorite_keys`] after `active_favorite_entries` changed.
    pub(in crate::app) fn note_favorite_entries_changed(&mut self) {
        self.favorite_keys = std::sync::Arc::new(
            self.active_favorite_entries.iter().map(|entry| entry.key.clone()).collect(),
        );
    }

    /// This kit's browser entry for `key`, wherever it is listed: the visible
    /// entries, the full set a filtered browser hides, or a favorite pulled in
    /// from elsewhere.
    pub(in crate::app) fn entry_for_key(&self, key: &str) -> Option<&TagEntry> {
        let source = self.source.as_ref()?;
        source
            .entry_for_key(key)
            .or_else(|| {
                self.active_favorite_entries
                    .iter()
                    .find(|entry| entry.key == key)
            })
            // An open tag whose file was deleted: gone from the source once
            // the index refreshes, still open and saveable.
            .or_else(|| self.disk.missing_entry(key))
    }
}

/// A kit's background tag-index and reference-index jobs.
#[derive(Default)]
pub(in crate::app) struct IndexJobs {
    /// Checking the cached loose-folder index for file changes.
    pub(in crate::app) refreshing: bool,
    /// A manual refresh must relist directories even if no tag files changed.
    pub(in crate::app) refresh_browser: bool,
    /// When the next periodic refresh is due, in egui time.
    pub(in crate::app) next_refresh_at: f64,
    /// The folder watch saw changes while a refresh was already running,
    /// which may have listed the folder before them: run another once it
    /// ends.
    pub(in crate::app) refresh_again: bool,
    /// When the last refresh ended. Refreshes the folder watch asks for
    /// leave a gap after it (`WATCHED_REFRESH_GAP`).
    pub(in crate::app) last_refresh_ended: Option<std::time::Instant>,
    /// A refresh was asked for while another kit's ran: it starts when that
    /// one ends. Two at once read two folders against each other.
    pub(in crate::app) refresh_waiting: bool,
    /// The running refresh's stop request, dropped with these jobs as
    /// [`Self::scan_cancel`] is.
    pub(in crate::app) refresh_cancel: Option<ScanCancel>,
    /// A full scan landed while that refresh ran. What the refresh says is
    /// older than what the scan and the work behind it take in, so it is
    /// dropped when it comes.
    pub(in crate::app) refresh_overtaken: bool,
    /// Tags whose rows were set or dropped while a refresh ran (a save, a
    /// move, a delete). It may have read them before that, so what it says of
    /// them is passed over. See [`Kit::set_tag_references`].
    pub(in crate::app) rows_changed_during_refresh: HashSet<String>,
    /// Tags whose rows a refresh read together with a change that is still to
    /// be told: the change is no reason to read them again.
    pub(in crate::app) rows_read_with_change: HashSet<String>,
    /// The values earlier sessions saved have been taken in, which the first
    /// refresh of a source brings.
    pub(in crate::app) saved_values_taken: bool,
    /// The window was last seen without the focus.
    pub(in crate::app) window_was_away: bool,
    /// No timed or watched refresh starts before this, in egui time: a moment
    /// after the window has the focus back.
    pub(in crate::app) refresh_not_before: f64,
    /// A reference-index build is running.
    pub(in crate::app) building_references: bool,
    /// Dropped when the source is retired, stopping both reads and persistence.
    pub(in crate::app) reference_cancel: Option<ScanCancel>,
    /// The active reference build's request number, sent in the stamp's
    /// generation field. An ordinary refresh can move the kit's generation
    /// while the same reference build continues.
    pub(in crate::app) references_build_request: Option<u64>,
    /// That build was started by a tag-index build, which reports them as one.
    pub(in crate::app) references_for_entry_index: bool,
    pub(in crate::app) reference_progress: Option<ReferenceIndexProgressState>,
    pub(in crate::app) entry_progress: Option<EntryIndexProgressState>,
    /// Tags whose references changed (a save, a refresh, a new or deleted tag)
    /// while a reference-index build was running, with what they are now;
    /// `None` for a tag that is gone. The build read those tags before the
    /// change, so its result is patched with these before it replaces the
    /// index, rather than reverting them. See [`Kit::set_tag_references`].
    pub(in crate::app) references_changed_during_build: HashMap<String, Option<Vec<TagDependency>>>,
    /// The generation a full scan failed at. The panes that need the full
    /// index ask for it every frame while it is missing, so without this a
    /// failed scan restarted at once, forever, and its error was overwritten
    /// within a frame. Asked again only once the generation moves (a
    /// refresh, a reload) or the user refreshes. Kept with its error, which
    /// Find shows instead of starting the scan again.
    pub(in crate::app) scan_failed: Option<(u64, String)>,
    /// The running full or folder scan's stop request. Dropped with these
    /// jobs (the kit closes, or a reload rebuilds it), it tells the scan to
    /// give up: its result would be refused by the stamp check anyway, and a
    /// first scan of a large kit keeps every core busy until it ends.
    pub(in crate::app) scan_cancel: Option<ScanCancel>,
    /// A full scan was wanted while a folder refactor ran: one that started,
    /// or one that finished, in which case its result was dropped. It runs
    /// once the refactor ends. A refactor owns the catalog and the old-to-new
    /// tab map; a scan installed under it listed the folder halfway through
    /// the move and moved the generation, so the refactor's own completion
    /// looked stale and open panes were left at deleted paths.
    pub(in crate::app) scan_after_refactor: bool,
}

/// Asks a loose-folder scan on a worker to stop once nothing wants its result.
///
/// Set when dropped, so whatever discards the kit's jobs stops the scan
/// without having to remember to.
pub(in crate::app) struct ScanCancel(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl ScanCancel {
    /// A new request, and the flag the scan's progress callback reads.
    pub(in crate::app) fn new() -> (Self, std::sync::Arc<std::sync::atomic::AtomicBool>) {
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        (Self(flag.clone()), flag)
    }
}

impl Drop for ScanCancel {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// What a scan's progress callback answers: an error once its kit has let
/// it go, which abandons the scan.
pub(in crate::app) fn scan_still_wanted(flag: &std::sync::atomic::AtomicBool) -> anyhow::Result<()> {
    if flag.load(std::sync::atomic::Ordering::Relaxed) {
        anyhow::bail!("the scan was abandoned: its kit closed or reloaded");
    }
    Ok(())
}

impl Model {
    /// Look a kit up by its stable id: the entry point the kit strip, per-kit
    /// worker routing and the layout trees resolve through.
    pub(in crate::app) fn kit_index(&self, id: KitId) -> Option<usize> {
        self.kits.iter().position(|kit| kit.id == id)
    }

    pub(in crate::app) fn kit(&self, id: KitId) -> Option<&Kit> {
        self.kits.iter().find(|kit| kit.id == id)
    }

    pub(in crate::app) fn active_kit_id(&self) -> KitId {
        self.kits[self.active].id
    }

    /// Stamp identifying the active kit and its current revision, to be
    /// attached to a background job so its result can be routed back.
    pub(in crate::app) fn kit_stamp(&self) -> KitStamp {
        let kit = &self.kits[self.active];
        KitStamp {
            kit: kit.id,
            generation: kit.generation,
        }
    }

    /// Resolve a stamp to the kit index it still refers to, or `None` if the
    /// kit has closed or its source was replaced while the job was running.
    /// Ids are never reused, so a closed kit cannot alias a live one.
    pub(in crate::app) fn resolve_stamp(&self, stamp: KitStamp) -> Option<usize> {
        let index = self.kit_index(stamp.kit)?;
        (self.kits[index].generation == stamp.generation).then_some(index)
    }

    /// Resolve a kit id to its index, ignoring generation. For results that
    /// stay valid across a source reload, such as a parsed document.
    pub(in crate::app) fn resolve_kit(&self, kit: KitId) -> Option<usize> {
        self.kit_index(kit)
    }

    /// The active kit's source, or `None` for an empty workspace.
    pub(in crate::app) fn source(&self) -> Option<&LoadedSourceData> {
        self.kits[self.active].source.as_ref()
    }

    /// The open level resources of scenario `key` in `kit` with unsaved
    /// changes (see [`crate::app::editor::objectives::unsaved_objective_users`]).
    pub(in crate::app) fn unsaved_level_resources(&self, kit: usize, key: &str) -> Vec<String> {
        let state = &self.kits[kit];
        let Some(blam_tags::tag_file_backends::TagSource::LooseFolder { root, .. }) = state.source.as_ref().map(|source| &source.source) else {
            return Vec::new();
        };
        let Some(document) = state.parsed_tags.get(key) else { return Vec::new() };
        let open = crate::app::editor::shader::OpenDocuments { documents: &state.parsed_tags, root };
        crate::app::editor::objectives::unsaved_objective_users(document.tag(), &open, |key| {
            state.parsed_tags.get(key).is_some_and(|document| document.dirty.is_set())
        })
    }

    /// The active kit's game, if its source says.
    pub(in crate::app) fn source_game(&self) -> Option<GameId> {
        self.source().and_then(|source| source.game)
    }

    pub(in crate::app) fn names(&self) -> &TagNameIndex {
        &self.kits[self.active].names
    }

    /// The tag names of kit `id`, whichever kit is focused: for a window
    /// that belongs to one kit and stays open while another is focused.
    /// `None` once the kit is closed.
    pub(in crate::app) fn names_of(&self, id: KitId) -> Option<&TagNameIndex> {
        self.kit_index(id).map(|index| &*self.kits[index].names)
    }

    /// Whether any kit holds unsaved edits.
    pub(in crate::app) fn any_kit_dirty(&self) -> bool {
        self.kits.iter().any(kit_has_dirty_documents)
    }

    /// Index of the first kit holding unsaved edits.
    pub(in crate::app) fn first_dirty_kit(&self) -> Option<usize> {
        self.kits.iter().position(kit_has_dirty_documents)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::TagFile;
    use crate::app::kits::{KitMut, KitView};
    use crate::app::test_definition_path;
    use crate::core::source::{LoadedSourceData, TagEntry, TagEntryLocation, TagSource, build_tree};
    use std::collections::HashMap;
    use std::path::Path;

    /// A scan whose kit is reloaded or closed is told to stop: the kit's jobs
    /// go with its old source, and with them the scan's stop request.
    #[test]
    fn a_running_scan_is_abandoned_when_its_kit_reloads_or_closes() {
        let fixture = crate::app::loose_fixture::LooseKit::new("scan-abandoned", "halo3_mcc");
        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        let (cancel, reloaded) = ScanCancel::new();
        app.model.kits[0].index_jobs.scan_cancel = Some(cancel);
        assert!(scan_still_wanted(&reloaded).is_ok(), "nothing has let the scan go yet");
        fixture.install(&mut app);
        assert!(scan_still_wanted(&reloaded).is_err(), "a reload abandons the old source's scan");

        let second = app.add_kit();
        let index = app.model.kit_index(second).unwrap();
        let (cancel, closed) = ScanCancel::new();
        app.model.kits[index].index_jobs.scan_cancel = Some(cancel);
        app.remove_kit(second);
        assert!(scan_still_wanted(&closed).is_err(), "closing the kit abandons its scan");
    }

    /// A reveal waiting in one kit's browser is that kit's alone: it does not
    /// show in another kit, which stays free to follow its active tab, and
    /// it goes with its kit. Shared, it held following back in every kit.
    #[test]
    fn a_waiting_reveal_belongs_to_its_own_kit() {
        let mut app = Baboon::for_test();
        let first = app.model.kits[0].id;
        let second = app.add_kit();
        app.views[second].browser.home_view_mut().reveal_target = Some(crate::app::browser::RevealRequest {
            key: "file:a.model".to_owned(),
            ancestors: Vec::new(),
            folder: false,
            align: None,
        });
        assert!(app.views[first].browser.home_view().reveal_target.is_none());
        app.remove_kit(second);
        assert!(app.views.remove(second).is_none(), "the reveal went with its kit's view");
    }
    use std::path::PathBuf;
    use super::EditingKitProfileIdentity;
    use super::{Kit, KitId, TagDocument, active_after_removal, kit_has_dirty_documents};

    /// One tag changed outside Baboon is unknown until it is read again, and
    /// a deleted one is gone; the text and facts of every other tag stay
    /// known, or the next search would read the whole kit for one file. An
    /// unsaved edit is no change of a saved tag.
    #[test]
    fn a_changed_file_leaves_every_other_row_known() {
        let mut app = Baboon::for_test();
        let entry = |name: &str| TagEntry {
            key: format!("file:{name}"),
            display_path: name.to_owned(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            group_name: Some("model".into()),
            location: TagEntryLocation::LooseFile(PathBuf::from(name)),
        };
        // Render models are excluded from the values pass. Object models
        // have searchable values, so a missing row makes them unknown.
        let entries = [entry("a.model"), entry("b.model"), entry("c.model")];
        let kit = app.model.kits[0].id;
        for entry in &entries {
            let mut row = KitTagRow::default();
            row.values.text = crate::core::source::rows::DeflatedText::of("base variant");
            app.model.kits[0].set_tag_row(&entry.key, row);
        }
        assert!(app.model.kits[0].values.is_complete(&entries));

        let change = |name: &str, to: TagVersion, cause: ChangeCause| {
            let tag = blam_tags::TagKey {
                store: blam_tags::StoreId::of(Path::new("tags"), None, None),
                group: u32::from_be_bytes(*b"hlmt"),
                name: blam_tags::TagName::new(name.trim_end_matches(".model")),
            };
            let change = TagChange { tag, from: TagVersion::Missing, to, parts: ChangedParts::Whole, cause, settled: true };
            ChangeBatch { kit, changes: vec![change], entries: vec![Some(format!("file:{name}").into())] }
        };
        let written = TagVersion::File(Default::default());
        app.kit_rows_changed(&change("a.model", TagVersion::Document { id: 1, revision: 1 }, ChangeCause::Edit));
        assert!(app.model.kits[0].values.is_complete(&entries), "an unsaved edit is no change of the file");

        app.kit_rows_changed(&change("b.model", written, ChangeCause::Disk));
        let values = &app.model.kits[0].values;
        assert!(!values.is_complete(&entries[1..2]), "read again before the next search");
        assert!(values.is_complete(&entries[..1]) && values.is_complete(&entries[2..]), "the others stay known");

        app.kit_rows_changed(&change("c.model", TagVersion::Missing, ChangeCause::Delete));
        assert!(app.model.kits[0].values.is_complete(&entries[..1]));
        assert!(!app.model.kits[0].values.is_complete(&entries[2..]));
    }

    /// A closed Materials card asked to release its held documents every
    /// frame, even when all of them were dirty and none could go, which kept
    /// the app repainting for good. Only a clean held document is releasable.
    #[test]
    fn only_a_clean_held_document_is_worth_releasing() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        let tag = || TagFile::new(test_definition_path("halo3_mcc/shader.json")).unwrap();
        let mut dirty = TagDocument::clean(tag());
        dirty.test_touch();
        kit.parsed_tags.insert("file:a.shader".to_owned(), dirty);
        kit.held_documents
            .entry("file:a.shader".to_owned())
            .or_default()
            .insert("file:m.render_model".to_owned());
        assert!(!kit.holds_clean_document_for("file:m.render_model", |_| true));
        kit.parsed_tags.insert("file:b.shader".to_owned(), TagDocument::clean(tag()));
        kit.held_documents
            .entry("file:b.shader".to_owned())
            .or_default()
            .insert("file:m.render_model".to_owned());
        assert!(kit.holds_clean_document_for("file:m.render_model", |_| true));
        assert!(!kit.holds_clean_document_for("file:other.render_model", |_| true));
    }

    /// F15: a scenario tab's moves of resource-tag placements are steps in
    /// the resource tags it holds. Its Undo takes the newest step of it and
    /// them, its Redo the one undone last, and its Save and dot count them.
    /// Control: a model tab holding a Material Editor's shader keeps its own
    /// history and its own dot.
    #[test]
    fn a_scenario_tab_steps_and_saves_the_resource_tags_it_holds() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        let tag = |group: &str| TagFile::new(test_definition_path(&format!("halo3_mcc/{group}.json"))).unwrap();
        let (scenario, resource) = ("file:l.scenario", "file:l.scenario_scenery_resource");
        let (model, shader) = ("file:m.render_model", "file:m.shader");
        for (key, group) in [(scenario, "scenario"), (resource, "scenario_scenery_resource"), (model, "render_model"), (shader, "shader")] {
            kit.parsed_tags.insert(key.to_owned(), TagDocument::clean(tag(group)));
        }
        kit.hold_document(resource, scenario);
        kit.hold_document(shader, model);
        let step = |kit: &mut Kit, key: &str| {
            let doc = kit.parsed_tags.get_mut(key).unwrap();
            let _ = doc.test_edit(|tag| tag.endian = blam_tags::Endian::Be);
        };
        let undo = |kit: &mut Kit, key: &str| {
            let parse = |bytes: &[u8]| TagFile::read_from_bytes(bytes).map_err(|error| error.to_string());
            let _ = kit.parsed_tags.get_mut(key).unwrap().step(false, parse).expect("a step").expect("it applies");
        };
        step(&mut kit, scenario);
        step(&mut kit, resource);
        assert_eq!(kit.history_document(scenario, false), resource, "the newest step is the resource tag's");
        assert_eq!(kit.history_document(scenario, true), scenario, "nothing to redo: the tab's own");
        assert_eq!(kit.dirty_scenario_documents_held_by(scenario), [resource.to_owned()], "the tab's Save writes the resource tag");
        undo(&mut kit, resource);
        assert_eq!(kit.history_document(scenario, false), scenario, "then the scenario's");
        assert_eq!(kit.history_document(scenario, true), resource, "and Redo takes the resource step back");
        undo(&mut kit, scenario);
        assert_eq!(kit.history_document(scenario, true), scenario, "Redo goes in the order the steps were made");

        // Control: the model tab's newer shader step stays the shader's.
        step(&mut kit, model);
        step(&mut kit, shader);
        assert_eq!(kit.history_document(model, false), model);
        assert!(kit.dirty_scenario_documents_held_by(model).is_empty());
    }

    fn kit_holding(location: TagEntryLocation, endian: blam_tags::Endian) -> Kit {
        let mut tag = TagFile::new(test_definition_path("halo4_mcc/camera_track.json")).unwrap();
        tag.endian = endian;
        let entry = TagEntry {
            key: "tag".to_owned(),
            display_path: "test/example.camera_track".to_owned(),
            group_tag: tag.header.group_tag,
            group_name: Some("camera_track".into()),
            location,
        };
        let entries = vec![entry];
        let mut kit = Kit::empty(KitId(0), Default::default());
        kit.source = Some(LoadedSourceData {
            label: "test".to_owned(),
            tree: build_tree(&entries),
            group_tree: build_tree(&entries),
            entries: entries.into(),
            complete_scan: false,
            ..LoadedSourceData::for_test(
                // Irrelevant to the question asked: what decides an edit's fate is
                // the entry's location, not how the browser was opened.
                TagSource::SingleFile {
                    path: PathBuf::from("example.camera_track"),
                },
                Vec::new(),
            )
        });
        kit.parsed_tags
            .insert("tag".to_owned(), TagDocument::modified(tag));
        kit
    }

    /// Edits to a tag with nowhere to be written are not unsaved *work*, and
    /// must not raise the close prompt.
    ///
    /// The prompt's only outcomes are Save and Discard. Save on a monolithic
    /// build fails by construction, and `PendingCloseAction::App` re-checks for dirty
    /// documents after the prompt closes — so counting these would put a quit
    /// behind a dialog whose Save button can never clear it.
    #[test]
    fn a_dirty_tag_that_can_never_be_saved_is_not_unsaved_work() {
        let monolithic = kit_holding(
            TagEntryLocation::Monolithic {
                name: "test\\example".to_owned(),
                group_tag: u32::from_be_bytes(*b"trak"),
            },
            blam_tags::Endian::Be,
        );
        assert!(
            !kit_has_dirty_documents(&monolithic),
            "a monolithic build's edits are session-scratch, not unsaved work"
        );

        // The same document from somewhere it can be written back to still
        // stops a close, which is the whole point of the flag.
        let loose = kit_holding(
            TagEntryLocation::LooseFile(PathBuf::from("example.camera_track")),
            blam_tags::Endian::Le,
        );
        assert!(kit_has_dirty_documents(&loose));
    }

    /// A folder move rewrites tag keys underneath the open tabs. The tree is
    /// what has to be rewritten: `open_tabs` is re-derived from it every frame,
    /// so a remap that touched only the list was overwritten immediately and
    /// left the panes pointing at keys the source no longer had.
    #[test]
    fn remapping_tag_keys_rewrites_the_layout_tree_itself() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        let mut view = KitView::for_test(&kit);
        let mut both = KitMut::new(&mut kit, &mut view);
        both.open_tag_pane("file:/tags/objects/a.weapon");
        both.open_tag_pane("file:/tags/objects/b.weapon");
        both.open_tag_pane("file:/tags/objects/a.weapon");

        let mut map = HashMap::new();
        map.insert(
            "file:/tags/objects/a.weapon".to_owned(),
            "file:/tags/moved/a.weapon".to_owned(),
        );
        both.remap_tag_keys(&map);

        // Read back through the tree, not the cached list, so the assertion
        // fails if only the list was rewritten.
        let panes = view.tabs_from_tree();
        assert!(panes.contains(&"file:/tags/moved/a.weapon".to_owned()));
        assert!(!panes.contains(&"file:/tags/objects/a.weapon".to_owned()));
        assert!(panes.contains(&"file:/tags/objects/b.weapon".to_owned()));
        assert_eq!(kit.open_tabs, panes);
        assert_eq!(
            kit.selected_key.as_deref(),
            Some("file:/tags/moved/a.weapon")
        );
    }

    #[test]
    fn removing_a_kit_before_the_active_one_shifts_the_selection_down() {
        // [a b *c] -> remove a -> [b *c]: the active kit moved from 2 to 1.
        assert_eq!(active_after_removal(2, 0, 2), 1);
        assert_eq!(active_after_removal(1, 0, 2), 0);
    }

    #[test]
    fn removing_a_kit_after_the_active_one_leaves_the_selection_alone() {
        // [*a b c] -> remove c -> [*a b]: still index 0.
        assert_eq!(active_after_removal(0, 2, 2), 0);
        assert_eq!(active_after_removal(1, 2, 2), 1);
    }

    #[test]
    fn removing_the_active_kit_prefers_its_left_neighbour() {
        // [a *b c] -> remove b -> [*a c].
        assert_eq!(active_after_removal(1, 1, 2), 0);
        // Removing the last kit clamps back onto the new last kit.
        assert_eq!(active_after_removal(2, 2, 2), 1);
    }

    #[test]
    fn the_selection_never_points_past_the_end() {
        // Closing the only kit leaves one fresh empty workspace behind it.
        assert_eq!(active_after_removal(0, 0, 1), 0);
        assert_eq!(active_after_removal(5, 0, 1), 0);
    }

    #[test]
    fn loading_workspace_titles_use_the_name_before_a_source_arrives() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        assert_eq!(kit_strip_label(&kit), "New workspace");
        kit.requested_path = Some(PathBuf::from("C:/kits/H3EK"));
        assert_eq!(kit_strip_label(&kit), "H3EK");
        kit.loading_label = Some("Halo 3 Editing Kit".to_owned());
        assert_eq!(kit_strip_label(&kit), "Halo 3 Editing Kit");
        kit.profile = Some(EditingKitProfileIdentity {
            id: "custom-h3".to_owned(), name: "H3 Rebalance".to_owned(),
        });
        assert_eq!(kit_strip_label(&kit), "H3 Rebalance");
        kit.release_source_load();
        assert_eq!(kit_strip_label(&kit), "New workspace");
        assert!(kit.loading_label.is_none());
    }

    #[test]
    fn an_inflight_source_reserves_an_empty_workspace() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        assert!(kit.is_empty_workspace());
        assert!(kit.can_accept_source_load());

        kit.requested_path = Some(PathBuf::from("reach"));

        assert!(kit.is_empty_workspace());
        assert!(!kit.can_accept_source_load());
    }

    #[test]
    fn releasing_a_failed_source_load_makes_the_workspace_reusable() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        kit.requested_path = Some(PathBuf::from("reach"));
        kit.profile = Some(EditingKitProfileIdentity {
            id: "reach-profile".to_owned(),
            name: "Reach".to_owned(),
        });
        kit.restore.pending_launch_tags = Some(vec![PathBuf::from("objects/example.weapon")]);

        kit.release_source_load();

        assert!(kit.can_accept_source_load());
        assert!(kit.profile.is_none());
        assert!(kit.restore.pending_launch_tags.is_none());
    }

    #[test]
    fn a_duplicate_pending_source_matches_its_reserved_workspace() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        kit.requested_path = Some(PathBuf::from("reach"));

        assert!(super::requested_path_matches(&kit, Path::new("reach")));
        assert!(!super::requested_path_matches(
            &kit,
            Path::new("campaign-evolved")
        ));
    }

    /// Picking a kit's root and then its `tags` folder (or the other way
    /// round) opens one kit, not two over the same files.
    #[test]
    fn a_kit_root_and_its_tags_folder_are_the_same_source() {
        let kit_root = PathBuf::from("Kits").join("H3EK");
        let tags = kit_root.join("tags");
        let mut loading = Kit::empty(KitId(0), Default::default());
        loading.requested_path = Some(kit_root.clone());
        assert!(super::requested_path_matches(&loading, &tags), "still loading, root picked first");
        loading.requested_path = Some(tags.clone());
        assert!(super::requested_path_matches(&loading, &kit_root), "still loading, tags picked first");

        let mut loaded = Kit::empty(KitId(1), Default::default());
        loaded.requested_path = Some(kit_root.clone());
        loaded.source = Some(LoadedSourceData {
            label: "H3EK".to_owned(),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::LooseFolder {
                root: tags.clone(),
                game: None,
                definitions_root: PathBuf::new(),
            }, Vec::new())
        });
        assert!(super::requested_path_matches(&loaded, &tags));
        assert!(super::requested_path_matches(&loaded, &kit_root));
        // Another tags folder under the same root is another kit.
        assert!(!super::requested_path_matches(&loaded, &kit_root.join("tags_alt")));
    }

    /// Two sources loaded one after another into the same kit must not share a
    /// generation, or a job stamped against the first resolves against the
    /// second.
    #[test]
    fn a_second_source_in_a_kit_never_reuses_a_generation() {
        let mut app = crate::app::Baboon::for_test();
        let ctx = egui::Context::default();
        // Single files, so loading starts no folder scan or watch.
        let source = |label: &str| LoadedSourceData {
            label: label.to_owned(),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::SingleFile { path: PathBuf::from(format!("{label}.model")) }, Vec::new())
        };
        let kit = app.model.active_kit_id();
        let mut seen = std::collections::HashSet::new();
        let mut stamps = Vec::new();
        for label in ["first", "second", "third"] {
            // Through the load handler itself, so every bump it makes counts.
            app.handle_source_loaded(kit, Ok(source(label)), None, &ctx);
            let index = app.model.kit_index(kit).expect("the kit stays open");
            let generation = app.model.kits[index].generation;
            assert!(seen.insert(generation), "generation {generation} was used before");
            stamps.push(KitStamp { kit, generation });
        }
        assert!(app.model.resolve_stamp(stamps[0]).is_none(), "a stale stamp is refused");
        assert!(app.model.resolve_stamp(stamps[2]).is_some());
    }

    /// Closing tabs drops every cache kept for them, model previews included.
    /// Three of the four close paths kept the model preview (its geometry and
    /// textures) for the rest of the session.
    #[test]
    fn closing_tabs_drops_everything_kept_for_them() {
        let mut kit = Kit::empty(KitId(0), TagNameIndex::default());
        let mut view = KitView::for_test(&kit);
        for key in ["kept", "closed"] {
            view.caches.model_previews
                .insert(key.to_owned(), crate::app::model_preview::state::PreviewTab::default());
            view.caches.bitmap_previews
                .insert(key.to_owned(), BitmapPreviewState::default());
            view.caches.shader_models.insert(
                key.to_owned(),
                crate::app::editor::ShaderModelMemo {
                    revision: crate::app::editor::DrawRevision { document: 0, edit: 0, inputs: 0 },
                    model: None,
                    failure: None,
                    embedded: Vec::new(),
                },
            );
            view.caches.grids.insert(
                key.to_owned(),
                crate::app::editor::shader::grid_forms::GridInputs { forms: Arc::default(), reads: Default::default(), number: 0 },
            );
            kit.loading_tags.insert(key.to_owned());
            view.edit_buffers
                .insert_clean(format!("{key}|name"), "x".to_owned());
        }

        KitMut::new(&mut kit, &mut view).drop_document("closed");
        assert_eq!(view.caches.model_previews.keys().collect::<Vec<_>>(), ["kept"]);
        assert_eq!(view.caches.bitmap_previews.keys().collect::<Vec<_>>(), ["kept"]);
        assert_eq!(
            view.caches.shader_models.keys().collect::<Vec<_>>(),
            ["kept"],
            "a closed shader's grid goes with it"
        );
        assert_eq!(view.caches.grids.keys().collect::<Vec<_>>(), ["kept"], "and the forms it was built from");
        assert_eq!(kit.loading_tags.iter().collect::<Vec<_>>(), ["kept"]);

        KitMut::new(&mut kit, &mut view).drop_all_documents();
        assert!(view.caches.model_previews.is_empty());
        assert!(view.caches.bitmap_previews.is_empty());
        assert!(view.caches.shader_models.is_empty());
        assert!(view.caches.grids.is_empty());
        assert!(kit.loading_tags.is_empty());
    }
}
