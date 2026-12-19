//! Play and extract routing: the source a row reads and the items an extract writes.

use super::*;

/// An extract of `items` reading banks under `tags_root` (the pane's tags
/// folder); `label` names it on the status line.
pub(in crate::app::editor) fn sound_extract_request(
    items: Vec<ExtractItem>,
    tags_root: Option<&std::path::Path>,
    label: String,
) -> ExtractRequest {
    ExtractRequest {
        skipped: 0,
        items,
        tags_root: tags_root.map(std::path::Path::to_path_buf),
        label,
    }
}

/// The status-line label for an extract into `base`: its folder name, or
/// `sound` for a root with none.
pub(in crate::app::editor) fn folder_label(base: &std::path::Path) -> String {
    base.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "sound".to_owned())
}

/// What a row plays and extracts from: the Halo 2 language entries and the
/// chosen language, and the FMOD subsound id inputs (see [`row_bank_id`]).
#[derive(Clone, Copy)]
pub(in crate::app::editor) struct RowSource<'a> {
    pub(in crate::app::editor) h2: Option<&'a H2Sound>,
    /// The chosen language; `None` is the source's default.
    pub(in crate::app::editor) language: Option<&'a str>,
    pub(in crate::app::editor) sound_rel: Option<&'a str>,
    pub(in crate::app::editor) multi_pr: bool,
}

impl RowSource<'_> {
    fn subsound(self, row: &SoundPermRow, role: Option<blam_tags::audio::banks::BankRole>) -> super::audio::FmodSubsound {
        super::audio::FmodSubsound::new(
            row_bank_id(self.sound_rel, self.multi_pr, row),
            row.name_raw.clone(),
            role,
            self.language,
        )
    }
}

/// The play action for a permutation row (bank subsound / the permutation's own
/// samples / a Halo 2 language entry). `None` if the audio can't be read.
pub(in crate::app::editor) fn row_play_action(
    tag: &TagFile,
    row: &SoundPermRow,
    source: RowSource<'_>,
    tags_root: Option<&std::path::Path>,
) -> Option<super::audio::SoundAction> {
    use super::audio::SoundAction;
    match &row.kind {
        RowKind::Bank(role) => Some(SoundAction::Play {
            sound: source.subsound(row, *role),
            label: row.name.clone(),
            tags_root: tags_root.map(std::path::Path::to_path_buf),
        }),
        RowKind::InlinePermutation {
            codec,
            channels,
            sample_rate,
            compression,
        } => {
            let (bytes, chunk_offsets) = inline_permutation_chain(tag, row.pr_index, row.perm_index)?;

            Some(SoundAction::PlayInline {
                bytes,
                codec: inline_codec_or_error(*codec, compression),
                channels: *channels,
                sample_rate: *sample_rate,
                chunk_offsets,
                label: row.name.clone(),
            })
        }
        RowKind::InlineH2 { lpi } => {
            let h2 = source.h2?;
            let (entry, _) = h2.entry_for(*lpi, source.language)?;
            let (bytes, chunk_offsets) = h2.samples(tag, entry)?;
            let (codec, channels, sample_rate) = h2.decode_params(entry);
            let label = if entry.language.eq_ignore_ascii_case(H2_DEFAULT_LANGUAGE) {
                row.name.clone()
            } else {
                format!("{} ({})", row.name, language_label(&entry.language))
            };
            Some(SoundAction::PlayInline {
                bytes,
                codec,
                channels,
                sample_rate,
                chunk_offsets,
                label,
            })
        }
    }
}

/// Where a permutation row's audio comes from for extraction. Mirrors
/// [`row_play_action`] but yields file-writing sources. `raw_ce` writes CE's
/// self-contained inline Ogg verbatim (near-lossless) instead of decoding.
/// `exact_language` refuses a Halo 2 row that lacks the chosen language rather
/// than writing another language's audio in its place.
pub(super) fn row_extract_source(
    tag: &TagFile,
    row: &SoundPermRow,
    source: RowSource<'_>,
    raw_ce: bool,
    exact_language: bool,
) -> Option<ExtractSource> {
    use super::audio::InlineCodec;
    match &row.kind {
        RowKind::Bank(role) => Some(ExtractSource::Bank(source.subsound(row, *role))),
        RowKind::InlinePermutation {
            codec,
            channels,
            sample_rate,
            compression,
        } => {
            let (bytes, chunk_offsets) = inline_permutation_chain(tag, row.pr_index, row.perm_index)?;
            // Raw passthrough writes the stream verbatim — only meaningful (and
            // only a valid `.ogg`) when the CE format actually is Ogg Vorbis. A
            // chain's pieces, end to end, are a chained Ogg file.
            let raw_ogg = raw_ce && matches!(codec, Some(InlineCodec::OggVorbis));
            Some(if raw_ogg {
                ExtractSource::Raw(bytes)
            } else {
                ExtractSource::Inline {
                    bytes,
                    codec: inline_codec_or_error(*codec, compression),
                    channels: *channels,
                    sample_rate: *sample_rate,
                    chunk_offsets,
                }
            })
        }
        RowKind::InlineH2 { lpi } => {
            let h2 = source.h2?;
            let (entry, fallback) = h2.entry_for(*lpi, source.language)?;
            if fallback && exact_language {
                return None;
            }
            let (bytes, chunk_offsets) = h2.samples(tag, entry)?;
            let (codec, channels, sample_rate) = h2.decode_params(entry);
            Some(ExtractSource::Inline {
                bytes,
                codec,
                channels,
                sample_rate,
                chunk_offsets,
            })
        }
    }
}

/// File extension for an extracted row: CE raw passthrough keeps `.ogg`;
/// everything else decodes to `.wav`.
pub(super) fn row_extract_ext(kind: &RowKind, raw_ce: bool) -> &'static str {
    if raw_ce
        && matches!(
            kind,
            RowKind::InlinePermutation {
                codec: Some(super::audio::InlineCodec::OggVorbis),
                ..
            }
        )
    {
        "ogg"
    } else {
        "wav"
    }
}

/// A compact `(sound class, codec)` readout for the player header.
pub(super) fn sound_class_and_compression(tag: &TagFile) -> (Option<String>, String) {
    let root = tag.root();
    let class = root.field_ci("class").map(|f| f.name())
        .and_then(|full| root.read_enum_name(full))
        .filter(|value| !value.is_empty());
    let compression = root.field_ci("compression").map(|f| f.name())
        .and_then(|full| root.read_enum_name(full))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "FMOD Vorbis bank".to_owned());
    (class, compression)
}

/// Whether a pitch-range name is the implicit default (tool writes those files
/// flat, no subfolder). Covers the literal `|default|`, an empty name, and the
/// `pitch range N` placeholder [`sound_permutation_rows`] synthesizes for an
/// unnamed range.
pub(in crate::app::editor) fn is_default_pitch_range(name: &str) -> bool {
    let n = name.trim();
    n.is_empty()
        || n.eq_ignore_ascii_case("|default|")
        || n.eq_ignore_ascii_case("default")
        || n.strip_prefix("pitch range ")
            .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit()))
}

/// Whether the rows' tag has more than one pitch range (drives subfoldering
/// and the FMOD subsound id's folder).
pub(in crate::app::editor) fn rows_span_multiple_pitch_ranges(rows: &[SoundPermRow]) -> bool {
    // The tag's own count, not the ranges rows came from, nor distinct names:
    // the engine folds the range name in when `pitch ranges` holds more than
    // one element, even when only one of them has permutations, and two
    // ranges may share a name (or both be unnamed).
    rows.first().is_some_and(|first| first.pitch_range_count > 1)
}

/// The `[<pitch range>/]<permutation>.<ext>` path (relative to the tag's data
/// dir) for a permutation — shared by extraction and reimport so they agree on
/// filenames. A subfolder is used when there are multiple ranges or the single
/// range is named (non-default); a lone default range stays flat.
pub(super) fn perm_relative_path(multi_pr: bool, row: &SoundPermRow, ext: &str) -> std::path::PathBuf {
    let file = format!("{}.{ext}", sanitize_component(&row.name));
    if multi_pr || !is_default_pitch_range(&row.pitch_range) {
        std::path::PathBuf::from(sanitize_component(&row.pitch_range)).join(file)
    } else {
        std::path::PathBuf::from(file)
    }
}

/// Lay each row out under `base` as `[<pitch range>/]<permutation>.<ext>` — the
/// structure `tool.exe`'s sound import consumes (RE-verified from the tool's own
/// exporter). A Halo 2 permutation without the chosen language is left out, not
/// filled with another language's audio.
pub(in crate::app::editor) fn build_extract_items(
    tag: &TagFile,
    rows: &[SoundPermRow],
    source: RowSource<'_>,
    base: &std::path::Path,
    raw_ce: bool,
) -> Vec<ExtractItem> {
    let multi_pr = rows_span_multiple_pitch_ranges(rows);
    let source = RowSource { multi_pr, ..source };
    rows.iter()
        .filter_map(|row| {
            let item_source = row_extract_source(tag, row, source, raw_ce, true)?;
            let rel = perm_relative_path(multi_pr, row, row_extract_ext(&row.kind, raw_ce));
            Some(ExtractItem {
                out_path: base.join(rel),
                source: item_source,
            })
        })
        .collect()
}

/// Build the same reimport-layout extraction an open sound pane would queue,
/// but from a browser entry. This is deliberately UI-free so tag and folder
/// context menus do not have to open documents just to export their audio.
pub(in crate::app) fn browser_sound_extract_items(
    tag: &TagFile,
    abs_tag_path: &std::path::Path,
    layout: &KitLayout,
    game: Option<GameId>,
    selected_language: Option<&str>,
    all_languages: bool,
) -> Vec<ExtractItem> {
    let tags_root = layout.tags.as_path();
    let h2 = h2_sound_for_game(tag, game);
    let sound_rel = sound_tag_rel(abs_tag_path, tags_root);
    let wwise = wwise_auditions(tag, game);
    let rows = sound_permutation_rows_for_game(tag, h2.as_ref(), game);
    let shared_fmod_audio = sound_audio_is_shared(tag, game);
    let languages: Vec<Option<String>> = if all_languages {
        if shared_fmod_audio {
            vec![None]
        } else if let Some(h2) = h2.as_ref() {
            if h2.languages.is_empty() {
                vec![None]
            } else {
                h2.languages.iter().cloned().map(Some).collect()
            }
        } else if is_unlocalized_classic(game, false) {
            // Classic inline tags without H2's language table have exactly one
            // stream; repeating it into every bank language would fabricate
            // localizations that do not exist.
            vec![None]
        } else {
            let mut external = match game {
                Some(GameId::Halo4) | Some(GameId::Halo2Amp) => {
                    blam_tags::audio::WwiseBanks::available_languages(tags_root)
                }
                _ => blam_tags::audio::SoundBanks::available_languages(tags_root),
            };
            // Bank selection and output layout are separate concerns: the
            // English audio must be read from the explicit English bank, even
            // though it is written under `data\` rather than `data_english\`.
            // Kits without a localized bank set still use the base FMOD banks.
            // When only other locales are installed, an extra default
            // request would copy the first locale into `data` a second time.
            if external.is_empty() {
                vec![None]
            } else {
                if let Some(index) = external.iter().position(|language| is_default_external_language(language)) {
                    external[..=index].rotate_right(1);
                }
                external.into_iter().map(Some).collect()
            }
        }
    } else {
        // A single-stream classic sound has no language: the shared picker's
        // choice, made for another tag or kit, must not route it into a
        // `data_<language>\` folder.
        // A Halo 2 tag lacking the picked language extracts its default, as
        // its pane plays it, rather than being skipped without a word.
        vec![
            (!shared_fmod_audio && !is_unlocalized_classic(game, h2.is_some()))
                .then(|| language_for(h2.as_ref(), selected_language).map(str::to_owned))
                .flatten(),
        ]
    };

    let mut items = Vec::new();
    for language in languages {
        let data_language = extract_data_language(h2.is_some(), language.as_deref());
        let Some(base) = reimport_base_dir_lang(layout, abs_tag_path, data_language) else {
            continue;
        };
        if !wwise.is_empty() {
            items.extend(
                wwise.iter().filter_map(|choice| choice.extract_item(&base, language.as_deref())),
            );
            continue;
        }
        let source = RowSource {
            h2: h2.as_ref(),
            language: language.as_deref(),
            sound_rel: sound_rel.as_deref(),
            multi_pr: rows_span_multiple_pitch_ranges(&rows),
        };
        items.extend(build_extract_items(tag, &rows, source, &base, false));
    }
    items
}
