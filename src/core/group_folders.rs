//! How the 1999 Halo CE tools keep tags: each group in a folder of its own
//! (`models\cyborg`, `units.bipeds\cyborg`), the file without an extension.
//! A reference holds the name alone (`cyborg`); its group names the folder.
//!
//! Every other game's tag is `<path>.<group>`. What turns a file into a tag's
//! name, or a reference into its file, asks here first.

use std::path::{Path, PathBuf};

use super::game::GameId;
use super::group_hierarchy::bundled_group_hierarchy;
use super::tag_key::rel_within;
use super::tag_path;

/// Whether `game`'s tags are kept in group folders.
pub(crate) fn keeps_group_folders(game: Option<GameId>) -> bool {
    game == Some(GameId::HaloCeSpeartest)
}

/// The name of the tag whose file is `path` under the tags folder, when
/// `path` is a group folder's: `cyborg` of `models\cyborg`, for the group
/// `models`. A name can hold a dot (`islands\st.marcus`), so a file is told
/// from another game's by its extension not being its group.
pub(crate) fn name_in_group_folder<'a>(path: &'a str, group_name: &str) -> Option<&'a str> {
    let (folder, name) = path.split_once(tag_path::SEPARATOR)?;
    let extended = tag_path::split_extension(name).is_some_and(|(_, extension)| extension.eq_ignore_ascii_case(group_name));
    (folder.eq_ignore_ascii_case(group_name) && !name.is_empty() && !extended).then_some(name)
}

/// What the folders of a 1999 kit say when they would be renamed or moved.
pub(crate) const GROUP_FOLDER_MESSAGE: &str = "A folder of a 1999 Halo CE kit is the group of the tags in it, so it can't be renamed, moved or copied within the kit.";

/// The longest name, in bytes, a 1999 tag has: its file header and every
/// reference to it hold 32, one of them the NUL.
const LONGEST_NAME: usize = 31;

/// How a game names its tag files, and what a reference holds of that name.
/// Tag paths here are relative to the tags folder, as the browser lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TagNaming {
    /// `<path>.<group>`; a reference holds the path.
    Extension,
    /// `<group>\<name>`, the 1999 tools'; a reference holds the name.
    GroupFolder,
}

impl TagNaming {
    pub(crate) fn of(game: Option<GameId>) -> Self {
        if keeps_group_folders(game) { Self::GroupFolder } else { Self::Extension }
    }

    /// How the tag listed at `path`, of the group `group_name`, is named.
    pub(crate) fn of_listed(path: &str, group_name: Option<&str>) -> Self {
        match group_name.and_then(|group| name_in_group_folder(path, group)) {
            Some(_) => Self::GroupFolder,
            None => Self::Extension,
        }
    }

    /// A tag path without its extension, and the extension if it has one. The
    /// 1999 tools' have none: a dot is part of the name.
    pub(crate) fn split(self, path: &str) -> (&str, Option<&str>) {
        match self {
            Self::Extension => tag_path::split_extension(path).map_or((path, None), |(stem, extension)| (stem, Some(extension))),
            Self::GroupFolder => (path, None),
        }
    }

    /// What a reference to the tag at `path` holds.
    pub(crate) fn reference(self, path: &str) -> &str {
        match self {
            Self::Extension => tag_path::without_extension(path),
            Self::GroupFolder => path.split_once(tag_path::SEPARATOR).map_or(path, |(_, name)| name),
        }
    }

    /// The tag path a reference to `reference`, of the group `group_name`,
    /// names: the inverse of [`Self::reference`].
    pub(crate) fn tag_path(self, reference: &str, group_name: &str) -> String {
        match self {
            Self::Extension => format!("{reference}.{group_name}"),
            Self::GroupFolder => tag_path::join(group_name, reference),
        }
    }

    /// The name of the group the tag at `path` is of, by its path.
    pub(crate) fn group_name(self, path: &str) -> Option<&str> {
        match self {
            Self::Extension => tag_path::split_extension(path).map(|(_, extension)| extension),
            Self::GroupFolder => path.split_once(tag_path::SEPARATOR).map(|(folder, _)| folder),
        }
    }

    /// Why a tag of `group_tag` can't be the file `path`, if it can't. Only a
    /// 1999 tag's path says anything about it: it is in its group's folder,
    /// under a name its header and references can hold.
    pub(crate) fn check_file(self, path: &str, group_tag: u32) -> Result<(), String> {
        if self == Self::Extension {
            return Ok(());
        }
        let groups = bundled_group_hierarchy(Some(GameId::HaloCeSpeartest));
        let folder = groups
            .name(group_tag)
            .ok_or_else(|| format!("The 1999 Halo CE tools have no tag group for {path}"))?;
        check_in_folder(path, folder)
    }

    /// Why the files of a kit at `root` can't each be moved or copied from the
    /// first path to the second, if one can't. Asked before any changes.
    pub(crate) fn check_moves<'a>(
        self,
        root: &Path,
        files: impl IntoIterator<Item = (&'a Path, &'a Path)>,
    ) -> Result<(), String> {
        if self == Self::Extension {
            return Ok(());
        }
        for (source, target) in files {
            if source.is_dir() {
                return Err(GROUP_FOLDER_MESSAGE.to_owned());
            }
            let inside = |path: &Path| {
                rel_within(path, root).ok_or_else(|| format!("{} is outside the tags folder", path.display()))
            };
            let (from, to) = (inside(source)?, inside(target)?);
            check_in_folder(&to, from.split_once(tag_path::SEPARATOR).map_or("", |(folder, _)| folder))?;
        }
        Ok(())
    }
}

/// Why `path` can't be a 1999 tag in the group folder `folder`.
fn check_in_folder(path: &str, folder: &str) -> Result<(), String> {
    match path.split_once(tag_path::SEPARATOR) {
        Some((own, name)) if own.eq_ignore_ascii_case(folder) && !name.contains(tag_path::SEPARATOR) => check_name(name),
        _ => Err(format!(
            "{path} is not directly in the {folder} folder. A 1999 Halo CE tag stays in its group's folder, because \
             a reference to it holds only its name."
        )),
    }
}

/// Why a 1999 tag can't be called `name`, if it can't.
pub(crate) fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("Enter a tag name".to_owned());
    }
    if name.len() > LONGEST_NAME {
        return Err(format!(
            "A 1999 Halo CE tag's name is at most {LONGEST_NAME} bytes, and {name} is {}",
            name.len()
        ));
    }
    if name.ends_with([' ', '.']) || name.chars().any(|c| c.is_control() || tag_path::is_windows_invalid_file_char(c)) {
        return Err(format!("Windows can't have a file named {name}"));
    }
    if tag_path::is_windows_device_name(name) {
        return Err(format!("The name {name} is reserved by Windows"));
    }
    Ok(())
}

/// Whether the file at `path` is a tag of the 1999 tools.
pub(crate) fn file_is_speartest_tag(path: &Path) -> bool {
    use std::io::Read as _;

    let mut header = [0; 64];
    std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut header)).is_ok()
        && path.file_name().and_then(|name| name.to_str()).is_some_and(|name| is_speartest_file(&header, name))
}

/// The tags folder of the 1999 kit `picked` is of: `picked` itself, or the
/// folder its group folder is in, for one of those or a tag.
pub(crate) fn speartest_tags_folder(picked: &Path) -> Option<PathBuf> {
    if picked.is_file() {
        return file_is_speartest_tag(picked).then(|| picked.parent()?.parent().map(Path::to_path_buf)).flatten();
    }
    if folder_holds_speartest_tags(picked) {
        return Some(picked.to_owned());
    }
    let groups = bundled_group_hierarchy(Some(GameId::HaloCeSpeartest));
    let group = picked.file_name().and_then(|name| name.to_str()).and_then(|name| groups.group_named(name));
    group.and(picked.parent()).filter(|parent| folder_holds_speartest_tags(parent)).map(Path::to_path_buf)
}

/// The file a reference to `name` of `group_tag` names under `tags`, unchecked.
/// `extension` is the group's in every game but the 1999 one.
pub(crate) fn reference_file(tags: &Path, game: Option<GameId>, group_tag: u32, name: &str, extension: &str) -> PathBuf {
    if keeps_group_folders(game)
        && let Some(folder) = bundled_group_hierarchy(game).name(group_tag)
    {
        return tag_path::resolve_tag_path(&tags.join(folder), name, "");
    }
    tag_path::resolve_tag_path(tags, name, extension)
}

/// Whether `root` holds the 1999 tools' tags: a folder named for one of their
/// groups, with a tag file of theirs in it ([`is_speartest_file`]). Nothing
/// else tells these folders, whose names are the user's own.
pub(crate) fn folder_holds_speartest_tags(root: &Path) -> bool {
    let groups = bundled_group_hierarchy(Some(GameId::HaloCeSpeartest));
    groups.groups().any(|group| {
        let Ok(files) = std::fs::read_dir(root.join(&group.name)) else {
            return false;
        };
        // The first few are enough: a stray file (`.DS_Store`) may come first.
        files.flatten().filter(|file| file.file_type().is_ok_and(|kind| kind.is_file())).take(8).any(|file| file_is_speartest_tag(&file.path()))
    })
}

/// Whether the file `name` with this header is a tag of the 1999 tools. They
/// signed it as every later Halo CE tool does, and also put the tag's name at
/// its start, which is its file's: no later tag's is, its file having an
/// extension.
fn is_speartest_file(header: &[u8; 64], name: &str) -> bool {
    use blam_tags::tag_files::single_tag_file::{TagFileHeader, TagFileKind};
    use blam_tags::tag_files::tag_files_dx9::ClassicEngine;

    let halo_ce = matches!(TagFileHeader::kind_of(header), Some(TagFileKind::Classic { engine: ClassicEngine::HaloCe, .. }));
    let stored = header[4..36].split(|&byte| byte == 0).next().unwrap_or_default();
    halo_ce && !name.is_empty() && stored == name.as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_1999_tag_holds_its_files_name() {
        let mut header = [0; 64];
        header[36..40].copy_from_slice(b"mode");
        header[60..].copy_from_slice(b"blam");
        assert!(!is_speartest_file(&header, "cyborg"), "a later Halo CE tag holds no name");
        header[4..10].copy_from_slice(b"cyborg");
        assert!(is_speartest_file(&header, "cyborg"));
        assert!(!is_speartest_file(&header, "cyborg.model"));
        header[60..].copy_from_slice(b"mlab");
        assert!(!is_speartest_file(&header, "cyborg"), "not a Halo CE tag");
    }

    #[test]
    fn a_group_folder_and_not_an_extension_names_the_tag() {
        assert_eq!(name_in_group_folder(r"models\cyborg", "models"), Some("cyborg"));
        assert_eq!(name_in_group_folder(r"units.bipeds\cyborg", "units.bipeds"), Some("cyborg"));
        assert_eq!(name_in_group_folder(r"islands\st.marcus", "islands"), Some("st.marcus"));
        // Another game's tag in a folder that happens to be named for its group.
        assert_eq!(name_in_group_folder(r"scenery\rock.scenery", "scenery"), None);
        assert_eq!(name_in_group_folder(r"objects\rock.scenery", "scenery"), None);
        assert_eq!(name_in_group_folder("models", "models"), None);
    }

    #[test]
    fn a_1999_tag_stays_in_its_groups_folder_under_a_name_that_fits() {
        let naming = TagNaming::GroupFolder;
        let model = u32::from_be_bytes(*b"mode");
        assert_eq!(naming.check_file(r"models\st.marcus", model), Ok(()));
        assert_eq!(naming.check_file(&format!(r"models\{}", "a".repeat(31)), model), Ok(()));
        for refused in [
            r"units\cyborg",
            r"models\old\cyborg",
            "cyborg",
            r"models\",
            r"models\con",
            r"models\what?",
            r"models\cyborg.",
            format!(r"models\{}", "a".repeat(32)).as_str(),
        ] {
            assert!(naming.check_file(refused, model).is_err(), "{refused}");
        }
        assert_eq!(TagNaming::Extension.check_file(r"any\where.model", model), Ok(()));
    }

    #[test]
    fn a_dot_ends_the_name_only_where_a_group_follows_it() {
        let (extension, folder) = (TagNaming::Extension, TagNaming::GroupFolder);
        assert_eq!(extension.split(r"objects\rock.scenery"), (r"objects\rock", Some("scenery")));
        assert_eq!(folder.split(r"islands\st.marcus"), (r"islands\st.marcus", None));
        for (naming, path, reference, group) in [
            (extension, r"objects\rock.scenery", r"objects\rock", "scenery"),
            (folder, r"islands\st.marcus", "st.marcus", "islands"),
        ] {
            assert_eq!(naming.reference(path), reference);
            assert_eq!(naming.group_name(path), Some(group));
            assert_eq!(naming.tag_path(reference, group), path);
        }
    }

    #[test]
    fn a_reference_is_looked_for_in_its_groups_folder() {
        let tags = Path::new("tags");
        let biped = u32::from_be_bytes(*b"bipd");
        assert_eq!(
            reference_file(tags, Some(GameId::HaloCeSpeartest), biped, "st.marcus", "units.bipeds"),
            tags.join("units.bipeds").join("st.marcus")
        );
        assert_eq!(reference_file(tags, Some(GameId::Halo3), biped, "elite", "biped"), tags.join("elite.biped"));
    }
}
