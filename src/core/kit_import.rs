//! Installing tags from outside a kit: another kit of the same game, or a
//! downloaded folder of tags. This works out where each incoming tag lands
//! and what it clashes with, and turns the user's clash choices into a
//! [`Plan`]. It never writes; applying the plan is
//! [`folder_merge::Transaction`](crate::core::folder_merge::Transaction)'s job.
//!
//! Paths here are tag paths, relative to a `tags` folder and spelled with
//! backslashes (`objects\weapons\rifle\rifle.weapon`), so the same path
//! names the same tag in the source and in the kit.

use crate::core::folder_merge::{self as disk, Choice, Fingerprint, Plan, PlannedFile};
use crate::core::tag_key::key_identity;
use crate::core::tag_path;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Where a picked source's tags are measured from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourceLayout {
    /// The folder the source's tag paths are relative to: the source kit's
    /// `tags` folder, or the closest thing a downloaded folder has to one.
    pub tags_root: PathBuf,
    /// What is being brought in: the picked file or folder, or the `tags`
    /// folder of a picked package that holds `tags` and `data` side by side.
    pub picked: PathBuf,
    /// That package's `data` folder: its source files (`.jms`, `.tif`,
    /// scripts), which go to the kit's own `data` folder.
    pub data: Option<PathBuf>,
}

impl SourceLayout {
    /// The picked file or folder as a tag path in its own kit: empty when it
    /// is the whole `tags` folder.
    pub fn picked_rel(&self) -> String {
        self.picked
            .strip_prefix(&self.tags_root)
            .map(tag_path::relative_tag_path)
            .unwrap_or_default()
    }
}

/// Work out what a picked path's tag paths are relative to.
///
/// In order:
/// - a folder holding a `tags` folder (a package with `tags` and `data`, or
///   a whole kit) brings in that `tags` folder;
/// - inside one of `kit_tags_roots` (the configured kits), that kit's
///   `tags` folder;
/// - inside any folder called `tags`, the closest one;
/// - otherwise the picked item's own parent, so a folder keeps its name, as
///   it would being copied anywhere else.
pub(crate) fn source_layout(picked: &Path, kit_tags_roots: &[PathBuf]) -> SourceLayout {
    if picked.is_dir()
        && let Some(tags) = child_named(picked, "tags")
    {
        return SourceLayout {
            tags_root: tags.clone(),
            picked: tags,
            data: child_named(picked, "data"),
        };
    }
    let comparable = |path: &Path| key_identity(&path.to_string_lossy());
    let picked_key = comparable(picked);
    let kit = kit_tags_roots
        .iter()
        .filter(|root| {
            let root = comparable(root);
            picked_key == root || picked_key.starts_with(&format!("{root}\\"))
        })
        .max_by_key(|root| root.components().count());
    if let Some(root) = kit {
        return SourceLayout {
            tags_root: root.clone(),
            picked: picked.to_owned(),
            data: None,
        };
    }
    if let Some(tags) = picked.ancestors().find(|folder| {
        folder
            .file_name()
            .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("tags"))
    }) {
        return SourceLayout {
            tags_root: tags.to_owned(),
            picked: picked.to_owned(),
            data: None,
        };
    }
    SourceLayout {
        tags_root: picked.parent().unwrap_or(picked).to_owned(),
        picked: picked.to_owned(),
        data: None,
    }
}

fn child_named(folder: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(folder)
        .ok()?
        .filter_map(Result::ok)
        .find(|entry| {
            entry.file_name().to_string_lossy().eq_ignore_ascii_case(name)
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
        })
        .map(|entry| entry.path())
}

/// Where a tag at `rel` in the source lands, when `from` (a folder, or a
/// tag path without its extension) is brought in as `to`. `None` for a tag
/// outside `from`.
pub(crate) fn retarget(rel: &str, from: &str, to: &str) -> Option<String> {
    let rel_key = key_identity(rel);
    let from_key = key_identity(from);
    let rest = if from_key.is_empty() {
        rel
    } else if rel_key == from_key {
        ""
    } else if rel_key.starts_with(&format!("{from_key}\\")) {
        &rel[from.len() + 1..]
    } else if let Some((stem, extension)) = tag_path::split_extension(rel)
        && key_identity(stem) == from_key
    {
        // A single tag: `from` and `to` have no extension, and the tag keeps
        // its own.
        return Some(format!("{to}.{extension}"));
    } else {
        return None;
    };
    Some(if rest.is_empty() {
        to.to_owned()
    } else {
        tag_path::join(to, rest)
    })
}

/// One tag on its way in.
#[derive(Clone, Debug)]
pub(crate) struct Incoming {
    /// The file being copied.
    pub source: PathBuf,
    /// Its tag path in the source.
    pub rel: String,
    /// Its tag path in the kit, before any Keep Both renaming.
    pub target_rel: String,
    /// The group the file's header names, which its references are keyed by.
    pub group_tag: u32,
    pub clash: Clash,
}

/// What is already at an incoming tag's path in the kit.
#[derive(Clone, Debug)]
pub(crate) enum Clash {
    /// Nothing: the tag is simply copied.
    None,
    /// The same bytes: skipped quietly.
    Identical,
    /// A different tag: the user chooses Replace, Skip or Keep Both.
    Differs {
        existing: PathBuf,
        incoming_info: Fingerprint,
        existing_info: Fingerprint,
    },
    /// A folder of that name: Replace is unavailable.
    Folder,
}

impl Clash {
    /// Whether this needs the user's choice before anything is written.
    pub fn needs_choice(&self) -> bool {
        matches!(self, Clash::Differs { .. } | Clash::Folder)
    }

    pub fn replace_allowed(&self) -> bool {
        matches!(self, Clash::Differs { .. })
    }
}

/// A tag the caller has found in the source, ready to be measured against
/// the kit.
pub(crate) struct SourceTag {
    pub source: PathBuf,
    pub rel: String,
    pub group_tag: u32,
}

/// Find where each tag lands under `kit_tags_root` and what is there already.
/// `from` and `to` are as for [`retarget`].
pub(crate) fn scan(
    tags: Vec<SourceTag>,
    from: &str,
    to: &str,
    kit_tags_root: &Path,
    cancelled: &impl Fn() -> bool,
) -> Result<Vec<Incoming>, String> {
    let mut incoming = Vec::with_capacity(tags.len());
    for tag in tags {
        if cancelled() {
            return Err("Import cancelled; no files changed".into());
        }
        let Some(target_rel) = retarget(&tag.rel, from, to) else {
            continue;
        };
        let target = kit_tags_root.join(tag_path::to_relative(&target_rel));
        let clash = clash_at(&tag.source, &target, cancelled)?;
        incoming.push(Incoming {
            source: tag.source,
            rel: tag.rel,
            target_rel,
            group_tag: tag.group_tag,
            clash,
        });
    }
    incoming.sort_by_cached_key(|item| crate::core::source::natural_key(&item.target_rel));
    Ok(incoming)
}

/// What is at `target` already, for the file `source` coming in.
fn clash_at(source: &Path, target: &Path, cancelled: &impl Fn() -> bool) -> Result<Clash, String> {
    Ok(match disk::matching_path(target)? {
        None => Clash::None,
        Some(existing) if existing.is_dir() => Clash::Folder,
        Some(existing) => {
            let incoming_info = disk::fingerprint_cancellable(source, cancelled)?;
            let existing_info = disk::fingerprint_cancellable(&existing, cancelled)?;
            if incoming_info.same_contents(&existing_info) {
                Clash::Identical
            } else {
                Clash::Differs {
                    existing,
                    incoming_info,
                    existing_info,
                }
            }
        }
    })
}

/// One of a package's data files on its way into the kit's `data` folder.
#[derive(Clone, Debug)]
pub(crate) struct IncomingData {
    pub source: PathBuf,
    /// Its path under the kit's `data` folder, before any Keep Both renaming.
    pub target_rel: String,
    pub clash: Clash,
}

/// Find where each data file lands under `kit_data_root`, following the
/// tags: `files` are (file, path under the package's `data` folder), and
/// `from` and `to` are the tags' own, as for [`retarget`], so data that sat
/// beside a folder of tags lands beside it again. Files outside `from` keep
/// their path.
pub(crate) fn scan_data(
    files: Vec<(PathBuf, String)>,
    from: &str,
    to: &str,
    kit_data_root: &Path,
    cancelled: &impl Fn() -> bool,
) -> Result<Vec<IncomingData>, String> {
    let mut incoming = Vec::with_capacity(files.len());
    for (source, rel) in files {
        if cancelled() {
            return Err("Import cancelled; no files changed".into());
        }
        let target_rel = retarget(&rel, from, to).unwrap_or(rel);
        let target = kit_data_root.join(tag_path::to_relative(&target_rel));
        let clash = clash_at(&source, &target, cancelled)?;
        incoming.push(IncomingData {
            source,
            target_rel,
            clash,
        });
    }
    incoming.sort_by_cached_key(|item| crate::core::source::natural_key(&item.target_rel));
    Ok(incoming)
}

/// What copying the data files will do.
#[derive(Debug, Default)]
pub(crate) struct DataPlan {
    pub files: Vec<PlannedFile>,
    /// Paths under the kit's `data` folder whose files are replaced.
    pub replaced: Vec<String>,
    pub identical: usize,
    pub skipped: usize,
}

/// [`plan`] for data files: the same choices, the same Keep Both names.
pub(crate) fn plan_data(
    items: &[IncomingData],
    choices: &[Option<Choice>],
    kit_data_root: &Path,
) -> Result<DataPlan, String> {
    if items.len() != choices.len() {
        return Err("The review changed; check it again".into());
    }
    let mut reserved: HashSet<String> =
        items.iter().map(|item| key_identity(&item.target_rel)).collect();
    let mut planned = DataPlan::default();
    for (item, choice) in items.iter().zip(choices) {
        let target = kit_data_root.join(tag_path::to_relative(&item.target_rel));
        match (&item.clash, choice) {
            (Clash::None, _) => planned.files.push(PlannedFile {
                source: item.source.clone(),
                target,
                replace: false,
            }),
            (Clash::Identical, _) => planned.identical += 1,
            (_, None) => return Err(format!("Choose what to do with data\\{}", item.target_rel)),
            (_, Some(Choice::Skip)) => planned.skipped += 1,
            (Clash::Differs { existing, .. }, Some(Choice::Replace)) => {
                planned.files.push(PlannedFile {
                    source: item.source.clone(),
                    target: existing.clone(),
                    replace: true,
                });
                planned.replaced.push(item.target_rel.clone());
            }
            (Clash::Folder, Some(Choice::Replace)) => {
                return Err(format!(
                    "data\\{} is a folder in this kit, so it can't be replaced",
                    item.target_rel
                ));
            }
            (_, Some(Choice::KeepBoth)) => {
                let rel = keep_both_name(&item.target_rel, kit_data_root, &reserved)?;
                reserved.insert(key_identity(&rel));
                planned.files.push(PlannedFile {
                    source: item.source.clone(),
                    target: kit_data_root.join(tag_path::to_relative(&rel)),
                    replace: false,
                });
            }
        }
    }
    Ok(planned)
}

/// A tag the incoming tags reference that neither they nor the kit supply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MissingReference {
    /// The path the references expect, with the group's extension:
    /// `objects\weapons\rifle\fp\fp.render_model`.
    pub expected: String,
    /// The incoming tags that reference it, as their paths in the kit.
    pub needed_by: Vec<String>,
    /// Whether the source's own tags folder has it, outside what was picked:
    /// picking more of the source would bring it along.
    pub in_source: bool,
}

/// What the incoming tags' references say, before anything is copied.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReferenceCheck {
    /// References that won't resolve once the tags are in, one row per
    /// expected tag, in path order.
    pub missing: Vec<MissingReference>,
    /// Where the incoming tags' own references say they belong, when that
    /// isn't where they sat in the source: a folder lifted out of its kit's
    /// tree, say. It is the folder their source-relative paths go under
    /// (`objects\weapons`); their paths in `items` have been moved under it,
    /// so references to them are fixed wherever they land.
    pub expected_prefix: Option<String>,
    /// The picked folder looks like a whole `tags` folder (its folders are
    /// the kit's own top-level ones), so it likely belongs at the top of the
    /// tags folder rather than inside a folder of its own name.
    pub whole_tree: bool,
}

/// Sort every reference the incoming tags make into supplied by the set,
/// already in the kit, or missing, and find where the set expects to live.
///
/// `references[i]` are `items[i]`'s references as (group, path without
/// extension). `extension` names a group's files; `in_kit` and `in_source`
/// say whether a tag path (with its extension) exists in the kit and in the
/// source's tags folder.
pub(crate) fn check_references(
    items: &mut [Incoming],
    references: &[Vec<(u32, String)>],
    extension: impl Fn(u32) -> Option<String>,
    in_kit: impl Fn(&str) -> bool,
    in_source: impl Fn(&str) -> bool,
) -> ReferenceCheck {
    let stem_key = |group: u32, rel: &str| (group, key_identity(tag_path::without_extension(rel)));
    let supplied = |items: &[Incoming]| -> HashSet<(u32, String)> {
        items.iter().map(|item| stem_key(item.group_tag, &item.rel)).collect()
    };
    let mut set = supplied(items);
    let all = || references.iter().flatten();
    let expected_prefix = if all().any(|(group, path)| set.contains(&(*group, key_identity(path)))) {
        None
    } else {
        expected_prefix(items, all().filter(|(group, path)| {
            extension(*group).is_none_or(|ext| !in_kit(&format!("{path}.{ext}")))
        }))
    };
    if let Some(prefix) = &expected_prefix {
        for item in items.iter_mut() {
            item.rel = tag_path::join(prefix, &item.rel);
        }
        set = supplied(items);
    }

    let mut missing: Vec<MissingReference> = Vec::new();
    let mut rows: std::collections::HashMap<(u32, String), usize> = Default::default();
    for (item, references) in items.iter().zip(references) {
        for (group, path) in references {
            let key = (*group, key_identity(path));
            if set.contains(&key) {
                continue;
            }
            let Some(ext) = extension(*group) else {
                continue;
            };
            let expected = format!("{path}.{ext}");
            if in_kit(&expected) {
                continue;
            }
            let row = *rows.entry(key).or_insert_with(|| {
                missing.push(MissingReference {
                    in_source: in_source(&expected),
                    expected,
                    needed_by: Vec::new(),
                });
                missing.len() - 1
            });
            let needed_by = &mut missing[row].needed_by;
            if !needed_by.contains(&item.target_rel) {
                needed_by.push(item.target_rel.clone());
            }
        }
    }
    missing.sort_by_cached_key(|row| crate::core::source::natural_key(&row.expected));
    ReferenceCheck {
        missing,
        expected_prefix,
        whole_tree: false,
    }
}

/// Whether `picked`, a folder, looks like a whole `tags` folder: it has at
/// least two folders, and every one of them is a top-level folder of the kit
/// at `kit_root` (`objects`, `levels`, `globals`...). A mod packed as
/// `MyMod\objects\...` and `MyMod\levels\...` is one.
pub(crate) fn looks_like_whole_tree(picked: &Path, kit_root: &Path) -> bool {
    let folders = |folder: &Path| -> Vec<String> {
        std::fs::read_dir(folder)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                    .map(|entry| entry.file_name().to_string_lossy().to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default()
    };
    let picked = folders(picked);
    if picked.len() < 2 {
        return false;
    }
    let kit: HashSet<String> = folders(kit_root).into_iter().collect();
    picked.iter().all(|name| kit.contains(name))
}

/// The folder the most references say the incoming tags sit under: a
/// reference to `objects\weapons\rifle\rifle` from a set holding
/// `rifle\rifle.weapon` votes for `objects\weapons`. `None` when nothing
/// points that way.
fn expected_prefix<'a>(
    items: &[Incoming],
    references: impl Iterator<Item = &'a (u32, String)>,
) -> Option<String> {
    let stems: HashSet<(u32, String)> = items
        .iter()
        .map(|item| (item.group_tag, key_identity(tag_path::without_extension(&item.rel))))
        .collect();
    let mut votes: std::collections::BTreeMap<String, (usize, String)> = Default::default();
    for (group, path) in references {
        let key = key_identity(path);
        // Every way the reference could end in one of the set's paths.
        let mut cut = 0;
        while let Some(separator) = key[cut..].find('\\') {
            let split = cut + separator;
            if stems.contains(&(*group, key[split + 1..].to_owned())) {
                let vote = votes.entry(key[..split].to_owned()).or_insert((0, path[..split].to_owned()));
                vote.0 += 1;
            }
            cut = split + 1;
        }
    }
    votes
        .into_values()
        .max_by_key(|(count, _)| *count)
        .map(|(_, prefix)| prefix)
}

/// What an import will do, once every clash has a choice.
#[derive(Debug)]
pub(crate) struct ImportPlan {
    pub plan: Plan,
    /// Every incoming tag's path in the source and the path its references
    /// should name in the kit, with its group: where it was copied to, or
    /// for a skipped tag, the kit's own tag at its path.
    pub landed: Vec<(u32, String, String)>,
    /// Tag paths in the kit whose tags are replaced.
    pub replaced: Vec<String>,
    /// Tags left out: identical to the kit's, or skipped by choice.
    pub identical: usize,
    pub skipped: usize,
}

/// Turn the scan and the user's choices (one per item, `None` where none is
/// needed) into a plan. Refuses while any clash is unanswered.
pub(crate) fn plan(
    items: &[Incoming],
    choices: &[Option<Choice>],
    kit_tags_root: &Path,
) -> Result<ImportPlan, String> {
    if items.len() != choices.len() {
        return Err("The review changed; check it again".into());
    }
    // Every name an incoming tag would take, so Keep Both never picks one.
    let mut reserved: HashSet<String> = items
        .iter()
        .map(|item| key_identity(&item.target_rel))
        .collect();
    let mut files = Vec::new();
    let mut landed = Vec::new();
    let mut replaced = Vec::new();
    let mut identical = 0;
    let mut skipped = 0;
    for (item, choice) in items.iter().zip(choices) {
        let target = kit_tags_root.join(tag_path::to_relative(&item.target_rel));
        let mut land = |rel: &str| landed.push((item.group_tag, item.rel.clone(), rel.to_owned()));
        match (&item.clash, choice) {
            (Clash::None, _) => {
                files.push(PlannedFile {
                    source: item.source.clone(),
                    target,
                    replace: false,
                });
                land(&item.target_rel);
            }
            (Clash::Identical, _) => {
                identical += 1;
                land(&item.target_rel);
            }
            (_, None) => {
                return Err(format!("Choose what to do with {}", item.target_rel));
            }
            (_, Some(Choice::Skip)) => {
                skipped += 1;
                land(&item.target_rel);
            }
            (Clash::Differs { existing, .. }, Some(Choice::Replace)) => {
                files.push(PlannedFile {
                    source: item.source.clone(),
                    target: existing.clone(),
                    replace: true,
                });
                replaced.push(item.target_rel.clone());
                land(&item.target_rel);
            }
            (Clash::Folder, Some(Choice::Replace)) => {
                return Err(format!(
                    "{} is a folder in this kit, so it can't be replaced",
                    item.target_rel
                ));
            }
            (_, Some(Choice::KeepBoth)) => {
                let rel = keep_both_name(&item.target_rel, kit_tags_root, &reserved)?;
                reserved.insert(key_identity(&rel));
                files.push(PlannedFile {
                    source: item.source.clone(),
                    target: kit_tags_root.join(tag_path::to_relative(&rel)),
                    replace: false,
                });
                land(&rel);
            }
        }
    }
    Ok(ImportPlan {
        plan: Plan::of_files(files),
        landed,
        replaced,
        identical,
        skipped,
    })
}

/// The first free numbered name for a kept-both tag: `rifle.weapon` becomes
/// `rifle_2.weapon`, then `rifle_3.weapon`. Free means no file of that name
/// in the kit (letter case aside) and none `reserved` by the import.
pub(crate) fn keep_both_name(
    rel: &str,
    kit_tags_root: &Path,
    reserved: &HashSet<String>,
) -> Result<String, String> {
    let (stem, extension) = match tag_path::split_extension(rel) {
        Some((stem, extension)) => (stem, Some(extension)),
        None => (rel, None),
    };
    for n in 2..10_000 {
        let candidate = match extension {
            Some(extension) => format!("{stem}_{n}.{extension}"),
            None => format!("{stem}_{n}"),
        };
        if reserved.contains(&key_identity(&candidate)) {
            continue;
        }
        let path = kit_tags_root.join(tag_path::to_relative(&candidate));
        if disk::matching_path(&path)?.is_none() {
            return Ok(candidate);
        }
    }
    Err(format!("No free name was found to keep both copies of {rel}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Folders(PathBuf);
    impl Folders {
        fn new() -> Self {
            Self(crate::core::test_kits::unique_temp_dir("kit-import"))
        }
        fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
            path
        }
    }
    impl Drop for Folders {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn tag(folders: &Folders, rel: &str, bytes: &[u8]) -> SourceTag {
        let source = folders.write(&format!("source\\tags\\{rel}"), bytes);
        SourceTag {
            source,
            rel: rel.to_owned(),
            group_tag: 1,
        }
    }

    #[test]
    fn a_folder_inside_a_tags_folder_is_measured_from_it() {
        let folders = Folders::new();
        folders.write("download\\tags\\objects\\rifle\\rifle.weapon", b"x");
        let picked = folders.0.join("download\\tags\\objects\\rifle");
        let layout = source_layout(&picked, &[]);
        assert_eq!(layout.tags_root, folders.0.join("download\\tags"));
        assert_eq!(layout.picked_rel(), "objects\\rifle");
    }

    #[test]
    fn a_package_with_tags_and_data_brings_its_tags_folder() {
        let folders = Folders::new();
        folders.write("package\\Tags\\objects\\rifle.weapon", b"x");
        folders.write("package\\data\\objects\\rifle.tif", b"x");
        let layout = source_layout(&folders.0.join("package"), &[]);
        assert_eq!(layout.tags_root, folders.0.join("package\\Tags"));
        assert_eq!(layout.picked, layout.tags_root);
        assert_eq!(layout.picked_rel(), "");
    }

    #[test]
    fn a_configured_kit_wins_over_a_folder_merely_called_tags() {
        let folders = Folders::new();
        folders.write("kit\\tags\\levels\\tags\\a.scenario", b"x");
        let picked = folders.0.join("kit\\tags\\levels\\tags");
        let kit = folders.0.join("kit\\tags");
        assert_eq!(source_layout(&picked, std::slice::from_ref(&kit)).tags_root, kit);
        // Without the kit, the closest `tags` folder is the picked one itself.
        assert_eq!(source_layout(&picked, &[]).tags_root, picked);
    }

    #[test]
    fn a_loose_folder_keeps_its_own_name() {
        let folders = Folders::new();
        folders.write("downloads\\cool_rifle\\rifle.weapon", b"x");
        let layout = source_layout(&folders.0.join("downloads\\cool_rifle"), &[]);
        assert_eq!(layout.picked_rel(), "cool_rifle");
    }

    #[test]
    fn retargeting_follows_the_folder_and_keeps_a_single_tags_extension() {
        assert_eq!(
            retarget("objects\\rifle\\rifle.weapon", "objects\\rifle", "mods\\rifle").as_deref(),
            Some("mods\\rifle\\rifle.weapon")
        );
        assert_eq!(
            retarget("objects\\rifle\\rifle.weapon", "", "").as_deref(),
            Some("objects\\rifle\\rifle.weapon")
        );
        assert_eq!(
            retarget("Objects\\Rifle\\rifle.weapon", "objects\\rifle\\rifle", "mods\\gun").as_deref(),
            Some("mods\\gun.weapon")
        );
        assert_eq!(retarget("objects\\other\\a.weapon", "objects\\rifle", "x"), None);
        // A sibling whose name merely starts the same is not inside it.
        assert_eq!(retarget("objects\\rifles\\a.weapon", "objects\\rifle", "x"), None);
    }

    #[test]
    fn clashes_are_sorted_into_new_identical_differing_and_folder() {
        let folders = Folders::new();
        let kit = folders.0.join("kit\\tags");
        folders.write("kit\\tags\\objects\\same.weapon", b"same");
        folders.write("kit\\tags\\objects\\Other.weapon", b"old");
        fs::create_dir_all(kit.join("objects\\folder.weapon")).unwrap();
        let tags = vec![
            tag(&folders, "objects\\new.weapon", b"new"),
            tag(&folders, "objects\\same.weapon", b"same"),
            tag(&folders, "objects\\other.weapon", b"newer"),
            tag(&folders, "objects\\folder.weapon", b"x"),
        ];
        let items = scan(tags, "", "", &kit, &|| false).unwrap();
        let kind = |rel: &str| {
            let item = items.iter().find(|item| item.target_rel == rel).unwrap();
            match &item.clash {
                Clash::None => "new",
                Clash::Identical => "identical",
                Clash::Differs { .. } => "differs",
                Clash::Folder => "folder",
            }
        };
        assert_eq!(kind("objects\\new.weapon"), "new");
        assert_eq!(kind("objects\\same.weapon"), "identical");
        assert_eq!(kind("objects\\other.weapon"), "differs");
        assert_eq!(kind("objects\\folder.weapon"), "folder");
    }

    #[test]
    fn a_plan_waits_for_every_clash_then_follows_each_choice() {
        let folders = Folders::new();
        let kit = folders.0.join("kit\\tags");
        folders.write("kit\\tags\\a\\replace.weapon", b"old");
        folders.write("kit\\tags\\a\\skip.weapon", b"old");
        folders.write("kit\\tags\\a\\keep.weapon", b"old");
        folders.write("kit\\tags\\a\\keep_2.weapon", b"taken");
        let tags = vec![
            tag(&folders, "a\\replace.weapon", b"new"),
            tag(&folders, "a\\skip.weapon", b"new"),
            tag(&folders, "a\\keep.weapon", b"new"),
            tag(&folders, "a\\fresh.weapon", b"new"),
        ];
        let items = scan(tags, "", "", &kit, &|| false).unwrap();
        let choice_for = |rel: &str| match rel {
            "a\\replace.weapon" => Some(Choice::Replace),
            "a\\skip.weapon" => Some(Choice::Skip),
            "a\\keep.weapon" => Some(Choice::KeepBoth),
            _ => None,
        };
        let mut choices: Vec<_> = items.iter().map(|item| choice_for(&item.target_rel)).collect();
        let unanswered = items.iter().position(|item| item.target_rel == "a\\skip.weapon").unwrap();
        let answer = choices[unanswered].take();
        assert!(plan(&items, &choices, &kit).is_err(), "an unanswered clash blocks the plan");
        choices[unanswered] = answer;

        let planned = plan(&items, &choices, &kit).unwrap();
        let targets: Vec<_> = planned
            .plan
            .files
            .iter()
            .map(|file| (tag_path::relative_tag_path(file.target.strip_prefix(&kit).unwrap()), file.replace))
            .collect();
        assert!(targets.contains(&("a\\replace.weapon".to_owned(), true)));
        assert!(targets.contains(&("a\\keep_3.weapon".to_owned(), false)), "{targets:?}");
        assert!(targets.contains(&("a\\fresh.weapon".to_owned(), false)));
        assert_eq!(targets.len(), 3);
        assert_eq!(planned.replaced, vec!["a\\replace.weapon".to_owned()]);
        assert_eq!(planned.skipped, 1);
        assert!(planned
            .landed
            .contains(&(1, "a\\keep.weapon".to_owned(), "a\\keep_3.weapon".to_owned())));
        assert!(planned
            .landed
            .contains(&(1, "a\\skip.weapon".to_owned(), "a\\skip.weapon".to_owned())));
    }

    fn incoming(rel: &str, group: u32) -> Incoming {
        Incoming {
            source: PathBuf::from(rel),
            rel: rel.to_owned(),
            target_rel: rel.to_owned(),
            group_tag: group,
            clash: Clash::None,
        }
    }

    fn extension(group: u32) -> Option<String> {
        match group {
            1 => Some("weapon".into()),
            2 => Some("render_model".into()),
            3 => Some("bitmap".into()),
            _ => None,
        }
    }

    #[test]
    fn references_are_supplied_stock_or_missing_and_missing_ones_say_who_needs_them() {
        let mut items = vec![
            incoming("objects\\rifle\\rifle.weapon", 1),
            incoming("objects\\rifle\\rifle.render_model", 2),
            incoming("objects\\rifle\\scope.weapon", 1),
        ];
        let references = vec![
            vec![
                (2, "objects\\rifle\\rifle".to_owned()),
                (3, "objects\\stock\\stock".to_owned()),
                (3, "objects\\rifle\\skin".to_owned()),
                (3, "objects\\gone\\gone".to_owned()),
            ],
            vec![(3, "Objects\\Rifle\\Skin".to_owned())],
            vec![(3, "objects\\rifle\\skin".to_owned())],
        ];
        let check = check_references(
            &mut items,
            &references,
            extension,
            |path| path == "objects\\stock\\stock.bitmap",
            |path| path == "objects\\rifle\\skin.bitmap",
        );
        assert_eq!(check.expected_prefix, None);
        assert_eq!(
            check.missing,
            vec![
                MissingReference {
                    expected: "objects\\gone\\gone.bitmap".into(),
                    needed_by: vec!["objects\\rifle\\rifle.weapon".into()],
                    in_source: false,
                },
                MissingReference {
                    expected: "objects\\rifle\\skin.bitmap".into(),
                    needed_by: vec![
                        "objects\\rifle\\rifle.weapon".into(),
                        "objects\\rifle\\rifle.render_model".into(),
                        "objects\\rifle\\scope.weapon".into(),
                    ],
                    in_source: true,
                },
            ]
        );
    }

    #[test]
    fn a_set_lifted_out_of_its_tree_is_put_back_under_where_it_expects_to_live() {
        let mut items = vec![
            incoming("rifle\\rifle.weapon", 1),
            incoming("rifle\\rifle.render_model", 2),
        ];
        let references = vec![
            vec![
                (2, "objects\\weapons\\rifle\\rifle".to_owned()),
                (3, "objects\\weapons\\rifle\\skin".to_owned()),
            ],
            vec![],
        ];
        let check = check_references(&mut items, &references, extension, |_| false, |_| false);
        assert_eq!(check.expected_prefix.as_deref(), Some("objects\\weapons"));
        assert_eq!(items[0].rel, "objects\\weapons\\rifle\\rifle.weapon");
        // The set's own reference now resolves to it; the skin is missing.
        assert_eq!(check.missing.len(), 1);
        assert_eq!(check.missing[0].expected, "objects\\weapons\\rifle\\skin.bitmap");
    }

    #[test]
    fn a_set_already_where_it_belongs_expects_nothing_else() {
        let mut items = vec![
            incoming("rifle\\rifle.weapon", 1),
            incoming("rifle\\rifle.render_model", 2),
        ];
        // The kit's own tag of the same name doesn't make the set move.
        let references = vec![
            (2, "rifle\\rifle".to_owned()),
            (2, "objects\\weapons\\rifle\\rifle".to_owned()),
        ];
        let check = check_references(
            &mut items,
            &[references, vec![]],
            extension,
            |path| path == "objects\\weapons\\rifle\\rifle.render_model",
            |_| false,
        );
        assert_eq!(check, ReferenceCheck::default());
        assert_eq!(items[0].rel, "rifle\\rifle.weapon");
    }

    #[test]
    fn a_folder_of_the_kits_own_top_level_folders_looks_like_a_whole_tree() {
        let folders = Folders::new();
        folders.write("kit\\objects\\a.weapon", b"a");
        folders.write("kit\\levels\\b.scenario", b"b");
        folders.write("kit\\globals\\c.globals", b"c");
        folders.write("mod\\Objects\\a.weapon", b"a");
        folders.write("mod\\levels\\b.scenario", b"b");
        folders.write("rifle\\fp\\a.render_model", b"a");
        folders.write("rifle\\tp\\b.render_model", b"b");
        folders.write("single\\objects\\a.weapon", b"a");
        let kit = folders.0.join("kit");
        assert!(looks_like_whole_tree(&folders.0.join("mod"), &kit));
        assert!(!looks_like_whole_tree(&folders.0.join("rifle"), &kit));
        // One folder is just a folder that shares a name.
        assert!(!looks_like_whole_tree(&folders.0.join("single"), &kit));
    }

    #[test]
    fn keep_both_never_takes_a_name_another_incoming_tag_will_use() {
        let folders = Folders::new();
        let kit = folders.0.join("kit\\tags");
        fs::create_dir_all(&kit).unwrap();
        let reserved = HashSet::from([key_identity("a\\rifle_2.weapon")]);
        assert_eq!(
            keep_both_name("a\\rifle.weapon", &kit, &reserved).unwrap(),
            "a\\rifle_3.weapon"
        );
    }
}
