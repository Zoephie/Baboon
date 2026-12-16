//! A Halo 3 or ODST `.decorator_set` opened on its own, on the wgpu object
//! view: the GL preview's decorator-set preview (`decorators::gpu`, the
//! gen3 pipeline's instanced draw) drawn through the level's decorator
//! layer (`decorators::halo3_decorators`).
//!
//! - **Placements**: the preview's own patch (`decorators::layout`), packed
//!   as the GL preview packs them (`decorators::pack`, Halo 3's 16-byte
//!   instance, lit by the preview's probe) and handed to the level layer
//!   as one cluster's groups of one set. ODST's quaternion bytes are
//!   re-signed: its shader reads them `SNORM` (`decorators::decorator_layout_for`).
//! - **Meshes**: the types the visible batches name
//!   (`DecoratorSet::type_of_region`), each type's mesh at the Distance
//!   card's level as the level layer's subpart triangles.
//! - **The draw**: the set's explicit shader (`render shader`), stencil
//!   mode `decorators`, written into the albedo target in the albedo stage,
//!   then the PC's albedo copy into the lit target (`level_frame::
//!   albedo_copy_shader`: the decorators write their lit colour there) and
//!   the object frame's composite. The sun is the one `render_decorators`
//!   sets before a level's sky gives its own (straight up, white).
//! - **Fade**: the set's `start fade` / `end fade` at MCC's scale with the
//!   Distance card's fade on; whole everywhere with it off, as the GL
//!   preview's `LOD_constants` are.
//! - **Wind**: the globals' `default wind settings` by Halo 3's rule
//!   (`H4DecoratorWind::read_gen3` with no scenario), on the frame's clock
//!   (the object view's scene clock stays at 0, so each draw's `wind_data`
//!   and `wind_data2` are written from the frame's time,
//!   [`ClockedDecorator`]); held at its start with Sway off, as the GL
//!   preview holds it.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::decorators::decorator_bake::{BspDecorators, DecoratorBakeInputs, DecoratorGroup, DecoratorGroups, DecoratorSetDefinition, DecoratorSetInput};
use blam_tags::math::{RealPoint2d, RealPoint3d, RealVector3d};
use blam_tags::render_model::{DecoratorSubpartGeometry, RenderVertex};

use super::decorators::{DecoratorModels, DecoratorSetModel, halo3_decorators};
use super::level_frame::{BitmapSource, BlockValue, albedo_copy_shader, frame_texture_named, write_block};
use super::object_frame::{CompositeSettings, composite_stage, composite_state};
use super::shaders::Halo3Shaders;
use super::transparents::{LayerMaterials, LayerTargets, MethodRef};
use crate::app::model_preview::decorators::{DecoratorSet, DecoratorShader, INSTANCE_BYTES, InstanceLayout, Placement, baked_light, pack, placement_light};
use blam_render::render::render::ModelGpuFrame;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::games::halo4::decorators::{H4DecoratorWind, WindRule};
use blam_render::rasterizer::DEPTH_CLEAR;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use crate::app::model_preview::next::host::object_view::ObjectDraw;
use blam_render::render::render_visibility::cull;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;
use blam_render::render::render_instance::DrawableTags;
use crate::core::game::GameId;
use blam_shade::interface::TextureKind as InterfaceTextureKind;
use crate::core::source::TagSource;

/// The albedo and normal targets, MCC's formats (`level_frame`'s).
const ALBEDO: TargetRef = TargetRef::Frame(0);
const NORMAL: TargetRef = TargetRef::Frame(1);

/// The most instances one group holds (its `count` is a `u16`).
const GROUP_INSTANCES: usize = 4096;

/// What `render_decorators` sets before a level's sky gives its own sun:
/// straight up, white (the GL preview's `SUN_DIRECTION`, `SUN_COLOR`).
pub const SUN: ([f32; 3], [f32; 3]) = ([0.0, 0.0, 1.0], [1.0, 1.0, 1.0]);

/// The fade that never fades, with the Distance card's fade off.
const WHOLE: f32 = 1.0e6;

/// `view` in the level's depth form ([`DepthConvention::Direct`]): the
/// object view's camera writes OpenGL's `-w..w` depth
/// (`View::of_orbit`), which the level layers' materials, written
/// for the level's free camera, take as it is; its fix-up `z = (z + w)/2`
/// folded into the projection, as `halo3_view_projection` folds it.
pub fn direct_view(view: &View) -> View {
    use blam_sim::render::render_view::DepthConvention;
    let mut projection = view.projection;
    if view.depth == DepthConvention::GlFixup {
        for column in &mut projection {
            column[2] = (column[2] + column[3]) * 0.5;
        }
    }
    View { projection, depth: DepthConvention::Direct, ..*view }
}

/// `stage` drawn from `frame`'s camera at `size` in the level's depth form
/// ([`direct_view`]), the frame's visible set kept.
pub(in crate::app::model_preview) fn draw_from_direct_view(stage: &mut StageDesc, frame: &ModelGpuFrame, size: [u32; 2]) {
    let view = direct_view(&View::of_orbit(&frame.camera, size));
    stage.view = Some(Arc::new(blam_render::render::StageView { view, visible: None, viewport: None }));
}

/// `render shader`'s index as the level's definition reads it
/// (`decorators::decorator_shader`); `None` for Reach's and Halo 4's options.
pub fn render_shader_index(shader: DecoratorShader) -> Option<u8> {
    Some(match shader {
        DecoratorShader::WindDynamicLights => 0,
        DecoratorShader::StillDynamicLights => 1,
        DecoratorShader::StillNoLights => 2,
        DecoratorShader::StillSunLight => 3,
        DecoratorShader::WavyDynamicLights => 4,
        DecoratorShader::ShadedDynamicLights => 5,
        _ => return None,
    })
}

/// `frame`'s decorator set when it is Halo 3's or ODST's own (not a Halo 2
/// set or a Halo CE collection).
pub(in crate::app::model_preview) fn gen3_set(frame: &ModelGpuFrame) -> Option<&Arc<DecoratorSet>> {
    frame.preview.decorators.as_ref().filter(|set| set.halo2.is_none() && set.halo_ce.is_none())
}

/// Each type shown: the type a visible batch's region names.
pub(in crate::app::model_preview) fn shown_types(set: &DecoratorSet, frame: &ModelGpuFrame) -> Vec<bool> {
    let mut shown = vec![false; set.types.len()];
    for &batch in &frame.visible_batches {
        let Some(batch) = frame.preview.batches.get(batch) else { continue };
        if let Some(slot) = set.type_of_region(&batch.region_name).and_then(|index| shown.get_mut(index)) {
            *slot = true;
        }
    }
    shown
}

/// Each type's mesh at the shown level as the level layer reads a model:
/// subpart `t` is type `t`'s triangles.
pub(in crate::app::model_preview) fn set_geometry(set: &DecoratorSet) -> DecoratorSubpartGeometry {
    let meshes = set.level_meshes(set.shown_level()).unwrap_or(&set.meshes);
    let mut geometry = DecoratorSubpartGeometry { vertices: Vec::new(), subpart_indices: Vec::new() };
    for mesh in meshes {
        let first = geometry.vertices.len() as u32;
        for ((position, normal), texcoord) in mesh.positions.iter().zip(&mesh.normals).zip(&mesh.texcoords) {
            geometry.vertices.push(RenderVertex {
                position: RealPoint3d { x: position[0], y: position[1], z: position[2] },
                texcoord: RealPoint2d { x: texcoord[0], y: texcoord[1] },
                normal: RealVector3d { i: normal[0], j: normal[1], k: normal[2] },
                tangent: RealVector3d::default(),
                binormal: RealVector3d::default(),
                node_indices: [0; 4],
                node_weights: [0.0; 4],
                lightmap_texcoord: RealPoint2d::default(),
                vert_color: RealVector3d::default(),
                texcoord1: blam_tags::math::RealPoint2d::ZERO,
            });
        }
        geometry.subpart_indices.push(mesh.indices.iter().map(|&index| first + index).collect());
    }
    geometry
}

/// ODST's quaternion bytes: Halo 3's `(c + 1)/2` unsigned byte as the
/// signed `c · 127` ODST's `TEXCOORD2` reads (`odst_encode_instance`).
pub fn odst_quaternion_byte(unorm: u8) -> u8 {
    let c = f32::from(unorm) / 255.0 * 2.0 - 1.0;
    ((c * 127.0).round().clamp(-127.0, 127.0) as i8) as u8
}

/// `set`'s placements of the `shown` types packed as one cluster's groups
/// (the GL preview's packing, its light), against one bound.
pub(in crate::app::model_preview) fn set_groups(set: &DecoratorSet, shown: &[bool], odst: bool) -> DecoratorGroups {
    let placements: Vec<Placement> = set.placements.iter().filter(|p| shown.get(p.type_index).copied().unwrap_or(false)).copied().collect();
    let light = baked_light().map(|channel| channel * set.layout.light);
    let packed = pack(InstanceLayout::Halo3, &placements, |placement| placement_light(placement, light), set.types.len(), &[], 1);
    let mut buffer = packed.bytes;
    if odst {
        for instance in buffer.as_chunks_mut::<INSTANCE_BYTES>().0 {
            for byte in &mut instance[8..12] {
                *byte = odst_quaternion_byte(*byte);
            }
        }
    }
    let (bounds_min, bounds_scale) = packed.bounds.first().copied().unwrap_or(([0.0; 3], [1.0; 3]));
    // The group's sphere: the placements' box, widened by the farthest
    // vertex at the largest scale a quaternion carries (2).
    let reach = set.meshes.iter().flat_map(|mesh| mesh.positions.iter()).map(|p| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt()).fold(0.0f32, f32::max) * 2.0;
    let (mut low, mut high) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for placement in &placements {
        for axis in 0..3 {
            low[axis] = low[axis].min(placement.position[axis]);
            high[axis] = high[axis].max(placement.position[axis]);
        }
    }
    let count = buffer.len() / INSTANCE_BYTES;
    let mut groups = Vec::new();
    if count > 0 {
        let center: [f32; 3] = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
        let radius = (0..3).map(|axis| (high[axis] - low[axis]).powi(2)).sum::<f32>().sqrt() * 0.5 + reach;
        for first in (0..count).step_by(GROUP_INSTANCES) {
            let n = (count - first).min(GROUP_INSTANCES);
            groups.push(DecoratorGroup {
                count: n as u16,
                set: 0,
                buffer: 0,
                byte_offset: (first * INSTANCE_BYTES) as i32,
                bounds_min,
                radius,
                bounds_scale,
                center,
                model_start_index: Vec::new(),
            });
        }
    }
    buffer.truncate(count * INSTANCE_BYTES);
    DecoratorGroups { bsps: vec![BspDecorators { bsp: 0, sets: vec![0], buffers: vec![buffer], clusters: vec![groups], ..BspDecorators::default() }] }
}

/// The set as the level's bake inputs name it: its shader, sides and fade.
fn set_inputs(set: &DecoratorSet, render_shader: u8) -> DecoratorBakeInputs {
    let [start_fade, end_fade] = set.fade_range.filter(|_| set.layout.fade).unwrap_or([WHOLE, WHOLE]);
    let definition = DecoratorSetDefinition { two_sided: set.two_sided, render_shader, start_fade, end_fade, early_cull: 0.0, ..DecoratorSetDefinition::default() };
    DecoratorBakeInputs { sets: vec![DecoratorSetInput { set: None, placements: Vec::new(), definition: Some(definition) }], ..DecoratorBakeInputs::default() }
}

/// The object view's bitmaps and the wind's gust noise, for the level layer.
struct ObjectMaterials {
    source: TagSource,
    gust: Option<MaterialTexture>,
}

impl LayerMaterials for ObjectMaterials {
    fn method(&mut self, _method: &MethodRef<'_>, _vertex: super::shaders::Halo3Vertex, _entry: &str) -> Option<(Arc<dyn MaterialPasses>, EntryName)> {
        None
    }

    fn bitmap(&mut self, path: &str, sampler: SamplerState) -> Option<MaterialTexture> {
        Some(BitmapSource { source: self.source.clone(), path: path.to_owned(), image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler))
    }

    fn frame_texture(&mut self, name: &str) -> Option<MaterialTexture> {
        if name.contains("wind_texture") {
            return self.gust.clone();
        }
        frame_texture_named(name)
    }
}

/// The frame's time and the wind the decorators sway in.
pub(in crate::app::model_preview) struct DecoratorClock {
    time: AtomicU32,
    wind: Option<Arc<H4DecoratorWind>>,
    sway: bool,
}

impl DecoratorClock {
    pub fn new(wind: Option<Arc<H4DecoratorWind>>, sway: bool) -> Self {
        Self { time: AtomicU32::new(0), wind, sway }
    }

    pub fn set_time(&self, time: f32) {
        self.time.store(time.to_bits(), Ordering::Relaxed);
    }

    /// `wind_data`, `wind_data2` at the frame's time: the wind's, zero
    /// without one but for `wind_data2.w`, the time the wavy shader waves
    /// by; held at the start with Sway off.
    pub fn constants(&self) -> [[f32; 4]; 2] {
        let time = if self.sway { f32::from_bits(self.time.load(Ordering::Relaxed)) } else { 0.0 };
        match &self.wind {
            Some(wind) => wind.constants_at(None, time),
            None => [[0.0; 4], [0.0, 0.0, 0.0, time]],
        }
    }
}

/// A group's material with its `wind_data` and `wind_data2` written from
/// [`DecoratorClock`] (the level layers' read the scene's clock, which the
/// object view does not run), in the whole block it writes per draw
/// (Halo 3's `draw_block`, Reach's `draw_uniforms`).
pub(in crate::app::model_preview) struct ClockedDecorator {
    pub inner: Arc<dyn MaterialPasses>,
    pub clock: Arc<DecoratorClock>,
}

impl ClockedDecorator {
    /// `bytes`, a whole block `draw.pass`'s interface lays out, with the
    /// clock's wind written over its `wind_data` and `wind_data2`.
    fn patched(&self, mut bytes: Vec<u8>, draw: &DrawContext<'_>) -> Vec<u8> {
        if let Some(interface) = draw.pass.interface.as_deref() {
            let [data, data2] = self.clock.constants();
            let patch = write_block(interface, |name| match name {
                "wind_data" => Some(BlockValue::vec4(data)),
                "wind_data2" => Some(BlockValue::vec4(data2)),
                _ => None,
            });
            for member in interface.block.iter().flat_map(|block| block.members.iter()) {
                if member.name == "wind_data" || member.name == "wind_data2" {
                    let at = member.offset as usize;
                    if let (Some(to), Some(from)) = (bytes.get_mut(at..at + 16), patch.get(at..at + 16)) {
                        to.copy_from_slice(from);
                    }
                }
            }
        }
        bytes
    }
}

impl MaterialPasses for ClockedDecorator {
    fn lod_biases(&self) -> Vec<(String, blam_sim::bitmaps::bitmap_images::LodBias)> {
        self.inner.lod_biases()
    }


    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        self.inner.pass(entry, vertex)
    }
    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.inner.textures(entry)
    }
    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        self.inner.uniforms(entry)
    }
    fn merges_instances(&self, entry: EntryName) -> bool {
        self.inner.merges_instances(entry)
    }
    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        self.inner.draw_block(entry, draw).map(|bytes| self.patched(bytes, draw))
    }
    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id)
    }
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        self.inner.draw_textures(entry, draw)
    }
    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let bytes = self.inner.draw_uniforms(entry, draw);
        if bytes.is_empty() { bytes } else { self.patched(bytes, draw) }
    }
    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        self.inner.draw_storage(entry, draw)
    }
    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        self.inner.blend_constant(entry)
    }
    fn stencil_reference(&self, entry: EntryName) -> Option<u32> {
        self.inner.stencil_reference(entry)
    }
    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }
    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset()
    }
}

/// A Halo 3 or ODST decorator set's object draw (module doc).
pub(in crate::app::model_preview) struct Halo3DecoratorSetDraw {
    pub scene: Scene,
    /// The decorator stage the layer made, retargeted to this frame.
    stages: Vec<StageDesc>,
    material_stages: Vec<ShaderStage>,
    pub clock: Arc<DecoratorClock>,
    visible: Mutex<VisibleSet>,
    pub notes: Vec<String>,
    copy: ShaderStage,
    composite: ShaderStage,
}

/// The layer's targets in [`decorator_set_frame`].
fn targets() -> LayerTargets {
    LayerTargets { albedo: vec![ALBEDO, NORMAL], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: ALBEDO }
}

/// `frame`'s set drawn as the level draws a set's groups (module doc), or
/// why not; `None` where `frame` is no Halo 3 or ODST decorator set.
pub(in crate::app::model_preview) fn halo3_decorator_set_draw(source: &TagSource, frame: &ModelGpuFrame) -> Option<Result<Halo3DecoratorSetDraw, String>> {
    let set = gen3_set(frame)?;
    Some(build(source, frame, set))
}

fn build(source: &TagSource, frame: &ModelGpuFrame, set: &DecoratorSet) -> Result<Halo3DecoratorSetDraw, String> {
    let odst = frame.preview.game == Some(GameId::Halo3Odst);
    let shader = set.shader.ok_or("its render shader is an option this build does not know")?;
    let render_shader = render_shader_index(shader).ok_or_else(|| format!("{} is no Halo 3 decorator shader", shader.name()))?;
    let path = frame.preview.materials.first().map(|material| material.shader_path.clone()).unwrap_or_default();
    let reader = TagReader::new(source);
    let tag = reader.load(&path, "decorator_set", *b"dctr").map_err(|error| format!("{path}: {error}"))?;
    let texture = tag.root().read_tag_ref_path("texture").map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
    let shown = shown_types(set, frame);
    let groups = set_groups(set, &shown, odst);
    let inputs = set_inputs(set, render_shader);
    let model = DecoratorSetModel { geometry: set_geometry(set), texture, wave: set.wave, contrast: set.shaded, translucency: set.translucency };
    let models = DecoratorModels { sets: vec![Some(model)], warnings: Vec::new() };
    let bilinear = SamplerState { filter: Filter::Bilinear, ..SamplerState::wrap() };
    let mut materials = ObjectMaterials { source: source.clone(), gust: None };
    let wind = {
        let game = frame.preview.game.unwrap_or(GameId::Halo3);
        let definitions = match source {
            TagSource::LooseFolder { definitions_root, .. } => definitions_root.clone(),
            _ => crate::core::bundled::locate_definitions_root(),
        };
        let provider = crate::core::source::store::source_tags(source.clone(), game, &definitions);
        let mut texture = |path: &str| materials.bitmap(path, bilinear);
        Arc::new(H4DecoratorWind::read_gen3(&provider, "", WindRule::Halo3, &mut texture))
    };
    materials.gust = wind.texture_at(None);
    let clock = Arc::new(DecoratorClock::new(Some(wind), set.layout.sway));
    let mut shaders = Halo3Shaders::new(source);
    let mut scene = Scene::default();
    let layer = halo3_decorators(&mut scene, &groups, &inputs, &models, &mut shaders, &mut materials, &targets(), &None, &|_, _| Some(SUN), odst, None);
    for entry in &mut scene.materials {
        let inner = Arc::clone(&entry.passes);
        entry.passes = Arc::new(ClockedDecorator { inner, clock: Arc::clone(&clock) });
    }
    let material_stages = layer.templates.iter().flat_map(|template| template.stages.iter().cloned()).collect();
    let stages = layer.output.stages.iter().map(|stage| stage.stage.clone()).collect();
    let mut notes = layer.output.notes;
    if layer.output.instances == 0 && notes.is_empty() {
        notes.push("decorators: no type shown".to_owned());
    }
    Ok(Halo3DecoratorSetDraw {
        scene,
        stages,
        material_stages,
        clock,
        visible: Mutex::new(VisibleSet::default()),
        notes,
        copy: albedo_copy_shader(),
        composite: composite_stage(&CompositeSettings::default()),
    })
}

/// The decorator set's frame: clear, the layer's decorator stages into the
/// albedo and normal targets, the albedo copy into the lit target, the
/// composite over `background`.
pub fn decorator_set_frame(decorators: &[StageDesc], copy: ShaderId, composite: ShaderId, background: [f32; 3]) -> FrameDesc {
    let target = |name, format| TargetDesc { name, format, size: None };
    let [r, g, b] = background.map(f64::from);
    let full_screen = |name, shader, color, inputs| StageDesc {
        name,
        kind: StageKind::FullScreen(shader),
        targets: TargetSet { color: vec![color], depth: None, inputs },
        clear: None,
        select: Select { tags: DrawableTags(0), pass: PassFilter::All },
        entry: EntryName("halo3_post"),
        order: DrawOrder::StateSorted,
        state_override: None,
        stencil_reference: 0,
        depth_read_only: false,
        view: None,
        blend_constant: None,
        scissor: None,
    };
    let mut stages = vec![StageDesc {
        name: "halo3 decorator set clear",
        kind: StageKind::Clear,
        targets: TargetSet { color: vec![TargetRef::Hdr, ALBEDO, NORMAL], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([0.0; 4]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
        select: Select { tags: DrawableTags(0), pass: PassFilter::All },
        entry: EntryName("albedo"),
        order: DrawOrder::StateSorted,
        state_override: None,
        stencil_reference: 0,
        depth_read_only: false,
        view: None,
        blend_constant: None,
        scissor: None,
    }];
    stages.extend(decorators.iter().cloned());
    stages.push(full_screen(super::level_frame::ALBEDO_COPY, copy, TargetRef::Hdr, vec![ALBEDO]));
    stages.push(StageDesc {
        clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: None, stencil: None }),
        select: Select { tags: DrawableTags::ALL, pass: PassFilter::All },
        entry: EntryName(""),
        state_override: Some(composite_state()),
        ..full_screen("composite", composite, TargetRef::Ldr, vec![TargetRef::Hdr])
    });
    FrameDesc {
        targets: vec![target("halo3 albedo", wgpu::TextureFormat::Rgba8Unorm), target("halo3 normal", wgpu::TextureFormat::Rgb10a2Unorm)],
        stages,
        shaders: Vec::new(),
    }
}

impl ObjectDraw for Halo3DecoratorSetDraw {
    fn name(&self) -> &'static str {
        "Halo 3 decorators"
    }
    fn scene(&self) -> &Scene {
        &self.scene
    }
    fn visible(&self) -> VisibleSet {
        self.visible.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
    fn register(&self, cache: &mut ShaderCache) {
        for stage in &self.material_stages {
            cache.register(stage.clone());
        }
    }
    /// The frame's time for the wind, and the groups the view keeps (each
    /// culled past its scaled end fade, as the level culls it).
    fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        self.clock.set_time(frame.time);
        let view = View::of_orbit(&frame.camera, size);
        *self.visible.lock().unwrap_or_else(PoisonError::into_inner) = cull(&self.scene, &view, None);
    }
    fn frame_desc(&self, frame: &ModelGpuFrame, _size: [u32; 2]) -> FrameDesc {
        let mut desc = decorator_set_frame(&self.stages, self.copy.id(), self.composite.id(), frame.background);
        desc.shaders.push(self.copy.clone());
        desc.shaders.push(self.composite.clone());
        desc
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn notes(&self) -> &[String] {
        &self.notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::decorators::{DecoratorMesh, DecoratorType, Layout};
    use blam_sim::decorators::decorator_bake::{decode_position, decode_scale};

    /// A set of two types: a triangle and a quad (two triangles).
    fn two_types() -> DecoratorSet {
        let triangle = DecoratorMesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            normals: vec![[0.0, -1.0, 0.0]; 3],
            texcoords: vec![[0.0, 0.0]; 3],
            strip: vec![0, 1, 2],
            indices: vec![0, 1, 2],
        };
        let quad = DecoratorMesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 1.0]],
            normals: vec![[0.0, -1.0, 0.0]; 4],
            texcoords: vec![[0.0, 0.0]; 4],
            strip: vec![0, 1, 2, 3],
            indices: vec![0, 1, 2, 2, 1, 3],
        };
        let placement = |type_index: usize, x: f32| Placement {
            type_index,
            position: [x, 2.0, 0.5],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: 1.5,
            motion: 0.25,
            tint: [1.0; 3],
            ground_tint: 0.0,
        };
        DecoratorSet {
            shader: Some(DecoratorShader::WavyDynamicLights),
            types: vec![DecoratorType { mesh_name: "a".into(), ..Default::default() }, DecoratorType { mesh_name: "b".into(), ..Default::default() }],
            meshes: vec![triangle, quad].into(),
            placements: vec![placement(0, 1.0), placement(1, 3.0), placement(1, 5.0)],
            layout: Layout { light: 1.0, ..Default::default() },
            ..Default::default()
        }
    }

    /// The set's placements reach the level layer as one cluster's group:
    /// each instance decodes (the level's `decode_position`, `decode_scale`)
    /// to its placement, its mesh byte the type, and the layer's expansion
    /// repeats each type's triangles per placement. The control: with type
    /// 1 hidden only the triangle's placement is packed.
    #[test]
    fn a_sets_placements_become_the_level_layers_group() {
        let set = two_types();
        let groups = set_groups(&set, &[true, true], false);
        let bsp = &groups.bsps[0];
        let group = &bsp.clusters[0][0];
        assert_eq!(group.count, 3);
        let buffer = &bsp.buffers[0];
        let instance = |k: usize| -> [u8; 16] { buffer[k * 16..k * 16 + 16].try_into().unwrap() };
        let xs: Vec<f32> = (0..3).map(|k| decode_position(&instance(k), group)[0]).collect();
        assert!(xs.iter().zip([1.0, 3.0, 5.0]).all(|(x, want)| (x - want).abs() < 0.01), "{xs:?}");
        assert!((decode_scale(&instance(0)) - 1.5).abs() < 0.03, "{}", decode_scale(&instance(0)));
        assert_eq!([instance(0)[7], instance(1)[7], instance(2)[7]], [0, 1, 1], "the mesh byte is the type");
        let geometry = set_geometry(&set);
        assert_eq!(geometry.subpart_indices, vec![vec![0, 1, 2], vec![3, 4, 5, 5, 4, 6]]);
        let bytes = super::super::decorators::expand_group(group, buffer, &geometry).expect("every mesh is there");
        assert_eq!(bytes.len(), (3 + 6 + 6) * super::super::decorators::DECORATOR_VERTEX_BYTES as usize);
        // The control: type 1 hidden.
        let only = set_groups(&set, &[true, false], false);
        assert_eq!(only.bsps[0].clusters[0][0].count, 1);
        assert_eq!(only.bsps[0].buffers[0].len(), 16);
        let none = set_groups(&set, &[false, false], false);
        assert!(none.bsps[0].clusters[0].is_empty(), "nothing shown, no group");
    }

    /// ODST's bytes read back through its `SNORM` reading as the rotation
    /// scaled by `√(s/2)`; the control: Halo 3's bytes read that way are not.
    #[test]
    fn odst_groups_carry_signed_quaternions() {
        let mut set = two_types();
        let (h, axis) = ((-100.0f32).to_radians() / 2.0, [-0.6f32, 0.0, 0.8]);
        let q = [axis[0] * h.sin(), axis[1] * h.sin(), axis[2] * h.sin(), h.cos()];
        set.placements[0].rotation = q;
        let want = q.map(|c| c * (1.5f32 / 2.0).sqrt());
        let snorm = |bytes: &[u8]| -> Vec<f32> { bytes.iter().map(|&b| (f32::from(b as i8) / 127.0).max(-1.0)).collect() };
        let odst = set_groups(&set, &[true, true], true);
        let got = snorm(&odst.bsps[0].buffers[0][8..12]);
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.03), "{got:?} vs {want:?}");
        let halo3 = set_groups(&set, &[true, true], false);
        let control = snorm(&halo3.bsps[0].buffers[0][8..12]);
        assert!(control.iter().zip(want).any(|(g, w)| (g - w).abs() > 0.3), "the control: {control:?}");
    }

    /// The set's fade with the Distance card's fade on, whole with it off;
    /// the shader index is Halo 3's, and Reach's options have none.
    #[test]
    fn the_inputs_follow_the_set_and_the_card() {
        let mut set = two_types();
        set.fade_range = Some([12.0, 14.0]);
        set.layout.fade = true;
        let faded = set_inputs(&set, 4).sets[0].definition.clone().unwrap();
        assert_eq!((faded.start_fade, faded.end_fade, faded.render_shader), (12.0, 14.0, 4));
        set.layout.fade = false;
        let whole = set_inputs(&set, 4).sets[0].definition.clone().unwrap();
        assert_eq!((whole.start_fade, whole.end_fade), (WHOLE, WHOLE), "the control: the card's fade off");
        assert_eq!(render_shader_index(DecoratorShader::WavyDynamicLights), Some(4));
        assert_eq!(render_shader_index(DecoratorShader::SolidMesh), None);
    }

    /// The frame: clear, the decorators into the albedo and normal targets,
    /// the copy into the lit target, the composite into the LDR target. The
    /// control: without the copy stage nothing the decorators write reaches
    /// the lit target the composite reads.
    #[test]
    fn the_frame_copies_the_decorators_into_the_lit_target() {
        let decorator = super::super::decorators::decorator_stage(&targets()).stage;
        let frame = decorator_set_frame(std::slice::from_ref(&decorator), ShaderId(1), ShaderId(2), [0.0; 3]);
        let names: Vec<&str> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["halo3 decorator set clear", "halo3 decorators", super::super::level_frame::ALBEDO_COPY, "composite"]);
        assert_eq!(frame.stages[1].targets.color, vec![ALBEDO, NORMAL]);
        assert_eq!(frame.stages[1].stencil_reference, 32);
        let writes_hdr_after_decorators = frame.stages[2..].iter().any(|stage| stage.targets.color.contains(&TargetRef::Hdr) && stage.targets.inputs.contains(&ALBEDO));
        assert!(writes_hdr_after_decorators);
        let without: Vec<&StageDesc> = frame.stages.iter().filter(|stage| stage.name != super::super::level_frame::ALBEDO_COPY).collect();
        assert!(!without.iter().any(|stage| stage.targets.color.contains(&TargetRef::Hdr) && stage.targets.inputs.contains(&ALBEDO)), "the control");
    }

    /// The object view's GL-form depth folded into the level's form:
    /// `(z/w + 1)/2` of the GL form; the control, a view already direct, is
    /// left as it is.
    #[test]
    fn the_direct_view_folds_the_gl_depth() {
        use crate::app::model_preview::common::camera::ModelGpuCamera;
        use blam_sim::render::render_view::DepthConvention;
        let camera = ModelGpuCamera { center: [1.0, -2.0, 0.5], scale: 1.7, yaw: 0.6, pitch: -0.3, clip_scale: [0.4, 0.7], clip_offset: [0.1, -0.05], depth_scale: 0.02, depth_map: [0.9, -0.1], perspective: 0.08 };
        let gl = View::of_orbit(&camera, [64, 64]);
        assert_eq!(gl.depth, DepthConvention::GlFixup);
        let direct = direct_view(&gl);
        let point = camera.center;
        let [_, _, gz, gw] = gl.clip(point);
        let [_, _, dz, dw] = direct.clip(point);
        assert!((dz / dw - (gz / gw + 1.0) * 0.5).abs() < 1e-5, "the fix-up folded in");
        assert_eq!(direct_view(&direct).projection, direct.projection, "the control: a direct view stays");
    }

    /// The wind constants follow the frame's clock while the set sways and
    /// hold at the start when it does not; without a wind `wind_data2.w` is
    /// the time the wavy shader waves by.
    #[test]
    fn the_clock_writes_the_wind_at_the_frames_time() {
        let swaying = DecoratorClock::new(None, true);
        swaying.set_time(2.5);
        assert_eq!(swaying.constants()[1][3], 2.5);
        let still = DecoratorClock::new(None, false);
        still.set_time(2.5);
        assert_eq!(still.constants()[1][3], 0.0, "the control: Sway off holds it");
    }

    /// The kit's Isolation dead grass (`BLAM_TEST_H3EK`), loaded as the
    /// panel loads it, builds as its object draw: a group instance and
    /// material per cluster group, the decorator stage, no note. The object
    /// view routes the frame to it with Game Shaders on; the control, Game
    /// Shaders off, draws plainly. And a frame of no set is no decorator draw.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_kit_halo3_set_builds_its_object_draw() {
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::harness::kit::{kit_preview, kit_root, kit_source};
        use crate::app::model_preview::next::host::object_draws::build_object_draws;
        use crate::app::model_preview::state::ModelPreviewState;
        let (Some(root), Some(source)) = (kit_root(GameId::Halo3), kit_source(GameId::Halo3)) else { return };
        let mut data = kit_preview(&root, GameId::Halo3, "levels\\shared\\decorators\\outskirts_tall_grass\\isolation_deadgrass", "decorator_set", *b"dctr");
        data.set_textures(Vec::new(), true);
        let mut state = ModelPreviewState { game_shaders: true, ..ModelPreviewState::default() };
        // The panel picks each region's permutation on load; without it no batch shows.
        crate::app::model_preview::selection::reset_model_preview_selection(&mut state, &data, crate::app::model_preview::selection::default_variant_index(&data));
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(400.0, 300.0));
        let frame = build_frame(&data, &state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let built = halo3_decorator_set_draw(&source, &frame).expect("a decorator set").expect("it builds");
        eprintln!("{} instances, notes {:?}", built.scene.instances.len(), built.notes);
        assert!(!built.scene.instances.is_empty(), "the groups are placed: {:?}", built.notes);
        assert!(built.notes.is_empty(), "{:?}", built.notes);
        assert_eq!(built.scene.materials.len(), built.scene.instances.len(), "a material per group");
        assert!(built.stages.iter().any(|stage| stage.name == "halo3 decorators"));
        let (draws, notes) = build_object_draws(Some(&source), &frame, &[]).expect("the draws build");
        assert_eq!(draws[0].name(), "Halo 3 decorators", "{notes:?}");
        let off_state = {
            let mut off_state = ModelPreviewState { game_shaders: false, ..ModelPreviewState::default() };
            crate::app::model_preview::selection::reset_model_preview_selection(&mut off_state, &data, crate::app::model_preview::selection::default_variant_index(&data));
            off_state
        };
        let off = build_frame(&data, &off_state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let (plain, _) = build_object_draws(Some(&source), &off, &[]).expect("the draws build");
        assert_eq!(plain[0].name(), "plain", "the control: Game Shaders off");
        let mut bare = (*frame.preview).clone();
        bare.decorators = None;
        let bare_frame = blam_render::render::render::ModelGpuFrame { preview: Arc::new(bare), ..frame.clone() };
        assert!(halo3_decorator_set_draw(&source, &bare_frame).is_none(), "the control: no set, no decorator draw");
    }
}
