//! Halo 3's transparents stage (structure, instance and object parts in one
//! sort, with patchy fog among them), and the plumbing B-8's other layers
//! share: the frame slots they draw in, the materials they ask the frame
//! for, and the uniform-block writer their explicit shaders use. Package B-8.
//!
//! # Where each layer draws (`c_player_view::render`, MCC `0x180285378`, 1-h3 §1.2)
//!
//! | Slot | Engine stage | B-8 drawables |
//! |---|---|---|
//! | [`FrameSlot::AlbedoFirst`] | albedo (a): decorators, before objects and structure | `decorators.rs` |
//! | [`FrameSlot::AlbedoDecals`] | albedo (g): decals `_pass_post_albedo` | `decals.rs` |
//! | [`FrameSlot::StaticLightingDecals`] | static lighting (e): decals `_pass_post_static_lighting` | `decals.rs` |
//! | [`FrameSlot::Water`] | stage 8, after first-person opaque | `water.rs` |
//! | [`FrameSlot::Transparents`] | stage 10 (d): `c_transparency_renderer::sort` + `render` | this file |
//!
//! The frame (B-6) owns the order of the slots; each layer function returns
//! its stages tagged with the slot they go in.
//!
//! # Transparents (1-h3 §1.2 stage 10, §2.2, §2.3)
//!
//! Transparent structure and instance parts (`get_is_transparent`: the
//! render method's post-process blend mode is not opaque) draw with entry 3
//! `static_per_pixel` through the transparent callbacks (MCC `0x1802800D8`,
//! `0x1802800E8`), sorted with the object parts and patchy fog by sort layer,
//! then far to near (`transparent_layer_and_z_sort_proc`, MCC `0x1806CE870`;
//! the executor's [`DrawOrder::BackToFront`]). A structure part sorts from its
//! `part sorting position`, placed by the instance (the level scene keeps it
//! as `MeshPart::sort`). The sky's transparents draw before this stage (sky
//! transparents, B-6's `sky.rs`); effects would draw between, but the new
//! renderer has no particle system yet (`effects.rs`).
//!
//! # Patchy fog (1-h3 D.5)
//!
//! `queue_patchy_fog` (MCC `0x18028431C`) adds one transparent element at
//! `eye + forward × Transparent sort distance` in the skya's `Transparent sort
//! layer`; its callback draws explicit shader 56 (`patchy_fog`) as one quad at
//! view depth 1, blended `dst = src + dst·(1 − src.a)`, depth read, when the
//! weighted `patchy_fog_density > 0.001` and the skya has a `Fog Bitmap`. The
//! eight sheets' constants are `render_patchy_fog.cpp:294-412`'s; a still
//! camera moves the noise only by the weighted `Wind direction` (D.5.3).

use std::sync::{Arc, Mutex};

use blam_tags::TagStruct;

use crate::app::model_preview::next::cache::shaders::{ShaderCache, ShaderStage, StageSource};
use crate::app::model_preview::next::cache::textures::TextureKey;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey};
use crate::app::model_preview::next::gpu::{PassState, SamplerState, ShaderId, VertexLayoutId};
use crate::app::model_preview::next::scene::bounds::{Aabb, IDENTITY_TRANSFORM, cross, dot, normalize};
use crate::app::model_preview::next::scene::material::{MaterialTexture, SortLayer};
use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat};
use crate::app::model_preview::next::scene::{
    DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshDesc,
    MeshEntry, MeshId, MeshPart, PartKind, PassRef, PickId, Scene, SortPoint, VertexKind, VertexLayout,
};
use crate::app::model_preview::next::stages::desc::{DrawOrder, PassFilter, Select, StageDesc, StageKind, TargetRef, TargetSet};
use crate::core::hlsl::emit::Stage;
use crate::core::shader_interface::{ValueType, WgpuInterface};

use super::materials::patch_stage;
use super::shaders::{Halo3Explicit, Halo3Shaders, Halo3Vertex};

// ---------------------------------------------------------------- tags

/// Decals drawn after static lighting (`_pass_post_static_lighting`). Decals
/// drawn after albedo carry [`DrawableTags::DECAL`]. A B-8 bit, past B-2's
/// seven (`scene/instance.rs`).
pub const DECAL_LIT: DrawableTags = DrawableTags(1 << 7);
/// The patchy fog quad.
pub const PATCHY_FOG: DrawableTags = DrawableTags(1 << 8);

/// What picking names for a B-8 drawable: the kind in [`PickId`]'s top bits
/// (B-2 uses 1 and 2).
pub mod pick_kind {
    pub const WATER: u8 = 3;
    pub const DECAL: u8 = 4;
    pub const DECORATOR: u8 = 5;
    pub const PATCHY_FOG: u8 = 6;
}

// ---------------------------------------------------------------- slots and targets

/// Where in the Halo 3 frame a B-8 stage goes (the module table). B-6's
/// `Halo3Slot`: `AlbedoFirst` and `AlbedoDecals` are its `Albedo` (in this
/// order: the engine draws decorators first, decals last), `StaticLightingDecals`
/// its `StaticLighting`, `Water` its `Water`, `Transparents` its
/// `Transparents`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrameSlot {
    /// The albedo stage's first draw: decorators.
    AlbedoFirst,
    /// After object, structure and sky albedo: decals pass 0.
    AlbedoDecals,
    /// After object, structure and sky static lighting: decals pass 1.
    StaticLightingDecals,
    /// After the opaque world: the scene copy, then water.
    Water,
    /// The sorted transparents.
    Transparents,
}

/// One B-8 stage and the slot it belongs in.
#[derive(Debug, Clone)]
pub struct LayerStage {
    pub slot: FrameSlot,
    pub stage: StageDesc,
}

/// The frame's targets as B-8's stages use them; B-6 fills it from its
/// frame. Halo 3's albedo stage writes albedo (RT0) and normal (RT1); the lit
/// stages write the accumulation targets (`accum LDR`, `accum HDR`: 1-h3 C.1).
#[derive(Debug, Clone)]
pub struct LayerTargets {
    /// Albedo then normal.
    pub albedo: Vec<TargetRef>,
    /// The accumulation targets the lit stages write.
    pub lit: Vec<TargetRef>,
    pub depth: TargetRef,
    /// The copy of the lit colour water samples (`post_LDR`, 1-h3 B.2 row 4):
    /// a frame target in the format of `lit[0]`.
    pub scene_copy: TargetRef,
}

impl LayerTargets {
    /// A stage drawing into `color` with the frame's depth.
    pub fn set(&self, color: &[TargetRef]) -> TargetSet {
        TargetSet { color: color.to_vec(), depth: Some(self.depth), inputs: Vec::new() }
    }
}

/// What a layer function added to the scene, and its stages.
#[derive(Debug, Clone, Default)]
pub struct LayerOutput {
    pub stages: Vec<LayerStage>,
    pub meshes: usize,
    pub instances: usize,
    /// Vertex and index bytes added.
    pub bytes: u64,
    /// What could not be drawn, and why.
    pub notes: Vec<String>,
}

/// A B-8 layer as B-6's level frame takes it (its `Halo3Layer`): meshes,
/// materials and instances with layer-local ids (mesh and material 0 are
/// the layer's first), each instance with its own [`PickId`], the stages at
/// their slots, and the shader stages its explicit materials name.
#[derive(Default)]
pub struct Layer {
    pub name: &'static str,
    pub scene: Scene,
    pub stages: Vec<LayerStage>,
    pub shaders: Vec<ShaderStage>,
    /// Vertex and index bytes.
    pub bytes: u64,
    pub notes: Vec<String>,
}

impl Layer {
    /// A layer from what a builder added to a fresh `scene`.
    pub fn from_output(name: &'static str, scene: Scene, output: LayerOutput, shaders: Vec<ShaderStage>) -> Self {
        Layer { name, scene, stages: output.stages, shaders, bytes: output.bytes, notes: output.notes }
    }
}

// ---------------------------------------------------------------- materials

/// A render method a layer draws with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MethodRef<'a> {
    /// A render method tag: its group's name (`shader_water`) and path.
    Tag { group: &'a str, path: &'a str },
    /// The render method embedded in `decals[decal]` of the `decal_system`
    /// at `system` (the element's `actual shader?` struct).
    Decal { system: &'a str, decal: u16 },
}

/// What a B-8 layer asks the frame for (B-6 implements it over B-5's
/// Halo 3 materials and its texture sources).
pub trait LayerMaterials {
    /// The material drawing `method`'s render-method entry `entry`
    /// (`static_per_vertex` for water, `default` for a decal) on `vertex`,
    /// with the [`EntryName`] its pass answers to. Its textures, uniforms and
    /// sort layer are used as they are; its pass's layout and state are
    /// replaced by the layer's ([`LayerMaterial`]), so it must read only the
    /// attributes the layer's layout carries. `None` when it cannot be made.
    fn method(&mut self, method: &MethodRef<'_>, vertex: Halo3Vertex, entry: &str) -> Option<(Arc<dyn MaterialPasses>, EntryName)>;

    /// A bitmap tag's image 0, sampled with `sampler`.
    fn bitmap(&mut self, path: &str, sampler: SamplerState) -> Option<MaterialTexture>;

    /// A frame texture an explicit shader samples by name (`tex_scene_depth`:
    /// the depth target; `scene_ldr_texture`: [`LayerTargets::scene_copy`]).
    /// `None` until the renderer can bind frame targets to a pass.
    fn frame_texture(&mut self, name: &str) -> Option<MaterialTexture>;
}

/// A material a layer made from the frame's: the inner material's textures,
/// uniforms and sort, with every pass reading the layer's mesh layout and
/// drawing in the layer's state, for the layer's entries only.
pub struct LayerMaterial {
    pub inner: Arc<dyn MaterialPasses>,
    /// The layout of the meshes the layer built for this material.
    pub layout: VertexLayoutId,
    /// The state every pass draws in (the engine's state for the layer).
    pub state: PassState,
    /// The entry point the layer's stage names, and the one asked of the
    /// inner material. Other entries have no pass.
    pub entry: EntryName,
    pub inner_entry: EntryName,
}

impl MaterialPasses for LayerMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        if entry != self.entry {
            return None;
        }
        let pass = self.inner.pass(self.inner_entry, vertex)?;
        Some(PassRef { layout: self.layout, state: self.state.clone(), ..pass })
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == self.entry { self.inner.textures(self.inner_entry) } else { Vec::new() }
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        if entry == self.entry { self.inner.uniforms(self.inner_entry) } else { Vec::new() }
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }

    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset()
    }
}

/// A material for an explicit shader (patchy fog, decorators): one pass for
/// one entry, its textures, and a uniform block filled by member name. The
/// frame's own values (`View_Projection`, `Camera_Position`, `g_exposure`,
/// the vertex atmosphere constants) are pushed each frame with
/// [`ExplicitMaterial::set_values`], as the layer's own are.
pub struct ExplicitMaterial {
    pub pass: PassRef,
    pub entry: EntryName,
    pub textures: Vec<MaterialTexture>,
    pub layer: SortLayer,
    /// The pass's stages as the renderer draws them (B-5's `patch_stage`:
    /// the executor's header first in the block, y turned), for
    /// [`Self::register`].
    pub stages: Vec<ShaderStage>,
    values: Mutex<Vec<(String, Vec<f32>)>>,
}

impl ExplicitMaterial {
    pub fn new(pass: PassRef, entry: EntryName, textures: Vec<MaterialTexture>, layer: SortLayer) -> Self {
        Self { pass, entry, textures, layer, stages: Vec::new(), values: Mutex::new(Vec::new()) }
    }

    /// `shader`'s pass (S-2's [`Halo3Shaders::explicit`]) for meshes of
    /// `layout`, drawn in `state` for `entry`, its stages patched as B-5
    /// patches an object's (direct depth: the level view's camera). Textures
    /// are set by the caller, in the interface's order.
    pub fn explicit(
        shaders: &mut Halo3Shaders,
        shader: Halo3Explicit,
        layout: VertexLayoutId,
        state: PassState,
        entry: EntryName,
        layer: SortLayer,
    ) -> Result<Self, String> {
        let translated = shaders.explicit(shader, &[])?;
        let mut stages = Vec::new();
        let mut stage_of = |id, kind: Stage| -> Result<ShaderId, String> {
            let kept = shaders.stage(id).ok_or_else(|| format!("{shader:?}: a stage S-2 did not keep"))?;
            let text = patch_stage(&kept.source, kind, DepthConvention::Direct).map_err(|why| format!("{shader:?}: {why}"))?;
            let stage = ShaderStage {
                label: "halo3 explicit",
                source: StageSource::Glsl { source: Arc::from(text), fragment: kind == Stage::Pixel },
                entry: "main".to_owned(),
            };
            let id = stage.id();
            stages.push(stage);
            Ok(id)
        };
        let vertex = stage_of(translated.vertex, Stage::Vertex)?;
        let fragment = translated.fragment.map(|id| stage_of(id, Stage::Pixel)).transpose()?;
        let pass = PassRef { vertex, fragment, layout, interface: translated.interface.clone(), state };
        Ok(Self { stages, ..Self::new(pass, entry, Vec::new(), layer) })
    }

    /// The pass's stages into `cache`, which must hold them before a frame
    /// draws the material.
    pub fn register(&self, cache: &mut ShaderCache) {
        for stage in &self.stages {
            cache.register(stage.clone());
        }
    }

    /// The names of the textures the pass binds, in binding order.
    pub fn texture_names(&self) -> Vec<String> {
        self.pass.interface.as_deref().map(|i| i.textures.iter().map(|t| t.name.clone()).collect()).unwrap_or_default()
    }

    /// Set uniform members by name, replacing earlier values of the same
    /// names.
    pub fn set_values(&self, values: &[(&str, &[f32])]) {
        let mut held = self.values.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for (name, value) in values {
            match held.iter_mut().find(|(known, _)| known.as_str() == *name) {
                Some((_, slot)) => (*value).clone_into(slot),
                None => held.push(((*name).to_owned(), value.to_vec())),
            }
        }
    }

    /// The value held for `name`.
    pub fn value(&self, name: &str) -> Option<Vec<f32>> {
        let held = self.values.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        held.iter().find(|(known, _)| known == name).map(|(_, value)| value.clone())
    }
}

impl MaterialPasses for ExplicitMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == self.entry).then(|| self.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == self.entry { self.textures.clone() } else { Vec::new() }
    }

    /// The pass's whole uniform block (std140), every member this material
    /// holds a value for written at its interface offset, the rest zero.
    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        let Some(interface) = self.pass.interface.as_deref().filter(|_| entry == self.entry) else {
            return Vec::new();
        };
        let held = self.values.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut block = empty_block(interface);
        for (name, value) in held.iter() {
            write_member(&mut block, interface, name, value);
        }
        block
    }

    fn sort_layer(&self) -> SortLayer {
        self.layer
    }
}

/// A zeroed uniform block the size of `interface`'s.
pub fn empty_block(interface: &WgpuInterface) -> Vec<u8> {
    vec![0; interface.block.as_ref().map_or(0, |b| b.size as usize)]
}

/// Floats one element of `ty` takes, and the floats per column (matrices
/// are columns of `vec4` in std140; a `mat4x3` is four `vec3` columns).
fn shape(ty: ValueType) -> (usize, usize) {
    match ty {
        ValueType::Float | ValueType::Int | ValueType::UInt => (1, 1),
        ValueType::Vec2 | ValueType::IVec2 | ValueType::UVec2 => (2, 2),
        ValueType::Vec3 | ValueType::IVec3 | ValueType::UVec3 => (3, 3),
        ValueType::Vec4 | ValueType::IVec4 | ValueType::UVec4 => (4, 4),
        ValueType::Mat3 => (9, 3),
        ValueType::Mat4 => (16, 4),
        ValueType::Mat4x3 => (12, 3),
    }
}

/// Write `values` into the member `name` of `block` (std140, `interface`'s
/// offsets): an array's elements at its stride, a matrix's columns 16 bytes
/// apart, integer members as their integers. Values past the member are
/// ignored; `false` when the block has no such member.
pub fn write_member(block: &mut [u8], interface: &WgpuInterface, name: &str, values: &[f32]) -> bool {
    let Some(member) = interface.block.as_ref().and_then(|b| b.members.iter().find(|m| m.name == name)) else {
        return false;
    };
    let (per_element, per_column) = shape(member.ty);
    let integer = matches!(
        member.ty,
        ValueType::Int | ValueType::IVec2 | ValueType::IVec3 | ValueType::IVec4 | ValueType::UInt | ValueType::UVec2 | ValueType::UVec3 | ValueType::UVec4
    );
    let stride = if member.stride > 0 { member.stride as usize } else { 16 };
    for (element, chunk) in values.chunks(per_element).take(member.count.max(1) as usize).enumerate() {
        for (k, value) in chunk.iter().enumerate() {
            let at = member.offset as usize + element * stride + (k / per_column) * 16 + (k % per_column) * 4;
            let bytes = if integer { (*value as i32).to_le_bytes() } else { value.to_le_bytes() };
            if let Some(slot) = block.get_mut(at..at + 4) {
                slot.copy_from_slice(&bytes);
            }
        }
    }
    true
}

/// `attribute`'s fixed location (`core::hlsl::wgpu`'s table, by canonical
/// semantic).
pub fn location(semantic: &str) -> u32 {
    crate::core::hlsl::wgpu::attribute_location(semantic).unwrap_or_else(|| panic!("{semantic} has no fixed location"))
}

/// A vertex attribute at `semantic`'s fixed location.
pub fn attribute(semantic: &str, format: VertexFormat, offset: u32) -> VertexAttribute {
    VertexAttribute { location: location(semantic), format, offset }
}

/// Little-endian `f32`s.
pub fn push_f32s(bytes: &mut Vec<u8>, values: &[f32]) {
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

// ---------------------------------------------------------------- transparents

/// The entry the level frame's sorted transparents stage asks materials
/// for (B-6's `level_frame::TRANSPARENT`; a structure material answers it
/// with entry 3, `static_per_pixel`, rewritten per part: the transparent
/// callbacks pass entry 3, 1-h3 §2.3).
pub const TRANSPARENT_ENTRY: EntryName = EntryName("halo3_transparent");

/// The sorted transparents as B-6's frame draws them: every transparent
/// structure, instance, object and sky part (patchy fog is tagged sky),
/// drawn with `entry` into the lit targets, far to near within each sort
/// layer. Blend, depth and cull are each material's own (the render
/// method's blend mode, 1-h3 §2.4 "Blend").
pub fn transparents_stage(targets: &LayerTargets, entry: EntryName) -> LayerStage {
    LayerStage {
        slot: FrameSlot::Transparents,
        stage: StageDesc {
            name: "halo3 transparents",
            kind: StageKind::Draw,
            targets: targets.set(&targets.lit),
            clear: None,
            select: Select {
                tags: DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE).union(DrawableTags::OBJECT).union(DrawableTags::SKY),
                pass: PassFilter::Transparent,
            },
            entry,
            order: DrawOrder::BackToFront,
            state_override: None,
            stencil_reference: 0,
            depth_read_only: false,
            view: None,
        },
    }
}

/// Transparent parts in a scene, and those with a sorting position.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TransparentCount {
    pub parts: usize,
    pub with_sort_point: usize,
}

/// How many structure and instance parts the transparents stage draws, and
/// how many sort from their own `part sorting position`.
pub fn structure_transparents(scene: &Scene) -> TransparentCount {
    let mut count = TransparentCount::default();
    let structure = DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE);
    for instance in scene.instances.iter().filter(|i| i.tags.intersects(structure)) {
        let Some(mesh) = scene.meshes.get(instance.mesh.0 as usize) else { continue };
        for part in mesh.desc.parts.iter().filter(|p| p.kind == PartKind::Transparent) {
            count.parts += 1;
            count.with_sort_point += usize::from(part.sort.is_some());
        }
    }
    count
}

// ---------------------------------------------------------------- patchy fog

/// The skya root fields patchy fog reads (1-h3 D.1.1), by name: loose tags
/// carry older layouts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PatchyFogGlobals {
    pub fog_bitmap: Option<String>,
    pub texture_repeat_rate: f32,
    pub distance_between_sheets: f32,
    pub depth_fade_factor: f32,
    pub transparent_sort_distance: f32,
    /// `Transparent sort layer`, 0 (`invalid`) read as normal.
    pub sort_layer: SortLayer,
}

/// One atmosphere setting's patchy-fog fields (`Flags` bit 0 `Enable
/// Atmosphere`, bit 2 `Patchy Fog`; 1-h3 D.2.3).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PatchyFogSetting {
    pub enabled: bool,
    pub patchy: bool,
    pub sea_level: f32,
    pub sheet_density: f32,
    pub full_intensity_height: f32,
    pub half_intensity_height: f32,
    pub wind_direction: [f32; 3],
}

fn flag_set(root: &TagStruct<'_>, field: &str, bit: u32, name: &str) -> bool {
    root.read_flag_names(field)
        .is_some_and(|flags| flags.iter().any(|(b, n)| *b == bit || n.eq_ignore_ascii_case(name)))
}

fn read_vector(s: &TagStruct<'_>, name: &str) -> [f32; 3] {
    let v = s.read_vec3(name);
    [v.i, v.j, v.k]
}

impl PatchyFogGlobals {
    /// From a `sky_atm_parameters` root.
    pub fn read(skya: &TagStruct<'_>) -> Self {
        let layer = skya.read_int_any("Transparent sort layer").unwrap_or(0);
        PatchyFogGlobals {
            fog_bitmap: skya.read_tag_ref_path("Fog Bitmap").filter(|p| !p.is_empty()),
            texture_repeat_rate: skya.read_real("Texture repeat rate").unwrap_or(0.0),
            distance_between_sheets: skya.read_real("Distance between sheets").unwrap_or(0.0),
            depth_fade_factor: skya.read_real("Depth fade factor").unwrap_or(0.0),
            transparent_sort_distance: skya.read_real("Transparent sort distance").unwrap_or(0.0),
            sort_layer: match layer {
                1..=3 => SortLayer(layer as u8),
                _ => SortLayer::NORMAL,
            },
        }
    }
}

impl PatchyFogSetting {
    /// From an `atmosphere settings` element.
    pub fn read(setting: &TagStruct<'_>) -> Self {
        PatchyFogSetting {
            enabled: flag_set(setting, "Flags", 0, "Enable Atmosphere"),
            patchy: flag_set(setting, "Flags", 2, "Patchy Fog"),
            sea_level: setting.read_real("Sea Level").unwrap_or(0.0),
            sheet_density: setting.read_real("Sheet density").unwrap_or(0.0),
            full_intensity_height: setting.read_real("Full intensity height").unwrap_or(0.0),
            half_intensity_height: setting.read_real("Half intensity height").unwrap_or(0.0),
            wind_direction: read_vector(setting, "Wind direction"),
        }
    }

    /// Every `atmosphere settings` element of a skya root.
    pub fn read_all(skya: &TagStruct<'_>) -> Vec<Self> {
        skya.field("atmosphere settings")
            .and_then(|f| f.as_block())
            .map(|b| b.iter().map(|s| Self::read(&s)).collect())
            .unwrap_or_default()
    }
}

/// The weighted fields patchy fog reads (`s_weighted_atmosphere_parameters`
/// +0x58, +0x64..+0x70).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PatchyFogWeighted {
    pub reference_datum_plane: f32,
    pub density: f32,
    pub full_intensity_height: f32,
    pub half_intensity_height: f32,
    pub wind_direction: [f32; 3],
}

impl PatchyFogWeighted {
    /// `accumulate_atmosphere_settings` (MCC `0x1801C4F44`): for every
    /// enabled setting, `w ×` its sea level; the patchy fields only from
    /// settings flagged `Patchy Fog`. `weights` are the view's cluster
    /// weights by setting (B-6's atmosphere).
    pub fn accumulate(settings: &[PatchyFogSetting], weights: &[f32]) -> Self {
        let mut out = Self::default();
        for (setting, &w) in settings.iter().zip(weights) {
            if !setting.enabled {
                continue;
            }
            out.reference_datum_plane += w * setting.sea_level;
            if setting.patchy {
                out.density += w * setting.sheet_density;
                out.full_intensity_height += w * setting.full_intensity_height;
                out.half_intensity_height += w * setting.half_intensity_height;
                for k in 0..3 {
                    out.wind_direction[k] += w * setting.wind_direction[k];
                }
            }
        }
        out
    }

    /// Whether the callback draws (`render_patchy_fog.cpp:221-224`): density
    /// above 0.001 and a fog bitmap.
    pub fn draws(&self, globals: &PatchyFogGlobals) -> bool {
        self.density > 0.001 && globals.fog_bitmap.is_some()
    }
}

/// `c_patchy_fog`'s state for one view (D.5.3). The camera is still between
/// frames in the preview but for the user's moves, which `advance` takes as
/// the eye's movement.
#[derive(Debug, Clone, PartialEq)]
pub struct PatchyFogState {
    pub distance_to_first_sheet: f32,
    pub starting_sheet: u32,
    pub roll: f32,
    pub lateral: [f32; 100],
    pub vertical: [f32; 100],
    last_eye: Option<[f32; 3]>,
}

impl Default for PatchyFogState {
    fn default() -> Self {
        Self { distance_to_first_sheet: 0.0, starting_sheet: 0, roll: 0.0, lateral: [0.0; 100], vertical: [0.0; 100], last_eye: None }
    }
}

/// The view's near distance the sheets start at: the free camera's
/// (`camera::free`), the engine's `near_z`.
pub const PATCHY_FOG_NEAR: f32 = crate::app::model_preview::next::camera::free::FREE_CAMERA_NEAR;

impl PatchyFogState {
    /// One frame of `dt` seconds (D.5.3): the eye's movement less the wind's
    /// drift, split along the view; the first sheet moves by the forward
    /// part and is kept within one sheet spacing of the near plane, whole
    /// sheets stepping the attribute index (mod 100); each sheet's noise
    /// offset moves by the sideways and upward parts over the spacing. The
    /// rotation terms are left out: the free camera has no roll, and its
    /// turns move the noise only through `d_theta`/`d_phi`, which a still
    /// preview does not have.
    pub fn advance(&mut self, view: &View, wind: [f32; 3], spacing: f32, dt: f32) {
        let spacing = spacing.max(1e-3);
        let movement = match self.last_eye {
            Some(last) => std::array::from_fn(|k| view.position[k] - last[k]),
            None => [0.0; 3],
        };
        self.last_eye = Some(view.position);
        let net: [f32; 3] = std::array::from_fn(|k| movement[k] - wind[k] * dt);
        let forward = view.forward;
        let right = normalize(cross(forward, [0.0, 0.0, 1.0]));
        let up = cross(right, forward);
        let (forward_motion, upward_motion, rightward_motion) = (dot(net, forward), dot(net, up), dot(net, right));
        self.distance_to_first_sheet -= forward_motion;
        let near = PATCHY_FOG_NEAR;
        while self.distance_to_first_sheet < near {
            self.distance_to_first_sheet += spacing;
            self.starting_sheet = (self.starting_sheet + 1) % 100;
        }
        while self.distance_to_first_sheet > near + spacing {
            self.distance_to_first_sheet -= spacing;
            self.starting_sheet = (self.starting_sheet + 99) % 100;
        }
        let (c, s) = (self.roll.cos(), self.roll.sin());
        let basis = [c, s, -s, c];
        for i in 0..8 {
            let attr = ((self.starting_sheet + i) % 100) as usize;
            self.lateral[attr] += (rightward_motion / spacing) * basis[0] + (upward_motion / spacing) * basis[2];
            self.vertical[attr] += (rightward_motion / spacing) * basis[1] + (upward_motion / spacing) * basis[3];
        }
    }
}

/// `inverse_z_transform` for `view`'s projection: with clip `z = A·z_e + B`,
/// `w = C·z_e + D` (OpenGL eye space, looking down −z), the shader's
/// `t = xy·depth + zw; view_z = t.x / −t.y` gives the distance `−z_e` when
/// `xyzw = (D, −C, −B, A)`. For the free camera's reversed infinite
/// projection that is `(0, 1, −near, 0)`: distance `near / depth`.
pub fn inverse_z_transform(view: &View) -> [f32; 4] {
    let p = &view.projection;
    let (a, b, c, d) = (p[2][2], p[3][2], p[2][3], p[3][3]);
    [d, -c, -b, a]
}

/// The patchy fog pixel constants for `view` (D.5.4). `atmosphere` is the
/// view's seven atmosphere vectors (`atmosphere_constant_0..5`, `_extra`)
/// from B-6's atmosphere.
pub fn patchy_fog_constants(
    view: &View,
    globals: &PatchyFogGlobals,
    weighted: &PatchyFogWeighted,
    state: &PatchyFogState,
    atmosphere: &[[f32; 4]; 7],
) -> Vec<(String, Vec<f32>)> {
    let s = globals.distance_between_sheets.max(1e-3);
    let (half, full) = (weighted.half_intensity_height, weighted.full_intensity_height);
    let mut out: Vec<(String, Vec<f32>)> = Vec::new();
    let mut put = |name: String, value: Vec<f32>| out.push((name, value));
    put("inverse_z_transform".into(), inverse_z_transform(view).to_vec());
    let (c, sn) = (state.roll.cos(), state.roll.sin());
    put("texcoord_basis".into(), vec![c, sn, -sn, c]);
    put(
        "attenuation_data".into(),
        vec![
            full + weighted.reference_datum_plane,
            if half == full { 10000.0 } else { std::f32::consts::LN_2 / (half - full) },
            globals.depth_fade_factor,
            s,
        ],
    );
    put("eye_position".into(), vec![view.position[0], view.position[1], view.position[2], 1.0]);
    // The window is the whole screen, so NDC maps to the depth texture's
    // coordinates: centre 0.5, half extents 0.5, y down `[inferred: the
    // engine's pixel-rectangle form reduces to this for a full window]`.
    put("window_pixel_bounds".into(), vec![0.5, 0.5, 0.5, -0.5]);
    for (k, vector) in atmosphere.iter().enumerate() {
        let name = if k == 6 { "atmosphere_constant_extra".to_owned() } else { format!("atmosphere_constant_{k}") };
        put(name, vector.to_vec());
    }
    let nearest = ((state.distance_to_first_sheet - PATCHY_FOG_NEAR) / s).min(1.0);
    let furthest = 1.0 - nearest;
    let density = weighted.density;
    put("sheet_fade_factors0".into(), vec![density * nearest, density, density, density]);
    put("sheet_fade_factors1".into(), vec![density, density, density, density * furthest]);
    let depth = |i: u32| state.distance_to_first_sheet + i as f32 * s;
    put("sheet_depths0".into(), (0..4).map(depth).collect());
    put("sheet_depths1".into(), (4..8).map(depth).collect());
    let repeat = globals.texture_repeat_rate / std::f32::consts::TAU;
    let p = &view.projection;
    let (half_fov_x, half_fov_y) = ((1.0 / p[0][0]).atan(), (1.0 / p[1][1]).atan());
    for i in 0..8u32 {
        let attr = ((state.starting_sheet + i) % 100) as usize;
        let scale = depth(i) / s;
        let t = (attr * 77) % 100;
        let hash = [(t % 10) as f32 / 10.0, (t / 10) as f32 / 10.0];
        // The off-centre term is 0 for the symmetric frustum.
        let centre = [state.lateral[attr] * repeat + hash[0], state.vertical[attr] * repeat + hash[1]];
        put(
            format!("tex_coord_transform{i}"),
            vec![centre[0], centre[1], repeat * half_fov_x * scale, repeat * half_fov_y * scale],
        );
    }
    out
}

/// The patchy fog quad's vertex: position (homogeneous) and the NDC corner.
const PATCHY_FOG_STRIDE: u32 = 24;

/// `s_vertex_in` of `patchy_fog_hlsl` on PC: `POSITION0` float4,
/// `TEXCOORD0` float2.
pub fn patchy_fog_layout() -> VertexLayout {
    VertexLayout {
        stride: PATCHY_FOG_STRIDE,
        attributes: vec![attribute("POSITION0", VertexFormat::Float32x4, 0), attribute("TEXCOORD0", VertexFormat::Float32x2, 16)],
    }
}

/// The quad (D.5.2): the four NDC corners at view depth 1, un-projected to
/// world space, as two triangles; texcoord = the corner. Its sort point is
/// `eye + forward × sort distance`.
pub fn patchy_fog_quad(view: &View, sort_distance: f32) -> MeshDesc {
    let forward = view.forward;
    let right = normalize(cross(forward, [0.0, 0.0, 1.0]));
    let up = cross(right, forward);
    let p = &view.projection;
    let (tx, ty) = (1.0 / p[0][0], 1.0 / p[1][1]);
    let corners = [[-1.0f32, 1.0], [-1.0, -1.0], [1.0, -1.0], [1.0, 1.0]];
    let mut vertices = Vec::with_capacity(4 * PATCHY_FOG_STRIDE as usize);
    let mut points = Vec::with_capacity(4);
    for [x, y] in corners {
        let world: [f32; 3] = std::array::from_fn(|k| view.position[k] + forward[k] + right[k] * x * tx + up[k] * y * ty);
        points.push(world);
        push_f32s(&mut vertices, &[world[0], world[1], world[2], 1.0, x, y]);
    }
    let sort: [f32; 3] = std::array::from_fn(|k| view.position[k] + forward[k] * sort_distance);
    MeshDesc {
        layout: patchy_fog_layout(),
        vertices: Arc::from(vertices),
        indices: Arc::from(vec![0u32, 1, 2, 0, 2, 3]),
        parts: vec![MeshPart {
            index_start: 0,
            index_count: 6,
            material: MaterialId(0),
            kind: PartKind::Transparent,
            sort: Some(SortPoint { position: sort }),
        }],
        streams: Vec::new(),
        bounds: Aabb::from_points(points),
    }
}

/// The patchy fog drawable: its mesh (layer-local), material and state.
pub struct PatchyFog {
    pub mesh: MeshId,
    pub material: Arc<ExplicitMaterial>,
    pub globals: PatchyFogGlobals,
    pub state: PatchyFogState,
}

/// `_alpha_blend_multiply_add` (`rasterizer_states.cpp:447-455`):
/// `dst = src + dst·(1 − src.a)`, colour and alpha.
pub fn multiply_add_blend() -> BlendKey {
    let component = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    };
    BlendKey::new(Some(wgpu::BlendState { color: component, alpha: component }))
}

/// Patchy fog as a layer (explicit shader 56, drawn by the level frame's
/// sorted transparents stage: its instance is tagged `SKY` so the stage
/// selects it and the cull keeps it whenever a cluster is visible, and its
/// one part is transparent, so no opaque sky stage draws it), when the skya
/// can draw it: a fog bitmap. Whether a frame draws it is the weighted
/// density's ([`PatchyFogWeighted::draws`]), applied by
/// [`patchy_fog_follow`] each frame. `None` (the note in `notes`) when the
/// skya has no fog bitmap or the pass does not translate.
pub fn patchy_fog_layer(
    shaders: &mut Halo3Shaders,
    materials: &mut dyn LayerMaterials,
    globals: PatchyFogGlobals,
    view: &View,
    notes: &mut Vec<String>,
) -> Option<(Layer, PatchyFog)> {
    let Some(bitmap) = globals.fog_bitmap.clone() else {
        notes.push("patchy fog: the skya has no Fog Bitmap".to_owned());
        return None;
    };
    let mut desc = patchy_fog_quad(view, globals.transparent_sort_distance);
    let state = PassState {
        blend: [multiply_add_blend(); 4],
        depth_write: false,
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    };
    let mut material =
        match ExplicitMaterial::explicit(shaders, Halo3Explicit::PatchyFog, desc.layout.id(), state, TRANSPARENT_ENTRY, globals.sort_layer) {
            Ok(material) => material,
            Err(error) => {
                notes.push(format!("patchy fog: {error}"));
                return None;
            }
        };
    let mut layer = Layer { name: "halo3 patchy fog", ..Layer::default() };
    // Sampler 0: the fog bitmap, wrap, bilinear; sampler 1: depth, clamp, point.
    let mut textures = Vec::new();
    let bilinear_wrap = SamplerState { filter: crate::app::model_preview::next::gpu::Filter::Bilinear, ..SamplerState::wrap() };
    for name in &material.texture_names() {
        let texture = if name == "tex_noise" { materials.bitmap(&bitmap, bilinear_wrap) } else { materials.frame_texture(name) };
        match texture {
            Some(texture) => textures.push(texture),
            None => {
                layer.notes.push(format!("patchy fog: no texture for {name}"));
                textures.push(missing_texture(name));
            }
        }
    }
    material.textures = textures;
    layer.shaders.clone_from(&material.stages);
    let material = Arc::new(material);
    layer.scene.materials.push(MaterialEntry { passes: material.clone() });
    desc.parts[0].material = MaterialId(0);
    layer.bytes += (desc.vertices.len() + desc.indices.len() * 4) as u64;
    layer.scene.meshes.push(MeshEntry { desc });
    layer.scene.instances.push(Instance {
        mesh: MeshId(0),
        transform: IDENTITY_TRANSFORM,
        lighting: InstanceLighting::None,
        cubemap: None,
        fade: FadeRange::default(),
        cluster: None,
        tags: PATCHY_FOG.union(DrawableTags::SKY),
        pick: PickId::new(pick_kind::PATCHY_FOG, 0),
    });
    Some((layer, PatchyFog { mesh: MeshId(0), material, globals, state: PatchyFogState::default() }))
}

/// A texture the frame could not give: a key no source loads, so the cache
/// binds white and counts it missing.
pub fn missing_texture(name: &str) -> MaterialTexture {
    struct Missing;
    impl crate::app::model_preview::next::cache::textures::TextureSource for Missing {
        fn load(&self) -> Result<crate::app::model_preview::next::cache::textures::OwnedTexture, String> {
            Err("a frame texture the renderer cannot bind yet".to_owned())
        }
    }
    MaterialTexture { key: TextureKey::new(&format!("<frame:{name}>"), 0), sampler: SamplerState::point_clamp(), source: Arc::new(Missing) }
}

/// Each frame: move the quad (`mesh`: the layer's mesh where the frame put
/// it) to `view`, advance the sheets by `dt` and write the constants. A
/// frame whose weighted density does not draw writes a zero density, so
/// the quad adds nothing (`dst = 0 + dst·(1 − 0)`).
pub fn patchy_fog_follow(
    mesh: &mut MeshEntry,
    fog: &mut PatchyFog,
    view: &View,
    weighted: &PatchyFogWeighted,
    atmosphere: &[[f32; 4]; 7],
    dt: f32,
) {
    let mut desc = patchy_fog_quad(view, fog.globals.transparent_sort_distance);
    if let Some(part) = mesh.desc.parts.first() {
        desc.parts[0].material = part.material;
    }
    mesh.desc = desc;
    let draws = weighted.draws(&fog.globals);
    fog.state.advance(view, weighted.wind_direction, fog.globals.distance_between_sheets, dt);
    let shown = if draws { *weighted } else { PatchyFogWeighted { density: 0.0, ..*weighted } };
    let constants = patchy_fog_constants(view, &fog.globals, &shown, &fog.state, atmosphere);
    let borrowed: Vec<(&str, &[f32])> = constants.iter().map(|(n, v)| (n.as_str(), v.as_slice())).collect();
    fog.material.set_values(&borrowed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::camera::projection::mat_vec;
    use crate::app::model_preview::next::scene::VisibleSet;
    use crate::app::model_preview::next::stages::desc::TargetFormats;
    use crate::app::model_preview::next::stages::executor::plan_frame;
    use crate::app::model_preview::next::stages::FrameDesc;
    use crate::app::model_preview::next::stages::plain::PlainMaterial;
    use crate::core::shader_interface::{UniformBlock, UniformMember};
    use blam_tags::math::RealPoint3d;

    fn view() -> View {
        FreeCamera { position: RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }, yaw: 0.3, pitch: -0.2, fov_y: 1.1, speed: 1.0 }.view([640, 360])
    }

    fn targets() -> LayerTargets {
        LayerTargets { albedo: vec![TargetRef::Frame(0), TargetRef::Frame(1)], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(2) }
    }

    /// A one-triangle mesh in the plain layout at `x`, its part `kind`.
    fn triangle(x: f32, kind: PartKind, sort: Option<[f32; 3]>, material: u32) -> MeshEntry {
        let mut bytes = Vec::new();
        for p in [[x, 0.0, 0.0], [x, 1.0, 0.0], [x, 0.0, 1.0]] {
            push_f32s(&mut bytes, &[p[0], p[1], p[2], 0.0, 0.0, 1.0, 0.0, 0.0]);
        }
        MeshEntry {
            desc: MeshDesc {
                layout: VertexLayout::plain(),
                vertices: Arc::from(bytes),
                indices: Arc::from(vec![0u32, 1, 2]),
                parts: vec![MeshPart { index_start: 0, index_count: 3, material: MaterialId(material), kind, sort: sort.map(|position| SortPoint { position }) }],
                streams: Vec::new(),
                bounds: Aabb { min: [x, 0.0, 0.0], max: [x, 1.0, 1.0] },
            },
        }
    }

    fn placed(mesh: u32, tags: DrawableTags) -> Instance {
        Instance {
            mesh: MeshId(mesh),
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags,
            pick: PickId(mesh),
        }
    }

    /// The transparents stage takes transparent structure, instance and
    /// object parts (not opaque ones, not decals), far to near by their
    /// sorting positions where they have one: the structure part whose
    /// sort point is far draws first though its geometry is near.
    #[test]
    fn transparents_sort_structure_parts_by_their_sorting_position() {
        // The plain material answers every entry; the stage's entry is the
        // transparent one.
        let material = MaterialEntry { passes: Arc::new(PlainMaterial::new([1.0, 1.0, 1.0, 0.5])) };
        let mut scene = Scene { materials: vec![material], ..Scene::default() };
        // Looking down +x from the origin.
        let v = FreeCamera { fov_y: 1.2, speed: 1.0, ..FreeCamera::default() }.view([100, 100]);
        scene.meshes.push(triangle(5.0, PartKind::Transparent, Some([50.0, 0.0, 0.0]), 0)); // 0: near, sorts far
        scene.meshes.push(triangle(20.0, PartKind::Transparent, None, 0)); // 1: by its centre, 20
        scene.meshes.push(triangle(10.0, PartKind::Opaque, None, 0)); // 2: opaque
        scene.meshes.push(triangle(30.0, PartKind::Transparent, None, 0)); // 3: a decal
        scene.instances = vec![
            placed(0, DrawableTags::STRUCTURE),
            placed(1, DrawableTags::INSTANCE),
            placed(2, DrawableTags::STRUCTURE),
            placed(3, DrawableTags::DECAL),
        ];
        let vis = VisibleSet { instances: (0..4).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
        let mut stage = transparents_stage(&targets(), crate::app::model_preview::next::stages::plain::MATERIAL).stage;
        stage.targets = TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() };
        let frame = FrameDesc { stages: vec![stage], ..FrameDesc::default() };
        let plan = plan_frame(&frame, &scene, &vis, &v, &TargetFormats::scene(&frame));
        let order: Vec<u32> = plan.stages[0].batches.iter().map(|b| b.mesh.0).collect();
        // Instance 1 (an instance, no record) sorts from its origin, which is
        // the identity's: 0, nearest; the structure part's record at 50 is
        // farthest.
        assert_eq!(order, vec![0, 1], "opaque parts and decals are not in the stage");
        let count = structure_transparents(&scene);
        assert_eq!(count, TransparentCount { parts: 2, with_sort_point: 1 });
        // Without its record the structure part sorts from its mesh centre
        // (5): the record is what put it first.
        scene.meshes[0].desc.parts[0].sort = None;
        scene.instances[1].transform = crate::app::model_preview::next::scene::bounds::translation([20.0, 0.0, 0.0]);
        let plan = plan_frame(&frame, &scene, &vis, &v, &TargetFormats::scene(&frame));
        let order: Vec<u32> = plan.stages[0].batches.iter().map(|b| b.mesh.0).collect();
        assert_eq!(order, vec![1, 0]);
    }

    fn block(members: &[(&str, ValueType, u32, u32, u32)]) -> WgpuInterface {
        let members: Vec<UniformMember> = members
            .iter()
            .map(|&(name, ty, offset, stride, count)| UniformMember { name: name.to_owned(), ty, offset, stride, count })
            .collect();
        let size = members.iter().map(|m| m.offset + m.stride.max(16) * m.count.max(1)).max().unwrap_or(0);
        WgpuInterface {
            block: Some(UniformBlock { size, members }),
            textures: Vec::new(),
            samplers: Vec::new(),
            buffers: Vec::new(),
            attributes: Vec::new(),
            varyings: Vec::new(),
        }
    }

    fn f32_at(block: &[u8], at: usize) -> f32 {
        f32::from_le_bytes(block[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn members_land_at_their_std140_offsets() {
        let interface = block(&[
            ("a", ValueType::Vec3, 0, 16, 1),
            ("lights", ValueType::Vec4, 16, 16, 3),
            ("m", ValueType::Mat4x3, 64, 64, 1),
            ("n", ValueType::Int, 128, 16, 1),
        ]);
        let mut b = empty_block(&interface);
        assert!(write_member(&mut b, &interface, "a", &[1.0, 2.0, 3.0, 99.0]));
        assert!(write_member(&mut b, &interface, "lights", &[1.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 4.0]));
        assert!(write_member(&mut b, &interface, "m", &(0..12).map(|i| i as f32).collect::<Vec<_>>()));
        assert!(write_member(&mut b, &interface, "n", &[7.0]));
        assert!(!write_member(&mut b, &interface, "nothing", &[1.0]));
        assert_eq!([f32_at(&b, 0), f32_at(&b, 4), f32_at(&b, 8), f32_at(&b, 12)], [1.0, 2.0, 3.0, 0.0], "a vec3 takes three");
        assert_eq!([f32_at(&b, 16), f32_at(&b, 32), f32_at(&b, 48)], [1.0, 2.0, 3.0], "elements at the stride; the fourth is past the array");
        // mat4x3: four vec3 columns, 16 bytes apart.
        assert_eq!([f32_at(&b, 64), f32_at(&b, 72), f32_at(&b, 80), f32_at(&b, 108), f32_at(&b, 120)], [0.0, 2.0, 3.0, 0.0, 11.0]);
        assert_eq!(i32::from_le_bytes(b[128..132].try_into().unwrap()), 7);
    }

    #[test]
    fn the_inverse_z_transform_recovers_view_distance_from_depth() {
        let v = view();
        let t = inverse_z_transform(&v);
        for distance in [0.5f32, 3.0, 40.0, 900.0] {
            let p: [f32; 3] = std::array::from_fn(|k| v.position[k] + v.forward[k] * distance);
            let clip = mat_vec(&v.view_projection(), [p[0], p[1], p[2], 1.0]);
            let depth = clip[2] / clip[3];
            let tx = t[0] * depth + t[2];
            let ty = t[1] * depth + t[3];
            let got = tx / -ty;
            assert!((got - distance).abs() < distance * 1e-4, "{distance}: {got}");
        }
        // A transform with z and w swapped would not: the check can fail.
        let wrong = [t[2], t[3], t[0], t[1]];
        let clip = v.clip(std::array::from_fn(|k| v.position[k] + v.forward[k] * 40.0));
        let d = clip[2] / clip[3];
        assert!((((wrong[0] * d + wrong[2]) / -(wrong[1] * d + wrong[3])) - 40.0).abs() > 1.0);
    }

    /// The quad's corners un-project to view depth 1 at the NDC corners, and
    /// its sort point is the sort distance ahead.
    #[test]
    fn the_patchy_fog_quad_covers_the_screen_at_depth_one() {
        let v = view();
        let quad = patchy_fog_quad(&v, 40.0);
        let corners = [[-1.0f32, 1.0], [-1.0, -1.0], [1.0, -1.0], [1.0, 1.0]];
        for (i, corner) in corners.iter().enumerate() {
            let at = i * PATCHY_FOG_STRIDE as usize;
            let read = |k: usize| f32::from_le_bytes(quad.vertices[at + 4 * k..at + 4 * k + 4].try_into().unwrap());
            let world = [read(0), read(1), read(2)];
            let clip = v.clip(world);
            assert!((clip[0] / clip[3] - corner[0]).abs() < 1e-4 && (clip[1] / clip[3] - corner[1]).abs() < 1e-4, "corner {i}");
            assert!((v.depth_of(world) - 1.0).abs() < 1e-4);
            assert_eq!([read(4), read(5)], *corner, "texcoord is the corner");
        }
        let sort = quad.parts[0].sort.unwrap().position;
        assert!((v.depth_of(sort) - 40.0).abs() < 1e-3);
        assert_eq!(quad.parts[0].kind, PartKind::Transparent);
    }

    #[test]
    fn patchy_fog_weights_only_flagged_settings_and_its_constants_follow_d5() {
        let setting = |patchy, density, full, half| PatchyFogSetting {
            enabled: true,
            patchy,
            sea_level: 10.0,
            sheet_density: density,
            full_intensity_height: full,
            half_intensity_height: half,
            wind_direction: [1.0, 0.0, 0.0],
        };
        let settings = [setting(true, 2.0, 5.0, 15.0), setting(false, 100.0, 50.0, 50.0), PatchyFogSetting { enabled: false, ..setting(true, 7.0, 0.0, 0.0) }];
        let weighted = PatchyFogWeighted::accumulate(&settings, &[0.5, 0.5, 1.0]);
        assert_eq!(weighted.density, 1.0, "the unflagged and the disabled settings add no density");
        assert_eq!(weighted.reference_datum_plane, 10.0, "sea level from every enabled setting");
        let globals = PatchyFogGlobals {
            fog_bitmap: Some("fog".into()),
            texture_repeat_rate: std::f32::consts::TAU,
            distance_between_sheets: 4.0,
            depth_fade_factor: 0.25,
            transparent_sort_distance: 30.0,
            sort_layer: SortLayer::NORMAL,
        };
        assert!(weighted.draws(&globals));
        assert!(!PatchyFogWeighted { density: 0.0005, ..weighted }.draws(&globals), "the callback's 0.001 threshold");
        let v = view();
        let mut state = PatchyFogState::default();
        state.advance(&v, [0.0; 3], 4.0, 0.0);
        let constants = patchy_fog_constants(&v, &globals, &weighted, &state, &[[0.0; 4]; 7]);
        let get = |name: &str| constants.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()).unwrap();
        let attenuation = get("attenuation_data");
        assert_eq!(attenuation[0], 2.5 + 10.0, "full height + the datum plane");
        assert!((attenuation[1] - std::f32::consts::LN_2 / 5.0).abs() < 1e-6);
        assert_eq!(get("sheet_depths1")[0], state.distance_to_first_sheet + 16.0);
        // Sheet attribute 0's hash offset is (0, 0); attribute 1's is
        // (77 % 10, 77 / 10) / 10.
        let first = get("tex_coord_transform0");
        let second = get("tex_coord_transform1");
        assert_eq!(state.starting_sheet, 1, "the first sheet was stepped past the near plane");
        assert!((first[0] - 0.7).abs() < 1e-6 && (first[1] - 0.7).abs() < 1e-6, "{first:?}");
        assert!((second[0] - (154 % 100 % 10) as f32 / 10.0).abs() < 1e-6, "{second:?}");
        // The wind moves the noise: after a second of wind across the view
        // the sheets' lateral offsets change.
        let before = state.lateral;
        let right = normalize(cross(v.forward, [0.0, 0.0, 1.0]));
        state.advance(&v, right, 4.0, 1.0);
        assert_ne!(before, state.lateral);
    }
}
