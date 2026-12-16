//! Halo CE's object shadows on the structure (pass 7). Package W10b.
//!
//! The game (MCC `haloce_mcc_tag_test.exe`, 2-ce §3), once per caster:
//!
//! 1. **Who** (`render_object` MCC `0x82FDE0`): a rendered object whose
//!    object flag `0x40000` is clear (CE-E's `casts_shadow`), not hidden
//!    without a parent ([`object_may_cast_shadow`]), more than 30
//!    pixels tall (`object_get_level_of_detail_pixels`), whose lighting's
//!    `1 − brightness(shadow colour)` is above 0.19; fade `clamp01((px −
//!    30)/15) × clamp01((darkness − 0.19)/0.11)`, colour sent `shadow colour
//!    × fade + 1 − fade`; the matrix at its bounding-sphere centre, up its
//!    `shadow vector` ([`Halo1ShadowMatrix`]).
//! 2. **The map** (`rasterizer_environment_shadow_begin` `0x85C8A0`,
//!    `_model_draw` `0x85D370`): target 3 (128²) cleared to 0; each
//!    `shader_model` part of the object redrawn by `model_shadow.vsh` +
//!    `fx/model_shadow.psh` (`return color.aaaa` of the base map), the
//!    orthographic view of [`Halo1ShadowMatrix::map_constants`], RGB
//!    written, no blend, depth off, alpha test above 127 with the base map
//!    (none set under `not alpha-tested`), culled CCW unless `two-sided`.
//! 3. **The blur** (`rasterizer_shadow_convolve` `0x85D740`, on by default):
//!    `fx/shadow_convolve.psh` from target 3 into 4, four bilinear taps half
//!    a texel off on the diagonals, border 0: a 3×3 tent.
//! 4. **Onto the structure** (`structure_render_shadow` `0x894360`,
//!    `rasterizer_environment_shadow_draw` `0x85CC60`): the structure
//!    surfaces in the box (±r across, −0.5r to 4r along the shadow vector)
//!    redrawn by `environment_shadow.vsh` + `fx/env_shadow.psh`; texture 0
//!    the blurred map (border 0, linear), 1 `rasterizer data.linear corner
//!    fade` (clamped); c13–c17 [`Halo1ShadowMatrix::receiver_constants`];
//!    pixel c0 one minus the colour sent; blend ZERO, INVSRCCOLOR, alpha
//!    test above 0, RGBA written, depth EQUAL, not written, culled CCW.
//!
//! Here each caster's map is drawn from a mirror of its object (the same
//! vertex bytes, one part per `shader_model` part) whose instance transform
//! is the shadow projection composed with the placement, so the map's clip
//! x and y are the transform's first two rows ([`shadow_projection`]). An
//! animated caster's mirror is skinned by its pose at the scene's time, as
//! the game redraws the object's current nodes into the map
//! ([`CeShadowMapMaterial::posed`]); a still one keeps the bind pose. Not
//! ported: stencil mode 2 (nothing in the level frame writes the stencil),
//! the base map's texture animation in the map (its scale is applied), a
//! camouflaged unit's fade (no unit is camouflaged at rest).

use std::collections::HashSet;
use std::sync::Arc;

use blam_sim::objects::object_attachments_halo1::{HALO1_SHADOW_MAP_SIZE, Halo1ShadowMatrix, halo1_level_of_detail_pixels, halo1_shadow_color_sent};
use blam_sim::render::render_objects_static_lighting_halo1::{brightness, halo1_shadow_fade};

use super::materials::{clamp_bilinear, image_texture, put, put_register, solid};
use super::receivers::{gather, meets_box, place};
use super::sky_animation::CeSkyAnimation;
use super::structure::{CeLinkedPass, CeStructureBuilder, SHADOW_BLUR, SHADOW_MAP, STRUCTURE_CULL, by_slot, put_view, structure_layout};
use blam_sim::bitmaps::bitmap_images::Image;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::games::halo3::materials::skinned_layout;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::VertexLayoutId;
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
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::ClearValues;
use blam_render::render::render_stages::DrawOrder;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageKind;
use blam_render::render::render_stages::StageView;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render_stages::TargetSet;
use blam_render::render::StageDesc;
use blam_shade::interface::TextureKind as InterfaceTextureKind;
use blam_tags::bitmap::SamplerKind;

/// The shadow map's pass of a caster's mirror.
pub const SHADOW_MAP_ENTRY: EntryName = EntryName("ce shadow map");
/// The structure triangles' pass under a shadow.
pub const SHADOW_RECEIVE: EntryName = EntryName("ce shadow receive");
/// Casters' mirrors: drawn only by their shadow map's stage.
pub const SHADOW_MIRROR: DrawableTags = DrawableTags::SHADOW_CASTER;
/// The structure triangles under a shadow: drawn only by its stage.
pub const SHADOW_RECEIVER: DrawableTags = DrawableTags::SHADOW_VOLUME;
/// The receivers' and mirrors' pick kind (as Halo 3's rig).
pub const SHADOW_PICK_KIND: u8 = 11;

const SHADOW_VERTEX: &str = "environment_shadow.vsh";
const SHADOW_PIXEL: &str = "env_shadow.psh";
/// `SHADOW_OFFSET`: c13–c17.
const SHADOW_REGISTERS: u32 = 13;
/// The alpha test's reference (`D3DRS_ALPHAREF` 127, `0x85C8A0`).
const ALPHA_REFERENCE: f32 = 127.0 / 255.0;

/// The instance records and clip rule every renderer WGSL stage follows.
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

fn to_clip(c: vec4<f32>) -> vec4<f32> {
    var o = c;
    if (draw.params.x > 0.5) {
        o.z = (o.z + o.w) * 0.5;
    }
    o.y = -o.y;
    return o;
}
";

/// Bones a mirror's block holds: the object stages' (`stages::OBJECT_BONES`).
const MIRROR_BONES: usize = super::stages::OBJECT_BONES;

/// The map pass: the mirror's records already hold the projection, so a
/// vertex's map position is its placed x and y; `model_shadow.psh` writes
/// the base map's alpha, cut at the reference when `uv_scale.z` is 1. With
/// `animated.x` 1 the vertex is first skinned by `bones` (three rows a node,
/// bind-relative), as the object stages' `ce_skinned_pose` does.
pub fn shadow_map_source() -> String {
    let at = |semantic: &str| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).unwrap_or(0);
    let rows = MIRROR_BONES * 3;
    format!(
        "struct Draw {{\n    view_proj: mat4x4<f32>,\n    eye: vec4<f32>,\n    params: vec4<f32>,\n    uv_scale: vec4<f32>,\n    animated: vec4<f32>,\n    bones: array<vec4<f32>, {rows}>,\n}};\n\
@group(0) @binding(0) var<uniform> draw: Draw;\n\
@group(1) @binding(0) var base_map: texture_2d<f32>;\n\
@group(1) @binding(1) var base_sampler: sampler;\n\
{RECORDS_WGSL}\n\
struct VsOut {{\n    @builtin(position) clip: vec4<f32>,\n    @location(0) uv: vec2<f32>,\n}};\n\
fn bone_point(index: f32, p: vec4<f32>) -> vec3<f32> {{\n\
    let base = u32(index + 0.5) * 3u;\n\
    return vec3<f32>(dot(draw.bones[base], p), dot(draw.bones[base + 1u], p), dot(draw.bones[base + 2u], p));\n}}\n\
fn skinned(position: vec3<f32>, nodes: vec4<f32>, weights: vec4<f32>) -> vec3<f32> {{\n\
    let total = weights.x + weights.y + weights.z + weights.w;\n\
    if (draw.animated.x < 0.5 || total <= 0.0001) {{\n        return position;\n    }}\n\
    let p = vec4<f32>(position, 1.0);\n    var sum = vec3<f32>(0.0);\n\
    if (weights.x > 0.0) {{ sum += weights.x * bone_point(nodes.x, p); }}\n\
    if (weights.y > 0.0) {{ sum += weights.y * bone_point(nodes.y, p); }}\n\
    if (weights.z > 0.0) {{ sum += weights.z * bone_point(nodes.z, p); }}\n\
    if (weights.w > 0.0) {{ sum += weights.w * bone_point(nodes.w, p); }}\n\
    return sum / total;\n}}\n\
@vertex\nfn vs_shadow_map(@location({position}) position: vec3<f32>, @location({texcoord}) uv: vec2<f32>, \
@location({nodes}) nodes: vec4<f32>, @location({weights}) weights: vec4<f32>, @builtin(instance_index) i: u32) -> VsOut {{\n\
    let p = place(records[i], skinned(position, nodes, weights));\n    var out: VsOut;\n    out.clip = to_clip(vec4<f32>(p.x, p.y, 0.5, 1.0));\n    out.uv = uv * draw.uv_scale.xy;\n    return out;\n}}\n\
@fragment\nfn fs_shadow_map(i: VsOut) -> @location(0) vec4<f32> {{\n\
    let a = textureSample(base_map, base_sampler, i.uv).a;\n\
    if (draw.uv_scale.z > 0.5 && a <= {ALPHA_REFERENCE}) {{\n        discard;\n    }}\n\
    return vec4<f32>(a, a, a, a);\n}}\n",
        position = at("POSITION0"),
        texcoord = at("TEXCOORD0"),
        nodes = at("BLENDINDICES0"),
        weights = at("BLENDWEIGHT0"),
    )
}

/// `shadow_convolve.psh main_T0_P0` over the 128² map as a full-screen
/// stage: each of the four taps is the mean of the 2 × 2 texels it falls
/// between (a bilinear tap half a texel off), texels outside the map 0.
pub const SHADOW_BLUR_WGSL: &str = r"
@group(0) @binding(0) var map: texture_2d<f32>;

fn texel(p: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(map));
    if (p.x < 0 || p.y < 0 || p.x >= size.x || p.y >= size.y) {
        return 0.0;
    }
    return textureLoad(map, p, 0).b;
}

fn tap(p: vec2<i32>, o: vec2<i32>) -> f32 {
    // The block from p + min(o, 0) to p + max(o, 0).
    let a = p + min(o, vec2<i32>(0));
    return (texel(a) + texel(a + vec2<i32>(1, 0)) + texel(a + vec2<i32>(0, 1)) + texel(a + vec2<i32>(1, 1))) * 0.25;
}

@fragment
fn fs_shadow_blur(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(frag.xy);
    let t0 = tap(p, vec2<i32>(-1, -1));
    let t1 = tap(p, vec2<i32>(1, 1));
    let t2 = tap(p, vec2<i32>(-1, 1));
    let t3 = tap(p, vec2<i32>(1, -1));
    let rgb = (t2 + t3) * 0.25 + (t0 + t1) * 0.25;
    return vec4<f32>(rgb, rgb, rgb, (t0 + t1) * 0.5);
}
";

/// The blur's fragment stage.
pub fn shadow_blur_stage() -> ShaderStage {
    ShaderStage { label: "ce shadow blur", source: StageSource::Wgsl(Arc::from(SHADOW_BLUR_WGSL)), entry: "fs_shadow_blur".to_owned() }
}

/// A mirror instance's transform: the map's two projection rows
/// ([`Halo1ShadowMatrix::map_constants`]) composed with the placement
/// `placement` (scene transform: three columns, then the translation); the
/// third row keeps the placement's.
pub fn shadow_projection(matrix: &Halo1ShadowMatrix, placement: &[f32; 12]) -> [f32; 12] {
    let rows = matrix.map_constants();
    let mut out = *placement;
    for (k, row) in rows.iter().take(2).enumerate() {
        for column in 0..3 {
            out[3 * column + k] = (0..3).map(|i| row[i] * placement[3 * column + i]).sum();
        }
        out[9 + k] = (0..3).map(|i| row[i] * placement[9 + i]).sum::<f32>() + row[3];
    }
    out
}

/// One `shader_model` part's map pass: its base map, the map scale, and
/// whether it is alpha-tested and two-sided; an animated caster's own copy
/// also holds its pose ([`Self::posed`]).
#[derive(Clone)]
pub struct CeShadowMapMaterial {
    vertex: ShaderStage,
    fragment: ShaderStage,
    layout: VertexLayoutId,
    base: Option<Arc<Image>>,
    uv_scale: [f32; 2],
    alpha_tested: bool,
    two_sided: bool,
    /// The caster's pose, skinning the mirror at the scene's time.
    animation: Option<Arc<CeSkyAnimation>>,
}

impl CeShadowMapMaterial {
    pub(in crate::app::model_preview) fn new(source: &Arc<str>, base: Option<Arc<Image>>, uv_scale: [f32; 2], alpha_tested: bool, two_sided: bool) -> Self {
        Self {
            vertex: ShaderStage { label: "ce shadow map", source: StageSource::Wgsl(Arc::clone(source)), entry: "vs_shadow_map".to_owned() },
            fragment: ShaderStage { label: "ce shadow map", source: StageSource::Wgsl(Arc::clone(source)), entry: "fs_shadow_map".to_owned() },
            layout: skinned_layout().id(),
            base,
            uv_scale,
            alpha_tested,
            two_sided,
            animation: None,
        }
    }

    /// This part's pass for one animated caster: the same map, skinned by
    /// `animation` at each draw's scene time.
    pub fn posed(&self, animation: Arc<CeSkyAnimation>) -> Self {
        Self { animation: Some(animation), ..self.clone() }
    }

    /// The block one draw at scene time `time` writes: the pose's bones
    /// then, or the bind pose.
    pub fn block_at(&self, time: f32) -> Vec<u8> {
        let bones = self.animation.as_ref().map(|animation| animation.bones_at(time));
        self.block(bones.as_deref().map(Vec::as_slice))
    }

    /// The block after the header: `uv_scale` (scale, alpha-tested),
    /// `animated` and the bones (`bones`: none, the bind pose).
    fn block(&self, bones: Option<&[[f32; 4]]>) -> Vec<u8> {
        let mut values = vec![self.uv_scale[0], self.uv_scale[1], if self.alpha_tested { 1.0 } else { 0.0 }, 0.0];
        values.extend([if bones.is_some() { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0]);
        let mut rows = vec![[0.0f32; 4]; MIRROR_BONES * 3];
        for (row, value) in rows.iter_mut().zip(bones.unwrap_or(&[])) {
            *row = *value;
        }
        values.extend(rows.iter().flatten());
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// The map pass's state: no blend, depth off, RGB written, culled CCW
    /// (the model meshes' `BACK`) unless two-sided.
    pub fn state(&self) -> PassState {
        let rgb = (wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE).bits() as u8;
        PassState {
            depth_write: false,
            depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
            write_mask: [rgb; 4],
            cull: if self.two_sided { CullKey::NONE } else { CullKey::BACK },
            ..PassState::opaque()
        }
    }

}

impl MaterialPasses for CeShadowMapMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == SHADOW_MAP_ENTRY).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: self.layout, interface: None, state: self.state() })
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry != SHADOW_MAP_ENTRY {
            return Vec::new();
        }
        // No base map (or `not alpha-tested`, where the game sets none): an
        // opaque white map, whose alpha passes the test.
        vec![match self.base.as_ref().filter(|_| self.alpha_tested) {
            Some(image) => MaterialTexture { sampler: SamplerState { address: [wgpu::AddressMode::Repeat; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] }, ..image_texture(image) },
            None => solid(InterfaceTextureKind::D2, Some([255; 4])),
        }]
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        if entry != SHADOW_MAP_ENTRY {
            return Vec::new();
        }
        self.block(None)
    }

    fn merges_instances(&self, _entry: EntryName) -> bool {
        self.animation.is_none()
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != SHADOW_MAP_ENTRY {
            return Vec::new();
        }
        self.block_at(draw.scene.constants.view.time)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The env pass's state (`0x85CC60`): ZERO, INVSRCCOLOR (alpha too, as D3D9
/// blends it with the same factors), RGBA written, depth EQUAL, not
/// written, culled CCW.
pub fn shadow_receive_state() -> PassState {
    let darken = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::OneMinusSrc, operation: wgpu::BlendOperation::Add };
    let darken_alpha = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: darken, alpha: darken_alpha })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Equal),
        cull: STRUCTURE_CULL,
        ..PassState::opaque()
    }
}

/// One caster's shadow on the structure triangles under it.
pub struct CeShadowReceiverMaterial {
    linked: Arc<CeLinkedPass>,
    pass: PassRef,
    textures: Vec<MaterialTexture>,
    block: Vec<u8>,
    pub matrix: Halo1ShadowMatrix,
    pub shadow_color: [f32; 3],
}

impl CeShadowReceiverMaterial {
    fn new(linked: Arc<CeLinkedPass>, matrix: Halo1ShadowMatrix, shadow_color: [f32; 3], corner_fade: Option<&Arc<Image>>) -> Self {
        let border = SamplerState { address: [wgpu::AddressMode::ClampToBorder; 3], filter: Filter::Bilinear, anisotropy: 1, border: Some([0.0; 4]), lod: [None; 2] };
        let units = vec![
            MaterialTexture::frame(SHADOW_BLUR, border),
            match corner_fade {
                Some(image) => MaterialTexture { sampler: clamp_bilinear(), ..image_texture(image) },
                None => solid(InterfaceTextureKind::D2, Some([0, 0, 0, 255])),
            },
        ];
        let textures = by_slot(&linked.interface, &units);
        let mut block = vec![0u8; linked.block.size as usize];
        for (k, row) in matrix.receiver_constants().iter().enumerate() {
            put(&mut block, &linked.block, "c", SHADOW_REGISTERS + k as u32, row);
        }
        let pass = PassRef {
            vertex: linked.vertex.id(),
            fragment: Some(linked.pixel.id()),
            layout: structure_layout().id(),
            interface: Some(linked.interface.clone()),
            state: shadow_receive_state(),
        };
        Self { linked, pass, textures, block, matrix, shadow_color }
    }

    /// The caster's fade seen from `view` (0: no shadow this frame).
    pub fn fade(&self, view: &View) -> f32 {
        halo1_shadow_fade(caster_pixels(&self.matrix, view), self.shadow_color)
    }

    fn block_for(&self, view: &View) -> Vec<u8> {
        let mut bytes = self.block.clone();
        let block = &self.linked.block;
        put_view(&mut bytes, block, view);
        let sent = halo1_shadow_color_sent(self.shadow_color, self.fade(view));
        if let Some(register) = self.linked.pixel_shader.register("c0") {
            put_register(&mut bytes, block, register, [1.0 - sent[0], 1.0 - sent[1], 1.0 - sent[2], 1.0]);
        }
        bytes
    }
}

impl MaterialPasses for CeShadowReceiverMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == SHADOW_RECEIVE).then(|| self.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == SHADOW_RECEIVE { self.textures.clone() } else { Vec::new() }
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        (entry == SHADOW_RECEIVE).then(|| self.block_for(draw.view))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.linked.vertex, &self.linked.pixel].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// `object_get_level_of_detail_pixels` of a caster's sphere from `view`.
pub fn caster_pixels(matrix: &Halo1ShadowMatrix, view: &View) -> f32 {
    let d: [f32; 3] = std::array::from_fn(|k| matrix.position[k] - view.position[k]);
    let depth = d[0] * view.forward[0] + d[1] * view.forward[1] + d[2] * view.forward[2];
    halo1_level_of_detail_pixels(matrix.radius, depth, view.projection[1][1], view.size[1] as f32)
}

/// What a caster needs before its shadow is placed.
pub struct CasterInput {
    /// Its `Level::objects` index.
    pub object: usize,
    pub matrix: Halo1ShadowMatrix,
    pub shadow_color: [f32; 3],
    /// Its mirror mesh (a part per `shader_model` part) and placement.
    pub mirror_mesh: blam_render::render::render_mesh::MeshId,
    pub placement: [f32; 12],
}

/// One placed caster.
pub struct CeShadowCaster {
    pub object: usize,
    /// Its mirror instance (the map's only draw).
    pub mirror: u32,
    /// Its structure triangles' instances.
    pub receivers: Vec<u32>,
    pub material: Arc<CeShadowReceiverMaterial>,
    pub triangles: usize,
}

/// Every caster's shadow, placed.
#[derive(Default)]
pub struct CeShadows {
    pub casters: Vec<CeShadowCaster>,
    pub blur: Option<ShaderStage>,
    pub notes: Vec<String>,
}

/// Whether an object may cast a shadow by its object flags, as `render_object`
/// (MCC `0x82FDE0`) tests them before its size and darkness: `0x40000` clear
/// (`casts_shadow`, `halo1_casts_shadow`), and not hidden (flag bit 0,
/// which `object_set_visibility`, X360 `HCEX_Release` `0x836EF1F0`, sets
/// while the object is not visible; `object_new` hides an object whose
/// definition has no model) unless it has a parent (object + 212 in MCC
/// is not NONE). Not ported: the first-person player unit's skip (the
/// preview has no player).
pub fn object_may_cast_shadow(casts_shadow: bool, hidden: bool, has_parent: bool) -> bool {
    casts_shadow && (!hidden || has_parent)
}

/// Whether a caster may ever cast: its shadow colour is dark enough
/// (`1 − brightness > 0.19`).
pub fn dark_enough(shadow_color: [f32; 3]) -> bool {
    1.0 - brightness(shadow_color) > 0.19
}

/// The casters' mirrors and receivers into `scene` (module doc).
pub(in crate::app::model_preview) fn ce_place_shadows(builder: &mut CeStructureBuilder, scene: &mut Scene, structure_instances: u32, casters: Vec<CasterInput>) -> CeShadows {
    let mut out = CeShadows::default();
    let casters: Vec<CasterInput> = casters.into_iter().filter(|c| c.matrix.radius > 0.0 && dark_enough(c.shadow_color)).collect();
    if casters.is_empty() {
        return out;
    }
    let linked = match builder.shaders.pass(SHADOW_VERTEX, SHADOW_PIXEL) {
        Ok(linked) => linked,
        Err(why) => {
            out.notes.push(format!("object shadows: {why}"));
            return out;
        }
    };
    let corner_fade = match super::dynamic_lights::rasterizer_data_map(&builder.reader, "linear corner fade", SamplerKind::Texture2D) {
        Ok(image) => Some(image),
        Err(why) => {
            out.notes.push(format!("object shadows: {why}"));
            None
        }
    };
    out.blur = Some(shadow_blur_stage());
    for caster in casters {
        let m = caster.matrix;
        let axes = [m.forward, m.left, m.up];
        let (r, lower, upper) = (m.radius, [-m.radius, -m.radius, -0.5 * m.radius], [m.radius, m.radius, 4.0 * m.radius]);
        let gathered = gather(scene, structure_instances, |corners| meets_box(corners, m.position, &axes, lower, upper));
        let triangles: usize = gathered.iter().map(|g| g.indices.len() / 3).sum();
        if r <= 0.0 || gathered.is_empty() {
            continue;
        }
        let material = Arc::new(CeShadowReceiverMaterial::new(Arc::clone(&linked), m, caster.shadow_color, corner_fade.as_ref()));
        let id = MaterialId(scene.materials.len() as u32);
        scene.materials.push(MaterialEntry { passes: material.clone() });
        let receivers = place(scene, gathered.into_iter().map(|g| (g, id)).collect(), SHADOW_RECEIVER, SHADOW_PICK_KIND);
        let mirror = scene.instances.len() as u32;
        scene.instances.push(blam_render::render::render_instance::Instance {
            mesh: caster.mirror_mesh,
            transform: shadow_projection(&m, &caster.placement),
            lighting: blam_render::render::render_instance::InstanceLighting::None,
            cubemap: None,
            fade: blam_sim::visibility::visibility_collection::FadeRange::default(),
            cluster: None,
            tags: SHADOW_MIRROR,
            pick: blam_render::render::render_instance::PickId::new(SHADOW_PICK_KIND, mirror),
        });
        out.casters.push(CeShadowCaster { object: caster.object, mirror, receivers, material, triangles });
    }
    out
}

/// A caster's three stages for `view`: its map (cleared to 0, its mirror
/// alone), the blur, then its receivers.
pub fn ce_shadow_stages(caster: &CeShadowCaster, view: &View, blur: &ShaderStage) -> [StageDesc; 3] {
    let side = HALO1_SHADOW_MAP_SIZE;
    let map_view = View { size: [side, side], ..*view };
    let map = StageDesc {
        name: "shadow map",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![SHADOW_MAP], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
        select: Select { tags: SHADOW_MIRROR, pass: PassFilter::All },
        entry: SHADOW_MAP_ENTRY,
        order: DrawOrder::StateSorted,
        view: Some(Arc::new(StageView { view: map_view, visible: Some(VisibleSet { instances: vec![(caster.mirror, 1.0)], objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    };
    let blurred = StageDesc {
        name: "shadow blur",
        kind: StageKind::FullScreen(blur.id()),
        targets: TargetSet { color: vec![SHADOW_BLUR], depth: None, inputs: vec![SHADOW_MAP] },
        select: Select { tags: DrawableTags(0), pass: PassFilter::All },
        entry: EntryName("ce shadow blur"),
        order: DrawOrder::StateSorted,
        ..StageDesc::default()
    };
    let receive = StageDesc {
        name: "shadows",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: SHADOW_RECEIVER, pass: PassFilter::All },
        entry: SHADOW_RECEIVE,
        order: DrawOrder::StateSorted,
        view: Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances: caster.receivers.iter().map(|&i| (i, 1.0)).collect(), objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    };
    [map, blurred, receive]
}

/// Whether a caster casts in `view`: the view rendered its object this
/// frame (`rendered`, the walk's objects: `render_object_shadows` MCC
/// `0x830AD0` runs `render_object` `0x82FDE0` over the list
/// `render_objects` `0x830B60` found through the visible clusters; `None`
/// takes every object), its sphere is not wholly outside the view, and its
/// fade is above 0.
pub fn casts_in(caster: &CeShadowCaster, view: &View, rendered: Option<&HashSet<u32>>) -> bool {
    if rendered.is_some_and(|rendered| !u32::try_from(caster.object).is_ok_and(|object| rendered.contains(&object))) {
        return false;
    }
    let m = &caster.material.matrix;
    let outside = view.frustum().iter().any(|p| p[0] * m.position[0] + p[1] * m.position[1] + p[2] * m.position[2] - p[3] > m.radius);
    !outside && caster.material.fade(view) > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mirror's first two rows are the map's projection of the placed
    /// point; a placement that moves the object moves the shadow with it.
    #[test]
    fn the_mirror_transform_projects_into_the_map() {
        let m = Halo1ShadowMatrix::new([10.0, 5.0, 1.0], 0.5, [0.0, 0.0, -1.0]);
        // A placement: turned a quarter about z, moved to (10, 5, 1).
        let placement = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 10.0, 5.0, 1.0];
        let t = shadow_projection(&m, &placement);
        let rows = m.map_constants();
        let local = [0.2, -0.1, 0.3];
        let world = blam_sim::math::bounds::transform_point(&placement, local);
        let mapped = blam_sim::math::bounds::transform_point(&t, local);
        for k in 0..2 {
            let want = rows[k][0] * world[0] + rows[k][1] * world[1] + rows[k][2] * world[2] + rows[k][3];
            assert!((mapped[k] - want).abs() < 1e-5, "{k}: {} vs {want}", mapped[k]);
        }
        // The object's origin lands at the map's centre.
        let origin = blam_sim::math::bounds::transform_point(&t, [0.0; 3]);
        assert!(origin[0].abs() < 1e-6 && origin[1].abs() < 1e-6);
        // The control: the placement alone is not the projection.
        assert!((world[0] - mapped[0]).abs() > 1.0);
    }

    /// The env pass multiplies the destination by one minus the source, on
    /// the lightmap pass's depth.
    #[test]
    fn the_receive_state_darkens_on_equal_depth() {
        let s = shadow_receive_state();
        assert_eq!(s.depth_compare.function(), wgpu::CompareFunction::Equal);
        assert!(!s.depth_write);
        assert_eq!(s.cull, STRUCTURE_CULL);
        let b = s.blend[0].state().expect("blended");
        assert_eq!((b.color.src_factor, b.color.dst_factor), (wgpu::BlendFactor::Zero, wgpu::BlendFactor::OneMinusSrc));
    }

    /// Bright lighting under an object never casts; a dark one does.
    /// `render_object`'s flag gate: a hidden object with no parent casts
    /// nothing; the control, the same object attached to a parent, or
    /// shown, casts; flag `0x40000` stops either.
    #[test]
    fn a_hidden_object_without_a_parent_casts_no_shadow() {
        assert!(!object_may_cast_shadow(true, true, false), "hidden, no parent");
        assert!(object_may_cast_shadow(true, true, true), "control: hidden with a parent casts");
        assert!(object_may_cast_shadow(true, false, false), "control: shown casts");
        assert!(!object_may_cast_shadow(false, false, true), "flag 0x40000 set");
    }

    #[test]
    fn only_dark_shadow_colours_cast() {
        assert!(!dark_enough([1.0; 3]));
        assert!(!dark_enough([0.85; 3]));
        assert!(dark_enough([0.5; 3]));
    }

    /// The map and blur sources parse in naga.
    #[test]
    fn the_shadow_sources_parse() {
        for source in [shadow_map_source(), SHADOW_BLUR_WGSL.to_owned()] {
            let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            let mut validator = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
            validator.validate(&module).expect("valid");
        }
    }

    /// The caster's size on screen follows the view's distance.
    #[test]
    fn caster_pixels_shrink_with_distance() {
        let m = Halo1ShadowMatrix::new([0.0, 10.0, 0.0], 0.5, [0.0, 0.0, -1.0]);
        let mut view = View { size: [1280, 720], forward: [0.0, 1.0, 0.0], ..View::default() };
        view.projection[1][1] = 1.0;
        let near = caster_pixels(&m, &view);
        assert!((near - 36.0).abs() < 1e-3, "{near}");
        view.position = [0.0, -90.0, 0.0];
        assert!(caster_pixels(&m, &view) < 4.0, "the control: far away it is small");
    }
}
