//! Ledger of Campaign Evolved tags this installation created by duplication.
//!
//! A duplicated container tag is indistinguishable from a shipped one once it is
//! in the pak: it mounts as an ordinary `TagEntryLocation::Container`, the
//! project database files it as `CampaignProjectTagKind::Existing`, and nothing
//! in the container itself records who put it there. Deleting only what Baboon
//! authored therefore needs an explicit, persistent record — this one — kept
//! beside the rest of the installation's state rather than inside the game's
//! files, so a game update or a reinstall never launders a shipped tag into a
//! deletable one.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const LEDGER_FILE: &str = "campaign_duplicates.json";
const LEDGER_VERSION: u32 = 1;
/// Suffix of the immutable backup Baboon leaves beside a container it writes to.
/// [`next_free_backup_slot`] allocates its slots from this same constant, so the
/// scan here finds exactly what that writes.
pub(crate) const DUPLICATE_BACKUP_SUFFIX: &str = ".baboon-duplicate-backup";
/// `-==--==--==--==-`, the IoStore TOC magic.
const TOC_MAGIC: &[u8; 16] = b"-==--==--==--==-";

/// Why a container tag is in this ledger — which decides whether deleting it
/// would destroy something the game shipped.
///
/// Being in the ledger used to mean exactly one thing, so the question never
/// arose. Renaming in place breaks that: a renamed tag's chunks are appended
/// like any other, and the chunk-index threshold that stands in for provenance
/// cannot tell a copy Baboon made from a shipped tag Baboon moved. Both sit past
/// the line. Only this field can separate them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum CreatedTagOrigin {
    /// Baboon put this content in the container — a duplicate, or a tag created
    /// from scratch. Deleting it removes only what Baboon added.
    ///
    /// The default, so every row written before this field existed reads as what
    /// it actually was: at the time, a duplicate was the only thing the ledger
    /// could hold.
    #[default]
    Authored,
    /// The chunks are Baboon's, but the tag is not: one the game ships was
    /// renamed, so its payload was re-emitted at a new path and the original
    /// retired. There is no other copy of it, and deleting it would be
    /// destroying shipped content through a path built to protect it.
    RenamedFromShipped,
    /// A value this build does not know, written by a newer one. Kept as it was
    /// so saving the ledger writes it back unchanged, and treated as not
    /// Baboon's to delete or rename: only `Authored` grants that.
    ///
    /// Without it, one such value failed the whole file's parse, the ledger
    /// loaded empty, and the next save erased every record in it.
    Unrecognized(String),
}

impl CreatedTagOrigin {
    fn as_str(&self) -> &str {
        match self {
            CreatedTagOrigin::Authored => "Authored",
            CreatedTagOrigin::RenamedFromShipped => "RenamedFromShipped",
            CreatedTagOrigin::Unrecognized(value) => value,
        }
    }
}

impl Serialize for CreatedTagOrigin {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for CreatedTagOrigin {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Ok(match value.as_str() {
            "Authored" => CreatedTagOrigin::Authored,
            "RenamedFromShipped" => CreatedTagOrigin::RenamedFromShipped,
            _ => CreatedTagOrigin::Unrecognized(value),
        })
    }
}

/// One tag Baboon duplicated into a container, identified by everything needed
/// to prove the copy on disk is still the one that was recorded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CreatedTagRecord {
    /// The container the copy was written into, as an absolute path. Written
    /// to the ledger file as a string, the same shape as when this was one.
    pub(crate) utoc_path: PathBuf,
    /// Pack label, e.g. `pakchunk240-WinGDK`. Half of the browser's tag key.
    pub(crate) chunk_label: String,
    pub(crate) package_path: String,
    /// `FPackageId` of `package_path`, stored so a record can be checked
    /// without re-deriving the hash.
    pub(crate) package_id: u64,
    pub(crate) uasset_path: String,
    pub(crate) ubulk_path: String,
    pub(crate) display_path: String,
    pub(crate) group_tag: u32,
    /// The tag this one was copied from, for the confirmation dialog.
    pub(crate) source_display: String,
    /// How many chunks the container held before this copy was written.
    ///
    /// The container itself records nothing about who wrote a chunk, so this is
    /// the only provenance evidence that exists: a chunk at or past this index
    /// is one Baboon appended. `blam-tags` re-checks it before retiring
    /// anything, which is what keeps a delete off the game's own tags.
    #[serde(default)]
    pub(crate) container_entry_count_before: u32,
    /// Whether deleting this tag would remove content Baboon added, or content
    /// the game shipped that Baboon merely moved. Defaulted rather than
    /// versioned: an older file has no `origin` and every row in it predates
    /// renaming, so `Authored` is not a fallback but the truth. An older build
    /// reading a newer file ignores the field, which is the safe direction —
    /// that build cannot rename, so it can never have written the other value.
    #[serde(default)]
    pub(crate) origin: CreatedTagOrigin,
    pub(crate) created_unix_secs: u64,
}

impl CreatedTagRecord {
    /// Both paths compare in any letter case: the container's is a Windows
    /// path a folder picker or the mount may spell differently.
    fn addresses(&self, utoc_path: &Path, ubulk_path: &str) -> bool {
        crate::core::tag_key::path_identity(&self.utoc_path) == crate::core::tag_key::path_identity(utoc_path)
            && self.ubulk_path.eq_ignore_ascii_case(ubulk_path)
    }
}

/// Every duplicate this installation has made, across every game folder.
#[derive(Clone, Debug, Default)]
pub(crate) struct CreatedTagLedger {
    tags: Vec<CreatedTagRecord>,
    /// Rows this build could not read as a record (a newer build's shape),
    /// written back as they were so a save never drops them.
    unparsed: Vec<serde_json::Value>,
    /// Why the file on disk could not be read at all. While set, `save`
    /// refuses: writing would replace every record in it with this session's.
    load_error: Option<String>,
}

/// The file as stored. Rows are read one by one so one this build cannot
/// read costs only that row, never the file.
#[derive(Deserialize)]
struct LedgerFileIn {
    #[serde(default)]
    tags: Vec<serde_json::Value>,
}

#[derive(Serialize)]
struct LedgerFileOut {
    version: u32,
    tags: Vec<serde_json::Value>,
}

impl CreatedTagLedger {
    pub(crate) fn path() -> PathBuf {
        crate::core::storage::data_path(LEDGER_FILE)
    }

    /// Read the ledger, treating an absent file as empty.
    ///
    /// An empty ledger only ever costs the user a greyed-out Delete, whereas
    /// refusing to start over a malformed sidecar would cost them the app. A
    /// file that exists but cannot be read is still loaded as empty, but
    /// remembered as such, so `save` leaves it alone.
    pub(crate) fn load() -> Self {
        Self::load_from(&Self::path())
    }

    pub(crate) fn load_from(path: &Path) -> Self {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(error) => {
                return Self {
                    load_error: Some(format!("could not read it: {error}")),
                    ..Self::default()
                };
            }
        };
        Self::from_bytes(&bytes)
    }

    /// The ledger stored as `bytes`; a file that is not a ledger at all reads
    /// as empty with `load_error` set.
    fn from_bytes(bytes: &[u8]) -> Self {
        let file = match serde_json::from_slice::<LedgerFileIn>(bytes) {
            Ok(file) => file,
            Err(error) => {
                return Self {
                    load_error: Some(format!("could not parse it: {error}")),
                    ..Self::default()
                };
            }
        };
        let mut ledger = Self::default();
        for row in file.tags {
            match serde_json::from_value::<CreatedTagRecord>(row.clone()) {
                Ok(record) => ledger.tags.push(record),
                Err(_) => ledger.unparsed.push(row),
            }
        }
        ledger
    }

    pub(crate) fn save(&self) -> Result<(), String> {
        self.save_to(&Self::path())
    }

    pub(crate) fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(error) = &self.load_error {
            return Err(format!(
                "The duplicate ledger {} was not updated: when Baboon started it {error}. \
                 It was left as it is so the records in it are not lost.",
                path.display()
            ));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
        }
        let mut tags = Vec::with_capacity(self.tags.len() + self.unparsed.len());
        for record in &self.tags {
            tags.push(
                serde_json::to_value(record)
                    .map_err(|error| format!("Could not encode the duplicate ledger: {error}"))?,
            );
        }
        tags.extend(self.unparsed.iter().cloned());
        let json = serde_json::to_vec_pretty(&LedgerFileOut {
            version: LEDGER_VERSION,
            tags,
        })
        .map_err(|error| format!("Could not encode the duplicate ledger: {error}"))?;
        crate::core::fs_atomic::write_atomic(path, &json)
            .map_err(|error| format!("Could not save {}: {error}", path.display()))
    }

    /// Record a duplicate, replacing any earlier record for the same container
    /// path. A path can be reused after a delete, and the newer copy is the one
    /// that exists.
    pub(crate) fn record(&mut self, record: CreatedTagRecord) {
        self.tags
            .retain(|existing| !existing.addresses(&record.utoc_path, &record.ubulk_path));
        self.tags.push(record);
    }

    /// Re-file a record after its tag was renamed inside the container.
    ///
    /// `moved` says where the tag is now. Its `origin` is *ignored*, and the
    /// answer decided here instead, from whether the old path was already in the
    /// ledger — because the caller is the one place that must not be trusted to
    /// get it right, and both ways of getting it wrong are bad. A tag Baboon
    /// authored that lost its record becomes undeletable; a tag the game ships
    /// that gains an `Authored` one becomes deletable, which is the invariant
    /// the whole ledger exists to hold.
    ///
    /// A tag keeps `Authored` across any number of renames, and one that started
    /// as shipped never launders itself back — including by being renamed to a
    /// path some earlier copy once used, since any record at the destination is
    /// dropped rather than inherited.
    pub(crate) fn record_rename(&mut self, old_ubulk_path: &str, moved: CreatedTagRecord) {
        let utoc = moved.utoc_path.clone();
        let previous = self
            .tags
            .iter()
            .find(|existing| existing.addresses(&utoc, old_ubulk_path))
            .cloned();
        let moved = CreatedTagRecord {
            origin: previous
                .as_ref()
                .map_or(CreatedTagOrigin::RenamedFromShipped, |previous| {
                    previous.origin.clone()
                }),
            // Carried from the record being replaced rather than taken from the
            // caller: the renamed chunks were appended later still, so the line
            // already recorded stays true and stays the conservative one.
            container_entry_count_before: previous
                .as_ref()
                .map_or(moved.container_entry_count_before, |previous| {
                    previous.container_entry_count_before
                }),
            created_unix_secs: previous
                .as_ref()
                .map_or(moved.created_unix_secs, |previous| {
                    previous.created_unix_secs
                }),
            source_display: previous.as_ref().map_or(moved.source_display, |previous| {
                previous.source_display.clone()
            }),
            ..moved
        };
        self.tags.retain(|existing| {
            !existing.addresses(&utoc, old_ubulk_path)
                && !existing.addresses(&utoc, &moved.ubulk_path)
        });
        self.tags.push(moved);
    }

    /// Drop the record for one copy. Returns whether anything was recorded.
    pub(crate) fn forget(&mut self, utoc_path: &Path, ubulk_path: &str) -> bool {
        let before = self.tags.len();
        self.tags
            .retain(|existing| !existing.addresses(utoc_path, ubulk_path));
        self.tags.len() != before
    }

    pub(crate) fn find(
        &self,
        utoc_path: &Path,
        ubulk_path: &str,
    ) -> Option<&CreatedTagRecord> {
        self.tags
            .iter()
            .find(|existing| existing.addresses(utoc_path, ubulk_path))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.tags.is_empty()
    }
}

/// How many chunks a container held before Baboon first wrote to it, recovered
/// from the immutable backups it left beside the `.utoc`.
///
/// The ledger only knows about copies made since it existed, and a sidecar can
/// be lost or moved between machines — but a backup is written immediately
/// *before* the first mutation of a container, so its chunk count is exactly the
/// line above which every chunk was appended by Baboon. Taking the lowest count
/// across the backups keeps the answer conservative when an early backup has
/// been deleted: the line only ever moves up, which under-reports what may be
/// deleted rather than over-reporting it.
///
/// A backup only counts while it still describes the container beside it.
/// Nothing else ties the two together, and extra files survive a game update:
/// a backup of the pre-update container would otherwise set the line, and every
/// chunk the update added past it would read as Baboon's to delete. Baboon only
/// ever appends chunks and retires shipped ones in place, so the container a
/// backup was taken of keeps the backup's chunk ids, in order, as its prefix
/// (a retired id still carries the original's bytes). A backup holding more
/// chunks than the live container, or whose ids the live container no longer
/// starts with, is from some other container and is ignored.
///
/// Only TOC headers and chunk-id arrays are read, and only after checking the
/// magic, so this stays cheap enough to run for every mounted container.
#[cfg(test)]
pub(crate) fn container_original_entry_count(utoc: &Path) -> Option<u32> {
    container_original_entry_counts(&[utoc]).pop().flatten()
}

/// [`container_original_entry_count`] for several containers at once. Mounted
/// containers share one `Paks` folder, so each folder is listed once rather
/// than once per container beside it.
pub(crate) fn container_original_entry_counts(utocs: &[&Path]) -> Vec<Option<u32>> {
    let mut listings: std::collections::HashMap<PathBuf, Option<Vec<(String, PathBuf)>>> =
        std::collections::HashMap::new();
    utocs
        .iter()
        .map(|utoc| -> Option<u32> {
            let directory = utoc.parent()?;
            let listing = listings
                .entry(directory.to_path_buf())
                .or_insert_with(|| {
                    fs::read_dir(directory).ok().map(|entries| {
                        entries
                            .flatten()
                            .map(|entry| {
                                (entry.file_name().to_string_lossy().into_owned(), entry.path())
                            })
                            .collect()
                    })
                });
            original_entry_count_in(utoc, listing.as_deref()?)
        })
        .collect()
}

/// The line for `utoc`, from `listing`: the names and paths of every file in
/// its folder.
fn original_entry_count_in(utoc: &Path, listing: &[(String, PathBuf)]) -> Option<u32> {
    let stem = utoc.file_name()?.to_string_lossy().into_owned();
    let prefix = format!("{stem}{DUPLICATE_BACKUP_SUFFIX}");
    let mut live: Option<Option<Vec<u8>>> = None;
    let mut lowest = None;
    for (name, path) in listing {
        if !name.starts_with(&prefix) || name.ends_with(DUPLICATE_BACKUP_MANIFEST_TAIL) {
            continue;
        }
        let Some(count) = toc_entry_count(path) else {
            continue;
        };
        // The live container's ids, read once and only when there is a backup.
        let live_ids = live.get_or_insert_with(|| {
            toc_entry_count(utoc).and_then(|live_count| toc_chunk_ids(utoc, live_count))
        });
        let Some(live_ids) = live_ids.as_deref() else {
            // The live container cannot be read: no line can be vouched for.
            return None;
        };
        let Some(backup_ids) = toc_chunk_ids(path, count) else {
            continue;
        };
        if !chunk_ids_are_prefix(&backup_ids, live_ids) {
            continue;
        }
        lowest = Some(lowest.map_or(count, |existing: u32| existing.min(count)));
    }
    lowest
}

/// Size of one `FIoChunkId` in a TOC's chunk-id array.
const TOC_CHUNK_ID_SIZE: usize = 12;
/// Size of the fixed TOC header; the chunk-id array follows it.
const TOC_HEADER_SIZE: usize = 144;
/// `EIoChunkType::Invalid`, the type byte a retired chunk id carries. The
/// engine retires an id by moving its type into the pad byte (index 10) and
/// writing this in its place (index 11).
const RETIRED_CHUNK_TYPE: u8 = 0;

/// The first `count` chunk ids of the TOC at `path`, as raw bytes.
fn toc_chunk_ids(path: &Path, count: u32) -> Option<Vec<u8>> {
    let length = (count as usize).checked_mul(TOC_CHUNK_ID_SIZE)?;
    let mut file = fs::File::open(path).ok()?;
    let mut header = [0u8; TOC_HEADER_SIZE];
    std::io::Read::read_exact(&mut file, &mut header).ok()?;
    if &header[..16] != TOC_MAGIC {
        return None;
    }
    let mut ids = vec![0u8; length];
    std::io::Read::read_exact(&mut file, &mut ids).ok()?;
    Some(ids)
}

/// Whether the live container starts with every chunk id of the backup, each
/// either unchanged or retired in place since.
fn chunk_ids_are_prefix(backup: &[u8], live: &[u8]) -> bool {
    if backup.len() > live.len() {
        return false;
    }
    backup
        .as_chunks::<TOC_CHUNK_ID_SIZE>().0.iter()
        .zip(live.as_chunks::<TOC_CHUNK_ID_SIZE>().0.iter())
        .all(|(then, now)| {
            then == now
                || (now[11] == RETIRED_CHUNK_TYPE
                    && now[..10] == then[..10]
                    && now[10] == then[11])
        })
}

/// `entry_count` from a `.utoc` header, or `None` if this is not one.
fn toc_entry_count(path: &Path) -> Option<u32> {
    let mut file = fs::File::open(path).ok()?;
    let mut header = [0u8; 28];
    std::io::Read::read_exact(&mut file, &mut header).ok()?;
    if &header[..16] != TOC_MAGIC {
        return None;
    }
    Some(u32::from_le_bytes(header[24..28].try_into().ok()?))
}

/// Suffix of the list, beside a container, of the shipped tags renamed inside
/// it. Deliberately not under [`DUPLICATE_BACKUP_SUFFIX`], so the backup scan
/// never mistakes it for a TOC.
const RENAMED_SHIPPED_SUFFIX: &str = ".baboon-renamed-shipped.json";

#[derive(Serialize, Deserialize)]
struct RenamedShippedFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    ubulk_paths: Vec<String>,
}

/// Where the renamed-shipped list for `utoc` lives: beside it and its backups.
pub(crate) fn renamed_shipped_list_path(utoc: &Path) -> Option<PathBuf> {
    let name = utoc.file_name()?.to_string_lossy().into_owned();
    Some(utoc.with_file_name(format!("{name}{RENAMED_SHIPPED_SUFFIX}")))
}

/// The container paths, lowercased, of every shipped tag renamed in place
/// inside `utoc`.
///
/// A renamed shipped tag's chunks sit past the backup line like a copy's, and
/// the ledger row that tells them apart lives in the installation's data
/// folder, which can be lost or left behind on another machine. This list
/// stays with the container, so Delete can still refuse such a tag when the
/// row is gone. A list that exists but cannot be read is an error, never an
/// empty list: reading it as empty would make every renamed tag deletable.
pub(crate) fn renamed_shipped_tags(utoc: &Path) -> Result<std::collections::HashSet<String>, String> {
    let Some(path) = renamed_shipped_list_path(utoc) else {
        return Err(format!("{} has no file name", utoc.display()));
    };
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Default::default());
        }
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    let file: RenamedShippedFile = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Could not parse {}: {error}", path.display()))?;
    Ok(file
        .ubulk_paths
        .into_iter()
        .map(|path| path.to_ascii_lowercase())
        .collect())
}

/// Add `ubulk_path` to the renamed-shipped list beside `utoc`, writing the
/// list atomically. Refuses rather than rewrites a list it cannot read, so a
/// damaged list never loses the paths in it.
pub(crate) fn record_renamed_shipped_tag(utoc: &Path, ubulk_path: &str) -> Result<(), String> {
    let path = renamed_shipped_list_path(utoc)
        .ok_or_else(|| format!("{} has no file name", utoc.display()))?;
    let existing = renamed_shipped_tags(utoc)?;
    if existing.contains(&ubulk_path.to_ascii_lowercase()) {
        return Ok(());
    }
    let mut ubulk_paths: Vec<String> = existing.into_iter().collect();
    ubulk_paths.push(ubulk_path.to_ascii_lowercase());
    ubulk_paths.sort();
    let json = serde_json::to_vec_pretty(&RenamedShippedFile {
        version: 1,
        ubulk_paths,
    })
    .map_err(|error| format!("Could not encode {}: {error}", path.display()))?;
    crate::core::fs_atomic::write_atomic(&path, &json)
        .map_err(|error| format!("Could not save {}: {error}", path.display()))
}

/// Hash a package path to the identity the runtime uses for it.
pub(crate) fn package_id_for(package_path: &str) -> u64 {
    blam_tags::iostore::package::ue_types::FPackageId::from_name(package_path).0
}

const DUPLICATE_BACKUP_MANIFEST_TAIL: &str = ".manifest.json";
#[cfg(test)]
const DUPLICATE_BACKUP_MANIFEST_SUFFIX: &str = ".baboon-duplicate-backup.manifest.json";
const DUPLICATE_BACKUP_VERSION: u32 = 1;
/// How many immutable backups may pile up beside one container before Baboon
/// stops writing to it. Enough for ordinary editing; low enough that a runaway
/// loop cannot quietly fill a drive with copies of a shipped TOC.
const MAX_BACKUP_SLOTS: u32 = 32;

#[derive(Serialize)]
struct DuplicateBackupManifest {
    version: u32,
    original_utoc_filename: String,
    original_ucas_length: u64,
}

pub(crate) fn write_create_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut created = false;
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|error| format!("Could not create {}: {error}", path.display()))?;
        created = true;
        file.write_all(bytes)
            .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
        file.sync_all()
            .map_err(|error| format!("Could not sync {}: {error}", path.display()))?;
        Ok(())
    })();
    if result.is_err() && created {
        let _ = fs::remove_file(path);
    }
    result
}

fn backup_sibling_path(utoc: &Path, suffix: &str) -> Result<PathBuf, String> {
    let parent = utoc.parent().ok_or("Target UTOC has no parent directory")?;
    let filename = utoc
        .file_name()
        .ok_or("Target UTOC has no filename")?
        .to_string_lossy();
    Ok(parent.join(format!("{filename}{suffix}")))
}

pub(crate) fn reset_readonly_and_remove(path: &Path) {
    if let Ok(mut permissions) = fs::metadata(path).map(|metadata| metadata.permissions()) {
        // Windows refuses to delete a read-only file. The file goes on the next line,
        // so the wider Unix permissions this also grants never outlive it.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
    let _ = fs::remove_file(path);
}

/// The first backup slot beside `utoc` that is free.
///
/// Backups are immutable once written — an earlier one is the only record of a
/// state the container can still be walked back to, so it is never overwritten.
/// A container can be written to more than once (duplicate, delete, duplicate
/// again), so each write takes the next free slot rather than failing because
/// the first is taken.
fn next_free_backup_slot(utoc: &Path) -> Result<(PathBuf, PathBuf), String> {
    for attempt in 0..MAX_BACKUP_SLOTS {
        let ordinal = match attempt {
            0 => String::new(),
            _ => format!("-{attempt}"),
        };
        let backup = backup_sibling_path(utoc, &format!("{DUPLICATE_BACKUP_SUFFIX}{ordinal}"))?;
        let manifest = backup_sibling_path(
            utoc,
            &format!("{DUPLICATE_BACKUP_SUFFIX}{ordinal}{DUPLICATE_BACKUP_MANIFEST_TAIL}"),
        )?;
        if !backup.exists() && !manifest.exists() {
            return Ok((backup, manifest));
        }
    }
    Err(format!(
        "{MAX_BACKUP_SLOTS} backups already exist beside {}; move or delete some before writing \
         to this container again",
        utoc.display()
    ))
}

/// Create the immutable sibling backup immediately before in-place mutation.
/// Existing backups are never removed or overwritten.
pub(crate) fn create_duplicate_backup(utoc: &Path) -> Result<DuplicateBackupPaths, String> {
    let original_utoc = fs::read(utoc)
        .map_err(|error| format!("Could not read original UTOC {}: {error}", utoc.display()))?;
    let ucas = utoc.with_extension("ucas");
    let original_ucas_length = fs::metadata(&ucas)
        .map_err(|error| {
            format!(
                "Could not inspect original UCAS {}: {error}",
                ucas.display()
            )
        })?
        .len();
    let original_utoc_filename = utoc
        .file_name()
        .ok_or("Target UTOC has no filename")?
        .to_string_lossy()
        .into_owned();
    let manifest = serde_json::to_vec(&DuplicateBackupManifest {
        version: DUPLICATE_BACKUP_VERSION,
        original_utoc_filename,
        original_ucas_length,
    })
    .map_err(|error| format!("Could not encode duplicate backup manifest: {error}"))?;
    let (backup, manifest_path) = next_free_backup_slot(utoc)?;
    let mut created = Vec::new();
    let result = (|| {
        write_create_new(&backup, &original_utoc)?;
        created.push(backup.clone());
        write_create_new(&manifest_path, &manifest)?;
        created.push(manifest_path.clone());
        for path in [&backup, &manifest_path] {
            let mut permissions = fs::metadata(path)
                .map_err(|error| format!("Could not inspect backup {}: {error}", path.display()))?
                .permissions();
            permissions.set_readonly(true);
            fs::set_permissions(path, permissions).map_err(|error| {
                format!(
                    "Could not make backup read-only {}: {error}",
                    path.display()
                )
            })?;
        }
        Ok(DuplicateBackupPaths {
            utoc: backup.clone(),
            manifest: manifest_path.clone(),
        })
    })();
    if result.is_err() {
        for path in created.into_iter().rev() {
            reset_readonly_and_remove(&path);
        }
    }
    result
}

/// Paths of the immutable pre-mutation backup kept beside the target UTOC.
#[derive(Clone, Debug)]
pub(crate) struct DuplicateBackupPaths {
    pub(crate) utoc: PathBuf,
    pub(crate) manifest: PathBuf,
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::fs;
    use std::path::Path;
    use super::*;
    use serde_json::Value;
    use crate::core::test_kits::{compat_json, compat_samples, unique_temp_dir};

    fn record(utoc: &str, ubulk: &str) -> CreatedTagRecord {
        CreatedTagRecord {
            utoc_path: PathBuf::from(utoc),
            chunk_label: "pakchunk240-WinGDK".to_owned(),
            package_path: "/Game/Tags/objects/copy-biped".to_owned(),
            package_id: package_id_for("/Game/Tags/objects/copy-biped"),
            uasset_path: "Meteorite/Content/Tags/objects/copy-biped.uasset".to_owned(),
            ubulk_path: ubulk.to_owned(),
            display_path: "objects/copy.biped".to_owned(),
            group_tag: 0,
            source_display: "objects/original.biped".to_owned(),
            container_entry_count_before: 4,
            origin: CreatedTagOrigin::Authored,
            created_unix_secs: 1,
        }
    }

    #[test]
    fn a_record_addresses_one_copy_in_one_container() {
        let ledger = {
            let mut ledger = CreatedTagLedger::default();
            ledger.record(record(
                "C:/Game/Paks/pakchunk240-WinGDK.utoc",
                "Meteorite/Content/Tags/objects/copy-biped.ubulk",
            ));
            ledger
        };

        assert!(
            ledger
                .find(
                    Path::new("C:/Game/Paks/pakchunk240-WinGDK.utoc"),
                    "Meteorite/Content/Tags/objects/COPY-biped.ubulk",
                )
                .is_some(),
            "package paths are matched case-insensitively, as the mount stores them"
        );
        assert!(
            ledger
                .find(
                    Path::new("c:/game/paks/PAKCHUNK240-WinGDK.utoc"),
                    "Meteorite/Content/Tags/objects/copy-biped.ubulk",
                )
                .is_some(),
            "the container's path is matched in any letter case too"
        );
        assert!(
            ledger
                .find(
                    Path::new("D:/Other/Paks/pakchunk240-WinGDK.utoc"),
                    "Meteorite/Content/Tags/objects/copy-biped.ubulk",
                )
                .is_none(),
            "the same relative path in another install is a different tag"
        );
    }

    const UTOC: &str = "C:/Game/Paks/pakchunk240-WinGDK.utoc";

    fn renamed_to(ubulk: &str) -> CreatedTagRecord {
        CreatedTagRecord {
            // Deliberately the wrong answer, to prove the caller is not the one
            // deciding: `record_rename` overwrites this from the ledger.
            origin: CreatedTagOrigin::Authored,
            ..record(UTOC, ubulk)
        }
    }

    /// A tag the game ships has no ledger record, so the rename is the first
    /// thing the ledger ever hears about it — and it must not conclude from the
    /// silence that Baboon authored it.
    #[test]
    fn renaming_a_tag_the_ledger_never_knew_marks_it_as_shipped() {
        let mut ledger = CreatedTagLedger::default();
        let new = "Meteorite/Content/Tags/objects/renamed-biped.ubulk";
        ledger.record_rename(
            "Meteorite/Content/Tags/objects/shipped-biped.ubulk",
            renamed_to(new),
        );

        let record = ledger.find(Path::new(UTOC), new).expect("recorded");
        assert_eq!(record.origin, CreatedTagOrigin::RenamedFromShipped);
    }

    /// And the converse: a copy Baboon made keeps its authorship across the
    /// move, along with the provenance line the delete path checks.
    #[test]
    fn renaming_a_copy_carries_its_authorship_and_its_provenance_line() {
        let mut ledger = CreatedTagLedger::default();
        let old = "Meteorite/Content/Tags/objects/copy-biped.ubulk";
        let new = "Meteorite/Content/Tags/objects/moved-biped.ubulk";
        ledger.record(record(UTOC, old));
        ledger.record_rename(
            old,
            CreatedTagRecord {
                container_entry_count_before: 9999,
                ..renamed_to(new)
            },
        );

        assert!(ledger.find(Path::new(UTOC), old).is_none());
        let record = ledger.find(Path::new(UTOC), new).expect("recorded");
        assert_eq!(record.origin, CreatedTagOrigin::Authored);
        assert_eq!(
            record.container_entry_count_before, 4,
            "the line already recorded is the conservative one and is kept"
        );
        assert_eq!(ledger.tags.len(), 1);
    }

    /// Renaming twice must not launder a shipped tag into an authored one, and
    /// a stale record sitting at the destination must not be inherited either —
    /// that is the same laundering with an extra step.
    #[test]
    fn a_shipped_tag_stays_shipped_however_far_it_is_moved() {
        let mut ledger = CreatedTagLedger::default();
        let first = "Meteorite/Content/Tags/objects/once-biped.ubulk";
        let second = "Meteorite/Content/Tags/objects/twice-biped.ubulk";
        // A copy Baboon made once lived where the shipped tag is about to land.
        ledger.record(record(UTOC, second));
        ledger.record_rename(
            "Meteorite/Content/Tags/objects/shipped-biped.ubulk",
            renamed_to(first),
        );
        ledger.record_rename(first, renamed_to(second));

        let record = ledger.find(Path::new(UTOC), second).expect("recorded");
        assert_eq!(
            record.origin,
            CreatedTagOrigin::RenamedFromShipped,
            "the record already at the destination is dropped, not inherited"
        );
        assert_eq!(ledger.tags.len(), 1);
    }

    /// Every row written before this field existed was a duplicate, because a
    /// duplicate was the only thing the ledger could hold. `Authored` is the
    /// truth about those rows rather than a fallback — and it has to survive
    /// reading a file that predates the field, or every existing copy silently
    /// stops being deletable.
    #[test]
    fn a_ledger_file_with_no_origin_reads_as_authored() {
        let legacy = serde_json::json!({
            "version": 1,
            "tags": [{
                "utoc_path": UTOC,
                "chunk_label": "pakchunk240-WinGDK",
                "package_path": "/Game/Tags/objects/copy-biped",
                "package_id": 7,
                "uasset_path": "Meteorite/Content/Tags/objects/copy-biped.uasset",
                "ubulk_path": "Meteorite/Content/Tags/objects/copy-biped.ubulk",
                "display_path": "objects/copy.biped",
                "group_tag": 0,
                "source_display": "objects/original.biped",
                "container_entry_count_before": 4,
                "created_unix_secs": 1
            }]
        });
        let ledger = CreatedTagLedger::from_bytes(&serde_json::to_vec(&legacy).unwrap());
        assert!(ledger.load_error.is_none(), "a pre-origin ledger still reads");
        let record = ledger
            .find(
                Path::new(UTOC),
                "Meteorite/Content/Tags/objects/copy-biped.ubulk",
            )
            .expect("the row survived");
        assert_eq!(record.origin, CreatedTagOrigin::Authored);
    }

    #[test]
    fn recording_the_same_path_twice_keeps_only_the_newer_copy() {
        let mut ledger = CreatedTagLedger::default();
        let utoc = "C:/Game/Paks/pakchunk240-WinGDK.utoc";
        let ubulk = "Meteorite/Content/Tags/objects/copy-biped.ubulk";
        ledger.record(record(utoc, ubulk));
        let mut newer = record(utoc, ubulk);
        newer.created_unix_secs = 99;
        ledger.record(newer);

        assert_eq!(ledger.tags.len(), 1);
        assert_eq!(
            ledger
                .find(Path::new(utoc), ubulk)
                .unwrap()
                .created_unix_secs,
            99
        );
        assert!(ledger.forget(Path::new(utoc), ubulk));
        assert!(!ledger.forget(Path::new(utoc), ubulk));
        assert!(ledger.is_empty());
    }

    /// A TOC whose chunk `i` has an id made from `i`, so TOCs of one
    /// container share their ids as a prefix.
    fn write_test_toc(path: &Path, entry_count: u32) {
        write_test_toc_with(path, entry_count, 0);
    }

    /// [`write_test_toc`], with `salt` mixed into every id: a different salt
    /// stands for a container the game replaced.
    fn write_test_toc_with(path: &Path, entry_count: u32, salt: u32) {
        let mut bytes = vec![0u8; TOC_HEADER_SIZE];
        bytes[..16].copy_from_slice(TOC_MAGIC);
        bytes[24..28].copy_from_slice(&entry_count.to_le_bytes());
        for index in 0..entry_count {
            let mut id = [0u8; TOC_CHUNK_ID_SIZE];
            id[..4].copy_from_slice(&index.to_le_bytes());
            id[4..8].copy_from_slice(&salt.to_le_bytes());
            id[11] = 2;
            bytes.extend_from_slice(&id);
        }
        fs::write(path, bytes).unwrap();
    }

    fn scratch_paks(name: &str) -> PathBuf {
        crate::core::test_kits::unique_temp_dir(name)
    }

    /// A game update replaced the container but left the old backup beside
    /// it. Its count must not become the line, or every chunk the update
    /// added past it would read as Baboon's.
    #[test]
    fn a_backup_of_a_container_the_game_replaced_sets_no_line() {
        let root = scratch_paks("stale-backup");
        let utoc = root.join("pakchunk0-Windows.utoc");
        write_test_toc_with(&root.join("pakchunk0-Windows.utoc.baboon-duplicate-backup"), 100, 0);

        // The update's container: more chunks, different ids.
        write_test_toc_with(&utoc, 140, 7);
        assert_eq!(container_original_entry_count(&utoc), None);

        // An update that shrank the container cannot keep the backup either.
        write_test_toc_with(&utoc, 50, 0);
        assert_eq!(container_original_entry_count(&utoc), None);

        // The container as Baboon left it: the backup's ids, one retired in
        // place, then appended chunks.
        write_test_toc_with(&utoc, 120, 0);
        let mut bytes = fs::read(&utoc).unwrap();
        let slot = TOC_HEADER_SIZE + 5 * TOC_CHUNK_ID_SIZE;
        bytes[slot + 10] = bytes[slot + 11];
        bytes[slot + 11] = RETIRED_CHUNK_TYPE;
        fs::write(&utoc, bytes).unwrap();
        assert_eq!(container_original_entry_count(&utoc), Some(100));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn backups_recover_the_chunk_count_a_container_started_with() {
        let root = crate::core::test_kits::unique_temp_dir("backup-provenance");
        let utoc = root.join("pakchunk0-Windows.utoc");
        write_test_toc(&utoc, 122_810);

        // No backup yet: nothing in the container can be claimed as Baboon's.
        assert_eq!(container_original_entry_count(&utoc), None);

        write_test_toc(
            &root.join("pakchunk0-Windows.utoc.baboon-duplicate-backup"),
            122_804,
        );
        write_test_toc(
            &root.join("pakchunk0-Windows.utoc.baboon-duplicate-backup-1"),
            122_806,
        );
        fs::write(
            root.join("pakchunk0-Windows.utoc.baboon-duplicate-backup.manifest.json"),
            b"{}",
        )
        .unwrap();
        // The earliest backup wins, so a later one cannot narrow the window and
        // strand a copy made before it. Manifests are not TOCs and are skipped.
        assert_eq!(container_original_entry_count(&utoc), Some(122_804));

        // A sibling that is not one of our backups is ignored entirely.
        write_test_toc(&root.join("pakchunk1-Windows.utoc"), 5);
        assert_eq!(container_original_entry_count(&utoc), Some(122_804));

        fs::write(
            root.join("pakchunk0-Windows.utoc.baboon-duplicate-backup-2"),
            b"not a toc",
        )
        .unwrap();
        assert_eq!(container_original_entry_count(&utoc), Some(122_804));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_renamed_shipped_list_keeps_every_path_and_refuses_when_unreadable() {
        let root = scratch_paks("renamed-shipped");
        let utoc = root.join("pakchunk0-Windows.utoc");
        assert!(renamed_shipped_tags(&utoc).unwrap().is_empty(), "no list is an empty one");
        record_renamed_shipped_tag(&utoc, "Meteorite/Content/Tags/a-biped.ubulk").unwrap();
        record_renamed_shipped_tag(&utoc, "Meteorite/Content/Tags/b-biped.ubulk").unwrap();
        let list = renamed_shipped_tags(&utoc).unwrap();
        assert!(list.contains("meteorite/content/tags/a-biped.ubulk"));
        assert!(list.contains("meteorite/content/tags/b-biped.ubulk"));

        // The backup scan does not read the list as a backup.
        write_test_toc(&utoc, 10);
        assert_eq!(container_original_entry_count(&utoc), None);

        fs::write(renamed_shipped_list_path(&utoc).unwrap(), b"{ not json").unwrap();
        assert!(renamed_shipped_tags(&utoc).is_err(), "damaged reads as an error, not empty");
        assert!(
            record_renamed_shipped_tag(&utoc, "Meteorite/Content/Tags/c-biped.ubulk").is_err(),
            "and is not overwritten"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn counting_several_containers_in_one_folder_matches_counting_each() {
        let root = scratch_paks("several-counts");
        let first = root.join("pakchunk0-Windows.utoc");
        let second = root.join("pakchunk1-Windows.utoc");
        write_test_toc(&first, 120);
        write_test_toc(&second, 30);
        write_test_toc(&root.join("pakchunk0-Windows.utoc.baboon-duplicate-backup"), 100);
        assert_eq!(
            container_original_entry_counts(&[first.as_path(), second.as_path()]),
            vec![container_original_entry_count(&first), container_original_entry_count(&second)]
        );
        assert_eq!(container_original_entry_count(&first), Some(100));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unreadable_ledger_reads_as_empty_rather_than_failing_startup() {
        let ledger = CreatedTagLedger::from_bytes(b"{ not json");
        assert!(ledger.is_empty());
        assert!(ledger.load_error.is_some(), "and is remembered as unread");
    }

    fn scratch_ledger(name: &str) -> PathBuf {
        crate::core::test_kits::unique_temp_dir(&format!("ledger-{name}")).join(LEDGER_FILE)
    }

    /// A newer build may write an `origin` this one does not know. That used
    /// to fail the whole file's parse, so the ledger loaded empty and the next
    /// save (any duplicate, delete or rename) erased every record in it.
    #[test]
    fn an_unknown_origin_costs_nothing_and_survives_a_save() {
        let path = scratch_ledger("future-origin");
        let mut future = serde_json::to_value(record(UTOC, "future.ubulk")).unwrap();
        future["origin"] = serde_json::json!("ImportedFromMod");
        // A row whose shape this build cannot read at all is kept raw.
        let alien = serde_json::json!({ "utoc_path": 7, "shape": "from the future" });
        let file = serde_json::json!({
            "version": 2,
            "tags": [future, serde_json::to_value(record(UTOC, "known.ubulk")).unwrap(), alien],
        });
        fs::write(&path, serde_json::to_vec_pretty(&file).unwrap()).unwrap();

        let mut ledger = CreatedTagLedger::load_from(&path);
        let found = ledger.find(Path::new(UTOC), "future.ubulk").cloned();
        ledger.record(record(UTOC, "new.ubulk"));
        ledger.save_to(&path).unwrap();
        let reloaded: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let _ = fs::remove_dir_all(path.parent().unwrap());

        assert_eq!(
            found.map(|record| record.origin),
            Some(CreatedTagOrigin::Unrecognized("ImportedFromMod".to_owned()))
        );
        let rows = reloaded["tags"].as_array().unwrap();
        assert_eq!(rows.len(), 4, "{rows:#?}");
        assert!(rows.iter().any(|row| row["origin"] == "ImportedFromMod"));
        assert!(rows.contains(&alien));
        assert!(rows.iter().any(|row| row["ubulk_path"] == "known.ubulk"));
    }

    /// A file that cannot be parsed at all is never written over.
    #[test]
    fn a_ledger_that_failed_to_load_is_not_saved_over() {
        let path = scratch_ledger("truncated");
        let original = b"{ \"version\": 1, \"tags\": [ { \"utoc_path\": \"C:/";
        fs::write(&path, original).unwrap();

        let mut ledger = CreatedTagLedger::load_from(&path);
        ledger.record(record(UTOC, "new.ubulk"));
        let saved = ledger.save_to(&path);
        let on_disk = fs::read(&path).unwrap();
        let _ = fs::remove_dir_all(path.parent().unwrap());

        assert!(saved.is_err(), "the save is refused and says why");
        assert_eq!(on_disk, original, "the file is left exactly as it was");
    }

    // Every saved format Baboon reads, fed through the real readers from the
    // synthetic samples in `testdata/compat` (see its README; regenerate with
    // `gen_samples.py`). Old files must keep loading, files a newer build wrote
    // must not be destroyed by this one, and the cases a reader refuses are
    // pinned beside the ones it accepts, so a reader that accepted everything
    // would fail here too.

    #[test]
    fn compat_duplicate_ledger() {
        use crate::core::created_tags::{CreatedTagLedger, CreatedTagOrigin};
        let ledger_dir = compat_samples().join("ledger");
        let utoc = Path::new(
            r"D:\XboxGames\Halo Campaign Evolved\Content\Meteorite\Content\Paks\~mods\mymod_P.utoc",
        );
        let copy = "Meteorite/Content/Tags/objects/characters/marine/marine_copy-biped.ubulk";

        let current = CreatedTagLedger::load_from(&ledger_dir.join("campaign_duplicates.json"));
        assert_eq!(
            current.find(utoc, &copy.to_ascii_uppercase()).map(|record| &record.origin),
            Some(&CreatedTagOrigin::Authored),
            "payload paths compare without case"
        );
        let v0 = CreatedTagLedger::load_from(
            &ledger_dir.join("campaign_duplicates.v0_no_version_no_origin.json"),
        );
        assert_eq!(
            v0.find(utoc, copy).map(|record| &record.origin),
            Some(&CreatedTagOrigin::Authored),
            "a row from before `origin` existed was a duplicate"
        );

        // A newer build's ledger: the unknown origin is kept and is not deletable
        // as Authored; the row of an unknown shape is kept raw. Saving writes all
        // three back (8c6da07). Before that, the next save erased the file.
        let future_path = ledger_dir.join("campaign_duplicates.future_origin.json");
        let future = CreatedTagLedger::load_from(&future_path);
        assert_eq!(
            future.find(utoc, copy).map(|record| &record.origin),
            Some(&CreatedTagOrigin::Unrecognized("ImportedFromMod".to_owned()))
        );
        assert_eq!(
            future.find(utoc, "x.ubulk").map(|record| &record.origin),
            Some(&CreatedTagOrigin::Authored)
        );
        let scratch = unique_temp_dir("ledger");
        let saved = scratch.join("campaign_duplicates.json");
        future.save_to(&saved).expect("save");
        let written: Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
        let stored = compat_json("ledger/campaign_duplicates.future_origin.json");
        let rows = written["tags"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        for row in stored["tags"].as_array().unwrap() {
            assert!(rows.contains(row), "{row} written back unchanged");
        }

        // Not a ledger at all: it loads empty, and saving leaves it as it is.
        let truncated = std::fs::read(ledger_dir.join("campaign_duplicates.truncated.json")).unwrap();
        let damaged = scratch.join("damaged.json");
        std::fs::write(&damaged, &truncated).unwrap();
        let empty = CreatedTagLedger::load_from(&damaged);
        assert!(empty.is_empty());
        assert!(empty.save_to(&damaged).is_err());
        assert_eq!(std::fs::read(&damaged).unwrap(), truncated);
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn duplicate_backup_is_exact_manifested_and_read_only() {
        let root = crate::core::test_kits::unique_temp_path("duplicate-backup");
        fs::create_dir_all(&root).unwrap();
        let utoc = root.join("pakchunk7-WinGDK.utoc");
        let ucas = root.join("pakchunk7-WinGDK.ucas");
        let original = b"exact toc bytes\0\x01".to_vec();
        fs::write(&utoc, &original).unwrap();
        fs::write(&ucas, vec![4u8; 37]).unwrap();
        let backup = create_duplicate_backup(&utoc).unwrap();
        assert_eq!(fs::read(&backup.utoc).unwrap(), original);
        assert_eq!(
            backup.manifest.file_name().unwrap().to_string_lossy(),
            "pakchunk7-WinGDK.utoc.baboon-duplicate-backup.manifest.json"
        );
        assert!(fs::metadata(&backup.utoc).unwrap().permissions().readonly());
        assert!(
            fs::metadata(&backup.manifest)
                .unwrap()
                .permissions()
                .readonly()
        );
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&backup.manifest).unwrap()).unwrap();
        assert_eq!(manifest["version"], DUPLICATE_BACKUP_VERSION);
        assert_eq!(manifest["original_ucas_length"], 37);

        // A container can legitimately be written to more than once — duplicate,
        // delete, duplicate again — so a second backup takes the next slot
        // instead of failing, and never disturbs the first.
        fs::write(&utoc, b"second generation").unwrap();
        let second = create_duplicate_backup(&utoc).unwrap();
        assert_ne!(second.utoc, backup.utoc);
        assert_eq!(fs::read(&backup.utoc).unwrap(), original);
        assert_eq!(fs::read(&second.utoc).unwrap(), b"second generation");
        reset_readonly_and_remove(&second.manifest);
        reset_readonly_and_remove(&second.utoc);
        reset_readonly_and_remove(&backup.manifest);
        reset_readonly_and_remove(&backup.utoc);
        let _ = fs::remove_file(utoc);
        let _ = fs::remove_file(ucas);
        let _ = fs::remove_dir(&root);
    }

    #[test]
    fn duplicate_backup_never_writes_over_an_occupied_slot() {
        // A backup is the only record of a state the container can still be
        // walked back to, so an occupied slot is stepped over, never reused —
        // even when what occupies it is not something Baboon wrote.
        let root = crate::core::test_kits::unique_temp_path("duplicate-backup-occupied-slot");
        fs::create_dir_all(&root).unwrap();
        let utoc = root.join("pakchunk8-WinGDK.utoc");
        let ucas = root.join("pakchunk8-WinGDK.ucas");
        fs::write(&utoc, b"original toc").unwrap();
        fs::write(&ucas, b"ucas").unwrap();
        let manifest = backup_sibling_path(&utoc, DUPLICATE_BACKUP_MANIFEST_SUFFIX).unwrap();
        fs::write(&manifest, b"keep").unwrap();

        let backup = create_duplicate_backup(&utoc).unwrap();
        assert_ne!(backup.manifest, manifest);
        assert_eq!(fs::read(&manifest).unwrap(), b"keep");
        assert_eq!(fs::read(&backup.utoc).unwrap(), b"original toc");

        reset_readonly_and_remove(&backup.manifest);
        reset_readonly_and_remove(&backup.utoc);
        let _ = fs::remove_file(manifest);
        let _ = fs::remove_file(utoc);
        let _ = fs::remove_file(ucas);
        let _ = fs::remove_dir(&root);
    }
}
