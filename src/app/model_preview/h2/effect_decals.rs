//! Halo 2 effects' `decal` and `colony` parts on an object (H2-FX-AUDIT):
//! what `effect_generate_part` (MCC halo2_mcc_tool `0x7CEB90`, called by
//! `sub_7CF420` at each marker of the part's location) does with them, read
//! here for a level to place (`next::games::halo2::effect_decals`).
//!
//! - **Whether a decal is made.** When the part's `draw regardless of
//!   distance` flag is set (flags bit 4), or `sub_73AF10(position, 20, 1)`
//!   passes (a local player's camera within 20 world units, scaled by its
//!   field-of-view factor; the level preview has no player, so it fails), or
//!   a roll of the effect's random is below 0.25.
//! - **Its velocity** (`sub_7D19E0`): `velocity bounds` (the tool's effect
//!   postprocess, `sub_69EE10`, makes a `decal` part's `0..0` into
//!   `0.5..0.5`: "for decals the distance at which decal is created") rolled:
//!   the lower bound times the A and B scales where `A/B scales values` name
//!   `velocity`, plus a roll of the spread times them where they name
//!   `velocity delta`; along the location's forward (global down under `face
//!   down regardless of location`), turned by a roll of `velocity cone
//!   angle` (times the scales under `velocity cone angle`) about a random
//!   axis.
//! - **Its radius**: a roll of `radius modifier bounds`; then `decal_new`
//!   (`0x7D54C0`, blam-sim's `halo2_effect_decal_new`).
//! - **Colonies.** `colony_new` (`sub_8A9A50`, `colonies.cpp`) returns at
//!   once unless the `colonies` HaloScript global is set (`byte_1483BF4`: in
//!   the script globals table at `0x1024920` as `colonies`, beside
//!   `decals` = `byte_1013D3C`, initialised 1; `colonies` is zero-initialised
//!   and no code of the tool writes it, only the console or a script). No
//!   H2 kit tag is a `colony` and no kit scenario names the global, so a
//!   `colony` part makes nothing in a level, as in the game
//!   ([`colony_new_makes`]).
//!
//! `[deviation]` the rolls come from a stream of the part's own (its effect,
//! marker and part, and the pass): the game draws from the effect's random
//! stream, which a preview cannot know.

use std::sync::Arc;

use blam_sim::structures::structure_runtime_decals_halo2::DecalRandom;

use blam_sim::tag_files::tag_fields::has_flag;
use blam_sim::objects::object_markers::MarkerFrame;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use blam_sim::effects::effects::EffectTimes;
use blam_sim::effects::effects::ONE_TICK;
use blam_sim::effects::effects::for_each_attached_part;
use blam_sim::effects::effects::part_markers;
use crate::app::model_preview::load::TagReader;
use blam_tags::TagFile;

/// The roll below which a `decal` part is made without its flag.
pub(crate) const DECAL_CHANCE: f32 = 0.25;

/// The `velocity bounds` the tool gives a `decal` part that has none
/// (`sub_69EE10`).
pub(crate) const DECAL_PART_VELOCITY: f32 = 0.5;

/// A part's `A/B scales values` bits `sub_7D19E0` reads.
const SCALES_VELOCITY: u32 = 1;
const SCALES_VELOCITY_DELTA: u32 = 2;
const SCALES_CONE: u32 = 4;

/// One `decal` part at one marker of its location.
#[derive(Debug, Clone)]
pub(crate) struct H2EffectDecal {
    /// The `decal` tag.
    pub(crate) decal: String,
    /// The marker's node and its place on it (as the object preview's
    /// frame gives it, posed by the model's rows).
    pub(crate) node: usize,
    pub(crate) position: [f32; 3],
    pub(crate) forward: [f32; 3],
    /// `face down regardless of location (decals)`: along global down.
    pub(crate) face_down: bool,
    /// `draw regardless of distance`.
    pub(crate) always: bool,
    /// `velocity bounds`, after the tool's default.
    pub(crate) velocity: [f32; 2],
    /// `velocity cone angle`, radians.
    pub(crate) cone: f32,
    pub(crate) radius_modifier: [f32; 2],
    /// `A scales values` and `B scales values`, the bits read here.
    pub(crate) scales: [u32; 2],
    /// The effect's A and B scales: names the object's functions answer.
    pub(crate) scale_by: String,
    pub(crate) secondary_by: String,
    pub(in crate::app::model_preview) times: Arc<EffectTimes>,
    pub(crate) event: usize,
    /// The part's own stream ([deviation], module doc).
    pub(crate) seed: u32,
}

/// What one pass of a `decal` part asks of `decal_new`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct H2DecalRoll {
    /// The cast: direction and reach, in the world.
    pub(crate) velocity: [f32; 3],
    pub(crate) radius_modifier: f32,
}

/// What [`read_h2_effect_decals`] finds.
#[derive(Debug, Clone, Default)]
pub(crate) struct H2EffectDecalsFound {
    pub(crate) decals: Vec<H2EffectDecal>,
    /// `colony` parts, which make nothing ([`colony_new_makes`]).
    pub(crate) colonies: usize,
}

/// A `decal` part's `velocity bounds` as the tool leaves them (`sub_69EE10`:
/// a lower bound of 0 with an upper bound of 0 becomes 0.5 both).
pub(crate) fn decal_part_velocity(lower: f32, upper: f32) -> [f32; 2] {
    if lower == 0.0 && upper == 0.0 { [DECAL_PART_VELOCITY; 2] } else { [lower, upper] }
}

/// `colony_new` (`sub_8A9A50`): whether a `colony` part makes or grows a
/// colony: the `colonies` global on, a definition, and an origin in a
/// cluster. A level loads with the global off.
#[cfg(test)]
pub(crate) fn colony_new_makes(colonies: bool, definition: bool, in_cluster: bool) -> bool {
    colonies && definition && in_cluster
}

/// The `colonies` global as a level loads (module doc).
#[cfg(test)]
pub(crate) const COLONIES_AT_LOAD: bool = false;

/// FNV-1a over `text`, letter case folded, from `hash`.
fn fold(hash: u32, text: &str) -> u32 {
    text.bytes().fold(hash, |h, b| (h ^ u32::from(b.to_ascii_lowercase())).wrapping_mul(0x0100_0193))
}

/// Every `decal` part (and the count of `colony` parts) of the effects
/// `object`'s attachments run, at each marker of the part's location.
pub(in crate::app::model_preview) fn read_h2_effect_decals(
    reader: &TagReader,
    object: &TagFile,
    markers: &[RenderModelPreviewMarker],
    frame: impl Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
) -> H2EffectDecalsFound {
    let decal_group = u32::from_be_bytes(*b"deca");
    let colony_group = u32::from_be_bytes(*b"coln");
    let mut found = H2EffectDecalsFound::default();
    for_each_attached_part(reader, object, |part| {
        if part.group == colony_group {
            found.colonies += 1;
            return;
        }
        if part.group != decal_group {
            return;
        }
        let root = part.part;
        let flag = |option: &str| has_flag(root, "flags", option);
        let scales = |field: &str| {
            [("velocity", SCALES_VELOCITY), ("velocity delta", SCALES_VELOCITY_DELTA), ("velocity cone angle", SCALES_CONE)]
                .into_iter()
                .filter(|(option, _)| has_flag(root, field, option))
                .fold(0, |bits, (_, bit)| bits | bit)
        };
        let velocity = root.read_real_bounds("velocity bounds");
        let radius = root.read_real_bounds("radius modifier bounds");
        for (index, marker) in part_markers(markers, &part.marker, part.effect.once).into_iter().enumerate() {
            let (place, node) = frame(&marker);
            let seed = fold(fold(fold(0x811C_9DC5, &part.effect.path), &part.marker), &part.path) ^ (index as u32).wrapping_mul(0x9E37_79B9);
            found.decals.push(H2EffectDecal {
                decal: part.path.clone(),
                node,
                position: place.position,
                forward: place.axes[0],
                face_down: flag("face down regardless of location (decals)"),
                always: flag("draw regardless of distance"),
                velocity: decal_part_velocity(velocity.lower, velocity.upper),
                cone: root.read_real("velocity cone angle").unwrap_or(0.0),
                radius_modifier: [radius.lower, radius.upper],
                scales: [scales("A scales values"), scales("B scales values")],
                scale_by: part.effect.scale_by.clone(),
                secondary_by: part.effect.secondary_by.clone(),
                times: Arc::clone(&part.times),
                event: part.event,
                seed,
            });
        }
    });
    found
}

/// `v` turned by `angle` about the unit `axis` (Rodrigues).
fn turned(v: [f32; 3], axis: [f32; 3], angle: f32) -> [f32; 3] {
    let (s, c) = angle.sin_cos();
    let d = v[0] * axis[0] + v[1] * axis[1] + v[2] * axis[2];
    let x = [axis[1] * v[2] - axis[2] * v[1], axis[2] * v[0] - axis[0] * v[2], axis[0] * v[1] - axis[1] * v[0]];
    [0, 1, 2].map(|k| v[k] * c + x[k] * s + axis[k] * d * (1.0 - c))
}

impl H2EffectDecal {
    /// When its event makes it, from the effect's start to `until` (level
    /// clock seconds), at most `most`: each pass's start (`sub_7CF420`
    /// generates parts as the event's duration begins).
    pub(crate) fn onsets(&self, until: f32, most: usize) -> Vec<f32> {
        let mut out = Vec::new();
        let mut from = -ONE_TICK;
        while out.len() < most {
            let Some(at) = self.times.begins_within(self.event, from, until) else { break };
            out.push((at - ONE_TICK * 0.5).max(0.0));
            from = at;
        }
        out
    }

    /// Pass `pass`'s rolls with the effect's A and B scales `scale`, its
    /// location's forward in the world `forward` (the part's own when not
    /// face down): none when it is not made (the 0.25 roll).
    pub(crate) fn roll(&self, pass: u32, scale: [f32; 2], forward: [f32; 3]) -> Option<H2DecalRoll> {
        let mut random = DecalRandom::from_seed(self.seed ^ pass.wrapping_mul(0x85EB_CA6B).rotate_left(13));
        if !self.always && random.real() >= DECAL_CHANCE {
            return None;
        }
        let by = |bit: u32| (0..2).filter(|&k| self.scales[k] & bit != 0).map(|k| scale[k]).product::<f32>();
        let lower = self.velocity[0] * by(SCALES_VELOCITY);
        let spread = (self.velocity[1] - self.velocity[0]) * by(SCALES_VELOCITY_DELTA);
        let speed = lower + spread * random.real();
        let cone = self.cone * by(SCALES_CONE) * random.real();
        let forward = if self.face_down { [0.0, 0.0, -1.0] } else { forward };
        let direction = if cone != 0.0 {
            let z = 2.0 * random.real() - 1.0;
            let phi = std::f32::consts::TAU * random.real();
            let r = (1.0 - z * z).max(0.0).sqrt();
            turned(forward, [r * phi.cos(), r * phi.sin(), z], cone)
        } else {
            forward
        };
        let radius_modifier = self.radius_modifier[0] + (self.radius_modifier[1] - self.radius_modifier[0]) * random.real();
        Some(H2DecalRoll { velocity: direction.map(|c| c * speed), radius_modifier })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decal(always: bool) -> H2EffectDecal {
        H2EffectDecal {
            decal: "decal".to_owned(),
            node: 0,
            position: [0.0; 3],
            forward: [1.0, 0.0, 0.0],
            face_down: false,
            always,
            velocity: decal_part_velocity(0.0, 0.0),
            cone: 0.0,
            radius_modifier: [1.0, 1.0],
            scales: [0, 0],
            scale_by: String::new(),
            secondary_by: String::new(),
            times: Arc::new(EffectTimes::of_events(&[([0.0, 0.0], [1.0, 1.0])], false)),
            event: 0,
            seed: 7,
        }
    }

    /// `effect_generate_part`: a part flagged `draw regardless of distance`
    /// is made every pass; without the flag (no player near) about a quarter
    /// of passes make one (the control).
    #[test]
    fn a_halo2_decal_part_is_made_by_its_flag_or_a_quarter_roll() {
        let made = |always: bool| (0..4000).filter(|&pass| decal(always).roll(pass, [1.0; 2], [1.0, 0.0, 0.0]).is_some()).count();
        assert_eq!(made(true), 4000);
        let quarter = made(false);
        assert!((800..1200).contains(&quarter), "about a quarter: {quarter}");
    }

    /// `sub_69EE10` gives a decal part that names no velocity 0.5 (its
    /// reach); one that names any keeps it (the control). The roll's velocity
    /// runs along the forward, or global down when asked.
    #[test]
    fn a_halo2_decal_part_reaches_half_a_unit_unless_it_says() {
        assert_eq!(decal_part_velocity(0.0, 0.0), [0.5, 0.5]);
        assert_eq!(decal_part_velocity(0.0, 2.0), [0.0, 2.0]);
        let roll = decal(true).roll(0, [1.0; 2], [0.0, 1.0, 0.0]).unwrap();
        assert_eq!(roll.velocity, [0.0, 0.5, 0.0]);
        let down = H2EffectDecal { face_down: true, ..decal(true) }.roll(0, [1.0; 2], [0.0, 1.0, 0.0]).unwrap();
        assert_eq!(down.velocity, [0.0, 0.0, -0.5]);
        let scaled = H2EffectDecal { scales: [SCALES_VELOCITY, 0], ..decal(true) }.roll(0, [0.5, 1.0], [1.0, 0.0, 0.0]).unwrap();
        assert_eq!(scaled.velocity, [0.25, 0.0, 0.0], "A scales its velocity");
        let coned = H2EffectDecal { cone: 0.3, ..decal(true) }.roll(3, [1.0; 2], [1.0, 0.0, 0.0]).unwrap();
        let length = coned.velocity.iter().map(|c| c * c).sum::<f32>().sqrt();
        assert!((length - 0.5).abs() < 1e-5 && coned.velocity[0] >= 0.5 * 0.3f32.cos() - 1e-5, "within the cone: {:?}", coned.velocity);
    }

    /// A looping event makes its decal each pass; a long event makes one by
    /// the same time (the control).
    #[test]
    fn a_halo2_decal_part_is_made_each_pass_of_its_event() {
        let onsets = decal(true).onsets(3.5, 100);
        assert_eq!(onsets.len(), 4, "{onsets:?}");
        assert!(onsets[0].abs() < 1e-6 && (onsets[1] - 1.0).abs() < 1e-3, "{onsets:?}");
        let long = H2EffectDecal { times: Arc::new(EffectTimes::read_nothing()), ..decal(true) };
        assert_eq!(long.onsets(3.5, 100).len(), 1, "a 100 s event begins once by then");
        assert_eq!(decal(true).onsets(100.0, 5).len(), 5, "capped");
    }

    /// `colony_new`: the `colonies` global is off as a level loads, so a
    /// colony part makes nothing; with it on, a part in a cluster would (the
    /// control), and none outside one.
    #[test]
    fn a_halo2_colony_part_makes_nothing_with_the_global_off() {
        assert!(!colony_new_makes(COLONIES_AT_LOAD, true, true));
        assert!(colony_new_makes(true, true, true));
        assert!(!colony_new_makes(true, true, false));
    }
}
