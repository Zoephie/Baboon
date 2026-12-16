//! Halo 4's full camo on the wgpu object frame (SW-H4b): the GL preview's
//! `H4Game::draw_camo` (`h4::camo_pass`, `c_render_active_camo::
//! render_object_callback`, X360 0x83B65270, MCC 0x140914160), drawn after
//! the composite, and what the object's passes read beyond their material
//! ([`H4ObjectLevel`]).
//!
//! With the preview's active camo on and `globals`' `active camo[0]` read
//! (`H4Features::camo`), the draw is `H4Camo::draw(1.0, time)` (the camo at
//! full; the GL preview's `split`). Then, as the GL preview draws it:
//!
//! - **Split** (`H4Game::split`): fully transparent (`!has_base`), the
//!   object draws nothing into the scene (its instance leaves the visible
//!   set, and the self shadow is off: `H4ObjectFeatures::of`); below that,
//!   its lit base draws as ever.
//! - **The copy** (`resolve_framebuffer_for_active_camo`, GL's
//!   `copy_tex_sub_image_2d` of the finished picture): the LDR target into
//!   [`camo_target`] (`RGBA8`, bilinear and clamped when read: the GL
//!   texture's parameters, no sampler object over them).
//! - **Depth** with no lit base: the depth cleared, then the camo parts
//!   drawn depth only ([`super::materials::CAMO_DEPTH`]), so only the
//!   nearest part shows.
//! - **The camo** ([`super::materials::CAMO`]): each part whose material has
//!   an `active_camo` technique, `alpha_blend` over the picture, depth
//!   tested and not written (over a lit base pulled toward the eye), reading
//!   the copy as `sceneTexture_texture` and the camo's constants
//!   ([`camo_globals`]: `ps_activeCamoFactor`, `ps_distortionTextureTransform`,
//!   `distortionTextureEnabled`, `ps_textureSize`); `globals`' distortion
//!   texture is the material's own map (`resolve` binds it as
//!   `distortionTexture_texture`).
//!
//! The parts draw from a mirror of the object mesh tagged [`CAMO_TAGS`], so
//! the camo stages see only it and the scene's other stages never do.

use std::sync::Arc;

use super::materials::{CAMO, CAMO_DEPTH, H4LevelGlobals};
use blam_sim::render_methods::render_method_types::Gen3Value;
use blam_sim::render::render_active_camo_halo4::H4CamoDraw;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::games::halo2::screen::screen_instance;
use blam_render::rasterizer::rasterizer_render_targets::LDR_FORMAT;
use blam_render::rasterizer::DEPTH_CLEAR;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::SamplerState;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;

/// The camo's mirror of the object: drawn only by the camo stages.
pub const CAMO_TAGS: DrawableTags = DrawableTags::H4_CAMO;

/// The copy of the picture the camo reads: the GL preview's `RGBA8`, read
/// bilinear and clamped (its `camo_scene` texture's parameters).
pub const CAMO_SCENE_SAMPLER: SamplerState = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };

/// The copy's target: the LDR target's format and size (a copy needs both
/// alike).
pub fn camo_target() -> TargetDesc {
    TargetDesc { name: "halo4 camo scene", format: LDR_FORMAT, size: None }
}

/// The constants `draw_camo` sets for every camo pass, for a picture of
/// `size` pixels.
pub fn camo_globals(draw: &H4CamoDraw, size: [u32; 2]) -> [(&'static str, Gen3Value); 4] {
    let [width, height] = size.map(|side| side.max(1) as f32);
    [
        ("ps_activeCamoFactor", Gen3Value::Floats(draw.factor)),
        ("ps_distortionTextureTransform", Gen3Value::Floats(draw.transform)),
        ("distortionTextureEnabled", Gen3Value::Floats([f32::from(u8::from(draw.textured)); 4])),
        ("ps_textureSize", Gen3Value::Floats([width, height, 1.0 / width, 1.0 / height])),
    ]
}

/// The object's camo: its draw at full, the frame target of its copy, and
/// the scene instance of its mirror.
#[derive(Debug, Clone, Copy)]
pub struct H4ObjectCamo {
    pub draw: H4CamoDraw,
    /// The copy's frame target index ([`camo_target`]).
    pub scene_target: u32,
    /// The mirror's scene instance.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub mirror: u32,
}

impl H4ObjectCamo {
    /// The copy's frame target.
    pub fn scene(&self) -> TargetRef {
        TargetRef::Frame(self.scene_target)
    }

    /// The object mesh's mirror (its buffers and parts shared; each part
    /// draws its own material's camo entries).
    pub fn mirror_mesh(object: &MeshDesc) -> MeshDesc {
        object.clone()
    }

    /// The mirror's instance (mesh `mirror`), at the object's place.
    pub fn instance(mirror: MeshId) -> Instance {
        Instance { tags: CAMO_TAGS, ..screen_instance(mirror) }
    }

    /// The stages after the composite: the copy, the depth with no lit
    /// base, the camo.
    pub fn stages(&self) -> Vec<StageDesc> {
        let over_picture = TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() };
        let mut stages = vec![StageDesc { name: "halo4 camo copy", kind: StageKind::Copy { from: TargetRef::Ldr.index(), to: self.scene().index() }, ..StageDesc::default() }];
        if !self.draw.has_base {
            stages.push(StageDesc {
                name: "halo4 camo depth",
                kind: StageKind::Draw,
                targets: over_picture.clone(),
                clear: Some(ClearValues { color: None, depth: Some(DEPTH_CLEAR), stencil: None }),
                select: Select { tags: CAMO_TAGS, pass: PassFilter::All },
                entry: CAMO_DEPTH,
                order: DrawOrder::StateSorted,
                ..StageDesc::default()
            });
        }
        stages.push(StageDesc {
            name: "halo4 camo",
            kind: StageKind::Draw,
            targets: over_picture,
            select: Select { tags: CAMO_TAGS, pass: PassFilter::All },
            entry: CAMO,
            order: DrawOrder::StateSorted,
            ..StageDesc::default()
        });
        stages
    }
}

/// What the object view's passes read beyond their material, by name: the
/// self shadow's mask (`ps_view_shadow_mask`, SW-H4's `SelfShadowMask`) and
/// the camo's copy of the picture (`sceneTexture_texture`, the GL preview's
/// `camo_scene` hook).
#[derive(Debug, Clone, Copy, Default)]
pub struct H4ObjectLevel {
    pub mask: Option<TargetRef>,
    pub camo_scene: Option<TargetRef>,
}

impl H4ObjectLevel {
    /// Whether it answers anything (a scene with neither leaves the
    /// materials' level unset).
    pub fn answers(&self) -> bool {
        self.mask.is_some() || self.camo_scene.is_some()
    }

    pub fn shared(self) -> Arc<dyn H4LevelGlobals> {
        Arc::new(self)
    }
}

impl H4LevelGlobals for H4ObjectLevel {
    fn global(&self, name: &str, view: &View, instance: Option<&Instance>) -> Option<Gen3Value> {
        let _ = (name, view, instance);
        None
    }

    fn texture(&self, name: &str, instance: Option<&Instance>) -> Option<MaterialTexture> {
        let _ = instance;
        match name {
            "ps_view_shadow_mask" => self.mask.map(|target| MaterialTexture::frame(target, SamplerState::point_clamp())),
            "sceneTexture_texture" => self.camo_scene.map(|target| MaterialTexture::frame(target, CAMO_SCENE_SAMPLER)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(has_base: bool) -> H4CamoDraw {
        H4CamoDraw { factor: [1.0, 0.8, -0.8, 0.3], transform: [1.0, 1.0, 0.5, 0.25], textured: true, has_base }
    }

    /// With no lit base: the copy, the depth (cleared, the depth entry),
    /// then the camo, all over the LDR picture and the scene's depth, only
    /// the mirror's tag. With a base: no depth stage (the control: the stage
    /// lists differ).
    #[test]
    fn the_camo_draws_after_the_copy() {
        let camo = H4ObjectCamo { draw: draw(false), scene_target: 13, mirror: 5 };
        let stages = camo.stages();
        let names: Vec<_> = stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["halo4 camo copy", "halo4 camo depth", "halo4 camo"]);
        assert!(matches!(stages[0].kind, StageKind::Copy { from, to } if from == TargetRef::Ldr.index() && to == TargetRef::Frame(13).index()));
        assert_eq!(stages[1].clear.and_then(|clear| clear.depth), Some(DEPTH_CLEAR));
        assert_eq!((stages[1].entry, stages[2].entry), (CAMO_DEPTH, CAMO));
        for stage in &stages[1..] {
            assert_eq!(stage.targets.color, [TargetRef::Ldr]);
            assert_eq!(stage.targets.depth, Some(TargetRef::Depth));
            assert_eq!(stage.select.tags, CAMO_TAGS);
        }
        let based = H4ObjectCamo { draw: draw(true), ..camo };
        assert_eq!(based.stages().iter().map(|stage| stage.name).collect::<Vec<_>>(), ["halo4 camo copy", "halo4 camo"]);
        assert_eq!(camo_target().format, LDR_FORMAT);
        assert_eq!(DrawableTags::NAMED.iter().filter(|t| t.intersects(CAMO_TAGS)).count(), 1, "a bit of its own");
    }

    /// The constants `draw_camo` sets: the factor and transform as drawn,
    /// the texture's switch, the picture's size and its inverse.
    #[test]
    fn the_camo_constants_are_draw_camos() {
        let globals = camo_globals(&draw(false), [1000, 500]);
        let value = |name: &str| globals.iter().find(|(known, _)| *known == name).map(|(_, value)| value.clone());
        assert_eq!(value("ps_activeCamoFactor"), Some(Gen3Value::Floats([1.0, 0.8, -0.8, 0.3])));
        assert_eq!(value("distortionTextureEnabled"), Some(Gen3Value::Floats([1.0; 4])));
        assert_eq!(value("ps_textureSize"), Some(Gen3Value::Floats([1000.0, 500.0, 0.001, 0.002])));
        let plain = camo_globals(&H4CamoDraw { textured: false, ..draw(false) }, [1000, 500]);
        assert_eq!(plain[2].1, Gen3Value::Floats([0.0; 4]));
    }

    /// The object's passes find the mask and the copy by name, each only
    /// when the scene has it (the control: an empty level answers nothing).
    #[test]
    fn the_object_level_answers_by_name() {
        let level = H4ObjectLevel { mask: Some(TargetRef::Frame(2)), camo_scene: Some(TargetRef::Frame(9)) };
        assert_eq!(level.texture("ps_view_shadow_mask", None).and_then(|t| t.frame_target()), Some(TargetRef::Frame(2)));
        let scene = level.texture("sceneTexture_texture", None).expect("the copy");
        assert_eq!((scene.frame_target(), scene.sampler), (Some(TargetRef::Frame(9)), CAMO_SCENE_SAMPLER));
        assert!(level.texture("ps_view_albedo", None).is_none());
        let empty = H4ObjectLevel::default();
        assert!(!empty.answers() && empty.texture("sceneTexture_texture", None).is_none());
    }
}
