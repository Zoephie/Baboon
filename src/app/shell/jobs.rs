//! Applying what background work sends back: each frame takes messages off the
//! worker channel, for a few milliseconds at most, and hands every one to the
//! feature it belongs to.

use std::time::{Duration, Instant};

use super::*;
use crate::app::ui_kit::pace;

/// How long a frame may spend on messages. What is left waits for the next one.
const MESSAGE_TIME: Duration = Duration::from_millis(4);

impl WorkerMessage {
    /// Whether applying it installs the index of a kit, or frees the kit that
    /// was there: hundreds of thousands of allocations, so nothing else is
    /// applied in its frame.
    fn is_applied_alone(&self) -> bool {
        matches!(
            self,
            Self::SourceLoaded { .. }
                | Self::AllEntriesScanned { .. }
                | Self::EntryIndexRefreshed { .. }
                | Self::ReverseDependenciesBuilt { .. }
                | Self::BrowserBulkFinished { .. }
                | Self::FolderRefactorFinished { .. }
                | Self::FolderDeleteFinished { .. }
        )
    }
}

impl Baboon {
    /// Apply what workers sent, in the order it came. What does not fit in
    /// this frame is applied in the next, which is asked for.
    pub(in crate::app) fn process_worker_messages(&mut self, ctx: &egui::Context) {
        while self.apply_messages_for(MESSAGE_TIME, ctx) {
            // A test draws no next frame, so it gets everything that has come,
            // however slow its machine is.
            if !cfg!(test) {
                pace::answer(ctx);
                return;
            }
        }
    }

    /// Apply one frame's worth of messages: until `time` is up, and one that
    /// is applied alone by itself. True when one is left.
    fn apply_messages_for(&mut self, time: Duration, ctx: &egui::Context) -> bool {
        let started = Instant::now();
        let (mut is_first, mut is_full) = (true, false);
        while let Some(message) = self.next_message.take().or_else(|| self.rx.try_recv().ok()) {
            let alone = message.is_applied_alone();
            if is_full || (alone && !is_first) {
                self.next_message = Some(message);
                return true;
            }
            self.apply_worker_message(message, ctx);
            is_first = false;
            is_full = alone || started.elapsed() >= time;
        }
        false
    }

    /// Apply one worker result. Each handler drops a result whose source is
    /// stale itself.
    pub(in crate::app) fn apply_worker_message(&mut self, message: WorkerMessage, ctx: &egui::Context) {
        match message {
            WorkerMessage::BrowserBulkFinished { stamp, result } => {
                self.handle_browser_bulk_finished(stamp, result.map(|outcome| *outcome), ctx)
            }
            WorkerMessage::ScriptScenariosRead { stamp, script_key, result } => {
                self.handle_script_scenarios_read(stamp, &script_key, result, ctx)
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
            }
            WorkerMessage::RowsRead { stamp, rows, unreadable, done } => {
                self.handle_rows_read(stamp, rows, unreadable, done)
            }
            WorkerMessage::FindAllProgress {
                stamp,
                request_id,
                processed,
                total,
            } => self.handle_find_all_progress(stamp, request_id, processed, total),
            WorkerMessage::FindRunFinished { kit, id, key, occurrences, capped } => {
                self.handle_find_run_finished(kit, id, &key, occurrences, capped)
            }
            WorkerMessage::FindAllFinished {
                stamp,
                request_id,
                occurrences,
                unreadable,
                error,
            } => self.handle_find_all_finished(stamp, request_id, occurrences, unreadable, error),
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
            }
            WorkerMessage::GitReviewUpdated { kit, request, view } => {
                self.handle_git_review_updated(kit, request, view);
            }
            WorkerMessage::ChimpPackageLoaded {
                stamp,
                mount,
                package,
                result,
            } => self.handle_chimp_package_loaded(stamp, mount, &package, result.map(|loaded| *loaded)),
            WorkerMessage::TagLoaded { kit, epoch, key, result } => {
                if self.model.resolve_kit(kit).is_some_and(|index| self.model.kits[index].tag_load_epoch == epoch) {
                    self.handle_tag_loaded(kit, &key, result.map(|opened| *opened));
                }
            }
            WorkerMessage::GridFormsLoaded { stamp, key, forms, reads } => {
                self.handle_grid_forms_loaded(stamp, &key, *forms, reads, ctx)
            }
            WorkerMessage::MenuBuilt { stamp, answer } => self.handle_menu_built(stamp, *answer),
            WorkerMessage::CeSoundBound { stamp, key, binding } => {
                if self.model.resolve_stamp(stamp).is_some() {
                    self.views[stamp.kit].caches.ce_sound_bindings.insert(key, binding);
                }
            }
            WorkerMessage::DependenciesFixed { stamp, key, made_from, result } => {
                self.handle_dependencies_fixed(stamp, &key, made_from, result)
            }
            WorkerMessage::ImportScriptsFinished { stamp, key, made_from, result } => {
                self.handle_import_scripts_finished(stamp, &key, made_from, result)
            }
            WorkerMessage::ToolReloadRead(result) => self.handle_tool_reload_read(result),
            WorkerMessage::OpenTagsChecked { kit, checks } => {
                self.handle_open_tags_checked(kit, checks, ctx);
            }
            WorkerMessage::ExternalFilesChecked { kit, session, result } => {
                self.handle_external_files_checked(kit, session, result, ctx);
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
            WorkerMessage::LooseDuplicateFinished { stamp, result } => {
                self.handle_loose_duplicate_finished(stamp, result)
            }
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
            WorkerMessage::SoundExtractBuilt { stamp, result } => {
                self.handle_sound_extract_built(stamp, result)
            }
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
            } => self.handle_in_place_overwrite_finished(&job, lease, *written),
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
            }
            WorkerMessage::ContainerDumpProgress { stamp, done, total } => {
                self.handle_container_dump_progress(stamp, done, total);
            }
            WorkerMessage::ContainerDumpFinished { stamp, result } => {
                self.handle_container_dump_finished(stamp, result);
            }
            WorkerMessage::ExportFinished(result) => {
                self.handle_export_finished(result);
            }
            WorkerMessage::ChimpExportFinished { kit, result } => {
                self.handle_chimp_export_finished(kit, result);
            }
            WorkerMessage::ChimpLevelExportFinished { job, result } => {
                self.handle_chimp_level_export_finished(job, result);
            }
            WorkerMessage::PokePreflightFinished { kit, key, preflight, result } => {
                self.handle_poke_preflight(kit, &key, preflight, result);
            }
            WorkerMessage::PokeWriteFinished { kit, key, result } => {
                self.handle_poke_write(kit, &key, result);
            }
            WorkerMessage::PokeDirectFinished { kit, key, result } => {
                self.handle_poke_direct(kit, &key, result);
            }
            WorkerMessage::PokeUndoFinished { result, unapplied } => {
                self.handle_poke_undo(result, unapplied);
            }
            WorkerMessage::LooseSaveFinished { kit, key, save, result } => {
                self.handle_loose_save_finished(kit, &key, *save, result);
            }
            WorkerMessage::NewContainerWritten { purpose, output, lease, staging, built } => {
                self.handle_new_container_written(&purpose, &output, lease, &staging, built);
            }
            WorkerMessage::SaveAsFinished { kit, key, output, result } => {
                self.handle_save_as_finished(kit, &key, &output, result);
            }
            WorkerMessage::CampaignProjectCaptured { revision, path, captured } => {
                self.handle_campaign_project_captured(revision, &path, *captured)
            }
            WorkerMessage::CampaignProjectSaved {
                revision,
                path,
                fingerprint,
                result,
            } => self.handle_campaign_project_saved(revision, &path, fingerprint, result),
            WorkerMessage::FolderMergeReview(review) => {
                if let Some(state) = &mut self.tag_ops.folder_merge { state.review = Some(review); }
            }
            WorkerMessage::FolderRefactorProgress(progress) => {
                self.handle_folder_refactor_progress(progress)
            }
            WorkerMessage::FolderRefactorFinished { stamp, result } => {
                self.handle_folder_refactor_finished(stamp, result, ctx)
            }
            WorkerMessage::FolderDeleteFinished { stamp, result } => {
                self.handle_folder_delete_finished(stamp, result, ctx);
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
            WorkerMessage::ImportTagRead { kit, result } => self.handle_import_tag_read(kit, result),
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
            }
            WorkerMessage::AllEntriesScanned { stamp, result } => {
                self.handle_all_entries_scanned(stamp, result.map(|catalog| *catalog), ctx)
            }
            WorkerMessage::EntryIndexScanProgress {
                stamp,
                processed,
                total,
                matched,
            } => self.handle_entry_index_scan_progress(stamp, processed, total, matched, ctx),
            WorkerMessage::EntryIndexRefreshed { stamp, source_session, result } => {
                self.handle_entry_index_refreshed(stamp, source_session, result.map(|prepared| *prepared), ctx)
            }
            WorkerMessage::EntryIndexSaved {
                stamp,
                path,
                result,
            } => {
                self.handle_entry_index_saved(stamp, &path, result);
            }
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
    use crate::app::kits::loading::PreparedCatalog;

    /// A frame applies messages in the order they came and stops when its time
    /// is up; one that installs an index has a frame to itself.
    #[test]
    fn a_frame_applies_its_share_of_the_messages() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        let done = |text: &str| WorkerMessage::ExportFinished(Ok(text.to_owned()));
        let index = WorkerMessage::ReverseDependenciesBuilt {
            stamp: stale_stamp(&app),
            index: TagDependencies::default(),
            missing: 0,
        };
        for message in [done("first"), done("second"), index, done("third"), done("fourth")] {
            app.tx.send(message).unwrap();
        }

        let (no_time, no_limit) = (Duration::ZERO, Duration::MAX);
        assert!(app.apply_messages_for(no_limit, &ctx), "the index waits");
        assert_eq!(app.model.status, "second");
        assert!(app.apply_messages_for(no_limit, &ctx), "what came after the index waits");
        assert_eq!(app.model.status, "second");
        assert!(app.apply_messages_for(no_time, &ctx), "the time was up after one");
        assert_eq!(app.model.status, "third");
        assert!(!app.apply_messages_for(no_time, &ctx));
        assert_eq!(app.model.status, "fourth");
    }

    #[test]
    fn closing_a_kit_discards_its_queued_catalog_and_import_answer() {
        let root = crate::core::test_kits::guarded_temp_dir("queued-catalog");
        let mut app = Baboon::for_test();
        loose_kit(&mut app, root.path());
        let kit = app.model.active_kit_id();
        let stamp = app.model.kit_stamp();
        let other = app.add_kit();
        let ctx = egui::Context::default();

        let catalog = WorkerMessage::AllEntriesScanned {
            stamp,
            result: Ok(Box::new(PreparedCatalog::new(Vec::new(), &[]))),
        };
        let import = WorkerMessage::ImportTagRead {
            kit,
            result: Err(Status::error("import read failed")),
        };
        let export = WorkerMessage::ExportFinished(Ok("export landed".into()));
        for message in [export, catalog, import] {
            app.tx.send(message).unwrap();
        }

        assert!(app.apply_messages_for(Duration::MAX, &ctx), "the catalog waits for its own frame");
        app.remove_kit(kit);
        assert!(app.apply_messages_for(Duration::MAX, &ctx), "the import answer follows the catalog");
        assert!(!app.apply_messages_for(Duration::MAX, &ctx));
        assert_eq!(app.model.active_kit_id(), other);
        assert!(app.model.source().is_none());
        assert!(app.dialogs.get::<crate::app::import::ImportTagDialog>().is_none());
        assert_eq!(app.model.status, "export landed");
    }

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
            game: Some(GameId::CampaignEvolved),
            complete_scan: false,
            ..LoadedSourceData::for_test(
                TagSource::IoStoreContainerSet {
                    root: root.to_path_buf(),
                    containers: Vec::new(),
                    index: Default::default(),
                    packages: Default::default(),
                    shipped: Default::default(),
                },
                Vec::new(),
            )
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
            game: Some(GameId::Halo3),
            // Scanned, and empty: work that waits for a loose folder's full
            // entry set starts at once.
            complete_scan: true,
            ..LoadedSourceData::for_test(
                TagSource::LooseFolder {
                    root: root.to_path_buf(),
                    game: Some(GameId::Halo3),
                    definitions_root: PathBuf::new(),
                },
                Vec::new(),
            )
        });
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
        app.apply_worker_message(WorkerMessage::AllEntriesScanned { stamp, result: Ok(Box::new(PreparedCatalog::new(Vec::new(), &[]))) }, &ctx);
        assert!(app.model.kits[0].scanning_entries, "a new scan started");
        pump_until(&mut app, "the new scan", |app| !app.model.kits[0].scanning_entries);
        assert!(
            app.model.kits[0].source.as_ref().unwrap().all_entries.iter().any(|entry| entry.display_path.contains("a.weapon")),
            "and found the folder's tags"
        );
    }
}
