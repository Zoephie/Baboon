//! Halo 2's object frame's full-screen passes on the wgpu renderer
//! (SW-H2b): the screen quad's alpha fills and the bloom, so the GL
//! preview stays the pixel oracle of what they change.
//!
//! - **Alpha fills** ([`H2AlphaFill`]): the alpha-only clears the GL
//!   preview makes over the picture, drawn as the screen quad with only
//!   alpha written and no depth test: alpha to 1 after a masked gel light
//!   (`draw_h2_gel_lights`: `color_mask(alpha)`, `clear(0, 0, 0, 1)`), and
//!   alpha to 0 before the bloom layers (`draw_h2_bloom`: `clear(0, 0, 0,
//!   0)` under the same mask).
//! - **Bloom** ([`H2ObjectBloom`]): the level frame's chain
//!   (`level_frame`, `rasterizer_postprocess_scene` M `0x90CCA0`), the kit's
//!   own pixel shaders translated from its DXBC (`screen::screen_stage`):
//!   resolve, threshold into `bloom_downsampled`, two copies down to
//!   `bloom_primary`, four blurs, then the composite onto the picture. Its
//!   values are the level's with no fog or sky override (`H2Bloom`'s
//!   defaults: threshold 0.9, brightness 0.375, `rasterizer_postprocess_scene`
//!   with no override, as `h2/bloom.rs` says a lone model takes), and the
//!   self-illumination flag `F` on when the object has a bloom layer
//!   (`selfibloomination`, template layer `bloom`) or its hologram bloom.
//!   The composite writes colour only (`h2/bloom.rs` `add_state`: inverse
//!   destination colour and one, alpha kept). The threshold and the
//!   composite read at the scene's half-texel UV, the copies and the blurs
//!   at the corner (S4-H2, `level_frame::bloom_vertex`, read in
//!   `halo2_tag_test`).
//!
//! `[deviation: the GL preview's bloom (`h2/bloom.rs`) is its own GLSL, a
//! quarter-size target and two nine-tap Gaussian blurs; this chain is the
//! game's own (480, 240, 120 lines, four four-tap blurs). The gate against
//! the GL preview shows how far apart the two are; the game's is the one
//! ported, as the level's bloom.]`

use std::sync::Arc;

use super::level_frame::{BLOOM_DOWNSAMPLED, BLOOM_DOWNSAMPLED2, BLOOM_PRIMARY, BLOOM_SECONDARY, H2Bloom, RESOLVED_TARGET, bloom_size, bloom_vertex, blur_kernels, entries};
use super::materials::H2_TARGET_FORMAT;
use super::screen::{H2_SCREEN, H2ScreenMaterial, LINEAR_CLAMP, ScreenVertex, screen_layout, screen_stage, screen_state};
use super::shaders::{H2Stages, link_translated};
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::DrawOrder;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;
use blam_render::render::render::HEADER_BYTES;
use blam_shade::dxbc::{Library, Role};
use crate::core::source::TagSource;

/// Alpha to 0 before the bloom layers.
pub const ALPHA_CLEAR: EntryName = EntryName("h2 object alpha clear");
/// Alpha to 1 after a masked gel light.
pub const ALPHA_FILL: EntryName = EntryName("h2 object alpha fill");

/// The screen quad's vertex (`screen::screen_layout`: the corner in {0,1}²
/// at location 0), through the translated link, as the water's alpha clear.
const FILL_VERTEX: &str = "#version 410 core\nuniform vec4 c[208];\nin vec4 a_POSITION0;\nvoid main() {\n    gl_Position = vec4(a_POSITION0.xy * 2.0 - 1.0, 0.0, 1.0);\n}\n";

/// The fill's colour, of which only alpha is written.
fn fill_pixel(alpha: f32) -> String {
    format!("#version 330\nout vec4 out_color;\nvec4 pixel_main() {{\n    return vec4(1.0, 1.0, 1.0, {alpha:?});\n}}\nvoid main() {{ out_color = pixel_main(); }}\n")
}

/// One alpha-only clear of the picture as the screen quad (see the module
/// doc).
pub struct H2AlphaFill {
    entry: EntryName,
    stages: H2Stages,
}

impl H2AlphaFill {
    /// The fill to `alpha` drawn for `entry`.
    pub fn new(entry: EntryName, alpha: f32) -> Result<Self, String> {
        Ok(Self { entry, stages: link_translated(FILL_VERTEX, &fill_pixel(alpha))? })
    }

    /// Alpha only, unblended, depth always and unwritten, no cull.
    pub fn state() -> PassState {
        PassState {
            depth_write: false,
            depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
            cull: CullKey::NONE,
            write_mask: [wgpu::ColorWrites::ALPHA.bits() as u8, 0, 0, 0],
            ..PassState::default()
        }
    }
}

impl MaterialPasses for H2AlphaFill {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == self.entry).then(|| PassRef {
            vertex: self.stages.vertex.id(),
            fragment: Some(self.stages.fragment.id()),
            layout: screen_layout().id(),
            interface: Some(self.stages.interface.clone()),
            state: Self::state(),
        })
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        Vec::new()
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        if entry != self.entry {
            return Vec::new();
        }
        let size = self.stages.interface.block.as_ref().map_or(0, |block| block.size as usize);
        vec![0u8; size.saturating_sub(HEADER_BYTES)]
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.stages.vertex, &self.stages.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The bloom's passes in stage order: each entry, its role, the target it
/// draws into and the one it samples (`level_frame::h2_level_frame`'s, and
/// `H2LevelScreens::new`'s sources).
pub const BLOOM_PASSES: [(EntryName, Role, TargetRef, TargetRef); 8] = [
    (entries::BLOOM_THRESHOLD, Role::BloomThreshold, BLOOM_DOWNSAMPLED, RESOLVED_TARGET),
    (entries::BLOOM_COPY[0], Role::ScreenCopy, BLOOM_DOWNSAMPLED2, BLOOM_DOWNSAMPLED),
    (entries::BLOOM_COPY[1], Role::ScreenCopy, BLOOM_PRIMARY, BLOOM_DOWNSAMPLED2),
    (entries::BLOOM_BLUR[0], Role::BloomBlur4, BLOOM_SECONDARY, BLOOM_PRIMARY),
    (entries::BLOOM_BLUR[1], Role::BloomBlur4, BLOOM_PRIMARY, BLOOM_SECONDARY),
    (entries::BLOOM_BLUR[2], Role::BloomBlur4, BLOOM_SECONDARY, BLOOM_PRIMARY),
    (entries::BLOOM_BLUR[3], Role::BloomBlur4, BLOOM_PRIMARY, BLOOM_SECONDARY),
    (entries::BLOOM_COMPOSITE, Role::BloomComposite, TargetRef::Ldr, BLOOM_PRIMARY),
];

/// The composite's `dst + src·(1 − dst)` (`SRCBLEND = INVDESTCOLOR`,
/// `DESTBLEND = ONE`), colour only.
fn composite_state() -> PassState {
    let component = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::OneMinusDst, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    let blend = BlendKey::new(Some(wgpu::BlendState { color: component, alpha: component }));
    PassState { write_mask: [wgpu::ColorWrites::COLOR.bits() as u8, 0, 0, 0], ..screen_state(blend, wgpu::CompareFunction::Always) }
}

/// The kit's DXBC library beside `source`'s tags folder, when the kit has
/// `halo2_tag_test.exe` (as `halo2_compose` finds it).
pub fn kit_library(source: &TagSource) -> Option<Arc<Library>> {
    let root = source.loose_root()?.parent()?;
    root.join("halo2_tag_test.exe").is_file().then(|| blam_shade::dxbc::scan::cached(root))
}

/// The object's bloom chain (see the module doc): one material per pass of
/// [`BLOOM_PASSES`], in that order.
pub struct H2ObjectBloom {
    pub materials: Vec<Arc<H2ScreenMaterial>>,
}

impl H2ObjectBloom {
    /// Every pass from `library`, or why one could not be made (the chain is
    /// all or nothing).
    pub fn new(library: &Library) -> Result<Self, String> {
        let mut materials = Vec::with_capacity(BLOOM_PASSES.len());
        for (entry, role, _, source) in BLOOM_PASSES {
            let stage = screen_stage(library, role)?;
            let state = if role == Role::BloomComposite { composite_state() } else { screen_state(BlendKey::NONE, wgpu::CompareFunction::Always) };
            let textures = stage.texture_slots.iter().map(|_| MaterialTexture::frame(source, LINEAR_CLAMP)).collect();
            materials.push(Arc::new(H2ScreenMaterial::new(stage, entry, state, textures, None)?));
        }
        Ok(Self { materials })
    }

    /// Every pass's values for a `scene`-sized frame (`H2LevelScreens::update`'s
    /// bloom part), with `F` = `selfibloomination`.
    pub fn update(&self, scene: [u32; 2], selfibloomination: bool) -> Result<(), String> {
        let bloom = H2Bloom { selfibloomination, ..H2Bloom::default() };
        let kernels = blur_kernels(bloom_size(scene, 120));
        let screen = ScreenVertex::default();
        let mut blur = 0;
        for material in &self.materials {
            match material.role() {
                Role::BloomThreshold => {
                    let (constants, offset) = bloom.threshold_constants(scene);
                    material.set(&[("constants", &constants), ("tex_size", &offset)], &bloom_vertex(Role::BloomThreshold, scene))?;
                }
                Role::BloomBlur4 => {
                    let kernel = kernels[blur.min(kernels.len() - 1)].as_flattened().to_vec();
                    material.set(&[("filter_kernel", &kernel)], &screen)?;
                    blur += 1;
                }
                Role::BloomComposite => {
                    let (brightness, flag) = bloom.composite_constants();
                    material.set(&[("brightness", &brightness), ("bloom_alpha_flag", &[flag])], &bloom_vertex(Role::BloomComposite, scene))?;
                }
                _ => material.set(&[], &screen)?,
            }
        }
        Ok(())
    }
}

/// The bloom's targets for a `scene`-sized frame, at the level frame's
/// places 3 to 7 (resolved, then the four bloom targets), which the chain's
/// materials sample.
pub fn bloom_targets(scene: [u32; 2]) -> [TargetDesc; 5] {
    let target = |name, size| TargetDesc { name, format: H2_TARGET_FORMAT, size };
    [
        target("resolved", None),
        target("bloom downsampled", Some(bloom_size(scene, 480))),
        target("bloom downsampled2", Some(bloom_size(scene, 240))),
        target("bloom primary", Some(bloom_size(scene, 120))),
        target("bloom secondary", Some(bloom_size(scene, 120))),
    ]
}

/// One screen-quad stage: `entry` drawn into `color`, no depth, from the
/// quad's own visible set (`screen` the quad's instance).
pub fn screen_pass(name: &'static str, entry: EntryName, color: TargetRef, view: &View, screen: u32) -> StageDesc {
    StageDesc {
        name,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![color], depth: None, inputs: Vec::new() },
        select: Select { tags: H2_SCREEN, pass: PassFilter::All },
        entry,
        order: DrawOrder::StateSorted,
        view: Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances: vec![(screen, 1.0)], objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    }
}

/// Whether `name` is one of the passes that build the bloom the chain's
/// composite adds (every [`BLOOM_PASSES`] pass but the composite): what a
/// snapshot builds once and holds (`effects::held_bloom`).
pub fn is_bloom_build_stage(name: &str) -> bool {
    BLOOM_PASSES[..BLOOM_PASSES.len() - 1].iter().any(|(entry, ..)| entry.0 == name)
}

/// The chain's stages after the bloom layers: the resolve, then
/// [`BLOOM_PASSES`] each into its target.
pub fn bloom_chain_stages(view: &View, screen: u32) -> Vec<StageDesc> {
    let mut stages = vec![StageDesc { name: "resolve", kind: StageKind::Copy { from: TargetRef::Ldr.index(), to: RESOLVED_TARGET.index() }, ..StageDesc::default() }];
    stages.extend(BLOOM_PASSES.iter().map(|(entry, _, color, _)| screen_pass(entry.0, *entry, *color, view, screen)));
    stages
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fills link through the translated path and validate in naga,
    /// write alpha alone with no depth test; each answers only its entry.
    /// The control: the other entry has no pass.
    #[test]
    fn alpha_fills_write_alpha_only() {
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        for (entry, alpha) in [(ALPHA_CLEAR, 0.0), (ALPHA_FILL, 1.0)] {
            let fill = H2AlphaFill::new(entry, alpha).unwrap_or_else(|why| panic!("{why}"));
            for (stage, kind) in [(&fill.stages.vertex, blam_shade::hlsl::emit::Stage::Vertex), (&fill.stages.fragment, blam_shade::hlsl::emit::Stage::Pixel)] {
                let StageSource::Glsl { source, .. } = &stage.source else { panic!("GLSL") };
                blam_shade::hlsl::naga_check::naga_check(source, kind).unwrap_or_else(|why| panic!("{kind:?}: {why}"));
            }
            let StageSource::Glsl { source, .. } = &fill.stages.fragment.source else { panic!("GLSL") };
            assert!(source.contains(&format!("{alpha:?})")), "{source}");
            let pass = fill.pass(entry, VertexKind::World).expect("its own entry");
            assert_eq!(pass.state.write_mask[0], wgpu::ColorWrites::ALPHA.bits() as u8);
            assert_eq!(pass.state.depth_compare.function(), wgpu::CompareFunction::Always);
            let other = if entry == ALPHA_CLEAR { ALPHA_FILL } else { ALPHA_CLEAR };
            assert!(fill.pass(other, VertexKind::World).is_none());
        }
    }

    /// The held bloom's chain is the passes that build the bloom, the last
    /// of them writing what the composite reads; the composite and the
    /// resolve are not in it (the control).
    #[test]
    fn the_bloom_build_is_every_pass_but_the_composite() {
        let stages = bloom_chain_stages(&View { size: [64, 64], ..View::default() }, 1);
        let built: Vec<&StageDesc> = stages.iter().filter(|stage| is_bloom_build_stage(stage.name)).collect();
        assert_eq!(built.len(), BLOOM_PASSES.len() - 1);
        assert_eq!(built.last().map(|stage| stage.targets.color.clone()), Some(vec![BLOOM_PASSES.last().unwrap().3]), "what the composite reads");
        assert!(!is_bloom_build_stage(BLOOM_PASSES.last().unwrap().0.0), "the composite");
        assert!(!is_bloom_build_stage("resolve"));
    }

    /// The chain draws each pass into the target the level frame does, never
    /// sampling what it draws into; the composite last, onto the picture,
    /// writing colour only; the targets at the level's places with the
    /// level's sizes. The control: the composite's state is not the plain
    /// screen state.
    #[test]
    fn the_chain_follows_the_level_frames() {
        assert!(BLOOM_PASSES.iter().all(|(_, _, color, source)| color != source));
        assert_eq!(BLOOM_PASSES.last().unwrap().2, TargetRef::Ldr);
        let composite = composite_state();
        assert_eq!(composite.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert_ne!(composite, screen_state(BlendKey::NONE, wgpu::CompareFunction::Always));
        let targets = bloom_targets([1280, 720]);
        assert_eq!(targets[1].size, Some([853, 480]));
        assert_eq!(targets[4].size, Some([213, 120]));
        assert_eq!((RESOLVED_TARGET, BLOOM_SECONDARY), (TargetRef::Frame(3), TargetRef::Frame(7)), "the places the materials sample");
        let view = View { size: [64, 64], ..View::default() };
        let stages = bloom_chain_stages(&view, 1);
        assert_eq!(stages.len(), 1 + BLOOM_PASSES.len());
        assert!(matches!(stages[0].kind, StageKind::Copy { to, .. } if to == RESOLVED_TARGET.index()));
        assert!(stages[1..].iter().all(|stage| stage.select.tags == H2_SCREEN && stage.targets.depth.is_none()));
    }

    /// The kit's chain builds (all eight passes) and takes its values; the
    /// control: an unknown constant name is an error.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn kit_bloom_chain_builds() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_bloom_chain_builds: kit skipped (no Halo 2 kit)");
            return;
        };
        let Some(library) = kit_library(&source) else {
            eprintln!("kit_bloom_chain_builds: skipped (no halo2_tag_test.exe beside the kit's tags)");
            return;
        };
        let bloom = H2ObjectBloom::new(&library).unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(bloom.materials.len(), BLOOM_PASSES.len());
        bloom.update([640, 480], true).unwrap();
        eprintln!("NOTE halo 2 object bloom: {} passes", bloom.materials.len());
        assert!(bloom.materials[0].set(&[("no such constant", &[1.0])], &ScreenVertex::default()).is_err());
    }
}
