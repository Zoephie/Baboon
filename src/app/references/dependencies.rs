//! Building the reverse-dependency index, listing unreferenced tags, and fixing
//! a tag's broken dependencies against the tags that exist.

use super::*;

use std::ops::ControlFlow;

use blam_sim::tag_files::TagKit;

use crate::app::kits::ScanCancel;
use crate::app::ui_kit::pace;
use crate::core::document::ContentStamp;
use crate::core::source::rows::{RowParts, scan_stamped_rows_by};
use crate::core::source::{ReadStamp, load_reverse_dependency_index_for_build, read_entry_scan, save_reference_rows};

/// The undo step a fix makes.
const FIX_DEPENDENCIES: &str = "Fix Tag Dependencies";
static NEXT_REFERENCE_BUILD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
thread_local! {
    pub(in crate::app) static DEPENDENCY_READS: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

impl Baboon {
    /// Points the open tag's broken references at the one tag of that name
    /// and group the kit has.
    ///
    /// Looking up each reference's file and the kit's entries runs on a
    /// worker, over the content the document holds now.
    /// [`Self::handle_dependencies_fixed`] takes the result in, unless the
    /// tag was edited meanwhile.
    pub(in crate::app) fn fix_current_tag_dependencies(&mut self) {
        if self.refuse_read_only_edit(self.model.active) || self.refuse_fixing_name_references(self.model.active) {
            return;
        }
        let Some(key) = self.model.kits[self.model.active].selected_key.clone() else {
            self.model.warning("No tag selected");
            return;
        };
        if self.refuse_while_reloading(&key) {
            return;
        }
        let Some(entry) = self.model.entry_for_key(&key).cloned() else {
            self.model.warning("Selected tag is no longer in the source");
            return;
        };
        let TagEntryLocation::LooseFile(_) = entry.location else {
            self.model.warning("Fix Tag Dependencies requires a loose-folder tag");
            return;
        };
        let Some(root) = self.model.loaded_tags_root() else {
            self.model.warning("Fix Tag Dependencies requires a loaded tags folder");
            return;
        };
        let (tag, made_from) = match self.model.kits[self.model.active].parsed_tags.get(&key) {
            None => {
                self.model.warning("Load the selected tag before fixing dependencies");
                return;
            }
            Some(doc) if doc.tag().endian != Endian::Le => {
                self.model.warning("Only little-endian loose tags can be edited");
                return;
            }
            Some(doc) => doc.share(),
        };
        let entries = match self.model.dependency_database_entries() {
            Ok(entries) => entries,
            Err(error) => {
                self.model.error(format!("Could not build dependency database: {error}"));
                return;
            }
        };
        let names = self.model.names().clone();
        let stamp = self.model.kit_stamp();
        let lines = self.tx.clone();
        let panic_key = key.clone();
        self.model.info("Fixing tag dependencies…");
        self.spawn_job(
            move || {
                let mut fixed_tag = TagFile::clone(&tag);
                let candidates = dependency_candidates_of(&fixed_tag, &entries, &names);
                drop(entries);
                let report = fix_tag_dependencies_in_tag(&mut fixed_tag, &root, &names, &candidates);
                let result = if report.fixed > 0 {
                    Ok((Arc::new(fixed_tag), report.fixed))
                } else if report.unresolved == 0 && report.ambiguous == 0 {
                    Ok((tag, 0))
                } else {
                    Err(report.status())
                };
                // The report goes to the terminal ahead of the answer.
                for line in report.lines {
                    let _ = lines.send(WorkerMessage::TerminalLine(line));
                }
                WorkerMessage::DependenciesFixed { stamp, key, made_from, result }
            },
            move |error| WorkerMessage::DependenciesFixed {
                stamp,
                key: panic_key,
                made_from,
                result: Err(format!("Fixing the dependencies crashed: {error}")),
            },
        );
    }

    /// Applies `WorkerMessage::DependenciesFixed`: the fixed tag and how many
    /// references were fixed, or why none could be.
    ///
    /// Both the document and the candidate paths must still be current.
    pub(in crate::app) fn handle_dependencies_fixed(
        &mut self,
        stamp: KitStamp,
        key: &str,
        made_from: ContentStamp,
        result: Result<(Arc<TagFile>, usize), String>,
    ) {
        let Some(kit_index) = self.model.kit_index(stamp.kit) else {
            return;
        };
        let kit = &self.model.kits[kit_index];
        let stale = if kit.generation != stamp.generation {
            Some("the tag list changed; run Fix Tag Dependencies again")
        } else if kit.loading_tags.contains(key) {
            Some("the tag is reloading; try again in a moment")
        } else {
            match kit.parsed_tags.get(key) {
                Some(doc) if doc.content_stamp() == made_from => None,
                Some(_) => Some("the tag was edited"),
                None => Some("the tag was closed"),
            }
        };
        if let Some(reason) = stale {
            let text = format!("The dependency fixes were not applied: {reason}");
            self.push_terminal_lines_in(stamp.kit, [text.clone()]);
            self.model.warning(text);
            return;
        }
        let (tag, fixed) = match result {
            Ok(done) => done,
            Err(error) => {
                self.model.warning(error);
                return;
            }
        };
        if fixed == 0 {
            self.model.info("No broken dependencies found");
            return;
        }
        let kit = &mut self.model.kits[kit_index];
        let Some(doc) = kit.parsed_tags.get_mut(key) else { return };
        let taken = doc.replace_with(made_from, tag, FIX_DEPENDENCIES);
        match taken {
            Ok(committed) => {
                // A draft still holding a fixed field's old path would write
                // it back when committed.
                self.views[stamp.kit].edit_buffers.forget_tag(key);
                self.commit_documents(kit_index, vec![(key.to_owned(), committed)]);
                self.model.info(format!(
                    "Fixed {fixed} dependenc{}; the terminal lists each one",
                    if fixed == 1 { "y" } else { "ies" }
                ));
            }
            Err(reason) => {
                let text = format!("The dependency fixes were not applied: {reason}");
                self.push_terminal_lines_in(stamp.kit, [text.clone()]);
                self.model.warning(text);
            }
        }
    }

    pub(in crate::app) fn show_unreferenced_tags(&mut self) {
        match self.model.unreferenced_entries() {
            Some(entries) => {
                let note = entries
                    .is_empty()
                    .then(|| "Every tag is referenced by at least one other tag.".to_owned());
                self.dialogs.open(QueryResultsWindow::new(TagQueryResults {
                    kit: self.model.active_kit_id(),
                    title: format!("Unreferenced tags ({})", entries.len()),
                    entries,
                    annotations: Vec::new(),
                    note,
                    ref_target: None,
                }));
            }
            None => {
                self.dialogs.open(QueryResultsWindow::new(TagQueryResults::note_only(
                    self.model.active_kit_id(),
                    "Unreferenced tags",
                    self.model.reference_index_unavailable_note(),
                )));
            }
        }
    }

    /// Build the reverse-dependency index in the background so the
    /// find-references / unreferenced / Content Explorer features work without
    /// first running a move/rename. Idempotent: skips while a build is running,
    /// and skips an already-present index unless `force` is set (Tools →
    /// Rebuild). Loose-folder sources only; the result is persisted to disk so
    /// future launches load it instantly.
    pub(in crate::app) fn begin_build_reverse_dependencies(&mut self, ctx: &egui::Context, force: bool) {
        self.begin_build_reverse_dependencies_in(self.model.active, ctx, force, false);
    }

    /// The index build that follows `kit_index`'s completed scan. Named by
    /// kit rather than read off the focus: the scan finishes whenever it
    /// finishes, and the user may be in another game by then.
    pub(in crate::app) fn begin_build_reverse_dependencies_for_entry_index(
        &mut self,
        kit_index: usize,
        ctx: &egui::Context,
    ) {
        self.begin_build_reverse_dependencies_in(kit_index, ctx, false, true);
    }

    pub(in crate::app) fn begin_build_reverse_dependencies_in(
        &mut self,
        kit_index: usize,
        ctx: &egui::Context,
        force: bool,
        paired_entry_index_build: bool,
    ) {
        if self.model.kits[kit_index].index_jobs.building_references
            || self.model.kits[kit_index].scanning_entries
        {
            return;
        }
        let Some(source) = self.model.kits[kit_index].source.as_ref() else {
            return;
        };
        // Loose folders index automatically after their scan. Containers are
        // indexable too, but only on request (Tools → Build Reference Index):
        // container tags carry no dependency-list stream, so every tag has to be
        // parsed — for Campaign Evolved that is ~12k tags and several GB of
        // reads, too much to run behind every mount.
        let is_loose = source.source.is_loose_folder();
        if !is_loose && !source.source.is_container_set() {
            return;
        }
        if source.reverse_dependencies.is_some() && !force {
            return;
        }
        // A container mount enumerates every tag up front. A loose folder must
        // use its completed scan only: an index built from the lazy browser
        // subset would be wrong (it would flag tags as unreferenced just because
        // their referrers weren't scanned).
        let entries = if is_loose {
            source.all_entries.shared()
        } else {
            source.shared_full_entry_set()
        };
        if entries.is_empty() && is_loose && source.complete_scan {
            // Scanned, and there is nothing in it: an empty graph, not a
            // reason to scan again (which is what an empty folder did, forever).
            if let Some(source) = self.model.kits[kit_index].source.as_mut() {
                source.reverse_dependencies = Some(std::sync::Arc::new(TagDependencies::default()));
            }
            return;
        }
        if entries.is_empty() {
            // The full entry set isn't ready yet, so kick the scan first.
            // `begin_scan_all_entries` is idempotent (guards on
            // `scanning_entries`); the update loop re-enters here and builds the
            // index once the scan lands. Containers have nothing to scan — an
            // empty mount simply has nothing to index.
            if is_loose {
                if !self.model.kits[kit_index].scanning_entries {
                    self.model.info("Indexing tags, then building reference index…");
                }
                self.begin_scan_all_entries_in(
                    kit_index,
                    ctx,
                    "Indexing tags, then building reference index...",
                );
            }
            return;
        }
        let tag_source = source.source.clone();
        let tags = source.tags.clone();
        // The index database still has the references of every tag whose file
        // did not change since they were read. A forced rebuild reads all.
        let persistence = source.game.zip(source.source.loose_root().map(Path::to_path_buf));
        let kit = &self.model.kits[kit_index];
        let stamp = KitStamp {
            kit: kit.id,
            generation: NEXT_REFERENCE_BUILD.fetch_add(1, Ordering::Relaxed),
        };
        let tx = self.tx.clone();
        let (cancel, stop) = ScanCancel::new();
        self.model.kits[kit_index].index_jobs.reference_cancel = Some(cancel);
        self.model.kits[kit_index].index_jobs.building_references = true;
        self.model.kits[kit_index].index_jobs.references_build_request = Some(stamp.generation);
        self.model.kits[kit_index]
            .index_jobs
            .references_changed_during_build
            .clear();
        self.model.kits[kit_index].index_jobs.references_for_entry_index = paired_entry_index_build;
        self.model.kits[kit_index].index_jobs.reference_progress = Some(ReferenceIndexProgressState {
            label: "Building reference index...".to_owned(),
            processed: 0,
            total: entries.len(),
        });
        if paired_entry_index_build {
            self.dialogs.open(IndexingNotice);
        }
        self.model.info("Building reference index…");
        // A build that panicked used to send nothing and leave the index
        // "building" for the session; it reports every tag missing instead.
        let entry_total = entries.len();
        let (worker_tx, worker_ctx) = (tx.clone(), ctx.clone());
        spawn_worker(&tx, ctx, move || {
            let (tx, ctx) = (worker_tx, worker_ctx);
            let total = entries.len();
            let _ = tx.send(WorkerMessage::ReferenceIndexProgress {
                stamp,
                processed: 0,
                total,
            });
            let known = persistence.as_ref().filter(|_| !force)
                .and_then(|(game, root)| load_reverse_dependency_index_for_build(game.as_str(), root, &stop));
            let reported = std::sync::atomic::AtomicUsize::new(0);
            let progress = |processed: usize, total: usize| {
                // Every 32 tags and at the end, however often the pass says.
                if processed < total && processed < reported.load(Ordering::Relaxed) + 32 {
                    return;
                }
                reported.store(processed, Ordering::Relaxed);
                let _ = tx.send(WorkerMessage::ReferenceIndexProgress { stamp, processed, total });
                pace::answer(&ctx);
            };
            let (index, missing, read) = build_reference_index(&tags, &tag_source, &entries, known, &stop, &progress);
            if let (0, Some((game, root))) = (missing, persistence)
                && let Err(error) = save_reference_rows(game.as_str(), &root, &index, &read, &stop)
            {
                eprintln!("reverse-dependency index save failed: {error:#}");
            }
            WorkerMessage::ReverseDependenciesBuilt {
                stamp,
                index,
                missing,
            }
        }, move |_| WorkerMessage::ReverseDependenciesBuilt {
            stamp,
            index: TagDependencies::default(),
            missing: entry_total,
        });
    }
}

/// The reference index, the missing count and the file stamps of the rows
/// actually read. A row can be unreadable, change as it is read, or be lost
/// when a thread panics: anything
/// referenced only by such a tag shows as unreferenced, so an index with any
/// missing is reported as incomplete and not saved.
///
/// `known` holds references that are up to date already; only the other tags
/// are read. `progress` hears how many of all entries are done, and of how
/// many.
fn build_reference_index<'a>(
    tags: &TagKit,
    source: &TagSource,
    entries: &'a [TagEntry],
    known: Option<TagDependencies>,
    stop: &AtomicBool,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> (TagDependencies, usize, Vec<(&'a TagEntry, ReadStamp)>) {
    if stop.load(Ordering::Relaxed) {
        return (TagDependencies::default(), entries.len(), Vec::new());
    }
    let total = entries.len();
    let mut index = known.unwrap_or_default();
    let unread: Option<Vec<&TagEntry>> = if index.is_empty() {
        None
    } else {
        let listed: HashSet<&str> = entries.iter().map(|entry| entry.key.as_str()).collect();
        let gone: Vec<String> =
            index.tag_keys().filter(|key| !listed.contains(key)).map(str::to_owned).collect();
        for key in &gone {
            index.clear_tag(key);
        }
        Some(entries.iter().filter(|entry| !index.contains_tag(&entry.key)).collect())
    };
    let unread_count = unread.as_ref().map_or(total, Vec::len);
    let entry_at = |at: usize| unread.as_ref().map_or_else(|| &entries[at], |unread| unread[at]);
    let done_before = total - unread_count;
    let mut read = Vec::with_capacity(unread_count);
    let mut stamps = Vec::new();
    let loose = source.is_loose_folder();
    scan_stamped_rows_by(
        tags,
        source,
        (unread_count, entry_at),
        RowParts { references: true, values: false },
        stop,
        &|processed, _| progress(done_before + processed, total),
        &mut |at, stamp, row| {
            let entry = entry_at(at);
            if let Ok(row) = row
                && (!loose || stamp.still_current(entry))
            {
                read.push((entry.key.clone(), row.references));
                if loose {
                    stamps.push((entry, stamp));
                }
            }
            ControlFlow::Continue(())
        },
    );
    let missing = unread_count - read.len();
    index.set_many(read);
    (index, missing, stamps)
}

/// [`build_reference_index`] of everything in `tag_source`, with a reader of
/// its own: what the test fixtures index with, so the tests exercise the
/// build that ships.
#[cfg(test)]
pub(in crate::app) fn build_reverse_dependency_index_parallel(
    tag_source: &TagSource,
    entries: &[TagEntry],
    progress: impl Fn(usize) + Sync,
) -> (TagDependencies, usize) {
    let definitions_root =
        tag_source.definitions_root().map_or_else(locate_definitions_root, Path::to_path_buf);
    let tags = TagKit::of_source(tag_source, &definitions_root);
    let (index, missing, _) = build_reference_index(&tags, tag_source, entries, None, &AtomicBool::new(false), &|processed, _| {
        progress(processed);
    });
    (index, missing)
}

type DependencyCandidateIndex = HashMap<(u32, String), Vec<String>>;

#[derive(Default)]
pub(in crate::app) struct DependencyFixReport {
    scanned: usize,
    pub(in crate::app) fixed: usize,
    already_ok: usize,
    pub(in crate::app) unresolved: usize,
    pub(in crate::app) ambiguous: usize,
    skipped: usize,
    pub(in crate::app) lines: Vec<String>,
}

impl DependencyFixReport {
    fn status(&self) -> String {
        if self.fixed > 0 {
            format!(
                "Fixed {} dependenc{} ({} unresolved, {} ambiguous)",
                self.fixed,
                if self.fixed == 1 { "y" } else { "ies" },
                self.unresolved,
                self.ambiguous
            )
        } else if self.unresolved == 0 && self.ambiguous == 0 {
            format!(
                "No broken dependencies found across {} reference(s)",
                self.scanned
            )
        } else {
            format!(
                "No dependencies auto-fixed ({} unresolved, {} ambiguous)",
                self.unresolved, self.ambiguous
            )
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::app) struct TagReferenceUse {
    pub(in crate::app) field_path: String,
    pub(in crate::app) group_tag: u32,
    pub(in crate::app) rel_path: String,
}

pub(in crate::app) fn fix_tag_dependencies_in_tag(
    tag: &mut TagFile,
    tags_root: &Path,
    names: &TagNameIndex,
    index: &DependencyCandidateIndex,
) -> DependencyFixReport {
    let mut refs = Vec::new();
    collect_tag_references(tag.root(), "", &mut refs);

    let mut report = DependencyFixReport {
        scanned: refs.len(),
        lines: vec![format!(
            "Fix Tag Dependencies: scanned {} reference(s)",
            refs.len()
        )],
        ..Default::default()
    };
    let mut fixes = Vec::new();
    for reference in refs {
        let Some(extension) = group_extension(names, reference.group_tag) else {
            report.skipped += 1;
            report.lines.push(format!(
                "Skipped {}: unknown group {}",
                reference.field_path,
                format_group_tag(reference.group_tag)
            ));
            continue;
        };
        if dependency_target_exists(tags_root, &reference.rel_path, extension) {
            report.already_ok += 1;
            continue;
        }

        let leaf = dependency_leaf_key(&reference.rel_path);
        let key = (reference.group_tag, leaf.clone());
        let candidates = index.get(&key).map(Vec::as_slice).unwrap_or(&[]);
        match candidates {
            [candidate] if !candidate.eq_ignore_ascii_case(&reference.rel_path) => {
                fixes.push((reference, candidate.clone()));
            }
            [] => {
                report.unresolved += 1;
                report.lines.push(format!(
                    "Unresolved {}: {}",
                    reference.field_path,
                    format_reference_path(names, reference.group_tag, &reference.rel_path)
                ));
            }
            // The one tag with that name is the referenced path itself, in
            // other letters: there is nothing to choose between, and nothing
            // to rewrite it to.
            [_] => {
                report.unresolved += 1;
                report.lines.push(format!(
                    "Unresolved {}: {} exists only in another letter case",
                    reference.field_path,
                    format_reference_path(names, reference.group_tag, &reference.rel_path)
                ));
            }
            _ => {
                report.ambiguous += 1;
                report.lines.push(format!(
                    "Ambiguous {}: {} candidate(s) named {}.{}",
                    reference.field_path,
                    candidates.len(),
                    leaf,
                    extension
                ));
            }
        }
    }

    for (reference, fixed_path) in fixes {
        let mut root = tag.root_mut();
        let Some(mut field) = root.field_path_mut(&reference.field_path) else {
            report.unresolved += 1;
            report.lines.push(format!(
                "Skipped {}: field path no longer resolves",
                reference.field_path
            ));
            continue;
        };
        let result = field.set(TagFieldData::TagReference(TagReferenceData {
            group_tag_and_name: Some((reference.group_tag, fixed_path.clone())),
        }));
        match result {
            Ok(()) => {
                report.fixed += 1;
                report.lines.push(format!(
                    "Fixed {}: {} -> {}",
                    reference.field_path,
                    format_reference_path(names, reference.group_tag, &reference.rel_path),
                    format_reference_path(names, reference.group_tag, &fixed_path)
                ));
            }
            Err(error) => {
                report.unresolved += 1;
                report.lines.push(format!(
                    "Skipped {}: could not write dependency ({error:?})",
                    reference.field_path
                ));
            }
        }
    }

    report.lines.push(report.status());
    report
}

pub(in crate::app) fn collect_tag_references(
    tag_struct: TagStruct<'_>,
    path_prefix: &str,
    refs: &mut Vec<TagReferenceUse>,
) {
    visit_tag_references(tag_struct, Some(path_prefix), &mut |field_path, group_tag, rel_path| {
        refs.push(TagReferenceUse {
            field_path: field_path.unwrap_or_default(),
            group_tag,
            rel_path,
        });
    });
}

// The field walk (`tag_field_visitor`) and the reference walk over it
// (`tag_group_dependencies`) are the engine's.
pub(in crate::app) use blam_tags::tag_files::tag_field_visitor::{FieldSegment, struct_or_resource, visit_fields};
use blam_tags::tag_files::tag_group_dependencies::visit_tag_references;

/// Every tag of `entries` by group and name: what
/// [`fix_tag_dependencies_in_tag`] looks broken references up in, for a run
/// over many tags.
pub(in crate::app) fn build_dependency_candidate_index(
    entries: &[TagEntry],
    names: &TagNameIndex,
) -> DependencyCandidateIndex {
    dependency_candidates(entries, names, None)
}

/// [`build_dependency_candidate_index`] with only the names `tag` itself
/// references: one tag needs a handful of the kit's.
fn dependency_candidates_of(tag: &TagFile, entries: &[TagEntry], names: &TagNameIndex) -> DependencyCandidateIndex {
    let mut refs = Vec::new();
    collect_tag_references(tag.root(), "", &mut refs);
    let mut wanted: HashMap<u32, HashSet<String>> = HashMap::new();
    for reference in refs {
        wanted
            .entry(reference.group_tag)
            .or_default()
            .insert(dependency_leaf_key(&reference.rel_path));
    }
    dependency_candidates(entries, names, Some(&wanted))
}

/// The paths of `entries` by group and name, in order; of the names `wanted`
/// lists per group, or of all.
fn dependency_candidates(
    entries: &[TagEntry],
    names: &TagNameIndex,
    wanted: Option<&HashMap<u32, HashSet<String>>>,
) -> DependencyCandidateIndex {
    let mut index: DependencyCandidateIndex = HashMap::new();
    let mut seen = HashSet::new();
    for entry in entries {
        let leaves = match wanted {
            None => None,
            Some(wanted) => match wanted.get(&entry.group_tag) {
                Some(leaves) => Some(leaves),
                None => continue,
            },
        };
        let rel_path = dependency_entry_reference_path(entry, names);
        let leaf = dependency_leaf_key(&rel_path);
        if leaves.is_some_and(|leaves| !leaves.contains(&leaf)) {
            continue;
        }
        if !seen.insert((entry.group_tag, rel_path.to_ascii_lowercase())) {
            continue;
        }
        index
            .entry((entry.group_tag, leaf))
            .or_default()
            .push(rel_path);
    }
    for candidates in index.values_mut() {
        candidates.sort();
    }
    index
}

pub(in crate::app) fn read_entry_dependencies(
    source: &TagSource,
    entry: &TagEntry,
) -> Result<Vec<TagDependency>, String> {
    #[cfg(test)]
    DEPENDENCY_READS.with(|reads| {
        if let Some(reads) = reads.borrow_mut().as_mut() { reads.push(entry.key.clone()); }
    });
    // A group whose definition has no tag reference field (a bitmap, say)
    // references nothing; reading it, often in full, would only find that out.
    if crate::core::group_hierarchy::never_references(source.game(), entry) {
        return Ok(Vec::new());
    }
    match &entry.location {
        // A loose tag usually carries a `want` (dependency-list) stream, which
        // is far cheaper to read than the whole tag.
        TagEntryLocation::LooseFile(path) => {
            if let Some(refs) = TagFile::read_dependency_references(path)
                .map_err(|error| format!("Could not read dependency list: {error}"))?
            {
                return Ok(refs
                    .into_iter()
                    .map(|(group_tag, rel_path)| TagDependency {
                        group_tag,
                        rel_path: sanitize_ref_path(&rel_path),
                    })
                    .collect());
            }
        }
        // Cache and container tags have no separate dependency-list stream to
        // shortcut through (verified: none of Campaign Evolved's 12,291
        // container tags has a `want` chunk), so they fall through to the parse
        // path below — which `read_entry` supports for both.
        TagEntryLocation::Monolithic { .. } | TagEntryLocation::Container { .. } => {}
        // A brand-new tag exists only as an in-memory document; it has no
        // payload to read here, and it is not yet referenced by anything.
        TagEntryLocation::NewContainer { .. } => return Ok(Vec::new()),
    }
    // Read past the shared table: a pass over the kit would push out the tags
    // a preview has there.
    let tag = read_entry_scan(source, entry).map_err(|error| format!("Could not parse tag: {error}"))?;
    Ok(TagDependencies::of_tag(tag.root()))
}

pub(in crate::app) fn reference_path_from_abs_file(
    tags_root: &Path,
    path: &Path,
    group_tag: u32,
    names: &TagNameIndex,
) -> Option<String> {
    let rel = path.strip_prefix(tags_root).ok()?;
    reference_path_from_rel_file(rel, group_tag, names)
}

pub(in crate::app) fn reference_path_from_rel_file(
    rel_file: &Path,
    group_tag: u32,
    names: &TagNameIndex,
) -> Option<String> {
    let path = tag_path::relative_tag_path(rel_file);
    if let Some(group) = names.name_for(group_tag)
        && let Some(name) = crate::core::group_folders::name_in_group_folder(&path, group)
    {
        return Some(name.to_owned());
    }
    Some(reference_path_without_group_extension(&path, group_tag, names))
}

impl Model {
    /// Every tag in the loaded folder, for Fix Tag Dependencies to match
    /// broken references against.
    ///
    /// This used to rescan the whole folder on the UI thread on every use,
    /// even with the completed scan already in memory, then replace
    /// `all_entries` without moving the kit generation and rewrite the whole
    /// index. The completed scan is kept current by single-tag upserts and the
    /// periodic refresh, so it is used as it is; before it exists, this says
    /// so rather than blocking on a scan of its own.
    pub(in crate::app) fn dependency_database_entries(&self) -> Result<Arc<Vec<TagEntry>>, String> {
        self.dependency_database_entries_in(self.active)
    }

    /// [`Self::dependency_database_entries`] for kit `kit`, which need not be
    /// the focused one.
    pub(in crate::app) fn dependency_database_entries_in(&self, kit: usize) -> Result<Arc<Vec<TagEntry>>, String> {
        let source = self.kits[kit]
            .source
            .as_ref()
            .ok_or_else(|| "no tag source is loaded".to_owned())?;
        if !source.source.is_loose_folder() {
            return Err("load a loose editing-kit tags folder first".to_owned());
        }
        if source.all_entries.is_empty() {
            return Err(
                "the tag index is still being built; try again once indexing finishes".to_owned(),
            );
        }
        Ok(source.all_entries.shared())
    }

    /// Explain why a reference lookup found no index, tailored to whether one is
    /// currently building (auto after the full scan, or via Tools → Build
    /// Reference Index).
    pub(in crate::app) fn reference_index_unavailable_note(&self) -> String {
        if self.kits[self.active].index_jobs.building_references
            || self.kits[self.active].scanning_entries
        {
            "Reference index is building — try again in a moment.".to_owned()
        } else {
            "Reference index unavailable — run Tools → Build Reference Index.".to_owned()
        }
    }
}

#[cfg(test)]
pub(in crate::app) mod tests {
    use crate::core::format::TagNameIndexExt as _;
    use super::*;
    use crate::app::tag_ops::new_tag::tests::new_container_entry;

    /// The shipped index build counts a tag it could not read as missing
    /// rather than dropping it.
    #[test]
    fn the_reference_index_build_counts_unreadable_tags_as_missing() {
        let source = TagSource::LooseFolder {
            root: PathBuf::from("C:/no-such-kit/tags"),
            game: None,
            definitions_root: PathBuf::new(),
        };
        let entries = [
            entry("no_such_folder\\missing.weapon", parse_group_tag("weap").unwrap()),
            entry("no_such_folder\\missing.biped", parse_group_tag("bipd").unwrap()),
        ];
        let (index, missing) = build_reverse_dependency_index_parallel(&source, &entries, |_| {});
        assert_eq!(missing, entries.len());
        assert_eq!(index.len(), 0);
    }

    /// A build takes the references the database still has as they are, reads
    /// only the other tags, and drops a saved tag that is no longer listed.
    #[test]
    fn the_reference_index_build_reads_only_tags_without_saved_references() {
        let source = TagSource::LooseFolder {
            root: PathBuf::from("C:/no-such-kit/tags"),
            game: None,
            definitions_root: PathBuf::new(),
        };
        let bitmap = parse_group_tag("bitm").unwrap();
        // Neither file exists: reading either would count it as missing.
        let known_entry = entry("objects\\known.weapon", parse_group_tag("weap").unwrap());
        let unread_entry = entry("objects\\unread.biped", parse_group_tag("bipd").unwrap());
        let dependency = TagDependency { group_tag: bitmap, rel_path: "bitmaps\\shared".to_owned() };
        let mut known = TagDependencies::default();
        known.set_tag_dependencies(known_entry.key.clone(), [dependency.clone()]);
        known.set_tag_dependencies("file:objects\\gone.model".to_owned(), [dependency]);
        let tags = TagKit::of_source(&source, Path::new(""));
        let entries = [known_entry, unread_entry];
        let progress = std::sync::Mutex::new(Vec::new());
        let (index, missing, _) = build_reference_index(
            &tags,
            &source,
            &entries,
            Some(known),
            &AtomicBool::new(false),
            &|done, total| progress.lock().unwrap().push((done, total)),
        );
        assert_eq!(missing, 1, "only the tag without saved references was read");
        assert_eq!(progress.into_inner().unwrap(), [(2, 2)]);
        assert_eq!(index.dependents_for(bitmap, "bitmaps\\shared").to_vec(), [entries[0].key.as_str()]);
    }

    pub(in crate::app) fn entry(display_path: &str, group_tag: u32) -> TagEntry {
        TagEntry {
            key: format!("file:{display_path}"),
            display_path: display_path.to_owned(),
            group_tag,
            group_name: None,
            location: TagEntryLocation::LooseFile(tag_path::to_relative(display_path)),
        }
    }

    fn container_entry(key: &str, display_path: &str, group_tag: u32) -> TagEntry {
        TagEntry {
            key: key.to_owned(),
            display_path: display_path.to_owned(),
            group_tag,
            group_name: None,
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: format!("Tags/{}.ubulk", tag_path::to_unreal(display_path)),
            },
        }
    }

    #[test]
    fn dependency_entry_reference_path_strips_only_group_extension() {
        let names = TagNameIndex::default();
        let bitmap = parse_group_tag("bitm").unwrap();
        let entry = entry("objects\\weapons\\decal_road_1.bitmap.bitmap", bitmap);

        assert_eq!(
            dependency_entry_reference_path(&entry, &names),
            "objects\\weapons\\decal_road_1.bitmap"
        );
    }

    #[test]
    fn container_reference_resolution_uses_group_and_normalized_path() {
        let names = TagNameIndex::default();
        let render_model = parse_group_tag("mode").unwrap();
        let weapon = parse_group_tag("weap").unwrap();
        let display_stem = "objects\\shared\\example";
        let entries = vec![
            entry(&format!("{display_stem}.render_model"), render_model),
            container_entry(
                "ublock:shared:model",
                &format!("{display_stem}.render_model"),
                render_model,
            ),
            container_entry(
                "ublock:shared:weapon",
                &format!("{display_stem}.weapon"),
                weapon,
            ),
        ];

        let model = container_entry_for_reference(
            &entries,
            render_model,
            "OBJECTS\\SHARED\\EXAMPLE.RENDER_MODEL",
            &names,
        )
        .expect("render-model reference should resolve");
        assert_eq!(model.key, "ublock:shared:model");

        let weapon_entry =
            container_entry_for_reference(&entries, weapon, r"objects\shared\example", &names)
                .expect("same path in another group should resolve independently");
        assert_eq!(weapon_entry.key, "ublock:shared:weapon");

        assert!(
            container_entry_for_reference(
                &entries,
                render_model,
                r"objects\shared\missing",
                &names
            )
            .is_none()
        );
    }

    /// A tag created this session is a reference target like any other: it is
    /// addressed by the same logical path, and "Open referenced tag" resolves
    /// through this lookup. Excluding it reported the tag as missing.
    #[test]
    fn container_reference_resolution_finds_an_unsaved_new_tag() {
        let names = TagNameIndex::default();
        let camera_track = parse_group_tag("trak").unwrap();
        let entries = vec![new_container_entry(
            "test\\example.camera_track",
            camera_track,
            "camera_track",
        )];

        let found = container_entry_for_reference(
            &entries,
            camera_track,
            r"test\example.camera_track",
            &names,
        )
        .expect("a new tag should resolve as a reference target");
        assert_eq!(found.key, "newtag:/Game/Tags/test/example-camera_track");
    }

    #[test]
    fn dependency_candidate_index_matches_by_group_and_leaf_name() {
        let names = TagNameIndex::default();
        let bitmap = parse_group_tag("bitm").unwrap();
        let shader = parse_group_tag("rmsh").unwrap();
        let entries = vec![
            entry("objects\\new\\run.bitmap", bitmap),
            entry("objects\\new\\run.shader", shader),
        ];

        let index = build_dependency_candidate_index(&entries, &names);

        assert_eq!(
            index
                .get(&(bitmap, "run".to_owned()))
                .cloned()
                .unwrap_or_default(),
            vec!["objects\\new\\run".to_owned()]
        );
        assert_eq!(
            index
                .get(&(shader, "run".to_owned()))
                .cloned()
                .unwrap_or_default(),
            vec!["objects\\new\\run".to_owned()]
        );
    }

    fn loose(root: &Path, all_entries: Vec<TagEntry>) -> LoadedSourceData {
        LoadedSourceData {
            label: "test".to_owned(),
            all_entries: all_entries.into(),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::LooseFolder {
                root: root.to_path_buf(),
                game: None,
                definitions_root: PathBuf::new(),
            }, Vec::new())
        }
    }

    /// Fix Tag Dependencies uses the completed scan it already has. It used to
    /// rescan the whole folder on the UI thread every time.
    #[test]
    fn fix_dependencies_uses_the_completed_scan_without_rescanning() {
        // An empty folder on disk: a rescan would find nothing.
        let root = crate::core::test_kits::unique_temp_dir("fix-deps");
        let known = TagEntry {
            key: "file:objects/a.model".to_owned(),
            display_path: "objects\\a.model".to_owned(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            group_name: None,
            location: TagEntryLocation::LooseFile(root.join("objects/a.model")),
        };
        let mut app = Baboon::for_test();
        app.install_loaded_source(loose(&root, vec![known]));
        let scanned = app
            .model.dependency_database_entries()
            .map(|entries| entries.len());

        let mut unscanned = Baboon::for_test();
        unscanned.install_loaded_source(loose(&root, Vec::new()));
        let waiting = unscanned.model.dependency_database_entries().is_err();

        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            scanned,
            Ok(1),
            "the in-memory scan, not a rescan of the empty folder"
        );
        assert!(
            waiting,
            "no scan yet: say so rather than scan on the UI thread"
        );
    }

    /// A loose kit with a model whose render model moved, open and selected.
    fn broken_reference_open(name: &str) -> (crate::app::loose_fixture::LooseKit, Baboon, String) {
        use crate::app::loose_fixture::{LooseKit, app, group_tag, set_reference};
        let kit = LooseKit::new(name, "halo3_mcc");
        let mode = group_tag("halo3_mcc", "render_model");
        kit.write_mcc("objects\\moved\\crate", "render_model", |_| {});
        kit.write_mcc("objects\\props\\crate", "model", |tag| {
            set_reference(tag, "render model", mode, "objects\\props\\crate");
        });
        let mut app = app();
        kit.install(&mut app);
        let key = kit.open(&mut app, "objects\\props\\crate.model");
        app.model.kits[0].selected_key = Some(key.clone());
        (kit, app, key)
    }

    /// The fix is an undo step of its own, named for what it did.
    #[test]
    fn fixing_dependencies_is_an_undo_step_of_its_own() {
        use crate::app::loose_fixture::{pump_until, reference_of};
        let (_kit, mut app, key) = broken_reference_open("fix-deps-undo");

        app.fix_current_tag_dependencies();
        pump_until(&mut app, "the fix to land", |app| app.model.kits[0].parsed_tags[&key].dirty.is_set());

        let doc = app.model.kits[0].parsed_tags.get_mut(&key).expect("still open");
        assert_eq!(
            reference_of(doc.tag(), "render model").as_deref(),
            Some("objects\\moved\\crate"),
            "{}",
            app.model.status
        );
        let (_, label) = doc
            .step(false, |_| Err("a step made this session holds its tag".to_owned()))
            .expect("the fix can be undone")
            .expect("the undone tag is at hand");
        assert_eq!(label, "Fix Tag Dependencies");
        assert!(!doc.journal.can_undo(), "the fix was not folded into another step");
    }

    /// A fix worked out for content the document no longer has is refused: it
    /// would take the edit made meanwhile back.
    #[test]
    fn a_fix_that_lands_after_an_edit_is_not_applied() {
        use crate::app::loose_fixture::reference_of;
        let (_kit, mut app, key) = broken_reference_open("fix-deps-moved");
        let stamp = app.model.kit_stamp();
        let doc = app.model.kits[0].parsed_tags.get_mut(&key).expect("open");
        let (fixed, made_from) = doc.share();
        doc.test_touch();

        app.handle_dependencies_fixed(stamp, &key, made_from, Ok((fixed, 1)));

        let doc = &app.model.kits[0].parsed_tags[&key];
        assert_eq!(reference_of(doc.tag(), "render model").as_deref(), Some("objects\\props\\crate"));
        assert!(!doc.journal.can_undo(), "nothing was recorded");
        assert!(app.model.status.text().contains("not applied"), "{}", app.model.status);
    }

    #[test]
    fn a_fix_is_discarded_if_the_missing_target_appears() {
        use crate::app::loose_fixture::{reference_of, set_reference};
        let (kit, mut app, key) = broken_reference_open("fix-deps-target-appeared");
        let stamp = app.model.kit_stamp();
        let (tag, made_from) = app.model.kits[0].parsed_tags[&key].share();
        let mut fixed = TagFile::clone(&tag);
        set_reference(&mut fixed, "render model", u32::from_be_bytes(*b"mode"), r"objects\moved\crate");
        kit.write_mcc(r"objects\props\crate", "render_model", |_| {});
        app.model.kits[0].entries_changed();

        app.handle_dependencies_fixed(stamp, &key, made_from, Ok((Arc::new(fixed), 1)));

        let doc = &app.model.kits[0].parsed_tags[&key];
        assert_eq!(reference_of(doc.tag(), "render model").as_deref(), Some(r"objects\props\crate"));
        assert!(!doc.journal.can_undo());
        assert!(app.model.status.text().contains("tag list changed"));
    }

    /// A broken reference whose only candidate is its own path in another
    /// letter case is not ambiguous: there is one candidate, and it says so.
    #[test]
    fn a_reference_found_only_in_another_letter_case_is_not_ambiguous() {
        use crate::app::loose_fixture::{definition, group_tag, set_reference};
        let mode = group_tag("halo3_mcc", "render_model");
        let mut tag = TagFile::new(definition("halo3_mcc", "model")).unwrap();
        set_reference(&mut tag, "render model", mode, "objects\\Props\\Crate");
        let root = crate::core::test_kits::unique_temp_dir("fix-deps-letter-case");
        let mut index = DependencyCandidateIndex::new();
        index.insert(
            (mode, dependency_leaf_key("objects\\props\\crate")),
            vec!["objects\\props\\crate".to_owned()],
        );
        let report = fix_tag_dependencies_in_tag(&mut tag, &root, &TagNameIndex::default(), &index);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(report.ambiguous, 0, "{:?}", report.lines);
        assert_eq!(report.unresolved, 1, "{:?}", report.lines);
        assert!(
            report.lines.iter().any(|line| line.contains("another letter case")),
            "{:?}",
            report.lines
        );
    }

    /// A tag reading again from disk is not fixed: marking the old document
    /// dirty would drop the fresh read, and Save would write the old paths
    /// back.
    #[test]
    fn fixing_dependencies_waits_while_the_tag_reloads() {
        use crate::app::loose_fixture::reference_of;
        let (_kit, mut app, key) = broken_reference_open("fix-deps-reloading");
        app.model.kits[0].loading_tags.insert(key.clone());

        app.fix_current_tag_dependencies();

        let doc = &app.model.kits[0].parsed_tags[&key];
        assert_eq!(reference_of(doc.tag(), "render model").as_deref(), Some("objects\\props\\crate"));
        assert!(!doc.dirty.is_set());
        assert!(app.model.status.text().contains("reloading"), "{}", app.model.status);
    }

    static CE_PAKS: std::sync::LazyLock<&'static str> =
        std::sync::LazyLock::new(|| crate::core::test_kits::leak(&crate::core::test_kits::ce_paks()));

    fn find_entry<'a>(
        loaded: &'a crate::core::source::LoadedSourceData,
        group: [u8; 4],
        path: &str,
    ) -> &'a TagEntry {
        let group_tag = u32::from_be_bytes(group);
        loaded
            .entries
            .iter()
            .chain(loaded.all_entries.iter())
            .find(|entry| {
                entry.group_tag == group_tag
                    && entry.display_path.to_ascii_lowercase().replace('\\', "/") == path
            })
            .unwrap_or_else(|| panic!("no {path} entry in the mounted containers"))
    }

    /// Container tags carry no `want` stream, so their dependencies have to come
    /// out of the parsed tag. This walks the real path end to end: a Campaign
    /// Evolved biped must report outbound references, and the reverse index they
    /// feed must resolve back to the referenced tag's own entry — i.e. the
    /// reference strings inside a container tag normalize to the same key as the
    /// entry display paths built from the pak directory. Skips without the paks.
    #[test]
    fn campaign_evolved_container_tags_report_their_dependencies() {
        let paks = PathBuf::from(*CE_PAKS);
        if !paks.exists() {
            eprintln!("skip: CE paks not found");
            return;
        }
        let definitions = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("definitions");
        let loaded =
            crate::core::source::load_iostore_container_set(paks, &TagNameIndex::default(), &definitions)
                .expect("mount CE container set");
        let names = TagNameIndex::load_game(&definitions, GameId::CampaignEvolved)
            .expect("load Campaign Evolved tag names");

        // The index build and every lookup read the complete set through
        // `full_entry_set`; a container mount keeps it in `entries`.
        assert!(loaded.all_entries.is_empty());
        assert_eq!(loaded.full_entry_set().len(), loaded.entries.len());
        assert!(
            loaded.full_entry_set().len() > 10_000,
            "expected the full CE tag set, got {}",
            loaded.full_entry_set().len()
        );

        let biped = find_entry(&loaded, *b"bipd", "objects/characters/elite/elite.biped").clone();
        let deps = read_entry_dependencies(&loaded.source, &biped).expect("read biped deps");
        assert!(
            !deps.is_empty(),
            "elite.biped reported no dependencies; the container parse path is not running"
        );

        // The model reference must land on the entry the browser shows.
        let model = find_entry(&loaded, *b"hlmt", "objects/characters/elite/elite.model").clone();
        let model_ref =
            dependency_entry_reference_path(&model, &names);
        let mut index = TagDependencies::default();
        index.set_tag_dependencies(biped.key.clone(), deps);
        assert!(
            index
                .dependents_for(model.group_tag, &model_ref)
                .iter()
                .any(|key| key == biped.key),
            "elite.model has no recorded referrer; container reference paths do not \
             normalize to entry display paths"
        );
    }

    /// The whole-corpus build, for when the cost of indexing containers is in
    /// question — it parses every tag. Ignored by default (minutes in a debug
    /// build); run with:
    ///   cargo test --release -- --ignored campaign_evolved_full_reference_index
    #[test]
    #[ignore = "parses all ~12k Campaign Evolved tags"]
    fn campaign_evolved_full_reference_index_resolves_referrers() {
        let paks = PathBuf::from(*CE_PAKS);
        if !paks.exists() {
            eprintln!("skip: CE paks not found");
            return;
        }
        let definitions = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("definitions");
        let loaded =
            crate::core::source::load_iostore_container_set(paks, &TagNameIndex::default(), &definitions)
                .expect("mount CE container set");
        let names = TagNameIndex::load_game(&definitions, GameId::CampaignEvolved)
            .expect("load Campaign Evolved tag names");

        let started = std::time::Instant::now();
        let mut index = TagDependencies::default();
        let mut failed = 0usize;
        for entry in loaded.full_entry_set() {
            match read_entry_dependencies(&loaded.source, entry) {
                Ok(deps) => index.set_tag_dependencies(entry.key.clone(), deps),
                Err(_) => failed += 1,
            }
        }
        eprintln!(
            "[perf] indexed {} tags in {:.1?} ({failed} unreadable)",
            loaded.full_entry_set().len(),
            started.elapsed()
        );
        assert_eq!(failed, 0, "some container tags could not be read");

        // A shared tag must come back with many referrers, and the elite biped
        // must be among the referrers of its own model.
        let model = find_entry(&loaded, *b"hlmt", "objects/characters/elite/elite.model").clone();
        let model_ref =
            dependency_entry_reference_path(&model, &names);
        let referrers = index.dependents_for(model.group_tag, &model_ref);
        assert!(
            !referrers.is_empty(),
            "elite.model has no referrers in the full index"
        );
        let unreferenced = loaded
            .full_entry_set()
            .iter()
            .filter(|entry| {
                index.dependents_for(entry.group_tag, &dependency_entry_reference_path(entry, &names)).is_empty()
            })
            .count();
        eprintln!(
            "[perf] {unreferenced} of {} tags are unreferenced",
            loaded.full_entry_set().len()
        );
        assert!(
            unreferenced < loaded.full_entry_set().len() / 2,
            "most tags came back unreferenced ({unreferenced}); reference paths are \
             probably not matching entry paths"
        );
    }
}
