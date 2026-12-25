//! Sound-tag audio *extraction*: dump a `.sound` tag's permutations to disk in
//! a layout the game's `tool.exe` can reimport, closing the audition→edit→
//! reimport loop. No tool has a first-class audio export verb, so this fills
//! that gap by reusing the same decoders the audition path uses.
//! It owns this focused support concern; application workflow coordination and unrelated UI behavior belong elsewhere.
//!
//! Fidelity depends on the game (see the `audio` module notes):
//! - **CE** — the tag holds a *complete inline Ogg Vorbis* stream, so a raw
//!   passthrough (`.ogg`, verbatim bytes) is near-lossless; decoding to WAV
//!   instead forces `tool sounds ... ogg` to re-encode.
//! - **H2 PCM ("none")** — samples are uncompressed; WAV round-trips losslessly.
//! - **H2 opus/adpcm, H3/ODST/Reach** — decode→WAV→reimport re-encodes (same
//!   structure and perceptual audio, not byte-identical).
//! - **H4** — Wwise; extract-only (no `tool.exe` reimport path).
//!
//! The UI fills an [`ExtractRequest`] with what is to be written and where;
//! [`extract_batch`] finds, decodes and writes it on a worker, with the banks
//! and decoders of the process's [`MediaLibrary`].

use std::collections::{HashMap, HashSet};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use blam_audio::media::decode::decode;
use blam_audio::media::{BanksState, Clip, MediaLibrary, Pcm, Wake, WwiseLibrary};
use blam_audio::wwise::{WwiseConfig, WwiseGraph, WwiseOutput, WwiseRuntime, wem_media};
use blam_sim::sound::sound_banks::{BankRequest, BankScope};
use blam_sim::sound::sound_commands::ExternalSourceBinding;
use blam_sim::sound::sound_definitions::SoundParams;
use blam_sim::sound::sound_ids::{OwnerId, RequestId};
use blam_sim::sound::sound_media::{MediaSource, PlannedMedia, TagSamples, WemLocation, wwise_short_id};
use blam_sim::tag_files::TagKit;
use blam_tags::audio::banks::BankRole;
use blam_tags::audio::wwise::hirc_records::{ActionKind, HircObject};
use blam_tags::paths::resolve_tag_path;
use blam_tags_definitions::runtime::TagReference;

use crate::app::audio::ClipSource;
use crate::app::editor::browser_sound_extract_items;
use crate::app::status::Status;
use crate::core::source::KitLayout;
use crate::core::source::ce_audio::{self, CeSoundBinding, CeSounds};
use crate::core::tag_path;

/// One file to write during an extraction.
pub(in crate::app) struct ExtractItem {
    pub(in crate::app) out_path: PathBuf,
    pub(in crate::app) source: ExtractSource,
}

/// Where an item's audio comes from and what file it becomes.
pub(in crate::app) enum ExtractSource {
    /// Halo CE's Ogg stream as it is (near-lossless).
    Raw(TagSamples),
    /// What the player plays from it, as a 16-bit PCM WAV: the whole recording,
    /// in the bank and language the source names.
    Clip(ClipSource),
}

/// A whole sound, whose rows the worker finds.
pub(in crate::app) struct ExtractSound {
    /// [`ClipSource::Named`] or [`ClipSource::CampaignEvolved`], whose `row` is
    /// not read: all of them are written.
    pub(in crate::app) sound: ClipSource,
    pub(in crate::app) folder: ExtractFolder,
}

/// Where a whole sound's files go.
pub(in crate::app) enum ExtractFolder {
    /// `folder/[pitch range/]name.wav`
    Chosen(PathBuf),
    /// Where `tool` imports from, by language ([`reimport_base_dir_lang`]).
    Data(KitLayout),
}

/// A batch of files to extract, queued by the sound pages and the browser and
/// drained by the audio layer.
#[derive(Default)]
pub(in crate::app) struct ExtractRequest {
    pub(in crate::app) items: Vec<ExtractItem>,
    /// Whole sounds; one that cannot be read counts as skipped.
    pub(in crate::app) sounds: Vec<ExtractSound>,
    /// Human label for the resulting status line (tag or permutation name).
    pub(in crate::app) label: String,
    /// Sounds the request meant to cover but could not read, so have no
    /// items. The status line names them, rather than reporting the rest as
    /// if they were everything.
    pub(in crate::app) skipped: usize,
}

/// Decode and write everything in `request`, and say on the status line what
/// came of it. Blocks on banks and disks: workers only.
///
/// A bulk request may span several localized bank sets. Every FMOD recording is
/// looked up before the first file is written, so a missing or wrong bank
/// cancels the whole batch instead of leaving a partial export behind.
pub(in crate::app) fn extract_batch(request: ExtractRequest, library: &MediaLibrary) -> Status {
    let ExtractRequest { items, sounds, label, mut skipped } = request;
    let mut items: Vec<ExtractItem> = items.into_iter().map(with_named_recording).collect();
    for sound in sounds {
        match whole_sound_items(sound) {
            Some(found) => items.extend(found),
            None => skipped += 1,
        }
    }
    if let Err(error) = find_fmod_recordings(&items, library) {
        return Status::error(format!("Extraction cancelled \u{2014} {error}"));
    }

    let mut banks = BatchBanks { library, opened: HashMap::new() };
    let mut written = 0usize;
    let mut first_error: Option<String> = None;
    for item in &items {
        match write_item(item, &mut banks) {
            Ok(()) => written += 1,
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    let line = extract_status_line(&label, written, items.len(), skipped, first_error.as_deref());
    // Some written and some not reads as a caution, not a failure.
    if first_error.is_some() { Status::warning(line) } else { Status::info(line) }
}

/// `item` with the first recording of the sound it names in place of the name.
/// One without any keeps why, for the status line.
fn with_named_recording(item: ExtractItem) -> ExtractItem {
    let ExtractItem { out_path, source } = item;
    let source = match source {
        ExtractSource::Clip(ClipSource::Named { kit, sound, params }) => {
            let first = named_sound_items(&kit, &sound, &params, None).and_then(|items| items.into_iter().next());
            first.map_or_else(
                || ExtractSource::Clip(nothing(format!("{} has no recording to extract", tag_path::name(&sound.path)))),
                |first| first.source,
            )
        }
        source => source,
    };
    ExtractItem { out_path, source }
}

fn nothing(why: String) -> ClipSource {
    ClipSource::Nothing(Arc::from(why))
}

/// The files of a whole sound, or `None` when it cannot be read.
fn whole_sound_items(sound: ExtractSound) -> Option<Vec<ExtractItem>> {
    let ExtractSound { sound, folder } = sound;
    match sound {
        ClipSource::Named { kit, sound, params } => named_sound_items(&kit, &sound, &params, Some(&folder)),
        ClipSource::CampaignEvolved { sounds, tag, language, row: _ } => {
            let binding = campaign_evolved_binding(&sounds, &tag)?;
            let folder = match folder {
                ExtractFolder::Chosen(folder) => folder,
                ExtractFolder::Data(layout) => reimport_base_dir_lang(&layout, &sound_file(&layout, &tag), None)?,
            };
            if binding.is_empty() {
                let source = ExtractSource::Clip(nothing(format!("{} has no audio bound", tag_path::name(&tag.path))));
                return Some(vec![ExtractItem { out_path: folder, source }]);
            }
            let shown: Arc<str> = Arc::from(binding.language_to_show(language.as_deref()));
            let media = binding.media_for_language(&shown);
            let stems = unique_stems(media.iter().map(|media| sanitize_component(&media.display_name())));
            let items = stems.into_iter().enumerate().map(|(row, stem)| ExtractItem {
                out_path: folder.join(format!("{stem}.wav")),
                source: ExtractSource::Clip(ClipSource::CampaignEvolved {
                    sounds: sounds.clone(),
                    tag: tag.clone(),
                    language: Some(shown.clone()),
                    row,
                }),
            });
            Some(items.collect())
        }
        // One recording, or none: it names no sound to find the others of.
        ClipSource::Media(_) | ClipSource::Nothing(_) => None,
    }
}

/// The files of the sound `sound` of `kit`, by the rules its page extracts by.
/// `folder`: `None` is the kit's own data folder.
fn named_sound_items(kit: &TagKit, sound: &TagReference, params: &SoundParams, folder: Option<&ExtractFolder>) -> Option<Vec<ExtractItem>> {
    let language = params.language.as_deref();
    let chosen = match folder {
        Some(ExtractFolder::Data(layout)) => return browser_sound_extract_items(kit, sound, layout, language, false).ok(),
        Some(ExtractFolder::Chosen(folder)) => Some(folder),
        None => None,
    };
    let layout = KitLayout::from_tags_folder(kit.store().backend().root_directory_path())?;
    let mut items = browser_sound_extract_items(kit, sound, &layout, language, false).ok()?;
    if let Some(chosen) = chosen {
        // The picked folder takes the place of the sound's own in the data
        // folder of whatever language it is: `data[_<language>]\<tag path>`.
        let own = sound_file(&layout, sound).strip_prefix(&layout.tags).ok()?.with_extension("");
        let data = layout.data.parent()?;
        for item in &mut items {
            let mut beneath = item.out_path.strip_prefix(data).ok()?.components();
            beneath.next();
            let moved = chosen.join(beneath.as_path().strip_prefix(&own).ok()?);
            item.out_path = moved;
        }
    }
    Some(items)
}

fn sound_file(layout: &KitLayout, sound: &TagReference) -> PathBuf {
    resolve_tag_path(&layout.tags, &sound.path, "sound")
}

/// What a Campaign Evolved sound tag plays; `None` when it is not mounted.
fn campaign_evolved_binding(sounds: &CeSounds, tag: &TagReference) -> Option<Arc<CeSoundBinding>> {
    Some(ce_audio::resolve_sound_binding(sounds, &sounds.tag_package(tag)?))
}

/// Open the FMOD banks of every item that needs them, and find its recording.
fn find_fmod_recordings(items: &[ExtractItem], library: &MediaLibrary) -> Result<(), String> {
    for item in items {
        let ExtractSource::Clip(ClipSource::Media(planned)) = &item.source else {
            continue;
        };
        let MediaSource::Fmod { tags_root, subsound_id, key, language, .. } = &planned.media.source else {
            continue;
        };
        let language = language.as_deref();
        let banks = library.fmod(tags_root, language).map_err(|error| {
            let qualifier = language.map(|language| format!(" for {language}")).unwrap_or_default();
            format!("FMOD banks{qualifier} are unavailable: {error}")
        })?;
        banks.resolve_for_audition(*subsound_id, key, planned.localized.map(BankRole::of_class)).map_err(|error| {
            let language = language.unwrap_or("default");
            format!("FMOD banks ({language}), '{key}': {error} (output: {})", item.out_path.display())
        })?;
    }
    Ok(())
}

fn write_item(item: &ExtractItem, banks: &mut BatchBanks<'_>) -> Result<(), String> {
    let path = &item.out_path;
    let clip = match &item.source {
        ExtractSource::Raw(samples) => {
            let samples = samples.read().map_err(|(_, detail)| detail)?;
            return path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(path, &samples.bytes))
                .map_err(|error| error.to_string());
        }
        ExtractSource::Clip(clip) => clip,
    };
    match clip {
        ClipSource::Media(planned) => {
            let clip = banks.decode(planned)?;
            write_wav_pcm16(path, &clip.samples, clip.channels, clip.sample_rate).map_err(|error| error.to_string())
        }
        ClipSource::CampaignEvolved { sounds, tag, language, row } => {
            let name = tag_path::name(&tag.path);
            let binding = campaign_evolved_binding(sounds, tag).ok_or_else(|| format!("{name} not found in mounted containers"))?;
            let shown = binding.language_to_show(language.as_deref());
            let media = binding.media_for_language(&shown);
            let media = media.get(*row).ok_or_else(|| format!("{name} has no audio for {shown}"))?;
            let pcm = sounds.read(media).and_then(|bytes| ce_audio::decode_media_bytes(media, &bytes)).map_err(|error| format!("{error:#}"))?;
            write_wav_pcm16(path, &Pcm::from(pcm.samples), pcm.channels, pcm.sample_rate).map_err(|error| error.to_string())
        }
        // `with_named_recording` has put a recording, or why there is none, in
        // its place.
        ClipSource::Named { sound, .. } => Err(format!("{} has no recording to extract", tag_path::name(&sound.path))),
        ClipSource::Nothing(why) => Err(why.to_string()),
    }
}

type BankLocation = (Arc<Path>, Option<Arc<str>>);

/// The decoders of a batch, with the Wwise banks its events are in, by package
/// folder and language. What could not be opened is not tried again for the
/// next event.
struct BatchBanks<'a> {
    library: &'a MediaLibrary,
    opened: HashMap<BankLocation, Result<EventBanks, String>>,
}

impl BatchBanks<'_> {
    /// Decoded here and not through the library's clips: a batch writes each
    /// recording once, and keeping them would push out what is playing.
    fn decode(&mut self, planned: &PlannedMedia) -> Result<Clip, String> {
        let decoded = |planned: &PlannedMedia| decode(planned, self.library).map_err(|(_, detail)| detail);
        let MediaSource::WwiseEvent { packages, event, event_id, language, external } = &planned.media.source else {
            return decoded(planned);
        };
        let banks = self.opened.entry((packages.clone(), language.clone())).or_insert_with(|| {
            EventBanks::open(self.library, packages, language.as_deref()).map_err(|error| {
                let qualifier = language.as_deref().map(|language| format!(" for {language}")).unwrap_or_default();
                format!("no Wwise bank{qualifier}: {error}")
            })
        });
        let recordings = banks.as_ref().map_err(Clone::clone)?.recordings(event, *event_id, external.as_ref())?;
        // Some of an event's recordings are placeholders without a sample,
        // which do not decode: the first that does is the event's.
        let mut why = format!("event '{event}' plays no recording");
        for recording in &recordings {
            match decoded(recording) {
                Ok(clip) => return Ok(clip),
                Err(error) => why = error,
            }
        }
        Err(why)
    }
}

/// The Wwise banks of a kit in one language, to find the recordings of an event
/// ([`MediaSource::WwiseEvent`]), which no decoder can by itself.
///
/// The library keeps the banks' records only while somebody plays from them,
/// so whoever has several events to look up keeps this.
pub(in crate::app) struct EventBanks {
    graph: Arc<WwiseGraph>,
}

impl EventBanks {
    /// Every bank of the folder `packages`. Waits until they are read: workers
    /// only.
    pub(in crate::app) fn open(library: &MediaLibrary, packages: &Arc<Path>, language: Option<&str>) -> Result<Self, String> {
        let language: Option<Arc<str>> = language.map(Arc::from);
        let request = Arc::new(BankRequest { packages: packages.clone(), language: language.clone(), scope: BankScope::All, packs: None });
        let WwiseLibrary { packages, graph } = wait_for_banks(library, &request)?;
        // The packages fall back to another language's folder, whose recording
        // must not pass for the one that was asked for.
        if let Some(requested) = language {
            let opened = packages.language_dir.as_deref().and_then(Path::file_name).and_then(|name| name.to_str());
            if !opened.is_some_and(|opened| same_wwise_language(&requested, opened)) {
                return Err(format!("the requested Wwise language '{requested}' is not installed"));
            }
        }
        Ok(Self { graph })
    }

    /// The recordings `event` can play, in the order its containers list them,
    /// each once. For an event that takes its voice from outside it is
    /// `external`, if the event does play that.
    pub(in crate::app) fn recordings(&self, event: &str, event_id: u32, external: Option<&ExternalSourceBinding>) -> Result<Vec<PlannedMedia>, String> {
        match external {
            Some(voice) => Ok(vec![self.external_voice(event, event_id, voice)?]),
            None => self.event_recordings(event, event_id),
        }
    }

    fn event_recordings(&self, event: &str, event_id: u32) -> Result<Vec<PlannedMedia>, String> {
        let graph = &*self.graph;
        let (bank, found) = graph.event(event_id).ok_or_else(|| format!("event '{event}' not found in Wwise banks"))?;
        let plays = found.action_ids.iter().filter_map(|&action| {
            let (bank, action) = graph.find(action, Some(bank), HircObject::as_action)?;
            matches!(action.kind(), ActionKind::Play).then_some((bank, action.target_id))
        });
        // Depth first, in the order of the lists: the next one is last.
        let mut waiting: Vec<(u32, u32)> = plays.collect();
        waiting.reverse();
        let mut visited = HashSet::new();
        let mut taken = HashSet::new();
        let mut recordings = Vec::new();
        let mut last_error = None;
        while let Some((bank, node)) = waiting.pop() {
            if !visited.insert((bank, node)) {
                continue;
            }
            let Some((bank, object)) = graph.node_object(node, Some(bank)) else {
                continue;
            };
            let HircObject::Sound(sound) = object else {
                waiting.extend(object.children().unwrap_or_default().iter().rev().map(|&child| (bank, child)));
                continue;
            };
            match graph.media_location(bank, &sound.source) {
                Ok((location, media_bank)) => {
                    // A bank lists its recordings by source, a package by file.
                    let id = match location {
                        WemLocation::Embedded | WemLocation::External => sound.source.source_id,
                        WemLocation::Streamed | WemLocation::Prefetch => sound.source.file_id,
                    };
                    let storage = if location == WemLocation::Prefetch { WemLocation::Streamed } else { location };
                    if taken.insert((id, media_bank, storage)) {
                        recordings.push(self.recording(id, media_bank, location));
                    }
                }
                Err((_, detail)) => last_error = Some(detail),
            }
        }
        if recordings.is_empty() {
            return Err(last_error.unwrap_or_else(|| format!("event '{event}' plays no recording")));
        }
        Ok(recordings)
    }

    /// The voice line `voice`, once the event is seen to start it: posted to a
    /// runtime of its own, as a scene posts it.
    fn external_voice(&self, event: &str, event_id: u32, voice: &ExternalSourceBinding) -> Result<PlannedMedia, String> {
        let mut runtime = WwiseRuntime::new(WwiseConfig::default());
        let mut outputs = Vec::new();
        runtime.set_graph(self.graph.clone(), 0, &mut outputs);
        let emitter = OwnerId::default();
        runtime.set_switch(Some(emitter), wwise_short_id("player_type"), wwise_short_id("non_player"), 0, &mut outputs);
        let request = RequestId { world: emitter.world, serial: 1 };
        runtime.post_external(request, emitter, event_id, event, Some(voice.clone()), None, 0, &mut outputs);

        let is_voice = |output: WwiseOutput| {
            let WwiseOutput::Start(started) = output else { return false };
            matches!(&started.media.source, MediaSource::Wem { file_id, location: WemLocation::External, .. } if *file_id == voice.file_id)
        };
        // A custom event may schedule its Play action. Bound the work for an
        // audition of an event that keeps scheduling but never plays this voice.
        const MAX_DELAYED_STEPS: usize = 64;
        for step in 0..=MAX_DELAYED_STEPS {
            if outputs.drain(..).any(is_voice) {
                return Ok(self.recording(voice.file_id, None, WemLocation::External));
            }
            let Some(frame) = runtime.next_due().filter(|_| step < MAX_DELAYED_STEPS) else { break };
            runtime.advance(frame, &mut outputs);
        }
        let ended = runtime.reports().find(|report| report.playing == request).and_then(|report| {
            let reason = report.ended?;
            let detail = report.actions.last().map_or("", |action| action.detail.as_str());
            Some(format!(" ({reason:?}: {detail})"))
        });
        Err(format!("{event} did not start external voice {}.wem{}", voice.file_id, ended.unwrap_or_default()))
    }

    /// The whole of a file of the packages, past the end of its loop too.
    fn recording(&self, file_id: u32, bank: Option<u32>, location: WemLocation) -> PlannedMedia {
        let media = wem_media(&self.graph.packages, self.graph.language.as_deref(), file_id, bank, location, false);
        PlannedMedia { media: Arc::new(media), localized: None }
    }
}

fn wait_for_banks(library: &MediaLibrary, request: &Arc<BankRequest>) -> Result<WwiseLibrary, String> {
    loop {
        let (done, is_done) = std::sync::mpsc::channel();
        let wake: Wake = Arc::new(move || {
            let _ = done.send(());
        });
        match library.banks(request, Some(&wake)) {
            BanksState::Ready(banks) => return Ok(banks),
            BanksState::Failed(_, detail) => return Err(detail.to_string()),
            BanksState::Loading(_) => {
                // With this one gone the library alone holds the sender, so the
                // wait ends too when it drops the question.
                drop(wake);
                let _ = is_done.recv();
            }
        }
    }
}

/// Whether two names are the same Wwise language. The kits spell the default
/// English locale differently.
fn same_wwise_language(requested: &str, actual: &str) -> bool {
    let english = |name: &str| name.eq_ignore_ascii_case("english") || name.eq_ignore_ascii_case("english(us)");
    requested.eq_ignore_ascii_case(actual) || (english(requested) && english(actual))
}

/// The status line once a batch has run: `ok` of `total` items written, the
/// first error if any, and the `skipped` sounds left out before it started.
pub(in crate::app) fn extract_status_line(
    label: &str,
    ok: usize,
    total: usize,
    skipped: usize,
    first_err: Option<&str>,
) -> String {
    let skipped = match skipped {
        0 => String::new(),
        count => format!(", skipped {count} (unreadable)"),
    };
    match first_err {
        None => format!("extracted {ok}/{total}{skipped} \u{2014} {label}"),
        Some(err) => format!("extracted {ok}/{total}{skipped} \u{2014} {label} ({err})"),
    }
}

/// Turn a filesystem-unsafe permutation/pitch-range string-id into a clean file
/// stem (tool names permutations by filename, so keep it faithful but legal).
///
/// The engine's one rule for an untrusted name
/// ([`blam_tags::paths::safe_file_name`]): a name Windows reserves for a
/// device (`con`, `nul`, `com1`, ...) gets a leading underscore, since as a
/// file stem it names the device, so writing `nul.wav` there writes nowhere
/// and `con.wav` fails.
pub(in crate::app) fn sanitize_component(name: &str) -> String {
    blam_tags::paths::safe_file_name(name, "sound")
}

/// File stems for a batch written to one folder, each distinct. Two media of
/// one tag can share an authoring name, and the second would overwrite the
/// first, so a repeat gets `_2`, `_3`... Compared ignoring letter case, since
/// Windows does.
fn unique_stems(stems: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut used = HashSet::new();
    stems
        .into_iter()
        .map(|stem| {
            let mut candidate = stem.clone();
            let mut n = 2;
            while !used.insert(candidate.to_lowercase()) {
                candidate = format!("{stem}_{n}");
                n += 1;
            }
            candidate
        })
        .collect()
}

/// The reimport-layout base directory for a tag: `data[_<language>]\<tag path
/// minus extension>\`, in the kit's data folder for `language` (see
/// [`KitLayout::data_for_language`]); the tool exports and imports non-default
/// languages from `data_<language>\`. `abs_tag_path` is the loose `.sound` file,
/// which must be under the kit's tags folder.
pub(in crate::app) fn reimport_base_dir_lang(
    layout: &KitLayout,
    abs_tag_path: &Path,
    language: Option<&str>,
) -> Option<PathBuf> {
    let rel = abs_tag_path.strip_prefix(&layout.tags).ok()?;
    Some(
        layout
            .data_for_language(language)
            .join(rel.with_extension("")),
    )
}

/// Write interleaved 16-bit PCM as a canonical little-endian WAV, creating
/// parent directories. Channel count and sample rate are preserved verbatim so
/// a reimport sees the original geometry. Runs on a worker: PCM reads can block.
pub(in crate::app) fn write_wav_pcm16(
    path: &Path,
    samples: &Pcm,
    channels: u16,
    sample_rate: u32,
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let channels = channels.max(1);
    // The rate and channel count come from the tag, so a corrupt one must be
    // refused rather than wrap into a header that lies about the data. A WAV's
    // sizes are 32-bit, which also caps how much audio one file can hold.
    let invalid = |what: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, what.to_owned());
    let block_align = u32::from(channels) * 2;
    let block_align_u16 =
        u16::try_from(block_align).map_err(|_| invalid("too many channels for a WAV file"))?;
    let byte_rate = sample_rate
        .checked_mul(block_align)
        .ok_or_else(|| invalid("the sample rate is too high for a WAV file"))?;
    let data_len = samples
        .len()
        .checked_mul(2)
        .and_then(|bytes| u32::try_from(bytes).ok())
        .filter(|bytes| bytes.checked_add(36).is_some())
        .ok_or_else(|| invalid("too much audio for one WAV file"))?;
    let mut buf = Vec::with_capacity(44);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_len).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&channels.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&block_align_u16.to_le_bytes());
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_len.to_le_bytes());
    let mut writer = BufWriter::new(std::fs::File::create(path)?);
    writer.write_all(&buf)?;
    let channels = usize::from(channels);
    let chunk_samples = (128 * 1024 / size_of::<i16>() / channels) * channels;
    for start in (0..samples.len()).step_by(chunk_samples) {
        let end = start + chunk_samples.min(samples.len() - start);
        for sample in samples.try_read(start..end)?.iter() {
            writer.write_all(&sample.to_le_bytes())?;
        }
    }
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_audio::media::LibraryConfig;
    use blam_sim::sound::sound_media::MediaRef;

    /// A library that does its work in the call itself.
    fn library() -> MediaLibrary {
        MediaLibrary::new(LibraryConfig { workers: 0, ..Default::default() })
    }

    fn recording(out_path: PathBuf, media: MediaRef) -> ExtractItem {
        let planned = PlannedMedia { media: Arc::new(media), localized: Some(false) };
        ExtractItem { out_path, source: ExtractSource::Clip(ClipSource::Media(planned)) }
    }

    /// A recording whose bank is missing stops the batch before anything is
    /// written, one that needs no bank and comes first included.
    #[test]
    fn extraction_without_fmod_banks_is_cancelled_before_writing() {
        let root = crate::core::test_kits::unique_temp_dir("missing-extract-bank");
        let tone = MediaRef::synthetic("tone", 4, 1, 44_100, 440.0);
        let in_bank = MediaRef {
            source: MediaSource::Fmod {
                tags_root: Arc::from(root.join("tags")),
                subsound_id: Some(123),
                key: Arc::from("test"),
                language: None,
                allow_name_fallback: false,
                audition: true,
            },
            ..tone.clone()
        };
        let outputs = ["tone.wav", "test.wav"].map(|name| root.join("data").join(name));
        let [first, second] = outputs.clone();
        let items = vec![recording(first, tone), recording(second, in_bank)];
        let status = extract_batch(ExtractRequest { items, label: "test sound".to_owned(), ..Default::default() }, &library());
        assert!(status.is_error(), "{status:?}");
        assert!(status.text().starts_with("Extraction cancelled \u{2014} FMOD banks"), "{status:?}");
        assert!(outputs.iter().all(|output| !output.exists()));
        let _ = std::fs::remove_dir_all(root);
    }

    /// What can be written is, and the status line says what could not: an
    /// item without a recording by its reason, a whole sound that does not
    /// read as skipped.
    #[test]
    fn one_item_that_fails_does_not_keep_the_others_from_being_written() {
        let root = crate::core::test_kits::unique_temp_dir("extract-some");
        let output = root.join("a/tone.wav");
        let silent = ExtractItem { out_path: root.join("b.wav"), source: ExtractSource::Clip(nothing("no sample".to_owned())) };
        let unread = ExtractSound { sound: nothing("no source loaded".to_owned()), folder: ExtractFolder::Chosen(root.clone()) };
        let request = ExtractRequest {
            items: vec![silent, recording(output.clone(), MediaRef::synthetic("tone", 4, 1, 44_100, 440.0))],
            sounds: vec![unread],
            label: "some".to_owned(),
            skipped: 1,
        };
        let status = extract_batch(request, &library());
        assert_eq!(status, Status::warning("extracted 1/2, skipped 2 (unreadable) \u{2014} some (no sample)"));
        assert_eq!(std::fs::metadata(&output).map(|file| file.len()).ok(), Some(44 + 8));
        let _ = std::fs::remove_dir_all(root);
    }

    /// Another language's recording never goes where the requested one's file
    /// is expected; the default English has two spellings.
    #[test]
    fn only_the_spellings_of_english_stand_for_each_other() {
        assert!(same_wwise_language("english", "english(us)"));
        assert!(same_wwise_language("English(US)", "english"));
        assert!(same_wwise_language("German", "german"));
        assert!(!same_wwise_language("french(france)", "english(us)"));
        assert!(!same_wwise_language("english(uk)", "english(us)"));
    }

    /// Sounds a request left out because they would not read are counted on
    /// the status line, so "extracted 2/2" never hides a third that was
    /// skipped.
    #[test]
    fn a_request_with_skipped_sounds_says_so_on_its_status_line() {
        assert_eq!(
            extract_status_line("loop", 2, 2, 1, None),
            "extracted 2/2, skipped 1 (unreadable) \u{2014} loop"
        );
        assert_eq!(
            extract_status_line("loop", 1, 2, 1, Some("bad bank")),
            "extracted 1/2, skipped 1 (unreadable) \u{2014} loop (bad bank)"
        );
        assert_eq!(extract_status_line("loop", 2, 2, 0, None), "extracted 2/2 \u{2014} loop");
    }

    /// A batch never writes two files to one path: a repeated name, in any
    /// letter case, gets the next free number.
    #[test]
    fn repeated_extract_names_get_numbered_rather_than_overwritten() {
        let stems = unique_stems(["a", "b", "A", "a_2", "a"].map(str::to_owned));
        assert_eq!(stems, ["a", "b", "A_2", "a_2_2", "a_3"]);
    }

    #[test]
    fn a_corrupt_sample_rate_is_refused_rather_than_wrapped() {
        let path = std::env::temp_dir().join(format!("baboon_wav_overflow_{}.wav", std::process::id()));
        let pcm = Pcm::from(vec![0, 1]);
        let error = write_wav_pcm16(&path, &pcm, 2, u32::MAX).expect_err("byte rate overflows");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(!path.exists(), "nothing is written for a header that cannot be right");
    }

    #[test]
    fn wav_header_is_canonical_pcm16() {
        let dir = crate::core::test_kits::unique_temp_dir("wav-test");
        let path = dir.join("t.wav");
        let pcm = Pcm::from(vec![0, 1, -1, 32767]);
        write_wav_pcm16(&path, &pcm, 2, 44_100).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 1); // PCM
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 2); // channels
        assert_eq!(
            u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]),
            44_100
        );
        assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 16); // bits
        assert_eq!(&bytes[36..40], b"data");
        // 4 samples * 2 bytes = 8 bytes of data.
        assert_eq!(
            u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]),
            8
        );
        assert_eq!(bytes.len(), 44 + 8);
        assert_eq!(&bytes[44..], &[0, 0, 1, 0, 255, 255, 255, 127]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn wav_payload_preserves_order_across_reads_and_includes_trailing_samples() {
        let dir = crate::core::test_kits::unique_temp_dir("wav-chunks");
        let path = dir.join("t.wav");
        // Cross two read boundaries and leave an incomplete final frame.
        let samples: Vec<i16> = (0..131_075).map(|index| index as i16).collect();
        let pcm = Pcm::from(samples.clone());
        write_wav_pcm16(&path, &pcm, 3, 48_000).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes.len(), 44 + samples.len() * size_of::<i16>());
        for (index, (actual, expected)) in bytes[44..].as_chunks::<2>().0.iter().zip(samples).enumerate() {
            assert_eq!(actual, &expected.to_le_bytes(), "sample {index}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sanitize_strips_path_separators() {
        assert_eq!(sanitize_component("ambient/expl:1"), "ambient_expl_1");
        assert_eq!(sanitize_component("  "), "sound");
        assert_eq!(sanitize_component("plain_name"), "plain_name");
        // Device names Windows reserves, alone or before a dot, in any case.
        assert_eq!(sanitize_component("con"), "_con");
        assert_eq!(sanitize_component("NUL"), "_NUL");
        assert_eq!(sanitize_component("com1"), "_com1");
        assert_eq!(sanitize_component("lpt9.loop"), "_lpt9.loop");
        assert_eq!(sanitize_component("console"), "console");
        assert_eq!(sanitize_component("com10"), "com10");
    }

    #[test]
    fn extract_base_dir_mirrors_the_tag() {
        let layout = KitLayout::from_tags_folder(Path::new("/ek/tags")).unwrap();
        let tag = Path::new("/ek/tags/sound/weapons/rifle.sound");
        assert_eq!(
            reimport_base_dir_lang(&layout, tag, None).unwrap(),
            PathBuf::from("/ek/data/sound/weapons/rifle")
        );
        // A non-default language routes to `data_<lang>\`.
        assert_eq!(
            reimport_base_dir_lang(&layout, tag, Some("french")).unwrap(),
            PathBuf::from("/ek/data_french/sound/weapons/rifle")
        );
    }
}
