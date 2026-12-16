//! Halo CE's shaders resolved to the textures and passes the preview draws.

use super::{
    CeNumeric, ce_camo_pass, ce_model_passes, ce_transparent_passes, read_ce_camo_settings,
};
use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use blam_render::render_methods::render_method_submit_dx9::Dx9TextureSource;
use blam_render::render_methods::render_method_submit::ResolvedMaterial;
use crate::app::model_preview::materials::ResolveCaches;
use crate::app::model_preview::materials::decode_game_image;
use blam_sim::bitmaps::bitmap_images::Image;
use blam_tags::TagFile;
use crate::app::model_preview::load::TagReader;
use blam_tags::bitmap::SamplerKind;
use blam_sim::render::render_method_resolve_halo1::{halo1_bitmap_count, halo1_image_index, resolve_halo1_slots};
#[cfg(test)]
use blam_sim::render::render_method_resolve_halo1::ModelShaderScales;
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
    /// The kit's pass shaders, each file and defines translated once.
    pub(in crate::app::model_preview) translated: super::CeTranslated,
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
) -> ResolvedMaterial {
    let root = shader.root();
    let flags = super::ShaderFlags::of(root);
    let mut textures: ResolvedMaterial =
        resolve_halo1_slots(reader, root, group, permutation, &mut caches.ce.image_counts, &mut caches.bitmaps).into();
    let mut common = caches.ce.model_common.take();
    let mut bitmap = |path: &str, kind: SamplerKind| {
        let image = halo1_image_index(reader, path, permutation, &mut caches.ce.image_counts);
        cached_dx9_image(reader, &mut caches.dx9_images, path, kind, image)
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
    let transparent = ce_transparent_passes(
        reader,
        root,
        group,
        &mut bitmap,
        &mut caches.ce.translated,
        &mut layer_errors,
    )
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
        let mut failed = ResolvedMaterial::failed(match &source_error {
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
        // A bitmap with no images makes no digit passes.
        let count = halo1_bitmap_count(reader, &numeric.map, &mut caches.ce.image_counts);
        for digit in 0..count {
            let image = cached_dx9_image(
                reader,
                &mut caches.dx9_images,
                &numeric.map,
                SamplerKind::Texture2D,
                digit,
            );
            let mut pass = pass.clone();
            if let Some(first) = pass.textures.first_mut() {
                first.source = Dx9TextureSource::Image(image);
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

/// Image `index` of the bitmap at `path`, decoded in `kind`'s shape once into
/// `images`.
fn cached_dx9_image(
    reader: &TagReader,
    images: &mut HashMap<(String, SamplerKind, usize), Option<Arc<Image>>>,
    path: &str,
    kind: SamplerKind,
    index: usize,
) -> Option<Arc<Image>> {
    images
        .entry((path.to_owned(), kind, index))
        .or_insert_with(|| decode_game_image(reader, path, kind, index))
        .clone()
}

#[cfg(test)]
mod tests {
    use blam_sim::render_methods::render_state_dx9::Dx9Compare;
    use blam_sim::render_methods::render_state_dx9::Dx9Depth;
    use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;

    /// A `shader_model`'s map scales as `shader_model_postprocess` (MCC
    /// 0x5A6250) leaves them: a 0 `map u-scale` takes `map v-scale` (and the
    /// other way round), both 0 are 1; the detail scales are 1 each when 0.
    /// Control: both map scales set are kept as they are.
    #[test]
    fn a_model_shader_s_zero_map_scale_takes_the_other_axis() {
        use blam_tags::{TagFieldData, TagFile};
        let schema = crate::core::bundled::locate_definitions_root().join("haloce_mcc/shader_model.json");
        let scales = |u: f32, v: f32| {
            let mut tag = TagFile::new(&schema).expect("a new shader_model");
            let mut root = tag.root_mut();
            root.field_mut("map u-scale").expect("map u-scale").set(TagFieldData::Real(u)).unwrap();
            root.field_mut("map v-scale").expect("map v-scale").set(TagFieldData::Real(v)).unwrap();
            let read = ModelShaderScales::of(tag.root());
            (read.map, read.detail, read.detail_v)
        };
        assert_eq!(scales(0.0, 6.0), ([6.0, 6.0], 1.0, 1.0));
        assert_eq!(scales(3.0, 0.0), ([3.0, 3.0], 1.0, 1.0));
        assert_eq!(scales(0.0, 0.0).0, [1.0, 1.0]);
        assert_eq!(scales(2.0, 5.0).0, [2.0, 5.0], "control: both set");
    }

    /// With `BLAM_TEST_HCEEK`: a numeric pass splits into a pass per image
    /// of its bitmap, and keeps the bitmap's count, so the next resolve of
    /// a numeric shader reads no tag for it. It used to load the bitmap
    /// again on every resolve.
    #[test]
    fn a_numeric_pass_keeps_its_bitmaps_count() {
        let Some(source) = kit_source(GameId::HaloCe) else {
            return;
        };
        let reader = TagReader::new(&source);
        let map = "weapons\\assault rifle\\fp\\bitmaps\\numbers_plate".to_owned();
        let mut pass = Dx9DrawPass::new(
            Dx9VertexStage::CeTransparent,
            String::new(),
            Dx9Depth {
                compare: Some(Dx9Compare::LessOrEqual),
                write: false,
            },
        );
        pass.numeric = Some(Arc::new(CeNumeric {
            map: map.clone(),
            count: 0,
            limit: 0,
            digit: 0,
            place: 0,
            timer: false,
        }));
        let mut caches = ResolveCaches::default();
        let expanded = expand_ce_digits(&reader, vec![pass], 0, &mut caches);
        let count = caches.ce.image_counts.get(&map).copied();
        assert!(count.is_some_and(|count| count > 1), "{count:?}");
        assert_eq!(Some(expanded.len()), count, "a pass per digit");
        assert!(
            (0..expanded.len())
                .all(|digit| caches.dx9_images.contains_key(&(map.clone(), SamplerKind::Texture2D, digit))),
            "each digit's image is kept"
        );
    }
}
