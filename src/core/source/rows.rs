//! What the whole kit is asked about each of its tags, as one small row per
//! tag: which tags it references, its field values as text, and the few facts
//! the listings show. A row is made once from the saved tag and kept
//! ([`super::values`] in memory, [`super::index`] on disk), so a question about
//! a kit does not read its tags again.
//!
//! The pass that makes many rows ([`scan_rows`]) and the pass for any other
//! work per tag ([`scan_entries`]) are the same one: several threads that leave
//! room for a load, results in list order, stoppable, and no tag kept after it.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock, mpsc};

use anyhow::{Result, anyhow};
use blam_render::main::load_pool::panic_detail;
use blam_sim::tag_files::TagKit;
use blam_tags::tag_files::tag_field_visitor::visit_fields;
use blam_tags::{TagField, TagFieldData, TagFieldType, TagFile, TagStruct, option_display_name};
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;

use super::index::ReadStamp;
use super::{EntryFingerprint, TagDependencies, TagDependency, TagEntry, TagEntryLocation, TagSource};
use crate::core::game::GameId;
use crate::core::tag_path;

/// What a pass finds out about one saved tag.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KitTagRow {
    pub references: Vec<TagDependency>,
    pub values: TagValues,
}

/// The values half of a row: what field searches and listings are answered
/// from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TagValues {
    /// Every field value as text, lower case, joined with `" · "`, deflated.
    /// Empty: nothing to search, or a group that has none
    /// ([`text_is_searched`]).
    pub text: DeflatedText,
    pub facts: TagFacts,
}

/// The values the listings show. Option names are the ones the editor shows;
/// an option or a name that is not there is empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum TagFacts {
    #[default]
    None,
    Sound {
        class: String,
        compression: String,
    },
    Scenario {
        map_id: i64,
        map_name: String,
    },
}

/// A tag's text, deflated.
///
/// Clones share one place for the bytes: when the index database has taken a
/// row in, the text is let go everywhere at once and read back from there. The
/// default is a text nobody has read; it is told apart from a tag that was
/// read and holds none, so that a row without its text never passes for a tag
/// that does not match.
#[derive(Clone, Default)]
pub struct DeflatedText(Option<Arc<StoredText>>);

struct StoredText {
    /// Bytes of the text before it was deflated.
    unpacked: usize,
    /// The file as it was before the text was read from it; `None` for a tag
    /// that was in hand.
    read_from: Option<EntryFingerprint>,
    place: RwLock<TextPlace>,
}

enum TextPlace {
    /// The tag's group has no text that is searched.
    NotSearched,
    Held(Arc<[u8]>),
    /// In the index database, under this tag's key.
    Saved(SavedTextKey),
}

#[derive(Clone)]
pub(super) struct SavedTextKey {
    pub(super) source_id: i64,
    pub(super) key: Arc<str>,
    pub(super) fingerprint: Option<EntryFingerprint>,
}

/// What a row knows of a tag's text.
pub(super) enum KnownText {
    /// It is not here: the index database may have it.
    Elsewhere,
    NotSearched,
    Text(String),
}

impl DeflatedText {
    pub fn of(text: &str) -> Self {
        Self::stored(text.len(), None, TextPlace::Held(deflate(text).into()))
    }

    pub fn unpack(&self) -> String {
        match self.look() {
            KnownText::Text(text) => text,
            KnownText::NotSearched => String::new(),
            KnownText::Elsewhere => self
                .saved_key()
                .and_then(|key| super::index::SavedTexts::open().ok()?.text(&key))
                .and_then(|saved| match saved {
                    KnownText::Text(text) => Some(text),
                    KnownText::NotSearched | KnownText::Elsewhere => None,
                })
                .unwrap_or_default(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.unpacked() == 0
    }

    /// The memory the deflated text holds: none once the index database has
    /// it.
    pub fn bytes(&self) -> usize {
        match self.0.as_deref().map(|stored| stored.place.read().unwrap_or_else(PoisonError::into_inner)).as_deref() {
            Some(TextPlace::Held(packed)) => packed.len(),
            Some(TextPlace::NotSearched | TextPlace::Saved(_)) | None => 0,
        }
    }

    /// The text of a tag that has none to search.
    pub(super) fn not_searched() -> Self {
        Self::stored(0, None, TextPlace::NotSearched)
    }

    fn stored(unpacked: usize, read_from: Option<EntryFingerprint>, place: TextPlace) -> Self {
        Self(Some(Arc::new(StoredText { unpacked, read_from, place: RwLock::new(place) })))
    }

    /// The same text, noting the file it was read from. Only for a text just
    /// made: nobody else holds it yet.
    fn read_at(mut self, stamp: ReadStamp) -> Self {
        if let Some(stored) = self.0.as_mut().and_then(Arc::get_mut) {
            stored.read_from = stamp.0;
        }
        self
    }

    fn unpacked(&self) -> usize {
        self.0.as_ref().map_or(0, |stored| stored.unpacked)
    }

    /// Whether the tag was read for its text.
    pub(super) fn is_read(&self) -> bool {
        self.0.is_some()
    }

    /// The file the text was read from, as it was before the read.
    pub(super) fn read_from(&self) -> Option<EntryFingerprint> {
        self.0.as_ref().and_then(|stored| stored.read_from)
    }

    pub(super) fn look(&self) -> KnownText {
        let Some(stored) = &self.0 else {
            return KnownText::Elsewhere;
        };
        let packed = match &*stored.place.read().unwrap_or_else(PoisonError::into_inner) {
            TextPlace::NotSearched => return KnownText::NotSearched,
            TextPlace::Saved(_) => return KnownText::Elsewhere,
            TextPlace::Held(packed) => Arc::clone(packed),
        };
        KnownText::Text(inflate(&packed, stored.unpacked).unwrap_or_default())
    }

    /// Whether the index database has the text, and this has not.
    pub(super) fn is_saved(&self) -> bool {
        self.saved_key().is_some()
    }

    /// The key the index database has the text under, once it has it.
    pub(super) fn saved_key(&self) -> Option<SavedTextKey> {
        match &*self.0.as_ref()?.place.read().unwrap_or_else(PoisonError::into_inner) {
            TextPlace::Saved(key) => Some(key.clone()),
            TextPlace::NotSearched | TextPlace::Held(_) => None,
        }
    }

    /// The text as the index database keeps it: its length unpacked, then the
    /// deflated bytes. `None` when there is none to save, or it is saved.
    pub(super) fn to_blob(&self) -> Option<Vec<u8>> {
        let stored = self.0.as_ref()?;
        let place = stored.place.read().unwrap_or_else(PoisonError::into_inner);
        let TextPlace::Held(packed) = &*place else {
            return None;
        };
        let mut blob = Vec::with_capacity(size_of::<u64>() + packed.len());
        blob.extend_from_slice(&(stored.unpacked as u64).to_le_bytes());
        blob.extend_from_slice(packed);
        Some(blob)
    }

    /// The text of a [`Self::to_blob`]; `None` if the bytes are not one.
    pub(super) fn text_of_blob(blob: &[u8]) -> Option<String> {
        let (unpacked, packed) = blob.split_first_chunk()?;
        inflate(packed, usize::try_from(u64::from_le_bytes(*unpacked)).ok()?)
    }

    /// The index database has the text under `key` now: let the bytes go, in
    /// every clone.
    pub(super) fn from_saved(key: SavedTextKey) -> Self {
        // No text was loaded. Treat it as potentially searchable until read.
        Self::stored(1, key.fingerprint, TextPlace::Saved(key))
    }

    pub(super) fn now_saved_under(&self, key: SavedTextKey) {
        if let Some(stored) = &self.0 {
            let mut place = stored.place.write().unwrap_or_else(PoisonError::into_inner);
            if matches!(*place, TextPlace::Held(_)) {
                *place = TextPlace::Saved(key);
            }
        }
    }
}

impl PartialEq for DeflatedText {
    fn eq(&self, other: &Self) -> bool {
        if let (Some(a), Some(b)) = (&self.0, &other.0)
            && Arc::ptr_eq(a, b)
        {
            return true;
        }
        self.unpacked() == other.unpacked() && self.unpack() == other.unpack()
    }
}

impl std::fmt::Debug for DeflatedText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeflatedText").field("unpacked", &self.unpacked()).field("bytes", &self.bytes()).finish()
    }
}

fn deflate(text: &str) -> Vec<u8> {
    let mut packed = DeflateEncoder::new(Vec::with_capacity(text.len() / 4), Compression::fast());
    // Memory never refuses a write; were it to, what is left would not unpack
    // to the length that is kept beside it.
    let _ = packed.write_all(text.as_bytes());
    packed.finish().unwrap_or_default()
}

/// `packed` as text, if it is one of `unpacked` bytes.
fn inflate(packed: &[u8], unpacked: usize) -> Option<String> {
    // Deflate shrinks by a thousand at most: a length that says more is
    // damaged, and is no reason to ask for that much memory.
    let mut text = String::with_capacity(unpacked.min(packed.len().saturating_mul(1032)));
    DeflateDecoder::new(packed).take((unpacked as u64).saturating_add(1)).read_to_string(&mut text).ok()?;
    (text.len() == unpacked).then_some(text)
}

/// Which halves of the rows a pass is to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowParts {
    pub references: bool,
    pub values: bool,
}

/// Whether the text of a `group` tag is searched. Not for bitmaps, sounds and
/// mesh data (render model, BSP, lightmap data, collision, physics,
/// animation): what makes those tags large is not text, and leaving them out
/// lets a pass skip most of what a kit weighs.
///
/// Told by group code, which stands for one kind of tag in every game that has
/// it; names do not (`model` is Halo CE's mesh and everyone else's object
/// model). `phys`, Halo CE's and Halo 2's vehicle physics, is a small tag of
/// named settings and is searched.
pub fn text_is_searched(group: u32, game: Option<GameId>) -> bool {
    const EVERY_GAME: [[u8; 4]; 5] = [*b"bitm", *b"snd!", *b"mode", *b"sbsp", *b"coll"];
    const HALO_CE: [[u8; 4]; 2] = [*b"mod2", *b"antr"];
    const HALO_2: [[u8; 4]; 3] = [*b"ltmp", *b"phmo", *b"jmad"];
    const HALO_3_ON: [[u8; 4]; 4] = [*b"sLdT", *b"Lbsp", *b"phmo", *b"jmad"];
    const HALO_4_ON: [[u8; 4]; 3] = [*b"rmla", *b"stlm", *b"pcaa"];
    let group = group.to_be_bytes();
    let of_the_game = match game {
        Some(GameId::HaloCe) => HALO_CE.contains(&group),
        Some(GameId::Halo2) => HALO_2.contains(&group),
        Some(GameId::Halo3 | GameId::Halo3Odst | GameId::HaloReach | GameId::CampaignEvolved) => {
            HALO_3_ON.contains(&group)
        }
        Some(GameId::Halo2Amp | GameId::Halo4 | GameId::Halo5) => {
            HALO_3_ON.contains(&group) || HALO_4_ON.contains(&group)
        }
        None => {
            HALO_CE.contains(&group)
                || HALO_2.contains(&group)
                || HALO_3_ON.contains(&group)
                || HALO_4_ON.contains(&group)
        }
    };
    !(of_the_game || EVERY_GAME.contains(&group))
}

/// Whether a row of a `group` tag holds any values: text, or facts for a
/// listing.
pub(super) fn has_values(group: u32) -> bool {
    text_is_searched(group, None) || matches!(&group.to_be_bytes(), b"snd!" | b"scnr")
}

/// The row of a tag in hand (a save: on the save worker).
pub fn row_of(tag: &TagFile, group: u32, game: Option<GameId>, parts: RowParts) -> KitTagRow {
    row_of_root(tag.root(), group, game, parts)
}

fn row_of_root(root: TagStruct<'_>, group: u32, game: Option<GameId>, parts: RowParts) -> KitTagRow {
    KitTagRow {
        references: if parts.references { TagDependencies::of_tag(root) } else { Vec::new() },
        values: if parts.values {
            TagValues {
                text: if text_is_searched(group, game) {
                    DeflatedText::of(&searchable_text(root))
                } else {
                    DeflatedText::not_searched()
                },
                facts: facts_of(root, group),
            }
        } else {
            TagValues::default()
        },
    }
}

/// Every searchable value under `root`, lower case, joined. Nothing is cut
/// short: a cap here would make a search miss whatever a large tag (a
/// scenario, a long string list) holds past it.
fn searchable_text(root: TagStruct<'_>) -> String {
    let mut text = String::new();
    let _ = visit_fields(root, None, &mut |field, _| {
        if let Some(value) = searchable_value(field)
            && !value.is_empty()
        {
            if !text.is_empty() {
                text.push_str(" · ");
            }
            let start = text.len();
            text.push_str(&value);
            text[start..].make_ascii_lowercase();
        }
        ControlFlow::Continue(())
    });
    text
}

/// Select by schema first. `value()` copies an entire binary field and
/// resolves flag names even when the search will immediately discard them.
pub(crate) fn searchable_value<'a>(field: &TagField<'a>) -> Option<std::borrow::Cow<'a, str>> {
    use TagFieldType as T;
    match field.field_type() {
        T::CharEnum | T::ShortEnum | T::LongEnum => field.enum_option().map(option_display_name),
        // Keep the owned decoder's lossy UTF-8 behavior for legacy tags.
        T::String | T::LongString | T::StringId | T::OldStringId | T::TagReference => {
            field.value().and_then(field_text).map(std::borrow::Cow::Owned)
        }
        _ => None,
    }
}

/// A field's value as a search compares it, or `None` for a kind of field
/// whose values are not searched as text.
pub(crate) fn field_text(value: TagFieldData) -> Option<String> {
    match value {
        TagFieldData::String(text) | TagFieldData::LongString(text) => Some(text),
        TagFieldData::StringId(id) | TagFieldData::OldStringId(id) => Some(id.string),
        TagFieldData::TagReference(reference) => reference.group_tag_and_name.map(|(_, path)| path),
        // An option is searched by the name the editor shows, not the stored
        // one with its `#help`, `!` or `{alias}` markup.
        TagFieldData::CharEnum { name, .. }
        | TagFieldData::ShortEnum { name, .. }
        | TagFieldData::LongEnum { name, .. } => name.map(|name| option_display_name(&name).into_owned()),
        _ => None,
    }
}

/// What the listings show of a tag.
fn facts_of(root: TagStruct<'_>, group: u32) -> TagFacts {
    // Found by clean name: a stored one carries a `#tooltip` in some games.
    let full = |clean: &str| root.field_ci(clean).map(|field| field.name());
    match &group.to_be_bytes() {
        b"snd!" => {
            let option = |clean: &str| full(clean).and_then(|name| root.read_enum_option(name)).unwrap_or_default();
            TagFacts::Sound { class: option("class"), compression: option("compression") }
        }
        // At the root in the games that have it there; Halo CE has no map id,
        // and Halo 2 keeps it elsewhere.
        b"scnr" => match root.read_int_any("map id").and_then(|id| i64::try_from(id).ok()) {
            Some(map_id) => TagFacts::Scenario {
                map_id,
                map_name: full("map name").and_then(|name| root.read_string_id(name)).unwrap_or_default(),
            },
            None => TagFacts::None,
        },
        _ => TagFacts::None,
    }
}

/// The row of a saved tag: from its `want` list alone if only references are
/// asked for and it has one; skimmed if its text is not searched (references,
/// strings and facts are read as stored, so any group can be); else whole. A
/// skim passes over blocks of plain values, whose rows then read as empty, so
/// a text is only ever made from a whole tag.
///
/// Always the tag as its file has it, never the unsaved state of an open
/// document: the row is kept with the file's stamp.
pub fn read_row(tags: &TagKit, source: &TagSource, entry: &TagEntry, parts: RowParts) -> Result<KitTagRow> {
    let stamp = if parts.values { ReadStamp::take(entry) } else { ReadStamp::unknown() };
    read_row_at(tags, source, entry, parts, stamp)
}

fn read_row_at(tags: &TagKit, source: &TagSource, entry: &TagEntry, parts: RowParts, stamp: ReadStamp) -> Result<KitTagRow> {
    let game = source.game();
    // Listings of non-text groups only inspect inline root metadata. In
    // particular, a sound's class and compression require no audio pages.
    // Dependency walks still need the full resource tree.
    if parts.values && !parts.references && !text_is_searched(entry.group_tag, game)
        && let TagSource::MonolithicCache { cache, .. } = source
        && let TagEntryLocation::Monolithic { name, group_tag } = &entry.location
        && let Some(found) = cache.find_tag(*group_tag, name)
    {
        let metadata = cache.read_tag_metadata(found)?;
        let mut row = row_of(metadata.tag(), entry.group_tag, game, parts);
        row.values.text = row.values.text.read_at(stamp);
        return Ok(row);
    }
    if !parts.values
        && let Some(references) = references_without_the_tag(entry, game)?
    {
        return Ok(KitTagRow { references, values: TagValues::default() });
    }
    let saved = tags.store().saved_only().passing_view();
    let name = super::store::tag_file_name(source, entry);
    let mut row = if parts.values && text_is_searched(entry.group_tag, game) {
        row_of(&saved.load(&name)?.tag, entry.group_tag, game, parts)
    } else {
        row_of_root(saved.skim(&name)?.root(), entry.group_tag, game, parts)
    };
    row.values.text = row.values.text.read_at(stamp);
    Ok(row)
}

/// The references of `entry` where the tag itself need not be read for them;
/// `None` where it must.
fn references_without_the_tag(entry: &TagEntry, game: Option<GameId>) -> Result<Option<Vec<TagDependency>>> {
    // A group whose definition has no tag reference field (a bitmap, say)
    // references nothing.
    if let (Some(game), Some((_, group))) = (game, tag_path::split_extension(&entry.display_path)) {
        let groups = crate::core::group_hierarchy::bundled_group_hierarchy(Some(game));
        if groups.group_named(group).is_some_and(|tag| groups.never_references(tag)) {
            return Ok(Some(Vec::new()));
        }
    }
    match &entry.location {
        // A loose tag usually carries a `want` (dependency-list) stream.
        TagEntryLocation::LooseFile(path) => Ok(TagFile::read_dependency_references(path)
            .map_err(|error| anyhow!("Could not read dependency list: {error}"))?
            .map(|references| {
                references
                    .into_iter()
                    .map(|(group_tag, rel_path)| TagDependency {
                        group_tag,
                        rel_path: rel_path.replace('\0', "").trim().to_owned(),
                    })
                    .collect()
            })),
        // Cache and container tags have no such stream (none of Campaign
        // Evolved's 12,291 container tags has a `want` chunk).
        TagEntryLocation::Monolithic { .. } | TagEntryLocation::Container { .. } => Ok(None),
        // A tag that was never saved exists only as an open document; it has
        // no saved references.
        TagEntryLocation::NewContainer { .. } => Ok(Some(Vec::new())),
    }
}

/// A pass over many tags, on two threads less than the machine has (at least
/// one), at background priority. `each` is called on the calling thread in
/// list order (a search is cut at its cap by order), with the error of a tag
/// that did not read, or whose read crashed; returning `Break` or setting
/// `stop` ends the pass. `entry_at` lets a pass borrow a subset of a shared
/// catalogue in any order without copying its entries.
pub fn scan_rows<'a>(
    tags: &TagKit,
    source: &TagSource,
    (count, entry_at): (usize, impl Fn(usize) -> &'a TagEntry + Sync),
    parts: RowParts,
    stop: &AtomicBool,
    progress: &(dyn Fn(usize, usize) + Sync),
    each: &mut dyn FnMut(usize, Result<KitTagRow>) -> ControlFlow<()>,
) {
    let read = |at| {
        let entry = entry_at(at);
        catch_row_read(entry, || read_row(tags, source, entry, parts))
    };
    ordered_pass(count, stop, progress, &read, each);
}

pub(crate) fn scan_stamped_rows(
    tags: &TagKit,
    source: &TagSource,
    entries: &[TagEntry],
    parts: RowParts,
    stop: &AtomicBool,
    progress: &(dyn Fn(usize, usize) + Sync),
    each: &mut dyn FnMut(usize, ReadStamp, Result<KitTagRow>) -> ControlFlow<()>,
) {
    scan_stamped_rows_by(tags, source, (entries.len(), |at| &entries[at]), parts, stop, progress, each);
}

pub(crate) fn scan_stamped_rows_by<'a>(
    tags: &TagKit,
    source: &TagSource,
    (count, entry_at): (usize, impl Fn(usize) -> &'a TagEntry + Sync),
    parts: RowParts,
    stop: &AtomicBool,
    progress: &(dyn Fn(usize, usize) + Sync),
    each: &mut dyn FnMut(usize, ReadStamp, Result<KitTagRow>) -> ControlFlow<()>,
) {
    let read = |at: usize| {
        let entry = entry_at(at);
        let stamp = ReadStamp::take(entry);
        let row = catch_row_read(entry, || read_row_at(tags, source, entry, parts, stamp));
        (stamp, row)
    };
    ordered_pass(count, stop, progress, &read, &mut |at, (stamp, row)| each(at, stamp, row));
}

fn catch_row_read(entry: &TagEntry, read: impl FnOnce() -> Result<KitTagRow>) -> Result<KitTagRow> {
    catch_unwind(AssertUnwindSafe(read)).unwrap_or_else(|panic| {
        Err(anyhow!("reading {} crashed: {}", entry.display_path, panic_detail(panic.as_ref())))
    })
}

/// The same pass for another kind of work per tag (Find in All Tags, Replace's
/// search, moves): ordered, stoppable, never keeps tags. A panic in `work`
/// ends the pass and goes on in the calling thread.
pub fn scan_entries<T: Send>(
    entries: &[TagEntry],
    stop: &AtomicBool,
    progress: &(dyn Fn(usize, usize) + Sync),
    work: &(dyn Fn(&TagEntry) -> T + Sync),
    each: &mut dyn FnMut(usize, T) -> ControlFlow<()>,
) {
    ordered_pass(entries.len(), stop, progress, &|at| work(&entries[at]), each);
}

/// How far the threads of a pass may run ahead of the first result that is
/// still missing: one slow tag must not let the results of the whole kit pile
/// up behind it.
const AHEAD: usize = 512;

/// What the threads of a pass take their numbers from.
struct Queue {
    next: usize,
    /// Results before this one have been handed on.
    handed: usize,
    ended: bool,
}

/// `work` of every number below `total`, on several threads; `each` gets the
/// results on the calling thread, in order.
pub(super) fn ordered_pass<T: Send>(
    total: usize,
    stop: &AtomicBool,
    progress: &(dyn Fn(usize, usize) + Sync),
    work: &(dyn Fn(usize) -> T + Sync),
    each: &mut dyn FnMut(usize, T) -> ControlFlow<()>,
) {
    let queue = Mutex::new(Queue { next: 0, handed: 0, ended: false });
    let room = Condvar::new();
    let take = || {
        let mut queue = queue.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if queue.ended || queue.next >= total || stop.load(Ordering::Relaxed) {
                return None;
            }
            if queue.next < queue.handed + AHEAD {
                queue.next += 1;
                return Some(queue.next - 1);
            }
            queue = room.wait(queue).unwrap_or_else(PoisonError::into_inner);
        }
    };
    let crashed = std::thread::scope(|scope| {
        // However the pass ends, `each` panicking included: the scope waits for
        // its threads, and they may be waiting for room.
        let _end = EndOfPass { queue: &queue, room: &room };
        let (results, received) = mpsc::channel();
        for _ in 0..pass_threads().min(total) {
            let (results, take) = (results.clone(), &take);
            scope.spawn(move || {
                lower_thread_priority();
                while let Some(at) = take() {
                    let result = catch_unwind(AssertUnwindSafe(|| work(at)));
                    if results.send((at, result)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(results);

        // Results that came before the one whose turn it is.
        let mut early = BTreeMap::new();
        let mut turn = 0;
        // Ends with the last thread's sender: all done, or stopped.
        for (done, (at, result)) in received.iter().enumerate() {
            progress(done + 1, total);
            early.insert(at, result);
            while let Some(result) = early.remove(&turn) {
                if stop.load(Ordering::Relaxed) {
                    return None;
                }
                match result {
                    Ok(value) => {
                        if each(turn, value).is_break() {
                            return None;
                        }
                    }
                    Err(panic) => return Some(panic),
                }
                turn += 1;
            }
            queue.lock().unwrap_or_else(PoisonError::into_inner).handed = turn;
            room.notify_all();
        }
        None
    });
    if let Some(panic) = crashed {
        resume_unwind(panic);
    }
}

/// Lets the threads of a pass go when it is over.
struct EndOfPass<'a> {
    queue: &'a Mutex<Queue>,
    room: &'a Condvar,
}

impl Drop for EndOfPass<'_> {
    fn drop(&mut self) {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner).ended = true;
        self.room.notify_all();
    }
}

/// Two less than the machine has, for the page a load is building and the
/// frame; at least one.
fn pass_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |threads| threads.get().saturating_sub(2).max(1))
}

/// Puts the calling thread behind everything the user waits for. Where the
/// system refuses, it runs as before.
pub(crate) fn lower_thread_priority() {
    // SAFETY: changes the class of the calling thread only.
    #[cfg(target_os = "macos")]
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
    // SAFETY: who 0 is the calling thread, on Linux not its whole process.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
    }
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        // SAFETY: the pseudo handle of the calling thread is always valid.
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(code: [u8; 4]) -> u32 {
        u32::from_be_bytes(code)
    }

    /// A text comes back as it was, also through the bytes the database
    /// keeps, and damaged bytes are no text rather than another one.
    #[test]
    fn a_deflated_text_comes_back_as_it_was() {
        for text in ["", "rifle", &"objects\\wéapons · ".repeat(500)] {
            let packed = DeflatedText::of(text);
            assert_eq!(packed.unpack(), text);
            assert_eq!(packed.is_empty(), text.is_empty());
            let blob = packed.to_blob().expect("a held text can be saved");
            assert_eq!(DeflatedText::text_of_blob(&blob).as_deref(), Some(text));
            assert!(text.is_empty() || DeflatedText::text_of_blob(&blob[..9]).is_none(), "cut short");
        }
        assert_eq!(DeflatedText::text_of_blob(&[1, 2, 3]), None);
        assert!(!DeflatedText::default().is_read() && DeflatedText::of("").is_read());
    }

    #[test]
    fn a_row_pass_reads_a_borrowed_subset_in_the_order_requested() {
        let missing = |name: &str| {
            let key = format!("<no kit root>/{name}");
            crate::core::test_kits::loose_entry(&key, name, group(*b"hlmt"), Some("model"))
        };
        let mut unsaved = missing("unsaved.model");
        unsaved.location = TagEntryLocation::NewContainer {
            template: crate::core::source::NewContainerTemplate::Derived { group: "model".to_owned() },
            package: "/Game/Tags/unsaved-model".to_owned(),
            group_tag: unsaved.group_tag,
        };
        let entries = [missing("missing.model"), missing("skipped.model"), unsaved];
        let source = TagSource::LooseFolder {
            root: "<no kit root>".into(),
            game: None,
            definitions_root: Default::default(),
        };
        let tags = TagKit::of_source(&source, std::path::Path::new(""));
        let places = [2, 0];
        let mut seen = Vec::new();
        scan_rows(
            &tags, &source, (places.len(), |at| &entries[places[at]]),
            RowParts { references: true, values: false }, &AtomicBool::new(false), &|_, _| {},
            &mut |at, row| {
                seen.push((at, row.is_ok()));
                ControlFlow::Continue(())
            },
        );
        assert_eq!(seen, [(0, true), (1, false)]);
    }

    /// The groups whose tags are mostly payload are left out in every game
    /// that has them, whether or not the source knows its game.
    #[test]
    fn mesh_sounds_and_bitmaps_are_not_searched() {
        for (code, game) in [
            (b"bitm", GameId::HaloCe),
            (b"mod2", GameId::HaloCe),
            (b"antr", GameId::HaloCe),
            (b"ltmp", GameId::Halo2),
            (b"jmad", GameId::Halo3),
            (b"Lbsp", GameId::HaloReach),
            (b"sbsp", GameId::Halo4),
            (b"snd!", GameId::CampaignEvolved),
        ] {
            assert!(!text_is_searched(group(*code), Some(game)), "{game:?} {}", String::from_utf8_lossy(code));
            assert!(!text_is_searched(group(*code), None));
        }
        for code in [b"hlmt", b"weap", b"scnr", b"unic", b"phys"] {
            assert!(text_is_searched(group(*code), None), "{}", String::from_utf8_lossy(code));
        }
    }

    /// Results arrive in order whichever thread is first, past the window the
    /// threads may run ahead, and `Break` ends the pass.
    #[test]
    fn a_pass_hands_its_results_on_in_order() {
        let total = 3 * AHEAD;
        let slow_first = |at: usize| {
            if at == 0 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            at * 2
        };
        let mut seen = Vec::new();
        ordered_pass(total, &AtomicBool::new(false), &|_, _| {}, &slow_first, &mut |at, value| {
            assert_eq!(value, at * 2);
            seen.push(at);
            ControlFlow::Continue(())
        });
        assert_eq!(seen, (0..total).collect::<Vec<_>>());

        let mut seen = 0;
        ordered_pass(total, &AtomicBool::new(false), &|_, _| {}, &slow_first, &mut |_, _| {
            seen += 1;
            if seen == 5 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
        });
        assert_eq!(seen, 5);
    }

    /// A stopped pass ends without waiting for the rest, and a crash in the
    /// work reaches the caller instead of leaving it waiting.
    #[test]
    fn a_pass_ends_when_stopped_or_crashed() {
        let stop = AtomicBool::new(true);
        ordered_pass(1000, &stop, &|_, _| {}, &|at| at, &mut |_, _| panic!("nothing is handed on"));

        let crash = catch_unwind(AssertUnwindSafe(|| {
            ordered_pass(
                1000,
                &AtomicBool::new(false),
                &|_, _| {},
                &|at| if at == 7 { panic!("seven") } else { at },
                &mut |_, _| ControlFlow::Continue(()),
            );
        }));
        assert_eq!(panic_detail(crash.unwrap_err().as_ref()), "seven");
    }
}
