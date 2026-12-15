//! Finding the blobs in the user's Halo 2 kit executables (research 6
//! section 4).
//!
//! Each executable is searched for the `DXBC` magic; a candidate is kept
//! only when its size field fits the file and its container checksum
//! verifies, so a stray `DXBC` in data is never mistaken for a shader. Each
//! kept container is recognised by [`manifest::identify`], never by address.
//!
//! `halo2_tag_test.exe`, `sapien.exe`, `tool.exe`, `halo2_mcc_tool.exe` and
//! `halo2_mcc_guerilla.exe` each carry all 51 (113 containers);
//! `tool_fast.exe` carries 46 (no decals). They are read in that order, and
//! the next is read only while a role is still missing. The result is cached
//! per kit root by each executable's size and modification time.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use super::container::{self, Checksum, HEADER_LEN};
use super::manifest::{self, Match, Role};
use super::wgsl::{Bindings, Translation};
use super::{Error, Shader};

/// The kit executables that carry the blobs, in the order they are read.
pub const KIT_EXECUTABLES: [&str; 6] = [
    "halo2_tag_test.exe",
    "sapien.exe",
    "tool.exe",
    "halo2_mcc_tool.exe",
    "halo2_mcc_guerilla.exe",
    "tool_fast.exe",
];

/// Larger than any shader container; a size field above it is not one.
const MAX_CONTAINER: usize = 4 << 20;

/// The containers found in one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    /// Each verified container: its offset and length.
    pub containers: Vec<(usize, usize)>,
    /// `DXBC` magics whose size or checksum did not hold.
    pub rejected: usize,
}

/// Every verified container in `bytes`.
pub fn find_containers(bytes: &[u8]) -> Scan {
    let mut scan = Scan::default();
    let mut at = 0;
    while let Some(found) = bytes.get(at..).and_then(|rest| rest.windows(4).position(|w| w == &container::MAGIC[..])) {
        let start = at + found;
        let blob = container::claimed_len(&bytes[start..])
            .filter(|&len| (HEADER_LEN..=MAX_CONTAINER).contains(&len))
            .and_then(|len| bytes.get(start..start + len));
        match blob {
            Some(blob) if container::verifies(blob) => {
                scan.containers.push((start, blob.len()));
                at = start + blob.len();
            }
            _ => {
                scan.rejected += 1;
                at = start + 4;
            }
        }
    }
    scan
}

/// A blob the library holds for a role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub matched: Match,
    pub bytes: Vec<u8>,
    pub source: PathBuf,
    pub offset: usize,
}

/// A verified container the manifest does not know, or that would not
/// parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unrecognised {
    pub checksum: Checksum,
    pub source: PathBuf,
    pub offset: usize,
    /// Why: unknown by checksum and structure, or the decoder's refusal.
    pub reason: String,
}

/// The blobs found in a kit, by role.
#[derive(Debug, Clone, Default)]
pub struct Library {
    found: BTreeMap<Role, Found>,
    /// Containers that were not used, once each by checksum.
    pub unrecognised: Vec<Unrecognised>,
    /// The executables read.
    pub sources: Vec<PathBuf>,
    /// Executables that could not be read.
    pub problems: Vec<String>,
}

impl Library {
    /// Read the kit at `kit_root` (the folder holding `tags` and the
    /// executables). Missing executables are skipped; a kit without any
    /// gives an empty library, and every caller keeps its stand-ins.
    pub fn from_kit(kit_root: &Path) -> Library {
        let mut library = Library::default();
        let mut structural = Vec::new();
        for name in KIT_EXECUTABLES {
            if library.found.len() == Role::ALL.len() {
                break;
            }
            let path = kit_root.join(name);
            if !path.is_file() {
                continue;
            }
            match std::fs::read(&path) {
                Ok(bytes) => library.add_executable(&path, &bytes, &mut structural),
                Err(error) => library.problems.push(format!("{}: {error}", path.display())),
            }
        }
        library.settle(structural);
        library
    }

    /// The library from one executable's bytes (tests, and callers that
    /// already hold the file).
    pub fn from_executable(path: &Path, bytes: &[u8]) -> Library {
        let mut library = Library::default();
        let mut structural = Vec::new();
        library.add_executable(path, bytes, &mut structural);
        library.settle(structural);
        library
    }

    /// Take exact matches now; hold structural ones until every executable
    /// has had its chance to supply the role exactly.
    fn add_executable(&mut self, path: &Path, bytes: &[u8], structural: &mut Vec<(Role, Found)>) {
        self.sources.push(path.to_path_buf());
        for (offset, len) in find_containers(bytes).containers {
            let blob = &bytes[offset..offset + len];
            let checksum = container::stored_checksum(blob).unwrap_or_default();
            if self.found.values().any(|found| container::stored_checksum(&found.bytes) == Some(checksum))
                || self.unrecognised.iter().any(|unrecognised| unrecognised.checksum == checksum)
                || structural.iter().any(|(_, found)| container::stored_checksum(&found.bytes) == Some(checksum))
            {
                continue;
            }
            let found = |matched| Found { matched, bytes: blob.to_vec(), source: path.to_path_buf(), offset };
            let matched = match Shader::parse(blob) {
                Ok(shader) => manifest::identify(&shader),
                Err(error) => {
                    self.unrecognised.push(Unrecognised {
                        checksum,
                        source: path.to_path_buf(),
                        offset,
                        reason: format!("does not decode: {error}"),
                    });
                    continue;
                }
            };
            match matched {
                Match::Exact(role) => {
                    self.found.entry(role).or_insert_with(|| found(matched));
                }
                Match::Structural(role) => structural.push((role, found(matched))),
                Match::Unknown => self.unrecognised.push(Unrecognised {
                    checksum,
                    source: path.to_path_buf(),
                    offset,
                    reason: "checksum not in the manifest and structure matches no single role".to_owned(),
                }),
            }
        }
    }

    /// Structural matches fill only the roles no executable supplied exactly.
    fn settle(&mut self, structural: Vec<(Role, Found)>) {
        for (role, found) in structural {
            match self.found.entry(role) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(found);
                }
                std::collections::btree_map::Entry::Occupied(_) => self.unrecognised.push(Unrecognised {
                    checksum: container::stored_checksum(&found.bytes).unwrap_or_default(),
                    source: found.source,
                    offset: found.offset,
                    reason: format!("looks like {} but that role was found exactly", role.name()),
                }),
            }
        }
    }

    /// The blob for `role`, if the kit has one.
    pub fn get(&self, role: Role) -> Option<&Found> {
        self.found.get(&role)
    }

    /// How many roles were found.
    pub fn len(&self) -> usize {
        self.found.len()
    }

    pub fn is_empty(&self) -> bool {
        self.found.is_empty()
    }

    /// The roles the kit did not supply; callers use their stand-ins.
    pub fn missing(&self) -> Vec<Role> {
        Role::ALL.into_iter().filter(|role| !self.found.contains_key(role)).collect()
    }

    /// `role`'s blob parsed and translated, or why not (the role is missing,
    /// or the blob was refused).
    pub fn translate(&self, role: Role, bindings: &Bindings) -> Result<(Shader, Translation), Error> {
        let found = self
            .get(role)
            .ok_or_else(|| Error::new(format!("{}: not found in the kit", role.name())))?;
        let shader = Shader::parse(&found.bytes)?;
        let translation = shader.translate(bindings)?;
        Ok((shader, translation))
    }

    /// Lines worth logging: structural matches, misses of roles a level
    /// preview needs, unrecognised containers and unreadable files.
    pub fn report(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for (role, found) in &self.found {
            if found.matched == Match::Structural(*role) {
                lines.push(format!(
                    "Halo 2 shader {}: checksum {} is not in the manifest; matched by its constants ({} at {:#x})",
                    role.name(),
                    container::checksum_hex(&container::stored_checksum(&found.bytes).unwrap_or_default()),
                    found.source.display(),
                    found.offset
                ));
            }
        }
        for role in self.missing() {
            if role.level_preview_needs() {
                lines.push(format!("Halo 2 shader {}: not found in the kit; using the stand-in", role.name()));
            }
        }
        for unrecognised in &self.unrecognised {
            lines.push(format!(
                "Halo 2 shader container {} ({} at {:#x}): {}",
                container::checksum_hex(&unrecognised.checksum),
                unrecognised.source.display(),
                unrecognised.offset,
                unrecognised.reason
            ));
        }
        lines.extend(self.problems.iter().cloned());
        lines
    }
}

/// Each executable's path, size and modification time: the cache key.
type Stamp = Vec<(PathBuf, u64, Option<SystemTime>)>;

fn stamp(kit_root: &Path) -> Stamp {
    KIT_EXECUTABLES
        .iter()
        .filter_map(|name| {
            let path = kit_root.join(name);
            let metadata = std::fs::metadata(&path).ok()?;
            Some((path, metadata.len(), metadata.modified().ok()))
        })
        .collect()
}

static CACHE: Mutex<Vec<(PathBuf, Stamp, Arc<Library>)>> = Mutex::new(Vec::new());

/// [`Library::from_kit`], cached per kit root until an executable's size or
/// modification time changes.
pub fn cached(kit_root: &Path) -> Arc<Library> {
    let key = stamp(kit_root);
    let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, _, library)) = cache.iter().find(|(root, stamp, _)| root == kit_root && *stamp == key) {
        return Arc::clone(library);
    }
    let library = Arc::new(Library::from_kit(kit_root));
    cache.retain(|(root, _, _)| root != kit_root);
    cache.push((kit_root.to_path_buf(), key, Arc::clone(&library)));
    library
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_containers_whose_checksum_verifies_are_found() {
        let shex = super::super::bytecode::tests::program(&[super::super::bytecode::tests::opcode(62, 1)]);
        let good = container::build(&[(*b"SHEX", &shex)]);
        let mut bytes = b"MZ padding DXBC not a container ".to_vec();
        let at = bytes.len();
        bytes.extend_from_slice(&good);
        bytes.extend_from_slice(b" more DXBC");
        let mut damaged = good.clone();
        *damaged.last_mut().unwrap() ^= 1;
        let damaged_at = bytes.len();
        bytes.extend_from_slice(&damaged);
        let scan = find_containers(&bytes);
        assert_eq!(scan.containers, vec![(at, good.len())]);
        // The stray magic, the trailing one and the damaged container.
        assert_eq!(scan.rejected, 3, "{damaged_at}");

        // Verified but unknown: neither the manifest nor structure names it.
        let library = Library::from_executable(Path::new("x.exe"), &bytes);
        assert!(library.is_empty());
        assert_eq!(library.unrecognised.len(), 1);
        assert_eq!(library.missing().len(), 51);
        assert!(library.translate(Role::ScreenGamma, &Bindings::default()).is_err());
        assert!(library.report().iter().any(|line| line.contains("screen.gamma") && line.contains("stand-in")));
    }

    #[test]
    fn a_kit_without_executables_gives_an_empty_library() {
        let library = cached(Path::new("<no such kit>"));
        assert!(library.is_empty() && library.sources.is_empty());
    }
}
