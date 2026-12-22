//! Play and extract routing: the source a row plays and the items an extract
//! writes. Nothing here reads samples: a source says where they are.

use super::*;
use blam_tags::TagLoadError;
use blam_sim::sound::sound_commands::ExternalSourceBinding;
use blam_sim::sound::sound_ids::StableHasher;
use blam_sim::sound::sound_media::{
    MediaRef, MediaSource, PlannedMedia, ResourceStamp, wwise_package_dir, wwise_short_id,
};
use blam_tags::audio::banks::BankRole;

/// Why a clip of a view without a source is silent.
pub(super) const NO_SOURCE: &str = "no source loaded";

/// An extract of `items`; `label` names it on the status line.
pub(in crate::app::editor) fn sound_extract_request(items: Vec<ExtractItem>, label: String) -> ExtractRequest {
    ExtractRequest { items, label, ..Default::default() }
}

/// The status-line label for an extract into `base`: its folder name, or
/// `sound` for a root with none.
pub(in crate::app::editor) fn folder_label(base: &Path) -> String {
    base.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "sound".to_owned())
}

/// Where a clip's sound banks are, and the language it plays in.
#[derive(Clone, Copy)]
pub(in crate::app::editor) struct ClipPlace<'a> {
    /// Tells the recordings of one kit from another's of the same name.
    pub(in crate::app::editor) kit: Option<&'a TagKit>,
    /// The tags folder, which the banks lie beside.
    pub(in crate::app::editor) tags_root: Option<&'a Path>,
    /// The chosen language; `None` is the source's default.
    pub(in crate::app::editor) language: Option<&'a str>,
}

impl<'a> ClipPlace<'a> {
    pub(super) fn of<'page: 'a>(edit: &FieldEditContext<'page>, language: Option<&'a str>) -> Self {
        Self { kit: edit.tags, tags_root: edit.tags_root, language }
    }

    /// The Wwise event `name`, with the voice it speaks for one that takes it
    /// from outside (`external`).
    pub(super) fn event(self, name: &str, external: Option<&ExternalSourceBinding>) -> ClipSource {
        let Some(tags_root) = self.tags_root else {
            return ClipSource::Nothing(Arc::from(NO_SOURCE));
        };
        let event_id = wwise_short_id(name);
        let mut content = StableHasher::default();
        content.u64(u64::from(event_id)).str(name);
        if let Some(voice) = external {
            content.u64(u64::from(voice.file_id)).u64(voice.variant as u64);
        }
        let language: Option<Arc<str>> = self.language.map(Arc::from);
        let source = MediaSource::WwiseEvent {
            packages: Arc::from(wwise_package_dir(tags_root)),
            event: Arc::from(name),
            event_id,
            language: language.clone(),
            external: external.cloned(),
        };
        let media = self.recording(tags_root, name, language, source, content.finish(), (0, 0));
        ClipSource::Media(PlannedMedia { media: Arc::new(media), localized: None })
    }

    /// The FMOD subsound of `row`, in the bank its class selects: by its id
    /// alone when that is known, else by its name.
    fn subsound(self, row: &SoundPermRow, id: Option<u32>, sound_rel: Option<&str>, role: Option<BankRole>) -> ClipSource {
        let Some(tags_root) = self.tags_root else {
            return ClipSource::Nothing(Arc::from(NO_SOURCE));
        };
        let (language, localized) = match role {
            Some(BankRole::Shared) => (None, Some(false)),
            // A missing locale selects English for a multilingual class. The
            // default set of banks would silently add `dialogue.fsb` as well.
            Some(BankRole::Localized) => (Some(fmod_language(self.language)), Some(true)),
            None => (self.language, None),
        };
        let language: Option<Arc<str>> = language.map(Arc::from);
        let mut content = StableHasher::default();
        if let Some(id) = id {
            content.u64(u64::from(id));
        }
        let content = content.str(&row.name_raw).finish();
        let source = MediaSource::Fmod {
            tags_root: Arc::from(tags_root),
            subsound_id: id,
            key: Arc::from(row.name_raw.as_str()),
            language: language.clone(),
            // A kit may miss a sound the tag names: another tag's of the same
            // short name must not play in its place.
            allow_name_fallback: id.is_none(),
            audition: false,
        };
        let place = (row.pr_index, row.perm_index);
        let media = self.recording(tags_root, sound_rel.unwrap_or_default(), language, source, content, place);
        ClipSource::Media(PlannedMedia { media: Arc::new(media.for_audition()), localized })
    }

    fn recording(
        self,
        tags_root: &Path,
        tag: &str,
        language: Option<Arc<str>>,
        source: MediaSource,
        content: u64,
        (pitch_range, permutation): (usize, usize),
    ) -> MediaRef {
        let stamp = ResourceStamp {
            source: match self.kit {
                Some(kit) => ResourceStamp::source_of(kit.store().id()),
                None => Arc::from(tags_root.to_string_lossy()),
            },
            tag: Arc::from(tag.to_ascii_lowercase()),
            language,
            edition: false,
        };
        let index = |index: usize| u16::try_from(index).unwrap_or(u16::MAX);
        let place = (index(pitch_range), index(permutation), 0);
        MediaRef {
            id: MediaRef::id_of(&stamp, place, content),
            stamp: Arc::new(stamp),
            source,
            content,
            sample_count: None,
            marker_chunk_ends: None,
            reach_chunks: Vec::new(),
            place,
        }
    }
}

/// The FMOD bank of `language`: the shared picker can carry Wwise's spelling
/// of the default locale.
fn fmod_language(language: Option<&str>) -> &str {
    language.filter(|name| !name.eq_ignore_ascii_case("english(us)")).unwrap_or("english")
}

/// What a row plays and extracts from: its banks and language, the Halo 2
/// language entries, the recordings in the tag, and the FMOD subsound id
/// inputs (see [`row_bank_id`]).
#[derive(Clone, Copy)]
pub(in crate::app::editor) struct RowSource<'a> {
    pub(in crate::app::editor) place: ClipPlace<'a>,
    pub(in crate::app::editor) h2: Option<&'a H2Sound>,
    pub(super) recordings: &'a Recordings,
    pub(in crate::app::editor) sound_rel: Option<&'a str>,
    pub(in crate::app::editor) multi_pr: bool,
}

/// What a permutation row plays (bank subsound / the permutation's own
/// samples / a Halo 2 language entry). `None` while its recording is still
/// being found.
pub(super) fn row_clip(row: &SoundPermRow, source: RowSource<'_>) -> Option<ClipSource> {
    let unsupported = |compression: &str| ClipSource::Nothing(Arc::from(format!("unsupported compression {compression}")));
    match &row.kind {
        RowKind::Bank(role) => {
            let id = row_bank_id(source.sound_rel, source.multi_pr, row);
            Some(source.place.subsound(row, id, source.sound_rel, *role))
        }
        RowKind::InlinePermutation { codec: None, compression, .. } => Some(unsupported(compression)),
        RowKind::InlinePermutation { codec: Some(_), .. } => source.recordings.clip(row),
        RowKind::InlineH2 { lpi } => match source.h2.and_then(|h2| h2.entry_for(*lpi, source.place.language)) {
            Some((entry, _)) if entry.codec.is_none() => Some(unsupported(&entry.compression)),
            Some(_) => source.recordings.clip(row),
            None => Some(ClipSource::Nothing(Arc::from("the tag has no audio for this permutation"))),
        },
    }
}

/// [`row_clip`] with what the status line calls it: a Halo 2 row that plays
/// another language than English says so.
pub(super) fn row_start(row: &SoundPermRow, source: RowSource<'_>) -> Option<ClipStart> {
    let spoken = match &row.kind {
        RowKind::InlineH2 { lpi } => source.h2.and_then(|h2| h2.entry_for(*lpi, source.place.language)),
        RowKind::Bank(_) | RowKind::InlinePermutation { .. } => None,
    };
    let label = match spoken {
        Some((entry, _)) if !entry.language.eq_ignore_ascii_case(H2_DEFAULT_LANGUAGE) => {
            format!("{} ({})", row.name, language_label(&entry.language))
        }
        Some(_) | None => row.name.clone(),
    };
    Some(ClipStart { source: row_clip(row, source)?, label })
}

/// Where a permutation row's audio comes from for extraction: what
/// [`row_clip`] plays. `raw_ce` writes CE's self-contained inline Ogg verbatim
/// (near-lossless) instead of decoding. `exact_language` refuses a Halo 2 row
/// that lacks the chosen language rather than writing another language's
/// audio in its place.
pub(super) fn row_extract_source(
    row: &SoundPermRow,
    source: RowSource<'_>,
    raw_ce: bool,
    exact_language: bool,
) -> Option<ExtractSource> {
    if exact_language && row_duration(row, source).1 {
        return None;
    }
    let clip = row_clip(row, source)?;
    // Raw passthrough writes the stream verbatim — only meaningful (and only a
    // valid `.ogg`) when the CE format actually is Ogg Vorbis. A chain's
    // pieces, end to end, are a chained Ogg file.
    if row_extract_ext(&row.kind, raw_ce) == "ogg"
        && let ClipSource::Media(planned) = &clip
        && let MediaSource::InTag { samples, .. } = &planned.media.source
    {
        return Some(ExtractSource::Raw(samples.clone()));
    }
    Some(ExtractSource::Clip(clip))
}

/// File extension for an extracted row: CE raw passthrough keeps `.ogg`;
/// everything else decodes to `.wav`.
pub(super) fn row_extract_ext(kind: &RowKind, raw_ce: bool) -> &'static str {
    if raw_ce
        && matches!(
            kind,
            RowKind::InlinePermutation {
                codec: Some(InlineCodec::OggVorbis),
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
pub(super) fn perm_relative_path(multi_pr: bool, row: &SoundPermRow, ext: &str) -> PathBuf {
    let file = format!("{}.{ext}", sanitize_component(&row.name));
    if multi_pr || !is_default_pitch_range(&row.pitch_range) {
        PathBuf::from(sanitize_component(&row.pitch_range)).join(file)
    } else {
        PathBuf::from(file)
    }
}

/// Lay each row out under `base` as `[<pitch range>/]<permutation>.<ext>` — the
/// structure `tool.exe`'s sound import consumes (RE-verified from the tool's own
/// exporter). A Halo 2 permutation without the chosen language is left out, not
/// filled with another language's audio.
pub(in crate::app::editor) fn build_extract_items(
    rows: &[SoundPermRow],
    source: RowSource<'_>,
    base: &Path,
    raw_ce: bool,
) -> Vec<ExtractItem> {
    let multi_pr = rows_span_multiple_pitch_ranges(rows);
    let source = RowSource { multi_pr, ..source };
    rows.iter()
        .filter_map(|row| {
            let item_source = row_extract_source(row, source, raw_ce, true)?;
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
/// Reads tags: workers only.
pub(in crate::app) fn browser_sound_extract_items(
    kit: &TagKit,
    sound: &TagReference,
    layout: &KitLayout,
    language: Option<&str>,
    all_languages: bool,
) -> Result<Vec<ExtractItem>, TagLoadError> {
    let file = resolve_tag_path(&layout.tags, &sound.path, "sound");
    let wanted = if all_languages { Languages::All } else { Languages::Chosen(language) };
    sound_extract_items(kit, sound, Some(&layout.tags), wanted, |_, data_language| {
        reimport_base_dir_lang(layout, &file, data_language)
    })
}

/// Which languages of a sound to extract.
#[derive(Clone, Copy)]
pub(super) enum Languages<'a> {
    /// The one picked; `None` is the default.
    Chosen(Option<&'a str>),
    All,
}

/// The items of every row of `sound` (or of its Wwise events), a set for each
/// of the `wanted` languages, in the folder `folder` names for it: it is given
/// the language, and that as a `data\` folder is named after it (`None`:
/// `data\` itself). A language without a folder is left out.
///
/// Reads tags: workers only.
pub(super) fn sound_extract_items(
    kit: &TagKit,
    sound: &TagReference,
    tags_root: Option<&Path>,
    wanted: Languages<'_>,
    folder: impl Fn(Option<&str>, Option<&str>) -> Option<PathBuf>,
) -> Result<Vec<ExtractItem>, TagLoadError> {
    let tags = kit.tags();
    let read = tags.raw(sound)?;
    let (tag, game) = (&*read.tag, tags.game());
    let h2 = h2_sound_for_game(tag, game);
    let wwise = wwise_auditions(tag, game);
    let rows = sound_permutation_rows_for_game(tag, h2.as_ref(), game);
    let has_no_language = sound_audio_is_shared(tag, game) || is_unlocalized_classic(game, h2.is_some());
    let languages: Vec<Option<String>> = match (wanted, &h2) {
        // A sound of the shared bank has one stream, and so has a classic
        // inline tag without H2's language table: repeating it into every
        // bank language would fabricate localizations that do not exist. Nor
        // may the shared picker's choice, made for another tag or kit, route
        // it into a `data_<language>\` folder.
        _ if has_no_language => vec![None],
        (Languages::All, Some(h2)) if h2.languages.is_empty() => vec![None],
        (Languages::All, Some(h2)) => h2.languages.iter().cloned().map(Some).collect(),
        (Languages::All, None) => bank_languages_to_extract(game, tags_root),
        // A Halo 2 tag lacking the picked language extracts its default, as
        // its pane plays it, rather than being skipped without a word.
        (Languages::Chosen(language), h2) => vec![language_for(h2.as_ref(), language).map(str::to_owned)],
    };

    let mut items = Vec::new();
    for language in &languages {
        let language = language.as_deref();
        let Some(base) = folder(language, extract_data_language(h2.is_some(), language)) else {
            continue;
        };
        let place = ClipPlace { kit: Some(kit), tags_root, language };
        if !wwise.is_empty() {
            items.extend(wwise.iter().filter_map(|choice| choice.extract_item(&base, place)));
            continue;
        }
        let recordings = if rows_are_in_the_tag(&rows) {
            Recordings::Ready(tags.runtime::<SoundDefinition>(sound, &audition_params(game, language))?)
        } else {
            Recordings::InBanks
        };
        let source = RowSource {
            place,
            h2: h2.as_ref(),
            recordings: &recordings,
            sound_rel: Some(sound.path.as_str()),
            multi_pr: rows_span_multiple_pitch_ranges(&rows),
        };
        items.extend(build_extract_items(&rows, source, &base, false));
    }
    Ok(items)
}

/// The languages whose banks are installed beside `tags_root`, the default one
/// first; just the default set of banks where no language has its own.
fn bank_languages_to_extract(game: Option<GameId>, tags_root: Option<&Path>) -> Vec<Option<String>> {
    // Bank selection and output layout are separate concerns: the English
    // audio must be read from the explicit English bank, even though it is
    // written under `data\` rather than `data_english\`. When only other
    // locales are installed, an extra default request would copy the first
    // locale into `data` a second time.
    let mut installed = tags_root.map_or_else(Vec::new, |tags_root| scan_sound_languages(game, tags_root));
    if installed.is_empty() {
        return vec![None];
    }
    if let Some(index) = installed.iter().position(|language| is_default_external_language(language)) {
        installed[..=index].rotate_right(1);
    }
    installed.into_iter().map(Some).collect()
}
