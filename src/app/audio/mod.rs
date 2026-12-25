//! Sound-tag audition: classic inline samples, FMOD subsounds, and Wwise events.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use blam_audio::media::library::ForeignRead;
use blam_audio::media::{Clip, ClipState, MediaLibrary, Pcm, PcmCursor, Wake};
use blam_sim::sound::sound_classes::{SoundClass, SoundTables};
use blam_sim::sound::sound_definitions::{SoundDefinition, SoundParams};
use blam_sim::sound::sound_ids::StableHasher;
use blam_sim::sound::sound_media::{MediaSource, PlannedMedia};
use blam_sim::tag_files::TagKit;
use blam_tags_definitions::runtime::TagReference;
use eframe::egui;
use rodio::cpal::traits::HostTrait;
use rodio::{DeviceTrait, OutputStream, OutputStreamHandle, Sink, Source};

use crate::app::export::sound_extract::{EventBanks, ExtractRequest, extract_batch};
use crate::app::kits::kit::KitId;
use crate::app::shell::worker::{panic_text, spawn_background, spawn_worker};
use crate::app::status::Status;
use crate::app::ui_kit::pace::{self, Pace};
use crate::core::source::ce_audio::{self, CeSounds};

pub(in crate::app) mod publisher;
pub(in crate::app) mod scene;
mod waveform;
#[cfg(test)]
mod lifecycle_kit_tests;
pub(super) use waveform::{Waveform, channel_labels};

#[derive(Clone)]
pub(in crate::app) enum ClipSource {
    Media(PlannedMedia),
    /// The first recording or event of a referenced sound, resolved when asked.
    Named { kit: TagKit, sound: TagReference, params: SoundParams },
    /// `row` indexes the media of the binding's selected language.
    CampaignEvolved { sounds: CeSounds, tag: TagReference, language: Option<Arc<str>>, row: usize },
    Nothing(Arc<str>),
}

/// An audition action queued by the sound-player UI.
#[derive(Clone)]
pub(super) enum SoundAction {
    Play { source: ClipSource, label: String },
    /// Set the playback volume (linear amplitude, `0..=VOLUME_LIMIT`). Applies
    /// to every live voice immediately and to all subsequent plays.
    SetVolume(f32),
    /// Select the localized language (`None` = default) for bank/pck resolution.
    /// Subsequent requests carry the chosen language.
    SetLanguage(Option<String>),
    /// A picker showed its first available language on redraw. This changes
    /// the shared default without superseding a user's outstanding Play.
    FallbackLanguage(Option<String>),
    /// Report a selection change without starting or stopping a loaded voice.
    /// The new selection travels in the request's clip. A play for the
    /// previous clip still waiting on its banks or a decode is canceled.
    SelectClip,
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
            !request.preview
                && request.owner == self.owner
                && request.clip.as_deref() == Some(clip)
                && matches!(&request.action, SoundAction::Play { .. })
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
    pages: PcmCursor,
    stalled: bool,
    shared: Arc<PlaybackShared>,
    channels: u16,
    sample_rate: u32,
    frames: u64,
    /// Where in the sound the next output frame is read, in frames: whole
    /// at 1× speed, fractional otherwise.
    cursor: f64,
    /// The output frame being emitted, one channel at a time.
    out: Vec<i16>,
    channel: u16,
}

impl PcmSource {
    fn new(waveform: &Waveform, samples: Arc<Pcm>, shared: Arc<PlaybackShared>, start: u64) -> Self {
        let channels = waveform.channels().min(2);
        samples.prefetch(start as usize * usize::from(channels));
        Self {
            pages: PcmCursor::new(samples),
            stalled: false,
            frames: waveform.frames(),
            shared,
            channels,
            sample_rate: waveform.clip().sample_rate,
            cursor: start as f64,
            out: vec![0; channels as usize],
            channel: 0,
        }
    }

    /// Channel `channel` at `cursor`, between its two nearest frames (the
    /// sample itself on a whole frame). `end` bounds the frame interpolated
    /// towards, so a region does not blend in what follows it.
    fn sample_at(&mut self, channel: usize, end: u64) -> Option<i16> {
        let channels = self.channels as usize;
        let frame = self.cursor.floor() as u64;
        let mut at = |frame: u64| self.pages.sample(frame as usize * channels + channel);
        let fraction = (self.cursor - frame as f64) as f32;
        if fraction == 0.0 {
            return at(frame);
        }
        let next = (frame + 1).min(end.saturating_sub(1)).max(frame);
        let a = f32::from(at(frame)?);
        Some((a + (f32::from(at(next)?) - a) * fraction).round() as i16)
    }

    /// Resolve transport changes at a frame boundary. On a cold seek keep
    /// the exact source position until all channels are available.
    fn ready(&mut self) -> bool {
        let seek = self.shared.seek.swap(NO_SEEK, Ordering::Relaxed);
        if seek != NO_SEEK {
            self.cursor = seek.min(self.frames) as f64;
        }
        let (start, end) = self.shared.region(self.frames);
        let looping = self.shared.looping.load(Ordering::Relaxed) && end > start;
        if looping {
            self.pages.prepare_loop(start as usize * usize::from(self.channels));
        }
        if self.cursor.floor() as u64 >= end {
            if !looping {
                self.shared.frame.store(end, Ordering::Relaxed);
                return false;
            }
            self.cursor = start as f64;
        }
        if self.shared.speed() <= 0.0 {
            self.out.fill(0);
            return true;
        }
        for channel in 0..usize::from(self.channels) {
            let Some(sample) = self.sample_at(channel, end) else { return false };
            self.out[channel] = sample;
        }
        true
    }
}

impl Iterator for PcmSource {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        if self.channel == 0 {
            self.stalled = !self.ready();
            if self.stalled {
                if self.cursor.floor() as u64 >= self.shared.region(self.frames).1 || self.pages.failed() {
                    return None;
                }
                self.out.fill(0);
            }
        }
        let sample = self.out[self.channel as usize];
        self.channel += 1;
        // The frame is played once its last channel is out.
        if self.channel == self.channels {
            self.channel = 0;
            if self.stalled {
                return Some(sample);
            }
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
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Output PCM is prepared by the play job. A waveform preview only needs the
/// original clip; for wider recordings only the loaded voice keeps the fold.
struct PreparedPlay {
    waveform: Arc<Waveform>,
    samples: Arc<Pcm>,
}

impl PreparedPlay {
    fn new(waveform: Arc<Waveform>) -> Result<Self, String> {
        let clip = waveform.clip();
        let channels = usize::from(clip.channels);
        let samples = if channels > 2 {
            Arc::new(clip.samples.stereo(waveform.frames() as usize, channels)?)
        } else {
            Arc::clone(&clip.samples)
        };
        samples.prefetch(0);
        Ok(Self { waveform, samples })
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
    samples: Arc<Pcm>,
    shared: Arc<PlaybackShared>,
    sink: Option<Sink>,
    endpoint: u64,
}

impl Voice {
    fn new(
        prepared: PreparedPlay,
        label: String,
        owner: Option<SoundOwner>,
        clip: Option<String>,
        looping: bool,
        speed: f32,
    ) -> Self {
        Self {
            owner,
            clip: clip.map(Arc::from),
            label: Arc::from(label),
            waveform: prepared.waveform,
            samples: prepared.samples,
            shared: Arc::new(PlaybackShared::new(looping, speed)),
            sink: None,
            endpoint: 0,
        }
    }

    fn frames(&self) -> u64 {
        self.waveform.frames()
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
        unplayable(&self.waveform)
    }

    /// Play from the current position, wrapping at the end of the region.
    fn play(&mut self, output: Output, volume: f32) {
        let position = self.position();
        let start = play_from(position, self.shared.region(self.frames()));
        match output {
            Output::Opened { sink, endpoint } => {
                self.sink = None;
                self.shared.seek.store(NO_SEEK, Ordering::Relaxed);
                self.shared.frame.store(start, Ordering::Relaxed);
                sink.set_volume(volume);
                sink.append(PcmSource::new(&self.waveform, self.samples.clone(), self.shared.clone(), start));
                self.sink = Some(sink);
                self.endpoint = endpoint;
            }
            Output::Reuse => {
                if start != position {
                    self.seek(start);
                }
                if let Some(sink) = &self.sink {
                    sink.play();
                }
            }
        }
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
        self.samples.prefetch(frame as usize * usize::from(self.waveform.channels().min(2)));
        self.shared.frame.store(frame, Ordering::Relaxed);
        if self.sink.as_ref().is_some_and(|sink| !sink.empty()) {
            self.shared.seek.store(frame, Ordering::Relaxed);
        }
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
        let rate = f64::from(self.waveform.clip().sample_rate.max(1));
        match region {
            Some((start, end)) => {
                let (start, end) = (start.min(end).max(0.0), start.max(end).max(0.0));
                self.samples.prefetch(((start * rate) as usize).saturating_mul(usize::from(self.waveform.channels().min(2))));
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
        let rate = f64::from(self.waveform.clip().sample_rate.max(1));
        let (start, end) = self.shared.region(self.frames());
        Some((start as f64 / rate, end as f64 / rate))
    }

    fn view(&self) -> PlaybackView {
        let rate = f64::from(self.waveform.clip().sample_rate.max(1));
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

fn unplayable(waveform: &Waveform) -> Option<&'static str> {
    if waveform.frames() == 0 {
        Some("nothing to play: the sound has no audio")
    } else if waveform.clip().sample_rate == 0 {
        Some("nothing to play: the sound has no sample rate")
    } else {
        None
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.stop();
    }
}

enum Output {
    Reuse,
    Opened { sink: Sink, endpoint: u64 },
}

struct OutputRequest {
    request: u64,
    reuse: Option<u64>,
    reply: Sender<AudioDone>,
    ctx: egui::Context,
}

/// The stream lives on the thread that opens it. The UI receives a sink
/// without samples, so a canceled request never starts playing.
fn output_thread() -> &'static Sender<OutputRequest> {
    static OUTPUT: OnceLock<Sender<OutputRequest>> = OnceLock::new();
    OUTPUT.get_or_init(|| {
        let (send, receive) = mpsc::channel::<OutputRequest>();
        spawn_background("audio output thread", move || {
            let mut engine: Option<Engine> = None;
            let mut endpoint = 0;
            for OutputRequest { request, reuse, reply, ctx } in receive {
                let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let default = rodio::cpal::default_host().default_output_device();
                    let name = default.as_ref().and_then(|device| device.name().ok());
                    if engine.as_ref().is_none_or(|engine| engine.default_device != name) {
                        engine = None;
                        let opened = Engine::open(default.as_ref(), name.as_deref())?;
                        endpoint += 1;
                        engine = Some(opened);
                    }
                    if reuse == Some(endpoint) {
                        return Ok(Output::Reuse);
                    }
                    let current = engine.as_ref().ok_or_else(|| "no audio output device".to_owned())?;
                    Sink::try_new(&current.handle)
                        .map(|sink| Output::Opened { sink, endpoint })
                        .map_err(|error| format!("could not start playback: {error}"))
                }))
                .unwrap_or_else(|panic| Err(format!("audio output failed: {}", panic_text(panic.as_ref()))));
                if opened.is_err() {
                    engine = None;
                }
                let _ = reply.send(AudioDone::Output { request, opened });
                pace::answer(&ctx);
            }
        });
        send
    })
}

fn wait_for_clip(mut ask: impl FnMut(&Wake) -> ClipState) -> Result<Arc<Clip>, String> {
    loop {
        let (done, ready) = mpsc::channel();
        let wake: Wake = Arc::new(move || {
            let _ = done.send(());
        });
        match ask(&wake) {
            ClipState::Ready(clip) => return Ok(clip),
            ClipState::Failed(_, detail) => return Err(detail.to_string()),
            ClipState::Pending => {
                // Invalidation can also drop the library's copy of the wake.
                drop(wake);
                let _ = ready.recv();
            }
        }
    }
}

fn resolve_named(kit: &TagKit, sound: &TagReference, params: &SoundParams) -> Result<PlannedMedia, String> {
    let tags = kit.tags();
    let definition = tags.runtime::<SoundDefinition>(sound, params).map_err(|error| error.to_string())?;
    let recording = definition.media.first().ok_or_else(|| {
        definition.notes.first().cloned().unwrap_or_else(|| format!("{} has no audio", sound.path))
    })?;
    let mut media = recording.for_audition();
    let mut localized = None;
    if let MediaSource::Fmod { language, .. } = &mut media.source {
        if definition.class.is_some() {
            let tables = tags.runtime::<SoundTables>((b"matg", r"globals\globals"), &params.h2_remastered)
                .map_err(|error| error.to_string())?;
            localized = tables.classes.class(definition.class).and_then(SoundClass::multilingual);
        }
        match localized {
            Some(false) => *language = None,
            Some(true) => {
                let chosen = params.language.as_deref()
                    .filter(|name| !name.eq_ignore_ascii_case("english(us)"))
                    .unwrap_or("english");
                *language = Some(Arc::from(chosen));
            }
            None => {}
        }
    }
    Ok(PlannedMedia { media: Arc::new(media), localized })
}

/// Dropping a play or preview wakes its worker immediately. Only the worker
/// touches the library, even if a tab closes during a bank read.
struct CancelAudition(Sender<bool>);

impl Drop for CancelAudition {
    fn drop(&mut self) {
        let _ = self.0.send(false);
    }
}

struct AuditionWait {
    wake: Wake,
    signals: Receiver<bool>,
}

fn audition_wait() -> (CancelAudition, AuditionWait) {
    let (send, signals) = mpsc::channel();
    let cancel = CancelAudition(send.clone());
    let wake: Wake = Arc::new(move || { let _ = send.send(true); });
    (cancel, AuditionWait { wake, signals })
}

impl AuditionWait {
    fn clip(&self, library: &MediaLibrary, media: &PlannedMedia) -> Option<Result<Arc<Clip>, String>> {
        if self.signals.try_recv() == Ok(false) {
            return None;
        }
        match library.wait_for_recording(media, &self.wake, || self.signals.recv() == Ok(true))? {
            ClipState::Ready(clip) => Some(Ok(clip)),
            ClipState::Failed(_, detail) => Some(Err(detail.to_string())),
            ClipState::Pending => None,
        }
    }
}

fn decode_recording(library: &MediaLibrary, planned: &PlannedMedia, wait: &AuditionWait) -> Result<Arc<Clip>, String> {
    let withdrawn = || "audition withdrawn".to_owned();
    let MediaSource::WwiseEvent { packages, event, event_id, language, external } = &planned.media.source else {
        if matches!(planned.media.source, MediaSource::Fmod { audition: false, .. }) {
            let whole = PlannedMedia { media: Arc::new(planned.media.for_audition()), localized: planned.localized };
            return wait.clip(library, &whole).ok_or_else(withdrawn)?;
        }
        return wait.clip(library, planned).ok_or_else(withdrawn)?;
    };

    let banks = EventBanks::open(library, packages, language.as_deref())
        .map_err(|error| format!("Wwise audio unavailable: {error}"))?;
    let recordings = banks.recordings(event, *event_id, external.as_ref())?;
    let mut error = format!("event '{event}' plays no recording");
    for recording in recordings {
        match wait.clip(library, &recording).ok_or_else(withdrawn)? {
            Ok(clip) => return Ok(clip),
            Err(detail) => error = detail,
        }
    }
    Err(error)
}

fn decode_campaign_evolved(
    library: &MediaLibrary,
    sounds: CeSounds,
    tag: &TagReference,
    language: Option<&str>,
    row: usize,
) -> Result<Arc<Clip>, String> {
    let package = sounds.tag_package(tag).ok_or_else(|| format!("{} is not in the mounted containers", tag.path))?;
    let binding = ce_audio::resolve_sound_binding(&sounds, &package);
    let language = binding.language_to_show(language);
    let recordings = binding.media_for_language(&language);
    let media = recordings.get(row).ok_or_else(|| format!("{} has no recording {} for {language}", tag.path, row.saturating_add(1)))?;
    let bytes = Arc::new(sounds.read(media).map_err(|error| format!("{error:#}"))?);
    let media = (**media).clone();
    drop(sounds);

    // The same .wem path can name another recording after packs are remounted.
    let key = StableHasher::default().write(bytes.as_slice()).finish();
    wait_for_clip(|wake| {
        let (media, bytes) = (media.clone(), bytes.clone());
        let read: ForeignRead = Box::new(move || {
            ce_audio::decode_media_bytes(&media, bytes.as_slice()).map_err(|error| format!("{error:#}"))
        });
        library.clip_from(key, read, Some(wake))
    })
}

/// Workers share the summaries of the exact decoded clip, without extending
/// its lifetime. Only workers for the same clip wait on one another.
#[derive(Default)]
struct Waveforms {
    by_clip: Mutex<HashMap<usize, Arc<Mutex<Weak<Waveform>>>>>,
}

impl Waveforms {
    fn get(&self, clip: Arc<Clip>) -> Arc<Waveform> {
        let key = Arc::as_ptr(&clip) as usize;
        let slot = {
            let mut map = self.by_clip.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            map.retain(|_, slot| Arc::strong_count(slot) > 1 || slot.try_lock().is_ok_and(|wave| wave.strong_count() != 0));
            Arc::clone(map.entry(key).or_default())
        };
        let mut known = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(wave) = known.upgrade() {
            // The live waveform itself holds the clip, so the address cannot
            // have been reused by a new decode or another kit.
            debug_assert!(Arc::ptr_eq(wave.clip(), &clip));
            return wave;
        }
        let wave = Arc::new(Waveform::new(clip));
        *known = Arc::downgrade(&wave);
        wave
    }
}

fn resolve_waveform(
    library: &MediaLibrary,
    summaries: &Waveforms,
    source: ClipSource,
    previous: Option<Arc<Waveform>>,
    wait: &AuditionWait,
) -> Result<Arc<Waveform>, String> {
    let clip = match source {
        ClipSource::Media(media) => decode_recording(library, &media, wait),
        ClipSource::Named { kit, sound, params } => {
            let media = resolve_named(&kit, &sound, &params)?;
            drop(kit);
            decode_recording(library, &media, wait)
        }
        ClipSource::CampaignEvolved { sounds, tag, language, row } => decode_campaign_evolved(library, sounds, &tag, language.as_deref(), row),
        ClipSource::Nothing(reason) => return Err(reason.to_string()),
    }?;
    let waveform = previous.filter(|wave| Arc::ptr_eq(wave.clip(), &clip)).unwrap_or_else(|| summaries.get(clip));
    if waveform.clip().samples.failed() {
        return Err("could not read temporary PCM storage".into());
    }
    Ok(waveform)
}

/// No job identity keeps a kit or a mounted container alive.
fn source_language(source: &ClipSource) -> Option<Option<Arc<str>>> {
    match source {
        ClipSource::Named { params, .. } => Some(params.language.clone()),
        ClipSource::CampaignEvolved { language, .. } => Some(language.clone()),
        ClipSource::Media(planned) => match &planned.media.source {
            MediaSource::Fmod { .. } if planned.localized == Some(false) => None,
            MediaSource::Fmod { language, .. }
            | MediaSource::WwiseEvent { language, .. }
            | MediaSource::Wem { language, .. } => Some(language.clone()),
            MediaSource::InTag { .. } => Some(planned.media.stamp.language.clone()),
            MediaSource::Synthetic { .. } => None,
        },
        ClipSource::Nothing(_) => None,
    }
}

struct PendingPlay {
    _cancel: Option<CancelAudition>,
    id: u64,
    owner: Option<SoundOwner>,
    clip: Option<String>,
    label: String,
    language: Option<Option<Arc<str>>>,
    start: Option<f64>,
    opening: bool,
    /// Present when the voice is new; resuming a loaded voice uses that voice.
    prepared: Option<PreparedPlay>,
}

struct PreviewEntry {
    _cancel: Option<CancelAudition>,
    preview: Preview,
    request: u64,
    language: Option<Option<Arc<str>>>,
}

enum AudioDone {
    Play { request: u64, decoded: Result<PreparedPlay, String> },
    Preview { request: u64, owner: SoundOwner, decoded: Result<Arc<Waveform>, String> },
    Output { request: u64, opened: Result<Output, String> },
    Extracted(Status),
}

struct AudioJobs {
    summaries: Arc<Waveforms>,
    send: Sender<AudioDone>,
    receive: Receiver<AudioDone>,
    #[cfg(test)]
    running: usize,
}

impl Default for AudioJobs {
    fn default() -> Self {
        let (send, receive) = mpsc::channel();
        Self {
            summaries: Arc::default(),
            send,
            receive,
            #[cfg(test)]
            running: 0,
        }
    }
}

#[derive(Default)]
pub(super) struct AudioState {
    voice: Option<Voice>,
    looping: bool,
    speed: Speed,
    volume: Volume,
    pub(super) language: Option<String>,
    pub(super) pending: VecDeque<SoundRequest>,
    pub(super) status: Option<Status>,
    status_owner: Option<SoundOwner>,
    previews: HashMap<SoundOwner, PreviewEntry>,
    regions: HashMap<SoundOwner, (String, (f64, f64))>,
    play: Option<PendingPlay>,
    next_request: u64,
    release_at: Option<std::time::Instant>,
    jobs: AudioJobs,
    scene: scene::SceneAudio,
    #[cfg(test)]
    benchmark_output: bool,
    #[cfg(test)]
    silent_output: bool,
}

impl AudioState {
    /// The current playback volume (linear, `0.0..=VOLUME_LIMIT`), for the UI slider.
    pub(super) fn volume(&self) -> f32 {
        self.volume.0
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

    /// Whether a sound is playing.
    pub(super) fn is_playing(&self) -> bool {
        self.voice.as_ref().is_some_and(Voice::is_playing)
    }

    /// Under test, load a sound for `owner` paused `fraction` of the way
    /// through, with no output: its tab's preview when it has one, else a
    /// tone. For screenshots of the players.
    #[cfg(all(test, any(target_os = "macos", windows)))]
    pub(super) fn load_paused_for_shot(&mut self, owner: SoundOwner, fraction: f64) {
        let waveform = match self.preview_for(&owner).map(|preview| &preview.state) {
            Some(PreviewState::Ready(waveform)) => waveform.clone(),
            _ => Arc::new(Waveform::new(waveform::clip_of(
                (0..44_100)
                    .map(|i| ((i as f32 * 0.05).sin() * 8000.0 * ((i as f32 * 0.0003).sin().abs())) as i16)
                    .collect(),
                1,
                22_050,
            ))),
        };
        let voice = Voice::new(PreparedPlay::new(waveform).unwrap(), "shot".to_owned(), Some(owner), None, self.looping, self.speed.0);
        voice.seek((voice.frames() as f64 * fraction) as u64);
        self.voice = Some(voice);
    }

    /// The sound loaded for playing and the tab it belongs to, for the mini
    /// player. A sound with no tab has none.
    pub(super) fn now_playing(&self) -> Option<(SoundOwner, PlaybackView)> {
        let voice = self.voice.as_ref()?;
        Some((voice.owner.clone()?, voice.view()))
    }
    /// The requesting tab's preview, for its player.
    pub(super) fn preview_for(&self, owner: &SoundOwner) -> Option<&Preview> {
        self.previews.get(owner).map(|entry| &entry.preview)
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
    fn forget_auditions(&mut self, is_closed: impl Fn(&SoundOwner) -> bool) {
        let before = self.previews.len() + usize::from(self.voice.is_some()) + usize::from(self.play.is_some());
        let closed = |owner: &Option<SoundOwner>| owner.as_ref().is_some_and(&is_closed);
        if self.play.as_ref().is_some_and(|play| closed(&play.owner)) {
            self.cancel_play();
        }
        if self.voice.as_ref().is_some_and(|voice| closed(&voice.owner)) {
            self.voice = None;
        }
        if closed(&self.status_owner) {
            self.status = None;
            self.status_owner = None;
        }
        self.pending.retain(|request| !closed(&request.owner));
        self.previews.retain(|owner, _| !is_closed(owner));
        self.regions.retain(|owner, _| !is_closed(owner));
        if before > 0 && self.previews.is_empty() && self.voice.is_none() && self.play.is_none() {
            self.release_at = Some(std::time::Instant::now() + Duration::from_secs(10));
        }
    }

    pub(super) fn follow_tabs(&mut self, is_open: impl Fn(&SoundOwner) -> bool) {
        self.forget_auditions(|owner| !is_open(owner));
        self.scene.follow_tabs(|key| is_open(&SoundOwner { kit: key.kit, key: key.key.clone() }));
    }

    #[cfg(test)]
    pub(in crate::app) fn start_benchmark_output(&mut self) {
        self.benchmark_output = true;
        self.cancel_play();
        self.voice = None;
    }

    #[cfg(test)]
    pub(in crate::app) fn benchmark_audio(&self) -> (usize, usize, u64) {
        self.scene.benchmark_audio()
    }

    #[cfg(test)]
    pub(in crate::app) fn benchmark_media(&self) -> blam_audio::media::MediaStats {
        self.scene.benchmark_media()
    }

    #[cfg(test)]
    pub(in crate::app) fn benchmark_pressure(&self) -> (blam_audio::media::library::MediaPressure, (u64, u64, usize)) {
        self.scene.benchmark_pressure()
    }

    pub(super) fn process_scene(&mut self, ctx: &egui::Context, prefs: &mut scene::SceneSoundPrefs) {
        publisher::set_language(ctx, self.language.as_deref());
        #[cfg(test)]
        if self.benchmark_output {
            self.scene.process_benchmark(ctx, prefs);
            return;
        }
        self.scene.process(ctx, prefs);
    }

    pub(super) fn process(&mut self, ctx: &egui::Context) {
        if let Some(closed) = CeSounds::take_closed() {
            crate::app::model_preview::load::job::drop_off_thread(closed, 0);
        }
        // Stop, selection changes and a seek after Play must be seen before a
        // ready reply can commit that play to an output sink.
        while let Some(request) = self.pending.pop_front() {
            self.process_request(request, ctx);
        }
        while let Ok(done) = self.jobs.receive.try_recv() {
            self.apply_job(done, ctx);
        }
        if let Some(deadline) = self.release_at {
            if self.play.is_some() || self.voice.is_some() || !self.previews.is_empty() {
                self.release_at = None;
            } else if std::time::Instant::now() >= deadline {
                self.release_at = None;
                scene::release_unused_auditions(ctx);
            } else {
                ctx.request_repaint_after(deadline.saturating_duration_since(std::time::Instant::now()));
            }
        }
        if self.speed.0 > 0.0 && self.voice.as_ref().is_some_and(|voice| voice.owner.is_some()) && self.is_playing() {
            pace::pace(ctx, Pace::Sound);
        }
    }

    fn set_status(&mut self, owner: Option<SoundOwner>, status: Status) {
        self.status = Some(status);
        self.status_owner = owner;
    }

    fn replace_voice(&mut self, voice: Option<Voice>, ctx: &egui::Context) {
        if let Some(owner) = self.voice.as_ref().and_then(|voice| voice.owner.as_ref())
            && voice.as_ref().and_then(|voice| voice.owner.as_ref()) != Some(owner)
        {
            crate::app::editor::forget_audition_deck(ctx, owner);
        }
        self.voice = voice;
    }

    fn cancel_play(&mut self) {
        if let Some(play) = self.play.take()
            && play.owner == self.status_owner
            && self.status.as_ref().is_some_and(|status| status.text() == decoding_status(&play.label))
        {
            self.status = None;
            self.status_owner = None;
        }
    }

    fn process_request(&mut self, request: SoundRequest, ctx: &egui::Context) {
        let SoundRequest { owner, clip, preview, action } = request;
        if preview {
            if let (Some(owner), Some(clip), SoundAction::Play { source, .. }) = (owner, clip, action) {
                self.start_preview(owner, clip, source, ctx);
            }
            return;
        }

        let owns_voice = self.voice.as_ref().is_some_and(|voice| voice.owner == owner);
        match action {
            SoundAction::Play { source, label } => self.start_play(owner, clip, source, label, ctx),
            SoundAction::SetVolume(volume) => {
                if volume.is_finite() {
                    self.volume = Volume(volume.clamp(0.0, VOLUME_LIMIT));
                    if let Some(sink) = self.voice.as_ref().and_then(|voice| voice.sink.as_ref()) {
                        sink.set_volume(self.volume.0);
                    }
                }
            }
            SoundAction::SetSpeed(speed) => {
                if speed.is_finite() {
                    self.speed = Speed(speed.clamp(0.0, SPEED_LIMIT));
                    if let Some(voice) = &self.voice {
                        voice.shared.speed.store(self.speed.0.to_bits(), Ordering::Relaxed);
                    }
                }
            }
            SoundAction::SetLooping(looping) => {
                self.looping = looping;
                if let Some(voice) = &self.voice {
                    voice.shared.looping.store(looping, Ordering::Relaxed);
                }
            }
            SoundAction::SetLanguage(language) => {
                let changes = |chosen: &Option<Option<Arc<str>>>| {
                    chosen.as_ref().is_some_and(|chosen| chosen.as_deref() != language.as_deref())
                };
                if self.play.as_ref().is_some_and(|play| play.owner == owner && changes(&play.language)) {
                    self.cancel_play();
                }
                if let Some(owner) = &owner
                    && self.previews.get(owner).is_some_and(|entry| changes(&entry.language))
                {
                    self.previews.remove(owner);
                }
                self.language = language;
            }
            SoundAction::FallbackLanguage(language) => {
                self.language = language;
                return;
            }
            SoundAction::SelectClip => {
                if self.play.as_ref().is_some_and(|play| play.owner == owner && play.clip != clip) {
                    self.cancel_play();
                }
                if let Some(owner) = &owner
                    && self.preview_for(owner).is_some_and(|preview| Some(preview.clip.as_str()) != clip.as_deref())
                {
                    self.previews.remove(owner);
                }
            }
            SoundAction::Stop => {
                let cancel = self.play.as_ref().is_some_and(|play| play.owner == owner);
                if cancel {
                    self.cancel_play();
                }
                if let Some(voice) = self.voice.as_mut().filter(|_| owns_voice) {
                    voice.stop();
                }
                if cancel || owns_voice {
                    self.set_status(owner, Status::info("stopped"));
                }
            }
            SoundAction::TogglePause => {
                if let Some(voice) = self.voice.as_ref().filter(|_| owns_voice) {
                    if voice.is_playing() {
                        voice.pause();
                    } else if self.play.as_ref().is_some_and(|play| play.owner == owner && play.opening) {
                        self.cancel_play();
                    } else {
                        self.resume(ctx);
                    }
                }
            }
            SoundAction::Seek(seconds) => {
                if let Some(play) = self.play.as_mut().filter(|play| {
                    play.owner == owner && (clip.is_none() || play.clip == clip)
                }) {
                    play.start = Some(seconds);
                } else if let Some(voice) = self.voice.as_ref().filter(|voice| {
                    owns_voice && (clip.is_none() || voice.clip.as_deref() == clip.as_deref())
                }) {
                    seek_voice(voice, seconds);
                }
            }
            SoundAction::SetRegion(region) => {
                if let (Some(owner), Some(clip)) = (owner, clip) {
                    match region {
                        Some(region) => {
                            self.regions.insert(owner, (clip.clone(), region));
                        }
                        None => {
                            self.regions.remove(&owner);
                        }
                    }
                    if let Some(voice) = self.voice.as_ref().filter(|voice| {
                        owns_voice && voice.clip.as_deref() == Some(clip.as_str())
                    }) {
                        voice.set_region(region);
                    }
                }
            }
        }
        ctx.request_repaint();
    }

    fn start_preview(&mut self, owner: SoundOwner, clip: String, source: ClipSource, ctx: &egui::Context) {
        self.next_request += 1;
        let request = self.next_request;
        let language = source_language(&source);
        let previous = self.preview_waveform(Some(&owner), Some(&clip));
        let state = match &source {
            ClipSource::Nothing(reason) => PreviewState::Failed(reason.to_string()),
            _ => PreviewState::Pending,
        };
        let pending = matches!(state, PreviewState::Pending);
        let (cancel, wait) = audition_wait();
        self.previews.insert(owner.clone(), PreviewEntry { preview: Preview { clip, state }, request, language, _cancel: Some(cancel) });
        if pending {
            let library = scene::library(ctx);
            let summaries = Arc::clone(&self.jobs.summaries);
            let for_error = owner.clone();
            self.spawn_job(ctx,
                move || AudioDone::Preview { request, owner, decoded: resolve_waveform(&library, &summaries, source, previous, &wait) },
                move |error| AudioDone::Preview { request, owner: for_error, decoded: Err(error) },
            );
        }
        ctx.request_repaint();
    }

    fn preview_waveform(&self, owner: Option<&SoundOwner>, clip: Option<&str>) -> Option<Arc<Waveform>> {
        let preview = self.preview_for(owner?)?;
        if Some(preview.clip.as_str()) != clip {
            return None;
        }
        match &preview.state {
            PreviewState::Ready(waveform) => Some(waveform.clone()),
            PreviewState::Failed(_) | PreviewState::Pending => None,
        }
    }

    fn start_play(
        &mut self,
        owner: Option<SoundOwner>,
        clip: Option<String>,
        source: ClipSource,
        label: String,
        ctx: &egui::Context,
    ) {
        self.cancel_play();
        if let ClipSource::Nothing(reason) = source {
            self.set_status(owner, Status::warning(reason.to_string()));
            return;
        }
        self.next_request += 1;
        let request = self.next_request;
        let previous = self.preview_waveform(owner.as_ref(), clip.as_deref());
        self.set_status(owner.clone(), Status::info(decoding_status(&label)));
        let (cancel, wait) = audition_wait();
        self.play = Some(PendingPlay {
            _cancel: Some(cancel),
            id: request, owner, clip, label, language: source_language(&source),
            start: None, opening: false, prepared: None,
        });
        let library = scene::library(ctx);
        let summaries = Arc::clone(&self.jobs.summaries);
        self.spawn_job(ctx,
            move || AudioDone::Play { request, decoded: resolve_waveform(&library, &summaries, source, previous, &wait).and_then(PreparedPlay::new) },
            move |error| AudioDone::Play { request, decoded: Err(error) },
        );
    }

    fn resume(&mut self, ctx: &egui::Context) {
        let Some(voice) = &self.voice else { return };
        if let Some(reason) = voice.unplayable() {
            self.set_status(voice.owner.clone(), Status::warning(reason));
            return;
        }
        let reuse = voice.sink.as_ref().filter(|sink| !sink.empty()).map(|_| voice.endpoint);
        self.next_request += 1;
        let play = PendingPlay {
            _cancel: None,
            id: self.next_request, owner: voice.owner.clone(), clip: voice.clip.as_deref().map(str::to_owned),
            label: voice.label.to_string(), language: None,
            start: None, opening: false, prepared: None,
        };
        self.cancel_play();
        self.play = Some(play);
        self.open_output(reuse, ctx);
    }

    fn open_output(&mut self, reuse: Option<u64>, ctx: &egui::Context) {
        let Some(play) = &mut self.play else { return };
        play.opening = true;
        let request = play.id;
        #[cfg(test)]
        {
            let _ = output_thread;
            let opened = if reuse == Some(1) {
                Ok(Output::Reuse)
            } else if self.silent_output {
                Ok(Output::Opened { sink: Sink::new_idle().0, endpoint: 1 })
            } else {
                Err("no audio output device".to_owned())
            };
            self.apply_job(AudioDone::Output { request, opened }, ctx);
        }
        #[cfg(not(test))]
        {
            let job = OutputRequest { request, reuse, reply: self.jobs.send.clone(), ctx: ctx.clone() };
            if output_thread().send(job).is_err() {
                self.apply_job(AudioDone::Output { request, opened: Err("audio output thread stopped".to_owned()) }, ctx);
            }
        }
    }

    fn apply_job(&mut self, done: AudioDone, ctx: &egui::Context) {
        #[cfg(test)]
        if !matches!(&done, AudioDone::Output { .. }) {
            self.jobs.running -= 1;
        }
        match done {
            AudioDone::Preview { request, owner, decoded } => {
                if let Some(entry) = self.previews.get_mut(&owner).filter(|entry| entry.request == request) {
                    entry._cancel = None;
                    entry.preview.state = match decoded {
                        Ok(waveform) => PreviewState::Ready(waveform),
                        Err(error) => PreviewState::Failed(error),
                    };
                }
            }
            AudioDone::Play { request, decoded } => {
                if let Some(play) = self.play.as_mut().filter(|play| play.id == request) {
                    play._cancel = None;
                    self.finish_decode(decoded, ctx);
                }
            }
            AudioDone::Output { request, opened } => {
                if let Some(play) = self.play.take_if(|play| play.id == request) {
                    self.finish_output(play, opened, ctx);
                }
            }
            AudioDone::Extracted(status) => self.set_status(None, status),
        }
    }

    fn finish_decode(&mut self, decoded: Result<PreparedPlay, String>, ctx: &egui::Context) {
        let Some(play) = &mut self.play else { return };
        if let (Some(owner), Some(clip)) = (&play.owner, &play.clip)
            && self.previews.get(owner).is_none_or(|entry| entry.request <= play.id && entry.preview.clip == *clip)
        {
            let state = match &decoded {
                Ok(prepared) => PreviewState::Ready(prepared.waveform.clone()),
                Err(error) => PreviewState::Failed(error.clone()),
            };
            self.previews.insert(owner.clone(), PreviewEntry {
                _cancel: None,
                preview: Preview { clip: clip.clone(), state },
                request: play.id,
                language: play.language.clone(),
            });
        }
        let prepared = match decoded {
            Ok(prepared) => prepared,
            Err(error) => {
                let owner = play.owner.clone();
                self.play = None;
                self.set_status(owner, Status::error(format!("decode failed: {error}")));
                return;
            }
        };
        if let Some(reason) = unplayable(&prepared.waveform) {
            let owner = play.owner.clone();
            self.play = None;
            self.replace_voice(None, ctx);
            self.set_status(owner, Status::warning(reason));
            return;
        }
        play.prepared = Some(prepared);
        self.open_output(None, ctx);
    }

    fn finish_output(&mut self, play: PendingPlay, opened: Result<Output, String>, ctx: &egui::Context) {
        let new_voice = play.prepared.is_some();
        let output = match opened {
            Ok(output) => output,
            Err(error) => {
                if new_voice {
                    self.replace_voice(None, ctx);
                }
                self.set_status(play.owner, Status::error(error));
                return;
            }
        };
        if let Some(prepared) = play.prepared {
            let voice = Voice::new(prepared, play.label.clone(), play.owner.clone(), play.clip, self.looping, self.speed.0);
            let region = voice.owner.as_ref().and_then(|owner| self.regions.get(owner))
                .filter(|(clip, _)| voice.clip.as_deref() == Some(clip.as_str())).map(|(_, region)| *region);
            voice.set_region(region);
            self.replace_voice(Some(voice), ctx);
        }
        if let Some(voice) = &mut self.voice {
            if let Some(reason) = voice.unplayable() {
                self.set_status(play.owner, Status::warning(reason));
                return;
            }
            if let Some(seconds) = play.start {
                seek_voice(voice, seconds);
            }
            voice.play(output, self.volume.0);
            if new_voice {
                let secs = voice.waveform.duration_secs();
                let message = format!("\u{25B6} {}  ({secs:.2}s)", play.label);
                let skipped = voice.waveform.clip().notes.iter().find(|note| note.contains("could not be decoded and was skipped")
                    || note.contains("could not be decoded and were skipped"));
                let status = match skipped {
                    Some(note) => Status::warning(format!("{message} — {note}")),
                    None => Status::info(message),
                };
                self.set_status(play.owner, status);
            }
        }
    }

    fn spawn_job(
        &mut self,
        ctx: &egui::Context,
        job: impl FnOnce() -> AudioDone + Send + 'static,
        on_panic: impl FnOnce(String) -> AudioDone + Send + 'static,
    ) {
        #[cfg(test)]
        { self.jobs.running += 1; }
        spawn_worker(&self.jobs.send, ctx, job, on_panic);
    }

    #[cfg(test)]
    pub(super) fn wait_for_audio_jobs(&mut self) {
        let ctx = egui::Context::default();
        while self.jobs.running > 0 {
            let Ok(done) = self.jobs.receive.recv() else { break };
            self.apply_job(done, &ctx);
        }
    }

    pub(super) fn run_extract(&mut self, request: ExtractRequest, ctx: &egui::Context) {
        let library = scene::library(ctx);
        self.set_status(None, Status::info(format!("extracting {}\u{2026}", request.label)));
        self.spawn_job(ctx,
            move || AudioDone::Extracted(extract_batch(request, &library)),
            |error| AudioDone::Extracted(Status::error(format!("extraction failed: {error}"))),
        );
    }
}

fn seek_voice(voice: &Voice, seconds: f64) {
    let rate = f64::from(voice.waveform.clip().sample_rate);
    voice.seek((seconds.max(0.0) * rate) as u64);
}

fn decoding_status(label: &str) -> String {
    format!("decoding {label}\u{2026}")
}

/// What the sound player can be asked to do.
pub(in crate::app) enum AudioCommand {
    /// Queue what a pane's sound controls asked for, in order.
    Queue(VecDeque<SoundRequest>),
}

impl super::Baboon {
    /// End audition ownership at a committed close, even if no UI pass follows.
    /// `None` closes every audition in the kit.
    pub(in crate::app) fn close_auditions(&mut self, kit: KitId, key: Option<&str>) {
        let matches = |candidate: &str| key.is_none_or(|key| key == candidate);
        self.audio.forget_auditions(|owner| owner.kit == kit && matches(&owner.key));
        crate::app::editor::forget_closed_audition_players(&self.egui_ctx, |owner_kit, tag| {
            owner_kit != Some(kit) || !matches(tag)
        });
    }

    pub(in crate::app) fn apply_audio_command(&mut self, command: AudioCommand) {
        match command {
            AudioCommand::Queue(requests) => {
                let kits = &self.model.kits;
                self.audio.pending.extend(requests.into_iter().filter(|request| {
                    request.owner.as_ref().is_none_or(|owner| {
                        kits.iter().any(|kit| kit.id == owner.kit && kit.open_tabs.contains(&owner.key))
                    })
                }));
            }
        }
    }
}

#[cfg(test)]
mod tests;
