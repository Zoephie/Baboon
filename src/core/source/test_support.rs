//! Fixtures the `core::source` test modules share: a fresh temp path, fake
//! loose tag files with a header the scan can probe, and a throwaway game
//! name for the index database, removed again when a test is done.

use super::*;
use std::fs;

/// A path under the system temp directory no other test is handed. Not
/// created.
pub(super) fn temp_dir(name: &str) -> PathBuf {
    crate::core::test_kits::unique_temp_path(name)
}

/// A 64-byte loose tag of group `group`: the Gen3 header the scan probes, and
/// nothing after it.
pub(super) fn write_fake_tag(path: &Path, group: [u8; 4]) {
    write_fake_tag_with_padding(path, group, 0);
}

/// [`write_fake_tag`] with `padding` zero bytes after the header, so the file
/// reads as changed (its size moves) without its group changing.
pub(super) fn write_fake_tag_with_padding(path: &Path, group: [u8; 4], padding: usize) {
    let mut bytes = vec![0u8; 64 + padding];
    let group_tag = u32::from_be_bytes(group);
    bytes[48..52].copy_from_slice(&group_tag.to_le_bytes());
    bytes[60..64].copy_from_slice(b"MALB");
    fs::write(path, bytes).unwrap();
}

/// A game name no other test uses, so each test's index rows are its own.
pub(super) fn unique_game(name: &str) -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{name}_{stamp}")
}

/// Remove everything the index database and the legacy JSON files hold for
/// `game`.
pub(super) fn remove_test_index(game: &str) {
    let _ = fs::remove_file(index_path(game));
    let _ = fs::remove_file(reverse_dependency_index_path(game));
    if let Ok(conn) = open_index_db() {
        let _ = conn.execute("DELETE FROM sources WHERE game = ?1", params![game]);
        let _ = conn.execute("DELETE FROM legacy_imports WHERE game = ?1", params![game]);
    }
}
