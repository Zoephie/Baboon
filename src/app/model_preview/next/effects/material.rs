//! A particle look's material: what `ParticleGl::draw` binds and sets for a
//! system, as a [`MaterialPasses`] the executor draws.
//!
//! - **State** (`ParticleGl::draw`, under `sprite_blending_state`): the
//!   look's blend as `gen3_set_blend` sets it (the Halo 3 materials' own
//!   table, [`pass_state`]), depth tested and not written (written only when
//!   alpha tested, `depth_mask(look.alpha_test)`), both faces, and alpha
//!   written only by what covers the background (alpha blend and
//!   premultiplied: `color_mask(.., covers)`).
//! - **Maps** (`sprite_maps`, `upload_image_linear`): base, alpha, palette
//!   and second map in binding order, each with its baked sampler (else
//!   wrapping as its image says, trilinear); an unmapped stage samples black
//!   (`black_flat`); then the frame's depth for the soft fade (the GL
//!   preview's depth copy), or black where the game has none (Halo 2).
//! - **Block**: [`particle_block`] from the draw's view.
//! - **Corners**: the draw's storage buffer, from its [`CornerFeed`] for the
//!   draw's view (the GL preview builds its quads from the view each frame).
//! - **Sort**: the system's layer, and its sort bias as the offset
//!   (`add_element`'s), from the point the part sorts by.
//! - **Distortion** (W3): a gen3 distortion look answers
//!   [`DISTORTION_ENTRY`] instead of the particle entry, added into the
//!   distortion target ([`super::distortion`]); Halo 2's frame distortion
//!   answers the particle entry once the frame gives it a copy of the frame
//!   to read ([`ParticleMaterial::reading_frame`]).

use std::sync::Arc;

use blam_tags::bitmap::SubresourceOrder;
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};

use super::distortion::{DISTORTION_ENTRY, distortion_state, frame_copy_sampler};
use super::shader::{PARTICLE_ENTRY, fragment_stage, particle_layout, stage_ids, vertex_stage};
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::bitmaps::bitmap_images::ImageTexels;
use blam_sim::bitmaps::bitmap_images::Sampler;
use blam_sim::render::render_quads::GlobalSortLayer;
use blam_sim::render::render_blend::Gen3Blend;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::cache::texture_cache::OwnedTexture;
use blam_render::cache::texture_cache::TextureKey;
use blam_render::cache::texture_cache::TextureSource;
use crate::app::model_preview::next::games::halo3::materials::{next_level, pass_state};
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::TextureKind;
use blam_sim::render::render_view::View;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;
use blam_sim::effects::particles::ParticleAlbedo;
use blam_sim::effects::particles::SpriteShader;

/// Why a look is drawn by neither the particle stage nor the distortion
/// stage, or `None` where one draws it: Halo 2's frame distortion reads a
/// copy of the frame, which a frame that gives none (`frame_copy` false)
/// does not have.
pub(in crate::app::model_preview) fn left_out(look: &SpriteShader, frame_copy: bool) -> Option<&'static str> {
    (look.albedo == ParticleAlbedo::FrameDistortion && !frame_copy).then_some("Halo 2 frame distortion (reads a copy of the frame; the frame gave none)")
}

/// Whether `look` bends the scene (a gen3 distortion, drawn by the
/// distortion stage) rather than covering it.
pub(in crate::app::model_preview) fn distorts(look: &SpriteShader) -> bool {
    look.distortion.is_some() && look.albedo != ParticleAlbedo::FrameDistortion
}

/// Where a material's corners come from: per part (a system of a set, a
/// weather type), its triangle list for a view, packed (`pack_corners`).
/// Kept per view by the feed, so a still camera uploads nothing new.
pub trait CornerFeed: Send + Sync {
    fn corners(&self, part: usize, view: &View) -> StorageData;

    /// Where part `part` sorts from in `view`, where the feed knows better
    /// than the part's own corners (Halo CE: its sorted group's centroid).
    fn sort_point(&self, part: usize, view: &View) -> Option<[f32; 3]> {
        let _ = (part, view);
        None
    }

    /// The view's `V_ILLUM_EXPOSURE` the feed's looks stand at, where a
    /// level's camera fx gives one ([`ParticleSet::exposure`](super::systems::ParticleSet)).
    fn illum_exposure(&self) -> Option<f32> {
        None
    }

    /// Reach's particle fog for the view the feed was last asked for, where
    /// a level gives one ([`ReachParticleFog`](super::shader::ReachParticleFog)).
    fn reach_fog(&self) -> Option<super::shader::ReachParticleFog> {
        None
    }

    /// Halo 2's particle fog for the view, where a level gives one
    /// ([`H2ParticleFog`](super::shader::H2ParticleFog)).
    fn h2_fog(&self) -> Option<super::shader::H2ParticleFog> {
        None
    }
}

/// A particle look's material (module doc).
pub struct ParticleMaterial {
    look: Arc<SpriteShader>,
    /// The ten lighting constants a lit look reads (`gen3_lighting_constants`;
    /// in a level, the placement's probe through `ravi_constants`).
    lighting: [[f32; 4]; 10],
    /// Reach's area screen effects' exposure stops.
    stops: f32,
    /// The frame target the soft fade reads, `None` where the game keeps no
    /// depth copy (Halo 2, whose particles have no fade).
    depth: Option<TargetRef>,
    /// The copy of the frame Halo 2's frame distortion reads (`GLOBAL
    /// particle distortion`), when the frame gives one.
    frame_copy: Option<TargetRef>,
    /// Whether slot 5 holds the level's fog table ([`Self::reading_fog_table`]).
    fog_table: bool,
    textures: Vec<MaterialTexture>,
    state: PassState,
    stages: (ShaderId, ShaderId),
    feed: Arc<dyn CornerFeed>,
    part: usize,
    /// Subtracted from the sort depth: minus the system's `sort bias × 0.05`.
    sort_offset: f32,
}

/// What a material draws besides its look: the corners' feed and part, and
/// the sort offset.
pub struct MaterialFeed {
    pub feed: Arc<dyn CornerFeed>,
    pub part: usize,
    pub sort_offset: f32,
}

impl ParticleMaterial {
    /// `look`'s material, lit by `lighting`, at `stops`, its soft fade
    /// reading `depth`, drawing `feed`'s corners.
    pub(in crate::app::model_preview) fn new(look: Arc<SpriteShader>, lighting: [[f32; 4]; 10], stops: f32, depth: Option<TargetRef>, feed: MaterialFeed) -> Self {
        let [base, alpha, palette, second] = look.samplers;
        let mut textures: Vec<MaterialTexture> = [(&look.base_map, base), (&look.alpha_map, alpha), (&look.palette_map, palette), (&look.second_map, second)]
            .into_iter()
            .map(|(map, sampler)| map_texture(map.as_ref(), sampler))
            .collect();
        textures.push(match depth {
            Some(target) => MaterialTexture::frame(target, SamplerState::point_clamp()),
            None => black(),
        });
        // Reach's fog table ([`Self::reading_fog_table`]), black until given.
        textures.push(black());
        let state = particle_state(&look);
        let MaterialFeed { feed, part, sort_offset } = feed;
        Self { look, lighting, stops, depth, frame_copy: None, fog_table: false, textures, state, stages: stage_ids(), feed, part, sort_offset }
    }

    /// The material reading `copy` as the copy of the frame a Halo 2 frame
    /// distortion samples (its palette slot, linear and clamped as the GL
    /// preview's `copy_frame` target); any other look is as it was.
    pub(in crate::app::model_preview) fn reading_frame(mut self, copy: TargetRef) -> Self {
        if self.look.albedo == ParticleAlbedo::FrameDistortion {
            self.textures[2] = MaterialTexture::frame(copy, frame_copy_sampler());
            self.frame_copy = Some(copy);
        }
        self
    }

    /// The material reading `table` as the level's fog table, which a
    /// Reach look that fogs samples (`SpriteShader::reach_fog`), linear and
    /// clamped as the screen fog reads it.
    pub(in crate::app::model_preview) fn reading_fog_table(mut self, table: TargetRef) -> Self {
        if self.look.reach_fog {
            let linear = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };
            self.textures[5] = MaterialTexture::frame(table, linear);
            self.fog_table = true;
        }
        self
    }

}

/// The state `ParticleGl::draw` leaves for `look` (module doc).
pub(in crate::app::model_preview) fn particle_state(look: &SpriteShader) -> PassState {
    let mut state = pass_state(PARTICLE_ENTRY, look.blend, true);
    let covers = matches!(look.blend, Gen3Blend::AlphaBlend | Gen3Blend::PreMultiplied);
    let mask = if covers { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::COLOR };
    state.write_mask = [mask.bits() as u8; 4];
    state.depth_write = look.alpha_test;
    state.cull = CullKey::NONE;
    state
}

/// `gen3_sort_layer`'s layer as the renderer's.
fn sort_layer_of(layer: GlobalSortLayer) -> SortLayer {
    match layer {
        GlobalSortLayer::PrePass => SortLayer::PRE,
        GlobalSortLayer::PostPass => SortLayer::POST,
        _ => SortLayer::NORMAL,
    }
}

impl MaterialPasses for ParticleMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        let state = if entry == PARTICLE_ENTRY && !distorts(&self.look) && left_out(&self.look, self.frame_copy.is_some()).is_none() {
            self.state.clone()
        } else if entry == DISTORTION_ENTRY && distorts(&self.look) {
            distortion_state()
        } else {
            return None;
        };
        Some(PassRef { vertex: self.stages.0, fragment: Some(self.stages.1), layout: particle_layout().id(), interface: None, state })
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == PARTICLE_ENTRY || entry == DISTORTION_ENTRY { self.textures.clone() } else { Vec::new() }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        let fog = if self.fog_table { self.feed.reach_fog() } else { None };
        super::shader::particle_block_with_fog(&self.look, &self.lighting, (self.stops, self.feed.illum_exposure()), self.depth.is_some(), draw.view, fog, self.feed.h2_fog())
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        if entry != PARTICLE_ENTRY && entry != DISTORTION_ENTRY {
            return Vec::new();
        }
        vec![self.feed.corners(self.part, draw.view)]
    }

    fn sort_offset(&self) -> f32 {
        self.sort_offset
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        if id == self.stages.0 {
            Some(vertex_stage())
        } else if id == self.stages.1 {
            Some(fragment_stage())
        } else {
            None
        }
    }

    fn sort_layer(&self) -> SortLayer {
        sort_layer_of(self.look.sort_layer)
    }
}

// ---------------------------------------------------------------- maps

/// A map as `upload_image_linear` uploads it: its texels' format, its stored
/// levels (MIP-RULE), and only for an image no bitmap stores a generated
/// chain.
struct FlatImageSource {
    image: Arc<Image>,
    texels: ImageTexels,
    mips: Option<Arc<[Image]>>,
}

/// The wgpu format a decoded image's texels upload as (`gl_format`).
fn texel_format(texels: ImageTexels) -> wgpu::TextureFormat {
    match texels {
        ImageTexels::Linear => wgpu::TextureFormat::Rgba8Unorm,
        ImageTexels::Srgb => wgpu::TextureFormat::Rgba8UnormSrgb,
        ImageTexels::Signed => wgpu::TextureFormat::Rgba8Snorm,
    }
}

/// The decode's signed texels, biased by 128, back as two's complement
/// bytes (`signed_bytes`).
fn texel_bytes(rgba: &[u8], texels: ImageTexels) -> Vec<u8> {
    match texels {
        ImageTexels::Signed => rgba.iter().map(|byte| byte.wrapping_sub(128)).collect(),
        _ => rgba.to_vec(),
    }
}

/// `rgba` and its levels as one chain: `stored` where given, else (an
/// image no bitmap stores) a box filter down to 1×1 (the Halo 3
/// materials' `next_level`).
fn chain(rgba: &[u8], width: usize, height: usize, stored: Option<Vec<&[u8]>>, texels: ImageTexels) -> (Vec<u8>, u32) {
    let mut bytes = texel_bytes(rgba, texels);
    let mut mips = 1;
    match stored {
        Some(levels) => {
            for level in levels {
                bytes.extend(texel_bytes(level, texels));
                mips += 1;
            }
        }
        None => {
            let (mut level, mut w, mut h) = (texel_bytes(rgba, texels), width, height);
            while w > 1 || h > 1 {
                let (next, nw, nh) = next_level(&level, w, h, texels);
                bytes.extend_from_slice(&next);
                (level, w, h) = (next, nw, nh);
                mips += 1;
            }
        }
    }
    (bytes, mips)
}

impl TextureSource for FlatImageSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        let Image::Flat(image) = &*self.image else {
            return Err("a particle map that is not flat".to_owned());
        };
        if !self.image.whole() {
            return Err("an image short of its size".to_owned());
        }
        // MIP-RULE: the levels the bitmap stores (`mips`, else its decode's,
        // `materials::stored_levels`) up to one cut short, as
        // `upload_image_linear` takes them; a chain only for an image no
        // bitmap stores.
        let levels = blam_render::rasterizer::rasterizer_textures::upload_levels(&self.image, self.mips.as_deref());
        let stored = levels.as_deref().map(|mips| {
            mips.iter().filter_map(|mip| if let Image::Flat(mip) = mip { Some(&mip.rgba[..mip.width * mip.height * 4]) } else { None }).collect()
        });
        let (bytes, mips) = chain(&image.rgba, image.width, image.height, stored, self.texels);
        Ok(OwnedTexture::Raw {
            format: texel_format(self.texels),
            kind: TextureKind::D2,
            width: image.width as u32,
            height: image.height as u32,
            mips,
            order: SubresourceOrder::ChainMajor,
            bytes,
        })
    }
}

/// `black_flat`: what an unmapped stage samples.
struct Black;

impl TextureSource for Black {
    fn load(&self) -> Result<OwnedTexture, String> {
        Ok(OwnedTexture::Raw {
            format: wgpu::TextureFormat::Rgba8Unorm,
            kind: TextureKind::D2,
            width: 1,
            height: 1,
            mips: 1,
            order: SubresourceOrder::ChainMajor,
            bytes: vec![0, 0, 0, 255],
        })
    }
}

fn black() -> MaterialTexture {
    MaterialTexture { key: TextureKey::new("<fx black>", 0), sampler: SamplerState::point_clamp(), source: Arc::new(Black) }
}

/// `gen3_apply_sampler`: the border is transparent black; anisotropic
/// filters are trilinear with a limit; the third axis takes the first's
/// address (as the Halo 3 materials map it).
fn baked_sampler(sampler: Sampler) -> SamplerState {
    let address = |mode| match mode {
        BitmapAddressMode::Clamp => wgpu::AddressMode::ClampToEdge,
        BitmapAddressMode::Mirror => wgpu::AddressMode::MirrorRepeat,
        BitmapAddressMode::BlackBorder => wgpu::AddressMode::ClampToBorder,
        _ => wgpu::AddressMode::Repeat,
    };
    let (filter, anisotropy) = match sampler.filter {
        BitmapFilterMode::Point => (Filter::Point, 1),
        BitmapFilterMode::Bilinear | BitmapFilterMode::LightprobeTextureArray => (Filter::Bilinear, 1),
        BitmapFilterMode::Anisotropic2Expensive => (Filter::Anisotropic, 2),
        BitmapFilterMode::Anisotropic3Expensive => (Filter::Anisotropic, 3),
        BitmapFilterMode::Anisotropic4Expensive => (Filter::Anisotropic, 4),
        _ => (Filter::Trilinear, 1),
    };
    let [u, v] = sampler.address.map(address);
    let border = [u, v].contains(&wgpu::AddressMode::ClampToBorder).then_some([0.0; 4]);
    SamplerState { address: [u, v, u], filter, anisotropy, border, lod: sampler.mips }
}

/// The sampler a map is read with: its baked one, else `upload_image_linear`'s
/// (wrapping per axis as the image says, trilinear).
fn map_sampler(image: &Image, sampler: Option<Sampler>) -> SamplerState {
    if let Some(sampler) = sampler {
        return baked_sampler(sampler);
    }
    let wrap = |repeat: bool| if repeat { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge };
    let address = match image {
        Image::Flat(image) => [wrap(image.repeat_x), wrap(image.repeat_y), wgpu::AddressMode::Repeat],
        _ => [wgpu::AddressMode::Repeat; 3],
    };
    SamplerState { address, filter: Filter::Trilinear, anisotropy: 1, border: None, lod: [None; 2] }
}

/// A sprite map: its image, texel shape and stored levels.
pub(in crate::app::model_preview) type SpriteMap = (Arc<Image>, ImageTexels, Option<Arc<[Image]>>);

/// A sprite map's texture, or black where the stage has none.
pub(in crate::app::model_preview) fn map_texture(map: Option<&SpriteMap>, sampler: Option<Sampler>) -> MaterialTexture {
    let Some((image, texels, mips)) = map else {
        return black();
    };
    // A game bitmap goes up as its stored blocks, as the engines upload it
    // (H4-WARTHOG).
    if let Some((key, source)) = crate::app::model_preview::next::games::halo3::materials::stored_blocks_texture(image, *texels, false) {
        return MaterialTexture { key, sampler: map_sampler(image, sampler), source };
    }
    let stored = if mips.is_some() { " stored" } else { "" };
    let key = TextureKey::new(&format!("<fx image {:x}>\\{texels:?}{stored}", Arc::as_ptr(image) as usize), 0);
    MaterialTexture {
        key,
        sampler: map_sampler(image, sampler),
        source: Arc::new(FlatImageSource { image: Arc::clone(image), texels: *texels, mips: mips.clone() }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A feed of no corners.
    struct Nothing;

    impl CornerFeed for Nothing {
        fn corners(&self, part: usize, view: &View) -> StorageData {
            let _ = (part, view);
            StorageData::new(Arc::from(Vec::new()))
        }
    }

    fn fed() -> MaterialFeed {
        MaterialFeed { feed: Arc::new(Nothing), part: 0, sort_offset: 0.0 }
    }

    fn bits(mask: wgpu::ColorWrites) -> u8 {
        mask.bits() as u8
    }

    /// What covers the background writes alpha, what adds light or
    /// multiplies does not; nothing culls; only an alpha test writes depth.
    #[test]
    fn particle_states_follow_the_gl_draw() {
        let alpha = particle_state(&SpriteShader::plain(Gen3Blend::AlphaBlend));
        assert_eq!(alpha.write_mask[0], bits(wgpu::ColorWrites::ALL));
        assert!(!alpha.depth_write);
        assert_eq!(alpha.cull, CullKey::NONE);
        let premultiplied = particle_state(&SpriteShader::plain(Gen3Blend::PreMultiplied));
        assert_eq!(premultiplied.write_mask[0], bits(wgpu::ColorWrites::ALL));
        for blend in [Gen3Blend::Additive, Gen3Blend::Multiply, Gen3Blend::DoubleMultiply, Gen3Blend::Opaque] {
            let state = particle_state(&SpriteShader::plain(blend));
            assert_eq!(state.write_mask[0], bits(wgpu::ColorWrites::COLOR), "{blend:?} keeps the target's alpha");
        }
        let mut tested = SpriteShader::plain(Gen3Blend::AlphaBlend);
        tested.alpha_test = true;
        assert!(particle_state(&tested).depth_write);
        assert_ne!(particle_state(&SpriteShader::plain(Gen3Blend::Additive)).blend, alpha.blend, "the blend follows the look");
    }

    /// Five textures: four maps (black where unmapped) and the depth, or
    /// black for a game with no depth copy; distortions have no pass.
    #[test]
    fn a_material_binds_four_maps_and_the_depth() {
        let look = Arc::new(SpriteShader::plain(Gen3Blend::Additive));
        let material = ParticleMaterial::new(Arc::clone(&look), [[0.0; 4]; 10], 0.0, Some(TargetRef::Depth), fed());
        let textures = material.textures(PARTICLE_ENTRY);
        assert_eq!(textures.len(), 6);
        assert!(textures[..4].iter().all(|t| &*t.key.tag == "<fx black>"));
        assert_eq!(textures[4].frame_target(), Some(TargetRef::Depth));
        assert!(material.pass(PARTICLE_ENTRY, VertexKind::World).is_some());
        assert!(material.pass(EntryName("albedo"), VertexKind::World).is_none());
        let no_depth = ParticleMaterial::new(look, [[0.0; 4]; 10], 0.0, None, fed());
        assert_eq!(no_depth.textures(PARTICLE_ENTRY)[4].frame_target(), None);
        let mut bends = SpriteShader::plain(Gen3Blend::Additive);
        bends.distortion = Some(1.0);
        let bends = ParticleMaterial::new(Arc::new(bends), [[0.0; 4]; 10], 0.0, Some(TargetRef::Depth), fed());
        assert!(bends.pass(PARTICLE_ENTRY, VertexKind::World).is_none(), "a distortion is not drawn as colour");
        assert!(material.pass(DISTORTION_ENTRY, VertexKind::World).is_none(), "colour is not drawn as a distortion");
        let (vertex, fragment) = stage_ids();
        assert!(material.stage(vertex).is_some() && material.stage(fragment).is_some());
    }

    /// A distortion answers the distortion entry with the distortion
    /// stage's state (added, never depth tested, both faces), the same maps
    /// and the same corners; its soft fade still reads the depth.
    #[test]
    fn a_distortion_draws_into_the_distortion_entry() {
        let mut look = SpriteShader::plain(Gen3Blend::AlphaBlend);
        look.distortion = Some(2.0);
        let material = ParticleMaterial::new(Arc::new(look), [[0.0; 4]; 10], 0.0, Some(TargetRef::Depth), fed());
        let pass = material.pass(DISTORTION_ENTRY, VertexKind::World).expect("a distortion pass");
        assert_eq!(pass.state, distortion_state());
        assert_ne!(pass.state.blend, particle_state(&SpriteShader::plain(Gen3Blend::AlphaBlend)).blend, "added, whatever the look's blend");
        assert!(!pass.state.depth_write);
        assert_eq!(pass.state.depth_compare.function(), wgpu::CompareFunction::Always);
        assert_eq!(pass.state.cull, CullKey::NONE);
        let textures = material.textures(DISTORTION_ENTRY);
        assert_eq!(textures.len(), 6);
        assert_eq!(textures[4].frame_target(), Some(TargetRef::Depth));
        assert!(material.textures(EntryName("albedo")).is_empty());
        assert!(left_out(&SpriteShader::plain(Gen3Blend::AlphaBlend), false).is_none());
    }

    /// Halo 2's frame distortion is left out until the frame gives it a copy
    /// of the frame; then it draws as colour, reading the copy in its
    /// palette slot. It never draws as a gen3 distortion. Another look given
    /// a copy keeps its own maps (the control).
    #[test]
    fn halo2_frame_distortion_reads_the_frame_copy() {
        let mut look = SpriteShader::plain(Gen3Blend::AlphaBlend);
        look.albedo = ParticleAlbedo::FrameDistortion;
        look.distortion = Some(1.0);
        let look = Arc::new(look);
        assert!(left_out(&look, false).is_some());
        assert!(left_out(&look, true).is_none());
        let bare = ParticleMaterial::new(Arc::clone(&look), [[0.0; 4]; 10], 0.0, None, fed());
        assert!(bare.pass(PARTICLE_ENTRY, VertexKind::World).is_none(), "no copy, no pass");
        let copy = TargetRef::Frame(5);
        let reading = ParticleMaterial::new(Arc::clone(&look), [[0.0; 4]; 10], 0.0, None, fed()).reading_frame(copy);
        assert!(reading.pass(PARTICLE_ENTRY, VertexKind::World).is_some());
        assert!(reading.pass(DISTORTION_ENTRY, VertexKind::World).is_none());
        assert_eq!(reading.textures(PARTICLE_ENTRY)[2].frame_target(), Some(copy));
        let plain = ParticleMaterial::new(Arc::new(SpriteShader::plain(Gen3Blend::AlphaBlend)), [[0.0; 4]; 10], 0.0, None, fed()).reading_frame(copy);
        assert_eq!(plain.textures(PARTICLE_ENTRY)[2].frame_target(), None, "only a frame distortion reads the copy");
    }

    /// A generated chain runs to 1×1 and a stored one is taken as stored.
    #[test]
    fn maps_chain_as_the_gl_upload_does() {
        let rgba = vec![200u8; 8 * 4 * 4];
        let (bytes, mips) = chain(&rgba, 8, 4, None, ImageTexels::Linear);
        assert_eq!(mips, 4, "8×4, 4×2, 2×1, 1×1");
        assert_eq!(bytes.len(), (32 + 8 + 2 + 1) * 4);
        let level = vec![10u8; 4 * 2 * 4];
        let (bytes, mips) = chain(&rgba, 8, 4, Some(vec![level.as_slice()]), ImageTexels::Linear);
        assert_eq!((mips, bytes.len()), (2, (32 + 8) * 4));
        let (signed, _) = chain(&[128, 129, 127, 0], 1, 1, None, ImageTexels::Signed);
        assert_eq!(signed, vec![0, 1, 255, 128], "signed texels as two's complement");
    }
}
