//! Replacing one of Baboon's own files (preferences, sidecars, ledgers,
//! exports) so a crash or a failed write leaves the old file or the new one,
//! never a truncated one.
//!
//! The mechanism is the engine's [`blam_tags::io::atomic`]: a unique temp
//! file beside the target, flushed with its error kept and synced, then
//! renamed over the target. This module only adds what every Baboon writer
//! wants on top of it, the target's folder created first. Callers keep their
//! own error wording with `map_err`.

use std::io;
use std::path::Path;

use blam_tags::io::atomic::{self, Commit};

/// Replace `path` with `bytes`, creating its folder if it is missing. On any
/// error the old file, if there was one, is left as it was.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic::create_parent_dir(path)?;
    atomic::replace_file_with_bytes(path, bytes, Commit::Rename)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::test_kits::guarded_temp_dir;

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_write_replaces_the_file_and_leaves_nothing_beside_it() {
        let dir = guarded_temp_dir("fs-atomic-replace");
        let path = dir.path().join("prefs.json");
        std::fs::write(&path, b"old contents that are longer").unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(entries(dir.path()), ["prefs.json"]);
    }

    #[test]
    fn a_write_creates_the_missing_folder() {
        let dir = guarded_temp_dir("fs-atomic-parent");
        let path = dir.path().join("a").join("b").join("ledger.json");
        write_atomic(&path, b"{}").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
    }

    /// The disagreeing case: a target that cannot be replaced (a folder
    /// stands where the file goes) is an error, the folder is untouched and
    /// no temp file is left behind.
    #[test]
    fn a_failed_replace_leaves_the_target_and_no_temp_file() {
        let dir = guarded_temp_dir("fs-atomic-failure");
        let path = dir.path().join("keywords.json");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("inside"), b"kept").unwrap();
        write_atomic(&path, b"new").expect_err("a folder cannot be replaced by a file");
        assert!(path.is_dir());
        assert_eq!(std::fs::read(path.join("inside")).unwrap(), b"kept");
        assert_eq!(entries(dir.path()), ["keywords.json"]);
    }
}
