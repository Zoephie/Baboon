//! Halo 3's ambient things a static level shows with no script: effect
//! scenery's looping effects, the camera cluster's weather and flocks.
//! Package B-8. Source: 2-h3 §9 (and 9.1), 1-h3 E.4-E.5.
//!
//! None of these draws through the new renderer yet: effects and weather
//! are particle systems, which it does not have, and boids are creatures,
//! which B-7's object path places. So this file resolves what the engine
//! would create, as data a particle renderer (or B-7) consumes:
//!
//! - **Effect scenery** (`efsc`): a plain object whose type procedures are
//!   empty; it draws through its `attachments[]`: an `effect` started looping
//!   at its `marker` (`effect_new_looping`) while `primary scale` is unset
//!   or on; `light`, `lens_flare` and `looping_sound` attachments likewise
//!   (Ares `effects/effect_scenery.cpp`, `effects/effects.cpp:5444`). The
//!   kit's 293 tags: 240 with one `effe`, 22 one `lens`, 16 `effe` + `lsnd`,
//!   2 `effe` + `ligh`; none uses `primary scale`.
//! - **Weather**: `c_atmosphere_fog_interface::change_pvs` (Ares
//!   `sky_atm/atmosphere.cpp:1001-1131`): single-screen, each active
//!   cluster's atmosphere setting with a `Weather effect` gets one
//!   `effect_new_weather` (looping, attached to the camera), one per setting
//!   index however many clusters share it.
//! - **Flocks**: at BSP activation each `flocks[]` element whose `bsp` is
//!   active and whose `not initially created` flag is clear gets a flock,
//!   which spawns its `boid creature` inside a source's radius up to the
//!   `boid count` maximum, one per `production frequency` interval
//!   (G `0x18056C234`, `0x1805DE038`; Ares `ai/ai_flocks.cpp:1350, 897`). A
//!   still view shows the settled flock: the maximum, each boid at a source
//!   chosen by `weight`, a point inside its radius and a scale inside
//!   `scale`, drawn from a generator seeded per flock `[inferred: the
//!   spawn's random draws were not read; the seed makes the picture
//!   repeatable]`. `one creature per source` spawns one per source.

#[cfg(test)]
use std::collections::HashMap;

#[cfg(test)]
use blam_sim::objects::object_placement::ObjectType;
#[cfg(test)]
use blam_sim::scenario::scenario_constants::BspMask;
#[cfg(test)]
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagRef;
#[cfg(test)]
use blam_sim::tag_files::TagProvider;
use blam_tags::TagStruct;
#[cfg(test)]
use blam_tags::math::RealEulerAngles3d;

/// A tag reference field as a [`TagRef`] (the group's name from its tag).
fn tag_ref(s: &TagStruct<'_>, name: &str) -> Option<TagRef> {
    let (group, path) = s.read_tag_ref_with_group(name)?;
    if path.is_empty() {
        return None;
    }
    let group = blam_tags::paths::group_tag_to_extension(group).unwrap_or_default();
    Some(TagRef { group: group.to_owned(), path })
}

// ---------------------------------------------------------------- effect scenery

/// What an attachment of an effect scenery starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg(test)]
pub enum AttachmentKind {
    Effect,
    Light,
    LensFlare,
    LoopingSound,
    Other,
}

#[cfg(test)]
impl AttachmentKind {
    #[cfg(test)]
    fn of(group: &str) -> Self {
        match group {
            "effect" => Self::Effect,
            "light" => Self::Light,
            "lens_flare" => Self::LensFlare,
            "sound_looping" => Self::LoopingSound,
            _ => Self::Other,
        }
    }
}

/// One attachment an effect scenery object starts at load.
#[derive(Debug, Clone, PartialEq)]
#[cfg(test)]
pub struct SceneryAttachment {
    /// The object's index in `Level::objects`.
    pub object: u32,
    pub kind: AttachmentKind,
    pub tag: TagRef,
    /// The marker it is attached at (empty: the object's origin).
    pub marker: String,
    /// The object's placement.
    pub position: [f32; 3],
    pub rotation: RealEulerAngles3d,
    pub scale: f32,
}

/// Effect scenery's attachments, and what could not be read.
#[derive(Debug, Clone, Default)]
#[cfg(test)]
pub struct EffectScenery {
    pub attachments: Vec<SceneryAttachment>,
    pub warnings: Vec<String>,
}

#[cfg(test)]
impl EffectScenery {
    /// How many attachments of `kind`.
    #[cfg(test)]
    pub fn count(&self, kind: AttachmentKind) -> usize {
        self.attachments.iter().filter(|a| a.kind == kind).count()
    }
}

/// An object definition's `attachments[]`: kind, tag and marker.
#[cfg(test)]
pub fn object_attachments(root: &TagStruct<'_>) -> Vec<(AttachmentKind, TagRef, String)> {
    let Some(block) = root.field("attachments").and_then(|f| f.as_block()) else {
        return Vec::new();
    };
    block
        .iter()
        .filter_map(|a| {
            let tag = tag_ref(&a, "type")?;
            let marker = a.read_string_id("marker").unwrap_or_default();
            Some((AttachmentKind::of(&tag.group), tag, marker))
        })
        .collect()
}

/// The attachments every created effect scenery object starts (each
/// definition read once).
#[cfg(test)]
pub fn effect_scenery(level: &Level, p: &mut dyn TagProvider) -> EffectScenery {
    let mut out = EffectScenery::default();
    let mut definitions: HashMap<String, Vec<(AttachmentKind, TagRef, String)>> = HashMap::new();
    for (index, object) in level.objects.iter().enumerate() {
        let Some(placement) = level.scenario.placements.get(object.placement as usize) else { continue };
        if placement.kind != ObjectType::EffectScenery {
            continue;
        }
        let Some(definition) = &placement.definition else { continue };
        let key = definition.path.to_ascii_lowercase();
        if !definitions.contains_key(&key) {
            let attachments = match p.read_tag(&definition.group, &definition.path) {
                // The block is the object struct's (`scenery → object`), not the root's.
                Ok(tag) => blam_sim::geometry::geometry_sampling::object_struct(tag.root(), 0).map(|object| object_attachments(&object)).unwrap_or_default(),
                Err(error) => {
                    out.warnings.push(format!("effect scenery {}: {error:?}", definition.path));
                    Vec::new()
                }
            };
            definitions.insert(key.clone(), attachments);
        }
        for (kind, tag, marker) in &definitions[&key] {
            out.attachments.push(SceneryAttachment {
                object: index as u32,
                kind: *kind,
                tag: tag.clone(),
                marker: marker.clone(),
                position: [placement.position.x, placement.position.y, placement.position.z],
                rotation: placement.rotation,
                scale: placement.scale_or_one(),
            });
        }
    }
    out
}

// ---------------------------------------------------------------- weather

/// Each `atmosphere settings` element's `Weather effect`, by setting index.
pub fn skya_weather_effects(skya: &TagStruct<'_>) -> Vec<Option<TagRef>> {
    skya.field("atmosphere settings")
        .and_then(|f| f.as_block())
        .map(|b| b.iter().map(|s| tag_ref(&s, "Weather effect")).collect())
        .unwrap_or_default()
}

/// One weather effect: started at the camera for an active setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeatherEffect {
    pub setting: u16,
    pub effect: TagRef,
}

/// The weather `change_pvs` creates: for the active clusters' settings
/// (`active`, each cluster's setting where it has one, E-H's
/// `atmosphere_settings`), one effect per distinct setting that has one, in
/// the order first met.
pub fn weather_effects(effects: &[Option<TagRef>], active: impl IntoIterator<Item = Option<u16>>) -> Vec<WeatherEffect> {
    let mut out: Vec<WeatherEffect> = Vec::new();
    for setting in active.into_iter().flatten() {
        if out.iter().any(|w| w.setting == setting) {
            continue;
        }
        if let Some(Some(effect)) = effects.get(usize::from(setting)) {
            out.push(WeatherEffect { setting, effect: effect.clone() });
        }
    }
    out
}

// ---------------------------------------------------------------- flocks

/// A flock source (`flock_source_block`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[cfg(test)]
pub struct FlockSource {
    pub position: [f32; 3],
    /// `starting yaw, pitch`, degrees.
    pub yaw_pitch: [f32; 2],
    pub radius: f32,
    pub weight: f32,
}

/// A scenario `flocks[]` element, by field name.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg(test)]
pub struct Flock {
    pub name: String,
    /// The scenario BSP it belongs to.
    pub bsp: Option<u16>,
    pub not_initially_created: bool,
    pub one_creature_per_source: bool,
    pub sources: Vec<FlockSource>,
    /// `creature palette[boid creature]`.
    pub creature: Option<TagRef>,
    pub boid_count: (i16, i16),
    pub scale: (f32, f32),
}

/// The scenario's flocks.
#[cfg(test)]
pub fn flocks_read(scenario: &TagStruct<'_>) -> Vec<Flock> {
    let creatures: Vec<Option<TagRef>> = scenario
        .field("creature palette")
        .and_then(|f| f.as_block())
        .map(|b| b.iter().map(|e| tag_ref(&e, "name")).collect())
        .unwrap_or_default();
    let Some(block) = scenario.field("flocks").and_then(|f| f.as_block()) else {
        return Vec::new();
    };
    block
        .iter()
        .map(|f| {
            let flags: Vec<String> = f.read_flag_names("flags").unwrap_or_default().into_iter().map(|(_, n)| n).collect();
            let has = |name: &str| flags.iter().any(|n| n == name);
            let sources = f
                .field("sources")
                .and_then(|s| s.as_block())
                .map(|b| {
                    b.iter()
                        .map(|s| {
                            let p = s.read_vec3("position");
                            let angles = s.read_euler2d("starting yaw, pitch");
                            FlockSource {
                                position: [p.i, p.j, p.k],
                                yaw_pitch: [angles.yaw, angles.pitch],
                                radius: s.read_real("radius").unwrap_or(0.0),
                                weight: s.read_real("weight").unwrap_or(0.0),
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            let creature = usize::try_from(f.read_block_index("boid creature")).ok().and_then(|i| creatures.get(i).cloned().flatten());
            let bsp = u16::try_from(f.read_block_index("bsp")).ok();
            let count = f.read_short_bounds("boid count");
            let scale = f.read_real_bounds("scale");
            Flock {
                name: f.read_string_id("flock name").unwrap_or_default(),
                bsp,
                not_initially_created: has("not initially created"),
                one_creature_per_source: has("one creature per source"),
                sources,
                creature,
                boid_count: (count.lower, count.upper),
                scale: (scale.lower, scale.upper),
            }
        })
        .collect()
}

/// A boid to place (as a creature object, B-7's path).
#[derive(Debug, Clone, PartialEq)]
#[cfg(test)]
pub struct BoidSpawn {
    /// Its flock's index in the scenario's `flocks`.
    pub flock: usize,
    pub creature: TagRef,
    pub position: [f32; 3],
    /// Radians.
    pub yaw: f32,
    pub pitch: f32,
    pub scale: f32,
}

/// xorshift64*: the flocks' generator.
#[derive(Debug, Clone)]
pub struct FlockRandom(u64);

impl FlockRandom {
    pub fn new(seed: u64) -> Self {
        // SplitMix the seed so neighbouring seeds start apart; never zero.
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        Self((z ^ (z >> 31)) | 1)
    }

    /// Uniform in `[0, 1)`.
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let bits = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40;
        bits as f32 / (1u64 << 24) as f32
    }

    /// Uniform in `[lo, hi]` (either order).
    pub fn between(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

/// The settled boids of every flock created on `active` BSPs (module doc),
/// seeded by `seed` and the flock's index.
#[cfg(test)]
pub fn flock_boids(flocks: &[Flock], active: BspMask, seed: u64) -> Vec<BoidSpawn> {
    let mut out = Vec::new();
    for (index, flock) in flocks.iter().enumerate() {
        let (Some(creature), Some(bsp)) = (&flock.creature, flock.bsp) else { continue };
        let Ok(bsp) = u8::try_from(bsp) else { continue };
        if flock.not_initially_created || !active.contains(bsp) || flock.sources.is_empty() {
            continue;
        }
        let total: f32 = flock.sources.iter().map(|s| s.weight.max(0.0)).sum();
        let count = if flock.one_creature_per_source {
            flock.sources.len()
        } else {
            usize::try_from(flock.boid_count.1.max(flock.boid_count.0)).unwrap_or(0)
        };
        let mut random = FlockRandom::new(seed ^ (index as u64).wrapping_mul(0x0100_0000_01B3));
        for boid in 0..count {
            let source = if flock.one_creature_per_source {
                &flock.sources[boid]
            } else if total > 0.0 {
                let mut pick = random.unit() * total;
                flock.sources.iter().find(|s| {
                    pick -= s.weight.max(0.0);
                    pick < 0.0
                }).unwrap_or(&flock.sources[flock.sources.len() - 1])
            } else {
                &flock.sources[(random.unit() * flock.sources.len() as f32) as usize % flock.sources.len()]
            };
            // A point inside the source's sphere: a direction and a cube-root radius.
            let z = random.between(-1.0, 1.0);
            let angle = random.unit() * std::f32::consts::TAU;
            let r = source.radius.max(0.0) * random.unit().cbrt();
            let planar = (1.0 - z * z).max(0.0).sqrt();
            let position = [
                source.position[0] + r * planar * angle.cos(),
                source.position[1] + r * planar * angle.sin(),
                source.position[2] + r * z,
            ];
            let (lo, hi) = flock.scale;
            let scale = if lo <= 0.0 && hi <= 0.0 { 1.0 } else { random.between(lo, hi.max(lo)) };
            out.push(BoidSpawn {
                flock: index,
                creature: creature.clone(),
                position,
                yaw: source.yaw_pitch[0].to_radians(),
                pitch: source.yaw_pitch[1].to_radians(),
                scale,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(path: &str) -> TagRef {
        TagRef { group: "effect".into(), path: path.into() }
    }

    #[test]
    fn weather_is_one_effect_per_active_setting() {
        let effects = vec![Some(tag("rain")), None, Some(tag("snow"))];
        let active = [Some(2), None, Some(0), Some(2), Some(1), Some(0), Some(7)];
        let weather = weather_effects(&effects, active);
        assert_eq!(weather, vec![WeatherEffect { setting: 2, effect: tag("snow") }, WeatherEffect { setting: 0, effect: tag("rain") }]);
        assert!(weather_effects(&effects, [Some(1), None]).is_empty(), "a setting without an effect starts none");
    }

    fn flock(bsp: u16, sources: Vec<FlockSource>) -> Flock {
        Flock {
            name: "gulls".into(),
            bsp: Some(bsp),
            sources,
            creature: Some(TagRef { group: "creature".into(), path: "objects\\creatures\\gull".into() }),
            boid_count: (4, 20),
            scale: (0.8, 1.2),
            ..Flock::default()
        }
    }

    /// Boids: the maximum count, inside their source's radius, scaled inside
    /// the bounds, all from the weighted sources (a zero-weight source gets
    /// none), the same for the same seed and different for another; flocks
    /// on inactive BSPs, or not initially created, spawn none.
    #[test]
    fn boids_settle_inside_their_sources_repeatably() {
        let near = FlockSource { position: [10.0, 0.0, 5.0], yaw_pitch: [90.0, 0.0], radius: 3.0, weight: 1.0 };
        let never = FlockSource { position: [500.0, 0.0, 0.0], yaw_pitch: [0.0, 0.0], radius: 1.0, weight: 0.0 };
        let flocks = vec![
            flock(0, vec![near, never]),
            flock(1, vec![near]),
            Flock { not_initially_created: true, ..flock(0, vec![near]) },
        ];
        let active = BspMask::single(0);
        let boids = flock_boids(&flocks, active, 7);
        assert_eq!(boids.len(), 20, "only the first flock: the second is on an inactive BSP, the third not created");
        for boid in &boids {
            let d: f32 = (0..3).map(|k| (boid.position[k] - near.position[k]).powi(2)).sum::<f32>().sqrt();
            assert!(d <= 3.0 + 1e-4, "{boid:?}");
            assert!((0.8..=1.2).contains(&boid.scale));
            assert!((boid.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        }
        assert_eq!(boids, flock_boids(&flocks, active, 7), "the same seed, the same flock");
        assert_ne!(boids, flock_boids(&flocks, active, 8), "another seed, another flock");
        let spread: f32 = boids.iter().map(|b| (b.position[0] - 10.0).abs()).fold(0.0, f32::max);
        assert!(spread > 0.5, "boids are spread inside the radius, not stacked");
        let one = Flock { one_creature_per_source: true, ..flock(0, vec![near, never]) };
        assert_eq!(flock_boids(&[one], active, 1).len(), 2, "one creature per source");
    }

    #[test]
    fn the_generator_is_uniform_enough() {
        let mut random = FlockRandom::new(3);
        let values: Vec<f32> = (0..10_000).map(|_| random.unit()).collect();
        assert!(values.iter().all(|v| (0.0..1.0).contains(v)));
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        assert!((mean - 0.5).abs() < 0.02, "{mean}");
        let low = values.iter().filter(|&&v| v < 0.1).count();
        assert!((800..1200).contains(&low), "{low}");
    }

    /// Guardian's effect scenery (2-h3 §9: 769 placements in 36 kit
    /// scenarios) and its flocks (6) read: every effect attachment names an
    /// effect, and the counts print.
    #[test]
    fn guardian_effect_scenery_and_flocks_read() {
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/guardian/guardian.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let scenario = "levels\\multi\\guardian\\guardian".to_owned();
        let request = LevelRequest { tags_root: tags.clone(), kit_root: None, game: GameId::Halo3, definitions_root: definitions.clone(), scenario: scenario.clone(), document: None, selection: None };
        let loaded = load_level(request).expect("guardian loads");
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let scenery = effect_scenery(&loaded.level, &mut provider);
        let tag = provider.read_tag("scenario", &scenario).expect("the scenario reads");
        let flocks = flocks_read(&tag.root());
        let boids = flock_boids(&flocks, loaded.level.active, 1);
        println!(
            "guardian: {} effect scenery attachments ({} effects, {} lights, {} lens flares, {} sounds), {} flocks, {} boids, {} warnings",
            scenery.attachments.len(),
            scenery.count(AttachmentKind::Effect),
            scenery.count(AttachmentKind::Light),
            scenery.count(AttachmentKind::LensFlare),
            scenery.count(AttachmentKind::LoopingSound),
            flocks.len(),
            boids.len(),
            scenery.warnings.len()
        );
        assert!(scenery.warnings.is_empty(), "{:?}", scenery.warnings);
        // Each attachment names a created effect scenery object; a placement
        // of another type would mean the object index was taken as the
        // placement index.
        let kind_of = |object: u32| {
            let placement = loaded.level.objects[object as usize].placement as usize;
            loaded.level.scenario.placements[placement].kind
        };
        assert!(scenery.attachments.iter().all(|a| kind_of(a.object) == ObjectType::EffectScenery));
        assert!(boids.iter().all(|b| b.creature.group == "creature"), "boid creatures come from the creature palette");
    }
}
