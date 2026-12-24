//! The sound of one preview page ([`SceneSound`]), the same for a level and
//! for an opened object.
//!
//! A page owns one and calls it around its picture: [`SceneSound::drive`]
//! before the world steps (auditioned clips and devices are given to the
//! objects themselves, so picture and sound show one thing),
//! [`SceneSound::hear`] after each step, [`SceneSound::publish`] once the
//! picture is whole. What it publishes is one [`SceneTick`] an app frame, for
//! the runtime of [`super::scene`] to play.
//!
//! **Nothing is worked out twice.** Which effects run and which of their
//! events began is [`StartedEffects`]'s answer, a pose, a marker's place, a
//! function's value and a device's position are [`ObjectStates`]'s. Here they
//! are only read, by position: the plan's owners name their markers and
//! functions by number ([`PlannedOwner`]), and an owner of which nothing
//! changed since the last tick is not sent again.
//!
//! **The plan** ([`SoundPlan`]) is made by a job from the page's shared level
//! and objects ([`Basis`]). A new one is due when what it was made from is not
//! what the page shows any more: a tag it read (the hub keeps count,
//! [`SceneAudioHub::take_dirty`]), the language, the edition, an object that
//! came or became another one, another permutation drawn. An object that is
//! hidden, deleted or moved needs none. The old plan plays on until the new
//! one is there.
//!
//! **Runs the sound world was not told of.** The plan arrives after the
//! picture, and Game Shaders can be switched while a level is open, so there
//! are effects that began unheard. [`join`] tells the world of those that run:
//! their loops start, a one-shot whose moment has passed is not made up.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use blam_render::main::preview_load::LoadError;
use blam_render::render::render_world::{WorldId, WorldMoment};
use blam_sim::animations::animation_pose::NodeMap;
use blam_sim::animations::clip_poses::{ClipPlay, ClipPose, ObjectClips, PlaybackClock};
use blam_sim::animations::model_animations::ClipRef;
use blam_sim::effects::effects::started::{EffectHost, PlacedEffect, StartedEffect, StartedEffects};
use blam_sim::game::game_time::AUTHORED_TICK_RATE;
use blam_sim::game::world_clock::{AnimationCueTable, Discontinuity, Step, StepEvent, StepEventKind, StepEvents, Tick, TickMarkers, TickTime};
use blam_sim::objects::object_attachments::carried;
use blam_sim::objects::object_functions::names::FunctionName;
use blam_sim::objects::object_placement::{LevelObject, LevelObjects, ObjectIndex, ObjectOrigin, ObjectType};
use blam_sim::objects::object_states::{ObjectAnimation, ObjectMoment, ObjectStates};
use blam_sim::physics::collision_models::ObjectCollision;
use blam_sim::physics::collisions::ObjectColliders;
use blam_sim::scenario::scenario_zone_state::LoadedLevel;
use blam_sim::scenario::structure_meta_halo4::flag_transform;
use blam_sim::sky_atm::atmosphere::AttachmentKind;
use blam_sim::sound::game_sound::{AnimationClip, AnimationSoundCue, AnimationSounds, cue_occurrences};
use blam_sim::sound::sound_commands::{ListenerState, SoundSettings};
use blam_sim::sound::sound_environment_definitions::{ListenerCluster, listener_cluster};
use blam_sim::sound::sound_rules::SoundRules;
use blam_sim::sound::sound_scene::{PlacedSource, PlanId, PlanWeather, PlannedOwner, SceneInput, SoundPlan, SourceOwner, prepare_sound_scene, reach_rain_amount};
use blam_sim::sound::sound_world::{Audition, OwnerPose, same_active_structures};
use blam_sim::sound::structure_sound::SoundPlacement;
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::tag_files::TagKit;
use blam_tags::TagName;
use blam_tags::game::GameId;
use blam_tags::math::real_math::BoundingSphere;
use eframe::egui;

use super::scene::{self, ClipMotion, HeardClip, PlaybackKey, SceneAudioHub, SceneSoundPrefs, SceneTick, SceneView};
use crate::app::model_preview::load::job::{JobCx, JobKind, LoadJob, drop_off_thread};
use crate::app::model_preview::next::host::state::host;
use crate::app::model_preview::panel::notes::{Note, NoteLevel};
use crate::app::ui_kit::frame_pass;
use crate::app::ui_kit::pace::{Pace, pace};

/// Seconds after the last [`SceneSound::view`] in which the runtime goes on
/// giving details.
const DETAIL_LINGER_SECONDS: f64 = 1.0;

/// What a page gives each app frame after its picture is made. The same for
/// both pages.
pub(in crate::app) struct SoundView<'a> {
    pub(in crate::app) kit: &'a TagKit,
    /// Kit and tag of the page.
    pub(in crate::app) key: PlaybackKey,
    pub(in crate::app) title: &'a str,
    /// `RenderWorld::id`. Another value: a reload.
    pub(in crate::app) world: WorldId,
    /// `None` for an object.
    pub(in crate::app) level: Option<&'a Arc<LoadedLevel>>,
    pub(in crate::app) states: &'a ObjectStates,
    /// The picture's effects; `None` when the view starts none (Game Shaders
    /// off): then the sound runs its own. Runs with no object
    /// (`StartedEffect::placed`) are found in it.
    pub(in crate::app) effects: Option<&'a StartedEffects>,
    /// All moments of this app frame, oldest first. The last one is the time,
    /// the sum of their `dt` the step.
    pub(in crate::app) moments: &'a [WorldMoment],
    pub(in crate::app) paused: bool,
    /// The camera sound is heard from: the focused pane's.
    pub(in crate::app) listener: ListenerState,
    /// World units the camera may move in this frame without being a jump.
    pub(in crate::app) reach: f32,
    pub(in crate::app) focused: bool,
    /// What moved on the object page: the played or scrubbed clip of an
    /// object. Empty for a level (its auditions are this module's).
    pub(in crate::app) clips: &'a [(ObjectIndex, ClipMotion)],
}

/// What the card's buttons ask for.
#[derive(Debug, Clone)]
pub(in crate::app) enum SceneAudition {
    /// The object plays the clip, seen and heard. One that does not loop ends
    /// by itself.
    Clip { object: ObjectIndex, clip: AnimationClip, looping: bool },
    StopClip(ObjectIndex),
    /// The device moves to its open or closed end, as the game moves it.
    Device { object: ObjectIndex, open: bool },
    /// Something only the sound world does.
    Engine(Audition),
}

/// The sound of one preview page, level or object. A field of the tab;
/// dropping it retires the world. `Default`: nothing planned, no thread, no
/// device.
#[derive(Default)]
pub(in crate::app) struct SceneSound {
    page: Option<Page>,
    /// The kit it was last published with.
    kit: Option<TagKit>,
    /// The world published last.
    world: Option<WorldId>,
    timeline: Timeline,
    /// The app frame of the last [`Self::drive`], and what it said.
    driven: Option<(u64, bool)>,
    /// The app frame of the last [`Self::publish`].
    published: Option<u64>,
    paused: bool,

    /// What the last plan asked for was made from, whether it came or not:
    /// what failed is not tried again before something is different.
    basis: Option<Basis>,
    job: Option<LoadJob<Made>>,
    /// The plan of the present world with what was sent of it.
    drawn: Option<Drawn>,
    /// What the world before was left with, until the present one has a plan
    /// of its own.
    previous: Option<Left>,
    /// The first plan of the present world.
    first_plan: Option<PlanId>,

    /// The events of the steps since the last tick, in their order.
    heard: StepEvents,
    /// The runs the sound world was told of and not yet told the end of, by
    /// their number: whose they are, and their effect.
    runs: BTreeMap<u32, (Option<ObjectIndex>, String)>,
    source: Option<EffectSource>,
    /// The effects heard are not those of the last tick any more: another
    /// world's, or the sound's own made anew.
    others: bool,
    own_effects: Option<StartedEffects>,
    /// Runs may be under way that the sound world does not know.
    join_due: bool,

    /// [`SceneSound::audition`]'s, until the next [`Self::drive`].
    wanted: Vec<SceneAudition>,
    /// The clips objects play for the card.
    clips: BTreeMap<ObjectIndex, ClipAudition>,
    /// For the sound world, with the next tick.
    asked: Vec<Audition>,
    /// The objects `clips` were meant for.
    objects: Option<Arc<LevelObjects>>,
    /// The plan's functions are not yet watched by the object states.
    watch_due: bool,

    /// Where each step began, for the cues of clips.
    cues: CueClock,
    /// The object page's clips that have foot contacts, for the root's speed.
    movements: BTreeMap<ObjectIndex, (String, Movement)>,
    listener: Option<[f32; 3]>,
    cluster: ListenerCluster,

    /// Why there is no plan, or none of what the page shows now.
    problem: Option<Arc<str>>,
    /// Why the last auditioned clip did not play.
    clip_problem: Option<Arc<str>>,
    /// egui's time of the last [`Self::view`], as bits; 0: never.
    looked: AtomicU64,
}

/// Whose effects are heard.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EffectSource {
    Picture,
    Own,
}

/// The page as the hub knows it. The hub is kept for [`Drop`], which has no
/// context to ask for it.
struct Page {
    key: PlaybackKey,
    hub: SceneAudioHub,
}

impl SceneSound {
    /// Called by `ViewHost::show` before the first step of the frame; a second
    /// call in one app frame (another pane) does nothing. Auditioned clips and
    /// devices are given to the objects. True: something moves, so the view is
    /// live.
    pub(in crate::app) fn drive(&mut self, ctx: &egui::Context, states: &mut ObjectStates, moments: &[WorldMoment]) -> bool {
        let frame = app_frame(ctx);
        if let Some((at, moves)) = self.driven
            && at == frame
        {
            return moves;
        }
        let moves = self.drive_once(ctx, states, moments);
        self.driven = Some((frame, moves));
        moves
    }

    fn drive_once(&mut self, ctx: &egui::Context, states: &mut ObjectStates, moments: &[WorldMoment]) -> bool {
        if !scene::enabled(ctx) {
            self.wanted.clear();
            for object in std::mem::take(&mut self.clips).into_keys() {
                put_back(states, object);
            }
            return false;
        }
        self.keep_same_objects(states);
        self.watch_functions(states);
        let mut moves = false;
        for what in std::mem::take(&mut self.wanted) {
            match what {
                SceneAudition::Clip { object, clip, looping } => self.start_clip(ctx, states, object, WhichClip::Cue(clip), looping),
                SceneAudition::StopClip(object) => {
                    if self.clips.remove(&object).is_some() {
                        put_back(states, object);
                        moves = true;
                    }
                }
                SceneAudition::Device { object, open } => {
                    if object.at() < states.len() {
                        states.set_device(object, Some(if open { 1.0 } else { 0.0 }), None);
                        moves = true;
                    }
                }
                SceneAudition::Engine(audition) => self.asked.push(audition),
            }
        }
        self.play_clips(states, moments) || moves
    }

    /// Called by `show` after each `RenderWorld::step` with
    /// `StartedEffects::events`, which holds that step only. Kept until the
    /// next [`Self::publish`], in this order.
    pub(in crate::app) fn hear(&mut self, events: &[StepEvent]) {
        // Without a plan nobody can play them; [`join`] tells of the runs
        // that are still there when it comes.
        if self.drawn.is_some() {
            self.heard.events.extend_from_slice(events);
        }
    }

    /// Once per app frame, after the first whole picture of this world was
    /// shown. Starts a plan job if one is due, sends one [`SceneTick`], takes
    /// nothing back. Costs nothing while sound is off. A second call in one
    /// app frame does nothing.
    pub(in crate::app) fn publish(&mut self, ctx: &egui::Context, view: &SoundView<'_>) {
        let frame = app_frame(ctx);
        if self.published == Some(frame) {
            return;
        }
        self.published = Some(frame);
        let mut events = std::mem::take(&mut self.heard);
        let prefs = scene::prefs(ctx);
        if !prefs.enabled {
            self.leave();
            return;
        }
        if !SoundRules::of(view.states.objects().game).scene_sound {
            self.leave();
            return;
        }
        self.enter_page(ctx, view);
        self.paused = view.paused;
        if self.enter_world(view) {
            // They name objects of the world before.
            events.clear();
        }
        self.plan(ctx, view, &prefs);
        self.tell(ctx, view, prefs.frame_audition, &mut events);
    }

    /// For cards and overlays. The first call after a pause asks for details;
    /// they come with the next tick. `None` too while the answer is about
    /// another world than the one published last.
    pub(in crate::app) fn view(&self, ctx: &egui::Context) -> Option<Arc<SceneView>> {
        let page = self.page.as_ref()?;
        self.looked.store(ctx.input(|input| input.time).to_bits(), Ordering::Relaxed);
        let answer = page.hub.view(&page.key)?;
        // 0: the page never had a plan, and the answer says why not yet.
        if answer.plan != PlanId::default() && self.first_plan.is_none_or(|first| answer.plan < first) {
            return None;
        }
        if answer.detail.is_some() && answer.audible && !answer.paused {
            pace(ctx, Pace::Sound);
        }
        Some(answer)
    }

    /// Lines for `NoteSource::Sound`.
    pub(in crate::app) fn notes(&self) -> impl Iterator<Item = Note> + '_ {
        self.problem.iter().chain(&self.clip_problem).map(|text| Note { level: NoteLevel::Partial, text: Arc::clone(text) })
    }

    /// Buttons of the card.
    pub(in crate::app) fn audition(&mut self, what: SceneAudition) {
        self.wanted.push(what);
    }

    /// The clip `object` plays for the card.
    pub(in crate::app) fn auditioned(&self, object: ObjectIndex) -> Option<ClipRef> {
        self.clips.get(&object).and_then(|audition| match &audition.stage {
            Stage::Reading(_) => None,
            Stage::Playing(read, _) => Some(read.clip),
        })
    }

    pub(super) fn audition_pending(&self, object: ObjectIndex) -> bool {
        self.clips.get(&object).is_some_and(|audition| matches!(audition.stage, Stage::Reading(_)))
    }
}

/// The hub fades the world out; the plan and the clips are freed on a worker.
impl Drop for SceneSound {
    fn drop(&mut self) {
        self.leave();
        if !self.clips.is_empty() || self.objects.is_some() {
            drop_off_thread((std::mem::take(&mut self.clips), self.objects.take()), 0);
        }
    }
}

/// The number of the app frame. A headless context has no preview host, and
/// egui's own count then.
fn app_frame(ctx: &egui::Context) -> u64 {
    host(ctx).map_or_else(|| frame_pass(ctx), |host| host.app_frame())
}

/// The dialogue language chosen in the app; `None`: the kit's own.
#[derive(Clone, Default)]
struct Language(Option<String>);

/// Which language the app's sounds are heard in, for the pages' plans.
/// `AudioState::process_scene` says it every frame.
pub(super) fn set_language(ctx: &egui::Context, language: Option<&str>) {
    ctx.data_mut(|data| {
        let held = data.get_temp_mut_or_default::<Language>(egui::Id::unique("scene-sound-language"));
        if held.0.as_deref() != language {
            held.0 = language.map(str::to_owned);
        }
    });
}

fn language(ctx: &egui::Context) -> Option<String> {
    ctx.data(|data| data.get_temp::<Language>(egui::Id::unique("scene-sound-language"))).and_then(|language| language.0)
}

/// The object does what a placed one does.
fn put_back(states: &mut ObjectStates, object: ObjectIndex) {
    if object.at() < states.len() {
        states.set_animation(object, ObjectAnimation::AsPlaced);
    }
}

// ---------------------------------------------------------------------------
// Page and world

impl SceneSound {
    fn enter_page(&mut self, ctx: &egui::Context, view: &SoundView<'_>) {
        if self.page.as_ref().is_some_and(|page| page.key != view.key || !page.hub.has_page(&page.key)) {
            self.leave();
        }
        if self.page.is_none() {
            self.page = Some(Page { key: view.key.clone(), hub: scene::hub(ctx) });
        }
        self.kit = Some(view.kit.clone());
    }

    /// Whether `view` is of another world than last time. The plan then is of
    /// objects that are gone: it goes on sounding until the new world has one
    /// of its own, but its effects have ended with the picture's.
    fn enter_world(&mut self, view: &SoundView<'_>) -> bool {
        if self.world == Some(view.world) {
            return false;
        }
        let before = self.world.replace(view.world);
        self.timeline.restart(if before.is_some() { Discontinuity::Reload } else { Discontinuity::Start });
        self.job = None;
        self.first_plan = None;
        self.others = true;
        self.asked.clear();
        drop_off_thread((self.basis.take(), self.own_effects.take(), std::mem::take(&mut self.movements)), 0);
        if let Some(drawn) = self.drawn.take() {
            self.previous = Some(drawn.left());
            drop_off_thread(drawn, 0);
        }
        true
    }

    /// Sound is off, or the page shows another tag, or it goes. What the card
    /// asked of the objects stays for [`Self::drive`] to take back.
    fn leave(&mut self) {
        if let Some(page) = self.page.take() {
            page.hub.retire(&page.key);
        }
        if self.world.take().is_none() {
            return;
        }
        self.timeline = Timeline::default();
        self.job = None;
        self.first_plan = None;
        self.source = None;
        self.others = false;
        self.join_due = false;
        self.heard.clear();
        self.runs.clear();
        self.asked.clear();
        self.watch_due = false;
        self.cues = CueClock::default();
        self.listener = None;
        self.cluster = ListenerCluster::default();
        self.problem = None;
        self.clip_problem = None;
        let plans = (self.basis.take(), self.drawn.take(), self.previous.take());
        let effects = (self.own_effects.take(), std::mem::take(&mut self.movements), self.kit.take());
        drop_off_thread((plans, effects), 0);
    }
}

/// The steps of one page as its sound world sees them: the clock of the page,
/// with its own count of epochs, since a page outlives its worlds and their
/// clocks.
#[derive(Default)]
struct Timeline {
    epoch: u32,
    sequence: u64,
    /// The epoch and the end of the last step, as the page's clock counts.
    last: Option<(u32, Tick)>,
    /// For the first step that goes with a plan of the present world.
    pending: Option<Discontinuity>,
}

impl Timeline {
    fn restart(&mut self, why: Discontinuity) {
        self.pending = Some(why);
        self.last = None;
    }

    /// The moments of one app frame as one step. After a jump of the clock in
    /// their middle only what follows it. `planned`: the present world has a
    /// plan; until then the one before it plays on, and is not started anew.
    fn step(&mut self, moments: &[WorldMoment], planned: bool) -> Option<Step> {
        let last = moments.last()?.step;
        let jump = moments.windows(2).rposition(|pair| pair[0].step.to != pair[1].step.from || pair[0].step.epoch != pair[1].step.epoch);
        let kept = &moments[jump.map_or(0, |at| at + 1)..];
        let mut step = Step { discontinuity: kept.iter().find_map(|moment| moment.step.discontinuity), ..last };
        if let Some(first) = kept.first() {
            step.from = first.step.from;
        }
        if let Some((epoch, end)) = self.last {
            if epoch != last.epoch {
                self.epoch = self.epoch.wrapping_add(1);
            } else if end != step.from {
                // Steps nobody published: what lay between was not heard.
                step.discontinuity.get_or_insert(Discontinuity::Hitch);
            }
        }
        self.last = Some((last.epoch, last.to));
        if planned && let Some(why) = self.pending.take() {
            self.epoch = self.epoch.wrapping_add(1);
            step.discontinuity = Some(why);
        }
        self.sequence = self.sequence.wrapping_add(1);
        step.epoch = self.epoch;
        step.sequence = self.sequence;
        Some(step)
    }
}

// ---------------------------------------------------------------------------
// The plan and its job

/// What a plan is made from.
#[derive(Clone)]
struct Basis {
    world: WorldId,
    level: Option<Arc<LoadedLevel>>,
    objects: Arc<LevelObjects>,
    /// What the objects drew: their markers are looked up among it. Once the
    /// plan is there, of its owners only.
    drawn: Vec<(ObjectIndex, Arc<[Option<u16>]>)>,
    settings: SoundSettings,
    /// The runs without an object, by [`PlacedSource::place`].
    placed: Vec<PlacedSource>,
    own_effects: bool,
}

impl Basis {
    fn of(view: &SoundView<'_>, settings: SoundSettings) -> Self {
        let objects = Arc::clone(view.states.objects());
        let drawn = objects.iter().filter(|(object, row)| row.model.is_some() && object.at() < view.states.len());
        let drawn = drawn.map(|(object, _)| (object, Arc::clone(&view.states.row(object).permutations))).collect();
        Self {
            world: view.world,
            level: view.level.cloned(),
            drawn,
            objects,
            settings,
            placed: match view.effects {
                Some(effects) => placed_sources(effects),
                None => placed_flags(view.level.map(Arc::as_ref)),
            },
            own_effects: view.effects.is_none(),
        }
    }

    /// Whether a plan made from this is one of what the page shows now. An
    /// edit makes another level and another object table each time; when all
    /// the plan reads of them is the same, they are taken over here.
    fn holds(&mut self, view: &SoundView<'_>, prefs: &SceneSoundPrefs, language: Option<&str>) -> bool {
        if self.world != view.world || prefs.needs_plan(&self.settings, language) {
            return false;
        }
        if self.own_effects != view.effects.is_none() {
            return false;
        }
        if let Some(effects) = view.effects
            && !effects.iter().all(|run| {
                let Some((place, frame, cluster)) = placed_run(run) else { return true };
                self.placed.binary_search_by_key(&place, |source| source.place).ok().is_some_and(|at| {
                    let source = &self.placed[at];
                    source.effect == run.definition.tag && source.frame == frame && source.cluster == cluster
                })
            })
        {
            return false;
        }
        let objects = view.states.objects();
        let same_level = match (&self.level, view.level) {
            (Some(own), Some(now)) => Arc::ptr_eq(own, now),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => return false,
        };
        if !same_level || !Arc::ptr_eq(&self.objects, objects) {
            let surroundings = match (&self.level, view.level) {
                (Some(own), Some(now)) => same_surroundings(own, now),
                _ => true,
            };
            if !surroundings
                || (self.own_effects && self.placed != placed_flags(view.level.map(Arc::as_ref)))
                || !same_rows((&*self.objects, self.level.as_deref()), (&**objects, view.level.map(Arc::as_ref)))
            {
                return false;
            }
            self.level = view.level.cloned();
            self.objects = Arc::clone(objects);
        }
        self.drawn.iter_mut().all(|(object, permutations)| {
            if object.at() >= view.states.len() || !view.states.row(*object).shown {
                return true;
            }
            let now = &view.states.row(*object).permutations;
            if Arc::ptr_eq(permutations, now) {
                return true;
            }
            let same = **permutations == **now;
            if same {
                *permutations = Arc::clone(now);
            }
            same
        })
    }
}

/// Whether both have the same of what a plan reads of a level beside its
/// objects. An edit keeps the `Arc` of every part it does not change.
fn same_surroundings(a: &LoadedLevel, b: &LoadedLevel) -> bool {
    let (of_a, of_b) = (&a.scenario, &b.scenario);
    a.selection == b.selection
        && a.active == b.active
        && a.bsps.len() == b.bsps.len()
        && a.bsps.iter().zip(&b.bsps).all(|(a, b)| Arc::ptr_eq(a, b))
        && Arc::ptr_eq(&a.collision, &b.collision)
        && Arc::ptr_eq(&a.portals, &b.portals)
        && Arc::ptr_eq(&a.seams, &b.seams)
        && Arc::ptr_eq(&a.media, &b.media)
        && Arc::ptr_eq(&a.water, &b.water)
        && Arc::ptr_eq(&of_a.acoustics, &of_b.acoustics)
        && Arc::ptr_eq(&of_a.settings, &of_b.settings)
        && Arc::ptr_eq(&of_a.bsps, &of_b.bsps)
        && Arc::ptr_eq(&of_a.zone_sets, &of_b.zone_sets)
        && Arc::ptr_eq(&of_a.zone_set_pvs, &of_b.zone_set_pvs)
        && Arc::ptr_eq(&of_a.cluster_data, &of_b.cluster_data)
        && Arc::ptr_eq(&of_a.cluster_palettes, &of_b.cluster_palettes)
}

/// Whether the plan's owners would be the same. Where an object stands and
/// whether it is still there is not asked: the first is sent with each tick,
/// the second is [`SceneTick::absent`].
fn same_rows(a: (&LevelObjects, Option<&LoadedLevel>), b: (&LevelObjects, Option<&LoadedLevel>)) -> bool {
    let row = |object: ObjectIndex, x: &LevelObject, y: &LevelObject| {
        x.origin == y.origin
            && x.kind == y.kind
            && x.parent == y.parent
            && x.variant == y.variant
            && x.name == y.name
            && same_forms(a.0, b.0, object)
            && (x.kind != ObjectType::SoundScenery || placement_sound(a.1, x) == placement_sound(b.1, y))
    };
    a.0.objects.len() == b.0.objects.len() && a.0.iter().zip(&b.0.objects).all(|((object, x), y)| row(object, x, y))
}

/// Whether `object` has the same definition and model in both tables.
fn same_forms(a: &LevelObjects, b: &LevelObjects, object: ObjectIndex) -> bool {
    fn same<T>(a: Option<&Arc<T>>, b: Option<&Arc<T>>) -> bool {
        match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        }
    }
    same(a.definition_of(object), b.definition_of(object)) && same(a.model_of(object), b.model_of(object))
}

/// The volume and the distances the scenario gives a sound scenery.
fn placement_sound(level: Option<&LoadedLevel>, object: &LevelObject) -> Option<SoundPlacement> {
    let ObjectOrigin::Placed { placement, .. } = object.origin else { return None };
    level?.scenario.placements.get(placement as usize)?.sound
}

/// The runs of effects that hang on no object, each place once.
fn placed_sources(effects: &StartedEffects) -> Vec<PlacedSource> {
    let mut places = BTreeMap::new();
    for run in effects.iter() {
        if let Some((place, frame, cluster)) = placed_run(run) {
            places.entry(place).or_insert_with(|| PlacedSource { place, effect: run.definition.tag.clone(), frame, cluster });
        }
    }
    places.into_values().collect()
}

/// The place, the frame and the cluster of a run that hangs on no object.
fn placed_run(run: &StartedEffect) -> Option<(u32, [f32; 12], Option<ClusterReference>)> {
    match &run.host {
        EffectHost::World { frame, cluster } => Some((run.placed?, *frame, *cluster)),
        EffectHost::Object(_) | EffectHost::Flight { .. } => None,
    }
}

/// Same attachment order as the level's effect world, when the preview
/// delegates starting those effects to sound.
fn placed_flags(level: Option<&LoadedLevel>) -> Vec<PlacedSource> {
    let Some(level) = level else { return Vec::new() };
    level.assembly.attached.iter().filter(|thing| thing.kind == AttachmentKind::Effect).zip(0u32..).map(|(thing, place)| PlacedSource {
        place,
        effect: thing.tag.clone(),
        frame: flag_transform(thing.position, thing.facing),
        cluster: level.cluster_at(thing.position),
    }).collect()
}

/// What the plan job gives back.
struct Made {
    plan: Arc<SoundPlan>,
    /// With Game Shaders off.
    effects: Option<StartedEffects>,
    /// Halo CE.
    colliders: Option<Blockers>,
}

/// What stands in the way of sound besides the structure (Halo CE's sound ray
/// also stops at scenery and machines, `0x40C310`), as it stands now.
struct Blockers {
    collision: Arc<ObjectCollision>,
    /// The scenery and machines with the revision `collision` has them at.
    objects: Vec<(ObjectIndex, u64)>,
}

impl Blockers {
    fn new(objects: &LevelObjects, collision: ObjectCollision, states: &ObjectStates) -> Self {
        let blocks = |row: &LevelObject| matches!(row.kind, ObjectType::Scenery | ObjectType::Machine);
        let objects = objects.iter().filter(|(object, row)| blocks(row) && object.at() < states.len());
        Self { collision: Arc::new(collision), objects: objects.map(|(object, _)| (object, states.revision(object))).collect() }
    }

    fn follow(&mut self, states: &ObjectStates) {
        let mut changed = Vec::new();
        for (object, revision) in &mut self.objects {
            if object.at() >= states.len() {
                continue;
            }
            let now = states.revision(*object);
            if *revision != now {
                *revision = now;
                changed.push(*object);
            }
        }
        if !changed.is_empty() {
            self.collision = Arc::new(self.collision.with_changed(states, &changed));
        }
    }
}

/// The objects with the permutations they draw now: the table has the ones
/// they were made with.
fn drawn_objects<'a>(objects: &'a LevelObjects, drawn: &[(ObjectIndex, Arc<[Option<u16>]>)]) -> Cow<'a, LevelObjects> {
    let mut out = Cow::Borrowed(objects);
    for (object, permutations) in drawn {
        let Some(row) = objects.get(*object) else { continue };
        if !Arc::ptr_eq(&row.permutations, permutations) && *row.permutations != **permutations {
            out.to_mut().objects[object.at()].permutations = Arc::clone(permutations);
        }
    }
    out
}

/// What the plan job takes with it.
struct PlanWork {
    kit: TagKit,
    basis: Basis,
    states: ObjectStates,
    previous: Option<Arc<SoundPlan>>,
}

impl PlanWork {
    fn run(self, job: &JobCx) -> Result<Made, LoadError> {
        let (tags, basis) = (self.kit.tags(), &self.basis);
        job.cancel.watch(tags.view());
        let objects = drawn_objects(&basis.objects, &basis.drawn);
        let effects = basis.own_effects.then(|| {
            let placed: Vec<PlacedEffect> = basis.placed.iter().map(|source| PlacedEffect {
                effect: source.effect.clone(),
                frame: source.frame,
                cluster: source.cluster,
                placement: source.place,
            }).collect();
            StartedEffects::new(&objects, &carried(&objects, &tags), &placed, &tags)
        });
        let colliders = SoundRules::of(objects.game)
            .objects_block
            .then(|| Blockers::new(&objects, ObjectCollision::new(&objects, &self.states, &tags), &self.states));
        job.cancel.check()?;
        let input = SceneInput {
            lineage: basis.world.get(),
            objects: &objects,
            placed: &basis.placed,
            level: basis.level.as_ref().map(|level| &level.level),
            water: basis.level.as_ref().map(|level| Arc::clone(&level.water)),
        };
        let plan = prepare_sound_scene(&tags, &input, &basis.settings, self.previous.as_ref());
        // A plan that was given up half way is not one.
        job.cancel.check()?;
        let plan = plan.map_err(|error| LoadError::Failed(error.to_string()))?;
        Ok(Made { plan, effects, colliders })
    }
}

impl SceneSound {
    /// Take in the job that ended, and start the next one if one is due. One
    /// at a time: what changes while it runs is judged when it lands, and a
    /// plan that is old by then is thrown away.
    fn plan(&mut self, ctx: &egui::Context, view: &SoundView<'_>, prefs: &SceneSoundPrefs) {
        let Some(hub) = self.page.as_ref().map(|page| page.hub.clone()) else { return };
        let language = language(ctx);
        if let Some(job) = &mut self.job {
            let Some(result) = job.poll() else { return };
            self.job = None;
            match result {
                Ok(made) => {
                    let current = hub.plan_landed(&view.key, &made.plan.reads);
                    if current && self.basis.as_mut().is_some_and(|basis| basis.holds(view, prefs, language.as_deref())) {
                        self.install(made);
                    } else {
                        drop_off_thread(made, 0);
                    }
                }
                Err(LoadError::Failed(why)) => {
                    let problem: Arc<str> = format!("The sound of {} could not be prepared: {why}", view.title).into();
                    hub.plan_failed(&view.key, Arc::clone(&problem));
                    self.problem = Some(problem);
                }
                // Nobody but this page gives a job up, and then drops it.
                Err(LoadError::Cancelled) => self.basis = None,
            }
        }
        let changed = hub.take_dirty(&view.key);
        let holds = self.basis.as_mut().is_some_and(|basis| basis.holds(view, prefs, language.as_deref()));
        if holds && !changed {
            // The basis can be that of a plan that failed.
            if self.problem.is_none()
                && let (Some(basis), Some(drawn)) = (&self.basis, &mut self.drawn)
            {
                drawn.objects = Arc::clone(&basis.objects);
                drawn.level.clone_from(&basis.level);
            }
            return;
        }
        let basis = Basis::of(view, prefs.settings(language));
        hub.plan_started(&view.key);
        let work = PlanWork {
            kit: view.kit.clone(),
            basis: basis.clone(),
            states: view.states.clone(),
            previous: self.drawn.as_ref().map(|drawn| &drawn.plan).or(self.previous.as_ref().map(|left| &left.plan)).cloned(),
        };
        self.job = Some(LoadJob::start(ctx, JobKind::Small, true, move |job| work.run(job)));
        if let Some(old) = self.basis.replace(basis) {
            drop_off_thread(old, 0);
        }
    }

    fn install(&mut self, made: Made) {
        let Some(basis) = &mut self.basis else { return };
        self.problem = None;
        basis.drawn.retain(|(object, _)| made.plan.owner(SourceOwner::Object(*object)).is_some());
        self.first_plan.get_or_insert(made.plan.id);
        self.watch_due = true;
        let previous = self.drawn.as_ref().map(|drawn| &drawn.plan).or(self.previous.as_ref().map(|left| &left.plan));
        if previous.is_none_or(|old| !same_active_structures(old, &made.plan)) {
            self.cluster = ListenerCluster::default();
        }
        let keep_effects = self.own_effects.is_some() && made.effects.is_some() && self.drawn.as_ref().is_some_and(|drawn| {
            drawn.plan.effects.len() == made.plan.effects.len()
                && drawn.plan.effects.iter().all(|(tag, old)| made.plan.effects.get(tag).is_some_and(|new| Arc::ptr_eq(old, new)))
                && same_rows((&drawn.objects, drawn.level.as_deref()), (&basis.objects, basis.level.as_deref()))
                && placed_flags(drawn.level.as_deref()) == basis.placed
        });
        if !keep_effects && made.effects.is_some() {
            // They start at rest, so whatever ran of the last ones is over.
            self.others = true;
        }
        let effects = if keep_effects { made.effects } else { std::mem::replace(&mut self.own_effects, made.effects) };
        if self.drawn.is_none() {
            self.join_due = true;
        }
        let drawn = self.drawn.replace(Drawn::new(made.plan, Arc::clone(&basis.objects), made.colliders, basis.level.clone()));
        let movements = std::mem::take(&mut self.movements);
        drop_off_thread((effects, drawn, self.previous.take(), movements), 0);
    }
}

// ---------------------------------------------------------------------------
// The tick

type RootTransforms = Vec<(ObjectIndex, [f32; 12])>;

/// A plan with what the sound world was told last.
struct Drawn {
    plan: Arc<SoundPlan>,
    level: Option<Arc<LoadedLevel>>,
    /// The table its positions are of.
    objects: Arc<LevelObjects>,
    /// As [`SoundPlan::owners`].
    told: Vec<Told>,
    /// Every machine of a level with its position as last sent. One without a
    /// sound is no owner, and its door still opens and closes portals.
    machines: Vec<(ObjectIndex, Option<f32>)>,
    /// The owners and the machines, sorted: who can be absent.
    present: Vec<SourceOwner>,
    /// Reach: where the objects that hang on nothing stood when the plan was
    /// made.
    roots: RootTransforms,
    colliders: Option<Blockers>,
    absent: Arc<[SourceOwner]>,
    skipped: Arc<[SourceOwner]>,
    /// What `skipped` was worked out for.
    skipped_at: Option<(ListenerCluster, RootTransforms)>,
    /// `None`: not asked yet.
    rain: Option<f32>,
}

/// What a world that is gone was left with: it plays on until the next one
/// has a plan.
struct Left {
    plan: Arc<SoundPlan>,
    absent: Arc<[SourceOwner]>,
    skipped: Arc<[SourceOwner]>,
    colliders: Option<Arc<ObjectCollision>>,
    rain: f32,
}

/// What an owner's last pose was made from.
#[derive(Default)]
struct Told {
    pose: Option<ToldPose>,
    /// The functions' values, as bits (off is NaN).
    functions: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq)]
struct ToldPose {
    revision: u64,
    velocity: [f32; 3],
    device: Option<f32>,
    speed: Option<f32>,
    scripted: bool,
}

/// The function as the sound world takes it.
///
/// A jeep's `fake_audio_speed` is the one of the tick before: Halo 4 Sapien's
/// `VehicleInstance::Update` (0x14124C030) sends the vehicle's `Sound RTPCs`
/// rows (0x14124BC80, called at 0x14124C3DA; each row's value read through
/// `object_get_function_value`, whose jeep export 0x14124D030 reads the speed
/// as it stands) before it writes the new speed (0x14124C5D8); Halo 2
/// Anniversary's (0x14123C880) sends them at 0x14123CC2C and writes at
/// 0x14123CE2A. The row is sent whatever the value, 0 too.
fn sound_value(states: &ObjectStates, object: ObjectIndex, name: FunctionName) -> f32 {
    static FAKE_AUDIO_SPEED: std::sync::LazyLock<FunctionName> = std::sync::LazyLock::new(|| FunctionName::of("fake_audio_speed"));
    if name == *FAKE_AUDIO_SPEED
        && let Some(functions) = states.function_state(object)
    {
        return functions.sound_value(name, states.time());
    }
    let now = states.function(object, name);
    if now.on { now.value } else { f32::NAN }
}

impl Drawn {
    fn new(plan: Arc<SoundPlan>, objects: Arc<LevelObjects>, colliders: Option<Blockers>, level: Option<Arc<LoadedLevel>>) -> Self {
        let told = plan.owners.iter().map(|_| Told::default()).collect();
        let machines: Vec<(ObjectIndex, Option<f32>)> = objects.iter().filter(|(_, row)| level.is_some() && row.kind == ObjectType::Machine).map(|(object, _)| (object, None)).collect();
        let mut present: Vec<SourceOwner> = plan.owners.iter().map(|planned| planned.owner).collect();
        present.extend(machines.iter().map(|(object, _)| SourceOwner::Object(*object)));
        present.sort_unstable();
        present.dedup();
        let roots = match &plan.reach_activation {
            Some(_) => objects.iter().filter(|(object, row)| row.root == *object).map(|(object, row)| (object, row.transform)).collect(),
            None => Vec::new(),
        };
        Self { plan, level, objects, told, machines, present, roots, colliders, absent: Arc::default(), skipped: Arc::default(), skipped_at: None, rain: None }
    }

    fn left(&self) -> Left {
        Left {
            plan: Arc::clone(&self.plan),
            absent: Arc::clone(&self.absent),
            skipped: Arc::clone(&self.skipped),
            colliders: self.colliders.as_ref().map(|blockers| Arc::clone(&blockers.collision)),
            rain: self.rain.unwrap_or(0.0),
        }
    }

    /// The owners something of which changed since the last tick, and the
    /// machines that moved. `speeds`: how fast the clips move their objects;
    /// `scripted`: the objects a clip of the card poses.
    fn poses(&mut self, states: &ObjectStates, speeds: &BTreeMap<ObjectIndex, f32>, scripted: impl Fn(ObjectIndex) -> bool) -> Vec<OwnerPose> {
        let mut out = Vec::new();
        let same_table = Arc::ptr_eq(&self.objects, states.objects());
        for (planned, told) in self.plan.owners.iter().zip(&mut self.told) {
            let object = match planned.owner {
                SourceOwner::Object(object) => object,
                SourceOwner::PlacedEffect(_) => {
                    // It stands where the scenario has it.
                    if told.pose.is_none() {
                        told.pose = Some(ToldPose { revision: 0, velocity: [0.0; 3], device: None, speed: None, scripted: false });
                        out.push(placed_pose(planned));
                    }
                    continue;
                }
            };
            // An edit can have made another object of the row while its new
            // plan is still being made: this one's markers are not its.
            if object.at() >= states.len() || !(same_table || same_forms(&self.objects, states.objects(), object)) {
                continue;
            }
            let row = states.row(object);
            if !row.shown {
                // It is absent; when it comes back it is made anew.
                told.pose = None;
                continue;
            }
            let now = ToldPose {
                revision: states.revision(object),
                velocity: row.velocity,
                device: row.device.map(|device| device.position),
                speed: speeds.get(&object).copied(),
                scripted: planned.supports_user_animation_location(self.plan.game) && scripted(object),
            };
            let values = planned.functions.iter().map(|name| sound_value(states, object, *name).to_bits());
            if told.pose == Some(now) && values.clone().eq(told.functions.iter().copied()) {
                continue;
            }
            told.pose = Some(now);
            told.functions.clear();
            told.functions.extend(values);
            let markers = planned.markers.iter().enumerate();
            out.push(OwnerPose {
                owner: planned.owner,
                transform: row.transform,
                sphere: row.sphere,
                markers: markers.filter_map(|(position, marker)| Some((position as u16, states.marker(marker.at.as_ref()?)))).collect(),
                functions: told.functions.iter().enumerate().map(|(position, bits)| (position as u16, f32::from_bits(*bits))).collect(),
                velocity: now.velocity,
                speed: now.speed,
                device: now.device,
                scripted: now.scripted,
            });
        }
        let planned_poses = out.len();
        for (object, sent) in &mut self.machines {
            if object.at() >= states.len() {
                continue;
            }
            let row = states.row(*object);
            if !row.shown {
                // Its portal is let go, and taken again when it comes back.
                *sent = None;
                continue;
            }
            let position = row.device.map(|device| device.position);
            if *sent == position {
                continue;
            }
            *sent = position;
            let owner = SourceOwner::Object(*object);
            if out[..planned_poses].binary_search_by_key(&owner, |pose| pose.owner).is_err() {
                let (transform, sphere, velocity) = (row.transform, row.sphere, row.velocity);
                out.push(OwnerPose { owner, transform, sphere, markers: Vec::new(), functions: Vec::new(), velocity, speed: None, device: position, scripted: false });
            }
        }
        out
    }

    /// The owners that are hidden or deleted now, sorted. A machine without a
    /// sound is named too: Halo 2's holds a portal.
    fn absent(&mut self, states: &ObjectStates) -> Arc<[SourceOwner]> {
        let gone = |owner: &SourceOwner| match *owner {
            SourceOwner::Object(object) => object.at() >= states.len() || !states.row(object).shown,
            SourceOwner::PlacedEffect(_) => false,
        };
        if !self.present.iter().copied().filter(gone).eq(self.absent.iter().copied()) {
            self.absent = self.present.iter().copied().filter(gone).collect();
        }
        Arc::clone(&self.absent)
    }

    /// Reach: the owners its Sapien does not refresh for a camera in
    /// `cluster`, sorted.
    fn skipped(&mut self, level: Option<&LoadedLevel>, states: &ObjectStates, cluster: ListenerCluster) -> Arc<[SourceOwner]> {
        let (Some(level), Some(activation)) = (level, &self.plan.reach_activation) else { return Arc::clone(&self.skipped) };
        let roots = self.roots.iter().filter(|(object, _)| object.at() < states.len());
        let moved: RootTransforms =
            roots.map(|(object, loaded)| (*object, loaded, states.row(*object).transform)).filter(|(_, loaded, now)| **loaded != *now).map(|(object, _, now)| (object, now)).collect();
        if self.skipped_at.as_ref().is_none_or(|(at, before)| *at != cluster || *before != moved) {
            let objects = activation.unrefreshed(&level.level, cluster, &moved).unwrap_or_default();
            let owners = objects.into_iter().map(SourceOwner::Object);
            let mut owners: Vec<SourceOwner> = owners.filter(|owner| self.plan.owner(*owner).is_some()).collect();
            owners.sort_unstable();
            self.skipped = owners.into();
            self.skipped_at = Some((cluster, moved));
        }
        Arc::clone(&self.skipped)
    }

    /// Reach: how much rain falls where the listener is.
    fn rain(&mut self, level: Option<&LoadedLevel>, step: &Step, at: [f32; 3], cluster: ListenerCluster) -> f32 {
        if let (Some(level), PlanWeather::Reach(rows)) = (level, &self.plan.weather)
            && (step.ticks() > 0 || self.rain.is_none())
        {
            self.rain = Some(reach_rain_amount(level, rows, at, cluster.reference()));
        }
        self.rain.unwrap_or(0.0)
    }

    fn colliders(&mut self, states: &ObjectStates) -> Option<Arc<dyn ObjectColliders>> {
        let blockers = self.colliders.as_mut()?;
        blockers.follow(states);
        Some(blockers.collision.clone())
    }
}

/// A run that hangs on no object, as the plan has it.
fn placed_pose(planned: &PlannedOwner) -> OwnerPose {
    OwnerPose {
        owner: planned.owner,
        transform: planned.transform,
        sphere: BoundingSphere { center: position_of(&planned.transform), radius: 0.0 },
        markers: Vec::new(),
        functions: Vec::new(),
        velocity: [0.0; 3],
        speed: None,
        device: None,
        scripted: false,
    }
}

fn position_of(transform: &[f32; 12]) -> [f32; 3] {
    [transform[9], transform[10], transform[11]]
}

impl SceneSound {
    /// Send the frame's tick.
    fn tell(&mut self, ctx: &egui::Context, view: &SoundView<'_>, frame_audition: bool, events: &mut StepEvents) {
        let Some(mut step) = self.timeline.step(view.moments, self.drawn.is_some()) else { return };
        let scrubbed = view.clips.iter().any(|(_, motion)| matches!(motion, ClipMotion::Scrubbed(_)));
        if scrubbed && !frame_audition {
            // A scrub is a seek: nothing between the two frames happened.
            step.discontinuity.get_or_insert(Discontinuity::Seek);
        }
        let start = TickTime::at(step.from);
        let began = self.cues.start(&step);
        self.follow_effects(view, start, events);

        let position = view.listener.position;
        let teleported = self.listener.replace(position).is_some_and(|before| distance(before, position) > view.reach);
        if let Some(drawn) = &self.drawn {
            let found = drawn.level.as_ref().map(|level| listener_cluster(&level.level, position)).unwrap_or_default();
            self.cluster.observe(found);
        }
        let speeds = self.clip_speeds(ctx, view);
        self.clip_cues(view, frame_audition, &step, began, events);
        self.tick_markers(view, began, step.end_time(), events);
        events.sort();

        let mut tick = SceneTick {
            key: view.key.clone(),
            plan: None,
            step,
            listener: view.listener,
            listener_teleported: teleported,
            listener_cluster: self.cluster,
            owners: Vec::new(),
            absent: Arc::default(),
            skipped: Arc::default(),
            events: std::mem::take(events),
            colliders: None,
            rain: 0.0,
            auditions: Vec::new(),
            paused: view.paused,
            focused: view.focused,
            detail: self.is_looked_at(ctx),
        };
        if let Some(drawn) = &mut self.drawn {
            let level = drawn.level.clone();
            tick.plan = Some(Arc::clone(&drawn.plan));
            tick.owners = drawn.poses(view.states, &speeds, |object| self.clips.get(&object).is_some_and(|audition| matches!(audition.stage, Stage::Playing(..))));
            tick.absent = drawn.absent(view.states);
            tick.skipped = drawn.skipped(level.as_deref(), view.states, self.cluster);
            tick.rain = drawn.rain(level.as_deref(), &step, position, self.cluster);
            tick.colliders = drawn.colliders(view.states);
            tick.auditions = std::mem::take(&mut self.asked);
        } else if let Some(left) = &self.previous {
            tick.plan = Some(Arc::clone(&left.plan));
            tick.absent = Arc::clone(&left.absent);
            tick.skipped = Arc::clone(&left.skipped);
            tick.rain = left.rain;
            tick.colliders = left.colliders.clone().map(|colliders| colliders as Arc<dyn ObjectColliders>);
        }
        // Without a plan it still says which page has the focus.
        if let Some(page) = &self.page {
            page.hub.publish(ctx, tick);
        }
    }

    /// Whether a card or an overlay asked for the details lately.
    fn is_looked_at(&self, ctx: &egui::Context) -> bool {
        let at = f64::from_bits(self.looked.load(Ordering::Relaxed));
        at > 0.0 && ctx.input(|input| input.time) - at <= DETAIL_LINGER_SECONDS
    }
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let [x, y, z] = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (x * x + y * y + z * z).sqrt()
}

// ---------------------------------------------------------------------------
// Running effects

impl SceneSound {
    /// Bring `events` (the picture's of this frame) in line with whose effects
    /// are heard, and tell of the runs the sound world missed.
    fn follow_effects(&mut self, view: &SoundView<'_>, start: TickTime, events: &mut StepEvents) {
        let source = match (view.effects, &mut self.own_effects) {
            (Some(_), own) => {
                if let Some(own) = own.take() {
                    drop_off_thread(own, 0);
                }
                Some(EffectSource::Picture)
            }
            (None, Some(own)) => {
                events.clear();
                for moment in view.moments.iter().filter(|moment| moment.dt > 0.0) {
                    own.step(view.states, &ObjectMoment { time: moment.time, dt: moment.dt, step: moment.step, eyes: &[] });
                    events.events.extend_from_slice(own.events());
                }
                Some(EffectSource::Own)
            }
            // Switched off just now: the job that makes its own runs.
            (None, None) => None,
        };
        if std::mem::take(&mut self.others) || self.source != source {
            self.end_runs(start, events);
            self.source = source;
            self.join_due = true;
        }
        let running = match source {
            Some(EffectSource::Picture) => view.effects,
            Some(EffectSource::Own) => self.own_effects.as_ref(),
            None => None,
        };
        if self.join_due
            && let (Some(running), Some(drawn), Some(now)) = (running, &self.drawn, view.moments.last())
        {
            join(&drawn.plan, running, view.states, now.time, start, events);
            self.join_due = false;
        }
        for event in &events.events {
            if let StepEventKind::EffectStarted { effect, instance, .. } = &event.kind {
                self.runs.entry(*instance).or_insert_with(|| (event.owner, effect.clone()));
            } else if let StepEventKind::EffectEnded { instance, .. } = &event.kind {
                self.runs.remove(instance);
            }
        }
    }

    /// All runs the sound world knows are over.
    fn end_runs(&mut self, at: TickTime, events: &mut StepEvents) {
        for (instance, (owner, effect)) in std::mem::take(&mut self.runs) {
            events.push(StepEvent { owner, at, kind: StepEventKind::EffectEnded { effect, cancelled: true, instance } });
        }
    }
}

/// Tell the sound world of the effects that run at `now` without its having
/// heard them begin. The loops held for the whole effect start with
/// `EffectStarted`, those bound to an event with `EffectEventEntered`, which
/// is sent for no other event: its one-shots are over.
fn join(plan: &SoundPlan, effects: &StartedEffects, states: &ObjectStates, now: f64, at: TickTime, events: &mut StepEvents) {
    for run in effects.iter().filter(|run| run.ended.is_none_or(|ended| ended > now)) {
        let Some(sounds) = plan.effect_sounds.of(&run.definition.tag).filter(|sounds| !sounds.is_empty()) else { continue };
        let instance = run.id.0;
        if events.events.iter().any(|event| matches!(event.kind, StepEventKind::EffectStarted { instance: begun, .. } if begun == instance)) {
            continue;
        }
        let (owner, marker, scale) = match &run.host {
            EffectHost::Object(place) => {
                let marker = run.owner.and_then(|owner| plan.owner(SourceOwner::Object(owner))).and_then(|(_, planned)| {
                    planned.markers.iter().find(|marker| marker.at.as_ref().is_some_and(|at| at.object == place.object && at.marker == place.marker))
                });
                let scale = run.owner.map(|owner| states.function(owner, run.scales.primary).or_zero());
                (run.owner, marker.map(|marker| marker.name.to_string()), scale)
            }
            EffectHost::World { .. } | EffectHost::Flight { .. } => (run.owner, None, None),
        };
        let effect = &run.definition.tag.path;
        events.push(StepEvent { owner, at, kind: StepEventKind::EffectStarted { effect: effect.clone(), event: 0, part: 0, instance, scale, power: None, marker } });
        let mut bound: Vec<u16> = sounds.iter().filter(|sound| sound.looping && sound.event != u16::MAX && sound.via.is_empty()).map(|sound| sound.event).collect();
        bound.sort_unstable();
        bound.dedup();
        for event in bound {
            if run.times.age(usize::from(event), now - run.began).is_some()
                && !events.events.iter().any(|reported| matches!(reported.kind, StepEventKind::EffectEventEntered { instance: begun, event: slot, .. } if begun == instance && slot == event))
            {
                events.push(StepEvent { owner, at, kind: StepEventKind::EffectEventEntered { effect: effect.clone(), event, instance } });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Clips: auditions and the object page's

/// A clip read and decoded for one object.
struct ReadClip {
    clip: ClipRef,
    pose: Arc<ClipPose>,
    nodes: Arc<NodeMap>,
    name: String,
    graph: Option<String>,
}

enum WhichClip {
    Named(String),
    Cue(AnimationClip),
}

/// Read and decode a clip of `object`'s animation graph.
fn read_clip(ctx: &egui::Context, kit: &TagKit, objects: &Arc<LevelObjects>, object: ObjectIndex, which: WhichClip, root: Option<String>) -> LoadJob<ReadClip> {
    let (kit, objects) = (kit.clone(), Arc::clone(objects));
    LoadJob::start(ctx, JobKind::Small, true, move |job| {
        let tags = kit.tags();
        job.cancel.watch(tags.view());
        let failed = |why: &str| LoadError::Failed(why.to_owned());
        let definition = objects.definition_of(object).ok_or_else(|| failed("The object has no definition."))?;
        let clips = ObjectClips::new(&tags);
        let chain = clips.chain(definition).ok_or_else(|| failed("The object has no animation graph."))?;
        let graph_name = |graph: usize| match graph.checked_sub(1) {
            None => root.as_deref(),
            Some(parent_of) => chain.graphs.get(parent_of)?.parent.as_deref(),
        };
        let clip = match which {
            WhichClip::Named(name) => chain.find(&name),
            WhichClip::Cue(cue) => chain.graphs.iter().enumerate().find_map(|(graph, definition)| {
                let name = graph_name(graph)?;
                let clip = definition.clips.get(usize::from(cue.animation))?;
                (TagName::new(name) == TagName::new(&cue.graph) && clip.name.eq_ignore_ascii_case(&cue.name))
                    .then_some(ClipRef { graph: graph as u8, clip: cue.animation })
            }),
        };
        let clip = clip.ok_or_else(|| failed("The animation graph has no such clip."))?;
        let pose = clips.load(&chain, clip).map_err(LoadError::Failed)?;
        job.cancel.check()?;
        let nodes = objects.model_of(object).map_or(&[][..], |model| &model.nodes[..]);
        Ok(ReadClip { clip, pose, nodes: chain.node_map(clip.graph, nodes), name: chain.clip(clip).name.clone(), graph: graph_name(usize::from(clip.graph)).map(str::to_owned) })
    })
}

/// A clip an object plays for the card.
struct ClipAudition {
    looping: bool,
    stage: Stage,
    /// The frames it passed over in this app frame.
    heard: Option<HeardClip>,
}

enum Stage {
    Reading(LoadJob<ReadClip>),
    Playing(ReadClip, Travel),
}

/// Where a clip played for the card is: at the authored rate, while the world
/// runs. A looping one goes on from its loop frame until it is stopped, one
/// that does not loop crosses its last frames once and ends.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Travel {
    frames: u16,
    loop_frame: u16,
    looping: bool,
    /// Frames into the clip, wrapped.
    position: f32,
    done: bool,
}

impl Travel {
    fn new(frames: u16, loop_frame: u16, looping: bool) -> Self {
        Self { frames, loop_frame: loop_frame.min(frames.saturating_sub(1)), looping, position: 0.0, done: frames == 0 }
    }

    /// The travel over `seconds`, not wrapped: from, to, and whether the clip
    /// ended. `None` when it does not move.
    fn advance(&mut self, seconds: f64) -> Option<(f32, f32, bool)> {
        if self.done || !(seconds.is_finite() && seconds > 0.0) {
            return None;
        }
        let from = self.position;
        let to = from + seconds as f32 * AUTHORED_TICK_RATE;
        let (count, loop_frame) = (f32::from(self.frames), f32::from(self.loop_frame));
        if self.looping {
            self.position = if to < count { to } else { loop_frame + (to - loop_frame) % (count - loop_frame).max(1.0) };
            return Some((from, to, false));
        }
        let last = count - 1.0;
        self.done = to >= last;
        self.position = to.min(last);
        Some((from, to, self.done))
    }

    /// The step from `from` to `to`, as cues are looked up. One that does not
    /// loop wraps nowhere.
    fn heard(&self, name: &str, from: f32, to: f32, ended: bool) -> HeardClip {
        let count = f32::from(self.frames);
        let loop_frame = if self.looping { f32::from(self.loop_frame) } else { count };
        HeardClip { name: name.to_owned(), from, to, frame_count: count, loop_frame, reverse: false, ended }
    }
}

impl ReadClip {
    /// The clip with its play head at `frame`.
    fn play(&self, frame: f32, looping: bool) -> ObjectAnimation {
        ObjectAnimation::Clip(ClipPlay {
            clip: Arc::clone(&self.pose),
            nodes: Arc::clone(&self.nodes),
            clock: if looping { PlaybackClock::Loop } else { PlaybackClock::Once },
            time: f64::from(frame) / f64::from(AUTHORED_TICK_RATE),
            overlays: Vec::new(),
            muted: Arc::default(),
            root_movement: false,
            weapon_ik: Vec::new(),
            hand_pose: None,
        })
    }
}

/// The root speed of an object page's clip.
enum Movement {
    Reading(LoadJob<ReadClip>),
    /// `None`: it could not be read, and the clip's name decides the gait.
    Read(Option<Arc<ClipPose>>),
}

impl SceneSound {
    /// After an edit or a reload: an audition goes on only on the object it
    /// was meant for.
    fn keep_same_objects(&mut self, states: &ObjectStates) {
        let now = states.objects();
        if self.objects.as_ref().is_some_and(|before| Arc::ptr_eq(before, now)) {
            return;
        }
        if let Some(before) = self.objects.replace(Arc::clone(now)) {
            let tag = |objects: &LevelObjects, object: ObjectIndex| objects.definition_of(object).map(|definition| definition.tag.clone());
            let same = |object: ObjectIndex| {
                let origins = (before.get(object).map(|row| row.origin), now.get(object).map(|row| row.origin));
                origins.1.is_some() && origins.0 == origins.1 && tag(&before, object) == tag(now, object)
            };
            self.clips.retain(|object, _| same(*object));
        }
        self.watch_due = true;
    }

    /// The functions the plan's owners name are asked every tick: the states
    /// work them out with the row.
    fn watch_functions(&mut self, states: &mut ObjectStates) {
        let Some(drawn) = self.drawn.as_ref().filter(|_| self.watch_due) else { return };
        for planned in &drawn.plan.owners {
            if let SourceOwner::Object(object) = planned.owner
                && !planned.functions.is_empty()
                && object.at() < states.len()
                && same_forms(&drawn.objects, states.objects(), object)
            {
                states.watch(object, &planned.functions);
            }
        }
        self.watch_due = false;
    }

    fn start_clip(&mut self, ctx: &egui::Context, states: &ObjectStates, object: ObjectIndex, clip: WhichClip, looping: bool) {
        let Some(kit) = self.kit.as_ref().filter(|_| object.at() < states.len()) else { return };
        self.clip_problem = None;
        let root = self.drawn.as_ref().and_then(|drawn| drawn.plan.owner(SourceOwner::Object(object))).and_then(|(_, owner)| owner.sounds.animation_graph.as_ref()).map(|root| root.path.clone());
        let stage = Stage::Reading(read_clip(ctx, kit, states.objects(), object, clip, root));
        if let Some(old) = self.clips.insert(object, ClipAudition { looping, stage, heard: None }) {
            drop_off_thread(old, 0);
        }
    }

    /// Move the auditioned clips on. Whether one of them moves, so that the
    /// next frame is due.
    fn play_clips(&mut self, states: &mut ObjectStates, moments: &[WorldMoment]) -> bool {
        if self.clips.is_empty() {
            return false;
        }
        let seconds: f64 = moments.iter().map(|moment| f64::from(moment.dt)).sum();
        // A frame without time is not a pause: a pane drawn slowly gets some
        // of those. `paused` is of the last tick; a clock that goes on again
        // says so before the next.
        let runs = !self.paused || seconds > 0.0 || moments.iter().any(|moment| moment.step.discontinuity.is_some());
        let mut moves = false;
        let mut over = Vec::new();
        for (&object, audition) in &mut self.clips {
            audition.heard = None;
            match &mut audition.stage {
                Stage::Reading(job) => match job.poll() {
                    None => {}
                    Some(Ok(read)) => {
                        states.set_animation(object, read.play(0.0, audition.looping));
                        let travel = Travel::new(read.pose.frames, read.pose.loop_frame, audition.looping);
                        audition.stage = Stage::Playing(read, travel);
                        moves = true;
                    }
                    Some(Err(error)) => {
                        if let LoadError::Failed(why) = error {
                            self.clip_problem = Some(format!("The clip could not be played: {why}").into());
                        }
                        over.push(object);
                    }
                },
                Stage::Playing(read, travel) => {
                    if travel.done {
                        over.push(object);
                        moves = true;
                    } else {
                        if let Some((from, to, ended)) = travel.advance(seconds) {
                            audition.heard = Some(travel.heard(&read.name, from, to, ended));
                            states.set_animation(object, read.play(travel.position, audition.looping));
                        }
                        moves |= runs;
                    }
                }
            }
        }
        for object in over {
            self.clips.remove(&object);
            put_back(states, object);
        }
        moves
    }

    /// How fast the clips move their objects over the ground, for the gait of
    /// a foot contact. `None` for one that is not known: the clip's name
    /// decides then.
    fn clip_speeds(&mut self, ctx: &egui::Context, view: &SoundView<'_>) -> BTreeMap<ObjectIndex, f32> {
        let mut speeds = BTreeMap::new();
        for (object, audition) in &self.clips {
            if let (Some(heard), Stage::Playing(read, _)) = (&audition.heard, &audition.stage)
                && let Some(speed) = ground_speed(&read.pose, heard)
            {
                speeds.insert(*object, speed);
            }
        }
        self.movements.retain(|object, _| view.clips.iter().any(|(of, _)| of == object));
        for (object, motion) in view.clips {
            let ClipMotion::Played(heard) = motion else { continue };
            let steps = self.drawn.as_ref().and_then(|drawn| cues_of(&drawn.plan, *object)).is_some_and(|(sounds, _)| {
                sounds.cues.iter().any(|cue| cue.footstep && cue.animation_name.eq_ignore_ascii_case(&heard.name))
            });
            if !steps {
                continue;
            }
            let read = || {
                let job = read_clip(ctx, view.kit, view.states.objects(), *object, WhichClip::Named(heard.name.clone()), None);
                (heard.name.clone(), Movement::Reading(job))
            };
            let (name, movement) = self.movements.entry(*object).or_insert_with(read);
            if *name != heard.name {
                (*name, *movement) = read();
            }
            if let Movement::Reading(job) = movement
                && let Some(read) = job.poll()
            {
                *movement = Movement::Read(read.ok().map(|read| read.pose));
            }
            if let Movement::Read(Some(pose)) = movement
                && let Some(speed) = ground_speed(pose, heard)
            {
                speeds.insert(*object, speed);
            }
        }
        speeds
    }

    /// The cues the clips crossed in this step.
    fn clip_cues(&self, view: &SoundView<'_>, frame_audition: bool, step: &Step, began: TickTime, events: &mut StepEvents) {
        let Some(drawn) = &self.drawn else { return };
        for (object, motion) in view.clips {
            let heard = match motion {
                ClipMotion::Played(heard) => heard,
                ClipMotion::Scrubbed(heard) if frame_audition => heard,
                ClipMotion::None | ClipMotion::Scrubbed(_) => continue,
            };
            let Some((sounds, graph)) = cues_of(&drawn.plan, *object) else { continue };
            let crossing = Crossing { object: *object, graph, clip: heard, began, end: step.end_time(), game: drawn.plan.game };
            crossing.cues(sounds, |cue| cue.animation_name.eq_ignore_ascii_case(&heard.name), events);
        }
        for (object, audition) in &self.clips {
            let (Some(heard), Stage::Playing(read, _)) = (&audition.heard, &audition.stage) else { continue };
            let Some((sounds, _)) = cues_of(&drawn.plan, *object) else { continue };
            let Some(graph) = &read.graph else { continue };
            let graph = TagName::new(graph);
            let crossing = Crossing { object: *object, graph: graph.as_str(), clip: heard, began, end: step.end_time(), game: drawn.plan.game };
            crossing.cues(sounds, |cue| cue.animation == read.clip.clip && cue.graph.eq_ignore_ascii_case(graph.as_str()), events);
        }
    }
}

impl SceneSound {
    /// Halo 2: the markers of each owner a sound or an effect cue of this
    /// step names, as each tick such a cue fires on began, for the ticks that
    /// began inside the step (`TickMarkers`; the sound world holds the pose
    /// the step began with itself). MCC Halo 2 Sapien plays a clip's frame
    /// events while the object updates, before its node matrices are
    /// written (`game_update` 0x5E9AB0: 0x9D9890 at 0x5E9D02, then the
    /// matrices at 0x5E9D21; the key event callback 0x9C67B0 reads the
    /// marker through 0x9C5970), so a cue reads the pose of the tick before
    /// its own. Our objects stand at the step's end; the owner's clip is
    /// posed again where its play head stood as the tick began
    /// ([`ObjectStates::marker_at_clip_time`]), and the clips of the objects
    /// it hangs from with it ([`ObjectStates::marker_at_clip_times`]): Halo 2
    /// writes no node matrices before every object has updated. Only owners
    /// whose cues fire in the step.
    fn tick_markers(&self, view: &SoundView<'_>, began: TickTime, end: TickTime, events: &mut StepEvents) {
        let Some(drawn) = self.drawn.as_ref().filter(|drawn| drawn.plan.game == GameId::Halo2) else { return };
        let cued = events.events.iter().filter(|event| matches!(event.kind, StepEventKind::AnimationCue { table: AnimationCueTable::Sound | AnimationCueTable::Effect, .. }));
        let mut wanted: Vec<(ObjectIndex, Tick)> = cued.filter_map(|event| Some((event.owner?, event.at.tick))).filter(|(_, tick)| TickTime::at(*tick) > began).collect();
        wanted.sort_unstable();
        wanted.dedup();
        let same_table = Arc::ptr_eq(&drawn.objects, view.states.objects());
        for (object, tick) in wanted {
            // As `Drawn::poses`: another object of the row has other markers.
            if object.at() >= view.states.len() || !(same_table || same_forms(&drawn.objects, view.states.objects(), object)) || !view.states.row(object).shown {
                continue;
            }
            let Some(clip) = self.clip_of(view, object) else { continue };
            let Some(time) = clip_time_at(clip, began, end, TickTime::at(tick)) else { continue };
            let Some((_, planned)) = drawn.plan.owner(SourceOwner::Object(object)) else { continue };
            // Every object of the family as the tick began: a parent's clip
            // put back too, so an owner on a moving parent stands where the
            // parent stood (`ObjectStates::marker_at_clip_times`).
            let time_of = |other: ObjectIndex| {
                if other == object {
                    return Some(time);
                }
                self.clip_of(view, other).and_then(|clip| clip_time_at(clip, began, end, TickTime::at(tick)))
            };
            let listed = planned.markers.iter().enumerate().filter_map(|(position, marker)| Some((position as u16, marker.at.as_ref()?)));
            let markers: Option<Vec<(u16, [f32; 12])>> = listed
                .map(|(position, at)| {
                    if at.object == object {
                        view.states.marker_at_clip_time(at, time)?;
                    }
                    Some((position, view.states.marker_at_clip_times(at, &time_of)))
                })
                .collect();
            if let Some(markers) = markers.filter(|markers| !markers.is_empty()) {
                events.tick_markers.push(TickMarkers { owner: object, tick, markers });
            }
        }
    }

    /// The clip `object` played over this step: the card's, else the object
    /// page's. A scrub has no play head between its two ends.
    fn clip_of<'s>(&'s self, view: &'s SoundView<'_>, object: ObjectIndex) -> Option<&'s HeardClip> {
        if let Some(audition) = self.clips.get(&object) {
            return match (&audition.heard, &audition.stage) {
                (Some(heard), Stage::Playing(..)) => Some(heard),
                _ => None,
            };
        }
        view.clips.iter().find(|(of, _)| *of == object).and_then(|(_, motion)| match motion {
            ClipMotion::Played(heard) => Some(heard),
            ClipMotion::None | ClipMotion::Scrubbed(_) => None,
        })
    }
}

/// Seconds into `clip` where its play head stood at `moment` of the step from
/// `start` to `end`, over which it went from `clip.from` to `clip.to`: the
/// inverse of [`frame_moment`], wrapped as the clip wraps. `None` for a step
/// without time or a clip without frames.
fn clip_time_at(clip: &HeardClip, start: TickTime, end: TickTime, moment: TickTime) -> Option<f64> {
    let (a, b) = (start.as_ticks(), end.as_ticks());
    if b <= a || clip.frame_count <= 0.0 {
        return None;
    }
    let share = ((moment.as_ticks() - a) / (b - a)).clamp(0.0, 1.0);
    let (from, to) = (f64::from(clip.from), f64::from(clip.to));
    let travelled = from + share * (to - from);
    // Backward the clip stood at `to - (travelled - from)`.
    let frame = if clip.reverse { from + to - travelled } else { travelled };
    let (count, loop_frame) = (f64::from(clip.frame_count), f64::from(clip.loop_frame));
    let frame = if loop_frame < count && frame >= count { loop_frame + (frame - loop_frame) % (count - loop_frame) } else { frame.clamp(0.0, (count - 1.0).max(0.0)) };
    Some(frame / f64::from(AUTHORED_TICK_RATE))
}

/// The root's speed over the frames `heard` passed. A clip that runs backward
/// has none the game would know.
fn ground_speed(pose: &ClipPose, heard: &HeardClip) -> Option<f32> {
    if heard.reverse {
        return None;
    }
    pose.movement.horizontal_speed(heard.from, heard.to, heard.frame_count, heard.loop_frame, AUTHORED_TICK_RATE)
}

/// The cues of `object`'s animation graph, and the graph.
fn cues_of(plan: &SoundPlan, object: ObjectIndex) -> Option<(&AnimationSounds, &str)> {
    let (_, planned) = plan.owner(SourceOwner::Object(object))?;
    let graph = planned.sounds.animation_graph.as_ref()?;
    Some((&**plan.animation_sounds.of(graph)?, graph.path.as_str()))
}

// ---------------------------------------------------------------------------
// Clip cues

/// Where each step of one page began in the page's time. A step that continues
/// the last one began at its end ([`Step::end_time`], the part of a tick that
/// is carried over included); the first step, a seek and a reload begin at
/// their first tick. Every step goes through it, cues or not.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct CueClock {
    /// The last step's epoch and end.
    last: Option<(u32, TickTime)>,
}

impl CueClock {
    /// The moment `step` began at, remembering where it ends.
    fn start(&mut self, step: &Step) -> TickTime {
        let fresh = matches!(step.discontinuity, Some(Discontinuity::Start | Discontinuity::Seek | Discontinuity::Reload));
        let start = match self.last {
            Some((epoch, end)) if !fresh && epoch == step.epoch && end.tick == step.from => end,
            _ => TickTime::at(step.from),
        };
        self.last = Some((step.epoch, step.end_time()));
        start
    }
}

/// `frame` (not wrapped, between `from` and `to`) as a moment of the time from
/// `start` to `end` in which the clip went from `from` to `to`: a cue a
/// fraction of the way through the travel lands that fraction of the way
/// through the time, however the app's frames split it (`animation-sync.md`
/// "Preview timing contract" #3). Never at `end` itself: that is the next
/// step's.
fn frame_moment(start: TickTime, end: TickTime, from: f32, to: f32, frame: f32) -> TickTime {
    let span = f64::from(to) - f64::from(from);
    let share = if span > 0.0 { ((f64::from(frame) - f64::from(from)) / span).clamp(0.0, 1.0) } else { 0.0 };
    let (a, b) = (start.as_ticks(), end.as_ticks().max(start.as_ticks()));
    let mut ticks = a + share * (b - a);
    if b > a && ticks >= b {
        ticks = (b - 1e-6).max(a);
    }
    let whole = ticks.floor().max(0.0);
    TickTime::new(Tick(whole as u64), (ticks - whole) as f32)
}

/// One clip's travel over one step.
struct Crossing<'a> {
    object: ObjectIndex,
    /// Named by the event when the cue itself names no graph.
    graph: &'a str,
    clip: &'a HeardClip,
    began: TickTime,
    end: TickTime,
    game: GameId,
}

impl Crossing<'_> {
    /// The sound and the effect cues that `matches` and the clip crossed, each
    /// at its moment, naming the graph that supplies the cue, the clip's index
    /// in that graph and the row (inherited-audio.md #3: a child's and a
    /// parent's clip can share index, row and frame). Whether a cue may play
    /// is the sound world's to say.
    fn cues(&self, sounds: &AnimationSounds, matches: impl Fn(&AnimationSoundCue) -> bool, out: &mut StepEvents) {
        self.table(&sounds.cues, AnimationCueTable::Sound, &matches, out);
        self.table(&sounds.effect_cues, AnimationCueTable::Effect, &matches, out);
    }

    fn table(&self, all: &[AnimationSoundCue], table: AnimationCueTable, matches: &impl Fn(&AnimationSoundCue) -> bool, out: &mut StepEvents) {
        let clip = self.clip;
        // A clip that ends by itself crosses its last frames too, those past
        // `to` at the step's end (`animation-sync.md` "Terminal and loop
        // behavior": the last-frame cue plays once on natural completion,
        // never on a scrub or a stop).
        let crossed_to = if clip.ended && !clip.reverse { clip.frame_count } else { clip.to };
        if crossed_to.partial_cmp(&clip.from) != Some(std::cmp::Ordering::Greater) {
            return;
        }
        let cues: Vec<&AnimationSoundCue> = all.iter().filter(|cue| matches(cue)).collect();
        if cues.is_empty() {
            return;
        }
        let mut occurrences = cue_occurrences(&cues, clip.from, crossed_to, clip.frame_count, clip.loop_frame, self.game);
        if clip.reverse {
            // In the order the clip met them, the last frame first.
            occurrences.reverse();
        }
        for (index, frame) in occurrences {
            let Some(cue) = cues.get(index) else { continue };
            // Backward the clip reached `frame` after `to - frame`.
            let travelled = if clip.reverse { clip.from + (clip.to - frame) } else { frame };
            out.push(StepEvent {
                owner: Some(self.object),
                at: frame_moment(self.began, self.end, clip.from, clip.to, travelled),
                kind: StepEventKind::AnimationCue {
                    graph: if cue.graph.is_empty() { self.graph.to_owned() } else { cue.graph.clone() },
                    animation: cue.animation,
                    frame: cue.frame,
                    table,
                    index: cue.ordinal,
                    reverse: clip.reverse,
                },
            });
        }
    }
}

#[cfg(test)]
mod engine_kit_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn step(epoch: u32, from: u64, to: u64, fraction: f32, discontinuity: Option<Discontinuity>) -> Step {
        Step { epoch, sequence: 0, from: Tick(from), to: Tick(to), fraction, discontinuity, tick_rate: 60.0 }
    }

    fn moment(step: Step) -> WorldMoment {
        WorldMoment { time: step.end_time().as_ticks() / 60.0, dt: step.seconds() as f32, step }
    }

    fn cue(frame: u16, ordinal: u16) -> AnimationSoundCue {
        AnimationSoundCue {
            graph: "objects\\door\\door".to_owned(),
            animation: 2,
            animation_name: "open".to_owned(),
            frame,
            sound: "sound\\door".to_owned(),
            marker: None,
            ordinal,
            source: "graph",
            flags: Vec::new(),
            footstep: false,
        }
    }

    /// The rows an `open` clip crossed, with the ticks they fall on.
    fn crossed(cues: Vec<AnimationSoundCue>, clip: &HeardClip, began: TickTime, end: TickTime) -> Vec<(u16, f64)> {
        let sounds = AnimationSounds { cues, ..AnimationSounds::default() };
        let mut events = StepEvents::default();
        let crossing = Crossing { object: ObjectIndex(3), graph: "", clip, began, end, game: GameId::Halo3 };
        crossing.cues(&sounds, |cue| cue.animation_name == clip.name, &mut events);
        let row = |event: &StepEvent| match &event.kind {
            StepEventKind::AnimationCue { index, .. } => (*index, event.at.as_ticks()),
            other => panic!("not a cue: {other:?}"),
        };
        events.events.iter().map(row).collect()
    }

    /// Several pieces of one frame are one step; a jump in their middle leaves
    /// what follows it.
    /// Halo 2: a cue of a later tick of a step reads the pose its tick
    /// began with. The play head there is as far through the clip's travel
    /// as the tick's start is through the step (`frame_moment` the other way
    /// round), never past the cue it fires, and wrapped as the clip wraps.
    #[test]
    fn a_tick_inside_a_step_finds_the_play_head_it_began_with() {
        let clip = |from: f32, to: f32, looping: bool| HeardClip { name: String::new(), from, to, frame_count: 10.0, loop_frame: if looping { 2.0 } else { 10.0 }, reverse: false, ended: false };
        let (start, end) = (TickTime::at(Tick(0)), TickTime::at(Tick(6)));
        let frame = |clip: &HeardClip, tick: u64| clip_time_at(clip, start, end, TickTime::at(Tick(tick))).map(|time| time * f64::from(AUTHORED_TICK_RATE));
        let near = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() < 1e-6);
        // A cue at frame 6.2 of a travel from 4 to 7 fires in tick 4, which
        // began at frame 6.
        let travel = clip(4.0, 7.0, false);
        assert_eq!(frame_moment(start, end, 4.0, 7.0, 6.2).tick, Tick(4));
        assert!(near(frame(&travel, 4), 6.0), "{:?}", frame(&travel, 4));
        // From 8 to 11 of ten frames: a looping clip is at its loop frame,
        // one that does not loop stands on its last.
        assert!(near(frame(&clip(8.0, 11.0, true), 4), 2.0), "{:?}", frame(&clip(8.0, 11.0, true), 4));
        assert!(near(frame(&clip(8.0, 11.0, false), 6), 9.0));
        // Backward the clip went from 7 down to 4.
        let back = HeardClip { reverse: true, ..clip(4.0, 7.0, false) };
        assert!(near(frame(&back, 4), 5.0));
        assert_eq!(clip_time_at(&travel, start, start, start), None, "a step without time");
    }

    #[test]
    fn the_pieces_of_a_frame_are_one_step() {
        let mut timeline = Timeline::default();
        let pieces = [moment(step(0, 10, 12, 0.0, None)), moment(step(0, 12, 14, 0.5, None))];
        let whole = timeline.step(&pieces, true).expect("there are moments");
        assert_eq!((whole.from, whole.to, whole.fraction, whole.discontinuity), (Tick(10), Tick(14), 0.5, None));
        let jumped = [moment(step(0, 14, 16, 0.0, None)), moment(step(0, 90, 91, 0.0, Some(Discontinuity::Seek)))];
        let after = timeline.step(&jumped, true).expect("there are moments");
        assert_eq!((after.from, after.to, after.discontinuity), (Tick(90), Tick(91), Some(Discontinuity::Seek)));
        assert!(after.sequence > whole.sequence);
    }

    /// Steps nobody published are a hitch. Control: a step that goes on where
    /// the last one stopped is none.
    #[test]
    fn a_gap_between_two_ticks_is_a_hitch() {
        let mut timeline = Timeline::default();
        timeline.step(&[moment(step(0, 0, 2, 0.0, None))], true);
        let next = timeline.step(&[moment(step(0, 2, 4, 0.0, None))], true).expect("there are moments");
        assert_eq!(next.discontinuity, None);
        let later = timeline.step(&[moment(step(0, 9, 10, 0.0, None))], true).expect("there are moments");
        assert_eq!(later.discontinuity, Some(Discontinuity::Hitch));
    }

    /// A reload is said once, in an epoch of its own, by the first step that
    /// goes with a plan: until then the world before plays on.
    #[test]
    fn a_reload_waits_for_its_plan() {
        let mut timeline = Timeline::default();
        let next = |timeline: &mut Timeline, from: u64, planned: bool| {
            let step = timeline.step(&[moment(step(0, from, from + 2, 0.0, None))], planned).expect("there are moments");
            (step.epoch, step.discontinuity)
        };
        let before = next(&mut timeline, 0, true);
        timeline.restart(Discontinuity::Reload);
        assert_eq!(next(&mut timeline, 2, false), before);
        assert_eq!(next(&mut timeline, 4, true), (before.0 + 1, Some(Discontinuity::Reload)));
        assert_eq!(next(&mut timeline, 6, true), (before.0 + 1, None));
    }

    /// A cue lands as far into the step as its frame into the travel, and the
    /// carried part of a tick counts.
    #[test]
    fn a_cue_lands_where_the_clip_met_it() {
        let mut clock = CueClock::default();
        let first = step(0, 0, 2, 0.5, Some(Discontinuity::Start));
        assert_eq!(clock.start(&first), TickTime::at(Tick(0)));
        let second = step(0, 2, 4, 0.5, None);
        let began = clock.start(&second);
        assert_eq!(began, TickTime::new(Tick(2), 0.5));
        let clip = HeardClip { name: "open".to_owned(), from: 4.0, to: 5.0, frame_count: 30.0, loop_frame: 30.0, reverse: false, ended: false };
        let met = crossed(vec![cue(4, 0), cue(5, 1)], &clip, began, second.end_time());
        assert_eq!(met, [(0, 2.5)], "frame 5 is the next step's");
    }

    /// The cue on the last frame plays once, when the clip ends by itself.
    #[test]
    fn the_last_frame_is_crossed_when_a_clip_ends() {
        let mut travel = Travel::new(10, 0, false);
        let (began, end) = (TickTime::at(Tick(0)), TickTime::at(Tick(20)));
        let (from, to, ended) = travel.advance(8.0 / 30.0).expect("it moves");
        assert!(!ended);
        assert!(crossed(vec![cue(9, 0)], &travel.heard("open", from, to, ended), began, end).is_empty());
        let (from, to, ended) = travel.advance(2.0 / 30.0).expect("it moves");
        assert!(ended && travel.done);
        assert_eq!(crossed(vec![cue(9, 0)], &travel.heard("open", from, to, ended), began, end).len(), 1);
        assert_eq!(travel.advance(1.0), None);
    }

    /// A looping clip goes on from its loop frame.
    #[test]
    fn a_looping_clip_goes_back_to_its_loop_frame() {
        let mut travel = Travel::new(10, 4, true);
        let (_, to, ended) = travel.advance(11.0 / 30.0).expect("it moves");
        assert!((to - 11.0).abs() < 1e-3 && !ended);
        assert!((travel.position - 5.0).abs() < 1e-3);
    }
}
