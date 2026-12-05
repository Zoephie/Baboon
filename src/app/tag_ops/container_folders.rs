//! Folder creation for loose kits, and creating, renaming and retiring pending
//! folders a Campaign Evolved pak does not yet hold a tag in.
//! It owns the pending-folder workflow and its naming contract; the tree seeding
//! itself belongs to `crate::core::source`, and drawing belongs to the browser UI.

use super::*;
use crate::app::tag_ops::duplicate::validate_leaf_characters;

/// Normalise a folder's tag path to the form the pending set and the tree agree
/// on: no empty segments, no leading or trailing separator.
///
/// Casing is preserved. The browser's `display_path` is already lowercased for
/// container sources, but a loose source is not, and a set that disagreed with
/// the tree about case would seed a second sibling node beside the real folder.
pub(in crate::app) fn normalize_folder_rel(input: &str) -> String {
    tag_path::segments(input)
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>()
        .join("\\")
}

fn folder_key(rel: &str) -> String {
    rel.to_ascii_lowercase()
}

/// Split a `display_path` into its segments, dropping empties.
fn segments(path: &str) -> Vec<&str> {
    tag_path::segments(path).collect()
}

/// The folder names already directly inside `parent_rel`: those holding
/// tags, and pending ones the user made that are still empty.
///
/// Tags sitting directly in the parent are not counted. A tag leaf always
/// carries its group extension, a dot no folder name may hold, so it can
/// never equal a valid folder name. Nor does a stem clash (the folder
/// `warthog` beside `warthog-model.ubulk`) matter to a pak: its directory
/// index keeps directories and files in separate chains
/// (`FIoDirectoryIndexEntry` and `FIoFileIndexEntry`), so names never collide
/// across the two.
fn folder_siblings(
    entries: &[TagEntry],
    pending: &std::collections::BTreeSet<String>,
    parent_rel: Option<&str>,
) -> Vec<String> {
    let parent = parent_rel.map(segments).unwrap_or_default();
    let mut names = Vec::new();

    let mut push = |name: &str| {
        let name = name.to_owned();
        if !names
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(&name))
        {
            names.push(name);
        }
    };

    for entry in entries {
        let parts = segments(&entry.display_path);
        // A tag directly in the parent names no folder (see above).
        if parts.len() <= parent.len() + 1 {
            continue;
        }
        let matches_parent = parent
            .iter()
            .zip(&parts)
            .all(|(want, have)| want.eq_ignore_ascii_case(have));
        if matches_parent {
            push(parts[parent.len()]);
        }
    }

    for folder in pending {
        let parts = segments(folder);
        if parts.len() <= parent.len() {
            continue;
        }
        let matches_parent = parent
            .iter()
            .zip(&parts)
            .all(|(want, have)| want.eq_ignore_ascii_case(have));
        if matches_parent {
            push(parts[parent.len()]);
        }
    }

    names
}

/// Validate one folder leaf against the names already in its parent.
///
/// Shares [`validate_leaf_characters`] with the tag duplicate path on purpose: a
/// folder a duplicate would have refused as a tag name is a folder no tag could
/// ever be created inside.
pub(in crate::app) fn validate_folder_leaf_name(
    raw: &str,
    siblings: &[String],
) -> Result<String, String> {
    let name = validate_leaf_characters(raw, "Folder names", "Enter a folder name")?;
    if siblings
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(&name))
    {
        return Err("That folder already exists here".to_owned());
    }
    Ok(name)
}

/// Join a validated leaf onto its parent, in the casing the tree seeds against.
///
/// A container mount lowercases every `display_path` (see `build_container_set`)
/// while the seed is matched against those paths by exact string. A folder kept
/// as `Vehicles` would therefore sit *beside* the `vehicles` node that appears
/// the moment a tag lands in it — two nodes for one folder, with the seed
/// re-creating the empty one on every rebuild. The fold happens here, where the
/// source is known to be a container, rather than in the tree builder, which
/// also serves case-preserving loose sources.
fn container_folder_rel(parent_rel: Option<&str>, leaf: &str) -> String {
    let leaf = leaf.to_ascii_lowercase();
    match parent_rel {
        Some(parent) if !parent.is_empty() => tag_path::join(parent, &leaf),
        _ => leaf,
    }
}

impl Baboon {


    /// Raise the New Folder dialog for `parent_rel` (`None` = tags root).
    pub(in crate::app) fn open_new_container_folder(&mut self, parent_rel: Option<String>) {
        let kit = self.model.kits[self.model.active].id;
        self.dialogs.open(ContainerFolderDialog {
            kit,
            parent_rel: parent_rel.map(|rel| normalize_folder_rel(&rel)),
            renaming: None,
            name_input: String::new(),
            focus_input: true,
            error: None,
        });
    }

    /// Raise the Rename Folder dialog for a pending folder.
    pub(in crate::app) fn open_rename_container_folder(&mut self, rel: &str) {
        let rel = normalize_folder_rel(rel);
        let parent_rel = tag_path::parent(&rel).map(str::to_owned);
        let leaf = tag_path::name(&rel).to_owned();
        let kit = self.model.kits[self.model.active].id;
        self.dialogs.open(ContainerFolderDialog {
            kit,
            parent_rel,
            renaming: Some(rel),
            name_input: leaf,
            focus_input: true,
            error: None,
        });
    }

    /// Apply the pending New/Rename Folder dialog. Returns `true` when the
    /// dialog should close.
    pub(in crate::app) fn apply_container_folder_dialog(&mut self) -> bool {
        let Some(dialog) = self.dialogs.get::<ContainerFolderDialog>() else {
            return true;
        };
        let Some(kit_index) = self.model.kit_index(dialog.kit) else {
            // The workspace closed while the modeless dialog was open.
            return true;
        };
        let parent_rel = dialog.parent_rel.clone();
        let renaming = dialog.renaming.clone();
        let raw = dialog.name_input.clone();
        if self.model.editing_kit_is_read_only(kit_index) {
            self.dialogs.get_mut::<ContainerFolderDialog>().unwrap().error =
                Some("This editing kit is read-only".to_owned());
            return false;
        }
        let loose_root = self.model.kits[kit_index].source.as_ref().and_then(|source| {
            if let TagSource::LooseFolder { root, .. } = &source.source { Some(root.clone()) } else { None }
        });
        if let Some(root) = loose_root {
            let result = (|| -> Result<_, String> {
                if renaming.is_some() {
                    return Err("Use Rename Folder to move a folder on disk".to_owned());
                }
                let parent = tag_path::to_relative(parent_rel.as_deref().unwrap_or_default());
                if parent.components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
                    return Err("Choose a folder inside the tags directory".to_owned());
                }
                let directory = root.join(&parent);
                let siblings = fs::read_dir(&directory).map_err(|error| error.to_string())?
                    .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
                    .collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())?;
                let leaf = validate_folder_leaf_name(&raw, &siblings)?;
                let relative = parent.join(&leaf);
                fs::create_dir(root.join(&relative)).map_err(|error| error.to_string())?;
                Ok((parent, relative, leaf))
            })();
            match result {
                Ok((parent, relative, leaf)) => {
                    let kit = &mut self.model.kits[kit_index];
                    if let Some(source) = kit.source.as_mut() {
                        insert_loose_folder(&mut source.tree, Path::new(""), &parent, &relative, &leaf);
                    }
                    kit.generation = kit.generation.wrapping_add(1);
                    for pane in self.views[kit.id].browser.folder_browsers.values_mut() {
                        insert_loose_folder(&mut pane.tree, &pane.rel_path, &parent, &relative, &leaf);
                        pane.cached_generation = kit.generation;
                        pane.group_tree_for = None;
                    }
                    self.model.status = format!("Created folder {}", tag_path::relative_tag_path(&relative));
                    return true;
                }
                Err(error) => {
                    self.dialogs.get_mut::<ContainerFolderDialog>().unwrap().error = Some(error);
                    return false;
                }
            }
        }

        // A rename keeps its own leaf available, or renaming a folder to the
        // case-variant of its current name would collide with itself.
        let mut siblings = self.model.folder_siblings_in(kit_index, parent_rel.as_deref());
        if let Some(old) = renaming.as_deref() {
            let old_leaf = tag_path::name(old);
            siblings.retain(|name| !name.eq_ignore_ascii_case(old_leaf));
        }

        let leaf = match validate_folder_leaf_name(&raw, &siblings) {
            Ok(leaf) => leaf,
            Err(error) => {
                if let Some(dialog) = self.dialogs.get_mut::<ContainerFolderDialog>() {
                    dialog.error = Some(error);
                }
                return false;
            }
        };
        let rel = container_folder_rel(parent_rel.as_deref(), &leaf);

        match renaming {
            Some(old) => self.rename_pending_container_folder(kit_index, &old, &rel),
            None => {
                self.model.kits[kit_index]
                    .pending_container_folders
                    .insert(rel.clone());
                self.model.status = format!("Created folder {rel}");
            }
        }
        self.refresh_container_folder_tree(kit_index);
        true
    }

    /// Move a pending folder and everything pending beneath it.
    ///
    /// Descendants have to travel with it: a folder set holding `a/b` but not
    /// `a` after `a` was renamed would seed an orphan at the old path on the
    /// next rebuild.
    fn rename_pending_container_folder(&mut self, kit_index: usize, old: &str, new: &str) {
        let folders = &mut self.model.kits[kit_index].pending_container_folders;
        move_pending_folders(folders, old, new);
        self.model.status = format!("Renamed folder {old} to {new}");
    }

    /// Retire a pending folder. Only ever called for one the browser drew as
    /// empty, so nothing beneath it can be stranded.
    pub(in crate::app) fn delete_container_folder(&mut self, rel: &str) {
        let rel = normalize_folder_rel(rel);
        let kit_index = self.model.active;
        let key = folder_key(&rel);
        let folders = &mut self.model.kits[kit_index].pending_container_folders;
        let removed: Vec<String> = folders
            .iter()
            .filter(|folder| folder_key(folder) == key)
            .cloned()
            .collect();
        for folder in removed {
            folders.remove(&folder);
        }
        self.model.status = format!("Removed folder {rel}");
        self.refresh_container_folder_tree(kit_index);
    }

    /// Take the folders a restored project brought back.
    ///
    /// Merged rather than assigned: a workspace can adopt its recovery file
    /// after the user has already made a folder this session (the recovery file
    /// is picked up when the source finishes mounting), and replacing the set
    /// would throw that away. A `BTreeSet` makes a repeat harmless.
    pub(in crate::app) fn adopt_project_container_folders(
        &mut self,
        kit_index: usize,
        folders: impl IntoIterator<Item = String>,
    ) {
        let normalized = folders
            .into_iter()
            .map(|folder| normalize_folder_rel(&folder))
            .filter(|folder| !folder.is_empty());
        let before = self.model.kits[kit_index].pending_container_folders.len();
        self.model.kits[kit_index]
            .pending_container_folders
            .extend(normalized);
        if self.model.kits[kit_index].pending_container_folders.len() != before {
            self.refresh_container_folder_tree(kit_index);
        }
    }

    /// Re-seed this workspace's folder tree after the pending set changed.
    fn refresh_container_folder_tree(&mut self, kit_index: usize) {
        let seeds = self.model.kits[kit_index].folder_seeds();
        if let Some(source) = self.model.kits[kit_index].source.as_mut() {
            crate::core::source::rebuild_folder_tree(source, &seeds);
        }
        // The browser memoises its filtered tree on the generation, so without
        // this a folder created while a filter is active would not appear.
        self.model.kits[kit_index].generation = self.model.kits[kit_index].generation.wrapping_add(1);
    }
}

/// Add to materialized parents without rebuilding or collapsing unrelated folders.
fn insert_loose_folder(tree: &mut TagTree, tree_root: &Path, parent: &Path, relative: &Path, leaf: &str) {
    fn insert(children: &mut Vec<TagTreeNode>, relative: &Path, leaf: &str) {
        if children.iter().any(|node| node.rel_path == relative) { return; }
        children.push(TagTreeNode { label: leaf.to_owned(), rel_path: relative.to_owned(),
            children_loaded: true, entries_loaded: true, ..Default::default() });
        // The tree builder's order, so the new folder sits where a rebuild
        // would put it.
        children.sort_by_cached_key(|node| crate::core::source::natural_key(&node.label));
    }
    fn visit(nodes: &mut [TagTreeNode], parent: &Path, relative: &Path, leaf: &str) {
        for node in nodes {
            if node.rel_path == parent {
                insert(&mut node.children, relative, leaf);
            } else {
                visit(&mut node.children, parent, relative, leaf);
            }
        }
    }
    if tree_root == parent { insert(&mut tree.children, relative, leaf); }
    else { visit(&mut tree.children, parent, relative, leaf); }
}

/// Move the pending folder `old`, and every pending folder beneath it, to
/// `new`. Pending folders are `\`-joined tag paths, so a descendant is found
/// with the tag-path containment test rather than a `/` prefix, which would
/// match nothing and leave the children seeding the old folder again.
fn move_pending_folders(folders: &mut std::collections::BTreeSet<String>, old: &str, new: &str) {
    let old_key = folder_key(old);
    let moved: Vec<String> = folders
        .iter()
        .filter(|folder| tag_path::is_within(&folder_key(folder), &old_key))
        .cloned()
        .collect();
    for folder in &moved {
        folders.remove(folder);
    }
    for folder in &moved {
        let suffix = &folder[old.len().min(folder.len())..];
        folders.insert(format!("{new}{suffix}"));
    }
}

impl Model {
    /// Names occupying `parent_rel` in the given workspace.
    fn folder_siblings_in(&self, kit_index: usize, parent_rel: Option<&str>) -> Vec<String> {
        let kit = &self.kits[kit_index];
        let entries = kit
            .source
            .as_ref()
            .map(|source| source.entries.as_slice())
            .unwrap_or_default();
        folder_siblings(entries, &kit.pending_container_folders, parent_rel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(display_path: &str) -> TagEntry {
        TagEntry {
            key: display_path.into(),
            display_path: display_path.into(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            group_name: None,
            location: TagEntryLocation::LooseFile(tag_path::to_relative(display_path)),
        }
    }

    fn folders(paths: &[&str]) -> std::collections::BTreeSet<String> {
        paths.iter().map(|path| (*path).to_owned()).collect()
    }

    #[test]
    fn renaming_a_pending_folder_moves_its_pending_children_with_it() {
        let mut pending = folders(&["a", "a\\b", "a\\b\\c", "ab", "other"]);
        move_pending_folders(&mut pending, "a", "z");
        assert_eq!(pending, folders(&["z", "z\\b", "z\\b\\c", "ab", "other"]));
    }

    #[test]
    fn normalizes_separators_and_strays() {
        assert_eq!(normalize_folder_rel(r"\objects\vehicles\"), r"objects\vehicles");
        assert_eq!(normalize_folder_rel(r"objects\\ vehicles "), r"objects\vehicles");
        assert_eq!(normalize_folder_rel("  "), "");
    }

    #[test]
    fn siblings_include_subfolders_and_tag_leaves() {
        let entries = vec![
            entry("objects\\vehicles\\warthog.model"),
            entry("objects\\characters\\masterchief.biped"),
            entry("sound\\ambient.sound"),
        ];
        let pending = folders(&["objects\\pending"]);

        let mut names = folder_siblings(&entries, &pending, Some("objects"));
        names.sort();
        // `warthog.model` is a leaf of `objects/vehicles`, not of `objects`.
        assert_eq!(names, vec!["characters", "pending", "vehicles"]);

        let mut root = folder_siblings(&entries, &pending, None);
        root.sort();
        assert_eq!(root, vec!["objects", "sound"]);
    }

    /// A folder named like a tag's stem beside it is no collision: the tag's
    /// leaf carries its extension. Folders still collide with folders, both
    /// those holding tags and pending empty ones.
    #[test]
    fn a_folder_beside_a_tag_of_the_same_stem_is_accepted() {
        let entries = vec![
            entry(r"objects\warthog.model"),
            entry(r"objects\vehicles\scorpion.model"),
        ];
        let siblings = folder_siblings(&entries, &folders(&[r"objects\props"]), Some("objects"));
        assert_eq!(siblings, ["vehicles", "props"], "no tag leaf among the folder names");
        assert!(validate_folder_leaf_name("warthog", &siblings).is_ok());
        assert!(validate_folder_leaf_name("Vehicles", &siblings).is_err());
        assert!(validate_folder_leaf_name("props", &siblings).is_err());
    }

    /// A container's `display_path` is lowercased at mount, so a seed kept in
    /// the user's casing would draw a second node beside the real folder as
    /// soon as a tag landed in it — and keep re-creating the empty one.
    #[test]
    fn a_container_folder_is_seeded_in_display_path_casing() {
        assert_eq!(
            container_folder_rel(Some("objects"), "Vehicles"),
            "objects\\vehicles"
        );
        assert_eq!(container_folder_rel(None, "Objects"), "objects");
        assert_eq!(container_folder_rel(Some(""), "Objects"), "objects");

        // The seeded path must reach the same node an entry would build.
        let entries = vec![entry("objects\\vehicles\\warthog.model")];
        let seeded = container_folder_rel(Some("objects"), "Vehicles");
        let tree = crate::core::source::build_tree_with_folders(&entries, &[seeded]);
        let objects = tree
            .children
            .iter()
            .find(|child| child.label == "objects")
            .expect("objects node");
        assert_eq!(
            objects.children.len(),
            1,
            "seeding must not add a second `vehicles` beside the real one"
        );
    }

    #[test]
    fn folder_collisions_are_case_insensitive() {
        let siblings = vec!["Vehicles".to_owned()];
        assert!(validate_folder_leaf_name("vehicles", &siblings).is_err());
        assert!(validate_folder_leaf_name("VEHICLES", &siblings).is_err());
    }

    /// The naming contract is shared with the tag duplicate path, so a folder
    /// nothing could be created inside is refused up front.
    #[test]
    fn folder_names_inherit_the_shared_leaf_rules() {
        for invalid in [
            "",
            "  ",
            ".",
            "..",
            "a/b",
            r"a\b",
            "a.b",
            "trailing ",
            "CON",
            "we:ird",
        ] {
            assert!(
                validate_folder_leaf_name(invalid, &[]).is_err(),
                "{invalid:?} should be refused"
            );
        }
        assert_eq!(
            validate_folder_leaf_name(" vehicles", &[]).unwrap(),
            "vehicles"
        );
    }
}
