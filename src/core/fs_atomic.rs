//! Replacing a tag or one of Baboon's own files (preferences, sidecars,
//! ledgers, exports) so a crash or a failed write leaves the old file or the
//! new one, never a truncated one.
//!
//! The mechanism is the engine's [`blam_tags::io::atomic`]: a unique temp
//! file beside the target, flushed with its error kept and synced, then
//! renamed over the target. It also decides what may be replaced: a link is
//! followed to its file, and a read-only file is refused. This module only
//! adds what every Baboon writer wants on top of it, the target's folder
//! created first. Callers keep their own error wording with `map_err`.

use std::io;
use std::path::Path;

use blam_tags::TagFile;
use blam_tags::io::atomic::{self, Commit};

/// Replace `path` with `bytes`, creating its folder if it is missing. On any
/// error the old file, if there was one, is left as it was.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic::create_parent_dir(path)?;
    atomic::replace_file_with_bytes(path, bytes, Commit::Rename)
}

/// [`write_atomic`] without waiting for the file to reach the disk, for a tool
/// that writes tens of thousands of files it can simply write again. A power
/// cut can leave the files written just before it empty.
pub(crate) fn write_atomic_unsynced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic::create_parent_dir(path)?;
    atomic::replace_file_with_bytes_unsynced(path, bytes)
}

/// Save with the engine's live-reload checksum, reading the new file back
/// before it takes the tag's place.
pub(crate) fn save_tag(tag: &TagFile, path: &Path) -> io::Result<()> {
    tag.write_atomic(path)
}

/// Save bytes prepared by `TagFile::write_atomic_bytes` for this tag.
pub(crate) fn save_tag_from_bytes(tag: &TagFile, path: &Path, bytes: &[u8]) -> io::Result<()> {
    tag.write_atomic_from_bytes(path, bytes)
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

    #[test]
    fn rejected_tag_bytes_leave_the_original_and_no_temp_file() {
        use blam_tags::tag_files::tag_files_dx9::ClassicEngine;

        let dir = guarded_temp_dir("fs-atomic-invalid-tag");
        let path = dir.path().join("jackal.biped");
        let schema = crate::core::bundled::locate_definitions_root().join("halo2_mcc/biped.json");
        let tag = TagFile::new_classic(schema, ClassicEngine::Halo2V4).unwrap();
        save_tag(&tag, &path).unwrap();
        let before = std::fs::read(&path).unwrap();

        let error = save_tag_from_bytes(&tag, &path, b"incomplete tag").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(entries(dir.path()), ["jackal.biped"]);
    }

    /// Every writer here takes the engine's rule for what may be replaced: a
    /// read-only file is refused, and a link is followed and kept.
    #[test]
    fn every_writer_refuses_a_read_only_file_and_follows_a_link() {
        let schema = crate::core::bundled::locate_definitions_root().join("halo3_mcc/biped.json");
        let tag = TagFile::new(schema).unwrap();
        let bytes = tag.write_atomic_bytes().unwrap();
        type Writer<'a> = &'a dyn Fn(&Path) -> io::Result<()>;
        let writers: [(&str, Writer); 4] = [
            ("write_atomic", &|path| write_atomic(path, &bytes)),
            ("write_atomic_unsynced", &|path| write_atomic_unsynced(path, &bytes)),
            ("save_tag", &|path| save_tag(&tag, path)),
            ("save_tag_from_bytes", &|path| save_tag_from_bytes(&tag, path, &bytes)),
        ];
        for (name, write) in writers {
            let dir = guarded_temp_dir("fs-atomic-guard");
            let path = dir.path().join("elite.biped");
            std::fs::write(&path, b"old").unwrap();
            let writable = std::fs::metadata(&path).unwrap().permissions();
            let mut locked = writable.clone();
            locked.set_readonly(true);
            std::fs::set_permissions(&path, locked).unwrap();
            let refused = write(&path);
            std::fs::set_permissions(&path, writable).unwrap();
            assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::PermissionDenied, "{name}");
            assert_eq!(std::fs::read(&path).unwrap(), b"old", "{name}");
            assert_eq!(entries(dir.path()), ["elite.biped"], "{name}");

            #[cfg(unix)]
            {
                let link = dir.path().join("link.biped");
                std::os::unix::fs::symlink(&path, &link).unwrap();
                write(&link).unwrap();
                assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink(), "{name}");
                assert_eq!(std::fs::read(&path).unwrap(), bytes, "{name}");
            }
        }
    }
}
