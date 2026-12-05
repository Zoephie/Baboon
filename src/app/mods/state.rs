//! The Export Mod dialog's state: its rows, their changes and diffs, and where
//! mods go.

use super::*;

/// One tag the export is about to write, as reviewed before writing.
pub(in crate::app) struct ModExportRow {
    pub(in crate::app) identity: String,
    pub(in crate::app) display_path: String,
    pub(in crate::app) group_tag: u32,
    pub(in crate::app) kind: ModExportChange,
    pub(in crate::app) include: bool,
    pub(in crate::app) bytes: usize,
    /// Why this tag cannot be exported, when it cannot.
    pub(in crate::app) reason: Option<String>,
    /// The mounted mod currently serving this tag, if one is. The comparison
    /// below the row is against the game's own pack either way, so without this
    /// there is nothing to explain why the editor is showing the mod's values.
    pub(in crate::app) overridden_by: Option<String>,
}

impl ModExportRow {
    /// Give the row its kind, and with it the default tick and the reason
    /// shown beside it: ticked exactly when the kind can be exported.
    pub(in crate::app) fn set_kind(&mut self, kind: ModExportChange) {
        self.kind = kind;
        self.include = kind.can_export();
        self.reason = kind.reason().map(str::to_owned);
    }
}

impl ModExportDialog {
    /// The container this export would write, which may be one this workspace has
    /// mounted — that is what makes a re-export of an installed mod impossible
    /// while it is open.
    #[cfg(test)]
    pub(in crate::app) fn output_utoc(&self) -> PathBuf {
        self.destination().join(format!("{}.utoc", self.stem()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum ModExportChange {
    /// A tag this workspace created, with no counterpart in the game.
    New,
    /// An edit to a tag the game ships.
    Modified,
    /// In the workspace's stash, but byte-identical to what the game ships.
    ///
    /// Reaching this state does not require the user to have undone anything
    /// deliberately: a value nudged and put back, or an edit that re-encodes to
    /// the same bytes, leaves the document flagged as modified with nothing to
    /// show for it. Listing that as an unexported change is how a review ends up
    /// asserting the user made a change they did not.
    Unchanged,
    /// In the workspace's project, but no longer resolvable in this source.
    Unresolved,
    /// An edit to a tag the game ships, still being compared byte for byte
    /// with the game's copy on a worker: it becomes [`Self::Modified`] or
    /// [`Self::Unchanged`] when the answer lands. Not offered for export
    /// until then.
    Checking,
}

impl ModExportChange {
    /// Whether a row of this kind can go into the mod. An unresolvable tag has
    /// nothing to write, and an unchanged one would override the game's copy
    /// with the same bytes, so neither can be ticked.
    pub(in crate::app) fn can_export(self) -> bool {
        !matches!(self, Self::Unresolved | Self::Unchanged | Self::Checking)
    }

    /// What the review says beside a row of this kind, if anything.
    pub(in crate::app) fn reason(self) -> Option<&'static str> {
        match self {
            Self::Unresolved => Some("not in this source"),
            Self::Unchanged => Some("identical to the game's copy"),
            Self::Checking => Some("checking…"),
            Self::New | Self::Modified => None,
        }
    }
}

/// A modified tag's field-level differences, computed when its row is first
/// expanded and kept for as long as the review is open.
pub(in crate::app) struct ModRowDiff {
    pub(in crate::app) rows: Vec<TagFieldDiff>,
    /// The two tags the rows were computed from, kept so each change can be
    /// rendered through the real field editor rather than described.
    pub(in crate::app) base: Option<blam_tags::TagFile>,
    pub(in crate::app) edited: Option<blam_tags::TagFile>,
    pub(in crate::app) truncated: bool,
    pub(in crate::app) error: Option<String>,
    /// The rows arranged for display, built on first draw.
    pub(in crate::app) view: std::sync::OnceLock<crate::app::mods::mod_export_window::DiffNode>,
}

/// Review of what Export Mod is about to write, shown before anything is
/// written and before a destination is chosen.
///
/// Holds the captured snapshot rather than re-deriving one on confirm, so what
/// was reviewed and what is written cannot disagree.
pub(in crate::app) struct ModExportDialog {
    pub(in crate::app) kit: KitId,
    /// Opened to look rather than to export: the same review without a
    /// destination or an Export button.
    pub(in crate::app) review_only: bool,
    pub(in crate::app) snapshot: CampaignProjectSnapshot,
    pub(in crate::app) rows: Vec<ModExportRow>,
    pub(in crate::app) name: String,
    pub(in crate::app) folder: PathBuf,
    /// True once the user has accepted overwriting the files already there.
    pub(in crate::app) overwrite_acknowledged: bool,
    /// Rows the user has opened. Diffs are computed on first expansion rather
    /// than up front: each one costs a container read and two parses, which
    /// would make opening the review scale with how much is stashed.
    pub(in crate::app) expanded: HashSet<String>,
    pub(in crate::app) diffs: HashMap<String, ModRowDiff>,
    /// Rows whose diff a worker is computing, so an expanded row is sent once
    /// and not again on every frame until its result lands.
    pub(in crate::app) diffing: HashSet<String>,
    /// Whether each overlay matched the game's copy byte for byte, with the
    /// digest of the bytes that answer is for: a refresh keeps the answers
    /// for bytes it still holds rather than checking them again.
    pub(in crate::app) shipped: HashMap<String, ([u8; 32], bool)>,
    /// Rows a worker is comparing with the game's copy, so each is sent once
    /// and not again until its answer lands.
    pub(in crate::app) checking: HashSet<String>,
    /// Height of everything drawn below the list, measured on the previous
    /// frame.
    ///
    /// The list is sized as "the window, less this", so the figure has to be the
    /// real one: a hardcoded guess that came out too small grew the window by
    /// the difference every frame, because a resizable egui window expands to
    /// fit its contents and never shrinks back. The naming lines and the
    /// overwrite warning appear conditionally, so there is no one number to
    /// guess -- measuring settles in a frame and cannot run away.
    pub(in crate::app) controls_height: f32,
    /// The files already at the export's output container, with the path
    /// they were looked up for. The review draws every frame, and the name and
    /// folder change far less often than that, so the disk is asked again only
    /// when the path changes.
    pub(in crate::app) existing_cache: Option<(PathBuf, Vec<String>)>,
    /// Why the last Export did not write the mod. The review stays open
    /// through a failed export, so the selection and the diffs already worked
    /// out are still there to retry with.
    pub(in crate::app) export_error: Option<String>,
    /// An Export from this review is building its container on a worker.
    /// Export is disabled until it answers: the review then closes, or shows
    /// why the mod was not written.
    pub(in crate::app) writing: bool,
}

/// Fold a mod name into a file-safe stem, keeping its capitalisation.
///
/// The name becomes three file names in a folder the user never types, so
/// spaces and punctuation are separators to normalise rather than characters
/// to carry through. Anything that is not a letter, digit, hyphen or
/// underscore becomes a hyphen, runs collapse, and the ends are trimmed --
/// kebab case, with the user's own casing left alone.
///
/// Underscores survive deliberately: `_P` marks a mod's priority, and folding
/// it to `-P` would leave a second one appended.
pub(in crate::app) fn sanitize_mod_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_owned()
}

impl ModExportDialog {
    /// The file stem the mod will be written under.
    ///
    /// `_P` is what gives an override container priority over the game's own,
    /// so it is part of the name rather than something the user can leave off.
    /// The game folds case before comparing, so a name already ending `_p` is
    /// left as it is.
    ///
    /// A name that sanitizes to nothing still gets a stem: the field is shown
    /// live beside the file names it produces, and a half-typed name that
    /// previewed as a bare `_P.utoc` read like a bug. Export stays disabled
    /// until [`Self::name_is_usable`].
    /// Whether the name leaves anything once folded into a file name. A name
    /// of only punctuation or non-ASCII letters (`!!!`, `武器`) folds to nothing,
    /// and exporting it would write the placeholder `mod_P`.
    pub(in crate::app) fn name_is_usable(&self) -> bool {
        !sanitize_mod_name(&self.name).is_empty()
    }

    pub(in crate::app) fn stem(&self) -> String {
        let name = sanitize_mod_name(&self.name);
        let name = if name.is_empty() {
            "mod".to_owned()
        } else {
            name
        };
        if name.len() >= 2 && name[name.len() - 2..].eq_ignore_ascii_case("_p") {
            name
        } else {
            format!("{name}_P")
        }
    }

    pub(in crate::app) fn included(&self) -> impl Iterator<Item = &ModExportRow> {
        self.rows.iter().filter(|row| row.include)
    }

    /// Files that already exist where this would be written. A mod is three
    /// files plus its project sidecar, and only the container was ever guarded.
    ///
    /// Looked up once per output path, not once per frame: see
    /// [`ModExportDialog::existing_cache`].
    pub(in crate::app) fn existing_files(&mut self, stem: &str) -> &[String] {
        let destination = self.destination();
        let output = destination.join(format!("{stem}.utoc"));
        let stale = self
            .existing_cache
            .as_ref()
            .is_none_or(|(cached, _)| *cached != output);
        if stale {
            let existing = MOD_FILE_EXTENSIONS
                .into_iter()
                .map(|extension| format!("{stem}.{extension}"))
                .filter(|name| destination.join(name).exists())
                .collect();
            self.existing_cache = Some((output, existing));
        }
        self.existing_cache
            .as_ref()
            .map(|(_, existing)| existing.as_slice())
            .unwrap_or_default()
    }

    /// The directory the mod's files land in: the folder that was chosen, and
    /// nothing appended to it.
    ///
    /// The mod name names the *files*, never a directory. Deriving a folder
    /// from it too meant picking `Paks/~mods` and typing `mymod` wrote to
    /// `Paks/~mods/mymod/`, which is a level of nesting nobody asked for and
    /// which the engine's loader does not require — `~mods` is scanned
    /// recursively, so a triplet sitting directly in it is found either way.
    /// The default folder is already `Paks/~mods` (see `open_mod_review`), so
    /// the obvious export lands in the obvious place with no guessing here.
    pub(in crate::app) fn destination(&self) -> PathBuf {
        self.folder.clone()
    }
}

/// The directory mods are grouped under, and the export's default destination
/// inside the game's own `Paks`.
pub(in crate::app) const MODS_DIR: &str = "~mods";

/// Everything one exported mod is made of, in the order the dialog lists them.
/// The three the engine loads, plus the project sidecar that travels with them.
pub(in crate::app) const MOD_FILE_EXTENSIONS: [&str; 4] = ["utoc", "ucas", "pak", "baboon"];

/// What Export Mod just wrote, so the app can say what to do with it.
///
/// A mod is three files, and only the `.pak` looks like one. The status line
/// used to carry the instruction and no longer did; it also clears itself after
/// a few seconds, which is not long enough to act on.
pub(in crate::app) struct ExportedMod {
    pub(in crate::app) stem: String,
    pub(in crate::app) directory: PathBuf,
    pub(in crate::app) count: usize,
    pub(in crate::app) skipped: usize,
}

/// The question a project open asks when this workspace's recovery file holds
/// stashed edits the project lacks. The project itself waits in
/// `KitProject::held_open`; this only shows what is at stake and sends the
/// answer.
pub(in crate::app) struct OpenProjectConfirm {
    pub(in crate::app) kit: KitId,
    /// The project file being opened, for the question.
    pub(in crate::app) project: String,
    /// The stashed tags the project lacks, as `(logical path, differs)`.
    pub(in crate::app) lacking: Vec<(String, bool)>,
}

/// Pending "throw away everything this workspace has not written into the
/// game" confirmation, listing what it is about to drop.
pub(in crate::app) struct ClearStashConfirm {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) stashed: Vec<String>,
    pub(in crate::app) unsaved: usize,
}

/// Pending "Save will overwrite the game's paks in place" confirmation.
///
/// Carries its workspace for the same reason [`PendingImport`] does: the
/// confirm is modeless, and an in-place container overwrite is the last thing
/// that should land on whichever game happens to be focused when it is
/// answered.
pub(in crate::app) struct OverwriteConfirm {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) key: String,
    /// "Don't ask again", as ticked so far. Kept here because the box is
    /// ticked on one frame and Overwrite is clicked on a later one.
    pub(in crate::app) dont_ask: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog(name: &str, folder: &str) -> ModExportDialog {
        ModExportDialog {
            kit: KitId(1),
            review_only: false,
            snapshot: CampaignProjectSnapshot {
                game: "haloce_evolved".to_owned(),
                source_path: PathBuf::new(),
                selected_identity: None,
                tabs: Vec::new(),
                overlays: HashMap::new(),
                history: Default::default(),
                folders: Default::default(),
            },
            rows: Vec::new(),
            name: name.to_owned(),
            folder: PathBuf::from(folder),
            overwrite_acknowledged: false,
            expanded: HashSet::new(),
            diffs: HashMap::new(),
            diffing: HashSet::new(),
            shipped: HashMap::new(),
            checking: HashSet::new(),
            controls_height: 0.0,
            existing_cache: None,
            export_error: None,
            writing: false,
        }
    }

    #[test]
    fn a_name_that_folds_to_nothing_is_not_usable() {
        assert!(!dialog("武器", "/out").name_is_usable());
        assert!(!dialog("!!!", "/out").name_is_usable());
        assert!(!dialog("   ", "/out").name_is_usable());
        assert!(dialog("My Mod", "/out").name_is_usable());
    }

    #[test]
    fn only_new_and_modified_rows_can_be_ticked() {
        assert!(ModExportChange::New.can_export());
        assert!(ModExportChange::Modified.can_export());
        assert!(!ModExportChange::Unchanged.can_export());
        assert!(!ModExportChange::Unresolved.can_export());
    }

    /// The disk is asked once per output path; a new name asks it again.
    #[test]
    fn existing_files_are_looked_up_again_only_when_the_path_changes() {
        let folder = crate::core::test_kits::unique_temp_dir("mod-export-existing");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("first_P.utoc"), b"").unwrap();
        let mut dialog = dialog("first", folder.to_str().unwrap());
        let stem = dialog.stem();
        assert_eq!(dialog.existing_files(&stem), ["first_P.utoc".to_owned()]);
        // Written after the lookup: the same path is not asked again.
        std::fs::write(folder.join("first_P.pak"), b"").unwrap();
        assert_eq!(dialog.existing_files(&stem).len(), 1);
        dialog.name = "second".to_owned();
        let stem = dialog.stem();
        assert!(dialog.existing_files(&stem).is_empty());
        dialog.name = "first".to_owned();
        let stem = dialog.stem();
        assert_eq!(dialog.existing_files(&stem).len(), 2);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_mod_name_names_the_files_and_not_a_folder() {
        let dialog = dialog("Cool Mod", "D:/Game/Paks/~mods");
        // `_P` belongs to the files, because it is what gives the container
        // priority rather than part of the name the user typed.
        assert_eq!(dialog.destination(), PathBuf::from("D:/Game/Paks/~mods"));
        assert_eq!(dialog.stem(), "Cool-Mod_P");
        assert_eq!(
            dialog.output_utoc(),
            PathBuf::from("D:/Game/Paks/~mods/Cool-Mod_P.utoc")
        );
    }

    #[test]
    fn a_chosen_folder_is_the_folder_written_to() {
        // Every shape of picked folder, including one that is not `~mods` at
        // all: what was picked is where the files go. Anything else made
        // "Browse..." mean "browse to the parent of where I want this".
        for folder in [
            "D:/Game/Paks",
            "D:/Game/Paks/~mods",
            "D:/Game/Paks/~MODS",
            "D:/Somewhere/Else",
        ] {
            let dialog = dialog("coolmod", folder);
            assert_eq!(dialog.destination(), PathBuf::from(folder));
            assert_eq!(
                dialog.output_utoc(),
                PathBuf::from(folder).join("coolmod_P.utoc")
            );
        }
    }

    #[test]
    fn a_name_that_sanitizes_to_nothing_still_names_a_file() {
        // The export button is disabled for an empty name, but the file names
        // are shown while it is being typed and a bare `_P.utoc` reads like a
        // bug rather than like an unfinished name.
        assert_eq!(dialog("///", "D:/Game/Paks").stem(), "mod_P");
    }
}
