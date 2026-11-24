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
        };
    }
    SourceLayout {
        tags_root: picked.parent().unwrap_or(picked).to_owned(),
        picked: picked.to_owned(),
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
        let clash = match disk::matching_path(&target)? {
            None => Clash::None,
            Some(existing) if existing.is_dir() => Clash::Folder,
            Some(existing) => {
                let incoming_info = disk::fingerprint_cancellable(&tag.source, cancelled)?;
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
        };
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
