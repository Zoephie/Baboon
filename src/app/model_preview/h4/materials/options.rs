//! A Halo 4 shader's entry points, blend and sampler options, as read off the tag.

use crate::app::model_preview::{materials::ResolveCaches, load::TagReader};
use super::{
    Gen3Blend, Gen3Pass, Program, Sampler, Stage, elements,
    translate_pass,
};
use blam_tags::material::{MaterialAlphaBlendMode, MaterialShader};
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};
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

/// `bitmap_filter_mode` as stored, onto the shared enum's meanings.
fn h4_filter(filter: u8) -> BitmapFilterMode {
    match filter {
        1 => BitmapFilterMode::Point,
        2 => BitmapFilterMode::Bilinear,
        3 | 4 => BitmapFilterMode::Anisotropic2Expensive,
        5 => BitmapFilterMode::Anisotropic3Expensive,
        6 => BitmapFilterMode::Anisotropic4Expensive,
        _ => BitmapFilterMode::Trilinear,
    }
}

fn h4_address(address: u8) -> BitmapAddressMode {
    BitmapAddressMode::from_index(i128::from(address)).unwrap_or_default()
}

/// The sampler a baked texture's stored address modes and filter give it.
pub(super) fn h4_sampler(texture: &blam_tags::material::BakedTexture) -> Sampler {
    Sampler {
        address: [h4_address(texture.address_u), h4_address(texture.address_v)],
        filter: h4_filter(texture.filter),
    }
}

/// Whether a bitmap tag exists, and whether its first image is a cube.
pub(super) fn bitmap_kind(
    reader: &TagReader,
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

pub(super) fn read_shader(reader: &TagReader, path: &str) -> Result<H4Shader, String> {
    let tag = reader
        .load(path, "material_shader", *b"mats")
        .map_err(|error| error.to_string())?;
    Ok(H4Shader {
        shader: MaterialShader::from_tag(&tag),
        program: LazyProgram { source: reader.source.clone(), path: path.to_owned(), parsed: std::sync::OnceLock::new() },
        passes: HashMap::new(),
    })
}

/// A `material_shader`'s effect, parsed with Halo 4's defines the first
/// time it is asked for ([`super::shaders::h4_parsed`]: once a load).
pub(in crate::app::model_preview) struct LazyProgram {
    source: crate::core::source::TagSource,
    path: String,
    parsed: std::sync::OnceLock<Result<Arc<Program>, String>>,
}

impl LazyProgram {
    /// The parsed effect.
    pub(super) fn get(&self) -> Result<Arc<Program>, String> {
        self.parsed.get_or_init(|| super::shaders::h4_parsed(&TagReader::new(&self.source), &self.path)).clone()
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
        crate::app::model_preview::common::translation_cache::get_or_make_from(key.as_deref(), kit.as_deref(), &sources, || make(&*self.get()?))
    }
}

impl H4Shader {
    /// A technique drawn on the preview's skinned vertices.
    pub(super) fn pass(&mut self, technique: &'static str) -> Option<Arc<Gen3Pass>> {
        let lazy = &self.program;
        // A level load keeps the reflection alone, translated for wgpu
        // (LOAD-PERF E); a pass the wgpu back end refuses reflects its
        // OpenGL translation.
        let reflection = crate::app::model_preview::common::program_memo::reflection_only();
        self.passes
            .entry(technique)
            .or_insert_with(|| {
                if reflection {
                    use crate::core::hlsl::emit::Backend;
                    let stages = |program: &Program, backend| {
                        let vertex = super::shaders::translate_pass_for(program, technique, "skinned", Stage::Vertex, &[], backend)?;
                        let pixel = match super::shaders::translate_pass_for(program, technique, "_default", Stage::Pixel, &[], backend) {
                            Err(_) if technique == "shadow_generate" => crate::core::hlsl::emit::Translated {
                                source: String::new(),
                                uniforms: Vec::new(),
                                textures: Vec::new(),
                                attributes: Vec::new(),
                                interface: None,
                                bindings: None,
                            },
                            other => other?,
                        };
                        Ok::<_, String>((vertex, pixel))
                    };
                    let (vertex, pixel) = lazy
                        .kept(&format!("pass|{technique}|reflection"), |program| {
                            if !program.techniques.iter().any(|candidate| &*candidate.name == technique) {
                                return Err(format!("no technique {technique}"));
                            }
                            stages(program, Backend::Wgpu450).or_else(|_| stages(program, Backend::Gl410))
                        })
                        .ok()?;
                    return Some(Arc::new(crate::app::model_preview::gen3::shaders::reflection_of(vertex, pixel)));
                }
                let (vertex, pixel) = lazy.kept(&format!("pass|{technique}|gl"), |program| {
                if !program.techniques.iter().any(|candidate| &*candidate.name == technique) {
                    return Err(format!("no technique {technique}"));
                }
                let vertex = translate_pass(program, technique, "skinned", Stage::Vertex)?;
                // `MAKE_TECHNIQUE_VS_ONLY`: the plain `shadow_generate` writes
                // depth alone; the textured override clips in its own.
                let pixel = match translate_pass(program, technique, "_default", Stage::Pixel) {
                    Ok(pixel) => pixel,
                    Err(_) if technique == "shadow_generate" => {
                        crate::core::hlsl::emit::Translated {
                            source: "#version 410 core\nvoid main() {}\n".to_owned(),
                            uniforms: Vec::new(),
                            textures: Vec::new(),
                            attributes: Vec::new(),
                            interface: None,
                            bindings: None,
                        }
                    }
                    Err(error) => return Err(error),
                };
                Ok((vertex, pixel))
                })
                .ok()?;
                Some(Arc::new(crate::app::model_preview::gen3::shaders::pass_of(
                    vertex, pixel,
                )))
            })
            .clone()
    }
}
