//! Halo 2's object sprites on the wgpu renderer (SW-SP): the GL preview's
//! `H2Game::draw_before_antennas` (light volumes, liquids, contrails) and
//! `H2Game::draw_flares` (lens flares), drawn after the shields and before
//! the bloom (`Dx9Pipeline::finish`: `draw_dx9_sprites`, then the bloom),
//! through the shared sprite quads (`games::halo_ce::sprite_quads`, the GL's
//! one sprite program), from the same data and simulations, so the GL
//! preview is their pixel oracle.
//!
//! In the GL's order, each kind only where the frame shows it
//! (`frame.shown`):
//!
//! - **Light volumes** (`rasterizer_light_volume_render`, the GL's
//!   `H2LightVolume::quads`): each volume of each placement, its bitmap
//!   additive when `fuzzy`, else premultiplied (`gen3_set_blend`), one
//!   colour a quad; the effect's onset kept by placement
//!   (`attachments_update`, [`EffectOnsets`]) as the GL slot keeps them.
//! - **Liquids** (`rasterizer_liquid_draw`): each arc's sprites,
//!   premultiplied.
//! - **Contrails** (the vertex builder, `0x14A480`): the field stepped to the
//!   frame (`H2ContrailField::advance`, carried from bake to bake), each
//!   contrail's quads in its bitmap's current image and its own blend, a
//!   colour at each corner.
//! - **Lens flares** (`lens_flare_draw_callback`): each placement's sprites
//!   (`H2FlareAt::sprites`), the highlight branch, `SRC_ALPHA, ONE`, depth
//!   tested only for `occluded by solid objects`; the outer and inner
//!   occlusion patches (`occlusion_patches`) measured on the GPU against
//!   the frame's depth (`sprite_quads`' module doc), a flare whose outer
//!   patch covers nothing on screen skipped and a missing inner share taken
//!   as 0, as the GL's `draw_flares`. The sprites are worked with both
//!   shares at 1; which share a reflection's alpha takes (`not affected by
//!   inner occlusion`: the outer) and whether it grows with the chained one
//!   (`radius scaled by occlusion`) are the reflection's own flags, not in
//!   the sprite handed back, so they are read off a second working with the
//!   chained share at ½ (the outer at 1): the sprites line up one for one
//!   (every alpha stays above 0), a sprite whose alpha held takes the outer
//!   share, and one whose extent shrank to ¾ grows.
//!
//! Every quad's map is the placement's decoded image, left out where the
//! GL's upload would fail (an image cut short). The antennas
//! (`draw_antennas`, SW-H2CE) come after the contrails and before the
//! flares, as the GL draws them; the particle systems (`draw_dx9_particles`,
//! before all of these) draw through the effects layer's particle stage
//! (`object_frame`).

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::models::model_features::paths;
use blam_sim::effects::lens_flares::FlareSprite;
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::render::render_quads::AntennaQuad;
use blam_sim::render::render_view::camera_view_frame;
use blam_sim::effects::effects::EffectOnsets;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::render::render_blend::Gen3Blend;
use blam_sim::effects::contrails_halo2::H2ContrailField;
use blam_sim::effects::contrails_halo2::H2ContrailQuad;
use blam_sim::objects::lights_halo2::AttachmentDraw;
use blam_sim::effects::liquid_halo2::LiquidScratch;
use crate::app::model_preview::next::games::halo_ce::object_sprites::draws_object_sprites;
use crate::app::model_preview::next::games::halo_ce::sprite_quads::{
    OcclusionFactor, QuadFlare, QuadFeed, QuadLook, QuadPatch, QuadSlots, QuadSprite, add_quad_slots, flare_quad, quad_stage,
};
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_scene::Scene;
use blam_render::render::StageDesc;

/// The sprites' stage entry.
pub const H2_OBJECT_SPRITES: EntryName = EntryName("h2 object sprites");
/// Their stage's name.
pub const H2_OBJECT_SPRITES_STAGE: &str = "h2 object sprites";

/// Whether `frame`'s object has anything this module draws.
pub(in crate::app::model_preview) fn has_object_sprites(frame: &ModelGpuFrame) -> bool {
    let h2 = &frame.preview.h2;
    !(h2.light_volumes.is_empty() && h2.liquids.is_empty() && h2.contrails.is_empty() && h2.flares.is_empty() && frame.preview.antennas.is_empty())
}

/// The sprites' stage (after the shields, before the bloom).
pub fn h2_sprite_stage() -> StageDesc {
    quad_stage(H2_OBJECT_SPRITES_STAGE, H2_OBJECT_SPRITES)
}

/// What the sprites keep from frame to frame (the GL's `H2Slot` without its
/// maps): the contrails' field, the effects' onsets and the lists each
/// frame's quads are built into.
#[derive(Default)]
pub(in crate::app::model_preview) struct H2SpriteSimulations {
    contrails: H2ContrailField,
    onsets: EffectOnsets,
    volume_quads: Vec<AntennaQuad>,
    liquid: LiquidScratch,
    contrail_quads: Vec<H2ContrailQuad>,
    flare_sprites: Vec<FlareSprite>,
    flare_probes: Vec<FlareSprite>,
}

/// An image the GL's upload takes (a whole one).
fn uploadable(image: Option<&Arc<Image>>) -> Option<Arc<Image>> {
    image.filter(|image| image.whole()).cloned()
}

/// A plain quad: four corners, one colour each.
fn plain_quad(image: &Arc<Image>, look: QuadLook, corners: [[f32; 5]; 4], colors: [[f32; 4]; 4]) -> QuadSprite {
    QuadSprite { image: Arc::clone(image), look, corners, colors, flare: None }
}

/// How a flare sprite takes the occlusion, from its probe (module doc):
/// the share its alpha takes and whether it grows with the chained one.
pub(in crate::app::model_preview) fn read_probe(sprite: &FlareSprite, probe: Option<&FlareSprite>) -> (OcclusionFactor, bool) {
    let Some(probe) = probe else { return (OcclusionFactor::Chained, false) };
    let factor = if probe.alpha > sprite.alpha * 0.75 { OcclusionFactor::Outer } else { OcclusionFactor::Chained };
    let shrunk = |axis: usize| sprite.extent[axis].abs() > 0.0 && probe.extent[axis].abs() < sprite.extent[axis].abs() * 0.875;
    (factor, shrunk(0) || shrunk(1))
}

impl H2SpriteSimulations {
    /// `draw_before_antennas` and `draw_flares` for `frame`: its quads in
    /// the GL's order (module doc); none when the frame draws no sprites
    /// (`draws_object_sprites`), the contrails then not stepped either (the
    /// GL steps them only in the pass that draws them).
    pub(in crate::app::model_preview) fn quads(&mut self, frame: &ModelGpuFrame) -> Vec<QuadSprite> {
        if !draws_object_sprites(frame) {
            return Vec::new();
        }
        let h2 = &frame.preview.h2;
        let view = camera_view_frame(&frame.camera);
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let time = frame.time;
        let mut quads = Vec::new();
        let values_of = |object: u8| frame.function_values_of_object(object);
        self.contrails.advance(&h2.contrails, values_of, bones, time, frame.geometry_id);
        for (index, at) in h2.light_volumes.iter().enumerate() {
            if !frame.shown.is(paths::H2_LIGHT_VOLUMES, index) {
                continue;
            }
            let values = frame.function_values_of_object(at.object);
            let onset = self.onsets.of(at.object, at.scale_name(), values, time);
            let colors = frame.change_colors_of_object(at.object);
            for volume in at.volumes() {
                let Some(image) = uploadable(volume.bitmap()) else { continue };
                let look = QuadLook::Widget(if volume.fuzzy() { Gen3Blend::Additive } else { Gen3Blend::PreMultiplied });
                let draw = AttachmentDraw { values, change_colors: &colors, bones, view: &view, time, onset };
                at.quads(volume, draw, &mut self.volume_quads);
                quads.extend(self.volume_quads.iter().map(|quad| plain_quad(&image, look, quad.corners, [quad.color; 4])));
            }
        }
        for (index, at) in h2.liquids.iter().enumerate() {
            if !frame.shown.is(paths::H2_LIQUIDS, index) {
                continue;
            }
            let values = frame.function_values_of_object(at.object);
            for arc in at.arcs() {
                let Some(image) = uploadable(arc.bitmap()) else { continue };
                at.quads(arc, values, bones, &view, time, &mut self.liquid);
                let look = QuadLook::Widget(Gen3Blend::PreMultiplied);
                quads.extend(self.liquid.quads.iter().map(|quad| plain_quad(&image, look, quad.corners, [quad.color; 4])));
            }
        }
        for (index, at) in h2.contrails.iter().enumerate() {
            if !frame.shown.is(paths::H2_CONTRAILS, index) {
                continue;
            }
            let shown = self.contrails.image(index, at);
            let Some(image) = uploadable(at.frames().get(shown).and_then(Option::as_ref)) else { continue };
            let colors = frame.change_colors_of_object(at.object);
            self.contrails.quads(index, at, &view, &colors, &mut self.contrail_quads);
            let look = QuadLook::Widget(at.blend());
            quads.extend(self.contrail_quads.iter().map(|quad| plain_quad(&image, look, quad.corners, quad.colors)));
        }
        // `draw_antennas` (SW-H2CE), between `draw_before_antennas` and the
        // flares: each shown antenna's quads (`antenna_quads`: those whose
        // map uploaded), `SRC_ALPHA, ONE_MINUS_SRC_ALPHA` into colour only
        // outside gen3; a spring's through gen3's alpha blend
        // (`draw_textured_transparent_quad`). Halo 2's antennas have no
        // spring (`AntennaSprings::advance` hands back a tip only for
        // Reach's), so each rests: no tip.
        for (index, antenna) in frame.preview.antennas.iter().enumerate() {
            if !frame.shown.is(paths::ANTENNAS, index) {
                continue;
            }
            let Some(image) = uploadable(Some(&antenna.image)) else { continue };
            let look = if antenna.has_spring() { QuadLook::Widget(Gen3Blend::AlphaBlend) } else { QuadLook::Antenna };
            quads.extend(antenna.quads(bones, &view, None).iter().map(|quad| plain_quad(&image, look, quad.corners, [quad.color; 4])));
        }
        for (index, at) in h2.flares.iter().enumerate() {
            if !frame.shown.is(paths::H2_FLARES, index) {
                continue;
            }
            let occlusion = at.occlusion_patches(bones, &view).map(|(outer, inner)| (QuadPatch::of(&outer, &view), inner.map(|inner| QuadPatch::of(&inner, &view))));
            let values = frame.function_values_of_object(at.object);
            let colors = frame.change_colors_of_object(at.object);
            let onset = self.onsets.of(at.object, at.scale_name(), values, time);
            let draw = AttachmentDraw { values, change_colors: &colors, bones, view: &view, time, onset };
            at.sprites(draw, [1.0; 2], &mut self.flare_sprites);
            if self.flare_sprites.is_empty() {
                continue;
            }
            at.sprites(draw, [0.5, 1.0], &mut self.flare_probes);
            let aligned = self.flare_probes.len() == self.flare_sprites.len();
            for (at_sprite, sprite) in self.flare_sprites.iter().enumerate() {
                let Some(image) = uploadable(at.flare.images.get(sprite.image)) else { continue };
                let probe = if aligned { self.flare_probes.get(at_sprite) } else { None };
                let (factor, grows) = read_probe(sprite, probe);
                let parts = QuadFlare { center: sprite.center, factor, grows, highlight: sprite.highlight, occlusion };
                quads.push(flare_quad(sprite, image, &view, parts));
            }
        }
        quads
    }
}

/// The sprites' simulations and the slots' feed.
pub struct H2SpriteFeed {
    simulations: Mutex<H2SpriteSimulations>,
    quads: Arc<QuadFeed>,
}

impl H2SpriteFeed {
    /// The frame's quads worked and dealt to the slots.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame) {
        let quads = self.simulations.lock().unwrap_or_else(PoisonError::into_inner).quads(frame);
        self.quads.set(&quads);
    }

    /// This frame's runs drawn, the quads they hold, and the runs past the
    /// slots.
    #[cfg(test)]
    pub fn counts(&self) -> (usize, usize, usize) {
        self.quads.counts()
    }
}

/// What [`add_h2_sprite_slots`] put in a scene.
pub struct H2SpriteSlots {
    pub feed: H2SpriteFeed,
    pub slots: QuadSlots,
}

/// The sprites' slots into `scene` (one instance tagged `OBJECT`, answering
/// [`H2_OBJECT_SPRITES`]).
pub(in crate::app::model_preview) fn add_h2_sprite_slots(scene: &mut Scene) -> H2SpriteSlots {
    let slots = add_quad_slots(scene, H2_OBJECT_SPRITES, "h2 object sprites");
    let feed = H2SpriteFeed { simulations: Mutex::new(H2SpriteSimulations::default()), quads: Arc::clone(&slots.feed) };
    H2SpriteSlots { feed, slots }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sprite(alpha: f32, extent: [f32; 2]) -> FlareSprite {
        FlareSprite { center: [0.0; 3], extent, rotation: 0.0, color: [1.0; 3], alpha, image: 0, highlight: Some(1.0), tint: None, depth_tested: false }
    }

    /// The probe (chained share ½, outer 1): an alpha that halved takes the
    /// chained share, one that held the outer; an extent at ¾ grows. With no
    /// probe (the lists did not line up) the plain reading: chained, no
    /// growth.
    #[test]
    fn the_probe_says_which_share_and_whether_it_grows() {
        let full = sprite(0.8, [2.0, 1.0]);
        assert_eq!(read_probe(&full, Some(&sprite(0.4, [2.0, 1.0]))), (OcclusionFactor::Chained, false));
        assert_eq!(read_probe(&full, Some(&sprite(0.8, [2.0, 1.0]))), (OcclusionFactor::Outer, false), "the control: the alpha held");
        assert_eq!(read_probe(&full, Some(&sprite(0.4, [1.5, 0.75]))), (OcclusionFactor::Chained, true));
        assert_eq!(read_probe(&full, None), (OcclusionFactor::Chained, false));
    }

    /// The slots answer the sprites' entry only once dealt a run, and the
    /// stage reads the depth.
    #[test]
    fn the_slots_answer_the_sprite_stage() {
        use blam_render::render_methods::render_method_submit::MaterialPasses;
        use blam_render::render_methods::render_method_submit::VertexKind;
        let mut scene = Scene::default();
        let added = add_h2_sprite_slots(&mut scene);
        assert!(added.slots.materials[0].pass(H2_OBJECT_SPRITES, VertexKind::World).is_none());
        assert_eq!(added.feed.counts(), (0, 0, 0));
        let stage = h2_sprite_stage();
        assert_eq!((stage.entry, stage.depth_read_only), (H2_OBJECT_SPRITES, true));
    }
}
