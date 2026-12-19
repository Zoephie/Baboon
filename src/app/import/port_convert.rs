//! Port Tags for another game's tags. They are converted into a staging
//! folder first, and the port then reviews and copies the converted tags as
//! it would a same-game source: the same Conflicts, Missing References,
//! journal and Undo. What doesn't convert is listed under Can't Port, and
//! what converts but leaves fields behind (anything the kit's game has no
//! place for, audited or not) under Field Losses. The rest come across in
//! full, and the window says so: most of a near game's tags do.
//!
//! The conversion run is the folder job's (`conversion`), pointed at the
//! staging folder but taking its layouts from the destination kit.
//!
//! Include These converts the referenced tags too, only once it is chosen:
//! what the converted tags need from the source's kit that the destination
//! hasn't got, and what those need in turn. They land in the same staging
//! folder at their own paths, so the review finds them there as it would in
//! a same-game source, and what doesn't convert joins Can't Port.

use crate::core::format::TagNameIndexExt as _;
use super::*;
use crate::core::tag_key::key_identity;
use std::collections::VecDeque;
use std::sync::atomic::AtomicU64;

/// What a staging run converted: the source and its game, and the kit and
/// game it was converted for. A run is only ever taken by a window porting
/// that source into that kit, so a slow run for one kit can't be handed to
/// a window opened later in another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct StageKey {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) target_game: GameId,
    pub(in crate::app) input: String,
    pub(in crate::app) source_game: GameId,
    /// The source's files as they were resolved (`source_stamp`): a tag
    /// saved in the source since makes a new conversion.
    pub(in crate::app) stamp: u64,
}

#[cfg(test)]
impl Default for StageKey {
    fn default() -> Self {
        Self {
            kit: KitId(0),
            target_game: GameId::Halo3,
            input: String::new(),
            source_game: GameId::Halo3,
            stamp: 0,
        }
    }
}

/// Stops a staging or Include These run once the window lets go of it:
/// closed, or a newer run started in its place. Without it a whole kit's
/// conversion would keep going for nothing.
pub(in crate::app) struct StopOnDrop(Arc<AtomicBool>);

impl StopOnDrop {
    /// A guard that sets `flag` once it is let go of.
    pub(in crate::app) fn new(flag: Arc<AtomicBool>) -> Self {
        Self(flag)
    }

    /// Whether this guards the run `run` names.
    pub(in crate::app) fn guards(&self, run: usize) -> bool {
        super::conversion::run_id(&self.0) == run
    }
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// A source tag that doesn't convert, and why.
pub(in crate::app) struct CantPort {
    /// The tag's path in its own kit.
    pub(in crate::app) path: String,
    pub(in crate::app) why: String,
}

/// A source tag that converts but leaves fields behind.
pub(in crate::app) struct FieldLoss {
    /// The tag's path in its own kit.
    pub(in crate::app) path: String,
    /// The fields, by path without element numbers, with why each is lost.
    pub(in crate::app) fields: Vec<LostField>,
    /// The converted copy in the staging folder, which the review ports:
    /// unticked there, the tag leaves this list too.
    pub(in crate::app) output: Option<PathBuf>,
    /// The port carries the BSP's render geometry, with other work still needed.
    pub(in crate::app) render_only_bsp: bool,
}

pub(super) const RENDER_ONLY_BSP_LIMITS: &str =
    "Collision, partition data, and baked lightmaps are not rebuilt. \
     Shader paths are kept; materials need Halo 3 render methods.";

/// A staging folder, removed once nothing holds it: the window's staged
/// conversion, and an Include These run still converting into it.
pub(in crate::app) struct StagingFolder(PathBuf);

impl std::ops::Deref for StagingFolder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for StagingFolder {
    /// Renamed aside at once, removed on a background thread. The last
    /// holder is usually the UI thread in the middle of a frame, and a whole
    /// kit's staged conversion is thousands of files. The new name keeps the
    /// staging prefix and process id, so one a crash leaves half deleted is
    /// swept on the next start like any other.
    fn drop(&mut self) {
        let mut dead = self.0.clone().into_os_string();
        dead.push("-dead");
        let dead = PathBuf::from(dead);
        let doomed = if fs::rename(&self.0, &dead).is_ok() {
            dead
        } else if self.0.exists() {
            self.0.clone()
        } else {
            return;
        };
        crate::app::shell::worker::spawn_background("staging folder removal", move || {
            let _ = fs::remove_dir_all(&doomed);
        });
    }
}

/// The converted copy of a source, in a staging folder of its own. The
/// folder goes when this does, or when an Include These run into it ends,
/// whichever is later.
pub(in crate::app) struct Staged {
    pub(in crate::app) key: StageKey,
    dir: Arc<StagingFolder>,
    /// The converted copy of what was picked, inside the staging `tags`
    /// folder. `None` when none of it converted.
    pub(in crate::app) picked: Option<PathBuf>,
    pub(in crate::app) cant_port: Vec<CantPort>,
    pub(in crate::app) losses: Vec<FieldLoss>,
    /// How many tags converted with nothing left behind.
    pub(in crate::app) complete: usize,
    /// The `tags` folder the source sits in, where Include These finds the
    /// tags it references.
    pub(in crate::app) source_root: PathBuf,
    /// The referenced tags, once Include These has converted them.
    pub(in crate::app) included: Option<Included>,
    /// The tags converted by way of the games between.
    pub(in crate::app) routed: Vec<Routed>,
}

/// A tag the direct pair couldn't carry, converted by way of the games
/// between: it has been through more than one conversion.
#[derive(Clone, Debug)]
pub(in crate::app) struct Routed {
    /// The converted copy in the staging folder.
    pub(in crate::app) output: Option<PathBuf>,
    /// The games it passed through, in order, not counting either end.
    pub(in crate::app) via: Vec<GameId>,
}

impl Routed {
    fn of(file: &FolderConversionFileResult) -> Option<Self> {
        (file.route.len() > 2).then(|| Self {
            output: file.output.clone(),
            via: file.route[1..file.route.len() - 1]
                .iter()
                .filter_map(|game| GameId::from_id(game))
                .collect(),
        })
    }
}

/// A conversion report's files sorted into what couldn't port, what lost
/// fields, how many came across complete, and which went by way of the games
/// between. Paths are as `in_kit` puts them.
struct Tally {
    cant_port: Vec<CantPort>,
    losses: Vec<FieldLoss>,
    complete: usize,
    routed: Vec<Routed>,
}

impl Tally {
    fn of(report: &FolderConversionReport, in_kit: impl Fn(&str) -> String) -> Self {
        let mut tally = Tally { cant_port: Vec::new(), losses: Vec::new(), complete: 0, routed: Vec::new() };
        let halo2_to_halo3 = report.source_game == GameId::Halo2 && report.target_game == GameId::Halo3;
        for file in &report.files {
            tally.routed.extend(Routed::of(file));
            if file.status == FolderConversionFileStatus::Failed {
                tally.cant_port.push(CantPort {
                    path: in_kit(&file.source),
                    why: file.detail.clone(),
                });
                continue;
            }
            // This pair translates BSP render geometry only. Classify the written
            // output rather than parsing the converter's diagnostic prose.
            let render_only_bsp = halo2_to_halo3
                && matches!(
                    file.status, FolderConversionFileStatus::NativeLayout | FolderConversionFileStatus::GeneratedLayout
                )
                && file.output.as_ref().and_then(|path| path.extension())
                    .is_some_and(|ext| ext == "scenario_structure_bsp");
            if !file.left_behind.is_empty() || render_only_bsp {
                let mut fields = file.left_behind.clone();
                if render_only_bsp {
                    fields.insert(0, LostField {
                        path: "render geometry only".to_owned(),
                        why: RENDER_ONLY_BSP_LIMITS.to_owned(),
                    });
                }
                tally.losses.push(FieldLoss {
                    path: in_kit(&file.source),
                    fields,
                    output: file.output.clone(),
                    render_only_bsp,
                });
            } else {
                tally.complete += 1;
            }
        }
        tally
    }
}

/// How far apart two games' engines are, which sets how the Tag
/// Compatibility banner warns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum EngineGap {
    /// The same game: copied as they are.
    Same,
    /// One engine family, such as Halo 3 and ODST.
    Close,
    /// Neighbouring families, such as Halo 2 and Halo 3.
    Major,
    /// Two or more families apart, such as Halo 2 and Reach.
    Far,
    /// Baboon doesn't convert between them.
    Unsupported,
}

/// How far apart `source` and `target` are. Campaign Evolved, which only
/// converts with Reach, counts as a major difference.
pub(in crate::app) fn engine_gap(source: GameId, target: GameId) -> EngineGap {
    if source == target {
        return EngineGap::Same;
    }
    if !conversion_pair_supported(source.as_str(), target.as_str()) {
        return EngineGap::Unsupported;
    }
    match (source.engine_family(), target.engine_family()) {
        (Some(a), Some(b)) => match a.abs_diff(b) {
            0 => EngineGap::Close,
            1 => EngineGap::Major,
            _ => EngineGap::Far,
        },
        _ => EngineGap::Major,
    }
}

/// The referenced tags Include These converted, and how they came across.
#[derive(Default)]
pub(in crate::app) struct Included {
    pub(in crate::app) cant_port: Vec<CantPort>,
    pub(in crate::app) losses: Vec<FieldLoss>,
    pub(in crate::app) complete: usize,
    pub(in crate::app) routed: Vec<Routed>,
    /// The source-kit files it converted. They sit outside the picked
    /// source, so the source's own stamp doesn't cover them.
    pub(in crate::app) sources: Vec<PathBuf>,
    /// Those files as they were converted (`files_stamp`).
    pub(in crate::app) stamp: u64,
    /// `cant_port` as [`Staged::refused`] looks it up, built on first use:
    /// that runs for every visible Missing References row every frame, and
    /// scanning the rows each time cost allocations per row per row.
    pub(in crate::app) refused_index: std::sync::OnceLock<RefusedIndex>,
}

/// The identities of the tags Include These refused, and the stems of those
/// whose type the kit's game names differently (matched by path alone).
#[derive(Default)]
pub(in crate::app) struct RefusedIndex {
    exact: HashSet<String>,
    renamed_stems: HashSet<String>,
}

/// What a staged conversion was converted from, checked on the Port worker
/// just before anything is written: a tag saved in its kit since would
/// otherwise be ported as it was before.
pub(in crate::app) struct ConvertedFrom {
    source: PathBuf,
    stamp: u64,
    /// The Include These part, when the port takes it.
    included: Option<(Vec<PathBuf>, u64)>,
}

impl ConvertedFrom {
    /// What the window's staged conversion read, if it has one.
    pub(in crate::app) fn of(dialog: &TagImportDialog) -> Option<Self> {
        let staged = dialog.staged()?;
        let facts = dialog.facts.as_ref()?;
        Some(Self {
            source: facts.path.clone(),
            stamp: staged.key.stamp,
            included: staged
                .taken(dialog.copy.include_missing)
                .map(|part| (part.sources.clone(), part.stamp)),
        })
    }

    /// Why the conversion can't be ported any more, if it can't.
    pub(in crate::app) fn changed(&self) -> Option<String> {
        if super::tags::source_stamp(&self.source) != self.stamp {
            return Some(format!(
                "{} changed after it was converted. Nothing was ported; pick it again to \
                 convert it as it is now.",
                self.source.display()
            ));
        }
        let (sources, stamp) = self.included.as_ref()?;
        (super::tags::files_stamp(sources) != *stamp).then(|| {
            "A tag Include These converted changed in its kit after it was converted. Nothing \
             was ported; pick the source again to convert it as it is now."
                .to_owned()
        })
    }
}

impl Staged {
    /// The Include These part, when the port takes it.
    fn taken(&self, include: bool) -> Option<&Included> {
        self.included.as_ref().filter(|_| include)
    }

    /// The tags converted by way of the games between, the referenced
    /// ones' too under Include These.
    pub(in crate::app) fn routed_rows(&self, include: bool) -> Vec<&Routed> {
        let extra = self.taken(include).map(|part| part.routed.as_slice()).unwrap_or_default();
        self.routed.iter().chain(extra).collect()
    }

    /// The tags left out, the referenced ones' too under Include These.
    pub(in crate::app) fn cant_port_rows(&self, include: bool) -> Vec<&CantPort> {
        let extra = self.taken(include).map(|part| part.cant_port.as_slice()).unwrap_or_default();
        self.cant_port.iter().chain(extra).collect()
    }

    /// The tags that leave fields behind, the referenced ones' too under
    /// Include These.
    pub(in crate::app) fn loss_rows(&self, include: bool) -> Vec<&FieldLoss> {
        let extra = self.taken(include).map(|part| part.losses.as_slice()).unwrap_or_default();
        self.losses.iter().chain(extra).collect()
    }

    /// How many tags come across in full, the referenced ones too under
    /// Include These.
    #[cfg(test)]
    pub(in crate::app) fn complete_count(&self, include: bool) -> usize {
        self.complete + self.taken(include).map_or(0, |part| part.complete)
    }

    /// Whether Include These tried a referenced tag and couldn't convert
    /// it. `path` is in the kit's game, named by `names`. A refused tag
    /// whose type the kit's game also has must match it exactly, so a
    /// refused `crate.physics_model` doesn't mark `crate.model`; one whose
    /// type the kit's game names differently matches by path alone.
    pub(in crate::app) fn refused(&self, path: &str, names: &TagNameIndex) -> bool {
        let Some(part) = self.included.as_ref() else {
            return false;
        };
        // `names` is the window's kit's, which is the same on every call for
        // one staged conversion, so the index built from it stays right.
        let index = part.refused_index.get_or_init(|| {
            let mut index = RefusedIndex::default();
            for row in &part.cant_port {
                index.exact.insert(key_identity(&row.path));
                let renamed = tag_path::split_extension(&row.path)
                    .is_some_and(|(_, extension)| names.group_tag_for(extension).is_none());
                if renamed {
                    index.renamed_stems.insert(key_identity(tag_path::without_extension(&row.path)));
                }
            }
            index
        });
        index.exact.contains(&key_identity(path))
            || index.renamed_stems.contains(&key_identity(tag_path::without_extension(path)))
    }
}

impl TagImportDialog {
    /// The source's tags are another game's, so the port converts them.
    pub(in crate::app) fn is_conversion(&self) -> bool {
        !self.is_copy()
    }

    /// Whether Baboon converts the source's game into the kit's.
    pub(in crate::app) fn conversion_supported(&self) -> bool {
        conversion_pair_supported(self.source_game.as_str(), self.target_game.as_str())
    }

    pub(in crate::app) fn stage_key(&self) -> StageKey {
        StageKey {
            kit: self.kit,
            target_game: self.target_game,
            input: self.resolved_input.clone(),
            source_game: self.source_game,
            stamp: self.facts.as_ref().map_or(0, |facts| facts.stamp),
        }
    }

    /// The staged conversion of the source in the window, once it is ready.
    pub(in crate::app) fn staged(&self) -> Option<&Staged> {
        self.copy.staged.as_ref().filter(|staged| staged.key == self.stage_key())
    }

    /// Whether the window should start converting the source: it is
    /// another game's, resolved, and not converted already.
    pub(in crate::app) fn stage_wanted(&self) -> bool {
        self.is_conversion()
            && self.conversion_supported()
            && self.facts_are_current()
            && self.facts.as_ref().is_some_and(|facts| facts.tag_files > 0)
            && self.copy.staging.is_none()
            && !self.copy.applying
            && self.staged().is_none()
            && self.copy.stage_failed.as_ref() != Some(&self.stage_key())
    }

    /// Whether Include These is converting for the source in the window. A
    /// run for one it has moved on from neither shows nor holds it up.
    pub(in crate::app) fn is_including(&self) -> bool {
        self.copy.including.as_ref() == Some(&self.stage_key())
    }

    /// Whether the window should convert the referenced tags: Include
    /// These is chosen for a conversion, and they haven't been yet.
    pub(in crate::app) fn include_wanted(&self) -> bool {
        self.is_conversion()
            && self.copy.include_missing
            && !self.is_including()
            && !self.copy.applying
            && self.staged().is_some_and(|staged| staged.included.is_none())
    }

    /// Where else the review counts a missing tag as the source's: its
    /// kit, for a conversion whose referenced tags aren't converted yet.
    /// They can be, so Include These is offered for them.
    pub(in crate::app) fn unconverted_source(&self) -> Option<PathBuf> {
        self.staged()
            .filter(|staged| staged.included.is_none())
            .map(|staged| staged.source_root.clone())
    }
}

/// Staging folders and owner locks are named `baboon-port-{pid}...`.
const STAGING_PREFIX: &str = "baboon-port-";

/// The file a Baboon keeps locked for as long as it runs, beside its
/// staging folders in `temp`: while it is locked, they're in use.
fn owner_lock_path(temp: &Path, pid: u32) -> PathBuf {
    temp.join(format!("{STAGING_PREFIX}{pid}.lock"))
}

/// Lock this process's owner file, once, and hold it until the process
/// ends, which releases it however that happens. Taken before the first
/// staging folder is made, so no sweep ever sees one of ours unowned.
fn hold_owner_lock() {
    static HELD: std::sync::OnceLock<Option<fs::File>> = std::sync::OnceLock::new();
    HELD.get_or_init(|| {
        let file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(owner_lock_path(&std::env::temp_dir(), std::process::id()))
            .ok()?;
        file.lock().ok()?;
        Some(file)
    });
}

/// Take out the staging folders a Baboon that crashed or was killed left
/// behind. Once per run, on a worker.
fn sweep_old_staging() {
    static SWEPT: std::sync::Once = std::sync::Once::new();
    SWEPT.call_once(|| sweep_staging_in(&std::env::temp_dir(), std::process::id()));
}

/// Take out the staging folders in `temp` whose Baboon isn't running: its
/// owner lock can be taken. A folder from a Baboon too old to hold one
/// goes once it is a day old, as before. The process `ours` is skipped.
fn sweep_staging_in(temp: &Path, ours: u32) {
    use std::time::Duration;
    let older_than = |path: &Path, age: Duration| {
        fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|modified| modified.elapsed().is_ok_and(|elapsed| elapsed > age))
    };
    // Whether `pid`'s Baboon has gone. Its lock is let go of straight away,
    // in case it is just starting up and about to take it.
    let gone = |pid: u32| -> bool {
        let lock = owner_lock_path(temp, pid);
        match fs::OpenOptions::new().write(true).open(&lock) {
            Ok(file) => file.try_lock().is_ok(),
            Err(_) => false,
        }
    };
    let Ok(entries) = fs::read_dir(temp) else {
        return;
    };
    // Per process, on first sight and before anything is removed: whether
    // it has a lock, and whether it has gone.
    let mut owners: HashMap<u32, (bool, bool)> = HashMap::new();
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix(STAGING_PREFIX) else {
            continue;
        };
        let Some(pid) = rest.split(['-', '.']).next().and_then(|pid| pid.parse::<u32>().ok()) else {
            continue;
        };
        if pid == ours {
            continue;
        }
        let path = entry.path();
        let (has_lock, gone) = *owners
            .entry(pid)
            .or_insert_with(|| (owner_lock_path(temp, pid).is_file(), gone(pid)));
        if path.extension().is_some_and(|extension| extension == "lock") {
            // A minute's grace, so a Baboon between making its lock file
            // and locking it doesn't lose the file it's about to lock.
            if gone && older_than(&path, Duration::from_secs(60)) {
                let _ = fs::remove_file(&path);
            }
        } else if (has_lock && gone) || (!has_lock && older_than(&path, Duration::from_secs(24 * 60 * 60))) {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

/// A fresh, empty staging folder.
fn staging_dir() -> PathBuf {
    hold_owner_lock();
    sweep_old_staging();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|time| time.as_nanos())
        .unwrap_or_default();
    std::env::temp_dir().join(format!(
        "{STAGING_PREFIX}{}-{stamp}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}

impl Baboon {
    /// Convert the source into a staging folder, on a worker.
    pub(in crate::app) fn stage_conversion(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialogs.get::<TagImportDialog>() else {
            return;
        };
        if !dialog.stage_wanted() {
            return;
        }
        let Some(facts) = dialog.facts.as_ref() else {
            return;
        };
        let key = dialog.stage_key();
        let layout = facts.layout.clone();
        let (source_game, target_game) = (dialog.source_game, dialog.target_game);
        let templates_root = dialog.target_tags_root.clone();
        let definitions_root = locate_definitions_root();
        // The window's own kit, which needn't be the one focused.
        let names = self
            .model
            .names_of(dialog.kit)
            .cloned()
            .unwrap_or_else(|| TagNameIndex::load_from_definitions(&definitions_root));
        let kit_roots = crate::app::kits::configured_tags_roots(&self.model.prefs);
        let cancel = Arc::new(AtomicBool::new(false));
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            // An Include These run for another source is of no use once
            // this one stages: let go of it, which stops it, rather than
            // leaving it converting the old source's references to the end.
            if dialog.copy.including.as_ref().is_some_and(|including| *including != key) {
                dialog.copy.including = None;
                dialog.copy.include_stop = None;
            }
            dialog.copy.staging = Some(key.clone());
            dialog.copy.stage_stop = Some(StopOnDrop(cancel.clone()));
            dialog.copy.review = None;
            dialog.copy.checked_for = None;
            dialog.copy.summary = None;
            dialog.progress = None;
            dialog.error = None;
        }
        let tx = self.tx.clone();
        let failed_key = key.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::ConversionStaged {
                result: stage_conversion_job(StageJob {
                    key: key.clone(),
                    layout,
                    source_game,
                    target_game,
                    templates_root,
                    kit_roots,
                    names,
                    tx,
                    cancel,
                }),
                key,
            },
            move |error| WorkerMessage::ConversionStaged {
                key: failed_key,
                result: Err(format!("Converting the tags failed: {error}")),
            },
        );
    }

    /// Convert the tags the staged ones reference, for Include These, on a
    /// worker. They land beside the staged tags.
    pub(in crate::app) fn include_conversion(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialogs.get::<TagImportDialog>() else {
            return;
        };
        if !dialog.include_wanted() {
            return;
        }
        let Some(staged) = dialog.staged() else {
            return;
        };
        let key = staged.key.clone();
        let job = IncludeJob {
            dir: staged.dir.clone(),
            source_root: staged.source_root.clone(),
            kit_root: dialog.target_tags_root.clone(),
            source_game: dialog.source_game,
            target_game: dialog.target_game,
            kit_roots: crate::app::kits::configured_tags_roots(&self.model.prefs),
            names: self
                .model
                .names_of(dialog.kit)
                .cloned()
                .unwrap_or_else(|| TagNameIndex::load_from_definitions(&locate_definitions_root())),
            tx: self.tx.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            dialog.copy.including = Some(key.clone());
            dialog.copy.include_stop = Some(StopOnDrop(job.cancel.clone()));
            dialog.copy.review = None;
            dialog.copy.checked_for = None;
            dialog.progress = None;
            dialog.error = None;
        }
        let failed_key = key.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::ConversionIncluded { result: include_job(&job), key },
            move |error| WorkerMessage::ConversionIncluded {
                key: failed_key,
                result: Err(format!("Converting the referenced tags failed: {error}")),
            },
        );
    }

    pub(in crate::app) fn handle_conversion_included(
        &mut self,
        key: &StageKey,
        result: Result<Included, String>,
    ) {
        let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() else {
            return;
        };
        // A run for a source the window has moved on from is dropped.
        if dialog.copy.including.as_ref() != Some(key) {
            return;
        }
        dialog.copy.including = None;
        dialog.progress = None;
        match result {
            Ok(included) => {
                if let Some(staged) = dialog.copy.staged.as_mut().filter(|staged| staged.key == *key) {
                    staged.included = Some(included);
                }
            }
            Err(error) => {
                // Back to unanswered, so the window doesn't try again at once.
                dialog.copy.include_missing = false;
                dialog.copy.missing_chosen = false;
                dialog.error = Some(error);
            }
        }
    }

    pub(in crate::app) fn handle_conversion_staged(
        &mut self,
        key: StageKey,
        result: Result<Staged, String>,
    ) {
        let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() else {
            return;
        };
        // A run for a source or game the window has moved on from is
        // dropped, and its folder with it.
        if dialog.copy.staging.as_ref() != Some(&key) {
            return;
        }
        dialog.copy.staging = None;
        dialog.progress = None;
        match result {
            Ok(staged) => dialog.copy.staged = Some(staged),
            Err(error) => {
                dialog.copy.stage_failed = Some(key);
                dialog.error = Some(error);
            }
        }
    }
}

struct StageJob {
    key: StageKey,
    layout: crate::core::kit_import::SourceLayout,
    source_game: GameId,
    target_game: GameId,
    templates_root: PathBuf,
    kit_roots: HashMap<String, PathBuf>,
    names: TagNameIndex,
    tx: std::sync::mpsc::Sender<WorkerMessage>,
    cancel: Arc<AtomicBool>,
}

/// Convert the picked tags into a new staging folder, at the paths they
/// have in their own kit, accepting what they lose but noting it.
fn stage_conversion_job(job: StageJob) -> Result<Staged, String> {
    let dir = staging_dir();
    let staged_tags = dir.join("tags");
    fs::create_dir_all(&staged_tags)
        .map_err(|error| format!("Could not make a folder to convert the tags in: {error}"))?;
    // Owned from here, so a failure below still clears the folder away.
    let mut staged = Staged {
        key: job.key,
        dir: Arc::new(StagingFolder(dir.clone())),
        picked: None,
        cant_port: Vec::new(),
        losses: Vec::new(),
        complete: 0,
        source_root: job.layout.tags_root.clone(),
        included: None,
        routed: Vec::new(),
    };
    let picked_rel = job.layout.picked_rel();
    let is_file = job.layout.picked.is_file();
    let landing = if is_file {
        tag_path::without_extension(&picked_rel).to_owned()
    } else {
        picked_rel.clone()
    };
    let plan = plan_folder_import(&job.layout.picked, &dir, &tag_path::join("tags", &landing))?;
    // A row's `source` is relative to the folder above the picked one.
    let above = tag_path::parent(&picked_rel).unwrap_or("").to_owned();
    let definitions_root = locate_definitions_root();
    let report = run_folder_conversion_job(
        &FolderConversionJob {
            source: TagSource::LooseFolder {
                root: plan.source_root,
                game: Some(job.source_game),
                definitions_root,
            },
            names: job.names,
            scope: FolderConversionScope::LooseSubtree {
                source_rel_path: plan.source_rel_path,
                destination_label: plan.destination_label,
                destination_parent: plan.destination_parent,
            },
            source_game: job.source_game,
            target_game: job.target_game,
            target_tags_root: staged_tags.clone(),
            templates_root: Some(job.templates_root),
            kit_roots: job.kit_roots,
            accept_loss: true,
            replace: ReplacePolicy::Always,
            only: None,
            cancel: job.cancel,
        },
        &job.tx,
    )?;
    // A whole `tags` folder's rows start with its own name.
    let whole = picked_rel.is_empty();
    let in_kit = |source: &str| {
        let source = if whole {
            source.split_once(tag_path::SEPARATOR).map_or(source, |(_, rest)| rest)
        } else {
            source
        };
        tag_path::join(&above, source)
    };
    let tally = Tally::of(&report, in_kit);
    staged.cant_port = tally.cant_port;
    staged.losses = tally.losses;
    staged.complete = tally.complete;
    staged.routed = tally.routed;
    let converted = report.converted_count() > 0;
    staged.picked = if !converted {
        None
    } else if is_file {
        report.files.iter().find_map(|file| file.output.clone())
    } else if whole {
        Some(staged_tags)
    } else {
        Some(staged_tags.join(tag_path::to_relative(&picked_rel)))
    };
    Ok(staged)
}

/// A conversion's source kit, asked for the tag a converted reference names.
///
/// A converted reference carries the destination game's group, but the
/// source kit holds the tag under its own game's extension, which differs
/// where a group was renamed between games (Campaign Evolved's `model` is
/// Gen3's `render_model`) or where conversion changed the group (a
/// `gbxmodel` becomes a model). So a reference is looked for by its stem:
/// every file beside it with that stem whose extension is a source group
/// landing in the reference's group.
pub(in crate::app) struct SourceCandidates {
    root: PathBuf,
    source_game: GameId,
    target_game: GameId,
    definitions_root: PathBuf,
    /// The source game's group names, loaded on first use: built on the UI
    /// thread, asked on a worker.
    source_names: std::cell::OnceCell<Option<TagNameIndex>>,
    /// Which destination group each source extension lands in, asked once.
    landing: std::cell::RefCell<HashMap<String, Option<u32>>>,
}

impl SourceCandidates {
    pub(in crate::app) fn new(root: PathBuf, source_game: GameId, target_game: GameId) -> Self {
        Self {
            root,
            source_game,
            target_game,
            definitions_root: locate_definitions_root(),
            source_names: std::cell::OnceCell::new(),
            landing: Default::default(),
        }
    }

    /// The source game's group names, when its definitions load.
    pub(in crate::app) fn source_names(&self) -> Option<&TagNameIndex> {
        self.source_names
            .get_or_init(|| {
                TagNameIndex::load_game(&self.definitions_root, self.source_game).ok()
            })
            .as_ref()
    }

    /// The destination group a source tag with `extension` converts to.
    fn lands_in(&self, extension: &str) -> Option<u32> {
        if let Some(known) = self.landing.borrow().get(extension) {
            return *known;
        }
        let landed = self
            .source_names()
            .and_then(|names| names.group_tag_for(extension))
            .and_then(|_| {
                blam_tags::convert::converted_group(
                    extension,
                    self.source_game.as_str(),
                    self.target_game.as_str(),
                    &self.definitions_root,
                )
                .ok()
                .flatten()
            })
            .map(|(group_tag, _)| group_tag);
        self.landing.borrow_mut().insert(extension.to_owned(), landed);
        landed
    }

    /// The source tag at `stem` that converts to `target_group`, as a path
    /// with its own extension, if the source kit has one.
    pub(in crate::app) fn find(&self, stem: &str, target_group: u32) -> Option<String> {
        let file = self.root.join(tag_path::to_relative(stem));
        let leaf = file.file_name()?.to_string_lossy().to_ascii_lowercase();
        let prefix = format!("{leaf}.");
        for entry in fs::read_dir(file.parent()?).ok()?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(extension) = crate::core::tag_path::strip_prefix_ignore_ascii_case(&name, &prefix).filter(|rest| !rest.is_empty()) else {
                continue;
            };
            if entry.path().is_file() && self.lands_in(&extension.to_ascii_lowercase()) == Some(target_group) {
                return Some(format!("{stem}.{extension}"));
            }
        }
        None
    }

    /// Whether the source kit has the tag a converted reference names:
    /// `path` with the destination's extension, as `names` spells it.
    pub(in crate::app) fn has(&self, path: &str, names: &TagNameIndex) -> bool {
        if self.root.join(tag_path::to_relative(path)).is_file() {
            return true;
        }
        tag_path::split_extension(path)
            .and_then(|(stem, extension)| Some((stem, names.group_tag_for(extension)?)))
            .is_some_and(|(stem, group)| self.find(stem, group).is_some())
    }
}

struct IncludeJob {
    /// Held for the run, so the folder outlives a window closed meanwhile.
    dir: Arc<StagingFolder>,
    source_root: PathBuf,
    kit_root: PathBuf,
    source_game: GameId,
    target_game: GameId,
    kit_roots: HashMap<String, PathBuf>,
    names: TagNameIndex,
    tx: std::sync::mpsc::Sender<WorkerMessage>,
    cancel: Arc<AtomicBool>,
}

/// The source-kit tags the staged ones need that neither the staging folder
/// nor the destination kit has, followed down through what those need, by
/// tag path with extension. The staged tags are read as converted; the
/// rest as the source's game.
fn referenced_from_source(job: &IncludeJob, staged_tags: &Path) -> Vec<String> {
    let definitions_root = locate_definitions_root();
    let staged_source = TagSource::LooseFolder {
        root: staged_tags.to_path_buf(),
        game: Some(job.target_game),
        definitions_root: definitions_root.clone(),
    };
    let source = TagSource::LooseFolder {
        root: job.source_root.clone(),
        game: Some(job.source_game),
        definitions_root,
    };
    let exists = |root: &Path, path: &str| root.join(tag_path::to_relative(path)).is_file();
    // The staged tags are the destination game's; the source kit's tags are
    // named and read by the source game's own groups.
    let candidates = SourceCandidates::new(
        job.source_root.clone(),
        job.source_game,
        job.target_game,
    );
    let source_names = candidates.source_names().unwrap_or(&job.names);
    let references =
        |source: &TagSource, root: &Path, file: &Path, names: &TagNameIndex| -> Vec<(u32, String)> {
            let Ok(Some(entry)) = loose_file_entry(root, file, names) else {
                return Vec::new();
            };
            read_entry_dependencies(source, &entry)
                .unwrap_or_default()
                .into_iter()
                .map(|found| (found.group_tag, found.rel_path))
                .collect()
        };
    let mut seen = HashSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    // `converted`: the references are the destination game's, read from a
    // staged tag, so the source tag is found by what its group converts to.
    let mut want = |found: Vec<(u32, String)>, converted: bool, queue: &mut VecDeque<String>| {
        let names = if converted { &job.names } else { source_names };
        for (group, path) in found {
            let Some(extension) = names.name_for(group) else {
                continue;
            };
            let wanted = format!("{path}.{extension}");
            if !seen.insert(key_identity(&wanted))
                || exists(staged_tags, &wanted)
                || exists(&job.kit_root, &wanted)
            {
                continue;
            }
            let in_source = if exists(&job.source_root, &wanted) {
                Some(wanted)
            } else if converted {
                // Under its own extension: once, however many staged tags
                // name it.
                candidates
                    .find(&path, group)
                    .filter(|found| seen.insert(key_identity(found)))
            } else {
                None
            };
            if let Some(in_source) = in_source {
                queue.push_back(in_source);
            }
        }
    };
    for file in blam_tags::convert::walk_files(staged_tags) {
        want(references(&staged_source, staged_tags, &file, &job.names), true, &mut queue);
    }
    let mut found = Vec::new();
    while let Some(rel) = queue.pop_front() {
        let file = job.source_root.join(tag_path::to_relative(&rel));
        want(references(&source, &job.source_root, &file, source_names), false, &mut queue);
        found.push(rel);
    }
    found
}

/// Convert the referenced tags into the staging folder, at their own
/// paths: copied into a `tags` folder of their own first, so one run over
/// it converts them all, then gone.
fn include_job(job: &IncludeJob) -> Result<Included, String> {
    let staged_tags = job.dir.join("tags");
    let wanted = referenced_from_source(job, &staged_tags);
    let mut included = Included::default();
    if wanted.is_empty() {
        return Ok(included);
    }
    // Stamped before they're read, so a save while this runs counts too.
    included.sources = wanted
        .iter()
        .map(|rel| job.source_root.join(tag_path::to_relative(rel)))
        .collect();
    included.stamp = super::tags::files_stamp(&included.sources);
    let from = job.dir.join("from");
    let copied = (|| {
        for (rel, source) in wanted.iter().zip(&included.sources) {
            let to = from.join("tags").join(tag_path::to_relative(rel));
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(source, &to)?;
        }
        Ok::<_, std::io::Error>(())
    })();
    let report = copied
        .map_err(|error| format!("Could not gather the referenced tags: {error}"))
        .and_then(|()| {
            run_folder_conversion_job(
                &FolderConversionJob {
                    source: TagSource::LooseFolder {
                        root: from.clone(),
                        game: Some(job.source_game),
                        definitions_root: locate_definitions_root(),
                    },
                    names: job.names.clone(),
                    scope: FolderConversionScope::LooseSubtree {
                        source_rel_path: PathBuf::from("tags"),
                        destination_label: "tags".to_owned(),
                        destination_parent: job.dir.to_path_buf(),
                    },
                    source_game: job.source_game,
                    target_game: job.target_game,
                    target_tags_root: staged_tags.clone(),
                    templates_root: Some(job.kit_root.clone()),
                    kit_roots: job.kit_roots.clone(),
                    accept_loss: true,
                    replace: ReplacePolicy::Always,
                    only: None,
                    cancel: job.cancel.clone(),
                },
                &job.tx,
            )
        });
    let _ = fs::remove_dir_all(&from);
    // A row's `source` starts with the `tags` folder's own name.
    let in_kit = |source: &str| {
        source.split_once(tag_path::SEPARATOR).map_or(source, |(_, rest)| rest).to_owned()
    };
    let tally = Tally::of(&report?, in_kit);
    included.cant_port = tally.cant_port;
    included.losses = tally.losses;
    included.complete = tally.complete;
    included.routed = tally.routed;
    Ok(included)
}

#[cfg(test)]
impl Staged {
    /// A staged conversion for drawing tests: nothing on disk.
    pub(in crate::app) fn for_test(
        key: StageKey,
        picked: Option<PathBuf>,
        cant_port: Vec<CantPort>,
        losses: Vec<FieldLoss>,
    ) -> Self {
        Self {
            key,
            dir: Arc::new(StagingFolder(staging_dir())),
            picked,
            cant_port,
            losses,
            complete: 0,
            source_root: PathBuf::new(),
            included: None,
            routed: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    /// Letting go of a staging folder takes it off its path straight away,
    /// without deleting its files on the thread that let go.
    #[test]
    fn a_dropped_staging_folder_leaves_its_path_at_once() {
        use super::{StagingFolder, staging_dir};
        use std::fs;
        let dir = staging_dir();
        fs::create_dir_all(dir.join("tags").join("objects")).unwrap();
        fs::write(dir.join("tags").join("objects").join("a.weapon"), b"x").unwrap();
        drop(StagingFolder(dir.clone()));
        assert!(!dir.exists(), "the staging folder is still at its path");
    }

    #[test]
    fn engines_are_as_far_apart_as_their_families() {
        use super::{EngineGap::*, engine_gap};
        assert_eq!(engine_gap(GameId::Halo3, GameId::Halo3), Same);
        assert_eq!(engine_gap(GameId::Halo3Odst, GameId::Halo3), Close);
        assert_eq!(engine_gap(GameId::Halo4, GameId::HaloReach), Close);
        assert_eq!(engine_gap(GameId::Halo2Amp, GameId::Halo4), Close);
        assert_eq!(engine_gap(GameId::Halo2, GameId::Halo3), Major);
        assert_eq!(engine_gap(GameId::HaloCe, GameId::Halo2), Major);
        assert_eq!(engine_gap(GameId::Halo3Odst, GameId::HaloReach), Major);
        assert_eq!(engine_gap(GameId::HaloReach, GameId::CampaignEvolved), Major);
        assert_eq!(engine_gap(GameId::Halo2, GameId::HaloReach), Far);
        assert_eq!(engine_gap(GameId::HaloCe, GameId::Halo3), Far);
        assert_eq!(engine_gap(GameId::Halo3, GameId::CampaignEvolved), Unsupported);
    }

    use super::*;
    use super::super::port_window::has_render_only_bsp;
    use crate::app::loose_fixture::*;

    /// A converted reference carries the destination's group, and a group
    /// renamed between games (`contrail_system` in Reach is `tracer_system`
    /// in Halo 4) is held by the source under its own
    /// extension: it is still found, by what its group converts to.
    #[test]
    fn a_source_tag_is_found_under_its_own_games_extension() {
        let root = crate::core::test_kits::unique_temp_dir("source-candidates");
        let folder = root.join("objects").join("rock");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("trail.contrail_system"), b"").unwrap();
        let reach = SourceCandidates::new(root.clone(), GameId::HaloReach, GameId::Halo4);
        let (target_group, target_name) = blam_tags::convert::converted_group(
            "contrail_system", GameId::HaloReach.as_str(), GameId::Halo4.as_str(), &locate_definitions_root(),
        ).expect("the conversion catalog").expect("the reviewed Reach → Halo 4 rename");
        assert_eq!(target_name, "tracer_system");
        assert_eq!(reach.find(r"objects\rock\trail", target_group).as_deref(), Some(r"objects\rock\trail.contrail_system"));
        assert!(!folder.join(format!("trail.{target_name}")).exists());
        assert_eq!(reach.find(r"objects\rock\stone", target_group), None);

        // A shared FOURCC alone does not establish a conversion route.
        // Exercise the CE lookup even when the catalog has no such route.
        fs::write(folder.join("rock.model_collision_geometry"), b"").unwrap();
        let candidates = SourceCandidates::new(
            root.clone(),
            GameId::HaloCe,
            GameId::Halo3,
        );
        let Some((target_group, target_name)) = blam_tags::convert::converted_group(
            "model_collision_geometry",
            "haloce_mcc",
            "halo3_mcc",
            &locate_definitions_root(),
        )
        .expect("the conversion catalog") else {
            let coll = u32::from_be_bytes(*b"coll");
            assert_eq!(candidates.source_names().unwrap().group_tag_for("model_collision_geometry"), Some(coll));
            assert_eq!(candidates.find(r"objects\rock\rock", coll), None);
            let _ = fs::remove_dir_all(&root);
            return;
        };
        assert_ne!(target_name, "model_collision_geometry", "the name differs between games");
        assert_eq!(
            candidates.find("objects\\rock\\rock", target_group).as_deref(),
            Some("objects\\rock\\rock.model_collision_geometry")
        );
        assert!(
            !root.join("objects").join("rock").join(format!("rock.{target_name}")).exists(),
            "probing by the destination's name would have missed it"
        );
        assert_eq!(candidates.find("objects\\rock\\stone", target_group), None);
        let _ = fs::remove_dir_all(&root);
    }

    fn dialog(app: &Baboon) -> &TagImportDialog {
        app.dialogs.get::<TagImportDialog>().expect("Port Tags is open")
    }

    /// An app with `destination` installed and `source` as its game's editing
    /// kit, with Port Tags open on `picked` (a tag path in `source`) and the
    /// source resolved.
    fn resolved_port(source: &LooseKit, destination: &LooseKit, picked: &str) -> Baboon {
        let mut app = app();
        destination.install(&mut app);
        crate::app::kits::detect::configure_standard_kit(&mut app.model.prefs, source.game_id(), &source.root);
        app.open_port_tags_dialog(None);
        app.dialogs.get_mut::<TagImportDialog>().unwrap().source_input =
            source.path(picked).display().to_string();
        app.resolve_import_source(&ctx());
        pump_until(&mut app, "the source to resolve", |app| !dialog(app).resolving);
        app
    }

    /// [`resolved_port`], then converted into the staging folder.
    fn staged_port(source: &LooseKit, destination: &LooseKit, picked: &str) -> Baboon {
        let mut app = resolved_port(source, destination, picked);
        app.stage_conversion(&ctx());
        pump_until(&mut app, "the conversion", |app| dialog(app).copy.staging.is_none());
        app
    }

    const SOCCER_STEM: &str = r"scenarios\multi\soccer\soccer";
    const SOCCER_BSP: &str = r"scenarios\multi\soccer\soccer.scenario_structure_bsp";

    fn soccer_source() -> Option<LooseKit> {
        let stock = crate::core::test_kits::h2ek_tags();
        if !stock.is_dir() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &stock);
            return None;
        }
        let source = LooseKit::new("port-soccer-source", "halo2_mcc");
        let copy = source.path(SOCCER_BSP);
        fs::create_dir_all(copy.parent().unwrap()).unwrap();
        fs::copy(stock.join(tag_path::to_relative(SOCCER_BSP)), &copy).unwrap();
        Some(source)
    }

    #[test]
    fn port_tags_warns_before_writing_the_selected_soccer_bsp() {
        let Some(source) = soccer_source() else { return };
        let destination = LooseKit::new("port-soccer-destination", "halo3_mcc");
        let mut app = staged_port(&source, &destination, SOCCER_BSP);
        assert_eq!(dialog(&app).error, None);
        let staged = dialog(&app).staged().unwrap();
        let losses = staged.loss_rows(false);
        assert_eq!(losses.len(), 1);
        assert!(losses[0].render_only_bsp);
        assert_eq!(losses[0].path, SOCCER_BSP);
        assert_eq!(losses[0].fields[0].why, RENDER_ONLY_BSP_LIMITS);
        assert_eq!(staged.complete_count(false), 0);

        let output = staged.picked.as_ref().unwrap();
        let tag = blam_tags::TagFile::read(output).unwrap();
        assert_eq!(
            tag.root().descend("materials[3]").unwrap().read_tag_ref_with_group("render method"),
            Some((u32::from_be_bytes(*b"rmsh"), r"scenarios\shaders\forerunner\industrial\glass\dcr_bridge".to_owned())),
        );
        app.check_copy_import();
        pump_until(&mut app, "the review", |app| !dialog(app).copy.checking);
        assert!(has_render_only_bsp(dialog(&app)));
        assert!(!destination.path(SOCCER_BSP).exists());
    }

    #[test]
    fn port_tags_warns_for_soccer_bsp_brought_by_include() {
        use blam_tags::tag_files::tag_fields::{TagFieldData, TagReferenceData};

        let Some(source) = soccer_source() else { return };
        source.write_mcc(SOCCER_STEM, "scenario", |tag| {
            let mut root = tag.root_mut();
            root.field_mut("structure bsps").unwrap().as_block_mut().unwrap().resize(1);
            root.field_path_mut("structure bsps[0]/structure bsp").unwrap()
                .set(TagFieldData::TagReference(TagReferenceData {
                    group_tag_and_name: Some((u32::from_be_bytes(*b"sbsp"), SOCCER_STEM.to_owned())),
                }))
                .unwrap();
        });
        let destination = LooseKit::new("port-soccer-include-destination", "halo3_mcc");
        let mut app = staged_port(&source, &destination, &format!("{SOCCER_STEM}.scenario"));
        app.check_copy_import();
        pump_until(&mut app, "the review", |app| !dialog(app).copy.checking);
        assert!(!has_render_only_bsp(dialog(&app)));
        assert!(dialog(&app).copy.review.as_ref().unwrap().chain.iter().any(|row| {
            row.path == SOCCER_BSP && row.in_source
        }));

        let copy = &mut app.dialogs.get_mut::<TagImportDialog>().unwrap().copy;
        copy.include_missing = true;
        copy.missing_chosen = true;
        app.include_conversion(&ctx());
        pump_until(&mut app, "the referenced tags", |app| !dialog(app).is_including());
        assert_eq!(dialog(&app).error, None);
        app.check_copy_import();
        pump_until(&mut app, "the updated review", |app| !dialog(app).copy.checking);
        assert!(has_render_only_bsp(dialog(&app)));
        assert!(!destination.path(SOCCER_BSP).exists());

        app.dialogs.get_mut::<TagImportDialog>().unwrap().tick_missing(SOCCER_BSP, false);
        app.check_copy_import();
        pump_until(&mut app, "the review without the BSP", |app| !dialog(app).copy.checking);
        assert!(!has_render_only_bsp(dialog(&app)));
    }

    /// Staging a new source lets go of an Include These run still converting
    /// the previous source's references, which stops it.
    #[test]
    fn staging_another_source_stops_the_old_include_run() {
        let source = LooseKit::new("port-include-superseded-source", "halo3_mcc");
        source.write_mcc("objects\\weapons\\rifle\\rifle", "weapon", |_| {});
        let destination = LooseKit::new("port-include-superseded-destination", "haloreach_mcc");
        let mut app = resolved_port(&source, &destination, "objects");
        assert!(dialog(&app).stage_wanted());
        let old_run = Arc::new(AtomicBool::new(false));
        {
            let dialog = app.dialogs.get_mut::<TagImportDialog>().unwrap();
            dialog.copy.including = Some(StageKey { input: "an older source".to_owned(), ..StageKey::default() });
            dialog.copy.include_stop = Some(StopOnDrop::new(old_run.clone()));
        }
        app.stage_conversion(&ctx());
        assert!(old_run.load(std::sync::atomic::Ordering::Relaxed), "the old run was not stopped");
        assert!(dialog(&app).copy.including.is_none());
        pump_until(&mut app, "the conversion", |app| dialog(app).copy.staging.is_none());
    }

    /// Halo 3 tags picked in a Reach kit's Port Tags are converted into a
    /// staging folder, reviewed against the kit like a same-game source,
    /// and ported from there; the staging folder goes with the window.
    #[test]
    fn another_games_tags_are_converted_reviewed_and_ported() {
        let source = LooseKit::new("port-convert-source", "halo3_mcc");
        source.write_mcc("objects\\weapons\\rifle\\rifle", "weapon", |_| {});
        let destination = LooseKit::new("port-convert-destination", "haloreach_mcc");
        let mut app = resolved_port(&source, &destination, "objects");
        assert!(dialog(&app).is_conversion(), "{}", dialog(&app).source_game_note);
        assert!(dialog(&app).stage_wanted());

        app.stage_conversion(&ctx());
        pump_until(&mut app, "the conversion", |app| dialog(app).copy.staging.is_none());
        assert_eq!(dialog(&app).error, None);
        let staged = dialog(&app).staged().expect("staged for this source");
        assert!(staged.cant_port.is_empty(), "{}", staged.cant_port.iter().map(|row| row.why.as_str()).collect::<Vec<_>>().join("; "));
        let picked = staged.picked.clone().expect("the weapon converted");
        assert!(picked.join(tag_path::to_relative("weapons\\rifle\\rifle.weapon")).is_file());
        let staging = staged.dir.to_path_buf();

        app.check_copy_import();
        pump_until(&mut app, "the review", |app| !dialog(app).copy.checking);
        assert_eq!(dialog(&app).error, None);
        assert!(dialog(&app).copy_review_is_current());
        let review = dialog(&app).copy.review.as_ref().unwrap();
        assert_eq!(review.items.len(), 1);
        assert_eq!(review.items[0].target_rel, "objects\\weapons\\rifle\\rifle.weapon");

        app.begin_tag_import();
        pump_until(&mut app, "the port", |app| !dialog(app).copy.applying);
        assert_eq!(dialog(&app).error, None);
        let ported = destination.path("objects\\weapons\\rifle\\rifle.weapon");
        assert!(ported.is_file(), "the converted weapon is in the Reach kit");
        assert!(dialog(&app).copy.can_undo);

        app.dialogs.close::<TagImportDialog>();
        assert!(!staging.exists(), "the staging folder goes with the window");
    }

    /// A conversion made for one kit is never taken by a window porting the
    /// same source into another, however long it took.
    #[test]
    fn a_conversion_for_another_kit_is_not_taken() {
        let source = LooseKit::new("port-convert-other-kit-source", "halo3_mcc");
        source.write_mcc("objects\\weapons\\rifle\\rifle", "weapon", |_| {});
        let destination = LooseKit::new("port-convert-other-kit-destination", "haloreach_mcc");
        let mut app = resolved_port(&source, &destination, "objects");
        let mine = dialog(&app).stage_key();
        // Each part of the key on its own: changing both at once would pass
        // with either ignored.
        let mut other_kit = mine.clone();
        other_kit.kit = KitId(mine.kit.0 + 1000);
        let mut other_game = mine.clone();
        other_game.target_game = GameId::Halo4;
        for elsewhere in [other_kit, other_game] {
            app.dialogs.get_mut::<TagImportDialog>().unwrap().copy.staging = Some(mine.clone());
            let late = Staged::for_test(elsewhere.clone(), None, Vec::new(), Vec::new());
            app.handle_conversion_staged(elsewhere, Ok(late));
            assert!(dialog(&app).copy.staged.is_none(), "another kit's or game's run is dropped");
            assert!(dialog(&app).copy.staging.is_some(), "this window's own run is still awaited");
        }
    }

    /// A source tag saved after its conversion is converted again: picked
    /// again, the old conversion no longer counts, and a Port started from
    /// it refuses rather than port the conversion from before.
    #[test]
    fn a_source_saved_since_its_conversion_is_not_ported_from_before() {
        let source = LooseKit::new("port-convert-saved-source", "halo3_mcc");
        source.write_mcc("objects\\weapons\\rifle\\rifle", "weapon", |_| {});
        let destination = LooseKit::new("port-convert-saved-destination", "haloreach_mcc");
        let mut app = resolved_port(&source, &destination, "objects");
        let resolve = |app: &mut Baboon| {
            app.resolve_import_source(&ctx());
            pump_until(app, "the source to resolve", |app| !dialog(app).resolving);
        };
        app.stage_conversion(&ctx());
        pump_until(&mut app, "the conversion", |app| dialog(app).copy.staging.is_none());
        assert!(dialog(&app).staged().is_some());
        app.check_copy_import();
        pump_until(&mut app, "the review", |app| !dialog(app).copy.checking);
        assert!(dialog(&app).copy_review_is_current());

        // Saved in its own kit: a byte longer.
        let rifle = source.path("objects\\weapons\\rifle\\rifle.weapon");
        let mut bytes = fs::read(&rifle).unwrap();
        bytes.push(0);
        fs::write(&rifle, bytes).unwrap();

        app.begin_tag_import();
        pump_until(&mut app, "the port", |app| !dialog(app).copy.applying);
        let error = dialog(&app).error.clone().unwrap_or_default();
        assert!(error.contains("changed after it was converted"), "{error}");
        assert!(!destination.path("objects\\weapons\\rifle\\rifle.weapon").exists());
        assert!(app.tag_ops.folder_refactor.is_none(), "unlocked");

        resolve(&mut app);
        assert!(dialog(&app).staged().is_none(), "picked again, it converts afresh");
        let d = dialog(&app);
        assert!(
            d.stage_wanted(),
            "conversion {} supported {} facts current {} tag files {:?} staging {} applying {} failed here {} error {:?}",
            d.is_conversion(),
            d.conversion_supported(),
            d.facts_are_current(),
            d.facts.as_ref().map(|facts| facts.tag_files),
            d.copy.staging.is_some(),
            d.copy.applying,
            d.copy.stage_failed.as_ref() == Some(&d.stage_key()),
            d.error,
        );
    }

    /// A converted tag's missing references that its own kit has can be
    /// included before they're converted; choosing Include These converts
    /// them beside it, and the port brings both.
    #[test]
    fn include_these_converts_the_referenced_tags() {
        let source = LooseKit::new("port-convert-include-source", "halo3_mcc");
        let mode = group_tag("halo3_mcc", "render_model");
        source.write_mcc(r"objects\props\crate", "model", |tag| {
            set_reference(tag, "render model", mode, r"objects\props\crate");
        });
        source.write_mcc(r"objects\props\crate", "render_model", |_| {});
        let destination = LooseKit::new("port-convert-include-destination", "haloreach_mcc");
        let mut app = staged_port(&source, &destination, r"objects\props\crate.model");
        assert_eq!(dialog(&app).error, None);
        app.check_copy_import();
        pump_until(&mut app, "the review", |app| !dialog(app).copy.checking);
        assert_eq!(dialog(&app).error, None);

        // Not converted yet, but its kit has it, so it can be included.
        let review = dialog(&app).copy.review.as_ref().unwrap();
        assert_eq!(review.chain.len(), 1);
        assert!(review.chain[0].path.ends_with("crate.render_model"));
        assert!(review.chain[0].in_source, "the source's kit has it");
        assert!(!dialog(&app).include_wanted());

        let state = &mut app.dialogs.get_mut::<TagImportDialog>().unwrap().copy;
        state.include_missing = true;
        state.missing_chosen = true;
        assert!(dialog(&app).include_wanted());
        assert!(!dialog(&app).copy_check_wanted(), "the review waits for the conversion");
        app.include_conversion(&ctx());
        pump_until(&mut app, "the referenced tags", |app| !dialog(app).is_including());
        assert_eq!(dialog(&app).error, None);
        let staged = dialog(&app).staged().unwrap();
        let included = staged.included.as_ref().expect("converted for Include These");
        assert!(included.cant_port.is_empty(), "{:?}", included.cant_port.iter().map(|row| &row.why).collect::<Vec<_>>());
        assert_eq!(included.complete + included.losses.len(), 1);
        assert_eq!(staged.complete_count(true) + staged.loss_rows(true).len(), 2);
        assert_eq!(staged.complete_count(false) + staged.loss_rows(false).len(), 1);
        assert!(!staged.dir.join("from").exists(), "the gathered copies are gone");

        assert!(dialog(&app).copy_check_wanted());
        app.check_copy_import();
        pump_until(&mut app, "the review", |app| !dialog(app).copy.checking);
        assert_eq!(dialog(&app).error, None);
        let review = dialog(&app).copy.review.as_ref().unwrap();
        assert_eq!(review.included.len(), 1, "{:?}", review.included);
        app.begin_tag_import();
        pump_until(&mut app, "the port", |app| !dialog(app).copy.applying);
        assert_eq!(dialog(&app).error, None);
        let landed: Vec<_> = blam_tags::convert::walk_files(&destination.root)
            .into_iter()
            .map(|file| file.display().to_string())
            .collect();
        assert!(
            destination.path(r"objects\props\crate.model").is_file(),
            "{landed:?} {:?}",
            dialog(&app).copy_destination()
        );
        assert!(destination.path(r"objects\props\crate.render_model").is_file());
    }

    /// A referenced tag Include These couldn't convert is named as such,
    /// by its path, or by its path alone where the kit's game calls its
    /// type something else; another type at the same path isn't it.
    #[test]
    fn a_refused_reference_is_known_by_its_path() {
        let names = TagNameIndex::load_from_definitions(&locate_definitions_root());
        let mut staged = Staged::for_test(Default::default(), None, Vec::new(), Vec::new());
        assert!(!staged.refused(r"objects\a.bitmap", &names));
        let refused = |path: &str| CantPort { path: path.to_owned(), why: String::new() };
        staged.included = Some(Included {
            cant_port: vec![
                refused(r"Objects\A.bitmap"),
                refused(r"objects\crate.physics_model"),
                refused(r"objects\old.renamed_in_this_game"),
            ],
            ..Included::default()
        });
        assert!(staged.refused(r"objects\a.bitmap", &names));
        assert!(!staged.refused(r"objects\b.bitmap", &names));
        assert!(!staged.refused(r"objects\crate.model", &names), "another type at that path");
        assert!(staged.refused(r"objects\old.model", &names), "a type this game names otherwise");
        assert_eq!(staged.cant_port_rows(true).len(), 3);
        assert!(staged.cant_port_rows(false).is_empty());
    }

    /// A conversion that fails isn't started again every frame: it waits
    /// for another source or game, and its error stays. A late Include
    /// These result for a source the window has left is dropped.
    #[test]
    fn a_failed_conversion_waits_and_a_stale_include_is_dropped() {
        let source = LooseKit::new("port-convert-failed-source", "halo3_mcc");
        source.write_mcc(r"objects\weapons\rifle\rifle", "weapon", |_| {});
        let destination = LooseKit::new("port-convert-failed-destination", "haloreach_mcc");
        let mut app = resolved_port(&source, &destination, "objects");
        assert!(dialog(&app).stage_wanted());

        let key = dialog(&app).stage_key();
        app.dialogs.get_mut::<TagImportDialog>().unwrap().copy.staging = Some(key.clone());
        app.handle_conversion_staged(key.clone(), Err("the converter broke".to_owned()));
        assert!(!dialog(&app).stage_wanted(), "not tried again for the same source");
        assert_eq!(dialog(&app).error.as_deref(), Some("the converter broke"));
        app.dialogs.get_mut::<TagImportDialog>().unwrap().source_game = GameId::Halo3Odst;
        assert!(dialog(&app).stage_wanted(), "another game is tried");

        // Include These ran for the first source, then the window moved on
        // and started one for the second: the first one's run doesn't show,
        // and its result doesn't land on the second's.
        let now = dialog(&app).stage_key();
        let state = &mut app.dialogs.get_mut::<TagImportDialog>().unwrap().copy;
        state.including = Some(key.clone());
        assert!(!dialog(&app).is_including(), "a run for the old source doesn't hold this one up");
        let state = &mut app.dialogs.get_mut::<TagImportDialog>().unwrap().copy;
        state.including = Some(now.clone());
        state.staged = Some(Staged::for_test(now.clone(), None, Vec::new(), Vec::new()));
        app.handle_conversion_included(&key, Ok(Included::default()));
        let copy = &dialog(&app).copy;
        assert!(copy.staged.as_ref().unwrap().included.is_none(), "dropped");
        assert_eq!(copy.including, Some(now), "left to the run it belongs to");
    }

    /// The staging folder stays while an Include These run holds it, even
    /// once the window's conversion is gone.
    #[test]
    fn the_staging_folder_outlives_the_window_while_a_run_holds_it() {
        let staged = Staged::for_test(Default::default(), None, Vec::new(), Vec::new());
        fs::create_dir_all(staged.dir.join("tags")).unwrap();
        let path = staged.dir.to_path_buf();
        let run = staged.dir.clone();
        drop(staged);
        assert!(path.join("tags").is_dir(), "still held by the run");
        drop(run);
        assert!(!path.exists(), "gone once the run lets go");
    }

    /// One picked tag of another game, as a drop brings, converts on its
    /// own: it used to be refused as landing outside its own destination.
    #[test]
    fn a_single_tag_of_another_game_is_converted() {
        let source = LooseKit::new("port-convert-single-source", "halo3_mcc");
        source.write_mcc(r"objects\weapons\rifle\rifle", "weapon", |_| {});
        let destination = LooseKit::new("port-convert-single-destination", "haloreach_mcc");
        let mut app = resolved_port(&source, &destination, r"objects\weapons\rifle\rifle.weapon");
        assert!(dialog(&app).is_conversion(), "{}", dialog(&app).source_game_note);

        app.stage_conversion(&ctx());
        pump_until(&mut app, "the conversion", |app| dialog(app).copy.staging.is_none());
        assert_eq!(dialog(&app).error, None);
        let staged = dialog(&app).staged().expect("staged for this source");
        assert!(staged.cant_port.is_empty(), "{}", staged.cant_port.iter().map(|row| row.why.as_str()).collect::<Vec<_>>().join("; "));
        let picked = staged.picked.clone().expect("the weapon converted");
        assert!(picked.is_file() && picked.ends_with("rifle.weapon"), "{}", picked.display());
    }

    /// A single tag with a dot in its name keeps all of it: `sky_1.0`
    /// converts as `sky_1.0.weapon`, the name every reference uses, not
    /// `sky_1.weapon`.
    #[test]
    fn a_single_tag_with_a_dot_in_its_name_keeps_its_whole_name() {
        let source = LooseKit::new("port-convert-dotted-source", "halo3_mcc");
        source.write_mcc(r"objects\weapons\sky\sky_1.0", "weapon", |_| {});
        let destination = LooseKit::new("port-convert-dotted-destination", "haloreach_mcc");
        let app = staged_port(&source, &destination, r"objects\weapons\sky\sky_1.0.weapon");
        assert_eq!(dialog(&app).error, None);
        let picked = dialog(&app).staged().and_then(|staged| staged.picked.clone()).expect("converted");
        assert!(picked.is_file() && picked.ends_with("sky_1.0.weapon"), "{}", picked.display());
    }

    /// Ports ODST's Engineer folder into a real Halo 3 kit as far as the
    /// review, under each Missing References option, and prints what it
    /// finds. Reads both kits only: nothing is written to either. Run with
    /// `BLAM_TEST_H3EK` and `BLAM_TEST_H3ODSTEK` naming the kits' `tags`
    /// folders, as every kit variable does, and `--ignored --nocapture`.
    #[test]
    #[ignore = "a probe of real kits for a person to read"]
    fn probe_porting_odsts_engineer_into_halo_3() {
        let h3 = crate::core::test_kits::h3ek_tags();
        let Some(odst) = std::env::var_os("BLAM_TEST_H3ODSTEK").map(PathBuf::from) else {
            eprintln!("skipping: set BLAM_TEST_H3ODSTEK to an ODST kit's tags folder");
            return;
        };
        if !h3.is_dir() || !odst.is_dir() {
            eprintln!("skipping: set BLAM_TEST_H3EK and BLAM_TEST_H3ODSTEK to the kits' tags folders");
            return;
        }
        let folder = std::env::var("BABOON_PROBE_FOLDER").unwrap_or_else(|_| r"objects\characters\engineer".to_owned());
        let names = TagNameIndex::load_game(&locate_definitions_root(), GameId::Halo3).unwrap();
        let entries = crate::core::source::scan_folder_subtree_entries(&h3, Path::new("globals"), &names).unwrap();
        let mut app = app();
        app.install_loaded_source(crate::app::LoadedSourceData {
            label: "H3EK".to_owned(),
            names,
            game: Some(GameId::Halo3),
            tree: crate::core::source::build_folder_directory_tree(&h3).unwrap(),
            group_tree: crate::core::source::build_group_tree(&entries),
            ..crate::app::LoadedSourceData::for_test(
                TagSource::LooseFolder {
                    root: h3.clone(),
                    game: Some(GameId::Halo3),
                    definitions_root: locate_definitions_root(),
                },
                entries,
            )
        });
        crate::app::kits::detect::configure_standard_kit(&mut app.model.prefs, GameId::Halo3Odst, &odst);
        app.open_port_tags_dialog(None);
        app.dialogs.get_mut::<TagImportDialog>().unwrap().source_input =
            odst.join(tag_path::to_relative(&folder)).display().to_string();
        app.resolve_import_source(&ctx());
        pump_until(&mut app, "the source to resolve", |app| !dialog(app).resolving);
        {
            let dialog = app.dialogs.get_mut::<TagImportDialog>().unwrap();
            println!("source game {:?} -> {:?}; destination {:?}", dialog.source_game, dialog.target_game, dialog.copy_destination());
        }
        let started = std::time::Instant::now();
        app.stage_conversion(&ctx());
        pump_until(&mut app, "the conversion", |app| dialog(app).copy.staging.is_none());
        println!("converted in {:.1}s, error {:?}", started.elapsed().as_secs_f32(), dialog(&app).error);
        let staged = dialog(&app).staged().unwrap();
        println!(
            "in full {}, with fields left behind {}, can't port {}",
            staged.complete_count(false),
            staged.loss_rows(false).len(),
            staged.cant_port_rows(false).len()
        );
        for row in staged.cant_port_rows(false) {
            println!("  can't port {} - {}", row.path, row.why);
        }
        for row in staged.loss_rows(false) {
            println!("  loses {} field(s): {}", row.fields.len(), row.path);
        }
        let review = |app: &mut Baboon, label: &str| {
            app.check_copy_import();
            pump_until(app, "the review", |app| !dialog(app).copy.checking);
            let dialog = dialog(app);
            println!("\n== {label} == error {:?}", dialog.error);
            let Some(review) = dialog.copy.review.as_ref() else { return };
            let clashes = review.items.iter().filter(|item| item.clash.needs_choice()).count();
            let identical = review.items.iter().filter(|item| matches!(item.clash, crate::core::kit_import::Clash::Identical)).count();
            println!(
                "tags {}, conflicts {clashes}, identical {identical}, included {}, missing rows {} ({} in the source), still missing {}",
                review.items.len(),
                review.included.len(),
                review.chain.len(),
                review.chain.iter().filter(|row| row.in_source).count(),
                review.references.missing.len(),
            );
            for item in review.items.iter().filter(|item| item.clash.needs_choice()) {
                println!("  conflict {}", item.target_rel);
            }
            for row in review.chain.iter().take(400) {
                let lands = review.included.iter().find(|tag| key_identity(&tag.from) == key_identity(&row.path));
                match lands {
                    Some(tag) if tag.to != tag.from => println!("  included {} -> {}", tag.from, tag.to),
                    Some(tag) => println!("  included {}", tag.from),
                    None => println!("  missing {} ({})", row.path, if row.in_source { "in the source" } else { "not in the source" }),
                }
            }
        };
        review(&mut app, "Fix Later");
        {
            let state = &mut app.dialogs.get_mut::<TagImportDialog>().unwrap().copy;
            state.include_missing = true;
            state.missing_chosen = true;
        }
        let started = std::time::Instant::now();
        app.include_conversion(&ctx());
        pump_until(&mut app, "the referenced tags", |app| !dialog(app).is_including());
        println!("\nconverted the referenced tags in {:.1}s, error {:?}", started.elapsed().as_secs_f32(), dialog(&app).error);
        if let Some(part) = dialog(&app).staged().and_then(|staged| staged.included.as_ref()) {
            println!("referenced: in full {}, with losses {}, can't port {}", part.complete, part.losses.len(), part.cant_port.len());
            for row in &part.cant_port {
                println!("  can't port {} - {}", row.path, row.why);
            }
        }
        review(&mut app, "Include at Matching Paths");
        app.dialogs.get_mut::<TagImportDialog>().unwrap().copy.include_place =
            crate::app::import::copy_import::IncludePlace::Alongside;
        review(&mut app, "Include Alongside");
    }

    /// A tag Include These converted from elsewhere in the source's kit,
    /// saved there since, isn't ported as it was: Port refuses, and picking
    /// the source again converts it all afresh.
    #[test]
    fn a_tag_include_these_converted_saved_since_is_not_ported_from_before() {
        let source = LooseKit::new("port-convert-include-saved-source", "halo3_mcc");
        let mode = group_tag("halo3_mcc", "render_model");
        source.write_mcc(r"objects\props\crate", "model", |tag| {
            set_reference(tag, "render model", mode, r"objects\shared\crate");
        });
        source.write_mcc(r"objects\shared\crate", "render_model", |_| {});
        let destination = LooseKit::new("port-convert-include-saved-destination", "haloreach_mcc");
        let mut app = resolved_port(&source, &destination, r"objects\props");
        let resolve = |app: &mut Baboon| {
            app.resolve_import_source(&ctx());
            pump_until(app, "the source to resolve", |app| !dialog(app).resolving);
        };
        app.stage_conversion(&ctx());
        pump_until(&mut app, "the conversion", |app| dialog(app).copy.staging.is_none());
        let state = &mut app.dialogs.get_mut::<TagImportDialog>().unwrap().copy;
        state.include_missing = true;
        state.missing_chosen = true;
        app.include_conversion(&ctx());
        pump_until(&mut app, "the referenced tags", |app| !dialog(app).is_including());
        let included = dialog(&app).staged().and_then(|staged| staged.included.as_ref()).expect("included");
        assert_eq!(included.sources, vec![source.path(r"objects\shared\crate.render_model")]);
        app.check_copy_import();
        pump_until(&mut app, "the review", |app| !dialog(app).copy.checking);
        assert!(dialog(&app).copy_review_is_current());

        // Picked again untouched: the conversion and its Include part stay.
        resolve(&mut app);
        assert!(dialog(&app).staged().is_some_and(|staged| staged.included.is_some()));

        // Saved in its own kit, outside the picked folder: a byte longer.
        let shared = source.path(r"objects\shared\crate.render_model");
        let mut bytes = fs::read(&shared).unwrap();
        bytes.push(0);
        fs::write(&shared, bytes).unwrap();

        app.check_copy_import();
        pump_until(&mut app, "the review", |app| !dialog(app).copy.checking);
        app.begin_tag_import();
        pump_until(&mut app, "the port", |app| !dialog(app).copy.applying);
        let error = dialog(&app).error.clone().unwrap_or_default();
        assert!(error.contains("Include These converted changed"), "{error}");
        assert!(!destination.path(r"objects\props\crate.model").exists());
        assert!(!destination.path(r"objects\shared\crate.render_model").exists());
        assert!(app.tag_ops.folder_refactor.is_none(), "unlocked");

        resolve(&mut app);
        assert!(dialog(&app).staged().is_none(), "picked again, it converts afresh");
        assert!(dialog(&app).stage_wanted());
    }

    /// The sweep takes a staging folder whose Baboon has gone (its owner
    /// lock is free) and leaves one whose Baboon still holds its lock, a
    /// lockless one under a day old, and this process's own.
    #[test]
    fn the_sweep_takes_only_staging_whose_baboon_has_gone() {
        let temp = crate::core::test_kits::unique_temp_dir("port-convert-sweep");
        fs::create_dir_all(&temp).unwrap();
        let (gone, running, lockless, ours) = (4_000_000_001u32, 4_000_000_002, 4_000_000_003, 4_000_000_004);
        let folder = |pid: u32| {
            let folder = temp.join(format!("{STAGING_PREFIX}{pid}-1-0"));
            fs::create_dir_all(folder.join("tags")).unwrap();
            folder
        };
        let lock = |pid: u32| {
            let file = fs::File::create(owner_lock_path(&temp, pid)).unwrap();
            // Old enough to be past the grace a starting Baboon gets.
            file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
            file
        };
        let (gone_folder, running_folder, lockless_folder, our_folder) =
            (folder(gone), folder(running), folder(lockless), folder(ours));
        drop(lock(gone));
        let held = lock(running);
        held.lock().unwrap();
        let unrelated = temp.join("someone-else");
        fs::create_dir_all(&unrelated).unwrap();

        sweep_staging_in(&temp, ours);

        assert!(!gone_folder.exists(), "its Baboon has gone");
        assert!(!owner_lock_path(&temp, gone).exists(), "and its lock with it");
        assert!(running_folder.exists(), "its Baboon still holds the lock");
        assert!(owner_lock_path(&temp, running).exists());
        assert!(lockless_folder.exists(), "no lock, and not a day old");
        assert!(our_folder.exists(), "this process's own");
        assert!(unrelated.exists(), "not a staging folder");

        // Let go of, as when that Baboon quits: the next sweep takes it.
        drop(held);
        sweep_staging_in(&temp, ours);
        assert!(!running_folder.exists());
        let _ = fs::remove_dir_all(&temp);
    }

    /// Port Tags closes with the kit it was opened in, taking its staged
    /// conversion with it; closing another kit leaves it open.
    #[test]
    fn port_tags_closes_with_its_kit() {
        let source = LooseKit::new("port-convert-closes-source", "halo3_mcc");
        source.write_mcc(r"objects\weapons\rifle\rifle", "weapon", |_| {});
        let destination = LooseKit::new("port-convert-closes-destination", "haloreach_mcc");
        let mut app = staged_port(&source, &destination, "objects");
        let staging = dialog(&app).staged().expect("staged").dir.0.clone();
        assert!(staging.exists());

        let kit = dialog(&app).kit;
        app.add_kit();
        let other = app.model.kits[app.model.active].id;
        assert_ne!(other, kit);
        app.remove_kit(other);
        assert!(app.dialogs.get::<TagImportDialog>().is_some(), "another kit closing leaves it");

        app.remove_kit(kit);
        assert!(app.dialogs.get::<TagImportDialog>().is_none(), "it closes with its kit");
        assert!(!staging.exists(), "and its staging folder goes with it");
    }
}
