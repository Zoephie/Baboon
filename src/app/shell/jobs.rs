//! Applying what background work sends back: each frame drains the worker
//! channel and hands every message to the feature it belongs to.

use super::*;
use crate::app::search::FindWithin;
use std::fmt::Write as _;

impl Baboon {
    pub(in crate::app) fn process_worker_messages(&mut self, ctx: &egui::Context) {
        while let Ok(message) = self.rx.try_recv() {
            self.apply_worker_message(message, ctx);
        }
    }

    /// Apply one worker result. Handlers drop a result whose source is stale
    /// themselves; what they return about it is not used here.
    pub(in crate::app) fn apply_worker_message(&mut self, message: WorkerMessage, ctx: &egui::Context) {
        {
            let _stale = match message {
                WorkerMessage::BrowserBulkFinished { stamp, result } => {
                    self.handle_browser_bulk_finished(stamp, result.map(|outcome| *outcome), ctx)
                }
                WorkerMessage::TerminalLine(line) => self.handle_terminal_line(line),
                WorkerMessage::TerminalRunLine { run_id, line } => self.handle_terminal_run_line(run_id, line),
                WorkerMessage::TerminalLogError(error) => self.handle_terminal_log_error(error),
                WorkerMessage::TerminalDone { run_id } => self.handle_terminal_done(run_id),
                WorkerMessage::UpdateCheckFinished { silent, channel, result } => {
                    self.handle_update_check_finished(silent, channel, result)
                }
                WorkerMessage::FieldValueSearchFinished {
                    stamp,
                    request,
                    query,
                    result,
                } => self.handle_field_value_search_finished(stamp, request, &query, result),
                WorkerMessage::ScenarioPalettesRead { game, palettes } => {
                    let table = palettes.map_or(PaletteTable::Unreadable, PaletteTable::Ready);
                    self.kit_tools.kit_tool_drag.palettes.insert(game, table);
                    // A drag hovering Sapien with the mouse held still gets
                    // no event of its own to redraw the palette name with.
                    ctx.request_repaint();
                    false
                }
                WorkerMessage::FieldIndexBuilt { stamp, blobs } => {
                    self.handle_field_index_built(stamp, blobs)
                }
                WorkerMessage::FindAllProgress {
                    stamp,
                    request_id,
                    processed,
                    total,
                } => {
                    if self.model.resolve_stamp(stamp) == Some(self.model.active)
                        && self.search.find.open && self.search.find.all_requested
                        && self.search.find.within == FindWithin::AllTags && request_id == self.search.find.all_request_id
                    {
                        self.search.find.progress = Some((processed, total));
                        self.model.info(format!("Find: searching all tags… {processed}/{total}"));
                    }
                    false
                }
                WorkerMessage::FindAllFinished {
                    stamp,
                    request_id,
                    occurrences,
                    unreadable,
                    error,
                } => {
                    if self.model.resolve_stamp(stamp) == Some(self.model.active)
                        && self.search.find.open && self.search.find.all_requested
                        && self.search.find.within == FindWithin::AllTags && request_id == self.search.find.all_request_id
                    {
                        // The worker read open tags too; theirs are counted
                        // from their documents, as they are shown.
                        let parsed_tags = &self.model.kits[self.model.active].parsed_tags;
                        let open_hits = self.search.find.occurrences.iter().filter(|hit|
                            parsed_tags.contains_key(&hit.tag_key)).count();
                        let closed_hits = occurrences.iter().filter(|hit|
                            !parsed_tags.contains_key(&hit.tag_key)).count();
                        let matches = open_hits + closed_hits;
                        self.model.info(format!("Find: {matches} {}", if matches == 1 { "match" } else { "matches" }));
                        if unreadable > 0 {
                            let _ = write!(self.model.status, "; {unreadable} {} could not be read", if unreadable == 1 { "tag" } else { "tags" });
                            self.model.status.escalate(StatusKind::Warning);
                        }
                        if let Some(error) = error {
                            self.model.error(format!("Find stopped: {error}"));
                        }
                        self.search.find.all_closed_occurrences = occurrences;
                        self.search.find.searching = false;
                        self.search.find.progress = None;
                    } else if request_id == self.search.find.all_request_id {
                        // The search this Find is waiting on ended for a kit
                        // that is no longer the active one. Left as it was, Find
                        // stayed "in progress" for good and, back on that kit,
                        // its unchanged signature never started a new search.
                        self.search.find.searching = false;
                        self.search.find.progress = None;
                        self.search.find.all_signature = None;
                    }
                    false
                }
                WorkerMessage::SourceListingReady { stamp, request, results } => {
                    self.handle_source_listing_ready(stamp, request, results)
                }
                WorkerMessage::ReverseDependenciesBuilt {
                    stamp,
                    index,
                    missing,
                } => self.handle_reverse_dependencies_built(stamp, index, missing),
                WorkerMessage::ReferenceIndexProgress {
                    stamp,
                    processed,
                    total,
                } => self.handle_reference_index_progress(stamp, processed, total, ctx),
                WorkerMessage::SourceLoaded {
                    kit,
                    result,
                    recent_path,
                } => self.handle_source_loaded(kit, result.map(|data| *data), recent_path, ctx),
                WorkerMessage::ChimpMounted { stamp, mount, result } => {
                    self.handle_chimp_mounted(stamp, mount, result, &ctx.clone())
                }
                WorkerMessage::ChimpTypesIndexed { stamp, mount, index } => {
                    self.handle_chimp_types_indexed(stamp, mount, index)
                }
                WorkerMessage::ChimpReferrersScanned {
                    stamp,
                    mount,
                    package,
                    scan,
                } => self.handle_chimp_referrers_scanned(stamp, mount, &package, scan),
                WorkerMessage::ModExportBuilt { kit, request, result } => {
                    self.handle_mod_export_built(kit, request, result, ctx)
                }
                WorkerMessage::ChimpModBuilt {
                    kit,
                    output,
                    temporary,
                    written,
                    result,
                } => self.handle_chimp_mod_built(kit, &output, &temporary, &written, result, ctx),
                WorkerMessage::ChimpSourcesOverwritten {
                    kit,
                    leases,
                    containers,
                    touched,
                    written,
                    result,
                } => self.handle_chimp_sources_overwritten(
                    kit,
                    crate::app::chimp::ChimpSourcesOverwrite { leases, containers, touched, written, result },
                    ctx,
                ),
                WorkerMessage::TagCompareGit { request, update } => {
                    self.handle_tag_compare_git(request, update);
                    false
                }
                WorkerMessage::GitReviewUpdated { kit, request, view } => {
                    self.handle_git_review_updated(kit, request, view);
                    false
                }
                WorkerMessage::ChimpPackageLoaded {
                    stamp,
                    mount,
                    package,
                    result,
                } => self.handle_chimp_package_loaded(stamp, mount, &package, result.map(|loaded| *loaded)),
                WorkerMessage::TagLoaded { kit, epoch, key, result } => {
                    if self.model.resolve_kit(kit).is_some_and(|index| self.model.kits[index].tag_load_epoch == epoch) {
                        self.handle_tag_loaded(kit, &key, result.map(|loaded| *loaded));
                        false
                    } else { true }
                }
                WorkerMessage::OpenTagsChecked { kit, checks } => {
                    self.handle_open_tags_checked(kit, checks, ctx);
                    false
                }
                WorkerMessage::RefJumpOccurrences {
                    kit,
                    index,
                    key,
                    target,
                    result,
                } => self.handle_ref_jump_occurrences(kit, index, &key, &target, result),
                WorkerMessage::BitmapReimportFinished { run_id, kit, key, result } => {
                    self.handle_bitmap_reimport_finished(run_id, kit, &key, result.map(|tag| *tag));
                    false
                }
                WorkerMessage::BlamImportProgress {
                    stamp,
                    kind,
                    message,
                } => self.handle_blam_import_progress(stamp, kind, message),
                WorkerMessage::BlamImportFinished {
                    stamp,
                    outcomes,
                    created,
                } => self.handle_blam_import_finished(stamp, &outcomes, created),
                WorkerMessage::ContainerDuplicateFinished {
                    stamp,
                    lease,
                    result,
                } => self.handle_container_duplicate_finished(stamp, lease, result.map(|done| *done), ctx),
                WorkerMessage::ContainerRenameFinished {
                    stamp,
                    lease,
                    result,
                } => self.handle_container_rename_finished(stamp, lease, result, ctx),
                WorkerMessage::ModReviewDiffed {
                    kit,
                    identity,
                    digest,
                    diff,
                } => self.handle_mod_review_diffed(kit, identity, digest, *diff),
                WorkerMessage::ModReviewShippedChecked { kit, results } => {
                    self.handle_mod_review_shipped_checked(kit, results)
                }
                WorkerMessage::InPlaceOverwriteFinished {
                    job,
                    lease,
                    written,
                } => self.handle_in_place_overwrite_finished(&job, lease, written),
                WorkerMessage::ContainerDeleteFinished {
                    stamp,
                    lease,
                    result,
                } => self.handle_container_delete_finished(stamp, lease, result, ctx),
                WorkerMessage::ChimpLevelProgress {
                    kit,
                    job,
                    phase,
                    done,
                    total,
                } => {
                    self.handle_chimp_level_progress(kit, job, phase, done, total);
                    false
                }
                WorkerMessage::ContainerDumpProgress { stamp, done, total } => {
                    self.handle_container_dump_progress(stamp, done, total);
                    false
                }
                WorkerMessage::ContainerDumpFinished { stamp, result } => {
                    self.handle_container_dump_finished(stamp, result);
                    false
                }
                WorkerMessage::ExportFinished(result) => {
                    self.handle_export_finished(result);
                    false
                }
                WorkerMessage::ChimpExportFinished { kit, result } => {
                    self.handle_chimp_export_finished(kit, result);
                    false
                }
                WorkerMessage::ChimpLevelExportFinished { job, result } => {
                    self.handle_chimp_level_export_finished(job, result);
                    false
                }
                WorkerMessage::PokePreflightFinished { kit, key, preflight, result } => {
                    self.handle_poke_preflight(kit, &key, preflight, result);
                    false
                }
                WorkerMessage::PokeWriteFinished { kit, key, result } => {
                    self.handle_poke_write(kit, &key, result);
                    false
                }
                WorkerMessage::PokeDirectFinished { kit, key, result } => {
                    self.handle_poke_direct(kit, &key, result);
                    false
                }
                WorkerMessage::PokeUndoFinished { result, unapplied } => {
                    self.handle_poke_undo(result, unapplied);
                    false
                }
                WorkerMessage::CampaignProjectSaved {
                    revision,
                    path,
                    fingerprint,
                    result,
                } => self.handle_campaign_project_saved(revision, &path, fingerprint, result),
                WorkerMessage::FolderMergeReview(review) => {
                    if let Some(state) = &mut self.tag_ops.folder_merge { state.review = Some(review); }
                    false
                }
                WorkerMessage::FolderRefactorProgress(progress) => {
                    self.handle_folder_refactor_progress(&progress)
                }
                WorkerMessage::FolderRefactorFinished { stamp, result } => {
                    self.handle_folder_refactor_finished(stamp, result, ctx)
                }
                WorkerMessage::FolderDeleteFinished { stamp, result } => {
                    self.handle_folder_delete_finished(stamp, result, ctx);
                    false
                }
                WorkerMessage::FolderConversionProgress(progress) => {
                    self.handle_folder_conversion_progress(progress)
                }
                WorkerMessage::CacheImportProgress(progress) => {
                    self.handle_cache_import_progress(progress)
                }
                WorkerMessage::CacheImportFinished { stamp, result } => {
                    self.handle_cache_import_finished(stamp, result, ctx)
                }
                WorkerMessage::CacheImportConflicts { stamp, conflicts } => {
                    self.handle_cache_import_conflicts(stamp, conflicts)
                }
                WorkerMessage::ImportSourceResolved { input, result } => {
                    self.handle_import_source_resolved(input, result, ctx)
                }
                WorkerMessage::CopyImportChecked { key, result } => {
                    self.handle_copy_import_checked(&key, result)
                }
                WorkerMessage::ConversionStaged { key, result } => {
                    self.handle_conversion_staged(key, result)
                }
                WorkerMessage::ConversionIncluded { key, result } => {
                    self.handle_conversion_included(&key, result)
                }
                WorkerMessage::PortedDependenciesFixed(done) => {
                    self.handle_ported_dependencies_fixed(done, ctx)
                }
                WorkerMessage::CopyImportFinished(result) => {
                    self.handle_copy_import_finished(result, ctx)
                }
                WorkerMessage::ImportUndone(result) => {
                    self.handle_import_undone(result, ctx);
                    true
                }
                WorkerMessage::UnitWeaponsListed {
                    stamp,
                    key,
                    geometry_id,
                    listed,
                } => self.handle_unit_weapons_listed(stamp, &key, geometry_id, listed),
                WorkerMessage::ModelTexturesResolved {
                    stamp,
                    key,
                    textures_id,
                    game_shaders,
                    textures,
                } => self.handle_model_textures_resolved(
                    stamp,
                    &key,
                    textures_id,
                    game_shaders,
                    textures,
                ),
                WorkerMessage::MaterialsResolved { stamp, key, textures_id, document, drawn, textures } => {
                    self.handle_materials_resolved(stamp, &key, textures_id, document, drawn, textures)
                }
                WorkerMessage::BitmapThumbnailDecoded { stamp, key, result, modified } => {
                    self.handle_thumbnail_ready::<Bitmaps>(stamp, key, result, modified, ctx)
                }
                WorkerMessage::ModelThumbnailRendered { stamp, key, result, modified } => {
                    self.handle_thumbnail_ready::<Models>(stamp, key, result, modified, ctx)
                }
                WorkerMessage::ModelPreviewLoaded {
                    stamp,
                    key,
                    request_id,
                    result,
                } => self.handle_model_preview_loaded(stamp, &key, request_id, result.map(|data| *data)),
                WorkerMessage::ModelOverlaysBuilt {
                    stamp,
                    key,
                    geometry_id,
                    notes,
                    merged,
                } => self.handle_model_overlays_built(
                    stamp,
                    &key,
                    geometry_id,
                    notes,
                    merged.map(|merged| *merged),
                ),
                WorkerMessage::ModelAnimationsListed { stamp, key, geometry_id, result } => {
                    self.handle_model_animations_listed(stamp, &key, geometry_id, result)
                }
                WorkerMessage::ModelAnimationDecoded {
                    stamp,
                    key,
                    geometry_id,
                    animation_index,
                    result,
                } => self.handle_model_animation_decoded(stamp, &key, geometry_id, animation_index, result),
                WorkerMessage::AllEntriesScanned { stamp, result } => {
                    self.handle_all_entries_scanned(stamp, result, ctx)
                }
                WorkerMessage::FolderExtractablesLoaded {
                    stamp,
                    rel_path,
                    label,
                    result,
                } => self.handle_folder_extractables_loaded(stamp, &rel_path, &label, result),
                WorkerMessage::EntryIndexScanProgress {
                    stamp,
                    processed,
                    total,
                    matched,
                } => self.handle_entry_index_scan_progress(stamp, processed, total, matched, ctx),
                WorkerMessage::EntryIndexRefreshed { stamp, result } => {
                    self.handle_entry_index_refreshed(stamp, result, ctx)
                }
                WorkerMessage::EntryIndexSaved {
                    stamp,
                    path,
                    result,
                } => {
                    self.handle_entry_index_saved(stamp, &path, result);
                    false
                }
            };
        }
    }
}

#[cfg(test)]
mod tests {
    //! A background job that panics must still settle what the UI marked as in
    //! flight. Each test makes the job panic before it does any work (see
    //! `with_panicking_workers`) and checks the state it would have left stuck
    //! when it was a bare `thread::spawn`, which sent nothing.

    use super::*;
    use crate::app::import::TagImportDialog;
    use crate::app::chimp::ChimpMount;

    /// Every loader reserves the kit for the path it is loading; the reservation
    /// is what reads as "starting up" and what a second open of the same path
    /// switches to. A loader that panicked used to keep it forever.
    #[test]
    fn a_source_load_that_panics_releases_its_kit() {
        let folder = crate::core::test_kits::unique_temp_dir("panicking-load");
        let file = folder.join("rifle.weapon");
        type Begin = fn(&mut Baboon, PathBuf, &egui::Context);
        let loaders: [(&str, Begin, PathBuf); 5] = [
            ("single tag", Baboon::begin_load_single_path, file),
            // The folder load keeps its context by value: it moves it into the worker.
            ("folder", |app, path, ctx| app.begin_load_folder_path(path, ctx.clone()), folder.clone()),
            ("monolithic cache", Baboon::begin_load_monolithic_path, folder.join("blob_index.dat")),
            ("container", Baboon::begin_load_iostore_container_path, folder.join("a.utoc")),
            ("container set", |app, path, ctx| {
                app.begin_load_iostore_container_set_path(path.clone(), &path, ctx)
            }, folder.join("Paks")),
        ];
        for (loader, begin, path) in loaders {
            let mut app = Baboon::for_test();
            let ctx = egui::Context::default();
            with_panicking_workers(|| begin(&mut app, path.clone(), &ctx.clone()));
            assert!(app.model.kits[0].requested_path.is_some(), "{loader}: reserved");

            assert!(apply_next_worker_message(&mut app), "{loader}: the load answered");
            assert_eq!(app.model.kits[0].requested_path, None, "{loader}: the kit is free again");
            assert!(app.model.status.text().contains("crashed"), "{loader}: {}", app.model.status);
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    fn campaign_evolved_source(root: &Path) -> LoadedSourceData {
        LoadedSourceData {
            label: "Campaign Evolved".to_owned(),
            source: TagSource::IoStoreContainerSet {
                root: root.to_path_buf(),
                containers: Vec::new(),
                index: Default::default(),
                packages: Default::default(),
                shipped: Default::default(),
            },
            names: TagNameIndex::default(),
            game: Some(GameId::CampaignEvolved),
            entries: Vec::new().into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new().into(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        }
    }

    /// A mount still `Loading` refuses every container write, so a mount that
    /// panicked locked the containers for the session.
    #[test]
    fn a_chimp_mount_that_panics_does_not_stay_loading() {
        let mut app = Baboon::for_test();
        app.model.prefs.enable_chimp = true;
        app.install_loaded_source(campaign_evolved_source(Path::new("/no/such/Paks")));
        let ctx = egui::Context::default();
        with_panicking_workers(|| app.begin_chimp_mount(0, &ctx.clone()));
        assert!(matches!(app.model.kits[0].chimp.mount, ChimpMount::Loading));

        assert!(apply_next_worker_message(&mut app), "the mount answered");
        assert!(
            matches!(app.model.kits[0].chimp.mount, ChimpMount::Failed(_)),
            "the mount settled as failed"
        );
    }

    fn loose_kit(app: &mut Baboon, root: &Path) {
        app.install_loaded_source(LoadedSourceData {
            label: "kit".to_owned(),
            source: TagSource::LooseFolder {
                root: root.to_path_buf(),
                game: Some(GameId::Halo3),
                definitions_root: PathBuf::new(),
            },
            names: TagNameIndex::default(),
            game: Some(GameId::Halo3),
            entries: Vec::new().into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new().into(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            // Scanned, and empty: work that waits for a loose folder's full
            // entry set (the field index) starts at once.
            complete_scan: true,
            chosen_kit_layout: None,
        });
    }

    /// A building index is never started again, so a build that panicked left
    /// field-value search without its index for the session.
    #[test]
    fn a_field_index_build_that_panics_stops_building() {
        let root = crate::core::test_kits::unique_temp_dir("panicking-field-index");
        let mut app = Baboon::for_test();
        loose_kit(&mut app, &root);
        let ctx = egui::Context::default();
        with_panicking_workers(|| app.begin_build_field_index(&ctx.clone()));
        assert!(app.model.kits[0].field_index.is_building());

        assert!(apply_next_worker_message(&mut app), "the build answered");
        let _ = std::fs::remove_dir_all(&root);
        assert!(!app.model.kits[0].field_index.is_building());
        assert!(app.model.status.text().contains("crashed"), "{}", app.model.status);
    }

    /// While it resolves its source the import dialog spins and repaints every
    /// frame; a resolve that panicked left it doing so for good.
    #[test]
    fn an_import_source_check_that_panics_stops_spinning() {
        let root = crate::core::test_kits::unique_temp_dir("panicking-import");
        std::fs::create_dir_all(root.join("tags")).unwrap();
        let mut app = Baboon::for_test();
        loose_kit(&mut app, &root.join("tags"));
        app.open_port_tags_dialog(None);
        let dialog = app
            .dialogs
            .get_mut::<TagImportDialog>()
            .expect("the dialog opened");
        dialog.source_input = root.join("elsewhere").display().to_string();
        let ctx = egui::Context::default();
        with_panicking_workers(|| app.resolve_import_source(&ctx));
        assert!(app.dialogs.get::<TagImportDialog>().unwrap().resolving);

        assert!(apply_next_worker_message(&mut app), "the check answered");
        let dialog = app.dialogs.get::<TagImportDialog>().unwrap();
        let _ = std::fs::remove_dir_all(&root);
        assert!(!dialog.resolving, "no longer spinning");
        assert!(dialog.error.as_deref().is_some_and(|error| error.contains("crashed")));
    }

    /// A palette table still `Loading` gates nothing and is never asked for
    /// again, so a read that panicked left Sapien drops ungated for the session.
    #[test]
    fn a_palette_read_that_panics_is_unreadable_not_loading() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        with_panicking_workers(|| app.scenario_palettes_for_game(GameId::Halo3, &ctx).is_none());
        assert!(matches!(
            app.kit_tools.kit_tool_drag.palettes.get(&GameId::Halo3),
            Some(PaletteTable::Loading)
        ));

        assert!(apply_next_worker_message(&mut app), "the read answered");
        assert!(matches!(
            app.kit_tools.kit_tool_drag.palettes.get(&GameId::Halo3),
            Some(PaletteTable::Unreadable)
        ));
    }

    /// A job whose result arrives after its kit's generation moved must also
    /// settle what it marked: the handlers used to drop the stale result before
    /// clearing their marker, which then stayed set for the session.
    fn stale_stamp(app: &Baboon) -> KitStamp {
        let kit = &app.model.kits[0];
        KitStamp { kit: kit.id, generation: kit.generation.wrapping_sub(1) }
    }

    #[test]
    fn a_stale_blam_import_frees_the_import_button() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        let kit = app.model.kits[0].id;
        app.views[kit].blam.running = true;
        let stamp = stale_stamp(&app);
        app.apply_worker_message(
            WorkerMessage::BlamImportFinished { stamp, outcomes: Vec::new(), created: Vec::new() },
            &ctx,
        );
        assert!(!app.views[kit].blam.running);
    }

    #[test]
    fn a_stale_field_index_build_lets_the_index_build_again() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        let stamp = stale_stamp(&app);
        app.model.kits[0].field_index.mark_building(stamp.generation);
        app.apply_worker_message(WorkerMessage::FieldIndexBuilt { stamp, blobs: Ok(Vec::new()) }, &ctx);
        assert!(!app.model.kits[0].field_index.is_building());
    }

    #[test]
    fn a_stale_folder_load_ends_the_scan() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        app.model.kits[0].scanning_entries = true;
        let stamp = stale_stamp(&app);
        app.apply_worker_message(
            WorkerMessage::FolderExtractablesLoaded {
                stamp,
                rel_path: PathBuf::from("weapons"),
                label: "weapons".to_owned(),
                result: Ok(Vec::new()),
            },
            &ctx,
        );
        assert!(!app.model.kits[0].scanning_entries);
    }

    /// A full scan made stale -- by Refresh pressed while it ran -- ends, and
    /// scans the folder again as it stands, since whatever asked for it still
    /// needs it.
    #[test]
    fn a_stale_full_scan_scans_again() {
        use crate::app::loose_fixture::*;
        let kit = LooseKit::new("stale-scan", "haloce_mcc");
        kit.write_classic_ce("weapons/a", "weapon");
        let mut app = app();
        kit.install(&mut app);
        let ctx = ctx();
        app.model.kits[0].scanning_entries = true;
        let stamp = stale_stamp(&app);
        app.apply_worker_message(WorkerMessage::AllEntriesScanned { stamp, result: Ok(Vec::new()) }, &ctx);
        assert!(app.model.kits[0].scanning_entries, "a new scan started");
        pump_until(&mut app, "the new scan", |app| !app.model.kits[0].scanning_entries);
        assert!(
            app.model.kits[0].source.as_ref().unwrap().all_entries.iter().any(|entry| entry.display_path.contains("a.weapon")),
            "and found the folder's tags"
        );
    }
}
