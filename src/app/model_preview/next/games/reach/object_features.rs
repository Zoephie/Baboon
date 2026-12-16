//! Reach's object features on the wgpu renderer (SW-RE, SW-REb): the GL
//! preview's self shadow, the object's lights (inline and screen space), its
//! particle systems and the bloom,
//! as stages added to [`reach_object_frame`] and what they hand the
//! materials. The GL preview's Reach object path (`reach::render::ReachGame`
//! over `gen3::render`) stays the pixel oracle; each feature has its own gate
//! against it (the `gate` module below).
//!
//! In the GL order (`Gen3State::draw`):
//!
//! - **Self shadow** (`ReachGame::self_shadow` → `draw_shadow`,
//!   `render_fullscreen_shadow_buffer`), between the albedo decals and the
//!   static lighting: the casters' depth from the light (`shadow_casters`:
//!   opaque, non-decal materials with a `shadow_generate` pass, drawn with
//!   the model's biases, back faces culled unless the preview shows them),
//!   the mask cleared to (1, 0.5, 0.5, 1) (`setup_targets_shadow_mask`), then
//!   `shadow_apply` (`reach/shaders/shadow_apply.frag`, ported to WGSL here)
//!   over the screen with the min blend into red and alpha. The camera is
//!   `ReachShadowCamera` over the preview's bounds, its size on screen the
//!   GL preview's `shadow_camera`. The static and transparent passes then
//!   read the mask (`lit_values`: `shadow_mask_enabled` 1 and the mask at
//!   `shadow_mask_texture`; [`ReachObjectScene::bake_with`]). The map is one
//!   target of the largest side the GL preview makes (1024: 512 doubled by
//!   MCC's high quality); a smaller map is drawn into its corner square by
//!   [`sub_square`] (the same texels at the same places) and read clamped to
//!   that square, as the GL preview's own map of that side is.
//! - **Inline lights** (`ReachGame::inline_lights`,
//!   `build_simple_light_draw_list`): the frame's `Inline` lights' rows
//!   (`reach::lights::inline_rows`) as `simple_light_count` and
//!   `simple_lights` (`ReachPassHooks`).
//! - **Screen-space lights** (`ReachGame::screen_lights`,
//!   `draw_screen_lights`), after the static lighting: each `Screenspace`
//!   light (the object's cheap lights first, then its `light`s, as
//!   `frame_lights_of` orders them) whose combo pass the kit has, added into
//!   the accumulation through the level's port of `light_apply_base.hlsl`
//!   ([`super::lights::light_apply_source`]); its colour exposed as the GL
//!   preview's `screen_light_exposure` (a tag light `g_exposure.r`, a cheap
//!   light the exposure whole), faded by its `near fading distance`. A
//!   frustum's axes and its tangent and aspect are recovered from the
//!   `light_rotation` rows the GL preview hands its pass
//!   ([`object_screen_light`]).
//! - **Particles** (`Gen3State::draw_sprites(Rest)`, after the transparents
//!   and the shield, before the bloom): the object's particle systems as one
//!   set through the effects layer ([`ObjectParticles`], the stage
//!   `next::effects::layer::particle_stage`).
//! - **Bloom** (`ReachGame::bloom`, `reach::bloom::ReachBloom`), after the
//!   transparents: the level frame's chain at the frame's size
//!   ([`reach_bloom_chain_at`], the GL preview's defaults): above 720 lines
//!   (landscape) or 1152 columns (portrait) the fixed levels (288×180,
//!   72×45, 18×11); below, the GL preview's low path (the frame halved into
//!   `accum_LDR_temp`, the curve straight into `aux_small`, the levels the
//!   frame divided by 4, 16 and 64). The composite adds its last level
//!   ([`reach_bloomed_composite_stage`]).
//!
//! What differs from the GL preview, or is not ported:
//!
//! - The low resolution bloom is checked against the GL chain's sizes and
//!   order (`level_frame`'s `a_small_frame_takes_the_low_resolution_bloom`)
//!   but not by pixels: the GL shot harness draws at one size (1000×760, the
//!   high path) (`[not matched: no gate below 720 lines]`).
//! - The shadow's casters draw the vertex stage of their albedo pass (the
//!   same skinned transform), with no fragment stage: a `shadow_generate`
//!   pass that clips by an alpha test would cut holes the map here does not.
//! - The model's `shadow slope scale bias` is the engine's: `model_postprocess`
//!   (X `0x831E9CF8`, MCC reach_tag_test `0x140283E60`) turns it from degrees
//!   to radians (81° → 1.414), and a slope of 0 takes (0.002, 1.414). The GL
//!   preview's `reach_shadow_caster` handed the raw 81 over until SW-REb fixed
//!   it there (both paths read that one function).
//! - **Shield impact** (S2-RE, [`super::object_shield`]): its stage after
//!   the camo, before the particles.
//! - **Area screen effects** (S2-RE, [`super::object_screen`]): their
//!   settings sampled each frame expose every pass, and the composite that
//!   reads them (with its noise) takes the fixed composite's place.
//! - **PRT** (S2-RE) is the scene's: `object_frame::reach_object_scene`.
//! - Not ported (`notes-s2-re.md` gives each one's plan): the camo's bloom
//!   source, the object's sprites other than its particle systems
//!   (antennas, cheap emitters, flares, light volumes, strips), frame-end
//!   screen shaders and the screen blur (`finish_picture`), and re-render
//!   lights (no kit object light uses them; the GL preview draws none
//!   either).

use std::sync::{Arc, Mutex, PoisonError};

use super::level_frame::{BLOOM_RESULT, ReachBloomChain, ReachBloomSettings, bloom_targets_at, reach_bloom_chain_at};
use super::lights::{LIGHT, REACH_LIGHT, ReachScreenLight, light_apply_source, light_state, screen_triangle};
use super::materials::{CAMO, OBJECT_SHADOW_GENERATE};
use super::object_flares::ReachObjectFlares;
use super::object_frame::{ObjectFrameGlobals, ReachCompositeSettings, ReachObjectScene, reach_bloomed_composite_stage, reach_composite_stage, reach_object_frame};
use super::object_post::ReachObjectPost;
use super::object_screen::{ObjectScreen, screen_composite_stage};
use super::object_shield::{shield_stage, shows_reach_shield};
use super::object_sprites::{ReachObjectSprites, SpriteKinds, has_object_sprites};
use super::shadows::{DRAW_HEADER_WGSL, MAP_FORMAT, MAP_SIDE, RECORDS_WGSL, block, mat4_floats, wgsl_stage};
use crate::app::model_preview::common::camera::{DEPTH_UNITS, eye_position, unrotate_view_vector};
use blam_sim::models::model_features::paths::{PARTICLES, REACH_CHEAP_LIGHTS, REACH_LIGHTS};
use blam_sim::effects::effects::EffectOnsets;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::effects::screen_effect::Gen3ScreenSettings;
use blam_sim::render::render_exposure::stops_exposure;
use crate::app::model_preview::gen3::frame_values::view_projection;
use crate::app::model_preview::gen3::screen_lights::screen_to_relative_world;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::{DepthConvention, Mat4};
use crate::app::model_preview::next::effects::layer::{EffectsLayer, particle_stage};
use crate::app::model_preview::next::games::halo3::object_features::halo3_object_particles;
use crate::app::model_preview::next::games::halo3::shadows::invert4;
use crate::app::model_preview::next::host::object_view::FramePass;
use blam_render::rasterizer::BlendKey;
use blam_render::rasterizer::CullKey;
use blam_render::rasterizer::DEPTH_CLEAR;
use blam_render::rasterizer::DepthBiasKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::VertexLayoutId;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetDesc;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;
use blam_sim::objects::object_lights_reach::ReachLightMethod;
use blam_sim::objects::object_lights_reach::ReachLitLight;
use blam_sim::objects::object_lights_reach::inline_rows;
use blam_sim::render::render_lightmap_shadows_reach::ReachShadowCamera;
use blam_sim::render::render_lightmap_shadows_reach::ReachShadowFilter;
use blam_sim::render::render_lightmap_shadows_reach::hull_planes;
use blam_sim::math::real_math::length;

/// The object's own instance in a [`ReachObjectScene`].
const OBJECT_INSTANCE: u32 = 0;

/// The self shadow's mask (`RGBA8`, the GL preview's `extra` surface).
pub const SHADOW_MASK: TargetRef = TargetRef::Frame(2);
/// The self shadow's map (`Depth32Float`, [`OBJECT_MAP_SIDE`] square).
pub const SHADOW_MAP: TargetRef = TargetRef::Frame(3);
/// The largest map the GL preview makes: `compute_shadow_resolution_pixels`'
/// 512 doubled by MCC's high quality (`reach::shadow::ReachShadowCamera`).
pub const OBJECT_MAP_SIDE: u32 = MAP_SIDE;
/// `setup_targets_shadow_mask`'s clear, as `draw_shadow` hands it.
pub const MASK_CLEAR: [f64; 4] = [1.0, 0.5, 0.5, 1.0];
/// The shadow apply's entry (its full-screen triangle's only pass).
pub const SHADOW_APPLY: EntryName = EntryName("reach_object_shadow_apply");
/// The tag of the shadow apply's triangle.
pub const SHADOW_APPLY_TAG: DrawableTags = DrawableTags::SHADOW_VOLUME;

/// The casters' depth pass (`generate_shadow_depth`): depth tested and
/// written, no colour, back faces culled unless the preview shows both, the
/// GL preview's `polygon_offset(slope, depth × 2^24)` negated for the
/// reversed depth (as the level's `shadow_generate_state`).
pub fn object_shadow_generate_state(depth_bias: f32, slope_bias: f32, show_backfaces: bool) -> PassState {
    let cull = if show_backfaces { CullKey::NONE } else { CullKey::BACK };
    PassState { depth_write: true, cull, bias: DepthBiasKey::new(-(depth_bias * DEPTH_UNITS) as i32, -slope_bias), ..PassState::default() }
}

/// The apply's state (`draw_shadow_apply`): min blend, red and alpha only, no
/// depth, nothing culled.
pub fn object_shadow_apply_state() -> PassState {
    let min = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Min };
    let mut state = PassState { depth_write: false, cull: CullKey::NONE, ..PassState::blended(BlendKey::new(Some(wgpu::BlendState { color: min, alpha: min }))) };
    state.write_mask = [(wgpu::ColorWrites::RED | wgpu::ColorWrites::ALPHA).bits() as u8, 0, 0, 0];
    state
}

/// The GL preview's `ReachGame::shadow_camera`: the light's camera over the
/// preview's bounding sphere, its size on screen (`render_projection_sphere_
/// diameter_in_pixels`) across `viewport`'s height at the sphere's depth.
pub(in crate::app::model_preview) fn object_shadow_camera(frame: &ModelGpuFrame, viewport: [i32; 2]) -> ReachShadowCamera {
    let (low, high) = (frame.preview.bounds_min, frame.preview.bounds_max);
    let center: [f32; 3] = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
    let radius = (0..3).map(|axis| (high[axis] - center[axis]).powi(2)).sum::<f32>().sqrt();
    let camera = &frame.camera;
    let forward = unrotate_view_vector(camera.yaw, camera.pitch, [0.0, 1.0, 0.0]);
    let ahead = (0..3).map(|axis| (center[axis] - camera.center[axis]) * forward[axis]).sum::<f32>() * camera.scale;
    let w = (1.0 + ahead * camera.perspective).max(0.1);
    let diameter = 2.0 * radius * camera.scale * camera.clip_scale[1] * viewport[1] as f32 * 0.5 / w;
    let direction = crate::app::model_preview::reach::lighting::reach_shadow_direction(frame);
    ReachShadowCamera::new(direction, center, radius, diameter)
}

/// `view_projection` (column major, as `ReachShadowCamera` rows it) drawn
/// into the corner square of `side` texels of an [`OBJECT_MAP_SIDE`] target:
/// clip x and y scaled by `a = side / OBJECT_MAP_SIDE` toward −1, so texel
/// `i` of the square takes what texel `i` of a map of `side` would.
pub fn sub_square(view_projection: &[f32; 16], side: u32) -> [f32; 16] {
    let a = side.clamp(1, OBJECT_MAP_SIDE) as f32 / OBJECT_MAP_SIDE as f32;
    let mut out = *view_projection;
    for column in 0..4 {
        let w = view_projection[column * 4 + 3];
        for row in 0..2 {
            out[column * 4 + row] = a * view_projection[column * 4 + row] + (a - 1.0) * w;
        }
    }
    out
}

/// What the apply reads for one frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct ApplyValues {
    /// `screen_to_world` (`Gen3State::shadow_screen_to_world`), rows.
    screen_to_world: [[f32; 4]; 4],
    /// The map's `View_Projection` as the GL preview reads it (its own side).
    shadow_view_projection: [f32; 16],
    center: [f32; 3],
    left: [f32; 3],
    up: [f32; 3],
    direction: [f32; 3],
    half_depth: f32,
    radius: f32,
    filter: f32,
    side: f32,
    alpha: f32,
}

impl ApplyValues {
    /// The block after the header, in the WGSL `Draw`'s order.
    fn floats(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(32 + 24 + 56);
        // WGSL matrices are column major; the GL preview uploads these rows
        // transposed.
        out.extend((0..16).map(|i| self.screen_to_world[i % 4][i / 4]));
        out.extend_from_slice(&self.shadow_view_projection);
        for v in [self.center, self.left, self.up, self.direction] {
            out.extend([v[0], v[1], v[2], 0.0]);
        }
        out.extend([self.half_depth, self.radius, self.filter, self.side]);
        let texel = 1.0 / self.side.max(1.0);
        out.extend([-texel, texel, self.alpha, 0.0]);
        out.extend_from_slice(hull_planes().as_flattened());
        out
    }
}

/// The apply's members after the header.
const APPLY_MEMBERS: &str = r"    screen_to_world: mat4x4<f32>,
    shadow_view_proj: mat4x4<f32>,
    hull_center: vec4<f32>,
    hull_left: vec4<f32>,
    hull_up: vec4<f32>,
    shadow_direction: vec4<f32>,
    // x: half the box's depth, y: its half width, z: the filter (0 point,
    // 1 bilinear, 2 fancy), w: the map's side in texels.
    scale: vec4<f32>,
    // xy: texel_offset, z: shadow_alpha.
    extra: vec4<f32>,
    hull_planes: array<vec4<f32>, 14>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var zbuffer: texture_2d<f32>;
@group(1) @binding(2) var normal_buffer: texture_2d<f32>;
@group(1) @binding(4) var shadow_map: texture_2d<f32>;
";

/// `shadow_apply.frag` in WGSL. A wgpu pixel is the GL preview's
/// `gl_FragCoord` at the same place (both pictures keep row 0 where the
/// translated passes' flipped y puts it); the scene depth and the map hold
/// reversed depth, `1 − ` the GL preview's.
const APPLY_BODY: &str = r"
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) fade: f32,
};

@vertex
fn vs_apply(@location(0) position: vec3<f32>, @builtin(instance_index) i: u32) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(position.xy, 0.0, 1.0);
    out.fade = records[i].fade.x;
    return out;
}

// The map clamped and point sampled (`sub_140847650`), within its square.
fn map_at(uv: vec2<f32>, offset: vec2<f32>) -> f32 {
    let side = draw.scale.w;
    let t = clamp(floor(uv * side + offset), vec2<f32>(0.0), vec2<f32>(side - 1.0));
    return 1.0 - textureLoad(shadow_map, vec2<i32>(t), 0).r;
}

// GLSL's `step(z, stored)`.
fn lit(z: f32, stored: f32) -> f32 {
    return select(0.0, 1.0, stored >= z);
}

// `sample_percentage_closer_PCF_3x3_block` with `BILINEAR_SHADOWS`.
fn bilinear(uv: vec2<f32>, z: f32) -> f32 {
    let b = fract(uv * draw.scale.w);
    let c = vec2<f32>(1.0) - b;
    let sum = c.x * c.y * lit(z, map_at(uv, vec2<f32>(-1.0, -1.0)))
        + c.y * lit(z, map_at(uv, vec2<f32>(0.0, -1.0)))
        + b.x * c.y * lit(z, map_at(uv, vec2<f32>(1.0, -1.0)))
        + c.x * lit(z, map_at(uv, vec2<f32>(-1.0, 0.0)))
        + lit(z, map_at(uv, vec2<f32>(0.0, 0.0)))
        + b.x * lit(z, map_at(uv, vec2<f32>(1.0, 0.0)))
        + c.x * b.y * lit(z, map_at(uv, vec2<f32>(-1.0, 1.0)))
        + b.y * lit(z, map_at(uv, vec2<f32>(0.0, 1.0)))
        + b.x * b.y * lit(z, map_at(uv, vec2<f32>(1.0, 1.0)));
    return sum / 4.0;
}

// `sample_percentage_closer_PCF_5x5_block_predicated`: 4×4 points, a 3×3
// bilinear.
fn fancy(uv: vec2<f32>, z: f32) -> f32 {
    let b = fract(uv * draw.scale.w + vec2<f32>(0.5));
    let c = vec2<f32>(1.0) - b;
    var offsets = array<f32, 4>(-1.5, -0.5, 0.5, 1.5);
    var columns = array<f32, 4>(c.x, 1.0, 1.0, b.x);
    var rows = array<f32, 4>(c.y, 1.0, 1.0, b.y);
    var sum = 0.0;
    for (var row = 0; row < 4; row = row + 1) {
        for (var column = 0; column < 4; column = column + 1) {
            sum = sum + columns[column] * rows[row] * lit(z, map_at(uv, vec2<f32>(offsets[column], offsets[row])));
        }
    }
    return sum / 9.0;
}

@fragment
fn fs_apply(i: VsOut) -> @location(0) vec4<f32> {
    let pix = vec2<i32>(i.clip.xy);
    let stored = textureLoad(zbuffer, pix, 0).r;
    if (stored <= 0.0) {
        discard;
    }
    var world = draw.screen_to_world * vec4<f32>(i.clip.xy, 1.0 - stored, 1.0);
    world = world / world.w;
    let offset = world.xyz - draw.hull_center.xyz;
    let hull = vec3<f32>(
        dot(offset, draw.shadow_direction.xyz) / draw.scale.x,
        dot(offset, draw.hull_left.xyz) / draw.scale.y,
        dot(offset, draw.hull_up.xyz) / draw.scale.y
    );
    for (var face = 0; face < 14; face = face + 1) {
        let plane = draw.hull_planes[face];
        if (dot(plane.xyz, hull) > plane.w) {
            discard;
        }
    }
    let clip = draw.shadow_view_proj * vec4<f32>(world.xyz, 1.0);
    // The map was drawn half a texel over; the apply reads it without.
    let uv = (clip.xy - draw.extra.xy) * 0.5 + vec2<f32>(0.5);
    let z = clip.z * 0.5 + 0.5;
    let normal = textureLoad(normal_buffer, pix, 0).xyz * 2.0 - vec3<f32>(1.0);
    let cosine = dot(normal, -draw.shadow_direction.xyz);
    var falloff = clamp(z * 2.0 - 1.0, 0.0, 1.0);
    falloff = falloff * falloff;
    let darkness = draw.extra.z * i.fade * (1.0 - falloff * falloff) * clamp(0.65 + cosine * 5.0, 0.0, 1.0);
    var darken = 1.0;
    if (darkness > 0.001) {
        var closer = 0.0;
        if (draw.scale.z > 1.5) {
            closer = fancy(uv, z);
        } else if (draw.scale.z > 0.5) {
            closer = bilinear(uv, z);
        } else {
            closer = lit(z, map_at(uv, vec2<f32>(0.0)));
        }
        darken = clamp(1.01 - darkness + closer * darkness, 0.0, 1.0);
        darken = darken * darken;
    }
    // `CHANNEL_TRANSFORM` with no level: (1, 1, 0.2, 1).
    return vec4<f32>(darken, 0.0, 0.0, darken) + vec4<f32>(0.2, 0.2, 0.2, 1.0);
}
";

/// The apply's whole WGSL source.
pub fn object_shadow_apply_source() -> String {
    format!("struct Draw {{\n{DRAW_HEADER_WGSL}{APPLY_MEMBERS}{RECORDS_WGSL}{APPLY_BODY}")
}

/// The apply's pass over the screen.
pub struct ObjectShadowApply {
    values: Mutex<Option<ApplyValues>>,
    layout: VertexLayoutId,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl MaterialPasses for ObjectShadowApply {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == SHADOW_APPLY).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: self.layout, interface: None, state: object_shadow_apply_state() })
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        let point = SamplerState::point_clamp();
        vec![MaterialTexture::frame(TargetRef::Depth, point), MaterialTexture::frame(TargetRef::Frame(1), point), MaterialTexture::frame(SHADOW_MAP, point)]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = (entry, draw);
        let values = self.values.lock().unwrap_or_else(PoisonError::into_inner).unwrap_or_default();
        block(&values.floats())
    }
}

/// A full-screen triangle drawn by one material in `scene`, tagged `tags`:
/// its instance.
fn push_triangle(scene: &mut Scene, passes: Arc<dyn MaterialPasses>, tags: DrawableTags) -> u32 {
    let material = MaterialId(scene.materials.len() as u32);
    scene.materials.push(MaterialEntry { passes });
    scene.meshes.push(MeshEntry { desc: screen_triangle(material) });
    scene.instances.push(Instance {
        mesh: MeshId((scene.meshes.len() - 1) as u32),
        transform: IDENTITY_TRANSFORM,
        lighting: InstanceLighting::None,
        cubemap: None,
        fade: FadeRange::default(),
        cluster: None,
        tags,
        pick: PickId::NONE,
    });
    (scene.instances.len() - 1) as u32
}

/// The object's self shadow in its scene.
pub struct ObjectShadow {
    apply: Arc<ObjectShadowApply>,
    /// The apply's triangle.
    pub instance: u32,
}

impl ObjectShadow {
    /// The apply's triangle in `built`'s scene and every material reading
    /// the mask, if any material casts.
    pub fn build(built: &mut ReachObjectScene) -> Option<Self> {
        if !built.materials.iter().any(|(_, material)| material.casts_object_shadow()) {
            return None;
        }
        let source: Arc<str> = Arc::from(object_shadow_apply_source());
        let layout = screen_triangle(MaterialId(0)).layout.id();
        let apply = Arc::new(ObjectShadowApply {
            values: Mutex::new(None),
            layout,
            vertex: wgsl_stage("reach object shadow apply", &source, "vs_apply"),
            fragment: wgsl_stage("reach object shadow apply", &source, "fs_apply"),
        });
        let instance = push_triangle(&mut built.scene, apply.clone(), SHADOW_APPLY_TAG);
        for (_, material) in &built.materials {
            material.set_shadow_mask(Some(SHADOW_MASK));
        }
        Some(Self { apply, instance })
    }

    /// This frame's camera, for a frame of `size`: the casters' map
    /// projection ([`sub_square`]d), or none when the frame draws no shadow
    /// (`frame.self_shadow` off, the object no caster, or a view the apply
    /// cannot undo).
    pub(in crate::app::model_preview) fn update(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> Option<[f32; 16]> {
        let made = Self::values(frame, size);
        *self.apply.values.lock().unwrap_or_else(PoisonError::into_inner) = made.map(|(values, _)| values);
        made.map(|(_, map)| map)
    }

    fn values(frame: &ModelGpuFrame, size: [u32; 2]) -> Option<(ApplyValues, [f32; 16])> {
        if !frame.self_shadow {
            return None;
        }
        frame.preview.reach.shadow_caster?;
        let viewport = size.map(|side| side as i32);
        let camera = object_shadow_camera(frame, viewport);
        let screen_to_world = screen_to_relative_world(&view_projection(&frame.camera), viewport, [0.0; 3])?;
        let filter = match camera.filter() {
            ReachShadowFilter::Point => 0.0,
            ReachShadowFilter::Bilinear => 1.0,
            ReachShadowFilter::Fancy => 2.0,
        };
        let side = (camera.pixels.max(1) as u32).min(OBJECT_MAP_SIDE);
        let values = ApplyValues {
            screen_to_world,
            shadow_view_projection: camera.view_projection,
            center: camera.center,
            left: camera.left,
            up: camera.up,
            direction: camera.direction,
            half_depth: camera.half_depth,
            radius: camera.radius,
            filter,
            side: side as f32,
            // `compute_lod_and_alpha`'s fade: full inside the preview's framing.
            alpha: 1.0,
        };
        Some((values, sub_square(&camera.view_projection, side)))
    }
}

/// One screen-space light's pass: the level's `light_apply_base.hlsl`
/// port, reading the light this frame set.
pub struct ObjectScreenLight {
    light: Mutex<Option<ReachScreenLight>>,
    camera: Arc<Mutex<LightCamera>>,
    layout: VertexLayoutId,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

/// What every light's pass reads of the camera: the inverse `world_at`
/// takes (the GL preview's view projection, its depth negated as the
/// header's `GlFixup` reads it back) and the eye.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct LightCamera {
    inverse: Mat4,
    eye: [f32; 3],
}

/// The block `light_apply_source` reads after the header (the level's
/// `ReachLightMaterial::values`, the exposure folded into the colour).
fn light_values(light: &ReachScreenLight, camera: &LightCamera) -> Vec<f32> {
    let mut values: Vec<f32> = mat4_floats(&camera.inverse).collect();
    let v4 = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
    let (tan, aspect, frustum) = light.frustum.map_or((1.0, 1.0, 0.0), |[tan, aspect]| (tan, aspect, 1.0));
    for row in [
        v4(light.position, light.attenuation[0]),
        v4(light.forward, light.attenuation[1]),
        v4(light.left, light.attenuation[2]),
        v4(light.up, light.attenuation[3]),
        v4(light.color, light.power),
        [tan, aspect, frustum, if light.specular { 1.0 } else { 0.0 }],
        v4(camera.eye, 1.0),
        // The object view's lights keep the whole screen.
        super::lights::FULL_SCREEN_RECT,
    ] {
        values.extend(row);
    }
    values
}

impl MaterialPasses for ObjectScreenLight {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == LIGHT).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: self.layout, interface: None, state: light_state() })
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        let point = SamplerState::point_clamp();
        vec![MaterialTexture::frame(TargetRef::Depth, point), MaterialTexture::frame(TargetRef::Frame(0), point), MaterialTexture::frame(TargetRef::Frame(1), point)]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = (entry, draw);
        let camera = *self.camera.lock().unwrap_or_else(PoisonError::into_inner);
        let light = self.light.lock().unwrap_or_else(PoisonError::into_inner).clone();
        light.map_or_else(Vec::new, |light| block(&light_values(&light, &camera)))
    }
}

/// `light` as the level's screen light pass takes it, its colour times
/// `exposure`: placed at its volume's origin (a frustum's apex) with the
/// GL preview's `light_attenuation`. A frustum's `light_rotation` rows are
/// `½(f − up·cot/h)` and `½(f − left·cot)` (`ReachLight::lit`), so `f − 2·row`
/// gives each axis scaled: `left·cot` and `up·cot/h`, whence the half angle's
/// tangent `1/cot` and the aspect on up `h`. A degenerate frustum draws as a
/// sphere.
pub fn object_screen_light(light: &ReachLitLight, exposure: f32) -> ReachScreenLight {
    let forward = light.forward;
    let [first, second, _] = light.rotation;
    let mut axes = (second, first, None);
    if light.frustum {
        let up: [f32; 3] = std::array::from_fn(|axis| forward[axis] - 2.0 * first[axis]);
        let left: [f32; 3] = std::array::from_fn(|axis| forward[axis] - 2.0 * second[axis]);
        let (cot, up_length) = (length(left), length(up));
        if cot > 1e-6 && up_length > 1e-6 {
            axes = (left.map(|v| v / cot), up.map(|v| v / up_length), Some([1.0 / cot, cot / up_length]));
        }
    }
    let (left, up, frustum) = axes;
    ReachScreenLight {
        bsp: 0,
        instance: 0,
        position: light.origin,
        forward,
        left,
        up,
        color: light.color.map(|channel| channel * exposure),
        specular: light.specular,
        fade_out: 0.0,
        fade_start: 0.0,
        attenuation: light.attenuation,
        power: light.falloff_power,
        frustum,
        near_fading: 0.0,
    }
}

/// The GL preview's `near_fade`: 0 at the light, full past twice its `near
/// fading distance`.
fn near_fade(light: &ReachLitLight, eye: [f32; 3]) -> f32 {
    if light.near_fading <= 0.0 {
        return 1.0;
    }
    let distance = (0..3).map(|axis| (light.position[axis] - eye[axis]).powi(2)).sum::<f32>().sqrt();
    (distance / light.near_fading - 1.0).clamp(0.0, 1.0)
}

/// The GL preview's `screen_light_exposure`: a tag light takes
/// `g_exposure.r`, a cheap light the exposure whole.
pub fn screen_light_exposure(cheap: bool, stops: f32) -> f32 {
    let [scaled, _, whole, _] = stops_exposure(stops);
    if cheap { whole } else { scaled }
}

/// One frame's lights: the inline rows and each drawn screen light.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjectLightFrame {
    pub inline: Vec<[[f32; 4]; 5]>,
    /// Each drawn screen light's slot (cheap lights, then `light`s) and its
    /// near fade.
    pub screen: Vec<(usize, f32)>,
}

/// The object's lights in its scene: a screen light pass for each of its
/// cheap lights and `light`s (whichever of them light the screen this frame
/// draw), and the onsets the lights' ages count from.
pub struct ObjectLights {
    /// Per light slot (cheap lights, then `light`s), its pass and triangle.
    slots: Vec<(Arc<ObjectScreenLight>, u32)>,
    camera: Arc<Mutex<LightCamera>>,
    onsets: Mutex<EffectOnsets>,
}

impl ObjectLights {
    /// A pass and triangle per light of `frame`'s object in `built`'s
    /// scene, if it has any.
    pub(in crate::app::model_preview) fn build(built: &mut ReachObjectScene, frame: &ModelGpuFrame) -> Option<Self> {
        let count = frame.preview.reach.cheap_lights.len() + frame.preview.reach.lights.len();
        if count == 0 {
            return None;
        }
        let source: Arc<str> = Arc::from(light_apply_source());
        let layout = screen_triangle(MaterialId(0)).layout.id();
        let camera = Arc::new(Mutex::new(LightCamera::default()));
        let slots = (0..count)
            .map(|_| {
                let material = Arc::new(ObjectScreenLight {
                    light: Mutex::new(None),
                    camera: Arc::clone(&camera),
                    layout,
                    vertex: wgsl_stage("reach object screen light", &source, "vs_light"),
                    fragment: wgsl_stage("reach object screen light", &source, "fs_light"),
                });
                let instance = push_triangle(&mut built.scene, material.clone(), REACH_LIGHT);
                (material, instance)
            })
            .collect();
        Some(Self { slots, camera, onsets: Mutex::new(EffectOnsets::default()) })
    }

    /// Every light of the frame, lit (`frame_lights_of`): its cheap lights by
    /// render time, its `light`s by their age since their scale came on;
    /// each with its slot.
    fn lit(&self, frame: &ModelGpuFrame) -> (Vec<usize>, Vec<ReachLitLight>) {
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let (mut slots, mut lit) = (Vec::new(), Vec::new());
        let cheap = &frame.preview.reach.cheap_lights;
        for (index, light) in cheap.iter().enumerate() {
            if !frame.shown.is(REACH_CHEAP_LIGHTS, index) {
                continue;
            }
            let values = frame.function_values_of_object(light.object);
            let colors = frame.change_colors_of_object(light.object);
            if let Some(made) = light.lit(values, &colors, bones, frame.time) {
                slots.push(index);
                lit.push(made);
            }
        }
        let mut onsets = self.onsets.lock().unwrap_or_else(PoisonError::into_inner);
        for (index, light) in frame.preview.reach.lights.iter().enumerate() {
            if !frame.shown.is(REACH_LIGHTS, index) {
                continue;
            }
            let values = frame.function_values_of_object(light.object);
            let colors = frame.change_colors_of_object(light.object);
            let onset = onsets.of(light.object, light.scale_name(), values, frame.time);
            if let Some(made) = light.lit(values, &colors, bones, frame.time - onset) {
                slots.push(cheap.len() + index);
                lit.push(made);
            }
        }
        (slots, lit)
    }

    /// This frame's lights, each screen light's pass set (exposed at
    /// `screen`'s stops) and the rest cleared.
    pub(in crate::app::model_preview) fn update(&self, frame: &ModelGpuFrame, screen: &Gen3ScreenSettings) -> ObjectLightFrame {
        let (slots, lit) = self.lit(frame);
        let mut out = ObjectLightFrame { inline: inline_rows(&lit), screen: Vec::new() };
        let eye = eye_position(&frame.camera);
        let camera = light_camera(&view_projection(&frame.camera), eye);
        *self.camera.lock().unwrap_or_else(PoisonError::into_inner) = camera.unwrap_or_default();
        let stops = screen.stops();
        let mut set: Vec<Option<ReachScreenLight>> = vec![None; self.slots.len()];
        for (slot, light) in slots.into_iter().zip(&lit) {
            if light.method != ReachLightMethod::Screenspace || camera.is_none() || slot >= set.len() {
                continue;
            }
            // `draw_screen_lights` skips a light whose combo pass the kit lacks.
            let combo = usize::from(light.frustum) + 2 * usize::from(light.specular);
            if frame.passes.reach_light_passes.get(combo).is_none_or(Option::is_none) {
                continue;
            }
            let fade = near_fade(light, eye);
            if fade <= 1e-4 {
                continue;
            }
            set[slot] = Some(object_screen_light(light, screen_light_exposure(light.cheap, stops)));
            out.screen.push((slot, fade));
        }
        for ((material, _), light) in self.slots.iter().zip(set) {
            *material.light.lock().unwrap_or_else(PoisonError::into_inner) = light;
        }
        out
    }

    /// The scene instances `frame`'s screen lights draw, with their fades.
    pub fn instances(&self, frame: &ObjectLightFrame) -> Vec<(u32, f32)> {
        frame.screen.iter().filter_map(|&(slot, fade)| self.slots.get(slot).map(|(_, instance)| (*instance, fade))).collect()
    }
}

/// The light passes' camera: the inverse of the GL preview's
/// `view_projection` (column major) with its depth row negated (`world_at`
/// reads `GlFixup` depth back as `2d − 1`, the GL preview's `−z`), and the
/// eye; none for a view that does not invert.
fn light_camera(view_projection: &[f32; 16], eye: [f32; 3]) -> Option<LightCamera> {
    let mut m: Mat4 = std::array::from_fn(|column| std::array::from_fn(|row| view_projection[column * 4 + row]));
    for column in &mut m {
        column[2] = -column[2];
    }
    invert4(&m).map(|inverse| LightCamera { inverse, eye })
}

/// `accum_LDR_temp` in the object frame (after the bloom levels): the low
/// resolution bloom's halved frame.
pub const BLOOM_TEMP: TargetRef = TargetRef::Frame(11);

/// A frame size on the bloom's high resolution path, for a frame built
/// without its size ([`ReachObjectFeatures::frame`]).
#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
pub const HIGH_RESOLUTION_FRAME: [u32; 2] = [1920, 1080];

/// The bloom of an object frame of one size: its chain (the level frame's,
/// on the GL preview's high or low resolution path by that size) and its
/// levels' targets.
#[derive(Debug, Clone)]
pub struct ObjectBloom {
    pub chain: ReachBloomChain,
    /// `Frame(5)` to `Frame(11)`: the six levels, then `accum_LDR_temp`.
    pub targets: Vec<TargetDesc>,
}

impl ObjectBloom {
    /// The bloom of a frame of `size` ([`reach_bloom_chain_at`]).
    pub fn at(settings: &ReachBloomSettings, size: [u32; 2]) -> Self {
        Self { chain: reach_bloom_chain_at(settings, size, BLOOM_TEMP), targets: bloom_targets_at(size) }
    }
}

/// What the object's camo hides (the GL preview's `behind`: the scene
/// framebuffer, cleared to the background, copied into an sRGB texture
/// before the object draws), cleared here to the background decoded:
/// `RGBA8` sRGB, so it holds the same bytes and reads back the same light.
pub const CAMO_BEHIND: TargetRef = TargetRef::Frame(12);

/// A frame target's place in [`FrameDesc::targets`]: `Frame(i)` is the
/// `i`th (where [`TargetRef::index`] counts the HDR, LDR and depth first).
fn frame_slot(target: TargetRef) -> usize {
    match target {
        TargetRef::Frame(index) => index as usize,
        other => panic!("{other:?} is not one of the frame's own targets"),
    }
}

/// sRGB's decode of one channel.
fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.040_45 { channel / 12.92 } else { ((channel + 0.055) / 1.055).powf(2.4) }
}

/// Which feature stages a Reach object frame carries.
#[derive(Debug, Clone, Default)]
pub struct ObjectFrameLayout {
    pub shadow: bool,
    pub lights: bool,
    /// The camo's stages ([`CAMO_BEHIND`]'s clear, the [`CAMO`] draw).
    pub camo: bool,
    /// The object's particle systems' stage (`EffectsLayer`).
    pub particles: bool,
    pub bloom: Option<ObjectBloom>,
    /// The shield impact's stage ([`shield_stage`]), after the camo.
    pub shield: bool,
    /// The area screen effects' composite ([`screen_composite_stage`]) in
    /// place of the fixed one.
    pub screen: bool,
}

/// The frame's targets: Halo 3's albedo and normal, the shadow's mask and
/// map (1×1 stand-ins without the shadow), a stand-in at `Frame(4)`, and the
/// bloom levels at the level frame's indices (`Frame(5)` to `Frame(10)`,
/// which [`reach_bloom_chain_at`]'s stages name) and the low path's temp
/// ([`BLOOM_TEMP`]) with the bloom.
pub fn object_frame_targets(base: &[TargetDesc], layout: &ObjectFrameLayout) -> Vec<TargetDesc> {
    let stand_in = |name| TargetDesc { name, format: wgpu::TextureFormat::Rgba8Unorm, size: Some([1, 1]) };
    let mut targets: Vec<TargetDesc> = base.iter().take(2).cloned().collect();
    if layout.shadow {
        targets.push(TargetDesc { name: "reach object shadow mask", format: wgpu::TextureFormat::Rgba8Unorm, size: None });
        targets.push(TargetDesc { name: "reach object shadow map", format: MAP_FORMAT, size: Some([OBJECT_MAP_SIDE; 2]) });
    } else {
        targets.push(stand_in("unused shadow mask"));
        targets.push(stand_in("unused shadow map"));
    }
    targets.push(stand_in("unused"));
    if let Some(bloom) = &layout.bloom {
        targets.extend(bloom.targets.iter().cloned());
    }
    if layout.camo {
        while targets.len() < frame_slot(CAMO_BEHIND) {
            targets.push(stand_in("unused"));
        }
        targets.push(TargetDesc { name: "reach object camo behind", format: wgpu::TextureFormat::Rgba8UnormSrgb, size: None });
    }
    targets
}

/// What the camo hides, laid before anything of the object: the
/// background, decoded (see [`CAMO_BEHIND`]).
fn camo_behind_stage(background: [f32; 3]) -> StageDesc {
    let [r, g, b] = background.map(|channel| f64::from(srgb_to_linear(channel)));
    StageDesc {
        name: "reach object camo behind",
        kind: StageKind::Clear,
        targets: TargetSet { color: vec![CAMO_BEHIND], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: None, stencil: None }),
        ..StageDesc::default()
    }
}

/// The camo (`blended_transparents`' camo element, `draw_camo`): every part's
/// [`CAMO`] pass into the accumulation, depth tested (and written, by an
/// opaque camo's state), after the transparents. The GL preview sorts it
/// among them at the object's origin; an object whose transparents lie
/// behind its origin draws them before the camo here too, one nearer after
/// it there (`[not matched: transparents nearer than the object's origin
/// under camo]`).
fn camo_stage() -> StageDesc {
    StageDesc {
        name: "reach object camo",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::All },
        entry: CAMO,
        order: DrawOrder::StateSorted,
        ..StageDesc::default()
    }
}

/// The self shadow's stages, before the static lighting: the casters' map
/// (from no camera of the frame's: the casters read their map projection
/// from their values), the mask's clear, the apply.
fn shadow_stages() -> Vec<StageDesc> {
    let side = OBJECT_MAP_SIDE;
    let view = View { size: [side, side], depth: DepthConvention::GlFixup, ..View::default() };
    let visible = VisibleSet { instances: vec![(OBJECT_INSTANCE, 1.0)], objects: Vec::new() };
    let mask = || TargetSet { color: vec![SHADOW_MASK], depth: None, inputs: Vec::new() };
    vec![
        StageDesc {
            name: "reach object shadow generate",
            kind: StageKind::Draw,
            targets: TargetSet { color: Vec::new(), depth: Some(SHADOW_MAP), inputs: Vec::new() },
            clear: Some(ClearValues { color: None, depth: Some(DEPTH_CLEAR), stencil: None }),
            select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::Opaque },
            entry: OBJECT_SHADOW_GENERATE,
            order: DrawOrder::StateSorted,
            view: Some(Arc::new(StageView { view, visible: Some(visible), viewport: Some([0, 0, side, side]) })),
            ..StageDesc::default()
        },
        StageDesc { name: "reach object shadow mask", kind: StageKind::Clear, targets: mask(), clear: Some(ClearValues { color: Some(MASK_CLEAR), depth: None, stencil: None }), ..StageDesc::default() },
        StageDesc {
            name: "reach object shadow apply",
            kind: StageKind::Draw,
            targets: mask(),
            select: Select { tags: SHADOW_APPLY_TAG, pass: PassFilter::All },
            entry: SHADOW_APPLY,
            order: DrawOrder::StateSorted,
            ..StageDesc::default()
        },
    ]
}

/// The screen lights' stage, after the static lighting: added into the
/// accumulation, reading the depth, albedo and normal.
fn lights_stage() -> StageDesc {
    StageDesc {
        name: "reach object screen lights",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: None, inputs: Vec::new() },
        select: Select { tags: REACH_LIGHT, pass: PassFilter::All },
        entry: LIGHT,
        order: DrawOrder::StateSorted,
        ..StageDesc::default()
    }
}

/// [`reach_object_frame`] with `layout`'s feature stages in the GL order
/// (module doc), compositing with `composite` (with the bloom, a
/// [`reach_bloomed_composite_stage`] id, reading the bloom's last level).
pub fn reach_object_frame_with(composite: ShaderId, background: [f32; 3], layout: &ObjectFrameLayout) -> FrameDesc {
    let mut frame = reach_object_frame(composite, background);
    frame.targets = object_frame_targets(&frame.targets, layout);
    let position = |frame: &FrameDesc, name: &str| frame.stages.iter().position(|stage| stage.name == name);
    if layout.shadow
        && let Some(at) = position(&frame, "static lighting")
    {
        frame.stages.splice(at..at, shadow_stages());
    }
    if layout.lights
        && let Some(at) = position(&frame, "static lighting")
    {
        frame.stages.insert(at + 1, lights_stage());
    }
    if layout.camo
        && let Some(at) = position(&frame, "transparents")
    {
        frame.stages.insert(at + 1, camo_stage());
        frame.stages.insert(0, camo_behind_stage(background));
    }
    // `Gen3State::draw`: `shield_impact` then the game's shield, after the
    // transparents and the camo among them.
    if layout.shield
        && let Some(at) = position(&frame, "reach object camo").or_else(|| position(&frame, "transparents"))
    {
        frame.stages.insert(at + 1, shield_stage());
    }
    // `c_player_view::render`: the sprites after the transparents and the
    // camo among them (the GL preview's `draw_sprites(Rest)`), and after the
    // shield, before the bloom takes the scene.
    if layout.particles
        && let Some(at) = position(&frame, "reach object shield").or_else(|| position(&frame, "reach object camo")).or_else(|| position(&frame, "transparents"))
    {
        frame.stages.insert(at + 1, particle_stage(TargetRef::Hdr, TargetRef::Depth));
    }
    if let Some(bloom) = &layout.bloom
        && let Some(at) = position(&frame, "composite")
    {
        frame.stages.splice(at..at, bloom.chain.stages.iter().cloned());
        if let Some(stage) = frame.stages.iter_mut().find(|stage| stage.name == "composite") {
            stage.targets.inputs.push(BLOOM_RESULT);
        }
        frame.shaders.extend(bloom.chain.shaders.iter().cloned());
    }
    // The area screen effects' composite: its triangle reads the
    // accumulation, the depth and the bloom's last level itself.
    if layout.screen
        && let Some(at) = position(&frame, "composite")
    {
        frame.stages[at] = screen_composite_stage(background);
    }
    frame
}

/// Which features to build.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ObjectFeatureSwitches {
    pub shadow: bool,
    pub lights: bool,
    pub bloom: bool,
    /// The object's particle systems.
    pub particles: bool,
    /// The camo's stage, for a scene built with camo passes (the preview's
    /// camo on: `reach_object_scene` adds them).
    pub camo: bool,
    /// The shield impact's stage, for a scene built with the shield (it
    /// shows: `reach_object_scene` builds it then).
    pub shield: bool,
    /// The area screen effects' composite, for an object with any.
    pub screen: bool,
    /// The object's antennas, light volumes, strips and cheap particles
    /// (OF-RE's [`ReachObjectSprites`]), for an object with any.
    pub sprites: bool,
    /// The object's lens flares (OF-RE's [`ReachObjectFlares`]).
    pub flares: bool,
}

impl ObjectFeatureSwitches {
    /// What the frame asks for: its self shadow and bloom toggles; the
    /// object's lights always (each frame decides which draw); its particles
    /// when the panel shows any of its systems (`draw_system`'s
    /// `PARTICLES` gate, all or nothing here: see [`ObjectParticles`]).
    pub(in crate::app::model_preview) fn of_frame(frame: &ModelGpuFrame) -> Self {
        Self {
            shadow: frame.self_shadow,
            lights: true,
            bloom: frame.bloom,
            particles: shows_particles(frame),
            camo: frame.active_camo,
            shield: shows_reach_shield(frame),
            screen: !frame.preview.gen3.screen_effects.is_empty(),
            sprites: has_object_sprites(frame),
            flares: !frame.preview.gen3.flares.is_empty(),
        }
    }
}

/// Whether the panel shows any of the frame's particle systems.
fn shows_particles(frame: &ModelGpuFrame) -> bool {
    (0..frame.preview.particles.len()).any(|index| frame.shown.is(PARTICLES, index))
}

/// The view size the particle sets are attached at (a set's quads follow
/// the view's frame, not its size; SW-1's host attaches Halo 3's at it).
const PARTICLE_VIEW_SIZE: [u32; 2] = [1024, 768];

/// The object's particle systems in its scene (the GL preview's
/// `Gen3State::draw_sprites` of `frame.preview.particles`): one set at the
/// identity run as the GL preview runs it (SW-H3's
/// [`halo3_object_particles`]: the owners' function values, the pose, the
/// ground, `gen3_lighting_constants`, the load, from the eye), through the
/// effects layer's WGSL port of `particle.frag`. Reach's sprites read the
/// frame's exposure stops (`SpritePass::stops`), 0 at the default screen
/// settings, as the set's.
///
/// The GL preview's `draw_system` skips a system on a permutation the
/// object does not show; the set does the same each bake
/// (`ParticleSet::set_shown`), and draws while any system shows.
pub struct ObjectParticles {
    pub layer: EffectsLayer,
}

impl ObjectParticles {
    /// The set attached to `built`'s scene, if the object has systems.
    pub(in crate::app::model_preview) fn build(built: &mut ReachObjectScene, frame: &ModelGpuFrame) -> Option<Self> {
        let mut set = halo3_object_particles(frame)?;
        set.set_shown(frame.shown.list(PARTICLES));
        let view = View::of_orbit(&frame.camera, PARTICLE_VIEW_SIZE);
        let layer = EffectsLayer::attach(vec![set], &mut built.scene, &view, Some(TargetRef::Depth));
        built.notes.extend(layer.notes.iter().cloned());
        Some(Self { layer })
    }

    /// The set advanced to `frame`'s time from its eye, on its pose.
    pub(in crate::app::model_preview) fn update(&self, frame: &ModelGpuFrame) {
        let eye = eye_position(&frame.camera);
        for feed in &self.layer.feeds {
            feed.with_set(|set| {
                // The frame's values (a play's pulse, a slider) and the shown
                // permutations, as the GL slot read them each frame.
                set.take_values(frame);
                set.set_shown(frame.shown.list(PARTICLES));
                set.bones.clone_from(&frame.bones);
            });
            // Through the feed, which drops the quads it kept for the last
            // view: a still camera would otherwise keep the first frame's.
            feed.advance_to(frame.time, eye);
        }
    }
}

/// A Reach object's features in its scene, and what each frame draws of them.
pub struct ReachObjectFeatures {
    pub shadow: Option<ObjectShadow>,
    pub lights: Option<ObjectLights>,
    pub particles: Option<ObjectParticles>,
    /// Whether the camo draws: switched on and some material has its pass.
    pub camo: bool,
    /// Whether the shield's stage draws: switched on and the scene built it
    /// (`ReachObjectScene::shield`).
    pub shield: bool,
    /// The area screen effects ([`ObjectScreen`]).
    pub screen: Option<ObjectScreen>,
    /// The bloom's settings; its chain is laid out by the frame's size
    /// ([`Self::frame_at`]).
    pub bloom: Option<ReachBloomSettings>,
    /// The antennas, light volumes, strips and cheap particles (OF-RE).
    pub sprites: Option<ReachObjectSprites>,
    /// The lens flares, resolved against the frame's depth (OF-RE).
    pub flares: Option<ReachObjectFlares>,
    /// The screen blur and the camo's bloom source (OF-RE).
    pub post: Option<ReachObjectPost>,
    visible: Mutex<Vec<(u32, f32)>>,
}

impl ReachObjectFeatures {
    /// `switches`' features for `frame`'s object, their passes added to
    /// `built`'s scene. A feature the object does not have is none (a
    /// shadow with no caster, lights with no light).
    pub(in crate::app::model_preview) fn build(built: &mut ReachObjectScene, frame: &ModelGpuFrame, switches: ObjectFeatureSwitches) -> Self {
        let shadow = if switches.shadow { ObjectShadow::build(built) } else { None };
        let lights = if switches.lights { ObjectLights::build(built, frame) } else { None };
        let particles = if switches.particles { ObjectParticles::build(built, frame) } else { None };
        let camo = switches.camo && built.materials.iter().any(|(_, material)| material.has_camo());
        if camo {
            for (_, material) in &built.materials {
                material.set_scene_behind(Some(CAMO_BEHIND));
            }
        }
        let bloom = switches.bloom.then(ReachBloomSettings::default);
        let shield = switches.shield && built.shield.is_some();
        let screen = if switches.screen { ObjectScreen::build(&mut built.scene, frame, bloom.is_some()) } else { None };
        let mut notes = Vec::new();
        let sprites = if switches.sprites { ReachObjectSprites::build(&mut built.scene, frame, SpriteKinds::ALL, &mut notes) } else { None };
        let flares = if switches.flares { ReachObjectFlares::build(&mut built.scene, frame, &mut notes) } else { None };
        let post = ReachObjectPost::build(built, frame, camo && bloom.is_some(), &mut notes);
        built.notes.extend(notes);
        Self { shadow, lights, particles, camo, shield, screen, bloom, sprites, flares, post, visible: Mutex::new(vec![(OBJECT_INSTANCE, 1.0)]) }
    }

    /// Which stages a frame of `size` carries (the bloom's path and levels
    /// follow the size).
    pub fn layout_at(&self, size: [u32; 2]) -> ObjectFrameLayout {
        ObjectFrameLayout {
            shadow: self.shadow.is_some(),
            lights: self.lights.is_some(),
            camo: self.camo,
            particles: self.particles.is_some(),
            bloom: self.bloom.as_ref().map(|settings| ObjectBloom::at(settings, size)),
            shield: self.shield,
            screen: self.screen.is_some(),
        }
    }

    /// The frame of `size` ([`reach_object_frame_with`]): rebuild it when
    /// the size changes (the bloom's levels are sized by it, and below 720
    /// lines take the low resolution path).
    pub fn frame_at(&self, composite: ShaderId, background: [f32; 3], size: [u32; 2]) -> FrameDesc {
        let mut frame = reach_object_frame_with(composite, background, &self.layout_at(size));
        // In this order: the sprites, the flares after them, then the post.
        if let Some(sprites) = &self.sprites {
            sprites.insert_stages(&mut frame);
        }
        if let Some(flares) = &self.flares {
            flares.insert_stages(&mut frame);
        }
        if let Some(post) = &self.post {
            post.insert_stages(&mut frame);
        }
        frame
    }

    /// The flare resolve before the flares' stage of `frame` (FL-CORE).
    pub(in crate::app::model_preview) fn frame_passes(&self, frame: &FrameDesc) -> Vec<(usize, Arc<dyn FramePass>)> {
        self.flares.as_ref().and_then(|flares| flares.frame_pass(frame)).into_iter().collect()
    }

    /// The frame at a high resolution size ([`Self::frame_at`] with
    /// [`HIGH_RESOLUTION_FRAME`]): right for any frame above 720 lines.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn frame(&self, composite: ShaderId, background: [f32; 3]) -> FrameDesc {
        self.frame_at(composite, background, HIGH_RESOLUTION_FRAME)
    }

    /// The composite the frame takes: bloomed with the bloom.
    pub fn composite_stage(&self, settings: &ReachCompositeSettings) -> ShaderStage {
        if self.bloom.is_some() { reach_bloomed_composite_stage(settings) } else { reach_composite_stage(settings) }
    }

    /// One frame of `size`: the shadow's camera and the lights set, then
    /// every material's values ([`ReachObjectScene::bake_with`]), and the
    /// instances [`Self::visible`] draws.
    pub(in crate::app::model_preview) fn bake(&self, built: &ReachObjectScene, frame: &ModelGpuFrame, size: [u32; 2], screen: &Gen3ScreenSettings) {
        // The area screen effects' settings, ahead of everything they
        // expose (`c_player_view::render`); else the caller's.
        let sampled = self.screen.as_ref().map(|effects| effects.update(frame));
        let screen = sampled.as_ref().unwrap_or(screen);
        let shadow = self.shadow.as_ref().and_then(|shadow| shadow.update(frame, size));
        let lights = self.lights.as_ref().map(|lights| (lights, lights.update(frame, screen)));
        let mut visible = vec![(OBJECT_INSTANCE, 1.0)];
        if let (Some(shadow_feature), Some(_)) = (&self.shadow, shadow) {
            visible.push((shadow_feature.instance, 1.0));
        }
        let mut inline = Vec::new();
        if let Some((lights, lit)) = lights {
            visible.extend(lights.instances(&lit));
            inline = lit.inline;
        }
        if let Some(particles) = &self.particles
            && shows_particles(frame)
        {
            particles.update(frame);
            visible.extend(particles.layer.instances());
        }
        if self.shield
            && shows_reach_shield(frame)
            && let Some(shield) = &built.shield
        {
            shield.material.bake(frame, size, screen);
            visible.push((shield.instance, 1.0));
        }
        if let Some(effects) = &self.screen {
            visible.push((effects.instance, 1.0));
        }
        // `ReachGame::camo`: full camo through `globals`' curves.
        let camo_factor = frame.preview.reach.camo.as_ref().filter(|_| self.camo && frame.active_camo).map(|camo| camo.draw(1.0).factor);
        built.bake_with(frame, size, screen, &ObjectFrameGlobals { inline_lights: inline, shadow_mask: shadow.is_some(), shadow_view_projection: shadow, camo_factor });
        if let Some(sprites) = &self.sprites {
            sprites.bake(frame, screen.stops());
            visible.extend(sprites.instances());
        }
        if let Some(flares) = &self.flares {
            flares.bake(frame, size);
            visible.extend(flares.instances());
        }
        if let Some(post) = &self.post {
            post.bake_at(frame, size);
            visible.extend(post.instances());
        }
        *self.visible.lock().unwrap_or_else(PoisonError::into_inner) = visible;
    }

    /// What the last [`Self::bake`] draws: the object, the shadow's apply
    /// when it drew, each screen light with its fade, the particles.
    pub fn visible(&self) -> VisibleSet {
        VisibleSet { instances: self.visible.lock().unwrap_or_else(PoisonError::into_inner).clone(), objects: Vec::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(frame: &FrameDesc) -> Vec<&'static str> {
        frame.stages.iter().map(|stage| stage.name).collect()
    }

    /// With every feature the stages sit in the GL order: the shadow's map,
    /// clear and apply between the albedo decals and the static lighting,
    /// the screen lights after it, the particles right after the
    /// transparents, the bloom chain before the composite, which reads its
    /// last level; the targets put the bloom levels where the chain names
    /// them, the low path's temp after them. The control: with none, the
    /// plain frame.
    #[test]
    fn the_features_stages_sit_in_the_gl_order() {
        let layout = ObjectFrameLayout {
            shadow: true,
            lights: true,
            camo: true,
            particles: true,
            bloom: Some(ObjectBloom::at(&ReachBloomSettings::default(), [1000, 760])),
            shield: true,
            screen: false,
        };
        let frame = reach_object_frame_with(ShaderId(9), [0.1, 0.2, 0.3], &layout);
        let order = names(&frame);
        let at = |name: &str| order.iter().position(|known| *known == name).unwrap_or_else(|| panic!("no {name} in {order:?}"));
        assert!(at("albedo decals") < at("reach object shadow generate"));
        assert!(at("reach object shadow generate") < at("reach object shadow mask"));
        assert!(at("reach object shadow mask") < at("reach object shadow apply"));
        assert!(at("reach object shadow apply") < at("static lighting"));
        assert_eq!(at("reach object screen lights"), at("static lighting") + 1);
        assert_eq!(at("reach object camo"), at("transparents") + 1);
        assert_eq!(at("reach object shield"), at("reach object camo") + 1, "the shield after the camo");
        assert_eq!(at("particles"), at("reach object shield") + 1, "the sprites after the shield");
        assert_eq!(at("reach object camo behind"), 0, "what the camo hides is laid before the object");
        assert_eq!(frame.stages[at("reach object camo")].entry, CAMO);
        assert!(at("particles") < at("reach bloom curve") && at("reach bloom small down") < at("composite"));
        let composite = &frame.stages[at("composite")];
        assert_eq!(composite.targets.inputs, [TargetRef::Hdr, TargetRef::Depth, BLOOM_RESULT]);
        assert_eq!(frame.targets.len(), 13);
        assert_eq!(frame.targets[frame_slot(CAMO_BEHIND)].format, wgpu::TextureFormat::Rgba8UnormSrgb);
        assert_eq!(frame.targets[frame_slot(SHADOW_MAP)].format, MAP_FORMAT);
        let level = super::super::level_frame::frame_targets();
        for index in 5..=10 {
            assert_eq!(frame.targets[index].name, level[index].name, "bloom level {index}");
            assert_eq!(frame.targets[index].size, level[index].size, "a high resolution frame's fixed levels");
        }
        assert_eq!(frame.targets[frame_slot(BLOOM_TEMP)].name, "accum_LDR_temp");
        // Below 720 lines: the low path's levels, the frame divided, and its
        // downsample into the temp first.
        let small = reach_object_frame_with(ShaderId(9), [0.1, 0.2, 0.3], &ObjectFrameLayout { bloom: Some(ObjectBloom::at(&ReachBloomSettings::default(), [1000, 700])), ..ObjectFrameLayout::default() });
        assert_eq!(small.targets[5].size, Some([250, 175]));
        assert_eq!(small.targets[frame_slot(BLOOM_TEMP)].size, Some([500, 350]));
        let downsample = small.stages.iter().find(|stage| stage.name == "reach bloom downsample").expect("the low path halves the frame");
        assert_eq!(downsample.targets.color, [BLOOM_TEMP]);
        // Camo alone: stand-ins up to its target, the clear to the
        // background decoded (sRGB 0.5 is 0.214 light).
        let camo = reach_object_frame_with(ShaderId(9), [0.5, 0.0, 1.0], &ObjectFrameLayout { camo: true, ..ObjectFrameLayout::default() });
        assert_eq!(camo.targets.len(), frame_slot(CAMO_BEHIND) + 1);
        let clear = camo.stages[0].clear.as_ref().and_then(|clear| clear.color).expect("a colour clear");
        assert!((clear[0] - 0.214_041).abs() < 1e-5 && clear[1] == 0.0 && (clear[2] - 1.0).abs() < 1e-6, "{clear:?}");
        assert!(!frame.shaders.is_empty(), "the chain's shaders go with the frame");
        // The screen effects' composite takes the full-screen one's place,
        // after the bloom chain (the control: without, the full-screen one).
        let screened = reach_object_frame_with(ShaderId(9), [0.1, 0.2, 0.3], &ObjectFrameLayout { screen: true, ..layout });
        let last = screened.stages.last().expect("a composite");
        assert_eq!((last.name, last.entry), ("composite", super::super::object_screen::SCREEN_COMPOSITE));
        assert!(matches!(last.kind, StageKind::Draw));
        assert!(matches!(frame.stages.last().map(|stage| &stage.kind), Some(StageKind::FullScreen(_))));
        let plain = reach_object_frame_with(ShaderId(9), [0.1, 0.2, 0.3], &ObjectFrameLayout::default());
        assert_eq!(names(&plain), names(&reach_object_frame(ShaderId(9), [0.1, 0.2, 0.3])));
        assert_eq!(plain.targets.len(), 5, "stand-ins up to Frame(4), no bloom levels");
    }

    /// A full map is unchanged; a quarter map takes clip −1 to −1 and +1 to
    /// −0.5 (the control: the full map's +1 stays +1), depth and w untouched.
    #[test]
    fn a_smaller_map_draws_into_its_corner_square() {
        let mut ortho = [0.0f32; 16];
        ortho[0] = 0.5;
        ortho[5] = 0.25;
        ortho[10] = 0.1;
        ortho[12] = 0.2;
        ortho[13] = -0.3;
        ortho[14] = 0.4;
        ortho[15] = 1.0;
        let apply = |m: &[f32; 16], p: [f32; 3]| -> [f32; 4] { std::array::from_fn(|r| (0..3).map(|c| m[c * 4 + r] * p[c]).sum::<f32>() + m[12 + r]) };
        assert_eq!(sub_square(&ortho, OBJECT_MAP_SIDE), ortho);
        let quarter = sub_square(&ortho, OBJECT_MAP_SIDE / 4);
        let low = [(-1.0 - 0.2) / 0.5, (-1.0 + 0.3) / 0.25, 1.0];
        let high = [(1.0 - 0.2) / 0.5, (1.0 + 0.3) / 0.25, 1.0];
        let (l, h) = (apply(&quarter, low), apply(&quarter, high));
        assert!((l[0] + 1.0).abs() < 1e-5 && (l[1] + 1.0).abs() < 1e-5, "{l:?}");
        assert!((h[0] + 0.5).abs() < 1e-5 && (h[1] + 0.5).abs() < 1e-5, "{h:?}");
        assert_eq!((h[2], h[3]), (apply(&ortho, high)[2], 1.0));
        assert!((apply(&ortho, high)[0] - 1.0).abs() < 1e-5);
    }

    fn lit(frustum: bool) -> ReachLitLight {
        let (forward, up, left) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
        let (cot, height) = (2.0f32, 0.5f32);
        let row = |side: [f32; 3], by: f32| -> [f32; 3] { std::array::from_fn(|axis| 0.5 * (forward[axis] - side[axis] * by)) };
        ReachLitLight {
            method: ReachLightMethod::Screenspace,
            specular: true,
            frustum,
            origin: [1.0, 2.0, 3.0],
            position: [1.5, 2.0, 3.0],
            forward,
            color: [2.0, 4.0, 8.0],
            falloff_power: 3.0,
            attenuation: [5.0, 0.25, 0.8, 4.0],
            rotation: if frustum { [row(up, cot / height), row(left, cot), forward] } else { [up, left, forward] },
            range: [5.0, 1.0],
            cheap: false,
            near_fading: 0.0,
        }
    }

    /// A frustum's axes, tangent (1/cot) and aspect (h) come back from its
    /// rotation rows; its origin, attenuation and exposed colour pass
    /// through. The control: a sphere has no frustum and keeps its rows.
    #[test]
    fn a_frustums_shape_comes_back_from_its_rotation_rows() {
        let light = object_screen_light(&lit(true), 0.5);
        let [tan, aspect] = light.frustum.expect("a frustum");
        assert!((tan - 0.5).abs() < 1e-6 && (aspect - 0.5).abs() < 1e-6, "{tan} {aspect}");
        assert!((light.left[1] - 1.0).abs() < 1e-6 && (light.up[2] - 1.0).abs() < 1e-6);
        assert_eq!((light.position, light.attenuation, light.color), ([1.0, 2.0, 3.0], [5.0, 0.25, 0.8, 4.0], [1.0, 2.0, 4.0]));
        let sphere = object_screen_light(&lit(false), 1.0);
        assert_eq!((sphere.frustum, sphere.up, sphere.left), (None, [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]));
    }

    /// A tag light is an eighth of a cheap one at rest (the GL preview's
    /// `screen_light_exposure`); the near fade is 0 at the light and full at
    /// twice its distance.
    #[test]
    fn screen_lights_take_the_gl_previews_exposure_and_fade() {
        assert_eq!(screen_light_exposure(true, 0.0), 1.0);
        assert_eq!(screen_light_exposure(false, 0.0), 1.0 / 8.0);
        let mut light = lit(false);
        light.near_fading = 2.0;
        assert_eq!(near_fade(&light, light.position), 0.0);
        assert_eq!(near_fade(&light, [light.position[0] + 4.0, light.position[1], light.position[2]]), 1.0);
        light.near_fading = 0.0;
        assert_eq!(near_fade(&light, light.position), 1.0, "no fading distance: full");
    }

    /// The light camera undoes the view projection with its depth negated: a
    /// world point through the projection, its depth turned, comes back.
    #[test]
    fn the_light_camera_reads_reversed_depth_back() {
        let vp: [f32; 16] = [1.2, 0.1, 0.3, 0.3, 0.0, 1.5, 0.2, 0.2, 0.1, 0.0, -1.1, -1.0, 0.5, -0.4, 2.0, 3.0];
        let camera = light_camera(&vp, [0.0; 3]).expect("inverts");
        let world = [0.3f32, -0.2, 0.7];
        let clip: [f32; 4] = std::array::from_fn(|r| (0..3).map(|c| vp[c * 4 + r] * world[c]).sum::<f32>() + vp[12 + r]);
        let ndc = [clip[0] / clip[3], clip[1] / clip[3], -clip[2] / clip[3], 1.0];
        let back: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| camera.inverse[c][r] * ndc[c]).sum::<f32>());
        for axis in 0..3 {
            assert!((back[axis] / back[3] - world[axis]).abs() < 1e-4, "{back:?}");
        }
    }

    /// The apply validates in naga; its block is the header's 96 bytes
    /// short of what the WGSL lays out after it (two matrices, six vectors,
    /// fourteen planes).
    #[test]
    fn the_shadow_apply_validates() {
        let source = object_shadow_apply_source();
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap_or_else(|e| panic!("{e:?}"));
        let floats = ApplyValues { side: 64.0, ..ApplyValues::default() }.floats();
        assert_eq!(floats.len(), 32 + 24 + 56);
        assert_eq!(floats[32 + 16 + 3], 64.0, "the side in scale.w");
        assert_eq!(floats[32 + 20], -1.0 / 64.0, "texel_offset.x");
    }

    /// The generate state is depth only with the GL preview's biases
    /// negated (the spartans' engine pair: 0.002 and 81° as 1.414 rad);
    /// showing back faces culls nothing.
    #[test]
    fn the_generate_state_negates_the_gl_biases() {
        let state = object_shadow_generate_state(0.002, 1.414, false);
        assert!(state.depth_write && state.cull == CullKey::BACK);
        assert_eq!(state.write_mask, [0; 4], "no colour");
        assert_eq!(state.bias, DepthBiasKey::new(-33554, -1.414));
        assert_eq!(object_shadow_generate_state(0.002, 1.414, true).cull, CullKey::NONE);
    }
}

/// The gates: each feature drawn by the GL preview and by this frame from the
/// same loaded frame and camera, compared as the plain gate compares
/// (`object_frame::gate`): over the pixels either picture draws, at least
/// [`DRAWN_MATCH`] within one 8-bit step. Two controls must fail: the frame
/// from a camera turned 0.3 radians, and the feature off, which must match
/// the GL preview's feature picture on under half of the pixels the feature
/// changes there (at least [`FEATURE_PIXELS`] of them, or the kit object does
/// not show the feature).
#[cfg(all(test, target_os = "macos"))]
mod gate {
    use super::*;
    use blam_sim::models::model_features::paths::{GEN3_CHEAP_EMITTERS, GEN3_FLARES, GEN3_LIGHT_VOLUMES, GEN3_SCREEN_EFFECTS, GEN3_STRIPS};
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shot_frame};
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use crate::app::model_preview::next::games::reach::object_frame::reach_object_scene;
    use crate::app::model_preview::next::games::reach::shaders::ReachShaders;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::FrameStats;
    use blam_render::render::run_frame;
    use crate::core::game::GameId;

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;
    const FEATURE_PIXELS: usize = 200;
    const OBJECTS: [(&str, &str); 2] = [("objects\\characters\\spartans\\spartans", "biped"), ("objects\\vehicles\\human\\warthog\\warthog", "vehicle")];
    /// The `primary scale`s of the kit objects' attached `light`s (their
    /// `object/attachments`): the warthog's brake lights (`brakelights`), its
    /// dashboard lights and headlight beam (`driver_seat_power`), the
    /// spartans' shield-down glow (`shield_down`, a 0.5 sphere at its marker).
    const LIGHT_SCALES: [&str; 3] = ["brakelights", "driver_seat_power", "shield_down"];

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Feature {
        Shadow,
        Lights,
        Bloom,
        Camo,
        /// The parts' PRT passes (S2-RE): the GL preview's PRT on (the
        /// panel's default) against off.
        Prt,
        /// The shield impact at half damage (S2-RE).
        Shield,
    }

    fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, visible, caches, view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    fn matches(a: &[u8], b: &[u8]) -> bool {
        a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE)
    }

    fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> f64 {
        drawn_match_over(gl, wgpu, None, background)
    }

    /// [`drawn_match`] over the pixels `gl`, `wgpu` or `also` draws: with
    /// `also` the GL picture without the feature, the object's own outline
    /// joins the pixels compared (full camo on the preview's flat
    /// background shows the background, so neither camo picture draws).
    fn drawn_match_over(gl: &[u8], wgpu: &[u8], also: Option<&[u8]>, background: [u8; 3]) -> f64 {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut union, mut matched) = (0usize, 0usize);
        for (index, (a, b)) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()).enumerate() {
            let outline = also.and_then(|also| also.get(index * 4..index * 4 + 4)).is_some_and(drawn);
            if drawn(a) || drawn(b) || outline {
                union += 1;
                matched += usize::from(matches(a, b));
            }
        }
        matched as f64 / union.max(1) as f64
    }

    /// The pixels where `on` and `off` differ, and of them how many `ours`
    /// matches `on` at.
    fn feature_match(on: &[u8], off: &[u8], ours: &[u8]) -> (usize, usize) {
        let (mut changed, mut matched) = (0usize, 0usize);
        for ((a, b), c) in on.as_chunks::<4>().0.iter().zip(off.as_chunks::<4>().0.iter()).zip(ours.as_chunks::<4>().0.iter()) {
            if !matches(a, b) {
                changed += 1;
                matched += usize::from(matches(a, c));
            }
        }
        (changed, matched)
    }

    /// The object drawn by this frame with `switches`, from `frame` (and the
    /// frame turned 0.3 radians when `turned`).
    fn ours(source: &crate::core::source::TagSource, gpu: &Gpu, frame: &ModelGpuFrame, switches: ObjectFeatureSwitches, turned: bool) -> Result<(Vec<u8>, FrameStats, usize), String> {
        let mut shaders = ReachShaders::new(source);
        let mut built = reach_object_scene(source, frame, &mut shaders, DepthConvention::GlFixup)?;
        for note in built.notes.iter().filter(|note| note.starts_with("PRT") || note.contains("shield")) {
            eprintln!("NOTE {note}");
        }
        let features = ReachObjectFeatures::build(&mut built, frame, switches);
        let screen = Gen3ScreenSettings::default();
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let composite = caches.shaders.register(features.composite_stage(&ReachCompositeSettings::from_screen(&screen)));
        let desc = features.frame(composite, frame.background);
        let mut shown = frame.clone();
        if turned {
            shown.camera.yaw += 0.3;
        }
        features.bake(&built, &shown, SHOT_SIZE, &screen);
        let visible = features.visible();
        let extra = visible.instances.len() - 1;
        let (pixels, stats) = draw_scene(gpu, &mut caches, &desc, &built.scene, &visible, &View::of_orbit(&shown.camera, SHOT_SIZE));
        Ok((pixels, stats, extra))
    }

    fn gate(feature: Feature) {
        let name = format!("reach_object_{feature:?}_matches_the_gl_preview").to_lowercase();
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("{name}: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(&name) else {
            return;
        };
        let lights = ["reach.lights".to_owned(), "reach.cheap_lights".to_owned()];
        let mut failures = Vec::new();
        let mut shown_anywhere = false;
        for (model, kind) in OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut off = ShotOptions::new(GameId::HaloReach);
            off.no_prt = true;
            off.dropped = lights.to_vec();
            off.dropped.push(PARTICLES.to_owned());
            if feature == Feature::Lights {
                // At rest every attached light's scale is 0, so neither
                // preview lights anything: switched on, both sides read the
                // same values. What else those scales start (the brake
                // lights' lens flares, the beams' volumes, emitters) is left
                // out of both GL pictures, so they differ by the lights alone.
                off.forced = LIGHT_SCALES.iter().map(|name| ((*name).to_owned(), 1.0)).collect();
                off.dropped.extend([GEN3_FLARES, GEN3_LIGHT_VOLUMES, GEN3_CHEAP_EMITTERS, GEN3_STRIPS, GEN3_SCREEN_EFFECTS].map(str::to_owned));
            }
            let mut on = off.clone();
            match feature {
                Feature::Shadow => on.shadow = true,
                Feature::Bloom => on.bloom = true,
                Feature::Lights => on.dropped.retain(|feature| !lights.contains(feature)),
                Feature::Camo => on.camo = true,
                Feature::Prt => on.no_prt = false,
                // `current_shield_damage` forced to 0.5: the shield shows
                // (`ShieldSettings::showing`), recent and current alike.
                Feature::Shield => on.forced.push((crate::app::model_preview::gen3::shield_quantities::SHIELD_DAMAGE.to_owned(), 0.5)),
            }
            let loaded = shot_frame(&source, &shot, &on);
            let frame = &loaded.frame;
            let switches = ObjectFeatureSwitches {
                shadow: feature == Feature::Shadow,
                lights: feature == Feature::Lights,
                bloom: feature == Feature::Bloom,
                particles: false,
                camo: feature == Feature::Camo,
                shield: feature == Feature::Shield,
                screen: false,
                sprites: false,
                flares: false,
            };
            if feature == Feature::Prt {
                eprintln!("NOTE {name} {model}: {} PRT coefficient vertices for {} vertices", frame.preview.gen3.prt.as_ref().map_or(0, |prt| prt.vertices.len()), frame.preview.vertices.len());
            }
            if feature == Feature::Shield {
                eprintln!("NOTE {name} {model}: shield read {}, shows {}", frame.preview.reach.shield.is_some(), super::super::object_shield::shows_reach_shield(frame));
            }
            let (with, stats, extra) = match ours(&source, gpu, frame, switches, false) {
                Ok(drawn) => drawn,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            // PRT is the scene's (`frame.prt`), not a switch: off is the
            // frame without it.
            let mut plain = frame.clone();
            plain.prt = false;
            let Ok((without, _, _)) = ours(&source, gpu, &plain, ObjectFeatureSwitches::default(), false) else { continue };
            let (golden_on, golden_off) = (golden_pixels(&name, &shot, &on, &with), golden_pixels(&name, &shot, &off, &without));
            let (gl_on, gl_off) = (&golden_on, &golden_off);
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            // Full camo over the preview's flat background shows that
            // background from any camera: its pictures are compared over the
            // object's outline too (`gl_off`'s drawn pixels), and the camera
            // is proven on the object without it (this frame's camo off
            // against the GL camo off; turned, that must fail).
            let camo = feature == Feature::Camo;
            let drawn = drawn_match_over(gl_on, &with, camo.then_some(gl_off.as_slice()), background);
            let turned_drawn = if camo {
                let Ok((turned, _, _)) = ours(&source, gpu, frame, ObjectFeatureSwitches::default(), true) else { continue };
                let off_drawn = drawn_match(gl_off, &without, background);
                eprintln!("NOTE {name} {model}: without camo {:.2}% of drawn pixels match the GL picture without it", 100.0 * off_drawn);
                if off_drawn < DRAWN_MATCH {
                    failures.push(format!("{model}: without camo {:.2}% of drawn pixels match, under {:.0}%", 100.0 * off_drawn, 100.0 * DRAWN_MATCH));
                }
                drawn_match(gl_off, &turned, background)
            } else {
                let Ok((turned, _, _)) = ours(&source, gpu, frame, switches, true) else { continue };
                drawn_match(gl_on, &turned, background)
            };
            let (changed, off_matched) = feature_match(gl_on, gl_off, &without);
            let (_, on_matched) = feature_match(gl_on, gl_off, &with);
            eprintln!(
                "NOTE {name} {model}: {} draws, {} failed, errors {:?}; {extra} feature instances drawn; drawn match {:.2}%; feature pixels {changed}: on matches {on_matched}, off matches {off_matched}; turned {:.2}%",
                stats.draws,
                stats.pipelines_failed,
                stats.errors,
                100.0 * drawn,
                100.0 * turned_drawn
            );
            if stats.draws == 0 || stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} draws, {} pipelines failed: {:?}", stats.draws, stats.pipelines_failed, stats.errors));
            }
            // Every pass of a mesh with the PRT stream names its layout: a
            // pass skipped for another would leave its part undrawn.
            if stats.layout_mismatches > 0 {
                failures.push(format!("{model}: {} draws skipped for a layout other than their mesh's", stats.layout_mismatches));
            }
            if changed < FEATURE_PIXELS {
                eprintln!("NOTE {name} {model}: the GL preview's feature changes only {changed} pixels: not shown by this object");
                continue;
            }
            shown_anywhere = true;
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * turned_drawn));
            }
            if off_matched * 2 >= changed {
                failures.push(format!("{model}: with the feature off {off_matched} of the {changed} pixels it changes still match: the gate cannot see it"));
            }
        }
        if !shown_anywhere {
            failures.push(format!("no kit object shows {feature:?} in the GL preview: the gate checks nothing"));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn reach_object_shadow_matches_the_gl_preview() {
        gate(Feature::Shadow);
    }

    #[test]
    fn reach_object_lights_match_the_gl_preview() {
        gate(Feature::Lights);
    }

    #[test]
    fn reach_object_bloom_matches_the_gl_preview() {
        gate(Feature::Bloom);
    }

    /// PRT (S2-RE): the GL preview with its PRT on (`no_prt` off, the
    /// panel's default) against this frame built from the same frame, whose
    /// ambient-PRT parts draw `static_prt_ambient` over the coefficient
    /// stream. Both kit objects bake `PRT Ambient` meshes (the gate prints
    /// how many parts draw it). Controls: the camera turned, and the scene
    /// built with `frame.prt` off.
    #[test]
    fn reach_object_prt_matches_the_gl_preview() {
        gate(Feature::Prt);
    }

    /// The shield impact at half damage (S2-RE; the spartans' shield; the
    /// warthog has none and is reported as not showing it). Controls: the
    /// camera turned, and the shield's stage left out.
    #[test]
    fn reach_object_shield_matches_the_gl_preview() {
        gate(Feature::Shield);
    }

    /// Full camo (`ShotOptions::camo`, `globals`' curves at 1): the camo
    /// passes over the lit object, reading the background behind it. On the
    /// preview's flat background the camo shows only that background, from
    /// any camera: the match runs over the object's outline as well, and the
    /// camera control runs on the object without camo (see `gate`).
    #[test]
    fn reach_object_camo_matches_the_gl_preview() {
        gate(Feature::Camo);
    }

    /// Objects whose area screen effects change the picture at rest, each
    /// with the point its effect sits at (the camera orbits it) and the eye's
    /// distance from it in world units: the m45 corvette's holo globe (its
    /// effect adds noise:
    /// `kit_objects::a_reach_object_whose_screen_effect_adds_noise_reads_the_composite_noise_map`).
    /// Its `area_screen_effect` reaches 2.2 units (`maximum distance`; its
    /// time and angle falloffs are constant 1, its distance falloff runs
    /// over the distance over that), from the scenery's `globe_center`
    /// marker (node `b_holo_globe`, both at the model's origin). At the
    /// preview's own framing (radius 4.18, the eye some ten units out) the
    /// effect reached no camera: the switch round's GL picture changed 0
    /// pixels with it. One unit out it does `[F3-H4RE]`.
    const SCREEN_OBJECTS: [(&str, &str, [f32; 3], f32); 1] =
        [("objects\\levels\\solo\\m45\\m45_corvette_holo_globe\\m45_corvette_holo_globe", "scenery", [0.0; 3], 1.0)];

    /// The moment both sides show. The globe's one screen effect has a delay
    /// of 0 and a lifetime of 1.1 s, and Reach's `is_visible` (the 360's
    /// 0x83033AB0, `Gen3ScreenDefinition::active`'s `strict_delay`) waits
    /// past a delay of 0 too: at its birth (time 0, where the switch rounds
    /// shot it) the effect is not yet on, in the game as in both previews,
    /// so the GL picture changed 0 pixels. Under a 60th of a second its
    /// noise frame stays 1 on our side (`object_screen::noise_frame_at`),
    /// the GL renderer's first composite, which the effects-on shot is.
    const SCREEN_TIME: f32 = 0.01;

    /// The area screen effects (S2-RE, [`ObjectScreen`]): the GL preview with
    /// the object's screen effects against this frame's screen composite
    /// (settings sampled per frame, the noise at the GL preview's first
    /// composite). The GL shot with the effects is shot first, so its noise
    /// is its renderer's first composite. Controls: the camera turned, and
    /// the fixed composite (the effects left out) on our side.
    #[test]
    fn reach_object_screen_effects_match_the_gl_preview() {
        let name = "reach_object_screen_effects_match_the_gl_preview";
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("{name}: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(name) else {
            return;
        };
        let mut failures = Vec::new();
        let mut gated = 0usize;
        for (model, kind, focus, eye) in SCREEN_OBJECTS {
            use crate::app::model_preview::common::camera::{PERSPECTIVE_FOV_Y, preview_center_radius};
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut on = ShotOptions::new(GameId::HaloReach);
            on.no_prt = true;
            on.time = SCREEN_TIME;
            on.dropped = vec!["reach.lights".to_owned(), "reach.cheap_lights".to_owned(), PARTICLES.to_owned()];
            // The eye `eye` units from `focus` (the shot's scale divides the
            // fit's eye distance, as the Halo 4 particle gate frames).
            let probe = shot_frame(&source, &shot, &on);
            let (_, radius) = preview_center_radius(&probe.frame.preview);
            let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
            on.scale = Some(fit / eye);
            on.focus = Some(focus);
            eprintln!("NOTE {name} {model}: the eye {eye} units from {focus:?} (scale {:.3})", fit / eye);
            let mut off = on.clone();
            off.dropped.push(GEN3_SCREEN_EFFECTS.to_owned());
            let loaded = shot_frame(&source, &shot, &on);
            let frame = &loaded.frame;
            let noise = frame.preview.gen3.screen_effects.iter().any(|effect| effect.adds_noise());
            eprintln!(
                "NOTE {name} {model}: {} screen effects (noise {noise}), noise map {}",
                frame.preview.gen3.screen_effects.len(),
                frame.preview.reach.screen_noise.is_some()
            );
            let switches = ObjectFeatureSwitches { screen: true, ..ObjectFeatureSwitches::default() };
            let (with, stats, extra) = match ours(&source, gpu, frame, switches, false) {
                Ok(drawn) => drawn,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            let Ok((without, _, _)) = ours(&source, gpu, frame, ObjectFeatureSwitches::default(), false) else { continue };
            let (golden_on, golden_off) = (golden_pixels(name, &shot, &on, &with), golden_pixels(name, &shot, &off, &without));
            let (gl_on, gl_off) = (&golden_on, &golden_off);
            let Ok((turned, _, _)) = ours(&source, gpu, frame, switches, true) else { continue };
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let drawn = drawn_match(gl_on, &with, background);
            let turned_drawn = drawn_match(gl_on, &turned, background);
            let (changed, off_matched) = feature_match(gl_on, gl_off, &without);
            let (_, on_matched) = feature_match(gl_on, gl_off, &with);
            eprintln!(
                "NOTE {name} {model}: {extra} feature instances; {} draws, {} failed, errors {:?}; drawn match {:.2}%; screen pixels {changed}: on matches {on_matched}, off matches {off_matched}; turned {:.2}%",
                stats.draws,
                stats.pipelines_failed,
                stats.errors,
                100.0 * drawn,
                100.0 * turned_drawn
            );
            if stats.draws == 0 || stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} draws, {} pipelines failed: {:?}", stats.draws, stats.pipelines_failed, stats.errors));
            }
            if changed < FEATURE_PIXELS {
                eprintln!("NOTE {name} {model}: the GL preview's screen effects change only {changed} pixels: not shown by this object");
                continue;
            }
            gated += 1;
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * turned_drawn));
            }
            if off_matched * 2 >= changed {
                failures.push(format!("{model}: with the fixed composite {off_matched} of the {changed} pixels the effects change still match: the gate cannot see them"));
            }
        }
        if gated == 0 {
            failures.push("no kit object's screen effects show in the GL preview: the gate checks nothing".to_owned());
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// Effect scenery whose systems may draw at [`PARTICLE_TIME`]; each one
    /// whose GL picture the particles change by at least
    /// [`FEATURE_PIXELS`] is gated, the rest reported.
    const PARTICLE_OBJECTS: [&str; 4] = [
        "levels\\dlc\\cex_ff_halo\\fx\\ca_ff_mist",
        "levels\\dlc\\cex_hangemhigh\\fx\\ca_heh_sand",
        "levels\\dlc\\cex_ff_halo\\fx\\blueflame",
        "levels\\dlc\\cex_hangemhigh\\fx\\ca_heh_sand_falling",
    ];
    /// The moment both sides show.
    const PARTICLE_TIME: f32 = 2.0;
    /// How far the eye stands from the focus (`next::effects::gate`'s: inside
    /// every unset LOD's band; a null model's fit puts the eye inside the
    /// emitter).
    const PARTICLE_EYE_DISTANCE: f32 = 8.0;

    /// The object's particle systems ([`ObjectParticles`]) against the GL
    /// preview's sprites, the object as the effects gate frames it (zoomed
    /// out to [`PARTICLE_EYE_DISTANCE`] from two units up). Controls: the
    /// camera turned 0.3 rad must fail; the particles off must match the GL
    /// particles-on picture on under half of the pixels they change there.
    #[test]
    fn reach_object_particles_match_the_gl_preview() {
        use crate::app::model_preview::common::camera::{PERSPECTIVE_FOV_Y, preview_center_radius};
        let name = "reach_object_particles_match_the_gl_preview";
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("{name}: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(name) else {
            return;
        };
        let mut failures = Vec::new();
        let mut gated = 0usize;
        for model in PARTICLE_OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("effect_scenery".to_owned()) };
            let mut on = ShotOptions::new(GameId::HaloReach);
            on.no_prt = true;
            on.time = PARTICLE_TIME;
            let probe = shot_frame(&source, &shot, &on);
            if probe.frame.preview.particles.is_empty() {
                eprintln!("NOTE {name} {model}: the object preview read no particle systems");
                continue;
            }
            let (_, radius) = preview_center_radius(&probe.frame.preview);
            let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
            on.scale = Some(fit / PARTICLE_EYE_DISTANCE);
            on.focus = Some([0.0, 0.0, 2.0]);
            let mut off = on.clone();
            off.dropped.push(PARTICLES.to_owned());
            let loaded = shot_frame(&source, &shot, &on);
            let frame = &loaded.frame;
            let switches = ObjectFeatureSwitches { particles: true, ..ObjectFeatureSwitches::default() };
            let (with, stats, extra) = match ours(&source, gpu, frame, switches, false) {
                Ok(drawn) => drawn,
                Err(why) => {
                    eprintln!("NOTE {name} {model}: the scene did not build: {why}");
                    continue;
                }
            };
            let Ok((without, _, _)) = ours(&source, gpu, frame, ObjectFeatureSwitches::default(), false) else { continue };
            let (golden_on, golden_off) = (golden_pixels(name, &shot, &on, &with), golden_pixels(name, &shot, &off, &without));
            let (gl_on, gl_off) = (&golden_on, &golden_off);
            let Ok((turned, _, _)) = ours(&source, gpu, frame, switches, true) else { continue };
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let drawn = drawn_match(gl_on, &with, background);
            let turned_drawn = drawn_match(gl_on, &turned, background);
            let (changed, off_matched) = feature_match(gl_on, gl_off, &without);
            let (_, on_matched) = feature_match(gl_on, gl_off, &with);
            eprintln!(
                "NOTE {name} {model}: {} systems, {extra} particle instances drawn; {} draws, {} failed, errors {:?}; drawn match {:.2}%; particle pixels {changed}: on matches {on_matched}, off matches {off_matched}; turned {:.2}%",
                frame.preview.particles.len(),
                stats.draws,
                stats.pipelines_failed,
                stats.errors,
                100.0 * drawn,
                100.0 * turned_drawn
            );
            if changed < FEATURE_PIXELS || extra == 0 {
                eprintln!("NOTE {name} {model}: not gated (the GL particles change {changed} pixels, {extra} instances here)");
                continue;
            }
            gated += 1;
            if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
            }
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * turned_drawn));
            }
            if off_matched * 2 >= changed {
                failures.push(format!("{model}: with the particles off {off_matched} of the {changed} pixels they change still match: the gate cannot see them"));
            }
        }
        if gated == 0 {
            failures.push("no kit object's particles show in the GL preview: the gate checks nothing".to_owned());
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
