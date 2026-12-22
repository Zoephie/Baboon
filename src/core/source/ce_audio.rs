//! Campaign Evolved sound-tag → Wwise media resolution.
//!
//! Every earlier Blam engine stores sample data in the `sound` tag itself. CE
//! does not: its `sound` tag is metadata only, and the audio lives in Wwise. The
//! binding is expressed as UE package imports out of the tag's cooked `.uasset`
//! wrapper:
//!
//! ```text
//! /Game/Tags/sound/<path>-sound
//!   -> /Game/Audio/<path>/<name>_player_variant     (BlamAudioSoundCombiner)
//!      -> .../<name>_player | <name>_non-player     (BlamAudioSound)
//!         -> /Game/Wwise/Events/Play_<event>        (SFX)
//!         -> /Game/WwiseAudio/Events/.../Play_<ev>  (systemic voice)
//! ```
//!
//! The terminal `AkAudioEvent` names the `.wem` media per language. That media
//! is *not* in IoStore — it is staged loose in the legacy `.pak` containers —
//! so playback needs both indexes: [`ContainerPackageIndex`] to walk the
//! imports and a `PakSet` to fetch the bytes. [`CeSounds`] holds the two for a
//! loaded source.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use blam_tags::MountId;
use blam_tags::audio::wwise::{BankIndex, HircIndex};
use blam_tags::iostore::IoStoreArchive;
use blam_tags::iostore::container::pak::PakSet;
use blam_tags::iostore::package::ue_types::FPackageObjectIndex;
use blam_tags::iostore::object::usmap::Usmap;
use blam_tags::iostore::asset::wwise_event::{EventCookedData, read_event_cooked_data};
use blam_tags::iostore::package::zen::FZenPackageHeader;
use blam_tags_definitions::runtime::TagReference;

use super::{ContainerPackageIndex, ContainerTagIndex, MountedContainer, TagSource};

/// Where Wwise media is mounted inside the legacy `.pak` set. Media paths in
/// the cooked event data are relative to this.
const WWISE_MOUNT: &str = "Meteorite/Content/WwiseAudio";

/// Where the pak set has the file at this Wwise-mount-relative path.
fn wwise_path(rel_path: &str) -> String {
    format!("{WWISE_MOUNT}/{rel_path}")
}

/// Guard against a pathological import graph; the real chains are 3–4 deep.
const MAX_PACKAGE_VISITS: usize = 512;

/// Where one permutation's bytes sit inside the pak set.
///
/// Roughly a tenth of the game's sounds are cooked with their media *inside* a
/// SoundBank rather than staged as loose `.wem` — for those, the event's cooked
/// data lists banks and no media at all, and the permutations only become
/// visible after reading the bank's own event graph.
#[derive(Clone, Debug)]
pub enum CeMediaLocation {
    /// A loose `.wem` under the Wwise mount, e.g. `Media/43/43030714.wem`.
    Loose(String),
    /// Embedded in a SoundBank's `DATA` chunk, e.g. `772982525.bnk`, keyed by
    /// [`CeSoundMedia::media_id`].
    Bank(String),
}

/// One playable permutation resolved from a CE sound tag.
#[derive(Clone, Debug)]
pub struct CeSoundMedia {
    /// Wwise event that plays it, e.g. `Play_Foo_Bar`.
    pub event_name: String,
    /// Wwise language: `SFX` for non-localized, else e.g. `English(US)`.
    pub language: String,
    /// Wwise short id (also the file stem, and the key into a bank's media).
    pub media_id: u32,
    /// Where the bytes live within the pak set's Wwise mount.
    pub location: CeMediaLocation,
    /// Authoring `.wav` name — the closest thing to a permutation name. Empty
    /// for bank-embedded media, which carries no debug name.
    pub source_name: String,
}

impl CeSoundMedia {
    /// Path to look up in the pak set — the `.wem` itself, or the bank holding it.
    pub fn mounted_path(&self) -> String {
        match &self.location {
            CeMediaLocation::Loose(path) | CeMediaLocation::Bank(path) => wwise_path(path),
        }
    }

    /// Where the audio comes from, for the player's provenance column.
    pub fn location_label(&self) -> String {
        match &self.location {
            CeMediaLocation::Loose(path) => path.clone(),
            CeMediaLocation::Bank(bank) => format!("{bank} \u{2192} {}", self.media_id),
        }
    }

    /// Short label for the UI: the source `.wav` stem when known, else the id.
    pub fn display_name(&self) -> String {
        let stem = self
            .source_name
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(&self.source_name)
            .trim_end_matches(".wav");
        if stem.is_empty() {
            self.media_id.to_string()
        } else {
            stem.to_string()
        }
    }
}

/// Everything a CE sound tag binds to, grouped by the events it reaches.
#[derive(Clone, Debug, Default)]
pub struct CeSoundBinding {
    pub events: Vec<EventCookedData>,
    pub media: Vec<CeSoundMedia>,
}

impl CeSoundBinding {
    pub fn is_empty(&self) -> bool {
        self.media.is_empty()
    }

    /// Distinct languages across all media, in first-seen order, `SFX` first.
    pub fn languages(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for m in &self.media {
            if !out.iter().any(|l| l.eq_ignore_ascii_case(&m.language)) {
                out.push(m.language.clone());
            }
        }
        out.sort_by_key(|l| !l.eq_ignore_ascii_case("SFX"));
        out
    }

    /// Media for one language, decided event by event: each event's media in
    /// that language, else its `SFX` media (a non-localized event carries only
    /// `SFX` no matter which language the user picked), else all of it. A tag
    /// that reaches one localized and one non-localized event shows both, in
    /// binding order. Never returns empty while the binding holds media — a
    /// tag that resolved audio must show rows for it.
    pub fn media_for_language(&self, language: &str) -> Vec<&CeSoundMedia> {
        // Per event: whether it has the language, and whether it has `SFX`.
        let mut carries: std::collections::HashMap<&str, (bool, bool)> = std::collections::HashMap::new();
        for m in &self.media {
            let entry = carries.entry(m.event_name.as_str()).or_default();
            entry.0 |= m.language.eq_ignore_ascii_case(language);
            entry.1 |= m.language.eq_ignore_ascii_case("SFX");
        }
        self.media
            .iter()
            .filter(|m| match carries.get(m.event_name.as_str()) {
                Some((true, _)) => m.language.eq_ignore_ascii_case(language),
                Some((false, true)) => m.language.eq_ignore_ascii_case("SFX"),
                _ => true,
            })
            .collect()
    }

    /// Which language to show, given the player's current selection.
    ///
    /// `preferred` is only honoured when this tag actually carries it —
    /// localized voice has no `SFX` entry and non-localized audio has *only*
    /// `SFX`, so a selection made against one shape must not blank the other.
    /// With nothing selected, prefer English before falling back to whatever
    /// the event cooked (the list is otherwise in first-seen order, which
    /// would land on whichever language the first event happened to list).
    pub fn language_to_show(&self, preferred: Option<&str>) -> String {
        let languages = self.languages();
        let has = |name: &str| {
            languages
                .iter()
                .find(|l| l.eq_ignore_ascii_case(name))
                .cloned()
        };

        preferred
            .and_then(has)
            .or_else(|| has("English(US)"))
            .or_else(|| has("English(UK)"))
            .or_else(|| languages.first().cloned())
            .unwrap_or_else(|| "SFX".to_string())
    }
}

/// The cooked package name for a mounted tag payload.
///
/// A tag's browser entry points at its `.ubulk` (the Reach tag bytes); the
/// import graph lives in the sibling `.uasset` wrapper, so swap the extension
/// before looking the package up.
pub fn tag_package_for_rel_path(rel_path: &str) -> Option<String> {
    let base = rel_path
        .strip_suffix(".ubulk")
        .or_else(|| rel_path.strip_suffix(".uasset"))?;
    super::container_package_name(&format!("{base}.uasset"))
}

/// Read a cooked package's Zen header plus its first export's serial range.
fn read_package(sounds: &MountedSounds, package: &str) -> Option<(FZenPackageHeader, Vec<u8>)> {
    let (container, rel) = sounds.packages.lookup(package)?;
    let bytes = sounds.archives.get(container)?.read(rel).ok()?;
    let header = FZenPackageHeader::from_ce_bytes(&bytes).ok()?;
    Some((header, bytes))
}

/// Whether a package is a Wwise event, decided by the class it exports rather
/// than where it sits.
///
/// Path prefixes do not work: events are spread over at least three roots
/// (`/Game/Wwise/Events`, `/Game/WwiseAudio/Events`, and `/Game/Audio/Audio_FI/…`
/// mixed in among the `BlamAudioSound` assets), and each root missed silently
/// unbinds every tag that reaches through it. The export class is the thing
/// that actually defines an event.
fn exports_ak_audio_event(header: &FZenPackageHeader) -> bool {
    header.exports_class(FPackageObjectIndex::create_script_import(
        AK_AUDIO_EVENT_CLASS,
    ))
}

/// The native `AkAudioEvent` UClass, as it appears in a cooked package's
/// `class_index` (a `ScriptImport` hash of this path).
const AK_AUDIO_EVENT_CLASS: &str = "/Script/AkAudio.AkAudioEvent";

/// Whether a package is worth walking into while looking for events. The audio
/// graph is confined to these roots; without a bound the walk would wander the
/// whole cooked package graph.
fn is_audio_package(lower: &str) -> bool {
    lower.starts_with("/game/audio/")
        || lower.starts_with("/game/wwise/")
        || lower.starts_with("/game/wwiseaudio/")
}

/// What the sound tag `tag_package` ([`tag_package_for_rel_path`]) plays, found
/// by walking its package's imports to the Wwise events they reach. Blocks, so
/// only a worker may ask; a binding found is kept in `sounds`, and asking again
/// costs a look-up.
///
/// Empty for the many `sound` tags that are unbound stubs with no imports at
/// all: that is a normal state, not an error.
pub fn resolve_sound_binding(sounds: &CeSounds, tag_package: &str) -> Arc<CeSoundBinding> {
    let package = tag_package.to_ascii_lowercase();
    let mounts = sounds.mounts();
    let kept = &sounds.0.kept.bindings;
    if let Some(found) = locked(kept).of(&mounts).get(&package) {
        return found.clone();
    }
    match walk_sound_binding(sounds, tag_package) {
        // Two workers may have walked the same tag; both get the first one's.
        Walked::Whole(binding) => locked(kept).of(&mounts).entry(package).or_insert_with(|| Arc::new(binding)).clone(),
        Walked::WithoutPaks(binding) => Arc::new(binding),
    }
}

enum Walked {
    Whole(CeSoundBinding),
    /// An event's media is inside its banks and the paks did not open. They may
    /// the next time, so this is no answer to keep.
    WithoutPaks(CeSoundBinding),
}

/// [`resolve_sound_binding`] without looking at what is kept.
///
/// The pak set is needed only for events whose media is cooked *inside* a
/// SoundBank: those name no media in the package at all, so the permutations
/// have to be read out of the bank's own event graph. It is shared with the
/// decode workers, so it is locked only for each such event, never across the
/// package walk: a running decode does not wait for this to finish.
fn walk_sound_binding(sounds: &CeSounds, tag_package: &str) -> Walked {
    let mut binding = CeSoundBinding::default();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    let mut event_packages: Vec<(FZenPackageHeader, Vec<u8>)> = Vec::new();

    seen.insert(tag_package.to_ascii_lowercase());
    queue.push_back(tag_package.to_string());
    let mut visits = 0usize;

    while let Some(package) = queue.pop_front() {
        visits += 1;
        if visits > MAX_PACKAGE_VISITS {
            break;
        }
        let Some((header, bytes)) = read_package(&sounds.0, &package) else {
            continue;
        };
        // An event is a leaf: it holds the media, and nothing further to walk.
        if exports_ak_audio_event(&header) {
            event_packages.push((header, bytes));
            continue;
        }
        for import in &header.imported_package_names {
            let lower = import.to_ascii_lowercase();
            if !seen.insert(lower.clone()) {
                continue;
            }
            if is_audio_package(&lower) {
                queue.push_back(import.clone());
            }
        }
    }

    let mut paks_open = true;
    for (header, bytes) in &event_packages {
        let Some(usmap) = Usmap::meteorite_shared() else {
            break;
        };
        let Some(export) = header.find_export_of_class(FPackageObjectIndex::create_script_import(
            AK_AUDIO_EVENT_CLASS,
        )) else {
            continue;
        };
        // Sizes from game files: corrupt ones must skip the event, never
        // overflow.
        let Some(body) = export_body_range(
            u64::from(header.summary.header_size),
            export.cooked_serial_offset,
            export.cooked_serial_size,
        )
        .and_then(|range| bytes.get(range)) else {
            continue;
        };
        let names = header.name_map.names();
        let Ok(cooked) = read_event_cooked_data(body, names, usmap) else {
            continue;
        };

        for m in &cooked.media {
            binding.media.push(CeSoundMedia {
                event_name: cooked.event_name.clone(),
                language: m.language.clone(),
                media_id: m.media_id,
                location: CeMediaLocation::Loose(m.path.clone()),
                source_name: m.source_name.clone(),
            });
        }
        // Media-less event: the audio is inside the banks it lists, reachable
        // only through their event graph.
        if cooked.media.is_empty() && !cooked.banks.is_empty() {
            let mut store = locked(&sounds.0.kept.media);
            if store.paks().is_ok() {
                binding.media.extend(bank_embedded_media(&mut store, &cooked));
            } else {
                paks_open = false;
            }
        }
        binding.events.push(cooked);
    }
    if paks_open { Walked::Whole(binding) } else { Walked::WithoutPaks(binding) }
}

/// Resolve an event whose media lives inside its SoundBanks: read each bank,
/// ask its event graph what `Play_…` triggers, and turn every source id into a
/// permutation. Streamed sources still resolve to a loose `.wem` when the pak
/// set actually stages one.
fn bank_embedded_media(store: &mut CeMediaStore, event: &EventCookedData) -> Vec<CeSoundMedia> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<(String, u32)> = BTreeSet::new();
    for bank in &event.banks {
        let Ok(tables) = store.bank(&bank.path) else {
            continue;
        };
        for source in tables.events.resolve_event_id(event.event_id) {
            if !seen.insert((bank.language.clone(), source.source_id)) {
                continue;
            }
            let loose = loose_media_path(source.source_id);
            let location = if source.streamed && store.has_media(&loose) {
                CeMediaLocation::Loose(loose)
            } else {
                CeMediaLocation::Bank(bank.path.clone())
            };
            out.push(CeSoundMedia {
                event_name: event.event_name.clone(),
                language: bank.language.clone(),
                media_id: source.source_id,
                location,
                source_name: String::new(),
            });
        }
    }
    out
}

/// Where a streamed `.wem` is staged: `Media/<first two digits of id>/<id>.wem`,
/// the layout the cooked media paths use.
fn loose_media_path(media_id: u32) -> String {
    let id = media_id.to_string();
    let bucket = &id[..id.len().min(2)];
    format!("Media/{bucket}/{id}.wem")
}

/// The legacy `.pak` set holding a source's Wwise media, opened with the first
/// recording.
///
/// Opening every container parses each one's directory index, so a source can
/// be browsed and edited without ever paying for it.
struct CeMediaStore {
    paks_root: PathBuf,
    paks: Option<PakSet>,
    /// Banks are shared by hundreds of tags (one per character, weapon, level),
    /// so each directory is read once and its recordings separately.
    banks: HashMap<String, Arc<BankTables>>,
    /// Why the set last failed to open, and when. Every media lookup asks for
    /// it, so without this a missing or empty `Paks` folder was scanned again
    /// on every call.
    failed: Option<(String, Instant)>,
}

/// What a bank says besides its audio.
struct BankTables {
    /// Which recordings each event plays.
    events: HircIndex,
    /// Where in the bank each embedded recording lies.
    recordings: HashMap<u32, Range<u64>>,
}

/// How long a pak set that failed to open is taken as still failing.
const PAKS_RETRY: Duration = Duration::from_secs(5);

impl CeMediaStore {
    fn new(paks_root: PathBuf) -> Self {
        Self { paks_root, paks: None, banks: HashMap::new(), failed: None }
    }

    fn paks(&mut self) -> Result<&mut PakSet> {
        if self.paks.is_none() {
            if let Some((error, at)) = &self.failed
                && at.elapsed() < PAKS_RETRY
            {
                return Err(anyhow!("{error}"));
            }
            match open_pak_set(&self.paks_root) {
                Ok(set) => {
                    self.failed = None;
                    self.paks = Some(set);
                }
                Err(error) => {
                    self.failed = Some((format!("{error:#}"), Instant::now()));
                    return Err(error);
                }
            }
        }
        self.paks.as_mut().context("the pak set is not open")
    }

    /// Whether the pak set stages a file at this Wwise-mount-relative path.
    fn has_media(&mut self, rel_path: &str) -> bool {
        self.paks().is_ok_and(|set| set.contains(&wwise_path(rel_path)))
    }

    fn bank(&mut self, bank_path: &str) -> Result<Arc<BankTables>> {
        if let Some(bank) = self.banks.get(bank_path) {
            return Ok(bank.clone());
        }
        let bank = Arc::new(BankTables::read(self.paks()?, bank_path)?);
        self.banks.insert(bank_path.to_owned(), bank.clone());
        Ok(bank)
    }

    /// Read one media entry's encoded bytes out of the pak set.
    fn read(&mut self, media: &CeSoundMedia) -> Result<Vec<u8>> {
        let path = media.mounted_path();
        let bytes = match &media.location {
            CeMediaLocation::Loose(_) => self.paks()?.read(&path),
            CeMediaLocation::Bank(bank_path) => {
                let bank = self.bank(bank_path)?;
                let span = bank
                    .recordings
                    .get(&media.media_id)
                    .ok_or_else(|| anyhow!("{bank_path} holds no media {}", media.media_id))?;
                self.paks()?.read_range(&path, span.clone())
            }
        };
        bytes.with_context(|| format!("reading {path} from the pak set"))
    }
}

fn open_pak_set(paks_root: &Path) -> Result<PakSet> {
    let set = PakSet::open_dir(paks_root).with_context(|| format!("opening pak set at {}", paks_root.display()))?;
    if set.is_empty() {
        return Err(anyhow!("no readable .pak containers in {}", paks_root.display()));
    }
    Ok(set)
}

impl BankTables {
    fn read(paks: &mut PakSet, bank_path: &str) -> Result<Self> {
        let path = wwise_path(bank_path);
        let size = paks.uncompressed_len(&path).with_context(|| format!("locating {path} in the pak set"))?;
        let mut reader = PakBankReader { paks, path: &path, size, position: 0 };
        let index = BankIndex::read(&mut reader, 0, size).map_err(|e| anyhow!("reading {path}: {e}"))?;
        let mut events = HircIndex::new();
        events.add_hirc(&index.hirc, index.version);
        events.finalize();
        let mut recordings = HashMap::new();
        for (id, offset, size) in index.embedded {
            // Of two with one id the bank plays the first.
            recordings.entry(id).or_insert(offset..offset + u64::from(size));
        }
        Ok(Self { events, recordings })
    }
}

/// The bank index seeks over DATA; a seek does not fetch compressed blocks.
struct PakBankReader<'a> {
    paks: &'a mut PakSet,
    path: &'a str,
    size: u64,
    position: u64,
}

impl Read for PakBankReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let end = self.position.saturating_add(buf.len() as u64).min(self.size);
        if end <= self.position {
            return Ok(0);
        }
        let bytes = self.paks.read_range(self.path, self.position..end)
            .map_err(io::Error::other)?;
        buf[..bytes.len()].copy_from_slice(&bytes);
        self.position += bytes.len() as u64;
        Ok(bytes.len())
    }
}

impl Seek for PakBankReader<'_> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.position = match from {
            SeekFrom::Start(position) => Some(position),
            SeekFrom::End(offset) => self.size.checked_add_signed(offset),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
        }.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid bank seek"))?;
        Ok(self.position)
    }
}

/// The sounds of one Campaign Evolved source: its containers and package index,
/// its paks (opened with the first recording), what its banks hold and the
/// bindings found so far. Cheap to clone, and usable from any thread.
///
/// It holds the containers' archives, and a mounted pack can only be replaced
/// on disk while nobody but the source does: let it go once its job is done.
#[derive(Clone)]
pub struct CeSounds(Arc<MountedSounds>);

struct MountedSounds {
    kept: Arc<SourceSounds>,
    tags: Arc<ContainerTagIndex>,
    packages: Arc<ContainerPackageIndex>,
    /// By container, as the package index numbers them.
    archives: Vec<Arc<IoStoreArchive>>,
}

/// What the process keeps of a source's sounds for as long as the source is
/// loaded. It names the source without keeping it: a held archive, even a weak
/// one, would keep its pack from being replaced.
struct SourceSounds {
    packages: Weak<ContainerPackageIndex>,
    /// The containers' files, by container.
    utocs: Vec<PathBuf>,
    /// Shared with the decode workers, so it is locked for one read at a time.
    media: Mutex<CeMediaStore>,
    bindings: Mutex<FoundBindings>,
}

#[derive(Default)]
struct FoundBindings {
    /// The containers' files as they were when the bindings were walked.
    mounts: Vec<MountId>,
    by_package: HashMap<String, Arc<CeSoundBinding>>,
}

impl FoundBindings {
    /// The bindings read from the files `mounts`: a pack written since may
    /// bind its tags to something else, so none of the others counts.
    fn of(&mut self, mounts: &[MountId]) -> &mut HashMap<String, Arc<CeSoundBinding>> {
        if self.mounts != mounts {
            self.mounts = mounts.to_vec();
            self.by_package.clear();
        }
        &mut self.by_package
    }
}

impl SourceSounds {
    fn is_of(&self, packages: &Arc<ContainerPackageIndex>, containers: &[MountedContainer]) -> bool {
        std::ptr::eq(self.packages.as_ptr(), Arc::as_ptr(packages))
            && self.utocs.len() == containers.len()
            && self.utocs.iter().zip(containers).all(|(utoc, container)| utoc.as_os_str() == container.utoc_path.as_os_str())
    }
}

/// `mutex`, whether or not a decode panicked while it held it: what is kept
/// here is only ever added to whole.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

static KEPT: Mutex<Vec<Arc<SourceSounds>>> = Mutex::new(Vec::new());

fn take_closed(every: &mut Vec<Arc<SourceSounds>>) -> Option<Vec<Arc<SourceSounds>>> {
    let closed: Vec<_> = every.extract_if(.., |sounds| sounds.packages.strong_count() == 0).collect();
    (!closed.is_empty()).then_some(closed)
}

impl CeSounds {
    /// Take the media stores of closed sources for disposal off the UI
    /// thread. A decode in flight keeps its package index alive until done.
    pub(crate) fn take_closed() -> Option<impl Send + 'static> {
        let mut every = match KEPT.try_lock() {
            Ok(held) => held,
            Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        take_closed(&mut every)
    }

    /// The sounds of `source`; `None` when it is another game's. Asking again
    /// for a loaded source gives the same ones for a lock and a compare, so a
    /// page may ask each frame. A source loaded or mounted again is another
    /// one, and opens its paks anew.
    pub fn of(source: &TagSource) -> Option<Self> {
        let mut every = locked(&KEPT);
        // Whatever is asked about, a source that is closed lets its paks go.
        every.retain(|sounds| sounds.packages.strong_count() > 0);
        let TagSource::IoStoreContainerSet { root, containers, index, packages, .. } = source else {
            return None;
        };
        let known = every.iter().find(|sounds| sounds.is_of(packages, containers)).cloned();
        let kept = known.unwrap_or_else(|| {
            let sounds = Arc::new(SourceSounds {
                packages: Arc::downgrade(packages),
                utocs: containers.iter().map(|container| container.utoc_path.clone()).collect(),
                media: Mutex::new(CeMediaStore::new(root.clone())),
                bindings: Mutex::default(),
            });
            every.push(sounds.clone());
            sounds
        });
        Some(Self(Arc::new(MountedSounds {
            kept,
            tags: index.clone(),
            packages: packages.clone(),
            archives: containers.iter().map(|container| container.archive.clone()).collect(),
        })))
    }

    /// The package [`resolve_sound_binding`] walks from for the sound tag that
    /// another tag, or a page, calls `tag`. `None` when it is not mounted.
    pub fn tag_package(&self, tag: &TagReference) -> Option<String> {
        let group = tag.group.unwrap_or(u32::from_be_bytes(*b"snd!"));
        let (_, rel_path) = self.0.tags.lookup(group, &tag.path)?;
        tag_package_for_rel_path(rel_path)
    }

    /// The encoded bytes of one recording. Of a bank only the recording's own
    /// span is read. Blocks, so only a worker may ask.
    pub fn read(&self, media: &CeSoundMedia) -> Result<Vec<u8>> {
        locked(&self.0.kept.media).read(media)
    }

    /// The containers' files as they are mounted here.
    fn mounts(&self) -> Vec<MountId> {
        self.0.kept.utocs.iter().zip(&self.0.archives).map(|(utoc, archive)| MountId::of(utoc, archive.stamp())).collect()
    }
}

/// Decode one media entry's bytes, as [`CeSounds::read`] returned them.
pub fn decode_media_bytes(
    media: &CeSoundMedia,
    bytes: &[u8],
) -> Result<blam_tags::audio::DecodedPcm> {
    blam_tags::audio::wwise::decode_wem(bytes)
        .map_err(|e| anyhow!("decoding {}: {e}", media.location_label()))
}

/// The bytes of an export's cooked body in its package: after the header,
/// at the export's offset, for its size. `None` when the sum overflows.
fn export_body_range(header_size: u64, offset: u64, size: u64) -> Option<std::ops::Range<usize>> {
    let start = usize::try_from(header_size.checked_add(offset)?).ok()?;
    let end = start.checked_add(usize::try_from(size).ok()?)?;
    Some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pak_folder_that_failed_to_open_is_not_scanned_again_at_once() {
        let root = crate::core::test_kits::unique_temp_dir("ce-paks-empty");
        let mut store = CeMediaStore::new(root.clone());
        let error = store.paks().err().map(|error| format!("{error:#}"));
        assert!(error.is_some(), "an empty folder holds no pak set");
        // Gone, the folder would fail to open with another text.
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(store.paks().err().map(|error| format!("{error:#}")), error, "answered from the failure, not a scan");
    }

    /// A source with `containers` mounted under `root`, as a load makes it.
    fn mounted(root: &Path, containers: Vec<MountedContainer>, packages: ContainerPackageIndex) -> TagSource {
        TagSource::IoStoreContainerSet {
            root: root.to_path_buf(),
            containers,
            index: Default::default(),
            packages: Arc::new(packages),
            shipped: Default::default(),
        }
    }

    /// Pages share what is kept of a loaded source. Loaded again it starts
    /// over, or a pak that was added since would not be heard.
    #[test]
    fn a_source_loaded_again_opens_its_paks_anew() {
        let load = || mounted(Path::new("Paks"), Vec::new(), ContainerPackageIndex::default());
        let first = load();
        let sounds = CeSounds::of(&first).expect("a Campaign Evolved source");
        let again = CeSounds::of(&first).expect("a Campaign Evolved source");
        assert!(Arc::ptr_eq(&sounds.0.kept, &again.0.kept));
        let reloaded = load();
        let other = CeSounds::of(&reloaded).expect("a Campaign Evolved source");
        assert!(!Arc::ptr_eq(&sounds.0.kept, &other.0.kept));

        let closed = Arc::downgrade(&sounds.0.kept);
        drop((first, sounds, again));
        assert!(CeSounds::of(&TagSource::SingleFile { path: PathBuf::from("a.sound") }).is_none());
        assert!(closed.upgrade().is_none(), "a closed source's paks are let go");
    }

    #[test]
    fn the_final_closed_media_store_needs_no_subsequent_open() {
        let packages = Arc::new(ContainerPackageIndex::default());
        let mut every = vec![Arc::new(SourceSounds {
            packages: Arc::downgrade(&packages),
            utocs: Vec::new(),
            media: Mutex::new(CeMediaStore::new(PathBuf::from("Paks"))),
            bindings: Mutex::default(),
        })];
        let retained = Arc::downgrade(&every[0]);
        assert!(take_closed(&mut every).is_none());
        drop(packages);
        let released = take_closed(&mut every).expect("closed store");
        assert!(every.is_empty());
        assert!(retained.upgrade().is_some());
        drop(released);
        assert!(retained.upgrade().is_none());
    }

    #[test]
    fn an_export_range_that_overflows_is_none_rather_than_a_panic() {
        assert_eq!(export_body_range(16, 4, 8), Some(20..28));
        assert_eq!(export_body_range(16, u64::MAX, 8), None);
        assert_eq!(export_body_range(16, 4, u64::MAX), None);
    }

    #[test]
    fn a_resolve_that_reads_no_bank_never_takes_the_media_store_lock() {
        // A decode worker holding the store must not stall a resolve that
        // only walks packages: here the lock is held on this very thread, so
        // taking it again would never return.
        let source = mounted(Path::new("Paks"), Vec::new(), ContainerPackageIndex::default());
        let sounds = CeSounds::of(&source).expect("a Campaign Evolved source");
        let _held = sounds.0.kept.media.lock().unwrap();
        assert!(resolve_sound_binding(&sounds, "/Game/Tags/sound/missing-sound").is_empty());
    }

    #[test]
    fn mounted_path_prefixes_the_wwise_mount() {
        let m = CeSoundMedia {
            event_name: "Play_X".into(),
            language: "SFX".into(),
            media_id: 43030714,
            location: CeMediaLocation::Loose("Media/43/43030714.wem".into()),
            source_name: String::new(),
        };
        assert_eq!(
            m.mounted_path(),
            "Meteorite/Content/WwiseAudio/Media/43/43030714.wem"
        );
        // With no source name, fall back to the id rather than an empty label.
        assert_eq!(m.display_name(), "43030714");
    }

    #[test]
    fn display_name_uses_the_authoring_wav_stem() {
        let m = CeSoundMedia {
            event_name: "Play_X".into(),
            language: "SFX".into(),
            media_id: 1,
            location: CeMediaLocation::Loose("Media/1/1.wem".into()),
            source_name: r"000_Olympus\006_Character\Foo_AR_ReloadMagHit_02.wav".into(),
        };
        assert_eq!(m.display_name(), "Foo_AR_ReloadMagHit_02");
    }

    #[test]
    fn localized_lookup_falls_back_to_sfx() {
        let sfx = CeSoundMedia {
            event_name: "Play_X".into(),
            language: "SFX".into(),
            media_id: 1,
            location: CeMediaLocation::Loose("Media/1/1.wem".into()),
            source_name: String::new(),
        };
        let binding = CeSoundBinding {
            events: Vec::new(),
            media: vec![sfx],
        };
        // A non-localized event has no English(US) entry; asking for one must
        // still play rather than silently returning nothing.
        assert_eq!(binding.media_for_language("English(US)").len(), 1);
        assert_eq!(binding.languages(), vec!["SFX".to_string()]);
    }

    fn media(language: &str, id: u32) -> CeSoundMedia {
        CeSoundMedia {
            event_name: "Play_X".into(),
            language: language.into(),
            media_id: id,
            location: CeMediaLocation::Loose(format!("Media/{language}/{id}.wem")),
            source_name: String::new(),
        }
    }

    /// Localized voice carries no `SFX` entry at all. Showing `SFX` by default
    /// rendered an empty player for every line of dialogue in the game.
    #[test]
    fn localized_only_binding_never_shows_an_empty_player() {
        let binding = CeSoundBinding {
            events: Vec::new(),
            media: vec![
                media("Chinese(PRC)", 1),
                media("English(US)", 2),
                media("German", 3),
            ],
        };

        // Nothing selected: prefer English rather than the alphabetical first.
        let shown = binding.language_to_show(None);
        assert_eq!(shown, "English(US)");
        assert_eq!(binding.media_for_language(&shown).len(), 1);

        // A selection this tag does carry is honoured.
        assert_eq!(binding.language_to_show(Some("German")), "German");

        // A selection it does not carry must still show something.
        let shown = binding.language_to_show(Some("Korean"));
        assert!(
            binding.languages().contains(&shown),
            "fell back to an absent language"
        );
        assert!(!binding.media_for_language(&shown).is_empty());
    }

    /// A tag reaching a localized event and a non-localized one keeps the
    /// non-localized event's `SFX` media while a language is shown: the
    /// fallback is the event's, not the whole binding's.
    #[test]
    fn a_mixed_binding_shows_each_events_own_media_for_a_language() {
        let mut voice = media("English(US)", 1);
        voice.event_name = "Play_Voice".into();
        let mut german = media("German", 2);
        german.event_name = "Play_Voice".into();
        let mut effect = media("SFX", 3);
        effect.event_name = "Play_Effect".into();
        let binding = CeSoundBinding {
            events: Vec::new(),
            media: vec![voice, german, effect],
        };
        let ids = |language: &str| {
            binding.media_for_language(language).iter().map(|m| m.media_id).collect::<Vec<_>>()
        };
        assert_eq!(ids("English(US)"), [1, 3]);
        assert_eq!(ids("German"), [2, 3]);
        assert_eq!(ids("SFX"), [1, 2, 3], "the voice event has no SFX, so all of it shows");
    }

    /// The mirror case: a non-localized tag while the shared selector holds a
    /// language, which must not blank it either.
    #[test]
    fn sfx_only_binding_ignores_a_localized_selection() {
        let binding = CeSoundBinding {
            events: Vec::new(),
            media: vec![media("SFX", 1)],
        };
        assert_eq!(binding.language_to_show(Some("German")), "SFX");
        assert_eq!(binding.media_for_language("German").len(), 1);
    }

    /// Every root the audio graph reaches through has to stay walkable. Events
    /// themselves are found by class, but the walk still needs to *get* to them.
    #[test]
    fn every_audio_root_is_walkable() {
        assert!(is_audio_package(
            "/game/audio/characters/elite/shield_pop_elite"
        ));
        assert!(is_audio_package(
            "/game/audio/audio_fi/character/elites/shield/play_x"
        ));
        assert!(is_audio_package("/game/wwise/events/play_foo"));
        assert!(is_audio_package(
            "/game/wwiseaudio/events/systemic/vo/play_bar"
        ));
        assert!(!is_audio_package("/game/tags/sound/x-sound"));
    }

    /// End-to-end against a real Campaign Evolved install: mount the
    /// containers, walk a known sound tag's imports, and decode the media it
    /// resolves to. Ignored by default — it needs the shipped game.
    ///
    /// Run with:
    ///   BLAM_TEST_CE_PAKS=/path/to/Meteorite/Content/Paks cargo test ce_audio -- --ignored --nocapture
    #[test]
    #[ignore = "requires a Campaign Evolved install; set BLAM_TEST_CE_PAKS"]
    fn resolves_and_decodes_real_sound_tags() {
        let Some(root) = crate::core::test_kits::ce_paks_var() else {
            return;
        };
        let (containers, packages) = crate::core::test_kits::mount_ce_utocs(&root);
        assert!(!packages.is_empty(), "no cooked packages indexed");
        println!(
            "indexed {} packages across {} containers",
            packages.len(),
            containers.len()
        );

        // The app reaches a tag by its browser entry, which points at the
        // `.ubulk` payload — so the `.ubulk` → package mapping must land on a
        // package that actually exists. Check it over every mounted sound tag.
        let mut sound_tags = 0usize;
        let mut resolved = 0usize;
        for c in &containers {
            for e in c.archive.ublock_entries() {
                if !e.path.to_ascii_lowercase().ends_with("-sound.ubulk") {
                    continue;
                }
                sound_tags += 1;
                if tag_package_for_rel_path(&e.path)
                    .is_some_and(|pkg| packages.lookup(&pkg).is_some())
                {
                    resolved += 1;
                }
            }
        }
        println!("sound tags: {sound_tags}, package mapping resolved: {resolved}");
        assert!(sound_tags > 0, "no sound tags mounted");
        assert_eq!(
            sound_tags, resolved,
            "some sound tags had no cooked package"
        );

        let source = mounted(&root, containers, packages);
        let sounds = CeSounds::of(&source).expect("a Campaign Evolved source");

        // One tag per shape the resolution has to handle. Each was silent at
        // some point because the walk assumed the previous one's shape.
        let cases = [
            "/Game/Tags/sound/005_sandbox/006_character/006_character_movement/\
             006_chm_ge_weaanim/006_chm_ge_weaanim_ar_reloadmaghit-sound",
            "/Game/Tags/sound/dialog/combat/bisenti/default/01_contact/ambush-sound",
            // Scripted mission dialogue — the shape that rendered an empty
            // player because it carries no SFX entry.
            "/Game/Tags/sound/scripted/vo_scr_m02halo/m02_00040_cortana-sound",
            // Its event sits under `/Game/Audio/Audio_FI/…` rather than either
            // `Events` root, so a path-prefix test never finds it.
            "/Game/Tags/sound/characters/elite/shield_pop_elite-sound",
            // Media cooked inside a SoundBank: the event names banks and no
            // media, so the permutations come from the bank's own event graph.
            "/Game/Tags/sound/characters/bodyfalls/brute_bodyfalls/brute_bodyfall_dirt-sound",
        ];

        for tag in cases {
            let tag = tag.replace(char::is_whitespace, "");
            let binding = resolve_sound_binding(&sounds, &tag);
            assert!(!binding.is_empty(), "no media resolved for {tag}");
            assert!(Arc::ptr_eq(&binding, &resolve_sound_binding(&sounds, &tag)), "{tag} was walked twice");
            println!(
                "{tag}\n  events={} media={} languages={:?}",
                binding.events.len(),
                binding.media.len(),
                binding.languages()
            );

            // Every event's id must equal the Wwise hash of its own name — a
            // misread of the cooked struct cannot satisfy that.
            for ev in &binding.events {
                assert_eq!(
                    blam_tags::audio::wwise::hash_name(&ev.event_name),
                    ev.event_id,
                    "event id/name mismatch for {}",
                    ev.event_name
                );
            }

            // What the player would actually show with nothing selected must
            // never be empty for a tag that resolved media.
            let shown = binding.language_to_show(None);
            assert!(
                !binding.media_for_language(&shown).is_empty(),
                "{tag} shows no rows for default language {shown}"
            );
            println!("  default language shown: {shown}");

            // And the media has to actually decode to non-silent audio.
            for m in binding.media_for_language(&shown) {
                let bytes = sounds.read(m).expect("read media");
                let pcm = decode_media_bytes(m, &bytes).expect("decode media");
                assert!(
                    !pcm.samples.is_empty(),
                    "{} decoded to nothing",
                    m.location_label()
                );
                let peak = pcm
                    .samples
                    .iter()
                    .map(|s| s.unsigned_abs())
                    .max()
                    .unwrap_or(0);
                assert!(peak > 0, "{} decoded to silence", m.location_label());
                println!(
                    "  {} [{}] {} ch {} Hz peak {peak}  ({})",
                    m.display_name(),
                    m.language,
                    pcm.channels,
                    pcm.sample_rate,
                    m.location_label()
                );
            }
        }
    }

    /// Coverage over every mounted sound tag. Most of the game's audio was
    /// invisible to three separate assumptions in turn (one event root, one
    /// package layout, one bank version), each of which failed silently — so
    /// the guard is a floor on how much of the game resolves, not a spot check.
    ///
    /// Run with:
    ///   BLAM_TEST_CE_PAKS=/path/to/Meteorite/Content/Paks cargo test ce_audio -- --ignored --nocapture
    #[test]
    #[ignore = "requires a Campaign Evolved install; set BLAM_TEST_CE_PAKS"]
    fn most_sound_tags_resolve_to_media() {
        let Some(root) = crate::core::test_kits::ce_paks_var() else {
            return;
        };
        let (containers, packages) = crate::core::test_kits::mount_ce_utocs(&root);
        let mut tag_packages: Vec<String> = containers
            .iter()
            .flat_map(|container| container.archive.ublock_entries())
            .filter(|entry| entry.path.to_ascii_lowercase().ends_with("-sound.ubulk"))
            .filter_map(|entry| tag_package_for_rel_path(&entry.path))
            .collect();
        tag_packages.sort();
        tag_packages.dedup();

        let source = mounted(&root, containers, packages);
        let sounds = CeSounds::of(&source).expect("a Campaign Evolved source");
        let mut bound = 0usize;
        let mut from_banks = 0usize;
        for pkg in &tag_packages {
            let binding = resolve_sound_binding(&sounds, pkg);
            if binding.is_empty() {
                continue;
            }
            bound += 1;
            if binding
                .media
                .iter()
                .any(|m| matches!(m.location, CeMediaLocation::Bank(_)))
            {
                from_banks += 1;
            }
        }
        let total = tag_packages.len();
        println!("{bound}/{total} sound tags resolved media ({from_banks} out of SoundBanks)");
        // Measured 5332/5895 on the 2026.06.26 build; the rest are stubs with
        // no audio asset behind them at all.
        assert!(
            bound * 100 / total >= 88,
            "only {bound}/{total} sound tags resolved"
        );
        assert!(
            from_banks > 400,
            "bank-embedded media stopped resolving ({from_banks})"
        );
    }
}
