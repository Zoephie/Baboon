//! Halo 2's full-screen passes that ship no source (fog, bloom, gamma), on
//! the wgpu renderer (H2-B): the pixel shaders H2-X's translator finds in the
//! user's kit executables (`core::dxbc`: `Library` by role, WGSL out),
//! re-bound to the renderer's convention, with the engine's own full-screen
//! vertex side written here.
//!
//! - **Bindings.** The translator puts a shader's resources in one group; the
//!   executor's standard layout keeps the block in group 0 (binding 0,
//!   dynamic offset) and textures and samplers in group 1 (texture `k` at
//!   `2k`, its sampler at `2k + 1`). [`remap`] moves each `t<n>` to the next
//!   texture place in declaration order and each `s<n>` beside the texture of
//!   its slot (else to a free place), and keeps `cb0` at group 0 binding 0.
//!   A shader with another constant buffer, or more samplers than textures,
//!   is refused.
//! - **Vertex side** (`rasterizer_fullscreen_pass_draw` `M 0x945310`,
//!   3-h2-carryover §1.4): four corners `c` in {0,1}², position
//!   `(2c.x − 1, 1 − 2c.y, z, 1)`, white colours, and each texture
//!   coordinate an affine function of the corner, `A·c.x + B·c.y + K`
//!   ([`ScreenCoord`]): the screen UV, the half-texel UV, or a constant
//!   (the fog's depth scale and offset). The vertex stage reads them past the
//!   pixel shader's `cb0` rows in the same block, which [`H2ScreenMaterial`]
//!   writes whole (`draw_block`).
//! - **Draws.** A screen pass is a material on one part of the screen quad
//!   ([`screen_quad`]), tagged [`H2_SCREEN`], drawn by a stage whose own
//!   visible set names the quad (the quad is not culled with the scene).

use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};

use blam_tags::bitmap::SubresourceOrder;

use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_render::cache::texture_cache::OwnedTexture;
use blam_render::cache::texture_cache::TextureKey;
use blam_render::cache::texture_cache::TextureSource;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::TextureKind;
use blam_sim::math::bounds::Aabb;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_shade::dxbc::reflect::ConstantBuffer;
use blam_shade::dxbc::wgsl::Translation;
use blam_shade::dxbc::{Bindings, Library, Role};
use blam_shade::interface::{
    Attribute, SamplerBinding, TextureBinding, TextureKind as InterfaceTextureKind, UniformBlock, ValueType, WgpuInterface, sampler_binding,
    texture_binding,
};

/// The tag of the screen quad's instance ([`DrawableTags::SCREEN`]).
pub const H2_SCREEN: DrawableTags = DrawableTags::SCREEN;

/// Where the translator first puts textures and samplers, out of the way of
/// `cb0` (binding 0), before [`remap`] moves them.
const TRANSLATED: Bindings = Bindings { group: 0, constant_buffer_base: 0, texture_base: 64, sampler_base: 96 };

/// The texture coordinates a full-screen pass writes (`TEXCOORD0..7`).
pub const SCREEN_COORDS: usize = 8;

/// One texture coordinate of a full-screen pass: `a·c.x + b·c.y + k`, `w`
/// 1, for the corner `c` in {0,1}².
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ScreenCoord {
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub k: [f32; 3],
}

impl ScreenCoord {
    /// The "screen UV" (`M 0x9459E0`) of a full-viewport pass: the corner
    /// itself, no half-texel offset.
    pub const fn screen() -> Self {
        Self { a: [1.0, 0.0, 0.0], b: [0.0, 1.0, 0.0], k: [0.0; 3] }
    }

    /// The "half-texel UV" (`M 0x9457A0`) of a `width`×`height` viewport.
    pub fn half_texel(width: u32, height: u32) -> Self {
        Self { a: [1.0, 0.0, 0.0], b: [0.0, 1.0, 0.0], k: [0.5 / width.max(1) as f32, 0.5 / height.max(1) as f32, 0.0] }
    }

    /// The game's half-texel UV (`M 0x9457A0`: `corner + 0.5 / bounds`,
    /// the bounds a `width`×`height` viewport) as this renderer's targets
    /// hold it (S4-H2). The game's rows run top-down, so its `+½` texel in
    /// v reaches half a row toward the picture's bottom; the targets here
    /// keep GL's rows (bottom-up: every shader turns y, `camera/projection.rs`
    /// finding 7) while a screen pass maps memory rows onto UV rows, so the
    /// same half row toward the bottom is `−½` in v. u is unturned.
    pub fn half_texel_turned(width: u32, height: u32) -> Self {
        Self { a: [1.0, 0.0, 0.0], b: [0.0, 1.0, 0.0], k: [0.5 / width.max(1) as f32, -0.5 / height.max(1) as f32, 0.0] }
    }

    /// The same value at every corner.
    pub const fn constant(k: [f32; 3]) -> Self {
        Self { a: [0.0; 3], b: [0.0; 3], k }
    }

    /// Its value at corner `c`.
    #[cfg(test)]
    pub fn at(&self, c: [f32; 2]) -> [f32; 3] {
        std::array::from_fn(|i| self.a[i] * c[0] + self.b[i] * c[1] + self.k[i])
    }
}

/// The vertex side's values: the texture coordinates and the clip depth
/// (`z = 1`, far, which reversed depth stores as 0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenVertex {
    pub coords: [ScreenCoord; SCREEN_COORDS],
    pub depth: f32,
}

impl Default for ScreenVertex {
    /// Every coordinate the screen UV, at the far plane.
    fn default() -> Self {
        Self { coords: [ScreenCoord::screen(); SCREEN_COORDS], depth: 0.0 }
    }
}

impl ScreenVertex {
    /// Bytes past the pixel shader's rows: 24 rows of coordinates, a row
    /// holding the depth.
    pub const BYTES: usize = (SCREEN_COORDS * 3 + 1) * 16;

    /// The block's vertex-side bytes ([`Self::BYTES`]).
    pub fn bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(Self::BYTES);
        let mut row = |values: [f32; 3], w: f32| {
            for value in values.into_iter().chain([w]) {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        };
        for coord in &self.coords {
            row(coord.a, 0.0);
            row(coord.b, 0.0);
            row(coord.k, 0.0);
        }
        row([self.depth, 0.0, 0.0], 0.0);
        bytes
    }
}

/// The vertex stage of a pass whose pixel shader reads `rows` rows of `cb0`
/// (see the module doc): its block is those rows, then [`ScreenVertex`].
pub fn screen_vertex_stage(rows: u32) -> ShaderStage {
    let pad = if rows > 0 { format!("    pixel_rows: array<vec4<f32>, {rows}>,\n") } else { String::new() };
    let mut outputs = String::new();
    let mut writes = String::new();
    for n in 0..SCREEN_COORDS {
        let _ = writeln!(outputs, "    @location({}) tc{n}: vec4<f32>,", 3 + n);
        let _ = writeln!(writes, "    out.tc{n} = coord({n}u, v.corner);");
    }
    let source = format!(
        r#"struct ScreenBlock {{
{pad}    coords: array<vec4<f32>, {coord_rows}>,
    misc: vec4<f32>,
}}
@group(0) @binding(0) var<uniform> screen: ScreenBlock;

struct VsIn {{
    @location(0) corner: vec2<f32>,
}}

struct VsOut {{
    @builtin(position) position: vec4<f32>,
    @location(1) color0: vec4<f32>,
    @location(2) color1: vec4<f32>,
{outputs}}}

fn coord(n: u32, c: vec2<f32>) -> vec4<f32> {{
    let a = screen.coords[n * 3u].xyz;
    let b = screen.coords[n * 3u + 1u].xyz;
    let k = screen.coords[n * 3u + 2u].xyz;
    return vec4<f32>(a * c.x + b * c.y + k, 1.0);
}}

@vertex
fn vs_h2_screen(v: VsIn) -> VsOut {{
    var out: VsOut;
    out.position = vec4<f32>(2.0 * v.corner.x - 1.0, 1.0 - 2.0 * v.corner.y, screen.misc.x, 1.0);
    out.color0 = vec4<f32>(1.0);
    out.color1 = vec4<f32>(1.0);
{writes}    return out;
}}
"#,
        coord_rows = SCREEN_COORDS * 3,
    );
    ShaderStage { label: "halo 2 screen vertex", source: StageSource::Wgsl(Arc::from(source)), entry: "vs_h2_screen".to_owned() }
}

/// The screen quad's vertex: the corner, two floats at location 0.
pub fn screen_layout() -> VertexLayout {
    VertexLayout { stride: 8, attributes: vec![VertexAttribute { location: 0, format: VertexFormat::Float32x2, offset: 0 }] }
}

/// The four corners as two triangles, one part per material in
/// `materials` (each its own pass, drawn by its own stage).
pub fn screen_quad(materials: &[MaterialId]) -> MeshDesc {
    let corners: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
    let vertices: Vec<u8> = corners.iter().flatten().flat_map(|value| value.to_le_bytes()).collect();
    let parts = materials
        .iter()
        .map(|material| MeshPart { index_start: 0, index_count: 6, material: *material, kind: PartKind::Opaque, sort: None })
        .collect();
    MeshDesc {
        layout: screen_layout(),
        vertices: Arc::from(vertices),
        indices: Arc::from([0u32, 1, 2, 2, 1, 3].as_slice()),
        parts,
        streams: Vec::new(),
        bounds: Aabb { min: [0.0; 3], max: [1.0, 1.0, 0.0] },
    }
}

/// The screen quad's instance of mesh `mesh`, tagged [`H2_SCREEN`].
pub fn screen_instance(mesh: MeshId) -> Instance {
    Instance {
        mesh,
        transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        lighting: InstanceLighting::None,
        cubemap: None,
        fade: FadeRange::default(),
        cluster: None,
        tags: H2_SCREEN,
        pick: PickId::NONE,
    }
}

/// A translated pixel shader moved to the standard layout (see the module
/// doc), and the texture slot each place `k` holds.
pub fn remap(translation: &Translation) -> Result<(String, Vec<u32>), String> {
    let group = TRANSLATED.group;
    if let Some(cb) = translation.constant_buffers.iter().find(|cb| cb.slot != 0) {
        return Err(format!("constant buffer cb{} (only cb0 is bound)", cb.slot));
    }
    if translation.samplers.len() > translation.textures.len() {
        return Err(format!("{} samplers for {} textures", translation.samplers.len(), translation.textures.len()));
    }
    let mut text = translation.wgsl.clone();
    let mut swap = |from: String, to: String| -> Result<(), String> {
        if text.matches(&from).count() != 1 {
            return Err(format!("the translation does not declare `{from}` once"));
        }
        text = text.replace(&from, &to);
        Ok(())
    };
    let slots: Vec<u32> = translation.textures.iter().map(|texture| texture.slot).collect();
    for (k, texture) in translation.textures.iter().enumerate() {
        swap(
            format!("@group({group}) @binding({}) var t{}: texture_2d<f32>;", texture.binding, texture.slot),
            format!("@group(1) @binding({}) var t{}: texture_2d<f32>;", texture_binding(k as u32), texture.slot),
        )?;
    }
    let mut taken = vec![false; slots.len()];
    let mut places = vec![None; translation.samplers.len()];
    for (at, sampler) in translation.samplers.iter().enumerate() {
        if let Some(k) = slots.iter().position(|slot| *slot == sampler.slot).filter(|k| !taken[*k]) {
            taken[k] = true;
            places[at] = Some(k);
        }
    }
    for (at, sampler) in translation.samplers.iter().enumerate() {
        let k = match places[at] {
            Some(k) => k,
            None => {
                let k = taken.iter().position(|used| !used).ok_or("no free place for a sampler")?;
                taken[k] = true;
                k
            }
        };
        swap(
            format!("@group({group}) @binding({}) var s{}: sampler;", sampler.binding, sampler.slot),
            format!("@group(1) @binding({}) var s{}: sampler;", sampler_binding(k as u32), sampler.slot),
        )?;
    }
    Ok((text, slots))
}

/// One full-screen role's stages, ready to draw.
#[derive(Debug, Clone)]
pub struct H2ScreenStage {
    pub role: Role,
    pub vertex: ShaderStage,
    pub fragment: ShaderStage,
    /// The texture slot (`t<n>`) of each texture place, in binding order.
    pub texture_slots: Vec<u32>,
    /// `cb0` rows the pixel shader reads (0 for none).
    pub rows: u32,
    /// `cb0` as reflection gives it, to write constants by name.
    pub constants: Option<ConstantBuffer>,
    pub interface: Arc<WgpuInterface>,
}

impl H2ScreenStage {
    /// The block's bytes: `cb0` (rows × 16) then the vertex side's values.
    pub fn block_size(&self) -> usize {
        self.rows as usize * 16 + ScreenVertex::BYTES
    }
}

/// `role`'s pixel shader from `library` as a screen stage, or why not.
pub fn screen_stage(library: &Library, role: Role) -> Result<H2ScreenStage, String> {
    let (shader, translation) = library.translate(role, &TRANSLATED).map_err(|error| format!("{}: {error}", role.name()))?;
    if translation.entry != "ps_main" {
        return Err(format!("{}: not a pixel shader", role.name()));
    }
    let (wgsl, texture_slots) = remap(&translation).map_err(|why| format!("{}: {why}", role.name()))?;
    let rows = translation.constant_buffers.first().map_or(0, |cb| cb.rows);
    let constants = shader.reflection.constant_buffer_at(0).cloned();
    let interface = WgpuInterface {
        block: Some(UniformBlock { size: (rows as usize * 16 + ScreenVertex::BYTES) as u32, members: Vec::new() }),
        textures: texture_slots
            .iter()
            .enumerate()
            .map(|(k, slot)| TextureBinding { name: format!("t{slot}"), kind: InterfaceTextureKind::D2, binding: texture_binding(k as u32), sampler_slot: k as u32 })
            .collect(),
        samplers: (0..texture_slots.len() as u32).map(|k| SamplerBinding { slot: k, binding: sampler_binding(k) }).collect(),
        buffers: Vec::new(),
        attributes: vec![Attribute { semantic: "POSITION0".to_owned(), location: 0, ty: ValueType::Vec2 }],
        varyings: Vec::new(),
    };
    Ok(H2ScreenStage {
        role,
        vertex: screen_vertex_stage(rows),
        fragment: ShaderStage { label: role.name(), source: StageSource::Wgsl(Arc::from(wgsl)), entry: "ps_main".to_owned() },
        texture_slots,
        rows,
        constants,
        interface: Arc::new(interface),
    })
}

/// A screen pass's state: no depth write, nothing culled, `blend` on the
/// one target, depth tested by `compare` (`Always` for none).
pub fn screen_state(blend: BlendKey, compare: wgpu::CompareFunction) -> PassState {
    PassState {
        blend: [blend; 4],
        depth_write: false,
        depth_compare: CompareKey::new(compare),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    }
}

/// A linear, clamped sampler (the fog's gradient, the bloom's sources).
pub const LINEAR_CLAMP: SamplerState = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };

/// One full-screen pass as a material: its stage, its textures by place,
/// and the block it draws with (see the module doc).
pub struct H2ScreenMaterial {
    entry: EntryName,
    stage: H2ScreenStage,
    pass_ref: PassRef,
    textures: Vec<MaterialTexture>,
    blend_constant: Option<[f64; 4]>,
    block: Mutex<Vec<u8>>,
}

impl H2ScreenMaterial {
    /// `stage` drawn for `entry` with `state`, sampling `textures` (by place:
    /// the texture slots' order, [`H2ScreenStage::texture_slots`]).
    pub fn new(stage: H2ScreenStage, entry: EntryName, state: PassState, textures: Vec<MaterialTexture>, blend_constant: Option<[f64; 4]>) -> Result<Self, String> {
        if textures.len() != stage.texture_slots.len() {
            return Err(format!("{}: {} textures for {} places", stage.role.name(), textures.len(), stage.texture_slots.len()));
        }
        let pass_ref = PassRef {
            vertex: stage.vertex.id(),
            fragment: Some(stage.fragment.id()),
            layout: screen_layout().id(),
            interface: Some(stage.interface.clone()),
            state,
        };
        let block = Mutex::new(vec![0; stage.block_size()]);
        let material = Self { entry, stage, pass_ref, textures, blend_constant, block };
        material.set(&[], &ScreenVertex::default())?;
        Ok(material)
    }

    pub fn role(&self) -> Role {
        self.stage.role
    }

    /// The pass's values: `cb0`'s constants by name (as reflection places
    /// them; an unknown name is an error) and the vertex side's.
    pub fn set(&self, constants: &[(&str, &[f32])], vertex: &ScreenVertex) -> Result<(), String> {
        let rows = self.stage.rows as usize * 16;
        let mut bytes = match &self.stage.constants {
            Some(cb) => cb.pack(rows, constants).map_err(|error| format!("{}: {error}", self.stage.role.name()))?,
            None if constants.is_empty() => Vec::new(),
            None => return Err(format!("{}: constants given to a shader with none", self.stage.role.name())),
        };
        bytes.resize(rows, 0);
        bytes.extend(vertex.bytes());
        *self.block.lock().unwrap_or_else(PoisonError::into_inner) = bytes;
        Ok(())
    }

    /// The block as last set (tests).
    pub fn block_bytes(&self) -> Vec<u8> {
        self.block.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl MaterialPasses for H2ScreenMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == self.entry).then(|| self.pass_ref.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == self.entry { self.textures.clone() } else { Vec::new() }
    }

    /// The whole block: `cb0`, then the vertex side (no header).
    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        let _ = draw;
        (entry == self.entry).then(|| self.block_bytes())
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.stage.vertex, &self.stage.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        if entry == self.entry { self.blend_constant } else { None }
    }
}

/// `S`, the 16-entry ramp of `rasterizer\gradients.bitmap` (3-h2-carryover
/// §1.6, its processed pixel data): `255 × (1 − cos(π·i/15)) / 2`.
pub const GRADIENT_RAMP: [u8; 16] = [0, 3, 11, 24, 42, 64, 88, 114, 141, 167, 191, 213, 231, 244, 252, 255];

/// `gradients.bitmap` image 0 (`GLOBAL gradient separate`): `S(u)` in RGB,
/// `S(v)` in alpha, 16×16, no mips.
struct GradientSource;

impl TextureSource for GradientSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        let mut bytes = Vec::with_capacity(16 * 16 * 4);
        for &t in &GRADIENT_RAMP {
            for &s in &GRADIENT_RAMP {
                bytes.extend_from_slice(&[s, s, s, t]);
            }
        }
        Ok(OwnedTexture::Raw { format: wgpu::TextureFormat::Rgba8Unorm, kind: TextureKind::D2, width: 16, height: 16, mips: 1, order: SubresourceOrder::ChainMajor, bytes })
    }
}

/// `GLOBAL gradient separate`, linear and clamped, as the atmospheric pass
/// binds it at stage 2.
pub fn gradient_texture() -> MaterialTexture {
    MaterialTexture { key: TextureKey::new("<halo2 gradients 0>", 0), sampler: LINEAR_CLAMP, source: Arc::new(GradientSource) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_shade::dxbc::wgsl::{ConstantBufferUse, ResourceUse};

    fn translation(textures: &[u32], samplers: &[u32], cbs: &[u32]) -> Translation {
        let mut wgsl = String::new();
        for cb in cbs {
            let _ = writeln!(wgsl, "@group(0) @binding({cb}) var<uniform> cb{cb}: Cb{cb};");
        }
        for t in textures {
            let _ = writeln!(wgsl, "@group(0) @binding({}) var t{t}: texture_2d<f32>;", 64 + t);
        }
        for s in samplers {
            let _ = writeln!(wgsl, "@group(0) @binding({}) var s{s}: sampler;", 96 + s);
        }
        Translation {
            wgsl,
            stage: blam_shade::dxbc::Stage::Pixel,
            entry: "ps_main",
            constant_buffers: cbs.iter().map(|slot| ConstantBufferUse { slot: *slot, rows: 2, binding: *slot }).collect(),
            textures: textures.iter().map(|slot| ResourceUse { slot: *slot, binding: 64 + slot }).collect(),
            samplers: samplers.iter().map(|slot| ResourceUse { slot: *slot, binding: 96 + slot }).collect(),
            varyings: Vec::new(),
            vertex_inputs: Vec::new(),
            color_outputs: vec![0],
        }
    }

    /// The atmospheric pass's `t0`/`t2` with `s0`/`s2` land on places 0 and
    /// 1, each sampler beside its own texture; `cb0` stays put.
    #[test]
    fn remap_moves_textures_to_places_and_samplers_beside_them() {
        let (text, slots) = remap(&translation(&[0, 2], &[2, 0], &[0])).unwrap();
        assert_eq!(slots, [0, 2]);
        assert!(text.contains("@group(0) @binding(0) var<uniform> cb0"));
        assert!(text.contains("@group(1) @binding(0) var t0:") && text.contains("@group(1) @binding(2) var t2:"), "{text}");
        assert!(text.contains("@group(1) @binding(1) var s0:") && text.contains("@group(1) @binding(3) var s2:"), "{text}");
        assert!(!text.contains("@binding(6") && !text.contains("@binding(9"), "nothing left at the translator's places");
        // A sampler with no texture of its slot takes a free place.
        let (shared, _) = remap(&translation(&[1, 3], &[0], &[])).unwrap();
        assert!(shared.contains("@group(1) @binding(1) var s0:"), "{shared}");
    }

    /// The controls: another constant buffer, and more samplers than
    /// textures, are refused.
    #[test]
    fn remap_refuses_what_the_layout_cannot_hold() {
        assert!(remap(&translation(&[0], &[0], &[1])).is_err());
        assert!(remap(&translation(&[0], &[0, 1], &[0])).is_err());
    }

    /// The vertex side's bytes: three rows a coordinate, the depth last; a
    /// screen UV is the corner, a half texel adds half a texel.
    #[test]
    fn screen_coordinates_are_affine_in_the_corner() {
        assert_eq!(ScreenCoord::screen().at([1.0, 0.0]), [1.0, 0.0, 0.0]);
        let half = ScreenCoord::half_texel(100, 50).at([0.0, 1.0]);
        assert!((half[0] - 0.005).abs() < 1e-7 && (half[1] - 1.01).abs() < 1e-6 && half[2] == 0.0, "{half:?}");
        // S4-H2: the turned half texel moves u the same way and v the
        // other (the control: the plain half texel's v).
        let turned = ScreenCoord::half_texel_turned(100, 50).at([0.0, 1.0]);
        assert!((turned[0] - 0.005).abs() < 1e-7 && (turned[1] - 0.99).abs() < 1e-6 && turned[2] == 0.0, "{turned:?}");
        assert!((turned[1] - half[1]).abs() > 0.015);
        assert_eq!(ScreenCoord::constant([2.0, 0.0, -0.5]).at([1.0, 1.0]), [2.0, 0.0, -0.5]);
        let bytes = ScreenVertex { depth: 0.25, ..ScreenVertex::default() }.bytes();
        assert_eq!(bytes.len(), ScreenVertex::BYTES);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(0), float(16 + 4), float(SCREEN_COORDS * 48)), (1.0, 1.0, 0.25));
    }

    /// The vertex stage validates, with and without pixel rows ahead of its
    /// own, and writes every coordinate at the translator's locations.
    #[test]
    fn the_screen_vertex_stage_validates() {
        for rows in [0, 3] {
            let StageSource::Wgsl(text) = screen_vertex_stage(rows).source else { panic!("WGSL") };
            let module = naga::front::wgsl::parse_str(&text).unwrap_or_else(|error| panic!("{}\n{text}", error.emit_to_string(&text)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap();
            assert!(text.contains("@location(3) tc0") && text.contains("@location(10) tc7"));
            assert_eq!(text.contains("pixel_rows"), rows > 0);
        }
    }

    /// The gradient is the ramp: 0 at the left texel, 255 at the right, the
    /// alpha running down.
    #[test]
    fn the_gradient_holds_the_ramp() {
        let OwnedTexture::Raw { bytes, .. } = GradientSource.load().unwrap() else { panic!("raw") };
        assert_eq!((bytes[0], bytes[15 * 4], bytes[15 * 16 * 4 + 3]), (0, 255, 255));
        assert_eq!(bytes[5 * 4 + 1], 64);
    }

    /// Every full-screen role the level frame draws translates from the
    /// user's kit, re-binds, and validates with its vertex stage in naga.
    #[test]
    fn kit_screen_roles_bind_and_validate() {
        let Some(root) = crate::core::test_kits::h2ek_tags().parent().map(std::path::Path::to_path_buf).filter(|root| root.join("halo2_tag_test.exe").is_file()) else {
            eprintln!("kit_screen_roles_bind_and_validate: kit skipped (no Halo 2 kit executables)");
            return;
        };
        let library = blam_shade::dxbc::scan::cached(&root);
        let mut failures = Vec::new();
        for role in super::super::level_frame::SCREEN_ROLES {
            match screen_stage(&library, role) {
                Ok(stage) => {
                    let StageSource::Wgsl(text) = &stage.fragment.source else { unreachable!() };
                    let checked = naga::front::wgsl::parse_str(text).map_err(|error| error.emit_to_string(text)).and_then(|module| {
                        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                            .validate(&module)
                            .map(|_| ())
                            .map_err(|error| format!("{error:?}"))
                    });
                    match checked {
                        Ok(()) => eprintln!("NOTE {}: {} textures, {} rows", role.name(), stage.texture_slots.len(), stage.rows),
                        Err(why) => failures.push(format!("{}: {why}", role.name())),
                    }
                }
                Err(why) => failures.push(why),
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
