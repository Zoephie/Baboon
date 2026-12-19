//! The permutation model: rows, chained pieces, banks and the H2 sound for a game.

use super::*;
use blam_sim::sound::sound_commands::ExternalSourceBinding;
use blam_sim::sound::sound_definitions::{ExternalVoiceEmitter, read_wwise_sound_events};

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
        /// `None` when the `compression` has no decoder (see [`h2_codec_for`]).
        codec: Option<super::audio::InlineCodec>,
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
    /// the Halo CE pieces chained after it, which play as part of it.
    pub(in crate::app::editor) inline_bytes: usize,
}

/// A Halo CE permutation's audio with the pieces chained after it: the bytes of
/// each, end to end, and where each starts (empty when there is one piece).
///
/// CE stores a long sound, mostly music, as a chain: the pitch range's first
/// `actual permutation count` permutations are the ones a sound plays, and each
/// names the piece that continues it in `next permutation index`, until -1.
/// 268 pitch ranges in Halo CE's kit chain this way, `long.sound`'s into 122
/// pieces. Each piece is a whole stream of its own, so they are decoded one at
/// a time and joined. A pitch range whose actual count is 0 chains nothing:
/// its `next` fields are unset (0), and every permutation stands alone.
pub(in crate::app::editor) fn inline_permutation_chain(
    tag: &TagFile,
    pr_index: usize,
    perm_index: usize,
) -> Option<(Vec<u8>, Vec<usize>)> {
    let root = tag.root();
    let pitch_ranges = root.block_containing("pitch range")?;
    let pitch_range = pitch_ranges.element(pr_index)?;
    let permutations = pitch_range.block_containing("permutation")?;
    let samples = |index: usize| -> Option<Vec<u8>> {
        let perm = permutations.element(index)?;
        let data = perm.field(perm.field_ci("samples").map(|f| f.name())?)?.as_data()?;
        (!data.is_empty()).then(|| data.to_vec())
    };
    let mut bytes = samples(perm_index)?;
    let mut offsets = vec![0];
    for next in chained_pieces(&pitch_range, &permutations, perm_index) {
        let Some(piece) = samples(next) else { break };
        offsets.push(bytes.len());
        bytes.extend_from_slice(&piece);
    }
    if offsets.len() == 1 {
        offsets.clear();
    }
    Some((bytes, offsets))
}

/// A CE pitch range's `actual permutation count`: how many of its permutations
/// are sounds rather than pieces chained after one. 0 where it has none.
pub(super) fn actual_permutation_count(pitch_range: &TagStruct) -> usize {
    pitch_range.field_ci("actual permutation count").map(|f| f.name())
        .and_then(|full| pitch_range.read_int_any(full))
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or(0)
}

/// The pieces chained after permutation `perm_index`, in order, each once;
/// none where the pitch range chains nothing. A piece with no samples ends
/// the chain where it is read.
pub(super) fn chained_pieces(pitch_range: &TagStruct, permutations: &TagBlock, perm_index: usize) -> Vec<usize> {
    let mut pieces = Vec::new();
    if actual_permutation_count(pitch_range) > 0 {
        let mut seen = std::collections::HashSet::from([perm_index]);
        let mut current = perm_index;
        while let Some(next) = next_permutation(permutations, current)
            && seen.insert(next)
        {
            pieces.push(next);
            current = next;
        }
    }
    pieces
}

/// The length of a permutation's own samples; 0 without any.
pub(super) fn permutation_samples_len(permutations: &TagBlock, index: usize) -> usize {
    permutations
        .element(index)
        .and_then(|perm| perm.field(perm.field_ci("samples").map(|f| f.name())?)?.as_data().map(<[u8]>::len))
        .unwrap_or(0)
}

/// The permutation chained after `index`, if it names one in range.
pub(super) fn next_permutation(permutations: &TagBlock, index: usize) -> Option<usize> {
    let perm = permutations.element(index)?;
    let next = perm.read_int_any(perm.field_ci("next permutation index").map(|f| f.name())?)?;
    usize::try_from(next).ok().filter(|&next| next < permutations.len())
}

/// Read the `file offset` of each `sound_permutation_chunk_block` element in a
/// raw-info-block struct (the block whose elements carry a `file offset` field).
/// H2 splits an entry's audio into ~1.36 s chunks; see
/// `decode_inline_chunked` for how each codec's are joined. Empty if unchunked.
pub(super) fn chunk_offsets_of(raw_el: &TagStruct) -> Vec<usize> {
    for field in raw_el.fields() {
        let Some(block) = field.as_block() else {
            continue;
        };
        if block.is_empty() {
            continue;
        }
        let Some(first) = block.element(0) else {
            continue;
        };
        let Some(offset_field) = first.field_names().find(|n| {
            clean_field_name(n)
                .to_ascii_lowercase()
                .contains("file offset")
        }) else {
            continue;
        };
        let mut offsets = Vec::with_capacity(block.len());
        for m in 0..block.len() {
            let Some(el) = block.element(m) else {
                continue;
            };
            let Some(v) = el.read_int_any(offset_field) else {
                continue;
            };
            offsets.push(v.max(0) as usize);
        }
        return offsets;
    }

    Vec::new()
}

/// Codec parameters for samples stored on the permutation itself.
///
/// Halo CE and Halo 2's older layout both name them `compression` (on the
/// permutation, else the tag) / `encoding` / `sample rate`. CE uses Ogg for
/// music but Xbox-ADPCM for most effects, so the compression must be read
/// (the Ogg decoder chokes on ADPCM bytes).
pub(in crate::app::editor) fn permutation_inline_params(
    root: &TagStruct,
    perm: &TagStruct,
) -> (Option<super::audio::InlineCodec>, u16, u32, String) {
    let read = |element: &TagStruct, clean: &str| {
        element.field_ci(clean).map(|f| f.name()).and_then(|full| element.read_enum_name(full))
    };
    let compression = read(perm, "compression")
        .or_else(|| read(root, "compression"))
        .unwrap_or_default();
    let channels = read(root, "encoding").and_then(|name| h2_channels_for(&name)).unwrap_or(1);
    let rate = read(root, "sample rate").and_then(|name| h2_rate_for(&name)).unwrap_or(22_050);
    (h2_codec_for(&compression), channels, rate, compression)
}

/// Seconds of audio in `bytes` of a fixed-rate codec; `None` for Opus and Ogg,
/// whose length only a decode reveals.
pub(super) fn fixed_rate_duration(
    codec: super::audio::InlineCodec,
    bytes: usize,
    channels: u16,
    sample_rate: u32,
) -> Option<f64> {
    use super::audio::InlineCodec;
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
    pub(super) fn event_name(&self) -> &str {
        match self {
            Self::Event { name, .. } => name,
            Self::External { event_name, .. } => event_name,
        }
    }

    pub(super) fn play_action(
        &self,
        label: &str,
        tags_root: Option<&std::path::Path>,
        language: Option<&str>,
    ) -> Option<super::audio::SoundAction> {
        use super::audio::SoundAction;

        let tags_root = tags_root.map(std::path::Path::to_path_buf);
        let label = label.to_owned();
        let language = language.map(str::to_owned);
        match self {
            Self::Event { name, .. } => Some(SoundAction::PlayEvent {
                event_name: name.clone(),
                language,
                label,
                tags_root,
            }),
            Self::External { event_name, binding } => Some(SoundAction::PlayExternalEvent {
                event_name: event_name.clone(),
                binding: binding.as_ref()?.clone(),
                language,
                label,
                tags_root,
            }),
        }
    }

    /// Use the same named event or authored binding as audition. An external
    /// event without a usable descriptor can't be exported as a named event.
    pub(super) fn extract_item(
        &self,
        base: &std::path::Path,
        language: Option<&str>,
    ) -> Option<ExtractItem> {
        let language = language.map(str::to_owned);
        let (filename, source) = match self {
            Self::Event { name, .. } => (
                format!("{}.wav", sanitize_component(name)),
                ExtractSource::Event { name: name.clone(), language },
            ),
            Self::External { event_name, binding } => {
                let binding = binding.as_ref()?;
                let leaf = binding.voice_path.rsplit(['\\', '/']).next().unwrap_or_default();
                // The descriptor path is metadata; write one flat filename.
                let stem = leaf.rsplit_once('.')
                    .filter(|(_, ext)| ext.eq_ignore_ascii_case("wav"))
                    .map_or(leaf, |(stem, _)| stem);
                let filename = format!(
                    "{}_variant_{}_{}.wav",
                    sanitize_component(stem),
                    binding.variant + 1,
                    binding.file_id,
                );
                let source = ExtractSource::ExternalEvent {
                    name: event_name.clone(),
                    binding: binding.clone(),
                    language,
                };
                (filename, source)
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
        // Past a CE pitch range's actual count are the pieces its sounds chain
        // into, played as part of them; see `inline_permutation_chain`.
        let actual = actual_permutation_count(&pitch_range);
        for perm_index in 0..permutations.len() {
            let Some(perm) = permutations.element(perm_index) else {
                continue;
            };
            let name_raw = perm.field_ci("name").map(|f| f.name())
                .and_then(|full| read_name_text(&perm, full))
                .unwrap_or_default();
            let name = if name_raw.is_empty() { format!("#{perm_index}") } else { name_raw.clone() };
            let inline_bytes = perm.field_ci("samples").map(|f| f.name())
                .and_then(|full| perm.field(full))
                .and_then(|field| field.as_data())
                .map_or(0, <[u8]>::len);
            if !bank_backed && h2.is_none() && inline_bytes > 0 && actual > 0 && perm_index >= actual {
                continue;
            }
            if never_bank && inline_bytes == 0 && h2.is_none() {
                continue;
            }
            // The length the row shows is the whole chain's, as play,
            // preview and extraction join it, not the head piece's alone.
            let inline_bytes = if !bank_backed && h2.is_none() && inline_bytes > 0 {
                inline_bytes
                    + chained_pieces(&pitch_range, &permutations, perm_index)
                        .into_iter()
                        .map(|piece| permutation_samples_len(&permutations, piece))
                        .take_while(|&len| len > 0)
                        .sum::<usize>()
            } else {
                inline_bytes
            };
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
pub(in crate::app::editor) fn sound_tag_rel(abs: &std::path::Path, tags_root: &std::path::Path) -> Option<String> {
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
