//! Halo 4's area screen effects in a level (H4-FX-3, fx-audit-h4 §J).
//!
//! # What MCC does (`halo4_tag_test`, "M")
//!
//! - **Creation.** `event_generate_part` (M 0x14037A7B0, case `sefc`) makes
//!   an `s_screen_effect_datum` (`screen_effect_new`, M 0x1403BDA10) at the
//!   part's place, on the effect's object where it has one (types 1 and 2)
//!   and on none at a `structure_meta` flag (type 0). It makes none while the
//!   event datum is running already (its flag bit 2) unless the part says
//!   `create even when event loops back to self` (part flag 8).
//! - **Definitions.** The element postprocess (M 0x1403BC540) holds
//!   `maximum distance` ≥ 1e-4 and `delay`, `lifetime` ≥ 0, and sets the
//!   hidden flag `render thread` when any camera setting is on
//!   ([`renders`]); the block's (M 0x1403BC7B0) gives `play sequentially`
//!   effects each the last one's end as its delay.
//! - **Sample.** `screen_effect_sample` (M 0x1403BDC50, from
//!   `c_player_view::render` M 0x1408B63C0) starts from nothing, accumulates
//!   the scenario's `global screen effect` (scenario +1832; M 0x1403BD6B0:
//!   every `render thread` definition at strength 1, no falloff, no flag
//!   test), then every live datum: each `render thread` definition that
//!   `is_visible` (M 0x1403BD4B0) at the datum's age, at the strength
//!   `evaluate_falloff` (M 0x1403BD2D0) gives from the datum's distance and
//!   angle to the camera, accumulated (M 0x1403BCC70) when above 0. A
//!   `draw precisely one` definition (flag 7) is taken once per frame.
//! - **Use.** `setup_camera_fx_parameters(boost − deboost)`
//!   (M 0x1408BA170) hands the stops to `c_camera_fx_values::update`
//!   (M 0x140875C40), which stores them as its +516: the render exposure is
//!   `2^(S + boost)` and the self-illumination's stops are taken at
//!   `S + boost` too (`get_illum_render_scale` M 0x1408B61E0, the +0x258
//!   update writes), so the boost acts as stops added to the view's
//!   ([`h4_view_exposure`]).
//!
//! # Here
//!
//! The started effects are `attached_lights::effect_hosts`' (objects'
//! attachments, and the flags' effects on their stand-in object). Each
//! `sefc` part makes one [`H4PlacedScreen`] per location, its age the time
//! since its event last began (or first began, where it is made only once).
//! [`H4LevelScreen::sample`] is `screen_effect_sample` from a view, and the
//! level's composer adds its stops to the camera fx's per view.
//!
//! Not drawn `[named]`: `postprocess_player_view`'s colour terms (hue,
//! saturation, filters, gamma, the grading lookup: Halo 4's level composite
//! has no hue/saturation stage yet), the blur, the screen shaders, the
//! motion suck, and the update thread's `fov`, `hud fade` and `screen shake`
//! (M 0x1403BE440); the weather's two rain screen effects and the director's
//! ten. `[inferred]`: one datum per part per location, aged from the event's
//! latest start (a looping event makes a datum every pass; with `lifetime`
//! 0 the older ones live on, and differ only where the time falloff reads
//! the raw age); a definition's function evaluated at its input alone
//! (`sub_1403C9720` is passed no range: our range 0); the `draw precisely
//! one` key is the effect and definition (MCC adds the definition index to
//! the tag index); the motion suck's direction stays in the world (MCC turns
//! it into the view).

use std::sync::Arc;

use blam_tags::{TagFunction, TagStruct};

use blam_sim::tag_files::tag_fields::elements;
use blam_sim::tag_files::tag_fields::has_flag;
use blam_sim::tag_files::tag_fields::has_flag_labelled;
use blam_sim::math::function_definitions::tag_function_at;
use blam_sim::effects::effects::EffectTimes;
use blam_sim::effects::effects::ONE_TICK;
use blam_sim::effects::screen_effect::Gen3ScreenSettings;
use blam_sim::effects::screen_effect::read_h4_screen_settings;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::effects::systems::view_frame_of;
use crate::app::model_preview::next::games::halo3::camera_fx::CameraFxValues;
use crate::core::source::TagSource;

/// `k_real_epsilon` in `evaluate_falloff` (M 0x1403BD2D0's `0.000099999997`).
const REAL_EPSILON: f32 = 1.0e-4;

/// How many `draw precisely one` keys one sample keeps (M 0x1403BDC50's 8).
const MOST_PRECISELY_ONE: usize = 8;

/// `flags`' options by their labels (the definition's names, with the
/// older names in braces).
const DEBUG_DISABLE: [&str; 1] = ["debug disable"];
const OUTSIDE_RADIUS: [&str; 1] = ["allow effect outside radius"];
const UNATTACHED: [&str; 1] = ["unattached"];
const FIRST_PERSON: [&str; 2] = ["first person", "first person only"];
const THIRD_PERSON: [&str; 2] = ["third person", "third person only"];
const NO_CAMERA_FALLOFFS: [&str; 2] = ["disable camera falloffs", "cinematic"];
const ONLY_ATTACHED_OBJECT: [&str; 1] = ["only affects attached object"];
const PRECISELY_ONE: [&str; 2] = ["draw precisely one (ask Bill before you check this)", "draw precisely one"];
const INSTANT: [&str; 1] = ["instant duration"];

/// A definition's `object falloff`.
#[derive(Debug, Clone)]
struct H4ObjectFalloff {
    /// `Input Variable`, empty for none (the time input).
    input: String,
    mapping: TagFunction,
}

/// One `s_single_screen_effect_definition` that renders (module doc).
#[derive(Debug, Clone)]
struct H4ScreenDefinition {
    settings: Gen3ScreenSettings,
    radius: f32,
    delay: f32,
    lifetime: f32,
    /// `instant duration`: its lifetime is one tick.
    instant: bool,
    debug_disable: bool,
    outside_radius: bool,
    no_camera_falloffs: bool,
    unattached: bool,
    first_person: bool,
    third_person: bool,
    only_attached_object: bool,
    precisely_one: bool,
    distance_falloff: Option<TagFunction>,
    time_falloff: Option<TagFunction>,
    angle_falloff: Option<TagFunction>,
    object_falloff: Option<H4ObjectFalloff>,
}

/// The element postprocess's `render thread` test (M 0x1403BC540): any
/// camera setting the render thread's sample reads is on.
fn renders(element: TagStruct<'_>) -> bool {
    let real = |name: &str| element.read_real(name).unwrap_or(0.0);
    let reference = |name: &str| element.read_tag_ref_path(name).is_some_and(|path| !path.is_empty());
    let above = [
        "horizontal blur",
        "vertical blur",
        "vision mode",
        "contrast enhance",
        "desaturation",
        "exposure boost",
        "exposure deboost",
        "gamma enhance",
        "gamma reduce",
        "hue left",
        "hue right",
        "bright noise",
        "dark noise",
        "saturation",
        "tron",
        "color replace strength",
        "hud fade",
    ];
    let filter = element.read_rgb("color filter");
    let floor = element.read_rgb("color floor");
    above.iter().any(|name| real(name) > 0.0)
        || real("motion suck") != 0.0
        || real("bloom buffer motion suck") != 0.0
        || [filter.red, filter.green, filter.blue].iter().any(|c| *c < 1.0)
        || [floor.red, floor.green, floor.blue].iter().any(|c| *c > 0.0)
        || reference("color grading look-up-texture")
        || reference("shader effect")
}

impl H4ScreenDefinition {
    fn read(element: TagStruct<'_>, delay: f32) -> Self {
        let flagged = |labels: &[&str]| has_flag_labelled(element, "flags", labels);
        let real = |name: &str| element.read_real(name).unwrap_or(0.0);
        let falloff = |name: &str| element.descend(name).and_then(|holder| tag_function_at(&holder, "Mapping"));
        let object_falloff = element.descend("object falloff").and_then(|holder| {
            Some(H4ObjectFalloff { input: holder.read_string_id("Input Variable").unwrap_or_default(), mapping: tag_function_at(&holder, "Mapping")? })
        });
        Self {
            settings: read_h4_screen_settings(element),
            // The element postprocess's floors.
            radius: real("maximum distance").max(REAL_EPSILON),
            delay: delay.max(0.0),
            lifetime: real("lifetime").max(0.0),
            instant: flagged(&INSTANT),
            debug_disable: flagged(&DEBUG_DISABLE),
            outside_radius: flagged(&OUTSIDE_RADIUS),
            no_camera_falloffs: flagged(&NO_CAMERA_FALLOFFS),
            unattached: flagged(&UNATTACHED),
            first_person: flagged(&FIRST_PERSON),
            third_person: flagged(&THIRD_PERSON),
            only_attached_object: flagged(&ONLY_ATTACHED_OBJECT),
            precisely_one: flagged(&PRECISELY_ONE),
            distance_falloff: falloff("distance falloff"),
            time_falloff: falloff("time falloff"),
            angle_falloff: falloff("angle falloff"),
            object_falloff,
        }
    }

    /// The lifetime `is_visible` and `evaluate_falloff` take: a tick for
    /// `instant duration`.
    fn life(&self) -> f32 {
        if self.instant { ONE_TICK } else { self.lifetime }
    }

    /// `is_visible` (M 0x1403BD4B0) at `age`, for a viewer who is nobody's
    /// unit: on no object (a flag's) an effect naming a person shows only
    /// if it is `unattached`; on an object that is not the viewer's, `only
    /// affects attached object` shows only `unattached`, else `third
    /// person` shows (`sub_1408A8FA0`: the object is not the viewer's).
    fn visible(&self, age: f32, on_object: bool) -> bool {
        if self.debug_disable {
            return false;
        }
        let life = self.life();
        if life > 0.0 && (age <= self.delay || self.delay + life < age) {
            return false;
        }
        if !(self.first_person || self.third_person || self.unattached) {
            return true;
        }
        if !on_object || self.only_attached_object {
            return self.unattached;
        }
        self.third_person
    }

    /// `evaluate_falloff` (M 0x1403BD2D0): `object` is the object
    /// falloff's input on an object (None on none, where it is not read).
    fn strength(&self, distance: f32, angle: f32, age: f32, object: Option<Option<f32>>) -> f32 {
        if !self.outside_radius && !self.no_camera_falloffs && distance > self.radius {
            return 0.0;
        }
        let at = |function: &Option<TagFunction>, input: f32| function.as_ref().map_or(1.0, |function| function.evaluate(input, 0.0));
        let mut strength = if self.no_camera_falloffs { 1.0 } else { at(&self.distance_falloff, (distance / self.radius).clamp(0.0, 1.0)) };
        let life = self.life();
        let time_input = if life > REAL_EPSILON { ((age - self.delay) / life).clamp(0.0, 1.0) } else { age };
        strength *= at(&self.time_falloff, time_input);
        if !self.no_camera_falloffs {
            strength *= at(&self.angle_falloff, (angle / std::f32::consts::PI).clamp(0.0, 1.0));
        }
        if let Some(input) = object {
            let input = match (&self.object_falloff, input) {
                (Some(falloff), Some(value)) if !falloff.input.is_empty() => value,
                _ => time_input,
            };
            strength *= at(&self.object_falloff.as_ref().map(|falloff| falloff.mapping.clone()), input.clamp(0.0, 1.0));
        }
        strength
    }
}

/// An `area_screen_effect`'s rendering definitions.
#[derive(Debug)]
pub struct H4AreaScreenEffect {
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    path: String,
    definitions: Vec<H4ScreenDefinition>,
}

impl H4AreaScreenEffect {
    /// The tag at `path`, None where it does not load or no definition renders.
    pub fn read(reader: &TagReader, path: &str) -> Option<Arc<Self>> {
        let tag = reader.load(path, "area_screen_effect", *b"sefc").ok()?;
        let root = tag.root();
        let in_turn = has_flag(root, "global flags", "play sequentially - ignore delay settings");
        let mut start = 0.0;
        let mut definitions = Vec::new();
        for element in elements(root, "screen effects") {
            let lifetime = element.read_real("lifetime").unwrap_or(0.0).max(0.0);
            let delay = if in_turn { start } else { element.read_real("delay").unwrap_or(0.0) };
            start += lifetime;
            if renders(element) {
                definitions.push(H4ScreenDefinition::read(element, delay));
            }
        }
        (!definitions.is_empty()).then(|| Arc::new(Self { path: path.to_owned(), definitions }))
    }

    /// Every rendering definition at full strength: the scenario's global
    /// screen effect (M 0x1403BD6B0).
    fn as_global(&self) -> Gen3ScreenSettings {
        let mut settings = Gen3ScreenSettings::default();
        for definition in &self.definitions {
            settings.accumulate(&definition.settings, 1.0, [0.0; 3]);
        }
        settings
    }

    /// The most any definition reaches.
    #[cfg(test)]
    pub fn reach(&self) -> f32 {
        self.definitions.iter().map(|definition| definition.radius).fold(0.0, f32::max)
    }
}

/// When a placed datum was made.
#[derive(Debug, Clone)]
struct H4ScreenClock {
    times: Arc<EffectTimes>,
    event: usize,
    /// Made only on the event's first pass (module doc).
    first_only: bool,
}

impl H4ScreenClock {
    /// The datum's age at `time`, None before it is made.
    fn age(&self, time: f32) -> Option<f32> {
        if self.first_only {
            let begins = self.times.first_begins(self.event)?;
            return (time >= begins).then_some(time - begins);
        }
        self.times.since_begun(self.event, time)
    }
}

/// One screen effect datum of a level (module doc).
#[derive(Debug, Clone)]
pub struct H4PlacedScreen {
    pub position: [f32; 3],
    effect: Arc<H4AreaScreenEffect>,
    clock: H4ScreenClock,
    /// On an object: each definition's object falloff input (None where
    /// it names none). None on no object.
    object: Option<Vec<Option<f32>>>,
}

impl H4PlacedScreen {
    #[cfg(test)]
    pub fn path(&self) -> &str {
        &self.effect.path
    }

    #[cfg(test)]
    pub fn reach(&self) -> f32 {
        self.effect.reach()
    }

    /// A datum of `effect` at `position` (in the world) on no object, made
    /// once at time 0 and running on (tests).
    #[cfg(test)]
    fn at_rest(effect: Arc<H4AreaScreenEffect>, position: [f32; 3]) -> Self {
        let clock = H4ScreenClock { times: Arc::new(EffectTimes::lasting()), event: 0, first_only: false };
        Self { position, effect, clock, object: None }
    }
}

/// A Halo 4 level's screen effects (module doc).
pub struct H4LevelScreen {
    global: Option<Gen3ScreenSettings>,
    placed: Vec<H4PlacedScreen>,
    time: f32,
}

impl H4LevelScreen {
    /// None when nothing is placed and there is no global effect.
    pub fn new(placed: Vec<H4PlacedScreen>, global: Option<Gen3ScreenSettings>, time: f32) -> Option<Self> {
        (!placed.is_empty() || global.is_some()).then_some(Self { global, placed, time })
    }

    pub fn len(&self) -> usize {
        self.placed.len()
    }

    #[cfg(test)]
    pub fn placed(&self) -> &[H4PlacedScreen] {
        &self.placed
    }

    /// `screen_effect_sample` from `view` (module doc).
    pub fn sample(&self, view: &View) -> Gen3ScreenSettings {
        let frame = view_frame_of(view);
        let mut settings = self.global.unwrap_or_default();
        let mut taken: Vec<(*const H4AreaScreenEffect, usize)> = Vec::new();
        for placed in &self.placed {
            let Some(age) = placed.clock.age(self.time) else { continue };
            let toward: [f32; 3] = std::array::from_fn(|axis| placed.position[axis] - frame.eye[axis]);
            let distance = toward.iter().map(|axis| axis * axis).sum::<f32>().sqrt();
            let along: f32 = (0..3).map(|axis| toward[axis] * frame.forward[axis]).sum();
            let angle = (along / distance.max(f32::EPSILON)).clamp(-1.0, 1.0).acos();
            for (index, definition) in placed.effect.definitions.iter().enumerate() {
                if !definition.visible(age, placed.object.is_some()) {
                    continue;
                }
                let key = (Arc::as_ptr(&placed.effect), index);
                if definition.precisely_one && taken.contains(&key) {
                    continue;
                }
                let object = placed.object.as_ref().map(|inputs| inputs.get(index).copied().flatten());
                let strength = definition.strength(distance, angle, age, object);
                if strength > 0.0 {
                    settings.accumulate(&definition.settings, strength, toward);
                    if definition.precisely_one && taken.len() < MOST_PRECISELY_ONE {
                        taken.push(key);
                    }
                }
            }
        }
        settings
    }
}

/// The view's exposure stops and self-illumination scale with the screen
/// effects' `stops` (boost − deboost) added (module doc: M 0x140875C40,
/// 0x1408B61E0): `S' = S + stops`, the illum scale
/// `2^((S' − p)·s + p − S')`.
pub fn h4_view_exposure(values: &CameraFxValues, stops: f32) -> (f32, f32) {
    let total = values.stops() + stops;
    let preferred = values.self_illum_preferred;
    let illum = ((total - preferred) * values.self_illum_scale + preferred - total).exp2();
    (total, illum)
}

/// Every screen effect datum the started effects of a level make at rest
/// (module doc), with the scenario's global effect.
pub(in crate::app::model_preview) fn h4_level_screen(
    objects: &crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects,
    flags: &[&blam_sim::scenario::scenario_level_assembly_halo4::Halo4AttachedAtFlag],
    source: &TagSource,
    definitions: &std::path::Path,
    scenario: &str,
    time: f32,
) -> Option<H4LevelScreen> {
    use blam_sim::effects::effects::part_frame;
    use blam_sim::effects::effects::read_part_placement;
    use crate::app::model_preview::next::games::reach::attached_lights::world_frame;
    use blam_sim::math::bounds::transform_point;
    let group = u32::from_be_bytes(*b"sefc");
    let mut placed = Vec::new();
    let mut read: Vec<(String, Option<Arc<H4AreaScreenEffect>>)> = Vec::new();
    super::attached_lights::effect_hosts(objects, flags, source, definitions, &mut |reader, tag, markers, scale_of, to_world| {
        blam_sim::effects::effects::for_each_attached_part(reader, tag, |part| {
            if part.group != group || part.effect.once {
                return;
            }
            if !part.effect.scale_by.is_empty() && scale_of(&part.effect.scale_by) <= 0.0 {
                return;
            }
            let effect = match read.iter().find(|(path, _)| *path == part.path) {
                Some((_, effect)) => effect.clone(),
                None => {
                    let effect = H4AreaScreenEffect::read(reader, &part.path);
                    read.push((part.path.clone(), effect.clone()));
                    effect
                }
            };
            let Some(effect) = effect else { return };
            let every_pass = has_flag(part.part, "flags", "create even when event loops back to self");
            let clock = H4ScreenClock { times: Arc::clone(&part.times), event: part.event, first_only: !every_pass && part.times.loops_back_to_itself(part.event) };
            // On an object, each definition's object falloff input at rest.
            let object = to_world.is_none().then(|| {
                effect
                    .definitions
                    .iter()
                    .map(|definition| definition.object_falloff.as_ref().filter(|falloff| !falloff.input.is_empty()).map(|falloff| scale_of(&falloff.input)))
                    .collect()
            });
            let (offset, yaw, pitch) = read_part_placement(part.part);
            for marker in part.effect.locations(markers, &part.marker, &world_frame) {
                let (place, node) = world_frame(&marker);
                let (place, _, _) = part.placed(place, node);
                let place = part_frame(&place, offset, yaw, pitch);
                let position = to_world.map_or(place.position, |to_world| transform_point(to_world, place.position));
                placed.push(H4PlacedScreen { position, effect: Arc::clone(&effect), clock: clock.clone(), object: object.clone() });
            }
        });
    });
    let reader = TagReader::new(source);
    let global = reader
        .load(scenario, "scenario", *b"scnr")
        .ok()
        .and_then(|tag| tag.root().read_tag_ref_path("global screen effect"))
        .filter(|path| !path.is_empty())
        .and_then(|path| H4AreaScreenEffect::read(&reader, &path))
        .map(|effect| effect.as_global());
    H4LevelScreen::new(placed, global, time)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::camera::free::FreeCamera;
    use blam_tags::math::RealPoint3d;

    fn camera_at(place: [f32; 3]) -> View {
        FreeCamera { position: RealPoint3d { x: place[0], y: place[1], z: place[2] }, yaw: 0.0, pitch: 0.0, fov_y: 1.2, speed: 1.0 }.view([64, 64])
    }

    fn definition() -> H4ScreenDefinition {
        H4ScreenDefinition {
            settings: Gen3ScreenSettings::default(),
            radius: 3.0,
            delay: 0.0,
            lifetime: 0.0,
            instant: false,
            debug_disable: false,
            outside_radius: false,
            no_camera_falloffs: false,
            unattached: false,
            first_person: false,
            third_person: false,
            only_attached_object: false,
            precisely_one: false,
            distance_falloff: None,
            time_falloff: None,
            angle_falloff: None,
            object_falloff: None,
        }
    }

    /// `is_visible`'s person rule: a flag's effect naming a person shows
    /// only `unattached`; on someone else's object `third person` shows.
    /// Controls: no person flags show anywhere; `debug disable` and a
    /// lifetime's window hide.
    #[test]
    fn visibility_follows_is_visible() {
        let plain = definition();
        assert!(plain.visible(5.0, false) && plain.visible(5.0, true), "control: no person flags");
        let third = H4ScreenDefinition { third_person: true, ..definition() };
        assert!(!third.visible(5.0, false), "on no object, not unattached");
        assert!(third.visible(5.0, true), "on another's object, third person shows");
        let unattached = H4ScreenDefinition { unattached: true, ..definition() };
        assert!(unattached.visible(5.0, false));
        assert!(!unattached.visible(5.0, true), "on an object, unattached alone is not third person");
        let only = H4ScreenDefinition { third_person: true, only_attached_object: true, ..definition() };
        assert!(!only.visible(5.0, true), "only affects attached object: unattached decides");
        assert!(!H4ScreenDefinition { debug_disable: true, ..definition() }.visible(5.0, false));
        let timed = H4ScreenDefinition { delay: 1.0, lifetime: 2.0, ..definition() };
        assert!(!timed.visible(1.0, false), "strict on the delay");
        assert!(timed.visible(2.0, false));
        assert!(!timed.visible(3.5, false), "past its life");
        let instant = H4ScreenDefinition { instant: true, ..definition() };
        assert!(!instant.visible(1.0, false), "instant duration lasts a tick");
    }

    /// `evaluate_falloff`: nothing past the radius unless allowed; on no
    /// object the object falloff is not read (control: on an object its
    /// mapping, here absent, leaves 1).
    #[test]
    fn strength_stops_at_the_radius() {
        let plain = definition();
        assert_eq!(plain.strength(2.0, 0.0, 1.0, None), 1.0);
        assert_eq!(plain.strength(3.5, 0.0, 1.0, None), 0.0, "past the radius");
        let outside = H4ScreenDefinition { outside_radius: true, ..definition() };
        assert_eq!(outside.strength(3.5, 0.0, 1.0, None), 1.0);
        assert_eq!(plain.strength(2.0, 0.0, 1.0, Some(None)), 1.0);
    }

    /// The screen effects' stops act as the view's own: `2^(S + b)` and the
    /// illum scale at `S + b`. Control: no screen stops leave the camera
    /// fx's values.
    #[test]
    fn screen_stops_add_to_the_view() {
        let values = CameraFxValues::default();
        let (stops, illum) = h4_view_exposure(&values, 0.0);
        assert_eq!(stops, values.stops());
        assert!((illum - values.illum_scale()).abs() < 1e-6, "control");
        let (boosted, boosted_illum) = h4_view_exposure(&values, 3.0);
        assert!((boosted - values.stops() - 3.0).abs() < 1e-6);
        let preferred = values.self_illum_preferred;
        let expected = ((values.stops() + 3.0 - preferred) * values.self_illum_scale + preferred - values.stops() - 3.0).exp2();
        assert!((boosted_illum - expected).abs() < 1e-6);
    }

    /// With `BLAM_TEST_H4EK`: z05_cliffside's grav lift effect (`levels\
    /// multi\z05_cliffside\fx\energy\gravlift`, at a `structure_meta` flag)
    /// makes `gravlift_glow`'s datum, whose `blowout` definition boosts 3
    /// stops within 3 units (its `screenshake` one is the update thread's,
    /// so it does not render). From the datum the view's sample carries the
    /// boost; controls: 10 units away, and with no screen effects, the
    /// sample is the default.
    #[test]
    fn kit_cliffside_grav_lift_boosts_the_view_inside_it() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo4::{Halo4AssemblyOptions, halo4_level_assembly_with};
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::app::model_preview::next::games::halo3::objects::{Halo3ObjectInputs, halo3_level_objects};
        use crate::core::game::GameId;
        let scenario = "levels\\multi\\z05_cliffside\\z05_cliffside";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/z05_cliffside/z05_cliffside.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).expect("z05_cliffside loads");
        let assembly = halo4_level_assembly_with(&level, &mut provider, &Halo4AssemblyOptions { object_lighting: false, decorators: false, light_decorators: false });
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs { lighting: &[], cubemaps: &[] }, &mut provider);
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo4);
        let flags = super::super::effects::spawned_flag_effects(&assembly.effects);
        let time = crate::app::model_preview::next::effects::systems::STILL_TIME;
        let screen = h4_level_screen(&objects, &flags, &source, &definitions, scenario, time).expect("z05_cliffside places screen effects");
        println!("z05_cliffside: {} screen effect datums: {:?}", screen.len(), screen.placed().iter().map(|p| (p.path().to_owned(), p.position)).collect::<Vec<_>>());
        let lift = screen.placed().iter().find(|p| p.path().ends_with("gravlift_glow")).expect("the grav lift's glow");
        assert_eq!(lift.effect.definitions.len(), 1, "only `blowout` renders");
        assert!((lift.reach() - 3.0).abs() < 1e-5);
        let inside = screen.sample(&camera_at(lift.position));
        println!("inside: {inside:?}");
        assert!((inside.stops() - 3.0).abs() < 1e-3, "the full boost at the datum: {}", inside.stops());
        let away = [lift.position[0], lift.position[1], lift.position[2] + 10.0];
        let nearest = screen.placed().iter().map(|p| (0..3).map(|a| (p.position[a] - away[a]).powi(2)).sum::<f32>().sqrt() - p.reach()).fold(f32::MAX, f32::min);
        assert!(nearest > 0.0, "control: 10 units up is past every datum's reach");
        assert_eq!(screen.sample(&camera_at(away)), Gen3ScreenSettings::default(), "control: outside every effect");
        let none = H4LevelScreen::new(Vec::new(), None, time);
        assert!(none.is_none(), "control: no screen effects, no layer");
        // A datum made at rest of the same effect: the same boost (the
        // clock's control: an always-running datum).
        let rest = H4LevelScreen::new(vec![H4PlacedScreen::at_rest(Arc::clone(&lift.effect), lift.position)], None, time).expect("one datum");
        assert!((rest.sample(&camera_at(lift.position)).stops() - 3.0).abs() < 1e-3);
    }
}
