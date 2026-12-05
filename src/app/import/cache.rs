//! Importing a monolithic cache's tags into an editing kit: the dialog's state,
//! and the workflow that runs one.
//! It owns choosing a destination kit and driving the conversion worker; what a
//! tag becomes on the way is `blam_tags::convert`, and the run itself is
//! the `conversion` module.

use crate::core::format::TagNameIndexExt as _;
use super::*;

use std::collections::{BTreeMap, BTreeSet};

/// The Import Cache Folder window, from the question it asks to the report it
/// leaves behind.
///
/// One window rather than a confirmation and a separate progress dialog: the run
/// is long, the destination has to be chosen before it starts, and the report is
/// what the user came for. Splitting those across three surfaces would leave
/// three places to look for the answer to "what happened to my folder?".
pub(in crate::app) struct CacheImportDialog {
    /// The cache workspace the tags come out of. Resolved when the window opens,
    /// so focusing another workspace mid-run still gives the import that was
    /// asked for.
    pub(in crate::app) kit: KitId,
    /// Tag-name prefix. `""` is the whole cache.
    pub(in crate::app) prefix: String,
    /// How many tags sit under `prefix`, before any reference is followed.
    pub(in crate::app) selected: usize,
    /// The open loose kits this could land in. Resolved once when the window
    /// opens: re-resolving every frame would move the list under the user's
    /// cursor, and a kit that closes mid-run is caught by the stamp instead.
    pub(in crate::app) targets: Vec<CacheImportTarget>,
    pub(in crate::app) target_index: usize,
    /// The game the cache's tags were built for, which the conversion reads
    /// them as. A monolithic cache does not say: Halo 3, ODST, Reach, Halo 4
    /// and Halo 2 Anniversary all build them. Set when the cache's groups fit
    /// one game only ([`detect_cache_games`]), else chosen by the user.
    pub(in crate::app) source_game: Option<GameId>,
    /// The games the cache's groups fit, offered as its game.
    pub(in crate::app) source_games: Vec<GameId>,
    /// The last run's outside references as a folder tree.
    pub(in crate::app) outside_tree: OutsideTree,
    /// Which of them the user has ticked, keyed by [`OutsideReference::key`].
    /// Rebuilt each time a run finishes, all ticked, because bringing
    /// everything the folder needs is the common answer and leaving something
    /// out is the deliberate one.
    pub(in crate::app) outside_picked: BTreeMap<String, bool>,
    /// Set when the window was opened for one tag rather than a folder.
    pub(in crate::app) single: Option<SingleTagImport>,
    /// Folder inside the target's tags root, or `None` for each tag's own path.
    ///
    /// Its own path is the default for both a folder and a single tag, and the
    /// window says why: every reference names the path the build gave a tag,
    /// and nothing rewrites those. A folder sent somewhere else keeps its shape
    /// under the folder that was picked; a single tag keeps only its name.
    pub(in crate::app) destination: Option<PathBuf>,
    /// Set while "A folder I choose" is selected. Separate from
    /// `destination`, because selecting the option is not picking a folder:
    /// filling one in for it put every tag at the top of the tags folder.
    pub(in crate::app) folder_mode: bool,
    /// What to do about tags the destination kit already holds.
    pub(in crate::app) replace: ReplaceChoice,
    /// Those tags, as a folder tree, once the scan has run.
    pub(in crate::app) conflicts: OutsideTree,
    /// Which of them to replace, keyed by [`TagEntry::key`].
    pub(in crate::app) conflict_picked: BTreeMap<String, bool>,
    /// Set while the scan for them is running, and again whenever the answer it
    /// gave stops being about the destination now selected.
    pub(in crate::app) conflicts_stale: bool,
    /// Set when the last scan failed. The answer is still stale, but the window
    /// waits to be asked again rather than rescanning every frame, which a scan
    /// that fails the same way each time turned into an endless loop.
    pub(in crate::app) conflicts_failed: bool,
    pub(in crate::app) scanning: bool,
    pub(in crate::app) running: bool,
    /// Set from the UI thread by Cancel; the worker reads it between tags.
    pub(in crate::app) cancel: Arc<AtomicBool>,
    pub(in crate::app) progress: Option<FolderConversionProgress>,
    pub(in crate::app) report: Option<FolderConversionReport>,
    pub(in crate::app) error: Option<String>,
}

/// The outside references arranged the way they are stored, so the question can
/// be answered at whatever depth the answer lives at.
///
/// The flat list this replaces grouped by the first two path segments, which is
/// readable but blunt: `objects/characters` is one tick and two thousand tags,
/// and wanting the elite but not the whole cast meant taking both or neither.
/// A folder here is a real folder, opens, and can be answered at any level down
/// to the individual tag.
///
/// Built once when a run reports, not per frame: a run can reach thousands of
/// references and the shape does not change while the answer is being given.
#[derive(Default)]
pub(in crate::app) struct OutsideTree {
    /// Folder path → the folders directly inside it.
    pub(in crate::app) folders: BTreeMap<String, BTreeSet<String>>,
    /// Folder path → the tags directly in it, as `(key, leaf name)`.
    pub(in crate::app) tags: BTreeMap<String, Vec<(String, String)>>,
    /// Folder path → how many tags its whole subtree holds.
    pub(in crate::app) totals: BTreeMap<String, usize>,
    /// The folders with no parent.
    pub(in crate::app) roots: BTreeSet<String>,
}

impl OutsideTree {
    /// Arrange a run's outside references into folders.
    pub(in crate::app) fn build(references: &[OutsideReference]) -> Self {
        let mut tree = Self::default();
        for reference in references {
            // A tag at the top with no folder of its own still needs one to
            // hang from, and an empty name is what the roots loop skips.
            let folder = tag_path::parent(&reference.display_path).unwrap_or_default().to_owned();
            let leaf = tag_path::name(&reference.display_path).to_owned();
            tree.tags
                .entry(folder.clone())
                .or_default()
                .push((reference.key.clone(), leaf));
            // Every ancestor, so a folder that only holds folders still appears.
            let mut path = folder.as_str();
            loop {
                *tree.totals.entry(path.to_owned()).or_default() += 1;
                match path.rsplit_once(tag_path::SEPARATOR) {
                    Some((parent, child)) => {
                        tree.folders
                            .entry(parent.to_owned())
                            .or_default()
                            .insert(child.to_owned());
                        path = parent;
                    }
                    None => {
                        if !path.is_empty() {
                            tree.roots.insert(path.to_owned());
                        }
                        break;
                    }
                }
            }
        }
        for tags in tree.tags.values_mut() {
            tags.sort();
        }
        tree
    }

    /// Every tag key at or under `folder`.
    pub(in crate::app) fn keys_under(&self, folder: &str) -> Vec<String> {
        let mut out = Vec::new();
        self.visit_keys_under(folder, |key| out.push(key.to_owned()));
        out
    }

    /// Call `visit` with every tag key at or under `folder`, borrowed.
    fn visit_keys_under(&self, folder: &str, mut visit: impl FnMut(&str)) {
        let mut pending = vec![folder.to_owned()];
        while let Some(path) = pending.pop() {
            if let Some(tags) = self.tags.get(&path) {
                for (key, _) in tags {
                    visit(key);
                }
            }
            if let Some(children) = self.folders.get(&path) {
                for child in children {
                    pending.push(tag_path::join(&path, child));
                }
            }
        }
    }

    /// How many tags under `folder` are ticked, and how many there are.
    /// Drawn for every open folder every frame, so the keys are borrowed
    /// rather than cloned into a list first.
    pub(in crate::app) fn tally(
        &self,
        folder: &str,
        picked: &BTreeMap<String, bool>,
    ) -> (usize, usize) {
        let (mut chosen, mut total) = (0, 0);
        self.visit_keys_under(folder, |key| {
            total += 1;
            chosen += usize::from(picked.get(key).copied().unwrap_or(false));
        });
        (chosen, total)
    }
}

/// The one tag a single-tag import is for.
pub(in crate::app) struct SingleTagImport {
    /// The cache key, which is what the run converts.
    pub(in crate::app) key: String,
    /// Its path in the build, for the window to name it by.
    pub(in crate::app) display_path: String,
    /// The folder that path sits in, which is what a relocation strips so the
    /// tag lands as its bare name.
    pub(in crate::app) parent: String,
}

/// What the window has been told to do about tags the kit already has.
///
/// Separate from [`ReplacePolicy`] because the window holds a tick per tag and
/// the job wants the set: the user changes their mind about individual tags
/// several times before pressing Import, and rebuilding a `HashSet` each frame
/// to store an answer nobody has given yet is work for nothing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum ReplaceChoice {
    /// Overwrite whatever the kit has. What the importer always did.
    Always,
    /// Leave every tag the kit already has alone.
    Never,
    /// Replace the ones ticked in the conflict tree.
    Chosen,
}

/// One editing kit an import could land in.
pub(in crate::app) struct CacheImportTarget {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) label: String,
    pub(in crate::app) game: GameId,
    pub(in crate::app) tags_root: PathBuf,
}

impl CacheImportDialog {
    pub(in crate::app) fn target(&self) -> Option<&CacheImportTarget> {
        self.targets.get(self.target_index)
    }

    /// Whether a kit of `game` can take this cache's tags: one of the
    /// cache's own game, the same profile at another byte order, or one a
    /// conversion from the cache's game reaches. Unknown until the cache's
    /// game is.
    pub(in crate::app) fn takes_tags(&self, game: GameId) -> bool {
        self.source_game.is_some_and(|source| {
            source == game
                || blam_tags::convert::conversion_pair_supported(source.as_str(), game.as_str())
        })
    }

    /// The scan's answer is about another target, destination or set of tags
    /// now, so it has to be asked again. A failure is forgotten too: what
    /// failed was a question about what was selected then.
    pub(in crate::app) fn mark_conflicts_stale(&mut self) {
        self.conflicts_stale = true;
        self.conflicts_failed = false;
    }

    /// Why Import cannot start yet, or `None` when it can.
    ///
    /// `first_pass` is false for the run that brings outside references, which
    /// lands them at their own paths whatever folder was chosen.
    pub(in crate::app) fn import_blocker(&self, first_pass: bool) -> Option<&'static str> {
        let Some(target) = self.target() else {
            return Some("There is no kit to import into");
        };
        if self.source_game.is_none() {
            return Some("Choose the game this cache was built for first");
        }
        if !self.takes_tags(target.game) {
            return Some("That kit's game cannot take this cache's tags");
        }
        if first_pass && self.folder_mode && self.destination.is_none() {
            return Some("Choose a folder first");
        }
        // The picks are an answer about what the kit held when the scan ran;
        // without a current one, a run would keep every tag the user meant to
        // pick from, or apply picks made for another kit.
        if self.replace == ReplaceChoice::Chosen && (self.scanning || self.conflicts_stale) {
            return Some(if self.conflicts_failed {
                "Checking what the kit already has failed; check again first"
            } else {
                "Wait for the check of what the kit already has to finish"
            });
        }
        None
    }
}

impl Baboon {
    /// Open the window for a folder in the active cache workspace.
    ///
    /// Refuses up front rather than opening an empty window: with no loose kit
    /// loaded there is nowhere for the tags to go, and finding that out after
    /// choosing a folder is a worse way to learn it.
    pub(in crate::app) fn open_cache_import_dialog(&mut self, prefix: String) {
        if self.dialogs.get::<CacheImportDialog>().is_some() {
            self.model.status = "A cache import is already open".to_owned();
            return;
        }
        let kit = self.model.active_kit_id();
        let Some(source_data) = self.model.source() else {
            return;
        };
        if !matches!(source_data.source, TagSource::MonolithicCache { .. }) {
            self.model.status = "This is not a monolithic cache workspace".to_owned();
            return;
        }
        let selected = source_data
            .entries
            .iter()
            .filter(|entry| cache_entry_is_under(entry, &prefix))
            .count();
        if selected == 0 {
            self.model.status = format!("{prefix} holds no tags to import");
            return;
        }
        let source_games = detect_cache_games(&source_data.entries);
        let targets = self.model.cache_import_targets();
        if targets.is_empty() {
            self.model.status = "Open the editing kit these tags should land in first — File › Load \
                 Folder"
                .to_owned();
            return;
        }
        let source_game = match source_games.as_slice() {
            [only] => Some(*only),
            _ => None,
        };
        let target_index = first_target_for(&targets, source_game);
        self.dialogs.open(CacheImportDialog {
            kit,
            prefix,
            selected,
            targets,
            target_index,
            source_game,
            source_games,
            outside_tree: OutsideTree::default(),
            outside_picked: BTreeMap::new(),
            single: None,
            destination: None,
            folder_mode: false,
            replace: ReplaceChoice::Always,
            conflicts: OutsideTree::default(),
            conflict_picked: BTreeMap::new(),
            conflicts_stale: true,
            conflicts_failed: false,
            scanning: false,
            running: false,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: None,
            report: None,
            error: None,
        });
    }

    /// Open the window for one tag in the active cache workspace.
    ///
    /// Same window as the folder import, seeded with a single tag and a
    /// destination the user chooses. Sharing the window rather than adding
    /// another keeps one place to read what happened, and a single tag can
    /// still reach for others -- the outside-reference question is the same
    /// question whether one tag asked it or a thousand.
    pub(in crate::app) fn open_cache_import_dialog_for_tag(&mut self, key: String) {
        if self.dialogs.get::<CacheImportDialog>().is_some() {
            self.model.status = "A cache import is already open".to_owned();
            return;
        }
        let kit = self.model.active_kit_id();
        let Some(source_data) = self.model.source() else {
            return;
        };
        if !matches!(source_data.source, TagSource::MonolithicCache { .. }) {
            self.model.status = "This is not a monolithic cache workspace".to_owned();
            return;
        }
        let Some(entry) = source_data.entries.iter().find(|entry| entry.key == key) else {
            self.model.status = "That tag is no longer in this cache".to_owned();
            return;
        };
        let display_path = entry.display_path.clone();
        let source_games = detect_cache_games(&source_data.entries);
        let targets = self.model.cache_import_targets();
        if targets.is_empty() {
            self.model.status = "Open the editing kit this tag should land in first — File › Load Folder"
                .to_owned();
            return;
        }
        let source_game = match source_games.as_slice() {
            [only] => Some(*only),
            _ => None,
        };
        let target_index = first_target_for(&targets, source_game);
        self.dialogs.open(CacheImportDialog {
            kit,
            prefix: display_path.clone(),
            selected: 1,
            targets,
            target_index,
            source_game,
            source_games,
            outside_tree: OutsideTree::default(),
            outside_picked: BTreeMap::new(),
            single: Some(SingleTagImport {
                key,
                parent: tag_path::parent(&display_path).unwrap_or_default().to_owned(),
                display_path,
            }),
            destination: None,
            folder_mode: false,
            replace: ReplaceChoice::Always,
            conflicts: OutsideTree::default(),
            conflict_picked: BTreeMap::new(),
            conflicts_stale: true,
            conflicts_failed: false,
            scanning: false,
            running: false,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: None,
            report: None,
            error: None,
        });
    }


}

impl Baboon {
    /// Start the run the window has been configured for.
    ///
    /// Everything the worker needs is resolved here, on the UI thread, and moved
    /// in: the entry list, the destination, the kit roots. The worker never
    /// reaches back into the application, which is what lets the user carry on
    /// editing while thousands of tags convert.
    /// `only` names the tags to convert instead of the folder — the second run,
    /// after the user has seen what the folder reached for and ticked which of
    /// it to bring.
    pub(in crate::app) fn start_cache_import(&mut self, ctx: &egui::Context, only: Option<HashSet<String>>) {
        // The kit the tags are written into is the one that has to be
        // writable. This used to check the cache they are read from, so a
        // read-only destination was written to anyway.
        let destination = self
            .dialogs
            .get::<CacheImportDialog>()
            .and_then(|dialog| dialog.target())
            .map(|target| self.model.kit_index(target.kit));
        match destination {
            Some(None) => {
                self.model.status = "The kit this import was going into has closed".to_owned();
                return;
            }
            Some(Some(index)) if self.refuse_read_only_edit(index) => return,
            _ => {}
        }
        let Some(dialog) = self.dialogs.get::<CacheImportDialog>() else {
            return;
        };
        if dialog.running {
            return;
        }
        if let Some(blocker) = dialog.import_blocker(only.is_none()) {
            self.model.status = blocker.to_owned();
            return;
        }
        let Some(target) = dialog.target() else {
            return;
        };
        let (kit, prefix) = (dialog.kit, dialog.prefix.clone());
        // A single-tag run converts that tag on the first pass; a second pass
        // for its references is the same as any other, and lands them at their
        // own paths, because that is where the references point.
        let single_seed = match (dialog.single.as_ref(), only.is_none()) {
            (Some(single), true) => Some(HashSet::from([single.key.clone()])),
            _ => None,
        };
        // A second pass brings the references the first one reached for, and
        // those land at their own paths whatever the first pass chose: a
        // reference names the path the build gave it, so a shader moved into
        // the folder that needed it is a shader the next tag will not find.
        let destination = match (dialog.destination.as_ref(), only.is_none()) {
            (Some(root), true) => CacheDestination::Folder {
                root: root.clone(),
                strip: match dialog.single.as_ref() {
                    Some(single) => single.parent.clone(),
                    None => prefix.clone(),
                },
            },
            _ => CacheDestination::OwnPath,
        };
        let replace = match dialog.replace {
            ReplaceChoice::Always => ReplacePolicy::Always,
            ReplaceChoice::Never => ReplacePolicy::Never,
            // Only the ticked ones. A tag the kit does not have is not in this
            // set and does not need to be -- nothing is being replaced, so
            // nothing has to be allowed.
            ReplaceChoice::Chosen => ReplacePolicy::Chosen(
                dialog
                    .conflict_picked
                    .iter()
                    .filter(|(_, wanted)| **wanted)
                    .map(|(key, _)| key.clone())
                    .collect(),
            ),
        };
        let (target_game, target_tags_root) = (target.game.as_str().to_owned(), target.tags_root.clone());
        // `import_blocker` has refused a run with no game chosen.
        let Some(source_game) = dialog.source_game.map(|game| game.as_str().to_owned()) else {
            return;
        };
        let cancel = dialog.cancel.clone();
        cancel.store(false, Ordering::Relaxed);

        let Some(index) = self.model.kit_index(kit) else {
            self.model.status = "The cache this import reads from has closed".to_owned();
            return;
        };
        let Some(source_data) = self.model.kits[index].source.as_ref() else {
            return;
        };
        // Cloning the source shares the open cache rather than reopening it:
        // `TagSource::MonolithicCache` holds it behind an `Arc`.
        let source = source_data.source.clone();
        let names = source_data.names.clone();
        // The whole cache, not just the folder. The worker filters for the seed
        // and keeps the rest as the index a followed reference resolves through.
        let entries = source_data.entries.to_vec();
        let stamp = KitStamp {
            kit,
            generation: self.model.kits[index].generation,
        };
        // The cache's own game, as detected or chosen: a monolithic cache is
        // not Reach's alone (H3, ODST, Reach, Halo 4 and H2A all build them),
        // so taking the destination's game read another game's tags as the
        // destination's. When the two are the same, the pair is legal here
        // only because the source is big-endian; see
        // `blam_tags::convert::analyze_conversion_inner`.
        let job = FolderConversionJob {
            source,
            names,
            scope: FolderConversionScope::CacheSubtree {
                prefix,
                entries,
                seed: match (only, single_seed) {
                    (Some(keys), _) | (None, Some(keys)) => CacheSeed::Keys(keys),
                    (None, None) => CacheSeed::Folder,
                },
                destination,
            },
            source_game,
            target_game,
            target_tags_root,
            templates_root: None,
            kit_roots: self
                .model.prefs
                .editing_kit_paths
                .iter()
                .map(|(game, root)| (game.clone(), import_tags_root(root)))
                .collect(),
            accept_loss: false,
            replace,
            only: None,
            cancel,
        };
        if let Some(dialog) = self.dialogs.get_mut::<CacheImportDialog>() {
            dialog.running = true;
            dialog.report = None;
            dialog.error = None;
            dialog.progress = Some(FolderConversionProgress {
                run: super::conversion::run_id(&dialog.cancel),
                phase: "Preparing".to_owned(),
                current: String::new(),
                processed: 0,
                total: 0,
                converted: 0,
                failed: 0,
            });
        }
        self.model.status = "Importing cache tags".to_owned();
        let tx = self.tx.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::CacheImportFinished { stamp, result: run_folder_conversion_job(&job, &tx) },
            move |_| WorkerMessage::CacheImportFinished {
                stamp,
                result: Err("The cache import worker crashed".to_owned()),
            },
        );
    }

    pub(in crate::app) fn handle_cache_import_progress(
        &mut self,
        progress: FolderConversionProgress,
    ) -> bool {
        if let Some(dialog) = self.dialogs.get_mut::<CacheImportDialog>()
            && dialog.running
            && super::conversion::run_id(&dialog.cancel) == progress.run
        {
            dialog.progress = Some(progress);
        }
        false
    }

    /// Find out which of the tags this import would write the kit already has.
    ///
    /// Predicted from the cache entry rather than measured by converting:
    /// asking properly would mean converting every tag twice, and a cache
    /// import is a byte-order upgrade, so a tag's group -- and therefore its
    /// extension -- is the same on both sides. Where the prediction is wrong
    /// the run errs towards keeping: [`ReplacePolicy::Chosen`] is keyed by the
    /// source tag, so a tag whose extension turned out to differ is one that
    /// was not at the path the scan checked, and so was never at risk.
    pub(in crate::app) fn scan_cache_import_conflicts(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialogs.get::<CacheImportDialog>() else {
            return;
        };
        let Some(target) = dialog.target() else {
            return;
        };
        if dialog.running || dialog.scanning {
            return;
        }
        let tags_root = target.tags_root.clone();
        let destination = match dialog.destination.as_ref() {
            Some(root) => CacheDestination::Folder {
                root: root.clone(),
                strip: match dialog.single.as_ref() {
                    Some(single) => single.parent.clone(),
                    None => dialog.prefix.clone(),
                },
            },
            None => CacheDestination::OwnPath,
        };
        let (kit, prefix) = (dialog.kit, dialog.prefix.clone());
        let single = dialog.single.as_ref().map(|single| single.key.clone());
        let Some(index) = self.model.kit_index(kit) else {
            return;
        };
        let Some(source_data) = self.model.kits[index].source.as_ref() else {
            return;
        };
        let entries = source_data
            .entries
            .iter()
            .filter(|entry| match single.as_ref() {
                Some(key) => &entry.key == key,
                None => cache_entry_is_under(entry, &prefix),
            })
            .cloned()
            .collect::<Vec<_>>();
        let stamp = KitStamp {
            kit,
            generation: self.model.kits[index].generation,
        };
        if let Some(dialog) = self.dialogs.get_mut::<CacheImportDialog>() {
            dialog.scanning = true;
            dialog.conflicts_stale = false;
            dialog.conflicts_failed = false;
        }
        // A scan that panicked used to leave the dialog scanning for good,
        // which also refuses the import itself.
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let mut conflicts = Vec::new();
                for entry in &entries {
                    let TagEntryLocation::Monolithic { name, group_tag } = &entry.location else {
                        continue;
                    };
                    let extension = entry
                        .group_name
                        .clone()
                        .or_else(|| group_tag_to_extension(*group_tag).map(str::to_owned));
                    let Some(extension) = extension else { continue };
                    // Appended, as the run writes it: a cache name has no
                    // extension, and a dot in it is part of the name.
                    let relative = append_extension(destination.place(name), &extension);
                    if !tags_root.join(&relative).exists() {
                        continue;
                    }
                    conflicts.push(OutsideReference {
                        key: entry.key.clone(),
                        display_path: tag_path::relative_tag_path(&relative),
                    });
                }
                WorkerMessage::CacheImportConflicts {
                    stamp,
                    conflicts: Ok(conflicts),
                }
            },
            move |error| WorkerMessage::CacheImportConflicts {
                stamp,
                conflicts: Err(format!("Checking for existing tags failed: {error}")),
            },
        );
    }

    /// Take the scan's answer, ticked, because replacing is what the importer
    /// has always done and keeping something is the deliberate choice.
    pub(in crate::app) fn handle_cache_import_conflicts(
        &mut self,
        stamp: KitStamp,
        conflicts: Result<Vec<OutsideReference>, String>,
    ) -> bool {
        let Some(dialog) = self.dialogs.get_mut::<CacheImportDialog>() else {
            return false;
        };
        if dialog.kit != stamp.kit {
            return false;
        }
        dialog.scanning = false;
        let conflicts = match conflicts {
            Ok(conflicts) => conflicts,
            Err(error) => {
                // Left stale, so an import waits for a current answer, but
                // marked failed so the window asks before scanning again.
                dialog.conflicts_stale = true;
                dialog.conflicts_failed = true;
                dialog.error = Some(error);
                return true;
            }
        };
        dialog.conflict_picked = conflicts
            .iter()
            .map(|conflict| (conflict.key.clone(), true))
            .collect();
        dialog.conflicts = OutsideTree::build(&conflicts);
        true
    }

    pub(in crate::app) fn handle_cache_import_finished(
        &mut self,
        stamp: KitStamp,
        result: Result<FolderConversionReport, String>,
        ctx: &egui::Context,
    ) -> bool {
        // The stamp is the cache workspace's, the one the tags were read
        // from: the outside-reference tree names that cache's keys, so a
        // report from a cache that has since closed or been reloaded would
        // attach those keys to whatever workspace holds that slot now.
        // The run is over whatever became of its kit, and its window waits on
        // this to close: cleared after the stale check, a run that outlived a
        // reload or a periodic refresh left it "running" for good.
        let target_kit = self.dialogs.get_mut::<CacheImportDialog>().and_then(|dialog| {
            dialog.running = false;
            dialog.progress = None;
            // The kit holds what the run just wrote, so the tags it already
            // has are not the tags it had a minute ago -- and a second pass
            // over the references is asked for from this same window.
            dialog.mark_conflicts_stale();
            dialog.target().map(|target| target.kit)
        });
        // The destination gained files this application did not write through
        // its own document layer, so its browser index is stale. That holds
        // whatever became of the cache, so it is refreshed before the cache's
        // stamp is consulted; a destination that has closed is skipped.
        if result.is_ok()
            && let Some(kit) = target_kit.filter(|kit| self.model.kit_index(*kit).is_some())
        {
            self.refresh_after_import(kit, ctx);
        }
        if self.model.resolve_stamp(stamp).is_none() {
            self.model.status =
                "The import finished after its workspace changed, so its report isn't shown.".to_owned();
            return false;
        }
        let Some(dialog) = self.dialogs.get_mut::<CacheImportDialog>() else {
            return false;
        };
        match result {
            Ok(report) => {
                // All ticked: bringing what the folder needs is the common
                // answer, and leaving something out is the deliberate one.
                dialog.outside_tree = OutsideTree::build(&report.outside_references);
                dialog.outside_picked = report
                    .outside_references
                    .iter()
                    .map(|reference| (reference.key.clone(), true))
                    .collect();
                self.model.status = format!(
                    "Imported {} tag(s), {} failed, {} held back{}",
                    report.converted_count(),
                    report.failed_count(),
                    report.held_back.len(),
                    if report.cancelled { " (cancelled)" } else { "" },
                );
                dialog.report = Some(report);
            }
            Err(error) => {
                self.model.status = format!("Cache import failed: {error}");
                dialog.error = Some(error);
            }
        }
        false
    }
}

/// The games whose MCC engines build monolithic caches (their tools and
/// sapiens carry the `blob_index.dat` reader).
pub(in crate::app) const MONOLITHIC_CACHE_GAMES: [GameId; 5] = [
    GameId::Halo3,
    GameId::Halo3Odst,
    GameId::HaloReach,
    GameId::Halo4,
    GameId::Halo2Amp,
];

/// The games a monolithic cache holding `entries` could have been built
/// for: those whose definitions name every group its tags are of. One game
/// settles it; several (or none) leave it to the user.
pub(in crate::app) fn detect_cache_games(entries: &[TagEntry]) -> Vec<GameId> {
    let groups: BTreeSet<u32> = entries.iter().map(|entry| entry.group_tag).collect();
    let definitions = crate::core::bundled::locate_definitions_root();
    MONOLITHIC_CACHE_GAMES
        .into_iter()
        .filter(|&game| {
            TagNameIndex::load_game(&definitions, game).is_ok_and(|names| {
                groups.iter().all(|&group| names.name_for(group).is_some())
            })
        })
        .collect()
}

/// The first of `targets` a cache of `source` can land in, or the first of
/// all when its game is not known yet.
fn first_target_for(targets: &[CacheImportTarget], source: Option<GameId>) -> usize {
    source
        .and_then(|source| {
            targets.iter().position(|target| {
                target.game == source
                    || blam_tags::convert::conversion_pair_supported(
                        source.as_str(),
                        target.game.as_str(),
                    )
            })
        })
        .unwrap_or(0)
}

impl Model {
    /// Every open loose workspace with a detected game, as somewhere to land.
    ///
    /// Loose only, and for the same reason Import Tags is: a cache is read-only
    /// and a Campaign Evolved container is a set of packages rather than files.
    /// Ordered by label so the list does not shuffle between openings.
    fn cache_import_targets(&self) -> Vec<CacheImportTarget> {
        let mut targets: Vec<CacheImportTarget> = self
            .kits
            .iter()
            .filter_map(|kit| {
                let source = kit.source.as_ref()?;
                let TagSource::LooseFolder { root, game, .. } = &source.source else {
                    return None;
                };
                Some(CacheImportTarget {
                    kit: kit.id,
                    label: source.label.clone(),
                    game: (*game)?,
                    tags_root: root.clone(),
                })
            })
            .collect();
        targets.sort_by(|left, right| left.label.cmp(&right.label));
        targets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cache workspace, and a loose Halo 3 kit at `/ek/H3EK/tags` to import
    /// into, with the window open on the pair.
    fn importing_into_a_loose_kit() -> Baboon {
        let mut app = Baboon::for_test();
        let cache = app.model.kits[0].id;
        let target = app.add_kit();
        let game = GameId::from_id("halo3_mcc");
        app.install_loaded_source(LoadedSourceData {
            label: "H3EK".to_owned(),
            source: TagSource::LooseFolder {
                root: PathBuf::from("/ek/H3EK/tags"),
                game,
                definitions_root: PathBuf::new(),
            },
            names: TagNameIndex::default(),
            game,
            entries: Vec::new().into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        });
        app.dialogs.open(CacheImportDialog {
            kit: cache,
            prefix: String::new(),
            selected: 0,
            targets: vec![CacheImportTarget {
                kit: target,
                label: "H3EK".to_owned(),
                game: game.unwrap(),
                tags_root: PathBuf::from("/ek/H3EK/tags"),
            }],
            target_index: 0,
            // The cache is the destination's game, so the same-profile path.
            source_game: game,
            source_games: game.into_iter().collect(),
            outside_tree: OutsideTree::default(),
            outside_picked: BTreeMap::new(),
            single: None,
            destination: None,
            folder_mode: false,
            replace: ReplaceChoice::Always,
            conflicts: OutsideTree::default(),
            conflict_picked: BTreeMap::new(),
            conflicts_stale: true,
            conflicts_failed: false,
            scanning: false,
            running: false,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: None,
            report: None,
            error: None,
        });
        app
    }

    /// A cache's tags are read as the game that built it, which the window
    /// has to know before a run: taking the destination's game read another
    /// game's cache as the destination's own.
    #[test]
    fn an_import_waits_for_the_caches_game() {
        let mut app = importing_into_a_loose_kit();
        let dialog = app.dialogs.get_mut::<CacheImportDialog>().unwrap();
        assert_eq!(dialog.import_blocker(true), None, "a Halo 3 cache into a Halo 3 kit");
        dialog.source_game = None;
        assert_eq!(
            dialog.import_blocker(true),
            Some("Choose the game this cache was built for first")
        );
        assert!(!dialog.takes_tags(GameId::Halo3));
        dialog.source_game = Some(GameId::Halo4);
        assert!(dialog.takes_tags(GameId::Halo3), "a reviewed conversion reaches it");
        // Campaign Evolved pairs with Reach alone.
        assert!(!dialog.takes_tags(GameId::CampaignEvolved));
    }

    /// The window opens on a kit the cache's game can reach, not just the
    /// first one listed.
    #[test]
    fn the_first_target_is_one_the_caches_game_reaches() {
        let target = |game| CacheImportTarget {
            kit: KitId(0),
            label: String::new(),
            game,
            tags_root: PathBuf::new(),
        };
        let targets = [target(GameId::CampaignEvolved), target(GameId::Halo4)];
        assert_eq!(first_target_for(&targets, Some(GameId::Halo4)), 1);
        assert_eq!(first_target_for(&targets, None), 0);
    }

    /// The destination is what has to be writable. The check used to look at
    /// the cache the tags come from, so a kit set read-only was written to.
    #[test]
    fn a_read_only_destination_refuses_the_import() {
        let mut app = importing_into_a_loose_kit();
        app.model.prefs.custom_editing_kit_profiles = vec![crate::app::prefs::CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: true,
            git_tracked: false,
            id: "00000000-0000-4000-8000-000000000001".to_owned(),
            name: "H3EK".to_owned(),
            game: "halo3_mcc".to_owned(),
            root: PathBuf::from("/ek/H3EK"),
            icon: None,
            tags_folder: None,
            data_folder: None,
        }];
        assert!(app.model.editing_kit_is_read_only(1));

        app.start_cache_import(&egui::Context::default(), None);

        assert!(app.model.status.contains("read-only"), "{}", app.model.status);
        assert!(!app.dialogs.get::<CacheImportDialog>().unwrap().running);
    }

    /// A destination closed while the window was up is not written to.
    #[test]
    fn a_closed_destination_refuses_the_import() {
        let mut app = importing_into_a_loose_kit();
        let target = app.model.kits[1].id;
        app.remove_kit(target);

        app.start_cache_import(&egui::Context::default(), None);

        assert_eq!(app.model.status, "The kit this import was going into has closed");
        assert!(!app.dialogs.get::<CacheImportDialog>().unwrap().running);
    }

    fn reference(path: &str) -> OutsideReference {
        OutsideReference {
            key: format!("cache:bitm:{path}"),
            display_path: path.to_owned(),
        }
    }

    /// A folder holds what is under it, however deep that is.
    ///
    /// The point of the tree over the flat list it replaced: `objects` counting
    /// only the tags directly inside it would report two thousand tags as none,
    /// and ticking it would bring nothing.
    #[test]
    fn a_folder_counts_and_carries_its_whole_subtree() {
        let tree = OutsideTree::build(&[
            reference("objects\\characters\\elite\\elite.biped"),
            reference("objects\\characters\\elite\\bitmaps\\elite_diffuse.bitmap"),
            reference("objects\\weapons\\rifle\\assault_rifle.weapon"),
            reference("fx\\decals\\scorch.bitmap"),
        ]);

        assert_eq!(
            tree.roots.iter().cloned().collect::<Vec<_>>(),
            ["fx", "objects"]
        );
        assert_eq!(tree.totals.get("objects").copied(), Some(3));
        assert_eq!(
            tree.totals.get("objects\\characters\\elite").copied(),
            Some(2)
        );
        assert_eq!(tree.keys_under("objects").len(), 3);
        assert_eq!(tree.keys_under("objects\\weapons").len(), 1);
        // The leaves hang off the folder that actually holds them, not off the
        // first two segments the old grouping used.
        assert_eq!(
            tree.tags
                .get("objects\\characters\\elite")
                .map(|tags| tags.len()),
            Some(1),
        );
    }

    /// A folder's tick reports how much of it is chosen, not just whether any is.
    #[test]
    fn a_partly_chosen_folder_says_so() {
        let references = [
            reference("objects\\characters\\elite\\elite.biped"),
            reference("objects\\characters\\elite\\bitmaps\\elite_diffuse.bitmap"),
            reference("objects\\weapons\\rifle\\assault_rifle.weapon"),
        ];
        let tree = OutsideTree::build(&references);
        let mut picked: BTreeMap<String, bool> =
            references.iter().map(|r| (r.key.clone(), false)).collect();

        assert_eq!(tree.tally("objects", &picked), (0, 3));
        picked.insert(references[0].key.clone(), true);
        assert_eq!(tree.tally("objects", &picked), (1, 3));
        assert_eq!(tree.tally("objects\\characters", &picked), (1, 2));
        assert_eq!(tree.tally("objects\\weapons", &picked), (0, 1));
        for wanted in picked.values_mut() {
            *wanted = true;
        }
        assert_eq!(tree.tally("objects", &picked), (3, 3));
    }

    /// A tag with no folder still lands somewhere the window can draw it.
    #[test]
    fn a_tag_at_the_top_is_not_lost() {
        let tree = OutsideTree::build(&[reference("globals.globals")]);
        assert!(tree.roots.is_empty());
        assert_eq!(tree.tags.get("").map(|tags| tags.len()), Some(1));
        assert_eq!(tree.keys_under("").len(), 1);
    }
}
