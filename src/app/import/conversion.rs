//! The cross-game conversion worker: walk a folder of tags, convert each, report back.
//!
//! What a tag *becomes* in another game — group routing, struct pairing, field
//! matching, value translation, companion synthesis — lives in
//! `blam_tags::convert`. The dialog that drives this is the `import` module; this module
//! owns only the job itself and the shape of what it reports.

use super::*;
use std::collections::{BTreeSet, VecDeque};

use std::fmt::Write as _;
// Re-exported, not merely imported: the `app` module pulls this one in with
// `use conversion::*`, and the handlers, dialogs and document state all reach the
// conversion types through that one path. A private `use` would resolve here and
// nowhere else. Named rather than globbed, so the engine's whole convert module
// does not land in every `use super::*` of the app.
pub(in crate::app) use blam_tags::convert::{
    CONVERSION_PROFILES,
    ConversionOptions,
    ConversionIssueKind,
    GameTagIndex,
    LossPolicy,
    NativeTemplateIndex,
    TagConversionDraft,
    TagConversionReport,
    TemplateSource,
    analyze as analyze_tag_conversion,
    apply_editing_kit_mcc_header,
    conversion_pair_supported,
    conversion_routes,
    converted_group,
    normalize_conversion_path,
    prepare_conversion_outputs,
};
// Only tests reach these.
#[cfg(test)]
pub(in crate::app) use blam_tags::convert::{
    CAMPAIGN_EVOLVED_PARENT,
    collect_reference_values,
    is_enum_type,
    is_flags_type,
    is_real_scalar,
    real_field_value,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum FolderConversionFileStatus {
    NativeLayout,
    GeneratedLayout,
    /// Already in the kit, and the run was told to leave it alone.
    Kept,
    Failed,
}

pub(in crate::app) struct FolderConversionFileResult {
    pub(in crate::app) source: String,
    pub(in crate::app) output: Option<PathBuf>,
    pub(in crate::app) status: FolderConversionFileStatus,
    pub(in crate::app) overwritten: bool,
    pub(in crate::app) detail: String,
    /// What a written tag left behind that the target game has no place
    /// for, audited or not: fields and array elements, by path without
    /// element numbers, each once.
    pub(in crate::app) left_behind: Vec<LostField>,
    /// Every game a written tag passed through, source first and target
    /// last, when the direct pair couldn't carry it. Empty otherwise.
    pub(in crate::app) route: Vec<String>,
}

/// A field a converted tag left behind, and the converter's reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct LostField {
    /// Its path without element numbers: "variants/voice".
    pub(in crate::app) path: String,
    /// Why, as the converter put it; several reasons for one field (a
    /// flags field's bits) are joined.
    pub(in crate::app) why: String,
}

/// A tag the run declined to write because it would lose audited data.
///
/// Held rather than failed: it converts, and somebody who has been shown what
/// goes missing may well still want it. Carries the loss so the question can be
/// asked with the answer in front of them.
pub(in crate::app) struct FolderConversionHeldBack {
    pub(in crate::app) source: String,
    pub(in crate::app) losses: Vec<String>,
}

pub(in crate::app) struct FolderConversionReport {
    /// The folder the tags were read from. Kept in the report because a reader
    /// asking "where did these come from?" cannot get it from anywhere else —
    /// each row's `source` is relative to the source's own root, not to this.
    pub(in crate::app) source_root: PathBuf,
    pub(in crate::app) source_game: GameId,
    pub(in crate::app) target_game: GameId,
    pub(in crate::app) destination_root: PathBuf,
    pub(in crate::app) files: Vec<FolderConversionFileResult>,
    pub(in crate::app) ignored_files: Vec<String>,
    /// Tags that convert but were not written, pending a decision about the
    /// data they lose. Empty once the user has accepted.
    pub(in crate::app) held_back: Vec<FolderConversionHeldBack>,
    /// Tags the converted set reaches that this run did not convert.
    ///
    /// The question the dialog asks afterwards. Empty means the folder stands
    /// on its own, which is the only case where a folder import is finished
    /// when the run is.
    pub(in crate::app) outside_references: Vec<OutsideReference>,
    /// References that name a tag the source does not hold, deduped.
    ///
    /// Reported rather than skipped, because it is the one kind of dangling
    /// reference the import did not cause: the tag was already missing where
    /// these came from. Saying nothing would leave the user hunting a hole in
    /// the destination for a hole that was in the source.
    pub(in crate::app) unresolved_references: BTreeSet<String>,
    /// Levels whose baked lighting did not come across, by folder.
    ///
    /// Its own list because of what it costs. A level's
    /// `scenario_lightmap_bsp_data` is what the engine loads its lighting from,
    /// and a bsp whose lightmap will not load is one the environment reports as
    /// having *failed to load completely* -- Sapien refuses the whole scenario
    /// over it, with an error that names the bsp and says nothing about lighting.
    /// Most of a 2011 build's lightmaps were never in it, so this is the
    /// difference between a level that runs and one that cannot, and it needs
    /// saying in those words rather than as one failed tag among hundreds.
    pub(in crate::app) levels_without_lighting: BTreeSet<String>,
    /// Whether the user stopped the run. A cancelled report is still a real
    /// report — everything it lists was written — but it is not a complete
    /// one, and saying so is the difference between a short run and a silently
    /// truncated one.
    pub(in crate::app) cancelled: bool,
}

impl FolderConversionReport {
    pub(in crate::app) fn native_count(&self) -> usize {
        self.files
            .iter()
            .filter(|file| file.status == FolderConversionFileStatus::NativeLayout)
            .count()
    }

    pub(in crate::app) fn generated_count(&self) -> usize {
        self.files
            .iter()
            .filter(|file| file.status == FolderConversionFileStatus::GeneratedLayout)
            .count()
    }

    pub(in crate::app) fn failed_count(&self) -> usize {
        self.files
            .iter()
            .filter(|file| file.status == FolderConversionFileStatus::Failed)
            .count()
    }

    pub(in crate::app) fn converted_count(&self) -> usize {
        self.native_count() + self.generated_count()
    }
}

/// Which tags a run starts from, and where they land.
///
/// The two sources answer "what is in this folder?" and "where does it go?"
/// differently enough that one set of fields could only serve both by leaving
/// half of them meaningless for whichever source is not in play.
pub(in crate::app) enum FolderConversionScope {
    /// Everything on disk under `source_rel_path`, which is relative to the
    /// loose kit's own root. The destination is chosen by the user, so the
    /// converted tree mirrors the source's shape under a folder they named.
    LooseSubtree {
        source_rel_path: PathBuf,
        /// The leaf folder the converted tags land in, under
        /// `destination_parent`. Named for the destination rather than the
        /// source because that is what it decides: it is free to differ from
        /// the source folder's own name.
        destination_label: String,
        destination_parent: PathBuf,
    },
    /// The cache tags whose name starts with `prefix`.
    ///
    /// By default these land at their **own** path under the target's tags
    /// root, and that is the whole reason references survive:
    /// `convert_reference` carries a reference's path string across untouched,
    /// so a tag written where the source said it lived is a tag every other tag
    /// already points at correctly. A folder the user picks
    /// ([`CacheDestination::Folder`]) is allowed, at that cost.
    CacheSubtree {
        /// `""` for the whole cache.
        prefix: String,
        /// Every tag in the cache, not just the ones being converted. The rest
        /// is the index a reference resolves through, so working out what the
        /// run left behind does not mean going back to the kit from a worker
        /// thread. Shared with the kit, not copied.
        entries: Arc<Vec<TagEntry>>,
        /// Which of `entries` this run converts.
        seed: CacheSeed,
        /// Where the tags land.
        destination: CacheDestination,
    },
}

/// Where an imported cache tag is written.
///
/// The default is not a convenience. Every reference in every other tag names
/// the path the build gave a tag, and nothing here rewrites those, so a tag
/// written where the cache said it lived is a tag the rest of the import
/// already points at correctly. Anywhere else is a choice the dialog spells
/// out the cost of before it is made.
pub(in crate::app) enum CacheDestination {
    /// The tag's own path under the target's tags root.
    OwnPath,
    /// A folder the user picked, relative to the target's tags root.
    ///
    /// `strip` is the leading part of a tag's name that is dropped before the
    /// rest is joined under `root`, which is what lets a folder keep its shape:
    /// importing `levels\multi\70_boneyard` into `scratch` puts
    /// `levels\multi\70_boneyard\sky\sky` at `scratch\sky\sky`. Stripping the
    /// whole parent folder, as a single-tag import does, leaves just the leaf.
    Folder { root: PathBuf, strip: String },
}

impl CacheDestination {
    /// Where a tag with this cache name lands, relative to the tags root.
    pub(in crate::app) fn place(&self, name: &str) -> PathBuf {
        let Self::Folder { root, strip } = self else {
            return tag_path::to_relative(name);
        };
        let strip = strip.trim_end_matches(tag_path::SEPARATOR);
        // The remainder after the folder that was asked for, or the bare leaf
        // when the name does not sit under it -- a tag that arrived by another
        // route still has to land somewhere, and somewhere inside the folder
        // the user named is the only answer that keeps the run inside its own
        // destination.
        // Segment-wise and in any letter case: the folder comes as the
        // browser spells it, the name as the cache stores it, and a mismatch
        // flattened every tag to its leaf, where same-named leaves collided.
        let rest = tag_path::strip_folder_ignore_case(name, strip)
            .map(|rest| rest.trim_start_matches(tag_path::SEPARATOR))
            .filter(|rest| !rest.is_empty() && !strip.is_empty())
            .unwrap_or_else(|| tag_path::name(name));
        root.join(tag_path::to_relative(rest))
    }
}

/// Which cache tags a run converts.
///
/// A run never follows a reference on its own. It converts what it was given,
/// then reports what that turned out to need, and the user decides whether a
/// second run brings those too. Following silently was the old behaviour and it
/// meant asking for one folder and getting several thousand tags.
pub(in crate::app) enum CacheSeed {
    /// Everything under the scope's `prefix`.
    Folder,
    /// Exactly these [`TagEntry::key`]s — the second run, after the user has
    /// seen what the folder reached for and picked which of it to bring.
    Keys(HashSet<String>),
}

/// A tag a run needed but did not convert.
///
/// Not an error, and not necessarily something to fix: a folder that references
/// a shader two directories away is a normal folder. It is a question, and the
/// dialog asks it.
pub(in crate::app) struct OutsideReference {
    pub(in crate::app) key: String,
    pub(in crate::app) display_path: String,
}

pub(in crate::app) struct FolderConversionJob {
    pub(in crate::app) source: TagSource,
    pub(in crate::app) names: TagNameIndex,
    pub(in crate::app) scope: FolderConversionScope,
    pub(in crate::app) source_game: GameId,
    pub(in crate::app) target_game: GameId,
    pub(in crate::app) target_tags_root: PathBuf,
    /// The kit whose tags converted ones start from, when the run writes
    /// somewhere else: Port Tags converts into a staging folder first, but
    /// the tags should still take the destination kit's layouts. `None` is
    /// `target_tags_root`.
    pub(in crate::app) templates_root: Option<PathBuf>,
    /// Every configured editing kit, so a tag the direct pair refuses can be
    /// routed through the engines in between. Only consulted when that happens:
    /// indexing a kit walks its whole tag tree.
    pub(in crate::app) kit_roots: HashMap<String, PathBuf>,
    /// Write tags that lose audited data instead of holding them back. Set only
    /// for the second pass, after the user has seen what goes missing.
    pub(in crate::app) accept_loss: bool,
    /// Restrict the run to these source tags, by [`TagEntry::key`]. `None`
    /// converts the whole folder; the second pass names exactly the tags that
    /// were held back, so accepting the loss does not mean redoing everything.
    pub(in crate::app) only: Option<HashSet<String>>,
    /// What to do about a tag the destination already has.
    pub(in crate::app) replace: ReplacePolicy,
    /// Set from the UI thread by the Cancel button. Checked between tags, which
    /// is as fine-grained as this can be: a single `scenario_structure_bsp` is
    /// minutes of work with no safe point inside it.
    pub(in crate::app) cancel: Arc<AtomicBool>,
}

/// What a run does when the destination already holds the tag it is about to
/// write.
///
/// Overwriting used to be the only behaviour, which is right for a kit being
/// filled from a build and wrong for one that has been worked in: a kit's own
/// `70_boneyard` is thousands of hours of somebody's edits, and an import that
/// eats it without asking is not recoverable from inside Baboon.
pub(in crate::app) enum ReplacePolicy {
    /// Overwrite whatever is there.
    Always,
    /// Leave every existing tag alone. The run reports each one it kept, so the
    /// answer to "why is this one still the old one?" is in the same place as
    /// everything else.
    Never,
    /// Overwrite only these, by [`TagEntry::key`].
    ///
    /// Named by the tag it came from rather than the file it lands as, because
    /// the two are worked out at different times: the dialog lists conflicts
    /// before anything is converted, and a converted tag's extension is only
    /// known afterwards. Keying by source means the two sides cannot disagree.
    Chosen(HashSet<String>),
}

impl ReplacePolicy {
    /// Whether a run may write over a tag the destination already has.
    fn allows(&self, entry_key: &str) -> bool {
        match self {
            Self::Always => true,
            Self::Never => false,
            Self::Chosen(chosen) => chosen.contains(entry_key),
        }
    }
}

/// What happened to one file in a folder run.
///
/// A third state was needed: a tag held back over data loss has not failed — it
/// converts — and counting it as a failure would tell the user something untrue
/// about a tag they are about to be offered.
enum FileOutcome {
    Written(FolderConversionFileResult),
    HeldBack(Vec<String>),
    /// The destination already had this tag and the run was told not to
    /// replace it. Converted, then thrown away -- the cost of knowing what a
    /// tag would have become is the conversion itself, and the alternative is
    /// deciding before the extension is known.
    Kept(PathBuf),
}

/// Whether reaching `done` of `total` moves the bar on by a whole percent (or
/// finishes it). The scan steps once per file, and a kit has tens of thousands
/// of them, so reporting every step floods the window for nothing it can draw.
fn starts_a_new_percent(done: usize, total: usize) -> bool {
    done >= total || done == 0 || done * 100 / total != (done - 1) * 100 / total
}

/// How far a conversion run has got: tags looked at out of how many, and how
/// many of those converted and failed.
#[derive(Clone, Copy)]
struct ConversionCounts {
    processed: usize,
    total: usize,
    converted: usize,
    failed: usize,
}

fn send_folder_conversion_progress(
    tx: &Sender<WorkerMessage>,
    job: &FolderConversionJob,
    phase: &str,
    current: &str,
    counts: ConversionCounts,
) {
    let ConversionCounts { processed, total, converted, failed } = counts;
    // A run the window has let go of (closed, or replaced by a newer one) has
    // its cancel flag set. The message names no run, so letting it through
    // would draw the old run's progress over the current one's until the old
    // run next checks the flag, which can be minutes into one tag.
    if job.cancel.load(Ordering::Relaxed) {
        return;
    }
    let scope = &job.scope;
    let progress = FolderConversionProgress {
        run: run_id(&job.cancel),
        phase: phase.to_owned(),
        current: current.to_owned(),
        processed,
        total,
        converted,
        failed,
    };
    // Addressed by scope rather than by whichever dialog happens to be up: the
    // two imports have separate windows, and nothing stops both running.
    let _ = tx.send(match scope {
        FolderConversionScope::LooseSubtree { .. } => {
            WorkerMessage::FolderConversionProgress(progress)
        }
        FolderConversionScope::CacheSubtree { .. } => WorkerMessage::CacheImportProgress(progress),
    });
}

/// A conversion run's identity: its cancel flag, which the window that
/// started it holds for as long as the run is its current one.
pub(in crate::app) fn run_id(cancel: &Arc<AtomicBool>) -> usize {
    Arc::as_ptr(cancel) as usize
}

/// What a run's scan found: the tags it starts from.
struct ConversionScan {
    /// The seed entries, sorted by key.
    entries: Vec<TagEntry>,
    /// The files that were not tags.
    ignored_files: Vec<String>,
    /// A row for each file that could not be identified.
    failures: Vec<FolderConversionFileResult>,
}

/// The class a source class lands in (its group tag and name), or why it has
/// none in the target.
type Landing = Result<(u32, String), String>;

/// Read the tags a run starts from.
///
/// Returns the seed entries, the files that were not tags, and a row for each
/// one that could not be identified — those are reported rather than fatal,
/// because one unreadable file in a kit should not cost the other 96,000.
fn scan_folder_conversion_source(
    job: &FolderConversionJob,
    tx: &Sender<WorkerMessage>,
) -> Result<ConversionScan, String> {
    let mut entries = Vec::new();
    let mut ignored_files = Vec::new();
    let mut scan_failures = Vec::new();
    match &job.scope {
        FolderConversionScope::LooseSubtree {
            source_rel_path, ..
        } => {
            let Some(root) = job.source.loose_root() else {
                return Err("Folder conversion requires a loose-folder source".to_owned());
            };
            let source_folder = normalize_conversion_path(&root.join(source_rel_path));
            let mut disk_paths = Vec::new();
            for item in walkdir::WalkDir::new(&source_folder).follow_links(false) {
                let item = item.map_err(|error| {
                    format!("Could not scan {}: {error}", source_folder.display())
                })?;
                if item.file_type().is_file() {
                    disk_paths.push(item.into_path());
                }
            }
            disk_paths.sort();
            let total_files = disk_paths.len();
            for (index, path) in disk_paths.iter().enumerate() {
                let display = tag_path::relative_tag_path(path.strip_prefix(root).unwrap_or(path));
                match loose_file_entry(root, path, &job.names) {
                    Ok(Some(entry)) => entries.push(entry),
                    Ok(None) => ignored_files.push(display.clone()),
                    Err(error) => scan_failures.push(FolderConversionFileResult {
                        source: display.clone(),
                        output: None,
                        status: FolderConversionFileStatus::Failed,
                        overwritten: false,
                        detail: format!("Could not identify tag: {error:#}"),
                        left_behind: Vec::new(),
                        route: Vec::new(),
                    }),
                }
                if !starts_a_new_percent(index + 1, total_files) {
                    continue;
                }
                send_folder_conversion_progress(
                    tx,
                    job,
                    "Scanning source folder",
                    &display,
                    ConversionCounts { processed: index + 1, total: total_files, converted: 0, failed: scan_failures.len() },
                );
            }
        }
        FolderConversionScope::CacheSubtree {
            prefix,
            entries: all,
            destination: _,
            seed,
        } => {
            if !matches!(job.source, TagSource::MonolithicCache { .. }) {
                return Err("Cache conversion requires a monolithic-cache source".to_owned());
            }
            // Nothing to probe or reject: a cache holds tags and only tags, so
            // there is no `ignored_files` to fill and nothing to fail on.
            entries.extend(
                all.iter()
                    .filter(|entry| match seed {
                        CacheSeed::Folder => cache_entry_is_under(entry, prefix),
                        CacheSeed::Keys(keys) => keys.contains(&entry.key),
                    })
                    .cloned(),
            );
            send_folder_conversion_progress(
                tx,
                job,
                "Scanning source folder",
                prefix,
                ConversionCounts { processed: entries.len(), total: entries.len(), converted: 0, failed: 0 },
            );
        }
    }
    entries.sort_by(|left, right| left.key.cmp(&right.key));
    Ok(ConversionScan { entries, ignored_files, failures: scan_failures })
}

/// Whether a cache entry sits at or beneath `prefix`.
///
/// Compared segment-wise rather than as a plain string prefix, so picking
/// `objects\weapons\rifle` does not also drag in `objects\weapons\rifleman`.
/// An empty prefix is the whole cache.
pub(in crate::app) fn cache_entry_is_under(entry: &TagEntry, prefix: &str) -> bool {
    let TagEntryLocation::Monolithic { name, .. } = &entry.location else {
        return false;
    };
    if prefix.is_empty() {
        return true;
    }
    // Compared in place: this runs over every entry of a cache, and lowering
    // both strings and building the prefix allocated three times per entry.
    tag_path::strip_folder_ignore_case(name, prefix).is_some()
}

pub(in crate::app) fn run_folder_conversion_job(
    job: &FolderConversionJob,
    tx: &Sender<WorkerMessage>,
) -> Result<FolderConversionReport, String> {
    let target_tags_root = normalize_conversion_path(&job.target_tags_root);
    // Where the run reads from and writes to, said once. The cache case has no
    // choice about either: it reads a name prefix, and it writes at the tags
    // root, because landing a tag anywhere else is what breaks its references.
    let (source_root, destination_root) = match &job.scope {
        FolderConversionScope::LooseSubtree {
            source_rel_path,
            destination_label,
            destination_parent,
        } => {
            let Some(root) = job.source.loose_root() else {
                return Err("Folder conversion requires a loose-folder source".to_owned());
            };
            (
                normalize_conversion_path(&root.join(source_rel_path)),
                normalize_conversion_path(&destination_parent.join(destination_label)),
            )
        }
        FolderConversionScope::CacheSubtree { prefix, .. } => {
            (PathBuf::from(prefix), target_tags_root.clone())
        }
    };
    if !destination_root.starts_with(&target_tags_root) {
        return Err("Folder conversion destination escapes the target tags folder".to_owned());
    }

    let ConversionScan { entries, ignored_files, failures: scan_failures } = scan_folder_conversion_source(job, tx)?;

    let definitions_root = locate_definitions_root();
    let source_groups = GameTagIndex::load(&definitions_root, job.source_game.as_str())?;
    // What each source class becomes in the target, asked once per class rather
    // than once per tag: the answer depends only on the group, and getting it can
    // mean walking a route. The engine answers, because a folder run naming its
    // own output by canonical name disagrees with the converter exactly where a
    // class was renamed — which is every contrail_system into Halo 4, and every
    // shader into a game that still declares `shader` and ships none.
    //
    // Filled as classes turn up rather than up front, because following
    // references brings in classes the selected folder never held.
    let mut landing_groups: HashMap<u32, Landing> = HashMap::new();
    send_folder_conversion_progress(
        tx,
        job,
        "Indexing native target layouts",
        "",
        ConversionCounts { processed: 0, total: entries.len(), converted: 0, failed: scan_failures.len() },
    );
    // The cache is threaded through the whole run: one index per engine the
    // tags pass through, built once. Seeded with the destination, which every
    // tag needs; anything else is built only if a tag turns out to need routing.
    let templates_root = job
        .templates_root
        .as_deref()
        .map(normalize_conversion_path)
        .unwrap_or_else(|| target_tags_root.clone());
    let mut templates = NativeTemplateCache::default();
    templates.ensure(job.target_game.as_str(), &templates_root, &definitions_root);
    let mut kit_roots = job.kit_roots.clone();
    kit_roots.insert(job.target_game.as_str().to_owned(), templates_root);

    // A loose run can collide (two tags in one folder whose classes land on
    // the same extension), and so can a cache run into a picked folder: a tag
    // that does not sit under the stripped folder lands as its bare leaf. A
    // cache tag at its own path is its own name plus its class's extension,
    // which no other tag in the cache shares.
    let mut destination_counts = HashMap::<String, usize>::new();
    if matches!(
        job.scope,
        FolderConversionScope::LooseSubtree { .. }
            | FolderConversionScope::CacheSubtree { destination: CacheDestination::Folder { .. }, .. }
    ) {
        for entry in &entries {
            let landed = landing_group_for(
                entry,
                &source_groups,
                job,
                &definitions_root,
                &mut landing_groups,
            );
            let Ok(path) = target_destination_for_entry(
                entry,
                &job.scope,
                &source_root,
                &destination_root,
                landed,
            ) else {
                continue;
            };
            let key = normalize_conversion_path(&path)
                .to_string_lossy()
                .to_ascii_lowercase();
            *destination_counts.entry(key).or_default() += 1;
        }
    }

    // The index a reference resolves through. Built for a cache run whatever
    // it converts, because working out what the run left behind needs it.
    // Borrows the job's shared entry list rather than copying every entry.
    let by_key: HashMap<String, &TagEntry> = match &job.scope {
        FolderConversionScope::CacheSubtree { entries: all, .. } => all
            .iter()
            .filter_map(|entry| match &entry.location {
                TagEntryLocation::Monolithic { name, group_tag } => {
                    Some((folded_cache_key(*group_tag, name), entry))
                }
                _ => None,
            })
            .collect(),
        _ => HashMap::new(),
    };
    let mut queue: VecDeque<TagEntry> = entries
        .into_iter()
        .filter(|entry| {
            job.only
                .as_ref()
                .is_none_or(|only| only.contains(&entry.key))
        })
        .collect();
    let converting: HashSet<String> = queue.iter().map(|entry| entry.key.clone()).collect();
    // What the converted tags turned out to need, gathered as they are read
    // so nothing is parsed twice for it.
    let wants_outside_report = matches!(job.scope, FolderConversionScope::CacheSubtree { .. });
    let mut reached: Vec<TagDependency> = Vec::new();
    let selected = queue.len();

    let mut report = FolderConversionReport {
        source_root,
        source_game: job.source_game,
        target_game: job.target_game,
        destination_root: destination_root.clone(),
        files: scan_failures,
        ignored_files,
        held_back: Vec::new(),
        outside_references: Vec::new(),
        unresolved_references: BTreeSet::new(),
        levels_without_lighting: BTreeSet::new(),
        cancelled: false,
    };
    // Collected on the side because a held-back tag is neither a success nor a
    // failure: it converted, and it is waiting on an answer.
    let mut held_back: Vec<FolderConversionHeldBack> = Vec::new();
    let mut converted = 0;
    let mut failed = report.files.len();
    let mut processed = 0;
    let mut claimed_outputs = HashSet::<String>::new();
    let run = RunCtx {
        job,
        definitions_root: &definitions_root,
        target_tags_root: &target_tags_root,
        kit_roots: &kit_roots,
        destination_counts: &destination_counts,
        wants_outside_report,
    };
    while let Some(entry) = queue.pop_front() {
        if job.cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        let source_label = entry.display_path.clone();
        // Filled by the closure below whether the tag converted or not: a tag
        // that failed, and a tag held back pending an answer, both still name
        // the tags they need, and the held-back one may yet be accepted.
        let mut discovered: Vec<TagDependency> = Vec::new();
        let landed = landing_group_for(
            &entry,
            &source_groups,
            job,
            &definitions_root,
            &mut landing_groups,
        );
        let destination = target_destination_for_entry(
            &entry,
            &job.scope,
            &report.source_root,
            &destination_root,
            landed,
        );
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            convert_one(
                &run,
                &mut templates,
                &mut claimed_outputs,
                &entry,
                destination,
                &mut discovered,
            )
        }))
        .unwrap_or_else(|payload| {
            let detail = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| {
                    payload
                        .downcast_ref::<&str>()
                        .map(|text| (*text).to_owned())
                })
                .unwrap_or_else(|| "unknown panic payload".to_owned());
            Err(format!("Conversion panicked: {detail}"))
        });

        // Banked, not acted on. What this tag needs is part of the answer the
        // run reports at the end, and a tag that refused to convert still
        // names what it would have needed.
        reached.append(&mut discovered);
        processed += 1;
        let total = processed + queue.len();

        let file_result = match result {
            Ok(FileOutcome::Written(result)) => {
                converted += 1;
                result
            }
            // Neither converted nor failed: the kit already had it and said so.
            // Listed rather than counted, because a run that kept two thousand
            // tags and converted three should not read as five converted.
            Ok(FileOutcome::Kept(existing)) => FolderConversionFileResult {
                source: source_label.clone(),
                output: Some(existing),
                status: FolderConversionFileStatus::Kept,
                overwritten: false,
                detail: "Already in the kit, and left as it was".to_owned(),
                left_behind: Vec::new(),
                route: Vec::new(),
            },
            // Neither converted nor failed: it is waiting on an answer, so it
            // stays out of both counts and out of the file list.
            Ok(FileOutcome::HeldBack(losses)) => {
                held_back.push(FolderConversionHeldBack {
                    source: source_label.clone(),
                    losses,
                });
                send_folder_conversion_progress(
                    tx,
                    job,
                    "Converting tags",
                    &source_label,
                    ConversionCounts { processed, total, converted, failed },
                );
                continue;
            }
            Err(error) => {
                failed += 1;
                if entry.group_tag == u32::from_be_bytes(*b"Lbsp")
                    && let TagEntryLocation::Monolithic { name, .. } = &entry.location
                {
                    let folder = tag_path::parent(name).unwrap_or(name).to_owned();
                    report.levels_without_lighting.insert(folder);
                }
                FolderConversionFileResult {
                    source: source_label.clone(),
                    output: None,
                    status: FolderConversionFileStatus::Failed,
                    overwritten: false,
                    detail: error,
                    left_behind: Vec::new(),
                    route: Vec::new(),
                }
            }
        };
        let status_label = match file_result.status {
            FolderConversionFileStatus::NativeLayout => "native",
            FolderConversionFileStatus::GeneratedLayout => "generated",
            FolderConversionFileStatus::Kept => "kept",
            FolderConversionFileStatus::Failed => "failed",
        };
        let _ = tx.send(WorkerMessage::TerminalLine(format!(
            "[folder conversion/{status_label}] {}: {}",
            file_result.source, file_result.detail
        )));
        report.files.push(file_result);
        send_folder_conversion_progress(
            tx,
            job,
            "Converting tags",
            &source_label,
            ConversionCounts { processed, total, converted, failed },
        );
    }
    if wants_outside_report && !report.cancelled {
        let (outside, unresolved, cancelled) = discover_outside_references(
            job,
            OutsideWalk {
                by_key: &by_key,
                converted: &converting,
                destination_root: &destination_root,
                source_groups: &source_groups,
                definitions_root: &definitions_root,
            },
            std::mem::take(&mut reached),
            &mut landing_groups,
            tx,
        );
        report.outside_references = outside;
        report.unresolved_references = unresolved;
        // A Cancel during the walk leaves the list partial, and the report
        // has to say so rather than offer it as everything the folder needs.
        report.cancelled |= cancelled;
    }
    report
        .files
        .sort_by(|left, right| left.source.cmp(&right.source));
    held_back.sort_by(|left, right| left.source.cmp(&right.source));
    report.held_back = held_back;
    let _ = tx.send(WorkerMessage::TerminalLine(format!(
        "Folder conversion {}: {} converted, {} failed, {} held back, {} ignored, {} tag(s) \
         reached outside the {selected} selected, {} reference(s) missing from the source",
        if report.cancelled {
            "cancelled"
        } else {
            "complete"
        },
        report.converted_count(),
        report.failed_count(),
        report.held_back.len(),
        report.ignored_files.len(),
        report.outside_references.len(),
        report.unresolved_references.len(),
    )));
    Ok(report)
}

/// What every tag of one folder conversion run reads, for [`convert_one`].
struct RunCtx<'a> {
    job: &'a FolderConversionJob,
    definitions_root: &'a Path,
    target_tags_root: &'a Path,
    /// The job's kits, with the destination's templates root as the target
    /// game's.
    kit_roots: &'a HashMap<String, PathBuf>,
    /// How many tags of the run land on each destination (lower-cased): more
    /// than one is a collision.
    destination_counts: &'a HashMap<String, usize>,
    /// Whether a tag's references are gathered for the outside-references
    /// report (a cache run).
    wants_outside_report: bool,
}

/// Convert one tag of a folder run to `destination` and write it, with its
/// companions. The tags it references are added to `discovered` whether or
/// not it converts; every file it lands as is claimed in `claimed_outputs`.
fn convert_one(
    run: &RunCtx<'_>,
    templates: &mut NativeTemplateCache,
    claimed_outputs: &mut HashSet<String>,
    entry: &TagEntry,
    destination: Result<PathBuf, String>,
    discovered: &mut Vec<TagDependency>,
) -> Result<FileOutcome, String> {
    let mut output = destination?;
    let key = normalize_conversion_path(&output)
        .to_string_lossy()
        .to_ascii_lowercase();
    if run.destination_counts.get(&key).copied().unwrap_or(0) > 1 {
        return Err(format!(
            "Multiple source tags map to the same destination: {}",
            output.display()
        ));
    }
    let source_tag = read_entry(&run.job.source, entry)
        .map_err(|error| format!("Could not read source tag: {error:#}"))?;
    if run.wants_outside_report {
        discovered.extend(crate::core::source::TagDependencies::of_tag(source_tag.root()));
    }
    let mut draft = match convert_tag_outcome(
        &source_tag,
        run.job.source_game,
        run.job.target_game,
        run.definitions_root,
        run.kit_roots,
        templates,
    ) {
        ConversionOutcome::Clean(draft) => *draft,
        // Converts, but gives up audited data. Nothing is written until
        // somebody has seen what goes and said to go ahead.
        ConversionOutcome::Lossy { draft, .. } if !run.job.accept_loss => {
            return Ok(FileOutcome::HeldBack(
                draft.report.fail_closed_losses.clone(),
            ));
        }
        ConversionOutcome::Lossy { draft, .. } => *draft,
        ConversionOutcome::Failed(error) => return Err(error),
    };
    // The planned name was a prediction; this is what the tag turned out
    // to be. The two agree unless the direct pair was refused and the
    // route renamed the class further than the direct pair would have, and
    // a file whose extension disagrees with its own group header is one
    // the destination's tools will not open.
    output.set_extension(&draft.target_extension);
    let dependency_schema =
        crate::core::bundled::dependency_schema_path(run.definitions_root, run.job.target_game.as_str());
    // Every tag of the pair is encoded here, once, and checked to read back;
    // the writes below put down exactly these bytes. Nothing changes the
    // draft's tags between here and those writes.
    let prepared = prepare_conversion_outputs(
        &mut draft,
        &output,
        run.target_tags_root,
        &dependency_schema,
    )?;
    let companion_outputs = prepared
        .companions
        .iter()
        .map(|(path, _)| path.clone())
        .collect::<Vec<_>>();
    let all_outputs = std::iter::once(&output)
        .chain(companion_outputs.iter())
        .collect::<Vec<_>>();
    let mut local_outputs = HashSet::new();
    for path in &all_outputs {
        let key = normalize_conversion_path(path)
            .to_string_lossy()
            .to_ascii_lowercase();
        if !local_outputs.insert(key.clone()) || claimed_outputs.contains(&key) {
            return Err(format!(
                "Multiple generated tags map to the same destination: {}",
                path.display()
            ));
        }
    }
    claimed_outputs.extend(local_outputs);
    // Asked before anything is written, and about every file the tag
    // would land as: a companion left behind while its tag is replaced
    // is a pair that no longer agrees.
    if !run.job.replace.allows(&entry.key)
        && let Some(existing) = all_outputs.iter().find(|path| path.exists())
    {
        return Ok(FileOutcome::Kept((*existing).clone()));
    }
    let overwritten = all_outputs.iter().any(|path| path.exists());
    let native_layout_template = draft.native_layout_template.clone();
    let route = draft.route.clone();
    let left_behind = left_behind(&draft.report);
    let conversion_details = draft
        .report
        .issues
        .iter()
        .map(|issue| {
            let kind = match issue.kind {
                ConversionIssueKind::Unsupported => "unsupported",
                ConversionIssueKind::Truncated => "truncated",
                ConversionIssueKind::DroppedReference => "dropped reference",
                ConversionIssueKind::Warning => "warning",
            };
            format!("{kind}: {} — {}", issue.path, issue.message)
        })
        .collect::<Vec<_>>();
    for path in &all_outputs {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                format!("Could not create {}: {error}", parent.display())
            })?;
        }
    }
    // Every tag was serialised by `prepare_conversion_outputs` before any
    // file is written, so the usual failure -- a tag that will not
    // serialise -- leaves nothing behind. If a companion or the main tag
    // still fails to land, the companions written are put back as they
    // were: on its own each is half of a pair, and one that replaced the
    // kit's own would leave that pair disagreeing.
    let mut companions = CompanionWrites::default();
    for (companion, (path, bytes)) in draft.companion_tags.iter().zip(&prepared.companions) {
        let written = companions.write(path, || {
            crate::core::fs_atomic::save_tag_from_bytes(&companion.tag, path, bytes)
                .map_err(|error| format!("Could not save {}: {error}", path.display()))
        });
        if let Err(error) = written {
            companions.roll_back();
            return Err(error);
        }
    }
    if let Err(error) = crate::core::fs_atomic::save_tag_from_bytes(&draft.tag, &output, &prepared.main_bytes) {
        companions.roll_back();
        return Err(format!("Could not save {}: {error}", output.display()));
    }
    let status = if native_layout_template.is_some() {
        FolderConversionFileStatus::NativeLayout
    } else {
        FolderConversionFileStatus::GeneratedLayout
    };
    let mut detail = if let Some(template) = native_layout_template {
        format!("Started from kit tag: {}", template.display())
    } else {
        "Built from the target profile's own definitions".to_owned()
    };
    if !route.is_empty() {
        // Named per file, not once per run: a folder can hold a mix, and
        // "some of these took a detour" is not an answer.
        let _ = write!(detail, " | routed via {}", route.join(" -> "));
    }
    if !conversion_details.is_empty() {
        detail.push_str(" | ");
        detail.push_str(&conversion_details.join("; "));
    }
    if !companion_outputs.is_empty() {
        detail.push_str(" | generated companions: ");
        detail.push_str(
            &companion_outputs
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    Ok(FileOutcome::Written(FolderConversionFileResult {
        source: entry.display_path.clone(),
        output: Some(output),
        status,
        overwritten,
        detail,
        left_behind,
        route,
    }))
}

/// What the walk for tags outside a converted folder reads: the source's
/// tags by key, the ones already being converted, where converted tags land,
/// the source game's groups and the definitions to read them with.
#[derive(Clone, Copy)]
struct OutsideWalk<'a> {
    by_key: &'a HashMap<String, &'a TagEntry>,
    converted: &'a HashSet<String>,
    destination_root: &'a Path,
    source_groups: &'a GameTagIndex,
    definitions_root: &'a Path,
}

/// Everything the converted tags reach that this run did not convert.
///
/// Walked transitively, so the answer is the whole of what is missing rather
/// than one layer of it. That matters for the question it feeds: bringing the
/// tags a folder names directly, and no further, leaves those new arrivals
/// dangling in turn, and the user would be asked again and again.
///
/// A tag already sitting at its destination is not missing, so a second run
/// after the user accepted the first answer does not ask about the same tags
/// twice.
///
/// Reading each one costs a parse. That is the price of an honest count, and it
/// is far cheaper than converting them, which is the alternative the user is
/// being asked about.
fn discover_outside_references(
    job: &FolderConversionJob,
    walk: OutsideWalk<'_>,
    seed_refs: Vec<TagDependency>,
    landing: &mut HashMap<u32, Landing>,
    tx: &Sender<WorkerMessage>,
) -> (Vec<OutsideReference>, BTreeSet<String>, bool) {
    let OutsideWalk { by_key, converted, destination_root, source_groups, definitions_root } = walk;
    let mut unresolved = BTreeSet::new();
    let mut cancelled = false;
    let mut found: Vec<OutsideReference> = Vec::new();
    // The tags this run converts count as seen without copying their set.
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<TagDependency> = seed_refs.into();
    while let Some(reference) = queue.pop_front() {
        if job.cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let Some(entry) = by_key.get(&folded_cache_key(reference.group_tag, &reference.rel_path))
        else {
            // Already broken where it came from — the 2011 build names tags that
            // were deleted before it shipped. Recorded so the hole in the
            // destination has an explanation that is not this import.
            unresolved.insert(unresolved_reference_name(
                &reference.rel_path,
                reference.group_tag,
                source_groups,
            ));
            continue;
        };
        if converted.contains(&entry.key) || !seen.insert(entry.key.clone()) {
            continue;
        }
        // Already in the kit, from an earlier run or from the kit's own tags.
        // Looked for at its own path, which is where the run that brings
        // these writes them, not where this run's picked folder put its tags.
        let landed = landing_group_for(entry, source_groups, job, definitions_root, landing);
        let existing = own_path_destination(entry, destination_root, landed);
        if existing.as_ref().is_ok_and(|path| path.exists()) {
            continue;
        }
        found.push(OutsideReference {
            key: entry.key.clone(),
            display_path: entry.display_path.clone(),
        });
        send_folder_conversion_progress(
            tx,
            job,
            "Finding tags outside the folder",
            &entry.display_path,
            ConversionCounts { processed: found.len(), total: found.len() + queue.len(), converted: 0, failed: 0 },
        );
        // Keep walking through it, whether or not the user ends up bringing it:
        // what *it* needs is part of the same answer.
        // One that cannot be read ends the walk down its branch, and the count
        // is short by whatever it needs, so it is named with the rest.
        match read_entry(&job.source, entry) {
            Ok(tag) => {
                let mut refs = Vec::new();
                refs.extend(crate::core::source::TagDependencies::of_tag(tag.root()));
                queue.extend(refs);
            }
            Err(error) => {
                unresolved.insert(format!(
                    "{} (could not be read, so what it references is not counted: {error:#})",
                    entry.display_path
                ));
            }
        }
    }
    found.sort_by(|left, right| left.display_path.cmp(&right.display_path));
    (found, unresolved, cancelled)
}

/// A missing tag's name as the source game spells it: its path and the
/// extension that game gives the group.
///
/// The source's own names, not the cross-game table, which answers for one
/// game per FOURCC (Halo CE's `smet` is a shader_transparent_meter, the
/// table's a structure_meta).
fn unresolved_reference_name(rel_path: &str, group_tag: u32, source_groups: &GameTagIndex) -> String {
    let extension = source_groups
        .by_tag
        .get(&group_tag)
        .map(String::as_str)
        .or_else(|| group_tag_to_extension(group_tag))
        .unwrap_or("unknown");
    format!("{rel_path}.{extension}")
}

/// A cache key, folded so a reference and an entry that name the same tag agree.
///
/// The shape is the one `load_monolithic_blob_index` builds, with case forced
/// down. Tag paths inside a tag are
/// written by whoever authored it, so the same tag turns up as
/// `objects\Weapons\rifle` in one reference and `objects\weapons\rifle` in
/// the next, and a case-sensitive lookup would follow one and drop the other.
fn folded_cache_key(group_tag: u32, name: &str) -> String {
    crate::core::tag_key::cache_entry_key(group_tag, &name.to_ascii_lowercase())
}

/// What class this entry lands in, asked once per class and remembered.
///
/// Memoised on the way through rather than filled in up front, because
/// following references brings in classes the selected folder never held.
fn landing_group_for<'a>(
    entry: &TagEntry,
    source_groups: &GameTagIndex,
    job: &FolderConversionJob,
    definitions_root: &Path,
    memo: &'a mut HashMap<u32, Landing>,
) -> &'a Landing {
    memo.entry(entry.group_tag).or_insert_with(|| {
        match source_groups.by_tag.get(&entry.group_tag) {
            Some(name) => {
                converted_group(name, job.source_game.as_str(), job.target_game.as_str(), definitions_root)
                    .and_then(|found| {
                        found.ok_or_else(|| format!("Target profile has no {name} group"))
                    })
            }
            None => Err(format!(
                "Unknown source group {}",
                format_group_tag(entry.group_tag)
            )),
        }
    })
}

/// What a conversion left behind: the audited losses, then each field or
/// array the target has no place for, by path without element numbers
/// ("variants/voice", not one row per variant), each once.
///
/// Runtime data ("runtime queryable properties table") is left out unless
/// it was audited: the tools rebuild it when the tag is saved or built, so
/// listing it would put nearly every shader on the list for nothing.
fn left_behind(report: &blam_tags::convert::TagConversionReport) -> Vec<LostField> {
    const AUDITED: &str = "Checked field by field for these games, and there is no place for it";
    let mut rows: HashMap<String, usize> = HashMap::new();
    let mut fields: Vec<LostField> = Vec::new();
    let issues = report.issues.iter().filter(|issue| {
        matches!(issue.kind, ConversionIssueKind::Unsupported | ConversionIssueKind::Truncated)
            && !is_runtime_data(&issue.path)
    });
    for (path, why) in report
        .fail_closed_losses
        .iter()
        .map(|path| (path.as_str(), AUDITED))
        .chain(issues.map(|issue| (issue.path.as_str(), issue.message.as_str())))
    {
        let path = without_element_numbers(path);
        let why = why.trim();
        match rows.get(&path.to_ascii_lowercase()) {
            Some(&row) => {
                // Each reason once: twelve variants losing `voice` say so once.
                let field = &mut fields[row];
                if !why.is_empty() && !field.why.split("; ").any(|seen| seen == why) {
                    if !field.why.is_empty() {
                        field.why.push_str("; ");
                    }
                    field.why.push_str(why);
                }
            }
            None => {
                rows.insert(path.to_ascii_lowercase(), fields.len());
                fields.push(LostField { path, why: why.to_owned() });
            }
        }
    }
    fields
}

/// Whether a field path runs through data the engine fills in itself.
fn is_runtime_data(path: &str) -> bool {
    path.split('/').any(|part| part.trim_start().to_ascii_lowercase().starts_with("runtime"))
}

/// "variants[3]/voice" as "variants/voice".
fn without_element_numbers(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut skipping = false;
    for character in path.chars() {
        match character {
            '[' => skipping = true,
            ']' if skipping => skipping = false,
            _ if !skipping => out.push(character),
            _ => {}
        }
    }
    out
}

/// Where one source tag is expected to land.
///
/// Expected, not decided: the extension comes from the class the converter is
/// predicted to produce, and the draft has the final say once the tag has
/// actually been through. This runs first only because two sources colliding on
/// one destination has to be caught before either is written.
fn target_destination_for_entry(
    entry: &TagEntry,
    scope: &FolderConversionScope,
    source_root: &Path,
    destination_root: &Path,
    landed: &Landing,
) -> Result<PathBuf, String> {
    let relative = match (&entry.location, scope) {
        (TagEntryLocation::LooseFile(source_path), FolderConversionScope::LooseSubtree { .. }) => {
            normalize_conversion_path(source_path)
                .strip_prefix(source_root)
                .map(Path::to_path_buf)
                .map_err(|_| "Source tag escapes the selected folder".to_owned())?
        }
        // The tag's own name, so it lands where the cache said it lived. Not a
        // convenience: every reference in every other tag names this path, and
        // nothing rewrites them.
        (
            TagEntryLocation::Monolithic { name, .. },
            FolderConversionScope::CacheSubtree { destination, .. },
        ) => {
            // A cache name carries no extension, so whatever follows its last
            // dot is part of the name.
            return destination_from_relative(destination.place(name), destination_root, landed, true);
        }
        _ => return Err("Folder conversion cannot place this tag".to_owned()),
    };
    destination_from_relative(relative, destination_root, landed, false)
}

/// Where a cache tag lands at its own path, as the run that brings outside
/// references writes it whatever the first run's destination was.
fn own_path_destination(
    entry: &TagEntry,
    destination_root: &Path,
    landed: &Landing,
) -> Result<PathBuf, String> {
    let TagEntryLocation::Monolithic { name, .. } = &entry.location else {
        return Err("Folder conversion cannot place this tag".to_owned());
    };
    destination_from_relative(CacheDestination::OwnPath.place(name), destination_root, landed, true)
}

/// `path` with `.extension` added to the end of its name.
///
/// For a name that has no extension yet: a cache tag's name may have dots of
/// its own (`sky_1.0`), and `set_extension` would replace whatever follows the
/// last of them, landing the tag at a path no reference names.
pub(in crate::app) fn append_extension(path: PathBuf, extension: &str) -> PathBuf {
    let mut named = path.into_os_string();
    named.push(".");
    named.push(extension);
    PathBuf::from(named)
}

/// `relative` under `destination_root`, with the landed group's extension.
///
/// `extensionless` says `relative` is a bare tag name (a cache name), so the
/// extension is added rather than swapped for the source file's own.
fn destination_from_relative(
    relative: PathBuf,
    destination_root: &Path,
    landed: &Landing,
    extensionless: bool,
) -> Result<PathBuf, String> {
    // The target game's own name for the group, which is its file extension.
    // The cross-game table answers for one game per FOURCC: Halo CE's `smet`
    // is a shader_transparent_meter, the table's a structure_meta.
    let (_, extension) = landed.as_ref().map_err(String::clone)?;
    // A single picked tag is its own source root: it lands as the
    // destination itself, given the target's extension.
    let single = relative.as_os_str().is_empty();
    let mut output = normalize_conversion_path(&destination_root.join(relative));
    if single || extensionless {
        // The destination has no extension yet, and its name may have dots
        // of its own (`sky_1.0`), so the extension goes on the end rather
        // than over whatever follows the last dot.
        output = append_extension(output, extension);
    } else {
        output.set_extension(extension);
    }
    // A single tag lands as the destination itself, so it is checked
    // against the folder the destination is in.
    let within = if single { destination_root.parent() } else { Some(destination_root) };
    if !within.is_some_and(|folder| output.starts_with(normalize_conversion_path(folder))) {
        return Err("Destination escapes the selected target folder".to_owned());
    }
    Ok(output)
}

/// The companion tags written so far for one converted file, each with what
/// its path held before, so a later failure can put them all back.
#[derive(Default)]
struct CompanionWrites<'a> {
    written: Vec<(&'a Path, Option<Vec<u8>>)>,
}

impl<'a> CompanionWrites<'a> {
    /// Run `write` for `path`, remembering what was there. A file that is
    /// there but cannot be read is refused before anything is written, as
    /// it could not be put back.
    fn write(
        &mut self,
        path: &'a Path,
        write: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let before = if path.exists() {
            Some(fs::read(path).map_err(|error| {
                format!("Could not read {} to keep a copy: {error}", path.display())
            })?)
        } else {
            None
        };
        write()?;
        self.written.push((path, before));
        Ok(())
    }

    /// Put every companion written back as it was: its old bytes restored,
    /// or removed when there was none.
    fn roll_back(self) {
        for (path, before) in self.written.into_iter().rev() {
            let _ = match before {
                Some(bytes) => crate::core::fs_atomic::write_atomic(path, &bytes),
                None => fs::remove_file(path),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::source::TagSource;
    use blam_tags::TagOptions;
    // Both the editor and the engine define this, identically, and two globs make
    // the bare name ambiguous. Name the engine's explicitly: this scaffolding is a
    // copy of the engine's own, so it should key fields the way the engine does.
    use blam_tags::convert::clean_field_key;

    /// A companion that replaced the kit's own is put back, and one that
    /// was new is taken away, when the file it belongs with fails to land.
    #[test]
    fn rolled_back_companions_are_restored_or_removed() {
        let dir = crate::core::test_kits::unique_temp_dir("companion-rollback");
        let replaced = dir.join("replaced.bitmap");
        let created = dir.join("created.bitmap");
        fs::write(&replaced, b"the kit's own").unwrap();
        let mut companions = CompanionWrites::default();
        companions
            .write(&replaced, || fs::write(&replaced, b"converted").map_err(|e| e.to_string()))
            .unwrap();
        companions
            .write(&created, || fs::write(&created, b"converted").map_err(|e| e.to_string()))
            .unwrap();
        companions.roll_back();
        assert_eq!(fs::read(&replaced).unwrap(), b"the kit's own");
        assert!(!created.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// The conversion saves a companion through a link to the file it points
    /// to, so that is the file the old bytes go back to, and the link stays.
    #[cfg(unix)]
    #[test]
    fn a_companion_behind_a_link_is_restored_through_it() {
        let dir = crate::core::test_kits::guarded_temp_dir("companion-rollback-link");
        let (shared, link) = (dir.path().join("shared.bitmap"), dir.path().join("link.bitmap"));
        fs::write(&shared, b"the kit's own").unwrap();
        std::os::unix::fs::symlink(&shared, &link).unwrap();
        let mut companions = CompanionWrites::default();
        companions
            .write(&link, || {
                crate::core::fs_atomic::write_atomic(&link, b"converted").map_err(|error| error.to_string())
            })
            .unwrap();
        assert_eq!(fs::read(&shared).unwrap(), b"converted");
        companions.roll_back();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read(&shared).unwrap(), b"the kit's own");
    }

    /// A long scan reports once per whole percent and always reports its end,
    /// rather than once per file.
    #[test]
    fn a_scan_reports_each_whole_percent_and_its_end() {
        let reported = (1..=1000).filter(|&done| starts_a_new_percent(done, 1000)).count();
        assert_eq!(reported, 100);
        assert!(starts_a_new_percent(1000, 1000));
        assert!(starts_a_new_percent(1, 3) && starts_a_new_percent(2, 3) && starts_a_new_percent(3, 3));
    }

    /// A run the window let go of sets its cancel flag, and from then on its
    /// progress must not reach the window, which is showing a newer run.
    #[test]
    fn a_cancelled_run_sends_no_progress() {
        let job = FolderConversionJob {
            source: TagSource::LooseFolder {
                root: PathBuf::from("source"),
                game: Some(GameId::Halo3),
                definitions_root: PathBuf::from("definitions"),
            },
            names: TagNameIndex::default(),
            scope: FolderConversionScope::LooseSubtree {
                source_rel_path: PathBuf::from("objects"),
                destination_label: "objects".to_owned(),
                destination_parent: PathBuf::from("destination"),
            },
            source_game: GameId::Halo3,
            target_game: GameId::HaloReach,
            target_tags_root: PathBuf::from("target"),
            templates_root: None,
            kit_roots: HashMap::new(),
            accept_loss: false,
            replace: ReplacePolicy::Never,
            only: None,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let (tx, rx) = mpsc::channel();
        send_folder_conversion_progress(&tx, &job, "Converting tags", "a", ConversionCounts { processed: 1, total: 2, converted: 1, failed: 0 });
        assert!(matches!(rx.try_recv(), Ok(WorkerMessage::FolderConversionProgress(_))));
        job.cancel.store(true, Ordering::Relaxed);
        send_folder_conversion_progress(&tx, &job, "Converting tags", "b", ConversionCounts { processed: 2, total: 2, converted: 2, failed: 0 });
        assert!(rx.try_recv().is_err());
    }

    /// What a tag leaves behind is its audited losses, then each field the
    /// target has no place for, once per path rather than once per element,
    /// and never a warning or runtime data: a model with twelve variants
    /// lists `voice` once.
    #[test]
    fn what_a_tag_leaves_behind_is_listed_once_per_field() {
        use blam_tags::convert::{ConversionIssue, TagConversionReport};
        let issue = |kind, path: &str| ConversionIssue {
            kind,
            path: path.to_owned(),
            message: format!("{path} has no place"),
        };
        let mut report = TagConversionReport::default();
        report.fail_closed_losses = vec!["animations[2]/frame events".to_owned()];
        report.issues = vec![
                issue(ConversionIssueKind::Warning, "target layout"),
                issue(ConversionIssueKind::Unsupported, "variants[0]/voice"),
                issue(ConversionIssueKind::Unsupported, "variants[11]/Voice"),
                issue(ConversionIssueKind::Unsupported, "running camera height"),
                issue(ConversionIssueKind::Truncated, "postprocess[0]/runtime table"),
                issue(ConversionIssueKind::Truncated, "lights[1]/flags"),
                issue(ConversionIssueKind::Unsupported, "animations[0]/frame events"),
            ];
        // The runtime table is the tools' to rebuild, so it isn't listed.
        let fields = left_behind(&report);
        let paths: Vec<&str> = fields.iter().map(|field| field.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "animations/frame events",
                "variants/voice",
                "running camera height",
                "lights/flags",
            ]
        );
        // Each with its reason, each reason once.
        assert!(fields[0].why.starts_with("Checked field by field"), "{}", fields[0].why);
        assert_eq!(fields[1].why, "variants[0]/voice has no place; variants[11]/Voice has no place");
        assert_eq!(fields[2].why, "running camera height has no place");
        assert!(left_behind(&TagConversionReport::default()).is_empty());
    }

    /// The Port worker's actual read, routing, template, loss display, and
    /// output encoding, stopping before the first filesystem write.
    #[test]
    fn halo2_structure_port_prepares_the_reloaded_mesh_and_reports_omitted_vertex_data() {
        let h2 = crate::core::test_kits::h2ek_tags();
        let h3 = crate::core::test_kits::h3ek_tags();
        for (kit, root) in [("BLAM_TEST_H2EK", &h2), ("BLAM_TEST_H3EK", &h3)] {
            if !root.is_dir() {
                crate::core::test_kits::skip_missing(kit, root);
                return;
            }
        }
        let definitions = locate_definitions_root();
        let read = |file: &str| {
            crate::core::source::read_tag_at_path(
                &h2.join(file), Some(GameId::Halo2), Some(&definitions), u32::from_be_bytes(*b"sbsp"),
            ).expect("classic loose BSP")
        };
        let mut cache = NativeTemplateCache::default();
        let roots = HashMap::from([(GameId::Halo3.as_str().to_owned(), h3.clone())]);
        let mut convert = |tag: &TagFile| convert_tag_outcome(
            tag, GameId::Halo2, GameId::Halo3, &definitions, &roots, &mut cache,
        );
        let mut soccer = read("scenarios/multi/soccer/soccer.scenario_structure_bsp");
        soccer.root_mut()
            .field_path_mut("clusters[0]/cluster data[0]/section/raw vertices[0]/secondary texcoord").unwrap()
            .set(blam_tags::TagFieldData::RealPoint2d(blam_tags::math::RealPoint2d { x: 0.5, y: 0.25 })).unwrap();
        let mut draft = match convert(&soccer) {
            ConversionOutcome::Clean(draft) | ConversionOutcome::Lossy { draft } => draft,
            ConversionOutcome::Failed(error) => panic!("Soccer must convert: {error}"),
        };
        assert!(draft.native_layout_template.as_ref().is_some_and(|p| p.starts_with(&h3)));
        assert!(draft.route.is_empty());
        let losses = left_behind(&draft.report);
        assert!(losses.iter().any(|field| field.path == "clusters/cluster data/section/raw vertices/secondary texcoord"));
        assert!(!losses.iter().any(|field| field.path == "clusters/cluster data/section/raw vertices/position"));
        let target = crate::core::test_kits::unique_temp_path("bsp-output");
        let file = target.join("soccer.scenario_structure_bsp");
        let schema = crate::core::bundled::dependency_schema_path(&definitions, GameId::Halo3.as_str());
        let prepared = prepare_conversion_outputs(&mut draft, &file, &target, &schema).expect("prepare the Port worker's bytes");
        let reloaded = TagFile::read_from_bytes(&prepared.main_bytes).expect("reopen H3 bytes");
        let root = reloaded.root();
        let mesh = root.descend("clusters[0]").unwrap().read_int_any("mesh index").unwrap();
        let geometry = root.descend(&format!("render geometry/per mesh temporary[{mesh}]")).unwrap();
        assert_eq!(geometry.field("raw vertices").unwrap().as_block().unwrap().len(), 909);
        assert_eq!(geometry.field("raw indices").unwrap().as_block().unwrap().len(), 1_584);
        assert!(!target.exists());

        // The second attempt with loss accepted must still refuse to
        // truncate a cluster table that cannot fit one Halo 3 BSP.
        let oversized = read("scenarios/solo/06a_sentinelwalls/sentinelhq_1b.scenario_structure_bsp");
        let ConversionOutcome::Failed(why) = convert(&oversized) else { panic!("274 clusters fit a 256-row block") };
        assert!(why.contains("clusters count 274") && why.contains("limit of 256"), "{why}");
    }

    /// A converted tag takes its extension from the target game's name for the
    /// group, not the cross-game table, which named a Halo CE `smet` (a
    /// shader_transparent_meter) after Reach's structure_meta.
    #[test]
    fn a_converted_tag_takes_the_target_games_extension() {
        let entry = TagEntry {
            key: r"cache:smet:ui\meter".to_owned(),
            display_path: r"ui\meter.shader_transparent_meter".to_owned(),
            group_tag: u32::from_be_bytes(*b"smet"),
            group_name: Some("shader_transparent_meter".into()),
            location: TagEntryLocation::Monolithic {
                name: r"ui\meter".to_owned(),
                group_tag: u32::from_be_bytes(*b"smet"),
            },
        };
        let landed = Ok((u32::from_be_bytes(*b"smet"), "shader_transparent_meter".to_owned()));
        let destination_root = PathBuf::from("D:/HCEEK/tags");
        let scope = FolderConversionScope::CacheSubtree {
            prefix: String::new(),
            entries: Arc::default(),
            seed: CacheSeed::Folder,
            destination: CacheDestination::OwnPath,
        };
        let placed =
            target_destination_for_entry(&entry, &scope, Path::new(""), &destination_root, &landed)
                .expect("placed");
        assert_eq!(
            normalize_conversion_path(&placed),
            normalize_conversion_path(&destination_root.join("ui/meter.shader_transparent_meter")),
        );
    }

    /// An outside reference is looked for where the run that brings it will
    /// write it, its own path, whatever folder the first run was given.
    #[test]
    fn an_outside_reference_is_looked_for_at_its_own_path() {
        let entry = TagEntry {
            key: r"cache:bitm:objects\sky\clouds".to_owned(),
            display_path: r"objects\sky\clouds.bitmap".to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: Some("bitmap".into()),
            location: TagEntryLocation::Monolithic {
                name: r"objects\sky\clouds".to_owned(),
                group_tag: u32::from_be_bytes(*b"bitm"),
            },
        };
        let landed = Ok((u32::from_be_bytes(*b"bitm"), "bitmap".to_owned()));
        let destination_root = PathBuf::from("D:/HREK/tags");
        let found = own_path_destination(&entry, &destination_root, &landed).expect("placed");
        assert_eq!(
            normalize_conversion_path(&found),
            normalize_conversion_path(&destination_root.join("objects/sky/clouds.bitmap")),
        );
    }

    #[test]
    fn a_missing_tag_is_named_with_the_source_games_extension() {
        let smet = u32::from_be_bytes(*b"smet");
        let groups = GameTagIndex {
            by_tag: HashMap::from([(smet, "shader_transparent_meter".to_owned())]),
            by_name: HashMap::new(),
        };
        assert_eq!(
            unresolved_reference_name(r"ui\meter", smet, &groups),
            r"ui\meter.shader_transparent_meter"
        );
    }

    #[test]
    fn a_dotted_cache_name_keeps_its_dot_when_it_lands() {
        let entry = TagEntry {
            key: r"cache:bitm:objects\sky\sky_1.0".to_owned(),
            display_path: r"objects\sky\sky_1.0.bitmap".to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: Some("bitmap".into()),
            location: TagEntryLocation::Monolithic {
                name: r"objects\sky\sky_1.0".to_owned(),
                group_tag: u32::from_be_bytes(*b"bitm"),
            },
        };
        let landed = Ok((u32::from_be_bytes(*b"bitm"), "bitmap".to_owned()));
        let destination_root = PathBuf::from("D:/HREK/tags");
        let expected = normalize_conversion_path(&destination_root.join("objects/sky/sky_1.0.bitmap"));
        let own = own_path_destination(&entry, &destination_root, &landed).expect("placed");
        assert_eq!(normalize_conversion_path(&own), expected);
        let scope = FolderConversionScope::CacheSubtree {
            prefix: r"objects\sky".to_owned(),
            entries: Arc::default(),
            seed: CacheSeed::Folder,
            destination: CacheDestination::OwnPath,
        };
        let placed =
            target_destination_for_entry(&entry, &scope, Path::new(""), &destination_root, &landed)
                .expect("placed");
        assert_eq!(normalize_conversion_path(&placed), expected);
    }

    /// A cache tag lands at its own path, unless the user picked one.
    ///
    /// Its own path is what makes a folder import work at all: a reference
    /// carries the path string the build gave it and nothing rewrites those, so
    /// a tag written where the cache said it lived is a tag every other tag
    /// already points at. Somewhere else is a real answer to a real question --
    /// trying a build's version of a level beside the kit's own -- and the
    /// window says what it costs rather than refusing.
    ///
    /// The two relocations differ, and the difference is the point: a whole
    /// folder keeps its shape under the folder that was picked, while a single
    /// tag keeps only its name. Both fall out of the same rule, which is that
    /// what gets stripped is the part the user already named.
    #[test]
    fn a_relocated_cache_tag_keeps_its_name_and_nothing_else_of_its_path() {
        let entry = TagEntry {
            key: r"cache:bitm:objects\weapons\rifle\bitmaps\ar_diffuse".to_owned(),
            display_path: r"objects\weapons\rifle\bitmaps\ar_diffuse.bitmap".to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: Some("bitmap".into()),
            location: TagEntryLocation::Monolithic {
                name: r"objects\weapons\rifle\bitmaps\ar_diffuse".to_owned(),
                group_tag: u32::from_be_bytes(*b"bitm"),
            },
        };
        let landed = Ok((u32::from_be_bytes(*b"bitm"), "bitmap".to_owned()));
        let destination_root = PathBuf::from("D:/HREK/tags");
        let scope = |destination: CacheDestination| FolderConversionScope::CacheSubtree {
            prefix: String::new(),
            entries: Arc::default(),
            seed: CacheSeed::Folder,
            destination,
        };

        let place = |destination: CacheDestination| {
            target_destination_for_entry(
                &entry,
                &scope(destination),
                Path::new(""),
                &destination_root,
                &landed,
            )
            .map(|path| normalize_conversion_path(&path))
        };
        let expect = |relative: &str| normalize_conversion_path(&destination_root.join(relative));

        assert_eq!(
            place(CacheDestination::OwnPath).expect("its own path"),
            expect("objects/weapons/rifle/bitmaps/ar_diffuse.bitmap"),
        );

        // One tag, so what is stripped is the folder it sits in and what is
        // left is the name.
        assert_eq!(
            place(CacheDestination::Folder {
                root: PathBuf::from("scratch/imported"),
                strip: r"objects\weapons\rifle\bitmaps".to_owned(),
            })
            .expect("the folder that was picked"),
            expect("scratch/imported/ar_diffuse.bitmap"),
        );

        // A folder, so what is stripped is the folder that was asked for and
        // the shape below it survives. Importing `objects\weapons` into
        // `scratch` has to keep the rifle and its bitmaps apart from every
        // other weapon's, or a folder of two thousand tags lands as two
        // thousand files in one directory.
        assert_eq!(
            place(CacheDestination::Folder {
                root: PathBuf::from("scratch"),
                strip: r"objects\weapons".to_owned(),
            })
            .expect("the folder that was picked"),
            expect("scratch/rifle/bitmaps/ar_diffuse.bitmap"),
        );

        // A tag that does not sit under the folder that was named still has to
        // land inside it: a second pass brings references from anywhere in the
        // build, and a path that escaped the destination would be refused
        // outright rather than written somewhere surprising.
        assert_eq!(
            place(CacheDestination::Folder {
                root: PathBuf::from("scratch"),
                strip: r"levels\multi".to_owned(),
            })
            .expect("inside the folder that was picked"),
            expect("scratch/ar_diffuse.bitmap"),
        );

        // The folder as the browser spelled it, in another letter case than
        // the cache's name: still stripped, so the shape below survives.
        assert_eq!(
            place(CacheDestination::Folder {
                root: PathBuf::from("scratch"),
                strip: r"Objects\Weapons".to_owned(),
            })
            .expect("the folder that was picked"),
            expect("scratch/rifle/bitmaps/ar_diffuse.bitmap"),
        );
    }

    /// A run told not to replace a tag leaves the one the kit has alone.
    ///
    /// The importer only ever overwrote, which is right for a kit being filled
    /// from a build and wrong for one that has been worked in: a kit's own
    /// level is somebody's edits, and an import that eats it cannot be undone
    /// from inside Baboon. Checked by the version stamp rather than by the
    /// file's date, because a keep and a replace-with-identical-bytes look the
    /// same to a timestamp on a fast disk.
    #[test]
    fn a_run_told_to_keep_a_tag_does_not_write_over_it() {
        let definitions = locate_definitions_root();
        let root = crate::core::test_kits::unique_temp_path("replace_policy");
        let source_root = root.join("source_tags");
        let source_folder = source_root.join("characters/jackal");
        let target_tags = root.join("target_tags");
        let destination_parent = target_tags.join("objects/characters");
        fs::create_dir_all(&source_folder).unwrap();
        fs::create_dir_all(&target_tags).unwrap();

        let mut source = TagFile::new(definitions.join("halo3_mcc/weapon.json")).unwrap();
        seed_weapon_fields(&mut source);
        apply_editing_kit_mcc_header(&mut source, "halo3_mcc").unwrap();
        source
            .write_atomic(source_folder.join("jackal.weapon"))
            .unwrap();

        // The kit's own copy, marked so a replacement is recognisable.
        let output = destination_parent.join("jackal/jackal.weapon");
        fs::create_dir_all(output.parent().unwrap()).unwrap();
        let mut existing = TagFile::new(definitions.join("haloreach_mcc/weapon.json")).unwrap();
        apply_editing_kit_mcc_header(&mut existing, "haloreach_mcc").unwrap();
        existing.header.version = 4321;
        existing.write_atomic(&output).unwrap();

        let run = |replace: ReplacePolicy| {
            let (tx, _rx) = mpsc::channel();
            run_folder_conversion_job(
                &FolderConversionJob {
                    source: TagSource::LooseFolder {
                        root: source_root.clone(),
                        game: Some(GameId::Halo3),
                        definitions_root: definitions.clone(),
                    },
                    names: TagNameIndex::load_from_definitions(&definitions),
                    scope: FolderConversionScope::LooseSubtree {
                        source_rel_path: PathBuf::from("characters/jackal"),
                        destination_label: "jackal".to_owned(),
                        destination_parent: destination_parent.clone(),
                    },
                    source_game: GameId::Halo3,
                    target_game: GameId::HaloReach,
                    target_tags_root: target_tags.clone(),
                    templates_root: None,
                    kit_roots: HashMap::new(),
                    accept_loss: false,
                    replace,
                    only: None,
                    cancel: Arc::new(AtomicBool::new(false)),
                },
                &tx,
            )
            .unwrap()
        };

        let kept = run(ReplacePolicy::Never);
        assert_eq!(
            TagFile::read(&output).unwrap().header.version,
            4321,
            "the kit's own tag was written over"
        );
        assert_eq!(kept.converted_count(), 0);
        assert!(
            kept.files
                .iter()
                .any(|file| file.status == FolderConversionFileStatus::Kept),
            "a kept tag has to be reported, or the answer to \"why is this one still the \
             old one?\" is nowhere",
        );

        // And the other way, so a passing test is not one where the run simply
        // did nothing at all.
        let replaced = run(ReplacePolicy::Always);
        assert_ne!(
            TagFile::read(&output).unwrap().header.version,
            4321,
            "the import did not write"
        );
        assert_eq!(replaced.converted_count(), 1);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn folder_conversion_recurses_overwrites_and_continues_after_failure() {
        let definitions = locate_definitions_root();
        let root = crate::core::test_kits::unique_temp_path("folder_conversion");
        let source_root = root.join("source_tags");
        let source_folder = source_root.join("characters/jackal");
        let target_tags = root.join("target_tags");
        let destination_parent = target_tags.join("objects/characters");
        fs::create_dir_all(source_folder.join("nested")).unwrap();
        fs::create_dir_all(&target_tags).unwrap();

        let mut source = TagFile::new(definitions.join("halo3_mcc/weapon.json")).unwrap();
        seed_weapon_fields(&mut source);
        apply_editing_kit_mcc_header(&mut source, "halo3_mcc").unwrap();
        source
            .write_atomic(source_folder.join("nested/jackal.weapon"))
            .unwrap();
        source
            .write_atomic(source_folder.join("nested/jackal_alt.weapon"))
            .unwrap();
        fs::write(source_folder.join("notes.txt"), b"not a tag").unwrap();

        let mut bad = TagFile::new(definitions.join("halo3_mcc/light.json")).unwrap();
        apply_editing_kit_mcc_header(&mut bad, "halo3_mcc").unwrap();
        let bad_bytes = bad.write_to_bytes().unwrap();
        fs::write(source_folder.join("broken.light"), &bad_bytes[..64]).unwrap();

        let output = destination_parent.join("jackal/nested/jackal.weapon");
        fs::create_dir_all(output.parent().unwrap()).unwrap();
        let mut existing = TagFile::new(definitions.join("haloreach_mcc/weapon.json")).unwrap();
        apply_editing_kit_mcc_header(&mut existing, "haloreach_mcc").unwrap();
        existing.header.version = 8;
        existing.write_atomic(&output).unwrap();

        let source = TagSource::LooseFolder {
            root: source_root,
            game: Some(GameId::Halo3),
            definitions_root: definitions.clone(),
        };
        let names = TagNameIndex::load_from_definitions(&definitions);
        let (tx, _rx) = mpsc::channel();
        let report = run_folder_conversion_job(
            &FolderConversionJob {
                source,
                names,
                scope: FolderConversionScope::LooseSubtree {
                    source_rel_path: PathBuf::from("characters/jackal"),
                    destination_label: "jackal".to_owned(),
                    destination_parent: destination_parent.clone(),
                },
                source_game: GameId::Halo3,
                target_game: GameId::HaloReach,
                target_tags_root: target_tags,
                templates_root: None,
                kit_roots: HashMap::new(),
                accept_loss: false,
                replace: ReplacePolicy::Always,
                only: None,
                cancel: Arc::new(AtomicBool::new(false)),
            },
            &tx,
        )
        .unwrap();

        // The pre-existing Reach weapon written to the output path below is a
        // usable template, and a kit tag still wins over the definitions while
        // the from-definitions path is unproven against the native tools. Set
        // `BLAM_BUILD_FROM_DEFINITIONS` and these two swap.
        assert_eq!(report.native_count(), 2);
        assert_eq!(report.generated_count(), 0);
        assert_eq!(report.failed_count(), 1);
        assert_eq!(report.ignored_files, vec!["characters\\jackal\\notes.txt"]);
        assert!(report.files.iter().any(|file| {
            file.source == "characters\\jackal\\nested\\jackal.weapon" && file.overwritten
        }));
        let reopened = TagFile::read(&output).unwrap();
        let mut references = Vec::new();
        collect_reference_values(reopened.root(), "", &mut references);
        assert!(references.iter().any(|reference| {
            reference.group_tag == u32::from_be_bytes(*b"effe")
                && reference.tag_path == "objects\\test\\icon"
        }));
        assert!(
            destination_parent
                .join("jackal/nested/jackal_alt.weapon")
                .is_file()
        );

        fs::remove_dir_all(root).unwrap();
    }

    /// A folder run names a renamed class the way the converter does.
    ///
    /// Halo 4 calls Halo 3's `contrail_system` a `tracer_system`. Importing one
    /// tag worked and importing the folder it sits in failed on the same tag,
    /// because the folder run planned its output by canonical name: Halo 4 has no
    /// `contrail_system` group, so the file could not be named and the tag was
    /// reported as unconvertible before anything tried to convert it.
    ///
    /// The quieter half of the same bug is worse and is why the extension comes
    /// from the draft as well: Halo 4 *does* still declare `shader`, so a Reach
    /// shader was named `.shader` while the converter built a `.material`.
    #[test]
    fn a_folder_run_writes_a_renamed_class_under_its_new_name() {
        let definitions = locate_definitions_root();
        let root = crate::core::test_kits::unique_temp_path("renamed_class");
        let source_root = root.join("source_tags");
        let source_folder = source_root.join("fx");
        let target_tags = root.join("target_tags");
        let destination_parent = target_tags.join("fx");
        fs::create_dir_all(&source_folder).unwrap();
        fs::create_dir_all(&target_tags).unwrap();

        let mut source = TagFile::new(definitions.join("halo3_mcc/contrail_system.json")).unwrap();
        apply_editing_kit_mcc_header(&mut source, "halo3_mcc").unwrap();
        source
            .write_atomic(source_folder.join("smoke.contrail_system"))
            .unwrap();

        let source = TagSource::LooseFolder {
            root: source_root,
            game: Some(GameId::Halo3),
            definitions_root: definitions.clone(),
        };
        let names = TagNameIndex::load_from_definitions(&definitions);
        let (tx, _rx) = mpsc::channel();
        let report = run_folder_conversion_job(
            &FolderConversionJob {
                source,
                names,
                scope: FolderConversionScope::LooseSubtree {
                    source_rel_path: PathBuf::from("fx"),
                    destination_label: "fx".to_owned(),
                    destination_parent: destination_parent.clone(),
                },
                source_game: GameId::Halo3,
                target_game: GameId::Halo4,
                target_tags_root: target_tags,
                templates_root: None,
                kit_roots: HashMap::new(),
                accept_loss: true,
                replace: ReplacePolicy::Always,
                only: None,
                cancel: Arc::new(AtomicBool::new(false)),
            },
            &tx,
        )
        .unwrap();

        let written = destination_parent.join("fx/smoke.tracer_system");
        assert_eq!(
            report.failed_count(),
            0,
            "{:?}",
            report
                .files
                .iter()
                .map(|file| file.detail.clone())
                .collect::<Vec<_>>()
        );
        assert_eq!(report.converted_count(), 1);
        assert!(written.is_file(), "expected {}", written.display());
        assert!(!destination_parent.join("fx/smoke.contrail_system").exists());

        fs::remove_dir_all(root).unwrap();
    }

    // Duplicated from the engine's own conversion tests rather than exported:
    // scaffolding that seeds a tag with one of each field kind is test code, and
    // making the engine ship it just so this one worker test can call it would put
    // test-only surface in the published library.
    #[derive(Clone)]
    struct LeafSeed {
        ordinal: usize,
        field_type: TagFieldType,
        option: Option<String>,
    }

    fn first_direct_leaf(tag: &TagFile, wanted: impl Fn(TagFieldType) -> bool) -> LeafSeed {
        tag.root()
            .fields()
            .enumerate()
            .find_map(|(ordinal, field)| {
                wanted(field.field_type()).then(|| {
                    let option = match field.options() {
                        Some(TagOptions::Enum { names, .. }) => {
                            names.get(1).or(names.first()).map(|s| (*s).to_owned())
                        }
                        Some(TagOptions::Flags(options)) => {
                            options.first().map(|option| option.name.to_owned())
                        }
                        None => None,
                    };
                    LeafSeed {
                        ordinal,
                        field_type: field.field_type(),
                        option,
                    }
                })
            })
            .expect("expected direct field type")
    }

    fn seed_weapon_fields(tag: &mut TagFile) {
        let reference =
            first_direct_leaf(tag, |field_type| field_type == TagFieldType::TagReference);
        tag.root_mut()
            .field_at_mut(reference.ordinal)
            .unwrap()
            .set(TagFieldData::TagReference(TagReferenceData {
                // The weapon's first reference (`ready effect`) takes a sound
                // or an effect; a converter drops a group the field refuses.
                group_tag_and_name: Some((
                    u32::from_be_bytes(*b"effe"),
                    "objects\\test\\icon".to_owned(),
                )),
            }))
            .unwrap();

        let real = first_direct_leaf(tag, is_real_scalar);
        tag.root_mut()
            .field_at_mut(real.ordinal)
            .unwrap()
            .set(real_field_value(real.field_type, 0.625))
            .unwrap();

        let enumeration = first_direct_leaf(tag, is_enum_type);
        let enum_name = enumeration.option.unwrap();
        let enum_value = match enumeration.field_type {
            TagFieldType::CharEnum => TagFieldData::CharEnum {
                value: 1,
                name: Some(enum_name),
            },
            TagFieldType::ShortEnum => TagFieldData::ShortEnum {
                value: 1,
                name: Some(enum_name),
            },
            TagFieldType::LongEnum => TagFieldData::LongEnum {
                value: 1,
                name: Some(enum_name),
            },
            _ => unreachable!(),
        };
        tag.root_mut()
            .field_at_mut(enumeration.ordinal)
            .unwrap()
            .set(enum_value)
            .unwrap();

        let flags = first_direct_leaf(tag, is_flags_type);
        let flag_name = flags.option.unwrap();
        let flag_value = match flags.field_type {
            TagFieldType::ByteFlags => TagFieldData::ByteFlags {
                value: 1,
                names: vec![(0, flag_name)],
            },
            TagFieldType::WordFlags => TagFieldData::WordFlags {
                value: 1,
                names: vec![(0, flag_name)],
            },
            TagFieldType::LongFlags => TagFieldData::LongFlags {
                value: 1,
                names: vec![(0, flag_name)],
            },
            _ => unreachable!(),
        };
        tag.root_mut()
            .field_at_mut(flags.ordinal)
            .unwrap()
            .set(flag_value)
            .unwrap();

        let string_id = first_direct_leaf(tag, blam_tags::TagFieldType::is_string_id);
        let string_value = if string_id.field_type == TagFieldType::StringId {
            TagFieldData::StringId(StringIdData {
                string: "converted-label".to_owned(),
            })
        } else {
            TagFieldData::OldStringId(StringIdData {
                string: "converted-label".to_owned(),
            })
        };
        tag.root_mut()
            .field_at_mut(string_id.ordinal)
            .unwrap()
            .set(string_value)
            .unwrap();

        let magazines = tag
            .root()
            .fields()
            .enumerate()
            .find(|(_, field)| {
                field.field_type() == TagFieldType::Block
                    && clean_field_key(field.name()) == "magazines"
            })
            .map(|(ordinal, _)| ordinal)
            .expect("weapon has magazines block");
        let mut root = tag.root_mut();
        let mut field = root.field_at_mut(magazines).unwrap();
        let mut block = field.as_block_mut().unwrap();
        block.add_element();
    }

    /// A folder import brings the folder, and asks about the rest.
    ///
    /// Two things are checked together because either alone would pass while the
    /// feature was broken. The first run attempts what is under the folder and
    /// nothing else — a folder import that quietly pulled in two thousand tags
    /// is the behaviour this replaced. And what it *reports* has to be complete:
    /// every tag it needed is either written, named in the report, or was
    /// already missing from the build, because that list is the question the
    /// user answers and a gap in it is a gap they never see.
    ///
    /// The destination here is an empty directory, which keeps the test off
    /// the user's real kit. On its own every tag would refuse there: a
    /// byte-order upgrade will not build a tag from the schema, and an empty
    /// kit ships no example of anything (see
    /// `blam_tags::convert::analyze_conversion_inner`). So the tags take their
    /// layouts from a Reach kit (`BLAM_TEST_HREK`) when one is set, which is
    /// what lets some write and the dangling-reference check see anything.
    /// Without it the scope and count checks still run, and the dangling check
    /// says it was skipped rather than passing over nothing.
    #[test]
    fn a_cache_folder_import_converts_the_folder_and_reports_what_it_reaches() {
        let (Some(cache_root), definitions) = (reach_x360_cache_root(), locate_definitions_root())
        else {
            eprintln!("skipping: needs BABOON_REACH_X360_CACHE");
            return;
        };
        let names = TagNameIndex::load_from_definitions(&definitions);
        let loaded = match crate::core::source::load_monolithic_blob_index(
            &cache_root.join("blob_index.dat"),
            &names,
        ) {
            Ok(loaded) => loaded,
            Err(error) => {
                eprintln!("skipping: could not open the cache: {error}");
                return;
            }
        };
        // A weapon is the useful seed: small, and it reaches a model, a
        // collision model and a set of shaders without dragging in a scenario.
        let Some(seed) = loaded
            .entries
            .iter()
            .find(|entry| entry.group_tag == u32::from_be_bytes(*b"weap"))
        else {
            eprintln!("skipping: no weapon in the cache");
            return;
        };
        let TagEntryLocation::Monolithic { name, .. } = &seed.location else {
            unreachable!("a cache entry is monolithic");
        };
        let prefix = name
            .rsplit_once('\\')
            .map(|(folder, _)| folder.to_owned())
            .unwrap_or_default();
        let folder_keys: HashSet<String> = loaded
            .entries
            .iter()
            .filter(|entry| cache_entry_is_under(entry, &prefix))
            .map(|entry| entry.key.clone())
            .collect();

        let target_tags = crate::core::test_kits::unique_temp_path("cache_import");
        fs::create_dir_all(&target_tags).unwrap();
        let templates_root = Some(crate::core::test_kits::hrek_tags()).filter(|root| root.is_dir());

        let run = |seed: CacheSeed| {
            let (tx, _rx) = mpsc::channel();
            run_folder_conversion_job(
                &FolderConversionJob {
                    source: loaded.source.clone(),
                    names: names.clone(),
                    scope: FolderConversionScope::CacheSubtree {
                        destination: CacheDestination::OwnPath,
                        prefix: prefix.clone(),
                        entries: loaded.entries.shared(),
                        seed,
                    },
                    // The pair the byte order makes real. See
                    // `blam_tags::convert::analyze_conversion_inner`.
                    source_game: GameId::HaloReach,
                    target_game: GameId::HaloReach,
                    target_tags_root: target_tags.clone(),
                    templates_root: templates_root.clone(),
                    kit_roots: HashMap::new(),
                    accept_loss: false,
                    replace: ReplacePolicy::Always,
                    only: None,
                    cancel: Arc::new(AtomicBool::new(false)),
                },
                &tx,
            )
            .unwrap()
        };

        let report = run(CacheSeed::Folder);
        assert_eq!(
            report.files.len() + report.held_back.len(),
            folder_keys.len(),
            "the run did not account for every tag in {prefix}"
        );
        // Only the folder. Anything else it needed is a question, not a fait
        // accompli.
        for file in &report.files {
            let source = file.source.to_ascii_lowercase();
            assert!(
                source.starts_with(&prefix.to_ascii_lowercase()),
                "{} is outside {prefix} and was converted anyway",
                file.source
            );
        }
        assert!(
            !report.outside_references.is_empty(),
            "a weapon folder reached nothing outside itself, which cannot be right"
        );

        // Accepting the answer brings them, and only them.
        let accepted: HashSet<String> = report
            .outside_references
            .iter()
            .map(|reference| reference.key.clone())
            .collect();
        let second = run(CacheSeed::Keys(accepted.clone()));
        assert_eq!(
            second.files.len() + second.held_back.len(),
            accepted.len(),
            "the second run did not account for every tag it was given"
        );

        // Nothing points at a tag nobody accounted for. Written is the good
        // case; failed, held back, still-outside and already-broken-in-the-build
        // are the honest ones, because each is named in a report the user reads.
        // Silence is the bug this catches.
        let mut written = HashSet::new();
        let mut accounted: HashSet<String> = HashSet::new();
        for report in [&report, &second] {
            for file in &report.files {
                let stem = crate::core::tag_path::without_extension(&file.source).to_ascii_lowercase();
                accounted.insert(stem.clone());
                if let Some(output) = file.output.as_ref() {
                    assert!(
                        output.starts_with(&target_tags),
                        "{} escaped the kit",
                        output.display()
                    );
                    let tag = TagFile::read(output).unwrap_or_else(|error| {
                        panic!("{} did not reparse: {error}", output.display())
                    });
                    assert_eq!(
                        tag.endian,
                        Endian::Le,
                        "{} was written big-endian",
                        output.display()
                    );
                    written.insert(stem);
                }
            }
            for entry in &report.held_back {
                accounted.insert(
                    crate::core::tag_path::without_extension(&entry.source)
                        .to_ascii_lowercase(),
                );
            }
            for reference in &report.outside_references {
                accounted.insert(
                    crate::core::tag_path::without_extension(&reference.display_path)
                        .to_ascii_lowercase(),
                );
            }
            for missing in &report.unresolved_references {
                accounted.insert(
                    crate::core::tag_path::without_extension(missing)
                        .to_ascii_lowercase(),
                );
            }
        }
        let mut dangling = Vec::new();
        for output in report
            .files
            .iter()
            .chain(&second.files)
            .filter_map(|file| file.output.as_ref())
        {
            let tag = TagFile::read(output).unwrap();
            let mut refs = Vec::new();
            refs.extend(crate::core::source::TagDependencies::of_tag(tag.root()));
            for reference in refs {
                let wanted = reference.rel_path.to_ascii_lowercase();
                if !accounted.contains(&wanted) {
                    dangling.push(format!("{} -> {wanted}", output.display()));
                }
            }
        }
        let _ = fs::remove_dir_all(&target_tags);
        // With nothing written there is nothing to read references from, and
        // the check below would pass over an empty list.
        if written.is_empty() {
            assert!(
                templates_root.is_none(),
                "no tag wrote even with the Reach kit's layouts to start from"
            );
            eprintln!("skipping the dangling-reference check: set BLAM_TEST_HREK so tags can write");
            return;
        }
        assert!(
            dangling.is_empty(),
            "{} reference(s) nobody accounted for: {:?}",
            dangling.len(),
            dangling.iter().take(8).collect::<Vec<_>>()
        );
    }

    /// The cache root this was developed against, from the environment.
    ///
    /// Not a fixture that can be committed: it is a 27 GB game build. Absent, the
    /// tests above say so and return, the same bargain the kit-backed tests make.
    fn reach_x360_cache_root() -> Option<PathBuf> {
        let root = PathBuf::from(std::env::var("BABOON_REACH_X360_CACHE").ok()?);
        root.join("blob_index.dat").is_file().then_some(root)
    }

    fn cache_entry(name: &str, group: [u8; 4]) -> TagEntry {
        let group_tag = u32::from_be_bytes(group);
        TagEntry {
            key: format!("cache:{}:{name}", format_group_tag(group_tag)),
            display_path: name.to_owned(),
            group_tag,
            group_name: None,
            location: TagEntryLocation::Monolithic {
                name: name.to_owned(),
                group_tag,
            },
        }
    }

    /// A folder is a run of path segments, not a run of characters.
    ///
    /// The distinction is the whole of it: `objects\weapons\rifle` and
    /// `objects\weapons\rifleman` share a string prefix and share no folder, and
    /// a plain `starts_with` would drag the second into a run asked for the
    /// first.
    #[test]
    fn a_cache_folder_takes_its_own_tags_and_not_its_neighbours() {
        let rifle = cache_entry(r"objects\weapons\rifle\assault_rifle", *b"weap");
        let deeper = cache_entry(r"objects\weapons\rifle\scope\scope", *b"weap");
        let neighbour = cache_entry(r"objects\weapons\rifleman\rifleman", *b"weap");
        let elsewhere = cache_entry(r"objects\vehicles\warthog\warthog", *b"vehi");

        for entry in [&rifle, &deeper] {
            assert!(
                cache_entry_is_under(entry, r"objects\weapons\rifle"),
                "{} should be under the folder",
                entry.display_path
            );
        }
        for entry in [&neighbour, &elsewhere] {
            assert!(
                !cache_entry_is_under(entry, r"objects\weapons\rifle"),
                "{} should not be",
                entry.display_path
            );
        }
        // Case is what the browser hands back, not what the cache stores.
        assert!(cache_entry_is_under(&rifle, r"Objects\Weapons\Rifle"));
        // Trailing separators come from the same place.
        assert!(cache_entry_is_under(&rifle, r"objects\weapons\rifle\"));
        // The whole cache.
        assert!(cache_entry_is_under(&elsewhere, ""));
    }

    /// A reference and the entry it names have to fold to the same key.
    ///
    /// Tag paths inside a tag are written by whoever authored it, so the same
    /// tag turns up spelled several ways across a build. A lookup that respected
    /// those differences would follow some references and quietly drop others.
    #[test]
    fn a_reference_folds_to_the_key_of_the_tag_it_names() {
        let entry = cache_entry(r"objects\weapons\rifle\assault_rifle", *b"weap");
        let TagEntryLocation::Monolithic { name, group_tag } = &entry.location else {
            unreachable!()
        };
        let canonical = folded_cache_key(*group_tag, name);
        for spelling in [
            r"objects\weapons\rifle\assault_rifle",
            r"Objects\Weapons\Rifle\Assault_Rifle",
        ] {
            assert_eq!(
                folded_cache_key(u32::from_be_bytes(*b"weap"), spelling),
                canonical,
                "{spelling} folded to a different key"
            );
        }
        // The group is part of the identity: two classes can share a path.
        assert_ne!(
            folded_cache_key(u32::from_be_bytes(*b"hlmt"), name),
            canonical
        );
    }
}
