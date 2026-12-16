//! Halo CE's dynamic lights in a level: the `light` attachments of placed
//! objects whose tag is `dynamic`, as point lights on objects and as the
//! structure's diffuse light pass (pass 8). Package W10b.
//!
//! The game (MCC `haloce_mcc_tag_test.exe`):
//!
//! - **Where a light is** (`light_new` / `light_reconnect_to_map`, 2-ce §6.3):
//!   at the first slot of its attachment's marker on the object
//!   (`object_get_marker_by_name`, the origin when the name finds none),
//!   pointing along the marker's forward with its up.
//! - **Its value**: the object's output its attachment's `primary scale`
//!   names (1 with none); colour `rgb_colors_interpolate_and_scale` of the
//!   tag's bounds by the attachment's change colour; radius `radius ×
//!   lerp(radius modifier)` (`lights_preprocess_scene` MCC `0x7FB590`).
//! - **Objects** (`find_point_lights_for_object_in_cluster` MCC `0x7F94E0`,
//!   2-ce §2.7): the two lights reaching the object's sphere (`d < radius +
//!   object radius`) with the best `brightness(colour) × (1 − d²/r²)`,
//!   skipping its own under `don't light own object`; c15–c20 of the model
//!   stages ([`ce_object_point_lights`]).
//! - **Structure** (`lights_render_diffuse` MCC `0x7FC690`): per light the
//!   surfaces in its sphere ([`halo1_light_bounding_sphere`]) redrawn by
//!   `environment_diffuse_light.vsh` + `fx/env_diffuse_lights.psh`
//!   (`_rasterizer_environment_diffuse_lights_begin` `0x8484C0`, per light
//!   `0x847FA0`, per surface `0x8486F0`): texture 0 the bump map (none
//!   under `bump map is specular mask`), 1 the light's `primary cube map`
//!   (the gel), 2 `rasterizer data.distance attenuation` (border 0), 3
//!   `vector normalization`; c10–c12 the bump scale and the base map's
//!   animation, c13–c17 the light ([`halo1_diffuse_light_constants`], the gel
//!   turned by its yaw, pitch and roll functions); pixel c0 the light's
//!   colour, c1 the shader's `material color`. Blend ONE, ONE on RGB, alpha
//!   test above 0 (in the shader), depth EQUAL, not written, culled CCW.
//!
//! The specular pass (12) is `specular_lights`. Not here: lights made by
//! effects, and the cluster partition the game draws lights from
//! (every light reaches every surface in its sphere here; the game's
//! `sub_7F9760` limits it to the clusters its sphere touches, a superset of
//! what its attenuation lets show).

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::objects::object_attachments_halo1::{
    Halo1Attachment, halo1_diffuse_light_constants, halo1_gel_basis, halo1_light_bounding_sphere,
};
use blam_sim::render::render_objects_static_lighting_halo1::brightness;
use blam_sim::scenario::scenario_level_assembly_halo1::{Halo1LevelAssembly, Halo1LightDefinition};

use super::materials::{CeObjectFunctionState, clamp_bilinear, image_texture, put, put_register, solid};
use super::receivers::{GatheredPart, gather, meets_sphere, place};
use super::structure::{
    CeEnvironmentLook, CeLinkedPass, CeStructureBuilder, CeStructureMaterial, STRUCTURE_CULL, TEXSCALE, UvAnimation, by_slot, normalization, put_component,
    put_view, structure_layout, texture_or, wrap,
};
use blam_sim::objects::object_markers_halo1::CeObjectMarkers;
use blam_sim::tag_files::tag_options_halo1::CeOption;
use blam_sim::tag_files::tag_options_halo1::PeriodicFunction;
use blam_sim::math::periodic_functions_halo1::periodic_evaluate;
use blam_sim::math::color_math::RgbInterpolation;
use blam_sim::math::color_math::rgb_colors_interpolate;
use blam_sim::tag_files::tag_fields::has_flag;
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::render::render_globals_dx9::CE_POINT_LIGHT_ROWS;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::decode_game_image;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::normalize;
use blam_sim::math::bounds::transform_point;
use blam_sim::math::bounds::transform_vector;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_shade::interface::TextureKind as InterfaceTextureKind;
use blam_tags::bitmap::SamplerKind;

/// The dynamic lights' diffuse pass on structure (pass 8).
pub const LIGHT_DIFFUSE: EntryName = EntryName("ce dynamic light diffuse");
/// The structure triangles a light redraws: drawn only by the light stage.
pub const LIGHT_RECEIVER: DrawableTags = DrawableTags::LIGHT_VOLUME;
/// Their pick kind (as Halo 3's light volumes).
pub const LIGHT_PICK_KIND: u8 = 12;

const DIFFUSE_LIGHT_VERTEX: &str = "environment_diffuse_light.vsh";
const DIFFUSE_LIGHT_PIXEL: &str = "env_diffuse_lights.psh";
/// `FAKELIGHT_OFFSET`: c13–c17.
const LIGHT_REGISTERS: u32 = 13;

/// What a `light` tag adds to CE-E's definition for drawing it: the colour
/// interpolation, the gel and the gel's turning functions.
#[derive(Debug, Clone)]
pub(in crate::app::model_preview) struct CeLightLook {
    pub interpolation: RgbInterpolation,
    /// `primary cube map`, decoded as a cube.
    pub gel: Option<Arc<Image>>,
    /// `yaw function`/`period`, `pitch …`, `roll …` (a 0 period reads 1, as
    /// the block proc leaves it).
    pub yaw: (PeriodicFunction, f32),
    pub pitch: (PeriodicFunction, f32),
    pub roll: (PeriodicFunction, f32),
}

impl Default for CeLightLook {
    fn default() -> Self {
        Self {
            interpolation: RgbInterpolation { hsv: false, long_way: false },
            gel: None,
            yaw: (PeriodicFunction::One, 1.0),
            pitch: (PeriodicFunction::One, 1.0),
            roll: (PeriodicFunction::One, 1.0),
        }
    }
}

/// Light tags read once each.
#[derive(Default)]
pub(in crate::app::model_preview) struct CeLightLooks {
    known: HashMap<String, Arc<CeLightLook>>,
}

impl CeLightLooks {
    /// `path`'s look, read through `reader` the first time.
    pub fn get(&mut self, reader: &TagReader, path: &str) -> Arc<CeLightLook> {
        let key = path.to_ascii_lowercase();
        if let Some(known) = self.known.get(&key) {
            return Arc::clone(known);
        }
        let look = Arc::new(read_light_look(reader, path).unwrap_or_default());
        self.known.insert(key, Arc::clone(&look));
        look
    }
}

fn read_light_look(reader: &TagReader, path: &str) -> Option<CeLightLook> {
    let tag = reader.load(path, "light", *b"ligh").ok()?;
    let root = tag.root();
    let function = |name: &str| {
        let period = root.read_real(&format!("{name} period")).filter(|p| *p != 0.0).unwrap_or(1.0);
        (PeriodicFunction::read(root, &format!("{name} function")).unwrap_or(PeriodicFunction::One), period)
    };
    let gel = root.read_tag_ref_path("primary cube map").filter(|p| !p.is_empty()).and_then(|p| decode_game_image(reader, &p, SamplerKind::Cube, 0));
    Some(CeLightLook {
        interpolation: RgbInterpolation {
            hsv: has_flag(root, "interpolation flags", "blend in hsv"),
            long_way: has_flag(root, "interpolation flags", "...more colors"),
        },
        gel,
        yaw: function("yaw"),
        pitch: function("pitch"),
        roll: function("roll"),
    })
}

/// `rgb_colors_interpolate_and_scale` (the GL preview's `light_color`): the
/// bounds' alphas say how much of the colour the change colour tints.
/// `lower` and `upper` are `(r, g, b, a)`.
pub(in crate::app::model_preview) fn light_color(flags: RgbInterpolation, lower: [f32; 4], upper: [f32; 4], change: [f32; 3], value: f32) -> [f32; 3] {
    let rgb = |c: [f32; 4]| [c[0], c[1], c[2]];
    let color = rgb_colors_interpolate(flags, rgb(lower), rgb(upper), value);
    if lower[3] <= 0.0001 && upper[3] <= 0.0001 {
        return std::array::from_fn(|k| color[k] * change[k]);
    }
    let own = lower[3] + (upper[3] - lower[3]) * value;
    std::array::from_fn(|k| color[k] * own + change[k] * (1.0 - own))
}

/// CE-E's `(a, r, g, b)` as `(r, g, b, a)`.
fn rgba(argb: [f32; 4]) -> [f32; 4] {
    [argb[1], argb[2], argb[3], argb[0]]
}

/// One dynamic light on a level object, in the world.
#[derive(Debug, Clone)]
pub(in crate::app::model_preview) struct CeDynamicLight {
    /// Its object's [`Level::objects`](blam_sim::scenario::scenario_zone_state::Level::objects) index.
    pub object: usize,
    pub definition: Halo1LightDefinition,
    pub look: Arc<CeLightLook>,
    pub position: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub primary: Option<u8>,
    pub change_color: Option<u8>,
    pub change_colors: [[f32; 3]; 4],
    pub functions: Option<Arc<CeObjectFunctionState>>,
    /// A light an effect made (`light_new_unattached`): the value its age
    /// gives it (`1 − falloff(age / duration)` × the part's scale), in
    /// place of a function's, and a colour of the bounds alone.
    pub fixed: Option<f32>,
    /// An effect's light on the level clock: the value the light at its
    /// place has now, none while there is none (it then lights nothing).
    pub live: Option<Arc<CeLiveLight>>,
}

/// An effect light's place on the level clock (CE-FX-AUDIT): what the
/// effect scenery's feed found there at its last step
/// ([`CeParticleField::light_value_at`](crate::app::model_preview::ce::effects::CeParticleField::light_value_at)).
#[derive(Debug, Default)]
pub(in crate::app::model_preview) struct CeLiveLight(std::sync::Mutex<Option<f32>>);

impl CeLiveLight {
    pub fn set(&self, value: Option<f32>) {
        *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = value;
    }

    pub fn get(&self) -> Option<f32> {
        *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl CeDynamicLight {
    /// Whether it lights at all: a live light only while one is at its place.
    pub fn present(&self) -> bool {
        self.live.as_ref().is_none_or(|live| live.get().is_some())
    }

    /// What `object_get_function_value` gives it at `time`: 1 with no
    /// `primary scale`, else its output (0 for an object without functions).
    pub fn value(&self, time: f32) -> f32 {
        if let Some(live) = &self.live {
            return live.get().unwrap_or(0.0);
        }
        if let Some(value) = self.fixed {
            return value;
        }
        let Some(slot) = self.primary else { return 1.0 };
        self.functions.as_ref().map_or(0.0, |f| f.outputs(time)[usize::from(slot)])
    }

    pub fn color(&self, time: f32) -> [f32; 3] {
        let d = &self.definition;
        if !self.present() {
            return [0.0; 3];
        }
        if self.fixed.is_some() || self.live.is_some() {
            let rgb = |c: [f32; 4]| [c[1], c[2], c[3]];
            return rgb_colors_interpolate(self.look.interpolation, rgb(d.color_lower), rgb(d.color_upper), self.value(time));
        }
        let change = self.change_color.map_or([1.0; 3], |k| self.change_colors[usize::from(k)]);
        light_color(self.look.interpolation, rgba(d.color_lower), rgba(d.color_upper), change, self.value(time))
    }

    /// `radius × lerp(radius modifier)`.
    pub fn radius(&self, time: f32) -> f32 {
        if !self.present() {
            return 0.0;
        }
        let (lo, hi) = self.definition.radius_modifier;
        self.definition.radius * (lo + (hi - lo) * self.value(time))
    }

    /// The largest radius its value can give it.
    pub fn reach(&self) -> f32 {
        let (lo, hi) = self.definition.radius_modifier;
        self.definition.radius * lo.max(hi).max(0.0)
    }

    /// The gel's frame at `time` (MCC `0x847FA0`).
    pub fn gel_basis(&self, time: f32) -> [[f32; 3]; 3] {
        let at = |(function, period): (PeriodicFunction, f32)| periodic_evaluate(function, time / period);
        halo1_gel_basis(self.forward, self.up, at(self.look.yaw), at(self.look.pitch), at(self.look.roll))
    }

    /// `rasterizer_set_model_lighting_point_light`'s three rows: position
    /// with `1/r²`, forward with spot A, colour with spot B; and the radius.
    /// `None` when it is black or has no radius.
    pub fn point_rows(&self, time: f32) -> Option<([[f32; 4]; 3], f32)> {
        let color = self.color(time);
        let radius = self.radius(time);
        if color == [0.0; 3] || radius <= 0.0 {
            return None;
        }
        let (a, b) = self.definition.spot_terms();
        let [x, y, z] = self.position;
        let [i, j, k] = self.forward;
        let [r, g, bl] = color;
        Some(([[x, y, z, 1.0 / (radius * radius)], [i, j, k, a], [r, g, bl, b]], radius))
    }
}

/// The dynamic lights `attachments` hang on object `object`, placed by its
/// `transform` at its `markers`: each `light` attachment whose tag CE-E
/// read and is `dynamic`.
#[allow(clippy::too_many_arguments)]
pub(in crate::app::model_preview) fn ce_object_lights(
    object: usize,
    attachments: &[Halo1Attachment],
    assembly: &Halo1LevelAssembly,
    markers: &CeObjectMarkers,
    transform: &[f32; 12],
    change_colors: [[f32; 3]; 4],
    functions: Option<&Arc<CeObjectFunctionState>>,
    reader: &TagReader,
    looks: &mut CeLightLooks,
) -> Vec<CeDynamicLight> {
    let mut out = Vec::new();
    for attachment in attachments.iter().filter(|a| a.tag.group == "light") {
        let Some(definition) = assembly.lights.iter().find(|l| l.tag.path.eq_ignore_ascii_case(&attachment.tag.path)) else { continue };
        if !definition.dynamic {
            continue;
        }
        let at = markers.get(&attachment.marker, 1).first();
        out.push(CeDynamicLight {
            object,
            definition: definition.clone(),
            look: looks.get(reader, &attachment.tag.path),
            position: transform_point(transform, at.position),
            forward: normalize(transform_vector(transform, at.axes[0])),
            up: normalize(transform_vector(transform, at.axes[2])),
            primary: attachment.primary_scale,
            change_color: attachment.change_color,
            change_colors,
            functions: functions.cloned(),
            fixed: None,
            live: None,
        });
    }
    out
}

/// `lights_prepare_for_object_dynamic` for object `object` whose sphere is
/// at `center` of `reach` (2-ce §2.7): the two lights with the best score,
/// as the model stages' six rows; unused rows zero.
pub(in crate::app::model_preview) fn ce_object_point_lights(lights: &[CeDynamicLight], object: usize, center: [f32; 3], reach: f32, time: f32) -> [[f32; 4]; CE_POINT_LIGHT_ROWS] {
    let mut found: Vec<([[f32; 4]; 3], f32)> = Vec::new();
    for light in lights {
        if light.definition.dont_light_own_object && light.object == object {
            continue;
        }
        let Some((rows, radius)) = light.point_rows(time) else { continue };
        let d: [f32; 3] = std::array::from_fn(|k| rows[0][k] - center[k]);
        let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if distance >= radius + reach {
            continue;
        }
        let score = brightness([rows[2][0], rows[2][1], rows[2][2]]) * (1.0 - distance * distance / (radius * radius));
        found.push((rows, score));
    }
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut out = [[0.0; 4]; CE_POINT_LIGHT_ROWS];
    for (index, (rows, _)) in found.iter().take(2).enumerate() {
        out[index * 3..index * 3 + 3].copy_from_slice(rows);
    }
    out
}

/// The diffuse pass's state (`0x8484C0`): ONE, ONE on RGB, depth EQUAL and
/// not written, culled CCW (D3D's winding under the y turn).
pub fn diffuse_light_state() -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    let rgb = (wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE).bits() as u8;
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: add, alpha: add })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Equal),
        write_mask: [rgb; 4],
        cull: STRUCTURE_CULL,
        ..PassState::opaque()
    }
}

/// One light's diffuse pass over one environment's triangles.
pub(in crate::app::model_preview) struct CeLightReceiverMaterial {
    linked: Arc<CeLinkedPass>,
    pass: PassRef,
    textures: Vec<MaterialTexture>,
    block: Vec<u8>,
    animation: [UvAnimation; 2],
    material_color: [f32; 3],
    pub light: Arc<CeDynamicLight>,
}

impl CeLightReceiverMaterial {
    fn new(linked: Arc<CeLinkedPass>, look: &CeEnvironmentLook, light: Arc<CeDynamicLight>, attenuation: Option<&Arc<Image>>) -> Self {
        let border = SamplerState { address: [wgpu::AddressMode::ClampToBorder; 3], filter: Filter::Bilinear, anisotropy: 1, border: Some([0.0; 4]), lod: [None; 2] };
        let units = vec![
            texture_or(look.bump.as_ref(), wrap(Filter::Trilinear, 1), [128, 128, 255, 255]),
            match &light.look.gel {
                Some(gel) => MaterialTexture { sampler: clamp_bilinear(), ..image_texture(gel) },
                None => solid(InterfaceTextureKind::Cube, Some([255; 4])),
            },
            match attenuation {
                Some(image) => MaterialTexture { sampler: border, ..image_texture(image) },
                None => solid(InterfaceTextureKind::D3, Some([0, 0, 0, 255])),
            },
            normalization(),
        ];
        let textures = by_slot(&linked.interface, &units);
        let mut block = vec![0u8; linked.block.size as usize];
        // c10 (`0x8486F0`): the bump scale, then the base rows (offsets per draw).
        put(&mut block, &linked.block, "c", TEXSCALE, &[look.bump_scale, look.bump_scale, 1.0, 1.0]);
        put(&mut block, &linked.block, "c", TEXSCALE + 1, &[1.0, 0.0, 0.0, 0.0]);
        put(&mut block, &linked.block, "c", TEXSCALE + 2, &[0.0, 1.0, 0.0, 0.0]);
        let pass = PassRef {
            vertex: linked.vertex.id(),
            fragment: Some(linked.pixel.id()),
            layout: structure_layout().id(),
            interface: Some(linked.interface.clone()),
            state: diffuse_light_state(),
        };
        Self { linked, pass, textures, block, animation: look.animation, material_color: look.material_color, light }
    }

    /// The block one draw writes at scene time `time` for `view`.
    fn block_at(&self, view: &blam_sim::render::render_view::View, time: f32) -> Vec<u8> {
        let mut bytes = self.block.clone();
        let block = &self.linked.block;
        put_view(&mut bytes, block, view);
        let [u, v] = self.animation.map(|a| a.offset(time));
        put_component(&mut bytes, block, TEXSCALE + 1, 3, u);
        put_component(&mut bytes, block, TEXSCALE + 2, 3, v);
        let light = &self.light;
        let radius = light.radius(time);
        // A light with no radius this frame lights nothing: black, which the
        // pass's alpha test drops.
        let color = if radius > 0.0 { light.color(time) } else { [0.0; 3] };
        let constants = halo1_diffuse_light_constants(light.position, radius.max(1e-4), &light.gel_basis(time));
        for (k, row) in constants.iter().enumerate() {
            put(&mut bytes, block, "c", LIGHT_REGISTERS + k as u32, row);
        }
        let shader = &self.linked.pixel_shader;
        let [r, g, b] = color;
        let [mr, mg, mb] = self.material_color;
        for (name, value) in [("c0", [r, g, b, 1.0]), ("c1", [mr, mg, mb, 1.0])] {
            if let Some(register) = shader.register(name) {
                put_register(&mut bytes, block, register, value);
            }
        }
        bytes
    }
}

impl MaterialPasses for CeLightReceiverMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == LIGHT_DIFFUSE).then(|| self.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == LIGHT_DIFFUSE { self.textures.clone() } else { Vec::new() }
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        (entry == LIGHT_DIFFUSE).then(|| self.block_at(draw.view, draw.scene.constants.view.time))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.linked.vertex, &self.linked.pixel].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// `globals\globals`' `rasterizer data` texture `name`, decoded as `kind`.
pub(super) fn rasterizer_data_map(reader: &TagReader, name: &str, kind: SamplerKind) -> Result<Arc<Image>, String> {
    let globals = reader.load("globals\\globals", "globals", *b"matg").map_err(|error| error.to_string())?;
    let data = blam_sim::tag_files::tag_fields::elements(globals.root(), "rasterizer data");
    let first = data.first().ok_or("globals has no rasterizer data")?;
    let path = first.read_tag_ref_path(name).filter(|path| !path.is_empty()).ok_or_else(|| format!("rasterizer data has no {name}"))?;
    decode_game_image(reader, &path, kind, 0).ok_or_else(|| format!("{path} did not decode"))
}

/// The lights' structure receivers, placed.
#[derive(Default)]
pub(in crate::app::model_preview) struct CeLightReceivers {
    /// The receiver instances, drawn by the light stage.
    pub instances: Vec<u32>,
    /// Per light: how many structure triangles it redraws.
    pub triangles: Vec<usize>,
    /// Per light: its receiver instances (one per cluster mesh it reaches).
    pub per_light: Vec<Vec<u32>>,
    pub notes: Vec<String>,
}

/// Every light's receivers into `scene` (module doc): per light, the
/// opaque structure triangles in its sphere at its largest radius, one
/// receiver material per (light, environment).
pub(in crate::app::model_preview) fn ce_place_light_receivers(
    builder: &mut CeStructureBuilder,
    part_scene: &mut Scene,
    structure_ids: &HashMap<u32, usize>,
    structure: &[Arc<CeStructureMaterial>],
    structure_instances: u32,
    lights: &[Arc<CeDynamicLight>],
) -> CeLightReceivers {
    let mut out = CeLightReceivers::default();
    if lights.is_empty() {
        return out;
    }
    let linked = match builder.shaders.pass(DIFFUSE_LIGHT_VERTEX, DIFFUSE_LIGHT_PIXEL) {
        Ok(linked) => linked,
        Err(why) => {
            out.notes.push(format!("dynamic lights: {why}"));
            return out;
        }
    };
    let attenuation = match rasterizer_data_map(&builder.reader, "distance attenuation", SamplerKind::Volume) {
        Ok(image) => Some(image),
        Err(why) => {
            out.notes.push(format!("dynamic lights: {why}"));
            None
        }
    };
    for light in lights {
        let mut placed: Vec<(GatheredPart, MaterialId)> = Vec::new();
        let (center, radius) = halo1_light_bounding_sphere(light.position, light.forward, light.reach(), &light.definition);
        let gathered = gather(part_scene, structure_instances, |corners| meets_sphere(corners, center, radius));
        out.triangles.push(gathered.iter().map(|g| g.indices.len() / 3).sum());
        for g in gathered {
            let Some(look) = structure_ids.get(&g.material.0).and_then(|&index| structure.get(index)).map(|m| &m.look) else { continue };
            let material = Arc::new(CeLightReceiverMaterial::new(Arc::clone(&linked), look, Arc::clone(light), attenuation.as_ref()));
            let id = MaterialId(part_scene.materials.len() as u32);
            part_scene.materials.push(MaterialEntry { passes: material });
            placed.push((g, id));
        }
        let instances = place(part_scene, placed, LIGHT_RECEIVER, LIGHT_PICK_KIND);
        out.instances.extend_from_slice(&instances);
        out.per_light.push(instances);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CE-FX-AUDIT: an effect's light (`fixed`) takes its age's value for
    /// its colour (the bounds alone) and radius, whatever its primary scale
    /// says; control: the same light attached, with a primary scale and no
    /// functions, reads 0.
    #[test]
    fn an_effect_light_takes_its_fixed_value() {
        let mut fading = light([1.0, 1.0, 0.0, 0.0], 4.0);
        fading.definition.color_lower = [1.0, 0.0, 0.0, 0.0];
        fading.definition.color_upper = [1.0, 1.0, 1.0, 1.0];
        fading.primary = Some(0);
        fading.fixed = Some(0.5);
        assert_eq!(fading.value(3.0), 0.5);
        assert_eq!(fading.color(3.0), [0.5, 0.5, 0.5]);
        let attached = CeDynamicLight { fixed: None, ..fading };
        assert_eq!(attached.value(3.0), 0.0, "control: a primary scale with no functions reads 0");
    }

    /// CE-FX-AUDIT: an effect light on the level clock lights with the
    /// value its place has now, and not at all (no radius, black, no point
    /// rows) while no light is there; control: the same light, there again,
    /// lights.
    #[test]
    fn a_live_effect_light_lights_only_while_its_light_is_there() {
        let mut fading = light([1.0, 1.0, 1.0, 1.0], 4.0);
        fading.definition.color_lower = [1.0, 0.0, 0.0, 0.0];
        let live = Arc::new(CeLiveLight::default());
        fading.live = Some(Arc::clone(&live));
        assert_eq!((fading.radius(0.0), fading.color(0.0)), (0.0, [0.0; 3]), "none there: it lights nothing");
        assert!(fading.point_rows(0.0).is_none());
        live.set(Some(0.25));
        assert_eq!(fading.value(0.0), 0.25);
        assert_eq!(fading.color(0.0), [0.25; 3]);
        assert_eq!(fading.radius(0.0), 4.0);
        assert!(fading.point_rows(0.0).is_some(), "control: there again, it lights");
    }

    fn light(color: [f32; 4], radius: f32) -> CeDynamicLight {
        CeDynamicLight {
            object: 0,
            definition: Halo1LightDefinition {
                dynamic: true,
                radius,
                radius_modifier: (1.0, 1.0),
                cos_falloff: -1.0,
                cos_cutoff: -1.0,
                color_lower: color,
                color_upper: color,
                ..Halo1LightDefinition::default()
            },
            look: Arc::new(CeLightLook::default()),
            position: [0.0; 3],
            forward: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            fixed: None,
            live: None,
            primary: None,
            change_color: None,
            change_colors: [[1.0; 3]; 4],
            functions: None,
        }
    }

    /// The change colour tints by the bounds' alphas: none at alpha 0
    /// (multiplied in), wholly the light's own at alpha 1.
    #[test]
    fn light_colours_follow_the_bounds_alphas() {
        let flat = RgbInterpolation { hsv: false, long_way: false };
        assert_eq!(light_color(flat, [1.0, 0.5, 0.0, 0.0], [1.0, 0.5, 0.0, 0.0], [0.5, 1.0, 1.0], 0.5), [0.5, 0.5, 0.0]);
        assert_eq!(light_color(flat, [1.0, 0.5, 0.0, 1.0], [1.0, 0.5, 0.0, 1.0], [0.5, 1.0, 1.0], 0.5), [1.0, 0.5, 0.0]);
    }

    /// An object takes the two brightest lights that reach it; one out of
    /// reach, and its own under `don't light own object`, are left out.
    #[test]
    fn objects_take_the_two_best_lights_in_reach() {
        let mut near = light([0.0, 1.0, 1.0, 1.0], 10.0);
        near.position = [2.0, 0.0, 0.0];
        let mut dim = light([0.0, 0.2, 0.2, 0.2], 10.0);
        dim.position = [1.0, 0.0, 0.0];
        let mut far = light([0.0, 1.0, 1.0, 1.0], 1.0);
        far.position = [50.0, 0.0, 0.0];
        let mut own = light([0.0, 1.0, 1.0, 1.0], 10.0);
        own.object = 7;
        own.definition.dont_light_own_object = true;
        let rows = ce_object_point_lights(&[dim.clone(), far, near, own.clone()], 7, [0.0; 3], 0.5, 0.0);
        assert_eq!(rows[0][..3], [2.0, 0.0, 0.0], "the brightest first");
        assert_eq!(rows[0][3], 0.01, "1 / r²");
        assert_eq!(rows[3][..3], [1.0, 0.0, 0.0], "then the dim one");
        // The control: for another object its own light counts and wins.
        let other = ce_object_point_lights(&[dim, own], 3, [0.0; 3], 0.5, 0.0);
        assert_eq!(other[0][..3], [0.0, 0.0, 0.0]);
        assert_eq!(other[0][3], 0.01);
        assert_eq!(other[2][..3], [1.0, 1.0, 1.0]);
    }

    /// A light whose `primary scale` reads an object without functions
    /// takes value 0: its colour is the lower bound's
    /// (`lights_preprocess_scene` MCC `0x7FB590`: `object_get_function_value`
    /// `0x803500` reads the object's stored output, 0, then
    /// `rgb_colors_interpolate_and_scale` `0x4E7030`), so a light whose lower
    /// bound is black is off (the game skips a black light), and one whose
    /// bounds agree stays on (the must-disagree case: value 0 alone turns
    /// nothing off). With no `primary scale` the value is 1.
    #[test]
    fn a_light_scaled_by_a_missing_output_is_off() {
        let mut l = light([0.0, 1.0, 1.0, 1.0], 4.0);
        l.definition.color_lower = [0.0; 4];
        assert_eq!(l.value(0.0), 1.0);
        assert!(l.point_rows(0.0).is_some(), "value 1: the upper bound, lit");
        l.primary = Some(1);
        assert_eq!(l.value(0.0), 0.0);
        assert_eq!(l.color(0.0), [0.0; 3]);
        assert!(l.point_rows(0.0).is_none(), "value 0: the black lower bound, off");
        // The control: bounds that agree keep their colour at value 0.
        let mut steady = light([0.0, 1.0, 1.0, 1.0], 4.0);
        steady.primary = Some(1);
        assert_eq!(steady.value(0.0), 0.0);
        assert!(steady.point_rows(0.0).is_some(), "value 0 with a lit lower bound stays on");
    }

    /// With the CE kit: the diffuse light pair (`environment_diffuse_light.vsh`
    /// and `env_diffuse_lights.psh`) translates, links and validates in naga.
    /// The psh multiplies a `float3` by a `float4` inside `saturate`
    /// (`saturate((t1.rgb) * (t2))`), which HLSL cuts down and GLSL refuses:
    /// stretch 5's level frames failed every pipeline on it.
    #[test]
    fn the_diffuse_light_stages_validate_in_naga() {
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::HaloCe) else {
            eprintln!("the_diffuse_light_stages_validate_in_naga: kit skipped (no Halo CE kit)");
            return;
        };
        let mut builder = CeStructureBuilder::new(&source).expect("a loose kit");
        let linked = builder.shaders.pass(DIFFUSE_LIGHT_VERTEX, DIFFUSE_LIGHT_PIXEL).expect("the diffuse light pair links");
        for (stage, kind) in [(&linked.vertex, Stage::Vertex), (&linked.pixel, Stage::Pixel)] {
            let StageSource::Glsl { source, .. } = &stage.source else { panic!("GLSL stages") };
            if let Err(why) = naga_check(source, kind) {
                panic!("{why}\n{source}");
            }
        }
        let registers: Vec<_> = ["c0", "c1"].into_iter().filter(|name| linked.pixel_shader.register(name).is_some()).collect();
        eprintln!("NOTE diffuse light block: {:?}; pixel registers {registers:?}", linked.block.members.iter().map(|m| &m.name).collect::<Vec<_>>());
        assert_eq!(registers.len(), 2, "the light's colour and the material colour reach the pixel stage");
    }
}
