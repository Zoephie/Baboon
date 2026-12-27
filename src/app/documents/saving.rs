//! Saving tags: Save, Save As, the workers' save and export results, and
//! the paths a new or saved tag is written to.

use super::*;
use crate::app::mods::in_place::ContainerSaveRoute;
use crate::app::mods::in_place::container_save_route;
use crate::app::kits::KitMut;
use crate::app::tag_ops::rename_in_place::rekey_tag_in_kit;
use crate::core::document::ContentStamp;
use crate::core::source::rows::{KitTagRow, RowParts, row_of};
use crate::core::source::store::{instances, tag_key};
use crate::core::source::{IndexRowWrite, write_index_row_soon, write_saved_index_row_soon};
use blam_tags::{ChangeCause, ChangedParts, TagChange, TagHandle, TagVersion};

use std::time::Instant;
use std::fmt::Write as _;

impl Baboon {
    /// Applies `WorkerMessage::ExportFinished` to the application status.
    ///
    /// It leaves `chimp_level_job` alone: many exports share this message,
    /// and one finishing while a level export runs used to clear the level's
    /// progress and release the container-write guard while its worker was
    /// still reading. Only the level export's own message ends it.
    pub(in crate::app) fn handle_export_finished(&mut self, result: Result<String, String>) {
        self.model.set_status(match result {
            Ok(message) => Status::info(message),
            Err(error) => Status::error(error),
        });
    }

    /// Applies `WorkerMessage::ChimpLevelExportFinished`: ends the level job
    /// it names, if that is still the current one, and reports the result.
    pub(in crate::app) fn handle_chimp_level_export_finished(
        &mut self,
        job: u64,
        result: Result<String, String>,
    ) {
        if self
            .chimp.chimp_level_job
            .as_ref()
            .is_some_and(|current| current.id == job)
        {
            self.chimp.chimp_level_job = None;
        }
        self.handle_export_finished(result);
    }

    /// Applies `WorkerMessage::ChimpLevelProgress`.
    ///
    /// Dropped when the kit it belongs to has closed: the export outlives the
    /// workspace that started it, and a level read that is no longer wanted
    /// should not keep writing over the status of whatever replaced it.
    pub(in crate::app) fn handle_chimp_level_progress(
        &mut self,
        kit: KitId,
        job_id: u64,
        phase: ChimpLevelPhase,
        done: usize,
        total: usize,
    ) {
        if !self.model.kits.iter().any(|existing| existing.id == kit) {
            if self.chimp.chimp_level_job.as_ref().is_some_and(|job| job.id == job_id) {
                self.chimp.chimp_level_job = None;
            }
            return;
        }
        let Some(job) = self.chimp.chimp_level_job.as_mut() else {
            return;
        };
        // Only the current job's own progress: another export's would make
        // the bar jump between the two.
        if job.id != job_id || job.kit != kit {
            return;
        }
        // A new phase restarts the clock: an estimate carried over from reading
        // cells would describe work that is already finished.
        if job.phase != phase {
            job.phase = phase;
            job.phase_started = Instant::now();
        }
        job.done = done;
        job.total = total;
    }

    /// Applies `WorkerMessage::ContainerDumpProgress`.
    pub(in crate::app) fn handle_container_dump_progress(
        &mut self,
        stamp: KitStamp,
        done: usize,
        total: usize,
    ) {
        if self.model.resolve_stamp(stamp).is_none() {
            return;
        }
        let Some(job) = self
            .export.container_dump_job
            .as_mut()
            .filter(|job| job.kit == stamp.kit)
        else {
            return;
        };
        job.done = done;
        job.total = total;
    }

    /// Applies `WorkerMessage::ContainerDumpFinished`.
    ///
    /// The result goes to a notice rather than the status line: an extraction
    /// runs for minutes, the user has looked away, and a tally that expires on a
    /// timer is a tally nobody reads. The job is cleared either way — including
    /// for a workspace that closed mid-run, which would otherwise leave a
    /// progress bar on screen with nothing behind it.
    pub(in crate::app) fn handle_container_dump_finished(
        &mut self,
        stamp: KitStamp,
        result: Result<ContainerDumpReport, String>,
    ) {
        if self
            .export.container_dump_job
            .as_ref()
            .is_some_and(|job| job.kit == stamp.kit)
        {
            self.export.container_dump_job = None;
        }
        // Deliberately not gated on `resolve_stamp`: the files were written
        // whatever became of the workspace, and silently dropping the outcome of
        // an operation that just took ten minutes is worse than a late notice.
        match result {
            Ok(report) => {
                let mut message = format!(
                    "Wrote {} tag(s), {}.",
                    report.written,
                    format_byte_count(report.bytes as usize)
                );
                if report.skipped > 0 {
                    let _ = write!(message, "\n{} tag(s) skipped: only a mod provides them, so the game ships no copy \
                         to extract.",
                        report.skipped);
                }
                if report.failed > 0 {
                    let _ = write!(message, "\n{} tag(s) failed:", report.failed);
                    for failure in &report.failures {
                        let _ = write!(message, "\n  {failure}");
                    }
                    if report.failed > report.failures.len() {
                        let _ = write!(message, "\n  ...and {} more",
                            report.failed - report.failures.len());
                    }
                }
                self.model.set_status(if report.cancelled {
                    Status::warning(format!("Extraction cancelled after {} tag(s)", report.written))
                } else {
                    Status::info(format!("Extracted {} tag(s)", report.written))
                });
                self.dialogs.open(OperationNotice {
                    title: if report.cancelled {
                        "Extraction cancelled".to_owned()
                    } else {
                        "Extraction finished".to_owned()
                    },
                    message,
                    // An extraction writes to an output folder, not the
                    // container, so a failed one has no "nothing changed" note:
                    // the tags that were written are still there.
                    failure_note: None,
                });
            }
            Err(error) => {
                self.model.error(format!("Extraction failed: {error}"));
                self.dialogs.open(OperationNotice {
                    title: "Extraction failed".to_owned(),
                    message: error,
                    failure_note: None,
                });
            }
        }
    }

    /// Applies `WorkerMessage::EntryIndexSaved`, rejecting stale source generations.
    pub(in crate::app) fn handle_entry_index_saved(
        &mut self,
        stamp: KitStamp,
        path: &Path,
        result: Result<(), String>,
    ) {
        // Reports through the global status line only.
        let Some(kit_index) = self.model.resolve_stamp(stamp) else {
            return;
        };
        match result {
            Ok(()) => {
                if !self.model.kits[kit_index].index_jobs.references_for_entry_index {
                    self.model.info(format!("Index saved: {}", path.display()));
                }
            }
            Err(error) => {
                self.model.error(format!("Index save failed: {} ({error})", path.display()));
            }
        }
    }
}

pub(in crate::app) fn ordered_unique_keys<'a>(keys: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut ordered = Vec::new();
    for key in keys {
        if seen.insert(key.clone()) {
            ordered.push(key.clone());
        }
    }
    ordered
}

/// Why a 1999 tag of `group_tag` can't be saved as `output`, if it can't: in
/// the kit at `root` it goes in its group's folder, and anywhere its name has
/// to fit its header.
fn speartest_save_path(root: Option<&Path>, output: &Path, group_tag: u32) -> Result<(), String> {
    use crate::core::group_folders::{TagNaming, check_name};
    match root.and_then(|root| tag_path_in_root(root, output)) {
        Some(path) => TagNaming::GroupFolder.check_file(&path, group_tag),
        None => check_name(&output.file_name().unwrap_or_default().to_string_lossy()),
    }
}

pub(in crate::app) fn save_as_extension(app: &Baboon, entry: &TagEntry) -> Option<String> {
    app.model.names()
        .name_for(entry.group_tag)
        .or_else(|| group_tag_to_extension(entry.group_tag))
        .map(|extension| extension.trim().to_owned())
        .filter(|extension| !extension.is_empty())
}

/// Add a tag just written to `path` to the loaded folder it landed in, and
/// return its entry; `None` when the source is not a loose folder or the file
/// is outside it.
pub(in crate::app) fn register_saved_copy_in_loaded_source(
    source: &mut LoadedSourceData,
    path: &Path,
) -> Result<Option<TagEntry>, String> {
    let Some(root) = source.source.loose_root() else {
        return Ok(None);
    };
    let Some(path) = crate::core::source::path_on_root(root, path)
        .map_err(|error| format!("Could not resolve saved tag path: {error}"))?
    else {
        return Ok(None);
    };
    let Some(entry) = loose_file_entry(root, &path, &source.names)
        .map_err(|error| format!("Could not inspect saved tag: {error:#}"))?
    else {
        return Ok(None);
    };
    // The folder tree is re-read from disk, so pending (empty) folders are
    // not needed here.
    source.upsert_entry(entry.clone(), &[]);
    Ok(Some(entry))
}

pub(in crate::app) fn save_as_file_name(entry: &TagEntry, extension: Option<&str>) -> String {
    let path = match &entry.location {
        TagEntryLocation::LooseFile(path) => path,
        TagEntryLocation::Monolithic { .. }
        | TagEntryLocation::Container { .. }
        | TagEntryLocation::NewContainer { .. } => Path::new(&entry.display_path),
    };
    let mut file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .or_else(|| {
            Path::new(&entry.display_path)
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| clean_file_name(&entry.display_path));
    if Path::new(&file_name).extension().is_none()
        && let Some(extension) = extension {
            file_name.push('.');
            file_name.push_str(extension);
        }
    file_name
}

pub(in crate::app) fn save_as_start_dir(entry: &TagEntry) -> Option<PathBuf> {
    match &entry.location {
        TagEntryLocation::LooseFile(path) => path.parent().map(Path::to_path_buf),
        TagEntryLocation::Monolithic { .. }
        | TagEntryLocation::Container { .. }
        | TagEntryLocation::NewContainer { .. } => None,
    }
}

/// The entries `keys` name, looked up in both of the source's lists. Use this to
/// resolve keys from a folder action. A loose kit's lazy `entries` hold only
/// the folders the browser has expanded, so a key from the full catalogue is
/// often missing there.
pub(in crate::app) fn entries_for_keys(source: &LoadedSourceData, keys: &[String]) -> Vec<TagEntry> {
    let key_set = keys.iter().map(String::as_str).collect::<HashSet<_>>();
    let mut seen = HashSet::new();
    source
        .entries
        .iter()
        .chain(source.all_entries.iter())
        .filter(|entry| key_set.contains(entry.key.as_str()))
        .filter(|entry| seen.insert(entry.key.as_str()))
        .cloned()
        .collect()
}

fn clean_file_name(display_path: &str) -> String {
    let mut name = tag_path::name(display_path)
        .trim()
        .to_owned();
    name.retain(|ch| !crate::core::tag_path::is_windows_invalid_file_char(ch));
    if name.is_empty() {
        "tag".to_owned()
    } else {
        name
    }
}

/// The games this install has definitions for, worked out once.
///
/// The scan is a `read_dir` of the definitions folder plus an `is_file` on each
/// game's `_meta.json`, and the New Tag window asked for it on every frame it was
/// open -- about a dozen stats a second while the user typed a tag name (the audit's
/// WP09a-03). The folder is `build.rs`'s copy of a submodule, so it cannot change
/// under a running process for any reason Baboon can act on: adding a game's
/// definitions also changes every layout and schema the app would have to reload,
/// which is a restart, and this is the same reasoning behind caching
/// [`crate::core::bundled::locate_definitions_root`] -- indeed that call is what this
/// one used to repeat per frame on its way to the disk. It is borrowed rather
/// than cloned for the same reason: the window lists it every frame.
pub(in crate::app) fn available_definition_games() -> &'static [GameId] {
    static GAMES: std::sync::OnceLock<Vec<GameId>> = std::sync::OnceLock::new();
    GAMES.get_or_init(|| {
        note_definition_scan();
        available_definition_games_uncached()
    })
}

/// How many times the games were really read off disk. `cfg(test)` only, like
/// `core::bundled`'s probe count and `app_shortcut`'s: a cumulative count, because
/// what is being asserted is that cached work ran once rather than once a frame.
#[cfg(test)]
static DEFINITION_SCANS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(in crate::app) fn definition_game_scans() -> usize {
    DEFINITION_SCANS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Counted only under `cfg(test)`; a release build pays nothing for the measurement.
fn note_definition_scan() {
    #[cfg(test)]
    DEFINITION_SCANS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// The games whose definitions folder (one with a `_meta.json`) is on disk,
/// by id. A folder named for no game this build knows is left out: nothing
/// could build a tag from it by id. Halo 5 is left out too: its definitions
/// are read-only (the engine edits Halo 5 tags but never creates one).
fn available_definition_games_uncached() -> Vec<GameId> {
    let root = locate_definitions_root();
    let mut games = fs::read_dir(root)
        .ok()
        .into_iter()
        .flat_map(|entries| entries.flatten())
        .filter(|entry| entry.path().join("_meta.json").is_file())
        .filter_map(|entry| GameId::from_id(entry.file_name().to_string_lossy().trim()))
        .filter(|game| *game != GameId::Halo5)
        .collect::<Vec<_>>();
    // By id, as the folders were listed.
    games.sort_by_key(|game| game.as_str());
    games.dedup();
    if games.is_empty() {
        games.push(GameId::Halo3);
    }
    games
}

pub(in crate::app) fn load_new_tag_groups(game: GameId) -> Result<Vec<NewTagGroup>, String> {
    let game_dir = locate_definitions_root().join(game.as_str());
    if !game_dir.parent().is_some_and(|root| root.is_dir()) {
        return Err(definitions_missing_message(&locate_definitions_root()));
    }
    let meta_path = game_dir.join("_meta.json");
    let bytes = fs::read(&meta_path).map_err(|error| {
        if !locate_definitions_root().is_dir() {
            definitions_missing_message(&locate_definitions_root())
        } else {
            format!("Could not read {}: {error}", meta_path.display())
        }
    })?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Could not parse {}: {error}", meta_path.display()))?;
    let Some(tag_index) = value.get("tag_index").and_then(Value::as_object) else {
        return Err(format!("{} is missing tag_index", meta_path.display()));
    };
    let mut groups = Vec::new();
    for (fourcc, name_value) in tag_index {
        let Some(name) = name_value.as_str() else {
            continue;
        };
        let Some(group_tag) = parse_group_tag(fourcc) else {
            continue;
        };
        let disk_schema_path = game_dir.join(format!("{name}.json"));
        if !disk_schema_path.is_file() {
            continue;
        }
        groups.push(NewTagGroup {
            group_tag,
            name: name.to_owned(),
            schema_path: disk_schema_path,
            extension: name.trim().to_owned(),
        });
    }
    groups.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.group_tag.cmp(&b.group_tag))
    });
    Ok(groups)
}

pub(in crate::app) fn new_tag_output_path_from_dialog(
    tags_root: &Path,
    picked_path: &Path,
    extension: &str,
) -> Result<(PathBuf, String), String> {
    let extension = extension.trim_start_matches('.');
    let mut output = picked_path.to_path_buf();
    // Only an extension that names a tag group is replaced: a dot inside the
    // name (`scale_1.5`, `rock.v2`) is part of it, and replacing what follows
    // it lost the end of the name without a word.
    let names_a_group = output
        .extension()
        .and_then(|current| current.to_str())
        .is_some_and(|current| {
            current.eq_ignore_ascii_case(extension)
                || crate::core::document::value::extension_to_group_tag(&current.to_ascii_lowercase()).is_some()
        });
    if names_a_group {
        output.set_extension("");
    }
    let mut named = output.into_os_string();
    named.push(".");
    named.push(extension);
    let output = PathBuf::from(named);
    let root = lexical_normalize_path(tags_root);
    let mut output = lexical_normalize_path(&output);
    if !output.starts_with(&root) {
        // The dialog may spell the folder another way than the kit root (a
        // kit opened through a symlink or junction). Save As decides by the
        // canonical paths, so New Tag does too, keeping the root's spelling.
        output = respelled_under_root(tags_root, &output)
            .ok_or_else(|| "Choose a location inside the loaded tags folder".to_owned())?;
    }
    let rel = output
        .strip_prefix(&root)
        .map_err(|_| "Choose a location inside the loaded tags folder".to_owned())?;
    if rel.as_os_str().is_empty()
        || rel.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir | std::path::Component::Prefix(_)
            )
        })
    {
        return Err("Choose a tag name inside the loaded tags folder".to_owned());
    }
    let display = tag_path::relative_tag_path(rel);
    Ok((output, display))
}

/// The tag path of `path` in the tags folder `root`, whose file need not exist
/// yet; `None` when it is outside, however either is spelled.
pub(in crate::app) fn tag_path_in_root(root: &Path, path: &Path) -> Option<String> {
    let path = lexical_normalize_path(path);
    crate::core::tag_key::rel_within(&path, &lexical_normalize_path(root))
        .or_else(|| crate::core::tag_key::rel_within(&respelled_under_root(root, &path)?, root))
}

/// `path`, whose file need not exist yet, spelled under `root` when its
/// folder is inside `root` once both are canonical.
fn respelled_under_root(root: &Path, path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?;
    let folder = crate::core::source::path_on_root(root, path.parent()?).ok()??;
    Some(folder.join(name))
}

pub(in crate::app) fn lexical_normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

impl Baboon {
    pub(in crate::app) fn save_current_tag(&mut self, ctx: &egui::Context) {
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        let Some(key) = self.model.kits[self.model.active].selected_key.clone() else {
            self.model.warning("No tag selected");
            return;
        };
        // A brand-new (in-memory) container tag has no baseline to overwrite —
        // "Save" writes it as a new `_P` override container instead.
        if matches!(
            self.model.entry_for_key(&key).map(|entry| &entry.location),
            Some(TagEntryLocation::NewContainer { .. })
        ) {
            self.begin_save_new_container_tag(&key);
            return;
        }
        // For a container tag, "Save" overwrites the tag inside the game's pak
        // in place, which is destructive and is not how anyone should be
        // shipping a change — so it is an expert-mode route now. Everyone else
        // gets the export, which is the supported one.
        if self.model.current_source_is_container() {
            match container_save_route(
                self.model.prefs.expert_mode,
                self.model.prefs.confirm_container_overwrite,
            ) {
                ContainerSaveRoute::ExportReview => {
                    self.model.info("Your change is kept in this workspace — export it as a mod to \
                                   put it in the game");
                    self.export_mod();
                }
                ContainerSaveRoute::ConfirmOverwriteInPlace => {
                    self.dialogs.open(OverwriteConfirm {
                        kit: self.model.active_kit_id(),
                        key,
                        dont_ask: false,
                    });
                }
                ContainerSaveRoute::OverwriteInPlace => {
                    self.begin_overwrite_current_tag_in_place(&key, ctx)
                }
            }
            return;
        }
        // The tag is written on a worker: encoding a large tag took the UI
        // thread for as long as it took. The status says how it went once
        // the write has landed, as it did when the save ran here.
        if let Err(error) = self.start_loose_save(&key) {
            self.model.error(format!("Save failed: {error}"));
        }
        // A scenario tab's moves write into the resource tags it holds:
        // its Save writes those it changed too, as Sapien saves "the
        // scenario and its modified tags".
        for held in self.model.kits[self.model.active].dirty_scenario_documents_held_by(&key) {
            if let Err(error) = self.start_loose_save(&held) {
                self.model.error(format!("Save of {held} failed: {error}"));
            }
        }
    }

    /// Save the loose tag `key` in the active kit to its file, here and now,
    /// for a caller that goes on only once it is written (closing, a bulk
    /// save, a launch). Ctrl+S writes on a worker instead
    /// ([`Self::start_loose_save`]).
    pub(in crate::app) fn save_tag_by_key(&mut self, key: &str) -> Result<PathBuf, String> {
        let save = self.prepare_loose_save(key)?;
        let active = self.model.active;
        let (tag, stamp) = self.model.kits[active].parsed_tags[key].share();
        let written = write_loose_tag(tag, stamp, &save.output, save.entry.group_tag, self.kit_game(active))?;
        let output = save.output.clone();
        self.finish_loose_save(active, key, save, written);
        Ok(output)
    }

    /// Check a loose save of `key` in the active kit and start writing it on
    /// a worker, the document shared rather than copied. The document stays
    /// modified until the write lands
    /// ([`Self::handle_loose_save_finished`]); while it is in flight, the
    /// file it writes is Baboon's own to the changes-on-disk checks.
    fn start_loose_save(&mut self, key: &str) -> Result<(), String> {
        let save = self.prepare_loose_save(key)?;
        let active = self.model.active;
        let (tag, stamp) = self.model.kits[active].parsed_tags[key].share();
        let kit = self.model.kits[active].id;
        let game = self.kit_game(active);
        self.documents.changes.loose_writes.insert((kit, key.to_owned()), (save.session, save.output.clone()));
        self.model.kits[active].disk.saving.insert(key.to_owned(), save.output.clone());
        let done_key = key.to_owned();
        let (panic_key, panic_save) = (key.to_owned(), save.clone());
        self.spawn_job(
            move || {
                let result = write_loose_tag(tag, stamp, &save.output, save.entry.group_tag, game);
                WorkerMessage::LooseSaveFinished { kit, key: done_key, save: Box::new(save), result }
            },
            move |error| WorkerMessage::LooseSaveFinished {
                kit,
                key: panic_key,
                save: Box::new(panic_save),
                result: Err(format!("the save crashed: {error}")),
            },
        );
        Ok(())
    }

    /// Applies `WorkerMessage::LooseSaveFinished`: a loose save written on a
    /// worker landed, or failed, in kit `kit`.
    pub(in crate::app) fn handle_loose_save_finished(
        &mut self,
        kit: KitId,
        key: &str,
        save: LooseSave,
        result: Result<LooseWritten, String>,
    ) {
        let Some((session, _)) = self.documents.changes.loose_writes.remove(&(kit, key.to_owned())) else {
            return;
        };
        let Some(index) = self.model.resolve_kit(kit) else {
            return;
        };
        if self.model.kits[index].source_session != session {
            return;
        }
        self.model.kits[index].disk.saving.remove(key);
        match result {
            Ok(written) => {
                let output = save.output.clone();
                self.finish_loose_save(index, key, save, written);
                self.model.info(format!("Saved {}", output.display()));
            }
            Err(error) => self.model.error(format!("Save failed: {error}")),
        }
    }

    /// Everything a loose save of `key` in the active kit checks before it
    /// writes: that it may, where to, and that the file has not changed
    /// under the document. A tag whose file was deleted gets its folder back
    /// here.
    fn prepare_loose_save(&mut self, key: &str) -> Result<LooseSave, String> {
        if self.refuse_read_only_edit(self.model.active) {
            return Err(self.model.status.text().to_owned());
        }
        let Some(entry) = self.model.entry_for_key(key).cloned() else {
            return Err("Selected tag is no longer in the source".to_owned());
        };
        let Some(doc) = self.model.kits[self.model.active].parsed_tags.get(key) else {
            return Err("Load the selected tag before saving".to_owned());
        };
        if let Some(reason) = unsaveable_reason(&entry, doc.tag()) {
            return Err(reason.to_owned());
        }
        let TagEntryLocation::LooseFile(path) = &entry.location else {
            // Container tags are writable, just not through the loose-file
            // path — reaching here means a caller skipped the container
            // routing, so say that rather than blaming a monolithic cache.
            return Err(match &entry.location {
                TagEntryLocation::Container { .. } | TagEntryLocation::NewContainer { .. } => {
                    "Container tags cannot be saved as loose files".to_owned()
                }
                _ => "Monolithic cache tags are read-only".to_owned(),
            });
        };
        // Two writes of one file in flight could land in either order, the
        // older over the newer.
        if self.loose_save_in_flight(key, path) {
            return Err(format!("{} is still being saved; try again in a moment", tag_file_name(&entry)));
        }
        let output = path.clone();
        // The last look at the file before writing over it: changed since
        // it was opened, and not yet answered with Keep My Edits (which
        // restamps the document), the save stops and the banner asks. This
        // catches what the focus check could not see, such as a change made
        // while Baboon kept the focus.
        let on_disk = doc.disk().map(|stamp| stamp.check(&output));
        if let Some(TagFileCheck::Changed(now)) = on_disk {
            let name = tag_file_name(&entry);
            let kit = &mut self.model.kits[self.model.active];
            kit.disk.notices.insert(key.to_owned(), DiskNotice::Changed(now));
            // A save that just stopped would look like nothing happened: the
            // window makes the user choose, and its Cancel leaves the banner.
            let kit = kit.id;
            self.dialogs.open(DiskSaveConfirm {
                kit,
                key: key.to_owned(),
                display_path: entry.display_path.clone(),
                group_tag: entry.group_tag,
            });
            return Err(format!(
                "{name} changed on disk since it was opened. Choose Reload from Disk or Keep My Edits, then save again"
            ));
        }
        // A tag whose file was deleted is saved back where it was, folder
        // and all.
        let restoring = matches!(on_disk, Some(TagFileCheck::Missing))
            || self.model.kits[self.model.active].disk.missing_entry(key).is_some();
        if restoring
            && let Some(folder) = output.parent()
        {
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        let session = self.model.kits[self.model.active].source_session;
        Ok(LooseSave { entry, output, restoring, session })
    }

    /// What follows a loose save of `key` in kit `kit` once the file is
    /// written: a tag put back is in the browser again, its banners go, and
    /// the rest is what every save does ([`Self::document_saved`]).
    fn finish_loose_save(&mut self, kit: usize, key: &str, save: LooseSave, written: LooseWritten) {
        let LooseSave { output, restoring, .. } = save;
        // Back in the browser before the banner holding its entry goes. The
        // file is written either way, so a failure here is not a failed
        // save: the browser's own refresh finds the file instead.
        if restoring
            && let Err(error) = self.register_saved_copy_in_kit(kit, &output)
        {
            // To the terminal: a Windows GUI build has no console to print to.
            let _ = self.tx.send(WorkerMessage::TerminalLine(format!(
                "Warning: saved {} but could not add it back to the browser: {error}",
                output.display()
            )));
            let ctx = self.egui_ctx.clone();
            self.refresh_entry_index_soon(kit, &ctx);
        }
        let LooseWritten { stamp, tag, row, disk } = written;
        self.document_saved(kit, key, stamp, TagVersion::File(disk), tag, Some(row));
        self.model.kits[kit].disk.notices.remove(key);
    }

    /// Everything after a document reached its file, for all kinds of save:
    /// a loose tag's file, or the package a container tag went into.
    ///
    /// `written` says which contents of which document were written, `stored`
    /// is the file or package as it is now, and `tag` is what it holds. The
    /// document is clean if it still holds that (an edit made while a worker
    /// wrote it keeps it modified). The tag goes into the shared table, so
    /// nobody parses the file that was just written; the write is noted as
    /// Baboon's own, so the folder watch does not report it back; and whoever
    /// read the tag hears of its new version.
    ///
    /// `row` is what the kit keeps of the tag (references, searchable text),
    /// made where the tag was written. Without one the kit keeps the row it
    /// has.
    pub(in crate::app) fn document_saved(
        &mut self,
        kit_index: usize,
        key: &str,
        written: ContentStamp,
        stored: TagVersion,
        tag: Arc<TagFile>,
        row: Option<KitTagRow>,
    ) {
        let Some(kit) = self.model.kits.get_mut(kit_index) else {
            return;
        };
        let Some(entry) = kit.entry_for_key(key).cloned() else {
            return;
        };
        let Some(source) = kit.source.as_ref() else {
            return;
        };
        let saved = TagHandle { tag, key: tag_key(&source.tags, &entry), version: stored };
        let document = kit.parsed_tags.get_mut(key).filter(|doc| doc.id == written.document);
        let saved_open_document = document.is_some();
        let (from, parts) = match document {
            Some(doc) => {
                let (shown, last_stored) = (doc.version(), doc.stored().clone());
                if doc.mark_saved(written, saved.version.clone()) {
                    // Who shows the document shows what was written.
                    (shown, ChangedParts::Nothing)
                } else {
                    // Edited since: the document stays at its own version, and
                    // the change is one between two saved states.
                    (last_stored, ChangedParts::Whole)
                }
            }
            // Closed while the worker wrote it: what was read of the tag since
            // is the file from before, whose version nobody holds here.
            None => (TagVersion::Missing, ChangedParts::Whole),
        };
        instances().offer(&saved);
        if let (TagVersion::File(stamp), TagEntryLocation::LooseFile(path)) = (&saved.version, &entry.location) {
            kit.disk.note_own_write(path, Some(*stamp));
        }
        if let Some(row) = row {
            self.record_saved_row_at(kit_index, &entry, row, &saved.version);
        }
        if saved_open_document {
            let _ = self.documents.changes.register(&self.model.kits[kit_index], key);
        }
        let kit = self.model.kits[kit_index].id;
        let change = TagChange { tag: saved.key, from, to: saved.version, parts, cause: ChangeCause::Save, settled: true };
        self.queue_change(kit, change, Some(Arc::from(key)));
    }

    /// Keep `row` as the kit's and the index database's row of the tag at
    /// `entry`, whose file was just saved, so the next refresh finds nothing
    /// to do for it.
    ///
    /// The database takes the file's fingerprint and its references in one
    /// transaction, on the index row writer's thread: a failure leaves both as
    /// they were, and the refresh picks the change up.
    pub(in crate::app) fn record_saved_row(&mut self, kit_index: usize, entry: &TagEntry, row: KitTagRow) {
        self.record_saved_row_at(kit_index, entry, row, &TagVersion::Missing);
    }

    fn record_saved_row_at(&mut self, kit_index: usize, entry: &TagEntry, row: KitTagRow, version: &TagVersion) {
        let kit = &mut self.model.kits[kit_index];
        // A folder that was not scanned yet has no index: its scan reads the
        // file as it is now.
        if let Some(source) = kit.source.as_ref()
            && let (Some(root), Some(game)) = (source.source.loose_root(), source.game)
            && !source.all_entries.is_empty()
        {
            let write = IndexRowWrite::Upsert {
                game, root: root.to_path_buf(), entry: Box::new(entry.clone()), row: Some(row.clone()),
            };
            if let TagVersion::File(stamp) = version {
                write_saved_index_row_soon(write, *stamp, &source.notices);
            } else {
                write_index_row_soon(write, &source.notices);
            }
        }
        kit.set_tag_row(&entry.key, row);
    }

    /// The game of kit `kit_index`'s source, which names the groups of its
    /// tags.
    fn kit_game(&self, kit_index: usize) -> Option<GameId> {
        self.model.kits[kit_index].source.as_ref().and_then(|source| source.game)
    }

    pub(in crate::app) fn save_current_tag_as(&mut self) {
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        let Some(key) = self.model.kits[self.model.active].selected_key.clone() else {
            self.model.warning("No tag selected");
            return;
        };
        // For a container tag, "Save As" opens the rename dialog in duplicate
        // mode (new name, no reference redirect) and writes an override.
        if self.model.current_source_is_container() {
            self.open_container_duplicate(&key);
            return;
        }
        let Some(entry) = self.model.entry_for_key(&key).cloned() else {
            self.model.warning("Selected tag is no longer in the source");
            return;
        };
        let Some(doc) = self.model.kits[self.model.active].parsed_tags.get(&key) else {
            self.model.warning("Load the selected tag before saving");
            return;
        };
        if let Some(reason) = unsaveable_reason(&entry, doc.tag()) {
            self.model.warning(reason.to_owned());
            return;
        }

        // A 1999 tag has no extension, and what follows a dot is its name.
        let extension = save_as_extension(self, &entry).filter(|_| !self.model.keeps_group_folders(self.model.active));
        let mut dialog = rfd::FileDialog::new()
            .set_title("Save Current Tag As")
            .set_file_name(save_as_file_name(&entry, extension.as_deref()));
        if let Some(parent) = save_as_start_dir(&entry) {
            dialog = dialog.set_directory(parent);
        }
        if let Some(extension) = extension.as_deref() {
            dialog = dialog.add_filter("Tag file", &[extension]);
        }
        let Some(mut output) = dialog.save_file() else {
            return;
        };
        if output.extension().is_none()
            && let Some(extension) = extension.as_deref() {
                output.set_extension(extension);
            }

        self.save_tag_as_to(&key, &output);
    }

    /// Save As, once the file is chosen: check it may, then write the
    /// document `key` to `output` on a worker, the document shared rather
    /// than copied. When the write lands in the loaded folder, editing
    /// carries on there ([`Self::handle_save_as_finished`]); until then the
    /// file it writes is Baboon's own to the changes-on-disk checks.
    pub(in crate::app) fn save_tag_as_to(&mut self, key: &str, output: &Path) {
        let active = self.model.active;
        // The document is about to become the file it is saved as, and the tab
        // of a tag already open there gives way to it. That tag's own unsaved
        // edits would go with its tab, so saving over it is refused first.
        if let Some(open) = self.modified_tag_open_at(active, output, key) {
            self.model.warning(format!("{open} is open with unsaved changes; save or close it first"));
            return;
        }
        let Some(doc) = self.model.kits[active].parsed_tags.get(key) else {
            self.model.warning("Load the selected tag before saving");
            return;
        };
        if self.model.keeps_group_folders(active)
            && let Err(error) = speartest_save_path(self.model.loaded_tags_root().as_deref(), output, doc.tag().group().tag)
        {
            self.model.warning(error);
            return;
        }
        // Two writes for one document in flight could land in either order.
        if self.loose_save_in_flight(key, output) {
            let name = self.model.entry_for_key(key).map_or_else(|| key.to_owned(), tag_file_name);
            self.model.warning(format!("{name} is still being saved; try again in a moment"));
            return;
        }
        let (tag, stamp) = doc.share();
        let kit = self.model.kits[active].id;
        // The group the file's header names, whatever extension was chosen.
        let group = tag.group().tag;
        let game = self.kit_game(active);
        let session = self.model.kits[active].source_session;
        self.documents.changes.loose_writes.insert((kit, key.to_owned()), (session, output.to_path_buf()));
        self.model.kits[active].disk.saving.insert(key.to_owned(), output.to_path_buf());
        let output = output.to_path_buf();
        let done_key = key.to_owned();
        let (panic_key, panic_output) = (key.to_owned(), output.clone());
        self.spawn_job(
            move || {
                let result = write_loose_tag(tag, stamp, &output, group, game);
                WorkerMessage::SaveAsFinished { kit, key: done_key, output, result }
            },
            move |error| WorkerMessage::SaveAsFinished {
                kit,
                key: panic_key,
                output: panic_output,
                result: Err(format!("the save crashed: {error}")),
            },
        );
    }

    /// Applies `WorkerMessage::SaveAsFinished`: the copy of `key` Save As
    /// wrote to `output` on a worker landed, or failed, in kit `kit`.
    pub(in crate::app) fn handle_save_as_finished(
        &mut self,
        kit: KitId,
        key: &str,
        output: &Path,
        result: Result<LooseWritten, String>,
    ) {
        let Some((session, _)) = self.documents.changes.loose_writes.remove(&(kit, key.to_owned())) else {
            return;
        };
        let Some(index) = self.model.resolve_kit(kit) else {
            return;
        };
        if self.model.kits[index].source_session != session {
            return;
        }
        self.model.kits[index].disk.saving.remove(key);
        let written = match result {
            Ok(written) => written,
            Err(error) => {
                self.model.error(format!("Save As failed: {error}"));
                return;
            }
        };
        // The document moves onto the copy only if it is the one that was
        // written (it may have been closed meanwhile), and only if no other
        // tag open at the copy's path picked up unsaved edits meanwhile:
        // its tab would close with them.
        let same_document = self.model.kits[index]
            .parsed_tags
            .get(key)
            .is_some_and(|doc| doc.id == written.stamp.document);
        let blocked = self.modified_tag_open_at(index, output, key);
        let status = match self.register_saved_copy_in_kit(index, output) {
            Ok(Some(saved)) if same_document && blocked.is_none() => {
                self.switch_to_saved_copy(index, key, &saved, written);
                Status::info(format!("Saved as {}", output.display()))
            }
            registered => {
                // No document stands for the copy, but it may lie over a tag
                // that something shows: that hears of the file, without
                // waiting on the folder watch (or with none).
                if let Ok(Some(saved)) = &registered {
                    let stored = TagVersion::File(written.disk);
                    let state = &mut self.model.kits[index];
                    if let Some(source) = &state.source {
                        instances().offer(&TagHandle {
                            tag: written.tag,
                            key: tag_key(&source.tags, saved),
                            version: stored.clone(),
                        });
                    }
                    state.disk.note_own_write(output, Some(written.disk));
                    self.record_saved_row_at(index, saved, written.row, &stored);
                    self.queue_saved_over(index, saved, stored);
                }
                match (registered, blocked) {
                    (Ok(Some(_)), Some(open)) => Status::warning(format!(
                        "Saved copy to {}; {open} is open there with unsaved changes, so it was not opened",
                        output.display()
                    )),
                    (Ok(Some(_)), None) => Status::info(format!("Saved as {}", output.display())),
                    (Ok(None), _) => Status::warning(format!(
                        "Saved copy to {}; it is outside the loaded tags folder, so it was not opened",
                        output.display()
                    )),
                    (Err(error), _) => Status::error(format!(
                        "Saved copy to {}, but did not update browser: {error}",
                        output.display()
                    )),
                }
            }
        };
        self.model.set_status(status);
    }

    /// Make the open document `old` in kit `kit` the tag Save As just
    /// wrote, as `saved`.
    ///
    /// It moves onto the copy's key whole — undo history, tab and pane — and
    /// is clean if it still holds what was written (an edit made while the
    /// worker wrote it keeps it modified). The original file is untouched on
    /// disk; any edits it had not saved went into the copy.
    fn switch_to_saved_copy(&mut self, kit: usize, old: &str, saved: &TagEntry, written: LooseWritten) {
        let new = saved.key.clone();
        if new != old {
            // Saved over another open tag: `modified_tag_open_at` has made sure
            // it holds nothing unsaved, so its tab simply closes.
            let open = &self.model.kits[kit];
            if open.parsed_tags.contains_key(&new) || open.open_tabs.contains(&new) {
                self.close_tab_without_history_in(kit, &new);
            }
            let KitMut { kit: moved, view } = self.kit_and_view(kit);
            // The document moved holds what was just written, or more, so a
            // read still in flight for the old key has nothing to add.
            let _ = rekey_tag_in_kit(moved, view, old, &new);
        }
        let LooseWritten { stamp, tag, row, disk } = written;
        self.document_saved(kit, &new, stamp, TagVersion::File(disk), tag, Some(row));
        if new != old {
            // The document's readers saw what was written, but not under this
            // name: whoever read the tag that lay here before read another.
            self.queue_saved_over(kit, saved, TagVersion::File(disk));
        }
        let state = &mut self.model.kits[kit];
        // The copy was just written from this document, so the original's
        // changed-on-disk banner or pending reload, moved here by the rekey
        // (or left here by a Save As onto its own path), says nothing true.
        state.disk.forget(&new);
        state.selected_key = Some(new);
    }

    /// Say that the tag at `entry` in kit `kit_index` holds other contents
    /// than before, now at `to`.
    fn queue_saved_over(&mut self, kit_index: usize, entry: &TagEntry, to: TagVersion) {
        let kit = &self.model.kits[kit_index];
        let Some(source) = kit.source.as_ref() else {
            return;
        };
        let change = TagChange {
            tag: tag_key(&source.tags, entry),
            from: TagVersion::Missing,
            to,
            parts: ChangedParts::Whole,
            cause: ChangeCause::Save,
            settled: true,
        };
        self.queue_change(kit.id, change, Some(Arc::from(entry.key.as_str())));
    }

    /// The display path of a tag in kit `kit` other than `except` that is
    /// open with unsaved edits and lives at `path`.
    ///
    /// Either file may not exist: the output is often new, and an open tag
    /// whose file was deleted holds the only copy of its edits. Comparing only
    /// paths that canonicalize let Save As write over such a tag and then drop
    /// its document unasked.
    fn modified_tag_open_at(&self, kit: usize, path: &Path, except: &str) -> Option<String> {
        let target = comparable_path(path)?;
        self.model.kits[kit]
            .parsed_tags
            .iter()
            .filter(|(key, doc)| key.as_str() != except && doc.dirty.is_set())
            .filter_map(|(key, _)| self.model.entry_for_key_in(kit, key))
            .find(|entry| match &entry.location {
                TagEntryLocation::LooseFile(open) => {
                    comparable_path(open).is_some_and(|open| same_comparable_path(&open, &target))
                }
                _ => false,
            })
            .map(|entry| entry.display_path.clone())
    }

    fn loose_save_in_flight(&self, key: &str, path: &Path) -> bool {
        let active = self.model.kits[self.model.active].id;
        self.documents.changes.loose_writes.iter().any(|((kit, pending), (_, output))| {
            (*kit == active && pending == key) || same_comparable_path(output, path)
        })
    }
}

/// A loose save that passed its checks: what is saved, where, and whether
/// it puts back a file that was deleted.
#[derive(Clone)]
pub(in crate::app) struct LooseSave {
    entry: TagEntry,
    output: PathBuf,
    restoring: bool,
    session: u64,
}

/// What a loose save's write left, all made where it ran: which contents of
/// which document it wrote, the tag itself, what the kit keeps of it, and the
/// file as written.
pub(in crate::app) struct LooseWritten {
    stamp: ContentStamp,
    tag: Arc<TagFile>,
    row: KitTagRow,
    disk: TagFileStamp,
}

/// Write `tag`, a document's contents at `stamp`, to `output`, and make the
/// kit's row of it while it is in hand; `group` is its group and `game` the
/// kit's. No UI state: runs on a worker, or inline for a caller that waits.
fn write_loose_tag(
    tag: Arc<TagFile>,
    stamp: ContentStamp,
    output: &Path,
    group: u32,
    game: Option<GameId>,
) -> Result<LooseWritten, String> {
    // The encoded copy goes before the row's text is collected.
    let disk = {
        let bytes = tag.write_atomic_bytes().map_err(|error| error.to_string())?;
        tag.save(output, &bytes).map_err(|error| error.to_string())?
    };
    let row = row_of(&tag, group, game, RowParts { references: true, values: true });
    Ok(LooseWritten { stamp, tag, row, disk })
}

/// `path` with its folder canonicalized, for comparing paths that may not
/// exist yet (or any more). The file itself is canonicalized when it exists;
/// otherwise its name is kept as given under the canonical folder, or the
/// path is taken as it is when the folder is gone too.
fn comparable_path(path: &Path) -> Option<PathBuf> {
    if let Ok(path) = std::fs::canonicalize(path) {
        return Some(path);
    }
    let name = path.file_name()?;
    Some(match path.parent().map(std::fs::canonicalize) {
        Some(Ok(parent)) => parent.join(name),
        _ => path.to_path_buf(),
    })
}

/// Whether two [`comparable_path`]s name one file. Windows and macOS
/// disks ignore letter case, and a missing file's name is only as given.
fn same_comparable_path(a: &Path, b: &Path) -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
    } else {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::chimp::ChimpLevelJob;

    /// An open tag whose file was deleted holds the only copy of its edits,
    /// so Save As onto its path must see it as an open modified tag.
    #[test]
    fn save_as_onto_a_deleted_modified_tag_is_caught() {
        use crate::app::loose_fixture::{LooseKit, app};
        let kit = LooseKit::new("save-as-missing", "halo3_mcc");
        let path = kit.write_mcc("crate", "model", |_| {});
        let mut app = app();
        kit.install(&mut app);
        let key = kit.open(&mut app, "crate.model");
        app.model.kits[0].parsed_tags.get_mut(&key).unwrap().test_touch();
        std::fs::remove_file(&path).unwrap();
        assert!(app.modified_tag_open_at(0, &path, "another tag").is_some());
        assert!(app.modified_tag_open_at(0, &path, &key).is_none(), "the tag being saved is not its own clash");
    }

    /// What a write of the document `key` as it stands now would have left,
    /// for the steps after a Save As's worker.
    fn written_as_it_stands(app: &Baboon, key: &str) -> LooseWritten {
        let (tag, stamp) = app.model.kits[0].parsed_tags[key].share();
        let TagEntryLocation::LooseFile(path) = &app.model.entry_for_key_in(0, key).unwrap().location else {
            panic!("{key} is a loose tag");
        };
        LooseWritten { stamp, tag, row: KitTagRow::default(), disk: TagFileStamp::of_file(path).unwrap() }
    }

    /// A save puts the document's own tag into the shared table under the
    /// file's new stamp: the next reader of the file that was just written
    /// gets it, and nothing is parsed.
    #[test]
    fn a_saved_tag_is_not_parsed_again() {
        use crate::app::loose_fixture::{LooseKit, app};
        let fixture = LooseKit::new("save-offers", "halo3_mcc");
        fixture.write_mcc("crate", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "crate.model");
        app.model.kits[0].parsed_tags.get_mut(&key).unwrap().test_touch();
        app.save_tag_by_key(&key).expect("save");

        let kit = &app.model.kits[0];
        let doc = &kit.parsed_tags[&key];
        assert!(doc.matches_file());
        let entry = kit.entry_for_key(&key).unwrap();
        let read = read_entry_handle(&kit.source.as_ref().unwrap().source, entry).unwrap();
        assert!(read.version.same(doc.stored()), "the document stands for the file as written");
        assert!(Arc::ptr_eq(&read.tag, &doc.share().0), "and readers share its tag");
    }

    #[test]
    fn undo_to_the_pre_save_file_while_saving_leaves_unsaved_work() {
        use crate::app::loose_fixture::{LooseKit, app, edit_field};
        let fixture = LooseKit::new("undo-during-save", "halo3_mcc");
        fixture.write_mcc("crate", "render_model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "crate.render_model");
        edit_field(&mut app, &key, "node list checksum", "7");
        let (tag, stamp) = app.model.kits[0].parsed_tags[&key].share();
        app.undo_current_tag();
        assert!(app.model.kits[0].parsed_tags[&key].matches_file());

        let path = fixture.path("crate.render_model");
        let written = write_loose_tag(tag, stamp, &path, u32::from_be_bytes(*b"mode"), app.kit_game(0)).unwrap();
        app.document_saved(0, &key, stamp, TagVersion::File(written.disk), written.tag, Some(written.row));

        let doc = &app.model.kits[0].parsed_tags[&key];
        assert!(doc.dirty.is_set());
        assert!(matches!(doc.version(), TagVersion::Document { .. }));
    }

    use crate::app::documents::saving::new_tag_output_path_from_dialog;
    use crate::app::kits::loading::persist_entry_index_changes;
    use std::path::{Path, PathBuf};

    /// A loose folder of `entries` under `root`, as a scan with no trees
    /// leaves it; tests change the fields they are about.
    fn loose_source(root: &Path, game: Option<GameId>, names: TagNameIndex, entries: Vec<TagEntry>) -> LoadedSourceData {
        let source = TagSource::LooseFolder {
            root: root.to_path_buf(),
            game,
            definitions_root: PathBuf::new(),
        };
        LoadedSourceData {
            label: "test".to_owned(),
            names,
            game,
            complete_scan: false,
            ..LoadedSourceData::for_test(source, entries)
        }
    }

    /// Right-click a collapsed bitmaps folder → Extract Bitmaps did nothing: the
    /// menu counts tags from the full catalogue, but the handler looked them up
    /// in the lazy list, which holds only expanded folders.
    #[test]
    fn keys_resolve_beneath_a_folder_the_browser_never_expanded() {
        use crate::app::loose_fixture::LooseKit;
        let fixture = LooseKit::new("folder-extract-collapsed", "halo3_mcc");
        fixture.write_mcc("top", "bitmap", |_| {});
        fixture.write_mcc("bitmaps/sub/rock", "bitmap", |_| {});
        let mut source = fixture.source();
        // Only the root folder is open: the lazy list lacks the nested tag.
        source.entries.retain(|entry| !entry.display_path.contains('\\'));
        let top = fixture.key("top.bitmap");
        let rock = fixture.key("bitmaps\\sub\\rock.bitmap");
        assert!(source.entries.iter().all(|entry| entry.key != rock));

        let found = entries_for_keys(&source, &[rock.clone(), top.clone()]);
        let mut keys: Vec<_> = found.iter().map(|entry| entry.key.clone()).collect();
        keys.sort();
        let mut expected = vec![rock, top];
        expected.sort();
        // Both found, and `top`, listed twice, comes back once.
        assert_eq!(keys, expected);
    }

    #[test]
    fn save_as_replacing_an_open_tab_does_not_change_recents() {
        use crate::app::loose_fixture::{LooseKit, app};
        let fixture = LooseKit::new("save-as-recents", "halo3_mcc");
        for name in ["closed", "source", "destination"] {
            fixture.write_mcc(name, "model", |_| {});
        }
        let mut app = app();
        fixture.install(&mut app);
        let closed = fixture.open(&mut app, "closed.model");
        app.close_tab(&closed);
        let destination = fixture.open(&mut app, "destination.model");
        let source = fixture.open(&mut app, "source.model");
        let saved = app.model.entry_for_key(&destination).unwrap().clone();
        let before = app.model.prefs.editing_kit_recents[0].tags.clone();
        app.switch_to_saved_copy(0, &source, &saved, written_as_it_stands(&app, &source));
        assert_eq!(app.model.prefs.editing_kit_recents[0].tags, before);
        assert!(app.model.kits[0].open_tabs.contains(&destination));
        assert!(!app.model.kits[0].open_tabs.contains(&source));
    }

    /// Save As writes a clean copy: the original's changed-on-disk notice is
    /// not carried onto it, whether it lands elsewhere or on its own path.
    #[test]
    fn save_as_leaves_no_disk_notice_on_the_copy() {
        use crate::app::documents::disk_changes::DiskNotice;
        use crate::app::loose_fixture::{LooseKit, app};
        let fixture = LooseKit::new("save-as-notice", "halo3_mcc");
        for name in ["source", "destination"] {
            fixture.write_mcc(name, "model", |_| {});
        }
        let mut app = app();
        fixture.install(&mut app);
        let source = fixture.open(&mut app, "source.model");
        let entry = app.model.entry_for_key(&source).unwrap().clone();
        app.model.kits[0].disk.notices.insert(source.clone(), DiskNotice::Missing(entry.clone()));
        app.switch_to_saved_copy(0, &source, &entry, written_as_it_stands(&app, &source));
        assert!(!app.model.kits[0].disk.notices.contains_key(&source), "Save As onto its own path");

        let destination = fixture.key("destination.model");
        let saved = app.model.entry_for_key(&destination).unwrap().clone();
        app.model.kits[0].disk.notices.insert(source.clone(), DiskNotice::Missing(entry));
        app.switch_to_saved_copy(0, &source, &saved, written_as_it_stands(&app, &source));
        assert!(!app.model.kits[0].disk.notices.contains_key(&destination), "Save As elsewhere");
        assert!(!app.model.kits[0].disk.notices.contains_key(&source));
    }

    /// Many exports share `ExportFinished`; one finishing while a level export
    /// runs used to end the level's job, hiding its progress and releasing
    /// the container-write guard while its worker was still reading.
    #[test]
    fn only_the_level_exports_own_completion_ends_its_job() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        app.chimp.chimp_level_job = Some(ChimpLevelJob::for_test(7, kit));

        app.handle_export_finished(Ok("Extracted a texture".to_owned()));
        assert!(app.chimp.chimp_level_job.is_some(), "another export does not end it");
        assert_eq!(app.model.status, "Extracted a texture");

        app.handle_chimp_level_export_finished(6, Ok("an earlier level".to_owned()));
        assert!(app.chimp.chimp_level_job.is_some(), "nor does an earlier level job");

        app.handle_chimp_level_export_finished(7, Ok("Exported level".to_owned()));
        assert!(app.chimp.chimp_level_job.is_none());
        assert_eq!(app.model.status, "Exported level");
    }

    /// Progress names its job: a superseded export of the same kit still
    /// running must not move the current export's bar.
    #[test]
    fn a_level_exports_progress_moves_only_its_own_jobs_bar() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        app.chimp.chimp_level_job = Some(ChimpLevelJob::for_test(7, kit));
        app.handle_chimp_level_progress(kit, 6, ChimpLevelPhase::ReadingCells, 40, 50);
        assert_eq!(app.chimp.chimp_level_job.as_ref().unwrap().done, 0, "an older job's progress");
        app.handle_chimp_level_progress(kit, 7, ChimpLevelPhase::ReadingCells, 3, 50);
        let job = app.chimp.chimp_level_job.as_ref().unwrap();
        assert_eq!((job.done, job.total), (3, 50));
    }

    /// A plain Save leaves nothing for the periodic refresh to find, and the
    /// reference index knows what the saved tag now points at.
    #[test]
    fn a_saved_tag_updates_its_index_row_and_references() {
        let root = crate::core::test_kits::unique_temp_path("save-index");
        // Rows under a real game are told apart by this test's own folder.
        let game = GameId::Halo3;
        std::fs::create_dir_all(root.join("objects")).unwrap();
        let path = root.join("objects/crate.model");
        let mut tag = TagFile::new(locate_definitions_root().join("halo3_mcc/model.json")).unwrap();
        tag.write_atomic(&path).unwrap();
        let old_bytes = fs::read(&path).unwrap();
        let old_files = crate::core::test_kits::guarded_temp_dir("before-save");
        let old_file = old_files.path().join("crate.model");
        fs::hard_link(&path, &old_file).unwrap();
        let names = TagNameIndex::default();
        let entries =
            crate::core::source::scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        crate::core::source::save_entry_index(game.as_str(), &root, &entries).unwrap();
        let entry = entries[0].clone();

        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            reverse_dependencies: Some(std::sync::Arc::new(TagDependencies::default())),
            ..loose_source(&root, Some(game), names.clone(), entries)
        });
        crate::core::document::apply::apply_field_edit(&mut tag, "render model", "mode:objects/crate")
            .unwrap();
        app.model.kits[0]
            .parsed_tags
            .insert(entry.key.clone(), TagDocument::modified(tag));

        let new_bytes = app.model.kits[0].parsed_tags[&entry.key].tag().write_atomic_bytes().unwrap();
        let saved = app.save_tag_by_key(&entry.key);
        assert_ne!(new_bytes, old_bytes);
        assert_eq!(fs::read(&path).unwrap(), new_bytes);
        assert_eq!(fs::read(&old_file).unwrap(), old_bytes, "Save replaced the path without rewriting the original file");
        let refresh = crate::core::source::refresh_entry_index(game.as_str(), &root, &names);
        let referrers = app.model.kits[0]
            .source
            .as_ref()
            .and_then(|source| source.reverse_dependencies.as_ref())
            .map(|index| {
                index
                    .dependents_for(u32::from_be_bytes(*b"mode"), "objects\\crate")
                    .to_vec()
            });

        crate::core::source::remove_test_index_source(game.as_str(), &root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(saved.is_ok(), "{saved:?}");
        assert!(
            !refresh.unwrap().changed,
            "the refresh finds the save already indexed"
        );
        assert_eq!(referrers, Some(vec![entry.key.clone()]));
    }

    /// A reference-index build reads every tag before it reports. A tag saved
    /// while it ran had its new references recorded, and then the finished
    /// build replaced the index with what it had read before the save. The
    /// saved tag's fingerprint was current, so no refresh ever fixed it.
    #[test]
    fn a_tag_saved_during_a_reference_build_keeps_its_new_references() {
        let root = crate::core::test_kits::unique_temp_path("save-during-build");
        // Rows under a real game are told apart by this test's own folder.
        let game = GameId::Halo3;
        std::fs::create_dir_all(root.join("objects")).unwrap();
        let path = root.join("objects/crate.model");
        let mut tag = TagFile::new(locate_definitions_root().join("halo3_mcc/model.json")).unwrap();
        tag.write_atomic(&path).unwrap();
        let names = TagNameIndex::default();
        let entries =
            crate::core::source::scan_folder_subtree_entries(&root, Path::new(""), &names).unwrap();
        crate::core::source::save_entry_index(game.as_str(), &root, &entries).unwrap();
        let entry = entries[0].clone();

        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData { game: None, ..loose_source(&root, Some(game), names, entries) });
        // A build starts, and reads the tag as it is: pointing at nothing.
        let stamp = app.model.kit_stamp();
        let jobs = &mut app.model.kits[0].index_jobs;
        jobs.building_references = true;
        jobs.references_build_request = Some(stamp.generation);
        let mut read_before_the_save = TagDependencies::default();
        read_before_the_save.set_tag_dependencies(entry.key.clone(), Vec::new());

        // Then the tag is edited and saved while the build is still running.
        crate::core::document::apply::apply_field_edit(&mut tag, "render model", "mode:objects/crate")
            .unwrap();
        app.model.kits[0]
            .parsed_tags
            .insert(entry.key.clone(), TagDocument::modified(tag));
        let saved = app.save_tag_by_key(&entry.key);
        app.handle_reverse_dependencies_built(stamp, read_before_the_save, 0);

        let referrers = app.model.kits[0]
            .source
            .as_ref()
            .and_then(|source| source.reverse_dependencies.as_ref())
            .map(|index| {
                index
                    .dependents_for(u32::from_be_bytes(*b"mode"), "objects\\crate")
                    .to_vec()
            });
        crate::core::source::remove_test_index_source(game.as_str(), &root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(saved.is_ok(), "{saved:?}");
        assert_eq!(referrers, Some(vec![entry.key.clone()]));
        assert!(
            app.model.kits[0]
                .index_jobs
                .references_changed_during_build
                .is_empty(),
            "the changes are spent once the build lands"
        );
    }

    /// The refresh used to drop every write error and every unreadable tag
    /// without a word; they now reach the status line.
    #[test]
    fn a_refresh_reports_a_tag_whose_references_cannot_be_read() {
        let root = crate::core::test_kits::unique_temp_dir("refresh-errors");
        std::fs::create_dir_all(root.join("objects")).unwrap();
        let good = root.join("objects/good.model");
        TagFile::new(locate_definitions_root().join("halo3_mcc/model.json"))
            .unwrap()
            .write_atomic(&good)
            .unwrap();
        let bad = root.join("objects/bad.model");
        std::fs::write(&bad, b"not a tag").unwrap();
        let entry = |path: &Path| TagEntry {
            key: file_entry_key(path),
            display_path: path
                .strip_prefix(&root)
                .unwrap()
                .display()
                .to_string(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            group_name: None,
            location: TagEntryLocation::LooseFile(path.to_path_buf()),
        };
        let refresh = EntryIndexRefresh { added: 2, ..EntryIndexRefresh::all_touched(vec![entry(&good), entry(&bad)]) };
        let source = TagSource::LooseFolder {
            root: root.clone(),
            game: None,
            definitions_root: PathBuf::new(),
        };
        let game = format!("refresh_errors_{}", std::process::id());
        let refresh = persist_entry_index_changes(&game, &root, &source, refresh);
        crate::core::source::remove_test_index_rows(&game);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(refresh.touched_dependencies.len(), 1, "the good tag is read");
        assert_eq!(refresh.errors.len(), 1, "{:?}", refresh.errors);
        assert!(refresh.errors[0].contains("bad.model"), "{:?}", refresh.errors);
    }

    fn write_classic_ce_tag(path: &Path, group: [u8; 4]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut bytes = [0u8; 64];
        bytes[36..40].copy_from_slice(&group);
        bytes[60..64].copy_from_slice(b"blam");
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn save_as_registers_classic_ce_copy_in_loaded_folder() {
        let root = crate::core::test_kits::unique_temp_path("save-as-register-ce");
        let old_path = root.join("objects").join("old").join("old.gbxmodel");
        write_classic_ce_tag(&old_path, *b"mod2");
        std::fs::create_dir_all(root.join("objects")).unwrap();

        let names = TagNameIndex::default();
        let old_entry = loose_file_entry(&root, &old_path, &names)
            .unwrap()
            .expect("old CE tag should probe");
        let entries = vec![old_entry];
        let mut source = LoadedSourceData {
            tree: crate::core::source::build_folder_directory_tree(&root).unwrap(),
            group_tree: crate::core::source::build_group_tree(&entries),
            ..loose_source(&root, None, names, entries)
        };

        let saved_path = root.join("saved").join("cyborg.gbxmodel");
        write_classic_ce_tag(&saved_path, *b"mod2");

        let registered = register_saved_copy_in_loaded_source(&mut source, &saved_path).unwrap();
        // The key the folder scan gives the copy. The root is a temp folder,
        // which is not canonical on macOS (/var is /private/var), and keying the
        // copy off canonical paths gave it a key the scan never makes.
        let scanned_key = loose_file_entry(&root, &saved_path, &TagNameIndex::default())
            .unwrap()
            .unwrap()
            .key;

        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            registered.map(|entry| entry.key),
            Some(scanned_key.clone()),
            "the registered entry is the one the browser now holds"
        );
        assert!(
            source.entries.iter().any(|entry| entry.key == scanned_key),
            "the copy is keyed like the folder scan"
        );
        assert!(
            source
                .tree
                .children
                .iter()
                .any(|node| node.label == "saved")
        );
        assert!(source.entries.iter().any(|entry| {
            entry.display_path == r"saved\cyborg.gbxmodel"
                && entry.group_tag == u32::from_be_bytes(*b"mod2")
        }));
        assert!(source.all_entries.iter().any(|entry| {
            entry.display_path == r"saved\cyborg.gbxmodel"
                && entry.group_tag == u32::from_be_bytes(*b"mod2")
        }));
        assert!(source.group_tree.children.iter().any(|node| {
            node.entries
                .iter()
                .any(|&index| source.all_entries[index].display_path == r"saved\cyborg.gbxmodel")
        }));
    }

    /// New Tag offers every game whose definitions are bundled, as a game:
    /// Halo 5's folder is `GameId::Halo5`, not a string beside the others.
    #[test]
    fn new_tag_offers_each_bundled_definitions_folder_as_a_game() {
        let games = available_definition_games_uncached();
        assert!(!games.contains(&GameId::Halo5), "Halo 5 tags are never created: {games:?}");
        assert!(games.contains(&GameId::Halo3), "{games:?}");
        assert!(games.windows(2).all(|pair| pair[0].as_str() < pair[1].as_str()), "sorted by id: {games:?}");
    }

    /// A new tag's extension is its game's name for the group. The cross-game
    /// table names Halo 4's `ldsc` load_screen_globals and its `hsc*`
    /// scenario_hs_source_file, after the game that defines them that way.
    #[test]
    fn new_tags_take_their_games_own_extension() {
        let groups = load_new_tag_groups(GameId::Halo4).expect("halo4 groups");
        let extension = |fourcc: &[u8; 4]| {
            let tag = u32::from_be_bytes(*fourcc);
            groups
                .iter()
                .find(|group| group.group_tag == tag)
                .map(|group| group.extension.clone())
        };
        assert_eq!(extension(b"ldsc").as_deref(), Some("load_screen"));
        assert_eq!(extension(b"hsc*").as_deref(), Some("hsc"));
    }

    #[test]
    fn new_tag_dialog_path_uses_selected_file_name_inside_tags_root() {
        let root = Path::new("C:/kit/tags");

        let (output, display) =
            new_tag_output_path_from_dialog(root, Path::new("C:/kit/tags/objects/foo"), "shader")
                .unwrap();
        assert_eq!(output, PathBuf::from("C:/kit/tags/objects/foo.shader"));
        assert_eq!(display, r"objects\foo.shader");

        let (output, display) = new_tag_output_path_from_dialog(
            root,
            Path::new("C:/kit/tags/objects/foo.model"),
            "shader",
        )
        .unwrap();
        assert_eq!(output, PathBuf::from("C:/kit/tags/objects/foo.shader"));
        assert_eq!(display, r"objects\foo.shader");

        // A dot inside the name is not an extension to replace.
        let (output, display) =
            new_tag_output_path_from_dialog(root, Path::new("C:/kit/tags/fx/scale_1.5"), "model")
                .unwrap();
        assert_eq!(output, PathBuf::from("C:/kit/tags/fx/scale_1.5.model"));
        assert_eq!(display, r"fx\scale_1.5.model");
        let (output, _) =
            new_tag_output_path_from_dialog(root, Path::new("C:/kit/tags/rock.v2"), "model").unwrap();
        assert_eq!(output, PathBuf::from("C:/kit/tags/rock.v2.model"));

        assert!(
            new_tag_output_path_from_dialog(root, Path::new("C:/other/foo.shader"), "shader")
                .is_err()
        );
        assert!(
            new_tag_output_path_from_dialog(
                root,
                Path::new("C:/kit/tags/../other/foo.shader"),
                "shader",
            )
            .is_err()
        );
    }

    /// A folder picked through a symlink to the tags folder is inside it, as
    /// Save As decides, and the new tag is spelled under the kit's root.
    #[cfg(unix)]
    #[test]
    fn a_new_tag_picked_through_a_symlinked_root_is_inside_it() {
        let base = crate::core::test_kits::unique_temp_dir("new-tag-symlink");
        let root = base.join("tags");
        std::fs::create_dir_all(root.join("objects")).unwrap();
        let alias = base.join("alias");
        std::os::unix::fs::symlink(&root, &alias).unwrap();
        let result = new_tag_output_path_from_dialog(&root, &alias.join("objects").join("crate"), "model");
        std::fs::remove_dir_all(&base).unwrap();
        let (output, display) = result.expect("inside the tags folder");
        assert_eq!(output, root.join("objects").join("crate.model"));
        assert_eq!(display, r"objects\crate.model");
    }
}
