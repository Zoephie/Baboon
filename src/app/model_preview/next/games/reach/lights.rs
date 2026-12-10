//! Reach's `stli` (structure lighting info) screen-space lights on the wgpu
//! renderer: stage 10's `render_screenspace_light` for the runtime lights
//! `lights_add_max_light_in_lighting_info` makes (R-E's `MaxLight`s), over
//! the albedo, normal and depth the albedo stage left, added into the
//! accumulation, so structure and objects alike take them.
//!
//! Read in the Xbox 360 symbolled build (X):
//!
//! - **Which**: `bungie light type` 3 `screen space light` only
//!   (`fade_and_process_highest_priority_visible_lights` X `0x826A4280`, 3-reach
//!   §3). Type 2 (inlined: constants in the static shaders' `simple_lights`)
//!   and 4 (re-render: `dynamic_light*` passes with a shadow map) are counted
//!   and left out; types 0 and 1 light nothing here (1 is the analytical light
//!   of what was baked with it, already in the lightmap draws).
//! - **Fade** (`render_screenspace_light`'s "preplaced ss light" branch, X
//!   `0x826A1270`): drawn while the eye is nearer than the instance's `fade
//!   out distance`, scaled by `min(1, (out − d) / (out − start))`.
//! - **Constants** (same): end = `far attenuation bounds` max, ratio = `1 /
//!   (max − min)`; a spot of circle shape has the cone `cos(cutoff / 2)`,
//!   `1 / (cos(size / 2) − cos(cutoff / 2))` (1 under 1e-4) and power =
//!   `hotspot falloff speed`; anything else `−2, 1, 1`; colour = definition
//!   colour × intensity (`light_update_max_light`) × exposure (`/
//!   2^HDR_target_stops`, as the GL preview's `screen_light_exposure` for a
//!   tag light) × the fade. Shader `99 + combo`: +2 for `screen space light
//!   has specular`, +1 for a frustum.
//! - **Geometry** (`light_get_geometry_from_lighting_info_definition`, X
//!   `0x82B770C0`): an omni is a sphere of the far maximum; a spot a frustum
//!   whose aspect is 1 for a circle (or an inlined light), else `1 /
//!   aspect`, angle `2·atan(tan(cutoff / 2) / √aspect)`.
//! - **The pixel math**: the kit's `lights\light_apply_base.hlsl`
//!   (`light_calculation`), ported to WGSL: `cosine = saturate(dot(−l, n) +
//!   0.06)`, `distance = saturate((end − d)·ratio)²`, `angle =
//!   saturate((cos − cutoff)·ratio)^power`, the specular lobe (`50 − 42·n.w /
//!   0.66`) for the specular variant, `albedo.a²`, gloss over 0.9 takes albedo
//!   0.09; `cheap_albedo_blend` 1 (`rasterizer_globals`, as the GL preview).
//!
//! Not the game's: each light is a full-screen triangle; the game draws its
//! sphere or frustum behind a stencil. An omni's falloff is 0 past its far
//! maximum, so the picture is the same; a frustum is kept to its pyramid in
//! the shader (from the light's origin, the aspect on `up` as the GL
//! preview's rotation rows carry it `[inferred: light_build_intermediate_
//! geometry not read]`). The throttle's priority fade is not ported: the
//! nearest lights up to `max screenspace dynamic lights` draw. Gels and the
//! rebuilt `shader reference` (combo +4, +8) are not drawn.

use std::sync::Arc;

use blam_sim::scenario::scenario_level_assembly_reach::ReachLevelAssembly;
use blam_sim::structures::structure_lighting_info_reach::{BungieLightType, GenericLightShape, GenericLightType, MaxLight, MaxLightKind};

use super::level_frame::ReachSlot;
use super::shadows::{DRAW_HEADER_WGSL, RECORDS_WGSL, WORLD_AT_WGSL, block, mat4_floats, wgsl_stage};
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::MAT4_IDENTITY;
use crate::app::model_preview::next::games::halo3::shadows::invert4;
use crate::app::model_preview::next::gpu::{BlendKey, CullKey, PassState, SamplerState, ShaderId, VertexLayoutId};
use crate::app::model_preview::next::scene::bounds::Aabb;
use crate::app::model_preview::next::scene::material::{DrawContext, MaterialTexture};
use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat};
use crate::app::model_preview::next::scene::{
    DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshDesc, MeshEntry, MeshId, MeshPart, PartKind, PassRef,
    PickId, Scene, VertexKind, VertexLayout, VisibleSet,
};
use crate::app::model_preview::next::stages::{DrawOrder, PassFilter, Select, StageDesc, StageKind, StageView, TargetRef, TargetSet};

/// The light quads' tag (drawn only by the lights stage).
pub const REACH_LIGHT: DrawableTags = DrawableTags::LIGHT_VOLUME;
/// The lights stage's entry.
pub const LIGHT: EntryName = EntryName("reach_screen_light");
/// `diffuse_light_cosine_raise` (kit `hlsl_constant_globals`), written
/// into the WGSL as 0.06.
pub const COSINE_RAISE: f32 = 0.06;
/// `cheap_albedo_blend` (`material_coeff.x`), written into the WGSL as 1.0.
pub const CHEAP_ALBEDO_BLEND: f32 = 1.0;
/// The pick kind of a light quad.
const LIGHT_PICK_KIND: u8 = 12;
/// The lights a view draws when the throttle names no cap `[inferred]`.
pub const DEFAULT_MAX_LIGHTS: usize = 32;

/// One screen-space `stli` light as stage 10 draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct ReachScreenLight {
    pub bsp: u8,
    pub instance: u32,
    pub position: [f32; 3],
    pub forward: [f32; 3],
    pub left: [f32; 3],
    pub up: [f32; 3],
    /// Definition colour × intensity.
    pub color: [f32; 3],
    pub specular: bool,
    pub fade_out: f32,
    pub fade_start: f32,
    /// `light_attenuation`: end, ratio, cosine cutoff, angle ratio.
    pub attenuation: [f32; 4],
    /// `light_colour_falloff_power.w`.
    pub power: f32,
    /// A spot's frustum: `tan` of the half angle and the aspect on `up`.
    pub frustum: Option<[f32; 2]>,
}

/// What the level's `stli` lights were, by what they do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReachLightCounts {
    pub created: usize,
    pub screen_space: usize,
    pub inlined: usize,
    pub rerender: usize,
    pub uber: usize,
    pub bake_only: usize,
    /// Screen-space lights with no definition or no colour.
    pub dark: usize,
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if l > 1e-6 { a.map(|v| v / l) } else { a }
}

/// The cone a definition gives (spot and circle only).
pub fn light_cone(light_type: GenericLightType, shape: GenericLightShape, size: f32, cutoff: f32, falloff: f32) -> [f32; 3] {
    if light_type != GenericLightType::Spot || shape != GenericLightShape::Circle {
        return [-2.0, 1.0, 1.0];
    }
    let c = (cutoff * 0.5).cos();
    let spread = (size * 0.5).cos() - c;
    [c, if spread >= 1e-4 { 1.0 / spread } else { 1.0 }, falloff]
}

/// A spot's frustum (`light_get_geometry_from_lighting_info_definition`):
/// `[tan(angle / 2), aspect]`.
pub fn light_frustum(shape: GenericLightShape, bungie: BungieLightType, aspect: f32, cutoff: f32) -> [f32; 2] {
    let a = if shape == GenericLightShape::Circle || bungie == BungieLightType::InlinedLight || aspect <= 0.0 { 1.0 } else { 1.0 / aspect };
    [(cutoff * 0.5).tan() / a.sqrt(), a]
}

/// The light's fade for an eye at `eye`, `None` past its fade out distance.
pub fn light_fade(light: &ReachScreenLight, eye: [f32; 3]) -> Option<f32> {
    let d = (0..3).map(|i| (light.position[i] - eye[i]).powi(2)).sum::<f32>().sqrt();
    if d >= light.fade_out {
        return None;
    }
    let span = light.fade_out - light.fade_start;
    Some(if span > 0.0 { ((light.fade_out - d) / span).min(1.0) } else { 1.0 })
}

/// Every screen-space light of `assembly`'s BSPs, and the counts by kind.
pub fn reach_screen_lights(assembly: &ReachLevelAssembly) -> (Vec<ReachScreenLight>, ReachLightCounts) {
    let mut counts = ReachLightCounts::default();
    let mut out = Vec::new();
    for bsp in &assembly.bsps {
        let info = assembly.lighting_info.iter().find(|(b, _)| *b == bsp.index).map(|(_, info)| info);
        for light in &bsp.lights {
            counts.created += 1;
            match light.kind {
                MaxLightKind::BakeOnly => counts.bake_only += 1,
                MaxLightKind::Uber => counts.uber += 1,
                MaxLightKind::Inlined => counts.inlined += 1,
                MaxLightKind::Rerender => counts.rerender += 1,
                MaxLightKind::ScreenSpace => {
                    counts.screen_space += 1;
                    match info.and_then(|info| screen_light(light, info)) {
                        Some(made) => out.push(made),
                        None => counts.dark += 1,
                    }
                }
            }
        }
    }
    (out, counts)
}

fn screen_light(light: &MaxLight, info: &blam_sim::structures::structure_lighting_info_reach::StructureLightingInfo) -> Option<ReachScreenLight> {
    let instance = info.instances.get(light.instance as usize)?;
    let definition = info.definition_of(instance)?;
    let color = [light.color.red, light.color.green, light.color.blue];
    if color.iter().map(|c| c.abs()).sum::<f32>() <= 1e-4 {
        return None;
    }
    let forward = normalize([light.forward.i, light.forward.j, light.forward.k]);
    let up = normalize([light.up.i, light.up.j, light.up.k]);
    let left = normalize(cross(up, forward));
    let far = definition.far_attenuation_bounds;
    let [cutoff, ratio, power] = light_cone(definition.light_type, definition.shape, definition.hotspot_size, definition.hotspot_cutoff_size, definition.hotspot_falloff_speed);
    let span = far.upper - far.lower;
    Some(ReachScreenLight {
        bsp: light.bsp,
        instance: light.instance,
        position: [light.origin.x, light.origin.y, light.origin.z],
        forward,
        left,
        up,
        color,
        specular: instance.flags.screen_space_light_has_specular,
        fade_out: light.fade_out_distance,
        fade_start: light.fade_start_distance,
        attenuation: [far.upper, if span > 0.0 { 1.0 / span } else { 1.0e4 }, cutoff, ratio],
        power,
        frustum: (definition.light_type == GenericLightType::Spot).then(|| light_frustum(definition.shape, instance.bungie_light_type, definition.aspect, definition.hotspot_cutoff_size)),
    })
}

/// The lights a view draws: those in range, nearest first, at most `max`,
/// each with its fade.
pub fn lights_for_view(lights: &[ReachScreenLight], eye: [f32; 3], max: usize) -> Vec<(usize, f32)> {
    let mut near: Vec<(usize, f32, f32)> = lights
        .iter()
        .enumerate()
        .filter_map(|(i, l)| light_fade(l, eye).map(|fade| (i, fade, (0..3).map(|k| (l.position[k] - eye[k]).powi(2)).sum::<f32>())))
        .collect();
    near.sort_by(|a, b| a.2.total_cmp(&b.2));
    near.into_iter().take(max).map(|(i, fade, _)| (i, fade)).collect()
}

/// `light_apply_base.hlsl`'s `default_ps` in WGSL (module doc).
pub fn light_apply_source() -> String {
    format!(
        r"struct Draw {{
{DRAW_HEADER_WGSL}    inverse_view_proj: mat4x4<f32>,
    // The light; w: the far attenuation end.
    position: vec4<f32>,
    // w: the far attenuation ratio.
    forward: vec4<f32>,
    // w: the cosine cutoff.
    left: vec4<f32>,
    // w: the angle falloff ratio.
    up: vec4<f32>,
    // Exposed colour; w: the angle falloff power.
    colour: vec4<f32>,
    // x: tan of the frustum's half angle; y: its aspect on up; z: a frustum;
    // w: the specular variant.
    frustum: vec4<f32>,
    // The eye.
    eye_position: vec4<f32>,
}};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var zbuffer: texture_2d<f32>;
@group(1) @binding(2) var albedo_buffer: texture_2d<f32>;
@group(1) @binding(4) var normal_buffer: texture_2d<f32>;
{RECORDS_WGSL}
{WORLD_AT_WGSL}
struct VsOut {{
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) fade: f32,
}};

// A full-screen triangle, its corners in clip space.
@vertex
fn vs_light(@location(0) position: vec3<f32>, @builtin(instance_index) i: u32) -> VsOut {{
    var out: VsOut;
    out.clip = vec4<f32>(position.xy, 0.0, 1.0);
    out.fade = records[i].fade.x;
    return out;
}}

@fragment
fn fs_light(i: VsOut) -> @location(0) vec4<f32> {{
    let pix = vec2<i32>(i.clip.xy);
    let depth = textureLoad(zbuffer, pix, 0).r;
    if (depth <= 0.0) {{
        discard;
    }}
    let w = world_at(i.clip.xy, depth);
    let to_fragment = w - draw.position.xyz;
    let distance = length(to_fragment);
    if (distance <= 0.0) {{
        discard;
    }}
    let along = dot(to_fragment, draw.forward.xyz);
    if (draw.frustum.z > 0.5) {{
        let reach = along * draw.frustum.x;
        if (along <= 0.0 || abs(dot(to_fragment, draw.left.xyz)) > reach || abs(dot(to_fragment, draw.up.xyz)) > reach * draw.frustum.y) {{
            discard;
        }}
    }}
    let l = to_fragment / distance;
    let normal = textureLoad(normal_buffer, pix, 0) * 2.0 - 1.0;
    let n = normal.xyz;
    var albedo = textureLoad(albedo_buffer, pix, 0);
    albedo.w = albedo.w * albedo.w;
    let cosine_lobe = clamp(dot(-l, n) + 0.06, 0.0, 1.0);
    var distance_falloff = clamp((draw.position.w - distance) * draw.forward.w, 0.0, 1.0);
    distance_falloff = distance_falloff * distance_falloff;
    let angle = clamp((along / distance - draw.left.w) * draw.up.w, 0.0, 1.0);
    let angle_falloff = select(0.0, pow(angle, draw.colour.w), angle > 0.0);
    var specular_lobe = vec3<f32>(0.0);
    if (normal.w < 1.0) {{
        let power = 50.0 - (50.0 - 8.0) * normal.w / 0.66;
        let view_dir = -normalize(w - draw.eye_position.xyz);
        let view_dot_normal = dot(view_dir, n);
        let reflected = view_dot_normal * n * 2.0 - view_dir;
        let s = max(clamp(dot(-l, reflected), 0.0, 1.0), 1e-8);
        specular_lobe = pow(s, power) * (1.0 + power) * mix(vec3<f32>(1.0), albedo.rgb, 1.0);
    }}
    if (normal.w > 0.9) {{
        albedo = vec4<f32>(0.09, 0.09, 0.09, 0.0);
    }}
    let irradiance = draw.colour.rgb * distance_falloff * angle_falloff * i.fade;
    var lobes = cosine_lobe / 3.14159265 * albedo.rgb;
    if (draw.frustum.w > 0.5) {{
        lobes = lobes + specular_lobe * albedo.a;
    }}
    return vec4<f32>(irradiance * lobes, 0.0);
}}
"
    )
}

/// Added into the accumulation (RGB), no depth, nothing culled.
pub fn light_state() -> PassState {
    let mut state = PassState { depth_write: false, cull: CullKey::NONE, ..PassState::blended(BlendKey::additive()) };
    state.write_mask = [wgpu::ColorWrites::COLOR.bits() as u8, 0, 0, 0];
    state
}

/// A position-only layout (location 0, `Float32x3`).
fn position_layout() -> VertexLayout {
    VertexLayout { stride: 12, attributes: vec![VertexAttribute { location: 0, format: VertexFormat::Float32x3, offset: 0 }] }
}

/// The full-screen triangle every light draws.
pub fn screen_triangle(material: MaterialId) -> MeshDesc {
    let corners = [[-1.0f32, -1.0, 0.0], [3.0, -1.0, 0.0], [-1.0, 3.0, 0.0]];
    let vertices: Vec<u8> = corners.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    MeshDesc {
        layout: position_layout(),
        vertices: Arc::from(vertices),
        indices: Arc::from(vec![0u32, 1, 2]),
        parts: vec![MeshPart { index_start: 0, index_count: 3, material, kind: PartKind::Opaque, sort: None }],
        streams: Vec::new(),
        bounds: Aabb::from_points(corners.iter().copied()),
    }
}

/// The frame targets a light reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightTargets {
    pub depth: TargetRef,
    pub albedo: TargetRef,
    pub normal: TargetRef,
}

/// One light's pass.
pub struct ReachLightMaterial {
    light: ReachScreenLight,
    /// The colour's exposure (`g_exposure.r` at the level's stops).
    exposure: f32,
    targets: LightTargets,
    layout: VertexLayoutId,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl ReachLightMaterial {
    /// The block after the header for a view whose view-projection inverts
    /// to `inverse` from `eye`.
    pub fn values(&self, inverse: &crate::app::model_preview::next::camera::projection::Mat4, eye: [f32; 3]) -> Vec<f32> {
        let l = &self.light;
        let mut values: Vec<f32> = mat4_floats(inverse).collect();
        let v4 = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
        let colour = l.color.map(|c| c * self.exposure);
        let (tan, aspect, frustum) = l.frustum.map_or((1.0, 1.0, 0.0), |[t, a]| (t, a, 1.0));
        for row in [
            v4(l.position, l.attenuation[0]),
            v4(l.forward, l.attenuation[1]),
            v4(l.left, l.attenuation[2]),
            v4(l.up, l.attenuation[3]),
            v4(colour, l.power),
            [tan, aspect, frustum, if l.specular { 1.0 } else { 0.0 }],
            v4(eye, 1.0),
        ] {
            values.extend(row);
        }
        values
    }
}

impl MaterialPasses for ReachLightMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == LIGHT).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: self.layout, interface: None, state: light_state() })
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|s| s.id() == id).cloned()
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        let point = SamplerState::point_clamp();
        vec![MaterialTexture::frame(self.targets.depth, point), MaterialTexture::frame(self.targets.albedo, point), MaterialTexture::frame(self.targets.normal, point)]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        let inverse = invert4(&draw.view.view_projection()).unwrap_or(MAT4_IDENTITY);
        block(&self.values(&inverse, draw.view.position))
    }
}

/// The level's screen-space lights in the scene, and each view's stage.
pub struct ReachLights {
    pub lights: Vec<ReachScreenLight>,
    pub counts: ReachLightCounts,
    /// Per light, its scene instance.
    pub instances: Vec<u32>,
    pub max: usize,
}

impl ReachLights {
    /// A triangle and material per light in `scene`, the colour exposed at
    /// `exposure`.
    pub fn build(scene: &mut Scene, lights: Vec<ReachScreenLight>, counts: ReachLightCounts, targets: LightTargets, exposure: f32, max: usize) -> Self {
        let source: Arc<str> = Arc::from(light_apply_source());
        let layout = position_layout().id();
        let mut instances = Vec::with_capacity(lights.len());
        for (index, light) in lights.iter().enumerate() {
            scene.materials.push(MaterialEntry {
                passes: Arc::new(ReachLightMaterial {
                    light: light.clone(),
                    exposure,
                    targets,
                    layout,
                    vertex: wgsl_stage("reach screen light", &source, "vs_light"),
                    fragment: wgsl_stage("reach screen light", &source, "fs_light"),
                }),
            });
            scene.meshes.push(MeshEntry { desc: screen_triangle(MaterialId((scene.materials.len() - 1) as u32)) });
            scene.instances.push(Instance {
                mesh: MeshId((scene.meshes.len() - 1) as u32),
                transform: crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags: REACH_LIGHT,
                pick: PickId::new(LIGHT_PICK_KIND, index as u32),
            });
            instances.push((scene.instances.len() - 1) as u32);
        }
        Self { lights, counts, instances, max }
    }

    /// This view's lights stage (stage 10), or none with no light in range.
    pub fn stages(&self, view: &View) -> Vec<(ReachSlot, StageDesc)> {
        let drawn: Vec<(u32, f32)> = lights_for_view(&self.lights, view.position, self.max).into_iter().map(|(i, fade)| (self.instances[i], fade)).collect();
        if drawn.is_empty() {
            return Vec::new();
        }
        vec![(ReachSlot::Lights, lights_stage(view, drawn))]
    }
}

/// Stage 10 over `visible` (each light's quad with its fade).
pub fn lights_stage(view: &View, visible: Vec<(u32, f32)>) -> StageDesc {
    StageDesc {
        name: "reach screen lights",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: None, inputs: Vec::new() },
        select: Select { tags: REACH_LIGHT, pass: PassFilter::All },
        entry: LIGHT,
        order: DrawOrder::StateSorted,
        view: Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances: visible, objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light() -> ReachScreenLight {
        ReachScreenLight {
            bsp: 0,
            instance: 0,
            position: [0.0; 3],
            forward: [0.0, 0.0, -1.0],
            left: [0.0, 1.0, 0.0],
            up: [1.0, 0.0, 0.0],
            color: [1.0; 3],
            specular: false,
            fade_out: 255.0,
            fade_start: 200.0,
            attenuation: [10.0, 0.1, -2.0, 1.0],
            power: 1.0,
            frustum: None,
        }
    }

    /// Full to the fade start, linear to the fade out, absent from it.
    #[test]
    fn a_light_fades_by_its_instance_distances() {
        let l = light();
        assert_eq!(light_fade(&l, [100.0, 0.0, 0.0]), Some(1.0));
        assert_eq!(light_fade(&l, [227.5, 0.0, 0.0]), Some(0.5));
        assert_eq!(light_fade(&l, [255.0, 0.0, 0.0]), None);
        let mut near = vec![light(), light(), light()];
        near[0].position = [50.0, 0.0, 0.0];
        near[2].position = [300.0, 0.0, 0.0];
        assert_eq!(lights_for_view(&near, [0.0; 3], 8).iter().map(|(i, _)| *i).collect::<Vec<_>>(), [1, 0], "nearest first; out of range left out");
        assert_eq!(lights_for_view(&near, [0.0; 3], 1).len(), 1, "the cap");
    }

    /// Only a circular spot has a cone (the control: a rectangular spot of
    /// the same angles has none); the frustum's aspect follows the shape.
    #[test]
    fn the_cone_and_frustum_follow_the_definition() {
        let spot = light_cone(GenericLightType::Spot, GenericLightShape::Circle, 1.0, 2.0, 5.0);
        assert!((spot[0] - 1f32.cos()).abs() < 1e-6 && (spot[1] - 1.0 / (0.5f32.cos() - 1f32.cos())).abs() < 1e-4 && spot[2] == 5.0);
        assert_eq!(light_cone(GenericLightType::Spot, GenericLightShape::Rectangle, 1.0, 2.0, 5.0), [-2.0, 1.0, 1.0]);
        assert_eq!(light_cone(GenericLightType::Omni, GenericLightShape::Circle, 1.0, 2.0, 5.0), [-2.0, 1.0, 1.0]);
        assert_eq!(light_cone(GenericLightType::Spot, GenericLightShape::Circle, 1.0, 1.0, 5.0)[1], 1.0, "no spread");
        let circle = light_frustum(GenericLightShape::Circle, BungieLightType::ScreenSpaceLight, 2.0, 1.0);
        assert_eq!(circle, [0.5f32.tan(), 1.0]);
        let wide = light_frustum(GenericLightShape::Rectangle, BungieLightType::ScreenSpaceLight, 2.0, 1.0);
        assert!((wide[1] - 0.5).abs() < 1e-6 && (wide[0] - 0.5f32.tan() / 0.5f32.sqrt()).abs() < 1e-5);
    }

    /// The block carries the exposed colour, the attenuation and the
    /// variant bits in the order the WGSL reads them; the WGSL validates.
    #[test]
    fn the_light_block_and_shader_agree() {
        let source: Arc<str> = Arc::from(light_apply_source());
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).expect("valid");
        let mut l = light();
        l.specular = true;
        l.frustum = Some([0.5, 2.0]);
        let material = ReachLightMaterial {
            light: l,
            exposure: 0.125,
            targets: LightTargets { depth: TargetRef::Depth, albedo: TargetRef::Frame(0), normal: TargetRef::Frame(1) },
            layout: position_layout().id(),
            vertex: wgsl_stage("t", &source, "vs_light"),
            fragment: wgsl_stage("t", &source, "fs_light"),
        };
        let v = material.values(&MAT4_IDENTITY, [1.0, 2.0, 3.0]);
        assert_eq!(v.len(), 16 + 7 * 4);
        assert_eq!(&v[16..20], &[0.0, 0.0, 0.0, 10.0], "position, end");
        assert_eq!(v[23], 0.1, "ratio");
        assert_eq!(&v[32..36], &[0.125, 0.125, 0.125, 1.0], "the colour is exposed");
        assert_eq!(&v[36..40], &[0.5, 2.0, 1.0, 1.0], "frustum and specular");
        assert_eq!(&v[40..43], &[1.0, 2.0, 3.0]);
        assert_eq!(light_state().write_mask[0], 7, "RGB only");
    }
}
