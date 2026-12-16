//! Halo 4's holograms on the wgpu object frame (S4-H4): the GL preview's
//! `RenderHolograms` (`h4::holograms`, X360 0x829B63C8, MCC 0x1408FB6B0) as
//! stages of the frame, so the GL preview stays the pixel oracle.
//!
//! - **Generate** (`H4Game::after_albedo` → `generate_holograms`), right after
//!   the albedo, before the self shadow (`gen3::pipeline::stages`: the hook
//!   runs first): the scene's depth copied into the holograms' own
//!   ([`COPY_STAGE`], MCC's `copy_depth`; S4-EXEC's depth copy), the surface
//!   cleared to nothing, then pass 0 ("hologram opaque"), pass 2 ("hologram
//!   blend", `alpha_blend_max`), each hologram part through its material's
//!   hologram entries (`super::materials::H4Material::hologram`), cut to the
//!   crop (`GetHologramScreenBounds`; S4-EXEC's scissor).
//! - **Bloom**: the hologram camera fx's chain ([`HOLOGRAM_BLOOM`] with
//!   `GetHologramBloomIntensityScale`), GenerateBloomSource's entry 4 ("no
//!   color grading, no self-illum, with alpha preservation"), the object
//!   chain's passes at the GL preview's offsets
//!   (`super::object_bloom::h4_object_bloom_chain`) on the hologram surface,
//!   read before its last `kernel_5` (the GL preview's `small`). The curve's
//!   two scaled constants change with the distance every frame, so the curve
//!   is a draw of a quad whose block carries them ([`H4HologramCurve`]): a
//!   full-screen stage would bake them into its text, a new pipeline a frame.
//! - **Pass 3** ("hologram postbloom"), cut to the crop.
//! - **Combine** (`postprocess_final_composite(22)`,
//!   `globals\materials\final_combine_hologram`) into
//!   `_surface_hologram_temp` ([`COMBINE_STAGE`]), cut to the crop, with
//!   the GL preview's engine values (`ps_player_window_constants`, the
//!   coverage and texcoords in `ps_material_generic_parameters`, the
//!   identity tone curve).
//! - **Composite** (`blended` → `composite_holograms`, explicit 24
//!   `hologram_composite`): premultiplied (`ONE, ONE_MINUS_SRC_ALPHA`) into
//!   the light, no depth, as one transparent placed at the sphere's centre
//!   (`QueueHologramApply`): a part of the transparents stage whose sort
//!   offset puts it at the centre's distance each frame. It is not cut to
//!   the crop (the transparents share one stage); the combined surface is
//!   cleared whole and the combine writes only inside the crop, so outside
//!   it the composite reads nothing and adds nothing (alpha 0 after
//!   `float_remap(.., 12/255, ..)`, colour `InverseFilmicToneCurve(0) = 0`).
//!
//! Orientation: the object frame's pictures lie in memory as the GL
//! preview's do (row 0 is GL's bottom row, `super::object_bloom`'s module
//! doc), so the GL preview's crop is the scissor as it is
//! ([`scissor_of`]), and its mirrored coverage and texcoords
//! (`h4::holograms`' module doc) are what the screen passes read here too:
//! the screen quad's texcoord (`super::fog::fog_quad`, `v` = the row over
//! the height after the stages' y turn) is GL's `t`.
//!
//! Deviations, named: the screen, sphere and lens are worked out as
//! `generate_holograms` works them (its body is inline there); a point
//! behind the eye lands at GL's origin (bottom left), as the GL preview's
//! does, where the game's is top left. The blend pass draws in the parts'
//! order within one sort layer (the GL preview's in its list's order).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::bloom::{BLOOM_DIVISORS, H4BloomChain, H4BloomSettings};
use super::decorators::{TechniqueRef, translated_pass_by};
use super::fog::{fog_layout, fog_quad};
use super::materials::{HOLOGRAM_BLEND, HOLOGRAM_OPAQUE, HOLOGRAM_POST_BLOOM, LIT, write_mat4x3};
use super::object_bloom::h4_object_bloom_chain;
use super::shaders::H4Shaders;
use crate::app::model_preview::common::camera::clip_position;
use blam_sim::render::render_view::camera_view_frame;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::render_methods::render_method_types::Gen3Value;
use crate::app::model_preview::h4::holograms::{HologramCamera, HologramScreen, IDENTITY_CURVE, draws_as_hologram, hologram_screen, hologram_sphere};
use crate::app::model_preview::h4::lighting::{H4_FILMIC_CURVE, h4_filmic_params, h4_frame_values};
use blam_shade::shader_compiler::material_shader_halo4::ExplicitStage;
use crate::app::model_preview::h4::materials::shaders::h4_explicit_path;
use crate::app::model_preview::h4::materials::submit::{DrawnObject, H4Draw, H4HologramPost, H4ScreenMaterial};
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_render::gpu_particle::particle_emitter_gpu_halo4::bound_texture;
use blam_render::gpu_particle::particle_emitter_gpu_halo4::sampler_groups;
use crate::app::model_preview::next::games::halo2::screen::{screen_instance, screen_layout, screen_quad};
use blam_render::render_methods::render_method_submit::MemberValue;
use blam_render::render_methods::render_method_submit::write_member;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::DEPTH_FORMAT;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_instance::Instance;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;
use blam_shade::interface::{Attribute, SamplerBinding, TextureBinding, TextureKind as InterfaceTextureKind, UniformBlock, ValueType, WgpuInterface, sampler_binding, texture_binding};
use crate::core::source::TagSource;

/// The hologram bloom's curve, drawn by its stage on its quad.
pub const HOLOGRAM_CURVE: EntryName = EntryName("halo4_hologram_bloom_curve");
/// `final_combine_hologram`, drawn by [`COMBINE_STAGE`] on its quad.
pub const HOLOGRAM_COMBINE: EntryName = EntryName("halo4_hologram_combine");

/// The stages, by name.
pub const COPY_STAGE: &str = "halo4 hologram depth copy";
pub const OPAQUE_STAGE: &str = "halo4 hologram opaque";
pub const BLEND_STAGE: &str = "halo4 hologram blend";
pub const POST_BLOOM_STAGE: &str = "halo4 hologram post bloom";
pub const COMBINE_STAGE: &str = "halo4 hologram combine";
const CURVE_STAGE: &str = "halo4 hologram bloom curve";

/// `rasterizer_globals`' explicit shaders 22 ("postprocess hologram") and
/// 24 ("hologram composite"), whose pixel shaders are `material`s.
const POSTPROCESS_HOLOGRAM: usize = 22;
const HOLOGRAM_COMPOSITE: usize = 24;

/// The frame targets, from the holograms' base: `_surface_hologram_bias`
/// (62) and its depth (63), `_surface_hologram_temp` (61), then the bloom's
/// seven surfaces (`bloom_targets`' order, `H4Game::pane.hologram_bloom`'s
/// own: the GL preview keeps them apart from the view's).
pub const SURFACE: u32 = 0;
pub const DEPTH: u32 = 1;
pub const COMBINED: u32 = 2;
pub const BLOOM: u32 = 3;
const TARGET_COUNT: u32 = 3 + 7;

/// The bloom surfaces' places in the chain (`bloom_targets`): temp, small.
const TEMP: u32 = 0;
const SMALL: u32 = 1;

const BLOOM_NAMES: [&str; 7] = [
    "hologram accum_LDR_temp",
    "hologram aux_small",
    "hologram aux_small2",
    "hologram aux_tiny",
    "hologram aux_tiny2",
    "hologram aux_mini",
    "hologram aux_mini2",
];

/// `rasterizer_globals`' `Hologram Camera FX`,
/// `globals\defaults\hologram.camera_fx_settings` (the GL preview's
/// `HOLOGRAM_BLOOM`): highlight 0.1, inherent 0, self-illumination 0,
/// intensity 0.7, the large colour black, medium and small (0.1, 0.2, 0.3).
pub const HOLOGRAM_BLOOM: H4BloomSettings = H4BloomSettings { highlight: 0.1, inherent: 0.0, self_illum: 0.0, intensity: 0.7, colors: [[0.0; 3], [0.1, 0.2, 0.3], [0.1, 0.2, 0.3]], resolution_scaled: true };

/// The holograms' frame targets, appended after the frame's others: the
/// surfaces RGBA8 at the picture's size, the depth the scene's format, the
/// bloom surfaces as `bloom_targets` makes them.
pub fn hologram_targets() -> Vec<TargetDesc> {
    let mut targets = vec![
        TargetDesc { name: "hologram surface", format: wgpu::TextureFormat::Rgba8Unorm, size: None },
        TargetDesc { name: "hologram depth", format: DEPTH_FORMAT, size: None },
        TargetDesc { name: "hologram combined", format: wgpu::TextureFormat::Rgba8Unorm, size: None },
    ];
    targets.extend(BLOOM_NAMES.into_iter().zip(BLOOM_DIVISORS).map(|(name, divisor)| TargetDesc::divided(name, wgpu::TextureFormat::Rgba16Float, divisor)));
    debug_assert_eq!(targets.len() as u32, TARGET_COUNT);
    targets
}

/// The GL preview's crop (`[x0, y0, x1, y1]`, GL's pixels, y up) as the
/// object frame's scissor (`[x, y, width, height]`): the same pixels, since
/// its pictures lie as GL's do (module doc).
pub fn scissor_of(crop: [i32; 4]) -> [u32; 4] {
    let [x0, y0, x1, y1] = crop.map(|side| side.max(0) as u32);
    [x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)]
}

/// Whether `name` is one of the hologram bloom chain's stages (its curve
/// among them): what a snapshot builds once and holds
/// (`effects::held_bloom`), as GL holds `held_hologram_bloom`.
pub fn is_hologram_bloom_stage(name: &str) -> bool {
    name.starts_with("halo4 hologram bloom ")
}

/// The chain's stage named `name` under the holograms' own name, so it
/// neither collides with the view bloom's stages nor is taken for one
/// (`is_bloom_stage`).
fn hologram_stage_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "halo4 bloom downsample" => "halo4 hologram bloom downsample",
        "halo4 bloom tiny" => "halo4 hologram bloom tiny",
        "halo4 bloom mini" => "halo4 hologram bloom mini",
        "halo4 bloom large across" => "halo4 hologram bloom large across",
        "halo4 bloom large down" => "halo4 hologram bloom large down",
        "halo4 bloom medium add" => "halo4 hologram bloom medium add",
        "halo4 bloom medium across" => "halo4 hologram bloom medium across",
        "halo4 bloom medium down" => "halo4 hologram bloom medium down",
        "halo4 bloom small add" => "halo4 hologram bloom small add",
        "halo4 bloom small across" => "halo4 hologram bloom small across",
        _ => return None,
    })
}

/// The hologram bloom (module doc), its seven surfaces from frame target
/// `base`, its source frame target `surface`: the object chain at
/// [`HOLOGRAM_BLOOM`] (whose curve constants the curve's block replaces),
/// its downsample reading the surface, its curve a draw of the holograms'
/// curve quad, and its last `kernel_5` left out (nothing reads it: the
/// combine reads [`hologram_bloom_result`], `blur_11_horizontal` of the
/// chain, as the GL preview's hologram chain hands over `small`).
pub fn hologram_bloom_chain(base: u32, surface: TargetRef) -> H4BloomChain {
    let object = h4_object_bloom_chain(&HOLOGRAM_BLOOM, base, true);
    let mut chain = H4BloomChain { stages: Vec::with_capacity(object.stages.len()), shaders: Vec::new() };
    for mut stage in object.stages {
        if stage.name == "halo4 bloom small down" {
            continue;
        }
        if stage.name == "halo4 bloom curve" {
            chain.stages.push(StageDesc {
                name: CURVE_STAGE,
                kind: StageKind::Draw,
                targets: TargetSet { color: vec![TargetRef::Frame(base + SMALL)], depth: None, inputs: Vec::new() },
                select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
                entry: HOLOGRAM_CURVE,
                ..StageDesc::default()
            });
            continue;
        }
        let Some(name) = hologram_stage_name(stage.name) else { continue };
        stage.name = name;
        if name == "halo4 hologram bloom downsample"
            && let Some(first) = stage.targets.inputs.first_mut()
        {
            *first = surface;
        }
        if let StageKind::FullScreen(id) = stage.kind
            && let Some(shader) = object.shaders.iter().find(|known| known.id() == id)
            && !chain.shaders.iter().any(|known| known.id() == id)
        {
            chain.shaders.push(shader.clone());
        }
        chain.stages.push(stage);
    }
    chain
}

/// What the combine reads of the hologram bloom: `small`.
pub fn hologram_bloom_result(base: u32) -> TargetRef {
    TargetRef::Frame(base + SMALL)
}

/// The surfaces are sampled bilinear and clamped (`Sampling::LINEAR_CLAMPED`).
const SURFACE_SAMPLER: SamplerState = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };

fn wgsl_float(x: f32) -> String {
    if x.is_finite() { format!("{x:?}") } else { "0.0".to_owned() }
}

/// The curve's block: the quad's depth, then the curve's scale (`highlight,
/// inherent, self_illum, 1`: the GL preview's `scale` for pass 1).
const CURVE_BLOCK: usize = 32;

const CURVE_BLOCK_WGSL: &str = "struct HologramCurveBlock {\n    misc: vec4<f32>,\n    scale: vec4<f32>,\n}\n@group(0) @binding(0) var<uniform> block: HologramCurveBlock;\n";

/// The curve quad's vertex stage: the screen quad's corner `c` at
/// `(2c.x − 1, 1 − 2c.y)`, at the depth the block's first lane holds.
fn curve_vertex_stage() -> ShaderStage {
    let source = format!(
        "{CURVE_BLOCK_WGSL}\n@vertex\nfn vs_h4_hologram_curve(@location(0) corner: vec2<f32>) -> @builtin(position) vec4<f32> {{\n    return vec4<f32>(2.0 * corner.x - 1.0, 1.0 - 2.0 * corner.y, block.misc.x, 1.0);\n}}\n"
    );
    ShaderStage { label: "halo4 hologram curve vertex", source: StageSource::Wgsl(Arc::from(source)), entry: "vs_h4_hologram_curve".to_owned() }
}

/// `downsample_block_bloom_2x2`'s entry 4 as the GL preview's pass 1 runs it
/// with `keeps_alpha`: `temp` read bilinearly at the small surface's
/// coordinate (its size by the chain's rule from the scene's), saturated × 8
/// (`DARK_COLOR_MULTIPLIER`), alpha at most 1/32 (`default_ps` under DX11),
/// the luminance (no grading), `c · (scale.x · I + scale.z · a + scale.y)`
/// with that alpha kept (`outputIntensityInAlpha` false). The scale is the
/// block's: per frame, not in the text.
fn curve_fragment_stage() -> ShaderStage {
    let source = format!(
        r#"{CURVE_BLOCK_WGSL}
@group(1) @binding({temp}) var source: texture_2d<f32>;
@group(1) @binding({scene}) var scene: texture_2d<f32>;

fn bilinear(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {{
    let size = vec2<i32>(textureDimensions(t));
    let p = uv * vec2<f32>(size) - vec2<f32>(0.5);
    let base = floor(p);
    let f = p - base;
    let i0 = vec2<i32>(base);
    let hi = size - vec2<i32>(1);
    let a = textureLoad(t, clamp(i0, vec2<i32>(0), hi), 0);
    let b = textureLoad(t, clamp(i0 + vec2<i32>(1, 0), vec2<i32>(0), hi), 0);
    let c = textureLoad(t, clamp(i0 + vec2<i32>(0, 1), vec2<i32>(0), hi), 0);
    let d = textureLoad(t, clamp(i0 + vec2<i32>(1, 1), vec2<i32>(0), hi), 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}}

@fragment
fn fs_h4_hologram_curve(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let target_size = max(floor(vec2<f32>(textureDimensions(scene)) / {divisor} + vec2<f32>(0.5)), vec2<f32>(1.0));
    let uv = frag.xy / target_size;
    let s = bilinear(source, uv);
    let c = clamp(s.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * 8.0;
    let a = min(s.a, 1.0 / 32.0);
    let intensity = dot(c, vec3<f32>(0.3086, 0.6094, 0.0820));
    let k = block.scale.x * intensity + block.scale.z * a + block.scale.y;
    return vec4<f32>(c * k, a);
}}
"#,
        temp = texture_binding(0),
        scene = texture_binding(1),
        divisor = wgsl_float(BLOOM_DIVISORS[SMALL as usize] as f32),
    );
    ShaderStage { label: "halo4 hologram curve", source: StageSource::Wgsl(Arc::from(source)), entry: "fs_h4_hologram_curve".to_owned() }
}

/// The curve pass's interface: its block, `temp` and the scene (for its
/// size), the corner at location 0.
fn curve_interface() -> WgpuInterface {
    let names = ["source", "scene"];
    WgpuInterface {
        block: Some(UniformBlock { size: CURVE_BLOCK as u32, members: Vec::new() }),
        textures: (0..2u32).map(|k| TextureBinding { name: names[k as usize].to_owned(), kind: InterfaceTextureKind::D2, binding: texture_binding(k), sampler_slot: k }).collect(),
        samplers: (0..2u32).map(|k| SamplerBinding { slot: k, binding: sampler_binding(k) }).collect(),
        buffers: Vec::new(),
        attributes: vec![Attribute { semantic: "POSITION0".to_owned(), location: 0, ty: ValueType::Vec2 }],
        varyings: Vec::new(),
    }
}

/// No blend, no depth, no culling: a pass that replaces its target.
fn replacing_state() -> PassState {
    PassState { depth_write: false, cull: CullKey::NONE, write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4], ..PassState::default() }
}

/// `hologram_apply_callback` (X360 0x83AF4CF0): blend mode 5,
/// premultiplied (`ONE, ONE_MINUS_SRC_ALPHA` on colour and alpha), every
/// channel written, no depth test or write, nothing culled.
pub fn composite_state() -> PassState {
    let over = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: over, alpha: over })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    }
}

/// The hologram bloom's curve on its quad, its scale set each frame.
pub struct H4HologramCurve {
    vertex: ShaderStage,
    fragment: ShaderStage,
    pass: PassRef,
    textures: Vec<MaterialTexture>,
    scale: Mutex<[f32; 4]>,
}

impl H4HologramCurve {
    /// Reading the chain's `temp` (frame target `base + 0`).
    pub fn new(base: u32) -> Self {
        let vertex = curve_vertex_stage();
        let fragment = curve_fragment_stage();
        let pass = PassRef { vertex: vertex.id(), fragment: Some(fragment.id()), layout: screen_layout().id(), interface: Some(Arc::new(curve_interface())), state: replacing_state() };
        let textures = vec![MaterialTexture::frame(TargetRef::Frame(base + TEMP), SamplerState::point_clamp()), MaterialTexture::frame(TargetRef::Hdr, SamplerState::point_clamp())];
        Self { vertex, fragment, pass, textures, scale: Mutex::new([HOLOGRAM_BLOOM.highlight, HOLOGRAM_BLOOM.inherent, HOLOGRAM_BLOOM.self_illum, 1.0]) }
    }

    /// `H4BloomSettings::hologram(bloom_scale)`'s curve: the highlight and
    /// inherent bloom scaled by `GetHologramBloomIntensityScale`.
    pub fn set_bloom_scale(&self, bloom_scale: f32) {
        *self.scale.lock().unwrap_or_else(PoisonError::into_inner) = [HOLOGRAM_BLOOM.highlight * bloom_scale, HOLOGRAM_BLOOM.inherent * bloom_scale, HOLOGRAM_BLOOM.self_illum, 1.0];
    }

    fn block(&self) -> Vec<u8> {
        let scale = *self.scale.lock().unwrap_or_else(PoisonError::into_inner);
        let mut bytes = vec![0u8; CURVE_BLOCK];
        for (at, value) in scale.iter().enumerate() {
            bytes[16 + at * 4..20 + at * 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }
}

impl MaterialPasses for H4HologramCurve {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == HOLOGRAM_CURVE).then(|| self.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == HOLOGRAM_CURVE { self.textures.clone() } else { Vec::new() }
    }

    /// The whole block: the quad at the far plane, then the frame's scale.
    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        let _ = draw;
        (entry == HOLOGRAM_CURVE).then(|| self.block())
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// One of the hologram's screen materials (explicit 22 or 24): its
/// `screen` pass translated from the `material_shader` its `material`
/// names, drawn on the screen quad ([`fog_quad`]), its values those the GL
/// preview's `screen_pass` sets, in its order.
pub struct H4ScreenPass {
    entry: EntryName,
    stages: Vec<ShaderStage>,
    pass: PassRef,
    textures: Vec<MaterialTexture>,
    /// Each frame's values by uniform name.
    values: Mutex<HashMap<String, Gen3Value>>,
    /// Whether it draws this frame (the hologram is on the picture).
    shown: Mutex<bool>,
    /// The composite's sort offset this frame (module doc).
    sort_offset: Mutex<f32>,
}

impl H4ScreenPass {
    /// Explicit shader `index`'s pixel `material`, the GL preview's resolve
    /// of it `screen`, answering `entry` in `state`; the textures named in
    /// `targets` are those frame targets (bilinear, clamped), the rest the
    /// material's bitmaps (`H4Holograms::uploaded`) or the fallbacks.
    #[allow(clippy::too_many_arguments)]
    fn new(
        reader: &TagReader,
        shaders: &mut H4Shaders,
        index: usize,
        screen: &H4ScreenMaterial,
        entry: EntryName,
        state: PassState,
        targets: &[(&str, TargetRef)],
        label: &'static str,
    ) -> Result<Self, String> {
        let material = h4_explicit_path(reader, index, ExplicitStage::Pixel)?;
        let shader = super::object_frame::material_shader(reader, &material)?;
        let groups = sampler_groups(&screen.textures);
        let group = |name: &str| {
            if targets.iter().any(|(known, _)| *known == name) {
                0
            } else {
                groups.iter().find(|(known, _)| known == name).map_or(0, |(_, id)| id + 1)
            }
        };
        let (stages, vertex, fragment, interface) = translated_pass_by(shaders, &shader, &shader, TechniqueRef::Place(0), ("screen", "screen"), &[], &group, label)?;
        let mut bindings: Vec<_> = interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let resolved: Vec<(MaterialTexture, bool)> = bindings
            .iter()
            .map(|binding| match targets.iter().find(|(known, _)| *known == binding.name) {
                Some((_, target)) => (MaterialTexture::frame(*target, SURFACE_SAMPLER), true),
                None => (bound_texture(&screen.textures, &binding.name, binding.kind, None), screen.textures.iter().any(|texture| texture.uniform == binding.name)),
            })
            .collect();
        let slots: Vec<u32> = bindings.iter().map(|binding| binding.sampler_slot).collect();
        let owned: Vec<(SamplerState, bool)> = resolved.iter().map(|(texture, real)| (texture.sampler, *real)).collect();
        let states = super::materials::slot_states(&slots, &owned);
        let textures = resolved.into_iter().zip(states).map(|((texture, _), sampler)| MaterialTexture { sampler, ..texture }).collect();
        let pass = PassRef { vertex, fragment: Some(fragment), layout: fog_layout().id(), interface: Some(interface), state };
        Ok(Self { entry, stages, pass, textures, values: Mutex::new(HashMap::new()), shown: Mutex::new(false), sort_offset: Mutex::new(0.0) })
    }

    pub fn register(&self, cache: &mut ShaderCache) {
        for stage in &self.stages {
            cache.register(stage.clone());
        }
    }

    /// The texture names its pass binds, in binding order.
    pub fn texture_names(&self) -> Vec<String> {
        let mut bindings: Vec<_> = self.pass.interface.iter().flat_map(|interface| interface.textures.iter()).collect();
        bindings.sort_by_key(|binding| binding.binding);
        bindings.into_iter().map(|binding| binding.name.clone()).collect()
    }

    /// Every uniform its pass reads, by name.
    fn uniform_names(&self) -> Vec<String> {
        self.pass.interface.iter().filter_map(|interface| interface.block.as_ref()).flat_map(|block| block.members.iter().map(|member| member.name.clone())).collect()
    }

    /// This frame's values (`screen_pass`'s order): `engine` first, then the
    /// frame's (`h4_frame_values`), then the material's functions on
    /// `owner`'s values (`draw_values` for the lit draw, at rest), then its
    /// bake.
    fn bake(&self, frame: &ModelGpuFrame, size: [i32; 2], screen: &H4ScreenMaterial, owner: u8, engine: &[(&str, Gen3Value)]) {
        let drawn = DrawnObject { values: frame.function_values_of_object(owner), time: frame.time, owner };
        let node = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let functions = screen.submit.draw_values(H4Draw::Lit, &drawn, node);
        let values = self
            .uniform_names()
            .into_iter()
            .filter_map(|name| {
                let value = engine
                    .iter()
                    .find(|(known, _)| *known == name)
                    .map(|(_, value)| value.clone())
                    .or_else(|| h4_frame_values(frame, &name, size, 0.0))
                    .or_else(|| functions.get(&name).cloned())
                    .or_else(|| screen.values.get(&name).cloned())?;
                Some((name, value))
            })
            .collect();
        *self.values.lock().unwrap_or_else(PoisonError::into_inner) = values;
    }

    fn set_shown(&self, shown: bool, sort_offset: f32) {
        *self.shown.lock().unwrap_or_else(PoisonError::into_inner) = shown;
        *self.sort_offset.lock().unwrap_or_else(PoisonError::into_inner) = sort_offset;
    }

    fn block_bytes(&self) -> Vec<u8> {
        let Some(block) = self.pass.interface.as_ref().and_then(|interface| interface.block.as_ref()) else { return Vec::new() };
        let values = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            match values.get(&member.name) {
                Some(Gen3Value::FloatArray(rows)) if member.ty == ValueType::Mat4x3 => write_mat4x3(&mut bytes, member, rows),
                Some(value) => write_member(&mut bytes, member, &MemberValue::Value(value.clone())),
                None => {}
            }
        }
        bytes
    }
}

impl MaterialPasses for H4ScreenPass {
    /// None while the hologram is off the picture (`generate_holograms`
    /// gives up, and nothing is composited).
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        let shown = *self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        (entry == self.entry && shown).then(|| self.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == self.entry { self.textures.clone() } else { Vec::new() }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = draw;
        if entry == self.entry { self.block_bytes() } else { Vec::new() }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }

    fn sort_offset(&self) -> f32 {
        *self.sort_offset.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What one frame's holograms draw: the scissor, the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct HologramShown {
    pub(in crate::app::model_preview) scissor: [u32; 4],
    pub(in crate::app::model_preview) screen: HologramScreen,
}

/// The object's holograms (module doc): their frame targets from `base`,
/// the screen materials and the curve, and the instances of their quads.
pub struct H4ObjectHolograms {
    pub base: u32,
    post: Arc<H4HologramPost>,
    /// The object whose functions the screen materials read
    /// (`g_hologramRenderContext`, the first hologram part's).
    pub owner: u8,
    pub curve: Arc<H4HologramCurve>,
    pub combine: Arc<H4ScreenPass>,
    pub composite: Arc<H4ScreenPass>,
    /// The quads' instances: the curve's, the combine's, the composite's.
    pub instances: [u32; 3],
    shown: Mutex<Option<HologramShown>>,
}

/// `generate_holograms`' screen for `frame` at `size`: the sphere
/// (`hologram_sphere`), the window it maps to (GL's pixels and the view
/// depth), the lens from how far one unit up the view at the centre's depth
/// reaches on the picture, whether the eye is inside the sphere's box; then
/// `hologram_screen`, and the centre's depth along the view.
pub(in crate::app::model_preview) fn screen_of(frame: &ModelGpuFrame, size: [i32; 2]) -> Option<(HologramScreen, f32)> {
    let (center, radius) = hologram_sphere(frame);
    let view = camera_view_frame(&frame.camera);
    let along = |point: [f32; 3]| -> f32 { (0..3).map(|axis| (point[axis] - view.eye[axis]) * view.forward[axis]).sum() };
    let window = |point: [f32; 3]| {
        let clip = clip_position(&frame.camera, point);
        let depth = along(point);
        (clip[3] > 1e-4 && depth > 1e-4).then(|| {
            let ndc = [clip[0] / clip[3], clip[1] / clip[3]];
            ([(ndc[0] * 0.5 + 0.5) * size[0] as f32, (ndc[1] * 0.5 + 0.5) * size[1] as f32], depth)
        })
    };
    let depth = along(center);
    let ahead: [f32; 3] = std::array::from_fn(|axis| view.eye[axis] + view.forward[axis] * depth.max(1e-3));
    let raised: [f32; 3] = std::array::from_fn(|axis| ahead[axis] + view.up[axis]);
    let reach = |point| {
        let clip = clip_position(&frame.camera, point);
        clip[1] / clip[3].max(1e-6)
    };
    let ndc = (reach(raised) - reach(ahead)).abs().max(1e-6);
    let vertical_fov = 2.0 * (1.0 / (depth.max(1e-3) * ndc)).atan();
    let inside = (0..3).all(|axis| (view.eye[axis] - center[axis]).abs() <= radius);
    let screen = hologram_screen(center, radius, window, HologramCamera { right: view.right, up: view.up, inside, vertical_fov, size })?;
    Some((screen, depth))
}

impl H4ObjectHolograms {
    /// The holograms of `frame`'s visible batches whose scene materials
    /// `materials` built as holograms (`H4Material::hologram`, by preview
    /// material), their targets from frame target `base`: the screen
    /// materials of the first's post, the curve, and their quads added to
    /// `scene`. `None` with the reason in `notes`.
    pub(in crate::app::model_preview) fn attach(
        source: &TagSource,
        frame: &ModelGpuFrame,
        scene: &mut Scene,
        shaders: &mut H4Shaders,
        base: u32,
        holograms: &[usize],
        notes: &mut Vec<String>,
    ) -> Option<Self> {
        let textures = frame.textures.as_ref()?;
        // `holograms.first()`: the first visible batch drawn as a hologram.
        let first = frame.visible_batches.iter().filter_map(|&batch| frame.preview.batches.get(batch)).map(|batch| usize::from(batch.material_index)).find(|index| holograms.contains(index))?;
        let gen3 = textures.get(first).and_then(|resolved| resolved.gen3.clone())?;
        if !draws_as_hologram(&gen3) {
            return None;
        }
        let post = Arc::clone(gen3.h4()?.post()?);
        let owner = frame.preview.materials.get(first).map_or(0, |material| material.object);
        let reader = TagReader::new(source);
        let at = |k: u32| TargetRef::Frame(base + k);
        let combine = H4ScreenPass::new(
            &reader,
            shaders,
            POSTPROCESS_HOLOGRAM,
            &post.combine,
            HOLOGRAM_COMBINE,
            replacing_state(),
            &[("ps_surface_sampler_texture", at(SURFACE)), ("ps_bloom_sampler_texture", hologram_bloom_result(base + BLOOM))],
            "halo4 hologram combine",
        );
        let composite = H4ScreenPass::new(&reader, shaders, HOLOGRAM_COMPOSITE, &post.composite, LIT, composite_state(), &[("source_samplerTexture", at(COMBINED))], "halo4 hologram composite");
        let (combine, composite) = match (combine, composite) {
            (Ok(combine), Ok(composite)) => (Arc::new(combine), Arc::new(composite)),
            (combine, composite) => {
                notes.push(format!("holograms: a screen material did not translate: {:?} {:?}", combine.err(), composite.err()));
                return None;
            }
        };
        let curve = Arc::new(H4HologramCurve::new(base + BLOOM));
        let first_material = scene.materials.len() as u32;
        scene.materials.push(MaterialEntry { passes: curve.clone() });
        scene.materials.push(MaterialEntry { passes: combine.clone() });
        scene.materials.push(MaterialEntry { passes: composite.clone() });
        let first_mesh = scene.meshes.len() as u32;
        scene.meshes.push(MeshEntry { desc: screen_quad(&[MaterialId(first_material)]) });
        scene.meshes.push(MeshEntry { desc: fog_quad(&[MaterialId(first_material + 1)]) });
        // The composite sorts among the transparents (module doc).
        let mut composite_quad = fog_quad(&[MaterialId(first_material + 2)]);
        for part in &mut composite_quad.parts {
            part.kind = PartKind::Transparent;
            part.sort = None;
        }
        scene.meshes.push(MeshEntry { desc: composite_quad });
        let first_instance = scene.instances.len() as u32;
        scene.instances.push(screen_instance(MeshId(first_mesh)));
        scene.instances.push(screen_instance(MeshId(first_mesh + 1)));
        scene.instances.push(Instance { tags: DrawableTags::OBJECT, ..screen_instance(MeshId(first_mesh + 2)) });
        notes.push(format!("holograms: {} hologram materials, screen passes {:?} / {:?}", holograms.len(), combine.texture_names(), composite.texture_names()));
        Some(Self { base, post, owner, curve, combine, composite, instances: [first_instance, first_instance + 1, first_instance + 2], shown: Mutex::new(None) })
    }

    pub fn register(&self, cache: &mut ShaderCache) {
        cache.register(self.curve.vertex.clone());
        cache.register(self.curve.fragment.clone());
        self.combine.register(cache);
        self.composite.register(cache);
    }

    /// This frame's screen, if the holograms are on the picture.
    pub(in crate::app::model_preview) fn shown(&self) -> Option<HologramShown> {
        *self.shown.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `frame` drawn at `pixels`: the screen, the curve's scale, the screen
    /// materials' values, and the composite's place among the transparents.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, pixels: [u32; 2]) {
        let size = pixels.map(|side| side as i32);
        let made = screen_of(frame, size);
        let shown = made.map(|(screen, _)| HologramShown { scissor: scissor_of(screen.crop), screen });
        *self.shown.lock().unwrap_or_else(PoisonError::into_inner) = shown;
        let Some((screen, _)) = made else {
            self.combine.set_shown(false, 0.0);
            self.composite.set_shown(false, 0.0);
            return;
        };
        self.curve.set_bloom_scale(screen.bloom_scale);
        let [width, height] = size.map(|side| side as f32);
        let combine_engine = [
            ("ps_player_window_constants", Gen3Value::Floats([width, height, 1.0 / width, 1.0 / height])),
            ("ps_material_generic_parameters", Gen3Value::FloatArray(vec![screen.coverage, screen.texcoords, [0.0; 4], [0.0; 4]])),
            ("ps_filmic_tone_curve_params", Gen3Value::FloatArray(IDENTITY_CURVE.map(|value| [value; 4]).to_vec())),
        ];
        self.combine.bake(frame, size, &self.post.combine, self.owner, &combine_engine);
        let composite_engine = [
            ("ps_filmic_tone_curve_params", Gen3Value::FloatArray(h4_filmic_params(H4_FILMIC_CURVE, true).map(|value| [value; 4]).to_vec())),
            ("ps_material_blend_constant", Gen3Value::Floats([0.0; 4])),
        ];
        self.composite.bake(frame, size, &self.post.composite, self.owner, &composite_engine);
        // The quad's sort point is the origin; the offset moves it to the
        // sphere's centre along the executor's view (`SortKey::new`).
        let (center, _) = hologram_sphere(frame);
        let forward = View::of_orbit(&frame.camera, pixels).forward;
        let offset: f32 = (0..3).map(|axis| forward[axis] * center[axis]).sum();
        self.combine.set_shown(true, 0.0);
        self.composite.set_shown(true, offset);
    }

    /// The generate's stages for this frame (module doc), or none while the
    /// holograms are off the picture: the depth copy, passes 0 and 2, the
    /// bloom, pass 3 and the combine.
    pub fn stages(&self) -> Vec<StageDesc> {
        match self.shown() {
            Some(shown) => hologram_stages(self.base, shown.scissor),
            None => Vec::new(),
        }
    }

    /// The bloom chain's full-screen shaders, for the frame to register.
    pub fn shaders(&self) -> Vec<ShaderStage> {
        hologram_bloom_chain(self.base + BLOOM, TargetRef::Frame(self.base + SURFACE)).shaders
    }
}

/// The generate's stages from frame target `base`, the mesh passes cut to
/// `scissor` (module doc).
pub fn hologram_stages(base: u32, scissor: [u32; 4]) -> Vec<StageDesc> {
    let at = |k: u32| TargetRef::Frame(base + k);
    let surface = TargetSet { color: vec![at(SURFACE)], depth: Some(at(DEPTH)), inputs: Vec::new() };
    let hologram_parts = Select { tags: DrawableTags::OBJECT, pass: PassFilter::All };
    // The parts' own order: a hologram part has no sort point, so every
    // key ties and the stable sort keeps them as the mesh holds them.
    let pass = |name: &'static str, entry: EntryName, clear: Option<ClearValues>| StageDesc {
        name,
        kind: StageKind::Draw,
        targets: surface.clone(),
        clear,
        select: hologram_parts,
        entry,
        order: DrawOrder::BackToFront,
        scissor: Some(scissor),
        ..StageDesc::default()
    };
    let mut stages = vec![
        StageDesc { name: COPY_STAGE, kind: StageKind::Copy { from: TargetRef::Depth.index(), to: at(DEPTH).index() }, ..StageDesc::default() },
        // The colour cleared to nothing (whole: GL clears before its scissor).
        pass(OPAQUE_STAGE, HOLOGRAM_OPAQUE, Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None })),
        pass(BLEND_STAGE, HOLOGRAM_BLEND, None),
    ];
    stages.extend(hologram_bloom_chain(base + BLOOM, at(SURFACE)).stages);
    stages.push(pass(POST_BLOOM_STAGE, HOLOGRAM_POST_BLOOM, None));
    stages.push(StageDesc {
        name: COMBINE_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![at(COMBINED)], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
        select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
        entry: HOLOGRAM_COMBINE,
        scissor: Some(scissor),
        ..StageDesc::default()
    });
    stages
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wgsl_of(stage: &ShaderStage) -> &str {
        let StageSource::Wgsl(text) = &stage.source else { panic!("a WGSL stage") };
        text
    }

    fn validates(stage: &ShaderStage) {
        let text = wgsl_of(stage);
        let module = naga::front::wgsl::parse_str(text).unwrap_or_else(|e| panic!("{}: {}", stage.label, e.emit_to_string(text)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("{}: {e:?}", stage.label));
    }

    /// The constants are the GL preview's hologram camera fx at distance
    /// scale 1 (its fields are its module's own, so its `Debug` text is
    /// compared; the control: another intensity reads differently).
    #[test]
    fn the_hologram_bloom_is_the_gl_previews() {
        let gl = format!("{:?}", crate::app::model_preview::h4::bloom_settings::H4BloomSettings::hologram(1.0));
        let s = HOLOGRAM_BLOOM;
        let c = |k: usize| format!("[{:?}, {:?}, {:?}]", s.colors[k][0], s.colors[k][1], s.colors[k][2]);
        let wanted = format!(
            "highlight: {:?}, inherent: {:?}, self_illum: {:?}, intensity: {:?}, large: {}, medium: {}, small: {}, hologram: true",
            s.highlight,
            s.inherent,
            s.self_illum,
            s.intensity,
            c(0),
            c(1),
            c(2)
        );
        assert!(gl.contains(&wanted), "{gl} / {wanted}");
        assert!(!gl.contains(&wanted.replace("intensity: 0.7", "intensity: 0.8")));
    }

    /// The chain: the object chain's order under the holograms' own names
    /// (none taken for the view bloom's: the control, the object chain's
    /// are), the downsample reading the surface, the curve a draw of the
    /// holograms' quad (not the view curve's tags), the last `kernel_5`
    /// gone, the result `small`; every full-screen stage's shader is listed
    /// and validates.
    #[test]
    fn the_hologram_chain_reads_the_surface_and_ends_before_its_last_kernel() {
        use super::super::bloom::is_bloom_stage;
        use super::super::object_bloom::BLOOM_CURVE_TAGS;
        let chain = hologram_bloom_chain(20, TargetRef::Frame(17));
        let object = h4_object_bloom_chain(&HOLOGRAM_BLOOM, 20, true);
        assert_eq!(chain.stages.len(), object.stages.len() - 1);
        assert!(chain.stages.iter().all(|stage| !is_bloom_stage(stage.name)), "{:?}", chain.stages.iter().map(|s| s.name).collect::<Vec<_>>());
        assert!(object.stages.iter().all(|stage| is_bloom_stage(stage.name)));
        let downsample = &chain.stages[0];
        assert_eq!(downsample.name, "halo4 hologram bloom downsample");
        assert_eq!(downsample.targets.inputs, [TargetRef::Frame(17), TargetRef::Hdr]);
        let curve = chain.stages.iter().find(|stage| stage.name == CURVE_STAGE).expect("the curve");
        assert!(matches!(curve.kind, StageKind::Draw));
        assert_eq!((curve.entry, curve.select.tags), (HOLOGRAM_CURVE, DrawableTags::SCREEN));
        assert!(!curve.select.tags.intersects(BLOOM_CURVE_TAGS));
        assert_eq!(curve.targets.color, [TargetRef::Frame(21)]);
        let last = chain.stages.last().expect("stages");
        assert_eq!(last.name, "halo4 hologram bloom small across");
        assert_eq!(last.targets.color, [hologram_bloom_result(20)]);
        for stage in &chain.stages {
            if let StageKind::FullScreen(id) = stage.kind {
                let shader = chain.shaders.iter().find(|s| s.id() == id).unwrap_or_else(|| panic!("{} has no shader", stage.name));
                validates(shader);
            }
        }
    }

    /// The curve's per-frame scale lives in its block: two distances give
    /// two blocks (the control) and one pipeline (the same stages and
    /// pass); the stages validate and read the block's scale and keep the
    /// source's alpha.
    #[test]
    fn the_hologram_curve_takes_its_scale_from_the_block() {
        let curve = H4HologramCurve::new(3);
        let (vertex, fragment) = (curve.pass.vertex, curve.pass.fragment);
        curve.set_bloom_scale(1.0);
        let near = curve.block();
        curve.set_bloom_scale(4.0);
        let far = curve.block();
        assert_ne!(near, far);
        let lane = |bytes: &[u8], k: usize| f32::from_le_bytes(bytes[16 + 4 * k..20 + 4 * k].try_into().unwrap());
        assert!((lane(&far, 0) - 0.4).abs() < 1e-6 && lane(&far, 3) == 1.0);
        assert_eq!(lane(&near, 0), HOLOGRAM_BLOOM.highlight);
        assert_eq!((curve.pass.vertex, curve.pass.fragment), (vertex, fragment));
        let again = H4HologramCurve::new(3);
        assert_eq!((again.pass.vertex, again.pass.fragment, again.pass.layout, again.pass.state), (vertex, fragment, curve.pass.layout, curve.pass.state.clone()), "the pass does not follow the scale");
        validates(&curve.vertex);
        validates(&curve.fragment);
        let text = wgsl_of(&curve.fragment);
        assert!(text.contains("block.scale.x * intensity") && text.contains("vec4<f32>(c * k, a)"), "{text}");
        assert_eq!(curve.textures[0].frame_target(), Some(TargetRef::Frame(3)));
    }

    /// The generate's stages: the depth copy from the scene's depth into the
    /// holograms' own, passes 0 and 2 into the surface over that depth, cut
    /// to the scissor, the colour cleared once; the bloom; pass 3; the
    /// combine into its own surface, cleared, cut too. The chain is not cut
    /// (the control: GL disables the scissor for it).
    #[test]
    fn the_generate_runs_in_the_gl_previews_order() {
        let stages = hologram_stages(10, [4, 5, 60, 70]);
        let names: Vec<_> = stages.iter().map(|stage| stage.name).collect();
        assert_eq!(&names[..3], [COPY_STAGE, OPAQUE_STAGE, BLEND_STAGE]);
        assert_eq!(&names[names.len() - 2..], [POST_BLOOM_STAGE, COMBINE_STAGE]);
        assert!(matches!(stages[0].kind, StageKind::Copy { from, to } if from == TargetRef::Depth.index() && to == TargetRef::Frame(11).index()));
        for stage in [&stages[1], &stages[2], &stages[stages.len() - 2]] {
            assert_eq!(stage.targets.color, [TargetRef::Frame(10)]);
            assert_eq!(stage.targets.depth, Some(TargetRef::Frame(11)));
            assert_eq!(stage.scissor, Some([4, 5, 60, 70]));
            assert_eq!(stage.select.tags, DrawableTags::OBJECT);
        }
        assert!(stages[1].clear.is_some_and(|clear| clear.color == Some([0.0; 4]) && clear.depth.is_none()));
        assert!(stages[2].clear.is_none());
        let combine = stages.last().unwrap();
        assert_eq!((combine.entry, combine.targets.color.clone(), combine.targets.depth), (HOLOGRAM_COMBINE, vec![TargetRef::Frame(12)], None));
        assert_eq!(combine.scissor, Some([4, 5, 60, 70]));
        assert!(stages.iter().filter(|stage| stage.name.starts_with("halo4 hologram bloom")).all(|stage| stage.scissor.is_none()));
        assert_eq!(hologram_targets().len() as u32, TARGET_COUNT);
        assert_eq!(hologram_targets()[DEPTH as usize].format, DEPTH_FORMAT);
    }

    /// The GL crop is the scissor as it is (the object frame's rows are
    /// GL's); a crop past the left or bottom edge is held to it. The
    /// control: an upright frame's rule (`y = H − y1`) gives another box.
    #[test]
    fn the_crop_is_the_scissor_in_the_object_frames_rows() {
        assert_eq!(scissor_of([10, 20, 110, 70]), [10, 20, 100, 50]);
        assert_eq!(scissor_of([-3, -1, 5, 6]), [0, 0, 5, 6]);
        let upright = [10, 360 - 70, 100, 50];
        assert_ne!(scissor_of([10, 20, 110, 70]), upright);
    }

    /// The composite is premultiplied over the light with no depth test.
    #[test]
    fn the_composite_is_premultiplied_without_depth() {
        let state = composite_state();
        let blend = state.blend[0].state().expect("a blend");
        assert_eq!((blend.color.src_factor, blend.color.dst_factor), (wgpu::BlendFactor::One, wgpu::BlendFactor::OneMinusSrcAlpha));
        assert_eq!(blend.color, blend.alpha);
        assert_eq!(state.depth_compare.function(), wgpu::CompareFunction::Always);
        assert!(!state.depth_write);
        assert!(replacing_state().blend[0].state().is_none());
    }

    /// With `BLAM_TEST_H4EK`: both screen materials' passes translate and
    /// validate in naga, and bind the targets under the names the GL
    /// preview binds them by (the control: the composite binds no bloom).
    #[test]
    fn the_hologram_screen_passes_validate_and_name_their_targets() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("the_hologram_screen_passes_validate_and_name_their_targets: kit skipped (no Halo 4 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let mut shaders = H4Shaders::new(&source);
        let mut checked = 0;
        for (index, label, wanted) in [(POSTPROCESS_HOLOGRAM, "combine", vec!["ps_surface_sampler_texture", "ps_bloom_sampler_texture"]), (HOLOGRAM_COMPOSITE, "composite", vec!["source_samplerTexture"])] {
            let material = h4_explicit_path(&reader, index, ExplicitStage::Pixel).expect("the explicit material");
            let shader = super::super::object_frame::material_shader(&reader, &material).expect("its shader");
            let (stages, ..) = translated_pass_by(&mut shaders, &shader, &shader, TechniqueRef::Place(0), ("screen", "screen"), &[], &|_| 0, "test").unwrap_or_else(|why| panic!("{label}: {why}"));
            for stage in &stages {
                let StageSource::Glsl { source, fragment } = &stage.source else { panic!("a GLSL stage") };
                naga_check(source, if *fragment { Stage::Pixel } else { Stage::Vertex }).unwrap_or_else(|why| panic!("{label}: {why}"));
                checked += 1;
            }
            let text: String = stages.iter().map(|stage| match &stage.source {
                StageSource::Glsl { source, .. } => source.to_string(),
                StageSource::Wgsl(source) => source.to_string(),
            }).collect();
            for name in &wanted {
                assert!(text.contains(name), "{label} binds no {name}");
            }
            if index == HOLOGRAM_COMPOSITE {
                assert!(!text.contains("ps_bloom_sampler_texture"));
            }
        }
        eprintln!("NOTE hologram screen passes: {checked} stages valid");
        assert_eq!(checked, 4);
    }
}
