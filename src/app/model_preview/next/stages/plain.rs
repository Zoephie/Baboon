//! Phase 1's frame: depth prepass, unlit colour (by material, cluster,
//! instance, BSP or lightmap-UV checker), transparents, an optional
//! wireframe overlay, and the sRGB encode. It needs no game shader. Owned by
//! B-2.
//!
//! Every mesh drawn here uses [`VertexLayout::plain`]. Fades draw as a 4×4
//! ordered stipple, in the prepass and the colour pass alike, as the games
//! draw instance and object fades with a stencil stipple rather than blending
//! (2-h3-placed §11, Ares `rasterizer/rasterizer_stipple.cpp:140`).

use std::sync::{Arc, LazyLock};

use super::desc::{ClearValues, DrawOrder, FrameDesc, PassFilter, Select, StageDesc, StageKind, TargetRef, TargetSet};
use crate::app::model_preview::next::cache::ShaderCache;
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::cache::textures::{OwnedTexture, TextureKey, TextureSource};
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey, PolygonKey};
use crate::app::model_preview::next::gpu::{DEPTH_CLEAR, PassState, SamplerState, ShaderId, TextureKind};
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::mesh::VertexLayout;
use crate::app::model_preview::next::scene::{DrawableTags, EntryName, MaterialPasses, PassRef, VertexKind};

/// The prepass: depth only (and the fade stipple).
pub const DEPTH: EntryName = EntryName("plain_depth");
/// The material's colour times its texture.
pub const MATERIAL: EntryName = EntryName("plain_material");
/// A colour per cluster.
pub const CLUSTER: EntryName = EntryName("plain_cluster");
/// A colour per instance.
pub const INSTANCE: EntryName = EntryName("plain_instance");
/// A colour per BSP.
pub const BSP: EntryName = EntryName("plain_bsp");
/// A checker on the lightmap coordinates.
pub const LIGHTMAP_CHECKER: EntryName = EntryName("plain_lightmap_checker");
/// The wireframe overlay's flat colour.
pub const WIRE: EntryName = EntryName("plain_wire");

/// The colour the unlit stage clears to (linear).
pub const BACKGROUND: [f64; 4] = [0.02, 0.025, 0.035, 1.0];

/// The plain passes' shaders. Group 0: the per-draw block (the executor's
/// 96-byte header, then the material's colour); group 1: texture 0 and its
/// sampler; group 3: the instance records.
pub const PLAIN_WGSL: &str = r#"
struct Draw {
    view_proj: mat4x4<f32>,
    // xyz: the eye; w: exposure.
    eye: vec4<f32>,
    // x: 1 when the matrix writes OpenGL depth (apply the fix-up);
    // y, z: the viewport; w: time.
    params: vec4<f32>,
    color: vec4<f32>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var t0: texture_2d<f32>;
@group(1) @binding(1) var s0: sampler;

struct Record {
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
    // x: fade.
    fade: vec4<f32>,
    // material, cluster (bsp << 16 | cluster, or all ones), instance, pick.
    ids: vec4<u32>,
};
@group(3) @binding(0) var<storage, read> records: array<Record>;

// The level's vertices carry one texture coordinate, the lightmap's: the
// checker reads it and a plain material's texture is sampled by it.
struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

struct VsOut {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) lightmap_uv: vec2<f32>,
    @location(3) @interpolate(flat) ids: vec4<u32>,
    @location(4) @interpolate(flat) fade: f32,
};

@vertex
fn vs_main(v: VsIn, @builtin(instance_index) instance: u32) -> VsOut {
    let r = records[instance];
    let p = vec4<f32>(v.position, 1.0);
    let world = vec3<f32>(dot(r.row0, p), dot(r.row1, p), dot(r.row2, p));
    var clip = draw.view_proj * vec4<f32>(world, 1.0);
    if (draw.params.x > 0.5) {
        clip.z = (clip.z + clip.w) * 0.5;
    }
    clip.y = -clip.y;
    var out: VsOut;
    out.clip = clip;
    out.normal = vec3<f32>(dot(r.row0.xyz, v.normal), dot(r.row1.xyz, v.normal), dot(r.row2.xyz, v.normal));
    out.uv = v.uv;
    out.lightmap_uv = v.uv;
    out.ids = r.ids;
    out.fade = r.fade.x;
    return out;
}

// A 4x4 ordered dither: a fragment of a fading draw survives when its fade
// exceeds the pattern's threshold.
fn stipple(frag: vec4<f32>, fade: f32) {
    var bayer = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    let x = u32(frag.x) & 3u;
    let y = u32(frag.y) & 3u;
    if (fade < 1.0 && fade * 16.0 <= bayer[y * 4u + x] + 0.5) {
        discard;
    }
}

fn shade(n: vec3<f32>) -> f32 {
    let l = length(n);
    if (l <= 0.0) {
        return 1.0;
    }
    return 0.55 + 0.45 * abs(dot(n / l, vec3<f32>(0.3713907, 0.2785430, 0.8854377)));
}

fn id_color(id: u32) -> vec3<f32> {
    if (id == 0xffffffffu) {
        return vec3<f32>(0.5, 0.5, 0.5);
    }
    var x = id * 747796405u + 2891336453u;
    x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
    x = (x >> 22u) ^ x;
    return vec3<f32>(f32(x & 255u), f32((x >> 8u) & 255u), f32((x >> 16u) & 255u)) / 255.0 * 0.75 + 0.25;
}

fn lit(frag: vec4<f32>, i: VsOut, base: vec3<f32>, alpha: f32) -> vec4<f32> {
    stipple(frag, i.fade);
    return vec4<f32>(base * shade(i.normal) * draw.eye.w, alpha);
}

@fragment
fn fs_depth(i: VsOut) {
    stipple(i.clip, i.fade);
}

@fragment
fn fs_material(i: VsOut) -> @location(0) vec4<f32> {
    let texel = textureSample(t0, s0, i.uv);
    let c = draw.color * texel;
    return lit(i.clip, i, c.rgb, c.a);
}

@fragment
fn fs_cluster(i: VsOut) -> @location(0) vec4<f32> {
    return lit(i.clip, i, id_color(i.ids.y), draw.color.a);
}

@fragment
fn fs_instance(i: VsOut) -> @location(0) vec4<f32> {
    return lit(i.clip, i, id_color(i.ids.z), draw.color.a);
}

@fragment
fn fs_bsp(i: VsOut) -> @location(0) vec4<f32> {
    var bsp = 0xffffffffu;
    if (i.ids.y != 0xffffffffu) {
        bsp = i.ids.y >> 16u;
    }
    return lit(i.clip, i, id_color(bsp), draw.color.a);
}

@fragment
fn fs_lightmap_checker(i: VsOut) -> @location(0) vec4<f32> {
    let cell = vec2<i32>(floor(i.lightmap_uv * 16.0));
    let odd = ((cell.x + cell.y) & 1) == 1;
    let tone = select(vec3<f32>(0.85, 0.85, 0.85), vec3<f32>(0.25, 0.25, 0.25), odd);
    return lit(i.clip, i, tone, draw.color.a);
}

@fragment
fn fs_wire(i: VsOut) -> @location(0) vec4<f32> {
    stipple(i.clip, i.fade);
    return vec4<f32>(0.9, 0.95, 1.0, 1.0);
}
"#;

/// Full-screen stages: one triangle covering the target, and the sRGB
/// encode, which reads input 0 (group 0, binding 0) with `textureLoad`.
pub const FULL_SCREEN_WGSL: &str = r#"
@vertex
fn vs_full_screen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(i & 2u) * 2.0 - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

@group(0) @binding(0) var input0: texture_2d<f32>;

@fragment
fn fs_encode(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(input0, vec2<i32>(frag.xy), 0);
    let l = clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = l * 12.92;
    let hi = 1.055 * pow(l, vec3<f32>(1.0 / 2.4)) - 0.055;
    return vec4<f32>(select(hi, lo, l <= vec3<f32>(0.0031308)), 1.0);
}
"#;

fn source(text: &str) -> Arc<str> {
    Arc::from(text)
}

static PLAIN_SOURCE: LazyLock<Arc<str>> = LazyLock::new(|| source(PLAIN_WGSL));
static FULL_SCREEN_SOURCE: LazyLock<Arc<str>> = LazyLock::new(|| source(FULL_SCREEN_WGSL));

fn plain_stage(entry: &str) -> ShaderStage {
    ShaderStage { label: "plain", source: StageSource::Wgsl(PLAIN_SOURCE.clone()), entry: entry.to_owned() }
}

fn full_screen_stage(entry: &str) -> ShaderStage {
    ShaderStage { label: "full screen", source: StageSource::Wgsl(FULL_SCREEN_SOURCE.clone()), entry: entry.to_owned() }
}

/// The fragment entry of each plain entry point.
const FRAGMENTS: [(EntryName, &str); 7] = [
    (DEPTH, "fs_depth"),
    (MATERIAL, "fs_material"),
    (CLUSTER, "fs_cluster"),
    (INSTANCE, "fs_instance"),
    (BSP, "fs_bsp"),
    (LIGHTMAP_CHECKER, "fs_lightmap_checker"),
    (WIRE, "fs_wire"),
];

/// The plain shaders' ids, hashed once.
struct PlainIds {
    vertex: ShaderId,
    fragments: [(EntryName, ShaderId); 7],
    full_screen: ShaderId,
    encode: ShaderId,
}

static IDS: LazyLock<PlainIds> = LazyLock::new(|| PlainIds {
    vertex: plain_stage("vs_main").id(),
    fragments: FRAGMENTS.map(|(entry, name)| (entry, plain_stage(name).id())),
    full_screen: full_screen_stage("vs_full_screen").id(),
    encode: full_screen_stage("fs_encode").id(),
});

/// The vertex stage every full-screen stage uses.
pub fn full_screen_vertex() -> ShaderId {
    IDS.full_screen
}

/// The sRGB encode's fragment stage.
pub fn encode_fragment() -> ShaderId {
    IDS.encode
}

/// Register the plain and full-screen shaders.
pub fn register(shaders: &mut ShaderCache) {
    shaders.register(plain_stage("vs_main"));
    for (_, name) in FRAGMENTS {
        shaders.register(plain_stage(name));
    }
    shaders.register(full_screen_stage("vs_full_screen"));
    shaders.register(full_screen_stage("fs_encode"));
}

/// What the unlit stage colours by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlainColour {
    Material,
    Cluster,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    Instance,
    #[allow(dead_code)]
    Bsp,
    LightmapChecker,
}

impl PlainColour {
    pub fn entry(self) -> EntryName {
        match self {
            Self::Material => MATERIAL,
            Self::Cluster => CLUSTER,
            Self::Instance => INSTANCE,
            Self::Bsp => BSP,
            Self::LightmapChecker => LIGHTMAP_CHECKER,
        }
    }
}

/// Opaque colour, both faces (level geometry is not reliably wound).
pub fn opaque_state() -> PassState {
    PassState { cull: CullKey::NONE, ..PassState::opaque() }
}

/// The prepass: depth only, both faces.
pub fn depth_state() -> PassState {
    PassState { cull: CullKey::NONE, ..PassState::depth_only() }
}

/// Transparents: alpha blended over what is drawn, depth tested, not
/// written.
pub fn transparent_state() -> PassState {
    PassState { cull: CullKey::NONE, ..PassState::blended(BlendKey::alpha()) }
}

/// The wireframe: lines, depth tested (equal depth passes under
/// `GreaterEqual`), not written.
pub fn wire_state() -> PassState {
    PassState { polygon: PolygonKey::LINE, depth_write: false, ..opaque_state() }
}

/// The full-screen encode: no depth, no culling.
pub fn full_screen_state() -> PassState {
    PassState { depth_write: false, ..opaque_state() }
}

/// Phase 1's frame colouring by `colour`, with a wireframe overlay if
/// asked.
pub fn plain_frame(colour: PlainColour, wireframe: bool) -> FrameDesc {
    let scene = TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() };
    let mut stages = vec![
        StageDesc {
            name: "depth prepass",
            kind: StageKind::Draw,
            targets: TargetSet { color: Vec::new(), depth: Some(TargetRef::Depth), inputs: Vec::new() },
            clear: Some(ClearValues { color: None, depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
            select: Select { tags: DrawableTags::ALL, pass: PassFilter::Opaque },
            entry: DEPTH,
            order: DrawOrder::FrontToBack,
            state_override: None,
            stencil_reference: 0,
            depth_read_only: false,
            view: None,
            blend_constant: None,
            scissor: None,
        },
        StageDesc {
            name: "unlit colour",
            kind: StageKind::Draw,
            targets: scene.clone(),
            clear: Some(ClearValues { color: Some(BACKGROUND), depth: None, stencil: None }),
            select: Select { tags: DrawableTags::ALL, pass: PassFilter::Opaque },
            entry: colour.entry(),
            order: DrawOrder::StateSorted,
            state_override: None,
            stencil_reference: 0,
            depth_read_only: false,
            view: None,
            blend_constant: None,
            scissor: None,
        },
        StageDesc {
            name: "transparents",
            kind: StageKind::Draw,
            targets: scene.clone(),
            clear: None,
            select: Select { tags: DrawableTags::ALL, pass: PassFilter::Transparent },
            entry: colour.entry(),
            order: DrawOrder::BackToFront,
            state_override: Some(transparent_state()),
            stencil_reference: 0,
            depth_read_only: false,
            view: None,
            blend_constant: None,
            scissor: None,
        },
    ];
    if wireframe {
        stages.push(StageDesc {
            name: "wireframe",
            kind: StageKind::Draw,
            targets: scene,
            clear: None,
            select: Select { tags: DrawableTags::ALL, pass: PassFilter::All },
            entry: WIRE,
            order: DrawOrder::StateSorted,
            state_override: Some(wire_state()),
            stencil_reference: 0,
            depth_read_only: false,
            view: None,
            blend_constant: None,
            scissor: None,
        });
    }
    stages.push(StageDesc {
        name: "sRGB encode",
        kind: StageKind::FullScreen(encode_fragment()),
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: vec![TargetRef::Hdr] },
        clear: None,
        select: Select { tags: DrawableTags::ALL, pass: PassFilter::All },
        entry: EntryName(""),
        order: DrawOrder::StateSorted,
        state_override: Some(full_screen_state()),
        stencil_reference: 0,
        depth_read_only: false,
        view: None,
        blend_constant: None,
        scissor: None,
    });
    FrameDesc { targets: Vec::new(), stages, shaders: Vec::new() }
}

/// A 1×1 white texture, for a plain material with none of its own.
struct White;

impl TextureSource for White {
    fn load(&self) -> Result<OwnedTexture, String> {
        Ok(OwnedTexture::Raw {
            format: wgpu::TextureFormat::Rgba8Unorm,
            kind: TextureKind::D2,
            width: 1,
            height: 1,
            mips: 1,
            order: blam_tags::bitmap::SubresourceOrder::ChainMajor,
            bytes: vec![255; 4],
        })
    }
}

/// Phase 1's material: a colour, and optionally a texture it multiplies.
#[derive(Debug, Clone)]
pub struct PlainMaterial {
    /// Linear RGBA; alpha is a transparent part's opacity.
    pub color: [f32; 4],
    pub texture: Option<MaterialTexture>,
}

impl PlainMaterial {
    pub fn new(color: [f32; 4]) -> Self {
        Self { color, texture: None }
    }
}

impl MaterialPasses for PlainMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        let fragment = IDS.fragments.iter().find(|(name, _)| *name == entry)?.1;
        let state = if entry == DEPTH { depth_state() } else if entry == WIRE { wire_state() } else { opaque_state() };
        Some(PassRef {
            vertex: IDS.vertex,
            fragment: Some(fragment),
            layout: VertexLayout::plain().id(),
            interface: None,
            state,
        })
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry != MATERIAL {
            return Vec::new();
        }
        vec![self.texture.clone().unwrap_or_else(|| MaterialTexture {
            key: TextureKey::new("plain:white", 0),
            sampler: SamplerState::wrap(),
            source: Arc::new(White),
        })]
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        let _ = entry;
        self.color.iter().flat_map(|c| c.to_le_bytes()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .expect("validates");
    }

    #[test]
    fn the_plain_shaders_validate() {
        validate(PLAIN_WGSL);
        validate(FULL_SCREEN_WGSL);
    }

    #[test]
    fn every_entry_has_a_registered_pass() {
        let mut shaders = ShaderCache::default();
        register(&mut shaders);
        assert_eq!(shaders.len(), 1 + FRAGMENTS.len() + 2);
        let material = PlainMaterial::new([1.0; 4]);
        for (entry, _) in FRAGMENTS {
            let pass = material.pass(entry, VertexKind::World).expect("a plain pass");
            assert!(shaders.stage(pass.vertex).is_some());
            assert!(shaders.stage(pass.fragment.expect("a fragment")).is_some());
            assert_eq!(pass.layout, VertexLayout::plain().id());
        }
        assert!(material.pass(EntryName("albedo"), VertexKind::World).is_none(), "a game entry has no plain pass");
        assert!(shaders.stage(full_screen_vertex()).is_some() && shaders.stage(encode_fragment()).is_some());
        assert_eq!(material.textures(MATERIAL).len(), 1, "an untextured material samples white");
        assert!(material.textures(CLUSTER).is_empty());
        assert_eq!(material.uniforms(MATERIAL).len(), 16);
    }

    #[test]
    fn the_plain_frame_is_its_stages_in_order() {
        let names = |frame: &FrameDesc| frame.stages.iter().map(|s| s.name).collect::<Vec<_>>();
        let frame = plain_frame(PlainColour::Cluster, false);
        assert_eq!(names(&frame), ["depth prepass", "unlit colour", "transparents", "sRGB encode"]);
        assert_eq!(frame.stages[1].entry, CLUSTER);
        assert_eq!(frame.stages[0].order, DrawOrder::FrontToBack);
        assert_eq!(frame.stages[2].order, DrawOrder::BackToFront);
        let wire = plain_frame(PlainColour::Material, true);
        assert_eq!(names(&wire)[3], "wireframe");
        assert_eq!(wire.stages[3].state_override.as_ref().map(|s| s.polygon), Some(PolygonKey::LINE));
    }
}
