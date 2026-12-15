//! Halo 3's placed objects in a level: every object Sapien creates
//! (`Level::objects`, E-A), turned into what the renderer draws. Owned by
//! B-7.
//!
//! For each created object (2-h3-placed §1.5, `object_placement_create`'s
//! field application, H3 G `0x18037867C`):
//!
//! - its world matrix from the placement's yaw, pitch and roll (G
//!   `0x1800A1540` → `0x18011FCE8`, `euler_basis`) and `scale > 0 ? scale :
//!   1`; a child is attached to its parent's marker
//!   (`object_attach_to_marker`, G `0x180343FF8`);
//! - its variant (`variant name`, else the definition's `default model
//!   variant`, Ares `objects.cpp:3804`), resolved through the model's variant
//!   inheritance to a permutation per render-model region;
//! - its change colours (the placement's, else the definition's initial
//!   permutations);
//! - devices at rest: the position and power their groups give (§12);
//! - its lighting: E-H's `Sh9Light`, a child taking its ultimate parent's
//!   (`object_update_cached_render_lighting`, Ares
//!   `render_objects_static_lighting.cpp:821`, G `0x18028B678`), packed as
//!   `calculate_and_set_ravi_constants_internal` packs it (G `0x180298CC4`);
//! - whether it casts a lightmap shadow (`render_object_has_lightmap_shadow`,
//!   Ares `render_objects_static_lighting.cpp:645`, G `0x18028B22C`);
//! - its dynamic cubemap: the nearest entry of the list of the cluster that
//!   holds its bounding-sphere centre (Ares `cubemaps/cubemap_sample.cpp:68`,
//!   G `sub_1802B6BC8`), blend 1 for a still view;
//! - its fade, by its ultimate parent's model (`visibility_render_objects_
//!   compute_lod_transparency`, Ares `visibility_render_objects.cpp:299`).
//!
//! Sound scenery draws nothing and gets no record (2-h3-placed §1.6).
//!
//! After the placed objects come their model variants' children
//! (`object_create_children`, Ares `objects.cpp:6147`; the MP warthog's
//! turret): each attached at its parent's marker, lit by its ultimate
//! parent, listed in [`Halo3LevelObjects::variant_children`]. A unit's
//! initial weapons (`unit_add_initial_weapons`) are not created (the
//! warthog turret's gun has no model).
//!
//! - Halo 3 and ODST: its type's chocolate mountain minimum
//!   ([`Halo3ObjectLight::constants_at`]).
//!
//! Not done (named): corpse and stored poses, device animations other than
//! a turning gear's (`device_animation`; the rest values are kept in
//! [`DeviceRest`]), the change-colour random pick, a weapon's `initially at
//! rest` lift.

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::cubemaps::cubemap::ClusterCubemaps;
use blam_sim::geometry::geometry_sampling::{Sh9Light, object_struct};
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::render::render_objects_static_lighting::{euler_basis, ravi_constants};
use blam_sim::scenario::scenario::{Placement, ScenarioModel};
use blam_sim::scenario::scenario_constants::{BspIndex, BspMask};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::{TagProvider, TagRef};
use blam_tags::math::RealPoint3d;
use blam_tags::{RenderModel, TagStruct};

use crate::app::model_preview::data::ModelVariantPreview;
use blam_sim::models::render_model_markers::RenderModelPreviewNode;
use crate::app::model_preview::data::RenderModelPreviewVertex;
use blam_sim::objects::object_functions::DeviceRestValues;
use blam_sim::objects::object_functions::FunctionValues;
use blam_sim::objects::object_functions::ObjectFunctions;
use blam_sim::objects::object_functions::halo3_rest_inputs;
use crate::app::model_preview::load::{preview_node_world_transforms, preview_skeleton_nodes, read_model_variants};
use blam_sim::math::bounds::BoundingSphere;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_sim::math::bounds::transform_point;
use crate::app::model_preview::next::scene::instance::{DistanceFade, DrawableTags, FadeRange, Instance, InstanceLighting, PickId};
use crate::app::model_preview::next::scene::mesh::MeshId;
use crate::app::model_preview::next::scene::object::{
    FunctionSlot, ModelId, ObjectId, ObjectInstance, ObjectLighting, RegionMask,
};
use crate::app::model_preview::next::scene::Scene;

// ---------------------------------------------------------------------------
// 4x3 transforms (column major: x, y, z axes, then the translation)

/// `a ∘ b`: `b` first, then `a`.
pub fn compose(a: &[f32; 12], b: &[f32; 12]) -> [f32; 12] {
    let turn = |v: [f32; 3]| -> [f32; 3] { std::array::from_fn(|r| a[r] * v[0] + a[3 + r] * v[1] + a[6 + r] * v[2]) };
    let column = |c: usize| [b[c * 3], b[c * 3 + 1], b[c * 3 + 2]];
    let (x, y, z, t) = (turn(column(0)), turn(column(1)), turn(column(2)), turn(column(3)));
    [x[0], x[1], x[2], y[0], y[1], y[2], z[0], z[1], z[2], t[0] + a[9], t[1] + a[10], t[2] + a[11]]
}

/// The inverse of an affine `m`, or the identity when it is singular.
pub fn inverse(m: &[f32; 12]) -> [f32; 12] {
    let (a, b, c) = ([m[0], m[1], m[2]], [m[3], m[4], m[5]], [m[6], m[7], m[8]]);
    // Rows of the inverse of the matrix whose columns are a, b, c.
    let det = dot3(a, cross3(b, c));
    if det.abs() < 1e-20 {
        return IDENTITY_TRANSFORM;
    }
    let rows = [cross3(b, c), cross3(c, a), cross3(a, b)].map(|r| r.map(|x| x / det));
    let t = [m[9], m[10], m[11]];
    std::array::from_fn(|i| if i < 9 { rows[i % 3][i / 3] } else { -dot3(rows[i - 9], t) })
}

/// A frame from axes (each scaled by `scale`) and an origin.
pub fn frame(axes: [[f32; 3]; 3], origin: [f32; 3], scale: f32) -> [f32; 12] {
    let [x, y, z] = axes.map(|a| a.map(|v| v * scale));
    [x[0], x[1], x[2], y[0], y[1], y[2], z[0], z[1], z[2], origin[0], origin[1], origin[2]]
}

/// A quaternion and translation as a frame, turning the unit axes as the GL
/// preview does (`transform_preview_marker_axes`: `q · axis`).
fn quaternion_frame(q: blam_tags::math::RealQuaternion, t: RealPoint3d) -> [f32; 12] {
    use blam_tags::math::RealVector3d;
    let q = q.normalized();
    let axis = |i: f32, j: f32, k: f32| (q * RealVector3d { i, j, k }).to_array();
    frame([axis(1.0, 0.0, 0.0), axis(0.0, 1.0, 0.0), axis(0.0, 0.0, 1.0)], t.to_array(), 1.0)
}

pub(super) fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub(super) fn length3(a: [f32; 3]) -> f32 {
    dot3(a, a).sqrt()
}

pub(super) fn normalize3(a: [f32; 3]) -> [f32; 3] {
    let l = length3(a);
    if l > 0.0 { a.map(|v| v / l) } else { a }
}

/// A placement's world matrix: the placement's axes (`euler_basis`, H3 G
/// `0x1800A1540`: forward, left, up) scaled by `scale_or_one`, at its
/// position.
pub fn placement_transform(p: &Placement) -> [f32; 12] {
    frame(euler_basis(p.rotation), p.position.to_array(), p.scale_or_one())
}

// ---------------------------------------------------------------------------
// Definitions

/// `lightmap shadow mode` (`lightmap_shadow_mode_enum`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LightmapShadowMode {
    #[default]
    Default,
    Never,
    Always,
    Blur,
}

impl LightmapShadowMode {
    fn read(object: &TagStruct<'_>) -> Self {
        match object.read_enum_option("lightmap shadow mode").as_deref() {
            Some("never") => Self::Never,
            Some("always") => Self::Always,
            Some("blur") => Self::Blur,
            _ => Self::Default,
        }
    }
}

/// `render_object_has_lightmap_shadow` (Ares
/// `render_objects_static_lighting.cpp:645`, G `0x18028B22C`): a root
/// object without the shadowless datum flag nor the definition's `does not
/// cast shadow`; `default` casts for bipeds, vehicles and weapons, `never`
/// never, `always` and `blur` for every type but equipment, projectiles and
/// sound scenery.
pub fn casts_lightmap_shadow(kind: ObjectType, mode: LightmapShadowMode, does_not_cast_shadow: bool) -> bool {
    if does_not_cast_shadow {
        return false;
    }
    match mode {
        LightmapShadowMode::Default => matches!(kind, ObjectType::Biped | ObjectType::Vehicle | ObjectType::Weapon),
        LightmapShadowMode::Never => false,
        // Projectiles are never placed, so no type here names one.
        LightmapShadowMode::Always | LightmapShadowMode::Blur => {
            !matches!(kind, ObjectType::Equipment | ObjectType::SoundScenery)
        }
    }
}

/// One `object_change_color_initial_permutation`.
#[derive(Debug, Clone, PartialEq)]
pub struct InitialPermutation {
    pub weight: f32,
    pub lower: [f32; 3],
    pub upper: [f32; 3],
    /// Empty: any variant may use it.
    pub variant: String,
}

/// One `attachments` element.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectAttachment {
    pub kind: TagRef,
    pub marker: String,
    /// `change color`: `None` for `none`, else the change colour's index.
    pub change_color: Option<usize>,
    /// `primary scale`: the object function that scales it (empty: none,
    /// which reads 1). [`Halo3LevelObjects::function_at_rest`] reads it: an
    /// effect starts while it is on (`attachments_update`, Ares
    /// `objects.cpp:10586`), a light's intensity is scaled by its value
    /// (`light_update`, `lights.cpp:2170`).
    pub primary_scale: String,
}


/// One `model_variant_object`: a child object the variant creates with its
/// object, attached at `parent marker` by its `child marker`.
#[derive(Debug, Clone, PartialEq)]
pub struct VariantObject {
    pub parent_marker: String,
    pub child_marker: String,
    /// Empty: the child's `default model variant`.
    pub child_variant: String,
    pub child: TagRef,
}

/// A child object a model variant created (`object_create_children`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VariantChild {
    /// Its index in [`Halo3LevelObjects::objects`].
    pub object: u32,
    pub parent: u32,
    /// Its element of the parent's variant's `objects` (the game's
    /// `child_variant_index`).
    pub variant_object: u16,
}

/// What a definition gives its objects.
#[derive(Clone, Default)]
pub struct Halo3ObjectDefinition {
    pub tag: TagRef,
    /// An index into [`Halo3LevelObjects::models`].
    pub model: Option<u32>,
    pub bounding_radius: f32,
    pub bounding_offset: [f32; 3],
    pub default_variant: String,
    pub variants: Vec<ModelVariantPreview>,
    /// The model's `begin fade distance` and `disappear distance` (Reach's
    /// after `model_postprocess_lod`: [`reach_model_lod_postprocess`]).
    pub fade: (f32, f32),
    /// `fade` follows Reach's object fade ([`reach_object_fade`]), not Halo
    /// 3's.
    pub reach_fade: bool,
    /// A name the model lacks retries with the `default model variant`
    /// (Reach and Halo 4); Halo 3 leaves it none.
    pub unknown_variant_takes_default: bool,
    /// The model's `reduce to L1`: the shadow fade distance.
    pub reduce_to_l1: f32,
    pub lightmap_shadow_mode: LightmapShadowMode,
    pub does_not_cast_shadow: bool,
    /// Per change colour, its initial permutations.
    pub change_colors: Vec<Vec<InitialPermutation>>,
    /// Whether a placement picks among [`Self::change_colors`] by its
    /// position, as Halo 3's `object_set_initial_change_colors` does
    /// ([`seeded_change_color`]; Halo 3 and ODST). Else each colour's first
    /// fitting permutation's lower bound.
    pub seeded_change_colors: bool,
    pub attachments: Vec<ObjectAttachment>,
    /// The model's `variants`, in tag order: each name and its `objects`.
    pub variant_objects: Vec<(String, Vec<VariantObject>)>,
    /// Its `functions` with its game's exporters (the gen3 games; none for
    /// another game, and for a tag with no such block), which
    /// [`Halo3LevelObjects::function_at_rest`] evaluates.
    pub functions: Option<std::sync::Arc<ObjectFunctions>>,
    /// Whether a `cloth` hangs from it (a widget or an attachment of that
    /// type): its placements get the cloth's mesh of their own
    /// ([`halo3_place_object_meshes_except`], `effects::cloth`).
    pub cloth: bool,
    /// A Halo 3 / ODST crate storing no bounding radius: its model's physics
    /// model, for the physics bounding sphere ([`crate_physics_spheres`]).
    pub crate_physics: Option<std::sync::Arc<CratePhysics>>,
}

/// A crate's physics model and its model's first variant's regions (the
/// permutation sort's records, `0x140A7AE40`), by region name.
#[derive(Debug, Clone, Default)]
pub struct CratePhysics {
    pub model: blam_sim::physics::havok_broadphase_halo3::PhysicsModel,
    pub first_variant: Vec<(String, Option<Vec<blam_sim::physics::havok_broadphase_halo3::VariantPermutation>>)>,
}

impl Halo3ObjectDefinition {
    /// The model variant `name` picks (`object_lookup_variant_index_from_name`,
    /// Ares `objects.cpp:3804` → `model_find_variant_by_name`,
    /// `models.cpp:141`): an empty name takes the `default model variant`;
    /// still empty, the first variant if there is one; else the variant of
    /// that name. When the model lacks it: none in Halo 3; Reach and Halo 4
    /// try the `default model variant` again
    /// ([`Self::unknown_variant_takes_default`]: H4 X
    /// `object_definition_lookup_variant_index_from_name`, Reach M
    /// `reach_tag_test` 0x140D44CD0 / `object_choose_variant` 0x140D3F070, a
    /// NONE for a non-empty name repeats `model_find_variant_by_name`
    /// (0x140460280) with the default).
    pub fn variant_index(&self, name: &str) -> Option<usize> {
        let find = |name: &str| {
            if name.is_empty() {
                return (!self.variant_objects.is_empty() || !self.variants.is_empty()).then_some(0);
            }
            match self.variant_objects.iter().position(|(n, _)| n == name) {
                Some(index) => Some(index),
                None => self.variants.iter().position(|v| v.name == name),
            }
        };
        let name = if name.is_empty() { self.default_variant.as_str() } else { name };
        find(name).or_else(|| (self.unknown_variant_takes_default && !name.is_empty()).then(|| find(&self.default_variant)).flatten())
    }

    /// The variant `name` picks ([`Self::variant_index`]): the one whose
    /// regions `model_select_initial_permutation` reads. An empty name with
    /// an empty `default model variant` is the model's first variant, not
    /// none (Halo 4 X `object_definition_lookup_variant_index_from_name` →
    /// `model_find_variant_by_name` 0x8325BB30: `variants.count > 0` → 0).
    pub fn variant(&self, name: &str) -> Option<&ModelVariantPreview> {
        self.variant_index(name).and_then(|index| self.variants.get(index))
    }

    /// The name of the variant `name` picks, empty for none: what a change
    /// colour's initial permutations match (Ares `objects.cpp:6042`, the
    /// object's `variant_index` → its model variant's name).
    pub fn variant_name(&self, name: &str) -> String {
        self.variant(name).map(|v| v.name.clone()).unwrap_or_default()
    }

    /// The child objects variant `name` creates.
    pub fn variant_children(&self, name: &str) -> &[VariantObject] {
        self.variant_index(name).and_then(|v| self.variant_objects.get(v)).map_or(&[], |(_, objects)| objects.as_slice())
    }
}

/// An object definition's type by its group name (the scenario palettes'
/// names); `None` for a group that is no object type.
pub fn object_type_of_group(group: &str) -> Option<ObjectType> {
    Some(match group {
        "biped" => ObjectType::Biped,
        "vehicle" => ObjectType::Vehicle,
        "weapon" => ObjectType::Weapon,
        "equipment" => ObjectType::Equipment,
        "scenery" => ObjectType::Scenery,
        "crate" => ObjectType::Crate,
        "creature" => ObjectType::Creature,
        "giant" => ObjectType::Giant,
        "effect_scenery" => ObjectType::EffectScenery,
        "sound_scenery" => ObjectType::SoundScenery,
        "device_machine" => ObjectType::Machine,
        "device_control" => ObjectType::Control,
        "device_terminal" => ObjectType::Terminal,
        "device_light_fixture" => ObjectType::LightFixture,
        "device_arg_device" => ObjectType::ArgDevice,
        _ => return None,
    })
}

/// A render model's regions and markers, as the level's objects use them.
#[derive(Debug, Clone, Default)]
pub struct Halo3ObjectModel {
    /// The render model's path.
    pub render_model: String,
    /// The model's `lod_render_model`.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub lod_render_model: Option<String>,
    /// Each region's name and its permutations' names, in render-model order.
    pub regions: Vec<(String, Vec<String>)>,
    pub markers: Vec<ModelMarker>,
    /// Reach and Halo 4: `internal_object_get_markers_by_string_id` (Reach X
    /// 0x82B45B00) returns no marker for a missing name; Halo 3's returns the
    /// root node.
    pub missing_marker_gives_none: bool,
    /// The render model's skeleton (parent-local defaults and inverse
    /// binds), for a stored pose ([`stored_pose_rows`]).
    pub(crate) nodes: Vec<RenderModelPreviewNode>,
}

/// A marker in the default pose.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelMarker {
    pub group: String,
    /// The region and permutation it belongs to; `None` for any.
    pub region: Option<u16>,
    pub permutation: Option<u16>,
    /// Object space.
    pub frame: [f32; 12],
}

impl Halo3ObjectModel {
    /// The frame of the marker `name` under `regions` (object space): the
    /// first of its group that belongs to no region, or to a region that
    /// draws its permutation (`render_model_get_markers_by_group_index`).
    /// An empty name is the object's origin, and so is a name that finds no
    /// marker (Halo 3's root-node fallback; none for Reach and Halo 4,
    /// [`Self::missing_marker_gives_none`]).
    pub fn marker(&self, name: &str, regions: &RegionMask) -> Option<[f32; 12]> {
        if name.is_empty() {
            return Some(IDENTITY_TRANSFORM);
        }
        self.markers
            .iter()
            .filter(|m| m.group.eq_ignore_ascii_case(name))
            .find(|m| match (m.region, m.permutation) {
                (Some(region), permutation) => {
                    let drawn = regions.permutations.get(usize::from(region)).copied().flatten();
                    drawn.is_some() && (permutation.is_none() || drawn == permutation)
                }
                (None, _) => true,
            })
            .map(|m| m.frame)
            // No marker of that name: Halo 3's root node, one marker
            // (`internal_object_get_markers_by_string_id`, Ares
            // `objects.cpp:2911`, `marker_count == 0`); none for Reach and Halo 4.
            .or((!self.missing_marker_gives_none).then_some(IDENTITY_TRANSFORM))
    }

    /// Which permutation each region draws under `variant`, as the GL preview
    /// chooses (`selection::region_choice`): the variant's own if the render
    /// model has it, nothing if it names one the model lacks or hides the
    /// region, else the first permutation not starting with `~`.
    pub fn region_mask(&self, variant: Option<&ModelVariantPreview>) -> RegionMask {
        let permutations = self
            .regions
            .iter()
            .map(|(region, names)| {
                let index = |name: &str| names.iter().position(|n| n == name).map(|i| i as u16);
                match variant.and_then(|v| v.regions.get(region)) {
                    Some(name) => index(name),
                    None if variant.is_some_and(|v| v.hidden_regions.contains(region)) => None,
                    None => names
                        .iter()
                        .position(|n| !n.starts_with('~'))
                        .or_else(|| (!names.is_empty()).then_some(0))
                        .map(|i| i as u16),
                }
            })
            .collect();
        RegionMask { permutations }
    }
}

/// A `tag_reference` field as a [`TagRef`] (group name, path without
/// extension); `None` when empty.
pub(super) fn tag_ref(s: &TagStruct<'_>, name: &str) -> Option<TagRef> {
    let (group, path) = s.read_tag_ref_with_group(name)?;
    if path.is_empty() {
        return None;
    }
    let group = blam_tags::paths::group_tag_to_extension(group)?;
    let path = match path.rsplit_once('.') {
        Some((stem, extension)) if extension.eq_ignore_ascii_case(group) => stem.to_owned(),
        _ => path,
    };
    Some(TagRef { group: group.to_owned(), path })
}

/// Whether flags field `field` has the option `name` set (comments after
/// `#` ignored).
pub(super) fn has_flag(s: &TagStruct<'_>, field: &str, name: &str) -> bool {
    s.read_flag_names(field)
        .unwrap_or_default()
        .iter()
        .any(|(_, n)| n.split('#').next().is_some_and(|n| n.trim() == name))
}

/// Every element of block `name`.
pub(super) fn elements<'a>(s: &TagStruct<'a>, name: &str) -> Vec<TagStruct<'a>> {
    s.field(name)
        .and_then(|f| f.as_block())
        .map(|b| (0..b.len()).filter_map(|i| b.element(i)).collect())
        .unwrap_or_default()
}

fn rgb(s: &TagStruct<'_>, name: &str) -> [f32; 3] {
    let c = s.read_rgb(name);
    [c.red, c.green, c.blue]
}

/// Definitions and models read once each, by path.
#[derive(Default)]
struct Tables {
    definitions: Vec<Halo3ObjectDefinition>,
    by_definition: HashMap<TagRef, Option<u32>>,
    models: Vec<Halo3ObjectModel>,
    by_render_model: HashMap<String, Option<u32>>,
    warnings: Vec<String>,
}

impl Tables {
    /// The tables of a level already built: its definitions and models
    /// keep their indices (the first of a tag listed twice answers, as the
    /// first read did), and only a tag it lacks is read.
    fn seeded(seed: &Halo3LevelObjects) -> Self {
        let mut by_definition = HashMap::new();
        for (index, definition) in seed.definitions.iter().enumerate() {
            by_definition.entry(definition.tag.clone()).or_insert(Some(index as u32));
        }
        let mut by_render_model = HashMap::new();
        for (index, model) in seed.models.iter().enumerate() {
            by_render_model.entry(model.render_model.clone()).or_insert(Some(index as u32));
        }
        Self { definitions: seed.definitions.clone(), by_definition, models: seed.models.clone(), by_render_model, warnings: Vec::new() }
    }

    fn read(&mut self, p: &mut dyn TagProvider, r: &TagRef) -> Option<blam_tags::TagFile> {
        match p.read_tag(&r.group, &r.path) {
            Ok(tag) => Some(tag),
            Err(error) => {
                self.warnings.push(format!("{} {}: {error}", r.group, r.path));
                None
            }
        }
    }

    /// The definition at `r`, read on first use.
    fn definition(&mut self, p: &mut dyn TagProvider, r: &TagRef) -> Option<u32> {
        if let Some(&known) = self.by_definition.get(r) {
            return known;
        }
        let read = self.read_definition(p, r);
        let index = read.map(|d| {
            self.definitions.push(d);
            (self.definitions.len() - 1) as u32
        });
        self.by_definition.insert(r.clone(), index);
        index
    }

    fn read_definition(&mut self, p: &mut dyn TagProvider, r: &TagRef) -> Option<Halo3ObjectDefinition> {
        let tag = self.read(p, r)?;
        let root = tag.root();
        let Some(object) = object_struct(root, 0) else {
            self.warnings.push(format!("{} {}: no object struct", r.group, r.path));
            return None;
        };
        // Reach's and Halo 4's loaders fill a radius <= 0 (and the offset) from
        // the model's runtime sphere (`object_postprocess`, Reach X 0x82CADB08,
        // M 0x140D88C20).
        let stored_radius = object.read_real("bounding radius").unwrap_or(0.0);
        let (offset, bounding_radius) = if matches!(p.game(), blam_tags::game::GameId::HaloReach | blam_tags::game::GameId::Halo4 | blam_tags::game::GameId::Halo2Amp) {
            blam_sim::objects::object_definitions_reach::object_postprocess_bounding_sphere(p, &object)
        } else {
            // Halo 3's object postprocess (H3 MCC Sapien `0x1409AB180`): a
            // radius <= 0 takes the model's `model object data[0]` (radius,
            // and the offset through the render model's node-0 inverse);
            // kit crates such as riverworld's antennae mast store 0, which
            // left them a zero sphere and so no lightmap shadow (H3-TOWERSHADOW).
            let stored = (object.read_point3d("bounding offset"), object.read_real("bounding radius").unwrap_or(0.0));
            let filled = if stored.1 <= 0.0 && matches!(p.game(), blam_tags::game::GameId::Halo3 | blam_tags::game::GameId::Halo3Odst) {
                blam_sim::scenario::scenario_zone_state::halo3_model_object_bounds(p, &object).unwrap_or(stored)
            } else {
                stored
            };
            (filled.0, filled.1.max(0.0))
        };
        let mut out = Halo3ObjectDefinition {
            tag: r.clone(),
            bounding_radius,
            bounding_offset: offset.to_array(),
            default_variant: object.read_string_id("default model variant").unwrap_or_default(),
            unknown_variant_takes_default: matches!(p.game(), blam_tags::game::GameId::HaloReach | blam_tags::game::GameId::Halo4 | blam_tags::game::GameId::Halo2Amp),
            seeded_change_colors: matches!(p.game(), blam_tags::game::GameId::Halo3 | blam_tags::game::GameId::Halo3Odst),
            lightmap_shadow_mode: LightmapShadowMode::read(&object),
            does_not_cast_shadow: has_flag(&object, "flags", "does not cast shadow"),
            ..Halo3ObjectDefinition::default()
        };
        out.change_colors = elements(&object, "change colors")
            .iter()
            .map(|color| {
                elements(color, "initial permutations")
                    .iter()
                    .map(|e| InitialPermutation {
                        weight: e.read_real("weight").unwrap_or(0.0),
                        lower: rgb(e, "color lower bound"),
                        upper: rgb(e, "color upper bound"),
                        variant: e.read_string_id("variant name").unwrap_or_default(),
                    })
                    .collect()
            })
            .collect();
        out.attachments = elements(&object, "attachments")
            .iter()
            .filter_map(|e| {
                Some(ObjectAttachment {
                    kind: tag_ref(e, "type")?,
                    marker: e.read_string_id("marker").unwrap_or_default(),
                    change_color: match e.read_enum_option("change color").as_deref() {
                        Some("primary") => Some(0),
                        Some("secondary") => Some(1),
                        Some("tertiary") => Some(2),
                        Some("quaternary") => Some(3),
                        _ => None,
                    },
                    primary_scale: e.read_string_id("primary scale").or_else(|| e.read_enum_option("primary scale")).unwrap_or_default(),
                })
            })
            .collect();
        out.cloth = elements(&object, "widgets")
            .iter()
            .chain(&elements(&object, "attachments"))
            .any(|e| tag_ref(e, "type").is_some_and(|kind| kind.group == "cloth"));
        let model = tag_ref(&object, "model");
        let model_tag = model.as_ref().and_then(|model| self.read(p, model));
        // Each gen3 game's exporters at rest (`functions::RestGame`): Reach and
        // Halo 4 ask `object_get_function_value` in Halo 3's order.
        if let Some(game) = blam_sim::objects::object_functions::RestGame::of(p.game()) {
            out.functions = blam_sim::objects::object_functions::read_gen3_object_functions(game, &tag, model_tag.as_ref()).map(std::sync::Arc::new);
        }
        drop(tag);
        if let Some(model_tag) = model_tag {
            let m = model_tag.root();
            out.fade = (m.read_real("begin fade distance").unwrap_or(0.0), m.read_real("disappear distance").unwrap_or(0.0));
            if p.game() == blam_tags::game::GameId::HaloReach {
                let radius = model.as_ref().map_or(0.0, |model| blam_sim::objects::object_definitions_reach::model_runtime_bounding_sphere(p, &model.path).1);
                out.fade = reach_model_lod_postprocess(out.fade.0, out.fade.1, radius);
                out.reach_fade = true;
            }
            out.reduce_to_l1 = m.read_real("reduce to L1").unwrap_or(0.0);
            out.variants = read_model_variants(&model_tag);
            out.variant_objects = elements(&m, "variants")
                .iter()
                .map(|v| {
                    let objects = elements(v, "objects")
                        .iter()
                        .filter_map(|o| {
                            Some(VariantObject {
                                parent_marker: o.read_string_id("parent marker").unwrap_or_default(),
                                child_marker: o.read_string_id("child marker").unwrap_or_default(),
                                child_variant: o.read_string_id("child variant name").unwrap_or_default(),
                                child: tag_ref(o, "child object")?,
                            })
                        })
                        .collect();
                    (v.read_string_id("name").unwrap_or_default(), objects)
                })
                .collect();
            // `calculate_physics_bounding_sphere` (S `0x1404E6AF0`) applies to
            // a crate whose definition stores no radius.
            if r.group == "crate" && stored_radius <= 0.0 && matches!(p.game(), blam_tags::game::GameId::Halo3 | blam_tags::game::GameId::Halo3Odst)
                && let Some(physics) = tag_ref(&m, "physics_model").and_then(|r| self.read(p, &r))
            {
                let model = blam_sim::physics::havok_broadphase_halo3::read_physics_model(&physics.root());
                let first_variant = model.regions.iter().map(|(name, _)| (name.clone(), blam_sim::physics::havok_broadphase_halo3::read_first_variant_region(&m, name))).collect();
                out.crate_physics = Some(std::sync::Arc::new(CratePhysics { model, first_variant }));
            }
            let render = tag_ref(&m, "render model");
            let lod = tag_ref(&m, "lod_render_model").map(|r| r.path);
            drop(model_tag);
            if let Some(render) = render {
                out.model = self.model(p, &render, lod);
            }
        }
        Some(out)
    }

    /// The render model at `r`, read on first use.
    fn model(&mut self, p: &mut dyn TagProvider, r: &TagRef, lod: Option<String>) -> Option<u32> {
        if let Some(&known) = self.by_render_model.get(&r.path) {
            return known;
        }
        let index = self.read(p, r).and_then(|tag| match RenderModel::from_tag(&tag) {
            Ok(model) => {
                self.models.push(object_model(&model, &r.path, lod));
                self.models.last_mut().expect("pushed").missing_marker_gives_none = matches!(p.game(), blam_tags::game::GameId::HaloReach | blam_tags::game::GameId::Halo4 | blam_tags::game::GameId::Halo2Amp);
                Some((self.models.len() - 1) as u32)
            }
            Err(error) => {
                self.warnings.push(format!("render_model {}: {error:?}", r.path));
                None
            }
        });
        self.by_render_model.insert(r.path.clone(), index);
        index
    }
}

/// One object definition and its render model, read alone (a sky's scenery,
/// for its attachments and markers); the definition's `model` index is
/// cleared, as the model comes beside it. Read failures land in `warnings`.
pub fn halo3_object_definition(p: &mut dyn TagProvider, r: &TagRef, warnings: &mut Vec<String>) -> Option<(Halo3ObjectDefinition, Option<Halo3ObjectModel>)> {
    let mut tables = Tables::default();
    let index = tables.definition(p, r);
    warnings.append(&mut tables.warnings);
    let mut definition = tables.definitions.into_iter().nth(index? as usize)?;
    let model = definition.model.take().and_then(|m| tables.models.into_iter().nth(m as usize));
    Some((definition, model))
}

/// A render model's regions and default-pose markers.
fn object_model(model: &RenderModel, path: &str, lod: Option<String>) -> Halo3ObjectModel {
    let nodes = preview_node_world_transforms(&model.nodes);
    let node_frame = |node: i16| -> [f32; 12] {
        usize::try_from(node)
            .ok()
            .and_then(|n| nodes.get(n))
            .map_or(IDENTITY_TRANSFORM, |(q, t)| quaternion_frame(*q, *t))
    };
    let markers = model
        .marker_groups
        .iter()
        .flat_map(|group| {
            group.markers.iter().map(|m| ModelMarker {
                group: group.name.clone(),
                region: u16::try_from(m.region_index).ok(),
                permutation: u16::try_from(m.permutation_index).ok(),
                frame: compose(&node_frame(m.node_index), &quaternion_frame(m.rotation, m.translation)),
            })
        })
        .collect();
    Halo3ObjectModel {
        render_model: path.to_owned(),
        lod_render_model: lod,
        regions: model
            .regions
            .iter()
            .map(|r| (r.name.clone(), r.permutations.iter().map(|p| p.name.clone()).collect()))
            .collect(),
        markers,
        missing_marker_gives_none: false,
        nodes: preview_skeleton_nodes(&model.nodes),
    }
}

// ---------------------------------------------------------------------------
// Objects

/// A device at rest (2-h3-placed §12): `position` is the position group's
/// value (else 1 when `initially open`, else 0), `power` the power group's
/// (else 0 when `initially off`, else 1). The pose plays the `position`
/// animation at `position` (`1 − position` when reversed), then `power`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeviceRest {
    pub position: f32,
    pub power: f32,
    pub reversed: bool,
}

/// An object's dynamic cubemap: both maps the same entry, blend 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectCubemap {
    pub bsp: BspIndex,
    pub cluster: u16,
    /// The image of the BSP's `cubemap bitmap group reference`.
    pub bitmap_index: u16,
    pub scenario_cubemap: u16,
}

/// One object's lighting, as its draws read it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Halo3ObjectLight {
    pub sample: Sh9Light,
    /// `p/v_lighting_constant_0..9` at scale 1; a draw under the chocolate
    /// mountain takes [`Self::constants_at`].
    pub constants: [[f32; 4]; 10],
    /// The drawn object's type's `min luminance` in the level's chocolate
    /// mountain (`chocolate_mountain::chocolate_mountain_load`); 0 (off)
    /// without one. The object's own type, its ultimate parent's light (H3
    /// Sapien `0x140815750`).
    pub mountain_min_luminance: f32,
    /// The direction the shadow falls: `normalize(−dominant)`, `(0, 0, −1)`
    /// under 0.01, then `k = min(−|k|, −0.1)` (`object_refresh_lighting`,
    /// Ares `render_objects_static_lighting.cpp:1313`, G `0x18028C2C4`).
    pub shadow_direction: [f32; 3],
}

impl Halo3ObjectLight {
    pub fn new(sample: Sh9Light) -> Self {
        let d = sample.dominant_direction;
        let mut shadow = if length3(d) < 0.01 { [0.0, 0.0, -1.0] } else { normalize3(d.map(|v| -v)) };
        shadow[2] = (-shadow[2].abs()).min(-0.1);
        Self { sample, constants: ravi_constants(&sample, 1.0), shadow_direction: shadow, mountain_min_luminance: 0.0 }
    }

    /// The ravi constants a draw sets from a view of render exposure `e`
    /// (`m_render_exposure`): scaled by the chocolate mountain
    /// (`chocolate_mountain::halo3_lighting_scale`) when this light's
    /// minimum is above 0, else [`Self::constants`].
    pub fn constants_at(&self, render_exposure: f32) -> [[f32; 4]; 10] {
        use super::chocolate_mountain::{halo3_lighting_scale, halo3_mountain_scale};
        let scale = halo3_lighting_scale(halo3_mountain_scale(self.mountain_min_luminance, render_exposure), &self.sample);
        if scale == 1.0 { self.constants } else { ravi_constants(&self.sample, scale) }
    }
}

/// One created object, drawn or not.
#[derive(Debug, Clone)]
pub struct Halo3LevelObject {
    /// Its `Level::objects` index; `u32::MAX` for an object no placement
    /// made (a model variant's child, a flock's boid).
    pub created: u32,
    /// Its placement's index; `u32::MAX` as for `created`.
    pub placement: u32,
    pub kind: ObjectType,
    /// An index into [`Halo3LevelObjects::definitions`].
    pub definition: Option<u32>,
    /// An index into [`Halo3LevelObjects::models`].
    pub model: Option<u32>,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub name: Option<String>,
    /// The variant asked for (empty for the model's base selection).
    pub variant: String,
    pub regions: RegionMask,
    pub change_colors: [[f32; 3]; 4],
    pub transform: [f32; 12],
    pub sphere: BoundingSphere,
    /// The parent object's index in [`Halo3LevelObjects::objects`].
    pub parent: Option<u32>,
    /// The ultimate parent (itself for a root).
    pub root: u32,
    pub bsps: BspMask,
    /// The cluster holding its bounding-sphere centre.
    pub cluster: Option<(u8, u16)>,
    pub device: Option<DeviceRest>,
    /// An index into [`Halo3LevelObjects::lights`].
    pub light: u32,
    /// Whether it casts a lightmap shadow (a root object only).
    pub casts_shadow: bool,
    pub cubemap: Option<ObjectCubemap>,
    /// By its ultimate parent's model.
    pub fade: FadeRange,
    /// Its index in [`Halo3LevelObjects::instances`] (objects with a model).
    pub instance: Option<u32>,
    /// The pose stored with its placement, where the game keeps it
    /// ([`stored_pose_block`]): its
    /// skinning rows in object space (three a node); `None` draws the
    /// default pose.
    pub pose: Option<Arc<[[f32; 4]]>>,
}

/// What the level's objects need from other packages.
#[derive(Clone, Copy, Default)]
pub struct Halo3ObjectInputs<'a> {
    /// Per `Level::objects` index, E-H's sample (missing: the default sample).
    pub lighting: &'a [Sh9Light],
    /// Per `Level::bsps` index (position), its clusters' cubemap lists.
    pub cubemaps: &'a [Option<ClusterCubemaps>],
}

/// The level's objects.
#[derive(Clone, Default)]
pub struct Halo3LevelObjects {
    pub objects: Vec<Halo3LevelObject>,
    /// The drawn objects, as the scene holds them; `ObjectId`s in
    /// `attachments` and `ModelId`s index this package's tables.
    pub instances: Vec<ObjectInstance>,
    pub definitions: Vec<Halo3ObjectDefinition>,
    pub models: Vec<Halo3ObjectModel>,
    pub lights: Vec<Halo3ObjectLight>,
    /// The objects model variants created, after the placed ones.
    pub variant_children: Vec<VariantChild>,
    pub warnings: Vec<String>,
}

/// Bytes of one light in [`Halo3LevelObjects::lighting_buffer`].
#[cfg(test)]
pub const LIGHT_RECORD_BYTES: usize = 12 * 16;

impl Halo3LevelObjects {
    /// Every light, std430: the ten constants, `(dominant direction, 1)`
    /// and `(dominant intensity, 1)` (`set_object_dominant_light_direction_
    /// and_intensity`, G `0x180298F68`: registers 11 and 13).
    #[cfg(test)]
    pub fn lighting_buffer(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.lights.len() * LIGHT_RECORD_BYTES);
        for light in &self.lights {
            let d = light.sample.dominant_direction;
            let i = light.sample.dominant_intensity;
            for v in light.constants.iter().chain([&[d[0], d[1], d[2], 1.0], &[i[0], i[1], i[2], 1.0]]) {
                for x in v {
                    out.extend_from_slice(&x.to_le_bytes());
                }
            }
        }
        out
    }

    /// The definition of object `index`.
    pub fn definition_of(&self, index: usize) -> Option<&Halo3ObjectDefinition> {
        let d = self.objects.get(index)?.definition?;
        self.definitions.get(d as usize)
    }

    /// What object `index`'s placement gives its functions at rest
    /// ([`halo3_rest_inputs`]): its index for the handle, its variant, its
    /// device state.
    pub fn rest_inputs(&self, index: usize) -> FunctionValues {
        let Some(object) = self.objects.get(index) else { return FunctionValues::new() };
        let variant = self
            .definition_of(index)
            .and_then(|d| Some((d.variant_index(&object.variant)?, d.variant_objects.len())));
        let device = object.device.map(|d| DeviceRestValues { position: d.position, power: d.power });
        halo3_rest_inputs(index as u32, variant, device)
    }

    /// `object_get_function_value` of `name` for object `index` at rest,
    /// `time` seconds in (Ares `objects.cpp:4022`, MCC `halo3.dll`
    /// `sub_1803463B0`): `""` and `one` 1 and on, `zero` 0, else its
    /// definition's functions with Halo 3's exporters
    /// ([`ObjectFunctions::at_rest`]); a model variant's child (created with
    /// its parent) asks the parent for a name it does not answer itself; an
    /// object whose definition has no function block reads only the
    /// constants. The value and whether it is on.
    pub fn function_at_rest(&self, index: usize, name: &str, time: f32) -> (f32, bool) {
        let mut index = index;
        // A child of a child asks on up; the chain is capped as the
        // children are.
        for _ in 0..8 {
            let functions = self.definition_of(index).and_then(|d| d.functions.as_deref());
            if let Some(functions) = functions
                && functions.answers(name)
            {
                return functions.at_rest(name, &self.rest_inputs(index), time, index as u32);
            }
            if name.is_empty() || name == "one" {
                return (1.0, true);
            }
            match self.variant_children.iter().find(|c| c.object as usize == index) {
                Some(child) if name != "zero" => index = child.parent as usize,
                _ => return (0.0, false),
            }
        }
        (0.0, false)
    }

    /// Every name object `index`'s functions make or read, and `extra`, at
    /// rest, as its attachments' systems read them by name; a model
    /// variant's child takes its parent's for `extra` names it does not
    /// answer.
    pub fn function_values_at_rest(&self, index: usize, extra: &[String], time: f32) -> FunctionValues {
        let mut values = self
            .definition_of(index)
            .and_then(|d| d.functions.as_deref())
            .map(|f| f.values_at_rest(&self.rest_inputs(index), &[], time, index as u32))
            .unwrap_or_default();
        for name in extra {
            values.insert(name.clone(), self.function_at_rest(index, name, time).0);
        }
        values
    }

    /// The world frame of marker `name` of object `index` (none when the
    /// model has no such marker).
    pub fn marker_frame(&self, index: usize, name: &str) -> Option<[f32; 12]> {
        marker_world(&self.objects, &self.models, index, name)
    }

    /// Object `index`'s space to the world's.
    pub fn transform(&self, index: usize) -> Option<[f32; 12]> {
        self.objects.get(index).map(|object| object.transform)
    }

    /// Marker `name` of object `index` in the object's own space, as
    /// [`Self::marker_frame`] finds it.
    pub fn marker_local(&self, index: usize, name: &str) -> Option<[f32; 12]> {
        marker_local(&self.objects, &self.models, index, name)
    }
}

fn marker_world(objects: &[Halo3LevelObject], models: &[Halo3ObjectModel], index: usize, name: &str) -> Option<[f32; 12]> {
    let local = marker_local(objects, models, index, name)?;
    Some(compose(&objects.get(index)?.transform, &local))
}

/// Marker `name` of object `index` in its own space: the model's, or with no
/// model the origin for an empty name.
fn marker_local(objects: &[Halo3LevelObject], models: &[Halo3ObjectModel], index: usize, name: &str) -> Option<[f32; 12]> {
    let object = objects.get(index)?;
    match object.model.and_then(|m| models.get(m as usize)) {
        Some(model) => model.marker(name, &object.regions),
        None => name.is_empty().then_some(IDENTITY_TRANSFORM),
    }
}

/// The ultimate parent of object `index` (at most 16 links, as a cycle
/// would otherwise never end).
fn ultimate_parent(objects: &[Halo3LevelObject], index: usize) -> usize {
    let mut root = index;
    for _ in 0..16 {
        match objects[root].parent {
            Some(parent) if parent as usize != root => root = parent as usize,
            _ => break,
        }
    }
    root
}

/// The colours of `active change colors`, else the definition's
/// ([`definition_change_colors`]) picked by the placement's position (its
/// relative position: a placement's stored position, in its parent's space
/// when it has one).
pub fn object_change_colors(p: &Placement, definition: Option<&Halo3ObjectDefinition>, variant: &str) -> [[f32; 3]; 4] {
    if let Some(colors) = &p.change_colors {
        return colors.map(|c| [c.red, c.green, c.blue]);
    }
    definition_change_colors(definition, variant, Some(p.position.to_array()))
}

/// Per change colour of `definition`, the initial permutation that fits
/// `variant` (an empty name, or the variant's): with a
/// [`Halo3ObjectDefinition::seeded_change_colors`] definition and a
/// `position`, as the game picks ([`seeded_change_color`]); else the first
/// fitting one's lower bound. White without one.
pub fn definition_change_colors(definition: Option<&Halo3ObjectDefinition>, variant: &str, position: Option<[f32; 3]>) -> [[f32; 3]; 4] {
    let mut out = [[1.0; 3]; 4];
    if let Some(definition) = definition {
        for (channel, (slot, permutations)) in out.iter_mut().zip(&definition.change_colors).enumerate() {
            let seeded = position.filter(|_| definition.seeded_change_colors);
            if let Some(position) = seeded {
                *slot = seeded_change_color(permutations, variant, position, channel);
            } else if let Some(fit) = permutations.iter().find(|e| e.variant.is_empty() || e.variant == variant) {
                *slot = fit.lower;
            }
        }
    }
    out
}

/// Halo 3's `object_set_initial_change_colors` for change colour `channel`
/// (MCC halo3_sapien `0x140954B90`, Ares `objects.cpp:5989`): two values
/// from the object's relative position, `fract(|x·315.89313 + y·587.12946 +
/// z·744.12415 + channel·431.12894|)` and `fract(|channel·0.71211 + y|)`;
/// the first, times the fitting permutations' weight sum, picks the first
/// whose running weight reaches it (else the last that fits); the second
/// places the colour between its bounds in HSV (`rgb_colors_interpolate`
/// with flags 1, `0x1403E89E0`). Clamped to [0, 1]; white when nothing fits
/// or the weights sum to zero.
pub fn seeded_change_color(permutations: &[InitialPermutation], variant: &str, [x, y, z]: [f32; 3], channel: usize) -> [f32; 3] {
    let index = channel as f32;
    let pick = (x * 315.893_13 + y * 587.129_46 + z * 744.124_15 + index * 431.128_94).abs() % 1.0;
    let between = (index * 0.712_11 + y).abs() % 1.0;
    let fits = |e: &&InitialPermutation| e.variant.is_empty() || e.variant == variant;
    let total: f32 = permutations.iter().filter(fits).map(|e| e.weight).sum();
    let last = permutations.iter().filter(fits).count();
    if last == 0 || total <= 0.0 {
        return [1.0; 3];
    }
    let target = pick * total;
    let mut running = 0.0;
    let chosen = permutations.iter().filter(fits).enumerate().find(|(at, e)| {
        running += e.weight;
        *at + 1 == last || running >= target
    });
    let Some((_, chosen)) = chosen else { return [1.0; 3] };
    let color = blam_sim::objects::object_change_colors_halo2::rgb_colors_interpolate(chosen.lower, chosen.upper, between, true, false);
    color.map(|c| c.clamp(0.0, 1.0))
}

/// The device's rest values (2-h3-placed §12, G `0x180394554`).
pub fn device_rest(m: &ScenarioModel, p: &Placement, position: Option<f32>) -> Option<DeviceRest> {
    let device = p.device.as_ref()?;
    let group = |g: Option<u16>| g.and_then(|g| m.device_groups.get(usize::from(g))).map(|g| g.initial_value);
    let position = position.or_else(|| group(device.position_group)).unwrap_or(if device.initially_open { 1.0 } else { 0.0 });
    let power = group(device.power_group).unwrap_or(if device.initially_off { 0.0 } else { 1.0 });
    Some(DeviceRest { position, power, reversed: device.position_reversed })
}

/// The cluster holding `p`: the first active BSP with a leaf there
/// (`scenario_cluster_reference_from_point`).
pub fn cluster_at(level: &Level, p: [f32; 3]) -> Option<(BspIndex, u16)> {
    let point = RealPoint3d { x: p[0], y: p[1], z: p[2] };
    let (bsp, leaf) = level.collision.leaf_at(level.active, point)?;
    let cluster = level.collision.bsp(bsp)?.cluster_of_leaf(leaf)?;
    Some((bsp, cluster))
}

/// The nearest entry of `cluster`'s list (squared distance, first strictly
/// smallest), as `c_dynamic_cubemap_sample` searches it.
pub fn nearest_cluster_cubemap(lists: &ClusterCubemaps, cluster: u16, at: [f32; 3]) -> Option<(u16, u16)> {
    let list = lists.clusters.get(usize::from(cluster))?;
    let mut best: Option<(f32, u16, u16)> = None;
    for entry in list {
        let p = entry.position.to_array();
        let d = (0..3).map(|i| (p[i] - at[i]) * (p[i] - at[i])).sum::<f32>();
        if best.is_none_or(|(b, _, _)| d < b) {
            best = Some((d, entry.cubemap_bitmap_index, entry.scenario_cubemap_index));
        }
    }
    best.map(|(_, bitmap, scenario)| (bitmap, scenario))
}

/// A world sphere from a definition's bounds under `transform`.
fn world_sphere(transform: &[f32; 12], definition: Option<&Halo3ObjectDefinition>) -> BoundingSphere {
    let (offset, radius) = definition.map_or(([0.0; 3], 0.0), |d| (d.bounding_offset, d.bounding_radius));
    let scale = blam_sim::math::bounds::max_axis_scale(transform);
    BoundingSphere { center: transform_point(transform, offset), radius: radius * scale }
}

/// MCC's `object fade modifier`: the throttle's (1 in
/// `globals\default.performance_throttles`) times 0.5, 1 or 3 for video
/// setting 0, 1 or 2, clamped to [0.1, 8]
/// (`performance_throttles_apply_video_settings_mcc`, MCC halo3.dll
/// `0x1800D862C`, field +20), then to [0.001, 3] where
/// `visibility_render_objects_compute_lod_transparency` (`0x18020B868`)
/// reads it.
pub fn mcc_object_fade_modifier(tag: f32, setting: u8) -> f32 {
    let scale = match setting {
        0 => 0.5,
        2 => 3.0,
        _ => 1.0,
    };
    (scale * tag).clamp(0.1, 8.0).clamp(0.001, 3.0)
}

/// The modifier the preview draws objects at: the tag's 1 at MCC's default
/// video setting 2 (`sub_180006BB0` writes `0x02020202`), the highest.
pub const OBJECT_FADE_MODIFIER: f32 = 3.0;

/// The object fade modifier a Halo 3-family level draws at: Halo 3 MCC's
/// [`OBJECT_FADE_MODIFIER`]; ODST the tags' 1, as atlas_tag_test leaves it
/// (its video-settings scale `sub_140345B10` never runs: the gate
/// `sub_14014E0F0` returns 0; the user: ODST follows atlas_tag_test).
pub fn object_fade_modifier(game: blam_tags::game::GameId) -> f32 {
    if game == blam_tags::game::GameId::Halo3Odst { mcc_object_fade_modifier(1.0, 1) } else { OBJECT_FADE_MODIFIER }
}

/// A Reach model's `(begin fade distance, disappear distance)` as
/// `model_postprocess_lod` (X `0x831EA968`) leaves them, `radius` the
/// model's runtime bounding radius (`model_postprocess_bounding_sphere`: half
/// the diagonal of the render model's compression bounds): with only one
/// set, disappear = 1.2·begin or begin = 0.8·disappear; with neither,
/// disappear = max(100·radius, 25) and begin = 0.8 of it (2 and 2.5 without
/// a radius); then disappear = max(disappear, begin, 1e-4).
pub fn reach_model_lod_postprocess(begin: f32, disappear: f32, radius: f32) -> (f32, f32) {
    const SET: f32 = 0.000_1;
    let (mut b, mut d) = (begin, disappear);
    match (b > SET, d > SET) {
        (true, true) => {}
        (true, false) => d = 1.2 * b,
        (false, true) => b = 0.8 * d,
        (false, false) => {
            if radius >= SET {
                d = (100.0 * radius).max(25.0);
                b = 0.8 * d;
            } else {
                (b, d) = (2.0, 2.5);
            }
        }
    }
    (b, d.max(b).max(SET))
}

/// MCC Reach's `object fade modifier`: the throttle's (1 in
/// `globals\defaults\default.performance_throttles`) times 0.5, 1 or 3 for
/// video setting 0, 1 or 2, clamped to [0.1, 8] (`sub_18003AEF8`, M
/// haloreach.dll, field +20); `sub_18024B84C` reads it unclamped.
#[cfg(test)]
pub fn reach_object_fade_modifier(tag: f32, setting: u8) -> f32 {
    let scale = match setting {
        0 => 0.5,
        2 => 3.0,
        _ => 1.0,
    };
    (scale * tag).clamp(0.1, 8.0)
}

/// The modifier Reach objects draw at: the tag's 1 at MCC's default video
/// setting 2 (`sub_1800062C4` writes `0x02020202`).
pub const REACH_OBJECT_FADE_MODIFIER: f32 = 3.0;

/// A Reach object's fade (`sub_18024B84C`, M haloreach.dll, from the object
/// visibility `sub_18024A588`): with `D = (bias + disappear)·m` and `B =
/// (bias + begin)·m` (bias the throttle's `object imposter cutoff offset`,
/// 0 in the tags), alpha = `clamp((d − D) / w, 0, 1)` with `w = B − D` when
/// below −1e-4, else −1e-4 (a cut at `D`); `d` the object's LOD distance,
/// `max(0, |centre − eye| − radius)` times the collection's LOD
/// (`sub_18024B2F4` → `sub_18014E9E0`), `sphere` the root object's.
pub fn reach_object_fade(begin: f32, disappear: f32, m: f32, sphere: &BoundingSphere) -> FadeRange {
    let (b, d) = (begin * m, disappear * m);
    let fade = DistanceFade::ObjectLod { center: sphere.center, radius: sphere.radius, begin: b.min(d - 0.000_1), disappear: d };
    FadeRange { distance: Some(fade), ..FadeRange::default() }
}

/// A Halo 3 object's fade with MCC's object fade modifier `m`:
/// `compute_lod_transparency` multiplies the model's `begin fade distance`
/// and `disappear distance` by `m` before choosing the distance rule
/// ([`FadeRange::halo3_object`]); the size rule is unchanged.
pub fn mcc_object_fade(begin: f32, disappear: f32, m: f32) -> FadeRange {
    FadeRange::halo3_object(begin * m, disappear * m)
}

/// Every object Sapien creates in `level`, as the renderer draws it.
pub fn halo3_level_objects(level: &Level, inputs: &Halo3ObjectInputs<'_>, p: &mut dyn TagProvider) -> Halo3LevelObjects {
    build_objects(ObjectsLevel::of(level), inputs, p, Tables::default(), None)
}

/// The level the object pass reads: a loaded level as it loaded, or its
/// placements and creation as an edited document gives them (the editor's
/// single-object rebuild, [`halo3_single_object`]), over the loaded BSPs,
/// collision, skies and selection, which a placement edit leaves alone.
#[derive(Clone, Copy)]
pub struct ObjectsLevel<'a> {
    pub level: &'a Level,
    /// `level.scenario`, or the edited one (the same scenario: its skies,
    /// names and device groups are the loaded ones).
    pub scenario: &'a ScenarioModel,
    /// `level.objects`, or the creation over the edited scenario.
    pub objects: &'a [blam_sim::objects::object_placement::CreatedObject],
}

impl<'a> ObjectsLevel<'a> {
    /// `level` as it loaded.
    pub fn of(level: &'a Level) -> Self {
        Self { level, scenario: &level.scenario, objects: &level.objects }
    }
}

/// The placement pass of [`halo3_level_objects`], with `tables` as the
/// definitions and models already read, over the created objects `keep`
/// marks (by `Level::objects` index; `None`: every one). The single-object
/// build ([`halo3_single_object`]) runs this same pass over its subset, so
/// the two cannot drift.
fn build_objects(edited: ObjectsLevel<'_>, inputs: &Halo3ObjectInputs<'_>, p: &mut dyn TagProvider, mut tables: Tables, keep: Option<&[bool]>) -> Halo3LevelObjects {
    let (level, m) = (edited.level, edited.scenario);
    let mut objects: Vec<Halo3LevelObject> = Vec::new();
    // Placement name → object index, for parents.
    let mut named: HashMap<u16, u32> = HashMap::new();
    let mut parents: Vec<Option<(u16, String, String)>> = Vec::new();

    for (created_index, created) in edited.objects.iter().enumerate() {
        if keep.is_some_and(|keep| !keep.get(created_index).copied().unwrap_or(false)) {
            continue;
        }
        let Some(placement) = m.placements.get(created.placement as usize) else { continue };
        if placement.kind == ObjectType::SoundScenery {
            continue;
        }
        let definition = placement.definition.as_ref().and_then(|r| tables.definition(p, r));
        let def = definition.and_then(|d| tables.definitions.get(d as usize));
        let model = def.and_then(|d| d.model);
        let variant_name = placement.variant.clone().filter(|v| !v.is_empty()).or_else(|| def.map(|d| d.default_variant.clone())).unwrap_or_default();
        let variant = def.and_then(|d| d.variant(&variant_name));
        let regions = model.and_then(|i| tables.models.get(i as usize)).map(|mo| mo.region_mask(variant)).unwrap_or_default();
        let change_colors = object_change_colors(placement, def, &def.map(|d| d.variant_name(&variant_name)).unwrap_or_default());
        let index = objects.len() as u32;
        if let Some(name) = placement.name {
            named.insert(name, index);
        }
        parents.push(placement.parent.as_ref().map(|r| (r.name, r.parent_marker.clone(), r.connection_marker.clone())));
        let transform = placement_transform(placement);
        objects.push(Halo3LevelObject {
            created: created_index as u32,
            placement: created.placement,
            kind: placement.kind,
            definition,
            model,
            name: placement.name.and_then(|n| m.object_names.get(usize::from(n))).map(|n| n.name.clone()),
            variant: variant_name,
            regions,
            change_colors,
            transform,
            sphere: world_sphere(&transform, def),
            parent: None,
            root: index,
            bsps: created.bsps,
            cluster: None,
            device: device_rest(m, placement, created.device_position),
            light: 0,
            casts_shadow: false,
            cubemap: None,
            fade: FadeRange::default(),
            instance: None,
            pose: None,
        });
    }

    // Parents: attach children at the parent's marker, in as many passes as
    // the deepest chain needs (a child may come before its parent).
    for (index, parent) in parents.iter().enumerate() {
        if let Some((name, _, _)) = parent
            && let Some(&p_index) = named.get(name)
            && p_index as usize != index
        {
            objects[index].parent = Some(p_index);
        }
    }
    let sky_parents = sky_parent_frames(level, &parents, &named, &mut tables, p);
    let mut placed = vec![false; objects.len()];
    for _pass in 0..8 {
        let mut progressed = false;
        let waiting: Vec<usize> = (0..objects.len()).filter(|&i| !placed[i]).collect();
        for index in waiting {
            let attach = match (&parents[index], objects[index].parent) {
                (Some((_, parent_marker, _)), Some(parent)) => {
                    if !placed[parent as usize] {
                        continue;
                    }
                    // A marker the parent lacks: the parent's origin.
                    marker_world(&objects, &tables.models, parent as usize, parent_marker).or(Some(objects[parent as usize].transform))
                }
                (Some((name, marker, _)), None) => sky_parents.get(&(*name, marker.clone())).copied(),
                _ => None,
            };
            if let Some(at) = attach {
                let connection = parents[index].as_ref().map_or("", |(_, _, c)| c.as_str());
                let object = &objects[index];
                let own = object
                    .model
                    .and_then(|mo| tables.models.get(mo as usize))
                    .and_then(|mo| mo.marker(connection, &object.regions))
                    .unwrap_or(IDENTITY_TRANSFORM);
                let scale = m.placements[object.placement as usize].scale_or_one();
                let scale = frame([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], [0.0; 3], scale);
                // The child's connection marker onto the parent's marker.
                let transform = compose(&compose(&at, &inverse(&own)), &scale);
                let sphere = world_sphere(&transform, object.definition.and_then(|d| tables.definitions.get(d as usize)));
                objects[index].transform = transform;
                objects[index].sphere = sphere;
            }
            placed[index] = true;
            progressed = true;
        }
        if !progressed {
            break;
        }
    }
    for (index, done) in placed.iter().enumerate() {
        if !done {
            tables.warnings.push(format!("object {index}: its parent chain did not resolve; placed as stored"));
        }
    }

    stored_poses(m, &mut objects, &tables.definitions, &tables.models, p, &mut tables.warnings);
    crate_physics_spheres(&mut objects, &tables.definitions, &tables.models, &mut tables.warnings);

    let variant_children = create_variant_children(&mut objects, &mut tables, p);

    // Roots, lighting, shadows, fade, cluster, cubemap.
    let roots: Vec<usize> = (0..objects.len()).map(|i| ultimate_parent(&objects, i)).collect();
    let root_info: Vec<(u32, Option<u32>)> = roots.iter().map(|&r| (objects[r].created, objects[r].definition)).collect();
    let mut lights = Vec::with_capacity(objects.len());
    let root_spheres: Vec<BoundingSphere> = roots.iter().map(|&r| objects[r].sphere).collect();
    // Halo 3 and ODST: each object's type's chocolate mountain minimum
    // (Reach lights its objects through its own path).
    let mountain = matches!(m.game, blam_tags::game::GameId::Halo3 | blam_tags::game::GameId::Halo3Odst)
        .then(|| super::chocolate_mountain::chocolate_mountain_load(p, level, &mut tables.warnings))
        .flatten();
    for (index, object) in objects.iter_mut().enumerate() {
        let (root_created, root_definition) = root_info[index];
        object.root = roots[index] as u32;
        let sample = inputs.lighting.get(root_created as usize).copied().unwrap_or_else(Sh9Light::default_sample);
        object.light = lights.len() as u32;
        let mut light = Halo3ObjectLight::new(sample);
        light.mountain_min_luminance = mountain.as_ref().and_then(|c| c.for_type(m.game, object.kind)).map_or(0.0, |d| d.min_luminance);
        lights.push(light);
        let def = object.definition.and_then(|d| tables.definitions.get(d as usize));
        object.casts_shadow =
            object.parent.is_none() && def.is_some_and(|d| casts_lightmap_shadow(object.kind, d.lightmap_shadow_mode, d.does_not_cast_shadow));
        let root_def = root_definition.and_then(|d| tables.definitions.get(d as usize));
        object.fade = root_def.map_or(FadeRange::halo3_object(0.0, 0.0), |d| {
            if d.reach_fade {
                reach_object_fade(d.fade.0, d.fade.1, REACH_OBJECT_FADE_MODIFIER, &root_spheres[index])
            } else {
                mcc_object_fade(d.fade.0, d.fade.1, object_fade_modifier(m.game))
            }
        });
        let center = object.sphere.center;
        if let Some((bsp, cluster)) = cluster_at(level, center) {
            object.cluster = Some((bsp, cluster));
            let lists = level.bsps.iter().position(|b| b.index == bsp).and_then(|i| inputs.cubemaps.get(i)).and_then(Option::as_ref);
            if let Some((bitmap_index, scenario_cubemap)) = lists.and_then(|l| nearest_cluster_cubemap(l, cluster, center)) {
                object.cubemap = Some(ObjectCubemap { bsp, cluster, bitmap_index, scenario_cubemap });
            }
        }
    }

    // The drawn ones.
    let mut instances: Vec<ObjectInstance> = Vec::new();
    for (index, object) in objects.iter_mut().enumerate() {
        let Some(model) = object.model else { continue };
        object.instance = Some(instances.len() as u32);
        instances.push(ObjectInstance {
            model: ModelId(model),
            transform: object.transform,
            pose: None,
            regions: object.regions.clone(),
            change_colors: object.change_colors,
            functions: FunctionSlot::default(),
            lighting: ObjectLighting::Probe(object.light),
            attachments: Vec::new(),
            pick: PickId::object(index as u32),
            sphere: object.sphere,
            fade: object.fade,
        });
    }
    for object in &objects {
        if let (Some(parent), Some(child)) = (object.parent, object.instance)
            && let Some(parent_instance) = objects[parent as usize].instance
        {
            instances[parent_instance as usize].attachments.push(ObjectId(child));
        }
    }

    Halo3LevelObjects {
        objects,
        instances,
        definitions: tables.definitions,
        models: tables.models,
        lights,
        variant_children,
        warnings: tables.warnings,
    }
}

/// A placement's `object data/node orientations` element: the pose Sapien
/// stored for it (`store orientations`), as `object_load_scenario_placement_
/// matrices` decodes it (Ares `objects.cpp:8130`, G `0x1807E6E10`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StoredNodeOrientations {
    pub node_count: usize,
    /// Per node: its stored parent-local rotation (`i, j, k, w`, each
    /// `number / 32767`), when its bit is set.
    pub rotations: Vec<Option<blam_tags::math::RealQuaternion>>,
    /// Per node: its stored parent-local translation (each `number · 15 /
    /// 32767`), when its bit (`node_count` on) is set.
    pub translations: Vec<Option<blam_tags::math::RealVector3d>>,
}

impl StoredNodeOrientations {
    /// The game's walk: node by node, a set rotation bit takes the next
    /// four numbers, then a set translation bit the next three (bits
    /// low-first in each byte, the rotation bits first). `None` when the
    /// count is 0 or the bits or numbers run short.
    pub fn decode(node_count: usize, bits: &[u8], numbers: &[i16]) -> Option<Self> {
        use blam_tags::math::{RealQuaternion, RealVector3d};
        if node_count == 0 {
            return None;
        }
        let bit = |index: usize| bits.get(index >> 3).map(|byte| byte & (1 << (index & 7)) != 0);
        let (mut rotations, mut translations) = (Vec::with_capacity(node_count), Vec::with_capacity(node_count));
        let mut next = 0;
        let mut take = |count: usize| -> Option<Vec<f32>> {
            let slice = numbers.get(next..next + count)?;
            next += count;
            Some(slice.iter().map(|&n| f32::from(n) / f32::from(i16::MAX)).collect())
        };
        for node in 0..node_count {
            rotations.push(if bit(node)? {
                let q = take(4)?;
                Some(RealQuaternion { i: q[0], j: q[1], k: q[2], w: q[3] })
            } else {
                None
            });
            translations.push(if bit(node + node_count)? {
                let t = take(3)?;
                Some(RealVector3d { i: t[0] * 15.0, j: t[1] * 15.0, k: t[2] * 15.0 })
            } else {
                None
            });
        }
        Some(Self { node_count, rotations, translations })
    }

    /// The element's first `node orientations` entry (the game reads
    /// element 0 only).
    pub fn read(object_data: &TagStruct<'_>) -> Option<Self> {
        let entry = object_data.field("node orientations")?.as_block()?.element(0)?;
        let node_count = usize::try_from(entry.read_int_any("node count")?).ok()?;
        let bits: Vec<u8> = elements(&entry, "bit vector").iter().map(|e| e.read_int_any("data").unwrap_or(0) as u8).collect();
        let numbers: Vec<i16> = elements(&entry, "orientations").iter().map(|e| e.read_int_any("number").unwrap_or(0) as i16).collect();
        Self::decode(node_count, &bits, &numbers)
    }
}

/// The skinning rows (object space, three a node) of `nodes` posed by
/// `stored`: each node's stored rotation and translation, else its default
/// (`node->default_rotation`, `default_translation`), at scale 1, chained
/// to its parent (`matrix4x3_apply_orientation`; the root's onto the
/// object's world matrix, which the draw's transform applies). `None` when
/// the counts differ (the game loads nothing then).
pub(crate) fn stored_pose_rows(nodes: &[RenderModelPreviewNode], stored: &StoredNodeOrientations) -> Option<Vec<[f32; 4]>> {
    use blam_tags::math::{RealQuaternion, RealVector3d};
    if stored.node_count != nodes.len() {
        return None;
    }
    Some(crate::app::model_preview::next::games::halo_ce::sky_animation::skin_rows(nodes, |index, node| {
        let [i, j, k, w] = node.bind_rotation;
        let [x, y, z] = node.bind_translation;
        let rotation = stored.rotations[index].unwrap_or(RealQuaternion { i, j, k, w });
        let translation = stored.translations[index].unwrap_or(RealVector3d { i: x, j: y, k: z });
        (rotation, translation, 1.0)
    }))
}

/// Which placements keep the pose stored with them (`object_new` loads it
/// for every unparented scenario object whose block holds one,
/// `object_load_scenario_placement_matrices`, Ares `objects.cpp:8130`; what
/// keeps it is whether anything recomputes the node matrices before the
/// object is seen):
///
/// - a biped placed `dead` (`unit_place`, Ares `units.cpp:402`: it dies on
///   creation, `created_dead`; `unit_die_submit` finishes its relaxation at
///   once and `biped_relaxation_finish` freezes its node orientations). Its
///   placement's full rotation stands: `biped_fix_transform` (Ares
///   `bipeds.cpp:1740`) keeps a dead biped's up. A live unit's motor system
///   animates it (`motor_system.cpp:559` sets it moving), so it keeps none;
/// - a crate or weapon: nothing of theirs recomputes the matrices; only a
///   move does (`object_move`, for an object `requires motion`), and
///   physics then slams them from the rigid bodies made of this pose;
/// - scenery, unless its idle animation plays: `scenery_animation_start_idle`
///   starts the graph's `idle`, and `scenery_update` (Ares `scenery.cpp:238`)
///   moves it every tick when that animation has more than one frame;
/// - equipment without an animation graph (`equipment_update` moves an
///   animating one, `equipment.cpp:270`).
///
/// No other type keeps one (none of the H3 and ODST levels stores one for
/// another type but a live vehicle). `None`: keeps none; else the
/// placements' scenario block and its resource block.
///
/// Reach and Halo 4 load the pose the same way (`reach_tag_test`
/// `0x140D4A0E0`, `halo4_tag_test` `0x140E46FF0`; `object_new` skips its own
/// node computation when it loaded one, Reach `0x140D4B280`, H4
/// `0x140E48050`), and their dead bipeds freeze it (`biped_died` asks an
/// immediate death whose relaxation finish freezes the orientations, Reach
/// `0x140E797C0`, H4 `0x140FD8B40` → `0x140FA9E40`; `biped_fix_transform`
/// keeps a dead biped's up). Crates and weapons keep it as in Halo 3.
/// Scenery: Reach's `scenery_new` starts the graph's `idle` (found as
/// [`idle_frame_count`] finds it) and its update moves it while that clip
/// has more than one frame (`0x140E38DB0` → `0x140E38480`, `0x140E39A80`);
/// Halo 4's scenery starts no idle and has no update (its type table,
/// `0x1425D9950`), so it always keeps it. Equipment without a graph keeps it
/// in every game ([`keeps_stored_pose_with_graph`]).
fn stored_pose_block(game: blam_tags::game::GameId, kind: ObjectType, dead: bool) -> Option<(&'static str, &'static str)> {
    use blam_tags::game::GameId;
    if !matches!(game, GameId::Halo3 | GameId::Halo3Odst | GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp) {
        return None;
    }
    Some(match kind {
        ObjectType::Biped if dead => ("bipeds", "bipeds"),
        ObjectType::Crate => ("crates", "crates"),
        ObjectType::Weapon => ("weapons", "weapons"),
        ObjectType::Scenery => ("scenery", "scenerys"),
        ObjectType::Equipment => ("equipment", "equipments"),
        _ => return None,
    })
}

/// Whether a scenery or equipment object of `game` keeps its stored pose
/// ([`stored_pose_block`]); `graph`: none when its model has no animation
/// graph, else whether that graph's `idle` plays ([`idle_frame_count`] above
/// 1). Without a graph nothing animates it. Scenery: Halo 3, ODST and Reach
/// start the idle and move it while that clip plays; Halo 4 starts none.
/// Equipment with a graph: Halo 3's `equipment_update` moves an animating
/// one; Reach's and Halo 4's are not traced, so it keeps none.
fn keeps_stored_pose_with_graph(game: blam_tags::game::GameId, kind: ObjectType, graph: Option<bool>) -> bool {
    use blam_tags::game::GameId;
    match (game, kind, graph) {
        (_, _, None) => true,
        (GameId::Halo4 | GameId::Halo2Amp, ObjectType::Scenery, Some(_)) => true,
        (GameId::Halo3 | GameId::Halo3Odst | GameId::HaloReach, ObjectType::Scenery, Some(idle_plays)) => !idle_plays,
        _ => false,
    }
}

/// The animation graph of `definition`'s model, if it has one.
fn definition_animation_graph(p: &mut dyn TagProvider, definition: &TagRef) -> Option<blam_tags::TagFile> {
    let tag = p.read_tag(&definition.group, &definition.path).ok()?;
    let model = object_struct(tag.root(), 0).and_then(|object| tag_ref(&object, "model"))?;
    let model = p.read_tag(&model.group, &model.path).ok()?;
    let graph = tag_ref(&model.root(), "animation")?;
    p.read_tag(&graph.group, &graph.path).ok()
}

/// The frame count of the `idle` animation `find_animation` finds from
/// `graph`: the graph's own animations by name, then each graph it inherits
/// in turn (`c_model_animation_graph::find_animation`, Ares
/// `animation_definitions.cpp:1392`; Reach `reach_tag_test` `0x14017D780`,
/// the same walk over the inheritance list, which the kit tags leave to the
/// `parent animation graph` chain the object preview follows). `None`: no
/// `idle` anywhere on the chain.
pub fn idle_frame_count(p: &mut dyn TagProvider, graph: blam_tags::TagFile) -> Option<i64> {
    let mut seen: Vec<String> = Vec::new();
    let mut current = Some(graph);
    while let Some(tag) = current.take() {
        let animation = blam_tags::Animation::new(&tag).ok()?;
        if let Some(group) = animation.iter().find(|group| group.name.as_deref() == Some("idle")) {
            return Some(i64::from(group.frame_count));
        }
        let parent = animation.parent()?.to_owned();
        if seen.iter().any(|known| known.eq_ignore_ascii_case(&parent)) {
            return None;
        }
        seen.push(parent.clone());
        current = p.read_tag("model_animation_graph", &parent).ok();
    }
    None
}

/// Each placement's stored pose, where the game keeps it
/// ([`stored_pose_block`]), read from the tag the placement came from and
/// matched by `object id/unique id`.
fn stored_poses(m: &ScenarioModel, objects: &mut [Halo3LevelObject], definitions: &[Halo3ObjectDefinition], models: &[Halo3ObjectModel], p: &mut dyn TagProvider, warnings: &mut Vec<String>) {
    use blam_sim::scenario::scenario::PlacementSource;
    let game = p.game();
    // Per definition: whether it keeps its stored pose.
    let mut animated: HashMap<TagRef, bool> = HashMap::new();
    let mut by_source: Vec<(PlacementSource, Vec<usize>)> = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        let Some(placement) = m.placements.get(object.placement as usize) else { continue };
        if stored_pose_block(game, object.kind, placement.flags.dead).is_none() || object.parent.is_some() || placement.parent.is_some() || object.model.is_none() {
            continue;
        }
        if matches!(object.kind, ObjectType::Scenery | ObjectType::Equipment) {
            let Some(definition) = object.definition.and_then(|d| definitions.get(d as usize)) else { continue };
            let kind = object.kind;
            let keeps = *animated.entry(definition.tag.clone()).or_insert_with(|| match definition_animation_graph(p, &definition.tag) {
                Some(graph) => {
                    let plays = idle_frame_count(p, graph).is_some_and(|frames| frames > 1);
                    keeps_stored_pose_with_graph(game, kind, Some(plays))
                }
                None => keeps_stored_pose_with_graph(game, kind, None),
            });
            if !keeps {
                continue;
            }
        }
        match by_source.iter_mut().find(|(source, _)| *source == placement.source) {
            Some((_, list)) => list.push(index),
            None => by_source.push((placement.source, vec![index])),
        }
    }
    for (source, indices) in by_source {
        let (group, path, resource) = match source {
            PlacementSource::Scenario => ("scenario".to_owned(), m.path.clone(), false),
            PlacementSource::Merged(k) => match m.merges.sources.get(k as usize) {
                Some(s) => (s.group.clone(), s.path.clone(), s.group != "scenario"),
                None => continue,
            },
        };
        let tag = match p.read_tag(&group, &path) {
            Ok(tag) => tag,
            Err(error) => {
                warnings.push(format!("stored poses: {group} {path}: {error}"));
                continue;
            }
        };
        let root = tag.root();
        for index in indices {
            let placement = &m.placements[objects[index].placement as usize];
            let Some((scenario_block, resource_block)) = stored_pose_block(game, objects[index].kind, placement.flags.dead) else { continue };
            let block_name = if resource { resource_block } else { scenario_block };
            let Some(object_data) = root
                .field(block_name)
                .and_then(|f| f.as_block())
                .and_then(|b| b.element(placement.block_index as usize))
                .and_then(|e| e.field("object data"))
                .and_then(|f| f.as_struct())
            else {
                continue;
            };
            let unique_id = object_data.field("object id").and_then(|f| f.as_struct()).and_then(|id| id.read_int_any("unique id"));
            if unique_id.map(|v| v as u32) != Some(placement.unique_id) {
                warnings.push(format!("stored poses: {block_name} {} of {path} is not the placement read (unique id)", placement.block_index));
                continue;
            }
            let Some(stored) = StoredNodeOrientations::read(&object_data) else { continue };
            let Some(model) = objects[index].model.and_then(|model| models.get(model as usize)) else { continue };
            match stored_pose_rows(&model.nodes, &stored) {
                Some(rows) => objects[index].pose = Some(Arc::from(rows)),
                None => warnings.push(format!(
                    "stored poses: {block_name} {} of {path} stores {} nodes, its model has {}",
                    placement.block_index,
                    stored.node_count,
                    model.nodes.len()
                )),
            }
        }
    }
}

/// A 3×4 row-major matrix as a column-major affine one.
fn rows_to_columns(r: [[f32; 4]; 3]) -> [f32; 12] {
    [r[0][0], r[1][0], r[2][0], r[0][1], r[1][1], r[2][1], r[0][2], r[1][2], r[2][2], r[0][3], r[1][3], r[2][3]]
}

/// A column-major affine matrix as an `hkTransform` (scale dropped).
fn hk_transform(m: &[f32; 12]) -> blam_sim::physics::havok_broadphase_halo3::HkTransform {
    blam_sim::physics::havok_broadphase_halo3::HkTransform::from_scaled_columns(m)
}

/// Each crate whose definition stores no radius and whose Havok component
/// holds more than one rigid body takes the physics bounding sphere
/// (`object_compute_bounding_sphere_recursive` S `0x140946F90` →
/// `calculate_physics_bounding_sphere` S `0x1404E6AF0`; blam-sim
/// `physics::havok_broadphase_halo3`). The bodies stand at the object's node
/// matrices as placed (its stored pose, else the render model's default),
/// `object node i` = physics node `i` (`s_physics_model_instance::
/// get_node_matrix` G `0x180482DC0`; the model postprocess requires the
/// physics nodes to match the model's).
///
/// The mapping (G `0x180402480`, `0x1804029F0`): a physics-model body counts
/// when its region is the physics region of a model region (by name: the
/// model postprocess, tool `0x140A7C300`; the model's runtime regions are the
/// render model's) whose drawn permutation's physics permutation is the
/// body's ([`model_physics_permutations`]: same name, else the sorted
/// neighbour, else `wildcard`). `[divergence]` Where the pick rests on sort
/// records `0x140A7AE40` never writes (the game reads stack memory: no
/// defined value), the object keeps its definition's sphere, noted.
///
/// `[divergence]` Sapien steps physics while its window is active
/// (`game_tick` S `0x140427520` → `havok_update` S `0x140447980`). A crate
/// placed `create at rest` sits in an island made inactive at load
/// (`havok_set_initial_simulation_island_activity` G `0x1802D59B0`) and keeps
/// the boxes it was added with: this value. One placed without it simulates
/// (gravity, constraints) and its boxes move; it gets this placed-pose value,
/// the game's before its first step.
fn crate_physics_spheres(objects: &mut [Halo3LevelObject], definitions: &[Halo3ObjectDefinition], models: &[Halo3ObjectModel], warnings: &mut Vec<String>) {
    use blam_sim::physics::havok_broadphase_halo3::{AxisSweep, HALO3_SAPIEN_TICK_RATE, PhysicsPermutation, halo3_world_collision_tolerance, havok_bodies, havok_body_shape, model_physics_permutations, physics_bounding_sphere};
    use crate::app::model_preview::next::effects::systems::affine_inverse;
    for object in objects.iter_mut() {
        if object.kind != ObjectType::Crate {
            continue;
        }
        let Some(definition) = object.definition.and_then(|d| definitions.get(d as usize)) else { continue };
        let Some(crate_physics) = definition.crate_physics.as_deref() else { continue };
        let physics = &crate_physics.model;
        let Some(model) = object.model.and_then(|m| models.get(m as usize)) else { continue };
        // Each physics region's drawn physics permutation (the model
        // postprocess's mapping for the model region of its name).
        let mut drawn_physics: Vec<Option<usize>> = Vec::with_capacity(physics.regions.len());
        let mut undefined = None;
        for (k, (physics_region, physics_permutations)) in physics.regions.iter().enumerate() {
            let Some(r) = model.regions.iter().position(|(name, _)| name == physics_region) else {
                drawn_physics.push(None);
                continue;
            };
            let Some(drawn) = object.regions.permutations.get(r).copied().flatten().map(usize::from) else {
                drawn_physics.push(None);
                continue;
            };
            let variant = crate_physics.first_variant.get(k).and_then(|(_, v)| v.as_deref());
            let mapping = model_physics_permutations(&model.regions[r].1, variant, physics_permutations);
            drawn_physics.push(match mapping.get(drawn) {
                Some(PhysicsPermutation::Index(p)) => Some(*p),
                Some(PhysicsPermutation::Undefined) => {
                    undefined = Some(k);
                    None
                }
                _ => None,
            });
        }
        if let Some(region) = undefined {
            warnings.push(format!(
                "crate {}: its drawn permutation of region `{}` has no physics permutation of its name and the game picks one by sort records it never writes (stack memory); the definition's sphere stands",
                definition.tag.path, physics.regions[region].0
            ));
            continue;
        }
        let mapped = |b: usize| -> bool {
            let body = &physics.rigid_bodies[b];
            usize::try_from(body.region).ok().and_then(|r| drawn_physics.get(r)).copied().flatten().is_some_and(|p| p as i16 == body.permutation)
        };
        let bodies = havok_bodies(physics, mapped);
        if bodies.len() <= 1 {
            continue;
        }
        let nodes = &model.nodes;
        let rows: Vec<[f32; 4]> = match &object.pose {
            Some(pose) if pose.len() == nodes.len() * 3 => pose.to_vec(),
            _ => crate::app::model_preview::next::games::halo_ce::sky_animation::skin_rows(nodes, |_, node| {
                let [i, j, k, w] = node.bind_rotation;
                let [x, y, z] = node.bind_translation;
                (blam_tags::math::RealQuaternion { i, j, k, w }, blam_tags::math::RealVector3d { i: x, j: y, k: z }, 1.0)
            }),
        };
        let inverse_bind = |n: usize| nodes.get(n).map(|node| rows_to_columns(node.inverse_bind));
        let node_world = |n: i16| -> Option<[f32; 12]> {
            if n < 0 {
                return Some(object.transform);
            }
            let n = n as usize;
            let skin = rows_to_columns([*rows.get(3 * n)?, *rows.get(3 * n + 1)?, *rows.get(3 * n + 2)?]);
            Some(compose(&object.transform, &compose(&skin, &affine_inverse(&inverse_bind(n)?))))
        };
        let mut placed = Vec::with_capacity(bodies.len());
        for body in &bodies {
            let first = &physics.rigid_bodies[body[0]];
            let shape = havok_body_shape(
                physics,
                body,
                |n| usize::try_from(n).ok().and_then(inverse_bind).map(|m| hk_transform(&affine_inverse(&m))),
                |n| usize::try_from(n).ok().and_then(inverse_bind).map(|m| hk_transform(&m)),
            );
            let (Some(shape), Some(world)) = (shape, node_world(first.node)) else {
                placed.clear();
                break;
            };
            let pad = body.iter().map(|&b| physics.rigid_bodies[b].bounding_sphere_pad).fold(0.0f32, f32::max);
            placed.push((shape, hk_transform(&world), pad));
        }
        if let Some((center, radius)) = physics_bounding_sphere(&placed, halo3_world_collision_tolerance(HALO3_SAPIEN_TICK_RATE), &AxisSweep::halo3()) {
            object.sphere = BoundingSphere { center, radius };
        }
    }
}

/// The action a placed-dead biped with no stored pose freezes in: `unit_new`
/// sets mode and state `default:default` at 0 s (`units.cpp:546`,
/// `_allow_default_state`), which `internal_determine_goal_state`
/// (`animation_manager.cpp:1295`) makes `combat:unarmed:any:idle` and
/// `c_model_animation_graph::find_action` (`animation_definitions.cpp:946`,
/// `c_animation_search_path_iterator`: the type, the class, then the mode
/// falling back to `any`) finds; `object_new` computes the nodes from it, and
/// `unit_place` kills the unit, whose relaxation finish freezes them (see
/// [`stored_pose_block`]). Frame 0.
pub fn halo3_dead_rest_clip() -> blam_sim::objects::object_rest_pose_halo2::Halo2RestPose {
    use blam_sim::objects::object_rest_pose_halo2::{Halo2RestClip, Halo2RestFrame, Halo2RestPose};
    Halo2RestPose {
        clip: Halo2RestClip::UnitAction { mode: "combat".to_owned(), class: "unarmed".to_owned(), kind: "any".to_owned(), action: "idle" },
        frame: Halo2RestFrame::First,
    }
}

/// Whether `object` (of a level of `game`) is a placed-dead biped the stored
/// pose left unposed: it rests in [`halo3_dead_rest_clip`] (Halo 3 and ODST).
/// `placed_dead`: its placement's `dead` flag, with no parent named.
pub fn takes_dead_rest_pose(game: blam_tags::game::GameId, placed_dead: bool, object: &Halo3LevelObject) -> bool {
    use blam_tags::game::GameId;
    matches!(game, GameId::Halo3 | GameId::Halo3Odst) && placed_dead && object.kind == ObjectType::Biped && object.pose.is_none() && object.parent.is_none() && object.model.is_some()
}

/// Each placed-dead biped without a stored pose posed in
/// [`halo3_dead_rest_clip`], sampled through the object preview's player
/// (`games::halo2::rest_pose::rest_skinning`: the graph's search, the
/// decode, the clip's solvers) from the biped's definition, once per
/// definition. What cannot be posed keeps the default pose, noted.
pub fn halo3_dead_rest_poses(source: &crate::core::source::TagSource, game: blam_tags::game::GameId, m: &ScenarioModel, objects: &mut Halo3LevelObjects, notes: &mut Vec<String>) {
    use crate::core::format::{TagNameIndex, TagNameIndexExt as _};
    let placed_dead = |object: &Halo3LevelObject| m.placements.get(object.placement as usize).is_some_and(|p| p.flags.dead && p.parent.is_none());
    let wanted: Vec<usize> = (0..objects.objects.len()).filter(|&i| takes_dead_rest_pose(game, placed_dead(&objects.objects[i]), &objects.objects[i])).collect();
    if wanted.is_empty() {
        return;
    }
    let Some(definitions) = source.definitions_root() else { return };
    let names = match TagNameIndex::load_game(definitions, crate::core::game::GameId::Halo3) {
        Ok(names) => names,
        Err(error) => {
            notes.push(format!("dead rest poses: tag names: {error}"));
            return;
        }
    };
    let rest = halo3_dead_rest_clip();
    let mut by_definition: HashMap<String, Option<Arc<[[f32; 4]]>>> = HashMap::new();
    for index in wanted {
        let Some(definition) = objects.objects[index].definition.and_then(|d| objects.definitions.get(d as usize)) else { continue };
        let tag_ref = definition.tag.clone();
        let rows = by_definition
            .entry(tag_ref.path.to_ascii_lowercase())
            .or_insert_with(|| {
                let made = dead_rest_rows(source, &names, &tag_ref, &rest);
                match made {
                    Ok(rows) => Some(Arc::from(rows)),
                    Err(why) => {
                        notes.push(format!("dead rest pose: {}: {why}", tag_ref.path));
                        None
                    }
                }
            })
            .clone();
        objects.objects[index].pose = rows;
    }
}

/// The object preview's entry for the definition `definition` (group tag
/// `group_tag`) in `source`'s loose kit.
pub(crate) fn loose_definition_entry(source: &crate::core::source::TagSource, definition: &TagRef, group_tag: [u8; 4]) -> Result<crate::core::source::TagEntry, String> {
    use crate::core::source::{TagEntry, TagEntryLocation, intern_group_name};
    let root = source.loose_root().ok_or("not a loose kit")?;
    let key = format!("{}.{}", definition.path, definition.group);
    Ok(TagEntry {
        display_path: key.clone(),
        group_tag: u32::from_be_bytes(group_tag),
        group_name: Some(intern_group_name(&definition.group)),
        location: TagEntryLocation::LooseFile(root.join(key.replace('\\', "/"))),
        key,
    })
}

/// The skinning rows (object space, three a render-model node) of the biped
/// `definition` in `rest`, through the object preview's player.
pub(crate) fn dead_rest_rows(
    source: &crate::core::source::TagSource,
    names: &crate::core::format::TagNameIndex,
    definition: &TagRef,
    rest: &blam_sim::objects::object_rest_pose_halo2::Halo2RestPose,
) -> Result<Vec<[f32; 4]>, String> {
    use crate::app::model_preview::load::{PreviewLoadSettings, load_model_preview};
    use crate::app::model_preview::selection::{default_variant_index, reset_model_preview_selection};
    use crate::app::model_preview::state::ModelPreviewState;
    let tag = crate::app::export::load_referenced_tag_from_source(source, &definition.path, &definition.group, *b"bipd").map_err(|e| format!("{e:#}"))?;
    let entry = loose_definition_entry(source, definition, *b"bipd")?;
    let data = load_model_preview(&tag, &entry, names, Some(source), &PreviewLoadSettings::default())?;
    let mut state = ModelPreviewState::default();
    reset_model_preview_selection(&mut state, &data, default_variant_index(&data));
    Ok(crate::app::model_preview::next::games::halo2::rest_pose::rest_skinning(source, &entry, &tag, &data, &mut state, rest)?.rows)
}

/// How deep model variant children nest before creation stops (a variant
/// naming its own object would otherwise never end).
const MAX_VARIANT_CHILD_DEPTH: u8 = 4;

/// Every object's model variant children, appended to `objects`
/// (`object_create_children`, Ares `objects.cpp:6147`, which `object_new`
/// runs through `object_type_create_children` for every new object, its
/// children included): for each element of the object's variant's
/// `objects` with a `child object`, a child of that definition, its
/// `child variant name` (empty: the child's default variant), placed at the
/// object's origin and attached by its `child marker` to the object's
/// `parent marker` (`object_attach_to_marker`; a marker the parent lacks:
/// its origin, as placed children are). The H3 MP warthog's `default`
/// variant makes its chaingun turret this way. No variant (the model lacks
/// the name): no children. A predicted multiplayer client skips the
/// children the host makes; Sapien and a host make them all.
fn create_variant_children(objects: &mut Vec<Halo3LevelObject>, tables: &mut Tables, p: &mut dyn TagProvider) -> Vec<VariantChild> {
    let mut out = Vec::new();
    let mut depth = vec![0u8; objects.len()];
    let mut parent = 0;
    while parent < objects.len() {
        let index = parent;
        parent += 1;
        if depth[index] >= MAX_VARIANT_CHILD_DEPTH {
            continue;
        }
        let wanted: Vec<VariantObject> = match objects[index].definition.and_then(|d| tables.definitions.get(d as usize)) {
            Some(def) => def.variant_children(&objects[index].variant).to_vec(),
            None => continue,
        };
        for (element, child) in wanted.iter().enumerate() {
            let Some(kind) = object_type_of_group(&child.child.group) else {
                tables.warnings.push(format!("object {index}: variant child {} {} is no object", child.child.group, child.child.path));
                continue;
            };
            let definition = tables.definition(p, &child.child);
            let def = definition.and_then(|d| tables.definitions.get(d as usize));
            let model = def.and_then(|d| d.model);
            let variant_name = if child.child_variant.is_empty() { def.map(|d| d.default_variant.clone()).unwrap_or_default() } else { child.child_variant.clone() };
            let variant = def.and_then(|d| d.variant(&variant_name));
            let model_data = model.and_then(|i| tables.models.get(i as usize));
            let regions = model_data.map(|mo| mo.region_mask(variant)).unwrap_or_default();
            let at = marker_world(objects.as_slice(), &tables.models, index, &child.parent_marker).unwrap_or(objects[index].transform);
            let own = model_data.and_then(|mo| mo.marker(&child.child_marker, &regions)).unwrap_or(IDENTITY_TRANSFORM);
            let transform = compose(&at, &inverse(&own));
            let bsps = objects[index].bsps;
            let object = objects.len() as u32;
            objects.push(Halo3LevelObject {
                created: u32::MAX,
                placement: u32::MAX,
                kind,
                definition,
                model,
                name: None,
                // A variant child's relative position (at its parent's marker)
                // is not kept here: its colours take the unseeded pick.
                change_colors: definition_change_colors(def, &def.map(|d| d.variant_name(&variant_name)).unwrap_or_default(), None),
                variant: variant_name,
                regions,
                transform,
                sphere: world_sphere(&transform, def),
                parent: Some(index as u32),
                root: object,
                bsps,
                cluster: None,
                device: None,
                light: 0,
                casts_shadow: false,
                cubemap: None,
                fade: FadeRange::default(),
                instance: None,
                pose: None,
            });
            depth.push(depth[index] + 1);
            out.push(VariantChild { object, parent: index as u32, variant_object: element as u16 });
        }
    }
    out
}

/// For children whose parent is a sky (H3 `020_base` parents
/// `ark_closed_base` to `main_sky`): the sky object's marker frames, the sky
/// at the origin, scale 1 (2-h3-placed §1.7; skies are drawn by the level
/// frame, not here).
fn sky_parent_frames(
    level: &Level,
    parents: &[Option<(u16, String, String)>],
    named: &HashMap<u16, u32>,
    tables: &mut Tables,
    p: &mut dyn TagProvider,
) -> HashMap<(u16, String), [f32; 12]> {
    // Keyed by sky name and marker: one sky parents several children at
    // different markers (Standoff's dishes at `dish_00`, `dish_01`,
    // `dish_03`).
    let mut out = HashMap::new();
    for (name, marker, _) in parents.iter().flatten() {
        let key = (*name, marker.clone());
        if named.contains_key(name) || out.contains_key(&key) {
            continue;
        }
        let Some(sky) = level.scenario.skies.iter().find(|s| s.name == Some(*name)) else { continue };
        let Some(definition) = sky.sky.as_ref().and_then(|r| tables.definition(p, r)) else { continue };
        let def = &tables.definitions[definition as usize];
        let variant = def.variant("");
        let at = def
            .model
            .and_then(|mo| tables.models.get(mo as usize))
            .and_then(|mo| mo.marker(marker, &mo.region_mask(variant)))
            .unwrap_or(IDENTITY_TRANSFORM);
        out.insert(key, at);
    }
    out
}

/// The region of a cloth's own model (`cloth::cloth_only_preview`).
const CLOTH_REGION: &str = crate::app::model_preview::cloth::CLOTH_ONLY_REGION;

/// What [`halo3_place_object_meshes`] added to a scene.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlacedObjects {
    /// `Scene::objects` index of [`Halo3LevelObjects::instances`]`[0]`.
    pub first_object: u32,
    /// `Scene::instances` added, in order.
    pub instances: std::ops::Range<u32>,
    /// Distinct (model, regions) pairs built.
    pub builds: usize,
    /// Objects whose builder gave no mesh.
    pub empty: usize,
    /// Each placed cloth's mesh of its own ([`PlacedCloth`]).
    pub cloth: Vec<PlacedCloth>,
}

/// A placed object's cloth, meshed for it alone (each placement steps its
/// own sheet: `effects::cloth::LevelCloth`).
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedCloth {
    /// Its object's index in [`Halo3LevelObjects::objects`].
    pub object: u32,
    pub mesh: MeshId,
    /// The object tag whose cloth it is.
    pub tag: TagRef,
    /// The placement's stored pose, which the pins follow.
    pub pose: Option<Arc<[[f32; 4]]>>,
}

impl Eq for PlacedCloth {}

/// Meshes built, by model and region mask.
type BuiltMeshes = HashMap<(u32, Vec<Option<u16>>), Vec<(MeshId, [f32; 12])>>;

/// `vertices` (the preview's, naming the skeleton's nodes) skinned on the
/// CPU by `rows` (three a node, object space), as the games' skinned vertex
/// shaders blend them: the position by `Σ wᵢ Mᵢ`, the normal, tangent and
/// binormal by its rotation part, renormalised. The posed vertices carry no
/// weights, so every game's skinned layout puts them on its spare node
/// (identity): the pose is in the vertices, for every reader of them (the
/// draw, the shadow mirror, picking). An unweighted vertex, or a node past
/// `rows`, takes the identity.
pub(crate) fn pose_preview_vertices(vertices: &[RenderModelPreviewVertex], rows: &[[f32; 4]]) -> Vec<RenderModelPreviewVertex> {
    vertices
        .iter()
        .map(|vertex| {
            let mut m = [[0.0f32; 4]; 3];
            let mut total = 0.0;
            for (index, weight) in vertex.node_indices.iter().zip(vertex.node_weights) {
                if weight <= 0.0 {
                    continue;
                }
                let node = index.max(0.0) as usize;
                let block: [[f32; 4]; 3] = if node * 3 + 2 < rows.len() {
                    [rows[node * 3], rows[node * 3 + 1], rows[node * 3 + 2]]
                } else {
                    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]
                };
                for r in 0..3 {
                    for c in 0..4 {
                        m[r][c] += weight * block[r][c];
                    }
                }
                total += weight;
            }
            if total <= 0.0 {
                return *vertex;
            }
            let p = vertex.position;
            let turn = |v: [f32; 3]| normalize3(std::array::from_fn(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2]));
            RenderModelPreviewVertex {
                position: std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3]),
                normal: turn(vertex.normal),
                tangent: turn(vertex.tangent),
                binormal: turn(vertex.binormal),
                node_indices: [0.0; 4],
                node_weights: [0.0; 4],
                ..*vertex
            }
        })
        .collect()
}

/// The bounds of `vertices`' positions; `fallback` when there are none.
pub(crate) fn preview_vertex_bounds(vertices: &[RenderModelPreviewVertex], fallback: ([f32; 3], [f32; 3])) -> ([f32; 3], [f32; 3]) {
    if vertices.is_empty() {
        return fallback;
    }
    let mut bounds = ([f32::MAX; 3], [f32::MIN; 3]);
    for vertex in vertices {
        for k in 0..3 {
            bounds.0[k] = bounds.0[k].min(vertex.position[k]);
            bounds.1[k] = bounds.1[k].max(vertex.position[k]);
        }
    }
    bounds
}

/// B-5's builder: push the meshes (and their materials) of a render model
/// under a region mask into the scene, returning each mesh with its
/// default-pose node frame (object space).
pub type ObjectMeshes<'a> = dyn FnMut(&mut Scene, &Halo3ObjectModel, &RegionMask, Option<&[[f32; 4]]>) -> Vec<(MeshId, [f32; 12])> + 'a;

/// Put the objects into `scene`: their [`ObjectInstance`]s into
/// `scene.objects`, and an `OBJECT`-tagged [`Instance`] per mesh the
/// builder gives (once per distinct model and region mask), placed at
/// `object ∘ node`, lit by the object's light (`InstanceLighting::Probe`),
/// with its cubemap, cluster and fade.
pub fn halo3_place_object_meshes(scene: &mut Scene, objects: &Halo3LevelObjects, meshes: &mut ObjectMeshes<'_>) -> PlacedObjects {
    halo3_place_object_meshes_except(scene, objects, &[], meshes)
}

/// [`halo3_place_object_meshes`] without meshing the objects `left_out`
/// names (indices into [`Halo3LevelObjects::objects`]): Halo 3's sky
/// children, which `sky::place_sky_objects` meshes with their sky. Every
/// [`ObjectInstance`] is still listed, so `Scene::objects` keeps its order.
pub fn halo3_place_object_meshes_except(scene: &mut Scene, objects: &Halo3LevelObjects, left_out: &[u32], meshes: &mut ObjectMeshes<'_>) -> PlacedObjects {
    let first_object = scene.objects.len() as u32;
    let first_instance = scene.instances.len() as u32;
    let mut built: BuiltMeshes = HashMap::new();
    let mut empty = 0;
    let mut cloth = Vec::new();
    for (index, object) in objects.objects.iter().enumerate() {
        if left_out.contains(&(index as u32)) {
            continue;
        }
        let (Some(instance), Some(model)) = (object.instance, object.model) else { continue };
        let Some(model_data) = objects.models.get(model as usize) else { continue };
        // A stored pose is built into a mesh of the object's own
        // ([`pose_preview_vertices`]); the rest share one per model and mask.
        let pieces = match &object.pose {
            Some(rows) => meshes(scene, model_data, &object.regions, Some(rows)),
            None => {
                let key = (model, object.regions.permutations.clone());
                built.entry(key).or_insert_with(|| meshes(scene, model_data, &object.regions, None)).clone()
            }
        };
        if pieces.is_empty() {
            empty += 1;
        }
        // Its cloth, in a mesh of its own (a pose, even none, builds one).
        let definition = object.definition.and_then(|d| objects.definitions.get(d as usize)).filter(|d| d.cloth);
        let cloth_pieces = match definition {
            Some(definition) => {
                let model = Halo3ObjectModel {
                    render_model: crate::app::model_preview::next::effects::cloth::cloth_model_path(&definition.tag.group, &definition.tag.path),
                    regions: vec![(CLOTH_REGION.to_owned(), vec![CLOTH_REGION.to_owned()])],
                    ..Halo3ObjectModel::default()
                };
                let pieces = meshes(scene, &model, &RegionMask::default(), Some(object.pose.as_deref().unwrap_or(&[])));
                cloth.extend(pieces.iter().map(|&(mesh, _)| PlacedCloth { object: index as u32, mesh, tag: definition.tag.clone(), pose: object.pose.clone() }));
                pieces
            }
            None => Vec::new(),
        };
        for (mesh, node) in pieces.into_iter().chain(cloth_pieces) {
            scene.instances.push(Instance {
                mesh,
                transform: compose(&object.transform, &node),
                lighting: InstanceLighting::Probe(object.light),
                cubemap: object.cubemap.map(|c| c.bitmap_index),
                fade: object.fade,
                cluster: object.cluster,
                tags: DrawableTags::OBJECT,
                pick: objects.instances[instance as usize].pick,
            });
        }
    }
    scene.objects.extend(objects.instances.iter().cloned().map(|mut o| {
        for a in &mut o.attachments {
            a.0 += first_object;
        }
        o
    }));
    PlacedObjects { first_object, instances: first_instance..scene.instances.len() as u32, builds: built.len(), empty, cloth }
}

// ---------------------------------------------------------------------------
// One placement's objects alone (P3-F2: the edit's live patch)

/// Why [`halo3_single_object`] cannot patch the loaded table: indices past
/// the family would move, so the objects layer is rebuilt instead
/// ([`halo3_level_objects_cached`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)] // each names what changed
pub enum SingleObjectRefusal {
    /// The created objects differ from the loaded table's (one created or
    /// no longer created: off every active BSP, palette NONE, an element
    /// added or removed).
    CreatedSetChanged,
    /// Family object `object` makes other model variant children than it
    /// made (a palette or variant change).
    VariantChildrenChanged { object: u32 },
    /// Family object `object` gained or lost its model.
    DrawnSetChanged { object: u32 },
}

impl std::fmt::Display for SingleObjectRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CreatedSetChanged => write!(f, "the created objects changed"),
            Self::VariantChildrenChanged { object } => write!(f, "object {object} makes other model variant children"),
            Self::DrawnSetChanged { object } => write!(f, "object {object} gained or lost its model"),
        }
    }
}

/// One placement's objects, built alone ([`halo3_single_object`]).
#[derive(Clone)]
pub struct Halo3SingleObject {
    /// Shaped as the loaded table: the same object count and indices, so
    /// pick ids, light indices, `root` / `parent` and the functions' object
    /// hash agree with the full build. Objects outside [`Self::family`] are
    /// inert (the loaded record without definition, model or instance), so
    /// any per-table builder run on this gives the family's part alone.
    /// `instances` holds the family's drawn objects only (local indices;
    /// [`Self::instance_slots`] maps them); `definitions` / `models` are the
    /// loaded table's, then any read for the first time; `lights` the loaded
    /// table's with the family's rebuilt; `variant_children` the family's.
    pub objects: Halo3LevelObjects,
    /// The placement's own object, `None` when it is not created (then the
    /// family is empty).
    // Read by the tests (the editor's builder takes the family).
    #[allow(dead_code)]
    pub object: Option<u32>,
    /// The rebuilt objects, ascending: the placement's object, every placed
    /// object whose parent chain reaches it (in the edited level or the
    /// loaded table), and their model variant children at any depth.
    pub family: Vec<u32>,
}

impl Halo3SingleObject {
    /// For each of `self.objects.instances`: the slot of `full.instances`
    /// its object already holds (`u32::MAX` where it holds none).
        pub fn instance_slots(&self, full: &Halo3LevelObjects) -> Vec<u32> {
        let mut slots = vec![u32::MAX; self.objects.instances.len()];
        for &index in &self.family {
            if let Some(local) = self.objects.objects.get(index as usize).and_then(|o| o.instance)
                && let Some(slot) = full.objects.get(index as usize).and_then(|o| o.instance)
                && let Some(to) = slots.get_mut(local as usize)
            {
                *to = slot;
            }
        }
        slots
    }

    /// Write the family into `full`, the table this was built against:
    /// records and lights by index, each drawn object's [`ObjectInstance`]
    /// into its slot (attachments in `full`'s slots), a parent outside the
    /// family attaching its family children as the edit left them (in
    /// object order, as the full build attaches), the family's variant
    /// children, and any definition or model read for the first time.
    /// `full` then holds what [`halo3_level_objects`] gives for the edited
    /// level (warnings aside).
        pub fn splice_into(&self, full: &mut Halo3LevelObjects) {
        let slots = self.instance_slots(full);
        let family_slots: std::collections::HashSet<u32> = slots.iter().copied().filter(|&s| s != u32::MAX).collect();
        if self.objects.definitions.len() > full.definitions.len() {
            let from = full.definitions.len();
            full.definitions.extend(self.objects.definitions[from..].iter().cloned());
        }
        if self.objects.models.len() > full.models.len() {
            let from = full.models.len();
            full.models.extend(self.objects.models[from..].iter().cloned());
        }
        for &index in &self.family {
            let (Some(new), Some(old)) = (self.objects.objects.get(index as usize), full.objects.get_mut(index as usize)) else { continue };
            let slot = old.instance;
            *old = Halo3LevelObject { instance: slot, ..new.clone() };
            if let (Some(light), Some(to)) = (self.objects.lights.get(new.light as usize), full.lights.get_mut(new.light as usize)) {
                *to = *light;
            }
        }
        for (local, instance) in self.objects.instances.iter().enumerate() {
            let Some(to) = slots.get(local).and_then(|&slot| full.instances.get_mut(slot as usize)) else { continue };
            let mut instance = instance.clone();
            for attachment in &mut instance.attachments {
                attachment.0 = slots.get(attachment.0 as usize).copied().unwrap_or(attachment.0);
            }
            *to = instance;
        }
        for (slot, instance) in full.instances.iter_mut().enumerate() {
            if !family_slots.contains(&(slot as u32)) {
                instance.attachments.retain(|a| !family_slots.contains(&a.0));
            }
        }
        for &index in &self.family {
            let Some(object) = full.objects.get(index as usize) else { continue };
            let (Some(parent), Some(child)) = (object.parent, object.instance) else { continue };
            if self.family.binary_search(&parent).is_ok() {
                continue;
            }
            let Some(parent_instance) = full.objects.get(parent as usize).and_then(|p| p.instance) else { continue };
            if let Some(instance) = full.instances.get_mut(parent_instance as usize) {
                let at = instance.attachments.partition_point(|a| a.0 < child);
                instance.attachments.insert(at, ObjectId(child));
            }
        }
        for child in &self.objects.variant_children {
            if let Some(entry) = full.variant_children.iter_mut().find(|e| e.object == child.object) {
                *entry = *child;
            }
        }
    }
}

/// Whether `index`'s chain of parents reaches `target` (itself counts),
/// over at most [`ultimate_parent`]'s 16 links.
fn chain_reaches(parent: impl Fn(usize) -> Option<usize>, index: usize, target: usize) -> bool {
    let mut at = index;
    for _ in 0..=16 {
        if at == target {
            return true;
        }
        match parent(at) {
            Some(next) if next != at => at = next,
            _ => return false,
        }
    }
    false
}

/// An object outside the family: its indices kept, nothing drawn or
/// attached.
fn inert(object: &Halo3LevelObject) -> Halo3LevelObject {
    Halo3LevelObject { definition: None, model: None, instance: None, ..object.clone() }
}

/// Object `index` and every object whose `parent` chain reaches it (placed
/// children and model variant children), ascending: what moves with it.
#[cfg(test)]
pub fn halo3_object_family(objects: &Halo3LevelObjects, index: u32) -> Vec<u32> {
    let parent = |i: usize| objects.objects.get(i).and_then(|o| o.parent).map(|p| p as usize);
    (0..objects.objects.len()).filter(|&i| chain_reaches(parent, i, index as usize)).map(|i| i as u32).collect()
}

/// [`halo3_level_objects`] reading definitions and models from `cache`
/// first (the loaded table): the objects-layer rebuild. The same records;
/// a tag `cache` holds keeps its index.
#[cfg(test)]
pub fn halo3_level_objects_cached(level: &Level, inputs: &Halo3ObjectInputs<'_>, cache: &Halo3LevelObjects, p: &mut dyn TagProvider) -> Halo3LevelObjects {
    build_objects(ObjectsLevel::of(level), inputs, p, Tables::seeded(cache), None)
}

/// Placement `placement`'s objects built alone against `seed`, the level's
/// loaded table (from [`halo3_level_objects`] or a splice since), for the
/// edited `level` (its `Level::objects` re-created over the document's
/// placements) with `inputs` as the full build takes them.
///
/// The same pass as the full build (`build_objects`) runs over the
/// family's placed objects and their ancestors (the ancestors only so each
/// parent marker's frame is the full build's); definitions and models come
/// from `seed` (only a new tag is read); each object then takes its index
/// in `seed`: a placed one by its created index, a variant child by its
/// parent and `objects` element. Refused when those indices would move
/// ([`SingleObjectRefusal`]).
pub fn halo3_single_object(
    edited: ObjectsLevel<'_>,
    inputs: &Halo3ObjectInputs<'_>,
    placement: u32,
    seed: &Halo3LevelObjects,
    p: &mut dyn TagProvider,
) -> Result<Halo3SingleObject, SingleObjectRefusal> {
    let m = edited.scenario;
    // The placed objects as the full pass meets them: position = object index.
    let placed: Vec<(u32, u32)> = edited
        .objects
        .iter()
        .enumerate()
        .filter(|(_, c)| m.placements.get(c.placement as usize).is_some_and(|pl| pl.kind != ObjectType::SoundScenery))
        .map(|(i, c)| (i as u32, c.placement))
        .collect();
    let seed_placed = seed.objects.iter().take_while(|o| o.created != u32::MAX).map(|o| (o.created, o.placement));
    if !placed.iter().copied().eq(seed_placed) {
        return Err(SingleObjectRefusal::CreatedSetChanged);
    }
    let Some(target) = placed.iter().position(|&(_, pl)| pl == placement) else {
        let objects = Halo3LevelObjects {
            objects: seed.objects.iter().map(inert).collect(),
            definitions: seed.definitions.clone(),
            models: seed.models.clone(),
            lights: seed.lights.clone(),
            ..Halo3LevelObjects::default()
        };
        return Ok(Halo3SingleObject { objects, object: None, family: Vec::new() });
    };

    // Parents by the full pass's rule: the last object of a name answers,
    // never the object itself.
    let mut named: HashMap<u16, usize> = HashMap::new();
    for (k, &(_, pl)) in placed.iter().enumerate() {
        if let Some(name) = m.placements[pl as usize].name {
            named.insert(name, k);
        }
    }
    let parent_of: Vec<Option<usize>> = placed
        .iter()
        .enumerate()
        .map(|(k, &(_, pl))| m.placements[pl as usize].parent.as_ref().and_then(|r| named.get(&r.name).copied()).filter(|&q| q != k))
        .collect();
    let seed_parent = |k: usize| seed.objects.get(k).and_then(|o| o.parent).map(|q| q as usize);
    let members: Vec<bool> =
        (0..placed.len()).map(|k| chain_reaches(|i| parent_of[i], k, target) || chain_reaches(seed_parent, k, target)).collect();
    // The members and their ancestors, by created index.
    let mut keep = vec![false; edited.objects.len()];
    for k in (0..placed.len()).filter(|&k| members[k]) {
        let mut at = k;
        loop {
            let created = placed[at].0 as usize;
            if keep[created] {
                break;
            }
            keep[created] = true;
            match parent_of[at] {
                Some(next) => at = next,
                None => break,
            }
        }
    }
    let built = build_objects(edited, inputs, p, Tables::seeded(seed), Some(&keep));

    // Each built object's index in `seed`, and whether it is the family's.
    let mut full_of: Vec<Option<u32>> = vec![None; built.objects.len()];
    let mut live = vec![false; built.objects.len()];
    for (local, object) in built.objects.iter().enumerate() {
        if object.created == u32::MAX {
            continue;
        }
        if let Ok(k) = placed.binary_search_by_key(&object.created, |&(c, _)| c) {
            full_of[local] = Some(k as u32);
            live[local] = members[k];
        }
    }
    for child in &built.variant_children {
        let (object, parent) = (child.object as usize, child.parent as usize);
        if !live[parent] {
            continue;
        }
        let Some(full_parent) = full_of[parent] else { continue };
        let Some(theirs) = seed.variant_children.iter().find(|c| c.parent == full_parent && c.variant_object == child.variant_object) else {
            return Err(SingleObjectRefusal::VariantChildrenChanged { object: full_parent });
        };
        full_of[object] = Some(theirs.object);
        live[object] = true;
    }
    let mut order: Vec<(u32, usize)> = (0..built.objects.len()).filter(|&l| live[l]).filter_map(|l| Some((full_of[l]?, l))).collect();
    order.sort_unstable();
    for &(full, local) in &order {
        let ours = built.variant_children.iter().filter(|c| c.parent as usize == local).count();
        let theirs = seed.variant_children.iter().filter(|c| c.parent == full).count();
        if ours != theirs {
            return Err(SingleObjectRefusal::VariantChildrenChanged { object: full });
        }
        if seed.objects.get(full as usize).map(|o| o.instance.is_some()) != Some(built.objects[local].instance.is_some()) {
            return Err(SingleObjectRefusal::DrawnSetChanged { object: full });
        }
    }

    // The table, shaped as `seed`.
    let map = |local: u32| full_of.get(local as usize).copied().flatten();
    let mut objects: Vec<Halo3LevelObject> = seed.objects.iter().map(inert).collect();
    let mut lights = seed.lights.clone();
    let mut instances: Vec<ObjectInstance> = Vec::new();
    let mut instance_of: HashMap<u32, u32> = HashMap::new();
    for &(full, local) in &order {
        let source = &built.objects[local];
        let mut object = source.clone();
        object.parent = source.parent.and_then(map);
        object.root = map(source.root).unwrap_or(full);
        object.light = seed.objects[full as usize].light;
        object.instance = None;
        if let (Some(light), Some(to)) = (built.lights.get(source.light as usize), lights.get_mut(object.light as usize)) {
            *to = *light;
        }
        if let Some(instance) = source.instance.and_then(|k| built.instances.get(k as usize)) {
            let mut instance = instance.clone();
            instance.pick = PickId::object(full);
            instance.lighting = ObjectLighting::Probe(object.light);
            instance.attachments = Vec::new();
            instance_of.insert(full, instances.len() as u32);
            object.instance = Some(instances.len() as u32);
            instances.push(instance);
        }
        objects[full as usize] = object;
    }
    // A drawn child under its drawn parent, in object order, as the full
    // build attaches them.
    for &(full, _) in &order {
        let object = &objects[full as usize];
        if let (Some(parent), Some(child)) = (object.parent, object.instance)
            && let Some(&parent_instance) = instance_of.get(&parent)
        {
            instances[parent_instance as usize].attachments.push(ObjectId(child));
        }
    }
    let variant_children = built
        .variant_children
        .iter()
        .filter(|c| live[c.object as usize])
        .filter_map(|c| Some(VariantChild { object: map(c.object)?, parent: map(c.parent)?, variant_object: c.variant_object }))
        .collect();
    let family = order.iter().map(|&(full, _)| full).collect();
    let Halo3LevelObjects { definitions, models, warnings, .. } = built;
    Ok(Halo3SingleObject {
        objects: Halo3LevelObjects { objects, instances, definitions, models, lights, variant_children, warnings },
        object: Some(target as u32),
        family,
    })
}

// ---------------------------------------------------------------------------
// One object's lighting (P3-F2)

/// What Halo 3's and ODST's object lighting reads, loaded once, so one
/// moved object can be sampled again: the assembly's sampler and inputs
/// (`halo3_level_assembly_with` / `odst_level_assembly_with` load and drop
/// them), and the same per-object rule it maps over `Level::objects`
/// (`object_lighting_traced`, Ares `object_lights.cpp:178`; ODST's
/// `odst_object_lighting_traced`).
#[cfg(test)]
pub struct Halo3ObjectLightingContext {
    sampling: blam_sim::geometry::geometry_sampling::LevelSampling,
    inputs: blam_sim::render::render_objects_static_lighting::ObjectLightingInputs,
    odst: bool,
    /// What did not load.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub warnings: Vec<String>,
}

#[cfg(test)]
impl Halo3ObjectLightingContext {
    /// The sampler (the assembly's default options) and the inputs of `level`.
    #[cfg(test)]
    pub fn load(level: &Level, p: &mut dyn TagProvider) -> Self {
        use blam_sim::geometry::geometry_sampling::{SamplingOptions, level_sampling_load};
        let sampling = level_sampling_load(p, level, SamplingOptions::default());
        let inputs = blam_sim::render::render_objects_static_lighting::object_lighting_inputs_load(p, level);
        let mut warnings = sampling.warnings.clone();
        warnings.extend_from_slice(&inputs.warnings);
        Self { sampling, inputs, odst: level.scenario.game == blam_tags::game::GameId::Halo3Odst, warnings }
    }

    /// Created object `created`'s sample, as the assembly gives it.
    #[cfg(test)]
    pub fn sample(&self, level: &Level, created: u32) -> Option<Sh9Light> {
        let object = level.objects.get(created as usize)?;
        let (light, _) = if self.odst {
            blam_sim::render::render_objects_static_lighting_odst::odst_object_lighting_traced(level, &self.sampling, &self.inputs, object)
        } else {
            blam_sim::render::render_objects_static_lighting::object_lighting_traced(level, &self.sampling, &self.inputs, object)
        };
        Some(light)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::geometry::geometry_sampling::DEFAULT_LIGHTPROBE;
    use blam_sim::geometry::lightprobe_definitions::Sh9Rgb;
    use blam_tags::math::RealEulerAngles3d;
    use std::collections::{HashMap as Map, HashSet};

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4)
    }

    /// Where a lens flare part of an effect attached at marker `fx` lands
    /// (`EffectFlarePart::world_place`), on an object turned to (−y, −x, −z)
    /// at (10, 20, 30), the part pitched 65° on its location:
    /// - at `up` in Halo 3: the frame `effect_marker_list_get_marker`
    ///   (halo3.dll 0x18014FE30) builds in the object's space, up its −y,
    ///   which the placement makes the world's +x: forward (0.91, 0, 0.42),
    ///   at the object's origin;
    /// - at `up` in Halo 4: the world's frame (MCC sapien 0x140645570), up
    ///   +y: forward (0, 0.91, 0.42);
    /// - world-oriented at `fx`: the marker's place, the world's axes:
    ///   forward (0.42, 0, 0.91);
    /// - `replace` is the attachment's marker.
    ///
    /// Control: at `fx` it turns with the object: forward (−0.42, 0, −0.91),
    /// at the marker's world place (8, 19, 27).
    #[test]
    fn effect_flare_parts_land_where_the_game_makes_them() {
        use super::super::flares::EffectFlarePart;
        use blam_tags::game::GameId;
        let to_world = [0.0, -1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 10.0, 20.0, 30.0];
        // Forward along the object's +y, up its +z, at (1, 2, 3).
        let marker = ModelMarker { group: "fx".into(), region: None, permutation: None, frame: [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 3.0] };
        let objects = Halo3LevelObjects {
            objects: vec![placed_object(0, "", to_world)],
            models: vec![Halo3ObjectModel { markers: vec![marker], ..Default::default() }],
            ..Default::default()
        };
        let pitch = 65f32.to_radians();
        let (s, c) = pitch.sin_cos();
        let part = |marker: &str, world_oriented: bool| EffectFlarePart {
            flare: blam_sim::tag_files::TagRef { group: "lens_flare".into(), path: "f".into() },
            marker: marker.into(),
            lasts: false,
            scales: [false; 2],
            placement: ([0.0; 3], 0.0, pitch),
            world_oriented,
        };
        let sim = |game| crate::app::model_preview::load::rules(Some(game)).sim;
        let place = |marker: &str, world_oriented: bool, game| part(marker, world_oriented).world_place(&objects, 0, "fx", &sim(game)).expect("placed");
        let (at, forward) = place("up", false, GameId::Halo3);
        assert!(close(at, [10.0, 20.0, 30.0]) && close(forward, [s, 0.0, c]), "{at:?} {forward:?}");
        let (at, forward) = place("up", false, GameId::Halo4);
        assert!(close(at, [10.0, 20.0, 30.0]) && close(forward, [0.0, s, c]), "{at:?} {forward:?}");
        let (at, forward) = place("fx", true, GameId::Halo3);
        assert!(close(at, [8.0, 19.0, 27.0]) && close(forward, [c, 0.0, s]), "{at:?} {forward:?}");
        let (at, forward) = place("fx", false, GameId::Halo3);
        assert!(close(at, [8.0, 19.0, 27.0]) && close(forward, [-c, 0.0, -s]), "the control: {at:?} {forward:?}");
        assert_eq!(place("replace", false, GameId::Halo3), (at, forward), "replace is the attachment's marker");
    }

    #[test]
    fn transforms_compose_and_invert() {
        let a = frame(euler_basis(RealEulerAngles3d { yaw: 0.7, pitch: -0.3, roll: 1.1 }), [3.0, -2.0, 5.0], 2.0);
        let b = frame(euler_basis(RealEulerAngles3d { yaw: -1.2, pitch: 0.4, roll: 0.0 }), [1.0, 0.5, -0.25], 1.0);
        let p = [0.3, -0.7, 1.9];
        let ab = compose(&a, &b);
        assert!(close(transform_point(&ab, p), transform_point(&a, transform_point(&b, p))));
        let back = compose(&inverse(&a), &a);
        assert!(close(transform_point(&back, p), p), "a⁻¹ ∘ a is the identity");
        // Must disagree: the order matters.
        assert!(!close(transform_point(&compose(&b, &a), p), transform_point(&ab, p)));
    }

    /// The placement's matrix sends the definition's bounding offset where
    /// the engine's `bounding_sphere` puts the centre.
    #[test]
    fn a_placement_places_its_bounding_offset_as_the_engine_does() {
        let rotation = RealEulerAngles3d { yaw: 1.0, pitch: 0.25, roll: -0.5 };
        let position = RealPoint3d { x: 10.0, y: -4.0, z: 2.0 };
        let offset = RealPoint3d { x: 0.5, y: 0.25, z: 1.0 };
        let (center, radius) = blam_sim::render::render_objects_static_lighting::bounding_sphere(position, rotation, 3.0, Some((offset, 2.0)));
        let t = frame(euler_basis(rotation), position.to_array(), 3.0);
        let def = Halo3ObjectDefinition { bounding_offset: offset.to_array(), bounding_radius: 2.0, ..Default::default() };
        let sphere = world_sphere(&t, Some(&def));
        assert!(close(sphere.center, center.to_array()), "{:?} vs {:?}", sphere.center, center);
        assert!((sphere.radius - radius).abs() < 1e-4);
        // Zero rotation: forward is +x.
        let zero = frame(euler_basis(RealEulerAngles3d { yaw: 0.0, pitch: 0.0, roll: 0.0 }), [0.0; 3], 1.0);
        assert!(close(transform_point(&zero, [1.0, 0.0, 0.0]), [1.0, 0.0, 0.0]));
    }

    #[test]
    fn the_shadow_rule_follows_the_lightmap_shadow_mode() {
        use LightmapShadowMode as M;
        assert!(casts_lightmap_shadow(ObjectType::Biped, M::Default, false));
        assert!(casts_lightmap_shadow(ObjectType::Weapon, M::Default, false));
        assert!(!casts_lightmap_shadow(ObjectType::Scenery, M::Default, false), "default: units and weapons only");
        assert!(casts_lightmap_shadow(ObjectType::Scenery, M::Always, false));
        assert!(casts_lightmap_shadow(ObjectType::Crate, M::Blur, false));
        assert!(!casts_lightmap_shadow(ObjectType::Equipment, M::Always, false));
        assert!(!casts_lightmap_shadow(ObjectType::Biped, M::Never, false));
        assert!(!casts_lightmap_shadow(ObjectType::Biped, M::Always, true), "does not cast shadow wins");
    }

    fn model() -> Halo3ObjectModel {
        Halo3ObjectModel {
            render_model: "m".into(),
            lod_render_model: None,
            regions: vec![
                ("body".into(), vec!["~damaged".into(), "base".into()]),
                ("hat".into(), vec!["red".into(), "blue".into()]),
                ("gun".into(), vec!["rifle".into()]),
            ],
            markers: vec![
                ModelMarker { group: "tip".into(), region: Some(2), permutation: Some(0), frame: frame([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], [0.0, 0.0, 2.0], 1.0) },
                ModelMarker { group: "tip".into(), region: None, permutation: None, frame: frame([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], [9.0, 0.0, 0.0], 1.0) },
            ],
            missing_marker_gives_none: false,
            nodes: Vec::new(),
        }
    }

    #[test]
    fn a_variant_chooses_each_regions_permutation() {
        let m = model();
        let base = m.region_mask(None);
        assert_eq!(base.permutations, vec![Some(1), Some(0), Some(0)], "the first permutation not starting with ~");
        let variant = ModelVariantPreview {
            name: "blue".into(),
            regions: Map::from([("hat".to_owned(), "blue".to_owned()), ("body".to_owned(), "missing".to_owned())]),
            hidden_regions: HashSet::from(["gun".to_owned()]),
            muted_nodes: Vec::new(),
        };
        let mask = m.region_mask(Some(&variant));
        assert_eq!(mask.permutations, vec![None, Some(1), None], "a name the model lacks draws nothing; a hidden region nothing");
        // The marker under a drawn region wins; with the gun hidden the
        // region-free marker answers.
        assert_eq!(m.marker("tip", &base).map(|f| f[11]), Some(2.0));
        assert_eq!(m.marker("tip", &mask).map(|f| f[9]), Some(9.0));
        assert_eq!(m.marker("", &mask), Some(IDENTITY_TRANSFORM));
        // No such marker, or none under the drawn permutations: the root node,
        // as the game falls back (the control: a found marker is not the root).
        assert_eq!(m.marker("nothing", &mask), Some(IDENTITY_TRANSFORM));
        assert_ne!(m.marker("tip", &mask), Some(IDENTITY_TRANSFORM));
    }

    /// z11_valhalla's Mongoose: no placement variant, no `default model
    /// variant`, one model variant `default`, and render-model permutations
    /// out of name order (`hull_front`: major, default, medium, destroyed).
    /// The game takes the model's first variant for an empty name
    /// (`model_find_variant_by_name`), so each region draws the variant's
    /// permutation, not the region's first.
    #[test]
    fn an_empty_variant_name_takes_the_models_first_variant() {
        let m = Halo3ObjectModel {
            render_model: "mongoose".into(),
            lod_render_model: None,
            regions: vec![
                ("default".into(), vec!["default".into(), "destroyed".into()]),
                ("hull_front".into(), vec!["major".into(), "default".into(), "medium".into(), "destroyed".into()]),
            ],
            markers: Vec::new(),
            missing_marker_gives_none: false,
            nodes: Vec::new(),
        };
        let default = ModelVariantPreview {
            name: "default".into(),
            regions: Map::from([("default".to_owned(), "default".to_owned()), ("hull_front".to_owned(), "default".to_owned())]),
            hidden_regions: HashSet::new(),
            muted_nodes: Vec::new(),
        };
        let def = Halo3ObjectDefinition {
            variants: vec![default],
            variant_objects: vec![("default".into(), Vec::new())],
            change_colors: vec![vec![InitialPermutation { weight: 1.0, lower: [0.5, 0.25, 0.125], upper: [1.0; 3], variant: "default".into() }]],
            ..Default::default()
        };
        let variant = def.variant("");
        assert_eq!(variant.map(|v| v.name.as_str()), Some("default"));
        // The control: region `default` lists `default` first, so it draws
        // that either way; `hull_front` only with the variant.
        assert_eq!(m.region_mask(None).permutations, vec![Some(0), Some(0)], "without a variant: each region's first (hull_front major)");
        assert_eq!(m.region_mask(variant).permutations, vec![Some(0), Some(1)], "the variant's: hull_front default");
        // The change colour fits the chosen variant's name, not the empty one.
        assert_eq!(definition_change_colors(Some(&def), &def.variant_name(""), None), [[0.5, 0.25, 0.125], [1.0; 3], [1.0; 3], [1.0; 3]]);
        assert_eq!(definition_change_colors(Some(&def), "", None), [[1.0; 3]; 4]);
        // A name the model lacks is none (Halo 3), and a model with no
        // variants has none to take.
        assert!(def.variant("missing").is_none());
        assert!(Halo3ObjectDefinition::default().variant("").is_none());
        // Reach and Halo 4 retry a name the model lacks with the default variant
        // (here empty: the first). The control: a name it has is still that
        // one, and a default it lacks too stays none.
        let h4 = Halo3ObjectDefinition { unknown_variant_takes_default: true, ..def.clone() };
        assert_eq!(h4.variant("missing").map(|v| v.name.as_str()), Some("default"));
        assert_eq!(h4.variant("default").map(|v| v.name.as_str()), Some("default"));
        let h4_bad_default = Halo3ObjectDefinition { default_variant: "gone".into(), ..h4 };
        assert!(h4_bad_default.variant("missing").is_none());
        assert!(h4_bad_default.variant("").is_none());
        // A `default model variant` the object names wins over the first.
        let named = Halo3ObjectDefinition {
            default_variant: "second".into(),
            variants: ["first", "second"].map(|name| ModelVariantPreview { name: name.into(), regions: Map::new(), hidden_regions: HashSet::new(), muted_nodes: Vec::new() }).into(),
            ..Default::default()
        };
        assert_eq!(named.variant("").map(|v| v.name.as_str()), Some("second"));
    }

    #[test]
    fn a_child_takes_its_ultimate_parents_lighting_constants() {
        let sky = Sh9Light { sh: Sh9Rgb(DEFAULT_LIGHTPROBE), dominant_direction: [0.0, 0.6, 0.8], dominant_intensity: [1.0; 3], contrast: 5.0 };
        let light = Halo3ObjectLight::new(sky);
        assert_eq!(light.constants, ravi_constants(&sky, 1.0));
        assert!(close(light.shadow_direction, [0.0, -0.6, -0.8]), "{:?}", light.shadow_direction);
        // A light from below still throws its shadow down.
        let below = Halo3ObjectLight::new(Sh9Light { dominant_direction: [0.0, 0.0, -1.0], ..sky });
        assert!(below.shadow_direction[2] <= -0.1);
        // Never sampled: straight down.
        let none = Halo3ObjectLight::new(Sh9Light::default_sample());
        assert!(close(none.shadow_direction, [0.0, 0.0, -1.0]));
        let objects = Halo3LevelObjects { lights: vec![light, none], ..Default::default() };
        let bytes = objects.lighting_buffer();
        assert_eq!(bytes.len(), 2 * LIGHT_RECORD_BYTES);
        let word = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!(word(0), DEFAULT_LIGHTPROBE[0][0], "constant 0 is (r0, g0, b0, 0)");
        assert_eq!((word(10 * 4 + 1), word(10 * 4 + 3)), (0.6, 1.0), "then (dominant direction, 1)");
    }

    #[test]
    fn change_colors_take_the_placement_then_the_definition() {
        let mut p = Placement {
            kind: ObjectType::Biped,
            definition: None,
            name: None,
            position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 },
            rotation: RealEulerAngles3d { yaw: 0.0, pitch: 0.0, roll: 0.0 },
            scale: 0.0,
            flags: Default::default(),
            stored_can_attach: BspMask::EMPTY,
            manual_bsps: BspMask::EMPTY,
            origin_bsp: None,
            unique_id: 0,
            source: Default::default(),
            editor_folder: None,
            parent: None,
            variant: None,
            change_colors: None,
            device: None,
            multiplayer: None,
            id_source: None,
            bsp_policy: Default::default(),
            block_index: 0,
            bounds: None,
        };
        let def = Halo3ObjectDefinition {
            change_colors: vec![vec![
                InitialPermutation { weight: 1.0, lower: [0.5, 0.0, 0.0], upper: [0.5, 0.0, 0.0], variant: "red".into() },
                InitialPermutation { weight: 1.0, lower: [0.0, 0.5, 0.0], upper: [0.0, 0.5, 0.0], variant: String::new() },
            ]],
            ..Default::default()
        };
        assert_eq!(object_change_colors(&p, Some(&def), "red")[0], [0.5, 0.0, 0.0]);
        assert_eq!(object_change_colors(&p, Some(&def), "blue")[0], [0.0, 0.5, 0.0], "a permutation for another variant is skipped");
        assert_eq!(object_change_colors(&p, Some(&def), "blue")[1], [1.0; 3]);
        let white = blam_tags::math::RealRgbColor { red: 0.1, green: 0.2, blue: 0.3 };
        p.change_colors = Some([white; 4]);
        assert_eq!(object_change_colors(&p, Some(&def), "red")[0], [0.1, 0.2, 0.3], "the placement's colours win");
    }

    /// zanzibar's container (`crate_tech_semi_short_closed`, `crates[48]`,
    /// no active change colours): its primary colour has three permutations
    /// of weight 0.33, red, green and blue. At its position the game's seed
    /// (`object_set_initial_change_colors`) reaches 0.518 of the weights,
    /// the second, green (Sapien's olive container), placed 0.075 of the
    /// way between its bounds; we took the first's lower bound, red.
    /// Controls: at the origin the seed is 0, the first; a definition that
    /// does not seed (another game) keeps the first fitting lower bound.
    #[test]
    fn change_colors_are_picked_by_the_placements_position() {
        let flat = |c: [f32; 3]| InitialPermutation { weight: 0.33, lower: c, upper: c, variant: String::new() };
        let red = [0.525_49, 0.266_667, 0.266_667];
        let green = InitialPermutation { lower: [0.329_412, 0.474_51, 0.262_745], upper: [0.341_176, 0.482_353, 0.278_431], ..flat([0.0; 3]) };
        let blue = [0.262_745, 0.325_49, 0.447_059];
        let mut def = Halo3ObjectDefinition { change_colors: vec![vec![flat(red), green.clone(), flat(blue)]], seeded_change_colors: true, ..Default::default() };
        let at = [-3.392_881_6, -25.074_514, 2.119_607];
        let picked = definition_change_colors(Some(&def), "", Some(at))[0];
        let expected = blam_sim::objects::object_change_colors_halo2::rgb_colors_interpolate(green.lower, green.upper, 0.074_514_39, true, false);
        assert!(picked.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-4), "green: {picked:?} vs {expected:?}");
        assert!(picked[1] > picked[0] && picked[1] > picked[2], "olive: {picked:?}");
        // The pick goes through HSV and back, so a picked red comes back
        // within float rounding, not bit for bit.
        let zero_seed = definition_change_colors(Some(&def), "", Some([0.0; 3]))[0];
        assert!(zero_seed.iter().zip(red).all(|(a, b)| (a - b).abs() < 1e-5), "control: a zero seed takes the first: {zero_seed:?}");
        assert_eq!(definition_change_colors(Some(&def), "", Some(at))[1], [1.0; 3], "no second colour: white");
        def.seeded_change_colors = false;
        assert_eq!(definition_change_colors(Some(&def), "", Some(at))[0], red, "control: an unseeded definition");
        // Only the permutations that fit count: one for another variant is
        // skipped, and the last that fits is taken when the seed passes it.
        let mut other = flat(blue);
        other.variant = "other".into();
        let only_red = Halo3ObjectDefinition { change_colors: vec![vec![flat(red), other]], seeded_change_colors: true, ..Default::default() };
        let picked = definition_change_colors(Some(&only_red), "", Some(at))[0];
        assert!(picked.iter().zip(red).all(|(a, b)| (a - b).abs() < 1e-5), "only red fits: {picked:?}");
    }

    #[test]
    fn the_nearest_cubemap_of_the_cluster_wins() {
        use blam_sim::cubemaps::cubemap::ClusterCubemap;
        let entry = |x: f32, bitmap: u16| ClusterCubemap { position: RealPoint3d { x, y: 0.0, z: 0.0 }, scenario_cubemap_index: bitmap + 10, cubemap_bitmap_index: bitmap };
        let lists = ClusterCubemaps { clusters: vec![vec![entry(0.0, 0), entry(10.0, 1)], vec![]], assigned: Vec::new(), dropped: 0 };
        assert_eq!(nearest_cluster_cubemap(&lists, 0, [7.0, 0.0, 0.0]), Some((1, 11)));
        assert_eq!(nearest_cluster_cubemap(&lists, 0, [2.0, 0.0, 0.0]), Some((0, 10)));
        assert_eq!(nearest_cluster_cubemap(&lists, 0, [5.0, 0.0, 0.0]), Some((0, 10)), "a tie keeps the first");
        assert_eq!(nearest_cluster_cubemap(&lists, 1, [0.0; 3]), None, "an empty list gives none");
    }

    /// H3-TOWERSHADOW: a crate storing no radius whose Havok component holds
    /// more than one rigid body takes the physics bounding sphere
    /// ([`crate_physics_spheres`]). 010_jungle's `plant_tree_palm` placed
    /// `create at rest` (nine bodies on nine nodes, ragdoll joints, so nine
    /// Havok bodies): its sphere is no longer the model's `model object data`
    /// sphere, it holds the palm's origin, and its radius stays within the
    /// tree's size. Control: riverworld's antennae mast (one body, node −1)
    /// keeps the model's sphere (radius 2.042).
    #[test]
    fn a_multi_body_crate_takes_the_physics_bounding_sphere() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::physics::havok_broadphase_halo3::havok_bodies;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let jungle = tags.join("levels/solo/010_jungle/010_jungle.scenario");
        if !jungle.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &jungle);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        // 010_jungle's palms stand in BSPs its first zone set (`set_null`)
        // leaves out: zone set 24, `all`.
        let load = |scenario: &str, selection: Option<blam_sim::scenario::scenario_zone_sets::BspSelection>| {
            let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo3, &definitions);
            let level = level_load(&mut provider, scenario, selection, &CreationOptions::default()).expect("the level loads");
            let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &mut provider);
            (level, objects)
        };
        let (level, objects) = load("levels\\solo\\010_jungle\\010_jungle", Some(blam_sim::scenario::scenario_zone_sets::BspSelection::ZoneSet(24)));
        for w in objects.warnings.iter().filter(|w| w.starts_with("crate ")) {
            println!("  warning: {w}");
        }
        // Placements of the palm in the scenario, created or not.
        let placed: Vec<(usize, bool)> = level
            .scenario
            .placements
            .iter()
            .enumerate()
            .filter(|(_, p)| p.definition.as_ref().is_some_and(|d| d.path.to_ascii_lowercase().ends_with("plant_tree_palm")))
            .map(|(k, p)| (k, p.flags.create_at_rest))
            .collect();
        println!("010_jungle plant_tree_palm placements (index, create at rest): {placed:?}");
        // Created crates storing no radius whose Havok component holds more
        // than one body, placed `create at rest`.
        let multi: Vec<usize> = (0..objects.objects.len())
            .filter(|&i| {
                let o = &objects.objects[i];
                o.parent.is_none()
                    && o.kind == ObjectType::Crate
                    && objects.definition_of(i).and_then(|d| d.crate_physics.as_deref()).is_some_and(|physics| havok_bodies(&physics.model, |_| true).len() > 1)
                    && level.scenario.placements.get(o.placement as usize).is_some_and(|p| p.flags.create_at_rest)
            })
            .collect();
        for &i in &multi {
            println!("  multi-body crate {i}: {}", objects.definition_of(i).map_or("", |d| d.tag.path.as_str()));
        }
        let palms: Vec<usize> = multi.iter().copied().filter(|&i| objects.definition_of(i).is_some_and(|d| d.tag.path.to_ascii_lowercase().ends_with("plant_tree_palm"))).collect();
        for &i in &palms {
            let o = &objects.objects[i];
            let definition = objects.definition_of(i).expect("checked");
            let physics = &definition.crate_physics.as_deref().expect("a crate storing no radius reads its physics model").model;
            let bodies = havok_bodies(physics, |_| true);
            let model_sphere = world_sphere(&o.transform, Some(definition));
            let origin = [o.transform[9], o.transform[10], o.transform[11]];
            let to_origin = length3(std::array::from_fn(|k| origin[k] - o.sphere.center[k]));
            println!(
                "palm {i} at {origin:?}: {} Havok bodies; physics sphere {:?} r {:.4}; model sphere {:?} r {:.4}",
                bodies.len(),
                o.sphere.center,
                o.sphere.radius,
                model_sphere.center,
                model_sphere.radius
            );
            assert_eq!(bodies.len(), 9, "nine nodes joined by ragdoll constraints make nine Havok bodies");
            assert!((o.sphere.radius - model_sphere.radius).abs() > 1e-3 || length3(std::array::from_fn(|k| o.sphere.center[k] - model_sphere.center[k])) > 1e-3, "the physics sphere replaced the model's");
            assert!(to_origin < o.sphere.radius, "the sphere holds the palm's origin");
            assert!(o.sphere.radius > 0.5 && o.sphere.radius < 4.0 * model_sphere.radius.max(1.0), "radius {} within the tree's size", o.sphere.radius);
        }
        // Control: the mast's one Havok body leaves the model's sphere.
        let (_, river) = load("levels\\multi\\riverworld\\riverworld", None);
        let mast = (0..river.objects.len())
            .find(|&i| river.definition_of(i).is_some_and(|d| d.tag.path.ends_with("antennae_mast")) && river.objects[i].parent.is_none())
            .expect("riverworld places the antennae mast");
        let o = &river.objects[mast];
        let definition = river.definition_of(mast).expect("checked");
        let physics = &definition.crate_physics.as_deref().expect("the mast stores no radius").model;
        assert_eq!(havok_bodies(physics, |_| true).len(), 1, "one object-space body");
        let model_sphere = world_sphere(&o.transform, Some(definition));
        println!("mast: sphere {:?} r {:.4}", o.sphere.center, o.sphere.radius);
        assert_eq!(o.sphere, model_sphere);
        assert!((o.sphere.radius - 2.0424).abs() < 1e-3);
    }

    /// Guardian's objects: every created object but sound scenery gets a
    /// record; roots sit at their placement; drawn objects have a model and
    /// a region drawn; with stored probes as the lighting, the constants are
    /// the probes' (and differ from the default sample's somewhere).
    #[test]
    fn guardian_objects_take_their_placements_models_and_probes() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::render::render_objects_static_lighting::stored_object_probe;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/guardian/guardian.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\guardian\\guardian", None, &CreationOptions::default()).expect("guardian loads");
        let lighting: Vec<Sh9Light> = level.objects.iter().map(|o| stored_object_probe(&level, o).unwrap_or_else(Sh9Light::default_sample)).collect();
        let inputs = Halo3ObjectInputs { lighting: &lighting, cubemaps: &[] };
        let objects = halo3_level_objects(&level, &inputs, &mut provider);
        let sound = level.objects.iter().filter(|o| level.scenario.placements[o.placement as usize].kind == ObjectType::SoundScenery).count();
        let devices = objects.objects.iter().filter(|o| o.device.is_some()).count();
        let clustered = objects.objects.iter().filter(|o| o.cluster.is_some()).count();
        let casters = objects.objects.iter().filter(|o| o.casts_shadow).count();
        println!(
            "guardian: {} created ({sound} sound scenery), {} objects, {} drawn, {} definitions, {} models, {devices} devices, {clustered} in a cluster, {casters} casters, {} warnings",
            level.objects.len(),
            objects.objects.len(),
            objects.instances.len(),
            objects.definitions.len(),
            objects.models.len(),
            objects.warnings.len()
        );
        for w in objects.warnings.iter().take(5) {
            println!("  warning: {w}");
        }
        assert_eq!(objects.objects.len() - objects.variant_children.len(), level.objects.len() - sound, "each placed object, then its variant children");
        assert!(objects.variant_children.iter().all(|c| objects.objects[c.object as usize].placement == u32::MAX));
        assert!(!objects.instances.is_empty(), "guardian draws objects");
        for (i, o) in objects.objects.iter().enumerate() {
            assert!(o.transform.iter().all(|v| v.is_finite()), "object {i}");
            if o.placement == u32::MAX {
                continue;
            }
            let p = &level.scenario.placements[o.placement as usize];
            if p.parent.is_none() {
                assert!(close([o.transform[9], o.transform[10], o.transform[11]], p.position.to_array()), "a root sits at its placement");
            }
        }
        let drawn_regions = objects.instances.iter().filter(|i| i.regions.permutations.iter().any(Option::is_some)).count();
        assert!(drawn_regions * 10 >= objects.instances.len() * 9, "{drawn_regions} of {} draw a region", objects.instances.len());
        assert!(clustered * 10 >= objects.objects.len() * 8, "{clustered} of {} found a cluster", objects.objects.len());
        let mut from_probes = 0;
        for o in &objects.objects {
            let light = &objects.lights[o.light as usize];
            let root = &objects.objects[o.root as usize];
            assert_eq!(light.constants, ravi_constants(&lighting[root.created as usize], 1.0));
            if light.sample != Sh9Light::default_sample() {
                from_probes += 1;
            }
        }
        println!("guardian: {from_probes} objects lit by a stored probe");
        assert!(from_probes > 0, "the lighting must come from the inputs, not the default");
    }

    /// A provider holding no tags (definitions come from the tables).
    struct NoTags;

    impl TagProvider for NoTags {
        fn game(&self) -> blam_tags::game::GameId {
            blam_tags::game::GameId::Halo3
        }

        fn read_tag(&mut self, _group: &str, path: &str) -> Result<blam_tags::TagFile, blam_sim::tag_files::TagLoadError> {
            Err(blam_sim::tag_files::TagLoadError::NotFound(path.into()))
        }
    }

    /// A placed vehicle of definition (and model) `definition`.
    pub(super) fn placed_object(definition: u32, variant: &str, transform: [f32; 12]) -> Halo3LevelObject {
        Halo3LevelObject {
            created: 0,
            placement: 0,
            kind: ObjectType::Vehicle,
            definition: Some(definition),
            model: Some(definition),
            name: None,
            variant: variant.into(),
            regions: RegionMask::default(),
            change_colors: [[1.0; 3]; 4],
            transform,
            sphere: BoundingSphere { center: [transform[9], transform[10], transform[11]], radius: 1.0 },
            parent: None,
            root: 0,
            bsps: BspMask::EMPTY,
            cluster: None,
            device: None,
            light: 0,
            casts_shadow: false,
            cubemap: None,
            fade: FadeRange::default(),
            instance: None,
            pose: None,
        }
    }

    fn translation_of(m: &[f32; 12]) -> [f32; 3] {
        [m[9], m[10], m[11]]
    }

    /// `object_create_children`: the variant the object takes (empty: the
    /// default) creates each of its `objects`, attached by the child marker
    /// to the parent's marker; a variant with no objects, or one the model
    /// lacks, creates none; a variant naming its own object stops at the
    /// depth cap.
    #[test]
    fn a_variant_creates_its_children_at_the_parents_marker() {
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let turret_ref = TagRef { group: "vehicle".into(), path: "turret".into() };
        let loop_ref = TagRef { group: "scenery".into(), path: "loop".into() };
        let marker = |group: &str, at: [f32; 3]| ModelMarker { group: group.into(), region: None, permutation: None, frame: frame(identity, at, 1.0) };
        let model = |name: &str, markers: Vec<ModelMarker>| Halo3ObjectModel { render_model: name.into(), lod_render_model: None, regions: Vec::new(), markers, missing_marker_gives_none: false, nodes: Vec::new() };
        let child = |r: &TagRef, marker: &str| VariantObject { parent_marker: "turret".into(), child_marker: marker.into(), child_variant: String::new(), child: r.clone() };
        let hog = Halo3ObjectDefinition {
            model: Some(0),
            default_variant: "default".into(),
            variant_objects: vec![
                ("no_turret".into(), Vec::new()),
                ("default".into(), vec![child(&turret_ref, "")]),
                ("based".into(), vec![child(&turret_ref, "base")]),
            ],
            ..Default::default()
        };
        let gun = Halo3ObjectDefinition { model: Some(1), variant_objects: vec![("default".into(), Vec::new())], ..Default::default() };
        let looped = Halo3ObjectDefinition { model: Some(2), variant_objects: vec![("default".into(), vec![child(&loop_ref, "")])], ..Default::default() };
        assert_eq!(hog.variant_index(""), Some(1), "empty takes the default variant by name");
        assert_eq!(looped.variant_index(""), Some(0), "no default name: the first variant");
        assert_eq!(hog.variant_index("missing"), None);
        let mut tables = Tables {
            definitions: vec![hog, gun, looped],
            models: vec![
                model("hull", vec![marker("turret", [-1.0, 0.0, 1.5])]),
                model("gun", vec![marker("base", [0.0, 0.0, 0.25])]),
                model("loop", vec![marker("turret", [0.0, 0.0, 1.0])]),
            ],
            ..Default::default()
        };
        tables.by_definition.insert(turret_ref, Some(1));
        tables.by_definition.insert(loop_ref, Some(2));
        // A quarter turn of yaw, at (10, 0, 0): x goes to +y.
        let yawed = frame([[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]], [10.0, 0.0, 0.0], 1.0);
        let mut objects = vec![placed_object(0, "", yawed), placed_object(0, "based", yawed), placed_object(0, "no_turret", yawed), placed_object(0, "missing", yawed)];
        let children = create_variant_children(&mut objects, &mut tables, &mut NoTags);
        assert_eq!(children.len(), 2, "the default and `based` variants make a turret each; `no_turret` and a missing variant none");
        assert_eq!(objects.len(), 6);
        assert_eq!(children[0], VariantChild { object: 4, parent: 0, variant_object: 0 });
        assert_eq!(children[1], VariantChild { object: 5, parent: 1, variant_object: 0 });
        let turret = &objects[4];
        assert_eq!((turret.kind, turret.definition, turret.model, turret.parent), (ObjectType::Vehicle, Some(1), Some(1), Some(0)));
        assert_eq!((turret.created, turret.placement), (u32::MAX, u32::MAX), "no placement made it");
        // The hull's marker (-1, 0, 1.5) turned a quarter: (10, -1, 1.5).
        assert!(close(translation_of(&turret.transform), [10.0, -1.0, 1.5]), "{:?}", translation_of(&turret.transform));
        assert!(close([turret.transform[0], turret.transform[1], turret.transform[2]], [0.0, 1.0, 0.0]), "it turns with its parent");
        // Must disagree: not at the parent's origin.
        assert!(!close(translation_of(&turret.transform), translation_of(&yawed)));
        // By its `base` marker, 0.25 up its own z: its origin sits 0.25 below.
        assert!(close(translation_of(&objects[5].transform), [10.0, -1.0, 1.25]), "{:?}", translation_of(&objects[5].transform));

        let mut objects = vec![placed_object(2, "", IDENTITY_TRANSFORM)];
        let children = create_variant_children(&mut objects, &mut tables, &mut NoTags);
        assert_eq!(children.len(), usize::from(MAX_VARIANT_CHILD_DEPTH), "a self-naming variant stops at the cap");
        assert!(close(translation_of(&objects[4].transform), [0.0, 0.0, 4.0]), "each a marker above the last");
    }

    /// `object_get_function_value` at rest on a level's objects: a name
    /// the definition's functions make reads their value (a constant curve
    /// its constant), a powered seat nobody sits in reads 0 and off, `""`
    /// reads 1; a model variant's child asks its parent for a name it does
    /// not answer, and a placed object with no such name reads 0 (control).
    #[test]
    fn level_objects_read_their_functions_at_rest_and_children_ask_their_parent() {
        use blam_sim::objects::object_functions::halo3_test_functions;
        let parent = Halo3ObjectDefinition {
            functions: Some(std::sync::Arc::new(halo3_test_functions(*b"vehi", 1, &[("", "lamp", 0.7), ("driver_seat_power", "engine_glow", 0.0)]))),
            ..Default::default()
        };
        let child = Halo3ObjectDefinition { functions: Some(std::sync::Arc::new(halo3_test_functions(*b"vehi", 0, &[]))), ..Default::default() };
        let mut objects = Halo3LevelObjects { definitions: vec![parent, child], ..Default::default() };
        objects.objects.push(placed_object(0, "", IDENTITY_TRANSFORM));
        let mut turret = placed_object(1, "", IDENTITY_TRANSFORM);
        turret.parent = Some(0);
        objects.objects.push(turret.clone());
        // The same child placed by the scenario, not created with a parent.
        objects.objects.push(turret);
        objects.variant_children.push(VariantChild { object: 1, parent: 0, variant_object: 0 });
        let near = |(value, on): (f32, bool), want: f32| on && (value - want).abs() < 1e-6;
        assert!(near(objects.function_at_rest(0, "lamp", 2.0), 0.7), "{:?}", objects.function_at_rest(0, "lamp", 2.0));
        assert_eq!(objects.function_at_rest(0, "driver_seat_power", 2.0), (0.0, false), "a parked vehicle");
        assert_eq!(objects.function_at_rest(0, "engine_glow", 2.0), (0.0, false), "a constant 0 curve");
        assert_eq!(objects.function_at_rest(0, "", 2.0), (1.0, true));
        assert!(near(objects.function_at_rest(1, "lamp", 2.0), 0.7), "the variant's child asks its parent");
        assert_eq!(objects.function_at_rest(2, "lamp", 2.0), (0.0, false), "control: a placed child does not");
        assert_eq!(objects.function_at_rest(1, "can_blink", 2.0), (1.0, true), "its own unit part answers first");
        let values = objects.function_values_at_rest(1, &["lamp".to_owned()], 2.0);
        assert!((values["lamp"] - 0.7).abs() < 1e-6);
    }

    /// Riverworld (F11-OBJECTS, the user's app test): each warthog makes
    /// the turret its variant names, a vehicle at its `turret` marker, drawn
    /// as its child and lit by it; the banshee's attachments all name a
    /// scale (its antigrav light on `driver_seat_power`), so no light comes
    /// from a parked banshee, nor from any attachment naming a scale
    /// (`light_update`); the man cannon's effect attachment is on (control).
    #[test]
    fn riverworld_warthogs_carry_their_turrets_and_banshees_rest_dark() {
        use super::super::lights::{LightSource, OBJECT_FUNCTION_TIME, halo3_level_lights};
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\riverworld\\riverworld", None, &CreationOptions::default()).expect("riverworld loads");
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &mut provider);
        let path_of = |i: usize| objects.definition_of(i).map(|d| d.tag.path.to_ascii_lowercase()).unwrap_or_default();
        let hogs: Vec<usize> = (0..objects.objects.len()).filter(|&i| path_of(i) == "objects\\vehicles\\warthog\\warthog").collect();
        println!(
            "riverworld: {} objects, {} warthogs, {} variant children: {:?}",
            objects.objects.len(),
            hogs.len(),
            objects.variant_children.len(),
            objects.variant_children.iter().map(|c| path_of(c.object as usize)).collect::<Vec<_>>()
        );
        assert!(!hogs.is_empty(), "riverworld places warthogs");
        let mut turrets = 0;
        for &hog in &hogs {
            let parent = &objects.objects[hog];
            let wants = objects.definition_of(hog).map_or(0, |d| d.variant_children(&parent.variant).len());
            let made: Vec<&VariantChild> = objects.variant_children.iter().filter(|c| c.parent as usize == hog).collect();
            assert_eq!(made.len(), wants, "warthog {hog} (variant {:?})", parent.variant);
            for c in made {
                turrets += 1;
                let child = &objects.objects[c.object as usize];
                assert!(path_of(c.object as usize).starts_with("objects\\vehicles\\warthog\\turrets\\"), "{}", path_of(c.object as usize));
                assert_eq!(child.kind, ObjectType::Vehicle);
                assert_eq!((child.parent, child.root), (Some(hog as u32), hog as u32));
                let at = objects.marker_frame(hog, "turret").expect("the warthog has its turret marker");
                assert!((0..12).all(|k| (child.transform[k] - at[k]).abs() < 1e-4), "no child marker: the turret's origin is the marker");
                assert!(length3(std::array::from_fn(|k| child.transform[9 + k] - parent.transform[9 + k])) > 0.1, "the turret sits off the warthog's origin");
                let (Some(own), Some(theirs)) = (child.instance, parent.instance) else { panic!("both draw") };
                assert!(objects.instances[theirs as usize].attachments.contains(&ObjectId(own)), "drawn as the warthog's child");
                assert_eq!(objects.lights[child.light as usize].sample, objects.lights[parent.light as usize].sample, "lit by its ultimate parent");
            }
        }
        assert!(turrets > 0, "some warthog makes its turret");

        let banshee = objects.definitions.iter().find(|d| d.tag.path.eq_ignore_ascii_case("objects\\vehicles\\banshee\\banshee")).expect("riverworld places a banshee");
        let antigrav = banshee.attachments.iter().find(|a| a.kind.group == "light").expect("the banshee attaches its antigrav light");
        assert_eq!(antigrav.primary_scale, "driver_seat_power");
        assert!(banshee.attachments.iter().all(|a| !a.primary_scale.is_empty()), "every banshee attachment names a scale");
        let banshees: Vec<usize> = (0..objects.objects.len()).filter(|&i| path_of(i) == "objects\\vehicles\\banshee\\banshee").collect();
        assert!(!banshees.is_empty());
        for &b in &banshees {
            assert_eq!(objects.function_at_rest(b, "driver_seat_power", OBJECT_FUNCTION_TIME), (0.0, false), "a parked banshee's antigrav reads 0");
            assert_eq!(objects.function_at_rest(b, "alive", OBJECT_FUNCTION_TIME), (1.0, true), "control: it is alive");
        }
        let cannons: Vec<usize> = (0..objects.objects.len()).filter(|&i| path_of(i).ends_with("fx\\man_cannon\\man_cannon")).collect();
        assert!(!cannons.is_empty(), "riverworld places man cannons");
        let cannon = objects.definition_of(cannons[0]).expect("a definition");
        let effect = cannon.attachments.iter().find(|a| a.kind.group == "effect").expect("the man cannon attaches its effect");
        assert_eq!(objects.function_at_rest(cannons[0], &effect.primary_scale, OBJECT_FUNCTION_TIME), (1.0, true), "control: the man cannon's effect is on");

        let lights = halo3_level_lights(&level, &[], Some(&objects), &mut provider);
        let scaled = lights
            .lights
            .iter()
            .filter(|l| match l.source {
                LightSource::Object { object, attachment } => objects
                    .definition_of(object as usize)
                    .and_then(|d| d.attachments.get(attachment as usize))
                    .is_some_and(|a| objects.function_at_rest(object as usize, &a.primary_scale, OBJECT_FUNCTION_TIME).0 <= 0.0),
                _ => false,
            })
            .count();
        let attached = lights.lights.iter().filter(|l| matches!(l.source, LightSource::Object { .. })).count();
        println!("riverworld: {} lights, {attached} from object attachments, {scaled} of them scaled off", lights.lights.len());
        assert_eq!(scaled, 0, "a light whose primary scale reads 0 at rest gives no light");
        let banshee_lights = lights.lights.iter().filter(|l| matches!(l.source, LightSource::Object { object, .. } if banshees.contains(&(object as usize)))).count();
        assert_eq!(banshee_lights, 0, "no parked banshee lights its antigrav");
    }
}

/// P3-F2: one placement's objects built alone agree with the full build.
#[cfg(test)]
mod single_object_tests {
    use super::*;
    use crate::app::model_preview::next::level::provider::SourceProvider;
    use blam_tags::game::GameId;

    /// A kit level and its provider; `None` (skipped) without the kit.
    fn kit_level(game: GameId, scenario: &str) -> Option<(Level, SourceProvider)> {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("a kit"), &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, game, &definitions);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
        Some((level, provider))
    }

    /// Standoff (`bunkerworld`) parents its three satellite dishes to the
    /// sky by name, each at its own marker (`dish_00`, `dish_01`,
    /// `dish_03`; the game attaches each object at its own `parent
    /// marker`, Ares `object_placement.cpp:798`): three places in the
    /// distance. The disagreeing case: the sky's marker frames differ, so
    /// one frame per sky would have stacked them.
    #[test]
    fn standoffs_dishes_stand_at_their_own_sky_markers() {
        let Some((level, mut provider)) = kit_level(GameId::Halo3, "levels\\dlc\\bunkerworld\\bunkerworld") else { return };
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &mut provider);
        let dishes: Vec<&Halo3LevelObject> = objects
            .objects
            .iter()
            .filter(|o| {
                level.scenario.placements.get(o.placement as usize).and_then(|p| p.definition.as_ref()).is_some_and(|d| d.path.contains("bunkerworld\\sky\\dish\\"))
            })
            .collect();
        assert_eq!(dishes.len(), 3, "three dishes");
        let at: Vec<[f32; 3]> = dishes.iter().map(|o| [o.transform[9], o.transform[10], o.transform[11]]).collect();
        for i in 0..3 {
            for j in i + 1..3 {
                let d = ((at[i][0] - at[j][0]).powi(2) + (at[i][1] - at[j][1]).powi(2)).sqrt();
                assert!(d > 100.0, "dishes {i} and {j} stand apart: {at:?}");
            }
        }
    }

    /// A record without its instance slot (local in a single build).
    fn record(o: &Halo3LevelObject) -> String {
        format!("{:?}", Halo3LevelObject { instance: None, ..o.clone() })
    }

    /// Every family object of `single` equals `full`'s (record, light, and
    /// drawn instance with its attachments in `full`'s slots); every other
    /// object is inert; the instances are the family's drawn ones. The
    /// family's size.
    fn check_family(single: &Halo3SingleObject, full: &Halo3LevelObjects) -> usize {
        assert_eq!(single.objects.objects.len(), full.objects.len(), "shaped as the loaded table");
        let slots = single.instance_slots(full);
        for &f in &single.family {
            let (ours, theirs) = (&single.objects.objects[f as usize], &full.objects[f as usize]);
            assert_eq!(record(ours), record(theirs), "object {f}");
            assert_eq!(single.objects.lights[ours.light as usize], full.lights[theirs.light as usize], "object {f}'s light");
            assert_eq!(ours.instance.is_some(), theirs.instance.is_some(), "object {f} draws in both or neither");
            if let (Some(k), Some(slot)) = (ours.instance, theirs.instance) {
                assert_eq!(slots[k as usize], slot);
                let mut instance = single.objects.instances[k as usize].clone();
                for a in &mut instance.attachments {
                    a.0 = slots[a.0 as usize];
                }
                assert_eq!(format!("{instance:?}"), format!("{:?}", full.instances[slot as usize]), "object {f}'s instance");
            }
        }
        for (i, o) in single.objects.objects.iter().enumerate() {
            if single.family.binary_search(&(i as u32)).is_err() {
                assert!(o.definition.is_none() && o.model.is_none() && o.instance.is_none(), "object {i} is inert");
            }
        }
        let drawn = single.family.iter().filter(|&&f| single.objects.objects[f as usize].instance.is_some()).count();
        assert_eq!(single.objects.instances.len(), drawn, "only the family's drawn objects");
        single.family.len()
    }

    /// Up to 96 placements of `scenario` (those with children first), each
    /// built alone, agree with the full build; another placement's build
    /// leaves this one inert and draws elsewhere (must disagree).
    fn single_builds_agree(game: GameId, scenario: &str) {
        let Some((level, mut provider)) = kit_level(game, scenario) else { return };
        let inputs = Halo3ObjectInputs::default();
        let full = halo3_level_objects(&level, &inputs, &mut provider);
        let placed: Vec<usize> = (0..full.objects.len()).filter(|&i| full.objects[i].created != u32::MAX).collect();
        let mut chosen: Vec<usize> = placed.iter().copied().filter(|&i| halo3_object_family(&full, i as u32).len() > 1).take(32).collect();
        chosen.extend(placed.iter().copied().step_by((placed.len() / 64).max(1)).take(64));
        chosen.sort_unstable();
        chosen.dedup();
        let (mut families, mut members) = (0, 0);
        for &i in &chosen {
            let single = halo3_single_object(ObjectsLevel::of(&level), &inputs, full.objects[i].placement, &full, &mut provider).unwrap_or_else(|e| panic!("{scenario} object {i}: {e}"));
            assert_eq!(single.object, Some(i as u32));
            assert_eq!(single.family, halo3_object_family(&full, i as u32), "object {i}: the family is what moves with it");
            members += check_family(&single, &full);
            families += usize::from(single.family.len() > 1);
        }
        println!("{scenario}: {} objects, {} placed, {} built alone ({members} family objects, {families} with children)", full.objects.len(), placed.len(), chosen.len());
        assert!(!chosen.is_empty(), "{scenario} places objects");

        let drawn: Vec<usize> = placed.iter().copied().filter(|&i| full.objects[i].instance.is_some()).collect();
        let a = drawn[0];
        let a_transform = full.instances[full.objects[a].instance.expect("draws") as usize].transform;
        let b = drawn
            .iter()
            .copied()
            .find(|&b| !halo3_object_family(&full, b as u32).contains(&(a as u32)) && full.objects[b].transform != full.objects[a].transform)
            .expect("two drawn objects apart");
        let theirs = halo3_single_object(ObjectsLevel::of(&level), &inputs, full.objects[b].placement, &full, &mut provider).expect("builds");
        assert!(theirs.objects.objects[a].instance.is_none() && theirs.objects.objects[a].definition.is_none(), "another placement's build leaves this one inert");
        let k = theirs.objects.objects[b].instance.expect("b draws");
        assert_ne!(theirs.objects.instances[k as usize].transform, a_transform, "another placement's build draws elsewhere");
    }

    #[test]
    fn halo3_single_builds_agree_with_the_level_build() {
        single_builds_agree(GameId::Halo3, "levels\\multi\\riverworld\\riverworld");
    }

    #[test]
    fn odst_single_builds_agree_with_the_level_build() {
        single_builds_agree(GameId::Halo3Odst, "levels\\atlas\\sc100\\sc100");
    }

    #[test]
    fn reach_single_builds_agree_with_the_level_build() {
        single_builds_agree(GameId::HaloReach, "levels\\multi\\35_island\\35_island");
    }

    #[test]
    fn halo4_single_builds_agree_with_the_level_build() {
        single_builds_agree(GameId::Halo4, "levels\\multi\\ca_warhouse\\ca_warhouse");
    }

    /// Riverworld's first warthog with a turret.
    fn warthog(full: &Halo3LevelObjects) -> usize {
        (0..full.objects.len())
            .find(|&i| {
                full.objects[i].created != u32::MAX
                    && full.definition_of(i).is_some_and(|d| d.tag.path.eq_ignore_ascii_case("objects\\vehicles\\warthog\\warthog"))
                    && full.variant_children.iter().any(|c| c.parent as usize == i)
            })
            .expect("riverworld places a warthog with its turret")
    }

    /// A warthog moved 2 wu built alone is the edited level's full build
    /// (its turret moved with it); the loaded table, spliced, is the edited
    /// level's whole table; the build is not the loaded record (must
    /// disagree).
    #[test]
    fn a_moved_warthog_builds_alone_with_its_turret_and_splices() {
        let Some((mut level, mut provider)) = kit_level(GameId::Halo3, "levels\\multi\\riverworld\\riverworld") else { return };
        let inputs = Halo3ObjectInputs::default();
        let seed = halo3_level_objects(&level, &inputs, &mut provider);
        let hog = warthog(&seed);
        let placement = seed.objects[hog].placement;
        level.scenario.placements[placement as usize].position.x += 2.0;
        let edited = halo3_level_objects(&level, &inputs, &mut provider);
        let single = halo3_single_object(ObjectsLevel::of(&level), &inputs, placement, &seed, &mut provider).expect("builds");
        let turret = seed.variant_children.iter().find(|c| c.parent as usize == hog).expect("a turret").object;
        assert!(single.family.contains(&turret), "the turret is in the warthog's family");
        check_family(&single, &edited);
        let moved = single.objects.objects[turret as usize].transform[9] - seed.objects[turret as usize].transform[9];
        assert!((moved - 2.0).abs() < 1e-3, "the turret moved with its warthog: {moved}");
        assert_ne!(record(&single.objects.objects[hog]), record(&seed.objects[hog]), "the build is not the loaded record");

        let mut spliced = seed.clone();
        single.splice_into(&mut spliced);
        assert_eq!(spliced.objects.len(), edited.objects.len());
        for (i, (ours, theirs)) in spliced.objects.iter().zip(&edited.objects).enumerate() {
            assert_eq!(format!("{ours:?}"), format!("{theirs:?}"), "object {i} after the splice");
        }
        assert_eq!(spliced.lights, edited.lights, "the lights after the splice");
        for (k, instance) in edited.instances.iter().enumerate() {
            assert_eq!(format!("{:?}", spliced.instances[k]), format!("{instance:?}"), "instance {k} after the splice");
        }
        assert_eq!(spliced.variant_children, edited.variant_children);
    }

    /// A child given a parent joins the parent's family and sits at its
    /// origin; built alone, the child takes the parent as an ancestor; the
    /// link undone, the parent's build (against the linked table) takes the
    /// former child back to its own placement, and the splice drops it from
    /// the parent's attachments.
    #[test]
    fn a_new_parent_link_brings_the_child_into_the_family() {
        let Some((mut level, mut provider)) = kit_level(GameId::Halo3, "levels\\multi\\riverworld\\riverworld") else { return };
        let inputs = Halo3ObjectInputs::default();
        let original = halo3_level_objects(&level, &inputs, &mut provider);
        // Two drawn roots without children and apart.
        let roots: Vec<usize> = (0..original.objects.len())
            .filter(|&i| {
                let o = &original.objects[i];
                o.created != u32::MAX && o.parent.is_none() && o.instance.is_some() && halo3_object_family(&original, i as u32).len() == 1
            })
            .collect();
        let (a, b) = (roots[0], *roots.iter().find(|&&b| original.objects[b].transform[9..] != original.objects[roots[0]].transform[9..]).expect("two roots apart"));
        let (pa, pb) = (original.objects[a].placement as usize, original.objects[b].placement as usize);
        let name = u16::MAX - 7;
        let (old_name, old_parent) = (level.scenario.placements[pa].name, level.scenario.placements[pb].parent.clone());
        level.scenario.placements[pa].name = Some(name);
        level.scenario.placements[pb].parent = Some(blam_sim::scenario::scenario::ParentRef { name, parent_marker: String::new(), connection_marker: String::new() });
        let linked = halo3_level_objects(&level, &inputs, &mut provider);
        assert_eq!(linked.objects[b].parent, Some(a as u32), "the full build links them");

        let single = halo3_single_object(ObjectsLevel::of(&level), &inputs, pa as u32, &original, &mut provider).expect("builds");
        assert_eq!(single.family, vec![a.min(b) as u32, a.max(b) as u32], "the new child joins the family");
        check_family(&single, &linked);
        assert_ne!(single.objects.objects[b].transform, original.objects[b].transform, "the child moved onto its parent");
        let child = halo3_single_object(ObjectsLevel::of(&level), &inputs, pb as u32, &original, &mut provider).expect("builds");
        assert_eq!(child.family, vec![b as u32], "the parent is an ancestor, not family");
        check_family(&child, &linked);

        level.scenario.placements[pa].name = old_name;
        level.scenario.placements[pb].parent = old_parent;
        let back = halo3_single_object(ObjectsLevel::of(&level), &inputs, pa as u32, &linked, &mut provider).expect("builds");
        assert!(back.family.contains(&(b as u32)), "the former child rebuilds with its former parent");
        check_family(&back, &original);
        let mut spliced = linked.clone();
        back.splice_into(&mut spliced);
        for (i, (ours, theirs)) in spliced.objects.iter().zip(&original.objects).enumerate() {
            assert_eq!(format!("{ours:?}"), format!("{theirs:?}"), "object {i} after the splice");
        }
        for (k, instance) in original.instances.iter().enumerate() {
            assert_eq!(format!("{:?}", spliced.instances[k]), format!("{instance:?}"), "instance {k} after the splice");
        }
    }

    /// A created object removed, or a warthog's variant that makes no
    /// turret, is refused by name; the objects-layer rebuild with the
    /// loaded table as its cache is the full build.
    #[test]
    fn index_moving_edits_are_refused_and_rebuild_through_the_cache() {
        let Some((mut level, mut provider)) = kit_level(GameId::Halo3, "levels\\multi\\riverworld\\riverworld") else { return };
        let inputs = Halo3ObjectInputs::default();
        let seed = halo3_level_objects(&level, &inputs, &mut provider);
        let hog = warthog(&seed);
        let placement = seed.objects[hog].placement;
        assert!(halo3_single_object(ObjectsLevel::of(&level), &inputs, placement, &seed, &mut provider).is_ok(), "control: unedited, it builds");

        let seed_variant = level.scenario.placements[placement as usize].variant.clone();
        level.scenario.placements[placement as usize].variant = Some("no such variant".into());
        assert_eq!(
            halo3_single_object(ObjectsLevel::of(&level), &inputs, placement, &seed, &mut provider).err(),
            Some(SingleObjectRefusal::VariantChildrenChanged { object: hog as u32 })
        );
        let fresh = halo3_level_objects(&level, &inputs, &mut provider);
        let cached = halo3_level_objects_cached(&level, &inputs, &seed, &mut provider);
        assert_eq!(cached.objects.len(), fresh.objects.len());
        assert!(cached.objects.len() < seed.objects.len(), "the turret is gone");
        // By tag, not by table index: the cache keeps the turret's definition
        // the fresh build may never read.
        let by_tag = |t: &Halo3LevelObjects, i: usize| {
            let o = &t.objects[i];
            let definition = t.definition_of(i).map(|d| d.tag.path.clone());
            let model = o.model.and_then(|m| t.models.get(m as usize)).map(|m| m.render_model.clone());
            format!("{:?} {definition:?} {model:?}", Halo3LevelObject { definition: None, model: None, ..o.clone() })
        };
        for i in 0..fresh.objects.len() {
            assert_eq!(by_tag(&cached, i), by_tag(&fresh, i), "object {i}");
        }

        let at = level
            .objects
            .iter()
            .rposition(|o| level.scenario.placements[o.placement as usize].kind != ObjectType::SoundScenery)
            .expect("riverworld creates objects");
        let removed = level.objects.remove(at);
        let other = seed.objects.iter().find(|o| o.created != u32::MAX && o.created as usize != at).expect("another object").placement;
        assert_eq!(halo3_single_object(ObjectsLevel::of(&level), &inputs, other, &seed, &mut provider).err(), Some(SingleObjectRefusal::CreatedSetChanged));
        level.objects.insert(at, removed);
        level.scenario.placements[placement as usize].variant = seed_variant;
        assert!(halo3_single_object(ObjectsLevel::of(&level), &inputs, placement, &seed, &mut provider).is_ok(), "control: restored, it builds");
    }

    /// zanzibar's territory marker on the grating platform (crate,
    /// `territory_static` at (0.002, −8.03, 6.85), on instance 303 of
    /// `platform_a_10x10`, definition 88): the game's light ray tests the
    /// instance's `render bsp` (95 surfaces, parallel to the definition's
    /// `surfaces` and triangle mapping), so the hit lands inside its mapped
    /// triangle and takes that triangle's lighting. Control: the old rule
    /// (the 6-surface `collision info` shell) indexes the mapping with a shell
    /// surface, misses every triangle and reads a darker sample.
    #[test]
    fn a_light_ray_tests_an_instance_through_its_render_bsp() {
        use blam_sim::geometry::geometry_sampling::{SampleOutcome, SamplingOptions, level_sampling_load, sample};
        use blam_sim::render::render_objects_static_lighting::{object_light_rays, object_lighting_inputs_load};
        let Some((level, mut provider)) = kit_level(GameId::Halo3, "levels\\multi\\zanzibar\\zanzibar") else { return };
        let mut sampling = level_sampling_load(&mut provider, &level, SamplingOptions::default());
        let inputs = object_lighting_inputs_load(&mut provider, &level);
        assert!(sampling.render_only_bsps, "zanzibar does not set `use eldo-like objects lighting sampling`");
        let object = level
            .objects
            .iter()
            .find(|o| {
                let p = &level.scenario.placements[o.placement as usize];
                p.definition.as_ref().is_some_and(|d| d.path.ends_with("territory_static"))
                    && (p.position.x - 0.002).abs() < 0.05
                    && (p.position.y + 8.026).abs() < 0.05
                    && (p.position.z - 6.85).abs() < 0.05
            })
            .expect("the territory marker on the grating");
        let rays = object_light_rays(&level, &inputs, object);
        assert_eq!(rays.len(), 1, "a crate casts one ray down");
        let (start, v) = rays[0];
        let (outcome, game) = sample(&level, &sampling, start, v, true, true);
        let test = game.test.expect("a hit");
        println!("render bsp: {outcome:?} instance {:?} surface {} epsilon {} luminance {}", test.instance, test.surface, test.epsilon, game.light.luminance0());
        assert_eq!(outcome, SampleOutcome::Success);
        assert_eq!(test.instance, Some(303), "the grating platform");
        assert!(test.epsilon > -1e-4, "the hit lies in its mapped triangle");
        assert!(test.per_vertex.is_some(), "the per-vertex platform's probes");

        sampling.render_only_bsps = false;
        let (_, old) = sample(&level, &sampling, start, v, true, true);
        let old_test = old.test.expect("a hit");
        println!("collision info: instance {:?} surface {} epsilon {} luminance {}", old_test.instance, old_test.surface, old_test.epsilon, old.light.luminance0());
        assert_eq!(old_test.instance, Some(303), "control: the same instance");
        assert!(old_test.surface < 6, "control: a surface of the 6-surface shell");
        assert!(old_test.epsilon <= -1e-4, "control: the shell's surface index misses every mapped triangle");
        assert!(old.light.luminance0() < game.light.luminance0(), "control: the old rule is darker");
    }

    /// s3d_avalanche sets MCC Halo 3's `use eldo-like objects lighting
    /// sampling`, and its instance definitions leave their surface to
    /// triangle mappings empty: the teleporter by the north base (crates[7],
    /// `teleporter_2way` at (23.11, −36.45, −2.21)) casts its
    /// one ray down onto floor instance 435, whose triangle the game finds by
    /// searching the instance mesh (`geometry_sampling::eldo_instance_triangle`,
    /// halo3.dll `0x18022910B`), so it takes the floor's lightmap. Control:
    /// without the search the hit finds no triangle, the ray fails and the
    /// object falls back to the sky's probe, far brighter in that corridor.
    #[test]
    fn an_eldo_level_lights_an_object_from_the_instance_under_it() {
        use blam_sim::geometry::geometry_sampling::{SampleOutcome, SamplingOptions, level_sampling_load, sample};
        use blam_sim::render::render_objects_static_lighting::{LightingSource, object_light_rays, object_lighting_inputs_load, object_lighting_sampled};
        let Some((level, mut provider)) = kit_level(GameId::Halo3, "levels\\multi\\s3d_avalanche\\s3d_avalanche") else { return };
        let mut sampling = level_sampling_load(&mut provider, &level, SamplingOptions::default());
        let inputs = object_lighting_inputs_load(&mut provider, &level);
        assert!(sampling.eldo_instance_triangles, "avalanche sets `use eldo-like objects lighting sampling`");
        let object = level
            .objects
            .iter()
            .find(|o| {
                let p = &level.scenario.placements[o.placement as usize];
                p.definition.as_ref().is_some_and(|d| d.path.ends_with("teleporter_2way"))
                    && (p.position.x - 23.109).abs() < 0.05
                    && (p.position.y + 36.451).abs() < 0.05
            })
            .expect("the teleporter by the north base");
        let rays = object_light_rays(&level, &inputs, object);
        assert_eq!(rays.len(), 1, "a crate casts one ray down");
        let (start, v) = rays[0];
        let (outcome, game) = sample(&level, &sampling, start, v, true, true);
        let test = game.test.expect("a hit");
        assert_eq!(outcome, SampleOutcome::Success);
        assert_eq!(test.instance, Some(435), "the corridor floor");
        let (light, source, _) = object_lighting_sampled(&level, &sampling, &inputs, object);
        assert_eq!(source, LightingSource::Ray);

        sampling.eldo_instance_triangles = false;
        let (old_outcome, _) = sample(&level, &sampling, start, v, true, true);
        assert_eq!(old_outcome, SampleOutcome::HitButFailure, "control: the empty mapping finds no triangle");
        let (old, old_source, _) = object_lighting_sampled(&level, &sampling, &inputs, object);
        assert_eq!(old_source, LightingSource::Sky, "control: the object falls back to the sky");
        assert!(light.luminance0() * 2.0 < old.luminance0(), "control: the sky is far brighter than the corridor floor");
    }

    /// riverworld's warthog (vehicles[3]) stands on its spawn pad
    /// (scenery[119], same position). Halo 3's light rays meet objects:
    /// `lights_distant_lighting_at_point_new` (halo3.dll 0x1803AEC3C) samples
    /// with `ignore_all_objects` false and `geometry_test_vector`
    /// (0x1802289E4) then tests scenery, machines and giants (`| 0x2181`), so
    /// the warthog's one ray down meets the pad, which was lit first (the
    /// game lights in reverse creation order), and takes the pad's stored
    /// scenery probe: warm and sunlit. Controls: given no lit objects the
    /// met pad fails the ray and the warthog falls to the sky; without the
    /// objects the ray reaches the ground under the pad, in its baked shadow,
    /// the old dark sample.
    #[test]
    fn a_light_ray_meets_the_scenery_under_a_vehicle() {
        use crate::app::model_preview::next::effects::object_collision::ObjectCollision;
        use blam_sim::geometry::geometry_sampling::{SamplingOptions, level_sampling_load};
        use blam_sim::render::render_objects_static_lighting::{
            LightingSource, object_lighting_inputs_load, object_lighting_sampled, object_lighting_sampled_after, objects_lighting_sampled, stored_object_probe,
        };
        let Some((level, mut provider)) = kit_level(GameId::Halo3, "levels\\multi\\riverworld\\riverworld") else { return };
        let sampling = level_sampling_load(&mut provider, &level, SamplingOptions::default());
        let mut inputs = object_lighting_inputs_load(&mut provider, &level);
        let near = |kind: &str, x: f32, y: f32| {
            level
                .objects
                .iter()
                .position(|o| {
                    let p = &level.scenario.placements[o.placement as usize];
                    p.definition.as_ref().is_some_and(|d| d.path.ends_with(kind)) && (p.position.x - x).abs() < 0.05 && (p.position.y - y).abs() < 0.05
                })
                .unwrap_or_else(|| panic!("riverworld's {kind} at ({x}, {y})"))
        };
        let warthog = near("warthog", 85.704, -153.858);
        let pad = level
            .objects
            .iter()
            .position(|o| {
                let p = &level.scenario.placements[o.placement as usize];
                p.kind == blam_sim::objects::object_placement::ObjectType::Scenery && (p.position.x - 85.704).abs() < 0.01 && (p.position.y + 153.858).abs() < 0.01
            })
            .expect("the warthog's spawn pad");
        assert!(pad > warthog, "scenery is created after the vehicles");
        let object = &level.objects[warthog];

        // Control: the structure alone (the old rule).
        let (old, old_source, _) = object_lighting_sampled(&level, &sampling, &inputs, object);
        assert_eq!(old_source, LightingSource::Ray);

        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        inputs.objects = Some(std::sync::Arc::new(ObjectCollision::build(&level, &source, GameId::Halo3)));
        let all = objects_lighting_sampled(&level, &sampling, &inputs);
        let pad_light = stored_object_probe(&level, &level.objects[pad]).expect("the pad's stored scenery probe");
        assert_eq!(all[pad].1, LightingSource::SceneryProbe);
        let (light, source, _) = all[warthog];
        println!("warthog: {source:?} {:?} (old {:?}); pad {:?}", light.sh.0.map(|c| c[0]), old.sh.0.map(|c| c[0]), pad_light.sh.0.map(|c| c[0]));
        assert_eq!(source, LightingSource::Ray);
        assert_eq!(light, pad_light, "the warthog takes the pad's lighting");
        assert!(light.luminance0() > 2.0 * old.luminance0(), "the pad is sunlit, the ground under it is not");

        // Control: the pad not lit yet fails the ray; the sky follows.
        let (unlit, unlit_source, _) = object_lighting_sampled_after(&level, &sampling, &inputs, object, &|_| None);
        assert_eq!(unlit_source, LightingSource::Sky, "a met object without lighting fails the ray");
        assert_ne!(unlit, light);
    }

    /// The lighting context samples a created object as the assembly does
    /// (the same rule over the same sampler); some sample is not the
    /// default (must disagree: the sampler read the level).
    #[test]
    fn the_lighting_context_samples_as_the_assembly_does() {
        use blam_sim::scenario::scenario_level_assembly::{AssemblyOptions, halo3_level_assembly_with};
        let Some((level, mut provider)) = kit_level(GameId::Halo3, "levels\\multi\\riverworld\\riverworld") else { return };
        let options = AssemblyOptions { decals: false, decorators: false, light_decorators: false, ..AssemblyOptions::default() };
        let assembly = halo3_level_assembly_with(&level, &mut provider, &options);
        let context = Halo3ObjectLightingContext::load(&level, &mut provider);
        let count = level.objects.len().min(40);
        let mut lit = 0;
        for (created, expected) in assembly.object_lights.iter().enumerate().take(count) {
            let sample = context.sample(&level, created as u32).expect("a created object");
            assert_eq!(sample, expected.light, "object {created}");
            lit += usize::from(sample != Sh9Light::default_sample());
        }
        println!("riverworld: {count} objects sampled, {lit} not the default");
        assert!(lit > 0, "some object takes a sample of the level");
        assert!(context.sample(&level, level.objects.len() as u32).is_none(), "no such object");
    }
}

/// MCC's object fade modifier on Halo 3 objects.
#[cfg(test)]
mod mcc_fade_tests {
    use super::*;
    use crate::app::model_preview::next::camera::FreeCamera;
    use blam_tags::math::RealPoint3d;

    /// The default video setting makes the tag's 1 a 3, and a warthog's
    /// 120/130 fade 360/390: whole at 200, half at 375, gone at 390. The
    /// control: the tag's fade alone (modifier 1) has it gone at 200. A
    /// model with no fade distances keeps the size rule whatever the
    /// modifier.
    #[test]
    fn mcc_triples_the_object_fade_distances() {
        assert_eq!(mcc_object_fade_modifier(1.0, 2), OBJECT_FADE_MODIFIER);
        assert_eq!((mcc_object_fade_modifier(1.0, 0), mcc_object_fade_modifier(1.0, 1), mcc_object_fade_modifier(4.0, 2)), (0.5, 1.0, 3.0));
        let camera = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: std::f32::consts::FRAC_PI_2, speed: 1.0 };
        let view = camera.view([1280, 720]);
        let at = |d: f32| BoundingSphere { center: [d, 0.0, 0.0], radius: 1.0 };
        let warthog = mcc_object_fade(120.0, 130.0, OBJECT_FADE_MODIFIER);
        assert_eq!(warthog.alpha(&view, &at(200.0)), 1.0);
        assert!((warthog.alpha(&view, &at(375.0)) - 0.5).abs() < 1e-3);
        assert_eq!(warthog.alpha(&view, &at(390.0)), 0.0);
        assert_eq!(mcc_object_fade(120.0, 130.0, 1.0).alpha(&view, &at(200.0)), 0.0, "control: the tag's fade alone");
        assert_eq!(mcc_object_fade(0.0, 0.0, OBJECT_FADE_MODIFIER).distance, None);
        assert_eq!(object_fade_modifier(blam_tags::game::GameId::Halo3Odst), 1.0, "ODST: the tag's");
        assert_eq!(object_fade_modifier(blam_tags::game::GameId::Halo3), 3.0, "control: Halo 3 MCC's");
    }

    /// Reach: a model with neither distance set takes 100 × its radius (at
    /// least 25) and 0.8 of that, so a radius-1 crate disappears at 100 and
    /// with MCC's ×3 at 300, fading from 240. The controls: the Halo 3 rule
    /// on the same tag values (0/0) fades by size, not by distance; and the
    /// tag's 1 alone gone at 100.
    #[test]
    fn reach_objects_fade_by_their_postprocessed_model_distances() {
        // f32 products, as the game's (`1.2f · 50` is 60.000004).
        let near = |got: (f32, f32), want: (f32, f32)| assert!((got.0 - want.0).abs() < 1e-4 && (got.1 - want.1).abs() < 1e-4, "{got:?} against {want:?}");
        near(reach_model_lod_postprocess(0.0, 0.0, 1.0), (80.0, 100.0));
        near(reach_model_lod_postprocess(0.0, 0.0, 0.1), (20.0, 25.0));
        near(reach_model_lod_postprocess(0.0, 0.0, 0.0), (2.0, 2.5));
        near(reach_model_lod_postprocess(50.0, 0.0, 1.0), (50.0, 60.0));
        near(reach_model_lod_postprocess(0.0, 50.0, 1.0), (40.0, 50.0));
        near(reach_model_lod_postprocess(60.0, 50.0, 1.0), (60.0, 60.0));
        assert_eq!(reach_object_fade_modifier(1.0, 2), REACH_OBJECT_FADE_MODIFIER);
        assert_eq!(reach_object_fade_modifier(4.0, 2), 8.0, "Reach clamps to 8, not 3");
        let camera = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: std::f32::consts::FRAC_PI_2, speed: 1.0 };
        let view = camera.view([1280, 720]);
        // The object at the eye's +x, radius 1: its LOD distance is
        // (x − 1)·s, s the collection's LOD of a 90° view, (π/2)/0.86.
        let s = crate::app::model_preview::next::scene::instance::collection_lod_scale(&view);
        assert!((s - std::f32::consts::FRAC_PI_2 / 0.86).abs() < 1e-4);
        let sphere = |x: f32| BoundingSphere { center: [x, 0.0, 0.0], radius: 1.0 };
        let x_at = |lod: f32| 1.0 + lod / s;
        // The fade reads the object's sphere it was made with, not the one
        // handed to `alpha` (a part's): the probe sphere only places nothing.
        let probe = BoundingSphere { center: [0.0; 3], radius: 0.0 };
        let fade_at = |begin: f32, disappear: f32, m: f32, lod: f32| reach_object_fade(begin, disappear, m, &sphere(x_at(lod))).alpha(&view, &probe);
        let (b, d) = reach_model_lod_postprocess(0.0, 0.0, 1.0);
        assert_eq!(fade_at(b, d, REACH_OBJECT_FADE_MODIFIER, 239.0), 1.0);
        assert!((fade_at(b, d, REACH_OBJECT_FADE_MODIFIER, 270.0) - 0.5).abs() < 1e-3);
        assert_eq!(fade_at(b, d, REACH_OBJECT_FADE_MODIFIER, 300.5), 0.0);
        // A cut where begin meets disappear.
        assert_eq!((fade_at(60.0, 60.0, 1.0, 59.9), fade_at(60.0, 60.0, 1.0, 60.1)), (1.0, 0.0));
        // Controls.
        assert_eq!(mcc_object_fade(0.0, 0.0, OBJECT_FADE_MODIFIER).distance, None, "Halo 3's rule fades a 0/0 model by size");
        assert_eq!(fade_at(b, d, 1.0, 200.0), 0.0, "the tag's modifier alone");
        // The centre distance alone (no radius, no LOD scale) would keep the
        // object at x = 200 whole; the game's LOD distance, 199·s ≈ 363, is past 300.
        assert_eq!(reach_object_fade(b, d, REACH_OBJECT_FADE_MODIFIER, &sphere(200.0)).alpha(&view, &probe), 0.0, "control: the LOD distance");
    }
}

/// Stored placement poses (`stored_poses`).
#[cfg(test)]
mod stored_pose_tests {
    use super::*;
    use blam_tags::game::GameId;
    use blam_tags::math::{RealQuaternion, RealVector3d};

    /// A node of a two-node skeleton: the root at the origin, the head a
    /// unit above it (a standing figure), bind rotations identity.
    fn skeleton() -> Vec<RenderModelPreviewNode> {
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        vec![
            RenderModelPreviewNode { name: "root".into(), parent: -1, bind_rotation: [0.0, 0.0, 0.0, 1.0], bind_translation: [0.0; 3], inverse_bind: identity },
            RenderModelPreviewNode {
                name: "head".into(),
                parent: 0,
                bind_rotation: [0.0, 0.0, 0.0, 1.0],
                bind_translation: [0.0, 0.0, 1.0],
                inverse_bind: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, -1.0]],
            },
        ]
    }

    /// A bind-space point skinned by node `node`'s rows.
    fn skin(rows: &[[f32; 4]], node: usize, p: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|r| {
            let row = rows[node * 3 + r];
            row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + row[3]
        })
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
    }

    /// The game's walk: node by node, a set rotation bit takes four numbers
    /// and a set translation bit three, rotations over 32767, translations
    /// times 15 over it. The control: a clear bit takes nothing (node 0's
    /// rotation, node 1's translation), and numbers that run short decode
    /// nothing.
    #[test]
    fn stored_orientations_decode_as_the_game_walks_them() {
        // Bits: node 1's rotation (bit 1), node 0's translation (bit 2).
        let numbers = [32767, 0, -32767, 0, 0, 23170, 23170];
        let stored = StoredNodeOrientations::decode(2, &[0b0110], &numbers).expect("decodes");
        assert_eq!(stored.rotations[0], None, "node 0 keeps its default rotation");
        assert_eq!(stored.translations[1], None, "node 1 keeps its default translation");
        let t = stored.translations[0].expect("node 0's translation");
        assert!(near([t.i, t.j, t.k], [15.0, 0.0, -15.0]), "{t:?}");
        let q = stored.rotations[1].expect("node 1's rotation");
        assert!(near([q.i, q.j, q.k], [0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2]) && (q.w - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3, "{q:?}");
        assert_eq!(StoredNodeOrientations::decode(2, &[0b0110], &numbers[..6]), None, "the numbers run short");
        assert_eq!(StoredNodeOrientations::decode(0, &[], &[]), None, "no nodes");
    }

    /// A stored root rotated a quarter turn about x lays the figure down
    /// (its head, a unit up, goes a unit along −y); a stored head
    /// translation moves only the head. The control: nothing stored keeps
    /// the default pose, so a standing figure stays upright (identity
    /// rows); a skeleton of another node count takes no pose.
    #[test]
    fn a_stored_pose_skins_from_the_defaults_and_a_bare_one_stays_upright() {
        let nodes = skeleton();
        let head = [0.0, 0.0, 1.0];
        let bare = StoredNodeOrientations { node_count: 2, rotations: vec![None; 2], translations: vec![None; 2] };
        let still = stored_pose_rows(&nodes, &bare).expect("same node count");
        assert!(near(skin(&still, 1, head), head), "upright: {still:?}");
        assert!(near(skin(&still, 0, [0.0, 0.0, 0.5]), [0.0, 0.0, 0.5]));

        let s = std::f32::consts::FRAC_1_SQRT_2;
        let laid = StoredNodeOrientations { rotations: vec![Some(RealQuaternion { i: s, j: 0.0, k: 0.0, w: s }), None], ..bare.clone() };
        let rows = stored_pose_rows(&nodes, &laid).expect("same node count");
        assert!(near(skin(&rows, 1, head), [0.0, -1.0, 0.0]), "the head lies along -y: {:?}", skin(&rows, 1, head));
        assert!(near(skin(&rows, 0, [0.0; 3]), [0.0; 3]), "the root stays at the origin");

        let stretched = StoredNodeOrientations { translations: vec![None, Some(RealVector3d { i: 0.0, j: 0.0, k: 2.0 })], ..bare.clone() };
        let rows = stored_pose_rows(&nodes, &stretched).expect("same node count");
        assert!(near(skin(&rows, 1, head), [0.0, 0.0, 2.0]) && near(skin(&rows, 0, head), head));

        assert_eq!(stored_pose_rows(&nodes[..1], &bare), None, "another node count: no pose");
    }

    /// With `BLAM_TEST_H3EK`: Halo 3's Citadel (`100_citadel`, the user's
    /// corpse on the beach, biped 33) poses each placed-dead biped that
    /// stores its orientations, its state carrying the pose to the draw;
    /// the controls: a live biped and a dead one that stores nothing keep
    /// the default pose. Prints the counts.
    #[test]
    fn citadels_placed_dead_bipeds_take_their_stored_poses() {
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_sets::BspSelection;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/solo/100_citadel/100_citadel.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &crate::core::bundled::locate_definitions_root());
        // The beach (`bsp_010`, BSP 0), where the user's corpse lies.
        let level = level_load(&mut provider, "levels\\solo\\100_citadel\\100_citadel", Some(BspSelection::SingleBsp(0)), &CreationOptions::default()).expect("citadel loads");
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &mut provider);
        let m = &level.scenario;
        let (mut posed, mut alive, mut bare_dead, mut users) = (0, 0, 0, false);
        for object in &objects.objects {
            let Some(placement) = m.placements.get(object.placement as usize).filter(|p| p.kind == ObjectType::Biped) else { continue };
            if object.model.is_none() {
                continue;
            }
            let expect = placement.flags.dead && placement.flags.store_orientations;
            assert_eq!(object.pose.is_some(), expect, "biped {} (dead {}, stored {})", placement.block_index, placement.flags.dead, placement.flags.store_orientations);
            if placement.block_index == 33 {
                users = object.pose.is_some();
            }
            if let Some(rows) = &object.pose {
                posed += 1;
                let moved = rows.iter().enumerate().any(|(i, row)| (0..4).any(|c| (row[c] - if c == i % 3 { 1.0 } else { 0.0 }).abs() > 0.05));
                assert!(moved, "biped {}'s stored pose is not the default", placement.block_index);
            } else if placement.flags.dead {
                bare_dead += 1;
            } else {
                alive += 1;
            }
        }
        println!("citadel bipeds: {posed} posed, {alive} alive, {bare_dead} dead without a stored pose");
        assert!(posed > 0, "the loaded zone set creates some placed corpses");
        assert!(users, "the user's corpse (biped 33) is created and posed");
    }

    /// With `BLAM_TEST_H3EK`: The Ark (`040_voi`, its first selection)
    /// stores poses on hundreds of crates; each created one keeps it, and
    /// only the kept kinds are posed. The control: a live biped or a vehicle
    /// is never posed. Prints the counts by type.
    #[test]
    fn the_arks_crates_keep_their_stored_poses() {
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/solo/040_voi/040_voi.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &crate::core::bundled::locate_definitions_root());
        let level = level_load(&mut provider, "levels\\solo\\040_voi\\040_voi", None, &CreationOptions::default()).expect("the ark loads");
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &mut provider);
        let mut counts: HashMap<String, usize> = HashMap::new();
        for object in &objects.objects {
            let Some(placement) = level.scenario.placements.get(object.placement as usize) else { continue };
            if object.pose.is_some() {
                assert!(stored_pose_block(GameId::Halo3, object.kind, placement.flags.dead).is_some(), "a {:?} is posed", object.kind);
                *counts.entry(format!("{:?}", object.kind)).or_default() += 1;
            }
            if matches!(object.kind, ObjectType::Vehicle) || (object.kind == ObjectType::Biped && !placement.flags.dead) {
                assert!(object.pose.is_none(), "a live unit keeps no stored pose");
            }
        }
        println!("the ark's posed objects: {counts:?}");
        assert!(counts.get("Crate").copied().unwrap_or(0) > 0, "its crates keep their stored poses");
    }

    /// A preview vertex at `p` on `node` with weight 1 (the normal +z, the
    /// tangent +x, the binormal +y).
    fn vertex(p: [f32; 3], node: f32) -> RenderModelPreviewVertex {
        RenderModelPreviewVertex {
            position: p,
            normal: [0.0, 0.0, 1.0],
            texcoord: [0.5, 0.5],
            tangent: [1.0, 0.0, 0.0],
            binormal: [0.0, 1.0, 0.0],
            node_indices: [node, 0.0, 0.0, 0.0],
            node_weights: [1.0, 0.0, 0.0, 0.0],
        }
    }

    /// The skinning rows of node 0 still and node 1 turned a quarter about
    /// x around the origin (its +z goes to −y).
    fn turned_rows() -> Vec<[f32; 4]> {
        vec![
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
        ]
    }

    /// The CPU skin moves a vertex as the skinned shaders would (`Σ wᵢ
    /// Mᵢ`), turns its normal and tangent frame with it and drops its
    /// weights (every game's layout then puts it on the spare node). The
    /// control: a vertex on the still node and an unweighted one stay.
    #[test]
    fn a_pose_skins_the_vertices_on_the_cpu() {
        let mut unweighted = vertex([0.0, 0.0, 1.0], 1.0);
        unweighted.node_weights = [0.0; 4];
        let posed = pose_preview_vertices(&[vertex([0.0, 0.0, 1.0], 1.0), vertex([0.0, 0.0, 1.0], 0.0), unweighted], &turned_rows());
        assert!(near(posed[0].position, [0.0, -1.0, 0.0]), "{:?}", posed[0].position);
        assert!(near(posed[0].normal, [0.0, -1.0, 0.0]), "the normal turns: {:?}", posed[0].normal);
        assert!(near(posed[0].binormal, [0.0, 0.0, 1.0]) && near(posed[0].tangent, [1.0, 0.0, 0.0]));
        assert_eq!(posed[0].node_weights, [0.0; 4], "the pose is in the vertex");
        assert!(near(posed[1].position, [0.0, 0.0, 1.0]), "a vertex on the still node stays");
        assert!(near(posed[2].position, [0.0, 0.0, 1.0]), "an unweighted vertex stays");
        let (min, max) = preview_vertex_bounds(&posed, ([0.0; 3], [0.0; 3]));
        assert!(near(min, [0.0, -1.0, 0.0]) && near(max, [0.0, 0.0, 1.0]), "{min:?} {max:?}");
    }

    /// A posed object asks the builder for a build of its own with its pose
    /// (the builder poses the vertices, so the draw, the shadow mirror,
    /// which copies `scene.meshes[instance.mesh]`, and picking all meet the
    /// posed shape); the control: an unposed object of the same model asks
    /// with none and shares one build with any other.
    #[test]
    fn a_posed_object_builds_its_own_posed_mesh_and_unposed_ones_share_one() {
        let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
        let mut objects = Halo3LevelObjects { models: vec![Halo3ObjectModel::default()], ..Default::default() };
        for (index, pose) in [None, Some(Arc::from(turned_rows())), None].into_iter().enumerate() {
            let mut object = super::tests::placed_object(0, "", identity);
            object.instance = Some(index as u32);
            object.pose = pose;
            objects.objects.push(object);
            objects.instances.push(ObjectInstance {
                model: ModelId(0),
                transform: identity,
                pose: None,
                regions: RegionMask::default(),
                change_colors: [[1.0; 3]; 4],
                functions: FunctionSlot::default(),
                lighting: ObjectLighting::Probe(0),
                attachments: Vec::new(),
                pick: PickId::object(index as u32),
                sphere: BoundingSphere::default(),
                fade: FadeRange::default(),
            });
        }
        let mut scene = Scene::default();
        let mut asked: Vec<Option<Vec<[f32; 4]>>> = Vec::new();
        let mut build = |scene: &mut Scene, _: &Halo3ObjectModel, _: &RegionMask, pose: Option<&[[f32; 4]]>| -> Vec<(MeshId, [f32; 12])> {
            asked.push(pose.map(<[_]>::to_vec));
            let made = scene.meshes.len() as u32;
            scene.meshes.push(crate::app::model_preview::next::scene::mesh::MeshEntry {
                desc: crate::app::model_preview::next::scene::mesh::MeshDesc {
                    layout: crate::app::model_preview::next::games::halo3::materials::skinned_layout(),
                    vertices: Arc::from(Vec::<u8>::new()),
                    indices: Arc::from(Vec::<u32>::new()),
                    parts: Vec::new(),
                    streams: Vec::new(),
                    bounds: Default::default(),
                },
            });
            vec![(MeshId(made), identity)]
        };
        halo3_place_object_meshes(&mut scene, &objects, &mut build);
        assert_eq!(asked.len(), 2, "one shared build and one posed: {asked:?}");
        assert_eq!(asked.iter().filter(|a| a.is_none()).count(), 1, "the unposed share a build");
        assert_eq!(asked.iter().flatten().next().map(Vec::as_slice), Some(turned_rows().as_slice()), "the posed build has the pose");
        let meshes: Vec<MeshId> = scene.instances.iter().map(|i| i.mesh).collect();
        assert_eq!(meshes[0], meshes[2], "the unposed objects share a mesh");
        assert_ne!(meshes[0], meshes[1], "the posed object draws its own");
    }

    /// Only a placed-dead, unparented H3/ODST biped the stored pose left
    /// unposed takes the idle rest pose. The controls: a live one, one with
    /// a stored pose, and a Reach one do not.
    #[test]
    fn only_an_unposed_placed_dead_biped_takes_the_idle_rest_pose() {
        let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
        let mut object = super::tests::placed_object(0, "", identity);
        object.kind = ObjectType::Biped;
        assert!(takes_dead_rest_pose(GameId::Halo3, true, &object));
        assert!(takes_dead_rest_pose(GameId::Halo3Odst, true, &object));
        assert!(!takes_dead_rest_pose(GameId::HaloReach, true, &object), "Reach's creation pose is not traced");
        assert!(!takes_dead_rest_pose(GameId::Halo3, false, &object), "a live biped");
        let stored = Halo3LevelObject { pose: Some(Arc::from(turned_rows())), ..object.clone() };
        assert!(!takes_dead_rest_pose(GameId::Halo3, true, &stored), "a stored pose stands");
        let crate_object = Halo3LevelObject { kind: ObjectType::Crate, ..object };
        assert!(!takes_dead_rest_pose(GameId::Halo3, true, &crate_object), "not a biped");
        let clip = halo3_dead_rest_clip();
        assert_eq!(clip.key(), halo3_dead_rest_clip().key());
        assert!(clip.key().starts_with("combat:unarmed:any:idle"), "{}", clip.key());
    }

    /// With `BLAM_TEST_H3EK`: the marine's `combat:unarmed:any:idle` frame 0
    /// poses every node (rows for each, not the default pose); the control:
    /// an action the graph lacks finds no clip.
    #[test]
    fn the_marine_rests_dead_in_its_idle_first_frame() {
        use crate::core::format::{TagNameIndex, TagNameIndexExt as _};
        use crate::core::source::TagSource;
        use blam_sim::objects::object_rest_pose_halo2::{Halo2RestClip, Halo2RestFrame, Halo2RestPose};
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("objects/characters/marine/marine.biped");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let source = TagSource::LooseFolder { root: tags, game: Some(GameId::Halo3), definitions_root: definitions.clone() };
        let names = TagNameIndex::load_game(&definitions, GameId::Halo3).expect("tag names");
        let marine = TagRef { group: "biped".into(), path: "objects\\characters\\marine\\marine".into() };
        let rows = dead_rest_rows(&source, &names, &marine, &halo3_dead_rest_clip()).unwrap_or_else(|why| panic!("the marine keeps its default pose: {why}"));
        assert!(rows.len() >= 3 && rows.len().is_multiple_of(3), "{} rows", rows.len());
        let moved = rows.iter().enumerate().any(|(i, row)| (0..4).any(|c| (row[c] - if c == i % 3 { 1.0 } else { 0.0 }).abs() > 0.05));
        assert!(moved, "the idle frame is not the default pose");
        let nothing = Halo2RestPose {
            clip: Halo2RestClip::UnitAction { mode: "combat".into(), class: "unarmed".into(), kind: "any".into(), action: "no_such_action" },
            frame: Halo2RestFrame::First,
        };
        assert!(dead_rest_rows(&source, &names, &marine, &nothing).is_err(), "an action the graph lacks");
        println!("marine: {} nodes posed in its idle frame 0", rows.len() / 3);
    }

    /// Which games keep which types' stored poses: every one of the four
    /// keeps a dead biped's, a crate's, a weapon's and graphless scenery's
    /// and equipment's; Halo 4's scenery keeps it even with a graph, the
    /// others' unless their idle plays; equipment with a graph only where
    /// traced (none). The controls: a live biped and a vehicle keep none
    /// anywhere, and Halo 2 keeps none.
    #[test]
    fn each_game_keeps_the_stored_poses_it_does() {
        for game in [GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4] {
            assert!(stored_pose_block(game, ObjectType::Biped, true).is_some(), "{game:?} dead biped");
            assert!(stored_pose_block(game, ObjectType::Crate, false).is_some());
            assert!(stored_pose_block(game, ObjectType::Weapon, false).is_some());
            assert!(stored_pose_block(game, ObjectType::Biped, false).is_none(), "{game:?} live biped");
            assert!(stored_pose_block(game, ObjectType::Vehicle, true).is_none(), "{game:?} vehicle");
            assert!(keeps_stored_pose_with_graph(game, ObjectType::Scenery, None), "{game:?} scenery without a graph");
        }
        assert!(stored_pose_block(GameId::Halo2, ObjectType::Biped, true).is_none());
        assert!(stored_pose_block(GameId::HaloReach, ObjectType::Equipment, false).is_some());
        assert!(keeps_stored_pose_with_graph(GameId::HaloReach, ObjectType::Equipment, None), "graphless equipment");
        assert!(!keeps_stored_pose_with_graph(GameId::Halo4, ObjectType::Equipment, Some(false)), "H4 equipment with a graph: not traced");
        assert!(keeps_stored_pose_with_graph(GameId::Halo4, ObjectType::Scenery, Some(true)), "Halo 4's scenery plays no idle");
        assert!(keeps_stored_pose_with_graph(GameId::HaloReach, ObjectType::Scenery, Some(false)), "Reach: a still idle");
        assert!(!keeps_stored_pose_with_graph(GameId::HaloReach, ObjectType::Scenery, Some(true)), "Reach: a playing idle moves it");
        assert!(keeps_stored_pose_with_graph(GameId::Halo3, ObjectType::Scenery, Some(false)), "a still idle");
        assert!(!keeps_stored_pose_with_graph(GameId::Halo3, ObjectType::Scenery, Some(true)), "a playing idle moves it");
        assert!(!keeps_stored_pose_with_graph(GameId::Halo3, ObjectType::Equipment, Some(false)), "animated equipment");
    }

    /// With `BLAM_TEST_H3EK`: the `idle` `find_animation` reaches and its
    /// frames: the texture camera's plays (100 frames), the Forerunner
    /// ship's holds (1 frame); the control: the ghost's graph has none.
    #[test]
    fn the_idle_lookup_finds_each_graphs_idle() {
        use crate::app::model_preview::next::level::provider::SourceProvider;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("objects/cinematics/texture_camera/texture_camera.model_animation_graph");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let mut p = SourceProvider::loose(&tags, GameId::Halo3, &crate::core::bundled::locate_definitions_root());
        let mut frames = |path: &str| {
            let graph = p.read_tag("model_animation_graph", path).unwrap_or_else(|e| panic!("{path}: {e:?}"));
            idle_frame_count(&mut p, graph)
        };
        assert_eq!(frames("objects\\cinematics\\texture_camera\\texture_camera"), Some(100));
        assert_eq!(frames("objects\\cinematics\\forerunner\\forerunner_ship\\forerunner_ship"), Some(1));
        assert_eq!(frames("objects\\vehicles\\ghost\\ghost"), None, "no idle on the ghost's chain");
    }
}
