//! Halo 4's screen atmosphere fog on the wgpu renderer (stage 15; 1-h4 §5):
//! `screen_atmospheric_fog`'s six techniques, by place (the source's own
//! order): 0–3 `FOG_TABLE_GENERATE(blendFunctions, mixedFog)` as (false,
//! true), (false, false), (true, true), (true, false), writing the 256² fog
//! table; 4–5 `FOG_TABLE_APPLY(lightFog)` over the picture, reading the table
//! and the depth. The constants are H4-A's `Halo4ScreenFogConstants`
//! (`submit_default_atmosphere` / `calculate_screen_fog_LUT_constants`) for
//! the view's camera:
//!
//! - table generation reads `s_atmosphere_constant_0..3` (the LUT) and
//!   `4..9` (sky, ground and ceiling: colour and thickness, then height,
//!   base, falloff end, distance bias: the source's `_sky_fog_*`,
//!   `_ground_fog_*`, `_ceiling_fog_*`);
//! - the apply reads the LUT and, with the fog light, `4..6` (the source's
//!   `_fog_light_1_*`: `s_atmosphere_constant_6.y` the distance falloff,
//!   `.z` 1/(nearby cutoff − 1)).
//!
//! The function-blended tables (techniques 2, 3) read
//! `atmosphereGroundFunction[64]` / `atmosphereSkyFunction[64]`, H4-A's
//! `Halo4Atmosphere::function_tables` (`GenerateShaderFunctionTables` M
//! `0x14090AE80`, ids 0x720000 / 0x720040): drawn when a weighted setting has
//! a function, else the plain table. The apply's blend (`render_screen_atm_fog`
//! M `0x140890280`, read by H4-A): blend mode 15, colour `ONE·src +
//! SRC_ALPHA·dst` (ADD), alpha the same, RGB written; the table pass blend
//! mode 0.
//!
//! Vertices: `s_screen_vertex` (position, texcoord, colour). The renderer
//! turns every stage's y over, so each corner's texcoord is the picture's
//! (v down) at its displayed place, and `ps_view_transform_inverse`
//! ([`view_inverse`]) takes `(position.xy as stored, stored depth, 1)` to the
//! world: the stored position is the view's clip, no turn. The table pass is not turned: its quad (`sub_1408C62C0`, M
//! `0x140890280`'s) maps (−1, 1) to uv (0, 0) and (1, −1) to (1, 1), the D3D
//! convention, so its rows stay where the source writes them.

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::sky_atm::atmosphere_fog_halo4::{Halo4FogFunctionTables, Halo4ScreenFogConstants};

use super::level_frame::{BILINEAR_CLAMP, FOG_TABLE_TARGET, H4Exposure, h4_level_frame_value};
use super::materials::{normal_axis, write_mat3};
use super::shaders::H4Shaders;
use blam_sim::math::real_math::Rows;
use blam_sim::math::real_math::rows4_inverse;
use blam_sim::math::real_math::rows_product;
use blam_sim::render_methods::render_method_types::Gen3Value;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_render::render::views::render_player_view::constant_texture;
use blam_render::render_methods::render_method_submit::MemberValue;
use blam_render::render_methods::render_method_submit::camera_matrices;
use blam_render::render_methods::render_method_submit::write_member;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;

/// The table's entries (mixed, separate; each plain or function-blended)
/// and the apply's (plain, lit).
pub const FOG_TABLE_MIXED: EntryName = EntryName("halo4_fog_table_mixed");
pub const FOG_TABLE_SEPARATE: EntryName = EntryName("halo4_fog_table_separate");
pub const FOG_TABLE_MIXED_FUNCTIONS: EntryName = EntryName("halo4_fog_table_mixed_functions");
pub const FOG_TABLE_SEPARATE_FUNCTIONS: EntryName = EntryName("halo4_fog_table_separate_functions");
pub const FOG_APPLY: EntryName = EntryName("halo4_fog_apply");
pub const FOG_APPLY_LIT: EntryName = EntryName("halo4_fog_apply_lit");

/// The six passes, with their technique places (`FOG_TABLE_GENERATE(
/// blendFunctions, mixedFog)` in the source's order).
pub const FOG_PASSES: [(EntryName, usize); 6] = [
    (FOG_TABLE_MIXED, 0),
    (FOG_TABLE_SEPARATE, 1),
    (FOG_TABLE_MIXED_FUNCTIONS, 2),
    (FOG_TABLE_SEPARATE_FUNCTIONS, 3),
    (FOG_APPLY, 4),
    (FOG_APPLY_LIT, 5),
];

/// The entries one view draws for `constants`: none without fog
/// (`fog_type` −1), else its table (bit 0 separate; function-blended when
/// the view has `functions`) then its apply (bit 2 the fog light).
pub fn fog_entries(constants: &Halo4ScreenFogConstants, functions: bool) -> Option<(EntryName, EntryName)> {
    if constants.fog_type < 0 {
        return None;
    }
    let table = match (constants.fog_type & 1 != 0, functions) {
        (true, false) => FOG_TABLE_SEPARATE,
        (false, false) => FOG_TABLE_MIXED,
        (true, true) => FOG_TABLE_SEPARATE_FUNCTIONS,
        (false, true) => FOG_TABLE_MIXED_FUNCTIONS,
    };
    let apply = if constants.fog_type & 4 != 0 { FOG_APPLY_LIT } else { FOG_APPLY };
    Some((table, apply))
}

/// `s_atmosphere_constant_0..9` for a pass of `table` (generation) or the
/// apply (see the module doc).
pub fn atmosphere_constants(constants: &Halo4ScreenFogConstants, table: bool) -> [[f32; 4]; 10] {
    let mut out = [[0.0; 4]; 10];
    out[..4].copy_from_slice(&constants.lut);
    if table {
        for (layer, rows) in constants.layers.iter().enumerate() {
            out[4 + layer * 2] = rows[0];
            out[5 + layer * 2] = rows[1];
        }
    } else if let Some(light) = constants.fog_light {
        out[4..7].copy_from_slice(&light);
    }
    out
}

/// The atmosphere `submit_default_atmosphere(…, 0)` leaves for a view's
/// transparents ([`super::level_frame::H4ViewAtmosphere`]): the apply's
/// `s_atmosphere_constant_0..6` and the fog light's enable (fog type bit 4);
/// `None` without fog (`fog_type` −1: the submit writes nothing).
pub fn view_atmosphere(constants: &Halo4ScreenFogConstants) -> Option<super::level_frame::H4ViewAtmosphere> {
    if constants.fog_type < 0 {
        return None;
    }
    let rows = atmosphere_constants(constants, false);
    Some(super::level_frame::H4ViewAtmosphere { constants: std::array::from_fn(|k| rows[k]), fog_light: constants.fog_type & 4 != 0 })
}

/// Bytes of one [`fog_layout`] vertex.
const FOG_STRIDE: u32 = 32;

/// `s_screen_vertex`: position (2), texcoord (2), colour (4).
pub fn fog_layout() -> VertexLayout {
    let at = |semantic: &str| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).expect("a semantic of the fixed table");
    VertexLayout {
        stride: FOG_STRIDE,
        attributes: vec![
            VertexAttribute { location: at("POSITION0"), format: VertexFormat::Float32x2, offset: 0 },
            VertexAttribute { location: at("TEXCOORD0"), format: VertexFormat::Float32x2, offset: 8 },
            VertexAttribute { location: at("COLOR0"), format: VertexFormat::Float32x4, offset: 16 },
        ],
    }
}

/// The full-screen quad in [`fog_layout`], one part per material in
/// `materials`: corners at ±1, each texcoord the picture's at the corner's
/// displayed place (`v = (1 + y) / 2` once y is turned over), white.
pub fn fog_quad(materials: &[MaterialId]) -> MeshDesc {
    let corners: [[f32; 2]; 4] = [[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]];
    let mut bytes = Vec::with_capacity(4 * FOG_STRIDE as usize);
    for [x, y] in corners {
        for value in [x, y, (1.0 + x) / 2.0, (1.0 + y) / 2.0, 1.0, 1.0, 1.0, 1.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    let parts = materials.iter().map(|material| MeshPart { index_start: 0, index_count: 6, material: *material, kind: PartKind::Opaque, sort: None }).collect();
    MeshDesc {
        layout: fog_layout(),
        vertices: Arc::from(bytes),
        indices: Arc::from([0u32, 1, 2, 2, 1, 3].as_slice()),
        parts,
        streams: Vec::new(),
        bounds: Aabb { min: [-1.0, -1.0, 0.0], max: [1.0, 1.0, 0.0] },
    }
}

/// The view's clip inverse with the y turn folded in, its rows in order:
/// for a source that rebuilds y from a texcoord as `v · −2 + 1` (patchy
/// fog's `texcoord.zw`), whose sign the turn undoes.
pub fn view_transform_inverse(view_projection: &[[f32; 4]; 4]) -> Option<[f32; 16]> {
    let clip: Rows<4> = std::array::from_fn(|row| std::array::from_fn(|column| view_projection[column][row]));
    let turn: Rows<4> = [[1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let m = rows_product(rows4_inverse(&clip)?, turn);
    Some(std::array::from_fn(|i| m[i / 4][i % 4]))
}

/// `ps_view_transform_inverse` for `view`: the view's clip inverse, its
/// rows in order (the source's `mul(p, transpose(M))` reads M's rows as the
/// matrix's), with no turn. `AtmosphericFogApplyVS` hands the pixel shader
/// the quad's stored `position.xy`; every stage turns its clip y, so the
/// corner stored at y −1 draws on row 0, which holds the view's bottom
/// (clip y −1; the top of the view is on the last row), and the depth read
/// at its texcoord (v 0) is that row's. The stored position is the view's
/// clip as it is. MCC (`render_screen_atm_fog` 0x140890280) draws the D3D
/// quad, (−1, 1) at the top, and inverts the plain view-projection. The
/// turned matrix ([`view_transform_inverse`]) rebuilt every pixel at its
/// mirrored row (ca_gore_valley: the horizon's row showed through the sky
/// as a lighter band, `the_apply_rebuilds_its_own_row`).
pub fn view_inverse(view_projection: &[[f32; 4]; 4]) -> Option<[f32; 16]> {
    let clip: Rows<4> = std::array::from_fn(|row| std::array::from_fn(|column| view_projection[column][row]));
    let m = rows4_inverse(&clip)?;
    Some(std::array::from_fn(|i| m[i / 4][i % 4]))
}

/// One of the fog's passes as a material on the fog quad.
pub struct H4FogPass {
    entry: EntryName,
    table: bool,
    stages: Vec<ShaderStage>,
    pass: PassRef,
    interface: Arc<blam_shade::interface::WgpuInterface>,
    constants: Mutex<Halo4ScreenFogConstants>,
    functions: Mutex<Option<Halo4FogFunctionTables>>,
    /// The level's view exposure (the apply's `ps_view_exposure`).
    exposure: Arc<H4Exposure>,
    /// A test's control: the apply given the turned matrix
    /// ([`view_transform_inverse`]), as before [`view_inverse`].
    turned: std::sync::atomic::AtomicBool,
    /// How many blocks the control's turned matrix went into (a test
    /// asserts its switch reached the draw).
    turned_blocks: std::sync::atomic::AtomicUsize,
}

impl H4FogPass {
    /// Technique `technique` of explicit shader `index` (the level's
    /// `screen_atmospheric_fog`) for `entry`.
    pub fn new(shaders: &mut H4Shaders, source: &crate::core::source::TagSource, index: usize, entry: EntryName, technique: usize) -> Result<Self, String> {
        let table = technique < 4;
        // Textures share sampler slots: the depth (point), the table
        // (bilinear, clamped), and the rest, which bind white.
        let group = |name: &str| -> u32 {
            if name.starts_with("ps_depth_sampler") {
                0
            } else if name.starts_with("ps_atmosphere_fog_table") {
                1
            } else {
                2
            }
        };
        let reader = crate::app::model_preview::load::TagReader::new(source);
        let vertex_path = crate::app::model_preview::h4::materials::shaders::h4_explicit_path(&reader, index, blam_shade::shader_compiler::material_shader_halo4::ExplicitStage::Vertex)?;
        let pixel_path = crate::app::model_preview::h4::materials::shaders::h4_explicit_path(&reader, index, blam_shade::shader_compiler::material_shader_halo4::ExplicitStage::Pixel)?;
        let (made, vertex, fragment, interface) = super::decorators::translated_pass_by(
            shaders,
            &vertex_path,
            &pixel_path,
            super::decorators::TechniqueRef::Place(technique),
            ("screen", "screen"),
            &[],
            &group,
            "halo4 screen fog",
        )?;
        // The table is a lookup, not the picture: its rows stay where the
        // source writes them (the quad's D3D convention, M 0x140890280).
        let mut stages = Vec::new();
        let mut keep = |id: ShaderId| -> Option<ShaderId> {
            let stage = made.iter().find(|stage| stage.id() == id)?.clone();
            let unturned: Option<Arc<str>> = match &stage.source {
                StageSource::Glsl { source, fragment: false } if table => Some(Arc::from(source.replace("    gl_Position.y = -gl_Position.y;\n", ""))),
                _ => None,
            };
            let stage = match unturned {
                Some(text) => ShaderStage { source: StageSource::Glsl { source: text, fragment: false }, ..stage },
                None => stage,
            };
            let id = stage.id();
            stages.push(stage);
            Some(id)
        };
        let vertex = keep(vertex).ok_or("a fog stage not kept")?;
        let fragment = Some(keep(fragment).ok_or("a fog stage not kept")?);
        let state = if table {
            PassState { depth_write: false, cull: CullKey::NONE, write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4], ..PassState::default() }
        } else {
            let colour = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add };
            let alpha = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
            PassState {
                blend: [BlendKey::new(Some(wgpu::BlendState { color: colour, alpha })); 4],
                depth_write: false,
                cull: CullKey::NONE,
                write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
                ..PassState::default()
            }
        };
        let pass = PassRef { vertex, fragment, layout: fog_layout().id(), interface: Some(interface.clone()), state };
        Ok(Self { entry, table, stages, pass, interface, constants: Mutex::new(Halo4ScreenFogConstants::default()), functions: Mutex::new(None), exposure: Arc::new(H4Exposure::preview()), turned: std::sync::atomic::AtomicBool::new(false), turned_blocks: std::sync::atomic::AtomicUsize::new(0) })
    }

    /// The pass reading the level's shared view exposure.
    #[must_use]
    pub fn with_exposure(mut self, exposure: Arc<H4Exposure>) -> Self {
        self.exposure = exposure;
        self
    }

    /// The level's shared view exposure (which carries the view's
    /// atmosphere for the transparents).
    pub fn exposure(&self) -> &Arc<H4Exposure> {
        &self.exposure
    }

    /// The control's switch: give the apply the turned matrix (`true`), or
    /// the game's (`false`, the default).
    #[cfg(test)]
    pub fn set_turned(&self, turned: bool) {
        self.turned.store(turned, std::sync::atomic::Ordering::Relaxed);
    }

    /// Blocks written with the turned matrix so far.
    #[cfg(test)]
    pub fn turned_blocks(&self) -> usize {
        self.turned_blocks.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// This view's constants.
    pub fn set_constants(&self, constants: Halo4ScreenFogConstants) {
        *self.constants.lock().unwrap_or_else(PoisonError::into_inner) = constants;
    }

    /// This view's function tables (`None`: the view has none).
    pub fn set_functions(&self, functions: Option<Halo4FogFunctionTables>) {
        *self.functions.lock().unwrap_or_else(PoisonError::into_inner) = functions;
    }

    fn block(&self, view: &View) -> Vec<u8> {
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        let constants = *self.constants.lock().unwrap_or_else(PoisonError::into_inner);
        let rows = atmosphere_constants(&constants, self.table);
        let functions = self.functions.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let vp = view.view_projection();
        let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
        let (_, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
        for member in &block.members {
            let name = member.name.as_str();
            if let Some(index) = name.strip_prefix("s_atmosphere_constant_").and_then(|i| i.parse::<usize>().ok()) {
                if let Some(value) = rows.get(index) {
                    write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::Floats(*value)));
                }
                continue;
            }
            match name {
                "ps_view_transform_inverse" => {
                    let turned = self.turned.load(std::sync::atomic::Ordering::Relaxed);
                    if turned {
                        self.turned_blocks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    let matrix = if turned { view_transform_inverse(&vp) } else { view_inverse(&vp) };
                    if let Some(matrix) = matrix {
                        write_member(&mut bytes, member, &MemberValue::Matrix(matrix));
                    }
                }
                "ps_camera_to_world_matrix" | "vs_view_camera_to_world_matrix" => write_member(&mut bytes, member, &MemberValue::Matrix(camera_to_world)),
                "ps_worldspace_normal_axis" => write_mat3(&mut bytes, member, &normal_axis(&camera_to_world)),
                // The quad on the near plane: reversed depth's far is 0, any
                // value inside the clip volume does (no depth is attached).
                "vs_near_fog_projected_depth" => {}
                "atmosphereGroundFunction" | "atmosphereSkyFunction" => {
                    if let Some(tables) = &functions {
                        let table = if name == "atmosphereSkyFunction" { &tables.sky } else { &tables.ground };
                        write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::FloatArray(table.as_chunks::<4>().0.iter().map(|c| [c[0], c[1], c[2], c[3]]).collect())));
                    }
                }
                "s_atmosphere_fog_enable" => write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::Integer(1))),
                "s_atmosphere_fog_light_enable" => write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::Integer(i32::from(constants.fog_light.is_some())))),
                name => {
                    if let Some(value) = h4_level_frame_value(&self.exposure, name) {
                        write_member(&mut bytes, member, &MemberValue::Value(value));
                    }
                }
            }
        }
        bytes
    }
}

impl MaterialPasses for H4FogPass {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == self.entry).then(|| self.pass.clone())
    }

    /// The apply's table (bilinear, clamped) and depth (point); white for
    /// the rest (the colour copy and mask, which the apply does not need).
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        if entry != self.entry {
            return Vec::new();
        }
        let mut bindings: Vec<_> = self.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let textures = bindings
            .iter()
            .map(|binding| match binding.name.as_str() {
                name if name.starts_with("ps_depth_sampler") => MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp()),
                name if name.starts_with("ps_atmosphere_fog_table") => MaterialTexture::frame(FOG_TABLE_TARGET, BILINEAR_CLAMP),
                _ => constant_texture(binding.kind, [255; 4]),
            })
            .collect();
        super::decorators::share_slot_samplers(&bindings, textures)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry == self.entry { self.block(draw.view) } else { Vec::new() }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn constants(fog_type: i32, light: bool) -> Halo4ScreenFogConstants {
        let mut c = Halo4ScreenFogConstants { fog_type, ..Default::default() };
        c.lut[0] = [100.0, 0.01, -5.0, 50.0];
        c.layers[1] = [[0.1, 0.2, 0.3, 0.004], [10.0, 0.0, 500.0, 1.0]];
        if light {
            c.fog_light = Some([[1.0, 0.0, 0.0, 2.0], [3.0, 3.0, 3.0, -1.0], [4.0, 5.0, -2.0, 0.0]]);
        }
        c
    }

    /// No fog draws nothing; bit 0 picks the separate table, bit 2 the lit
    /// apply (the control: a mixed unlit fog picks neither).
    #[test]
    fn fog_type_picks_the_techniques() {
        assert_eq!(fog_entries(&constants(-1, false), false), None);
        assert_eq!(fog_entries(&constants(0, false), false), Some((FOG_TABLE_MIXED, FOG_APPLY)));
        assert_eq!(fog_entries(&constants(1 | 4, true), false), Some((FOG_TABLE_SEPARATE, FOG_APPLY_LIT)));
        // With function tables the blended twins (techniques 2, 3); the
        // control above: without, the plain ones.
        assert_eq!(fog_entries(&constants(0, false), true), Some((FOG_TABLE_MIXED_FUNCTIONS, FOG_APPLY)));
        assert_eq!(fog_entries(&constants(1, false), true), Some((FOG_TABLE_SEPARATE_FUNCTIONS, FOG_APPLY)));
        assert_eq!(FOG_PASSES.iter().map(|(_, t)| *t).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
    }

    /// The table reads the LUT and the three layers in 4–9; the apply the
    /// LUT and the fog light in 4–6 (the control: the apply never sees the
    /// layers).
    #[test]
    fn constants_follow_the_sources_registers() {
        let c = constants(4, true);
        let table = atmosphere_constants(&c, true);
        assert_eq!(table[0], [100.0, 0.01, -5.0, 50.0]);
        assert_eq!((table[6], table[7]), ([0.1, 0.2, 0.3, 0.004], [10.0, 0.0, 500.0, 1.0]), "ground at 6, 7");
        let apply = atmosphere_constants(&c, false);
        assert_eq!(apply[0], table[0]);
        assert_eq!((apply[4][3], apply[6][1]), (2.0, 5.0), "the fog light's radius scale and distance falloff");
        assert_ne!(apply[6], table[6]);
        assert_eq!(atmosphere_constants(&constants(0, false), false)[4], [0.0; 4]);
    }

    /// The quad's corners carry the texcoord of their displayed place: the
    /// corner stored at y −1 shows at the top (texcoord v 0).
    #[test]
    fn the_fog_quad_maps_its_corners_to_the_picture() {
        let quad = fog_quad(&[MaterialId(0)]);
        let float = |at: usize| f32::from_le_bytes(quad.vertices[at..at + 4].try_into().unwrap());
        assert_eq!((float(4), float(12)), (-1.0, 0.0), "first corner: y −1, v 0");
        assert_eq!((float(3 * 32 + 4), float(3 * 32 + 12)), (1.0, 1.0));
        let sum: u32 = fog_layout().attributes.iter().map(|a| a.format.size()).sum();
        assert_eq!(sum, FOG_STRIDE);
    }

    /// The inverse takes a point's stored position (y turned) and depth
    /// back to the point (the control: without the turn it lands elsewhere).
    #[test]
    fn the_view_inverse_folds_the_y_turn() {
        let camera = blam_sim::camera::flying_camera::FlyingCamera { fov_y: 1.0, ..Default::default() };
        let view = camera.view([200, 100]);
        let vp = view.view_projection();
        let point = [view.position[0] + 3.0 * view.forward[0] + 0.5, view.position[1] + 3.0 * view.forward[1], view.position[2] + 3.0 * view.forward[2] + 0.4];
        let clip: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| vp[c][r] * [point[0], point[1], point[2], 1.0][c]).sum());
        let ndc = [clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]];
        let m = view_transform_inverse(&vp).unwrap();
        let back = |stored: [f32; 4]| -> [f32; 3] {
            let out: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| m[r * 4 + c] * stored[c]).sum());
            [out[0] / out[3], out[1] / out[3], out[2] / out[3]]
        };
        let found = back([ndc[0], -ndc[1], ndc[2], 1.0]);
        assert!((0..3).all(|k| (found[k] - point[k]).abs() < 1e-2), "{found:?} {point:?}");
        let wrong = back([ndc[0], ndc[1], ndc[2], 1.0]);
        assert!((0..3).any(|k| (wrong[k] - point[k]).abs() > 1e-2));
    }

    /// The apply's matrix takes a quad corner's stored position (the
    /// view's clip: the corner at stored y lies on the row whose texcoord v
    /// is `(1 + y) / 2`, the row holding clip y `2v − 1`, B-2's convention)
    /// and the depth there back to the point, above and below the axis. The
    /// control: the turned matrix rebuilds it at the mirrored row.
    #[test]
    fn the_apply_rebuilds_its_own_row() {
        let camera = blam_sim::camera::flying_camera::FlyingCamera { fov_y: 1.0, ..Default::default() };
        let view = camera.view([200, 100]);
        let vp = view.view_projection();
        let quad = fog_quad(&[MaterialId(0)]);
        let float = |at: usize| f32::from_le_bytes(quad.vertices[at..at + 4].try_into().unwrap());
        for corner in 0..4 {
            assert_eq!(2.0 * float(corner * 32 + 12) - 1.0, float(corner * 32 + 4), "corner {corner}: the row's clip y is the stored y");
        }
        let fixed = view_inverse(&vp).unwrap();
        let turned = view_transform_inverse(&vp).unwrap();
        let back = |m: &[f32; 16], stored: [f32; 4]| -> [f32; 3] {
            let out: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| m[r * 4 + c] * stored[c]).sum());
            [out[0] / out[3], out[1] / out[3], out[2] / out[3]]
        };
        for up in [0.6f32, -0.6] {
            let p = view.position;
            let f = view.forward;
            let point = [p[0] + 4.0 * f[0] + 0.3, p[1] + 4.0 * f[1], p[2] + 4.0 * f[2] + up];
            let clip = view.clip(point);
            let stored = [clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3], 1.0];
            let found = back(&fixed, stored);
            assert!((0..3).all(|k| (found[k] - point[k]).abs() < 1e-2), "{found:?} {point:?}");
            let mirrored = back(&turned, stored);
            assert!((mirrored[2] - p[2]).signum() != (point[2] - p[2]).signum(), "the control lands on the other side of the axis: {mirrored:?}");
        }
    }
}
