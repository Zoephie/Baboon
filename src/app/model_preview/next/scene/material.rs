//! Materials and the passes they draw with. Phase 1 has only
//! [`PlainMaterial`](crate::app::model_preview::next::stages::plain::PlainMaterial);
//! each game implements [`MaterialPasses`] in Phase 2. Owned by B-2.

use std::sync::Arc;

use super::Scene;
use super::mesh::MeshId;
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::cache::textures::{OwnedTexture, TextureKey, TextureSource};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::{PassState, SamplerState, ShaderId, VertexLayoutId};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::core::shader_interface::WgpuInterface;

/// A material's index in [`Scene::materials`](super::Scene::materials).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MaterialId(pub u32);

/// A render-method entry point (`albedo`, `static_per_pixel`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntryName(pub &'static str);

/// A vertex type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VertexKind {
    World,
    Rigid,
    Skinned,
}

/// A pass: shader pair, interface and state.
#[derive(Debug, Clone)]
pub struct PassRef {
    pub vertex: ShaderId,
    pub fragment: Option<ShaderId>,
    pub layout: VertexLayoutId,
    pub interface: Option<Arc<WgpuInterface>>,
    pub state: PassState,
}

/// A transparent's sort layer: lower layers draw first. Halo 3 onwards
/// use `e_transparent_sort_layer` (Ares `render/render_transparents.h:14`:
/// 1 pre, 2 normal, 3 post); Halo 2's node layers are 0 to 3 (1-h2-level
/// §2.5, `M 0x6BD3F0`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SortLayer(pub u8);

impl SortLayer {
    pub const PRE: SortLayer = SortLayer(1);
    pub const NORMAL: SortLayer = SortLayer(2);
    pub const POST: SortLayer = SortLayer(3);
}

/// A texture a pass samples, in binding order (texture `i` at
/// [`texture_binding`](crate::core::shader_interface::texture_binding)`(i)`).
#[derive(Clone)]
pub struct MaterialTexture {
    pub key: TextureKey,
    pub sampler: SamplerState,
    /// Where its pixels come from, again after an eviction.
    pub source: Arc<dyn TextureSource>,
}

/// The tag of a [`MaterialTexture::frame`] key. No tag path has angle
/// brackets, so no bitmap's key is ever one.
pub const FRAME_TARGET_TAG: &str = "<frame target>";

/// A frame target's stand-in source: the executor binds the target itself
/// and never loads it.
struct FrameTargetSource;

impl TextureSource for FrameTargetSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        Err("a frame target is bound by the executor, not loaded".to_owned())
    }
}

impl MaterialTexture {
    /// One of the frame's own targets sampled as this texture: the scene
    /// copy, the depth buffer, an albedo or normal target. The executor
    /// binds that target's texture for the stage being drawn; depth formats
    /// bind their depth aspect. Targets that cannot be filtered (depth,
    /// 32-bit float without `FLOAT32_FILTERABLE`) are bound unfilterable
    /// with a point sampler, whatever `sampler`'s filter. A stage must not
    /// sample a target it renders to, nor its depth target unless it is
    /// [`depth_read_only`](crate::app::model_preview::next::stages::StageDesc::depth_read_only):
    /// those bind white and say why in `FrameStats::errors`.
    pub fn frame(target: TargetRef, sampler: SamplerState) -> Self {
        Self { key: TextureKey::new(FRAME_TARGET_TAG, target.index()), sampler, source: Arc::new(FrameTargetSource) }
    }

    /// The frame target this texture names, if it is one.
    pub fn frame_target(&self) -> Option<TargetRef> {
        (&*self.key.tag == FRAME_TARGET_TAG).then(|| TargetRef::from_index(self.key.image))
    }
}

impl std::fmt::Debug for MaterialTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MaterialTexture").field("key", &self.key).field("sampler", &self.sampler).finish()
    }
}

/// What one draw is: what a material's per-draw answers
/// ([`MaterialPasses::draw_block`], [`MaterialPasses::draw_textures`],
/// [`MaterialPasses::draw_uniforms`]) can read, so one material can serve
/// many objects and instances.
#[derive(Clone, Copy)]
pub struct DrawContext<'a> {
    /// The stage's name.
    pub stage: &'static str,
    /// The view the stage draws from: the frame's, or the stage's own
    /// ([`StageView`](crate::app::model_preview::next::stages::StageView)).
    pub view: &'a View,
    pub scene: &'a Scene,
    /// The scene instance the draw's first record places.
    pub instance: u32,
    /// Every scene instance the draw places, in record order (instance
    /// `first + k` of the draw is `instances[k]`). Exactly one when the
    /// material answers `false` to [`MaterialPasses::merges_instances`].
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub instances: &'a [u32],
    pub mesh: MeshId,
    pub part: u32,
    /// The pass drawn (its interface lays out the block).
    pub pass: &'a PassRef,
}

/// What a material draws for each entry point and vertex type.
pub trait MaterialPasses: Send + Sync {
    /// The pass for `entry` on `vertex`, or `None` where the material has
    /// none.
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef>;

    /// The sampler LOD bias of each of its own textures, by the uniform its
    /// passes bind it as (`<uniform>_lod_bias`, `TranslateOptions::lod_bias`):
    /// what its writers put in those members. Empty for a material whose
    /// passes take no bias. Read by the level walk test
    /// (`debug_frame::lod_bias_walk`).
    #[cfg_attr(not(test), allow(dead_code))]
    fn lod_biases(&self) -> Vec<(String, crate::app::model_preview::common::image::LodBias)> {
        Vec::new()
    }

    /// The textures `entry`'s pass samples, in binding order.
    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        Vec::new()
    }

    /// The material's part of `entry`'s uniform block (std140), placed
    /// after the renderer's per-draw header.
    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        let _ = entry;
        Vec::new()
    }

    /// Whether draws of `entry` may merge instances into one instanced
    /// draw: `false` where the block or textures hold a per-instance value
    /// (a node matrix, a probe); then every instance is its own draw and
    /// [`DrawContext::instances`] holds just that one.
    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        true
    }

    /// The pass's whole uniform block for one draw, in place of the
    /// renderer's header + [`Self::draw_uniforms`]: game passes, whose block
    /// is the shader's own (its interface's layout).
    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        let _ = (entry, draw);
        None
    }

    /// A shader stage one of this material's passes names, for the
    /// renderer to register the first time it is needed.
    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        let _ = id;
        None
    }

    /// The textures one draw of `entry` samples, in binding order; what the
    /// executor binds. By default [`Self::textures`].
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        self.textures(entry)
    }

    /// The material's part of one draw's uniform block (std140, after the
    /// per-draw header); what the executor writes. By default
    /// [`Self::uniforms`].
    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = draw;
        self.uniforms(entry)
    }

    /// The read-only storage buffers one draw of `entry` binds in the
    /// storage group (`STORAGE_GROUP`), buffer `i` at binding `i`: a
    /// translated pass's `ByteAddressBuffer`s in its interface's order
    /// (`WgpuInterface::buffers`), or a WGSL pass's own. None by default; a
    /// pass whose interface names more than the material gives is not
    /// drawn (an error in the frame's stats).
    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        let _ = (entry, draw);
        Vec::new()
    }

    /// The blend constant `entry`'s draws blend with
    /// (`BlendFactor::Constant`, e.g. a decal's `to_constant` alpha); `None`
    /// takes the stage's ([`StageDesc::blend_constant`](crate::app::model_preview::next::stages::StageDesc::blend_constant)).
    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        let _ = entry;
        None
    }

    /// A per-draw stencil reference for `entry` (Halo 4's decorator LOD
    /// fade); `None` takes the stage's.
    fn stencil_reference(&self, entry: EntryName) -> Option<u32> {
        let _ = entry;
        None
    }

    /// The bones (three rows a node, bind-relative) scene instance
    /// `instance`'s vertices drawn by this material are skinned by now (the
    /// scene's view time), for CPU readers of the drawn shape (picking);
    /// `None` for the bind pose.
    fn pose(&self, scene: &super::Scene, instance: u32) -> Option<std::sync::Arc<Vec<[f32; 4]>>> {
        let _ = (scene, instance);
        None
    }

    /// The layer its transparent parts sort in.
    fn sort_layer(&self) -> SortLayer {
        SortLayer::NORMAL
    }

    /// The render method's sort offset: subtracted from the sort depth
    /// (`add_element`'s `offset`, Ares `render_transparents.cpp:160`).
    fn sort_offset(&self) -> f32 {
        0.0
    }

    /// Where the element sorts for `view` when the engine queues it each
    /// view at a place and plane of its own (Halo 3's patchy fog,
    /// `queue_patchy_fog`): that point, with offset 0, and that plane for the
    /// plane split, in place of its part's sort point. `None` (the default):
    /// the part's sort point.
    fn view_sort(&self, view: &View) -> Option<([f32; 3], super::mesh::SortPlane)> {
        let _ = view;
        None
    }
}

/// One storage buffer's contents, and the GPU buffer made from them the
/// first time a draw binds it (kept here, so a material's buffer uploads
/// once; a scene and its materials belong to one device).
#[derive(Clone)]
pub struct StorageData {
    pub bytes: Arc<[u8]>,
    gpu: Arc<std::sync::OnceLock<wgpu::Buffer>>,
}

impl std::fmt::Debug for StorageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StorageData").field("bytes", &self.bytes.len()).field("uploaded", &self.gpu.get().is_some()).finish()
    }
}

impl StorageData {
    pub fn new(bytes: Arc<[u8]>) -> Self {
        Self { bytes, gpu: Arc::default() }
    }

    /// The bytes as a storage buffer, padded to whole words (at least one):
    /// made on `device` the first time.
    pub fn buffer(&self, device: &wgpu::Device) -> &wgpu::Buffer {
        self.gpu.get_or_init(|| {
            let mut padded = self.bytes.to_vec();
            padded.resize(padded.len().max(4).next_multiple_of(4), 0);
            use wgpu::util::DeviceExt as _;
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("material storage"),
                contents: &padded,
                usage: wgpu::BufferUsages::STORAGE,
            })
        })
    }
}

/// A scene's material.
pub struct MaterialEntry {
    pub passes: Arc<dyn MaterialPasses>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_textures_name_their_target_and_bitmaps_do_not() {
        for target in [TargetRef::Depth, TargetRef::Ldr, TargetRef::Frame(0), TargetRef::Frame(3)] {
            let texture = MaterialTexture::frame(target, SamplerState::point_clamp());
            assert_eq!(texture.frame_target(), Some(target));
            assert!(texture.source.load().is_err(), "a frame target is never loaded");
        }
        let bitmap = MaterialTexture {
            key: TextureKey::new("levels\\test\\bitmaps\\rock", 3),
            sampler: SamplerState::wrap(),
            source: Arc::new(FrameTargetSource),
        };
        assert_eq!(bitmap.frame_target(), None, "a bitmap's key is not a frame target");
        // B-8's stand-in for a frame texture nobody gave is not one either.
        let missing = MaterialTexture { key: TextureKey::new("<frame:depth_buffer>", 0), ..bitmap };
        assert_eq!(missing.frame_target(), None);
    }
}
