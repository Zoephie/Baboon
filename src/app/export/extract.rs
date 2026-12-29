//! Starting each extraction and export as a background job: raw tags, bitmaps
//! and their source images, sounds, geometry, animations, import info, shader
//! sources, scripts, JSON, reference dumps, and whole containers or folders of
//! them.

use super::*;
use crate::app::audio::ClipSource;
use crate::app::documents::saving::entries_for_keys;
use crate::core::document::ContentStamp;
use crate::core::source::ce_audio::{self, CeSounds};
use blam_sim::tag_files::TagKit;
use blam_tags_definitions::runtime::TagReference;

impl Baboon {
    /// Write the whole tree of tags this one pulls in to a text file.
    ///
    /// Runs on the UI thread, unlike the JSON dump beside it: that one re-parses
    /// the tag from disk, while this reads an index already in memory and a walk
    /// over it costs microseconds. Cloning the index onto a worker would be the
    /// expensive half of the job.
    pub(in crate::app) fn begin_dump_tag_references(&mut self, key: &str, _ctx: egui::Context) {
        let Some(source) = self.model.source() else {
            self.model.warning("No tag source is loaded");
            return;
        };
        let Some(index) = source.reverse_dependencies.as_ref() else {
            self.model.warning("Build the reference index first — Tools ▸ Build/Rebuild Reference Index");
            return;
        };
        let Some(root) = self.model.entry_for_key(key).cloned() else {
            self.model.warning("That tag is no longer in the source");
            return;
        };
        // Asked first: the lookup below walks the whole entry set, which is
        // wasted on a Cancel.
        let default_name = format!("{}-references.txt", tag_file_stem(&root));
        let Some(output) = rfd::FileDialog::new()
            .set_title("Dump Tag References")
            .add_filter("Text file", &["txt"])
            .set_file_name(&default_name)
            .save_file()
        else {
            return;
        };
        // Built once over the whole entry set, borrowing rather than cloning
        // each entry. `children_of_entry` rebuilds this per call, which is
        // fine for one hop and quadratic inside a recursion.
        let mut by_dependency_key: HashMap<String, &TagEntry> = HashMap::new();
        for entry in source.full_entry_set() {
            let rel = dependency_entry_reference_path(entry, self.model.names());
            by_dependency_key
                .entry(crate::core::source::tag_dependency_key(entry.group_tag, &rel))
                .or_insert(entry);
        }
        let report = tag_reference_tree_text(index, &by_dependency_key, &root);
        self.model.set_status(match fs::write(&output, report) {
            Ok(()) => Status::info(format!("Wrote {}", output.display())),
            Err(error) => Status::error(format!("Could not write {}: {error}", output.display())),
        });
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_export_json(&mut self, key: &str, ctx: &egui::Context) {
        self.spawn_entry_export(
            key,
            |entry| Picker::SaveFile { title: "Dump Tag JSON", name: format!("{}.json", tag_file_stem(entry)) },
            |entry| format!("Dumping JSON for {}", entry.display_path),
            ctx,
            move |source, entry, output| {
                export_tag_json(source, entry, output).map_err(|e| e.to_string())
            },
        );
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_export_loaded_folder_json(
        &mut self,
        keys: &[String],
        ctx: &egui::Context,
    ) {
        self.spawn_folder_export(
            keys,
            "No loaded tags found in folder",
            "Dump Folder JSON",
            |count| format!("Dumping {count} loaded tag(s) to JSON"),
            ctx,
            move |source, entries, output| {
                export_tag_json_entries(source, entries, output).map_err(|e| e.to_string())
            },
        );
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_export_loose_folder_json(
        &mut self,
        rel_path: PathBuf,
        label: &str,
        ctx: &egui::Context,
    ) {
        let Some(source_data) = self.model.source() else {
            return;
        };
        if !source_data.source.is_loose_folder() {
            return;
        }
        let source = source_data.source.clone();
        let names = source_data.names.clone();
        let Some(output) = rfd::FileDialog::new()
            .set_title("Dump Folder JSON")
            .pick_folder()
        else {
            return;
        };
        self.model.info(format!("Dumping JSON for folder {label}"));
        let tx = self.tx.clone();
        spawn_export(&tx, ctx, move || {
            export_loose_folder_json(&source, &rel_path, &names, &output)
                .map_err(|e| e.to_string())
        });
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_extract_raw(&mut self, key: &str, ctx: &egui::Context) {
        self.spawn_entry_export(
            key,
            |entry| Picker::SaveFile { title: "Extract Raw Tag", name: tag_file_name(entry) },
            |entry| format!("Extracting raw tag {}", entry.display_path),
            ctx,
            move |source, entry, output| {
                extract_raw_tag(source, entry, output).map_err(|e| e.to_string())
            },
        );
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_extract_bitmap(&mut self, key: &str, ctx: &egui::Context) {
        self.spawn_entry_export(
            key,
            |_| Picker::Folder { title: "Extract Bitmap Images" },
            |entry| format!("Extracting bitmap {}", entry.display_path),
            ctx,
            move |source, entry, output| {
                extract_bitmap_images(source, entry, output).map_err(|e| e.to_string())
            },
        );
    }

    /// Recovers the color plates of `keys` into a folder the user picks,
    /// starting from the active kit's data folder. A `folder` extract keeps
    /// each tag's folder under it; a single tag lands in it directly.
    pub(in crate::app) fn begin_extract_bitmap_sources(
        &mut self,
        keys: &[String],
        folder: bool,
        ctx: &egui::Context,
    ) {
        let Some(source_data) = self.model.source() else {
            return;
        };
        let entries = entries_for_keys(source_data, keys);
        if entries.is_empty() {
            self.model.warning("No bitmap tags found");
            return;
        }
        let source = source_data.source.clone();
        let mut dialog = rfd::FileDialog::new().set_title("Extract Bitmap Source");
        if let Some(layout) = self.model.kit_layout_for(self.model.active) {
            dialog = dialog.set_directory(layout.data);
        }
        let Some(output) = dialog.pick_folder() else {
            return;
        };
        self.model.info(match entries.as_slice() {
            [entry] if !folder => format!("Extracting bitmap source for {}", entry.display_path),
            entries => format!("Extracting {} bitmap source(s)", entries.len()),
        });
        let tx = self.tx.clone();
        spawn_export(&tx, ctx, move || {
            match entries.as_slice() {
                [entry] if !folder => extract_bitmap_source(&source, entry, &output),
                entries => extract_bitmap_sources(&source, entries, &output),
            }
            .map_err(|e| e.to_string())
        });
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_extract_bitmap_folder(&mut self, keys: &[String], ctx: &egui::Context) {
        self.spawn_folder_export(
            keys,
            "No bitmap tags found in folder",
            "Extract All Bitmaps",
            |count| format!("Extracting {count} bitmap tag(s)"),
            ctx,
            move |source, entries, output| {
                extract_bitmap_entries(source, entries, output).map_err(|e| e.to_string())
            },
        );
    }

    /// Extract one or more browser-selected `.sound` tags without opening
    /// them. Loose kits retain the sound pane's automatic `data[_lang]` layout;
    /// container sounds have no editing-kit data root and therefore retain
    /// their existing folder picker behavior.
    pub(in crate::app) fn begin_extract_sounds(&mut self, keys: &[String], all_languages: bool, ctx: &egui::Context) {
        let entries: Vec<TagEntry> = keys
            .iter()
            .filter_map(|key| self.model.entry_for_key(key).cloned())
            .filter(|entry| crate::app::editor::is_sound_group(entry.group_tag))
            .collect();
        if entries.is_empty() {
            self.model.warning("No loaded sound tags found");
            return;
        }

        // Every selected tag is read to find its audio: on a worker, so a
        // large selection doesn't hold the frame.
        let stamp = self.model.kit_stamp();
        let selected_language = self.audio.language.clone();
        let crashed = move |panic: String| WorkerMessage::SoundExtractBuilt {
            stamp,
            result: Err(Status::error(format!("Could not read the sound tags: {panic}"))),
        };
        let source = self.model.source().map(|source| source.source.clone());
        match source {
            Some(TagSource::LooseFolder { .. }) => {
                let layout = self.model.kit_layout_for(self.model.active);
                let (Some(layout), Some(tags)) = (layout, self.saved_tags(self.model.active)) else {
                    self.model.error("Could not resolve the editing kit's data folder");
                    return;
                };
                self.model.info(format!("Reading {} sound tag(s)", entries.len()));
                spawn_worker(
                    &self.tx,
                    ctx,
                    move || WorkerMessage::SoundExtractBuilt {
                        stamp,
                        result: loose_sound_extract_request(
                            &tags,
                            &entries,
                            &layout,
                            selected_language.as_deref(),
                            all_languages,
                        ),
                    },
                    crashed,
                );
            }
            Some(source @ TagSource::IoStoreContainerSet { .. }) => {
                let Some(base) = rfd::FileDialog::new()
                    .set_title(if all_languages {
                        "Extract Sound Tags (All Available Languages)"
                    } else {
                        "Extract Sound Tags"
                    })
                    .pick_folder()
                else {
                    return;
                };
                self.model.info(format!("Reading {} sound tag(s)", entries.len()));
                spawn_worker(
                    &self.tx,
                    ctx,
                    move || WorkerMessage::SoundExtractBuilt {
                        stamp,
                        result: ce_sound_extract_request(
                            &source,
                            &entries,
                            &base,
                            selected_language.as_deref(),
                            all_languages,
                        ),
                    },
                    crashed,
                );
            }
            _ => {
                self.model.warning("Sound extraction requires an editing-kit or container source");
            }
        }
    }

    /// A worker's sound extract request, queued for the audio layer if its
    /// kit is still the one it was read from; its status otherwise.
    pub(in crate::app) fn handle_sound_extract_built(
        &mut self,
        stamp: KitStamp,
        result: Result<crate::app::export::sound_extract::ExtractRequest, Status>,
    ) {
        if self.model.resolve_stamp(stamp).is_none() {
            return;
        }
        match result {
            Ok(request) => self.export.pending_sound_extract = Some(request),
            Err(status) => self.model.set_status(status),
        }
    }

    /// Asks where to put every shipped tag in the mounted containers, then
    /// raises the confirmation that says what that costs.
    ///
    /// Expert-only, and re-checked here rather than trusting the menu: this is
    /// the one action in the application that writes tens of thousands of files
    /// in one go, and it should not be reachable by a stale request. The folder-
    /// scoped twin below carries no such gate, because it is bounded and aimed.
    pub(in crate::app) fn begin_extract_all_container_tags(&mut self, _ctx: egui::Context) {
        if !self.model.prefs.expert_mode {
            self.model.warning("Extracting all tags requires Expert mode");
            return;
        }
        self.raise_container_dump_confirm(ContainerDumpScope::AllShipped, "Extract All Tags");
    }

    /// Asks where to put the shipped tags beneath one browser folder.
    ///
    /// The keys are the ones collected when the menu was drawn, so what runs is
    /// what the count in the menu promised.
    pub(in crate::app) fn begin_extract_container_folder_tags(&mut self, label: String, keys: Vec<String>) {
        self.raise_container_dump_confirm(
            ContainerDumpScope::Folder { label, keys },
            "Extract Folder Tags",
        );
    }

    /// The shared front half of both extractions: refuse to stack a second run,
    /// require a container mount, count what the scope actually covers, pick a
    /// destination, and keep that destination out of the game's own Paks folder.
    pub(in crate::app) fn raise_container_dump_confirm(&mut self, scope: ContainerDumpScope, dialog_title: &str) {
        if self.export.container_dump_job.is_some() {
            self.model.warning("An extraction is already running");
            return;
        }
        let Some(source_data) = self.model.source() else {
            return;
        };
        let TagSource::IoStoreContainerSet { root, .. } = &source_data.source else {
            self.model.warning("Extracting tags needs a Campaign Evolved container");
            return;
        };
        let root = root.clone();
        // A container mount enumerates every tag up front, so this is the whole
        // set — there is no background scan to wait on first.
        let total = container_dump_entries(&source_data.entries, &scope).len();
        if total == 0 {
            self.model.warning(match &scope {
                ContainerDumpScope::AllShipped => {
                    "This workspace has no container tags to extract".to_owned()
                }
                ContainerDumpScope::Folder { label, .. } => {
                    format!("{label} has no shipped tags to extract")
                }
            });
            return;
        }
        let Some(output) = rfd::FileDialog::new().set_title(dialog_title).pick_folder() else {
            return;
        };
        // Files landing in the game's own Paks folder would be found by the next
        // mount and are a nuisance to unpick by hand.
        if crate::core::tag_key::path_within(&output, &root) {
            self.model.warning(format!(
                "Choose a folder outside {} — extracting into the game's own Paks folder would \
                 leave the extracted tags beside its containers",
                root.display()
            ));
            return;
        }
        self.dialogs.open(ContainerDumpConfirm {
            kit: self.model.active_kit_id(),
            output,
            total,
            scope,
        });
    }

    /// Runs the confirmed extraction on a worker thread.
    pub(in crate::app) fn start_container_dump(
        &mut self,
        kit: KitId,
        output: PathBuf,
        scope: &ContainerDumpScope,
        ctx: &egui::Context,
    ) {
        if self.export.container_dump_job.is_some() {
            self.model.warning("An extraction is already running");
            return;
        }
        let Some(index) = self.model.kit_index(kit) else {
            return;
        };
        let Some(source_data) = self.model.kits[index].source.as_ref() else {
            return;
        };
        // Cloning the source is cheap: the mounted archives are behind `Arc`, so
        // this shares them rather than re-mapping the containers.
        let source = source_data.source.clone();
        // The scope's captured keys (or every shipped tag), resolved against
        // the entries as they stand now: the user can edit the workspace while
        // a modeless confirm is up, and a tag gone since must not be read.
        let entries: Vec<TagEntry> = container_dump_entries(&source_data.entries, scope)
            .into_iter()
            .cloned()
            .collect();
        let total = entries.len();
        if total == 0 {
            self.model.warning(match &scope {
                ContainerDumpScope::AllShipped => {
                    "This workspace has no container tags to extract".to_owned()
                }
                ContainerDumpScope::Folder { label, .. } => {
                    format!("{label} has no shipped tags to extract")
                }
            });
            return;
        }
        let stamp = KitStamp {
            kit,
            generation: self.model.kits[index].generation,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.export.container_dump_job = Some(ContainerDumpJob {
            kit,
            output: output.clone(),
            done: 0,
            total,
            started: std::time::Instant::now(),
            cancel: cancel.clone(),
        });
        self.model.info(format!("Extracting {total} tag(s) to {}", output.display()));
        let tx = self.tx.clone();
        let worker_ctx = ctx.clone();
        spawn_worker(&self.tx, ctx, move || {
            let progress_tx = tx.clone();
            let progress_ctx = worker_ctx;
            let progress = move |done: usize, total: usize| {
                let _ =
                    progress_tx.send(WorkerMessage::ContainerDumpProgress { stamp, done, total });
                crate::app::ui_kit::pace::answer(&progress_ctx);
            };
            // This reads memory-mapped `.ucas` partitions across several
            // threads; a panic reading one tag is that tag's failure, and one
            // anywhere else ends the job, not the application.
            let result = dump_shipped_container_tags(&source, &entries, &output, &cancel, &progress)
                .map_err(|error| error.to_string());
            WorkerMessage::ContainerDumpFinished { stamp, result }
        }, move |_| WorkerMessage::ContainerDumpFinished {
            stamp,
            result: Err("Tag extraction worker crashed".to_owned()),
        });
    }

    /// Open the window that asks which game's tools a geometry or animation
    /// extraction is for, defaulting to the active kit's game.
    pub(in crate::app) fn prompt_extract_target(&mut self, key: String, kind: ExtractKind) {
        let Some(entry) = self.model.entry_for_key(&key) else {
            return;
        };
        let display_path = entry.display_path.clone();
        let source = self.model.source_game().map_or(blam_tags::game::Game::Halo3, GameId::generation);
        self.dialogs.open(ExtractTargetPrompt {
            kit: self.model.kits[self.model.active].id,
            key,
            display_path,
            kind,
            source,
            target: source,
        });
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_extract_geometry(
        &mut self,
        key: &str,
        target: blam_tags::game::Game,
        ctx: &egui::Context,
    ) {
        self.spawn_entry_export(
            key,
            |_| Picker::Folder { title: "Extract Geometry" },
            |entry| format!("Extracting geometry from {}", entry.display_path),
            ctx,
            move |source, entry, output| {
                extract_geometry_for_entry(source, entry, output, target)
                    .map_err(|e| e.to_string())
            },
        );
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_extract_import_info(&mut self, key: &str, ctx: &egui::Context) {
        self.spawn_entry_export(
            key,
            |_| Picker::Folder { title: "Extract Import Info" },
            |entry| format!("Extracting import info from {}", entry.display_path),
            ctx,
            move |source, entry, output| {
                let is_model = entry.group_tag == u32::from_be_bytes(*b"hlmt");
                if is_model {
                    extract_import_info_for_model_entry(source, entry, output)
                } else {
                    extract_import_info_for_entry(source, entry, output)
                }
                .map_err(|e| e.to_string())
            },
        );
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_extract_animation(
        &mut self,
        key: &str,
        target: blam_tags::game::Game,
        ctx: &egui::Context,
    ) {
        self.spawn_entry_export(
            key,
            |_| Picker::Folder { title: "Extract Animations" },
            |entry| format!("Extracting animations from {}", entry.display_path),
            ctx,
            move |source, entry, output| {
                extract_animations_for_entry(source, entry, output, target)
                    .map_err(|e| e.to_string())
            },
        );
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_extract_material_shader_sources(
        &mut self,
        key: &str,
        ctx: &egui::Context,
    ) {
        self.spawn_entry_export(
            key,
            |_| Picker::Folder { title: "Extract Source Shaders" },
            |entry| format!("Extracting source shaders from {}", entry.display_path),
            ctx,
            move |source, entry, output| {
                extract_material_shader_sources(source, entry, output)
                    .map_err(|e| e.to_string())
            },
        );
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_extract_material_shader_source_folder(
        &mut self,
        keys: &[String],
        ctx: &egui::Context,
    ) {
        self.spawn_folder_export(
            keys,
            "No material shaders found in folder",
            "Extract Material Shader Sources",
            |count| format!("Extracting source shaders from {count} material shader(s)"),
            ctx,
            move |source, entries, output| {
                extract_material_shader_source_entries(source, entries, output).map_err(|e| e.to_string())
            },
        );
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_extract_scenario_scripts(&mut self, key: &str, ctx: &egui::Context) {
        if !self.model.active_game_is_campaign_evolved() {
            self.model.warning("Script extraction is only available for Campaign Evolved");
            return;
        }
        self.spawn_entry_export(
            key,
            |_| Picker::Folder { title: "Extract Scripts" },
            |entry| format!("Extracting scripts from {}", entry.display_path),
            ctx,
            move |source, entry, output| {
                extract_scenario_scripts(source, entry, output).map_err(|e| e.to_string())
            },
        );
    }

    /// Replace a scenario's `source files` block from a folder of `.hsc` files.
    ///
    /// The tag is left **modified, not saved**, so the change goes through the
    /// same review and save path as any other edit, and one Undo takes it back.
    /// A tag that is not open yet is opened first, as from the browser; the
    /// folder is read into a copy of it on a worker
    /// ([`Self::handle_import_scripts_finished`] takes the result).
    pub(in crate::app) fn import_scenario_scripts(&mut self, key: &str) {
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        if !self.model.active_game_is_campaign_evolved() {
            self.model.warning("Script import is only available for Campaign Evolved");
            return;
        }
        let Some(group_tag) = self.model.entry_for_key(key).map(|entry| entry.group_tag) else {
            self.model.warning("Tag is no longer in the browser");
            return;
        };
        if !is_scenario_group(group_tag) {
            self.model.warning("Script import is only available for scenario tags");
            return;
        }
        let Some(folder) = rfd::FileDialog::new()
            .set_title("Import Scripts")
            .pick_folder()
        else {
            return;
        };

        let kit = &self.model.kits[self.model.active];
        let (kit_id, source_session) = (kit.id, kit.source_session);
        if !kit.parsed_tags.contains_key(key) {
            let ctx = self.egui_ctx.clone();
            self.select_entry(key.to_owned(), &ctx);
        }
        let scenario = key.to_owned();
        self.dialogs.open(OnceOpened::new(kit_id, source_session, key.to_owned(), "import scripts", move |cx, index| {
            start_scripts_import(cx, index, scenario, folder);
        }));
    }

    /// Applies `WorkerMessage::ImportScriptsFinished`: the scenario with its
    /// new scripts takes the place of the state it was made from, as one undo
    /// step. An edit made while the folder was read wins.
    pub(in crate::app) fn handle_import_scripts_finished(
        &mut self,
        stamp: KitStamp,
        key: &str,
        made_from: ContentStamp,
        result: Result<(Arc<TagFile>, String), String>,
    ) {
        // By the kit alone: `made_from` names one opened document, so a result
        // cannot land in another, and a kit indexed again meanwhile is no
        // reason to lose the import.
        let Some(index) = self.model.resolve_kit(stamp.kit) else {
            return;
        };
        let (tag, message) = match result {
            Ok(imported) => imported,
            Err(error) => {
                self.model.error(format!("Could not import scripts: {error}"));
                return;
            }
        };
        if self.views[stamp.kit].edit_buffers.has_changed_prefix(&format!("{key}|")) {
            self.model.warning("Could not import scripts: finish the tag's current edit first");
            return;
        }
        let Some(document) = self.model.kits[index].parsed_tags.get_mut(key) else {
            self.model.error("Could not import scripts: the tag is no longer open");
            return;
        };
        match document.replace_with(made_from, tag, "Import scripts") {
            Ok(committed) => {
                let unsaved = document.dirty.is_set();
                self.kit_and_view(index).open_tag_pane(key);
                self.model.kits[index].selected_key = Some(key.to_owned());
                self.commit_documents(index, vec![(key.to_owned(), committed)]);
                self.model.info(if unsaved { format!("{message} (unsaved)") } else { message });
            }
            Err(moved) => self.model.error(format!("Could not import scripts: {moved}")),
        }
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_extract_hlsl_include_source(&mut self, key: &str, ctx: &egui::Context) {
        self.spawn_entry_export(
            key,
            |_| Picker::Folder { title: "Extract HLSL Include" },
            |entry| format!("Extracting HLSL include from {}", entry.display_path),
            ctx,
            move |source, entry, output| {
                extract_hlsl_include_source(source, entry, output).map_err(|e| e.to_string())
            },
        );
    }

    /// Starts potentially expensive source or export work off the UI thread.
    /// The worker owns cloned inputs and reports status without mutating UI state.
    pub(in crate::app) fn begin_extract_hlsl_include_folder(
        &mut self,
        keys: &[String],
        ctx: &egui::Context,
    ) {
        self.spawn_folder_export(
            keys,
            "No HLSL includes found in folder",
            "Extract HLSL Includes",
            |count| format!("Extracting {count} HLSL include(s)"),
            ctx,
            move |source, entries, output| {
                extract_hlsl_include_entries(source, entries, output).map_err(|e| e.to_string())
            },
        );
    }
}

/// Where a single-tag export asks to write: a file it suggests a name for, or
/// a folder.
enum Picker {
    SaveFile { title: &'static str, name: String },
    Folder { title: &'static str },
}

impl Picker {
    /// Ask the user; `None` when they cancel.
    fn pick(self) -> Option<PathBuf> {
        match self {
            Picker::SaveFile { title, name } => rfd::FileDialog::new()
                .set_title(title)
                .set_file_name(&name)
                .save_file(),
            Picker::Folder { title } => rfd::FileDialog::new().set_title(title).pick_folder(),
        }
    }
}

impl Baboon {
    /// Export the tag at `key`: ask where with `picker`, say `status`, then run
    /// `job` off the UI thread with its own copies of the source and entry.
    fn spawn_entry_export(
        &mut self,
        key: &str,
        picker: impl FnOnce(&TagEntry) -> Picker,
        status: impl FnOnce(&TagEntry) -> String,
        ctx: &egui::Context,
        job: impl FnOnce(&TagSource, &TagEntry, &Path) -> Result<String, String> + Send + 'static,
    ) {
        let Some((source, entry)) = self.model.export_context(key) else {
            return;
        };
        let Some(output) = picker(&entry).pick() else {
            return;
        };
        self.model.info(status(&entry));
        let tx = self.tx.clone();
        spawn_export(&tx, ctx, move || job(&source, &entry, &output));
    }

    /// [`Self::spawn_entry_export`] for the tags at `keys` (a folder in the
    /// browser): warn with `empty` when none survive, ask for a folder titled
    /// `title`, say `status` with the count, then run `job` over them off the
    /// UI thread.
    fn spawn_folder_export(
        &mut self,
        keys: &[String],
        empty: &'static str,
        title: &'static str,
        status: impl FnOnce(usize) -> String,
        ctx: &egui::Context,
        job: impl FnOnce(&TagSource, &[TagEntry], &Path) -> Result<String, String> + Send + 'static,
    ) {
        let Some(source_data) = self.model.source() else {
            return;
        };
        let entries = entries_for_keys(source_data, keys);
        if entries.is_empty() {
            self.model.warning(empty);
            return;
        }
        let source = source_data.source.clone();
        let Some(output) = (Picker::Folder { title }).pick() else {
            return;
        };
        self.model.info(status(entries.len()));
        let tx = self.tx.clone();
        spawn_export(&tx, ctx, move || job(&source, &entries, &output));
    }
}

/// Build the scenario at `key` with the scripts of `folder` on a worker, from
/// the document as it stands now.
fn start_scripts_import(cx: &Ctx, index: usize, key: String, folder: PathBuf) {
    let kit = &cx.model.kits[index];
    let Some(document) = kit.parsed_tags.get(&key) else {
        return;
    };
    let stamp = KitStamp { kit: kit.id, generation: kit.generation };
    let (tag, made_from) = document.share();
    let panic_key = key.clone();
    cx.set_status(Status::info(format!("Importing scripts from {}", folder.display())));
    cx.spawn(
        move || {
            // A copy that shares every block the import leaves alone.
            let mut tag = TagFile::clone(&tag);
            let result = replace_scenario_scripts(&mut tag, &folder)
                .map(|message| (Arc::new(tag), message))
                .map_err(|error| format!("{error:#}"));
            WorkerMessage::ImportScriptsFinished { stamp, key, made_from, result }
        },
        move |panic| WorkerMessage::ImportScriptsFinished { stamp, key: panic_key, made_from, result: Err(panic) },
    );
}

type OnDocumentOpened = Box<dyn FnOnce(&Ctx, usize)>;

/// Something to do with a tag's document once a worker has read it. It draws
/// nothing: the status line shows the read, and why one failed, which drops
/// what waited.
pub(super) struct OnceOpened {
    kit: KitId,
    /// The source `key` is from: another one loaded meanwhile may have another
    /// tag of that name.
    source_session: u64,
    key: String,
    /// What waits. Asked for again on the same tag, it takes the place of the
    /// one waiting.
    what: &'static str,
    then: Option<OnDocumentOpened>,
}

impl OnceOpened {
    /// Run `then`, with the index of the kit, when the document at `key` is
    /// there: in the next frame if it is open already.
    pub(super) fn new(
        kit: KitId,
        source_session: u64,
        key: String,
        what: &'static str,
        then: impl FnOnce(&Ctx, usize) + 'static,
    ) -> Self {
        Self { kit, source_session, key, what, then: Some(Box::new(then)) }
    }
}

impl Dialog for OnceOpened {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let Some(index) = cx.model.resolve_kit(self.kit) else {
            return false;
        };
        let kit = &cx.model.kits[index];
        if kit.source_session != self.source_session {
            return false;
        }
        if kit.parsed_tags.contains_key(&self.key) {
            if let Some(then) = self.then.take() {
                then(cx, index);
            }
            return false;
        }
        kit.loading_tags.contains(&self.key)
    }

    fn instance(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (self.kit, &self.key, self.what).hash(&mut hasher);
        hasher.finish()
    }
}

/// The entries an extraction covers, resolved by one function so the count shown
/// in the confirmation and the set handed to the worker cannot disagree.
///
/// `Container` is the only location with a shipped payload to read, so both
/// scopes filter on it — a folder holding nothing but tags authored this session
/// resolves to empty here rather than starting a run that writes no files.
///
/// Borrows rather than clones: the confirmation only needs to count, and cloning
/// twelve thousand entries to call `.len()` on them is a waste the user pays for
/// in the gap between picking a folder and seeing the dialog.
pub(in crate::app) fn container_dump_entries<'a>(
    entries: &'a [TagEntry],
    scope: &ContainerDumpScope,
) -> Vec<&'a TagEntry> {
    let wanted = match scope {
        ContainerDumpScope::AllShipped => None,
        ContainerDumpScope::Folder { keys, .. } => {
            Some(keys.iter().map(String::as_str).collect::<HashSet<_>>())
        }
    };
    entries
        .iter()
        .filter(|entry| matches!(entry.location, TagEntryLocation::Container { .. }))
        .filter(|entry| {
            wanted
                .as_ref()
                .is_none_or(|keys| keys.contains(entry.key.as_str()))
        })
        .collect()
}

impl Model {
    pub(in crate::app) fn export_context(&self, key: &str) -> Option<(TagSource, TagEntry)> {
        let source = self.source()?.source.clone();
        let entry = self.entry_for_key(key)?.clone();
        Some((source, entry))
    }
}

/// The extract request for the loose sound tags `entries`, each read through
/// `tags` for the audio it lists: run on a worker. A status saying why
/// when nothing can be extracted; the label counts the tags that could not
/// be read when some could.
pub(in crate::app) fn loose_sound_extract_request(
    tags: &TagKit,
    entries: &[TagEntry],
    layout: &KitLayout,
    language: Option<&str>,
    all_languages: bool,
) -> Result<ExtractRequest, Status> {
    let mut items = Vec::new();
    let mut read_errors = 0usize;
    for entry in entries {
        let TagEntryLocation::LooseFile(file) = &entry.location else { continue };
        let sound = TagReference { group: Some(entry.group_tag), path: loose_reference_path(entry, file, layout) };
        match crate::app::editor::browser_sound_extract_items(tags, &sound, layout, language, all_languages) {
            Ok(found) => items.extend(found),
            Err(_) => read_errors += 1,
        }
    }
    if items.is_empty() {
        return Err(if read_errors > 0 {
            Status::error(format!("Could not read {read_errors} sound tag(s)"))
        } else {
            Status::warning("The selected sound tags contain no extractable audio")
        });
    }
    let count = entries.len();
    let mut label = if all_languages {
        format!("{count} sound tag(s), all available languages")
    } else {
        format!("{count} sound tag(s)")
    };
    // Some tags extracting does not make the rest readable: say how many
    // were left out.
    if read_errors > 0 {
        let _ = write!(label, " \u{b7} {read_errors} could not be read");
    }
    Ok(ExtractRequest { items, label, ..Default::default() })
}

/// How other tags refer to the loose tag `entry`, whose file is `file`:
/// spelled as on disk, since the folders of what is extracted from it are
/// made from this path.
fn loose_reference_path(entry: &TagEntry, file: &Path, layout: &KitLayout) -> String {
    if let Some(name) = crate::app::browser::entry_group_folder_name(entry) {
        return name.to_owned();
    }
    let path = crate::core::tag_key::rel_within(file, &layout.tags).unwrap_or_else(|| entry.display_path.clone());
    let extension = entry.group_name.as_deref().or_else(|| group_tag_to_extension(entry.group_tag));
    extension
        .and_then(|extension| path.strip_suffix(extension)?.strip_suffix('.'))
        .unwrap_or_else(|| tag_path::without_extension(&path))
        .to_owned()
}

/// The extract request for the Campaign Evolved sound tags `entries` of
/// `source`, everything each binds going under `base`: run on a worker, since
/// finding what a tag binds walks its packages. A status saying why when
/// nothing is bound.
fn ce_sound_extract_request(
    source: &TagSource,
    entries: &[TagEntry],
    base: &Path,
    selected_language: Option<&str>,
    all_languages: bool,
) -> Result<ExtractRequest, Status> {
    let nothing_bound = || Status::warning("The selected sound tags have no audio bound");
    let sounds = CeSounds::of(source).ok_or_else(nothing_bound)?;
    let multiple = entries.len() > 1;
    let mut items = Vec::new();
    for entry in entries {
        let TagEntryLocation::Container { rel_path, .. } = &entry.location else { continue };
        let Some(package) = ce_audio::tag_package_for_rel_path(rel_path) else { continue };
        let Some(path) = entry_reference_path(source, entry) else { continue };
        let tag = TagReference { group: Some(entry.group_tag), path };
        let binding = ce_audio::resolve_sound_binding(&sounds, &package);
        let languages = if all_languages {
            binding.languages()
        } else {
            vec![binding.language_to_show(selected_language)]
        };
        let tag_base = if multiple { base.join(ce_sound_folder(&entry.display_path)) } else { base.to_path_buf() };
        for language in languages {
            let language_base =
                if all_languages { tag_base.join(sanitize_component(&language)) } else { tag_base.clone() };
            // Where the recording stands among those of its language is how the
            // extractor finds it again.
            let shown: Arc<str> = Arc::from(language.as_str());
            items.extend(binding.media_for_language(&language).into_iter().enumerate().map(|(row, media)| ExtractItem {
                out_path: language_base.join(format!("{}.wav", sanitize_component(&media.display_name()))),
                source: ExtractSource::Clip(ClipSource::CampaignEvolved {
                    sounds: sounds.clone(),
                    tag: tag.clone(),
                    language: Some(shown.clone()),
                    row,
                }),
            }));
        }
    }
    if items.is_empty() {
        return Err(nothing_bound());
    }
    Ok(ExtractRequest { items, label: format!("{} sound tag(s)", entries.len()), ..Default::default() })
}

/// The folder a Campaign Evolved sound's files go in, under the extract's own.
///
/// Container display paths use `\` and never came from a file system, so they
/// are split the way the container dump splits them: a `..` or a drive would
/// otherwise reach outside the folder the user picked, and on macOS and Linux
/// the whole path would be one folder name. A path with nothing usable left
/// becomes one sanitized name.
fn ce_sound_folder(display_path: &str) -> PathBuf {
    blam_tags::paths::contained_path(display_path)
        .map(|relative| relative.with_extension(""))
        .unwrap_or_else(|_| PathBuf::from(sanitize_component(display_path)))
}

#[cfg(test)]
mod tests {
    //! Right-click → Extract tags to folder, on a Campaign Evolved container.
    //!
    //! The narrow-scope twin of File → Extract All Tags to Folder. It shares that
    //! action's worker, progress bar and cancel, so the only thing that is actually
    //! new is *which* entries reach the worker — which is what these gates cover.
    //!
    //! Both halves are tested against a case where the answers differ. A folder
    //! scope that quietly resolved to every tag in the workspace would still pass a
    //! test whose fixture only holds one folder, so every fixture here holds two.

    use super::*;

    /// Extract Sounds reads the selected loose tags on a worker through
    /// `loose_sound_extract_request`: a tag that can't be read is counted in
    /// the status, and a selection with nothing readable queues nothing.
    #[test]
    fn a_sound_extract_with_nothing_readable_says_why() {
        let root = crate::core::test_kits::unique_temp_dir("sound-extract-unreadable");
        let tags = root.join("tags");
        std::fs::create_dir_all(&tags).unwrap();
        let missing = tags.join("missing.sound");
        let source = TagSource::LooseFolder {
            root: tags.clone(),
            game: Some(GameId::Halo3),
            definitions_root: locate_definitions_root(),
        };
        let entry = TagEntry {
            key: "file:missing.sound".to_owned(),
            display_path: "missing.sound".to_owned(),
            group_tag: u32::from_be_bytes(*b"snd!"),
            group_name: Some("sound".into()),
            location: TagEntryLocation::LooseFile(missing),
        };
        let layout = crate::core::source::KitLayout::from_tags_folder(&tags).unwrap();
        let kit = crate::core::source::store::tag_kit(&source, &locate_definitions_root());
        let build = |entries: &[TagEntry]| loose_sound_extract_request(&kit, entries, &layout, None, false);
        let unreadable = build(std::slice::from_ref(&entry)).err().expect("nothing to extract");
        assert_eq!(unreadable.text(), "Could not read 1 sound tag(s)");
        let empty = build(&[]).err().expect("nothing to extract");
        assert_eq!(empty.text(), "The selected sound tags contain no extractable audio");
        let _ = std::fs::remove_dir_all(root);
    }

    /// A sound is asked for by its path in the tags folder, letters as on
    /// disk and only the group's own extension gone.
    #[test]
    fn a_loose_sound_is_named_by_its_file() {
        let layout = KitLayout::from_tags_folder(Path::new("/kit/tags")).unwrap();
        let mut entry = container_entry("shown");
        entry.group_name = Some("sound".into());
        let file = layout.tags.join("Sound").join("rifle_1.5.sound");
        assert_eq!(loose_reference_path(&entry, &file, &layout), r"Sound\rifle_1.5");
    }

    /// An import is one undo step of its own, and one made from a state the
    /// document has left since changes nothing.
    #[test]
    fn importing_scripts_is_one_undo_step() {
        let mut app = Baboon::for_test();
        let key = "file:a10.scenario";
        let tag = TagFile::new(crate::core::test_kits::test_definition_path("haloce_evolved/scenario.json")).unwrap();
        app.model.kits[0].parsed_tags.insert(key.to_owned(), TagDocument::clean(tag));
        let folder = crate::core::test_kits::unique_temp_dir("import-scripts-step");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a10.hsc"), "(script foo)").unwrap();

        let (before, made_from) = app.model.kits[0].parsed_tags[key].share();
        let mut imported = TagFile::clone(&before);
        let message = replace_scenario_scripts(&mut imported, &folder).unwrap();
        let stamp = app.model.kit_stamp();
        let scripts = |document: &TagDocument| crate::core::script_tags::scenario_source_files(document.tag()).unwrap().len();
        app.handle_import_scripts_finished(stamp, key, made_from, Ok((Arc::new(imported), message.clone())));

        let document = &app.model.kits[0].parsed_tags[key];
        assert!(document.dirty.is_set() && document.journal.can_undo());
        assert_eq!(scripts(document), 1);
        assert_eq!(app.model.status.text(), format!("{message} (unsaved)"));

        app.handle_import_scripts_finished(stamp, key, made_from, Ok((before, "stale replacement".to_owned())));
        assert_eq!(app.model.status.text(), "Could not import scripts: the tag was edited in the meantime");

        let document = app.model.kits[0].parsed_tags.get_mut(key).unwrap();
        assert_eq!(scripts(document), 1, "a stale replacement changed the document");
        let parse = |bytes: &[u8]| TagFile::read_from_bytes(bytes).map_err(|error| error.to_string());
        let _ = document.step(false, parse).unwrap().unwrap();
        assert!(!document.journal.can_undo(), "one step takes all of it back");
        assert_eq!(scripts(document), 0);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_ce_sound_folder_splits_its_path_and_stays_inside_the_extract() {
        assert_eq!(
            ce_sound_folder(r"sound\weapons\rifle_1.5.sound"),
            Path::new("sound").join("weapons").join("rifle_1.5")
        );
        let escaped = ce_sound_folder(r"..\..\outside.sound");
        assert!(escaped.components().all(|part| matches!(part, std::path::Component::Normal(_))), "{}", escaped.display());
    }

    /// A mounted container tag, as the browser would have indexed it.
    fn container_entry(path: &str) -> TagEntry {
        TagEntry {
            key: format!("ublock:pakchunk0:{path}"),
            display_path: format!("{path}.bitmap"),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: Some("bitmap".into()),
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: format!("Tags/{path}-bitmap.ubulk"),
            },
        }
    }

    /// A tag authored this session: in the tree, but with no shipped payload behind
    /// it to read back out of the container.
    fn new_container_entry(path: &str) -> TagEntry {
        TagEntry {
            key: format!("ublock:new:{path}"),
            display_path: format!("{path}.bitmap"),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: Some("bitmap".into()),
            location: TagEntryLocation::NewContainer {
                template: NewContainerTemplate::Derived {
                    group: "bitmap".to_owned(),
                },
                package: format!("/Game/Tags/{path}"),
                group_tag: u32::from_be_bytes(*b"bitm"),
            },
        }
    }

    fn keys_of(entries: &[TagEntry]) -> Vec<String> {
        entries.iter().map(|entry| entry.key.clone()).collect()
    }

    fn extracted_paths(entries: &[TagEntry], scope: &ContainerDumpScope) -> Vec<String> {
        container_dump_entries(entries, scope)
            .iter()
            .map(|entry| entry.display_path.clone())
            .collect()
    }

    fn folder(label: &str, keys: Vec<String>) -> ContainerDumpScope {
        ContainerDumpScope::Folder {
            label: label.to_owned(),
            keys,
        }
    }

    /// The point of the feature. The workspace holds two folders, so a scope that
    /// ignored its keys and fell through to "everything" would fail here rather
    /// than agreeing by accident.
    #[test]
    fn a_folder_scope_extracts_only_that_folder() {
        let entries = vec![
            container_entry("objects/characters/elite/elite"),
            container_entry("objects/characters/elite/elite_helmet"),
            container_entry("objects/vehicles/ghost/ghost"),
        ];
        let elite = keys_of(&entries[..2]);

        assert_eq!(
            extracted_paths(&entries, &folder("objects/characters/elite", elite)),
            vec![
                "objects/characters/elite/elite.bitmap",
                "objects/characters/elite/elite_helmet.bitmap",
            ],
        );
        // The same fixture, unscoped, reaches the third tag — so the assertion
        // above is a restriction and not a description of the whole workspace.
        assert_eq!(
            extracted_paths(&entries, &ContainerDumpScope::AllShipped).len(),
            3,
        );
    }

    /// The count in the menu label and the set handed to the worker come from the
    /// same filter, so a folder holding an unsaved tag cannot promise a file that
    /// never gets written. `dump_shipped_container_tags` skips such an entry
    /// silently, which is exactly the kind of gap a count would paper over.
    #[test]
    fn a_tag_authored_this_session_is_not_extracted() {
        let entries = vec![
            container_entry("objects/characters/elite/elite"),
            new_container_entry("objects/characters/elite/elite_custom"),
        ];
        let both = keys_of(&entries);

        assert_eq!(
            extracted_paths(&entries, &folder("objects/characters/elite", both)),
            vec!["objects/characters/elite/elite.bitmap"],
        );
    }

    /// A folder whose every tag was authored this session resolves to nothing, and
    /// the caller turns that into a status message instead of starting a run that
    /// writes no files.
    #[test]
    fn a_folder_of_only_unsaved_tags_resolves_to_nothing() {
        let entries = vec![new_container_entry("objects/mine/thing")];
        let keys = keys_of(&entries);

        assert!(container_dump_entries(&entries, &folder("objects/mine", keys)).is_empty());
    }

    /// Keys are matched against the entries actually present, so a key for a tag
    /// that has since been deleted drops out rather than aborting the run. The
    /// captured scope outlives the frame that built it, and the workspace can move
    /// under it.
    #[test]
    fn a_key_with_no_surviving_entry_is_dropped() {
        let entries = vec![container_entry("objects/characters/elite/elite")];
        let mut keys = keys_of(&entries);
        keys.push("ublock:pakchunk0:objects/characters/elite/deleted".to_owned());

        assert_eq!(
            extracted_paths(&entries, &folder("objects/characters/elite", keys)),
            vec!["objects/characters/elite/elite.bitmap"],
        );
    }

    /// A browser folder node holding `entry_indices`, with `children` beneath it.
    fn node(label: &str, entry_indices: &[usize], children: Vec<TagTreeNode>) -> TagTreeNode {
        TagTreeNode {
            label: label.to_owned(),
            rel_path: std::path::PathBuf::from(label),
            children,
            children_loaded: true,
            entries: entry_indices.to_vec(),
            entries_loaded: true,
            pending: false,
        }
    }

    /// The other half of the honest count. `collect_container_tag_keys` is what the
    /// menu label counts; `container_dump_entries` is what the worker writes. If the
    /// collector let an authored tag through, the label would promise a file that
    /// the run then silently skips — the count would be wrong even though every
    /// application-side gate above still passed.
    #[test]
    fn the_menu_count_excludes_a_tag_authored_this_session() {
        let entries = vec![
            container_entry("objects/characters/elite/elite"),
            new_container_entry("objects/characters/elite/elite_custom"),
        ];
        let folder = node("objects/characters/elite", &[0, 1], Vec::new());

        let collected = crate::app::browser::collect_container_tag_keys(&folder, &entries);
        assert_eq!(collected, vec![entries[0].key.clone()]);
        // The count the menu shows and the set the worker writes agree, which is the
        // property the two functions exist to keep.
        assert_eq!(
            collected.len(),
            container_dump_entries(&entries, &folder_scope_of(&collected)).len(),
        );
    }

    /// Subfolders are included, so right-clicking `objects` covers everything under
    /// it rather than only the tags sitting directly in it.
    #[test]
    fn the_menu_count_descends_into_subfolders() {
        let entries = vec![
            container_entry("objects/loose"),
            container_entry("objects/characters/elite/elite"),
            container_entry("objects/characters/elite/elite_helmet"),
        ];
        let tree = node(
            "objects",
            &[0],
            vec![node(
                "objects/characters",
                &[],
                vec![node("objects/characters/elite", &[1, 2], Vec::new())],
            )],
        );

        assert_eq!(
            crate::app::browser::collect_container_tag_keys(&tree, &entries).len(),
            3,
        );
    }

    fn folder_scope_of(keys: &[String]) -> ContainerDumpScope {
        folder("objects/characters/elite", keys.to_vec())
    }

    /// The all-shipped scope is unchanged by the folder work: it still covers every
    /// container entry and still excludes authored ones.
    #[test]
    fn the_all_shipped_scope_still_covers_every_container_tag() {
        let entries = vec![
            container_entry("objects/characters/elite/elite"),
            container_entry("objects/vehicles/ghost/ghost"),
            new_container_entry("objects/mine/thing"),
        ];

        assert_eq!(
            extracted_paths(&entries, &ContainerDumpScope::AllShipped),
            vec![
                "objects/characters/elite/elite.bitmap",
                "objects/vehicles/ghost/ghost.bitmap",
            ],
        );
    }
}
