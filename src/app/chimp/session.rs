//! Chimp session lifecycle: mounting, opening, recovery checkpoints and discarding.
//! It owns how packages enter and leave a kit's workspace; saving, extracting and drawing belong elsewhere.

use super::*;

/// How long edits must pause before a Chimp document's recovery checkpoint.
///
/// A checkpoint rebuilds every export of the package, serializes it and
/// writes it to disk. It used to run on every change, and a property field
/// changes on every keystroke and every frame of a drag.
pub(super) const CHIMP_CHECKPOINT_DELAY: f64 = 1.0;

#[derive(Default, Deserialize, Serialize)]
struct ChimpRecoveryManifest {
    source: String,
    packages: HashMap<String, String>,
}

/// The folder a Paks root's Chimp checkpoints live in, named by a hash of the
/// root's spelling. Spell the root differently and the checkpoints are not
/// found, so this name is part of the saved format.
pub(super) fn chimp_recovery_dir_name(root: &Path) -> String {
    let digest = Sha256::digest(root.to_string_lossy().as_bytes());
    let key: String = digest[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("chimp-recovery-{key}")
}

/// A fresh id for a Chimp mount, never reused across kits or remounts.
fn next_chimp_mount_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// `status`, followed by the recovery failure the mount reported earlier, so
/// a later line of the same mount does not hide it.
fn with_recovery_notice(status: String, notice: Option<&str>) -> String {
    match notice {
        Some(notice) => format!("{status}; {notice}"),
        None => status,
    }
}

impl Baboon {
    pub(in crate::app) fn apply_chimp_usmap_path(
        &mut self,
        path: Option<PathBuf>,
        ctx: &egui::Context,
    ) {
        // The mapping in use already: remounting would drop every open package
        // and re-index every package's type for nothing.
        if path == self.model.prefs.chimp_usmap_path {
            self.model.warning("Chimp is already using that USMAP.");
            return;
        }
        // The cheap refusal first, so a change that will be refused does not
        // read and parse the mapping first.
        if self
            .model.kits
            .iter()
            .any(|kit| kit.chimp.documents.values().any(|document| document.dirty))
        {
            self.model.warning("Build or discard modified Chimp packages before changing the USMAP.");
            return;
        }
        // Parsed here to keep the old path on a bad file; the parse is then
        // handed to the first remount rather than thrown away and read again.
        let mut parsed = match load_chimp_usmap(path.as_deref()) {
            Ok(usmap) => Some(usmap),
            Err(error) => {
                self.model.error(error);
                return;
            }
        };

        self.model.prefs.chimp_usmap_path = path;
        if let Some(settings) = self.dialogs.get_mut::<SettingsWindow>() {
            settings.usmap_input = self
                .model
                .prefs
                .chimp_usmap_path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default();
        }
        let remount: Vec<usize> = self
            .model.kits
            .iter()
            .enumerate()
            .filter_map(|(index, kit)| {
                matches!(
                    kit.source.as_ref().map(|source| &source.source),
                    Some(TagSource::IoStoreContainerSet { .. })
                )
                .then_some(index)
            })
            .collect();
        for &index in &remount {
            self.reset_chimp(index);
            self.begin_chimp_mount_with(index, &ctx.clone(), parsed.take());
        }
        self.model.info(match &self.model.prefs.chimp_usmap_path {
            Some(path) if remount.is_empty() => {
                format!("Chimp USMAP set to {}", path.display())
            }
            Some(path) => format!("Chimp USMAP set to {}; remounting Chimp", path.display()),
            None if remount.is_empty() => {
                "Chimp will use the bundled Campaign Evolved USMAP".to_owned()
            }
            None => "Using the bundled Campaign Evolved USMAP; remounting Chimp".to_owned(),
        });
    }

    pub(in crate::app) fn commit_chimp_usmap_path_input(
        &mut self,
        input: &str,
        ctx: &egui::Context,
    ) {
        let trimmed = input.trim();
        let path = (!trimmed.is_empty()).then(|| PathBuf::from(trimmed));
        self.apply_chimp_usmap_path(path, ctx);
    }

    pub(in crate::app) fn choose_chimp_usmap_path(&mut self, ctx: &egui::Context) {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Select Chimp USMAP")
            .add_filter("Unreal mappings", &["usmap"]);
        if let Some(directory) = self
            .model.prefs
            .chimp_usmap_path
            .as_ref()
            .and_then(|path| path.parent())
            .filter(|path| path.is_dir())
        {
            dialog = dialog.set_directory(directory);
        }
        if let Some(path) = dialog.pick_file() {
            self.apply_chimp_usmap_path(Some(path), ctx);
        }
    }

    /// What the Unreal package workspace is busy with, for a message that has
    /// to tell the user why a container cannot be replaced. Deliberately
    /// specific: "the workspace is open" is not something anyone can act on,
    /// while "still indexing package types" is.
    pub(in crate::app) fn chimp_activity(&self, kit_index: usize) -> String {
        let Some(kit) = self.model.kits.get(kit_index) else {
            return "mounted".to_owned();
        };
        if matches!(kit.chimp.mount, ChimpMount::Loading) {
            return "still mounting".to_owned();
        }
        if self.views[kit.id].chimp.type_indexing {
            return "indexing package types".to_owned();
        }
        if !kit.chimp.loading_packages.is_empty() {
            return "loading a package".to_owned();
        }
        // The level job records its kit; another kit's export holds that
        // kit's world, not this one.
        if self.chimp.chimp_level_job.as_ref().is_some_and(|job| job.kit == kit.id) {
            return "exporting a level".to_owned();
        }
        if self.chimp.chimp_writes.contains_key(&kit.id) {
            return "saving packages".to_owned();
        }
        // A referrer scan reads every mounted header from a clone of the world.
        let scanning = self.views[kit.id]
            .chimp
            .documents
            .values()
            .any(|pane| matches!(pane.referrers, ChimpReferrerState::Scanning));
        if scanning {
            return "searching for referrers".to_owned();
        }
        if self.chimp.exports_in_flight.get(&kit.id).is_some_and(|&count| count > 0) {
            return "exporting from packages".to_owned();
        }
        "mounted".to_owned()
    }

    pub(in crate::app) fn begin_chimp_mount(&mut self, kit_index: usize, ctx: &egui::Context) {
        self.begin_chimp_mount_with(kit_index, ctx, None);
    }

    /// [`Self::begin_chimp_mount`] with the mapping already parsed, when the
    /// caller has it: a USMAP change parses it to check it before remounting.
    fn begin_chimp_mount_with(&mut self, kit_index: usize, ctx: &egui::Context, parsed: Option<Usmap>) {
        if !self.model.prefs.enable_chimp {
            return;
        }
        let Some(source) = self.model.kits.get(kit_index).and_then(|kit| kit.source.as_ref()) else {
            return;
        };
        let TagSource::IoStoreContainerSet { root, .. } = &source.source else {
            return;
        };
        let stamp = KitStamp {
            kit: self.model.kits[kit_index].id,
            generation: self.model.kits[kit_index].generation,
        };
        let root = root.clone();
        let usmap_path = self.model.prefs.chimp_usmap_path.clone();
        self.model.kits[kit_index].chimp.mount = ChimpMount::Loading;
        // A notice from an earlier mount is not this one's.
        self.views[self.model.kits[kit_index].id].chimp.recovery_notice = None;
        // Its own id, not the generation: a USMAP change remounts at the same
        // generation, and the superseded mount's answer was taken for this one.
        let mount = next_chimp_mount_id();
        self.model.kits[kit_index].chimp.mount_request = Some(mount);
        let tx = self.tx.clone();
        // A mount that panicked used to send nothing and stay `Loading`, which
        // refuses every container write for the session. Through
        // `spawn_worker` a panic answers whichever message is still owed: the
        // mount's, or once that is sent, the type index's.
        let mounted = Arc::new(AtomicBool::new(false));
        let mounted_sent = Arc::clone(&mounted);
        let wake = ctx.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let result = (|| {
                    let usmap = match parsed {
                        Some(usmap) => usmap,
                        None => load_chimp_usmap(usmap_path.as_deref())?,
                    };
                    // Keep startup to container discovery + the lightweight package
                    // index. Generated Blueprint schema recovery is intentionally
                    // lazy/future work; doing the whole corpus here would leave the
                    // workspace saying "loading" while reading every package.
                    let world = World::open(&root, usmap).map_err(|error| error.to_string())?;
                    Ok(Arc::new(world))
                })();
                let world = match result {
                    Ok(world) => world,
                    Err(error) => {
                        return WorkerMessage::ChimpMounted {
                            stamp,
                            mount,
                            result: Err(error),
                        };
                    }
                };
                let _ = tx.send(WorkerMessage::ChimpMounted {
                    stamp,
                    mount,
                    result: Ok(world.clone()),
                });
                mounted_sent.store(true, Ordering::SeqCst);
                crate::app::ui_kit::pace::answer(&wake);
                let index = index_chimp_package_types(&world);
                WorkerMessage::ChimpTypesIndexed { stamp, mount, index }
            },
            move |error| {
                if mounted.load(Ordering::SeqCst) {
                    WorkerMessage::ChimpTypesIndexed {
                        stamp,
                        mount,
                        index: ChimpTypeIndex {
                            package_types: Vec::new(),
                            type_counts: BTreeMap::new(),
                            failures: 0,
                        },
                    }
                } else {
                    WorkerMessage::ChimpMounted {
                        stamp,
                        mount,
                        result: Err(format!("Mounting failed: {error}")),
                    }
                }
            },
        );
    }

    /// The kit whose mount in flight `mount` answers. Matched by the mount's
    /// id, not by the generation: a tag created while Chimp started bumps
    /// that, and the dropped world left the workspace "still mounting" --
    /// refusing container writes -- for good; and a remount (a USMAP change)
    /// keeps it, so the superseded mount's answer was taken as current.
    fn chimp_mount_answered(&self, stamp: KitStamp, mount: u64) -> Option<usize> {
        let index = self.model.resolve_kit(stamp.kit)?;
        (self.model.kits[index].chimp.mount_request == Some(mount)).then_some(index)
    }

    /// The kit work started against the mounted world `mount` is for, while
    /// that world is still the kit's. A new source or a remount gives the
    /// state another mount id; a new tag, which moves the generation, does
    /// not.
    fn chimp_mount_current(&self, stamp: KitStamp, mount: Option<u64>) -> Option<usize> {
        let index = self.model.resolve_kit(stamp.kit)?;
        (self.model.kits[index].chimp.mount_request == mount).then_some(index)
    }

    /// Take in the world a mount worker opened. It is the install's Unreal
    /// packages, not the kit's tags, so no tag has another version by it: of a
    /// container Chimp wrote, the write's lease tells that when it is released
    /// ([`Baboon::release_container_write_lease`]).
    pub(in crate::app) fn handle_chimp_mounted(
        &mut self,
        stamp: KitStamp,
        mount: u64,
        result: Result<Arc<World>, String>,
        ctx: &egui::Context,
    ) {
        let Some(index) = self.chimp_mount_answered(stamp, mount) else {
            return;
        };
        // The archive and file picked in the browser index the old world's
        // lists, which the new one may have shortened or reordered.
        let view = &mut self.views[self.model.kits[index].id].chimp;
        view.selected_archive = None;
        view.selected_file = None;
        view.reset_filter();
        match result {
            Ok(world) => {
                let packages = world.packages().len();
                let files = world.pak_files().len();
                self.model.kits[index].chimp.mount = ChimpMount::Ready(world.clone());
                self.views[self.model.kits[index].id].chimp.type_indexing = true;
                self.views[self.model.kits[index].id].chimp.package_types.clear();
                self.model.info(format!("Chimp indexed {packages} Unreal packages and {files} pak files"));
                self.reconcile_chimp_providers(index, &world);
                self.restore_chimp_recovery(index, &world);
                self.finish_pending_chimp_session_restore(index, ctx);
            }
            Err(error) => {
                self.model.kits[index].chimp.mount = ChimpMount::Failed(error.clone());
                self.model.error(format!("Chimp could not open: {error}"));
            }
        }
    }

    /// Re-resolve every open document's provider against the world that just
    /// mounted.
    ///
    /// A `PackageProvider` addresses its container *positionally*, and a remount
    /// rebuilds that list — so after one, an open document's provider names
    /// whatever now sits at that index. It is read by `rebuild_chimp_document`
    /// and by both save paths, which is how an edit could be written into a
    /// container it never came from.
    ///
    /// This is not new to any one feature: every remount already has the
    /// problem — changing the USMAP, overwriting source paks, and the write
    /// lease's own remount all leave the providers behind. The panes keep
    /// drawing either way, because a `ChimpDocument` holds its own bytes.
    fn reconcile_chimp_providers(&mut self, kit_index: usize, world: &World) {
        let mut orphaned = Vec::new();
        for (package, document) in &mut self.model.kits[kit_index].chimp.documents {
            match world
                .package(package)
                .and_then(|record| record.active_provider())
            {
                Some(provider) => {
                    document.provider = provider.clone();
                    document.orphaned = false;
                }
                // Left addressing its old container would be worse than saying
                // so: the document still holds its bytes, and extraction still
                // works, but nothing may be written back through a provider
                // that no longer describes anything.
                None => {
                    document.orphaned = true;
                    orphaned.push(package.clone());
                }
            }
        }
        if !orphaned.is_empty() {
            orphaned.sort();
            self.model.warning(format!(
                "{} open Chimp package(s) are no longer in the mounted containers: {}",
                orphaned.len(),
                orphaned.join(", ")
            ));
        }
    }

    fn finish_pending_chimp_session_restore(&mut self, kit_index: usize, ctx: &egui::Context) {
        let packages = std::mem::take(&mut self.model.kits[kit_index].restore.pending_restore_chimp_packages);
        if packages.is_empty() {
            self.model.kits[kit_index].restore.pending_restore_active_chimp_package = None;
            return;
        }
        let world = match &self.model.kits[kit_index].chimp.mount {
            ChimpMount::Ready(world) => world.clone(),
            _ => return,
        };
        let mut queued = 0usize;
        let mut missing = 0usize;
        for package in packages {
            if world.package(&package).is_none() {
                missing += 1;
                continue;
            }
            if self.model.kits[kit_index].documents_contains_chimp(&package) {
                self.open_chimp_document_pane(kit_index, &package);
            } else {
                self.begin_chimp_open_package(kit_index, package, &ctx.clone());
            }
            queued += 1;
        }
        if self.model.kits[kit_index].chimp.loading_packages.is_empty()
            && let Some(active) = self.model.kits[kit_index]
                .restore.pending_restore_active_chimp_package
                .take()
            && self.model.kits[kit_index].documents_contains_chimp(&active)
        {
            self.model.kits[kit_index].chimp.selected_package = Some(active.clone());
            self.open_chimp_document_pane(kit_index, &active);
        }
        if queued > 0 || missing > 0 {
            let status = match (queued, missing) {
                (queued, 0) => format!("Reopening {queued} Chimp package(s)"),
                (0, missing) => format!("Could not find {missing} saved Chimp package(s)"),
                (queued, missing) => format!(
                    "Reopening {queued} Chimp package(s); {missing} saved package(s) are missing"
                ),
            };
            let notice = &self.views[self.model.kits[kit_index].id].chimp.recovery_notice;
            self.model.info(with_recovery_notice(status, notice.as_deref()));
        }
    }

    pub(in crate::app) fn handle_chimp_types_indexed(
        &mut self,
        stamp: KitStamp,
        mount: u64,
        type_index: ChimpTypeIndex,
    ) {
        // Belongs to the mounted world, so it is matched the way the mount is.
        let Some(index) = self.chimp_mount_answered(stamp, mount) else {
            return;
        };
        let classified = type_index
            .package_types
            .len()
            .saturating_sub(type_index.failures);
        let kinds = type_index.type_counts.len();
        let chimp = &mut self.views[self.model.kits[index].id].chimp;
        chimp.package_types = type_index.package_types;
        chimp.type_indexing = false;
        chimp.reset_filter();
        // The last line the mount writes, so the notice is said once more
        // here and then let go.
        let notice = chimp.recovery_notice.take();
        self.model.info(with_recovery_notice(
            format!("Chimp classified {classified} packages into {kinds} Unreal file types"),
            notice.as_deref(),
        ));
    }

    fn restore_chimp_recovery(&mut self, kit_index: usize, world: &Arc<World>) {
        let (directory, manifest) = match self.model.load_chimp_recovery_manifest(kit_index) {
            Ok(Some(found)) => found,
            Ok(None) => return,
            Err(error) => {
                self.model.error(error);
                return;
            }
        };
        let expected_source = self.model.kits[kit_index]
            .source
            .as_ref()
            .map(|source| source.source.root_path().display().to_string())
            .unwrap_or_default();
        if manifest.source != expected_source {
            return;
        }
        let mut restored = 0usize;
        let mut failures: Vec<String> = Vec::new();
        for (package, filename) in
            chimp_recovery_still_closed(&self.model.kits[kit_index].chimp, manifest.packages)
        {
            let Some(provider) = world
                .package(&package)
                .and_then(|record| record.active_provider())
                .cloned()
            else {
                failures.push(format!("{package} is no longer mounted"));
                continue;
            };
            let bytes = match fs::read(directory.join(&filename)) {
                Ok(bytes) => bytes,
                Err(error) => {
                    failures.push(format!("{package}: {error}"));
                    continue;
                }
            };
            let mut document = match decode_chimp_document(world, provider.clone(), bytes) {
                Ok(document) => document,
                Err(error) => {
                    failures.push(format!("{package}: {error}"));
                    continue;
                }
            };
            // Before the baseline is swapped back: the pane previews the
            // recovered edit, not the shipped package.
            let pane = ChimpDocumentUi::new(world, &document);
            // The recovery file contains the edited view of the package. Keep
            // the mounted source bytes as the discard baseline so a restored
            // edit can still be returned to the actual shipped package.
            let source_bytes = match world.read_provider(&provider) {
                Ok(bytes) => bytes,
                Err(error) => {
                    failures.push(format!("{package}: {error}"));
                    continue;
                }
            };
            // The header and payloads came from the recovery bytes, so those
            // stay what the resolver reads.
            document.decoded_from = Some(std::mem::replace(&mut document.original, source_bytes));
            document.dirty = true;
            self.insert_chimp_document(kit_index, package.clone(), document, pane);
            self.open_chimp_document_pane(kit_index, &package);
            restored += 1;
        }
        // The recovery files are left in place either way, so an edit that
        // could not come back this time is not deleted by having been tried.
        if let Some(first) = failures.first() {
            self.views[self.model.kits[kit_index].id].chimp.recovery_notice = Some(format!(
                "{} unsaved package edit(s) could not be restored ({first})",
                failures.len()
            ));
        }
        self.model.set_status(match (restored, failures.first()) {
            (0, None) => return,
            (restored, None) => Status::info(format!("Chimp recovered {restored} unsaved package edit(s)")),
            (restored, Some(first)) => Status::error(format!(
                "Chimp recovered {restored} unsaved package edit(s); {} could not be \
                 restored ({first})",
                failures.len()
            )),
        });
    }

    /// Checkpoint every document in the kit whose edits have paused, and wake
    /// the UI in time for the next one that is still waiting.
    pub(in crate::app) fn run_due_chimp_checkpoints(
        &mut self,
        kit_index: usize,
        ctx: &egui::Context,
    ) {
        let now = ctx.input(|input| input.time);
        let mut due = Vec::new();
        let mut next: Option<f64> = None;
        for (package, document) in &self.model.kits[kit_index].chimp.documents {
            match document.checkpoint_due {
                Some(at) if at <= now => due.push(package.clone()),
                Some(at) => next = Some(next.map_or(at, |next| next.min(at))),
                None => {}
            }
        }
        for package in due {
            self.flush_chimp_checkpoint(kit_index, &package);
        }
        if let Some(at) = next {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((at - now).max(0.0)));
        }
    }

    /// Checkpoint `package` now if it has a checkpoint waiting.
    pub(super) fn flush_chimp_checkpoint(&mut self, kit_index: usize, package: &str) {
        // A recovery copy that has somewhere to go but no mount to rebuild
        // from (remounting after a save, or idled by the lease) stays due, so
        // the first frame after the mount is ready writes it. Taking it now
        // would leave the edit unprotected until the next one.
        if self.model.chimp_recovery_dir(kit_index).is_some()
            && !matches!(self.model.kits[kit_index].chimp.mount, ChimpMount::Ready(_))
        {
            return;
        }
        let waiting = self.model.kits[kit_index]
            .chimp
            .documents
            .get_mut(package)
            .and_then(|document| document.checkpoint_due.take())
            .is_some();
        // Said, not swallowed: the user is relying on this copy to survive a
        // crash, and a failed one leaves them unprotected without knowing.
        if waiting && let Err(error) = self.checkpoint_chimp_document(kit_index, package) {
            self.model.error(format!("Chimp could not save a recovery copy of {package}: {error}"));
        }
    }

    /// Checkpoint every waiting document in every kit, before the app or a
    /// workspace closes and the delay would lose them.
    pub(in crate::app) fn flush_all_chimp_checkpoints(&mut self) {
        for kit_index in 0..self.model.kits.len() {
            let packages: Vec<String> = self.model.kits[kit_index]
                .chimp
                .documents
                .iter()
                .filter(|(_, document)| document.checkpoint_due.is_some())
                .map(|(package, _)| package.clone())
                .collect();
            for package in packages {
                self.flush_chimp_checkpoint(kit_index, &package);
            }
        }
    }

    /// Write `package`'s recovery checkpoint. Nothing to checkpoint (no
    /// container source, no mount, no document) is not an error.
    fn checkpoint_chimp_document(&mut self, kit_index: usize, package: &str) -> Result<(), String> {
        let Some(directory) = self.model.chimp_recovery_dir(kit_index) else {
            return Ok(());
        };
        let ChimpMount::Ready(world) = &self.model.kits[kit_index].chimp.mount else {
            return Ok(());
        };
        let Some(document) = self.model.kits[kit_index].chimp.documents.get(package) else {
            return Ok(());
        };
        // A clean document has nothing to recover; writing it would bring it
        // back on the next launch as an edit that was already saved.
        if !document.dirty {
            return Ok(());
        }
        let (bytes, _) = rebuild_chimp_document(world, document)?;
        fs::create_dir_all(&directory)
            .map_err(|error| format!("Could not create {}: {error}", directory.display()))?;
        let digest = Sha256::digest(package.as_bytes());
        let filename = format!(
            "{}.uasset",
            digest
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        );
        let path = directory.join(&filename);
        crate::core::fs_atomic::write_atomic(&path, &bytes)
            .map_err(|error| format!("Could not save {}: {error}", path.display()))?;
        let source = self.model.kits[kit_index]
            .source
            .as_ref()
            .map(|source| source.source.root_path().display().to_string())
            .unwrap_or_default();
        // An unreadable manifest is refused, never replaced by one that lists
        // only this package.
        let mut manifest = self
            .model
            .load_chimp_recovery_manifest(kit_index)?
            .map(|(_, manifest)| manifest)
            .unwrap_or_default();
        manifest.source = source;
        manifest.packages.insert(package.to_owned(), filename);
        let bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|error| format!("Could not encode the recovery manifest: {error}"))?;
        let path = directory.join("manifest.json");
        crate::core::fs_atomic::write_atomic(&path, &bytes)
            .map_err(|error| format!("Could not save {}: {error}", path.display()))
    }

    pub(super) fn clear_chimp_recovery_packages(
        &self,
        kit_index: usize,
        packages: &[String],
    ) -> Result<(), String> {
        let Some((directory, mut manifest)) = self.model.load_chimp_recovery_manifest(kit_index)? else {
            return Ok(());
        };
        let mut removed_files = Vec::new();
        for package in packages {
            if let Some(filename) = manifest.packages.remove(package) {
                removed_files.push(filename);
            }
        }
        if manifest.packages.is_empty() {
            match fs::remove_file(directory.join("manifest.json")) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!(
                        "Could not remove Chimp recovery manifest {}: {error}",
                        directory.display()
                    ));
                }
            }
        } else {
            let bytes = serde_json::to_vec_pretty(&manifest)
                .map_err(|error| format!("Could not encode Chimp recovery manifest: {error}"))?;
            let path = directory.join("manifest.json");
            crate::core::fs_atomic::write_atomic(&path, &bytes)
            .map_err(|error| format!("Could not save {}: {error}", path.display()))?;
        }
        // The manifest is the recovery authority. Once it no longer names the
        // packages, stale payload cleanup cannot make discarded edits return.
        for filename in removed_files {
            let _ = fs::remove_file(directory.join(filename));
        }
        if manifest.packages.is_empty() {
            let _ = fs::remove_dir(&directory);
        }
        Ok(())
    }

    pub(in crate::app) fn open_chimp_discard_prompt(
        &mut self,
        kit_index: usize,
        packages: Vec<String>,
        pending_action: Option<PendingCloseAction>,
        error: Option<String>,
    ) {
        if packages.is_empty() {
            self.model.warning("Chimp has no modified packages");
            return;
        }
        self.dialogs.open(ChimpDiscardPrompt {
            kit: self.model.kits[kit_index].id,
            packages,
            pending_action,
            error,
        });
    }

    pub(super) fn discard_chimp_packages(
        &mut self,
        kit_index: usize,
        packages: &[String],
    ) -> Result<usize, String> {
        if self.chimp.chimp_writes.contains_key(&self.model.kits[kit_index].id) {
            return Err("A Chimp save is still running; discard once it finishes".to_owned());
        }
        let world = match &self.model.kits[kit_index].chimp.mount {
            ChimpMount::Ready(world) => Some(world.clone()),
            _ => None,
        };
        let mut restored = Vec::new();
        // Documents the mounted world cannot give back: none is mounted, or a
        // remount left the package in no container. Their edits are dropped
        // with the document. Refusing instead held a close prompt open for
        // good, since such a document cannot be saved either.
        let mut dropped = Vec::new();
        for package in packages {
            let Some(document) = self.model.kits[kit_index].chimp.documents.get(package) else {
                continue;
            };
            if !document.dirty {
                continue;
            }
            let Some(world) = world.as_ref().filter(|_| !document.orphaned) else {
                dropped.push(package.clone());
                continue;
            };
            let shown = self.views[self.model.kits[kit_index].id]
                .chimp
                .documents
                .get(package)
                .map(|pane| (pane.selected_export, pane.view));
            let (replacement, mut pane) = load_chimp_document_with_pane(world, package)
                .map_err(|error| format!("Could not restore {package}: {error}"))?;
            if let Some((selected_export, view)) = shown {
                pane.selected_export = selected_export.min(replacement.exports.len().saturating_sub(1));
                pane.view = view;
            }
            restored.push((package.clone(), replacement, pane));
        }

        self.clear_chimp_recovery_packages(kit_index, packages)?;
        let restored_count = restored.len() + dropped.len();
        for (package, document, pane) in restored {
            self.insert_chimp_document(kit_index, package, document, pane);
        }
        for package in &dropped {
            self.close_chimp_document_pane(kit_index, package);
            self.remove_chimp_document(kit_index, package);
        }
        Ok(restored_count)
    }

    pub(super) fn begin_chimp_open_package(
        &mut self,
        kit_index: usize,
        package: String,
        ctx: &egui::Context,
    ) {
        if self.model.kits[kit_index].documents_contains_chimp(&package) {
            self.open_chimp_document_pane(kit_index, &package);
            return;
        }
        self.model.kits[kit_index].chimp.selected_package = Some(package.clone());
        // Checked before the package is marked loading: an entry for a load
        // that never starts is never removed, and it reads as an activity that
        // refuses container writes until the next reset.
        let ChimpMount::Ready(world) = &self.model.kits[kit_index].chimp.mount else {
            return;
        };
        let world = world.clone();
        if !self.model.kits[kit_index]
            .chimp
            .loading_packages
            .insert(package.clone())
        {
            return;
        }
        let stamp = KitStamp {
            kit: self.model.kits[kit_index].id,
            generation: self.model.kits[kit_index].generation,
        };
        let mount = self.model.kits[kit_index].chimp.mount_request;
        let panic_package = package.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::ChimpPackageLoaded {
                stamp,
                mount,
                result: load_chimp_document_with_pane(&world, &package).map(Box::new),
                package,
            },
            move |error| WorkerMessage::ChimpPackageLoaded {
                stamp,
                mount,
                package: panic_package,
                result: Err(error),
            },
        );
    }

    /// Start a sweep for the packages that import `package`.
    ///
    /// On a worker because there is no reverse index in the paks: the only way
    /// to answer it is to read every mounted header, which is the same cost as
    /// the type index at mount and far too much for a draw.
    pub(super) fn begin_chimp_referrer_scan(
        &mut self,
        kit_index: usize,
        package: String,
        ctx: &egui::Context,
    ) {
        let ChimpMount::Ready(world) = &self.model.kits[kit_index].chimp.mount else {
            return;
        };
        let world = world.clone();
        let Some(pane) = self.views[self.model.kits[kit_index].id].chimp.documents.get_mut(&package) else {
            return;
        };
        if matches!(pane.referrers, ChimpReferrerState::Scanning) {
            return;
        }
        pane.referrers = ChimpReferrerState::Scanning;
        let stamp = KitStamp {
            kit: self.model.kits[kit_index].id,
            generation: self.model.kits[kit_index].generation,
        };
        let mount = self.model.kits[kit_index].chimp.mount_request;
        // A scan that panicked used to leave the document `Scanning` for good,
        // which also refuses a second scan.
        let panic_package = package.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::ChimpReferrersScanned {
                stamp,
                mount,
                scan: Ok(scan_chimp_referrers(&world, &package)),
                package,
            },
            move |error| WorkerMessage::ChimpReferrersScanned {
                stamp,
                mount,
                package: panic_package,
                scan: Err(format!("Searching for referrers failed: {error}")),
            },
        );
    }

    pub(in crate::app) fn handle_chimp_referrers_scanned(
        &mut self,
        stamp: KitStamp,
        mount: Option<u64>,
        package: &str,
        scan: Result<ChimpReferrerScan, String>,
    ) {
        let Some(index) = self.chimp_mount_current(stamp, mount) else {
            // The scan is over; left "scanning", its spinner ran for good and
            // a new scan was refused.
            if let Some(index) = self.model.resolve_kit(stamp.kit)
                && let Some(pane) = self.views[self.model.kits[index].id].chimp.documents.get_mut(package)
                && matches!(pane.referrers, ChimpReferrerState::Scanning)
            {
                pane.referrers = ChimpReferrerState::Idle;
            }
            return;
        };
        let state = match scan {
            Ok(scan) => ChimpReferrerState::Done(scan),
            Err(error) => {
                self.model.error(error);
                ChimpReferrerState::Idle
            }
        };
        if let Some(pane) = self.views[self.model.kits[index].id].chimp.documents.get_mut(package) {
            pane.referrers = state;
        }
    }

    pub(in crate::app) fn handle_chimp_package_loaded(
        &mut self,
        stamp: KitStamp,
        mount: Option<u64>,
        package: &str,
        result: Result<(ChimpDocument, ChimpDocumentUi), String>,
    ) {
        // No longer loading, current or not: left marked, the package could
        // never be opened again.
        if let Some(index) = self.model.resolve_kit(stamp.kit) {
            self.model.kits[index].chimp.loading_packages.remove(package);
        }
        let Some(index) = self.chimp_mount_current(stamp, mount) else {
            self.model.warning(format!("{package} finished loading after the workspace changed; open it again."));
            return;
        };
        match result {
            Ok((document, pane)) => {
                self.insert_chimp_document(index, package.to_owned(), document, pane);
                self.open_chimp_document_pane(index, package);
            }
            Err(error) => self.model.error(error),
        }
        if self.model.kits[index].chimp.loading_packages.is_empty()
            && let Some(active) = self.model.kits[index].restore.pending_restore_active_chimp_package.take()
            && self.model.kits[index].documents_contains_chimp(&active)
        {
            self.model.kits[index].chimp.selected_package = Some(active.clone());
            self.open_chimp_document_pane(index, &active);
        }
    }

    /// Close one Chimp package pane and drop its document.
    ///
    /// Returns `false` when the package was kept because it holds unsaved
    /// edits. Chimp has no save-changes prompt of its own — a dirty package
    /// simply refuses to close — so the caller reports that, since one blocked
    /// package in a "close all" is not worth a message per package.
    pub(in crate::app) fn close_chimp_package(&mut self, kit_index: usize, package: &str) -> bool {
        if self.model.kits[kit_index]
            .chimp
            .documents
            .get(package)
            .is_some_and(|document| document.dirty)
        {
            return false;
        }
        self.close_chimp_document_pane(kit_index, package);
        self.remove_chimp_document(kit_index, package);
        true
    }
}

/// The recovery manifest's packages that are not open in `chimp` already.
///
/// Recovery runs on every mount, and a kit remounts while documents are open:
/// after a save over a mounted container, a USMAP change, a write lease. The
/// open document is newer than its last checkpoint (it holds every edit since,
/// its view and its place), so replacing it with the checkpoint lost the
/// latest edits. Only a package nothing has open is restored.
fn chimp_recovery_still_closed(
    chimp: &ChimpState,
    packages: HashMap<String, String>,
) -> Vec<(String, String)> {
    let mut packages: Vec<(String, String)> = packages
        .into_iter()
        .filter(|(package, _)| !chimp.documents.contains_key(package))
        .collect();
    packages.sort();
    packages
}

fn sorted_unique_dirty_chimp_keys<'a>(
    documents: impl IntoIterator<Item = (&'a str, bool)>,
) -> Vec<String> {
    let mut packages = documents
        .into_iter()
        .filter(|&(_key, dirty)| dirty).map(|(key, _dirty)| key.to_owned())
        .collect::<Vec<_>>();
    packages.sort();
    packages.dedup();
    packages
}

impl Model {
    fn chimp_recovery_dir(&self, kit_index: usize) -> Option<PathBuf> {
        let root = match &self.kits.get(kit_index)?.source.as_ref()?.source {
            TagSource::IoStoreContainerSet { root, .. } => root,
            _ => return None,
        };
        Some(crate::core::storage::data_path(&chimp_recovery_dir_name(root)))
    }

    pub(in crate::app) fn chimp_dirty_packages(&self, kit_index: usize) -> Vec<String> {
        sorted_unique_dirty_chimp_keys(
            self.kits[kit_index]
                .chimp
                .documents
                .iter()
                .map(|(key, document)| (key.as_str(), document.dirty)),
        )
    }

    /// The kit's Chimp recovery manifest: `Ok(None)` when there is none, an
    /// error when one is there and cannot be read. The two used to be the same
    /// `None`, and a checkpoint then started from an empty manifest and wrote it
    /// over the unreadable one -- dropping every other package's recovery entry.
    fn load_chimp_recovery_manifest(
        &self,
        kit_index: usize,
    ) -> Result<Option<(PathBuf, ChimpRecoveryManifest)>, String> {
        let Some(directory) = self.chimp_recovery_dir(kit_index) else {
            return Ok(None);
        };
        let path = directory.join("manifest.json");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("Could not read the Chimp recovery manifest {}: {error}", path.display())),
        };
        let manifest = serde_json::from_str(&text).map_err(|error| {
            format!("The Chimp recovery manifest {} could not be read ({error}); it is left as it is", path.display())
        })?;
        Ok(Some((directory, manifest)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::shell::apply_next_worker_message;

    /// The recovery folder's name is part of the saved format: the first 12
    /// bytes of the SHA-256 of the root's spelling, in lowercase hex. Pinned to
    /// a hash worked out outside the app, so the fixture that calls this cannot
    /// agree with a changed derivation unnoticed.
    #[test]
    fn a_chimp_recovery_folder_is_named_by_the_roots_hash() {
        assert_eq!(
            chimp_recovery_dir_name(Path::new(r"C:\Games\Halo\Content\Paks")),
            "chimp-recovery-1a758e34c4eada8da00b1461"
        );
    }

    /// Edits schedule one recovery checkpoint for when they pause, instead of
    /// a full rebuild and write per keystroke.
    #[test]
    fn a_chimp_checkpoint_waits_for_edits_to_pause() {
        let mut app = Baboon::for_test();
        let mut document = rename_fixture();
        document.checkpoint_due = Some(5.0);
        app.model.kits[0]
            .chimp
            .documents
            .insert("/Game/Test/Thing".to_owned(), document);
        let ctx = egui::Context::default();
        let due_at = |time: f64, app: &mut Baboon| {
            let _ = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |_| app.run_due_chimp_checkpoints(0, &ctx),
            );
            app.model.kits[0].chimp.documents["/Game/Test/Thing"].checkpoint_due
        };

        assert_eq!(
            due_at(4.0, &mut app),
            Some(5.0),
            "still editing: nothing yet"
        );
        assert_eq!(due_at(6.0, &mut app), None, "paused: checkpointed once");
    }

    /// While the window is minimized eframe runs `App::logic` and no UI pass,
    /// and egui's clock stays at the last frame shown. A checkpoint that falls
    /// due then is still written, on the clock eframe stamps on the input.
    #[test]
    fn a_checkpoint_falls_due_while_the_window_is_hidden() {
        let mut app = Baboon::for_test();
        let mut document = rename_fixture();
        document.checkpoint_due = Some(5.0);
        app.model.kits[0]
            .chimp
            .documents
            .insert("/Game/Test/Thing".to_owned(), document);
        let ctx = egui::Context::default();
        let shown = egui::RawInput {
            time: Some(1.0),
            ..Default::default()
        };
        let _ = crate::app::run_ui_test(&ctx, shown, |_| {});
        let mut hidden = egui::RawInput {
            time: Some(6.0),
            ..Default::default()
        };
        hidden
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .minimized = Some(true);
        let due = |app: &Baboon| app.model.kits[0].chimp.documents["/Game/Test/Thing"].checkpoint_due;

        // egui alone still reads 1.0, so nothing is due yet.
        let _ = ctx.run_logic(&hidden, |ctx| app.run_logic(ctx));
        assert_eq!(due(&app), Some(5.0), "egui's clock does not move while hidden");

        eframe::App::raw_input_hook(&mut app, &ctx, &mut hidden);
        let _ = ctx.run_logic(&hidden, |ctx| app.run_logic(ctx));
        assert_eq!(due(&app), None, "checkpointed on eframe's clock");
    }

    /// A remount re-runs recovery while documents are still open. The open
    /// document is newer than its checkpoint, so it must be left alone; only a
    /// package nothing has open is restored.
    #[test]
    fn recovery_on_remount_leaves_open_documents_alone() {
        let mut app = Baboon::for_test();
        let mut open = rename_fixture();
        open.dirty = true;
        open.edits = 7;
        app.model.kits[0]
            .chimp
            .documents
            .insert("/Game/Test/Thing".to_owned(), open);
        let manifest = HashMap::from([
            ("/Game/Test/Thing".to_owned(), "aaaa.uasset".to_owned()),
            ("/Game/Test/Closed".to_owned(), "bbbb.uasset".to_owned()),
        ]);

        let restoring = chimp_recovery_still_closed(&app.model.kits[0].chimp, manifest.clone());
        assert_eq!(
            restoring,
            [("/Game/Test/Closed".to_owned(), "bbbb.uasset".to_owned())]
        );

        // With nothing open, both come back.
        app.model.kits[0].chimp.documents.clear();
        assert_eq!(
            chimp_recovery_still_closed(&app.model.kits[0].chimp, manifest).len(),
            2
        );
    }

    #[test]
    fn chimp_discard_uses_dirty_document_keys_for_prompts() {
        assert_eq!(
            sorted_unique_dirty_chimp_keys([
                ("/Game/ZetaRequestedKey", true),
                ("/Game/AlphaRequestedKey", true),
                ("/Game/CleanRequestedKey", false),
            ]),
            ["/Game/AlphaRequestedKey", "/Game/ZetaRequestedKey"]
        );
    }

    #[test]
    fn recovery_manifest_round_trips_package_files() {
        let manifest = ChimpRecoveryManifest {
            source: "Paks".to_owned(),
            packages: HashMap::from([("/Game/UI/Probe".to_owned(), "012345.uasset".to_owned())]),
        };
        let bytes = serde_json::to_vec(&manifest).unwrap();
        let restored: ChimpRecoveryManifest = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.source, "Paks");
        assert_eq!(
            restored.packages.get("/Game/UI/Probe").map(String::as_str),
            Some("012345.uasset")
        );
    }

    /// The saved sample in `testdata/compat`: its folder is the one this
    /// build would look in for its root, and its manifest still parses.
    #[test]
    fn compat_chimp_recovery_sample() {
        let chimp = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/compat/samples/chimp");
        let directory = fs::read_dir(&chimp)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .find(|path| path.is_dir())
            .expect("a recovery folder");
        let manifest: ChimpRecoveryManifest =
            serde_json::from_slice(&fs::read(directory.join("manifest.json")).unwrap())
                .expect("manifest");
        assert_eq!(
            directory.file_name().unwrap().to_string_lossy(),
            chimp_recovery_dir_name(Path::new(&manifest.source))
        );
        assert_ne!(
            chimp_recovery_dir_name(Path::new(&manifest.source.replace('\\', "/"))),
            chimp_recovery_dir_name(Path::new(&manifest.source)),
            "the spelling is hashed as is"
        );
        assert_eq!(manifest.packages.len(), 1);
        for filename in manifest.packages.values() {
            assert!(directory.join(filename).is_file(), "{filename}");
        }
    }

    fn stamp(app: &Baboon) -> KitStamp {
        KitStamp {
            kit: app.model.kits[0].id,
            generation: app.model.kits[0].generation,
        }
    }

    fn int(document: &ChimpDocument, property: &str) -> i64 {
        match first_value(document, property) {
            PropValue::Int(value) => *value,
            other => panic!("{property} is {other:?}"),
        }
    }

    /// Edit `Count` on `package` the way the pane does: dirty, counted, and
    /// due a checkpoint.
    fn edit_count(app: &mut Baboon, package: &str, value: i64) {
        let document = app.model.kits[0].chimp.documents.get_mut(package).unwrap();
        set_first_value(document, "Count", PropValue::Int(value));
        document.dirty = true;
        document.edits += 1;
        document.checkpoint_due = Some(0.0);
    }

    /// What holds a kit's world is named for that kit: another kit's level
    /// export is not this kit's, and a running save is.
    #[test]
    fn a_kits_activity_names_only_the_jobs_holding_its_own_world() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[]);
        let kit = app.model.kits[0].id;
        app.chimp.chimp_level_job = Some(ChimpLevelJob::for_test(1, KitId(kit.0 + 1)));
        assert_eq!(app.chimp_activity(0), "mounted");
        app.chimp.chimp_level_job = Some(ChimpLevelJob::for_test(1, kit));
        assert_eq!(app.chimp_activity(0), "exporting a level");
        app.chimp.chimp_level_job = None;
        app.chimp.chimp_writes.insert(kit, None);
        assert_eq!(app.chimp_activity(0), "saving packages");
    }

    /// A referrer scan and an export running on a clone of the kit's world
    /// are named too, and an export stops counting once it reports. Both
    /// used to fall through to "mounted", which nobody can act on.
    #[test]
    fn a_kits_activity_names_referrer_scans_and_world_exports() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let kit = app.model.kits[0].id;
        app.chimp_pane_mut(0, THING).referrers = ChimpReferrerState::Scanning;
        assert_eq!(app.chimp_activity(0), "searching for referrers");
        app.chimp_pane_mut(0, THING).referrers = ChimpReferrerState::Idle;
        assert_eq!(app.chimp_activity(0), "mounted");

        app.spawn_chimp_world_export(kit, &egui::Context::default(), || Ok("Extracted".to_owned()));
        app.chimp.exports_in_flight.insert(KitId(kit.0 + 1), 1);
        assert_eq!(app.chimp_activity(0), "exporting from packages");
        assert!(apply_next_worker_message(&mut app));
        assert_eq!(app.model.status, "Extracted");
        assert_eq!(app.chimp_activity(0), "mounted", "another kit's export is not this kit's");
    }

    /// Opening a package reads it on a worker and lands it as a decoded,
    /// clean document in a focused pane. A second open of the same package
    /// focuses the pane without reading it again.
    #[test]
    fn opening_a_package_decodes_it_into_a_clean_focused_pane() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[]);
        let ctx = egui::Context::default();
        app.begin_chimp_open_package(0, THING.to_owned(), &ctx.clone());
        assert!(app.model.kits[0].chimp.loading_packages.contains(THING));
        assert_eq!(app.model.kits[0].chimp.selected_package.as_deref(), Some(THING));
        assert_eq!(app.chimp_activity(0), "loading a package");

        assert!(apply_next_worker_message(&mut app));
        let chimp = &app.model.kits[0].chimp;
        assert!(chimp.loading_packages.is_empty());
        assert_eq!(chimp.open_packages, [THING]);
        assert_eq!(chimp.selected_package.as_deref(), Some(THING));
        let document = &chimp.documents[THING];
        assert_eq!(document.package, THING);
        assert!(!document.dirty);
        assert_eq!(document.edits, 0);
        assert_eq!(document.checkpoint_due, None);
        assert!(document.mesh_kind.is_none());
        assert_eq!(document.original, install.world.read_package(THING).unwrap());
        let pane = app.chimp_pane(0, THING);
        assert_eq!(pane.view, ChimpDocumentView::Document);
        assert_eq!(pane.selected_export, 0);
        assert!(pane.texture_previews.is_empty());
        assert!(!pane.document_text_dirty && !pane.metadata_text_dirty);
        assert!(pane.document_text.contains("Warthog"));
        assert!(pane.metadata_text.contains("pakchunk0-Windows.utoc"));
        assert_eq!(int(document, "Count"), 7);
        assert_eq!(app.chimp_activity(0), "mounted");

        app.begin_chimp_open_package(0, THING.to_owned(), &ctx);
        assert!(app.model.kits[0].chimp.loading_packages.is_empty());
        assert!(app.rx.try_recv().is_err(), "nothing was read again");
    }

    /// Opening a package while the mount is not ready starts nothing, so it
    /// must not leave the package marked loading: that would refuse container
    /// writes until the next reset.
    #[test]
    fn opening_a_package_before_the_mount_is_ready_leaves_nothing_loading() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[]);
        app.model.kits[0].chimp.mount = ChimpMount::Loading;
        app.begin_chimp_open_package(0, THING.to_owned(), &egui::Context::default());
        assert!(app.model.kits[0].chimp.loading_packages.is_empty());
        assert!(app.rx.try_recv().is_err(), "nothing was started");
    }

    /// Applying the USMAP already in use changes nothing: no workspace is
    /// remounted, so no open package is dropped.
    #[test]
    fn reapplying_the_current_usmap_remounts_nothing() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let current = app.model.prefs.chimp_usmap_path.clone();
        app.apply_chimp_usmap_path(current, &egui::Context::default());
        assert_eq!(app.model.status, "Chimp is already using that USMAP.");
        assert!(app.model.kits[0].chimp.documents.contains_key(THING), "the open package is kept");
    }

    /// A package the mount does not provide fails to open with a status, and
    /// is not left loading.
    #[test]
    fn opening_a_missing_package_reports_it_and_stops_loading() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[]);
        app.begin_chimp_open_package(0, "/Game/Test/Missing".to_owned(), &egui::Context::default());
        assert!(apply_next_worker_message(&mut app));
        assert!(app.model.kits[0].chimp.loading_packages.is_empty());
        assert!(app.model.kits[0].chimp.documents.is_empty());
        assert_eq!(app.model.status, "/Game/Test/Missing is not mounted");
    }

    /// A checkpoint rebuilds the edited package, writes it under a name
    /// derived from the package, and records it in the manifest against the
    /// kit's Paks root.
    #[test]
    fn a_checkpoint_writes_the_edited_package_and_names_it_in_the_manifest() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        edit_count(&mut app, THING, 42);
        let ctx = egui::Context::default();
        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                time: Some(1.0),
                ..Default::default()
            },
            |ui| app.run_due_chimp_checkpoints(0, ui.ctx()),
        );
        assert_eq!(app.model.kits[0].chimp.documents[THING].checkpoint_due, None);

        let directory = app.model.chimp_recovery_dir(0).unwrap();
        assert_eq!(directory, install.recovery_dir());
        let manifest: ChimpRecoveryManifest =
            serde_json::from_slice(&fs::read(directory.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest.source, install.root.display().to_string());
        let filename = format!(
            "{}.uasset",
            Sha256::digest(THING.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        );
        assert_eq!(
            manifest.packages,
            HashMap::from([(THING.to_owned(), filename.clone())])
        );
        let written = fs::read(directory.join(&filename)).unwrap();
        let document = &app.model.kits[0].chimp.documents[THING];
        assert_eq!(
            written,
            rebuild_chimp_document(&install.world, document).unwrap().0,
            "the checkpoint is the rebuilt package"
        );
        let reread =
            decode_chimp_document(&install.world, document.provider.clone(), written).unwrap();
        assert_eq!(int(&reread, "Count"), 42);
        assert_eq!(app.model.status, "Ready", "a checkpoint that worked says nothing");

        app.clear_chimp_recovery_packages(0, &[THING.to_owned()])
            .unwrap();
        assert!(!directory.exists(), "the last package out removes the folder");
    }

    /// A clean document with a checkpoint still due (a save that settled
    /// before the timer) writes no recovery copy, so it does not come back as
    /// an unsaved edit on the next launch.
    #[test]
    fn a_clean_document_writes_no_recovery_copy() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let document = app.model.kits[0].chimp.documents.get_mut(THING).unwrap();
        document.dirty = false;
        document.checkpoint_due = Some(0.0);
        app.flush_all_chimp_checkpoints();
        assert_eq!(app.model.kits[0].chimp.documents[THING].checkpoint_due, None);
        assert!(!app.model.chimp_recovery_dir(0).unwrap().exists());
    }

    /// A checkpoint with nothing mounted is not an error and writes nothing,
    /// but stays due, so it is written once the mount is ready again rather
    /// than lost until the next edit.
    #[test]
    fn a_checkpoint_without_a_mount_waits_for_the_mount() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        edit_count(&mut app, THING, 42);
        let mount = std::mem::replace(&mut app.model.kits[0].chimp.mount, ChimpMount::Idle);
        app.flush_all_chimp_checkpoints();
        assert_eq!(app.model.kits[0].chimp.documents[THING].checkpoint_due, Some(0.0));
        assert!(!app.model.chimp_recovery_dir(0).unwrap().exists());
        assert_eq!(app.model.status, "Ready");

        app.model.kits[0].chimp.mount = mount;
        app.flush_all_chimp_checkpoints();
        assert_eq!(app.model.kits[0].chimp.documents[THING].checkpoint_due, None);
        assert!(app.model.chimp_recovery_dir(0).unwrap().exists(), "written once mounted");
    }

    /// Mounting restores a checkpointed edit that nothing has open, against
    /// the shipped bytes as its discard baseline. A later remount, with that
    /// document open and edited further, leaves it alone.
    #[test]
    fn a_mount_restores_a_closed_checkpoint_and_a_remount_keeps_the_open_one() {
        let install = SyntheticInstall::new();
        let mut first = install.app_with_open(&[THING]);
        edit_count(&mut first, THING, 42);
        first.flush_all_chimp_checkpoints();

        let mut app = Baboon::for_test();
        app.model.kits[0].source = Some(install.source());
        let ctx = egui::Context::default();
        app.model.kits[0].chimp.mount_request = Some(1);
        app.handle_chimp_mounted(stamp(&app), 1, Ok(install.world.clone()), &ctx.clone());
        assert!(matches!(app.model.kits[0].chimp.mount, ChimpMount::Ready(_)));
        assert!(app.views[app.model.kits[0].id].chimp.type_indexing);
        assert_eq!(app.chimp_activity(0), "indexing package types");
        assert_eq!(app.model.status, "Chimp recovered 1 unsaved package edit(s)");
        let chimp = &app.model.kits[0].chimp;
        assert_eq!(chimp.open_packages, [THING]);
        let document = &chimp.documents[THING];
        assert!(document.dirty);
        assert_eq!(int(document, "Count"), 42);
        assert_eq!(
            document.original,
            install.world.read_package(THING).unwrap(),
            "the discard baseline is the shipped package, not the checkpoint"
        );
        // The header came from the checkpoint, so the struct resolver reads
        // the checkpoint's bytes, not the shipped ones at the checkpoint's
        // offsets.
        let checkpoint = rebuild_chimp_document(&install.world, document).unwrap().0;
        assert_ne!(document.decoded_bytes(), document.original.as_slice());
        assert_eq!(document.decoded_bytes(), checkpoint.as_slice());

        edit_count(&mut app, THING, 43);
        app.model.kits[0]
            .chimp
            .documents
            .get_mut(THING)
            .unwrap()
            .checkpoint_due = None;
        app.model.kits[0].chimp.mount_request = Some(1);
        app.handle_chimp_mounted(stamp(&app), 1, Ok(install.world.clone()), &ctx);
        assert_eq!(int(&app.model.kits[0].chimp.documents[THING], "Count"), 43);
        assert_eq!(
            app.model.status, "Chimp indexed 2 Unreal packages and 0 pak files",
            "nothing was restored over the open document"
        );
        app.clear_chimp_recovery_packages(0, &[THING.to_owned()])
            .unwrap();
    }

    /// A recovery entry for a package the mount no longer provides is
    /// reported and left on disk for a later mount.
    #[test]
    fn a_checkpoint_for_an_unmounted_package_is_reported_and_kept() {
        let install = SyntheticInstall::new();
        let mut first = install.app_with_open(&[THING]);
        edit_count(&mut first, THING, 42);
        first.flush_all_chimp_checkpoints();
        let directory = first.model.chimp_recovery_dir(0).unwrap();
        let mut manifest: ChimpRecoveryManifest =
            serde_json::from_slice(&fs::read(directory.join("manifest.json")).unwrap()).unwrap();
        let file = manifest.packages.remove(THING).unwrap();
        manifest
            .packages
            .insert("/Game/Test/Gone".to_owned(), file.clone());
        fs::write(
            directory.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();

        let mut app = Baboon::for_test();
        app.model.kits[0].source = Some(install.source());
        app.model.kits[0].chimp.mount_request = Some(1);
        app.handle_chimp_mounted(
            stamp(&app),
            1,
            Ok(install.world.clone()),
            &egui::Context::default(),
        );
        assert!(app.model.kits[0].chimp.documents.is_empty());
        assert_eq!(
            app.model.status,
            "Chimp recovered 0 unsaved package edit(s); 1 could not be restored \
             (/Game/Test/Gone is no longer mounted)"
        );
        assert!(directory.join(&file).exists(), "kept for a later mount");
        app.clear_chimp_recovery_packages(0, &["/Game/Test/Gone".to_owned()])
            .unwrap();
    }

    /// A failed mount records its error and says so.
    #[test]
    fn a_failed_mount_is_recorded() {
        let install = SyntheticInstall::new();
        let mut app = Baboon::for_test();
        app.model.kits[0].source = Some(install.source());
        app.model.kits[0].chimp.mount_request = Some(1);
        app.handle_chimp_mounted(
            stamp(&app),
            1,
            Err("no containers".to_owned()),
            &egui::Context::default(),
        );
        assert!(matches!(&app.model.kits[0].chimp.mount, ChimpMount::Failed(error) if error == "no containers"));
        assert_eq!(app.model.status, "Chimp could not open: no containers");
    }

    /// A mount re-resolves open documents' providers, and marks one the
    /// mount no longer provides as orphaned rather than leaving it pointing
    /// at whatever container now sits at its old index.
    #[test]
    fn a_remount_orphans_a_document_its_containers_no_longer_provide() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let mut stray = install.document(OTHER);
        stray.package = "/Game/Test/Gone".to_owned();
        stray.provider.container = 7;
        app.model.kits[0]
            .chimp
            .documents
            .insert("/Game/Test/Gone".to_owned(), stray);
        app.model.kits[0]
            .chimp
            .documents
            .get_mut(THING)
            .unwrap()
            .provider
            .container = 3;
        app.model.kits[0].chimp.mount_request = Some(1);
        app.handle_chimp_mounted(
            stamp(&app),
            1,
            Ok(install.world.clone()),
            &egui::Context::default(),
        );
        let documents = &app.model.kits[0].chimp.documents;
        assert!(!documents[THING].orphaned);
        assert_eq!(documents[THING].provider.container, 0);
        assert!(documents["/Game/Test/Gone"].orphaned);
        assert_eq!(
            app.model.status,
            "1 open Chimp package(s) are no longer in the mounted containers: /Game/Test/Gone"
        );
    }

    /// The packages a saved session had open reopen once the mount lands;
    /// missing ones are counted, and the one that was active is focused once
    /// every load has answered.
    #[test]
    fn a_mount_reopens_the_saved_session_packages() {
        let install = SyntheticInstall::new();
        let mut app = Baboon::for_test();
        app.model.kits[0].source = Some(install.source());
        app.model.kits[0].restore.pending_restore_chimp_packages = vec![
            THING.to_owned(),
            "/Game/Test/Missing".to_owned(),
            OTHER.to_owned(),
        ];
        app.model.kits[0].restore.pending_restore_active_chimp_package = Some(THING.to_owned());
        app.model.kits[0].chimp.mount_request = Some(1);
        app.handle_chimp_mounted(
            stamp(&app),
            1,
            Ok(install.world.clone()),
            &egui::Context::default(),
        );
        assert_eq!(
            app.model.status,
            "Reopening 2 Chimp package(s); 1 saved package(s) are missing"
        );
        assert_eq!(app.model.kits[0].chimp.loading_packages.len(), 2);
        apply_until(&mut app, |app| app.model.kits[0].chimp.loading_packages.is_empty());
        let chimp = &app.model.kits[0].chimp;
        assert!(chimp.loading_packages.is_empty());
        assert_eq!(chimp.documents.len(), 2);
        let mut open = chimp.open_packages.clone();
        open.sort();
        assert_eq!(open, [OTHER, THING]);
        assert_eq!(chimp.selected_package.as_deref(), Some(THING));
        assert!(app.model.kits[0].restore.pending_restore_active_chimp_package.is_none());
        assert!(app.model.kits[0].restore.pending_restore_chimp_packages.is_empty());
    }

    /// Changing the USMAP is refused while anything is modified, and
    /// otherwise remounts the workspace from scratch on a worker: the mount,
    /// then the package-type index.
    #[test]
    fn changing_the_usmap_remounts_unless_something_is_modified() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        app.model.prefs.enable_chimp = true;
        // A custom mapping in use, so going back to the bundled one is a change.
        app.model.prefs.chimp_usmap_path = Some(PathBuf::from("custom.usmap"));
        let ctx = egui::Context::default();
        edit_count(&mut app, THING, 42);
        app.apply_chimp_usmap_path(None, &ctx.clone());
        assert_eq!(
            app.model.status,
            "Build or discard modified Chimp packages before changing the USMAP."
        );
        assert!(app.model.kits[0].chimp.documents.contains_key(THING));
        assert!(matches!(app.model.kits[0].chimp.mount, ChimpMount::Ready(_)));

        app.model.kits[0].chimp.documents.get_mut(THING).unwrap().dirty = false;
        app.apply_chimp_usmap_path(None, &ctx);
        assert_eq!(
            app.model.status,
            "Using the bundled Campaign Evolved USMAP; remounting Chimp"
        );
        assert!(
            app.model.kits[0].chimp.documents.is_empty(),
            "a remount starts the workspace over"
        );
        assert!(matches!(app.model.kits[0].chimp.mount, ChimpMount::Loading));
        assert_eq!(app.chimp_activity(0), "still mounting");

        // The mount and the type index behind it may land in one frame.
        apply_until(&mut app, |app| {
            !matches!(app.model.kits[0].chimp.mount, ChimpMount::Loading) && !app.views[app.model.kits[0].id].chimp.type_indexing
        });
        if let ChimpMount::Failed(error) = &app.model.kits[0].chimp.mount {
            panic!("the remount failed: {error}");
        }
        let ChimpMount::Ready(world) = &app.model.kits[0].chimp.mount else {
            unreachable!()
        };
        assert_eq!(world.packages().len(), 2);
        let chimp = &app.views[app.model.kits[0].id].chimp;
        assert!(!chimp.type_indexing);
        // The synthetic class is a package import, which the type index does
        // not classify.
        assert_eq!(chimp.package_types, [None, None]);
        assert_eq!(
            app.model.status,
            "Chimp classified 0 packages into 0 Unreal file types"
        );
    }

    /// Discarding returns a modified package to its shipped bytes, keeps the
    /// view it was on, and drops its checkpoint.
    #[test]
    fn discarding_restores_the_shipped_package_and_drops_its_checkpoint() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING, OTHER]);
        edit_count(&mut app, THING, 42);
        app.chimp_pane_mut(0, THING).view = ChimpDocumentView::Properties;
        app.flush_all_chimp_checkpoints();
        let directory = app.model.chimp_recovery_dir(0).unwrap();
        assert!(directory.join("manifest.json").exists());
        assert_eq!(app.model.chimp_dirty_packages(0), [THING]);

        assert_eq!(
            app.discard_chimp_packages(0, &[THING.to_owned(), OTHER.to_owned()]),
            Ok(1),
            "only the modified package is restored"
        );
        let document = &app.model.kits[0].chimp.documents[THING];
        assert!(!document.dirty);
        assert_eq!(document.edits, 0);
        assert_eq!(int(document, "Count"), 7);
        assert_eq!(app.chimp_pane(0, THING).view, ChimpDocumentView::Properties);
        assert!(!directory.exists());
        assert!(app.model.chimp_dirty_packages(0).is_empty());
        assert_eq!(app.discard_chimp_packages(0, &[THING.to_owned()]), Ok(0));
    }

    /// A recovery manifest that is there but cannot be read is left alone: a
    /// checkpoint refuses rather than replacing it with one that names only the
    /// package being checkpointed, which dropped every other recovery entry.
    #[test]
    fn an_unreadable_recovery_manifest_is_not_overwritten() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let directory = app.model.chimp_recovery_dir(0).unwrap();
        fs::create_dir_all(&directory).unwrap();
        let manifest = directory.join("manifest.json");
        fs::write(&manifest, b"{ \"source\": truncated mid-wri").unwrap();
        edit_count(&mut app, THING, 42);

        let refused = app.checkpoint_chimp_document(0, THING);
        assert!(refused.as_ref().is_err_and(|error| error.contains("could not be read")), "{refused:?}");
        assert_eq!(fs::read(&manifest).unwrap(), b"{ \"source\": truncated mid-wri", "the unreadable manifest was overwritten");
        let _ = fs::remove_dir_all(&directory);
    }

    /// A discard waits for a running save, without touching the document.
    /// Unmounted, there is nothing to restore from, so the modified document
    /// is dropped rather than left to block a close it can never be saved
    /// for.
    #[test]
    fn a_discard_waits_for_a_save_and_drops_what_it_cannot_restore() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        edit_count(&mut app, THING, 42);
        let kit = app.model.kits[0].id;
        app.chimp.chimp_writes.insert(kit, None);
        assert_eq!(
            app.discard_chimp_packages(0, &[THING.to_owned()]),
            Err("A Chimp save is still running; discard once it finishes".to_owned())
        );
        app.chimp.chimp_writes.clear();
        assert_eq!(int(&app.model.kits[0].chimp.documents[THING], "Count"), 42);
        app.model.kits[0].chimp.mount = ChimpMount::Idle;
        assert_eq!(app.discard_chimp_packages(0, &[THING.to_owned()]), Ok(1));
        assert!(!app.model.kits[0].chimp.documents.contains_key(THING));
        assert!(app.model.chimp_dirty_packages(0).is_empty());
    }

    /// An orphaned modified document cannot be saved, nor restored from the
    /// world; Discard drops it so a close can go ahead.
    #[test]
    fn discarding_an_orphaned_modified_document_drops_it() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        edit_count(&mut app, THING, 42);
        app.model.kits[0].chimp.documents.get_mut(THING).unwrap().orphaned = true;
        assert_eq!(app.discard_chimp_packages(0, &[THING.to_owned()]), Ok(1));
        assert!(!app.model.kits[0].chimp.documents.contains_key(THING));
        assert!(!app.model.kits[0].chimp.open_packages.iter().any(|package| package == THING));
    }

    /// A modified package refuses to close; a clean one closes, taking its
    /// document and pane with it.
    #[test]
    fn a_modified_package_refuses_to_close() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING, OTHER]);
        edit_count(&mut app, THING, 42);
        assert!(!app.close_chimp_package(0, THING));
        assert!(app.model.kits[0].chimp.documents.contains_key(THING));
        assert!(app.close_chimp_package(0, OTHER));
        let chimp = &app.model.kits[0].chimp;
        assert!(!chimp.documents.contains_key(OTHER));
        assert_eq!(chimp.open_packages, [THING]);
        assert_eq!(chimp.selected_package.as_deref(), Some(THING));
    }

    /// The discard prompt needs something to discard.
    #[test]
    fn the_discard_prompt_opens_only_for_modified_packages() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        app.open_chimp_discard_prompt(0, Vec::new(), None, None);
        assert!(app.dialogs.get::<ChimpDiscardPrompt>().is_none());
        assert_eq!(app.model.status, "Chimp has no modified packages");
        app.open_chimp_discard_prompt(0, vec![THING.to_owned()], None, None);
        let prompt = app.dialogs.get::<ChimpDiscardPrompt>().unwrap();
        assert_eq!(prompt.kit, app.model.kits[0].id);
        assert_eq!(prompt.packages, [THING]);
    }

    /// The referrer sweep reads every other mounted header on a worker and
    /// lists the packages whose imports name the target.
    #[test]
    fn a_referrer_scan_finds_the_packages_that_import_the_target() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING, OTHER]);
        app.begin_chimp_referrer_scan(0, OTHER.to_owned(), &egui::Context::default());
        assert!(matches!(
            app.chimp_pane(0, OTHER).referrers,
            ChimpReferrerState::Scanning
        ));
        assert!(apply_next_worker_message(&mut app));
        let ChimpReferrerState::Done(scan) = &app.chimp_pane(0, OTHER).referrers else {
            panic!("the scan settled");
        };
        assert_eq!(scan.referrers, [THING]);
        assert_eq!((scan.scanned, scan.unreadable), (1, 0));

        app.begin_chimp_referrer_scan(0, THING.to_owned(), &egui::Context::default());
        assert!(apply_next_worker_message(&mut app));
        let ChimpReferrerState::Done(scan) = &app.chimp_pane(0, THING).referrers else {
            panic!("the scan settled");
        };
        assert!(scan.referrers.is_empty());
        assert_eq!(scan.scanned, 1);
    }

    /// A mount whose answer arrives after a tag edit moved the kit's generation
    /// is still the mount in flight: its world is taken and indexing finishes.
    /// Dropped as stale, it left the workspace "still mounting", refusing
    /// container writes, for the session.
    #[test]
    fn a_mount_outlasting_a_generation_bump_still_mounts() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[]);
        let ctx = egui::Context::default();
        app.model.prefs.enable_chimp = true;
        app.model.kits[0].chimp.mount = ChimpMount::Idle;
        app.begin_chimp_mount(0, &ctx);
        app.model.kits[0].entries_changed();
        apply_until(&mut app, |app| {
            matches!(app.model.kits[0].chimp.mount, ChimpMount::Ready(_))
                && !app.views[app.model.kits[0].id].chimp.type_indexing
        });
    }

    /// A package read from the mounted world is installed even when a new tag
    /// moved the generation meanwhile: the world it was read from is still
    /// the kit's.
    #[test]
    fn a_package_load_survives_a_generation_bump() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let kit = &app.model.kits[0];
        let stamp = KitStamp { kit: kit.id, generation: kit.generation };
        let mount = kit.chimp.mount_request;
        app.model.kits[0].entries_changed();
        let document = install.document(OTHER);
        let pane = install.pane(&document);
        app.handle_chimp_package_loaded(stamp, mount, OTHER, Ok((document, pane)));
        assert!(app.model.kits[0].chimp.documents.contains_key(OTHER));
    }

    /// A recovery failure stays in the status after the mount's later lines:
    /// the package-type index used to replace it before it could be read.
    #[test]
    fn a_recovery_failure_survives_the_type_index_status() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[]);
        let stamp = app.model.kit_stamp();
        let mount = next_chimp_mount_id();
        app.model.kits[0].chimp.mount_request = Some(mount);
        let id = app.model.kits[0].id;
        app.views[id].chimp.recovery_notice =
            Some("1 unsaved package edit(s) could not be restored (gone)".to_owned());
        let index = ChimpTypeIndex { package_types: Vec::new(), type_counts: BTreeMap::new(), failures: 0 };
        app.handle_chimp_types_indexed(stamp, mount, index);
        assert!(app.model.status.text().starts_with("Chimp classified"), "{}", app.model.status);
        assert!(app.model.status.text().contains("could not be restored (gone)"), "{}", app.model.status);
        assert!(app.views[id].chimp.recovery_notice.is_none(), "said, then let go");
    }

    /// A remount at the same generation (a USMAP change) has its own id, so
    /// the superseded mount's answers are not taken for it.
    #[test]
    fn a_superseded_mounts_answer_is_not_taken_for_the_current_one() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[]);
        let stamp = app.model.kit_stamp();
        let (old, new) = (next_chimp_mount_id(), next_chimp_mount_id());
        app.model.kits[0].chimp.mount_request = Some(new);
        let id = app.model.kits[0].id;
        app.views[id].chimp.type_indexing = true;
        let empty = || ChimpTypeIndex { package_types: Vec::new(), type_counts: BTreeMap::new(), failures: 0 };
        app.handle_chimp_types_indexed(stamp, old, empty());
        assert!(app.views[id].chimp.type_indexing, "the old mount's index is stale");
        app.handle_chimp_types_indexed(stamp, new, empty());
        assert!(!app.views[id].chimp.type_indexing);
    }

    /// A package load or referrer scan made stale still ends: the package can
    /// be opened again and the scan's spinner stops.
    #[test]
    fn stale_package_work_still_ends() {
        let install = SyntheticInstall::new();
        let mut app = install.app_with_open(&[THING]);
        let ctx = egui::Context::default();
        let kit = &app.model.kits[0];
        let stale = KitStamp { kit: kit.id, generation: kit.generation };
        // From a mount the kit no longer has.
        let gone = Some(u64::MAX);

        app.model.kits[0].chimp.loading_packages.insert(OTHER.to_owned());
        app.apply_worker_message(
            WorkerMessage::ChimpPackageLoaded { stamp: stale, mount: gone, package: OTHER.to_owned(), result: Err("late".to_owned()) },
            &ctx,
        );
        assert!(!app.model.kits[0].chimp.loading_packages.contains(OTHER), "it can be opened again");

        app.chimp_pane_mut(0, THING).referrers = ChimpReferrerState::Scanning;
        app.apply_worker_message(
            WorkerMessage::ChimpReferrersScanned { stamp: stale, mount: gone, package: THING.to_owned(), scan: Err("late".to_owned()) },
            &ctx,
        );
        assert!(matches!(app.chimp_pane(0, THING).referrers, ChimpReferrerState::Idle));
    }
}
