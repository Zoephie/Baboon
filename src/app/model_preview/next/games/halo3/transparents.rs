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

use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_render::cache::texture_cache::TextureKey;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::VertexLayoutId;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_sim::math::bounds::cross;
use blam_sim::math::bounds::dot;
use blam_sim::math::bounds::normalize;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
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
use blam_render::render::render_mesh::SortPoint;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render::render_stages::StageDesc;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render_stages::TargetSet;
#[cfg(test)]
use blam_render::render::render_stages::DrawOrder;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageKind;
use blam_shade::hlsl::emit::Stage;
use super::level_frame::{BlockValue, Halo3LevelState, Halo3ViewGlobals, halo3_global, write_block};
use super::shaders::{Halo3Explicit, Halo3Shaders, Halo3Vertex};

// ---------------------------------------------------------------- tags

/// Decals drawn after static lighting (`_pass_post_static_lighting`). Decals
/// drawn after albedo carry [`DrawableTags::DECAL`]. A B-8 bit, past B-2's
/// seven (`scene/instance.rs`).
pub const DECAL_LIT: DrawableTags = DrawableTags::DECAL_LIT;
/// The patchy fog quad.
pub const PATCHY_FOG: DrawableTags = DrawableTags::PATCHY_FOG;
/// Post-albedo decals that bump-modulate: their second draw, into the
/// normal target (Ares `decals.cpp:3329`).
pub const DECAL_BUMP: DrawableTags = DrawableTags::DECAL_BUMP;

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
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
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
/// uniforms, per-draw answers and sort, with every pass reading the layer's
/// mesh layout and drawing in the state of the layer entry asked for (each
/// asks the inner material for `inner_entry`); entries not listed have no
/// pass. Interface textures named in `frame_textures` are bound to frame
/// targets instead of the inner material's (water's scene copy and depth).
pub struct LayerMaterial {
    pub inner: Arc<dyn MaterialPasses>,
    /// The layout of the meshes the layer built for this material.
    pub layout: VertexLayoutId,
    /// The layer's entries and the state each draws in.
    pub entries: Vec<(EntryName, PassState)>,
    pub inner_entry: EntryName,
    pub frame_textures: Vec<(String, MaterialTexture)>,
    /// The blend factor of a specular-modulating decal's albedo draw
    /// (`set_blend_factor(real_alpha_to_pixel32(multiplier))`). The executor
    /// sets no blend constant yet (notes-b8-h3-layers.md): until it does,
    /// wgpu's default (0) is used.
    pub blend_constant: Option<[f64; 4]>,
}

impl LayerMaterial {
    /// One entry, drawn in `state`.
    pub fn new(inner: Arc<dyn MaterialPasses>, layout: VertexLayoutId, entry: EntryName, state: PassState, inner_entry: EntryName) -> Self {
        Self { inner, layout, entries: vec![(entry, state)], inner_entry, frame_textures: Vec::new(), blend_constant: None }
    }

    fn state(&self, entry: EntryName) -> Option<&PassState> {
        self.entries.iter().find(|(known, _)| *known == entry).map(|(_, state)| state)
    }

}

impl MaterialPasses for LayerMaterial {
    fn lod_biases(&self) -> Vec<(String, blam_sim::bitmaps::bitmap_images::LodBias)> {
        self.inner.lod_biases()
    }

    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let state = self.state(entry)?.clone();
        let pass = self.inner.pass(self.inner_entry, vertex)?;
        Some(PassRef { layout: self.layout, state, ..pass })
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if self.state(entry).is_some() { self.inner.textures(self.inner_entry) } else { Vec::new() }
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        if self.state(entry).is_some() { self.inner.uniforms(self.inner_entry) } else { Vec::new() }
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        self.inner.merges_instances(self.inner_entry) || self.state(entry).is_none()
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        self.state(entry)?;
        self.inner.draw_block(self.inner_entry, draw)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id)
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if self.state(entry).is_none() {
            return Vec::new();
        }
        let mut textures = self.inner.draw_textures(self.inner_entry, draw);
        if let Some(interface) = draw.pass.interface.as_deref() {
            for (i, binding) in interface.textures.iter().enumerate() {
                let Some((_, frame)) = self.frame_textures.iter().find(|(name, _)| *name == binding.name) else { continue };
                if textures.len() <= i {
                    textures.resize_with(i + 1, || missing_texture(&binding.name));
                }
                textures[i] = frame.clone();
            }
        }
        textures
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if self.state(entry).is_some() { self.inner.draw_uniforms(self.inner_entry, draw) } else { Vec::new() }
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }

    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset()
    }
}

/// A material for an explicit shader (patchy fog, decorators): one pass for
/// one entry, its textures, and its whole uniform block written per draw
/// ([`MaterialPasses::draw_block`]) by member name: the values the layer set
/// ([`Self::set_values`]), then the frame's per-view globals from B-6's
/// [`halo3_global`] for the draw's view (`View_Projection` with y turned,
/// `Camera_Position`, `g_exposure`, `v_atmosphere_constant_*`, which also
/// answer the pixel stages' `atmosphere_constant_*`). Decorators' LOD
/// constants follow the draw's view size; `wind_data2.w` is the scene time.
pub struct ExplicitMaterial {
    pub pass: PassRef,
    pub entry: EntryName,
    pub textures: Vec<MaterialTexture>,
    pub layer: SortLayer,
    /// The pass's stages (the translator's text as B-6's level passes take
    /// it: the block is the shader's own, no header), registered by the
    /// executor through [`MaterialPasses::stage`].
    pub stages: Vec<ShaderStage>,
    /// The level's per-view values; `None`: B-6's defaults.
    pub globals: Option<Arc<Halo3LevelState>>,
    /// A decorator set's `start fade`, `end fade`.
    pub lod: Option<(f32, f32)>,
    /// A decorator's wind (`wind_data`, `wind_data2` and the gust texture,
    /// by the camera's BSP; `decorators::halo3_decorators`).
    pub wind: Option<Arc<crate::app::model_preview::next::games::halo4::decorators::H4DecoratorWind>>,
    values: Mutex<Vec<(String, Vec<f32>)>>,
}

impl ExplicitMaterial {
    pub fn new(pass: PassRef, entry: EntryName, textures: Vec<MaterialTexture>, layer: SortLayer) -> Self {
        Self { pass, entry, textures, layer, stages: Vec::new(), globals: None, lod: None, wind: None, values: Mutex::new(Vec::new()) }
    }

    /// `shader`'s pass (S-2's [`Halo3Shaders::explicit`]) for meshes of
    /// `layout`, drawn in `state` for `entry`. Textures are set by the
    /// caller, in the interface's order.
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
            let stage = ShaderStage {
                label: "halo3 explicit",
                source: StageSource::Glsl { source: kept.source.clone(), fragment: kind == Stage::Pixel },
                entry: "main".to_owned(),
            };
            let id = stage.id();
            stages.push(stage);
            Ok(id)
        };
        let vertex = stage_of(translated.vertex, Stage::Vertex)?;
        let fragment = translated.fragment.map(|id| stage_of(id, Stage::Pixel)).transpose()?;
        let pass = PassRef { vertex, fragment, layout, interface: translated.interface, state };
        Ok(Self { stages, ..Self::new(pass, entry, Vec::new(), layer) })
    }

    /// A material drawing `template`'s pass with its textures, stages and
    /// globals (a decorator group of a set).
    pub fn sharing(template: &ExplicitMaterial) -> Self {
        Self {
            stages: template.stages.clone(),
            globals: template.globals.clone(),
            wind: template.wind.clone(),
            ..Self::new(template.pass.clone(), template.entry, template.textures.clone(), template.layer)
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

    /// What one draw seen from `view` at scene time `time` writes for the
    /// member `name` (the type doc's order).
    pub fn member(&self, name: &str, view: &View, time: f32, globals: &Halo3ViewGlobals) -> Option<BlockValue> {
        if name == "LOD_constants"
            && let Some((start, end)) = self.lod
        {
            return Some(BlockValue::vec4(super::decorators::lod_constants(start, end, super::decorators::decorator_distance_scale(view))));
        }
        if let Some(wind) = &self.wind
            && (name == "wind_data" || name == "wind_data2")
        {
            let [data, data2] = wind.constants_at(globals.cluster.map(|c| c.bsp), time);
            return Some(BlockValue::vec4(if name == "wind_data" { data } else { data2 }));
        }
        if let Some(value) = self.value(name) {
            let rows = value.chunks(4).map(|c| std::array::from_fn(|k| c.get(k).copied().unwrap_or(0.0))).collect();
            return Some(BlockValue::Floats(rows));
        }
        if name == "wind_data2" {
            return Some(BlockValue::vec4([0.0, 0.0, 0.0, time]));
        }
        if let Some(n) = name.strip_prefix("atmosphere_constant_") {
            return halo3_global(&format!("v_atmosphere_constant_{n}"), view, globals);
        }
        halo3_global(name, view, globals)
    }
}

impl MaterialPasses for ExplicitMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == self.entry).then(|| self.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == self.entry { self.textures.clone() } else { Vec::new() }
    }

    /// A decorator's gust noise follows the camera's BSP's wind.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        let mut textures = self.textures(entry);
        if let Some(wind) = &self.wind {
            let bsp = self.globals.as_ref().and_then(|state| state.view().cluster).map(|c| c.bsp);
            if let (Some(at), Some(gust)) = (self.texture_names().iter().position(|name| name.contains("wind_texture")), wind.texture_at(bsp))
                && let Some(slot) = textures.get_mut(at)
            {
                *slot = gust;
            }
        }
        textures
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        if entry != self.entry {
            return None;
        }
        let interface = draw.pass.interface.as_deref()?;
        let globals = self.globals.as_ref().map(|state| state.view()).unwrap_or_default();
        let time = draw.scene.constants.view.time;
        Some(write_block(interface, |name| self.member(name, draw.view, time, &globals)))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }

    fn sort_layer(&self) -> SortLayer {
        self.layer
    }
}

/// `attribute`'s fixed location (`core::hlsl::wgpu`'s table, by canonical
/// semantic).
pub fn location(semantic: &str) -> u32 {
    blam_shade::hlsl::wgpu_layout::attribute_location(semantic).unwrap_or_else(|| panic!("{semantic} has no fixed location"))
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
#[cfg(test)]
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
            // Patchy fog samples the depth it tests against.
            depth_read_only: true,
            view: None,
            blend_constant: None,
            scissor: None,
        },
    }
}

/// Transparent parts in a scene, and those with a sorting position.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg(test)]
pub struct TransparentCount {
    pub parts: usize,
    pub with_sort_point: usize,
}

/// How many structure and instance parts the transparents stage draws, and
/// how many sort from their own `part sorting position`.
#[cfg(test)]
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
/// frames in the preview but for the user's moves and turns, which
/// `advance` takes as the engine's `get_relative_movement` does.
#[derive(Debug, Clone, PartialEq)]
pub struct PatchyFogState {
    pub distance_to_first_sheet: f32,
    pub starting_sheet: u32,
    pub roll: f32,
    pub lateral: [f32; 100],
    pub vertical: [f32; 100],
    /// The last frame's eye, forward and up (`m_last_eye_position`,
    /// `m_last_forward`, `m_last_up`); `None` before the first frame.
    last: Option<([f32; 3], [f32; 3], [f32; 3])>,
}

impl Default for PatchyFogState {
    fn default() -> Self {
        Self { distance_to_first_sheet: 0.0, starting_sheet: 0, roll: 0.0, lateral: [0.0; 100], vertical: [0.0; 100], last: None }
    }
}

/// The view's near distance the sheets start at: the free camera's
/// (`blam_sim::camera::flying_camera`), the engine's `near_z`.
pub const PATCHY_FOG_NEAR: f32 = blam_sim::camera::flying_camera::FLYING_CAMERA_NEAR;

/// Halo 3's `quaternion_to_euler_angles` (Ares `math/real_math.cpp`, MCC
/// `0x18018B1C0`) of `(i, j, k, w)`: `[yaw, pitch, roll]` in its own order,
/// `pitch` the turn about forward and `roll` the turn up or down (Halo 4
/// names them the other way round, `sky_atm::patchy_fog_halo4`).
pub fn halo3_quaternion_to_euler(q: [f32; 4]) -> [f32; 3] {
    let [x, y, z, w] = q;
    let (xx, yy, zz, ww) = (x * x, y * y, z * z, w * w);
    let yaw = (2.0 * (x * y + z * w)).atan2(xx - yy - zz + ww);
    let pitch = (2.0 * (z * y + x * w)).atan2(-xx - yy + zz + ww);
    let numerator = -2.0 * (z * x - y * w);
    let denominator = xx + yy + zz + ww;
    let roll = if denominator != 0.0 { (numerator / denominator).clamp(-1.0, 1.0).asin() } else { 0.0 };
    [yaw, pitch, roll]
}

/// `c_patchy_fog::get_relative_movement` (Ares `render_patchy_fog.cpp`,
/// MCC `0x1806B31B0`) then `find_euler_angles` (`0x1806B34E0`): the turn
/// from the last basis (`forward`, `up`) to this one, in the last basis, as
/// [`halo3_quaternion_to_euler`]'s angles.
pub fn halo3_relative_turn(last_forward: [f32; 3], last_up: [f32; 3], forward: [f32; 3], up: [f32; 3]) -> [f32; 3] {
    let last_left = cross(last_up, last_forward);
    let relative = |v: [f32; 3]| [dot(last_forward, v), dot(last_left, v), dot(last_up, v)];
    let (f, u) = (relative(forward), relative(up));
    let left = cross(u, f);
    let q = blam_sim::sky_atm::patchy_fog_halo4::matrix3x3_rotation_to_quaternion([f, left, u]);
    halo3_quaternion_to_euler(q)
}

impl PatchyFogState {
    /// One frame of `dt` seconds (D.5.3, `render_patchy_fog.cpp`): the eye's
    /// movement less the wind's drift, split along the view; the first
    /// sheet moves by the forward part and is kept within one sheet
    /// spacing of the near plane, whole sheets stepping the attribute index
    /// (mod 100); each sheet's noise offset moves by the sideways and
    /// upward parts over the spacing, and by the camera's turn since the
    /// last frame (`d_theta = −yaw`, `d_phi = −roll`, whole: Halo 3 and
    /// ODST (`atlas_tag_test` `0x14095C870`) damp nothing, unlike Reach and
    /// Halo 4) times the sheet's distance over the spacing, so a sheet's
    /// noise stays on the world as the camera turns; the turn about forward
    /// turns the texture basis (`m_roll −= pitch`). The first frame moves
    /// nothing (the engine's first frame from a cleared state reads the
    /// eye's offset from the origin and a half turn; the preview starts its
    /// sheets where it is [deviation, the still pictures]).
    pub fn advance(&mut self, view: &View, wind: [f32; 3], spacing: f32, dt: f32) {
        let spacing = spacing.max(1e-3);
        let forward = view.forward;
        let right = normalize(cross(forward, [0.0, 0.0, 1.0]));
        let up = cross(right, forward);
        let (movement, turn) = match self.last {
            Some((eye, last_forward, last_up)) => (std::array::from_fn(|k| view.position[k] - eye[k]), halo3_relative_turn(last_forward, last_up, forward, up)),
            None => ([0.0; 3], [0.0; 3]),
        };
        self.last = Some((view.position, forward, up));
        let (d_theta, d_phi) = (-turn[0], -turn[2]);
        self.roll -= turn[1];
        let net: [f32; 3] = std::array::from_fn(|k| movement[k] - wind[k] * dt);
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
            let scale = (self.distance_to_first_sheet + i as f32 * spacing) / spacing;
            self.lateral[attr] += (rightward_motion / spacing) * basis[0] + (upward_motion / spacing) * basis[2];
            self.vertical[attr] += (rightward_motion / spacing) * basis[1] + (upward_motion / spacing) * basis[3];
            self.lateral[attr] += scale * d_theta * basis[0] + scale * d_phi * basis[2];
            self.vertical[attr] += scale * d_theta * basis[1] + scale * d_phi * basis[3];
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

/// `window_pixel_bounds`: the quad's corner (`texcoord`, +y at the top of
/// the view) to the scene depth's texture coordinate. The window is the
/// whole screen, so the centre is 0.5 and the half extents 0.5
/// (`render_patchy_fog.cpp` builds them from the window's pixel rectangle;
/// its +0.5-pixel term is D3D9's texel centre, which wgpu does not have).
/// The engine's `w` is −0.5: D3D's texture row 0 is the top of the
/// screen. Here the passes turn clip y over (`halo3_view_projection`), so
/// the targets hold the picture in GL row order, the top of the view at
/// the last row, and `w` is +0.5. With the engine's sign the fog read the
/// depth of the row mirrored about the centre: sky seen above a wall laid
/// hard-edged sheets on the floor below it, and near geometry was fogged
/// as if it were far (guardian).
pub const PATCHY_FOG_WINDOW_BOUNDS: [f32; 4] = [0.5, 0.5, 0.5, 0.5];

/// The patchy fog pixel constants for `view` (D.5.4), but the seven
/// atmosphere vectors, which the material answers per draw from the level's
/// view globals ([`ExplicitMaterial`]).
pub fn patchy_fog_constants(
    view: &View,
    globals: &PatchyFogGlobals,
    weighted: &PatchyFogWeighted,
    state: &PatchyFogState,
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
    put("window_pixel_bounds".into(), PATCHY_FOG_WINDOW_BOUNDS.to_vec());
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
            sort: Some(SortPoint { position: sort, farther: 0.0, plane: None }),
        }],
        streams: Vec::new(),
        bounds: Aabb::from_points(points),
    }
}

/// The frame a view's patchy fog quad lies in: local `(x, y, 1, 1)` to the
/// quad's point at texcoord `(x, y)` (view depth 1, [`patchy_fog_quad`]'s
/// construction): `eye + forward + right · x · tan_x + up · y · tan_y`.
pub fn patchy_fog_frame(view: &View) -> blam_sim::render::render_view::Mat4 {
    let forward = view.forward;
    let right = normalize(cross(forward, [0.0, 0.0, 1.0]));
    let up = cross(right, forward);
    let p = &view.projection;
    let (tx, ty) = (1.0 / p[0][0], 1.0 / p[1][1]);
    let e = view.position;
    [
        [right[0] * tx, right[1] * tx, right[2] * tx, 0.0],
        [up[0] * ty, up[1] * ty, up[2] * ty, 0.0],
        [forward[0], forward[1], forward[2], 0.0],
        [e[0], e[1], e[2], 1.0],
    ]
}

/// The world transform taking the quad built for `built` to `view`'s own
/// quad, point for point by texcoord: what the engine draws each frame
/// (`render_patchy_fog.cpp` un-projects the screen's corners at view depth
/// 1 through each view's inverse view-projection). The level's quad is
/// fixed at load (the scene is immutable), so the pass's vertex stage
/// takes its `world_space` through this ([`PATCHY_FOG_WORLD`]) and its
/// `View_Projection` is the view's times this: each pixel's view ray
/// (height fade, sun) and its place on the screen are `view`'s own.
pub fn patchy_fog_world_transform(built: &View, view: &View) -> blam_sim::render::render_view::Mat4 {
    use blam_sim::render::render_view::{MAT4_IDENTITY, mat_mul};
    let inverse = super::shadows::invert4(&patchy_fog_frame(built)).unwrap_or(MAT4_IDENTITY);
    mat_mul(&patchy_fog_frame(view), &inverse)
}

/// The uniform the patched vertex stage takes `world_space` through
/// ([`patchy_fog_world_transform`]).
pub const PATCHY_FOG_WORLD: &str = "baboon_patchy_world";

/// The translated `patchy_fog` vertex line passing the vertex's position
/// through as `world_space`, and its replacement through
/// [`PATCHY_FOG_WORLD`].
const PATCHY_FOG_WORLD_LINE: (&str, &str) =
    ("(l_vertex_out.world_space = l_vertex_in.position);", "(l_vertex_out.world_space = (baboon_patchy_world * l_vertex_in.position));");

/// `material`'s stages and interface with [`PATCHY_FOG_WORLD`]: a `mat4`
/// appended to the uniform block (both stages declare the block whole), and
/// the vertex stage's `world_space` taken through it. An error (nothing
/// changed) when the translation does not hold the lines patched.
pub fn patch_patchy_fog_world(material: &mut ExplicitMaterial) -> Result<(), String> {
    use blam_shade::interface::{UniformMember, ValueType};
    let mut interface = material.pass.interface.as_deref().cloned().ok_or("patchy fog: no interface")?;
    let block = interface.block.as_mut().ok_or("patchy fog: no uniform block")?;
    let offset = block.size.div_ceil(16) * 16;
    block.members.push(UniformMember { name: PATCHY_FOG_WORLD.to_owned(), ty: ValueType::Mat4, offset, stride: 0, count: 1 });
    block.size = offset + 64;
    let mut stages = Vec::new();
    let mut ids = Vec::new();
    for stage in &material.stages {
        let StageSource::Glsl { source, fragment } = &stage.source else { return Err("patchy fog: a stage not in GLSL".to_owned()) };
        let start = source.find("uniform hlsl_Params {").ok_or("patchy fog: no uniform block in a stage")?;
        let end = start + source[start..].find("\n};").ok_or("patchy fog: an unclosed uniform block")?;
        let mut text = format!("{}\n    mat4x4 {PATCHY_FOG_WORLD};{}", &source[..end], &source[end..]);
        if !*fragment {
            let (line, patched) = PATCHY_FOG_WORLD_LINE;
            if !text.contains(line) {
                return Err("patchy fog: the vertex stage has no world_space line".to_owned());
            }
            text = text.replace(line, patched);
        }
        let patched = ShaderStage { source: StageSource::Glsl { source: Arc::from(text), fragment: *fragment }, ..stage.clone() };
        ids.push((stage.id(), patched.id()));
        stages.push(patched);
    }
    let renamed = |id: ShaderId| ids.iter().find(|(old, _)| *old == id).map_or(id, |(_, new)| *new);
    material.pass.fragment = material.pass.fragment.map(renamed);
    material.pass.vertex = renamed(material.pass.vertex);
    material.pass.interface = Some(Arc::new(interface));
    material.stages = stages;
    Ok(())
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
    targets: &LayerTargets,
    level: Option<Arc<Halo3LevelState>>,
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
    if let Err(error) = patch_patchy_fog_world(&mut material) {
        layer.notes.push(format!("{error}: the view ray is the built camera's"));
    }
    // Sampler 0: the fog bitmap, wrap, bilinear; sampler 1: depth, clamp, point.
    let mut textures = Vec::new();
    let bilinear_wrap = SamplerState { filter: blam_render::rasterizer::Filter::Bilinear, ..SamplerState::wrap() };
    for name in &material.texture_names() {
        let texture = match explicit_sampler_name(name) {
            "tex_noise" => materials.bitmap(&bitmap, bilinear_wrap),
            // Sampler 1: `_surface_depth_stencil`, clamp, point.
            "tex_scene_depth" => Some(MaterialTexture::frame(targets.depth, SamplerState::point_clamp())),
            _ => materials.frame_texture(name),
        };
        match texture {
            Some(texture) => textures.push(texture),
            None => {
                layer.notes.push(format!("patchy fog: no texture for {name}"));
                textures.push(missing_texture(name));
            }
        }
    }
    material.textures = textures;
    material.globals = level;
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

/// An explicit shader's sampler by its source name. The translator names a
/// global sampler `GlobalTexture_<name>`, and a local one (a
/// `LOCAL_SAMPLER_2D*` struct, whose pair collapses to its texture) by its
/// texture, `LocalTexture_<name>` (`global_localsampler.fx`'s DX11
/// `DECLARE_LOCAL_SAMPLER*`). Patchy fog's `tex_noise` and
/// `tex_scene_depth` are local: matched with the global prefix alone, both
/// bound white, and a white depth (1, the near plane in the reversed
/// buffer) put every sheet behind the scene, so the fog drew nothing.
pub fn explicit_sampler_name(name: &str) -> &str {
    name.strip_prefix("GlobalTexture_").or_else(|| name.strip_prefix("LocalTexture_")).unwrap_or(name)
}

/// A texture the frame could not give: a key no source loads, so the cache
/// binds white and counts it missing.
pub fn missing_texture(name: &str) -> MaterialTexture {
    struct Missing;
    impl blam_render::cache::texture_cache::TextureSource for Missing {
        fn load(&self) -> Result<blam_render::cache::texture_cache::OwnedTexture, String> {
            Err("a frame texture the renderer cannot bind yet".to_owned())
        }
    }
    MaterialTexture { key: TextureKey::new(&format!("<frame:{name}>"), 0), sampler: SamplerState::point_clamp(), source: Arc::new(Missing) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_sim::render::render_view::mat_vec;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::render_stages::TargetFormats;
    use blam_render::render::render::plan_frame;
    use blam_render::render::FrameDesc;
    use blam_render::render::render_plain::PlainMaterial;
    use blam_shade::interface::{UniformBlock, UniformMember, ValueType, WgpuInterface};
    use blam_tags::math::RealPoint3d;

    fn view() -> View {
        FlyingCamera { position: RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }, yaw: 0.3, pitch: -0.2, fov_y: 1.1, speed: 1.0 }.view([640, 360])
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
                parts: vec![MeshPart { index_start: 0, index_count: 3, material: MaterialId(material), kind, sort: sort.map(|position| SortPoint { position, farther: 0.0, plane: None }) }],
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
        let v = FlyingCamera { fov_y: 1.2, speed: 1.0, ..FlyingCamera::default() }.view([100, 100]);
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
        let mut stage = transparents_stage(&targets(), blam_render::render::render_plain::MATERIAL).stage;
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
        scene.instances[1].transform = blam_sim::math::bounds::translation([20.0, 0.0, 0.0]);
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

    /// An explicit material's per-draw block: the layer's own values win,
    /// then the decorators' LOD at the draw's view size, the scene time in
    /// `wind_data2`, the pixel stage's `atmosphere_constant_*` answered by
    /// the view's vertex constants, and B-6's globals for the draw's view
    /// (`View_Projection` changes with the view; a value the layer set does
    /// not).
    #[test]
    fn an_explicit_block_is_written_per_draw_from_the_draws_view() {
        let interface = block(&[
            ("View_Projection", ValueType::Mat4, 0, 64, 1),
            ("instance_compression_offset", ValueType::Vec3, 64, 16, 1),
            ("LOD_constants", ValueType::Vec4, 80, 16, 1),
            ("wind_data2", ValueType::Vec4, 96, 16, 1),
            ("atmosphere_constant_1", ValueType::Vec4, 112, 16, 1),
        ]);
        let pass = PassRef {
            vertex: ShaderId(1),
            fragment: None,
            layout: VertexLayoutId(0),
            interface: Some(Arc::new(interface)),
            state: PassState::default(),
        };
        let mut material = ExplicitMaterial::new(pass.clone(), EntryName("explicit"), Vec::new(), SortLayer::NORMAL);
        material.lod = Some((12.0, 14.0));
        material.set_values(&[("instance_compression_offset", &[1.0, 2.0, 3.0])]);
        let mut scene = Scene::default();
        scene.constants.view.time = 7.5;
        let draw = |view: &View| {
            let context = DrawContext { stage: "test", view, scene: &scene, instance: 0, instances: &[0], mesh: MeshId(0), part: 0, pass: &pass };
            material.draw_block(EntryName("explicit"), &context).expect("a block")
        };
        let small = view();
        let large = FlyingCamera { position: RealPoint3d { x: 9.0, y: 2.0, z: 3.0 }, yaw: 0.3, pitch: -0.2, fov_y: 1.1, speed: 1.0 }.view([1920, 1080]);
        let (a, b) = (draw(&small), draw(&large));
        assert_eq!([f32_at(&a, 64), f32_at(&a, 68), f32_at(&a, 72)], [1.0, 2.0, 3.0], "the layer's value");
        assert_eq!(&a[64..76], &b[64..76], "whatever the view");
        assert_ne!(&a[0..64], &b[0..64], "View_Projection follows the draw's view");
        let expected = super::super::level_frame::halo3_view_projection(&small);
        assert_eq!(f32_at(&a, 4), expected[0][1], "B-6's matrix, y turned");
        assert_eq!(f32_at(&a, 108), 7.5, "the scene time");
        let Some(BlockValue::Floats(fog)) = halo3_global("v_atmosphere_constant_1", &small, &Halo3ViewGlobals::default()) else {
            panic!("B-6 answers the vertex atmosphere constants")
        };
        assert_eq!([f32_at(&a, 112), f32_at(&a, 116), f32_at(&a, 120), f32_at(&a, 124)], fog[0], "the pixel stage's name, the view's value");
        // LOD at each draw's view: MCC's scale (the throttle over the
        // camera's fov scale, × the resolution: `decorator_distance_scale`)
        // of 640x360 against 1920x1080, which differ.
        let lod = |view: &View| super::super::decorators::lod_constants(12.0, 14.0, super::super::decorators::decorator_distance_scale(view));
        assert!((f32_at(&a, 80) - lod(&small)[0]).abs() < 1e-5 && (f32_at(&b, 80) - lod(&large)[0]).abs() < 1e-5);
        assert_ne!(f32_at(&a, 80), f32_at(&b, 80), "control: the views' scales differ");
        assert!(material.draw_block(EntryName("other"), &DrawContext { stage: "test", view: &small, scene: &scene, instance: 0, instances: &[0], mesh: MeshId(0), part: 0, pass: &pass }).is_none());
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

    /// Local and global samplers both answer by their source name; other
    /// names pass through (the control: a name with neither prefix).
    #[test]
    fn explicit_samplers_answer_by_their_source_name() {
        assert_eq!(explicit_sampler_name("LocalTexture_tex_scene_depth"), "tex_scene_depth");
        assert_eq!(explicit_sampler_name("LocalTexture_tex_noise"), "tex_noise");
        assert_eq!(explicit_sampler_name("GlobalTexture_depth_buffer"), "depth_buffer");
        assert_eq!(explicit_sampler_name("tex_noise_LocalTexture_"), "tex_noise_LocalTexture_");
    }

    /// The kit's `patchy_fog` (translated) over a green box 5 units ahead
    /// in the top of the view and a blue wall 200 off: with the sheets 10
    /// units apart every sheet is behind the box and in front of the wall,
    /// so the depth fade leaves the box clear and the wall fogged red (the
    /// noise is bound white). The must-fail control, the engine's D3D
    /// `window_pixel_bounds` (`w` −0.5): the fog reads the depth of the
    /// mirrored row, so the box, whose mirror is wall, is fogged, and the
    /// wall rows mirroring the box are left clear: the hard-edged sheets
    /// seen on guardian.
    #[test]
    fn patchy_fog_fades_into_the_depth_of_its_own_pixel() {
        use super::gpu_test::{ahead, boxed, clear_stage, draw, encode_stage, gpu, placed, setup};
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use blam_render::render::render_plain as plain;
        use blam_render::render::render_plain::PlainMaterial;
        use crate::core::game::GameId;
        let Some(root) = kit_root(GameId::Halo3) else { return };
        let Some(gpu) = gpu() else { return };
        let source = kit_source_at(&root, GameId::Halo3);
        let (out, mut caches) = setup(&gpu);
        let targets = LayerTargets { albedo: vec![TargetRef::Frame(0)], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(0) };
        let view = ahead();
        let mut run = |fog: Option<[f32; 4]>| {
            let mut shaders = Halo3Shaders::new(&source);
            let mut scene = Scene {
                materials: vec![
                    MaterialEntry { passes: Arc::new(PlainMaterial::new([0.0, 1.0, 0.0, 1.0])) },
                    MaterialEntry { passes: Arc::new(PlainMaterial::new([0.0, 0.0, 1.0, 1.0])) },
                ],
                meshes: vec![boxed(MaterialId(0), 1.0), boxed(MaterialId(1), 100.0)],
                ..Scene::default()
            };
            scene.instances.push(placed(0, [6.0, 0.0, 2.0], DrawableTags::STRUCTURE));
            scene.instances.push(placed(1, [300.0, 0.0, 0.0], DrawableTags::STRUCTURE));
            if let Some(bounds) = fog {
                let state = PassState { cull: CullKey::NONE, ..PassState::blended(multiply_add_blend()) };
                let mut material = ExplicitMaterial::explicit(&mut shaders, Halo3Explicit::PatchyFog, patchy_fog_layout().id(), state, TRANSPARENT_ENTRY, SortLayer::NORMAL)
                    .expect("patchy_fog translates");
                material.textures = material
                    .texture_names()
                    .iter()
                    .map(|name| match explicit_sampler_name(name) {
                        "tex_scene_depth" => MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp()),
                        other => missing_texture(other),
                    })
                    .collect();
                let globals = PatchyFogGlobals {
                    fog_bitmap: Some("white".into()),
                    texture_repeat_rate: 1.0,
                    distance_between_sheets: 10.0,
                    depth_fade_factor: 0.25,
                    transparent_sort_distance: 30.0,
                    sort_layer: SortLayer::NORMAL,
                };
                let weighted = PatchyFogWeighted { density: 1.0, full_intensity_height: 1000.0, half_intensity_height: 1000.0, ..PatchyFogWeighted::default() };
                let mut fog_state = PatchyFogState::default();
                fog_state.advance(&view, [0.0; 3], globals.distance_between_sheets, 0.0);
                assert!(fog_state.distance_to_first_sheet > 9.0, "every sheet behind the box's face at 5");
                let mut constants = patchy_fog_constants(&view, &globals, &weighted, &fog_state);
                constants.retain(|(name, _)| name != "window_pixel_bounds");
                constants.push(("window_pixel_bounds".into(), bounds.to_vec()));
                // Red in-scatter, extinction saturating where the sheets count.
                for (name, value) in [
                    ("atmosphere_constant_0", [0.0, 0.0, 1.0, 0.0]),
                    ("atmosphere_constant_1", [1.0, 0.0, 0.0, 0.0]),
                    ("atmosphere_constant_2", [0.0, 0.0, 0.0, 1.0]),
                    ("atmosphere_constant_3", [10.0, 10.0, 10.0, 0.0]),
                    ("atmosphere_constant_5", [1.0, 1.0, 1.0, 0.0]),
                    ("atmosphere_constant_extra", [0.0; 4]),
                    ("g_exposure", [1.0; 4]),
                ] {
                    constants.push((name.into(), value.to_vec()));
                }
                let borrowed: Vec<(&str, &[f32])> = constants.iter().map(|(n, v)| (n.as_str(), v.as_slice())).collect();
                material.set_values(&borrowed);
                scene.materials.push(MaterialEntry { passes: Arc::new(material) });
                let mut quad = patchy_fog_quad(&view, 30.0);
                quad.parts[0].material = MaterialId(2);
                scene.meshes.push(MeshEntry { desc: quad });
                scene.instances.push(placed(2, [0.0; 3], PATCHY_FOG.union(DrawableTags::SKY)));
            }
            let lit = StageDesc {
                name: "opaque world",
                kind: StageKind::Draw,
                targets: targets.set(&targets.lit),
                select: Select { tags: DrawableTags::STRUCTURE, pass: PassFilter::All },
                entry: plain::MATERIAL,
                ..StageDesc::default()
            };
            let stages = vec![clear_stage(vec![TargetRef::Hdr]), lit, transparents_stage(&targets, TRANSPARENT_ENTRY).stage, encode_stage()];
            let desc = FrameDesc { stages, ..FrameDesc::default() };
            let (picture, stats) = draw(&gpu, &mut caches, &scene, &desc, &out);
            assert!(stats.errors.is_empty(), "{:?}", stats.errors);
            picture
        };
        let clear = run(None);
        let [w, h] = super::gpu_test::SIZE.map(|n| n as usize);
        let at = |p: &[u8], i: usize| [p[i * 4], p[i * 4 + 1], p[i * 4 + 2]];
        let green = |c: [u8; 3]| c[1] > 150 && c[0] < 100 && c[2] < 100;
        let box_pixels: Vec<usize> = (0..w * h).filter(|&i| green(at(&clear, i))).collect();
        let mirrored: Vec<usize> =
            box_pixels.iter().map(|&i| (h - 1 - i / w) * w + i % w).filter(|&m| !green(at(&clear, m))).collect();
        assert!(box_pixels.len() > 500 && mirrored.len() * 10 >= box_pixels.len() * 9, "the box sits in one half: {} {}", box_pixels.len(), mirrored.len());
        let red = |p: &[u8], set: &[usize]| set.iter().filter(|&&i| at(p, i)[0] > 150).count();
        let ours = run(Some(PATCHY_FOG_WINDOW_BOUNDS));
        let engine = run(Some([0.5, 0.5, 0.5, -0.5]));
        let (ours_box, ours_wall) = (red(&ours, &box_pixels), red(&ours, &mirrored));
        let (engine_box, engine_wall) = (red(&engine, &box_pixels), red(&engine, &mirrored));
        println!(
            "box {} px, its mirror {} px; red over the box / mirror: ours {ours_box} / {ours_wall}, D3D bounds {engine_box} / {engine_wall}",
            box_pixels.len(),
            mirrored.len()
        );
        assert!(ours_box * 100 <= box_pixels.len(), "the box in front of every sheet stays clear");
        assert!(ours_wall * 10 >= mirrored.len() * 9, "the wall behind the sheets is fogged");
        assert!(engine_box * 10 >= box_pixels.len() * 9 && engine_wall * 100 <= mirrored.len(), "the control reads the mirrored row's depth");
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
        let constants = patchy_fog_constants(&v, &globals, &weighted, &state);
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

    /// The user's report (the fog "moves wildly when the camera moves"
    /// while it only turns): the noise a sheet shows at a fixed world point
    /// stays put when the camera turns in place. Per sheet, the world
    /// point's noise coordinate after a turn (yaw, pitch, both) is compared
    /// with before; the slip is that change over the change a fog riding on
    /// the screen makes (the shader's `tex_coord_transform` and
    /// `texcoord_basis` at the quad texcoord = the point's NDC). The game
    /// scrolls the whole turn by `half fov` per screen half-width where the
    /// point moves `tan(turn) / tan(half fov)` half-widths: a slip of about
    /// `1 − hf / tan hf` (0.13 at the game's 70°), not 0. The control: a
    /// frame that does not see the turn (the state's last view the new one,
    /// as every frame was before the preview took the turn) rides on the
    /// screen: its slip is 1, and the turn moves the point on the screen.
    #[test]
    fn turning_in_place_keeps_the_patchy_fog_on_the_world() {
        let globals = PatchyFogGlobals {
            fog_bitmap: Some("fog".into()),
            texture_repeat_rate: 3.0,
            distance_between_sheets: 20.0,
            depth_fade_factor: 0.1,
            transparent_sort_distance: 30.0,
            sort_layer: SortLayer::NORMAL,
        };
        let weighted = PatchyFogWeighted { reference_datum_plane: 0.0, density: 1.0, full_intensity_height: 0.0, half_intensity_height: 10.0, wind_direction: [0.0; 3] };
        let camera = |yaw: f32, pitch: f32| FlyingCamera { position: RealPoint3d { x: -8.8, y: 18.2, z: 8.4 }, yaw, pitch, fov_y: 1.0, speed: 1.0 }.view([1476, 946]);
        let uv = |c: &[(String, Vec<f32>)], i: usize, ndc: [f32; 2]| -> [f32; 2] {
            let get = |name: &str| c.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()).unwrap();
            let (t, b) = (get(&format!("tex_coord_transform{i}")), get("texcoord_basis"));
            [t[0] + ndc[0] * t[2] * b[0] + ndc[1] * t[3] * b[2], t[1] + ndc[0] * t[2] * b[1] + ndc[1] * t[3] * b[3]]
        };
        let ndc = |view: &View, p: [f32; 3]| {
            let c = view.clip(p);
            [c[0] / c[3], c[1] / c[3]]
        };
        let (a, b) = ((0.4f32, -0.1f32), [(0.55f32, -0.1f32), (0.4, 0.05), (0.52, 0.02)]);
        for (yaw, pitch) in b {
            let (va, vb) = (camera(a.0, a.1), camera(yaw, pitch));
            // The world point at the turned view's centre, 60 units out.
            let point: [f32; 3] = std::array::from_fn(|k| vb.position[k] + 60.0 * vb.forward[k]);
            let mut state = PatchyFogState::default();
            state.advance(&va, [0.0; 3], 20.0, 0.0);
            state.advance(&va, [0.0; 3], 20.0, 0.0);
            let before = patchy_fog_constants(&va, &globals, &weighted, &state);
            let mut unseen = state.clone();
            state.advance(&vb, [0.0; 3], 20.0, 0.0);
            let after = patchy_fog_constants(&vb, &globals, &weighted, &state);
            // The control: the turned view's frame with the turn unseen.
            unseen.last = Some((vb.position, vb.forward, cross(normalize(cross(vb.forward, [0.0, 0.0, 1.0])), vb.forward)));
            unseen.advance(&vb, [0.0; 3], 20.0, 0.0);
            let locked = patchy_fog_constants(&vb, &globals, &weighted, &unseen);
            let distance = |p: [f32; 2], q: [f32; 2]| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt();
            for i in 0..8 {
                let was = uv(&before, i, ndc(&va, point));
                let riding = distance(uv(&locked, i, ndc(&vb, point)), was);
                let slip = distance(uv(&after, i, ndc(&vb, point)), was) / riding;
                println!("turn to ({yaw}, {pitch}) sheet {i}: slip {slip:.3} of the screen-locked change {riding:.4}");
                assert!(riding > 1e-3, "the control: the turn moves the point on the screen");
                assert!(slip < 0.25, "sheet {i}: the noise at the world point slipped {slip:.3} of a screen-locked fog's change");
            }
        }
    }
}

/// What B-8's GPU gates share: a windowless device, the scene targets, a
/// frame run to completion in a validation error scope, plain-layout boxes,
/// and a two-output plain material (a decal's second draw writes target 1).
#[cfg(test)]
pub(super) mod gpu_test {
    use std::sync::Arc;

    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
    use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use {blam_sim::camera::flying_camera::FlyingCamera, blam_sim::render::render_view::View};
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::rasterizer::ShaderId;
    use blam_render::rasterizer::read_back_rgba8;
    use blam_render::rasterizer::with_error_scope;
    use blam_sim::math::bounds::Aabb;
    use blam_sim::math::bounds::translation;
    use blam_render::render::render_visibility::cull;
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    use blam_render::render::render_instance::DrawableTags;
    use blam_render::render_methods::render_method_submit::EntryName;
    use blam_sim::visibility::visibility_collection::FadeRange;
    use blam_render::render::render_instance::Instance;
    use blam_render::render::render_instance::InstanceLighting;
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
    use blam_render::render::render_stages::ClearValues;
    use blam_render::render::render_stages::FrameDesc;
    use blam_render::render::render_stages::StageDesc;
    use blam_render::render::render_stages::TargetRef;
    use blam_render::render::render_stages::TargetSet;
    use blam_render::render::render::FrameStats;
    use blam_render::render::render::run_frame;
    use blam_render::render::render_plain as plain;
    use blam_render::render::render_plain::PLAIN_WGSL;
    use blam_render::render::render_plain::PlainColour;
    use blam_render::render::render_plain::PlainMaterial;
    use blam_render::render::render_plain::plain_frame;

    pub const SIZE: [u32; 2] = [256, 144];

    pub fn gpu() -> Option<Gpu> {
        match Gpu::windowless() {
            Ok(gpu) => Some(gpu),
            Err(error) => {
                println!("SKIPPED: no windowless adapter ({error})");
                None
            }
        }
    }

    pub fn setup(gpu: &Gpu) -> (SceneTargets, ResourceCaches) {
        (SceneTargets::new(gpu, SIZE), ResourceCaches::new(gpu, Budget::UNLIMITED))
    }

    /// Looking down +x from the origin.
    pub fn ahead() -> View {
        FlyingCamera { fov_y: 1.2, speed: 1.0, ..FlyingCamera::default() }.view(SIZE)
    }

    /// Run `frame` until every pipeline is built; the LDR picture and the
    /// frame's stats. A frame wgpu refuses fails the test.
    pub fn draw(gpu: &Gpu, caches: &mut ResourceCaches, scene: &Scene, frame: &FrameDesc, out: &SceneTargets) -> (Vec<u8>, FrameStats) {
        let view = ahead();
        let vis = cull(scene, &view, None);
        for _ in 0..100 {
            let stats = with_error_scope(gpu, || {
                let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                let stats = run_frame(gpu, frame, scene, &vis, caches, &view, &mut enc, out);
                gpu.queue.submit([enc.finish()]);
                stats
            })
            .unwrap_or_else(|error| panic!("wgpu refused the frame: {error}"));
            if stats.draws_waiting == 0 {
                gpu.wait_idle();
                assert_eq!(stats.pipelines_failed, 0, "{:?}", stats.errors);
                return (read_back_rgba8(gpu, &out.ldr), stats);
            }
            caches.pipelines.wait_idle();
        }
        panic!("pipelines never finished");
    }

    /// The plain frame's last stage: HDR to LDR, sRGB-encoded.
    pub fn encode_stage() -> StageDesc {
        plain_frame(PlainColour::Material, false).stages.pop().expect("the encode")
    }

    /// Clear `color` to black and the depth and stencil.
    pub fn clear_stage(color: Vec<TargetRef>) -> StageDesc {
        StageDesc {
            name: "clear",
            targets: TargetSet { color, depth: Some(TargetRef::Depth), inputs: Vec::new() },
            clear: Some(ClearValues { color: Some([0.0, 0.0, 0.0, 1.0]), depth: Some(0.0), stencil: Some(0) }),
            ..StageDesc::default()
        }
    }

    /// A box of half-side `size`, in the plain layout
    /// (zero normals: the plain shading is 1), texcoords from its corners.
    pub fn boxed(material: MaterialId, size: f32) -> MeshEntry {
        let mut bytes = Vec::new();
        let mut points = Vec::new();
        for i in 0..8u32 {
            let p = [if i & 1 == 0 { -size } else { size }, if i & 2 == 0 { -size } else { size }, if i & 4 == 0 { -size } else { size }];
            points.push(p);
            super::push_f32s(&mut bytes, &[p[0], p[1], p[2], 0.0, 0.0, 0.0, f32::from(u8::from(i & 2 != 0)), f32::from(u8::from(i & 4 != 0))]);
        }
        let faces: [[u32; 4]; 6] = [[0, 2, 6, 4], [1, 5, 7, 3], [0, 4, 5, 1], [2, 3, 7, 6], [0, 1, 3, 2], [4, 6, 7, 5]];
        // Both windings, so a culling state keeps one face of each pair.
        let indices: Vec<u32> = faces.iter().flat_map(|f| [f[0], f[1], f[2], f[0], f[2], f[3], f[2], f[1], f[0], f[3], f[2], f[0]]).collect();
        MeshEntry {
            desc: MeshDesc {
                layout: VertexLayout::plain(),
                vertices: Arc::from(bytes),
                indices: Arc::from(indices),
                parts: vec![MeshPart { index_start: 0, index_count: 72, material, kind: PartKind::Opaque, sort: None }],
                streams: Vec::new(),
                bounds: Aabb::from_points(points),
            },
        }
    }

    pub fn placed(mesh: u32, at: [f32; 3], tags: DrawableTags) -> Instance {
        Instance {
            mesh: MeshId(mesh),
            transform: translation(at),
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags,
            pick: PickId(mesh + 1),
        }
    }

    /// Pixels where channel `c` exceeds 150 and the other two stay under 100.
    pub fn dominant(picture: &[u8], c: usize) -> usize {
        picture.chunks(4).filter(|p| p[c] > 150 && (0..3).filter(|&k| k != c).all(|k| p[k] < 100)).count()
    }

    /// Pixels of `picture` at the indices `at` that are near white.
    pub fn white_at(picture: &[u8], at: &[usize]) -> usize {
        at.iter().filter(|&&i| picture[i * 4..i * 4 + 3].iter().all(|&c| c > 200)).count()
    }

    /// The plain shaders with a fragment entry writing the colour to two
    /// targets, both at the material's colour.
    const TWO_TARGETS: &str = "
@fragment
fn fs_two(i: VsOut) -> TwoOut {
    var out: TwoOut;
    out.a = vec4<f32>(draw.color.rgb * draw.eye.w, draw.color.a);
    out.b = out.a;
    return out;
}

struct TwoOut {
    @location(0) a: vec4<f32>,
    @location(1) b: vec4<f32>,
};
";

    fn two_stage(entry: &str) -> ShaderStage {
        ShaderStage { label: "b8 two targets", source: StageSource::Wgsl(Arc::from(format!("{PLAIN_WGSL}{TWO_TARGETS}"))), entry: entry.to_owned() }
    }

    /// A plain colour drawn into targets 0 and 1, for entry `answers`
    /// (registered through [`MaterialPasses::stage`]).
    pub struct TwoTargets {
        pub color: [f32; 4],
        pub answers: EntryName,
    }

    impl MaterialPasses for TwoTargets {
        fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
            (entry == self.answers).then(|| PassRef {
                vertex: two_stage("vs_main").id(),
                fragment: Some(two_stage("fs_two").id()),
                layout: VertexLayout::plain().id(),
                interface: None,
                state: plain::opaque_state(),
            })
        }

        fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
            PlainMaterial::new(self.color).textures(if entry == self.answers { plain::MATERIAL } else { entry })
        }

        fn uniforms(&self, _entry: EntryName) -> Vec<u8> {
            self.color.iter().flat_map(|c| c.to_le_bytes()).collect()
        }

        fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
            ["vs_main", "fs_two"].into_iter().map(two_stage).find(|stage| stage.id() == id)
        }
    }
}
