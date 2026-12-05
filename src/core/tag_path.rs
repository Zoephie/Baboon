//! Tag paths: the names the games give tags, such as
//! `objects\characters\elite\elite`, separated by `\` on every host.
//!
//! A tag path is shown, compared, stored and handed to the kit's tools in this
//! form. It becomes a filesystem path only where a file is read or written,
//! through [`resolve_tag_path`] or [`to_relative`], and a filesystem path
//! becomes a tag path through [`relative_tag_path`]. Nothing else converts
//! between the two.

use std::path::PathBuf;

pub(crate) use blam_tags::paths::{relative_tag_path, resolve_tag_path};

/// The path relative to the tags folder that a tag path (or a folder's) names.
pub(crate) fn to_relative(path: &str) -> PathBuf {
    segments(path).collect()
}

/// The separator between a tag path's folders and its name.
pub(crate) const SEPARATOR: char = '\\';

/// The folder a tag path is in, or `None` for a tag at the top of the tags
/// folder: `objects\props\crate` is in `objects\props`.
pub(crate) fn parent(path: &str) -> Option<&str> {
    path.rsplit_once(SEPARATOR).map(|(parent, _)| parent)
}

/// Whether `path` is the folder `folder` or beneath it: `objects\props`
/// holds `objects\props\crate` but not `objects\props_old`. Letter case
/// counts, so callers compare lowercased keys. An empty `folder` holds only
/// the empty path, not the whole tags folder: a caller that means the top of
/// the tags folder tests for it first.
pub(crate) fn is_within(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with(SEPARATOR))
}

/// What follows `folder` in `path` when `path` is that folder or beneath it,
/// ignoring ASCII letter case and comparing whole segments: in
/// `objects\Props\crate`, `objects\props` leaves `crate`, and
/// `objects\prop` leaves nothing. `Some("")` when `path` is the folder
/// itself. For names whose case a source does not keep consistent, such as a
/// cache's against the browser's spelling of the same folder.
pub(crate) fn strip_folder_ignore_case<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    let folder = folder.trim_end_matches(SEPARATOR);
    let head = path.get(..folder.len())?;
    if !head.eq_ignore_ascii_case(folder) {
        return None;
    }
    let rest = &path[folder.len()..];
    if rest.is_empty() {
        Some(rest)
    } else if folder.is_empty() {
        Some(path)
    } else {
        rest.strip_prefix(SEPARATOR)
    }
}

/// Whether `path` stays inside the folder it is relative to, on every host:
/// no `.` or `..` segment, nothing that names a drive (`C:`) or starts at a
/// root, and no `/`, which macOS and Linux would split on. Everything that
/// turns a typed or read tag path into a file to write checks this first.
///
/// Each segment must also be a name Windows can create: none of `<>"|?*`,
/// no control characters, no trailing `.` or space, and no device name
/// (`CON`, `NUL`, `COM1`, ...) with or without an extension, which opens the
/// device instead of a file.
pub(crate) fn stays_inside(path: &str) -> bool {
    !path.starts_with(SEPARATOR)
        && !path.starts_with('/')
        && segments(path).all(|segment| {
            let trimmed = segment.trim();
            trimmed != "." && trimmed != ".." && !segment.contains([':', '/']) && segment_is_portable(segment)
        })
}

/// Whether Windows can create a file or folder named `segment`.
fn segment_is_portable(segment: &str) -> bool {
    // `:` and `/` are refused before this, with the other path rules, and
    // `\` separates segments, so none of them reaches here.
    if segment.ends_with(['.', ' '])
        || segment.chars().any(|c| c.is_control() || is_windows_invalid_file_char(c))
    {
        return false;
    }
    !is_windows_device_name(segment)
}

/// Whether Windows refuses `c` anywhere in a file name: the path separators,
/// the drive colon and the wildcard and redirection characters. Control
/// characters are refused too, and callers that care check them apart.
pub(crate) fn is_windows_invalid_file_char(c: char) -> bool {
    matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
}

/// Whether Windows reserves `name` for a device (`CON`, `NUL`, `COM1`, ...,
/// with or without an extension): the engine's rule, under the name the app
/// already calls it by.
pub(crate) use blam_tags::paths::is_windows_reserved_name as is_windows_device_name;

/// `value` after `prefix`, when it starts with it in any ASCII letter case,
/// as tag paths and the containers' package paths are compared. `None`, not
/// a panic, when `prefix`'s length falls inside one of `value`'s characters.
pub(crate) fn strip_prefix_ignore_ascii_case<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    value
        .get(..prefix.len())
        .filter(|candidate| candidate.eq_ignore_ascii_case(prefix))
        .map(|_| &value[prefix.len()..])
}

/// A tag path as two spellings of one tag compare: `\` separators, ASCII
/// letter case folded. `Objects/Props\Crate` and `objects\props\crate`
/// are the same. For comparing; never written.
pub(crate) fn comparable(path: &str) -> String {
    path.replace('/', "\\").to_ascii_lowercase()
}

/// A tag path's last segment: `objects\props\crate` is `crate`.
pub(crate) fn name(path: &str) -> &str {
    path.rsplit_once(SEPARATOR).map_or(path, |(_, name)| name)
}

/// A tag path split before the extension its name ends in, or `None` when it
/// has none: `levels\a10.old\foo.scenario` is `levels\a10.old\foo` and
/// `scenario`. A dot in a folder, or one that starts the name, is not an
/// extension.
pub(crate) fn split_extension(path: &str) -> Option<(&str, &str)> {
    let start = path.rfind(SEPARATOR).map_or(0, |separator| separator + 1);
    match path[start..].rfind('.') {
        Some(dot) if dot > 0 => Some((&path[..start + dot], &path[start + dot + 1..])),
        _ => None,
    }
}

/// A tag path without the extension its name ends in, if it has one. A dot in
/// a folder, or one that starts the name, is not an extension.
pub(crate) fn without_extension(path: &str) -> &str {
    split_extension(path).map_or(path, |(stem, _)| stem)
}

/// A tag path's folders and name, with empty segments skipped.
pub(crate) fn segments(path: &str) -> impl DoubleEndedIterator<Item = &str> {
    path.split(SEPARATOR).filter(|segment| !segment.is_empty())
}

/// `name` inside the folder `parent`; an empty `parent` is the top of the
/// tags folder.
pub(crate) fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}{SEPARATOR}{name}")
    }
}

/// The Unreal path a Campaign Evolved pak files a tag path under, beneath its
/// `Tags` root: `objects\crate` is `objects/crate`. Unreal separates with `/`.
pub(crate) fn to_unreal(path: &str) -> String {
    segments(path).collect::<Vec<_>>().join("/")
}

/// The tag path for an Unreal path beneath a Campaign Evolved pak's `Tags`
/// root: the inverse of [`to_unreal`].
pub(crate) fn from_unreal(path: &str) -> String {
    path.split('/').filter(|segment| !segment.is_empty()).collect::<Vec<_>>().join("\\")
}

/// A tag path a person typed. Typing `/` is accepted and means `\`: this is
/// the one place input in either form is taken, and it never leaves here.
pub(crate) fn from_input(text: &str) -> String {
    text.replace('/', "\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_spellings_of_one_tag_compare_the_same() {
        assert_eq!(comparable("Objects/Props\\Crate"), "objects\\props\\crate");
        assert_eq!(comparable("objects\\props\\crate"), comparable("OBJECTS/PROPS/CRATE"));
        assert_ne!(comparable("objects\\props\\crate"), comparable("objects\\props\\crates"));
    }

    #[test]
    fn a_folder_strips_whole_segments_whatever_their_case() {
        assert_eq!(strip_folder_ignore_case("objects\\Props\\crate", "objects\\props"), Some("crate"));
        assert_eq!(strip_folder_ignore_case("objects\\props\\crate", "OBJECTS\\PROPS\\"), Some("crate"));
        assert_eq!(strip_folder_ignore_case("objects\\props", "objects\\props"), Some(""));
        assert_eq!(strip_folder_ignore_case("objects\\props_old\\crate", "objects\\props"), None);
        assert_eq!(strip_folder_ignore_case("objects", "objects\\props"), None);
        assert_eq!(strip_folder_ignore_case("objects\\crate", ""), Some("objects\\crate"));
    }

    #[test]
    fn a_path_that_climbs_names_a_drive_or_starts_at_a_root_leaves_its_folder() {
        assert!(stays_inside("objects\\weapons\\rifle.weapon"));
        assert!(stays_inside("sky_1.0.weapon"));
        assert!(stays_inside(""));
        for escaping in [
            "..\\..\\evil",
            "objects\\..\\..\\evil",
            "objects\\ .. \\evil",
            ".\\objects",
            "C:\\evil",
            "\\evil",
            "/evil",
            "objects/../evil",
        ] {
            assert!(!stays_inside(escaping), "{escaping}");
        }
    }

    /// The device names in any case, before the first dot and ignoring
    /// trailing spaces there; names that only start like one are not.
    #[test]
    fn windows_device_names_are_told_apart_from_names_that_start_like_one() {
        for device in ["CON", "con.json", "Nul .txt", "lpt9", "COM1.weapon", "aux"] {
            assert!(is_windows_device_name(device), "{device}");
        }
        for name in ["console", "com0", "com10", "lpt", "nul_box", "x.con"] {
            assert!(!is_windows_device_name(name), "{name}");
        }
    }

    #[test]
    fn a_name_windows_cannot_create_or_that_opens_a_device_is_refused() {
        for bad in [r"objects\con", r"objects\NUL.weapon", r"com1\x", "lpt9.bitmap", r"a\b?.weapon", r"trailing.\x", r"space \x", "a*b"] {
            assert!(!stays_inside(bad), "{bad}");
        }
        for good in [r"objects\console.weapon", r"com10\x", r"conduit\nul_box.scenery", "lpt0.bitmap"] {
            assert!(stays_inside(good), "{good}");
        }
    }

    #[test]
    fn a_tag_path_splits_on_backslash_only() {
        assert_eq!(parent("objects\\props\\crate"), Some("objects\\props"));
        assert_eq!(parent("crate"), None);
        assert_eq!(name("objects\\props\\crate"), "crate");
        assert_eq!(name("crate"), "crate");
        assert_eq!(segments("objects\\props\\crate").collect::<Vec<_>>(), ["objects", "props", "crate"]);
        assert_eq!(join("objects\\props", "crate"), "objects\\props\\crate");
        assert_eq!(join("", "crate"), "crate");
        assert_eq!(to_unreal("objects\\props\\crate"), "objects/props/crate");
        assert_eq!(from_unreal("objects/props/crate"), "objects\\props\\crate");
        assert_eq!(without_extension("objects\\props\\crate.scenery"), "objects\\props\\crate");
        assert_eq!(without_extension("levels\\v1.2\\rock"), "levels\\v1.2\\rock");
        assert_eq!(without_extension("objects\\.hidden"), "objects\\.hidden");
        assert_eq!(split_extension("levels\\a10.old\\foo.scenario"), Some(("levels\\a10.old\\foo", "scenario")));
        assert_eq!(split_extension("levels\\a10.old\\foo"), None);
        assert_eq!(split_extension("objects\\.hidden"), None);
        assert_eq!(split_extension("crate.scenery"), Some(("crate", "scenery")));
        assert_eq!(to_relative("objects\\props"), PathBuf::from("objects").join("props"));
        assert_eq!(relative_tag_path(&to_relative("objects\\props")), "objects\\props");
        // `/` is not a separator in a tag path, only in what a person types.
        assert_eq!(name("objects/props/crate"), "objects/props/crate");
        assert_eq!(from_input("objects/props/crate"), "objects\\props\\crate");
    }
}
