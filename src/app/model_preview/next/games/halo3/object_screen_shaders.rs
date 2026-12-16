//! The frame-end screen shaders (`shader_screen`, S4-SCREEN) on the wgpu
//! renderer, shared by Halo 3/ODST (this module's [`Halo3ScreenShaders`])
//! and Reach (`reach::object_screen_shaders`): the GL preview's
//! `finish_picture` loop (`gen3/pipeline/finish.rs`), `render_screen_shaders`
//! in the games.
//!
//! The GL preview, for each `shader_screen` the sampled screen effects
//! return at the frame's end (`Gen3ScreenShader::at_frame_end`, in their
//! `(render layer, sort order)` order, at most eight:
//! `s_screen_effect_shader_sample_result`):
//!
//! 1. copies the picture into `behind`, turned over (`screen_copy(gl,
//!    false)`: the game's texcoords run top down);
//! 2. sets the material's blend (`gen3_set_blend`: colour, and alpha unless
//!    the blend adds light);
//! 3. draws the material's lit pass over the whole picture
//!    (`Gen3Sources::screen_pass`: the `default` entry's pixel stage), with
//!    the definition's falloff overlaid on the material's function values
//!    as `alpha` (`screen_overlay`), `scene_ldr_texture` and the method's
//!    screen-extern maps (`Gen3Material::screen_maps`, extern mode 6)
//!    reading `behind`, `NEAREST` and wrapping (`Gen3Targets`).
//!
//! **The picture's sampler (F6-RESS).** The game samples a parameter whose
//! extern mode puts the picture behind it with that parameter's own sampler:
//! `render_method_submit_volatile_per_shader` sets every bitmap slot's
//! address and filter from the postprocess texture before it binds the
//! extern surface (Reach `reach_tag_test` 0x140819610: address 0x140847650,
//! filter 0x140847990, then extern mode 6 binds surface 19; Halo 3 the same,
//! Ares `render_method_submit.cpp`). Here a picture-reading binding the
//! material owns takes its baked state ([`picture_sampler`]), which is also
//! the state its sampler slot is grouped by (`sampler_groups`): with the
//! fixed point sampler, a slot it shared with a material texture of the same
//! state bound one member's sampler for both (the executor takes the slot's
//! first member), so `olde_timey`'s scratches read point-sampled and
//! `eerie`'s picture bilinear (switch-failures-6). `scene_ldr_texture`
//! (no tag sampler) keeps [`SCREEN_COPY_SAMPLER`].
//!
//! `picture` and `behind` are `SRGB8_ALPHA8` and the draw runs with
//! `FRAMEBUFFER_SRGB` on: the pass reads light, and blends and writes in
//! light (`gen3/pipeline/targets.rs`: the games' `accum_LDR` is sRGB, so a
//! screen shader's `scene_ldr_texture` decodes to light, clamped to [0, 1]
//! and quantised to 8 bits).
//!
//! Here, per slot `i` of [`MOST_SCREEN_SHADERS`] (stages after the
//! composite, before the blur):
//!
//! 1. **copy** ([`COPY_STAGES`]): the LDR picture (encoded bytes, OpenGL's
//!    rows: finding 7) turned over and decoded into an `Rgba8UnormSrgb`
//!    target, which stores the same bytes and decodes on each read, as
//!    `behind`;
//! 2. **under** ([`UNDER_STAGES`]): the picture decoded into an
//!    `Rgba16Float` target, the draw's destination in light;
//! 3. **draw** ([`DRAW_STAGES`]): the material whose shader stands `i`-th in
//!    this frame's list ([`SCREEN_SHADER_ENTRIES`]`[i]`), its pass's blend
//!    on that light target ([`screen_pass_state`]: the GL preview's
//!    `gen3_set_blend` and alpha mask);
//! 4. **encode** ([`ENCODE_STAGES`]): back into the LDR target, encoded.
//!
//! A slot no shader stands in this frame draws nothing, and its copy,
//! under and encode give the picture back byte for byte (sRGB's 8-bit round
//! trip is exact: the test `the_srgb_round_trip_keeps_every_byte`).
//!
//! **The vertex.** The pass is the `default` entry translated on the
//! skinned vertex, as `screen_pass` translates it; its vertex stage
//! (`default_vs`: `position.xy = vertex.position`, the texcoord from
//! `vertex.texcoord`) is kept, fed by one triangle over the picture in
//! Direct3D's clip space with the game's top-down texcoords
//! ([`screen_triangle_mesh`]): the game's own `s_screen_vertex` draw. The GL
//! preview replaces that stage with `screen.vert`, whose texcoord is the
//! same `uv` in `xy` and `zw`; the game's `default_vs` transforms them by
//! `screenspace_sampler_xform` (ODST, `xy`) and
//! `screenspace_to_pixelspace_xform_vs` (Reach, `zw`), which this file sets
//! to the identity, so both read `uv` as GL's do
//! (`[unverified: the game's pixel-space xform]`; neither gated shader reads
//! pixel space).
//!
//! **Not matched.** A shader the list holds twice draws once (in its first
//! place); the GL preview draws it twice.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::materials::{LIT, MemberValue, material_texture, pass_state, patch_stage, sampler_groups, sampler_state, skinned_layout, write_member};
use super::shaders::{Halo3Shaders, Halo3Vertex};
use blam_render::render::render::ModelGpuFrame;
use blam_sim::objects::object_functions::FunctionValues;
use blam_sim::effects::screen_effect::Gen3ScreenShader;
use crate::app::model_preview::gen3::frame_values::plain_frame_values;
use blam_sim::render::parameter_animation_gen3::Gen3Animated;
use blam_sim::render::render_blend::Gen3Blend;
use crate::app::model_preview::gen3::shaders::Gen3Material;
use blam_sim::render_methods::render_method_types::Gen3Texture;
use blam_sim::render_methods::render_method_types::Gen3Value;
use blam_sim::render_methods::render_method_types::SCENE_LDR_TEXTURE;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::DepthConvention;
use blam_sim::tag_files::tag_loader::reach_read_method;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
#[cfg(test)]
use blam_render::rasterizer::Filter;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_mesh::VertexFormat;
use blam_sim::math::bounds::Aabb;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;
use blam_shade::hlsl::emit::Stage;
use blam_shade::interface::{UniformBlock, WgpuInterface};
use crate::core::source::TagSource;

/// `s_screen_effect_shader_sample_result`'s `shader_count` limit (the GL
/// preview's `MOST_SCREEN_SHADERS`).
pub const MOST_SCREEN_SHADERS: usize = 8;

/// The draw of the shader standing `i`-th in a frame's list.
pub const SCREEN_SHADER_ENTRIES: [EntryName; MOST_SCREEN_SHADERS] = [
    EntryName("gen3 screen shader 0"),
    EntryName("gen3 screen shader 1"),
    EntryName("gen3 screen shader 2"),
    EntryName("gen3 screen shader 3"),
    EntryName("gen3 screen shader 4"),
    EntryName("gen3 screen shader 5"),
    EntryName("gen3 screen shader 6"),
    EntryName("gen3 screen shader 7"),
];

/// The screen shaders' triangles' tag: the screen's (no other stage asks
/// a screen-tagged material for a [`SCREEN_SHADER_ENTRIES`] entry).
pub const SCREEN_SHADER_TAGS: DrawableTags = DrawableTags::SCREEN;

/// Slot `i`'s copy of the picture (`screen_copy`).
pub const COPY_STAGES: [&str; MOST_SCREEN_SHADERS] = [
    "screen shader 0 copy",
    "screen shader 1 copy",
    "screen shader 2 copy",
    "screen shader 3 copy",
    "screen shader 4 copy",
    "screen shader 5 copy",
    "screen shader 6 copy",
    "screen shader 7 copy",
];
/// Slot `i`'s picture in light, the draw's destination.
pub const UNDER_STAGES: [&str; MOST_SCREEN_SHADERS] = [
    "screen shader 0 under",
    "screen shader 1 under",
    "screen shader 2 under",
    "screen shader 3 under",
    "screen shader 4 under",
    "screen shader 5 under",
    "screen shader 6 under",
    "screen shader 7 under",
];
/// Slot `i`'s draw.
pub const DRAW_STAGES: [&str; MOST_SCREEN_SHADERS] = [
    "screen shader 0",
    "screen shader 1",
    "screen shader 2",
    "screen shader 3",
    "screen shader 4",
    "screen shader 5",
    "screen shader 6",
    "screen shader 7",
];
/// Slot `i`'s picture encoded back.
pub const ENCODE_STAGES: [&str; MOST_SCREEN_SHADERS] = [
    "screen shader 0 encode",
    "screen shader 1 encode",
    "screen shader 2 encode",
    "screen shader 3 encode",
    "screen shader 4 encode",
    "screen shader 5 encode",
    "screen shader 6 encode",
    "screen shader 7 encode",
];

/// Whether `name` is one of the screen shaders' stages.
pub fn is_screen_shader_stage(name: &str) -> bool {
    COPY_STAGES.contains(&name) || UNDER_STAGES.contains(&name) || DRAW_STAGES.contains(&name) || ENCODE_STAGES.contains(&name)
}

/// The copy's format: `behind`'s `SRGB8_ALPHA8`.
pub const SCREEN_COPY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// The draw's destination: the picture in light, blendable.
pub const SCREEN_LIGHT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// How the pass reads the copy through a binding with no tag sampler
/// (`scene_ldr_texture`): clamped and bilinear, as the game binds that
/// extern (Ares `submit_extern_texture`, `_render_method_extern_scene_ldr_texture`).
pub const SCREEN_COPY_SAMPLER: SamplerState = SamplerState::bilinear_clamp();

/// The sampler a pass binds the picture's copy with for texture `name`
/// (module doc): a parameter of the material's own (`textures`) samples
/// with its baked state, as the game sets the parameter's sampler before it
/// binds the extern surface; the rest with [`SCREEN_COPY_SAMPLER`].
pub fn picture_sampler(textures: &[Gen3Texture], name: &str) -> SamplerState {
    textures.iter().find(|texture| texture.uniform == name).map_or(SCREEN_COPY_SAMPLER, sampler_state)
}

/// The two targets the slots share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenShaderTargets {
    /// The picture's copy ([`SCREEN_COPY_FORMAT`]).
    pub copy: TargetRef,
    /// The draw's destination ([`SCREEN_LIGHT_FORMAT`]).
    pub light: TargetRef,
}

const SRGB_WGSL: &str = r#"
fn decode(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

fn encode(light: vec3<f32>) -> vec3<f32> {
    let l = clamp(light, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = l * 12.92;
    let high = 1.055 * pow(l, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(high, low, l <= vec3<f32>(0.0031308));
}
"#;

/// The copy: the picture turned over (its rows are OpenGL's), decoded, so
/// the sRGB target stores its bytes again.
pub fn copy_wgsl() -> String {
    format!(
        r#"@group(0) @binding(0) var input0: texture_2d<f32>;
{SRGB_WGSL}
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let size = vec2<i32>(textureDimensions(input0));
    let at = vec2<i32>(frag.xy);
    let picture = textureLoad(input0, vec2<i32>(at.x, size.y - 1 - at.y), 0);
    return vec4<f32>(decode(picture.rgb), picture.a);
}}
"#
    )
}

/// The under: the picture decoded, where it stands.
pub fn under_wgsl() -> String {
    format!(
        r#"@group(0) @binding(0) var input0: texture_2d<f32>;
{SRGB_WGSL}
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let picture = textureLoad(input0, vec2<i32>(frag.xy), 0);
    return vec4<f32>(decode(picture.rgb), picture.a);
}}
"#
    )
}

/// The encode: the light target encoded, as `FRAMEBUFFER_SRGB` writes it
/// (clamped to [0, 1]); alpha as it stands.
pub fn encode_wgsl() -> String {
    format!(
        r#"@group(0) @binding(0) var input0: texture_2d<f32>;
{SRGB_WGSL}
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let light = textureLoad(input0, vec2<i32>(frag.xy), 0);
    return vec4<f32>(encode(light.rgb), clamp(light.a, 0.0, 1.0));
}}
"#
    )
}

fn program(label: &'static str, source: String) -> ShaderStage {
    ShaderStage { label, source: StageSource::Wgsl(Arc::from(source)), entry: "fs_main".to_owned() }
}

/// The copy, under and encode programs.
pub fn screen_shader_programs() -> [ShaderStage; 3] {
    [program("screen shader copy", copy_wgsl()), program("screen shader under", under_wgsl()), program("screen shader encode", encode_wgsl())]
}

/// Slot `slot`'s four stages over `targets` (module doc), with `programs`
/// ([`screen_shader_programs`]).
pub fn slot_stages(slot: usize, targets: ScreenShaderTargets, programs: &[ShaderStage; 3]) -> [StageDesc; 4] {
    let full = |name: &'static str, program: &ShaderStage, input: TargetRef, color: TargetRef| StageDesc {
        name,
        kind: StageKind::FullScreen(program.id()),
        targets: TargetSet { color: vec![color], depth: None, inputs: vec![input] },
        ..StageDesc::default()
    };
    [
        full(COPY_STAGES[slot], &programs[0], TargetRef::Ldr, targets.copy),
        full(UNDER_STAGES[slot], &programs[1], TargetRef::Ldr, targets.light),
        StageDesc {
            name: DRAW_STAGES[slot],
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![targets.light], depth: None, inputs: Vec::new() },
            select: Select { tags: SCREEN_SHADER_TAGS, pass: PassFilter::All },
            entry: SCREEN_SHADER_ENTRIES[slot],
            order: DrawOrder::StateSorted,
            ..StageDesc::default()
        },
        full(ENCODE_STAGES[slot], &programs[2], targets.light, TargetRef::Ldr),
    ]
}

/// `slots` slots' stages into `frame` at `at` (after the composite), their
/// programs into its shaders; the index past the last stage put in (`at`
/// with none).
pub fn insert_slot_stages(frame: &mut FrameDesc, at: usize, slots: usize, targets: ScreenShaderTargets) -> usize {
    let slots = slots.min(MOST_SCREEN_SHADERS);
    if slots == 0 {
        return at;
    }
    let programs = screen_shader_programs();
    let stages: Vec<StageDesc> = (0..slots).flat_map(|slot| slot_stages(slot, targets, &programs)).collect();
    let count = stages.len();
    let at = at.min(frame.stages.len());
    frame.stages.splice(at..at, stages);
    frame.shaders.extend(programs);
    at + count
}

/// The state a screen shader's pass draws under: the method's blend as
/// `gen3_set_blend` sets it (colour, alpha unless the blend adds light: the
/// lit pass's [`pass_state`]), nothing culled, no depth.
pub fn screen_pass_state(blend: Gen3Blend) -> PassState {
    let mut state = pass_state(LIT, blend, true);
    state.depth_write = false;
    state
}

/// The corners of the triangle over the picture: Direct3D's clip space and
/// the game's texcoords (top down: `v` 0 at the picture's top).
pub const SCREEN_CORNERS: [([f32; 2], [f32; 2]); 3] = [([-1.0, -1.0], [0.0, 1.0]), ([3.0, -1.0], [2.0, 1.0]), ([-1.0, 3.0], [0.0, -1.0])];

/// One triangle over the picture in `layout` (a skinned vertex: the pass's
/// interface reads its attributes at their fixed locations), its position
/// and texcoord set, every other attribute 0 (a four-wide position's w 1).
pub fn screen_triangle_mesh(layout: &VertexLayout, material: MaterialId) -> Result<MeshDesc, String> {
    let at = |semantic: &str| -> Result<(u32, VertexFormat), String> {
        let location = blam_shade::hlsl::wgpu_layout::attribute_location(semantic).ok_or_else(|| format!("no location for {semantic}"))?;
        layout.attributes.iter().find(|attribute| attribute.location == location).map(|attribute| (attribute.offset, attribute.format)).ok_or_else(|| format!("the layout has no {semantic}"))
    };
    let (position, position_format) = at("POSITION0")?;
    let (texcoord, _) = at("TEXCOORD0")?;
    let stride = layout.stride as usize;
    let mut vertices = vec![0u8; stride * SCREEN_CORNERS.len()];
    for (index, (corner, uv)) in SCREEN_CORNERS.iter().enumerate() {
        let base = index * stride;
        let mut put = |offset: u32, values: &[f32]| {
            for (k, value) in values.iter().enumerate() {
                let start = base + offset as usize + k * 4;
                vertices[start..start + 4].copy_from_slice(&value.to_le_bytes());
            }
        };
        match position_format {
            VertexFormat::Float32x4 => put(position, &[corner[0], corner[1], 0.0, 1.0]),
            VertexFormat::Float32x3 => put(position, &[corner[0], corner[1], 0.0]),
            _ => put(position, &corner[..]),
        }
        put(texcoord, &uv[..]);
    }
    let points: Vec<[f32; 3]> = SCREEN_CORNERS.iter().map(|(corner, _)| [corner[0], corner[1], 0.0]).collect();
    Ok(MeshDesc {
        layout: layout.clone(),
        vertices: Arc::from(vertices),
        indices: Arc::from(vec![0u32, 1, 2]),
        parts: vec![MeshPart { index_start: 0, index_count: 3, material, kind: PartKind::Opaque, sort: None }],
        streams: Vec::new(),
        bounds: Aabb::from_points(points.iter().copied()),
    })
}

/// The vertex stage's screen transforms, which this file sets to the
/// identity (module doc: the GL preview's `screen.vert` reads `uv` itself).
const VERTEX_SCREEN_XFORMS: [&str; 5] = [
    "screenspace_sampler_xform",
    "screenspace_to_pixelspace_xform_vs",
    "screenspace_xform_vs",
    "k_vs_screen_screenspace_to_pixel_xform",
    "k_vs_screen_screenspace_xform",
];

/// Where the shader `material` stands in a frame's list `active` (each
/// frame-end shader's preview material and alpha, in order), if inside the
/// first `slots`: its first place and its alpha.
pub fn slot_of(material: usize, active: &[(Option<usize>, f32)], slots: usize) -> Option<(usize, f32)> {
    active.iter().take(slots.min(MOST_SCREEN_SHADERS)).enumerate().find(|(_, (own, _))| *own == Some(material)).map(|(slot, (_, alpha))| (slot, *alpha))
}

/// What one frame's draw of a screen shader reads.
#[derive(Debug, Clone, Default)]
struct ScreenDraw {
    /// Its place in this frame's list; `None`: not drawn.
    slot: Option<usize>,
    globals: HashMap<String, Gen3Value>,
    change_colors: [[f32; 3]; 4],
    time: f32,
    owner: u8,
    /// The material's function values with the falloff as `alpha`.
    functions: Option<FunctionValues>,
}

/// A `shader_screen` material: its translated `default` pass over the
/// triangle, answering the entry of its place in the frame's list.
pub struct ScreenShaderMaterial {
    /// The preview material it draws (the frame's screen shaders name it).
    pub material: usize,
    gen3: Arc<Gen3Material>,
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Vec<ShaderStage>,
    /// The picture's copy it reads (`behind`).
    copy: Mutex<TargetRef>,
    draw: Mutex<ScreenDraw>,
}

impl std::fmt::Debug for ScreenShaderMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScreenShaderMaterial").field("material", &self.material).field("blend", &self.gen3.blend).finish()
    }
}

impl ScreenShaderMaterial {
    /// Preview material `material` (`gen3`, the GL preview's) over
    /// `translated` (its `default` pass; `vertex` and `pixel` its stages'
    /// text), patched for `depth`, fed by `layout`, reading the copy at
    /// `copy`. Refused when the pass reads an attribute `layout` lacks.
    // What builds the pass: the material, the translation and its two texts, the vertex, the depth, the copy.
    #[allow(clippy::too_many_arguments)]
    pub fn new(material: usize, gen3: Arc<Gen3Material>, translated: &PassRef, vertex: &str, pixel: &str, layout: &VertexLayout, depth: DepthConvention, copy: TargetRef) -> Result<Self, String> {
        let interface = translated.interface.clone().ok_or("a screen pass without an interface")?;
        if let Some(missing) = interface.attributes.iter().find(|attribute| !layout.attributes.iter().any(|known| known.location == attribute.location)) {
            return Err(format!("the screen pass reads {} the triangle does not feed", missing.semantic));
        }
        let stage = |text: &str, kind: Stage| -> Result<ShaderStage, String> {
            let text = patch_stage(text, kind, depth)?;
            Ok(ShaderStage { label: "gen3 screen shader", source: StageSource::Glsl { source: Arc::from(text), fragment: kind == Stage::Pixel }, entry: "main".to_owned() })
        };
        let vertex = stage(vertex, Stage::Vertex)?;
        let pixel = stage(pixel, Stage::Pixel)?;
        let pass = PassRef { vertex: vertex.id(), fragment: Some(pixel.id()), layout: layout.id(), interface: Some(interface.clone()), state: screen_pass_state(gen3.blend) };
        Ok(Self { material, gen3, pass, interface, stages: vec![vertex, pixel], copy: Mutex::new(copy), draw: Mutex::new(ScreenDraw::default()) })
    }

    /// The copy it reads, where the frame keeps it.
    pub fn set_copy(&self, copy: TargetRef) {
        *self.copy.lock().unwrap_or_else(PoisonError::into_inner) = copy;
    }

    /// Every uniform its pass reads, by name.
    pub fn uniform_names(&self) -> Vec<&str> {
        self.interface.block.iter().flat_map(|block| block.members.iter().map(|member| member.name.as_str())).collect()
    }

    /// Its place in this frame's list `active` and its values: `global`
    /// answers the engine's globals (the GL preview's `FrameValues` for the
    /// game); the vertex stage's screen transforms are the identity (module
    /// doc). Whether it draws.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, active: &[(Option<usize>, f32)], slots: usize, global: impl Fn(&str) -> Option<Gen3Value>) -> bool {
        let Some((slot, alpha)) = slot_of(self.material, active, slots) else {
            self.draw.lock().unwrap_or_else(PoisonError::into_inner).slot = None;
            return false;
        };
        // A Reach texture's sampler LOD bias follows the picture's height
        // (`LodBias::at`); the globals give it as the viewport's.
        let height = match global("ps_global_viewport_res") {
            Some(Gen3Value::Floats(size)) => size[1].max(1.0) as u32,
            // Every game's frame values answer it; 720 moves nothing.
            _ => 720,
        };
        let globals = self
            .uniform_names()
            .into_iter()
            .filter_map(|name| {
                let value = if VERTEX_SCREEN_XFORMS.contains(&name) {
                    Some(Gen3Value::Floats([1.0, 1.0, 0.0, 0.0]))
                } else if name.ends_with(blam_sim::render_methods::render_method_types::LOD_BIAS_SUFFIX) {
                    let bias = blam_sim::render_methods::render_method_types::kept_lod_bias(&self.gen3.values, name).map_or(0.0, |bias| bias.at(height));
                    Some(Gen3Value::Floats([bias, 0.0, 0.0, 0.0]))
                } else {
                    global(name)
                };
                value.map(|value| (name.to_owned(), value))
            })
            .collect();
        // `screen_overlay`: the falloff as `alpha` over the material's own values.
        let mut functions = frame.function_values_of(self.material).cloned().unwrap_or_default();
        functions.insert("alpha".to_owned(), alpha);
        *self.draw.lock().unwrap_or_else(PoisonError::into_inner) = ScreenDraw {
            slot: Some(slot),
            globals,
            change_colors: frame.change_colors_of(self.material),
            time: frame.time,
            owner: frame.preview.materials.get(self.material).map_or(0, |material| material.object),
            functions: Some(functions),
        };
        true
    }

    fn answers(&self, entry: EntryName) -> bool {
        self.draw.lock().unwrap_or_else(PoisonError::into_inner).slot.is_some_and(|slot| SCREEN_SHADER_ENTRIES[slot] == entry)
    }

    /// `draw_pass`'s order: the change colour, the engine's globals, the
    /// material's own value, its animations over whichever won.
    fn value(&self, name: &str, draw: &ScreenDraw) -> Option<MemberValue> {
        let change_color = self.gen3.change_colors.iter().find(|(uniform, _)| uniform == name).map(|(_, channel)| {
            let [r, g, b] = draw.change_colors.get(*channel).copied().unwrap_or([1.0; 3]);
            Gen3Value::Floats([r, g, b, 1.0])
        });
        let mut value = change_color.or_else(|| draw.globals.get(name).cloned()).or_else(|| self.gen3.values.get(name).cloned()).or_else(|| crate::app::model_preview::gen3::materials::unbound_xform(name));
        for animation in self.gen3.animations.iter().filter(|animation| animation.uniform == name) {
            let mut slot = match value {
                Some(Gen3Value::Floats(slot)) => slot,
                _ => [0.0; 4],
            };
            animation.apply(&mut slot, draw.time, u16::from(draw.owner), draw.functions.as_ref());
            value = Some(Gen3Value::Floats(slot));
        }
        value.map(MemberValue::Value)
    }

    fn block_bytes(&self, block: &UniformBlock, draw: &ScreenDraw) -> Vec<u8> {
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            if let Some(value) = self.value(&member.name, draw) {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }

    /// The image a `FrameIndex` animation picks for `uniform`.
    fn animated_frame(&self, uniform: &str, draw: &ScreenDraw) -> Option<usize> {
        let count = self.gen3.textures.iter().find(|texture| texture.uniform == uniform).map_or(0, |texture| texture.frames.len());
        if count == 0 {
            return None;
        }
        self.gen3
            .animations
            .iter()
            .find(|animation| animation.writes == Gen3Animated::Frame && animation.uniform == uniform)
            .map(|animation| animation.frame(count, draw.time, u16::from(draw.owner), draw.functions.as_ref()))
    }

    /// Whether texture `name` reads the picture (`draw_pass`'s
    /// `SCENE_LDR_TEXTURE` and screen maps).
    fn reads_picture(&self, name: &str) -> bool {
        name == SCENE_LDR_TEXTURE || self.gen3.screen_maps.iter().any(|map| name.ends_with(map.as_str()))
    }
}

impl MaterialPasses for ScreenShaderMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        self.answers(entry).then(|| self.pass.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The pass's textures in binding order: the picture's copy for what
    /// reads the picture, else the material's own (the image an animation
    /// picks).
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        if !self.answers(entry) {
            return Vec::new();
        }
        let values = self.draw.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let copy = *self.copy.lock().unwrap_or_else(PoisonError::into_inner);
        let mut bindings: Vec<_> = self.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        bindings
            .iter()
            .map(|binding| {
                if self.reads_picture(&binding.name) {
                    return MaterialTexture::frame(copy, picture_sampler(&self.gen3.textures, &binding.name));
                }
                let (key, source, sampler) = material_texture(&self.gen3, &binding.name, binding.kind, self.animated_frame(&binding.name, &values));
                MaterialTexture { key, sampler, source }
            })
            .collect()
    }

    /// The block after the executor's header (which the patched block
    /// declares first).
    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = draw;
        if !self.answers(entry) {
            return Vec::new();
        }
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let values = self.draw.lock().unwrap_or_else(PoisonError::into_inner).clone();
        self.block_bytes(block, &values)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// `material` and its triangle into `scene` (`layout`'s vertex): the
/// instance, at the identity, tagged [`SCREEN_SHADER_TAGS`].
pub fn attach_screen_shader(scene: &mut Scene, material: Arc<ScreenShaderMaterial>, layout: &VertexLayout) -> Result<u32, String> {
    let id = MaterialId(scene.materials.len() as u32);
    let mesh = screen_triangle_mesh(layout, id)?;
    scene.materials.push(MaterialEntry { passes: material });
    scene.meshes.push(MeshEntry { desc: mesh });
    scene.instances.push(Instance {
        mesh: MeshId(scene.meshes.len() as u32 - 1),
        transform: IDENTITY_TRANSFORM,
        lighting: InstanceLighting::None,
        cubemap: None,
        fade: FadeRange::default(),
        cluster: None,
        tags: SCREEN_SHADER_TAGS,
        pick: PickId::NONE,
    });
    Ok(scene.instances.len() as u32 - 1)
}

/// The preview materials a frame's screen shaders draw with
/// (`add_screen_shader_materials`: `rmss`, no batch), in index order.
pub(in crate::app::model_preview) fn screen_shader_materials(frame: &ModelGpuFrame) -> Vec<usize> {
    let group = u32::from_be_bytes(*b"rmss");
    frame.preview.materials.iter().enumerate().filter(|(_, material)| material.shader_group == group).map(|(index, _)| index).collect()
}

/// A frame's frame-end shaders, as [`slot_of`] reads them.
pub fn frame_end_list(shaders: &[Gen3ScreenShader]) -> Vec<(Option<usize>, f32)> {
    shaders.iter().filter(|shader| shader.at_frame_end()).map(|shader| (shader.material, shader.alpha)).collect()
}

/// A frame's screen shaders, built and placed (either game: the caller's
/// translation).
pub struct ScreenShaders {
    pub materials: Vec<(Arc<ScreenShaderMaterial>, u32)>,
    /// The slots the frame carries: the materials the preview has (at most
    /// eight), drawn or not.
    pub slots: usize,
    visible: Mutex<Vec<(u32, f32)>>,
    /// The shaders of the last bake no material drew (refused, or past the
    /// slots).
    undrawn: Mutex<usize>,
    pub notes: Vec<String>,
}

impl ScreenShaders {
    /// Each of `frame`'s screen shader materials built by `build` (preview
    /// index, its GL material → the material) and attached to `scene` on
    /// `layout`; none without any.
    pub(in crate::app::model_preview) fn build(scene: &mut Scene, frame: &ModelGpuFrame, layout: &VertexLayout, mut build: impl FnMut(usize, Arc<Gen3Material>) -> Result<ScreenShaderMaterial, String>) -> Option<Self> {
        let indices = screen_shader_materials(frame);
        if indices.is_empty() {
            return None;
        }
        let mut notes = Vec::new();
        let mut materials = Vec::new();
        for index in &indices {
            let path = frame.preview.materials.get(*index).map_or("", |material| material.shader_path.as_str());
            let gen3 = frame.textures.as_ref().and_then(|textures| textures.get(*index)).and_then(|texture| texture.gen3.clone());
            let Some(gen3) = gen3 else {
                notes.push(format!("{path}: screen shader not drawn: no GL material"));
                continue;
            };
            let made = build(*index, gen3).and_then(|material| {
                let material = Arc::new(material);
                attach_screen_shader(scene, material.clone(), layout).map(|instance| (material, instance))
            });
            match made {
                Ok(made) => materials.push(made),
                Err(why) => notes.push(format!("{path}: screen shader not drawn: {why}")),
            }
        }
        notes.push(format!("screen shaders: {} of {} built", materials.len(), indices.len()));
        Some(Self { materials, slots: indices.len().min(MOST_SCREEN_SHADERS), visible: Mutex::new(Vec::new()), undrawn: Mutex::new(0), notes })
    }

    /// Slots with no material in them (the stage tests).
    #[cfg(test)]
    pub(in crate::app::model_preview) fn with_slots(slots: usize) -> Self {
        Self { materials: Vec::new(), slots: slots.min(MOST_SCREEN_SHADERS), visible: Mutex::new(Vec::new()), undrawn: Mutex::new(0), notes: Vec::new() }
    }

    /// Each material placed for `shaders` (this frame's, from
    /// `gen3_screen_settings`), `global` answering the engine's globals.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, shaders: &[Gen3ScreenShader], global: impl Fn(&str) -> Option<Gen3Value>) {
        let active = frame_end_list(shaders);
        let mut visible = Vec::new();
        let mut drawn = 0usize;
        for (material, instance) in &self.materials {
            if material.bake(frame, &active, self.slots, &global) {
                visible.push((*instance, 1.0));
                drawn += 1;
            }
        }
        *self.undrawn.lock().unwrap_or_else(PoisonError::into_inner) = active.len().saturating_sub(drawn);
        *self.visible.lock().unwrap_or_else(PoisonError::into_inner) = visible;
    }

    /// The triangles the last bake draws.
    pub fn instances(&self) -> Vec<(u32, f32)> {
        self.visible.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The last bake's frame-end shaders no material drew.
    pub fn undrawn(&self) -> usize {
        *self.undrawn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The slots' stages into `frame` at `at`, reading `targets` (each
    /// material told where the copy is); the index past them.
    pub fn insert_stages(&self, frame: &mut FrameDesc, at: usize, targets: ScreenShaderTargets) -> usize {
        for (material, _) in &self.materials {
            material.set_copy(targets.copy);
        }
        insert_slot_stages(frame, at, self.slots, targets)
    }
}

/// A Halo 3 or ODST object's screen shaders (ODST's `shader effect`; Halo
/// 3's definitions have none): each `rmss` material's `default` pass
/// translated by [`Halo3Shaders`] on the skinned vertex
/// ([`skinned_layout`]), read with `reference shaders` applied where the
/// kit's rules say (`reach_read_method`, which is the gen3 reader's).
pub struct Halo3ScreenShaders {
    pub shaders: ScreenShaders,
}

impl Halo3ScreenShaders {
    /// `frame`'s screen shaders in `scene`; none without any.
    pub(in crate::app::model_preview) fn attach(source: &TagSource, shaders: &mut Halo3Shaders, scene: &mut Scene, frame: &ModelGpuFrame, depth: DepthConvention) -> Option<Self> {
        let reader = TagReader::new(source);
        let group = u32::from_be_bytes(*b"rmss");
        let layout = skinned_layout();
        let built = ScreenShaders::build(scene, frame, &layout, |index, gen3| {
            let path = frame.preview.materials.get(index).map(|material| material.shader_path.clone()).unwrap_or_default();
            let method = reach_read_method(&reader, &path, "shader_screen", group)?;
            let definition = shaders.definition(&method.definition_path).ok_or_else(|| format!("{} did not read", method.definition_path))?;
            let options: Vec<usize> = method.options.iter().map(|option| (*option).max(0) as usize).collect();
            let groups = sampler_groups(&gen3);
            let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
            let pass = shaders.method_pass(&definition, &options, "default", Halo3Vertex::Skinned, &states)?;
            let vertex = shaders.stage(pass.vertex).map(|stage| stage.source.clone()).ok_or("the vertex stage was not kept")?;
            let pixel = pass.fragment.and_then(|id| shaders.stage(id)).map(|stage| stage.source.clone()).ok_or("the pixel stage was not kept")?;
            // The copy's place is set with the stages (`insert_stages`).
            ScreenShaderMaterial::new(index, gen3, &pass, &vertex, &pixel, &layout, depth, TargetRef::Ldr)
        })?;
        Some(Self { shaders: built })
    }

    /// The materials placed for this frame's `shaders`, with Halo 3's
    /// globals (`plain_frame_values`, the GL preview's `FrameValues` for
    /// Halo 3 and ODST) at `size`.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, shaders: &[Gen3ScreenShader], size: [u32; 2]) {
        let size = size.map(|side| side as i32);
        self.shaders.bake(frame, shaders, |name| plain_frame_values(frame, name, size, 0.0));
    }

    /// The slots' stages after the composite of `desc` (the copy and light
    /// targets appended to its own); the index past them, or after the
    /// composite with no slot.
    pub fn insert_stages(&self, desc: &mut FrameDesc) -> usize {
        let at = desc.stages.iter().position(|stage| stage.name == "composite").map_or(desc.stages.len(), |at| at + 1);
        if self.shaders.slots == 0 {
            return at;
        }
        let copy = TargetRef::Frame(desc.targets.len() as u32);
        desc.targets.push(TargetDesc { name: "screen shader copy", format: SCREEN_COPY_FORMAT, size: None });
        let light = TargetRef::Frame(desc.targets.len() as u32);
        desc.targets.push(TargetDesc { name: "screen shader light", format: SCREEN_LIGHT_FORMAT, size: None });
        self.shaders.insert_stages(desc, at, ScreenShaderTargets { copy, light })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("the WGSL validates");
    }

    /// The copy, under and encode programs validate; a broken one does not
    /// (the control).
    #[test]
    fn the_screen_shader_programs_validate() {
        for source in [copy_wgsl(), under_wgsl(), encode_wgsl()] {
            validate(&source);
        }
        let broken = copy_wgsl().replace("decode(picture.rgb)", "decode(picture)");
        assert!(naga::front::wgsl::parse_str(&broken).is_err() || naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&naga::front::wgsl::parse_str(&broken).unwrap()).is_err());
    }

    fn decode(c: f32) -> f32 {
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }

    fn encode(l: f32) -> f32 {
        let l = l.clamp(0.0, 1.0);
        if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
    }

    /// Every byte decoded and encoded again (the copy into the sRGB target,
    /// the under and the encode with nothing drawn) comes back as it was:
    /// an empty slot leaves the picture alone. The control: a round trip in
    /// half the precision would not.
    #[test]
    fn the_srgb_round_trip_keeps_every_byte() {
        for byte in 0..=255u8 {
            let back = (encode(decode(f32::from(byte) / 255.0)) * 255.0).round() as u8;
            assert_eq!(back, byte, "byte {byte}");
        }
        let coarse = (0..=255u8).filter(|byte| {
            let light = (decode(f32::from(*byte) / 255.0) * 255.0).round() / 255.0;
            (encode(light) * 255.0).round() as u8 != *byte
        });
        assert!(coarse.count() > 10, "quantising the light to 8 bits loses bytes");
    }

    /// A shader takes the place it stands at in the frame's list, its
    /// first when it stands twice, and none past the slots or absent (the
    /// controls).
    #[test]
    fn a_shader_takes_its_place_in_the_list() {
        let active = [(Some(7), 0.25), (Some(3), 1.0), (None, 0.5), (Some(7), 0.75)];
        assert_eq!(slot_of(3, &active, 8), Some((1, 1.0)));
        assert_eq!(slot_of(7, &active, 8), Some((0, 0.25)), "its first place");
        assert_eq!(slot_of(3, &active, 1), None, "past the slots");
        assert_eq!(slot_of(9, &active, 8), None, "not in the list");
    }

    /// Two slots after the composite, each copy, under, draw, encode, the
    /// draw on the light target at its own entry, the copy reading the
    /// picture; the programs added once. The control: no slot adds nothing.
    #[test]
    fn the_slots_follow_the_composite() {
        let stage = |name| StageDesc { name, ..StageDesc::default() };
        let base = || FrameDesc { stages: vec![stage("transparents"), stage("composite"), stage("blur")], ..FrameDesc::default() };
        let targets = ScreenShaderTargets { copy: TargetRef::Frame(3), light: TargetRef::Frame(4) };
        let mut frame = base();
        let end = insert_slot_stages(&mut frame, 2, 2, targets);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(
            names,
            ["transparents", "composite", COPY_STAGES[0], UNDER_STAGES[0], DRAW_STAGES[0], ENCODE_STAGES[0], COPY_STAGES[1], UNDER_STAGES[1], DRAW_STAGES[1], ENCODE_STAGES[1], "blur"]
        );
        assert_eq!(end, 10);
        assert_eq!(frame.shaders.len(), 3);
        assert_eq!(frame.stages[2].targets.inputs, [TargetRef::Ldr]);
        assert_eq!(frame.stages[2].targets.color, [targets.copy]);
        assert_eq!(frame.stages[4].entry, SCREEN_SHADER_ENTRIES[0]);
        assert_eq!(frame.stages[8].entry, SCREEN_SHADER_ENTRIES[1]);
        assert_eq!(frame.stages[4].targets.color, [targets.light]);
        assert!(frame.stages[4].targets.depth.is_none());
        assert_eq!(frame.stages[5].targets.color, [TargetRef::Ldr]);
        assert!(is_screen_shader_stage(DRAW_STAGES[1]) && !is_screen_shader_stage("composite"));
        let mut plain = base();
        assert_eq!(insert_slot_stages(&mut plain, 2, 0, targets), 2);
        assert_eq!(plain.stages.len(), 3);
        assert!(plain.shaders.is_empty());
    }

    /// The triangle covers the clip square, its texcoord 0 at the top
    /// (clip y 1) and 1 at the bottom, at the layout's offsets, for Halo 3's
    /// three-wide position and Reach's four-wide one. The control: a layout
    /// without a texcoord is refused.
    #[test]
    fn the_triangle_carries_the_games_texcoords() {
        let read = |mesh: &MeshDesc, vertex: usize, offset: u32| -> f32 {
            let start = vertex * mesh.layout.stride as usize + offset as usize;
            f32::from_le_bytes(mesh.vertices[start..start + 4].try_into().unwrap())
        };
        for layout in [skinned_layout(), crate::app::model_preview::next::games::reach::materials::reach_skinned_layout()] {
            let mesh = screen_triangle_mesh(&layout, MaterialId(2)).unwrap();
            let position = layout.attributes.iter().find(|a| a.location == blam_shade::hlsl::wgpu_layout::attribute_location("POSITION0").unwrap()).unwrap().offset;
            let texcoord = layout.attributes.iter().find(|a| a.location == blam_shade::hlsl::wgpu_layout::attribute_location("TEXCOORD0").unwrap()).unwrap().offset;
            assert_eq!(mesh.vertices.len(), 3 * layout.stride as usize);
            for (vertex, (corner, uv)) in SCREEN_CORNERS.iter().enumerate() {
                assert_eq!([read(&mesh, vertex, position), read(&mesh, vertex, position + 4)], *corner);
                assert_eq!([read(&mesh, vertex, texcoord), read(&mesh, vertex, texcoord + 4)], *uv);
                // v runs from 0 at the top (y 1) to 1 at the bottom (y -1).
                assert!((uv[1] - (1.0 - corner[1]) / 2.0).abs() < 1e-6);
            }
            assert_eq!(mesh.parts[0].material, MaterialId(2));
        }
        let no_texcoord = VertexLayout { stride: 12, attributes: vec![skinned_layout().attributes[0]] };
        assert!(screen_triangle_mesh(&no_texcoord, MaterialId(0)).is_err());
    }

    /// `olde_timey`'s and `eerie`'s picture-reading parameters as the kit
    /// bakes them (`base_single`/`detail_a`/`warp_simple` rmop defaults:
    /// bilinear, wrap; `olde_timey`'s `base_map` and `detail_map_a` flag
    /// their address mirror, its `warp_map` clamp).
    fn orb_textures(olde_timey: bool) -> Vec<Gen3Texture> {
        use blam_sim::bitmaps::bitmap_images::Image;
        use blam_sim::bitmaps::bitmap_images::ImageTexels;
        use blam_sim::bitmaps::bitmap_images::Sampler;
        use blam_sim::bitmaps::bitmap_texels::TextureImage;
        use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};
        let image = || Arc::new(Image::Flat(TextureImage { rgba: Arc::new(vec![0; 4].into()), width: 1, height: 1, repeat_x: true, repeat_y: true, scale: [1.0, 1.0] }));
        let sampled = |name: &str, address: BitmapAddressMode| {
            Gen3Texture::sampled(name, image(), ImageTexels::Linear, None, Some(Sampler { address: [address; 2], filter: BitmapFilterMode::Bilinear, mips: [None; 2] }))
        };
        let (base, detail, warp) =
            if olde_timey { (BitmapAddressMode::Mirror, BitmapAddressMode::Mirror, BitmapAddressMode::Clamp) } else { (BitmapAddressMode::Wrap, BitmapAddressMode::Wrap, BitmapAddressMode::Wrap) };
        vec![sampled("UserParameterTexture_warp_map", warp), sampled("UserParameterTexture_base_map", base), sampled("UserParameterTexture_detail_map_a", detail)]
    }

    /// What the executor binds for each texture of `textures` (in binding
    /// order) when `bound` gives each binding's own sampler: the textures are
    /// grouped into slots by equal baked state (`sampler_groups`), and a slot
    /// takes its first member's sampler (`executor.rs`).
    fn slot_samplers(textures: &[Gen3Texture], bound: impl Fn(&Gen3Texture) -> SamplerState) -> Vec<(SamplerState, SamplerState)> {
        let states: Vec<SamplerState> = textures.iter().map(sampler_state).collect();
        textures
            .iter()
            .enumerate()
            .map(|(at, texture)| {
                let first = states.iter().position(|state| *state == states[at]).expect("its own state");
                (bound(texture), bound(&textures[first]))
            })
            .collect()
    }

    /// The picture's copy samples with its parameter's baked sampler (the
    /// game's: `render_method_submit_volatile_per_shader` sets it before the
    /// extern surface), so every member of a sampler slot binds the sampler
    /// it asks for, for both orbs. A binding the material has not
    /// (`scene_ldr_texture`) keeps the copy's point sampler. The control: the
    /// fixed point sampler for the copy (round 5) gave `olde_timey`'s
    /// `detail_map_a` the copy's point sampler and `eerie`'s copy the warp
    /// map's bilinear one (switch-failures-6).
    #[test]
    fn the_picture_samples_with_its_parameters_sampler() {
        let reads_picture = |texture: &Gen3Texture| texture.uniform.ends_with("base_map");
        for olde_timey in [true, false] {
            let textures = orb_textures(olde_timey);
            let base = &textures[1];
            assert_eq!(picture_sampler(&textures, &base.uniform), sampler_state(base));
            assert_eq!(picture_sampler(&textures, &base.uniform).filter, Filter::Bilinear, "the game filters the picture as the parameter says");
            let fixed = slot_samplers(&textures, |texture| if reads_picture(texture) { picture_sampler(&textures, &texture.uniform) } else { sampler_state(texture) });
            assert!(fixed.iter().all(|(asked, bound)| asked == bound), "olde_timey {olde_timey}: {fixed:?}");
            let round5 = SamplerState { address: [wgpu::AddressMode::Repeat; 3], filter: Filter::Point, anisotropy: 1, border: None, lod: [None; 2] };
            let old = slot_samplers(&textures, |texture| if reads_picture(texture) { round5 } else { sampler_state(texture) });
            assert!(old.iter().any(|(asked, bound)| asked != bound), "olde_timey {olde_timey}: the round-5 copy sampler shared its slot");
        }
        // `olde_timey`: the scratches shared the copy's slot, after it.
        let textures = orb_textures(true);
        assert_eq!(sampler_state(&textures[1]), sampler_state(&textures[2]));
        assert_ne!(sampler_state(&textures[0]), sampler_state(&textures[1]));
        assert_eq!(picture_sampler(&textures, SCENE_LDR_TEXTURE), SCREEN_COPY_SAMPLER, "no tag sampler: the copy's own");
    }

    /// The pass's state is the method's blend with no depth written and
    /// nothing culled; a blend that adds light keeps the picture's alpha
    /// (`gen3_set_blend`'s mask), an opaque one writes it.
    #[test]
    fn the_pass_blends_as_gen3_set_blend() {
        let opaque = screen_pass_state(Gen3Blend::Opaque);
        assert!(!opaque.depth_write);
        assert_eq!(opaque.write_mask[0], wgpu::ColorWrites::ALL.bits() as u8);
        let additive = screen_pass_state(Gen3Blend::Additive);
        assert_eq!(additive.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert_ne!(screen_pass_state(Gen3Blend::AlphaBlend).blend[0], opaque.blend[0]);
    }
}

/// The Halo 3/ODST screen shader gate (macOS, the GL oracle). ODST's only
/// objects whose effects carry a `shader_screen` at rest are its player
/// bipeds (`odst_recon`'s `vision_mode` effect, attachment 1): its
/// definitions `vision_duration` (VISR, `flashlight_intensity`),
/// `vision_noise` (`fx\screen_fx\screen_shaders\vision_mode`, the same
/// input), `odst_damage_stamina` and `odst_damage_health`
/// (`vision_mode_damage` / `_health`, by those functions, ranged by
/// `flashlight_intensity`). VISR's outline is not on the object frame, so
/// the case keeps the flashlight off and forces `odst_damage_stamina` to 1:
/// `vision_mode_damage` draws with no VISR. Halo 3's definitions name no
/// shader (nothing to gate). The pixels our stages change must match the GL
/// picture where they changed, and the frame without them must not; the
/// whole picture at 98 % of drawn pixels; the turned camera must fail.
#[cfg(all(test, target_os = "macos"))]
mod gate {
    use super::super::object_features::{Halo3ObjectFeatures, halo3_featured_object_frame, halo3_frame_lights};
    use super::super::object_frame::halo3_object_scene_with;
    use super::super::object_screen::{Halo3ScreenEffects, add_screen_stages};
    use super::*;
    use blam_sim::models::model_features::paths::{ANTENNAS, GEN3_CHEAP_EMITTERS, GEN3_FLARES, GEN3_LIGHT_VOLUMES, GEN3_STRIPS, H3_LIGHTS, PARTICLES};
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shot_frame};
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use crate::app::model_preview::next::games::halo3::materials::Halo3MaterialExtras;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::harness::device;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::FrameStats;
    use blam_render::render::run_frame;
    use crate::core::game::GameId;

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;
    const STAGE_PIXELS: usize = 200;

    fn matches(a: &[u8], b: &[u8]) -> bool {
        a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE)
    }

    fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> f64 {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut union, mut matched) = (0usize, 0usize);
        for (a, b) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()) {
            if drawn(a) || drawn(b) {
                union += 1;
                matched += usize::from(matches(a, b));
            }
        }
        matched as f64 / union.max(1) as f64
    }

    /// The object of `frame` through the featured frame as the host draws
    /// it (the screen sampled, its composite settings, the blur), with the
    /// screen shaders when `shaders` (turned 0.3 rad when asked): the
    /// picture, the stats and notes.
    fn ours(source: &TagSource, gpu: &Gpu, frame: &ModelGpuFrame, shaders_on: bool, turned: bool) -> Result<(Vec<u8>, FrameStats, Vec<String>), String> {
        let mut shaders = Halo3Shaders::new(source);
        let mut built = halo3_object_scene_with(source, frame, &mut shaders, DepthConvention::GlFixup, Halo3MaterialExtras::FEATURED)?;
        let attached = if shaders_on { Halo3ScreenShaders::attach(source, &mut shaders, &mut built.scene, frame, DepthConvention::GlFixup) } else { None };
        let mut notes: Vec<String> = attached.iter().flat_map(|own| own.shaders.notes.iter().cloned()).collect();
        let screen = Halo3ScreenEffects::with_shaders(attached);
        let mut shown = frame.clone();
        if turned {
            shown.camera.yaw += 0.3;
        }
        let lights = halo3_frame_lights(&shown);
        screen.sample(&shown);
        screen.bake_shaders(&shown, SHOT_SIZE);
        built.bake_lit(&shown, SHOT_SIZE, &lights);
        notes.push(format!("frame-end screen shaders undrawn: {}", screen.screen_shaders()));
        let features = Halo3ObjectFeatures { particles: false, ..Halo3ObjectFeatures::of(&built, &shown, lights.len()) };
        let mut desc = halo3_featured_object_frame(&features, &screen.composite_settings(), shown.background, SHOT_SIZE);
        screen.add_shader_stages(&mut desc);
        add_screen_stages(&mut desc, screen.blur());
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let mut visible: VisibleSet = built.visible();
        visible.instances.extend(screen.shader_instances());
        let view = View::of_orbit(&shown.camera, SHOT_SIZE);
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &desc, &built.scene, &visible, &mut caches, &view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        let (pixels, stats) = last.expect("at least one round");
        Ok((pixels, stats, notes))
    }

    #[test]
    fn odst_object_screen_shaders_match_the_gl_preview() {
        let name = "odst_object_screen_shaders_match_the_gl_preview";
        let Some(source) = kit_source(GameId::Halo3Odst) else {
            eprintln!("{name}: kit skipped (no ODST kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(name) else {
            return;
        };
        let cases = [("objects\\characters\\odst_recon\\odst_recon", "biped")];
        let mut failures = Vec::new();
        let mut gated = 0usize;
        for (model, kind) in cases {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::Halo3Odst);
            options.no_prt = true;
            options.dropped = [PARTICLES, ANTENNAS, GEN3_CHEAP_EMITTERS, GEN3_FLARES, GEN3_LIGHT_VOLUMES, GEN3_STRIPS, H3_LIGHTS].map(str::to_owned).into();
            options.forced = vec![("odst_damage_stamina".to_owned(), 1.0), ("flashlight_intensity".to_owned(), 0.0)];
            let frame = shot_frame(&source, &shot, &options).frame;
            let (with, stats, notes) = match ours(&source, gpu, &frame, true, false) {
                Ok(drawn) => drawn,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            let gl = golden_pixels("odst_object_screen_shaders", &shot, &options, &with);
            let Ok((without, _, _)) = ours(&source, gpu, &frame, false, false) else { continue };
            let Ok((turned, _, _)) = ours(&source, gpu, &frame, true, true) else { continue };
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let drawn = drawn_match(&gl, &with, background);
            let turned = drawn_match(&gl, &turned, background);
            let (mut changed, mut on_matched, mut off_matched) = (0usize, 0usize, 0usize);
            for ((a, b), g) in with.as_chunks::<4>().0.iter().zip(without.as_chunks::<4>().0.iter()).zip(gl.as_chunks::<4>().0.iter()) {
                if !matches(a, b) {
                    changed += 1;
                    on_matched += usize::from(matches(a, g));
                    off_matched += usize::from(matches(b, g));
                }
            }
            eprintln!(
                "NOTE {name} {model}: {} draws, {} failed, errors {:?}; drawn match {:.2}%; stage pixels {changed}: with matches GL at {on_matched}, without at {off_matched}; turned {:.2}%; {}",
                stats.draws,
                stats.pipelines_failed,
                stats.errors,
                100.0 * drawn,
                100.0 * turned,
                notes.join("; ")
            );
            if stats.draws == 0 || stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} draws, {} pipelines failed: {:?}", stats.draws, stats.pipelines_failed, stats.errors));
            }
            if !notes.iter().any(|note| note.ends_with("undrawn: 0")) {
                failures.push(format!("{model}: a frame-end screen shader was left undrawn ({})", notes.join("; ")));
            }
            if changed < STAGE_PIXELS {
                eprintln!("NOTE {name} {model}: the screen shaders change only {changed} pixels here: not shown by this object");
                continue;
            }
            gated += 1;
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * turned));
            }
            if on_matched * 2 < changed {
                failures.push(format!("{model}: with the screen shaders only {on_matched} of the {changed} pixels they change match GL"));
            }
            if off_matched * 2 >= changed {
                failures.push(format!("{model}: without the screen shaders {off_matched} of the {changed} pixels they change still match GL: the gate cannot see them"));
            }
        }
        if gated == 0 {
            failures.push(format!("{name}: no kit object shows a screen shader: the gate checks nothing"));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
