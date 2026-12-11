//! Halo 3's lights in a level: where they come from, what they are, and
//! which a view draws as simple (in-shader) or expensive (a pass of their
//! own) lights. Owned by B-7.
//!
//! Sources (2-h3-placed §7.1):
//! - scenario `light volumes[]` (`light_new_from_scenario`, Ares
//!   `objects/lights.cpp:1909`, G `0x18039DCF8`): every element, `not
//!   automatically` too, except `lightmap type` = `lightmaps only` without a
//!   `Lens Flare`;
//! - each active BSP's `markers[]` with a `marker light palette index`
//!   (`structure_bsp_light_place`, Ares `lights.cpp:2014`, G `0x18039D81C`);
//! - `ligh` attachments of objects.
//!
//! Per view (§7.3): `light_prepare_for_window`'s priority and distance fade
//! (G `0x18039E740`), `light_theoretically_produces_light` (G
//! `0x1803A0148`), then the two paths of
//! `fade_and_process_highest_priority_visible_lights` (G `0x1802A4EEC`):
//! simple lights become `s_simple_light` rows (`initialize_simple_light`,
//! G `0x1802A4D38`) that every lit pass reads; flagged frustum lights get
//! their own shadow map and additive `dynamic_light` pass.
//!
//! A still view takes every light at fade 100 under the caps, as §7.3
//! allows. Cluster visibility is not tested (a light is listed when its
//! sphere meets the view frustum). The expensive pass itself is not drawn
//! here: [`ExpensiveLight`] carries its geometry and shadow camera.

use blam_sim::scenario::scenario_constants::BspIndex;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::{TagProvider, TagRef};
use blam_sim::render::render_objects_static_lighting::euler_basis;
use blam_tags::TagStruct;
use blam_tags::math::RealVector3d;

use super::objects::{Halo3LevelObjects, dot3, elements, has_flag, length3, normalize3, tag_ref};
use crate::app::model_preview::common::named_function::NamedFunction;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::{DepthConvention, Mat4, look_along};
use crate::app::model_preview::next::scene::bounds::{BoundingSphere, SphereTest, sphere_test};

/// `k_light_priority_near` (Ares `lights.cpp:305`, `0x180F2C820`), by `near
/// priority` option.
pub const PRIORITY_NEAR: [f32; 12] = [5.0, 20.0, 9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0, -5.0];
/// `k_light_priority_far` (`0x180F2C850`), by `far priority` option.
pub const PRIORITY_FAR: [f32; 12] = [0.0, 10.0, 3.0, 2.0, 1.0, 0.5, 0.0, -0.5, -1.0, -2.0, -3.0, -10.0];
/// `k_light_priority_bias_power` (`0x180F2C880`), by `transition distance`.
pub const PRIORITY_POWER: [f32; 6] = [1.0, 3.0, 1.7, 1.0, 0.6, 0.3];

/// `add_simple_light_to_draw_list`'s fallbacks (the GL preview's
/// `h3/lights.rs`): a range of 5 and a cone of 0.5 for none.
const FALLBACK_DISTANCE: f32 = 5.0;
const FALLBACK_CONE: f32 = 0.5;
/// The simple-light slots the shaders have (640 bytes: 8 × 5 `float4`).
pub const SIMPLE_LIGHT_SLOTS: usize = 8;

/// A `light` tag (2-h3-placed §7.2), read by field name.
#[derive(Debug, Clone)]
pub struct Halo3LightTag {
    pub path: String,
    /// `allow shadows and gels`: "expensive".
    pub allow_shadows_and_gels: bool,
    pub shadow_casting: bool,
    pub first_person_only: bool,
    pub never_priority_cull: bool,
    pub frustum: bool,
    pub maximum_distance: f32,
    pub near_width: f32,
    pub height_scale: f32,
    /// Radians (loose tags hold degrees, 2-h3-placed §14).
    pub field_of_view: f32,
    pub(in crate::app::model_preview) color: Option<NamedFunction>,
    pub(in crate::app::model_preview) intensity: Option<NamedFunction>,
    pub gel: Option<String>,
    /// `distance diffusion`, the light's size.
    pub diffusion: f32,
    pub smoothness: f32,
    pub spherical: f32,
    pub destroy_after: f32,
    /// `near priority`, `far priority`, `transition distance` option indices.
    pub priority: (usize, usize, usize),
    pub lens_flare: Option<TagRef>,
}

impl Halo3LightTag {
    fn read(path: &str, root: &TagStruct<'_>) -> Self {
        let index = |name: &str| root.field(name).and_then(|f| f.enum_index()).map_or(0, |i| i.max(0) as usize);
        Self {
            path: path.to_owned(),
            allow_shadows_and_gels: has_flag(root, "flags", "allow shadows and gels"),
            shadow_casting: has_flag(root, "flags", "shadow casting"),
            first_person_only: has_flag(root, "flags", "render first person only"),
            never_priority_cull: has_flag(root, "flags", "never priority cull"),
            frustum: root.field("type").is_some_and(|f| f.enum_is("frustum")),
            maximum_distance: root.read_real("maximum distance").unwrap_or(0.0),
            near_width: root.read_real("frustum near width").unwrap_or(0.0),
            height_scale: root.read_real("frustum height scale").unwrap_or(1.0),
            field_of_view: root.read_real("frustum field of view").unwrap_or(0.0).to_radians(),
            color: NamedFunction::read(*root, "color"),
            intensity: NamedFunction::read(*root, "intensity"),
            gel: root.read_tag_ref_path("gel bitmap").filter(|g| !g.is_empty()),
            diffusion: root.read_real("distance diffusion").unwrap_or(0.0),
            smoothness: root.read_real("angular smoothness").unwrap_or(0.0),
            spherical: root.read_real("percent spherical").unwrap_or(0.0),
            destroy_after: root.read_real("destroy light after").unwrap_or(0.0),
            priority: (index("near priority"), index("far priority"), index("transition distance")),
            lens_flare: tag_ref(root, "Lens Flare"),
        }
    }

    /// `light_update_state`'s colour: colour(in, range) × intensity(in,
    /// range), `in` the seconds since creation (÷ `destroy light after` when
    /// set), range 0.5 (no object function is named for an unattached light).
    pub fn color_at(&self, seconds: f32) -> [f32; 3] {
        let input = if self.destroy_after > 0.0 { seconds / self.destroy_after } else { seconds };
        let color = self.color.as_ref().map_or([1.0; 3], |f| {
            let c = f.function.evaluate_color(input, 0.5);
            [c.red, c.green, c.blue]
        });
        let intensity = self.intensity.as_ref().map_or(1.0, |f| f.function.evaluate(input, 0.5));
        color.map(|c| c * intensity)
    }

    /// Whether it is the expensive kind that draws: flagged, and a frustum
    /// with a field of view under π − 1e-4 (a sphere draws nothing there:
    /// `setup_shadow_camera_and_projection` fails, G `0x1802A3BFC`).
    pub fn expensive(&self) -> bool {
        self.allow_shadows_and_gels && self.frustum && self.field_of_view < std::f32::consts::PI - 1e-4
    }
}

/// Where a light came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightSource {
    /// A scenario `light volumes` element.
    Scenario(u32),
    /// A BSP marker.
    Marker { bsp: BspIndex, marker: u32 },
    /// An object's attachment: the object's index in
    /// [`Halo3LevelObjects::objects`] and the attachment's.
    Object { object: u32, attachment: u32 },
}

/// A light's shape as placed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightGeometry {
    pub frustum: bool,
    /// Sphere radius, or the frustum's cutoff.
    pub radius: f32,
    pub near_width: f32,
    pub height_scale: f32,
    /// Radians.
    pub field_of_view: f32,
    pub falloff: f32,
    pub cutoff: f32,
}

/// One light in the level.
#[derive(Debug, Clone)]
pub struct Halo3Light {
    pub source: LightSource,
    /// An index into [`Halo3Lights::tags`].
    pub tag: u32,
    pub position: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub target: [f32; 3],
    pub geometry: LightGeometry,
    pub cinematic_only: bool,
    /// The attachment's change colour, multiplied in.
    pub tint: Option<[f32; 3]>,
}

impl Halo3Light {
    /// Its bounding (and level-of-detail) sphere: the sphere's own, or for a
    /// frustum the sphere round its cutoff length `[inferred]` (Ares
    /// `light_update_bounding_sphere`'s frustum branch was not read).
    pub fn sphere(&self) -> BoundingSphere {
        let g = &self.geometry;
        if !g.frustum {
            return BoundingSphere { center: self.position, radius: g.radius };
        }
        let half = g.cutoff * 0.5;
        let spread = half * (g.field_of_view * 0.5).tan() + g.near_width * 0.5;
        BoundingSphere { center: std::array::from_fn(|i| self.position[i] + self.forward[i] * half), radius: (half * half + spread * spread).sqrt() }
    }
}

/// Every light of a level.
#[derive(Debug, Clone, Default)]
pub struct Halo3Lights {
    pub tags: Vec<Halo3LightTag>,
    pub lights: Vec<Halo3Light>,
    /// Scenario lights not created (`lightmaps only` without a flare).
    pub lightmap_only: usize,
    pub warnings: Vec<String>,
}

/// One BSP's marker lights: its `marker light palette` and, parallel to
/// its `markers`, each marker's `marker light palette index`.
#[derive(Debug, Clone, Default)]
pub struct MarkerLightPalette {
    pub bsp: BspIndex,
    pub palette: Vec<Option<TagRef>>,
    pub index: Vec<i16>,
}

/// Each active BSP's marker-light palette, read from its sbsp. This reads
/// every active sbsp tag once more (E-B's model does not carry the two
/// blocks); a caller that cannot afford it passes none to
/// [`halo3_level_lights`].
pub fn structure_marker_light_palettes_load(level: &Level, p: &mut dyn TagProvider) -> (Vec<MarkerLightPalette>, Vec<String>) {
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    for bsp in &level.bsps {
        let Some(structure) = level.scenario.bsps.get(usize::from(bsp.index)).and_then(|b| b.structure.as_ref()) else { continue };
        let tag = match p.read_tag(&structure.group, &structure.path) {
            Ok(tag) => tag,
            Err(error) => {
                warnings.push(format!("{}: {error}", structure.path));
                continue;
            }
        };
        let root = tag.root();
        let palette: Vec<Option<TagRef>> = elements(&root, "marker light palette").iter().map(|e| tag_ref(e, "light tag")).collect();
        if palette.is_empty() {
            continue;
        }
        let index = elements(&root, "marker light palette index")
            .iter()
            .map(|e| e.read_int_any("palette index").and_then(|v| i16::try_from(v).ok()).unwrap_or(-1))
            .collect();
        out.push(MarkerLightPalette { bsp: bsp.index, palette, index });
    }
    (out, warnings)
}

/// The geometry the tag gives (no custom geometry): sphere radius = the
/// tag's `maximum distance`; frustum near width, height scale, field of view
/// from the tag, falloff = cutoff = `maximum distance` (Ares
/// `lights.cpp:968–1039`).
fn tag_geometry(tag: &Halo3LightTag) -> LightGeometry {
    LightGeometry {
        frustum: tag.frustum,
        radius: tag.maximum_distance,
        near_width: tag.near_width,
        height_scale: tag.height_scale,
        field_of_view: tag.field_of_view,
        falloff: tag.maximum_distance,
        cutoff: tag.maximum_distance,
    }
}

/// `light_new_from_scenario`'s aim: `t = normalize(target − position)`, zero
/// length → forward; a frustum with `t·forward < 0.5` → forward; the target
/// at `t × (sphere ? radius : (forward·t) × cutoff)`; a `shadow casting`
/// tag moves the position 0.001 along `t`. Returns (position, target).
pub fn aim(position: [f32; 3], forward: [f32; 3], target_point: [f32; 3], geometry: &LightGeometry, shadow_casting: bool) -> ([f32; 3], [f32; 3]) {
    let delta: [f32; 3] = std::array::from_fn(|i| target_point[i] - position[i]);
    let mut t = if length3(delta) == 0.0 { forward } else { normalize3(delta) };
    if geometry.frustum && dot3(t, forward) < 0.5 {
        t = forward;
    }
    let distance = if geometry.frustum { dot3(forward, t) * geometry.cutoff } else { geometry.radius };
    let target = std::array::from_fn(|i| position[i] + t[i] * distance);
    let position = if shadow_casting { std::array::from_fn(|i| position[i] + t[i] * 0.001) } else { position };
    (position, target)
}

#[derive(Default)]
struct TagTable {
    tags: Vec<Halo3LightTag>,
    by_path: std::collections::HashMap<String, Option<u32>>,
}

impl TagTable {
    fn get(&mut self, p: &mut dyn TagProvider, r: &TagRef, warnings: &mut Vec<String>) -> Option<u32> {
        if let Some(&known) = self.by_path.get(&r.path) {
            return known;
        }
        let read = match p.read_tag("light", &r.path) {
            Ok(tag) => {
                let light = Halo3LightTag::read(&r.path, &tag.root());
                self.tags.push(light);
                Some((self.tags.len() - 1) as u32)
            }
            Err(error) => {
                warnings.push(format!("light {}: {error}", r.path));
                None
            }
        };
        self.by_path.insert(r.path.clone(), read);
        read
    }
}

/// The scenario's and the BSPs' lights, and the objects' attached ones.
pub fn halo3_level_lights(level: &Level, markers: &[MarkerLightPalette], objects: Option<&Halo3LevelObjects>, p: &mut dyn TagProvider) -> Halo3Lights {
    let mut table = TagTable::default();
    let mut out = Halo3Lights::default();

    // Scenario light volumes, with each element's `light data` read from the
    // scenario's block (E-A keeps only position, rotation and flags).
    let scenario = p.read_tag("scenario", &level.scenario.path).ok();
    let blocks = scenario.as_ref().map(|t| elements(&t.root(), "light volumes")).unwrap_or_default();
    if !level.scenario.light_volumes.is_empty() && blocks.len() != level.scenario.light_volumes.len() {
        out.warnings.push(format!(
            "light volumes: the model has {}, the scenario's block {}; light data from the block is not used",
            level.scenario.light_volumes.len(),
            blocks.len()
        ));
    }
    for (index, placement) in level.scenario.light_volumes.iter().enumerate() {
        let Some(definition) = &placement.definition else { continue };
        let Some(tag_index) = table.get(p, definition, &mut out.warnings) else { continue };
        let tag = &table.tags[tag_index as usize];
        let data = (blocks.len() == level.scenario.light_volumes.len()).then(|| blocks[index].descend("light data")).flatten();
        let lightmap_only = data.as_ref().and_then(|d| d.read_enum_option("lightmap type")).as_deref() == Some("lightmaps only");
        if lightmap_only && tag.lens_flare.is_none() {
            out.lightmap_only += 1;
            continue;
        }
        let custom = data.as_ref().is_some_and(|d| has_flag(d, "flags", "custom geometry"));
        let cinematic_only = data.as_ref().is_some_and(|d| has_flag(d, "flags", "cinematic_only"));
        let mut geometry = tag_geometry(tag);
        if custom && let Some(d) = &data {
            geometry.frustum = d.field("type").is_some_and(|f| f.enum_is("frustum"));
            let cutoff = d.read_real("cutoff distance").unwrap_or(0.0);
            geometry.radius = cutoff;
            geometry.near_width = d.read_real("width").unwrap_or(0.0).max(1e-4);
            geometry.height_scale = d.read_real("height scale").unwrap_or(1.0);
            // An `angle` field: stored in radians.
            geometry.field_of_view = d.read_real("field of view").unwrap_or(0.0);
            geometry.falloff = d.read_real("falloff distance").unwrap_or(0.0);
            geometry.cutoff = cutoff;
        }
        // Zero rotation points +z: forward = M.up, up = M.left.
        let [_, left, up_axis] = euler_basis(placement.rotation);
        let position = placement.position.to_array();
        let target_point = data.as_ref().map_or(position, |d| d.read_point3d("target point").to_array());
        let (position, target) = aim(position, up_axis, target_point, &geometry, tag.shadow_casting);
        out.lights.push(Halo3Light {
            source: LightSource::Scenario(index as u32),
            tag: tag_index,
            position,
            forward: up_axis,
            up: left,
            target,
            geometry,
            cinematic_only,
            tint: None,
        });
    }

    // Marker lights: forward and "up" are rows 0 and 1 of the marker's
    // rotation matrix, scale 1.
    for palette in markers {
        let Some(bsp) = level.bsps.iter().find(|b| b.index == palette.bsp) else { continue };
        for (marker_index, &entry) in palette.index.iter().enumerate() {
            let Some(light) = usize::try_from(entry).ok().and_then(|i| palette.palette.get(i)).and_then(Option::as_ref) else { continue };
            let Some(marker) = bsp.structure.markers.get(marker_index) else { continue };
            let Some(tag_index) = table.get(p, light, &mut out.warnings) else { continue };
            let tag = &table.tags[tag_index as usize];
            let q = marker.rotation.normalized();
            let forward = (q * RealVector3d { i: 1.0, j: 0.0, k: 0.0 }).to_array();
            let up = (q * RealVector3d { i: 0.0, j: 1.0, k: 0.0 }).to_array();
            let geometry = tag_geometry(tag);
            let position = marker.position.to_array();
            let target = std::array::from_fn(|i| position[i] + forward[i] * geometry.cutoff);
            out.lights.push(Halo3Light {
                source: LightSource::Marker { bsp: palette.bsp, marker: marker_index as u32 },
                tag: tag_index,
                position,
                forward,
                up,
                target,
                geometry,
                cinematic_only: false,
                tint: None,
            });
        }
    }

    // Lights attached to objects, at the attachment's marker.
    if let Some(objects) = objects {
        for (object_index, object) in objects.objects.iter().enumerate() {
            let Some(definition) = objects.definition_of(object_index) else { continue };
            for (attachment_index, attachment) in definition.attachments.iter().enumerate() {
                if attachment.kind.group != "light" {
                    continue;
                }
                // `light_update` (Ares `lights.cpp:2101`): a weapon lying
                // loose (no parent) gives no light at all; otherwise the
                // intensity is scaled by the attachment's primary scale
                // function's value at rest (`object_get_function_value_simple`,
                // `lights.cpp:2170`; `Halo3LevelObjects::function_at_rest`),
                // and a light of colour 0 is not active.
                if object.kind == blam_sim::objects::object_placement::ObjectType::Weapon && object.parent.is_none() {
                    continue;
                }
                let (scale, _) = objects.function_at_rest(object_index, &attachment.primary_scale, OBJECT_FUNCTION_TIME);
                if scale <= 0.0 {
                    continue;
                }
                let Some(at) = objects.marker_frame(object_index, &attachment.marker) else { continue };
                let Some(tag_index) = table.get(p, &attachment.kind, &mut out.warnings) else { continue };
                let tag = &table.tags[tag_index as usize];
                if tag.first_person_only {
                    continue;
                }
                let forward = normalize3([at[0], at[1], at[2]]);
                let up = normalize3([at[6], at[7], at[8]]);
                let position = [at[9], at[10], at[11]];
                let geometry = tag_geometry(tag);
                out.lights.push(Halo3Light {
                    source: LightSource::Object { object: object_index as u32, attachment: attachment_index as u32 },
                    tag: tag_index,
                    position,
                    forward,
                    up,
                    target: std::array::from_fn(|i| position[i] + forward[i] * geometry.cutoff),
                    geometry,
                    cinematic_only: false,
                    tint: Some(attachment.change_color.and_then(|c| object.change_colors.get(c).copied()).unwrap_or([1.0; 3]).map(|c| c * scale)),
                });
            }
        }
    }

    out.tags = table.tags;
    out
}

/// The game time object lights read their attachments' functions at: the
/// level's still moment ([`STILL_TIME`](crate::app::model_preview::next::effects::systems::STILL_TIME)),
/// which a periodic function's value depends on.
pub const OBJECT_FUNCTION_TIME: f32 = crate::app::model_preview::next::effects::systems::STILL_TIME;

/// `light_prepare_for_window`: `size = clamp(lod_radius / (max(d, 0.1) ·
/// 2 · fov_scale), 0, 1) ^ power[transition]`, priority between far and near
/// by size, distance fade `clamp((priority − 0.3) · 5, 0, 1)`. (MCC halves
/// the size against Ares's `lights.cpp:2235`, which has no 2; 2-h3-placed
/// §7.3 read G `0x18039E740`.) Returns (priority, distance fade).
pub fn light_priority(tag: &Halo3LightTag, sphere: &BoundingSphere, eye: [f32; 3], fov_scale: f32) -> (f32, f32) {
    let d = length3(std::array::from_fn(|i| sphere.center[i] - eye[i])).max(0.1);
    let (near, far, transition) = tag.priority;
    let size = (sphere.radius / (d * 2.0 * fov_scale)).clamp(0.0, 1.0);
    let size = size.powf(PRIORITY_POWER.get(transition).copied().unwrap_or(1.0));
    let near = PRIORITY_NEAR.get(near).copied().unwrap_or(PRIORITY_NEAR[0]);
    let far = PRIORITY_FAR.get(far).copied().unwrap_or(PRIORITY_FAR[0]);
    let priority = (1.0 - size) * far + size * near;
    (priority, ((priority - 0.3) * 5.0).clamp(0.0, 1.0))
}

/// How a simple light falls off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightFalloff {
    pub size: f32,
    pub max_distance: f32,
    /// The cone's full angle; τ for a sphere (lit every way).
    pub cone: f32,
    pub smoothness: f32,
    pub spherical: f32,
}

/// `initialize_simple_light` (G `0x1802A4D38`), the five rows of
/// `s_simple_light` (2-h3-placed §7.3; the GL preview's `h3/lights.rs`
/// `simple_light` is the same formula).
pub fn simple_light_rows(position: [f32; 3], direction: [f32; 3], color: [f32; 3], falloff: LightFalloff) -> [[f32; 4]; 5] {
    let LightFalloff { size, max_distance, cone, smoothness, spherical } = falloff;
    let d = if max_distance > 0.0 { max_distance } else { FALLBACK_DISTANCE };
    let cone = if cone > 0.0 { cone } else { FALLBACK_CONE };
    let smoothness = if smoothness > 0.0 { smoothness } else { 1.0 };
    let squared = d * d;
    let cos_edge = (cone * 0.5).cos();
    let cone_scale = (1.0 - spherical).powf(1.0 / smoothness) / (1.0 - cos_edge);
    let color = color.map(|c| c / size.max(1e-6));
    [
        [position[0], position[1], position[2], size],
        [-direction[0], -direction[1], -direction[2], spherical],
        [color[0], color[1], color[2], smoothness],
        [size * (size + squared) / squared, cone_scale, -size / squared, -cone_scale * cos_edge],
        [squared, 0.0, 0.0, 0.0],
    ]
}

/// What `simple_lights_fx` makes of the rows at a point with normal `n`:
/// the radiance, for tests and the CPU side (HLSL `simple_lights_fx`).
pub fn simple_light_radiance(rows: &[[f32; 4]; 5], at: [f32; 3], n: [f32; 3]) -> [f32; 3] {
    let to: [f32; 3] = std::array::from_fn(|i| rows[0][i] - at[i]);
    let d2 = dot3(to, to);
    if d2 >= rows[4][0] {
        return [0.0; 3];
    }
    let l = normalize3(to);
    let axis = [rows[1][0], rows[1][1], rows[1][2]];
    let fx = (1.0 / (rows[0][3] + d2)) * rows[3][0] + rows[3][2];
    let fy = dot3(l, axis) * rows[3][1] + rows[3][3];
    let (fx, fy) = (fx.max(1e-4), fy.max(1e-4));
    let lambert = dot3(l, n).max(0.0);
    let k = fx.clamp(0.0, 1.0) * (fy.powf(rows[2][3]) + rows[1][3]).clamp(0.0, 1.0) * lambert;
    [rows[2][0] * k, rows[2][1] * k, rows[2][2] * k]
}

/// The caps (scenario `performance throttles`, else the rasterizer globals'
/// defaults: 6 simple, 2 expensive for one window) and the light scale
/// (`m_light_intensity_scale = illum_render_scale × 1 × 1`, from the camera
/// effects).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightCaps {
    pub max_simple: usize,
    pub max_expensive: usize,
    pub intensity_scale: f32,
    pub fov_scale: f32,
    /// Seconds since the lights were made.
    pub time: f32,
}

impl Default for LightCaps {
    fn default() -> Self {
        Self { max_simple: 6, max_expensive: 2, intensity_scale: 1.0, fov_scale: 1.0, time: 0.0 }
    }
}

/// A simple light this view draws.
#[derive(Debug, Clone, PartialEq)]
pub struct SimpleLight {
    pub light: u32,
    pub rows: [[f32; 4]; 5],
}

/// An expensive light this view draws in its own pass.
#[derive(Debug, Clone, PartialEq)]
pub struct ExpensiveLight {
    pub light: u32,
    /// The simple-light buffer of its pass: this light alone (origin,
    /// colour × scale, size, `d` = cutoff, direction = skew, angle = fov).
    pub rows: [[f32; 4]; 5],
    /// The frustum's apex.
    pub origin: [f32; 3],
    /// The shadow camera (direct reversed depth), for `shadow casting`.
    pub shadow_view: View,
    pub shadow_casting: bool,
    /// `m_light_intensity_scale × distance_fade²` this frame; `rows`
    /// already hold it.
    pub scale: f32,
}

/// The lights a view draws.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViewLights {
    pub simple: Vec<SimpleLight>,
    pub expensive: Vec<ExpensiveLight>,
    /// Lights that passed the view and `light_theoretically_produces_light`.
    pub visible: usize,
}

impl ViewLights {
    /// `simple_lights` as the lit passes read it: 8 rows of 5 `float4` (640
    /// bytes), unused rows zero; the count goes in `simple_light_count`.
    pub fn simple_block(&self) -> Vec<u8> {
        let mut out = vec![0u8; SIMPLE_LIGHT_SLOTS * 5 * 16];
        for (slot, light) in self.simple.iter().take(SIMPLE_LIGHT_SLOTS).enumerate() {
            for (r, row) in light.rows.iter().enumerate() {
                for (c, v) in row.iter().enumerate() {
                    let at = ((slot * 5 + r) * 4 + c) * 4;
                    out[at..at + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        out
    }

    pub fn simple_count(&self) -> u32 {
        self.simple.len().min(SIMPLE_LIGHT_SLOTS) as u32
    }
}

/// A reversed perspective with a far plane, writing direct depth: `n(f −
/// d) / (d(f − n))`, 1 at `n`, 0 at `f`. `fov` is horizontal; `aspect` the
/// height over the width.
pub fn reversed_perspective(fov: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let x = 1.0 / (fov * 0.5).tan().max(1e-6);
    let y = x / aspect.max(1e-6);
    let a = near / (far - near);
    [[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, a, -1.0], [0.0, 0.0, a * far, 0.0]]
}

impl Halo3Lights {
    /// The light's colour this frame, its tint applied.
    pub fn color(&self, light: &Halo3Light, time: f32) -> [f32; 3] {
        let tag = &self.tags[light.tag as usize];
        let c = tag.color_at(time);
        let tint = light.tint.unwrap_or([1.0; 3]);
        std::array::from_fn(|i| c[i] * tint[i])
    }

    /// The lights `view` draws: those whose sphere meets the view, that are
    /// active (a colour channel > 0.08), not cinematic-only and not faded by
    /// distance, at most 50 (Ares `visibility_collection.h:122`); then
    /// `never priority cull` lights, then the rest by priority, simple and
    /// expensive each under its cap. Scale = intensity scale × distance
    /// fade² (fade 100).
    pub fn for_view(&self, view: &View, caps: &LightCaps) -> ViewLights {
        let planes = view.frustum();
        let mut visible: Vec<(u32, f32, f32, [f32; 3])> = Vec::new();
        for (index, light) in self.lights.iter().enumerate() {
            let tag = &self.tags[light.tag as usize];
            if light.cinematic_only || tag.first_person_only {
                continue;
            }
            let sphere = light.sphere();
            if sphere_test(&planes, &sphere) == SphereTest::Outside {
                continue;
            }
            let color = self.color(light, caps.time);
            let (priority, fade) = light_priority(tag, &sphere, view.position, caps.fov_scale);
            if color.iter().all(|&c| c <= 0.08) || fade <= 0.0 {
                continue;
            }
            visible.push((index as u32, priority, fade, color));
            if visible.len() >= 50 {
                break;
            }
        }
        let count = visible.len();
        // `never priority cull` first, then by priority (stable).
        visible.sort_by(|a, b| {
            let never = |i: u32| self.tags[self.lights[i as usize].tag as usize].never_priority_cull;
            never(b.0).cmp(&never(a.0)).then(b.1.total_cmp(&a.1))
        });
        let mut out = ViewLights { visible: count, ..ViewLights::default() };
        for (index, _, fade, color) in visible {
            let light = &self.lights[index as usize];
            let tag = &self.tags[light.tag as usize];
            let scale = caps.intensity_scale * fade * fade;
            let color = color.map(|c| c * scale);
            let never = tag.never_priority_cull;
            if tag.allow_shadows_and_gels {
                if !tag.expensive() || (out.expensive.len() >= caps.max_expensive && !never) {
                    continue;
                }
                out.expensive.push(self.expensive(index, light, tag, color, scale));
            } else {
                if out.simple.len() >= caps.max_simple.min(SIMPLE_LIGHT_SLOTS) && !never {
                    continue;
                }
                if out.simple.len() >= SIMPLE_LIGHT_SLOTS {
                    continue;
                }
                // Position, forward, distance and field of view from the
                // tag, never custom geometry (G `0x1802A5438`).
                let falloff = LightFalloff {
                    size: tag.diffusion,
                    max_distance: tag.maximum_distance,
                    cone: if tag.frustum { tag.field_of_view } else { std::f32::consts::TAU },
                    smoothness: tag.smoothness,
                    spherical: if tag.frustum { tag.spherical } else { 1.0 },
                };
                out.simple.push(SimpleLight { light: index, rows: simple_light_rows(light.position, light.forward, color, falloff) });
            }
        }
        out
    }

    /// Light `index`'s expensive pass at rest: its colour at `time`, scale
    /// 1 (the per-frame scale is applied on top); none for a light that is
    /// not the drawing expensive kind.
    pub fn expensive_at_rest(&self, index: usize, time: f32) -> Option<ExpensiveLight> {
        let light = self.lights.get(index)?;
        let tag = &self.tags[light.tag as usize];
        tag.expensive().then(|| self.expensive(index as u32, light, tag, self.color(light, time), 1.0))
    }

    /// The expensive pass's geometry (G `0x18039EC5C`): `skew = (target −
    /// position) / ((target − position)·forward)`, apex `origin = position −
    /// skew · near_width / (2 tan(fov / 2))`; the shadow camera at the apex
    /// along forward, `z_far = offset + cutoff`, `z_near = max(offset,
    /// z_far / 100)` (Ares `render/render_lights.cpp:167–271`). The gel's
    /// aspect is not read: the frustum takes the height scale alone.
    fn expensive(&self, index: u32, light: &Halo3Light, tag: &Halo3LightTag, color: [f32; 3], scale: f32) -> ExpensiveLight {
        let g = &light.geometry;
        let delta: [f32; 3] = std::array::from_fn(|i| light.target[i] - light.position[i]);
        let along = dot3(delta, light.forward);
        let skew = if along.abs() > 1e-6 { delta.map(|v| v / along) } else { light.forward };
        let tangent = (g.field_of_view.max(1e-4) * 0.5).tan();
        let offset = g.near_width / (2.0 * tangent);
        let origin = std::array::from_fn(|i| light.position[i] - skew[i] * offset);
        let far = offset + g.cutoff;
        let near = offset.max(far / 100.0).max(1e-3);
        let aspect = if g.height_scale > 0.0 { g.height_scale } else { 1.0 };
        let shadow_view = View {
            position: origin,
            view: look_along(origin, light.forward, light.up),
            projection: reversed_perspective(g.field_of_view.max(1e-4), aspect, near, far.max(near + 1e-3)),
            size: [512, 512],
            forward: light.forward,
            depth: DepthConvention::Direct,
        };
        let falloff = LightFalloff { size: tag.diffusion, max_distance: g.cutoff, cone: g.field_of_view, smoothness: tag.smoothness, spherical: tag.spherical };
        ExpensiveLight {
            light: index,
            rows: simple_light_rows(origin, normalize3(skew), color, falloff),
            origin,
            shadow_view,
            shadow_casting: tag.shadow_casting,
            scale,
        }
    }
}

// ---------------------------------------------------------------------------
// GPU: expensive lights (round 2)
//
// Per drawing expensive light (`allow shadows and gels`, a frustum), as
// `c_lights_view::render` orders it: if it casts, its shadow map from its
// shadow camera (every caster mirror whose sphere meets the light's
// frustum, objects and structure alike; G `0x18039EC5C`'s camera, 512²),
// then its light added into the first lit target. The engine re-draws the
// lit geometry with each material's `dynamic_light` entry; here a volume
// round the light (its bounding sphere's cube, back faces) lights each
// pixel from the frame's own targets instead: world position from the
// depth, albedo and normal from the albedo pass's targets (`normal × 2 −
// 1`, as `shadow_apply.hlsl` reads the normal buffer), the light's
// `s_simple_light` rows (`simple_lights_fx`'s falloff) and its shadow map
// (bias 0.0008, one tap). `[inferred]`: no specular and no gel (each
// material's own), and the dark target is not written. The per-frame
// scale rides in the instance record's fade.

use std::sync::Arc;

use super::shadows::{
    DRAW_HEADER_WGSL, Halo3LightingRig, RECORDS_WGSL, RigFrame, RigTargets, WORLD_AT_WGSL, block, invert4, mat4_floats, volume_mesh,
    wgsl_stage,
};
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey};
use crate::app::model_preview::next::gpu::{PassState, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::material::{DrawContext, MaterialTexture};
use crate::app::model_preview::next::scene::{
    DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshEntry, MeshId, PassRef,
    PickId, VertexKind,
};
use super::level_frame::{Halo3Layer, Halo3Slot};
use crate::app::model_preview::next::stages::TargetRef;

/// Expensive lights' volumes, drawn only by light-apply stages.
pub const LIGHT_VOLUME: DrawableTags = DrawableTags::LIGHT_VOLUME;
/// The volume pass that adds a light.
pub const LIGHT_APPLY: EntryName = EntryName("halo3_light_apply");
/// The light pass's shadow comparison bias (`render_lights`' z mode 4:
/// bias 0.0008).
pub const LIGHT_SHADOW_BIAS: f32 = 0.0008;

/// The light pass's source.
pub fn light_apply_source() -> String {
    format!(
        r"struct Draw {{
{DRAW_HEADER_WGSL}    inverse_view_proj: mat4x4<f32>,
    shadow_view_proj: mat4x4<f32>,
    rows: array<vec4<f32>, 5>,
    // x: casts a shadow; y: albedo bound; z: normal bound; w: map side.
    settings: vec4<f32>,
}};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var zbuffer: texture_2d<f32>;
@group(1) @binding(2) var shadow_map: texture_2d<f32>;
@group(1) @binding(4) var albedo_buffer: texture_2d<f32>;
@group(1) @binding(6) var normal_buffer: texture_2d<f32>;
{RECORDS_WGSL}
{WORLD_AT_WGSL}
struct VsOut {{
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) scale: f32,
}};

@vertex
fn vs_light(@location(0) position: vec3<f32>, @builtin(instance_index) i: u32) -> VsOut {{
    let r = records[i];
    var out: VsOut;
    out.clip = to_clip(draw.view_proj * vec4<f32>(place(r, position), 1.0));
    out.scale = r.fade.x;
    return out;
}}

@fragment
fn fs_light(i: VsOut) -> @location(0) vec4<f32> {{
    let pix = vec2<i32>(i.clip.xy);
    let d = textureLoad(zbuffer, pix, 0).r;
    if (d <= 0.0) {{
        discard;
    }}
    let w = world_at(i.clip.xy, d);
    let toward = draw.rows[0].xyz - w;
    let d2 = dot(toward, toward);
    if (d2 >= draw.rows[4].x) {{
        discard;
    }}
    let l = normalize(toward);
    let fx = max(1e-4, (1.0 / (draw.rows[0].w + d2)) * draw.rows[3].x + draw.rows[3].z);
    let fy = max(1e-4, dot(l, draw.rows[1].xyz) * draw.rows[3].y + draw.rows[3].w);
    let falloff = clamp(fx, 0.0, 1.0) * clamp(pow(fy, draw.rows[2].w) + draw.rows[1].w, 0.0, 1.0);
    var n = l;
    if (draw.settings.z > 0.5) {{
        n = normalize(textureLoad(normal_buffer, pix, 0).xyz * 2.0 - 1.0);
    }}
    var shadow = 1.0;
    if (draw.settings.x > 0.5) {{
        let s = draw.shadow_view_proj * vec4<f32>(w, 1.0);
        if (s.w <= 0.0) {{
            discard;
        }}
        let q = s.xyz / s.w;
        if (any(abs(q.xy) > vec2<f32>(1.0)) || q.z < 0.0 || q.z > 1.0) {{
            discard;
        }}
        let side = draw.settings.w;
        let t = clamp(floor((q.xy + 1.0) * 0.5 * side), vec2<f32>(0.0), vec2<f32>(side - 1.0));
        let stored = textureLoad(shadow_map, vec2<i32>(t), 0).r;
        shadow = select(0.0, 1.0, stored <= q.z + {bias});
    }}
    var albedo = vec3<f32>(1.0);
    if (draw.settings.y > 0.5) {{
        albedo = textureLoad(albedo_buffer, pix, 0).rgb;
    }}
    let rgb = draw.rows[2].rgb * i.scale * falloff * max(dot(n, l), 0.0) * shadow * albedo * draw.eye.w;
    return vec4<f32>(rgb, 0.0);
}}
",
        bias = LIGHT_SHADOW_BIAS,
    )
}

/// Back faces, no depth, added into the first lit target.
pub fn light_apply_state() -> PassState {
    let mut state = PassState { depth_write: false, cull: CullKey::FRONT, ..PassState::blended(BlendKey::additive()) };
    for mask in state.write_mask.iter_mut().skip(1) {
        *mask = 0;
    }
    state
}

/// One expensive light's pass: its rows at rest (scale 1) and its shadow
/// camera's matrix.
pub struct LightApplyMaterial {
    rows: [[f32; 4]; 5],
    shadow_view_proj: crate::app::model_preview::next::camera::projection::Mat4,
    shadow_casting: bool,
    targets: RigTargets,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl MaterialPasses for LightApplyMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == LIGHT_APPLY).then(|| PassRef {
            vertex: self.vertex.id(),
            fragment: Some(self.fragment.id()),
            layout: super::shadows::position_layout().id(),
            interface: None,
            state: light_apply_state(),
        })
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|s| s.id() == id).cloned()
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        let point = SamplerState::point_clamp();
        let t = &self.targets;
        vec![
            MaterialTexture::frame(t.depth, point),
            MaterialTexture::frame(t.light_shadow(), point),
            MaterialTexture::frame(t.albedo.unwrap_or(t.depth), point),
            MaterialTexture::frame(t.normal.unwrap_or(t.depth), point),
        ]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        let inverse = invert4(&draw.view.view_projection()).unwrap_or(crate::app::model_preview::next::camera::projection::MAT4_IDENTITY);
        let mut values: Vec<f32> = mat4_floats(&inverse).chain(mat4_floats(&self.shadow_view_proj)).collect();
        values.extend(self.rows.iter().flatten());
        let flag = |b: bool| if b { 1.0 } else { 0.0 };
        values.extend([flag(self.shadow_casting), flag(self.targets.albedo.is_some()), flag(self.targets.normal.is_some()), super::shadows::SHADOW_RESOLUTION as f32]);
        block(&values)
    }
}

/// A unit cube (−1..1), outward faces.
pub fn cube_mesh(material: MaterialId) -> crate::app::model_preview::next::scene::MeshDesc {
    let positions: Vec<[f32; 3]> = (0..8).map(|i| [if i & 1 != 0 { 1.0 } else { -1.0 }, if i & 2 != 0 { 1.0 } else { -1.0 }, if i & 4 != 0 { 1.0 } else { -1.0 }]).collect();
    let faces: [[u32; 4]; 6] = [[0, 1, 3, 2], [4, 5, 7, 6], [0, 1, 5, 4], [2, 3, 7, 6], [0, 2, 6, 4], [1, 3, 7, 5]];
    let triangles: Vec<[u32; 3]> = faces.iter().flat_map(|f| [[f[0], f[1], f[2]], [f[0], f[2], f[3]]]).collect();
    volume_mesh(&positions, &triangles, material)
}

/// Add a volume per drawing expensive light to the rig's layer.
pub(super) fn add_light_volumes(rig: &mut Halo3LightingRig, layer: &mut Halo3Layer, lights: &Halo3Lights) {
    let source: Arc<str> = Arc::from(light_apply_source());
    let cube = cube_mesh(MaterialId(0));
    for (index, light) in lights.lights.iter().enumerate() {
        let Some(at_rest) = lights.expensive_at_rest(index, 0.0) else { continue };
        let sphere = light.sphere();
        layer.materials.push(MaterialEntry {
            passes: Arc::new(LightApplyMaterial {
                rows: at_rest.rows,
                shadow_view_proj: at_rest.shadow_view.view_projection(),
                shadow_casting: at_rest.shadow_casting,
                targets: rig.targets.clone(),
                vertex: wgsl_stage("halo3 light apply", &source, "vs_light"),
                fragment: wgsl_stage("halo3 light apply", &source, "fs_light"),
            }),
        });
        let mut desc = cube.clone();
        desc.parts[0].material = MaterialId((layer.materials.len() - 1) as u32);
        layer.meshes.push(MeshEntry { desc });
        let r = sphere.radius.max(1e-3);
        let c = sphere.center;
        layer.instances.push(Instance {
            mesh: MeshId((layer.meshes.len() - 1) as u32),
            transform: [r, 0.0, 0.0, 0.0, r, 0.0, 0.0, 0.0, r, c[0], c[1], c[2]],
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: LIGHT_VOLUME,
            pick: PickId::new(12, index as u32),
        });
        rig.light_volumes.insert(index as u32, (layer.instances.len() - 1) as u32);
    }
    rig.stats.light_volumes = rig.light_volumes.len();
}

/// This frame's expensive-light stages: per light the view draws, its
/// shadow map (if it casts) then its volume.
pub(super) fn light_stages(rig: &Halo3LightingRig, instance_base: u32, frame: &RigFrame<'_>) -> Vec<(Halo3Slot, crate::app::model_preview::next::stages::StageDesc)> {
    let mut out = Vec::new();
    let lights = frame.lights.for_view(frame.view, frame.caps);
    for e in &lights.expensive {
        let Some(&volume) = rig.light_volumes.get(&e.light) else { continue };
        if e.shadow_casting {
            let planes = e.shadow_view.frustum();
            let casters: Vec<(u32, f32)> = rig.mirrors_in(&planes).into_iter().map(|local| (instance_base + local, 1.0)).collect();
            out.push((Halo3Slot::Lights, rig.generate_stage("halo3 light shadow", rig.targets.light_shadow(), e.shadow_view, casters, super::shadows::SHADOW_RESOLUTION)));
        }
        let color = vec![rig.targets.lit.first().copied().unwrap_or(TargetRef::Hdr)];
        out.push((Halo3Slot::Lights, rig.volume_stage("halo3 light apply", (LIGHT_VOLUME, LIGHT_APPLY), frame.view, vec![(instance_base + volume, e.scale)], color)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::camera::FreeCamera;
    use blam_tags::math::RealPoint3d;

    fn tag(frustum: bool) -> Halo3LightTag {
        Halo3LightTag {
            path: "t".into(),
            allow_shadows_and_gels: false,
            shadow_casting: false,
            first_person_only: false,
            never_priority_cull: false,
            frustum,
            maximum_distance: 10.0,
            near_width: 0.0,
            height_scale: 1.0,
            field_of_view: 1.0,
            color: None,
            intensity: None,
            gel: None,
            diffusion: 1.0,
            smoothness: 1.0,
            spherical: 0.0,
            destroy_after: 0.0,
            priority: (0, 0, 0),
            lens_flare: None,
        }
    }

    /// The rows match the GL preview's `simple_light` on the same inputs
    /// (its tests' numbers): size 2, range 10, a cone of 1, smooth 1.
    #[test]
    fn simple_light_rows_follow_initialize_simple_light() {
        let falloff = LightFalloff { size: 2.0, max_distance: 10.0, cone: 1.0, smoothness: 1.0, spherical: 0.0 };
        let rows = simple_light_rows([0.0; 3], [1.0, 0.0, 0.0], [1.0; 3], falloff);
        assert_eq!(rows[0], [0.0, 0.0, 0.0, 2.0]);
        assert_eq!(rows[1], [-1.0, -0.0, -0.0, 0.0]);
        assert_eq!(rows[2], [0.5, 0.5, 0.5, 1.0], "colour over size");
        assert!((rows[3][0] - 2.0 * 102.0 / 100.0).abs() < 1e-6);
        assert!((rows[3][2] + 0.02).abs() < 1e-6);
        let cos = 0.5f32.cos();
        assert!((rows[3][1] - 1.0 / (1.0 - cos)).abs() < 1e-4);
        assert!((rows[3][3] + cos / (1.0 - cos)).abs() < 1e-4);
        assert_eq!(rows[4][0], 100.0);
        // Fallbacks: no range → 5, no cone → 0.5.
        let none = simple_light_rows([0.0; 3], [0.0, 0.0, 1.0], [1.0; 3], LightFalloff { max_distance: 0.0, cone: 0.0, ..falloff });
        assert_eq!(none[4][0], 25.0);
        // Radiance: inside the cone lights, outside does not, past the range nothing.
        let r = simple_light_rows([0.0; 3], [1.0, 0.0, 0.0], [1.0; 3], falloff);
        assert!(simple_light_radiance(&r, [3.0, 0.0, 0.0], [-1.0, 0.0, 0.0])[0] > 0.0);
        let inside = simple_light_radiance(&r, [3.0, 0.0, 0.0], [-1.0, 0.0, 0.0])[0];
        let outside = simple_light_radiance(&r, [0.0, 3.0, 0.0], [0.0, -1.0, 0.0])[0];
        assert!(outside < inside * 1e-2, "outside the cone only the 1e-4 floor is left: {outside} vs {inside}");
        assert_eq!(simple_light_radiance(&r, [11.0, 0.0, 0.0], [-1.0, 0.0, 0.0]), [0.0; 3], "past the range");
    }

    /// A default tag at fov scale 1 is full to 5 radii and gone from 8.33
    /// (2-h3-placed §7.3); Ares's size without the 2 would keep it to 16.7.
    #[test]
    fn a_default_light_fades_from_five_radii_to_eight_and_a_third() {
        let t = tag(false);
        let sphere = BoundingSphere { center: [0.0; 3], radius: 1.0 };
        let at = |d: f32| light_priority(&t, &sphere, [d, 0.0, 0.0], 1.0).1;
        assert_eq!(at(4.9), 1.0);
        assert!(at(6.5) > 0.0 && at(6.5) < 1.0);
        assert_eq!(at(8.4), 0.0);
        assert_eq!(at(12.0), 0.0, "must disagree with Ares's rule, which still lights at 12");
    }

    #[test]
    fn a_scenario_light_aims_at_its_target() {
        let frustum = LightGeometry { frustum: true, radius: 20.0, near_width: 1.0, height_scale: 1.0, field_of_view: 1.0, falloff: 20.0, cutoff: 20.0 };
        let (position, target) = aim([0.0; 3], [0.0, 0.0, 1.0], [0.0, 1.0, 10.0], &frustum, false);
        assert_eq!(position, [0.0; 3]);
        let t = normalize3([0.0, 1.0, 10.0]);
        assert!((target[2] - t[2] * t[2] * 20.0).abs() < 1e-3, "{target:?}");
        // Off by more than 60°: forward.
        let (_, behind) = aim([0.0; 3], [0.0, 0.0, 1.0], [10.0, 0.0, 1.0], &frustum, false);
        assert_eq!(behind, [0.0, 0.0, 20.0]);
        let sphere = LightGeometry { frustum: false, radius: 4.0, ..frustum };
        let (moved, target) = aim([0.0; 3], [0.0, 0.0, 1.0], [10.0, 0.0, 0.0], &sphere, true);
        assert_eq!(target, [4.0, 0.0, 0.0], "a sphere aims anywhere, at its radius");
        assert!((moved[0] - 0.001).abs() < 1e-7, "a shadow-casting tag steps 0.001 along");
        // Zero rotation's M.up is +z.
        let [_, _, up] = euler_basis(blam_tags::math::RealEulerAngles3d { yaw: 0.0, pitch: 0.0, roll: 0.0 });
        assert_eq!(up, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn a_view_splits_simple_and_expensive_lights_under_the_caps() {
        let camera = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 1.2, speed: 1.0 };
        let view = camera.view([640, 360]);
        let mut expensive = tag(true);
        expensive.allow_shadows_and_gels = true;
        expensive.shadow_casting = true;
        expensive.near_width = 1.0;
        let mut sphere_flagged = tag(false);
        sphere_flagged.allow_shadows_and_gels = true;
        let mut lights = Halo3Lights { tags: vec![tag(false), expensive, sphere_flagged], ..Default::default() };
        let light = |t: u32, x: f32| Halo3Light {
            source: LightSource::Scenario(0),
            tag: t,
            position: [x, 0.0, 0.0],
            forward: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            target: [x + 10.0, 0.0, 0.0],
            geometry: tag_geometry(&lights_tag(t)),
            cinematic_only: false,
            tint: None,
        };
        fn lights_tag(t: u32) -> Halo3LightTag {
            let mut x = tag(t == 1);
            x.near_width = 1.0;
            x
        }
        lights.lights = (0..10).map(|i| light(0, 3.0 + i as f32 * 0.5)).collect();
        lights.lights.push(light(1, 4.0));
        lights.lights.push(light(2, 4.0));
        lights.lights.push(light(0, -50.0)); // behind the camera
        let out = lights.for_view(&view, &LightCaps::default());
        assert_eq!(out.simple.len(), 6, "the default simple cap");
        assert_eq!(out.expensive.len(), 1, "the flagged sphere draws nothing");
        assert_eq!(out.simple_count(), 6);
        assert_eq!(out.simple_block().len(), 640);
        let e = &out.expensive[0];
        assert!(e.origin[0] < 4.0, "the apex sits behind the near plane");
        let clip = e.shadow_view.clip([12.0, 0.0, 0.0]);
        let depth = clip[2] / clip[3];
        assert!((0.0..=1.0).contains(&depth), "a point inside the frustum lands in depth {depth}");
        assert!(out.simple.iter().all(|s| s.light != 12), "the light behind is not drawn");
    }

    /// 040_voi's light volumes (4 in the kit census): read, aimed and typed.
    #[test]
    fn voi_light_volumes_are_placed() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/solo/040_voi/040_voi.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, "levels\\solo\\040_voi\\040_voi", None, &CreationOptions::default()).expect("040_voi loads");
        let lights = halo3_level_lights(&level, &[], None, &mut provider);
        println!(
            "040_voi: {} light volumes, {} lights, {} tags, {} lightmap-only, {} warnings",
            level.scenario.light_volumes.len(),
            lights.lights.len(),
            lights.tags.len(),
            lights.lightmap_only,
            lights.warnings.len()
        );
        for w in &lights.warnings {
            println!("  warning: {w}");
        }
        assert_eq!(lights.lights.len() + lights.lightmap_only, level.scenario.light_volumes.iter().filter(|l| l.definition.is_some()).count());
        for light in &lights.lights {
            assert!((length3(light.forward) - 1.0).abs() < 1e-3);
            assert!(light.geometry.radius >= 0.0);
        }
    }
}
