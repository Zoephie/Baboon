//! Reach's decorators on the wgpu renderer: R-E's build
//! (`structure_bsp_build_decorators_from_scenario` M `0x140125FD0`: per
//! cluster blocks, one 16-byte instance buffer per set, the light baked in)
//! drawn with the set's explicit shader from `shaders\decorators\`
//! (`render shader` → `get_decorator_explicit_shader`), in the single-pass
//! lighting stage (digest section 2, stage 4), stencil mode 16 (20 for an
//! inverted next level) at each level's fade value (below).
//!
//! # The instance
//!
//! | Bytes | Input (`s_decorator_instance_input`, DX11) | Fed as |
//! |---|---|---|
//! | 0–3 | `uint position : POSITION1`, UHenD3N against the block's bounds | `Uint32`, an integer input |
//! | 4–7 | `uint4 auxilary_info : COLOR2`, read `.wzyx` (type, motion, –, sun) | four floats of the bytes |
//! | 8–11 | `float4 quaternion : NORMAL1` (snorm bytes, `√(scale/2)` folded in), read `.wzyx` | four floats, `byte / 127` |
//! | 12–15 | `float4 color : COLOR1` (RGBk light) | `Unorm8x4` |
//!
//! as the GL preview feeds them (`decorators::gpu::REACH_INPUTS`). Each
//! block draws instanced, as the game does (`render_decorators` M
//! `0x140831790` → `c_decorator_lod_renderer::render_with_decimation` M
//! `0x140832580`: one instanced call per type, every block of every visible
//! cluster, culled only by the LOD distance and the view; no budget): per
//! level and type a mesh of that type's subpart triangles (the model's mesh
//! 0, `extract_decorator_subparts`; position, texcoord and normal,
//! `s_decorator_vertex_input`, shared by every block of the set) with the
//! block's instances of that type beside it as a per-instance stream
//! ([`block_type_streams`]). Until F15-TREES each block was expanded on the
//! CPU under a 768 MiB cap, which left out 2300 of forge_halo's 2977
//! blocks, its pine forest among them. The model's vertices are decompressed, so
//! the vertex compression is `(×2, +0)` (the quaternion carries `√(scale/2)`)
//! and the texture compression the identity.
//!
//! # Constants
//!
//! Per block `instance_compression_offset/scale` = its bounds' min and
//! size; per set (`render_decorators`, X `0x8275CA08`: vertex c243 ← set
//! +100, c249 ← +116 for render shader 4, pixel c13 ← +132) `translucency`
//! (A, B, C as the load's postprocess fills them, and the tag's
//! translucency), `wave_flow` (wavelength X, Y, wave speed, wave frequency)
//! and `contrast` (shaded dark, shaded bright, unused1); the view's
//! `View_Projection`, `Camera_Position`, exposure; `k_ps_wetness_coefficients`
//! 1 (`setup_wetness_constants_special_objects(view, 1)` before the
//! decorators, as the GL preview sets it); the sun (`v_analytical_light_*`,
//! which `decorators_registers` names `sun_direction` / `sun_color`) the
//! sky's. `contrast` is what the shaded sets (`decorator_volume`,
//! `decorator_wind_volume`: `DECORATOR_SHADED_LIGHT`) multiply the light by,
//! `saturate(cosine)·contrast.y + contrast.x`: left 0 they draw black.
//! `instance_data` stays 0, so the per-vertex decimation the shader computes
//! from the vertex index is whole (no set here decimates: `render flags`
//! bit 2). The wind (`wind_data`, `wind_data2`, the gust noise at
//! `wind_texture`) is the level's ([`H4DecoratorWind`] by Reach's rule:
//! `render_decorators` M `0x1802A0B40` takes the camera BSP's `structure
//! bsps[i].wind`, the globals' `default wind settings` outside every BSP;
//! `update` M `0x18077EC2C` steps it on the scene clock, which Animate off
//! holds; `setup_wind_constants` M `0x18077EB40` binds the gust bitmap, else
//! `rasterizer_globals` default bitmap 10). Game-simulated disturbances are
//! not modelled (the decorator shader reads none).
//!
//! # LOD (`render_decorators`, X `0x8275CA08`; MCC M `0x1802A0B40`)
//!
//! The set's levels are the load's postprocess
//! (`ReachDecoratorSetDefinition::postprocessed_levels`: each resolved
//! model slot with its own transition, `scale`/`offset` filled). Per view
//! `x = max(0, |camera − centre| − radius) · 1.7186729·f / T`, `f` =
//! `rasterizer_camera_get_fov_pixel_linear_scale` (M `0x18027351C`:
//! `tan(fov/2) · (target w / view w + target h / view h) / 2`, the view
//! whole-screen here: `tan(vfov/2)`, the target and the view being one
//! size: M `0x18024FB2C` and others write the target's size there), `T`
//! the current throttle's `decorator fade dist scale`: the tag's (1 in
//! `default.performance_throttles`) times MCC's video setting (×3 at the
//! default and highest, [`mcc_decorator_throttle`]), so every distance is
//! three times the tag's. MCC scales by no resolution here (Halo 3's MCC
//! does). A block is culled
//! where the last level's `x·scale + offset ≤ 0` (past its end); else the
//! first level `k` whose `x·scale + offset` is above 0 draws at that fade
//! (clamped to 1), and below 1 level `k + 1` draws too, inverted: the
//! game's cross-fade (`c_decorator_lod_renderer::render` →
//! `rasterizer_stipple_set_fade_byte(fade·255, 160, inverted)`, drawn where
//! the byte is above 0, or below 255 inverted). [`reach_lod_choice`],
//! [`reach_lod_draws`]. Every level of a block is its own mesh; one the view
//! does not draw collapses to the block's origin.
//!
//! # The dissolve (`rasterizer_stipple_set_fade_byte`, X `0x827634C8`)
//!
//! Each level draws with stencil mode 16, its next level with mode 20, at
//! `fade_value(byte, 0xA0)` = `0xA0 | ((3·byte + 253)/254 & 7)`, `byte` =
//! `min(fade·255, 255)`, against the pattern the frame lays in the low
//! stencil bits after the z prepass (`super::stipple`, shared with the
//! instances and imposters): a four-step dissolve whose two halves never
//! overlap. The reference is per draw from the frame's view
//! ([`ReachDecoratorMaterial::stencil_reference`]); a whole level takes the
//! stage's `0xA4` (L 4, which passes over any pattern value).

use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU32, Ordering};

use blam_sim::decorators::decorator_bake_reach::{DecoratorLod, ReachDecoratorBlock, ReachDecoratorSetDefinition, ReachDecorators};
use blam_sim::tag_files::BackendTags;
use blam_tags::render_model::{DecoratorSubpartGeometry, extract_decorator_subparts};

use super::level_frame::reach_stencil_mode;
use crate::app::model_preview::next::games::halo4::decorators::H4DecoratorWind;
use super::shaders::{ReachExplicit, ReachShaders};
use super::stipple::{FadeDraw, MODE_FADE, MODE_FADE_INVERTED, SINGLE_PASS_BITS, fade_byte, set_fade_byte};
use blam_sim::render::render_exposure::stops_exposure;
use blam_sim::render_methods::render_method_types::Gen3Value;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::DepthConvention;
use crate::app::model_preview::next::games::halo3::level_frame::{BitmapSource, constant_texture};
use crate::app::model_preview::next::games::halo3::materials::{MemberValue, camera_matrices, patch_stage, write_member};
use blam_render::rasterizer::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::VertexLayoutId;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_mesh::StreamDesc;
use blam_render::render::render_mesh::StreamStep;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render::render_mesh::layout_id_with;
use blam_sim::math::bounds::Aabb;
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
use blam_render::render::render_stages::TargetRef;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetSet;
use blam_shade::hlsl::emit::Stage;
use blam_shade::interface::{TextureKind as InterfaceTextureKind, WgpuInterface};
use crate::core::source::TagSource;

/// The decorator stage's entry.
pub const DECORATOR: EntryName = EntryName("reach_decorator");

/// A whole level's reference: `fade_value(255, 0xA0)` (bits 7 and 5, L 4).
pub const DECORATOR_STENCIL_REFERENCE: u32 = 0xA4;

/// The pick kind of a decorator block.
pub const DECORATOR_PICK_KIND: u8 = 15;

/// Bytes of one expanded vertex.
pub const DECORATOR_STRIDE: u32 = 88;

/// The explicit shader file of a set's `render shader` index, in Reach's
/// option order (`decorator_set_render_shader_enum_definition`), as the GL
/// preview names them (`decorators::shader::DecoratorShader::source_file`).
pub fn decorator_shader_file(render_shader: u8) -> Option<&'static str> {
    Some(match render_shader {
        0 => "decorator_wind_billboard",
        1 => "decorator_static_billboard",
        2 => "decorator_mesh",
        3 => "decorator_far_object",
        4 => "decorator_underwater",
        5 => "decorator_volume",
        6 => "decorator_wind_volume",
        _ => return None,
    })
}

/// The expanded vertex's attributes by DX11 semantic (the kit's
/// `decorators.hlsl` declaration: `float4 position : POSITION0`, `float2
/// texcoord : TEXCOORD0`, `float3 normal : NORMAL0`, `uint position :
/// POSITION1`, `uint4 auxilary_info : COLOR2`, `float4 quaternion :
/// NORMAL1`, `float4 color : COLOR1`), as fed.
const DECORATOR_ATTRIBUTES: [(&str, VertexFormat, u32); 7] = [
    ("POSITION0", VertexFormat::Float32x4, 0),
    ("TEXCOORD0", VertexFormat::Float32x2, 16),
    ("NORMAL0", VertexFormat::Float32x3, 24),
    ("POSITION1", VertexFormat::Uint32, 36),
    ("COLOR2", VertexFormat::Float32x4, 40),
    ("NORMAL1", VertexFormat::Float32x4, 56),
    ("COLOR1", VertexFormat::Unorm8x4, 72),
];

/// The expanded vertex (module doc), or the semantics the translator's
/// fixed attribute table (`core::hlsl::wgpu::attribute_location`) does not
/// place: an error the compose reports, never a panic.
pub fn try_decorator_layout() -> Result<VertexLayout, String> {
    let missing: Vec<&str> = DECORATOR_ATTRIBUTES.iter().filter(|(semantic, _, _)| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).is_none()).map(|(semantic, _, _)| *semantic).collect();
    if missing.is_empty() {
        Ok(decorator_layout())
    } else {
        Err(format!("the decorator vertex's {} not in the translator's attribute table", missing.join(", ")))
    }
}

/// The expanded vertex (module doc); a semantic the attribute table lacks is
/// left out (see [`try_decorator_layout`], which reports it).
pub fn decorator_layout() -> VertexLayout {
    VertexLayout {
        stride: DECORATOR_STRIDE,
        attributes: DECORATOR_ATTRIBUTES
            .iter()
            .filter_map(|&(semantic, format, offset)| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).map(|location| VertexAttribute { location, format, offset }))
            .collect(),
    }
}

/// One instance's inputs after the mesh vertex: 52 bytes.
pub fn instance_inputs(instance: &[u8; 16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(52);
    out.extend_from_slice(&instance[0..4]);
    for &b in &instance[4..8] {
        out.extend_from_slice(&f32::from(b).to_le_bytes());
    }
    for &b in &instance[8..12] {
        out.extend_from_slice(&(f32::from(b as i8) / 127.0).max(-1.0).to_le_bytes());
    }
    out.extend_from_slice(&instance[12..16]);
    // Padding to the stride.
    out.extend_from_slice(&[0u8; 12]);
    out
}

/// Bytes of the instanced draw's mesh vertex: the model's position (w 1),
/// texcoord and normal, [`DECORATOR_ATTRIBUTES`] below byte 36.
pub const DECORATOR_MESH_STRIDE: u32 = 36;

/// Bytes of one instance in the instanced draw's per-instance stream:
/// [`instance_inputs`].
pub const DECORATOR_INSTANCE_STRIDE: u32 = DECORATOR_STRIDE - DECORATOR_MESH_STRIDE;

/// The instanced draw's mesh vertex: [`decorator_layout`]'s attributes
/// below [`DECORATOR_MESH_STRIDE`].
pub fn decorator_mesh_layout() -> VertexLayout {
    let mut layout = decorator_layout();
    layout.attributes.retain(|a| a.offset < DECORATOR_MESH_STRIDE);
    layout.stride = DECORATOR_MESH_STRIDE;
    layout
}

/// The instanced draw's per-instance stream: [`decorator_layout`]'s
/// instance attributes, from byte 0 of each [`instance_inputs`] record.
pub fn decorator_instance_layout() -> VertexLayout {
    let mut layout = decorator_layout();
    layout.attributes.retain(|a| a.offset >= DECORATOR_MESH_STRIDE);
    for a in &mut layout.attributes {
        a.offset -= DECORATOR_MESH_STRIDE;
    }
    layout.stride = DECORATOR_INSTANCE_STRIDE;
    layout
}

/// The layout id Reach's decorator passes name: a type's subpart with the
/// block's instances of that type beside it, per instance.
pub fn decorator_instanced_layout_id() -> VertexLayoutId {
    let stream = StreamDesc { layout: decorator_instance_layout(), step: Some(StreamStep::Instance), ..StreamDesc::default() };
    layout_id_with(&decorator_mesh_layout(), [&stream])
}

/// A subpart's triangles as [`decorator_mesh_layout`] vertices; `None` when
/// the model lacks the subpart or a vertex.
pub fn subpart_vertices(geometry: &DecoratorSubpartGeometry, subpart: usize) -> Option<Vec<u8>> {
    let triangles = geometry.subpart_indices.get(subpart)?;
    let mut bytes = Vec::with_capacity(triangles.len() * DECORATOR_MESH_STRIDE as usize);
    for &index in triangles {
        let v = geometry.vertices.get(index as usize)?;
        for x in [v.position.x, v.position.y, v.position.z, 1.0, v.texcoord.x, v.texcoord.y, v.normal.i, v.normal.j, v.normal.k] {
            bytes.extend_from_slice(&x.to_le_bytes());
        }
    }
    Some(bytes)
}

/// A block's instances by type (`auxilary_info.w`, byte 7), each type's
/// [`instance_inputs`] in block order, types ascending: what
/// `c_decorator_lod_renderer::render_with_decimation` (M `0x140832580`)
/// draws, one instanced call per type. `None` when the block reads past
/// its buffer.
pub fn block_type_streams(block: &ReachDecoratorBlock, buffer: &[u8]) -> Option<Vec<(u8, Vec<u8>)>> {
    let mut by_type: std::collections::BTreeMap<u8, Vec<u8>> = std::collections::BTreeMap::new();
    for i in 0..usize::from(block.count) {
        let at = block.byte_offset as usize + 16 * i;
        let instance: [u8; 16] = buffer.get(at..at + 16)?.try_into().ok()?;
        by_type.entry(instance[7]).or_default().extend_from_slice(&instance_inputs(&instance));
    }
    Some(by_type.into_iter().collect())
}

/// A block's vertices: every instance's subpart triangles (Halo 4's
/// expanded draw; Reach's draws instanced). `None` when an instance names a
/// subpart the model lacks or reads past the buffer.
pub fn expand_block(block: &ReachDecoratorBlock, buffer: &[u8], geometry: &DecoratorSubpartGeometry) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    for i in 0..usize::from(block.count) {
        let at = block.byte_offset as usize + 16 * i;
        let instance: [u8; 16] = buffer.get(at..at + 16)?.try_into().ok()?;
        let inputs = instance_inputs(&instance);
        let triangles = geometry.subpart_indices.get(usize::from(instance[7]))?;
        for &index in triangles {
            let v = geometry.vertices.get(index as usize)?;
            for x in [v.position.x, v.position.y, v.position.z, 1.0, v.texcoord.x, v.texcoord.y, v.normal.i, v.normal.j, v.normal.k] {
                bytes.extend_from_slice(&x.to_le_bytes());
            }
            bytes.extend_from_slice(&inputs);
        }
    }
    Some(bytes)
}

/// The state decorators draw in: depth written, stencil mode 16 (each
/// level's `set_fade_byte`; the inverted next level takes mode 20), back
/// faces culled unless the set renders two sided (`render flags` bit 0),
/// opaque (the shader clips at the alpha test).
pub fn decorator_state(two_sided: bool) -> PassState {
    PassState {
        depth_write: true,
        cull: if two_sided { CullKey::NONE } else { CullKey::BACK },
        stencil: reach_stencil_mode(MODE_FADE),
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8, 0, 0, 0],
        ..PassState::default()
    }
}

/// The decorator stage: onto the accumulation with the depth, in the
/// single-pass slot, at a whole level's reference (each draw sets its own).
pub fn decorator_stage() -> StageDesc {
    StageDesc {
        name: "decorators",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::DECORATOR, pass: PassFilter::All },
        entry: DECORATOR,
        stencil_reference: DECORATOR_STENCIL_REFERENCE,
        ..StageDesc::default()
    }
}

/// One block's material: the set's pass and texture, the block's
/// compression, the set's constants, the sun.
pub struct ReachDecoratorMaterial {
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Arc<[ShaderStage]>,
    texture: Option<MaterialTexture>,
    /// Constants by member name.
    values: Vec<(String, [f32; 4])>,
    /// The view's exposure in stops (`f32` bits), shared by every block
    /// ([`ReachDecoratorsBuilt::stops`]).
    stops: Arc<AtomicU32>,
    /// This draw's level (an index into `levels`), the set's levels, the
    /// block's sphere.
    level: usize,
    levels: Arc<[DecoratorLod]>,
    centre: [f32; 3],
    radius: f32,
    /// The same pass in mode 20 (the inverted next level).
    inverted: PassRef,
    /// The frame's view ([`ReachDecoratorsBuilt::view`]), for the per-draw
    /// stencil reference and mode.
    frame_view: Arc<Mutex<Option<View>>>,
    /// The level's wind, one clock for every block (`wind_data`,
    /// `wind_data2`, the gust texture; the camera's BSP picks it).
    wind: Arc<H4DecoratorWind>,
    /// `T`: the level throttle's `decorator fade dist scale` after MCC's
    /// video setting ([`mcc_decorator_throttle`]); 0 draws none.
    throttle: f32,
}

/// The tag throttle's `decorator fade dist scale`: the best throttle's
/// (`globals\defaults\default.performance_throttles` element 0, 1 in every
/// Reach kit throttle read).
pub const TAG_DECORATOR_THROTTLE: f32 = 1.0;

/// MCC's video setting the preview draws at: 2, the default (`sub_1800062C4`
/// writes `0x02020202` to the settings, M `0x1829F590C`) and the highest.
pub const MCC_VIDEO_SETTING: u8 = 2;

/// The throttle MCC draws with: the tag's `decorator fade dist scale` times
/// 0.5, 1 or 3 for video setting 0, 1 or 2, clamped to [0, 8], once
/// (`sub_18003AEF8`, M; applied to the current throttles after
/// `sub_180270258` copies the tag element, field +8).
pub fn mcc_decorator_throttle(tag: f32, setting: u8) -> f32 {
    let scale = match setting {
        0 => 0.5,
        2 => 3.0,
        _ => 1.0,
    };
    (scale * tag).clamp(0.0, 8.0)
}

/// `T` the preview draws at: the tag's 1 at MCC's default setting, 3.
pub const DECORATOR_THROTTLE: f32 = 3.0;

/// `render_decorators`' fov factor (X `0x8275CA08`, MCC `0x1802A0B40`).
pub const DECORATOR_FOV_FACTOR: f32 = 1.718_672_9;

/// `rasterizer_camera_get_fov_pixel_linear_scale` for a whole-screen view:
/// `tan(vfov/2)` (`1 / projection[1][1]`), at least 0.001.
#[cfg(test)]
pub fn reach_fov_scale(view: &View) -> f32 {
    (1.0 / view.projection[1][1].max(1e-6)).max(0.001)
}

/// The LOD distance `x` (module doc) of a block whose sphere centre is
/// `distance` from the camera.
pub fn reach_lod_distance(distance: f32, radius: f32, fov_scale: f32, throttle: f32) -> f32 {
    (distance - radius).max(0.0) * (DECORATOR_FOV_FACTOR * fov_scale) / throttle
}

/// `render_decorators`' choice at LOD distance `x`: the level, its fade
/// (clamped to 1), and whether the next level draws too (inverted); `None`
/// where the block is culled (past the last level's end) or the set has
/// no level.
pub fn reach_lod_choice(levels: &[DecoratorLod], x: f32) -> Option<(usize, f32, bool)> {
    let at = |lod: &DecoratorLod| x * lod.scale + lod.offset;
    if at(levels.last()?) <= 0.0 {
        return None;
    }
    let last = levels.len() - 1;
    levels.iter().position(|lod| at(lod) > 0.0).map(|k| {
        let fade = at(&levels[k]).min(1.0);
        (k, fade, k < last && fade < 1.0)
    })
}

/// How level `level` draws for `choice` (`c_decorator_lod_renderer::render`):
/// the chosen level in mode 16, its next (inverted) in mode 20, at
/// `set_fade_byte(fade_byte(fade), 0xA0, inverted)`; `None` for any other
/// level or where that call says nothing can pass.
pub fn reach_lod_draw(level: usize, choice: Option<(usize, f32, bool)>) -> Option<FadeDraw> {
    let (k, fade, next) = choice?;
    let inverted = if level == k {
        false
    } else if next && level == k + 1 {
        true
    } else {
        return None;
    };
    let draw = set_fade_byte(fade_byte(fade), SINGLE_PASS_BITS, inverted);
    draw.draws.then_some(draw)
}

impl ReachDecoratorMaterial {
    /// How `view` draws this level of the block ([`reach_lod_draw`]); `None`
    /// hidden.
    pub fn draw_now(&self, view: &View) -> Option<FadeDraw> {
        let [x, y, z] = self.centre;
        let p = view.position;
        let distance = ((x - p[0]).powi(2) + (y - p[1]).powi(2) + (z - p[2]).powi(2)).sqrt();
        if self.throttle <= 0.0 {
            return None;
        }
        // The object preview's lens where the draws have one (an object
        // preview's view is no `1 / [1][1]` projection: `decorator_tan_half_fov`).
        let fov = crate::app::model_preview::next::games::halo4::decorators::decorator_tan_half_fov(self.wind.lens, view).max(0.001);
        let lod = reach_lod_distance(distance, self.radius, fov, self.throttle);
        reach_lod_draw(self.level, reach_lod_choice(&self.levels, lod))
    }

    fn value(&self, name: &str, draw: &DrawContext<'_>) -> Option<MemberValue> {
        let view = draw.view;
        match name {
            "View_Projection" => {
                let vp = view.view_projection();
                return Some(MemberValue::Matrix(std::array::from_fn(|i| vp[i / 4][i % 4])));
            }
            "View" | "Camera_To_World" => {
                let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
                let (view_matrix, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
                return Some(MemberValue::Matrix(if name == "View" { view_matrix } else { camera_to_world }));
            }
            "Camera_Position" | "Camera_Position_PS" => {
                let [x, y, z] = view.position;
                return Some(MemberValue::Value(Gen3Value::Floats([x, y, z, 0.0])));
            }
            "g_exposure" => return Some(MemberValue::Value(Gen3Value::Floats(stops_exposure(f32::from_bits(self.stops.load(Ordering::Relaxed)))))),
            _ => {}
        }
        self.values.iter().find(|(known, _)| known == name).map(|(_, v)| MemberValue::Value(Gen3Value::Floats(*v)))
    }
}

impl ReachDecoratorMaterial {
    /// The camera's BSP for the wind (`ReachPart::set_frame_cluster`).
    fn wind_bsp(&self) -> Option<u8> {
        *self.wind.camera_bsp.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn frame_draw(&self) -> Option<FadeDraw> {
        let view = (*self.frame_view.lock().unwrap_or_else(std::sync::PoisonError::into_inner))?;
        self.draw_now(&view)
    }
}

impl MaterialPasses for ReachDecoratorMaterial {
    /// This level's reference for the frame's view; a whole level (or no
    /// view) the stage's.
    fn stencil_reference(&self, entry: EntryName) -> Option<u32> {
        (entry == DECORATOR).then(|| self.frame_draw().map_or(DECORATOR_STENCIL_REFERENCE, |draw| draw.reference))
    }

    /// Mode 16, or mode 20 where the frame's view draws this level as the
    /// inverted next.
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        let inverted = self.frame_draw().is_some_and(|draw| draw.mode == MODE_FADE_INVERTED);
        (entry == DECORATOR).then(|| if inverted { self.inverted.clone() } else { self.pass.clone() })
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The set's texture at `diffuse_texture`; the wind's gust noise (black
    /// without one); white for anything else (the cloud gel: no clouds).
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = (entry, draw);
        let mut bindings: Vec<_> = self.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        bindings
            .iter()
            .map(|binding| {
                if binding.name.contains("diffuse_texture") {
                    self.texture.clone().unwrap_or_else(|| constant_texture(binding.kind, [255; 4]))
                } else if binding.name.contains("wind") {
                    self.wind.texture_at(self.wind_bsp()).unwrap_or_else(|| constant_texture(binding.kind, [0, 0, 0, 255]))
                } else {
                    constant_texture(binding.kind, [255; 4])
                }
            })
            .collect()
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        let drawn = self.draw_now(draw.view).is_some();
        let [wind_data, wind_data2] = self.wind.constants_at(self.wind_bsp(), draw.scene.constants.view.time);
        for member in &block.members {
            let value = match member.name.as_str() {
                // A level the view leaves out collapses to the block's origin.
                "Position_Compression_Scale" | "instance_compression_scale" if !drawn => Some(MemberValue::Value(Gen3Value::Floats([0.0; 4]))),
                "wind_data" => Some(MemberValue::Value(Gen3Value::Floats(wind_data))),
                "wind_data2" => Some(MemberValue::Value(Gen3Value::Floats(wind_data2))),
                name => self.value(name, draw),
            };
            if let Some(value) = value {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// A set's constants by member name (module doc): the set's own
/// `translucency`, `wave_flow` and `contrast`, the model's compression (the
/// quaternion carries `√(scale/2)`, so ×2), the wetness, the sky's sun.
pub fn set_values(definition: &ReachDecoratorSetDefinition, sun: ([f32; 3], [f32; 3])) -> Vec<(String, [f32; 4])> {
    let (direction, colour) = sun;
    let [dark, bright, unused] = definition.contrast;
    vec![
        ("translucency".to_owned(), definition.translucency_constant()),
        ("wave_flow".to_owned(), definition.wave_flow),
        ("contrast".to_owned(), [dark, bright, unused, 0.0]),
        ("Position_Compression_Scale".to_owned(), [2.0, 2.0, 2.0, 1.0]),
        ("Position_Compression_Offset".to_owned(), [0.0; 4]),
        ("UV_Compression_Scale_Offset".to_owned(), [1.0, 1.0, 0.0, 0.0]),
        ("k_ps_wetness_coefficients".to_owned(), [1.0; 4]),
        ("v_analytical_light_direction".to_owned(), [direction[0], direction[1], direction[2], 0.0]),
        ("v_analytical_light_intensity".to_owned(), [colour[0], colour[1], colour[2], 0.0]),
    ]
}

/// A set's models (by level), texture, pass and constants, made once.
#[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
struct SetDraw {
    /// Each postprocessed level's subparts as instanced meshes
    /// ([`subpart_vertices`], with their `0..n` indices); `None` where the
    /// model lacks one or it is empty.
    subparts: Vec<Vec<Option<(Arc<[u8]>, Arc<[u32]>)>>>,
    levels: Arc<[DecoratorLod]>,
    inverted: PassRef,
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Arc<[ShaderStage]>,
    texture: Option<MaterialTexture>,
    values: Vec<(String, [f32; 4])>,
}

/// What [`reach_decorators_layer`] added.
#[derive(Debug, Clone, Default)]
pub struct ReachDecoratorsBuilt {
    pub blocks: usize,
    pub instances: usize,
    /// Bytes of the per-instance streams.
    pub bytes: u64,
    pub notes: Vec<String>,
    /// Stages the materials name.
    pub stages: Vec<ShaderStage>,
    /// The exposure every block reads, in stops (`f32` bits): the level sets
    /// it per view ([`Self::set_exposure_stops`]).
    pub stops: Arc<AtomicU32>,
    /// The frame's view every block's stencil reference and mode follow:
    /// the level sets it per frame ([`Self::set_view`]).
    pub view: Arc<Mutex<Option<View>>>,
}

impl ReachDecoratorsBuilt {
    /// The view the next frame's decorator draws take their LOD stencil from.
    pub fn set_view(&self, view: &View) {
        *self.view.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(*view);
    }

}

/// The set `definition`'s draw: its model's subparts, its shader translated
/// (header first; vertex y turned as every object pass), its texture.
fn set_draw(p: &BackendTags, source: &TagSource, shaders: &mut ReachShaders, definition: &ReachDecoratorSetDefinition, sun: ([f32; 3], [f32; 3])) -> Result<SetDraw, String> {
    let model = definition.render_model.as_ref().ok_or("no render model")?;
    let tag = p.read_tag(&model.group, &model.path).map_err(|e| format!("{}: {e:?}", model.path))?;
    let base = extract_decorator_subparts(&tag).ok_or_else(|| format!("{}: no decorator geometry", model.path))?;
    drop(tag);
    // The model slots that resolve (`Base`, `Lod2..4`), as the postprocess
    // counts them.
    let mut slots: [Option<DecoratorSubpartGeometry>; 4] = [Some(base), None, None, None];
    for (k, lod) in definition.lod_models.iter().enumerate() {
        slots[k + 1] = lod.as_ref().and_then(|r| p.read_tag(&r.group, &r.path).ok()).and_then(|t| extract_decorator_subparts(&t));
    }
    let resolved = std::array::from_fn(|k| slots[k].is_some());
    let postprocessed = definition.postprocessed_levels(resolved);
    let levels: Arc<[DecoratorLod]> = postprocessed.iter().map(|level| level.lod).collect();
    let geometries: Vec<DecoratorSubpartGeometry> = postprocessed.iter().filter_map(|level| slots[level.model].take()).collect();
    let subparts = geometries
        .iter()
        .map(|geometry| {
            (0..geometry.subpart_indices.len())
                .map(|k| {
                    let bytes = subpart_vertices(geometry, k).filter(|b| !b.is_empty())?;
                    let count = (bytes.len() / DECORATOR_MESH_STRIDE as usize) as u32;
                    Some((Arc::from(bytes), Arc::from((0..count).collect::<Vec<u32>>())))
                })
                .collect()
        })
        .collect();
    let file = decorator_shader_file(definition.render_shader).ok_or_else(|| format!("render shader {} is no Reach option", definition.render_shader))?;
    let made = shaders.explicit(ReachExplicit::Decorator(file), &[])?;
    let interface = made.interface.clone().ok_or("a decorator pass without an interface")?;
    let mut stages = Vec::new();
    let mut keep = |id: ShaderId, kind: Stage| -> Result<ShaderId, String> {
        let kept = shaders.stage(id).ok_or("a decorator stage not kept")?;
        let text = patch_stage(&kept.source, kind, DepthConvention::Direct)?;
        let stage = ShaderStage { label: "reach decorator", source: StageSource::Glsl { source: Arc::from(text), fragment: kind == Stage::Pixel }, entry: "main".to_owned() };
        let id = stage.id();
        stages.push(stage);
        Ok(id)
    };
    let vertex = keep(made.vertex, Stage::Vertex)?;
    let fragment = made.fragment.map(|id| keep(id, Stage::Pixel)).transpose()?;
    let pass = PassRef { vertex, fragment, layout: decorator_instanced_layout_id(), interface: Some(interface.clone()), state: decorator_state(definition.render_flags & 1 != 0) };
    let mut inverted_state = pass.state.clone();
    inverted_state.stencil = reach_stencil_mode(MODE_FADE_INVERTED);
    let inverted = PassRef { state: inverted_state, ..pass.clone() };
    let sampler = SamplerState { filter: Filter::Trilinear, ..SamplerState::wrap() };
    let texture = definition.texture.as_ref().map(|t| BitmapSource { source: source.clone(), path: t.path.clone(), image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler));
    let values = set_values(definition, sun);
    Ok(SetDraw { subparts, levels, pass, inverted, interface, stages: Arc::from(stages), texture, values })
}

/// Every active BSP's decorator blocks into `scene`: a mesh and material per
/// block and level, placed in its cluster, tagged `DECORATOR`, each level
/// shown per view by `render_decorators`' LOD rule (module doc).
#[allow(clippy::too_many_arguments)]
pub fn reach_decorators_layer(
    scene: &mut Scene,
    decorators: &ReachDecorators,
    p: &BackendTags,
    source: &TagSource,
    shaders: &mut ReachShaders,
    sun: ([f32; 3], [f32; 3]),
    stops: f32,
    wind: &Arc<H4DecoratorWind>,
    throttle: f32,
) -> ReachDecoratorsBuilt {
    let mut out = ReachDecoratorsBuilt { stops: Arc::new(AtomicU32::new(stops.to_bits())), ..ReachDecoratorsBuilt::default() };
    let mut sets: Vec<Option<Option<SetDraw>>> = (0..decorators.definitions.len()).map(|_| None).collect();
    let layout = match try_decorator_layout() {
        Ok(_) => decorator_mesh_layout(),
        Err(why) => {
            out.notes.push(format!("decorators left out: {why}"));
            return out;
        }
    };
    for bsp in &decorators.bsps {
        for (cluster, blocks) in bsp.clusters.iter().enumerate() {
            for block in blocks {
                let Some(&scenario_set) = bsp.sets.get(usize::from(block.set)) else { continue };
                let Some(Some(definition)) = decorators.definitions.get(scenario_set) else { continue };
                let slot = &mut sets[scenario_set];
                if slot.is_none() {
                    *slot = Some(match set_draw(p, source, shaders, definition, sun) {
                        Ok(made) => {
                            out.stages.extend(made.stages.iter().cloned());
                            Some(made)
                        }
                        Err(why) => {
                            out.notes.push(format!("decorator set {scenario_set}: {why}"));
                            None
                        }
                    });
                }
                let Some(Some(draw)) = slot.as_ref() else { continue };
                let Some(buffer) = bsp.buffers.get(usize::from(block.buffer)) else { continue };
                let Some(streams) = block_type_streams(block, buffer) else {
                    out.notes.push(format!("BSP {} cluster {cluster}: a block reads past its instance buffer", bsp.bsp));
                    continue;
                };
                // One stream per type, shared by every level of the block.
                let streams: Vec<(usize, Arc<[u8]>)> = streams
                    .into_iter()
                    .map(|(kind, bytes)| {
                        out.bytes += bytes.len() as u64;
                        (usize::from(kind), Arc::from(bytes))
                    })
                    .collect();
                let [x, y, z] = block.bounds_min;
                let [sx, sy, sz] = block.bounds_size;
                let bounds = Aabb { min: [x - 2.0, y - 2.0, z - 2.0], max: [x + sx + 2.0, y + sy + 2.0, z + sz + 2.0] };
                let mut placed = false;
                for (level, subparts) in draw.subparts.iter().enumerate() {
                    if streams.iter().any(|(kind, _)| *kind >= subparts.len()) {
                        out.notes.push(format!("BSP {} cluster {cluster} level {level}: a block names a subpart its model lacks", bsp.bsp));
                        continue;
                    }
                    let mut values = draw.values.clone();
                    values.push(("instance_compression_offset".to_owned(), [x, y, z, 1.0]));
                    values.push(("instance_compression_scale".to_owned(), [sx, sy, sz, 1.0]));
                    let material = MaterialId(scene.materials.len() as u32);
                    scene.materials.push(MaterialEntry {
                        passes: Arc::new(ReachDecoratorMaterial {
                            pass: draw.pass.clone(),
                            interface: Arc::clone(&draw.interface),
                            stages: Arc::clone(&draw.stages),
                            texture: draw.texture.clone(),
                            values,
                            stops: Arc::clone(&out.stops),
                            level,
                            levels: Arc::clone(&draw.levels),
                            centre: block.center,
                            radius: block.radius,
                            inverted: draw.inverted.clone(),
                            frame_view: Arc::clone(&out.view),
                            wind: Arc::clone(wind),
                            throttle,
                        }),
                    });
                    // Per type: its subpart, drawn once per instance of that
                    // type (the game's instanced call per type).
                    for (kind, stream) in &streams {
                        let Some((vertices, indices)) = &subparts[*kind] else { continue };
                        let count = indices.len() as u32;
                        scene.meshes.push(MeshEntry {
                            desc: MeshDesc {
                                layout: layout.clone(),
                                vertices: Arc::clone(vertices),
                                indices: Arc::clone(indices),
                                parts: vec![MeshPart { index_start: 0, index_count: count, material, kind: PartKind::Opaque, sort: None }],
                                streams: vec![StreamDesc::per_instance(decorator_instance_layout(), Arc::clone(stream))],
                                bounds,
                            },
                        });
                        // Which level shows is the material's per view
                        // (module doc): the instance itself never fades.
                        scene.instances.push(Instance {
                            mesh: MeshId(scene.meshes.len() as u32 - 1),
                            transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
                            lighting: InstanceLighting::None,
                            cubemap: None,
                            fade: FadeRange::default(),
                            cluster: Some((bsp.bsp, cluster as u16)),
                            tags: DrawableTags::DECORATOR,
                            pick: PickId::new(DECORATOR_PICK_KIND, out.blocks as u32),
                        });
                        placed = true;
                    }
                }
                if !placed {
                    continue;
                }
                out.blocks += 1;
                out.instances += usize::from(block.count);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::math::{RealPoint2d, RealPoint3d, RealVector3d};
    use blam_tags::render_model::RenderVertex;

    /// The instance's inputs as the GL preview feeds them: the packed
    /// position as its bits, the aux bytes as floats, the quaternion's snorm
    /// bytes over 127, the light bytes as they are; the layout covers the
    /// stride with POSITION1 the one integer input.
    #[test]
    fn instance_inputs_follow_the_dx11_declaration() {
        let instance: [u8; 16] = [1, 2, 3, 4, 200, 0, 64, 1, 127, 0x81, 0, 64, 10, 20, 30, 140];
        let inputs = instance_inputs(&instance);
        assert_eq!(inputs.len() + 36, DECORATOR_STRIDE as usize);
        assert_eq!(&inputs[0..4], &[1, 2, 3, 4]);
        let float = |at: usize| f32::from_le_bytes(inputs[at..at + 4].try_into().unwrap());
        assert_eq!((float(4), float(12), float(16)), (200.0, 64.0, 1.0));
        assert_eq!(float(20), 1.0, "127 / 127");
        assert_eq!(float(24), -1.0, "-127 / 127");
        assert_eq!(&inputs[36..40], &[10, 20, 30, 140]);
        let layout = try_decorator_layout().expect("every decorator semantic has a location");
        assert_eq!(layout.attributes.len(), 7);
        let position1 = layout.attributes.iter().find(|a| a.offset == 36).unwrap();
        assert_eq!(position1.format, VertexFormat::Uint32);
        assert_eq!(decorator_shader_file(0), Some("decorator_wind_billboard"));
        assert_eq!(decorator_shader_file(7), None);
    }

    /// A block of two instances of types 0 and 1 repeats each type's
    /// triangle once; an instance naming a missing subpart refuses the
    /// block (the control: a one-subpart model).
    #[test]
    fn blocks_expand_each_instance_by_its_type() {
        let zero = RealVector3d { i: 0.0, j: 0.0, k: 0.0 };
        let uv = RealPoint2d { x: 0.0, y: 0.0 };
        let v = |x: f32| RenderVertex {
            position: RealPoint3d { x, y: 0.0, z: 0.0 },
            texcoord: uv,
            normal: RealVector3d { i: 0.0, j: 0.0, k: 1.0 },
            tangent: zero,
            binormal: zero,
            node_indices: [0; 4],
            node_weights: [0.0; 4],
            lightmap_texcoord: uv,
            vert_color: zero,
            texcoord1: blam_tags::math::RealPoint2d::ZERO,
        };
        let geometry = DecoratorSubpartGeometry { vertices: vec![v(0.0), v(1.0), v(2.0), v(3.0)], subpart_indices: vec![vec![0, 1, 2], vec![1, 2, 3]] };
        let mut buffer = vec![0u8; 32];
        buffer[7] = 0;
        buffer[16 + 7] = 1;
        let block = ReachDecoratorBlock { count: 2, byte_offset: 0, ..Default::default() };
        let bytes = expand_block(&block, &buffer, &geometry).unwrap();
        assert_eq!(bytes.len(), 6 * DECORATOR_STRIDE as usize);
        let x_of = |vertex: usize| f32::from_le_bytes(bytes[vertex * 88..vertex * 88 + 4].try_into().unwrap());
        assert_eq!((x_of(0), x_of(3)), (0.0, 1.0), "the second instance starts its own type's triangle");
        let one = DecoratorSubpartGeometry { subpart_indices: vec![vec![0, 1, 2]], ..geometry };
        assert!(expand_block(&block, &buffer, &one).is_none());
    }

    /// A whole level (mode 16 at 0xA4) stamps 0xA0 and keeps the pattern's
    /// bits; the decal system's mode 10 then stays off the decorator (bit
    /// 5); the stage carries the reference.
    #[test]
    fn decorators_stamp_bits_seven_and_five() {
        let state = decorator_state(false);
        assert_eq!(state.stencil, reach_stencil_mode(MODE_FADE));
        assert_eq!(DECORATOR_STENCIL_REFERENCE, super::super::stipple::fade_value(255, SINGLE_PASS_BITS));
        assert_eq!(state.cull, CullKey::BACK);
        assert_eq!(decorator_state(true).cull, CullKey::NONE);
        let s = state.stencil.state();
        let stamped = DECORATOR_STENCIL_REFERENCE & s.write_mask;
        assert_eq!(stamped, 0xA0);
        let decals = super::super::level_frame::reach_stencil_mode(10).state();
        assert_eq!(stamped & decals.read_mask, 0x20, "mode 10 fails here");
        assert_eq!(decorator_stage().stencil_reference, DECORATOR_STENCIL_REFERENCE);
    }

    /// The shaded sets' pixel light, `saturate(cosine)·contrast.y +
    /// contrast.x` (`DECORATOR_SHADED_LIGHT`), at the contrast the set's
    /// constants carry: forge_halo's ground cover (shaded dark 1.4, bright
    /// −1) lit between 0.4 and 1.4. The control: the contrast left out (the
    /// old constants) multiplies every light by 0, the black silhouettes.
    #[test]
    fn shaded_sets_take_their_contrast() {
        let definition = ReachDecoratorSetDefinition { contrast: [1.4, -1.0, 0.0], translucency: 0.0, wave_flow: [1.0, 2.0, 3.0, 4.0], ..Default::default() };
        let values = set_values(&definition, ([0.0, 0.0, 1.0], [1.0; 3]));
        let of = |name: &str| values.iter().find(|(known, _)| known == name).map(|(_, v)| *v);
        let contrast = of("contrast").expect("the set's contrast is a constant");
        let shade = |c: [f32; 4], cosine: f32| cosine.clamp(0.0, 1.0) * c[1] + c[0];
        assert!((shade(contrast, 0.0) - 1.4).abs() < 1e-6 && (shade(contrast, 1.0) - 0.4).abs() < 1e-6);
        assert_eq!(of("wave_flow"), Some([1.0, 2.0, 3.0, 4.0]));
        assert_eq!(of("translucency"), Some(definition.translucency_constant()));
        assert_eq!(shade([0.0; 4], 0.5), 0.0, "control: no contrast, no light");
    }

    /// forge_halo's ground cover (Base 2–3 to Lod2, Lod2 out over 28–30) at
    /// throttle 1 and a fov whose factor is 1: Base whole near, both levels
    /// through the 2–3 band, Lod2 alone to 28, Lod2 alone fading to 30,
    /// nothing past it; distances are from the block's sphere, less its
    /// radius. The controls: the old rule (the tag's raw `end point0` plus
    /// the radius) hid the block from 3 past its sphere, where the game
    /// still draws Lod2 out to 30; a wider fov (factor 2) halves every
    /// distance.
    #[test]
    fn lods_follow_render_decorators() {
        let lod = |start: f32, end: f32| DecoratorLod { start, end, scale: 0.0, offset: 0.0 };
        let definition = ReachDecoratorSetDefinition { lods: [lod(2.0, 3.0), lod(28.0, 30.0), lod(0.0, 0.0), lod(0.0, 0.0)], ..Default::default() };
        let levels: Vec<DecoratorLod> = definition.postprocessed_levels([true, true, false, false]).iter().map(|l| l.lod).collect();
        let unit = 1.0 / DECORATOR_FOV_FACTOR;
        let shown = |distance: f32, fov: f32| {
            let choice = reach_lod_choice(&levels, reach_lod_distance(distance, 5.0, fov, 1.0));
            (reach_lod_draw(0, choice).is_some(), reach_lod_draw(1, choice).is_some())
        };
        assert_eq!(shown(1.0, unit), (true, false), "inside the sphere: Base whole");
        assert_eq!(shown(5.0 + 1.0, unit), (true, false));
        assert_eq!(shown(5.0 + 2.5, unit), (true, true), "the cross-fade band");
        assert_eq!(shown(5.0 + 10.0, unit), (false, true));
        assert_eq!(shown(5.0 + 29.0, unit), (false, true));
        assert_eq!(shown(5.0 + 30.5, unit), (false, false), "past the last end");
        let (_, fade, next) = reach_lod_choice(&levels, 29.0).unwrap();
        assert!((fade - 0.5).abs() < 1e-5 && !next, "the last level fades to nothing with no next");
        // Control: the old cut (`end point0` + radius = 8) against the game's.
        assert!(5.0 + 10.0 > 3.0 + 5.0 && shown(5.0 + 10.0, unit).1, "the game draws where the old cut hid");
        assert_eq!(shown(5.0 + 20.0, 2.0 * unit), (false, false), "a wider fov halves every distance");
        assert_eq!(shown(5.0 + 10.0, 2.0 * unit), (false, true));
        assert!(reach_lod_choice(&[], 0.0).is_none());
    }

    /// The dissolve through the frame's stencil: at fade 1 a level draws
    /// mode 16 at 0xA4 and passes over every pattern value; at fade 0.5
    /// (byte 127, L 2) the level (mode 16) and its next (mode 20) split every
    /// 4×4 tile of the laid pattern in halves that never overlap and leave no
    /// hole; byte 0 draws nothing, and a level that is neither the choice nor
    /// its next draws nothing. The control: the next drawn in mode 16 too
    /// covers the same half as the level, the other half left empty.
    #[test]
    fn lod_transitions_dissolve_through_the_stencil() {
        use super::super::stipple::{pattern_after, stencil_test};
        let pass = |draw: FadeDraw, x: u32, y: u32| stencil_test(reach_stencil_mode(draw.mode), draw.reference, pattern_after(x, y, 0));
        let tile = |f: &dyn Fn(u32, u32) -> bool| (0..4).flat_map(|y| (0..4).map(move |x| (x, y))).filter(|&(x, y)| f(x, y)).count();
        let whole = reach_lod_draw(0, Some((0, 1.0, false))).unwrap();
        assert_eq!((whole.mode, whole.reference), (MODE_FADE, DECORATOR_STENCIL_REFERENCE));
        assert_eq!(tile(&|x, y| pass(whole, x, y)), 16);
        let half = Some((0, 0.5, true));
        let (level, next) = (reach_lod_draw(0, half).unwrap(), reach_lod_draw(1, half).unwrap());
        assert_eq!((level.mode, level.reference, next.mode, next.reference), (MODE_FADE, 0xA2, MODE_FADE_INVERTED, 0xA2));
        assert_eq!(tile(&|x, y| pass(level, x, y)), 8);
        assert_eq!(tile(&|x, y| pass(level, x, y) ^ pass(next, x, y)), 16, "the halves cover every pixel once");
        assert_eq!(reach_lod_draw(0, Some((0, 0.0, false))), None, "byte 0 draws nothing");
        assert_eq!(reach_lod_draw(1, Some((0, 1.0, false))), None);
        assert_eq!(reach_lod_draw(2, half), None);
        // Control: the next in mode 16 shares the level's half.
        let uninverted = FadeDraw { mode: MODE_FADE, ..next };
        assert_eq!(tile(&|x, y| pass(level, x, y) && pass(uninverted, x, y)), 8);
        assert_eq!(tile(&|x, y| !pass(level, x, y) && !pass(uninverted, x, y)), 8);
    }

    /// A view whose `projection[1][1]` makes the fov factor 1 puts a block
    /// 2.5 past its sphere mid-band: level 0 draws mode 16, its next mode
    /// 20 (what the material's pass and reference take from the frame's
    /// view).
    #[test]
    fn the_frame_view_picks_the_mode_and_reference() {
        let lod = |start: f32, end: f32| DecoratorLod { start, end, scale: 0.0, offset: 0.0 };
        let definition = ReachDecoratorSetDefinition { lods: [lod(2.0, 3.0), lod(28.0, 30.0), lod(0.0, 0.0), lod(0.0, 0.0)], ..Default::default() };
        let levels: Arc<[DecoratorLod]> = definition.postprocessed_levels([true, true, false, false]).iter().map(|l| l.lod).collect();
        // x at the middle of the first band (2.5) for a view whose fov
        // factor is 1 at MCC's throttle (3): 7.5 past a sphere of radius 1.
        let mut view = View::default();
        view.projection[1][1] = DECORATOR_FOV_FACTOR;
        let choice = reach_lod_choice(&levels, reach_lod_distance(8.5, 1.0, reach_fov_scale(&view), DECORATOR_THROTTLE));
        let (k, fade, next) = choice.unwrap();
        assert!(k == 0 && next && (fade - 0.5).abs() < 1e-4, "{choice:?}");
        assert_eq!(reach_lod_draw(1, choice).map(|d| d.mode), Some(MODE_FADE_INVERTED));
        assert_eq!(reach_lod_draw(0, choice).map(|d| d.mode), Some(MODE_FADE));
    }

    /// MCC's throttle: the tag's 1 at the default video setting 2 is 3
    /// (×0.5, ×1, ×3 for settings 0–2, clamped to 8); ground cover whose
    /// last level ends 30 past its sphere draws at 60 and is gone past 90.
    /// The control: the tag's throttle alone (T 1, as the 360 build reads it)
    /// culls it at 31, where MCC still draws.
    #[test]
    fn mcc_scales_the_decorator_distances() {
        assert_eq!(mcc_decorator_throttle(1.0, MCC_VIDEO_SETTING), DECORATOR_THROTTLE);
        assert_eq!((mcc_decorator_throttle(1.0, 0), mcc_decorator_throttle(1.0, 1), mcc_decorator_throttle(4.0, 2)), (0.5, 1.0, 8.0));
        let lod = |start: f32, end: f32| DecoratorLod { start, end, scale: 0.0, offset: 0.0 };
        let definition = ReachDecoratorSetDefinition { lods: [lod(2.0, 3.0), lod(28.0, 30.0), lod(0.0, 0.0), lod(0.0, 0.0)], ..Default::default() };
        let levels: Vec<DecoratorLod> = definition.postprocessed_levels([true, true, false, false]).iter().map(|l| l.lod).collect();
        let unit = 1.0 / DECORATOR_FOV_FACTOR;
        let drawn = |past: f32, throttle: f32| reach_lod_choice(&levels, reach_lod_distance(5.0 + past, 5.0, unit, throttle)).is_some();
        assert!(drawn(60.0, DECORATOR_THROTTLE) && !drawn(91.0, DECORATOR_THROTTLE));
        assert!(!drawn(31.0, TAG_DECORATOR_THROTTLE), "control: the tag's throttle alone culls it");
        assert!(drawn(31.0, DECORATOR_THROTTLE));
    }

    /// Forge World's decorators sway in its wind on the scene clock
    /// (Reach's rule, module doc); controls in
    /// [`wind_moves_decorators`](crate::app::model_preview::next::games::halo4::decorators::wind_moves_decorators).
    #[test]
    fn reach_decorators_sway_in_the_levels_wind() {
        use crate::app::model_preview::next::games::halo4::decorators::{WindRule, wind_moves_decorators};
        let _ = wind_moves_decorators(crate::core::game::GameId::HaloReach, "levels\\multi\\forge_halo\\forge_halo", WindRule::Reach);
    }

    /// REACH-WIND: forge_halo's wind constants at a moment are MCC Reach's
    /// `s_wind_definition::update` (haloreach.dll `0x18077EC2C`, Sapien
    /// `0x14064D900`) stepped frame by frame, ported here from the
    /// disassembly: the 16.16 clock (`+= (int)(dt·65536)`, carried past
    /// 0x10000), direction and speed at it, `speed / 6.818182 / 200` into
    /// bend, oscillation and frequency (every function at range 0.5), the
    /// scrolls `(int)((2²⁰ − along·freq·dt·2²⁰) + scroll) & 0xFFFFF`.
    /// Controls: a second view on an earlier clock (a split) leaves the
    /// first's constants as they were, and Halo 3's scroll rule gives
    /// other constants.
    #[test]
    fn forge_halo_wind_constants_follow_the_game() {
        use crate::app::model_preview::next::games::halo4::decorators::{H4DecoratorWind, WIND_STEP, WindRule};
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let scenario = "levels\\multi\\forge_halo\\forge_halo";
        if !tags.join("levels/multi/forge_halo/forge_halo.scenario").is_file() {
            crate::core::test_kits::skip_missing_kit_file("HaloReach", &tags.join("levels/multi/forge_halo/forge_halo.scenario"));
            return;
        }
        let provider = crate::core::source::store::loose_tags(&tags, GameId::HaloReach, &crate::core::bundled::locate_definitions_root());
        let read = |rule| H4DecoratorWind::read_gen3(&crate::core::source::store::loose_tags(&tags, GameId::HaloReach, &crate::core::bundled::locate_definitions_root()), scenario, rule, &mut |_| None);
        let winds = H4DecoratorWind::read_gen3(&provider, scenario, WindRule::Reach, &mut |_| None);
        let wind = std::sync::Arc::clone(&winds.by_bsp.iter().find(|(bsp, _)| *bsp == 0).expect("BSP 0 names forge_halo_wind").1);
        assert_eq!(wind.gust_size, 25.0);
        // The game's update, frame by frame at the preview's step.
        let eval = |f: &Option<blam_tags::TagFunction>, x: f32| f.as_ref().map_or(0.0, |f| f.evaluate(x, 0.5));
        let game = |frames: usize| -> [[f32; 4]; 2] {
            let (mut whole, mut frac, mut scroll) = (0i32, 0i32, [0i32; 2]);
            let mut out = [[0.0; 4]; 2];
            for _ in 0..frames {
                let dt = WIND_STEP.min(1024.0);
                frac = (dt * 65536.0 + frac as f32) as i32;
                if frac > 0x10000 {
                    whole += frac / 0x10000;
                    frac %= 0x10000;
                }
                let t = frac as f32 * (1.0 / 65536.0) + whole as f32;
                let angle = eval(&wind.direction, t) * std::f32::consts::PI / 180.0;
                let (sin, cos) = (angle.sin(), angle.cos());
                let speed = eval(&wind.speed, t) / 6.818_182 / 200.0;
                let (bend, oscillation, frequency) = (eval(&wind.bend, speed), eval(&wind.oscillation, speed), eval(&wind.frequency, speed));
                for (s, along) in scroll.iter_mut().zip([sin, cos]) {
                    *s = ((1_048_576.0 - along * frequency * dt * 1_048_576.0) + *s as f32) as i32 & 0xF_FFFF;
                }
                out = [
                    [scroll[0] as f32 * (1.0 / 1_048_576.0), scroll[1] as f32 * (1.0 / 1_048_576.0), 1.0 / wind.gust_size, 0.0],
                    [sin * bend, cos * bend, oscillation, t],
                ];
            }
            out
        };
        let close = |a: [[f32; 4]; 2], b: [[f32; 4]; 2], what: &str| {
            for (x, y) in a.iter().flatten().zip(b.iter().flatten()) {
                assert!((x - y).abs() < 2e-3, "{what}: ours {a:?}, the game's {b:?}");
            }
        };
        for frames in [30usize, 95, 900] {
            let seconds = frames as f32 * WIND_STEP;
            let ours = read(WindRule::Reach).constants_at(Some(0), seconds + 1e-4);
            eprintln!("forge_halo wind at {seconds} s: ours {ours:?}, the game's {:?}", game(frames));
            close(ours, game(frames), &format!("{seconds} s"));
        }
        // Control: a split's second view on its own, earlier clock.
        let shared = read(WindRule::Reach);
        let alone = read(WindRule::Reach);
        let mut last = [[0.0; 4]; 2];
        for frame in 1..=60 {
            let first = frame as f32 * WIND_STEP + 10.0 + 1e-4;
            let _ = shared.constants_at(Some(0), first - 7.5);
            last = shared.constants_at(Some(0), first);
            assert_eq!(last, alone.constants_at(Some(0), first), "frame {frame}: the other view moved this one's wind");
        }
        close(last, game(360), "the split's first view");
        // Control: Halo 3's scroll runs the other way.
        let halo3 = read(WindRule::Halo3).constants_at(Some(0), 95.0 * WIND_STEP + 1e-4);
        assert!((halo3[0][0] - game(95)[0][0]).abs() > 1e-3 || (halo3[0][1] - game(95)[0][1]).abs() > 1e-3, "Halo 3's rule scrolls otherwise");
    }


    /// The instanced draw splits the expanded vertex at byte 36: the mesh
    /// keeps position, texcoord and normal, the per-instance stream the
    /// instance inputs from its byte 0, every attribute at its location;
    /// a block's instances group by type (byte 7) in block order, types
    /// ascending, and a subpart's vertices are the expanded vertex's first
    /// 36 bytes. Control: a block reading past its buffer refuses.
    #[test]
    fn instanced_blocks_split_the_expanded_vertex_by_type() {
        let expanded = decorator_layout();
        let (mesh, instance) = (decorator_mesh_layout(), decorator_instance_layout());
        assert_eq!(mesh.attributes.len() + instance.attributes.len(), expanded.attributes.len());
        for a in &expanded.attributes {
            let (layout, offset) = if a.offset < DECORATOR_MESH_STRIDE { (&mesh, a.offset) } else { (&instance, a.offset - DECORATOR_MESH_STRIDE) };
            assert!(layout.attributes.iter().any(|b| b.location == a.location && b.format == a.format && b.offset == offset), "{a:?} kept");
        }
        assert_eq!((mesh.stride, instance.stride), (36, 52));
        assert_ne!(decorator_instanced_layout_id(), expanded.id(), "control: the expanded layout's id");
        let mut buffer = vec![0u8; 48];
        for (i, kind) in [2u8, 0, 2].into_iter().enumerate() {
            buffer[16 * i] = i as u8 + 1;
            buffer[16 * i + 7] = kind;
        }
        let block = ReachDecoratorBlock { count: 3, byte_offset: 0, ..Default::default() };
        let streams = block_type_streams(&block, &buffer).expect("in the buffer");
        let firsts: Vec<(u8, Vec<u8>)> = streams.iter().map(|(k, b)| (*k, b.chunks(52).map(|r| r[0]).collect())).collect();
        assert_eq!(firsts, vec![(0, vec![2]), (2, vec![1, 3])]);
        assert!(block_type_streams(&ReachDecoratorBlock { count: 4, ..block }, &buffer).is_none(), "control: past the buffer");
        let zero = RealVector3d { i: 0.0, j: 0.0, k: 0.0 };
        let uv = RealPoint2d { x: 0.5, y: 0.25 };
        let v = |x: f32| RenderVertex {
            position: RealPoint3d { x, y: 0.0, z: 0.0 },
            texcoord: uv,
            normal: RealVector3d { i: 0.0, j: 0.0, k: 1.0 },
            tangent: zero,
            binormal: zero,
            node_indices: [0; 4],
            node_weights: [0.0; 4],
            lightmap_texcoord: uv,
            vert_color: zero,
            texcoord1: blam_tags::math::RealPoint2d::ZERO,
        };
        let geometry = DecoratorSubpartGeometry { vertices: vec![v(0.0), v(1.0), v(2.0), v(3.0)], subpart_indices: vec![vec![0, 1, 2], vec![1, 2, 3]] };
        let one = ReachDecoratorBlock { count: 1, byte_offset: 16, ..Default::default() };
        let whole = expand_block(&one, &buffer, &geometry).expect("type 0");
        let split = subpart_vertices(&geometry, 0).expect("subpart 0");
        for k in 0..3 {
            assert_eq!(&split[36 * k..36 * k + 36], &whole[88 * k..88 * k + 36]);
            assert_eq!(&block_type_streams(&one, &buffer).unwrap()[0].1[..], &whole[88 * k + 36..88 * k + 88]);
        }
        assert!(subpart_vertices(&geometry, 2).is_none(), "control: no subpart 2");
    }

    /// F15-TREES, with the Reach kit: forge_halo's decorators at the user's
    /// camera (status bar (−79.71, −206.64, 42.76), shot 453; MCC Sapien
    /// shot 454).
    #[cfg(target_os = "macos")]
    mod forge_halo_trees {
        use super::*;
        use blam_sim::scenario::scenario_level_assembly_reach::reach_level_assembly;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use crate::app::model_preview::next::level::debug_frame::visible_level;
        use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
        use crate::core::game::GameId;

        const SHOT: [u32; 2] = [1476, 946];
        const PINES: &str = "forge_halo_tree_pine_3";

        fn forge_halo() -> Option<(std::sync::Arc<LoadedLevel>, ReachDecorators, Vec<Vec<u8>>)> {
            std::env::var("BLAM_TEST_HREK").ok()?;
            let game = GameId::HaloReach;
            let request = LevelRequest {
                tags_root: crate::core::test_kits::kit_tags(game),
                kit_root: None,
                game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: "levels\\multi\\forge_halo\\forge_halo".to_owned(),
                document: None,
                selection: None,
            };
            let started = std::time::Instant::now();
            let loaded = load_level(request).expect("forge_halo loads");
            println!("forge_halo loaded in {:.2?}", started.elapsed());
            let provider = crate::core::source::store::loose_tags(&crate::core::test_kits::kit_tags(game), game, &crate::core::bundled::locate_definitions_root());
            let decorators = reach_level_assembly(&loaded.level, &provider).decorators;
            // The pine set's subparts as the layer meshes them.
            let model = decorators
                .definitions
                .iter()
                .flatten()
                .filter_map(|d| d.render_model.as_ref())
                .find(|m| m.path.contains(PINES))
                .expect("forge_halo places the pine set")
                .clone();
            let tag = provider.read_tag(&model.group, &model.path).expect("the pine model reads");
            let geometry = extract_decorator_subparts(&tag).expect("the pine model's subparts");
            let subparts = (0..geometry.subpart_indices.len()).map(|k| subpart_vertices(&geometry, k).expect("a subpart")).collect();
            Some((loaded, decorators, subparts))
        }

        /// The user's camera, at the game's field of view.
        fn user_camera(loaded: &LoadedLevel) -> FlyingCamera {
            let mut camera = loaded.start_camera();
            (camera.position.x, camera.position.y, camera.position.z) = (-79.71, -206.64, 42.76);
            (camera.yaw, camera.pitch) = (USER_YAW, USER_PITCH);
            camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, SHOT);
            camera
        }

        const USER_YAW: f32 = 1.75;
        const USER_PITCH: f32 = -0.12;

        /// The scene's decorator instances whose mesh is subpart `k` of the
        /// pine set.
        fn pine_instances(loaded: &LoadedLevel, subparts: &[Vec<u8>], k: usize) -> Vec<u32> {
            let scene = &loaded.scene.scene;
            (0..scene.instances.len() as u32)
                .filter(|&i| {
                    let placed = &scene.instances[i as usize];
                    placed.tags.intersects(DrawableTags::DECORATOR) && *scene.meshes[placed.mesh.0 as usize].desc.vertices == *subparts[k]
                })
                .collect()
        }

        /// The LDR picture from `camera` (time 0), all clusters or the
        /// camera's walk, with `hidden` left out of the visible set.
        fn shoot(loaded: &LoadedLevel, gpu: &blam_render::rasterizer::Gpu, caches: &mut blam_render::cache::ResourceCaches, camera: &FlyingCamera, all: bool, hidden: &[u32]) -> (Vec<u8>, Vec<u32>) {
            use blam_render::rasterizer::SceneTargets;
            use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
            use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame};
            use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelMoment, advance_level, draw_until_ready, scene_at};
            let mut state = CameraClusterState::default();
            let mut visible = visible_level(&loaded.level, &loaded.scene, camera, SHOT, all, &mut state);
            let listed: Vec<u32> = visible.visible.instances.iter().map(|(i, _)| *i).collect();
            visible.visible.instances.retain(|(i, _)| !hidden.contains(i));
            if let Some(reach) = &loaded.scene.reach {
                reach.set_frame_visible(&visible.visible);
            }
            advance_level(&loaded.scene, camera, SHOT, LevelMoment::still(0.0));
            let timed = scene_at(&loaded.scene.scene, 0.0);
            let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
            let targets = SceneTargets::new(gpu, SHOT);
            let stats = draw_until_ready(gpu, &frame, &timed, &visible.visible, caches, &camera.view(SHOT), &targets);
            assert_eq!(stats.draws_waiting, 0, "the frame drew whole");
            (read_back_rgba8(gpu, &targets.ldr), listed)
        }

        fn differing(a: &[u8], b: &[u8]) -> usize {
            a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x.iter().zip(y.iter()).any(|(p, q)| p.abs_diff(*q) > 2)).count()
        }

        /// Every block the bake made is placed, each instance once: the
        /// per-type streams (one per block and type, shared by its levels)
        /// hold every instance of every block (MCC draws every block of a
        /// visible cluster: `render_decorators` M `0x140831790`, no
        /// budget). Control: the old expanded draw would have needed far
        /// past its 768 MiB cap (which left out 2300 blocks).
        #[test]
        fn forge_halo_places_every_decorator_block() {
            let Some((loaded, decorators, _)) = forge_halo() else { return };
            let blocks: usize = decorators.bsps.iter().flat_map(|b| b.clusters.iter()).map(Vec::len).sum();
            let instances: usize = decorators.bsps.iter().flat_map(|b| b.clusters.iter().flatten()).map(|b| usize::from(b.count)).sum();
            let placed: usize = decorators.bsps.iter().map(|b| b.placed).sum();
            let scene = &loaded.scene.scene;
            let mut streams: std::collections::HashMap<*const u8, u32> = std::collections::HashMap::new();
            let mut picks = std::collections::HashSet::new();
            let mut expanded: u64 = 0;
            for placed in scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::DECORATOR)) {
                let desc = &scene.meshes[placed.mesh.0 as usize].desc;
                let stream = desc.streams.first().and_then(|s| s.bytes.as_ref()).expect("an instanced decorator");
                let n = desc.stream_instances().expect("a per-instance stream");
                streams.insert(stream.as_ptr(), n);
                picks.insert(placed.pick);
                expanded += u64::from(n) * u64::from(desc.parts[0].index_count) * u64::from(DECORATOR_STRIDE);
            }
            let drawn: u32 = streams.values().sum();
            println!("forge_halo: {blocks} blocks, {instances} instances in blocks ({placed} placed by the bake); scene: {} blocks, {drawn} instances; expanded {} MiB", picks.len(), expanded >> 20);
            assert_eq!(picks.len(), blocks, "every block placed");
            assert_eq!(drawn as usize, instances, "every instance of every block in a stream, once");
            assert!(instances > 130_000, "forge_halo's 134,543 decorators");
            assert!(expanded > 768 << 20, "control: the expanded draw passes the old cap ({} MiB)", expanded >> 20);
        }

        /// The pine set's brown deciduous types (`dissiduous_a`,
        /// `dissiduous_b`: subparts 0 and 1; `pine` 2) draw at the user's
        /// camera: in the camera's visible set, and the picture changes
        /// without them. Control: from 3000 units back and up (every
        /// cluster, the pine blocks in view but past the set's LOD end,
        /// 450 × MCC's throttle 3) they are listed yet change nothing.
        #[test]
        fn forge_halo_deciduous_pines_draw_at_the_users_camera() {
            let Some((loaded, _, subparts)) = forge_halo() else { return };
            assert_eq!(subparts.len(), 3, "dissiduous_a, dissiduous_b, pine");
            let deciduous: Vec<u32> = [0, 1].iter().flat_map(|&k| pine_instances(&loaded, &subparts, k)).collect();
            let pines = pine_instances(&loaded, &subparts, 2);
            println!("pine set: {} deciduous meshes, {} pine meshes", deciduous.len(), pines.len());
            assert!(!deciduous.is_empty() && !pines.is_empty(), "both kinds placed");
            let Some(gpu) = blam_render::harness::device::gpu_for("forge_halo_trees") else { return };
            let mut caches = blam_render::cache::ResourceCaches::new(gpu, blam_render::cache::Budget::default());
            let camera = user_camera(&loaded);
            let (all, listed) = shoot(&loaded, gpu, &mut caches, &camera, false, &[]);
            let seen: Vec<u32> = deciduous.iter().copied().filter(|i| listed.contains(i)).collect();
            let (without, _) = shoot(&loaded, gpu, &mut caches, &camera, false, &deciduous);
            let changed = differing(&all, &without);
            println!("user camera: {} deciduous meshes visible, {changed} px change without them", seen.len());
            assert!(!seen.is_empty(), "deciduous pines in the user camera's visible set");
            assert!(changed > 2000, "the deciduous pines draw at the user's camera ({changed} px)");
            // Control: far back and up, looking at the same hill.
            let mut far = camera;
            let forward = [camera.yaw.cos(), camera.yaw.sin()];
            far.position.x -= 3000.0 * forward[0];
            far.position.y -= 3000.0 * forward[1];
            far.position.z += 600.0;
            far.pitch = -0.2;
            let (far_all, far_listed) = shoot(&loaded, gpu, &mut caches, &far, true, &[]);
            let far_seen = deciduous.iter().filter(|i| far_listed.contains(i)).count();
            let (far_without, _) = shoot(&loaded, gpu, &mut caches, &far, true, &deciduous);
            let far_changed = differing(&far_all, &far_without);
            println!("far camera: {far_seen} deciduous meshes listed, {far_changed} px change without them");
            assert!(far_seen > 0, "control: the pines are in view from far");
            assert_eq!(far_changed, 0, "control: past the LOD end the pines cull");
            if let Ok(out) = std::env::var("BABOON_TREES_OUT") {
                image::save_buffer(format!("{out}/user.png"), &all, SHOT[0], SHOT[1], image::ExtendedColorType::Rgba8).expect("writes");
                image::save_buffer(format!("{out}/user_without_deciduous.png"), &without, SHOT[0], SHOT[1], image::ExtendedColorType::Rgba8).expect("writes");
                image::save_buffer(format!("{out}/far.png"), &far_all, SHOT[0], SHOT[1], image::ExtendedColorType::Rgba8).expect("writes");
            }
        }

        /// F15-DECOLIGHT: the ledge's collision surfaces map onto the
        /// lightmap's imported triangles. Reach remaps every
        /// surface-to-triangle mapping through the lightmap's `per mesh
        /// triangle mapping` when the BSP connects (`reach_tag_test`
        /// `0x14016D900`, before the decorator build), because the sampler
        /// reads the imported geometry, whose triangles are reordered.
        /// Straight-down rays over the cliff ledge (−79…−80.5, −71…−75) hit
        /// structure surfaces whose mapped triangles hold the hit point.
        /// Control: the tag's unmapped triangles (the table inverted) are
        /// 6–236 units off (the ledge's ground cover sampled the cliff
        /// 120 units away, mask 0: black).
        #[test]
        fn forge_halo_ledge_hits_map_onto_their_imported_triangle() {
            use blam_sim::geometry::geometry_sampling::{SamplingOptions, level_sampling_load, point_in_triangle3d};
            use blam_sim::physics::collision_bsp::CollisionTestFlags;
            use blam_tags::math::{RealPoint3d, RealVector3d};
            let Some((loaded, _, _)) = forge_halo() else { return };
            let level = &loaded.level;
            let game = GameId::HaloReach;
            let provider = crate::core::source::store::loose_tags(&crate::core::test_kits::kit_tags(game), game, &crate::core::bundled::locate_definitions_root());
            let mappings = level_sampling_load(&provider, level, SamplingOptions { albedo: false });
            let flags = CollisionTestFlags::new(CollisionTestFlags::FRONT_FACING | CollisionTestFlags::IGNORE_INVISIBLE);
            let (mut hits, mut contained, mut control_contained) = (0, 0, 0);
            for x in [-79.0f32, -79.5, -80.0, -80.5] {
                for y in [-71.0f32, -72.0, -73.0, -74.0, -75.0] {
                    let Some(hit) = level.collision.test_vector(level.active, RealPoint3d { x, y, z: 31.0 }, RealVector3d { i: 0.0, j: 0.0, k: -4.0 }, flags) else { continue };
                    if hit.instance.is_some() {
                        continue;
                    }
                    let bsp = level.bsps.iter().find(|b| b.index == hit.bsp).expect("the hit's BSP");
                    let table = &bsp.lightmap.as_ref().expect("forge_halo's lightmap").triangle_mapping;
                    assert!(!table.is_empty(), "forge_halo's lightmap has a per mesh triangle mapping");
                    let maps = mappings.bsp(hit.bsp).expect("the BSP's sampling");
                    let pt = [hit.point.x, hit.point.y, hit.point.z];
                    // The best error over the surface's triangles, at `last`.
                    let best = |last_of: &dyn Fn(u32, usize) -> Option<u32>| {
                        maps.structure
                            .triangles(hit.surface)
                            .iter()
                            .filter_map(|&(last, section)| {
                                let m = bsp.structure.clusters.get(usize::from(section))?.mesh?;
                                let mesh = bsp.geometry.meshes.get(usize::from(m))?;
                                let l = last_of(last, usize::from(m))? as usize;
                                let ix = mesh.indices.get(l.checked_sub(2)?..=l)?;
                                let p: Vec<[f32; 3]> = ix.iter().map(|&i| mesh.vertices.get(i as usize).map(|v| [v.position.x, v.position.y, v.position.z])).collect::<Option<_>>()?;
                                Some(point_in_triangle3d(pt, p[0], p[1], p[2]).0)
                            })
                            .fold(f32::MIN, f32::max)
                    };
                    let mapped = best(&|last, _| Some(last));
                    // The tag's own triangle: the remapped one's structure triangle.
                    let unmapped = best(&|last, m| {
                        let t = last.checked_sub(2)? / 3;
                        table.get(m)?.iter().position(|&x| x == t).map(|s| 3 * s as u32 + 2)
                    });
                    println!("ray at ({x}, {y}): surface {} at z {:.2}: mapped error {mapped:.5}, unmapped (control) {unmapped:.5}", hit.surface, hit.point.z);
                    hits += 1;
                    contained += usize::from(mapped > -1e-3);
                    control_contained += usize::from(unmapped > -1e-3);
                }
            }
            println!("{hits} structure hits: {contained} in their mapped triangle, {control_contained} in the unmapped (control)");
            assert!(hits >= 15, "the ledge rays meet the structure ({hits})");
            assert_eq!(contained, hits, "every hit lies in its remapped triangle");
            assert_eq!(control_contained, 0, "control: the tag's unmapped triangles miss every hit");
        }

        /// F15-DECOLIGHT: the ledge's ground cover takes the sun: its rays
        /// now sample the ledge itself. `forge_ground_cover` subparts 0
        /// (`forge_grass_a`, scenario type 2) and 2 (`forge_ground_cover_a`,
        /// scenario type 0: the user's black leafy clumps) between (−82.2,
        /// −76.2) and (−78.9, −67.9), z 28.5–29.4. Before the remap 45 of the
        /// 75 grass instances baked sun 0 and light about 0.05 (the cliff's
        /// shadowed texel 120 units away), their neighbours on the same
        /// ledge 250–255 and about 0.15.
        #[test]
        fn forge_halo_ledge_ground_cover_takes_the_sun() {
            let Some((_, decorators, _)) = forge_halo() else { return };
            let near = |p: [f32; 3]| (-82.2..-78.9).contains(&p[0]) && (-76.2..-67.9).contains(&p[1]) && (28.5..29.4).contains(&p[2]);
            // Per subpart 0 and 2: instances, dark, sun 0.
            let mut counts = [[0usize; 3]; 2];
            for bsp in &decorators.bsps {
                for block in bsp.clusters.iter().flatten() {
                    let Some(&set) = bsp.sets.get(usize::from(block.set)) else { continue };
                    if !decorators.definitions[set].as_ref().and_then(|d| d.render_model.as_ref()).is_some_and(|m| m.path.contains("forge_ground_cover")) {
                        continue;
                    }
                    let buffer = &bsp.buffers[usize::from(block.buffer)];
                    for i in 0..usize::from(block.count) {
                        let at = block.byte_offset as usize + 16 * i;
                        let b = &buffer[at..at + 16];
                        let u = blam_sim::decorators::decorator_bake_reach::unpack_uhend3n(u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                        let p: [f32; 3] = std::array::from_fn(|k| u[k] * block.bounds_size[k] + block.bounds_min[k]);
                        let k = match b[7] {
                            0 => 0,
                            2 => 1,
                            _ => continue,
                        };
                        if !near(p) {
                            continue;
                        }
                        let light = f32::from(b[12].max(b[13]).max(b[14])) / 255.0 * 2f32.powf(f32::from(b[15]) / 4.0 - 31.75);
                        counts[k][0] += 1;
                        counts[k][1] += usize::from(light < 0.1);
                        counts[k][2] += usize::from(b[4] == 0);
                    }
                }
            }
            for (name, [count, dark, sunless]) in ["grass (subpart 0)", "leafy cover (subpart 2)"].into_iter().zip(counts) {
                println!("ledge {name}: {count}, {dark} with light below 0.1, {sunless} with sun 0");
                assert!(count >= 10, "the ledge's {name} ({count})");
                assert_eq!(sunless, 0, "every ledge {name} takes the sun");
                assert_eq!(dark, 0, "no ledge {name} dark");
            }
            assert!(counts[0][0] >= 70, "the ledge's grass ({})", counts[0][0]);
        }
    }
}
