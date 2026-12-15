//! A Halo 4 shader's entry points, blend and sampler options, as read off the tag.

use crate::app::model_preview::load::reader::PreviewLoader;
use crate::app::model_preview::{materials::ResolveCaches, load::TagReader};
use blam_sim::bitmaps::bitmap_images::mcc_sampler_filter;
use super::{Gen3Blend, Gen3Pass, Program, Sampler, Stage, elements};
use blam_tags::material::{MaterialAlphaBlendMode, MaterialShader};
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};
use blam_shade::hlsl::emit::Translated;
use std::collections::HashMap;
use std::sync::Arc;

/// Entry points (`entry_point_enum`) the passes are taken from.
pub(super) const ENTRY_DEFAULT: usize = 0;

pub(super) const ENTRY_ALBEDO: usize = 1;

pub(super) const ENTRY_STATIC_PROBE: usize = 8;

pub(super) const ENTRY_SINGLE_PASS_SINGLE_PROBE: usize = 23;

/// A material shader read once: its parameters and its parsed effect.
pub(in crate::app::model_preview) struct H4Shader {
    pub(super) shader: MaterialShader,
    /// The parsed effect, parsed on first use: a translation read back from
    /// disk needs none (TAG-LOAD step 3).
    pub(super) program: LazyProgram,
    /// Translated passes by technique, kept for every material of the shader.
    passes: HashMap<&'static str, Option<Arc<Gen3Pass>>>,
}

/// `alpha_blend_mode_enum` as the preview's blend states. Kit objects use
/// opaque, alpha_blend, additive, opaque_alpha_blend, pre_multiplied_alpha,
/// add_src_times_srcalpha, multiply, inv_alpha_blend, alpha_blend_max and
/// maximum (`materials.md` §2.3).
pub(in crate::app::model_preview) fn h4_blend(mode: MaterialAlphaBlendMode) -> Gen3Blend {
    use MaterialAlphaBlendMode as Mode;
    match mode {
        Mode::Additive | Mode::AlphaBlendAdditiveTransparent => Gen3Blend::Additive,
        Mode::Multiply => Gen3Blend::Multiply,
        // `alpha_blend_max` differs only in its alpha's MAX, which the preview
        // reads as coverage. One kit material uses it.
        Mode::AlphaBlend | Mode::AlphaBlendConstant | Mode::AlphaBlendMax => Gen3Blend::AlphaBlend,
        Mode::DoubleMultiply => Gen3Blend::DoubleMultiply,
        Mode::PreMultipliedAlpha => Gen3Blend::PreMultiplied,
        Mode::Maximum => Gen3Blend::Maximum,
        Mode::MultiplyAdd => Gen3Blend::MultiplyAdd,
        Mode::AddSrcTimesDstAlpha => Gen3Blend::AddSrcTimesDstAlpha,
        Mode::AddSrcTimesSrcAlpha => Gen3Blend::AddSrcTimesSrcAlpha,
        Mode::InvAlphaBlend => Gen3Blend::InvAlphaBlend,
        Mode::MotionBlurStatic => Gen3Blend::MotionBlurStatic,
        Mode::MotionBlurInhibit => Gen3Blend::MotionBlurInhibit,
        // `opaque_alpha_blend` counts as opaque (`GetIsOpaque`, X360
        // 0x82A9EA18), and the engine draws it with blending off
        // (0x82BCCEC8). The rest are screen and shadow-mask modes and
        // `minimum`/`revsubtract`, which no object's material uses; effects
        // draw those through `effect_blend`.
        Mode::Opaque
        | Mode::OpaqueAlphaBlend
        | Mode::ApplyShadowIntoShadowMask
        | Mode::OverdrawApply
        | Mode::WetScreenEffect
        | Mode::Minimum
        | Mode::RevSubtract
        | Mode::ForgeLightmap
        | Mode::ForgeLightmapInv
        | Mode::ReplaceAllChannels => Gen3Blend::Opaque,
    }
}

/// `bitmap_filter_mode` as the renderer samples it: the MCC filter table
/// and the throttle's cap ([`mcc_sampler_filter`]; Halo 4 and H2AMP share
/// one table), onto the shared enum's meanings.
fn h4_filter(filter: u8) -> BitmapFilterMode {
    let stored = BitmapFilterMode::from_index(i128::from(filter & 0xF)).unwrap_or_default();
    mcc_sampler_filter(Some(crate::core::game::GameId::Halo4), stored)
}

fn h4_address(address: u8) -> BitmapAddressMode {
    BitmapAddressMode::from_index(i128::from(address)).unwrap_or_default()
}

/// A postprocess texture's mip range as the sampler's LOD clamps, finest
/// first. Its `level of smallest mipmap to use` (+20, the material's
/// `bitmap min mipmap` under bitmap flag 0x80) is `MaxLOD`, and its `level
/// of largest mipmap to use` (+21, `bitmap max mipmap` under 0x100) is
/// `MinLOD`: the material postprocess (H2AMP tag_test 0x14087FAD0, Halo 4
/// sapien 0x140BFA920) copies parameter +81 to +20 and +82 to +21; the
/// submit (H2AMP sapien 0x140C269C0, Halo 4 0x140C279A0) passes +20 as
/// `SetSamplerTextureWithMipRange`'s `maxMipLevel` and +21 as its
/// `minMipLevel`, which the sampler builder writes to `MaxLOD` and
/// `MinLOD` (H2AMP sapien 0x140C96E60). −1 (NONE) leaves that end open.
fn h4_mips(texture: &blam_tags::material::BakedTexture) -> [Option<u8>; 2] {
    let level = |mip: i8| u8::try_from(mip).ok().map(|mip| mip & 0xF);
    [level(texture.max_mip), level(texture.min_mip)]
}

/// The sampler a baked texture's stored address modes, filter and mip
/// range give it. Not carried: the LOD bias (`2 − 0.25 × sharpen mode`,
/// −1 under a `bitmap sharpen mode` of 12, 0 by default): wgpu samplers
/// have no bias.
pub(super) fn h4_sampler(texture: &blam_tags::material::BakedTexture) -> Sampler {
    Sampler {
        address: [h4_address(texture.address_u), h4_address(texture.address_v)],
        filter: h4_filter(texture.filter),
        mips: h4_mips(texture),
    }
}

/// Whether a bitmap tag exists, and whether its first image is a cube.
pub(super) fn bitmap_kind(
    reader: &blam_sim::tag_files::tag_loader::TagLoader,
    path: &str,
    caches: &mut ResolveCaches,
) -> Option<bool> {
    if let Some(known) = caches.h4.bitmap_kinds.get(path) {
        return *known;
    }
    let found = reader.load(path, "bitmap", *b"bitm").ok().map(|tag| {
        elements(tag.root(), "bitmaps*")
            .first()
            .and_then(|image| image.field("type"))
            .is_some_and(|kind| kind.enum_is("cube map"))
    });
    caches.h4.bitmap_kinds.insert(path.to_owned(), found);
    found
}

pub(super) fn read_shader(reader: &blam_sim::tag_files::tag_loader::TagLoader, path: &str) -> Result<H4Shader, String> {
    let tag = reader
        .load(path, "material_shader", *b"mats")
        .map_err(|error| error.to_string())?;
    Ok(H4Shader {
        shader: MaterialShader::from_tag(&tag),
        program: LazyProgram { source: reader.source().clone(), path: path.to_owned(), parsed: std::sync::OnceLock::new() },
        passes: HashMap::new(),
    })
}

/// A `material_shader`'s effect, parsed with Halo 4's defines the first
/// time it is asked for ([`blam_shade::shader_compiler::material_shader_halo4::h4_parsed`]: once a load).
pub(in crate::app::model_preview) struct LazyProgram {
    source: crate::core::source::TagSource,
    path: String,
    parsed: std::sync::OnceLock<Result<Arc<Program>, String>>,
}

impl LazyProgram {
    /// The parsed effect.
    pub(super) fn get(&self) -> Result<Arc<Program>, String> {
        self.parsed.get_or_init(|| blam_shade::shader_compiler::material_shader_halo4::h4_parsed(&TagReader::new(&self.source), &self.path)).clone()
    }

    /// `make`'s translation from this effect, kept on disk between runs
    /// under `what` with the shader file's size and time (TAG-LOAD step 3):
    /// read back, the effect is not parsed.
    pub(super) fn kept<T: serde::Serialize + serde::de::DeserializeOwned + Clone + Send + 'static>(
        &self,
        what: &str,
        make: impl FnOnce(&Program) -> Result<T, String>,
    ) -> Result<T, String> {
        let kit = self.source.loose_root().map(std::path::Path::to_path_buf);
        let key = kit.as_ref().map(|root| format!("h4 object|{}|{}|{what}", root.display(), self.path));
        let sources: Vec<std::path::PathBuf> =
            kit.as_ref().map(|root| crate::core::tag_path::resolve_tag_path(root, &self.path, "material_shader")).into_iter().collect();
        crate::app::model_preview::common::shader_cache_policy::install();
        blam_shade::translate::translation_cache::get_or_make_from(key.as_deref(), kit.as_deref(), &sources, || make(&*self.get()?))
    }
}

impl H4Shader {
    /// A technique drawn on the preview's skinned vertices: its wgpu
    /// reflection (uniforms and textures, no text; LOAD-PERF E, GL removal
    /// P4).
    pub(super) fn pass(&mut self, technique: &'static str) -> Option<Arc<Gen3Pass>> {
        let lazy = &self.program;
        self.passes
            .entry(technique)
            .or_insert_with(|| lazy.pass(technique))
            .clone()
    }
}

impl LazyProgram {
    /// `technique`'s pass ([`H4Shader::pass`]): its reflection.
    pub(in crate::app::model_preview) fn pass(&self, technique: &'static str) -> Option<Arc<Gen3Pass>> {
        use blam_shade::shader_compiler::shader_compiler_gen3::reflection_of;
        let (vertex, pixel) = self.reflected_stages(technique).ok()?;
        Some(Arc::new(reflection_of(vertex, pixel, crate::app::model_preview::common::model_glsl::MAX_PREVIEW_BONES)))
    }

    /// `technique`'s two stages as the wgpu back end reflects them
    /// ([`reflect_pass`](blam_shade::shader_compiler::material_shader_halo4::reflect_pass): no text, so no
    /// sampler limit), kept on disk.
    fn reflected_stages(&self, technique: &'static str) -> Result<(Translated, Translated), String> {
        self.kept(&format!("pass|{technique}|wgpu reflection"), |program| {
            if !program.techniques.iter().any(|candidate| &*candidate.name == technique) {
                return Err(format!("no technique {technique}"));
            }
            let vertex = blam_shade::shader_compiler::material_shader_halo4::reflect_pass(program, technique, "skinned", Stage::Vertex)?;
            let pixel = match blam_shade::shader_compiler::material_shader_halo4::reflect_pass(program, technique, "_default", Stage::Pixel) {
                Err(_) if technique == "shadow_generate" => empty_stage(),
                other => other?,
            };
            Ok((vertex, pixel))
        })
    }
}

/// A stage that reads nothing: `shadow_generate`'s missing pixel stage.
fn empty_stage() -> Translated {
    Translated { source: String::new(), uniforms: Vec::new(), textures: Vec::new(), attributes: Vec::new(), interface: None, bindings: None }
}

