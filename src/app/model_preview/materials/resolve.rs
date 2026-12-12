//! Resolving a model's materials into their textures.

use crate::core::format::TagNameIndexExt as _;
use crate::app::{TagNameIndex, TagSource};
use crate::app::model_preview::common::fields::elements;
use crate::app::{
    model_preview::{materials::{MaterialTextures, ResolveCaches, TextureImage, Values}, data::RenderModelPreviewMaterial, load::TagReader},
    editor::{cached_render_method_definition, cached_render_method_option},
    browser::decode_thumbnail,
};
use super::binding::{cached_bitmap, slot_binding};
use super::slots::{MAX_TEXTURE_EDGE, SLOT_PARAMETERS};
use super::{Image, SamplerKind, prepare_gen3_material, reference_shader, shader_version_update};
use blam_tags::render_method::{RenderMethod, ResolvedRenderMethod};
use std::sync::Arc;

/// Resolve every material of one model to its textures.
///
/// Runs on a worker: it reads and decodes a shader tag plus several bitmaps per
/// material, which is far too much to do inside a frame.
///
/// Without `game_shaders` ([`TagReader::game_shaders`]), the Halo 3, ODST,
/// Reach and Halo 4 materials keep their slot maps only: translating their
/// passes and decoding the maps those read at full size was most of a
/// resolve's time, for a look only Game Shaders draws. Halo CE's and Halo 2's
/// DX9 passes, which Game Shaders alone draws too, still resolve: they cost a
/// few milliseconds, and whether a material has any decides what the footer
/// says of it drawn without them.
pub(crate) fn resolve_model_textures(
    source: &TagSource,
    // The editing kit's root folder, as the kit names it ([`TagReader::kit_root`]).
    kit_root: Option<std::path::PathBuf>,
    materials: &[RenderModelPreviewMaterial],
    game_shaders: bool,
) -> Vec<MaterialTextures> {
    // The materials' own reads, once each for this resolve.
    let reader = &TagReader::with_game_shaders(source, game_shaders).with_kit_root(kit_root);
    let mut caches = resolve_caches(source);
    let mut textures: Vec<MaterialTextures> = materials
        .iter()
        .map(|material| guarded_resolve(reader, material, &mut caches))
        .collect();
    finish_materials(materials, &mut textures);
    textures
}

/// [`resolve_model_textures`] with the caller's reader and caches, so a
/// level resolving many models decodes each bitmap and reads the kit's
/// names once (the wgpu level view's object builder).
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(in crate::app::model_preview) fn resolve_model_textures_with(
    reader: &TagReader,
    caches: &mut ResolveCaches,
    materials: &[RenderModelPreviewMaterial],
) -> Vec<MaterialTextures> {
    let mut textures: Vec<MaterialTextures> = materials.iter().map(|material| guarded_resolve(reader, material, caches)).collect();
    finish_materials(materials, &mut textures);
    textures
}

/// The caches one model's resolve shares across its materials, with the
/// kit's own group names.
pub(in crate::app::model_preview) fn resolve_caches(source: &TagSource) -> ResolveCaches {
    ResolveCaches {
        kit_names: source
            .definitions_root()
            .zip(source.game())
            .and_then(|(definitions_root, game)| TagNameIndex::load_game(definitions_root, game).ok()),
        ..Default::default()
    }
}

/// [`resolve_one_material`], guarded.
///
/// It used to exist for one reason, stated here until recently: blam-tags' enum
/// resolver panicked on a schema name it had no variant for, and a custom kit's
/// recompiled shader tags carry those. That is closed in the engine: an unknown
/// value reads as `EnumRead::Unknown` instead, and the shader editor's own guards went with
/// it. This one stays, for a different reason: a resolve walks a whole material —
/// bitmaps, attached features, template chains — and one bad tag should cost its
/// own textures, not the batch. The worker would catch the panic anyway; catching
/// it here is what keeps the other materials on screen and names the one that
/// failed.
///
/// What a deep reader left out of this material (`TagReader::note`, such as
/// a camo pass that could not be rewritten) joins its error, so the panel
/// names the material it belongs to.
fn guarded_resolve(reader: &TagReader, material: &RenderModelPreviewMaterial, caches: &mut ResolveCaches) -> MaterialTextures {
    let mut textures = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| resolve_one_material(reader, material, caches)))
        .unwrap_or_else(|panic| {
            // Any reader can crash here, not only on names this build does
            // not know (a bad register in a material shader did), so the
            // panic itself is what the note gives.
            MaterialTextures::failed(format!(
                "reading this shader crashed: {}",
                crate::app::shell::worker::panic_detail(panic.as_ref())
            ))
        });
    let notes = reader.take_notes();
    if !notes.is_empty() {
        let mut error = textures.error.take().into_iter().chain(notes).collect::<Vec<_>>();
        error.dedup();
        textures.error = Some(error.join("; "));
    }
    textures
}

/// What follows every material's resolve: each keeps its own DX9 passes,
/// then an object's overlay and damage passes are shared among its
/// materials, with the preview's shadow passes.
fn finish_materials(materials: &[RenderModelPreviewMaterial], textures: &mut [MaterialTextures]) {
    for texture in textures.iter_mut() {
        texture.own_dx9_layers = texture.dx9_layers.clone();
    }
    crate::app::model_preview::dx9::resolved::finish_dx9_layers(
        &materials[..textures.len().min(materials.len())],
        textures,
        &crate::app::model_preview::load::shadow_passes(),
    );
}

/// The Material Editor's edit of one shader, which every material naming it
/// draws: the materials as they were resolved before it (`previous`), the
/// `indices` of those to resolve again, and, when given, the edited
/// `shader`'s document, read in place of its file.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct MaterialEdit<'a> {
    pub(in crate::app::model_preview) previous: &'a [MaterialTextures],
    pub(in crate::app::model_preview) indices: &'a [u16],
    pub(in crate::app::model_preview) shader: Option<&'a Arc<blam_tags::TagFile>>,
}

/// The materials at `edit.indices` resolved again, the rest as
/// `edit.previous` has them (see [`MaterialEdit`]). An object's shared passes are shared again from every
/// material's own, so an overlay shader edited hands its passes out anew,
/// and a plain one keeps those it was given.
///
/// `caches` live across the editor's resolves of one load: the shader's
/// own entries are dropped first, the rest (decoded maps, translated
/// includes, definitions) are what makes one material quick.
pub(in crate::app::model_preview) fn resolve_model_materials(
    source: &TagSource,
    // As [`resolve_model_textures`]'s.
    kit_root: Option<std::path::PathBuf>,
    materials: &[RenderModelPreviewMaterial],
    edit: MaterialEdit<'_>,
    game_shaders: bool,
    caches: &mut ResolveCaches,
) -> Vec<MaterialTextures> {
    let MaterialEdit {
        previous,
        indices,
        shader,
    } = edit;
    let reader = &TagReader::with_game_shaders(source, game_shaders).with_kit_root(kit_root);
    let mut textures = previous.to_vec();
    for &index in indices {
        let index = usize::from(index);
        let (Some(material), true) = (materials.get(index), index < textures.len()) else {
            continue;
        };
        caches.references.remove(&material.shader_path.to_ascii_lowercase());
        if let (Some(shader), Some(extension)) = (&shader, material_extension(material, caches)) {
            reader.seed(&material.shader_path, &extension, material.shader_group.to_be_bytes(), Arc::clone(shader));
        }
        let mut resolved = guarded_resolve(reader, material, caches);
        resolved.own_dx9_layers.clone_from(&resolved.dx9_layers);
        textures[index] = resolved;
    }
    // Shared again from every material's own passes, the new ones' too.
    for texture in textures.iter_mut() {
        texture.dx9_layers = texture.own_dx9_layers.clone();
    }
    finish_materials(materials, &mut textures);
    textures
}

/// The extension `material`'s shader reference resolves with: the kit's own
/// name for its group, else the cross-game table's.
fn material_extension(material: &RenderModelPreviewMaterial, caches: &ResolveCaches) -> Option<String> {
    caches
        .kit_names
        .as_ref()
        .and_then(|names| names.name_for(material.shader_group))
        .map(str::to_owned)
        .or_else(|| blam_tags::paths::group_tag_to_extension(material.shader_group).map(str::to_owned))
}

fn resolve_one_material(
    reader: &TagReader,
    material: &RenderModelPreviewMaterial,
    caches: &mut ResolveCaches,
) -> MaterialTextures {
    if material.shader_path.is_empty() {
        return MaterialTextures::failed("no shader assigned");
    }
    let Some(extension) = material_extension(material, caches) else {
        return MaterialTextures::failed(format!(
            "unknown shader group {:?}",
            material.shader_group.to_be_bytes()
        ));
    };
    let group = material.shader_group.to_be_bytes();
    let shader = match reader.load(&material.shader_path, &extension, group) {
        Ok(tag) => tag,
        Err(error) => {
            return MaterialTextures { missing_method: true, ..MaterialTextures::failed(error.to_string()) };
        }
    };
    if let Some(textures) =
        crate::app::model_preview::load::resolve_own_shader(reader, &shader, group, material, caches)
    {
        return textures;
    }
    let Ok(mut render_method) = RenderMethod::from_tag(&shader) else {
        // Halo CE and Halo 2 shaders are not render methods at all; they carry
        // their bitmaps as fixed schema fields instead. Naming that is more use
        // than "failed to parse".
        return MaterialTextures::failed("not a render-method shader (Halo 3 and Reach only)");
    };

    // The render-method definition is the *better* route — it lets the walker
    // apply option defaults for values the shader does not author itself, and
    // the detail maps' tiling is exactly such a value. It is not required
    // though: a definition that will not parse still leaves every explicitly
    // authored bitmap working, which is nearly all of them.
    let definition = cached_render_method_definition(
        &reader.source,
        &render_method.definition_path,
        &mut caches.definitions,
    );
    if let Some(definition) = &definition
        && reader.rules().gen3.reference_shaders
    {
        shader_version_update(&mut render_method, definition);
        let reference = reference_shader(
            reader,
            &render_method,
            &material.shader_path,
            definition,
            &mut caches.references,
        );
        render_method.apply_reference_shader(definition, reference.as_deref());
    }
    let resolved = definition.map(|definition| {
        ResolvedRenderMethod::resolve(&render_method, &definition, |option_path| {
            // The engine's resolver takes owned options; this runs once per
            // texture resolve on a worker, not per frame.
            cached_render_method_option(&reader.source, option_path, &mut caches.options)
                .map(|option| (*option).clone())
        })
    });

    let shield_only = render_method
        .flags
        .contains(blam_tags::render_method::GlobalRenderMethodFlags::OnlyRenderForShields);
    let never_shield = render_method
        .flags
        .contains(blam_tags::render_method::GlobalRenderMethodFlags::NeverRenderForShields);
    let values = Values {
        resolved: resolved.as_ref(),
        method: &render_method,
        sort_layer: shader
            .root()
            .descend("render_method")
            .map_or(crate::app::model_preview::common::sprites::GlobalSortLayer::Normal, crate::app::model_preview::particles::gen3_sort_layer),
    };
    let mut textures = MaterialTextures {
        used_shader_parameters_only: resolved.is_none(),
        shield_only,
        never_shield,
        ..Default::default()
    };
    for (slot, parameter) in SLOT_PARAMETERS {
        let Some(binding) = slot_binding(&values, parameter) else {
            continue;
        };
        textures.set(slot, cached_bitmap(reader, &binding, caches));
    }
    // Foliage is the one family whose base alpha IS coverage: leaves are
    // authored as cutouts in the base map and the shader often names no
    // `alpha_test_map` at all. Everywhere else a base map's alpha carries a
    // mask (usually specular), which is why this stays scoped to `rmfl`
    // instead of becoming a general fallback.
    if material.shader_group.to_be_bytes() == *b"rmfl" {
        textures.alpha_test_from_base();
    }
    // `Game::of` calls every tag after Halo 2 `Halo3`, Reach's included.
    if reader.game_shaders() && blam_tags::game::Game::of(&shader) == blam_tags::game::Game::Halo3
    {
        match prepare_gen3_material(reader, &values, caches) {
            Ok(material) => textures.gen3 = Some(Arc::new(material)),
            Err(error) => {
                // The general shader still draws it, so it only goes untextured
                // when there is nothing else to show.
                if textures.slots.iter().all(Option::is_none) {
                    textures.error = Some(format!("Halo 3 shader not translated: {error}"));
                }
                textures.game_shaders_error = Some(error);
            }
        }
    }
    textures
}

/// `globals`' `rasterizer data`, whose `glow` stands in for a Halo CE or
/// Halo 2 light volume's bitmap.
pub(in crate::app::model_preview) fn read_glow(reader: &TagReader) -> Option<Arc<Image>> {
    let globals = reader.load("globals\\globals", "globals", *b"matg").ok()?;
    let data = elements(globals.root(), "rasterizer data");
    let path = data
        .first()?
        .read_tag_ref_path("glow")
        .filter(|path| !path.is_empty())?;
    decode_image(reader, &path, SamplerKind::Texture2D, 0).map(Arc::new)
}

/// `browser::decode_thumbnail`'s level for `max_edge`: the smallest that
/// still covers it.
fn thumbnail_level(width: u32, height: u32, levels: usize, max_edge: u32) -> usize {
    let (mut level, mut w, mut h) = (0, width, height);
    while level + 1 < levels {
        let (next_w, next_h) = ((w / 2).max(1), (h / 2).max(1));
        if next_w.max(next_h) < max_edge {
            break;
        }
        (w, h, level) = (next_w, next_h, level + 1);
    }
    level
}

/// Image `index` of the bitmap `tag` at `path` as `decode_thumbnail` would
/// decode it within `MAX_TEXTURE_EDGE`, its size worked out from the tag and
/// its texels decoded (from the tags again) only when first read.
pub(in crate::app::model_preview) fn lazy_thumbnail(
    source: &TagSource,
    path: &str,
    tag: &blam_tags::TagFile,
    index: usize,
) -> Option<(Arc<super::Texels>, usize, usize)> {
    let bitmap = blam_tags::bitmap::Bitmap::new(tag).ok()?;
    let count = bitmap.len();
    if count == 0 {
        return None;
    }
    let index = index.min(count - 1);
    let image = bitmap.image(index)?;
    image.format().ok()?;
    let (base_width, base_height) = (image.width(), image.height());
    if base_width == 0 || base_height == 0 {
        return None;
    }
    let level = thumbnail_level(base_width, base_height, (image.mipmap_levels() as usize).max(1), MAX_TEXTURE_EDGE) as u32;
    let (w, h) = ((base_width >> level).max(1) as usize, (base_height >> level).max(1) as usize);
    // `downscale_rgba`'s size for a level still above the edge.
    let (width, height) = if w.max(h) <= MAX_TEXTURE_EDGE as usize {
        (w, h)
    } else {
        let scale = (MAX_TEXTURE_EDGE as f32 / w.max(h) as f32).min(1.0);
        (((w as f32 * scale).round() as usize).max(1), ((h as f32 * scale).round() as usize).max(1))
    };
    let (source, path) = (source.clone(), path.to_owned());
    let texels = super::Texels::lazy(width, height, move || {
        crate::app::export::load_referenced_tag_from_source(&source, &path, "bitmap", *b"bitm")
            .ok()
            .and_then(|tag| decode_thumbnail(&tag, index, MAX_TEXTURE_EDGE).ok())
            .filter(|decoded| decoded.width == width && decoded.height == height)
            .map(|decoded| decoded.rgba)
            .unwrap_or_default()
    });
    Some((Arc::new(texels), width, height))
}

/// [`bitmap_stored_levels`] for a flat at `width × height`, each level's
/// texels decoded (from the tags again) only when read.
fn lazy_stored_levels(source: &TagSource, path: &str, tag: &blam_tags::TagFile, index: usize, width: usize, height: usize) -> Arc<[Image]> {
    let Some(stored) = blam_tags::bitmap::Bitmap::new(tag).ok().and_then(|bitmap| {
        let image = bitmap.image(index)?;
        (!image.is_cube() && !image.is_volume() && !image.is_array()).then(|| (image.width(), image.height(), image.mipmap_levels().max(1)))
    }) else {
        return Arc::from(Vec::new());
    };
    let (base_width, base_height, levels) = stored;
    let side = |size: u32, level: u32| (size >> level).max(1) as usize;
    let Some(first) = (0..levels).find(|&level| side(base_width, level) == width && side(base_height, level) == height) else {
        return Arc::from(Vec::new());
    };
    (first + 1..levels)
        .map(|level| {
            let (w, h) = (side(base_width, level), side(base_height, level));
            let (source, path) = (source.clone(), path.to_owned());
            let texels = super::Texels::lazy(w, h, move || {
                crate::app::export::load_referenced_tag_from_source(&source, &path, "bitmap", *b"bitm")
                    .ok()
                    .and_then(|tag| crate::app::editor::build_bitmap_preview(&tag, index, level as usize).ok())
                    .filter(|data| data.width as usize == w && data.height as usize == h)
                    .map(|data| data.rgba)
                    .unwrap_or_default()
            });
            Image::Flat(TextureImage { rgba: Arc::new(texels), width: w, height: h, repeat_x: true, repeat_y: true, scale: [1.0, 1.0] })
        })
        .collect()
}

/// Decode a map in the shape its sampler asks for.
pub(in crate::app::model_preview) fn decode_image(
    reader: &TagReader,
    path: &str,
    kind: SamplerKind,
    index: usize,
) -> Option<Image> {
    let tag = reader.load(path, "bitmap", *b"bitm").ok()?;
    if kind == SamplerKind::Texture2D {
        // Decoded only when a CPU reader asks (`Texels`): a map the GPU takes
        // as its stored blocks keeps no capped copy (H4-WARTHOG).
        let (rgba, width, height) = lazy_thumbnail(&reader.source, path, &tag, index)?;
        let image = Image::Flat(TextureImage {
            rgba: Arc::clone(&rgba),
            width,
            height,
            repeat_x: true,
            repeat_y: true,
            scale: [1.0, 1.0],
        });
        // MIP-RULE: the levels the game uploads past it, found again by
        // its texels wherever the image goes (`stored_levels`), each decoded
        // only when read.
        register_flat_levels(&rgba, lazy_stored_levels(&reader.source, path, &tag, index, width, height));
        // The bitmap's own levels at its own size, read as Halo 2's and
        // Halo CE's dx9 passes read a decode (linear), for a renderer that
        // uploads them as the game does (H4-WARTHOG); a gen3 decode replaces
        // this with its own texels (`read_gen3_bitmap`).
        #[cfg(feature = "wgpu-preview")]
        if let Some(blocks) = crate::app::model_preview::gen3::materials::stored_blocks_of(
            &reader.source,
            path,
            &tag,
            index,
            crate::app::model_preview::common::image::ImageTexels::Linear,
        )
        .filter(|blocks| !blocks.cube)
        {
            crate::app::model_preview::gen3::materials::register_flat_blocks(&rgba, Arc::new(blocks));
        }
        return Some(image);
    }
    let bitmap = blam_tags::bitmap::Bitmap::new(&tag).ok()?;
    let image = bitmap.image(index)?;
    let (width, height) = (image.width(), image.height());
    image.format().ok()?;
    // Each face or the volume decoded (from the tags again) only when read
    // (H4-WARTHOG); where its bytes are not all there, no image, as before.
    if kind == SamplerKind::Cube {
        if !image.is_cube() || (0..6).any(|face| image.cube_face_bytes(face).is_err()) {
            return None;
        }
        let faces = std::array::from_fn(|face| {
            lazy_from_tag(&reader.source, path, index, width as usize, height as usize, move |image, palette| {
                let format = image.format().ok()?;
                blam_tags::bitmap::decode::decode_to_rgba8(format, image.width(), image.height(), image.cube_face_bytes(face as u32).ok()?, palette).ok()
            })
        });
        let image = Image::Cube { size: width as usize, faces };
        register_cube_blocks(&reader.source, path, &tag, index, &image);
        return Some(image);
    }
    let depth = image.depth() as usize;
    let slices_there = (0..depth as u32).all(|at| if image.is_array() { array_layer_bytes(&image, at, 0).is_some() } else { image.volume_slice_bytes(at).is_ok() });
    if !slices_there {
        return None;
    }
    let rgba = lazy_from_tag(&reader.source, path, index, width as usize, height as usize * depth, move |image, palette| {
        let format = image.format().ok()?;
        let mut rgba = Vec::new();
        for at in 0..image.depth() {
            let slice = if image.is_array() { array_layer_bytes(image, at, 0)? } else { image.volume_slice_bytes(at).ok()? };
            rgba.extend(blam_tags::bitmap::decode::decode_to_rgba8(format, image.width(), image.height(), slice, palette).ok()?);
        }
        Some(rgba)
    });
    Some(Image::Volume { width: width as usize, height: height as usize, depth, rgba })
}

/// Texels of `width × height` that `decode` makes from image `index` of the
/// bitmap at `path`, read again from `source` when first asked for.
fn lazy_from_tag(
    source: &TagSource,
    path: &str,
    index: usize,
    width: usize,
    height: usize,
    decode: impl Fn(&blam_tags::bitmap::BitmapImage<'_>, blam_tags::bitmap::P8Palette) -> Option<Vec<u8>> + Send + Sync + 'static,
) -> Arc<super::Texels> {
    let (source, path) = (source.clone(), path.to_owned());
    Arc::new(super::Texels::lazy(width, height, move || {
        crate::app::export::load_referenced_tag_from_source(&source, &path, "bitmap", *b"bitm")
            .ok()
            .and_then(|tag| {
                let bitmap = blam_tags::bitmap::Bitmap::new(&tag).ok()?;
                let image = bitmap.image(index)?;
                decode(&image, bitmap.p8_palette())
            })
            .unwrap_or_default()
    }))
}

/// A cube decode's stored blocks, read as Halo 2's and Halo CE's dx9
/// passes read a decode (linear): every game's cube goes up as its BC
/// cube where the GPU reads it (H4-WARTHOG); a gen3 read replaces this with
/// its own texels.
fn register_cube_blocks(source: &TagSource, path: &str, tag: &blam_tags::TagFile, index: usize, image: &Image) {
    #[cfg(feature = "wgpu-preview")]
    if let Some(blocks) = crate::app::model_preview::gen3::materials::stored_blocks_of(source, path, tag, index, crate::app::model_preview::common::image::ImageTexels::Linear)
        .filter(|blocks| blocks.cube)
        && let Image::Cube { faces, .. } = image
    {
        crate::app::model_preview::gen3::materials::register_flat_blocks(&faces[0], Arc::new(blocks));
    }
    #[cfg(not(feature = "wgpu-preview"))]
    let _ = (source, path, tag, index, image);
}

/// [`bitmap_stored_levels`] with each level decoded (from `source` again)
/// only when read: a flat's ([`lazy_stored_levels`]), a cube's and a
/// volume's; a texture array's as the eager rule reads it.
pub(in crate::app::model_preview) fn bitmap_stored_levels_lazy(source: &TagSource, path: &str, tag: &blam_tags::TagFile, index: usize, image: &Image) -> Arc<[Image]> {
    let Some((base_width, base_height, levels, is_cube, is_volume, depth)) = blam_tags::bitmap::Bitmap::new(tag).ok().and_then(|bitmap| {
        let stored = bitmap.image(index)?;
        Some((stored.width(), stored.height(), stored.mipmap_levels().max(1), stored.is_cube(), stored.is_volume(), stored.depth()))
    }) else {
        return Arc::from(Vec::new());
    };
    let side = |size: u32, level: u32| (size >> level).max(1) as usize;
    match image {
        Image::Flat(top) if !is_cube && !is_volume => lazy_stored_levels(source, path, tag, index, top.width, top.height),
        Image::Cube { size, .. } if is_cube && *size == base_width as usize => (1..levels)
            .map(|level| {
                let edge = side(base_width, level);
                let faces = std::array::from_fn(|face| {
                    lazy_from_tag(source, path, index, edge, edge, move |image, palette| {
                        let format = image.format().ok()?;
                        let data = image.cube_face_level_bytes(level, face as u32).ok()?;
                        blam_tags::bitmap::decode::decode_to_rgba8(format, edge as u32, edge as u32, data, palette).ok()
                    })
                });
                Image::Cube { size: edge, faces }
            })
            .collect(),
        Image::Volume { width, height, depth: top_depth, .. }
            if is_volume && *width == base_width as usize && *height == base_height as usize && *top_depth == depth as usize =>
        {
            (1..levels)
                .map(|level| {
                    let (w, h, d) = (side(base_width, level), side(base_height, level), side(depth, level));
                    let rgba = lazy_from_tag(source, path, index, w, h * d, move |image, palette| {
                        let format = image.format().ok()?;
                        let mut rgba = Vec::new();
                        for slice in 0..d as u32 {
                            let data = image.volume_level_bytes(level, slice).ok()?;
                            rgba.extend(blam_tags::bitmap::decode::decode_to_rgba8(format, w as u32, h as u32, data, palette).ok()?);
                        }
                        Some(rgba)
                    });
                    Image::Volume { width: w, height: h, depth: d, rgba }
                })
                .collect()
        }
        _ => bitmap_stored_levels(tag, index, image),
    }
}

/// [`decode_image`] in a shared `Arc`, with the levels its bitmap stores
/// registered for a cube or volume too ([`stored_levels`]), which
/// [`decode_image`] cannot do for an image it hands back by value. For a
/// game bitmap a renderer uploads without carrying its levels itself.
pub(in crate::app::model_preview) fn decode_game_image(
    reader: &TagReader,
    path: &str,
    kind: SamplerKind,
    index: usize,
) -> Option<Arc<Image>> {
    let image = Arc::new(decode_image(reader, path, kind, index)?);
    if !matches!(*image, Image::Flat(_))
        && let Ok(tag) = reader.load(path, "bitmap", *b"bitm")
    {
        register_whole_levels(&image, bitmap_stored_levels_lazy(&reader.source, path, &tag, index, &image));
    }
    Some(image)
}

/// MIP-RULE: the levels image `index` of `tag` stores past `image` (its
/// decode), as the game uploads them. No engine generates mips at runtime:
/// every bitmap texture is created at `mipmap count + 1` levels from the
/// bitmap's own pixel data (Ares `allocate_2d/cube/volume_texture`,
/// `rasterizer_textures_cache.cpp`; Reach X360 0x826ACBB0; Halo 4 X360
/// 0x83B00698; Halo 2 MCC 0x90AEE0; Halo CE's classic path
/// `hcex_tex_2d_copytohw` 0x823F0478, `pctCreate(.., mipmap count + 1)`),
/// so a bitmap built without mips is one level, sampled at level 0 at any
/// distance.
///
/// Empty for `mipmap count` 0. A flat decoded below its tag's size
/// (`decode_thumbnail` takes the largest level within `MAX_TEXTURE_EDGE`)
/// continues from the level it is. A level that does not decode at its
/// size ends the levels there: the ones before it are still the game's,
/// and a generated chain never is. Empty where the stored levels cannot
/// continue `image` at all (a cube or volume not at its tag's size, a
/// texture array, whose layers' chains a volume cannot hold).
pub(in crate::app::model_preview) fn bitmap_stored_levels(
    tag: &blam_tags::TagFile,
    index: usize,
    image: &Image,
) -> Arc<[Image]> {
    let levels = || -> Option<Vec<Image>> {
        let bitmap = blam_tags::bitmap::Bitmap::new(tag).ok()?;
        let stored = bitmap.image(index)?;
        let (width, height, levels) = (stored.width(), stored.height(), stored.mipmap_levels().max(1));
        let side = |size: u32, level: u32| (size >> level).max(1) as usize;
        Some(match image {
            Image::Flat(top) if !stored.is_cube() && !stored.is_volume() && !stored.is_array() => {
                let first = (0..levels).find(|&level| side(width, level) == top.width && side(height, level) == top.height)?;
                (first + 1..levels)
                    .map_while(|level| {
                        let data = crate::app::editor::build_bitmap_preview(tag, index, level as usize).ok()?;
                        let (width, height) = (side(width, level), side(height, level));
                        let texels = width * height * 4;
                        let fits = data.width as usize == width && data.height as usize == height && data.rgba.len() >= texels;
                        fits.then(|| {
                            let mut rgba = data.rgba;
                            rgba.truncate(texels);
                            Image::Flat(TextureImage {
                                rgba: Arc::new(rgba.into()),
                                width,
                                height,
                                repeat_x: top.repeat_x,
                                repeat_y: top.repeat_y,
                                scale: top.scale,
                            })
                        })
                    })
                    .collect()
            }
            Image::Cube { size, .. } if stored.is_cube() && *size == width as usize => {
                let format = stored.format().ok()?;
                (1..levels)
                    .map_while(|level| {
                        let edge = side(width, level);
                        let face = |face: u32| {
                            let data = stored.cube_face_level_bytes(level, face).ok()?;
                            blam_tags::bitmap::decode::decode_to_rgba8(format, edge as u32, edge as u32, data, bitmap.p8_palette()).ok()
                        };
                        let faces = [face(0)?, face(1)?, face(2)?, face(3)?, face(4)?, face(5)?];
                        Some(Image::cube_of(edge, faces))
                    })
                    .collect()
            }
            // A volume's levels lie level-major, each its slices one after
            // another (`volume_level_bytes`).
            Image::Volume { width: top_width, height: top_height, depth: top_depth, .. }
                if stored.is_volume()
                    && *top_width == width as usize
                    && *top_height == height as usize
                    && *top_depth == stored.depth() as usize =>
            {
                let format = stored.format().ok()?;
                let depth = stored.depth();
                (1..levels)
                    .map_while(|level| {
                        let (width, height, depth) = (side(width, level), side(height, level), side(depth, level));
                        let mut rgba = Vec::with_capacity(width * height * depth * 4);
                        for slice in 0..depth as u32 {
                            let data = stored.volume_level_bytes(level, slice).ok()?;
                            rgba.extend(blam_tags::bitmap::decode::decode_to_rgba8(format, width as u32, height as u32, data, bitmap.p8_palette()).ok()?);
                        }
                        Some(Image::volume_of(width, height, depth, rgba))
                    })
                    .collect()
            }
            _ => Vec::new(),
        })
    };
    levels().unwrap_or_default().into()
}

/// What [`stored_levels`] keys an image's levels by: a flat's shared texels
/// (which every clone of its `TextureImage` keeps, as the slot maps clone
/// it), or a cube's or volume's own `Arc`. The `Weak` keeps the allocation,
/// so its address names no other image while the entry lives.
enum LevelsHolder {
    Flat(std::sync::Weak<super::Texels>),
    Whole(std::sync::Weak<Image>),
}

impl LevelsHolder {
    fn alive(&self) -> bool {
        match self {
            Self::Flat(weak) => weak.strong_count() > 0,
            Self::Whole(weak) => weak.strong_count() > 0,
        }
    }
}

/// Every decoded game bitmap's stored levels, by [`LevelsHolder`] address,
/// and the size the table had when its dead entries were last dropped.
type LevelsTable = (std::collections::HashMap<usize, (LevelsHolder, Arc<[Image]>)>, usize);

static STORED_LEVELS: std::sync::LazyLock<std::sync::Mutex<LevelsTable>> = std::sync::LazyLock::new(Default::default);

fn register_levels(key: usize, holder: LevelsHolder, levels: Arc<[Image]>) {
    let Ok(mut table) = STORED_LEVELS.lock() else {
        return;
    };
    let (entries, pruned) = &mut *table;
    // Images dropped since (a load replaced) give up their levels, at most
    // once each time the table doubles.
    if entries.len() >= (*pruned * 2).max(256) {
        entries.retain(|_, (holder, _)| holder.alive());
        *pruned = entries.len();
    }
    entries.insert(key, (holder, levels));
}

/// Register `levels` as what a flat decode whose texels are `rgba` stores.
pub(in crate::app::model_preview) fn register_flat_levels(rgba: &Arc<super::Texels>, levels: Arc<[Image]>) {
    register_levels(Arc::as_ptr(rgba) as usize, LevelsHolder::Flat(Arc::downgrade(rgba)), levels);
}

/// Register `levels` as what `image` (a cube or volume decode) stores.
pub(in crate::app::model_preview) fn register_whole_levels(image: &Arc<Image>, levels: Arc<[Image]>) {
    register_levels(Arc::as_ptr(image) as usize, LevelsHolder::Whole(Arc::downgrade(image)), levels);
}

/// MIP-RULE: the levels the game bitmap `image` was decoded from stores past
/// it ([`bitmap_stored_levels`]), wherever the decode has gone since:
/// `None` for an image no bitmap decode registered (the UI's, the grid's,
/// a generated or recolored map), which keeps a generated chain. A flat is
/// found by its texels (any `TextureImage` sharing them); a cube or volume
/// only through the `Arc` [`decode_game_image`] made (a `&Image` borrowed
/// from it), so a copy of one is not found.
pub(in crate::app::model_preview) fn stored_levels(image: &Image) -> Option<Arc<[Image]>> {
    let (key, flat) = match image {
        Image::Flat(flat) => (Arc::as_ptr(&flat.rgba) as usize, true),
        _ => (std::ptr::from_ref(image) as usize, false),
    };
    let table = STORED_LEVELS.lock().ok()?;
    let (holder, levels) = table.0.get(&key)?;
    let matches = match holder {
        LevelsHolder::Flat(_) => flat,
        LevelsHolder::Whole(_) => !flat,
    };
    (matches && holder.alive()).then(|| Arc::clone(levels))
}

/// One layer of a texture array at mip `level`. Each layer keeps its whole
/// chain, one after another (`globals\global_render_texture` is 14 chains
/// of 21844 bytes), where a volume's slices lie together a level at a time.
pub(in crate::app::model_preview) fn array_layer_bytes<'a>(
    image: &blam_tags::bitmap::BitmapImage<'a>,
    layer: u32,
    level: u32,
) -> Option<&'a [u8]> {
    let format = image.format().ok()?;
    let (width, height) = (image.width(), image.height());
    let chain = format.surface_bytes(width, height, image.mipmap_levels());
    let before = format.surface_bytes(width, height, level);
    let size = format.level_bytes((width >> level).max(1), (height >> level).max(1));
    let start = usize::try_from(layer as u64 * chain + before).ok()?;
    image
        .pixel_bytes()
        .ok()?
        .get(start..start.checked_add(size as usize)?)
}

#[cfg(test)]
mod stored_level_tests {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;

    fn flat(rgba: &Arc<super::super::Texels>, side: usize) -> Image {
        Image::Flat(TextureImage { rgba: Arc::clone(rgba), width: side, height: side, repeat_x: true, repeat_y: true, scale: [1.0, 1.0] })
    }

    fn sides(levels: &[Image]) -> Vec<usize> {
        levels
            .iter()
            .map(|level| match level {
                Image::Flat(flat) => flat.width,
                Image::Cube { size, .. } => *size,
                Image::Volume { width, .. } => *width,
            })
            .collect()
    }

    /// MIP-RULE: a flat's registered levels are found by its texels, from
    /// any `TextureImage` sharing them (the slot maps' clones); a cube's
    /// only through its own `Arc`. The
    /// controls: an image no decode registered (the same texel values) and
    /// a copy of the cube find none.
    #[test]
    fn registered_levels_follow_the_decode() {
        let rgba = Arc::new(vec![9u8; 4 * 4 * 4].into());
        let one = Arc::new(vec![1u8; 4].into());
        register_flat_levels(&rgba, Arc::from(vec![flat(&Arc::new(vec![5u8; 16].into()), 2), flat(&one, 1)]));
        let found = stored_levels(&flat(&rgba, 4)).expect("registered");
        assert_eq!(sides(&found), [2, 1]);
        let Image::Flat(top) = flat(&rgba, 4) else { unreachable!() };
        assert_eq!(stored_levels(&Image::Flat(TextureImage { scale: [2.0, 2.0], ..top })).map(|levels| levels.len()), Some(2), "a clone of the slot image");
        // A bitmap built without mips registers none: one level.
        let bare = Arc::new(vec![3u8; 4 * 4 * 4].into());
        register_flat_levels(&bare, Arc::from(Vec::new()));
        assert_eq!(stored_levels(&flat(&bare, 4)).map(|levels| levels.len()), Some(0));
        // The controls.
        assert!(stored_levels(&flat(&Arc::new(vec![9u8; 64].into()), 4)).is_none(), "same texels, not the decode");
        let cube = Arc::new(Image::cube_of(2, std::array::from_fn(|_| vec![7u8; 16])));
        register_whole_levels(&cube, Arc::from(vec![Image::cube_of(1, std::array::from_fn(|_| vec![7u8; 4]))]));
        assert_eq!(stored_levels(&cube).map(|levels| sides(&levels)), Some(vec![1]));
        let copy = Image::cube_of(2, std::array::from_fn(|_| vec![7u8; 16]));
        assert!(stored_levels(&copy).is_none(), "a copy of a cube is not found");
    }

    /// With `BLAM_TEST_H3EK`: `decode_image` registers what the bitmap
    /// stores. The elite's head diffuse, built with no mips, is one level
    /// (its eyes, which a generated chain blurred far off); the helmet's
    /// stores eight; `decode_game_image` registers a cube's too, all its
    /// stored levels.
    #[test]
    fn a_decode_registers_its_bitmaps_levels() {
        let Some(source) = kit_source(GameId::Halo3) else {
            eprintln!("Halo 3 kit not set: skipped");
            return;
        };
        let reader = TagReader::with_game_shaders(&source, true);
        let count = |path: &str| {
            let image = decode_image(&reader, path, SamplerKind::Texture2D, 0).expect(path);
            stored_levels(&image).map(|levels| levels.len())
        };
        let head = count("objects\\characters\\elite\\bitmaps\\newelitehead_diffuse");
        let helmet = count("objects\\characters\\elite\\bitmaps\\elite_helmet_diffuse");
        eprintln!("newelitehead_diffuse: {head:?} levels past the top; elite_helmet_diffuse: {helmet:?}");
        assert_eq!(head, Some(0));
        assert_eq!(helmet, Some(8));
    }

    /// With the Halo CE kit: a Halo CE map's decode registers its stored
    /// levels, `mipmap count` of them past a top at the tag's size (MIP-RULE:
    /// the classic upload, `hcex_tex_2d_copytohw` 0x823F0478, creates
    /// `mipmap count + 1`), where before both renderers generated a chain.
    #[test]
    fn a_halo_ce_decode_registers_its_bitmaps_levels() {
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("Halo CE kit not set: skipped");
            return;
        };
        let reader = TagReader::new(&source);
        let path = "characters\\cyborg\\bitmaps\\cyborg";
        let Ok(tag) = reader.load(path, "bitmap", *b"bitm") else {
            eprintln!("{path} not in the kit: skipped");
            return;
        };
        let bitmap = blam_tags::bitmap::Bitmap::new(&tag).expect("a bitmap");
        let stored = bitmap.image(0).expect("image 0");
        let image = decode_image(&reader, path, SamplerKind::Texture2D, 0).expect(path);
        let Image::Flat(top) = &image else { panic!("flat") };
        let first = (0..stored.mipmap_levels()).find(|&level| (stored.width() >> level).max(1) as usize == top.width).expect("a stored level");
        let levels = stored_levels(&image).expect("registered");
        eprintln!("{path}: {} levels past the decoded level {first} of {}", levels.len(), stored.mipmap_levels());
        assert_eq!(levels.len() as u32, stored.mipmap_levels() - 1 - first);
    }

    /// H4-WARTHOG, with `BLAM_TEST_H4EK` and `BLAM_TEST_H2EK`: a game map's
    /// decode is made only when read, and then reads what the eager decode
    /// read: its top texel for texel (`decode_thumbnail`) and each stored
    /// level (`bitmap_stored_levels`), at the same sizes, for every reader
    /// that asks. The control: before the read nothing is decoded, and after
    /// it the texels are.
    #[test]
    fn a_game_map_decodes_on_demand_to_what_the_eager_decode_read() {
        let cases = [
            (GameId::Halo4, "objects\\vehicles\\human\\storm_warthog\\bitmaps\\storm_warthog_default\\storm_warthogexterior_diff"),
            (GameId::Halo4, "objects\\vehicles\\human\\storm_warthog\\bitmaps\\storm_warthog_default\\storm_warthog_detail_metal_normal"),
            (GameId::Halo2, "objects\\characters\\masterchief\\bitmaps\\masterchief_bump"),
        ];
        for (game, path) in cases {
            let Some(source) = kit_source(game) else { continue };
            let reader = TagReader::with_game_shaders(&source, true);
            let Some(Image::Flat(lazy)) = decode_image(&reader, path, SamplerKind::Texture2D, 0) else { panic!("{path} decodes") };
            assert!(!lazy.rgba.is_decoded(), "{path}: nothing decoded before a read");
            let tag = reader.load(path, "bitmap", *b"bitm").expect("the tag");
            let eager = decode_thumbnail(&tag, 0, MAX_TEXTURE_EDGE).expect("the eager decode");
            assert_eq!((lazy.width, lazy.height), (eager.width, eager.height), "{path}: the size");
            assert!(lazy.rgba.as_slice() == eager.rgba.as_slice(), "{path}: the top level");
            assert!(lazy.rgba.is_decoded(), "{path}: decoded once read");
            let image = Image::Flat(lazy);
            let found = stored_levels(&image).expect("its levels");
            let before = bitmap_stored_levels(&tag, 0, &image);
            assert_eq!(found.len(), before.len(), "{path}: the level count");
            for (level, (now, then)) in found.iter().zip(before.iter()).enumerate() {
                let (Image::Flat(now), Image::Flat(then)) = (now, then) else { panic!("flat levels") };
                assert_eq!((now.width, now.height), (then.width, then.height), "{path}: level {level}'s size");
                assert!(now.rgba.as_slice() == then.rgba.as_slice(), "{path}: level {level}");
            }
            println!("{path}: {}×{} and {} levels decode on demand as before", eager.width, eager.height, found.len());
        }
    }

    /// The eager decode `decode_image` made before H4-WARTHOG, of a cube's
    /// faces or a volume's slices.
    fn eager_whole(tag: &blam_tags::TagFile, kind: SamplerKind) -> Vec<Vec<u8>> {
        let bitmap = blam_tags::bitmap::Bitmap::new(tag).unwrap();
        let image = bitmap.image(0).unwrap();
        let format = image.format().unwrap();
        let decode = |data: &[u8]| blam_tags::bitmap::decode::decode_to_rgba8(format, image.width(), image.height(), data, bitmap.p8_palette()).unwrap();
        match kind {
            SamplerKind::Cube => (0..6).map(|face| decode(image.cube_face_bytes(face).unwrap())).collect(),
            _ => vec![(0..image.depth()).flat_map(|slice| decode(image.volume_slice_bytes(slice).unwrap())).collect()],
        }
    }

    /// The texels of a cube's faces or a volume, in order.
    fn whole_texels(image: &Image) -> Vec<&Arc<super::super::Texels>> {
        match image {
            Image::Cube { faces, .. } => faces.iter().collect(),
            Image::Volume { rgba, .. } => vec![rgba],
            Image::Flat(flat) => vec![&flat.rgba],
        }
    }

    /// H4-WARTHOG, with each kit present: a cube map's faces and a volume's
    /// slices are decoded only when read, and then read what the eager
    /// decode read, the top and every stored level (`bitmap_stored_levels`
    /// eagerly against `bitmap_stored_levels_lazy`). The control: nothing is
    /// decoded before the read.
    #[test]
    fn cube_maps_and_volumes_decode_on_demand_to_what_the_eager_decode_read() {
        let cases = [
            (GameId::Halo2, "objects\\bitmaps\\reflection_maps\\vehicle_glass", SamplerKind::Cube),
            (GameId::Halo2, "rasterizer\\plasma_shield_noise", SamplerKind::Volume),
            (GameId::Halo3, "shaders\\default_bitmaps\\bitmaps\\default_dynamic_cube_map", SamplerKind::Cube),
            (GameId::HaloReach, "shaders\\default_bitmaps\\bitmaps\\default_dynamic_cube_map", SamplerKind::Cube),
            (GameId::Halo4, "shaders\\default_bitmaps\\bitmaps\\default_dynamic_cube_map", SamplerKind::Cube),
        ];
        let mut checked = 0;
        for (game, path, kind) in cases {
            let Some(source) = kit_source(game) else { continue };
            let reader = TagReader::with_game_shaders(&source, true);
            let Ok(tag) = reader.load(path, "bitmap", *b"bitm") else {
                eprintln!("{game:?} {path}: not in this kit");
                continue;
            };
            let image = decode_game_image(&reader, path, kind, 0).unwrap_or_else(|| panic!("{path} decodes"));
            let texels = whole_texels(&image);
            assert!(texels.iter().all(|texels| !texels.is_decoded()), "{path}: the control, nothing decoded before a read");
            let eager = eager_whole(&tag, kind);
            assert_eq!(texels.len(), eager.len());
            for (at, (lazy, eager)) in texels.iter().zip(&eager).enumerate() {
                assert!(lazy.as_slice() == eager.as_slice(), "{path}: face or volume {at}");
            }
            let lazy_levels = stored_levels(&image).expect("its registered levels");
            let eager_levels = bitmap_stored_levels(&tag, 0, &image);
            assert_eq!(lazy_levels.len(), eager_levels.len(), "{path}: the level count");
            for (level, (lazy, eager)) in lazy_levels.iter().zip(eager_levels.iter()).enumerate() {
                for (now, then) in whole_texels(lazy).into_iter().zip(whole_texels(eager)) {
                    assert!(now.as_slice() == then.as_slice(), "{path}: level {level}");
                }
            }
            println!("{game:?} {path}: {} texel sets and {} levels decode on demand as before", texels.len(), lazy_levels.len());
            checked += 1;
        }
        if checked == 0 {
            eprintln!("no kit with a cube or volume case: nothing checked");
        }
    }

    /// H4-WARTHOG: a decode that fails or comes back short reads as zeros of
    /// its promised size, so a reader indexing that size never reads past
    /// the end, and asking whether it is whole decodes nothing. The control:
    /// eager texels that short are not whole.
    #[test]
    fn a_failed_decode_reads_as_zeros_of_its_size() {
        let failed = Arc::new(super::super::Texels::lazy(2, 2, Vec::new));
        let flat = TextureImage { rgba: Arc::clone(&failed), width: 2, height: 2, repeat_x: true, repeat_y: true, scale: [1.0, 1.0] };
        assert!(flat.whole(), "whole before a read, by construction");
        assert!(!failed.is_decoded(), "asking decoded nothing");
        assert_eq!(failed.as_slice(), &[0u8; 16][..], "zeros of the promised size");
        let short = super::super::Texels::lazy(2, 2, || vec![9; 4]);
        assert_eq!(&short[..4], &[9; 4][..]);
        assert_eq!(short.len(), 16, "padded to the promised size");
        let control = TextureImage { rgba: super::super::Texels::shared(vec![9; 4]), width: 2, height: 2, repeat_x: true, repeat_y: true, scale: [1.0, 1.0] };
        assert!(!control.whole(), "the control: eager texels short of the size are not whole");
    }
}
