//! Placed objects' collision for particles (H2-FX-AUDIT; shared with the
//! Halo 3 and Reach effect audits, which consume it).
//!
//! `collision_test_vector` with object bits tests the objects the ray
//! passes (Halo 2 halo2_tag_test 0x503440 → `sub_504E50`: an object of type
//! `t` is tested when the flags hold bit `t + 4`, its collision model's BSPs
//! at its nodes). A level's static collision holds the structure and its
//! instanced geometry only, so this provider places each created object's
//! collision model once, at rest:
//!
//! - **Which objects.** `Level::objects` whose placement runs at rest
//!   ([`runs_at_rest`](super::scenery::runs_at_rest)), whose definition's
//!   `model` names a `collision model`.
//! - **Which BSPs.** Each collision region's permutation the object draws at
//!   rest: the one its model variant names for that region (the placement's
//!   variant, else the definition's default variant), else `default`, else
//!   the region's first. Each permutation's `bsps[]` at its `node index`.
//! - **Where.** A BSP's node at the render model's rest pose (its `default
//!   translation` and `default rotation`, chained through `parent node`),
//!   matched to the collision model's node by name (else by index), times
//!   the placement's transform ([`placement_transform_of`]). No physics and
//!   no animation: the object stands as placed.
//! - **The test.** A segment `p + t·v` (`t` in `[0, 1]`, the world) against
//!   each placed BSP whose world box it meets, in the BSP's space, through
//!   blam-sim's `CollisionBspModel::test_vector` (the walk `LevelCollision`
//!   and the decals use) with front faces and `invisible` skipped; the
//!   nearest hit, its normal carried back to the world.
//!
//! Not done (named): objects attached to a parent's marker stand at their
//! own placement; breakable surfaces are all intact; a model's `bsp_physics`
//! and Havok shapes are not read (the BSP is what `collision_test_vector`
//! walks).

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::objects::object_placement::ObjectType;
use blam_sim::physics::collision_bsp::{CollisionBspModel, CollisionTestFlags, read_collision_bsp};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_tags::math::{RealPoint3d, RealVector3d};
use blam_tags::{TagFile, TagStruct};

use super::scenery::{object_group_tag, placement_transform_of, runs_at_rest};
use super::systems::affine_inverse;
use crate::app::model_preview::common::fields::elements;
use crate::app::model_preview::next::scene::bounds::{normalize, transform_point, transform_vector};
use crate::core::game::GameId;
use crate::core::source::TagSource;

/// Which object types a test meets: a bit per [`ObjectType`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ObjectKinds(pub u32);

impl ObjectKinds {
    pub const NONE: Self = Self(0);
    pub const BIPEDS: Self = Self::of(ObjectType::Biped);
    pub const VEHICLES: Self = Self::of(ObjectType::Vehicle);
    pub const SCENERY: Self = Self::of(ObjectType::Scenery);
    pub const MACHINES: Self = Self::of(ObjectType::Machine);
    pub const CONTROLS: Self = Self::of(ObjectType::Control);
    pub const CRATES: Self = Self::of(ObjectType::Crate);

    /// The bit of `kind`.
    pub const fn of(kind: ObjectType) -> Self {
        Self(1 << kind as u32)
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, kind: ObjectType) -> bool {
        self.0 & Self::of(kind).0 != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// Where a segment met a placed object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObjectHit {
    /// Along the segment: `point = p + t·v`.
    pub t: f32,
    pub point: [f32; 3],
    /// The surface's normal in the world, facing the segment.
    pub normal: [f32; 3],
    /// The object's `Level::objects` index.
    pub object: u32,
}

/// What a level's particles meet among its objects (module doc).
pub trait ObjectColliders: Send + Sync + std::fmt::Debug {
    /// The nearest hit of `p + t·v` (`t` in `[0, 1]`, the world) on objects
    /// of `kinds`.
    fn test_vector(&self, p: [f32; 3], v: [f32; 3], kinds: ObjectKinds) -> Option<ObjectHit>;
}

/// One collision BSP of one object, placed.
#[derive(Debug)]
struct PlacedBsp {
    object: u32,
    kind: ObjectType,
    bsp: Arc<CollisionBspModel>,
    to_world: [f32; 12],
    from_world: [f32; 12],
    /// Its world box, for the broad test.
    min: [f32; 3],
    max: [f32; 3],
}

/// The level's placed objects' collision (module doc).
#[derive(Debug, Default)]
pub struct ObjectCollision {
    placed: Vec<PlacedBsp>,
    /// What did not load, and why.
    pub notes: Vec<String>,
}

/// A definition's collision, read once: each region's permutations, each
/// `(permutation name, [(node, bsp)])`, and its node's rest matrix.
#[derive(Debug, Default)]
struct DefinitionCollision {
    regions: Vec<(String, Vec<(String, Vec<(usize, Arc<CollisionBspModel>)>)>)>,
    /// The rest matrix of each collision node.
    nodes: Vec<[f32; 12]>,
    /// The model's variants: region name to permutation name, by variant.
    variants: Vec<(String, HashMap<String, String>)>,
    default_variant: String,
}

impl ObjectCollision {
    /// Every created object of `level` (module doc), read through `source`.
    pub fn build(level: &Level, source: &TagSource, game: GameId) -> Self {
        let mut out = Self::default();
        let mut known: HashMap<String, Option<Arc<DefinitionCollision>>> = HashMap::new();
        for (index, object) in level.objects.iter().enumerate() {
            let Some(placement) = level.scenario.placements.get(object.placement as usize) else { continue };
            if !runs_at_rest(game, placement) {
                continue;
            }
            let Some(definition) = placement.definition.as_ref().filter(|d| !d.path.is_empty()) else { continue };
            let key = format!("{}.{}", definition.path.to_ascii_lowercase(), definition.group);
            let read = known
                .entry(key)
                .or_insert_with(|| match read_definition(source, game, &definition.path, &definition.group) {
                    Ok(read) => read.map(Arc::new),
                    Err(why) => {
                        out.notes.push(format!("{}: {why}", definition.path));
                        None
                    }
                })
                .clone();
            let Some(read) = read else { continue };
            let placement_matrix = placement_transform_of(game, placement);
            let variant = placement.variant.as_deref().filter(|v| !v.is_empty()).unwrap_or(read.default_variant.as_str());
            let names = read.variants.iter().find(|(name, _)| name.eq_ignore_ascii_case(variant)).map(|(_, regions)| regions);
            for (region, permutations) in &read.regions {
                let wanted = names.and_then(|names| names.get(&region.to_ascii_lowercase()));
                let chosen = wanted
                    .and_then(|name| permutations.iter().find(|(p, _)| p.eq_ignore_ascii_case(name)))
                    .or_else(|| permutations.iter().find(|(p, _)| p.eq_ignore_ascii_case("default")))
                    .or_else(|| permutations.first());
                let Some((_, bsps)) = chosen else { continue };
                for (node, bsp) in bsps {
                    let node_matrix = read.nodes.get(*node).copied().unwrap_or(IDENTITY);
                    let to_world = compose(&placement_matrix, &node_matrix);
                    let (min, max) = world_box(bsp, &to_world);
                    out.placed.push(PlacedBsp { object: index as u32, kind: placement.kind, bsp: Arc::clone(bsp), to_world, from_world: affine_inverse(&to_world), min, max });
                }
            }
        }
        out
    }

    /// The BSPs placed.
    pub fn len(&self) -> usize {
        self.placed.len()
    }

    pub fn is_empty(&self) -> bool {
        self.placed.is_empty()
    }
}

impl ObjectColliders for ObjectCollision {
    fn test_vector(&self, p: [f32; 3], v: [f32; 3], kinds: ObjectKinds) -> Option<ObjectHit> {
        let end: [f32; 3] = std::array::from_fn(|k| p[k] + v[k]);
        let flags = CollisionTestFlags::new(CollisionTestFlags::FRONT_FACING | CollisionTestFlags::IGNORE_INVISIBLE);
        let mut best: Option<ObjectHit> = None;
        for placed in self.placed.iter().filter(|placed| kinds.contains(placed.kind)) {
            let outside = (0..3).any(|k| p[k].max(end[k]) < placed.min[k] || p[k].min(end[k]) > placed.max[k]);
            if outside {
                continue;
            }
            let start = transform_point(&placed.from_world, p);
            let along = transform_vector(&placed.from_world, v);
            let reach = best.map_or(1.0, |b| b.t);
            let Some(hit) = placed.bsp.test_vector(
                RealPoint3d { x: start[0], y: start[1], z: start[2] },
                RealVector3d { i: along[0], j: along[1], k: along[2] },
                reach,
                flags,
            ) else {
                continue;
            };
            if hit.t > reach {
                continue;
            }
            let normal = placed.bsp.hit_normal(&hit);
            best = Some(ObjectHit {
                t: hit.t,
                point: transform_point(&placed.to_world, [hit.point.x, hit.point.y, hit.point.z]),
                normal: normalize(transform_vector(&placed.to_world, [normal.i, normal.j, normal.k])),
                object: placed.object,
            });
        }
        best
    }
}

const IDENTITY: [f32; 12] = crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM;

/// `a · b` for column-major affine matrices (axes, then the translation).
fn compose(a: &[f32; 12], b: &[f32; 12]) -> [f32; 12] {
    let column = |c: usize| transform_vector(a, [b[c * 3], b[c * 3 + 1], b[c * 3 + 2]]);
    let [x, y, z] = [column(0), column(1), column(2)];
    let t = transform_point(a, [b[9], b[10], b[11]]);
    [x[0], x[1], x[2], y[0], y[1], y[2], z[0], z[1], z[2], t[0], t[1], t[2]]
}

/// A BSP's vertices' box in the world.
fn world_box(bsp: &CollisionBspModel, to_world: &[f32; 12]) -> ([f32; 3], [f32; 3]) {
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for v in &bsp.vertices {
        let w = transform_point(to_world, [v.x, v.y, v.z]);
        for k in 0..3 {
            min[k] = min[k].min(w[k]);
            max[k] = max[k].max(w[k]);
        }
    }
    (min, max)
}

/// The rotation and translation of a node's `default rotation` (`i, j, k,
/// w`) and `default translation`, as a column-major affine matrix.
fn node_local(rotation: [f32; 4], translation: [f32; 3]) -> [f32; 12] {
    let [x, y, z, w] = rotation;
    let length = (x * x + y * y + z * z + w * w).sqrt();
    let [x, y, z, w] = if length > 0.0 { [x / length, y / length, z / length, w / length] } else { [0.0, 0.0, 0.0, 1.0] };
    [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y + z * w),
        2.0 * (x * z - y * w),
        2.0 * (x * y - z * w),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z + x * w),
        2.0 * (x * z + y * w),
        2.0 * (y * z - x * w),
        1.0 - 2.0 * (x * x + y * y),
        translation[0],
        translation[1],
        translation[2],
    ]
}

/// The render model's nodes at rest, by name: each node's model-space
/// matrix, parents first.
fn rest_nodes(render: &TagFile) -> Vec<(String, [f32; 12])> {
    let nodes = elements(render.root(), "nodes");
    let mut out: Vec<(String, [f32; 12])> = Vec::with_capacity(nodes.len());
    for node in &nodes {
        let q = node.read_quat("default rotation");
        let t = node.read_point3d("default translation");
        let local = node_local([q.i, q.j, q.k, q.w], [t.x, t.y, t.z]);
        let parent = usize::try_from(node.read_block_index("parent node")).ok().and_then(|p| out.get(p)).map(|(_, m)| *m);
        let matrix = parent.map_or(local, |parent| compose(&parent, &local));
        out.push((node.read_string_id("name").unwrap_or_default(), matrix));
    }
    out
}

/// A collision permutation's BSPs: each `bsps[]` element's `node index` and
/// its BSP (a nested `bsp` struct, or the element itself).
fn permutation_bsps(permutation: TagStruct<'_>) -> Vec<(usize, Arc<CollisionBspModel>)> {
    let mut out = Vec::new();
    for (block, large) in [("bsps", false), ("large bsps", true)] {
        for element in elements(permutation, block) {
            let node = usize::try_from(element.read_int_any("node index").unwrap_or(0)).unwrap_or(0);
            let bsp = element.field("bsp").and_then(|f| f.as_struct()).unwrap_or(element);
            if let Ok(model) = read_collision_bsp(bsp, large) {
                out.push((node, Arc::new(model)));
            }
        }
    }
    out
}

/// What a definition at `path` of `group` brings: none without a collision
/// model.
fn read_definition(source: &TagSource, game: GameId, path: &str, group: &str) -> Result<Option<DefinitionCollision>, String> {
    let group_tag = object_group_tag(group).ok_or_else(|| format!("`{group}` is not an object group"))?;
    let load = |path: &str, group: &str, tag: [u8; 4]| crate::app::export::load_referenced_tag_from_source(source, path, group, tag).map_err(|e| e.to_string());
    let object = load(path, group, group_tag)?;
    let Some(model_path) = crate::app::editor::object_reference(&object, "model").filter(|p| !p.is_empty()) else { return Ok(None) };
    let model = load(&model_path, "model", *b"hlmt")?;
    let Some(collision_path) = model.root().read_tag_ref_path("collision model").filter(|p| !p.is_empty()) else { return Ok(None) };
    let collision = load(&collision_path, "collision_model", *b"coll")?;
    let render = model.root().read_tag_ref_path("render model").filter(|p| !p.is_empty()).and_then(|p| load(&p, "render_model", *b"mode").ok());
    let rest = render.as_ref().map(rest_nodes).unwrap_or_default();
    let nodes: Vec<[f32; 12]> = elements(collision.root(), "nodes")
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let name = node.read_string_id("name").unwrap_or_default();
            rest.iter().find(|(n, _)| !name.is_empty() && n.eq_ignore_ascii_case(&name)).or_else(|| rest.get(index)).map_or(IDENTITY, |(_, m)| *m)
        })
        .collect();
    let regions = elements(collision.root(), "regions")
        .iter()
        .map(|region| {
            let permutations = elements(*region, "permutations").iter().map(|p| (p.read_string_id("name").unwrap_or_default(), permutation_bsps(*p))).collect();
            (region.read_string_id("name").unwrap_or_default(), permutations)
        })
        .collect();
    let variants = elements(model.root(), "variants")
        .iter()
        .map(|variant| {
            let regions = elements(*variant, "regions")
                .iter()
                .filter_map(|region| {
                    let name = region.read_string_id("region name")?.to_ascii_lowercase();
                    let permutation = elements(*region, "permutations").first()?.read_string_id("permutation name")?;
                    Some((name, permutation))
                })
                .collect();
            (variant.read_string_id("name").unwrap_or_default(), regions)
        })
        .collect();
    let _ = game;
    Ok(Some(DefinitionCollision { regions, nodes, variants, default_variant: crate::app::editor::object_default_variant(&object).unwrap_or_default() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A node turned a quarter about z carries x to y; composed with a
    /// translation it moves after turning (control: the identity leaves a
    /// point).
    #[test]
    fn node_matrices_turn_then_move() {
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let quarter = node_local([0.0, 0.0, s, s], [0.0; 3]);
        let p = transform_point(&quarter, [1.0, 0.0, 0.0]);
        assert!((p[0]).abs() < 1e-6 && (p[1] - 1.0).abs() < 1e-6);
        let moved = compose(&node_local([0.0, 0.0, 0.0, 1.0], [5.0, 0.0, 0.0]), &quarter);
        let q = transform_point(&moved, [1.0, 0.0, 0.0]);
        assert!((q[0] - 5.0).abs() < 1e-6 && (q[1] - 1.0).abs() < 1e-6);
        assert_eq!(transform_point(&IDENTITY, [1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]);
    }

    /// The kinds hold their types' bits (control: a vehicle is no scenery).
    #[test]
    fn kinds_hold_their_types() {
        let static_things = ObjectKinds::SCENERY.union(ObjectKinds::CRATES);
        assert!(static_things.contains(ObjectType::Scenery) && static_things.contains(ObjectType::Crate));
        assert!(!static_things.contains(ObjectType::Vehicle));
        assert!(ObjectKinds::NONE.is_empty());
    }

    /// With `BLAM_TEST_H2EK`: 03a's crates placed at load stand in the
    /// provider, and a segment dropped onto one from two units above its
    /// origin meets it, between the start and the origin, facing up-ish.
    /// Controls: the same segment asking for vehicles only meets nothing, and
    /// a segment beside every object (far above the level) meets nothing.
    #[test]
    fn halo2_crates_meet_a_dropped_segment() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let scenario = "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa";
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo2, &definitions);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).expect("03a loads");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo2);
        let collision = ObjectCollision::build(&level, &source, GameId::Halo2);
        println!("03a: {} object BSPs placed; notes {:?}", collision.len(), collision.notes.iter().take(5).collect::<Vec<_>>());
        assert!(!collision.is_empty(), "03a's objects bring collision");
        let crates: Vec<[f32; 3]> = level
            .objects
            .iter()
            .filter_map(|o| level.scenario.placements.get(o.placement as usize))
            .filter(|p| p.kind == ObjectType::Crate && !p.flags.not_automatically)
            .map(|p| [p.position.x, p.position.y, p.position.z])
            .collect();
        assert!(!crates.is_empty(), "03a places crates at load");
        let mut met = 0;
        for at in &crates {
            let start = [at[0], at[1], at[2] + 2.0];
            if let Some(hit) = collision.test_vector(start, [0.0, 0.0, -2.5], ObjectKinds::CRATES) {
                assert!(hit.point[2] < start[2] && hit.point[2] > at[2] - 0.6, "{hit:?} from {start:?}");
                assert!(hit.normal[2] > 0.0, "the top faces up: {hit:?}");
                assert!(collision.test_vector(start, [0.0, 0.0, -2.5], ObjectKinds::VEHICLES).is_none_or(|v| v.object != hit.object), "control: not a vehicle");
                met += 1;
            }
        }
        println!("{met} of {} crates met from above", crates.len());
        assert!(met * 2 >= crates.len(), "most crates are met from above ({met} of {})", crates.len());
        assert!(collision.test_vector([0.0, 0.0, 5000.0], [1.0, 0.0, 0.0], ObjectKinds(u32::MAX)).is_none(), "control: nothing far above");
    }
}
