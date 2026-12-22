//! Chimp saving: the save and discard dialogs, rebuilding dirty packages and writing mods.
//! It owns getting edited packages onto disk; editing and extracting belong elsewhere.

use super::*;
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ChimpSaveMode {
    #[default]
    ExportMod,
    OverwriteSources,
}

pub(in crate::app) struct ChimpSaveDialog {
    /// The workspace whose modified packages it saves.
    pub(super) kit: KitId,
    mode: ChimpSaveMode,
    name: String,
    folder: PathBuf,
    overwrite_acknowledged: bool,
    pending_close_action: Option<PendingCloseAction>,
}

pub(in crate::app) enum ChimpSaveAction {
    Export(PathBuf),
    Overwrite,
}

impl Baboon {

    pub(in crate::app) fn open_chimp_save_dialog(&mut self, kit_index: usize) {
        self.open_chimp_save_dialog_with_pending(kit_index, None);
    }

    pub(super) fn open_chimp_save_dialog_for_close(
        &mut self,
        kit_index: usize,
        action: PendingCloseAction,
    ) -> bool {
        self.open_chimp_save_dialog_with_pending(kit_index, Some(action))
    }

    /// Open the save dialog without the modified packages it normally
    /// requires, for tests that draw it.
    #[cfg(test)]
    pub(in crate::app) fn open_chimp_save_dialog_for_test(&mut self, kit_index: usize) {
        self.dialogs.open(ChimpSaveDialog {
            kit: self.model.kits[kit_index].id,
            mode: ChimpSaveMode::ExportMod,
            name: "ChimpMod".to_owned(),
            folder: PathBuf::from("/no/such/Paks"),
            overwrite_acknowledged: false,
            pending_close_action: None,
        });
    }

    fn open_chimp_save_dialog_with_pending(
        &mut self,
        kit_index: usize,
        pending_close_action: Option<PendingCloseAction>,
    ) -> bool {
        let dirty = self.model.kits[kit_index]
            .chimp
            .documents
            .values()
            .filter(|document| document.dirty)
            .count();
        if dirty == 0 {
            self.model.warning("Chimp has no modified packages to save");
            return false;
        }
        // Already open for this kit (Ctrl+S or the pane's button again while
        // it is up): kept, with what the user typed and the close it may be
        // carrying. A fresh one would replace it and drop both.
        let kit = self.model.kits[kit_index].id;
        if let Some(mut open) = self.dialogs.close_where::<ChimpSaveDialog>(|dialog| dialog.kit == kit) {
            if pending_close_action.is_some() {
                open.pending_close_action = pending_close_action;
            }
            self.dialogs.open(open);
            return true;
        }
        let Some(folder) = self.model.chimp_default_output_folder(kit_index) else {
            self.model.warning("Chimp does not have a Paks output folder");
            return false;
        };
        self.dialogs.open(ChimpSaveDialog {
            kit: self.model.kits[kit_index].id,
            mode: ChimpSaveMode::ExportMod,
            name: "ChimpMod".to_owned(),
            folder,
            overwrite_acknowledged: false,
            pending_close_action,
        });
        true
    }

    /// The discard prompt's Save: open the save dialog for its close, or put
    /// the prompt back saying why not.
    pub(super) fn save_chimp_before_close(&mut self, prompt: ChimpDiscardPrompt) {
        let ChimpDiscardPrompt {
            kit,
            packages,
            pending_action,
            ..
        } = prompt;
        let (Some(index), Some(action)) = (self.model.resolve_kit(kit), pending_action) else {
            return;
        };
        if !self.open_chimp_save_dialog_for_close(index, action.clone()) {
            self.dialogs.open(ChimpDiscardPrompt {
                kit,
                packages,
                pending_action: Some(action),
                error: Some(self.model.status.text().to_owned()),
            });
        }
    }

    /// The discard prompt's Discard: restore its packages and run its close,
    /// or put the prompt back saying why not.
    pub(super) fn discard_chimp_for_prompt(
        &mut self,
        prompt: ChimpDiscardPrompt,
        ctx: &egui::Context,
    ) {
        let Some(index) = self.model.resolve_kit(prompt.kit) else {
            return;
        };
        match self.discard_chimp_packages(index, &prompt.packages) {
            Ok(count) => {
                self.focus_kit(index);
                self.model.info(format!("Discarded {count} modified Chimp package(s)"));
                if let Some(action) = prompt.pending_action {
                    self.request_close_action(action, ctx);
                }
            }
            Err(error) => {
                self.dialogs.open(ChimpDiscardPrompt {
                    error: Some(error),
                    ..prompt
                });
            }
        }
    }

    /// Act on the save dialog's choice for a kit.
    pub(super) fn save_chimp_changes(
        &mut self,
        kit: KitId,
        action: ChimpSaveAction,
        pending_close_action: Option<PendingCloseAction>,
        ctx: &egui::Context,
    ) {
        let Some(kit_index) = self.model.kit_index(kit) else {
            return;
        };
        match action {
            ChimpSaveAction::Export(output) => {
                let folder = output.parent().map(Path::to_path_buf);
                let action = ChimpSaveAction::Export(output);
                if self.begin_chimp_write(kit_index, action, pending_close_action.clone(), ctx) {
                    // Remembered once the build is under way: an export that
                    // was refused before it started used to replace the
                    // folder chosen in Settings all the same.
                    self.model.prefs.chimp_output_dir = folder;
                } else if let Some(action) = pending_close_action {
                    let reason = self.model.status.text().to_owned();
                    self.finish_chimp_close_after_save(kit_index, action, Some(reason), ctx);
                }
            }
            // Guarded here as well as in the dialog: this is the one action in
            // the app that edits the installed game's own containers, and it
            // should not be reachable by any route expert mode has not opened.
            ChimpSaveAction::Overwrite if !self.model.prefs.expert_mode => {
                self.model.warning("Overwriting the game's own PAKs needs expert mode — save this as a mod \
                     instead");
            }
            ChimpSaveAction::Overwrite => {
                let action = ChimpSaveAction::Overwrite;
                if !self.begin_chimp_write(kit_index, action, pending_close_action.clone(), ctx)
                    && let Some(action) = pending_close_action
                {
                    let reason = self.model.status.text().to_owned();
                    self.finish_chimp_close_after_save(kit_index, action, Some(reason), ctx);
                }
            }
        }
    }

    /// Run the close a save was for, or ask again about what is still
    /// modified. `failure` is why the save did not happen, `None` when it
    /// did: the prompt then says the packages left were edited while it ran,
    /// rather than showing the save's own success line as an error.
    fn finish_chimp_close_after_save(
        &mut self,
        kit_index: usize,
        action: PendingCloseAction,
        failure: Option<String>,
        ctx: &egui::Context,
    ) {
        let packages = self.model.chimp_dirty_packages(kit_index);
        if packages.is_empty() {
            self.request_close_action(action, ctx);
        } else {
            let reason = failure.unwrap_or_else(|| {
                format!(
                    "{} package(s) changed while saving and are still modified",
                    packages.len()
                )
            });
            self.open_chimp_discard_prompt(kit_index, packages, Some(action), Some(reason));
        }
    }

    /// Start a Chimp save. Returns false when nothing was started, in which
    /// case a pending close is the caller's to settle now; otherwise it is
    /// kept with the write and settled when the write finishes.
    ///
    /// The packages are rebuilt here, because the documents live on this
    /// thread. The container work — building and re-reading a mod container,
    /// or appending to the game's own — runs on a worker.
    fn begin_chimp_write(
        &mut self,
        kit_index: usize,
        action: ChimpSaveAction,
        pending_close: Option<PendingCloseAction>,
        ctx: &egui::Context,
    ) -> bool {
        let kit = self.model.kits[kit_index].id;
        if self.chimp.chimp_writes.contains_key(&kit) {
            self.model.warning("A Chimp save is already running");
            return false;
        }
        let ChimpMount::Ready(world) = &self.model.kits[kit_index].chimp.mount else {
            // Said, not only refused: a close waiting on this save shows the
            // status as its reason, and would otherwise show whatever was last
            // there.
            self.model.error("Chimp is not mounted, so its packages cannot be saved");
            return false;
        };
        let world = world.clone();
        let rebuilt = match self.model.rebuild_dirty_chimp_documents(kit_index, &world) {
            Ok(rebuilt) => rebuilt,
            Err(error) => {
                self.model.error(error);
                return false;
            }
        };
        if rebuilt.is_empty() {
            self.model.warning("Chimp has no modified packages to save");
            return false;
        }
        match action {
            ChimpSaveAction::Export(output) => {
                if let Some(parent) = output.parent()
                    && let Err(error) = fs::create_dir_all(parent)
                {
                    self.model.error(format!("Could not create {}: {error}", parent.display()));
                    return false;
                }
                self.model.info(format!("Building {}…", output.display()));
                // Staged under the output's own file name: the writer stamps
                // CityHash64 of the file stem into the container as its id.
                let temporary = staging_utoc_for(&output);
                let panic_output = output.clone();
                let panic_temporary = temporary.clone();
                spawn_worker(
                    &self.tx,
                    ctx,
                    move || {
                        let result = temporary
                            .parent()
                            .map_or(Ok(()), fs::create_dir_all)
                            .map_err(|error| error.to_string())
                            .and_then(|()| build_chimp_mod(&world, &rebuilt, &temporary, &output));
                        WorkerMessage::ChimpModBuilt {
                            kit,
                            output,
                            temporary,
                            written: rebuilt.into_iter().map(ChimpWritten::from).collect(),
                            result,
                        }
                    },
                    move |error| WorkerMessage::ChimpModBuilt {
                        kit,
                        temporary: panic_temporary,
                        output: panic_output,
                        written: Vec::new(),
                        result: Err(error),
                    },
                );
            }
            ChimpSaveAction::Overwrite => {
                let mut groups: BTreeMap<usize, Vec<ChimpRebuilt>> = BTreeMap::new();
                for package in rebuilt {
                    groups
                        .entry(package.provider.container)
                        .or_default()
                        .push(package);
                }
                // The lease Duplicate, Rename and Delete take on the same
                // files: it refuses a tag-side write to any of these
                // containers while this one runs, and remounts every Chimp
                // workspace whose parsed TOCs the write makes stale.
                let mut leases = Vec::new();
                for &container in groups.keys() {
                    let utoc = world.containers()[container].path.clone();
                    match self
                        .acquire_container_write_lease(&utoc, ContainerWriteMode::AppendInPlace)
                    {
                        Ok(lease) => leases.push(self.park_container_write_lease(lease)),
                        Err(failure) => {
                            for id in leases {
                                if let Some(lease) = self.take_container_write_lease(id) {
                                    self.release_in_place_lease(
                                        lease,
                                        ContainerWriteOutcome::Unchanged,
                                    );
                                }
                            }
                            self.model.error(failure.to_string());
                            return false;
                        }
                    }
                }
                self.model.info(format!("Overwriting {} source container(s)…", groups.len()));
                let panic_leases = leases.clone();
                spawn_worker(
                    &self.tx,
                    ctx,
                    move || {
                        let containers = groups.len();
                        let (touched, result) = overwrite_chimp_sources(&world, &groups);
                        WorkerMessage::ChimpSourcesOverwritten {
                            kit,
                            leases,
                            containers,
                            touched,
                            written: groups
                                .into_values()
                                .flatten()
                                .map(ChimpWritten::from)
                                .collect(),
                            result,
                        }
                    },
                    // A panic mid-write may have appended; say so, so the
                    // lease remounts Chimp rather than trusting its TOCs.
                    move |error| WorkerMessage::ChimpSourcesOverwritten {
                        kit,
                        leases: panic_leases,
                        containers: 0,
                        touched: true,
                        written: Vec::new(),
                        result: Err(error),
                    },
                );
            }
        }
        self.chimp.chimp_writes.insert(kit, pending_close);
        true
    }

    /// Clear `dirty` on the written packages that were not edited while the
    /// write ran, and drop their recovery checkpoints. A package edited in the
    /// meantime stays dirty: what was written is not what it now holds.
    fn settle_chimp_written(
        &mut self,
        kit_index: usize,
        written: &[ChimpWritten],
        reread_payloads: bool,
    ) -> Result<(), String> {
        let mut clean = Vec::new();
        for write in written {
            let Some(document) = self.model.kits[kit_index].chimp.documents.get_mut(&write.package)
            else {
                // Dropped while the write ran (Chimp turned off in Settings):
                // it was written and nothing can have edited it since, so its
                // recovery copy goes too, or the next mount would bring the
                // saved edit back as unsaved.
                clean.push(write.package.clone());
                continue;
            };
            if reread_payloads {
                // What is on disk now, whether or not the document has moved
                // on: it is the baseline a discard returns to. The header
                // still matches the bytes it came from until it is replaced
                // below, so those are kept for the resolver meanwhile.
                let previous = std::mem::replace(&mut document.original, write.bytes.clone());
                if document.decoded_from.is_none() {
                    document.decoded_from = Some(previous);
                }
            }
            if document.edits != write.edits {
                continue;
            }
            // The writer patched a copy of the header with the new header size
            // and export offsets; the document's own still has the old ones.
            // Splitting the new bytes with it cut the payloads in the wrong
            // places whenever an edit changed a size, so the header comes
            // from the written bytes along with the payloads.
            if reread_payloads && let Ok((header, payloads)) = chimp_written_header_and_payloads(&write.bytes) {
                document.header = header;
                document.payloads = payloads;
                // Now decoded from `original` again.
                document.decoded_from = None;
            }
            clean.push(write.package.clone());
        }
        self.clear_chimp_recovery_packages(kit_index, &clean)?;
        for package in &clean {
            if let Some(document) = self.model.kits[kit_index].chimp.documents.get_mut(package) {
                document.dirty = false;
                // Saved: a recovery copy still waiting would write the clean
                // document back as an unsaved edit for the next launch.
                document.checkpoint_due = None;
                // Validated by the rebuild the save wrote.
                document.edited_exports.clear();
            }
        }
        Ok(())
    }

    /// Run the close a save was started for, now that the save has settled.
    /// `saved` is whether the write landed; when it did not, the status line
    /// holds why, and that is what a waiting close is told.
    fn finish_chimp_write(&mut self, kit: KitId, saved: bool, ctx: &egui::Context) {
        let pending = self.chimp.chimp_writes.remove(&kit).flatten();
        if let (Some(action), Some(kit_index)) = (pending, self.model.kit_index(kit)) {
            let failure = (!saved).then(|| self.model.status.text().to_owned());
            self.finish_chimp_close_after_save(kit_index, action, failure, ctx);
        }
    }

    /// Applies `WorkerMessage::ChimpModBuilt`: install the validated staging
    /// container over the output.
    pub(in crate::app) fn handle_chimp_mod_built(
        &mut self,
        kit: KitId,
        output: &Path,
        temporary: &Path,
        written: &[ChimpWritten],
        result: Result<(), String>,
        ctx: &egui::Context,
    ) {
        let saved = self.install_chimp_mod(kit, output, temporary, written, result, ctx);
        self.finish_chimp_write(kit, saved, ctx);
    }

    fn install_chimp_mod(
        &mut self,
        kit: KitId,
        output: &Path,
        temporary: &Path,
        written: &[ChimpWritten],
        result: Result<(), String>,
        ctx: &egui::Context,
    ) -> bool {
        if let Err(error) = result {
            discard_staging(temporary);
            self.model.error(format!("Could not build {}: {error}", output.display()));
            return false;
        }
        let Some(kit_index) = self.model.kit_index(kit) else {
            discard_staging(temporary);
            return false;
        };
        // The active Chimp World (and possibly Baboon's tag mount, and possibly
        // a second workspace on the same install) can have the existing output
        // memory-mapped. The replacement is finished at a staging path first;
        // taking the lease idles every Chimp mount that covers it, unmapping
        // drops the tag mounts, and only then is the triplet swapped with a
        // rollback copy. The shipped game containers are never touched.
        let mut lease =
            match self.acquire_container_write_lease(output, ContainerWriteMode::Replace) {
                Ok(lease) => lease,
                Err(failure) => {
                    discard_staging(temporary);
                    self.model.error(failure.to_string());
                    return false;
                }
            };
        if let Err(failure) = self.unmap_leased_containers(&mut lease) {
            discard_staging(temporary);
            self.model.error(failure.to_string());
            self.release_container_write_lease(lease, ContainerWriteOutcome::Unchanged, ctx);
            return false;
        }
        let replaced = replace_chimp_triplet(temporary, output);
        discard_staging(temporary);
        // Remounting is the lease's job — it knows which workspaces it idled,
        // which is not necessarily this one: an output outside the game's
        // `Paks` was never mapped and never needed idling.
        let report = self.release_container_write_lease(
            lease,
            if replaced.is_ok() {
                ContainerWriteOutcome::Committed
            } else {
                ContainerWriteOutcome::Unchanged
            },
            ctx,
        );
        if let Err(error) = replaced {
            self.model.error(format!("Could not install {}: {error}", output.display()));
            return false;
        }
        if let Err(error) = self.settle_chimp_written(kit_index, written, false) {
            self.model.error(format!(
                "Built {} but could not clear Chimp recovery: {error}",
                output.display()
            ));
            // Installed: what is left modified is not the save's failure.
            return true;
        }
        self.model.info(format!(
            "Built {} modified Unreal package(s) into {}",
            written.len(),
            output.display()
        ));
        if !report.reopen_failures.is_empty() {
            let _ = write!(self.model.status, "; {} tag mount(s) could not be reopened",
                report.reopen_failures.len());
            self.model.status.escalate(StatusKind::Warning);
        }
        true
    }

    /// Applies `WorkerMessage::ChimpSourcesOverwritten`.
    pub(in crate::app) fn handle_chimp_sources_overwritten(
        &mut self,
        kit: KitId,
        overwrite: ChimpSourcesOverwrite,
        ctx: &egui::Context,
    ) {
        let ChimpSourcesOverwrite { leases, containers, touched, written, result } = overwrite;
        // Released before anything else can return: a lease that outlived its
        // write would refuse every later write to these containers. Releasing
        // a touched one remounts every Chimp workspace covering it, this one
        // included, since each holds its own parsed copy of the TOC.
        let outcome = if touched {
            ContainerWriteOutcome::Committed
        } else {
            ContainerWriteOutcome::Unchanged
        };
        for id in leases {
            if let Some(lease) = self.take_container_write_lease(id) {
                self.release_in_place_lease(lease, outcome);
            }
        }
        self.drain_pending_chimp_remounts(ctx);
        let saved = result.is_ok();
        match (result, self.model.kit_index(kit)) {
            (Err(error), _) => self.model.error(error),
            (Ok(()), None) => {}
            (Ok(()), Some(kit_index)) => {
                let status = match self.settle_chimp_written(kit_index, &written, true) {
                    Ok(()) => Status::info(format!(
                        "Overwrote {} modified Unreal package(s) across {containers} source \
                         container(s)",
                        written.len()
                    )),
                    Err(error) => Status::error(format!(
                        "Overwrote the source packages, but could not clear Chimp recovery: \
                         {error}"
                    )),
                };
                self.model.set_status(status);
            }
        }
        self.finish_chimp_write(kit, saved, ctx);
    }
}

/// What a [`WorkerMessage::ChimpSourcesOverwritten`] reports: the write
/// leases to give back, how many source containers the write covered,
/// whether any was changed, the packages written, and how it ended.
pub(in crate::app) struct ChimpSourcesOverwrite {
    pub(in crate::app) leases: Vec<ContainerLeaseId>,
    pub(in crate::app) containers: usize,
    pub(in crate::app) touched: bool,
    pub(in crate::app) written: Vec<ChimpWritten>,
    pub(in crate::app) result: Result<(), String>,
}

fn chimp_mod_stem(name: &str) -> String {
    let sanitized = sanitize_mod_name(name);
    if sanitized
        .get(sanitized.len().saturating_sub(2)..)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case("_p"))
    {
        sanitized
    } else {
        format!("{sanitized}_P")
    }
}

fn chimp_existing_triplet(path: &Path) -> Vec<String> {
    triplet(path)
        .into_iter()
        .filter(|path| path.exists())
        .map(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("container file")
                .to_owned()
        })
        .collect()
}

/// One dirty package, rebuilt for a save.
pub(super) struct ChimpRebuilt {
    package: String,
    provider: PackageProvider,
    bytes: Vec<u8>,
    store: blam_tags::iostore::container::header::StoreEntry,
    /// The document's [`ChimpDocument::edits`] when it was rebuilt.
    edits: u64,
}

/// What a finished save reports back about one package.
/// A written package's header and export payloads, read back from its bytes.
fn chimp_written_header_and_payloads(bytes: &[u8]) -> Result<(FZenPackageHeader, Vec<Vec<u8>>), String> {
    let header = FZenPackageHeader::from_ce_bytes(bytes)
        .map_err(|error| format!("{error:#}"))?;
    let payloads = read_payloads(&header, bytes).map_err(|error| format!("{error:#}"))?;
    Ok((header, payloads))
}

pub(in crate::app) struct ChimpWritten {
    package: String,
    bytes: Vec<u8>,
    edits: u64,
}

impl From<ChimpRebuilt> for ChimpWritten {
    fn from(rebuilt: ChimpRebuilt) -> Self {
        Self {
            package: rebuilt.package,
            bytes: rebuilt.bytes,
            edits: rebuilt.edits,
        }
    }
}

/// Build the rebuilt packages into a mod container at `temporary` and read
/// every one back to check it survived exactly. Runs on a worker.
fn build_chimp_mod(
    world: &World,
    rebuilt: &[ChimpRebuilt],
    temporary: &Path,
    output: &Path,
) -> Result<(), String> {
    let mut overrides: Vec<PackageOverride<'_>> = rebuilt
        .iter()
        .map(|package| PackageOverride {
            archive: &world.archives()[package.provider.container],
            uasset_path: &package.provider.entry_path,
            bytes: package.bytes.clone(),
            store: package.store.clone(),
        })
        .collect();
    overrides.extend(carried_chimp_packages(world, rebuilt, output)?);
    write_package_mod_container(&overrides, temporary).map_err(|error| error.to_string())?;
    drop(overrides);
    let archive = blam_tags::iostore::IoStoreArchive::open(temporary)
        .map_err(|error| format!("Could not reopen temporary mod: {error}"))?;
    for package in rebuilt {
        let provider = &package.provider;
        let source = &world.archives()[provider.container];
        let source_index = source
            .chunk_index_for(&provider.entry_path)
            .map_err(|error| error.to_string())?;
        let chunk_id = source
            .chunk_id(source_index)
            .map_err(|error| error.to_string())?;
        let saved_index = archive
            .find_chunk(&chunk_id)
            .ok_or_else(|| format!("Temporary mod is missing {}", provider.entry_path))?;
        let saved = archive
            .read_chunk(saved_index)
            .map_err(|error| error.to_string())?;
        if saved != package.bytes {
            return Err(format!(
                "Temporary mod did not preserve {} exactly",
                provider.entry_path
            ));
        }
    }
    Ok(())
}

/// The mounted container a mod export would replace, by its `.utoc` path.
fn mounted_chimp_container(world: &World, output: &Path) -> Option<usize> {
    let wanted = crate::core::tag_key::path_identity(output);
    world
        .containers()
        .iter()
        .position(|container| crate::core::tag_key::path_identity(&container.path) == wanted)
}

/// The packages of the mounted mod at `output` that this export does not
/// rebuild, carried forward as they are.
///
/// Installing the new container swaps out the whole old one, so without
/// these every package an earlier export saved there, and not edited since,
/// would silently go back to the game's. A Chimp mod holds only packages;
/// a container at that path holding anything else (a tag mod's bulk data)
/// cannot be carried this way, so the export is refused rather than let it
/// drop those files.
fn carried_chimp_packages<'a>(
    world: &'a World,
    rebuilt: &[ChimpRebuilt],
    output: &Path,
) -> Result<Vec<PackageOverride<'a>>, String> {
    let Some(index) = mounted_chimp_container(world, output) else {
        return Ok(Vec::new());
    };
    let old = &world.archives()[index];
    // Rebuilt packages land on their own chunk ids, wherever they were read
    // from; any of those in the old mod is replaced, not carried.
    let replaced: std::collections::HashSet<_> = rebuilt
        .iter()
        .filter_map(|package| {
            world.archives()[package.provider.container]
                .chunk_id_for(&package.provider.entry_path)
                .ok()
        })
        .collect();
    let mut kept = Vec::new();
    let mut other = Vec::new();
    for entry in old.entries() {
        if entry.path.to_ascii_lowercase().ends_with(".uasset") {
            let id = old.chunk_id_for(&entry.path).map_err(|error| error.to_string())?;
            if !replaced.contains(&id) {
                kept.push(entry.path.as_str());
            }
        } else {
            other.push(entry.path.as_str());
        }
    }
    if !other.is_empty() {
        return Err(format!(
            "{} holds files a Chimp export cannot carry over ({}{}); choose another name so \
             they are not lost",
            output.display(),
            other.iter().take(3).copied().collect::<Vec<_>>().join(", "),
            if other.len() > 3 { ", …" } else { "" }
        ));
    }
    let stores = blam_tags::iostore::container::writer::package_store_entries(old, &kept)
        .map_err(|error| format!("Could not read {}: {error}", output.display()))?;
    kept.into_iter()
        .zip(stores)
        .map(|(uasset_path, store)| {
            let bytes = old.read(uasset_path).map_err(|error| {
                format!("Could not read {uasset_path} from {}: {error}", output.display())
            })?;
            let store = store.ok_or_else(|| {
                format!("{} lists no store entry for {uasset_path}", output.display())
            })?;
            Ok(PackageOverride { archive: old, uasset_path, bytes, store })
        })
        .collect()
}

/// Overwrite the rebuilt packages inside their own source containers, all of
/// them or none. Runs on a worker. The flag says whether any container was
/// written to, rollback or not.
fn overwrite_chimp_sources(
    world: &World,
    groups: &BTreeMap<usize, Vec<ChimpRebuilt>>,
) -> (bool, Result<(), String>) {
    let mut originals = BTreeMap::new();
    for &container in groups.keys() {
        let path = world.containers()[container].path.clone();
        // A read-only container is refused here, before any is changed.
        match blam_tags::io::atomic::write_target(&path).and_then(fs::read) {
            Ok(bytes) => {
                originals.insert(container, (path, bytes));
            }
            Err(error) => {
                return (false, Err(format!("Could not overwrite {}: {error}", path.display())));
            }
        }
    }
    let result = overwrite_all_or_restore(&originals, |container, path| {
        let replacements: Vec<_> = groups[&container]
            .iter()
            .map(|package| PackageReplacement {
                uasset_path: &package.provider.entry_path,
                rebuilt_bytes: &package.bytes,
                store: &package.store,
            })
            .collect();
        overwrite_packages_in_place_with(&world.archives()[container], path, &replacements)
    });
    (true, result)
}

/// Run `overwrite` on each container of `originals`, whose values are its
/// `.utoc` and the bytes that file holds now. When one fails, the ones already
/// overwritten get their `.utoc` back.
///
/// The failing one is left alone, because the engine puts its `.utoc` back
/// itself; it is tried once more only if the engine says that failed. The ones
/// after it were never touched. Each is replaced whole: these are the game's
/// own files, and the full disk that stops an overwrite would stop a write
/// into them halfway too.
fn overwrite_all_or_restore(
    originals: &BTreeMap<usize, (PathBuf, Vec<u8>)>,
    mut overwrite: impl FnMut(usize, &Path) -> Result<(), blam_tags::iostore::IoStoreError>,
) -> Result<(), String> {
    use blam_tags::io::atomic::{Commit, replace_file_with_bytes};
    use blam_tags::iostore::IoStoreError;

    let mut changed = Vec::new();
    for (&container, original) in originals {
        let path = &original.0;
        let Err(error) = overwrite(container, path) else {
            changed.push(original);
            continue;
        };
        let cause = match error {
            IoStoreError::RollbackFailed { cause, .. } => {
                changed.push(original);
                *cause
            }
            error => error,
        };
        let mut message = format!("Could not overwrite {}: {cause}", path.display());
        let not_restored: Vec<String> = changed
            .iter()
            .filter_map(|(path, bytes)| {
                let error = replace_file_with_bytes(path, bytes, Commit::Rename).err()?;
                Some(format!("{}: {error}", path.display()))
            })
            .collect();
        if !not_restored.is_empty() {
            let _ = write!(message, "; rollback also failed for {}", not_restored.join(", "));
        }
        return Err(message);
    }
    Ok(())
}

fn replace_chimp_triplet(temporary: &Path, output: &Path) -> Result<(), String> {
    crate::app::mods::container_write::swap_container_triplet(temporary, output)
        .map_err(|failure| failure.to_string())
}

impl Dialog for ChimpDiscardPrompt {
    /// One per workspace, as the save dialog is: with one for the whole app,
    /// a second workspace's Discard replaced the first's prompt, and with it
    /// the close the first was waiting on.
    fn instance(&self) -> u64 {
        self.kit.0
    }

    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        let prompt = &*self;
        let packages = &prompt.packages;
        let pending_action = prompt.pending_action.clone();
        let error = prompt.error.clone();
        let mut open = true;
        let mut discard = false;
        let mut save = false;
        let mut cancel = false;

        WindowHeader::new("Discard Chimp changes?").icon(ButtonIcon::Warning).close(&mut open).show(ctx, |window| window
            .id(egui::Id::unique("chimp_discard_changes"))
            .collapsible(false)
            .resizable(true)
            .default_width(window_width(ctx, 520.0))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO),
            |ui| {
                ui.label(
                    RichText::new(if pending_action.is_some() {
                        "The following modified Chimp packages must be saved or discarded before closing."
                    } else {
                        "Every listed Chimp package will return to its original source data."
                    })
                    .color(text_dark()),
                );
                ui.add_space(6.0);
                crate::app::ScrollArea::vertical()
                    .max_height(180.0)
                    .show(ui, |ui| {
                        for package in packages {
                            ui.label(RichText::new(package).color(text_dark()).monospace());
                        }
                    });
                if let Some(error) = error.as_deref() {
                    ui.add_space(6.0);
                    ui.colored_label(save_error_text(), error);
                }
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "This removes the unsaved recovery copy. Exported mods and source PAK changes already saved are not affected, and this cannot be undone.",
                    )
                    .color(replace_warning_text()),
                );
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                    if pending_action.is_some()
                        && ui.button("Save Chimp Changes…").clicked()
                    {
                        save = true;
                    }
                    if ui.button("Discard Changes").clicked() {
                        discard = true;
                    }
                });
            });

        if !open || cancel {
            return false;
        }
        // Left open for the save or discard, which takes it back from the host.
        if save && pending_action.is_some() {
            cx.send(ChimpCommand::SaveBeforeClose { kit: self.kit });
        } else if discard {
            cx.send(ChimpCommand::Discard { kit: self.kit });
        }
        true
    }
}

/// The packages a mounted mod container at `output` provides that are not
/// among `keeping`, sorted: the ones exporting over it carries forward
/// unchanged (`carried_chimp_packages`), as the save window says.
fn chimp_mod_packages_carried(world: &World, output: &Path, keeping: &[String]) -> Vec<String> {
    let Some(container) = mounted_chimp_container(world, output) else {
        return Vec::new();
    };
    let mut dropped: Vec<String> = world
        .packages()
        .iter()
        .filter(|package| package.providers.iter().any(|provider| provider.container == container))
        .filter(|package| !keeping.contains(&package.name))
        .map(|package| package.name.clone())
        .collect();
    dropped.sort();
    dropped
}

/// The save window's egui id. Each workspace has its own dialog, so each
/// needs its own window: with one id, two open dialogs were one area whose
/// name boxes shared focus and whose buttons could act for the other kit.
fn chimp_save_window_id(kit: KitId) -> egui::Id {
    egui::Id::unique(("chimp_save_changes", kit.0))
}

impl Dialog for ChimpSaveDialog {
    /// One per workspace. With one for the whole app, a second workspace's
    /// Ctrl+S replaced the first's dialog, and with it the close the first
    /// was waiting on.
    fn instance(&self) -> u64 {
        self.kit.0
    }

    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        let model = cx.model;
        let Some(kit_index) = model.kit_index(self.kit) else {
            return false;
        };
        let dirty_packages = model.chimp_dirty_packages(kit_index);
        let source_containers: Vec<PathBuf> = match &model.kits[kit_index].chimp.mount {
            ChimpMount::Ready(world) => {
                let mut paths: Vec<_> = dirty_packages
                    .iter()
                    .filter_map(|package| {
                        let document = model.kits[kit_index].chimp.documents.get(package)?;
                        world
                            .containers()
                            .get(document.provider.container)
                            .map(|container| container.path.clone())
                    })
                    .collect();
                paths.sort();
                paths.dedup();
                paths
            }
            _ => Vec::new(),
        };
        let mut close = false;
        let mut action = None;
        let expert_mode = model.prefs.expert_mode;
        let kit = self.kit;
        let dialog = &mut *self;
        // Overwriting the installed game's own containers is an expert-mode
        // route. A dialog left on that mode when expert mode is turned off
        // would still act on it, so the mode is corrected here rather than only
        // hidden below.
        if !expert_mode && dialog.mode == ChimpSaveMode::OverwriteSources {
            dialog.mode = ChimpSaveMode::ExportMod;
            dialog.overwrite_acknowledged = false;
        }
        WindowHeader::new("Save Chimp changes").icon(ButtonIcon::Save).show(ctx, |window| window
            .id(chimp_save_window_id(kit))
            .collapsible(false)
            .resizable(true)
            .default_width(window_width(ctx, 620.0))
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO),
            |ui| {
                ui.label(format!(
                    "{} modified Unreal package(s) will be saved together.",
                    dirty_packages.len()
                ));
                crate::app::ScrollArea::vertical()
                    .max_height(150.0)
                    .show(ui, |ui| {
                        for package in &dirty_packages {
                            ui.label(package);
                        }
                    });
                ui.separator();
                // Without expert mode there is one route, so it is stated
                // rather than offered as a choice of one.
                if expert_mode {
                    let mode_before = dialog.mode;
                    ui.baboon_radio_value(
                        &mut dialog.mode,
                        ChimpSaveMode::ExportMod,
                        "Export mod (recommended)",
                    );
                    ui.baboon_radio_value(
                        &mut dialog.mode,
                        ChimpSaveMode::OverwriteSources,
                        "Overwrite source PAKs",
                    );
                    if dialog.mode != mode_before {
                        dialog.overwrite_acknowledged = false;
                    }
                } else {
                    ui.label(
                        RichText::new(
                            "Saved as a mod, leaving the installed game untouched. Overwriting \
                             the game's own PAKs needs expert mode.",
                        )
                        .color(subtle_dark())
                        .small(),
                    );
                }
                ui.separator();

                let mut can_save;
                match dialog.mode {
                    ChimpSaveMode::ExportMod => {
                        ui.horizontal(|ui| {
                            ui.label("Mod name");
                            // A new name is a new output: the acknowledgement
                            // was given for the container the old name named.
                            if ui.add(crate::app::ui_kit::singleline_text_edit(&mut dialog.name)).changed() {
                                dialog.overwrite_acknowledged = false;
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Destination");
                            ui.label(dialog.folder.display().to_string());
                            if ui.button("Browse…").clicked()
                                && let Some(folder) = rfd::FileDialog::new()
                                    .set_title("Choose Chimp mod folder")
                                    .set_directory(&dialog.folder)
                                    .pick_folder()
                            {
                                dialog.folder = folder;
                                dialog.overwrite_acknowledged = false;
                            }
                        });
                        let stem = chimp_mod_stem(&dialog.name);
                        can_save = !sanitize_mod_name(&dialog.name).is_empty();
                        if can_save {
                            ui.label(format!("Output: {stem}.utoc / .ucas / .pak"));
                        } else {
                            ui.colored_label(
                                chimp_error_text(),
                                "Enter a file-safe mod name.",
                            );
                        }
                        // Rechecked once a second, not stat'ed three times a frame.
                        let utoc = dialog.folder.join(format!("{stem}.utoc"));
                        let existing = crate::app::ui_kit::file_cache::recheck_cached(
                            ui.ctx(),
                            ("chimp_existing_triplet", &utoc),
                            || chimp_existing_triplet(&utoc),
                        );
                        if !existing.is_empty() {
                            ui.colored_label(
                                chimp_error_text(),
                                format!("This will replace: {}", existing.join(", ")),
                            );
                            // What else the old one held goes into the new
                            // one as it is; said, so the replace is not a
                            // surprise either way.
                            if let ChimpMount::Ready(world) = &model.kits[kit_index].chimp.mount {
                                let dropped = chimp_mod_packages_carried(
                                    world,
                                    &dialog.folder.join(format!("{stem}.utoc")),
                                    &dirty_packages,
                                );
                                if !dropped.is_empty() {
                                    let shown: Vec<&str> = dropped.iter().take(5).map(String::as_str).collect();
                                    let more = dropped.len().saturating_sub(shown.len());
                                    ui.colored_label(
                                        chimp_error_text(),
                                        format!(
                                            "It also holds {} package(s) not modified now, which are carried into the new one unchanged: {}{}",
                                            dropped.len(),
                                            shown.join(", "),
                                            if more > 0 { format!(", and {more} more") } else { String::new() }
                                        ),
                                    );
                                }
                            }
                            ui.baboon_checkbox(
                                &mut dialog.overwrite_acknowledged,
                                "Replace the existing mod container",
                            );
                            can_save &= dialog.overwrite_acknowledged;
                        }
                    }
                    ChimpSaveMode::OverwriteSources => {
                        ui.colored_label(
                            installed_overwrite_text(),
                            "This replaces package indexes in the installed game containers.",
                        );
                        for path in &source_containers {
                            ui.label(path.display().to_string());
                        }
                        ui.baboon_checkbox(
                            &mut dialog.overwrite_acknowledged,
                            "I understand these source containers will be modified",
                        );
                        can_save = dialog.overwrite_acknowledged && !source_containers.is_empty();
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                    let label = match dialog.mode {
                        ChimpSaveMode::ExportMod => "Export mod",
                        ChimpSaveMode::OverwriteSources => "Overwrite source PAKs",
                    };
                    if ui.add_enabled(can_save, egui::Button::new(label)).clicked() {
                        action = Some(match dialog.mode {
                            ChimpSaveMode::ExportMod => ChimpSaveAction::Export(
                                dialog
                                    .folder
                                    .join(format!("{}.utoc", chimp_mod_stem(&dialog.name))),
                            ),
                            ChimpSaveMode::OverwriteSources => ChimpSaveAction::Overwrite,
                        });
                    }
                });
            });
        let pending_close_action = dialog.pending_close_action.clone();
        let chosen = action.is_some();
        if let Some(action) = action {
            cx.send(ChimpCommand::Save {
                kit,
                action,
                pending_close_action,
            });
        }
        !close && !chosen
    }
}

impl Model {
    fn chimp_default_output_folder(&self, kit_index: usize) -> Option<PathBuf> {
        let root = match &self.kits.get(kit_index)?.source.as_ref()?.source {
            TagSource::IoStoreContainerSet { root, .. } => root,
            _ => return None,
        };
        // The remembered folder is one install's: with two workspaces on
        // different installs, the other's Paks folder would install this
        // kit's packages into the wrong game. Only a folder under this kit's
        // own root is offered.
        Some(
            self.prefs
                .chimp_output_dir
                .clone()
                .filter(|folder| crate::core::tag_key::path_within(folder, root))
                .unwrap_or_else(|| root.clone()),
        )
    }

    /// Rebuild every dirty package in the kit, recording the edit count each
    /// was rebuilt at.
    fn rebuild_dirty_chimp_documents(
        &self,
        kit_index: usize,
        world: &World,
    ) -> Result<Vec<ChimpRebuilt>, String> {
        let mut rebuilt = Vec::new();
        for (package, document) in self.kits[kit_index]
            .chimp
            .documents
            .iter()
            .filter(|(_, document)| document.dirty)
        {
            refuse_orphaned_write(document)?;
            let (bytes, store) = rebuild_chimp_document(world, document)?;
            rebuilt.push(ChimpRebuilt {
                package: package.clone(),
                provider: document.provider.clone(),
                bytes,
                store,
                edits: document.edits,
            });
        }
        Ok(rebuilt)
    }
}

impl Baboon {
    /// Whether any kit has its Chimp save dialog up.
    pub(in crate::app) fn has_chimp_save_dialog(&self) -> bool {
        self.model.kits.iter().any(|kit| {
            self.dialogs
                .any::<ChimpSaveDialog>(|dialog| dialog.kit == kit.id)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::shell::{apply_next_worker_message, apply_one_worker_message};

    /// A save rebuilds packages on the UI thread and writes them on a worker.
    /// An edit that lands in between is not in what was written, so that
    /// package has to stay dirty — and keep its own payloads.
    #[test]
    fn a_package_edited_during_a_save_stays_dirty() {
        let mut app = Baboon::for_test();
        for (package, edits) in [("/Game/A", 1), ("/Game/B", 2)] {
            let mut document = rename_fixture();
            document.package = package.to_owned();
            document.dirty = true;
            document.edits = edits;
            app.model.kits[0]
                .chimp
                .documents
                .insert(package.to_owned(), document);
        }
        let payloads_before = app.model.kits[0].chimp.documents["/Game/B"].payloads.clone();
        // Both were rebuilt at one edit; B took a second while the write ran.
        let written = ["/Game/A", "/Game/B"].map(|package| ChimpWritten {
            package: package.to_owned(),
            bytes: vec![7; 4],
            edits: 1,
        });
        app.settle_chimp_written(0, &written, true).unwrap();

        let documents = &app.model.kits[0].chimp.documents;
        assert!(!documents["/Game/A"].dirty, "written as it stands: clean");
        assert!(documents["/Game/B"].dirty, "edited mid-save: still dirty");
        assert_eq!(documents["/Game/B"].payloads, payloads_before);
        assert_eq!(
            documents["/Game/B"].original,
            vec![7; 4],
            "the discard baseline is what is on disk now"
        );
    }

    /// Closing a workspace while its Chimp save runs used to be moot — the
    /// save blocked the UI. Now the close waits and runs when the save lands.
    #[test]
    fn a_close_during_a_chimp_save_waits_for_it() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        app.chimp.chimp_writes.insert(kit, None);
        let ctx = egui::Context::default();
        app.request_close_action(PendingCloseAction::Kit(kit), &ctx);
        assert!(app.model.kit_index(kit).is_some(), "the close waits for the save");
        assert!(matches!(
            app.chimp.chimp_writes.get(&kit),
            Some(Some(PendingCloseAction::Kit(_)))
        ));

        let output = crate::core::test_kits::unique_temp_path("chimp-close-test").join("Mod_P.utoc");
        app.handle_chimp_mod_built(
            kit,
            &output.clone(),
            &staging_utoc_for(&output),
            &Vec::new(),
            Err("stopped".to_owned()),
            &ctx,
        );
        assert!(app.chimp.chimp_writes.is_empty());
        assert!(app.model.kit_index(kit).is_none(), "and runs once it lands");
    }

    /// A Chimp mod is staged under its own file name, in a folder of its own
    /// beside the output: the container id the writer stamps is CityHash64 of
    /// the file stem, and a `Mod_P.building` stem shipped a container that
    /// declared itself under a name nothing else uses. A failed build leaves
    /// neither the staged files nor the folder behind.
    #[test]
    fn a_chimp_mod_is_staged_under_its_own_name_and_cleaned_up() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        let ctx = egui::Context::default();
        let root = crate::core::test_kits::unique_temp_dir("chimp-staging");
        let output = root.join("Mod_P.utoc");
        let staging = staging_utoc_for(&output);
        assert_eq!(staging.file_name(), output.file_name());
        assert_eq!(staging.parent().and_then(Path::parent), Some(root.as_path()));

        let folder = staging.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&folder).unwrap();
        for file in triplet(&staging) {
            std::fs::write(file, b"partial").unwrap();
        }
        app.chimp.chimp_writes.insert(kit, None);
        app.handle_chimp_mod_built(
            kit,
            &output,
            &staging,
            &Vec::new(),
            Err("stopped".to_owned()),
            &ctx,
        );
        assert!(!folder.exists(), "the staging folder is removed with its files");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The overwrite's leases are parked for the worker. A failed write has
    /// to give them back, or every later write to those containers is refused.
    #[test]
    fn a_failed_source_overwrite_releases_its_leases() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        let utoc = crate::core::test_kits::unique_temp_path("chimp-lease-test").join("pakchunk0-Windows.utoc");
        let lease = app
            .acquire_container_write_lease(&utoc, ContainerWriteMode::AppendInPlace)
            .unwrap();
        let id = app.park_container_write_lease(lease);
        app.chimp.chimp_writes.insert(kit, None);
        app.handle_chimp_sources_overwritten(
            kit,
            ChimpSourcesOverwrite {
                leases: vec![id],
                containers: 1,
                touched: false,
                written: Vec::new(),
                result: Err("could not overwrite".to_owned()),
            },
            &egui::Context::default(),
        );
        assert_eq!(app.model.status, "could not overwrite");
        assert!(app.chimp.chimp_writes.is_empty());
        let again = app
            .acquire_container_write_lease(&utoc, ContainerWriteMode::AppendInPlace)
            .expect("the container is writable again");
        app.release_in_place_lease(again, ContainerWriteOutcome::Unchanged);
    }

    fn count(document: &ChimpDocument) -> i64 {
        match first_value(document, "Count") {
            PropValue::Int(value) => *value,
            other => panic!("Count is {other:?}"),
        }
    }

    /// The synthetic install with `Thing` open and its `Count` edited to 42,
    /// checkpointed, and a fresh folder outside the install to save into.
    fn edited() -> (SyntheticInstall, Baboon, PathBuf) {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let document = app.model.kits[0].chimp.documents.get_mut(THING).unwrap();
        set_first_value(document, "Count", PropValue::Int(42));
        document.dirty = true;
        document.edits = 1;
        document.checkpoint_due = Some(0.0);
        app.flush_all_chimp_checkpoints();
        let staging = crate::core::test_kits::unique_temp_path("chimp-mod");
        (install, app, staging)
    }

    /// Draw the open dialogs and apply what they sent, as a frame does.
    fn draw_save(app: &mut Baboon) -> impl FnMut(&mut egui::Ui) + '_ {
        move |ui| {
            let ctx = ui.ctx().clone();
            app.dialogs.draw(&cx!(app, &ctx), &app_reads!(app));
            app.apply_commands(&ctx);
        }
    }

    /// Draw the open dialogs and apply what they sent, as a frame does.
    fn draw_discard(app: &mut Baboon) -> impl FnMut(&mut egui::Ui) + '_ {
        move |ui| {
            let ctx = ui.ctx().clone();
            app.dialogs.draw(&cx!(app, &ctx), &app_reads!(app));
            app.apply_commands(&ctx);
        }
    }

    /// The save dialog needs something modified and a Paks folder to default
    /// its output to.
    #[test]
    fn the_save_dialog_opens_only_with_modified_packages_and_a_paks_folder() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        app.open_chimp_save_dialog(0);
        assert!(!app.has_chimp_save_dialog());
        assert_eq!(app.model.status, "Chimp has no modified packages to save");

        app.model.kits[0].chimp.documents.get_mut(THING).unwrap().dirty = true;
        let source = app.model.kits[0].source.take();
        app.open_chimp_save_dialog(0);
        assert!(!app.has_chimp_save_dialog());
        assert_eq!(app.model.status, "Chimp does not have a Paks output folder");

        app.model.kits[0].source = source;
        app.open_chimp_save_dialog(0);
        let dialog = app.dialogs.get::<ChimpSaveDialog>().unwrap();
        assert_eq!(dialog.mode, ChimpSaveMode::ExportMod);
        assert_eq!(dialog.name, "ChimpMod");
        assert_eq!(dialog.folder, install.root, "the Paks root, with no saved preference");
        assert!(!dialog.overwrite_acknowledged);
        assert!(dialog.pending_close_action.is_none());

        let elsewhere = install.root.join("Mods");
        app.dialogs.close::<ChimpSaveDialog>();
        app.model.prefs.chimp_output_dir = Some(elsewhere.clone());
        app.open_chimp_save_dialog(0);
        assert_eq!(
            app.dialogs.get::<ChimpSaveDialog>().unwrap().folder,
            elsewhere,
            "the last folder saved to"
        );

        // Another install's folder (another workspace's last export) is not
        // offered for this one.
        app.dialogs.close::<ChimpSaveDialog>();
        let other_install = install.root.parent().unwrap().join("other-install-paks");
        app.model.prefs.chimp_output_dir = Some(other_install);
        app.open_chimp_save_dialog(0);
        assert_eq!(app.dialogs.get::<ChimpSaveDialog>().unwrap().folder, install.root);
    }

    /// Opening the save dialog again for the same workspace keeps the open
    /// one, with its name and the close it carries, instead of replacing it.
    #[test]
    fn reopening_the_save_dialog_keeps_its_name_and_pending_close() {
        let (_install, mut app, _staging) = edited();
        app.open_chimp_save_dialog(0);
        let kit = app.model.kits[0].id;
        {
            let dialog = app.dialogs.get_mut::<ChimpSaveDialog>().unwrap();
            dialog.name = "Typed".to_owned();
            dialog.pending_close_action = Some(PendingCloseAction::Kit(kit));
        }
        app.open_chimp_save_dialog(0);
        let dialog = app.dialogs.get::<ChimpSaveDialog>().unwrap();
        assert_eq!(dialog.name, "Typed");
        assert!(dialog.pending_close_action.is_some(), "the close it carried is kept");
    }

    /// A close waiting on a save that landed, with a package edited while it
    /// ran, is told that package is still modified, not shown the save's own
    /// success line as its error.
    #[test]
    fn a_close_after_a_landed_save_names_what_changed_meanwhile() {
        let (_install, mut app, _staging) = edited();
        app.model.info("Built 1 modified Unreal package(s) into ChimpMod_P");
        let kit = app.model.kits[0].id;
        app.finish_chimp_close_after_save(0, PendingCloseAction::Kit(kit), None, &egui::Context::default());
        let prompt = app.dialogs.get::<ChimpDiscardPrompt>().expect("asked again");
        let error = prompt.error.as_deref().unwrap_or_default();
        assert!(error.contains("changed while saving"), "{error}");
        assert!(!error.contains("Built"), "{error}");
    }

    /// A second workspace's discard prompt opens beside the first instead of
    /// replacing it and the close the first was holding.
    #[test]
    fn discard_prompts_for_two_workspaces_are_both_kept() {
        let mut app = Baboon::for_test();
        for kit in [KitId(1), KitId(2)] {
            app.dialogs.open(ChimpDiscardPrompt {
                kit,
                packages: vec![THING.to_owned()],
                pending_action: None,
                error: None,
            });
        }
        assert!(app.dialogs.any::<ChimpDiscardPrompt>(|prompt| prompt.kit == KitId(1)));
        assert!(app.dialogs.any::<ChimpDiscardPrompt>(|prompt| prompt.kit == KitId(2)));
    }

    /// A save that lands after its document was dropped (Chimp turned off
    /// mid-write) still clears that package's recovery copy, so the saved
    /// edit does not come back as unsaved on the next mount.
    #[test]
    fn a_save_settling_after_its_document_is_gone_clears_the_recovery_copy() {
        let (install, mut app, _staging) = edited();
        let recovery = install.recovery_dir();
        assert!(recovery.join("manifest.json").exists());
        app.model.kits[0].chimp.documents.remove(THING);
        let written = [ChimpWritten { package: THING.to_owned(), bytes: Vec::new(), edits: 1 }];
        app.settle_chimp_written(0, &written, false).unwrap();
        assert!(!recovery.join("manifest.json").exists());
    }

    /// Exporting a mod rebuilds the modified package, builds the container on
    /// a worker, installs it, and settles the document: clean, and its
    /// recovery copy gone. Mounted over the game, the mod is what the package
    /// now reads as.
    #[test]
    fn exporting_a_mod_installs_a_container_that_overrides_the_package() {
        let (install, mut app, staging) = edited();
        let recovery = install.recovery_dir();
        assert!(recovery.join("manifest.json").exists());
        app.open_chimp_save_dialog(0);
        app.dialogs.get_mut::<ChimpSaveDialog>().unwrap().folder = staging.clone();

        let mut frames = Frames::new();
        frames.frame(Vec::new(), &mut draw_save(&mut app));
        frames.frame(Vec::new(), &mut draw_save(&mut app));
        assert!(frames.shows("1 modified Unreal package(s) will be saved together."));
        assert!(frames.shows(THING));
        assert!(frames.shows("Saved as a mod, leaving the installed game untouched."));
        assert!(frames.shows("Output: ChimpMod_P.utoc / .ucas / .pak"));
        assert!(!frames.shows("Overwrite source PAKs"), "an expert-mode route");

        frames.click("Export mod", &mut draw_save(&mut app));
        let output = staging.join("ChimpMod_P.utoc");
        assert!(!app.has_chimp_save_dialog());
        assert_eq!(app.model.prefs.chimp_output_dir.as_deref(), Some(staging.as_path()));
        assert!(app.chimp.chimp_writes.contains_key(&app.model.kits[0].id));
        assert_eq!(app.model.status, format!("Building {}…", output.display()));
        let rebuilt = rebuild_chimp_document(&install.world, &app.model.kits[0].chimp.documents[THING])
            .unwrap()
            .0;

        assert!(apply_next_worker_message(&mut app), "the build answered");
        assert_eq!(
            app.model.status,
            format!("Built 1 modified Unreal package(s) into {}", output.display())
        );
        assert!(app.chimp.chimp_writes.is_empty());
        let document = &app.model.kits[0].chimp.documents[THING];
        assert!(!document.dirty);
        assert_eq!(count(document), 42);
        assert!(!recovery.exists(), "the saved package's recovery copy is gone");
        let mut written: Vec<String> = fs::read_dir(&staging)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        written.sort();
        assert_eq!(
            written,
            ["ChimpMod_P.pak", "ChimpMod_P.ucas", "ChimpMod_P.utoc"],
            "the triplet, and no staging copy left behind"
        );

        let source = &install.world.archives()[0];
        let chunk = source
            .chunk_id(source.chunk_index_for("Meteorite/Content/Test/Thing.uasset").unwrap())
            .unwrap();
        let built = blam_tags::iostore::IoStoreArchive::open(&output).unwrap();
        assert_eq!(
            built.read_chunk(built.find_chunk(&chunk).unwrap()).unwrap(),
            rebuilt,
            "the mod carries the rebuilt package under the game's chunk id"
        );

        // The game's container and the mod, mounted together as the game
        // would: the mod wins.
        let layered = crate::core::test_kits::unique_temp_dir("chimp-layered");
        for extension in ["utoc", "ucas"] {
            fs::copy(
                install.root.join(format!("Paks/pakchunk0-Windows.{extension}")),
                layered.join(format!("pakchunk0-Windows.{extension}")),
            )
            .unwrap();
        }
        for file in &written {
            fs::copy(staging.join(file), layered.join(file)).unwrap();
        }
        let world = World::open(&layered, synthetic_usmap()).unwrap();
        assert_eq!(world.package(THING).unwrap().providers.len(), 2);
        assert_eq!(count(&load_chimp_document(&world, THING).unwrap()), 42);
        assert_eq!(count(&install.document(THING)), 7, "the game is untouched");
        // A second export over this mod, of some other package, carries the
        // one it holds now; one that saves it again carries nothing.
        let mounted_mod = layered.join("ChimpMod_P.utoc");
        assert_eq!(chimp_mod_packages_carried(&world, &mounted_mod, &[]), [THING]);
        assert!(chimp_mod_packages_carried(&world, &mounted_mod, &[THING.to_owned()]).is_empty());
        // And it is carried: a new mod built over this one, rebuilding
        // nothing, still holds the saved package exactly.
        let second = layered.join("staging").join("ChimpMod_P.utoc");
        fs::create_dir_all(second.parent().unwrap()).unwrap();
        build_chimp_mod(&world, &[], &second, &mounted_mod).unwrap();
        let carried = blam_tags::iostore::IoStoreArchive::open(&second).unwrap();
        assert_eq!(
            carried.read_chunk(carried.find_chunk(&chunk).unwrap()).unwrap(),
            rebuilt,
            "the earlier export's package survives the second export"
        );
        drop(carried);
        drop(world);
        let _ = fs::remove_dir_all(&layered);
        let _ = fs::remove_dir_all(&staging);
    }

    /// Cancel closes the dialog and writes nothing; an unusable name and an
    /// unacknowledged replacement each keep the export disabled.
    #[test]
    fn the_save_dialog_refuses_a_bad_name_and_an_unacknowledged_replace() {
        let (_install, mut app, staging) = edited();
        app.open_chimp_save_dialog(0);
        app.dialogs.get_mut::<ChimpSaveDialog>().unwrap().name = " ! ".to_owned();
        app.dialogs.get_mut::<ChimpSaveDialog>().unwrap().folder = staging.clone();
        let mut frames = Frames::new();
        frames.frame(Vec::new(), &mut draw_save(&mut app));
        frames.frame(Vec::new(), &mut draw_save(&mut app));
        assert!(frames.shows("Enter a file-safe mod name."));
        frames.click("Export mod", &mut draw_save(&mut app));
        assert!(app.has_chimp_save_dialog(), "disabled: nothing happens");

        fs::create_dir_all(&staging).unwrap();
        for file in triplet(&staging.join("ChimpMod_P.utoc")) {
            fs::write(file, b"old").unwrap();
        }
        app.dialogs.get_mut::<ChimpSaveDialog>().unwrap().name = "ChimpMod".to_owned();
        frames.frame(Vec::new(), &mut draw_save(&mut app));
        assert!(frames.shows(
            "This will replace: ChimpMod_P.utoc, ChimpMod_P.ucas, ChimpMod_P.pak"
        ));
        frames.click("Export mod", &mut draw_save(&mut app));
        assert!(app.has_chimp_save_dialog(), "not acknowledged: nothing happens");
        frames.click(
            "Replace the existing mod container",
            &mut draw_save(&mut app),
        );
        assert!(
            app.dialogs
                .get::<ChimpSaveDialog>()
                .unwrap()
                .overwrite_acknowledged
        );

        frames.click("Cancel", &mut draw_save(&mut app));
        assert!(!app.has_chimp_save_dialog());
        assert!(app.chimp.chimp_writes.is_empty());
        assert!(app.model.kits[0].chimp.documents[THING].dirty);
        assert_eq!(fs::read(staging.join("ChimpMod_P.utoc")).unwrap(), b"old");
        app.clear_chimp_recovery_packages(0, &[THING.to_owned()])
            .unwrap();
        let _ = fs::remove_dir_all(&staging);
    }

    /// Overwriting the game's own containers is offered only in expert mode,
    /// needs an acknowledgement, and a dialog left on it falls back to a mod
    /// when expert mode is turned off.
    #[test]
    fn overwriting_sources_is_an_acknowledged_expert_route() {
        let (install, mut app, _staging) = edited();
        app.model.prefs.expert_mode = true;
        app.open_chimp_save_dialog(0);
        let mut frames = Frames::new();
        frames.frame(Vec::new(), &mut draw_save(&mut app));
        frames.frame(Vec::new(), &mut draw_save(&mut app));
        assert!(frames.shows("Export mod (recommended)"));
        frames.click("Overwrite source PAKs", &mut draw_save(&mut app));
        assert_eq!(
            app.dialogs.get::<ChimpSaveDialog>().unwrap().mode,
            ChimpSaveMode::OverwriteSources
        );
        assert!(frames.shows("This replaces package indexes in the installed game containers."));
        let utoc = install.root.join("Paks").join("pakchunk0-Windows.utoc");
        assert!(frames.shows(&utoc.display().to_string()));
        // The radio and the (disabled) action share a label.
        frames.click_nth("Overwrite source PAKs", 1, &mut draw_save(&mut app));
        assert!(app.has_chimp_save_dialog(), "not acknowledged: nothing happens");

        frames.click(
            "I understand these source containers will be modified",
            &mut draw_save(&mut app),
        );
        assert!(
            app.dialogs
                .get::<ChimpSaveDialog>()
                .unwrap()
                .overwrite_acknowledged
        );
        app.model.prefs.expert_mode = false;
        frames.frame(Vec::new(), &mut draw_save(&mut app));
        let dialog = app.dialogs.get::<ChimpSaveDialog>().unwrap();
        assert_eq!(dialog.mode, ChimpSaveMode::ExportMod);
        assert!(!dialog.overwrite_acknowledged);
        app.clear_chimp_recovery_packages(0, &[THING.to_owned()])
            .unwrap();
    }

    /// The overwrite appends the rebuilt package to the game's own container
    /// on a worker, settles the document against what is now on disk, and
    /// remounts the workspace whose parsed TOC it made stale.
    #[test]
    fn overwriting_sources_rewrites_the_container_and_remounts() {
        let (install, mut app, _staging) = edited();
        app.model.prefs.expert_mode = true;
        app.model.prefs.enable_chimp = true;
        app.open_chimp_save_dialog(0);
        {
            let dialog = app.dialogs.get_mut::<ChimpSaveDialog>().unwrap();
            dialog.mode = ChimpSaveMode::OverwriteSources;
            dialog.overwrite_acknowledged = true;
        }
        let rebuilt = rebuild_chimp_document(&install.world, &app.model.kits[0].chimp.documents[THING])
            .unwrap()
            .0;
        let mut frames = Frames::new();
        frames.frame(Vec::new(), &mut draw_save(&mut app));
        frames.click_nth("Overwrite source PAKs", 1, &mut draw_save(&mut app));
        assert!(!app.has_chimp_save_dialog());
        assert_eq!(app.model.status, "Overwriting 1 source container(s)…");
        assert!(app.chimp.chimp_writes.contains_key(&app.model.kits[0].id));

        // Only its answer: the remount it starts is quick enough to land in
        // the same drain, and its classification would replace the status.
        assert!(apply_one_worker_message(&mut app), "the overwrite answered");
        assert_eq!(
            app.model.status,
            "Overwrote 1 modified Unreal package(s) across 1 source container(s)"
        );
        assert!(app.chimp.chimp_writes.is_empty());
        assert!(app.mods.container_write_leases.is_empty(), "the lease is released");
        let document = &app.model.kits[0].chimp.documents[THING];
        assert!(!document.dirty);
        assert_eq!(document.original, rebuilt, "the discard baseline is the disk");
        assert!(!install.recovery_dir().exists());
        assert!(
            matches!(app.model.kits[0].chimp.mount, ChimpMount::Loading),
            "the stale TOC is remounted"
        );
        apply_until(&mut app, |app| {
            !matches!(app.model.kits[0].chimp.mount, ChimpMount::Loading) && !app.views[app.model.kits[0].id].chimp.type_indexing
        });
        if let ChimpMount::Failed(error) = &app.model.kits[0].chimp.mount {
            panic!("remount failed: {error}");
        }
        assert!(matches!(app.model.kits[0].chimp.mount, ChimpMount::Ready(_)), "{}", app.model.status);
        assert!(app.model.kits[0].chimp.documents.contains_key(THING), "documents survive");

        let world = World::open(&install.root, synthetic_usmap()).unwrap();
        assert_eq!(world.read_package(THING).unwrap(), rebuilt);
        assert_eq!(count(&load_chimp_document(&world, THING).unwrap()), 42);
    }

    /// Closing a workspace with a modified package asks first. "Save Chimp
    /// Changes…" opens the save dialog for the close, and the close runs once
    /// the mod is built.
    #[test]
    fn closing_a_workspace_with_modified_packages_saves_then_closes() {
        let (_install, mut app, staging) = edited();
        let kit = app.model.kits[0].id;
        let ctx = egui::Context::default();
        app.request_close_action(PendingCloseAction::Kit(kit), &ctx);
        let prompt = app
            .dialogs
            .get::<ChimpDiscardPrompt>()
            .expect("the prompt opened");
        assert_eq!(prompt.packages, [THING]);
        assert!(matches!(prompt.pending_action, Some(PendingCloseAction::Kit(_))));

        let mut frames = Frames::new();
        frames.frame(Vec::new(), &mut draw_discard(&mut app));
        frames.frame(Vec::new(), &mut draw_discard(&mut app));
        assert!(frames.shows(
            "The following modified Chimp packages must be saved or discarded before closing."
        ));
        assert!(frames.shows(THING));
        frames.click("Save Chimp Changes", &mut draw_discard(&mut app));
        assert!(app.dialogs.get::<ChimpDiscardPrompt>().is_none());
        let dialog = app
            .dialogs
            .get_mut::<ChimpSaveDialog>()
            .expect("the save dialog");
        assert!(matches!(
            dialog.pending_close_action,
            Some(PendingCloseAction::Kit(_))
        ));
        dialog.folder = staging.clone();

        frames.click("Export mod", &mut draw_save(&mut app));
        assert!(app.model.kit_index(kit).is_some(), "the close waits for the save");
        assert!(apply_next_worker_message(&mut app), "the build answered");
        assert!(app.model.kit_index(kit).is_none(), "and the workspace closed");
        assert!(staging.join("ChimpMod_P.utoc").exists());
        let _ = fs::remove_dir_all(&staging);
    }

    /// "Discard Changes" on the close prompt restores the package and lets
    /// the close through.
    #[test]
    fn closing_a_workspace_can_discard_its_modified_packages() {
        let (install, mut app, _staging) = edited();
        let kit = app.model.kits[0].id;
        let recovery = install.recovery_dir();
        app.request_close_action(PendingCloseAction::Kit(kit), &egui::Context::default());
        let mut frames = Frames::new();
        frames.click("Discard Changes", &mut draw_discard(&mut app));
        assert!(app.dialogs.get::<ChimpDiscardPrompt>().is_none());
        assert!(app.model.kit_index(kit).is_none(), "the workspace closed");
        assert!(!recovery.exists(), "the recovery copy went with the edit");
    }

    /// The toolbar's discard has no close behind it: it restores the listed
    /// packages and says how many. Cancel leaves them modified; a discard
    /// that fails reopens the prompt with the reason.
    #[test]
    fn the_discard_prompt_restores_cancels_and_reports_a_refusal() {
        let (_install, mut app, _staging) = edited();
        let mut frames = Frames::new();
        app.open_chimp_discard_prompt(0, vec![THING.to_owned()], None, None);
        frames.frame(Vec::new(), &mut draw_discard(&mut app));
        frames.frame(Vec::new(), &mut draw_discard(&mut app));
        assert!(frames.shows("Every listed Chimp package will return to its original source data."));
        assert!(!frames.shows("Save Chimp Changes"), "nothing to save it for");
        frames.click("Cancel", &mut draw_discard(&mut app));
        assert!(app.dialogs.get::<ChimpDiscardPrompt>().is_none());
        assert!(app.model.kits[0].chimp.documents[THING].dirty);

        let kit = app.model.kits[0].id;
        app.chimp.chimp_writes.insert(kit, None);
        app.open_chimp_discard_prompt(0, vec![THING.to_owned()], None, None);
        frames.click("Discard Changes", &mut draw_discard(&mut app));
        let prompt = app.dialogs.get::<ChimpDiscardPrompt>().expect("reopened");
        assert_eq!(
            prompt.error.as_deref(),
            Some("A Chimp save is still running; discard once it finishes")
        );
        frames.frame(Vec::new(), &mut draw_discard(&mut app));
        assert!(frames.shows("A Chimp save is still running"));

        app.chimp.chimp_writes.clear();
        frames.click("Discard Changes", &mut draw_discard(&mut app));
        assert!(app.dialogs.get::<ChimpDiscardPrompt>().is_none());
        assert_eq!(app.model.status, "Discarded 1 modified Chimp package(s)");
        let document = &app.model.kits[0].chimp.documents[THING];
        assert!(!document.dirty);
        assert_eq!(count(document), 7);
    }

    #[test]
    fn chimp_mod_names_are_sanitized_and_priority_suffixed() {
        assert_eq!(chimp_mod_stem("My Cool Mod"), "My-Cool-Mod_P");
        assert_eq!(chimp_mod_stem("Already_p"), "Already_p");
        assert_eq!(chimp_mod_stem("../../unsafe"), "unsafe_P");
    }

    #[test]
    fn chimp_mod_stem_rejects_an_empty_name_at_the_dialog_boundary() {
        assert!(sanitize_mod_name(" ! ").is_empty());
        assert_eq!(chimp_mod_stem(" ! "), "_P");
    }

    /// Three containers saved together and the second fails: the first gets its
    /// table of contents back, and the third is never written. The second is
    /// the engine's to restore, so it is written here only when the engine
    /// says it could not.
    #[test]
    fn a_failed_source_overwrite_restores_only_what_it_changed() {
        use blam_tags::iostore::IoStoreError;

        for engine_restored in [true, false] {
            let directory = crate::core::test_kits::guarded_temp_dir("chimp-rollback");
            let mut originals = BTreeMap::new();
            for container in 0..3 {
                let path = directory.path().join(format!("pakchunk{container}.utoc"));
                let bytes = format!("original {container}").into_bytes();
                std::fs::write(&path, &bytes).unwrap();
                originals.insert(container, (path, bytes));
            }
            let mut tried = Vec::new();
            let error = overwrite_all_or_restore(&originals, |container, path| {
                tried.push(container);
                std::fs::write(path, b"new").unwrap();
                match container {
                    0 => Ok(()),
                    _ if engine_restored => Err(IoStoreError::Package("the disk is full")),
                    _ => Err(IoStoreError::RollbackFailed {
                        cause: Box::new(IoStoreError::Package("the disk is full")),
                        rollback: Box::new(IoStoreError::Package("still full")),
                    }),
                }
            })
            .unwrap_err();

            assert_eq!(tried, [0, 1], "nothing is written after the failure");
            assert!(error.contains("pakchunk1.utoc") && error.contains("the disk is full"), "{error}");
            assert!(!error.contains("rollback also failed"), "{error}");
            let now = |container: usize| std::fs::read(&originals[&container].0).unwrap();
            assert_eq!(now(0), b"original 0");
            // The stand-in engine wrote its own file and restored nothing.
            let second: &[u8] = if engine_restored { b"new" } else { b"original 1" };
            assert_eq!(now(1), second);
            assert_eq!(now(2), b"original 2");
            assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 3, "a temp file was left");
        }
    }

    /// A container that cannot be put back is named in the error, and the
    /// others still are.
    #[test]
    fn a_source_that_cannot_be_restored_is_named() {
        let directory = crate::core::test_kits::guarded_temp_dir("chimp-rollback-fails");
        let mut originals = BTreeMap::new();
        for container in 0..3 {
            let path = directory.path().join(format!("pakchunk{container}.utoc"));
            std::fs::write(&path, b"original").unwrap();
            originals.insert(container, (path, b"original".to_vec()));
        }
        let error = overwrite_all_or_restore(&originals, |container, path| {
            if container == 2 {
                return Err(blam_tags::iostore::IoStoreError::Package("the disk is full"));
            }
            std::fs::write(path, b"new").unwrap();
            if container == 0 {
                // A folder in its place is something no replace gets past.
                std::fs::remove_file(path).unwrap();
                std::fs::create_dir(path).unwrap();
            }
            Ok(())
        })
        .unwrap_err();
        let (_, rollback) = error.split_once("rollback also failed for").expect("the failed rollback is reported");
        assert!(rollback.contains("pakchunk0.utoc") && !rollback.contains("pakchunk1.utoc"), "{error}");
        assert_eq!(std::fs::read(&originals[&1].0).unwrap(), b"original");
    }

    #[test]
    fn output_triplet_replacement_replaces_all_files_and_cleans_backups() {
        let directory = crate::core::test_kits::unique_temp_dir("chimp-triplet");
        let incoming = directory.join("incoming.utoc");
        let output = directory.join("Chimp_P.utoc");
        for file in triplet(&incoming) {
            std::fs::write(file, b"new").unwrap();
        }
        for file in triplet(&output) {
            std::fs::write(file, b"old").unwrap();
        }
        replace_chimp_triplet(&incoming, &output).unwrap();
        for file in triplet(&output) {
            assert_eq!(std::fs::read(file).unwrap(), b"new");
        }
        assert!(!output.with_extension("utoc.previous").exists());
        assert!(!output.with_extension("ucas.previous").exists());
        assert!(!output.with_extension("pak.previous").exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// Resetting a kit's Chimp state — a remount, or Chimp turned off — closes
    /// the save dialog it had open, which would otherwise offer to save packages
    /// that are no longer there.
    #[test]
    fn resetting_chimp_closes_that_kit_s_save_dialog() {
        let (_install, mut app, _staging) = edited();
        app.open_chimp_save_dialog(0);
        assert!(app.has_chimp_save_dialog());
        app.reset_chimp(0);
        assert!(!app.has_chimp_save_dialog());
    }

    /// Each workspace keeps its own save dialog: a second workspace's used to
    /// replace the first's, and the close the first was waiting on with it.
    #[test]
    fn each_workspace_keeps_its_own_save_dialog() {
        let mut app = Baboon::for_test();
        app.add_kit();
        app.open_chimp_save_dialog_for_test(0);
        app.open_chimp_save_dialog_for_test(1);
        let (first, second) = (app.model.kits[0].id, app.model.kits[1].id);
        assert!(app.dialogs.any::<ChimpSaveDialog>(|dialog| dialog.kit == first));
        assert!(app.dialogs.any::<ChimpSaveDialog>(|dialog| dialog.kit == second));
        app.reset_chimp(1);
        assert!(app.dialogs.any::<ChimpSaveDialog>(|dialog| dialog.kit == first), "the other is untouched");
        assert!(!app.dialogs.any::<ChimpSaveDialog>(|dialog| dialog.kit == second));
    }

    /// A save that changed a payload's size settles the document on the
    /// payloads the written bytes hold, split with the written header rather
    /// than the one from before the save.
    #[test]
    fn a_settled_save_splits_the_written_bytes_with_their_own_header() {
        use blam_tags::iostore::object::value::FStr;
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let world = install.world.clone();
        let document = app.model.kits[0].chimp.documents.get_mut(THING).unwrap();
        document
            .exports[0]
            .decoded
            .as_mut()
            .expect("decoded")
            .properties_mut()
            .expect("reflected")
            .entries
            .iter_mut()
            .find(|entry| &*entry.name == "Label")
            .expect("Label is present")
            .value = PropValue::Str(FStr::new("A label a good deal longer than the one it replaces", false));
        let (bytes, _) = rebuild_chimp_document(&world, document).expect("rebuilds");
        let edits = document.edits;
        let (_, expected) = chimp_written_header_and_payloads(&bytes).expect("reads back");
        app.settle_chimp_written(0, &[ChimpWritten { package: THING.to_owned(), bytes, edits }], true)
            .expect("settles");
        let document = &app.model.kits[0].chimp.documents[THING];
        assert_eq!(document.payloads, expected);
        assert!(!document.dirty);
    }

    #[test]
    fn two_workspaces_save_dialogs_draw_as_separate_windows() {
        let mut app = Baboon::for_test();
        app.add_kit();
        let (first, second) = (app.model.kits[0].id, app.model.kits[1].id);
        assert_ne!(chimp_save_window_id(first), chimp_save_window_id(second));
        assert_eq!(chimp_save_window_id(first), chimp_save_window_id(first));
    }
}
