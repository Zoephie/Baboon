//! A frame's description: its targets and stages. Owned by B-2.
//!
//! A frame is data: an ordered list of stages, each naming the targets it
//! renders to, what it clears, which drawables it selects (by tag and part
//! kind), the material entry point their passes come from, and the order
//! it draws them in. Reordering the list reorders the frame.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::{PassState, ShaderId, TargetSetId};
#[cfg(test)]
use crate::app::model_preview::next::gpu::DEPTH_FORMAT;
use crate::app::model_preview::next::scene::{DrawableTags, EntryName, PartKind, VisibleSet};

/// A target a stage reads or writes: one of [`SceneTargets`](crate::app::model_preview::next::gpu::SceneTargets)'
/// three, or one of the frame's own ([`FrameDesc::targets`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetRef {
    Hdr,
    Ldr,
    Depth,
    Frame(u32),
}

impl TargetRef {
    /// The target's number in [`StageKind::Copy`]: 0 HDR, 1 LDR, 2 depth,
    /// then the frame's own from 3.
    pub fn index(self) -> u32 {
        match self {
            Self::Hdr => 0,
            Self::Ldr => 1,
            Self::Depth => 2,
            Self::Frame(i) => 3 + i,
        }
    }

    pub fn from_index(index: u32) -> Self {
        match index {
            0 => Self::Hdr,
            1 => Self::Ldr,
            2 => Self::Depth,
            i => Self::Frame(i - 3),
        }
    }
}

/// A target the frame makes for itself. Each is its own texture, however
/// many share its format (the executor keys them by their place in
/// [`FrameDesc::targets`]).
#[derive(Debug, Clone)]
pub struct TargetDesc {
    pub name: &'static str,
    pub format: wgpu::TextureFormat,
    /// Its size in pixels; `None` is the scene targets' size, and
    /// `Some([0, d])` ([`TargetDesc::divided`]) the scene's divided by `d`.
    /// Read it through [`FrameDesc::target_size`]. A stage's attachments must
    /// all be one size (a shadow map of its own size takes a depth target of
    /// that size too).
    pub size: Option<[u32; 2]>,
}

impl TargetDesc {
    /// A target `1/divisor` of the scene each way: `floor(side / divisor +
    /// 0.5)`, at least 1 (the GL preview's `divided`, Halo 4's bloom
    /// surfaces). A divisor of 0 or 1 is the scene's size.
    pub const fn divided(name: &'static str, format: wgpu::TextureFormat, divisor: u32) -> Self {
        Self { name, format, size: Some([0, divisor]) }
    }

    /// A target `1/divisor` of the scene each way rounded up: `ceil(side /
    /// divisor)`, the texels a level `divisor` pixels a texel needs to
    /// cover the scene (Halo 3's bloom levels, `camera_fx`: the sizes its
    /// block-constant full-size levels held, so a level four times coarser
    /// is exactly a quarter of the finer one each way). A divisor of 0 or 1
    /// is the scene's size.
    pub const fn divided_up(name: &'static str, format: wgpu::TextureFormat, divisor: u32) -> Self {
        Self { name, format, size: Some([u32::MAX, divisor]) }
    }

    /// Its size at scene size `scene`.
    pub fn size_at(&self, scene: [u32; 2]) -> [u32; 2] {
        match self.size {
            None => scene,
            Some([u32::MAX, divisor]) if divisor > 1 => scene.map(|side| side.div_ceil(divisor).max(1)),
            Some([u32::MAX, _]) => scene,
            Some([0, divisor]) if divisor > 1 => scene.map(|side| ((side as f32 / divisor as f32 + 0.5).floor() as u32).max(1)),
            Some([0, _]) => scene,
            Some(size) => size,
        }
    }
}

impl Default for TargetDesc {
    fn default() -> Self {
        Self { name: "frame target", format: wgpu::TextureFormat::Rgba16Float, size: None }
    }
}

/// The formats every [`TargetRef`] has in one frame.
#[derive(Debug, Clone)]
pub struct TargetFormats {
    pub hdr: wgpu::TextureFormat,
    pub ldr: wgpu::TextureFormat,
    pub depth: wgpu::TextureFormat,
    pub frame: Vec<wgpu::TextureFormat>,
}

impl TargetFormats {
    /// The scene targets' formats (`SceneTargets`: `Rgba16Float`,
    /// `Rgba8Unorm`, [`DEPTH_FORMAT`]) and `frame`'s own.
    #[cfg(test)]
    pub fn scene(frame: &FrameDesc) -> Self {
        Self {
            hdr: wgpu::TextureFormat::Rgba16Float,
            ldr: wgpu::TextureFormat::Rgba8Unorm,
            depth: DEPTH_FORMAT,
            frame: frame.targets.iter().map(|t| t.format).collect(),
        }
    }

    pub fn of(&self, target: TargetRef) -> Option<wgpu::TextureFormat> {
        match target {
            TargetRef::Hdr => Some(self.hdr),
            TargetRef::Ldr => Some(self.ldr),
            TargetRef::Depth => Some(self.depth),
            TargetRef::Frame(i) => self.frame.get(i as usize).copied(),
        }
    }
}

/// The targets one stage renders to, and those it reads (a full-screen
/// stage's inputs, bound as textures 0, 1, ... in its group 0).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TargetSet {
    pub color: Vec<TargetRef>,
    pub depth: Option<TargetRef>,
    pub inputs: Vec<TargetRef>,
}

impl TargetSet {
    /// The colour and depth formats, as a pipeline sees them.
    pub fn formats(&self, formats: &TargetFormats) -> (Vec<Option<wgpu::TextureFormat>>, Option<wgpu::TextureFormat>) {
        (self.color.iter().map(|t| formats.of(*t)).collect(), self.depth.and_then(|t| formats.of(t)))
    }

    /// The id of the set's formats: sets with the same formats share
    /// pipelines.
    pub fn id(&self, formats: &TargetFormats) -> TargetSetId {
        let mut hasher = std::hash::DefaultHasher::new();
        self.formats(formats).hash(&mut hasher);
        TargetSetId(hasher.finish() as u32)
    }
}

/// What a stage clears its targets to; `None` keeps what is there.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ClearValues {
    pub color: Option<[f64; 4]>,
    pub depth: Option<f32>,
    pub stencil: Option<u32>,
}

/// Which parts a stage draws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PassFilter {
    #[default]
    All,
    Opaque,
    Transparent,
}

impl PassFilter {
    pub fn admits(self, kind: PartKind) -> bool {
        match self {
            Self::All => true,
            Self::Opaque => kind == PartKind::Opaque,
            Self::Transparent => kind == PartKind::Transparent,
        }
    }
}

/// What a stage draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Select {
    pub tags: DrawableTags,
    pub pass: PassFilter,
}

/// What a stage does.
#[derive(Debug, Clone)]
pub enum StageKind {
    /// Draw the selected parts with their materials' passes for the entry.
    Draw,
    /// One full-screen triangle with this fragment shader, reading the
    /// target set's inputs.
    FullScreen(ShaderId),
    /// [`Self::FullScreen`], its fragment shader also reading `constants`
    /// (rows of four floats) as a uniform block at group 0, the binding
    /// after its inputs' (`@binding(<input count>)`): the values a pass
    /// takes anew each frame (an exposure, a place on screen), as the
    /// game's shader constants are, without a new shader each time they
    /// move.
    FullScreenWith { fragment: ShaderId, constants: Arc<[[f32; 4]]> },
    /// Copy target `from` to `to` ([`TargetRef::index`] numbers), one size.
    /// Colour targets copy texel for texel (`copy_texture_to_texture`, one
    /// format). Two targets that both have a depth aspect, of one format or
    /// not (`Depth32FloatStencil8` into `Depth32Float`, or into another
    /// `Depth32FloatStencil8`), are copied by render passes: the depth
    /// aspect always (written as fragment depth, exact between 32-bit float
    /// formats), the stencil aspect too where both have one (else the
    /// destination's stencil is kept). wgpu copies a depth-stencil texture
    /// only whole, between one format, and into a `COPY_DST` texture (the
    /// scene depth is not); the render copy needs the source sampleable and
    /// the destination an attachment, which every target is.
    Copy { from: u32, to: u32 },
    /// Only clear.
    Clear,
}

impl StageKind {
    /// The fragment shader of a full-screen stage, with constants or not.
    pub fn full_screen_shader(&self) -> Option<ShaderId> {
        match self {
            Self::FullScreen(fragment) | Self::FullScreenWith { fragment, .. } => Some(*fragment),
            _ => None,
        }
    }

    /// The constants of a [`Self::FullScreenWith`] stage.
    #[cfg(test)]
    pub fn full_screen_constants(&self) -> Option<&[[f32; 4]]> {
        match self {
            Self::FullScreenWith { constants, .. } => Some(constants),
            _ => None,
        }
    }
}

/// The order a stage draws in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawOrder {
    /// Grouped by pipeline, material and mesh: fewest state changes.
    StateSorted,
    /// Sort layer, then far to near (`stages/sort.rs`).
    BackToFront,
    /// Near to far, for a depth prepass.
    FrontToBack,
    /// Reach's static lighting order (`c_player_view::render_static_lighting`,
    /// M `0x140837360`): objects first (`sub_1408845A0`); then
    /// `c_structure_renderer::render_static_lighting` (M `0x14080BE40`)
    /// cluster by cluster, in the order the visible set first reaches each,
    /// the cluster's instanced geometry and then its own structure parts
    /// (`s_visible_structure_part_iterator_two_pass::iterate_all_parts`,
    /// M `0x140809250`); everything else (the sky, `submit_and_render_sky(2)`)
    /// last. Within a group, state sorted.
    ///
    /// The order is what keeps an alpha-tested card's quad off what lies
    /// behind it: the lit pass clips on the albedo target's alpha, and
    /// where the card's albedo pass clipped that holds the surface behind
    /// it, so the card's lit pass shades its whole quad; the surface behind,
    /// drawn later at its own (equal) depth, writes over it again.
    ClusterTwoPass,
}

/// Another camera a stage draws from (a shadow map from the light's
/// camera, a reflection).
#[derive(Debug, Clone)]
pub struct StageView {
    /// The view: the per-draw header, the draw order and every material's
    /// [`DrawContext`](crate::app::model_preview::next::scene::material::DrawContext)
    /// take it instead of the frame's. Its `size` should be the viewport's.
    pub view: View,
    /// The instances drawn (index and fade), the stage's selection still
    /// applied; `None` draws the frame's visible set.
    pub visible: Option<VisibleSet>,
    /// The pixel rectangle drawn into, `[x, y, width, height]`, inside the
    /// stage's targets; `None` is the whole target. A clear still clears the
    /// whole target.
    pub viewport: Option<[u32; 4]>,
}

/// One stage.
#[derive(Debug, Clone)]
pub struct StageDesc {
    pub name: &'static str,
    pub kind: StageKind,
    pub targets: TargetSet,
    pub clear: Option<ClearValues>,
    pub select: Select,
    pub entry: EntryName,
    pub order: DrawOrder,
    /// State that replaces every pass's own (a wireframe, a prepass).
    pub state_override: Option<PassState>,
    /// The stencil reference set after the pass begins (wgpu's default is
    /// 0); a pass state's stencil compare and replace use it.
    pub stencil_reference: u32,
    /// Attach the depth target read-only (depth and stencil), so the
    /// stage's passes can sample it ([`MaterialTexture::frame`](crate::app::model_preview::next::scene::material::MaterialTexture::frame)
    /// of the depth target) while still testing against it. Every pass then
    /// draws with depth writes and stencil writes off; a depth or stencil
    /// clear is refused.
    pub depth_read_only: bool,
    /// Draw from another camera; `None` is the frame's view.
    pub view: Option<Arc<StageView>>,
    /// The blend constant (`BlendFactor::Constant`) set after the pass
    /// begins; `None` leaves wgpu's 0. A material's own
    /// (`MaterialPasses::blend_constant`) replaces it for its draws.
    pub blend_constant: Option<[f64; 4]>,
    /// The pixels the stage draws into, `[x, y, width, height]`, top-left
    /// origin (wgpu's; GL's scissor `y` is `height - (y + h)` here), in the
    /// stage's targets; `None` draws anywhere. Set with `set_scissor_rect`
    /// after the pass begins, so every draw of a [`StageKind::Draw`] stage
    /// and a [`StageKind::FullScreen`] stage's triangle are cut to it.
    /// Clamped to the targets (as GL's scissor box past the framebuffer just
    /// clips) and intersected with [`StageView::viewport`] where both are
    /// set; empty after that, the stage clears but draws nothing. A clear is
    /// never scissored (wgpu's load-op clears the whole target), and a
    /// [`StageKind::Copy`] ignores it.
    pub scissor: Option<[u32; 4]>,
}

impl Default for StageDesc {
    /// A stage that clears nothing and draws nothing: fill in what differs.
    fn default() -> Self {
        Self {
            name: "stage",
            kind: StageKind::Clear,
            targets: TargetSet::default(),
            clear: None,
            select: Select { tags: DrawableTags(0), pass: PassFilter::All },
            entry: EntryName(""),
            order: DrawOrder::StateSorted,
            state_override: None,
            stencil_reference: 0,
            depth_read_only: false,
            view: None,
            blend_constant: None,
            scissor: None,
        }
    }
}

/// A frame: its targets and stages, in order.
#[derive(Debug, Clone, Default)]
pub struct FrameDesc {
    pub targets: Vec<TargetDesc>,
    pub stages: Vec<StageDesc>,
    /// Shader stages the frame's stages name (full-screen shaders with
    /// constants baked in), registered by `run_frame` before it draws.
    pub shaders: Vec<ShaderStage>,
}

impl FrameDesc {
    /// The frame target named `name` (its first, if two share a name).
    pub fn target_named(&self, name: &str) -> Option<TargetRef> {
        self.targets.iter().position(|t| t.name == name).map(|i| TargetRef::Frame(i as u32))
    }

    /// Frame target `index`'s size at scene size `scene`.
    #[cfg(test)]
    pub fn target_size(&self, index: u32, scene: [u32; 2]) -> Option<[u32; 2]> {
        self.targets.get(index as usize).map(|t| t.size_at(scene))
    }

    /// For each frame target, how many earlier ones share its format and
    /// size: with the format and size, what keeps two targets of one format
    /// apart in the frame buffers.
    pub fn target_ordinals(&self, scene: [u32; 2]) -> Vec<u32> {
        let key = |t: &TargetDesc| (t.format, t.size_at(scene));
        self.targets
            .iter()
            .enumerate()
            .map(|(i, t)| self.targets[..i].iter().filter(|u| key(u) == key(t)).count() as u32)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn divided_targets_follow_the_scene() {
        let frame = FrameDesc { targets: vec![TargetDesc::divided("half", wgpu::TextureFormat::Rgba16Float, 2), TargetDesc::divided("whole", wgpu::TextureFormat::Rgba16Float, 1)], ..FrameDesc::default() };
        assert_eq!(frame.target_size(0, [1001, 700]), Some([501, 350]), "500.5 rounds up");
        assert_eq!(frame.target_size(0, [1, 1]), Some([1, 1]), "never empty");
        assert_eq!(frame.target_size(1, [640, 360]), Some([640, 360]));
        // The control: a fixed size ignores the scene.
        assert_eq!(TargetDesc { name: "fixed", format: wgpu::TextureFormat::Rgba16Float, size: Some([8, 8]) }.size_at([640, 360]), [8, 8]);
        assert_eq!(frame.target_ordinals([640, 360]), vec![0, 0], "320×180 and 640×360 are two sizes");
    }

    #[test]
    fn target_numbers_round_trip_and_sets_hash_by_format() {
        for target in [TargetRef::Hdr, TargetRef::Ldr, TargetRef::Depth, TargetRef::Frame(4)] {
            assert_eq!(TargetRef::from_index(target.index()), target);
        }
        let frame = FrameDesc {
            targets: vec![TargetDesc { name: "extra", format: wgpu::TextureFormat::Rgba16Float, size: None }],
            stages: Vec::new(),
            shaders: Vec::new(),
        };
        let formats = TargetFormats::scene(&frame);
        let hdr = TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() };
        let extra = TargetSet { color: vec![TargetRef::Frame(0)], ..hdr.clone() };
        let ldr = TargetSet { color: vec![TargetRef::Ldr], ..hdr.clone() };
        assert_eq!(hdr.id(&formats), extra.id(&formats), "the same formats share pipelines");
        assert_ne!(hdr.id(&formats), ldr.id(&formats));
        let no_depth = TargetSet { depth: None, ..hdr.clone() };
        assert_ne!(hdr.id(&formats), no_depth.id(&formats));
        assert!(PassFilter::Opaque.admits(PartKind::Opaque) && !PassFilter::Opaque.admits(PartKind::Transparent));
    }

    #[test]
    fn frame_targets_of_one_format_stay_apart_and_are_found_by_name() {
        let float = |name| TargetDesc { name, format: wgpu::TextureFormat::Rgba16Float, size: None };
        let frame = FrameDesc {
            targets: vec![
                float("albedo"),
                float("normal"),
                TargetDesc { name: "shadow", format: wgpu::TextureFormat::Depth32Float, size: Some([512, 512]) },
                float("scene copy"),
                // The same format at another size is another texture anyway.
                TargetDesc { name: "small", format: wgpu::TextureFormat::Rgba16Float, size: Some([64, 64]) },
            ],
            stages: Vec::new(),
            shaders: Vec::new(),
        };
        assert_eq!(frame.target_ordinals([1280, 720]), vec![0, 1, 0, 2, 0], "albedo, normal and the copy are three textures");
        // At a scene size of 64 × 64 the small one joins them.
        assert_eq!(frame.target_ordinals([64, 64]), vec![0, 1, 0, 2, 3]);
        assert_eq!(frame.target_named("normal"), Some(TargetRef::Frame(1)));
        assert_eq!(frame.target_named("scene copy"), Some(TargetRef::Frame(3)));
        assert_eq!(frame.target_named("depth_buffer"), None);
        assert_eq!(frame.target_size(2, [1280, 720]), Some([512, 512]));
        assert_eq!(frame.target_size(0, [1280, 720]), Some([1280, 720]));
        assert_eq!(frame.target_size(9, [1280, 720]), None);
    }
}
