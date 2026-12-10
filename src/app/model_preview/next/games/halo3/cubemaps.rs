//! Halo 3's dynamic cubemaps in a level: which image of which BSP's cubemap
//! bitmap each drawn thing binds as `dynamic_environment_map_0/1`, and the
//! texture source that loads it. Owned by B-7.
//!
//! The rules (1-h3-level E.2.2, 2-h3-placed §4):
//! - a cluster mesh part (and water): both maps = the cluster list's entry
//!   0 (`NONE` for an empty list), blend 1 (Ares
//!   `render/render_structure.cpp:1050`, G `sub_1802B6B5C`);
//! - an instanced-geometry instance: both maps = its stored `cubemap 0 bitmap
//!   index`, as stored; `cubemap 1` and the blend are never read. Kit sbsps
//!   hold 0 on every instance outside three maps, so instances reflect image
//!   0 of their BSP: the engine's behaviour, never "improved" by a nearer
//!   pick;
//! - an object: the nearest entry of its cluster's list
//!   ([`super::objects::nearest_cluster_cubemap`]), blend 1 when still;
//! - the extern resolves (`render_method_submit_dynamic_cubemap`, Ares
//!   `render_method_submit.cpp:346–385`): a valid index of an active BSP
//!   whose reference names a cubemap bitmap with that many images → that
//!   image; otherwise the default cube texture. Clamp on every axis,
//!   trilinear; `dynamic_environment_blend` = the blend.
//!
//! The cluster lists are E-F's (`structure_bsp_build_cubemaps_from_scenario`
//! through E-H); when the scenario has no cubemaps the tool leaves the
//! sbsp's own lists, which E-B keeps (`StructureClusterInfo::cubemaps`).

use std::path::PathBuf;

use blam_sim::cubemaps::cubemap::ClusterCubemaps;
use blam_sim::scenario::scenario_constants::BspIndex;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structures::{InstanceInfo, StructureClusterInfo};
use blam_sim::tag_files::{TagProvider, TagRef};
use blam_tags::TagFile;
use blam_tags::bitmap::Bitmap;
use blam_tags::game::GameId;

use crate::app::model_preview::next::cache::textures::{OwnedTexture, TextureKey, TextureSource};
use crate::app::model_preview::next::gpu::{Filter, SamplerState, TextureKind};

/// `rasterizer_globals` `default bitmaps[2]`: the default dynamic cube map.
pub const DEFAULT_DYNAMIC_CUBE_MAP: &str = "shaders\\default_bitmaps\\bitmaps\\default_dynamic_cube_map";

/// One loaded BSP's cubemap bitmap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BspCubemaps {
    pub bsp: BspIndex,
    /// The scenario BSP reference's `cubemap bitmap group reference`.
    pub bitmap: Option<TagRef>,
    /// Its image count, once read ([`Halo3Cubemaps::read_image_counts`]).
    pub images: Option<usize>,
}

/// What a drawn thing binds as its two dynamic cubemaps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CubemapChoice {
    /// Image `image` of the bitmap at `path`.
    Bitmap { path: String, image: u32 },
    /// The default cube texture.
    Default,
}

/// The level's cubemap bitmaps, per `Level::bsps` entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Halo3Cubemaps {
    pub bsps: Vec<BspCubemaps>,
}

impl Halo3Cubemaps {
    pub fn new(level: &Level) -> Self {
        let bsps = level
            .bsps
            .iter()
            .map(|b| BspCubemaps {
                bsp: b.index,
                bitmap: level.scenario.bsps.get(usize::from(b.index)).and_then(|s| s.cubemap_bitmaps.clone()),
                images: None,
            })
            .collect();
        Self { bsps }
    }

    /// Read each bitmap's image count (a bitmap that will not read keeps
    /// `None`, and every index into it resolves to the default).
    pub fn read_image_counts(&mut self, p: &mut dyn TagProvider) -> Vec<String> {
        let mut warnings = Vec::new();
        for b in &mut self.bsps {
            let Some(r) = &b.bitmap else { continue };
            match p.read_tag(&r.group, &r.path) {
                Ok(tag) => match Bitmap::new(&tag) {
                    Ok(bitmap) => b.images = Some(bitmap.len()),
                    Err(error) => warnings.push(format!("{}: {error}", r.path)),
                },
                Err(error) => warnings.push(format!("{}: {error}", r.path)),
            }
        }
        warnings
    }

    /// `render_method_submit_dynamic_cubemap`'s resolve: `index` of `bsp`'s
    /// bitmap if the BSP is loaded, has a bitmap and `index` is below its
    /// image count (unknown counts accept any index ≥ 0); else the default.
    pub fn resolve(&self, bsp: BspIndex, index: Option<u16>) -> CubemapChoice {
        let Some(index) = index else { return CubemapChoice::Default };
        let Some(b) = self.bsps.iter().find(|b| b.bsp == bsp) else { return CubemapChoice::Default };
        let Some(r) = &b.bitmap else { return CubemapChoice::Default };
        if b.images.is_some_and(|n| usize::from(index) >= n) {
            return CubemapChoice::Default;
        }
        CubemapChoice::Bitmap { path: r.path.clone(), image: u32::from(index) }
    }

    /// The texture key a choice loads under.
    pub fn texture_key(choice: &CubemapChoice) -> TextureKey {
        match choice {
            CubemapChoice::Bitmap { path, image } => TextureKey::new(path, *image),
            CubemapChoice::Default => TextureKey::new(DEFAULT_DYNAMIC_CUBE_MAP, 0),
        }
    }
}

/// The sampler the extern binds: clamp on all axes, trilinear.
pub fn cubemap_sampler() -> SamplerState {
    SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Trilinear, anisotropy: 1, border: None }
}

/// A cluster part's cubemap: entry 0 of the cluster's list (E-F's rebuilt
/// lists when the scenario has cubemaps, else the sbsp's own); `None` for
/// an empty list.
pub fn structure_part_cubemap(lists: Option<&ClusterCubemaps>, cluster: &StructureClusterInfo, cluster_index: u16) -> Option<u16> {
    match lists {
        Some(lists) => lists.clusters.get(usize::from(cluster_index))?.first().map(|e| e.cubemap_bitmap_index),
        None => cluster.cubemaps.first().and_then(|&(_, bitmap)| u16::try_from(bitmap).ok()),
    }
}

/// An instance's cubemap: its stored `cubemap 0 bitmap index` as stored
/// (a missing or negative one is 0, as the importer writes 0).
pub fn instance_cubemap(instance: &InstanceInfo) -> u16 {
    instance.cubemap_index.and_then(|i| u16::try_from(i).ok()).unwrap_or(0)
}

/// Image `image` of a cubemap bitmap as the texture cache uploads it: a
/// cube, its faces level by level as the kits store them.
pub fn cubemap_texture(tag: &TagFile, image: u32) -> Result<OwnedTexture, String> {
    let bitmap = Bitmap::new(tag).map_err(|e| e.to_string())?;
    let image = bitmap.image(image as usize).ok_or_else(|| format!("no image {image}"))?;
    if !image.is_cube() {
        return Err("not a cube map".to_owned());
    }
    Ok(OwnedTexture::Bitmap {
        format: image.format().map_err(|e| e.to_string())?,
        kind: TextureKind::Cube,
        width: image.width(),
        height: image.height(),
        mips: image.mipmap_levels().max(1),
        // The cubes are linear (BC3; alpha is an intensity × 256)
        // `[inferred]`: their curve is not read.
        srgb: false,
        order: image.subresource_order(),
        bytes: image.pixel_bytes().map_err(|e| e.to_string())?.to_vec(),
    })
}

/// A cube image from a loose kit, loaded whenever the cache needs it.
#[derive(Debug, Clone)]
pub struct CubemapSource {
    pub tags_root: PathBuf,
    pub game: GameId,
    pub definitions_root: PathBuf,
    pub choice: CubemapChoice,
}

impl TextureSource for CubemapSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        let (path, image) = match &self.choice {
            CubemapChoice::Bitmap { path, image } => (path.as_str(), *image),
            CubemapChoice::Default => (DEFAULT_DYNAMIC_CUBE_MAP, 0),
        };
        let mut provider =
            crate::app::model_preview::next::level::provider::SourceProvider::loose(&self.tags_root, self.game, &self.definitions_root);
        let tag = provider.read_tag("bitmap", path).map_err(|e| e.to_string())?;
        cubemap_texture(&tag, image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cubemaps() -> Halo3Cubemaps {
        Halo3Cubemaps {
            bsps: vec![
                BspCubemaps { bsp: 0, bitmap: Some(TagRef { group: "bitmap".into(), path: "a_000_cubemaps".into() }), images: Some(3) },
                BspCubemaps { bsp: 1, bitmap: None, images: None },
                BspCubemaps { bsp: 2, bitmap: Some(TagRef { group: "bitmap".into(), path: "a_002_cubemaps".into() }), images: None },
            ],
        }
    }

    #[test]
    fn the_extern_resolves_as_the_engine_does() {
        let c = cubemaps();
        assert_eq!(c.resolve(0, Some(2)), CubemapChoice::Bitmap { path: "a_000_cubemaps".into(), image: 2 });
        assert_eq!(c.resolve(0, Some(3)), CubemapChoice::Default, "past the image count");
        assert_eq!(c.resolve(0, None), CubemapChoice::Default, "an empty list");
        assert_eq!(c.resolve(1, Some(0)), CubemapChoice::Default, "no bitmap on the BSP");
        assert_eq!(c.resolve(5, Some(0)), CubemapChoice::Default, "a BSP not loaded");
        assert_eq!(c.resolve(2, Some(9)), CubemapChoice::Bitmap { path: "a_002_cubemaps".into(), image: 9 }, "an unread count accepts it");
        assert_eq!(Halo3Cubemaps::texture_key(&CubemapChoice::Default).tag.as_ref(), DEFAULT_DYNAMIC_CUBE_MAP);
    }

    #[test]
    fn parts_take_entry_zero_and_instances_their_stored_index() {
        use blam_sim::cubemaps::cubemap::ClusterCubemap;
        use blam_tags::math::RealPoint3d;
        let entry = |bitmap: u16| ClusterCubemap { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, scenario_cubemap_index: 0, cubemap_bitmap_index: bitmap };
        let lists = ClusterCubemaps { clusters: vec![vec![entry(4), entry(1)], vec![]], assigned: Vec::new(), dropped: 0 };
        let stored = StructureClusterInfo { cubemaps: vec![(7, 6)], ..Default::default() };
        assert_eq!(structure_part_cubemap(Some(&lists), &stored, 0), Some(4), "entry 0, not the smallest");
        assert_eq!(structure_part_cubemap(Some(&lists), &stored, 1), None);
        assert_eq!(structure_part_cubemap(None, &stored, 0), Some(6), "without rebuilt lists, the sbsp's own");
        let instance = InstanceInfo { cubemap_index: Some(5), ..Default::default() };
        assert_eq!(instance_cubemap(&instance), 5);
        assert_eq!(instance_cubemap(&InstanceInfo::default()), 0);
    }

    /// Guardian's cubemap bitmap (26 images: 1×128, 25×32, 1-h3-level E.2.1)
    /// loads each image as a cube.
    #[test]
    fn guardian_cubemaps_load_as_cubes() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/guardian/guardian.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\guardian\\guardian", None, &CreationOptions::default()).expect("guardian loads");
        let mut cubemaps = Halo3Cubemaps::new(&level);
        let warnings = cubemaps.read_image_counts(&mut provider);
        let counts: Vec<_> = cubemaps.bsps.iter().map(|b| b.images).collect();
        println!("guardian: cubemap images per BSP {counts:?}, scenario cubemaps {}, {warnings:?}", level.scenario.cubemaps.len());
        let first = cubemaps.bsps.iter().find(|b| b.images.is_some_and(|n| n > 0)).expect("a BSP with cubemaps");
        let n = first.images.unwrap_or(0);
        assert_eq!(n, level.scenario.cubemaps.len(), "one image per scenario cubemap on a one-BSP level");
        let mut sizes = Vec::new();
        for image in 0..n as u32 {
            let source = CubemapSource { tags_root: tags.clone(), game: GameId::Halo3, definitions_root: definitions.clone(), choice: cubemaps.resolve(first.bsp, Some(image as u16)) };
            match source.load().expect("the image loads") {
                OwnedTexture::Bitmap { kind, width, bytes, .. } => {
                    assert_eq!(kind, TextureKind::Cube);
                    assert!(!bytes.is_empty());
                    sizes.push(width);
                }
                OwnedTexture::Raw { .. } => panic!("a bitmap image"),
            }
        }
        println!("guardian: cube sizes {sizes:?}");
        assert_eq!(cubemaps.resolve(first.bsp, Some(n as u16)), CubemapChoice::Default, "one past the last is the default");
    }
}
