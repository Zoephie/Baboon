//! The session: what is open is saved on exit and offered back on the next
//! start through the Last Opened Windows prompt.

use super::*;
use crate::app::ui_kit::window_header::WINDOW_HEADER_HEIGHT;
use crate::app::kits::loading::loose_entry_key_for_canonical_path;
use crate::app::prefs::{
    browser_mode_from_str, browser_mode_str, browser_sort_from_str, browser_sort_str,
};
use super::session_layout::{SessionLayout, SessionPaneRef};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum LastSessionSourceKind {
    SingleFile,
    LooseFolder,
    MonolithicCache,
    IoStoreContainerSet,
}

impl LastSessionSourceKind {
    pub(in crate::app) fn as_str(self) -> &'static str {
        match self {
            LastSessionSourceKind::SingleFile => "single_file",
            LastSessionSourceKind::LooseFolder => "loose_folder",
            LastSessionSourceKind::MonolithicCache => "monolithic_cache",
            LastSessionSourceKind::IoStoreContainerSet => "iostore_container_set",
        }
    }

    pub(in crate::app) fn from_str(value: &str) -> Option<Self> {
        match value {
            "single_file" => Some(Self::SingleFile),
            "loose_folder" => Some(Self::LooseFolder),
            "monolithic_cache" => Some(Self::MonolithicCache),
            "iostore_container_set" => Some(Self::IoStoreContainerSet),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::app) struct LastSessionTag {
    pub(in crate::app) key: String,
    pub(in crate::app) label: String,
    pub(in crate::app) group_tag: u32,
    pub(in crate::app) path: Option<PathBuf>,
}

/// One kit's worth of saved session: its source and the tag/folder panes it had open.
#[derive(Clone, Debug)]
pub(in crate::app) struct LastSessionKit {
    pub(in crate::app) source_kind: LastSessionSourceKind,
    pub(in crate::app) source_path: PathBuf,
    pub(in crate::app) game: Option<String>,
    pub(in crate::app) profile_id: Option<String>,
    /// The `.baboon` this kit had open, to reattach as its save target. `None`
    /// for a workspace whose edits only ever lived in its recovery file.
    pub(in crate::app) project_path: Option<PathBuf>,
    /// Whether this kit carried a Baboon project at all. A workspace with a
    /// stash but no named project file is still worth reopening — the project
    /// *is* the session — and that no longer follows from `project_path`.
    pub(in crate::app) has_project: bool,
    /// Whether this kit had unsaved edits stashed. Every Campaign Evolved
    /// load starts a project, so `has_project` is set for a kit that was only
    /// browsed and cannot say whether anything is stashed.
    pub(in crate::app) has_stash: bool,
    /// The browser view this kit was in, or `None` when the session predates
    /// per-kit views — the restored kit then falls back to the saved default.
    pub(in crate::app) browser_mode: Option<BrowserMode>,
    pub(in crate::app) browser_sort: Option<BrowserSort>,
    pub(in crate::app) tags: Vec<LastSessionTag>,
    pub(in crate::app) folders: Vec<LastSessionFolder>,
    pub(in crate::app) chimp_packages: Vec<String>,
    pub(in crate::app) active_chimp_package: Option<String>,
    /// Whether this workspace had the Bitmap Library tab open.
    ///
    /// Carried as a flag rather than as a `tags` entry: it is not a tag, has no
    /// document behind it, and nothing in the source resolves its pane key — the
    /// tag loop would drop it on the way out and again on the way back in.
    pub(in crate::app) bitmap_library_open: bool,
    /// Whether this workspace had the Model Library tab open, carried the same
    /// way for the same reason.
    pub(in crate::app) model_library_open: bool,
    /// Whether this was the kit the user was looking at. Carried per kit rather
    /// than as an index into the list so that dropping a kit — which the
    /// restore prompt lets the user do — cannot silently re-point it at
    /// whichever workspace slid into that slot.
    pub(in crate::app) was_active: bool,
    /// How the panes above were laid out: their tab order, splits and the tab
    /// in front of each group, leaves naming them by their index in `tags`
    /// and `folders`. `None` when nothing was laid out; a pane the layout
    /// leaves out is restored after the rest (see [`session_pane_refs`]).
    pub(in crate::app) layout: Option<SessionLayout<SessionPaneRef>>,
    /// The tab that was selected, if any.
    pub(in crate::app) selected: Option<SessionPaneRef>,
    /// The windows that showed this kit, when more than one window was open:
    /// each with where it was, whether the kit was in front there, and the
    /// kit's panes in it. Empty when one window was open (and in every
    /// session before format 8): the kit and all its panes are in the first.
    pub(in crate::app) windows: Vec<SessionKitWindow>,
}

/// One window a kit showed in, as a session keeps it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct SessionKitWindow {
    /// Which window, counting the session's windows from 0 (the first).
    pub(in crate::app) index: usize,
    /// Where its content was on screen, in points: x, y, width, height.
    pub(in crate::app) rect: Option<[f32; 4]>,
    /// Whether this kit was the one in front there.
    pub(in crate::app) front: bool,
    /// How the kit's panes in this window were laid out, leaves indexing
    /// `tags` and `folders` as [`LastSessionKit::layout`]'s do.
    pub(in crate::app) layout: Option<SessionLayout<SessionPaneRef>>,
}

impl LastSessionKit {
    /// A kit of `source_kind` at `source_path` with nothing open and nothing
    /// else known: no game, profile, project or view, not the focused one.
    #[cfg(test)]
    pub(in crate::app) fn new(source_kind: LastSessionSourceKind, source_path: PathBuf) -> Self {
        Self {
            source_kind,
            source_path,
            game: None,
            profile_id: None,
            project_path: None,
            has_project: false,
            has_stash: false,
            browser_mode: None,
            browser_sort: None,
            tags: Vec::new(),
            folders: Vec::new(),
            chimp_packages: Vec::new(),
            active_chimp_package: None,
            bitmap_library_open: false,
            model_library_open: false,
            was_active: false,
            layout: None,
            selected: None,
            windows: Vec::new(),
        }
    }
}

/// Every pane a kit's saved lists hold, in the order sessions before format
/// 7 restored them: the Bitmap Library, the Model Library, the folders, then
/// the tags. Each opened in front of the one before, so the last was in front.
pub(in crate::app) fn session_pane_refs(
    tags: usize,
    folders: usize,
    bitmap_library: bool,
    model_library: bool,
) -> Vec<SessionPaneRef> {
    bitmap_library
        .then_some(SessionPaneRef::BitmapLibrary)
        .into_iter()
        .chain(model_library.then_some(SessionPaneRef::ModelLibrary))
        .chain((0..folders).map(SessionPaneRef::Folder))
        .chain((0..tags).map(SessionPaneRef::Tag))
        .collect()
}

#[derive(Clone, Debug)]
pub(in crate::app) struct LastSessionFolder {
    pub(in crate::app) mode: BrowserMode,
    pub(in crate::app) rel_path: PathBuf,
    pub(in crate::app) label: String,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct LastSessionState {
    pub(in crate::app) kits: Vec<LastSessionKit>,
}

/// One kit to reopen during a session restore: a saved kit with only the
/// panes the prompt left checked, its layout's leaves renumbered to match
/// ([`LastOpenedWindowsPrompt::checked_kits`]).
pub(in crate::app) type RestoreKit = LastSessionKit;

pub(in crate::app) struct LastOpenedWindowEntry {
    pub(in crate::app) tag: LastSessionTag,
    pub(in crate::app) checked: bool,
    pub(in crate::app) available: bool,
}

pub(in crate::app) struct LastOpenedChimpEntry {
    pub(in crate::app) package: String,
    pub(in crate::app) checked: bool,
    pub(in crate::app) available: bool,
}

pub(in crate::app) struct LastOpenedFolderEntry {
    pub(in crate::app) folder: LastSessionFolder,
    pub(in crate::app) checked: bool,
    pub(in crate::app) available: bool,
}

/// One kit's section of the restore prompt.
pub(in crate::app) struct LastOpenedWindowsKit {
    /// Reopen this workspace, independently of its selected panes.
    pub(in crate::app) checked: bool,
    /// The kit as saved, its tag, folder and Chimp package lists moved into
    /// the entries below, and its library flags cleared when its source is
    /// gone. The libraries come back with the workspace rather than being
    /// offered as checkboxes, like the browser view beside them: a library is
    /// a view onto the kit, not a document that could be missing or unsaved.
    pub(in crate::app) saved: LastSessionKit,
    /// Current display identity resolved from Editing Kits settings. Kept out
    /// of the session file because the stable profile ID lets renames appear
    /// here immediately without rewriting the saved session.
    pub(in crate::app) profile_name: Option<String>,
    pub(in crate::app) profile_root: Option<PathBuf>,
    pub(in crate::app) source_available: bool,
    pub(in crate::app) entries: Vec<LastOpenedWindowEntry>,
    pub(in crate::app) folder_entries: Vec<LastOpenedFolderEntry>,
    pub(in crate::app) chimp_entries: Vec<LastOpenedChimpEntry>,
}

/// Launch-time restore prompt backed by `last_session.json`. Restore Selected
/// reloads each checked kit's source; as each async load completes, that kit's queued tag and
/// folder panes are reopened through their normal paths. Restores are independent,
/// so the kits can finish loading in any order.
pub(in crate::app) struct LastOpenedWindowsPrompt {
    /// Identifies this saved snapshot, so a skipped session is recorded once.
    pub(in crate::app) recents_token: Option<String>,
    pub(in crate::app) kits: Vec<LastOpenedWindowsKit>,
    /// "Don't ask again": on Restore Selected, remember as Always; on Close
    /// All, as Never.
    pub(in crate::app) dont_ask_again: bool,
}

impl LastOpenedWindowsKit {
    fn from_saved(
        mut saved: LastSessionKit,
        profile: Option<&CustomEditingKitProfile>,
        aliases: &[crate::core::source::EkFolderAlias],
    ) -> Self {
        let availability_path = profile
            .map(|profile| profile.root.as_path())
            .unwrap_or(&saved.source_path);
        let source_available = match saved.source_kind {
            LastSessionSourceKind::SingleFile => availability_path.is_file(),
            LastSessionSourceKind::LooseFolder => availability_path.is_dir(),
            LastSessionSourceKind::MonolithicCache => {
                if availability_path.is_dir() {
                    availability_path.join("blob_index.dat").is_file()
                } else {
                    availability_path.is_file()
                        && availability_path
                            .file_name()
                            .is_some_and(|name| name.eq_ignore_ascii_case("blob_index.dat"))
                }
            }
            LastSessionSourceKind::IoStoreContainerSet => {
                crate::core::source::find_paks_dir(availability_path).is_some()
            }
        };
        let entries = std::mem::take(&mut saved.tags)
            .into_iter()
            .map(|tag| {
                let tag_available = tag.path.as_ref().map(|path| path.exists()).unwrap_or(true);
                let available = source_available && tag_available;
                LastOpenedWindowEntry {
                    tag,
                    checked: available,
                    available,
                }
            })
            .collect::<Vec<_>>();
        let chimp_entries = std::mem::take(&mut saved.chimp_packages)
            .into_iter()
            .map(|package| LastOpenedChimpEntry {
                package,
                checked: source_available,
                available: source_available,
            })
            .collect::<Vec<_>>();
        // A loose folder's panes are offered only while their folder is still
        // there, under the tags root the load will use (the profile's, or the
        // one the chosen folder resolves to), as saved tags are by their file.
        let tags_root = (source_available && saved.source_kind == LastSessionSourceKind::LooseFolder)
            .then(|| match profile {
                Some(profile) => crate::app::kits::validate_profile_layout(profile).ok().map(|layout| layout.tags),
                None => crate::core::source::resolve_folder_root(&saved.source_path, aliases)
                    .ok()
                    .map(|info| info.scan_root),
            })
            .flatten();
        let folder_entries = std::mem::take(&mut saved.folders)
            .into_iter()
            .map(|folder| {
                let available = source_available
                    && tags_root.as_ref().is_none_or(|root| root.join(&folder.rel_path).is_dir());
                LastOpenedFolderEntry { folder, checked: available, available }
            })
            .collect::<Vec<_>>();
        saved.bitmap_library_open &= source_available;
        saved.model_library_open &= source_available;
        Self {
            checked: source_available,
            saved,
            profile_name: profile.map(|profile| profile.name.clone()),
            profile_root: profile.map(|profile| profile.root.clone()),
            source_available,
            entries,
            folder_entries,
            chimp_entries,
        }
    }

    pub(in crate::app) fn checked_chimp_packages(&self) -> Vec<String> {
        self.chimp_entries
            .iter()
            .filter(|entry| entry.available && entry.checked)
            .map(|entry| entry.package.clone())
            .collect()
    }
}

impl LastOpenedWindowsPrompt {
    /// The prompt for `session`, checking what of it is still there against
    /// the kit profiles and folder aliases the load would use.
    pub(in crate::app) fn from_session(
        session: LastSessionState,
        profiles: &[CustomEditingKitProfile],
        aliases: &[crate::core::source::EkFolderAlias],
    ) -> Option<Self> {
        let kits = session
            .kits
            .into_iter()
            .map(|saved| {
                let profile = saved
                    .profile_id
                    .as_deref()
                    .and_then(|id| profiles.iter().find(|profile| profile.id == id));
                LastOpenedWindowsKit::from_saved(saved, profile, aliases)
            })
            .collect::<Vec<_>>();
        if kits.is_empty() {
            return None;
        }
        Some(Self {
            kits,
            dont_ask_again: false,
            recents_token: None,
        })
    }

    /// Selected, available workspaces, paired with their selected panes.
    pub(in crate::app) fn checked_kits(&self) -> Vec<RestoreKit> {
        self.kits
            .iter()
            .filter(|kit| kit.checked && kit.source_available)
            .map(|kit| {
                // Only the checked panes go, so the layout's leaves are
                // renumbered to index the lists that do.
                let mut renumbered = HashMap::new();
                let mut tags = Vec::new();
                for (index, entry) in kit.entries.iter().enumerate() {
                    if entry.available && entry.checked {
                        renumbered.insert(SessionPaneRef::Tag(index), SessionPaneRef::Tag(tags.len()));
                        tags.push(entry.tag.clone());
                    }
                }
                let mut folders = Vec::new();
                for (index, entry) in kit.folder_entries.iter().enumerate() {
                    if entry.available && entry.checked {
                        renumbered.insert(SessionPaneRef::Folder(index), SessionPaneRef::Folder(folders.len()));
                        folders.push(entry.folder.clone());
                    }
                }
                for (open, pane) in [
                    (kit.saved.bitmap_library_open, SessionPaneRef::BitmapLibrary),
                    (kit.saved.model_library_open, SessionPaneRef::ModelLibrary),
                ] {
                    if open {
                        renumbered.insert(pane, pane);
                    }
                }
                let every_pane = session_pane_refs(
                    kit.entries.len(),
                    kit.folder_entries.len(),
                    kit.saved.bitmap_library_open,
                    kit.saved.model_library_open,
                );
                let layout = SessionLayout::complete(kit.saved.layout.as_ref(), &every_pane)
                    .and_then(|layout| layout.filter_map(&mut |pane: &SessionPaneRef| renumbered.get(pane).copied()));
                let selected = kit.saved.selected.and_then(|pane| renumbered.get(&pane).copied());
                let windows = kit.saved.windows.iter().map(|window| SessionKitWindow {
                    layout: window.layout.as_ref()
                        .and_then(|layout| layout.filter_map(&mut |pane: &SessionPaneRef| renumbered.get(pane).copied())),
                    ..window.clone()
                }).collect();
                let chimp_packages = kit.checked_chimp_packages();
                let active_chimp_package = kit
                    .saved
                    .active_chimp_package
                    .clone()
                    .filter(|active| chimp_packages.contains(active));
                RestoreKit {
                    tags,
                    folders,
                    chimp_packages,
                    active_chimp_package,
                    layout,
                    selected,
                    windows,
                    ..kit.saved.clone()
                }
            })
            .collect()
    }

    pub(in crate::app) fn has_reopenable_kits(&self) -> bool {
        self.kits
            .iter()
            .any(|kit| kit.checked && kit.source_available)
    }

    pub(in crate::app) fn skipped_recents(&self, prefs: &GuiPrefs, restore_selected: bool) -> SkippedSessionRecents {
        let kits = self.kits.iter().filter(|kit| kit.saved.source_kind == LastSessionSourceKind::LooseFolder)
            .filter_map(|kit| {
                let root = if let Some(profile) = kit.saved.profile_id.as_deref()
                    .and_then(|id| prefs.custom_editing_kit_profiles.iter().find(|profile| profile.id == id)) {
                    crate::app::kits::validate_profile_layout(profile).ok()?.tags
                } else {
                    crate::core::source::resolve_folder_root(&kit.saved.source_path, &prefs.ek_folder_aliases).ok()?.scan_root
                };
                let paths = kit.entries.iter().filter(|entry| entry.available
                    && !(restore_selected && kit.checked && entry.checked))
                    .filter_map(|entry| crate::app::browser::recent_relative_path(&root, entry.tag.path.as_ref()?)).collect();
                Some((root, paths))
            }).collect();
        SkippedSessionRecents { token: self.recents_token.clone(), kits }
    }
}

pub(in crate::app) struct SkippedSessionRecents {
    token: Option<String>,
    kits: Vec<(PathBuf, Vec<PathBuf>)>,
}

impl SkippedSessionRecents {
    pub(in crate::app) fn apply(self, prefs: &mut GuiPrefs) {
        if self.token.is_some() && self.token == prefs.recents_handled_session { return; }
        let any_skipped = self.kits.iter().any(|(_, tags)| !tags.is_empty());
        for (root, tags) in self.kits { prefs.remember_closed_tags(&root, tags); }
        if any_skipped { prefs.recents_handled_session = self.token; }
    }
}

pub(in crate::app) fn last_session_recents_token() -> Option<String> {
    use sha2::{Digest, Sha256};
    Some(format!("{:x}", Sha256::digest(fs::read(last_session_path()).ok()?)))
}
impl Baboon {
    /// Snapshot every kit's source and open tag/folder panes for the restore prompt.
    ///
    /// `None` while any kit is still loading: such a kit has no source to
    /// record, so a snapshot would leave out its workspace and the panes its
    /// restore staged, and whoever wrote it (a project autosave mid-restore,
    /// say) would replace the session file with one missing that kit. The
    /// file on disk still describes it; nothing is written until it lands.
    pub(in crate::app) fn current_session_state(&self) -> Option<LastSessionState> {
        if self.any_kit_still_loading() {
            return None;
        }
        let kits = self
            .kits_in_tab_order()
            .into_iter()
            .filter_map(|index| self.session_kit_state(index))
            .collect::<Vec<_>>();
        (!kits.is_empty()).then_some(LastSessionState { kits })
    }

    /// Every kit's index, in the order the workspace tabs show them: the
    /// kit tree walked from its root, then any kit it does not hold, in
    /// load order. A restore loads them in this order, and each load adds
    /// its tab after the last.
    fn kits_in_tab_order(&self) -> Vec<usize> {
        let tiles = &self.windows.active().kit_tree.tiles;
        let mut order = Vec::new();
        let mut stack: Vec<egui_tiles::TileId> = self.windows.active().kit_tree.root().into_iter().collect();
        while let Some(id) = stack.pop() {
            match tiles.get(id) {
                Some(egui_tiles::Tile::Pane(kit)) => {
                    if let Some(index) = self.model.kit_index(*kit)
                        && !order.contains(&index)
                    {
                        order.push(index);
                    }
                }
                Some(egui_tiles::Tile::Container(container)) => {
                    stack.extend(container.children_vec().into_iter().rev());
                }
                None => {}
            }
        }
        for index in 0..self.model.kits.len() {
            if !order.contains(&index) {
                order.push(index);
            }
        }
        order
    }

    pub(in crate::app) fn session_kit_state(&self, kit_index: usize) -> Option<LastSessionKit> {
        let kit = &self.model.kits[kit_index];
        let view = &self.views[kit.id];
        let was_active = kit_index == self.model.active;
        let source = kit.source.as_ref()?;
        let (source_kind, source_path) = match &source.source {
            TagSource::SingleFile { path } => (LastSessionSourceKind::SingleFile, path.clone()),
            TagSource::LooseFolder { root, .. } => {
                (LastSessionSourceKind::LooseFolder, root.clone())
            }
            TagSource::MonolithicCache { root, .. } => {
                (LastSessionSourceKind::MonolithicCache, root.clone())
            }
            TagSource::IoStoreContainerSet { root, .. } => {
                (LastSessionSourceKind::IoStoreContainerSet, root.clone())
            }
        };
        // Record the folder the user actually chose, not the directory the
        // source ended up reading from. They differ for exactly the sources
        // whose root is resolved inwards: a container set mounts from
        // `<install>/Meteorite/Content/Paks`, and a loose kit from
        // `<kit>/tags`. Storing the resolved one meant every session restore
        // reloaded that inner path and remembered *it* as a recent folder, so
        // "Paks" reappeared in the recents list after each restart however
        // often it was removed.
        let source_path = kit.requested_path.clone().unwrap_or(source_path);
        // Every pane, in tab order, named by where it lands in the lists
        // below. The libraries' pane keys resolve to no entry, so they are
        // recognised by key first.
        let mut tags = Vec::new();
        let mut folders = Vec::new();
        let mut panes: HashMap<String, SessionPaneRef> = HashMap::new();
        let mut in_tab_order = Vec::new();
        for key in ordered_unique_keys(kit.open_tabs.iter()) {
            let pane = if key == BITMAP_LIBRARY_KEY {
                SessionPaneRef::BitmapLibrary
            } else if key == MODEL_LIBRARY_KEY {
                SessionPaneRef::ModelLibrary
            } else if let Some(folder) = view.browser.folder_browsers.get(&key) {
                folders.push(LastSessionFolder {
                    mode: folder.mode,
                    rel_path: folder.rel_path.clone(),
                    label: folder.label.clone(),
                });
                SessionPaneRef::Folder(folders.len() - 1)
            } else if let Some(entry) = source.entry_for_key(&key) {
                let path = match &entry.location {
                    // Canonical, but saved in the plain spelling prefs use:
                    // on Windows canonicalizing gives the verbatim `\\?\` one.
                    TagEntryLocation::LooseFile(path) => Some(crate::core::tag_key::without_verbatim_prefix(
                        &fs::canonicalize(path).unwrap_or_else(|_| path.clone()),
                    )),
                    TagEntryLocation::Monolithic { .. }
                    | TagEntryLocation::Container { .. }
                    | TagEntryLocation::NewContainer { .. } => None,
                };
                tags.push(LastSessionTag {
                    key: entry.key.clone(),
                    label: format!(
                        "{} - {}",
                        entry.display_path,
                        group_label(&kit.names, entry.group_tag)
                    ),
                    group_tag: entry.group_tag,
                    path,
                });
                SessionPaneRef::Tag(tags.len() - 1)
            } else {
                continue;
            };
            in_tab_order.push(pane);
            panes.insert(key, pane);
        }
        // The tree's layout, its leaves renamed to those panes: the order,
        // the splits and the tab in front of each group.
        let layout = view.tag_trees.home_tree().and_then(SessionLayout::from_tree)
            .and_then(|layout| layout.filter_map(&mut |key: &String| panes.get(key).copied()));
        let layout = SessionLayout::complete(layout.as_ref(), &in_tab_order);
        let selected = kit.current_pane.as_ref().and_then(|key| panes.get(key).copied());
        // With more than one window open, where the kit showed and its panes
        // in each.
        let windows = if self.windows.len() > 1 {
            self.windows.iter().enumerate()
                .filter(|(_, window)| window.shows(kit.id))
                .map(|(index, window)| SessionKitWindow {
                    index,
                    rect: window.screen_rect.map(|rect| [rect.min.x, rect.min.y, rect.width(), rect.height()]),
                    front: window.front_kit() == Some(kit.id),
                    layout: view.tag_trees.get(window.id)
                        .and_then(SessionLayout::from_tree)
                        .and_then(|layout| layout.filter_map(&mut |key: &String| panes.get(key).copied())),
                })
                .collect()
        } else {
            Vec::new()
        };
        let chimp_packages = ordered_unique_keys(kit.chimp.open_packages.iter());
        let active_chimp_package = kit
            .chimp
            .selected_package
            .clone()
            .filter(|active| chimp_packages.contains(active));
        // The source itself is part of the workspace session, even when the
        // user has no tag, Chimp package, or project open in it. Otherwise a
        // second loaded editing kit disappears from the next-session prompt
        // simply because its tags were not selected yet.
        Some(LastSessionKit {
            source_kind,
            source_path,
            game: source.game.map(|game| game.as_str().to_owned()),
            profile_id: kit.profile.as_ref().map(|profile| profile.id.clone()),
            // The `.baboon` this workspace has open, if any — not its recovery
            // file, which the next session finds from the source root anyway.
            project_path: kit
                .project.active
                .as_ref()
                .and_then(|project| project.project_path.clone()),
            has_project: kit.project.active.is_some(),
            has_stash: kit
                .project
                .active
                .as_ref()
                .is_some_and(|project| !project.overlays.is_empty()),
            browser_mode: Some(view.browser.home_view().mode),
            browser_sort: Some(view.browser.home_view().sort),
            tags,
            folders,
            chimp_packages,
            active_chimp_package,
            bitmap_library_open: in_tab_order.contains(&SessionPaneRef::BitmapLibrary),
            model_library_open: in_tab_order.contains(&SessionPaneRef::ModelLibrary),
            was_active,
            layout,
            selected,
            windows,
        })
    }

    /// Reopen each saved kit. Every kit gets its own load, and its panes are
    /// staged on the kit itself rather than in one shared slot, so the loads
    /// can finish in any order without stealing each other's restore state.
    pub(in crate::app) fn begin_last_session_restore(&mut self, kits: Vec<RestoreKit>, ctx: &egui::Context) {
        for RestoreKit {
            source_kind,
            source_path,
            profile_id,
            project_path,
            browser_mode,
            browser_sort,
            tags,
            folders,
            chimp_packages,
            active_chimp_package,
            bitmap_library_open,
            model_library_open,
            was_active,
            layout,
            selected,
            windows,
            game: _,
            has_project: _,
            has_stash: _,
        } in kits
        {
            match source_kind {
                LastSessionSourceKind::SingleFile => {
                    self.begin_load_single_path(source_path, &ctx.clone())
                }
                // A custom editing kit comes back as that kit, whichever kind of
                // source it is: a Campaign Evolved profile restored as a bare
                // folder load lost its name and icon, and the next session save
                // then dropped its id for good.
                LastSessionSourceKind::LooseFolder | LastSessionSourceKind::IoStoreContainerSet => {
                    let started = if let Some(profile) = profile_id
                        .as_deref()
                        .and_then(|id| {
                            self.model.prefs
                                .custom_editing_kit_profiles
                                .iter()
                                .find(|profile| profile.id == id)
                        })
                        .cloned()
                    {
                        self.load_custom_editing_kit_profile(profile, ctx.clone())
                    } else {
                        let path = if source_kind == LastSessionSourceKind::IoStoreContainerSet {
                            install_root_for_paks(&source_path)
                        } else {
                            source_path
                        };
                        self.begin_load_folder_path(path, ctx.clone());
                        true
                    };
                    if !started {
                        continue;
                    }
                }
                LastSessionSourceKind::MonolithicCache => {
                    let blob_index = if source_path.is_dir() {
                        source_path.join("blob_index.dat")
                    } else {
                        source_path
                    };
                    self.begin_load_monolithic_path(blob_index, &ctx.clone());
                }
            }
            // The loaders route to a kit and leave it active, so this stages
            // the tags on the kit the load will land in.
            //
            // That leaves the focus on whichever kit was reserved last, and a
            // landing load does not move it. Remember the kit the session named
            // and every kit still to land, so the named one is focused once
            // they all have.
            let restoring = self.model.kits[self.model.active].id;
            // A loader can return without starting a load: the source is
            // already open (it switched to that kit) or it was refused. Only
            // a load that lands calls `settle_restored_kit`, so recording such
            // a kit as restoring kept the saved focus waiting for good, and
            // panes staged on an open kit waited for a load that never came.
            let target = &self.model.kits[self.model.active];
            if target.source.is_some() || target.requested_path.is_none() {
                if was_active && target.source.is_some() {
                    self.shell.restored_active_kit = Some(restoring);
                }
                continue;
            }
            self.shell.restoring_kits.insert(restoring);
            if was_active {
                self.shell.restored_active_kit = Some(restoring);
            }
            self.model.kits[self.model.active].restore.pending_restore_tags = tags;
            self.model.kits[self.model.active].restore.pending_restore_folders = folders;
            self.model.kits[self.model.active].restore.pending_restore_chimp_packages = chimp_packages;
            self.model.kits[self.model.active].restore.pending_restore_bitmap_library = bitmap_library_open;
            self.model.kits[self.model.active].restore.pending_restore_model_library = model_library_open;
            self.model.kits[self.model.active].restore.pending_restore_active_chimp_package = active_chimp_package;
            self.model.kits[self.model.active].restore.pending_restore_layout = layout;
            self.model.kits[self.model.active].restore.pending_restore_selected = selected;
            self.place_restored_kit_in_windows(restoring, &windows);
            self.model.kits[self.model.active].restore.pending_restore_windows = windows;
            // Its browser view is staged the same way: `install_loaded_source`
            // carries it across the load rather than resetting it, so each
            // workspace comes back in the view it was left in.
            if let Some(mode) = browser_mode {
                self.views[self.model.kits[self.model.active].id].browser.home_view_mut().mode = mode;
            }
            if let Some(sort) = browser_sort {
                self.views[self.model.kits[self.model.active].id].browser.home_view_mut().sort = sort;
            }
            // The project file it had open is queued the same way, and is
            // attached as this workspace's save target once the source has
            // mounted. The edits themselves come back from the recovery file.
            if let Some(project_path) = project_path {
                let restoring = self.model.active;
                self.queue_campaign_project_target(restoring, project_path);
            }
        }
        // Nothing left to land (every source was already open, say): the
        // named kit takes the focus now rather than after loads that never come.
        if self.shell.restoring_kits.is_empty()
            && let Some(active) = self.shell.restored_active_kit.take()
            && let Some(index) = self.model.kit_index(active)
        {
            self.focus_kit(index);
        }
    }

    /// Record the session as the event loop tears down.
    ///
    /// Baboon's whole shutdown chain hangs off a window close request:
    /// `handle_app_close_request` only acts on `close_requested()`, and it is
    /// what eventually reaches [`Self::execute_close_action`] and saves the
    /// session. macOS never sends one for Cmd+Q — AppKit posts
    /// `applicationWillTerminate:`, which closes each window directly rather
    /// than asking it to close, so no `CloseRequested` is ever emitted and none
    /// of that runs. The session file was then left holding whatever last wrote
    /// it, which for a Campaign Evolved workspace is its project autosave: quit
    /// with a Halo 3 kit open and the next launch restored Campaign Evolved,
    /// because that was the last session anything had recorded.
    ///
    /// This runs on every shutdown, including the ordinary one that already
    /// saved a moment earlier: it repeats that write with a new `saved_at`,
    /// which is harmless because the recents token
    /// ([`last_session_recents_token`]) is only taken at startup. It
    /// cannot prompt: the loop is already exiting and `LoopExiting` cannot be
    /// vetoed, so unsaved tag edits still go unremarked on a Cmd+Q.
    pub(in crate::app) fn persist_session_on_exit(&mut self) {
        if let Err(error) = self.write_session_for_exit() {
            eprintln!("Closing without saving the session: {error}");
        }
    }

    /// Write the session file as the app closes, or clear it when nothing is
    /// open — unless a kit is still loading.
    ///
    /// A kit whose source has not landed has nothing to record yet, so it was
    /// left out, and when every kit was still loading (quit right after
    /// Restore Selected, before a container mount finished) the session file
    /// was deleted outright. The file on disk still describes those kits, so
    /// it is kept as it is.
    ///
    /// Nor is it touched while the restore prompt is still unanswered: nothing
    /// has loaded yet, so there is nothing to record, and clearing the file
    /// would delete the very session the prompt is offering.
    pub(in crate::app) fn write_session_for_exit(&self) -> std::io::Result<()> {
        if self.any_kit_still_loading() || self.dialogs.get::<LastOpenedWindowsPrompt>().is_some() {
            return Ok(());
        }
        match self.current_session_state() {
            Some(session) => save_last_session(&session).map_err(std::io::Error::other),
            // A session none of whose sources could be reached at launch is
            // kept for the next one, until something is opened instead.
            None if self.shell.unrestored_session_kept => Ok(()),
            None => {
                clear_last_session();
                Ok(())
            }
        }
    }

    /// Whether some kit was asked to open a source that has not loaded yet.
    pub(in crate::app) fn any_kit_still_loading(&self) -> bool {
        self.model.kits.iter().any(|kit| kit.source.is_none() && kit.requested_path.is_some())
    }

    /// Mark one restored kit's load as settled, whatever became of it, and once
    /// none are left hand the focus to the kit the session named.
    ///
    /// A landing load puts back whatever was focused, so during a restore the
    /// focus stays on the kit reserved last until every restored kit has
    /// landed, and only then moves to the one the session named. The saved
    /// kit is only honoured while it is still open and it still loaded; a kit
    /// the user unchecked in the restore prompt, or whose load failed (it
    /// stays open, empty), leaves the focus wherever the loads put it.
    pub(in crate::app) fn settle_restored_kit(&mut self, kit: KitId) {
        let Some(active) =
            focus_after_restore(&mut self.shell.restoring_kits, &mut self.shell.restored_active_kit, kit)
        else {
            return;
        };
        if let Some(index) = self
            .model
            .kit_index(active)
            .filter(|&index| self.model.kits[index].source.is_some())
        {
            self.focus_kit(index);
        }
    }

    /// Reopen the panes staged for kit `kit_index`, which just finished
    /// loading, in the order they were laid out, then put back the splits and
    /// the tab that was selected. The kit need not have focus: everything
    /// opens in it, and `active` is neither read nor moved.
    pub(in crate::app) fn finish_pending_session_restore(&mut self, kit_index: usize, ctx: &egui::Context) {
        let kit_id = self.model.kits[kit_index].id;
        let plan = &mut self.model.kits[kit_index].restore;
        let bitmap_library = std::mem::take(&mut plan.pending_restore_bitmap_library);
        let model_library = std::mem::take(&mut plan.pending_restore_model_library);
        let restore_folders = std::mem::take(&mut plan.pending_restore_folders);
        let restore_tags = std::mem::take(&mut plan.pending_restore_tags);
        let saved_layout = plan.pending_restore_layout.take();
        let saved_selected = plan.pending_restore_selected.take();
        let saved_windows = std::mem::take(&mut plan.pending_restore_windows);
        // A workspace whose only open tab was a library has no tags staged,
        // and still comes back with it.
        let every_pane = session_pane_refs(restore_tags.len(), restore_folders.len(), bitmap_library, model_library);
        let Some(layout) = SessionLayout::complete(saved_layout.as_ref(), &every_pane) else {
            return;
        };
        // Whether something already had a tab here (a tag named on the command
        // line, say): its layout is then left as it is and the restored tabs
        // only join it, in order.
        let laid_out_before = !self.views[kit_id].tag_trees.is_empty();
        let tags_root = self.model.loaded_tags_root_for(kit_index);
        let mut opened_keys: HashMap<SessionPaneRef, String> = HashMap::new();
        let mut opened = 0usize;
        let mut missing = 0usize;
        for pane in layout.leaves().into_iter().copied() {
            let key = match pane {
                SessionPaneRef::BitmapLibrary => {
                    self.open_bitmap_library_in(kit_index);
                    Some(BITMAP_LIBRARY_KEY.to_owned())
                }
                SessionPaneRef::ModelLibrary => {
                    self.open_model_library_in(kit_index);
                    Some(MODEL_LIBRARY_KEY.to_owned())
                }
                SessionPaneRef::Folder(index) => {
                    let Some(folder) = restore_folders.get(index) else { continue };
                    // A loose folder deleted or renamed since the session was saved
                    // would come back as an empty pane and be counted as restored. A
                    // container's folders are not on disk, so only loose ones are checked.
                    if tags_root.as_ref().is_some_and(|root| !root.join(&folder.rel_path).is_dir()) {
                        missing += 1;
                        continue;
                    }
                    opened += 1;
                    self.open_folder_browser_in(kit_index, folder.rel_path.clone(), folder.label.clone(), true);
                    let key = self.model.kits[kit_index].current_pane.clone();
                    if let Some(key) = key.as_ref()
                        && let Some(pane) = self.views[kit_id].browser.folder_browsers.get_mut(key)
                    {
                        pane.mode = folder.mode;
                    }
                    key
                }
                SessionPaneRef::Tag(index) => {
                    let Some(tag) = restore_tags.get(index) else { continue };
                    match self.restored_tag_entry_key_in(kit_index, tag) {
                        Some(current_key) => {
                            self.select_entry_in(kit_index, current_key.clone(), ctx);
                            opened += 1;
                            Some(current_key)
                        }
                        None => {
                            missing += 1;
                            None
                        }
                    }
                }
            };
            if let Some(key) = key {
                opened_keys.insert(pane, key);
            }
        }
        if !laid_out_before {
            self.lay_out_restored_panes(kit_index, &layout, &opened_keys, saved_selected);
            self.lay_out_restored_windows(kit_index, &saved_windows, &opened_keys);
        }
        if restore_tags.is_empty() && restore_folders.is_empty() {
            return;
        }
        if opened > 0 {
            self.model.set_status(if missing > 0 {
                Status::warning(format!("Restored {opened} window(s); skipped {missing} missing item(s)"))
            } else {
                Status::info(format!("Restored {opened} window(s)"))
            });
        } else if missing > 0 {
            self.model.warning("No saved windows could be restored");
        }
    }

    /// Replace the kit's tab tree, which the restore just filled one tab
    /// group with, by the saved `layout`, its panes renamed to the keys they
    /// opened under, and bring the `selected` pane to the front. Panes that
    /// did not open are left out; nothing changes unless the tree holds
    /// exactly the panes the layout does.
    fn lay_out_restored_panes(
        &mut self,
        kit_index: usize,
        layout: &SessionLayout<SessionPaneRef>,
        opened_keys: &HashMap<SessionPaneRef, String>,
        selected: Option<SessionPaneRef>,
    ) {
        let kit_id = self.model.kits[kit_index].id;
        let mut seen = HashSet::new();
        let Some(layout) = layout.filter_map(&mut |pane: &SessionPaneRef| {
            opened_keys.get(pane).filter(|key| seen.insert((*key).clone())).cloned()
        }) else {
            return;
        };
        let open: HashSet<String> = self.views[kit_id].tabs_from_tree().into_iter().collect();
        let laid_out: HashSet<String> = layout.leaves().into_iter().cloned().collect();
        if open != laid_out {
            return;
        }
        // One window for now: the layout goes to the kit's home window.
        let home = self.views[kit_id].tag_trees.home();
        self.views[kit_id].tag_trees.replace(home, layout.to_tree(tag_tree_id(kit_id, home)));
        let mut both = self.kit_and_view(kit_index);
        match selected.and_then(|pane| opened_keys.get(&pane)) {
            // Focusing an open tab brings it to the front of its group.
            Some(key) => both.open_tag_pane(key),
            None => {
                both.sync_open_tabs();
            }
        }
    }

    /// Resolve a saved pane to the key used by the freshly mounted source.
    ///
    /// Loose-file keys include a displayed filesystem path. Windows accepts
    /// both separators, and older sessions could therefore persist a mixed
    /// `file:C:\.../objects\...` spelling that no longer compared equal to the
    /// newly scanned entry. Rediscovering the file was not enough: restore then
    /// opened the stale saved key and reported that the tag had disappeared.
    /// Return the source's current key so existing sessions recover in place.
    #[cfg(test)]
    pub(in crate::app) fn restored_tag_entry_key(&mut self, tag: &LastSessionTag) -> Option<String> {
        self.restored_tag_entry_key_in(self.model.active, tag)
    }

    /// [`Self::restored_tag_entry_key`] against kit `kit_index`'s source,
    /// which need not have focus.
    pub(in crate::app) fn restored_tag_entry_key_in(&mut self, kit_index: usize, tag: &LastSessionTag) -> Option<String> {
        let kit = &self.model.kits[kit_index];
        if let Some(entry) = kit.entry_for_key(&tag.key) {
            return Some(entry.key.clone());
        }
        let path = tag.path.as_ref()?;
        if !path.is_file() {
            return None;
        }
        let source = kit.source.as_ref()?;
        let given_root = source.source.loose_root()?.to_path_buf();
        let root = fs::canonicalize(&given_root).ok()?;
        let path = fs::canonicalize(path).ok()?;
        let Ok(rel) = path.strip_prefix(&root) else {
            return None;
        };
        if let Some(current_key) = loose_entry_key_for_canonical_path(
            source.entries.iter().chain(source.all_entries.iter()),
            &path,
        ) {
            return Some(current_key);
        }
        // Keyed under the root as given, as a scan keys it: the canonical
        // spelling differs (a verbatim `\\?\` prefix on Windows, `/private`
        // on macOS) and its key would match none of the kit's.
        let entry = loose_file_entry(&given_root, &given_root.join(rel), &source.names).ok()??;
        let current_key = entry.key.clone();
        let kit = &mut self.model.kits[kit_index];
        let folder_seeds = kit.folder_seeds();
        if let Some(source) = kit.source.as_mut() {
            if tag.key != current_key {
                source.remove_entry(&tag.key, &folder_seeds);
            }
            source.upsert_entry(entry, &folder_seeds);
        }
        kit.entries_changed();
        Some(current_key)
    }

}

pub(in crate::app) enum LastOpenedWindowsAction {
    None,
    Restore {
        /// Each kit to reopen, with the tags checked for it.
        kits: Vec<RestoreKit>,
        /// "Don't ask again" was ticked — remember this as `Always`.
        remember: bool,
    },
    Cancel {
        /// "Don't ask again" was ticked — remember this as `Never`.
        remember: bool,
    },
}

pub(in crate::app) fn last_opened_workspace_heading(
    profile: Option<(&str, &Path)>,
    game: Option<&str>,
    source_path: &Path,
    project_path: Option<&Path>,
) -> (String, Option<String>) {
    if let Some((name, root)) = profile {
        return (name.to_owned(), Some(root.display().to_string()));
    }
    if let Some(project_path) = project_path {
        let name = project_path
            .file_stem()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .or_else(|| project_path.file_name().and_then(|name| name.to_str()))
            .map(str::to_owned)
            .unwrap_or_else(|| project_path.display().to_string());
        return (name, Some(project_path.display().to_string()));
    }

    let heading = match game {
        Some(game) => game_display_name(game).to_owned(),
        None => source_path.display().to_string(),
    };
    (heading, None)
}

/// A fixed-height, full-width restore row, sharing Git Review's path styling.
fn restore_path_row(
    ui: &mut Ui,
    checked: &mut bool,
    available: bool,
    path: &str,
    group_tag: Option<u32>,
    game: Option<GameId>,
    folder: bool,
) {
    ui.add_enabled_ui(available, |ui| {
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::hover());
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(rect.shrink2(egui::vec2(20.0, 0.0))),
            |ui| {
                ui.horizontal_centered(|ui| {
                    ui.baboon_checkbox(checked, "");
                    let (icon_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(BUTTON_ICON_SIZE), Sense::hover());
                    if folder {
                        paint_button_icon_at(ui, ButtonIcon::FolderOpen, icon_rect, text_dark());
                    } else {
                        paint_tag_icon_at(ui, group_tag, game, icon_rect);
                    }
                    let (text_rect, response) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::hover());
                    crate::app::compare::tag_compare::paint_path_label(ui, path, text_rect);
                    // The row is disabled when it is unavailable or its
                    // workspace is unchecked, and a disabled response shows
                    // only its disabled-hover text. The full path is the only
                    // way to read one the label truncates, so both carry it.
                    let tooltip = if available {
                        path.to_owned()
                    } else {
                        format!("{path} (unavailable)")
                    };
                    response
                        .on_hover_text(tooltip.as_str())
                        .on_disabled_hover_text(tooltip);
                });
            },
        );
        ui.painter().hline(
            rect.x_range(),
            rect.bottom(),
            Stroke::new(1.0_f32, grid_line()),
        );
    });
}

/// Lay out both lines as one block so the entire heading is vertically centered.
fn restore_workspace_row(ui: &mut Ui, kit: &mut LastOpenedWindowsKit) -> (egui::Rect, egui::Rect) {
    let (heading, root) = last_opened_workspace_heading(
        kit.profile_name.as_deref().zip(kit.profile_root.as_deref()),
        kit.saved.game.as_deref(),
        &kit.saved.source_path,
        kit.saved.project_path.as_deref(),
    );
    let root = root.unwrap_or_else(|| kit.saved.source_path.display().to_string());
    let text_width = (ui.available_width() - 40.0).max(0.0);
    let heading = egui::WidgetText::from(RichText::new(heading).strong()).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        text_width,
        TextStyle::Body,
    );
    let path = egui::WidgetText::from(RichText::new(&root).color(subtle_dark())).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        text_width,
        TextStyle::Body,
    );
    let text_height = heading.size().y + 2.0 + path.size().y;
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), (text_height + 12.0).max(44.0)),
        Sense::hover(),
    );
    let checkbox_size = ui.spacing().interact_size.y;
    let checkbox_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 8.0 + checkbox_size * 0.5, rect.center().y),
        Vec2::splat(checkbox_size),
    );
    // This row is already allocated. A child UI keeps the checkbox from
    // advancing the parent cursor and adding spacing below the row.
    let mut checkbox_ui = ui.new_child(egui::UiBuilder::new().max_rect(checkbox_rect));
    if !kit.source_available {
        checkbox_ui.disable();
    }
    checkbox_ui.put(
        checkbox_rect,
        ThemedCheckbox::without_text(&mut kit.checked),
    );
    let text_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 32.0, rect.center().y - text_height * 0.5),
        Vec2::new(text_width, text_height),
    );
    let painter = ui.painter().with_clip_rect(rect);
    painter.galley(text_rect.min, heading.clone(), text_dark());
    painter.galley(
        text_rect.min + egui::vec2(0.0, heading.size().y + 2.0),
        path,
        subtle_dark(),
    );
    painter.hline(
        rect.x_range(),
        rect.bottom(),
        Stroke::new(1.0_f32, grid_line()),
    );
    response.on_hover_text(&root);
    if !kit.source_available {
        ui.label(
            RichText::new(format!("Missing source: {root}")).color(save_error_text()),
        );
    }
    (rect, text_rect)
}

/// What the restore prompt keeps off its list's height beside the window
/// header: the two lines above the list, the footer band, the window's
/// margins and room to the screen's edges.
const RESTORE_PROMPT_CHROME_HEIGHT: f32 = 152.0;

pub(in crate::app) fn render_last_opened_windows_prompt(
    ctx: &egui::Context,
    prompt: Option<&mut LastOpenedWindowsPrompt>,
) -> LastOpenedWindowsAction {
    let Some(prompt) = prompt else {
        return LastOpenedWindowsAction::None;
    };

    let mut action = LastOpenedWindowsAction::None;
    WindowHeader::new("Restore Last Opened Windows").icon(ButtonIcon::Recent).no_gap().show(ctx, |window| window
        .id(egui::Id::unique("last_opened_windows"))
        .collapsible(false)
        .resizable([true, false])
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .default_width(520.0)
        .min_width(420.0),
        |ui| {
            Frame::NONE
                .inner_margin(egui::Margin { left: 22, right: 8, top: 4, bottom: 8 })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label("These windows were open the last time you used Baboon.");
                    ui.label("Which of these would you like to reopen?");
                });
            // The list's height budget is independent of the window's previous
            // size. Short sessions hug their contents; long sessions scroll.
            let list_height = (ctx.content_rect().height()
                - WINDOW_HEADER_HEIGHT
                - RESTORE_PROMPT_CHROME_HEIGHT)
                .clamp(64.0, 560.0);
            let list_rect = egui::Rect::from_min_size(
                ui.cursor().min, Vec2::new(ui.available_width(), list_height),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(list_rect), |ui| {
            ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height(list_height)
                .min_scrolled_height(32.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_min_width(ui.available_width());
                    for (index, kit) in prompt.kits.iter_mut().enumerate() {
                        ui.push_id(index, |ui| {
                            restore_workspace_row(ui, kit);
                            let game = kit.saved.game.as_deref().and_then(GameId::from_id);
                            if kit.saved.has_stash {
                                ui.label(RichText::new("Unsaved changes stashed in this workspace").color(subtle_dark()).small());
                            }
                            ui.add_enabled_ui(kit.checked, |ui| {
                            for entry in &mut kit.folder_entries {
                                restore_path_row(ui, &mut entry.checked, entry.available,
                                    &tag_path::relative_tag_path(&entry.folder.rel_path), None, None, true);
                            }
                            for entry in &mut kit.entries {
                                // Session labels include " - group name" for the old
                                // plain-text list; the icon now communicates the group.
                                let path = entry.tag.label.rsplit_once(" - ").map_or(entry.tag.label.as_str(), |(path, _)| path);
                                restore_path_row(ui, &mut entry.checked, entry.available,
                                    path, Some(entry.tag.group_tag), game, false);
                            }
                            for entry in &mut kit.chimp_entries {
                                restore_path_row(ui, &mut entry.checked, entry.available,
                                    &entry.package, None, None, false);
                            }
                            });
                        });
                    }
                });
            });
            // Paint behind the controls, extending through the window margins
            // without changing their layout or the dialog's content height.
            let window_margin = ui.spacing().window_margin;
            let mut footer_painter = ui.painter().clone();
            // with_clip_rect intersects the existing content clip, so it cannot
            // expose the window margins. Replace the clip on this painter only.
            footer_painter.set_clip_rect(
                ui.clip_rect().expand(window_margin.sum().max_elem()).intersect(ctx.content_rect()),
            );
            let footer_background = footer_painter.add(egui::Shape::Noop);
            let footer = Frame::NONE
                // The fill includes the window's bottom margin. Balance that
                // extra space above the controls to center them in the fill.
                .inner_margin(egui::Margin {
                    left: 8, right: 8,
                    top: 6 + window_margin.bottom, bottom: 6,
                })
                .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 24.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                ui.baboon_checkbox(&mut prompt.dont_ask_again, "Don't ask me again")
                    .on_hover_text("Remember this choice: Restore Selected always reopens the last session; Close All never does. Change it later in Edit > Settings.");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new("Close All").min_size(Vec2::new(78.0, 24.0))).clicked() {
                        action = LastOpenedWindowsAction::Cancel { remember: prompt.dont_ask_again };
                    }
                    if ui.add_enabled(prompt.has_reopenable_kits(),
                        egui::Button::new("Restore Selected").min_size(Vec2::new(110.0, 24.0))).clicked() {
                        action = LastOpenedWindowsAction::Restore {
                            kits: prompt.checked_kits(), remember: prompt.dont_ask_again,
                        };
                    }
                });
                });
            });
            let mut footer_rect = footer.response.rect;
            // Out to the window's edge: egui 0.36 counts its stroke as part
            // of the frame's margin, beside the padding.
            let edge = egui::Frame::window(ui.style()).total_margin();
            footer_rect.min.x -= edge.left;
            footer_rect.max.x += edge.right;
            footer_rect.max.y += edge.bottom;
            let mut rounding = ui.visuals().window_corner_radius;
            rounding.nw = 0;
            rounding.ne = 0;
            let header_fill = if ui.visuals().window_highlight_topmost
                && Some(ui.layer_id()) == ctx.top_layer_id()
            {
                ui.visuals().widgets.open.weak_bg_fill
            } else {
                ui.visuals().window_fill()
            };
            footer_painter.set(footer_background, egui::epaint::RectShape::filled(
                footer_rect, rounding, header_fill,
            ));
            footer_painter.hline(
                footer_rect.x_range(), footer_rect.top(),
                Stroke::new(1.0_f32, grid_line()),
            );
        });
    action
}

/// Retire one restored kit's load and report the kit that should take the focus
/// — `None` while any restore is still outstanding, or when the session named
/// no kit and there is nothing to honour.
///
/// Split out from [`Baboon::settle_restored_kit`] because it is the whole
/// decision: the app half only turns the answer into an index.
pub(in crate::app) fn focus_after_restore(
    restoring: &mut HashSet<KitId>,
    restored_active: &mut Option<KitId>,
    settled: KitId,
) -> Option<KitId> {
    // A load that was not part of the restore settles nothing, and neither does
    // one that still leaves others in flight.
    if !restoring.remove(&settled) || !restoring.is_empty() {
        return None;
    }
    restored_active.take()
}

// --- The session file: where it lives, and reading and writing it. ---

pub(in crate::app) fn last_session_path() -> PathBuf {
    crate::core::storage::data_path("last_session.json")
}

pub(in crate::app) fn load_last_session() -> Option<LastSessionState> {
    let text = fs::read_to_string(last_session_path()).ok()?;
    let value = serde_json::from_str::<Value>(&text).ok()?;
    parse_last_session(&value)
}

/// Pure parse of a session document, split out from the file read so every
/// format version is covered by tests.
fn parse_last_session(value: &Value) -> Option<LastSessionState> {
    let kits = match value.get("version").and_then(Value::as_u64)? {
        // Versions 1 and 2 each describe a single source, so they load as one
        // kit. They are both accepted because they were both written: v1 by
        // released Baboon, v2 by the build that added `.baboon` projects.
        1 | 2 => vec![parse_session_kit(value)?],
        // Versions 3 to 7 are that same per-kit object, once per open kit.
        // Version 4 adds optional Chimp package tabs, version 5 the Bitmap
        // Library flag, version 6 folder panes, and version 7 replaces the
        // separate tag, folder and library fields with one ordered `panes`
        // list, its `layout` and the `selected` pane. Each field is optional
        // on the way in, so older files still load and only lack what they
        // never recorded; a kit without a layout reads as one tab group in
        // the order those files restored in.
        // Version 8 adds each kit's `windows`, when more than one was open.
        3..=8 => value
            .get("kits")?
            .as_array()?
            .iter()
            .filter_map(parse_session_kit)
            .collect(),
        _ => return None,
    };
    if kits.is_empty() {
        return None;
    }
    Some(LastSessionState { kits })
}

/// The string at `key` in `value`, trimmed, unless it is missing or blank.
fn trimmed_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty())
}

/// Parse one kit's `{source, tags}` object: the whole document in versions 1
/// and 2, and each entry of its `kits` array in versions 3 to 6, which keep
/// this shape. A version-7 kit holds `panes` in place of `tags`, `folders`
/// and the library flags (see [`parse_session_panes`]).
fn parse_session_kit(value: &Value) -> Option<LastSessionKit> {
    let source = value.get("source")?;
    let source_kind = LastSessionSourceKind::from_str(source.get("kind")?.as_str()?.trim())?;
    let source_path = trimmed_str(source, "path").map(PathBuf::from)?;
    let game = trimmed_str(source, "game").map(str::to_owned);
    let profile_id = trimmed_str(source, "profile_id").map(str::to_owned);
    let project_path = trimmed_str(source, "project_path").map(PathBuf::from);
    // Absent in sessions written while `project_path` still meant "the file this
    // workspace autosaves to", which was set for every workspace that had a
    // project at all — so its presence is exactly what this flag now records.
    let has_project = source
        .get("has_project")
        .and_then(Value::as_bool)
        .unwrap_or(project_path.is_some());
    // Absent in sessions written before it was recorded, which read back as
    // nothing stashed: the prompt then says nothing rather than guessing.
    let has_stash = source
        .get("has_stash")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // Absent in every session written before the focused workspace was
    // recorded, which reads back as "no kit was active" and leaves the restore
    // picking whichever kit it used to.
    let was_active = value
        .get("active")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // Absent in sessions written before the browser view became per-kit, and
    // in every version-1 and version-2 file. `None` means "use the default".
    let browser_mode = browser_mode_from_str(value.get("browser_mode").and_then(Value::as_str));
    let browser_sort = browser_sort_from_str(value.get("browser_sort").and_then(Value::as_str));
    let panes = match value.get("panes").and_then(Value::as_array) {
        Some(panes) => parse_session_panes(value, panes),
        None => parse_legacy_session_panes(value),
    };
    let SessionPanes { tags, folders, bitmap_library_open, model_library_open, layout, selected, windows } = panes;
    let chimp_packages = value
        .get("chimp_packages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|package| !package.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let active_chimp_package = value
        .get("active_chimp_package")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|package| chimp_packages.iter().any(|open| open == package))
        .map(str::to_owned);
    // Keep source-only workspaces. The source path is meaningful session state
    // even when no tag window or project was open in that workspace.
    Some(LastSessionKit {
        source_kind,
        source_path,
        game,
        profile_id,
        project_path,
        has_project,
        has_stash,
        browser_mode,
        browser_sort,
        tags,
        folders,
        chimp_packages,
        active_chimp_package,
        bitmap_library_open,
        model_library_open,
        was_active,
        layout,
        selected,
        windows,
    })
}

/// A kit's panes as read from its session object.
struct SessionPanes {
    tags: Vec<LastSessionTag>,
    folders: Vec<LastSessionFolder>,
    bitmap_library_open: bool,
    model_library_open: bool,
    layout: Option<SessionLayout<SessionPaneRef>>,
    selected: Option<SessionPaneRef>,
    windows: Vec<SessionKitWindow>,
}

/// One saved tag pane, or `None` without a key.
fn parse_session_tag(item: &Value) -> Option<LastSessionTag> {
    let key = trimmed_str(item, "key")?;
    let label = trimmed_str(item, "label").unwrap_or(key).to_owned();
    // An out-of-range group reads as absent (0), as a missing one does,
    // rather than truncated to some other group's tag.
    let group_tag = item
        .get("group_tag")
        .and_then(Value::as_u64)
        .and_then(|tag| u32::try_from(tag).ok())
        .unwrap_or(0);
    let path = trimmed_str(item, "path").map(PathBuf::from);
    Some(LastSessionTag { key: key.to_owned(), label, group_tag, path })
}

/// One saved folder pane, or `None` without a path.
fn parse_session_folder(item: &Value) -> Option<LastSessionFolder> {
    let rel_path = trimmed_str(item, "path")?;
    let label = trimmed_str(item, "label")
        .or_else(|| Path::new(rel_path).file_name().and_then(|name| name.to_str()))?;
    Some(LastSessionFolder {
        mode: browser_mode_from_str(item.get("mode").and_then(Value::as_str)).unwrap_or(BrowserMode::Flat),
        rel_path: PathBuf::from(rel_path),
        label: label.to_owned(),
    })
}

/// A version-7 kit's `panes`: each `{kind, ...}` in tab order, `layout`
/// naming them by index, and the `selected` index. A pane that cannot be
/// read drops out of the layout with it; a repeated library counts once.
fn parse_session_panes(kit: &Value, panes: &[Value]) -> SessionPanes {
    let mut tags = Vec::new();
    let mut folders = Vec::new();
    let mut bitmap_library_open = false;
    let mut model_library_open = false;
    let refs: Vec<Option<SessionPaneRef>> = panes
        .iter()
        .map(|item| match trimmed_str(item, "kind")? {
            "tag" => {
                tags.push(parse_session_tag(item)?);
                Some(SessionPaneRef::Tag(tags.len() - 1))
            }
            "folder" => {
                folders.push(parse_session_folder(item)?);
                Some(SessionPaneRef::Folder(folders.len() - 1))
            }
            "bitmap_library" => {
                bitmap_library_open = true;
                Some(SessionPaneRef::BitmapLibrary)
            }
            "model_library" => {
                model_library_open = true;
                Some(SessionPaneRef::ModelLibrary)
            }
            _ => None,
        })
        .collect();
    let pane_at = |index: usize| refs.get(index).copied().flatten();
    let layout = kit
        .get("layout")
        .and_then(SessionLayout::<usize>::from_json)
        .and_then(|layout| layout.filter_map(&mut |index: &usize| pane_at(*index)));
    let in_order: Vec<SessionPaneRef> = refs.iter().copied().flatten().collect();
    let layout = SessionLayout::complete(layout.as_ref(), &in_order);
    let selected = kit
        .get("selected")
        .and_then(Value::as_u64)
        .and_then(|index| usize::try_from(index).ok())
        .and_then(pane_at);
    let windows = kit
        .get("windows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|window| {
            let index = usize::try_from(window.get("index")?.as_u64()?).ok()?;
            let rect = window.get("rect").and_then(Value::as_array).and_then(|rect| {
                let values: Vec<f32> = rect.iter().filter_map(Value::as_f64).map(|value| value as f32).collect();
                <[f32; 4]>::try_from(values).ok().filter(|rect| rect.iter().all(|value| value.is_finite()))
            });
            let front = window.get("front").and_then(Value::as_bool).unwrap_or(false);
            let layout = window
                .get("layout")
                .and_then(SessionLayout::<usize>::from_json)
                .and_then(|layout| layout.filter_map(&mut |index: &usize| pane_at(*index)));
            Some(SessionKitWindow { index, rect, front, layout })
        })
        .collect();
    SessionPanes { tags, folders, bitmap_library_open, model_library_open, layout, selected, windows }
}

/// A kit's panes as versions 1 to 6 wrote them, migrated: separate `tags`,
/// `folders` and library flags, laid out as one tab group in the order those
/// versions restored them, with the last selected, as it was after a restore.
fn parse_legacy_session_panes(value: &Value) -> SessionPanes {
    let tags: Vec<LastSessionTag> = value
        .get("tags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(parse_session_tag)
        .collect();
    let folders: Vec<LastSessionFolder> = value
        .get("folders")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(parse_session_folder)
        .collect();
    // Absent in every session written before the Bitmap Library existed, which
    // reads back as "it was not open" — the right answer for those files.
    let bitmap_library_open = value
        .get("bitmap_library")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let model_library_open = value
        .get("model_library")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let every_pane = session_pane_refs(tags.len(), folders.len(), bitmap_library_open, model_library_open);
    let layout = SessionLayout::complete(None, &every_pane);
    let selected = every_pane.last().copied();
    SessionPanes { tags, folders, bitmap_library_open, model_library_open, layout, selected, windows: Vec::new() }
}

/// Persist every kit's source and open tag/folder panes for the launch-time restore
/// prompt, along with which of them was focused. Written after every Campaign
/// Evolved project autosave, from the confirmed app-exit path, and again as
/// the event loop tears down, so a quit that never asks the window to close —
/// macOS Cmd+Q — still records the session; a crash leaves the previous one
/// intact.
pub(in crate::app) fn save_last_session(session: &LastSessionState) -> Result<(), String> {
    let path = last_session_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create session folder: {error}"))?;
    }
    let mut value = session_value(session);
    // New saves are distinct snapshots even when their open tabs are identical.
    value["saved_at"] = json!(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default().as_nanos().to_string());
    let text = serde_json::to_string_pretty(&value)
        .map_err(|error| format!("Could not encode session: {error}"))?;
    // Atomic, as the doc above promises: this runs after every autosave, so a
    // plain write left a window for a crash to truncate the session to nothing.
    crate::core::fs_atomic::write_atomic(&path, text.as_bytes())
        .map_err(|error| format!("Could not save session: {error}"))
}

/// Pure encode of a session document, split out from the file write so the
/// round trip through [`parse_last_session`] is covered by tests.
fn session_value(session: &LastSessionState) -> Value {
    let kits = session
        .kits
        .iter()
        .map(|kit| {
            // Every pane once, in tab order, from the completed layout; the
            // layout and the selection name them by their place in that list.
            let every_pane = session_pane_refs(
                kit.tags.len(),
                kit.folders.len(),
                kit.bitmap_library_open,
                kit.model_library_open,
            );
            let layout = SessionLayout::complete(kit.layout.as_ref(), &every_pane);
            let in_order: Vec<SessionPaneRef> = layout
                .as_ref()
                .map(|layout| layout.leaves().into_iter().copied().collect())
                .unwrap_or_default();
            let index_of: HashMap<SessionPaneRef, usize> =
                in_order.iter().enumerate().map(|(index, pane)| (*pane, index)).collect();
            let panes = in_order
                .iter()
                .map(|pane| match *pane {
                    SessionPaneRef::Tag(index) => {
                        let tag = &kit.tags[index];
                        json!({
                            "kind": "tag",
                            "key": tag.key,
                            "label": tag.label,
                            "group_tag": tag.group_tag,
                            "path": tag.path.as_ref().map(|path| path.display().to_string()),
                        })
                    }
                    SessionPaneRef::Folder(index) => {
                        let folder = &kit.folders[index];
                        json!({
                            "kind": "folder",
                            "path": folder.rel_path.to_string_lossy().replace('\\', "/"),
                            "label": folder.label,
                            "mode": browser_mode_str(folder.mode),
                        })
                    }
                    SessionPaneRef::BitmapLibrary => json!({ "kind": "bitmap_library" }),
                    SessionPaneRef::ModelLibrary => json!({ "kind": "model_library" }),
                })
                .collect::<Vec<_>>();
            let layout = layout
                .and_then(|layout| layout.filter_map(&mut |pane: &SessionPaneRef| index_of.get(pane).copied()))
                .map(|layout| layout.to_json());
            let selected = kit.selected.and_then(|pane| index_of.get(&pane).copied());
            let windows = kit.windows.iter().map(|window| json!({
                "index": window.index,
                "rect": window.rect,
                "front": window.front,
                "layout": window.layout.as_ref()
                    .and_then(|layout| layout.filter_map(&mut |pane: &SessionPaneRef| index_of.get(pane).copied()))
                    .map(|layout| layout.to_json()),
            })).collect::<Vec<_>>();
            json!({
                "source": {
                    "kind": kit.source_kind.as_str(),
                    "path": kit.source_path.display().to_string(),
                    "game": kit.game,
                    "profile_id": kit.profile_id,
                    "project_path": kit.project_path.as_ref().map(|path| path.display().to_string()),
                    "has_project": kit.has_project,
                    "has_stash": kit.has_stash,
                },
                "browser_mode": kit.browser_mode.map(browser_mode_str),
                "browser_sort": kit.browser_sort.map(browser_sort_str),
                "panes": panes,
                "layout": layout,
                "selected": selected,
                "windows": windows,
                "chimp_packages": kit.chimp_packages,
                "active_chimp_package": kit.active_chimp_package,
                // Which workspace the user was looking at. Written as a flag on
                // the kit rather than an index beside the list: the restore
                // prompt can drop kits, and an index would then point at
                // whichever one moved into that slot. Absent in sessions
                // written before this, which read back as "no kit was active"
                // and leave the restore picking as it used to.
                "active": kit.was_active,
            })
        })
        .collect::<Vec<_>>();
    json!({
        "version": 8,
        "kits": kits,
    })
}

pub(in crate::app) fn clear_last_session() {
    let _ = fs::remove_file(last_session_path());
}

/// What a restored session still has to put back once the kit's source loads:
/// tags and folders, undo histories, Chimp packages, the libraries, and tags
/// named on the command line.
#[derive(Default)]
pub(in crate::app) struct RestorePlan {
    /// Tags staged by a session restore, drained once this kit's source
    /// finishes loading. Held per kit rather than in one shared slot so
    /// several kits can restore concurrently and finish in any order.
    pub(in crate::app) pending_restore_tags: Vec<LastSessionTag>,
    pub(in crate::app) pending_restore_folders: Vec<LastSessionFolder>,
    /// How the staged panes were laid out, leaves indexing the two lists
    /// above, and the one that was selected: the restore opens them in this
    /// order, then puts back the splits and the front tabs.
    pub(in crate::app) pending_restore_layout: Option<SessionLayout<SessionPaneRef>>,
    pub(in crate::app) pending_restore_selected: Option<SessionPaneRef>,
    /// The windows the kit showed in, with its panes' layout in each (see
    /// [`LastSessionKit::windows`]); empty for one window.
    pub(in crate::app) pending_restore_windows: Vec<SessionKitWindow>,
    /// Undo/redo stacks a restored project brought back, by document key, held
    /// until the document they belong to exists. A restored tab is loaded
    /// asynchronously, so the history almost always arrives before the tag it
    /// applies to.
    pub(in crate::app) pending_history: HashMap<String, TagHistory>,
    /// Which project identity each staged trail above belongs to (`key` ->
    /// `identity`). Applying one has to tell the project its history is back in a
    /// live journal, or the adopted copy keeps being carried -- including rows the
    /// user discards later in the same session.
    pub(in crate::app) pending_history_identity: HashMap<String, String>,
    /// Chimp packages staged by session restore until the Unreal container
    /// world has mounted. Kept separate from tag restoration so Tags remains
    /// the initial surface.
    pub(in crate::app) pending_restore_chimp_packages: Vec<String>,
    pub(in crate::app) pending_restore_active_chimp_package: Option<String>,
    /// Whether session restore should reopen the Bitmap Library here, staged
    /// the same way and for the same reason as the Chimp packages: the tab can
    /// only be opened once this kit's source has finished loading.
    pub(in crate::app) pending_restore_bitmap_library: bool,
    /// Whether session restore should reopen the Model Library here, likewise.
    pub(in crate::app) pending_restore_model_library: bool,
    /// Loose tag paths requested on the command line, drained after this kit's
    /// editing-kit source finishes loading.
    pub(in crate::app) pending_launch_tags: Option<Vec<PathBuf>>,
}

/// The prompt asking which of the last session's windows to reopen.
/// Remembering the answer changes the preferences; reopening is
/// [`AppAction::RestoreSession`].
impl Dialog for LastOpenedWindowsPrompt {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        match render_last_opened_windows_prompt(cx.egui, Some(self)) {
            LastOpenedWindowsAction::None => true,
            LastOpenedWindowsAction::Cancel { remember } => {
                let skipped = self.skipped_recents(&cx.model.prefs, false);
                cx.edit_prefs(move |prefs| skipped.apply(prefs));
                if remember {
                    cx.edit_prefs(|prefs| prefs.session_restore = SessionRestore::Never);
                }
                false
            }
            LastOpenedWindowsAction::Restore { kits, remember } => {
                let skipped = self.skipped_recents(&cx.model.prefs, true);
                cx.edit_prefs(move |prefs| skipped.apply(prefs));
                if remember {
                    cx.edit_prefs(|prefs| prefs.session_restore = SessionRestore::Always);
                }
                cx.send(AppAction::RestoreSession(kits));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::test_kits::compat_json;
    use std::path::PathBuf;
    use std::path::Path;

    /// A group tag too large for a `u32` reads as absent, not as the low 32
    /// bits of the number on disk.
    #[test]
    fn an_out_of_range_group_tag_reads_as_absent() {
        let value = serde_json::json!({
            "source": { "kind": "loose_folder", "path": "/tags", "game": "halo3_mcc" },
            "tags": [
                { "key": "a", "group_tag": 0x1_6d6f_6465_u64 },
                { "key": "b", "group_tag": 0x6d6f_6465_u64 },
            ],
        });
        let kit = parse_session_kit(&value).expect("a kit");
        assert_eq!(kit.tags[0].group_tag, 0);
        assert_eq!(kit.tags[1].group_tag, 0x6d6f_6465);
    }

    /// A restored source that is already open starts no load, so it must not
    /// be waited for: the kit the session named takes the focus at once.
    #[test]
    fn restoring_a_source_that_is_already_open_focuses_it_without_waiting() {
        use crate::app::loose_fixture::*;
        let kit = LooseKit::new("restore-already-open", "halo3_mcc");
        kit.write_mcc("objects/crate", "model", |_| {});
        let mut app = app();
        kit.install(&mut app);
        let open = app.model.active;
        let Some(TagSource::LooseFolder { root, .. }) =
            app.model.kits[open].source.as_ref().map(|source| source.source.clone())
        else {
            panic!("a loose kit");
        };
        app.model.kits[open].requested_path = Some(root.clone());
        app.add_kit();
        assert_ne!(app.model.active, open);

        app.begin_last_session_restore(
            vec![RestoreKit {
                was_active: true,
                ..LastSessionKit::new(LastSessionSourceKind::LooseFolder, root)
            }],
            &ctx(),
        );

        assert!(app.shell.restoring_kits.is_empty(), "nothing is loading");
        assert_eq!(app.shell.restored_active_kit, None);
        assert_eq!(app.model.active, open);
    }

    /// A snapshot taken while a restored kit is still loading would drop that
    /// workspace from the session file, so none is taken.
    #[test]
    fn no_session_is_snapshotted_while_a_kit_is_still_loading() {
        use crate::app::loose_fixture::*;
        let kit = LooseKit::new("session-while-loading", "halo3_mcc");
        kit.write_mcc("objects/crate", "model", |_| {});
        let mut app = app();
        kit.install(&mut app);
        assert!(app.current_session_state().is_some(), "the loaded kit alone is recorded");
        app.add_kit();
        let loading = app.model.active;
        app.model.kits[loading].requested_path = Some(PathBuf::from("still-mounting"));
        assert!(app.current_session_state().is_none());
        app.model.kits[loading].requested_path = None;
        assert!(app.current_session_state().is_some());
    }

    #[test]
    fn skipped_restore_tags_enter_recents_once_without_recording_restored_or_missing_tags() {
        use crate::app::loose_fixture::*;
        let kit = LooseKit::new("recents-skipped-session", "halo3_mcc");
        for name in ["skipped", "restored", "missing", "newer"] {
            kit.write_mcc(&format!("objects/{name}"), "model", |_| {});
        }
        let mut app = app();
        kit.install(&mut app);
        for name in ["skipped", "restored", "missing"] { kit.open(&mut app, &format!("objects/{name}.model")); }
        let session = app.current_session_state().unwrap();
        fs::remove_file(kit.path("objects/missing.model")).unwrap();
        let mut prompt = LastOpenedWindowsPrompt::from_session(session, &[], &[]).unwrap();
        prompt.recents_token = Some("snapshot-one".to_owned());
        prompt.kits[0].entries[0].checked = false;
        let mut prefs = GuiPrefs::default();
        prompt.skipped_recents(&prefs, true).apply(&mut prefs);
        assert_eq!(prefs.editing_kit_recents[0].tags, vec![PathBuf::from("objects/skipped.model")]);
        prefs.remember_closed_tags(&kit.root, vec![PathBuf::from("objects/newer.model")]);
        prompt.skipped_recents(&prefs, true).apply(&mut prefs);
        assert_eq!(prefs.editing_kit_recents[0].tags[0], Path::new("objects/newer.model"), "the same saved session must not reorder newer history");
        prompt.recents_token = Some("snapshot-two".to_owned());
        prompt.kits[0].checked = false;
        prompt.skipped_recents(&prefs, true).apply(&mut prefs);
        assert_eq!(&prefs.editing_kit_recents[0].tags[..2], [PathBuf::from("objects/skipped.model"), PathBuf::from("objects/restored.model")]);
        prompt.recents_token = Some("snapshot-three".to_owned());
        prompt.kits[0].checked = true;
        prompt.kits[0].entries[0].checked = true;
        prompt.skipped_recents(&prefs, false).apply(&mut prefs);
        assert_eq!(prefs.recents_handled_session.as_deref(), Some("snapshot-three"), "Close All and Start fresh ignore checked states");
    }

    /// A restore's focus is honoured once none are left in flight, so it does
    /// not depend on which source finishes first: a loose folder racing a
    /// container set has no stable winner. Quitting with Halo 3 focused once
    /// came back to Campaign Evolved this way.
    #[test]
    fn the_focus_waits_for_every_restored_kit_to_land() {
        let (halo3, evolved) = (KitId(1), KitId(2));
        let mut restoring = HashSet::from([halo3, evolved]);
        let mut active = Some(halo3);

        assert_eq!(
            focus_after_restore(&mut restoring, &mut active, evolved),
            None,
            "one kit is still loading, so the focus is not settled yet"
        );
        assert_eq!(
            focus_after_restore(&mut restoring, &mut active, halo3),
            Some(halo3),
            "the last landing hands the focus to the kit the session named"
        );
        assert_eq!(active, None, "and it is honoured only once");
    }

    /// Load order must not change the answer.
    #[test]
    fn the_focused_kit_wins_whichever_lands_first() {
        let (halo3, evolved) = (KitId(1), KitId(2));
        for order in [[halo3, evolved], [evolved, halo3]] {
            let mut restoring = HashSet::from([halo3, evolved]);
            let mut active = Some(halo3);
            let settled: Vec<_> = order
                .into_iter()
                .filter_map(|kit| focus_after_restore(&mut restoring, &mut active, kit))
                .collect();
            assert_eq!(
                settled,
                [halo3],
                "landing order {order:?} changed the focus"
            );
        }
    }

    /// A session written before the focused kit was recorded names none, and a
    /// load that was never part of a restore must not disturb anything.
    #[test]
    fn nothing_is_claimed_without_a_named_kit_or_a_restore() {
        let halo3 = KitId(1);
        let mut restoring = HashSet::from([halo3]);
        let mut active = None;
        assert_eq!(
            focus_after_restore(&mut restoring, &mut active, halo3),
            None
        );

        let mut restoring = HashSet::new();
        let mut active = Some(halo3);
        assert_eq!(
            focus_after_restore(&mut restoring, &mut active, KitId(9)),
            None,
            "an ordinary load is not a restore landing"
        );
        assert_eq!(active, Some(halo3), "and leaves the pending focus alone");
    }

    /// A saved key spelled differently from the scanned one (an older
    /// session's mixed separators) still restores, and to the source's own key.
    #[test]
    fn restored_loose_tag_uses_the_current_sources_key() {
        use crate::app::loose_fixture::*;
        let kit = LooseKit::new("restore-stale-key", "halo3_mcc");
        let path = kit.write_mcc("objects/characters/brute", "model", |_| {});
        let mut app = app();
        kit.install(&mut app);
        let current = kit.key("objects/characters/brute.model");
        // The current key with the other separator within its tag path, so
        // the two differ whichever way the platform spells it.
        let (head, tail) = current.split_at(current.rfind("objects").expect("the tag path"));
        let flipped: String = tail.chars().map(|c| match c { '/' => '\\', '\\' => '/', c => c }).collect();
        let stale = format!("{head}{flipped}");
        assert_ne!(stale, current, "the saved key must differ for this to test anything");

        let generation = app.model.kits[0].generation;
        let restored = app.restored_tag_entry_key(&LastSessionTag {
            key: stale,
            label: "objects/characters/brute.model - model".to_owned(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            path: Some(path),
        });

        assert_eq!(restored.as_deref(), Some(current.as_str()));
        assert_eq!(app.model.kits[0].generation, generation, "restoring an existing entry changes no catalog");

        app.select_entry_in(0, restored.unwrap(), &ctx());
        pump_until(&mut app, "the restored document", |app| app.model.kits[0].parsed_tags.contains_key(&current));
        let kit = &app.model.kits[0];
        let entry = kit.entry_for_key(&current).unwrap();
        let saved = read_entry_handle(&kit.source.as_ref().unwrap().source, entry).unwrap();
        assert!(Arc::ptr_eq(&kit.parsed_tags[&current].share().0, &saved.tag));
    }

    #[test]
    fn last_opened_workspace_heading_prefers_the_named_project() {
        let source = PathBuf::from("Games").join("Halo Infinite");
        let project = PathBuf::from("Baboon Projects").join("Campaign Overhaul.baboon");

        assert_eq!(
            super::last_opened_workspace_heading(
                None,
                Some("halo_infinite"),
                &source,
                Some(&project)
            ),
            (
                "Campaign Overhaul".to_owned(),
                Some(project.display().to_string())
            )
        );
    }

    #[test]
    fn last_opened_workspace_heading_keeps_the_source_fallback() {
        let source = Path::new(r"C:\Editing Kits\Custom Kit");

        assert_eq!(
            super::last_opened_workspace_heading(None, None, source, None),
            (source.display().to_string(), None)
        );
    }

    #[test]
    fn last_opened_workspace_heading_prefers_the_custom_editing_kit_profile() {
        let source = Path::new(r"C:\Editing Kits\H2EK");

        assert_eq!(
            super::last_opened_workspace_heading(
                Some(("Halo 2 Rebalance", source)),
                Some("halo2_mcc"),
                source,
                None
            ),
            (
                "Halo 2 Rebalance".to_owned(),
                Some(source.display().to_string())
            )
        );
    }

    fn restore_test_prompt(folder_count: usize) -> LastOpenedWindowsPrompt {
        LastOpenedWindowsPrompt::from_session(
            LastSessionState {
                kits: vec![LastSessionKit {
                    source_kind: LastSessionSourceKind::LooseFolder,
                    source_path: std::env::temp_dir(),
                    game: None,
                    profile_id: None,
                    project_path: None,
                    has_project: false,
                    has_stash: false,
                    browser_mode: None,
                    browser_sort: None,
                    tags: Vec::new(),
                    folders: (0..folder_count)
                        .map(|index| LastSessionFolder {
                            mode: BrowserMode::Flat,
                            rel_path: PathBuf::from(format!(
                                "objects/characters/brute/folder{index}"
                            )),
                            label: format!("folder{index}"),
                        })
                        .collect(),
                    chimp_packages: Vec::new(),
                    active_chimp_package: None,
                    bitmap_library_open: false,
                    model_library_open: false,
                    was_active: false,
                    layout: None,
                    selected: None,
                    windows: Vec::new(),
                }],
            },
            &[],
            &[],
        )
        .unwrap()
    }

    #[test]
    fn restore_dialog_hugs_contents_and_stays_stable_during_width_resizing() {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        ctx.set_global_style(foundation_style());
        let mut prompt = restore_test_prompt(20);
        let frame = |prompt: &mut LastOpenedWindowsPrompt, events| {
            let _ = crate::app::run_ui_test(&ctx, 
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1200.0, 800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    super::render_last_opened_windows_prompt(ui.ctx(), Some(prompt));
                },
            );
            ctx.memory(|memory| {
                memory
                    .area_rect(egui::Id::unique("last_opened_windows"))
                    .unwrap()
            })
        };
        for _ in 0..5 {
            frame(&mut prompt, Vec::new());
        }
        let initial = frame(&mut prompt, Vec::new());
        assert!(
            initial.height() < 700.0,
            "long lists must be capped and scroll"
        );
        let pointer = |pos, pressed| crate::app::loose_fixture::primary(pos, pressed);
        for direction in [1.0, -1.0] {
            let before = frame(&mut prompt, Vec::new());
            let edge = egui::pos2(before.right() - 1.0, before.center().y);
            frame(
                &mut prompt,
                vec![egui::Event::PointerMoved(edge), pointer(edge, true)],
            );
            for step in 1..=40 {
                let pos = edge + egui::vec2(direction * step as f32 * 2.0, 0.0);
                let during = frame(&mut prompt, vec![egui::Event::PointerMoved(pos)]);
                assert!(
                    (during.height() - initial.height()).abs() < 1.0,
                    "width drag changed height from {} to {}",
                    initial.height(),
                    during.height()
                );
            }
            let pos = edge + egui::vec2(direction * 80.0, 0.0);
            frame(&mut prompt, vec![pointer(pos, false)]);
            let after = frame(&mut prompt, Vec::new());
            assert!(
                (after.width() - before.width()).abs() > 20.0,
                "the test must actually change the width"
            );
            for _ in 0..10 {
                assert!((frame(&mut prompt, Vec::new()).height() - initial.height()).abs() < 1.0);
            }
        }
        prompt.kits[0].folder_entries.truncate(2);
        for _ in 0..5 {
            frame(&mut prompt, Vec::new());
        }
        let short = frame(&mut prompt, Vec::new());
        assert!(
            short.height() < 270.0,
            "short lists must hug all rows: {short:?}"
        );
        assert!(initial.height() - short.height() > 300.0);
    }

    #[test]
    fn restore_footer_fill_reaches_window_edges_without_content_clipping() {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        ctx.set_global_style(foundation_style());
        ctx.set_visuals(foundation_visuals());
        let mut prompt = restore_test_prompt(2);
        let mut output = None;
        for _ in 0..6 {
            output = Some(crate::app::run_ui_test(&ctx, egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO, Vec2::new(1200.0, 800.0),
                )),
                ..Default::default()
            }, |ui| {
                super::render_last_opened_windows_prompt(ui.ctx(), Some(&mut prompt));
            }));
        }
        let window = ctx.memory(|memory| {
            memory.area_rect(egui::Id::unique("last_opened_windows")).unwrap()
        });
        let output = output.unwrap();
        let (clip, footer) = output.shapes.iter().find_map(|clipped| {
            match &clipped.shape {
                egui::Shape::Rect(rect) if rect.corner_radius.nw == 0
                    && rect.corner_radius.ne == 0 && rect.corner_radius.sw > 0
                    && rect.corner_radius.se > 0 => Some((clipped.clip_rect, rect)),
                _ => None,
            }
        }).expect("footer background with rounded bottom corners");
        assert!((footer.rect.left() - window.left()).abs() < 1.0);
        assert!((footer.rect.right() - window.right()).abs() < 1.0);
        assert!((footer.rect.bottom() - window.bottom()).abs() < 1.0);
        assert!(clip.contains_rect(footer.rect), "the content clip must not inset the footer fill");
    }

    #[test]
    fn restore_workspace_heading_centers_both_lines_with_padding() {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        ctx.set_global_style(foundation_style());
        let mut prompt = restore_test_prompt(0);
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.scope(|ui| {
                    let (row, text) = super::restore_workspace_row(ui, &mut prompt.kits[0]);
                    assert!((row.center().y - text.center().y).abs() < 0.01);
                    assert!(text.top() - row.top() >= 6.0);
                    assert!(row.bottom() - text.bottom() >= 6.0);
                    assert!(
                        ui.min_rect().bottom() <= row.bottom() + 1.0,
                        "heading widgets must not extend the allocated row"
                    );
                });
            });
        });
    }

    /// A version-1 file predates multiple kits. It must still restore, as one
    /// kit — silently dropping it would lose the user's open tags on upgrade.
    #[test]
    fn version_1_sessions_upgrade_to_a_single_kit() {
        let value = serde_json::json!({
            "version": 1,
            "source": { "kind": "loose_folder", "path": "/tags", "game": "halo3_mcc" },
            "tags": [{ "key": "file:/tags/a.weapon", "label": "a", "group_tag": 1, "path": null }],
        });
        let session = parse_last_session(&value).expect("v1 session parses");
        assert_eq!(session.kits.len(), 1);
        assert_eq!(session.kits[0].game.as_deref(), Some("halo3_mcc"));
        assert_eq!(session.kits[0].tags.len(), 1);
    }

    #[test]
    fn version_3_sessions_restore_every_kit() {
        let value = serde_json::json!({
            "version": 3,
            "kits": [
                {
                    "source": { "kind": "loose_folder", "path": "/h3", "game": "halo3_mcc" },
                    "tags": [{ "key": "file:/h3/a.weapon", "label": "a", "group_tag": 1 }],
                },
                {
                    "source": { "kind": "loose_folder", "path": "/reach", "game": "haloreach_mcc" },
                    "tags": [{ "key": "file:/reach/b.weapon", "label": "b", "group_tag": 1 }],
                },
            ],
        });
        let session = parse_last_session(&value).expect("v3 session parses");
        assert_eq!(session.kits.len(), 2);
        assert_eq!(session.kits[1].game.as_deref(), Some("haloreach_mcc"));
        assert_eq!(session.kits[1].tags[0].key, "file:/reach/b.weapon");
    }

    #[test]
    fn custom_profile_identity_survives_session_round_trip() {
        let mut custom = kit("/custom-reach", Some(BrowserMode::Folders));
        custom.game = Some("haloreach_mcc".to_owned());
        custom.profile_id = Some("11111111-1111-4111-8111-111111111111".to_owned());
        let restored = parse_last_session(&session_value(&LastSessionState { kits: vec![custom] }))
            .expect("custom profile session parses");
        assert_eq!(
            restored.kits[0].profile_id.as_deref(),
            Some("11111111-1111-4111-8111-111111111111")
        );
        assert_eq!(restored.kits[0].game.as_deref(), Some("haloreach_mcc"));
    }

    /// A source-only kit remains part of the session even without open tags,
    /// while a session left with no kits at all is still no session.
    #[test]
    fn source_only_kits_are_retained_for_restore() {
        let value = serde_json::json!({
            "version": 3,
            "kits": [
                { "source": { "kind": "loose_folder", "path": "/h3" }, "tags": [] },
                {
                    "source": { "kind": "loose_folder", "path": "/reach" },
                    "tags": [{ "key": "file:/reach/b.weapon", "label": "b", "group_tag": 1 }],
                },
            ],
        });
        let session = parse_last_session(&value).expect("session parses");
        assert_eq!(session.kits.len(), 2);
        assert_eq!(session.kits[0].source_path, PathBuf::from("/h3"));
        assert_eq!(session.kits[0].tags.len(), 0);
        assert_eq!(session.kits[1].source_path, PathBuf::from("/reach"));

        let empty = serde_json::json!({ "version": 3, "kits": [] });
        assert!(parse_last_session(&empty).is_none());
    }

    #[test]
    fn two_source_only_workspaces_keep_their_order_and_identity() {
        let mut campaign = kit("/campaign-evolved", None);
        campaign.tags.clear();
        let mut reach = kit("/reach", None);
        reach.tags.clear();

        let restored = parse_last_session(&session_value(&LastSessionState {
            kits: vec![campaign, reach],
        }))
        .expect("two source-only workspaces parse");

        assert_eq!(
            restored
                .kits
                .iter()
                .map(|kit| kit.source_path.clone())
                .collect::<Vec<_>>(),
            [PathBuf::from("/campaign-evolved"), PathBuf::from("/reach")]
        );
    }

    #[test]
    fn unknown_versions_are_ignored() {
        // A well-formed kit, so only the version can refuse it: an empty kit
        // list is refused on its own.
        let kits = serde_json::json!([{ "source": { "kind": "loose_folder", "path": "/h3" }, "tags": [] }]);
        let known = serde_json::json!({ "version": 6, "kits": kits });
        assert!(parse_last_session(&known).is_some(), "the kit itself must parse");
        let value = serde_json::json!({ "version": 99, "kits": kits });
        assert!(parse_last_session(&value).is_none());
    }

    fn kit(path: &str, mode: Option<BrowserMode>) -> LastSessionKit {
        LastSessionKit {
            source_kind: LastSessionSourceKind::LooseFolder,
            source_path: PathBuf::from(path),
            game: None,
            profile_id: None,
            project_path: None,
            has_project: false,
            has_stash: false,
            browser_mode: mode,
            browser_sort: Some(BrowserSort::Name),
            tags: vec![LastSessionTag {
                key: format!("file:{path}/a.weapon"),
                label: "a".to_owned(),
                group_tag: 1,
                path: None,
            }],
            folders: Vec::new(),
            chimp_packages: Vec::new(),
            active_chimp_package: None,
            bitmap_library_open: false,
            model_library_open: false,
            was_active: false,
            layout: None,
            selected: None,
            windows: Vec::new(),
        }
    }

    #[test]
    fn unchecked_workspaces_are_excluded_without_losing_their_pane_choices() {
        let root = std::env::temp_dir().display().to_string();
        let mut prompt = LastOpenedWindowsPrompt::from_session(
            LastSessionState {
                kits: vec![kit(&root, None), kit(&root, None)],
            },
            &[],
            &[],
        )
        .unwrap();
        prompt.kits[0].saved.bitmap_library_open = true;
        prompt.kits[0].checked = false;
        assert_eq!(prompt.checked_kits().len(), 1);
        assert!(prompt.kits[0].entries[0].checked);
        prompt.kits[1].checked = false;
        assert!(prompt.checked_kits().is_empty());
        assert!(!prompt.has_reopenable_kits());
        prompt.kits[0].checked = true;
        assert_eq!(prompt.checked_kits()[0].tags.len(), 1);
        assert!(prompt.checked_kits()[0].bitmap_library_open);
        // A selected workspace can still reopen with all its panes unchecked.
        prompt.kits[0].entries[0].checked = false;
        assert_eq!(prompt.checked_kits().len(), 1);
        assert!(prompt.checked_kits()[0].tags.is_empty());
        prompt.kits[0].source_available = false;
        assert!(prompt.checked_kits().is_empty());
    }

    /// Two kits' folder panes over two windows, the second window holding
    /// the first kit's second folder and the second kit, in front.
    fn two_window_session(source_path: &Path) -> LastSessionState {
        let folder = |name: &str| LastSessionFolder {
            mode: BrowserMode::Flat,
            rel_path: PathBuf::from(format!("objects/{name}")),
            label: name.to_owned(),
        };
        let one = |pane| SessionLayout::complete(None, &[pane]);
        let mut first = kit(&source_path.display().to_string(), Some(BrowserMode::Folders));
        first.tags.clear();
        first.folders = vec![folder("a"), folder("b")];
        first.layout = SessionLayout::complete(None, &[SessionPaneRef::Folder(0), SessionPaneRef::Folder(1)]);
        first.windows = vec![
            SessionKitWindow { index: 0, rect: Some([0.0, 0.0, 800.0, 600.0]), front: true, layout: one(SessionPaneRef::Folder(0)) },
            SessionKitWindow { index: 1, rect: Some([900.0, 40.0, 700.0, 500.0]), front: false, layout: one(SessionPaneRef::Folder(1)) },
        ];
        let mut second = kit(&source_path.display().to_string(), Some(BrowserMode::Folders));
        second.tags.clear();
        second.windows = vec![SessionKitWindow { index: 1, rect: Some([900.0, 40.0, 700.0, 500.0]), front: true, layout: None }];
        LastSessionState { kits: vec![first, second] }
    }

    /// Where each kit showed, where those windows were, which kit was in front
    /// and each window's panes come back as they were written.
    #[test]
    fn windows_round_trip_with_each_kits_panes() {
        let base = crate::core::test_kits::unique_temp_dir("session-windows");
        let state = two_window_session(&base.join("tags"));
        let value = session_value(&state);
        assert_eq!(value["version"], 8);
        let restored = parse_last_session(&value).expect("parses");
        assert_eq!(restored.kits[0].windows, state.kits[0].windows);
        assert_eq!(restored.kits[1].windows, state.kits[1].windows);
    }

    /// A session from before windows reads as one window: no kit names any.
    #[test]
    fn a_session_before_windows_restores_into_one_window() {
        let base = crate::core::test_kits::unique_temp_dir("session-windows-v7");
        let mut value = session_value(&two_window_session(&base.join("tags")));
        value["version"] = 7.into();
        for kit in value["kits"].as_array_mut().unwrap() {
            kit.as_object_mut().unwrap().remove("windows");
        }
        let restored = parse_last_session(&value).expect("parses");
        assert!(restored.kits.iter().all(|kit| kit.windows.is_empty()));
    }

    /// Unticking a pane in the restore prompt renumbers each window's layout
    /// as it does the kit's, so the windows still name the panes that go.
    #[test]
    fn the_restore_prompt_renumbers_each_windows_panes() {
        let base = crate::core::test_kits::unique_temp_dir("session-windows-prompt");
        let source_path = base.join("tags");
        for name in ["a", "b"] {
            std::fs::create_dir_all(source_path.join("objects").join(name)).unwrap();
        }
        let mut state = two_window_session(&source_path);
        state.kits.truncate(1);
        let mut prompt = LastOpenedWindowsPrompt::from_session(state, &[], &[]).unwrap();
        prompt.kits[0].folder_entries[0].checked = false;

        let kits = prompt.checked_kits();

        let windows = &kits[0].windows;
        assert_eq!(windows[0].layout, None, "the first window's only pane was unticked");
        assert_eq!(
            windows[1].layout.as_ref().map(|layout| layout.leaves().into_iter().copied().collect::<Vec<_>>()),
            Some(vec![SessionPaneRef::Folder(0)]),
            "the second folder is now the first in the list"
        );
        assert_eq!(windows[1].rect, Some([900.0, 40.0, 700.0, 500.0]));
    }

    #[test]
    fn folder_windows_round_trip_and_can_be_unchecked_for_restore() {
        // The prompt offers a folder pane only while its folder exists.
        let base = crate::core::test_kits::unique_temp_dir("restore-prompt-round-trip");
        let source_path = base.join("tags");
        std::fs::create_dir_all(source_path.join("objects/characters/brute")).unwrap();
        let mut saved = kit(
            &source_path.display().to_string(),
            Some(BrowserMode::Folders),
        );
        saved.tags.clear();
        saved.folders.push(LastSessionFolder {
            mode: BrowserMode::Flat,
            rel_path: PathBuf::from(r"objects\characters\brute"),
            label: "brute".to_owned(),
        });

        let value = session_value(&LastSessionState { kits: vec![saved] });
        assert_eq!(value["version"], 8);
        assert_eq!(value["kits"][0]["panes"][0]["kind"], "folder");
        assert_eq!(
            value["kits"][0]["panes"][0]["path"],
            "objects/characters/brute"
        );

        let restored = parse_last_session(&value).expect("folder session parses");
        assert_eq!(restored.kits[0].folders.len(), 1);
        assert_eq!(restored.kits[0].folders[0].mode,BrowserMode::Flat);
        assert_eq!(restored.kits[0].folders[0].label, "brute");

        let mut prompt =
            LastOpenedWindowsPrompt::from_session(restored, &[], &[]).expect("restore prompt exists");
        assert!(prompt.kits[0].folder_entries[0].checked);
        assert_eq!(prompt.checked_kits()[0].folders.len(), 1);
        prompt.kits[0].folder_entries[0].checked = false;
        assert!(prompt.checked_kits()[0].folders.is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn restore_prompt_resolves_the_current_custom_project_name_and_root() {
        let root = std::env::temp_dir();
        let mut saved = kit(&root.display().to_string(), Some(BrowserMode::Folders));
        saved.profile_id = Some("custom-h2-project".to_owned());
        let profile = CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: false,
            git_tracked: false,
            id: "custom-h2-project".to_owned(),
            name: "Halo 2 Rebalance".to_owned(),
            game: GameId::Halo2,
            root: root.clone(),
            icon: None,
            tags_folder: None,
            data_folder: None,
        };

        let prompt = LastOpenedWindowsPrompt::from_session(
            LastSessionState { kits: vec![saved] },
            &[profile],
            &[],
        )
        .expect("restore prompt exists");

        assert_eq!(
            prompt.kits[0].profile_name.as_deref(),
            Some("Halo 2 Rebalance")
        );
        assert_eq!(prompt.kits[0].profile_root.as_deref(), Some(root.as_path()));
    }

    #[test]
    fn sessions_from_before_folder_windows_restore_with_none() {
        let value = serde_json::json!({
            "version": 5,
            "kits": [{
                "source": { "kind": "loose_folder", "path": "/h3" },
                "tags": [],
            }],
        });
        let restored = parse_last_session(&value).expect("version 5 session parses");
        assert!(restored.kits[0].folders.is_empty());
    }

    #[test]
    fn chimp_packages_round_trip_and_keep_an_otherwise_empty_kit() {
        let session = LastSessionState {
            kits: vec![LastSessionKit {
                source_kind: LastSessionSourceKind::IoStoreContainerSet,
                source_path: PathBuf::from("C:/game"),
                game: Some("campaignevolved".to_owned()),
                profile_id: None,
                project_path: None,
                has_project: false,
                has_stash: false,
                browser_mode: Some(BrowserMode::Folders),
                browser_sort: Some(BrowserSort::Name),
                tags: Vec::new(),
                folders: Vec::new(),
                chimp_packages: vec!["/Game/Vehicles/Warthog".to_owned()],
                active_chimp_package: Some("/Game/Vehicles/Warthog".to_owned()),
                bitmap_library_open: false,
                model_library_open: false,
                was_active: true,
                layout: None,
                selected: None,
                windows: Vec::new(),
            }],
        };
        let value = session_value(&session);
        assert_eq!(value["version"], 8);
        let restored = parse_last_session(&value).expect("session parses");
        assert_eq!(restored.kits.len(), 1);
        assert_eq!(restored.kits[0].chimp_packages, ["/Game/Vehicles/Warthog"]);
        assert_eq!(
            restored.kits[0].active_chimp_package.as_deref(),
            Some("/Game/Vehicles/Warthog")
        );
    }

    /// The Bitmap Library comes back open, and a workspace that had *only* the
    /// library open still survives the round trip.
    ///
    /// It cannot ride in `tags`: its pane key resolves to no entry, so the tag
    /// loop drops it on the way out. A kit with no tags and no Chimp packages is
    /// the case that would silently lose it.
    #[test]
    fn the_bitmap_library_round_trips_on_a_kit_with_nothing_else_open() {
        let mut only_library = kit("C:/halo3", Some(BrowserMode::Folders));
        only_library.tags = Vec::new();
        only_library.bitmap_library_open = true;
        let session = LastSessionState {
            kits: vec![only_library, kit("C:/reach", Some(BrowserMode::Groups))],
        };

        let restored = parse_last_session(&session_value(&session)).expect("session parses");

        assert_eq!(
            restored.kits.len(),
            2,
            "an empty workspace is still a workspace"
        );
        assert!(restored.kits[0].bitmap_library_open);
        assert!(
            !restored.kits[1].bitmap_library_open,
            "the flag belongs to its own kit, not to the session"
        );
    }

    /// The Model Library rides the same flag mechanism as the Bitmap Library,
    /// and each library's flag comes back independently.
    #[test]
    fn the_model_library_round_trips_independently_of_the_bitmap_library() {
        let mut only_models = kit("C:/halo3", Some(BrowserMode::Folders));
        only_models.tags = Vec::new();
        only_models.model_library_open = true;
        let session = LastSessionState {
            kits: vec![only_models],
        };

        let restored = parse_last_session(&session_value(&session)).expect("session parses");

        assert!(restored.kits[0].model_library_open);
        assert!(
            !restored.kits[0].bitmap_library_open,
            "one library's flag must not drag the other's along"
        );
    }

    /// Sessions written before the Bitmap Library existed carry no flag, and
    /// must read back as "it was not open" rather than failing to parse.
    #[test]
    fn a_session_without_the_bitmap_library_flag_still_loads() {
        // Exactly what a version-4 file looks like: the field never written.
        let value = serde_json::json!({
            "version": 4,
            "kits": [{
                "source": { "kind": "loose_folder", "path": "C:/halo3" },
                "tags": [{ "key": "file:C:/halo3/a.weapon", "label": "a", "group_tag": 1 }],
            }],
        });

        let restored = parse_last_session(&value).expect("an older session still parses");
        assert!(!restored.kits[0].bitmap_library_open);
        assert_eq!(restored.kits[0].tags.len(), 1, "its tags still come back");
    }

    /// Which workspace the user was looking at survives the round trip, and is
    /// carried on the kit rather than as an index beside the list — the restore
    /// prompt can drop kits, and an index would then name whichever one moved
    /// into that slot.
    #[test]
    fn the_focused_kit_is_remembered_and_travels_with_its_own_kit() {
        let mut halo3 = kit("C:/halo3", Some(BrowserMode::Folders));
        let mut evolved = kit("C:/evolved", Some(BrowserMode::Groups));
        evolved.source_kind = LastSessionSourceKind::IoStoreContainerSet;
        halo3.was_active = true;
        evolved.was_active = false;
        let session = LastSessionState {
            kits: vec![evolved, halo3],
        };

        let value = session_value(&session);
        let restored = parse_last_session(&value).expect("session parses");
        assert_eq!(restored.kits.len(), 2);
        assert!(
            !restored.kits[0].was_active,
            "the container kit was not focused"
        );
        assert!(restored.kits[1].was_active, "the Halo 3 kit was focused");
        // It is the kit that is marked, not a position: the flag follows its
        // own workspace when the list is filtered.
        let kept = restored
            .kits
            .into_iter()
            .filter(|kit| kit.source_kind == LastSessionSourceKind::LooseFolder)
            .collect::<Vec<_>>();
        assert_eq!(kept.len(), 1);
        assert!(kept[0].was_active);
    }

    /// A session written before the focused workspace was recorded has no
    /// `active` on any kit, and must still load rather than being rejected.
    #[test]
    fn a_session_without_a_focused_kit_still_loads() {
        let value = serde_json::json!({
            "version": 4,
            "kits": [{
                "source": { "kind": "loose_folder", "path": "C:/halo3" },
                "tags": [],
            }],
        });
        let restored = parse_last_session(&value).expect("session parses");
        assert_eq!(restored.kits.len(), 1);
        assert!(!restored.kits[0].was_active);
    }

    /// Each workspace keeps its own browser view, so a session holding a kit
    /// in Folders and one in Groups must bring both back as they were — not
    /// collapse them onto one setting.
    #[test]
    fn each_kit_restores_its_own_browser_view() {
        let session = LastSessionState {
            kits: vec![
                kit("/evolved", Some(BrowserMode::Folders)),
                kit("/reach", Some(BrowserMode::Groups)),
            ],
        };
        let restored = parse_last_session(&session_value(&session)).expect("round trip");
        assert_eq!(restored.kits[0].browser_mode, Some(BrowserMode::Folders));
        assert_eq!(restored.kits[1].browser_mode, Some(BrowserMode::Groups));
        assert_eq!(restored.kits[0].browser_sort, Some(BrowserSort::Name));
    }

    /// Sessions written before the view was saved carry none, which has to
    /// stay distinguishable from a saved Folders so the restore can fall back
    /// to the user's default instead of overriding it.
    #[test]
    fn sessions_without_a_saved_view_restore_none() {
        let value = serde_json::json!({
            "version": 3,
            "kits": [{
                "source": { "kind": "loose_folder", "path": "/h3" },
                "tags": [{ "key": "file:/h3/a.weapon", "label": "a", "group_tag": 1 }],
            }],
        });
        let session = parse_last_session(&value).expect("session parses");
        assert_eq!(session.kits[0].browser_mode, None);
        assert_eq!(session.kits[0].browser_sort, None);
    }

    /// A kit whose session is its project has no tags to save, so dropping the
    /// project path on write left nothing to restore it from.
    #[test]
    fn a_projects_path_survives_the_round_trip() {
        let mut project_kit = kit("/evolved", None);
        project_kit.project_path = Some(PathBuf::from("/evolved/work.baboon"));
        project_kit.has_project = true;
        project_kit.tags.clear();
        let session = LastSessionState {
            kits: vec![project_kit],
        };
        let restored = parse_last_session(&session_value(&session)).expect("round trip");
        assert_eq!(
            restored.kits[0].project_path,
            Some(PathBuf::from("/evolved/work.baboon"))
        );
        assert!(restored.kits[0].has_project);
    }

    /// A workspace whose only content is its stash records no project path — its
    /// edits live in the recovery file, which is found from the source root — so
    /// "carries a project" cannot be inferred from that path any more. Reading it
    /// that way would drop such a kit from the session entirely and lose the
    /// stash with it.
    #[test]
    fn a_stash_only_kit_survives_the_round_trip() {
        let mut stash_kit = kit("/evolved", None);
        stash_kit.has_project = true;
        stash_kit.tags.clear();
        let session = LastSessionState {
            kits: vec![stash_kit],
        };
        let restored = parse_last_session(&session_value(&session)).expect("round trip");
        assert_eq!(restored.kits[0].project_path, None);
        assert!(restored.kits[0].has_project);
    }

    /// Sessions written before the recovery file and the project file were
    /// separate recorded the recovery path as `project_path`, and set it for every
    /// workspace that had a project at all. That is what `has_project` now means,
    /// so its absence reads straight off the old field.
    #[test]
    fn a_legacy_sessions_recovery_path_still_restores_the_workspace() {
        let value = serde_json::json!({
            "version": 3,
            "kits": [{
                "source": {
                    "kind": "iostore_container_set",
                    "path": "/evolved",
                    "project_path": "/data/campaign_evolved_recovery-abc123.baboon",
                },
                "tags": [],
            }],
        });
        let session = parse_last_session(&value).expect("session parses");
        assert!(session.kits[0].has_project, "the kit is still restored");
    }

    #[test]
    fn last_session_v1_remains_compatible() {
        let session = parse_last_session(
            &serde_json::from_str::<Value>(
                r#"{
                "version": 1,
                "source": {
                    "kind": "loose_folder",
                    "path": "C:/tags",
                    "game": "haloreach"
                },
                "tags": [{
                    "key": "objects/test.weapon",
                    "label": "test",
                    "group_tag": 2003132784
                }]
            }"#,
            )
            .expect("valid json"),
        )
        .expect("version 1 session");
        // A single-source file loads as one kit.
        assert_eq!(session.kits.len(), 1);
        assert_eq!(
            session.kits[0].source_kind,
            LastSessionSourceKind::LooseFolder
        );
        assert_eq!(session.kits[0].project_path, None);
        assert_eq!(session.kits[0].tags.len(), 1);
    }

    #[test]
    fn project_pointer_survives_with_no_open_tabs() {
        let session = parse_last_session(
            &serde_json::from_str::<Value>(
                r#"{
                "version": 2,
                "source": {
                    "kind": "iostore_container_set",
                    "path": "C:/CampaignEvolved/Paks",
                    "game": "haloce_evolved",
                    "project_path": "C:/mods/recovery.baboon"
                },
                "tags": []
            }"#,
            )
            .expect("valid json"),
        )
        .expect("project-only session");
        assert_eq!(session.kits.len(), 1);
        assert_eq!(
            session.kits[0].source_kind,
            LastSessionSourceKind::IoStoreContainerSet
        );
        assert_eq!(
            session.kits[0].project_path,
            Some(PathBuf::from("C:/mods/recovery.baboon"))
        );
        assert!(session.kits[0].tags.is_empty());
    }

    // Every saved format Baboon reads, fed through the real readers from the
    // synthetic samples in `testdata/compat` (see its README; regenerate with
    // `gen_samples.py`). Old files must keep loading, files a newer build wrote
    // must not be destroyed by this one, and the cases a reader refuses are
    // pinned beside the ones it accepts, so a reader that accepted everything
    // would fail here too.

    #[test]
    fn compat_last_session_versions() {
        let v1 = parse_last_session(&compat_json("last_session/v1.json")).expect("v1");
        assert_eq!(v1.kits.len(), 1);
        assert!(v1.kits[0].tags[0].key.starts_with("file:C:\\"));
        assert!(v1.kits[0].tags[0].path.is_some());

        let v2 = parse_last_session(&compat_json("last_session/v2_single_source.json")).expect("v2 single");
        assert_eq!(
            v2.kits[0].source_kind,
            LastSessionSourceKind::IoStoreContainerSet
        );
        assert!(
            v2.kits[0].has_project,
            "has_project defaults to project_path.is_some()"
        );

        // The v2 shape 8f30d04 wrote ({version: 2, kits: [...]}) is not accepted.
        assert!(parse_last_session(&compat_json("last_session/v2_kits_8f30d04.json")).is_none());

        let v3 = parse_last_session(&compat_json("last_session/v3.json")).expect("v3");
        assert_eq!(v3.kits.len(), 3);
        assert_eq!(v3.kits[1].tags[1].key, "cache:rm:shaders\\default");
        assert_eq!(v3.kits[1].tags[1].group_tag, u32::from_be_bytes(*b"rm  "));
        assert!(v3.kits[2].has_project);

        let v4 = parse_last_session(&compat_json("last_session/v4.json")).expect("v4");
        assert!(v4.kits[0].was_active);
        assert_eq!(v4.kits[0].chimp_packages.len(), 2);
        assert_eq!(
            v4.kits[0].active_chimp_package.as_deref(),
            Some("/Game/Maps/a30/a30_Persistent")
        );

        let v5 = parse_last_session(&compat_json("last_session/v5.json")).expect("v5");
        assert!(v5.kits[0].bitmap_library_open && !v5.kits[0].model_library_open);

        let v6 = parse_last_session(&compat_json("last_session/v6.json")).expect("v6");
        assert_eq!(v6.kits.len(), 11);
        let keys: Vec<&str> = v6
            .kits
            .iter()
            .flat_map(|kit| kit.tags.iter().map(|tag| tag.key.as_str()))
            .collect();
        let tag_keys = compat_json("tag_keys.json");
        for (kind, expected) in tag_keys.as_object().unwrap() {
            assert!(
                keys.contains(&expected.as_str().unwrap()),
                "{kind} kept verbatim"
            );
        }
        assert_eq!(
            v6.kits[10].game.as_deref(),
            Some("halo5_mcc"),
            "an unknown game id passes through unvalidated"
        );
        assert_eq!(
            v6.kits[0].folders[1].rel_path,
            PathBuf::from("levels/solo/010_jungle")
        );

        // Written again and read back, every key survives and the version is current.
        let again = parse_last_session(&session_value(&v6)).expect("round trip");
        let keys_again: Vec<String> = again
            .kits
            .iter()
            .flat_map(|kit| kit.tags.iter().map(|tag| tag.key.clone()))
            .collect();
        assert_eq!(keys, keys_again);
        assert_eq!(session_value(&again)["version"], 8);

        assert!(parse_last_session(&compat_json("last_session/v99_unknown_version.json")).is_none());
    }


    fn restore_kit(kind: LastSessionSourceKind, path: PathBuf, profile_id: Option<&str>, was_active: bool) -> RestoreKit {
        RestoreKit {
            profile_id: profile_id.map(str::to_owned),
            was_active,
            ..LastSessionKit::new(kind, path)
        }
    }

    /// A focused kit whose load failed stays open but empty; bringing it to
    /// the front would hide the kits that did load.
    #[test]
    fn a_restored_kit_whose_load_failed_does_not_take_the_focus() {
        let mut app = Baboon::for_test();
        app.add_kit();
        let failed = app.model.kits[1].id;
        app.model.active = 0;
        app.shell.restoring_kits.insert(failed);
        app.shell.restored_active_kit = Some(failed);

        app.settle_restored_kit(failed);

        assert_eq!(app.model.active, 0, "the empty kit took the focus");
        assert_eq!(app.shell.restored_active_kit, None, "and the plan is spent");
    }

    /// A Campaign Evolved custom editing kit comes back as that kit, not as a
    /// bare install load that forgets its name, icon and id.
    #[test]
    fn a_restored_campaign_evolved_kit_keeps_its_custom_editing_kit() {
        let root = crate::core::test_kits::unique_temp_dir("restore-ce-profile");
        let paks = root.join("Content").join("Paks");
        std::fs::create_dir_all(&paks).unwrap();
        std::fs::write(paks.join("pakchunk0-Windows.utoc"), b"").unwrap();
        let mut app = Baboon::for_test();
        app.model.prefs.custom_editing_kit_profiles.push(CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: false,
            git_tracked: false,
            id: "ce-kit".to_owned(),
            name: "My Evolved".to_owned(),
            game: GameId::CampaignEvolved,
            root: root.clone(),
            icon: None,
            tags_folder: None,
            data_folder: None,
        });

        app.begin_last_session_restore(
            vec![restore_kit(LastSessionSourceKind::IoStoreContainerSet, paks, Some("ce-kit"), true)],
            &crate::app::loose_fixture::ctx(),
        );

        let profile = app.model.kits[app.model.active].profile.as_ref().map(|profile| profile.id.clone());
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(profile.as_deref(), Some("ce-kit"));
    }

    /// The prompt's stash line follows what was stashed, not whether the
    /// kit had a project: every Campaign Evolved load starts one.
    #[test]
    fn the_restore_prompt_mentions_a_stash_only_when_there_is_one() {
        let texts = |has_stash: bool| -> Vec<String> {
            let mut prompt = restore_test_prompt(0);
            prompt.kits[0].saved.has_stash = has_stash;
            let ctx = egui::Context::default();
            let mut texts = Vec::new();
            for _ in 0..3 {
                let output = crate::app::run_ui_test(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 800.0))),
                        ..Default::default()
                    },
                    |ui| {
                        super::render_last_opened_windows_prompt(ui.ctx(), Some(&mut prompt));
                    },
                );
                texts = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                        _ => None,
                    })
                    .collect();
            }
            texts
        };
        let line = "Unsaved changes stashed in this workspace";
        assert!(!texts(false).iter().any(|text| text == line), "a fresh project is not a stash");
        assert!(texts(true).iter().any(|text| text == line));
    }

    /// The stash flag survives the session file, and an older file without it
    /// reads as nothing stashed.
    #[test]
    fn the_stash_flag_round_trips_and_defaults_to_none() {
        let mut stashed = kit("/evolved", None);
        stashed.has_project = true;
        stashed.has_stash = true;
        let session = LastSessionState { kits: vec![stashed] };
        let mut value = session_value(&session);
        assert!(parse_last_session(&value).expect("round trip").kits[0].has_stash);
        value["kits"][0]["source"]
            .as_object_mut()
            .expect("a source object")
            .remove("has_stash");
        assert!(!parse_last_session(&value).expect("an older file").kits[0].has_stash);
    }

    /// A greyed-out row still shows its full path, and why it is greyed out,
    /// on hover: a disabled response shows only disabled-hover text.
    #[test]
    fn an_unavailable_restore_row_still_explains_itself_on_hover() {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        let mut checked = false;
        let mut texts = Vec::new();
        for frame in 0..6 {
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 200.0))),
                    time: Some(f64::from(frame) * 0.1),
                    events: vec![egui::Event::PointerMoved(egui::pos2(300.0 + frame as f32, 16.0))],
                    ..Default::default()
                },
                |ui| restore_path_row(ui, &mut checked, false, "objects\\gone.weapon", None, None, false),
            );
            texts = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect();
        }
        assert!(
            texts.iter().any(|text| text.contains("(unavailable)")),
            "no tooltip on the disabled row: {texts:?}"
        );
    }

    /// Quitting before the restore prompt is answered keeps the session it
    /// offers; once it is answered, a quit with nothing open clears it.
    #[test]
    fn quitting_with_the_restore_prompt_unanswered_keeps_the_session() {
        let _session = crate::app::loose_fixture::session_file_lock();
        let path = last_session_path();
        let saved = LastSessionState { kits: vec![kit("/h3", None)] };
        save_last_session(&saved).unwrap();
        let mut app = Baboon::for_test();
        app.dialogs.open(LastOpenedWindowsPrompt::from_session(saved, &[], &[]).expect("a prompt"));

        app.persist_session_on_exit();
        assert!(path.is_file(), "the unanswered session was deleted");

        app.dialogs.close::<LastOpenedWindowsPrompt>();
        app.persist_session_on_exit();
        assert!(!path.exists(), "an answered prompt and an empty app clear the session");
    }

    /// The restore prompt offers a saved folder pane only while its folder
    /// is still under the kit's tags root, as it offers a tag only while its
    /// file is there.
    #[test]
    fn the_restore_prompt_does_not_offer_a_folder_that_was_deleted() {
        let base = crate::core::test_kits::unique_temp_dir("restore-prompt-folders");
        let tags = base.join("tags");
        std::fs::create_dir_all(tags.join("objects")).unwrap();
        let mut saved = kit(&tags.display().to_string(), None);
        saved.folders = ["objects", "gone"]
            .into_iter()
            .map(|name| LastSessionFolder {
                mode: BrowserMode::Flat,
                rel_path: PathBuf::from(name),
                label: name.to_owned(),
            })
            .collect();
        let prompt = LastOpenedWindowsPrompt::from_session(LastSessionState { kits: vec![saved] }, &[], &[])
            .expect("a prompt");
        let _ = std::fs::remove_dir_all(&base);
        let offered: Vec<(&str, bool)> = prompt.kits[0]
            .folder_entries
            .iter()
            .map(|entry| (entry.folder.label.as_str(), entry.available))
            .collect();
        assert_eq!(offered, [("objects", true), ("gone", false)]);
    }

    /// A session whose sources could not be reached at launch survives a
    /// quit with nothing open; once something loads it is the session.
    #[test]
    fn an_unreachable_session_survives_a_quit_until_something_opens() {
        let _session = crate::app::loose_fixture::session_file_lock();
        let path = last_session_path();
        save_last_session(&LastSessionState { kits: vec![kit("/unplugged/h3", None)] }).unwrap();
        let mut app = Baboon::for_test();
        app.shell.unrestored_session_kept = true;

        app.persist_session_on_exit();
        assert!(path.is_file(), "the unreachable session was deleted");

        let fixture = crate::app::loose_fixture::LooseKit::new("unreachable-session", "halo3_mcc");
        fixture.install(&mut app);
        assert!(!app.shell.unrestored_session_kept, "a loaded source ends the keeping");
        let _ = std::fs::remove_file(&path);
    }

    /// A saved folder pane that no longer exists is skipped and reported, not
    /// reopened empty and counted as restored.
    /// The layout a format-7 session restores: a split of a tab group, a tag
    /// then a folder with the tag in front, beside a second tag.
    fn split_layout() -> SessionLayout<SessionPaneRef> {
        use crate::app::shell::session_layout::SessionSplit;
        SessionLayout::Split {
            dir: SessionSplit::Horizontal,
            children: vec![
                SessionLayout::Tabs {
                    children: vec![
                        SessionLayout::Pane(SessionPaneRef::Tag(0)),
                        SessionLayout::Pane(SessionPaneRef::Folder(0)),
                    ],
                    active: Some(0),
                },
                SessionLayout::Pane(SessionPaneRef::Tag(1)),
            ],
            shares: vec![2.0, 1.0],
        }
    }

    /// Tabs interleaved across tags and folders, a split and the selected
    /// tab survive the session file, which writes them as one ordered list.
    #[test]
    fn interleaved_tabs_splits_and_the_selected_tab_round_trip() {
        let mut saved = kit("C:/halo3", Some(BrowserMode::Folders));
        saved.tags.push(LastSessionTag {
            key: "file:C:/halo3/b.model".to_owned(),
            label: "b".to_owned(),
            group_tag: 2,
            path: None,
        });
        saved.folders.push(LastSessionFolder {
            mode: BrowserMode::Flat,
            rel_path: PathBuf::from("objects"),
            label: "objects".to_owned(),
        });
        saved.layout = Some(split_layout());
        saved.selected = Some(SessionPaneRef::Tag(1));

        let value = session_value(&LastSessionState { kits: vec![saved] });
        assert_eq!(value["version"], 8);
        let kinds: Vec<&str> = value["kits"][0]["panes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pane| pane["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["tag", "folder", "tag"], "in tab order, tags and folders mixed");
        assert_eq!(value["kits"][0]["selected"], 2);

        let restored = parse_last_session(&value).expect("session parses");
        let kit = &restored.kits[0];
        assert_eq!(kit.layout, Some(split_layout()));
        assert_eq!(kit.selected, Some(SessionPaneRef::Tag(1)));
        assert_eq!(kit.tags[1].key, "file:C:/halo3/b.model");
        assert_eq!(kit.folders[0].label, "objects");
    }

    /// A version-6 kit reads as one tab group in the order it used to
    /// restore in (libraries, folders, tags) with the last tab selected; the
    /// same file written again is version 7 and keeps that.
    #[test]
    fn a_version_6_kit_migrates_to_one_tab_group_in_the_old_order() {
        let value = serde_json::json!({
            "version": 6,
            "kits": [{
                "source": { "kind": "loose_folder", "path": "C:/halo3" },
                "tags": [{ "key": "a" }, { "key": "b" }],
                "folders": [{ "path": "objects" }],
                "bitmap_library": true,
            }],
        });
        let restored = parse_last_session(&value).expect("session parses");
        let order = [
            SessionPaneRef::BitmapLibrary,
            SessionPaneRef::Folder(0),
            SessionPaneRef::Tag(0),
            SessionPaneRef::Tag(1),
        ];
        assert_eq!(
            restored.kits[0].layout,
            Some(SessionLayout::Tabs {
                children: order.map(SessionLayout::Pane).to_vec(),
                active: Some(3),
            })
        );
        assert_eq!(restored.kits[0].selected, Some(SessionPaneRef::Tag(1)));
        let again = parse_last_session(&session_value(&restored)).expect("round trip");
        assert_eq!(again.kits[0].layout, restored.kits[0].layout);
        assert_eq!(again.kits[0].selected, restored.kits[0].selected);
    }

    /// Unchecking a pane in the prompt drops it from the layout, and the
    /// layout's leaves are renumbered to the panes that are restored.
    #[test]
    fn an_unchecked_pane_leaves_the_restored_layout() {
        let mut saved = kit("/tags", None);
        saved.tags.push(LastSessionTag { key: "b".to_owned(), label: "b".to_owned(), group_tag: 0, path: None });
        saved.folders.push(LastSessionFolder {
            mode: BrowserMode::Flat,
            rel_path: PathBuf::from("objects"),
            label: "objects".to_owned(),
        });
        saved.layout = Some(split_layout());
        saved.selected = Some(SessionPaneRef::Tag(1));
        let mut prompt = LastOpenedWindowsPrompt::from_session(LastSessionState { kits: vec![saved] }, &[], &[])
            .expect("a prompt");
        prompt.kits[0].checked = true;
        prompt.kits[0].source_available = true;
        for entry in &mut prompt.kits[0].entries {
            entry.available = true;
            entry.checked = true;
        }
        for entry in &mut prompt.kits[0].folder_entries {
            entry.available = true;
            entry.checked = true;
        }
        prompt.kits[0].entries[0].checked = false;

        let restore = prompt.checked_kits().remove(0);
        assert_eq!(restore.tags.len(), 1);
        assert_eq!(restore.tags[0].key, "b");
        assert_eq!(
            restore.layout,
            Some(SessionLayout::Split {
                dir: crate::app::shell::session_layout::SessionSplit::Horizontal,
                children: vec![
                    SessionLayout::Tabs { children: vec![SessionLayout::Pane(SessionPaneRef::Folder(0))], active: Some(0) },
                    SessionLayout::Pane(SessionPaneRef::Tag(0)),
                ],
                shares: vec![2.0, 1.0],
            })
        );
        assert_eq!(restore.selected, Some(SessionPaneRef::Tag(0)), "the selected tag, renumbered");
    }

    /// A restore opens the staged panes as they were laid out (the split,
    /// each group's order and front tab) and selects the tab that was
    /// selected; the next session save records the same layout.
    #[test]
    fn a_restore_puts_back_the_tab_order_splits_and_selected_tab() {
        use crate::app::loose_fixture::*;
        let fixture = LooseKit::new("restore-layout", "halo3_mcc");
        let first = fixture.write_mcc("objects/first", "model", |_| {});
        let second = fixture.write_mcc("objects/second", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let active = app.model.active;
        let first_key = fixture.key("objects/first.model");
        let second_key = fixture.key("objects/second.model");
        let staged_tag = |key: &str, path: PathBuf| LastSessionTag {
            key: key.to_owned(),
            label: key.to_owned(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            path: Some(path),
        };
        let plan = &mut app.model.kits[active].restore;
        plan.pending_restore_tags = vec![staged_tag(&first_key, first), staged_tag(&second_key, second)];
        plan.pending_restore_folders = vec![LastSessionFolder {
            mode: BrowserMode::Flat,
            rel_path: PathBuf::from("objects"),
            label: "objects".to_owned(),
        }];
        plan.pending_restore_layout = Some(split_layout());
        plan.pending_restore_selected = Some(SessionPaneRef::Tag(1));

        app.finish_pending_session_restore(active, &ctx());

        let folder_key = crate::app::browser::folder_pane_key(Path::new("objects"));
        let kit_id = app.model.kits[active].id;
        assert_eq!(
            SessionLayout::from_tree(app.views[kit_id].tag_trees.home_tree().unwrap()),
            Some(SessionLayout::Split {
                dir: crate::app::shell::session_layout::SessionSplit::Horizontal,
                children: vec![
                    SessionLayout::Tabs {
                        children: vec![SessionLayout::Pane(first_key), SessionLayout::Pane(folder_key)],
                        active: Some(0),
                    },
                    SessionLayout::Pane(second_key.clone()),
                ],
                shares: vec![2.0, 1.0],
            })
        );
        assert_eq!(app.model.kits[active].selected_key.as_deref(), Some(second_key.as_str()));

        let saved = app.session_kit_state(active).expect("the kit is recorded");
        assert_eq!(saved.layout, Some(split_layout()));
        assert_eq!(saved.selected, Some(SessionPaneRef::Tag(1)));
    }

    /// A restore for a kit that finished loading behind another reopens its
    /// panes in that kit and leaves the focus where the user put it. The
    /// restore used to act on the active kit, so a load landing in a
    /// background workspace was made active around it; the focused kit's
    /// untouched tree is the disagreeing case.
    #[test]
    fn a_background_kits_restore_opens_in_that_kit_and_keeps_the_focus() {
        use crate::app::loose_fixture::*;
        let fixture = LooseKit::new("restore-background", "halo3_mcc");
        let crate_path = fixture.write_mcc("objects/crate", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let restored = app.model.active;
        let crate_key = fixture.key("objects/crate.model");
        app.model.kits[restored].restore.pending_restore_tags = vec![LastSessionTag {
            key: crate_key.clone(),
            label: crate_key.clone(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            path: Some(crate_path),
        }];
        app.model.kits[restored].restore.pending_restore_folders = vec![LastSessionFolder {
            mode: BrowserMode::Flat,
            rel_path: PathBuf::from("objects"),
            label: "objects".to_owned(),
        }];
        app.model.kits[restored].restore.pending_restore_bitmap_library = true;
        let focused_id = KitId(app.model.kits[restored].id.0 + 1);
        app.push_kit(Kit::empty(focused_id, TagNameIndex::default()));
        let focused = app.model.kit_index(focused_id).expect("the second kit");
        app.model.active = focused;

        app.finish_pending_session_restore(restored, &ctx());

        assert_eq!(app.model.active, focused, "the restore moved the focus");
        assert!(app.views[focused_id].tag_trees.is_empty(), "the restore opened panes in the focused kit");
        assert_eq!(app.model.kits[restored].selected_key.as_deref(), Some(crate_key.as_str()));
        let open = app.views[app.model.kits[restored].id].tabs_from_tree();
        let folder_key = crate::app::browser::folder_pane_key(Path::new("objects"));
        for key in [crate_key.as_str(), folder_key.as_str(), BITMAP_LIBRARY_KEY] {
            assert!(open.iter().any(|open| open == key), "{key} did not reopen in its kit: {open:?}");
        }
    }

    #[test]
    fn a_restored_folder_that_was_deleted_is_counted_as_missing() {
        use crate::app::loose_fixture::*;
        let kit = LooseKit::new("restore-missing-folder", "halo3_mcc");
        kit.write_mcc("objects/crate", "model", |_| {});
        let mut app = app();
        kit.install(&mut app);
        let active = app.model.active;
        app.model.kits[active].restore.pending_restore_folders = ["objects", "gone"]
            .into_iter()
            .map(|name| LastSessionFolder {
                mode: BrowserMode::Flat,
                rel_path: PathBuf::from(name),
                label: name.to_owned(),
            })
            .collect();

        app.finish_pending_session_restore(active, &ctx());

        assert_eq!(app.model.status, "Restored 1 window(s); skipped 1 missing item(s)");
    }

    /// The focused flag reaches the restore through the product path: the
    /// prompt's `checked_kits` keeps it with its own kit when another is
    /// unchecked, and the restore remembers the kit that load reserved.
    #[test]
    fn the_focused_kit_flag_survives_the_prompt_and_reaches_the_restore() {
        let mut first = kit("/first", None);
        first.was_active = false;
        let mut focused = kit("/focused", None);
        focused.was_active = true;
        let mut prompt = LastOpenedWindowsPrompt::from_session(
            LastSessionState { kits: vec![first, focused] },
            &[],
            &[],
        )
        .expect("a prompt");
        for kit in &mut prompt.kits {
            kit.source_available = true;
            kit.checked = true;
        }
        prompt.kits[0].checked = false;
        let kept = prompt.checked_kits();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].source_path, PathBuf::from("/focused"));
        assert!(kept[0].was_active);

        use crate::app::loose_fixture::*;
        let one = LooseKit::new("restore-focus-one", "halo3_mcc");
        let two = LooseKit::new("restore-focus-two", "halo3_mcc");
        let mut app = app();
        app.begin_last_session_restore(
            vec![
                restore_kit(LastSessionSourceKind::LooseFolder, one.root.clone(), None, false),
                restore_kit(LastSessionSourceKind::LooseFolder, two.root.clone(), None, true),
            ],
            &ctx(),
        );
        assert_eq!(app.shell.restoring_kits.len(), 2, "both loads are awaited");
        let second = app.model.kits[app.model.active].id;
        assert_eq!(app.shell.restored_active_kit, Some(second));
        assert_ne!(app.model.kits[0].id, second, "the second load has its own kit");

        // Neither focused: nothing is claimed.
        let mut app = crate::app::loose_fixture::app();
        app.begin_last_session_restore(
            vec![
                restore_kit(LastSessionSourceKind::LooseFolder, one.root.clone(), None, false),
                restore_kit(LastSessionSourceKind::LooseFolder, two.root.clone(), None, false),
            ],
            &ctx(),
        );
        assert_eq!(app.shell.restored_active_kit, None);
    }
}
