//! Scene sound: where the previews, the sound engine and the output device
//! meet (Baboon `docs/unified-sound-engine.md` §10).
//!
//! The engine decides what plays (`blam_sim::sound::sound_world::SoundWorld`,
//! one per preview page) and plays it (`blam_audio`: one session on its own
//! render thread, mixing every world into a bounded ring). This module is
//! the host side of both, in three parts:
//!
//! - **The hub** ([`SceneAudioHub`], in egui's memory): the settings, the
//!   media library the clip player shares ([`library`]), what each page's
//!   plan read, and the last answer about each page. The UI thread talks to
//!   it and never waits for sound.
//! - **The runtime** ([`Runtime`]): one thread that owns the worlds, the
//!   render thread's control and the output device. It starts with the first
//!   plan of a page while scene sound is on. It tops the loops' queues up by
//!   itself, so sound asks for no frame of the app: a card that shows what
//!   is heard does ([`draw_scene_sound`]).
//! - **The cards** ([`draw_scene_sound`], [`draw_object_sounds`]).
//!
//! # What a page does
//!
//! `super::publisher::SceneSound` is the one user of the hub's methods:
//!
//! - [`SceneAudioHub::publish`] once an app frame, with the plan drawn in
//!   every tick. A tick that brings another plan than its world has
//!   reconciles the world into it first.
//! - [`SceneAudioHub::plan_started`] with the job that reads a plan, then
//!   [`SceneAudioHub::plan_landed`] or [`SceneAudioHub::plan_failed`].
//! - [`SceneAudioHub::take_dirty`] and [`SceneSoundPrefs::needs_plan`]: a
//!   new plan is due.
//! - [`SceneAudioHub::view`] for the cards and overlays,
//!   [`SceneAudioHub::retire`] when the page goes.
//!
//! The cards ask `SceneSound` for `view(ctx)`, give it `audition(..)`, and
//! read `objects()` (the `LevelObjects` of the plan drawn) and
//! `auditioned(object)` (the clip it plays for the user).
//!
//! # One turn of the runtime
//!
//! [`Runtime::turn`]: the session's feedback first, into the world each
//! request belongs to; then what the app sent, in the order it was sent, so
//! that a page's ticks of the old plan go before the plan that replaces it
//! and a tick follows its own plan; then focus, pause and gain; then the
//! batches; then the output device; then the views.
//!
//! - **Focus** (§10.2): one page is audible. The page whose pane has the
//!   keyboard focus claims it when it publishes; one the app draws frames
//!   without loses it after [`FOCUS_LINGER_SECONDS`]. Every other world is
//!   suspended (`SoundWorld::set_paused`: the session ramps it to silence
//!   and freezes its transport, phase kept); an explicit pause (Animate off)
//!   does the same. Mute and volume are the scene buses' gain
//!   (`SetBusGain`), never the audition's. A pinned world keeps the focus
//!   whatever claims it, until it is unpinned or its tab closes.
//! - **Nothing is dropped** ([`Outbox`]): every batch reaches the session in
//!   its world's order. While the session's queue is full the batches wait,
//!   unbounded; a waiting world's batches merge where the later batch
//!   doesn't use its starting cursor (superseded listener updates coalesce).
//!   A batch the session handed back is sent again ahead of the later ones,
//!   re-sequenced so it is never `Stale` (`dispatch-restore.md`: "do not
//!   mark a request delivered before it enters the queue"; the game drains
//!   and retries, it never discards).
//! - **One end** ([`Runtime::retire`]): scene sound turned off, a tab or its
//!   kit closed, a page that shows another tag. The world fades out while a
//!   device plays it and ends at once where none does; the session forgets
//!   what only that world registered.
//! - **One output.** The session's ring is read by **one** continuous rodio
//!   [`Source`] (`f32`, 48 kHz, in the endpoint's layout: stereo, quad, 5.1
//!   or 7.1 from the stream's channel count) on a stream of the system's
//!   default device, opened by the first audible batch. It zero-fills when
//!   the ring is short; it is never a per-emitter sink. When the stream is
//!   opened anew (a new default device, a lost one) the session is told the
//!   endpoint changed, so blocks rendered for the old one are dropped. The
//!   stream is closed when no page was to be heard (all paused or hidden)
//!   for [`OUTPUT_IDLE_SECONDS`], and the session with its threads ends once
//!   no page is left.
//!
//! The Sound Player's explicit audition is untouched: it keeps its own voice
//! and stream, and stopping it never stops the scene (§10.2).

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use blam_audio::diagnostics::StateCounts;
use blam_audio::media::{LibraryConfig, MediaLibrary, MediaService};
use blam_audio::session::{AudioSession, SessionConfig, UnacceptedBatch, UnacceptedReason};
use blam_audio::transport::{AudioControl, AudioOutput, TransportConfig, spawn_render_thread};
use blam_audio::{MIX_RATE, OutputLayout};
use blam_sim::animations::clip_poses::ObjectClips;
use blam_sim::game::game_time::AUTHORED_TICK_RATE;
use blam_sim::game::world_clock::{Step, StepEvents, TickTime};
use blam_sim::objects::object_placement::ObjectIndex;
use blam_sim::physics::collisions::ObjectColliders;
use blam_sim::sound::game_sound::{AnimationClip, DeviceSounds, device_arrival_ticks};
use blam_sim::sound::sound_commands::{BatchScope, Bus, FirstPersonArm, ListenerState, PlaybackFeedback, SilenceReason, SoundBatch, SoundOp, SoundSettings};
use blam_sim::sound::sound_environment_definitions::ListenerCluster;
use blam_sim::sound::sound_ids::WorldId;
use blam_sim::sound::sound_scene::{PlanId, PlannedOwner, SoundPlan, SourceOwner};
use blam_sim::sound::sound_world::{Audition, OwnerPose, SoundStep, SoundWorld, WORLD_RETIRE_FADE_MS, WorldSnapshot};
use blam_tags::game::GameId;
use blam_tags::{ChangedParts, TagChange, TagReadList};
use eframe::egui;
use rodio::cpal::traits::HostTrait;
use rodio::{DeviceTrait, Source};

use super::Engine;
use super::publisher::{SceneAudition, SceneSound};
use crate::app::kits::kit::KitId;
use crate::app::ui_kit::CheckboxUi as _;
use crate::app::ui_kit::pace::answer;
use crate::app::ui_kit::{Pace, pace};

/// How long a focused page that is no longer drawn keeps the focus, seconds.
pub(in crate::app) const FOCUS_LINGER_SECONDS: f64 = 0.5;
/// How often the details a card reads are made anew, seconds.
const VIEW_INTERVAL_SECONDS: f64 = 0.2;
/// How long after its last tick a page's details are still made anew,
/// seconds: without a frame of the app nobody sees them.
const DETAIL_SECONDS: f64 = 1.0;
/// How often the runtime looks for feedback while something plays: the
/// worlds keep at least two pieces or 250 ms ahead (spec §2.3), so this
/// stays well under that.
const TURN: Duration = Duration::from_millis(20);
/// How often it looks while it only waits: for a device to come back, or for
/// the time to let go of one.
const SLOW_TURN: Duration = Duration::from_millis(250);
/// How often the output device is checked (the default may change), seconds.
const DEVICE_CHECK_SECONDS: f64 = 1.0;
/// How long the output stays open while no page is to be heard, seconds. An
/// open stream keeps the device and, on macOS, the whole machine awake.
const OUTPUT_IDLE_SECONDS: f64 = 10.0;
/// How long the session and its output outlive the last world, seconds: its
/// fade ([`WORLD_RETIRE_FADE_MS`]) and what the ring still holds.
const RETIRE_LINGER_SECONDS: f64 = 0.5;
/// How long the attached scene source may go unread before its stream counts
/// as lost, seconds: a stream error rodio reports only to its own callback,
/// or an endpoint the OS invalidated (WASAPI stops calling back), leaves the
/// source unread. Several device checks, so one late check is not a loss.
const OUTPUT_STALL_SECONDS: f64 = 3.0;
/// Reopen attempts before recovery stops and waits for a new endpoint or the
/// card's Retry (`wwise-reset.md`: H4 / H2AMP's sink arms a budget of 200
/// output checks and tries a replacement every 20th, ten attempts, then
/// stays on the fallback until a fresh reset rearms it; check and retry
/// `0x14138f040` / `0x14138c6f0`).
pub(in crate::app) const OUTPUT_RETRY_ATTEMPTS: u32 = 10;
/// The wait after the first failed open, seconds; it doubles with each
/// failure up to [`OUTPUT_RETRY_MAX_SECONDS`] (a preview policy: the native
/// interval counts output checks, which the preview has no fixed rate of).
const OUTPUT_RETRY_FIRST_SECONDS: f64 = 1.0;
/// The longest wait between reopen attempts, seconds.
const OUTPUT_RETRY_MAX_SECONDS: f64 = 30.0;
/// The gain of a muted scene, dB.
const MUTED_DB: f32 = -96.0;
/// The scene volume's range (linear).
pub(in crate::app) const MAX_SCENE_VOLUME: f32 = 2.0;
/// How long a bus change ramps, milliseconds.
const BUS_RAMP_MS: f32 = 50.0;
/// Frames the scene source reads from the ring at once (in any layout).
const SOURCE_FRAMES: usize = 256;
/// The buses the scene volume and mute act on: every scene bus, never the
/// audition's.
const SCENE_BUSES: [Bus; 4] = [Bus::Scene, Bus::Ambience, Bus::Dialogue, Bus::Music];
/// The status line when one of sound's threads ended by itself.
const STOPPED: &str = "Scene sound stopped after an internal error. Switch it off and on to start it again.";

// ---------------------------------------------------------------------------
// Preferences

/// The scene sound preview settings (spec §10.2), as the preferences keep
/// them. Every one is a preview input, never a game default.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) struct SceneSoundPrefs {
    /// Scene sound is on by default. `prefs.json` always writes the key
    /// once saved, so a stored `false` (turned off) stands, and only a
    /// missing one takes the default.
    pub(in crate::app) enabled: bool,
    /// Halo 2: play the remastered sounds (off: legacy audio).
    pub(in crate::app) h2_remastered: bool,
    /// Units are player controlled (off: a placed object).
    pub(in crate::app) player_controlled: bool,
    /// The ground material footsteps play on, by name; `None`: footsteps
    /// report `InputUnavailable`.
    pub(in crate::app) footstep_material: Option<String>,
    /// The scene buses' volume, linear (`0..=MAX_SCENE_VOLUME`).
    pub(in crate::app) volume: f32,
    /// Mute the scene (its transport keeps running).
    pub(in crate::app) muted: bool,
    /// Play the cues a scrub passes over (off: a scrub is a seek and fires
    /// nothing, spec §4.3).
    pub(in crate::app) frame_audition: bool,
    /// Halo 3, ODST, Reach: whether the listener is underwater (Automatic:
    /// the level's water volumes at the camera, `SoundStep::underwater`
    /// `None`; a standalone object has none and is dry).
    pub(in crate::app) listener_underwater: PreviewOverride,
    /// ODST: whether it rains at the listener (Automatic: the level's
    /// atmosphere `Raining` flag at the camera's cluster,
    /// `SoundStep::raining` `None`; a standalone object is dry).
    pub(in crate::app) raining: PreviewOverride,
    /// The standalone object is viewed from its own first-person camera
    /// (`SoundSettings::first_person`).
    pub(in crate::app) first_person: bool,
    /// Which dual-wielded weapon the first-person view's channel plays
    /// (`SoundSettings::first_person_arm`).
    pub(in crate::app) first_person_arm: FirstPersonArm,
}

/// A preview override of a state the level may know (spec §10.2: "labeled
/// as preview overrides"): the level's own answer, or forced either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub(in crate::app) enum PreviewOverride {
    /// The level's own state (none: off).
    #[default]
    Automatic,
    On,
    Off,
}

impl PreviewOverride {
    /// The state a step carries: forced, else the host's `automatic`
    /// answer (`None`: let the world find it, or unknown).
    pub(in crate::app) fn resolve(self, automatic: Option<bool>) -> Option<bool> {
        match self {
            PreviewOverride::Automatic => automatic,
            PreviewOverride::On => Some(true),
            PreviewOverride::Off => Some(false),
        }
    }

    fn name(self) -> &'static str {
        match self {
            PreviewOverride::Automatic => "auto",
            PreviewOverride::On => "on",
            PreviewOverride::Off => "off",
        }
    }

    fn from_name(name: Option<&str>) -> Self {
        match name.map(str::trim) {
            Some("on") => PreviewOverride::On,
            Some("off") => PreviewOverride::Off,
            _ => PreviewOverride::Automatic,
        }
    }
}

impl Default for SceneSoundPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            h2_remastered: false,
            player_controlled: false,
            footstep_material: None,
            volume: 1.0,
            muted: false,
            frame_audition: false,
            listener_underwater: PreviewOverride::Automatic,
            raining: PreviewOverride::Automatic,
            first_person: false,
            first_person_arm: FirstPersonArm::None,
        }
    }
}

impl SceneSoundPrefs {
    /// The settings as `prefs.json` stores them (`scene_sound`); anything
    /// missing or malformed takes its default.
    pub(in crate::app) fn from_json(value: Option<&serde_json::Value>) -> Self {
        let defaults = Self::default();
        let Some(value) = value else { return defaults };
        let flag = |name: &str, default: bool| value.get(name).and_then(serde_json::Value::as_bool).unwrap_or(default);
        Self {
            enabled: flag("enabled", defaults.enabled),
            h2_remastered: flag("h2_remastered", defaults.h2_remastered),
            player_controlled: flag("player_controlled", defaults.player_controlled),
            footstep_material: value
                .get("footstep_material")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|material| !material.is_empty())
                .map(str::to_owned),
            volume: value
                .get("volume")
                .and_then(serde_json::Value::as_f64)
                .map(|volume| volume as f32)
                .filter(|volume| volume.is_finite())
                .unwrap_or(defaults.volume)
                .clamp(0.0, MAX_SCENE_VOLUME),
            muted: flag("muted", defaults.muted),
            frame_audition: flag("frame_audition", defaults.frame_audition),
            listener_underwater: PreviewOverride::from_name(value.get("listener_underwater").and_then(serde_json::Value::as_str)),
            raining: PreviewOverride::from_name(value.get("raining").and_then(serde_json::Value::as_str)),
            first_person: flag("first_person", defaults.first_person),
            first_person_arm: value.get("first_person_arm").and_then(serde_json::Value::as_str).map_or(defaults.first_person_arm, FirstPersonArm::from_name),
        }
    }

    /// See [`Self::from_json`].
    pub(in crate::app) fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "enabled": self.enabled,
            "h2_remastered": self.h2_remastered,
            "player_controlled": self.player_controlled,
            "footstep_material": self.footstep_material,
            "volume": self.volume,
            "muted": self.muted,
            "frame_audition": self.frame_audition,
            "listener_underwater": self.listener_underwater.name(),
            "raining": self.raining.name(),
            "first_person": self.first_person,
            "first_person_arm": self.first_person_arm.name(),
        })
    }

    /// The game rules' preview inputs, with the tab's `language`.
    pub(super) fn settings(&self, language: Option<String>) -> SoundSettings {
        SoundSettings {
            h2_remastered: self.h2_remastered,
            player_controlled: self.player_controlled,
            language,
            footstep_material: self.footstep_material.clone(),
            frame_audition: self.frame_audition,
            first_person: self.first_person,
            first_person_arm: self.first_person_arm,
            ..SoundSettings::default()
        }
    }

    /// `current` (a live world's settings) with the inputs that act on a
    /// running world without a new plan: Player controlled (the unit-state
    /// input every owner's switches read, FIXES.md tier 1 #16), frame
    /// audition, and the first-person view and its arm (read per cue and
    /// per placement). The ones a plan is read with (language, H2 edition,
    /// footstep material) are left to the plan that follows
    /// ([`Self::needs_plan`]).
    fn live_settings(&self, current: &SoundSettings) -> SoundSettings {
        SoundSettings {
            player_controlled: self.player_controlled,
            frame_audition: self.frame_audition,
            first_person: self.first_person,
            first_person_arm: self.first_person_arm,
            ..current.clone()
        }
    }

    /// The scene buses' gain, dB.
    fn bus_gain_db(&self) -> f32 {
        if self.muted || self.volume <= 0.0 {
            return MUTED_DB;
        }
        (20.0 * self.volume.log10()).max(MUTED_DB)
    }

    /// Whether a plan made with the settings `planned` is out of date: one of
    /// the inputs a plan is read with is another now. The world goes on with
    /// the new plan. Volume and mute are bus gains, and the inputs of
    /// [`Self::live_settings`] reach the running world.
    pub(super) fn needs_plan(&self, planned: &SoundSettings, language: Option<&str>) -> bool {
        planned.h2_remastered != self.h2_remastered
            || planned.footstep_material != self.footstep_material
            || planned.language.as_deref() != language
    }
}

// ---------------------------------------------------------------------------
// Identity

/// One playback instance: a preview tab, by its kit and tag key. Two panes
/// of one tab are one instance.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) struct PlaybackKey {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) key: String,
}

/// Hands out world ids: a slot and a generation. A freed slot is reused
/// with its generation bumped, so a late record for the old world never
/// matches the new one (spec §3.1).
#[derive(Debug, Default)]
pub(in crate::app) struct WorldSlots {
    generations: Vec<u32>,
    free: Vec<u32>,
}

impl WorldSlots {
    pub(in crate::app) fn allocate(&mut self) -> WorldId {
        if let Some(slot) = self.free.pop()
            && let Some(generation) = self.generations.get_mut(slot as usize)
        {
            *generation = generation.wrapping_add(1).max(1);
            return WorldId { slot, generation: *generation };
        }
        let slot = u32::try_from(self.generations.len()).unwrap_or(u32::MAX);
        self.generations.push(1);
        WorldId { slot, generation: 1 }
    }

    pub(in crate::app) fn free(&mut self, id: WorldId) {
        let current = self.generations.get(id.slot as usize).copied();
        if current == Some(id.generation) && !self.free.contains(&id.slot) {
            self.free.push(id.slot);
        }
    }
}

/// The focused playback instance after this frame. A pinned one keeps it,
/// whatever else claims it (spec §10.2: "a pinned listener overrides focus
/// until explicitly unpinned or closed"); else one that claimed focus this
/// frame wins; else the current one keeps it while it is still alive (it was
/// drawn within [`FOCUS_LINGER_SECONDS`] and its tab is open).
pub(in crate::app) fn route_focus<K: Clone + PartialEq>(current: Option<&K>, claimed: Option<&K>, current_alive: bool, pinned: Option<&K>) -> Option<K> {
    if let Some(pinned) = pinned {
        return Some(pinned.clone());
    }
    match claimed {
        Some(key) => Some(key.clone()),
        None => current.filter(|_| current_alive).cloned(),
    }
}

// ---------------------------------------------------------------------------
// What pages publish, and the answer

/// The playing clip's travel this step, in the clip's frames (30 a second),
/// **unwrapped**: `from` is where the step began (inside the clip), `to` how
/// far it ran, past the end when it looped (spec `integration.md`, "Object
/// player"). `loop_frame` is where a looping clip continues from;
/// `frame_count` for a clip that does not loop.
///
/// `from <= to` always; `reverse` says the clip travelled the interval
/// backwards (from `to` down to `from`): a scrub to an earlier frame. The
/// preview never plays a clip backwards (its speed is clamped at 0), so a
/// played interval is forward; a reverse interval's cues carry
/// `AnimationCue { reverse: true }` and land in the step in the order the
/// clip met them.
///
/// `ended`: a clip that does not loop completed naturally this step (it
/// reached its last frame and stopped; `to` is how far its time ran, which
/// can pass `frame_count`). Its frames are crossed up to `frame_count` and
/// no further, those past `to` at the step's end: the terminal
/// interval (`animation-sync.md` "Terminal and loop behavior": the channel
/// update's second range call runs to `FLT_MAX`, so the final-frame cue
/// fires once on natural completion, never on a scrub, cancel or pause;
/// audit g4:276).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) struct HeardClip {
    pub(in crate::app) name: String,
    pub(in crate::app) from: f32,
    pub(in crate::app) to: f32,
    pub(in crate::app) frame_count: f32,
    pub(in crate::app) loop_frame: f32,
    pub(in crate::app) reverse: bool,
    pub(in crate::app) ended: bool,
}

/// What the preview's clip did this step (spec §4.3).
#[derive(Debug, Clone, PartialEq, Default)]
pub(in crate::app) enum ClipMotion {
    /// Nothing played (no clip, paused, stopped).
    #[default]
    None,
    /// It played over an interval: its cues crossed fire.
    Played(HeardClip),
    /// The user scrubbed it: no cue fires, unless frame audition is on,
    /// when the frames passed over do.
    Scrubbed(HeardClip),
}

/// One tick of a page, a level's or an opened object's: everything its world
/// needs to go on. Published once an app frame ([`SceneAudioHub::publish`]).
pub(in crate::app) struct SceneTick {
    pub(in crate::app) key: PlaybackKey,
    /// The plan drawn, whose lists the positions in `owners` are of. `None`
    /// until the page has its first: the tick then only tells focus and
    /// pause.
    pub(in crate::app) plan: Option<Arc<SoundPlan>>,
    pub(in crate::app) step: Step,
    /// The preview camera.
    pub(in crate::app) listener: ListenerState,
    /// The camera jumped (a go-to, a reset).
    pub(in crate::app) listener_teleported: bool,
    pub(in crate::app) listener_cluster: ListenerCluster,
    /// The owners whose pose or values moved since the last tick.
    pub(in crate::app) owners: Vec<OwnerPose>,
    /// Every owner hidden or deleted now, sorted.
    pub(in crate::app) absent: Arc<[SourceOwner]>,
    /// Reach: the owners the game did not refresh (`SoundStep::skipped`).
    pub(in crate::app) skipped: Arc<[SourceOwner]>,
    pub(in crate::app) events: StepEvents,
    /// Halo CE: the placed objects that block sound, at their pose now.
    pub(in crate::app) colliders: Option<Arc<dyn ObjectColliders>>,
    /// `SoundStep::rain`.
    pub(in crate::app) rain: f32,
    /// What the user asked to hear since the last tick.
    pub(in crate::app) auditions: Vec<Audition>,
    /// The page is paused (Animate off).
    pub(in crate::app) paused: bool,
    /// Its pane has the keyboard focus: it claims to be the audible one.
    pub(in crate::app) focused: bool,
    /// A card or an overlay wants [`SceneView::detail`].
    pub(in crate::app) detail: bool,
}

/// What the runtime answers about a page; replaced, never changed.
#[derive(Clone)]
pub(in crate::app) struct SceneView {
    pub(in crate::app) game: Option<GameId>,
    /// The plan its world plays; 0 before the first.
    pub(in crate::app) plan: PlanId,
    pub(in crate::app) counts: Option<StateCounts>,
    pub(in crate::app) peak: f32,
    /// It has the focus. It is heard unless `paused`.
    pub(in crate::app) audible: bool,
    pub(in crate::app) paused: bool,
    /// A plan is being read.
    pub(in crate::app) preparing: bool,
    pub(in crate::app) pinned: bool,
    /// Why the last plan did not read; the one before it plays on.
    pub(in crate::app) error: Option<Arc<str>>,
    /// Only while somebody asks for it ([`SceneTick::detail`]).
    pub(in crate::app) detail: Option<SceneDetail>,
    /// The page, for the card's pin.
    key: PlaybackKey,
    /// The world, for the card's line about it.
    world: Option<WorldId>,
    underwater: bool,
}

impl SceneView {
    /// Of a page the runtime has not answered about yet.
    fn blank(key: &PlaybackKey) -> Self {
        SceneView {
            game: None,
            plan: PlanId::default(),
            counts: None,
            peak: 0.0,
            audible: false,
            paused: false,
            preparing: false,
            pinned: false,
            error: None,
            detail: None,
            key: key.clone(),
            world: None,
            underwater: false,
        }
    }
}

/// Everything the world of a page is doing, with the plan it does it by.
#[derive(Clone)]
pub(in crate::app) struct SceneDetail {
    pub(in crate::app) plan: Arc<SoundPlan>,
    pub(in crate::app) world: WorldSnapshot,
}

// ---------------------------------------------------------------------------
// The hub

/// What the hub knows of one page.
#[derive(Default)]
struct Page {
    /// It asked for a plan: its kit's sound files matter ([`kit_in_use`]).
    planned: bool,
    /// Every tag the plan that plays was made from, at the version it read.
    reads: TagReadList,
    /// What settled since the plan being read was asked for; `None`: none is
    /// being read.
    reading: Option<Vec<TagChange>>,
    /// The last plan did not read. What it read is not known then, so any
    /// change in the kit may be the one that mends it.
    failed: bool,
    /// The plan that plays is out of date.
    dirty: bool,
    error: Option<Arc<str>>,
    view: Option<Arc<SceneView>>,
    /// Published since the last [`SceneAudio::process`], and before that.
    drawn: bool,
    present: bool,
}

impl Page {
    /// Takes in changes of the kit's tags; whether a new plan became due.
    fn changed(&mut self, changes: &[TagChange]) -> bool {
        let settled: Vec<&TagChange> = changes.iter().filter(|change| change.settled).collect();
        // The plan being read may have read them already: its list says so
        // when it lands.
        if let Some(meanwhile) = &mut self.reading {
            meanwhile.extend(settled.into_iter().cloned());
            return false;
        }
        let mended = self.failed && settled.iter().any(|change| !matches!(change.parts, ChangedParts::Nothing));
        let outdated = !catch_up(&mut self.reads, &settled) || mended;
        outdated && !std::mem::replace(&mut self.dirty, true)
    }

    /// Puts what only the hub knows into the view the cards read.
    fn tell(&mut self, key: &PlaybackKey) {
        let preparing = self.reading.is_some();
        let view = self.view.get_or_insert_with(|| Arc::new(SceneView::blank(key)));
        if view.preparing != preparing || view.error != self.error {
            let view = Arc::make_mut(view);
            view.preparing = preparing;
            view.error.clone_from(&self.error);
        }
    }
}

/// Brings `reads` to the present after `changes`, oldest first. `false`: one
/// of them changed the content of a tag that was read before it.
fn catch_up(reads: &mut TagReadList, changes: &[&TagChange]) -> bool {
    let mut current = true;
    for (index, change) in changes.iter().enumerate() {
        // A version already read subsumes older changes to that tag. A
        // same-content save may advance a recorded read, but cannot add a
        // dependency on a tag the plan did not read.
        if !reads.affected_by(change)
            || changes[index + 1..].iter().any(|later| later.tag == change.tag && !reads.affected_by(later))
        {
            continue;
        }
        match change.parts {
            ChangedParts::Nothing => reads.set(&change.tag, change.to.clone()),
            ChangedParts::Fields(_) | ChangedParts::Whole => current = false,
        }
    }
    current
}

/// What the UI thread tells the runtime, in order.
enum Message {
    Tick(Box<SceneTick>),
    /// The app drew a frame without this page.
    Missing(PlaybackKey),
    Retire(PlaybackKey),
    Prefs(SceneSoundPrefs),
    /// The page that keeps the focus; `None`: no page does.
    Pin(Option<PlaybackKey>),
    /// FMOD or Wwise files changed; none named: any may have.
    BanksChanged(Vec<PathBuf>),
    ReleaseUnused,
    RetryOutput,
    End,
}

/// The way to the runtime.
#[derive(Default)]
enum RuntimeLink {
    /// No page had anything to play since scene sound was switched on.
    #[default]
    NotStarted,
    Running(Sender<Message>),
    /// The thread ended by itself (a panic, which it printed). It is started
    /// again only when scene sound is switched on anew, or a fault in one
    /// scene would start a thread every frame.
    Stopped,
}

struct HubInner {
    prefs: SceneSoundPrefs,
    /// The card changed `prefs`: the workspace copies them to the
    /// preferences.
    prefs_edited: bool,
    library: MediaLibrary,
    pages: HashMap<PlaybackKey, Page>,
    runtime: RuntimeLink,
    /// The scene's own status line (no output device, a refused batch).
    status: Option<String>,
    /// Output recovery gave up ([`OutputRecovery::exhausted`]): the card
    /// offers Retry.
    output_exhausted: bool,
    /// Tests: play through [`BenchmarkOutput`].
    #[cfg(test)]
    paced: bool,
    /// Tests: the worlds playing, their owners, and the frames consumed.
    #[cfg(test)]
    played: (usize, usize, u64),
    #[cfg(test)]
    output_counts: (u64, u64, usize),
}

impl HubInner {
    fn new() -> Self {
        HubInner {
            prefs: SceneSoundPrefs { enabled: false, ..SceneSoundPrefs::default() },
            prefs_edited: false,
            library: MediaLibrary::new(LibraryConfig::default()),
            pages: HashMap::new(),
            runtime: RuntimeLink::NotStarted,
            status: None,
            output_exhausted: false,
            #[cfg(test)]
            paced: false,
            #[cfg(test)]
            played: (0, 0, 0),
            #[cfg(test)]
            output_counts: (0, 0, 0),
        }
    }

    fn page(&mut self, key: &PlaybackKey) -> &mut Page {
        self.pages.entry(key.clone()).or_default()
    }

    /// To the runtime, if there is one.
    fn send(&mut self, message: Message) {
        if let RuntimeLink::Running(runtime) = &self.runtime
            && runtime.send(message).is_err()
        {
            self.runtime = RuntimeLink::Stopped;
            self.status = Some(STOPPED.to_owned());
        }
    }

    /// Starts the runtime's thread.
    ///
    /// It lives as long as [`SceneAudio`], the whole run of the app: on
    /// Windows cpal keeps one device list for the process, made in the COM
    /// apartment of the first thread that asked for a device, and the clip
    /// player's thread faults on it once that thread has ended.
    fn start(&mut self, ctx: &egui::Context, hub: SceneAudioHub) {
        let (sender, messages) = std::sync::mpsc::channel();
        let (ctx, prefs, library) = (ctx.clone(), self.prefs.clone(), self.library.clone());
        let started = std::thread::Builder::new()
            .name("scene-sound".to_owned())
            .spawn(move || Runtime::new(ctx, hub, prefs, library).run(&messages));
        match started {
            Ok(_) => self.runtime = RuntimeLink::Running(sender),
            Err(error) => {
                self.runtime = RuntimeLink::Stopped;
                self.status = Some(format!("Scene sound could not start: {error}"));
            }
        }
    }

    /// The runtime's answer about a page that is still there.
    fn show(&mut self, mut view: SceneView) {
        // One made just before scene sound was switched off.
        if !self.prefs.enabled {
            return;
        }
        let Some(page) = self.pages.get_mut(&view.key) else { return };
        view.preparing = page.reading.is_some();
        view.error.clone_from(&page.error);
        page.view = Some(Arc::new(view));
    }

    fn retire(&mut self, key: &PlaybackKey) {
        self.pages.remove(key);
        self.send(Message::Retire(key.clone()));
    }
}

/// See the module documentation. One per egui context; a clone is the same
/// hub.
#[derive(Clone)]
pub(super) struct SceneAudioHub(Arc<Mutex<HubInner>>);

impl SceneAudioHub {
    fn with<R>(&self, f: impl FnOnce(&mut HubInner) -> R) -> R {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Send a page's tick to its world. The runtime's thread starts with the
    /// first tick that has a plan. Nothing while scene sound is off.
    pub(super) fn publish(&self, ctx: &egui::Context, tick: SceneTick) {
        self.with(|hub| {
            if !hub.prefs.enabled {
                return;
            }
            let page = hub.page(&tick.key);
            page.drawn = true;
            // Retired by whoever had the key before (a tab closed and opened
            // again): the plan says itself what it was made from.
            if !page.planned
                && let Some(plan) = &tick.plan
            {
                page.planned = true;
                page.reads = plan.reads.clone();
            }
            match hub.runtime {
                RuntimeLink::NotStarted if tick.plan.is_none() => return,
                RuntimeLink::NotStarted => hub.start(ctx, self.clone()),
                RuntimeLink::Running(_) | RuntimeLink::Stopped => {}
            }
            hub.send(Message::Tick(Box::new(tick)));
        });
    }

    /// A job that reads a plan for `key` starts now. The due plan
    /// ([`Self::take_dirty`]) is this one.
    pub(super) fn plan_started(&self, key: &PlaybackKey) {
        self.with(|hub| {
            let page = hub.page(key);
            page.planned = true;
            page.dirty = false;
            page.reading = Some(Vec::new());
            page.tell(key);
        });
    }

    /// The plan asked for with [`Self::plan_started`] is there, made from the
    /// tags in `reads`. `false`: one of them changed meanwhile. The plan is
    /// to be thrown away, and another is due.
    pub(super) fn plan_landed(&self, key: &PlaybackKey, reads: &TagReadList) -> bool {
        self.with(|hub| {
            let page = hub.page(key);
            let meanwhile = page.reading.take().unwrap_or_default();
            let mut reads = reads.clone();
            let current = catch_up(&mut reads, &meanwhile.iter().collect::<Vec<_>>());
            if current {
                page.reads = reads;
                page.failed = false;
                page.error = None;
            } else {
                page.dirty = true;
            }
            page.tell(key);
            current
        })
    }

    /// The plan asked for with [`Self::plan_started`] did not read. The one
    /// before it plays on, and another is due when something changed since
    /// or the next time something does.
    pub(super) fn plan_failed(&self, key: &PlaybackKey, error: Arc<str>) {
        self.with(|hub| {
            let page = hub.page(key);
            let meanwhile = page.reading.take().unwrap_or_default();
            page.dirty |= meanwhile.iter().any(|change| !matches!(change.parts, ChangedParts::Nothing));
            page.failed = true;
            page.error = Some(error);
            page.tell(key);
        });
    }

    /// Whether a tag the page's plan was made from is another now, asked
    /// once: the caller starts a new plan.
    pub(super) fn take_dirty(&self, key: &PlaybackKey) -> bool {
        self.with(|hub| hub.pages.get_mut(key).is_some_and(|page| std::mem::take(&mut page.dirty)))
    }

    /// The last answer about `key`.
    pub(super) fn view(&self, key: &PlaybackKey) -> Option<Arc<SceneView>> {
        self.with(|hub| hub.pages.get(key).and_then(|page| page.view.clone()))
    }

    pub(super) fn has_page(&self, key: &PlaybackKey) -> bool {
        self.with(|hub| hub.pages.contains_key(key))
    }

    /// The page is gone, or shows another tag: its world fades out and is
    /// forgotten. A tick published later begins anew.
    pub(super) fn retire(&self, key: &PlaybackKey) {
        self.with(|hub| hub.retire(key));
    }
}

/// The context's hub. It holds scene sound off until the workspace's first
/// update hands it the preferences' settings ([`SceneAudio::process`]), so
/// a context no workspace updates (a headless shot, a test) plays nothing
/// unless it turns scene sound on.
pub(super) fn hub(ctx: &egui::Context) -> SceneAudioHub {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_insert_with(egui::Id::unique("scene-audio-hub"), || SceneAudioHub(Arc::new(Mutex::new(HubInner::new())))).clone()
    })
}

/// Whether scene sound is on.
pub(in crate::app) fn enabled(ctx: &egui::Context) -> bool {
    hub(ctx).with(|hub| hub.prefs.enabled)
}

/// The scene sound settings.
pub(in crate::app) fn prefs(ctx: &egui::Context) -> SceneSoundPrefs {
    hub(ctx).with(|hub| hub.prefs.clone())
}

/// Change the scene sound settings (a card); they reach the preferences on
/// the next update.
pub(in crate::app) fn edit_prefs(ctx: &egui::Context, edit: impl FnOnce(&mut SceneSoundPrefs)) {
    hub(ctx).with(|hub| {
        let before = hub.prefs.clone();
        edit(&mut hub.prefs);
        hub.prefs.volume = hub.prefs.volume.clamp(0.0, MAX_SCENE_VOLUME);
        if hub.prefs != before {
            hub.prefs_edited = true;
        }
    });
}

/// The process's decoders, open banks and decoded clips; the clip player
/// uses the same ones. Its threads start with the first request.
pub(in crate::app) fn library(ctx: &egui::Context) -> MediaLibrary {
    hub(ctx).with(|hub| hub.library.clone())
}

/// Audition-only sessions need not start the scene runtime. When it does
/// run, let it handle the same one-shot deadline as the last scene close.
pub(super) fn release_unused_auditions(ctx: &egui::Context) {
    let library = hub(ctx).with(|hub| {
        if matches!(hub.runtime, RuntimeLink::Running(_)) {
            hub.send(Message::ReleaseUnused);
            None
        } else {
            Some(hub.library.clone())
        }
    });
    if let Some(library) = library {
        crate::app::shell::worker::spawn_background("release inactive recordings", move || {
            library.release_inactive();
        });
    }
}

/// The scene's status line, if it has one.
pub(in crate::app) fn status(ctx: &egui::Context) -> Option<String> {
    hub(ctx).with(|hub| hub.status.clone())
}

/// Pin (or unpin) `key`'s world as the audible one: it keeps the focus
/// whatever tab claims it, until unpinned or its tab closes (spec §10.2).
pub(in crate::app) fn set_pinned(ctx: &egui::Context, key: &PlaybackKey, pinned: bool) {
    hub(ctx).with(|hub| {
        // The card shows its own click until the runtime answers.
        for (page, state) in &mut hub.pages {
            let now = pinned && page == key;
            if let Some(view) = &mut state.view
                && view.pinned != now
            {
                Arc::make_mut(view).pinned = now;
            }
        }
        hub.send(Message::Pin(pinned.then(|| key.clone())));
    });
}

/// Whether output recovery gave up (the card offers Retry).
pub(in crate::app) fn output_exhausted(ctx: &egui::Context) -> bool {
    hub(ctx).with(|hub| hub.output_exhausted)
}

/// The card's Retry: reopen the output (recovery starts again, `wwise-reset.md`:
/// an explicit reset rearms the retry budget).
pub(in crate::app) fn retry_output(ctx: &egui::Context) {
    hub(ctx).with(|hub| hub.send(Message::RetryOutput));
}

// ---------------------------------------------------------------------------
// What changed on disk and in the documents

/// Listener 10 of `Baboon::publish_changes`: marks the pages of `kit` whose
/// plan read one of the changed tags, so each asks for a new plan the next
/// time it is drawn. A save that left the content as it was only notes the
/// tag's new version; a value still being dragged is left to the settled
/// change that follows. Tags only: bank files come through
/// [`banks_changed`].
pub(in crate::app) fn tags_changed(ctx: &egui::Context, kit: KitId, changes: &[TagChange]) {
    let due = hub(ctx).with(|hub| {
        let mut due = false;
        for (_, page) in hub.pages.iter_mut().filter(|(key, _)| key.kit == kit) {
            due |= page.changed(changes);
        }
        due && hub.prefs.enabled
    });
    if due {
        ctx.request_repaint();
    }
}

/// FMOD or Wwise files of `kit` changed on disk (the watch of
/// [`sound_media_folders`]): the library closes them, voices that play from
/// them end, and their loops start again from the new files. No plan names
/// more of a bank than a place in it, so none is made anew. `files` empty:
/// events were lost, anything may have changed.
pub(in crate::app) fn banks_changed(ctx: &egui::Context, kit: KitId, files: &[PathBuf]) {
    let sources: Vec<PathBuf> = files.iter().filter(|file| is_sound_source(file)).cloned().collect();
    if sources.is_empty() && !files.is_empty() {
        return;
    }
    library(ctx).files_changed(&sources);
    hub(ctx).with(|hub| {
        if hub.pages.keys().any(|key| key.kit == kit) {
            hub.send(Message::BanksChanged(sources));
        }
    });
}

/// Whether `kit`'s scene sound is in use: scene sound is on and a page of the
/// kit has asked for a plan. The workspace watches the kit's sound media
/// folders only meanwhile ([`sound_media_folders`]).
pub(in crate::app) fn kit_in_use(ctx: &egui::Context, kit: KitId) -> bool {
    hub(ctx).with(|hub| hub.prefs.enabled && hub.pages.iter().any(|(key, page)| key.kit == kit && page.planned))
}

/// The folders beside a kit's tags folder `tags_root` holding the sound
/// media scene sound reads outside it: the FMOD banks (`<kit>/fmod/pc`,
/// `*.fsb` and `*.fsb.info`: Halo 3, ODST, Reach) and the Wwise packages
/// and banks (`<kit>/sound/pc`, `*.pck` and `*.bnk`: Halo 4, H2AMP),
/// as blam-tags finds them (`audio::fmod_bank_dir`,
/// `audio::wwise_package_dir`). The tags folder's own watch does not see
/// them (audit g1:91).
pub(in crate::app) fn sound_media_folders(tags_root: &Path) -> [PathBuf; 2] {
    [blam_tags::audio::fmod_bank_dir(tags_root), blam_tags::audio::wwise_package_dir(tags_root)]
}

/// Whether a changed file can hold sound media or sound tags: FMOD and Wwise
/// banks and packages, loose WEMs, and the classic sound tags (their media
/// is inline).
pub(in crate::app) fn is_sound_source(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_ascii_lowercase();
    if name.ends_with(".fsb.info") {
        return true;
    }
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    matches!(extension.as_str(), "fsb" | "bnk" | "pck" | "wem" | "sound" | "sound_looping" | "sound_cache_file_gestalt")
}

// ---------------------------------------------------------------------------
// The outbox

/// What one [`Outbox::send`] left behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::app) struct SendOutcome {
    /// Batches still waiting (the queue was full).
    pub(in crate::app) waiting: usize,
    /// The render thread has stopped.
    pub(in crate::app) closed: bool,
}

/// Every batch the worlds made, on its way to the session, in each world's
/// order; nothing is ever dropped for want of room (FIXES.md tier 1 #5;
/// `dispatch-restore.md`: Reach, H4 and H2AMP drain pending work and retry
/// a failed allocation, the request still runs once; "do not mark a request
/// delivered before it enters the queue").
///
/// - A new batch of a world can merge into that world's newest waiting one
///   if every op keeps the time it has in its own batch ([`continues`]).
///   Listener updates coalesce; scheduled spatial updates keep their place.
/// - A batch the session handed back (its own queue was full) is older than
///   anything waiting: it goes first.
/// - A batch is re-sequenced before it is sent so it is never older than
///   one the session already took for its world (the session refuses an
///   older one as `Stale`; an equal one it takes).
/// - A new world's title ([`Self::name`]: `AudioControl::set_world_game`,
///   Halo CE's start cadence, the per-title reverb mapping and master ramp)
///   goes before any batch: the session reads it at the world's first batch
///   (`AudioSession::set_world_game`: "call before or with the world's first
///   batch"), and it shares the batch lane, so while one waits no batch is
///   sent ([`Self::send_names`]).
#[derive(Debug, Default)]
pub(in crate::app) struct Outbox {
    pending: VecDeque<SoundBatch>,
    /// The newest `(epoch, sequence)` handed to the session, per world.
    sent: HashMap<WorldId, (u32, u64)>,
    /// Worlds' titles waiting to be named to the session, in order.
    names: VecDeque<(WorldId, GameId)>,
}

impl Outbox {
    /// Nothing waits.
    pub(in crate::app) fn is_empty(&self) -> bool {
        self.pending.is_empty() && self.names.is_empty()
    }

    /// Name `world`'s title to the session before any of its batches.
    pub(in crate::app) fn name(&mut self, world: WorldId, game: GameId) {
        self.names.push_back((world, game));
    }

    /// Hand the waiting titles to `submit` in order (it answers whether the
    /// lane took one); `true` when none waits any more, so the batches may
    /// follow.
    pub(in crate::app) fn send_names(&mut self, mut submit: impl FnMut(WorldId, GameId) -> bool) -> bool {
        while let Some(&(world, game)) = self.names.front() {
            if !submit(world, game) {
                return false;
            }
            self.names.pop_front();
        }
        true
    }

    /// Queue `batch` behind its world's earlier ones (merged into the
    /// newest waiting one where it continues it).
    pub(in crate::app) fn push(&mut self, batch: SoundBatch) {
        if batch.is_empty() {
            return;
        }
        if let Some(last) = self.pending.iter_mut().rev().find(|waiting| waiting.world == batch.world)
            && continues(last, &batch)
        {
            merge_batch(last, batch);
            return;
        }
        self.pending.push_back(batch);
    }

    /// Batches the session handed back after taking them off the channel,
    /// in the order it refused them: ahead of everything waiting.
    pub(in crate::app) fn push_returned(&mut self, returned: Vec<SoundBatch>) {
        for batch in returned.into_iter().rev() {
            if !batch.is_empty() {
                self.pending.push_front(batch);
            }
        }
    }

    /// Hand the waiting batches to `submit` in order until it is full. A
    /// world that was retired takes nothing more (its batches are dropped:
    /// its retirement ends every request it had).
    pub(in crate::app) fn send(&mut self, mut submit: impl FnMut(SoundBatch) -> Result<(), UnacceptedBatch>) -> SendOutcome {
        let mut outcome = SendOutcome::default();
        // A title still waits: it goes first (`send_names`).
        if !self.names.is_empty() {
            outcome.waiting = self.pending.len() + self.names.len();
            return outcome;
        }
        while let Some(mut batch) = self.pending.pop_front() {
            if let Some(&floor) = self.sent.get(&batch.world)
                && (batch.epoch, batch.sequence) < floor
            {
                (batch.epoch, batch.sequence) = floor;
            }
            let stamp = (batch.epoch, batch.sequence);
            let world = batch.world;
            match submit(batch) {
                Ok(()) => {
                    let sent = self.sent.entry(world).or_insert(stamp);
                    *sent = (*sent).max(stamp);
                }
                Err(UnacceptedBatch { batch, reason }) => match reason {
                    // Full; or (re-sequenced above, so only when the
                    // session took a newer batch of the world meanwhile)
                    // too old: it waits in front and goes again next time,
                    // raised to the floor the newer one set.
                    UnacceptedReason::QueueFull | UnacceptedReason::Stale => {
                        self.pending.push_front(batch);
                        break;
                    }
                    UnacceptedReason::Retired => self.forget(world),
                    UnacceptedReason::Closed => {
                        self.pending.push_front(batch);
                        outcome.closed = true;
                        break;
                    }
                },
            }
        }
        outcome.waiting = self.pending.len();
        outcome
    }

    /// Drop a retired world's waiting batches (its retirement ends every
    /// request it had) and its sequence floor.
    pub(in crate::app) fn forget(&mut self, world: WorldId) {
        self.pending.retain(|batch| batch.world != world);
        self.names.retain(|(named, _)| *named != world);
        self.sent.remove(&world);
    }

    /// Drop everything (no world is left).
    pub(in crate::app) fn clear(&mut self) {
        self.pending.clear();
        self.names.clear();
        self.sent.clear();
    }
}

/// The time by which `op` also dates the undated ops after it in its batch
/// (`AudioSession::ingest`'s cursor).
fn cursor_time(op: &SoundOp) -> Option<TickTime> {
    match op {
        SoundOp::Start { at, .. } | SoundOp::Release { at, .. } | SoundOp::PostEvent { at, .. } => Some(*at),
        _ => None,
    }
}

/// Merge only when no undated op would then take another time. The session
/// starts each batch's cursor at its `from`; a Start, Release or PostEvent
/// moves it, unless it lies past the batch's `to` (a one-shot still
/// travelling), which dates that op alone. So:
/// - the later batch must not read its initial cursor: its undated ops
///   before the first one that moves the cursor would be timed at the
///   preceding batch's;
/// - no op past its own step may fall inside the merged one: it would start
///   moving the cursor and hold back the moves and stops after it.
fn continues(waiting: &SoundBatch, next: &SoundBatch) -> bool {
    let end = TickTime::at(waiting.to.max(next.to));
    let starts_dating = |batch: &SoundBatch| batch.ops.iter().filter_map(cursor_time).any(|at| at > TickTime::at(batch.to) && at <= end);
    waiting.world == next.world
        && waiting.epoch == next.epoch
        && waiting.tick_rate == next.tick_rate
        && next.discontinuity.is_none()
        && matches!(waiting.scope, BatchScope::Delta)
        && matches!(next.scope, BatchScope::Delta)
        && next.sequence >= waiting.sequence
        && !starts_dating(waiting)
        && !starts_dating(next)
        && next
            .ops
            .iter()
            .take_while(|op| cursor_time(op).is_none_or(|at| at > TickTime::at(next.to)))
            .all(|op| {
                matches!(
                    op,
                    // Past the step's end: at their own time.
                    SoundOp::Start { .. }
                        | SoundOp::Release { .. }
                        | SoundOp::PostEvent { .. }
                        | SoundOp::RegisterMedia(_)
                        | SoundOp::Prefetch { .. }
                        | SoundOp::SetListener(_)
                        | SoundOp::LoadBanks(_)
                        | SoundOp::RestartHalo2BodyFade { .. }
                        | SoundOp::ExpireWwiseRetry { .. }
                        | SoundOp::CancelUnstarted { .. }
                )
            })
}

/// `next`'s ops after `waiting`'s; the merged batch covers both steps and
/// carries `next`'s sequence.
fn merge_batch(waiting: &mut SoundBatch, next: SoundBatch) {
    waiting.sequence = next.sequence;
    waiting.to = waiting.to.max(next.to);
    waiting.ops.extend(next.ops);
    // The session takes listeners at ingest; SetSpatial is scheduled at the
    // cursor and can be audible before a later update to the same request.
    if let Some(last_listener) = waiting.ops.iter().rposition(|op| matches!(op, SoundOp::SetListener(_))) {
        let mut index = 0;
        waiting.ops.retain(|op| {
            let keep = index == last_listener || !matches!(op, SoundOp::SetListener(_));
            index += 1;
            keep
        });
    }
}

// ---------------------------------------------------------------------------
// The output source

/// The scene's one rodio source: reads the session's ring (callback-safe,
/// zero-filled when short) until the stream it was attached to is replaced.
///
/// It plays in the session's layout, the endpoint's (research
/// `device-output.md` #8: stereo, quad, 5.1 or 7.1 from the stream's
/// channel count, [`OutputLayout::for_endpoint_channels`]); its chunk is a
/// whole number of that layout's frames, so the stream's channels never
/// drift.
struct SceneSource {
    output: Arc<AudioOutput>,
    token: Arc<AtomicU64>,
    generation: u64,
    /// Counts the chunks read ([`Mixer::reads`]): the stream plays.
    reads: Arc<AtomicU64>,
    /// Interleaved channels per frame: the layout the session renders.
    channels: u16,
    buffer: Vec<f32>,
    at: usize,
}

impl Iterator for SceneSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.at >= self.buffer.len() {
            // A newer attachment (another stream, or scene sound turned
            // off) ends this source: the ring has one reader.
            if self.token.load(Ordering::Acquire) != self.generation {
                return None;
            }
            self.output.read(&mut self.buffer);
            self.reads.fetch_add(1, Ordering::Relaxed);
            self.at = 0;
        }
        let sample = self.buffer.get(self.at).copied().unwrap_or(0.0);
        self.at += 1;
        Some(sample)
    }
}

impl Source for SceneSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn sample_rate(&self) -> u32 {
        MIX_RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// A device-paced reader of the normal render ring, with no hardware output.
#[cfg(test)]
struct BenchmarkOutput {
    stop: Sender<()>,
    worker: Option<std::thread::JoinHandle<()>>,
}

#[cfg(test)]
impl BenchmarkOutput {
    fn start(mixer: &Mixer) -> Self {
        let output = Arc::clone(&mixer.output);
        let channels = mixer.layout.channels();
        let (stop, stopped) = std::sync::mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("scene-audio-benchmark-output".to_owned())
            .spawn(move || {
                let mut buffer = vec![0.0; SOURCE_FRAMES * channels];
                let interval = Duration::from_secs_f64(SOURCE_FRAMES as f64 / f64::from(MIX_RATE));
                let mut next = Instant::now();
                loop {
                    output.read(&mut buffer);
                    let now = Instant::now();
                    next = (next + interval).max(now);
                    if stopped.recv_timeout(next - now) != Err(RecvTimeoutError::Timeout) {
                        break;
                    }
                }
            })
            .expect("start the benchmark audio sink");
        Self { stop, worker: Some(worker) }
    }
}

#[cfg(test)]
impl Drop for BenchmarkOutput {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            worker.join().expect("join the benchmark audio sink");
        }
    }
}

// ---------------------------------------------------------------------------
// Output recovery

/// What the watchdog saw of the attached stream ([`watch_output`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum OutputHealth {
    /// First look since the attachment (or the clock went back): nothing
    /// to compare yet.
    Unknown,
    /// It read since the last look.
    Playing,
    /// It read nothing for [`OUTPUT_STALL_SECONDS`].
    Stalled,
}

/// One watchdog look at the attached stream: `reads` its chunk count now,
/// `now` the time, `seen` the count last seen and when it was first seen
/// (updated here).
pub(in crate::app) fn watch_output(seen: &mut Option<(u64, f64)>, reads: u64, now: f64) -> OutputHealth {
    match *seen {
        Some((count, since)) if count == reads && now >= since => {
            if now - since >= OUTPUT_STALL_SECONDS {
                // Look again from here after the reopen.
                *seen = None;
                OutputHealth::Stalled
            } else {
                OutputHealth::Unknown
            }
        }
        Some((count, _)) if count != reads => {
            *seen = Some((reads, now));
            OutputHealth::Playing
        }
        _ => {
            *seen = Some((reads, now));
            OutputHealth::Unknown
        }
    }
}

/// Reopening the scene's output after an open failed or the stream was lost
/// (`wwise-reset.md`, audit g5:241): each failure waits longer before the
/// next attempt (from [`OUTPUT_RETRY_FIRST_SECONDS`], doubling, at most
/// [`OUTPUT_RETRY_MAX_SECONDS`]); after [`OUTPUT_RETRY_ATTEMPTS`] it gives
/// up, says so on the card and waits. A new system default endpoint, or the
/// card's Retry, starts it again (the native fallback stays until a fresh
/// reset rearms the 200-check budget). The scene itself (worlds, banks,
/// requests) never depends on the output: the session keeps them across
/// the loss.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::app) struct OutputRecovery {
    /// Failed attempts since the output last played.
    failures: u32,
    /// When the next attempt may be made.
    next_at: Option<f64>,
    /// The system default endpoint when the last attempt failed.
    failed_endpoint: Option<Option<String>>,
    last_error: Option<String>,
}

impl OutputRecovery {
    /// Recovery gave up: no attempt until a new endpoint or a Retry.
    pub(in crate::app) fn exhausted(&self) -> bool {
        self.failures >= OUTPUT_RETRY_ATTEMPTS
    }

    /// The wait after the `failures`th failure, seconds.
    pub(in crate::app) fn backoff(failures: u32) -> f64 {
        let doublings = failures.saturating_sub(1).min(16);
        (OUTPUT_RETRY_FIRST_SECONDS * f64::from(1u32 << doublings)).min(OUTPUT_RETRY_MAX_SECONDS)
    }

    /// Whether an attempt may be made at `now` with the system default
    /// endpoint `endpoint`.
    pub(in crate::app) fn due(&mut self, now: f64, endpoint: Option<&str>) -> bool {
        if self.failures == 0 {
            return true;
        }
        // A new endpoint notification restarts recovery.
        if self.failed_endpoint.as_ref().is_some_and(|failed| failed.as_deref() != endpoint) {
            self.rearm();
            return true;
        }
        if self.exhausted() {
            return false;
        }
        // The clock never runs back; if it did, try rather than wait.
        self.next_at.is_none_or(|at| now >= at || at - now > OUTPUT_RETRY_MAX_SECONDS)
    }

    /// An attempt at `now` with the default endpoint `endpoint` failed (or
    /// the stream it opened was lost).
    pub(in crate::app) fn failed(&mut self, now: f64, error: &str, endpoint: Option<&str>) {
        self.failures = self.failures.saturating_add(1);
        self.next_at = Some(now + Self::backoff(self.failures));
        self.failed_endpoint = Some(endpoint.map(str::to_owned));
        self.last_error = Some(error.to_owned());
    }

    /// The output plays: nothing to recover.
    pub(in crate::app) fn succeeded(&mut self) {
        *self = Self::default();
    }

    /// Start again (a new endpoint, the card's Retry).
    pub(in crate::app) fn rearm(&mut self) {
        *self = Self::default();
    }

    /// The card's line while recovering; `None` while the output plays.
    pub(in crate::app) fn status(&self) -> Option<String> {
        if self.failures == 0 {
            return None;
        }
        let error = self.last_error.as_deref().unwrap_or("no audio output device");
        Some(if self.exhausted() {
            format!("Scene sound has no output: {error}. Gave up after {} attempts; a new output device or Retry tries again.", self.failures)
        } else {
            format!("Scene sound has no output: {error}. Trying again (attempt {} of {OUTPUT_RETRY_ATTEMPTS}).", self.failures + 1)
        })
    }
}

// ---------------------------------------------------------------------------
// The runtime

/// The session's render thread and its handles.
struct Mixer {
    control: AudioControl,
    output: Arc<AudioOutput>,
    /// Bumped to end the attached source.
    token: Arc<AtomicU64>,
    /// A source was attached before: the next one is an endpoint change.
    attached_before: bool,
    /// The chunks the attached source has read, counted by the output's
    /// callback ([`SceneSource`]); the watchdog's proof the stream plays.
    reads: Arc<AtomicU64>,
    /// The layout the session renders (asked of the transport at each
    /// attachment: `AudioControl::set_output_layout`).
    layout: OutputLayout,
}

impl Mixer {
    fn start(library: MediaLibrary) -> Self {
        let session = AudioSession::new(SessionConfig::default(), MediaService::new(library));
        let layout = session.output_layout();
        let (control, output) = spawn_render_thread(session, TransportConfig::default());
        Mixer { control, output: Arc::new(output), token: Arc::new(AtomicU64::new(0)), attached_before: false, reads: Arc::new(AtomicU64::new(0)), layout }
    }
}

/// The output stream the mixer's source plays on.
struct Device {
    engine: Engine,
    /// The read count last seen and when it was first seen; `None` until the
    /// first check after an attachment ([`watch_output`]).
    watchdog: Option<(u64, f64)>,
}

/// The system's default output device and its name. None under test: a test's
/// thread ends, which cpal's device list on Windows does not survive
/// ([`HubInner::start`]).
fn default_output() -> (Option<rodio::Device>, Option<String>) {
    let default = if cfg!(test) { None } else { rodio::cpal::default_host().default_output_device() };
    let name = default.as_ref().and_then(|device| device.name().ok());
    (default, name)
}

/// [`Engine::open`], but in tests ([`default_output`]).
fn open_output(default: Option<&rodio::Device>, name: Option<&str>) -> Result<Engine, String> {
    if cfg!(test) {
        return Err("no audio output device".to_owned());
    }
    Engine::open(default, name)
}

/// What of a page's state wakes the app when it changes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shown {
    world: Option<WorldId>,
    plan: PlanId,
    audible: bool,
    paused: bool,
    pinned: bool,
    detail: bool,
}

/// One page and its world.
struct PageWorld {
    key: PlaybackKey,
    /// `None` until a tick brought a plan.
    world: Option<SoundWorld>,
    /// The world has had its first step (its install went to the session):
    /// controls wait for it.
    installed: bool,
    /// It started something: it wants a device to be heard on.
    heard: bool,
    /// Explicit pause as last published.
    explicit_pause: bool,
    /// Since when the app draws frames without the page; `None`: it is
    /// drawn, or the app draws none.
    missing_since: Option<f64>,
    ticked_at: f64,
    /// The last tick asked for details.
    detail: bool,
    /// The world has the preferences' live settings
    /// ([`SceneSoundPrefs::live_settings`]).
    settings_current: bool,
    /// The pause and gain last sent to the session.
    applied_pause: Option<bool>,
    applied_gain: Option<f32>,
    /// What the hub was last told.
    shown: Option<Shown>,
}

impl PageWorld {
    fn new(key: PlaybackKey) -> Self {
        PageWorld {
            key,
            world: None,
            installed: false,
            heard: false,
            explicit_pause: false,
            missing_since: None,
            ticked_at: 0.0,
            detail: false,
            settings_current: false,
            applied_pause: None,
            applied_gain: None,
            shown: None,
        }
    }

    /// Takes a new world, which gets the current pause, gain and settings.
    fn begin(&mut self, world: SoundWorld) {
        self.world = Some(world);
        self.installed = false;
        self.heard = false;
        self.settings_current = false;
        self.applied_pause = None;
        self.applied_gain = None;
    }

    /// Its transport runs.
    fn plays(&self) -> bool {
        self.installed && self.applied_pause == Some(false)
    }

    /// It is to be heard: it runs and started something.
    fn is_heard(&self) -> bool {
        self.heard && self.plays()
    }
}

/// Everything of scene sound that runs beside the app. See the module
/// documentation. Times are seconds since it started.
struct Runtime {
    ctx: egui::Context,
    hub: SceneAudioHub,
    library: MediaLibrary,
    started: Instant,
    prefs: SceneSoundPrefs,
    /// Before `mixer`: the stream ends before the ring it reads.
    device: Option<Device>,
    #[cfg(test)]
    paced: Option<BenchmarkOutput>,
    /// Started with the first world, let go with the last.
    mixer: Option<Mixer>,
    /// The render thread ended by itself: nothing plays until scene sound is
    /// switched off and on.
    stopped: bool,
    /// In the order they were opened.
    pages: Vec<PageWorld>,
    slots: WorldSlots,
    focus: Option<PlaybackKey>,
    /// The page holding the pinned listener.
    pinned: Option<PlaybackKey>,
    /// Every batch on its way to the session, in order ([`Outbox`]).
    outbox: Outbox,
    /// Worlds whose retirement waits for their last batches to be sent (the
    /// retire command goes after them).
    retiring: Vec<WorldId>,
    /// When the last retire command was sent.
    retired_at: f64,
    /// One idle cleanup after the mixer exits. A quick reopen cancels it.
    release_at: Option<f64>,
    feedback: Vec<PlaybackFeedback>,
    /// When a page was last to be heard.
    heard_at: f64,
    /// When the output device was last checked; `None`: check at once.
    checked_at: Option<f64>,
    /// Reopening a lost or failed output ([`OutputRecovery`]).
    recovery: OutputRecovery,
    status: Option<String>,
    /// The status line and `output_exhausted` the hub was last told.
    told: (Option<String>, bool),
    views_at: f64,
}

impl Runtime {
    fn new(ctx: egui::Context, hub: SceneAudioHub, prefs: SceneSoundPrefs, library: MediaLibrary) -> Self {
        Runtime {
            ctx,
            hub,
            library,
            started: Instant::now(),
            prefs,
            device: None,
            #[cfg(test)]
            paced: None,
            mixer: None,
            stopped: false,
            pages: Vec::new(),
            slots: WorldSlots::default(),
            focus: None,
            pinned: None,
            outbox: Outbox::default(),
            retiring: Vec::new(),
            retired_at: 0.0,
            release_at: None,
            feedback: Vec::new(),
            heard_at: 0.0,
            checked_at: None,
            recovery: OutputRecovery::default(),
            status: None,
            told: (None, false),
            views_at: 0.0,
        }
    }

    /// The thread: a turn for whatever the app sent, and one now and then
    /// while something plays.
    fn run(mut self, messages: &Receiver<Message>) {
        loop {
            let first = match self.wait() {
                Some(timeout) => match messages.recv_timeout(timeout) {
                    Ok(message) => Some(message),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match messages.recv() {
                    Ok(message) => Some(message),
                    Err(_) => return,
                },
            };
            let messages: Vec<Message> = first.into_iter().chain(messages.try_iter()).collect();
            let now = self.started.elapsed().as_secs_f64();
            if !self.turn(messages, now) {
                return;
            }
        }
    }

    /// How long the next turn can wait when the app sends nothing; `None`:
    /// until it does.
    fn wait(&self) -> Option<Duration> {
        let sending = !self.outbox.is_empty() || !self.retiring.is_empty();
        // A world that started nothing yet may wait for a recording; one
        // that did gets no feedback while there is no output.
        if sending || self.pages.iter().any(|page| page.plays() && (!page.heard || self.has_output())) {
            return Some(TURN);
        }
        let playing = self.pages.iter().any(PageWorld::plays);
        let letting_go = self.device.is_some() || (self.pages.is_empty() && self.mixer.is_some());
        if playing || letting_go {
            return Some(SLOW_TURN);
        }
        self.release_at.map(|at| Duration::from_secs_f64((at - self.started.elapsed().as_secs_f64()).max(0.0)))
    }

    /// One turn (module documentation). `false`: the app is done with it.
    fn turn(&mut self, messages: Vec<Message>, now: f64) -> bool {
        self.route_feedback();
        let mut claimed = None;
        for message in messages {
            match message {
                Message::Tick(tick) => {
                    if self.prefs.enabled && !self.stopped {
                        if tick.focused {
                            claimed = Some(tick.key.clone());
                        }
                        self.tick(&tick, now);
                    }
                }
                Message::Missing(key) => {
                    if let Some(page) = self.pages.iter_mut().find(|page| page.key == key) {
                        page.missing_since.get_or_insert(now);
                    }
                }
                Message::Retire(key) => self.retire(&key),
                Message::Prefs(prefs) => self.take_prefs(prefs),
                Message::Pin(pin) => self.pinned = pin.filter(|key| self.has_page(key)),
                Message::BanksChanged(files) => {
                    if self.mixer.as_ref().is_some_and(|mixer| !mixer.control.banks_changed(files)) {
                        self.render_thread_stopped();
                    }
                }
                Message::RetryOutput => {
                    self.recovery.rearm();
                    self.checked_at = None;
                }
                Message::ReleaseUnused => {
                    if self.mixer.is_none() && self.pages.is_empty() {
                        self.release_at = Some(now);
                    }
                }
                Message::End => return false,
            }
        }
        let claimed = claimed.filter(|key| self.has_page(key));
        let alive = self
            .focus
            .as_ref()
            .and_then(|key| self.pages.iter().find(|page| page.key == *key))
            .is_some_and(|page| page.missing_since.is_none_or(|since| now - since <= FOCUS_LINGER_SECONDS));
        self.focus = route_focus(self.focus.as_ref(), claimed.as_ref(), alive, self.pinned.as_ref());
        self.apply_controls();
        self.flush(now);
        self.service_output(now);
        self.let_go(now);
        self.publish(now);
        true
    }

    fn has_page(&self, key: &PlaybackKey) -> bool {
        self.pages.iter().any(|page| page.key == *key)
    }

    /// Something reads the ring.
    fn has_output(&self) -> bool {
        #[cfg(test)]
        if self.paced.is_some() {
            return true;
        }
        self.device.is_some()
    }

    fn take_prefs(&mut self, prefs: SceneSoundPrefs) {
        self.prefs = prefs;
        for page in &mut self.pages {
            page.settings_current = false;
        }
        if !self.prefs.enabled {
            // The same end every page has.
            for page in std::mem::take(&mut self.pages) {
                if let Some(world) = page.world {
                    self.retire_world(world);
                }
            }
            self.focus = None;
            self.pinned = None;
            self.stopped = false;
            self.status = None;
        }
    }

    /// The page is gone: its world ends.
    fn retire(&mut self, key: &PlaybackKey) {
        let Some(index) = self.pages.iter().position(|page| page.key == *key) else { return };
        let page = self.pages.remove(index);
        if self.focus.as_ref() == Some(key) {
            self.focus = None;
        }
        if self.pinned.as_ref() == Some(key) {
            self.pinned = None;
        }
        if let Some(world) = page.world {
            self.retire_world(world);
        }
    }

    /// The world's last batch goes behind its others; the retire command
    /// follows once they are all sent ([`Self::flush`]).
    fn retire_world(&mut self, mut world: SoundWorld) {
        let id = world.id();
        self.outbox.push(world.retire());
        self.retiring.push(id);
        self.slots.free(id);
    }

    /// Queue a batch ([`Outbox`]); it is sent at the end of the turn.
    fn submit(&mut self, batch: SoundBatch) {
        if batch.ops.iter().any(|op| matches!(op, SoundOp::Start { .. } | SoundOp::PostEvent { .. }))
            && let Some(page) = self.pages.iter_mut().find(|page| page.world.as_ref().is_some_and(|world| world.id() == batch.world))
        {
            page.heard = true;
        }
        self.outbox.push(batch);
    }

    fn route_feedback(&mut self) {
        let Some(mixer) = &self.mixer else { return };
        let mut feedback = std::mem::take(&mut self.feedback);
        feedback.clear();
        mixer.control.drain_feedback(&mut feedback);
        let mut batches = Vec::new();
        if !feedback.is_empty() {
            for page in &mut self.pages {
                let Some(world) = page.world.as_mut() else { continue };
                let id = world.id();
                // A world's own records, and every recording-level one (media
                // is shared by the session; each world reports it once).
                let mine: Vec<PlaybackFeedback> = feedback.iter().filter(|f| f.request().is_none_or(|request| request.world == id)).cloned().collect();
                if !mine.is_empty() {
                    batches.push(world.feedback(&mine));
                }
            }
        }
        self.feedback = feedback;
        for batch in batches {
            self.submit(batch);
        }
    }

    fn tick(&mut self, tick: &SceneTick, now: f64) {
        let index = self.pages.iter().position(|page| page.key == tick.key).unwrap_or_else(|| {
            self.pages.push(PageWorld::new(tick.key.clone()));
            self.pages.len() - 1
        });
        if let Some(plan) = &tick.plan {
            self.take_plan(index, plan);
        }
        let Some(page) = self.pages.get_mut(index) else { return };
        page.missing_since = None;
        page.explicit_pause = tick.paused;
        page.detail = tick.detail;
        page.ticked_at = now;
        let Some(world) = page.world.as_mut() else { return };
        let game = world.game();
        let step = SoundStep {
            // 0 names no plan: only transforms count then.
            plan: tick.plan.as_ref().map_or(PlanId::default(), |plan| plan.id),
            step: tick.step,
            listener: tick.listener,
            listener_teleported: tick.listener_teleported,
            listener_cluster: tick.listener_cluster,
            owners: &tick.owners,
            absent: &tick.absent,
            skipped: &tick.skipped,
            events: &tick.events,
            colliders: tick.colliders.as_ref(),
            rain: tick.rain,
            // A switch the card does not offer for this title does nothing.
            raining: if has_rain_switch(game) { self.prefs.raining.resolve(None) } else { None },
            underwater: if has_underwater_switch(game) { self.prefs.listener_underwater.resolve(None) } else { None },
        };
        let mut batches = vec![world.advance(&step)];
        for audition in &tick.auditions {
            batches.push(world.audition(audition, tick.step.end_time()));
        }
        page.installed = true;
        for batch in batches {
            self.submit(batch);
        }
    }

    /// The page's world plays `plan` from now on: the world it has is
    /// reconciled into it, a page without one gets one.
    fn take_plan(&mut self, index: usize, plan: &Arc<SoundPlan>) {
        let Some(page) = self.pages.get_mut(index) else { return };
        match page.world.take() {
            Some(world) if world.plan().id == plan.id => page.world = Some(world),
            Some(mut world) if world.game() == plan.game => {
                let batch = world.reconcile(Arc::clone(plan));
                page.world = Some(world);
                page.settings_current = false;
                self.submit(batch);
            }
            other => {
                let id = self.slots.allocate();
                page.begin(SoundWorld::new(id, Arc::clone(plan)));
                if let Some(old) = other {
                    self.retire_world(old);
                }
                if self.mixer.is_none() {
                    self.mixer = Some(Mixer::start(self.library.clone()));
                }
                // Its title before its first batch (`Outbox::name`).
                self.outbox.name(id, plan.game);
            }
        }
    }

    /// Suspend every world but the focused one, freeze the explicitly
    /// paused, and give the audible one the scene volume.
    fn apply_controls(&mut self) {
        let gain = self.prefs.bus_gain_db();
        let mut batches = Vec::new();
        for page in &mut self.pages {
            if !page.installed {
                continue;
            }
            let Some(world) = page.world.as_mut() else { continue };
            let audible = self.focus.as_ref() == Some(&page.key);
            let paused = page.explicit_pause || !audible;
            let mut batch = None;
            // The inputs a live world takes without a new plan (Player
            // controlled, frame audition): FIXES.md tier 1 #16, resent on
            // every toggle.
            let mut resend = false;
            if !std::mem::replace(&mut page.settings_current, true) {
                let wanted = self.prefs.live_settings(world.settings());
                resend = wanted != *world.settings();
                if resend {
                    world.set_settings(wanted);
                }
            }
            if page.applied_pause != Some(paused) {
                page.applied_pause = Some(paused);
                batch = Some(world.set_paused(paused));
            }
            // The switches the change queued go now, paused or not (any
            // batch of the world's carries them).
            if resend && batch.is_none() {
                batch = Some(world.feedback(&[]));
            }
            if audible && page.applied_gain != Some(gain) {
                page.applied_gain = Some(gain);
                // Into a batch of the world's own (its sequence), never one
                // made here: the session refuses an out-of-order batch.
                let batch = batch.get_or_insert_with(|| world.feedback(&[]));
                for bus in SCENE_BUSES {
                    batch.push(SoundOp::SetBusGain { bus, gain_db: gain, ramp_ms: BUS_RAMP_MS });
                }
            }
            batches.extend(batch);
        }
        for batch in batches {
            self.submit(batch);
        }
    }

    /// Send what waits, in order: first what the session handed back (older
    /// than anything waiting), then the rest until the channel is full.
    /// Retirements go once nothing waits, so a world's last batch always
    /// precedes its retire command.
    fn flush(&mut self, now: f64) {
        let output = self.has_output();
        let Some(mixer) = &self.mixer else { return };
        let control = &mixer.control;
        let mut returned = Vec::new();
        control.take_returned(&mut returned);
        let mut again = Vec::new();
        let mut closed = false;
        for UnacceptedBatch { batch, reason } in returned {
            match reason {
                UnacceptedReason::QueueFull | UnacceptedReason::Stale => again.push(batch),
                // A retired world's batch: its retirement ended everything.
                UnacceptedReason::Retired => {}
                UnacceptedReason::Closed => closed = true,
            }
        }
        self.outbox.push_returned(again);
        // New worlds' titles first, then the batches (`Outbox::send` holds
        // them while a title waits).
        self.outbox.send_names(|world, game| control.set_world_game(world, game));
        let outcome = self.outbox.send(|batch| control.submit(batch));
        if closed || outcome.closed {
            self.render_thread_stopped();
            return;
        }
        // Without the count: every new text wakes the app.
        self.status = (outcome.waiting > 0).then(|| "Scene sound is catching up: updates wait for the mixer.".to_owned());
        if self.outbox.is_empty() && !self.retiring.is_empty() {
            // Nobody hears a fade without a device, and no block is rendered
            // for one.
            let fade_ms = if output { WORLD_RETIRE_FADE_MS } else { 0.0 };
            for id in std::mem::take(&mut self.retiring) {
                control.retire_world(id, fade_ms);
                self.outbox.forget(id);
            }
            self.retired_at = now;
        }
    }

    /// The render thread ended by itself: its worlds are lost with it.
    fn render_thread_stopped(&mut self) {
        self.detach();
        self.mixer = None;
        self.pages.clear();
        self.retiring.clear();
        self.outbox.clear();
        self.focus = None;
        self.pinned = None;
        self.stopped = true;
        self.status = Some(STOPPED.to_owned());
    }

    /// Opens the output for the first audible batch, follows the system's
    /// default device, opens a lost output again, and closes it when no page
    /// was to be heard for a while.
    fn service_output(&mut self, now: f64) {
        if !self.pages.iter().any(PageWorld::is_heard) {
            if !self.pages.is_empty() && self.device.is_some() && now - self.heard_at > OUTPUT_IDLE_SECONDS {
                self.detach();
            }
            return;
        }
        self.heard_at = now;
        #[cfg(test)]
        if self.hub.with(|hub| hub.paced) {
            if self.paced.is_none() {
                self.paced = self.mixer.as_ref().map(BenchmarkOutput::start);
            }
            return;
        }
        if self.checked_at.is_some_and(|last| now - last < DEVICE_CHECK_SECONDS) {
            return;
        }
        self.checked_at = Some(now);
        let (default, endpoint) = default_output();
        let endpoint = endpoint.as_deref();
        self.watch_device(now, endpoint);
        if self.device.is_none()
            && self.recovery.due(now, endpoint)
            && let Err(error) = open_output(default.as_ref(), endpoint).and_then(|engine| self.attach(engine))
        {
            self.recovery.failed(now, &error, endpoint);
        }
    }

    /// Lets go of a stream that is lost (it read nothing for
    /// [`OUTPUT_STALL_SECONDS`]) or that plays on a device that is no longer
    /// the system's default, `endpoint`. A lost stream is a failed attempt
    /// ([`OutputRecovery::failed`]); one seen reading resets recovery: a
    /// replacement counts once it plays, not when it opens (g1 device switch
    /// #4).
    fn watch_device(&mut self, now: f64, endpoint: Option<&str>) {
        let (Some(device), Some(mixer)) = (&mut self.device, &self.mixer) else { return };
        let moved = device.engine.default_device.as_deref() != endpoint;
        let lost = match watch_output(&mut device.watchdog, mixer.reads.load(Ordering::Relaxed), now) {
            OutputHealth::Unknown => false,
            OutputHealth::Playing => {
                self.recovery.succeeded();
                false
            }
            OutputHealth::Stalled => {
                self.recovery.failed(now, "the output device stopped playing", endpoint);
                true
            }
        };
        if lost || moved {
            self.detach();
            // Look again as soon as recovery allows it.
            self.checked_at = Some(now);
        }
    }

    /// Play the scene source on `engine`'s stream, in the layout of its
    /// channel count (research `device-output.md` #8). A layout other than
    /// the session's is asked of the transport first
    /// (`AudioControl::set_output_layout`: the render thread switches the
    /// session before its next block, and the source plays silence until it
    /// has); a reattachment is also an endpoint change
    /// (`AudioControl::device_changed`: blocks rendered for the old one are
    /// not played, wwise-reset.md "Output loss keeps scene, banks, playing
    /// IDs; old ring cleared; no replay of old buffers").
    fn attach(&mut self, engine: Engine) -> Result<(), String> {
        let Some(mixer) = &mut self.mixer else { return Ok(()) };
        let layout = OutputLayout::for_endpoint_channels(engine.channels);
        let generation = mixer.token.fetch_add(1, Ordering::AcqRel) + 1;
        if mixer.layout != layout {
            mixer.control.set_output_layout(layout);
            mixer.layout = layout;
        }
        let chunk = SOURCE_FRAMES * layout.channels();
        let source = SceneSource {
            output: Arc::clone(&mixer.output),
            token: Arc::clone(&mixer.token),
            generation,
            reads: Arc::clone(&mixer.reads),
            channels: layout.channels() as u16,
            buffer: vec![0.0; chunk],
            at: chunk,
        };
        engine.handle.play_raw(source).map_err(|error| format!("could not play on the output device: {error}"))?;
        if std::mem::replace(&mut mixer.attached_before, true) {
            mixer.control.device_changed();
        }
        self.device = Some(Device { engine, watchdog: None });
        Ok(())
    }

    /// Ends the attached source and closes its stream.
    fn detach(&mut self) {
        if let Some(mixer) = &self.mixer {
            mixer.token.fetch_add(1, Ordering::AcqRel);
        }
        self.device = None;
        self.checked_at = None;
    }

    /// With the last page gone and its fade over, the device, the session
    /// and its threads go too.
    fn let_go(&mut self, now: f64) {
        let ended = self.pages.is_empty() && self.retiring.is_empty() && self.outbox.is_empty();
        if !ended {
            self.release_at = None;
            return;
        }
        if self.mixer.is_none() {
            if self.release_at.is_some_and(|at| now >= at) {
                self.release_at = None;
                self.library.release_inactive();
            }
            return;
        }
        if now - self.retired_at <= RETIRE_LINGER_SECONDS {
            return;
        }
        self.detach();
        #[cfg(test)]
        {
            self.paced = None;
        }
        self.mixer = None;
        self.release_at = Some(now + OUTPUT_IDLE_SECONDS);
        self.outbox.clear();
        self.recovery = OutputRecovery::default();
    }

    /// Tells the hub what changed, and what somebody looks at.
    fn publish(&mut self, now: f64) {
        let due = now - self.views_at >= VIEW_INTERVAL_SECONDS;
        if due {
            self.views_at = now;
        }
        let mut wake = false;
        for page in &mut self.pages {
            let audible = self.focus.as_ref() == Some(&page.key);
            let shown = Shown {
                world: page.world.as_ref().map(SoundWorld::id),
                plan: page.world.as_ref().map_or(PlanId::default(), |world| world.plan().id),
                audible,
                paused: page.explicit_pause || !audible,
                pinned: self.pinned.as_ref() == Some(&page.key),
                detail: page.detail,
            };
            let changed = page.shown != Some(shown);
            if !changed && !(due && page.detail && now - page.ticked_at <= DETAIL_SECONDS) {
                continue;
            }
            page.shown = Some(shown);
            wake |= changed;
            let session = page.world.as_ref().zip(self.mixer.as_ref()).and_then(|(world, mixer)| mixer.control.snapshot(world.id()));
            let view = SceneView {
                game: page.world.as_ref().map(SoundWorld::game),
                plan: shown.plan,
                counts: session.as_ref().map(|session| session.counts),
                peak: session.as_ref().map_or(0.0, |session| session.peak),
                audible: shown.audible,
                paused: shown.paused,
                pinned: shown.pinned,
                detail: page.world.as_ref().filter(|_| shown.detail).map(|world| SceneDetail { plan: Arc::clone(world.plan()), world: world.snapshot() }),
                world: shown.world,
                underwater: page.world.as_ref().is_some_and(SoundWorld::listener_is_underwater),
                ..SceneView::blank(&page.key)
            };
            self.hub.with(|hub| hub.show(view));
        }
        // Output recovery's state first: without an output nothing else is
        // heard. A scene with nothing to hear needs none.
        let recovering = if self.pages.is_empty() { None } else { self.recovery.status() };
        let exhausted = recovering.is_some() && self.recovery.exhausted();
        let told = (recovering.or_else(|| self.status.clone()), exhausted);
        if told != self.told {
            self.hub.with(|hub| {
                hub.status.clone_from(&told.0);
                hub.output_exhausted = told.1;
            });
            self.told = told;
            wake = true;
        }
        #[cfg(test)]
        {
            let playing: Vec<&SoundWorld> = self.pages.iter().filter(|page| page.plays()).filter_map(|page| page.world.as_ref()).collect();
            let progress = self.mixer.as_ref().map(|mixer| (mixer.control.progress(), mixer.output.ready_frames()));
            let frames = progress.as_ref().map_or(0, |(progress, _)| progress.consumed_frames);
            let played = (playing.len(), playing.iter().map(|world| world.plan().owners.len()).sum(), frames);
            self.hub.with(|hub| {
                hub.played = played;
                if let Some((p, ready)) = progress {
                    hub.output_counts = (p.underruns, p.underrun_frames, ready);
                } else {
                    hub.output_counts.2 = 0;
                }
            });
        }
        if wake {
            answer(&self.ctx);
        }
    }
}

// ---------------------------------------------------------------------------
// The app's end

/// The app's end of scene sound, driven once a frame after every window drew.
/// Owned by [`super::AudioState`]; scene sound ends with it.
#[derive(Default)]
pub(in crate::app) struct SceneAudio {
    hub: Option<SceneAudioHub>,
}

impl SceneAudio {
    /// One frame of the app: the settings go both ways (`prefs` are the
    /// preferences', a card's edit is copied into them), and the runtime
    /// hears which pages this frame was drawn without.
    pub(in crate::app) fn process(&mut self, ctx: &egui::Context, prefs: &mut SceneSoundPrefs) {
        let hub = self.hub.insert(hub(ctx));
        hub.with(|hub| {
            let edited = std::mem::take(&mut hub.prefs_edited);
            if edited {
                prefs.clone_from(&hub.prefs);
            }
            if edited || hub.prefs != *prefs {
                hub.prefs.clone_from(prefs);
                if !hub.prefs.enabled {
                    hub.pages.clear();
                    hub.status = None;
                    hub.output_exhausted = false;
                    if matches!(hub.runtime, RuntimeLink::Stopped) {
                        hub.runtime = RuntimeLink::NotStarted;
                    }
                }
                hub.send(Message::Prefs(hub.prefs.clone()));
            }
            let mut missing = Vec::new();
            for (key, page) in &mut hub.pages {
                if std::mem::take(&mut page.drawn) {
                    page.present = true;
                } else if std::mem::take(&mut page.present) {
                    missing.push(key.clone());
                }
            }
            for key in missing {
                hub.send(Message::Missing(key));
            }
        });
    }

    /// Retire the worlds whose tab is no longer open (`is_open`); a closed
    /// tab's pin goes with it.
    pub(in crate::app) fn follow_tabs(&mut self, is_open: impl Fn(&PlaybackKey) -> bool) {
        let Some(hub) = &self.hub else { return };
        hub.with(|hub| {
            let closed: Vec<PlaybackKey> = hub.pages.keys().filter(|key| !is_open(key)).cloned().collect();
            for key in &closed {
                hub.retire(key);
            }
        });
    }

    /// [`Self::process`], played through a paced reader of the ring in place
    /// of a device ([`BenchmarkOutput`]).
    #[cfg(test)]
    pub(super) fn process_benchmark(&mut self, ctx: &egui::Context, prefs: &mut SceneSoundPrefs) {
        hub(ctx).with(|hub| hub.paced = true);
        self.process(ctx, prefs);
    }

    /// The worlds playing, their planned owners, and the frames consumed.
    #[cfg(test)]
    pub(super) fn benchmark_audio(&self) -> (usize, usize, u64) {
        self.hub.as_ref().map_or((0, 0, 0), |hub| hub.with(|hub| hub.played))
    }

    #[cfg(test)]
    pub(super) fn benchmark_media(&self) -> blam_audio::media::MediaStats {
        let library = self.hub.as_ref().map(|hub| hub.with(|hub| hub.library.clone()));
        library.map(|library| library.stats()).unwrap_or_default()
    }

    #[cfg(test)]
    pub(super) fn benchmark_pressure(&self) -> (blam_audio::media::library::MediaPressure, (u64, u64, usize)) {
        let Some(hub) = &self.hub else { return Default::default() };
        let (library, counts) = hub.with(|hub| (hub.library.clone(), hub.output_counts));
        (library.pressure(), counts)
    }
}

impl Drop for SceneAudio {
    fn drop(&mut self) {
        if let Some(hub) = &self.hub {
            hub.with(|hub| {
                hub.send(Message::End);
                hub.runtime = RuntimeLink::NotStarted;
            });
        }
    }
}

// ---------------------------------------------------------------------------
// The cards

/// The titles whose listener has a medium of its own, water or air, that the
/// card can force.
fn has_underwater_switch(game: GameId) -> bool {
    matches!(game, GameId::Halo3 | GameId::Halo3Odst | GameId::HaloReach)
}

/// The titles whose footsteps have a rain substitute the card can force.
fn has_rain_switch(game: GameId) -> bool {
    game == GameId::Halo3Odst
}

fn small(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).small().weak());
}

/// The "Scene sound" section of a Sound card: the toggle, the preview
/// settings and what the page's world is doing (spec §10.3, compact). While
/// it is open and its world is heard, the app draws frames to keep it so.
pub(in crate::app) fn draw_scene_sound(ui: &mut egui::Ui, sound: &mut SceneSound, game: Option<GameId>) {
    let ctx = ui.ctx().clone();
    let mut prefs = prefs(&ctx);
    let before = prefs.clone();
    let view = if prefs.enabled { sound.view(&ctx) } else { None };
    let detail = view.as_ref().and_then(|view| view.detail.as_ref());
    // The world's own game when the caller does not know it.
    let game = game.or_else(|| view.as_ref().and_then(|view| view.game));
    ui.baboon_checkbox(&mut prefs.enabled, "Scene sound").on_hover_text(
        "Play the scene's sound from the preview camera: looping sounds, effects and animation cues (one focused tab is audible).",
    );
    if prefs.enabled {
        ui.horizontal(|ui| {
            ui.add(egui::Slider::new(&mut prefs.volume, 0.0..=MAX_SCENE_VOLUME).text("Volume").max_decimals(2));
            ui.baboon_checkbox(&mut prefs.muted, "Mute");
        });
        if game == Some(GameId::Halo2) {
            ui.baboon_checkbox(&mut prefs.h2_remastered, "H2 remastered sounds");
        }
        ui.baboon_checkbox(&mut prefs.player_controlled, "Player controlled").on_hover_text(
            "Marks units as player controlled for sound rules. This does not supply driving inputs or put a driver in a seat.",
        );
        ui.baboon_checkbox(&mut prefs.frame_audition, "Frame audition").on_hover_text("Scrubbing an animation plays the sound cues of the frames passed over (a preview input; off, a scrub is a seek and plays nothing).");
        let shown = prefs.footstep_material.clone().unwrap_or_else(|| "(none)".to_owned());
        egui::ComboBox::from_label("Footstep material").selected_text(shown).show_ui(ui, |ui| {
            ui.selectable_value(&mut prefs.footstep_material, None, "(none)");
            for material in detail.iter().flat_map(|detail| &detail.plan.tables.materials) {
                ui.selectable_value(&mut prefs.footstep_material, Some(material.name.clone()), material.name.as_str());
            }
        });
        if game.is_some_and(has_underwater_switch) {
            override_combo(ui, "scene-sound-underwater", "Listener underwater", &mut prefs.listener_underwater, "the camera in the level's water")
                .on_hover_text("Preview override: whether the listener is underwater (the class underwater gains, the propagation's bed, ducking and room, its entry and exit sounds). Automatic finds the camera in the level's water volumes; a standalone object is dry.");
        }
        if game.is_some_and(has_rain_switch) {
            override_combo(ui, "scene-sound-raining", "Raining", &mut prefs.raining, "the atmosphere's Raining flag at the camera")
                .on_hover_text("Preview override: whether it rains at the listener (footsteps take their material's rain substitute). Automatic reads the level's atmosphere setting at the camera's cluster.");
        }
        ui.baboon_checkbox(&mut prefs.first_person, "First person").on_hover_text(
            "Preview override: the object is seen from its own first-person camera (its sounds play unpanned at their first person gain; first-person-only cues play, third-person-only ones do not).",
        );
        if prefs.first_person {
            let label = |arm: FirstPersonArm| match arm {
                FirstPersonArm::None => "Not dual wielding",
                FirstPersonArm::Primary => "Primary weapon (right arm)",
                FirstPersonArm::Secondary => "Secondary weapon (left arm)",
            };
            egui::ComboBox::from_id_salt("scene-sound-first-person-arm").selected_text(label(prefs.first_person_arm)).show_ui(ui, |ui| {
                for arm in [FirstPersonArm::None, FirstPersonArm::Primary, FirstPersonArm::Secondary] {
                    ui.selectable_value(&mut prefs.first_person_arm, arm, label(arm));
                }
            })
            .response
            .on_hover_text("Preview override: a dual-wielded weapon's channel allows its own arm's cues (left arm only / right arm only); any other channel allows neither.");
        }
    }
    if prefs != before {
        edit_prefs(&ctx, |stored| stored.clone_from(&prefs));
    }
    if !prefs.enabled {
        return;
    }
    if let Some(status) = status(&ctx) {
        small(ui, &status);
    }
    if output_exhausted(&ctx)
        && ui.small_button("Retry output").on_hover_text("Open the output device again (recovery gave up after its attempts).").clicked()
    {
        retry_output(&ctx);
    }
    let Some(view) = &view else {
        small(ui, "Waiting for the scene's sound plan…");
        return;
    };
    if let Some(error) = &view.error {
        ui.label(egui::RichText::new(&**error).small().color(ui.visuals().error_fg_color));
    }
    let Some(world) = view.world else {
        small(ui, if view.preparing { "Preparing the scene's sound…" } else { "No sound plan yet." });
        return;
    };
    let state = if view.audible && !view.paused {
        "audible"
    } else if view.audible {
        "paused"
    } else {
        "suspended (another tab has focus)"
    };
    small(ui, &format!("World {world}: {state}{}{}", if view.preparing { " · updating" } else { "" }, if view.underwater { " · listener underwater" } else { "" }));
    let mut pinned = view.pinned;
    if ui
        .baboon_checkbox(&mut pinned, "Pin listener")
        .on_hover_text("Keep this tab's scene audible while other tabs have focus, until unpinned or the tab closes.")
        .changed()
    {
        set_pinned(&ctx, &view.key, pinned);
    }
    // The first frame asks for the details, the next ones have them.
    let Some(detail) = detail else { return };
    if view.audible && !view.paused {
        pace(&ctx, Pace::Sound);
    }
    let devices: Vec<(ObjectIndex, &PlannedOwner, &DeviceSounds)> = detail
        .plan
        .owners
        .iter()
        .filter_map(|owner| match owner.owner {
            SourceOwner::Object(object) => Some((object, &**owner, owner.sounds.device.as_deref()?)),
            SourceOwner::PlacedEffect(_) => None,
        })
        .collect();
    if !devices.is_empty() {
        egui::CollapsingHeader::new(format!("Audition device ({})", devices.len())).id_salt(("scene-sound-devices", world.slot, world.generation)).show(ui, |ui| {
            small(ui, DEVICE_AUDITION);
            for (object, owner, device) in devices.iter().take(200) {
                draw_device(ui, sound, detail.plan.game, *object, owner, device);
            }
        });
    }
    let snapshot = &detail.world;
    small(ui, &format!("{} owners · {} live requests · environment: {}", snapshot.owners.len(), snapshot.live_requests, if snapshot.environment.is_empty() { "none" } else { snapshot.environment.as_str() }));
    if let Some(counts) = view.counts {
        small(
            ui,
            &format!(
                "Session: {} active · {} pending · {} virtual · {} draining · {} starved · {} scheduled · {} failed of {} ended · peak {:.2}",
                counts.active, counts.pending, counts.virtual_, counts.draining, counts.starved, counts.scheduled, counts.failed, counts.ended, view.peak
            ),
        );
    }
    let sounding: Vec<_> = snapshot.owners.iter().filter(|owner| !owner.roles.is_empty()).collect();
    egui::CollapsingHeader::new(format!("Owners making sound ({})", sounding.len())).id_salt(("scene-sound-owners", world.slot, world.generation)).show(ui, |ui| {
        for owner in sounding.iter().take(200) {
            let name = owner.definition.as_deref().map_or("(no definition)", leaf);
            ui.label(egui::RichText::new(format!("{} {name}", owner.owner)).small());
            for role in &owner.roles {
                let tracks: Vec<String> = role.tracks.iter().map(|t| format!("{} {}{}", t.track, t.state, if t.queued > 0 { format!(" (+{})", t.queued) } else { String::new() })).collect();
                small(ui, &format!("    {} {}: {}", role.role.producer.label(), leaf(&role.looping), tracks.join(", ")));
            }
        }
    });
    let recent: Vec<_> = snapshot.recent.iter().rev().take(24).collect();
    egui::CollapsingHeader::new(format!("Recent outcomes ({})", snapshot.recent.len())).id_salt(("scene-sound-recent", world.slot, world.generation)).show(ui, |ui| {
        if recent.iter().any(|outcome| outcome.reason == SilenceReason::InputUnavailable) {
            small(ui, "InputUnavailable means a sound needs game state the preview lacks. To hear the audio separately, open its .sound_looping or .sound tag.");
        }
        for outcome in recent {
            let role = outcome.role.map_or_else(String::new, |role| format!(" {role}"));
            small(ui, &format!("{} {}{role} {}", outcome.at.tick, outcome.reason.label(), outcome.detail));
        }
        if snapshot.ignored_feedback > 0 {
            small(ui, &format!("{} late records ignored", snapshot.ignored_feedback));
        }
    });
}

/// A [`PreviewOverride`] picker labelled `label`; Automatic names what it
/// follows (`automatic`).
fn override_combo(ui: &mut egui::Ui, id: &str, label: &str, value: &mut PreviewOverride, automatic: &str) -> egui::Response {
    let text = |v: PreviewOverride| match v {
        PreviewOverride::Automatic => format!("Automatic ({automatic})"),
        PreviewOverride::On => "Yes".to_owned(),
        PreviewOverride::Off => "No".to_owned(),
    };
    ui.horizontal(|ui| {
        ui.label(label);
        egui::ComboBox::from_id_salt(id).selected_text(text(*value)).show_ui(ui, |ui| {
            for v in [PreviewOverride::Automatic, PreviewOverride::On, PreviewOverride::Off] {
                ui.selectable_value(value, v, text(v));
            }
        });
    })
    .response
}

/// What a device audition does, said above its buttons.
const DEVICE_AUDITION: &str = "Preview override: the level moves no device by itself. Open and Close move it as the game does: it waits its authored delay, which fires its delay sound, then travels by its authored position transition and acceleration times. Its sounds play at the edges of that motion.";

/// One device's buttons: Open and Close, and its power where a sound or an
/// effect hangs on that.
fn draw_device(ui: &mut egui::Ui, sound: &mut SceneSound, game: GameId, object: ObjectIndex, owner: &PlannedOwner, device: &DeviceSounds) {
    ui.horizontal(|ui| {
        ui.push_id(("scene-sound-device", object.0), |ui| {
            for (text, open) in [("Open", true), ("Close", false)] {
                if ui.small_button(text).clicked() {
                    sound.audition(SceneAudition::Device { object, open });
                    ui.ctx().request_repaint();
                }
            }
            for (text, power, named) in [("Power on", 1.0, device.activated.is_some()), ("Power off", 0.0, device.deactivated.is_some())] {
                if named && ui.small_button(text).clicked() {
                    sound.audition(SceneAudition::Engine(Audition::DevicePower { owner: owner.owner, power }));
                    ui.ctx().request_repaint();
                }
            }
            let name = owner.name.as_deref().or_else(|| owner.definition.as_ref().map(|definition| leaf(&definition.path))).unwrap_or("(device)");
            let wait = device.delay_s.filter(|seconds| seconds.is_finite() && *seconds > 0.0);
            let delay = match (wait, device.delay.is_some()) {
                (Some(wait), true) => format!(" (waits {wait:.2} s, delay sound)"),
                (Some(wait), false) => format!(" (waits {wait:.2} s)"),
                (None, true) => " (delay sound, no wait)".to_owned(),
                (None, false) => String::new(),
            };
            let travel = device_travel_seconds(game, device).map_or_else(String::new, |seconds| format!(", travels {seconds:.2} s"));
            ui.label(egui::RichText::new(format!("{} {name}{delay}{travel}", object.0)).small());
        });
    });
}

/// How long a device takes from rest to its far end, seconds
/// ([`device_arrival_ticks`]: a50's `small door`, 1 s / 1 s, arrives 28 ticks
/// after it starts moving). `None` when its times do not say so.
fn device_travel_seconds(game: GameId, device: &DeviceSounds) -> Option<f32> {
    let transition = device.transition_s.filter(|seconds| seconds.is_finite() && *seconds > 0.0)?;
    let acceleration = device.acceleration_s.filter(|seconds| seconds.is_finite())?;
    device_arrival_ticks(game, transition, acceleration, AUTHORED_TICK_RATE).map(|ticks| ticks as f32 / AUTHORED_TICK_RATE)
}

/// What one object can be made to sound like (preview overrides, spec
/// §10.2): `object`'s motion when it is a device, and the clips of its
/// animation graph that have a cue. A clip auditioned plays on the object
/// itself, so the picture shows what is heard.
pub(in crate::app) fn draw_object_sounds(ui: &mut egui::Ui, sound: &mut SceneSound, object: ObjectIndex, _clips: &ObjectClips) {
    let ctx = ui.ctx().clone();
    if !enabled(&ctx) {
        return;
    }
    let Some(view) = sound.view(&ctx) else { return };
    let Some(detail) = &view.detail else { return };
    let owner = detail.plan.owner(SourceOwner::Object(object)).map(|(_, owner)| owner);
    if let Some(owner) = owner
        && let Some(device) = owner.sounds.device.as_deref()
    {
        egui::CollapsingHeader::new("Audition this device").id_salt(("scene-sound-object-device", &view.key)).show(ui, |ui| {
            small(ui, DEVICE_AUDITION);
            draw_device(ui, sound, detail.plan.game, object, owner, device);
        });
    }
    egui::CollapsingHeader::new("Audition animation").id_salt(("scene-sound-animation", &view.key)).show(ui, |ui| {
        small(ui, "Preview override: plays a clip of the object's animation graph on it, through its sound and effect cues.");
        let id = egui::Id::unique(("scene-sound-animation-clip", &view.key, object.0));
        let held = ui.ctx().data(|data| data.get_temp::<ClipPicker>(id)).unwrap_or_default();
        let mut picker = held.of(&detail.plan, || cued_clips(&detail.plan, owner.map(|owner| &**owner)));
        if picker.clips.is_empty() {
            small(ui, "The object's animation graph has no sound, effect or footstep cue (or it has no graph).");
        } else {
            let text = |clip: &AnimationClip| format!("{} ({} frames)", clip.name, clip.frame_count);
            let shown = picker.clip().map_or_else(String::new, text);
            egui::ComboBox::from_id_salt(("scene-sound-animation-pick", id)).selected_text(shown).show_ui(ui, |ui| {
                for (index, clip) in picker.clips.iter().enumerate().take(500) {
                    ui.selectable_value(&mut picker.chosen, index, text(clip));
                }
            });
            ui.baboon_checkbox(&mut picker.looping, "Loop");
            let playing = sound.auditioned(object);
            let pending = sound.audition_pending(object);
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("Play").clicked()
                    && let Some(clip) = picker.clip()
                {
                    sound.audition(SceneAudition::Clip { object, clip: clip.clone(), looping: picker.looping });
                    ui.ctx().request_repaint();
                }
                if (playing.is_some() || pending) && ui.small_button("Stop").clicked() {
                    sound.audition(SceneAudition::StopClip(object));
                    ui.ctx().request_repaint();
                }
            });
            if playing.is_some() {
                small(ui, "Playing");
            } else if pending {
                small(ui, "Loading clip…");
            }
        }
        ui.ctx().data_mut(|data| data.insert_temp(id, picker));
    });
}

/// The clips of `owner`'s graph an audition can make a sound with.
fn cued_clips(plan: &SoundPlan, owner: Option<&PlannedOwner>) -> Arc<[AnimationClip]> {
    let graph = owner.and_then(|owner| owner.sounds.animation_graph.as_ref());
    graph.and_then(|graph| plan.animation_sounds.of(graph)).map(|sounds| sounds.cued_clips().cloned().collect()).unwrap_or_default()
}

/// The clip picked for one object. The list belongs to one plan.
#[derive(Clone, Default)]
struct ClipPicker {
    plan: Option<PlanId>,
    clips: Arc<[AnimationClip]>,
    /// In `clips`.
    chosen: usize,
    looping: bool,
}

impl ClipPicker {
    fn clip(&self) -> Option<&AnimationClip> {
        self.clips.get(self.chosen)
    }

    /// The same choice in `plan`'s list, which `clips` makes: the same row of
    /// the same graph under the same name, else the first clip.
    fn of(self, plan: &SoundPlan, clips: impl FnOnce() -> Arc<[AnimationClip]>) -> Self {
        if self.plan == Some(plan.id) {
            return self;
        }
        let clips = clips();
        let chosen = self.clip().and_then(|old| {
            clips.iter().position(|clip| clip.animation == old.animation && clip.name == old.name && clip.graph.eq_ignore_ascii_case(&old.graph))
        });
        ClipPicker { plan: Some(plan.id), chosen: chosen.unwrap_or(0), clips, looping: self.looping }
    }
}

/// A path's last component.
fn leaf(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::game::world_clock::Tick;
    use blam_sim::sound::sound_ids::{OwnerId, RequestId};
    use blam_tags::{ChangeCause, StoreId, TagKey, TagName, TagVersion};

    #[test]
    fn a_retired_slot_comes_back_with_a_new_generation() {
        let mut slots = WorldSlots::default();
        let a = slots.allocate();
        let b = slots.allocate();
        assert_eq!((a.slot, a.generation), (0, 1));
        assert_eq!((b.slot, b.generation), (1, 1));
        slots.free(a);
        // A second free of the same id is ignored.
        slots.free(a);
        let c = slots.allocate();
        assert_eq!((c.slot, c.generation), (0, 2));
        assert_ne!(a, c, "a reused slot is not the old world");
        let d = slots.allocate();
        assert_eq!(d.slot, 2);
        // A stale id (old generation) frees nothing.
        slots.free(a);
        assert_eq!(slots.allocate().slot, 3);
    }

    #[test]
    fn focus_follows_the_claim_and_lingers_while_alive() {
        let a = "a".to_owned();
        let b = "b".to_owned();
        // Nothing focused, nothing claims.
        assert_eq!(route_focus::<String>(None, None, false, None), None);
        // A claim takes it.
        assert_eq!(route_focus(None, Some(&a), false, None), Some(a.clone()));
        // Another tab's claim moves it.
        assert_eq!(route_focus(Some(&a), Some(&b), true, None), Some(b.clone()));
        // No claim: the focused world keeps it while it publishes.
        assert_eq!(route_focus(Some(&b), None, true, None), Some(b.clone()));
        // And loses it once it stopped.
        assert_eq!(route_focus(Some(&b), None, false, None), None);
    }

    /// Spec §10.2: a pinned listener overrides focus until unpinned.
    #[test]
    fn a_pinned_world_keeps_the_focus_whatever_claims_it() {
        let a = "a".to_owned();
        let b = "b".to_owned();
        assert_eq!(route_focus(Some(&b), Some(&b), true, Some(&a)), Some(a.clone()));
        // Even when it stopped publishing (its tab hidden).
        assert_eq!(route_focus(Some(&a), None, false, Some(&a)), Some(a.clone()));
        // Unpinned: the claim wins again.
        assert_eq!(route_focus(Some(&a), Some(&b), true, None), Some(b));
    }

    #[test]
    fn prefs_round_trip_and_default_on() {
        let defaults = SceneSoundPrefs::from_json(None);
        assert_eq!(defaults, SceneSoundPrefs::default());
        assert!(defaults.enabled, "scene sound is on by default");
        // Stored settings that predate the key take the default; one turned
        // off stays off.
        assert!(SceneSoundPrefs::from_json(Some(&serde_json::json!({ "volume": 0.5 }))).enabled);
        assert!(!SceneSoundPrefs::from_json(Some(&serde_json::json!({ "enabled": false }))).enabled);
        assert!(!defaults.h2_remastered && !defaults.player_controlled && defaults.footstep_material.is_none());
        assert_eq!((defaults.listener_underwater, defaults.raining, defaults.first_person, defaults.first_person_arm), (PreviewOverride::Automatic, PreviewOverride::Automatic, false, FirstPersonArm::None));
        let prefs = SceneSoundPrefs {
            enabled: false,
            h2_remastered: true,
            player_controlled: true,
            footstep_material: Some("dirt".to_owned()),
            volume: 0.5,
            muted: true,
            frame_audition: true,
            listener_underwater: PreviewOverride::On,
            raining: PreviewOverride::Off,
            first_person: true,
            first_person_arm: FirstPersonArm::Secondary,
        };
        assert_eq!(SceneSoundPrefs::from_json(Some(&prefs.to_json())), prefs);
        // Out of range is brought into range.
        let loud = serde_json::json!({ "volume": 40.0 });
        assert_eq!(SceneSoundPrefs::from_json(Some(&loud)).volume, MAX_SCENE_VOLUME);
        assert_eq!(SceneSoundPrefs { muted: true, ..prefs.clone() }.bus_gain_db(), MUTED_DB);
        assert!((SceneSoundPrefs { volume: 1.0, muted: false, ..prefs }.bus_gain_db()).abs() < 1e-6);
    }

    /// Player controlled, frame audition and the first-person view reach a
    /// live world; they ask for no new plan. The plan's own inputs do, and
    /// the world keeps them as it has them until then.
    #[test]
    fn live_settings_change_only_the_live_inputs() {
        let base = SceneSoundPrefs::default();
        let toggled = SceneSoundPrefs { player_controlled: true, frame_audition: true, ..base.clone() };
        let first = SceneSoundPrefs { first_person: true, first_person_arm: FirstPersonArm::Primary, listener_underwater: PreviewOverride::On, raining: PreviewOverride::On, ..base.clone() };
        let planned = base.settings(Some("french".to_owned()));
        for live in [&base, &toggled, &first] {
            assert!(!live.needs_plan(&planned, Some("french")), "{live:?}");
        }
        assert!(base.needs_plan(&planned, None), "another language");
        for other in [SceneSoundPrefs { h2_remastered: true, ..base.clone() }, SceneSoundPrefs { footstep_material: Some("dirt".to_owned()), ..base }] {
            assert!(other.needs_plan(&planned, Some("french")), "{other:?}");
        }
        let current = SoundSettings { language: Some("french".to_owned()), h2_remastered: true, ..SoundSettings::default() };
        let live = toggled.live_settings(&current);
        assert!(live.player_controlled && live.frame_audition);
        let live = first.live_settings(&current);
        assert!(live.first_person && live.first_person_arm == FirstPersonArm::Primary);
        assert_eq!(live.language.as_deref(), Some("french"));
        assert!(live.h2_remastered, "the plan's edition stays until a new plan");
    }

    fn world(slot: u32) -> WorldId {
        WorldId { slot, generation: 1 }
    }

    fn batch(world_id: WorldId, sequence: u64, ops: Vec<SoundOp>) -> SoundBatch {
        SoundBatch { world: world_id, sequence, from: Tick(sequence), to: Tick(sequence + 1), ops, ..SoundBatch::new(world_id) }
    }

    fn request(serial: u64) -> RequestId {
        RequestId { world: world(0), serial }
    }

    fn release(serial: u64) -> SoundOp {
        SoundOp::Release { request: request(serial), at: TickTime::default(), fade_ms: 0.0 }
    }

    /// FIXES.md tier 1 #5: a full queue never loses a batch. Everything
    /// waits, in order, merged per world, and goes once there is room;
    /// releases keep their place.
    #[test]
    fn a_full_queue_keeps_every_batch_in_order() {
        let mut outbox = Outbox::default();
        let mut room = 0usize;
        let mut taken: Vec<SoundBatch> = Vec::new();
        for sequence in 1..=500u64 {
            outbox.push(batch(world(0), sequence, vec![release(sequence)]));
            let outcome = outbox.send(|batch| {
                if room == 0 {
                    return Err(UnacceptedBatch { batch, reason: UnacceptedReason::QueueFull });
                }
                room -= 1;
                taken.push(batch);
                Ok(())
            });
            assert_eq!(outcome.waiting, 1, "one world's waiting batches merge into one");
        }
        let outcome = outbox.send(|batch| {
            taken.push(batch);
            Ok(())
        });
        assert_eq!(outcome, SendOutcome::default());
        let released: Vec<u64> = taken
            .iter()
            .flat_map(|batch| batch.ops.iter())
            .map(|op| match op {
                SoundOp::Release { request, .. } => request.serial,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(released, (1..=500).collect::<Vec<u64>>(), "every release, once, in order");
        assert_eq!(taken.last().map(|batch| batch.sequence), Some(500));
    }

    /// A batch the session handed back goes again before later ones, and is
    /// raised to the sequence the session took meanwhile (never `Stale`).
    #[test]
    fn a_returned_batch_goes_first_and_is_never_stale() {
        let mut outbox = Outbox::default();
        let mut taken: Vec<(u64, Vec<SoundOp>)> = Vec::new();
        let mut take = |batch: SoundBatch| -> Result<(), UnacceptedBatch> {
            taken.push((batch.sequence, batch.ops));
            Ok(())
        };
        outbox.push(batch(world(0), 7, vec![release(7)]));
        outbox.send(&mut take);
        // Batch 6 comes back from the session after 7 was taken; 8 waits.
        outbox.push(batch(world(0), 8, vec![release(8)]));
        outbox.push_returned(vec![batch(world(0), 6, vec![release(6)])]);
        outbox.send(&mut take);
        let order: Vec<u64> = taken.iter().map(|(sequence, _)| *sequence).collect();
        assert_eq!(order, vec![7, 7, 8], "6 is raised to 7 (equal is accepted) and goes before 8");
        assert_eq!(taken[1].1, vec![release(6)]);
    }

    /// A batch that starts with a seek, or a full install, is not merged.
    #[test]
    fn a_discontinuity_or_an_install_is_never_merged() {
        let mut outbox = Outbox::default();
        outbox.push(batch(world(0), 1, vec![release(1)]));
        let mut seek = batch(world(0), 2, vec![release(2)]);
        seek.discontinuity = Some(blam_sim::game::world_clock::Discontinuity::Seek);
        outbox.push(seek);
        let mut install = batch(world(0), 3, vec![release(3)]);
        install.scope = BatchScope::Full;
        outbox.push(install);
        // Another world's batch does not merge into this world's.
        outbox.push(batch(world(1), 1, vec![release(9)]));
        assert_eq!(outbox.pending.len(), 4);
        // A retired world's batches go.
        outbox.forget(world(0));
        assert_eq!(outbox.pending.len(), 1);
    }

    #[test]
    fn merged_batches_keep_spatial_updates_at_both_event_times() {
        let spatial = |serial: u64, distance: f32| SoundOp::SetSpatial { request: request(serial), spatial: blam_sim::sound::sound_commands::VoiceSpatial { distance, ..Default::default() } };
        let listener = |x: f32| SoundOp::SetListener(ListenerState { position: [x, 0.0, 0.0], ..ListenerState::default() });
        let stop = |serial, at| SoundOp::Release { request: request(serial), at: TickTime::at(Tick(at)), fade_ms: 20.0 };
        let mut outbox = Outbox::default();
        outbox.push(batch(world(0), 1, vec![listener(1.0), stop(2, 1), spatial(1, 1.0)]));
        outbox.push(batch(world(0), 2, vec![listener(2.0), stop(3, 2), spatial(1, 2.0)]));
        assert_eq!(outbox.pending.len(), 1);
        assert_eq!(outbox.pending[0].ops, vec![stop(2, 1), spatial(1, 1.0), listener(2.0), stop(3, 2), spatial(1, 2.0)]);
    }

    /// A start still travelling past its step dates only itself; merged into
    /// a step that reaches it, it would hold back the moves and stops after
    /// it. Far enough ahead, or inside its own step, it merges.
    #[test]
    fn a_delayed_start_is_not_merged_into_the_step_it_lands_in() {
        let start = |serial: u64, at: u64| SoundOp::Start {
            request: request(serial),
            role: blam_sim::sound::sound_ids::RoleId { owner: OwnerId { world: world(0), slot: 0, generation: 0 }, producer: blam_sim::sound::sound_ids::ProducerKind::Attachment, ordinal: 0, part: 0 },
            at: TickTime::at(Tick(at)),
            voice: Default::default(),
            generation: Default::default(),
            pieces: Vec::new(),
        };
        let stop = |serial: u64, at: u64| SoundOp::Release { request: request(serial), at: TickTime::at(Tick(at)), fade_ms: 20.0 };
        let cut = SoundOp::Cancel { request: request(1), fade_ms: 0.0 };
        // Batch 1 covers ticks 1 to 2, batch 2 ticks 2 to 3.
        for (what, first, second, batches) in [
            ("inside its step", vec![start(2, 2), cut.clone()], vec![stop(3, 2)], 1),
            ("landing in the next step", vec![start(2, 3), cut.clone()], vec![stop(3, 2)], 2),
            ("landing after both", vec![start(2, 90), cut.clone()], vec![stop(3, 2)], 1),
            ("a later batch's cut after its own delayed start", vec![stop(3, 1)], vec![start(2, 90), cut.clone()], 2),
        ] {
            let mut outbox = Outbox::default();
            let ops: Vec<SoundOp> = first.iter().chain(&second).cloned().collect();
            outbox.push(batch(world(0), 1, first));
            outbox.push(batch(world(0), 2, second));
            assert_eq!(outbox.pending.len(), batches, "{what}");
            assert_eq!(outbox.pending.iter().flat_map(|b| b.ops.iter().cloned()).collect::<Vec<_>>(), ops, "{what}: every op, in order");
        }
        // Merged once, it's checked again against each step that follows.
        let mut outbox = Outbox::default();
        outbox.push(batch(world(0), 1, vec![start(2, 4), cut]));
        outbox.push(batch(world(0), 2, vec![stop(3, 2)]));
        outbox.push(batch(world(0), 3, vec![stop(4, 3)]));
        assert_eq!(outbox.pending.iter().map(|b| b.sequence).collect::<Vec<_>>(), vec![2, 3]);
    }

    #[test]
    fn a_queued_cut_keeps_its_tick_after_an_unrelated_future_event() {
        let mut outbox = Outbox::default();
        let future = SoundOp::Release { request: request(2), at: TickTime::at(Tick(90)), fade_ms: 20.0 };
        let cut = SoundOp::Cancel { request: request(1), fade_ms: 0.0 };
        let listener = SoundOp::SetListener(ListenerState::default());
        let earlier = batch(world(0), 1, vec![future]);
        let outside = batch(world(0), 2, vec![listener, cut]);
        outbox.push(earlier.clone());
        assert_eq!(outbox.send(|batch| Err(UnacceptedBatch { batch, reason: UnacceptedReason::QueueFull })).waiting, 1);
        outbox.push(outside.clone());
        let mut taken = Vec::new();
        assert_eq!(outbox.send(|batch| {
            taken.push(batch);
            Ok(())
        }), SendOutcome::default());
        assert_eq!(taken, vec![earlier, outside]);
    }

    /// A preview override resolves to itself; Automatic to the host's answer.
    #[test]
    fn a_preview_override_wins_over_the_level() {
        assert_eq!(PreviewOverride::Automatic.resolve(Some(true)), Some(true));
        assert_eq!(PreviewOverride::Automatic.resolve(None), None);
        assert_eq!(PreviewOverride::On.resolve(Some(false)), Some(true));
        assert_eq!(PreviewOverride::Off.resolve(Some(true)), Some(false));
        for v in [PreviewOverride::Automatic, PreviewOverride::On, PreviewOverride::Off] {
            assert_eq!(PreviewOverride::from_name(Some(v.name())), v);
        }
        assert_eq!(PreviewOverride::from_name(Some("maybe")), PreviewOverride::Automatic);
    }

    #[test]
    fn sound_sources_are_banks_packages_and_sound_tags() {
        assert!(is_sound_source(Path::new("sound/a/b.fsb.info")));
        assert!(is_sound_source(Path::new("sound/a/B.FSB")));
        assert!(is_sound_source(Path::new("x/Init.bnk")));
        assert!(is_sound_source(Path::new("x/sfx.pck")));
        assert!(is_sound_source(Path::new("tags/sound/door.sound")));
        assert!(is_sound_source(Path::new("tags/sound/hum.sound_looping")));
        assert!(!is_sound_source(Path::new("tags/objects/door.scenery")));
        assert!(!is_sound_source(Path::new("tags/levels/a10.scenario")));
    }

    /// Audit g5:241 (`wwise-reset.md`): failed opens wait longer each time,
    /// recovery gives up after its attempts and says so, and a new endpoint
    /// or a Retry starts it again; the output playing resets it.
    #[test]
    fn output_recovery_backs_off_gives_up_and_rearms() {
        let mut recovery = OutputRecovery::default();
        assert!(recovery.due(0.0, Some("speakers")), "nothing failed: an open may be tried");
        assert_eq!(recovery.status(), None);
        let waits: Vec<f64> = (1..=7).map(OutputRecovery::backoff).collect();
        assert_eq!(waits, vec![1.0, 2.0, 4.0, 8.0, 16.0, 30.0, 30.0]);

        let mut now = 0.0;
        for attempt in 1..=OUTPUT_RETRY_ATTEMPTS {
            recovery.failed(now, "device busy", Some("speakers"));
            let wait = OutputRecovery::backoff(attempt);
            if attempt < OUTPUT_RETRY_ATTEMPTS {
                assert!(!recovery.due(now + wait * 0.5, Some("speakers")), "attempt {attempt} waits {wait} s");
                assert!(recovery.status().is_some_and(|status| status.contains("Trying again")));
                now += wait;
                assert!(recovery.due(now, Some("speakers")), "attempt {attempt}: due after {wait} s");
            }
        }
        assert!(recovery.exhausted());
        assert!(!recovery.due(now + 1000.0, Some("speakers")), "given up: no attempt on the same endpoint");
        let status = recovery.status().expect("the card says it gave up");
        assert!(status.contains("Gave up after 10 attempts") && status.contains("device busy"), "{status}");

        // A new endpoint restarts recovery.
        assert!(recovery.due(now, Some("headphones")));
        assert!(!recovery.exhausted() && recovery.status().is_none());
        // So does the card's Retry.
        for _ in 0..OUTPUT_RETRY_ATTEMPTS {
            recovery.failed(now, "device busy", None);
        }
        assert!(recovery.exhausted() && !recovery.due(now + 1000.0, None));
        recovery.rearm();
        assert!(recovery.due(now, None));
        // Playing resets it.
        recovery.failed(now, "device busy", None);
        recovery.succeeded();
        assert_eq!(recovery, OutputRecovery::default());
    }

    /// The watchdog: a stream that reads plays; one that reads nothing for
    /// `OUTPUT_STALL_SECONDS` is lost (once, then it looks again).
    #[test]
    fn the_output_watchdog_tells_a_playing_stream_from_a_stalled_one() {
        let mut seen = None;
        assert_eq!(watch_output(&mut seen, 5, 10.0), OutputHealth::Unknown, "first look");
        assert_eq!(watch_output(&mut seen, 9, 11.0), OutputHealth::Playing);
        assert_eq!(watch_output(&mut seen, 9, 12.0), OutputHealth::Unknown, "one quiet second is not a loss");
        assert_eq!(watch_output(&mut seen, 9, 11.0 + OUTPUT_STALL_SECONDS), OutputHealth::Stalled);
        assert_eq!(seen, None, "it looks again from the reopen");
        assert_eq!(watch_output(&mut seen, 9, 20.0), OutputHealth::Unknown);
        // A clock that went back starts the look again rather than waiting.
        assert_eq!(watch_output(&mut seen, 9, 5.0), OutputHealth::Unknown);
        assert_eq!(seen, Some((9, 5.0)));
    }

    /// A new world's title goes before any batch, and while it waits for
    /// room nothing is sent; a retired world's waiting title is dropped.
    #[test]
    fn a_world_is_named_before_its_first_batch() {
        let mut outbox = Outbox::default();
        outbox.name(world(1), GameId::HaloCe);
        outbox.push(batch(world(1), 1, vec![release(1)]));
        assert!(!outbox.is_empty());
        // The lane is full: the title waits, and so does the batch.
        assert!(!outbox.send_names(|_, _| false));
        let mut sent = Vec::new();
        let outcome = outbox.send(|b| {
            sent.push(b.sequence);
            Ok(())
        });
        assert!(sent.is_empty());
        assert_eq!(outcome.waiting, 2);
        // Room again: the title, then the batch.
        let mut named = Vec::new();
        assert!(outbox.send_names(|w, g| {
            named.push((w, g));
            true
        }));
        assert_eq!(named, vec![(world(1), GameId::HaloCe)]);
        let outcome = outbox.send(|b| {
            sent.push(b.sequence);
            Ok(())
        });
        assert_eq!((sent, outcome.waiting), (vec![1], 0));
        assert!(outbox.is_empty());
        // A world retired before its title went takes nothing.
        outbox.name(world(2), GameId::Halo2);
        outbox.forget(world(2));
        assert!(outbox.is_empty());
    }

    /// The folders watched beside the tags folder are the FMOD bank and Wwise
    /// package folders the sources read, and a kit's scene sound is in use
    /// only while scene sound is on and one of its pages asked for a plan.
    #[test]
    fn the_sound_media_folders_sit_beside_the_tags_and_are_wanted_while_in_use() {
        let root = Path::new("/kits/h3/tags");
        assert_eq!(sound_media_folders(root), [PathBuf::from("/kits/h3/fmod/pc"), PathBuf::from("/kits/h3/sound/pc")]);
        let ctx = egui::Context::default();
        let key = page("tab");
        hub(&ctx).plan_started(&key);
        assert!(!kit_in_use(&ctx, key.kit), "scene sound is off");
        edit_prefs(&ctx, |prefs| prefs.enabled = true);
        assert!(kit_in_use(&ctx, key.kit));
        assert!(!kit_in_use(&ctx, KitId(2)), "another kit");
        hub(&ctx).retire(&key);
        assert!(!kit_in_use(&ctx, key.kit), "no page of the kit is left");
    }

    fn page(key: &str) -> PlaybackKey {
        PlaybackKey { kit: KitId(1), key: key.to_owned() }
    }

    fn tag(name: &str) -> TagKey {
        let store = StoreId::of(Path::new("/kits/h3/tags"), Some(GameId::Halo3), None);
        TagKey { store, group: u32::from_be_bytes(*b"snd!"), name: TagName::new(name) }
    }

    fn revision(revision: u64) -> TagVersion {
        TagVersion::Document { id: 1, revision }
    }

    fn change(name: &str, to: u64, parts: ChangedParts) -> TagChange {
        TagChange { tag: tag(name), from: revision(to - 1), to: revision(to), parts, cause: ChangeCause::Edit, settled: true }
    }

    fn reads(name: &str, at: u64) -> TagReadList {
        let mut reads = TagReadList::default();
        reads.set(&tag(name), revision(at));
        reads
    }

    /// Only a settled change of the content of a tag the plan read asks for a
    /// new plan.
    #[test]
    fn a_changed_tag_marks_the_pages_that_read_it() {
        let ctx = egui::Context::default();
        let hub = hub(&ctx);
        let (door, wind) = (page("door"), page("wind"));
        for (key, name) in [(&door, "sound\\door"), (&wind, "sound\\wind")] {
            hub.plan_started(key);
            assert!(hub.plan_landed(key, &reads(name, 1)));
        }
        let kit = door.kit;
        let dragged = TagChange { settled: false, ..change("sound\\door", 2, ChangedParts::Whole) };
        tags_changed(&ctx, kit, &[dragged]);
        tags_changed(&ctx, KitId(2), &[change("sound\\door", 2, ChangedParts::Whole)]);
        // A save: the same content under another version.
        tags_changed(&ctx, kit, &[change("sound\\door", 2, ChangedParts::Nothing)]);
        assert!(!hub.take_dirty(&door));
        // That version is the one the plan has now.
        tags_changed(&ctx, kit, &[change("sound\\door", 2, ChangedParts::Whole)]);
        assert!(!hub.take_dirty(&door));
        tags_changed(&ctx, kit, &[change("sound\\door", 3, ChangedParts::Whole)]);
        assert!(hub.take_dirty(&door));
        assert!(!hub.take_dirty(&door), "asked once");
        assert!(!hub.take_dirty(&wind));
    }

    /// A plan whose tag changed while it was read is no use, unless it read
    /// the tag after the change.
    #[test]
    fn a_change_during_the_job_asks_for_another_plan() {
        let ctx = egui::Context::default();
        let hub = hub(&ctx);
        let key = page("door");
        hub.plan_started(&key);
        tags_changed(&ctx, key.kit, &[change("sound\\door", 2, ChangedParts::Whole)]);
        assert!(!hub.plan_landed(&key, &reads("sound\\door", 1)));
        assert!(hub.take_dirty(&key));
        hub.plan_started(&key);
        tags_changed(&ctx, key.kit, &[change("sound\\door", 3, ChangedParts::Whole)]);
        assert!(hub.plan_landed(&key, &reads("sound\\door", 3)));
        assert!(!hub.take_dirty(&key));
        // What a failed job read is not known: any change may mend it.
        hub.plan_started(&key);
        hub.plan_failed(&key, Arc::from("no such tag"));
        assert!(!hub.take_dirty(&key));
        tags_changed(&ctx, key.kit, &[change("sound\\other", 2, ChangedParts::Whole)]);
        assert!(hub.take_dirty(&key));
    }

    #[test]
    fn a_save_does_not_add_a_read_or_hide_an_unseen_edit() {
        let mut observed = reads("sound\\door", 1);
        let unrelated_save = change("sound\\wind", 2, ChangedParts::Nothing);
        assert!(catch_up(&mut observed, &[&unrelated_save]));
        assert!(observed.get(&unrelated_save.tag).is_none());

        let edit = change("sound\\door", 2, ChangedParts::Whole);
        let save = change("sound\\door", 3, ChangedParts::Nothing);
        assert!(!catch_up(&mut observed, &[&edit, &save]));
        assert!(catch_up(&mut reads("sound\\door", 3), &[&edit, &save]));
    }

    fn runtime() -> Runtime {
        let ctx = egui::Context::default();
        let hub = hub(&ctx);
        let library = library(&ctx);
        Runtime::new(ctx, hub, SceneSoundPrefs::default(), library)
    }

    #[test]
    fn last_scene_sweeps_inactive_pcm_after_the_reopen_grace_period() {
        use blam_audio::media::ClipState;
        use blam_sim::sound::sound_media::{MediaRef, PlannedMedia};
        let mut runtime = runtime();
        runtime.library = MediaLibrary::new(LibraryConfig { workers: 0, budget: 1 << 20 });
        runtime.mixer = Some(Mixer::start(runtime.library.clone()));
        let tone = |frames| PlannedMedia {
            media: Arc::new(MediaRef::synthetic("idle", frames, 1, MIX_RATE, 440.0)), localized: None,
        };
        let ClipState::Ready(audition) = runtime.library.clip(&tone(1024), None) else { panic!("missing audition") };
        drop(runtime.library.clip(&tone(2048), None));
        runtime.let_go(1.0);
        assert!(runtime.mixer.is_none());
        assert!(runtime.wait().is_some());
        runtime.let_go(OUTPUT_IDLE_SECONDS);
        assert_eq!(runtime.library.stats().cached_bytes, 6144);
        runtime.let_go(1.0 + OUTPUT_IDLE_SECONDS);
        assert_eq!(runtime.library.stats().cached_bytes, 2048);
        assert_eq!(audition.frames, 1024);
        assert!(runtime.wait().is_none());
        drop(audition);
        assert_eq!(runtime.library.release_inactive(), 2048);
    }

    fn plan(id: u64, game: GameId) -> Arc<SoundPlan> {
        let mut plan = SoundPlan::empty(game);
        plan.id = PlanId(id);
        Arc::new(plan)
    }

    fn tick(key: &PlaybackKey, plan: &Arc<SoundPlan>, at: u64) -> Message {
        Message::Tick(Box::new(SceneTick {
            key: key.clone(),
            plan: Some(Arc::clone(plan)),
            step: Step { epoch: 0, sequence: at + 1, from: Tick(at), to: Tick(at + 1), fraction: 0.0, discontinuity: None, tick_rate: 60.0 },
            listener: ListenerState::default(),
            listener_teleported: false,
            listener_cluster: ListenerCluster::default(),
            owners: Vec::new(),
            absent: Vec::new().into(),
            skipped: Vec::new().into(),
            events: StepEvents::default(),
            colliders: None,
            rain: 0.0,
            auditions: Vec::new(),
            paused: false,
            focused: true,
            detail: false,
        }))
    }

    /// Only frames of the app drawn without a page take the focus from it: an
    /// app that draws none leaves it be.
    #[test]
    fn a_page_is_suspended_once_the_app_draws_without_it() {
        let mut runtime = runtime();
        let key = page("a");
        assert!(runtime.turn(vec![tick(&key, &plan(1, GameId::Halo3), 0)], 0.0));
        assert!(runtime.pages[0].plays());
        runtime.turn(Vec::new(), 60.0);
        assert!(runtime.pages[0].plays(), "no frame was drawn");
        runtime.turn(vec![Message::Missing(key.clone())], 61.0);
        assert!(runtime.pages[0].plays(), "it lingers");
        runtime.turn(Vec::new(), 61.0 + FOCUS_LINGER_SECONDS * 2.0);
        assert!(!runtime.pages[0].plays());
        assert_eq!(runtime.pages.len(), 1, "it keeps its world until its tab goes");
        runtime.turn(vec![Message::Retire(key)], 70.0);
        assert!(runtime.pages.is_empty());
    }

    /// Another plan of the same title goes on with the world; another title
    /// gets a world of its own. Switching scene sound off ends them all.
    #[test]
    fn a_new_plan_keeps_the_world_and_off_ends_it() {
        let mut runtime = runtime();
        let key = page("a");
        let world = |runtime: &Runtime| runtime.pages[0].world.as_ref().map(|world| (world.id(), world.plan().id));
        runtime.turn(vec![tick(&key, &plan(1, GameId::Halo3), 0)], 0.0);
        let first = world(&runtime);
        runtime.turn(vec![tick(&key, &plan(2, GameId::Halo3), 1)], 0.1);
        let second = world(&runtime);
        assert_eq!(first.map(|(id, _)| id), second.map(|(id, _)| id));
        assert_eq!(second.map(|(_, plan)| plan), Some(PlanId(2)));
        runtime.turn(vec![tick(&key, &plan(3, GameId::HaloReach), 2)], 0.2);
        assert_ne!(world(&runtime).map(|(id, _)| id), second.map(|(id, _)| id));
        runtime.turn(vec![Message::Prefs(SceneSoundPrefs { enabled: false, ..SceneSoundPrefs::default() })], 0.3);
        assert!(runtime.pages.is_empty() && runtime.focus.is_none());
        assert!(!runtime.turn(vec![Message::End], 0.4));
    }
}
