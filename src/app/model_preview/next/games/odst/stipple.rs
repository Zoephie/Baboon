//! ODST's instance fade: the `stipple` pre-pass and the stencil modes
//! around it (1-odst-level.md section 4.2, read in ODST's
//! `atlas_tag_test.exe`).
//!
//! Per faded instance part (`render_instance_mesh_part`, `0x1409403D0`):
//! if `alpha_byte != 255` and the fade pass is on (from the start of the
//! view to the end of static lighting, `rasterizer_stipple_set_fade_pass_enabled`
//! `0x140999F10`), colour writes off, `stipple_threshold = (alpha >> 3) /
//! 255`, stencil mode 21, draw entry 18 `stipple`; then the real pass in
//! mode 22 with the part's flags as value. An unfaded part draws in mode
//! 23. So a faded pixel is kept where `dither_pattern2[x & 7, y & 7].r <=
//! threshold` (the dither is `rasterizer_globals` default bitmap 9, bound at
//! slot 19 by `rasterizer_stipple_initialize` `0x140999F70`).
//!
//! Halo 3 MCC differs (Ares `rasterizer/rasterizer_stipple.cpp`): six
//! full-screen passes write an 8×8 dither into stencil bits 0–5 once per
//! frame, and each part tests `stencil_mode_object_rendering` with
//! `flags + (alpha >> 3)`. ODST's binary replaced that with the pre-pass.
//!
//! The renderer draws a stage's parts in batches, not part by part, so the
//! level frame here draws the pre-pass of every faded instance, then their
//! real passes ([`insert_stipple_stages`]): exact while faded instances do
//! not overlap on screen (an overlap lets one's pre-pass open the other's
//! holes) [inferred: the engine interleaves per part; faded instances are
//! the few in the 30–36 pixel band].

use std::collections::HashMap;
use std::sync::Arc;

use super::shaders::OdstShaders;
use blam_tags::render_method::RenderMethodDefinition;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::games::halo3::level_frame::{
    ALBEDO, BlockValue, BitmapSource, Halo3LevelState, STATIC_LIGHTING, constant_texture, halo3_global, node_rows, write_block,
};
use crate::app::model_preview::next::games::halo3::shaders::Halo3Vertex;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::StencilKey;
use blam_render::rasterizer::VertexLayoutId;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render::render_visibility::instance_sphere;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::StageDesc;
use blam_render::render::StageView;
use blam_render::render::TargetSet;
use blam_shade::hlsl::emit::Stage;
use blam_shade::interface::{TextureKind as InterfaceTextureKind, UniformMember, ValueType, WgpuInterface};
use crate::core::source::TagSource;

/// The pre-pass entry the ODST frame's stipple stages ask for.
pub const STIPPLE: EntryName = EntryName("odst_stipple");
/// A faded instance's albedo (mode 22), drawn after its pre-pass.
pub const ALBEDO_FADED: EntryName = EntryName("odst_albedo_faded");
/// A faded instance's static lighting (mode 22), after its second pre-pass.
pub const STATIC_LIGHTING_FADED: EntryName = EntryName("odst_static_lighting_faded");

/// The stencil modes the fade and VISR use, decoded from ODST's
/// `c_rasterizer::set_stencil_mode` (`0x14090E330`) and
/// `set_stencil_mode_with_value` (`0x14090E600`), 1-odst section 4.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OdstStencilMode {
    /// 21: always, replace, read 0x00, write 0x01 (reference 1).
    StipplePrePass,
    /// 22 `_stencil_mode_object_rendering_stipple`: not equal, replace,
    /// read 0x01, write 0xE1 (reference: the part's flags).
    ObjectStipple,
    /// 23 `_stencil_mode_object_rendering_no_stipple`: always, replace,
    /// read 0x00, write 0xE0.
    ObjectNoStipple,
    /// 17 `_stencil_mode_object_rendering`: always, replace, 0xFF / 0xFF
    /// (VISR's object classes).
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    ObjectRendering,
    /// 10, decals: not equal, keep, read 0x20, write 0x00 (reference 0x20).
    #[allow(dead_code)]
    Decals,
}

/// `mode` as a pipeline's stencil state. The table gives the compare, the
/// pass operation and the masks; fail and depth-fail keep [inferred: the
/// decode lists no other operation].
pub fn stencil_mode(mode: OdstStencilMode) -> StencilKey {
    use wgpu::{CompareFunction as C, StencilOperation as O};
    let (compare, pass, read, write) = match mode {
        OdstStencilMode::StipplePrePass => (C::Always, O::Replace, 0x00, 0x01),
        OdstStencilMode::ObjectStipple => (C::NotEqual, O::Replace, 0x01, 0xE1),
        OdstStencilMode::ObjectNoStipple => (C::Always, O::Replace, 0x00, 0xE0),
        OdstStencilMode::ObjectRendering => (C::Always, O::Replace, 0xFF, 0xFF),
        OdstStencilMode::Decals => (C::NotEqual, O::Keep, 0x20, 0x00),
    };
    let face = wgpu::StencilFaceState { compare, fail_op: O::Keep, depth_fail_op: O::Keep, pass_op: pass };
    StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: read, write_mask: write })
}

/// The reference the pre-pass stage sets (mode 21 writes 1).
pub const STIPPLE_REFERENCE: u32 = 1;

/// `alpha_byte = alpha × 255` (`compute_instance_alpha`, Ares
/// `visibility_collection_structure.cpp:228`, `value_cast<unsigned char>`).
pub fn fade_byte(alpha: f32) -> u8 {
    (alpha.clamp(0.0, 1.0) * 255.0) as u8
}

/// Whether a part of fade byte `byte` takes the pre-pass (`alpha != 255`).
pub fn is_faded(byte: u8) -> bool {
    byte != 255
}

/// `stipple_threshold = (alpha >> 3) / 255`.
pub fn stipple_threshold(byte: u8) -> f32 {
    f32::from(byte >> 3) / 255.0
}

/// `stipple_test`: the pixel survives where the dither texel is at most
/// the threshold (`clip(stipple_threshold - stipple)`).
#[cfg(test)]
pub fn stipple_keeps(dither: f32, threshold: f32) -> bool {
    threshold - dither >= 0.0
}

/// The fade of a draw's instance as the visibility pass computed it:
/// the instance's own rule from the draw's view.
pub fn draw_alpha(draw: &DrawContext<'_>) -> f32 {
    let Some(instance) = draw.scene.instances.get(draw.instance as usize) else { return 1.0 };
    instance_sphere(draw.scene, draw.instance).map_or(1.0, |sphere| instance.fade.alpha(draw.view, &sphere))
}

/// The dither bitmap: `rasterizer_globals` `default bitmaps[9]`
/// (`dither_pattern2` in the kit).
pub fn dither_bitmap_path(root: blam_tags::TagStruct<'_>) -> Option<String> {
    let block = root.field("default bitmaps")?.as_block()?;
    block.element(9)?.read_tag_ref_path("default bitmaps")
}

/// The dither as the pre-pass binds it (read with `Load`, so the sampler
/// is never used).
pub fn dither_texture(source: &TagSource, path: &str) -> MaterialTexture {
    BitmapSource { source: source.clone(), path: path.to_owned(), image: 0, kind: InterfaceTextureKind::D2 }.texture(SamplerState::point_clamp())
}

/// One vertex type's pre-pass, its stages as the shader cache keeps them.
#[derive(Clone)]
pub struct OdstStipplePass {
    pub pass: PassRef,
    pub stages: Vec<ShaderStage>,
}

/// The pre-pass of `definition` with `options` on each of `vertices`, laid
/// out as `layout` (the level vertices the material draws), its stages
/// registered under the cache's ids.
pub fn stipple_passes(
    shaders: &mut OdstShaders,
    definition: &RenderMethodDefinition,
    options: &[usize],
    vertices: &[VertexKind],
    layout: VertexLayoutId,
) -> Result<HashMap<VertexKind, OdstStipplePass>, String> {
    let mut out = HashMap::new();
    for &vertex in vertices {
        let made = shaders.stipple_pass(definition, options, Halo3Vertex::from(vertex))?;
        let mut stages = Vec::new();
        let mut register = |id: ShaderId| -> Result<ShaderId, String> {
            let stage = shaders.stage(id).ok_or("a stipple pass naming a stage not kept")?;
            let cached = ShaderStage {
                label: "odst stipple",
                source: StageSource::Glsl { source: stage.source.clone(), fragment: stage.stage == Stage::Pixel },
                entry: "main".to_owned(),
            };
            let id = cached.id();
            stages.push(cached);
            Ok(id)
        };
        let vertex_id = register(made.vertex)?;
        let fragment = made.fragment.map(&mut register).transpose()?;
        out.insert(vertex, OdstStipplePass { pass: PassRef { vertex: vertex_id, fragment, layout, ..made }, stages });
    }
    Ok(out)
}

/// `(columns, components a column)` of a std140 member.
fn shape(ty: ValueType) -> (usize, usize) {
    match ty {
        ValueType::Float | ValueType::Int | ValueType::UInt => (1, 1),
        ValueType::Vec2 | ValueType::IVec2 | ValueType::UVec2 => (1, 2),
        ValueType::Vec3 | ValueType::IVec3 | ValueType::UVec3 => (1, 3),
        ValueType::Vec4 | ValueType::IVec4 | ValueType::UVec4 => (1, 4),
        ValueType::Mat3 => (3, 3),
        ValueType::Mat4 => (4, 4),
        ValueType::Mat4x3 => (4, 3),
    }
}

/// The bytes a member spans in std140.
fn span(member: &UniformMember) -> usize {
    let (columns, components) = shape(member.ty);
    let element = (columns - 1) * 16 + components * 4;
    member.stride as usize * (member.count.max(1) as usize - 1) + element
}

/// Copy into `to` (laid out by `to_interface`) every member `from` (laid
/// out by `from_interface`) holds under the same name and shape: one
/// material's values carried from its albedo pass's block into another of
/// its passes.
pub fn relay_block(to: &mut [u8], to_interface: &WgpuInterface, from: &[u8], from_interface: &WgpuInterface) -> usize {
    let (Some(to_block), Some(from_block)) = (&to_interface.block, &from_interface.block) else { return 0 };
    let mut copied = 0;
    for member in &to_block.members {
        let Some(source) = from_block
            .members
            .iter()
            .find(|m| m.name == member.name && m.ty == member.ty && m.count == member.count && m.stride == member.stride)
        else {
            continue;
        };
        let n = span(member);
        let (at, src) = (member.offset as usize, source.offset as usize);
        if let (Some(slot), Some(bytes)) = (to.get_mut(at..at + n), from.get(src..src + n)) {
            slot.copy_from_slice(bytes);
            copied += 1;
        }
    }
    copied
}

/// An ODST structure material: the Halo 3 level material it wraps, with
/// the fade's stencil modes on its albedo and static lighting passes and
/// the `stipple` pre-pass beside them.
///
/// - [`STIPPLE`]: the pre-pass, its block the inner albedo block's values
///   by name plus `stipple_threshold` from the draw's fade, its textures
///   the inner albedo's by name plus the dither at `stipple_texture`.
/// - [`ALBEDO`] / [`STATIC_LIGHTING`]: the inner passes in mode 23.
/// - [`ALBEDO_FADED`] / [`STATIC_LIGHTING_FADED`]: the same passes in mode 22.
/// - everything else (transparents, the debug colourings): the inner's.
pub struct OdstEntries {
    pub inner: Arc<dyn MaterialPasses>,
    stipple: HashMap<VertexKind, OdstStipplePass>,
    dither: MaterialTexture,
    state: Arc<Halo3LevelState>,
}

impl OdstEntries {
    pub fn new(inner: Arc<dyn MaterialPasses>, stipple: HashMap<VertexKind, OdstStipplePass>, dither: MaterialTexture, state: Arc<Halo3LevelState>) -> Self {
        Self { inner, stipple, dither, state }
    }

    /// The inner entry a wrapped entry draws.
    fn base(entry: EntryName) -> EntryName {
        match entry {
            ALBEDO_FADED | STIPPLE => ALBEDO,
            STATIC_LIGHTING_FADED => STATIC_LIGHTING,
            other => other,
        }
    }

    /// The vertex type of one of the pre-passes.
    fn stipple_vertex(&self, pass: &PassRef) -> Option<VertexKind> {
        self.stipple.iter().find(|(_, p)| p.pass.vertex == pass.vertex && p.pass.fragment == pass.fragment).map(|(v, _)| *v)
    }

    fn with_stencil(pass: PassRef, mode: OdstStencilMode) -> PassRef {
        let mut state = pass.state;
        state.stencil = stencil_mode(mode);
        PassRef { state, ..pass }
    }
}

impl MaterialPasses for OdstEntries {
    fn lod_biases(&self) -> Vec<(String, blam_sim::bitmaps::bitmap_images::LodBias)> {
        self.inner.lod_biases()
    }


    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        match entry {
            // Only a part the albedo pass draws (opaque) takes the pre-pass.
            STIPPLE => self.inner.pass(ALBEDO, vertex).and(self.stipple.get(&vertex).map(|p| p.pass.clone())),
            ALBEDO | STATIC_LIGHTING => self.inner.pass(entry, vertex).map(|p| Self::with_stencil(p, OdstStencilMode::ObjectNoStipple)),
            ALBEDO_FADED | STATIC_LIGHTING_FADED => {
                self.inner.pass(Self::base(entry), vertex).map(|p| Self::with_stencil(p, OdstStencilMode::ObjectStipple))
            }
            other => self.inner.pass(other, vertex),
        }
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.inner.textures(Self::base(entry))
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        if entry == STIPPLE { Vec::new() } else { self.inner.uniforms(Self::base(entry)) }
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        // The pre-pass's threshold is the instance's own.
        entry != STIPPLE && self.inner.merges_instances(Self::base(entry))
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        if entry != STIPPLE {
            return self.inner.draw_block(Self::base(entry), draw);
        }
        let interface = draw.pass.interface.as_deref()?;
        let threshold = stipple_threshold(fade_byte(draw_alpha(draw)));
        let globals = self.state.view();
        let mut bytes = write_block(interface, |name| match name {
            "stipple_threshold" => Some(BlockValue::vec4([threshold, 0.0, 0.0, 0.0])),
            "Nodes" => Some(BlockValue::Floats(node_rows(&draw.scene.placed(draw.instance).unwrap_or(IDENTITY_TRANSFORM)).to_vec())),
            _ => halo3_global(name, draw.view, &globals),
        });
        // The method's own values (the alpha test's map transform and
        // threshold), as its albedo pass holds them for this draw.
        if let Some(inner_pass) = self.stipple_vertex(draw.pass).and_then(|v| self.inner.pass(ALBEDO, v))
            && let Some(inner_interface) = inner_pass.interface.clone()
            && let Some(inner_block) = self.inner.draw_block(ALBEDO, &DrawContext { pass: &inner_pass, ..*draw })
        {
            relay_block(&mut bytes, interface, &inner_block, &inner_interface);
        }
        Some(bytes)
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if entry != STIPPLE {
            return self.inner.draw_textures(Self::base(entry), draw);
        }
        let Some(interface) = draw.pass.interface.as_deref() else { return Vec::new() };
        let inner_pass = self.stipple_vertex(draw.pass).and_then(|v| self.inner.pass(ALBEDO, v));
        let inner_textures = inner_pass.as_ref().map(|p| self.inner.draw_textures(ALBEDO, &DrawContext { pass: p, ..*draw })).unwrap_or_default();
        let inner_names: Vec<&str> =
            inner_pass.as_ref().and_then(|p| p.interface.as_deref()).map(|i| i.textures.iter().map(|t| t.name.as_str()).collect()).unwrap_or_default();
        interface
            .textures
            .iter()
            .map(|texture| {
                if texture.name.trim_start_matches("GlobalTexture_") == "stipple_texture" {
                    return self.dither.clone();
                }
                inner_names
                    .iter()
                    .position(|name| *name == texture.name)
                    .and_then(|i| inner_textures.get(i).cloned())
                    .unwrap_or_else(|| constant_texture(texture.kind, [255; 4]))
            })
            .collect()
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry == STIPPLE { Vec::new() } else { self.inner.draw_uniforms(Self::base(entry), draw) }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stipple.values().flat_map(|p| p.stages.iter()).find(|s| s.id() == id).cloned().or_else(|| self.inner.stage(id))
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        self.inner.blend_constant(Self::base(entry))
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }

    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset()
    }
}

/// A frame's visible set split by the fade rule: instances whose fade byte
/// is 255 (and every object) draw whole; the rest take the pre-pass.
#[derive(Debug, Clone, Default)]
pub struct StippleSets {
    pub whole: VisibleSet,
    pub faded: VisibleSet,
}

impl StippleSets {
    pub fn split(visible: &VisibleSet) -> Self {
        let (faded, whole): (Vec<_>, Vec<_>) = visible.instances.iter().copied().partition(|(_, alpha)| is_faded(fade_byte(*alpha)));
        Self {
            whole: VisibleSet { instances: whole, objects: visible.objects.clone() },
            faded: VisibleSet { instances: faded, objects: Vec::new() },
        }
    }
}

/// The halo3 frame's stage names the fade wraps.
const ALBEDO_STAGE: &str = "halo3 albedo";
const STATIC_LIGHTING_STAGE: &str = "halo3 static lighting";

/// The fade put into `frame` (a Halo 3 level frame) for `view`: the albedo
/// and static lighting stages draw `sets.whole`; each is preceded by a
/// pre-pass stage over `sets.faded` ([`STIPPLE`], depth only, reference 1)
/// and followed by the faded instances' own pass ([`ALBEDO_FADED`],
/// [`STATIC_LIGHTING_FADED`]). With nothing faded the frame is unchanged.
/// Returns how many stages were added.
pub fn insert_stipple_stages(frame: &mut FrameDesc, view: &View, sets: &StippleSets) -> usize {
    if sets.faded.instances.is_empty() {
        return 0;
    }
    let own = |visible: &VisibleSet| Some(Arc::new(StageView { view: *view, visible: Some(visible.clone()), viewport: None }));
    let mut added = 0;
    for (name, faded_entry, pre_name, faded_name) in [
        (ALBEDO_STAGE, ALBEDO_FADED, "odst stipple (albedo)", "odst albedo (faded)"),
        (STATIC_LIGHTING_STAGE, STATIC_LIGHTING_FADED, "odst stipple (static lighting)", "odst static lighting (faded)"),
    ] {
        let Some(at) = frame.stages.iter().position(|s| s.name == name) else { continue };
        let main = frame.stages[at].clone();
        frame.stages[at].view = own(&sets.whole);
        let faded_select = blam_render::render::Select { tags: DrawableTags::INSTANCE, ..main.select };
        let pre = StageDesc {
            name: pre_name,
            targets: TargetSet { color: Vec::new(), depth: main.targets.depth, inputs: Vec::new() },
            clear: None,
            select: faded_select,
            entry: STIPPLE,
            order: DrawOrder::StateSorted,
            state_override: None,
            stencil_reference: STIPPLE_REFERENCE,
            view: own(&sets.faded),
            ..main.clone()
        };
        let faded = StageDesc {
            name: faded_name,
            clear: None,
            select: faded_select,
            entry: faded_entry,
            order: DrawOrder::StateSorted,
            stencil_reference: 0,
            view: own(&sets.faded),
            ..main
        };
        frame.stages.insert(at + 1, faded);
        frame.stages.insert(at, pre);
        added += 2;
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::render::render_view::{DepthConvention, look_along, reversed_infinite_projection};
    use blam_render::render::PassFilter;
    use blam_render::render::Select;
    use blam_render::render::StageKind;

    /// The modes as the decode reads them; 22 passes where the pre-pass
    /// wrote bit 0 (reference 0 ≠ stencil & 1), 23 tests nothing.
    #[test]
    fn stencil_modes_follow_the_decode() {
        let s = stencil_mode(OdstStencilMode::StipplePrePass).state();
        assert_eq!((s.front.compare, s.front.pass_op, s.read_mask, s.write_mask), (wgpu::CompareFunction::Always, wgpu::StencilOperation::Replace, 0, 1));
        let s = stencil_mode(OdstStencilMode::ObjectStipple).state();
        assert_eq!((s.front.compare, s.read_mask, s.write_mask), (wgpu::CompareFunction::NotEqual, 0x01, 0xE1));
        assert_eq!(s.back, s.front, "both faces alike");
        let s = stencil_mode(OdstStencilMode::ObjectNoStipple).state();
        assert_eq!((s.front.compare, s.read_mask, s.write_mask), (wgpu::CompareFunction::Always, 0x00, 0xE0));
        let s = stencil_mode(OdstStencilMode::Decals).state();
        assert_eq!((s.front.compare, s.front.pass_op, s.read_mask, s.write_mask), (wgpu::CompareFunction::NotEqual, wgpu::StencilOperation::Keep, 0x20, 0));
        // Mode 22's test, by hand: reference 0 against stencil bit 0.
        let reference = 0u32;
        let passes = |stencil: u32| (reference & 0x01) != (stencil & 0x01);
        assert!(passes(1) && !passes(0) && passes(0x21));
        assert_ne!(stencil_mode(OdstStencilMode::ObjectStipple), stencil_mode(OdstStencilMode::ObjectNoStipple));
    }

    /// `(alpha >> 3) / 255`: whole parts take no pre-pass; a half-faded
    /// part keeps the dither texels at most 15/255; the control: a part one
    /// step from whole is faded (`!= 255`, not `< 128`).
    #[test]
    fn the_threshold_follows_the_fade_byte() {
        assert_eq!(fade_byte(1.0), 255);
        assert!(!is_faded(fade_byte(1.0)));
        assert!(is_faded(fade_byte(0.999)), "254 takes the pre-pass");
        assert_eq!(fade_byte(0.5), 127);
        assert_eq!(stipple_threshold(127), 15.0 / 255.0);
        assert_eq!(stipple_threshold(255), 31.0 / 255.0);
        assert_eq!(stipple_threshold(7), 0.0);
        assert!(stipple_keeps(15.0 / 255.0, stipple_threshold(127)));
        assert!(!stipple_keeps(16.0 / 255.0, stipple_threshold(127)));
        // A dither of 0..63/255 over an 8×8 tile (any permutation): half
        // faded keeps 16 of 64 texels with values 0..15.
        let kept = (0..64).filter(|v| stipple_keeps(*v as f32 / 255.0, stipple_threshold(127))).count();
        assert_eq!(kept, 16);
    }

    fn member(name: &str, ty: ValueType, offset: u32, stride: u32, count: u32) -> UniformMember {
        UniformMember { name: name.to_owned(), ty, offset, stride, count }
    }

    fn interface(members: Vec<UniformMember>, size: u32) -> WgpuInterface {
        WgpuInterface {
            block: Some(blam_shade::interface::UniformBlock { size, members }),
            textures: Vec::new(),
            samplers: Vec::new(),
            buffers: Vec::new(),
            attributes: Vec::new(),
            varyings: Vec::new(),
        }
    }

    /// Values move by name between layouts; a member of another shape or
    /// name is left alone (the control).
    #[test]
    fn a_block_is_relayed_by_name_and_shape() {
        let from_interface = interface(
            vec![member("alpha_test_map_xform", ValueType::Vec4, 0, 16, 1), member("Nodes", ValueType::Vec4, 16, 16, 3), member("other", ValueType::Float, 64, 4, 1)],
            80,
        );
        let to_interface = interface(
            vec![
                member("stipple_threshold", ValueType::Float, 0, 4, 1),
                member("Nodes", ValueType::Vec4, 16, 16, 3),
                member("alpha_test_map_xform", ValueType::Vec4, 64, 16, 1),
                member("other", ValueType::Vec2, 80, 8, 1),
            ],
            96,
        );
        let from: Vec<u8> = (0..80u8).collect();
        let mut to = vec![0u8; 96];
        assert_eq!(relay_block(&mut to, &to_interface, &from, &from_interface), 2);
        assert_eq!(&to[64..80], &from[0..16], "the map transform moved");
        assert_eq!(&to[16..64], &from[16..64], "the nodes moved");
        assert_eq!(&to[0..4], &[0; 4], "nothing named stipple_threshold in the albedo block");
        assert_eq!(&to[80..88], &[0; 8], "another shape is not copied");
    }

    fn view() -> View {
        let position = [0.0, 0.0, 0.0];
        let forward = [1.0, 0.0, 0.0];
        View {
            position,
            view: look_along(position, forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.0, 1.0, 0.01),
            size: [64, 64],
            forward,
            depth: DepthConvention::Direct,
        }
    }

    fn stage(name: &'static str) -> StageDesc {
        StageDesc {
            name,
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![blam_render::render::TargetRef::Hdr], depth: Some(blam_render::render::TargetRef::Depth), inputs: Vec::new() },
            select: Select { tags: DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE), pass: PassFilter::Opaque },
            entry: ALBEDO,
            ..StageDesc::default()
        }
    }

    /// The split keeps byte-255 instances and every object whole; the
    /// frame gains a pre-pass before and a faded pass after each of the two
    /// stages, each drawing its own set; with nothing faded it is unchanged
    /// (the control).
    #[test]
    fn faded_instances_get_their_own_stages() {
        let visible = VisibleSet { instances: vec![(0, 1.0), (1, 0.5), (2, 0.9999)], objects: vec![7] };
        let sets = StippleSets::split(&visible);
        assert_eq!(sets.whole.instances, vec![(0, 1.0)]);
        assert_eq!(sets.faded.instances.iter().map(|i| i.0).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(sets.whole.objects, vec![7]);
        let mut frame = FrameDesc { stages: vec![stage("halo3 clear"), stage(ALBEDO_STAGE), stage(STATIC_LIGHTING_STAGE), stage("halo3 transparents")], ..FrameDesc::default() };
        let unchanged = frame.clone();
        assert_eq!(insert_stipple_stages(&mut frame.clone(), &view(), &StippleSets::split(&VisibleSet { instances: vec![(0, 1.0)], objects: vec![] })), 0);
        assert_eq!(insert_stipple_stages(&mut frame, &view(), &sets), 4);
        let names: Vec<_> = frame.stages.iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            vec![
                "halo3 clear",
                "odst stipple (albedo)",
                ALBEDO_STAGE,
                "odst albedo (faded)",
                "odst stipple (static lighting)",
                STATIC_LIGHTING_STAGE,
                "odst static lighting (faded)",
                "halo3 transparents"
            ]
        );
        let pre = &frame.stages[1];
        assert_eq!((pre.entry, pre.stencil_reference), (STIPPLE, STIPPLE_REFERENCE));
        assert!(pre.targets.color.is_empty(), "the pre-pass writes no colour target");
        assert_eq!(pre.view.as_ref().unwrap().visible.as_ref().unwrap().instances.len(), 2);
        assert_eq!(frame.stages[2].view.as_ref().unwrap().visible.as_ref().unwrap().instances, vec![(0, 1.0)]);
        assert_eq!(frame.stages[3].entry, ALBEDO_FADED);
        assert_eq!(frame.stages[6].entry, STATIC_LIGHTING_FADED);
        assert!(unchanged.stages[1].view.is_none());
    }
}
