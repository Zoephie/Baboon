//! Import Tags: pull loose tags from another game's editing kit into this one.
//!
//! What a tag *becomes* in another game lives in `blam_tags::convert`, and the
//! folder worker itself is `conversion::run_folder_conversion_job`. This module owns
//! the editor's side: resolving what the user typed or picked, deciding which game
//! it came from, and landing the result in the active kit.

use super::*;
use super::port_window::PortFrom;
use crate::app::documents::changes::ChangedTag;
use crate::core::tag_key::path_within;
use blam_tags::tag_files::tag_files_dx9::{ClassicEngine, ClassicHeader};

/// What a source path turned out to be, measured on a worker.
///
/// Deliberately a *finding* rather than a decision: the dialog shows every field
/// and lets the user overrule the detected profile. A wrong guess that announces
/// itself as a guess is recoverable; one presented as fact is not.
pub(in crate::app) struct ImportSourceFacts {
    pub(in crate::app) path: PathBuf,
    pub(in crate::app) is_folder: bool,
    /// Files that probe as tags — what the import will actually process.
    pub(in crate::app) tag_files: usize,
    /// Files that do not. Shown because "0 tags" and "0 files" are different
    /// mistakes: the first is the wrong folder, the second is a typo.
    pub(in crate::app) skipped_files: usize,
    /// The profile this reads as, and the sentence explaining how that was
    /// decided. `None` when nothing identified it and the user has to say.
    pub(in crate::app) detected_game: Option<(GameId, String)>,
    /// Whether `detected_game` is a fact (the kit the path is in, a classic
    /// header, a layout only one profile fits) rather than a guess among
    /// several. Only a fact locks the Source game box; a guess asks the user
    /// to confirm it, so the box stays theirs to change.
    pub(in crate::app) game_is_settled: bool,
    /// Whether `detected_game` came from the configured kit the path is in,
    /// rather than from the tags themselves.
    pub(in crate::app) game_from_kit: bool,
    /// What the source's tag paths are relative to, for a same-game copy.
    pub(in crate::app) layout: crate::core::kit_import::SourceLayout,
    /// Its files' names, sizes and times when resolved (`source_stamp`): a
    /// conversion staged from it is only used while this still matches.
    pub(in crate::app) stamp: u64,
    /// When the window's conversion has an Include These part: those
    /// source-kit files' stamp as they are now (`files_stamp`). Taken on the
    /// resolve worker, so picking the source again notices one saved since.
    pub(in crate::app) included_stamp: Option<u64>,
}

/// The names, sizes and modified times of every file at `path` (a tag or
/// a folder), folded into one number. Cheaper than reading the files, and
/// enough to tell that a source tag was saved since it was converted.
pub(in crate::app) fn source_stamp(path: &Path) -> u64 {
    if path.is_file() {
        return files_stamp([path]);
    }
    files_stamp(blam_tags::convert::walk_files(path))
}

/// [`source_stamp`] for a list of files: those Include These converted,
/// which are spread about the source's kit rather than in one folder.
/// Added up, so the order they come in doesn't matter.
pub(in crate::app) fn files_stamp<P: AsRef<Path>>(files: impl IntoIterator<Item = P>) -> u64 {
    files
        .into_iter()
        .fold(0u64, |stamp, file| stamp.wrapping_add(one_file_stamp(file.as_ref())))
}

/// One file's part of [`files_stamp`]: its name, size and modified time.
fn one_file_stamp(file: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    file.hash(&mut hasher);
    if let Ok(metadata) = fs::metadata(file) {
        metadata.len().hash(&mut hasher);
        metadata.modified().ok().hash(&mut hasher);
    }
    hasher.finish()
}

/// Built [`NativeTemplateIndex`]es, one per game, for the length of one
/// conversion run.
///
/// Each run builds its own (`run_folder_conversion_job` starts from an empty
/// one), so every staging walks the destination kit again. One entry per game,
/// remembering the tags root it was built from: asked for the same game with
/// another root, the entry is rebuilt rather than reused for the wrong tree.
///
/// More than one entry because a routed conversion converts into each engine it
/// passes through, and each of those hops wants its own kit's templates.
#[derive(Default)]
pub(in crate::app) struct NativeTemplateCache {
    built: HashMap<String, (PathBuf, NativeTemplateIndex)>,
}

impl NativeTemplateCache {
    /// Build the index for `game` if it is missing or was built from a different
    /// kit. Walking a kit takes about a second, so this is the call that has to
    /// not happen twice.
    pub(in crate::app) fn ensure(&mut self, game: &str, tags_root: &Path, definitions_root: &Path) {
        if self
            .built
            .get(game)
            .is_some_and(|(root, _)| root == tags_root)
        {
            return;
        }
        // Without the group table there is nothing to index by, and the run
        // goes on with generated layouts only; said, so a run that started no
        // tag from a kit template is not a mystery.
        let groups = match GameTagIndex::load(definitions_root, game) {
            Ok(groups) => groups,
            Err(error) => {
                eprintln!("No kit templates for {game}: its group table did not load: {error}");
                return;
            }
        };
        self.built.insert(
            game.to_owned(),
            (
                tags_root.to_path_buf(),
                NativeTemplateIndex::build(tags_root, &groups),
            ),
        );
    }
}

impl TemplateSource for NativeTemplateCache {
    fn templates_for(&self, game: &str) -> Option<&NativeTemplateIndex> {
        self.built.get(game).map(|(_, index)| index)
    }
}

/// What happened when a tag was converted, from the point of view of someone who
/// has to decide what to do about it.
pub(in crate::app) enum ConversionOutcome {
    /// Converted with nothing the audit objects to. Write it.
    Clean(Box<TagConversionDraft>),
    /// Refused by default because it loses audited data, and this is the tag
    /// that accepting the loss produces. Nothing is written until somebody says
    /// so; the draft's report says what the default objected to.
    Lossy {
        draft: Box<TagConversionDraft>,
    },
    /// Could not be converted at all, at any loss.
    Failed(String),
}

/// Convert a tag and say which of the three things happened.
///
/// The default policy runs first, and it runs the whole route search — so a pair
/// that can reach the destination without losing anything still does, and only a
/// tag that nothing can carry cleanly pays for the second attempt.
///
/// Deliberately *not* trying to pick the least-lossy route once loss is on the
/// table. Under an accepting policy every route "succeeds", so choosing between
/// them would mean ranking by the number of audited fields lost — and audited
/// means audited *for that pair*. Halo 3 to ODST is not audited at all, so a
/// longer route can report fewer losses while having more places to lose
/// something quietly. Preferring the direct conversion keeps the hops, and the
/// opportunities, to a minimum.
pub(in crate::app) fn convert_tag_outcome(
    source: &TagFile,
    source_game: GameId,
    target_game: GameId,
    definitions_root: &Path,
    kit_roots: &HashMap<String, PathBuf>,
    cache: &mut NativeTemplateCache,
) -> ConversionOutcome {
    let refusal = match convert_tag_routed(
        source,
        source_game,
        target_game,
        definitions_root,
        kit_roots,
        cache,
        LossPolicy::FailClosed,
    ) {
        Ok(draft) => return ConversionOutcome::Clean(Box::new(draft)),
        Err(refusal) => refusal,
    };
    match convert_tag_routed(
        source,
        source_game,
        target_game,
        definitions_root,
        kit_roots,
        cache,
        LossPolicy::Accept,
    ) {
        // Accepting the loss got it through, so the refusal was about data going
        // missing rather than the tag being unconvertible.
        Ok(draft) if !draft.report.fail_closed_losses.is_empty() => ConversionOutcome::Lossy {
            draft: Box::new(draft),
        },
        // Succeeded with nothing recorded as lost, which means the first attempt
        // failed for some other reason that the second happened not to hit. Trust
        // the refusal rather than the surprise.
        Ok(_) | Err(_) => ConversionOutcome::Failed(refusal),
    }
}

/// Convert one tag, routing through intermediate engines when the direct pair
/// refuses to carry it.
///
/// The direct attempt runs first with only the destination's templates, so a
/// conversion that works pays nothing for the fallback existing. Only when it is
/// refused does this go looking: it works out which engines a route could pass
/// through, indexes whichever of those kits are configured, and hands the lot to
/// the engine to walk.
///
/// No intermediate file is ever written. The engine hands each hop the previous
/// one's serialized bytes, so the tag really does pass through Halo 3 on its way
/// from Halo 2 to Reach — it just never touches a kit on the way, which means
/// there is nothing to clean up and a failed hop leaves no debris behind.
/// `kit_roots` maps a game to its **tags** directory, already resolved. Resolving
/// here as well would be wrong rather than merely redundant: `import_tags_root`
/// appends `tags` to anything not already called that, so a second pass turns a
/// perfectly good root into a path that does not exist and the search silently
/// finds no templates at all.
pub(in crate::app) fn convert_tag_routed(
    source: &TagFile,
    source_game: GameId,
    target_game: GameId,
    definitions_root: &Path,
    kit_roots: &HashMap<String, PathBuf>,
    cache: &mut NativeTemplateCache,
    policy: LossPolicy,
) -> Result<TagConversionDraft, String> {
    // The engine reads games, and names a route's waypoints, by id.
    let (source_game, target_game) = (source_game.as_str(), target_game.as_str());
    if let Some(root) = kit_roots.get(target_game) {
        cache.ensure(target_game, root, definitions_root);
    }
    let options = blam_tags::convert::ConversionOptions { loss: policy, ..Default::default() };
    let direct = blam_tags::convert::analyze(
        source,
        source_game,
        target_game,
        definitions_root,
        cache.templates_for(target_game),
        &options,
    );
    let Err(direct_error) = direct else {
        return direct;
    };

    // Only the engines a route could actually pass through — which is a short
    // list, and never includes one outside the span between the two endpoints.
    let waypoints: HashSet<String> = conversion_routes(source_game, target_game)
        .into_iter()
        .flatten()
        .collect();
    if waypoints.len() <= 2 {
        // Nothing to route through; the direct refusal is the whole answer.
        return Err(direct_error);
    }
    for game in &waypoints {
        if let Some(root) = kit_roots.get(game) {
            cache.ensure(game, root, definitions_root);
        }
    }
    blam_tags::convert::analyze_routed(
        source,
        source_game,
        target_game,
        definitions_root,
        cache,
        &options,
    )
}

/// Where the Port window's source game came from, which the short note beside
/// its game box says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum SourceGameOrigin {
    /// Nothing yet: no source, or it was cleared.
    #[default]
    Unknown,
    /// The kit the tags are in, were picked in, or were copied from.
    Kit,
    /// The tags themselves: a classic header or their layout.
    Tags,
    /// Nothing could tell, so the destination's game was taken.
    Assumed,
    /// The user picked it in the box.
    ByHand,
}

pub(in crate::app) struct TagImportDialog {
    /// The workspace this lands in. A modeless dialog outlives the frame that
    /// opened it, so the user can focus another game in between; resolving this
    /// first is what keeps the write on the kit the import was started from.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) target_game: GameId,
    pub(in crate::app) target_tags_root: PathBuf,
    /// What the user typed or picked. A path, not a mode — whether it names a
    /// file or a directory is what decides between one tag and a recursive run,
    /// so a pasted path is as good as the file picker rather than a lesser
    /// version of it.
    pub(in crate::app) source_input: String,
    /// The input `facts` were resolved from. A mismatch is how the dialog knows
    /// to say the path has not been checked yet.
    pub(in crate::app) resolved_input: String,
    pub(in crate::app) resolving: bool,
    pub(in crate::app) facts: Option<ImportSourceFacts>,
    pub(in crate::app) source_game: GameId,
    pub(in crate::app) source_game_note: String,
    /// Where `source_game` came from: what the short note beside the game box
    /// says, without reading `source_game_note`'s prose.
    pub(in crate::app) source_game_origin: SourceGameOrigin,
    /// The user picked `source_game` in the box. Checking the same path again
    /// keeps that choice unless the tags then say for certain what they are.
    pub(in crate::app) source_game_by_hand: bool,
    /// Destination, relative to the target kit's tags root. For a single tag
    /// this includes the leaf name and excludes the extension, which belongs to
    /// the *target* group and so is not known until the conversion is analyzed.
    pub(in crate::app) destination_rel: String,
    /// The folder this dialog was raised on, if it was raised from one. Kept
    /// apart from `destination_rel` so resolving a source can append the
    /// source's own name to it without having to guess what the user typed.
    pub(in crate::app) destination_base: String,
    /// Set the moment the user edits the destination themselves, after which
    /// nothing re-seeds it. Picking a different source should still update a
    /// destination Baboon chose; it must never overwrite one the user chose.
    pub(in crate::app) destination_touched: bool,
    pub(in crate::app) running: bool,
    /// How far a conversion being staged has got.
    pub(in crate::app) progress: Option<FolderConversionProgress>,
    pub(in crate::app) error: Option<String>,
    /// A source already of the kit's game is copied rather than converted.
    pub(in crate::app) copy: CopyImport,
    /// Opened by Copy to Another Kit: the source it was opened with, and
    /// the note naming the kit it comes from. While that source is in the
    /// window, it is copied as it is, whatever its layout says.
    pub(in crate::app) copied_from: Option<(String, String)>,
    /// Port Tags: where the Source pane picks the tags from.
    pub(in crate::app) port_from: PortFrom,
    /// The tags folder of the kit the source is picked in, when it is
    /// picked from a kit.
    pub(in crate::app) source_kit: Option<PathBuf>,
    /// The source's path inside `source_kit`, as typed.
    pub(in crate::app) source_rel: String,
}

impl TagImportDialog {
    /// Whether the resolved facts still describe what is in the path box.
    pub(in crate::app) fn facts_are_current(&self) -> bool {
        self.facts.is_some() && self.resolved_input == normalize_import_input(&self.source_input)
    }

    /// Clear the error left by the last analysis of the source. The facts,
    /// the check and the staged conversion are each dropped by their own
    /// handlers, which know whether the source they describe has changed.
    fn invalidate_analysis(&mut self) {
        self.error = None;
    }
}

/// Tidy a pasted path: Explorer's "Copy as path" wraps it in quotes, and a path
/// dragged from a terminal often arrives with trailing whitespace. Both are
/// paste accidents rather than user intent, and neither names a real file.
pub(in crate::app) fn normalize_import_input(input: &str) -> String {
    input.trim().trim_matches('"').trim().to_owned()
}

/// Tidy a typed destination into a tag path with no leading, trailing or
/// doubled separators.
pub(in crate::app) fn normalize_import_rel(input: &str) -> String {
    tag_path::segments(&tag_path::from_input(input))
        .map(str::trim)
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect::<Vec<_>>()
        .join("\\")
}

/// Where a source lands by default: under `base`, keeping its own name.
///
/// A folder keeps its whole name and a file only its stem, because the file's
/// extension names the *source* group and the imported tag's will name the
/// target's — `rifle.weapon` from Halo 3 is `rifle`, not `rifle.weapon`, before
/// Reach's extension goes back on.
pub(in crate::app) fn seeded_destination(base: &str, source: &Path, is_folder: bool) -> String {
    let leaf = if is_folder {
        source.file_name()
    } else {
        source.file_stem()
    }
    .and_then(|name| name.to_str())
    .unwrap_or_default();
    normalize_import_rel(&tag_path::join(base, leaf))
}

/// The four paths the folder worker wants, from the two the user gave.
pub(in crate::app) struct FolderImportPlan {
    pub(in crate::app) source_root: PathBuf,
    pub(in crate::app) source_rel_path: PathBuf,
    pub(in crate::app) destination_parent: PathBuf,
    pub(in crate::app) destination_label: String,
}

/// Split the source folder and the typed destination into what the worker wants.
///
/// The worker reads relative to a root and writes relative to a parent, so both
/// paths are split at their last component. That split lives here rather than
/// inline because it is the part most likely to be silently wrong: swap a parent
/// for a leaf and it still typechecks, still writes files, and still reports
/// success — just one directory level away from where the user asked.
pub(in crate::app) fn plan_folder_import(
    source_folder: &Path,
    tags_root: &Path,
    destination_rel: &str,
) -> Result<FolderImportPlan, String> {
    let relative = normalize_import_rel(destination_rel);
    if relative.is_empty() {
        return Err("Enter a destination folder for the imported tags".to_owned());
    }
    if !tag_path::stays_inside(&relative) {
        return Err(crate::core::kit_import::outside_the_kit(&relative));
    }
    let source_folder = normalize_conversion_path(source_folder);
    let output_root = normalize_conversion_path(&tags_root.join(tag_path::to_relative(&relative)));
    // Either way round is the same accident: a run that reads what it is writing.
    // In any letter case, since Windows treats `Objects` and `objects` as one.
    if path_within(&output_root, &source_folder) || path_within(&source_folder, &output_root) {
        return Err("The destination must not overlap the folder being imported".to_owned());
    }
    // The source folder's own parent becomes the worker's root, so the relative
    // paths it builds keep the folder's name at the top — which is what makes
    // the destination mirror the source's shape rather than flattening it.
    let source_root = source_folder
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "Choose a folder inside a kit, not a drive root".to_owned())?;
    let source_rel_path = source_folder
        .file_name()
        .map(PathBuf::from)
        .ok_or_else(|| "Choose a folder inside a kit, not a drive root".to_owned())?;
    let destination_parent = output_root
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "Enter a destination folder for the imported tags".to_owned())?;
    let destination_label = output_root
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .ok_or_else(|| "Enter a destination folder for the imported tags".to_owned())?;
    Ok(FolderImportPlan {
        source_root,
        source_rel_path,
        destination_parent,
        destination_label,
    })
}

/// The profiles that can be imported *from*, given where the tags are going.
pub(in crate::app) fn import_sources_for(target_game: GameId) -> Vec<GameId> {
    conversion_profiles()
        .filter(|source| conversion_pair_supported(source.as_str(), target_game.as_str()))
        .collect()
}

/// The engine's conversion profiles, in its order: every game a tag can be
/// converted from or to.
pub(in crate::app) fn conversion_profiles() -> impl Iterator<Item = GameId> {
    CONVERSION_PROFILES.iter().filter_map(|profile| GameId::from_id(profile))
}

impl Baboon {

    /// Whether the import has to stop before writing: its kit is read-only,
    /// or has closed since the window opened. A closed kit's folder is not
    /// written to just because the window still names it.
    pub(in crate::app) fn refuse_read_only_tag_import(&mut self) -> bool {
        let Some(kit) = self.dialogs.get::<TagImportDialog>().map(|dialog| dialog.kit) else {
            return false;
        };
        match self.model.kit_index(kit) {
            Some(index) => self.refuse_read_only_edit(index),
            None => {
                self.model.warning("The kit this import was going into has closed");
                true
            }
        }
    }

    /// Open Port Tags for the active kit, to bring in tags from another kit
    /// or a download: its own game's copied as they are, another game's
    /// converted. `destination_rel` pre-fills the destination from a
    /// right-clicked folder.
    pub(in crate::app) fn open_port_tags_dialog(&mut self, destination_rel: Option<String>) {
        let title = "Port Tags";
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        let Some(target_game) = self.model.source().and_then(|source| source.game) else {
            self.model.warning(format!("{title} needs a loaded editing kit with a detected game"));
            return;
        };
        let Some(target_tags_root) = self.model.loaded_tags_root() else {
            self.model.warning(format!("{title} needs a loaded tags folder"));
            return;
        };
        let source_game = target_game;
        let base = destination_rel
            .map(|rel| normalize_import_rel(&rel))
            .unwrap_or_default();

        self.dialogs.open(TagImportDialog {
            kit: self.model.active_kit_id(),
            target_game,
            target_tags_root,
            source_input: String::new(),
            resolved_input: String::new(),
            resolving: false,
            facts: None,
            source_game,
            source_game_note: String::new(),
            source_game_origin: SourceGameOrigin::Unknown,
            source_game_by_hand: false,
            destination_rel: base.clone(),
            destination_base: base,
            destination_touched: false,
            running: false,
            progress: None,
            error: None,
            copy: CopyImport::default(),
            copied_from: None,
            port_from: PortFrom::default(),
            source_kit: None,
            source_rel: String::new(),
        });
    }

    pub(in crate::app) fn choose_import_source_file(&mut self, ctx: &egui::Context) {
        let start = self.import_picker_directory();
        let mut picker = rfd::FileDialog::new().set_title("Choose a tag to import");
        if let Some(start) = start {
            picker = picker.set_directory(start);
        }
        let Some(picked) = picker.pick_file() else {
            return;
        };
        self.set_import_source(&picked, ctx);
    }

    pub(in crate::app) fn choose_import_source_folder(&mut self, ctx: &egui::Context) {
        let start = self.import_picker_directory();
        let mut picker = rfd::FileDialog::new().set_title("Choose a folder of tags to import");
        if let Some(start) = start {
            picker = picker.set_directory(start);
        }
        let Some(picked) = picker.pick_folder() else {
            return;
        };
        self.set_import_source(&picked, ctx);
    }

    /// Where a picker should open.
    ///
    /// Whatever is already in the box wins, then the kit for the profile the
    /// dialog is currently set to import from. Only then anything else — and
    /// that last case is sorted, because the configured kits come from a map and
    /// a picker that opens somewhere different each time is worse than one that
    /// opens somewhere merely unhelpful.
    fn import_picker_directory(&self) -> Option<PathBuf> {
        let dialog = self.dialogs.get::<TagImportDialog>()?;
        let current = normalize_import_input(&dialog.source_input);
        // In Editing Kit mode with nothing picked yet, the kit is the start.
        if current.is_empty()
            && dialog.port_from.is_kit()
            && let Some(kit) = dialog.source_kit.as_ref().filter(|kit| kit.is_dir())
        {
            return Some(kit.clone());
        }
        if !current.is_empty() {
            let path = PathBuf::from(&current);
            let start = if path.is_dir() {
                Some(path)
            } else {
                path.parent().map(Path::to_path_buf)
            };
            if let Some(start) = start.filter(|path| path.is_dir()) {
                return Some(start);
            }
        }
        let configured = crate::app::kits::configured_kit_roots(&self.model.prefs);
        if let Some(root) = configured
            .iter()
            .find(|(game, _)| *game == dialog.source_game)
            .map(|(_, root)| import_tags_root(root))
            .filter(|root| root.is_dir())
        {
            return Some(root);
        }
        configured
            .into_iter()
            .filter(|(game, _)| *game != dialog.target_game)
            .map(|(_, root)| import_tags_root(&root))
            .find(|root| root.is_dir())
    }

    pub(in crate::app) fn set_import_source(&mut self, path: &Path, ctx: &egui::Context) {
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            dialog.source_input = path.display().to_string();
            dialog.facts = None;
            dialog.invalidate_analysis();
        }
        self.resolve_import_source(ctx);
    }

    /// Work out what the source path is, on a worker.
    ///
    /// Off the UI thread because the path may be a whole kit's `tags` tree —
    /// counting what is in there means opening every file's header, and 97,000
    /// of those is not something to do between frames.
    pub(in crate::app) fn resolve_import_source(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialogs.get::<TagImportDialog>() else {
            return;
        };
        if dialog.resolving {
            return;
        }
        let input = normalize_import_input(&dialog.source_input);
        if input.is_empty() {
            if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
                dialog.facts = None;
                dialog.resolved_input = String::new();
                dialog.invalidate_analysis();
            }
            return;
        }
        let kit_roots = detection_kit_roots(&self.model);
        let tags_roots = known_tags_roots(&self.model);
        // The game the tags are going into: when a tag fits several profiles
        // equally and one of them is this, its bytes are already the right
        // shape.
        let target_game = self
            .model
            .kit_index(dialog.kit)
            .and_then(|index| self.model.kits[index].source.as_ref())
            .and_then(|source| source.game);
        // What Include These converted for this window, to see whether any
        // of it has been saved since.
        let included = dialog
            .copy
            .staged
            .as_ref()
            .and_then(|staged| staged.included.as_ref())
            .map(|part| part.sources.clone());
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            dialog.resolving = true;
            dialog.error = None;
        }
        // A walk that panicked used to send nothing, leaving the dialog
        // "Checking what is in there..." and repainting every frame for good.
        let panic_input = input.clone();
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::ImportSourceResolved {
                result: resolve_import_source_job(&input, &kit_roots, &tags_roots, target_game).map(
                    |mut facts| {
                        facts.included_stamp = included.as_deref().map(files_stamp);
                        facts
                    },
                ),
                input,
            },
            move |error| WorkerMessage::ImportSourceResolved {
                input: panic_input,
                result: Err(format!("Checking the import source failed: {error}")),
            },
        );
    }

    pub(in crate::app) fn handle_import_source_resolved(
        &mut self,
        input: String,
        result: Result<ImportSourceFacts, String>,
        ctx: &egui::Context,
    ) {
        let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() else {
            return;
        };
        dialog.resolving = false;
        // The user may have kept typing while the walk ran. Landing stale facts
        // on a path they have since changed is worse than showing none. A check
        // asked for meanwhile was refused while this one ran, so the path now
        // in the box is checked here instead of waiting for the user to ask
        // again.
        if normalize_import_input(&dialog.source_input) != input {
            self.resolve_import_source(ctx);
            return;
        }
        let same_input = dialog.resolved_input == input;
        dialog.resolved_input = input;
        dialog.invalidate_analysis();
        match result {
            Ok(facts) => {
                // The same path checked again (focus left the box) keeps a game
                // the user picked by hand, unless the tags now settle it.
                let keep_hand_choice = same_input && dialog.source_game_by_hand && !facts.game_is_settled;
                let copied_from = dialog
                    .copied_from
                    .as_ref()
                    .filter(|(source, _)| normalize_import_input(source) == dialog.resolved_input)
                    .map(|(_, note)| note.clone());
                if let Some(note) = copied_from {
                    // Its game was set from the kit it came from.
                    dialog.source_game_note = note;
                    dialog.source_game_origin = SourceGameOrigin::Kit;
                } else if dialog.port_from.is_kit() && dialog.source_kit.is_some() {
                    // Picked in a kit: the tags are that kit's game, which
                    // the Source pane set.
                } else if keep_hand_choice {
                    // Left as the user chose it.
                } else if let Some((game, note)) = facts.detected_game.clone() {
                    // Another game's tags are converted as they're ported.
                    dialog.source_game = game;
                    dialog.source_game_note = note;
                    dialog.source_game_origin = if facts.game_from_kit {
                        SourceGameOrigin::Kit
                    } else {
                        SourceGameOrigin::Tags
                    };
                    dialog.source_game_by_hand = false;
                } else {
                    dialog.source_game = dialog.target_game;
                    dialog.source_game_note = format!(
                        "Couldn't tell which game these are from, so they're taken as {}",
                        dialog.target_game
                    );
                    dialog.source_game_origin = SourceGameOrigin::Assumed;
                    dialog.source_game_by_hand = false;
                }
                // Land the source under the folder this was raised on, keeping
                // its own name, or at the path it has in its own kit: the
                // answer the user would have typed, whichever game the tags
                // are. Skipped once they have edited the destination
                // themselves.
                if !dialog.destination_touched {
                    dialog.destination_rel = dialog.copy_seed(&facts.layout, facts.is_folder);
                }
                // A tag Include These converted was saved since: the whole
                // conversion starts again. Include These alone can't redo
                // its part, as the staging folder already holds those tags.
                let included_changed = dialog
                    .copy
                    .staged
                    .as_ref()
                    .and_then(|staged| staged.included.as_ref())
                    .zip(facts.included_stamp)
                    .is_some_and(|(part, now)| now != part.stamp);
                if included_changed {
                    dialog.copy.staged = None;
                }
                dialog.facts = Some(facts);
            }
            Err(error) => {
                dialog.facts = None;
                dialog.error = Some(error);
            }
        }
    }

    /// Run the import.
    ///
    /// Neither half writes from here: a single tag goes off to be converted and
    /// is written when that lands, and a folder is converted and written by its
    /// own worker. Both report back through the receive loop, which is where the
    /// browser refresh gets its context.
    pub(in crate::app) fn begin_tag_import(&mut self) {
        let Some(dialog) = self.dialogs.get::<TagImportDialog>() else {
            return;
        };
        if dialog.running || dialog.resolving {
            return;
        }
        self.begin_copy_import();
    }

    pub(in crate::app) fn handle_folder_conversion_progress(
        &mut self,
        progress: FolderConversionProgress,
    ) {
        // The Port Tags window draws this progress itself. The status bar is
        // shared by every workspace and nothing clears it when the run ends,
        // so writing the phase there would outlive the run and overwrite what
        // the user's own actions said.
        // Only a run the window still holds: one it let go of may already
        // have queued a message before it saw its cancel flag.
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>()
            && [&dialog.copy.stage_stop, &dialog.copy.include_stop]
                .into_iter()
                .flatten()
                .any(|stop| stop.guards(progress.run))
        {
            dialog.progress = Some(progress);
        }
    }

    /// A port, its undo or a fix of its references changed files under `kit`:
    /// `written` says which, worked out on the worker that wrote them. Whoever
    /// shows one of those tags hears of it and the browser lists what is
    /// there now. The folder watch leaves Baboon's own files alone, so the
    /// open tags are checked against theirs from here: one without unsaved
    /// edits is read again, any other gets its banner.
    pub(in crate::app) fn import_landed(&mut self, kit: KitId, written: Vec<ChangedTag>, ctx: &egui::Context) {
        let Some(index) = self.model.kit_index(kit) else {
            return;
        };
        self.queue_changes(kit, written);
        self.model.kits[index].disk.check_due = true;
        self.refresh_after_import(kit, ctx);
    }

    /// Show what a finished port or undo wrote in `kit`'s browser. The
    /// refresh runs on that kit, wherever the user is working now, rather
    /// than moving them to it; and one that cannot start yet (a scan or
    /// refresh is running) waits for it to end instead of being dropped,
    /// which left the new tags out of the browser until some later refresh.
    pub(in crate::app) fn refresh_after_import(&mut self, kit: KitId, ctx: &egui::Context) {
        let Some(index) = self.model.kit_index(kit) else {
            return;
        };
        let target = &mut self.model.kits[index];
        if !target
            .source
            .as_ref()
            .is_some_and(|source| source.source.is_loose_folder())
        {
            return;
        }
        // Relist the folders too, as a refresh the user asks for does: a port
        // can make folders the tag index alone would not show.
        target.index_jobs.refresh_browser = true;
        let busy = target.scanning_entries
            || target.index_jobs.refreshing
            || self.tag_ops.folder_refactor.is_some();
        if busy {
            self.refresh_entry_index_soon(index, ctx);
        } else {
            self.begin_refresh_entry_index_in(index, ctx);
        }
    }
}

/// A kit path may be configured as the kit root or as its `tags` folder.
pub(in crate::app) fn import_tags_root(path: &Path) -> PathBuf {
    if path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("tags"))
    {
        path.to_path_buf()
    } else {
        path.join("tags")
    }
}

/// Measure what a source path holds, and work out which game it came from.
fn resolve_import_source_job(
    input: &str,
    kit_roots: &[(GameId, PathBuf)],
    tags_roots: &[PathBuf],
    target_game: Option<GameId>,
) -> Result<ImportSourceFacts, String> {
    let path = PathBuf::from(input);
    let layout = crate::core::kit_import::source_layout(&path, tags_roots);
    let metadata = fs::metadata(&path)
        .map_err(|error| format!("Could not open {}: {error}", path.display()))?;

    // Only whether each file is a tag is wanted here, so its header is
    // probed and no entry built: building one listed every folder on the
    // file's path to spell it as on disk, for every file of a whole kit.
    if metadata.is_file() {
        // Checked for a tag signature; what group it is doesn't matter here.
        crate::core::source::probe_tag_group(&path)
            .map_err(|error| format!("Could not identify {}: {error}", path.display()))?
            .ok_or_else(|| {
                format!(
                    "{} is not a tag file — its header carries no tag signature",
                    path.display()
                )
            })?;
        let detected = detect_import_game(&path, kit_roots, Some(&path), target_game);
        let game_from_kit = kit_game(&path, kit_roots).is_some();
        return Ok(ImportSourceFacts {
            stamp: source_stamp(&path),
            included_stamp: None,
            path,
            is_folder: false,
            tag_files: 1,
            skipped_files: 0,
            game_is_settled: detected.as_ref().is_some_and(|(_, _, settled)| *settled),
            game_from_kit,
            detected_game: detected.map(|(game, note, _)| (game, note)),
            layout,
        });
    }

    if !metadata.is_dir() {
        return Err(format!("{} is neither a file nor a folder", path.display()));
    }

    let mut tag_files = 0usize;
    let mut skipped_files = 0usize;
    let mut samples = Vec::new();
    // The stamp is folded in on this one walk: a second walk for
    // `source_stamp` was another full pass over a kit of 97,000 files.
    let mut stamp = 0u64;
    for file in blam_tags::convert::walk_files(&path) {
        stamp = stamp.wrapping_add(one_file_stamp(&file));
        match crate::core::source::probe_tag_group(&file) {
            Ok(Some(_)) => {
                tag_files += 1;
                if samples.len() < FOLDER_DETECTION_SAMPLES {
                    samples.push(file);
                }
            }
            // An unreadable file counts as skipped rather than failing the whole
            // resolve: one locked file should not stop the user seeing that a
            // folder holds four thousand tags.
            Ok(None) | Err(_) => skipped_files += 1,
        }
    }
    let detected = detect_folder_game(&path, kit_roots, &samples, target_game);
    let game_from_kit = kit_game(&path, kit_roots).is_some();
    Ok(ImportSourceFacts {
        stamp,
        included_stamp: None,
        path,
        is_folder: true,
        tag_files,
        skipped_files,
        game_is_settled: detected.as_ref().is_some_and(|(_, _, settled)| *settled),
        game_from_kit,
        detected_game: detected.map(|(game, note, _)| (game, note)),
        layout,
    })
}

/// Every kit root a source path can sit inside, with its game: the same kits
/// the window's kit lists offer. The configured roots alone keep one kit per
/// game, so a tag picked from an open kit or a second profile of the same game
/// fell through to guessing from its content. The deepest match wins in
/// [`detect_import_game`], so listing a game twice is harmless.
pub(in crate::app) fn detection_kit_roots(model: &Model) -> Vec<(GameId, PathBuf)> {
    let mut roots = crate::app::kits::configured_kit_roots(&model.prefs);
    roots.extend(
        model
            .prefs
            .custom_editing_kit_profiles
            .iter()
            .map(|profile| (profile.game, profile.root.clone())),
    );
    roots.extend(model.kits.iter().filter_map(|kit| {
        let source = &kit.source.as_ref()?.source;
        Some((source.game()?, source.loose_root()?.to_path_buf()))
    }));
    roots
}

/// How many of a folder's tags its game is guessed from, at most.
const FOLDER_DETECTION_SAMPLES: usize = 8;

/// [`detect_import_game`] for a folder, from up to
/// [`FOLDER_DETECTION_SAMPLES`] of its tags. The first tag alone may be of a
/// group several profiles share, which announced the whole folder as the
/// first of them even when a later tag fits exactly one; so the first sample
/// that settles the game wins, and the first answer stands only when none do.
fn detect_folder_game(
    path: &Path,
    kit_roots: &[(GameId, PathBuf)],
    samples: &[PathBuf],
    target_game: Option<GameId>,
) -> Option<(GameId, String, bool)> {
    if samples.is_empty() {
        return detect_import_game(path, kit_roots, None, target_game);
    }
    let mut first = None;
    for sample in samples {
        let detected = detect_import_game(path, kit_roots, Some(sample), target_game);
        if detected.as_ref().is_some_and(|(_, _, settled)| *settled) {
            return detected;
        }
        if first.is_none() {
            first = detected;
        }
    }
    first
}

/// The game of the innermost configured kit `path` is inside, when that game
/// is a conversion profile or the 1999 Halo CE, whose tags are only copied: the first and surest rule of
/// [`detect_import_game`].
fn kit_game(path: &Path, kit_roots: &[(GameId, PathBuf)]) -> Option<GameId> {
    let normalized = normalize_conversion_path(path);
    let mut best: Option<(usize, GameId)> = None;
    for (game, root) in kit_roots {
        let root = normalize_conversion_path(root);
        if path_within(&normalized, &root) {
            let depth = root.components().count();
            if best.is_none_or(|(seen, _)| depth > seen) {
                best = Some((depth, *game));
            }
        }
    }
    best.map(|(_, game)| game)
        .filter(|game| *game == GameId::HaloCeSpeartest || CONVERSION_PROFILES.contains(&game.as_str()))
}

/// Decide which game a source was authored for, preferring the answer that
/// cannot be wrong.
///
/// Where the file *is* beats what it contains: a path inside a configured
/// editing kit names the game outright, whereas a layout comparison can only say
/// which profiles a tag is *compatible* with, and simple groups are compatible
/// with several. Content is the fallback for a tag sitting outside any kit.
fn detect_import_game(
    path: &Path,
    kit_roots: &[(GameId, PathBuf)],
    sample: Option<&Path>,
    target_game: Option<GameId>,
) -> Option<(GameId, String, bool)> {
    if let Some(game) = kit_game(path, kit_roots) {
        return Some((
            game,
            format!("Inside the configured {game} editing kit"),
            true,
        ));
    }

    let sample = sample?;
    // Asked first: the classic header reads as Halo CE's either way.
    if crate::core::group_folders::file_is_speartest_tag(sample) {
        return Some((
            GameId::HaloCeSpeartest,
            "Its header holds its own name, as only a 1999 Halo CE tag's does".to_owned(),
            true,
        ));
    }
    let bytes = fs::read(sample).ok()?;

    // A classic container names its engine in the header, which is a fact rather
    // than an inference — and the only signal available, since a classic tag
    // carries no embedded layout to compare against anything.
    if let Some((_, engine)) = ClassicHeader::parse(&bytes) {
        let game = match engine {
            ClassicEngine::HaloCe => GameId::HaloCe,
            ClassicEngine::Halo2V1
            | ClassicEngine::Halo2V2
            | ClassicEngine::Halo2V3
            | ClassicEngine::Halo2V4 => GameId::Halo2,
            ClassicEngine::HaloCeSpeartest => GameId::HaloCeSpeartest,
        };
        return Some((
            game,
            format!("The tag's classic header says {engine:?}"),
            true,
        ));
    }

    let imported = TagFile::read_from_vec(bytes).ok()?;
    let group_tag = imported.header.group_tag;
    let matches = conversion_profiles()
        .filter(|profile| {
            crate::app::import::single_tag::profile_fit(*profile, group_tag, &imported)
                .is_some_and(|fit| fit.is_identical())
        })
        .collect::<Vec<_>>();
    let listed = |several: &[GameId]| several.iter().map(|game| game.as_str()).collect::<Vec<_>>().join(", ");
    match matches.as_slice() {
        [] => None,
        [only] => Some((
            *only,
            format!("Its layout matches {only} and no other profile"),
            true,
        )),
        // The destination fitting settles it, as it does for a single tag:
        // the bytes are already the shape it reads, and taking the first
        // profile in table order converted a Reach tag through Halo 3 instead
        // of copying it.
        several if target_game.is_some_and(|target| several.contains(&target)) => {
            let target = target_game.unwrap_or(several[0]);
            Some((
                target,
                format!(
                    "Its layout fits {} ({}), including {target}, where it is going",
                    several.len(),
                    listed(several)
                ),
                true,
            ))
        }
        several => Some((
            several[0],
            format!(
                "Its layout fits {} equally well ({}) — confirm which one it is",
                several.len(),
                listed(several)
            ),
            false,
        )),
    }
}

impl Model {
    /// Whether Import Tags can act on the active kit. Loose kits only: a
    /// monolithic cache is read-only, and a Campaign Evolved container has its
    /// own import path because a tag there is a package, not a file.
    pub(in crate::app) fn can_import_tags(&self) -> bool {
        if self.editing_kit_is_read_only(self.active) {
            return false;
        }
        self.source().is_some_and(|source| {
            source.source.is_loose_folder() && source.game.is_some()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// A folder's stamp, taken on the walk that counts its tags, is the one
    /// `source_stamp` gives, so a staged conversion still matches it.
    #[test]
    fn a_folders_resolved_stamp_matches_its_source_stamp() {
        let kit = crate::app::loose_fixture::LooseKit::new("resolve-stamp", "halo3_mcc");
        let first = kit.write_mcc(r"objects\a", "bitmap", |_| {});
        kit.write_mcc(r"objects\nested\b", "bitmap", |_| {});
        let folder = first.parent().unwrap().to_path_buf();
        std::fs::write(folder.join("notes.txt"), b"not a tag").unwrap();
        let facts = resolve_import_source_job(&folder.display().to_string(), &[], &[], None)
            .expect("resolve the folder");
        assert_eq!(facts.tag_files, 2);
        assert_eq!(facts.skipped_files, 1);
        assert_eq!(facts.stamp, source_stamp(&folder));
    }

    /// A port that finishes into a kit the user has moved away from
    /// refreshes that kit where it is, without taking them back to it; and
    /// one that finishes during a scan waits for the scan rather than being
    /// dropped.
    #[test]
    fn a_finished_port_refreshes_its_kit_without_moving_focus() {
        let kit = crate::app::loose_fixture::LooseKit::new("refresh-after-port", "halo3_mcc");
        let mut app = Baboon::for_test();
        kit.install(&mut app);
        let ported = app.model.kits[0].id;
        let other = app.add_kit();
        let ctx = egui::Context::default();

        app.refresh_after_import(ported, &ctx);
        assert_eq!(app.model.active_kit_id(), other, "focus stayed where the user is");
        let jobs = &app.model.kits[0].index_jobs;
        assert!(jobs.refreshing, "the ported kit's refresh started");
        assert!(jobs.refresh_browser);

        app.model.kits[0].index_jobs.refreshing = false;
        app.model.kits[0].index_jobs.refresh_browser = false;
        app.model.kits[0].scanning_entries = true;
        app.refresh_after_import(ported, &ctx);
        let jobs = &app.model.kits[0].index_jobs;
        assert!(!jobs.refreshing, "nothing starts during a scan");
        assert!(jobs.refresh_again, "the refresh waits for the scan");
        assert!(jobs.refresh_browser);
        assert_eq!(app.model.active_kit_id(), other);
    }

    /// A tag that was replaced while it was open is read again, though the
    /// folder watch says nothing of files Baboon wrote; one with unsaved edits
    /// keeps them and is offered the new file.
    #[test]
    fn a_tag_replaced_while_it_was_open_is_read_again_unless_it_was_edited() {
        use crate::app::documents::DiskNotice;
        use crate::app::documents::commit::written_changes;
        use crate::app::loose_fixture::{LooseKit, app, ctx, edit_field, pump_until, real_of};
        const DISTANCE: &str = "disappear distance";

        let fixture = LooseKit::new("replaced-while-open", "halo3_mcc");
        for name in ["crate", "barrel"] {
            fixture.write_mcc(name, "model", |_| {});
        }
        let mut app = app();
        fixture.install(&mut app);
        let clean = fixture.open(&mut app, "crate.model");
        let edited = fixture.open(&mut app, "barrel.model");
        edit_field(&mut app, &edited, DISTANCE, "3");

        let files = ["crate", "barrel"].map(|name| {
            fixture.write_mcc(name, "model", |tag| {
                tag.root_mut().field_mut(DISTANCE).unwrap().set(TagFieldData::Real(7.5)).unwrap();
            })
        });
        let kit = app.model.kits[0].id;
        let tags = app.model.kits[0].source.as_ref().unwrap().tags.clone();
        let written = written_changes(&tags, &files, blam_tags::ChangeCause::Import);
        assert_eq!(written.len(), 2);
        app.import_landed(kit, written, &ctx());
        app.check_open_tags_on_watch(&ctx());
        pump_until(&mut app, "both answers", |app| {
            let kit = &app.model.kits[0];
            real_of(kit.parsed_tags[&clean].tag(), DISTANCE) == Some(7.5) && kit.disk.notices.contains_key(&edited)
        });

        let kit = &app.model.kits[0];
        assert!(!kit.parsed_tags[&clean].dirty.is_set());
        assert!(matches!(kit.disk.notices.get(&edited), Some(DiskNotice::Changed(_))));
        assert_eq!(real_of(kit.parsed_tags[&edited].tag(), DISTANCE), Some(3.0));
    }

    /// A kit closed while Import Tags was open on it is not written into:
    /// the window still names its tags folder, but nothing owns that folder
    /// in Baboon any more.
    #[test]
    fn an_import_into_a_closed_kit_is_refused() {
        let mut app = Baboon::for_test();
        let game = Some(GameId::Halo3);
        app.install_loaded_source(LoadedSourceData {
            label: "H3EK".to_owned(),
            game,
            complete_scan: false,
            ..LoadedSourceData::for_test(
                TagSource::LooseFolder {
                    root: PathBuf::from("/nonexistent-baboon-import/tags"),
                    game,
                    definitions_root: PathBuf::new(),
                },
                Vec::new(),
            )
        });
        app.open_port_tags_dialog(None);
        assert!(app.dialogs.get::<TagImportDialog>().is_some(), "{}", app.model.status);
        let kit = app.model.kits[0].id;
        // The window closes with its kit (`port_tags_closes_with_its_kit`);
        // were one left naming it, it still wouldn't write there.
        let window = app.dialogs.close::<TagImportDialog>().unwrap();
        app.remove_kit(kit);
        app.dialogs.open(window);

        app.begin_copy_import();

        assert_eq!(app.model.status, "The kit this import was going into has closed");
    }

    // Where the wall-clock of one conversion actually goes.
    //
    // Diagnostic, not a gate: run with `--ignored --nocapture` against real kits.
    // Every number here is measured on this machine's installed kits, so it is a
    // profile rather than an assertion.

    fn kit(path: PathBuf) -> Option<PathBuf> {
        path.is_dir().then_some(path)
    }

    /// First `.bitmap` under `root`, depth-first by sorted name.
    fn first_bitmap(root: &Path) -> Option<PathBuf> {
        let mut found: Option<PathBuf> = None;
        for path in blam_tags::convert::walk_files(root) {
            if path.extension().and_then(|e| e.to_str()) == Some("bitmap")
                && found.as_ref().is_none_or(|best| &path < best)
            {
                found = Some(path);
            }
        }
        found
    }

    #[test]
    #[ignore = "diagnostic; needs H3EK and HREK"]
    fn report_where_a_single_bitmap_conversion_spends_its_time() {
        let (Some(source_tags), Some(target_tags)) =
            (kit(crate::core::test_kits::h3ek_tags()), kit(crate::core::test_kits::hrek_tags()))
        else {
            eprintln!("skipping: set BLAM_TEST_H3EK and BLAM_TEST_HREK to the kits' tags folders");
            return;
        };
        let definitions = locate_definitions_root();

        let clock = Instant::now();
        let Some(source_path) = first_bitmap(&source_tags) else {
            eprintln!("skipping: H3EK ships no .bitmap");
            return;
        };
        eprintln!(
            "find a source bitmap:            {:>8.0} ms  ({})",
            clock.elapsed().as_secs_f64() * 1000.0,
            source_path.display()
        );

        let clock = Instant::now();
        let source = crate::core::source::read_tag_at_path(
            &source_path,
            Some(GameId::Halo3),
            Some(&definitions),
            u32::from_be_bytes(*b"bitm"),
        )
        .unwrap();
        eprintln!(
            "read the source tag:             {:>8.0} ms  ({} bytes on disk)",
            clock.elapsed().as_secs_f64() * 1000.0,
            fs::metadata(&source_path).map(|m| m.len()).unwrap_or(0)
        );

        let clock = Instant::now();
        let target_groups =
            blam_tags::convert::GameTagIndex::load(&definitions, "haloreach_mcc").unwrap();
        eprintln!(
            "GameTagIndex::load:              {:>8.0} ms",
            clock.elapsed().as_secs_f64() * 1000.0
        );

        let clock = Instant::now();
        let templates = blam_tags::convert::NativeTemplateIndex::build(&target_tags, &target_groups);
        eprintln!(
            "NativeTemplateIndex::build:      {:>8.0} ms  (walks the whole target kit)",
            clock.elapsed().as_secs_f64() * 1000.0
        );

        // With templates: this is what the dialog does today.
        let clock = Instant::now();
        let with = blam_tags::convert::analyze(
            &source,
            "halo3_mcc",
            "haloreach_mcc",
            &definitions,
            Some(&templates),
            &blam_tags::convert::ConversionOptions::default(),
        );
        let with_ms = clock.elapsed().as_secs_f64() * 1000.0;
        eprintln!(
            "analyze WITH templates:          {:>8.0} ms  -> {}",
            with_ms,
            match &with {
                Ok(draft) => format!(
                    "ok, template {}",
                    draft
                        .native_layout_template
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "(none found)".to_owned())
                ),
                Err(error) => format!("ERR {error}"),
            }
        );

        // Second call on the same index: the byte cache should make it ~free, which
        // tells us whether the cost is finding the template or converting the tag.
        let clock = Instant::now();
        let _ = blam_tags::convert::analyze(
            &source,
            "halo3_mcc",
            "haloreach_mcc",
            &definitions,
            Some(&templates),
            &blam_tags::convert::ConversionOptions::default(),
        );
        eprintln!(
            "analyze again (template cached): {:>8.0} ms",
            clock.elapsed().as_secs_f64() * 1000.0
        );

        // Without templates: isolates the conversion itself from template hunting.
        let clock = Instant::now();
        let _ = blam_tags::convert::analyze(
            &source,
            "halo3_mcc",
            "haloreach_mcc",
            &definitions,
            None,
            &blam_tags::convert::ConversionOptions::default(),
        );
        eprintln!(
            "analyze WITHOUT templates:       {:>8.0} ms",
            clock.elapsed().as_secs_f64() * 1000.0
        );
    }

    /// Why the hunt scans everything: what the acceptance test actually accepts.
    ///
    /// `find_native_target_template` walks a group's tags in sorted order and takes
    /// the first whose header `version` is not `u32::MAX`. Stock tags are written
    /// with `-1` when no per-file source revision is known — so the question this
    /// answers is how many tags in a real kit have one at all, and how deep into the
    /// sorted list the first of them sits.
    #[test]
    #[ignore = "diagnostic; needs HREK"]
    fn report_how_deep_the_template_hunt_has_to_dig() {
        let Some(target_tags) = kit(crate::core::test_kits::hrek_tags()) else {
            eprintln!("skipping: set BLAM_TEST_HREK to a Halo Reach kit's tags folder");
            return;
        };
        let all = blam_tags::convert::walk_files(&target_tags);
        for extension in ["bitmap", "weapon", "particle", "model", "biped", "effect"] {
            let mut paths: Vec<PathBuf> = all
                .iter()
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some(extension))
                .cloned()
                .collect();
            paths.sort();
            if paths.is_empty() {
                eprintln!(".{extension:<10} none shipped");
                continue;
            }
            let clock = Instant::now();
            let mut accepted = 0usize;
            let mut first_accepted = None;
            let mut bytes_to_first = 0u64;
            let mut total_bytes = 0u64;
            for (index, path) in paths.iter().enumerate() {
                let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                total_bytes += size;
                if first_accepted.is_none() {
                    bytes_to_first += size;
                }
                let Ok(tag) = TagFile::read(path) else {
                    continue;
                };
                if tag.header.version != u32::MAX {
                    accepted += 1;
                    if first_accepted.is_none() {
                        first_accepted = Some(index);
                    }
                }
            }
            eprintln!(
                ".{extension:<10} {:>5} shipped ({:>7.1} MB), {accepted:>5} accepted; first at              index {:?} after {:.1} MB; full scan {:.0} ms",
                paths.len(),
                total_bytes as f64 / 1_048_576.0,
                first_accepted,
                bytes_to_first as f64 / 1_048_576.0,
                clock.elapsed().as_secs_f64() * 1000.0
            );
        }
    }

    /// Would sorting candidates by size find a usable template sooner?
    ///
    /// A template is wanted for its embedded *layout*, not its content, so the
    /// smallest tag of a group is as good as the largest and costs a fraction to
    /// read. If the accepted set is non-empty, this says how much the cheap-first
    /// order would have saved.
    #[test]
    #[ignore = "diagnostic; needs HREK"]
    fn report_whether_smallest_first_finds_a_template_sooner() {
        let Some(target_tags) = kit(crate::core::test_kits::hrek_tags()) else {
            eprintln!("skipping: set BLAM_TEST_HREK to a Halo Reach kit's tags folder");
            return;
        };
        let all = blam_tags::convert::walk_files(&target_tags);
        for extension in ["bitmap", "weapon", "particle", "model", "biped", "effect"] {
            let mut sized: Vec<(u64, PathBuf)> = all
                .iter()
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some(extension))
                .map(|p| (fs::metadata(p).map(|m| m.len()).unwrap_or(0), p.clone()))
                .collect();
            if sized.is_empty() {
                continue;
            }
            sized.sort();
            let clock = Instant::now();
            let mut read_bytes = 0u64;
            let mut opened = 0usize;
            let mut found = None;
            for (size, path) in &sized {
                opened += 1;
                read_bytes += size;
                let Ok(tag) = TagFile::read(path) else {
                    continue;
                };
                if tag.header.version != u32::MAX {
                    found = Some(path.clone());
                    break;
                }
            }
            eprintln!(
                ".{extension:<10} smallest-first: {opened} read(s), {:.1} MB, {:.0} ms -> {}",
                read_bytes as f64 / 1_048_576.0,
                clock.elapsed().as_secs_f64() * 1000.0,
                found
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "nothing accepted".to_owned())
            );
        }
    }

    #[test]
    fn a_pasted_windows_path_loses_its_quotes() {
        // Explorer's "Copy as path" is the most likely way a path reaches the
        // box, and it quotes unconditionally.
        assert_eq!(
            normalize_import_input("  \"D:\\SteamLibrary\\H3EK\\tags\"  "),
            "D:\\SteamLibrary\\H3EK\\tags"
        );
        assert_eq!(normalize_import_input("D:/H3EK/tags"), "D:/H3EK/tags");
    }

    #[test]
    fn a_destination_is_tidied_into_a_relative_tag_path() {
        assert_eq!(
            normalize_import_rel("\\objects\\characters\\\\masterchief\\"),
            r"objects\characters\masterchief"
        );
        assert_eq!(normalize_import_rel("   "), "");
        // A typed `/` is taken as `\`.
        assert_eq!(normalize_import_rel("./objects/./foo"), r"objects\foo");
    }

    /// Import offers the profiles that convert *into* the kit, which is not the
    /// same list as the ones it converts *out to* — Campaign Evolved pairs only
    /// with Reach, in both directions.
    #[test]
    fn import_sources_are_the_profiles_that_convert_into_this_kit() {
        let into_reach = import_sources_for(GameId::HaloReach);
        assert!(into_reach.contains(&GameId::Halo3));
        assert!(into_reach.contains(&GameId::CampaignEvolved));
        assert!(!into_reach.contains(&GameId::HaloReach));

        let into_evolved = import_sources_for(GameId::CampaignEvolved);
        assert_eq!(into_evolved.iter().map(|game| game.as_str()).collect::<Vec<_>>(), vec![CAMPAIGN_EVOLVED_PARENT]);

        let into_halo3 = import_sources_for(GameId::Halo3);
        assert!(into_halo3.contains(&GameId::HaloCe));
        assert!(into_halo3.contains(&GameId::Halo2));
        assert!(
            !into_halo3.contains(&GameId::CampaignEvolved),
            "Campaign Evolved converts only with Reach"
        );
    }

    /// The kit a file sits in settles which game it is, without opening it.
    ///
    /// The deepest matching root wins, because a kit configured as its own
    /// `tags` folder is a prefix of nothing else while a kit root is a prefix of
    /// every kit nested under it.
    #[test]
    fn a_path_inside_a_configured_kit_names_its_game() {
        let roots = vec![
            (GameId::Halo3, PathBuf::from("D:/Steam/H3EK")),
            (
                GameId::HaloReach,
                PathBuf::from("D:/Steam/H3EK/nested/HREK"),
            ),
        ];
        let (game, why, settled) = detect_import_game(
            Path::new("D:/Steam/H3EK/tags/objects/foo.weapon"),
            &roots,
            None,
            None,
        )
        .expect("a path inside a kit is identifiable");
        assert_eq!(game, GameId::Halo3);
        assert!(why.contains("halo3_mcc"), "{why}");
        assert!(settled, "the kit a path is in is a fact, not a guess");

        let (nested, _, _) = detect_import_game(
            Path::new("D:/Steam/H3EK/nested/HREK/tags/objects/foo.weapon"),
            &roots,
            None,
            None,
        )
        .expect("the deeper kit wins");
        assert_eq!(nested, GameId::HaloReach);
    }

    /// A game picked by hand is kept when the same path is checked again (as
    /// leaving the path box does) and the tags still do not settle it.
    #[test]
    fn a_game_chosen_by_hand_survives_checking_the_same_path_again() {
        let kit = crate::app::loose_fixture::LooseKit::new("port-hand-choice", "halo3_mcc");
        let mut app = crate::app::loose_fixture::app();
        kit.install(&mut app);
        app.open_port_tags_dialog(None);
        let source = PathBuf::from("/port-hand-choice/download");
        let input = source.display().to_string();
        let facts = |settled: bool| ImportSourceFacts {
            path: source.clone(),
            is_folder: true,
            tag_files: 1,
            skipped_files: 0,
            detected_game: None,
            game_is_settled: settled,
            game_from_kit: false,
            stamp: 0,
            included_stamp: None,
            layout: crate::core::kit_import::SourceLayout {
                tags_root: source.clone(),
                picked: source.clone(),
                data: None,
            },
        };
        let dialog = app.dialogs.get_mut::<TagImportDialog>().unwrap();
        dialog.source_input = input.clone();
        app.handle_import_source_resolved(input.clone(), Ok(facts(false)), &egui::Context::default());
        let dialog = app.dialogs.get_mut::<TagImportDialog>().unwrap();
        dialog.source_game = GameId::Halo2;
        dialog.source_game_by_hand = true;
        app.handle_import_source_resolved(input, Ok(facts(false)), &egui::Context::default());
        assert_eq!(app.dialogs.get::<TagImportDialog>().unwrap().source_game, GameId::Halo2);
    }

    /// A tag inside an open kit that is not the configured one for its game
    /// is still known by where it sits, not guessed from its content.
    #[test]
    fn a_path_inside_an_open_kit_names_its_game() {
        let kit = crate::app::loose_fixture::LooseKit::new("port-open-kit-detect", "halo3_mcc");
        let mut app = crate::app::loose_fixture::app();
        kit.install(&mut app);
        app.model.prefs.custom_editing_kit_profiles.clear();
        let roots = detection_kit_roots(&app.model);
        let detected = detect_import_game(&kit.path("objects\\props"), &roots, None, None);
        assert_eq!(detected.map(|(game, _, settled)| (game, settled)), Some((GameId::Halo3, true)));
    }

    /// Conversion progress belongs to the Port Tags window. Writing it to the
    /// shared status bar left "Converting tags: ..." there after the run.
    #[test]
    fn conversion_progress_reaches_the_window_and_leaves_the_status_bar_alone() {
        let kit = crate::app::loose_fixture::LooseKit::new("port-progress-status", "halo3_mcc");
        let mut app = crate::app::loose_fixture::app();
        kit.install(&mut app);
        app.open_port_tags_dialog(None);
        app.model.info("Saved");
        let run = Arc::new(AtomicBool::new(false));
        app.dialogs.get_mut::<TagImportDialog>().unwrap().copy.stage_stop =
            Some(crate::app::import::port_convert::StopOnDrop::new(run.clone()));
        app.handle_folder_conversion_progress(crate::app::shell::FolderConversionProgress {
            run: crate::app::import::conversion::run_id(&run),
            phase: "Converting tags".to_owned(),
            current: "objects\\a".to_owned(),
            processed: 1,
            total: 2,
            converted: 1,
            failed: 0,
        });
        assert_eq!(app.model.status, "Saved");
        let dialog = app.dialogs.get::<TagImportDialog>().unwrap();
        assert_eq!(dialog.progress.as_ref().map(|progress| progress.processed), Some(1));

        // A message from a run the window has let go of is not drawn.
        let superseded = Arc::new(AtomicBool::new(true));
        app.handle_folder_conversion_progress(crate::app::shell::FolderConversionProgress {
            run: crate::app::import::conversion::run_id(&superseded),
            phase: "Converting tags".to_owned(),
            current: "objects\\old".to_owned(),
            processed: 9,
            total: 9,
            converted: 9,
            failed: 0,
        });
        let dialog = app.dialogs.get::<TagImportDialog>().unwrap();
        assert_eq!(dialog.progress.as_ref().map(|progress| progress.processed), Some(1));
    }

    #[test]
    fn a_path_typed_while_a_check_ran_is_checked_when_the_old_answer_lands() {
        let kit = crate::app::loose_fixture::LooseKit::new("port-stale-resolve", "halo3_mcc");
        let mut app = crate::app::loose_fixture::app();
        kit.install(&mut app);
        app.open_port_tags_dialog(None);
        let dialog = app.dialogs.get_mut::<TagImportDialog>().unwrap();
        dialog.source_input = "/port-stale-resolve/newer".to_owned();
        dialog.resolving = true;
        app.handle_import_source_resolved(
            "/port-stale-resolve/older".to_owned(),
            Err("gone".to_owned()),
            &egui::Context::default(),
        );
        assert!(
            app.dialogs.get::<TagImportDialog>().unwrap().resolving,
            "the newer path is being checked"
        );
    }

    /// A path outside every kit, with nothing to sample, is honestly unknown
    /// rather than guessed at.
    #[test]
    fn a_path_outside_every_kit_is_not_guessed() {
        assert!(
            detect_import_game(
                Path::new("C:/somewhere/else/foo.weapon"),
                &[(GameId::Halo3, PathBuf::from("D:/Steam/H3EK"))],
                None,
                None,
            )
            .is_none()
        );
    }

    /// A source lands under the folder it was dropped on, keeping its own name.
    ///
    /// The file/folder asymmetry is the point: a folder's name is its whole
    /// name, while a file's extension names the *source* group and would be
    /// wrong on the imported tag.
    #[test]
    fn a_source_lands_under_the_folder_it_was_dropped_on() {
        assert_eq!(
            seeded_destination(
                r"objects\characters",
                Path::new("D:/H3EK/tags/objects/characters/masterchief"),
                true
            ),
            r"objects\characters\masterchief"
        );
        assert_eq!(
            seeded_destination(
                r"objects\weapons",
                Path::new("D:/H3EK/tags/objects/weapons/rifle.weapon"),
                false
            ),
            r"objects\weapons\rifle"
        );
        // Opened from the File menu, with no folder to land under.
        assert_eq!(
            seeded_destination("", Path::new("D:/H3EK/tags/foo.weapon"), false),
            "foo"
        );
    }

    #[test]
    fn a_tag_that_fits_its_destination_among_several_is_taken_as_the_destinations() {
        let definitions = locate_definitions_root();
        let path = crate::core::test_kits::unique_temp_path("import_target").with_extension("weapon");
        let mut tag = TagFile::new(definitions.join("halo3_mcc/weapon.json")).unwrap();
        apply_editing_kit_mcc_header(&mut tag, "halo3_mcc").unwrap();
        tag.write_atomic(&path).unwrap();
        let read = TagFile::read_from_bytes(&fs::read(&path).unwrap()).unwrap();
        let fitting: Vec<GameId> = conversion_profiles()
            .filter(|profile| {
                crate::app::import::single_tag::profile_fit(*profile, read.header.group_tag, &read)
                    .is_some_and(|fit| fit.is_identical())
            })
            .collect();
        for &target in &fitting {
            let (game, why, settled) =
                detect_import_game(&path, &[], Some(&path), Some(target)).expect("the tag fits");
            assert_eq!(game, target, "{why}");
            assert!(settled, "{why}");
        }
        let _ = fs::remove_file(&path);
    }

    /// Resolving a folder counts what is actually in it, and says so honestly
    /// when it cannot tell which game the tags are from.
    ///
    /// The count is what the Import button is enabled on, so a folder of
    /// documentation must not read as importable. Uses `TagFile::new` against
    /// the shipped definitions rather than a kit, so it runs everywhere.
    #[test]
    fn resolving_a_folder_counts_tags_and_skips_everything_else() {
        let definitions = locate_definitions_root();
        let root = crate::core::test_kits::unique_temp_path("import_resolve");
        let nested = root.join("weapons/nested");
        fs::create_dir_all(&nested).unwrap();
        let mut tag = TagFile::new(definitions.join("halo3_mcc/weapon.json")).unwrap();
        apply_editing_kit_mcc_header(&mut tag, "halo3_mcc").unwrap();
        tag.write_atomic(root.join("weapons/rifle.weapon")).unwrap();
        tag.write_atomic(nested.join("pistol.weapon")).unwrap();
        fs::write(root.join("readme.txt"), b"not a tag").unwrap();

        let facts = resolve_import_source_job(&root.display().to_string(), &[], &[], None).unwrap();
        assert!(facts.is_folder);
        assert_eq!(facts.tag_files, 2, "recurses into subfolders");
        assert_eq!(facts.skipped_files, 1, "the text file is not a tag");

        // A single file resolves to exactly one tag, and its group is named so
        // the analyze step knows how to read it.
        let one = resolve_import_source_job(
            &root.join("weapons/rifle.weapon").display().to_string(),
            &[],
            &[],
            None,
        )
        .unwrap();
        assert!(!one.is_folder);
        assert_eq!(one.tag_files, 1);
        // A guess among several profiles does not lock the Source game box.
        if one.detected_game.as_ref().is_some_and(|(_, why)| why.contains("equally well")) {
            assert!(!one.game_is_settled);
        }

        // Nothing points at a kit, so the profile is a question, not an answer.
        // The tag's layout is genuinely ambiguous across MCC profiles, which is
        // exactly why the dialog keeps the combo box.
        let (_, why) = one
            .detected_game
            .expect("a Halo 3 weapon's layout fits at least its own profile");
        assert!(why.contains("layout"), "{why}");

        // A path that names nothing is an error rather than an empty folder.
        assert!(
            resolve_import_source_job(
                &root.join("no/such/place").display().to_string(),
                &[],
                &[],
                None,
            )
            .is_err()
        );
        // A file that is not a tag is refused outright, rather than counted as
        // a zero-tag import that would silently write nothing.
        assert!(
            resolve_import_source_job(&root.join("readme.txt").display().to_string(), &[], &[], None)
                .is_err()
        );

        fs::remove_dir_all(root).unwrap();
    }

    /// A folder import lands under the destination, keeping the source's shape.
    ///
    /// End to end through the plan the Import button builds and the same worker
    /// it runs, because the split between "root" and "relative path" is exactly
    /// the kind of wiring that reports success from the wrong directory. The
    /// assertion is on files existing at named paths, not on counts.
    #[test]
    fn a_folder_import_recreates_the_source_shape_under_the_destination() {
        let definitions = locate_definitions_root();
        let root = crate::core::test_kits::unique_temp_path("folder_import");
        // A Halo 3 kit laid out the way a real one is, and a Reach kit to import
        // into.
        let source_folder = root.join("H3EK/tags/objects/characters/jackal");
        let target_tags = root.join("HREK/tags");
        fs::create_dir_all(source_folder.join("weapons")).unwrap();
        fs::create_dir_all(&target_tags).unwrap();
        let mut tag = TagFile::new(definitions.join("halo3_mcc/weapon.json")).unwrap();
        apply_editing_kit_mcc_header(&mut tag, "halo3_mcc").unwrap();
        tag.write_atomic(source_folder.join("weapons/plasma_pistol.weapon"))
            .unwrap();

        let plan = plan_folder_import(&source_folder, &target_tags, "objects/characters/jackal")
            .expect("a plain destination inside the kit");
        let (tx, _rx) = mpsc::channel();
        let report = run_folder_conversion_job(
            &FolderConversionJob {
                source: TagSource::LooseFolder {
                    root: plan.source_root,
                    game: Some(GameId::Halo3),
                    definitions_root: definitions.clone(),
                },
                names: TagNameIndex::load_from_definitions(&definitions),
                scope: FolderConversionScope::LooseSubtree {
                    source_rel_path: plan.source_rel_path,
                    destination_label: plan.destination_label,
                    destination_parent: plan.destination_parent,
                },
                source_game: GameId::Halo3,
                target_game: GameId::HaloReach,
                target_tags_root: target_tags.clone(),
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

        assert_eq!(report.failed_count(), 0, "{:?}", report.files[0].detail);
        assert_eq!(report.converted_count(), 1);
        // The subfolder survives: the source's `weapons/` is still `weapons/`.
        assert!(
            target_tags
                .join("objects/characters/jackal/weapons/plasma_pistol.weapon")
                .is_file(),
            "wrote to {} instead",
            report.destination_root.display()
        );
        assert_eq!(
            report.destination_root,
            normalize_conversion_path(&target_tags.join("objects/characters/jackal"))
        );

        fs::remove_dir_all(root).unwrap();
    }

    /// A destination that swallows or sits inside the source is refused.
    ///
    /// Both directions matter and neither is exotic: importing a kit's own
    /// `tags` folder into that same kit is the obvious mistake, and it would
    /// otherwise be a run that reads what it is writing.
    #[test]
    fn an_overlap_spelled_in_another_letter_case_is_still_refused() {
        let source = Path::new("d:/h3ek/tags/objects");
        assert!(plan_folder_import(source, Path::new("D:/H3EK/Tags"), "objects/imported").is_err());
        assert!(plan_folder_import(source, Path::new("D:/H3EK/Tags"), "Objects").is_err());
    }

    #[test]
    fn an_overlapping_import_is_refused_in_both_directions() {
        let source = Path::new("D:/H3EK/tags/objects");
        // Destination inside the source.
        assert!(plan_folder_import(source, Path::new("D:/H3EK/tags"), "objects/imported").is_err());
        // Source inside the destination.
        assert!(plan_folder_import(source, Path::new("D:/H3EK/tags"), "objects").is_err());
        // A different kit is fine.
        let plan = plan_folder_import(source, Path::new("D:/HREK/tags"), "objects/from_h3")
            .expect("another kit does not overlap");
        assert_eq!(plan.source_rel_path, PathBuf::from("objects"));
        assert_eq!(plan.destination_label, "from_h3");
        assert_eq!(
            plan.source_root,
            normalize_conversion_path(Path::new("D:/H3EK/tags"))
        );
        assert_eq!(
            plan.destination_parent,
            normalize_conversion_path(Path::new("D:/HREK/tags/objects"))
        );
        // An empty destination is refused rather than meaning "the tags root",
        // which would scatter a kit's whole tree over the destination's root.
        assert!(plan_folder_import(source, Path::new("D:/HREK/tags"), "  /  ").is_err());
    }

    /// A kit root is used as given, and a template in it is actually found.
    ///
    /// The regression this pins failed *silently*: `import_tags_root` appends
    /// `tags` to anything not already called that, so resolving a root twice
    /// produced a path that does not exist, the template search found nothing,
    /// and the conversion carried on with a generated layout. Nothing errored —
    /// the output was just quietly less native than it should have been. The
    /// assertion is therefore that a template was *found*, not that the call
    /// returned `Ok`.
    #[test]
    fn a_kit_root_is_taken_as_given_and_its_template_is_found() {
        let definitions = locate_definitions_root();
        let root = crate::core::test_kits::unique_temp_path("routed_roots");
        // Deliberately *not* named `tags`, which is what made the double resolve
        // visible; a folder called `tags` would have hidden it.
        let target_root = root.join("reach_content");
        fs::create_dir_all(&target_root).unwrap();
        let mut native = TagFile::new(definitions.join("haloreach_mcc/particle.json")).unwrap();
        apply_editing_kit_mcc_header(&mut native, "haloreach_mcc").unwrap();
        // A recorded source revision is what marks a tag as kit-authored and so
        // eligible to be a template.
        native.header.version = 8;
        native
            .write_atomic(target_root.join("stock.particle"))
            .unwrap();

        let source = TagFile::new(definitions.join("halo3_mcc/particle.json")).unwrap();
        let kit_roots = HashMap::from([("haloreach_mcc".to_owned(), target_root.clone())]);
        let mut cache = NativeTemplateCache::default();
        let draft = convert_tag_routed(
            &source,
            GameId::Halo3,
            GameId::HaloReach,
            &definitions,
            &kit_roots,
            &mut cache,
            LossPolicy::FailClosed,
        )
        .expect("Halo 3 to Reach converts directly");
        assert_eq!(
            draft.native_layout_template.as_deref(),
            Some(target_root.join("stock.particle").as_path()),
            "the template in the configured root should have been used"
        );
        assert!(
            draft.route.is_empty(),
            "a pair that converts directly must not be routed"
        );
        // Built once and kept, so the next tag in a folder run pays nothing.
        assert!(cache.templates_for("haloreach_mcc").is_some());

        fs::remove_dir_all(root).unwrap();
    }

    /// A pair the converter refuses is routed through the engines between them,
    /// and a pair it accepts goes direct.
    ///
    /// Baboon's half of the fallback. The BSP Port worker test covers the
    /// direct refusal between adjacent profiles with no possible waypoint.
    #[test]
    fn a_refused_pair_falls_back_to_a_route() {
        let definitions = locate_definitions_root();
        // A Halo 2 bitmap carried straight to Reach crashed the Reach mod tools,
        // so the catalog refuses the pair by name.
        let bitmap = TagFile::new(definitions.join("halo2_mcc/bitmap.json")).unwrap();
        let mut cache = NativeTemplateCache::default();
        let draft = convert_tag_routed(
            &bitmap,
            GameId::Halo2,
            GameId::HaloReach,
            &definitions,
            &HashMap::new(),
            &mut cache,
            LossPolicy::FailClosed,
        )
        .expect("the refusal should be routed around, not surfaced");
        assert_eq!(draft.route, vec!["halo2_mcc", "halo3_mcc", "haloreach_mcc"]);

        // A pair the direct converter accepts goes direct, with no route. (The
        // early return for a refused pair with nothing between its profiles is
        // not exercised here: that needs a tag the direct converter refuses.)
        let weapon = TagFile::new(definitions.join("halo3_mcc/weapon.json")).unwrap();
        let direct = convert_tag_routed(
            &weapon,
            GameId::Halo3,
            GameId::Halo3Odst,
            &definitions,
            &HashMap::new(),
            &mut cache,
            LossPolicy::FailClosed,
        )
        .expect("adjacent MCC profiles convert");
        assert!(direct.route.is_empty());
    }

    /// A tag that loses audited data is held back, not failed, and comes back
    /// carrying what it would give up.
    ///
    /// The three-way split is the whole point of this change. Before it, a Halo 3
    /// light that loses `percent spherical` going to Reach was indistinguishable
    /// from a tag that could not be converted at all — both were an error string
    /// — so there was nothing to offer the user a choice about.
    ///
    /// Self-skips without the kits: a schema-built light has no authored values
    /// to lose, so only a real one reaches this path.
    #[test]
    fn a_lossy_tag_is_held_back_with_its_losses_rather_than_failed() {
        let h3 = crate::core::test_kits::h3ek_tags();
        let reach = crate::core::test_kits::hrek_tags();
        if !h3.is_dir() || !reach.is_dir() {
            eprintln!("skipping: set BLAM_TEST_H3EK and BLAM_TEST_HREK to the kits' tags folders");
            return;
        }
        let definitions = locate_definitions_root();
        let kit_roots = HashMap::from([("haloreach_mcc".to_owned(), reach)]);
        let mut cache = NativeTemplateCache::default();
        let group_tag = u32::from_be_bytes(*b"ligh");

        // Measured: 69 of H3EK's first 400 lights are refused, the first at
        // index 95. Scanning fewer finds none and skips, proving nothing.
        let mut lights: Vec<PathBuf> = blam_tags::convert::walk_files(&h3)
            .into_iter()
            .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("light"))
            .filter(|path| {
                !path
                    .components()
                    .any(|c| c.as_os_str().eq_ignore_ascii_case("baboon_converted"))
            })
            .collect();
        lights.sort();

        let mut held = 0usize;
        let mut clean = 0usize;
        let mut example: Option<Vec<String>> = None;
        for path in lights.into_iter().take(200) {
            let Ok(tag) = crate::core::source::read_tag_at_path(
                &path,
                Some(GameId::Halo3),
                Some(&definitions),
                group_tag,
            ) else {
                continue;
            };
            match convert_tag_outcome(
                &tag,
                GameId::Halo3,
                GameId::HaloReach,
                &definitions,
                &kit_roots,
                &mut cache,
            ) {
                ConversionOutcome::Clean(_) => clean += 1,
                ConversionOutcome::Lossy { draft } => {
                    held += 1;
                    // Held back means the tag is *there* — converted, writable,
                    // waiting on an answer — and that the answer can be an
                    // informed one.
                    assert!(
                        !draft.report.fail_closed_losses.is_empty(),
                        "{}: held back without saying what it loses",
                        path.display()
                    );
                    assert!(draft.tag.write_to_bytes().is_ok(), "{}", path.display());
                    if example.is_none() {
                        example = Some(draft.report.fail_closed_losses.clone());
                    }
                }
                ConversionOutcome::Failed(error) => {
                    panic!(
                        "{}: lights should not fail outright: {error}",
                        path.display()
                    )
                }
            }
        }
        assert!(clean > 0, "no H3EK light converted cleanly");
        assert!(
            held > 0,
            "no H3EK light was held back; this test proves nothing on this kit"
        );
        eprintln!("{clean} clean, {held} held back; first gives up {example:?}");
    }

    /// A clean conversion is never routed through the held-back path.
    #[test]
    fn a_clean_conversion_is_not_held_back() {
        let definitions = locate_definitions_root();
        let source = TagFile::new(definitions.join("halo3_mcc/weapon.json")).unwrap();
        let mut cache = NativeTemplateCache::default();
        let outcome = convert_tag_outcome(
            &source,
            GameId::Halo3,
            GameId::HaloReach,
            &definitions,
            &HashMap::new(),
            &mut cache,
        );
        assert!(matches!(outcome, ConversionOutcome::Clean(_)));
    }

    /// A configured kit whose game is not a conversion profile must not be
    /// reported as the source of a loose tag that merely lives beneath it.
    /// (Campaign Evolved is a conversion profile, so a loose tag under a
    /// configured Campaign Evolved folder is reported as Campaign Evolved's;
    /// this uses a game id no profile has.)
    #[test]
    fn a_kit_root_that_is_not_a_conversion_profile_is_ignored() {
        let roots = vec![(GameId::Halo5, PathBuf::from("D:/Kits/X"))];
        assert!(
            detect_import_game(Path::new("D:/Kits/X/tags/foo.weapon"), &roots, None, None).is_none()
        );
    }
}
