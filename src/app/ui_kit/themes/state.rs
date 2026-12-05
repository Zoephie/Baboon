//! The theme in use: which one the preferences chose, what resolving it
//! reported, and the once-a-second check that reloads it when one of its
//! files changes. Lives on the UI thread.

use super::file::Report;
use super::library::{Fingerprint, ThemeEntry, ThemeLibrary};
use super::{BuiltIn, ThemeColors, install};
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How often the active theme's files are checked for an edit.
pub(in crate::app) const RELOAD_CHECK: Duration = Duration::from_secs(1);

/// The folder user themes live in, under Baboon's data directory, so the
/// installed and portable modes each have their own.
pub(in crate::app) fn themes_folder() -> PathBuf {
    crate::core::storage::data_path("themes")
}

/// The theme applied, and what it was read from.
#[derive(Clone, Debug)]
struct Applied {
    id: String,
    /// The built-in shown when the theme cannot be.
    slot: BuiltIn,
    reports: Vec<Report>,
    /// Each file it was read from, with its fingerprint when read.
    files: Vec<(PathBuf, Option<Fingerprint>)>,
    /// Why the theme is not what is drawn: it could not be applied, or its
    /// last reload failed and the colours before it are kept.
    failed: Option<Report>,
    /// What applying it installed, for a preview to give back.
    colors: ThemeColors,
}

/// The theme chosen and what came of it.
#[derive(Default)]
pub(in crate::app) struct ThemeState {
    folder: Option<PathBuf>,
    library: Option<(ThemeLibrary, Instant)>,
    /// The library's menu entries, built once per library: resolving every
    /// theme each frame that Settings or the Theme Editor was open cost a
    /// chain walk and a report per file per frame. Shared, so a menu drawn
    /// each frame takes a reference to them rather than a copy of every entry.
    entries: Option<std::sync::Arc<[ThemeEntry]>>,
    /// The themes folder's files and their fingerprints, as the menu's
    /// periodic check last saw them.
    folder_seen: Option<Vec<(PathBuf, Option<Fingerprint>)>>,
    applied: Option<Applied>,
    last_check: Option<Instant>,
    status: Option<String>,
    /// The theme a menu is previewing, drawn in place of the applied one.
    previewing: Option<String>,
}

impl ThemeState {
    /// A state reading user themes from `folder`, or none.
    pub(in crate::app) fn new(folder: Option<PathBuf>) -> Self {
        Self {
            folder,
            ..Self::default()
        }
    }

    fn scan(&self) -> ThemeLibrary {
        #[cfg(test)]
        SCANS.with(|scans| scans.set(scans.get() + 1));
        self.folder
            .as_deref()
            .map(ThemeLibrary::scan)
            .unwrap_or_default()
    }

    /// The library, read now if never read.
    fn library(&mut self) -> &ThemeLibrary {
        if self.library.is_none() {
            self.library = Some((self.scan(), Instant::now()));
            self.entries = None;
        }
        &self.library.as_ref().unwrap().0
    }

    /// Applies the theme `id`, chosen for an appearance whose built-in is
    /// `slot`. Applying the theme already applied only runs the reload check,
    /// at most once a [`RELOAD_CHECK`]; a theme that cannot be applied shows
    /// `slot` and says so in the status line.
    pub(in crate::app) fn apply(&mut self, id: &str, slot: BuiltIn, now: Instant) {
        let same = self
            .applied
            .as_ref()
            .is_some_and(|applied| applied.id == id && applied.slot == slot);
        if same {
            if self
                .last_check
                .is_none_or(|at| now.duration_since(at) >= RELOAD_CHECK)
            {
                self.last_check = Some(now);
                if self.files_changed() {
                    let library = self.scan();
                    self.reload_with(library, now);
                }
            }
            return;
        }
        self.last_check = Some(now);
        let resolved = if BuiltIn::from_id(id).is_some() {
            ThemeLibrary::default().resolve(id)
        } else {
            self.library().resolve(id)
        };
        match resolved {
            Ok(resolved) => {
                install(&resolved.colors);
                let files = self.watch_list(id, resolved.files);
                self.applied = Some(Applied {
                    id: id.to_owned(),
                    slot,
                    reports: resolved.reports,
                    files,
                    failed: None,
                    colors: resolved.colors,
                });
            }
            Err(report) => {
                install(&slot.colors());
                self.status = Some(format!(
                    "The theme {id} could not be applied ({report}); showing {}",
                    slot.name()
                ));
                // The whole chain: the failure is usually in a parent, and
                // fixing that file has to be noticed.
                let chain = self.library().chain_files(id);
                let files = self.watch_list(id, chain);
                self.applied = Some(Applied {
                    id: id.to_owned(),
                    slot,
                    reports: Vec::new(),
                    files,
                    failed: Some(report),
                    colors: slot.colors(),
                });
            }
        }
    }

    /// `files` with their fingerprints, and, when `id`'s chain names a theme
    /// the folder lacks, what would show that theme arriving: the file it
    /// would most likely be, recorded as missing, and the folder itself,
    /// whose modified time moves when any file is added or renamed. A theme
    /// or parent missing when resolved was otherwise never watched, and
    /// adding it later did nothing.
    fn watch_list(&mut self, id: &str, mut files: Vec<PathBuf>) -> Vec<(PathBuf, Option<Fingerprint>)> {
        if BuiltIn::from_id(id).is_none() {
            for path in self.missing_link_watch(id) {
                if !files.contains(&path) {
                    files.push(path);
                }
            }
        }
        fingerprinted(files)
    }

    /// The paths [`Self::watch_list`] adds for `id`'s missing link, if any.
    fn missing_link_watch(&mut self, id: &str) -> Vec<PathBuf> {
        let Some(missing) = self.library().missing_link(id) else {
            return Vec::new();
        };
        let Some(folder) = self.folder.clone() else {
            return Vec::new();
        };
        vec![folder.join(format!("{missing}.json")), folder]
    }

    fn files_changed(&self) -> bool {
        self.applied.as_ref().is_some_and(|applied| {
            applied
                .files
                .iter()
                .any(|(path, fingerprint)| Fingerprint::of(path) != *fingerprint)
        })
    }

    /// Reads the themes folder again and the applied theme from it, as the
    /// Reload button does.
    pub(in crate::app) fn reload(&mut self, now: Instant) {
        let library = self.scan();
        self.reload_with(library, now);
    }

    /// Takes `library` as the themes folder's and applies the applied theme
    /// from it. A theme that no longer resolves keeps the colours drawn, and
    /// reports why.
    pub(in crate::app) fn reload_with(&mut self, library: ThemeLibrary, now: Instant) {
        self.library = Some((library, now));
        self.entries = None;
        let Some(applied) = self.applied.clone() else {
            return;
        };
        if BuiltIn::from_id(&applied.id).is_some() {
            return;
        }
        match self.library().resolve(&applied.id) {
            Ok(resolved) => {
                install(&resolved.colors);
                let files = self.watch_list(&applied.id, resolved.files);
                self.applied = Some(Applied {
                    reports: resolved.reports,
                    files,
                    failed: None,
                    colors: resolved.colors,
                    ..applied
                });
            }
            Err(report) => {
                self.status = Some(format!(
                    "The theme {} could not be reloaded ({report}); its last colours are kept",
                    applied.id
                ));
                // The chain's files with fingerprints taken now. A theme whose
                // own file is gone has no chain; its old files are kept with
                // their state now (missing), so the next check sees no change
                // and the folder is not re-read every second.
                let chain = self.library().chain_files(&applied.id);
                let files = if chain.is_empty() {
                    let mut files: Vec<PathBuf> = applied.files.iter().map(|(path, _)| path.clone()).collect();
                    for path in self.missing_link_watch(&applied.id) {
                        if !files.contains(&path) {
                            files.push(path);
                        }
                    }
                    fingerprinted(files)
                } else {
                    self.watch_list(&applied.id, chain)
                };
                self.applied = Some(Applied {
                    failed: Some(report),
                    files,
                    ..applied
                });
            }
        }
    }

    /// Every theme a menu offers. The folder is read again when the list is
    /// older than a [`RELOAD_CHECK`], so a file added while Settings is open
    /// appears.
    ///
    /// The check itself only lists the folder and stats its files; they are
    /// read and parsed again only when one was added, removed or changed. It
    /// used to re-read every theme file each second, on the UI thread, for as
    /// long as a menu was open.
    pub(in crate::app) fn entries(&mut self, now: Instant) -> std::sync::Arc<[ThemeEntry]> {
        if self
            .library
            .as_ref()
            .is_none_or(|(_, at)| now.duration_since(*at) >= RELOAD_CHECK)
        {
            let listing = self.folder_listing();
            if self.library.is_none() || self.folder_seen.as_ref() != Some(&listing) {
                self.library = Some((self.scan(), now));
                self.entries = None;
            } else if let Some((_, at)) = self.library.as_mut() {
                *at = now;
            }
            self.folder_seen = Some(listing);
        }
        match &self.entries {
            Some(entries) => entries.clone(),
            None => {
                let entries: std::sync::Arc<[ThemeEntry]> = self.library().entries().into();
                self.entries = Some(entries.clone());
                entries
            }
        }
    }

    /// Draws the theme `id` while a menu's pointer rests on it, or, given
    /// `None`, gives back the applied theme's colours if a preview had
    /// replaced them. A theme that cannot be resolved is not previewed.
    pub(in crate::app) fn preview(&mut self, id: Option<&str>) {
        match id {
            Some(id) if self.previewing.as_deref() != Some(id) => {
                let resolved = if BuiltIn::from_id(id).is_some() {
                    ThemeLibrary::default().resolve(id)
                } else {
                    self.library().resolve(id)
                };
                if let Ok(resolved) = resolved {
                    install(&resolved.colors);
                }
                self.previewing = Some(id.to_owned());
            }
            Some(_) => {}
            None => {
                if self.previewing.take().is_some()
                    && let Some(applied) = &self.applied
                {
                    install(&applied.colors);
                }
            }
        }
    }

    /// What the active theme reported, and the folder's own problems.
    pub(in crate::app) fn problems(&mut self) -> Vec<Report> {
        let mut problems = Vec::new();
        if let Some(applied) = &self.applied {
            problems.extend(applied.failed.iter().cloned());
            problems.extend(applied.reports.iter().cloned());
        }
        problems.extend(self.library().reports.iter().cloned());
        problems
    }

    /// The id of the theme the preferences chose last.
    pub(in crate::app) fn applied_id(&self) -> Option<&str> {
        self.applied.as_ref().map(|applied| applied.id.as_str())
    }

    /// The library as last read.
    pub(in crate::app) fn current_library(&mut self) -> &ThemeLibrary {
        self.library()
    }

    /// A status line to show once, if any.
    pub(in crate::app) fn take_status(&mut self) -> Option<String> {
        self.status.take()
    }
}

impl ThemeState {
    /// The themes folder's files, sorted, with their fingerprints: what a
    /// change to the folder changes, for the cost of a listing and a stat
    /// apiece.
    fn folder_listing(&self) -> Vec<(PathBuf, Option<Fingerprint>)> {
        let Some(entries) = self.folder.as_deref().and_then(|folder| std::fs::read_dir(folder).ok())
        else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|entry| entry.path()).collect();
        paths.sort();
        fingerprinted(paths)
    }
}

#[cfg(test)]
std::thread_local! {
    /// How many times this thread read a themes folder in full.
    static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn fingerprinted(files: Vec<PathBuf>) -> Vec<(PathBuf, Option<Fingerprint>)> {
    files
        .into_iter()
        .map(|path| {
            let fingerprint = Fingerprint::of(&path);
            (path, fingerprint)
        })
        .collect()
}

std::thread_local! {
    static STATE: RefCell<Option<ThemeState>> = const { RefCell::new(None) };
}

/// Runs `f` on the UI thread's theme state, reading user themes from
/// [`themes_folder`].
pub(in crate::app) fn with_state<R>(f: impl FnOnce(&mut ThemeState) -> R) -> R {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let state = state.get_or_insert_with(|| ThemeState::new(Some(themes_folder())));
        f(state)
    })
}

/// Points the UI thread's theme state at `folder`: once setup has chosen
/// where Baboon keeps its state (the folder was fixed at startup, before the
/// choice), and for a test that applies themes from it. The next frame
/// applies the chosen theme again from there.
pub(in crate::app) fn use_folder(folder: PathBuf) {
    STATE.with(|state| *state.borrow_mut() = Some(ThemeState::new(Some(folder))));
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::installed;

    /// A theme whose own file was deleted used to keep the deleted file's old
    /// fingerprint, so every reload check saw a change, re-read the folder
    /// and raised the status again, once a second for good.
    #[test]
    fn a_deleted_theme_file_is_not_reloaded_every_check() {
        let _lock = super::super::install_lock();
        let before = installed();
        let folder = crate::core::test_kits::unique_temp_dir("baboon-theme-deleted");
        let path = folder.join("child.json");
        std::fs::write(
            &path,
            r##"{ "name": "Child", "extends": "baboon-dark", "colors": { "accent": "#FF8800" } }"##,
        )
        .unwrap();
        let mut state = ThemeState::new(Some(folder.clone()));
        let now = Instant::now();
        state.apply("child", BuiltIn::Dark, now);
        assert!(state.applied.as_ref().is_some_and(|applied| applied.failed.is_none()));

        std::fs::remove_file(&path).unwrap();
        assert!(state.files_changed());
        state.reload(now);
        assert!(state.take_status().is_some_and(|status| status.contains("could not be reloaded")));
        let changed_again = state.files_changed();
        let _ = std::fs::remove_dir_all(&folder);
        install(&before);
        assert!(!changed_again, "the missing file is recorded as missing");
    }

    /// The menu's once-a-second check re-reads the themes only when the
    /// folder changed; an unchanged folder costs a listing and stats.
    #[test]
    fn an_unchanged_themes_folder_is_not_read_again_each_check() {
        let folder = crate::core::test_kits::unique_temp_dir("baboon-theme-entries");
        let path = folder.join("child.json");
        std::fs::write(
            &path,
            r##"{ "name": "Child", "extends": "baboon-dark", "colors": {} }"##,
        )
        .unwrap();
        let mut state = ThemeState::new(Some(folder.clone()));
        let start = Instant::now();
        let scans = || SCANS.with(std::cell::Cell::get);
        let before = scans();
        let first = state.entries(start);
        assert_eq!(scans(), before + 1);
        let again = state.entries(start + RELOAD_CHECK * 2);
        assert_eq!(scans(), before + 1, "nothing changed: not read again");
        assert_eq!(first.len(), again.len());
        assert!(std::sync::Arc::ptr_eq(&first, &again), "the entries are shared, not copied per call");

        std::fs::write(folder.join("second.json"), r##"{ "name": "Second", "extends": "baboon-dark", "colors": {} }"##).unwrap();
        let after = state.entries(start + RELOAD_CHECK * 4);
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(scans(), before + 2, "a new file is read");
        assert_eq!(after.len(), first.len() + 1);
    }

    /// A theme whose parent, or whose own file, is missing when applied is
    /// reloaded once the file appears.
    #[test]
    fn a_theme_file_added_after_it_was_missing_is_noticed() {
        let _lock = super::super::install_lock();
        let before = installed();
        let folder = crate::core::test_kits::unique_temp_dir("baboon-theme-missing");
        std::fs::write(
            folder.join("child.json"),
            r##"{ "name": "Child", "extends": "parent", "colors": {} }"##,
        )
        .unwrap();
        let mut state = ThemeState::new(Some(folder.clone()));
        let now = Instant::now();
        state.apply("child", BuiltIn::Dark, now);
        let parent_missing = !state.files_changed();
        std::fs::write(
            folder.join("parent.json"),
            r##"{ "name": "Parent", "extends": "baboon-dark", "colors": { "accent": "#FF8800" } }"##,
        )
        .unwrap();
        let parent_noticed = state.files_changed();

        state.apply("absent", BuiltIn::Dark, now);
        let _ = state.take_status();
        let absent_missing = !state.files_changed();
        std::fs::write(
            folder.join("absent.json"),
            r##"{ "name": "Absent", "extends": "baboon-dark", "colors": {} }"##,
        )
        .unwrap();
        let absent_noticed = state.files_changed();
        let _ = std::fs::remove_dir_all(&folder);
        install(&before);
        assert!(parent_missing, "nothing changed before the parent was added");
        assert!(parent_noticed, "adding the missing parent is a change");
        assert!(absent_missing, "nothing changed before the theme was added");
        assert!(absent_noticed, "adding the missing theme is a change");
    }

    /// A theme that fails in its parent watches the parent, so fixing the
    /// parent is noticed; only the child's own file used to be watched.
    #[test]
    fn a_theme_that_fails_in_its_parent_watches_the_parent() {
        let child = r##"{ "name": "Child", "extends": "parent", "colors": {} }"##;
        let library = ThemeLibrary::from_texts(&[("child", child), ("parent", "{ not json")]);
        assert!(library.resolve("child").is_err());
        assert_eq!(
            library.chain_files("child"),
            [PathBuf::from("child.json"), PathBuf::from("parent.json")]
        );
        let looped = ThemeLibrary::from_texts(&[
            ("a", r##"{ "name": "A", "extends": "b", "colors": {} }"##),
            ("b", r##"{ "name": "B", "extends": "a", "colors": {} }"##),
        ]);
        assert_eq!(looped.chain_files("a"), [PathBuf::from("a.json"), PathBuf::from("b.json")]);
    }
}
