//! Entry keys: the strings that name a tag in the browser, the document set,
//! sessions, keyword sidecars, favourites and the index database.
//!
//! A key's spelling is a file format, so every kind is built here and nowhere
//! else, and read back here too; the tests in `core::source::index` pin every
//! spelling.

use std::path::Path;

use blam_tags::format_group_tag;

/// A loose tag file's key: `file:` and the path exactly as displayed. Never
/// normalized: the path is the root as the user gave it joined with what the
/// walk found, so it can mix separators, and splitting it on `:` breaks drive
/// letters.
pub(crate) fn file_entry_key(path: &Path) -> String {
    format!("file:{}", path.display())
}

/// A loose folder's key, for the keywords it carries: `folder:` and the
/// folder's path as a tag's under it is spelled, `relative` (`a\b`, or
/// empty for the root) joined to the root.
pub(crate) fn folder_entry_key(root: &Path, relative: &str) -> String {
    if relative.is_empty() {
        return format!("{FOLDER_KEY_PREFIX}{}", root.display());
    }
    format!("{FOLDER_KEY_PREFIX}{}", root.join(relative).display())
}

/// What starts every folder key.
pub(crate) const FOLDER_KEY_PREFIX: &str = "folder:";

/// Which file a key names, for telling whether two keys are the same tag:
/// tag paths and Windows paths ignore letter case, and a key can spell its
/// separators either way. Only for comparing; never saved.
pub(crate) fn key_identity(key: &str) -> String {
    key.replace('/', "\\").to_ascii_lowercase()
}

/// Which file `path` names, as [`key_identity`] has it: separators and ASCII
/// letter case aside, as tag paths compare, and a Windows verbatim prefix
/// aside too ([`without_verbatim_prefix`]), so a canonicalized root is the
/// same folder as the plain one a profile stores. For telling paths apart;
/// never saved.
pub(crate) fn path_identity(path: &std::path::Path) -> String {
    key_identity(&without_verbatim_prefix(path).to_string_lossy())
}

/// `path` without a Windows verbatim prefix (`\\?\C:\…`, `\\?\UNC\…`), the
/// spelling `canonicalize` returns. Done on path components rather than on
/// the displayed text, which replaced any bytes that weren't valid UTF-8, so
/// such a path no longer named its folder. Unchanged elsewhere.
pub(crate) fn without_verbatim_prefix(path: &Path) -> std::path::PathBuf {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut components = path.components();
        if let Some(Component::Prefix(prefix)) = components.next() {
            let plain = match prefix.kind() {
                Prefix::VerbatimDisk(letter) => Some(std::path::PathBuf::from(format!("{}:", char::from(letter)))),
                Prefix::VerbatimUNC(server, share) => {
                    let mut unc = std::ffi::OsString::from(r"\\");
                    unc.push(server);
                    unc.push(r"\");
                    unc.push(share);
                    Some(std::path::PathBuf::from(unc))
                }
                _ => None,
            };
            if let Some(mut plain) = plain {
                // The rest starts at the root, which keeps the new prefix.
                plain.push(components.as_path());
                return plain;
            }
        }
    }
    path.to_path_buf()
}

/// `path` relative to `root`, or `None` when it is not `root` or inside it.
///
/// Compared component by component in any ASCII letter case, as
/// [`path_identity`] compares: a folder picker or a typed path can spell a
/// folder differently from the root a kit stored (`d:\h3ek\tags` against
/// `D:\H3EK\Tags`), and `Path::strip_prefix` would call those unrelated.
pub(crate) fn path_relative_to(path: &Path, root: &Path) -> Option<std::path::PathBuf> {
    let mut rest = path.components();
    for wanted in root.components() {
        let found = rest.next()?;
        if !found.as_os_str().eq_ignore_ascii_case(wanted.as_os_str()) {
            return None;
        }
    }
    Some(rest.as_path().to_path_buf())
}

/// `path` below `root` as a tag path (`\`-separated, empty for `root`
/// itself), or `None` when it is not `root` or inside it.
///
/// Compared segment by segment as [`path_relative_to`] compares, never by
/// slicing `path` at the root's byte length, which panicked on a root
/// spelled in other letter case outside ASCII.
pub(crate) fn rel_within(path: &Path, root: &Path) -> Option<String> {
    path_relative_to(path, root).map(|rel| crate::core::tag_path::relative_tag_path(&rel))
}

/// Whether `path` is `root` or inside it, letter case aside; see
/// [`path_relative_to`].
pub(crate) fn path_within(path: &Path, root: &Path) -> bool {
    path_relative_to(path, root).is_some()
}

/// A monolithic cache tag's key: its group with trailing spaces trimmed (`rm`
/// for `rm  `) and its name as the cache stores it, backslashes included.
pub(crate) fn cache_entry_key(group_tag: u32, name: &str) -> String {
    format!("cache:{}:{name}", format_group_tag(group_tag))
}

/// A Campaign Evolved container tag's key: the container's label and the
/// payload path in its original case.
pub(crate) fn container_entry_key(chunk_label: &str, rel_path: &str) -> String {
    format!("ublock:{chunk_label}:{rel_path}")
}

/// A new Campaign Evolved tag's key, before it has a container: `newtag:` and
/// its package path. Prefixed so it cannot collide with a mounted container
/// tag's key.
pub(crate) fn new_tag_entry_key(package: &str) -> String {
    format!("newtag:{package}")
}

/// The path a loose tag's key names, or `None` for any other kind of key.
pub(crate) fn file_key_path(key: &str) -> Option<&Path> {
    key.strip_prefix("file:").map(Path::new)
}

/// How a key reads to a person: a loose tag's path, or any other key as it is.
pub(crate) fn key_label(key: &str) -> &str {
    key.strip_prefix("file:").unwrap_or(key)
}

/// Whether two keys name the same tag: `file:` keys hold paths, which
/// Windows compares without case.
pub(crate) fn same_entry_key(a: &str, b: &str) -> bool {
    #[cfg(windows)]
    {
        a.eq_ignore_ascii_case(b)
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_spelled_in_another_letter_case_is_still_within_its_root() {
        let root = Path::new("/Kits/H3EK/Tags");
        assert!(path_within(Path::new("/kits/h3ek/tags/objects"), root));
        assert_eq!(
            path_relative_to(Path::new("/kits/h3ek/tags/objects/sky"), root),
            Some(Path::new("objects/sky").to_path_buf())
        );
        assert!(path_within(root, root));
    }

    #[test]
    fn a_relative_tag_path_within_a_root_is_backslashed_in_any_case() {
        let root = Path::new("/Kits/Hálo/Tags");
        assert_eq!(
            rel_within(Path::new("/kits/Hálo/tags/objects/sky.scenery"), root).as_deref(),
            Some("objects\\sky.scenery")
        );
        assert_eq!(rel_within(root, root).as_deref(), Some(""));
        assert_eq!(rel_within(Path::new("/Kits/Hálo/Tags_old/a"), root), None);
    }

    #[test]
    fn a_sibling_that_shares_a_prefix_is_not_within_the_root() {
        let root = Path::new("/Kits/H3EK/tags");
        assert!(!path_within(Path::new("/Kits/H3EK/tags_backup/objects"), root));
        assert!(!path_within(Path::new("/Kits/H3EK"), root));
    }
}
