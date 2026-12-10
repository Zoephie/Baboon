//! Halo CE's object lens flares on the wgpu renderer (SW-SP): the GL
//! preview's `CeGame::draw_flares`, the last of the object's sprites (after
//! its own groups, `draw_dx9_sprites`), drawn through the shared sprite
//! quads ([`super::sprite_quads`]), so the GL preview is their pixel oracle.
//!
//! Each light of the object (`preview.ce.lights`), then each light its
//! effects made this frame (`CeObjectSimulations::frame_lights`), in that
//! order: `occlusion_patch` (`rasterizer_lens_flares_submit_occlusion_tests`:
//! none for a first-person flare or a black light), its share measured
//! (`flare_seen`: 1 for `no occlusion test`, MCC tag_test `sub_839E40`),
//! then `CeLight::sprites` (`rasterizer_lens_flares_draw`) with the share,
//! each sprite through the plain colour-times-map branch with `SRC_ALPHA,
//! ONE`, no depth test. The sprites are worked here with the share at 1 and
//! the share applied on the GPU (`sprite_quads`' module doc: alpha linear
//! in it, the radius by `(o + 1) / 2` under `radius scaled by occlusion`).
//! That flag is the reflection's own and not in the sprite the light hands
//! back, so it is read off a second working at a share of ½: the sprites
//! line up one for one (every alpha halves, none drops to 0), and a sprite
//! whose extent shrinks to ¾ grows with the share.

use std::sync::Arc;

use super::object_sprites::draws_object_sprites;
use super::sprite_quads::{OcclusionFactor, QuadFlare, QuadPatch, QuadSprite, flare_quad};
use crate::app::model_preview::ce::lights::CeLight;
use crate::app::model_preview::common::flares::FlareSprite;
use crate::app::model_preview::common::view::camera_view_frame;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::next::scene::EntryName;

/// The object flares' stage entry.
pub const CE_OBJECT_FLARES: EntryName = EntryName("ce object flares");
/// Their stage's name.
pub const CE_OBJECT_FLARES_STAGE: &str = "flares";

/// Whether the probe sprite (worked at a share of ½) grew with the share:
/// its extent ¾ of the sprite's.
pub(in crate::app::model_preview) fn grows_with_share(sprite: &FlareSprite, probe: &FlareSprite) -> bool {
    let shrunk = |axis: usize| sprite.extent[axis].abs() > 0.0 && probe.extent[axis].abs() < sprite.extent[axis].abs() * 0.875;
    shrunk(0) || shrunk(1)
}

/// `draw_flares` for `frame`: the quads of the object's lights' flares and
/// of `made` (the lights its effects made this frame), in the GL's order;
/// none when the frame draws no sprites (`draws_object_sprites`).
pub(in crate::app::model_preview) fn ce_flare_quads(frame: &ModelGpuFrame, made: &[CeLight]) -> Vec<QuadSprite> {
    if !draws_object_sprites(frame) {
        return Vec::new();
    }
    let view = camera_view_frame(&frame.camera);
    let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
    let mut quads = Vec::new();
    for light in frame.preview.ce.lights.iter().chain(made) {
        let (outputs, colors) = frame.ce.state_of(light.object);
        let Some(patch) = light.occlusion_patch(&outputs, &colors, bones, &view) else { continue };
        let Some(flare) = light.flare.as_deref() else { continue };
        let occlusion = (!flare.no_occlusion_test).then(|| (QuadPatch::of(&patch, &view), None));
        let sprites = light.sprites(&outputs, &colors, bones, &view, frame.time, 1.0);
        let probes = light.sprites(&outputs, &colors, bones, &view, frame.time, 0.5);
        let aligned = probes.len() == sprites.len();
        for (index, sprite) in sprites.iter().enumerate() {
            // The GL draws a sprite only where its map uploaded.
            let Some(image) = flare.images.get(sprite.image).filter(|image| image.whole()) else { continue };
            let grows = aligned && grows_with_share(sprite, &probes[index]);
            let parts = QuadFlare { center: sprite.center, factor: OcclusionFactor::Chained, grows, highlight: None, occlusion };
            quads.push(flare_quad(sprite, Arc::clone(image), &view, parts));
        }
    }
    quads
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sprite(extent: [f32; 2]) -> FlareSprite {
        FlareSprite { center: [0.0; 3], extent, rotation: 0.0, color: [1.0; 3], alpha: 1.0, image: 0, highlight: None, tint: None, depth_tested: false }
    }

    /// A sprite whose probe shrank to ¾ grows with the share; one the same
    /// size does not (the control); a sprite of no extent cannot tell.
    #[test]
    fn a_sprite_that_shrinks_with_the_share_grows() {
        assert!(grows_with_share(&sprite([2.0, 1.0]), &sprite([1.5, 0.75])));
        assert!(!grows_with_share(&sprite([2.0, 1.0]), &sprite([2.0, 1.0])), "the control: the same size");
        assert!(!grows_with_share(&sprite([0.0, 0.0]), &sprite([0.0, 0.0])));
    }
}
