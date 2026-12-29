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
use crate::core::group_folders::{TagNaming, check_name, speartest_tags_folder};
use crate::core::tag_key::{key_identity, rel_within};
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
    ///
    /// Letter case aside, as [`source_layout`] matched the two: a failed
    /// exact comparison would otherwise read as the whole folder.
    pub fn picked_rel(&self) -> String {
        rel_within(&self.picked, &self.tags_root).unwrap_or_default()
    }
}

/// Work out what a picked path's tag paths are relative to.
///
/// In order:
/// - a folder holding a `tags` folder (a package with `tags` and `data`, or
///   a whole kit) brings in that `tags` folder;
/// - inside one of `kit_tags_roots` (the configured kits), that kit's
///   `tags` folder;
/// - a tag, group folder or tags folder of the 1999 Halo CE tools, whose
///   kits needn't be called `tags`: the folder the group folders are in;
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
        // Spelled as the picked path spells it: the kit's root was matched
        // letter case and separators aside, and callers measure `picked`
        // against `tags_root` with plain path comparisons (a picker returning
        // `...\Tags\objects` for a kit typed as `...\tags`).
        let root_key = comparable(root);
        let tags_root = picked
            .ancestors()
            .find(|folder| comparable(folder) == root_key)
            .map_or_else(|| root.clone(), Path::to_path_buf);
        return SourceLayout {
            tags_root,
            picked: picked.to_owned(),
            data: None,
        };
    }
    if let Some(tags_root) = speartest_tags_folder(picked) {
        return SourceLayout {
            tags_root,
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
            return Err("Port cancelled; no files changed".into());
        }
        let Some(target_rel) = retarget(&tag.rel, from, to) else {
            continue;
        };
        if !tag_path::stays_inside(&target_rel) {
            return Err(outside_the_kit(&target_rel));
        }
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

/// Why a tag whose path climbs out of the kit (`..`, a drive or a root)
/// isn't ported.
pub(crate) fn outside_the_kit(rel: &str) -> String {
    format!(
        "{rel} would land outside the kit's tags folder. A destination or \
         reference can't use \"..\", a drive or a root."
    )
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
}

/// Sort every reference the incoming tags make into supplied by the set,
/// already in the kit, or missing, and find where the set expects to live.
///
/// `naming` is how the game names its files and what a reference holds.
/// `references[i]` are `items[i]`'s references as (group, path without
/// extension). `extension` names a group's files; `in_kit` and `in_source`
/// say whether a tag path (with its extension) exists in the kit and in the
/// source's tags folder.
pub(crate) fn check_references(
    items: &mut [Incoming],
    naming: TagNaming,
    references: &[Vec<(u32, String)>],
    extension: impl Fn(u32) -> Option<String>,
    in_kit: impl Fn(&str) -> bool,
    in_source: impl Fn(&str) -> bool,
) -> ReferenceCheck {
    let stem_key = |group: u32, rel: &str| (group, key_identity(naming.reference(rel)));
    let supplied = |items: &[Incoming]| -> HashSet<(u32, String)> {
        items.iter().map(|item| stem_key(item.group_tag, &item.rel)).collect()
    };
    let mut set = supplied(items);
    let all = || references.iter().flatten();
    // A reference that holds a name alone says nothing of a folder.
    let expected_prefix = if naming == TagNaming::GroupFolder
        || all().any(|(group, path)| set.contains(&(*group, key_identity(path))))
    {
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
            let expected = naming.tag_path(path, &ext);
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
    }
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
                let vote = votes.entry(key[..split].to_owned()).or_insert_with(|| (0, path[..split].to_owned()));
                vote.0 += 1;
            }
            cut = split + 1;
        }
    }
    // A tie goes to the shallowest prefix, then the first by name, rather
    // than to whichever the map happened to visit last.
    votes
        .into_iter()
        .max_by(|(a_key, (a_count, _)), (b_key, (b_count, _))| {
            a_count
                .cmp(b_count)
                .then_with(|| b_key.matches('\\').count().cmp(&a_key.matches('\\').count()))
                .then_with(|| b_key.cmp(a_key))
        })
        .map(|(_, (_, prefix))| prefix)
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
    naming: TagNaming,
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
    let mut targets = HashSet::new();
    for (item, choice) in items.iter().zip(choices) {
        // Checked again here, as the last step before anything is written.
        if !tag_path::stays_inside(&item.target_rel) {
            return Err(outside_the_kit(&item.target_rel));
        }
        // The clash scan looks at the disk only, so two incoming tags with
        // one target both read as no clash, and the later would silently
        // replace the earlier.
        if !targets.insert(key_identity(&item.target_rel)) {
            return Err(format!("Two incoming tags would both be copied to {}", item.target_rel));
        }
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
                let rel = keep_both_name(&item.target_rel, naming, kit_tags_root, &reserved)?;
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
    naming: TagNaming,
    kit_tags_root: &Path,
    reserved: &HashSet<String>,
) -> Result<String, String> {
    let (stem, extension) = naming.split(rel);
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
            if naming == TagNaming::GroupFolder {
                check_name(naming.reference(&candidate))?;
            }
            return Ok(candidate);
        }
    }
    Err(format!("No free name was found to keep both copies of {rel}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn two_incoming_tags_with_one_target_are_refused() {
        let item = |source: &str, target: &str| Incoming {
            source: PathBuf::from(source),
            rel: target.to_owned(),
            target_rel: target.to_owned(),
            group_tag: 1,
            clash: Clash::None,
        };
        let items = [item("a", r"objects\a.weapon"), item("b", r"Objects\A.weapon")];
        let error = plan(&items, &[None, None], TagNaming::Extension, Path::new("kit")).unwrap_err();
        assert!(error.contains("both be copied"), "{error}");
    }

    #[test]
    fn a_tied_reference_prefix_goes_to_the_shallowest() {
        let item = |rel: &str| Incoming {
            source: PathBuf::new(),
            rel: rel.to_owned(),
            target_rel: rel.to_owned(),
            group_tag: 1,
            clash: Clash::None,
        };
        let items = [item(r"b\x.weapon"), item(r"x.weapon")];
        let references = [(1, r"a\b\x".to_owned())];
        assert_eq!(expected_prefix(&items, references.iter()), Some("a".to_owned()));
    }

    /// A kit root typed in one letter case and a picked folder in another
    /// still give the folder's own tag path, and a root spelled the way the
    /// picked path spells it, not the whole tags folder.
    #[test]
    fn a_folder_picked_in_another_letter_case_is_measured_from_its_kit() {
        let kit = PathBuf::from("Kits").join("H3EK").join("tags");
        let picked = PathBuf::from("Kits").join("H3EK").join("Tags").join("objects");
        let layout = source_layout(&picked, std::slice::from_ref(&kit));
        assert_eq!(layout.tags_root, PathBuf::from("Kits").join("H3EK").join("Tags"));
        assert_eq!(layout.picked_rel(), "objects");
        assert!(layout.picked.strip_prefix(&layout.tags_root).is_ok());
    }

    struct Folders(crate::core::test_kits::TempDirGuard);
    impl Folders {
        fn new() -> Self {
            Self(crate::core::test_kits::guarded_temp_dir("kit-import"))
        }
        /// `rel`, with `\` between its folders as tag paths have, under the
        /// temp folder on every host.
        fn at(&self, rel: &str) -> PathBuf {
            self.0.join(tag_path::to_relative(rel))
        }
        fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
            let path = self.at(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
            path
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
        let picked = folders.at("download\\tags\\objects\\rifle");
        let layout = source_layout(&picked, &[]);
        assert_eq!(layout.tags_root, folders.at("download\\tags"));
        assert_eq!(layout.picked_rel(), "objects\\rifle");
    }

    #[test]
    fn a_package_with_tags_and_data_brings_its_tags_folder() {
        let folders = Folders::new();
        folders.write("package\\Tags\\objects\\rifle.weapon", b"x");
        folders.write("package\\data\\objects\\rifle.tif", b"x");
        let layout = source_layout(&folders.at("package"), &[]);
        assert_eq!(layout.tags_root, folders.at("package\\Tags"));
        assert_eq!(layout.picked, layout.tags_root);
        assert_eq!(layout.picked_rel(), "");
    }

    #[test]
    fn a_configured_kit_wins_over_a_folder_merely_called_tags() {
        let folders = Folders::new();
        folders.write("kit\\tags\\levels\\tags\\a.scenario", b"x");
        let picked = folders.at("kit\\tags\\levels\\tags");
        let kit = folders.at("kit\\tags");
        assert_eq!(source_layout(&picked, std::slice::from_ref(&kit)).tags_root, kit);
        // Without the kit, the closest `tags` folder is the picked one itself.
        assert_eq!(source_layout(&picked, &[]).tags_root, picked);
    }

    #[test]
    fn a_loose_folder_keeps_its_own_name() {
        let folders = Folders::new();
        folders.write("downloads\\cool_rifle\\rifle.weapon", b"x");
        let layout = source_layout(&folders.at("downloads\\cool_rifle"), &[]);
        assert_eq!(layout.picked_rel(), "cool_rifle");
    }

    /// A typed destination, or a reference, that climbs out of the kit is
    /// refused before anything is written, by the scan and again by the plan.
    #[test]
    fn a_destination_that_climbs_out_of_the_kit_is_refused() {
        let folders = Folders::new();
        let kit = folders.at("kit\\tags");
        fs::create_dir_all(&kit).unwrap();
        for to in ["..\\..\\evil", "objects\\..\\..\\evil", "C:\\evil"] {
            let tags = vec![tag(&folders, "objects\\rifle.weapon", b"x")];
            let error = scan(tags, "objects", to, &kit, &|| false).unwrap_err();
            assert!(error.contains("outside the kit's tags folder"), "{to}: {error}");
        }
        let escaping = Incoming {
            source: folders.write("source\\tags\\a.weapon", b"x"),
            rel: "a.weapon".to_owned(),
            target_rel: "..\\a.weapon".to_owned(),
            group_tag: 1,
            clash: Clash::None,
        };
        assert!(plan(&[escaping], &[None], TagNaming::Extension, &kit).is_err());
        assert!(!folders.at("kit\\evil").exists() && !folders.at("evil").exists());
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
        let kit = folders.at("kit\\tags");
        folders.write("kit\\tags\\objects\\same.weapon", b"same");
        folders.write("kit\\tags\\objects\\Other.weapon", b"old");
        fs::create_dir_all(kit.join(tag_path::to_relative("objects\\folder.weapon"))).unwrap();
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
        let kit = folders.at("kit\\tags");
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
        assert!(plan(&items, &choices, TagNaming::Extension, &kit).is_err(), "an unanswered clash blocks the plan");
        choices[unanswered] = answer;

        let planned = plan(&items, &choices, TagNaming::Extension, &kit).unwrap();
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
            TagNaming::Extension,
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
        let check = check_references(&mut items, TagNaming::Extension, &references, extension, |_| false, |_| false);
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
            TagNaming::Extension,
            &[references, vec![]],
            extension,
            |path| path == "objects\\weapons\\rifle\\rifle.render_model",
            |_| false,
        );
        assert_eq!(check, ReferenceCheck::default());
        assert_eq!(items[0].rel, "rifle\\rifle.weapon");
    }

    #[test]
    fn keep_both_never_takes_a_name_another_incoming_tag_will_use() {
        let folders = Folders::new();
        let kit = folders.at("kit\\tags");
        fs::create_dir_all(&kit).unwrap();
        let reserved = HashSet::from([key_identity("a\\rifle_2.weapon")]);
        assert_eq!(
            keep_both_name("a\\rifle.weapon", TagNaming::Extension, &kit, &reserved).unwrap(),
            "a\\rifle_3.weapon"
        );
    }
}
