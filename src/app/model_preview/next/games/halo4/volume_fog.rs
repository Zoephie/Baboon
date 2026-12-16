//! Halo 4's volume fog on the wgpu renderer (G-H4e; 1-h4 §5.5): the
//! instanced geometry whose `material_shader` carries `is_volume_fog` (flag
//! bit 4; the kit's `explicit_shaders\effects\volume_fog`), drawn into the
//! volume fog surface in stage 10, blurred, and applied as a queued
//! transparent.
//!
//! Read in MCC (`halo4_tag_test`), the 360 (`midnight_tag_debug`) agreeing
//! except where named:
//!
//! - **Queue** (`c_structure_renderer::render_instance_part` M `0x14088D060`):
//!   a part whose shader has flag 4 is queued with flags 4, | 2 when the
//!   camera is inside: its distance to the instance's world sphere centre is
//!   at most radius + near (camera +92) and its distance to the instance's
//!   world box at most the near (`sub_1400B3630`, the point-to-box test). The
//!   nearest distance `max(0, d − r)` over the queued parts is kept.
//! - **Stage 10** (`c_player_view::RenderFogVolumes` M `0x1408B5310`, X
//!   `0x82968480`): only when the default atmosphere's volume fog intensity
//!   (+348) is not 0 and a part was queued. Surface 57 (`volume_fog`,
//!   R16G16_FLOAT, full size) cleared to 0; `vs_projectionScaleOffset` =
//!   `(1/(f−n), −n/(f−n), 1/n, −(f−n)/(fn))` (reversed depth: `1/f`,
//!   `(f−n)/(fn)`), so `1 / (z + d·w)` is the linear depth; the queued parts
//!   drawn (`sub_1408F18B0(6, ..)`); then `copy(39 downsample_4x4_block,
//!   57 → 58)` (the 360 copies with 29 `downsample_2x2`) and
//!   `gaussian_blur_fixed(58, 59, 1, 1)` (11 across, 34 down, ×1).
//! - **Each part** (`sub_14088E400`): `ps_material_generic_parameters[0]` =
//!   `(max(0, d − r), d, d − r)`; when inside, pass 14 (entry 28
//!   `volume_fog_stencil`: stencil mode 0x24, no cull, z off, no colour);
//!   pass 15 (entry 29 `volume_fog_depth`: mode 0x25, no cull, z tested
//!   read-only, RGB written, the material's blend: the bake makes every
//!   volume-fog material additive); then `depth_overlap_fix`: mode 0x26, z
//!   off, R written, explicit 25 entry 13 (`shadow_generate`:
//!   `correct_fog_depth`, the scene depth's linear distance) over the
//!   screen, still additive (`sub_1408BD080` sets no blend).
//! - **Stencil** (`c_rasterizer_states::set_stencil_mode` M `0x140857E90`):
//!   0x24 and 0x25 = always, pass → invert, reference / read / write 0x40;
//!   0x26 = equal, pass → zero, all 0x40. So bit 6 ends set where an odd
//!   number of the part's faces lie behind the scene (pass 14 counts every
//!   face, pass 15 those in front): there the far side is hidden, and the
//!   fix adds the scene's distance in its place.
//! - **Apply** (`sub_1408B9020` M, X `render_volume_fog` `0x83AF4768`,
//!   queued at the nearest distance): explicit 25 entry 0 (`_default`),
//!   `ps_material_object_parameters[0]` = (the blended volume fog colour,
//!   **intensity × 32**; the 360 does not scale), surface 58 clamped and
//!   bilinear, alpha blend mode 3, RGB written, a full-screen quad; when the
//!   nearest distance is above 0, z mode 1 with `vs_projectionScaleOffset.x`
//!   its projected depth, else z off. `alpha = intensity · saturate(R − G)`
//!   unclamped: past 1 the blend weighs the scene below 0 (MCC's R11G11B10F
//!   accumulation clamps that at 0; the executor's RGBA16F keeps it).
//!
//! Here: the executor attaches the depth read-only to sample it, which
//! stops stencil writes, so mode 0x26's zero is its own stage after the fix
//! (a no-colour quad, always, pass → zero on bit 6: the same state after);
//! a first such stage clears bit 6 and the surface. A part's visibility is
//! its sphere against the frustum (the game's is the transparent queue's).
//! The apply sorts among the transparents: `c_player_view::QueueVolumeFog`
//! (`midnight_tag_debug.xex`, called from `c_player_view::render`) adds it
//! to `c_transparency_renderer` at the render camera's position + forward ×
//! the nearest part's distance, in the atmosphere globals' `Transparent
//! sort layer` (invalid taken as normal), as `queue_patchy_fog` does with
//! its fixed distance. Here on a quad of its own per depth mode
//! ([`VolumeFogSorted`]), drawn by the sorted transparents from the frame's
//! visible set. A still
//! view holds one moment: nothing here reads time.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::sky_atm::atmosphere_fog_halo4::Halo4Atmosphere;
use blam_sim::sky_atm::patchy_fog_halo4::{Halo4PatchyFogLevel, Halo4VolumeFog};
use blam_tags::math::RealPoint3d;

use super::decorators::{TechniqueRef, share_slot_samplers, translated_pass_by};
use super::fog::fog_layout;
use super::level_frame::{BILINEAR_CLAMP, H4Exposure, h4_level_frame_value};
use super::materials::H4LevelGlobals;
use super::shaders::H4Shaders;
use crate::app::model_preview::gen3::shaders::{Gen3Material};
use blam_sim::render_methods::render_method_types::Gen3Value;
use blam_shade::shader_compiler::material_shader_halo4::ExplicitStage;
use crate::app::model_preview::h4::materials::shaders::h4_explicit_path;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_render::render::views::render_player_view::constant_texture;
use blam_render::render_methods::render_method_submit::MemberValue;
use blam_render::render_methods::render_method_submit::write_member;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::rasterizer_states::StencilKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::BoundingSphere;
use blam_sim::math::bounds::SphereTest;
use blam_sim::math::bounds::sphere_test;
use blam_render::render::render_transparents::ViewSorted;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_instance::Instance;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::ClearValues;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;
use blam_shade::interface::WgpuInterface;

/// `volume_fog`'s place in `rasterizer_globals.explicit shaders`.
pub const VOLUME_FOG_EXPLICIT: usize = 25;
/// Pass 14 / entry 28 and pass 15 / entry 29 on the parts' own materials.
pub const VOLUME_FOG_STENCIL: EntryName = EntryName("halo4_volume_fog_stencil");
pub const VOLUME_FOG_DEPTH: EntryName = EntryName("halo4_volume_fog_depth");
/// Explicit 25 entry 13 (`depth_overlap_fix`).
pub const VOLUME_FOG_FIX: EntryName = EntryName("halo4_volume_fog_fix");
/// Explicit 25 entry 0, depth tested (nearest distance above 0) or not.
pub const VOLUME_FOG_APPLY: EntryName = EntryName("halo4_volume_fog_apply");
pub const VOLUME_FOG_APPLY_UNTESTED: EntryName = EntryName("halo4_volume_fog_apply_untested");
/// The stencil bit modes 0x24–0x26 count in.
pub const VOLUME_FOG_BIT: u32 = 0x40;
/// MCC's scale of the intensity in the apply (`sub_1408B9020`); the 360's is 1.
pub const MCC_INTENSITY_SCALE: f32 = 32.0;
/// Surfaces 57–59's divisors.
pub const VOLUME_FOG_DIVISORS: [u32; 3] = [1, 4, 4];

/// Surfaces 57, 58, 59 (`volume_fog`, `_small`, `_small_temp`: R16G16_FLOAT
/// at 1/1, 1/4, 1/4), after `base`.
pub fn volume_fog_targets() -> Vec<TargetDesc> {
    let format = wgpu::TextureFormat::Rg16Float;
    vec![
        TargetDesc { name: "volume_fog", format, size: None },
        TargetDesc::divided("volume_fog_small", format, VOLUME_FOG_DIVISORS[1]),
        TargetDesc::divided("volume_fog_small_temp", format, VOLUME_FOG_DIVISORS[2]),
    ]
}

/// A stencil state on both faces (the modes are two-sided alike).
fn stencil(compare: wgpu::CompareFunction, pass_op: wgpu::StencilOperation, read_mask: u32, write_mask: u32) -> StencilKey {
    let face = wgpu::StencilFaceState { compare, fail_op: wgpu::StencilOperation::Keep, depth_fail_op: wgpu::StencilOperation::Keep, pass_op };
    StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask, write_mask })
}

/// Modes 0x24 / 0x25: always, pass → invert bit 6.
pub fn invert_stencil() -> StencilKey {
    stencil(wgpu::CompareFunction::Always, wgpu::StencilOperation::Invert, VOLUME_FOG_BIT, VOLUME_FOG_BIT)
}

/// Mode 0x26's test (equal on bit 6); its zero is [`clear_bit_state`]'s.
pub fn fix_stencil() -> StencilKey {
    stencil(wgpu::CompareFunction::Equal, wgpu::StencilOperation::Keep, VOLUME_FOG_BIT, 0)
}

fn additive() -> BlendKey {
    let one = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    BlendKey::new(Some(wgpu::BlendState { color: one, alpha: one }))
}

const RGB: u8 = wgpu::ColorWrites::COLOR.bits() as u8;
const RED: u8 = wgpu::ColorWrites::RED.bits() as u8;

/// Pass 14: no cull, z off, no colour, mode 0x24.
pub fn stencil_pass_state() -> PassState {
    PassState { depth_write: false, depth_compare: CompareKey::new(wgpu::CompareFunction::Always), stencil: invert_stencil(), cull: CullKey::NONE, write_mask: [0; 4], ..PassState::default() }
}

/// Pass 15: no cull, z tested and not written, RGB added, mode 0x25.
pub fn depth_pass_state() -> PassState {
    PassState { blend: [additive(); 4], depth_write: false, stencil: invert_stencil(), cull: CullKey::NONE, write_mask: [RGB; 4], ..PassState::default() }
}

/// The overlap fix: z off, R added, mode 0x26's test.
pub fn fix_state() -> PassState {
    PassState {
        blend: [additive(); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        stencil: fix_stencil(),
        cull: CullKey::NONE,
        write_mask: [RED; 4],
        ..PassState::default()
    }
}

/// Mode 0x26's zero on its own: no colour, z off, always, pass → zero on
/// bit 6 (after a fix every bit-6 pixel was drawn, so the state matches).
pub fn clear_bit_state() -> PassState {
    PassState {
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        stencil: stencil(wgpu::CompareFunction::Always, wgpu::StencilOperation::Zero, 0, VOLUME_FOG_BIT),
        cull: CullKey::NONE,
        write_mask: [0; 4],
        ..PassState::default()
    }
}

/// The apply: alpha blend mode 3, RGB written, z tested (`tested`) or off.
pub fn apply_state(tested: bool) -> PassState {
    let colour = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: colour, alpha: colour })); 4],
        depth_write: false,
        depth_compare: if tested { PassState::default().depth_compare } else { CompareKey::new(wgpu::CompareFunction::Always) },
        cull: CullKey::NONE,
        write_mask: [RGB; 4],
        ..PassState::default()
    }
}

/// The view's near distance: depth is `near / view z` (the level view's
/// reversed infinite projection, `P32`).
pub fn view_near(view: &View) -> f32 {
    let p32 = view.projection[3][2];
    if p32.abs() > 1e-12 { p32 } else { 1.0 }
}

/// `vs_projectionScaleOffset` for the parts and the fix: `(1/(f−n),
/// −n/(f−n))` and the reversed-depth `(1/f, (f−n)/(fn))` with no far plane,
/// `(0, 0, 0, 1/n)`: `1 / (z + d·w)` is the view depth.
pub fn depth_constants(view: &View) -> [f32; 4] {
    [0.0, 0.0, 0.0, 1.0 / view_near(view)]
}

/// `ps_material_generic_parameters[0]` for a part: `(max(0, d − r), d,
/// d − r)`, `d` the eye's distance to the sphere's centre.
pub fn part_distances(eye: [f32; 3], sphere: &BoundingSphere) -> [f32; 4] {
    let d = distance(eye, sphere.center);
    [(d - sphere.radius).max(0.0), d, d - sphere.radius, 0.0]
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The queue's flag 2: inside the sphere grown by the near and within the
/// near of the box (`render_instance_part`, `sub_1400B3630`).
pub fn camera_inside(eye: [f32; 3], near: f32, sphere: &BoundingSphere, bounds: &Aabb) -> bool {
    if distance(eye, sphere.center) > sphere.radius + near {
        return false;
    }
    let gap: f32 = (0..3)
        .map(|k| {
            let outside = if eye[k] > bounds.max[k] {
                eye[k] - bounds.max[k]
            } else if eye[k] < bounds.min[k] {
                bounds.min[k] - eye[k]
            } else {
                0.0
            };
            outside * outside
        })
        .sum();
    near * near >= gap
}

/// One volume-fog part's instance: its world sphere (the tag's), its world
/// box (its mesh bounds placed), its fix's quad.
#[derive(Debug, Clone)]
pub struct H4VolumeFogPart {
    pub instance: u32,
    pub sphere: BoundingSphere,
    pub bounds: Aabb,
    pub fix_quad: u32,
}

/// The volume-fog materials' level globals: the parts' own constants, the
/// rest from `inner`.
pub struct H4VolumeFogGlobals {
    pub inner: Arc<dyn H4LevelGlobals>,
    /// By scene instance: its world sphere.
    pub spheres: Arc<std::collections::HashMap<u32, BoundingSphere>>,
}

/// Whether `name` is the projection constant (`vs_projectionScaleOffset`,
/// `k_vs_volume_fog_projection_scale_offset`).
fn is_projection(name: &str) -> bool {
    name.contains("projectionScaleOffset") || name.contains("projection_scale_offset")
}

impl H4LevelGlobals for H4VolumeFogGlobals {
    fn global(&self, name: &str, view: &View, instance: Option<&Instance>) -> Option<Gen3Value> {
        if is_projection(name) {
            return Some(Gen3Value::Floats(depth_constants(view)));
        }
        if name.contains("material_generic_parameters")
            && let Some(sphere) = instance.and_then(|i| self.spheres.get(&i.pick.0))
        {
            return Some(Gen3Value::FloatArray(vec![part_distances(view.position, sphere), [0.0; 4], [0.0; 4], [0.0; 4]]));
        }
        self.inner.global(name, view, instance)
    }

    fn texture(&self, name: &str, instance: Option<&Instance>) -> Option<MaterialTexture> {
        self.inner.texture(name, instance)
    }
}

/// One translated explicit 25 technique.
struct ExplicitPass {
    stages: Vec<ShaderStage>,
    vertex: ShaderId,
    fragment: ShaderId,
    interface: Arc<WgpuInterface>,
}

fn explicit_pass(shaders: &mut H4Shaders, source: &crate::core::source::TagSource, technique: &str) -> Result<ExplicitPass, String> {
    let reader = TagReader::new(source);
    let vertex_path = h4_explicit_path(&reader, VOLUME_FOG_EXPLICIT, ExplicitStage::Vertex)?;
    let pixel_path = h4_explicit_path(&reader, VOLUME_FOG_EXPLICIT, ExplicitStage::Pixel)?;
    let group = |name: &str| u32::from(name.contains("depth"));
    let (stages, vertex, fragment, interface) =
        translated_pass_by(shaders, &vertex_path, &pixel_path, TechniqueRef::Named(technique), ("screen", "screen"), &[], &group, "halo4 volume fog")?;
    Ok(ExplicitPass { stages, vertex, fragment, interface })
}

impl ExplicitPass {
    fn pass(&self, state: PassState) -> PassRef {
        PassRef { vertex: self.vertex, fragment: Some(self.fragment), layout: fog_layout().id(), interface: Some(self.interface.clone()), state }
    }

    fn textures(&self, texture: &dyn Fn(&str) -> Option<MaterialTexture>) -> Vec<MaterialTexture> {
        let mut bindings: Vec<_> = self.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let textures = bindings.iter().map(|binding| texture(&binding.name).unwrap_or_else(|| constant_texture(binding.kind, [255; 4]))).collect();
        share_slot_samplers(&bindings, textures)
    }

    fn block(&self, value: &dyn Fn(&str) -> Option<Gen3Value>) -> Vec<u8> {
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            if let Some(v) = value(&member.name) {
                write_member(&mut bytes, member, &MemberValue::Value(v));
            }
        }
        bytes
    }
}

/// The overlap fix's translation, shared by every part.
pub struct H4VolumeFogFixPass(ExplicitPass);

impl H4VolumeFogFixPass {
    /// Explicit 25's `shadow_generate` (`correct_fog_depth`).
    pub fn new(shaders: &mut H4Shaders, source: &crate::core::source::TagSource) -> Result<Self, String> {
        explicit_pass(shaders, source, "shadow_generate").map(Self)
    }
}

/// One part's overlap fix on its quad: the part's material values (its
/// `distance_scale`: the constant buffer the part left bound) and sphere.
pub struct H4VolumeFogFix {
    shared: Arc<H4VolumeFogFixPass>,
    pass: PassRef,
    gen3: Arc<Gen3Material>,
    sphere: BoundingSphere,
    exposure: Arc<H4Exposure>,
}

impl H4VolumeFogFix {
    pub fn new(shared: &Arc<H4VolumeFogFixPass>, gen3: Arc<Gen3Material>, sphere: BoundingSphere, exposure: Arc<H4Exposure>) -> Self {
        Self { pass: shared.0.pass(fix_state()), shared: Arc::clone(shared), gen3, sphere, exposure }
    }

    /// The block for `view`.
    pub fn block(&self, view: &View) -> Vec<u8> {
        self.shared.0.block(&|name: &str| {
            if is_projection(name) {
                Some(Gen3Value::Floats(depth_constants(view)))
            } else if name.contains("material_generic_parameters") {
                Some(Gen3Value::FloatArray(vec![part_distances(view.position, &self.sphere), [0.0; 4], [0.0; 4], [0.0; 4]]))
            } else {
                self.gen3.values.get(name).cloned().or_else(|| h4_level_frame_value(&self.exposure, name))
            }
        })
    }
}

impl MaterialPasses for H4VolumeFogFix {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == VOLUME_FOG_FIX).then(|| self.pass.clone())
    }

    /// The scene depth, point and clamped; white for the rest.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        if entry != VOLUME_FOG_FIX {
            return Vec::new();
        }
        self.shared.0.textures(&|name: &str| name.contains("depth").then(|| MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp())))
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry == VOLUME_FOG_FIX { self.block(draw.view) } else { Vec::new() }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.shared.0.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// This view's apply constants.
#[derive(Debug, Clone, Copy, Default)]
struct ApplyConstants {
    fog: Halo4VolumeFog,
    /// The nearest distance's projected depth (0: untested).
    nearest_depth: f32,
    inverse_near: f32,
}

/// The apply (explicit 25 `_default`) on the screen quad.
pub struct H4VolumeFogApply {
    explicit: ExplicitPass,
    tested: PassRef,
    untested: PassRef,
    /// Surface 58's frame target index.
    small: AtomicU32,
    constants: Mutex<ApplyConstants>,
}

impl H4VolumeFogApply {
    pub fn new(shaders: &mut H4Shaders, source: &crate::core::source::TagSource) -> Result<Self, String> {
        let explicit = explicit_pass(shaders, source, "_default")?;
        Ok(Self { tested: explicit.pass(apply_state(true)), untested: explicit.pass(apply_state(false)), explicit, small: AtomicU32::new(0), constants: Mutex::new(ApplyConstants::default()) })
    }

    /// Surface 58 is frame target `index`.
    pub fn set_small(&self, index: u32) {
        self.small.store(index, Ordering::Relaxed);
    }

    fn set(&self, constants: ApplyConstants) {
        *self.constants.lock().unwrap_or_else(PoisonError::into_inner) = constants;
    }

    /// The block: `ps_material_object_parameters[0]` = (colour, intensity ×
    /// 32), `vs_projectionScaleOffset` = (nearest depth, 0, 0, 1/n).
    pub fn block(&self) -> Vec<u8> {
        let c = *self.constants.lock().unwrap_or_else(PoisonError::into_inner);
        self.explicit.block(&|name: &str| {
            if is_projection(name) {
                Some(Gen3Value::Floats([c.nearest_depth, 0.0, 0.0, c.inverse_near]))
            } else if name.contains("material_object_parameters") {
                let [r, g, b] = c.fog.color;
                Some(Gen3Value::FloatArray(vec![[r, g, b, c.fog.intensity * MCC_INTENSITY_SCALE], [0.0; 4], [0.0; 4], [0.0; 4]]))
            } else {
                None
            }
        })
    }
}

impl MaterialPasses for H4VolumeFogApply {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        if entry == VOLUME_FOG_APPLY {
            Some(self.tested.clone())
        } else if entry == VOLUME_FOG_APPLY_UNTESTED {
            Some(self.untested.clone())
        } else {
            None
        }
    }

    /// Surface 58, clamped and bilinear; white for the rest.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        if entry != VOLUME_FOG_APPLY && entry != VOLUME_FOG_APPLY_UNTESTED {
            return Vec::new();
        }
        let small = TargetRef::Frame(self.small.load(Ordering::Relaxed));
        self.explicit.textures(&|name: &str| (!name.contains("depth")).then(|| MaterialTexture::frame(small, BILINEAR_CLAMP)))
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = draw;
        if entry == VOLUME_FOG_APPLY || entry == VOLUME_FOG_APPLY_UNTESTED { self.block() } else { Vec::new() }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.explicit.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// 39 `downsample_4x4_block`: four bilinear taps at ±1 source texels,
/// averaged (`Sample2DOffset`), into the quarter surface.
fn downsample_shader() -> ShaderStage {
    let body = r#"    let t = texel(input0);
    return 0.25 * (bilinear(input0, uv + vec2<f32>(-1.0, -1.0) * t) + bilinear(input0, uv + vec2<f32>(1.0, -1.0) * t)
        + bilinear(input0, uv + vec2<f32>(-1.0, 1.0) * t) + bilinear(input0, uv + vec2<f32>(1.0, 1.0) * t));"#;
    super::bloom::pass_shader("halo4 volume fog downsample", VOLUME_FOG_DIVISORS[1], 1, body)
}

/// The full-screen shaders the post stages name.
pub fn volume_fog_shaders() -> Vec<ShaderStage> {
    vec![downsample_shader(), super::bloom::horizontal_shader(VOLUME_FOG_DIVISORS[2]), super::bloom::kernel5_shader(VOLUME_FOG_DIVISORS[1], [1.0; 4], false)]
}

/// Copy 39 then `gaussian_blur_fixed(58, 59, 1, 1)`: 57 → 58 → 59 → 58.
pub fn post_stages(base: u32) -> Vec<StageDesc> {
    let [downsample, across, down] = <[ShaderStage; 3]>::try_from(volume_fog_shaders()).unwrap_or_else(|_| unreachable!("three shaders"));
    let at = |k: u32| TargetRef::Frame(base + k);
    [("volume fog downsample", downsample, 0, 1), ("volume fog blur across", across, 1, 2), ("volume fog blur down", down, 2, 1)]
        .into_iter()
        .map(|(name, shader, from, to)| StageDesc {
            name,
            kind: StageKind::FullScreen(shader.id()),
            // The scene last: each pass reads its target's size from it.
            targets: TargetSet { color: vec![at(to)], depth: None, inputs: vec![at(from), TargetRef::Hdr] },
            select: Select { tags: DrawableTags(0), pass: PassFilter::All },
            ..StageDesc::default()
        })
        .collect()
}

/// One view's draws ([`H4VolumeFog::stages`]).
#[derive(Debug, Clone, Default)]
pub struct VolumeFogStages {
    /// Stage 10: the clear, each part's passes, the downsample and blur.
    pub volumes: Vec<StageDesc>,
    /// The queued apply.
    pub apply: Option<StageDesc>,
    /// The parts drawn, and those with the camera inside.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub parts: usize,
    pub inside: usize,
}

/// The level's volume fog: its parts, the passes, the atmosphere it blends.
pub struct H4VolumeFog {
    pub parts: Vec<H4VolumeFogPart>,
    pub apply: Arc<H4VolumeFogApply>,
    pub apply_quad: u32,
    pub level: Arc<Halo4PatchyFogLevel>,
    pub atmosphere: Halo4Atmosphere,
    pub atmosphere_index: Vec<(u8, Vec<Option<u16>>)>,
    pub suns: super::patchy_fog::BspSuns,
    /// Surface 57's frame target index ([`Self::set_base`]).
    base: AtomicU32,
    /// The apply in the sorted transparents; `None` draws it as its own
    /// stage ([`VolumeFogStages::apply`]).
    pub sorted: Option<VolumeFogSorted>,
}

/// The apply's quads in the sorted transparents, z tested and not: each
/// a transparent part tagged patchy fog (fog to the layers menu, skipped by
/// the picker) whose material is the apply under a [`ViewSorted`] answering
/// the sorted list's entry with [`VOLUME_FOG_APPLY`] or
/// [`VOLUME_FOG_APPLY_UNTESTED`]; the view's shows one or neither.
pub struct VolumeFogSorted {
    pub tested_quad: u32,
    pub untested_quad: u32,
    pub tested: Arc<ViewSorted>,
    pub untested: Arc<ViewSorted>,
}

impl VolumeFogSorted {
    /// Show the apply for `view` at `nearest` (z tested when above 0), or
    /// neither quad.
    fn show(&self, view: &View, nearest: Option<f32>) {
        let tested = nearest.is_some_and(|d| d > 0.0);
        self.tested.set_shown(nearest.is_some() && tested);
        self.untested.set_shown(nearest.is_some() && !tested);
        if let Some(distance) = nearest {
            self.tested.follow_at(view, distance.max(0.0));
            self.untested.follow_at(view, distance.max(0.0));
        }
    }

}

impl H4VolumeFog {
    pub fn new(
        parts: Vec<H4VolumeFogPart>,
        apply: Arc<H4VolumeFogApply>,
        apply_quad: u32,
        level: Arc<Halo4PatchyFogLevel>,
        atmosphere: Halo4Atmosphere,
        atmosphere_index: Vec<(u8, Vec<Option<u16>>)>,
        suns: super::patchy_fog::BspSuns,
    ) -> Self {
        Self { parts, apply, apply_quad, level, atmosphere, atmosphere_index, suns, base: AtomicU32::new(0), sorted: None }
    }

    /// Surfaces 57–59 are frame targets `base..base + 3`.
    pub fn set_base(&self, base: u32) {
        self.base.store(base, Ordering::Relaxed);
        self.apply.set_small(base + 1);
    }

    pub fn base(&self) -> u32 {
        self.base.load(Ordering::Relaxed)
    }

    /// The blended volume fog at the eye, in the camera cluster's palette.
    pub fn blended(&self, view: &View, cluster: Option<(u8, u16)>) -> Halo4VolumeFog {
        let entry = cluster.and_then(|(bsp, c)| self.atmosphere_index.iter().find(|(b, _)| *b == bsp).and_then(|(_, cs)| cs.get(usize::from(c)).copied().flatten()));
        let sun = cluster.and_then(|(bsp, _)| self.suns.iter().find(|(b, _)| *b == bsp)).map(|(_, s)| *s);
        let eye = RealPoint3d { x: view.position[0], y: view.position[1], z: view.position[2] };
        self.level.sample(&self.atmosphere, entry, eye, sun).volume
    }

    /// `view`'s stages (module doc): none when the blended intensity is 0 or
    /// no part is in view.
    pub fn stages(&self, view: &View, cluster: Option<(u8, u16)>) -> VolumeFogStages {
        if let Some(sorted) = &self.sorted {
            sorted.show(view, None);
        }
        let fog = self.blended(view, cluster);
        if fog.intensity == 0.0 {
            return VolumeFogStages::default();
        }
        let frustum = view.frustum();
        let near = view_near(view);
        let seen: Vec<&H4VolumeFogPart> = self.parts.iter().filter(|p| sphere_test(&frustum, &p.sphere) != SphereTest::Outside).collect();
        if seen.is_empty() {
            return VolumeFogStages::default();
        }
        let nearest = seen.iter().map(|p| part_distances(view.position, &p.sphere)[0]).fold(f32::MAX, f32::min);
        let tested = nearest > 0.0;
        self.apply.set(ApplyConstants { fog, nearest_depth: if tested { near / nearest } else { 0.0 }, inverse_near: 1.0 / near });
        let surface = TargetRef::Frame(self.base());
        let one = |instance: u32| Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances: vec![(instance, 1.0)], objects: Vec::new() }), viewport: None }));
        let on_surface = TargetSet { color: vec![surface], depth: Some(TargetRef::Depth), inputs: Vec::new() };
        let clear_bit = |name: &'static str, clear: Option<ClearValues>| StageDesc {
            name,
            kind: StageKind::Draw,
            targets: on_surface.clone(),
            clear,
            select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
            entry: VOLUME_FOG_APPLY_UNTESTED,
            state_override: Some(clear_bit_state()),
            view: one(self.apply_quad),
            ..StageDesc::default()
        };
        let mut out = VolumeFogStages { parts: seen.len(), ..VolumeFogStages::default() };
        out.volumes.push(clear_bit("volume fog clear", Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None })));
        let instance_select = Select { tags: DrawableTags::INSTANCE, pass: PassFilter::All };
        for part in seen {
            if camera_inside(view.position, near, &part.sphere, &part.bounds) {
                out.inside += 1;
                out.volumes.push(StageDesc {
                    name: "volume fog stencil",
                    kind: StageKind::Draw,
                    targets: on_surface.clone(),
                    select: instance_select,
                    entry: VOLUME_FOG_STENCIL,
                    stencil_reference: VOLUME_FOG_BIT,
                    view: one(part.instance),
                    ..StageDesc::default()
                });
            }
            out.volumes.push(StageDesc {
                name: "volume fog depth",
                kind: StageKind::Draw,
                targets: on_surface.clone(),
                select: instance_select,
                entry: VOLUME_FOG_DEPTH,
                stencil_reference: VOLUME_FOG_BIT,
                view: one(part.instance),
                ..StageDesc::default()
            });
            out.volumes.push(StageDesc {
                name: "volume fog overlap fix",
                kind: StageKind::Draw,
                targets: on_surface.clone(),
                select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
                entry: VOLUME_FOG_FIX,
                stencil_reference: VOLUME_FOG_BIT,
                depth_read_only: true,
                view: one(part.fix_quad),
                ..StageDesc::default()
            });
            out.volumes.push(clear_bit("volume fog stencil zero", None));
        }
        out.volumes.extend(post_stages(self.base()));
        if let Some(sorted) = &self.sorted {
            sorted.show(view, Some(nearest));
            return out;
        }
        out.apply = Some(StageDesc {
            name: "volume fog apply",
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: tested.then_some(TargetRef::Depth), inputs: Vec::new() },
            select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
            entry: if tested { VOLUME_FOG_APPLY } else { VOLUME_FOG_APPLY_UNTESTED },
            depth_read_only: tested,
            view: one(self.apply_quad),
            ..StageDesc::default()
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    use blam_shade::hlsl::naga_check::naga_check;

    fn level_view() -> View {
        blam_sim::camera::flying_camera::FlyingCamera { fov_y: 1.0, ..Default::default() }.view([640, 360])
    }

    /// `1 / (z + d·w)` with the constants gives the view depth back from the
    /// stored depth; the control, the game's finite-far form with a far of
    /// 1000, does not.
    #[test]
    fn the_constants_read_the_view_depth() {
        let view = level_view();
        let [_, _, z, w] = depth_constants(&view);
        let (p, f) = (view.position, view.forward);
        for distance in [0.5f32, 7.0, 400.0] {
            let clip = view.clip([p[0] + distance * f[0], p[1] + distance * f[1], p[2] + distance * f[2]]);
            let d = clip[2] / clip[3];
            assert!((1.0 / (z + d * w) - distance).abs() / distance < 1e-3, "{distance}");
            let (n, far) = (view_near(&view), 1000.0f32);
            let finite = 1.0 / (1.0 / far + d * (far - n) / (far * n));
            if distance > 10.0 {
                assert!((finite - distance).abs() / distance > 1e-3, "a finite far reads {finite} for {distance}");
            }
        }
    }

    /// The part constants are `(max(0, d − r), d, d − r)`; inside the
    /// sphere the first is 0 (the control: outside it is the gap).
    #[test]
    fn part_distances_follow_render_instance_part() {
        let sphere = BoundingSphere { center: [10.0, 0.0, 0.0], radius: 4.0 };
        assert_eq!(part_distances([0.0; 3], &sphere), [6.0, 10.0, 6.0, 0.0]);
        assert_eq!(part_distances([9.0, 0.0, 0.0], &sphere), [0.0, 1.0, -3.0, 0.0]);
    }

    /// Inside: within radius + near of the centre and the near of the box;
    /// the controls: past the sphere, and inside the sphere but off the box.
    #[test]
    fn the_camera_is_inside_by_sphere_and_box() {
        let sphere = BoundingSphere { center: [0.0; 3], radius: 5.0 };
        let bounds = Aabb { min: [-1.0, -1.0, -1.0], max: [1.0, 1.0, 1.0] };
        assert!(camera_inside([0.5, 0.0, 0.0], 0.1, &sphere, &bounds));
        assert!(camera_inside([1.05, 0.0, 0.0], 0.1, &sphere, &bounds), "within the near of the box");
        assert!(!camera_inside([6.0, 0.0, 0.0], 0.1, &sphere, &bounds), "past the sphere");
        assert!(!camera_inside([3.0, 0.0, 0.0], 0.1, &sphere, &bounds), "in the sphere, off the box");
    }

    /// The stencil modes: 0x24/0x25 invert bit 6, 0x26 tests it, the zero
    /// writes only bit 6; the depth pass adds RGB with the depth tested, the
    /// stencil pass writes no colour and tests no depth, the fix writes R.
    #[test]
    fn the_states_follow_the_modes() {
        assert_ne!(invert_stencil(), fix_stencil());
        assert_ne!(invert_stencil(), StencilKey::NONE);
        assert_eq!(stencil_pass_state().write_mask, [0; 4]);
        assert_eq!(depth_pass_state().write_mask, [RGB; 4]);
        assert_eq!(fix_state().write_mask, [RED; 4]);
        assert_eq!(depth_pass_state().depth_compare, PassState::default().depth_compare, "pass 15 tests the depth");
        assert_ne!(stencil_pass_state().depth_compare, PassState::default().depth_compare, "pass 14 does not");
        assert!(!depth_pass_state().depth_write && !fix_state().depth_write);
        assert_eq!(depth_pass_state().blend, fix_state().blend, "the fix keeps the part's additive blend");
        assert_ne!(apply_state(true).blend, depth_pass_state().blend);
        assert_ne!(apply_state(true).depth_compare, apply_state(false).depth_compare);
        assert_ne!(clear_bit_state().stencil, invert_stencil());
    }

    /// The post stages read 57 into 58, blur through 59 and end in 58.
    #[test]
    fn the_post_stages_downsample_and_blur() {
        let stages = post_stages(10);
        let route: Vec<(TargetRef, TargetRef)> = stages.iter().map(|s| (s.targets.inputs[0], s.targets.color[0])).collect();
        assert_eq!(route, vec![(TargetRef::Frame(10), TargetRef::Frame(11)), (TargetRef::Frame(11), TargetRef::Frame(12)), (TargetRef::Frame(12), TargetRef::Frame(11))]);
        let targets = volume_fog_targets();
        assert_eq!(targets.iter().map(|t| t.size_at([1280, 720])).collect::<Vec<_>>(), vec![[1280, 720], [320, 180], [320, 180]]);
        for shader in volume_fog_shaders() {
            let blam_render::rasterizer::rasterizer_shader_definitions::StageSource::Wgsl(text) = &shader.source else { panic!("a WGSL pass") };
            naga::front::wgsl::parse_str(text).unwrap_or_else(|e| panic!("{}: {e}", shader.label));
        }
    }

    /// With `BLAM_TEST_H4EK`: explicit 25 is the kit's `volume_fog`; its
    /// apply and fix translate, link and validate, the apply's block holds
    /// the object parameters and the fix samples a depth texture; the
    /// apply writes intensity × 32 (the control: the authored intensity is
    /// not what it writes).
    #[test]
    fn halo4_volume_fog_passes_validate_in_naga() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_volume_fog_passes_validate_in_naga: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&source);
        let apply = H4VolumeFogApply::new(&mut shaders, &source).unwrap_or_else(|e| panic!("apply: {e}"));
        let fix = H4VolumeFogFixPass::new(&mut shaders, &source).unwrap_or_else(|e| panic!("fix: {e}"));
        for (name, pass) in [("apply", &apply.explicit), ("fix", &fix.0)] {
            let members: Vec<&str> = pass.interface.block.as_ref().map(|b| b.members.iter().map(|m| m.name.as_str()).collect()).unwrap_or_default();
            let textures: Vec<&str> = pass.interface.textures.iter().map(|t| t.name.as_str()).collect();
            eprintln!("NOTE volume fog {name}: members {members:?}, textures {textures:?}");
            for stage in &pass.stages {
                let blam_render::rasterizer::rasterizer_shader_definitions::StageSource::Glsl { source, fragment } = &stage.source else { continue };
                let kind = if *fragment { blam_shade::hlsl::emit::Stage::Pixel } else { blam_shade::hlsl::emit::Stage::Vertex };
                naga_check(source, kind).unwrap_or_else(|e| panic!("{name}: {e}"));
            }
        }
        assert!(apply.explicit.interface.block.as_ref().is_some_and(|b| b.members.iter().any(|m| m.name.contains("material_object_parameters"))), "the apply reads the object parameters");
        assert!(fix.0.interface.textures.iter().any(|t| t.name.contains("depth")), "the fix samples the depth");
        apply.set(ApplyConstants { fog: Halo4VolumeFog { color: [0.25, 0.5, 0.75], intensity: 0.2 }, nearest_depth: 0.0, inverse_near: 1.0 });
        let block = apply.block();
        let floats: Vec<f32> = block.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        assert!(floats.windows(4).any(|w| w == [0.25, 0.5, 0.75, 0.2 * 32.0]), "intensity × 32 beside the colour");
        assert!(!floats.windows(4).any(|w| w == [0.25, 0.5, 0.75, 0.2]), "not the authored intensity");
    }
}
