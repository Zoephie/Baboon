//! Scene sound: the unified sound engine's playback, connected to the
//! previews (Baboon `docs/unified-sound-engine.md` §10).
//!
//! The engine decides what plays (`blam_sim::sound::sound_world::SoundWorld`,
//! one per playback instance) and plays it (`blam_audio`: one session on
//! its own render thread, mixing every world into a bounded ring). This
//! module is the thin host side of that (§10.1):
//!
//! - **One output.** The session's ring is read by **one** continuous rodio
//!   [`Source`] (`f32`, 48 kHz, in the endpoint's layout: stereo, quad, 5.1
//!   or 7.1 from the stream's channel count) played on the sound player's own
//!   output stream ([`super::AudioState`]'s `Engine`, which follows the OS
//!   default device). It zero-fills when the ring is short; it is never a
//!   per-emitter sink. When the output stream is reopened (a new default
//!   device) the source is played on the new stream, in the new stream's
//!   layout, and the session is told the endpoint changed, so blocks
//!   rendered for the old one are dropped.
//! - **Playback worlds.** One world per preview tab, keyed by
//!   [`PlaybackKey`] (the tab's kit and tag key): two panes of one tab show
//!   one playback instance (they share the tab's state) and so one world. A
//!   world's `WorldId` is a slot and a generation ([`WorldSlots`]); a
//!   retired world's slot comes back with a new generation. A new world's
//!   title goes to the session before its first batch
//!   (`AudioControl::set_world_game`, through [`Outbox::name`]).
//! - **Preparation off the UI thread.** A host asks for a plan when its
//!   source (a loaded level, a loaded object), the tab's language or a
//!   preview setting the plan is read with changed ([`wants_plan`]), and
//!   hands a job that reads the plan through the kit's shared tag view
//!   ([`level_job`], [`object_job`]). The job runs on a worker
//!   (`shell::worker::spawn_worker`); its plan is published at the next
//!   update only if it is still the newest asked for (spec §3.3: "publish it
//!   at a defined update boundary only if current"). A plan replacing a
//!   live world is reconciled into it (`SoundWorld::reconcile`); a level that
//!   is not the same level reloaded starts a fresh world.
//! - **One update per frame** (spec §4.2): the session's feedback first,
//!   into the world each request belongs to (`SoundWorld::feedback`); then
//!   level steps against the plans they were built for, new plans, standalone
//!   steps, and focus. Each step supplies the effect onsets and the playing
//!   clip's cue crossings to `SoundWorld::advance`.
//! - **Focus** (§10.2): one focused scene is audible. The tab whose pane has
//!   keyboard focus claims it when it publishes; a world that stops
//!   publishing (its tab hidden) loses it after [`FOCUS_LINGER_SECONDS`].
//!   Every other world is suspended (`SoundWorld::set_paused`: the session
//!   ramps it to silence and freezes its transport, phase kept); explicit
//!   scene pause (Animate off) does the same. Mute and volume are the scene
//!   buses' gain (`SetBusGain`), never the audition's. A pinned world keeps
//!   the focus whatever claims it, until it is unpinned or its tab closes.
//! - **Nothing is dropped** ([`Outbox`]): every batch reaches the session in
//!   its world's order. While the session's queue is full the batches wait,
//!   unbounded; a waiting world's batches merge where the later batch
//!   doesn't use its starting cursor (superseded listener updates coalesce).
//!   A batch the session handed back is sent again ahead of the later ones,
//!   re-sequenced so it is never `Stale` (`dispatch-restore.md`: "do not
//!   mark a request delivered before it enters the queue"; the game drains
//!   and retries, it never discards).
//! - **Tabs closing** retire their worlds ([`SceneAudio::follow_tabs`],
//!   driven with the sound player's from the workspace).
//!
//! The Sound Player's explicit audition is untouched: it keeps its own voice
//! and sink, and stopping it never stops the scene (§10.2).

use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use blam_audio::diagnostics::StateCounts;
use blam_audio::media::{MediaConfig, MediaService};
use blam_audio::session::{AudioSession, SessionConfig, UnacceptedBatch, UnacceptedReason};
use blam_audio::transport::{AudioControl, AudioOutput, TransportConfig, spawn_render_thread};
use blam_audio::{MIX_RATE, OutputLayout};
use blam_sim::effects::effect_step_events::{EDGE_RUN_ORDINAL, EffectClock, EffectInputs, OwnerRemoval};
use blam_sim::effects::effects::times::EffectTimes;
use blam_sim::game::world_clock::{AnimationCueTable, Discontinuity, Step, StepEvent, StepEventKind, StepEvents, Tick, TickTime, WorldClock, device_motion_edge};
use blam_sim::objects::object_functions::{FunctionValues, ParentValue, rest_value};
use blam_sim::objects::object_marker_table::ObjectMarkerTable;
use blam_sim::scenario::scenario::{MergeLog, Placement};
use blam_sim::scenario::scenario_edit::{EditTag, PlacementAddress, address_of};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::game::game_time::AUTHORED_TICK_RATE;
use blam_sim::sound::game_sound::{AnimationClip, AnimationSoundCue, AnimationSounds, cue_occurrences, footstep_materials};
use blam_sim::sound::sound_commands::{BatchScope, Bus, FirstPersonArm, ListenerState, PlaybackFeedback, SoundBatch, SoundOp, SoundSettings};
use blam_sim::sound::sound_environment_definitions::ListenerCluster;
use blam_sim::sound::sound_ids::{OwnerId, WorldId};
use blam_sim::sound::sound_scene::{ObjectSceneInput, OwnerLocator, PrepareOptions, PreparedSoundScene, SceneInput, SoundPlan, prepare_sound_scene};
use blam_sim::sound::sound_world::{DeviceEffectRequest, OwnerPose, OwnerRef, RowEdit, SoundStep, SoundWorld, WORLD_RETIRE_FADE_MS, WorldSnapshot};
use blam_sim::tag_files::normalize_tag_path;
use blam_render::main::main_game::LoadedLevel;
use blam_tags::TagFile;
use blam_tags::game::GameId;
use blam_tags_definitions::runtime::TagReference;
use eframe::egui;
use rodio::{OutputStreamHandle, Source};

use crate::app::kits::kit::KitId;
use crate::app::shell::worker::spawn_worker;
use crate::app::ui_kit::CheckboxUi as _;

mod row_history;
mod scripted_pose;
pub(in crate::app) use row_history::LevelRowTransition;
use row_history::LevelRows;

/// How long a focused world that stopped publishing (its tab hidden) keeps
/// the focus, seconds.
pub(in crate::app) const FOCUS_LINGER_SECONDS: f64 = 0.5;
/// How often the views the cards read are refreshed, seconds.
const VIEW_INTERVAL_SECONDS: f64 = 0.2;
/// How often the output device is checked (the default may change), seconds.
const DEVICE_CHECK_SECONDS: f64 = 1.0;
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
/// How often the UI repaints while a world plays: feedback is drained and
/// queues are topped up on the UI's update (the world keeps at least two
/// pieces or 250 ms ahead, spec §2.3), so this stays well under that.
const SCENE_REPAINT: Duration = Duration::from_millis(50);
/// The gain of a muted scene, dB.
const MUTED_DB: f32 = -96.0;
/// The scene volume's range (linear).
pub(in crate::app) const MAX_SCENE_VOLUME: f32 = 2.0;
/// How long a bus change ramps, milliseconds.
const BUS_RAMP_MS: f32 = 50.0;
/// Frames the scene source reads from the ring at once (in any layout).
const SOURCE_FRAMES: usize = 256;
/// How far a device audition's stand-in motion travels, seconds, when the
/// device's authored `position transition time` did not read (or is 0, a
/// rate the native conversion leaves at 0 and whose motion was not traced):
/// the preview has no device simulation, so the arrival edge follows the
/// start by this much. A preview override (spec §10.2), never used when the
/// tag's time is known ([`device_travel_seconds`]).
pub(in crate::app) const DEVICE_AUDITION_TRAVEL_SECONDS: f64 = 1.0;
/// How long a device audition waits before its stand-in motion when the
/// device names a `delay effect` but its authored `delay time`
/// (`DeviceSounds::delay_s`) did not read, seconds: a preview override
/// (spec §10.2), never used when the tag's time is known
/// ([`device_wait_seconds`]).
pub(in crate::app) const DEVICE_AUDITION_DELAY_SECONDS: f64 = 0.5;
/// The buses the scene volume and mute act on: every scene bus, never the
/// audition's.
const SCENE_BUSES: [Bus; 4] = [Bus::Scene, Bus::Ambience, Bus::Dialogue, Bus::Music];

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
    /// `SceneTick::raining`; a standalone object is dry).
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
    fn settings(&self, language: Option<String>) -> SoundSettings {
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
    /// footstep material) are left to the plan that follows (`plan_stamp`).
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

    /// What of these settings a plan is read with: a change asks for a new
    /// plan (the world reconciles it). Volume and mute are not: they are
    /// bus gains. Player controlled and frame audition are not either: the
    /// plan does not read them, the live world takes them
    /// ([`Self::live_settings`]).
    fn plan_stamp(&self, hasher: &mut DefaultHasher) {
        self.h2_remastered.hash(hasher);
        self.footstep_material.hash(hasher);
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
/// frame wins; else the current one keeps it while it is still alive (it
/// published within [`FOCUS_LINGER_SECONDS`] and its tab is open).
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
// What hosts publish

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
/// clip met them ([`clip_cues_from`]).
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
pub(in crate::app) struct ClipPlay {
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
    Played(ClipPlay),
    /// The user scrubbed it: no cue fires, unless frame audition is on,
    /// when the frames passed over do.
    Scrubbed(ClipPlay),
}

/// The accepted plan that gives meaning to a level's transient row indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct LevelPlanStamp {
    world: WorldId,
    level_id: u64,
    pub(in crate::app) revision: u64,
}

#[derive(Clone, Copy)]
pub(in crate::app) enum SceneTickSource {
    Standalone,
    /// While a level awaits its plan, its host only publishes focus and pause.
    Level(Option<LevelPlanStamp>),
}

/// The function values of one object under a root
/// ([`SceneTick::nested_functions`]).
pub(in crate::app) type NestedFunctions = (OwnerLocator, Vec<(String, f32)>);

/// One preview's step for its world, published after its clock ticked.
pub(in crate::app) struct SceneTick {
    pub(in crate::app) key: PlaybackKey,
    pub(in crate::app) source: SceneTickSource,
    pub(in crate::app) step: Step,
    /// The preview camera.
    pub(in crate::app) listener: ListenerState,
    /// The camera jumped (a go-to, a reset).
    pub(in crate::app) listener_teleported: bool,
    pub(in crate::app) listener_cluster: ListenerCluster,
    /// The scene's weather snapshot (`SoundStep::weather`), `None` where the
    /// host has none (other games, a standalone object): Halo 2's weather
    /// intensity the listener hears (`0..=1`), the scripted global fade's
    /// current value (`weather-writers.md`: H2's audio scale block
    /// `0x4521B9` reads current `0xE953E4`, which BSP load sets to 1 and
    /// only scripts change); Reach's rain amount at the camera
    /// (`ReachRainAudio`, the scenario host's).
    pub(in crate::app) weather: Option<f32>,
    /// Whether it rains at the listener as the level says (ODST: the
    /// atmosphere setting's `Raining` flag at the camera's cluster,
    /// `Halo3LevelAssembly::raining`); `None` where the host knows none.
    /// The card's "Raining" override wins (`SoundStep::raining`).
    pub(in crate::app) raining: Option<bool>,
    /// Owners whose pose changed (an owner not listed keeps its pose).
    pub(in crate::app) owners: Vec<OwnerPose>,
    /// Function values of the objects under a root by locator, owners or
    /// not (`OwnerInputs::nested`): each sent when it changed, applied with
    /// `SoundWorld::set_object_functions` before the step (a non-finite
    /// value: inactive).
    pub(in crate::app) nested_functions: Vec<NestedFunctions>,
    /// Owners deleted this step.
    pub(in crate::app) removed: Vec<OwnerRef>,
    /// Owners the host's simulation did not refresh this step
    /// (`SoundStep::skipped`): the world expires a Reach owner's attachment
    /// loops on the first missed game refresh and re-enters them with the
    /// 500 ms fade on the next (reach-expiry.md, native `0x1401fb550`: a
    /// negative object-eligibility result or a failed listener-connectivity
    /// check skips the emitter). Only what the host really stops refreshing
    /// goes here; a variant child of a skipped root is skipped with it
    /// ([`skipped_with_children`]). Sent on every step it holds (an owner
    /// not listed is refreshed).
    pub(in crate::app) skipped: Vec<OwnerRef>,
    pub(in crate::app) clip: ClipMotion,
    /// Explicit scene pause (Animate off): the world is frozen.
    pub(in crate::app) paused: bool,
    /// The pane has keyboard focus: this world wants to be the audible one.
    pub(in crate::app) focused: bool,
}

/// What a preparation job produced.
pub(in crate::app) struct PreparedScene {
    pub(in crate::app) plan: Result<PreparedSoundScene, String>,
    /// The world's effect attachments (one evaluation with the picture's).
    pub(in crate::app) effects: EffectClock,
    pub(in crate::app) notes: Vec<String>,
    /// The game's footstep materials, for the card's picker.
    pub(in crate::app) footstep_materials: Vec<String>,
    /// A Halo CE or Halo 2 level's object markers, read once with the plan
    /// (`ObjectMarkerTable::build`: the rules the plan's owners were given
    /// their markers by), so the scenario host poses the markers the plan
    /// holds. `None` for every other host.
    pub(in crate::app) markers: Option<Arc<ObjectMarkerTable>>,
    /// A Reach level's weather (palette, dumplings, rain definitions), read
    /// once with the plan, for the host's rain amount at the camera
    /// ([`blam_sim::effects::rain_reach::ReachRainAudio`], the sound step's
    /// `weather`). `None` for every other game and host.
    pub(in crate::app) reach_weather: Option<Arc<blam_sim::effects::rain_reach::ReachWeather>>,
    /// The level objects the plan and the clock were read without (the
    /// editor deleted or replaced them; [`level_job`]).
    pub(in crate::app) deleted: Vec<u32>,
    /// The times of the effects the plan's devices name, run once from 0
    /// (`EffectClock::once_times`), by the plan's `effect_sounds` key:
    /// read with the plan, so a device edge's effect starts on the UI
    /// thread without a tag read ([`start_device_effects`]), each with its
    /// definition's `death_delay` ([`OnceEffect`]).
    pub(in crate::app) device_effects: HashMap<String, OnceEffect>,
    /// The authored `position transition time` (seconds) of each device
    /// definition the plan's owners name, by the definition's path in lower
    /// case ([`device_transition_times`]): read with the plan, so an
    /// audition travels the device's own time without a tag read on the UI
    /// thread. A definition whose field did not read is absent.
    pub(in crate::app) device_travel: HashMap<String, f32>,
    /// The placement roots the plan holds no owner for (they make no sound)
    /// whose variant children it planned, by locator: their level object
    /// and placed transform ([`silent_roots`]), so the host can still
    /// address those children ([`owner_inputs_with`]). Empty for a
    /// standalone object.
    pub(in crate::app) silent_roots: SilentRoots,
    /// The object functions a host with no object table of its own
    /// evaluates at rest ([`RestFunctionTable`]): a Halo 2 level's roots
    /// and answering variant children, a standalone object's answering
    /// variant children. `None` where the host has its own (Halo 3 on
    /// levels) or none applies (Halo CE).
    pub(in crate::app) rest_functions: Option<Arc<RestFunctionTable>>,
    /// The loaded level and its audition inputs, prepared together.
    level_animations: Option<(u64, HashMap<u32, ObjectClips>)>,
    level_rows: Option<LevelRows>,
    level_owners: LevelSoundOwners,
}

/// A preparation job: reads the plan with the options the scene sets.
pub(in crate::app) type PrepareJob = Box<dyn FnOnce(PrepareOptions) -> PreparedScene + Send>;

/// How a new plan takes the place of a world's current one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Replace {
    /// The same scene changed (an edit, a reload of the same level, a
    /// setting): reconcile, keeping matching owners' identity and phase.
    Reconcile,
    /// Another scene (another level loaded): retire the world, start anew.
    Fresh,
}

struct PrepareRequest {
    key: PlaybackKey,
    replace: Replace,
    language: Option<String>,
    job: PrepareJob,
    history: Vec<LevelRowTransition>,
    pose_stamp: Option<u64>,
}

/// What a card shows of one world (refreshed a few times a second).
#[derive(Clone, Default)]
pub(in crate::app) struct SceneView {
    pub(in crate::app) world: Option<WorldId>,
    level_id: Option<u64>,
    pub(in crate::app) game: Option<GameId>,
    pub(in crate::app) snapshot: WorldSnapshot,
    /// The session's counts by state, and its latest peak.
    pub(in crate::app) counts: Option<StateCounts>,
    pub(in crate::app) peak: f32,
    pub(in crate::app) audible: bool,
    pub(in crate::app) paused: bool,
    pub(in crate::app) preparing: bool,
    pub(in crate::app) error: Option<String>,
    pub(in crate::app) notes: Vec<String>,
    pub(in crate::app) footstep_materials: Vec<String>,
    /// What the plan asks its host to supply each step, and a revision that
    /// moves when a new plan landed (hosts then send them again).
    pub(in crate::app) inputs: Arc<Vec<OwnerInputs>>,
    pub(in crate::app) inputs_revision: u64,
    /// The function values the host last sent each owner
    /// ([`OwnerFunctions`]), for a new plan's effect clock to start from.
    functions: OwnerFunctionSnapshot,
    /// The plan's devices, for the card's audition.
    pub(in crate::app) devices: Vec<DeviceEntry>,
    /// This world holds the pinned listener.
    pub(in crate::app) pinned: bool,
    /// A Halo CE or Halo 2 level's object markers, read with the plan
    /// ([`PreparedScene::markers`]).
    pub(in crate::app) markers: Option<Arc<ObjectMarkerTable>>,
    /// A Reach level's weather ([`PreparedScene::reach_weather`]).
    pub(in crate::app) reach_weather: Option<Arc<blam_sim::effects::rain_reach::ReachWeather>>,
    /// The object functions the host evaluates at rest
    /// ([`PreparedScene::rest_functions`]).
    pub(in crate::app) rest_functions: Option<Arc<RestFunctionTable>>,
    /// The placed objects whose animation graph has cues, by level object,
    /// for the card's animation audition ([`object_clips`]).
    pub(in crate::app) object_clips: Arc<HashMap<u32, ObjectClips>>,
    animation_owners: Arc<HashMap<u32, OwnerId>>,
    ready_pose_stamp: Option<u64>,
    /// The animation auditions playing: their object and clip.
    pub(in crate::app) animation_auditions: Vec<(u32, String)>,
    /// The listener is underwater this step (`SoundWorld::listener_is_underwater`).
    pub(in crate::app) underwater: bool,
}

impl SceneView {
    fn level_plan(&self) -> Option<LevelPlanStamp> {
        Some(LevelPlanStamp { world: self.world?, level_id: self.level_id?, revision: self.inputs_revision })
    }
}

/// A placed object's animation graph and its clips that have a cue (a
/// sound, an effect or a foot key): what the card can audition.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) struct ObjectClips {
    pub(in crate::app) graph: String,
    pub(in crate::app) clips: Arc<[AnimationClip]>,
    /// This unit's impulse tracker distinguishes scripted animation.
    scripted_location: bool,
    variant: Option<String>,
    scripted_source: Option<Arc<scripted_pose::Source>>,
}

impl ObjectClips {
    fn contains_audition(&self, audition: &AnimationAudition) -> bool {
        audition.scripted.as_ref().is_none_or(|pose| {
            self.scripted_location && pose.variant == self.variant && pose.source == self.scripted_source
        })
            && self.graph.eq_ignore_ascii_case(&audition.graph)
            && self.clips.contains(&audition.clip)
    }
}

/// The plan's placed objects that can audition a clip: each level object
/// whose owner the plan gave a graph (the plan keeps a level object's graph
/// only when it has a cue), with that graph's cued clips. Objects with none
/// are left out.
pub(in crate::app) fn object_clips(plan: &SoundPlan) -> HashMap<u32, ObjectClips> {
    let mut out = HashMap::new();
    let mut by_graph = HashMap::<String, Arc<[AnimationClip]>>::new();
    for owner in &plan.owners {
        let (Some(object), Some(graph)) = (owner.level_object, owner.animation_graph.as_ref()) else { continue };
        if !matches!(owner.locator, OwnerLocator::Placement { .. }) {
            continue;
        }
        let key = graph.to_ascii_lowercase();
        let Some(sounds) = plan.animation_sounds.get(&key) else { continue };
        let clips = by_graph.entry(key).or_insert_with(|| sounds.cued_clips().cloned().collect());
        if !clips.is_empty() {
            out.insert(object, ObjectClips {
                graph: graph.clone(), clips: Arc::clone(clips), scripted_location: owner.supports_user_animation_location(plan.game),
                variant: owner.variant.clone(), scripted_source: None,
            });
        }
    }
    out
}

/// What the card asks of a world's animation auditions.
#[derive(Debug)]
pub(in crate::app) enum AnimationRequest {
    /// Play this audition (replacing the object's current one).
    Play(AnimationAudition),
    /// Stop the object's audition.
    Stop(u32),
}

impl AnimationRequest {
    fn owner(&self) -> u32 {
        match self {
            Self::Play(audition) => audition.owner,
            Self::Stop(owner) => *owner,
        }
    }
}

/// A placed object's clip played through its cues: the card's "Audition
/// animation", a preview override (spec §10.2: the level plays no clip by
/// itself, `ClipMotion::None`). The clip travels at the authored rate
/// ([`AUTHORED_TICK_RATE`] frames a second) while the world runs, and its
/// cues reach the object's owner through the same path as the object
/// preview's clip ([`clip_cues_for`]: owner = the level object, its cues'
/// markers the ones the host poses on it). A looping clip wraps to its loop
/// frame and plays until stopped; one that does not loop crosses its
/// terminal frames once and ends ([`ClipPlay::ended`]).
#[derive(Debug)]
pub(in crate::app) struct AnimationAudition {
    pub(in crate::app) owner: u32,
    pub(in crate::app) graph: String,
    pub(in crate::app) clip: AnimationClip,
    pub(in crate::app) looping: bool,
    /// Explicit Halo 2 `user_animation` audition. Only this clip is
    /// decoded, on a worker, before its first cue can fire.
    scripted: Option<Box<scripted_pose::Playback>>,
    /// Where the clip is, frames (wrapped into the clip).
    position: f32,
    done: bool,
}

impl AnimationAudition {
    pub(in crate::app) fn new(owner: u32, graph: String, clip: AnimationClip, looping: bool) -> Self {
        Self { owner, graph, clip, looping, scripted: None, position: 0.0, done: false }
    }

    /// It played to its end (a clip that does not loop).
    pub(in crate::app) fn done(&self) -> bool {
        self.done
    }

    /// The clip's travel over `seconds` of world time, unwrapped as the
    /// object preview reports it (`advance_playback_clock`): a looping clip
    /// continues from its loop frame on the next lap, one that does not
    /// loop stops at its last frame and completes. `None` when it does not
    /// move (no time, or done).
    pub(in crate::app) fn travel(&mut self, seconds: f64) -> Option<ClipPlay> {
        let count = f32::from(self.clip.frame_count);
        if self.done || count <= 0.0 || !(seconds.is_finite() && seconds > 0.0) {
            return None;
        }
        let from = self.position;
        let to = from + seconds as f32 * AUTHORED_TICK_RATE;
        let loop_frame = f32::from(self.clip.loop_frame.min(self.clip.frame_count.saturating_sub(1)));
        if self.looping {
            self.position = if to < count { to } else { loop_frame + (to - loop_frame) % (count - loop_frame).max(1.0) };
            return Some(ClipPlay { name: self.clip.name.clone(), from, to, frame_count: count, loop_frame, reverse: false, ended: false });
        }
        let last = (count - 1.0).max(0.0);
        let ended = to >= last;
        if ended {
            self.position = last;
            self.done = true;
        } else {
            self.position = to;
        }
        Some(ClipPlay { name: self.clip.name.clone(), from, to, frame_count: count, loop_frame: count, reverse: false, ended })
    }
}

/// Files under a kit that changed on disk (the folder watch's burst).
struct FilesChanged {
    kit: KitId,
    paths: Vec<PathBuf>,
    pose_inputs: bool,
    /// The watch lost events: anything may have changed.
    anything: bool,
}

#[derive(Default)]
struct HubInner {
    prefs: SceneSoundPrefs,
    /// The card changed `prefs`: the workspace copies them to the
    /// preferences.
    prefs_edited: bool,
    ticks: Vec<SceneTick>,
    prepares: Vec<PrepareRequest>,
    /// The newest stamp asked for, by instance.
    stamps: HashMap<PlaybackKey, u64>,
    views: HashMap<PlaybackKey, SceneView>,
    /// The scene's own status line (no output device, a refused batch).
    status: Option<String>,
    /// The card pinned (`Some(Some)`) or unpinned (`Some(None)`) a world.
    pin: Option<Option<PlaybackKey>>,
    /// Device auditions the card asked for.
    auditions: Vec<(PlaybackKey, WorldId, u64, DeviceAudition)>,
    /// Animation auditions the card asked for or stopped.
    animation_requests: Vec<(PlaybackKey, LevelPlanStamp, OwnerId, AnimationRequest)>,
    /// Kit files that changed (`files_changed`).
    changed: Vec<FilesChanged>,
    /// The card's Retry asked to reopen the output after recovery gave up.
    retry_output: bool,
    /// Output recovery gave up ([`OutputRecovery::exhausted`]): the card
    /// offers Retry.
    output_exhausted: bool,
}

/// Where the previews (drawn deep inside panes, with no reach to the app)
/// and [`SceneAudio`] meet: in egui memory, one per context.
#[derive(Clone, Default)]
pub(in crate::app) struct SceneAudioHub(Arc<Mutex<HubInner>>);

impl SceneAudioHub {
    fn with<R>(&self, f: impl FnOnce(&mut HubInner) -> R) -> R {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The context's hub. It holds scene sound off until the workspace's first
/// update hands it the preferences' settings ([`SceneAudio::process`]), so
/// a context no workspace updates (a headless shot, a test) plays nothing
/// unless it turns scene sound on.
pub(in crate::app) fn hub(ctx: &egui::Context) -> SceneAudioHub {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_insert_with(egui::Id::unique("scene-audio-hub"), || {
            SceneAudioHub(Arc::new(Mutex::new(HubInner { prefs: SceneSoundPrefs { enabled: false, ..SceneSoundPrefs::default() }, ..HubInner::default() })))
        })
        .clone()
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

/// The stamp a plan for `key` would be read at, when it is not the one
/// already asked for: `source` (the host's: a loaded level's id, a loaded
/// object's geometry and variant), the tab's `language` and the settings a
/// plan is read with. `None`: the plan asked for is current.
pub(in crate::app) fn wants_plan(ctx: &egui::Context, key: &PlaybackKey, source: u64, language: Option<&str>) -> Option<u64> {
    hub(ctx).with(|hub| {
        let mut hasher = DefaultHasher::new();
        source.hash(&mut hasher);
        language.hash(&mut hasher);
        hub.prefs.plan_stamp(&mut hasher);
        let stamp = hasher.finish();
        (hub.stamps.get(key) != Some(&stamp)).then_some(stamp)
    })
}

/// Ask for a plan at `stamp` (from [`wants_plan`]), read by `job`.
pub(in crate::app) fn request_plan(ctx: &egui::Context, key: PlaybackKey, stamp: u64, replace: Replace, language: Option<String>, job: PrepareJob) {
    request_level_plan(ctx, key, stamp, replace, language, job, Vec::new(), None);
}

/// The level's latest history is resolved against the accepted plan when
/// this request lands, never against a superseded request.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn request_level_plan(
    ctx: &egui::Context, key: PlaybackKey, stamp: u64, replace: Replace, language: Option<String>,
    job: PrepareJob, history: Vec<LevelRowTransition>, pose_stamp: Option<u64>,
) {
    hub(ctx).with(|hub| {
        hub.stamps.insert(key.clone(), stamp);
        hub.prepares.push(PrepareRequest { key, replace, language, job, history, pose_stamp });
    });
    ctx.request_repaint();
}

/// Publish a preview's step for its world.
pub(in crate::app) fn publish(ctx: &egui::Context, tick: SceneTick) {
    hub(ctx).with(|hub| hub.ticks.push(tick));
}

/// The card's view of `key`'s world.
pub(in crate::app) fn view(ctx: &egui::Context, key: &PlaybackKey) -> Option<SceneView> {
    hub(ctx).with(|hub| hub.views.get(key).cloned())
}

/// The function values `key`'s host last sent each owner
/// ([`OwnerFunctions`]; empty before any), for [`level_job`] and
/// [`object_job`]: the effect clock they build starts its attachment runs
/// at the host's A scales.
pub(in crate::app) fn owner_functions_of(ctx: &egui::Context, key: &PlaybackKey) -> OwnerFunctionSnapshot {
    hub(ctx).with(|hub| hub.views.get(key).map(|view| view.functions.clone()).unwrap_or_default())
}

/// What `key`'s plan asks its host to supply each step, and the plan's
/// revision (it moves when a new plan landed). Cheap: no snapshot copy.
pub(in crate::app) fn owner_inputs_of(ctx: &egui::Context, key: &PlaybackKey) -> Option<(Arc<Vec<OwnerInputs>>, u64)> {
    hub(ctx).with(|hub| hub.views.get(key).map(|view| (Arc::clone(&view.inputs), view.inputs_revision)))
}

/// The accepted row layout and the host inputs built against it.
pub(in crate::app) fn level_owner_inputs(ctx: &egui::Context, key: &PlaybackKey, level_id: u64) -> Option<(LevelPlanStamp, Arc<Vec<OwnerInputs>>)> {
    hub(ctx).with(|hub| {
        let view = hub.views.get(key)?;
        let plan = view.level_plan().filter(|plan| plan.level_id == level_id)?;
        Some((plan, Arc::clone(&view.inputs)))
    })
}

/// The weather `key`'s plan was read with, for a Reach level
/// ([`PreparedScene::reach_weather`]); `None` elsewhere or before a plan.
pub(in crate::app) fn reach_weather_of(ctx: &egui::Context, key: &PlaybackKey) -> Option<Arc<blam_sim::effects::rain_reach::ReachWeather>> {
    hub(ctx).with(|hub| hub.views.get(key).and_then(|view| view.reach_weather.clone()))
}

/// The object functions `key`'s host evaluates at rest
/// ([`PreparedScene::rest_functions`]); `None` where the host keeps its
/// own, or before a plan.
pub(in crate::app) fn rest_functions_of(ctx: &egui::Context, key: &PlaybackKey) -> Option<Arc<RestFunctionTable>> {
    hub(ctx).with(|hub| hub.views.get(key).and_then(|view| view.rest_functions.clone()))
}

/// The object markers `key`'s plan was read with, for a Halo CE or Halo 2
/// level ([`PreparedScene::markers`]); `None` elsewhere or before a plan.
pub(in crate::app) fn object_markers_of(ctx: &egui::Context, key: &PlaybackKey) -> Option<Arc<ObjectMarkerTable>> {
    hub(ctx).with(|hub| hub.views.get(key).and_then(|view| view.markers.clone()))
}

/// The accepted sound plan for the level the viewport is drawing. Level IDs
/// also distinguish tabs with the same tag key in different kits.
pub(in crate::app) fn view_for_level(ctx: &egui::Context, tab_key: &str, level_id: u64) -> Option<SceneView> {
    hub(ctx).with(|hub| hub.views.iter()
        .find(|(key, view)| key.key == tab_key && view.level_id == Some(level_id))
        .map(|(_, view)| view.clone()))
}

#[cfg(test)]
pub(in crate::app) fn test_publish_level_view(ctx: &egui::Context, key: PlaybackKey, level_id: u64, snapshot: WorldSnapshot) {
    hub(ctx).with(|hub| hub.views.insert(key, SceneView { level_id: Some(level_id), snapshot, ..SceneView::default() }));
}

/// Tests: `key`'s view once a plan asking its host for `inputs` landed as
/// `revision`, without a job to run.
#[cfg(test)]
pub(in crate::app) fn test_publish_inputs(ctx: &egui::Context, key: PlaybackKey, revision: u64, inputs: Vec<OwnerInputs>, rest: Option<RestFunctionTable>) {
    let view = SceneView { inputs: Arc::new(inputs), inputs_revision: revision, rest_functions: rest.map(Arc::new), ..SceneView::default() };
    hub(ctx).with(|hub| hub.views.insert(key, view));
}

/// The scene's status line, if it has one.
pub(in crate::app) fn status(ctx: &egui::Context) -> Option<String> {
    hub(ctx).with(|hub| hub.status.clone())
}

/// Pin (or unpin) `key`'s world as the audible one: it keeps the focus
/// whatever tab claims it, until unpinned or its tab closes (spec §10.2).
pub(in crate::app) fn set_pinned(ctx: &egui::Context, key: &PlaybackKey, pinned: bool) {
    hub(ctx).with(|hub| hub.pin = Some(pinned.then(|| key.clone())));
    ctx.request_repaint();
}

/// Audition a device of the displayed plan: the edges an open (or close)
/// would make, from the next step (a preview override; [`DeviceAudition`]).
fn audition_device(ctx: &egui::Context, key: &PlaybackKey, view: &SceneView, device: &DeviceEntry, open: bool) {
    let Some(world) = view.world else { return };
    let wait = device_wait_seconds(device.delay_s, device.delay);
    let audition = DeviceAudition::new(device.owner, device.child.clone(), open, wait).with_travel(device.travel_seconds());
    hub(ctx).with(|hub| hub.auditions.push((key.clone(), world, view.inputs_revision, audition)));
    ctx.request_repaint();
}

/// The card addresses objects from the plan it displayed.
fn request_animation(ctx: &egui::Context, key: &PlaybackKey, view: &SceneView, level_id: u64, request: AnimationRequest) {
    if let Some(plan) = view.level_plan().filter(|plan| plan.level_id == level_id)
        && let Some(&owner) = view.animation_owners.get(&request.owner())
    {
        hub(ctx).with(|hub| hub.animation_requests.push((key.clone(), plan, owner, request)));
        ctx.request_repaint();
    }
}

/// Whether `kit`'s scene sound is in use: scene sound is on and a preview of
/// the kit has asked for a plan (its stamp stands until the tab closes or
/// scene sound is turned off). The workspace watches the kit's sound media
/// folders only meanwhile ([`sound_media_folders`]).
pub(in crate::app) fn kit_in_use(ctx: &egui::Context, kit: KitId) -> bool {
    hub(ctx).with(|hub| hub.prefs.enabled && (hub.stamps.keys().any(|key| key.kit == kit) || hub.views.keys().any(|key| key.kit == kit)))
}

/// The folders beside a kit's tags folder `tags_root` holding the sound
/// media scene sound reads outside it: the FMOD banks (`<kit>/fmod/pc`,
/// `*.fsb` and `*.fsb.info`: Halo 3, ODST, Reach) and the Wwise packages
/// and banks (`<kit>/sound/pc`, `*.pck` and `*.bnk`: Halo 4, H2AMP),
/// as blam-tags finds them (`audio::fmod_bank_dir`,
/// `audio::wwise_package_dir`). The tags folder's own watch does not see
/// them (audit g1:91).
pub(in crate::app) fn sound_media_folders(tags_root: &std::path::Path) -> [PathBuf; 2] {
    [blam_tags::audio::fmod_bank_dir(tags_root), blam_tags::audio::wwise_package_dir(tags_root)]
}

/// Whether output recovery gave up (the card offers Retry).
pub(in crate::app) fn output_exhausted(ctx: &egui::Context) -> bool {
    hub(ctx).with(|hub| hub.output_exhausted)
}

/// The card's Retry: reopen the output (recovery starts again, `wwise-reset.md`:
/// an explicit reset rearms the retry budget).
pub(in crate::app) fn retry_output(ctx: &egui::Context) {
    hub(ctx).with(|hub| hub.retry_output = true);
    ctx.request_repaint();
}

/// Tests: a preview of `key` asked for a plan (the stamp [`kit_in_use`]
/// reads), without a job to run.
#[cfg(test)]
pub(in crate::app) fn claim_plan_for_test(ctx: &egui::Context, key: PlaybackKey) {
    hub(ctx).with(|hub| {
        hub.stamps.insert(key, 0);
    });
}

/// Tests: the file changes [`files_changed`] queued, as (kit, paths,
/// anything), taken.
#[cfg(test)]
pub(in crate::app) fn take_changed_for_test(ctx: &egui::Context) -> Vec<(KitId, Vec<PathBuf>, bool)> {
    hub(ctx).with(|hub| std::mem::take(&mut hub.changed).into_iter().map(|change| (change.kit, change.paths, change.anything)).collect())
}

/// Files under `kit` changed on disk (the folder watch's settled burst;
/// `anything` when it lost events). Media changes invalidate the session
/// cache and request new plans. Halo 2 pose input changes request new plans
/// without flushing media. The workspace calls this from
/// `check_open_tags_on_watch` with the burst's paths: the tags folder's,
/// and the kit's sound media folders' ([`sound_media_folders`], watched
/// while [`kit_in_use`]), whose banks and packages lie outside it.
pub(in crate::app) fn files_changed(ctx: &egui::Context, kit: KitId, paths: &[&std::path::Path], anything: bool) {
    let pose_inputs = paths.iter().any(|path| is_pose_source(path));
    let paths: Vec<PathBuf> = paths.iter().filter(|path| is_sound_source(path)).map(|path| path.to_path_buf()).collect();
    if paths.is_empty() && !anything && !pose_inputs {
        return;
    }
    hub(ctx).with(|hub| {
        if hub.prefs.enabled {
            hub.changed.push(FilesChanged { kit, paths, pose_inputs, anything });
        }
    });
    ctx.request_repaint();
}

/// An editor commit can land after the level drew but before its audio
/// tick is consumed. Invalidate that prepared pose in the same pump.
pub(in crate::app) fn pose_document_edited(ctx: &egui::Context, kit: KitId, key: &str) {
    if let Some(path) = crate::core::tag_key::file_key_path(key)
        && is_pose_source(path)
    {
        files_changed(ctx, kit, &[path], false);
    }
}

// ---------------------------------------------------------------------------
// What the plan asks of its host

/// What a host supplies one owner each step, read from the plan when it
/// lands: posed markers where it places sound at markers, and the object
/// function values its loops read (so a loop's scale is the object's, not a
/// default: FIXES.md tier 1 #3, `vehicle-inputs.md`).
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::app) struct OwnerInputs {
    /// `Some(index)`: a level object (its `Level::objects` index); `None`:
    /// the standalone root.
    pub(in crate::app) level_object: Option<u32>,
    /// It places sound at markers: an attachment names one, or it runs
    /// effects or animation cues (which may), or a planned variant child
    /// hangs from one of its markers. Its posed markers are sent
    /// (`ce-moving-marker.md`: a marker is posed, not baked; the world
    /// otherwise falls back to the object point).
    pub(in crate::app) markers: bool,
    /// The object function names its attachments' loops read (`primary scale`
    /// and the alternate function), lowercase, each once; an inactive one is
    /// sent as NaN, its `turn off with` included. Halo CE names its outputs (`a
    /// out` … `d out`: [`ce_function_values_active`]).
    pub(in crate::app) functions: Vec<String>,
    /// The planned variant children under this root, parents before their
    /// children: the host poses them from the root's pose each time it sends
    /// one ([`child_poses`]), so they follow the root's animation and moves.
    pub(in crate::app) children: Vec<ChildMount>,
    /// The variant children and held weapons under this root that read a
    /// function of their own or answer one their children read, owners or
    /// not, and the root itself where it answers one and is no owner
    /// (`SoundPlan::nested_functions`): the host evaluates each name on
    /// that object and sends the values by locator
    /// (`SceneTick::nested_functions`, `SoundWorld::set_object_functions`).
    /// A silent intermediate child is no owner, yet the game's parent walk
    /// stops there (`object_get_function_value`: Ares `objects.cpp:4076`).
    pub(in crate::app) nested: Vec<NestedInput>,
}

/// An object under a root whose functions the host evaluates
/// ([`OwnerInputs::nested`]).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) struct NestedInput {
    pub(in crate::app) locator: OwnerLocator,
    /// Its variant-child slots from the root, outermost first (each the
    /// element of its parent's variant's `objects`, the game's
    /// `child_variant_index`): the path a host walks in its object table.
    /// None: the root itself.
    pub(in crate::app) slots: Vec<u16>,
    /// The names evaluated on it, lowercase, each once.
    pub(in crate::app) functions: Vec<String>,
}

/// The slots from the root down to `locator` (outermost first), `None`
/// when it is not a child.
fn child_slots(locator: &OwnerLocator) -> Option<Vec<u16>> {
    let mut slots = Vec::new();
    let mut at = locator;
    while let OwnerLocator::Child { parent, slot } = at {
        slots.push(*slot);
        at = parent;
    }
    if slots.is_empty() {
        return None;
    }
    slots.reverse();
    Some(slots)
}

/// Where a planned variant child hangs, as the plan mounted it
/// (`create_variant_children`: the child's `child marker` on the parent's
/// `parent marker`; a marker not found: the parent's origin).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) struct ChildMount {
    pub(in crate::app) locator: OwnerLocator,
    /// The parent: `None` the root, `Some(i)` the `i`th mount in the same
    /// list (always an earlier one).
    pub(in crate::app) parent: Option<usize>,
    /// The parent's marker it hangs from, if it names one.
    pub(in crate::app) parent_marker: Option<String>,
    /// How the plan found that marker's frame.
    pub(in crate::app) frame: MountFrame,
    /// The parent's world transform when planned.
    pub(in crate::app) parent_planned: [f32; 12],
    /// The child's world transform when planned.
    pub(in crate::app) planned: [f32; 12],
    /// The child's node zero in its own space at the default pose
    /// (`PlannedOwner::node_zero`), for [`child_poses`] to place a missed
    /// marker (family-lifetimes.md: Halo 2, 3 and ODST); `None` when the
    /// plan read no model for it.
    pub(in crate::app) node_zero: Option<[f32; 12]>,
}

/// How a child's mount marker was found when the plan was made.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) enum MountFrame {
    /// At the parent's origin: no marker named, or the parent's known
    /// markers have none of that name.
    Origin,
    /// The parent's own marker frame (its own space), from the plan.
    Planned([f32; 12]),
    /// The plan did not know the parent's markers (the root is not planned,
    /// or its markers were not read): the host's rest (unanimated) markers
    /// of the root give the frame; none of that name is the origin.
    Rest,
}

/// The root an owner's inputs go to: `Some(None)` the standalone root,
/// `Some(Some(i))` level object `i`: a planned placement's, else a silent
/// root's (`silent`: a placement that makes no sound, so the plan holds no
/// owner for it, yet its variant children were planned under its locator,
/// [`silent_roots`]); `None` when it cannot be addressed (a placement root
/// neither holds).
fn input_root(plan: &SoundPlan, silent: &SilentRoots, locator: &OwnerLocator) -> Option<Option<u32>> {
    match locator {
        OwnerLocator::Standalone { .. } => Some(None),
        OwnerLocator::Placement { .. } => plan.owners.iter().find(|o| &o.locator == locator).and_then(|o| o.level_object).or_else(|| silent.get(locator).map(|root| root.level_object)).map(Some),
        OwnerLocator::Child { parent, .. } => input_root(plan, silent, parent),
        OwnerLocator::Environment => None,
    }
}

/// A placement root that makes no sound (the plan holds no owner for it)
/// under which the plan placed variant children ([`silent_roots`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app) struct SilentRoot {
    /// Its `Level::objects` index.
    pub(in crate::app) level_object: u32,
    /// Its placed transform (`placement_transform`, the plan's seed
    /// transform for it, which its children were mounted from).
    pub(in crate::app) transform: [f32; 12],
}

/// Silent roots by their placement locator.
pub(in crate::app) type SilentRoots = HashMap<OwnerLocator, SilentRoot>;

/// The placement locator the sound plan gives level object `index`
/// (`sound_scene`'s level walk: the tag that holds the placement, the
/// scenario or the merged resource or child scenario by `edit_tag_of`, its
/// object type and block row). `None` for an index the level lacks.
fn level_placement_locator(level: &Level, index: usize) -> Option<OwnerLocator> {
    use blam_sim::scenario::scenario_edit::{EditTag, edit_tag_of};
    let scenario = &level.scenario;
    let created = level.objects.get(index)?;
    let p = scenario.placements.get(created.placement as usize)?;
    let source = match edit_tag_of(p.source, &scenario.merges) {
        Some(EditTag::Merged { path, .. }) => path,
        Some(EditTag::Scenario) | None => scenario.path.clone(),
    };
    Some(OwnerLocator::Placement { source, kind: p.kind.into(), block_index: p.block_index })
}

/// The placement roots of `plan`'s variant children that the plan holds no
/// owner for (they make no sound of their own: no attachment, effect,
/// device sound or cued graph), with their level object and placed
/// transform, found in `level` by the locator the plan gave them
/// ([`level_placement_locator`]). A child's locator names its root even when the
/// root is no owner (`sound_scene::add_owner` plans every child of the
/// variant the object is made as), so its children stay addressable:
/// posed with the root, and given the values it answers for them.
pub(in crate::app) fn silent_roots(level: &Level, plan: &SoundPlan) -> SilentRoots {
    fn root_of(locator: &OwnerLocator) -> &OwnerLocator {
        match locator {
            OwnerLocator::Child { parent, .. } => root_of(parent),
            other => other,
        }
    }
    let answering = plan.answering_ancestors();
    let children = plan.owners.iter().map(|owner| &owner.locator).filter(|locator| matches!(locator, OwnerLocator::Child { .. }));
    let mut wanted: Vec<OwnerLocator> = Vec::new();
    for locator in children.chain(answering.iter()) {
        let root = root_of(locator);
        if matches!(root, OwnerLocator::Placement { .. }) && !wanted.contains(root) && !plan.owners.iter().any(|o| &o.locator == root) {
            wanted.push(root.clone());
        }
    }
    let mut out = SilentRoots::new();
    if wanted.is_empty() {
        return out;
    }
    for index in 0..level.objects.len() {
        let Some(locator) = level_placement_locator(level, index) else { continue };
        if !wanted.contains(&locator) || out.contains_key(&locator) {
            continue;
        }
        let (Ok(level_object), Some(p)) = (u32::try_from(index), level.objects.get(index).and_then(|created| level.scenario.placements.get(created.placement as usize))) else { continue };
        out.insert(locator, SilentRoot { level_object, transform: blam_sim::objects::object_placement::placement_transform(p) });
    }
    out
}

/// `out`'s entry for `level_object`, added (empty) at the end if new.
fn inputs_entry(out: &mut Vec<OwnerInputs>, level_object: Option<u32>) -> &mut OwnerInputs {
    let index = match out.iter().position(|inputs| inputs.level_object == level_object) {
        Some(index) => index,
        None => {
            out.push(OwnerInputs { level_object, ..OwnerInputs::default() });
            out.len() - 1
        }
    };
    &mut out[index]
}

/// [`owner_inputs_with`] with no silent roots (a standalone object's plan,
/// or a level whose roots all make sound). The tests' shorthand.
#[cfg(test)]
pub(in crate::app) fn owner_inputs(plan: &SoundPlan) -> Vec<OwnerInputs> {
    owner_inputs_with(plan, &SilentRoots::new())
}

/// The roots (level objects and the standalone root) whose markers or
/// functions the plan reads, and the variant children hung under each.
/// A child whose root is a placement the plan does not hold (it makes no
/// sound itself) is addressed through `silent` ([`silent_roots`]: the
/// root's level object and placed transform, found by the locator the
/// child names); one whose root neither holds, or whose own parent child
/// is not planned, cannot be addressed and keeps its planned transform.
pub(in crate::app) fn owner_inputs_with(plan: &SoundPlan, silent: &SilentRoots) -> Vec<OwnerInputs> {
    let mut out: Vec<OwnerInputs> = Vec::new();
    for owner in &plan.owners {
        let OwnerLocator::Child { parent, .. } = &owner.locator else {
            let level_object = match &owner.locator {
                OwnerLocator::Placement { .. } => match owner.level_object {
                    Some(index) => Some(index),
                    None => continue,
                },
                OwnerLocator::Standalone { .. } => None,
                OwnerLocator::Child { .. } | OwnerLocator::Environment => continue,
            };
            let markers = owner.attachments.iter().any(|a| a.marker.as_deref().is_some_and(|m| !m.is_empty())) || !owner.effects.is_empty() || owner.animation_graph.is_some();
            // Its scales (not their `turn off with`: a scale's own evaluation
            // asks its gate and sends the scale inactive while that is off,
            // in every title and view, `SoundWorld::activity_unavailable`)
            // and, with Wwise, the functions its `Sound RTPCs` and `Sound
            // Sweeteners` rows publish.
            let mut functions = plan.functions_read_by(owner);
            // The names its model variant children ask it for
            // (`SoundPlan::functions_answered_for_children`): a child whose
            // definition does not answer a name reads its parent's value,
            // up the chain (`object_get_function_value`: Ares
            // `objects.cpp:4076`; Halo 2 `0x86F2F0`, Reach `0x140D47160`,
            // Halo 4 `0x140E43910`, H2AMP `0x140E429E0`), and the world
            // copies the root's supplied value onto the child
            // (`SoundWorld::resolve_parent_functions`). The host evaluates
            // them on the root like its own, so a turret's loop that reads
            // its vehicle's function hears the vehicle's live value.
            for name in plan.functions_answered_for_children(&owner.locator) {
                if !functions.contains(&name) {
                    functions.push(name);
                }
            }
            if markers || !functions.is_empty() {
                let entry = inputs_entry(&mut out, level_object);
                entry.markers |= markers;
                for name in functions {
                    if !entry.functions.contains(&name) {
                        entry.functions.push(name);
                    }
                }
            }
            continue;
        };
        let Some(root) = input_root(plan, silent, &owner.locator) else { continue };
        let parent_owner = plan.owners.iter().find(|o| &o.locator == parent.as_ref());
        let parent_is_root = !matches!(parent.as_ref(), OwnerLocator::Child { .. });
        let parent_marker = owner.parent_marker.as_deref().map(str::trim).filter(|m| !m.is_empty()).map(str::to_owned);
        let frame = match (&parent_marker, parent_owner) {
            (None, _) => MountFrame::Origin,
            (Some(name), Some(p)) if p.markers_known => {
                p.markers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map_or(MountFrame::Origin, |(_, local)| MountFrame::Planned(*local))
            }
            (Some(name), Some(p)) => p.markers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map_or(MountFrame::Rest, |(_, local)| MountFrame::Planned(*local)),
            (Some(_), None) => MountFrame::Rest,
        };
        let parent_planned = match (parent_owner, silent.get(parent.as_ref())) {
            (Some(p), _) => p.transform,
            // A silent root stood where it is placed when planned (the
            // plan mounted its children from that transform).
            (None, Some(root)) if parent_is_root => root.transform,
            // The standalone root stands at the origin when planned.
            (None, _) if parent_is_root => blam_tags::math::matrix_math::IDENTITY_TRANSFORM,
            (None, _) => continue,
        };
        let parent_index = if parent_is_root {
            None
        } else {
            let mounted = out.iter().find(|inputs| inputs.level_object == root).and_then(|inputs| inputs.children.iter().position(|mount| &mount.locator == parent.as_ref()));
            let Some(index) = mounted else { continue };
            Some(index)
        };
        let entry = inputs_entry(&mut out, root);
        if parent_is_root && parent_marker.is_some() && !matches!(frame, MountFrame::Origin) {
            entry.markers = true;
        }
        entry.children.push(ChildMount { locator: owner.locator.clone(), parent: parent_index, parent_marker, frame, parent_planned, planned: owner.transform, node_zero: owner.node_zero });
    }
    // The variant children's and held weapons' own functions and those they
    // answer their children, owner or not (a root's are asked of it above),
    // and a silent root's answers: no owner to carry them on its pose, so
    // by locator with no slots (the root object itself).
    for (locator, functions) in plan.nested_functions() {
        let slots = match child_slots(&locator) {
            Some(slots) => slots,
            None if silent.contains_key(&locator) || matches!(locator, OwnerLocator::Standalone { .. }) => Vec::new(),
            None => continue,
        };
        let Some(root) = input_root(plan, silent, &locator) else { continue };
        inputs_entry(&mut out, root).nested.push(NestedInput { locator, slots, functions });
    }
    out
}

/// The poses of a root's variant children (contract 6): each child hangs
/// where the plan mounted it, moved with its parent's marker
/// (`create_variant_children` keeps the child's `child marker` on the
/// parent's `parent marker`; `ce-moving-marker.md`: a marker is posed each
/// step, never baked). With `M` the parent's marker frame in the world now,
/// `M₀` the same frame when planned and `T₀` the child's planned transform,
/// the child stands at `M · M₀⁻¹ · T₀`: the plan's mount, carried by the
/// marker's motion. A mount at the origin follows the parent's transform.
///
/// `root_now` is the root's transform this step, `root_markers` its posed
/// markers in the world (empty: its markers move with `root_now`),
/// `root_rest` its rest markers in its own space (for [`MountFrame::Rest`]).
/// A child of a child follows that child's new transform (children are not
/// animated: their markers are the plan's under it).
pub(in crate::app) fn child_poses(
    root_now: &[f32; 12],
    root_markers: &[(String, [f32; 12])],
    root_rest: &[(String, [f32; 12])],
    children: &[ChildMount],
    teleported: bool,
) -> Vec<OwnerPose> {
    use blam_tags::math::matrix_math::{affine_inverse, compose};
    let find = |list: &[(String, [f32; 12])], name: &str| list.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, m)| *m);
    let mut now: Vec<[f32; 12]> = Vec::with_capacity(children.len());
    let mut out = Vec::with_capacity(children.len());
    for mount in children {
        let parent_now = match mount.parent {
            None => *root_now,
            Some(index) => match now.get(index) {
                Some(transform) => *transform,
                None => {
                    // Not an earlier mount (never made so): leave it planned.
                    now.push(mount.planned);
                    continue;
                }
            },
        };
        let local = match (&mount.frame, mount.parent_marker.as_deref()) {
            (MountFrame::Planned(local), _) => Some(*local),
            (MountFrame::Rest, Some(name)) if mount.parent.is_none() => find(root_rest, name),
            _ => None,
        };
        let (marker_now, marker_then) = match local {
            Some(local) => {
                let posed = if mount.parent.is_none() { mount.parent_marker.as_deref().and_then(|name| find(root_markers, name)) } else { None };
                (posed.unwrap_or_else(|| compose(&parent_now, &local)), compose(&mount.parent_planned, &local))
            }
            None => (parent_now, mount.parent_planned),
        };
        let transform = compose(&compose(&marker_now, &affine_inverse(&marker_then)), &mount.planned);
        now.push(transform);
        // Its node zero under where it hangs now (`OwnerPose::node_zero`):
        // Halo 2, Halo 3 and ODST place a named marker the model cannot
        // supply there (family-lifetimes.md, "Native results": H2 "the
        // marker routine filled the node-zero matrix", H3 "supplied node
        // zero from the object's node array", ODST "as in H3"; the world
        // reads it for those titles only). Children are not animated, so
        // their node zero is the default pose's (`ChildMount::node_zero`).
        let node_zero = mount.node_zero.map(|local| compose(&transform, &local));
        out.push(OwnerPose { owner: OwnerRef::Locator(mount.locator.clone()), transform, markers: Vec::new(), functions: Vec::new(), node_zero, teleported, speed: None });
    }
    out
}

/// The planned variant children in plan order, with their placement rows.
fn skipped_child_rows<'a>(plan: &'a SoundPlan, silent: &'a SilentRoots) -> impl Iterator<Item = (u32, &'a OwnerLocator)> {
    // Keep input_root's first matching placement and silent-root fallback.
    let placements: HashMap<_, _> = plan.owners.iter().rev().filter(|o| matches!(o.locator, OwnerLocator::Placement { .. })).map(|o| (&o.locator, o.level_object)).collect();
    plan.owners.iter().filter_map(move |owner| {
        let OwnerLocator::Child { parent, .. } = &owner.locator else { return None };
        let mut root = parent.as_ref();
        while let OwnerLocator::Child { parent, .. } = root {
            root = parent.as_ref();
        }
        if !matches!(root, OwnerLocator::Placement { .. }) {
            return None;
        }
        let index = placements.get(root).copied().flatten().or_else(|| silent.get(root).map(|s| s.level_object))?;
        Some((index, &owner.locator))
    })
}

/// A variant child is refreshed with its root (`object_update` walks an
/// object's children under it), so a skipped root takes its children with it.
fn skipped_with_children<'a, 'p, I>(skipped: &'a [OwnerRef], children: impl FnOnce() -> I) -> Cow<'a, [OwnerRef]>
where
    I: Iterator<Item = (u32, &'p OwnerLocator)>,
{
    let roots: HashSet<_> = skipped.iter().filter_map(|owner| if let OwnerRef::LevelObject(index) = owner { Some(*index) } else { None }).collect();
    let mut out = Cow::Borrowed(skipped);
    if roots.is_empty() {
        return out;
    }
    let mut added: HashSet<_> = skipped.iter().filter_map(|r| match r {
        OwnerRef::Locator(locator) => Some(locator),
        _ => None,
    }).collect();
    for (index, locator) in children() {
        if roots.contains(&index) && added.insert(locator) {
            out.to_mut().push(OwnerRef::Locator(locator.clone()));
        }
    }
    out
}

/// Halo CE's function names: an attachment's `primary scale` is an output
/// of the object (`A out` … `D out`, the enum's options 1–4:
/// `producer-state.md`, the warthog's primary scale 3 selects zero-based
/// output 2).
const CE_OUTPUT_NAMES: [&str; 4] = ["a out", "b out", "c out", "d out"];

/// CE `0x803500` reads magnitude and activity separately. Both placed and
/// standalone objects can have a nonzero, inactive output. Withdraw it
/// using OwnerPose's convention; an active zero still requests a loop.
pub(in crate::app) fn ce_function_values_active(names: &[String], outputs: [f32; 4], active: [bool; 4]) -> Vec<(String, f32)> {
    names
        .iter()
        .filter_map(|name| {
            let index = CE_OUTPUT_NAMES.iter().position(|output| name.trim().eq_ignore_ascii_case(output))?;
            Some((name.clone(), if active[index] { outputs[index] } else { f32::NAN }))
        })
        .collect()
}

#[cfg(test)]
mod pelican_tests;
#[cfg(test)]
mod warthog_tests;
#[cfg(test)]
mod halo2_vehicle_tests;
#[cfg(test)]
mod gen3_vehicle_tests;
#[cfg(test)]
mod wwise_vehicle_tests;
#[cfg(test)]
mod wwise_playback_tests;

/// A device the plan gives sounds to, as the card lists it for an audition.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) struct DeviceEntry {
    /// The event's owner (a level object's index, `0` for the standalone
    /// root) and the child path under it.
    pub(in crate::app) owner: u32,
    pub(in crate::app) child: Vec<u16>,
    definition: Option<String>,
    pub(in crate::app) label: String,
    /// It names a `delay effect` sound.
    pub(in crate::app) delay: bool,
    /// Its authored `delay time`, seconds (`DeviceSounds::delay_s`; `None`
    /// when it did not read): how long an audition waits at rest, firing
    /// the delay cue on its first waiting tick ([`device_wait_seconds`]).
    pub(in crate::app) delay_s: Option<f32>,
    /// Its authored `position transition time`, seconds
    /// ([`PreparedScene::device_travel`]; `None` when it did not read): with
    /// the acceleration time, how long an audition's motion takes
    /// ([`DeviceEntry::travel_seconds`]).
    pub(in crate::app) travel_s: Option<f32>,
    /// Its authored `position acceleration time`, seconds
    /// (`DeviceSounds::acceleration_s`; `None` when it did not read).
    pub(in crate::app) acceleration_s: Option<f32>,
    /// The title, whose device time conversion the motion follows.
    pub(in crate::app) game: GameId,
}

impl DeviceEntry {
    /// How long an audition's motion takes: the engine's device motion
    /// (`device_arrival_ticks`: the a50 small door, 1 s / 1 s, arrives 28
    /// ticks after it starts moving) when both authored times read, else
    /// the linear transition ([`device_travel_seconds`]).
    pub(in crate::app) fn travel_seconds(&self) -> f64 {
        device_motion_seconds(self.game, self.travel_s, self.acceleration_s, DEVICE_AUDITION_TICK_RATE)
    }
}

/// The tick rate an audition's motion is counted in (the authored 30 Hz).
const DEVICE_AUDITION_TICK_RATE: f64 = 30.0;

/// Seconds a device takes from rest to its far end at `rate` ticks a second
/// (blam-sim `device_arrival_ticks`: the title's time conversion and the
/// engine's `accelerate_to_position`, traced in Halo CE and Halo 3), or the
/// linear [`device_travel_seconds`] when the acceleration time did not read
/// or the motion never arrives.
pub(in crate::app) fn device_motion_seconds(game: GameId, travel_s: Option<f32>, acceleration_s: Option<f32>, rate: f64) -> f64 {
    match (travel_s, acceleration_s) {
        (Some(t), Some(a)) if t.is_finite() && t != 0.0 && a.is_finite() => blam_sim::sound::game_sound::device_arrival_ticks(game, t, a, rate as f32).map_or_else(|| device_travel_seconds(travel_s), |ticks| f64::from(ticks) / rate),
        _ => device_travel_seconds(travel_s),
    }
}

/// The plan's owners with device sounds, addressed as step events address
/// them (`StepEvent::owner` and `child`), each with its definition's
/// authored transition time from `travel` ([`device_transition_times`]).
pub(in crate::app) fn device_entries(plan: &SoundPlan, silent: &SilentRoots, travel: &HashMap<String, f32>) -> Vec<DeviceEntry> {
    plan.owners
        .iter()
        .filter_map(|owner| {
            let device = owner.device.as_ref()?;
            let (root, child) = event_target(plan, silent, &owner.locator)?;
            let label = owner.name.clone().or_else(|| owner.definition.as_deref().map(|d| leaf(d).to_owned())).unwrap_or_else(|| "(device)".to_owned());
            // The engine reads both times with `delay time`; the host's own
            // read stands in for a plan made without them.
            let travel_s = device.transition_s.or_else(|| owner.definition.as_deref().and_then(|d| travel.get(&d.trim().to_ascii_lowercase())).copied());
            Some(DeviceEntry { owner: root, child, definition: owner.definition.as_deref().map(normalize_tag_path), label, delay: device.delay.as_deref().is_some_and(|d| !d.trim().is_empty()), delay_s: device.delay_s, travel_s, acceleration_s: device.acceleration_s, game: plan.game })
        })
        .collect()
}

/// The device definitions' groups, in the order a path without an
/// extension is tried (`read_device_sounds` reads the same three).
const DEVICE_DEFINITION_GROUPS: [&str; 3] = ["device_machine", "device_control", "device_terminal"];

/// The authored `position transition time` (seconds) of every device
/// definition `plan`'s owners with device sounds name, by path in lower
/// case ([`PreparedScene::device_travel`]). The field is the `device`
/// struct's (every game's `device.json` names it `position transition
/// time`), read by name wherever the definition nests it. A definition
/// that does not read, or lacks the field, is left out (the audition then
/// takes its stand-in travel).
///
/// Engine note: `DeviceSounds` (blam-sim `game_sound.rs`) does not carry
/// this time; reading it with `delay time` in `read_device_sounds` would
/// save this second read.
fn device_transition_times(tags: &blam_sim::tag_files::BackendTags, plan: &SoundPlan) -> HashMap<String, f32> {
    fn holder<'a>(s: blam_tags::TagStruct<'a>, name: &str, depth: usize) -> Option<blam_tags::TagStruct<'a>> {
        if s.field(name).is_some() {
            return Some(s);
        }
        if depth == 0 {
            return None;
        }
        s.fields().filter_map(|f| f.as_struct()).find_map(|inner| holder(inner, name, depth - 1))
    }
    let mut out = HashMap::new();
    let mut tried = std::collections::HashSet::new();
    for owner in plan.owners.iter().filter(|owner| owner.device.is_some()) {
        let Some(path) = owner.definition.as_deref().map(str::trim).filter(|p| !p.is_empty()) else { continue };
        let key = path.to_ascii_lowercase();
        if !tried.insert(key.clone()) {
            continue;
        }
        let named = path.rsplit_once('.').and_then(|(stem, ext)| DEVICE_DEFINITION_GROUPS.iter().find(|g| ext.eq_ignore_ascii_case(g)).map(|g| (*g, stem)));
        let tag = match named {
            Some((group, stem)) => tags.read_tag_shared(group, stem).ok(),
            None => DEVICE_DEFINITION_GROUPS.iter().find_map(|group| tags.read_tag_shared(group, path).ok()),
        };
        let Some(tag) = tag else { continue };
        let seconds = holder(tag.root(), "position transition time", 2).and_then(|device| device.read_real("position transition time"));
        if let Some(seconds) = seconds.filter(|s| s.is_finite()) {
            out.insert(key, seconds);
        }
    }
    out
}

/// How long a device audition's motion takes with no acceleration time,
/// seconds: the device's authored `position transition time` as the game
/// converts it to a rate, `1 / max(t, 1/30)` (`device-edges.md`: ODST
/// `0x140b488e0`, Sapien `0x1409e0ef0`; CE a50's `small door`, 1 s → 1/30
/// a tick; `blam_sim::devices::devices::device_position_velocity`),
/// travelled linearly. A time of 0 (the conversion leaves the rate 0) or
/// one that did not read takes the [`DEVICE_AUDITION_TRAVEL_SECONDS`]
/// stand-in.
///
/// The fallback of [`device_motion_seconds`]: when the device's `position
/// acceleration time` reads too, the audition follows the engine's
/// accelerated motion instead (`device_arrival_ticks`; a50's `small door`,
/// 1 s / 1 s, arrives 28 ticks after motion starts, where this linear
/// travel takes 30).
pub(in crate::app) fn device_travel_seconds(travel_s: Option<f32>) -> f64 {
    match travel_s {
        Some(seconds) if seconds.is_finite() && seconds != 0.0 => {
            let rate = blam_sim::devices::devices::device_position_velocity(seconds);
            if rate.is_finite() && rate > 0.0 { 1.0 / f64::from(rate) } else { DEVICE_AUDITION_TRAVEL_SECONDS }
        }
        _ => DEVICE_AUDITION_TRAVEL_SECONDS,
    }
}

/// Where a step event for `locator` goes: its root's owner index and the
/// slot path down to it. A placement root resolves as [`input_root`] does:
/// its plan entry, else a silent root's level object (`silent`, a root
/// that makes no sound itself, so the plan holds no entry for it, yet
/// whose variant children were planned under its locator,
/// [`silent_roots`]); a child through its parent.
fn event_target(plan: &SoundPlan, silent: &SilentRoots, locator: &OwnerLocator) -> Option<(u32, Vec<u16>)> {
    match locator {
        OwnerLocator::Standalone { .. } => Some((0, Vec::new())),
        OwnerLocator::Placement { .. } => input_root(plan, silent, locator).flatten().map(|index| (index, Vec::new())),
        OwnerLocator::Child { parent, slot } => {
            let (root, mut path) = event_target(plan, silent, parent)?;
            path.push(*slot);
            Some((root, path))
        }
        OwnerLocator::Environment => None,
    }
}

/// How long a device audition waits at rest before it moves, seconds: the
/// device's authored `delay time` when it read (`delay_s`; 0 or less never
/// waits, `device-edges.md`, ODST `0x140394970`); when it did not read, the
/// [`DEVICE_AUDITION_DELAY_SECONDS`] stand-in if the device names a delay
/// sound (`names_delay`), else no wait.
pub(in crate::app) fn device_wait_seconds(delay_s: Option<f32>, names_delay: bool) -> f64 {
    match delay_s {
        Some(seconds) if seconds.is_finite() && seconds > 0.0 => f64::from(seconds),
        Some(_) => 0.0,
        None if names_delay => DEVICE_AUDITION_DELAY_SECONDS,
        None => 0.0,
    }
}

/// The ticks a device waits for a `wait` of seconds at `rate` ticks a
/// second: the game counts elapsed ticks × tick length and waits while that
/// is strictly below the delay (`device-edges.md`, ODST `0x140394970`), so
/// motion starts on the first tick whose elapsed time reaches it (a50's
/// `small door`, 0.5 s at 30 Hz: 15 ticks). A positive delay waits at
/// least its first tick (elapsed 0 is below it). A hair of tolerance keeps
/// a delay that is a whole number of ticks from rounding one tick late.
pub(in crate::app) fn device_wait_ticks(wait: f64, rate: f64) -> f64 {
    if wait.is_nan() || wait <= 0.0 || rate.is_nan() || rate <= 0.0 {
        return 0.0;
    }
    (wait * rate - 1e-6).ceil().max(1.0)
}

/// A device audition from the card (spec §10.2 "expose … device … inputs
/// … labeled as preview overrides"): the scenario preview simulates no
/// device motion, so the edges a motion would make are emitted as the
/// device simulation orders them (`device-edges.md`: a device with a
/// positive delay first waits, firing its delay cue on the first waiting
/// tick only; then leaving rest, then arriving; the world picks
/// `opening`/`open` or `closing`/`close` from position and direction). The
/// wait is the device's authored delay ([`device_wait_seconds`],
/// [`device_wait_ticks`]); the arrival its authored `position transition
/// time` after motion starts ([`device_travel_seconds`], set with
/// [`DeviceAudition::with_travel`]; [`DEVICE_AUDITION_TRAVEL_SECONDS`] where
/// it did not read: a preview override, no motion is simulated).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app) struct DeviceAudition {
    pub(in crate::app) owner: u32,
    pub(in crate::app) child: Vec<u16>,
    /// Open (else close).
    pub(in crate::app) open: bool,
    /// The wait before motion, seconds (0: none, and no delay cue).
    pub(in crate::app) wait: f64,
    /// How long the motion takes, seconds ([`device_travel_seconds`]).
    pub(in crate::app) travel: f64,
    /// The world tick it started at (set by the first step it meets).
    start: Option<f64>,
    /// Edges emitted (two in all, three with a wait).
    emitted: u8,
}

impl DeviceAudition {
    pub(in crate::app) fn new(owner: u32, child: Vec<u16>, open: bool, wait: f64) -> Self {
        Self { owner, child, open, wait: if wait.is_finite() { wait.max(0.0) } else { 0.0 }, travel: DEVICE_AUDITION_TRAVEL_SECONDS, start: None, emitted: 0 }
    }

    /// The same audition with its motion taking `seconds` (the device's
    /// authored time, [`device_travel_seconds`]); a time that is not
    /// positive and finite keeps the stand-in.
    pub(in crate::app) fn with_travel(mut self, seconds: f64) -> Self {
        if seconds.is_finite() && seconds > 0.0 {
            self.travel = seconds;
        }
        self
    }

    /// It waits (and fires its delay cue) before moving.
    fn waits(&self) -> bool {
        self.wait > 0.0
    }

    fn edge_count(&self) -> u8 {
        if self.waits() { 3 } else { 2 }
    }

    /// Every edge was emitted.
    pub(in crate::app) fn done(&self) -> bool {
        self.emitted >= self.edge_count()
    }

    /// The device's position (0 closed, 1 open) at world tick `tick`, over
    /// the audition's stand-in travel: at rest where it leaves from until
    /// the wait is over, then linear over its travel
    /// ([`device_travel_seconds`]), then where it arrives. The same
    /// position the edges carry (`DeviceMotion::position`) drives the
    /// door's occluders (`ObstructionWorld::set_machine_position`). `None`
    /// before the audition met its first step.
    pub(in crate::app) fn position_at(&self, tick: f64, rate: f64) -> Option<f32> {
        let start = self.start?;
        let (leave, arrive) = if self.open { (0.0f32, 1.0f32) } else { (1.0f32, 0.0f32) };
        let rate = if rate.is_finite() && rate > 0.0 { rate } else { 1.0 };
        let moving = start + device_wait_ticks(self.wait, rate);
        let travel = self.travel * rate;
        let u = if tick <= moving || !tick.is_finite() { 0.0 } else { ((tick - moving) / travel).clamp(0.0, 1.0) };
        Some(leave + (arrive - leave) * u as f32)
    }

    /// The edges that fall inside `step` (`[from, to)`), into `out`.
    pub(in crate::app) fn edges(&mut self, step: &Step, out: &mut StepEvents) {
        let from = step.from.0 as f64;
        let start = *self.start.get_or_insert(from);
        let rate = f64::from(step.tick_rate.max(1.0));
        let travel = self.travel * rate;
        let wait = device_wait_ticks(self.wait, rate);
        // (when, what): the delay's first waiting tick, leaving rest, then
        // arriving. The motion edges are the device simulation's own
        // (`device_motion_edge`: rest → moving starts the motion in its
        // direction, moving → rest arrives), each with the device's current
        // position (device-edges.md #6: the effect's A input), as
        // `StepEventKind::DeviceMotion` rather than an inferred position
        // crossing.
        let (velocity, leave, arrive) = if self.open { (1.0f32, 0.0f32, 1.0f32) } else { (-1.0f32, 1.0f32, 0.0f32) };
        let mut edges: Vec<(f64, StepEventKind)> = Vec::with_capacity(3);
        if self.waits() {
            edges.push((start, StepEventKind::DeviceDelayStarted));
        }
        if let Some(edge) = device_motion_edge(0.0, velocity) {
            edges.push((start + wait, StepEventKind::DeviceMotion { group: None, edge, position: leave }));
        }
        if let Some(edge) = device_motion_edge(velocity, 0.0) {
            edges.push((start + wait + travel, StepEventKind::DeviceMotion { group: None, edge, position: arrive }));
        }
        while let Some((at, kind)) = edges.get(usize::from(self.emitted)) {
            if *at >= step.to.0 as f64 {
                break;
            }
            let at = (*at).max(from);
            let whole = at.floor();
            out.push(StepEvent { owner: self.owner, child: self.child.clone(), at: TickTime::new(Tick(whole as u64), (at - whole) as f32), kind: kind.clone() });
            self.emitted += 1;
        }
    }
}

/// Whether a changed file can hold sound media or sound tags the session
/// caches (FIXES.md tier 2 "live transport has no invalidate/remount
/// path"): FMOD and Wwise banks and packages, loose WEMs, and the classic
/// sound tags (their media is inline).
pub(in crate::app) fn is_sound_source(path: &std::path::Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_ascii_lowercase();
    if name.ends_with(".fsb.info") {
        return true;
    }
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    matches!(extension.as_str(), "fsb" | "bnk" | "pck" | "wem" | "sound" | "sound_looping" | "sound_cache_file_gestalt")
}

/// An orbiting listener jumped (a camera reset, a frame-all): it moved
/// farther in one step than an orbit's whole diameter, `orbit_radius` being
/// the eye's distance from the point it orbits. Turning the orbit at any
/// speed stays inside that; a jump does not (spec §10.1: the listener's
/// velocity history resets on a jump).
pub(in crate::app) fn orbit_listener_jumped(previous: Option<[f32; 3]>, now: [f32; 3], orbit_radius: f32) -> bool {
    let Some(previous) = previous else { return false };
    let distance = (0..3).map(|axis| (previous[axis] - now[axis]).powi(2)).sum::<f32>().sqrt();
    distance > 2.0 * orbit_radius.max(0.0) + 0.01
}

// ---------------------------------------------------------------------------
// Preparation jobs

/// A tag path from a display path: its extension dropped, `\`-separated.
pub(in crate::app) fn tag_path_of(display_path: &str) -> String {
    let name_start = display_path.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let stem = match display_path[name_start..].rfind('.') {
        Some(dot) => &display_path[..name_start + dot],
        None => display_path,
    };
    stem.replace('/', "\\")
}

/// Where a job reads its kit: a loose kit's folders and game.
#[derive(Clone)]
pub(in crate::app) struct KitRoots {
    pub(in crate::app) tags_root: PathBuf,
    pub(in crate::app) definitions_root: PathBuf,
    pub(in crate::app) game: GameId,
}

fn is_pose_source(path: &std::path::Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
        ["biped", "vehicle", "model", "render_model", "model_animation_graph"].iter().any(|group| ext.eq_ignore_ascii_case(group))
    })
}

/// Unsaved object, model and animation inputs for a scripted unit. Only
/// document revisions enter the per-frame comparison. If they change, the
/// worker receives the exact shared tags those revisions described.
#[derive(Default)]
pub(in crate::app) struct PoseDocuments<'a>(Vec<(&'a std::path::Path, &'a crate::core::document::TagDocument)>);

impl<'a> PoseDocuments<'a> {
    pub(in crate::app) fn of(
        game: GameId,
        tags: &std::path::Path,
        documents: Option<&'a HashMap<String, crate::core::document::TagDocument>>,
    ) -> Self {
        let Some(documents) = documents.filter(|_| game == GameId::Halo2) else { return Self::default() };
        let mut inputs: Vec<_> = documents.iter().filter(|(_, doc)| doc.dirty.is_set()).filter_map(|(key, doc)| {
            let file = crate::core::tag_key::file_key_path(key)?.strip_prefix(tags).ok()?;
            is_pose_source(file).then_some((file, doc))
        }).collect();
        inputs.sort_unstable_by_key(|(file, _)| *file);
        Self(inputs)
    }

    pub(in crate::app) fn stamp(&self, level: u64) -> u64 {
        if self.0.is_empty() { return level; }
        let mut state = DefaultHasher::new();
        level.hash(&mut state);
        for (path, document) in &self.0 {
            (path, document.content_stamp()).hash(&mut state);
        }
        state.finish()
    }

    pub(in crate::app) fn snapshot(&self) -> Vec<(String, String, Arc<TagFile>)> {
        self.0.iter().map(|(file, document)| {
            let group = file.extension().expect("a pose tag").to_string_lossy().to_ascii_lowercase();
            (group, tag_path_of(&file.to_string_lossy()), document.share().0)
        }).collect()
    }
}

/// A loaded level's plan, through the kit's tag view with the editor's copy
/// of the scenario (`scenario`, its tag path) and of its open merged tags
/// (`documents`: group, path, tag) first. `deleted` are the level objects
/// the editor has since deleted or replaced (by `Level::objects` index):
/// the plan and the effect clock leave them out ([`drop_level_objects`],
/// `EffectClock::cancel_owner`), so a reconcile retires them. A Halo CE or
/// Halo 2 level's object markers are read here too
/// ([`PreparedScene::markers`]).
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn level_job(
    kit: KitRoots,
    loaded: Arc<LoadedLevel>,
    scenario: String,
    document: TagFile,
    documents: Vec<(String, String, Arc<TagFile>)>,
    deleted: Vec<u32>,
    functions: OwnerFunctionSnapshot,
    document_stamp: Option<(u64, u64)>,
) -> PrepareJob {
    Box::new(move |options| {
        use blam_sim::objects::object_placement::ObjectType;

        let mut tags = crate::core::source::store::loose_tags(&kit.tags_root, kit.game, &kit.definitions_root).with_document("scenario", &scenario, document);
        for (group, path, tag) in documents {
            tags = tags.with_shared_document(&group, &path, tag);
        }
        let level: &Level = &loaded.level;
        let level_owners = level.objects.iter().map(|object| {
            let placement = level.scenario.placements.get(object.placement as usize)?;
            LevelSoundOwner::of(placement, &level.scenario.merges)
        }).collect::<LevelSoundOwners>();
        let functions = functions.for_owners(&level_owners);
        let mut scripted_sources = HashMap::new();
        if kit.game == GameId::Halo2 {
            let mut sources = scripted_pose::Sources::default();
            for (index, object) in level.objects.iter().enumerate() {
                let Some(placement) = level.scenario.placements.get(object.placement as usize) else { continue };
                let index = index as u32;
                if matches!(placement.kind, ObjectType::Biped | ObjectType::Vehicle)
                    && !deleted.contains(&index)
                    && let Some(definition) = &placement.definition
                {
                    scripted_sources.insert(index, sources.capture(&tags, definition));
                }
            }
            tags = sources.overlay(tags);
        }
        let plan = prepare_sound_scene(&tags, SceneInput::Level(level), &options).map_err(|error| error.to_string()).map(|mut prepared| {
            if !deleted.is_empty() {
                // The deleted roots' children resolve their roots as the
                // inputs do, a silent root's included (found before the
                // drop: its children are what make it one).
                let silent = silent_roots(level, &prepared.plan);
                let plan = Arc::make_mut(&mut prepared.plan);
                if kit.game == GameId::Halo2
                    && let Some(obstruction) = &mut plan.obstruction
                {
                    // The live machine loses access to its old assignment.
                    // Sapien only selects owners when the BSP activates.
                    Arc::get_mut(obstruction).expect("fresh level obstruction world").exclude_h2_door_activation_objects(&deleted);
                }
                drop_level_objects(plan, &silent, &deleted);
            }
            prepared
        });
        // The attachment runs start at the host's A scales (its function
        // values, effect-producers.md #8), at rest where it sent none.
        let (mut effects, notes) = EffectClock::for_level_scaled(level, &tags, &|group, ancestor| group == ancestor, &|owner, child, _, primary| host_scale(&functions, owner, child, primary));
        for &owner in &deleted {
            effects.cancel_owner(owner);
        }
        let footstep_materials = footstep_materials(&tags, kit.game);
        let markers = level_markers_wanted(kit.game).then(|| Arc::new(ObjectMarkerTable::build(level, &tags)));
        // Reach's audio reads the rain amount at the camera
        // (weather-writers.md: `0x144D8D7D4`); its weather is read here once.
        let mut weather_notes = Vec::new();
        let reach_weather = (kit.game == GameId::HaloReach).then(|| Arc::new(blam_sim::effects::rain_reach::reach_weather_load(&tags, level, &mut weather_notes)));
        let (device_effects, device_notes) = plan.as_ref().map(|prepared| device_effect_times(&tags, &prepared.plan)).unwrap_or_default();
        let device_travel = plan.as_ref().map(|prepared| device_transition_times(&tags, &prepared.plan)).unwrap_or_default();
        let mut notes = notes;
        notes.extend(device_notes);
        notes.extend(weather_notes);
        // The roots that make no sound yet carry planned children, and (Halo
        // 2, whose level keeps no object table) the functions the host
        // evaluates at rest on its roots and answering children.
        let silent_roots = plan.as_ref().map(|prepared| silent_roots(level, &prepared.plan)).unwrap_or_default();
        let rest_functions = match (&plan, kit.game) {
            (Ok(prepared), GameId::Halo2) => Some(Arc::new(level_rest_functions(&tags, level, &prepared.plan, &silent_roots, &effects))),
            _ => None,
        };
        let level_animations = plan.as_ref().ok().map(|prepared| {
            let mut clips = object_clips(&prepared.plan);
            for (&index, item) in &mut clips {
                item.scripted_source = scripted_sources.remove(&index);
            }
            (loaded.id, clips)
        });
        let level_rows = document_stamp.map(|stamp| LevelRows::capture(stamp, &level.scenario));
        PreparedScene { plan, effects, notes, footstep_materials, markers, reach_weather, deleted, device_effects, device_travel, silent_roots, rest_functions, level_animations, level_rows, level_owners }
    })
}

// ---------------------------------------------------------------------------
// Functions a host evaluates at rest without an object table of its own

/// One object's functions as a host with no object table evaluates them at
/// rest: its definition's functions (read as the sound plan reads them,
/// [`RestDefinitions`]), the inputs its placement gives (`halo3_rest_inputs`:
/// its handle's `random_constant`, the variant it is made as, a device's
/// position and power, as `sound_scene`'s `OwnerRest` and
/// `LevelObjects::rest_inputs` give them) and the handle a `random time
/// offset` hashes (its `Level::objects` index; a variant child takes its
/// root's, as the plan's `RestPlace` does; 0 for a standalone root).
#[derive(Debug, Clone)]
pub(in crate::app) struct RestObject {
    pub(in crate::app) functions: Option<Arc<blam_sim::objects::object_functions::ObjectFunctions>>,
    pub(in crate::app) inputs: blam_sim::objects::object_functions::FunctionValues,
    pub(in crate::app) object: u32,
}

impl RestObject {
    /// `object_get_function_value` of `name` asked of this object at rest,
    /// `time` seconds in: the value and whether it is on. The walk of
    /// `LevelObjects::function_at_rest` (Halo 2 `halo2_tag_test`
    /// `0x86F2F0`, Ares `objects.cpp:4022`), by the shared rule
    /// (`blam_sim::objects::object_functions::rest_value`): a name its
    /// definition answers is its own; else `""` and `one` read 1 and on,
    /// anything else `parent`'s, or 0 and off with none.
    fn value(&self, name: &str, time: f32, parent: Option<ParentValue<'_>>) -> (f32, bool) {
        rest_value(self.functions.as_deref(), name, || &self.inputs, time, self.object, parent)
    }

    /// A root's `names` at rest at `time` seconds, an inactive one as NaN
    /// ([`sound_values`]).
    pub(in crate::app) fn values(&self, names: &[String], time: f32) -> Vec<(String, f32)> {
        sound_values(names, |name| self.value(name, time, None))
    }
}

/// `names` as the sound world takes them, `value` giving each and whether it
/// is on: an inactive one as NaN, since a looping attachment's gate is the
/// active bit and not the value (Ares `game_sound.cpp:4158`; a built-in is
/// active only above 0, `objects.cpp` `object_compute_function_value`:
/// guardian's lifts' `phantom_power` at rest is 0 and off, so
/// `gaurdian_lift_up` stays silent).
pub(in crate::app) fn sound_values(names: &[String], mut value: impl FnMut(&str) -> (f32, bool)) -> Vec<(String, f32)> {
    names
        .iter()
        .map(|name| {
            let (value, active) = value(name);
            (name.clone(), if active { value } else { f32::NAN })
        })
        .collect()
}

/// Whether two function lists sent to the sound world are the same, NaN
/// (an inactive function) equal to NaN.
pub(in crate::app) fn same_functions(a: &[(String, f32)], b: &[(String, f32)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|((an, av), (bn, bv))| an == bn && av.to_bits() == bv.to_bits())
}

/// Add `values` of the object at `locator` to `out`, unless they are those
/// `sent` last.
pub(in crate::app) fn send_nested(sent: &mut HashMap<OwnerLocator, Vec<(String, f32)>>, locator: &OwnerLocator, values: Vec<(String, f32)>, out: &mut Vec<NestedFunctions>) {
    if sent.get(locator).is_some_and(|sent| same_functions(sent, &values)) {
        return;
    }
    sent.insert(locator.clone(), values.clone());
    out.push((locator.clone(), values));
}

/// An object under a root as [`RestFunctionTable`] holds it.
#[derive(Debug, Clone)]
pub(in crate::app) struct NestedRest {
    object: RestObject,
    /// A weapon its unit holds: it asks no parent for a name, and its type
    /// gives these exports of the unit's (`held_weapon_unit_exports`).
    /// `None`: a model variant's child, which asks its parent.
    held: Option<&'static [&'static str]>,
}

/// The objects a host with no object table of its own evaluates at rest
/// ([`PreparedScene::rest_functions`]).
#[derive(Debug, Clone, Default)]
pub(in crate::app) struct RestFunctionTable {
    /// A level's roots by `Level::objects` index: every planned placement,
    /// every silent root, and every object whose effect attachments read a
    /// scale function.
    pub(in crate::app) roots: HashMap<u32, RestObject>,
    /// The variant children and held weapons the plan's host is asked for
    /// ([`OwnerInputs::nested`]), and every child between one and its root,
    /// by locator.
    nested: HashMap<OwnerLocator, NestedRest>,
}

impl RestFunctionTable {
    /// Tests: the level object `root`, and variant children by locator.
    #[cfg(test)]
    pub(in crate::app) fn test_table(root: (u32, RestObject), children: Vec<(OwnerLocator, RestObject)>) -> Self {
        let nested = children.into_iter().map(|(locator, object)| (locator, NestedRest { object, held: None })).collect();
        Self { roots: HashMap::from([root]), nested }
    }

    /// `names` of the object at `locator` at `time` seconds, `root` giving
    /// its root's values, an inactive one as NaN ([`sound_values`]).
    pub(in crate::app) fn nested_values(&self, locator: &OwnerLocator, names: &[String], time: f32, root: ParentValue<'_>) -> Vec<(String, f32)> {
        sound_values(names, |name| self.nested_value(locator, name, time, root))
    }

    /// The values `nested` asks for under the level object `owner`; `None`
    /// where the root's definition did not read.
    pub(in crate::app) fn level_values(&self, owner: u32, nested: &NestedInput, time: f32) -> Option<Vec<(String, f32)>> {
        let root = self.roots.get(&owner)?;
        let of_root = |name: &str| root.value(name, time, None);
        Some(self.nested_values(&nested.locator, &nested.functions, time, &of_root))
    }

    /// `object_get_function_value` of `name` asked of the object at
    /// `locator`: a variant child asks its parent for a name it does not
    /// answer, up to `root`.
    fn nested_value(&self, locator: &OwnerLocator, name: &str, time: f32, root: ParentValue<'_>) -> (f32, bool) {
        let OwnerLocator::Child { parent, .. } = locator else { return root(name) };
        let ask = |name: &str| self.nested_value(parent, name, time, root);
        match self.nested.get(locator) {
            Some(NestedRest { object, held: Some(exports) }) => {
                let mut object = object.clone();
                object.inputs.extend(exports.iter().map(|export| ((*export).to_owned(), root(export).0)));
                object.value(name, time, None)
            }
            Some(NestedRest { object, held: None }) => object.value(name, time, Some(&ask)),
            // Its definition did not read: it answers only the constants.
            None => rest_value(None, name, FunctionValues::new, time, 0, Some(&ask)),
        }
    }
}

/// One object definition as [`RestDefinitions`] reads it: the sound
/// plan's own read (`blam_sim::objects::object_functions::
/// read_object_rest_definition`), its functions shared between objects.
struct RestDefinition {
    functions: Option<Arc<blam_sim::objects::object_functions::ObjectFunctions>>,
    read: blam_sim::objects::object_functions::ObjectRestDefinition,
}

impl RestDefinition {
    /// The object made as `variant`, standing for handle `object`, with
    /// `device`'s rest state (a placed device's; none for a child).
    fn rest(&self, variant: &str, object: u32, device: Option<blam_sim::objects::object_functions::DeviceRestValues>) -> RestObject {
        let variant = blam_sim::objects::object_functions::rest_variant(&self.read.lookup, variant);
        RestObject { functions: self.functions.clone(), inputs: blam_sim::objects::object_functions::halo3_rest_inputs(object, variant, device), object }
    }
}

/// Object definitions read once each by the sound plan's own read
/// (`blam_sim::objects::object_functions::read_object_rest_definition`,
/// which `sound_scene`'s `read_owner_definition` calls): the object's
/// `default model variant`, its `.model`'s `variants` and their `objects`
/// (each entry with a `child object`, so a variant child's slot counts the
/// same entries the plan's `OwnerLocator::Child` slot does), and its
/// functions.
struct RestDefinitions<'t> {
    tags: &'t blam_sim::tag_files::BackendTags,
    game: GameId,
    read: HashMap<String, Option<Arc<RestDefinition>>>,
}

impl<'t> RestDefinitions<'t> {
    fn new(tags: &'t blam_sim::tag_files::BackendTags) -> Self {
        Self { tags, game: tags.game(), read: HashMap::new() }
    }

    fn by_reference(&mut self, reference: &blam_tags_definitions::runtime::TagReference) -> Option<Arc<RestDefinition>> {
        if reference.path.trim().is_empty() {
            return None;
        }
        let key = format!("{}:{}", reference.group.unwrap_or(0), reference.path.to_ascii_lowercase());
        if let Some(known) = self.read.get(&key) {
            return known.clone();
        }
        let read = self.tags.read_reference_shared(reference).ok().map(|tag| Arc::new(self.of_tag(&tag)));
        self.read.insert(key, read.clone());
        read
    }

    fn by_path(&mut self, group: &str, path: &str) -> Option<Arc<RestDefinition>> {
        let key = format!("{group}:{}", path.to_ascii_lowercase());
        if let Some(known) = self.read.get(&key) {
            return known.clone();
        }
        let read = self.tags.read_tag_shared(group, path).ok().map(|tag| Arc::new(self.of_tag(&tag)));
        self.read.insert(key, read.clone());
        read
    }

    fn of_tag(&self, tag: &TagFile) -> RestDefinition {
        let mut read = blam_sim::objects::object_functions::read_object_rest_definition(self.tags, tag, self.game);
        // The variant lookup and functions are all the walk needs.
        read.model = None;
        RestDefinition { functions: read.functions.take().map(Arc::new), read }
    }
}

/// A Halo 2 level's objects as its host evaluates them at rest (the level
/// keeps no object table, `level_object_table`): every planned placement,
/// every silent root and every object whose effect attachments read a
/// scale function, each by its placement (definition, variant, device
/// state: `device_rest`, as the plan's `RestPlace`), and each variant
/// child the plan's host is asked for ([`add_nested_rest`]).
fn level_rest_functions(tags: &blam_sim::tag_files::BackendTags, level: &Level, plan: &SoundPlan, silent: &SilentRoots, effects: &EffectClock) -> RestFunctionTable {
    let mut definitions = RestDefinitions::new(tags);
    let mut out = RestFunctionTable::default();
    let mut roots: Vec<u32> = plan.owners.iter().filter(|o| matches!(o.locator, OwnerLocator::Placement { .. })).filter_map(|o| o.level_object).collect();
    roots.extend(silent.values().map(|root| root.level_object));
    roots.extend(effects.scale_functions().into_iter().filter(|(_, child, _)| child.is_empty()).map(|(owner, ..)| owner));
    roots.sort_unstable();
    roots.dedup();
    // Each root's definition and variant, for its own values and its
    // children's walk.
    let mut placed = |index: u32| -> Option<(Arc<RestDefinition>, String, Option<blam_sim::objects::object_functions::DeviceRestValues>)> {
        let created = level.objects.get(index as usize)?;
        let p = level.scenario.placements.get(created.placement as usize)?;
        let definition = definitions.by_reference(p.definition.as_ref()?)?;
        let device = blam_sim::devices::devices::device_rest(&level.scenario, p, created.device_position).map(|d| blam_sim::objects::object_functions::DeviceRestValues { position: d.position, power: d.power });
        Some((definition, p.variant.clone().unwrap_or_default(), device))
    };
    let mut root_definitions: HashMap<u32, (Arc<RestDefinition>, String)> = HashMap::new();
    for index in roots {
        let Some((definition, variant, device)) = placed(index) else { continue };
        out.roots.insert(index, definition.rest(&variant, index, device));
        root_definitions.insert(index, (definition, variant));
    }
    for locator in nested_locators(plan, effects, silent) {
        let Some(Some(index)) = input_root(plan, silent, &locator) else { continue };
        let Some((root, variant)) = root_definitions.get(&index).cloned() else { continue };
        add_nested_rest(&mut definitions, &mut out, &[], &locator, (&root, &variant), index);
    }
    out
}

/// A standalone object's variant children and held weapons that its host
/// is asked for, as it evaluates them at rest: the preview keeps no object
/// of their own (its loaded children are folded into the root's drawing),
/// so each is read here ([`add_nested_rest`]) from the root `group` `path`
/// made as `variant` (the handle 0, the standalone root's, standing in for
/// each: the plan's `RestPlace`).
fn object_rest_functions(tags: &blam_sim::tag_files::BackendTags, group: &str, path: &str, variant: &str, plan: &SoundPlan, effects: &EffectClock) -> RestFunctionTable {
    let mut definitions = RestDefinitions::new(tags);
    let mut out = RestFunctionTable::default();
    let locators = nested_locators(plan, effects, &SilentRoots::new());
    if locators.is_empty() {
        return out;
    }
    let Some(root) = definitions.by_path(group, path) else { return out };
    let held = held_weapon_effects(plan);
    for locator in locators {
        add_nested_rest(&mut definitions, &mut out, &held, &locator, (&root, variant), 0);
    }
    out
}

/// The variant children and held weapons a host is asked for
/// ([`OwnerInputs::nested`]): the plan's (`SoundPlan::nested_functions`)
/// and those whose effect attachments read a scale function.
fn nested_locators(plan: &SoundPlan, effects: &EffectClock, silent: &SilentRoots) -> Vec<OwnerLocator> {
    let mut out: Vec<OwnerLocator> = plan.nested_functions().into_iter().map(|(locator, _)| locator).filter(|locator| matches!(locator, OwnerLocator::Child { .. })).collect();
    for (owner, child, _) in effects.scale_functions() {
        if let Some(locator) = nested_run_owner(plan, silent, owner, &child)
            && !out.contains(locator)
        {
            out.push(locator.clone());
        }
    }
    out
}

/// The planned variant child or held weapon the effect clock's runs of
/// `owner` at the path `child` are on; `None` for a root's own runs.
fn nested_run_owner<'a>(plan: &'a SoundPlan, silent: &SilentRoots, owner: u32, child: &[u16]) -> Option<&'a OwnerLocator> {
    if child.is_empty() {
        return None;
    }
    plan.owners.iter().map(|planned| &planned.locator).find(|locator| {
        child_slots(locator).as_deref() == Some(child) && event_target(plan, silent, locator).is_some_and(|(root, _)| root == owner)
    })
}

/// Add the object at `locator` to `table`, and every one between it and its
/// root, each read as the plan reads it (`add_owner`) from the root's
/// definition and the variant it is made as (`root`): a held weapon
/// (`held`, by its slot) by its own path and default variant, a variant
/// child as the entry of its parent's variant's `objects`, made as its
/// `child variant name`. `object`, the root's handle, stands in for each
/// one's own, and none has a device state. The object's definition and
/// variant; `None` where one does not read.
fn add_nested_rest(definitions: &mut RestDefinitions<'_>, table: &mut RestFunctionTable, held: &[(String, u16)], locator: &OwnerLocator, root: (&Arc<RestDefinition>, &str), object: u32) -> Option<(Arc<RestDefinition>, String)> {
    let OwnerLocator::Child { parent, slot } = locator else { return Some((Arc::clone(root.0), root.1.to_owned())) };
    let (definition, variant, exports) = match held.iter().find(|(_, hand)| hand == slot) {
        Some((weapon, _)) => (definitions.by_path("weapon", weapon)?, String::new(), Some(blam_sim::sound::sound_scene::held_weapon_unit_exports(definitions.game))),
        None => {
            let (parent, made_as) = add_nested_rest(definitions, table, held, parent, root, object)?;
            let child = parent.read.child(&made_as, *slot)?.clone();
            (definitions.by_reference(&child.child)?, child.child_variant, None)
        }
    };
    table.nested.insert(locator.clone(), NestedRest { object: definition.rest(&variant, object, None), held: exports });
    Some((definition, variant))
}

/// The function values a host last sent, per effect-clock owner: the
/// level object index (`0` for a standalone root) and the variant-child
/// slot path, as `StepEvent::owner` / `child` name them. A non-finite
/// value is an inactive function (`OwnerPose::functions`).
pub(in crate::app) type OwnerFunctions = HashMap<(u32, Vec<u16>), Vec<(String, f32)>>;

/// What an effect-clock row refers to, including roots without a sound-plan
/// owner. A resource's merge ordinal is local to one level load.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct LevelSoundOwner {
    address: PlacementAddress,
    definition: Option<TagReference>,
    variant: Option<String>,
    unique_id: u32,
}

impl LevelSoundOwner {
    fn of(placement: &Placement, merges: &MergeLog) -> Option<Self> {
        let mut address = address_of(placement, merges)?;
        if let EditTag::Merged { path, .. } = &mut address.tag {
            *path = normalize_tag_path(path);
        }
        let definition = placement.definition.as_ref().map(|reference| TagReference {
            group: reference.group,
            path: normalize_tag_path(&reference.path),
        });
        Some(Self { address, definition, variant: placement.variant.clone(), unique_id: placement.unique_id })
    }
}

type LevelSoundOwners = Arc<[Option<LevelSoundOwner>]>;

/// Old level-object index to new index. An absent or ambiguous owner does
/// not transfer state. `None` for the whole map means the layout is unchanged.
fn level_owner_remap(before: &[Option<LevelSoundOwner>], after: &[Option<LevelSoundOwner>]) -> Option<Vec<Option<u32>>> {
    fn unique_rows(owners: &[Option<LevelSoundOwner>]) -> HashMap<&LevelSoundOwner, Option<u32>> {
        let mut rows = HashMap::new();
        for (index, owner) in owners.iter().enumerate() {
            if let Some(owner) = owner {
                rows.entry(owner).and_modify(|row| *row = None).or_insert(u32::try_from(index).ok());
            }
        }
        rows
    }

    if before == after {
        return None;
    }
    let old_rows = unique_rows(before);
    let new_rows = unique_rows(after);
    Some(before.iter().map(|owner| {
        let owner = owner.as_ref()?;
        old_rows.get(owner).copied().flatten()?;
        new_rows.get(owner).copied().flatten()
    }).collect())
}

#[derive(Clone, Default)]
pub(in crate::app) struct OwnerFunctionSnapshot {
    values: Arc<OwnerFunctions>,
    level_owners: LevelSoundOwners,
}

impl OwnerFunctionSnapshot {
    fn for_owners(&self, owners: &[Option<LevelSoundOwner>]) -> Arc<OwnerFunctions> {
        reindex_owner_functions(&self.values, level_owner_remap(&self.level_owners, owners).as_deref())
    }
}

fn reindex_owner_functions(values: &Arc<OwnerFunctions>, remap: Option<&[Option<u32>]>) -> Arc<OwnerFunctions> {
    let Some(remap) = remap else { return Arc::clone(values) };
    Arc::new(values.iter().filter_map(|((row, child), values)| {
        let row = remapped_owner(*row, remap)?;
        Some(((row, child.clone()), values.clone()))
    }).collect())
}

fn remapped_owner(row: u32, remap: &[Option<u32>]) -> Option<u32> {
    remap.get(row as usize).copied().flatten()
}

/// An attachment run's A scale from the host's values (`EffectClock`'s
/// `ScaleOf`): its `primary scale` function's value when the host sent it
/// active; `None` (the value at rest) when it sent none or sent it
/// inactive.
fn host_scale(functions: &OwnerFunctions, owner: u32, child: &[u16], primary: Option<&str>) -> Option<f32> {
    let name = primary?.trim();
    let values = functions.get(&(owner, child.to_vec()))?;
    values.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| *v).filter(|v| v.is_finite())
}

/// Remember the function values `owners` carry (`OwnerPose::functions`, by
/// the owner's clock address, [`event_target`]) and hand each to the
/// effect clock (`EffectClock::set_scales`), so the attachment runs' A
/// follows the host's functions, its overrides included: a running run
/// reports `EffectScaled`, and its event-bound loops follow
/// (effect-producers.md #8). A pose with no functions changes nothing.
/// `nested`: those sent by locator (`SceneTick::nested_functions`).
fn apply_effect_scales(effects: &mut EffectClock, seen: &mut Arc<OwnerFunctions>, plan: &SoundPlan, silent: &SilentRoots, (owners, nested): (&[OwnerPose], &[NestedFunctions]), scale_targets: Option<&HashSet<(u32, Vec<u16>)>>) {
    let posed = owners.iter().filter(|pose| !pose.functions.is_empty()).map(|pose| {
        let target = match &pose.owner {
            OwnerRef::LevelObject(index) => Some((*index, Vec::new())),
            OwnerRef::Root => Some((0, Vec::new())),
            OwnerRef::Locator(locator) => event_target(plan, silent, locator),
        };
        (target, &pose.functions)
    });
    // A silent root's answers to its children are no run's: its own scales
    // go with its pose.
    let nested = nested.iter().filter(|(locator, _)| matches!(locator, OwnerLocator::Child { .. })).map(|(locator, functions)| (event_target(plan, silent, locator), functions));
    for (target, functions) in posed.chain(nested) {
        let Some(target) = target else { continue };
        if scale_targets.is_none_or(|targets| targets.contains(&target)) {
            effects.set_scales(target.0, &target.1, functions);
        }
        // Even without a matching run, a later plan may need these values.
        Arc::make_mut(seen).insert(target, functions.clone());
    }
}

/// Add the effect clock's attachment scale functions
/// (`EffectClock::scale_functions`) to what the plan asks its host for, so
/// the host sends them ([`apply_effect_scales`]): a level object's under
/// its index, a standalone object's (`standalone`) under the root, a
/// planned variant child's or held weapon's under its locator there.
fn add_effect_scale_functions(inputs: &mut Vec<OwnerInputs>, functions: &[(u32, Vec<u16>, String)], standalone: bool, plan: &SoundPlan, silent: &SilentRoots) {
    for (owner, child, name) in functions {
        let root = if standalone { None } else { Some(*owner) };
        let names = if child.is_empty() {
            &mut inputs_entry(inputs, root).functions
        } else {
            let Some(locator) = nested_run_owner(plan, silent, *owner, child) else { continue };
            let nested = &mut inputs_entry(inputs, root).nested;
            let row = nested.iter().position(|known| &known.locator == locator).unwrap_or(nested.len());
            if row == nested.len() {
                nested.push(NestedInput { locator: locator.clone(), slots: child.clone(), functions: Vec::new() });
            }
            &mut nested[row].functions
        };
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
}

/// Whether a level of `game` takes its scenario markers from an
/// [`ObjectMarkerTable`]: Halo CE and Halo 2, whose levels keep no object
/// table of their own (Halo 3 on pose markers from the level's
/// `LevelObjects`, which reads them by the same rules).
pub(in crate::app) fn level_markers_wanted(game: GameId) -> bool {
    matches!(game, GameId::HaloCe | GameId::Halo2)
}

/// Leave the level objects `deleted` (by `Level::objects` index) out of
/// `plan`, with every owner under them (their variant children): what the
/// editor deleted or replaced since the level loaded. A child's root is
/// found as [`event_target`] finds it, a silent root's (`silent`) included,
/// so a deleted root that made no sound takes its children too. Owners
/// that are not a level object's (the environment) stay.
pub(in crate::app) fn drop_level_objects(plan: &mut SoundPlan, silent: &SilentRoots, deleted: &[u32]) {
    if deleted.is_empty() {
        return;
    }
    let keep: Vec<bool> = plan
        .owners
        .iter()
        .map(|owner| match owner.locator {
            OwnerLocator::Placement { .. } | OwnerLocator::Child { .. } => event_target(plan, silent, &owner.locator).is_none_or(|(root, _)| !deleted.contains(&root)),
            _ => true,
        })
        .collect();
    let mut flags = keep.into_iter();
    plan.owners.retain(|_| flags.next().unwrap_or(true));
}

/// The standalone object [`object_job`] plans: the object `path` of group
/// `group`, with the editor's copy of it (`document`) first, its loaded
/// result (`loaded`: markers, variants), the selected `variant` and the
/// weapons in its hands (`held`: primary, secondary).
pub(in crate::app) struct ObjectJobSource {
    pub group: String,
    pub path: String,
    pub document: TagFile,
    pub loaded: blam_sim::models::models::LoadedObject,
    pub variant: Option<String>,
    pub held: [Option<String>; 2],
}

/// A standalone object's plan: `source`'s object at the origin, its
/// functions read from the host (`functions`).
pub(in crate::app) fn object_job(kit: KitRoots, source: ObjectJobSource, functions: OwnerFunctionSnapshot) -> PrepareJob {
    let ObjectJobSource { group, path, document, loaded, variant, held } = source;
    Box::new(move |options| {
        let tags = crate::core::source::store::loose_tags(&kit.tags_root, kit.game, &kit.definitions_root).with_document(&group, &path, document);
        let held_weapons = [held[0].as_deref(), held[1].as_deref()];
        let input = ObjectSceneInput { group: &group, path: &path, loaded: Some(&loaded), variant: variant.as_deref(), animation_graph: None, held_weapons };
        let plan = prepare_sound_scene(&tags, SceneInput::Object(input), &options).map_err(|error| error.to_string());
        let is_a = |group: u32, ancestor: u32| group == ancestor;
        let scale_of = |owner: u32, child: &[u16], _: u16, primary: Option<&str>| host_scale(&functions.values, owner, child, primary);
        let (mut effects, mut notes) = EffectClock::for_object_scaled(&tags, &group, &path, Some(&loaded), &is_a, &scale_of);
        // The held weapons the plan made owners run their own effect
        // attachments, under their slot (`held_weapon_effects`).
        if let Ok(prepared) = &plan {
            for (weapon, slot) in held_weapon_effects(&prepared.plan) {
                notes.extend(effects.add_held_object(&tags, "weapon", &weapon, slot, &is_a, &scale_of));
            }
        }
        let footstep_materials = footstep_materials(&tags, kit.game);
        let (device_effects, device_notes) = plan.as_ref().map(|prepared| device_effect_times(&tags, &prepared.plan)).unwrap_or_default();
        let device_travel = plan.as_ref().map(|prepared| device_transition_times(&tags, &prepared.plan)).unwrap_or_default();
        notes.extend(device_notes);
        // The variant children and held weapons (Halo 2 on; Halo CE's held
        // weapon is the preview's own object): the preview keeps no object
        // for them, so their functions are read here, with the plan's
        // reading.
        let rest_functions = match &plan {
            Ok(prepared) if kit.game != GameId::HaloCe => Some(Arc::new(object_rest_functions(&tags, &group, &path, variant.as_deref().unwrap_or_default(), &prepared.plan, &effects))),
            _ => None,
        };
        PreparedScene { plan, effects, notes, footstep_materials, markers: None, reach_weather: None, deleted: Vec::new(), device_effects, device_travel, silent_roots: SilentRoots::new(), rest_functions, level_animations: None, level_rows: None, level_owners: Default::default() }
    })
}

/// The weapons `plan` holds in a unit's hands (`PlannedOwner::held`), each
/// with its holder: the unit it is planned under (`OwnerRef::Root` for the
/// standalone root). The game readies the weapon in a unit's hands, which
/// gives it its own emitter on Halo 4 and H2AMP (`weapon_ready` H4
/// `0x140EA8880`; blam-sim `sound_combiners` module note "Weapons"); the
/// host names that holder with `SoundWorld::set_weapon_holder` each time a
/// plan lands. Both hands' weapons are readied: H2AMP's unit readying
/// `0x140F44130` calls `weapon_ready` `0x140EA72E0` (at `0x140F44614`) for
/// the hand it readies, the left (secondary) as the right (Ares
/// `unit_action_weapon_ready`, `primary_weapon` false for the secondary;
/// blam-sim `SoundWorld::set_weapon_holder`). A weapon put away leaves the
/// plan (the preview reloads without it), and its owner retires.
pub(in crate::app) fn weapon_holders(plan: &SoundPlan) -> Vec<(OwnerRef, Option<OwnerRef>)> {
    plan.owners
        .iter()
        .filter(|owner| owner.held.is_some())
        .filter_map(|owner| {
            let OwnerLocator::Child { parent, .. } = &owner.locator else { return None };
            let holder = match parent.as_ref() {
                OwnerLocator::Standalone { .. } => OwnerRef::Root,
                other => OwnerRef::Locator(other.clone()),
            };
            Some((OwnerRef::Locator(owner.locator.clone()), Some(holder)))
        })
        .collect()
}

/// The held weapons of `plan` under the standalone root, by definition path
/// and child slot (`sound_scene::held_weapon_slot`), whose effect
/// attachments the effect clock runs (`EffectClock::add_held_object`): the
/// root's own clock covers only it and its variant children.
pub(in crate::app) fn held_weapon_effects(plan: &SoundPlan) -> Vec<(String, u16)> {
    plan.owners
        .iter()
        .filter(|owner| owner.held.is_some())
        .filter_map(|owner| match &owner.locator {
            OwnerLocator::Child { parent, slot } if matches!(parent.as_ref(), OwnerLocator::Standalone { .. }) => Some((owner.definition.clone()?, *slot)),
            _ => None,
        })
        .collect()
}

/// An effect read ahead for runs started at a moment (a device edge, a
/// footstep's effect slot, an animation effect cue): its times run once
/// from 0 (`EffectClock::once_times`) and its definition's `death_delay`
/// (`EffectClock::once_death_delay`), which a run started from it takes
/// (`EffectClock::set_death_delay`) so that, detached from a removed owner
/// (`OwnerRemoval::Detach`, H4 `0x140370D10` / H2AMP `0x14036DED0`), it
/// waits that long before its loops stop, as the attachment runs do.
#[derive(Debug, Clone)]
pub(in crate::app) struct OnceEffect {
    pub(in crate::app) times: EffectTimes,
    /// `None`: the field did not read (a detached run then ends at once,
    /// the clock's default).
    pub(in crate::app) death_delay: Option<f32>,
}

impl OnceEffect {
    /// Times with no `death_delay` read.
    #[cfg(test)]
    pub(in crate::app) fn of(times: EffectTimes) -> Self {
        Self { times, death_delay: None }
    }

    /// Give run `instance` (the run just started from this effect) its
    /// `death_delay`, when it read.
    fn give_death_delay(&self, effects: &mut EffectClock, instance: u32) {
        if let Some(seconds) = self.death_delay {
            effects.set_death_delay(instance, seconds);
        }
    }
}

/// The key a device's effect has in the plan's `effect_sounds` and in
/// [`PreparedScene::device_effects`]: the path as the device names it,
/// trimmed, lower case (`SoundWorld::device_effect`'s lookup).
fn device_effect_key(effect: &str) -> String {
    effect.trim().to_ascii_lowercase()
}

/// The effects `plan`'s devices name (`DeviceSounds::effects`), its
/// footsteps' `effects`-block slots name (`FootstepPart::effect`) and its
/// animations' effect cues name (`AnimationSounds::effect_cues`) that make
/// a sound (the plan's `effect_sounds` holds some: the world hands only
/// those to the host), each timed once (`EffectClock::once_times`) with its
/// definition's `death_delay` (`EffectClock::once_death_delay`,
/// [`OnceEffect`]); and a note for each that did not read.
fn device_effect_times(tags: &blam_sim::tag_files::BackendTags, plan: &SoundPlan) -> (HashMap<String, OnceEffect>, Vec<String>) {
    let mut times = HashMap::new();
    let mut notes = Vec::new();
    let mut tried = std::collections::HashSet::new();
    // A footstep's `effects`-block slots run the same way
    // (`FOOTSTEP_EFFECT_EDGE`).
    let footstep_effects: Vec<&str> = plan.footsteps.values().chain(plan.owner_footsteps.values()).flatten().filter(|part| part.effect).map(|part| part.tag.as_str()).collect();
    // An animation's effect cues (`ANIMATION_EFFECT_EDGE`) too.
    let animation_effects = plan.animation_sounds.values().flat_map(|sounds| sounds.effect_cues.iter().map(|cue| cue.sound.as_str()));
    let device_effects = plan.owners.iter().filter_map(|owner| owner.device.as_ref()).flat_map(|device| device.effects.iter().map(|(_, effect)| effect.as_str()));
    for effect in device_effects.chain(footstep_effects).chain(animation_effects) {
        let key = device_effect_key(effect);
        if key.is_empty() || !plan.effect_sounds.get(&key).is_some_and(|sounds| !sounds.is_empty()) || !tried.insert(key.clone()) {
            continue;
        }
        match EffectClock::once_times(tags, effect.trim()) {
            Ok(once) => {
                // Read beside the times (the same definition); a field that
                // does not read leaves it unset, the clock's 0.
                let death_delay = EffectClock::once_death_delay(tags, effect.trim()).ok().flatten();
                times.insert(key, OnceEffect { times: once, death_delay });
            }
            Err(error) => notes.push(format!("effect (device edge, footstep or animation cue): {error}")),
        }
    }
    (times, notes)
}

/// Start the effects device edges (and footsteps' `effects`-block slots)
/// named this step (`requests`, from `SoundWorld::take_device_effects`) on
/// the world's effect clock, each once from its edge
/// (`EffectClock::start_effect_scaled`, its times read with the plan, the
/// device's position as the run's A scale): the next step reports their start and onsets, whose
/// sounds the world plays through its effect path (device-edges.md #5:
/// "Run the effect, then let it emit audio"). Returns the effects with no
/// times (their tag did not read), for a note.
pub(in crate::app) fn start_device_effects(effects: &mut EffectClock, requests: Vec<DeviceEffectRequest>, times: &HashMap<String, OnceEffect>, tick_rate: f32) -> Vec<String> {
    let mut missing = Vec::new();
    for request in requests {
        match times.get(&device_effect_key(&request.effect)) {
            // The device's current position is the effect's A input
            // (device-edges.md #6); a footstep's effect has none.
            // An animation effect cue's run stands at the cue's marker.
            Some(once) => {
                effects.start_effect_powered(request.owner, request.child, &request.effect, once.times.clone(), request.at, tick_rate, EffectInputs { scale: request.position, power: request.power, marker: request.marker });
                // The run just pushed is the clock's last.
                let instance = u32::try_from(effects.len().saturating_sub(1)).unwrap_or(u32::MAX);
                once.give_death_delay(effects, instance);
            }
            None => missing.push(request.effect),
        }
    }
    missing
}

/// [`start_device_effects`] inside the step being advanced
/// (`SoundWorld::advance_with`): each run starts at its request's moment
/// and its start and onsets in the rest of `step` come back at once
/// (`EffectClock::start_effect_in_step`), so the world plays them in this
/// step. Effects with no times go to `missing`.
pub(in crate::app) fn start_device_effects_in_step(effects: &mut EffectClock, requests: Vec<DeviceEffectRequest>, times: &HashMap<String, OnceEffect>, step: &Step, missing: &mut Vec<String>) -> StepEvents {
    let mut out = StepEvents::default();
    for request in requests {
        match times.get(&device_effect_key(&request.effect)) {
            Some(once) => {
                let instance = effects.start_effect_in_step_with(request.owner, request.child, &request.effect, once.times.clone(), request.at, step, EffectInputs { scale: request.position, power: request.power, marker: request.marker }, &mut out);
                once.give_death_delay(effects, instance);
            }
            None => missing.push(request.effect),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Clip cues

/// `frame` (unwrapped, between `from` and `to`) as a time inside `step`: the
/// clip covered `[from, to)` over the step's ticks, so a cue a fraction `u`
/// of the way through lands `u` of the way through the step. The host's
/// animation clock and the world clock accept the same frame time, so this
/// is exact up to the world clock's carried fraction.
pub(in crate::app) fn frame_time(step: &Step, from: f32, to: f32, frame: f32) -> TickTime {
    let span = to - from;
    let u = if span > 0.0 { ((frame - from) / span).clamp(0.0, 1.0) } else { 0.0 };
    let ticks = step.from.0 as f64 + f64::from(u) * step.ticks() as f64;
    // Never at the step's end: that tick is the next step's.
    let last = (step.to.0.max(step.from.0 + 1) - 1) as f64 + 0.999;
    let ticks = ticks.min(last).max(step.from.0 as f64);
    let whole = ticks.floor();
    TickTime::new(Tick(whole as u64), (ticks - whole) as f32)
}

/// The clip whose cues (sound and effect alike) fire this step: one that
/// played; one the user scrubbed only with frame audition on (off, a scrub
/// is a seek and fires nothing, spec §4.3).
pub(in crate::app) fn cue_clip(motion: &ClipMotion, frame_audition: bool) -> Option<&ClipPlay> {
    match motion {
        ClipMotion::Played(clip) => Some(clip),
        ClipMotion::Scrubbed(clip) if frame_audition => Some(clip),
        _ => None,
    }
}

/// The sound cues the clip `clip` crossed this step, as the world reads
/// them: `AnimationCue` events on the standalone root (owner 0, no child
/// path), naming the graph that **supplies** the cue (`cue.graph`; the
/// owner's graph `graph`, the plan's key, only for a cue that names none),
/// the cue's graph-local animation index and its row ordinal
/// (inherited-audio.md #3: a child clip and an inherited parent clip can
/// share a local index, ordinal and frame; the world matches the supplying
/// graph exactly, and an event naming only the owner's graph is ambiguous
/// when two graphs supply such a row). Cues are matched by the clip's
/// name, ordered by frame (equal frames keep storage order) and crossed
/// under the game's interval rule (`cue_occurrences`).
///
/// A clip that travelled backwards (`ClipPlay::reverse`) meets its cues
/// from `to` down to `from`: each lands at its distance from `to`, and the
/// events carry `reverse: true` (contract 1: the world's cue permissions
/// read the clip's direction, `CueContext::reverse`).
///
/// The animation's **effect** cues (`AnimationSounds::effect_cues`, its
/// `effect events`) cross by the same rules and arrive as
/// `AnimationCueTable::Effect` cues: the world checks their permissions and
/// starts the effect at the cue's marker (`SoundWorld::take_device_effects`,
/// edge `ANIMATION_EFFECT_EDGE`), whose sound parts then play through the
/// effect path. A scrub reaches here only with frame audition on, for both
/// tables alike.
///
/// Each cue lands across the step's ticks `[from, to)` ([`frame_time`]);
/// [`clip_cues_from`] places them in the host's time instead (the hosts'
/// path; this one is kept for the step-local tests).
#[cfg(test)]
pub(in crate::app) fn clip_cues(sounds: &AnimationSounds, graph: &str, clip: &ClipPlay, step: &Step, game: GameId, out: &mut StepEvents) {
    clip_cues_from(sounds, graph, clip, step, None, game, out);
}

/// The clip's cues (as `clip_cues` describes them) with each cue at its moment in the host's time: the clip
/// travelled `[clip.from, clip.to)` while the host's time went from `start`
/// ([`CueClock::start`]: the previous step's end, its carried fraction
/// included) to the step's end ([`Step::end_time`]), so a cue a fraction
/// `u` of the way through the travel lands `u` of the way from `start` to
/// the end. Unlike the step's whole ticks this does not depend on how the
/// host's frames split the travel (`animation-sync.md` "Preview timing
/// contract" #3: the 11 `(sample, generation, row)` targets of the
/// six-frame control agree under regular and irregular updates; audit
/// g4:289). A cue can then fall in the fraction after the step's last
/// tick: it is still this step's, at its true time. `start` `None`: the
/// step's ticks, as `clip_cues` places them.
pub(in crate::app) fn clip_cues_from(sounds: &AnimationSounds, graph: &str, clip: &ClipPlay, step: &Step, start: Option<TickTime>, game: GameId, out: &mut StepEvents) {
    clip_cues_for(0, sounds, graph, clip, step, start, game, out);
}

/// The object host's clip cues for one step, as `SceneAudio::advance`
/// takes them: the step goes through the cue clock (`cues`, every step,
/// cues or not, so the next knows where it began); the clip's cues fire
/// only when it played, or was scrubbed with frame audition on
/// ([`cue_clip`]: a pause, a seek, a held reload's pose and a repeated draw
/// move no clip and fire nothing), each at its moment in the host's time
/// ([`clip_cues_from`]). `sounds` is the root's animation sounds and the
/// graph they are keyed by (`None`: no cues). Returns where the step began
/// ([`CueClock::start`]), for the placed objects' auditions.
pub(in crate::app) fn host_clip_cues(
    cues: &mut CueClock,
    step: &Step,
    motion: &ClipMotion,
    frame_audition: bool,
    sounds: Option<(&AnimationSounds, &str)>,
    game: GameId,
    out: &mut StepEvents,
) -> TickTime {
    let start = cues.start(step);
    if let (Some(clip), Some((sounds, graph))) = (cue_clip(motion, frame_audition), sounds) {
        clip_cues_from(sounds, graph, clip, step, Some(start), game, out);
    }
    start
}

/// [`clip_cues_from`] for the owner `owner` (a `StepEvent` owner: 0 the
/// standalone root, else the level object's `Level::objects` index): a
/// placed object's animation audition ([`AnimationAudition`]) runs its clip
/// through the same crossings as the object preview's.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn clip_cues_for(owner: u32, sounds: &AnimationSounds, graph: &str, clip: &ClipPlay, step: &Step, start: Option<TickTime>, game: GameId, out: &mut StepEvents) {
    clip_cues_matching(owner, sounds, graph, clip, step, start, game, out, |cue| cue.animation_name.eq_ignore_ascii_case(&clip.name));
}

/// A scripted audition decodes a specific graph-local row; its cues must
/// come from that same row, even when another row has the same display name.
#[allow(clippy::too_many_arguments)]
fn clip_cues_exact(owner: u32, sounds: &AnimationSounds, selected: &AnimationClip, clip: &ClipPlay, step: &Step, start: TickTime, game: GameId, out: &mut StepEvents) {
    use blam_sim::tag_files::normalize_tag_path;

    let graph = normalize_tag_path(&selected.graph);
    clip_cues_matching(owner, sounds, &selected.graph, clip, step, Some(start), game, out, |cue| {
        cue.animation == selected.animation && (cue.graph.eq_ignore_ascii_case(&graph) || normalize_tag_path(&cue.graph) == graph)
    });
}

#[allow(clippy::too_many_arguments)]
fn clip_cues_matching(owner: u32, sounds: &AnimationSounds, graph: &str, clip: &ClipPlay, step: &Step, start: Option<TickTime>, game: GameId, out: &mut StepEvents, matches: impl Fn(&AnimationSoundCue) -> bool) {
    table_cues(owner, &sounds.cues, AnimationCueTable::Sound, graph, clip, step, start, game, out, &matches);
    table_cues(owner, &sounds.effect_cues, AnimationCueTable::Effect, graph, clip, step, start, game, out, &matches);
}

/// `frame` (unwrapped, between `from` and `to`) as a moment between the
/// host times `start` and `end` the clip covered `[from, to)` over
/// ([`clip_cues_from`]); never before `start` nor at or past `end`.
pub(in crate::app) fn frame_moment(start: TickTime, end: TickTime, from: f32, to: f32, frame: f32) -> TickTime {
    let span = f64::from(to) - f64::from(from);
    let u = if span > 0.0 { ((f64::from(frame) - f64::from(from)) / span).clamp(0.0, 1.0) } else { 0.0 };
    let (a, b) = (start.as_ticks(), end.as_ticks().max(start.as_ticks()));
    let mut ticks = a + u * (b - a);
    if b > a && ticks >= b {
        // The interval's end is the next step's.
        ticks = (b - 1e-6).max(a);
    }
    let whole = ticks.floor().max(0.0);
    TickTime::new(Tick(whole as u64), (ticks - whole) as f32)
}

/// Where each step of one world began in the host's time, for
/// [`clip_cues_from`]: a step that continues the last one began at its end
/// (`Step::end_time`, the world clock's carried fraction included); the
/// first step, a seek and a reload begin at their first tick (the clock's
/// carry starts again). Steps are stepped through it in order, every one,
/// cues or not.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(in crate::app) struct CueClock {
    /// The last step's epoch and end.
    last: Option<(u32, TickTime)>,
}

impl CueClock {
    /// The host moment `step` began at, remembering where it ends.
    pub(in crate::app) fn start(&mut self, step: &Step) -> TickTime {
        let fresh = matches!(step.discontinuity, Some(Discontinuity::Start | Discontinuity::Seek | Discontinuity::Reload));
        let start = match self.last {
            Some((epoch, end)) if !fresh && epoch == step.epoch && end.tick == step.from => end,
            _ => TickTime::at(step.from),
        };
        self.last = Some((step.epoch, step.end_time()));
        start
    }
}

/// [`clip_cues_from`] for one cue table.
#[allow(clippy::too_many_arguments)]
fn table_cues(owner: u32, all: &[AnimationSoundCue], table: AnimationCueTable, graph: &str, clip: &ClipPlay, step: &Step, start: Option<TickTime>, game: GameId, out: &mut StepEvents, matches: &impl Fn(&AnimationSoundCue) -> bool) {
    let cues: Vec<&AnimationSoundCue> = all.iter().filter(|cue| matches(cue)).collect();
    // A natural completion crosses the terminal interval too: up to the
    // clip's end, its frames past `to` at the step's end (the times below
    // map over the travel `[from, to)` and clamp there).
    let crossed_to = if clip.ended && !clip.reverse { clip.frame_count } else { clip.to };
    if cues.is_empty() || crossed_to.partial_cmp(&clip.from) != Some(std::cmp::Ordering::Greater) {
        return;
    }
    let mut found: Vec<StepEvent> = Vec::new();
    for (index, frame) in cue_occurrences(&cues, clip.from, crossed_to, clip.frame_count, clip.loop_frame, game) {
        let Some(cue) = cues.get(index) else { continue };
        // Backwards, the clip reached `frame` after travelling `to − frame`.
        let travelled = if clip.reverse { clip.from + (clip.to - frame) } else { frame };
        let at = match start {
            Some(start) => frame_moment(start, step.end_time(), clip.from, clip.to, travelled),
            None => frame_time(step, clip.from, clip.to, travelled),
        };
        found.push(StepEvent {
            owner,
            child: Vec::new(),
            at,
            kind: StepEventKind::AnimationCue {
                graph: if cue.graph.is_empty() { graph.to_owned() } else { cue.graph.clone() },
                animation: cue.animation,
                frame: cue.frame,
                table,
                index: cue.ordinal,
                reverse: clip.reverse,
            },
        });
    }
    if clip.reverse {
        // In the order the clip met them, last frame first.
        found.reverse();
    }
    for event in found {
        out.push(event);
    }
}

// ---------------------------------------------------------------------------
// Effect runs of deleted owners and replaced clocks

/// End the effect runs of the owners `removed` (a host's deleted owners)
/// as the plan's title does (`OwnerRemoval::of`): a level object's or the
/// standalone root's every run (`EffectClock::remove_owner`, its
/// children's with it), a child's runs by their instance
/// (`EffectClock::remove_instance`: the runs on that child path and
/// below). Halo 2 and Halo CE stop them (the clock reports their ends on
/// its next step); Halo 3, ODST and Reach run them one more update and end
/// them in it (`OwnerRemoval::LastUpdate`: Ares
/// `effect_handle_deleted_object` 0x1802FDAF0, Reach `0x14036B010`); Halo
/// 4 and H2AMP detach them (H4 `0x140370D10`, H2AMP `0x14036DED0`): each
/// runs one more update, waits out its effect's `death_delay` and then
/// ends, so the sound world's detached effect loops (`SoundWorld`'s
/// `remove_owner`) post their `out` then, not at once. The last update's
/// onsets play at the removed owner's last place (`SoundWorld`'s
/// `handle_event`).
pub(in crate::app) fn cancel_removed(effects: &mut EffectClock, plan: &SoundPlan, silent: &SilentRoots, removed: &[OwnerRef]) {
    let removal = OwnerRemoval::of(plan.game);
    for owner in removed {
        match owner {
            OwnerRef::LevelObject(index) => effects.remove_owner(*index, removal),
            OwnerRef::Root => effects.remove_owner(0, removal),
            OwnerRef::Locator(locator) => {
                let Some((root, path)) = event_target(plan, silent, locator) else { continue };
                if path.is_empty() {
                    effects.remove_owner(root, removal);
                    continue;
                }
                for instance in runs_under(effects, root, &path) {
                    effects.remove_instance(instance, removal);
                }
            }
        }
    }
}

/// The instances (entry indices, as the clock's events carry them) of the
/// runs on `root`'s child `path` and below.
pub(in crate::app) fn runs_under(effects: &EffectClock, root: u32, path: &[u16]) -> Vec<u32> {
    effects
        .attachments()
        .enumerate()
        .filter(|(_, (owner, child, _, _))| *owner == root && child.starts_with(path))
        .filter_map(|(instance, _)| u32::try_from(instance).ok())
        .collect()
}

/// A reconciled plan's effect clock in place of the world's `old` one.
/// `deleted_before` and `deleted_after` are the level objects the old and
/// the new plan were read without (deleted in the editor). When `new` holds
/// the same runs (owner, child path, effect, attachment row, in order) and
/// no object came back, the old clock goes on, its runs' phase kept (a
/// reconcile keeps matching owners' identity and phase, spec §3.3), the
/// runs of the objects deleted since cancelled. Otherwise (an object put
/// back needs the new clock's uncancelled runs) every old run is cancelled
/// and the old clock is returned second, to report their ends on the next
/// step before the new clock's starts. (The clock keeps no per-run identity
/// across clocks, so a changed set restarts every run rather than guessing
/// which match.) `restart`: an owner of a run the old clock forgot came
/// back ([`forgotten_owner_returned`]): its run is stopped for good in the
/// old clock, so the new clock takes over as for an object put back.
pub(in crate::app) fn replace_effects(mut old: EffectClock, new: EffectClock, deleted_before: &[u32], deleted_after: &[u32], restart: bool) -> (EffectClock, Option<EffectClock>) {
    let put_back = restart || deleted_before.iter().any(|owner| !deleted_after.contains(owner));
    // Runs a device edge started (`EDGE_RUN_ORDINAL`) are no plan's: they
    // go on with a kept clock and are not compared.
    let planned = |clock: &EffectClock| clock.attachments().filter(|(_, _, _, ordinal)| *ordinal != EDGE_RUN_ORDINAL).map(|(owner, child, effect, ordinal)| (owner, child.to_vec(), effect.to_owned(), ordinal)).collect::<Vec<_>>();
    if !put_back && planned(&old) == planned(&new) {
        for &gone in deleted_after.iter().filter(|owner| !deleted_before.contains(owner)) {
            old.cancel_owner(gone);
        }
        return (old, None);
    }
    let owners: std::collections::BTreeSet<u32> = old.attachments().map(|(owner, _, _, _)| owner).collect();
    if owners.is_empty() {
        return (new, None);
    }
    for owner in owners {
        old.cancel_owner(owner);
    }
    (new, Some(old))
}

/// After a reconcile that kept the world and its effect clock: the world
/// ends every run detached from a removed owner whose end no clock will
/// report (`SoundWorld::forget_effect_runs`), the one rule being
/// `EffectClock::will_end` (a run detached from its removed owner, or one
/// whose cancel is still to be reported: the runs of objects deleted since,
/// which `replace_effects` cancelled). Which clock answers: `ending` when a
/// replaced clock has not stepped yet (every run the world heard of is
/// that clock's, `effects` having never stepped), else `effects`.
///
/// A run the world forgot this way is silenced in `effects`
/// (`EffectClock::forget_instance`), not cancelled: a cancel's exits and
/// end, and a live run's later onsets, would each name an owner the world
/// no longer holds (an `InvalidOwner` note apiece), and the world already
/// ended its sound. Its `(owner, child)` goes to `forgotten`, so that a
/// later plan holding that owner again restarts the attachment on a new
/// clock ([`forgotten_owner_returned`], [`replace_effects`]'s `restart`)
/// rather than keep it stopped. An editor policy, not a game rule: the
/// game's effect never loses its clock.
pub(in crate::app) fn forget_unanswered_effect_runs(world: &mut SoundWorld, effects: &mut EffectClock, ending: Option<&EffectClock>, forgotten: &mut Vec<(u32, Vec<u16>)>) -> SoundBatch {
    // `forget_effect_runs` asks `ends_later` once for each detached run of
    // a removed owner and ends exactly those it answers `false` for.
    let unanswered = std::cell::RefCell::new(Vec::new());
    let batch = world.forget_effect_runs(|instance| {
        let ends = match ending {
            Some(ending) => ending.will_end(instance),
            None => effects.will_end(instance),
        };
        if !ends {
            unanswered.borrow_mut().push(instance);
        }
        ends
    });
    // Runs of an unstepped ending clock are no run of `effects`: nothing
    // of `effects` to silence (it never started any).
    if ending.is_none() {
        for instance in unanswered.into_inner() {
            let Some((owner, child, _, _)) = usize::try_from(instance).ok().and_then(|i| effects.attachments().nth(i)) else { continue };
            let run = (owner, child.to_vec());
            if !forgotten.contains(&run) {
                forgotten.push(run);
            }
            effects.forget_instance(instance);
        }
    }
    batch
}

/// Whether `plan` holds again an owner of a run the kept clock forgot
/// (`forgotten`, by the `(owner, child)` its events name:
/// [`forget_unanswered_effect_runs`]), as the world finds an event's owner
/// (`event_target`, the inverse of `SoundWorld`'s `event_owner`).
pub(in crate::app) fn forgotten_owner_returned(plan: &SoundPlan, silent: &SilentRoots, forgotten: &[(u32, Vec<u16>)]) -> bool {
    !forgotten.is_empty() && plan.owners.iter().filter_map(|o| event_target(plan, silent, &o.locator)).any(|target| forgotten.contains(&target))
}

/// The object preview's sound state, kept with its tab's preview state.
#[derive(Debug, Clone, Default)]
pub(in crate::app) struct ObjectSoundState {
    /// The object's world clock (`WorldClock::for_game`), advanced by the
    /// preview's frame time (at most 0.1 s a step).
    pub(in crate::app) clock: Option<WorldClock>,
    /// What the clip did since the last step (the animation player sets it).
    pub(in crate::app) clip: ClipMotion,
    /// The pass the clock last stepped in (two panes share the state).
    pub(in crate::app) pass: Option<u64>,
    /// Where the listener was last step, for a jump.
    pub(in crate::app) listener: Option<[f32; 3]>,
    /// The plan inputs' revision the root's markers and functions were last
    /// sent for, and what was sent (each is sent again only when it
    /// changes).
    pub(in crate::app) inputs_revision: Option<u64>,
    pub(in crate::app) sent_markers: Vec<(String, [f32; 12])>,
    pub(in crate::app) sent_functions: Vec<(String, f32)>,
    /// The root's node zero as last sent (`OwnerPose::node_zero`): a node
    /// that moved sends the pose again even when no marker did.
    pub(in crate::app) sent_node_zero: Option<[f32; 12]>,
    /// The variant children's and held weapons' values as last sent by
    /// locator (`SceneTick::nested_functions`), each sent again only when
    /// it changes.
    pub(in crate::app) sent_nested: HashMap<OwnerLocator, Vec<(String, f32)>>,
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

    /// Drop everything (scene sound turned off: every world retired).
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
                        | SoundOp::LoadBanks { .. }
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
    /// Counts the chunks read ([`Runtime::reads`]): the stream plays.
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
    fn start(runtime: &Runtime) -> Self {
        let output = Arc::clone(&runtime.output);
        let channels = runtime.layout.channels();
        let (stop, stopped) = std::sync::mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("scene-audio-benchmark-output".to_owned())
            .spawn(move || {
                let mut buffer = vec![0.0; SOURCE_FRAMES * channels];
                let interval = Duration::from_secs_f64(SOURCE_FRAMES as f64 / f64::from(MIX_RATE));
                let mut next = std::time::Instant::now();
                loop {
                    output.read(&mut buffer);
                    let now = std::time::Instant::now();
                    next = (next + interval).max(now);
                    if stopped.recv_timeout(next - now) != Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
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
/// `now` UI time, `seen` the count last seen and when it was first seen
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
    /// When (UI time) the next attempt may be made.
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
        // The UI clock never runs back; if it did, try rather than wait.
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
// The scene

/// The session's render thread and its handles.
struct Runtime {
    control: AudioControl,
    output: Arc<AudioOutput>,
    /// Bumped to end the attached source.
    token: Arc<AtomicU64>,
    /// The output stream generation the source plays on, and whether one
    /// was attached before (a reattachment is an endpoint change).
    attached: Option<u64>,
    attached_before: bool,
    /// The chunks the attached source has read, counted by the output's
    /// callback ([`SceneSource`]); the watchdog's proof the stream plays.
    reads: Arc<AtomicU64>,
    /// The read count last seen and when (UI time) it was first seen;
    /// `None` until the first check after an attachment
    /// ([`watch_output`]).
    watchdog: Option<(u64, f64)>,
    /// The layout the session renders (asked of the transport at each
    /// attachment: `AudioControl::set_output_layout`).
    layout: OutputLayout,
}

/// A finished preparation.
struct PrepareDone {
    key: PlaybackKey,
    revision: u64,
    result: Result<PreparedScene, String>,
}

/// An old clock's final events still carry its level's object indices.
struct EndingEffects {
    clock: EffectClock,
    level_owners: LevelSoundOwners,
    placed_owners: HashMap<u32, OwnerId>,
}

impl EndingEffects {
    fn events(mut self, step: &Step, world: &SoundWorld, level_owners: &[Option<LevelSoundOwner>], out: &mut StepEvents) {
        let first = out.events.len();
        self.clock.events(step, out);
        if out.events.len() == first {
            return;
        }
        let placed: HashMap<_, _> = world.placed_owner_ids().map(|(row, id)| (id, row)).collect();
        let remap = level_owner_remap(&self.level_owners, level_owners);
        for event in &mut out.events[first..] {
            // Follow the reconciled world owner where it exists. A vanished
            // owner's detached run still uses the last row that world saw.
            let row = match self.placed_owners.get(&event.owner) {
                Some(id) => placed.get(id).copied(),
                None => remap.as_deref().and_then(|remap| remapped_owner(event.owner, remap)),
            };
            if let Some(row) = row {
                event.owner = row;
            }
        }
    }
}

/// Queries shared by all ticks against one accepted level plan.
struct LevelFrameCache {
    skipped_children: Vec<(u32, OwnerLocator)>,
    /// Only attachment runs have a primary scale function. One-shot runs
    /// started during a tick (device edges, cues, footsteps) have none.
    scale_targets: HashSet<(u32, Vec<u16>)>,
}

impl LevelFrameCache {
    fn new(plan: &SoundPlan, silent: &SilentRoots, scale_functions: Vec<(u32, Vec<u16>, String)>) -> Self {
        Self {
            skipped_children: skipped_child_rows(plan, silent).map(|(row, locator)| (row, locator.clone())).collect(),
            scale_targets: scale_functions.into_iter().map(|(row, child, _)| (row, child)).collect(),
        }
    }
}

/// One playback instance.
#[derive(Default)]
struct PlaybackWorld {
    world: Option<SoundWorld>,
    level_id: Option<u64>,
    level_owners: LevelSoundOwners,
    effects: EffectClock,
    /// The clock a reconciled plan replaced, every run on it cancelled: its
    /// next step reports their ends (`EffectEnded { cancelled: true }`),
    /// then it goes ([`replace_effects`]).
    ending: Option<EndingEffects>,
    /// The `(owner, child)` of the runs `effects` silenced because the
    /// world had already ended them ([`forget_unanswered_effect_runs`]):
    /// a plan that holds one of those owners again restarts the clock
    /// ([`forgotten_owner_returned`]). Cleared with a new clock.
    forgotten_runs: Vec<(u32, Vec<u16>)>,
    /// A Halo CE or Halo 2 level's object markers ([`PreparedScene::markers`]).
    markers: Option<Arc<ObjectMarkerTable>>,
    /// A Reach level's weather ([`PreparedScene::reach_weather`]).
    reach_weather: Option<Arc<blam_sim::effects::rain_reach::ReachWeather>>,
    /// The functions the host evaluates at rest
    /// ([`PreparedScene::rest_functions`]).
    rest_functions: Option<Arc<RestFunctionTable>>,
    /// The current plan's silent roots ([`PreparedScene::silent_roots`]):
    /// the roots its step events, removals and function values resolve
    /// through ([`event_target`]).
    silent_roots: SilentRoots,
    level_frame_cache: Option<LevelFrameCache>,
    /// The level objects the current plan was read without
    /// ([`PreparedScene::deleted`]).
    deleted: Vec<u32>,
    /// The current plan's device effect times
    /// ([`PreparedScene::device_effects`]).
    device_effects: HashMap<String, OnceEffect>,
    level_rows: Option<LevelRows>,
    requested_history: Vec<LevelRowTransition>,
    requested_pose_stamp: Option<u64>,
    accepted_pose_stamp: Option<u64>,
    pose_invalidated: bool,
    game: Option<GameId>,
    /// A world switch still requires a fresh install if a later settings
    /// change or tag edit supersedes the first preparation.
    fresh_pending: bool,
    /// The newest accepted preparation request and how it replaces.
    requested: Option<(u64, Replace)>,
    /// When the host last published (UI time).
    last_seen: f64,
    /// Explicit pause as last published.
    explicit_pause: bool,
    /// The world has had its first step (its install went to the session):
    /// controls wait for it.
    installed: bool,
    /// The pause and gain last sent to the session.
    applied_pause: Option<bool>,
    applied_gain: Option<f32>,
    error: Option<String>,
    notes: Vec<String>,
    footstep_materials: Vec<String>,
    /// What the plan asks its host for, and its revision.
    inputs: Arc<Vec<OwnerInputs>>,
    inputs_revision: u64,
    /// The function values the host last sent each owner, the card's
    /// overrides included ([`OwnerFunctions`]): what the effect clock's
    /// attachment runs take their A scales from ([`apply_effect_scales`]).
    functions_seen: Arc<OwnerFunctions>,
    devices: Vec<DeviceEntry>,
    /// Device auditions still emitting edges.
    auditions: Vec<DeviceAudition>,
    /// Placed objects' clips playing through their cues.
    animation_auditions: Vec<AnimationAudition>,
    /// Restore the last animated markers once after Stop or natural completion.
    posed_units: Vec<OwnerId>,
    /// The plan's placed objects with cued clips ([`object_clips`]).
    object_clips: Arc<HashMap<u32, ObjectClips>>,
    /// Where the host's steps began, for the clip's cue times.
    cues: CueClock,
}

impl PlaybackWorld {
    fn pose_pending(&self) -> bool {
        self.pose_invalidated || self.requested_pose_stamp != self.accepted_pose_stamp
    }

    fn ready_pose_stamp(&self) -> Option<u64> {
        self.accepted_pose_stamp.filter(|_| !self.pose_pending())
    }

    fn level_plan(&self) -> Option<LevelPlanStamp> {
        Some(LevelPlanStamp { world: self.world.as_ref()?.id(), level_id: self.level_id?, revision: self.inputs_revision })
    }

    fn accepts_tick(&self, source: SceneTickSource) -> bool {
        match source {
            SceneTickSource::Standalone => self.level_id.is_none(),
            SceneTickSource::Level(plan) => plan.is_some() && plan == self.level_plan(),
        }
    }

    fn accept_device_audition(&mut self, world: WorldId, revision: u64, audition: DeviceAudition) {
        if self.world.as_ref().is_some_and(|current| current.id() == world) && self.inputs_revision == revision {
            self.auditions.push(audition);
        }
    }

    fn reconcile_device_auditions(&mut self, devices: &[DeviceEntry], remap: Option<&[Option<u32>]>) {
        self.auditions.retain_mut(|audition| {
            let owner = match remap {
                Some(remap) => remapped_owner(audition.owner, remap),
                None => Some(audition.owner),
            };
            let Some(owner) = owner else { return false };
            let Some(old) = self.devices.iter().find(|device| device.owner == audition.owner && device.child == audition.child) else {
                return false;
            };
            if !devices.iter().any(|device| device.owner == owner && device.child == audition.child && device.definition == old.definition) {
                return false;
            }
            audition.owner = owner;
            true
        });
    }

    fn apply_animation_request(&mut self, plan: LevelPlanStamp, owner: OwnerId, request: AnimationRequest) -> Option<SoundBatch> {
        if self.level_plan() != Some(plan) {
            return None;
        }
        let pose_pending = self.pose_pending();
        let world = self.world.as_mut()?;
        let object = request.owner();
        if !world.placed_owner_ids().any(|(row, id)| row == object && id == owner) {
            return None;
        }
        if let AnimationRequest::Play(audition) = &request
            && ((audition.scripted.is_some() && pose_pending)
                || !self.object_clips.get(&object).is_some_and(|clips| clips.contains_audition(audition)))
        {
            return None;
        }
        self.animation_auditions.retain(|audition| audition.owner != object);
        if let AnimationRequest::Play(audition) = request {
            self.animation_auditions.push(audition);
        }
        Some(world.interrupt_placed_animations([owner]))
    }

    fn remove_animation_auditions(&mut self, removed: &[OwnerRef]) -> Option<SoundBatch> {
        if removed.is_empty() || self.animation_auditions.is_empty() {
            return None;
        }
        let world = self.world.as_mut()?;
        let owners: HashMap<_, _> = world.placed_owner_ids().collect();
        let mut interrupted = Vec::new();
        self.animation_auditions.retain(|audition| {
            if !removed.contains(&OwnerRef::LevelObject(audition.owner)) {
                return true;
            }
            interrupted.extend(owners.get(&audition.owner).copied());
            false
        });
        (!interrupted.is_empty()).then(|| world.interrupt_placed_animations(interrupted))
    }
}

/// The indices on either plan are transient. Follow the owner's matched ID,
/// and keep travel only if the new plan still describes this audition.
fn reconcile_animation_auditions(
    auditions: &mut Vec<AnimationAudition>,
    old_owners: &HashMap<u32, OwnerId>,
    world: &mut SoundWorld,
    clips: &HashMap<u32, ObjectClips>,
    reload_edits: Option<&[RowEdit]>,
) -> SoundBatch {
    let new_indices: HashMap<_, _> = world.placed_owner_ids().map(|(index, id)| (id, index)).collect();
    let mut interrupted = Vec::new();
    auditions.retain_mut(|audition| {
        let Some(&id) = old_owners.get(&audition.owner) else { return false };
        if let Some(&index) = new_indices.get(&id)
            // SoundWorld requires both the exact remapped row and the same
            // definition for a block with known edits. Other matches may
            // use a name or position, insufficient to transfer a user action.
            && reload_edits.is_none_or(|edits| world.plan().owners.iter().any(|owner| {
                owner.level_object == Some(index) && edits.iter().any(|edit| edit.touches(&owner.locator))
            }))
            && clips.get(&index).is_some_and(|clips| clips.contains_audition(audition))
        {
            audition.owner = index;
            return true;
        }
        interrupted.push(id);
        false
    });
    world.interrupt_placed_animations(interrupted)
}

/// See the module documentation. Owned by [`super::AudioState`].
#[derive(Default)]
pub(in crate::app) struct SceneAudio {
    #[cfg(test)]
    benchmark_output: Option<BenchmarkOutput>,
    runtime: Option<Runtime>,
    worlds: HashMap<PlaybackKey, PlaybackWorld>,
    slots: WorldSlots,
    focus: Option<PlaybackKey>,
    jobs: Option<(Sender<PrepareDone>, Receiver<PrepareDone>)>,
    /// Job identities outlive the tab. Reopening a key while an old worker
    /// finishes must never allow that result into the new world.
    next_plan_revision: u64,
    /// Every batch on its way to the session, in order ([`Outbox`]).
    outbox: Outbox,
    /// Worlds whose retirement waits for their last batches to be sent
    /// (the retire command goes after them, and a blocking send is never
    /// made while the queue is full).
    retiring: Vec<WorldId>,
    /// The world holding the pinned listener.
    pinned: Option<PlaybackKey>,
    feedback: Vec<PlaybackFeedback>,
    hub: Option<SceneAudioHub>,
    last_view: f64,
    last_device_check: Option<f64>,
    status: Option<String>,
    /// Reopening a lost or failed output ([`OutputRecovery`]).
    recovery: OutputRecovery,
    /// The attached stream refused the source (its mixer is gone), and why:
    /// the next device check counts it as lost.
    output_lost: Option<String>,
    /// The channel count of the output stream the source attaches to next
    /// ([`Self::set_output_channels`]; 0: unknown, stereo).
    output_channels: u16,
}

impl SceneAudio {
    /// The output stream's channel count (`super::AudioState`'s engine,
    /// the device's default stream config): the next attachment renders in
    /// the layout it picks ([`OutputLayout::for_endpoint_channels`]:
    /// stereo, quad, 5.1 or 7.1; stereo below four or when unknown).
    pub(in crate::app) fn set_output_channels(&mut self, channels: u16) {
        self.output_channels = channels;
    }

    /// Whether the output stream should be checked now (scene sound is on
    /// and the last check is a while ago): the device query is not free.
    pub(in crate::app) fn wants_output(&mut self, ctx: &egui::Context, now: f64) -> bool {
        if !enabled(ctx) {
            return false;
        }
        // The card's Retry: recovery starts again, now.
        if hub(ctx).with(|hub| std::mem::take(&mut hub.retry_output)) {
            self.recovery.rearm();
            self.last_device_check = None;
        }
        let due = self.last_device_check.is_none_or(|last| now - last >= DEVICE_CHECK_SECONDS || now < last);
        if due {
            self.last_device_check = Some(now);
        }
        due
    }

    /// Opening the output on the system default endpoint `endpoint` failed
    /// at `now` (UI time): recovery waits before the next attempt and gives
    /// up after [`OUTPUT_RETRY_ATTEMPTS`] ([`OutputRecovery::failed`]).
    pub(in crate::app) fn output_failed(&mut self, now: f64, error: &str, endpoint: Option<&str>) {
        self.recovery.failed(now, error, endpoint);
    }

    /// Whether an open may be tried now, the system default endpoint being
    /// `endpoint` ([`OutputRecovery::due`]: at once while nothing failed;
    /// after the backoff while recovering; once given up, only for a new
    /// endpoint or the card's Retry).
    pub(in crate::app) fn output_due(&mut self, now: f64, endpoint: Option<&str>) -> bool {
        self.recovery.due(now, endpoint)
    }

    /// The device check's watchdog on the attached stream (`now` UI time,
    /// `endpoint` the system default): `true` when the stream is lost (it
    /// refused the source, or read nothing for [`OUTPUT_STALL_SECONDS`]), so
    /// the caller drops it and reopens. A lost stream is a failed attempt
    /// ([`OutputRecovery::failed`]), and the source is detached; the
    /// reopened stream's attachment tells the session the endpoint changed
    /// (`AudioControl::device_changed`: blocks rendered for the old one are
    /// not played, wwise-reset.md "Output loss keeps scene, banks, playing
    /// IDs; old ring cleared; no replay of old buffers"). A stream seen
    /// reading resets recovery: a replacement counts once it plays, not
    /// when it opens (g1 device switch #4).
    pub(in crate::app) fn output_stalled(&mut self, now: f64, endpoint: Option<&str>) -> bool {
        if let Some(error) = self.output_lost.take() {
            self.recovery.failed(now, &error, endpoint);
            self.detach();
            return true;
        }
        let Some(runtime) = &mut self.runtime else { return false };
        if runtime.attached.is_none() {
            runtime.watchdog = None;
            return false;
        }
        match watch_output(&mut runtime.watchdog, runtime.reads.load(Ordering::Relaxed), now) {
            OutputHealth::Unknown => false,
            OutputHealth::Playing => {
                self.recovery.succeeded();
                false
            }
            OutputHealth::Stalled => {
                self.recovery.failed(now, "the output device stopped playing", endpoint);
                self.detach();
                true
            }
        }
    }

    /// Retire the worlds whose tab is no longer open (`is_open`); a closed
    /// tab's pin goes with it.
    pub(in crate::app) fn follow_tabs(&mut self, is_open: impl Fn(&PlaybackKey) -> bool) {
        let closed: Vec<PlaybackKey> = self.worlds.keys().filter(|key| !is_open(key)).cloned().collect();
        if self.pinned.as_ref().is_some_and(|key| !is_open(key)) {
            self.pinned = None;
        }
        for key in closed {
            self.retire(&key);
            if let Some(hub) = &self.hub {
                hub.with(|hub| {
                    hub.stamps.remove(&key);
                    hub.views.remove(&key);
                });
            }
        }
    }

    /// Retire `key`'s world and forget it.
    fn retire(&mut self, key: &PlaybackKey) {
        let Some(mut entry) = self.worlds.remove(key) else { return };
        if self.focus.as_ref() == Some(key) {
            self.focus = None;
        }
        if self.pinned.as_ref() == Some(key) {
            self.pinned = None;
        }
        if let Some(world) = entry.world.take() {
            self.retire_world(world);
        }
    }

    /// The world's last batch goes behind its others; the retire command
    /// follows once they are all sent ([`Self::flush`]).
    fn retire_world(&mut self, mut world: SoundWorld) {
        let id = world.id();
        let batch = world.retire();
        self.submit(batch);
        self.retiring.push(id);
        self.slots.free(id);
    }

    /// Queue a batch ([`Outbox`]); it is sent at the end of the update.
    fn submit(&mut self, batch: SoundBatch) {
        if batch.is_empty() || self.runtime.is_none() {
            return;
        }
        self.outbox.push(batch);
    }

    /// Send what waits, in order: first what the session handed back (older
    /// than anything waiting), then the rest until the channel is full.
    /// Retirements go once nothing waits, so a world's last batch always
    /// precedes its retire command and that command (a blocking send) is
    /// never made while the channel is full.
    fn flush(&mut self) {
        let Some(runtime) = &self.runtime else { return };
        let mut returned = Vec::new();
        runtime.control.take_returned(&mut returned);
        let mut again = Vec::new();
        for UnacceptedBatch { batch, reason } in returned {
            match reason {
                UnacceptedReason::QueueFull | UnacceptedReason::Stale => again.push(batch),
                // A retired world's batch: its retirement ended everything.
                UnacceptedReason::Retired => {}
                UnacceptedReason::Closed => self.status = Some("Scene sound's render thread stopped.".to_owned()),
            }
        }
        self.outbox.push_returned(again);
        let control = &runtime.control;
        // New worlds' titles first, then the batches (`Outbox::send` holds
        // them while a title waits).
        self.outbox.send_names(|world, game| control.set_world_game(world, game));
        let outcome = self.outbox.send(|batch| control.submit(batch));
        if outcome.closed {
            self.status = Some("Scene sound's render thread stopped.".to_owned());
        } else if outcome.waiting > 0 {
            self.status = Some(format!("Scene sound is catching up: {} updates waiting for the mixer.", outcome.waiting));
        } else if self.status.as_deref().is_some_and(|status| status.starts_with("Scene sound is catching up")) {
            self.status = None;
        }
        if self.outbox.is_empty() && !self.retiring.is_empty() {
            for id in std::mem::take(&mut self.retiring) {
                runtime.control.retire_world(id, WORLD_RETIRE_FADE_MS);
                self.outbox.forget(id);
            }
        }
    }

    /// The render thread, started once.
    fn runtime(&mut self) -> &mut Runtime {
        self.runtime.get_or_insert_with(|| {
            let session = AudioSession::new(SessionConfig::default(), MediaService::new(MediaConfig::default()));
            let layout = session.output_layout();
            let (control, output) = spawn_render_thread(session, TransportConfig::default());
            Runtime { control, output: Arc::new(output), token: Arc::new(AtomicU64::new(0)), attached: None, attached_before: false, reads: Arc::new(AtomicU64::new(0)), watchdog: None, layout }
        })
    }

    /// Play the scene source on the output stream of generation
    /// `generation` (once per stream), in the layout of the stream's channel
    /// count ([`Self::set_output_channels`]; research `device-output.md` #8).
    /// A layout other than the session's is asked of the transport first
    /// (`AudioControl::set_output_layout`: the render thread switches the
    /// session before its next block, and the source plays silence until
    /// it has); a reattachment is also an endpoint change
    /// (`AudioControl::device_changed`). Stereo is the fallback.
    fn attach(&mut self, handle: &OutputStreamHandle, generation: u64) {
        let layout = OutputLayout::for_endpoint_channels(self.output_channels);
        let runtime = self.runtime();
        if runtime.attached == Some(generation) {
            return;
        }
        let token = runtime.token.fetch_add(1, Ordering::AcqRel) + 1;
        if runtime.layout != layout {
            runtime.control.set_output_layout(layout);
            runtime.layout = layout;
        }
        let chunk = SOURCE_FRAMES * layout.channels();
        let source = SceneSource { output: Arc::clone(&runtime.output), token: Arc::clone(&runtime.token), generation: token, reads: Arc::clone(&runtime.reads), channels: layout.channels() as u16, buffer: vec![0.0; chunk], at: chunk };
        match handle.play_raw(source) {
            Ok(()) => {
                if runtime.attached_before {
                    // Blocks rendered for the old endpoint are not played
                    // on the new one.
                    runtime.control.device_changed();
                }
                runtime.attached = Some(generation);
                runtime.attached_before = true;
                // The new stream proves itself by reading (`watch_output`);
                // until then recovery is not reset (wwise-reset.md: a
                // replacement counts once it started).
                runtime.watchdog = None;
                self.status = None;
            }
            Err(error) => {
                // The stream's mixer is gone: the stream is lost; the next
                // device check reopens it (`output_stalled`).
                self.output_lost = Some(format!("could not play on the output device: {error}"));
            }
        }
    }

    /// End the attached source (scene sound off, or the stream is gone).
    fn detach(&mut self) {
        if let Some(runtime) = &mut self.runtime {
            runtime.watchdog = None;
            if runtime.attached.take().is_some() {
                runtime.token.fetch_add(1, Ordering::AcqRel);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn process_benchmark(&mut self, ctx: &egui::Context, prefs: &mut SceneSoundPrefs) {
        self.recovery = OutputRecovery::default();
        self.process(ctx, prefs, None);
        if prefs.enabled {
            if self.benchmark_output.is_none() {
                self.benchmark_output = self.runtime.as_ref().map(BenchmarkOutput::start);
            }
        } else {
            self.benchmark_output = None;
        }
    }

    #[cfg(test)]
    pub(super) fn benchmark_audio(&self) -> (usize, usize, u64) {
        let mut worlds = 0;
        let mut owners = 0;
        for entry in self.worlds.values() {
            if entry.installed && entry.level_id.is_some() && entry.applied_pause == Some(false)
                && let Some(world) = &entry.world
            {
                worlds += 1;
                owners += world.plan().owners.len();
            }
        }
        let frames = self.runtime.as_ref().map_or(0, |runtime| runtime.control.progress().consumed_frames);
        (worlds, owners, frames)
    }

    /// One update (module documentation). `prefs` are the preferences'
    /// settings (edits from the cards are copied into them); `output` the
    /// sound player's output stream and its generation, when one is open.
    pub(in crate::app) fn process(&mut self, ctx: &egui::Context, prefs: &mut SceneSoundPrefs, output: Option<(&OutputStreamHandle, u64)>) {
        let hub = hub(ctx);
        self.hub = Some(hub.clone());
        let now = ctx.input(|input| input.time);
        let (ticks, prepares, pin, auditions, animation_requests, changed) = hub.with(|hub| {
            if hub.prefs_edited {
                prefs.clone_from(&hub.prefs);
                hub.prefs_edited = false;
            } else if hub.prefs != *prefs {
                hub.prefs.clone_from(prefs);
            }
            (
                std::mem::take(&mut hub.ticks),
                std::mem::take(&mut hub.prepares),
                hub.pin.take(),
                std::mem::take(&mut hub.auditions),
                std::mem::take(&mut hub.animation_requests),
                std::mem::take(&mut hub.changed),
            )
        });
        if !prefs.enabled {
            if !self.worlds.is_empty() {
                let keys: Vec<PlaybackKey> = self.worlds.keys().cloned().collect();
                for key in keys {
                    self.retire(&key);
                }
            }
            // Every world retires: what waits for them is moot (their
            // retirement ends every request), the retire commands are not.
            self.outbox.clear();
            if let Some(runtime) = &self.runtime {
                for id in std::mem::take(&mut self.retiring) {
                    runtime.control.retire_world(id, WORLD_RETIRE_FADE_MS);
                }
            }
            self.retiring.clear();
            self.pinned = None;
            self.detach();
            self.status = None;
            self.recovery = OutputRecovery::default();
            self.output_lost = None;
            hub.with(|hub| {
                hub.stamps.clear();
                hub.views.clear();
                hub.status = None;
                hub.output_exhausted = false;
            });
            return;
        }
        self.runtime();
        match output {
            Some((handle, generation)) => self.attach(handle, generation),
            None => self.detach(),
        }
        // 0. The card's pin and auditions; changed sound files.
        if let Some(pin) = pin {
            self.pinned = pin.filter(|key| self.worlds.contains_key(key));
        }
        for (key, world, revision, audition) in auditions {
            if let Some(entry) = self.worlds.get_mut(&key) {
                entry.accept_device_audition(world, revision, audition);
            }
        }
        // Mark new requests before draining replies. A result for an
        // earlier document revision can arrive in this very pump.
        for request in prepares {
            self.start_prepare(ctx, prefs, request);
        }
        for change in changed {
            self.sources_changed(&hub, &change);
            ctx.request_repaint();
        }
        // New pose inputs gate scripted starts before feedback or ticks.
        // Stop and ordinary Play still withdraw interrupted cues immediately.
        for (key, plan, owner, request) in animation_requests {
            if let Some(batch) = self.worlds.get_mut(&key).and_then(|entry| entry.apply_animation_request(plan, owner, request)) {
                self.submit(batch);
            }
        }
        // 1. Feedback, in order, into the world each record belongs to.
        self.route_feedback();
        // Consume level deltas against the plan the host drew. Installing a
        // replacement first would lose poses and removals already sent once.
        for tick in ticks.iter().filter(|tick| matches!(tick.source, SceneTickSource::Level(_))) {
            self.advance_tick(tick, now, prefs);
        }
        // 2. Plans that landed, if still current.
        self.take_plans();
        // 3. Standalone inputs have no level rows; keep their cue ordering.
        for tick in ticks.iter().filter(|tick| matches!(tick.source, SceneTickSource::Standalone)) {
            self.advance_tick(tick, now, prefs);
        }
        // 5. Focus, pause and gain.
        let claimed = ticks.iter().rfind(|tick| tick.focused).map(|tick| tick.key.clone());
        let current_alive = self.focus.as_ref().and_then(|key| self.worlds.get(key)).is_some_and(|entry| now - entry.last_seen <= FOCUS_LINGER_SECONDS);
        let pinned = self.pinned.as_ref().filter(|key| self.worlds.contains_key(*key)).cloned();
        self.focus = route_focus(self.focus.as_ref(), claimed.as_ref(), current_alive, pinned.as_ref());
        self.apply_controls(prefs);
        self.flush();
        // 6. What the cards show.
        let level_plan_changed = hub.with(|hub| self.worlds.iter().any(|(key, entry)| {
            let previous = hub.views.get(key);
            entry.level_plan() != previous.and_then(SceneView::level_plan)
                || entry.ready_pose_stamp() != previous.and_then(|view| view.ready_pose_stamp)
        }));
        if level_plan_changed || now - self.last_view >= VIEW_INTERVAL_SECONDS || now < self.last_view {
            self.last_view = now;
            self.publish_views(&hub);
        }
        if self.worlds.values().any(|entry| entry.world.is_some()) {
            ctx.request_repaint_after(SCENE_REPAINT);
        }
    }

    /// Sound files of `change.kit` changed: the session forgets what it
    /// cached of them, and the kit's worlds are prepared again (their hosts
    /// see a stale stamp and ask; the new plan reconciles).
    fn sources_changed(&mut self, hub: &SceneAudioHub, change: &FilesChanged) {
        let keys: Vec<PlaybackKey> = self.worlds.iter().filter_map(|(key, entry)| {
            let level_pose = change.pose_inputs
                && entry.game.is_none_or(|game| game == GameId::Halo2 && entry.level_id.is_some());
            (key.kit == change.kit && (change.anything || !change.paths.is_empty() || level_pose)).then(|| key.clone())
        }).collect();
        // The kit's tags folders (the media stamps' source), by its worlds'
        // plans.
        let mut roots: Vec<PathBuf> = Vec::new();
        for key in &keys {
            if let Some(root) = self.worlds.get(key).and_then(|entry| entry.world.as_ref()).map(|world| world.plan().tags_root.clone())
                && !roots.contains(&root)
            {
                roots.push(root);
            }
        }
        if let Some(runtime) = &self.runtime {
            for root in &roots {
                for target in invalidation_targets(root, &change.paths, change.anything) {
                    if !invalidate_media(&runtime.control, &target) {
                        self.status = Some("Scene sound's render thread stopped.".to_owned());
                    }
                }
            }
        }
        hub.with(|hub| {
            for key in &keys {
                hub.stamps.remove(key);
                if let Some(world) = self.worlds.get_mut(key) {
                    // Ignore a late result built from pre-change tag data.
                    world.requested = None;
                    if (change.pose_inputs || change.anything)
                        && (world.accepted_pose_stamp.is_some() || world.requested_pose_stamp.is_some())
                    {
                        world.pose_invalidated = true;
                    }
                }
            }
        });
    }

    fn route_feedback(&mut self) {
        let Some(runtime) = &self.runtime else { return };
        let mut feedback = std::mem::take(&mut self.feedback);
        feedback.clear();
        runtime.control.drain_feedback(&mut feedback);
        if feedback.is_empty() {
            self.feedback = feedback;
            return;
        }
        let mut batches = Vec::new();
        for entry in self.worlds.values_mut() {
            let Some(world) = entry.world.as_mut() else { continue };
            let id = world.id();
            // A world's own records, and every recording-level one (media
            // is shared by the session; each world reports it once).
            let mine: Vec<PlaybackFeedback> = feedback.iter().filter(|f| f.request().is_none_or(|request| request.world == id)).cloned().collect();
            if !mine.is_empty() {
                batches.push(world.feedback(&mine));
            }
        }
        self.feedback = feedback;
        for batch in batches {
            self.submit(batch);
        }
    }

    fn start_prepare(&mut self, ctx: &egui::Context, prefs: &SceneSoundPrefs, request: PrepareRequest) {
        let PrepareRequest { key, replace, language, job, history, pose_stamp } = request;
        let entry = self.worlds.entry(key.clone()).or_default();
        if replace == Replace::Fresh {
            entry.fresh_pending = true;
        }
        entry.requested_history = history;
        entry.requested_pose_stamp = pose_stamp;
        self.next_plan_revision = self.next_plan_revision.wrapping_add(1);
        let revision = self.next_plan_revision;
        let replace = if entry.fresh_pending { Replace::Fresh } else { replace };
        entry.requested = Some((revision, replace));
        let options = PrepareOptions { settings: prefs.settings(language), revision };
        let (tx, _) = self.jobs.get_or_insert_with(std::sync::mpsc::channel);
        let panic_key = key.clone();
        spawn_worker(
            tx,
            ctx,
            move || PrepareDone { key, revision, result: Ok(crate::core::source::store::scope(|| job(options))) },
            move |panic| PrepareDone { key: panic_key, revision, result: Err(format!("the sound plan's preparation failed: {panic}")) },
        );
    }

    fn take_plans(&mut self) {
        let Some((_, rx)) = &self.jobs else { return };
        let done: Vec<PrepareDone> = rx.try_iter().collect();
        for PrepareDone { key, revision, result } in done {
            let Some(entry) = self.worlds.get_mut(&key) else { continue };
            // Superseded by a newer request: never published.
            let Some((_, replace)) = entry.requested.filter(|(wanted, _)| *wanted == revision) else { continue };
            entry.requested = None;
            let prepared = match result.and_then(|prepared| match prepared.plan {
                Ok(plan) => Ok((plan, prepared.effects, prepared.notes, prepared.footstep_materials, prepared.markers, prepared.reach_weather, prepared.deleted, prepared.device_effects, prepared.device_travel, prepared.silent_roots, prepared.rest_functions, prepared.level_animations, prepared.level_rows, prepared.level_owners)),
                Err(error) => Err(error),
            }) {
                Ok(prepared) => prepared,
                Err(error) => {
                    // A plan that would not read leaves the last good one
                    // playing (spec §3.3), reported.
                    entry.error = Some(error);
                    continue;
                }
            };
            let (plan, effects, notes, materials, markers, reach_weather, deleted, device_effects, device_travel, silent_roots, rest_functions, level_animations, level_rows, level_owners) = prepared;
            entry.accepted_pose_stamp = entry.requested_pose_stamp;
            entry.pose_invalidated = false;
            entry.fresh_pending = false;
            entry.device_effects = device_effects;
            entry.error = None;
            entry.notes = notes;
            entry.footstep_materials = materials;
            entry.markers = markers;
            entry.reach_weather = reach_weather;
            entry.rest_functions = rest_functions;
            let old_level_owners = std::mem::replace(&mut entry.level_owners, level_owners);
            let remap = level_owner_remap(&old_level_owners, &entry.level_owners);
            entry.functions_seen = reindex_owner_functions(&entry.functions_seen, remap.as_deref());
            let devices = device_entries(&plan.plan, &silent_roots, &device_travel);
            // Whether the world's effect clock goes on: then, after the
            // world's reconcile, a run detached from a removed owner whose
            // end no clock will report is ended by the world
            // ([`forget_unanswered_effect_runs`], by
            // `EffectClock::will_end`). Otherwise every old run reports its
            // end on an ending clock, or the world is new.
            let mut clock_kept = false;
            match (entry.world.is_some(), replace) {
                // The same scene's world goes on: the runs the new clock
                // keeps go on too; the others end.
                (true, Replace::Reconcile) => {
                    let old = std::mem::take(&mut entry.effects);
                    let changed_effect_owner = remap.as_ref().is_some_and(|remap| old.attachments().any(|(owner, ..)| {
                        remapped_owner(owner, remap) != Some(owner)
                    }));
                    let deleted_before = remap.as_ref().map(|remap| {
                        entry.forgotten_runs.retain_mut(|(row, _)| {
                            let Some(owner) = remapped_owner(*row, remap) else { return false };
                            *row = owner;
                            true
                        });
                        entry.deleted.iter().filter_map(|&row| remapped_owner(row, remap)).collect::<Vec<_>>()
                    });
                    // Rebuild if the old clock would address a different
                    // owner or if an owner of a silenced run came back.
                    let restart = changed_effect_owner || forgotten_owner_returned(&plan.plan, &silent_roots, &entry.forgotten_runs);
                    let (kept, ending) = replace_effects(old, effects, deleted_before.as_deref().unwrap_or(&entry.deleted), &deleted, restart);
                    clock_kept = ending.is_none();
                    if !clock_kept {
                        entry.forgotten_runs.clear();
                    }
                    entry.effects = kept;
                    // An ending clock not yet stepped holds the runs that
                    // started; the one just replaced never stepped since.
                    if entry.ending.is_none() && let Some(clock) = ending {
                        let placed_owners = entry.world.iter().flat_map(|world| world.placed_owner_ids()).collect();
                        entry.ending = Some(EndingEffects { clock, level_owners: old_level_owners, placed_owners });
                    }
                    entry.reconcile_device_auditions(&devices, remap.as_deref());
                }
                // A fresh world: the old one's retirement ends everything.
                _ => {
                    entry.effects = effects;
                    entry.ending = None;
                    entry.forgotten_runs.clear();
                    entry.auditions.clear();
                }
            }
            entry.deleted = deleted;
            entry.game = Some(plan.plan.game);
            // The host's last values reach the new clock's runs (values
            // that arrived while the plan was read).
            for ((owner, child), functions) in entry.functions_seen.iter() {
                entry.effects.set_scales(*owner, child, functions);
            }
            let mut inputs = owner_inputs_with(&plan.plan, &silent_roots);
            let standalone = plan.plan.owners.iter().any(|o| matches!(o.locator, OwnerLocator::Standalone { .. }));
            let scale_functions = entry.effects.scale_functions();
            add_effect_scale_functions(&mut inputs, &scale_functions, standalone, &plan.plan, &silent_roots);
            entry.level_frame_cache = level_animations.is_some().then(|| LevelFrameCache::new(&plan.plan, &silent_roots, scale_functions));
            entry.inputs = Arc::new(inputs);
            entry.inputs_revision += 1;
            entry.devices = devices;
            entry.silent_roots = silent_roots;
            let (level_id, clips) = level_animations.map_or_else(|| (None, HashMap::new()), |(id, clips)| (Some(id), clips));
            let level_changed = level_id != entry.level_id;
            entry.level_id = level_id;
            entry.object_clips = Arc::new(clips);
            let history = std::mem::take(&mut entry.requested_history);
            let edits = if level_changed && replace == Replace::Reconcile {
                entry.level_rows.as_ref().zip(level_rows.as_ref())
                    .map_or_else(Vec::new, |(old, new)| old.edits_to(new, &history))
            } else {
                Vec::new()
            };
            entry.level_rows = level_rows;
            match (entry.world.take(), replace) {
                (Some(mut world), Replace::Reconcile) => {
                    let audition_owners = (!entry.animation_auditions.is_empty()).then(|| world.placed_owner_ids().collect());
                    let batch = world.reconcile_with_edits(Arc::clone(&plan.plan), &edits);
                    // The kept clock will not report the end of a run it
                    // was never told lost its owner (an owner the plan
                    // dropped for another reason than a deletion, a run a
                    // device edge or cue started on it): its detached
                    // loops stop now instead of playing forever, and the
                    // clock silences the run (no `InvalidOwner` noise).
                    let mut forgotten = None;
                    let mut interrupted = None;
                    if let Some(entry) = self.worlds.get_mut(&key) {
                        if let Some(owners) = audition_owners {
                            interrupted = Some(reconcile_animation_auditions(
                                &mut entry.animation_auditions, &owners, &mut world, &entry.object_clips,
                                level_changed.then_some(edits.as_slice()),
                            ));
                        }
                        if clock_kept {
                            let PlaybackWorld { effects, ending, forgotten_runs, .. } = &mut *entry;
                            forgotten = Some(forget_unanswered_effect_runs(&mut world, effects, ending.as_ref().map(|end| &end.clock), forgotten_runs));
                        }
                        entry.world = Some(world);
                    }
                    self.submit(batch);
                    if let Some(interrupted) = interrupted {
                        self.submit(interrupted);
                    }
                    if let Some(forgotten) = forgotten {
                        self.submit(forgotten);
                    }
                }
                (old, _) => {
                    if let Some(old) = old {
                        self.retire_world(old);
                    }
                    let id = self.slots.allocate();
                    // Its title before its first batch (`Outbox::name`).
                    if self.runtime.is_some() {
                        self.outbox.name(id, plan.plan.game);
                    }
                    if let Some(entry) = self.worlds.get_mut(&key) {
                        entry.world = Some(SoundWorld::new(id, Arc::clone(&plan.plan)));
                        // Another scene's objects: their auditions are moot.
                        entry.animation_auditions.clear();
                        entry.posed_units.clear();
                        // The new world takes the current pause and gain.
                        entry.installed = false;
                        entry.applied_pause = None;
                        entry.applied_gain = None;
                    }
                }
            }
            // The weapons the plan holds in a unit's hands are readied by
            // it (`weapon_holders`); a weapon no longer held left the plan
            // and retires with it.
            if let Some(world) = self.worlds.get_mut(&key).and_then(|entry| entry.world.as_mut()) {
                for (weapon, holder) in weapon_holders(&plan.plan) {
                    world.set_weapon_holder(&weapon, holder);
                }
            }
        }
    }

    fn advance_tick(&mut self, tick: &SceneTick, now: f64, prefs: &SceneSoundPrefs) {
        let Some(entry) = self.worlds.get_mut(&tick.key) else { return };
        if !entry.accepts_tick(tick.source) {
            if matches!(tick.source, SceneTickSource::Level(None)) {
                entry.last_seen = now;
                entry.explicit_pause = true;
            }
            return;
        }
        entry.last_seen = now;
        entry.explicit_pause = tick.paused;
        if let Some(batch) = entry.remove_animation_auditions(&tick.removed) {
            self.submit(batch);
        }
        self.advance(tick, prefs);
    }

    fn advance(&mut self, tick: &SceneTick, prefs: &SceneSoundPrefs) {
        let Some(entry) = self.worlds.get_mut(&tick.key) else { return };
        let pose_pending = entry.pose_pending();
        let Some(world) = entry.world.as_mut() else { return };
        let frame_cache = entry.level_frame_cache.as_ref()
            .filter(|_| !blam_render::render::render::frame_caches_off("campaign_audio"));
        let mut events = StepEvents::default();
        // A replaced clock's cancelled runs end first (their instances may
        // be the new clock's too: the end goes before a start).
        if let Some(ending) = entry.ending.take() {
            ending.events(&tick.step, world, &entry.level_owners, &mut events);
        }
        // Owners the host deleted this step: their effect runs stop, or
        // under Halo 4 / H2AMP detach (`EffectClock::remove_owner`, a
        // child's by its runs).
        cancel_removed(&mut entry.effects, world.plan(), &entry.silent_roots, &tick.removed);
        // The host's function values this step: the attachment runs' A.
        apply_effect_scales(&mut entry.effects, &mut entry.functions_seen, world.plan(), &entry.silent_roots, (tick.owners.as_slice(), tick.nested_functions.as_slice()), frame_cache.map(|cache| &cache.scale_targets));
        entry.effects.events(&tick.step, &mut events);
        // Device auditions (preview overrides), while the world runs. A
        // placed machine's audition also moves its door occluders over the
        // same travel (`ObstructionWorld::set_machine_position`; h3-moving.md:
        // the sound's door word follows the position that drives the
        // motion), so obstruction follows the door.
        if !tick.paused {
            let game = world.plan().game;
            let obstruction = world.plan().obstruction.clone();
            let rate = f64::from(tick.step.tick_rate.max(1.0));
            for audition in &mut entry.auditions {
                audition.edges(&tick.step, &mut events);
                if audition.child.is_empty()
                    && let Some(obstruction) = obstruction.as_deref()
                    && let Some(position) = audition.position_at(tick.step.to.0 as f64, rate)
                {
                    obstruction.set_machine_position(game, audition.owner, position);
                }
            }
            entry.auditions.retain(|audition| !audition.done());
        }
        // Every step goes through the cue clock, cues or not, so the next
        // one knows where it began.
        let start = {
            let plan = Arc::clone(world.plan());
            let graph = if matches!(tick.clip, ClipMotion::None) {
                None
            } else {
                plan.owners.iter().find(|owner| matches!(owner.locator, OwnerLocator::Standalone { .. })).and_then(|owner| owner.animation_graph.clone())
            };
            let sounds = graph.as_deref().and_then(|graph| plan.animation_sounds.get(&graph.to_ascii_lowercase()).map(|sounds| (sounds.as_ref(), graph)));
            host_clip_cues(&mut entry.cues, &tick.step, &tick.clip, world.settings().frame_audition, sounds, plan.game, &mut events)
        };
        // Placed objects' animation auditions (preview overrides): each
        // clip's travel this step, its cues on its own object.
        if !entry.animation_auditions.is_empty() {
            let plan = Arc::clone(world.plan());
            for audition in &mut entry.animation_auditions {
                if let Some(pose) = &mut audition.scripted {
                    if pose_pending {
                        pose.hold();
                        continue;
                    }
                    match pose.ready() {
                        Ok(true) => {}
                        Ok(false) => continue,
                        Err(error) => {
                            let note = format!("{}: scripted animation unavailable: {error}", audition.clip.name);
                            if !entry.notes.contains(&note) {
                                entry.notes.push(note);
                            }
                            audition.done = true;
                            continue;
                        }
                    }
                }
                if tick.paused {
                    continue;
                }
                let Some(clip) = audition.travel(tick.step.seconds()) else { continue };
                let before = events.events.len();
                if let Some(sounds) = plan.animation_sounds.get(&audition.graph.to_ascii_lowercase()) {
                    if audition.scripted.is_some() {
                        clip_cues_exact(audition.owner, sounds, &audition.clip, &clip, &tick.step, start, plan.game, &mut events);
                    } else {
                        clip_cues_for(audition.owner, sounds, &audition.graph, &clip, &tick.step, Some(start), plan.game, &mut events);
                    }
                }
                if let Some(pose) = &mut audition.scripted {
                    pose.advanced(&clip, events.events.len() != before);
                }
            }
        }
        // A terminating audition still supplies the pose for its final cues.
        let poses = scripted_pose::poses(world, &entry.inputs, &entry.animation_auditions, &mut entry.posed_units, &tick.owners);
        entry.animation_auditions.retain(|audition| !audition.done());
        events.sort();
        // The variant children's and held weapons' values (a silent
        // intermediate child's included), read at this step's function
        // resolution.
        for (locator, values) in &tick.nested_functions {
            world.set_object_functions(locator, values);
        }
        // A skipped root's variant children miss the refresh with it.
        let skipped = match frame_cache {
            Some(cache) if cache.skipped_children.is_empty() => Cow::Borrowed(tick.skipped.as_slice()),
            Some(cache) => skipped_with_children(&tick.skipped, || cache.skipped_children.iter().map(|(row, locator)| (*row, locator))),
            None => skipped_with_children(&tick.skipped, || skipped_child_rows(world.plan(), &entry.silent_roots)),
        };
        let input = SoundStep {
            step: tick.step,
            listener: tick.listener,
            listener_teleported: tick.listener_teleported,
            listener_cluster: tick.listener_cluster,
            weather: tick.weather,
            // ODST's rain flag: the card's override, else the level's own
            // (the host's `raining`), else unknown (dry).
            raining: prefs.raining.resolve(tick.raining),
            // The listener's medium: the card's override, else the world
            // finds it in the level's water (`listener_underwater`).
            underwater: prefs.listener_underwater.resolve(None),
            owners: &poses,
            removed: &tick.removed,
            // Host activation (reach-expiry.md). CE also checks the
            // observer's sound PAS against the placed object's root.
            skipped: &skipped,
            events: &events,
        };
        // Effects the step's events name (an animation effect cue, a device
        // edge, a footstep's effect slot) start on the effect clock as they
        // are asked, and their onsets inside this step play in it, at the
        // cue's tick (`SoundWorld::advance_with`).
        let mut missing = Vec::new();
        let step = tick.step;
        let times = &entry.device_effects;
        let effects = &mut entry.effects;
        let batch = world.advance_with(&input, &mut |requests| start_device_effects_in_step(effects, requests, times, &step, &mut missing));
        // Anything left (none with `advance_with`) starts for the next step.
        missing.extend(start_device_effects(&mut entry.effects, world.take_device_effects(), &entry.device_effects, tick.step.tick_rate));
        for effect in missing {
            let note = format!("effect {effect}: its times did not read; it plays no sound");
            if !entry.notes.contains(&note) {
                entry.notes.push(note);
            }
        }
        entry.installed = true;
        self.submit(batch);
    }

    /// Suspend every world but the focused one, freeze the explicitly
    /// paused, and give the audible one the scene volume.
    fn apply_controls(&mut self, prefs: &SceneSoundPrefs) {
        let gain = prefs.bus_gain_db();
        let mut batches = Vec::new();
        for (key, entry) in &mut self.worlds {
            if !entry.installed {
                continue;
            }
            let Some(world) = entry.world.as_mut() else { continue };
            let audible = self.focus.as_ref() == Some(key);
            let paused = entry.explicit_pause || !audible;
            let mut batch = None;
            // The inputs a live world takes without a new plan (Player
            // controlled, frame audition): FIXES.md tier 1 #16, resent on
            // every toggle.
            let wanted = prefs.live_settings(world.settings());
            let resend = wanted != *world.settings();
            if resend {
                world.set_settings(wanted);
            }
            if entry.applied_pause != Some(paused) {
                entry.applied_pause = Some(paused);
                batch = Some(world.set_paused(paused));
            }
            // The switches the change queued go now, paused or not (any
            // batch of the world's carries them).
            if resend && batch.is_none() {
                batch = Some(world.feedback(&[]));
            }
            if audible && entry.applied_gain != Some(gain) {
                entry.applied_gain = Some(gain);
                // Into a batch of the world's own (its sequence), never one
                // made here: the session refuses an out-of-order batch.
                let batch = batch.get_or_insert_with(|| world.feedback(&[]));
                for bus in SCENE_BUSES {
                    batch.push(SoundOp::SetBusGain { bus, gain_db: gain, ramp_ms: BUS_RAMP_MS });
                }
            }
            if let Some(batch) = batch {
                batches.push(batch);
            }
        }
        for batch in batches {
            self.submit(batch);
        }
    }

    fn publish_views(&self, hub: &SceneAudioHub) {
        let control = self.runtime.as_ref().map(|runtime| &runtime.control);
        let views: HashMap<PlaybackKey, SceneView> = self
            .worlds
            .iter()
            .map(|(key, entry)| {
                let session = entry.world.as_ref().and_then(|world| control.and_then(|control| control.snapshot(world.id())));
                let audible = self.focus.as_ref() == Some(key);
                let view = SceneView {
                    world: entry.world.as_ref().map(SoundWorld::id),
                    level_id: entry.level_id,
                    game: entry.game,
                    snapshot: entry.world.as_ref().map(SoundWorld::snapshot).unwrap_or_default(),
                    counts: session.as_ref().map(|s| s.counts),
                    peak: session.as_ref().map_or(0.0, |s| s.peak),
                    audible,
                    paused: entry.explicit_pause || !audible,
                    preparing: entry.requested.is_some(),
                    error: entry.error.clone(),
                    notes: entry.notes.clone(),
                    footstep_materials: entry.footstep_materials.clone(),
                    inputs: Arc::clone(&entry.inputs),
                    inputs_revision: entry.inputs_revision,
                    functions: OwnerFunctionSnapshot { values: Arc::clone(&entry.functions_seen), level_owners: Arc::clone(&entry.level_owners) },
                    devices: entry.devices.clone(),
                    pinned: self.pinned.as_ref() == Some(key),
                    markers: entry.markers.clone(),
                    reach_weather: entry.reach_weather.clone(),
                    rest_functions: entry.rest_functions.clone(),
                    object_clips: Arc::clone(&entry.object_clips),
                    animation_owners: Arc::new(entry.world.iter().flat_map(|world| world.placed_owner_ids())
                        .filter(|(row, _)| entry.object_clips.contains_key(row)).collect()),
                    ready_pose_stamp: entry.ready_pose_stamp(),
                    animation_auditions: entry.animation_auditions.iter().map(|a| {
                        let action = match &a.scripted {
                            Some(pose) if pose.loading() => "Loading",
                            Some(_) => "Playing as scripted:",
                            None => "Playing",
                        };
                        (a.owner, format!("{action} {}", a.clip.name))
                    }).collect(),
                    underwater: entry.world.as_ref().is_some_and(SoundWorld::listener_is_underwater),
                };
                (key.clone(), view)
            })
            .collect();
        // Output recovery's state first: without an output nothing else
        // is heard.
        let status = self.recovery.status().or_else(|| self.status.clone());
        let exhausted = self.recovery.exhausted();
        hub.with(|hub| {
            hub.views = views;
            hub.status = status;
            hub.output_exhausted = exhausted;
        });
    }
}

// ---------------------------------------------------------------------------
// The card section

/// The "Scene sound" section of a Sound card: the toggle, the preview
/// settings and what the world of `key` is doing (spec §10.3, compact).
pub(in crate::app) fn draw_scene_sound(ui: &mut egui::Ui, key: Option<&PlaybackKey>, game: Option<GameId>) {
    let ctx = ui.ctx().clone();
    // The world's own game when the caller does not know it.
    let game = game.or_else(|| key.and_then(|key| view(&ctx, key)).and_then(|view| view.game));
    let mut prefs = prefs(&ctx);
    let before = prefs.clone();
    let small = |ui: &mut egui::Ui, text: &str| {
        ui.label(egui::RichText::new(text).small().weak());
    };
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
        let materials = key.and_then(|key| view(&ctx, key)).map(|view| view.footstep_materials).unwrap_or_default();
        let shown = prefs.footstep_material.clone().unwrap_or_else(|| "(none)".to_owned());
        egui::ComboBox::from_label("Footstep material").selected_text(shown).show_ui(ui, |ui| {
            ui.selectable_value(&mut prefs.footstep_material, None, "(none)");
            for material in &materials {
                ui.selectable_value(&mut prefs.footstep_material, Some(material.clone()), material.as_str());
            }
        });
        // The listener's medium: Halo 3, ODST and Reach have one.
        if matches!(game, Some(GameId::Halo3 | GameId::Halo3Odst | GameId::HaloReach)) {
            override_combo(ui, "scene-sound-underwater", "Listener underwater", &mut prefs.listener_underwater, "the camera in the level's water")
                .on_hover_text("Preview override: whether the listener is underwater (the class underwater gains, the propagation's bed, ducking and room, its entry and exit sounds). Automatic finds the camera in the level's water volumes; a standalone object is dry.");
        }
        if game == Some(GameId::Halo3Odst) {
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
    let Some(view) = key.and_then(|key| view(&ctx, key)) else {
        small(ui, "Waiting for the scene's sound plan…");
        return;
    };
    if let Some(error) = &view.error {
        ui.label(egui::RichText::new(error).small().color(ui.visuals().error_fg_color));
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
    if let Some(key) = key {
        let mut pinned = view.pinned;
        if ui
            .baboon_checkbox(&mut pinned, "Pin listener")
            .on_hover_text("Keep this tab's scene audible while other tabs have focus, until unpinned or the tab closes.")
            .changed()
        {
            set_pinned(&ctx, key, pinned);
        }
        if !view.devices.is_empty() {
            egui::CollapsingHeader::new(format!("Audition device ({})", view.devices.len())).id_salt(("scene-sound-devices", world.slot, world.generation)).show(ui, |ui| {
                small(ui, &format!("Preview override: plays the edges an open or close would make, arriving when the device would: its authored position transition and acceleration times as the engine moves it (the transition time alone, travelled evenly, where the acceleration time did not read; {DEVICE_AUDITION_TRAVEL_SECONDS} s where neither did); a device with an authored delay waits it first, firing its delay sound ({DEVICE_AUDITION_DELAY_SECONDS} s where the delay did not read)."));
                for (index, device) in view.devices.iter().enumerate().take(200) {
                    ui.horizontal(|ui| {
                        ui.push_id(("scene-sound-device", index), |ui| {
                            if ui.small_button("Open").clicked() {
                                audition_device(&ctx, key, &view, device, true);
                            }
                            if ui.small_button("Close").clicked() {
                                audition_device(&ctx, key, &view, device, false);
                            }
                            let wait = device_wait_seconds(device.delay_s, device.delay);
                            let delay = match (wait > 0.0, device.delay) {
                                (true, true) => format!(" (waits {wait:.2} s, delay sound)"),
                                (true, false) => format!(" (waits {wait:.2} s)"),
                                (false, true) => " (delay sound, no wait)".to_owned(),
                                (false, false) => String::new(),
                            };
                            let travel = match device.travel_s {
                                Some(_) => format!(", travels {:.2} s", device.travel_seconds()),
                                None => String::new(),
                            };
                            ui.label(egui::RichText::new(format!("{} {}{delay}{travel}", device.owner, device.label)).small());
                        });
                    });
                }
            });
        }
    }
    let snapshot = &view.snapshot;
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
        if recent.iter().any(|outcome| outcome.reason == blam_sim::sound::sound_commands::SilenceReason::InputUnavailable) {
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
    if !view.notes.is_empty() {
        egui::CollapsingHeader::new(format!("Notes ({})", view.notes.len())).id_salt(("scene-sound-notes", world.slot, world.generation)).show(ui, |ui| {
            for note in view.notes.iter().take(100) {
                small(ui, note);
            }
        });
    }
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

/// The scenario Sound card's "Audition animation" (a preview override, spec
/// §10.2): for the selected placed object (`object`, its `Level::objects`
/// index) whose animation graph has cues, pick a clip and play it through
/// its cues in `key`'s world ([`AnimationAudition`]); the level itself
/// plays no clip.
pub(in crate::app) fn draw_animation_audition(
    ui: &mut egui::Ui, key: &PlaybackKey, object: Option<u32>, level_id: Option<u64>, pose_stamp: Option<u64>,
) {
    let ctx = ui.ctx().clone();
    if !prefs(&ctx).enabled {
        return;
    }
    let Some(view) = view(&ctx, key) else { return };
    let scripted_ready = pose_stamp.is_some() && view.ready_pose_stamp == pose_stamp
        && !hub(&ctx).with(|hub| hub.changed.iter().any(|change| change.kit == key.kit && (change.pose_inputs || change.anything)));
    let small = |ui: &mut egui::Ui, text: &str| {
        ui.label(egui::RichText::new(text).small().weak());
    };
    egui::CollapsingHeader::new("Audition animation").id_salt(("scene-sound-animation", key.key.as_str())).show(ui, |ui| {
        small(ui, "Preview override: plays a clip of the selected object's animation graph through its sound and effect cues (the level plays no clip by itself).");
        let Some(level_id) = level_id.filter(|&id| view.level_id == Some(id)) else {
            small(ui, "Awaiting the sound plan for this level.");
            return;
        };
        let Some(object) = object else {
            small(ui, "Select a placed object to audition its clips.");
            return;
        };
        let Some((clips, owner)) = view.object_clips.get(&object).zip(view.animation_owners.get(&object)) else {
            small(ui, "The selected object's animation graph has no sound, effect or footstep cue (or it has no graph).");
            return;
        };
        let id = egui::Id::unique(("scene-sound-animation-clip", key.key.as_str(), view.world, owner));
        let (selection, mut looping) = ui.ctx().data(|data| data.get_temp::<(Option<ClipChoice>, bool)>(id)).unwrap_or_default();
        let mut chosen = selection.as_ref().and_then(|selection| selection.index(&clips.clips)).unwrap_or(0);
        let shown = clips.clips.get(chosen).map_or_else(String::new, |clip| format!("{} ({} frames)", clip.name, clip.frame_count));
        egui::ComboBox::from_id_salt(("scene-sound-animation-pick", id)).selected_text(shown).show_ui(ui, |ui| {
            for (index, clip) in clips.clips.iter().enumerate().take(500) {
                ui.selectable_value(&mut chosen, index, format!("{} ({} frames)", clip.name, clip.frame_count));
            }
        });
        ui.baboon_checkbox(&mut looping, "Loop");
        let selection = clips.clips.get(chosen).map(ClipChoice::from);
        ui.ctx().data_mut(|data| data.insert_temp(id, (selection, looping)));
        let playing = view.animation_auditions.iter().find(|(owner, _)| *owner == object).map(|(_, clip)| clip.clone());
        ui.horizontal_wrapped(|ui| {
            let play = ui.small_button("Play").clicked();
            let scripted = clips.scripted_location && clips.scripted_source.is_some()
                && ui.add_enabled(scripted_ready, egui::Button::new("Play as scripted").small())
                    .on_disabled_hover_text("Awaiting the sound plan for the current animation inputs.")
                    .on_hover_text("Sample this unit's sound markers in Halo 2's user_animation state. The visible model stays in its level pose.")
                    .clicked();
            if (play || scripted)
                && let Some(clip) = clips.clips.get(chosen)
            {
                let mut audition = AnimationAudition::new(object, clips.graph.clone(), clip.clone(), looping);
                if scripted && let Some(source) = &clips.scripted_source {
                    audition.scripted = Some(Box::new(scripted_pose::Playback::start(&ctx, Arc::clone(source), clips.variant.clone(), clip.clone())));
                }
                request_animation(&ctx, key, &view, level_id, AnimationRequest::Play(audition));
            }
            if playing.is_some() && ui.small_button("Stop").clicked() {
                request_animation(&ctx, key, &view, level_id, AnimationRequest::Stop(object));
            }
        });
        if let Some(clip) = playing {
            small(ui, &clip);
        }
    });
}

/// A display index only identifies a clip within one plan's filtered list.
#[derive(Clone)]
struct ClipChoice {
    graph: String,
    animation: u16,
    name: String,
}

impl From<&AnimationClip> for ClipChoice {
    fn from(clip: &AnimationClip) -> Self {
        Self { graph: clip.graph.clone(), animation: clip.animation, name: clip.name.clone() }
    }
}

impl ClipChoice {
    fn index(&self, clips: &[AnimationClip]) -> Option<usize> {
        clips.iter().position(|clip| clip.animation == self.animation
            && clip.name == self.name && clip.graph.eq_ignore_ascii_case(&self.graph))
    }
}

/// One thing the session forgets ([`invalidation_targets`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) enum Invalidation {
    /// The recordings stamped `source` (and `tag`, when named):
    /// `AudioControl::invalidate`.
    Media { source: String, tag: Option<String> },
    /// One language's FMOD bank (`<language>.fsb` or its `.fsb.info`) of
    /// `source`: only the clips read from it and the misses planned for it
    /// (`AudioControl::invalidate_language_bank`; `sfx.fsb` and the other
    /// languages keep theirs, odst-chunk-cache.md).
    LanguageBank { source: String, language: String },
}

/// The language a changed FMOD bank file is (`<language>.fsb`,
/// `<language>.fsb.info`), lower case; `None` for `sfx.fsb` (shared by
/// every language) and anything else.
pub(in crate::app) fn language_bank_of(path: &std::path::Path) -> Option<String> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let stem = name.strip_suffix(".fsb.info").or_else(|| name.strip_suffix(".fsb"))?;
    (!stem.is_empty() && stem != "sfx").then(|| stem.to_owned())
}

/// What the session forgets when `paths` under the kit whose tags folder is
/// `tags_root` changed, as the media stamps name it (`ResourceStamp`: the
/// tags folder's display path, and a sound tag's path without its
/// extension, `\`-separated). A sound tag names only its own recordings; a
/// language's FMOD bank only what was read from it
/// ([`Invalidation::LanguageBank`]); `sfx.fsb`, a Wwise bank or package, or
/// an unknown change (`anything`) every recording of the kit (`tag`
/// `None`), as which tags read such a file is not known here.
pub(in crate::app) fn invalidation_targets(tags_root: &std::path::Path, paths: &[PathBuf], anything: bool) -> Vec<Invalidation> {
    let source = tags_root.display().to_string();
    let mut out: Vec<Invalidation> = Vec::new();
    let mut whole = anything;
    for path in paths {
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        let tag = matches!(extension.as_str(), "sound" | "sound_looping")
            .then(|| path.strip_prefix(tags_root).ok())
            .flatten()
            .and_then(|relative| relative.to_str())
            .map(tag_path_of);
        let target = match (tag, language_bank_of(path)) {
            (Some(tag), _) => Invalidation::Media { source: source.clone(), tag: Some(tag) },
            (None, Some(language)) => Invalidation::LanguageBank { source: source.clone(), language },
            (None, None) => {
                whole = true;
                continue;
            }
        };
        if !out.contains(&target) {
            out.push(target);
        }
    }
    if whole {
        return vec![Invalidation::Media { source, tag: None }];
    }
    out
}

/// Tell the session what changed ([`Invalidation`]; never waits; `false`
/// only when the render thread has stopped).
fn invalidate_media(control: &AudioControl, target: &Invalidation) -> bool {
    match target {
        Invalidation::Media { source, tag } => control.invalidate(source, tag.as_deref()),
        Invalidation::LanguageBank { source, language } => control.invalidate_language_bank(source, language),
    }
}

/// A path's last component.
fn leaf(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::sound::sound_ids::RequestId;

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

    /// Player controlled and frame audition reach a live world without a
    /// new plan; they are not part of the plan's stamp. The plan's own
    /// inputs are kept as the world has them.
    #[test]
    fn live_settings_change_only_the_live_inputs() {
        let stamp = |prefs: &SceneSoundPrefs| {
            let mut hasher = DefaultHasher::new();
            prefs.plan_stamp(&mut hasher);
            hasher.finish()
        };
        let base = SceneSoundPrefs::default();
        let toggled = SceneSoundPrefs { player_controlled: true, frame_audition: true, ..base.clone() };
        assert_eq!(stamp(&base), stamp(&toggled));
        assert_ne!(stamp(&base), stamp(&SceneSoundPrefs { h2_remastered: true, ..base.clone() }));
        let current = SoundSettings { language: Some("french".to_owned()), h2_remastered: true, ..SoundSettings::default() };
        let live = toggled.live_settings(&current);
        assert!(live.player_controlled && live.frame_audition);
        // The first-person view and its arm are live too, and plan nothing.
        let first = SceneSoundPrefs { first_person: true, first_person_arm: FirstPersonArm::Primary, listener_underwater: PreviewOverride::On, raining: PreviewOverride::On, ..base.clone() };
        assert_eq!(stamp(&base), stamp(&first));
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

    fn device_step(from: u64, to: u64) -> Step {
        Step { tick_rate: 30.0, ..step(from, to) }
    }

    /// The audition's events in `s`: motion edges as `(tick, position,
    /// direction)` (+1 opening, −1 closing), the delay cue as `(tick, -1.0,
    /// 0)`.
    fn edges(audition: &mut DeviceAudition, s: &Step) -> Vec<(f64, f32, i8)> {
        use blam_sim::game::world_clock::DeviceMotionEdge;
        let mut out = StepEvents::default();
        audition.edges(s, &mut out);
        out.events
            .iter()
            .map(|e| match e.kind {
                StepEventKind::DeviceMotion { position, edge, .. } => {
                    let direction = match edge {
                        DeviceMotionEdge::OpeningStarted | DeviceMotionEdge::ArrivedOpen => 1,
                        DeviceMotionEdge::ClosingStarted | DeviceMotionEdge::ArrivedClosed => -1,
                    };
                    (e.at.as_ticks(), position, direction)
                }
                StepEventKind::DeviceDelayStarted => (e.at.as_ticks(), -1.0, 0),
                ref other => panic!("{other:?}"),
            })
            .collect()
    }

    /// The door's position over the audition's travel (the occluders'
    /// input): at rest through the wait, linear over the one-second travel,
    /// then arrived.
    #[test]
    fn a_device_audition_moves_the_door_over_its_travel() {
        let mut open = DeviceAudition::new(4, Vec::new(), true, 0.5);
        assert_eq!(open.position_at(10.0, 30.0), None, "not started");
        edges(&mut open, &device_step(10, 12));
        // The wait: 0.5 s at 30 ticks a second, from tick 10 to 25.
        assert_eq!(open.position_at(20.0, 30.0), Some(0.0));
        assert_eq!(open.position_at(40.0, 30.0), Some(0.5));
        assert_eq!(open.position_at(55.0, 30.0), Some(1.0));
        assert_eq!(open.position_at(500.0, 30.0), Some(1.0));
        let mut close = DeviceAudition::new(4, Vec::new(), false, 0.0);
        edges(&mut close, &device_step(0, 1));
        assert_eq!(close.position_at(0.0, 30.0), Some(1.0));
        assert_eq!(close.position_at(15.0, 30.0), Some(0.5));
        assert_eq!(close.position_at(30.0, 30.0), Some(0.0));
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

    fn audition_clip(frame_count: u16, loop_frame: u16) -> AnimationClip {
        AnimationClip { graph: "objects\\thing\\thing".to_owned(), animation: 3, name: "idle".to_owned(), frame_count, loop_frame }
    }

    /// An animation audition travels at the authored rate: a clip that
    /// does not loop completes at its last frame (its terminal frames cross
    /// once, then it is done); a looping one wraps to its loop frame.
    #[test]
    fn an_animation_audition_travels_and_ends_or_wraps() {
        let mut once = AnimationAudition::new(7, "g".to_owned(), audition_clip(10, 0), false);
        let a = once.travel(0.2).unwrap();
        assert_eq!((a.from, a.to, a.ended), (0.0, 0.2 * AUTHORED_TICK_RATE, false));
        let b = once.travel(10.0).unwrap();
        assert!(b.ended && b.loop_frame == b.frame_count, "{b:?}");
        assert!(once.done() && once.travel(1.0).is_none());
        let mut looped = AnimationAudition::new(7, "g".to_owned(), audition_clip(10, 4), true);
        let lap = looped.travel(11.0 / f64::from(AUTHORED_TICK_RATE)).unwrap();
        assert!((lap.to - 11.0).abs() < 1e-3 && !lap.ended && lap.loop_frame == 4.0);
        // 11 frames into a 10-frame clip looping to 4: 4 + (11 − 4) % 6 = 5.
        let next = looped.travel(0.0001).unwrap();
        assert!((next.from - 5.0).abs() < 1e-3, "{next:?}");
        assert!(!looped.done());
        assert!(looped.travel(0.0).is_none(), "no time, no travel");
    }

    /// A placed object's audition puts its cues on its own owner (the
    /// level object), not the standalone root.
    #[test]
    fn audition_cues_go_to_the_auditioned_object() {
        let sounds = AnimationSounds { cues: vec![cue("idle", 2, 0)], ..AnimationSounds::default() };
        let clip = ClipPlay { name: "idle".to_owned(), from: 0.0, to: 4.0, frame_count: 10.0, loop_frame: 0.0, reverse: false, ended: false };
        let mut events = StepEvents::default();
        clip_cues_for(42, &sounds, "objects\\thing\\thing", &clip, &step(0, 4), None, GameId::Halo3, &mut events);
        assert_eq!(events.events.len(), 1);
        assert_eq!(events.events[0].owner, 42);
    }

    /// The card offers a placed object's clips only when its graph has
    /// cues; the standalone root and objects without a graph are left out.
    #[test]
    fn object_clips_are_the_placed_objects_cued_clips() {
        let mut plan = SoundPlan::empty(GameId::Halo3);
        let graph = "objects\\thing\\thing".to_owned();
        let sounds = AnimationSounds { cues: vec![cue("idle", 2, 0)], clips: vec![audition_clip(10, 0), AnimationClip { name: "walk".to_owned(), animation: 4, ..audition_clip(12, 0) }], ..AnimationSounds::default() };
        plan.animation_sounds.insert(graph.clone(), Arc::new(sounds));
        let owner = |locator: OwnerLocator, object: Option<u32>, graph: Option<String>| blam_sim::sound::sound_scene::PlannedOwner { animation_graph: graph, ..planned(locator, object) };
        plan.owners.push(owner(OwnerLocator::Placement { source: "s".to_owned(), kind: blam_sim::objects::object_placement::ObjectType::Machine.into(), block_index: 0 }, Some(5), Some(graph.clone())));
        plan.owners.push(owner(OwnerLocator::Standalone { path: "p".to_owned() }, None, Some(graph.clone())));
        plan.owners.push(owner(OwnerLocator::Placement { source: "s".to_owned(), kind: blam_sim::objects::object_placement::ObjectType::Machine.into(), block_index: 1 }, Some(6), None));
        let clips = object_clips(&plan);
        assert_eq!(clips.len(), 1);
        let five = &clips[&5];
        assert_eq!(five.graph, graph);
        assert_eq!(five.clips.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["idle"], "walk has no cue");
        assert!(!five.scripted_location);

        use blam_sim::objects::object_placement::ObjectType;
        plan.owners[0].kind = Some(ObjectType::Biped.into());
        assert!(!object_clips(&plan)[&5].scripted_location, "only Halo 2 has this tracker branch");
        plan.game = GameId::Halo2;
        assert!(object_clips(&plan)[&5].scripted_location);
        plan.owners[0].kind = Some(ObjectType::Vehicle.into());
        assert!(object_clips(&plan)[&5].scripted_location);
        plan.owners[0].kind = Some(ObjectType::Machine.into());
        assert!(!object_clips(&plan)[&5].scripted_location);
    }

    fn halo2_audition_plan() -> (SoundPlan, AnimationClip) {
        use blam_sim::objects::object_placement::ObjectType;

        let clip = audition_clip(10, 0);
        let mut plan = SoundPlan::empty(GameId::Halo2);
        plan.animation_sounds.insert(clip.graph.clone(), Arc::new(AnimationSounds { cues: vec![cue("idle", 9, 0)], clips: vec![clip.clone()], ..AnimationSounds::default() }));
        for row in 0..4 {
            let locator = OwnerLocator::Placement { source: "scenario".to_owned(), kind: ObjectType::Biped.into(), block_index: row };
            let mut owner = planned(locator, Some(row));
            owner.kind = Some(ObjectType::Biped.into());
            owner.animation_graph = Some(clip.graph.clone());
            owner.transform[9] = row as f32;
            plan.owners.push(owner);
        }
        (plan, clip)
    }

    fn prepared_level(plan: SoundPlan, level: u64, rows: LevelRows) -> PreparedScene {
        let clips = object_clips(&plan);
        PreparedScene {
            plan: Ok(PreparedSoundScene { plan: Arc::new(plan) }), effects: EffectClock::default(),
            notes: Vec::new(), footstep_materials: Vec::new(), markers: None, reach_weather: None,
            deleted: Vec::new(), device_effects: HashMap::new(), device_travel: HashMap::new(),
            silent_roots: SilentRoots::new(), rest_functions: None,
            level_animations: Some((level, clips)), level_rows: Some(rows), level_owners: Default::default(),
        }
    }

    fn split_device_sound_owners(paths: &[&str]) -> LevelSoundOwners {
        use blam_sim::objects::object_placement::ObjectType;
        use blam_sim::scenario::scenario::{MergeSource, PlacementSource};

        let merges = MergeLog {
            sources: paths.iter().map(|path| MergeSource {
                group: "scenario_devices_resource".into(),
                path: (*path).into(),
                blocks: Vec::new(),
            }).collect(),
            ..MergeLog::default()
        };
        // Each resource holds row 0 of the same machine tag, with no authored
        // unique ID. The merged owner is what distinguishes the placements.
        (0..paths.len()).map(|ordinal| LevelSoundOwner::of(&Placement {
            source: PlacementSource::Merged(ordinal as u16),
            kind: ObjectType::Machine,
            block_index: 0,
            definition: Some(TagReference { group: Some(u32::from_be_bytes(*b"mach")), path: "objects\\door".into() }),
            variant: None,
            unique_id: 0,
            name: None,
            position: Default::default(),
            rotation: Default::default(),
            scale: 1.0,
            flags: Default::default(),
            stored_can_attach: Default::default(),
            manual_bsps: Default::default(),
            origin_bsp: None,
            editor_folder: None,
            parent: None,
            change_colors: None,
            device: None,
            multiplayer: None,
            id_source: None,
            bsp_policy: Default::default(),
            bounds: None,
        }, &merges)).collect()
    }

    fn split_device_plan(owners: &LevelSoundOwners, level: u64) -> PreparedScene {
        use blam_sim::sound::game_sound::DeviceSounds;

        let mut plan = SoundPlan::empty(GameId::Halo3Odst);
        for (index, owner) in owners.iter().enumerate() {
            let owner = owner.as_ref().unwrap();
            let EditTag::Merged { path, .. } = &owner.address.tag else { panic!("a split device") };
            let locator = OwnerLocator::Placement { source: path.clone(), kind: owner.address.kind.into(), block_index: owner.address.index };
            let mut device = planned(locator, Some(index as u32));
            device.definition = owner.definition.as_ref().map(|tag| tag.path.clone());
            device.device = Some(DeviceSounds::default());
            plan.owners.push(device);
        }
        let mut prepared = prepared_level(plan, level, LevelRows::test_bipeds((1, level), &[]));
        prepared.level_owners = Arc::clone(owners);
        prepared
    }

    fn accept_split_device_plan(scene: &mut SceneAudio, key: &PlaybackKey, revision: u64, prepared: PreparedScene) {
        scene.worlds.entry(key.clone()).or_default().requested = Some((revision, Replace::Reconcile));
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(PrepareDone { key: key.clone(), revision, result: Ok(prepared) }).unwrap();
        scene.jobs = Some((tx, rx));
        scene.take_plans();
    }

    #[test]
    fn device_auditions_follow_surviving_split_resource_owners_and_reject_old_plan_clicks() {
        let ctx = egui::Context::default();
        let key = PlaybackKey { kit: KitId(1), key: "scenario".into() };
        let mut scene = SceneAudio::default();
        let old = split_device_sound_owners(&["resources\\gone", "Resources/Kept"]);
        accept_split_device_plan(&mut scene, &key, 1, split_device_plan(&old, 10));
        scene.publish_views(&hub(&ctx));
        let old_view = view(&ctx, &key).unwrap();

        audition_device(&ctx, &key, &old_view, &old_view.devices[0], true);
        audition_device(&ctx, &key, &old_view, &old_view.devices[1], false);
        let clicks = hub(&ctx).with(|hub| std::mem::take(&mut hub.auditions));
        let entry = scene.worlds.get_mut(&key).unwrap();
        for (_, world, revision, audition) in clicks {
            entry.accept_device_audition(world, revision, audition);
        }
        assert_eq!(entry.auditions.len(), 2);
        assert_eq!(edges(&mut entry.auditions[1], &device_step(3, 4)).len(), 1, "the surviving door began moving");

        audition_device(&ctx, &key, &old_view, &old_view.devices[0], false);
        let [(_, world, revision, stale)] = <[_; 1]>::try_from(hub(&ctx).with(|hub| std::mem::take(&mut hub.auditions))).unwrap();
        let new = split_device_sound_owners(&["resources\\kept", "resources\\replacement"]);
        accept_split_device_plan(&mut scene, &key, 2, split_device_plan(&new, 11));
        let entry = scene.worlds.get_mut(&key).unwrap();
        assert_eq!(entry.world.as_ref().unwrap().id(), world, "the sound world was reconciled");
        entry.accept_device_audition(world, revision, stale);
        let [survivor] = entry.auditions.as_slice() else { panic!("only the surviving door's motion carries over") };
        assert_eq!((survivor.owner, survivor.open, survivor.start, survivor.emitted), (0, false, Some(3.0), 1));

        scene.publish_views(&hub(&ctx));
        let new_view = view(&ctx, &key).unwrap();
        audition_device(&ctx, &key, &new_view, &new_view.devices[1], true);
        let [(_, world, revision, current)] = <[_; 1]>::try_from(hub(&ctx).with(|hub| std::mem::take(&mut hub.auditions))).unwrap();
        scene.worlds.get_mut(&key).unwrap().accept_device_audition(world, revision, current);
        accept_split_device_plan(&mut scene, &key, 3, split_device_plan(&new, 11));
        let auditions = &scene.worlds[&key].auditions;
        assert_eq!(auditions.iter().map(|a| (a.owner, a.open, a.emitted)).collect::<Vec<_>>(), [(0, false, 1), (1, true, 0)]);
    }

    #[test]
    fn identical_effect_clock_rows_do_not_transfer_to_replaced_split_resource_owners() {
        let ctx = egui::Context::default();
        let key = PlaybackKey { kit: KitId(1), key: "scenario".into() };
        let mut scene = SceneAudio::default();
        let old = split_device_sound_owners(&["resources\\gone", "Resources/Kept"]);
        let new = split_device_sound_owners(&["resources\\kept", "resources\\replacement"]);
        let effects = |values: &OwnerFunctions| {
            let mut effects = EffectClock::default();
            for row in 0..2 {
                let running = blam_sim::effects::effects::times::EffectTimes::of_events(&[([0.0, 0.0], [5.0, 5.0])], false);
                effects.push_scaled_by(row, Vec::new(), "effects\\hum", 0, running, host_scale(values, row, &[], Some("hum")).or(Some(0.25)), "hum");
            }
            effects
        };
        let mut initial = split_device_plan(&old, 10);
        initial.effects = effects(&OwnerFunctions::new());
        accept_split_device_plan(&mut scene, &key, 1, initial);
        let entry = scene.worlds.get_mut(&key).unwrap();
        let world = entry.world.as_mut().unwrap();
        world.install(TickTime::at(Tick(0)));
        let old_owners: HashMap<_, _> = world.placed_owner_ids().collect();
        entry.functions_seen = Arc::new([
            ((0, Vec::new()), vec![("hum".into(), 0.5)]),
            ((1, Vec::new()), vec![("hum".into(), 0.75)]),
        ].into());
        let mut clock = WorldClock::new(60.0);
        let mut started = StepEvents::default();
        entry.effects.events(&clock.advance_ticks(2), &mut started);
        assert_eq!(started.events.iter().filter(|event| matches!(event.kind, StepEventKind::EffectStarted { .. })).count(), 2);
        scene.publish_views(&hub(&ctx));

        let seed = owner_functions_of(&ctx, &key).for_owners(&new);
        assert_eq!(host_scale(&seed, 0, &[], Some("hum")), Some(0.75));
        assert_eq!(host_scale(&seed, 1, &[], Some("hum")), None);
        let mut replacement = split_device_plan(&new, 11);
        replacement.effects = effects(&seed);
        let entry = scene.worlds.get_mut(&key).unwrap();
        assert!(entry.effects.attachments().eq(replacement.effects.attachments()), "identical clock addresses alone cannot prove ownership");
        Arc::make_mut(&mut entry.functions_seen).get_mut(&(1, Vec::new())).unwrap()[0].1 = 0.875;
        accept_split_device_plan(&mut scene, &key, 2, replacement);

        let entry = scene.worlds.get_mut(&key).unwrap();
        let world = entry.world.as_ref().unwrap();
        let new_owners: HashMap<_, _> = world.placed_owner_ids().collect();
        assert_eq!(new_owners[&0], old_owners[&1], "reconciliation retained the moved door's owner ID");
        assert_ne!(new_owners[&1], old_owners[&0], "the replacement door has a new owner ID");
        assert_eq!(host_scale(&entry.functions_seen, 0, &[], Some("hum")), Some(0.875), "the latest value follows the surviving owner");
        assert_eq!(host_scale(&entry.functions_seen, 1, &[], Some("hum")), None);
        let step = clock.advance_ticks(2);
        let mut ended = StepEvents::default();
        entry.ending.take().expect("the stale clock must end").events(&step, world, &entry.level_owners, &mut ended);
        assert!(ended.events.iter().any(|event| event.owner == 0 && matches!(event.kind, StepEventKind::EffectEnded { instance: 1, cancelled: true, .. })), "the survivor's old run ends at its new address");
        let mut started = StepEvents::default();
        entry.effects.events(&step, &mut started);
        assert_eq!(started.events.iter().filter_map(|event| match &event.kind {
            StepEventKind::EffectStarted { scale, .. } => Some((event.owner, *scale)),
            _ => None,
        }).collect::<Vec<_>>(), [(0, Some(0.875)), (1, Some(0.25))]);

        entry.effects.start_effect_with(0, Vec::new(), "effects\\edge", times(), TickTime::at(Tick(4)), 60.0);
        let added = split_device_sound_owners(&["resources\\kept", "resources\\replacement", "resources\\unrelated"]);
        let mut compatible = split_device_plan(&added, 12);
        compatible.effects = effects(&OwnerFunctions::new());
        accept_split_device_plan(&mut scene, &key, 3, compatible);
        let entry = &scene.worlds[&key];
        assert!(entry.ending.is_none(), "the attachment owners still address the same rows");
        assert!(entry.effects.attachments().any(|(_, _, effect, _)| effect == "effects\\edge"), "the compatible clock kept the live edge run");
    }

    #[test]
    fn delete_undo_with_a_superseded_plan_keeps_the_audition_on_its_unit() {
        use blam_sim::objects::object_placement::ObjectType;

        let (mut plan, clip) = halo2_audition_plan();
        plan.owners.truncate(2);
        let mut world = SoundWorld::new(WorldId::default(), Arc::new(plan.clone()));
        world.install(TickTime::at(Tick(0)));
        let owners: HashMap<_, _> = world.placed_owner_ids().collect();
        assert_ne!(owners[&0], owners[&1], "two placements of the same biped");
        let kind = ObjectType::Biped.into();
        let deleted = RowEdit::Deleted { source: "scenario".into(), kind, block_index: 0 };
        let inserted = RowEdit::Inserted { source: "scenario".into(), kind, block_index: 0 };
        let history = vec![
            LevelRowTransition { before: (1, 1), after: (1, 2), edits: vec![deleted.clone()] },
            LevelRowTransition { before: (1, 2), after: (1, 3), edits: vec![inserted.clone()] },
        ];
        let original = LevelRows::test_bipeds((1, 1), &[10, 11]);
        let intermediate = LevelRows::test_bipeds((1, 2), &[11]);
        let restored = LevelRows::test_bipeds((1, 3), &[10, 11]);
        assert_eq!(original.edits_to(&intermediate, &history), [deleted]);
        assert_eq!(intermediate.edits_to(&restored, &history), [inserted]);
        assert!(original.edits_to(&restored, &history[..1]).is_empty(), "an unrecorded undo cannot complete the remap");
        let wrong_row = LevelRows::test_bipeds((1, 2), &[10]);
        assert!(original.edits_to(&wrong_row, &history).is_empty(), "the survivor must also match the loaded row identity");

        let (pose_tx, pose_rx) = std::sync::mpsc::channel();
        let mut audition = AnimationAudition::new(1, clip.graph.clone(), clip, true);
        audition.scripted = Some(Box::new(scripted_pose::Playback::waiting(None, None, pose_rx)));
        let key = PlaybackKey { kit: KitId(1), key: "scenario".into() };
        let mut scene = SceneAudio::default();
        scene.worlds.insert(key.clone(), PlaybackWorld {
            world: Some(world), level_id: Some(10), level_rows: Some(original),
            animation_auditions: vec![audition], requested: Some((3, Replace::Reconcile)),
            requested_history: history, ..PlaybackWorld::default()
        });
        let mut intermediate_plan = plan.clone();
        intermediate_plan.owners.remove(0);
        intermediate_plan.owners[0].locator = OwnerLocator::Placement { source: "scenario".into(), kind, block_index: 0 };
        intermediate_plan.owners[0].level_object = Some(0);
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(PrepareDone { key: key.clone(), revision: 2, result: Ok(prepared_level(intermediate_plan, 11, intermediate)) }).unwrap();
        tx.send(PrepareDone { key: key.clone(), revision: 3, result: Ok(prepared_level(plan, 12, restored)) }).unwrap();
        scene.jobs = Some((tx, rx));
        scene.take_plans();
        let entry = &scene.worlds[&key];
        assert!(entry.error.is_none());
        assert_eq!(entry.level_id, Some(12));
        assert_eq!(entry.inputs_revision, 1, "the superseded plan never landed");
        let [survivor] = entry.animation_auditions.as_slice() else { panic!("the surviving unit's audition must continue") };
        assert_eq!(survivor.owner, 1);
        assert_eq!(entry.world.as_ref().unwrap().placed_owner_ids().find(|(row, _)| *row == 1), Some((1, owners[&1])));
        assert!(survivor.scripted.is_some() && pose_tx.send(Err("still owns its worker".into())).is_ok());
    }

    #[test]
    fn accepted_placement_delete_then_undo_never_transfers_the_deleted_scripted_audition() {
        use blam_sim::objects::object_placement::ObjectType;

        let (mut plan, clip) = halo2_audition_plan();
        plan.owners.truncate(2);
        // Either row could play the same clip at the same position.
        plan.owners[1].transform = plan.owners[0].transform;
        let mut world = SoundWorld::new(WorldId::default(), Arc::new(plan.clone()));
        world.install(TickTime::at(Tick(0)));
        let owners: HashMap<_, _> = world.placed_owner_ids().collect();
        assert_ne!(owners[&0], owners[&1]);
        let scripted = |row| {
            let (tx, rx) = std::sync::mpsc::channel();
            let mut audition = AnimationAudition::new(row, clip.graph.clone(), clip.clone(), true);
            audition.scripted = Some(Box::new(scripted_pose::Playback::waiting(None, None, rx)));
            (audition, tx)
        };
        let (deleted_audition, deleted_worker) = scripted(0);
        let (surviving_audition, surviving_worker) = scripted(1);
        let key = PlaybackKey { kit: KitId(1), key: "scenario".into() };
        let mut scene = SceneAudio::default();
        let mut entry = PlaybackWorld {
            world: Some(world), level_id: Some(10), level_rows: Some(LevelRows::test_bipeds((1, 1), &[10, 11])),
            object_clips: Arc::new(object_clips(&plan)), ..PlaybackWorld::default()
        };
        let stamp = entry.level_plan().unwrap();
        assert!(entry.apply_animation_request(stamp, owners[&0], AnimationRequest::Play(deleted_audition)).is_some());
        assert!(entry.apply_animation_request(stamp, owners[&1], AnimationRequest::Play(surviving_audition)).is_some());
        scene.worlds.insert(key.clone(), entry);

        let kind = ObjectType::Biped.into();
        let mut after_delete = plan.clone();
        after_delete.owners.remove(0);
        after_delete.owners[0].locator = OwnerLocator::Placement { source: "scenario".into(), kind, block_index: 0 };
        after_delete.owners[0].level_object = Some(0);
        let (tx, rx) = std::sync::mpsc::channel();
        scene.jobs = Some((tx.clone(), rx));
        let accept = |scene: &mut SceneAudio, revision, ids: &[u32], edit, plan, survivor_row| {
            let level = revision + 9;
            let entry = scene.worlds.get_mut(&key).unwrap();
            entry.requested = Some((revision, Replace::Reconcile));
            entry.requested_history = vec![LevelRowTransition { before: (1, revision - 1), after: (1, revision), edits: vec![edit] }];
            let rows = LevelRows::test_bipeds((1, revision), ids);
            tx.send(PrepareDone { key: key.clone(), revision, result: Ok(prepared_level(plan, level, rows)) }).unwrap();
            scene.take_plans();

            let entry = &scene.worlds[&key];
            assert_eq!(entry.level_id, Some(level));
            let [audition] = entry.animation_auditions.as_slice() else { panic!("only the surviving placement should have an audition") };
            assert_eq!(audition.owner, survivor_row);
            assert!(audition.scripted.is_some());
            let live: HashMap<_, _> = entry.world.as_ref().unwrap().placed_owner_ids().collect();
            assert_eq!(live.len(), ids.len());
            assert_eq!(live[&survivor_row], owners[&1]);
            assert!(!live.values().any(|id| *id == owners[&0]), "the deleted owner must stay retired");
        };
        accept(&mut scene, 2, &[11], RowEdit::Deleted { source: "scenario".into(), kind, block_index: 0 }, after_delete, 0);
        assert!(deleted_worker.send(Err("deleted worker finished late".into())).is_err());
        accept(&mut scene, 3, &[10, 11], RowEdit::Inserted { source: "scenario".into(), kind, block_index: 0 }, plan, 1);
        assert!(surviving_worker.send(Err("surviving worker finished".into())).is_ok());
    }

    #[test]
    fn placed_auditions_reconcile_by_matched_owner_after_mixed_edits() {
        use blam_sim::objects::object_placement::ObjectType;

        let (mut plan, clip) = halo2_audition_plan();
        let mut world = SoundWorld::new(WorldId::default(), Arc::new(plan.clone()));
        world.install(TickTime::at(Tick(0)));
        let old_owners = world.placed_owner_ids().collect();
        let mut auditions: Vec<_> = (0..4).map(|owner| {
            let mut audition = AnimationAudition::new(owner, clip.graph.clone(), clip.clone(), false);
            audition.scripted = Some(Box::new(scripted_pose::Playback::waiting(None, None, std::sync::mpsc::channel().1)));
            audition.travel(0.2).unwrap();
            audition
        }).collect();
        let position = auditions[1].position;

        let kind = ObjectType::Biped.into();
        let edits = [
            RowEdit::Deleted { source: "scenario".to_owned(), kind, block_index: 0 },
            RowEdit::Inserted { source: "scenario".to_owned(), kind, block_index: 1 },
            RowEdit::Replaced { source: "scenario".to_owned(), kind, block_index: 3 },
        ];
        plan.owners[0].transform = plan.owners[1].transform;
        plan.owners[1].transform[9] = 10.0;
        plan.owners[2].animation_graph = Some("replacement".to_owned());
        plan.animation_sounds.insert("replacement".to_owned(), Arc::clone(&plan.animation_sounds[&clip.graph]));
        let updated_clips = object_clips(&plan);
        world.reconcile_with_edits(Arc::new(plan), &edits);
        reconcile_animation_auditions(&mut auditions, &old_owners, &mut world, &updated_clips, Some(&edits));

        let [survivor] = auditions.as_mut_slice() else { panic!("only the shifted owner with the same clip should continue") };
        assert_eq!(survivor.owner, 0);
        assert_eq!(survivor.position, position);
        assert!(survivor.scripted.is_some());
        let last = survivor.travel(1.0).unwrap();
        let mut events = StepEvents::default();
        clip_cues_for(survivor.owner, &world.plan().animation_sounds[&clip.graph], &clip.graph, &last, &step(0, 30), None, GameId::Halo2, &mut events);
        assert!(survivor.done());
        assert!(matches!(events.events.as_slice(), [StepEvent { owner: 0, kind: StepEventKind::AnimationCue { frame: 9, .. }, .. }]), "natural completion still emits the last frame on the matched owner");
    }

    #[test]
    fn a_level_reload_without_row_history_does_not_transfer_user_auditions() {
        let (plan, clip) = halo2_audition_plan();
        let clips = object_clips(&plan);
        assert!(Arc::ptr_eq(&clips[&0].clips, &clips[&1].clips), "one cued clip list per graph");
        let mut world = SoundWorld::new(WorldId::default(), Arc::new(plan.clone()));
        world.install(TickTime::at(Tick(0)));
        let old = world.placed_owner_ids().collect();
        let mut auditions = vec![AnimationAudition::new(0, clip.graph.clone(), clip, true)];
        world.reconcile(Arc::new(plan));
        reconcile_animation_auditions(&mut auditions, &old, &mut world, &clips, None);
        assert_eq!(auditions.len(), 1, "a replan of the same level keeps playback");
        reconcile_animation_auditions(&mut auditions, &old, &mut world, &clips, Some(&[]));
        assert!(auditions.is_empty(), "same name and transform alone cannot authorize a transfer");
    }

    #[test]
    fn placed_audition_play_and_stop_require_the_displayed_plan_and_live_owner() {
        let (plan, clip) = halo2_audition_plan();
        let world_id = WorldId { slot: 1, generation: 2 };
        let level_id = 20;
        let revision = 3;
        let mut entry = PlaybackWorld {
            level_id: Some(level_id),
            inputs_revision: revision,
            object_clips: Arc::new(object_clips(&plan)),
            world: Some(SoundWorld::new(world_id, Arc::new(plan))),
            ..PlaybackWorld::default()
        };
        let ctx = egui::Context::default();
        let key = PlaybackKey { kit: KitId(1), key: "tab".to_owned() };
        entry.world.as_mut().unwrap().install(TickTime::at(Tick(0)));
        let owners: HashMap<_, _> = entry.world.as_ref().unwrap().placed_owner_ids().collect();
        let view = SceneView {
            world: Some(world_id), level_id: Some(level_id), inputs_revision: revision,
            animation_owners: Arc::new(owners.clone()), ..SceneView::default()
        };
        let stamp = view.level_plan().unwrap();
        let play = |owner, scripted: bool| {
            let mut audition = AnimationAudition::new(owner, clip.graph.clone(), clip.clone(), true);
            audition.scripted = scripted.then(|| Box::new(scripted_pose::Playback::waiting(None, None, std::sync::mpsc::channel().1)));
            AnimationRequest::Play(audition)
        };
        let reloaded = level_id + 1;
        request_animation(&ctx, &key, &view, reloaded, play(0, false));
        request_animation(&ctx, &key, &view, reloaded, AnimationRequest::Stop(0));
        assert!(hub(&ctx).with(|hub| hub.animation_requests.is_empty()), "the level reloaded before its sound plan");
        request_animation(&ctx, &key, &view, level_id, play(0, true));
        let (_, displayed, owner, request) = hub(&ctx).with(|hub| hub.animation_requests.pop()).unwrap();
        assert!(entry.apply_animation_request(displayed, owner, request).is_some());
        assert!(entry.apply_animation_request(stamp, owners[&1], play(1, true)).is_some());
        entry.animation_auditions[0].travel(0.2).unwrap();
        let stale_world = WorldId { generation: 1, ..world_id };
        assert!(entry.apply_animation_request(LevelPlanStamp { world: stale_world, ..stamp }, owner, AnimationRequest::Stop(0)).is_none());
        assert!(entry.apply_animation_request(LevelPlanStamp { revision: revision - 1, ..stamp }, owner, play(0, false)).is_none());
        assert!(entry.apply_animation_request(LevelPlanStamp { level_id: reloaded, ..stamp }, owner, AnimationRequest::Stop(0)).is_none());
        assert!(entry.apply_animation_request(stamp, owners[&1], play(0, false)).is_none());
        assert!(entry.apply_animation_request(stamp, owners[&1], AnimationRequest::Stop(0)).is_none());
        assert!(entry.animation_auditions[0].scripted.is_some() && entry.animation_auditions[0].position > 0.0);

        assert!(entry.apply_animation_request(stamp, owner, play(0, false)).is_some());
        let replay = entry.animation_auditions.iter().find(|audition| audition.owner == 0).unwrap();
        assert!(replay.scripted.is_none());
        assert_eq!(replay.position, 0.0);
        assert!(entry.apply_animation_request(stamp, owner, AnimationRequest::Stop(0)).is_some());
        assert_eq!(entry.animation_auditions.iter().map(|audition| (audition.owner, audition.scripted.is_some())).collect::<Vec<_>>(), [(1, true)]);
        assert!(entry.remove_animation_auditions(&[OwnerRef::LevelObject(1)]).is_some());
        assert!(entry.animation_auditions.is_empty());
    }

    #[test]
    fn only_the_current_level_tick_can_remove_an_audition() {
        let (plan, clip) = halo2_audition_plan();
        let mut world = SoundWorld::new(WorldId::default(), Arc::new(plan));
        world.install(TickTime::at(Tick(0)));
        assert!(world.placed_owner_ids().any(|(row, _)| row == 0), "installed control owns row 0 before any tick");
        let entry = PlaybackWorld {
            level_id: Some(20),
            inputs_revision: 3,
            world: Some(world),
            animation_auditions: vec![AnimationAudition::new(0, clip.graph.clone(), clip, true)],
            ..PlaybackWorld::default()
        };
        let stamp = entry.level_plan().unwrap();
        let key = PlaybackKey { kit: KitId(1), key: "tab".into() };
        let mut scene = SceneAudio::default();
        scene.worlds.insert(key.clone(), entry);
        let mut tick = SceneTick {
            key: key.clone(), source: SceneTickSource::Level(None), step: step(0, 2),
            listener: ListenerState::default(), listener_teleported: false, listener_cluster: Default::default(),
            weather: None, raining: None, owners: Vec::new(), nested_functions: Vec::new(),
            removed: vec![OwnerRef::LevelObject(0)], skipped: Vec::new(), clip: ClipMotion::None,
            paused: false, focused: true,
        };
        let prefs = SceneSoundPrefs::default();
        for source in [
            SceneTickSource::Level(None),
            SceneTickSource::Level(Some(LevelPlanStamp { revision: stamp.revision - 1, ..stamp })),
            SceneTickSource::Level(Some(LevelPlanStamp { level_id: stamp.level_id - 1, ..stamp })),
        ] {
            tick.source = source;
            scene.advance_tick(&tick, 1.0, &prefs);
            assert_eq!(scene.worlds[&key].animation_auditions[0].position, 0.0);
            assert!(scene.worlds[&key].world.as_ref().unwrap().placed_owner_ids().any(|(row, _)| row == 0));
        }
        tick.source = SceneTickSource::Level(Some(stamp));
        scene.advance_tick(&tick, 1.0, &prefs);
        assert!(scene.worlds[&key].animation_auditions.is_empty());
        assert!(!scene.worlds[&key].world.as_ref().unwrap().placed_owner_ids().any(|(row, _)| row == 0));
    }

    #[test]
    fn pending_pose_inputs_hold_scripted_workers_but_apply_live_level_deltas() {
        let (mut plan, clip) = halo2_audition_plan();
        let mut world = SoundWorld::new(WorldId::default(), Arc::new(plan.clone()));
        world.install(TickTime::at(Tick(0)));
        let (pose_tx, pose_rx) = std::sync::mpsc::channel();
        let mut scripted = AnimationAudition::new(0, clip.graph.clone(), clip.clone(), true);
        scripted.scripted = Some(Box::new(scripted_pose::Playback::waiting(None, None, pose_rx)));
        let ordinary = AnimationAudition::new(1, clip.graph.clone(), clip, true);
        pose_tx.send(Err("completed old pose worker".into())).unwrap();
        let key = PlaybackKey { kit: KitId(1), key: "scenario".into() };
        let entry = PlaybackWorld {
            world: Some(world), level_id: Some(10), accepted_pose_stamp: Some(1), requested_pose_stamp: Some(2),
            requested: Some((2, Replace::Reconcile)), animation_auditions: vec![scripted, ordinary], ..PlaybackWorld::default()
        };
        let source = SceneTickSource::Level(entry.level_plan());
        let mut scene = SceneAudio::default();
        scene.worlds.insert(key.clone(), entry);
        plan.animation_sounds.clear();
        plan.owners.retain(|owner| owner.level_object != Some(2));
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(PrepareDone {
            key: key.clone(), revision: 2, result: Ok(prepared_level(plan, 10, LevelRows::test_bipeds((1, 1), &[10, 11, 12, 13]))),
        }).unwrap();
        scene.jobs = Some((tx, rx));
        let mut transform = blam_tags::math::matrix_math::IDENTITY_TRANSFORM;
        transform[9] = 6.0;
        let tick = SceneTick {
            key: key.clone(), source, step: step(0, 4),
            listener: ListenerState::default(), listener_teleported: false, listener_cluster: Default::default(),
            weather: None, raining: None, nested_functions: Vec::new(), paused: false, focused: true,
            owners: vec![OwnerPose {
                owner: OwnerRef::LevelObject(0), transform, markers: Vec::new(), functions: Vec::new(),
                node_zero: None, teleported: true, speed: None,
            }],
            removed: vec![OwnerRef::LevelObject(2)], skipped: Vec::new(), clip: ClipMotion::None,
        };
        // In the audio pump this tick is consumed before the prepared reply.
        scene.advance_tick(&tick, 1.0, &SceneSoundPrefs::default());
        let entry = &scene.worlds[&key];
        assert!(entry.notes.is_empty(), "the completed worker for the old graph was not read");
        assert_eq!(entry.animation_auditions[0].position, 0.0);
        assert!(entry.animation_auditions[0].scripted.as_ref().unwrap().loading());
        assert!(entry.animation_auditions[1].position > 0.0, "ordinary playback did not pause");
        let world = entry.world.as_ref().unwrap();
        assert_eq!(world.placed_transform(0), Some(transform));
        assert!(!world.placed_owner_ids().any(|(row, _)| row == 2));
        scene.take_plans();
        let entry = &scene.worlds[&key];
        assert_eq!(entry.ready_pose_stamp(), Some(2));
        assert!(entry.animation_auditions.is_empty(), "the emptied graph retired the old auditions");
    }

    #[test]
    fn removing_another_clips_only_cue_keeps_the_selected_animation() {
        let (mut plan, first) = halo2_audition_plan();
        let second = AnimationClip { animation: first.animation + 1, name: "second".into(), ..first.clone() };
        let third = AnimationClip { animation: first.animation + 2, name: "third".into(), ..first.clone() };
        let sound = |clip: &AnimationClip| AnimationSoundCue { animation: clip.animation, ..cue(&clip.name, 1, 0) };
        let graph = first.graph.clone();
        let sounds = AnimationSounds {
            cues: vec![sound(&first), sound(&second), sound(&third)],
            clips: vec![first, second.clone(), third],
            ..AnimationSounds::default()
        };
        plan.animation_sounds.insert(graph.clone(), Arc::new(sounds));
        let clips = object_clips(&plan);
        let choice = ClipChoice::from(&clips[&0].clips[1]);
        assert_eq!(choice.index(&clips[&0].clips), Some(1));
        Arc::make_mut(plan.animation_sounds.get_mut(&graph).unwrap()).cues.remove(0);
        let clips = object_clips(&plan);
        assert_eq!(choice.index(&clips[&0].clips).map(|index| &clips[&0].clips[index]), Some(&second));
    }

    #[test]
    fn only_the_current_halo2_pose_documents_move_the_sound_plan_stamp() {
        use crate::core::document::TagDocument;
        use crate::core::tag_key::file_entry_key;
        use std::path::Path;
        let root = Path::new("kit/tags");
        let file = |path: &str| file_entry_key(&root.join(path));
        let model = TagFile::new(crate::core::bundled::definitions_root().join("halo2_mcc/model.json")).unwrap();
        let mut documents = HashMap::from([
            (file("a.model"), TagDocument::clean(model.clone())),
            (file("unrelated.bitmap"), TagDocument::modified(model.clone())),
            (file_entry_key(Path::new("other/tags/a.model")), TagDocument::modified(model)),
        ]);
        let stamp = |docs: &HashMap<String, TagDocument>| PoseDocuments::of(GameId::Halo2, root, Some(docs)).stamp(5);
        assert_eq!(stamp(&documents), 5);
        documents.get_mut(&file("a.model")).unwrap().dirty.touch();
        let first = stamp(&documents);
        assert_ne!(first, 5);
        assert_eq!(PoseDocuments::of(GameId::Halo2, root, None).stamp(5), 5);
        assert_eq!(PoseDocuments::of(GameId::Halo3, root, Some(&documents)).stamp(5), 5);
        let snapshot = PoseDocuments::of(GameId::Halo2, root, Some(&documents)).snapshot();
        let [(group, path, tag)] = snapshot.as_slice() else { panic!("expected only a.model") };
        assert_eq!((group.as_str(), path.as_str()), ("model", "a"));
        assert!(Arc::ptr_eq(tag, &documents[&file("a.model")].share().0));
        documents.get_mut(&file("a.model")).unwrap().dirty.touch();
        assert_ne!(stamp(&documents), first);
        documents.get_mut(&file("a.model")).unwrap().dirty.clear();
        assert_eq!(stamp(&documents), 5);
    }

    #[test]
    fn changed_pose_inputs_discard_an_in_flight_level_preparation() {
        let ctx = egui::Context::default();
        let key = PlaybackKey { kit: KitId(1), key: "scenario".into() };
        let mut scene = SceneAudio::default();
        let entry = PlaybackWorld {
            game: Some(GameId::Halo2), level_id: Some(7),
            requested: Some((1, Replace::Fresh)), fresh_pending: true, ..Default::default()
        };
        scene.worlds.insert(key.clone(), entry);
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(PrepareDone { key: key.clone(), revision: 1, result: Err("old result".to_owned()) }).unwrap();
        scene.jobs = Some((tx, rx));
        let hub = hub(&ctx);
        hub.with(|h| h.stamps.insert(key.clone(), 123));
        scene.sources_changed(&hub, &FilesChanged { kit: key.kit, paths: vec![], anything: false, pose_inputs: true });
        scene.take_plans();
        assert!(!hub.with(|h| h.stamps.contains_key(&key)));
        let entry = &scene.worlds[&key];
        assert!(entry.error.is_none() && entry.requested.is_none() && entry.fresh_pending);
    }

    #[test]
    fn scripted_auditions_pin_plan_overlays_and_drop_on_same_graph_dependency_edit() {
        use blam_sim::tag_files::BackendTags;
        use blam_tags::{TagFieldData, TagReferenceData};
        use blam_tags_definitions::runtime::TagReference;

        let (plan, clip) = halo2_audition_plan();
        let schemas = crate::core::bundled::definitions_root().join("halo2_mcc");
        let tag = |group| TagFile::new(schemas.join(format!("{group}.json"))).unwrap();
        let reference = |group: [u8; 4], path: &str| TagReference { group: Some(u32::from_be_bytes(group)), path: path.to_owned() };
        let set_reference = |tag: &mut TagFile, field, group: [u8; 4], path: &str| {
            tag.root_mut().field_path_mut(field).unwrap().set(TagFieldData::TagReference(TagReferenceData {
                group_tag_and_name: Some((u32::from_be_bytes(group), path.to_owned())),
            })).unwrap();
        };
        let unit = reference(*b"bipd", "unit");
        let mut object = tag("biped");
        set_reference(&mut object, "unit/object/model", *b"hlmt", "model");
        let mut model = tag("model");
        set_reference(&mut model, "animation", *b"jmad", &clip.graph);
        let mut graph = tag("model_animation_graph");
        let parent_path = "parent";
        set_reference(&mut graph, "resources/parent animation graph", *b"jmad", parent_path);
        let codec = "resources/animation codec pack";
        let mut parent = tag("model_animation_graph");
        parent.root_mut().field_path_mut(codec).unwrap().set(TagFieldData::ShortInteger(0)).unwrap();
        let tags = |parent: TagFile| BackendTags::documents_only(GameId::Halo2)
            .with_document("biped", &unit.path, object.clone())
            .with_document("model", "model", model.clone())
            .with_document("model_animation_graph", &clip.graph, graph.clone())
            .with_document("model_animation_graph", parent_path, parent);
        let capture = |tags: &BackendTags| scripted_pose::Sources::default().capture(tags, &unit);
        let old = capture(&tags(parent.clone()));
        let same = capture(&tags(parent.clone()));
        assert_eq!(old, same, "an unchanged overlay in a separate preparation has the same revision");
        let mut changed_parent = parent;
        changed_parent.root_mut().field_path_mut(codec).unwrap().set(TagFieldData::ShortInteger(1)).unwrap();
        let changed = capture(&tags(changed_parent));
        let codec_of = |source: &scripted_pose::Source| source.tags().read_tag_shared("model_animation_graph", parent_path).unwrap().root().field_path(codec).unwrap().value();
        assert_eq!(codec_of(&old), Some(TagFieldData::ShortInteger(0)), "the old decoder still sees the accepted overlay");
        assert_eq!(codec_of(&changed), Some(TagFieldData::ShortInteger(1)), "the new decoder sees the edited parent");

        let plan = Arc::new(plan);
        let mut world = SoundWorld::new(WorldId::default(), Arc::clone(&plan));
        world.install(TickTime::at(Tick(0)));
        let owners = world.placed_owner_ids().collect();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut scripted = AnimationAudition::new(0, clip.graph.clone(), clip.clone(), true);
        scripted.scripted = Some(Box::new(scripted_pose::Playback::waiting(None, Some(old), rx)));
        let ordinary = AnimationAudition::new(1, clip.graph.clone(), clip, true);
        let mut auditions = vec![scripted, ordinary];
        let mut clips = object_clips(&plan);
        clips.get_mut(&0).unwrap().scripted_source = Some(same);
        reconcile_animation_auditions(&mut auditions, &owners, &mut world, &clips, None);
        assert_eq!(auditions.len(), 2, "unchanged pose dependencies keep the pending audition");
        clips.get_mut(&0).unwrap().scripted_source = Some(changed);
        reconcile_animation_auditions(&mut auditions, &owners, &mut world, &clips, None);
        assert_eq!(auditions.iter().map(|audition| audition.owner).collect::<Vec<_>>(), [1]);
        assert!(tx.send(Err("late old decode".to_owned())).is_err());
    }

    #[test]
    #[ignore = "read-only Halo 2 editing kit (BLAM_TEST_H2EK)"]
    fn a_pinned_halo2_audition_decodes_its_plan_without_reopening_the_kit() {
        use blam_sim::animations::animation_sound_pose::AnimationSoundPose;
        use blam_sim::sound::game_sound::read_animation_sounds;
        use blam_tags::math::matrix_math::IDENTITY_TRANSFORM;
        use blam_tags_definitions::runtime::TagReference;

        let elite = r"objects\characters\elite\elite";
        let definition = TagReference { group: Some(u32::from_be_bytes(*b"bipd")), path: elite.to_owned() };
        let source = {
            let tags = crate::core::source::store::loose_tags(
                &crate::core::test_kits::kit_tags(GameId::Halo2), GameId::Halo2, &crate::core::bundled::locate_definitions_root(),
            );
            scripted_pose::Sources::default().capture(&tags, &definition)
        };
        // Documents only, without a backend, the way the worker receives it.
        let tags = source.tags();
        let sounds = read_animation_sounds(&tags, elite);
        let clip = sounds.cued_clips().find(|c| c.name == "combat:sword:melee:var0").expect("the pinned graph lists the melee");
        let pose = AnimationSoundPose::load(&tags, &definition, "", clip).expect("the pinned tags suffice for animation and markers");
        let mut audition = AnimationAudition::new(0, clip.graph.clone(), clip.clone(), false);
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(pose)).unwrap();
        let mut playback = scripted_pose::Playback::waiting(None, Some(source), rx);
        assert!(playback.ready().unwrap());
        let play = audition.travel(10.0 / f64::from(AUTHORED_TICK_RATE)).unwrap();
        let mut cues = StepEvents::default();
        clip_cues_for(0, &sounds, elite, &play, &step(0, 10), None, GameId::Halo2, &mut cues);
        for frame in [1, 9] {
            assert!(cues.events.iter().any(|e| matches!(e.kind, StepEventKind::AnimationCue { frame: at, table: AnimationCueTable::Sound, .. } if at == frame)));
        }
        playback.advanced(&play, true);
        audition.scripted = Some(Box::new(playback));
        let (mut plan, _) = halo2_audition_plan();
        plan.owners.truncate(1);
        plan.owners[0].transform = IDENTITY_TRANSFORM;
        let inputs = owner_inputs(&plan);
        let mut world = SoundWorld::new(WorldId::default(), Arc::new(plan));
        world.install(TickTime::at(Tick(0)));
        let mut posed = Vec::new();
        let owners = scripted_pose::poses(&mut world, &inputs, &[audition], &mut posed, &[]);
        assert_eq!(owners.len(), 1);
        assert!(owners[0].node_zero.is_some());
        assert!(owners[0].markers.iter().any(|(name, frame)| name == "right_hand_elite" && frame.iter().all(|v| v.is_finite())));
        assert_eq!(posed.len(), 1);
    }

    #[test]
    fn scripted_audition_waits_for_decode_and_restores_a_moved_units_markers_once() {
        use blam_tags::math::matrix_math::IDENTITY_TRANSFORM;
        let (mut plan, clip) = halo2_audition_plan();
        let mut marker = IDENTITY_TRANSFORM;
        marker[11] = 3.0;
        plan.owners[1].markers.push(("head".to_owned(), marker));
        plan.owners[1].node_zero = Some(IDENTITY_TRANSFORM);
        let mut world = SoundWorld::new(WorldId::default(), Arc::new(plan));
        world.install(TickTime::at(Tick(0)));
        let (tx, rx) = std::sync::mpsc::channel();
        let mut audition = AnimationAudition::new(1, clip.graph.clone(), clip, true);
        audition.scripted = Some(Box::new(scripted_pose::Playback::waiting(None, None, rx)));
        assert!(!audition.scripted.as_mut().unwrap().ready().unwrap());
        let mut prior = Vec::new();
        let inputs = owner_inputs(world.plan());
        let waiting = scripted_pose::poses(&mut world, &inputs, std::slice::from_ref(&audition), &mut prior, &[]);
        assert!(waiting.is_empty() && prior.is_empty());
        tx.send(Err("missing clip".to_owned())).unwrap();
        assert_eq!(audition.scripted.as_mut().unwrap().ready(), Err("missing clip".to_owned()));
        assert_eq!(audition.position, 0.0);
        let mut moved = IDENTITY_TRANSFORM;
        moved[9] = 29.0;
        let host = [OwnerPose {
            owner: OwnerRef::LevelObject(1), transform: moved, node_zero: None, markers: Vec::new(),
            functions: vec![("sensor".into(), 0.5)], teleported: true, speed: None,
        }];
        prior.push(world.placed_owner_ids().find(|(index, _)| *index == 1).unwrap().1);
        let restored = scripted_pose::poses(&mut world, &inputs, &[], &mut prior, &host);
        assert_eq!(restored.len(), 1);
        assert!(restored[0].teleported);
        assert_eq!(restored[0].functions, host[0].functions);
        assert_eq!(restored[0].node_zero, Some(moved));
        assert_eq!(restored[0].markers[0].1[9..], [29.0, 0.0, 3.0]);
        assert!(scripted_pose::poses(&mut world, &inputs, &[], &mut prior, &[]).is_empty());
    }

    /// `device-edges.md`: leaving rest, then arriving, as two edges in
    /// order; the world reads opening/open (closing/close) from them.
    #[test]
    fn a_device_audition_leaves_rest_then_arrives() {
        let mut open = DeviceAudition::new(4, Vec::new(), true, 0.0);
        assert_eq!(edges(&mut open, &device_step(10, 12)), vec![(10.0, 0.0, 1)]);
        assert!(!open.done());
        // One second of travel at 30 ticks a second: arrives at tick 40.
        assert_eq!(edges(&mut open, &device_step(12, 39)), vec![]);
        assert_eq!(edges(&mut open, &device_step(39, 41)), vec![(40.0, 1.0, 1)]);
        assert!(open.done());
        assert_eq!(edges(&mut open, &device_step(41, 80)), vec![]);
        // A close in one long step: both edges, in order.
        let mut close = DeviceAudition::new(4, vec![1], false, 0.0);
        assert_eq!(edges(&mut close, &device_step(0, 100)), vec![(0.0, 1.0, -1), (30.0, 0.0, -1)]);
        assert!(close.done());
        // The edges are the simulation's motion edges: a start, then an
        // arrival (not position crossings for the world to infer from).
        use blam_sim::game::world_clock::DeviceMotionEdge;
        let mut out = StepEvents::default();
        DeviceAudition::new(4, Vec::new(), true, 0.0).edges(&device_step(0, 100), &mut out);
        let kinds: Vec<DeviceMotionEdge> = out.events.iter().filter_map(|e| if let StepEventKind::DeviceMotion { edge, .. } = e.kind { Some(edge) } else { None }).collect();
        assert_eq!(kinds, vec![DeviceMotionEdge::OpeningStarted, DeviceMotionEdge::ArrivedOpen]);
    }

    /// `device-edges.md`: a device with a positive delay fires its delay
    /// cue on the first waiting tick, once, and only then leaves rest; a
    /// device without one never emits `DeviceDelayStarted`.
    #[test]
    fn a_delayed_device_audition_fires_its_delay_cue_first() {
        let mut open = DeviceAudition::new(2, Vec::new(), true, 0.5);
        assert_eq!(edges(&mut open, &device_step(10, 12)), vec![(10.0, -1.0, 0)]);
        // Half a second's wait at 30 ticks a second: motion at tick 25.
        assert_eq!(edges(&mut open, &device_step(12, 25)), vec![]);
        assert_eq!(edges(&mut open, &device_step(25, 26)), vec![(25.0, 0.0, 1)]);
        assert!(!open.done());
        assert_eq!(edges(&mut open, &device_step(26, 100)), vec![(55.0, 1.0, 1)]);
        assert!(open.done());
        let mut plain = DeviceAudition::new(2, Vec::new(), true, 0.0);
        assert!(edges(&mut plain, &device_step(0, 100)).iter().all(|(_, position, _)| *position >= 0.0));
    }

    #[test]
    fn device_entries_mark_a_delay_sound() {
        let mut plan = SoundPlan::empty(GameId::Halo3);
        let mut door = planned(OwnerLocator::Standalone { path: "objects\\door\\door".to_owned() }, None);
        door.device = Some(blam_sim::sound::game_sound::DeviceSounds { delay: Some("sound\\alarm".to_owned()), delay_s: Some(0.75), ..Default::default() });
        let mut gate = planned(OwnerLocator::Child { parent: Box::new(door.locator.clone()), slot: 0 }, None);
        gate.device = Some(Default::default());
        plan.owners = vec![door, gate];
        let entries = device_entries(&plan, &SilentRoots::new(), &HashMap::new());
        assert_eq!(entries.iter().map(|e| e.delay).collect::<Vec<_>>(), vec![true, false]);
        assert_eq!(entries.iter().map(|e| e.delay_s).collect::<Vec<_>>(), vec![Some(0.75), None]);
    }

    /// reach-expiry.md: a skipped level object's variant children miss the
    /// refresh with it; another object's children and the standalone
    /// root's are not added; nothing skipped is nothing sent.
    #[test]
    fn a_skipped_root_takes_its_children_with_it() {
        let mut plan = SoundPlan::empty(GameId::HaloReach);
        let placement = |block_index| OwnerLocator::Placement { source: "s".to_owned(), kind: blam_sim::objects::object_placement::ObjectType::Vehicle.into(), block_index };
        let hog = planned(placement(0), Some(5));
        let turret = planned(OwnerLocator::Child { parent: Box::new(hog.locator.clone()), slot: 0 }, None);
        let gunner = planned(OwnerLocator::Child { parent: Box::new(turret.locator.clone()), slot: 1 }, None);
        let other = planned(placement(1), Some(6));
        let other_child = planned(OwnerLocator::Child { parent: Box::new(other.locator.clone()), slot: 0 }, None);
        let root = planned(OwnerLocator::Standalone { path: "p".to_owned() }, None);
        let root_child = planned(OwnerLocator::Child { parent: Box::new(root.locator.clone()), slot: 0 }, None);
        plan.owners = vec![hog, turret.clone(), gunner.clone(), other, other_child, root, root_child];
        let silent = SilentRoots::new();
        let roots = [OwnerRef::LevelObject(5)];
        let skipped = skipped_with_children(&roots, || skipped_child_rows(&plan, &silent));
        assert_eq!(skipped.as_ref(), &[OwnerRef::LevelObject(5), OwnerRef::Locator(turret.locator), OwnerRef::Locator(gunner.locator)]);
        assert!(skipped_with_children(&[], || skipped_child_rows(&plan, &silent)).is_empty());
        // Object 0 is not the standalone root: its children stay.
        let roots = [OwnerRef::LevelObject(0)];
        assert_eq!(skipped_with_children(&roots, || skipped_child_rows(&plan, &silent)).as_ref(), &roots);
    }

    #[test]
    fn cached_skipped_children_preserve_plan_order_and_silent_root_fallback() {
        let mut plan = SoundPlan::empty(GameId::HaloReach);
        let first = placement_locator(0);
        let second = placement_locator(1);
        let child = |parent: &OwnerLocator, slot| OwnerLocator::Child { parent: Box::new(parent.clone()), slot };
        let first_child = child(&first, 0);
        let nested = child(&first_child, 1);
        let second_child = child(&second, 0);
        plan.owners = vec![
            planned(first, Some(9)),
            planned(second.clone(), None),
            planned(first_child.clone(), None),
            planned(second.clone(), Some(2)),
            planned(second_child.clone(), None),
            planned(nested.clone(), None),
            planned(second_child.clone(), None),
        ];
        let silent = SilentRoots::from([(second, SilentRoot { level_object: 4, transform: translation([0.0; 3]) })]);
        let cache = LevelFrameCache::new(&plan, &silent, Vec::new());
        // Include a duplicate root and a child already explicitly skipped.
        let skipped = [OwnerRef::LevelObject(4), OwnerRef::LevelObject(9), OwnerRef::LevelObject(4), OwnerRef::Locator(first_child)];
        let uncached = skipped_with_children(&skipped, || skipped_child_rows(&plan, &silent));
        let cached_result = skipped_with_children(&skipped, || cache.skipped_children.iter().map(|(row, locator)| (*row, locator)));
        let mut expected = skipped.to_vec();
        expected.extend([OwnerRef::Locator(second_child), OwnerRef::Locator(nested)]);
        assert_eq!(uncached.as_ref(), expected.as_slice());
        assert_eq!(cached_result, uncached);
    }

    /// A device entry carries its definition's authored transition time
    /// (`PreparedScene::device_travel`, by lower-case path); one whose time
    /// did not read has none.
    #[test]
    fn device_entries_carry_the_authored_transition_time() {
        let mut plan = SoundPlan::empty(GameId::Halo3);
        let mut door = planned(OwnerLocator::Standalone { path: "objects\\door\\door".to_owned() }, None);
        door.definition = Some("Objects\\Door\\Door".to_owned());
        door.device = Some(Default::default());
        plan.owners = vec![door];
        let travel = HashMap::from([("objects\\door\\door".to_owned(), 2.5f32)]);
        assert_eq!(device_entries(&plan, &SilentRoots::new(), &travel)[0].travel_s, Some(2.5));
        assert_eq!(device_entries(&plan, &SilentRoots::new(), &HashMap::new())[0].travel_s, None);
    }

    /// `device-edges.md`: the authored transition time becomes the rate
    /// `1 / max(t, 1/30)`; the audition travels its reciprocal. A time of 0
    /// or one that did not read takes the stand-in.
    #[test]
    fn device_travel_follows_the_authored_transition_time() {
        assert_eq!(device_travel_seconds(Some(1.0)), 1.0, "linear: 1 s, 1/30 a tick");
        // With its acceleration the a50 small door (1 s / 1 s) arrives 28
        // ticks after it starts moving (device-edges.md).
        assert!((device_motion_seconds(GameId::HaloCe, Some(1.0), Some(1.0), 30.0) - 28.0 / 30.0).abs() < 1e-9);
        assert_eq!(device_motion_seconds(GameId::HaloCe, Some(1.0), None, 30.0), 1.0, "no acceleration read: linear");
        assert!((device_travel_seconds(Some(2.5)) - 2.5).abs() < 1e-6);
        assert!((device_travel_seconds(Some(0.01)) - 1.0 / 30.0).abs() < 1e-6, "at least one tick at 30 Hz");
        assert_eq!(device_travel_seconds(Some(0.0)), DEVICE_AUDITION_TRAVEL_SECONDS);
        assert_eq!(device_travel_seconds(None), DEVICE_AUDITION_TRAVEL_SECONDS);
        assert_eq!(device_travel_seconds(Some(f32::NAN)), DEVICE_AUDITION_TRAVEL_SECONDS);
    }

    /// An audition with an authored travel arrives that long after motion
    /// starts, and its door position follows the same travel.
    #[test]
    fn a_device_audition_arrives_after_its_authored_travel() {
        let mut open = DeviceAudition::new(4, Vec::new(), true, 0.0).with_travel(device_travel_seconds(Some(2.0)));
        assert_eq!(edges(&mut open, &device_step(10, 12)), vec![(10.0, 0.0, 1)]);
        // Two seconds at 30 ticks a second: arrives at tick 70.
        assert_eq!(edges(&mut open, &device_step(12, 69)), vec![]);
        assert_eq!(edges(&mut open, &device_step(69, 71)), vec![(70.0, 1.0, 1)]);
        assert!(open.done());
        assert_eq!(open.position_at(40.0, 30.0), Some(0.5));
        // A travel that is not positive keeps the stand-in.
        assert_eq!(DeviceAudition::new(4, Vec::new(), true, 0.0).with_travel(0.0).travel, DEVICE_AUDITION_TRAVEL_SECONDS);
    }

    /// Contract 4: the audition waits the device's authored delay; the
    /// 0.5 s stand-in only when the delay did not read and a delay sound is
    /// named; a delay of 0 never waits (`device-edges.md`).
    #[test]
    fn a_device_waits_its_authored_delay() {
        assert_eq!(device_wait_seconds(Some(1.25), false), 1.25);
        assert_eq!(device_wait_seconds(Some(0.0), true), 0.0);
        assert_eq!(device_wait_seconds(Some(-1.0), true), 0.0);
        assert_eq!(device_wait_seconds(Some(f32::NAN), true), 0.0);
        assert_eq!(device_wait_seconds(None, true), DEVICE_AUDITION_DELAY_SECONDS);
        assert_eq!(device_wait_seconds(None, false), 0.0);
        // a50's small door: 0.5 s at 30 Hz is 15 ticks, not 16.
        assert_eq!(device_wait_ticks(0.5, 30.0), 15.0);
        assert_eq!(device_wait_ticks(0.51, 30.0), 16.0);
        // A positive delay waits its first tick at least.
        assert_eq!(device_wait_ticks(1e-9, 30.0), 1.0);
        assert_eq!(device_wait_ticks(0.0, 30.0), 0.0);
        // A delay with no named sound still waits, and fires its cue.
        let mut silent = DeviceAudition::new(1, Vec::new(), false, 0.2);
        assert_eq!(edges(&mut silent, &device_step(0, 100)), vec![(0.0, -1.0, 0), (6.0, 1.0, -1), (36.0, 0.0, -1)]);
        assert!(silent.done());
    }

    fn translation(t: [f32; 3]) -> [f32; 12] {
        blam_tags::math::matrix_math::translation(t)
    }

    fn origin_of(m: &[f32; 12]) -> [f32; 3] {
        [m[9], m[10], m[11]]
    }

    fn close_to(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4)
    }

    /// Contract 6: a child hung at the root's `turret` marker follows that
    /// marker as the root's animation poses it, and the root's transform
    /// when the host sends no posed markers; a grandchild follows its
    /// parent child's marker.
    #[test]
    fn variant_children_follow_the_roots_posed_marker() {
        let root = OwnerLocator::Standalone { path: "objects\\tank\\tank".to_owned() };
        let child = OwnerLocator::Child { parent: Box::new(root.clone()), slot: 0 };
        let grandchild = OwnerLocator::Child { parent: Box::new(child.clone()), slot: 1 };
        let mut plan = SoundPlan::empty(GameId::Halo3);
        let mut r = planned(root, None);
        r.markers = vec![("turret".to_owned(), translation([0.0, 0.0, 2.0]))];
        r.effects = vec!["fx\\idle".to_owned()];
        let mut c = planned(child.clone(), None);
        c.parent_marker = Some("Turret".to_owned());
        // Its own mount marker sits 0.5 above its origin.
        c.transform = translation([0.0, 0.0, 1.5]);
        c.markers = vec![("gun".to_owned(), translation([1.0, 0.0, 0.0]))];
        let mut g = planned(grandchild, None);
        g.parent_marker = Some("gun".to_owned());
        g.transform = translation([1.0, 0.0, 1.5]);
        plan.owners = vec![r, c, g];
        let inputs = owner_inputs(&plan);
        let mounts = &inputs[0].children;
        assert_eq!(mounts.len(), 2);
        assert_eq!(mounts[1].parent, Some(0));
        // At rest the poses are the plan's.
        let rest = child_poses(&blam_tags::math::matrix_math::IDENTITY_TRANSFORM, &[("turret".to_owned(), translation([0.0, 0.0, 2.0]))], &[], mounts, false);
        assert!(close_to(origin_of(&rest[0].transform), [0.0, 0.0, 1.5]));
        assert!(close_to(origin_of(&rest[1].transform), [1.0, 0.0, 1.5]));
        // The animation moves the turret marker one unit along y.
        let posed = child_poses(&blam_tags::math::matrix_math::IDENTITY_TRANSFORM, &[("TURRET".to_owned(), translation([0.0, 1.0, 2.0]))], &[], mounts, false);
        assert_eq!(posed[0].owner, OwnerRef::Locator(child));
        assert!(close_to(origin_of(&posed[0].transform), [0.0, 1.0, 1.5]));
        assert!(close_to(origin_of(&posed[1].transform), [1.0, 1.0, 1.5]));
        // No posed markers: the root moved five along x, its markers with it.
        let moved = child_poses(&translation([5.0, 0.0, 0.0]), &[], &[], mounts, true);
        assert!(close_to(origin_of(&moved[0].transform), [5.0, 0.0, 1.5]));
        assert!(close_to(origin_of(&moved[1].transform), [6.0, 0.0, 1.5]));
        assert!(moved.iter().all(|pose| pose.teleported && pose.markers.is_empty()));
    }

    /// A child's node zero (object space, from the plan) is carried into its
    /// mount and sent composed with where the child hangs now
    /// (family-lifetimes.md: H2 / H3 / ODST place a missed marker at node
    /// zero); a child the plan read no model for sends none.
    #[test]
    fn variant_children_send_their_node_zero_where_they_hang() {
        let root = OwnerLocator::Standalone { path: "objects\\tank\\tank".to_owned() };
        let child = OwnerLocator::Child { parent: Box::new(root.clone()), slot: 0 };
        let bare = OwnerLocator::Child { parent: Box::new(root.clone()), slot: 1 };
        let mut plan = SoundPlan::empty(GameId::Halo2);
        let mut r = planned(root, None);
        r.markers = vec![("turret".to_owned(), translation([0.0, 0.0, 2.0]))];
        r.effects = vec!["fx\\idle".to_owned()];
        let mut c = planned(child, None);
        c.parent_marker = Some("turret".to_owned());
        c.transform = translation([0.0, 0.0, 2.0]);
        // Its node zero a quarter unit above its origin.
        c.node_zero = Some(translation([0.0, 0.0, 0.25]));
        let mut b = planned(bare, None);
        b.parent_marker = Some("turret".to_owned());
        b.transform = translation([0.0, 0.0, 2.0]);
        plan.owners = vec![r, c, b];
        let inputs = owner_inputs(&plan);
        let mounts = &inputs[0].children;
        assert_eq!(mounts[0].node_zero, Some(translation([0.0, 0.0, 0.25])), "the mount carries the plan's node zero");
        assert_eq!(mounts[1].node_zero, None);
        // The root moved five along x: the child and its node zero follow.
        let moved = child_poses(&translation([5.0, 0.0, 0.0]), &[], &[], mounts, false);
        assert!(close_to(origin_of(&moved[0].transform), [5.0, 0.0, 2.0]));
        assert!(close_to(origin_of(&moved[0].node_zero.expect("its node zero")), [5.0, 0.0, 2.25]));
        assert!(moved[1].node_zero.is_none());
    }

    /// A root the plan holds no markers for: the host's rest markers give
    /// the mount; a marker its known markers lack hangs at the origin.
    #[test]
    fn a_mount_the_plan_did_not_find_uses_rest_markers_or_the_origin() {
        let root = OwnerLocator::Standalone { path: "objects\\a\\a".to_owned() };
        let child = OwnerLocator::Child { parent: Box::new(root.clone()), slot: 0 };
        let mut plan = SoundPlan::empty(GameId::Halo3);
        let mut c = planned(child, None);
        c.parent_marker = Some("hook".to_owned());
        c.transform = translation([0.0, 0.0, 3.0]);
        c.attachments = vec![attachment(None, None)];
        // The root is not planned (it makes no sound itself).
        plan.owners = vec![c];
        let inputs = owner_inputs(&plan);
        assert_eq!(inputs.len(), 1);
        assert!(inputs[0].markers, "its posed markers carry the child");
        assert_eq!(inputs[0].children[0].frame, MountFrame::Rest);
        let rest = [("hook".to_owned(), translation([0.0, 0.0, 3.0]))];
        let posed = child_poses(&blam_tags::math::matrix_math::IDENTITY_TRANSFORM, &[("hook".to_owned(), translation([2.0, 0.0, 3.0]))], &rest, &inputs[0].children, false);
        assert!(close_to(origin_of(&posed[0].transform), [2.0, 0.0, 3.0]));
        // Known markers without the name: the origin, following the root.
        let mut r = planned(root, None);
        r.markers = vec![("other".to_owned(), translation([9.0, 9.0, 9.0]))];
        r.effects = vec!["fx".to_owned()];
        plan.owners.insert(0, r);
        let inputs = owner_inputs(&plan);
        assert_eq!(inputs[0].children[0].frame, MountFrame::Origin);
        let posed = child_poses(&translation([1.0, 0.0, 0.0]), &[("hook".to_owned(), translation([7.0, 0.0, 0.0]))], &[], &inputs[0].children, false);
        assert!(close_to(origin_of(&posed[0].transform), [1.0, 0.0, 3.0]));
    }

    /// A child under a placement the plan does not hold cannot be
    /// addressed (no level object index): it is not listed.
    #[test]
    fn a_child_of_an_unplanned_placement_is_not_listed() {
        let placement = OwnerLocator::Placement { source: "s".to_owned(), kind: blam_sim::sound::sound_scene::ObjectTypeKey(1), block_index: 3 };
        let mut plan = SoundPlan::empty(GameId::Halo3);
        let mut c = planned(OwnerLocator::Child { parent: Box::new(placement), slot: 0 }, None);
        c.parent_marker = Some("m".to_owned());
        plan.owners = vec![c];
        assert!(owner_inputs(&plan).is_empty());
    }

    /// A root is asked for the names its variant children read from it
    /// (`SoundPlan::functions_answered_for_children`), beside its own
    /// loops' scales, each once: a turret's loop that reads its vehicle's
    /// `engine` hears the vehicle's live value (`object_get_function_value`
    /// walks a variant child up to its parent). A root none of whose
    /// children asks it for anything, and which reads nothing itself, is
    /// asked for nothing.
    #[test]
    fn a_root_is_asked_for_the_names_its_children_read_from_it() {
        let root = placement_locator(4);
        let turret = OwnerLocator::Child { parent: Box::new(root.clone()), slot: 0 };
        let light = OwnerLocator::Child { parent: Box::new(turret.clone()), slot: 1 };
        let mut plan = SoundPlan::empty(GameId::Halo3);
        let mut r = planned(root.clone(), Some(7));
        r.attachments = vec![attachment(None, Some("Engine"))];
        let mut t = planned(turret.clone(), None);
        t.attachments = vec![attachment(None, Some("engine"))];
        let mut l = planned(light.clone(), None);
        l.attachments = vec![attachment(None, Some("spin"))];
        plan.owners = vec![r, t, l];
        // The turret reads `engine` and `gun_heat` of the root; the light
        // reads `spin` of the root two parents up.
        plan.function_sources.insert(turret, vec![("engine".to_owned(), root.clone()), ("gun_heat".to_owned(), root.clone())]);
        plan.function_sources.insert(light, vec![("spin".to_owned(), root)]);
        let inputs = owner_inputs(&plan);
        let entry = inputs.iter().find(|i| i.level_object == Some(7)).expect("the root's entry");
        assert_eq!(entry.functions, vec!["engine".to_owned(), "gun_heat".to_owned(), "spin".to_owned()], "its own first, then its children's, each once");
        // Without the sources, only its own.
        plan.function_sources.clear();
        let inputs = owner_inputs(&plan);
        assert_eq!(inputs.iter().find(|i| i.level_object == Some(7)).map(|i| i.functions.clone()), Some(vec!["engine".to_owned()]));
        // A silent root (no scales, no markers) whose child reads its
        // function still gets an entry, asked for that name.
        let quiet = placement_locator(5);
        let child = OwnerLocator::Child { parent: Box::new(quiet.clone()), slot: 0 };
        let mut plan = SoundPlan::empty(GameId::Halo4);
        let mut c = planned(child.clone(), None);
        c.attachments = vec![attachment(None, Some("power"))];
        plan.owners = vec![planned(quiet.clone(), Some(9)), c];
        plan.function_sources.insert(child, vec![("power".to_owned(), quiet)]);
        let inputs = owner_inputs(&plan);
        assert_eq!(inputs.iter().find(|i| i.level_object == Some(9)).map(|i| i.functions.clone()), Some(vec!["power".to_owned()]));
    }

    /// A silent intermediate variant child that answers its own child's
    /// name is asked for it by locator, under its root, with its slot path
    /// (`SoundPlan::nested_functions`): the turret makes no sound and so
    /// is no owner, yet the light's `spin` is the turret's
    /// (`object_get_function_value` stops the parent walk at the first
    /// ancestor that answers). A child's own function is asked of the child
    /// the same way. A root ancestor is asked with its own functions, never
    /// as a nested entry.
    #[test]
    fn a_child_is_asked_by_locator_for_its_own_and_its_childrens_names() {
        let root = placement_locator(4);
        let turret = OwnerLocator::Child { parent: Box::new(root.clone()), slot: 2 };
        let light = OwnerLocator::Child { parent: Box::new(turret.clone()), slot: 1 };
        let mut plan = SoundPlan::empty(GameId::HaloReach);
        let mut l = planned(light.clone(), None);
        l.attachments = vec![attachment(None, Some("spin")), attachment(None, Some("glow"))];
        plan.owners = vec![planned(root.clone(), Some(7)), l];
        plan.function_sources.insert(light.clone(), vec![("spin".to_owned(), turret.clone()), ("engine".to_owned(), root)]);
        let inputs = owner_inputs(&plan);
        let entry = inputs.iter().find(|i| i.level_object == Some(7)).expect("the root's entry");
        assert_eq!(entry.functions, vec!["engine".to_owned()], "the root answers `engine` itself");
        assert_eq!(entry.nested, vec![
            NestedInput { locator: light, slots: vec![2, 1], functions: vec!["glow".to_owned()] },
            NestedInput { locator: turret, slots: vec![2], functions: vec!["spin".to_owned()] },
        ]);
    }

    /// A placement root that makes no sound is no owner, yet the plan
    /// placed its variant children under its locator: through the silent
    /// roots (`silent_roots`) its children are addressed under its level
    /// object, mounted from its placed transform, and the names it answers
    /// for them are asked of it by locator with no slots. The control:
    /// without the silent roots the children cannot be addressed.
    #[test]
    fn a_silent_roots_children_are_addressed() {
        let root = placement_locator(3);
        let turret = OwnerLocator::Child { parent: Box::new(root.clone()), slot: 0 };
        let mut plan = SoundPlan::empty(GameId::Halo2);
        let mut t = planned(turret.clone(), None);
        t.attachments = vec![attachment(None, Some("spin"))];
        t.transform = blam_tags::math::matrix_math::translation([1.0, 2.0, 3.0]);
        plan.owners = vec![t];
        plan.function_sources.insert(turret.clone(), vec![("spin".to_owned(), root.clone())]);
        assert!(owner_inputs(&plan).is_empty(), "the control: an unplanned root cannot be addressed");
        let placed = blam_tags::math::matrix_math::translation([1.0, 2.0, 0.0]);
        let mut silent = SilentRoots::new();
        silent.insert(root.clone(), SilentRoot { level_object: 11, transform: placed });
        let inputs = owner_inputs_with(&plan, &silent);
        let entry = inputs.iter().find(|i| i.level_object == Some(11)).expect("the silent root's entry");
        assert_eq!(entry.children.iter().map(|m| (&m.locator, m.parent_planned)).collect::<Vec<_>>(), vec![(&turret, placed)], "mounted from where the root is placed");
        assert_eq!(entry.nested, vec![NestedInput { locator: root, slots: Vec::new(), functions: vec!["spin".to_owned()] }], "its answer asked of the root object itself");
        assert!(entry.functions.is_empty(), "a root that is no owner carries no functions on a pose");
    }

    /// A host's object at rest (`RestObject::value`, the walk of
    /// `LevelObjects::function_at_rest` for an object asked directly): a
    /// name its functions answer is theirs at rest, an inactive one sent as
    /// NaN; `""` and `one` read 1 and on; another name, or any name of an
    /// object with no functions block, 0 and off.
    #[test]
    fn a_rest_object_answers_as_function_at_rest() {
        let functions = blam_sim::objects::object_functions::halo3::halo3_test_functions(*b"scen", 0, &[("", "spin", 0.25), ("", "off", 0.0)]);
        let rest = RestObject { functions: Some(Arc::new(functions)), inputs: Default::default(), object: 4 };
        assert_eq!(rest.value("spin", 0.0, None), (0.25, true));
        assert_eq!(rest.value("one", 0.0, None), (1.0, true));
        assert_eq!(rest.value("", 0.0, None), (1.0, true));
        assert_eq!(rest.value("engine", 0.0, None), (0.0, false), "a name it does not answer");
        let values = rest.values(&["spin".to_owned(), "off".to_owned()], 0.0);
        assert_eq!(values[0], ("spin".to_owned(), 0.25));
        assert!(values[1].1.is_nan(), "an inactive function goes as NaN");
        let none = RestObject { functions: None, inputs: Default::default(), object: 0 };
        assert_eq!(none.value("spin", 0.0, None), (0.0, false));
        assert_eq!(none.value("one", 0.0, None), (1.0, true));
    }

    /// An object under a root answers its own names and, a variant child,
    /// asks its parents for the rest, what its own functions read included,
    /// up to the root's live value: a silent turret between them answers
    /// first, and one whose definition did not read passes the question on.
    /// Control: a held weapon asks its unit for nothing, but gives the
    /// unit's camouflage as its own.
    #[test]
    fn a_nested_object_asks_its_parents_but_a_held_weapon_only_for_camouflage() {
        use blam_sim::objects::object_functions::halo3::halo3_test_functions;
        // Each is on as its import is: a constant scaled by it.
        let made = |group: [u8; 4], rows: &[(&str, &str, f32)]| {
            let mut functions = halo3_test_functions(group, 0, rows);
            for function in &mut functions.functions {
                function.scale_by.clone_from(&function.import);
            }
            RestObject { functions: Some(Arc::new(functions)), inputs: Default::default(), object: 0 }
        };
        let root = OwnerLocator::Standalone { path: "objects\\a\\a".to_owned() };
        let child = |parent: &OwnerLocator, slot: u16| OwnerLocator::Child { parent: Box::new(parent.clone()), slot };
        let (turret, unread) = (child(&root, 0), child(&root, 1));
        let (light, lamp, weapon) = (child(&turret, 0), child(&unread, 0), child(&root, 2));
        let lit = made(*b"scen", &[("engine", "glow", 1.0), ("", "own", 0.25)]);
        let mut table = RestFunctionTable::default();
        for (locator, object, held) in [
            (&turret, made(*b"scen", &[("", "spin", 0.5)]), None),
            (&light, lit.clone(), None),
            (&lamp, lit, None),
            (&weapon, made(*b"weap", &[("active_camouflage", "faded", 1.0), ("engine", "glow", 1.0)]), Some(blam_sim::sound::sound_scene::held_weapon_unit_exports(GameId::Halo3))),
        ] {
            table.nested.insert(locator.clone(), NestedRest { object, held });
        }
        for live in [0.0, 1.0] {
            let of_root = |name: &str| if ["engine", "active_camouflage", "spin"].contains(&name) { (live, live > 0.0) } else { (0.0, false) };
            let on = live > 0.0;
            for (locator, name, expected) in [
                (&light, "own", (0.25, true)),
                (&light, "spin", (0.5, true)),
                (&light, "engine", (live, on)),
                (&light, "glow", (live, on)),
                (&lamp, "spin", (live, on)),
                (&lamp, "nothing", (0.0, false)),
                (&weapon, "active_camouflage", (live, on)),
                (&weapon, "faded", (live, on)),
                (&weapon, "engine", (0.0, false)),
                (&weapon, "glow", (0.0, false)),
                (&root, "engine", (live, on)),
            ] {
                assert_eq!(table.nested_value(locator, name, 0.0, &of_root), expected, "{locator:?} `{name}` at {live}");
            }
            let sent = table.nested_values(&light, &["glow".to_owned()], 0.0, &of_root);
            assert_eq!(sent[0].1.is_nan(), !on, "an inactive one goes as NaN");
        }
    }

    /// Halo 2 kit (01b): the locator the host gives a level object
    /// (`level_placement_locator`, which `silent_roots` finds a silent root
    /// by) is the plan's for every planned placement; every silent root
    /// found is no owner and carries a planned child; a level's host
    /// functions are read for every planned root (`level_rest_functions`),
    /// and a root's value at rest of a name its definition answers is the
    /// plan's rest value of the same name (`primary_rest`: time 0, active
    /// only), so host and plan agree on an idle object.
    #[test]
    #[ignore = "reads the Halo 2 kit at BLAM_TEST_H2EK"]
    fn halo2_level_rest_functions_agree_with_the_plan() {
        const SCENARIO: &str = "scenarios\\solo\\01b_spacestation\\01b_spacestation";
        let tags_root = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags_root.join(format!("{}.scenario", SCENARIO.replace('\\', "/")));
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let tags = crate::core::source::store::loose_tags(&tags_root, GameId::Halo2, &definitions);
        let level = blam_sim::scenario::scenario_zone_state::level_load(&tags, SCENARIO, None, &Default::default()).expect("01b loads");
        let prepared = prepare_sound_scene(&tags, SceneInput::Level(&level), &PrepareOptions::default()).expect("01b's plan");
        let plan = &prepared.plan;
        for owner in plan.owners.iter().filter(|o| matches!(o.locator, OwnerLocator::Placement { .. })) {
            let index = owner.level_object.expect("a planned placement has its level object");
            assert_eq!(level_placement_locator(&level, index as usize).as_ref(), Some(&owner.locator), "level object {index}");
        }
        let silent = silent_roots(&level, plan);
        for (locator, root) in &silent {
            assert!(!plan.owners.iter().any(|o| &o.locator == locator), "{locator:?} is planned");
            assert_eq!(level_placement_locator(&level, root.level_object as usize).as_ref(), Some(locator));
        }
        let (effects, _) = EffectClock::for_level_scaled(&level, &tags, &|group, ancestor| group == ancestor, &|_, _, _, _| None);
        let table = level_rest_functions(&tags, &level, plan, &silent, &effects);
        let mut compared = 0usize;
        for owner in plan.owners.iter().filter(|o| matches!(o.locator, OwnerLocator::Placement { .. })) {
            let Some(index) = owner.level_object else { continue };
            let rest = table.roots.get(&index).unwrap_or_else(|| panic!("planned root {index} ({:?}) has no host functions", owner.definition));
            for attachment in &owner.attachments {
                let Some(name) = attachment.primary_scale.as_deref().map(|name| name.trim().to_ascii_lowercase()) else { continue };
                // Names its definition answers: the plan's root asks its
                // functions for any other too, `function_at_rest` does not.
                if !rest.functions.as_ref().is_some_and(|functions| functions.answers(&name)) {
                    continue;
                }
                let (value, active) = rest.value(&name, 0.0, None);
                assert_eq!(attachment.primary_rest, active.then_some(value.clamp(0.0, 1.0)), "{:?} `{name}`", owner.definition);
                compared += 1;
            }
        }
        assert!(compared > 0, "01b has scaled loops");
    }

    /// Halo CE's scales name outputs: `C out` is the third (zero-based 2),
    /// an inactive one sent as NaN whatever its magnitude; other names are
    /// not CE outputs.
    #[test]
    fn ce_scales_read_the_named_outputs() {
        let names = vec!["c out".to_owned(), "a out".to_owned(), "engine_hum".to_owned()];
        assert_eq!(ce_function_values_active(&names, [0.1, 0.2, 0.3, 0.4], [true; 4]), vec![("c out".to_owned(), 0.3), ("a out".to_owned(), 0.1)]);
        assert!(ce_function_values_active(&[], [1.0; 4], [true; 4]).is_empty());
        let live = ce_function_values_active(&names, [0.5, 0.0, 0.0, 0.0], [false, false, true, false]);
        assert_eq!(live[0], ("c out".to_owned(), 0.0), "active zero is a supplied scale");
        assert!(live[1].1.is_nan(), "an inactive nonzero output is sent inactive");
        assert_eq!(live.len(), 2);
    }

    #[test]
    fn sound_sources_are_banks_packages_and_sound_tags() {
        use std::path::Path;
        assert!(is_sound_source(Path::new("sound/a/b.fsb.info")));
        assert!(is_sound_source(Path::new("sound/a/B.FSB")));
        assert!(is_sound_source(Path::new("x/Init.bnk")));
        assert!(is_sound_source(Path::new("x/sfx.pck")));
        assert!(is_sound_source(Path::new("tags/sound/door.sound")));
        assert!(is_sound_source(Path::new("tags/sound/hum.sound_looping")));
        assert!(!is_sound_source(Path::new("tags/objects/door.scenery")));
        assert!(!is_sound_source(Path::new("tags/levels/a10.scenario")));
    }

    #[test]
    fn a_changed_sound_tag_names_itself_and_a_bank_the_whole_kit() {
        let root = std::path::Path::new("/kits/h3/tags");
        let tag = PathBuf::from("/kits/h3/tags/sound/doors/hum.sound_looping");
        let source = root.display().to_string();
        let media = |tag: Option<&str>| Invalidation::Media { source: source.clone(), tag: tag.map(str::to_owned) };
        assert_eq!(invalidation_targets(root, std::slice::from_ref(&tag), false), vec![media(Some("sound\\doors\\hum"))]);
        let bank = PathBuf::from("/kits/h3/fmod/pc/sfx.fsb");
        assert_eq!(invalidation_targets(root, &[tag.clone(), bank], false), vec![media(None)]);
        assert_eq!(invalidation_targets(root, &[], true), vec![media(None)]);
        // A language's bank (or its sidecar) names only that language.
        let german = PathBuf::from("/kits/h3/fmod/pc/German.fsb");
        let german_info = PathBuf::from("/kits/h3/fmod/pc/german.fsb.info");
        assert_eq!(
            invalidation_targets(root, &[tag.clone(), german, german_info], false),
            vec![media(Some("sound\\doors\\hum")), Invalidation::LanguageBank { source: source.clone(), language: "german".to_owned() }]
        );
        assert_eq!(language_bank_of(std::path::Path::new("x/SFX.fsb.info")), None);
        assert_eq!(language_bank_of(std::path::Path::new("x/english.fsb")).as_deref(), Some("english"));
        assert_eq!(language_bank_of(std::path::Path::new("x/english.bnk")), None);
        // A Wwise package or bank (audit group 1 #91): the whole kit, which
        // the session takes as a remount and reloads its bank sets
        // (`AudioSession::invalidate_media` with no tag).
        for package in ["/kits/h4/sound/pc/sfxbank.pck", "/kits/h4/sound/pc/english(us)/sfxbank.pck", "/kits/h4/sound/pc/Init.bnk"] {
            let package = PathBuf::from(package);
            assert!(is_sound_source(&package));
            assert_eq!(invalidation_targets(root, &[tag.clone(), package], false), vec![media(None)]);
        }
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

    /// The scene drops a stalled or refused stream (detaching its source,
    /// counting a failed attempt), waits its backoff before reopening, and
    /// resets once the reattached stream reads.
    #[test]
    fn a_stalled_output_is_dropped_and_reopened_after_its_backoff() {
        let mut scene = SceneAudio::default();
        scene.runtime().attached = Some(1);
        assert!(!scene.output_stalled(0.0, Some("speakers")), "first look");
        assert!(!scene.output_stalled(1.0, Some("speakers")));
        assert!(scene.output_stalled(OUTPUT_STALL_SECONDS + 0.5, Some("speakers")), "nothing read: lost");
        assert_eq!(scene.runtime().attached, None, "its source is detached");
        assert!(scene.recovery.status().is_some_and(|status| status.contains("stopped playing")));
        assert!(!scene.output_due(OUTPUT_STALL_SECONDS + 0.6, Some("speakers")), "the reopen waits");
        assert!(scene.output_due(OUTPUT_STALL_SECONDS + 1.5, Some("speakers")));

        // The reopened stream is attached (generation 2); once it reads,
        // recovery is over.
        scene.runtime().attached = Some(2);
        assert!(!scene.output_stalled(10.0, Some("speakers")));
        assert!(scene.recovery.status().is_some(), "opened is not yet playing");
        scene.runtime().reads.fetch_add(1, Ordering::Relaxed);
        assert!(!scene.output_stalled(11.0, Some("speakers")));
        assert_eq!(scene.recovery, OutputRecovery::default());

        // A stream that refused the source is lost at the next check.
        scene.output_lost = Some("could not play on the output device: gone".to_owned());
        assert!(scene.output_stalled(12.0, Some("speakers")));
        assert!(scene.recovery.status().is_some_and(|status| status.contains("could not play")));
        assert_eq!(scene.runtime().attached, None);
    }

    /// Audit g1:91: the folders watched beside the tags folder are the
    /// FMOD bank and Wwise package folders the sources read, and a kit's
    /// scene sound is in use only while scene sound is on and one of its
    /// previews asked for a plan or has a world.
    #[test]
    fn the_sound_media_folders_sit_beside_the_tags_and_are_wanted_while_in_use() {
        let root = std::path::Path::new("/kits/h3/tags");
        assert_eq!(sound_media_folders(root), [PathBuf::from("/kits/h3/fmod/pc"), PathBuf::from("/kits/h3/sound/pc")]);
        let ctx = egui::Context::default();
        let kit = KitId(1);
        let key = PlaybackKey { kit, key: "tab".to_owned() };
        claim_plan_for_test(&ctx, key.clone());
        assert!(!kit_in_use(&ctx, kit), "scene sound is off");
        edit_prefs(&ctx, |prefs| prefs.enabled = true);
        assert!(kit_in_use(&ctx, kit));
        hub(&ctx).with(|hub| hub.stamps.clear());
        assert!(!kit_in_use(&ctx, kit), "no preview of the kit asks");
        hub(&ctx).with(|hub| {
            hub.views.insert(key, SceneView::default());
        });
        assert!(kit_in_use(&ctx, kit), "a world's view keeps it in use while its plan is asked again");
    }

    #[test]
    fn an_orbit_turn_is_not_a_jump_but_a_reset_is() {
        // Half a turn of a radius-2 orbit in one step: 4 units, not a jump.
        assert!(!orbit_listener_jumped(Some([2.0, 0.0, 0.0]), [-2.0, 0.0, 0.0], 2.0));
        // The first step has nothing to jump from.
        assert!(!orbit_listener_jumped(None, [100.0, 0.0, 0.0], 2.0));
        // A reset to somewhere else entirely.
        assert!(orbit_listener_jumped(Some([2.0, 0.0, 0.0]), [40.0, 0.0, 0.0], 2.0));
    }

    /// A weapon the plan holds in the standalone root's hand is readied by
    /// the root (`SoundWorld::set_weapon_holder(weapon, Some(Root))`), and
    /// its effect attachments run under its slot; a variant child weapon and
    /// the root itself are neither (blam-sim `sound_combiners` "Weapons": a
    /// weapon has an emitter only while a unit holds it readied). A weapon
    /// planned under a unit that is itself a child names that child as its
    /// holder.
    #[test]
    fn held_weapons_are_readied_by_the_unit_they_hang_under() {
        use blam_sim::sound::sound_scene::{HeldHand, PlannedOwner, held_weapon_slot};
        let root = OwnerLocator::Standalone { path: "objects\\characters\\masterchief\\masterchief".to_owned() };
        let rifle = "objects\\weapons\\rifle\\assault_rifle\\assault_rifle".to_owned();
        let held = OwnerLocator::Child { parent: Box::new(root.clone()), slot: held_weapon_slot(HeldHand::Primary) };
        let left = OwnerLocator::Child { parent: Box::new(root.clone()), slot: held_weapon_slot(HeldHand::Secondary) };
        let variant_child = OwnerLocator::Child { parent: Box::new(root.clone()), slot: 0 };
        let mut plan = SoundPlan::empty(GameId::Halo4);
        plan.owners = vec![
            planned(root.clone(), None),
            PlannedOwner { held: Some(HeldHand::Primary), definition: Some(rifle.clone()), ..planned(held.clone(), None) },
            PlannedOwner { held: Some(HeldHand::Secondary), definition: Some(rifle.clone()), ..planned(left.clone(), None) },
            planned(variant_child.clone(), None),
        ];
        assert_eq!(weapon_holders(&plan), vec![(OwnerRef::Locator(held), Some(OwnerRef::Root)), (OwnerRef::Locator(left), Some(OwnerRef::Root))]);
        assert_eq!(held_weapon_effects(&plan), vec![(rifle.clone(), u16::MAX), (rifle, u16::MAX - 1)]);
        // Under a child unit: that child holds it; the effect clock's
        // standalone pass does not add it (its parent is no root).
        let deep = OwnerLocator::Child { parent: Box::new(variant_child.clone()), slot: held_weapon_slot(HeldHand::Primary) };
        plan.owners = vec![planned(root, None), planned(variant_child.clone(), None), PlannedOwner { held: Some(HeldHand::Primary), ..planned(deep.clone(), None) }];
        assert_eq!(weapon_holders(&plan), vec![(OwnerRef::Locator(deep), Some(OwnerRef::Locator(variant_child)))]);
        assert!(held_weapon_effects(&plan).is_empty());
    }

    fn planned(locator: OwnerLocator, level_object: Option<u32>) -> blam_sim::sound::sound_scene::PlannedOwner {
        blam_sim::sound::sound_scene::PlannedOwner {
            locator,
            definition: Some("objects\\door\\door".to_owned()),
            kind: None,
            name: None,
            level_object,
            transform: blam_tags::math::matrix_math::IDENTITY_TRANSFORM,
            attachments: Vec::new(),
            sound_scenery: None,
            animation_graph: None,
            effects: Vec::new(),
            device: None,
            markers: Vec::new(),
            parent_marker: None,
            markers_known: true,
            node_zero: None,
            model: None,
            variant: None,
            material_effects: None,
            top_level_for_aoe_damage: false,
            held: None,
        }
    }

    fn attachment(marker: Option<&str>, primary: Option<&str>) -> blam_sim::sound::sound_scene::PlannedAttachment {
        blam_sim::sound::sound_scene::PlannedAttachment {
            ordinal: 0,
            looping: "sound\\hum".to_owned(),
            marker: marker.map(str::to_owned),
            primary_scale: primary.map(str::to_owned),
            alternate_function: None,
            primary_rest: None,
            alternate_rest: None,
            turn_off_with: None,
        }
    }

    #[test]
    fn the_plan_names_the_markers_and_functions_its_hosts_supply() {
        let placement = |row| OwnerLocator::Placement { source: "s".to_owned(), kind: blam_sim::sound::sound_scene::ObjectTypeKey(1), block_index: row };
        let mut plan = SoundPlan::empty(GameId::Halo3);
        let mut a = planned(placement(0), Some(5));
        a.attachments = vec![attachment(Some("engine"), Some("Engine_Hum")), attachment(None, Some("engine_hum"))];
        let mut b = planned(placement(1), Some(6));
        b.attachments = vec![attachment(None, None)];
        let mut root = planned(OwnerLocator::Standalone { path: "objects\\door\\door".to_owned() }, None);
        root.effects = vec!["fx\\spark".to_owned()];
        root.device = Some(Default::default());
        let mut child = planned(OwnerLocator::Child { parent: Box::new(root.locator.clone()), slot: 2 }, None);
        child.device = Some(Default::default());
        child.attachments = vec![attachment(Some("m"), None)];
        plan.owners = vec![a, b, root, child];
        let child_transform = blam_tags::math::matrix_math::IDENTITY_TRANSFORM;
        let inputs = owner_inputs(&plan);
        assert_eq!(
            inputs,
            vec![
                OwnerInputs { level_object: Some(5), markers: true, functions: vec!["engine_hum".to_owned()], children: Vec::new(), nested: Vec::new() },
                OwnerInputs {
                    level_object: None,
                    markers: true,
                    functions: Vec::new(),
                    children: vec![ChildMount {
                        locator: plan.owners[3].locator.clone(),
                        parent: None,
                        parent_marker: None,
                        frame: MountFrame::Origin,
                        parent_planned: blam_tags::math::matrix_math::IDENTITY_TRANSFORM,
                        planned: child_transform,
                        node_zero: None,
                    }],
                    nested: Vec::new(),
                },
            ],
            "b reads nothing; the child is listed under its root to be posed from it"
        );
        let devices = device_entries(&plan, &SilentRoots::new(), &HashMap::new());
        assert_eq!(devices.iter().map(|d| (d.owner, d.child.clone())).collect::<Vec<_>>(), vec![(0, Vec::new()), (0, vec![2])]);
    }

    /// A loop's `turn off with` is part of its scale function, so in every
    /// title and view the host is asked for a gated loop's scales and never
    /// for the gate: a placed object, a standalone one of any kind, and a
    /// variant child whose scales its root answers.
    #[test]
    fn every_view_asks_for_a_gated_loops_scales_and_not_its_gate() {
        use blam_sim::objects::object_placement::ObjectType;
        let gated = |locator: OwnerLocator, level_object: Option<u32>, kind: ObjectType| blam_sim::sound::sound_scene::PlannedOwner {
            kind: Some(kind.into()),
            attachments: vec![blam_sim::sound::sound_scene::PlannedAttachment {
                alternate_function: Some("Speed".to_owned()),
                turn_off_with: Some("my_gate".to_owned()),
                ..attachment(None, Some("Audio"))
            }],
            ..planned(locator, level_object)
        };
        let (placed, standalone) = (placement_locator(3), OwnerLocator::Standalone { path: "objects\\a\\a".to_owned() });
        let child_of = |root: &OwnerLocator| OwnerLocator::Child { parent: Box::new(root.clone()), slot: 0 };
        let views = [
            ("a placed crate", Some(5), vec![gated(placed.clone(), Some(5), ObjectType::Crate)]),
            ("a placed vehicle", Some(5), vec![gated(placed.clone(), Some(5), ObjectType::Vehicle)]),
            ("a standalone vehicle", None, vec![gated(standalone.clone(), None, ObjectType::Vehicle)]),
            ("a standalone crate", None, vec![gated(standalone.clone(), None, ObjectType::Crate)]),
            ("a placed root's child", Some(5), vec![planned(placed.clone(), Some(5)), gated(child_of(&placed), None, ObjectType::Weapon)]),
            ("a standalone root's child", None, vec![planned(standalone.clone(), None), gated(child_of(&standalone), None, ObjectType::Weapon)]),
        ];
        for game in [GameId::HaloCe, GameId::Halo2, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp] {
            for (view, level_object, owners) in &views {
                let mut plan = SoundPlan::empty(game);
                plan.owners = owners.clone();
                for owner in owners {
                    if let OwnerLocator::Child { parent, .. } = &owner.locator {
                        let answered = ["audio", "speed"].map(|name| (name.to_owned(), (**parent).clone()));
                        plan.function_sources.insert(owner.locator.clone(), answered.to_vec());
                    }
                }
                let inputs = owner_inputs(&plan);
                let root = inputs.iter().find(|i| i.level_object == *level_object).unwrap_or_else(|| panic!("{game:?}: {view} is asked for nothing"));
                assert_eq!(root.functions, ["audio", "speed"], "{game:?}: {view}");
            }
        }
    }

    /// The value a host sends for a scale carries its gate: off, the scale
    /// goes as NaN (inactive) whatever its magnitude, in an object view
    /// (`values_with_activity`) and at rest in a level (`RestObject`), by
    /// Halo 2's rule and the later titles'. Halo CE's outputs do the same
    /// (`CeObjectFunctions::outputs_active`; sent as
    /// `ce_scales_read_the_named_outputs` checks).
    #[test]
    fn a_gated_scale_is_sent_inactive_while_its_gate_is_off() {
        use blam_sim::objects::object_functions::{FunctionInputs, FunctionRules, halo3::halo3_test_functions};
        const GEOMETRY_ID: u64 = 1;
        let names = ["audio".to_owned()];
        for rules in [FunctionRules::LastOfNameStands, FunctionRules::FirstOfNameAnswers] {
            let mut functions = halo3_test_functions(*b"bloc", 0, &[("my_power", "audio", 0.5)]);
            functions.rules = rules;
            functions.functions[0].turn_off_with = "my_gate".to_owned();
            let functions = Arc::new(functions);
            for gate in [0.0, 1.0] {
                let set = [("my_power", 1.0), ("my_gate", gate)];
                let mut inputs = FunctionInputs::new();
                for (name, value) in set {
                    inputs.insert(GEOMETRY_ID, name, value);
                }
                let live = functions.values_with_activity(&inputs, GEOMETRY_ID, &names, 0.0, 0);
                let (name, value, active) = &live[0];
                let live = inputs.sound_value(GEOMETRY_ID, name, *value, *active);
                let rest = RestObject { functions: Some(Arc::clone(&functions)), inputs: set.into_iter().map(|(name, value)| (name.to_owned(), value)).collect(), object: 4 };
                for sent in [live, rest.values(&names, 0.0)[0].1] {
                    assert_eq!(sent.is_finite(), gate > 0.0, "the gate at {gate} sends {sent}");
                    assert!(sent.is_nan() || (sent - 0.5).abs() < 1e-6, "{sent}");
                }
            }
        }
    }

    #[test]
    fn tag_paths_drop_only_the_extension() {
        assert_eq!(tag_path_of("objects/a.b/c.scenery"), "objects\\a.b\\c");
        assert_eq!(tag_path_of("objects\\c"), "objects\\c");
    }

    fn step(from: u64, to: u64) -> Step {
        Step { epoch: 0, sequence: 1, from: Tick(from), to: Tick(to), fraction: 0.0, discontinuity: None, tick_rate: 60.0 }
    }

    #[test]
    fn a_frame_lands_inside_its_step() {
        let s = step(100, 104);
        assert_eq!(frame_time(&s, 10.0, 12.0, 10.0), TickTime::at(Tick(100)));
        let mid = frame_time(&s, 10.0, 12.0, 11.0);
        assert_eq!(mid.tick, Tick(102));
        // The interval's end belongs to the next step.
        assert!(frame_time(&s, 10.0, 12.0, 12.0).tick < Tick(104));
    }

    fn cue(animation_name: &str, frame: u16, ordinal: u16) -> AnimationSoundCue {
        AnimationSoundCue {
            graph: "objects\\thing\\thing".to_owned(),
            animation: 3,
            animation_name: animation_name.to_owned(),
            frame,
            sound: "sound\\thing".to_owned(),
            marker: None,
            ordinal,
            source: "graph",
            flags: Vec::new(),
            footstep: false,
        }
    }

    #[test]
    fn scripted_cues_match_the_supplying_graph_and_local_animation_row() {
        let mut selected = audition_clip(10, 0);
        selected.graph = "Objects/Thing/Thing".into();
        let other_graph = AnimationSoundCue { graph: "parent".into(), ..cue("idle", 2, 1) };
        let other_row = AnimationSoundCue { animation: selected.animation + 1, ..cue("idle", 3, 2) };
        let sounds = AnimationSounds {
            cues: vec![cue("idle", 1, 0), other_graph.clone(), other_row.clone()],
            effect_cues: vec![cue("idle", 4, 3), other_graph, other_row],
            ..AnimationSounds::default()
        };
        let clip = AnimationAudition::new(7, selected.graph.clone(), selected.clone(), false).travel(0.2).unwrap();
        let step = step(0, 12);
        let mut exact = StepEvents::default();
        clip_cues_exact(7, &sounds, &selected, &clip, &step, TickTime::at(step.from), GameId::Halo2, &mut exact);
        exact.sort();
        assert!(matches!(exact.events.as_slice(), [
            StepEvent { owner: 7, kind: StepEventKind::AnimationCue { table: AnimationCueTable::Sound, index: 0, .. }, .. },
            StepEvent { owner: 7, kind: StepEventKind::AnimationCue { table: AnimationCueTable::Effect, index: 3, .. }, .. },
        ]));
        let mut ordinary = StepEvents::default();
        clip_cues_for(7, &sounds, &selected.graph, &clip, &step, None, GameId::Halo2, &mut ordinary);
        assert_eq!(ordinary.events.len(), 6);
    }

    /// The clip wraps inside one step: the unwrapped interval crosses the
    /// cue before the end and again after the loop frame, in frame order.
    #[test]
    fn an_unwrapped_interval_crosses_a_cue_on_both_laps() {
        let sounds = AnimationSounds { cues: vec![cue("idle", 2, 0), cue("idle", 8, 1), cue("walk", 2, 0)], ..AnimationSounds::default() };
        let clip = ClipPlay { name: "IDLE".to_owned(), from: 7.0, to: 13.0, frame_count: 10.0, loop_frame: 0.0, reverse: false, ended: false };
        let mut events = StepEvents::default();
        clip_cues(&sounds, "objects\\thing\\thing", &clip, &step(0, 12), GameId::Halo3, &mut events);
        let frames: Vec<(u16, f32)> = events
            .events
            .iter()
            .map(|e| match &e.kind {
                StepEventKind::AnimationCue { index, .. } => (*index, e.at.as_ticks() as f32),
                other => panic!("{other:?}"),
            })
            .collect();
        // Frame 8 (ordinal 1) at 1/6 of the step, frame 12 (2 on the second
        // lap, ordinal 0) at 5/6.
        assert_eq!(frames.len(), 2, "{frames:?}");
        assert_eq!(frames[0].0, 1);
        assert!((frames[0].1 - 2.0).abs() < 1e-3, "{frames:?}");
        assert_eq!(frames[1].0, 0);
        assert!((frames[1].1 - 10.0).abs() < 1e-3, "{frames:?}");
        // A clip that does not loop does not come round again.
        let once = ClipPlay { loop_frame: 10.0, to: 10.0, ..clip };
        let mut events = StepEvents::default();
        clip_cues(&sounds, "g", &once, &step(0, 6), GameId::Halo3, &mut events);
        assert_eq!(events.events.len(), 1);
    }

    /// inherited-audio.md #3: each event names the graph that supplies its
    /// cue (an inherited parent clip's cue names the parent), not the
    /// owner's graph the plan is keyed by; a cue naming none falls back to
    /// the owner's.
    #[test]
    fn clip_cues_name_the_supplying_graph() {
        let parent = AnimationSoundCue { graph: "objects\\parent\\parent".to_owned(), ..cue("idle", 2, 0) };
        let unnamed = AnimationSoundCue { graph: String::new(), ..cue("idle", 4, 1) };
        let sounds = AnimationSounds { cues: vec![parent, unnamed, cue("idle", 6, 2)], ..AnimationSounds::default() };
        let clip = ClipPlay { name: "idle".to_owned(), from: 0.0, to: 10.0, frame_count: 10.0, loop_frame: 10.0, reverse: false, ended: false };
        let mut events = StepEvents::default();
        clip_cues(&sounds, "objects\\child\\child", &clip, &step(0, 10), GameId::Halo3, &mut events);
        let graphs: Vec<&str> = events.events.iter().filter_map(|e| if let StepEventKind::AnimationCue { graph, .. } = &e.kind { Some(graph.as_str()) } else { None }).collect();
        assert_eq!(graphs, vec!["objects\\parent\\parent", "objects\\child\\child", "objects\\thing\\thing"]);
    }

    /// W6: an animation's effect cues cross as its sound cues do, as
    /// `AnimationCueTable::Effect` cues naming their row; a scrub without
    /// frame audition fires neither table.
    #[test]
    fn effect_cues_cross_like_sound_cues_and_a_plain_scrub_fires_none() {
        let effect = AnimationSoundCue { sound: "fx\\muzzle".to_owned(), marker: Some("primary trigger".to_owned()), ..cue("fire", 4, 0) };
        let sounds = AnimationSounds { cues: vec![cue("fire", 2, 0)], effect_cues: vec![effect], ..AnimationSounds::default() };
        let clip = ClipPlay { name: "fire".to_owned(), from: 0.0, to: 10.0, frame_count: 10.0, loop_frame: 10.0, reverse: false, ended: false };
        let tables = |motion: &ClipMotion, audition: bool| -> Vec<(AnimationCueTable, u16)> {
            let mut events = StepEvents::default();
            if let Some(clip) = cue_clip(motion, audition) {
                clip_cues(&sounds, "g", clip, &step(0, 10), GameId::Halo3, &mut events);
            }
            events.events.iter().filter_map(|e| if let StepEventKind::AnimationCue { table, frame, .. } = &e.kind { Some((*table, *frame)) } else { None }).collect()
        };
        let played = tables(&ClipMotion::Played(clip.clone()), false);
        assert_eq!(played, vec![(AnimationCueTable::Sound, 2), (AnimationCueTable::Effect, 4)]);
        assert!(tables(&ClipMotion::Scrubbed(clip.clone()), false).is_empty(), "a scrub is a seek");
        assert_eq!(tables(&ClipMotion::Scrubbed(clip), true).len(), 2, "frame audition fires both tables");
    }

    /// The object host's cue path for one clip (`host_clip_cues`, as
    /// `SceneAudio::advance` takes it), driven as the host drives it: the
    /// game's world clock accepts each pass, and the clip travels the same
    /// time at the authored 30 frames a second, wrapping to its loop frame.
    /// The six-frame control of `animation-sync.md`: frames 0–5.
    struct CueHost {
        clock: WorldClock,
        cues: CueClock,
        /// Where the clip stands (inside it, wrapped).
        frame: f32,
        loop_frame: f32,
        game: GameId,
    }

    const SIX_FRAMES: f32 = 6.0;

    impl CueHost {
        fn new(game: GameId, loop_frame: f32) -> Self {
            Self { clock: WorldClock::for_game(game), cues: CueClock::default(), frame: 0.0, loop_frame, game }
        }

        /// Frames the clip travels in `ticks` of the world clock.
        fn frames(&self, ticks: f64) -> f32 {
            (ticks * f64::from(AUTHORED_TICK_RATE) / f64::from(self.clock.tick_rate())) as f32
        }

        /// The clip's next place after an unwrapped `to`.
        fn wrap(&self, to: f32) -> f32 {
            let lap = SIX_FRAMES - self.loop_frame;
            if to < SIX_FRAMES || lap <= 0.0 { to.min(SIX_FRAMES) } else { self.loop_frame + (to - self.loop_frame) % lap }
        }

        fn clip(&self, to: f32) -> ClipPlay {
            ClipPlay { name: "idle".to_owned(), from: self.frame, to, frame_count: SIX_FRAMES, loop_frame: self.loop_frame, reverse: false, ended: false }
        }

        /// One pass of exactly `ticks` ticks of play (a regular update).
        fn play_ticks(&mut self, ticks: u64, sounds: &AnimationSounds) -> Vec<(u16, f64)> {
            let step = self.clock.advance_ticks(ticks);
            let clip = self.clip(self.frame + self.frames(ticks as f64));
            self.frame = self.wrap(clip.to);
            self.run(&step, &ClipMotion::Played(clip), sounds)
        }

        /// One pass of `ticks` (fractional) of host time (an irregular
        /// update: the clock carries the fraction).
        fn play_time(&mut self, ticks: f64, sounds: &AnimationSounds) -> Vec<(u16, f64)> {
            let step = self.clock.accept(ticks / f64::from(self.clock.tick_rate()), 0.0);
            let clip = self.clip(self.frame + self.frames(ticks));
            self.frame = self.wrap(clip.to);
            self.run(&step, &ClipMotion::Played(clip), sounds)
        }

        /// The cues (row ordinal, host time in ticks) a pass with `motion`
        /// fires.
        fn run(&mut self, step: &Step, motion: &ClipMotion, sounds: &AnimationSounds) -> Vec<(u16, f64)> {
            let mut out = StepEvents::default();
            host_clip_cues(&mut self.cues, step, motion, false, Some((sounds, "objects\\thing\\thing")), self.game, &mut out);
            out.events
                .iter()
                .map(|e| match &e.kind {
                    StepEventKind::AnimationCue { index, .. } => (*index, e.at.as_ticks()),
                    other => panic!("{other:?}"),
                })
                .collect()
        }
    }

    /// The tick a cue landed on (its host time, a hair of float slack).
    fn cue_tick(at: f64) -> u64 {
        (at + 1e-3).floor() as u64
    }

    /// readiness-ce-h2.md "Cue boundaries", animation-sync.md (CE Sapien
    /// `0x58d000`): a six-frame clip looping to frame 2 delivers its frame-2
    /// cue on ticks 2, 6 and 10 through the host's path, under regular
    /// one-tick updates and irregular ones alike; then a pause, a seek
    /// (a scrub without frame audition), a held reload's pose and a
    /// repeated draw fire nothing, and play goes on firing.
    #[test]
    fn ce_host_cues_land_on_ticks_2_6_10_and_never_on_pause_seek_or_reload() {
        let sounds = AnimationSounds { cues: vec![cue("idle", 2, 0)], ..AnimationSounds::default() };
        let mut regular = CueHost::new(GameId::HaloCe, 2.0);
        assert_eq!(regular.clock.tick_rate(), 30.0, "CE's tick is the authored frame");
        let ticks: Vec<u64> = (0..12).flat_map(|_| regular.play_ticks(1, &sounds)).map(|(_, at)| cue_tick(at)).collect();
        assert_eq!(ticks, vec![2, 6, 10]);
        // Irregular passes (host time in ticks; no boundary on a whole
        // tick): 0.4, 1.7, 3.9, 4.8, 7.9, 9.6, 11.9.
        let mut irregular = CueHost::new(GameId::HaloCe, 2.0);
        let ticks: Vec<u64> = [0.4, 1.3, 2.2, 0.9, 3.1, 1.7, 2.3].into_iter().flat_map(|d| irregular.play_time(d, &sounds)).map(|(_, at)| cue_tick(at)).collect();
        assert_eq!(ticks, vec![2, 6, 10], "the partition does not move a cue");
        // Stand on frame 2 again for the controls below.
        let host = &mut regular;
        host.frame = 2.0;
        // Pause: the clock holds, the clip does not move.
        host.clock.set_paused(true);
        let paused = host.clock.accept(0.5, 0.0);
        assert_eq!(paused.ticks(), 0);
        assert!(host.run(&paused, &ClipMotion::None, &sounds).is_empty(), "a pause fires nothing");
        host.clock.set_paused(false);
        // A seek: the user scrubs back over frame 2 (frame audition off).
        host.clock.seek(Tick(40));
        let seek = host.clock.advance_ticks(1);
        let scrub = ClipPlay { from: 1.0, to: 3.0, ..host.clip(3.0) };
        assert!(host.run(&seek, &ClipMotion::Scrubbed(scrub), &sounds).is_empty(), "a seek fires nothing");
        // A held reload draws its held pose: no clip travel.
        host.clock.discontinuity(Discontinuity::Reload);
        let reload = host.clock.advance_ticks(1);
        assert!(host.run(&reload, &ClipMotion::None, &sounds).is_empty(), "a held reload fires nothing");
        // A repeated draw advances no tick and moves no clip.
        let redraw = host.clock.accept(0.0, 0.0);
        assert!(host.run(&redraw, &ClipMotion::None, &sounds).is_empty(), "a repeated draw fires nothing");
        // Control: playing on from frame 2 fires it on this pass.
        let now = host.clock.now().0;
        let fired = host.play_ticks(1, &sounds);
        assert_eq!(fired.iter().map(|(_, at)| cue_tick(*at)).collect::<Vec<_>>(), vec![now]);
    }

    /// readiness-ce-h2.md "Cue boundaries", animation-sync.md (H2 tag test
    /// `0x68af30`, half-open `[from, to)`): Halo 2's two rows on frame 2
    /// both fire, in storage order, at the same moments under regular and
    /// irregular updates (frame 2 of each lap: frames 2, 6 and 10 at 30 a
    /// second, ticks 4, 12 and 20 at 60 Hz); a clip that does not loop
    /// fires its final-frame cue once on natural completion and never on a
    /// pause that stops short of it.
    #[test]
    fn h2_host_cues_keep_both_rows_and_fire_the_terminal_cue_once() {
        let sounds = AnimationSounds { cues: vec![cue("idle", 2, 0), cue("idle", 2, 1)], ..AnimationSounds::default() };
        let mut regular = CueHost::new(GameId::Halo2, 2.0);
        let rate = f64::from(regular.clock.tick_rate());
        let expected: Vec<(u16, f64)> = [2.0, 6.0, 10.0].into_iter().flat_map(|frame: f64| [(0, frame * rate / 30.0), (1, frame * rate / 30.0)]).collect();
        let total = (12.0 * rate / 30.0) as u64;
        let fired: Vec<(u16, f64)> = (0..total).flat_map(|_| regular.play_ticks(1, &sounds)).collect();
        let close = |a: &[(u16, f64)], b: &[(u16, f64)]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.0 == y.0 && (x.1 - y.1).abs() < 1e-3);
        assert!(close(&fired, &expected), "{fired:?} != {expected:?}");
        // Irregular passes, in ticks (no boundary on a whole tick).
        let mut irregular = CueHost::new(GameId::Halo2, 2.0);
        let scale = rate / 60.0;
        let fired: Vec<(u16, f64)> = [0.7, 3.2, 1.9, 6.4, 2.6, 5.5, 3.3].into_iter().flat_map(|d| irregular.play_time(d * scale, &sounds)).collect();
        assert!(close(&fired, &expected), "the partition does not move a cue: {fired:?}");
        // The terminal cue: frame 5 of a clip that does not loop.
        let terminal = AnimationSounds { cues: vec![cue("idle", 5, 0)], ..AnimationSounds::default() };
        let mut once = CueHost::new(GameId::Halo2, SIX_FRAMES);
        let to_last = (5.0 * rate / 30.0) as u64 - 1;
        let early: Vec<(u16, f64)> = (0..to_last).flat_map(|_| once.play_ticks(1, &terminal)).collect();
        assert!(early.is_empty(), "frame 5 is not reached yet: {early:?}");
        // A pause that clamps at the last pose is no completion.
        let held = once.clock.advance_ticks(1);
        let clamped = once.clip(5.0);
        assert!(once.run(&held, &ClipMotion::Played(clamped.clone()), &terminal).is_empty(), "no flush without completion");
        // Natural completion: the terminal interval fires frame 5 once.
        let last = once.clock.advance_ticks(1);
        let ended = ClipPlay { ended: true, ..clamped };
        let fired = once.run(&last, &ClipMotion::Played(ended), &terminal);
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert!(fired[0].1 < last.to.0 as f64 && fired[0].1 >= last.from.0 as f64, "inside its step: {fired:?}");
        // Stopped: nothing after.
        let after = once.clock.advance_ticks(4);
        assert!(once.run(&after, &ClipMotion::None, &terminal).is_empty());
    }

    /// Contract 1: a scrub back over a cue carries `reverse`, and the cues
    /// land in the order the clip met them (the later frame first).
    #[test]
    fn a_reverse_interval_meets_its_cues_last_frame_first() {
        let sounds = AnimationSounds { cues: vec![cue("idle", 2, 0), cue("idle", 8, 1)], ..AnimationSounds::default() };
        let clip = ClipPlay { name: "idle".to_owned(), from: 0.0, to: 10.0, frame_count: 10.0, loop_frame: 10.0, reverse: true, ended: false };
        let mut events = StepEvents::default();
        clip_cues(&sounds, "g", &clip, &step(0, 10), GameId::Halo3, &mut events);
        let found: Vec<(u16, f64, bool)> = events
            .events
            .iter()
            .map(|e| match &e.kind {
                StepEventKind::AnimationCue { index, reverse, .. } => (*index, e.at.as_ticks(), *reverse),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(found.len(), 2, "{found:?}");
        // Frame 8 is met 2 frames in, frame 2 at 8.
        assert_eq!((found[0].0, found[1].0), (1, 0));
        assert!((found[0].1 - 2.0).abs() < 1e-3 && (found[1].1 - 8.0).abs() < 1e-3, "{found:?}");
        assert!(found.iter().all(|(_, _, reverse)| *reverse));
        // Forward, the same cues carry no `reverse`.
        let mut events = StepEvents::default();
        clip_cues(&sounds, "g", &ClipPlay { reverse: false, ..clip }, &step(0, 10), GameId::Halo3, &mut events);
        assert!(events.events.iter().all(|e| matches!(e.kind, StepEventKind::AnimationCue { reverse: false, .. })));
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

    fn placement_locator(block_index: u32) -> OwnerLocator {
        OwnerLocator::Placement { source: "levels\\a\\a".to_owned(), kind: blam_sim::sound::sound_scene::ObjectTypeKey(0), block_index }
    }

    /// An object the editor deleted or replaced leaves the plan with its
    /// variant children; the others and the environment stay.
    #[test]
    fn deleted_level_objects_leave_the_plan_with_their_children() {
        let mut plan = SoundPlan::empty(GameId::Halo2);
        let kept = planned(placement_locator(0), Some(0));
        let gone = planned(placement_locator(1), Some(1));
        let child = planned(OwnerLocator::Child { parent: Box::new(gone.locator.clone()), slot: 2 }, None);
        let environment = planned(OwnerLocator::Environment, None);
        plan.owners = vec![kept.clone(), gone, child, environment.clone()];
        drop_level_objects(&mut plan, &SilentRoots::new(), &[1]);
        assert_eq!(plan.owners.iter().map(|o| o.locator.clone()).collect::<Vec<_>>(), vec![kept.locator, environment.locator]);
        let before = plan.owners.len();
        drop_level_objects(&mut plan, &SilentRoots::new(), &[]);
        assert_eq!(plan.owners.len(), before);
    }

    /// A silent root (a placement that makes no sound, so the plan holds
    /// no entry for it) still addresses its variant children's step
    /// events, function values and removals (`event_target`, the same
    /// resolution as `input_root`), and deleting it drops its children
    /// from the plan. The control: without the silent roots neither.
    #[test]
    fn a_silent_roots_children_resolve_and_leave_with_it() {
        let root = placement_locator(3);
        let turret = OwnerLocator::Child { parent: Box::new(root.clone()), slot: 1 };
        let mut plan = SoundPlan::empty(GameId::Halo2);
        plan.owners = vec![planned(turret.clone(), None), planned(placement_locator(0), Some(0))];
        let mut silent = SilentRoots::new();
        silent.insert(root.clone(), SilentRoot { level_object: 11, transform: blam_tags::math::matrix_math::IDENTITY_TRANSFORM });
        assert_eq!(event_target(&plan, &SilentRoots::new(), &turret), None, "the control: an unplanned root cannot be addressed");
        assert_eq!(event_target(&plan, &silent, &turret), Some((11, vec![1])));
        assert_eq!(event_target(&plan, &silent, &root), Some((11, Vec::new())));
        // Its child's function values reach the clock under the root's
        // index and the child's path.
        let mut clock = EffectClock::default();
        let mut seen = Arc::new(OwnerFunctions::new());
        let pose = OwnerPose { owner: OwnerRef::Locator(turret.clone()), transform: blam_tags::math::matrix_math::IDENTITY_TRANSFORM, markers: Vec::new(), functions: vec![("spin".to_owned(), 0.5)], node_zero: None, teleported: false, speed: None };
        apply_effect_scales(&mut clock, &mut seen, &plan, &SilentRoots::new(), (std::slice::from_ref(&pose), &[]), None);
        assert!(seen.is_empty(), "the control: no target without the silent roots");
        apply_effect_scales(&mut clock, &mut seen, &plan, &silent, (&[pose], &[]), None);
        assert_eq!(seen.get(&(11, vec![1])), Some(&vec![("spin".to_owned(), 0.5)]));
        // So do those the host sends by locator; the silent root's answers
        // to its children are no run's.
        let nested = [(turret, vec![("spin".to_owned(), 0.75)]), (root, vec![("engine".to_owned(), 1.0)])];
        apply_effect_scales(&mut clock, &mut seen, &plan, &silent, (&[], &nested), None);
        assert_eq!(*seen, OwnerFunctions::from([((11, vec![1]), vec![("spin".to_owned(), 0.75)])]));
        // Deleting the silent root drops its child; the other owner stays.
        let mut control = plan.clone();
        drop_level_objects(&mut control, &SilentRoots::new(), &[11]);
        assert_eq!(control.owners.len(), 2, "the control: the child's root is not found");
        drop_level_objects(&mut plan, &silent, &[11]);
        assert_eq!(plan.owners.iter().map(|o| o.locator.clone()).collect::<Vec<_>>(), vec![placement_locator(0)]);
    }

    fn times() -> blam_sim::effects::effects::times::EffectTimes {
        blam_sim::effects::effects::times::EffectTimes { events: Vec::new(), loop_start: 0, parallel: false, once: false, offset: 0.0, rolls: None }
    }

    /// effect-producers.md #8 through the host: an attachment run's A
    /// follows the function values the host sends (the card's overrides
    /// included). The clock's scale functions are asked of the host
    /// (under the root for a standalone object, under the level object
    /// otherwise; a planned child's by its locator there, an unplanned
    /// one's not), a job's clock starts from the last values seen, and a
    /// value sent while the run plays reaches it as `EffectScaled`, a
    /// child's as a root's; an inactive one gives back the value at rest.
    #[test]
    fn effect_scales_follow_the_hosts_function_values() {
        let running = || blam_sim::effects::effects::times::EffectTimes::of_events(&[([0.0, 0.0], [1.0, 1.0])], false);
        let mut clock = EffectClock::default();
        clock.push_scaled_by(0, Vec::new(), "fx\\hum", 0, running(), Some(0.25), "engine_hum");
        clock.push_scaled_by(0, vec![1], "fx\\child_hum", 0, running(), Some(0.25), "child_power");
        clock.push(0, Vec::new(), "fx\\plain", 1, running());
        clock.push_scaled_by(0, vec![2], "fx\\unplanned", 0, running(), Some(0.25), "unplanned");
        // What the host is asked for.
        for (root, standalone, level_object) in [(OwnerLocator::Standalone { path: "objects\\a\\a".to_owned() }, true, None), (placement_locator(0), false, Some(0))] {
            let child = OwnerLocator::Child { parent: Box::new(root.clone()), slot: 1 };
            let mut plan = SoundPlan::empty(GameId::Halo3);
            plan.owners = vec![planned(root, level_object), planned(child.clone(), None)];
            let mut inputs = Vec::new();
            add_effect_scale_functions(&mut inputs, &clock.scale_functions(), standalone, &plan, &SilentRoots::new());
            assert_eq!(inputs.len(), 1);
            assert_eq!((inputs[0].level_object, inputs[0].functions.clone()), (level_object, vec!["engine_hum".to_owned()]));
            assert_eq!(inputs[0].nested, vec![NestedInput { locator: child.clone(), slots: vec![1], functions: vec!["child_power".to_owned()] }]);
            // The child's value reaches its run, and no other.
            let (mut clock, mut seen) = (clock.clone(), Arc::new(OwnerFunctions::new()));
            apply_effect_scales(&mut clock, &mut seen, &plan, &SilentRoots::new(), (&[], &[(child, vec![("child_power".to_owned(), 0.75)])]), None);
            assert_eq!([0, 1].map(|run| clock.run_scale(run)), [Some(0.25), Some(0.75)]);
        }
        // A job's clock starts from the values last seen; an inactive or
        // unsent one keeps the value at rest.
        let mut seen: OwnerFunctions = HashMap::new();
        seen.insert((0, Vec::new()), vec![("ENGINE_HUM".to_owned(), 0.6)]);
        assert_eq!(host_scale(&seen, 0, &[], Some("engine_hum")), Some(0.6));
        assert_eq!(host_scale(&seen, 0, &[], None), None);
        assert_eq!(host_scale(&seen, 3, &[], Some("engine_hum")), None);
        seen.insert((0, Vec::new()), vec![("engine_hum".to_owned(), f32::NAN)]);
        assert_eq!(host_scale(&seen, 0, &[], Some("engine_hum")), None, "inactive: at rest");
        // Live: the root's pose carries the value; the run reports it.
        let plan = SoundPlan::empty(GameId::Halo3);
        let mut seen = Arc::new(OwnerFunctions::new());
        let pose = |value: f32| OwnerPose { owner: OwnerRef::Root, transform: blam_tags::math::matrix_math::IDENTITY_TRANSFORM, markers: Vec::new(), functions: vec![("engine_hum".to_owned(), value)], node_zero: None, teleported: false, speed: None };
        let scaled = |out: &StepEvents| out.events.iter().filter_map(|e| match &e.kind {
            StepEventKind::EffectStarted { instance: 0, scale, .. } => Some(*scale),
            StepEventKind::EffectScaled { instance: 0, scale, .. } => Some(Some(*scale)),
            _ => None,
        }).collect::<Vec<_>>();
        apply_effect_scales(&mut clock, &mut seen, &plan, &SilentRoots::new(), (&[pose(0.5)], &[]), None);
        assert_eq!(seen.get(&(0, Vec::new())), Some(&vec![("engine_hum".to_owned(), 0.5)]));
        let mut world_clock = WorldClock::new(60.0);
        let mut out = StepEvents::default();
        clock.events(&world_clock.advance_ticks(2), &mut out);
        assert_eq!(scaled(&out), vec![Some(0.5)], "the start carries the host's value");
        apply_effect_scales(&mut clock, &mut seen, &plan, &SilentRoots::new(), (&[pose(0.9)], &[]), None);
        let mut out = StepEvents::default();
        clock.events(&world_clock.advance_ticks(2), &mut out);
        assert_eq!(scaled(&out), vec![Some(0.9)], "the override reaches the running run");
        apply_effect_scales(&mut clock, &mut seen, &plan, &SilentRoots::new(), (&[pose(f32::NAN)], &[]), None);
        let mut out = StepEvents::default();
        clock.events(&world_clock.advance_ticks(2), &mut out);
        assert_eq!(scaled(&out), vec![Some(0.25)], "inactive: back at rest");
    }

    #[test]
    fn cached_effect_scales_preserve_events_and_function_history_in_mcc() {
        for game in GameId::ALL.into_iter().filter(|game| *game != GameId::CampaignEvolved) {
            let plan = SoundPlan::empty(game);
            let silent = SilentRoots::new();
            let mut cached = EffectClock::default();
            let running = EffectTimes::of_events(&[([0.0, 0.0], [1.0, 1.0])], false);
            cached.push_scaled_by(3, Vec::new(), "effects\\attachment", 0, running, Some(0.25), "scale");
            let cache = LevelFrameCache::new(&plan, &silent, cached.scale_functions());
            // A later one-shot has explicit scale but no live scale function.
            cached.start_effect_scaled(7, Vec::new(), "effects\\edge", times(), TickTime::at(Tick(0)), 60.0, Some(0.5), None);
            let mut uncached = cached.clone();
            let mut cached_seen = Arc::new(OwnerFunctions::new());
            let mut uncached_seen = Arc::new(OwnerFunctions::new());
            let mut clock = WorldClock::new(60.0);
            for (value, scale) in [(0.6, 0.6), (0.8, 0.8), (f32::INFINITY, 0.25)] {
                let poses = [3, 7].map(|row| OwnerPose {
                    owner: OwnerRef::LevelObject(row), transform: translation([0.0; 3]),
                    markers: Vec::new(), functions: vec![("scale".to_owned(), value)],
                    node_zero: None, teleported: false, speed: None,
                });
                apply_effect_scales(&mut cached, &mut cached_seen, &plan, &silent, (&poses, &[]), Some(&cache.scale_targets));
                apply_effect_scales(&mut uncached, &mut uncached_seen, &plan, &silent, (&poses, &[]), None);
                assert_eq!(cached_seen, uncached_seen, "{game:?}");
                assert_eq!(cached_seen.get(&(7, Vec::new())), Some(&poses[1].functions));
                assert_eq!(cached.run_scale(0), Some(scale));
                assert_eq!(cached.run_scale(1), Some(0.5));
                let step = clock.advance_ticks(2);
                let mut actual = StepEvents::default();
                let mut expected = StepEvents::default();
                cached.events(&step, &mut actual);
                uncached.events(&step, &mut expected);
                assert_eq!(actual, expected, "{game:?}");
            }
        }
    }

    /// A deleted child's runs are found by its path (and those below it);
    /// its siblings' and other owners' are not.
    #[test]
    fn a_deleted_childs_runs_are_found_by_its_path() {
        let mut clock = EffectClock::default();
        clock.push(3, Vec::new(), "fx\\root", 0, times());
        clock.push(3, vec![1], "fx\\child", 0, times());
        clock.push(3, vec![1, 0], "fx\\grandchild", 0, times());
        clock.push(3, vec![2], "fx\\sibling", 0, times());
        clock.push(4, vec![1], "fx\\other", 0, times());
        assert_eq!(runs_under(&clock, 3, &[1]), vec![1, 2]);
        assert_eq!(runs_under(&clock, 3, &[]), vec![0, 1, 2, 3]);
        assert!(runs_under(&clock, 5, &[]).is_empty());
    }

    /// A deleted level object's running effect: Halo 4 and H2AMP detach
    /// it (H4 `0x140370D10`, H2AMP `0x14036DED0`: it ends after its
    /// `death_delay`, not on the next step); Halo 3 and Reach run it one
    /// more update and end it in that update (Ares `effect_delete_internal`
    /// 0x180307650, Reach `0x1403698E0`: its looping sounds stop then);
    /// Halo 2 stops it with its object (`0x86E010` → `0x514920`): both end
    /// on the next step.
    #[test]
    fn a_removed_owners_runs_end_as_the_title_does() {
        let running = || blam_sim::effects::effects::times::EffectTimes::of_events(&[([0.0, 0.0], [1.0, 1.0])], false);
        for (game, detached) in [(GameId::Halo4, true), (GameId::Halo2Amp, true), (GameId::Halo3, false), (GameId::HaloReach, false), (GameId::Halo2, false)] {
            let plan = SoundPlan::empty(game);
            let mut clock = EffectClock::default();
            clock.push(3, Vec::new(), "fx\\hum", 0, running());
            clock.push(4, Vec::new(), "fx\\other", 0, running());
            let mut world_clock = WorldClock::new(60.0);
            let mut out = StepEvents::default();
            clock.events(&world_clock.advance_ticks(10), &mut out);
            // A death delay of 0.5 s: 30 updates.
            clock.set_death_delay(0, 0.5);
            cancel_removed(&mut clock, &plan, &SilentRoots::new(), &[OwnerRef::LevelObject(3)]);
            // Halo 3 / Reach: detached until the next update ends it.
            let last_update = OwnerRemoval::of(game) == OwnerRemoval::LastUpdate;
            assert_eq!(clock.is_detached(0), detached || last_update, "{game:?}");
            assert!(!clock.is_detached(1), "{game:?}");
            let ended = |out: &StepEvents| out.events.iter().filter(|e| matches!(e.kind, StepEventKind::EffectEnded { cancelled: true, instance: 0, .. })).count();
            let mut out = StepEvents::default();
            clock.events(&world_clock.advance_ticks(1), &mut out);
            assert_eq!(ended(&out), usize::from(!detached), "{game:?}");
            assert!(!out.events.iter().any(|e| e.owner == 4 && matches!(e.kind, StepEventKind::EffectEnded { .. })), "{game:?}");
            if detached {
                // Deleted at tick 10, it ends at tick 10 + 30 + 1.
                clock.events(&world_clock.advance_ticks(29), &mut out);
                assert_eq!(ended(&out), 0, "{game:?}");
                let mut out = StepEvents::default();
                clock.events(&world_clock.advance_ticks(2), &mut out);
                let at: Vec<TickTime> = out.events.iter().filter(|e| matches!(e.kind, StepEventKind::EffectEnded { instance: 0, .. })).map(|e| e.at).collect();
                assert_eq!(at, vec![TickTime::at(Tick(41))], "{game:?}");
            }
        }
    }

    /// A reconcile that keeps the same runs keeps the old clock (and its
    /// phase); one that changes them ends the old runs.
    #[test]
    fn a_reconciled_clock_keeps_its_runs_or_ends_them() {
        let clock = |effects: &[&str]| {
            let mut clock = EffectClock::default();
            for (row, effect) in effects.iter().enumerate() {
                clock.push(0, Vec::new(), effect, row as u16, times());
            }
            clock
        };
        let (kept, ending) = replace_effects(clock(&["fx\\a", "fx\\b"]), clock(&["fx\\a", "fx\\b"]), &[], &[], false);
        assert!(ending.is_none());
        assert_eq!(kept.attachments().count(), 2);
        // An object deleted since: the old clock goes on.
        let (_, ending) = replace_effects(clock(&["fx\\a"]), clock(&["fx\\a"]), &[], &[0], false);
        assert!(ending.is_none());
        // One put back: the new clock, the old runs ending.
        let (_, ending) = replace_effects(clock(&["fx\\a"]), clock(&["fx\\a"]), &[0], &[], false);
        assert!(ending.is_some());
        let (kept, ending) = replace_effects(clock(&["fx\\a", "fx\\b"]), clock(&["fx\\a"]), &[], &[], false);
        assert_eq!(kept.attachments().map(|(_, _, effect, _)| effect.to_owned()).collect::<Vec<_>>(), vec!["fx\\a".to_owned()]);
        assert!(ending.is_some());
        let (_, ending) = replace_effects(EffectClock::default(), clock(&["fx\\a"]), &[], &[], false);
        assert!(ending.is_none(), "nothing ran: nothing to end");
    }

    /// Runs a device edge started are no plan's: a reconcile with the same
    /// planned runs keeps the clock and them.
    #[test]
    fn a_reconcile_keeps_the_runs_device_edges_started() {
        let mut old = EffectClock::default();
        old.push(0, Vec::new(), "fx\\a", 0, times());
        old.start_effect_with(0, Vec::new(), "fx\\door", times(), TickTime::at(Tick(3)), 30.0);
        let mut new = EffectClock::default();
        new.push(0, Vec::new(), "fx\\a", 0, times());
        let (kept, ending) = replace_effects(old, new, &[], &[], false);
        assert!(ending.is_none());
        assert_eq!(kept.attachments().count(), 2, "the edge's run goes on");
    }

    /// A kept clock still owes the end (`EffectClock::will_end`, the one
    /// rule `forget_unanswered_effect_runs` asks) of a run it holds
    /// detached from a removed owner (Halo 4 `OwnerRemoval::Detach`, its
    /// `death_delay` to come) and of one of an object deleted since, which
    /// the replacement cancelled. A run on an owner the clock was never
    /// told went (one a reconcile dropped from the plan) has no end coming:
    /// the world forgets it (`SoundWorld::forget_effect_runs`) rather than
    /// play its detached loop forever.
    #[test]
    fn a_kept_clock_will_end_only_the_runs_it_still_owes() {
        let running = || blam_sim::effects::effects::times::EffectTimes::of_events(&[([0.0, 0.0], [10.0, 10.0])], false);
        let build = || {
            let mut clock = EffectClock::default();
            clock.push(3, Vec::new(), "fx\\hum", 0, running());
            clock.push(4, Vec::new(), "fx\\hum", 0, running());
            clock.push(5, Vec::new(), "fx\\hum", 0, running());
            clock
        };
        let mut old = build();
        let mut world_clock = WorldClock::new(60.0);
        let mut out = StepEvents::default();
        old.events(&world_clock.advance_ticks(10), &mut out);
        old.set_death_delay(0, 0.5);
        cancel_removed(&mut old, &SoundPlan::empty(GameId::Halo4), &SilentRoots::new(), &[OwnerRef::LevelObject(3)]);
        // The same planned runs, object 4 deleted since: the clock is kept.
        let (kept, ending) = replace_effects(old, build(), &[], &[4], false);
        assert!(ending.is_none());
        assert!(kept.will_end(0), "detached: its end is still to come");
        assert!(kept.will_end(1), "deleted since: cancelled, it ends next step");
        assert!(!kept.will_end(2), "never told its owner went: no end is coming");
        // And the kept clock does end the ones it owes.
        let mut kept = kept;
        let mut out = StepEvents::default();
        kept.events(&world_clock.advance_ticks(40), &mut out);
        let ended: std::collections::BTreeSet<u32> = out.events.iter().filter_map(|e| if let StepEventKind::EffectEnded { instance, .. } = e.kind { Some(instance) } else { None }).collect();
        assert!(ended.contains(&0) && ended.contains(&1), "{ended:?}");
        assert!(!ended.contains(&2), "{ended:?}");
        assert!(!kept.will_end(0) && !kept.will_end(1));
    }

    /// A run the world forgot (`forget_unanswered_effect_runs` silences
    /// it in the kept clock, `EffectClock::forget_instance`) reports
    /// nothing more: no onsets, exits or end naming an owner the world no
    /// longer holds (no `InvalidOwner` note). A later plan that holds its
    /// owner again (`forgotten_owner_returned`) restarts the clock
    /// (`replace_effects`' `restart`): the attachment starts again on the
    /// new clock instead of staying stopped.
    #[test]
    fn a_forgotten_run_goes_silent_and_restarts_when_its_owner_returns() {
        let looping = || blam_sim::effects::effects::times::EffectTimes::of_events(&[([0.0, 0.0], [0.5, 0.5])], false);
        let build = || {
            let mut clock = EffectClock::default();
            clock.push(3, Vec::new(), "fx\\hum", 0, looping());
            clock.push(5, vec![2], "fx\\hum", 0, looping());
            clock
        };
        let mut kept = build();
        let mut world_clock = WorldClock::new(60.0);
        let mut out = StepEvents::default();
        kept.events(&world_clock.advance_ticks(10), &mut out);
        // What `forget_unanswered_effect_runs` does for an unanswered run.
        let mut forgotten: Vec<(u32, Vec<u16>)> = vec![(5, vec![2])];
        kept.forget_instance(1);
        out.clear();
        kept.events(&world_clock.advance_ticks(120), &mut out);
        assert!(!out.events.iter().any(|e| e.owner == 5), "{out:?}");
        assert!(out.events.iter().any(|e| e.owner == 3), "the other run goes on: {out:?}");
        // A plan without the owner: nothing comes back, the clock is kept.
        let placement = |block_index| OwnerLocator::Placement { source: "levels\\a\\a".to_owned(), kind: blam_sim::sound::sound_scene::ObjectTypeKey(0), block_index };
        let mut plan = SoundPlan::empty(GameId::Halo4);
        plan.owners = vec![planned(placement(0), Some(3))];
        assert!(!forgotten_owner_returned(&plan, &SilentRoots::new(), &forgotten));
        // Its root back but not the child the run was on: still not back.
        plan.owners.push(planned(placement(1), Some(5)));
        assert!(!forgotten_owner_returned(&plan, &SilentRoots::new(), &forgotten));
        // The child back: the clock restarts.
        plan.owners.push(planned(OwnerLocator::Child { parent: Box::new(placement(1)), slot: 2 }, None));
        assert!(forgotten_owner_returned(&plan, &SilentRoots::new(), &forgotten));
        assert!(!forgotten_owner_returned(&plan, &SilentRoots::new(), &[]));
        let (mut fresh, ending) = replace_effects(kept, build(), &[], &[], true);
        forgotten.clear();
        let mut ending = ending.expect("the old clock's runs end");
        let step = world_clock.advance_ticks(1);
        let mut out = StepEvents::default();
        ending.events(&step, &mut out);
        assert!(!out.events.iter().any(|e| e.owner == 5), "the forgotten run's end is not reported again: {out:?}");
        assert!(out.events.iter().any(|e| e.owner == 3 && matches!(e.kind, StepEventKind::EffectEnded { cancelled: true, .. })), "{out:?}");
        let mut out = StepEvents::default();
        fresh.events(&step, &mut out);
        assert!(out.events.iter().any(|e| e.owner == 5 && e.child == vec![2] && matches!(e.kind, StepEventKind::EffectStarted { .. })), "restarted: {out:?}");
    }

    /// A device edge's effect starts on the clock from its read times, by
    /// the key the plan gives it (case and spaces aside); one with no times
    /// is returned for a note.
    #[test]
    fn device_effects_start_from_their_read_times() {
        let request = |effect: &str| DeviceEffectRequest { owner: 2, child: vec![1], effect: effect.to_owned(), edge: "opening".to_owned(), at: TickTime::at(Tick(10)), position: Some(0.0), power: Some(1.0), marker: None };
        let mut read = HashMap::new();
        // One 0.5 s event: a run that has something to start.
        read.insert(device_effect_key(" FX\\Door "), OnceEffect::of(blam_sim::effects::effects::times::EffectTimes::of_events(&[([0.0, 0.0], [0.5, 0.5])], false)));
        let mut clock = EffectClock::default();
        let missing = start_device_effects(&mut clock, vec![request("fx\\door"), request("fx\\gone")], &read, 30.0);
        assert_eq!(missing, vec!["fx\\gone".to_owned()]);
        assert_eq!(clock.attachments().map(|(owner, child, effect, ordinal)| (owner, child.to_vec(), effect.to_owned(), ordinal)).collect::<Vec<_>>(), vec![(2, vec![1], "fx\\door".to_owned(), EDGE_RUN_ORDINAL)]);
        // The next step reports its start.
        let mut out = StepEvents::default();
        let mut world = WorldClock::new(30.0);
        let _ = world.advance_ticks(10);
        clock.events(&world.advance_ticks(1), &mut out);
        assert!(out.events.iter().any(|e| e.owner == 2 && matches!(e.kind, StepEventKind::EffectStarted { .. })), "{out:?}");
    }

    /// An animation effect cue's run started inside the step it fell in
    /// (`SoundWorld::advance_with`): its start and its undelayed onset come
    /// back at the cue's tick, for the world to play in that step.
    #[test]
    fn effects_started_in_a_step_report_their_onsets_at_once() {
        let request = |effect: &str| DeviceEffectRequest { owner: 2, child: Vec::new(), effect: effect.to_owned(), edge: "animation".to_owned(), at: TickTime::at(Tick(14)), position: None, power: None, marker: Some("hand".to_owned()) };
        let mut read = HashMap::new();
        read.insert(device_effect_key("fx\\cue"), OnceEffect::of(blam_sim::effects::effects::times::EffectTimes::of_events(&[([0.0, 0.0], [0.5, 0.5])], false)));
        let mut clock = EffectClock::default();
        let mut world = WorldClock::new(30.0);
        let _ = world.advance_ticks(10);
        let step = world.advance_ticks(10);
        let mut missing = Vec::new();
        let out = start_device_effects_in_step(&mut clock, vec![request("fx\\cue"), request("fx\\gone")], &read, &step, &mut missing);
        assert_eq!(missing, vec!["fx\\gone".to_owned()]);
        let onsets: Vec<u64> = out.events.iter().filter(|e| matches!(e.kind, StepEventKind::EffectEventEntered { .. })).map(|e| e.at.tick.0).collect();
        assert_eq!(onsets, vec![14]);
        assert!(out.events.iter().any(|e| matches!(&e.kind, StepEventKind::EffectStarted { marker: Some(m), .. } if m == "hand")));
    }

    /// A run started with times only (a device edge's effect, here inside
    /// its step and after it) takes its effect's read `death_delay`
    /// (`OnceEffect`): detached with its removed owner under Halo 4
    /// (`OwnerRemoval::Detach`, `0x140370D10`), it ends `death_delay`
    /// after the update that deleted it, not at once.
    #[test]
    fn edge_runs_take_their_effects_death_delay() {
        let request = |effect: &str, at: u64| DeviceEffectRequest { owner: 3, child: Vec::new(), effect: effect.to_owned(), edge: "opening".to_owned(), at: TickTime::at(Tick(at)), position: None, power: None, marker: None };
        // One 10 s event: still running when its owner goes.
        let long = || blam_sim::effects::effects::times::EffectTimes::of_events(&[([0.0, 0.0], [10.0, 10.0])], false);
        let mut read = HashMap::new();
        read.insert(device_effect_key("fx\\door"), OnceEffect { times: long(), death_delay: Some(0.5) });
        let plan = SoundPlan::empty(GameId::Halo4);
        let mut clock = EffectClock::default();
        let mut world = WorldClock::new(60.0);
        let _ = world.advance_ticks(2);
        let step = world.advance_ticks(2);
        let mut missing = Vec::new();
        let _ = start_device_effects_in_step(&mut clock, vec![request("fx\\door", 2)], &read, &step, &mut missing);
        let mut out = StepEvents::default();
        assert!(start_device_effects(&mut clock, vec![request("fx\\door", 4)], &read, 60.0).is_empty());
        clock.events(&world.advance_ticks(6), &mut out);
        // Removed at tick 10: deleted by the update at tick 10, each ends
        // at 10 + 30 + 1.
        cancel_removed(&mut clock, &plan, &SilentRoots::new(), &[OwnerRef::LevelObject(3)]);
        assert!(clock.is_detached(0) && clock.is_detached(1));
        let mut out = StepEvents::default();
        clock.events(&world.advance_ticks(30), &mut out);
        assert!(!out.events.iter().any(|e| matches!(e.kind, StepEventKind::EffectEnded { .. })), "{out:?}");
        let mut out = StepEvents::default();
        clock.events(&world.advance_ticks(2), &mut out);
        let ends: Vec<(u32, u64)> = out.events.iter().filter_map(|e| match e.kind { StepEventKind::EffectEnded { instance, .. } => Some((instance, e.at.tick.0)), _ => None }).collect();
        assert_eq!(ends, vec![(0, 41), (1, 41)]);
    }

    #[test]
    fn only_halo_ce_and_halo_2_levels_read_a_marker_table() {
        assert!(level_markers_wanted(GameId::HaloCe));
        assert!(level_markers_wanted(GameId::Halo2));
        assert!(!level_markers_wanted(GameId::Halo3));
        assert!(!level_markers_wanted(GameId::HaloReach));
    }
}
