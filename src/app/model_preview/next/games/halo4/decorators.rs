//! Halo 4's decorators on the wgpu renderer: H4-A's rebuild
//! (`structure_bsp_build_decorators_from_scenario` M `0x1401572A0`: per
//! cluster blocks, one 16-byte instance buffer per set, the light baked in as
//! RGBk) drawn as the game draws them, then moved into the light.
//!
//! # Stage 5: the draw (`c_structure_renderer::render_decorators`, M `0x1408FA170`)
//!
//! Each set draws with explicit shader `[47, 70, 71, 72, 73, 82, 203]`
//! `[render shader]` (`rasterizer_globals.explicit shaders`, read through
//! [`h4_explicit_path`]), entry 0 (the `_default` technique's `decorator`
//! pass), z mode 0 (test and write), colour write 15 on target 0, blend 0,
//! stencil mode 9, cull mode 1 for a two-sided set (`render flags` bit 0),
//! else 2; the set's `texture` at slot 0. The pixel stage returns
//! `PackRGBk(texture × light)` into the albedo target: the light is in the
//! vertex stage (the instance's baked RGBk plus the sun term), the exposure
//! is stage 12's.
//!
//! Stencil mode 9 (`c_rasterizer_states::set_stencil_mode`, M `0x140857E90`,
//! read): ALWAYS, pass REPLACE, read mask 0, write mask 0xA0, reference 0xA0.
//!
//! The instance input (`s_decorator_instance_input`, DX11) is Reach's, so the
//! vertex records are Reach's ([`reach::decorators`]'s `expand_block`, the
//! CPU expansion of each block: the renderer has one vertex stream), but for
//! the rotation's normalisation: H4-A packs `round(q·√scale·127/√5)`
//! (`compress_placement` M `0x140155830`), so `|q|² = scale/5` and the vertex
//! compression multiplies 5 back (the GL preview's `InstanceLayout::Halo4`).
//!
//! # Constants
//!
//! - per BSP (`render_decorators`' per-cluster sun, ids 0x17000C / 0x17000D):
//!   with the `Lbsp` floating-shadow flag (0x200) the direction is −(Lbsp
//!   +36) with `w = 1/max(dir.z, 0.001)` and the intensity the mean of
//!   `Lbsp +48..+56` over π on all three; else (0, 0, 1) and 0
//!   ([`decorator_sun`]);
//! - per set (ids 0x490003 ← dctr +100, 0x490004 ← +116, 0x4A0000 ← +132):
//!   `translucency` = (translucency A, B, C, translucency), `wave_flow` =
//!   (wavelength X, Y, wave speed, wave frequency), `contrast` = (shaded
//!   dark, shaded bright, unused1), as the loose tag holds them (the load's
//!   postprocess of A–C is not run: only the simple lights read them, which
//!   MCC never fills, 2-h4 §8.4);
//! - per block (id 0x490000): `instance_compression_offset/scale` = its
//!   bounds' min and size.
//!
//! Left as the preview has them [inferred, deviations named]: the simple
//! lights (`v_simple_light_count` 0, MCC's own state, 2-h4 §8.4); the wind
//! still (`wind_data*` 0, the wind texture black: the sway is the clock's);
//! `instance_data` 0, so the vertex index fade is whole (the game's
//! `(N, n, N·b, 0.5/max(1, n − N·b))` only fades with decimation, which this
//! renderer's per-block CPU expansion cannot index); only the `Base` model is
//! drawn, out to `S · end point0` with `S` = 1 (the throttle's `decorator
//! fade dist scale` and the fov scale are not read), the `Lod2..4` models are
//! not; the block's own cull `(1 − early cull)(radius + S·end point3)`.
//!
//! # Stage 12: the single-pass composite (`apply_lightmap_shadows_to_single_pass`, M `0x1408B55C0`)
//!
//! Read: explicit 144 (`shadow_single_pass_apply`), vertex type 7 (the
//! screen), entry 0; alpha blend 0 (opaque), z mode 2 (no depth test), stencil
//! mode 25 (`byte_1424A11CD`, 1), cull mode 1, colour write 15; slot 0 the
//! shadow mask (surface 2), slot 1 the albedo (surface 13), onto the
//! accumulation (`setup_targets_static_lighting`), after static lighting.
//! Stencil mode 25: EQUAL, KEEP, read mask 0x80, write mask 0, reference
//! 0x80. Its pixel stage writes `(UnpackRGBk(albedo) · shadow · exposure.r,
//! 0)`.

use std::sync::Arc;

use blam_sim::decorators::decorator_bake_halo4::{Halo4BspDecorators, Halo4DecoratorBlock};
use blam_sim::decorators::decorator_bake_reach::{ReachDecoratorBlock, ReachDecoratorSetDefinition};
use blam_sim::tag_files::TagProvider;
use blam_tags::render_model::{DecoratorSubpartGeometry, extract_decorator_subparts};

use super::fog::{fog_layout, fog_quad};
use super::level_frame::{ALBEDO_TARGET, SHADOW_MASK_TARGET};
use super::shaders::H4Shaders;
use crate::app::model_preview::gen3::shaders::Gen3Value;
use crate::app::model_preview::h4::lighting::h4_frame_value;
use crate::app::model_preview::h4::materials::shaders::{ExplicitStage, h4_explicit_path};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::games::halo3::level_frame::{BitmapSource, constant_texture};
use crate::app::model_preview::next::games::halo3::materials::{MemberValue, patch_stage, write_member};
use crate::app::model_preview::next::games::reach::decorators::{decorator_layout, expand_block, DECORATOR_STRIDE};
use crate::app::model_preview::next::gpu::pipeline::{CompareKey, CullKey, StencilKey};
use crate::app::model_preview::next::gpu::{Filter, PassState, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::instance::DistanceFade;
use crate::app::model_preview::next::scene::material::{DrawContext, MaterialTexture};
use crate::app::model_preview::next::scene::{
    Aabb, DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshDesc, MeshEntry, MeshId, MeshPart, PartKind,
    PassRef, PickId, Scene, VertexKind,
};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::{PassFilter, Select, StageDesc, StageKind, StageView, TargetSet};
use crate::core::hlsl::emit::{Backend, Stage, TranslateOptions, link, translate};
use crate::core::shader_interface::{TextureKind as InterfaceTextureKind, WgpuInterface};
use crate::core::source::TagSource;

/// The decorator stage's entry.
pub const DECORATOR: EntryName = EntryName("halo4_decorator");
/// Stage 12's entry.
pub const SINGLE_PASS_COMPOSITE: EntryName = EntryName("halo4_single_pass_composite");

/// `render_decorators`' explicit shaders by `render shader` (2-h4 §6.3).
pub const DECORATOR_EXPLICIT: [usize; 7] = [47, 70, 71, 72, 73, 82, 203];
/// `shadow_single_pass_apply`.
pub const SINGLE_PASS_APPLY_EXPLICIT: usize = 144;

/// Stencil mode 9's reference, and mode 25's.
pub const DECORATOR_STENCIL_REFERENCE: u32 = 0xA0;
pub const COMPOSITE_STENCIL_REFERENCE: u32 = 0x80;

/// The pick kind of a decorator block (kinds are 4 bits; the H4 sky is 14).
pub const DECORATOR_PICK_KIND: u8 = 15;

/// Expanded bytes past which blocks are left out (and counted).
pub const DECORATOR_BYTES_LIMIT: u64 = 768 << 20;

/// The vertex compression that multiplies `|q|² = scale/5` back.
pub const VERTEX_SCALE: f32 = 5.0;

/// Halo 4's stencil modes the decorators use (`set_stencil_mode`, M
/// `0x140857E90`, read): 9 stamps, 25 tests; any other is none here.
pub fn h4_stencil_mode(mode: u8) -> StencilKey {
    use wgpu::{CompareFunction as C, StencilOperation as O};
    let state = |compare, pass_op, read_mask, write_mask| {
        let face = wgpu::StencilFaceState { compare, fail_op: O::Keep, depth_fail_op: O::Keep, pass_op };
        StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask, write_mask })
    };
    match mode {
        9 => state(C::Always, O::Replace, 0x00, 0xA0),
        25 => state(C::Equal, O::Keep, 0x80, 0x00),
        _ => StencilKey::NONE,
    }
}

/// The decorators' state: depth tested and written, stencil mode 9, back
/// faces culled unless two sided, target 0 alone written, opaque (the
/// shader clips at its 0.5 alpha test).
pub fn decorator_state(two_sided: bool) -> PassState {
    PassState {
        depth_write: true,
        cull: if two_sided { CullKey::NONE } else { CullKey::BACK },
        stencil: h4_stencil_mode(9),
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8, 0, 0, 0],
        ..PassState::default()
    }
}

/// Stage 12's state: opaque, no depth test, stencil mode 25.
pub fn composite_state() -> PassState {
    PassState {
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        stencil: h4_stencil_mode(25),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    }
}

/// Stage 5's decorator draw: into the albedo with the depth, mode 9's
/// reference.
pub fn decorator_stage() -> StageDesc {
    StageDesc {
        name: "decorators",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![ALBEDO_TARGET], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::DECORATOR, pass: PassFilter::All },
        entry: DECORATOR,
        stencil_reference: DECORATOR_STENCIL_REFERENCE,
        ..StageDesc::default()
    }
}

/// Stage 12 on scene instance `quad`: onto the accumulation, the depth
/// attached read-only for the stencil test, mode 25's reference; its own
/// visible set (the pass reads no view).
pub fn composite_stage(quad: u32) -> StageDesc {
    let visible = crate::app::model_preview::next::scene::VisibleSet { instances: vec![(quad, 1.0)], objects: Vec::new() };
    StageDesc {
        name: "single-pass composite",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
        entry: SINGLE_PASS_COMPOSITE,
        stencil_reference: COMPOSITE_STENCIL_REFERENCE,
        depth_read_only: true,
        view: Some(Arc::new(StageView { view: View::default(), visible: Some(visible), viewport: None })),
        ..StageDesc::default()
    }
}

/// The per-BSP sun the decorators read (module doc): `(direction with w,
/// intensity)`.
pub fn decorator_sun(baked: Option<([f32; 3], [f32; 3])>) -> ([f32; 4], [f32; 4]) {
    match baked {
        Some((d, i)) => {
            let dir = [-d[0], -d[1], -d[2]];
            let m = (i[0] + i[1] + i[2]) / 3.0 / std::f32::consts::PI;
            ([dir[0], dir[1], dir[2], 1.0 / dir[2].max(0.001)], [m, m, m, 0.0])
        }
        None => ([0.0, 0.0, 1.0, 1.0], [0.0; 4]),
    }
}

/// How far a block draws (module doc): the `Base` model out to `end
/// point0` (`S` = 1), within the block's own cull; `None` draws at any
/// distance (both ends 0).
pub fn block_draw_distance(definition: &ReachDecoratorSetDefinition, early_cull: f32, radius: f32) -> Option<f32> {
    let lod0 = definition.lods[0].end;
    let end3 = definition.lods[3].end;
    let cull = (end3 > 0.0).then(|| (1.0 - early_cull) * (radius + end3));
    match (lod0 > 0.0, cull) {
        (true, Some(cull)) => Some(lod0.min(cull)),
        (true, None) => Some(lod0),
        (false, cull) => cull,
    }
}

/// One explicit pass, both stages translated with the wgpu back end
/// (`integer_inputs` fed as integers), linked, and patched for the renderer
/// (the header in the block, y turned): `(stages, vertex id, fragment id,
/// interface)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn translated_pass(
    shaders: &mut H4Shaders,
    vertex_path: &str,
    pixel_path: &str,
    technique: &str,
    passes: (&str, &str),
    integer_inputs: &[&str],
    states: &[(&str, u32)],
    label: &'static str,
) -> Result<(Vec<ShaderStage>, ShaderId, ShaderId, Arc<WgpuInterface>), String> {
    let vertex_program = shaders.program(vertex_path)?;
    let pixel_program = shaders.program(pixel_path)?;
    let vs = vertex_program.pass_function(technique, passes.0, "vs").ok_or_else(|| format!("{vertex_path}: no vs in {technique}/{}", passes.0))?;
    let ps = pixel_program.pass_function(technique, passes.1, "ps").ok_or_else(|| format!("{pixel_path}: no ps in {technique}/{}", passes.1))?;
    let vertex = translate(&vertex_program, &vs.function, Stage::Vertex, &TranslateOptions { arguments: &vs.arguments, integer_inputs, backend: Backend::Wgpu450, sampler_states: states })?;
    let pixel = translate(&pixel_program, &ps.function, Stage::Pixel, &TranslateOptions { arguments: &ps.arguments, integer_inputs, backend: Backend::Wgpu450, sampler_states: states })?;
    let linked = link(&vertex, &pixel, states)?;
    let make = |text: &str, kind: Stage| -> Result<ShaderStage, String> {
        let patched = patch_stage(text, kind, DepthConvention::Direct)?;
        Ok(ShaderStage { label, source: StageSource::Glsl { source: Arc::from(patched), fragment: kind == Stage::Pixel }, entry: "main".to_owned() })
    };
    let vertex_stage = make(&linked.vertex, Stage::Vertex)?;
    let pixel_stage = make(&linked.pixel, Stage::Pixel)?;
    let (vertex_id, pixel_id) = (vertex_stage.id(), pixel_stage.id());
    Ok((vec![vertex_stage, pixel_stage], vertex_id, pixel_id, Arc::new(linked.interface)))
}

/// `block` as Reach's expansion reads it (count and offset are all it
/// reads).
fn as_reach_block(block: &Halo4DecoratorBlock) -> ReachDecoratorBlock {
    ReachDecoratorBlock { count: block.count, byte_offset: block.byte_offset, ..ReachDecoratorBlock::default() }
}

/// One block's material: the set's pass and texture, the block's
/// compression, the set's and BSP's constants.
pub struct H4DecoratorMaterial {
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Arc<[ShaderStage]>,
    texture: Option<MaterialTexture>,
    /// Constants by member name.
    values: Vec<(String, [f32; 4])>,
}

impl H4DecoratorMaterial {
    fn value(&self, name: &str, view: &View) -> Option<MemberValue> {
        match name {
            "vs_view_view_projection_matrix" => {
                let vp = view.view_projection();
                return Some(MemberValue::Matrix(std::array::from_fn(|i| vp[i / 4][i % 4])));
            }
            "vs_view_camera_position" | "ps_camera_position" => {
                let [x, y, z] = view.position;
                return Some(MemberValue::Value(Gen3Value::Floats([x, y, z, 0.0])));
            }
            "v_simple_light_count" => return Some(MemberValue::Value(Gen3Value::Integer(0))),
            _ => {}
        }
        if let Some((_, v)) = self.values.iter().find(|(known, _)| known == name) {
            return Some(MemberValue::Value(Gen3Value::Floats(*v)));
        }
        h4_frame_value(name).map(MemberValue::Value)
    }
}

impl MaterialPasses for H4DecoratorMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == DECORATOR).then(|| self.pass.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The set's texture at `diffuse_texture`; black for the wind (held
    /// still); white for anything else.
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
                    constant_texture(binding.kind, [0, 0, 0, 255])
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
        for member in &block.members {
            if let Some(value) = self.value(&member.name, draw.view) {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// Stage 12's material: explicit 144 on the screen quad.
pub struct H4SinglePassComposite {
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Vec<ShaderStage>,
}

impl H4SinglePassComposite {
    pub fn new(shaders: &mut H4Shaders, source: &TagSource) -> Result<Self, String> {
        let reader = TagReader::new(source);
        let vertex_path = h4_explicit_path(&reader, SINGLE_PASS_APPLY_EXPLICIT, ExplicitStage::Vertex)?;
        let pixel_path = h4_explicit_path(&reader, SINGLE_PASS_APPLY_EXPLICIT, ExplicitStage::Pixel)?;
        let (stages, vertex, fragment, interface) = translated_pass(shaders, &vertex_path, &pixel_path, "_default", ("screen", "screen"), &[], &[], "halo4 single-pass composite")?;
        let pass = PassRef { vertex, fragment: Some(fragment), layout: fog_layout().id(), interface: Some(interface.clone()), state: composite_state() };
        Ok(Self { pass, interface, stages })
    }
}

impl MaterialPasses for H4SinglePassComposite {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == SINGLE_PASS_COMPOSITE).then(|| self.pass.clone())
    }

    /// Slot 0 the shadow mask, slot 1 the albedo, both fetched by pixel.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = (entry, draw);
        let mut bindings: Vec<_> = self.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        bindings
            .iter()
            .map(|binding| match binding.name.as_str() {
                name if name.starts_with("shadow_sampler") => MaterialTexture::frame(SHADOW_MASK_TARGET, SamplerState::point_clamp()),
                name if name.starts_with("image_sampler") => MaterialTexture::frame(ALBEDO_TARGET, SamplerState::point_clamp()),
                _ => constant_texture(binding.kind, [255; 4]),
            })
            .collect()
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = (entry, draw);
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            if let Some(value) = h4_frame_value(&member.name) {
                write_member(&mut bytes, member, &MemberValue::Value(value));
            }
        }
        bytes
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The composite's quad (`s_screen_vertex`, the fog's).
pub fn composite_quad(material: MaterialId) -> MeshDesc {
    fog_quad(&[material])
}

/// A set's model, texture, pass and constants, made once.
struct SetDraw {
    geometry: DecoratorSubpartGeometry,
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Arc<[ShaderStage]>,
    texture: Option<MaterialTexture>,
    values: Vec<(String, [f32; 4])>,
    early_cull: f32,
}

/// What [`h4_decorators_layer`] added.
#[derive(Debug, Clone, Default)]
pub struct H4DecoratorsBuilt {
    pub blocks: usize,
    pub instances: usize,
    pub bytes: u64,
    pub left_out: usize,
    pub notes: Vec<String>,
}

/// The decorator set's own constants (module doc), by offset +100, +116,
/// +132, and its `early cull` (+148).
fn set_constants(p: &mut dyn TagProvider, set: &blam_sim::tag_files::TagRef) -> (Vec<(String, [f32; 4])>, f32) {
    let Ok(tag) = p.read_tag(&set.group, &set.path) else { return (Vec::new(), 0.0) };
    let root = tag.root();
    let r = |name: &str| root.read_real(name).unwrap_or(0.0);
    let values = vec![
        ("translucency".to_owned(), [r("translucency A"), r("translucency B"), r("translucency C"), r("translucency")]),
        ("wave_flow".to_owned(), [r("wavelength X"), r("wavelength Y"), r("wave speed"), r("wave frequency")]),
        ("contrast".to_owned(), [r("shaded dark"), r("shaded bright"), r("unused1"), 0.0]),
    ];
    (values, r("early cull"))
}

/// The set's draw: its model's subparts, its explicit shader, its texture.
fn set_draw(p: &mut dyn TagProvider, source: &TagSource, shaders: &mut H4Shaders, set: Option<&blam_sim::tag_files::TagRef>, definition: &ReachDecoratorSetDefinition) -> Result<SetDraw, String> {
    let model = definition.render_model.as_ref().ok_or("no render model")?;
    let tag = p.read_tag(&model.group, &model.path).map_err(|e| format!("{}: {e:?}", model.path))?;
    let geometry = extract_decorator_subparts(&tag).ok_or_else(|| format!("{}: no decorator geometry", model.path))?;
    let index = *DECORATOR_EXPLICIT.get(usize::from(definition.render_shader)).ok_or_else(|| format!("render shader {} is no Halo 4 option", definition.render_shader))?;
    let reader = TagReader::new(source);
    let vertex_path = h4_explicit_path(&reader, index, ExplicitStage::Vertex)?;
    let pixel_path = h4_explicit_path(&reader, index, ExplicitStage::Pixel)?;
    let (stages, vertex, fragment, interface) =
        translated_pass(shaders, &vertex_path, &pixel_path, "_default", ("decorator", "decorator"), &["POSITION1"], &[], "halo4 decorator")?;
    let pass = PassRef { vertex, fragment: Some(fragment), layout: decorator_layout().id(), interface: Some(interface.clone()), state: decorator_state(definition.render_flags & 1 != 0) };
    let sampler = SamplerState { filter: Filter::Trilinear, ..SamplerState::wrap() };
    let texture = definition.texture.as_ref().map(|t| BitmapSource { source: source.clone(), path: t.path.clone(), image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler));
    let (mut values, early_cull) = set.map(|set| set_constants(p, set)).unwrap_or_default();
    values.extend([
        ("vs_mesh_position_compression_scale".to_owned(), [VERTEX_SCALE, VERTEX_SCALE, VERTEX_SCALE, 1.0]),
        ("vs_mesh_position_compression_offset".to_owned(), [0.0; 4]),
        ("vs_mesh_uv_compression_scale_offset".to_owned(), [1.0, 1.0, 0.0, 0.0]),
        ("instance_data".to_owned(), [0.0; 4]),
        ("wind_data".to_owned(), [0.0; 4]),
        ("wind_data2".to_owned(), [0.0; 4]),
    ]);
    Ok(SetDraw { geometry, pass, interface, stages: Arc::from(stages), texture, values, early_cull })
}

/// Every BSP's decorator blocks into `scene`: a mesh and material per block,
/// in its cluster, tagged `DECORATOR`, culled by the block's bounds and
/// faded out past [`block_draw_distance`]. `definitions` and `sets` are by
/// input set (`halo4_decorator_inputs_load`'s order, which
/// `Halo4BspDecorators::sets` indexes); `sun_of` gives a BSP's baked sun.
pub fn h4_decorators_layer(
    scene: &mut Scene,
    bsps: &[Halo4BspDecorators],
    definitions: &[(Option<blam_sim::tag_files::TagRef>, Option<ReachDecoratorSetDefinition>)],
    p: &mut dyn TagProvider,
    source: &TagSource,
    shaders: &mut H4Shaders,
    sun_of: &dyn Fn(u8) -> Option<([f32; 3], [f32; 3])>,
) -> H4DecoratorsBuilt {
    let mut out = H4DecoratorsBuilt::default();
    let mut sets: Vec<Option<Option<SetDraw>>> = (0..definitions.len()).map(|_| None).collect();
    let layout = decorator_layout();
    for bsp in bsps {
        let (direction, intensity) = decorator_sun(sun_of(bsp.bsp));
        for (cluster, blocks) in bsp.clusters.iter().enumerate() {
            for block in blocks {
                let Some(&input) = bsp.sets.get(usize::from(block.set)) else { continue };
                let Some((set_ref, Some(definition))) = definitions.get(input) else { continue };
                let slot = &mut sets[input];
                if slot.is_none() {
                    *slot = Some(match set_draw(p, source, shaders, set_ref.as_ref(), definition) {
                        Ok(made) => Some(made),
                        Err(why) => {
                            out.notes.push(format!("decorator set {input}: {why}"));
                            None
                        }
                    });
                }
                let Some(Some(draw)) = slot.as_ref() else { continue };
                let Some(buffer) = bsp.buffers.get(usize::from(block.set)) else { continue };
                let Some(vertices) = expand_block(&as_reach_block(block), buffer, &draw.geometry) else {
                    out.notes.push(format!("BSP {} cluster {cluster}: a block names a subpart its model lacks", bsp.bsp));
                    continue;
                };
                if vertices.is_empty() {
                    continue;
                }
                if out.bytes + vertices.len() as u64 > DECORATOR_BYTES_LIMIT {
                    out.left_out += 1;
                    continue;
                }
                out.bytes += vertices.len() as u64;
                let count = vertices.len() as u32 / DECORATOR_STRIDE;
                let mut values = draw.values.clone();
                let [x, y, z] = block.bounds_min;
                let [sx, sy, sz] = block.bounds_size;
                values.push(("instance_compression_offset".to_owned(), [x, y, z, 1.0]));
                values.push(("instance_compression_scale".to_owned(), [sx, sy, sz, 1.0]));
                values.push(("vs_analytical_light_direction".to_owned(), direction));
                values.push(("vs_analytical_light_intensity".to_owned(), intensity));
                let material = MaterialId(scene.materials.len() as u32);
                scene.materials.push(MaterialEntry {
                    passes: Arc::new(H4DecoratorMaterial {
                        pass: draw.pass.clone(),
                        interface: Arc::clone(&draw.interface),
                        stages: Arc::clone(&draw.stages),
                        texture: draw.texture.clone(),
                        values,
                    }),
                });
                // The block's bounds hold every placement's model box.
                let bounds = Aabb { min: [x, y, z], max: [x + sx, y + sy, z + sz] };
                scene.meshes.push(MeshEntry {
                    desc: MeshDesc {
                        layout: layout.clone(),
                        vertices: Arc::from(vertices),
                        indices: Arc::from((0..count).collect::<Vec<u32>>()),
                        parts: vec![MeshPart { index_start: 0, index_count: count, material, kind: PartKind::Opaque, sort: None }],
                        streams: Vec::new(),
                        bounds,
                    },
                });
                let fade = match block_draw_distance(definition, draw.early_cull, block.radius) {
                    Some(disappear) => FadeRange { distance: Some(DistanceFade::Linear { begin: disappear - 1e-3, disappear }), ..FadeRange::default() },
                    None => FadeRange::default(),
                };
                scene.instances.push(Instance {
                    mesh: MeshId(scene.meshes.len() as u32 - 1),
                    transform: crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM,
                    lighting: InstanceLighting::None,
                    cubemap: None,
                    fade,
                    cluster: Some((bsp.bsp, cluster as u16)),
                    tags: DrawableTags::DECORATOR,
                    pick: PickId::new(DECORATOR_PICK_KIND, out.blocks as u32),
                });
                out.blocks += 1;
                out.instances += usize::from(block.count);
            }
        }
    }
    if out.left_out > 0 {
        out.notes.push(format!("{} decorator blocks past {} MiB left out", out.left_out, DECORATOR_BYTES_LIMIT >> 20));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mode 9 stamps 0xA0 whatever is there; mode 25 then passes only where
    /// bit 7 is set (the control: a pixel mode 9 never stamped, stencil 0,
    /// and one stamped only bit 5, both fail).
    #[test]
    fn mode_nine_stamps_what_mode_twenty_five_finds() {
        let stamp = h4_stencil_mode(9).state();
        assert_eq!(stamp.front.compare, wgpu::CompareFunction::Always);
        assert_eq!(stamp.front.pass_op, wgpu::StencilOperation::Replace);
        let stamped = (0x0Fu32 & !stamp.write_mask) | (DECORATOR_STENCIL_REFERENCE & stamp.write_mask);
        let test = h4_stencil_mode(25).state();
        assert_eq!((test.write_mask, test.front.compare), (0, wgpu::CompareFunction::Equal));
        let passes = |value: u32| (value & test.read_mask) == (COMPOSITE_STENCIL_REFERENCE & test.read_mask);
        assert!(passes(stamped), "a decorator pixel is composited");
        assert!(!passes(0), "the control: an unstamped pixel keeps its static lighting");
        assert!(!passes(0x20), "bit 5 alone is not a single-pass pixel");
        assert_eq!(decorator_state(false).stencil, h4_stencil_mode(9));
        assert_eq!(decorator_state(true).cull, CullKey::NONE);
        assert_eq!(decorator_state(false).write_mask[1], 0, "only the albedo is written");
        assert_eq!(composite_state().depth_compare.function(), wgpu::CompareFunction::Always, "z mode 2: no depth test");
        assert_eq!(h4_stencil_mode(10), StencilKey::NONE);
    }

    /// The sun: the floating-shadow light reversed, its mean over π, `w` the
    /// inverse of z; without one, up and dark (the control).
    #[test]
    fn the_decorator_sun_follows_the_lightmap() {
        let (d, i) = decorator_sun(Some(([0.0, 0.0, -1.0], [3.0, 6.0, 9.0])));
        assert_eq!(d, [0.0, 0.0, 1.0, 1.0]);
        assert!((i[0] - 6.0 / std::f32::consts::PI).abs() < 1e-6 && i[0] == i[2]);
        let (low, _) = decorator_sun(Some(([1.0, 0.0, 0.0], [1.0; 3])));
        assert!((low[3] - 1000.0).abs() < 0.01, "w clamps at 1/0.001");
        assert_eq!(decorator_sun(None), ([0.0, 0.0, 1.0, 1.0], [0.0; 4]));
    }

    /// `Base` draws to `end point0`, within the block cull of `end point3`;
    /// with neither, always (the control: a later LOD's end does not extend
    /// the base model).
    #[test]
    fn the_base_model_draws_to_its_first_end() {
        let mut def = ReachDecoratorSetDefinition::default();
        assert_eq!(block_draw_distance(&def, 0.0, 2.0), None);
        def.lods[0].end = 30.0;
        def.lods[3].end = 100.0;
        assert_eq!(block_draw_distance(&def, 0.0, 2.0), Some(30.0));
        def.lods[0].end = 0.0;
        assert_eq!(block_draw_distance(&def, 0.5, 2.0), Some(51.0), "(1 − early)(radius + end3)");
        def.lods[0].end = 200.0;
        assert_eq!(block_draw_distance(&def, 0.0, 2.0), Some(102.0));
    }

    /// The explicit table is the game's seven, in `render shader` order.
    #[test]
    fn explicit_shaders_by_render_shader() {
        assert_eq!(DECORATOR_EXPLICIT[0], 47);
        assert_eq!(DECORATOR_EXPLICIT[6], 203);
        assert_eq!(DECORATOR_EXPLICIT.get(7), None);
    }

    /// With `BLAM_TEST_H4EK`: every decorator explicit shader and 144 build
    /// their passes (naga-validated), and the decorator's integer
    /// `POSITION1` is in its layout as an integer.
    #[test]
    fn halo4_decorator_passes_build() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        use crate::core::hlsl::wgpu_tests::naga_check;
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_decorator_passes_build: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&source);
        let reader = TagReader::new(&source);
        let mut built = 0;
        let mut failures = Vec::new();
        for (k, index) in DECORATOR_EXPLICIT.iter().enumerate() {
            let paths = h4_explicit_path(&reader, *index, ExplicitStage::Vertex).and_then(|v| Ok((v, h4_explicit_path(&reader, *index, ExplicitStage::Pixel)?)));
            let made = paths.and_then(|(v, p)| translated_pass(&mut shaders, &v, &p, "_default", ("decorator", "decorator"), &["POSITION1"], &[], "test"));
            match made {
                Ok((stages, ..)) => {
                    for stage in &stages {
                        let StageSource::Glsl { source, fragment } = &stage.source else { continue };
                        if let Err(e) = naga_check(source, if *fragment { Stage::Pixel } else { Stage::Vertex }) {
                            failures.push(format!("{k}: {e}"));
                        }
                    }
                    built += 1;
                }
                Err(e) => failures.push(format!("explicit {index}: {e}")),
            }
        }
        let composite = H4SinglePassComposite::new(&mut shaders, &source);
        eprintln!("NOTE decorators: {built} of 7 explicit passes built; composite {}", if composite.is_ok() { "built" } else { "failed" });
        for f in &failures {
            eprintln!("NOTE FAIL {f}");
        }
        assert!(failures.is_empty());
        assert!(composite.is_ok(), "{:?}", composite.err());
        let position1 = decorator_layout().attributes.iter().find(|a| a.offset == 36).map(|a| a.format);
        assert_eq!(position1, Some(crate::app::model_preview::next::scene::mesh::VertexFormat::Uint32));
    }
}
