//! Halo 4's volumetric light shafts on the wgpu renderer (package W1c;
//! 1-h4 §5.6): `c_screen_postprocess::RenderLightShaftBuffer` (M
//! `0x1408BD370`, decompiled), the engine rule and constants in
//! `blam_sim::sky_atm::light_shafts_halo4`.
//!
//! Three passes on the screen quad, each a translated explicit shader:
//!
//! | # | Pass | From → to |
//! |---|---|---|
//! | 1 | 209 (`globals\materials\light_shafts` → `volumetric_light_shafts`) entry 0, the near mask | accumulation (+ depth) → temp (½) |
//! | 2 | 159 `downsample_block_bloom_2x2` entry 3 (luminance in alpha) | temp → temp2 (¼) |
//! | 3 | 209 entry 1, the march toward the sun | temp2 → shafts (¼) |
//!
//! The surfaces (MCC table `0x1424A6000`: `aux_volumetric_light_shafts_temp`,
//! `_temp2` R16G16B16A16_UNORM, the result R8G8B8A8) are RGBA16F here for the
//! two temps (UNORM16 needs a device feature; pass 2 saturates its colour
//! anyway). The bloom then adds the result: `postprocess_bloom_buffer` (M
//! `0x1408BF920`) runs explicit 10 entry 1 (`add_three_ps`, `+ 1 · shafts`)
//! for the small add, which [`shafted_small_add`] puts in place of the
//! chain's binary add for a view whose shafts ran.
//!
//! The material's parameters: `shaft_intensity` 1, `masked_intensity` 0.55,
//! `mask_map` `tight_mono_noise` at scale 2 (`mask_map_transform` (2, 2, 0,
//! `mask_map_offset_v`) `[inferred: a bitmap parameter's real is its
//! uniform scale]`).

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::sky_atm::atmosphere_fog_halo4::Halo4Atmosphere;
use blam_sim::sky_atm::light_shafts_halo4::{Halo4LightShaftConstants, Halo4LightShaftSource, halo4_light_shaft_constants, halo4_light_shaft_source};
use blam_sim::sky_atm::patchy_fog_halo4::{Halo4LightShaft, Halo4PatchyFogLevel};
use blam_tags::math::RealPoint3d;

use super::bloom::{H4BloomLayer, H4BloomSettings};
use super::decorators::{TechniqueRef, share_slot_samplers, translated_pass_by};
use super::fog::fog_layout;
use super::level_frame::{BILINEAR_CLAMP, H4Exposure, h4_level_frame_value};
use super::shaders::H4Shaders;
use blam_sim::tag_files::tag_fields::elements;
use blam_sim::render_methods::render_method_types::Gen3Value;
use blam_shade::shader_compiler::material_shader_halo4::ExplicitStage;
use crate::app::model_preview::h4::materials::shaders::h4_explicit_path;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_render::render::views::render_player_view::BitmapSource;
use blam_render::render::views::render_player_view::constant_texture;
use blam_render::render_methods::render_method_submit::MemberValue;
use blam_render::render_methods::render_method_submit::write_member;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;
use blam_shade::interface::{TextureKind as InterfaceTextureKind, WgpuInterface};
use crate::core::source::TagSource;

/// `volumetric_light_shafts`' and the bloom downsample's places in
/// `rasterizer_globals.explicit shaders`.
pub const LIGHT_SHAFTS_EXPLICIT: usize = 209;
pub const BLOOM_DOWNSAMPLE_EXPLICIT: usize = 159;

pub const SHAFT_EXTRACT: EntryName = EntryName("halo4_shaft_extract");
pub const SHAFT_DOWNSAMPLE: EntryName = EntryName("halo4_shaft_downsample");
pub const SHAFT_MARCH: EntryName = EntryName("halo4_shaft_march");

/// The three surfaces: temp (½), temp2 (¼), the result (¼), as `game`
/// makes them. H2AMP's surface table (halo2a_tag_test `0x1424A74D8`, 88-byte
/// rows, the format at +24) makes all three (47, 48, 49) R8G8B8A8_UNORM
/// (28), so the extract's average and the downsample's luminance (alpha,
/// what the march reads) clamp to [0, 1] in 8 bits. Halo 4's table
/// (halo4_tag_test `0x1424A6008`) makes the two temps R16G16B16A16_UNORM
/// (11): Rgba16Unorm where the device has `TEXTURE_FORMAT_16BIT_NORM`
/// ([`Gpu::unorm16_targets`](blam_render::rasterizer::Gpu::unorm16_targets)).
pub fn shaft_targets(game: crate::core::game::GameId) -> Vec<TargetDesc> {
    shaft_targets_for(game, blam_render::rasterizer::Gpu::unorm16_targets())
}

/// [`shaft_targets`] with the device's UNORM16 support given. Without it,
/// Halo 4's temps fall back to Rgba8Unorm: the same clamp to [0, 1] in the
/// write, at 8 bits where the game keeps 16 (a precision difference only on
/// such devices).
pub fn shaft_targets_for(game: crate::core::game::GameId, unorm16: bool) -> Vec<TargetDesc> {
    let temp = if game != crate::core::game::GameId::Halo2Amp && unorm16 { wgpu::TextureFormat::Rgba16Unorm } else { wgpu::TextureFormat::Rgba8Unorm };
    vec![
        TargetDesc::divided("aux_volumetric_light_shafts_temp", temp, 2),
        TargetDesc::divided("aux_volumetric_light_shafts_temp2", temp, 4),
        TargetDesc::divided("aux_volumetric_light_shafts", wgpu::TextureFormat::Rgba8Unorm, 4),
    ]
}

/// The result surface, the shafts' targets starting at frame target `base`.
pub fn shaft_result(base: u32) -> TargetRef {
    TargetRef::Frame(base + 2)
}

/// The sampler groups: the depth, the source, the mask map, the rest.
pub fn shaft_sampler_group(name: &str) -> u32 {
    if name.contains("depth") {
        0
    } else if name.contains("source") || name.contains("surface") {
        1
    } else if name.contains("mask_map") {
        2
    } else {
        3
    }
}

/// `side / divisor` as the executor sizes a divided target.
fn divided([w, h]: [u32; 2], divisor: u32) -> [f32; 2] {
    [w, h].map(|side| ((side as f32 / divisor as f32 + 0.5).floor()).max(1.0))
}

/// The screen position of `eye + direction` in the march's texcoords; `None`
/// behind the camera. The source's `ps_screen_sun_pos` is the window's (v
/// down) and the march walks from the quad's texcoord toward it. Here every
/// stage's y is turned over (the top of the view on the last row) and
/// [`fog_quad`](super::fog::fog_quad)'s texcoord v is the stored row's,
/// `(1 + y) / 2` of the unturned corner: 1 at the top of the view. So the
/// sun's v is `(1 + y) / 2` too; the window's `(1 − y) / 2` walked every
/// shaft toward the sun mirrored top to bottom (z11_valhalla: the near
/// mountains below the sun's mirror masked a wedge out of the sky).
pub fn sun_uv(view: &View, direction: [f32; 3]) -> Option<[f32; 2]> {
    let p = view.position;
    let clip = view.clip([p[0] + direction[0], p[1] + direction[1], p[2] + direction[2]]);
    if clip[3] <= 1e-6 {
        return None;
    }
    Some([clip[0] / clip[3] * 0.5 + 0.5, 0.5 + clip[1] / clip[3] * 0.5])
}

/// The stored depth `distance` ahead (the near mask's threshold).
pub fn depth_ahead(view: &View, distance: f32) -> f32 {
    let p = view.position;
    let f = view.forward;
    let clip = view.clip([p[0] + distance * f[0], p[1] + distance * f[1], p[2] + distance * f[2]]);
    if clip[3].abs() > 1e-12 { clip[2] / clip[3] } else { 0.0 }
}

/// Which of the three a pass is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaftPassKind {
    Extract,
    Downsample,
    March,
}

/// The material's own parameters (module doc).
#[derive(Debug, Clone, Default)]
pub struct ShaftMaterial {
    pub shaft_intensity: f32,
    pub masked_intensity: f32,
    pub mask_map: Option<String>,
    pub mask_map_transform: [f32; 4],
}

/// Explicit 209's material (`globals\materials\light_shafts`): its shader's
/// path and parameters.
pub fn shaft_material(reader: &TagReader) -> Result<(String, ShaftMaterial), String> {
    let path = h4_explicit_path(reader, LIGHT_SHAFTS_EXPLICIT, ExplicitStage::Pixel)?;
    let tag = reader.load(&path, "material", *b"mat ").map_err(|e| format!("{path}: {e}"))?;
    let shader = blam_tags::material::Material::from_tag(&tag).shader;
    if shader.is_empty() {
        return Err(format!("{path} names no material shader"));
    }
    let mut out = ShaftMaterial { shaft_intensity: 1.4, masked_intensity: 0.5, mask_map: None, mask_map_transform: [1.0, 1.0, 0.0, 0.0] };
    for e in elements(tag.root(), "material parameters") {
        let name = e.read_string_id("parameter name").unwrap_or_default();
        let real = e.read_real("real").unwrap_or(0.0);
        match name.as_str() {
            "shaft_intensity" => out.shaft_intensity = real,
            "masked_intensity" => out.masked_intensity = real,
            "mask_map" => {
                out.mask_map = e.read_tag_ref_path("bitmap").filter(|p| !p.is_empty());
                let scale = if real != 0.0 { real } else { 1.0 };
                out.mask_map_transform[0] = scale;
                out.mask_map_transform[1] = scale;
            }
            "mask_map_offset_v" => out.mask_map_transform[3] = real,
            _ => {}
        }
    }
    Ok((shader, out))
}

/// This view's values for a pass.
#[derive(Debug, Clone, Copy)]
struct ShaftView {
    constants: Halo4LightShaftConstants,
    near_mask_depth: f32,
}

/// One pass as a material on the screen quad.
pub struct H4ShaftPass {
    kind: ShaftPassKind,
    entry: EntryName,
    stages: Vec<ShaderStage>,
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    /// The texture the source sampler reads (temp, temp2 or the HDR).
    source: TargetRef,
    mask_map: Option<MaterialTexture>,
    material: ShaftMaterial,
    view: Mutex<Option<ShaftView>>,
    exposure: Arc<H4Exposure>,
}

impl H4ShaftPass {
    /// Pass `kind` reading `source`, its targets from frame target `base`.
    pub fn new(shaders: &mut H4Shaders, tag_source: &TagSource, kind: ShaftPassKind, base: u32) -> Result<Self, String> {
        let reader = TagReader::new(tag_source);
        let (path, technique, material) = match kind {
            ShaftPassKind::Downsample => (h4_explicit_path(&reader, BLOOM_DOWNSAMPLE_EXPLICIT, ExplicitStage::Pixel)?, 3, ShaftMaterial::default()),
            ShaftPassKind::Extract => {
                let (path, material) = shaft_material(&reader)?;
                (path, 0, material)
            }
            ShaftPassKind::March => {
                let (path, material) = shaft_material(&reader)?;
                (path, 1, material)
            }
        };
        let (stages, vertex, fragment, interface) = translated_pass_by(shaders, &path, &path, TechniqueRef::Place(technique), ("screen", "screen"), &[], &shaft_sampler_group, "halo4 light shafts")?;
        let state = PassState { depth_write: false, cull: CullKey::NONE, write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4], ..PassState::default() };
        let pass = PassRef { vertex, fragment: Some(fragment), layout: fog_layout().id(), interface: Some(interface.clone()), state };
        let (entry, source) = match kind {
            ShaftPassKind::Extract => (SHAFT_EXTRACT, TargetRef::Hdr),
            ShaftPassKind::Downsample => (SHAFT_DOWNSAMPLE, TargetRef::Frame(base)),
            ShaftPassKind::March => (SHAFT_MARCH, TargetRef::Frame(base + 1)),
        };
        let sampler = SamplerState { filter: Filter::Bilinear, ..SamplerState::wrap() };
        let mask_map = match kind {
            ShaftPassKind::March => material.mask_map.clone().map(|path| BitmapSource { source: tag_source.clone(), path, image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler)),
            _ => None,
        };
        Ok(Self { kind, entry, stages, pass, interface, source, mask_map, material, view: Mutex::new(None), exposure: Arc::new(H4Exposure::preview()) })
    }

    /// The pass reading the level's shared view exposure.
    #[must_use]
    pub fn with_exposure(mut self, exposure: Arc<H4Exposure>) -> Self {
        self.exposure = exposure;
        self
    }

    fn set(&self, view: ShaftView) {
        *self.view.lock().unwrap_or_else(PoisonError::into_inner) = Some(view);
    }

    /// The block at scene size `size` (the explicit's `PostProcessPS`,
    /// `VolumetricLightShafts*`, the material's parameters, the level's
    /// frame values).
    pub fn block(&self, size: [u32; 2]) -> Vec<u8> {
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        let held = *self.view.lock().unwrap_or_else(PoisonError::into_inner);
        let target = match self.kind {
            ShaftPassKind::Extract => divided(size, 2),
            _ => divided(size, 4),
        };
        let one = |x: [f32; 4]| MemberValue::Value(Gen3Value::Floats(x));
        for member in &block.members {
            let value = match (member.name.as_str(), held) {
                ("ps_pixel_size", _) => one([1.0 / target[0], 1.0 / target[1], target[0], target[1]]),
                ("ps_scale", Some(v)) if self.kind == ShaftPassKind::Extract => one([v.near_mask_depth, 0.0, 0.0, 0.0]),
                ("ps_scale", _) => one([1.0; 4]),
                ("vs_near_mask_depth", Some(v)) => one([v.near_mask_depth; 4]),
                ("ps_screen_sun_pos", Some(v)) => one(v.constants.screen_sun_pos),
                ("ps_screen_sun_col", Some(v)) => one(v.constants.screen_sun_col),
                ("ps_screen_maximum_range", Some(v)) => one(v.constants.screen_maximum_range),
                ("shaft_intensity", _) => one([self.material.shaft_intensity; 4]),
                ("masked_intensity", _) => one([self.material.masked_intensity; 4]),
                ("mask_map_transform", _) => one(self.material.mask_map_transform),
                (name, _) => match h4_level_frame_value(&self.exposure, name) {
                    Some(value) => MemberValue::Value(value),
                    None => continue,
                },
            };
            write_member(&mut bytes, member, &value);
        }
        bytes
    }
}

impl MaterialPasses for H4ShaftPass {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == self.entry).then(|| self.pass.clone())
    }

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
                name if name.contains("depth") => MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp()),
                name if name.contains("source") || name.contains("surface") => MaterialTexture::frame(self.source, BILINEAR_CLAMP),
                name if name.contains("mask_map") => self.mask_map.clone().unwrap_or_else(|| constant_texture(binding.kind, [255; 4])),
                _ => constant_texture(binding.kind, [255; 4]),
            })
            .collect();
        share_slot_samplers(&bindings, textures)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry == self.entry { self.block(draw.view.size) } else { Vec::new() }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The level's light shafts.
pub struct H4LightShafts {
    pub level: Arc<Halo4PatchyFogLevel>,
    pub atmosphere: Halo4Atmosphere,
    pub atmosphere_index: Vec<(u8, Vec<Option<u16>>)>,
    pub suns: super::patchy_fog::BspSuns,
    pub quad: u32,
    /// Extract, downsample, march.
    pub passes: [Arc<H4ShaftPass>; 3],
    /// The first of the three frame targets.
    pub base: u32,
}

impl H4LightShafts {
    /// Where the shafts stream from for an eye at `eye` in `cluster`, and
    /// the blended shaft; `None` when they do not run.
    pub fn source(&self, eye: [f32; 3], cluster: Option<(u8, u16)>) -> Option<(Halo4LightShaftSource, Halo4LightShaft)> {
        let camera_bsp = cluster.map(|(bsp, _)| bsp);
        let entry = cluster.and_then(|(bsp, c)| self.atmosphere_index.iter().find(|(b, _)| *b == bsp).and_then(|(_, cs)| cs.get(usize::from(c)).copied().flatten()));
        // The camera BSP's sun first, then the others (`sub_1408BCC80`'s order).
        let mut suns: Vec<([f32; 3], [f32; 3])> = self.suns.iter().filter(|(b, _)| Some(*b) == camera_bsp).map(|(_, s)| *s).collect();
        suns.extend(self.suns.iter().filter(|(b, _)| Some(*b) != camera_bsp).map(|(_, s)| *s));
        let blend = self.level.sample(&self.atmosphere, entry, RealPoint3d { x: eye[0], y: eye[1], z: eye[2] }, suns.first().copied());
        Some((halo4_light_shaft_source(&blend, &suns)?, blend.shaft))
    }

    /// The view's constants: `None` when the shafts do not run for it.
    pub fn constants(&self, view: &View, cluster: Option<(u8, u16)>) -> Option<Halo4LightShaftConstants> {
        let (source, shaft) = self.source(view.position, cluster)?;
        halo4_light_shaft_constants(&source, &shaft, view.forward, sun_uv(view, source.direction))
    }

    /// The three stages for `view`, none when the shafts do not run.
    pub fn stages(&self, view: View, cluster: Option<(u8, u16)>) -> Vec<StageDesc> {
        let Some(constants) = self.constants(&view, cluster) else { return Vec::new() };
        let held = ShaftView { constants, near_mask_depth: depth_ahead(&view, constants.minimum_caster_distance) };
        for pass in &self.passes {
            pass.set(held);
        }
        shaft_stages(view, self.quad, self.base)
    }
}

/// The three passes over `quad` from `view`, the targets from `base`.
pub fn shaft_stages(view: View, quad: u32, base: u32) -> Vec<StageDesc> {
    let visible = VisibleSet { instances: vec![(quad, 1.0)], objects: Vec::new() };
    let stage_view = Arc::new(StageView { view, visible: Some(visible), viewport: None });
    let select = Select { tags: DrawableTags::SCREEN, pass: PassFilter::All };
    let stage = |name: &'static str, entry, target: u32| StageDesc {
        name,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Frame(base + target)], depth: None, inputs: Vec::new() },
        select,
        entry,
        view: Some(stage_view.clone()),
        ..StageDesc::default()
    };
    vec![stage("light shaft extract", SHAFT_EXTRACT, 0), stage("light shaft downsample", SHAFT_DOWNSAMPLE, 1), stage("light shafts", SHAFT_MARCH, 2)]
}

/// The name of the bloom chain's small add (`games::halo4::bloom`).
pub const SMALL_ADD: &str = "halo4 bloom small add";

fn wgsl_float(x: f32) -> String {
    if x.is_finite() { format!("{x:?}") } else { "0.0".to_owned() }
}

/// Explicit 10 entry 1 (`add_three_ps`) as the bloom's passes run it: the
/// small add with the shafts (`scale · small · tiny2.a + tiny2 + 1 ·
/// shafts`, alpha `tiny2.a`), reading the small surface, tiny2, the shafts
/// and the scene (the bloom chain's own reading of sizes and MCC's
/// resolution scale on the colour).
pub fn shafted_add_shader(settings: &H4BloomSettings) -> ShaderStage {
    let c = settings.colors[2];
    let k = [c[0] * settings.intensity, c[1] * settings.intensity, c[2] * settings.intensity];
    let source = format!(
        r#"@group(0) @binding(0) var input0: texture_2d<f32>;
@group(0) @binding(1) var input1: texture_2d<f32>;
@group(0) @binding(2) var input2: texture_2d<f32>;
@group(0) @binding(3) var scene: texture_2d<f32>;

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

fn resolution_scale() -> f32 {{
    let s = vec2<f32>(textureDimensions(scene));
    if (s.x > 1280.0 || s.y > 720.0) {{
        return min(1.0, 921600.0 / (s.x * s.y));
    }}
    return 1.0;
}}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let target_size = max(floor(vec2<f32>(textureDimensions(scene)) / 4.0 + vec2<f32>(0.5)), vec2<f32>(1.0));
    let uv = frag.xy / target_size;
    let k = vec3<f32>({k0}, {k1}, {k2}) * {factor};
    let b = bilinear(input1, uv);
    let shafts = bilinear(input2, uv);
    return vec4<f32>(k * bilinear(input0, uv).rgb * b.a + b.rgb + shafts.rgb, b.a);
}}
"#,
        k0 = wgsl_float(k[0]),
        k1 = wgsl_float(k[1]),
        k2 = wgsl_float(k[2]),
        factor = if settings.resolution_scaled { "resolution_scale()" } else { "1.0" },
    );
    ShaderStage { label: "halo4 bloom small add with shafts", source: StageSource::Wgsl(Arc::from(source)), entry: "fs_main".to_owned() }
}

/// The settings of the chain a view on camera fx palette entry `entry`
/// takes (`H4BloomLayer::chain`'s choice).
pub fn bloom_settings_of(bloom: &H4BloomLayer, entry: Option<usize>) -> H4BloomSettings {
    let index = entry.and_then(|e| bloom.by_entry.get(e).copied().flatten()).unwrap_or(0);
    bloom.chains.get(index).or_else(|| bloom.chains.first()).map_or(H4BloomSettings::NONE, |(s, _)| *s)
}

/// Every chain's shafted add, once each (the frame registers them).
pub fn shafted_add_shaders(bloom: &H4BloomLayer) -> Vec<ShaderStage> {
    let mut out: Vec<ShaderStage> = Vec::new();
    for (settings, _) in &bloom.chains {
        let shader = shafted_add_shader(settings);
        if !out.iter().any(|known| known.id() == shader.id()) {
            out.push(shader);
        }
    }
    out
}

/// Put the shafted add (`settings`' small colour, the shafts at `result`)
/// in place of the chain's small add in `stages`; false when there is none.
pub fn shafted_small_add(stages: &mut [StageDesc], settings: &H4BloomSettings, result: TargetRef) -> bool {
    let Some(stage) = stages.iter_mut().find(|s| s.name == SMALL_ADD) else { return false };
    let shader = shafted_add_shader(settings);
    let mut inputs = stage.targets.inputs.clone();
    // The chain's inputs end with the scene: small, tiny2, scene.
    let at = inputs.len().saturating_sub(1);
    inputs.insert(at, result);
    stage.targets.inputs = inputs;
    stage.kind = StageKind::FullScreen(shader.id());
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::next::games::halo4::bloom::h4_bloom_chain;
    use crate::core::game::GameId;
    use blam_shade::hlsl::naga_check::naga_check;

    const SETTINGS: H4BloomSettings = H4BloomSettings { highlight: 0.05, inherent: 0.0, self_illum: 5.0, intensity: 3.0, colors: [[1.0; 3]; 3], resolution_scaled: true };

    fn level_view() -> View {
        blam_sim::camera::flying_camera::FlyingCamera { fov_y: 1.0, ..Default::default() }.view([640, 360])
    }

    /// The sun straight ahead lands at the centre; one behind lands
    /// nowhere (the control); the near mask's depth is `near / distance`.
    #[test]
    fn the_sun_projects_onto_the_screen() {
        let view = level_view();
        let uv = sun_uv(&view, view.forward).expect("ahead");
        assert!((uv[0] - 0.5).abs() < 1e-5 && (uv[1] - 0.5).abs() < 1e-5);
        assert!(sun_uv(&view, view.forward.map(|c| -c)).is_none());
        assert!(depth_ahead(&view, 100.0) < depth_ahead(&view, 10.0), "farther is smaller (reversed)");
    }

    /// A sun at the top edge of the view lands on the texcoord v the fog
    /// quad's top corners carry (the corner the camera's clip y +1 meets
    /// before the turn), so the march walks up the picture toward it. The
    /// control: a sun at the bottom edge lands on the bottom corners' v.
    #[test]
    fn the_sun_lands_on_the_quads_texcoords() {
        use super::super::fog::fog_quad;
        use blam_render::render_methods::render_method_submit::MaterialId;
        let view = level_view();
        let quad = fog_quad(&[MaterialId(0)]);
        // (clip y, texcoord v) of each corner: floats 1 and 3 of 8.
        let corners: Vec<(f32, f32)> = quad.vertices.chunks(32).map(|v| (f32::from_le_bytes(v[4..8].try_into().unwrap()), f32::from_le_bytes(v[12..16].try_into().unwrap()))).collect();
        let v_at = |y: f32| corners.iter().find(|(cy, _)| *cy == y).map(|(_, v)| *v).unwrap();
        let half = 0.5f32;
        // The default camera looks down +x with +z up; `fov_y` 1 puts the
        // view's top and bottom edges 0.5 rad above and below.
        assert!((view.forward[0] - 1.0).abs() < 1e-6);
        let up = |angle: f32| {
            let (s, c) = angle.sin_cos();
            [c, 0.0, s]
        };
        let top = sun_uv(&view, up(half)).expect("ahead");
        let bottom = sun_uv(&view, up(-half)).expect("ahead");
        assert!((top[1] - v_at(1.0)).abs() < 1e-3, "top {top:?} vs the top corners' v {}", v_at(1.0));
        assert!((bottom[1] - v_at(-1.0)).abs() < 1e-3, "the control: bottom {bottom:?} vs {}", v_at(-1.0));
    }

    /// The shafted add reads the shafts before the scene and validates in
    /// naga; a chain without the small add is left alone (the control).
    #[test]
    fn the_shafts_join_the_small_add() {
        let chain = h4_bloom_chain(&SETTINGS, 20);
        let mut stages = chain.stages.clone();
        assert!(shafted_small_add(&mut stages, &SETTINGS, shaft_result(30)));
        let add = stages.iter().find(|s| s.name == SMALL_ADD).expect("the small add");
        assert_eq!(add.targets.inputs.len(), 4);
        assert_eq!(add.targets.inputs[2], TargetRef::Frame(32));
        assert_eq!(add.targets.inputs[3], TargetRef::Hdr, "the scene stays last");
        let shader = shafted_add_shader(&SETTINGS);
        assert!(matches!(add.kind, StageKind::FullScreen(id) if id == shader.id()));
        let StageSource::Wgsl(text) = &shader.source else { panic!("WGSL") };
        let module = naga::front::wgsl::parse_str(text).expect("the shafted add parses");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("validates");
        let mut bare: Vec<StageDesc> = chain.stages.iter().filter(|s| s.name != SMALL_ADD).cloned().collect();
        assert!(!shafted_small_add(&mut bare, &SETTINGS, shaft_result(30)));
        assert_eq!(shaft_targets(GameId::Halo4)[0].size_at([1280, 720]), [640, 360]);
        assert_eq!(shaft_targets(GameId::Halo4)[2].size_at([1280, 720]), [320, 180]);
    }

    /// H2AMP's three shaft surfaces are R8G8B8A8_UNORM (its surface table's
    /// rows 47–49 hold format 28), so the temps clamp what the march reads.
    /// The control: Halo 4's temps are UNORM16 (format 11) where the device
    /// can, else the 8-bit fallback; never a float surface.
    #[test]
    fn h2amp_shaft_temps_are_unorm8() {
        for unorm16 in [false, true] {
            let h2a = shaft_targets_for(GameId::Halo2Amp, unorm16);
            assert!(h2a.iter().all(|t| t.format == wgpu::TextureFormat::Rgba8Unorm), "{:?}", h2a.iter().map(|t| t.format).collect::<Vec<_>>());
        }
        let h4 = shaft_targets_for(GameId::Halo4, true);
        assert_eq!([h4[0].format, h4[1].format, h4[2].format], [wgpu::TextureFormat::Rgba16Unorm, wgpu::TextureFormat::Rgba16Unorm, wgpu::TextureFormat::Rgba8Unorm]);
        let fallback = shaft_targets_for(GameId::Halo4, false);
        assert!(fallback.iter().all(|t| t.format == wgpu::TextureFormat::Rgba8Unorm));
    }

    /// With a GPU: Halo 4's shaft temps are Rgba16Unorm (the game's
    /// R16G16B16A16_UNORM) where the device can draw into, sample and filter
    /// it, else the 8-bit fallback; either way the chosen format is made as
    /// a frame target here (render attachment + sampled) without a
    /// validation error. The 17:25 build chose Rgba16Unorm by the feature
    /// alone and panicked on Apple M5 (Metal), where it isn't renderable.
    #[test]
    fn halo4_shaft_temps_are_renderable_here() {
        let Some(gpu) = blam_render::harness::device::gpu_for("halo4_shaft_temps_are_renderable_here") else { return };
        let h4 = shaft_targets(GameId::Halo4);
        let unorm16 = blam_render::rasterizer::Gpu::unorm16_targets();
        let want = if unorm16 { wgpu::TextureFormat::Rgba16Unorm } else { wgpu::TextureFormat::Rgba8Unorm };
        assert_eq!((h4[0].format, h4[1].format), (want, want));
        assert!(!unorm16 || gpu.has(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM));
        eprintln!("Halo 4 shaft temps on {}: {want:?}", gpu.info.name);
        let made = blam_render::rasterizer::with_error_scope(gpu, || {
            for target in &h4 {
                let _ = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("shaft format check"),
                    size: wgpu::Extent3d { width: 8, height: 8, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: target.format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
            }
        });
        let error = made.err();
        assert!(error.is_none(), "a shaft target is not renderable here: {error:?}");
    }

    /// With `BLAM_TEST_H4EK`: explicit 209 is the `light_shafts` material on
    /// `volumetric_light_shafts`, 159 the bloom downsample; the three passes
    /// translate, link and validate in naga, the march's block carries the
    /// sun constants. The control: the downsample's block has none.
    #[test]
    fn halo4_light_shaft_passes_validate_in_naga() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_light_shaft_passes_validate_in_naga: kit skipped (no Halo 4 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let (shader, material) = shaft_material(&reader).expect("explicit 209's material");
        eprintln!("NOTE explicit 209: {shader}, {material:?}");
        assert!(shader.contains("volumetric_light_shafts"));
        let mut shaders = H4Shaders::new(&source);
        for kind in [ShaftPassKind::Extract, ShaftPassKind::Downsample, ShaftPassKind::March] {
            let pass = H4ShaftPass::new(&mut shaders, &source, kind, 10).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            let members: Vec<String> = pass.interface.block.as_ref().map(|b| b.members.iter().map(|m| m.name.clone()).collect()).unwrap_or_default();
            eprintln!("NOTE shafts {kind:?}: members {members:?}");
            let has_sun = members.iter().any(|m| m == "ps_screen_sun_pos");
            assert_eq!(has_sun, kind == ShaftPassKind::March, "{kind:?}");
            for stage in &pass.stages {
                let StageSource::Glsl { source, fragment } = &stage.source else { continue };
                let k = if *fragment { blam_shade::hlsl::emit::Stage::Pixel } else { blam_shade::hlsl::emit::Stage::Vertex };
                if let Err(e) = naga_check(source, k) {
                    panic!("{kind:?}: {e}");
                }
            }
        }
    }
}
