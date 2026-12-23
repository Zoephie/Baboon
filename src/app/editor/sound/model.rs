//! What a sound page shows and plays: a row per permutation, read from the
//! document on the page, and the recordings of the rows whose samples are in
//! the tag, which a worker finds ([`Recordings`]).

use super::*;
use std::sync::PoisonError;

use crate::app::model_preview::load::job::{JobKind, LoadJob};
use crate::core::source::store;
use blam_render::main::preview_load::LoadError;
use blam_sim::sound::sound_commands::ExternalSourceBinding;
use blam_sim::sound::sound_definitions::{ExternalVoiceEmitter, SoundParams, read_wwise_sound_events};
use blam_sim::sound::sound_definitions_halo1::{
    chain_layout, chained_pieces, channels_for, codec_for, inline_permutation_samples, rate_for,
};
use blam_sim::sound::sound_media::PlannedMedia;
use blam_tags::StoreId;

/// The `sound` (`snd!`) tag group.
pub(in crate::app) fn is_sound_group(group_tag: u32) -> bool {
    &group_tag.to_be_bytes() == b"snd!"
}

/// How a permutation row sources its audio: an FMOD bank subsound (Halo 3+),
/// samples stored on the permutation itself (Halo CE, and Halo 2's older
/// layout), or Halo 2's per-language entries (see [`H2Sound`]).
pub(in crate::app::editor) enum RowKind {
    Bank(Option<blam_tags::audio::banks::BankRole>),
    /// The permutation's own `samples`. CE stores them in one of four formats
    /// (PCM / Xbox-ADPCM / IMA-ADPCM / Ogg Vorbis), so the codec is read from
    /// the tag rather than assumed.
    InlinePermutation {
        /// `None` when the `compression` has no decoder (see [`codec_for`]).
        codec: Option<InlineCodec>,
        channels: u16,
        sample_rate: u32,
        /// The `compression` option name, for the error an unsupported one
        /// reports.
        compression: String,
    },
    /// Index into the tag's `language permutation info` block.
    InlineH2 {
        lpi: usize,
    },
}

/// One audition row: a permutation's name (which for the bank path is the
/// subsound key) + where its audio comes from.
pub(in crate::app::editor) struct SoundPermRow {
    /// The pitch range's label: its name, or `pitch range {n}` when unnamed.
    pub(in crate::app::editor) pitch_range: String,
    /// The permutation's label: its name, or `#{n}` when unnamed.
    pub(in crate::app::editor) name: String,
    /// The pitch range's name as the tag holds it, empty when unnamed: what
    /// the FMOD subsound id hashes (see [`row_bank_id`]), never the label.
    pub(in crate::app::editor) pitch_range_raw: String,
    /// The permutation's name as the tag holds it, empty when unnamed.
    pub(in crate::app::editor) name_raw: String,
    /// How many pitch ranges the tag has, whether or not each gave rows:
    /// the subsound id folds the range name in when there is more than one.
    pub(in crate::app::editor) pitch_range_count: usize,
    pub(in crate::app::editor) pr_index: usize,
    pub(in crate::app::editor) perm_index: usize,
    pub(in crate::app::editor) kind: RowKind,
    pub(in crate::app::editor) gain_db: Option<f32>,
    pub(in crate::app::editor) skip_fraction: Option<f32>,
    /// Length of the permutation's samples (`InlinePermutation` only), with
    /// the pieces chained after it, which play as part of it.
    pub(in crate::app::editor) inline_bytes: usize,
}

/// The length of a permutation's own samples; 0 without any.
fn permutation_samples_len(permutations: &TagBlock, index: usize) -> usize {
    permutations
        .element(index)
        .and_then(|perm| inline_permutation_samples(&perm))
        .map_or(0, <[u8]>::len)
}

/// Codec parameters for samples stored on the permutation itself.
///
/// Halo CE and Halo 2's older layout both name them `compression` (on the
/// permutation, else the tag) / `encoding` / `sample rate`. CE uses Ogg for
/// music but Xbox-ADPCM for most effects, so the compression must be read
/// (the Ogg decoder chokes on ADPCM bytes).
fn permutation_inline_params(root: &TagStruct, perm: &TagStruct) -> (Option<InlineCodec>, u16, u32, String) {
    let read = |element: &TagStruct, clean: &str| {
        element.field_ci(clean).map(|f| f.name()).and_then(|full| element.read_enum_name(full))
    };
    let compression = read(perm, "compression")
        .or_else(|| read(root, "compression"))
        .unwrap_or_default();
    let channels = read(root, "encoding").and_then(|name| channels_for(&name)).unwrap_or(1);
    let rate = read(root, "sample rate").and_then(|name| rate_for(&name)).unwrap_or(22_050);
    (codec_for(&compression), channels, rate, compression)
}

/// Seconds of audio in `bytes` of a fixed-rate codec; `None` for Opus and Ogg,
/// whose length only a decode reveals.
pub(super) fn fixed_rate_duration(
    codec: InlineCodec,
    bytes: usize,
    channels: u16,
    sample_rate: u32,
) -> Option<f64> {
    let channels = usize::from(channels.max(1));
    let frames = match codec {
        // 36 bytes per channel per block, 64 samples each.
        InlineCodec::XboxAdpcm => bytes / (36 * channels) * 64,
        InlineCodec::Pcm { .. } => bytes / (2 * channels),
        InlineCodec::Opus | InlineCodec::OggVorbis => return None,
    };
    (sample_rate > 0).then(|| frames as f64 / f64::from(sample_rate))
}

/// Halo 4 `.sound` tags reference Wwise events by name (no inline pitch-range
/// audio). Collect the non-empty event-name string-ids on the tag root.
pub(in crate::app::editor) fn h4_event_names(tag: &TagFile) -> Vec<(&'static str, String)> {
    let root = tag.root();
    let mut out = Vec::new();
    for (label, field) in [
        ("Event", "event name"),
        ("Player event", "player event name"),
        ("Fallback event", "fallback event name"),
    ] {
        if let Some(name) = root.field_ci(field).map(|f| f.name())
            .and_then(|full| read_name_text(&root, full))
            .filter(|name| !name.is_empty())
        {
            out.push((label, name));
        }
    }
    out
}

/// A Wwise audition choice, including the nonplayable state of an external
/// tag with no usable authored variants.
pub(super) enum WwiseAudition {
    Event { field: &'static str, name: String },
    External { event_name: String, binding: Option<ExternalSourceBinding> },
}

impl WwiseAudition {
    /// What it plays; `None` for an external event no voice is bound to.
    pub(super) fn clip(&self, place: ClipPlace<'_>) -> Option<ClipSource> {
        match self {
            Self::Event { name, .. } => Some(place.event(name, None)),
            Self::External { event_name, binding } => Some(place.event(event_name, Some(binding.as_ref()?))),
        }
    }

    /// Use the same named event or authored binding as audition. An external
    /// event without a usable descriptor can't be exported as a named event.
    pub(super) fn extract_item(&self, base: &Path, place: ClipPlace<'_>) -> Option<ExtractItem> {
        let source = ExtractSource::Clip(self.clip(place)?);
        let filename = match self {
            Self::Event { name, .. } => format!("{}.wav", sanitize_component(name)),
            Self::External { binding, .. } => {
                let binding = binding.as_ref()?;
                let leaf = binding.voice_path.rsplit(['\\', '/']).next().unwrap_or_default();
                // The descriptor path is metadata; write one flat filename.
                let stem = leaf.rsplit_once('.')
                    .filter(|(_, ext)| ext.eq_ignore_ascii_case("wav"))
                    .map_or(leaf, |(stem, _)| stem);
                format!(
                    "{}_variant_{}_{}.wav",
                    sanitize_component(stem),
                    binding.variant + 1,
                    binding.file_id,
                )
            }
        };
        Some(ExtractItem { out_path: base.join(filename), source })
    }
}

/// Both standalone and referenced audition play without a scene object.
/// Keep usable external variants in authored order; the first is the default.
pub(super) fn wwise_auditions(tag: &TagFile, game: Option<GameId>) -> Vec<WwiseAudition> {
    if matches!(game, None | Some(GameId::Halo4 | GameId::Halo2Amp)) {
        let events = read_wwise_sound_events(tag);
        if let Some(event_name) = events.external_voice_event(ExternalVoiceEmitter::Detached) {
            let mut choices: Vec<_> = (0..events.voice_variants.len())
                .filter_map(|variant| events.external_voice_binding(variant))
                .map(|binding| WwiseAudition::External {
                    event_name: event_name.to_owned(),
                    binding: Some(binding),
                })
                .collect();
            if choices.is_empty() {
                choices.push(WwiseAudition::External { event_name: event_name.to_owned(), binding: None });
            }
            return choices;
        }
    }

    h4_event_names(tag).into_iter()
        .map(|(field, name)| WwiseAudition::Event { field, name })
        .collect()
}

/// The block index a Halo 2 permutation keeps into `language permutation info`
/// (its unnamed `custom short block index`), or `None` when unset.
pub(super) fn permutation_lpi_index(perm: &TagStruct) -> Option<usize> {
    perm.fields()
        .filter(|field| field.field_type() == TagFieldType::CustomShortBlockIndex)
        .find_map(|field| match field.value() {
            Some(blam_tags::TagFieldData::CustomShortBlockIndex(index)) => {
                usize::try_from(index).ok()
            }
            _ => None,
        })
}

/// Build the audition/extraction rows for a `.sound` tag: every pitch-range
/// permutation with its name and audio source, classified identically for the
/// player and the extractor.
/// `h2` is the tag's [`H2Sound`], when it is one.
#[cfg(test)]
pub(in crate::app::editor) fn sound_permutation_rows(tag: &TagFile, h2: Option<&H2Sound>) -> Vec<SoundPermRow> {
    sound_permutation_rows_for_game(tag, h2, None)
}

/// Game-aware row classification. H3-family tags carry allocated, zero-filled
/// `samples` placeholders even though their real audio lives in FMOD banks;
/// buffer length alone therefore cannot distinguish them from CE/H2 inline
/// audio.
pub(in crate::app::editor) fn sound_permutation_rows_for_game(
    tag: &TagFile,
    h2: Option<&H2Sound>,
    game: Option<GameId>,
) -> Vec<SoundPermRow> {
    let bank_backed = is_fmod_language_game(game);
    let bank_role = sound_bank_role(tag, game);
    // Games whose permutations never come from an FMOD bank: one with no
    // inline samples and no Halo 2 entry has no audio at all there, and a
    // bank row would only send the player to banks the kit lacks.
    let never_bank = matches!(
        game,
        Some(GameId::HaloCe | GameId::Halo2 | GameId::Halo2Amp | GameId::Halo4)
    );
    let root = tag.root();
    let Some(pitch_ranges) = root.block_containing("pitch range") else {
        return Vec::new();
    };
    let split = root
        .field_ci("flags")
        .is_some_and(|flags| root.has_flag(flags.name(), "split long sound into permutations"));
    // Every permutation is a row, however many: extraction (Extract All,
    // folder extraction) builds its files from these rows, so a cap here
    // dropped permutations from it without a word. Building them reads no
    // audio, and the player keeps them per document revision.
    // Permutations in tag order: the fallback index into `language permutation
    // info` for a permutation whose own index is unset or out of range.
    let mut ordinal = 0usize;
    let mut rows: Vec<SoundPermRow> = Vec::new();
    for pr_index in 0..pitch_ranges.len() {
        let Some(pitch_range) = pitch_ranges.element(pr_index) else {
            continue;
        };
        let pr_raw = pitch_range.field_ci("name").map(|f| f.name())
            .and_then(|full| read_name_text(&pitch_range, full))
            .unwrap_or_default();
        let pr_name = if pr_raw.is_empty() { format!("pitch range {pr_index}") } else { pr_raw.clone() };
        let Some(permutations) = pitch_range.block_containing("permutation") else {
            continue;
        };
        // A long sound with its samples on its permutations is a chain: the
        // range's first permutations are its sounds, the others the pieces
        // these go on with (268 ranges of Halo CE's kit, `long.sound`'s in
        // 122 pieces). By the same rule the form knows its recordings.
        let chain = (!bank_backed && h2.is_none()).then(|| chain_layout(&pitch_range, &permutations, split));
        for perm_index in 0..permutations.len() {
            let Some(perm) = permutations.element(perm_index) else {
                continue;
            };
            let name_raw = perm.field_ci("name").map(|f| f.name())
                .and_then(|full| read_name_text(&perm, full))
                .unwrap_or_default();
            let name = if name_raw.is_empty() { format!("#{perm_index}") } else { name_raw.clone() };
            let mut inline_bytes = if bank_backed { 0 } else { permutation_samples_len(&permutations, perm_index) };
            if inline_bytes > 0 && let Some((sounds, next)) = &chain {
                if perm_index >= *sounds {
                    continue;
                }
                // The length the row shows is the whole chain's, as play,
                // preview and extraction join it, not the head piece's alone.
                // A piece with no samples ends the chain.
                inline_bytes += chained_pieces(perm_index, next)
                    .into_iter()
                    .map(|piece| permutation_samples_len(&permutations, piece))
                    .take_while(|&len| len > 0)
                    .sum::<usize>();
            }
            if never_bank && inline_bytes == 0 && h2.is_none() {
                continue;
            }
            let kind = if bank_backed {
                RowKind::Bank(bank_role)
            } else if inline_bytes > 0 {
                let (codec, channels, sample_rate, compression) = permutation_inline_params(&root, &perm);
                RowKind::InlinePermutation {
                    codec,
                    channels,
                    sample_rate,
                    compression,
                }
            } else if let Some(h2) = h2 {
                let lpi = permutation_lpi_index(&perm)
                    .filter(|&index| !h2.entries(index).is_empty())
                    .unwrap_or(ordinal);
                RowKind::InlineH2 { lpi }
            } else {
                RowKind::Bank(None)
            };
            ordinal += 1;
            rows.push(SoundPermRow {
                pitch_range: pr_name.clone(),
                name,
                pitch_range_raw: pr_raw.clone(),
                name_raw,
                pitch_range_count: pitch_ranges.len(),
                pr_index,
                perm_index,
                kind,
                gain_db: perm.field_ci("gain").map(|f| f.name()).and_then(|full| perm.read_real(full)),
                skip_fraction: perm.field_ci("skip fraction").map(|f| f.name())
                    .and_then(|full| perm.read_real(full)),
                inline_bytes,
            });
        }
    }
    rows
}

/// Halo 3-family tags can expose fields that resemble Halo 2's inline
/// localization table. Only interpret that layout for an actual Halo 2 source;
/// otherwise theoretical tag languages leak into FMOD bank extraction.
pub(super) fn h2_sound_for_game(tag: &TagFile, game: Option<GameId>) -> Option<H2Sound> {
    matches!(game, Some(GameId::Halo2))
        .then(|| H2Sound::read(tag))
        .flatten()
}

/// A `.sound` tag's `<tags root>`-relative path without extension (e.g.
/// `.../tags/sound/dialog/.../ambush.sound` → `sound\dialog\...\ambush`), for
/// building the FMOD subsound id. Backslash-normalized; the hash lowercases.
pub(in crate::app::editor) fn sound_tag_rel(abs: &Path, tags_root: &Path) -> Option<String> {
    let rel = abs.strip_prefix(tags_root).ok()?;
    Some(tag_path::relative_tag_path(&rel.with_extension("")))
}

/// The engine's `fmod bank subsound id hash` for a Halo 3+ permutation row —
/// the collision-free key that resolves to the exact intended variant. Needs the
/// owning `.sound` tag's rel path (e.g. `sound\dialog\...\ambush`); returns
/// `None` when it's unknown. Only then can audition use an unambiguous name.
/// Hashes the raw names, never the row labels, as H3's sound postprocess
/// does (halo3_sapien `sub_140600800`): with more than one pitch range the
/// range's name is always folded in, an unnamed one as an empty component
/// (`tag\\perm`); with one range it is folded in unless it is `|default|`;
/// an unnamed permutation hashes as the empty string.
pub(super) fn row_bank_id(sound_rel: Option<&str>, multi_pr: bool, row: &SoundPermRow) -> Option<u32> {
    let sound_rel = sound_rel?;
    let pitch = blam_tags::audio::fmod_pitch_range_folder(&row.pitch_range_raw, multi_pr);
    Some(blam_tags::audio::fmod_bank_subsound_id_hash(
        sound_rel, pitch, &row.name_raw,
    ))
}

/// The recordings of a page's rows whose samples are in the tag (Halo CE's and
/// Halo 2's): what [`SoundDefinition`] has of the tag in the page's language. A
/// worker makes it, as that reads all of the tag's samples once; a recording
/// says where its samples are and holds none.
#[derive(Clone)]
pub(super) enum Recordings {
    /// The samples are in the game's banks: a row names its own.
    InBanks,
    /// Being found.
    Loading,
    Ready(Arc<SoundDefinition>),
    /// Why there are none.
    Failed(Arc<str>),
}

impl Recordings {
    /// What `row` plays; `None` while that is being found.
    pub(super) fn clip(&self, row: &SoundPermRow) -> Option<ClipSource> {
        let definition = match self {
            Self::Loading => return None,
            Self::InBanks => return Some(ClipSource::Nothing(Arc::from("the tag holds no samples"))),
            Self::Failed(why) => return Some(ClipSource::Nothing(Arc::clone(why))),
            Self::Ready(definition) => definition,
        };
        let recording = definition.media.iter().find(|media| {
            let (pitch_range, permutation, _) = media.place;
            (usize::from(pitch_range), usize::from(permutation)) == (row.pr_index, row.perm_index)
        });
        Some(match recording {
            Some(media) => ClipSource::Media(PlannedMedia { media: Arc::clone(media), localized: None }),
            None => ClipSource::Nothing(why_no_recording(definition, row)),
        })
    }
}

/// Whether a row's samples are in the tag rather than in a sound bank.
pub(super) fn rows_are_in_the_tag(rows: &[SoundPermRow]) -> bool {
    rows.iter().any(|row| match row.kind {
        RowKind::Bank(_) => false,
        RowKind::InlinePermutation { .. } | RowKind::InlineH2 { .. } => true,
    })
}

/// What the form says of the missing recording of `row`: the note on its
/// permutation, or the one on the whole tag.
fn why_no_recording(definition: &SoundDefinition, row: &SoundPermRow) -> Arc<str> {
    let place = format!("pitch range {} permutation {}", row.pr_index, row.perm_index);
    let on_row = |note: &&String| {
        note.split_once(place.as_str()).is_some_and(|(_, rest)| !rest.starts_with(|c: char| c.is_ascii_digit()))
    };
    let on_tag = |note: &&String| !note.contains(" permutation ");
    let notes = &definition.notes;
    match notes.iter().find(on_row).or_else(|| notes.iter().find(on_tag)) {
        Some(note) => Arc::from(note.as_str()),
        None => Arc::from("the tag has no recording for this permutation"),
    }
}

/// How a page asks for a sound: in the language it plays, in Halo 2's own
/// edition. The one sound that edition refuses to play in a level is heard on
/// its page all the same.
pub(super) fn audition_params(game: Option<GameId>, language: Option<&str>) -> SoundParams {
    SoundParams {
        // Halo CE's sounds are in no language, whatever another kit's player
        // was set to.
        language: language.filter(|_| game != Some(GameId::HaloCe)).map(Arc::from),
        h2_remastered: false,
        class: None,
        exempt: game == Some(GameId::Halo2),
    }
}

/// The tag a page draws, as its reader finds it: by its path in the tags
/// folder, or, for a tag opened by itself, by what its source calls it.
pub(super) fn page_sound(edit: &FieldEditContext<'_>, sound_rel: Option<&str>) -> Option<TagReference> {
    let path = match sound_rel {
        Some(rel) => rel.to_owned(),
        None => store::tag_key(edit.tags?, edit.string_editor_tag?.entry).name.as_str().to_owned(),
    };
    Some(TagReference { group: Some(u32::from_be_bytes(*b"snd!")), path })
}

/// What a page's recordings were found for. The revision counts edits to the
/// document, whose unsaved samples are what the page plays.
#[derive(PartialEq, Eq)]
struct RecordingsAsked {
    store: StoreId,
    sound: TagReference,
    revision: (u64, u64),
    language: Option<String>,
}

/// What a sound's page keeps between frames.
#[derive(Default)]
pub(super) struct PageSound {
    asked: Option<RecordingsAsked>,
    finding: Option<LoadJob<Arc<SoundDefinition>>>,
    found: Option<Recordings>,
    /// The extraction of every language, while a worker lists its files.
    pub(super) all_languages: Option<LoadJob<Vec<ExtractItem>>>,
}

/// The [`PageSound`] of every open page, by workspace and tag key: two
/// workspaces can have the same key open in different states.
type PageSounds = Vec<(Option<KitId>, String, Arc<Mutex<PageSound>>)>;

fn page_sounds_id() -> egui::Id {
    egui::Id::unique("sound_pages")
}

/// What the page of `edit` keeps of its sound.
pub(super) fn page_state(ui: &Ui, edit: &FieldEditContext<'_>) -> Arc<Mutex<PageSound>> {
    ui.data_mut(|data| {
        let pages = data.get_temp_mut_or_default::<PageSounds>(page_sounds_id());
        if let Some((_, _, page)) = pages.iter().find(|(kit, key, _)| *kit == edit.kit && key == edit.tag_key) {
            return Arc::clone(page);
        }
        let page = Arc::<Mutex<PageSound>>::default();
        pages.push((edit.kit, edit.tag_key.to_owned(), Arc::clone(&page)));
        page
    })
}

/// Let go of the recordings of every closed tab, which hold its source open,
/// once `is_open` says the tab is gone.
pub(super) fn forget_closed_pages(ctx: &egui::Context, is_open: impl Fn(Option<KitId>, &str) -> bool) {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<PageSounds>(page_sounds_id()).retain(|(kit, key, _)| is_open(*kit, key));
    });
}

/// Whether a worker is still finding the recordings of the page of `tag_key`.
#[cfg(test)]
pub(super) fn is_finding_recordings(ctx: &egui::Context, tag_key: &str) -> bool {
    let pages = ctx.data(|data| data.get_temp::<PageSounds>(page_sounds_id())).unwrap_or_default();
    pages.iter().any(|(_, key, page)| key == tag_key && page.lock().unwrap().finding.is_some())
}

/// The recordings of the tag a page draws, in `language`. Asked every frame;
/// a worker finds them once per document revision and language.
pub(super) fn page_recordings(
    ui: &Ui,
    edit: &FieldEditContext<'_>,
    sound: Option<&TagReference>,
    language: Option<&str>,
) -> Recordings {
    let (Some(kit), Some(sound)) = (edit.tags, sound) else {
        return Recordings::Failed(Arc::from(NO_SOURCE));
    };
    let page = page_state(ui, edit);
    let mut page = page.lock().unwrap_or_else(PoisonError::into_inner);

    let asked = RecordingsAsked {
        store: kit.store().id(),
        sound: sound.clone(),
        revision: edit.document_revision,
        language: language.map(str::to_owned),
    };
    if page.asked.as_ref() != Some(&asked) {
        // Dropping the job for what was asked before ends it.
        page.finding = None;
        page.found = None;
        page.asked = Some(asked);
    }
    if let Some(answer) = page.finding.as_mut().and_then(LoadJob::poll) {
        page.finding = None;
        page.found = match answer {
            Ok(definition) => Some(Recordings::Ready(definition)),
            Err(LoadError::Failed(why)) => Some(Recordings::Failed(Arc::from(why))),
            // Asked again below.
            Err(LoadError::Cancelled) => None,
        };
        // The tab's deck was made while its clips had nothing to play.
        ui.data_mut(|data| data.remove::<Arc<PlayerDeck>>(deck_id((edit.kit, edit.tag_key))));
    }
    if let Some(found) = &page.found {
        return found.clone();
    }
    if page.finding.is_none() {
        let (kit, sound) = (kit.clone(), sound.clone());
        let params = audition_params(edit.game, language);
        page.finding = Some(LoadJob::start(ui.ctx(), JobKind::Small, true, move |_| {
            Ok(kit.tags().runtime::<SoundDefinition>(&sound, &params)?)
        }));
    }
    Recordings::Loading
}
