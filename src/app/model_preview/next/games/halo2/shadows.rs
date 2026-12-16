//! Halo 2's object shadows in a lightmapped level ("lightmap shadows",
//! `render_scene` step 7, between the pre-light decals and
//! self-illumination). Package G-H2b; the engine side is
//! `blam_sim::render::render_lightmap_shadows_halo2` (who casts, the fade,
//! the fake light and its constants, read in MCC `halo2_tag_test.exe`).
//!
//! Per caster the view draws, four stages (`render_lightmap_shadow_object`
//! M `0x6BA7F0`):
//!
//! 1. **`h2 shadow generate`** (render layer 10, `render_layer_begin` M
//!    `0x6C5790`: target 10 cleared to `0xFFFFFFFF`): the caster's parts
//!    whose shader template has a `shadow generate` pass (`shadow_generate`
//!    implementation 0: `return float4(0,0,0,1)`), through a port of the
//!    kit's `shadow_buffer_generation_lightmap` vertex shader
//!    ([`generate_source`]: `D = c31 − P`, `(D·c33, D·c34, −D·c40 + c40.w)
//!    / D·c35`, then `x·2 − 1`, `1 − y·2`, `max(z, 0)`), no depth, nothing
//!    culled. The map is [`HALO2_SHADOW_TARGET_SIDE`]² (`Q/4` at the top
//!    quality), not a fraction of the view.
//! 2. **`h2 shadow blur`** ×2 (`rasterizer_shadow_target_blur` M
//!    `0x938EE0` → `rasterizer_blur_target(2, 1, 0.5, 10, 11, −1, 10, …)`):
//!    the kit's 4-tap blur blob (H2-X's `BloomBlur4`, the bloom's own)
//!    from target 10 into 11 at step 1, then 11 into 10 at step 1.5.
//! 3. **`h2 shadow apply`** (render layer 11, `shadow_apply_combined`
//!    implementation 4 `lightmap_non_self_shadowing`): the receivers (the
//!    structure and the other objects in the shadow's box whose shader
//!    template has a `shadow apply` pass), through a port of
//!    `shadow_buffer_application_lightmap` ([`apply_vertex_source`]: `oT0 =
//!    (D·c33, D·c34, −D·c40 + c40.w, D·c35)`, `oT1 = (P·c44, P·c45)`, `oD0 =
//!    N·c41`) and of `shaders_shader_passes_shadow_shadow_apply_combined_4.
//!    psh` ([`APPLY_PIXEL`]): the map inside a half-texel margin of the
//!    256² buffer (white outside), `t0 = D0·t0 + (1 − D0)`, `a = fade ×
//!    darkening`, `r = a·t0 + (1 − a)`, then the near-fade mask `r =
//!    (1 − t1)·r + t1`; blended `multiply` (DESTCOLOR, ZERO), colour only,
//!    depth `default opaque` (EQUAL, not written), cull none, as the pass
//!    states. Its vertex text goes through the level passes' own prelude
//!    (`skinned_pose`, `clip_position`), so its depths are the lightmap
//!    pass's to the bit.
//!
//! The kit's own apply shader is not translated: it samples inside a
//! branch on the interpolated coordinate, which wgpu's uniformity rule
//! refuses; [`APPLY_PIXEL`] samples first and selects, which gives the same
//! value. `oD0` is not saturated: MCC draws through DX11, whose `COLOR0`
//! output is not clamped; the target's UNORM clamp before the blend is
//! kept by the final clamp.
//!
//! Who casts, per view ([`caster_candidates`], [`H2ShadowShared::
//! frame_alphas`]): a placed caster (`halo2_casts_at_rest`) the view's
//! visibility collects (`visibility_collection_collect_objects_and_lights`
//! M `0x579930`: an object in a cluster the portal walk reaches whose
//! bounding sphere passes that cluster's volumes, `visibility_collection_
//! test_sphere` M `0x57D4D0`; here, its instance in the walk's visible
//! set, else the view's frustum on its sphere), its fade at the camera's
//! distance × the view's field-of-view scale (horizontal field of view
//! over [`DEFAULT_HORIZONTAL_FIELD_OF_VIEW`], Ares'
//! `observer_result.field_of_view_scale` `[inferred: Halo 2's default
//! field of view]`; `render_object_compute_fade` M `0x6BFB90`: 1 to the
//! model's cutoff, linearly down over 7 radii, cut below 0.095), run
//! through the view's tracker (`Halo2ShadowTracker`: four kept, the rest
//! faded out over about 20 frames on the view's clock; a still settles),
//! × the fade again × its record's shadow opacity, above 0.09
//! (`render_lightmap_shadow_object` M `0x6BA7F0` recomputes the fade and
//! multiplies by the tracker's strength). No distance or size cutoff of
//! its own: the distance fade is linear to its 0.095 cut; leaving the
//! view drops a caster at once, joining it starts at its fade. Not ported: creatures' blob shadows, a
//! caster's children growing its bounds, the volume's on-screen test (the
//! sphere's stands for it), self-shadowing (implementation 3).

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use blam_sim::render::render_lightmap_shadows_halo2::{
    HALO2_SHADOW_DARKENING, HALO2_SHADOW_TARGET_SIDE, Halo2LightmapShadow, Halo2ShadowCandidate, Halo2ShadowCasting, Halo2ShadowTracker, halo2_lightmap_shadow_alpha, halo2_shadow_blur_kernel, halo2_shadow_fade, halo2_shadow_projected_size, halo2_shadow_tracker_frames,
};

use super::level::{bone_rows, h2_level_layout};
use super::materials::{H2_TARGET_FORMAT, write_member};
use super::screen::{H2_SCREEN, H2ScreenMaterial, LINEAR_CLAMP, ScreenVertex, screen_stage, screen_state};
use super::shaders::{DEPTH_BIAS_MEMBER, H2Stages, PIN_FAR_MEMBER, link};
use blam_render::render_methods::render_method_submit_dx9::PASS_GLSL_VERSION;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render::HEADER_BYTES;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;
use blam_shade::dxbc::{Library, Role};

/// Target 10 (`target_shadow`) and 11 (`shadow_scratch1`) as frame targets
/// 10 and 11 (after the water's 8 and the patchy fog's 9).
pub const SHADOW_INDEX: usize = 10;
pub const SHADOW_TARGET: TargetRef = TargetRef::Frame(SHADOW_INDEX as u32);
pub const SHADOW_SCRATCH_TARGET: TargetRef = TargetRef::Frame(SHADOW_INDEX as u32 + 1);

/// The stages' entries.
pub const SHADOW_GENERATE: EntryName = EntryName("h2 shadow generate");
pub const SHADOW_APPLY: EntryName = EntryName("h2 shadow apply");
pub const SHADOW_BLUR: [EntryName; 2] = [EntryName("h2 shadow blur 1"), EntryName("h2 shadow blur 2")];
/// The stages' names.
pub const GENERATE_STAGE: &str = "h2 shadow generate";
pub const BLUR_STAGE: &str = "h2 shadow blur";
pub const APPLY_STAGE: &str = "h2 shadow apply";

/// A caster's own parts (drawn only by its generate stage) and the
/// receivers (drawn only by the apply stage): rig tags, which the frame's
/// cull never keeps.
pub const SHADOW_MIRROR: DrawableTags = DrawableTags::SHADOW_CASTER;
pub const SHADOW_RECEIVER: DrawableTags = DrawableTags::SHADOW_VOLUME;

/// The horizontal field of view the LOD distance is scaled against
/// (`field_of_view_scale = horizontal fov / default`, Ares `observer.cpp`
/// 2380) `[inferred: 70°, the units' default camera field of view]`.
pub const DEFAULT_HORIZONTAL_FIELD_OF_VIEW: f32 = 70.0 * std::f32::consts::PI / 180.0;

/// The instance records the renderer's WGSL stages read (`stages/executor.rs`).
const RECORDS_WGSL: &str = r"
struct Record {
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
    fade: vec4<f32>,
    ids: vec4<u32>,
};
@group(3) @binding(0) var<storage, read> records: array<Record>;

fn place(r: Record, p: vec3<f32>) -> vec3<f32> {
    let q = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(r.row0, q), dot(r.row1, q), dot(r.row2, q));
}
";

/// Rows past the header of the generate block: c31, c33, c34, c35, c40.
const GENERATE_ROWS: usize = 5;

/// The generate pass (module doc, step 1): the kit's
/// `shadow_buffer_generation_lightmap` (both classifications place the
/// vertex in the world first: here the instance record) and
/// `shadow_generate_0.psh`.
pub fn generate_source() -> String {
    let position = blam_shade::hlsl::wgpu_layout::attribute_location("POSITION0").unwrap_or(0);
    format!(
        "struct Draw {{\n    view_proj: mat4x4<f32>,\n    eye: vec4<f32>,\n    params: vec4<f32>,\n    shadow: array<vec4<f32>, {GENERATE_ROWS}>,\n}};\n\
@group(0) @binding(0) var<uniform> draw: Draw;\n\
{RECORDS_WGSL}\n\
@vertex\nfn vs_shadow_generate(@location({position}) position: vec3<f32>, @builtin(instance_index) i: u32) -> @builtin(position) vec4<f32> {{\n\
    let p = place(records[i], position);\n\
    let c31 = draw.shadow[0];\n    let c33 = draw.shadow[1];\n    let c34 = draw.shadow[2];\n    let c35 = draw.shadow[3];\n    let c40 = draw.shadow[4];\n\
    let r4 = c31.xyz - p * c31.w;\n\
    var o = vec4<f32>(dot(r4, c33.xyz) + c33.w, dot(r4, c34.xyz) + c34.w, dot(-r4, c40.xyz) + c40.w, dot(r4, c35.xyz) * c31.w + (1.0 - c31.w));\n\
    o = o * (1.0 / o.w);\n\
    return vec4<f32>(o.x * 2.0 - 1.0, o.y * -2.0 + 1.0, max(o.z, 0.0), 1.0);\n}}\n\
@fragment\nfn fs_shadow_generate() -> @location(0) vec4<f32> {{\n    return vec4<f32>(0.0, 0.0, 0.0, 1.0);\n}}\n"
    )
}

/// The apply pass's vertex text (module doc, step 3) on the level passes'
/// prelude: `u_shadow` holds c31, c33, c34, c35, c40, c41, c44, c45.
pub fn apply_vertex_source() -> String {
    let mut text = blam_render::render::render_mesh::model_vertex_prelude(PASS_GLSL_VERSION);
    text.push_str("invariant gl_Position;\n");
    for name in ["v_color0", "v_color1", "v_tc0", "v_tc1", "v_tc2", "v_tc3", "v_tc4", "v_tc5", "v_tc6", "v_tc7"] {
        let _ = writeln!(text, "out vec4 {name};");
    }
    text.push_str(
        "out float v_fog;
uniform vec4 u_shadow[8];
void main() {
    vec3 position;
    vec3 normal_in;
    vec3 tangent;
    vec3 binormal;
    skinned_pose(position, normal_in, tangent, binormal);
    gl_Position = clip_position(position);
    vec4 c31 = u_shadow[0];
    vec3 r4 = c31.xyz - position * c31.w;
    float w = dot(r4, u_shadow[3].xyz) * c31.w + (1.0 - c31.w);
    v_tc0 = vec4(dot(r4, u_shadow[1].xyz) + u_shadow[1].w, dot(r4, u_shadow[2].xyz) + u_shadow[2].w, dot(-r4, u_shadow[4].xyz) + u_shadow[4].w, w);
    v_tc1 = vec4(dot(position, u_shadow[6].xyz) + u_shadow[6].w, dot(position, u_shadow[7].xyz) + u_shadow[7].w, 1.0, 1.0);
    v_color0 = vec4(vec3(dot(normal_in, u_shadow[5].xyz) + u_shadow[5].w), 1.0);
    v_color1 = vec4(1.0);
    v_tc2 = vec4(1.0);
    v_tc3 = v_tc2;
    v_tc4 = v_tc2;
    v_tc5 = v_tc2;
    v_tc6 = v_tc2;
    v_tc7 = v_tc2;
    v_fog = 1.0;
}
",
    );
    text
}

/// `shadow_apply_combined_4.psh` (module doc): `s0` the blurred map
/// (`GLOBAL target shadow`, extern 8), `s1` the `near_fade_mask`
/// (`rasterizer\linear_corner_fade`), `c1.a` `LIGHT shadow fade` (the
/// caster's alpha, `BlendFactor__1`), `c2.a` `GLOBAL lightmap shadow
/// darkening`. The margin is the shader's `1/512`.
pub const APPLY_PIXEL: &str = "#version 330
in vec4 v_color0;
in vec4 v_tc0;
in vec4 v_tc1;
out vec4 out_color;
uniform vec4 c1;
uniform vec4 c2;
uniform sampler2D s0;
uniform sampler2D s1;
vec4 pixel_main() {
    vec2 t = v_tc0.xy / v_tc0.w;
    vec4 sampled = texture(s0, t);
    bool inside = t.x >= 0.001953125 && t.x <= 0.998046875 && t.y >= 0.001953125 && t.y <= 0.998046875;
    vec4 tex0 = inside ? sampled : vec4(1.0);
    vec4 tex1 = texture(s1, v_tc1.xy / v_tc1.w);
    float a = c1.w * c2.w;
    tex0 = v_color0 * tex0 + (1.0 - v_color0);
    vec3 rgb = a * tex0.rgb + (1.0 - a);
    rgb = (1.0 - tex1.rgb) * rgb + tex1.rgb;
    return clamp(vec4(rgb, 1.0), 0.0, 1.0);
}
void main() { out_color = pixel_main(); }
";

/// One placed caster.
#[derive(Debug, Clone)]
pub struct H2ShadowCaster {
    /// Its `Level::objects` index and its drawn instance.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub object: usize,
    pub instance: u32,
    pub light: Halo2LightmapShadow,
    pub casting: Halo2ShadowCasting,
    /// Its bounding radius and its record's shadow opacity.
    pub radius: f32,
    pub opacity: f32,
    /// Its parts' instance (the generate stage's only draw) and its
    /// receivers' instances.
    pub mirror: u32,
    pub receivers: Vec<u32>,
}

/// The casters, set once the scene is built, and this view's alphas.
#[derive(Default)]
pub struct H2ShadowShared {
    casters: OnceLock<Vec<H2ShadowCaster>>,
    /// Each mirror's and receiver's caster.
    by_instance: OnceLock<HashMap<u32, usize>>,
    alphas: Mutex<Vec<f32>>,
    /// The view's tracker and clock.
    tracking: Mutex<H2ShadowTracking>,
}

/// The view's tracker (`render_shadow_tracker_*`, one per window: the
/// collect picks `unk_12347F8 + 1156·window`), the level clock it last
/// stepped at, this frame's moment, and the walk's visible instances.
#[derive(Default)]
struct H2ShadowTracking {
    tracker: Halo2ShadowTracker,
    stepped_at: Option<f32>,
    time: f32,
    dt: f32,
    visible: Option<HashSet<u32>>,
}

impl H2ShadowShared {
    /// The casters placed (once).
    pub fn set(&self, casters: Vec<H2ShadowCaster>) {
        let mut by_instance = HashMap::new();
        for (k, caster) in casters.iter().enumerate() {
            by_instance.insert(caster.mirror, k);
            for &receiver in &caster.receivers {
                by_instance.insert(receiver, k);
            }
        }
        let _ = self.by_instance.set(by_instance);
        let _ = self.casters.set(casters);
    }

    pub fn casters(&self) -> &[H2ShadowCaster] {
        self.casters.get().map(Vec::as_slice).unwrap_or_default()
    }

    fn caster_of(&self, instance: u32) -> Option<(usize, &H2ShadowCaster)> {
        let k = *self.by_instance.get()?.get(&instance)?;
        Some((k, self.casters().get(k)?))
    }

    /// This view's alphas, by caster.
    pub fn set_alphas(&self, alphas: &[f32]) {
        alphas.clone_into(&mut self.alphas.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// This frame's moment on the view's clock (`debug_frame::
    /// advance_level`): `dt` 0 is a still.
    pub fn set_moment(&self, time: f32, dt: f32) {
        let mut tracking = self.tracking.lock().unwrap_or_else(PoisonError::into_inner);
        tracking.time = time;
        tracking.dt = dt;
    }

    /// The instances the view's walk keeps (`debug_frame::visible_level`);
    /// `None` leaves the frustum to choose.
    pub fn set_visible(&self, visible: Option<HashSet<u32>>) {
        self.tracking.lock().unwrap_or_else(PoisonError::into_inner).visible = visible;
    }

    /// This frame's alphas, by caster: the collect, then the view's
    /// tracker, updated and limited once per tracker frame crossed since
    /// it last stepped (a still, `dt` 0, settles), then the opacity and
    /// the 0.09 cut.
    pub fn frame_alphas(&self, view: &View) -> Vec<f32> {
        let casters = self.casters();
        let mut tracking = self.tracking.lock().unwrap_or_else(PoisonError::into_inner);
        let collected = caster_candidates(casters, view, tracking.visible.as_ref());
        let (time, dt) = (tracking.time, tracking.dt);
        if dt <= 0.0 {
            tracking.tracker.settle(&collected);
        } else {
            let frames = tracking.stepped_at.map_or(1, |at| halo2_shadow_tracker_frames(at, time));
            tracking.tracker.update(&collected);
            for _ in 0..frames {
                tracking.tracker.limit();
            }
        }
        tracking.stepped_at = Some(time);
        tracked_alphas(casters, &collected, &tracking.tracker)
    }

    /// Whether a shadow is mid-fade (the view keeps drawing).
    #[cfg(test)]
    pub fn fading(&self) -> bool {
        self.tracking.lock().unwrap_or_else(PoisonError::into_inner).tracker.fading()
    }

    pub fn alpha(&self, caster: usize) -> f32 {
        self.alphas.lock().unwrap_or_else(PoisonError::into_inner).get(caster).copied().unwrap_or(0.0)
    }
}

/// The view's field-of-view scale (module doc).
pub fn field_of_view_scale(view: &View) -> f32 {
    let p = view.projection[0][0];
    if p > 0.0 { 2.0 * (1.0 / p).atan() / DEFAULT_HORIZONTAL_FIELD_OF_VIEW } else { 1.0 }
}

/// The view's collect (`render_lightmap_shadows_collect` M `0x6B8BA0`):
/// each caster the view sees (its instance in `visible` when given, else
/// its sphere in the frustum) whose shadow fade is above 0, keyed by its
/// caster index, its alpha the fade and its size the tracker's key.
pub fn caster_candidates(casters: &[H2ShadowCaster], view: &View, visible: Option<&HashSet<u32>>) -> Vec<Halo2ShadowCandidate> {
    let planes = view.frustum();
    let scale = field_of_view_scale(view);
    let mut out = Vec::new();
    for (k, caster) in casters.iter().enumerate() {
        let c = caster.light.center;
        let seen = match visible {
            Some(visible) => visible.contains(&caster.instance),
            None => !planes.iter().any(|p| p[0] * c[0] + p[1] * c[1] + p[2] * c[2] - p[3] > caster.radius),
        };
        if !seen {
            continue;
        }
        let d: [f32; 3] = std::array::from_fn(|i| c[i] - view.position[i]);
        let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let fade = halo2_shadow_fade(&caster.casting, caster.radius, distance * scale);
        if fade <= 0.0 {
            continue;
        }
        // The tracker's key (`sub_6A92D0`): the size over the view depth.
        let size = halo2_shadow_projected_size(caster.radius, d[0] * view.forward[0] + d[1] * view.forward[1] + d[2] * view.forward[2]);
        out.push(Halo2ShadowCandidate { key: k, alpha: fade, size });
    }
    out
}

/// Each caster's drawn alpha (`render_lightmap_shadow_object` M
/// `0x6BA7F0`): its fade this frame (`collected`) × the tracker's strength
/// × its record's opacity, 0 at or below the 0.09 cut. The fade counts
/// twice for a caster that joined faded (its strength starts at its fade),
/// as in the game.
pub fn tracked_alphas(casters: &[H2ShadowCaster], collected: &[Halo2ShadowCandidate], tracker: &Halo2ShadowTracker) -> Vec<f32> {
    let mut out = vec![0.0; casters.len()];
    for (k, strength) in tracker.strengths() {
        let (Some(caster), Some(fade)) = (casters.get(k), collected.iter().find(|c| c.key == k).map(|c| c.alpha)) else { continue };
        out[k] = halo2_lightmap_shadow_alpha(fade * strength, caster.opacity).unwrap_or(0.0);
    }
    out
}

/// Each caster's settled alpha from `view` (a still; module doc; 0 casts
/// nothing).
#[cfg(test)]
pub fn caster_alphas(casters: &[H2ShadowCaster], view: &View) -> Vec<f32> {
    let mut tracker = Halo2ShadowTracker::default();
    let collected = caster_candidates(casters, view, None);
    tracker.settle(&collected);
    tracked_alphas(casters, &collected, &tracker)
}

/// The generate pass's state: no blend, depth off, every channel written,
/// nothing culled.
pub fn generate_state() -> PassState {
    PassState {
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    }
}

/// The apply pass's state (`shadow_apply_combined` implementation 4):
/// `multiply` (DESTCOLOR, ZERO), colour only, `default opaque` (EQUAL, not
/// written), cull none.
pub fn apply_state() -> PassState {
    let multiply = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Dst, dst_factor: wgpu::BlendFactor::Zero, operation: wgpu::BlendOperation::Add };
    let rgb = (wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE).bits() as u8;
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: multiply, alpha: multiply })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Equal),
        cull: CullKey::NONE,
        write_mask: [rgb, 0, 0, 0],
        ..PassState::default()
    }
}

/// The generate pass for every caster's parts (one material; each draw
/// reads its caster's constants).
pub struct H2ShadowGenerateMaterial {
    vertex: ShaderStage,
    fragment: ShaderStage,
    pass_ref: PassRef,
    shared: Arc<H2ShadowShared>,
}

impl H2ShadowGenerateMaterial {
    pub fn new(shared: Arc<H2ShadowShared>) -> Self {
        let source: Arc<str> = Arc::from(generate_source());
        let vertex = ShaderStage { label: "h2 shadow generate", source: StageSource::Wgsl(Arc::clone(&source)), entry: "vs_shadow_generate".to_owned() };
        let fragment = ShaderStage { label: "h2 shadow generate", source: StageSource::Wgsl(source), entry: "fs_shadow_generate".to_owned() };
        let pass_ref = PassRef { vertex: vertex.id(), fragment: Some(fragment.id()), layout: h2_level_layout().id(), interface: None, state: generate_state() };
        Self { vertex, fragment, pass_ref, shared }
    }

    /// The rows past the header for a draw of `instance`.
    pub fn rows_for(&self, instance: u32) -> Vec<u8> {
        let Some((_, caster)) = self.shared.caster_of(instance) else { return vec![0; GENERATE_ROWS * 16] };
        let c = caster.light.constants();
        [c.c31, c.c33, c.c34, c.c35, c.c40].iter().flatten().flat_map(|v| v.to_le_bytes()).collect()
    }
}

impl MaterialPasses for H2ShadowGenerateMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == SHADOW_GENERATE).then(|| self.pass_ref.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry == SHADOW_GENERATE { self.rows_for(draw.instance) } else { Vec::new() }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The apply pass over every receiver (one material; each draw reads its
/// placement and its caster's constants and alpha).
pub struct H2ShadowApplyMaterial {
    stages: H2Stages,
    pass_ref: PassRef,
    textures: Vec<MaterialTexture>,
    shared: Arc<H2ShadowShared>,
}

impl H2ShadowApplyMaterial {
    /// With `near_fade` the `near_fade_mask` (the pass's default bitmap).
    pub fn new(near_fade: &MaterialTexture, shared: Arc<H2ShadowShared>) -> Result<Self, String> {
        let stages = link(&apply_vertex_source(), APPLY_PIXEL)?;
        let mut textures = Vec::with_capacity(stages.interface.textures.len());
        for binding in &stages.interface.textures {
            textures.push(match binding.name.as_str() {
                "s0" => MaterialTexture::frame(SHADOW_TARGET, LINEAR_CLAMP),
                "s1" => near_fade.clone(),
                other => return Err(format!("shadow apply: an unknown texture {other}")),
            });
        }
        let pass_ref = PassRef {
            vertex: stages.vertex.id(),
            fragment: Some(stages.fragment.id()),
            layout: h2_level_layout().id(),
            interface: Some(stages.interface.clone()),
            state: apply_state(),
        };
        Ok(Self { stages, pass_ref, textures, shared })
    }

    /// The block past the header for a draw at `transform` of caster
    /// `caster` (none: no shadow, alpha 0).
    pub fn block_for(&self, transform: &[f32; 12], caster: Option<(usize, &H2ShadowCaster)>) -> Vec<u8> {
        let Some(block) = self.stages.interface.block.as_ref() else { return Vec::new() };
        let bones = bone_rows(transform);
        let rows = caster.map(|(_, c)| c.light.constants().rows());
        let alpha = caster.map_or(0.0, |(k, _)| self.shared.alpha(k));
        let mut bytes = vec![0u8; (block.size as usize).saturating_sub(HEADER_BYTES)];
        for member in &block.members {
            let value: Option<Vec<f32>> = match member.name.as_str() {
                "u_animated" => Some(vec![1.0]),
                "u_bones" => Some(bones.as_flattened().to_vec()),
                "u_shadow" => rows.map(|r| r.as_flattened().to_vec()),
                "c1" => Some(vec![0.0, 0.0, 0.0, alpha]),
                "c2" => Some(vec![0.0, 0.0, 0.0, HALO2_SHADOW_DARKENING]),
                name if name == DEPTH_BIAS_MEMBER || name == PIN_FAR_MEMBER => Some(vec![0.0]),
                _ => None,
            };
            if let Some(value) = value {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }
}

impl MaterialPasses for H2ShadowApplyMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == SHADOW_APPLY).then(|| self.pass_ref.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == SHADOW_APPLY { self.textures.clone() } else { Vec::new() }
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != SHADOW_APPLY {
            return Vec::new();
        }
        // A moving instance (a turning gear) where it is this frame.
        let transform = draw.scene.placed(draw.instance).unwrap_or(blam_sim::math::bounds::IDENTITY_TRANSFORM);
        self.block_for(&transform, self.shared.caster_of(draw.instance))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.stages.vertex, &self.stages.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The two blur passes (module doc, step 2): the kit's 4-tap blob, pass 1
/// from target 10 into 11, pass 2 from 11 back into 10, each with its
/// kernel over the 256² target.
pub fn blur_materials(library: &Library) -> Result<[H2ScreenMaterial; 2], String> {
    let build = |pass: usize| -> Result<H2ScreenMaterial, String> {
        let stage = screen_stage(library, Role::BloomBlur4)?;
        let source = if pass == 0 { SHADOW_TARGET } else { SHADOW_SCRATCH_TARGET };
        let textures = stage.texture_slots.iter().map(|_| MaterialTexture::frame(source, LINEAR_CLAMP)).collect();
        let material = H2ScreenMaterial::new(stage, SHADOW_BLUR[pass], screen_state(BlendKey::NONE, wgpu::CompareFunction::Always), textures, None)?;
        let kernel = halo2_shadow_blur_kernel(pass, HALO2_SHADOW_TARGET_SIDE);
        material.set(&[("filter_kernel", kernel.as_flattened())], &ScreenVertex::default())?;
        Ok(material)
    };
    Ok([build(0)?, build(1)?])
}

/// `source`'s vertices and indices (shared) with one opaque part per
/// `(index_start, index_count)` drawn by `material`; `None` for no range.
pub fn shadow_mesh_over(source: &MeshDesc, ranges: &[(u32, u32)], material: MaterialId) -> Option<MeshDesc> {
    let parts: Vec<MeshPart> = ranges
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|&(index_start, index_count)| MeshPart { index_start, index_count, material, kind: PartKind::Opaque, sort: None })
        .collect();
    (!parts.is_empty()).then(|| MeshDesc {
        layout: source.layout.clone(),
        vertices: Arc::clone(&source.vertices),
        indices: Arc::clone(&source.indices),
        parts,
        streams: Vec::new(),
        bounds: source.bounds,
    })
}

/// Whether the world box `bounds` (placed) meets the shadow's box.
pub fn box_meets(light: &Halo2LightmapShadow, bounds: &blam_sim::math::bounds::Aabb) -> bool {
    if bounds.is_empty() {
        return false;
    }
    let corners = light.volume_corners();
    (0..3).all(|k| {
        let lo = corners.iter().map(|c| c[k]).fold(f32::INFINITY, f32::min);
        let hi = corners.iter().map(|c| c[k]).fold(f32::NEG_INFINITY, f32::max);
        hi >= bounds.min[k] && lo <= bounds.max[k]
    })
}

/// A caster's four stages for `view` (module doc).
pub fn shadow_stages(caster: &H2ShadowCaster, view: &View, blur: Option<u32>) -> Vec<StageDesc> {
    let side = HALO2_SHADOW_TARGET_SIDE;
    let map_view = View { size: [side, side], ..*view };
    let own = |view: View, instances: Vec<u32>| Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: instances.into_iter().map(|i| (i, 1.0)).collect(), objects: Vec::new() }), viewport: None }));
    let mut stages = vec![StageDesc {
        name: GENERATE_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![SHADOW_TARGET], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([1.0; 4]), depth: None, stencil: None }),
        select: Select { tags: SHADOW_MIRROR, pass: PassFilter::All },
        entry: SHADOW_GENERATE,
        order: DrawOrder::StateSorted,
        view: own(map_view, vec![caster.mirror]),
        ..StageDesc::default()
    }];
    if let Some(quad) = blur {
        for (pass, to) in [SHADOW_SCRATCH_TARGET, SHADOW_TARGET].into_iter().enumerate() {
            stages.push(StageDesc {
                name: BLUR_STAGE,
                kind: StageKind::Draw,
                targets: TargetSet { color: vec![to], depth: None, inputs: Vec::new() },
                select: Select { tags: H2_SCREEN, pass: PassFilter::All },
                entry: SHADOW_BLUR[pass],
                order: DrawOrder::StateSorted,
                view: own(map_view, vec![quad]),
                ..StageDesc::default()
            });
        }
    }
    stages.push(StageDesc {
        name: APPLY_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: SHADOW_RECEIVER, pass: PassFilter::All },
        entry: SHADOW_APPLY,
        order: DrawOrder::StateSorted,
        view: own(*view, caster.receivers.clone()),
        ..StageDesc::default()
    });
    stages
}

/// The shadow targets (10 and 11, the unused slots before them 1×1).
pub fn add_shadow_targets(frame: &mut FrameDesc) -> bool {
    while frame.targets.len() < SHADOW_INDEX {
        frame.targets.push(TargetDesc { name: "unused", format: H2_TARGET_FORMAT, size: Some([1, 1]) });
    }
    if frame.targets.len() != SHADOW_INDEX {
        return false;
    }
    let side = HALO2_SHADOW_TARGET_SIDE;
    frame.targets.push(TargetDesc { name: "shadow", format: H2_TARGET_FORMAT, size: Some([side, side]) });
    frame.targets.push(TargetDesc { name: "shadow scratch", format: H2_TARGET_FORMAT, size: Some([side, side]) });
    true
}

/// `render_lightmap_shadows` (step 7) for `view`: each drawn caster's
/// stages right before self-illumination, in caster order. False when the
/// frame draws no world, nothing casts, or the targets do not fit.
pub fn shadow_stages_at(frame: &mut FrameDesc, view: &View, casters: &[H2ShadowCaster], alphas: &[f32], blur: Option<u32>) -> bool {
    let drawn: Vec<&H2ShadowCaster> = casters.iter().zip(alphas).filter(|(_, a)| **a > 0.0).map(|(c, _)| c).collect();
    let Some(at) = frame.stages.iter().position(|stage| stage.name == "h2 self-illumination") else { return false };
    if drawn.is_empty() || !add_shadow_targets(frame) {
        return false;
    }
    let stages: Vec<StageDesc> = drawn.iter().flat_map(|caster| shadow_stages(caster, view, blur)).collect();
    for (k, stage) in stages.into_iter().enumerate() {
        frame.stages.insert(at + k, stage);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::camera::flying_camera::FlyingCamera;

    fn caster(center: [f32; 3]) -> H2ShadowCaster {
        H2ShadowCaster {
            object: 0,
            instance: 0,
            light: Halo2LightmapShadow::new(center, 0.5, 0.5, [0.0, 0.0, -1.0]).unwrap(),
            casting: Halo2ShadowCasting { shadow_fade_distance: 5, ..Halo2ShadowCasting::default() },
            radius: 0.5,
            opacity: 1.0,
            mirror: 7,
            receivers: vec![8, 9],
        }
    }

    /// The generate source parses and validates as WGSL.
    #[test]
    fn the_generate_source_is_valid_wgsl() {
        let text = generate_source();
        let module = naga::front::wgsl::parse_str(&text).unwrap_or_else(|error| panic!("{}\n{text}", error.emit_to_string(&text)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap();
    }

    /// The apply pass links into one block holding the shadow rows and the
    /// two pixel constants, binds the map then the mask, and both stages
    /// pass naga as wgpu takes them (no sample in non-uniform control flow).
    #[test]
    fn the_apply_pass_links_and_validates() {
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        let stages = link(&apply_vertex_source(), APPLY_PIXEL).expect("linked");
        let block = stages.interface.block.as_ref().expect("a block");
        for name in ["u_shadow", "u_bones", "c1", "c2"] {
            assert!(block.members.iter().any(|m| m.name == name), "{name} in the block");
        }
        assert_eq!(stages.interface.textures.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["s0", "s1"]);
        for (stage, kind) in [(&stages.vertex, Stage::Vertex), (&stages.fragment, Stage::Pixel)] {
            let StageSource::Glsl { source, .. } = &stage.source else { panic!("GLSL") };
            naga_check(source, kind).unwrap_or_else(|why| panic!("{kind:?}: {why}"));
        }
        let material = H2ShadowApplyMaterial::new(&MaterialTexture::frame(SHADOW_SCRATCH_TARGET, LINEAR_CLAMP), Arc::new(H2ShadowShared::default())).expect("built");
        let s = apply_state();
        assert_eq!(s.depth_compare.function(), wgpu::CompareFunction::Equal);
        assert!(!s.depth_write);
        // No caster: alpha 0 in c1.
        let bytes = material.block_for(&blam_sim::math::bounds::IDENTITY_TRANSFORM, None);
        let c1 = block.members.iter().find(|m| m.name == "c1").unwrap();
        let at = c1.offset as usize - HEADER_BYTES + 12;
        assert_eq!(f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()), 0.0);
    }

    /// A caster in front of the camera casts at full strength; one behind it
    /// does not (the control); only the four largest of six cast.
    #[test]
    fn casters_in_view_cast() {
        let view = FlyingCamera::default().view([640, 360]);
        let ahead: [f32; 3] = std::array::from_fn(|k| view.position[k] + view.forward[k] * 5.0);
        let behind: [f32; 3] = std::array::from_fn(|k| view.position[k] - view.forward[k] * 5.0);
        let alphas = caster_alphas(&[caster(ahead), caster(behind)], &view);
        assert!((alphas[0] - 1.0).abs() < 1e-6, "{alphas:?}");
        assert_eq!(alphas[1], 0.0, "the control: behind the eye");
        let six: Vec<H2ShadowCaster> = (1..=6).map(|k| caster(std::array::from_fn(|i| view.position[i] + view.forward[i] * (2.0 + k as f32)))).collect();
        let alphas = caster_alphas(&six, &view);
        assert_eq!(alphas.iter().filter(|a| **a > 0.0).count(), 4);
        assert_eq!(alphas[4], 0.0, "the farther two fade out");
    }

    /// F15 H2-SHADOW-POP: the game at the distance boundary
    /// (`render_object_compute_fade` × the tracker's strength,
    /// `render_lightmap_shadow_object`). A caster seen near (fade 1, its
    /// strength 1) drawn while the camera backs away on a live clock: its
    /// alpha follows its distance fade down (a fade: some frame draws it
    /// between 0.2 and 0.8), stays its fade to within a byte, and is cut
    /// only at the fade's 0.095 floor. The controls, on the same clock: a fifth
    /// caster ranked past four loses only 0.005 in its first frame and is
    /// gone 20 frames on (a fade, not a cut); one leaving the walk's
    /// visible set drops to 0 in one frame (a cut, as the game's collect
    /// drops it); a still (dt 0) settles at once.
    #[test]
    fn the_shadow_fades_at_distance_and_past_four_on_the_views_clock() {
        let base = FlyingCamera::default().view([640, 360]);
        let ahead = |d: f32| -> [f32; 3] { std::array::from_fn(|k| base.position[k] + base.forward[k] * d) };
        let mut walker = caster(ahead(1.0));
        walker.casting = Halo2ShadowCasting { shadow_fade_distance: 0, reduce: [0.0, 0.0, 0.0, 0.0, 2.0], ..Halo2ShadowCasting::default() };
        let shared = H2ShadowShared::default();
        shared.set(vec![walker.clone()]);
        let scale = field_of_view_scale(&base);
        let (mut time, step) = (0.0f32, 1.0 / 30.0);
        let (mut between, mut last_lit) = (false, 1.0f32);
        for frame in 0..200 {
            let back = frame as f32 * 0.05;
            let mut view = base;
            view.position = std::array::from_fn(|k| base.position[k] - base.forward[k] * back);
            time += step;
            shared.set_moment(time, step);
            let alpha = shared.frame_alphas(&view)[0];
            let fade = halo2_shadow_fade(&walker.casting, walker.radius, (1.0 + back) * scale);
            let want = if fade > 0.09 { fade } else { 0.0 };
            assert!((alpha - want).abs() <= 1.0 / 255.0 + 1e-6, "frame {frame}: alpha {alpha}, fade {fade}");
            between |= (0.2..0.8).contains(&alpha);
            if alpha > 0.0 {
                last_lit = alpha;
            }
        }
        assert!(between, "the shadow fades with distance");
        assert!(last_lit < 0.13, "it is cut only near the 0.095 floor ({last_lit})");
        // The control: five casters on the clock; the fifth fades.
        let five: Vec<H2ShadowCaster> = (1..=5).map(|k| caster(ahead(2.0 + k as f32))).collect();
        let crowd = H2ShadowShared::default();
        crowd.set(five);
        crowd.set_moment(10.0, step);
        let first = crowd.frame_alphas(&base);
        assert!((first[4] - 0.995).abs() < 1e-5, "one frame past four: {first:?}");
        assert!(first[..4].iter().all(|a| (*a - 1.0).abs() < 1e-6));
        assert!(crowd.fading());
        crowd.set_moment(10.0 + 20.0 * step + 1e-4, step);
        assert_eq!(crowd.frame_alphas(&base)[4], 0.0, "gone 20 frames on");
        // Leaving the visible set: a cut.
        let mut visible: HashSet<u32> = HashSet::new();
        visible.insert(walker.instance);
        let lone = H2ShadowShared::default();
        lone.set(vec![walker]);
        lone.set_visible(Some(visible));
        lone.set_moment(1.0, step);
        assert!(lone.frame_alphas(&base)[0] > 0.9);
        lone.set_visible(Some(HashSet::new()));
        lone.set_moment(1.0 + step, step);
        assert_eq!(lone.frame_alphas(&base)[0], 0.0, "dropped at once");
        // A still settles: the fifth is out without frames passing.
        let still = H2ShadowShared::default();
        still.set((1..=5).map(|k| caster(ahead(2.0 + k as f32))).collect());
        still.set_moment(0.0, 0.0);
        let settled = still.frame_alphas(&base);
        assert_eq!(settled[4], 0.0);
        assert!(!still.fading());
    }

    /// The stages sit right before self-illumination in order generate,
    /// blur, blur, apply, the targets at 10 and 11; nothing casting stages
    /// nothing (the control).
    #[test]
    fn the_stages_sit_before_self_illumination() {
        use super::super::level_frame::{H2LevelOptions, h2_level_frame, z_target_stage};
        let view = FlyingCamera::default().view([640, 360]);
        let options = H2LevelOptions { world: true, ..H2LevelOptions::default() };
        let mut frame = h2_level_frame(&view, 0, [0.0; 3], options, z_target_stage(0.01, 1024.0, 0.01));
        let selfillum = frame.stages.iter().position(|s| s.name == "h2 self-illumination").expect("self-illumination");
        let casters = [caster([0.0; 3])];
        assert!(!shadow_stages_at(&mut frame.clone(), &view, &casters, &[0.0], Some(3)), "the control: nothing casts");
        assert!(shadow_stages_at(&mut frame, &view, &casters, &[0.6], Some(3)));
        let names: Vec<&str> = frame.stages[selfillum..selfillum + 5].iter().map(|s| s.name).collect();
        assert_eq!(names, [GENERATE_STAGE, BLUR_STAGE, BLUR_STAGE, APPLY_STAGE, "h2 self-illumination"]);
        assert_eq!(frame.targets.len(), SHADOW_INDEX + 2);
        assert_eq!(frame.target_size(SHADOW_INDEX as u32, [640, 360]), Some([256, 256]));
        let generate = &frame.stages[selfillum];
        assert_eq!(generate.clear.as_ref().and_then(|c| c.color), Some([1.0; 4]), "target 10 clears white");
        assert_eq!(frame.stages[selfillum + 3].view.as_ref().and_then(|v| v.visible.as_ref()).map(|v| v.instances.len()), Some(2));
    }

    #[test]
    fn meshes_and_boxes() {
        let light = Halo2LightmapShadow::new([0.0; 3], 0.5, 0.5, [0.0, 0.0, -1.0]).unwrap();
        let floor = blam_sim::math::bounds::Aabb { min: [-2.0, -2.0, -0.6], max: [2.0, 2.0, -0.4] };
        assert!(box_meets(&light, &floor));
        let far = blam_sim::math::bounds::Aabb { min: [-2.0, -2.0, -9.0], max: [2.0, 2.0, -8.0] };
        assert!(!box_meets(&light, &far), "the control: below the cutoff");
    }
}
