//! Flocks placed as creatures (W4; game-agnostic reading, Halo 3's object
//! path for drawing).
//!
//! What the engine does at BSP activation (Ares `ai/ai_flocks.cpp`; MCC
//! `halo3.dll` `flock_place` `0x1805DE038` read and matching):
//!
//! - `flocks_initialize_for_new_structure_bsp` (`:182`): every `flocks[]`
//!   element whose `bsp` is valid and active and whose `not initially created`
//!   flag is clear is placed.
//! - `flock_place` (`:253`): only when its `boid creature` names a creature
//!   palette entry with a tag AND its `flock definition` names a flock palette
//!   entry with a tag.
//! - `flock_new` (`:769`) starts the flock spewing; `flock_set_spewing(true)`
//!   (`:1312`) picks ONE spew source (`flock_choose_source`, `:793`: by
//!   `weight`, or uniformly when the weights sum to 0) unless `one creature per
//!   source`, where each creature picks an unused source and the used set
//!   resets once all are used.
//! - `flock_update` (`:1350`) creates one creature per production interval
//!   while the count is below `boid count`'s maximum, then stops spewing. A
//!   still view shows that settled flock: the maximum, each boid where
//!   `flock_create_creature` (`:897`) put it, before `boid_update` flies it.
//! - `flock_create_creature`: scale uniform in `scale` when both bounds are
//!   above 0 (else the placement's default 1); x and y uniform in the source's
//!   `±radius` box; z: "on ground" (`creature physics flying` OR the source's
//!   `ground source` flag, as Ares writes the test) drops from `z + radius`
//!   along `2·radius` down to the first hit (no hit: the source's z), else
//!   uniform in `±radius`; facing: the source's yaw, or uniform in `[0, 2π)`
//!   when the stored yaw is exactly 0, about world up (no pitch, no roll).
//!
//! Not the game's (said so): the engine's own random sequence (a seeded
//! generator stands in, so the same seed gives the same flock); every source
//! is taken as active (the engine needs its cluster activated by a player
//! view, `flock_update_activation_status`); the down test uses front faces
//! only (`k_movement_collision_flags` not read); a boid's lighting is the
//! default sample (`object_lighting_traced` needs the level sampling, which
//! the assembly does not keep).
//!
//! The API W7 reuses for Reach (notes-w4.md):
//! 1. [`flock_instances_read`] (the scenario's root `TagStruct`; field names
//!    are the same in Halo 3, ODST, Reach and Halo 4),
//! 2. [`level_flock_creatures`] (level + provider + seed → [`FlockCreature`]s
//!    with world matrices; [`flock_creatures`] is the pure core),
//! 3. a game's object path places them; Halo 3 and ODST use
//!    [`append_flock_creatures`], which appends them to `Halo3LevelObjects`
//!    before `halo3_place_object_meshes`.

use std::collections::HashMap;

use blam_sim::cubemaps::cubemap::ClusterCubemaps;
use blam_sim::geometry::geometry_sampling::Sh9Light;
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::physics::collision_bsp::CollisionTestFlags;
use blam_sim::render::render_objects_static_lighting::euler_basis;
use blam_sim::scenario::scenario_constants::BspMask;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::{TagProvider, TagRef};
use blam_tags::TagStruct;
use blam_tags::math::{RealEulerAngles3d, RealPoint3d, RealVector3d};

use crate::app::model_preview::next::games::halo3::effects::FlockRandom;
use crate::app::model_preview::next::games::halo3::objects::{
    Halo3LevelObject, Halo3LevelObjects, Halo3ObjectLight, casts_lightmap_shadow, cluster_at, frame, halo3_object_definition,
    nearest_cluster_cubemap, ObjectCubemap,
};
use crate::app::model_preview::next::scene::bounds::{BoundingSphere, max_axis_scale, transform_point};
use crate::app::model_preview::next::scene::instance::{FadeRange, PickId};
use crate::app::model_preview::next::scene::object::{FunctionSlot, ModelId, ObjectInstance, ObjectLighting};

/// A flock source (`flock_source_block`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FlockSourceDef {
    pub position: [f32; 3],
    /// `starting yaw, pitch`'s yaw, radians as stored (pitch is not read).
    pub yaw: f32,
    pub radius: f32,
    pub weight: f32,
    /// `source flags` bit 0, `ground source`.
    pub ground: bool,
}

/// A scenario `flocks[]` element, by field name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FlockInstance {
    pub name: String,
    /// Its `flock definition` names a flock palette entry with a tag.
    pub has_definition: bool,
    /// The scenario BSP it belongs to.
    pub bsp: Option<u8>,
    pub not_initially_created: bool,
    pub one_creature_per_source: bool,
    pub sources: Vec<FlockSourceDef>,
    /// `creature palette[boid creature]`.
    pub creature: Option<TagRef>,
    pub boid_count: (i16, i16),
    pub scale: (f32, f32),
}

/// A tag reference field as a [`TagRef`] (the group's name from its tag).
fn tag_ref(s: &TagStruct<'_>, name: &str) -> Option<TagRef> {
    let (group, path) = s.read_tag_ref_with_group(name)?;
    if path.is_empty() {
        return None;
    }
    let group = blam_tags::paths::group_tag_to_extension(group).unwrap_or_default();
    Some(TagRef { group: group.to_owned(), path })
}

fn has_flag(s: &TagStruct<'_>, field: &str, flag: &str) -> bool {
    s.read_flag_names(field).unwrap_or_default().iter().any(|(_, n)| n == flag)
}

/// The palette `name`'s entries, each its reference `field`.
fn palette(scenario: &TagStruct<'_>, name: &str, field: &str) -> Vec<Option<TagRef>> {
    scenario.field(name).and_then(|f| f.as_block()).map(|b| b.iter().map(|e| tag_ref(&e, field)).collect()).unwrap_or_default()
}

/// The scenario's flocks (Halo 3, ODST, Reach and Halo 4 name the fields
/// alike).
pub fn flock_instances_read(scenario: &TagStruct<'_>) -> Vec<FlockInstance> {
    let creatures = palette(scenario, "creature palette", "name");
    let definitions = palette(scenario, "flock palette", "reference");
    let Some(block) = scenario.field("flocks").and_then(|f| f.as_block()) else {
        return Vec::new();
    };
    let entry = |list: &[Option<TagRef>], index: i16| usize::try_from(index).ok().and_then(|i| list.get(i).cloned().flatten());
    block
        .iter()
        .map(|f| {
            let sources = f
                .field("sources")
                .and_then(|s| s.as_block())
                .map(|b| {
                    b.iter()
                        .map(|s| {
                            let p = s.read_vec3("position");
                            FlockSourceDef {
                                position: [p.i, p.j, p.k],
                                yaw: s.read_euler2d("starting yaw, pitch").yaw,
                                radius: s.read_real("radius").unwrap_or(0.0),
                                weight: s.read_real("weight").unwrap_or(0.0),
                                ground: has_flag(&s, "source flags", "ground source"),
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            let count = f.read_short_bounds("boid count");
            let scale = f.read_real_bounds("scale");
            FlockInstance {
                name: f.read_string_id("flock name").unwrap_or_default(),
                has_definition: entry(&definitions, f.read_block_index("flock definition")).is_some(),
                bsp: u8::try_from(f.read_block_index("bsp")).ok(),
                not_initially_created: has_flag(&f, "flags", "not initially created"),
                one_creature_per_source: has_flag(&f, "flags", "one creature per source"),
                sources,
                creature: entry(&creatures, f.read_block_index("boid creature")),
                boid_count: (count.lower, count.upper),
                scale: (scale.lower, scale.upper),
            }
        })
        .collect()
}

/// A boid placed as a creature.
#[derive(Debug, Clone, PartialEq)]
pub struct FlockCreature {
    /// Its flock's index in the scenario's `flocks`.
    pub flock: usize,
    /// The source it was made at.
    pub source: usize,
    pub creature: TagRef,
    pub position: [f32; 3],
    /// Radians about world up.
    pub yaw: f32,
    pub scale: f32,
    /// The creature's world matrix (column major: forward, left, up at its
    /// scale, then its position).
    pub transform: [f32; 12],
}

/// `flock_choose_source` (module doc); `used` is the flock's used-source set.
fn choose_source(flock: &FlockInstance, used: &mut Vec<bool>, random: &mut FlockRandom) -> usize {
    let n = flock.sources.len();
    if flock.one_creature_per_source {
        if used.iter().all(|&u| u) {
            used.iter_mut().for_each(|u| *u = false);
        }
        let free: Vec<usize> = (0..n).filter(|&i| !used[i]).collect();
        let pick = free[((random.unit() * free.len() as f32) as usize).min(free.len() - 1)];
        used[pick] = true;
        return pick;
    }
    let total: f32 = flock.sources.iter().map(|s| s.weight).sum();
    if total > 0.0 {
        let chance = random.between(0.0, total);
        let mut running = 0.0;
        for (i, s) in flock.sources.iter().enumerate() {
            running += s.weight;
            if chance <= running {
                return i;
            }
        }
        n - 1
    } else {
        ((random.unit() * n as f32) as usize).min(n - 1)
    }
}

/// The settled boids of every flock `flock_place` makes on `active` BSPs
/// (module doc). `flying` answers a creature tag's `physics` `flying` flag;
/// `ground` is the down test (`from`, the whole segment) giving the first
/// hit. The same seed gives the same flocks.
pub fn flock_creatures(
    flocks: &[FlockInstance],
    active: BspMask,
    seed: u64,
    flying: &mut dyn FnMut(&TagRef) -> bool,
    ground: &mut dyn FnMut([f32; 3], [f32; 3]) -> Option<[f32; 3]>,
) -> Vec<FlockCreature> {
    let mut out = Vec::new();
    for (index, flock) in flocks.iter().enumerate() {
        let (Some(creature), Some(bsp)) = (&flock.creature, flock.bsp) else { continue };
        if !flock.has_definition || flock.not_initially_created || !active.contains(bsp) || flock.sources.is_empty() {
            continue;
        }
        let count = usize::try_from(flock.boid_count.1).unwrap_or(0);
        let mut random = FlockRandom::new(seed ^ (index as u64).wrapping_mul(0x0100_0000_01B3));
        let mut used = vec![false; flock.sources.len()];
        // Spewing from one source unless one creature per source.
        let spew = (!flock.one_creature_per_source).then(|| choose_source(flock, &mut used, &mut random));
        let flies = flying(creature);
        for _ in 0..count {
            let s = spew.unwrap_or_else(|| choose_source(flock, &mut used, &mut random));
            let source = &flock.sources[s];
            let (lo, hi) = flock.scale;
            let scale = if lo > 0.0 && hi > 0.0 { random.between(lo, hi) } else { 1.0 };
            let r = source.radius;
            let x = source.position[0] + random.between(-r, r);
            let y = source.position[1] + random.between(-r, r);
            let position = if flies || source.ground {
                let from = [x, y, source.position[2] + r];
                ground(from, [0.0, 0.0, -2.0 * r]).unwrap_or([x, y, source.position[2]])
            } else {
                [x, y, source.position[2] + random.between(-r, r)]
            };
            #[allow(clippy::float_cmp)]
            let yaw = if source.yaw == 0.0 { random.between(0.0, std::f32::consts::TAU) } else { source.yaw };
            let rotation = RealEulerAngles3d { yaw, pitch: 0.0, roll: 0.0 };
            out.push(FlockCreature {
                flock: index,
                source: s,
                creature: creature.clone(),
                position,
                yaw,
                scale,
                transform: frame(euler_basis(rotation), position, scale),
            });
        }
    }
    out
}

/// [`flock_creatures`] for a loaded level: the creature tags read through
/// `p` for their `flying` flag, the down test against the level's active
/// collision. Read failures land in `warnings`.
pub fn level_flock_creatures(level: &Level, flocks: &[FlockInstance], p: &mut dyn TagProvider, seed: u64, warnings: &mut Vec<String>) -> Vec<FlockCreature> {
    let mut known: HashMap<TagRef, bool> = HashMap::new();
    let mut flying = |r: &TagRef| -> bool {
        *known.entry(r.clone()).or_insert_with(|| match p.read_tag(&r.group, &r.path) {
            Ok(tag) => {
                let root = tag.root();
                root.field("physics").and_then(|f| f.as_struct()).is_some_and(|s| has_flag(&s, "flags", "flying"))
            }
            Err(error) => {
                warnings.push(format!("flock creature {}: {error}", r.path));
                false
            }
        })
    };
    let mut ground = |from: [f32; 3], v: [f32; 3]| -> Option<[f32; 3]> {
        if v[2] == 0.0 {
            return None;
        }
        let start = RealPoint3d { x: from[0], y: from[1], z: from[2] };
        let vector = RealVector3d { i: v[0], j: v[1], k: v[2] };
        level.collision.test_vector(level.active, start, vector, CollisionTestFlags::front_facing()).map(|hit| hit.point.to_array())
    };
    flock_creatures(flocks, level.active, seed, &mut flying, &mut ground)
}

/// What [`append_flock_creatures`] added.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlockPlacement {
    /// The `Halo3LevelObjects::objects` index of the first boid.
    pub first_object: u32,
    /// Boids appended (those whose creature read).
    pub objects: u32,
    /// Of them, with a model to draw.
    pub drawn: u32,
    pub warnings: Vec<String>,
}

/// Append `creatures` to `objects` as root creature objects, each with its
/// definition's default variant, initial change colours, fade, cluster and
/// cubemap, lit by one shared default sample (module doc), so
/// `halo3_place_object_meshes` places them with the level's own objects.
pub fn append_flock_creatures(
    objects: &mut Halo3LevelObjects,
    creatures: &[FlockCreature],
    level: &Level,
    cubemaps: &[Option<ClusterCubemaps>],
    p: &mut dyn TagProvider,
) -> FlockPlacement {
    let mut out = FlockPlacement { first_object: objects.objects.len() as u32, ..FlockPlacement::default() };
    if creatures.is_empty() {
        return out;
    }
    // Definition and model indices per creature tag, read once each.
    let mut tables: HashMap<TagRef, Option<(u32, Option<u32>)>> = HashMap::new();
    let light = objects.lights.len() as u32;
    objects.lights.push(Halo3ObjectLight::new(Sh9Light::default_sample()));
    for creature in creatures {
        let entry = *tables.entry(creature.creature.clone()).or_insert_with(|| {
            let (mut definition, model) = halo3_object_definition(p, &creature.creature, &mut out.warnings)?;
            let model = model.map(|m| {
                objects.models.push(m);
                (objects.models.len() - 1) as u32
            });
            definition.model = model;
            objects.definitions.push(definition);
            Some(((objects.definitions.len() - 1) as u32, model))
        });
        let Some((definition, model)) = entry else { continue };
        let def = &objects.definitions[definition as usize];
        let variant = def.variants.iter().find(|v| v.name == def.default_variant);
        let regions = model.and_then(|m| objects.models.get(m as usize)).map(|m| m.region_mask(variant)).unwrap_or_default();
        // `object_change_colors` without a placement: each change colour's
        // first initial permutation fitting the default variant, its lower
        // bound.
        let mut change_colors = [[1.0; 3]; 4];
        for (slot, permutations) in change_colors.iter_mut().zip(&def.change_colors) {
            if let Some(fit) = permutations.iter().find(|e| e.variant.is_empty() || e.variant == def.default_variant) {
                *slot = fit.lower;
            }
        }
        let t = creature.transform;
        let sphere = BoundingSphere { center: transform_point(&t, def.bounding_offset), radius: def.bounding_radius * max_axis_scale(&t) };
        let index = objects.objects.len() as u32;
        let mut object = Halo3LevelObject {
            created: u32::MAX,
            placement: u32::MAX,
            kind: ObjectType::Creature,
            definition: Some(definition),
            model,
            name: Some(format!("flock {} boid", creature.flock)),
            variant: def.default_variant.clone(),
            regions,
            change_colors,
            transform: t,
            sphere,
            parent: None,
            root: index,
            bsps: level.active,
            cluster: None,
            device: None,
            light,
            casts_shadow: casts_lightmap_shadow(ObjectType::Creature, def.lightmap_shadow_mode, def.does_not_cast_shadow),
            cubemap: None,
            fade: FadeRange::halo3_object(def.fade.0, def.fade.1),
            instance: None,
        };
        if let Some((bsp, cluster)) = cluster_at(level, sphere.center) {
            object.cluster = Some((bsp, cluster));
            let lists = level.bsps.iter().position(|b| b.index == bsp).and_then(|i| cubemaps.get(i)).and_then(Option::as_ref);
            if let Some((bitmap_index, scenario_cubemap)) = lists.and_then(|l| nearest_cluster_cubemap(l, cluster, sphere.center)) {
                object.cubemap = Some(ObjectCubemap { bsp, cluster, bitmap_index, scenario_cubemap });
            }
        }
        if let Some(model) = model {
            object.instance = Some(objects.instances.len() as u32);
            objects.instances.push(ObjectInstance {
                model: ModelId(model),
                transform: t,
                pose: None,
                regions: object.regions.clone(),
                change_colors,
                functions: FunctionSlot::default(),
                lighting: ObjectLighting::Probe(light),
                attachments: Vec::new(),
                pick: PickId::object(index),
                sphere,
                fade: object.fade,
            });
            out.drawn += 1;
        }
        objects.objects.push(object);
        out.objects += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gull() -> TagRef {
        TagRef { group: "creature".into(), path: "objects\\creatures\\gull".into() }
    }

    fn flock(sources: Vec<FlockSourceDef>) -> FlockInstance {
        FlockInstance {
            name: "gulls".into(),
            has_definition: true,
            bsp: Some(0),
            sources,
            creature: Some(gull()),
            boid_count: (2, 6),
            scale: (0.5, 0.7),
            ..FlockInstance::default()
        }
    }

    fn place(flocks: &[FlockInstance], active: BspMask, seed: u64, flies: bool) -> Vec<FlockCreature> {
        flock_creatures(flocks, active, seed, &mut |_| flies, &mut |_, _| None)
    }

    fn source(position: [f32; 3], yaw: f32, radius: f32, weight: f32) -> FlockSourceDef {
        FlockSourceDef { position, yaw, radius, weight, ground: false }
    }

    /// The maximum count, each inside its source's box, scaled inside the
    /// bounds, facing the stored yaw (radians as stored) about world up; the
    /// same seed the same flock, another seed another.
    #[test]
    fn a_settled_flock_is_its_maximum_inside_the_source_box() {
        let s = source([10.0, 0.0, 5.0], std::f32::consts::FRAC_PI_2, 3.0, 1.0);
        let flocks = vec![flock(vec![s])];
        let boids = place(&flocks, BspMask::single(0), 3, false);
        assert_eq!(boids.len(), 6);
        for b in &boids {
            assert!((0..3).all(|k| (b.position[k] - s.position[k]).abs() <= 3.0 + 1e-4), "{b:?}");
            assert!((0.5..=0.7).contains(&b.scale));
            let f = [b.transform[0], b.transform[1], b.transform[2]];
            assert!(f[0].abs() < 1e-5 && (f[1] - b.scale).abs() < 1e-5 && f[2].abs() < 1e-5, "yaw π/2: forward +y, {f:?}");
        }
        assert_eq!(boids, place(&flocks, BspMask::single(0), 3, false));
        assert_ne!(boids, place(&flocks, BspMask::single(0), 4, false));
    }

    /// `flock_place`'s gates: an inactive BSP, `not initially created`, a
    /// missing flock definition or creature each place nothing (controls of
    /// the placing flock above).
    #[test]
    fn flocks_the_engine_does_not_place_place_nothing() {
        let s = source([0.0; 3], 1.0, 1.0, 1.0);
        let base = flock(vec![s]);
        assert!(!place(std::slice::from_ref(&base), BspMask::single(0), 1, false).is_empty(), "the control places");
        assert!(place(std::slice::from_ref(&base), BspMask::single(1), 1, false).is_empty());
        for f in [
            FlockInstance { not_initially_created: true, ..base.clone() },
            FlockInstance { has_definition: false, ..base.clone() },
            FlockInstance { creature: None, ..base.clone() },
            FlockInstance { sources: Vec::new(), ..base.clone() },
            FlockInstance { boid_count: (0, 0), ..base.clone() },
        ] {
            assert!(place(&[f], BspMask::single(0), 1, false).is_empty());
        }
    }

    /// One spew source for the whole flock (weighted), unless one creature
    /// per source, which uses every source before reusing one.
    #[test]
    fn a_flock_spews_from_one_source_unless_one_per_source() {
        let a = source([0.0; 3], 1.0, 0.0, 1.0);
        let b = source([100.0, 0.0, 0.0], 1.0, 0.0, 1.0);
        let c = source([200.0, 0.0, 0.0], 1.0, 0.0, 0.0);
        let spewing = flock(vec![a, b, c]);
        for seed in 0..8 {
            let boids = place(std::slice::from_ref(&spewing), BspMask::single(0), seed, false);
            assert!(boids.iter().all(|x| x.source == boids[0].source), "one source per flock");
            assert_ne!(boids[0].source, 2, "a weight-0 source is never chosen while others weigh");
        }
        let each = FlockInstance { one_creature_per_source: true, boid_count: (3, 3), ..spewing };
        let mut sources: Vec<usize> = place(&[each], BspMask::single(0), 5, false).iter().map(|x| x.source).collect();
        sources.sort_unstable();
        assert_eq!(sources, vec![0, 1, 2], "each source once before any again");
    }

    /// A stored yaw of exactly 0 means a random facing; an on-ground boid
    /// (flying creature or ground source) drops to the down test's hit.
    #[test]
    fn zero_yaw_is_random_and_ground_boids_drop() {
        let flocks = vec![flock(vec![source([0.0, 0.0, 10.0], 0.0, 2.0, 1.0)])];
        let boids = place(&flocks, BspMask::single(0), 9, false);
        let yaws: Vec<f32> = boids.iter().map(|b| b.yaw).collect();
        assert!(yaws.iter().any(|&y| (y - yaws[0]).abs() > 1e-3), "random facings differ: {yaws:?}");
        let mut asked = Vec::new();
        let dropped = flock_creatures(&flocks, BspMask::single(0), 9, &mut |_| true, &mut |from, v| {
            asked.push((from, v));
            Some([from[0], from[1], 1.0])
        });
        assert!(dropped.iter().all(|b| b.position[2] == 1.0));
        assert!(asked.iter().all(|(from, v)| from[2] == 12.0 && v[2] == -4.0), "from z + radius along 2·radius down");
        // The control: no hit leaves the source's height.
        let missed = flock_creatures(&flocks, BspMask::single(0), 9, &mut |_| true, &mut |_, _| None);
        assert!(missed.iter().all(|b| b.position[2] == 10.0));
    }
}
