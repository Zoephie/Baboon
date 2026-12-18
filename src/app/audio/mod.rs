//! Sound-tag audition: decode-and-play across every game via rodio.
//!
//! Where a `.sound` tag's audio lives depends on the game, and the engine
//! (`blam_tags::audio`) turns each into interleaved PCM:
//! - **CE / H2** — inline in the tag (Ogg Vorbis; Opus / Xbox-ADPCM / PCM).
//! - **Halo 3 / Reach** — FMOD-Vorbis subsounds in `<game>/fmod/pc/*.fsb`
//!   (the tag carries only zeroed placeholder buffers).
//! - **Halo 4** — Wwise: the tag's event name resolves through
//!   `<game>/sound/pc/*.pck` to the media.
//!
//! This app-side layer owns the rodio output device, lazily-opened banks, a
//! decoded-PCM cache, and the pending action the sound-player UI queues (the UI
//! can't touch the output device directly). The Wwise index is large to build,
//! so it loads on a background thread to keep the UI responsive.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use blam_tags::audio::{DecodedPcm, SoundBanks, WwiseBanks, downmix_to_stereo};
use eframe::egui;
use rodio::cpal::traits::HostTrait;
use rodio::{DeviceTrait, OutputStream, OutputStreamHandle, Sink, Source};

use crate::app::kits::kit::KitId;

pub(in crate::app) mod scene;
mod waveform;
pub(super) use waveform::{Waveform, channel_labels};

use crate::app::export::sound_extract::{ExtractRequest, ExtractSource, extract_status_line, write_wav_pcm16};

use crate::app::shell::worker::spawn_worker;
use crate::app::status::Status;

/// Decode a tag-inline classic stream (CE/H2) to interleaved PCM. Shared by the
/// audition (`PlayInline`) and extraction paths.
pub(super) fn decode_inline(
    codec: InlineCodec,
    bytes: &[u8],
    channels: u16,
    sample_rate: u32,
) -> Result<DecodedPcm, String> {
    match codec {
        InlineCodec::OggVorbis => blam_tags::audio::decode_ogg_vorbis(bytes),
        InlineCodec::Opus => blam_tags::audio::decode_opus(bytes, channels),
        InlineCodec::XboxAdpcm => blam_tags::audio::decode_xbox_adpcm(bytes, channels, sample_rate),
        InlineCodec::Pcm { big_endian } => {
            blam_tags::audio::decode_pcm(bytes, channels, sample_rate, big_endian)
        }
    }
}

/// Decode a possibly-chunked H2 inline stream, its chunks delimited by the
/// `sound_permutation_chunk_block` file offsets. `chunk_offsets` empty or
/// single = one stream (CE, single-chunk H2).
///
/// An Opus entry's chunks are slices of one continuous stream, each ending in
/// a packet whose length is stored negated: the encoder's state carries across
/// them, so they are decoded as one. A fresh decoder per chunk clicked at every
/// boundary, every 65,520 samples (issue #96): over the H2 kit's 715 chunked
/// entries, all Opus, one decoder throughout removed all 2,834 of those clicks
/// and added none. Other codecs are decoded chunk by chunk and concatenated;
/// the kit has no chunked entry in them to say otherwise.
pub(super) fn decode_inline_chunked(
    codec: InlineCodec,
    bytes: &[u8],
    chunk_offsets: &[usize],
    channels: u16,
    sample_rate: u32,
) -> Result<SoundDecode, String> {
    if chunk_offsets.len() <= 1 || matches!(codec, InlineCodec::Opus) {
        return decode_inline(codec, bytes, channels, sample_rate).map(SoundDecode::from);
    }
    let mut bounds: Vec<usize> = chunk_offsets.iter().map(|&o| o.min(bytes.len())).collect();
    bounds.push(bytes.len());
    let mut acc: Option<DecodedPcm> = None;
    let mut first_error: Option<String> = None;
    let mut skipped_chunks = 0;
    for w in bounds.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a >= b {
            continue;
        }
        // A bad chunk is skipped; the rest still decode. Its error is kept
        // in case none do, so the reason is not lost.
        match decode_inline(codec, &bytes[a..b], channels, sample_rate) {
            Ok(pcm) => match &mut acc {
                None => acc = Some(pcm),
                Some(x) => x.samples.extend_from_slice(&pcm.samples),
            },
            Err(error) => {
                skipped_chunks += 1;
                first_error.get_or_insert(error);
            }
        }
    }
    acc.map(|pcm| SoundDecode { pcm, skipped_chunks }).ok_or_else(|| match first_error {
        Some(error) => format!("no decodable chunks: {error}"),
        None => "no decodable chunks".to_owned(),
    })
}

/// A decoded sound, and how many of its chunks could not be decoded and were
/// left out. A partly decoded sound used to play with no word that any of it
/// was missing.
pub(super) struct SoundDecode {
    pub(super) pcm: DecodedPcm,
    pub(super) skipped_chunks: usize,
}

impl From<DecodedPcm> for SoundDecode {
    fn from(pcm: DecodedPcm) -> Self {
        Self { pcm, skipped_chunks: 0 }
    }
}

/// What the status line adds for a sound some of whose chunks were skipped.
fn skipped_chunks_note(skipped_chunks: usize) -> Option<String> {
    (skipped_chunks > 0).then(|| match skipped_chunks {
        1 => "1 chunk could not be decoded and was skipped".to_owned(),
        n => format!("{n} chunks could not be decoded and were skipped"),
    })
}

/// A codec for tag-inline audio (classic CE/H2). Ogg Vorbis is self-describing;
/// Opus/Xbox-ADPCM need the channel count (and ADPCM the sample rate) supplied
/// from the tag, since their raw streams don't carry it.
#[derive(Clone, Copy, Debug, Hash)]
pub(super) enum InlineCodec {
    OggVorbis,
    Opus,
    XboxAdpcm,
    /// Uncompressed interleaved 16-bit PCM (H2 "none" compression).
    Pcm {
        big_endian: bool,
    },
}

/// An audition action queued by the sound-player UI, drained each frame by
/// [`AudioState::process`].
#[derive(Clone)]
pub(super) enum SoundAction {
    /// Play an FMOD bank subsound (Halo 3+, audio paged out to
    /// `<game>/fmod/pc/*.fsb`). `id` is the engine's `fmod bank subsound id
    /// hash` (preferred, collision-free); `key` is the permutation leaf name
    /// (legacy fallback for banks without a `.fsb.info` manifest).
    Play {
        id: Option<u32>,
        key: String,
        label: String,
        /// The editing-kit tags root that owns the tag which queued playback.
        /// This must travel with the action: the globally active kit can change
        /// while a pane from another kit remains open.
        tags_root: Option<PathBuf>,
    },
    /// Play encoded audio stored *inline* in the tag (classic Halo CE/H2).
    /// `chunk_offsets` are H2 per-chunk byte offsets into `bytes`: Opus chunks
    /// are one stream, other codecs are decoded per chunk and joined; empty =
    /// one stream (CE).
    PlayInline {
        bytes: Vec<u8>,
        /// The decoder, or the error to report for a compression with none.
        codec: Result<InlineCodec, String>,
        channels: u16,
        sample_rate: u32,
        chunk_offsets: Vec<usize>,
        label: String,
    },
    /// Play a Wwise event by name (Halo 4). The audio lives in
    /// `<game>/sound/pc/*.pck`; the tag only carries the event name.
    PlayEvent {
        event_name: String,
        label: String,
        tags_root: Option<PathBuf>,
    },
    /// Play one Campaign Evolved Wwise media file. Unlike Halo 4 the tag names
    /// no event, so the media is resolved up front by walking package imports
    /// (see [`crate::core::source::ce_audio`]) and the already-resolved entry is
    /// handed here. `paks_root` is the source's `Paks` directory, which holds
    /// the legacy `.pak` containers the media is staged in.
    PlayCeMedia {
        paks_root: std::path::PathBuf,
        media: Box<crate::core::source::ce_audio::CeSoundMedia>,
        label: String,
    },
    /// Set the playback volume (linear amplitude, `0..=VOLUME_LIMIT`). Applies
    /// to every live voice immediately and to all subsequent plays.
    SetVolume(f32),
    /// Select the localized language (`None` = default) for bank/pck resolution.
    /// Re-opens the banks on the next play/extract.
    SetLanguage(Option<String>),
    /// Stop and rewind the sound.
    Stop,
    /// Pause the sound if it is playing, else play it from where it is (from
    /// the start once it has ended).
    TogglePause,
    /// Move the playhead to this many seconds in. Playing continues from
    /// there, which is what makes dragging the playhead scrub.
    Seek(f64),
    /// Loop the sound (and every sound played after) or not.
    SetLooping(bool),
    /// Play at this multiple of the recorded rate, `0..=SPEED_LIMIT`: the sound
    /// playing now and every one after. Pitch moves with it.
    SetSpeed(f32),
    /// Play only `start..end` seconds of the requesting tab's clip, or all of
    /// it. Remembered for the tab and clip, so it holds for a voice that
    /// starts later.
    SetRegion(Option<(f64, f64)>),
}

/// The tag tab a sound was started from. Playback carries on while another
/// tab has focus, under the mini player, and is disposed of when its tab
/// closes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct SoundOwner {
    pub(super) kit: KitId,
    pub(super) key: String,
}

/// A queued sound-player action and the tab that queued it (`None` for a view
/// with no tab of its own, whose sound nothing pauses or disposes of).
pub(super) struct SoundRequest {
    pub(super) owner: Option<SoundOwner>,
    /// Which of the tab's clips a play is for (a permutation, an event), so
    /// the player knows whether the clip it has selected is the one loaded.
    pub(super) clip: Option<String>,
    /// Decode the clip for its waveform without playing it.
    pub(super) preview: bool,
    pub(super) action: SoundAction,
}

/// A tab's selected clip decoded ahead of playing, so its player can show
/// the waveform before anything plays. Kept apart from the voice: previewing
/// never unloads another tab's sound.
#[derive(Clone)]
pub(in crate::app) struct Preview {
    pub(in crate::app) clip: String,
    pub(in crate::app) state: PreviewState,
}

#[derive(Clone)]
pub(in crate::app) enum PreviewState {
    Pending,
    Ready(Arc<Waveform>),
    /// Why there is no waveform: the reason a play would have reported.
    Failed(String),
}

impl From<SoundAction> for SoundRequest {
    /// An action from no tab.
    fn from(action: SoundAction) -> Self {
        Self {
            owner: None,
            clip: None,
            preview: false,
            action,
        }
    }
}

/// Where a pane queues its sound-player actions: each one is stamped with the
/// pane's tab, so the player never has to pass it along.
pub(in crate::app) struct SoundRequests<'a> {
    queue: &'a mut VecDeque<SoundRequest>,
    owner: Option<SoundOwner>,
}

impl<'a> SoundRequests<'a> {
    pub(in crate::app) fn new(
        queue: &'a mut VecDeque<SoundRequest>,
        owner: Option<SoundOwner>,
    ) -> Self {
        Self { queue, owner }
    }

    pub(in crate::app) fn push_back(&mut self, action: SoundAction) {
        self.push(action, None, false);
    }

    /// Whether a play for `clip` from this tab is already queued.
    pub(in crate::app) fn queued_clip(&self, clip: &str) -> bool {
        self.queue.iter().any(|request| {
            !request.preview && request.owner == self.owner && request.clip.as_deref() == Some(clip)
        })
    }

    /// Queue a play for one of the tab's clips.
    pub(in crate::app) fn play_clip(&mut self, action: SoundAction, clip: String) {
        self.push(action, Some(clip), false);
    }

    /// Queue an action about one of the tab's clips (its region) without
    /// playing it.
    pub(in crate::app) fn push_for_clip(&mut self, action: SoundAction, clip: String) {
        self.push(action, Some(clip), false);
    }

    /// Queue a decode of one of the tab's clips for its waveform alone.
    pub(in crate::app) fn preview_clip(&mut self, action: SoundAction, clip: String) {
        self.push(action, Some(clip), true);
    }

    /// Queue `action` from this tab, about `clip` if it names one.
    fn push(&mut self, action: SoundAction, clip: Option<String>, preview: bool) {
        self.queue.push_back(SoundRequest {
            owner: self.owner.clone(),
            clip,
            preview,
            action,
        });
    }
}

/// What the player shows of the sound its tab owns.
#[derive(Clone)]
pub(in crate::app) struct PlaybackView {
    /// Shared with the voice, so the view the sound panes take every frame
    /// copies no text.
    pub(in crate::app) label: Arc<str>,
    /// The clip it was played as, if the player named one.
    pub(in crate::app) clip: Option<Arc<str>>,
    pub(in crate::app) position: f64,
    pub(in crate::app) duration: f64,
    pub(in crate::app) playing: bool,
    pub(in crate::app) looping: bool,
    /// The sound as decoded — every channel, before any fold to stereo — and
    /// its summaries, for the waveform.
    pub(in crate::app) waveform: Arc<Waveform>,
}

impl std::fmt::Debug for PlaybackView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaybackView")
            .field("label", &self.label)
            .field("clip", &self.clip)
            .field("position", &self.position)
            .field("duration", &self.duration)
            .field("playing", &self.playing)
            .field("looping", &self.looping)
            .finish_non_exhaustive()
    }
}

/// Linear playback volume (amplitude multiplier). Wrapped so [`AudioState`] can
/// keep `#[derive(Default)]` while defaulting to full volume, not silence.
#[derive(Clone, Copy)]
pub(super) struct Volume(f32);

impl Default for Volume {
    fn default() -> Self {
        Self(1.0)
    }
}

/// The label a play action shows.
fn action_label(action: &SoundAction) -> Option<String> {
    match action {
        SoundAction::Play { label, .. }
        | SoundAction::PlayInline { label, .. }
        | SoundAction::PlayEvent { label, .. }
        | SoundAction::PlayCeMedia { label, .. } => Some(label.clone()),
        _ => None,
    }
}

/// A fingerprint of the audio a play action carries in itself (a tag's
/// inline audio), so a preview decoded from other bytes is not played in its
/// place. `None` for audio the action only names.
fn content_stamp(action: &SoundAction) -> Option<u64> {
    use std::hash::Hasher;
    let SoundAction::PlayInline {
        bytes,
        codec,
        channels,
        sample_rate,
        chunk_offsets,
        ..
    } = action
    else {
        return None;
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    codec.hash(&mut hasher);
    channels.hash(&mut hasher);
    sample_rate.hash(&mut hasher);
    chunk_offsets.hash(&mut hasher);
    Some(hasher.finish())
}

/// Which loaded banks a play action's audio comes from, if it only names it
/// there: FMOD's (0) or Wwise's (1).
fn bank_source(action: &SoundAction) -> Option<u8> {
    match action {
        SoundAction::Play { .. } => Some(0),
        SoundAction::PlayEvent { .. } => Some(1),
        _ => None,
    }
}

/// Where Play starts: the playhead while it is inside `region` (frames,
/// `start..end`), else the region's start.
fn play_from(position: u64, (start, end): (u64, u64)) -> u64 {
    if (start..end).contains(&position) {
        position
    } else {
        start
    }
}

/// Playback speed, as a multiple of the recorded rate. Wrapped, like
/// [`Volume`], so [`AudioState`] can derive `Default` while starting at 1×.
#[derive(Clone, Copy)]
pub(super) struct Speed(f32);

impl Default for Speed {
    fn default() -> Self {
        Self(1.0)
    }
}

/// The rodio output device.
struct Engine {
    handle: OutputStreamHandle,
    _stream: OutputStream,
    /// The name of the system default output device when this was opened,
    /// so a change of default is seen and the stream reopened on it.
    default_device: Option<String>,
    /// The stream's channel count: the device's default output config,
    /// which `OutputStream::try_from_device` opens the stream with. Scene
    /// sound renders in the layout it picks (stereo, quad, 5.1 or 7.1;
    /// research `device-output.md` #8); a sound played through a `Sink` is
    /// converted by rodio as before.
    channels: u16,
}

/// The channel count of the stream `OutputStream::try_from_device` opens on
/// `device` (its default output config); stereo when the config cannot be
/// read.
fn stream_channels(device: &rodio::Device) -> u16 {
    device
        .default_output_config()
        .map(|config| config.channels())
        .unwrap_or(2)
}

impl Engine {
    /// Open the system default output device — any other that works, if it
    /// does not, or if the host names no default. The devices are walked
    /// here rather than through `OutputStream::try_default`, which gives up
    /// when there is no default and retries a default that just failed.
    /// The error is the last device's, for the status line.
    fn open(default: Option<&rodio::Device>, default_device: Option<&str>) -> Result<Self, String> {
        let engine = |(stream, handle), channels| Self {
            handle,
            _stream: stream,
            default_device: default_device.map(str::to_owned),
            channels,
        };
        let mut last_error = None;
        if let Some(device) = default {
            match OutputStream::try_from_device(device) {
                Ok(opened) => return Ok(engine(opened, stream_channels(device))),
                Err(error) => last_error = Some(error.to_string()),
            }
        }
        let devices = rodio::cpal::default_host()
            .output_devices()
            .map_err(|error| format!("no audio output device: {error}"))?;
        for device in devices {
            // The default has been tried above.
            if default.is_some() && default_device.is_some() && device.name().ok().as_deref() == default_device {
                continue;
            }
            match OutputStream::try_from_device(&device) {
                Ok(opened) => return Ok(engine(opened, stream_channels(&device))),
                Err(error) => last_error = Some(error.to_string()),
            }
        }
        Err(match last_error {
            Some(error) => format!("no audio output device: {error}"),
            None => "no audio output device".to_owned(),
        })
    }
}

/// The play position a voice's source and the UI share. The source is the
/// only writer of `frame` while it plays; a seek is handed to it through
/// `seek` (and shown at once through `frame`).
struct PlaybackShared {
    /// The next frame the source will play.
    frame: AtomicU64,
    /// A frame to jump to, or `NO_SEEK`.
    seek: AtomicU64,
    looping: AtomicBool,
    /// The region played, `region_start..region_end` in frames; the whole
    /// sound while `region_end` is `NO_REGION`.
    region_start: AtomicU64,
    region_end: AtomicU64,
    /// Frames of the sound played per output frame, as `f32` bits: 1 plays
    /// it as recorded, 2 twice as fast (and an octave up), 0 holds still.
    speed: AtomicU32,
}

/// The speed slider's range, as a multiple of the recorded rate. A value
/// typed into its box may go past it, up to [`SPEED_LIMIT`].
pub(super) const SPEED_SLIDER_MAX: f32 = 5.0;
/// The fastest a sound plays, however it was asked for.
pub(super) const SPEED_LIMIT: f32 = 10.0;
/// The volume slider's range, as a linear amplitude; a typed value may go
/// past it (amplifying, and clipping where it peaks) up to [`VOLUME_LIMIT`].
pub(super) const VOLUME_SLIDER_MAX: f32 = 1.0;
/// The loudest a sound plays, however it was asked for.
pub(super) const VOLUME_LIMIT: f32 = 10.0;

const NO_REGION: u64 = u64::MAX;

impl PlaybackShared {
    fn new(looping: bool, speed: f32) -> Self {
        Self {
            frame: AtomicU64::new(0),
            seek: AtomicU64::new(NO_SEEK),
            looping: AtomicBool::new(looping),
            region_start: AtomicU64::new(0),
            region_end: AtomicU64::new(NO_REGION),
            speed: AtomicU32::new(speed.to_bits()),
        }
    }

    fn speed(&self) -> f32 {
        f32::from_bits(self.speed.load(Ordering::Relaxed))
    }

    /// The frames played, `start..end`, within a sound of `frames` frames.
    fn region(&self, frames: u64) -> (u64, u64) {
        let end = self.region_end.load(Ordering::Relaxed);
        if end == NO_REGION {
            return (0, frames);
        }
        let end = end.min(frames);
        (self.region_start.load(Ordering::Relaxed).min(end), end)
    }
}

const NO_SEEK: u64 = u64::MAX;

/// A decoded sound played straight out of the shared buffer — no copy per
/// play — reading and advancing [`PlaybackShared`] so the UI sees where it is
/// and can move it.
struct PcmSource {
    pcm: Arc<DecodedPcm>,
    shared: Arc<PlaybackShared>,
    channels: u16,
    frames: u64,
    /// Where in the sound the next output frame is read, in frames: whole
    /// at 1× speed, fractional otherwise.
    cursor: f64,
    /// The output frame being emitted, one channel at a time.
    out: Vec<i16>,
    channel: u16,
}

impl PcmSource {
    fn new(pcm: Arc<DecodedPcm>, shared: Arc<PlaybackShared>, start: u64) -> Self {
        let channels = pcm.channels;
        Self {
            frames: pcm.frame_count() as u64,
            pcm,
            shared,
            channels,
            cursor: start as f64,
            out: vec![0; channels as usize],
            channel: 0,
        }
    }

    /// Channel `channel` at `cursor`, between its two nearest frames (the
    /// sample itself on a whole frame). `end` bounds the frame interpolated
    /// towards, so a region does not blend in what follows it.
    fn sample_at(&self, channel: usize, end: u64) -> i16 {
        let channels = self.channels as usize;
        let frame = self.cursor.floor() as u64;
        let at = |frame: u64| f32::from(self.pcm.samples[frame as usize * channels + channel]);
        let fraction = (self.cursor - frame as f64) as f32;
        if fraction == 0.0 {
            return at(frame) as i16;
        }
        let next = (frame + 1).min(end.saturating_sub(1)).max(frame);
        (at(frame) + (at(next) - at(frame)) * fraction).round() as i16
    }
}

impl Iterator for PcmSource {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        if self.channel == 0 {
            let seek = self.shared.seek.swap(NO_SEEK, Ordering::Relaxed);
            if seek != NO_SEEK {
                self.cursor = seek.min(self.frames) as f64;
            }
            // The end of the region (or of the sound): wrap to its start when
            // looping, else stop there.
            let (start, end) = self.shared.region(self.frames);
            if self.cursor.floor() as u64 >= end {
                if !self.shared.looping.load(Ordering::Relaxed) || end <= start {
                    self.shared.frame.store(end, Ordering::Relaxed);
                    return None;
                }
                self.cursor = start as f64;
            }
            // At 0× the playhead holds still, silently.
            let speed = self.shared.speed();
            for channel in 0..self.channels as usize {
                self.out[channel] = if speed > 0.0 {
                    self.sample_at(channel, end)
                } else {
                    0
                };
            }
        }
        let sample = self.out[self.channel as usize];
        self.channel += 1;
        // The frame is played once its last channel is out.
        if self.channel == self.channels {
            self.channel = 0;
            self.cursor += f64::from(self.shared.speed().max(0.0));
            self.shared
                .frame
                .store(self.cursor.floor() as u64, Ordering::Relaxed);
        }
        Some(sample)
    }
}

impl Source for PcmSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn sample_rate(&self) -> u32 {
        self.pcm.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// The one sound loaded for playing: what it is, whose it is, and — while it
/// plays or sits paused — its output sink. It outlives its sink, so a sound
/// that has finished can be played again or sought from where it stands.
struct Voice {
    owner: Option<SoundOwner>,
    clip: Option<Arc<str>>,
    label: Arc<str>,
    /// The sound as decoded, with its summaries.
    waveform: Arc<Waveform>,
    /// The audio as played: at most stereo, so the output device takes it.
    pcm: Arc<DecodedPcm>,
    shared: Arc<PlaybackShared>,
    sink: Option<Sink>,
}

impl Voice {
    fn new(
        waveform: Arc<Waveform>,
        label: String,
        owner: Option<SoundOwner>,
        clip: Option<String>,
        looping: bool,
        speed: f32,
    ) -> Self {
        // Fold >2 channels down to stereo for the output device.
        let decoded = waveform.pcm();
        let pcm = if decoded.channels > 2 {
            Arc::new(DecodedPcm {
                samples: downmix_to_stereo(&decoded.samples, decoded.channels as usize),
                channels: 2,
                sample_rate: decoded.sample_rate,
            })
        } else {
            decoded.clone()
        };
        Self {
            owner,
            clip: clip.map(Arc::from),
            label: Arc::from(label),
            waveform,
            pcm,
            shared: Arc::new(PlaybackShared::new(looping, speed)),
            sink: None,
        }
    }

    fn frames(&self) -> u64 {
        self.pcm.frame_count() as u64
    }

    fn position(&self) -> u64 {
        self.shared.frame.load(Ordering::Relaxed).min(self.frames())
    }

    fn is_playing(&self) -> bool {
        self.sink
            .as_ref()
            .is_some_and(|sink| !sink.empty() && !sink.is_paused())
    }

    /// Why this sound cannot be played at all, if it cannot. A zero sample
    /// rate would trip an assertion inside rodio's rate converter.
    fn unplayable(&self) -> Option<&'static str> {
        if self.pcm.channels == 0 || self.frames() == 0 {
            Some("nothing to play: the sound has no audio")
        } else if self.pcm.sample_rate == 0 {
            Some("nothing to play: the sound has no sample rate")
        } else {
            None
        }
    }

    /// Play from where the playhead is — from the start once it has reached
    /// the end — on a new sink if the last one has run dry. The error says
    /// why nothing plays, for the status line: a caution for a sound with
    /// nothing to play, an error for a sink that would not open.
    fn play(&mut self, engine: &Engine, volume: f32) -> Result<(), Status> {
        // From the playhead while it is inside the region (the whole sound
        // when there is none), else from the region's start.
        let position = self.position();
        let start = play_from(position, self.shared.region(self.frames()));
        if let Some(sink) = self.sink.as_ref().filter(|sink| !sink.empty()) {
            if start != position {
                self.seek(start);
            }
            sink.play();
            return Ok(());
        }
        if let Some(reason) = self.unplayable() {
            return Err(Status::warning(reason));
        }
        self.shared.seek.store(NO_SEEK, Ordering::Relaxed);
        self.shared.frame.store(start, Ordering::Relaxed);
        let sink = Sink::try_new(&engine.handle)
            .map_err(|error| Status::error(format!("could not start playback: {error}")))?;
        sink.set_volume(volume);
        sink.append(PcmSource::new(self.pcm.clone(), self.shared.clone(), start));
        self.sink = Some(sink);
        Ok(())
    }

    fn pause(&self) {
        if let Some(sink) = &self.sink {
            sink.pause();
        }
    }

    /// Move the playhead. A playing sound carries on from there; a paused or
    /// finished one waits there.
    fn seek(&self, frame: u64) {
        let frame = frame.min(self.frames());
        self.shared.frame.store(frame, Ordering::Relaxed);
        if self.sink.as_ref().is_some_and(|sink| !sink.empty()) {
            self.shared.seek.store(frame, Ordering::Relaxed);
        }
    }

    /// Let go of the sink, keeping the playhead, so the output stream it
    /// plays on can close. The next play starts a sink where it stood.
    fn detach(&mut self) {
        self.sink = None;
        self.shared.seek.store(NO_SEEK, Ordering::Relaxed);
    }

    /// Stop and rewind.
    fn stop(&mut self) {
        if let Some(sink) = self.sink.take() {
            sink.stop();
        }
        self.shared.seek.store(NO_SEEK, Ordering::Relaxed);
        self.shared.frame.store(0, Ordering::Relaxed);
    }

    /// Play only `start..end` seconds (all of it for `None`).
    fn set_region(&self, region: Option<(f64, f64)>) {
        let rate = f64::from(self.pcm.sample_rate.max(1));
        match region {
            Some((start, end)) => {
                let (start, end) = (start.min(end).max(0.0), start.max(end).max(0.0));
                self.shared
                    .region_start
                    .store((start * rate) as u64, Ordering::Relaxed);
                self.shared
                    .region_end
                    .store((end * rate).ceil() as u64, Ordering::Relaxed);
            }
            None => self.shared.region_end.store(NO_REGION, Ordering::Relaxed),
        }
    }

    #[cfg(test)]
    fn region(&self) -> Option<(f64, f64)> {
        if self.shared.region_end.load(Ordering::Relaxed) == NO_REGION {
            return None;
        }
        let rate = f64::from(self.pcm.sample_rate.max(1));
        let (start, end) = self.shared.region(self.frames());
        Some((start as f64 / rate, end as f64 / rate))
    }

    fn view(&self) -> PlaybackView {
        let rate = self.pcm.sample_rate.max(1) as f64;
        PlaybackView {
            label: self.label.clone(),
            clip: self.clip.clone(),
            position: self.position() as f64 / rate,
            duration: self.frames() as f64 / rate,
            playing: self.is_playing(),
            looping: self.shared.looping.load(Ordering::Relaxed),
            waveform: self.waveform.clone(),
        }
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.stop();
    }
}

/// App-owned audio state. Everything is lazy: the output device opens on the
/// first play, the banks open on the first resolve for a given source.
#[derive(Default)]
pub(super) struct AudioState {
    /// The sound loaded for playing. Declared before `engine` so its sink is
    /// dropped before the output stream.
    voice: Option<Voice>,
    /// Whether sounds loop; carried from one voice to the next.
    looping: bool,
    /// How fast sounds play; carried from one voice to the next.
    speed: Speed,
    /// The tab the action being processed came from, and the clip it names.
    request_owner: Option<SoundOwner>,
    request_clip: Option<String>,
    /// Whether the action being processed is a preview.
    request_preview: bool,
    /// Whether processing a preview started a decode for it.
    preview_spawned: bool,
    /// Each tab's preview of its selected clip.
    previews: HashMap<SoundOwner, Preview>,
    /// What each tab's preview was decoded from: the audio the action carries
    /// itself (see [`content_stamp`]), or the generation of the banks it
    /// names. A clip id names a permutation or an event, not its audio, so a
    /// tag reloaded with new audio, or banks rebuilt, keeps it.
    preview_stamps: HashMap<SoundOwner, u64>,
    /// Each tab's region, in seconds, and the clip it is on.
    regions: HashMap<SoundOwner, (String, (f64, f64))>,
    /// The tab the newest decode was started for, so closing it cancels the
    /// decode as well as the sound.
    decode_owner: Option<SoundOwner>,
    /// Scene sound (the unified sound engine's playback, `scene`): its one
    /// source plays on `engine`'s stream, apart from the audition's voice.
    scene: scene::SceneAudio,
    engine: Option<Engine>,
    /// Counts the output streams opened, so the scene source is played again
    /// on each new one.
    engine_generation: u64,
    /// Open an output device. Tests play to nothing unless they ask for
    /// one, and those that do run on `tests::on_the_audio_thread`.
    #[cfg(test)]
    output: bool,
    banks: Option<Arc<SoundBanks>>,
    /// Why the last attempt to open the FMOD bank set failed, so the player
    /// reports the actual path or format problem. A failed set is not cached:
    /// every play tries to open it again.
    banks_error: Option<String>,
    /// Bumped whenever `banks` is reopened, so a decode that finishes for the
    /// old banks is not cached under indices into the new ones.
    banks_generation: u64,
    banks_root: Option<PathBuf>,
    /// The language the currently-open FMOD banks were opened for (so a language
    /// change re-opens them). `Some(None)` = the default/primary set.
    banks_lang: Option<Option<String>>,
    /// Every FMOD bank set opened so far, by tags root and language. Opening
    /// one reads each bank's header, names and `.fsb.info`; with one slot, an
    /// H3 tab and a Reach tab played in turn reopened their banks every time.
    bank_sets: HashMap<(PathBuf, Option<String>), Arc<SoundBanks>>,
    /// The FMOD bank set being opened on a worker: opening reads every bank's
    /// header and names, 34 ms for H3's on the first play, on the UI thread.
    fmod_loading: Option<FmodLoad>,
    /// The last FMOD open that failed, and why, for the play (or preview)
    /// that waited on it to report; the next play tries again.
    fmod_failed: Option<((PathBuf, Option<String>), String)>,
    /// A play waiting on its FMOD banks' open.
    fmod_deferred: Option<DeferredFmodPlay>,
    cache: PcmCache<(usize, usize)>,
    /// Lazily-opened Wwise packages (Halo 4) + a decoded-event cache. The index
    /// is built on a background thread (`wwise_loading`), since it reads every
    /// bank; `wwise_root` marks which source it belongs to. `None` (with
    /// `wwise_root`) after a load that failed; see `wwise_failed`.
    wwise: Option<Arc<WwiseBanks>>,
    /// Bumped whenever `wwise` changes; see `banks_generation`.
    wwise_generation: u64,
    /// The bank generations the clip players last forgot their "nothing to
    /// preview" clips at; see [`AudioState::banks_changed_for_players`].
    players_saw_banks: (u64, u64),
    wwise_root: Option<PathBuf>,
    /// The dialogue language the current Wwise index was built for.
    wwise_lang: Option<String>,
    /// The in-flight background index build.
    wwise_loading: Option<WwiseLoad>,
    /// The last index build that failed, so a preview reports why instead of
    /// starting the same doomed build again on every repaint. A play still
    /// tries again, in case the files were put back.
    wwise_failed: Option<WwiseFailure>,
    /// An event queued to play as soon as its banks' load finishes.
    wwise_deferred: Option<DeferredEvent>,
    /// Whether the preview being processed is a Wwise event waiting on a
    /// bank load, so it is asked for again once the load lands rather than
    /// recorded as failed.
    preview_waits_on_banks: bool,
    event_cache: PcmCache<String>,
    /// Campaign Evolved's legacy `.pak` set, opened on first playback. CE media
    /// is not in IoStore, so this is a separate store from `wwise` above.
    /// `pub(super)` because binding resolution also needs it: an event whose
    /// media lives inside a SoundBank is only readable through the pak set.
    ///
    /// Shared with the decode workers, which hold the lock only to fetch a
    /// media file's bytes and decode after releasing it.
    pub(super) ce_media: Arc<Mutex<crate::core::source::ce_audio::CeMediaStore>>,
    /// Current playback volume (linear, `0.0..=VOLUME_LIMIT`). Held here so it survives
    /// before the engine is lazily created and seeds it on first play.
    volume: Volume,
    /// Selected localized language (`None` = default/primary), applied when
    /// opening FMOD/Wwise banks so audition + extraction use that language.
    /// `pub(super)` for a field-disjoint borrow at `FieldEditContext` build sites.
    pub(super) language: Option<String>,
    /// Set by the sound-player UI; drained by [`AudioState::process`].
    pub(super) pending: VecDeque<SoundRequest>,
    /// Last user-facing status line (bank/resolve/playback result). The
    /// player shows an error on a line of its own.
    pub(super) status: Option<Status>,
    /// The tab whose action produced `status`; `None` for one no tab did.
    /// Only that tab's player shows it, so a failure in one kit does not
    /// read as another's.
    status_owner: Option<SoundOwner>,
    /// Decodes and extraction batches running on workers report back here.
    jobs: AudioJobs,
    /// The playback most recently asked for. A decode finishing for an older
    /// one is cached but not played: the user has moved on, or pressed Stop.
    play_request: u64,
}

/// An in-flight background build of the Wwise index.
struct WwiseLoad {
    root: PathBuf,
    language: Option<String>,
    /// Delivers the opened banks, or why they could not be opened (a panic's
    /// text included).
    rx: Receiver<Result<WwiseBanks, String>>,
}

/// An FMOD bank set being opened on a worker, for a tags root and language.
struct FmodLoad {
    key: (PathBuf, Option<String>),
    rx: Receiver<Result<SoundBanks, String>>,
}

/// An FMOD play waiting on its banks' open.
struct DeferredFmodPlay {
    id: Option<u32>,
    key: String,
    label: String,
    owner: Option<SoundOwner>,
    clip: Option<String>,
    root: PathBuf,
}

/// A Wwise index build that failed, and why.
struct WwiseFailure {
    root: PathBuf,
    language: Option<String>,
    error: String,
}

/// A Wwise event waiting on its banks' load to play.
#[derive(Clone)]
struct DeferredEvent {
    event_name: String,
    label: String,
    owner: Option<SoundOwner>,
    clip: Option<String>,
    /// The tags root whose banks it plays from. A load that lands for
    /// another root is not its banks.
    root: PathBuf,
}

/// Decoded audio kept for replay, bounded by size. Once over the budget the
/// least recently played entries go first.
struct PcmCache<K> {
    map: HashMap<K, Arc<Waveform>>,
    order: VecDeque<K>,
    bytes: usize,
    budget: usize,
}

/// Per cache. A minute of 48 kHz stereo is ~11 MiB of samples.
const PCM_CACHE_BUDGET: usize = 128 << 20;

impl<K> Default for PcmCache<K> {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
            budget: PCM_CACHE_BUDGET,
        }
    }
}

impl<K: Hash + Eq + Clone> PcmCache<K> {
    fn get(&mut self, key: &K) -> Option<Arc<Waveform>> {
        let pcm = self.map.get(key)?.clone();
        if let Some(position) = self.order.iter().position(|entry| entry == key)
            && let Some(entry) = self.order.remove(position)
        {
            self.order.push_back(entry);
        }
        Some(pcm)
    }

    fn insert(&mut self, key: K, waveform: &Arc<Waveform>) {
        if let Some(old) = self.map.insert(key.clone(), waveform.clone()) {
            self.bytes -= old.bytes();
            self.order.retain(|entry| entry != &key);
        }
        self.bytes += waveform.bytes();
        self.order.push_back(key);
        // The newest entry stays even when it alone is over budget: it is
        // the one about to be replayed.
        while self.bytes > self.budget && self.order.len() > 1 {
            if let Some(evicted) = self.order.pop_front()
                && let Some(old) = self.map.remove(&evicted)
            {
                self.bytes -= old.bytes();
            }
        }
    }

    fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
        self.bytes = 0;
    }
}

/// Where a finished decode belongs in the caches, stamped with the bank
/// generation it was decoded against.
enum PcmKey {
    Bank {
        generation: u64,
        bank: usize,
        sub: usize,
    },
    Event {
        generation: u64,
        name: String,
    },
}

/// A worker's report.
enum AudioDone {
    Decoded {
        request: u64,
        cache: Option<PcmKey>,
        label: String,
        owner: Option<SoundOwner>,
        clip: Option<String>,
        preview: bool,
        /// Chunks of the sound that could not be decoded and were left out.
        skipped_chunks: usize,
        result: Result<Arc<Waveform>, String>,
    },
    Extracted(Status),
    /// A job that panicked: its text, for the status line. It still counts
    /// as finished, or the player would wait on it for the session.
    Crashed(String),
}

struct AudioJobs {
    tx: Sender<AudioDone>,
    rx: Receiver<AudioDone>,
    running: usize,
}

impl Default for AudioJobs {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self { tx, rx, running: 0 }
    }
}

/// Fetch a Campaign Evolved media file under the store's lock, then decode it
/// without holding it.
fn decode_ce_media(
    store: &Mutex<crate::core::source::ce_audio::CeMediaStore>,
    paks_root: &Path,
    media: &crate::core::source::ce_audio::CeSoundMedia,
) -> Result<DecodedPcm, String> {
    let bytes = store
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .fetch(paks_root, media)
        .map_err(|error| format!("{error:#}"))?;
    crate::core::source::ce_audio::decode_media_bytes(media, &bytes).map_err(|error| format!("{error:#}"))
}

/// What an extraction batch reads from, captured on the UI thread.
struct ExtractSources {
    tags_root: Option<PathBuf>,
    ce_media: Arc<Mutex<crate::core::source::ce_audio::CeMediaStore>>,
}

/// Open every FMOD bank set a request needs and prove that each requested
/// permutation resolves before extraction creates any output. Run on the
/// extraction worker, before the first write.
fn preflight_fmod_banks(
    request: &ExtractRequest,
    tags_root: Option<&Path>,
) -> Result<HashMap<Option<String>, SoundBanks>, String> {
    let mut banks_by_language = HashMap::new();
    for item in &request.items {
        let ExtractSource::Bank { language, .. } = &item.source else {
            continue;
        };
        if banks_by_language.contains_key(language) {
            continue;
        }
        let Some(tags_root) = tags_root else {
            return Err("no editing-kit tags root is available for the FMOD banks".to_owned());
        };
        let banks =
            SoundBanks::open_pc_language(tags_root, language.as_deref()).map_err(|error| {
                let qualifier = language
                    .as_deref()
                    .map(|language| format!(" for {language}"))
                    .unwrap_or_default();
                format!("FMOD banks{qualifier} are unavailable: {error}")
            })?;
        banks_by_language.insert(language.clone(), banks);
    }
    for item in &request.items {
        let ExtractSource::Bank { id, key, language } = &item.source else {
            continue;
        };
        let Some(banks) = banks_by_language.get(language) else {
            return Err("the required FMOD bank was not opened".to_owned());
        };
        if resolve_bank(banks, *id, key).is_none() {
            let language = language.as_deref().unwrap_or("default");
            return Err(format!(
                "'{key}' was not found in the {language} FMOD banks (output: {})",
                item.out_path.display()
            ));
        }
    }
    Ok(banks_by_language)
}

/// Decode and write every item in a batch. Runs on a worker; returns the
/// status line.
fn extract_batch(request: ExtractRequest, sources: &ExtractSources) -> Status {
    let total = request.items.len();
    let mut ok = 0usize;
    let mut first_err: Option<String> = None;
    let write = |path: &Path, pcm: &DecodedPcm| {
        write_wav_pcm16(path, &pcm.samples, pcm.channels, pcm.sample_rate)
            .map_err(|e| e.to_string())
    };
    // A bulk request may span several localized bank sets. Validate every FMOD
    // dependency before writing the first output, so a missing/wrong H3-family
    // bank cancels atomically instead of leaving a partial export behind.
    let fmod_by_language = match preflight_fmod_banks(&request, sources.tags_root.as_deref()) {
        Ok(banks) => banks,
        Err(error) => return Status::error(format!("Extraction cancelled — {error}")),
    };

    let mut wwise_by_language: HashMap<Option<String>, Result<WwiseBanks, String>> =
        HashMap::new();
    let ExtractRequest { items, label, skipped, .. } = request;
    for item in items {
        let result: Result<(), String> = match item.source {
            ExtractSource::Raw(bytes) => item
                .out_path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&item.out_path, &bytes))
                .map_err(|e| e.to_string()),
            ExtractSource::Inline {
                bytes,
                codec,
                channels,
                sample_rate,
                chunk_offsets,
            } => codec
                .and_then(|codec| decode_inline_chunked(codec, &bytes, &chunk_offsets, channels, sample_rate))
                .and_then(|decode| write(&item.out_path, &decode.pcm)),
            ExtractSource::Bank { id, key, language } => {
                let banks = fmod_by_language
                    .get(&language)
                    .expect("FMOD extraction dependencies were preflighted");
                match resolve_bank(banks, id, &key) {
                    None => Err(format!("'{key}' not in bank")),
                    Some((bank, sub)) => banks.decode(bank, sub)
                        .and_then(|pcm| write(&item.out_path, &pcm)),
                }
            }
            ExtractSource::CeMedia { paks_root, media } => {
                decode_ce_media(&sources.ce_media, &paks_root, &media)
                    .and_then(|pcm| write(&item.out_path, &pcm))
            }
            ExtractSource::Event { name, language } => {
                let banks = wwise_by_language
                    .entry(language.clone())
                    .or_insert_with(|| {
                        let qualifier = language
                            .as_deref()
                            .map(|language| format!(" for {language}"))
                            .unwrap_or_default();
                        let root = sources.tags_root.as_deref().ok_or_else(|| {
                            format!("no Wwise bank{qualifier}: no editing-kit tags root")
                        })?;
                        WwiseBanks::open_pc_language(root, language.as_deref())
                            .map_err(|error| format!("no Wwise bank{qualifier}: {error}"))
                    })
                    .as_ref();
                match banks {
                    Ok(banks) => banks
                        .resolve(&name)
                        .and_then(|pcm| write(&item.out_path, &pcm)),
                    Err(error) => Err(error.clone()),
                }
            }
        };
        match result {
            Ok(()) => ok += 1,
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
    }
    let line = extract_status_line(&label, ok, total, skipped, first_err.as_deref());
    // Some written and some not reads as a caution, not a failure.
    if first_err.is_some() { Status::warning(line) } else { Status::info(line) }
}

/// Prefers the engine's `fmod bank subsound id hash` (`id`), which uniquely
/// identifies the intended permutation across the whole bank. Falls back to
/// the legacy `key` (permutation leaf name) when the id isn't available or
/// the bank has no `.fsb.info` — the name lookup is ambiguous (many tags
/// share a leaf) but is all older/non-MCC banks offer.
/// Playback, extraction and the browser's shared-bank check all resolve
/// through here, so they agree on where a permutation is.
pub(in crate::app) fn resolve_bank(banks: &SoundBanks, id: Option<u32>, key: &str) -> Option<(usize, usize)> {
    id.and_then(|id| banks.resolve_by_id(id))
        .or_else(|| banks.resolve(key))
}

impl AudioState {
    /// Lazily open the FMOD banks under `<game>/fmod/pc/` for this source +
    /// selected language, re-opening when either changes.
    fn ensure_banks(&mut self, tags_root: &Path) -> Result<&SoundBanks, String> {
        let lang = self.language.clone();
        if self.banks.is_none()
            || self.banks_root.as_deref() != Some(tags_root)
            || self.banks_lang.as_ref() != Some(&lang)
        {
            let key = (tags_root.to_path_buf(), lang.clone());
            let opened = match self.bank_sets.get(&key) {
                Some(banks) => Ok(banks.clone()),
                None => SoundBanks::open_pc_language(tags_root, lang.as_deref()).map(Arc::new),
            };
            match opened {
                Ok(banks) => {
                    // Only sets that opened are kept: one that failed is
                    // tried again, in case its files were put back.
                    self.bank_sets.insert(key, banks.clone());
                    self.banks = Some(banks);
                    self.banks_error = None;
                }
                Err(error) => {
                    self.banks = None;
                    self.banks_error = Some(error);
                }
            }
            self.banks_root = Some(tags_root.to_path_buf());
            self.banks_lang = Some(lang);
            self.banks_generation += 1;
            self.cache.clear();
        }
        self.banks.as_deref().ok_or_else(|| {
            self.banks_error
                .clone()
                .unwrap_or_else(|| "the FMOD banks could not be opened".to_owned())
        })
    }

    /// Start a decode on a worker. Whatever finishes is cached under `cache`
    /// if its banks are still the current ones, and played if it is still the
    /// newest playback asked for.
    fn spawn_decode(
        &mut self,
        label: String,
        cache: Option<PcmKey>,
        ctx: &egui::Context,
        decode: impl FnOnce() -> Result<SoundDecode, String> + Send + 'static,
    ) {
        let owner = self.request_owner.clone();
        let clip = self.request_clip.clone();
        let preview = self.request_preview;
        if preview {
            // Not a play: it must not supersede one or say anything.
            self.preview_spawned = true;
        } else {
            self.play_request += 1;
            self.decode_owner.clone_from(&owner);
            self.status = Some(Status::info(format!("decoding {label}\u{2026}")));
        }
        let request = self.play_request;
        self.spawn_job(ctx, move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(decode))
                .unwrap_or_else(|panic| Err(crate::app::shell::worker::panic_text(&panic)));
            let skipped_chunks = result.as_ref().map_or(0, |decode| decode.skipped_chunks);
            // Summarised here, off the UI thread, and cached with the audio.
            let result = result.map(|decode| Arc::new(Waveform::new(Arc::new(decode.pcm))));
            AudioDone::Decoded {
                request,
                cache,
                label,
                owner,
                clip,
                preview,
                skipped_chunks,
                result,
            }
        });
    }

    fn spawn_job(&mut self, ctx: &egui::Context, job: impl FnOnce() -> AudioDone + Send + 'static) {
        self.jobs.running += 1;
        spawn_worker(&self.jobs.tx, ctx, job, AudioDone::Crashed);
    }

    /// Apply what the workers have finished.
    fn drain_jobs(&mut self) {
        while let Ok(done) = self.jobs.rx.try_recv() {
            self.apply_job(done);
        }
    }

    fn apply_job(&mut self, done: AudioDone) {
        self.jobs.running = self.jobs.running.saturating_sub(1);
        match done {
            AudioDone::Extracted(status) => {
                self.status = Some(status);
                self.status_owner = None;
            }
            AudioDone::Crashed(error) => {
                self.status = Some(Status::error(format!("The audio job failed: {error}")));
                self.status_owner = None;
            }
            AudioDone::Decoded {
                request,
                cache,
                label,
                owner,
                clip,
                preview,
                skipped_chunks,
                result,
            } => {
                if let Ok(pcm) = &result {
                    self.cache_decoded(cache, pcm);
                }
                if preview {
                    if let (Some(owner), Some(clip)) = (owner, clip)
                        && let Some(slot) = self.previews.get_mut(&owner)
                        && slot.clip == clip
                        && matches!(slot.state, PreviewState::Pending)
                    {
                        slot.state = match result {
                            Ok(waveform) => PreviewState::Ready(waveform),
                            Err(error) => PreviewState::Failed(format!("decode failed: {error}")),
                        };
                    }
                    return;
                }
                let pcm = match result {
                    Ok(pcm) => pcm,
                    Err(error) => {
                        if request == self.play_request {
                            self.status = Some(Status::error(format!("decode failed: {error}")));
                            self.status_owner = owner;
                        }
                        return;
                    }
                };
                if request == self.play_request {
                    self.play_decoded(pcm, &label, owner, clip);
                    // Said beside the play, as a warning: part of the sound
                    // is missing. A failed start keeps its own status.
                    if let Some(note) = skipped_chunks_note(skipped_chunks)
                        && self.voice.is_some()
                        && let Some(status) = self.status.as_ref().filter(|status| status.kind() == crate::app::StatusKind::Info)
                    {
                        self.status = Some(Status::warning(format!("{}; {note}", status.text())));
                    }
                }
            }
        }
    }

    /// Keep a finished decode for replay, if the banks it came from are still
    /// the open ones.
    fn cache_decoded(&mut self, cache: Option<PcmKey>, waveform: &Arc<Waveform>) {
        match cache {
            Some(PcmKey::Bank {
                generation,
                bank,
                sub,
            }) if generation == self.banks_generation => {
                self.cache.insert((bank, sub), &waveform.clone());
            }
            Some(PcmKey::Event { generation, name }) if generation == self.wwise_generation => {
                self.event_cache.insert(name, &waveform.clone());
            }
            _ => {}
        }
    }

    /// Hand over an already-decoded sound: as the tab's preview when that is
    /// what was asked for, else played.
    fn deliver(&mut self, waveform: Arc<Waveform>, label: &str) {
        if self.request_preview {
            if let (Some(owner), Some(clip)) =
                (self.request_owner.clone(), self.request_clip.clone())
            {
                self.previews.insert(
                    owner,
                    Preview {
                        clip,
                        state: PreviewState::Ready(waveform),
                    },
                );
                self.preview_spawned = true;
            }
            return;
        }
        self.play_request += 1;
        self.play_decoded(
            waveform,
            label,
            self.request_owner.clone(),
            self.request_clip.clone(),
        );
    }

    /// Block until every running job has reported, applying each.
    #[cfg(test)]
    pub(super) fn wait_for_audio_jobs(&mut self) {
        while self.jobs.running > 0 {
            match self.jobs.rx.recv() {
                Ok(done) => self.apply_job(done),
                Err(_) => break,
            }
        }
    }

    /// Queue an extraction batch on a worker: decode each item (with the
    /// audition decoders and banks) and write it to disk. Dialogue tags carry
    /// dozens of permutations, which is too long to hold a frame for.
    ///
    /// The banks are opened and every permutation checked on the worker,
    /// before anything is written (see [`extract_batch`]); a failed check
    /// comes back as the status. Checking on the UI thread first opened every
    /// language's banks there, then again on the worker.
    pub(super) fn run_extract(&mut self, request: ExtractRequest, ctx: &egui::Context) {
        let sources = ExtractSources {
            tags_root: request.tags_root.clone(),
            ce_media: self.ce_media.clone(),
        };
        self.status = Some(Status::info(format!("extracting {}\u{2026}", request.label)));
        self.status_owner = None;
        self.spawn_job(ctx, move || {
            AudioDone::Extracted(
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    extract_batch(request, &sources)
                }))
                .unwrap_or_else(|panic| {
                    Status::error(format!("extraction failed: {}", crate::app::shell::worker::panic_text(&panic)))
                }),
            )
        });
    }

    /// Kick off a background build of the Wwise index for `tags_root` (unless
    /// one is already in flight for the same root). Reads every bank to build
    /// the event graph, so it must not run on the UI thread. `ctx` is pinged
    /// when it finishes so the drain loop picks up the result promptly.
    fn start_wwise_load(&mut self, tags_root: &Path, ctx: &egui::Context) {
        let lang = self.language.clone();
        if self.wwise_loading_for(tags_root) {
            return; // already loading this root + language
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let root = tags_root.to_path_buf();
        let thread_root = root.clone();
        let thread_lang = lang.clone();
        spawn_worker(
            &tx,
            ctx,
            move || WwiseBanks::open_pc_language(&thread_root, thread_lang.as_deref()),
            Err,
        );
        self.wwise_loading = Some(WwiseLoad {
            root,
            language: lang,
            rx,
        });
    }

    /// Open the FMOD bank set for `key` (tags root, language) on a worker.
    fn start_fmod_load(&mut self, key: (PathBuf, Option<String>), ctx: &egui::Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        let (root, language) = key.clone();
        spawn_worker(&tx, ctx, move || SoundBanks::open_pc_language(&root, language.as_deref()), Err);
        self.fmod_loading = Some(FmodLoad { key, rx });
    }

    /// Take a finished FMOD open: keep the banks (or why they failed), and
    /// play what waited on them. The play goes through the play path again,
    /// so it opens the banks just kept, or another kit's or language's if
    /// that is what it now needs.
    fn poll_fmod_load(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        let result = match self.fmod_loading.as_ref().map(|load| load.rx.try_recv()) {
            Some(Ok(result)) => result,
            Some(Err(TryRecvError::Empty)) | None => return,
            Some(Err(TryRecvError::Disconnected)) => Err("the FMOD bank open ended without an answer".to_owned()),
        };
        let Some(load) = self.fmod_loading.take() else {
            return;
        };
        match result {
            Ok(banks) => {
                self.bank_sets.insert(load.key, Arc::new(banks));
            }
            Err(error) => self.fmod_failed = Some((load.key, error)),
        }
        // A preview waiting on the banks asks again by itself; so that it
        // does, the players are told the banks moved.
        self.banks_generation += 1;
        let Some(deferred) = self.fmod_deferred.take() else {
            return;
        };
        self.request_owner.clone_from(&deferred.owner);
        self.request_clip.clone_from(&deferred.clip);
        self.request_preview = false;
        self.handle(
            SoundAction::Play { id: deferred.id, key: deferred.key, label: deferred.label, tags_root: Some(deferred.root) },
            ctx,
        );
    }

    /// Whether the load in flight is for `tags_root` in the selected language.
    fn wwise_loading_for(&self, tags_root: &Path) -> bool {
        self.wwise_loading
            .as_ref()
            .is_some_and(|load| load.root == tags_root && load.language == self.language)
    }

    /// Poll the in-flight Wwise load; on completion, store the banks and play
    /// the event deferred while it built, if it was waiting on these banks.
    /// Returns early (borrow released) while the load is still running.
    fn poll_wwise_load(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        let result = match self.wwise_loading.as_ref() {
            Some(load) => match load.rx.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return, // still loading
                Err(TryRecvError::Disconnected) => {
                    Err("the Wwise index build ended without an answer".to_owned())
                }
            },
            None => return,
        };
        let Some(load) = self.wwise_loading.take() else {
            return;
        };
        let failure = match result {
            Ok(banks) => {
                self.wwise = Some(Arc::new(banks));
                self.wwise_root = Some(load.root.clone());
                self.wwise_lang.clone_from(&load.language);
                self.wwise_failed = None;
                None
            }
            Err(error) => {
                // Nothing is kept of a failed index, so the next play builds
                // it again; a preview reads the failure instead.
                self.wwise = None;
                self.wwise_root = None;
                self.wwise_lang = None;
                self.wwise_failed = Some(WwiseFailure {
                    root: load.root.clone(),
                    language: load.language.clone(),
                    error: error.clone(),
                });
                Some(error)
            }
        };
        self.wwise_generation += 1;
        self.event_cache.clear();
        // Only the tab waiting on a load hears how it went. With nothing
        // deferred the load was a preview's, or its play was superseded or
        // stopped, and the status line is left to whoever has it.
        let Some(deferred) = self.wwise_deferred.take() else {
            return;
        };
        self.request_owner.clone_from(&deferred.owner);
        self.request_clip.clone_from(&deferred.clip);
        self.request_preview = false;
        if deferred.root != load.root {
            // Another kit's banks landed: the event waits for its own.
            let root = deferred.root.clone();
            self.wwise_deferred = Some(deferred);
            self.start_wwise_load(&root, ctx);
            return;
        }
        match failure {
            Some(error) => self.status = Some(Status::error(format!("Wwise audio unavailable: {error}"))),
            None => self.play_event(&deferred.event_name, &deferred.label, ctx),
        }
    }

    /// Resolve an event name to PCM (cached) and play it. Assumes the banks for
    /// the current source are already loaded (`wwise_root` set).
    fn play_event(&mut self, event_name: &str, label: &str, ctx: &egui::Context) {
        if let Some(pcm) = self.event_cache.get(&event_name.to_owned()) {
            self.deliver(pcm, label);
            return;
        }
        let Some(banks) = self.wwise.clone() else {
            self.status = Some(Status::error("resolve failed: no Wwise .pck under <game>/sound/pc"));
            return;
        };
        let name = event_name.to_owned();
        let cache = PcmKey::Event {
            generation: self.wwise_generation,
            name: name.clone(),
        };
        self.spawn_decode(label.to_owned(), Some(cache), ctx, move || {
            banks
                .resolve(&name)
                .map(SoundDecode::from)
                .map_err(|error| format!("resolve failed: {error}"))
        });
    }

    /// The current playback volume (linear, `0.0..=VOLUME_LIMIT`), for the UI slider.
    pub(super) fn volume(&self) -> f32 {
        self.volume.0
    }

    /// The output stream on the system default device, opened on the first
    /// play and reopened whenever a play finds the default has changed — or
    /// finds no stream open yet, so a device plugged in later is used. The
    /// error says why no device opened.
    fn ensure_engine(&mut self) -> Result<&Engine, String> {
        let (default, default_device) = self.default_output();
        self.ensure_engine_on(default.as_ref(), default_device.as_deref())
    }

    /// The system default output device and its name (`None`, `None` in a
    /// test that plays to nothing).
    fn default_output(&self) -> (Option<rodio::Device>, Option<String>) {
        #[cfg(test)]
        if !self.output {
            return (None, None);
        }
        let default = rodio::cpal::default_host().default_output_device();
        let name = default.as_ref().and_then(|device| device.name().ok());
        (default, name)
    }

    /// [`Self::ensure_engine`] with the default device already looked up.
    fn ensure_engine_on(&mut self, default: Option<&rodio::Device>, default_device: Option<&str>) -> Result<&Engine, String> {
        #[cfg(test)]
        if !self.output {
            return Err("no audio output device".to_owned());
        }
        let current = self
            .engine
            .as_ref()
            .is_some_and(|engine| engine.default_device.as_deref() == default_device);
        if !current {
            // A paused sound resumes where it is, on the new stream.
            if let Some(voice) = &mut self.voice {
                voice.detach();
            }
            self.engine = None;
            self.engine = Some(Engine::open(default, default_device)?);
            self.engine_generation += 1;
        }
        self.engine
            .as_ref()
            .ok_or_else(|| "no audio output device".to_owned())
    }

    /// The sound `owner`'s tab has loaded, for its player.
    pub(super) fn playback(&self, owner: Option<&SoundOwner>) -> Option<PlaybackView> {
        self.voice
            .as_ref()
            .filter(|voice| voice.owner.as_ref() == owner)
            .map(Voice::view)
    }

    /// Whether sounds loop.
    pub(super) fn looping(&self) -> bool {
        self.looping
    }

    /// How fast sounds play, as a multiple of the recorded rate.
    pub(super) fn speed(&self) -> f32 {
        self.speed.0
    }

    /// Whether a sound is playing — the UI repaints every frame while one is,
    /// to move its playhead.
    pub(super) fn is_playing(&self) -> bool {
        self.voice.as_ref().is_some_and(Voice::is_playing)
    }

    /// Under test, load a sound for `owner` paused `fraction` of the way
    /// through, with no output: its tab's preview when it has one, else a
    /// tone. For screenshots of the players.
    #[cfg(all(test, any(target_os = "macos", windows)))]
    pub(super) fn load_paused_for_shot(&mut self, owner: SoundOwner, fraction: f64) {
        let waveform = match self.previews.get(&owner).map(|preview| &preview.state) {
            Some(PreviewState::Ready(waveform)) => waveform.clone(),
            _ => Arc::new(Waveform::new(Arc::new(DecodedPcm {
                samples: (0..44_100)
                    .map(|i| ((i as f32 * 0.05).sin() * 8000.0 * ((i as f32 * 0.0003).sin().abs())) as i16)
                    .collect(),
                channels: 1,
                sample_rate: 22_050,
            }))),
        };
        let voice = Voice::new(waveform, "shot".to_owned(), Some(owner), None, self.looping, self.speed.0);
        voice.seek((voice.frames() as f64 * fraction) as u64);
        self.voice = Some(voice);
    }

    /// The sound loaded for playing and the tab it belongs to, for the mini
    /// player. A sound with no tab has none.
    pub(super) fn now_playing(&self) -> Option<(SoundOwner, PlaybackView)> {
        let voice = self.voice.as_ref()?;
        Some((voice.owner.clone()?, voice.view()))
    }

    /// Keep playback with its tab: dispose of it — with any decode or Wwise
    /// load still on its way for it — once `is_open` says its tab is gone.
    /// Another tab taking focus leaves it playing. A sound with no tab is left
    /// alone.
    pub(super) fn follow_tabs(&mut self, is_open: impl Fn(&SoundOwner) -> bool) {
        let closed =
            |owner: &Option<SoundOwner>| owner.as_ref().is_some_and(|owner| !is_open(owner));
        if closed(&self.decode_owner) {
            self.play_request += 1;
            self.decode_owner = None;
        }
        self.previews.retain(|owner, _| is_open(owner));
        self.preview_stamps.retain(|owner, _| is_open(owner));
        self.regions.retain(|owner, _| is_open(owner));
        if closed(&self.status_owner) {
            self.status = None;
            self.status_owner = None;
        }
        if self
            .wwise_deferred
            .as_ref()
            .is_some_and(|deferred| closed(&deferred.owner))
        {
            self.wwise_deferred = None;
        }
        if self.fmod_deferred.as_ref().is_some_and(|deferred| closed(&deferred.owner)) {
            self.fmod_deferred = None;
        }
        if self
            .voice
            .as_ref()
            .is_some_and(|voice| closed(&voice.owner))
        {
            self.voice = None;
        }
        // Scene sound: a closed tab's playback world retires (spec §10.2:
        // close always retires).
        self.scene.follow_tabs(|key| {
            is_open(&SoundOwner {
                kit: key.kit,
                key: key.key.clone(),
            })
        });
    }

    /// Scene sound's update (`scene::SceneAudio::process`): opens the output
    /// stream it plays on when scene sound is on (checked once a second, as
    /// the default device may change), then routes feedback, plans, the
    /// previews' steps and focus. `prefs` are the preferences' scene sound
    /// settings; the Sound card's edits are written back into them.
    ///
    /// The output recovers by itself (audit g5:241, `wwise-reset.md`): a
    /// stream that stopped reading or refused the scene's source is dropped
    /// and reopened (`SceneAudio::output_stalled`; the reattachment tells
    /// the session the endpoint changed), and a failed open is retried with
    /// a growing wait until it gives up, which the card shows with a Retry;
    /// a new default endpoint starts it again.
    pub(super) fn process_scene(&mut self, ctx: &egui::Context, prefs: &mut scene::SceneSoundPrefs) {
        let now = ctx.input(|input| input.time);
        if self.scene.wants_output(ctx, now) {
            let (default, endpoint) = self.default_output();
            if self.scene.output_stalled(now, endpoint.as_deref()) && self.engine.is_some() {
                // The stream is lost: the clip player's paused voice resumes
                // on the reopened one, as on a change of default.
                if let Some(voice) = &mut self.voice {
                    voice.detach();
                }
                self.engine = None;
            }
            if self.scene.output_due(now, endpoint.as_deref())
                && let Err(error) = self.ensure_engine_on(default.as_ref(), endpoint.as_deref())
            {
                self.scene.output_failed(now, &error, endpoint.as_deref());
            }
        }
        // The stream's channel count picks scene sound's layout for the
        // attachment (`SceneAudio::set_output_channels`).
        if let Some(engine) = &self.engine {
            self.scene.set_output_channels(engine.channels);
        }
        let output = self
            .engine
            .as_ref()
            .map(|engine| (&engine.handle, self.engine_generation));
        self.scene.process(ctx, prefs, output);
    }

    /// Whether the voice belongs to the tab this action came from: transport
    /// controls in one tab do not reach another tab's sound.
    fn voice_is_requesters(&self) -> bool {
        self.voice
            .as_ref()
            .is_some_and(|voice| voice.owner == self.request_owner)
    }

    /// Drain the pending UI action: resolve the subsound, decode (cached), play.
    /// Every play names the tags root it plays from; none falls back to the
    /// active kit's, which may be another kit than the requesting tab's.
    pub(super) fn process(&mut self, ctx: &egui::Context) {
        self.drain_jobs();
        // Pick up a finished background Wwise load (and play any deferred
        // event). Only while one runs: the status would be copied every frame.
        if self.wwise_loading.is_some() {
            let before = self.status.clone();
            self.poll_wwise_load(ctx);
            self.claim_status(before.as_ref());
        }
        if self.fmod_loading.is_some() {
            let before = self.status.clone();
            self.poll_fmod_load(ctx);
            self.claim_status(before.as_ref());
        }
        if self.is_playing() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        let Some(SoundRequest {
            owner,
            clip,
            preview,
            action,
        }) = self.pending.pop_front()
        else {
            return;
        };
        self.request_owner = owner;
        self.request_clip = clip;
        self.request_preview = preview;
        if preview {
            self.preview(action, ctx);
            return;
        }
        // Any play supersedes a Wwise play still waiting on its banks: left
        // in place, it would start over this one once the load lands.
        if action_label(&action).is_some() {
            self.wwise_deferred = None;
            self.fmod_deferred = None;
        }
        let before = self.status.clone();
        // A clip its tab has already previewed plays as it is, undecoded.
        if let Some(waveform) = self.ready_preview(&action)
            && let Some(label) = action_label(&action)
        {
            self.deliver(waveform, &label);
        } else {
            self.handle(action, ctx);
        }
        self.claim_status(before.as_ref());
    }

    /// The waveform the requesting tab has previewed for the requested clip,
    /// unless it was decoded from other audio than `action` carries: then
    /// the preview is dropped, for the player to ask for it again.
    fn ready_preview(&mut self, action: &SoundAction) -> Option<Arc<Waveform>> {
        let owner = self.request_owner.clone()?;
        if let (Some(previewed), Some(requested)) =
            (self.preview_stamps.get(&owner), self.preview_stamp(action))
            && *previewed != requested
        {
            self.previews.remove(&owner);
            self.preview_stamps.remove(&owner);
            return None;
        }
        let preview = self.previews.get(&owner)?;
        match &preview.state {
            PreviewState::Ready(waveform)
                if Some(preview.clip.as_str()) == self.request_clip.as_deref() =>
            {
                Some(waveform.clone())
            }
            _ => None,
        }
    }

    /// Resolve and decode a clip for the requesting tab's preview, the way a
    /// play would but with none of its effects: the status line, a pending
    /// play and a deferred Wwise play are all left as they were. A Wwise
    /// event whose banks are still loading is dropped, to be asked for again;
    /// anything else that went nowhere records why.
    fn preview(&mut self, action: SoundAction, ctx: &egui::Context) {
        let (Some(owner), Some(clip)) = (self.request_owner.clone(), self.request_clip.clone())
        else {
            return;
        };
        self.previews.insert(
            owner.clone(),
            Preview {
                clip,
                state: PreviewState::Pending,
            },
        );
        // Bank audio is stamped once the action has run: running it may open
        // the banks, moving their generation, before the decode starts.
        let inline = content_stamp(&action);
        let banks = bank_source(&action);
        // The status line is set aside rather than compared afterwards: a
        // reason identical to what it already shows (the same failed bank
        // load, reported to the tab that played) would otherwise be lost.
        let status = self.status.take();
        let play_request = self.play_request;
        self.preview_spawned = false;
        self.preview_waits_on_banks = false;
        self.handle(action, ctx);
        match inline.or_else(|| banks.map(|source| self.bank_stamp(source))) {
            Some(stamp) => self.preview_stamps.insert(owner.clone(), stamp),
            None => self.preview_stamps.remove(&owner),
        };
        let reason = std::mem::replace(&mut self.status, status);
        self.play_request = play_request;
        self.request_preview = false;
        if !self.preview_spawned {
            // Only this preview's own wait on a bank load is asked for again.
            // Anything else records why, or the player would ask on every
            // repaint while some other tab's banks load.
            if self.preview_waits_on_banks {
                self.previews.remove(&owner);
            } else if let Some(slot) = self.previews.get_mut(&owner)
                && matches!(slot.state, PreviewState::Pending)
            {
                slot.state =
                    PreviewState::Failed(reason.map_or_else(|| "no audio to show".to_owned(), |reason| reason.text().to_owned()));
            }
        }
    }

    /// What a preview of `action` depends on beyond its clip id: the inline
    /// audio it carries, or the generation of the banks it is read from.
    fn preview_stamp(&self, action: &SoundAction) -> Option<u64> {
        content_stamp(action).or_else(|| bank_source(action).map(|source| self.bank_stamp(source)))
    }

    /// Whether the FMOD or Wwise banks were reopened since this last
    /// answered `true`. A clip the player found nothing to preview for holds
    /// only for its document revision, but a bank clip's audio comes from the
    /// banks, which a rebuild or language change replaces without touching
    /// the document; the frame loop then has the players ask again.
    pub(in crate::app) fn banks_changed_for_players(&mut self) -> bool {
        let now = (self.banks_generation, self.wwise_generation);
        if now == self.players_saw_banks {
            return false;
        }
        self.players_saw_banks = now;
        true
    }

    /// The stamp of bank audio read at the banks' current generation.
    fn bank_stamp(&self, source: u8) -> u64 {
        use std::hash::{Hash, Hasher};
        let generation = if source == 0 { self.banks_generation } else { self.wwise_generation };
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (source, generation).hash(&mut hasher);
        hasher.finish()
    }

    /// Record that `owner`'s preview of `clip` has nothing to show, and why,
    /// for a request resolved outside the audio layer (a Campaign Evolved
    /// reference that did not resolve). The player asks again for any clip
    /// with no preview recorded, so without this it asked every frame.
    pub(in crate::app) fn fail_preview(&mut self, owner: SoundOwner, clip: String, reason: String) {
        self.preview_stamps.remove(&owner);
        self.previews.insert(owner, Preview { clip, state: PreviewState::Failed(reason) });
    }

    /// The requesting tab's preview, for its player.
    pub(super) fn preview_for(&self, owner: &SoundOwner) -> Option<&Preview> {
        self.previews.get(owner)
    }

    /// A status line the work just done changed belongs to the tab it was
    /// done for, whose player alone shows it.
    fn claim_status(&mut self, before: Option<&Status>) {
        if self.status.as_ref() != before {
            self.status_owner = self.request_owner.clone();
        }
    }

    /// The status line's words, without its kind.
    #[cfg(test)]
    pub(in crate::app) fn status_text(&self) -> Option<&str> {
        self.status.as_ref().map(Status::text)
    }

    /// Whether `owner`'s player shows the status line: one it caused, or one
    /// no tab did (an extraction's).
    pub(super) fn status_is_for(&self, owner: &SoundOwner) -> bool {
        self.status_owner
            .as_ref()
            .is_none_or(|status_owner| status_owner == owner)
    }

    fn handle(&mut self, action: SoundAction, ctx: &egui::Context) {
        let (id, key, label, tags_root) = match action {
            SoundAction::SetVolume(v) => {
                // `clamp` passes a NaN through: refused here whatever sent it.
                if !v.is_finite() {
                    return;
                }
                let v = v.clamp(0.0, VOLUME_LIMIT);
                self.volume = Volume(v);
                if let Some(sink) = self.voice.as_ref().and_then(|voice| voice.sink.as_ref()) {
                    sink.set_volume(v);
                }
                return;
            }
            SoundAction::TogglePause => {
                if !self.voice_is_requesters() {
                    return;
                }
                if self.voice.as_ref().is_some_and(Voice::is_playing) {
                    self.voice.as_ref().expect("checked").pause();
                } else {
                    let volume = self.volume.0;
                    if let Err(error) = self.ensure_engine() {
                        self.status = Some(Status::error(error));
                        return;
                    }
                    let engine = self.engine.as_ref().expect("ensured");
                    let played = self.voice.as_mut().expect("checked").play(engine, volume);
                    self.report_play(played);
                }
                ctx.request_repaint();
                return;
            }
            SoundAction::Seek(seconds) => {
                if self.voice_is_requesters()
                    && let Some(voice) = self.voice.as_ref()
                {
                    let frame = (seconds.max(0.0) * voice.pcm.sample_rate as f64) as u64;
                    voice.seek(frame);
                    ctx.request_repaint();
                }
                return;
            }
            SoundAction::SetRegion(region) => {
                let (Some(owner), Some(clip)) =
                    (self.request_owner.clone(), self.request_clip.clone())
                else {
                    return;
                };
                match region {
                    Some(region) => {
                        self.regions.insert(owner, (clip.clone(), region));
                    }
                    None => {
                        self.regions.remove(&owner);
                    }
                }
                if self.voice_is_requesters()
                    && let Some(voice) = self.voice.as_ref()
                    && voice.clip.as_deref() == Some(clip.as_str())
                {
                    voice.set_region(region);
                }
                ctx.request_repaint();
                return;
            }
            SoundAction::SetSpeed(speed) => {
                if !speed.is_finite() {
                    return;
                }
                let speed = speed.clamp(0.0, SPEED_LIMIT);
                self.speed = Speed(speed);
                if let Some(voice) = self.voice.as_ref() {
                    voice.shared.speed.store(speed.to_bits(), Ordering::Relaxed);
                }
                return;
            }
            SoundAction::SetLooping(looping) => {
                self.looping = looping;
                if let Some(voice) = self.voice.as_ref() {
                    voice.shared.looping.store(looping, Ordering::Relaxed);
                }
                return;
            }
            SoundAction::SetLanguage(lang) => {
                if self.language != lang {
                    self.language = lang;
                    // FMOD banks re-open lazily (ensure_banks checks the language);
                    // drop the Wwise index so the next event reloads its language.
                    self.wwise = None;
                    self.wwise_generation += 1;
                    self.wwise_root = None;
                    self.wwise_lang = None;
                    self.wwise_failed = None;
                    self.event_cache.clear();
                    // A load in flight is for the old language. A play waiting
                    // on it waits for its banks in the new one instead; with
                    // none waiting, nothing needs them.
                    self.wwise_loading = None;
                    if let Some(root) = self.wwise_deferred.as_ref().map(|deferred| deferred.root.clone()) {
                        self.start_wwise_load(&root, ctx);
                    }
                }
                return;
            }
            SoundAction::Stop => {
                // Only what the requesting tab started: a Stop from one tab
                // must not stop, rewind or cancel another tab's sound.
                let mut stopped = false;
                if self.voice_is_requesters()
                    && let Some(voice) = self.voice.as_mut()
                {
                    voice.stop();
                    stopped = true;
                }
                // Cancel a play waiting on a load,
                if self
                    .wwise_deferred
                    .as_ref()
                    .is_some_and(|deferred| deferred.owner == self.request_owner)
                {
                    self.wwise_deferred = None;
                    stopped = true;
                }
                if self.fmod_deferred.as_ref().is_some_and(|deferred| deferred.owner == self.request_owner) {
                    self.fmod_deferred = None;
                    stopped = true;
                }
                // and a decode still running.
                if self.decode_owner == self.request_owner {
                    self.play_request += 1;
                    stopped = true;
                }
                if stopped {
                    self.status = Some(Status::info("stopped"));
                }
                return;
            }
            SoundAction::PlayInline {
                bytes,
                codec,
                channels,
                sample_rate,
                chunk_offsets,
                label,
            } => {
                // Classic CE/H2: audio is inline in the tag (H2 is chunked).
                self.spawn_decode(label, None, ctx, move || {
                    codec.and_then(|codec| {
                        decode_inline_chunked(codec, &bytes, &chunk_offsets, channels, sample_rate)
                    })
                });
                return;
            }
            SoundAction::PlayEvent {
                event_name,
                label,
                tags_root,
            } => {
                let Some(tags_root) = tags_root else {
                    self.status = Some(Status::warning("no source loaded"));
                    return;
                };
                // Banks already built for this source + language? Resolve now.
                if self.wwise_root.as_deref() == Some(tags_root.as_path())
                    && self.wwise_lang == self.language
                {
                    self.play_event(&event_name, &label, ctx);
                    return;
                }
                if self.request_preview {
                    self.preview_wwise_event(&tags_root, ctx);
                    return;
                }
                // First event for this source: build the index off-thread
                // (it reads every bank) and play once it's ready.
                self.start_wwise_load(&tags_root, ctx);
                self.wwise_deferred = Some(DeferredEvent {
                    event_name,
                    label,
                    owner: self.request_owner.clone(),
                    clip: self.request_clip.clone(),
                    root: tags_root,
                });
                self.status = Some(Status::info("loading sound banks\u{2026}"));
                return;
            }
            SoundAction::PlayCeMedia {
                paks_root,
                media,
                label,
            } => {
                let store = self.ce_media.clone();
                self.spawn_decode(label, None, ctx, move || {
                    decode_ce_media(&store, &paks_root, &media).map(SoundDecode::from)
                });
                return;
            }
            SoundAction::Play {
                id,
                key,
                label,
                tags_root,
            } => (id, key, label, tags_root),
        };
        let Some(tags_root) = tags_root else {
            self.status = Some(Status::warning("no source loaded"));
            return;
        };
        // Banks not opened yet for this kit and language open on a worker;
        // the play waits for them, as a Wwise event waits for its index.
        let bank_key = (tags_root.clone(), self.language.clone());
        let opened = (self.banks.is_some()
            && self.banks_root.as_deref() == Some(tags_root.as_path())
            && self.banks_lang.as_ref() == Some(&self.language))
            || self.bank_sets.contains_key(&bank_key);
        if !opened {
            if let Some((_, error)) = self.fmod_failed.take_if(|(key, _)| *key == bank_key) {
                // The open this waited on failed; the next play tries again.
                self.banks = None;
                self.banks_error = Some(error.clone());
                self.status = Some(Status::error(format!(
                    "FMOD audio unavailable: {error}. Add the appropriate .fsb banks under the editing kit's fmod\\pc folder."
                )));
                return;
            }
            if self.request_preview {
                // Asked for again once the open lands; never replaces an open
                // a play is waiting on.
                self.preview_waits_on_banks = true;
                if self.fmod_loading.is_none() {
                    self.start_fmod_load(bank_key, ctx);
                }
                return;
            }
            if self.fmod_loading.as_ref().is_none_or(|load| load.key != bank_key) {
                self.start_fmod_load(bank_key, ctx);
            }
            self.fmod_deferred = Some(DeferredFmodPlay {
                id,
                key,
                label,
                owner: self.request_owner.clone(),
                clip: self.request_clip.clone(),
                root: tags_root,
            });
            self.status = Some(Status::info("loading sound banks\u{2026}"));
            return;
        }

        let banks = match self.ensure_banks(&tags_root) {
            Ok(banks) => banks,
            Err(error) => {
                self.status = Some(Status::error(format!(
                    "FMOD audio unavailable: {error}. Add the appropriate .fsb banks under the editing kit's fmod\\pc folder."
                )));
                return;
            }
        };
        let Some((bank, sub)) = resolve_bank(banks, id, &key) else {
            let language = self.language.as_deref().unwrap_or("the default language");
            self.status = Some(Status::error(format!(
                "FMOD audio unavailable: '{label}' was not found in the opened banks for {language}. The matching language bank or .fsb.info may be missing from the editing kit's fmod\\pc folder."
            )));
            return;
        };
        if let Some(pcm) = self.cache.get(&(bank, sub)) {
            self.deliver(pcm, &label);
            return;
        }
        let banks = self.banks.clone().expect("opened above");
        let cache = PcmKey::Bank {
            generation: self.banks_generation,
            bank,
            sub,
        };
        self.spawn_decode(label, Some(cache), ctx, move || {
            banks.decode(bank, sub).map(SoundDecode::from)
        });
    }

    /// Load an already-decoded sound as the one voice — disposing of the
    /// last, whichever tab it was — and play it.
    fn play_decoded(
        &mut self,
        waveform: Arc<Waveform>,
        label: &str,
        owner: Option<SoundOwner>,
        clip: Option<String>,
    ) {
        let secs = waveform.duration_secs();
        self.voice = None;
        self.decode_owner = None;
        let volume = self.volume.0;
        if let Err(error) = self.ensure_engine() {
            self.status = Some(Status::error(error));
            return;
        }
        let engine = self.engine.as_ref().expect("ensured");
        let mut voice = Voice::new(
            waveform,
            label.to_owned(),
            owner.clone(),
            clip,
            self.looping,
            self.speed.0,
        );
        // A region the tab set on this clip before it was loaded holds.
        let region = owner
            .as_ref()
            .and_then(|owner| self.regions.get(owner))
            .filter(|(region_clip, _)| voice.clip.as_deref() == Some(region_clip.as_str()))
            .map(|(_, region)| *region);
        voice.set_region(region);
        let played = voice.play(engine, volume);
        self.voice = Some(voice);
        self.status = Some(Status::info(format!("\u{25B6} {label}  ({secs:.2}s)")));
        self.report_play(played);
        self.status_owner = owner;
    }

    /// Say why the voice did not start, in place of the status a play set.
    /// A playable sound whose sink would not open means the stream behind
    /// the default device has died though the device keeps its name, so the
    /// engine is dropped for the next play to reopen.
    fn report_play(&mut self, played: Result<(), Status>) {
        if let Err(error) = played {
            self.status = Some(error);
            if self.voice.as_ref().is_some_and(|voice| voice.unplayable().is_none()) {
                self.engine = None;
            }
        }
    }

    /// A preview of a Wwise event whose banks are not built. It starts their
    /// load and is asked for again once that lands, but never replaces a load
    /// in flight for another kit or language, which a play is waiting on. A
    /// load that has already failed for these banks is reported instead of
    /// tried again on every repaint.
    fn preview_wwise_event(&mut self, tags_root: &Path, ctx: &egui::Context) {
        if let Some(failure) = self.wwise_failed.as_ref().filter(|failure| {
            failure.root == tags_root
                && failure.language == self.language
                && !self.wwise_loading_for(tags_root)
        }) {
            self.status = Some(Status::error(format!("Wwise audio unavailable: {}", failure.error)));
            return;
        }
        self.preview_waits_on_banks = true;
        if self.wwise_loading.is_none() {
            self.start_wwise_load(tags_root, ctx);
        }
    }
}

#[cfg(test)]
mod tests;

/// What the sound player can be asked to do.
pub(in crate::app) enum AudioCommand {
    /// Queue what a pane's sound controls asked for, in order.
    Queue(VecDeque<SoundRequest>),
}

impl super::Baboon {
    pub(in crate::app) fn apply_audio_command(&mut self, command: AudioCommand) {
        match command {
            AudioCommand::Queue(requests) => self.audio.pending.extend(requests),
        }
    }
}
