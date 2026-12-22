//! Background work: the messages workers send back to the UI thread
//! (`WorkerMessage`) and the payloads they carry, and the only ways Baboon
//! starts a background thread: `spawn_worker`, whose crash becomes a message
//! rather than a lost result, `spawn_background`, which answers nobody, and
//! `spawn_pass`, for long work that must stay behind everything else.
//! Applying the messages belongs to `jobs` and the features they name.

use std::sync::{Condvar, PoisonError};

use blam_render::main::load_pool::panic_detail;
use blam_tags::TagReadList;

use super::*;
use crate::app::compare::tag_compare::TagCompareGitUpdate;
use crate::app::documents::selection::OpenedTag;
use crate::app::editor::fields::string_editors::MenuAnswer;
use crate::app::editor::shader::grid_forms::GridForms;
use crate::app::kits::loading::PreparedCatalog;
use crate::app::mods::in_place::{InPlaceOverwrite, InPlaceOverwriteJob};
use crate::app::ui_kit::pace;
use crate::core::document::ContentStamp;
use crate::core::source::KitTagRow;
use crate::core::source::ce_audio::CeSoundBinding;
use crate::core::source::rows::lower_thread_priority;

/// Completed in-place Campaign Evolved duplicate, ready for UI-thread source
/// and document registration.
pub(in crate::app) struct ContainerDuplicateResult {
    pub(in crate::app) target_container: usize,
    /// The `.utoc` the duplicate was actually written into. Checked against the
    /// live source before the result is applied, so a workspace that reloaded
    /// onto different containers mid-write cannot adopt the wrong provenance.
    pub(in crate::app) target_utoc: PathBuf,
    pub(in crate::app) archive: Arc<blam_tags::iostore::IoStoreArchive>,
    pub(in crate::app) entry: TagEntry,
    pub(in crate::app) tag: TagFile,
    pub(in crate::app) row: KitTagRow,
    pub(in crate::app) package: String,
    pub(in crate::app) uasset_path: String,
    pub(in crate::app) ubulk_path: String,
    pub(in crate::app) target_label: String,
    pub(in crate::app) is_mod: bool,
    pub(in crate::app) backup: DuplicateBackupPaths,
    /// What to write into the duplicate ledger once the UI thread has accepted
    /// this result. Deletion is only ever offered for a copy recorded there.
    pub(in crate::app) record: CreatedTagRecord,
}

/// Completed in-place Campaign Evolved rename, ready for UI-thread rekeying.
///
/// Carries both halves of every path, because the UI thread has to *move* state
/// rather than insert it: three container indices are keyed by the old path and
/// the new one, and a rename that knew only where the tag ended up could not
/// remove where it had been.
pub(in crate::app) struct ContainerRenameResult {
    pub(in crate::app) old_key: String,
    pub(in crate::app) target_container: usize,
    pub(in crate::app) target_utoc: PathBuf,
    pub(in crate::app) archive: Arc<blam_tags::iostore::IoStoreArchive>,
    /// The tag at its new path, with the key the browser will address it by.
    pub(in crate::app) entry: TagEntry,
    pub(in crate::app) group_tag: u32,
    pub(in crate::app) old_package: String,
    pub(in crate::app) new_package: String,
    pub(in crate::app) new_uasset_path: String,
    pub(in crate::app) old_ubulk_path: String,
    pub(in crate::app) new_ubulk_path: String,
    pub(in crate::app) old_display: String,
    pub(in crate::app) target_label: String,
    pub(in crate::app) is_mod: bool,
    pub(in crate::app) backup: DuplicateBackupPaths,
    /// The ledger row for the tag's new home. Its origin is decided by
    /// `record_rename` from the row being replaced, not taken from here.
    pub(in crate::app) record: CreatedTagRecord,
    /// The document's content stamp when its unsaved edits were serialized
    /// into the rename, or `None` when the rename carried none. The editor is
    /// not locked while the write runs, so the document is marked saved only
    /// if it still has this stamp.
    pub(in crate::app) carried_stamp: Option<crate::core::document::ContentStamp>,
    /// The tag's bytes for the Export Mod stash, serialized on the worker,
    /// with the stamp of the document version they came from: the carried
    /// edits, or the open document when it had none. Taken by the finish
    /// when the document still has that stamp.
    pub(in crate::app) stash: Option<(crate::core::document::ContentStamp, Vec<u8>)>,
}

/// How a container rename ended. Both sides are boxed: each is hundreds of bytes,
/// and the worker message would otherwise be as large as the larger.
pub(in crate::app) type ContainerRenameOutcome = Result<Box<ContainerRenameResult>, Box<ContainerRenameFailure>>;

/// A container rename that did not finish.
pub(in crate::app) struct ContainerRenameFailure {
    pub(in crate::app) message: String,
    /// The write itself landed, and what failed was a step after it: the
    /// container really was rewritten, so its lease is released as committed
    /// and the user is told to reload rather than that nothing happened.
    pub(in crate::app) landed: bool,
    /// For a write that landed: the tag's old container path and its record
    /// at the new one, so the ledger follows the tag even though this
    /// workspace could not. The ledger compares paths ignoring case, so a
    /// path predicted from the package names addresses the same row as the
    /// container's own spelling.
    pub(in crate::app) moved: Option<(String, CreatedTagRecord)>,
}

impl ContainerRenameFailure {
    /// A failure before anything was written.
    pub(in crate::app) fn unwritten(message: impl Into<String>) -> Self {
        Self { message: message.into(), landed: false, moved: None }
    }

    /// A failure after the container was already rewritten.
    pub(in crate::app) fn after_write(message: impl Into<String>) -> Self {
        Self { message: message.into(), landed: true, moved: None }
    }

    /// The same failure, carrying where the tag moved for the ledger.
    pub(in crate::app) fn with_move(mut self, moved: Option<(String, CreatedTagRecord)>) -> Self {
        self.moved = moved;
        self
    }
}

/// Why an in-place container duplicate or delete failed, and whether its
/// write had already landed. A step after the write (reopening the
/// container, reading back the copy) can fail too, and then the container
/// really was rewritten: its lease is released as committed, so the Unreal
/// workspace stops reading the TOC from before it, and the user is told to
/// reload rather than that nothing changed.
pub(in crate::app) struct InPlaceWriteFailure {
    pub(in crate::app) message: String,
    pub(in crate::app) landed: bool,
    /// For a delete that landed: the tag that is gone, so its ledger row and
    /// browser entry go too although the container could not be reopened.
    pub(in crate::app) retired: Option<RetiredTag>,
}

/// A tag an in-place delete removed: its key and its ledger row's address.
pub(in crate::app) struct RetiredTag {
    pub(in crate::app) key: String,
    pub(in crate::app) target_utoc: PathBuf,
    pub(in crate::app) ubulk_path: String,
}

impl InPlaceWriteFailure {
    /// A failure before anything was written.
    pub(in crate::app) fn unwritten(message: impl Into<String>) -> Self {
        Self { message: message.into(), landed: false, retired: None }
    }

    /// A failure after the container was already rewritten.
    pub(in crate::app) fn after_write(message: impl Into<String>) -> Self {
        Self { message: message.into(), landed: true, retired: None }
    }

    /// The outcome the container write lease is released with.
    pub(in crate::app) fn outcome(failure: Option<&Self>) -> crate::app::mods::ContainerWriteOutcome {
        if failure.is_some_and(|failure| !failure.landed) {
            crate::app::mods::ContainerWriteOutcome::Unchanged
        } else {
            crate::app::mods::ContainerWriteOutcome::Committed
        }
    }
}

/// Completed in-place Campaign Evolved deletion, ready for UI-thread teardown.
pub(in crate::app) struct ContainerDeleteResult {
    pub(in crate::app) key: String,
    pub(in crate::app) target_container: usize,
    pub(in crate::app) target_utoc: PathBuf,
    pub(in crate::app) archive: Arc<blam_tags::iostore::IoStoreArchive>,
    pub(in crate::app) display_path: String,
    pub(in crate::app) group_tag: u32,
    pub(in crate::app) package: String,
    pub(in crate::app) ubulk_path: String,
    pub(in crate::app) target_label: String,
    pub(in crate::app) is_mod: bool,
    pub(in crate::app) backup: DuplicateBackupPaths,
}

/// Results and progress events delivered from background work to the UI thread.
///
/// Most kit-scoped variants carry a [`KitStamp`] identifying which kit the job
/// ran for and against which revision of it; handlers resolve the stamp and
/// drop the result if the kit has closed or its source was replaced, while
/// preserving receive order for current work. The rest carry a bare `kit:
/// KitId`, which only says the kit is still open: `SourceLoaded` (the load
/// reserves its kit), `TagLoaded` (which has its own epoch), and the Chimp,
/// mod export and review, Git Review, reference-jump, bitmap reimport and
/// poke results, so one of those from before a source reload in the same kit
/// still resolves.
pub(in crate::app) enum WorkerMessage {
    BrowserBulkFinished { stamp: KitStamp, result: Result<Box<crate::app::browser::bulk::BulkOutcome>, String> },
    /// Recompile's read of the scenarios beside a script tag: those that list
    /// the script at `script_key`.
    ScriptScenariosRead { stamp: KitStamp, script_key: String, result: Result<Vec<TagEntry>, String> },
    SourceLoaded {
        /// Which kit this load was started for.
        kit: KitId,
        result: Result<Box<LoadedSourceData>, String>,
        recent_path: Option<PathBuf>,
    },
    /// A game's scenario palette table, read from the definitions for a drag
    /// heading for Sapien. Not kit-scoped: the definitions are shared.
    /// `None` means the definition could not be read.
    ScenarioPalettesRead {
        game: GameId,
        palettes: Option<Vec<ScenarioPalette>>,
    },
    /// `mount` is the id of the mount that answered (see
    /// `ChimpState::mount_request`): a superseded mount's answer at the same
    /// generation must not be taken for the current one's.
    ChimpMounted {
        stamp: KitStamp,
        mount: u64,
        result: Result<Arc<blam_tags::iostore::world::World>, String>,
    },
    ChimpTypesIndexed {
        stamp: KitStamp,
        mount: u64,
        index: ChimpTypeIndex,
    },
    /// An Export Mod container built at the staging path of the export
    /// `request`, to be installed over its output on the UI thread. Applied
    /// even when `kit` has closed: the write lease and the staging files are
    /// settled either way.
    ModExportBuilt {
        kit: KitId,
        request: u64,
        result: Result<(), String>,
    },
    /// A Chimp mod container built and checked at `temporary`, to be
    /// installed over `output` on the UI thread.
    ChimpModBuilt {
        kit: KitId,
        output: PathBuf,
        temporary: PathBuf,
        written: Vec<ChimpWritten>,
        result: Result<(), String>,
    },
    /// Chimp packages written into their own source containers.
    ChimpSourcesOverwritten {
        kit: KitId,
        leases: Vec<ContainerLeaseId>,
        containers: usize,
        touched: bool,
        written: Vec<ChimpWritten>,
        result: Result<(), String>,
    },
    /// What a Compare window asked for: a page of the tag's Git history, or a
    /// comparison with any of its sources. `request` says which.
    TagCompareGit {
        request: u64,
        update: Result<TagCompareGitUpdate, String>,
    },
    /// A Git Review job's finished view; `request` says which job it was.
    GitReviewUpdated {
        kit: KitId,
        request: u64,
        view: Result<GitReviewView, String>,
    },
    /// `mount` is the mount the package was read from, matched instead of
    /// the generation: a tag created meanwhile does not change the world.
    ChimpPackageLoaded {
        stamp: KitStamp,
        mount: Option<u64>,
        package: String,
        result: Result<Box<(ChimpDocument, ChimpDocumentUi)>, String>,
    },
    /// A sweep for the packages that import `package`. There is no reverse
    /// index in the paks, so this reads every mounted header and cannot run on
    /// the UI thread.
    ChimpReferrersScanned {
        stamp: KitStamp,
        mount: Option<u64>,
        package: String,
        scan: Result<ChimpReferrerScan, String>,
    },
    TagLoaded {
        kit: KitId,
        epoch: u64,
        key: String,
        /// The tag, with what its page's shader grid needs of other tags.
        result: Result<Box<OpenedTag>, String>,
    },
    /// What the shader grid of the tag at `key` needs of other tags, read
    /// again after an edit named another template or option, or for a document
    /// that did not come through a load.
    GridFormsLoaded {
        stamp: KitStamp,
        key: String,
        forms: Box<GridForms>,
        /// What `forms` were made from.
        reads: TagReadList,
    },
    /// The entries of a string editor's menu that come from other tags.
    MenuBuilt {
        stamp: KitStamp,
        answer: Box<MenuAnswer>,
    },
    /// The recordings a Campaign Evolved `sound` tag plays; empty for one that
    /// has none, or whose packages could not be followed.
    CeSoundBound {
        stamp: KitStamp,
        key: String,
        binding: Arc<CeSoundBinding>,
    },
    /// Fix Dependencies of the tag at `key`: the tag with its references
    /// repaired and how many were, made from the document as it stood at
    /// `made_from`.
    DependenciesFixed {
        stamp: KitStamp,
        key: String,
        made_from: ContentStamp,
        result: Result<(Arc<TagFile>, usize), String>,
    },
    /// Import Scripts for the scenario at `key`: the scenario with its new
    /// scripts and what to say of them, made from the document as it stood at
    /// `made_from`.
    ImportScriptsFinished {
        stamp: KitStamp,
        key: String,
        made_from: ContentStamp,
        result: Result<(Arc<TagFile>, String), String>,
    },
    /// The open documents' files, read again after a tool run that may have
    /// rewritten them.
    ToolReloadRead(Result<crate::app::export::string_list_window::ToolReloadRead, String>),
    /// Open loose tags checked against their files on disk.
    OpenTagsChecked {
        kit: KitId,
        checks: Vec<OpenTagCheck>,
    },
    ExternalFilesChecked {
        kit: KitId,
        session: u64,
        result: Result<crate::app::documents::disk_changes::ExternalChanges, String>,
    },
    /// Where one unopened referrer points at the "References to" target, read
    /// and walked off the UI thread.
    RefJumpOccurrences {
        kit: KitId,
        index: usize,
        key: String,
        target: (u32, String),
        result: Result<Vec<RefOccurrence>, String>,
    },
    BitmapReimportFinished {
        /// The terminal run the reimport's tool ran as.
        run_id: u64,
        kit: KitId,
        key: String,
        result: Result<Box<TagFile>, String>,
    },
    /// A progress line from a running Blam! import: appended to the pane's
    /// log window, and (for Info lines) shown in its status bar as the
    /// current step.
    BlamImportProgress {
        stamp: KitStamp,
        kind: BlamLogKind,
        message: String,
    },
    /// A finished Blam! import: one outcome per pipeline the user ticked
    /// (label, then a summary or the reason it failed), plus every tag the
    /// worker wrote to disk, parsed back and ready to register.
    BlamImportFinished {
        stamp: KitStamp,
        outcomes: Vec<(String, Result<String, String>)>,
        created: Vec<(crate::core::source::TagEntry, TagFile)>,
    },
    /// A loose tag's copy written on a worker, for the kit it was made in.
    LooseDuplicateFinished {
        stamp: KitStamp,
        result: Result<Box<crate::app::tag_ops::duplicate::LooseDuplicate>, String>,
    },
    ContainerDuplicateFinished {
        stamp: KitStamp,
        /// The container write this job holds. Round-tripped through the worker
        /// so the completion handler can find the lease again on the UI thread
        /// and put back everything it took, on the failure path as well as the
        /// success one.
        lease: ContainerLeaseId,
        result: Result<Box<ContainerDuplicateResult>, InPlaceWriteFailure>,
    },
    ContainerRenameFinished {
        stamp: KitStamp,
        /// Round-tripped through the worker exactly as the duplicate's is, so
        /// the completion handler can put back everything the lease took on the
        /// failure path as well as the success one.
        lease: ContainerLeaseId,
        result: ContainerRenameOutcome,
    },
    /// Loose sound tags read on a worker for Extract Sounds: the request to
    /// queue, or the status saying why there is nothing to extract.
    SoundExtractBuilt {
        stamp: KitStamp,
        result: Result<crate::app::export::sound_extract::ExtractRequest, crate::app::Status>,
    },
    /// A reviewed tag's field differences, computed on a worker.
    ModReviewDiffed {
        kit: KitId,
        identity: String,
        /// The digest of the overlay the diff was computed from, so a result
        /// for bytes the review no longer holds is dropped.
        digest: [u8; 32],
        diff: Box<crate::app::mods::ModRowDiff>,
    },
    /// Whether reviewed overlays match the game's copies byte for byte,
    /// checked on a worker: `(identity, digest, matches)` for each, with the
    /// digest of the bytes checked, so an answer for bytes the review no
    /// longer holds is dropped.
    ModReviewShippedChecked {
        kit: KitId,
        results: Vec<(String, [u8; 32], bool)>,
    },
    /// A tag written into its own container on a worker.
    InPlaceOverwriteFinished {
        job: Box<InPlaceOverwriteJob>,
        lease: ContainerLeaseId,
        written: Box<InPlaceOverwrite>,
    },
    ContainerDeleteFinished {
        stamp: KitStamp,
        /// The container write this job holds, round-tripped like Duplicate's
        /// and Rename's so the handler can release it on every path.
        lease: ContainerLeaseId,
        result: Result<ContainerDeleteResult, InPlaceWriteFailure>,
    },
    /// Exporting a level is minutes of work over thousands of cells and
    /// hundreds of meshes, so it reports where it has got to rather than going
    /// quiet for a quarter of an hour.
    ChimpLevelProgress {
        kit: KitId,
        /// The [`ChimpLevelJob`](crate::app::chimp::ChimpLevelJob) id, so a
        /// superseded export's progress cannot move the current one's bar.
        job: u64,
        phase: ChimpLevelPhase,
        done: usize,
        total: usize,
    },
    /// Bulk extraction of a container set's shipped tags is tens of thousands
    /// of reads and writes, so it says where it has got to. Stamped rather than
    /// carrying a bare kit id: the job outlives a source reload, and progress
    /// for containers that are no longer mounted should be dropped, not drawn.
    ContainerDumpProgress {
        stamp: KitStamp,
        done: usize,
        total: usize,
    },
    ContainerDumpFinished {
        stamp: KitStamp,
        result: Result<ContainerDumpReport, String>,
    },
    ExportFinished(Result<String, String>),
    /// A Chimp export that held `kit`'s mounted world finished. Reported as
    /// `ExportFinished` is, and also ends the kit's count of such exports.
    ChimpExportFinished {
        kit: KitId,
        result: Result<String, String>,
    },
    /// A Chimp level export finished. Separate from `ExportFinished` because
    /// only this one may end `chimp_level_job`, and only the job it names.
    ChimpLevelExportFinished {
        job: u64,
        result: Result<String, String>,
    },
    PokePreflightFinished {
        kit: KitId,
        key: String,
        /// The number of the preflight this answers, matched against the dialog.
        preflight: u64,
        result: Result<PokePlan, String>,
    },
    PokeWriteFinished {
        kit: KitId,
        key: String,
        result: Result<(LastPoke, PokeReport), String>,
    },
    PokeDirectFinished {
        kit: KitId,
        key: String,
        result: Result<Option<(LastPoke, PokeReport)>, String>,
    },
    PokeUndoFinished {
        result: Result<PokeReport, String>,
        /// The record an undo that crashed was given, returned so the undo
        /// can be offered again. `None` whenever the undo ran to an answer.
        unapplied: Option<LastPoke>,
    },
    /// A loose save written on a worker (Ctrl+S), routed to its kit.
    LooseSaveFinished {
        kit: KitId,
        key: String,
        save: Box<crate::app::documents::saving::LooseSave>,
        result: Result<crate::app::documents::saving::LooseWritten, String>,
    },
    /// A new override container (a new Campaign Evolved tag's Save, or a
    /// rename's export) built on a worker, to be swapped over `output`.
    NewContainerWritten {
        purpose: crate::app::mods::in_place::NewContainerPurpose,
        output: PathBuf,
        lease: ContainerLeaseId,
        staging: PathBuf,
        built: Result<(), String>,
    },
    /// A Save As copy written on a worker, routed to its kit.
    SaveAsFinished {
        kit: KitId,
        key: String,
        output: PathBuf,
        result: Result<crate::app::documents::saving::LooseWritten, String>,
    },
    /// An autosave serialized, hashed and (if anything moved) written on a
    /// worker; see `Baboon::handle_campaign_project_captured`.
    CampaignProjectCaptured {
        revision: u64,
        path: PathBuf,
        captured: Box<crate::app::mods::project::CapturedAutosave>,
    },
    CampaignProjectSaved {
        revision: u64,
        path: PathBuf,
        fingerprint: Vec<u8>,
        result: Result<(), String>,
    },
    FolderRefactorProgress(FolderRefactorProgress),
    FolderMergeReview(crate::app::tag_ops::folder_merge_review::MergeReview),
    /// Stamped because the finish rewrites its kit's whole browser tree and
    /// drops that kit's open documents: unrouted, a refactor that outlived a
    /// workspace switch applied all of that to whichever kit was focused.
    FolderRefactorFinished {
        stamp: KitStamp,
        result: Result<FolderRefactorFinished, String>,
    },
    FolderDeleteFinished {
        stamp: KitStamp,
        result: Result<crate::app::tag_ops::folder_delete::DeletedFolder, String>,
    },
    FolderConversionProgress(FolderConversionProgress),
    /// The same shape, for the import that reads a monolithic cache. Kept apart
    /// from the pair above because the two have separate windows and nothing
    /// stops both running — one stream feeding both would put a cache run's
    /// numbers in the Import Tags progress bar.
    CacheImportProgress(FolderConversionProgress),
    /// Stamped, unlike its loose-folder twin: this run writes into a *different*
    /// workspace from the one it reads, over minutes, and the destination can be
    /// closed or reloaded while it works.
    CacheImportFinished {
        stamp: KitStamp,
        result: Result<FolderConversionReport, String>,
    },
    /// Which of the tags an import would write are already in the destination
    /// kit. Off the UI thread because answering it is one `exists` per tag and
    /// the whole cache is a hundred thousand of them.
    CacheImportConflicts {
        stamp: KitStamp,
        conflicts: Result<Vec<OutsideReference>, String>,
    },
    /// What an Import Tags source path turned out to be. Carries the input it
    /// was measured from, because the walk can outlast the user's typing and a
    /// result for a path they have since changed has to be dropped, not shown.
    ImportSourceResolved {
        input: String,
        result: Result<ImportSourceFacts, String>,
    },
    /// The picked file parsed and classified for Import Tag.
    ImportTagRead {
        kit: KitId,
        result: Result<Box<crate::app::import::single_tag::ReadImportTag>, crate::app::Status>,
    },
    /// What a same-game import's tags meet in the kit, for the source and
    /// destination in `key`; dropped if the window has moved on from them.
    CopyImportChecked {
        key: crate::app::import::CopyKey,
        result: Result<crate::app::import::CopyCheck, String>,
    },
    /// Port Tags converted another game's tags into a staging folder, for
    /// the source and game in `key`; dropped if the window has moved on.
    ConversionStaged {
        key: crate::app::import::StageKey,
        result: Result<crate::app::import::Staged, String>,
    },
    /// Include These converted the tags a staged conversion references.
    ConversionIncluded {
        key: crate::app::import::StageKey,
        result: Result<crate::app::import::Included, String>,
    },
    /// Fix Dependencies of Ported Tags finished.
    PortedDependenciesFixed(crate::app::import::PortedFix),
    /// A same-game import finished, or failed and was rolled back.
    CopyImportFinished(Result<crate::app::import::CopyImportDone, String>),
    /// Undo Import finished: the writes it left, or the failure with the
    /// import handed back when it can be tried again.
    ImportUndone(Result<crate::app::import::UndoneImport, (String, Option<Box<crate::app::import::ImportUndo>>)>),
    /// Full recursive entry scan finished for a loose-folder source: the
    /// entries, with the tree and the lists the browser makes of them.
    AllEntriesScanned {
        stamp: KitStamp,
        result: Result<Box<PreparedCatalog>, String>,
    },
    /// Full recursive entry scan progress for a loose-folder source.
    EntryIndexScanProgress {
        stamp: KitStamp,
        processed: usize,
        total: usize,
        matched: usize,
    },
    /// Reverse-dependency reference index progress.
    ReferenceIndexProgress {
        stamp: KitStamp,
        processed: usize,
        total: usize,
    },
    /// Incremental metadata-backed index refresh finished for a loose-folder source.
    EntryIndexRefreshed {
        stamp: KitStamp,
        source_session: u64,
        result: Result<Box<crate::app::kits::loading::PreparedEntryIndexRefresh>, String>,
    },
    /// Entry index cache save finished after a full scan or incremental refresh.
    EntryIndexSaved {
        stamp: KitStamp,
        path: std::path::PathBuf,
        result: Result<(), String>,
    },
    /// One line of streamed terminal output.
    TerminalLine(String),
    /// One line of a terminal run's output, stamped with the run it came from
    /// so a stopped run's last lines are not shown under the next one.
    TerminalRunLine {
        run_id: u64,
        line: String,
    },
    /// Non-fatal terminal log failure.
    TerminalLogError(String),
    /// Terminal process finished.
    TerminalDone {
        run_id: u64,
    },
    /// GitHub release lookup finished. `silent` marks the automatic check made
    /// at startup, which stays quiet unless it actually found an update.
    UpdateCheckFinished {
        silent: bool,
        /// The channel the check asked about, so a result that lands after
        /// the channel changed can be recognised and dropped.
        channel: UpdateChannel,
        result: Result<UpdateCheckResult, String>,
    },
    /// Background field-value search finished; the stamp discards results for
    /// a kit that has since closed or reloaded.
    FieldValueSearchFinished {
        stamp: KitStamp,
        /// When the search started, from `next_query_request`, so results
        /// overtaken by a newer query in the results window are dropped.
        request: u64,
        query: String,
        result: Result<FieldValueSearch, String>,
    },
    /// What a pass over a kit's tags has read since its last message, by entry
    /// key, and how many it could not read. `done`: the pass has ended.
    RowsRead {
        stamp: KitStamp,
        rows: Vec<(String, KitTagRow)>,
        unreadable: usize,
        done: bool,
    },
    /// Progress from an exact all-tag Find scan.
    FindAllProgress {
        stamp: KitStamp,
        request_id: u64,
        processed: usize,
        total: usize,
    },
    /// The worker half of a Find run over open documents, by the run's
    /// hand-off id and results key.
    FindRunFinished {
        kit: KitId,
        id: u64,
        key: crate::app::search::FindResultsKey,
        occurrences: Vec<FindOccurrence>,
        capped: bool,
    },
    /// Exact closed-document occurrences from an all-tag Find scan.
    FindAllFinished {
        stamp: KitStamp,
        request_id: u64,
        occurrences: Vec<FindOccurrence>,
        unreadable: usize,
        /// Why the search stopped early: its worker crashed, so the closed
        /// tags it had not reached were never searched.
        error: Option<String>,
    },
    /// A whole-source listing from the Tools menu, read off the UI thread.
    SourceListingReady {
        stamp: KitStamp,
        /// The waiting results window's request, so an answer overtaken by a
        /// newer query is dropped rather than replacing it.
        request: u64,
        results: TagQueryResults,
    },
    /// Background reverse-dependency index build finished; the stamp guards
    /// against staleness after a source reload.
    ReverseDependenciesBuilt {
        stamp: KitStamp,
        index: TagDependencies,
        /// Tags left out because the thread reading them crashed. Non-zero
        /// means the index is incomplete, so it is used but not saved.
        missing: usize,
    },
}

/// One tag whose field values matched a field-value search, with the first
/// matching `field path = value` to show as an annotation.
pub(in crate::app) struct FieldValueMatch {
    pub(in crate::app) entry: TagEntry,
    pub(in crate::app) label: String,
}

/// What a live field-value search found, and how many tags it could not read
/// (its "none found" holds only for the rest).
pub(in crate::app) struct FieldValueSearch {
    pub(in crate::app) matches: Vec<FieldValueMatch>,
    pub(in crate::app) unreadable: usize,
}

/// What a folder-operation lock is for: its title, icon and the line under
/// its progress bar follow from it, not from its label's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum LockKind {
    /// A folder or selection being moved, copied, renamed, merged or deleted;
    /// titled by its label.
    Folder,
    /// One tag being moved.
    Move,
    /// One tag being renamed.
    Rename,
    /// A bulk delete finding its referrers before it asks; nothing is
    /// deleted yet.
    DeleteReview,
    /// Tags being ported in, which Cancel takes back out.
    Port,
    /// A port being undone.
    UndoPort,
}

pub(in crate::app) struct FolderRefactorProgress {
    pub(in crate::app) kind: LockKind,
    pub(in crate::app) label: String,
    pub(in crate::app) phase: String,
    pub(in crate::app) progress: Option<f32>,
}

pub(in crate::app) struct FolderRefactorFinished {
    pub(in crate::app) status: String,
    pub(in crate::app) lines: Vec<String>,
    pub(in crate::app) tree: TagTree,
    pub(in crate::app) all_entries: Vec<TagEntry>,
    pub(in crate::app) reverse_dependencies: Option<TagDependencies>,
    pub(in crate::app) old_to_new_keys: HashMap<String, String>,
    /// Every file the job wrote or took away, at the version it has now.
    pub(in crate::app) changes: Vec<crate::app::documents::changes::ChangedTag>,
    pub(in crate::app) moved: bool,
    /// For a folder that moved (rename or move, not copy), its old and new
    /// paths relative to the tags root, so what is keyed by folder rather than
    /// by tag (favorite folders) can follow it.
    pub(in crate::app) moved_folder: Option<(PathBuf, PathBuf)>,
    pub(in crate::app) moved_folders: Vec<(PathBuf,PathBuf)>,
}

/// What the folder-refactor lock shows: the latest progress message, kept
/// as it came rather than copied field by field into a twin struct.
pub(in crate::app) type FolderRefactorUiState = FolderRefactorProgress;

#[derive(Clone, Debug)]
pub(in crate::app) struct FolderConversionProgress {
    /// Which run sent it (`import::conversion::run_id` of its cancel flag),
    /// so a message a superseded run had already queued is not drawn over
    /// the current run's.
    pub(in crate::app) run: usize,
    pub(in crate::app) phase: String,
    pub(in crate::app) current: String,
    pub(in crate::app) processed: usize,
    pub(in crate::app) total: usize,
    pub(in crate::app) converted: usize,
    pub(in crate::app) failed: usize,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct UpdateCheckResult {
    pub(in crate::app) channel: UpdateChannel,
    pub(in crate::app) latest_tag: String,
    pub(in crate::app) release_url: String,
    /// The release's `target_commitish`. The only thing that distinguishes one
    /// development build from the next, since they share the `dev` tag.
    pub(in crate::app) commit: String,
}

impl UpdateCheckResult {
    /// A short, human-sized name for this release: the tag for a stable
    /// release, the abbreviated commit for a development build.
    pub(in crate::app) fn short_name(&self) -> String {
        match self.channel {
            UpdateChannel::Stable => self.latest_tag.clone(),
            UpdateChannel::Development => short_commit(&self.commit),
        }
    }
}

/// Abbreviates a commit hash for display, leaving anything that is not one
/// (an empty string, a branch name) alone.
pub(in crate::app) fn short_commit(commit: &str) -> String {
    let (hash, dirty) = match commit.strip_suffix("-dirty") {
        Some(hash) => (hash, "-dirty"),
        None => (commit, ""),
    };
    let short = hash.get(..7).unwrap_or(hash);
    format!("{short}{dirty}")
}

#[derive(Clone, Debug)]
pub(in crate::app) struct EntryIndexProgressState {
    pub(in crate::app) label: String,
    pub(in crate::app) processed: usize,
    pub(in crate::app) total: usize,
    pub(in crate::app) matched: usize,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct ReferenceIndexProgressState {
    pub(in crate::app) label: String,
    pub(in crate::app) processed: usize,
    pub(in crate::app) total: usize,
}

/// How far through its total a count is, 0 before the total is known.
fn progress_fraction(processed: usize, total: usize) -> f32 {
    if total == 0 {
        0.0
    } else {
        processed as f32 / total as f32
    }
}

impl EntryIndexProgressState {
    /// The bar's fill.
    pub(in crate::app) fn fraction(&self) -> f32 {
        progress_fraction(self.processed, self.total)
    }

    /// The bar's text: files and tags so far, or that files are still being
    /// found.
    pub(in crate::app) fn text(&self) -> String {
        if self.total == 0 {
            "Discovering files...".to_owned()
        } else {
            format!("{} / {} files, {} tags", self.processed, self.total, self.matched)
        }
    }
}

impl ReferenceIndexProgressState {
    /// The bar's fill.
    pub(in crate::app) fn fraction(&self) -> f32 {
        progress_fraction(self.processed, self.total)
    }

    /// The bar's text: tags read so far.
    pub(in crate::app) fn text(&self) -> String {
        format!("{} / {} tags", self.processed, self.total)
    }
}

/// A bulk container extraction in flight, and how far along it is.
///
/// Only one runs at a time across the whole application: it saturates the disk,
/// and two of them would each report half a bar while taking twice as long.
pub(in crate::app) struct ContainerDumpJob {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) output: PathBuf,
    pub(in crate::app) done: usize,
    pub(in crate::app) total: usize,
    pub(in crate::app) started: std::time::Instant,
    /// Set from the UI thread by the Cancel button; the workers check it between
    /// tags, so a run stops within one tag rather than at the next file boundary
    /// of a job that has minutes left.
    pub(in crate::app) cancel: Arc<AtomicBool>,
}

impl ContainerDumpJob {
    pub(in crate::app) fn fraction(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (self.done as f32 / self.total as f32).clamp(0.0, 1.0)
    }

    /// How much longer this looks like taking, or `None` until there is enough
    /// of it done to say anything honest.
    pub(in crate::app) fn remaining(&self) -> Option<std::time::Duration> {
        if self.done == 0 || self.done >= self.total {
            return None;
        }
        let elapsed = self.started.elapsed().as_secs_f64();
        // A first few tags are not a rate. Guessing from them produces a number
        // that swings by minutes and teaches the user to ignore it.
        if elapsed < 1.5 {
            return None;
        }
        let each = elapsed / self.done as f64;
        Some(std::time::Duration::from_secs_f64(
            each * (self.total - self.done) as f64,
        ))
    }
}

/// Run `job` on a worker thread and send the message it returns, then wake
/// the UI.
///
/// If `job` panics, `on_panic` builds the message instead, from the panic's
/// text. Most workers were plain `thread::spawn`s: a panic there sent
/// nothing, so whatever the UI had marked as in flight (a loading tag, a
/// running search, a container write) stayed that way for the session.
/// Going through this, every job answers.
///
/// Any channel will do: most jobs answer on the app's [`WorkerMessage`]
/// channel, and the audio player and bitmap previews on their own.
pub(in crate::app) fn spawn_worker<M, J, P>(
    tx: &std::sync::mpsc::Sender<M>,
    ctx: &egui::Context,
    job: J,
    on_panic: P,
) where
    M: Send + 'static,
    J: FnOnce() -> M + Send + 'static,
    P: FnOnce(String) -> M + Send + 'static,
{
    let (tx, ctx) = (tx.clone(), ctx.clone());
    #[cfg(test)]
    let inject_panic = INJECT_WORKER_PANICS.with(std::cell::Cell::get);
    #[cfg(test)]
    WORKERS_SPAWNED.with(|spawned| spawned.set(spawned.get() + 1));
    std::thread::spawn(move || {
        let message = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            #[cfg(test)]
            if inject_panic {
                panic!("injected by a test");
            }
            job()
        }))
        .unwrap_or_else(|panic| on_panic(panic_text(panic.as_ref())));
        let _ = tx.send(message);
        pace::answer(&ctx);
    });
}

impl crate::app::Baboon {
    /// [`spawn_worker`] on the app's own channel and context.
    pub(in crate::app) fn spawn_job<J, P>(&self, job: J, on_panic: P)
    where
        J: FnOnce() -> WorkerMessage + Send + 'static,
        P: FnOnce(String) -> WorkerMessage + Send + 'static,
    {
        spawn_worker(&self.tx, &self.egui_ctx, job, on_panic);
    }
}

/// Run `job` on a worker thread when nothing waits for an answer: saving a
/// cache in the background, say. A panic is logged with `what` rather than
/// lost, and never reaches the UI thread.
pub(in crate::app) fn spawn_background(what: &'static str, job: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        if let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)) {
            eprintln!("{what} failed: {}", panic_text(panic.as_ref()));
        }
    });
}

/// Run `job` where nobody waits for it this second: the rows of a kit's tags,
/// an index, pictures of rows scrolled past. Its thread stands behind
/// everything the user waits for, and waits for its turn while the passes
/// already running leave only two of the machine's threads free, for the frame
/// and for the page being loaded.
///
/// `stop` is what `job` looks at to end early. A job stopped before its turn
/// came is run all the same, so whatever it does when it ends happens. A panic
/// is logged with `what`.
pub(in crate::app) fn spawn_pass(what: &'static str, stop: Arc<AtomicBool>, job: impl FnOnce(&AtomicBool) + Send + 'static) {
    static TURNS: PassTurns = PassTurns::new();
    let most = std::thread::available_parallelism().map_or(1, |threads| threads.get().saturating_sub(2).max(1));
    spawn_background(what, move || {
        lower_thread_priority();
        let _turn = TURNS.wait(most);
        job(&stop);
    });
}

/// How many passes run, for the next one to wait for its turn.
struct PassTurns {
    running: Mutex<usize>,
    ended: Condvar,
}

/// One running pass, until it is dropped: a pass that panics ends its turn too.
struct PassTurn<'a>(&'a PassTurns);

impl PassTurns {
    const fn new() -> Self {
        Self { running: Mutex::new(0), ended: Condvar::new() }
    }

    /// Wait until fewer than `most` passes run, and count as one of them.
    fn wait(&self, most: usize) -> PassTurn<'_> {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let mut running = self.ended.wait_while(running, |running| *running >= most).unwrap_or_else(PoisonError::into_inner);
        *running += 1;
        PassTurn(self)
    }
}

impl Drop for PassTurn<'_> {
    fn drop(&mut self) {
        *self.0.running.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        self.0.ended.notify_one();
    }
}

/// Starts `command` and lets it run on its own: a tool, a file opened in its
/// default app, a folder shown in the file manager. Returns its process id.
///
/// Dropping a `Child` does not reap it, so on Unix every such process that
/// exited stayed a zombie until Baboon quit (`open` and `xdg-open` exit at
/// once). A background job waits for it instead. On Windows nothing lingers
/// once the handle is closed, so the child is simply dropped there.
pub(in crate::app) fn spawn_detached(command: &mut std::process::Command) -> std::io::Result<u32> {
    let child = command.spawn()?;
    let id = child.id();
    #[cfg(unix)]
    {
        let mut child = child;
        spawn_background("reaping a detached process", move || {
            let _ = child.wait();
        });
    }
    #[cfg(not(unix))]
    drop(child);
    Ok(id)
}

#[cfg(test)]
thread_local! {
    /// Set by [`with_panicking_workers`] on the thread that spawns the jobs.
    static INJECT_WORKER_PANICS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    /// How many [`spawn_worker`] jobs the calling thread has started.
    static WORKERS_SPAWNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many [`spawn_worker`] jobs this thread has started so far. A test
/// compares it across a dispatch to learn whether the dispatch started one,
/// rather than waiting a moment for an answer, which a slow machine misses
/// and a late answer from an earlier job fakes.
#[cfg(test)]
pub(in crate::app) fn workers_spawned_on_this_thread() -> usize {
    WORKERS_SPAWNED.with(std::cell::Cell::get)
}

/// Run `f` with every [`spawn_worker`] job it starts panicking before it does
/// any work, to prove the panic still settles what the UI marked in flight.
/// Scoped to the calling thread, so tests running alongside are unaffected.
#[cfg(test)]
pub(in crate::app) fn with_panicking_workers<T>(f: impl FnOnce() -> T) -> T {
    INJECT_WORKER_PANICS.with(|inject| inject.set(true));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    INJECT_WORKER_PANICS.with(|inject| inject.set(false));
    result.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// Wait for the next worker message and apply it, then whatever else is
/// already queued, in arrival order, as a frame would.
///
/// It used to put the message it waited for back on the channel and drain the
/// channel, which applied anything already queued *before* it: a Chimp mount
/// result could land after its own type index and leave the workspace stuck
/// "indexing package types".
#[cfg(test)]
pub(in crate::app) fn apply_next_worker_message(app: &mut crate::app::Baboon) -> bool {
    let ctx = egui::Context::default();
    if !apply_one_worker_message_at(app, &ctx) {
        return false;
    }
    app.process_worker_messages(&ctx);
    true
}

/// Wait for the next worker message and apply only it, for a test that
/// checks what that one result did before the work it starts can answer.
#[cfg(test)]
pub(in crate::app) fn apply_one_worker_message(app: &mut crate::app::Baboon) -> bool {
    apply_one_worker_message_at(app, &egui::Context::default())
}

#[cfg(test)]
fn apply_one_worker_message_at(app: &mut crate::app::Baboon, ctx: &egui::Context) -> bool {
    let Some(message) = app.next_message.take().or_else(|| {
        app.rx.recv_timeout(std::time::Duration::from_secs(10)).ok()
    }) else {
        return false;
    };
    app.apply_worker_message(message, ctx);
    true
}

/// [`spawn_worker`] for the exports and extractions that report through
/// `ExportFinished`. On bare threads, one that panicked sent nothing and
/// left the status line on "Extracting ..." for good; a panic is now
/// reported as the export failing.
pub(in crate::app) fn spawn_export<J>(
    tx: &std::sync::mpsc::Sender<WorkerMessage>,
    ctx: &egui::Context,
    job: J,
) where
    J: FnOnce() -> Result<String, String> + Send + 'static,
{
    spawn_worker(
        tx,
        ctx,
        move || WorkerMessage::ExportFinished(job()),
        |error| WorkerMessage::ExportFinished(Err(format!("The export failed: {error}"))),
    );
}

/// A panic payload as text, for a message saying the job crashed.
pub(in crate::app) fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    format!("the worker crashed: {}", panic_detail(panic))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A detached process is waited for, so once it exits nothing of it is
    /// left in the process table. `kill(pid, 0)` still finds a zombie; it
    /// answers "no such process" only once the zombie was reaped.
    #[cfg(unix)]
    #[test]
    fn a_detached_process_is_reaped_once_it_exits() {
        let mut command = std::process::Command::new("true");
        let pid = spawn_detached(&mut command).expect("start true");
        let pid = i32::try_from(pid).expect("pid in range");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let gone = unsafe { libc::kill(pid, 0) } == -1
                && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
            if gone {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "the exited process was never reaped");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    use std::time::Duration;

    /// The status bar and the indexing notice draw the same progress from
    /// these, and a total not yet known is an empty bar, not a division by 0.
    #[test]
    fn index_progress_reads_the_same_everywhere() {
        let entries = |processed, total| EntryIndexProgressState {
            label: String::new(),
            processed,
            total,
            matched: 7,
        };
        assert_eq!(entries(0, 0).fraction(), 0.0);
        assert_eq!(entries(0, 0).text(), "Discovering files...");
        assert_eq!(entries(5, 20).fraction(), 0.25);
        assert_eq!(entries(5, 20).text(), "5 / 20 files, 7 tags");
        let references = |processed, total| ReferenceIndexProgressState {
            label: String::new(),
            processed,
            total,
        };
        assert_eq!(references(3, 0).fraction(), 0.0);
        assert_eq!(references(3, 4).fraction(), 0.75);
        assert_eq!(references(3, 4).text(), "3 / 4 tags");
    }

    /// No more passes run at once than there are turns, every one gets its
    /// turn, and one that panics gives its turn back.
    #[test]
    fn passes_take_turns() {
        let turns = PassTurns::new();
        let (running, most_seen, ran) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
        std::thread::scope(|scope| {
            for at in 0..12 {
                let (turns, running, most_seen, ran) = (&turns, &running, &most_seen, &ran);
                scope.spawn(move || {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let _turn = turns.wait(2);
                        most_seen.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                        std::thread::yield_now();
                        running.fetch_sub(1, Ordering::SeqCst);
                        ran.fetch_add(1, Ordering::SeqCst);
                        assert!(at % 3 != 0, "a pass that dies");
                    }));
                });
            }
        });
        assert_eq!(ran.load(Ordering::SeqCst), 12);
        assert!(most_seen.load(Ordering::SeqCst) <= 2);
    }

    /// Every export and extraction reports through `ExportFinished`, and the
    /// status line says "Extracting ..." until it does. Each ran on a bare
    /// thread, so one that panicked left that status up for good.
    #[test]
    fn an_export_that_panics_still_reports_and_replaces_its_status() {
        let mut app = crate::app::Baboon::for_test();
        let ctx = egui::Context::default();
        app.model.info("Extracting bitmap objects/rock");
        with_panicking_workers(|| {
            spawn_export(&app.tx, &ctx, || Ok("Extracted objects/rock".to_owned()))
        });
        assert!(apply_next_worker_message(&mut app), "the export answered");
        assert!(app.model.status.text().starts_with("The export failed"), "{}", app.model.status);

        // And one that runs reports its own result.
        spawn_export(&app.tx, &ctx, || Ok("Extracted objects/rock".to_owned()));
        assert!(apply_next_worker_message(&mut app));
        assert_eq!(app.model.status, "Extracted objects/rock");
    }

    /// The test helper applies results in the order they arrived. It used to
    /// put the message it waited for back on the channel, behind anything
    /// already queued, so two queued results were applied in reverse.
    #[test]
    fn the_test_helper_applies_results_in_arrival_order() {
        let mut app = crate::app::Baboon::for_test();
        app.tx.send(WorkerMessage::ExportFinished(Ok("first".to_owned()))).unwrap();
        app.tx.send(WorkerMessage::ExportFinished(Ok("second".to_owned()))).unwrap();
        assert!(apply_next_worker_message(&mut app));
        assert_eq!(app.model.status, "second", "the later result is applied last");
    }

    /// Every export reports through `spawn_export`, not a hand-rolled send
    /// from a thread of its own, which is what let a panic skip the report.
    #[test]
    fn exports_report_only_through_spawn_export() {
        let sources = crate::app::source_scan::app_product_sources();
        for (file, text) in &sources {
            assert!(
                !text.contains("send(WorkerMessage::ExportFinished("),
                "{file} sends ExportFinished itself"
            );
        }
        let callers = sources.iter().filter(|(_, text)| text.contains("spawn_export(")).count();
        assert!(callers >= 2, "spawn_export found in {callers} files; the scan is not looking");
    }

    /// A worker that panics still answers, so whatever the UI marked as in
    /// flight is settled. A plain `thread::spawn` sent nothing.
    #[test]
    fn a_panicking_worker_still_sends_its_message() {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = egui::Context::default();
        spawn_worker(
            &tx,
            &ctx,
            || panic!("decoder fell over"),
            |error| WorkerMessage::TagLoaded {
                kit: KitId(0),
                epoch: 0,
                key: "k".to_owned(),
                result: Err(error),
            },
        );
        spawn_worker(
            &tx,
            &ctx,
            || WorkerMessage::TagLoaded {
                kit: KitId(0),
                epoch: 0,
                key: "fine".to_owned(),
                result: Err("not a panic".to_owned()),
            },
            |_| unreachable!(),
        );

        let mut results = Vec::new();
        for _ in 0..2 {
            let Ok(WorkerMessage::TagLoaded { key, result, .. }) =
                rx.recv_timeout(Duration::from_secs(10))
            else {
                panic!("a worker did not answer");
            };
            results.push((key, result.err().expect("neither read a tag")));
        }
        results.sort();
        assert_eq!(results[0], ("fine".to_owned(), "not a panic".to_owned()));
        assert_eq!(results[1].0, "k");
        assert!(
            results[1].1.contains("decoder fell over"),
            "{}",
            results[1].1
        );
    }

    /// Every background job runs through `spawn_worker` or `spawn_background`,
    /// which catch a panic. A bare `thread::spawn` that panicked sent nothing, and
    /// whatever the UI had marked in flight stayed that way for the session.
    #[test]
    fn background_work_starts_only_through_the_panic_safe_spawns() {
        let sources = crate::app::source_scan::app_product_sources();
        let bare: Vec<&str> = sources
            .iter()
            .filter(|(file, text)| file != "shell/worker.rs" && text.contains("thread::spawn("))
            .map(|(file, _)| file.as_str())
            .collect();
        assert!(bare.is_empty(), "bare thread::spawn in {bare:?}");
        let routed: usize = sources
            .iter()
            .map(|(_, text)| text.matches("spawn_worker(").count() + text.matches("spawn_job(").count())
            .sum();
        assert!(routed >= 40, "only {routed} spawns found; the scan is not looking");
    }
}
