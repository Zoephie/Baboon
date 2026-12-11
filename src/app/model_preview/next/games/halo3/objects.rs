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
//! Not done (named): corpse and stored poses, device animations (the
//! values are kept in [`DeviceRest`]), the change-colour random pick, the
//! chocolate-mountain scale, a weapon's `initially at rest` lift.

use std::collections::HashMap;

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
use crate::app::model_preview::functions::{DeviceRestValues, FunctionValues, ObjectFunctions, halo3_rest_inputs};
use crate::app::model_preview::load::{preview_node_world_transforms, read_model_variants};
use crate::app::model_preview::next::scene::bounds::{BoundingSphere, IDENTITY_TRANSFORM, transform_point};
use crate::app::model_preview::next::scene::instance::{DrawableTags, FadeRange, Instance, InstanceLighting, PickId};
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
    /// The model's `begin fade distance` and `disappear distance`.
    pub fade: (f32, f32),
    /// The model's `reduce to L1`: the shadow fade distance.
    pub reduce_to_l1: f32,
    pub lightmap_shadow_mode: LightmapShadowMode,
    pub does_not_cast_shadow: bool,
    /// Per change colour, its initial permutations.
    pub change_colors: Vec<Vec<InitialPermutation>>,
    pub attachments: Vec<ObjectAttachment>,
    /// The model's `variants`, in tag order: each name and its `objects`.
    pub variant_objects: Vec<(String, Vec<VariantObject>)>,
    /// Its `functions` with its game's exporters (the gen3 games; none for
    /// another game, and for a tag with no such block), which
    /// [`Halo3LevelObjects::function_at_rest`] evaluates.
    pub functions: Option<std::sync::Arc<ObjectFunctions>>,
}

impl Halo3ObjectDefinition {
    /// The model variant `name` picks (`object_lookup_variant_index_from_name`,
    /// Ares `objects.cpp:3804` → `model_find_variant_by_name`,
    /// `models.cpp:141`): an empty name takes the `default model variant`;
    /// still empty, the first variant if there is one; else the variant of
    /// that name, none when the model lacks it.
    pub fn variant_index(&self, name: &str) -> Option<usize> {
        let name = if name.is_empty() { self.default_variant.as_str() } else { name };
        if name.is_empty() {
            return (!self.variant_objects.is_empty()).then_some(0);
        }
        self.variant_objects.iter().position(|(n, _)| n == name)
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
    pub lod_render_model: Option<String>,
    /// Each region's name and its permutations' names, in render-model order.
    pub regions: Vec<(String, Vec<String>)>,
    pub markers: Vec<ModelMarker>,
    /// Reach and Halo 4: `internal_object_get_markers_by_string_id` (Reach X
    /// 0x82B45B00) returns no marker for a missing name; Halo 3's returns the
    /// root node.
    pub missing_marker_gives_none: bool,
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
        let (offset, bounding_radius) = if matches!(p.game(), blam_tags::game::GameId::HaloReach | blam_tags::game::GameId::Halo4) {
            blam_sim::objects::object_definitions_reach::object_postprocess_bounding_sphere(p, &object)
        } else {
            (object.read_point3d("bounding offset"), object.read_real("bounding radius").unwrap_or(0.0))
        };
        let mut out = Halo3ObjectDefinition {
            tag: r.clone(),
            bounding_radius,
            bounding_offset: offset.to_array(),
            default_variant: object.read_string_id("default model variant").unwrap_or_default(),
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
        let model = tag_ref(&object, "model");
        let model_tag = model.as_ref().and_then(|model| self.read(p, model));
        // Each gen3 game's exporters at rest (`functions::RestGame`): Reach and
        // Halo 4 ask `object_get_function_value` in Halo 3's order.
        if let Some(game) = crate::app::model_preview::functions::RestGame::of(p.game()) {
            out.functions = crate::app::model_preview::functions::read_gen3_object_functions(game, &tag, model_tag.as_ref()).map(std::sync::Arc::new);
        }
        drop(tag);
        if let Some(model_tag) = model_tag {
            let m = model_tag.root();
            out.fade = (m.read_real("begin fade distance").unwrap_or(0.0), m.read_real("disappear distance").unwrap_or(0.0));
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
                self.models.last_mut().expect("pushed").missing_marker_gives_none = matches!(p.game(), blam_tags::game::GameId::HaloReach | blam_tags::game::GameId::Halo4);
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
    /// `p/v_lighting_constant_0..9` (scale 1: the chocolate mountain is not
    /// applied).
    pub constants: [[f32; 4]; 10],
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
        Self { sample, constants: ravi_constants(&sample, 1.0), shadow_direction: shadow }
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
pub const LIGHT_RECORD_BYTES: usize = 12 * 16;

impl Halo3LevelObjects {
    /// Every light, std430: the ten constants, `(dominant direction, 1)`
    /// and `(dominant intensity, 1)` (`set_object_dominant_light_direction_
    /// and_intensity`, G `0x180298F68`: registers 11 and 13).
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
}

fn marker_world(objects: &[Halo3LevelObject], models: &[Halo3ObjectModel], index: usize, name: &str) -> Option<[f32; 12]> {
    let object = objects.get(index)?;
    let local = match object.model.and_then(|m| models.get(m as usize)) {
        Some(model) => model.marker(name, &object.regions)?,
        None if name.is_empty() => IDENTITY_TRANSFORM,
        None => return None,
    };
    Some(compose(&object.transform, &local))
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

/// The colours of `active change colors`, else per change colour the first
/// initial permutation that fits `variant` (empty name, or the variant's),
/// its lower bound; white without one. The engine picks among the fitting
/// permutations by weight with a generator seeded by position, and between
/// the bounds (Ares `objects.cpp:5989–6030`); that pick is not ported.
pub fn object_change_colors(p: &Placement, definition: Option<&Halo3ObjectDefinition>, variant: &str) -> [[f32; 3]; 4] {
    if let Some(colors) = &p.change_colors {
        return colors.map(|c| [c.red, c.green, c.blue]);
    }
    definition_change_colors(definition, variant)
}

/// [`object_change_colors`] for an object no placement gives colours (a
/// model variant's child).
pub fn definition_change_colors(definition: Option<&Halo3ObjectDefinition>, variant: &str) -> [[f32; 3]; 4] {
    let mut out = [[1.0; 3]; 4];
    if let Some(definition) = definition {
        for (slot, permutations) in out.iter_mut().zip(&definition.change_colors) {
            if let Some(fit) = permutations.iter().find(|e| e.variant.is_empty() || e.variant == variant) {
                *slot = fit.lower;
            }
        }
    }
    out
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
    let scale = crate::app::model_preview::next::scene::bounds::max_axis_scale(transform);
    BoundingSphere { center: transform_point(transform, offset), radius: radius * scale }
}

/// Every object Sapien creates in `level`, as the renderer draws it.
pub fn halo3_level_objects(level: &Level, inputs: &Halo3ObjectInputs<'_>, p: &mut dyn TagProvider) -> Halo3LevelObjects {
    let m = &level.scenario;
    let mut tables = Tables::default();
    let mut objects: Vec<Halo3LevelObject> = Vec::new();
    // Placement name → object index, for parents.
    let mut named: HashMap<u16, u32> = HashMap::new();
    let mut parents: Vec<Option<(u16, String, String)>> = Vec::new();

    for (created_index, created) in level.objects.iter().enumerate() {
        let Some(placement) = m.placements.get(created.placement as usize) else { continue };
        if placement.kind == ObjectType::SoundScenery {
            continue;
        }
        let definition = placement.definition.as_ref().and_then(|r| tables.definition(p, r));
        let def = definition.and_then(|d| tables.definitions.get(d as usize));
        let model = def.and_then(|d| d.model);
        let variant_name = placement.variant.clone().filter(|v| !v.is_empty()).or_else(|| def.map(|d| d.default_variant.clone())).unwrap_or_default();
        let variant = def.and_then(|d| d.variants.iter().find(|v| v.name == variant_name));
        let regions = model.and_then(|i| tables.models.get(i as usize)).map(|mo| mo.region_mask(variant)).unwrap_or_default();
        let change_colors = object_change_colors(placement, def, &variant_name);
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
                (Some((name, _, _)), None) => sky_parents.get(name).copied(),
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

    let variant_children = create_variant_children(&mut objects, &mut tables, p);

    // Roots, lighting, shadows, fade, cluster, cubemap.
    let roots: Vec<usize> = (0..objects.len()).map(|i| ultimate_parent(&objects, i)).collect();
    let root_info: Vec<(u32, Option<u32>)> = roots.iter().map(|&r| (objects[r].created, objects[r].definition)).collect();
    let mut lights = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter_mut().enumerate() {
        let (root_created, root_definition) = root_info[index];
        object.root = roots[index] as u32;
        let sample = inputs.lighting.get(root_created as usize).copied().unwrap_or_else(Sh9Light::default_sample);
        object.light = lights.len() as u32;
        lights.push(Halo3ObjectLight::new(sample));
        let def = object.definition.and_then(|d| tables.definitions.get(d as usize));
        object.casts_shadow =
            object.parent.is_none() && def.is_some_and(|d| casts_lightmap_shadow(object.kind, d.lightmap_shadow_mode, d.does_not_cast_shadow));
        let root_def = root_definition.and_then(|d| tables.definitions.get(d as usize));
        object.fade = root_def.map_or(FadeRange::halo3_object(0.0, 0.0), |d| FadeRange::halo3_object(d.fade.0, d.fade.1));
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
            let variant = def.and_then(|d| d.variants.iter().find(|v| v.name == variant_name));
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
                change_colors: definition_change_colors(def, &variant_name),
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
) -> HashMap<u16, [f32; 12]> {
    let mut out = HashMap::new();
    for (name, marker, _) in parents.iter().flatten() {
        if named.contains_key(name) || out.contains_key(name) {
            continue;
        }
        let Some(sky) = level.scenario.skies.iter().find(|s| s.name == Some(*name)) else { continue };
        let Some(definition) = sky.sky.as_ref().and_then(|r| tables.definition(p, r)) else { continue };
        let def = &tables.definitions[definition as usize];
        let variant = def.variants.iter().find(|v| v.name == def.default_variant);
        let at = def
            .model
            .and_then(|mo| tables.models.get(mo as usize))
            .and_then(|mo| mo.marker(marker, &mo.region_mask(variant)))
            .unwrap_or(IDENTITY_TRANSFORM);
        out.insert(*name, at);
    }
    out
}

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
}

/// Meshes built, by model and region mask.
type BuiltMeshes = HashMap<(u32, Vec<Option<u16>>), Vec<(MeshId, [f32; 12])>>;

/// B-5's builder: push the meshes (and their materials) of a render model
/// under a region mask into the scene, returning each mesh with its
/// default-pose node frame (object space).
pub type ObjectMeshes<'a> = dyn FnMut(&mut Scene, &Halo3ObjectModel, &RegionMask) -> Vec<(MeshId, [f32; 12])> + 'a;

/// Put the objects into `scene`: their [`ObjectInstance`]s into
/// `scene.objects`, and an `OBJECT`-tagged [`Instance`] per mesh the
/// builder gives (once per distinct model and region mask), placed at
/// `object ∘ node`, lit by the object's light (`InstanceLighting::Probe`),
/// with its cubemap, cluster and fade.
pub fn halo3_place_object_meshes(scene: &mut Scene, objects: &Halo3LevelObjects, meshes: &mut ObjectMeshes<'_>) -> PlacedObjects {
    let first_object = scene.objects.len() as u32;
    let first_instance = scene.instances.len() as u32;
    let mut built: BuiltMeshes = HashMap::new();
    let mut empty = 0;
    for object in &objects.objects {
        let (Some(instance), Some(model)) = (object.instance, object.model) else { continue };
        let Some(model_data) = objects.models.get(model as usize) else { continue };
        let key = (model, object.regions.permutations.clone());
        let pieces = built.entry(key).or_insert_with(|| meshes(scene, model_data, &object.regions)).clone();
        if pieces.is_empty() {
            empty += 1;
        }
        for (mesh, node) in pieces {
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
    PlacedObjects { first_object, instances: first_instance..scene.instances.len() as u32, builds: built.len(), empty }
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
    fn placed_object(definition: u32, variant: &str, transform: [f32; 12]) -> Halo3LevelObject {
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
        let model = |name: &str, markers: Vec<ModelMarker>| Halo3ObjectModel { render_model: name.into(), lod_render_model: None, regions: Vec::new(), markers, missing_marker_gives_none: false };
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
        use crate::app::model_preview::functions::halo3_test_functions;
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
