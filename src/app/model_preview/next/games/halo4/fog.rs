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
//! The function-blended tables (techniques 2, 3) need the per-layer function
//! arrays (`atmosphereGroundFunction`, `atmosphereSkyFunction`), which H4-A
//! does not carry: a blend that asks for them draws the plain table instead
//! [deviation, noted]. The apply's blend, `ONE, SRC_ALPHA` on colour (the
//! pass returns `(inscatter, extinction) × exposure`) is [inferred: the MCC
//! blend state for explicit 128's apply is not read].
//!
//! Vertices: `s_screen_vertex` (position, texcoord, colour). The renderer
//! turns every stage's y over, so each corner's texcoord is the picture's
//! (v down) at its displayed place, and `ps_view_transform_inverse` folds
//! that turn in: it takes `(position.xy as stored, stored depth, 1)` to the
//! world.

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::sky_atm::atmosphere_fog_halo4::Halo4ScreenFogConstants;

use super::level_frame::{BILINEAR_CLAMP, FOG_TABLE_TARGET};
use super::materials::{normal_axis, write_mat3};
use super::shaders::H4Shaders;
use crate::app::model_preview::common::math::{Rows, rows4_inverse, rows_product};
use crate::app::model_preview::gen3::shaders::Gen3Value;
use crate::app::model_preview::h4::lighting::h4_frame_value;
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::games::halo3::level_frame::constant_texture;
use crate::app::model_preview::next::games::halo3::materials::{MemberValue, camera_matrices, patch_stage, write_member};
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey};
use crate::app::model_preview::next::gpu::{PassState, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::bounds::Aabb;
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat, VertexLayout};
use crate::app::model_preview::next::scene::{DrawContext, EntryName, MaterialId, MaterialPasses, MeshDesc, MeshPart, PartKind, PassRef, VertexKind};
use crate::app::model_preview::next::stages::desc::TargetRef;

/// The table's entries (mixed, separate) and the apply's (plain, lit).
pub const FOG_TABLE_MIXED: EntryName = EntryName("halo4_fog_table_mixed");
pub const FOG_TABLE_SEPARATE: EntryName = EntryName("halo4_fog_table_separate");
pub const FOG_APPLY: EntryName = EntryName("halo4_fog_apply");
pub const FOG_APPLY_LIT: EntryName = EntryName("halo4_fog_apply_lit");

/// The four passes, with their technique places.
pub const FOG_PASSES: [(EntryName, usize); 4] = [(FOG_TABLE_MIXED, 0), (FOG_TABLE_SEPARATE, 1), (FOG_APPLY, 4), (FOG_APPLY_LIT, 5)];

/// The entries one view draws for `constants`: none without fog
/// (`fog_type` −1), else its table (bit 0 separate) then its apply (bit 2
/// the fog light).
pub fn fog_entries(constants: &Halo4ScreenFogConstants) -> Option<(EntryName, EntryName)> {
    if constants.fog_type < 0 {
        return None;
    }
    let table = if constants.fog_type & 1 != 0 { FOG_TABLE_SEPARATE } else { FOG_TABLE_MIXED };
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

/// Bytes of one [`fog_layout`] vertex.
const FOG_STRIDE: u32 = 32;

/// `s_screen_vertex`: position (2), texcoord (2), colour (4).
pub fn fog_layout() -> VertexLayout {
    let at = |semantic: &str| crate::core::hlsl::wgpu::attribute_location(semantic).expect("a semantic of the fixed table");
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

/// `ps_view_transform_inverse` for `view`: stored position and depth to the
/// world (the y turn folded in), its rows in order: the source's
/// `mul(p, transpose(M))` reads M's rows as the matrix's.
pub fn view_transform_inverse(view_projection: &[[f32; 4]; 4]) -> Option<[f32; 16]> {
    let clip: Rows<4> = std::array::from_fn(|row| std::array::from_fn(|column| view_projection[column][row]));
    let turn: Rows<4> = [[1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let m = rows_product(rows4_inverse(&clip)?, turn);
    Some(std::array::from_fn(|i| m[i / 4][i % 4]))
}

/// One of the fog's passes as a material on the fog quad.
pub struct H4FogPass {
    entry: EntryName,
    table: bool,
    stages: Vec<ShaderStage>,
    pass: PassRef,
    interface: Arc<crate::core::shader_interface::WgpuInterface>,
    constants: Mutex<Halo4ScreenFogConstants>,
}

impl H4FogPass {
    /// Technique `technique` of explicit shader `index` (the level's
    /// `screen_atmospheric_fog`) for `entry`.
    pub fn new(shaders: &mut H4Shaders, index: usize, entry: EntryName, technique: usize) -> Result<Self, String> {
        let table = technique < 4;
        let linked = shaders.explicit(index, technique, "screen", fog_layout().id(), &[])?;
        let interface = linked.interface.clone().ok_or("a pass without an interface")?;
        let mut stages = Vec::new();
        let mut patched = |id: ShaderId, kind: crate::core::hlsl::emit::Stage| -> Result<ShaderId, String> {
            let kept = shaders.stage(id).ok_or("a stage the translator did not keep")?;
            let text = patch_stage(&kept.source, kind, DepthConvention::Direct)?;
            // The table is a lookup, not the picture: its rows stay where
            // the source writes them (v 0 at the top, as it is read).
            let text = if table { text.replace("    gl_Position.y = -gl_Position.y;\n", "") } else { text };
            let stage = ShaderStage { label: "halo4 screen fog", source: StageSource::Glsl { source: Arc::from(text), fragment: kind == crate::core::hlsl::emit::Stage::Pixel }, entry: "main".to_owned() };
            let id = stage.id();
            stages.push(stage);
            Ok(id)
        };
        let vertex = patched(linked.vertex, crate::core::hlsl::emit::Stage::Vertex)?;
        let fragment = linked.fragment.map(|id| patched(id, crate::core::hlsl::emit::Stage::Pixel)).transpose()?;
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
        Ok(Self { entry, table, stages, pass, interface, constants: Mutex::new(Halo4ScreenFogConstants::default()) })
    }

    pub fn entry(&self) -> EntryName {
        self.entry
    }

    /// This view's constants.
    pub fn set_constants(&self, constants: Halo4ScreenFogConstants) {
        *self.constants.lock().unwrap_or_else(PoisonError::into_inner) = constants;
    }

    fn block(&self, view: &View) -> Vec<u8> {
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        let constants = *self.constants.lock().unwrap_or_else(PoisonError::into_inner);
        let rows = atmosphere_constants(&constants, self.table);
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
                    if let Some(matrix) = view_transform_inverse(&vp) {
                        write_member(&mut bytes, member, &MemberValue::Matrix(matrix));
                    }
                }
                "ps_camera_to_world_matrix" | "vs_view_camera_to_world_matrix" => write_member(&mut bytes, member, &MemberValue::Matrix(camera_to_world)),
                "ps_worldspace_normal_axis" => write_mat3(&mut bytes, member, &normal_axis(&camera_to_world)),
                // The quad on the near plane: reversed depth's far is 0, any
                // value inside the clip volume does (no depth is attached).
                "vs_near_fog_projected_depth" => {}
                "s_atmosphere_fog_enable" => write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::Integer(1))),
                "s_atmosphere_fog_light_enable" => write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::Integer(i32::from(constants.fog_light.is_some())))),
                name => {
                    if let Some(value) = h4_frame_value(name) {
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
        bindings
            .iter()
            .map(|binding| match binding.name.as_str() {
                name if name.starts_with("ps_depth_sampler") => MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp()),
                name if name.starts_with("ps_atmosphere_fog_table") => MaterialTexture::frame(FOG_TABLE_TARGET, BILINEAR_CLAMP),
                _ => constant_texture(binding.kind, [255; 4]),
            })
            .collect()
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
        assert_eq!(fog_entries(&constants(-1, false)), None);
        assert_eq!(fog_entries(&constants(0, false)), Some((FOG_TABLE_MIXED, FOG_APPLY)));
        assert_eq!(fog_entries(&constants(1 | 4, true)), Some((FOG_TABLE_SEPARATE, FOG_APPLY_LIT)));
        assert_eq!(FOG_PASSES.iter().map(|(_, t)| *t).collect::<Vec<_>>(), [0, 1, 4, 5]);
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
        let camera = crate::app::model_preview::next::camera::FreeCamera { fov_y: 1.0, ..Default::default() };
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
}
