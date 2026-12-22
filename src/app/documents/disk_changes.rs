//! Noticing that an open tag's file changed on disk outside Baboon: Explorer,
//! Tool's bitmap monitoring, another editor. Each open document remembers its
//! file as it was read or saved ([`TagFileStamp`]); when Baboon's window regains
//! focus the open loose tags are checked against it off the UI thread. A tag
//! with no unsaved edits is read again; one with edits gets a banner asking
//! whether to reload it or keep the edits. A tag whose file is gone stays
//! open, marked missing, until it is saved back or closed.
//!
//! A loose kit also watches its folder ([`FolderWatch`]), so a change is
//! noticed moments after it lands rather than at the next focus change; the
//! focus check stays as the fallback for a watch that could not start.
//! Windows can stop a watch after an error without saying so, so a watch is
//! only trusted while it is heard from ([`TRUSTED_WATCH`]), and one that
//! missed a change the timed browser refresh found is started again.
//!
//! Every other tag that changed, open or not, is told to whoever made
//! something from it ([`Baboon::queue_changes`]). Its content decides, not the
//! file's time: a file that was only touched, or checked out again as it was,
//! is the same version to who read it. What the OS did not report (it dropped
//! events, or there was no watch it can be trusted for) is found by comparing:
//! the kit's index, the tags the open pages were made from, and the files
//! beside the tags folder that tags are drawn with (shader source, fonts).
//! Halo CE's Sapien reloads no changed tag and the later ones do; here every
//! game's kit does.

use super::*;
use crate::app::audio::scene;
use crate::app::documents::changes::ChangedTag;
use crate::app::documents::selection::kit_reader;
use crate::app::shell::spawn_background;
use crate::app::ui_kit::pace;
use crate::core::document::ContentStamp;
use crate::core::source::store;
use crate::core::source::watch::{Burst, file_key};
use blam_sim::tag_files::TagKit;
use blam_sim::tag_files::kit_files::kit_file;
use blam_tags::tag_file_backends::tag_files_scan::{is_hidden_folder, is_probed_file};
use blam_tags::{ChangeCause, ChangedParts, TagChange, TagKey, TagReadList, TagVersion};
use std::collections::{BTreeMap, BTreeSet};

/// How long a folder watch is trusted after it last reported anything. A
/// quieter one may have stopped, so the browser goes back to the 30-second
/// refresh and a focus change compares the open pages with the disk too.
pub(in crate::app) const TRUSTED_WATCH: std::time::Duration = std::time::Duration::from_secs(300);

/// The folders beside a kit's tags folder with files that tags are drawn with
/// and that are no tags: Halo CE's shader source, Halo 2's rasterizer shaders
/// and fonts, the later games' font packages.
const KIT_FILE_FOLDERS: [&[&str]; 4] = [&["shaders"], &["rasterizer"], &["h2_fonts"], &["maps", "fonts"]];

/// How many bytes one look at the disk reads to know the changed files by
/// their content. A checkout that writes more leaves the rest known by size
/// and time, which only costs their readers a second look.
const HASHED_BYTES: u64 = 256 << 20;

/// One open tag's file, checked against the stamp it had when the check began.
pub(in crate::app) struct OpenTagCheck {
    pub(in crate::app) key: String,
    pub(in crate::app) checked: TagFileStamp,
    pub(in crate::app) result: TagFileCheck,
    session: u64,
    document: u64,
    request: u64,
}

/// What a look at a kit's disk found.
#[derive(Default)]
pub(in crate::app) struct ExternalChanges {
    /// Something in the tags folder changed that Baboon did not write itself.
    tags_touched: bool,
    /// Each changed tag and kit file once, with its version now.
    changed: Vec<ChangedTag>,
    /// The kit files as they are now, if they were looked at.
    kit_files: Option<KitFiles>,
}

/// Each file in a kit's [`KIT_FILE_FOLDERS`], by its path under the kit
/// folder, as it was when last looked at.
type KitFiles = BTreeMap<PathBuf, TagFileStamp>;

/// The watches a worker started for a loose kit.
struct StartedWatches {
    folder: Option<FolderWatch>,
    kit_folders: Vec<FolderWatch>,
    kit_files: KitFiles,
}

/// The OS watches on a kit's sound media folders beside its tags folder
/// ([`Baboon::check_sound_folders`]).
#[derive(Default)]
enum SoundWatch {
    /// No scene sound of the kit is in use.
    #[default]
    Off,
    /// A worker is starting them.
    Starting(Receiver<Vec<FolderWatch>>),
    /// One on each folder there was. One that could not start is not tried
    /// again until scene sound stops and starts, or the kit gets another
    /// source.
    On(Vec<FolderWatch>),
}

/// Why an open tag is being read again from its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum DiskReload {
    /// It had no unsaved edits and the file changed.
    Unedited,
    /// The user chose Reload from Disk over their unsaved edits.
    DiscardEdits,
    /// A container that supplied the open document was remounted.
    Mount,
}

/// A question the tag's banner is asking about its file.
#[derive(Clone)]
pub(in crate::app) enum DiskNotice {
    /// The file changed while the tag had unsaved edits. Holds the file as
    /// it is now, which Keep My Edits accepts as the version it replaces.
    Changed(TagFileStamp),
    /// Nothing is at the tag's path any more. Holds the tag's browser entry:
    /// the kit's next index refresh drops it, and the tab, its banner and
    /// Save still need it.
    Missing(TagEntry),
}

/// The banner's answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum DiskChoice {
    ReloadFromDisk,
    KeepMyEdits,
    /// Close a missing tag's tab, through the usual prompt if it has edits.
    CloseTab,
    /// Keep My Edits, then the Save that found the file changed.
    KeepAndSave,
}

/// One kit's open tags whose files changed: reads in flight and banners
/// waiting for an answer, by key.
#[derive(Default)]
pub(in crate::app) struct DiskWatch {
    pub(in crate::app) reloads: HashMap<String, DiskReload>,
    pub(super) next_load: u64,
    pub(super) loads: HashMap<String, (u64, Option<(ContentStamp, TagVersion)>)>,
    next_open_check: u64,
    open_checks: HashMap<String, u64>,
    pub(in crate::app) notices: HashMap<String, DiskNotice>,
    /// The OS watch on a loose kit's folder, if it started.
    pub(in crate::app) folder: Option<FolderWatch>,
    /// The kit's watches while a worker starts them: on some systems that
    /// visits every folder below.
    starting: Option<Receiver<StartedWatches>>,
    /// The OS watches on the kit's [`KIT_FILE_FOLDERS`].
    kit_folders: Vec<FolderWatch>,
    /// The files in them as they were when the first watch started, or when
    /// a change was last looked for.
    kit_files: Option<Arc<KitFiles>>,
    /// A check of the open tags was put off while Baboon moved files: run
    /// it once the move is done, or changes made meanwhile go unseen.
    pub(in crate::app) check_due: bool,
    /// Only one look at the disk per kit. New events accumulate in the
    /// folder watch; focus requests coalesce until this worker answers.
    checking_changes: bool,
    /// Nothing says what changed meanwhile: compare what the open pages were
    /// made from with the disk.
    compare_pages: bool,
    /// Changed tags that are open here without edits. Each is told with its
    /// document, once that has the new content, or as soon as it is clear
    /// that the document will not take it: until then who reads the open tags
    /// would be given the old content again.
    awaiting_reload: HashMap<String, AwaitedReload>,
    /// Files Baboon itself just wrote, by [`file_key`], as it wrote them;
    /// `None` for one it deleted. The burst they cause is not a change:
    /// whoever wrote them has told everybody already.
    own_writes: HashMap<String, Option<TagFileStamp>>,
    /// Loose saves being written on a worker, tag key to file. The file is
    /// Baboon's own while it is written, and its document is left out of
    /// the checks against disk until the save lands and restamps it.
    pub(in crate::app) saving: HashMap<String, PathBuf>,
    sound: SoundWatch,
}

struct AwaitedReload {
    changed: ChangedTag,
    during: Option<u64>,
}

impl DiskWatch {
    /// Whether the folder watch has been heard from lately, so it can be
    /// relied on to report changes.
    pub(in crate::app) fn trusted(&self) -> bool {
        self.folder.as_ref().is_some_and(|folder| folder.heard_within(TRUSTED_WATCH))
    }

    /// Baboon just wrote `path`, as `stamp` says, or (`None`) deleted it: the
    /// watch's report of it is not a change.
    pub(in crate::app) fn note_own_write(&mut self, path: &Path, stamp: Option<TagFileStamp>) {
        if self.folder.is_some() || self.starting.is_some() {
            self.own_writes.insert(file_key(path), stamp);
        }
    }

    /// A renamed tag keeps its read in flight and its banner.
    pub(in crate::app) fn rekey(&mut self, old: &str, new: &str) {
        self.loads.remove(old);
        self.open_checks.remove(old);
        if let Some(reload) = self.reloads.remove(old) {
            self.reloads.insert(new.to_owned(), reload);
        }
        if let Some(notice) = self.notices.remove(old) {
            self.notices.insert(new.to_owned(), notice);
        }
        // Nothing is at the old name any more, which the rename tells.
        self.awaiting_reload.remove(old);
    }

    /// The entry of an open tag whose file is missing.
    pub(in crate::app) fn missing_entry(&self, key: &str) -> Option<&TagEntry> {
        match self.notices.get(key)? {
            DiskNotice::Missing(entry) => Some(entry),
            DiskNotice::Changed(_) => None,
        }
    }

    /// The tag's document went or now matches its file: nothing to ask.
    pub(in crate::app) fn forget(&mut self, key: &str) {
        self.reloads.remove(key);
        self.notices.remove(key);
        self.loads.remove(key);
        self.open_checks.remove(key);
    }

    pub(in crate::app) fn await_reload(&mut self, key: String, changed: ChangedTag) {
        let during = self.loads.get(&key).map(|(request, _)| *request);
        self.awaiting_reload.insert(key, AwaitedReload { changed, during });
    }

    pub(in crate::app) fn has_tag_load(&self, key: &str) -> bool {
        self.loads.contains_key(key)
    }

    pub(in crate::app) fn cancel_tag_load(&mut self, key: &str) {
        self.loads.remove(key);
        self.reloads.remove(key);
    }

    pub(super) fn changed_during_load(&self, key: &str, request: Option<u64>, read: Option<&TagVersion>) -> bool {
        request.is_some() && self.awaiting_reload.get(key).is_some_and(|waiting| {
            waiting.during == request && read.is_none_or(|version| !version.same(&waiting.changed.change.to))
        })
    }
}

/// The settled bursts of `watches` as one, every path once.
fn settled_bursts(watches: &[FolderWatch]) -> Burst {
    let mut all = Burst::default();
    for burst in watches.iter().filter_map(|watch| watch.settled(WATCH_QUIET)) {
        all.incomplete |= burst.incomplete;
        for path in burst.paths {
            if !all.paths.contains(&path) {
                all.paths.push(path);
            }
        }
    }
    all
}

/// Watch `folder`, waking the app when what changed in it may have settled.
/// `None`: the OS refused, which leaves the checks on a focus change.
fn start_watch(folder: &Path, ctx: &egui::Context) -> Option<FolderWatch> {
    let ctx = ctx.clone();
    FolderWatch::start(folder, move |after| ctx.request_repaint_after_for(after, egui::ViewportId::ROOT)).ok()
}

/// The [`KIT_FILE_FOLDERS`] the kit has.
fn kit_file_folders(kit_folder: &Path) -> Vec<PathBuf> {
    KIT_FILE_FOLDERS.iter().filter_map(|names| kit_file(kit_folder, names)).filter(|folder| folder.is_dir()).collect()
}

fn stamp_kit_files(kit_folder: &Path) -> KitFiles {
    kit_file_folders(kit_folder)
        .iter()
        .flat_map(|folder| walkdir::WalkDir::new(folder).follow_links(false).into_iter().flatten())
        .filter(|item| item.file_type().is_file())
        .filter_map(|item| {
            let name = item.path().strip_prefix(kit_folder).ok()?.to_path_buf();
            match TagFileStamp::of_file(item.path()) {
                Ok(stamp) => Some((name, stamp)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => Some((name, TagFileStamp::unknown())),
            }
        })
        .collect()
}

/// Whether the check of the open tags will read `document` again because its
/// file is at `now`.
pub(in crate::app) fn is_read_again(document: &TagDocument, now: &TagVersion) -> bool {
    matches!(now, TagVersion::File(_))
        && document.matches_file()
        && document.disk().is_some()
        && !document.stored().same(now)
}

/// One look at a kit's disk: what changed, of what the watches reported and,
/// where they may have missed something, of all that is known. Runs on a
/// worker.
struct DiskLook {
    /// The kit's reader of saved tags.
    tags: TagKit,
    entries: Arc<Vec<TagEntry>>,
    /// The kit was listed whole, so a folder none of `entries` is in is new.
    all_listed: bool,
    burst: Burst,
    own_writes: HashMap<String, Option<TagFileStamp>>,
    /// Files being saved, by [`file_key`].
    saving: HashSet<String>,
    /// The files the open documents stand for, by the browser's key.
    documents: HashMap<String, TagVersion>,
    /// What the open pages were made from.
    pages: Vec<TagReadList>,
    compare_pages: bool,
    /// To compare the index with the disk with; `None` where the watch
    /// reported everything.
    names: Option<TagNameIndex>,
    /// The kit files as last looked at; `None` where nothing asks for them.
    kit_files: Option<Arc<KitFiles>>,
    /// How much this look may still read ([`HASHED_BYTES`]).
    bytes_left: u64,
    found: BTreeMap<TagKey, ChangedTag>,
}

impl DiskLook {
    fn run(mut self) -> ExternalChanges {
        let backend = Arc::clone(self.tags.store().backend());
        let root = backend.root_directory_path().to_path_buf();
        let burst = std::mem::take(&mut self.burst);
        let paths = self.others_writes(&root, burst.paths);
        let folder_replaced = self.look_at_paths(&root, &paths);
        if burst.incomplete {
            self.look_at_index(&root);
        }
        if self.compare_pages || burst.incomplete || folder_replaced {
            self.look_at_pages(&root);
        }
        let kit_files = self.look_at_kit_files();
        ExternalChanges {
            tags_touched: burst.incomplete || !paths.is_empty(),
            changed: self.found.into_values().collect(),
            kit_files,
        }
    }

    /// The paths of a burst as the source spells them, without those that
    /// only report what Baboon wrote itself.
    fn others_writes(&self, root: &Path, paths: Vec<PathBuf>) -> Vec<PathBuf> {
        // The OS may report files under the folder's real path, where the
        // source was opened through a link.
        let real = fs::canonicalize(root)
            .map(|real| crate::core::tag_key::without_verbatim_prefix(&real))
            .ok()
            .filter(|real| real != root);
        let temp = format!(".blam-save-{}-", std::process::id());
        paths
            .into_iter()
            .map(|path| match real.as_deref().and_then(|real| path.strip_prefix(real).ok()) {
                Some(below) if below.as_os_str().is_empty() => root.to_path_buf(),
                Some(below) => root.join(below),
                None => path,
            })
            .filter(|path| !self.is_own_write(path, &temp))
            .collect()
    }

    fn is_own_write(&self, path: &Path, temp: &str) -> bool {
        if path.file_name().is_some_and(|name| name.to_string_lossy().contains(temp)) {
            return true;
        }
        let key = file_key(path);
        if self.saving.contains(&key) {
            return true;
        }
        match self.own_writes.get(&key) {
            Some(Some(stamp)) => return stamp.check(path) == TagFileCheck::Same,
            Some(None) => return !path.exists(),
            None => {}
        }
        // Windows may also name the folder of a file we wrote, and every OS
        // names one that we moved or deleted whole.
        let below = format!("{key}{}", std::path::MAIN_SEPARATOR);
        self.own_writes.keys().any(|written| written.starts_with(&below))
    }

    /// The tags at `paths`. For a folder that is gone (moved, deleted) the OS
    /// names the folder alone, so the tags the kit had in it are gone; for one
    /// moved into the kit, those in it are new. Returns whether a folder may
    /// have been replaced by another, which says nothing of the tags in it.
    fn look_at_paths(&mut self, root: &Path, paths: &[PathBuf]) -> bool {
        let mut gone = HashSet::new();
        let mut folders = Vec::new();
        for path in paths {
            match fs::metadata(path) {
                Ok(metadata) if metadata.is_dir() => {
                    if path != root {
                        folders.push((file_key(path), path));
                    }
                }
                Ok(_) => self.look_at_file(path),
                Err(error) => {
                    if error.kind() == std::io::ErrorKind::NotFound {
                        gone.insert(file_key(path));
                    }
                    self.look_at_file(path);
                }
            }
        }
        if gone.is_empty() && folders.is_empty() {
            return false;
        }
        let there: HashSet<&str> = folders.iter().map(|(key, _)| key.as_str()).collect();
        let mut listed = HashSet::new();
        let mut lost = Vec::new();
        for entry in self.entries.iter() {
            let TagEntryLocation::LooseFile(file) = &entry.location else { continue };
            for folder in file.ancestors().skip(1).take_while(|folder| *folder != root) {
                let key = file_key(folder);
                if gone.contains(&key) {
                    lost.push(file.clone());
                    break;
                }
                if there.contains(key.as_str()) {
                    listed.insert(key);
                }
            }
        }
        for file in lost {
            self.look_at_file(&file);
        }
        // Windows names the folder of every file written: with the file
        // itself named, the folder says nothing more.
        let written_in: HashSet<String> = paths.iter().filter_map(|path| path.parent()).map(file_key).collect();
        let mut replaced = false;
        for (key, folder) in folders {
            if listed.contains(&key) {
                replaced |= !written_in.contains(&key);
            } else if self.all_listed {
                let items = walkdir::WalkDir::new(folder).follow_links(false).into_iter();
                for item in items.filter_entry(|item| !is_hidden_folder(item)).flatten().filter(is_probed_file) {
                    self.look_at_file(item.path());
                }
            }
        }
        replaced
    }

    /// What differs between the kit's index and its folder.
    fn look_at_index(&mut self, root: &Path) {
        let (Some(names), Some(game)) = (&self.names, self.tags.game()) else {
            return;
        };
        let Ok(index) = crate::core::source::refresh_entry_index(game.as_str(), root, names) else {
            return;
        };
        let mut files: Vec<PathBuf> =
            index.removed_keys.iter().filter_map(|key| file_key_path(key)).map(Path::to_path_buf).collect();
        // An index that was never written calls every tag new, which says
        // nothing about any.
        if index.touched.len() < index.entries.len() {
            files.extend(index.touched_entries().filter_map(|entry| match &entry.location {
                TagEntryLocation::LooseFile(file) => Some(file.clone()),
                TagEntryLocation::Monolithic { .. }
                | TagEntryLocation::Container { .. }
                | TagEntryLocation::NewContainer { .. } => None,
            }));
        }
        for file in files {
            self.look_at_file(&file);
        }
    }

    /// The tags the open pages were made from that are at another version.
    fn look_at_pages(&mut self, root: &Path) {
        let mut stale: BTreeSet<TagKey> = BTreeSet::new();
        for read in &self.pages {
            let store = self.tags.store();
            stale.extend(read.stale(store).into_iter().filter(|tag| {
                // A document that was read is no version of the file, and the
                // kit's other files are looked at on their own.
                let of_file = !matches!(read.get(tag), Some(TagVersion::Document { .. }));
                of_file && tag.group != TagKey::KIT_FILE && !self.found.contains_key(tag)
            }));
        }
        if stale.is_empty() {
            return;
        }
        let groups: HashSet<u32> = stale.iter().map(|tag| tag.group).collect();
        let mut files = Vec::new();
        for entry in self.entries.iter().filter(|entry| groups.contains(&entry.group_tag)) {
            if let TagEntryLocation::LooseFile(file) = &entry.location {
                let tag = store::tag_key(&self.tags, entry);
                if stale.remove(&tag) {
                    files.push((tag, file.clone()));
                }
            }
        }
        // The rest is in no list: a tag that was missing, or is new.
        let reader = self.tags.tags();
        for tag in stale {
            if let Some(extension) = reader.group_name(tag.group) {
                let below = format!("{}.{extension}", tag.name);
                let names: Vec<&str> = below.split(tag_path::SEPARATOR).collect();
                let file = kit_file(root, &names).unwrap_or_else(|| root.join(tag_path::to_relative(&below)));
                files.push((tag, file));
            }
        }
        for (tag, file) in files {
            // The first pass only has the file's size and time. Confirm
            // against what the pages read using the content stamp where
            // the read budget allows it.
            let to = self.version_of(&file);
            if !to.same(&to) {
                continue;
            }
            let from = self.pages.iter().filter_map(|read| read.get(&tag)).find(|version| {
                !matches!(version, TagVersion::Document { .. }) && !version.same(&to)
            });
            if let Some(from) = from {
                self.note(tag, from.clone(), to, Some(file_entry_key(&file).into()));
            }
        }
    }

    /// The files beside the tags folder that differ from the last look.
    fn look_at_kit_files(&mut self) -> Option<KitFiles> {
        let before = self.kit_files.take()?;
        let kit_folder = self.tags.kit_folder()?.to_path_buf();
        let now = stamp_kit_files(&kit_folder);
        let names: BTreeSet<&PathBuf> = before.keys().chain(now.keys()).collect();
        for name in names {
            let version = |files: &KitFiles| files.get(name).map_or(TagVersion::Missing, |stamp| TagVersion::File(*stamp));
            let from = version(&before);
            if !from.same(&version(&now)) {
                let tag = TagKey::kit_file(self.tags.store().id(), &tag_path::relative_tag_path(name));
                let to = self.version_of(&kit_folder.join(name));
                self.note(tag, from, to, None);
            }
        }
        Some(now)
    }

    /// `path`, if it is where a tag of the kit is or was.
    fn look_at_file(&mut self, path: &Path) {
        let store = self.tags.store();
        let tag = store.backend().tag_file_name_from_path(path).map(|name| TagKey::of(store.id(), &name));
        if let Some(tag) = tag {
            self.look_at_tag(tag, path);
        }
    }

    fn look_at_tag(&mut self, tag: TagKey, file: &Path) {
        if self.found.contains_key(&tag) {
            return;
        }
        let entry = file_entry_key(file);
        // Nobody knows which version of a closed tag was read last.
        let from = self.documents.get(&entry).cloned().unwrap_or(TagVersion::File(TagFileStamp::unknown()));
        let to = self.version_of(file);
        self.note(tag, from, to, Some(entry.into()));
    }

    fn note(&mut self, tag: TagKey, from: TagVersion, to: TagVersion, entry: Option<Arc<str>>) {
        let change =
            TagChange { tag: tag.clone(), from, to, parts: ChangedParts::Whole, cause: ChangeCause::Disk, settled: true };
        self.found.insert(tag, ChangedTag { change, entry });
    }

    /// The version of the file at `path` now, by its content while there are
    /// bytes left to read.
    fn version_of(&mut self, path: &Path) -> TagVersion {
        let metadata = match fs::metadata(path) {
            Ok(metadata) if metadata.is_file() => metadata,
            Ok(_) => return TagVersion::Missing,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return TagVersion::Missing,
            Err(_) => return TagVersion::File(TagFileStamp::unknown()),
        };
        if metadata.len() <= self.bytes_left
            && let Ok(bytes) = fs::read(path)
        {
            self.bytes_left -= metadata.len();
            return TagVersion::File(TagFileStamp::of(&metadata, &bytes));
        }
        TagVersion::File(TagFileStamp::of_file(path).unwrap_or_else(|_| TagFileStamp::unknown()))
    }
}

impl Baboon {
    /// Check the open tags when the window comes back into focus: the user
    /// was most likely away changing files. A window whose focus is not
    /// reported (headless tests) never "gains" it.
    pub(in crate::app) fn check_open_tags_on_focus(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|input| input.viewport().focused).unwrap_or(true);
        let gained = focused && !self.documents.window_focused;
        self.documents.window_focused = focused;
        if gained {
            self.check_open_tags_on_disk(ctx);
            // A commit, pull or checkout made in another app changes Git's
            // records without touching the tags the watch sees.
            for index in 0..self.model.kits.len() {
                self.git_review_refresh_due(index);
                // Without a watch it trusts, nothing named what changed
                // meanwhile.
                if !self.model.kits[index].disk.trusted() {
                    self.model.kits[index].disk.compare_pages = true;
                    self.check_external_files(index, ctx);
                }
            }
        }
    }

    /// Once a burst of changes under a kit's folder has gone quiet, check its
    /// open tags and refresh its browser.
    pub(in crate::app) fn check_open_tags_on_watch(&mut self, ctx: &egui::Context) {
        for index in 0..self.model.kits.len() {
            self.take_started_watches(index, ctx);
            self.check_sound_folders(index, ctx);
            if self.model.kits[index].disk.check_due && self.tag_ops.folder_refactor.is_none() {
                self.check_open_tags_in(index, ctx);
            }
            self.check_external_files(index, ctx);
            self.tell_of_tags_not_read_again(index);
        }
    }

    /// Take over the watches a worker started for the kit. What changed while
    /// they were not running yet is looked for now.
    fn take_started_watches(&mut self, index: usize, ctx: &egui::Context) {
        let disk = &mut self.model.kits[index].disk;
        let Some(starting) = &disk.starting else { return };
        let started = match starting.try_recv() {
            Ok(started) => started,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                disk.starting = None;
                return;
            }
        };
        let StartedWatches { folder, kit_folders, kit_files } = started;
        disk.starting = None;
        disk.folder = folder;
        disk.kit_folders = kit_folders;
        // Of a watch that was started again, the older look counts: the
        // changes it missed are the difference.
        disk.kit_files.get_or_insert_with(|| Arc::new(kit_files));
        disk.compare_pages = true;
        self.check_open_tags_in(index, ctx);
        self.git_review_refresh_due(index);
    }

    /// Look at what the watches reported, once it has settled. Tool may be
    /// replacing many bitmaps while the user returns to Baboon: asking the
    /// disk about those files must never hold up a frame, nor about every tag
    /// of every open page where the watch is not to be trusted.
    fn check_external_files(&mut self, index: usize, ctx: &egui::Context) {
        // While Baboon moves files itself, only the end of the move says
        // which of the changes are its own. The watches keep the others.
        if self.tag_ops.folder_refactor.is_some() {
            return;
        }
        let kit = &mut self.model.kits[index];
        if kit.disk.checking_changes {
            return;
        }
        let burst = kit.disk.folder.as_ref().and_then(|folder| folder.settled(WATCH_QUIET));
        let beside = settled_bursts(&kit.disk.kit_folders);
        let kit_files_touched = beside.incomplete || !beside.paths.is_empty();
        let compare_pages = std::mem::take(&mut kit.disk.compare_pages);
        if burst.is_none() && !kit_files_touched && !compare_pages {
            return;
        }
        let Some(source) = kit.source.as_ref().filter(|source| source.source.is_loose_folder()) else {
            return;
        };
        let caches = &self.views[kit.id].caches;
        let pages: Vec<TagReadList> = caches
            .model_previews
            .values()
            .flat_map(|tab| tab.reads().into_iter().chain(tab.error_report_reads()).chain(tab.hud.read_lists()))
            .chain(caches.grids.values().map(|grid| &grid.reads))
            .cloned()
            .collect();
        if burst.is_none() && !kit_files_touched && pages.is_empty() {
            return;
        }
        let is_tags_burst = burst.is_some();
        let burst = burst.unwrap_or_default();
        let look = DiskLook {
            tags: kit_reader(source).saved_only(),
            entries: source.shared_full_entry_set(),
            all_listed: source.complete_scan,
            names: burst.incomplete.then(|| source.names.clone()),
            own_writes: if is_tags_burst { std::mem::take(&mut kit.disk.own_writes) } else { HashMap::new() },
            saving: kit.disk.saving.values().map(|file| file_key(file)).collect(),
            documents: kit
                .parsed_tags
                .iter()
                .filter(|(_, document)| document.disk().is_some())
                .map(|(key, document)| (key.clone(), document.stored().clone()))
                .collect(),
            pages,
            compare_pages,
            kit_files: kit.disk.kit_files.clone().filter(|_| kit_files_touched || compare_pages || burst.incomplete),
            burst,
            bytes_left: HASHED_BYTES,
            found: BTreeMap::new(),
        };
        let (id, session) = (kit.id, kit.source_session);
        kit.disk.checking_changes = true;
        if is_tags_burst {
            // A commit's own records aside, Git sees a save as a change.
            self.git_review_refresh_due(index);
        }
        let reply = move |result| WorkerMessage::ExternalFilesChecked { kit: id, session, result };
        spawn_worker(&self.tx, ctx, move || reply(Ok(look.run())), move |panic| reply(Err(panic)));
    }

    /// Applies `WorkerMessage::ExternalFilesChecked`.
    pub(in crate::app) fn handle_external_files_checked(
        &mut self, kit: KitId, session: u64, result: Result<ExternalChanges, String>, ctx: &egui::Context,
    ) {
        let Some(index) = self.model.resolve_kit(kit) else { return };
        if self.model.kits[index].source_session != session { return; }
        self.model.kits[index].disk.checking_changes = false;
        let ExternalChanges { tags_touched, changed, kit_files } = result.unwrap_or_else(|why| {
            self.model.error(format!("Could not check changed files: {why}"));
            ExternalChanges { tags_touched: true, ..Default::default() }
        });
        if tags_touched {
            self.check_open_tags_in(index, ctx);
            self.refresh_entry_index_soon(index, ctx);
        }
        let kit = &mut self.model.kits[index];
        if let Some(kit_files) = kit_files {
            kit.disk.kit_files = Some(Arc::new(kit_files));
        }
        let mut due = Vec::new();
        for mut changed in changed {
            if changed.entry.as_deref().and_then(file_key_path).is_some_and(|path| {
                let file = file_key(path);
                kit.disk.own_writes.contains_key(&file)
                    || kit.disk.saving.values().any(|path| file_key(path) == file)
            }) {
                // A write started or completed after this disk snapshot.
                // Its own completion (and any later watch burst) wins.
                continue;
            }
            let document = changed.entry.as_deref().and_then(|key| kit.parsed_tags.get_key_value(key));
            match document {
                Some((key, document)) if is_read_again(document, &changed.change.to) => {
                    changed.change.from = document.stored().clone();
                    kit.disk.check_due |= !kit.disk.open_checks.contains_key(key) && !kit.loading_tags.contains(key);
                    kit.disk.await_reload(key.clone(), changed);
                }
                _ => due.push(changed),
            }
        }
        self.tell(index, due);
    }

    /// Tell of the changed tags that were to be read again for their
    /// documents and will not be: closed or edited in the meantime.
    fn tell_of_tags_not_read_again(&mut self, index: usize) {
        let kit = &mut self.model.kits[index];
        if kit.disk.awaiting_reload.is_empty() {
            return;
        }
        let mut due = Vec::new();
        for (key, waiting) in std::mem::take(&mut kit.disk.awaiting_reload) {
            match kit.parsed_tags.get(&key) {
                // It took the file as it is, and was told of with that.
                Some(document) if document.stored().same(&waiting.changed.change.to) => {}
                // A read that was under way, a save: whether that is the file
                // as it is now, the next check says.
                Some(document) if !document.stored().same(&waiting.changed.change.from) => kit.disk.check_due = true,
                Some(document) if document.matches_file()
                    && (kit.disk.open_checks.contains_key(&key) || kit.loading_tags.contains(&key) || kit.disk.check_due) =>
                {
                    kit.disk.awaiting_reload.insert(key, waiting);
                }
                _ => due.push(waiting.changed),
            }
        }
        self.tell(index, due);
    }

    fn tell(&mut self, index: usize, changed: Vec<ChangedTag>) {
        if !changed.is_empty() {
            self.queue_changes(self.model.kits[index].id, changed);
        }
    }

    /// The kit's sound media folders beside its tags folder (FMOD banks in
    /// `<kit>/fmod/pc`, Wwise packages and banks in `<kit>/sound/pc`,
    /// [`scene::sound_media_folders`]): outside the tags watch, so a bank or
    /// package rewritten there would never reach scene sound (audit g1:91;
    /// `valhalla-package.md`: a package change clears a terminal negative
    /// entry). They are watched while the kit's scene sound is in use
    /// ([`scene::kit_in_use`]) and their settled bursts go to
    /// [`scene::banks_changed`], for which no file means that events were
    /// lost and any may have changed.
    fn check_sound_folders(&mut self, index: usize, ctx: &egui::Context) {
        let kit = &mut self.model.kits[index];
        let in_use = scene::kit_in_use(ctx, kit.id);
        let root = kit.source.as_ref().and_then(|source| source.source.loose_root()).filter(|_| in_use);
        let Some(root) = root else {
            kit.disk.sound = SoundWatch::Off;
            return;
        };
        let burst = match &kit.disk.sound {
            SoundWatch::Off => {
                let folders = scene::sound_media_folders(root);
                let (started, starting) = mpsc::channel();
                let ctx = ctx.clone();
                spawn_background("watching a kit's sound folders", move || {
                    let watches: Vec<FolderWatch> =
                        folders.iter().filter(|folder| folder.is_dir()).filter_map(|folder| start_watch(folder, &ctx)).collect();
                    if started.send(watches).is_ok() {
                        pace::answer(&ctx);
                    }
                });
                kit.disk.sound = SoundWatch::Starting(starting);
                return;
            }
            SoundWatch::Starting(starting) => {
                match starting.try_recv() {
                    Ok(watches) => kit.disk.sound = SoundWatch::On(watches),
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => kit.disk.sound = SoundWatch::On(Vec::new()),
                }
                return;
            }
            SoundWatch::On(watches) => settled_bursts(watches),
        };
        if burst.incomplete {
            scene::banks_changed(ctx, kit.id, &[]);
        } else if !burst.paths.is_empty() {
            scene::banks_changed(ctx, kit.id, &burst.paths);
        }
    }

    /// The timed browser refresh found a change on disk that the folder
    /// watch never reported, so the watch has stopped (Windows stops one
    /// after an error without saying so). Start it again, and check what it
    /// may have missed.
    pub(in crate::app) fn restart_silent_folder_watch(&mut self, index: usize, ctx: &egui::Context) {
        self.start_folder_watch(index);
        self.check_open_tags_in(index, ctx);
        self.git_review_refresh_due(index);
        self.model.kits[index].disk.compare_pages = true;
        self.check_external_files(index, ctx);
    }

    /// Start watching a newly loaded loose kit's folder, on a worker: the
    /// next update after it is done takes the watch over. Without a watch
    /// (the OS refused one) the focus check still catches changes.
    pub(in crate::app) fn start_folder_watch(&mut self, index: usize) {
        let kit = &mut self.model.kits[index];
        let Some(source) = kit.source.as_ref() else { return };
        let Some(root) = source.source.loose_root().map(Path::to_path_buf) else { return };
        let kit_folder = kit_reader(source).kit_folder().map(Path::to_path_buf);
        let stopped = (kit.disk.folder.take(), std::mem::take(&mut kit.disk.kit_folders));
        let (started, starting) = mpsc::channel();
        kit.disk.starting = Some(starting);
        // The sound media folders belong to the source just replaced (or a
        // watch that went silent): the next update starts them again.
        kit.disk.sound = SoundWatch::Off;
        let ctx = self.egui_ctx.clone();
        spawn_background("watching a kit's folder", move || {
            drop(stopped);
            let folder = start_watch(&root, &ctx);
            let kit_folders = kit_folder.as_deref().map(kit_file_folders).unwrap_or_default();
            let kit_folders = kit_folders.iter().filter_map(|folder| start_watch(folder, &ctx)).collect();
            // Looked at with the watches running, so that no write falls
            // between the two.
            let kit_files = kit_folder.as_deref().map(stamp_kit_files).unwrap_or_default();
            if started.send(StartedWatches { folder, kit_folders, kit_files }).is_ok() {
                pace::answer(&ctx);
            }
        });
    }

    /// Start a check of every open loose tag, in every kit, against its file.
    pub(in crate::app) fn check_open_tags_on_disk(&mut self, ctx: &egui::Context) {
        for index in 0..self.model.kits.len() {
            self.check_open_tags_in(index, ctx);
        }
    }

    /// Start a check of one kit's open loose tags (tabs and held documents)
    /// against their files.
    fn check_open_tags_in(&mut self, index: usize, ctx: &egui::Context) {
        // Baboon's own move is renaming files under open tabs; it reloads
        // them itself when it ends, and the check runs after.
        self.model.kits[index].disk.check_due = self.tag_ops.folder_refactor.is_some();
        if self.model.kits[index].disk.check_due {
            return;
        }
        let kit = &self.model.kits[index];
        let Some(source) = kit.source.as_ref() else {
            return;
        };
        if !source.source.is_loose_folder() {
            return;
        }
        // Held documents (a Material Editor's shaders) are checked as tabs are.
        let mut files: Vec<_> = kit
            .open_tabs
            .iter()
            .chain(kit.held_documents.keys().filter(|key| !kit.open_tabs.contains(key)))
            .filter(|key| !kit.disk.saving.contains_key(*key))
            .filter_map(|key| {
                let document = kit.parsed_tags.get(key)?;
                let stamp = *document.disk()?;
                let TagEntryLocation::LooseFile(path) = &kit.entry_for_key(key)?.location else {
                    return None;
                };
                Some((key.clone(), path.clone(), stamp, document.id))
            })
            .collect();
        if files.is_empty() {
            return;
        }
        files.sort_unstable_by(|(left, ..), (right, ..)| left.cmp(right));
        let id = kit.id;
        let session = kit.source_session;
        let disk = &mut self.model.kits[index].disk;
        let request = disk.next_open_check;
        disk.next_open_check = request.wrapping_add(1);
        for (key, ..) in &files {
            disk.open_checks.insert(key.clone(), request);
        }
        let failed = files.iter().map(|(key, _, checked, document)| {
            (key.clone(), *checked, *document)
        }).collect::<Vec<_>>();
        #[cfg(test)]
        DISK_CHECKS_STARTED.with(|started| started.set(started.get() + 1));
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::OpenTagsChecked {
                kit: id,
                checks: files
                    .into_iter()
                    .map(|(key, path, checked, document)| OpenTagCheck {
                        result: checked.check(&path), key, checked, session, document, request,
                    })
                    .collect(),
            },
            move |error| WorkerMessage::OpenTagsChecked {
                kit: id,
                checks: failed.into_iter().map(|(key, checked, document)| OpenTagCheck {
                    key, checked, session, document, request, result: TagFileCheck::Unreadable(error.clone()),
                }).collect(),
            },
        );
    }

    /// Applies `WorkerMessage::OpenTagsChecked`.
    pub(in crate::app) fn handle_open_tags_checked(
        &mut self,
        kit: KitId,
        checks: Vec<OpenTagCheck>,
        ctx: &egui::Context,
    ) {
        let Some(index) = self.model.resolve_kit(kit) else {
            return;
        };
        // A move that started while the check ran: a file it already moved
        // is not missing, and its tab is about to follow it. The check runs
        // again once it ends.
        if self.tag_ops.folder_refactor.is_some() {
            self.model.kits[index].disk.check_due = true;
            return;
        }
        for OpenTagCheck { key, checked, result, session, document, request } in checks {
            let kit = &mut self.model.kits[index];
            if kit.source_session != session || kit.disk.open_checks.get(&key) != Some(&request) {
                continue;
            }
            kit.disk.open_checks.remove(&key);
            let entry = kit.entry_for_key(&key).cloned();
            let was_missing = kit.disk.missing_entry(&key).is_some();
            let Some(doc) = kit.parsed_tags.get_mut(&key) else {
                continue;
            };
            // Saved (or being saved), reloaded or closed and reopened while
            // the check ran: the answer is about a file the document no
            // longer stands for.
            if doc.id != document || doc.disk() != Some(&checked) || kit.disk.saving.contains_key(&key) {
                continue;
            }
            // The file is back: whatever it holds is answered below.
            if was_missing && !matches!(result, TagFileCheck::Missing | TagFileCheck::Unreadable(_)) {
                kit.disk.notices.remove(&key);
            }
            match result {
                TagFileCheck::Same | TagFileCheck::Unreadable(_) => {}
                TagFileCheck::Restamped(stamp) => doc.note_stored(TagVersion::File(stamp)),
                TagFileCheck::Changed(_) if doc.matches_file() => {
                    if kit.loading_tags.contains(&key) {
                        continue;
                    }
                    // Resolved before the Missing notice went: a file deleted,
                    // forgotten by a refresh, then put back has no other entry
                    // until the next refresh, and a reload that found none
                    // left the tab stale and unsaveable.
                    // Recorded only for a read that started; a reason left
                    // behind lands on the next read of the key, whatever its
                    // document holds by then.
                    if let Some(entry) = entry
                        && self.load_entry_in(index, key.clone(), entry, ctx, true)
                    {
                        self.model.kits[index].disk.reloads.insert(key.clone(), DiskReload::Unedited);
                    }
                }
                // Unsaved edits are never replaced without asking. A banner
                // already up takes the newer file, so Keep accepts that one.
                TagFileCheck::Changed(now) => {
                    kit.disk.notices.insert(key.clone(), DiskNotice::Changed(now));
                }
                // The tab stays open with what it holds; saving puts the
                // file back.
                TagFileCheck::Missing => {
                    if let (Some(entry), false) = (entry, was_missing) {
                        kit.disk.notices.insert(key.clone(), DiskNotice::Missing(entry));
                    }
                }
            }
            if !self.model.kits[index].loading_tags.contains(&key) {
                self.finish_awaited_reload(index, &key);
            }
        }
    }

    pub(super) fn finish_awaited_reload(&mut self, index: usize, key: &str) {
        let kit = &mut self.model.kits[index];
        let Some(AwaitedReload { changed, .. }) = kit.disk.awaiting_reload.remove(key) else {
            return;
        };
        if let Some(doc) = kit.parsed_tags.get(key) {
            if doc.stored().same(&changed.change.to) || !doc.stored().same(&changed.change.from) {
                return;
            }
            if doc.dirty.is_set() && let TagVersion::File(stamp) = changed.change.to {
                kit.disk.notices.insert(key.to_owned(), DiskNotice::Changed(stamp));
            }
        }
        self.tell(index, vec![changed]);
    }

    /// Carry out the answer to a tag's changed-on-disk banner.
    pub(in crate::app) fn apply_disk_choice(&mut self, kit: KitId, key: String, choice: DiskChoice, ctx: &egui::Context) {
        let Some(index) = self.model.resolve_kit(kit) else {
            return;
        };
        if choice == DiskChoice::KeepAndSave {
            self.apply_disk_choice(kit, key.clone(), DiskChoice::KeepMyEdits, ctx);
            // Save addresses the active kit's documents.
            self.focus_kit(index);
            match self.save_tag_by_key(&key) {
                Ok(path) => {
                    self.model.info(format!("Saved {}", path.display()));
                    // The save the save-changes prompt (closing a tab,
                    // quitting) stopped on: carry on with it.
                    self.resume_save_changes_prompt(ctx);
                }
                Err(error) => self.model.error(format!("Save failed: {error}")),
            }
            return;
        }
        if choice == DiskChoice::CloseTab {
            // The banner stays until the tab is gone: the save-changes
            // prompt this may raise can be cancelled.
            self.focus_kit(index);
            self.request_close_action(PendingCloseAction::Tab { kit, key }, ctx);
            return;
        }
        let kit = &mut self.model.kits[index];
        let Some(notice) = kit.disk.notices.remove(&key) else {
            return;
        };
        match (choice, notice) {
            // Trusted from here on: the document now stands for the file as
            // it is, so the next Save writes over it without asking again.
            (DiskChoice::KeepMyEdits, DiskNotice::Changed(now)) => {
                if let Some(doc) = kit.parsed_tags.get_mut(&key) {
                    doc.note_stored(TagVersion::File(now));
                }
            }
            (DiskChoice::ReloadFromDisk, DiskNotice::Changed(now)) => {
                if self.load_tag_in(index, key.clone(), &ctx.clone(), true) {
                    self.model.kits[index].disk.reloads.insert(key, DiskReload::DiscardEdits);
                } else {
                    // Nothing to read it from: the banner stays, and the
                    // edits with it.
                    self.model.kits[index].disk.notices.insert(key, DiskNotice::Changed(now));
                }
            }
            // Not offered for a missing file; it keeps its banner.
            (_, notice) => {
                kit.disk.notices.insert(key, notice);
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Disk checks started on this thread, so a test can tell that none
    /// started without waiting on the absence of a worker's answer, which a
    /// slow machine delivers late.
    static DISK_CHECKS_STARTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::{LooseKit, app, ctx, edit_field, pump_until, real_of};
    use std::time::{Duration, SystemTime};

    const DISTANCE: &str = "disappear distance";

    fn set_distance(tag: &mut TagFile, value: f32) {
        tag.root_mut().field_mut(DISTANCE).unwrap().set(TagFieldData::Real(value)).unwrap();
    }

    /// The same file under a different time, so the change is seen however
    /// coarse the file system's clock is.
    fn bump_modified(path: &Path) {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(120))
            .unwrap();
    }

    /// Run a check, apply its answer, then wait for any read it started.
    fn check_and_wait(app: &mut Baboon, kit: KitId) {
        let ctx = ctx();
        app.check_open_tags_on_disk(&ctx);
        loop {
            let message = app.rx.recv_timeout(Duration::from_secs(60)).expect("the check answers");
            let answer = matches!(message, WorkerMessage::OpenTagsChecked { .. });
            app.apply_worker_message(message, &ctx);
            if answer {
                break;
            }
        }
        pump_until(app, "the reload", |app| {
            let kit = &app.model.kits[app.model.resolve_kit(kit).unwrap()];
            kit.loading_tags.is_empty() && kit.disk.reloads.is_empty()
        });
    }

    /// Run frames' worth of the watch logic until a worker has started the
    /// kit's folder watch and what it asked for then is done.
    fn wait_for_watch(app: &mut Baboon) {
        let ctx = ctx();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while app.model.kits[0].disk.starting.is_some() {
            assert!(std::time::Instant::now() < deadline, "timed out waiting for the folder watch");
            app.check_open_tags_on_watch(&ctx);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.model.kits[0].disk.folder.is_some(), "a loose kit watches its folder");
        pump_until(app, "the first look at the disk", |app| !app.model.kits[0].disk.checking_changes);
    }

    /// The kit without any watch.
    fn stop_watching(app: &mut Baboon) {
        app.model.kits[0].disk.folder = None;
        app.model.kits[0].disk.starting = None;
    }

    /// A look at the disk of `app`'s kit after the watch reported `paths`.
    fn look(app: &Baboon, paths: Vec<PathBuf>) -> DiskLook {
        let kit = &app.model.kits[0];
        let source = kit.source.as_ref().unwrap();
        DiskLook {
            tags: kit_reader(source).saved_only(),
            entries: source.shared_full_entry_set(),
            all_listed: true,
            burst: Burst { paths, incomplete: false },
            own_writes: HashMap::new(),
            saving: HashSet::new(),
            documents: HashMap::new(),
            pages: Vec::new(),
            compare_pages: false,
            names: None,
            kit_files: None,
            bytes_left: HASHED_BYTES,
            found: BTreeMap::new(),
        }
    }

    /// What a look found, as (name, version now), in the order of the names.
    fn told(found: &ExternalChanges) -> Vec<(String, TagVersion)> {
        let mut told: Vec<_> =
            found.changed.iter().map(|changed| (changed.change.tag.name.to_string(), changed.change.to.clone())).collect();
        told.sort_by(|a, b| a.0.cmp(&b.0));
        told
    }

    /// Every changed tag is told once, by its content now, open or not; the
    /// files Baboon wrote, deleted or is saving, its temp files and what is
    /// no tag are not.
    #[test]
    fn a_look_at_the_disk_names_the_tags_others_changed() {
        let fixture = LooseKit::new("disk-look", "halo3_mcc");
        let changed = fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        let own = fixture.write_mcc("vehicles\\ghost", "model", |_| {});
        let saving = fixture.write_mcc("vehicles\\banshee", "model", |_| {});
        let deleted = fixture.write_mcc("vehicles\\wraith", "model", |_| {});
        let deleted_by_us = fixture.write_mcc("vehicles\\chopper", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        fs::remove_file(&deleted).unwrap();
        fs::remove_file(&deleted_by_us).unwrap();
        let temp = changed.with_file_name(format!(".blam-save-{}-1.model", std::process::id()));
        let notes = changed.with_file_name("notes.txt");
        fs::write(&temp, b"half a tag").unwrap();
        fs::write(&notes, b"notes").unwrap();

        let burst = [&changed, &changed, &own, &saving, &deleted, &deleted_by_us, &temp, &notes];
        let mut look = look(&app, burst.into_iter().cloned().collect());
        look.own_writes.insert(file_key(&own), Some(TagFileStamp::of_file(&own).unwrap()));
        look.own_writes.insert(file_key(&deleted_by_us), None);
        look.saving.insert(file_key(&saving));
        let found = look.run();

        let written = TagFileStamp::of(&fs::metadata(&changed).unwrap(), &fs::read(&changed).unwrap());
        let told = told(&found);
        assert_eq!(told.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["vehicles\\warthog", "vehicles\\wraith"]);
        assert!(told[0].1.same(&TagVersion::File(written)));
        assert!(told[1].1.same(&TagVersion::Missing));
        assert!(found.tags_touched);
        assert!(found.changed.iter().all(|changed| changed.change.cause == ChangeCause::Disk && changed.change.settled));
        assert_eq!(
            found.changed[0].entry.as_deref().map(str::to_owned),
            Some(fixture.key("vehicles\\warthog.model")),
            "by the browser's key too"
        );
    }

    /// Baboon's own write alone is nothing to look into, nor is the folder it
    /// lies in, which Windows names as well.
    #[test]
    fn a_burst_of_baboons_own_writes_is_no_change() {
        let fixture = LooseKit::new("disk-look-own", "halo3_mcc");
        let own = fixture.write_mcc("vehicles\\ghost", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let mut look = look(&app, vec![own.clone(), own.parent().unwrap().to_path_buf()]);
        look.own_writes.insert(file_key(&own), Some(TagFileStamp::of_file(&own).unwrap()));
        let found = look.run();
        assert!(!found.tags_touched && found.changed.is_empty());
    }

    /// Of a folder that was moved the OS names only the two folders: the tags
    /// that were in the one are gone, and those in the other are new.
    #[test]
    fn a_moved_folder_takes_its_tags_along() {
        let fixture = LooseKit::new("disk-look-folder", "halo3_mcc");
        let path = fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        fixture.write_mcc("scenery\\rock", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let (from, to) = (path.parent().unwrap().to_path_buf(), fixture.root.join("wheels"));
        fs::rename(&from, &to).unwrap();

        let told = told(&look(&app, vec![from, to]).run());

        assert_eq!(told.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["vehicles\\warthog", "wheels\\warthog"]);
        assert!(matches!(told[0].1, TagVersion::Missing));
        assert!(matches!(told[1].1, TagVersion::File(_)));
    }

    /// Where nothing says what changed, the tags the open pages were made from
    /// are compared with the disk by content: one that was only touched is as
    /// it was, a missing one that is there now is not.
    #[test]
    fn a_look_without_a_report_compares_what_the_pages_were_made_from() {
        let fixture = LooseKit::new("disk-look-pages", "halo3_mcc");
        let changed = fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        let kept = fixture.write_mcc("vehicles\\ghost", "model", |_| {});
        let unread = fixture.write_mcc("vehicles\\banshee", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let page = kit_reader(app.model.kits[0].source.as_ref().unwrap()).tags();
        for name in ["vehicles\\warthog", "vehicles\\ghost"] {
            page.raw((b"hlmt", name)).expect("the tag reads");
        }
        assert!(page.raw((b"hlmt", "vehicles\\new")).is_err());
        let read = page.finish();

        for path in [&changed, &unread] {
            let mut tag = TagFile::read(path).unwrap();
            set_distance(&mut tag, 7.5);
            tag.write(path).unwrap();
            bump_modified(path);
        }
        bump_modified(&kept);
        fixture.write_mcc("vehicles\\new", "model", |_| {});
        let mut look = look(&app, Vec::new());
        look.pages = vec![read.clone()];
        look.compare_pages = true;
        let found = look.run();

        assert!(!found.tags_touched, "the watch reported nothing");
        let concerned: Vec<String> = found
            .changed
            .iter()
            .filter(|changed| read.affected_by(&changed.change))
            .map(|changed| changed.change.tag.name.to_string())
            .collect();
        assert_eq!(concerned, ["vehicles\\new", "vehicles\\warthog"]);
        let looked_at = |name: &str| found.changed.iter().any(|changed| changed.change.tag.name.as_str() == name);
        assert!(!looked_at("vehicles\\banshee"), "no page read it");
    }

    /// A kit's shader source lies beside its tags folder: a file changed,
    /// added or removed there is told as what jobs that read it call it.
    #[test]
    fn a_changed_shader_source_file_is_a_change_of_a_kit_file() {
        let fixture = LooseKit::new("disk-look-source", "haloce_mcc");
        let kit_folder = fixture.root.parent().unwrap().to_path_buf();
        let source = kit_folder.join("shaders").join("fx");
        fs::create_dir_all(&source).unwrap();
        for name in ["changed.fx", "removed.fx", "kept.fx"] {
            fs::write(source.join(name), name).unwrap();
        }
        let mut app = app();
        fixture.install(&mut app);
        let before = stamp_kit_files(&kit_folder);
        assert_eq!(before.len(), 3);
        let page = kit_reader(app.model.kits[0].source.as_ref().unwrap()).tags();
        page.kit_file("shaders/fx/changed.fx").expect("the file reads");
        let read = page.finish();

        fs::write(source.join("changed.fx"), b"another").unwrap();
        bump_modified(&source.join("changed.fx"));
        fs::remove_file(source.join("removed.fx")).unwrap();
        fs::write(source.join("added.fx"), b"added").unwrap();
        let mut look = look(&app, Vec::new());
        look.kit_files = Some(Arc::new(before));
        let found = look.run();

        let told = told(&found);
        assert_eq!(
            told.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
            ["shaders\\fx\\added.fx", "shaders\\fx\\changed.fx", "shaders\\fx\\removed.fx"]
        );
        assert!(matches!(told[2].1, TagVersion::Missing));
        assert!(found.changed.iter().all(|changed| changed.change.tag.group == TagKey::KIT_FILE && changed.entry.is_none()));
        assert_eq!(found.changed.iter().filter(|changed| read.affected_by(&changed.change)).count(), 1);
        assert_eq!(found.kit_files.map(|files| files.len()), Some(3), "the next look starts from here");
    }

    /// A changed tag that is open without edits is told with its document,
    /// when that has the new content; closed before it was read again, at
    /// once.
    #[test]
    fn an_open_tags_change_is_told_with_its_document() {
        let fixture = LooseKit::new("disk-awaiting", "halo3_mcc");
        let path = fixture.write_mcc("warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        stop_watching(&mut app);
        let key = fixture.open(&mut app, "warthog.model");
        let (kit, session) = (app.model.kits[0].id, app.model.kits[0].source_session);
        let ctx = ctx();
        let write = |value: f32, later: u64| {
            fixture.write_mcc("warthog", "model", |tag| set_distance(tag, value));
            let time = SystemTime::now() + Duration::from_secs(later);
            fs::File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
        };

        write(7.5, 60);
        let found = look(&app, vec![path.clone()]).run();
        app.handle_external_files_checked(kit, session, Ok(found), &ctx);
        assert!(app.model.kits[0].disk.awaiting_reload.contains_key(&key), "the old document would be read again");
        app.tell_of_tags_not_read_again(0);
        assert!(app.model.kits[0].disk.awaiting_reload.contains_key(&key), "its reload is under way");
        pump_until(&mut app, "the reload", |app| {
            real_of(app.model.kits[0].parsed_tags[&key].tag(), DISTANCE) == Some(7.5)
        });
        app.tell_of_tags_not_read_again(0);
        assert!(app.model.kits[0].disk.awaiting_reload.is_empty(), "told with the document");

        write(9.0, 120);
        let found = look(&app, vec![path.clone()]).run();
        app.handle_external_files_checked(kit, session, Ok(found), &ctx);
        app.kit_and_view(0).drop_document(&key);
        assert!(app.model.kits[0].disk.awaiting_reload.contains_key(&key));
        app.tell_of_tags_not_read_again(0);
        assert!(app.model.kits[0].disk.awaiting_reload.is_empty(), "told without it");
    }

    #[test]
    fn an_unedited_tag_changed_on_disk_is_reloaded_with_a_notice() {
        let fixture = LooseKit::new("disk-reload", "halo3_mcc");
        let path = fixture.write_mcc("warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "warthog.model");
        let kit = app.model.kits[0].id;
        let first = app.model.kits[0].parsed_tags[&key].id;

        fixture.write_mcc("warthog", "model", |tag| {
            set_distance(tag, 7.5);
        });
        bump_modified(&path);
        check_and_wait(&mut app, kit);

        let doc = &app.model.kits[0].parsed_tags[&key];
        assert_ne!(doc.id, first, "the tag was read again");
        assert_eq!(real_of(doc.tag(), DISTANCE), Some(7.5));
        assert!(doc.journal.top_id().is_none(), "undo cannot bring back the old version");
        assert_eq!(app.model.status, "Reloaded warthog.model: changed on disk");
    }

    /// Switching back to Baboon is what starts a check: a frame whose window
    /// has just regained focus, as `App::logic` runs it.
    #[test]
    fn regaining_window_focus_reloads_a_changed_tag() {
        let fixture = LooseKit::new("disk-focus", "halo3_mcc");
        let path = fixture.write_mcc("warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "warthog.model");
        let ctx = ctx();
        let frame = |app: &mut Baboon, focused: bool, time: f64| {
            let mut input = crate::app::loose_fixture::screen(Vec::new(), time);
            input.viewports.entry(egui::ViewportId::ROOT).or_default().focused = Some(focused);
            let _ = ctx.run_logic(&input, |ctx| app.run_logic(ctx));
        };
        frame(&mut app, false, 1.0);
        fixture.write_mcc("warthog", "model", |tag| set_distance(tag, 7.5));
        bump_modified(&path);
        assert!(app.model.kits[0].loading_tags.is_empty());

        frame(&mut app, true, 2.0);
        pump_until(&mut app, "the reload", |app| {
            real_of(app.model.kits[0].parsed_tags[&key].tag(), DISTANCE) == Some(7.5)
        });
    }

    #[test]
    fn baboons_own_save_is_not_taken_for_a_change() {
        let fixture = LooseKit::new("disk-own-save", "halo3_mcc");
        fixture.write_mcc("warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "warthog.model");
        let kit = app.model.kits[0].id;
        edit_field(&mut app, &key, DISTANCE, "3");
        app.save_tag_by_key(&key).expect("save");
        let saved = app.model.kits[0].parsed_tags[&key].id;

        check_and_wait(&mut app, kit);

        let doc = &app.model.kits[0].parsed_tags[&key];
        assert_eq!(doc.id, saved, "the saved document stays");
        assert!(doc.journal.top_id().is_some(), "and keeps its undo history");
    }

    #[test]
    fn a_touched_file_with_the_same_bytes_is_not_reloaded() {
        let fixture = LooseKit::new("disk-touch", "halo3_mcc");
        let path = fixture.write_mcc("warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "warthog.model");
        let kit = app.model.kits[0].id;
        let first = app.model.kits[0].parsed_tags[&key].id;

        bump_modified(&path);
        check_and_wait(&mut app, kit);

        assert_eq!(app.model.kits[0].parsed_tags[&key].id, first);
    }

    /// The folder watch notices a change with no focus change and no
    /// explicit check: only the frame's settled-burst poll runs.
    #[test]
    fn a_watched_change_reloads_the_tag_without_a_focus_change() {
        let fixture = LooseKit::new("disk-watch", "halo3_mcc");
        let path = fixture.write_mcc("warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "warthog.model");
        wait_for_watch(&mut app);

        fixture.write_mcc("warthog", "model", |tag| set_distance(tag, 7.5));
        bump_modified(&path);
        let ctx = ctx();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        loop {
            app.check_open_tags_on_watch(&ctx);
            if let Ok(message) = app.rx.recv_timeout(Duration::from_millis(50)) {
                app.apply_worker_message(message, &ctx);
                app.process_worker_messages(&ctx);
            }
            let doc = &app.model.kits[0].parsed_tags[&key];
            if real_of(doc.tag(), DISTANCE) == Some(7.5) {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "timed out; status: {}", app.model.status);
        }
        assert_eq!(app.model.status, "Reloaded warthog.model: changed on disk");
    }

    /// The kit's sound media folders are watched only while a preview of the
    /// kit uses scene sound.
    #[test]
    fn no_sound_folder_is_watched_while_scene_sound_is_not_in_use() {
        let fixture = LooseKit::new("disk-sound-folders", "halo3_mcc");
        fs::create_dir_all(fixture.root.parent().unwrap().join("fmod").join("pc")).unwrap();
        let mut app = app();
        fixture.install(&mut app);
        let ctx = ctx();
        app.check_open_tags_on_watch(&ctx);
        assert!(matches!(app.model.kits[0].disk.sound, SoundWatch::Off), "scene sound is off");
        scene::edit_prefs(&ctx, |prefs| prefs.enabled = true);
        app.check_open_tags_on_watch(&ctx);
        assert!(matches!(app.model.kits[0].disk.sound, SoundWatch::Off), "no preview of the kit uses scene sound");
        app.model.kits[0].disk.sound = SoundWatch::On(Vec::new());
        scene::edit_prefs(&ctx, |prefs| prefs.enabled = false);
        app.check_open_tags_on_watch(&ctx);
        assert!(matches!(app.model.kits[0].disk.sound, SoundWatch::Off), "the watches stop with it");
    }

    /// Several watches give one burst, each path once.
    #[test]
    fn the_bursts_of_several_watches_are_one() {
        let base = crate::core::test_kits::guarded_temp_dir("disk-bursts");
        let folders = [base.join("fmod"), base.join("sound")];
        for folder in &folders {
            fs::create_dir_all(folder).unwrap();
        }
        let ctx = ctx();
        let watches: Vec<FolderWatch> = folders.iter().filter_map(|folder| start_watch(folder, &ctx)).collect();
        assert_eq!(watches.len(), 2);
        for folder in &folders {
            fs::write(folder.join("german.fsb"), b"bank").unwrap();
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let mut banks: Vec<PathBuf> = Vec::new();
        while banks.len() < 2 {
            assert!(std::time::Instant::now() < deadline, "timed out; reported so far: {banks:?}");
            let burst = settled_bursts(&watches);
            for path in burst.paths {
                let folder = path.parent().and_then(Path::file_name).map(PathBuf::from).unwrap_or_default();
                if path.ends_with("german.fsb") && !banks.contains(&folder) {
                    banks.push(folder);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A check that came while Baboon was moving files waits for the move,
    /// then runs: a change made meanwhile is still noticed.
    #[test]
    fn a_check_put_off_by_a_move_runs_once_the_move_ends() {
        let fixture = LooseKit::new("disk-after-move", "halo3_mcc");
        let path = fixture.write_mcc("warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        // No watch: only the put-off check can notice.
        stop_watching(&mut app);
        let key = fixture.open(&mut app, "warthog.model");
        app.tag_ops.folder_refactor = Some(crate::app::shell::worker::FolderRefactorUiState {
            kind: crate::app::shell::LockKind::Folder,
            label: "Moving".to_owned(),
            phase: "Moving files".to_owned(),
            progress: None,
        });
        fixture.write_mcc("warthog", "model", |tag| set_distance(tag, 7.5));
        bump_modified(&path);
        let ctx = ctx();
        let started = DISK_CHECKS_STARTED.with(std::cell::Cell::get);
        app.check_open_tags_on_disk(&ctx);
        app.check_open_tags_on_watch(&ctx);
        assert_eq!(DISK_CHECKS_STARTED.with(std::cell::Cell::get), started, "no check during the move");
        assert!(app.model.kits[0].disk.check_due);

        app.tag_ops.folder_refactor = None;
        app.check_open_tags_on_watch(&ctx);
        assert!(!app.model.kits[0].disk.check_due);
        assert_eq!(DISK_CHECKS_STARTED.with(std::cell::Cell::get), started + 1, "the put-off check runs");
        pump_until(&mut app, "the reload", |app| {
            real_of(app.model.kits[0].parsed_tags[&key].tag(), DISTANCE) == Some(7.5)
        });
    }

    /// A tag made outside Baboon reaches the browser through the folder
    /// watch, with the timed refresh never due.
    #[test]
    fn a_watched_new_tag_appears_in_the_browser_without_the_timed_refresh() {
        let fixture = LooseKit::new("disk-watch-index", "halo3_mcc");
        fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        let mut app = app();
        fixture.install_indexed(&mut app);
        wait_for_watch(&mut app);
        app.model.kits[0].index_jobs.next_refresh_at = f64::INFINITY;

        fixture.write_mcc("vehicles\\ghost", "model", |_| {});
        let key = fixture.key("vehicles\\ghost.model");
        let ctx = ctx();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let listed = |app: &Baboon| {
            app.model.kits[0].source.as_ref().unwrap().all_entries.iter().any(|entry| entry.key == key)
        };
        while !listed(&app) {
            assert!(std::time::Instant::now() < deadline, "timed out; status: {}", app.model.status);
            app.check_open_tags_on_watch(&ctx);
            app.maybe_refresh_entry_index(&ctx.clone());
            if let Ok(message) = app.rx.recv_timeout(Duration::from_millis(50)) {
                app.apply_worker_message(message, &ctx);
                app.process_worker_messages(&ctx);
            }
        }
        // A later burst may already have asked for another refresh; the
        // timed one, scheduled now, is the slow backstop.
        app.model.kits[0].index_jobs.refresh_again = false;
        app.schedule_next_entry_index_refresh(0, &ctx);
        let next = app.model.kits[0].index_jobs.next_refresh_at;
        assert!(next >= 300.0, "the timed refresh becomes a slow backstop, due at {next}");
    }

    /// A change the watch reports refreshes the browser at once, unless a
    /// refresh only just ended: then it waits for the gap.
    #[test]
    fn watched_refreshes_leave_a_gap_after_the_last_one() {
        let fixture = LooseKit::new("disk-watch-gap", "halo3_mcc");
        fixture.write_mcc("warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let ctx = ctx();
        let now = ctx.input(|input| input.time);

        app.model.kits[0].index_jobs.last_refresh_ended = None;
        app.model.kits[0].index_jobs.next_refresh_at = f64::INFINITY;
        app.refresh_entry_index_soon(0, &ctx);
        assert_eq!(app.model.kits[0].index_jobs.next_refresh_at, now, "nothing ran lately: at once");

        app.model.kits[0].index_jobs.last_refresh_ended = Some(std::time::Instant::now());
        app.model.kits[0].index_jobs.next_refresh_at = f64::INFINITY;
        app.refresh_entry_index_soon(0, &ctx);
        let wait = app.model.kits[0].index_jobs.next_refresh_at - now;
        assert!((4.0..=5.0).contains(&wait), "waits out the gap, {wait} s");
    }

    /// The watch reports Baboon's own save like any write, but the save has
    /// already updated the browser and the tag: no rescan, no check.
    #[test]
    fn baboons_own_save_does_not_rescan_the_browser() {
        let fixture = LooseKit::new("disk-watch-own-save", "halo3_mcc");
        fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        let mut app = app();
        fixture.install_indexed(&mut app);
        let key = fixture.open(&mut app, "vehicles\\warthog.model");
        wait_for_watch(&mut app);
        edit_field(&mut app, &key, DISTANCE, "3");
        app.model.kits[0].index_jobs.next_refresh_at = f64::INFINITY;
        app.save_tag_by_key(&key).expect("save");
        assert!(!app.model.kits[0].disk.own_writes.is_empty(), "the save is noted");

        let ctx = ctx();
        let started = DISK_CHECKS_STARTED.with(std::cell::Cell::get);
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !app.model.kits[0].disk.own_writes.is_empty() || app.model.kits[0].disk.checking_changes {
            assert!(std::time::Instant::now() < deadline, "timed out waiting for the save's burst");
            app.check_open_tags_on_watch(&ctx);
            app.process_worker_messages(&ctx);
            std::thread::sleep(Duration::from_millis(20));
        }

        assert_eq!(app.model.kits[0].index_jobs.next_refresh_at, f64::INFINITY, "no rescan");
        assert_eq!(DISK_CHECKS_STARTED.with(std::cell::Cell::get), started, "and no check of the open tags");
        assert!(app.model.kits[0].disk.trusted(), "the save shows the watch is running");
    }

    /// A tag edited to 3 whose file was then rewritten with 7.5, checked: the
    /// state a banner is up in.
    fn edited_then_changed_on_disk(name: &str) -> (LooseKit, Baboon, String, PathBuf) {
        let fixture = LooseKit::new(name, "halo3_mcc");
        let path = fixture.write_mcc("warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "warthog.model");
        let kit = app.model.kits[0].id;
        edit_field(&mut app, &key, DISTANCE, "3");
        fixture.write_mcc("warthog", "model", |tag| set_distance(tag, 7.5));
        bump_modified(&path);
        check_and_wait(&mut app, kit);
        (fixture, app, key, path)
    }

    fn choose(app: &mut Baboon, key: &str, choice: DiskChoice) {
        let kit = app.model.kits[0].id;
        app.apply_disk_choice(kit, key.to_owned(), choice, &ctx());
        pump_until(app, "the choice to settle", |app| {
            app.model.kits[0].loading_tags.is_empty() && app.model.kits[0].disk.reloads.is_empty()
        });
    }

    /// Unsaved edits are never replaced silently: the tag keeps them and its
    /// banner asks.
    #[test]
    fn a_tag_with_unsaved_edits_gets_a_banner_instead_of_a_reload() {
        let (_fixture, app, key, _) = edited_then_changed_on_disk("disk-dirty");

        let doc = &app.model.kits[0].parsed_tags[&key];
        assert!(doc.dirty.is_set());
        assert_eq!(real_of(doc.tag(), DISTANCE), Some(3.0));
        assert!(matches!(app.model.kits[0].disk.notices.get(&key), Some(DiskNotice::Changed(_))));
    }

    #[test]
    fn reload_from_disk_discards_the_edits_for_the_file() {
        let (_fixture, mut app, key, _) = edited_then_changed_on_disk("disk-choose-reload");

        choose(&mut app, &key, DiskChoice::ReloadFromDisk);

        let doc = &app.model.kits[0].parsed_tags[&key];
        assert!(!doc.dirty.is_set());
        assert_eq!(real_of(doc.tag(), DISTANCE), Some(7.5));
        assert!(app.model.kits[0].disk.notices.is_empty());
        assert_eq!(app.model.status, "Reloaded warthog.model from disk; unsaved edits discarded");
    }

    /// Keep is trusted: the banner goes, the edits stay, and the file as it
    /// was when the user chose is not asked about again.
    #[test]
    fn keep_my_edits_keeps_them_and_stops_asking() {
        let (_fixture, mut app, key, _) = edited_then_changed_on_disk("disk-choose-keep");
        let kit = app.model.kits[0].id;

        choose(&mut app, &key, DiskChoice::KeepMyEdits);
        assert!(app.model.kits[0].disk.notices.is_empty());
        check_and_wait(&mut app, kit);

        let doc = &app.model.kits[0].parsed_tags[&key];
        assert!(doc.dirty.is_set());
        assert_eq!(real_of(doc.tag(), DISTANCE), Some(3.0));
        assert!(app.model.kits[0].disk.notices.is_empty(), "the same file is not asked about twice");
    }

    /// Kept edits whose file then changes again: that is a new question.
    #[test]
    fn a_later_change_after_keep_asks_again() {
        let (fixture, mut app, key, path) = edited_then_changed_on_disk("disk-keep-again");
        let kit = app.model.kits[0].id;
        choose(&mut app, &key, DiskChoice::KeepMyEdits);

        fixture.write_mcc("warthog", "model", |tag| set_distance(tag, 9.0));
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(600))
            .unwrap();
        check_and_wait(&mut app, kit);

        assert!(app.model.kits[0].disk.notices.contains_key(&key));
    }

    /// Saving with the banner up does not answer it: the file is not
    /// written over, and a window asks the user to choose.
    #[test]
    fn saving_with_the_banner_up_asks_first() {
        let (_fixture, mut app, key, path) = edited_then_changed_on_disk("disk-save-banner");

        let refused = app.save_tag_by_key(&key).expect_err("the save waits for an answer");

        assert!(refused.contains("changed on disk since it was opened"), "{refused}");
        assert!(app.model.kits[0].disk.notices.contains_key(&key));
        assert!(app.model.kits[0].parsed_tags[&key].dirty.is_set());
        let on_disk = TagFile::read(&path).unwrap();
        assert_eq!(real_of(&on_disk, DISTANCE), Some(7.5), "the file was left alone");
        let window = app.dialogs.get::<DiskSaveConfirm>().expect("the window asks");
        assert_eq!(window.key, key);
    }

    /// The window's Keep My Edits and Save: the save the user asked for
    /// goes through, over the changed file.
    #[test]
    fn keep_my_edits_and_save_writes_over_the_file() {
        let (_fixture, mut app, key, path) = edited_then_changed_on_disk("disk-keep-and-save");
        assert!(app.save_tag_by_key(&key).is_err());

        choose(&mut app, &key, DiskChoice::KeepAndSave);

        assert_eq!(real_of(&TagFile::read(&path).unwrap(), DISTANCE), Some(3.0));
        let kit = &app.model.kits[0];
        assert!(kit.disk.notices.is_empty());
        assert!(!kit.parsed_tags[&key].dirty.is_set());
        assert!(app.model.status.text().starts_with("Saved "), "{}", app.model.status);
    }

    /// The save backstop: a file changed while Baboon kept the focus, so no
    /// check saw it, still stops the save and raises the banner.
    #[test]
    fn save_notices_a_change_no_check_saw() {
        let fixture = LooseKit::new("disk-save-backstop", "halo3_mcc");
        let path = fixture.write_mcc("warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "warthog.model");
        edit_field(&mut app, &key, DISTANCE, "3");
        fixture.write_mcc("warthog", "model", |tag| set_distance(tag, 7.5));
        bump_modified(&path);

        assert!(app.save_tag_by_key(&key).is_err());

        assert!(matches!(app.model.kits[0].disk.notices.get(&key), Some(DiskNotice::Changed(_))));
        assert_eq!(real_of(&TagFile::read(&path).unwrap(), DISTANCE), Some(7.5));
    }

    /// Keep My Edits is trusted: the next Save writes over the file.
    #[test]
    fn save_after_keep_my_edits_writes_over_the_file() {
        let (_fixture, mut app, key, path) = edited_then_changed_on_disk("disk-save-kept");
        choose(&mut app, &key, DiskChoice::KeepMyEdits);

        app.save_tag_by_key(&key).expect("save");

        assert_eq!(real_of(&TagFile::read(&path).unwrap(), DISTANCE), Some(3.0));
        assert!(app.model.kits[0].disk.notices.is_empty());
        assert!(!app.model.kits[0].parsed_tags[&key].dirty.is_set());
    }

    /// A file deleted while Baboon kept the focus: Save puts it back, folder
    /// and all, without a check having marked it missing first.
    #[test]
    fn save_recreates_a_file_no_check_saw_go() {
        let fixture = LooseKit::new("disk-save-gone", "halo3_mcc");
        let path = fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        fixture.write_mcc("scenery\\rock", "model", |_| {});
        let mut app = app();
        fixture.install_indexed(&mut app);
        let key = fixture.open(&mut app, "vehicles\\warthog.model");
        fs::remove_dir_all(path.parent().unwrap()).unwrap();

        app.save_tag_by_key(&key).expect("save");

        assert!(path.is_file());
    }

    /// A kit with an indexed tag in its own folder, open, then deleted along
    /// with that folder and checked.
    fn opened_then_deleted(name: &str) -> (LooseKit, Baboon, String, PathBuf) {
        let fixture = LooseKit::new(name, "halo3_mcc");
        let path = fixture.write_mcc("vehicles\\warthog", "model", |tag| set_distance(tag, 4.0));
        // A second tag, as any real kit has: an empty listing reads as one
        // not scanned yet.
        fixture.write_mcc("scenery\\rock", "model", |_| {});
        let mut app = app();
        fixture.install_indexed(&mut app);
        let key = fixture.open(&mut app, "vehicles\\warthog.model");
        let kit = app.model.kits[0].id;
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        check_and_wait(&mut app, kit);
        (fixture, app, key, path)
    }

    /// A full refresh, as the periodic one is once its cached index sees a
    /// file go. The fixture kit has no cached index to compare against.
    fn refresh_index(app: &mut Baboon) {
        app.model.kits[0].index_jobs.refresh_browser = true;
        app.begin_refresh_entry_index(&ctx());
        pump_until(app, "the index refresh", |app| !app.model.kits[0].index_jobs.refreshing);
    }

    #[test]
    fn a_deleted_tag_stays_open_marked_missing() {
        let (_fixture, app, key, _) = opened_then_deleted("disk-missing");

        let kit = &app.model.kits[0];
        assert!(kit.open_tabs.contains(&key));
        assert_eq!(real_of(kit.parsed_tags[&key].tag(), DISTANCE), Some(4.0));
        assert!(kit.disk.missing_entry(&key).is_some());
    }

    /// The index refresh drops the deleted tag from the browser, but the open
    /// tab keeps its entry, and a tag deleted before any focus check is
    /// marked missing by the refresh itself.
    #[test]
    fn the_index_refresh_marks_a_deleted_open_tag_missing_and_keeps_its_entry() {
        let fixture = LooseKit::new("disk-missing-refresh", "halo3_mcc");
        let path = fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        let mut app = app();
        fixture.install_indexed(&mut app);
        let key = fixture.open(&mut app, "vehicles\\warthog.model");
        fs::remove_file(&path).unwrap();

        refresh_index(&mut app);

        let kit = &app.model.kits[0];
        let listed = |key: &str| kit.source.as_ref().unwrap().all_entries.iter().any(|entry| entry.key == key);
        assert!(!listed(&key), "gone from the browser; status {}", app.model.status);
        assert!(kit.disk.missing_entry(&key).is_some());
        assert!(app.model.entry_for_key(&key).is_some(), "the tab still finds its tag");
    }

    /// Saving puts the file back, folder and all, and the tag back in the
    /// browser, after the refresh had dropped it.
    #[test]
    fn saving_a_missing_tag_recreates_its_file() {
        let (_fixture, mut app, key, path) = opened_then_deleted("disk-missing-save");
        refresh_index(&mut app);

        app.save_tag_by_key(&key).expect("save");

        assert!(path.is_file());
        let kit = &app.model.kits[0];
        assert!(kit.disk.notices.is_empty());
        assert!(
            kit.source.as_ref().unwrap().all_entries.iter().any(|entry| entry.key == key),
            "back in the browser"
        );
    }

    /// The file put back outside Baboon (an undo in Explorer, a Git
    /// restore): the tag is no longer missing.
    #[test]
    fn a_missing_file_put_back_clears_the_banner() {
        let (fixture, mut app, key, _) = opened_then_deleted("disk-missing-back");
        let kit = app.model.kits[0].id;

        // Different bytes, so the reload is seen to land.
        fixture.write_mcc("vehicles\\warthog", "model", |tag| set_distance(tag, 6.0));
        check_and_wait(&mut app, kit);

        assert!(app.model.kits[0].disk.notices.is_empty());
        assert_eq!(real_of(app.model.kits[0].parsed_tags[&key].tag(), DISTANCE), Some(6.0));
    }

    /// Put back after a refresh forgot it, the Missing notice held the tag's
    /// only entry: the reload reads from that entry, lands, and leaves the
    /// tab saveable, with no reload reason left behind.
    #[test]
    fn a_missing_file_put_back_after_a_refresh_reloads_its_new_bytes() {
        let (fixture, mut app, key, _) = opened_then_deleted("disk-missing-back-refreshed");
        let kit = app.model.kits[0].id;
        refresh_index(&mut app);
        assert!(
            app.model.kits[0].source.as_ref().unwrap().entry_for_key(&key).is_none(),
            "the refresh forgot the file"
        );

        fixture.write_mcc("vehicles\\warthog", "model", |tag| set_distance(tag, 6.0));
        check_and_wait(&mut app, kit);

        let kit = &app.model.kits[0];
        assert!(kit.disk.notices.is_empty());
        assert!(kit.disk.reloads.is_empty());
        assert_eq!(real_of(kit.parsed_tags[&key].tag(), DISTANCE), Some(6.0));
    }

    #[test]
    fn close_tab_closes_a_missing_tag() {
        let (_fixture, mut app, key, _) = opened_then_deleted("disk-missing-close");

        choose(&mut app, &key, DiskChoice::CloseTab);

        let kit = &app.model.kits[0];
        assert!(!kit.open_tabs.contains(&key));
        assert!(kit.disk.notices.is_empty());
    }

    /// Unsaved edits on a missing tag are the only copy left: closing asks
    /// first, and the banner stays while it does.
    #[test]
    fn close_tab_on_an_edited_missing_tag_asks_first() {
        let (_fixture, mut app, key, _) = opened_then_deleted("disk-missing-close-edited");
        edit_field(&mut app, &key, DISTANCE, "3");

        choose(&mut app, &key, DiskChoice::CloseTab);

        assert!(app.dialogs.get::<SaveChangesPrompt>().is_some());
        assert!(app.model.kits[0].disk.missing_entry(&key).is_some());
    }
}
