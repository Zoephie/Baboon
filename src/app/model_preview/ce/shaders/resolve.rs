//! Halo CE's shaders resolved to the textures and passes the preview draws.

use super::{
    CeNumeric, ce_camo_pass, ce_model_passes, ce_transparent_passes, read_ce_camo_settings,
};
use super::super::super::dx9::passes::{Dx9DrawPass, Dx9Layer};
use super::super::super::materials::{
    DetailComposition, DetailFunction, MaterialTextures, ResolveCaches, SlotBitmap, TextureSlot,
    cached_bitmap, decode_image,
};
use super::super::super::{TagFile, TagReader};
use crate::core::shader_translate::SamplerKind;
use crate::app::model_preview::common::fields::scale_or_one;
use blam_tags::TagStruct;
use std::collections::HashMap;

/// What a resolve keeps of Halo CE's across a model's materials.
#[derive(Default)]
pub(in crate::app::model_preview) struct CeResolveCaches {
    /// The camouflage, read once.
    pub(in crate::app::model_preview) camo: Option<Result<super::CeCamoSettings, String>>,
    /// How many images a bitmap holds.
    pub(in crate::app::model_preview) image_counts: HashMap<String, usize>,
    /// The kit's model shader as GLSL, or why it could not be read, read
    /// once. `None` until asked for.
    pub(in crate::app::model_preview) model_common:
        Option<Result<super::CeModelCommon, String>>,
}
use std::sync::Arc;

/// Halo CE model shading, as `ShaderModel()` in the kit's `fx/model_common.h`
/// does it and `rasterizer_model_draw_{model,environment}_shader_pp` (CE
/// Anniversary X360) feed it.
///
/// - `shader_model` (1,633 of the 2,419 parts haloce_mcc's gbxmodels draw):
///   base, multipurpose and detail maps; the detail map tiles at
///   `(detail map scale, detail map scale · detail map v-scale)` over the base
///   coordinates, which `map u/v-scale` scales; its `detail function` and
///   `detail mask` combine it; alpha test on the base map's alpha unless the
///   shader is `not alpha-tested` or an `alpha-blended decal`.
/// - `shader_environment` on a model (148 parts) draws through the same
///   function with no mask: base map, primary detail map at its scale by the
///   `detail map function`, and — only when `alpha-tested` — the bump map bound
///   in the multipurpose slot, whose alpha is the test. Its bump is never
///   shaded on a model: bump is lightmap-only in CE.
///
/// Both clip at alpha 0x7F, as the preview's alpha slot already does. The
/// transparent families are effects drawn blended; the preview draws opaque,
/// so they stay untextured rather than turning into solid quads.
pub(in crate::app::model_preview) fn resolve_ce_shader(
    reader: &TagReader,
    shader: &TagFile,
    group: [u8; 4],
    permutation: usize,
    caches: &mut ResolveCaches,
) -> MaterialTextures {
    let root = shader.root();
    let flags = super::ShaderFlags::of(root);
    let has = |flag: &str| flags.has(flag);
    // Both scale fields store 0 for "unset" (the cyborg ships `detail map
    // v-scale` 0): `scale_or_one` reads that as 1.
    let mut bind = |path: Option<String>, scale: [f32; 2]| {
        let path = path.filter(|path| !path.is_empty())?;
        let image_index = ce_image_index(reader, &path, permutation, &mut caches.ce.image_counts);
        let binding = SlotBitmap {
            path,
            image_index: i16::try_from(image_index).unwrap_or(i16::MAX),
            repeat_x: true,
            repeat_y: true,
            scale,
        };
        cached_bitmap(reader, &binding, caches)
    };
    let detail_function = |name: Option<String>| match name.as_deref() {
        Some("multiply") => DetailFunction::Multiply,
        Some("double/biased add") => DetailFunction::BiasedAdd,
        _ => DetailFunction::BiasedMultiply,
    };

    let mut textures = MaterialTextures::default();
    match &group {
        b"soso" => {
            let SosoScales {
                map,
                detail,
                detail_v,
            } = SosoScales::of(root);
            textures.slots[TextureSlot::Base as usize] =
                bind(root.read_tag_ref_path("base map"), map);
            textures.slots[TextureSlot::Multipurpose as usize] =
                bind(root.read_tag_ref_path("multipurpose map"), map);
            textures.slots[TextureSlot::Detail as usize] = bind(
                root.read_tag_ref_path("detail map"),
                [map[0] * detail, map[1] * detail * detail_v],
            );
            textures.detail = DetailComposition {
                function: detail_function(root.read_enum_option("detail function")),
                mask: CE_DETAIL_MASKS
                    .iter()
                    .position(|name| root.read_enum_option("detail mask").as_deref() == Some(*name))
                    .unwrap_or(0) as u8,
                xbox_channel_order: has("multipurpose map uses OG Xbox channel order"),
            };
            if !has("not alpha-tested") && !has("alpha-blended decal") {
                let base = textures.slots[TextureSlot::Base as usize].clone();
                textures.slots[TextureSlot::AlphaTest as usize] = base;
            }
        }
        b"senv" => {
            textures.slots[TextureSlot::Base as usize] =
                bind(root.read_tag_ref_path("base map"), [1.0; 2]);
            textures.slots[TextureSlot::Detail as usize] = bind(
                root.read_tag_ref_path("primary detail map"),
                [scale_or_one(root.read_real("primary detail map scale")); 2],
            );
            textures.detail = DetailComposition {
                function: detail_function(root.read_enum_option("detail map function")),
                ..Default::default()
            };
            if has("alpha-tested") {
                textures.slots[TextureSlot::AlphaTest as usize] =
                    bind(root.read_tag_ref_path("bump map"), [1.0; 2]);
            }
        }
        _ => {}
    }
    let mut common = caches.ce.model_common.take();
    let mut bitmap = |path: &str, kind: SamplerKind| {
        let image = ce_image_index(reader, path, permutation, &mut caches.ce.image_counts);
        let key = (path.to_owned(), kind, image);
        if let Some(cached) = caches.dx9_images.get(&key) {
            return cached.clone();
        }
        let decoded = decode_image(reader, path, kind, image).map(Arc::new);
        caches.dx9_images.insert(key, decoded.clone());
        decoded
    };
    // Without the kit's shader source the material draws as with Game
    // Shaders off: no texture animation, nothing reading its functions. Said
    // in the preview's footer, or it just looks as it would anyway.
    let mut source_error = None;
    textures.dx9_layers[Dx9Layer::Lightmap as usize] =
        ce_model_passes(reader, root, group, &flags, &mut common, &mut bitmap)
            .unwrap_or_else(|error| {
                source_error = Some(error);
                Vec::new()
            });
    let mut layer_errors = Vec::new();
    let transparent = ce_transparent_passes(reader, root, group, &mut bitmap, &mut layer_errors)
        .unwrap_or_else(|error| {
            source_error.get_or_insert(error);
            Vec::new()
        });
    // An extra layer left out still draws the rest, so it is said in the
    // footer rather than failing the material.
    layer_errors.dedup();
    if source_error.is_none() && !layer_errors.is_empty() {
        source_error = Some(format!("extra layers left out: {}", layer_errors.join("; ")));
    }
    textures.game_shaders_error.clone_from(&source_error);
    if matches!(&group, b"soso" | b"senv") {
        let settings = caches
            .ce
            .camo
            .get_or_insert_with(|| read_ce_camo_settings(reader));
        match settings {
            Ok(settings) => {
                let two_sided = flags.has("two-sided");
                textures.dx9_layers[Dx9Layer::ActiveCamo as usize] =
                    vec![ce_camo_pass(settings, two_sided, &mut bitmap)];
            }
            // Active Camo then draws the plain model; the footer says why,
            // unless the shader's own passes already did.
            Err(error) => {
                textures.game_shaders_error.get_or_insert_with(|| error.clone());
            }
        }
    }
    textures.dx9_layers[Dx9Layer::Transparent as usize] =
        expand_ce_digits(reader, transparent, permutation, caches);
    caches.ce.model_common = common;
    if !textures.dx9_layers[Dx9Layer::Transparent as usize].is_empty() {
        // Its passes are the game's shaders, which draw with Game Shaders on.
        if textures.slots.iter().all(Option::is_none) {
            textures.bare_without_passes =
                Some("a transparent shader, drawn only by its passes, without Game Shaders".to_owned());
        }
        return textures;
    }
    if !matches!(&group, b"soso" | b"senv") {
        let mut failed = MaterialTextures::failed(match &source_error {
            Some(error) => format!("a Halo CE transparent shader not translated: {error}"),
            None => "a Halo CE transparent shader the preview does not draw yet".to_owned(),
        });
        failed.game_shaders_error = source_error;
        return failed;
    }
    if textures.slots.iter().all(Option::is_none) {
        textures.error = Some("the shader names no base or detail map".to_owned());
    }
    textures
}

/// Split each numeric pass into one per digit its bitmap holds.
fn expand_ce_digits(
    reader: &TagReader,
    passes: Vec<Dx9DrawPass>,
    place: usize,
    caches: &mut ResolveCaches,
) -> Vec<Dx9DrawPass> {
    let mut expanded = Vec::with_capacity(passes.len());
    for pass in passes {
        let Some(numeric) = CeNumeric::of(pass.numeric.as_ref()).cloned() else {
            expanded.push(pass);
            continue;
        };
        // `ce_image_index` wraps at the count, so this is the count itself.
        let count = caches
            .ce
            .image_counts
            .get(&numeric.map)
            .copied()
            .unwrap_or_else(|| {
                reader
                    .load(&numeric.map, "bitmap", *b"bitm")
                    .ok()
                    .and_then(|tag| {
                        blam_tags::bitmap::Bitmap::new(&tag)
                            .ok()
                            .map(|bitmap| bitmap.len())
                    })
                    .unwrap_or(1)
            });
        for digit in 0..count {
            let key = (numeric.map.clone(), SamplerKind::Texture2D, digit);
            let image = caches
                .dx9_images
                .entry(key)
                .or_insert_with(|| {
                    decode_image(reader, &numeric.map, SamplerKind::Texture2D, digit).map(Arc::new)
                })
                .clone();
            let mut pass = pass.clone();
            if let Some(first) = pass.textures.first_mut() {
                first.image = image;
            }
            pass.numeric = Some(Arc::new(CeNumeric {
                count,
                digit,
                place,
                ..numeric.clone()
            }));
            expanded.push(pass);
        }
    }
    expanded
}

/// Halo CE `detail mask` options in order; the index is what the fragment
/// shader decodes (see [`DetailComposition::mask`]).
pub(in crate::app::model_preview) const CE_DETAIL_MASKS: [&str; 9] = [
    "none",
    "reflection mask inverse",
    "reflection mask",
    "self-illumination mask inverse",
    "self-illumination mask",
    "change-color mask inverse",
    "change-color mask",
    "multipurpose map alpha inverse",
    "multipurpose map alpha",
];

/// The image a Halo CE permutation picks of a bitmap: `rasterizer_set_texture`
/// wraps it at the bitmap's count.
fn ce_image_index(
    reader: &TagReader,
    path: &str,
    permutation: usize,
    counts: &mut HashMap<String, usize>,
) -> usize {
    if permutation == 0 {
        return 0;
    }
    let count = *counts.entry(path.to_owned()).or_insert_with(|| {
        reader
            .load(path, "bitmap", *b"bitm")
            .ok()
            .and_then(|tag| {
                blam_tags::bitmap::Bitmap::new(&tag)
                    .ok()
                    .map(|bitmap| bitmap.len())
            })
            .unwrap_or(1)
    });
    permutation % count.max(1)
}

/// A `shader_model`'s map scales, each 0 read as 1 ([`scale_or_one`]):
/// `map u-scale`/`map v-scale`, `detail map scale` and `detail map v-scale`.
pub(super) struct SosoScales {
    pub(super) map: [f32; 2],
    pub(super) detail: f32,
    pub(super) detail_v: f32,
}

impl SosoScales {
    pub(super) fn of(root: TagStruct<'_>) -> Self {
        Self {
            map: [
                scale_or_one(root.read_real("map u-scale")),
                scale_or_one(root.read_real("map v-scale")),
            ],
            detail: scale_or_one(root.read_real("detail map scale")),
            detail_v: scale_or_one(root.read_real("detail map v-scale")),
        }
    }
}
