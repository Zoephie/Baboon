//! Reach's frame-end screen shaders (S4-SCREEN): the `shader_screen`s an
//! object's area screen effects carry (the Forge screen effect orbs
//! `olde_timey` and `eerie`), drawn after the composite and before the
//! blur, as the GL preview's `finish_picture` draws them. The shared
//! machinery (the slots' copy, under, draw and encode; the material over
//! the screen triangle) is `halo3::object_screen_shaders`'; this file
//! translates Reach's.
//!
//! Each `rmss` material's `default` pass is translated by [`ReachShaders`]
//! on the skinned vertex ([`reach_skinned_layout`]), as the GL preview's
//! `Gen3Sources::screen_pass` translates it, and read with the kit's
//! `reference shaders` rule ([`reach_read_method`]). Its globals are
//! Reach's ([`reach_frame_values`]) at the sampled screen settings' stops.
//! The slots' two targets are fixed frame slots ([`SCREEN_SHADER_COPY`],
//! [`SCREEN_SHADER_LIGHT`]), after the post's (13 to 15) and the flares'
//! result (16).

use super::materials::reach_skinned_layout;
use blam_sim::tag_files::tag_loader::reach_read_method;
use super::object_sprites::put_target;
use super::shaders::ReachShaders;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::effects::screen_effect::Gen3ScreenShader;
use crate::app::model_preview::load::TagReader;
use blam_sim::render::render_view::DepthConvention;
use crate::app::model_preview::next::games::halo3::materials::sampler_groups;
use crate::app::model_preview::next::games::halo3::object_screen_shaders::{SCREEN_COPY_FORMAT, SCREEN_LIGHT_FORMAT, ScreenShaderMaterial, ScreenShaderTargets, ScreenShaders};
use crate::app::model_preview::next::games::halo3::shaders::Halo3Vertex;
use blam_render::render::render_scene::Scene;
use blam_render::render::FrameDesc;
use blam_render::render::TargetDesc;
use blam_render::render::TargetRef;
use crate::app::model_preview::reach::lighting::reach_frame_values;
use crate::core::source::TagSource;

/// The picture's copy the screen shaders read (`behind`).
pub const SCREEN_SHADER_COPY: TargetRef = TargetRef::Frame(17);
/// The screen shaders' destination, the picture in light.
pub const SCREEN_SHADER_LIGHT: TargetRef = TargetRef::Frame(18);

/// The slots' targets.
pub const SCREEN_SHADER_TARGETS: ScreenShaderTargets = ScreenShaderTargets { copy: SCREEN_SHADER_COPY, light: SCREEN_SHADER_LIGHT };

/// A Reach object's screen shaders, in its scene.
pub struct ReachScreenShaders {
    pub shaders: ScreenShaders,
}

impl ReachScreenShaders {
    /// `frame`'s screen shader materials translated and attached to `scene`
    /// (module doc); none when the preview has none.
    pub(in crate::app::model_preview) fn attach(source: &TagSource, shaders: &mut ReachShaders, scene: &mut Scene, frame: &ModelGpuFrame, depth: DepthConvention) -> Option<Self> {
        let reader = TagReader::new(source);
        let group = u32::from_be_bytes(*b"rmss");
        let layout = reach_skinned_layout();
        let built = ScreenShaders::build(scene, frame, &layout, |index, gen3| {
            let path = frame.preview.materials.get(index).map(|material| material.shader_path.clone()).unwrap_or_default();
            let method = reach_read_method(&reader, &path, "shader_screen", group)?;
            let definition = shaders.definition(&method.definition_path).ok_or_else(|| format!("{} did not read", method.definition_path))?;
            if definition.name != "screen" {
                return Err(format!("{}: not a screen method", definition.path));
            }
            let options: Vec<usize> = method.options.iter().map(|option| (*option).max(0) as usize).collect();
            let groups = sampler_groups(&gen3);
            let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
            let pass = shaders.method_pass(&definition, &options, "default", Halo3Vertex::Skinned, &states)?;
            let vertex = shaders.stage(pass.vertex).map(|stage| stage.source.clone()).ok_or("the vertex stage was not kept")?;
            let pixel = pass.fragment.and_then(|id| shaders.stage(id)).map(|stage| stage.source.clone()).ok_or("the pixel stage was not kept")?;
            ScreenShaderMaterial::new(index, gen3, &pass, &vertex, &pixel, &layout, depth, SCREEN_SHADER_COPY)
        })?;
        Some(Self { shaders: built })
    }

    /// The materials placed for this frame's `shaders`, with Reach's
    /// globals at `size` and the screen settings' `stops`.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, shaders: &[Gen3ScreenShader], size: [u32; 2], stops: f32) {
        let size = size.map(|side| side as i32);
        self.shaders.bake(frame, shaders, |name| reach_frame_values(frame, name, size, stops));
    }

    /// The triangles the last bake draws.
    pub fn instances(&self) -> Vec<(u32, f32)> {
        self.shaders.instances()
    }

    /// The last bake's frame-end shaders no material drew.
    pub fn undrawn(&self) -> usize {
        self.shaders.undrawn()
    }

    /// The slots' stages into `frame` at `at` (after the composite), their
    /// targets put in place; the index past them.
    pub fn insert_stages(&self, frame: &mut FrameDesc, at: usize) -> usize {
        if self.shaders.slots == 0 {
            return at;
        }
        put_target(frame, SCREEN_SHADER_COPY, TargetDesc { name: "reach screen shader copy", format: SCREEN_COPY_FORMAT, size: None });
        put_target(frame, SCREEN_SHADER_LIGHT, TargetDesc { name: "reach screen shader light", format: SCREEN_LIGHT_FORMAT, size: None });
        self.shaders.insert_stages(frame, at, SCREEN_SHADER_TARGETS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The slots' targets sit past the post's and the flares' fixed slots,
    /// apart from each other.
    #[test]
    fn the_targets_sit_past_the_fixed_slots() {
        let index = |target: TargetRef| match target {
            TargetRef::Frame(index) => index,
            other => panic!("{other:?} is not a frame target"),
        };
        let fixed = [super::super::object_post::POST_BEHIND, super::super::object_post::CAMO_LIGHT, super::super::object_post::BLOOM_SOURCE, super::super::object_flares::FLARE_RESULT].map(index);
        for own in [SCREEN_SHADER_COPY, SCREEN_SHADER_LIGHT].map(index) {
            assert!(fixed.iter().all(|other| own > *other), "{own} against {fixed:?}");
        }
        assert_ne!(index(SCREEN_SHADER_COPY), index(SCREEN_SHADER_LIGHT));
    }
}
