//! The gen3 games' drawing, as the renderer hands each frame over: Halo 3,
//! ODST, Reach and Halo 4.

use std::sync::Arc;

use eframe::glow;

use crate::app::model_preview::data::{RenderModelPreview, RenderModelPreviewBatch};
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::common::plain::PlainRender;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::renderer::{FrameCx, GameRender, RenderCore, keep_sized};
use super::effects::screen::Gen3ScreenSettings;
use super::pipeline::stops_exposure;
use super::pipeline::{FrameValues, Gen3PassHooks, NoPassHooks, PictureCopies, plain_frame_values};
use super::shaders::{Gen3Material, Gen3ShieldSettings, Gen3Texture};
use super::sprites::{Gen3Sprite, Gen3Sprites, OwnSortPlace};
use super::state::Gen3State;

/// A batch the gen3 pipeline draws, with its material.
pub(in crate::app::model_preview) type Gen3Batch = (Gen3BatchRef, Arc<Gen3Material>);

/// One of a preview's batches, held by its index: the pipeline gathers the
/// frame's batches every frame, and a copy of each would copy its region and
/// permutation names too. Reads as the batch itself.
#[derive(Clone)]
pub(in crate::app::model_preview) struct Gen3BatchRef {
    preview: Arc<RenderModelPreview>,
    index: usize,
}

impl Gen3BatchRef {
    /// `preview`'s batch `index`, if it has one.
    pub(in crate::app::model_preview) fn new(preview: &Arc<RenderModelPreview>, index: usize) -> Option<Self> {
        preview.batches.get(index)?;
        Some(Self {
            preview: Arc::clone(preview),
            index,
        })
    }

    /// Its place among the preview's batches.
    pub(in crate::app::model_preview) fn index(&self) -> usize {
        self.index
    }
}

impl std::ops::Deref for Gen3BatchRef {
    type Target = RenderModelPreviewBatch;

    fn deref(&self) -> &RenderModelPreviewBatch {
        // `new` checked the index, and the preview behind the `Arc` never changes.
        &self.preview.batches[self.index]
    }
}

/// What a gen3 hook draws with: the frame's `FrameCx` and the gen3
/// pipeline's own state.
pub(in crate::app::model_preview) struct Gen3Cx<'a> {
    pub(in crate::app::model_preview) gl: &'a glow::Context,
    pub(in crate::app::model_preview) frame: &'a ModelGpuFrame,
    pub(in crate::app::model_preview) core: &'a mut RenderCore,
    pub(in crate::app::model_preview) slot: usize,
    pub(in crate::app::model_preview) state: &'a mut Gen3State,
}

/// Where the gen3 games differ inside the shared pipeline
/// ([`Gen3State::draw`]). Each default is what a game without the stage
/// does: Halo 3's and ODST's, whose own differences are the self shadow.
///
/// # Safety
///
/// Every `unsafe fn` hook here makes GL calls: call it only on the thread
/// whose GL context `cx.gl` names is current, with every handle in `cx` (and
/// in `self`) made in that context and not yet deleted. Draw ranges are
/// checked where they are built (`model_draw_range`) and uploads pass Rust
/// slices, so nothing else is asked of the caller.
pub(in crate::app::model_preview) trait Gen3Game {
    /// What the game sets in its passes that the shared binder does not.
    fn pass_hooks(&self) -> Box<dyn Gen3PassHooks> {
        Box::new(NoPassHooks)
    }

    /// Take out of `batches` what draws apart from the scene.
    fn split(&mut self, _frame: &ModelGpuFrame, _batches: &mut Vec<Gen3Batch>) {}

    /// What the engine's globals hold for the game's passes.
    fn frame_values(&self) -> FrameValues {
        plain_frame_values
    }

    /// The exposure stops the scene draws at, from the screen effects.
    fn stops(&self, _screen: &Gen3ScreenSettings) -> f32 {
        0.0
    }

    /// After the albedo and its decals, before the lights.
    unsafe fn after_albedo(
        &mut self,
        _cx: &mut Gen3Cx<'_>,
        _albedo: glow::NativeFramebuffer,
        _size: [i32; 2],
    ) {
    }

    /// The self shadow ahead of the lit pass.
    unsafe fn self_shadow(
        &mut self,
        _cx: &mut Gen3Cx<'_>,
        _batches: &[Gen3Batch],
        _order: &[usize],
        _scene: glow::NativeFramebuffer,
    ) {
    }

    /// After the opaque parts' lit pass, the batches in `order`: what reads
    /// it, as Halo 3's self shadow's apply does.
    unsafe fn after_opaque(&mut self, _cx: &mut Gen3Cx<'_>, _order: &[usize]) {}

    /// After the static lighting, its blend set additive: the object's own
    /// lights, each on its own over `batches`.
    unsafe fn dynamic_lights(&mut self, _cx: &mut Gen3Cx<'_>, _batches: &[Gen3Batch]) {}

    /// The lights the lit pass reads inline, as `simple_lights` rows; the
    /// game draws the rest over the screen.
    fn inline_lights(&mut self, _cx: &mut Gen3Cx<'_>) -> Vec<[[f32; 4]; 5]> {
        Vec::new()
    }

    /// What the opaque lit pass reads of the self shadow.
    fn lit_values(&mut self, _cx: &mut Gen3Cx<'_>) {}

    /// Lights drawn over the screen after the static lighting.
    unsafe fn screen_lights(
        &mut self,
        _cx: &mut Gen3Cx<'_>,
        _accumulation: glow::NativeFramebuffer,
    ) {
    }

    /// What composites among the blended parts, where it lies farther than
    /// `nearer_than`.
    unsafe fn blended(&mut self, _cx: &mut Gen3Cx<'_>, _nearer_than: f64, _size: [i32; 2]) {}

    /// Whether the camo pass draws, and if so whether opaque: asked once a
    /// frame, ahead of the blended transparents it sorts among. Pass values
    /// set here hold for the camo's own draw alone.
    fn camo(&mut self, cx: &mut Gen3Cx<'_>) -> Option<bool> {
        cx.frame.active_camo.then_some(false)
    }

    /// Shield passes after the shared shield impact.
    unsafe fn shield(&mut self, _cx: &mut Gen3Cx<'_>) {}

    /// The textures of the game's own shield, uploaded ahead of the shared
    /// shield impact's.
    fn shield_textures<'a>(&self, _frame: &'a ModelGpuFrame) -> Vec<&'a Gen3Texture> {
        Vec::new()
    }

    /// The shield impact's settings the object names itself, ahead of any a
    /// material carries.
    fn shield_settings<'a>(&self, _frame: &'a ModelGpuFrame) -> Option<&'a Gen3ShieldSettings> {
        None
    }

    /// What each object gives its own shield impact, for a game that gates
    /// it per object (Halo 3's and ODST's; see [`Gen3ObjectShield`]); none
    /// keeps every object on the shared readings and the opened object's
    /// settings.
    ///
    /// [`Gen3ObjectShield`]: super::shaders::Gen3ObjectShield
    fn object_shields<'a>(
        &self,
        _frame: &'a ModelGpuFrame,
    ) -> Option<&'a [super::shaders::Gen3ObjectShield]> {
        None
    }

    /// The gels of the game's own object lights, one entry a light, uploaded
    /// after the shield's textures.
    fn light_gels<'a>(&self, _frame: &'a ModelGpuFrame) -> Vec<Option<&'a Image>> {
        Vec::new()
    }

    /// Sprites after the rest, before the bloom.
    unsafe fn late_sprites(&mut self, _cx: &mut Gen3Cx<'_>) {}

    /// The bloom of what `accumulation` holds, drawn into `framebuffer`.
    unsafe fn bloom(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        framebuffer: glow::NativeFramebuffer,
        accumulation: glow::NativeTexture,
        size: [i32; 2],
    ) -> Option<glow::NativeTexture>;

    /// The lit scene and its bloom onto `framebuffer`.
    unsafe fn composite(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        framebuffer: glow::NativeFramebuffer,
        accumulation: glow::NativeTexture,
        bloom: Option<glow::NativeTexture>,
        screen: Gen3ScreenSettings,
        size: [i32; 2],
    );

    /// In the sprite pass, once a frame after the shared simulations: the
    /// game's own.
    unsafe fn advance_own_sprites(&mut self, _cx: &mut Gen3Sprites<'_>) {}

    /// The game's own sprites that sort among the shared ones at `place`,
    /// each with its distance, from `eye_distance`'s along the view. None
    /// draw among the distortions.
    fn own_sorted_sprites(
        &self,
        _frame: &ModelGpuFrame,
        _bones: Option<&[[f32; 4]]>,
        _eye_distance: &dyn Fn([f32; 3]) -> f32,
        _place: OwnSortPlace,
    ) -> Vec<(f64, Gen3Sprite)> {
        Vec::new()
    }

    /// The exposures the cheap particles lerp between by their alpha
    /// (`cheap_particles_render.fx`: `lerp(ps_view_exposure.x,
    /// ps_view_self_illum_exposure.y, alpha)`), at the frame's `stops`: the
    /// shared exposure, both alike.
    fn cheap_exposures(&self, stops: f32) -> [f32; 2] {
        let exposure = stops_exposure(stops)[0];
        [exposure, exposure]
    }

    /// In the sprite pass, in its far-to-near order: `sprite`, if it is the
    /// game's own to draw. Whether it was.
    unsafe fn draw_own_sprite(&mut self, _cx: &mut Gen3Sprites<'_>, _sprite: Gen3Sprite) -> bool {
        false
    }

    /// Whether the game draws over the finished picture, around its screen
    /// shaders and blur (Halo 3's and ODST's VISR and motion suck).
    fn picture_effects(&self, _frame: &ModelGpuFrame, _screen: &Gen3ScreenSettings) -> bool {
        false
    }

    /// What the screen blur blurs and blends. ODST's light:
    /// `render_postprocess_blur` (`atlas_tag_test.exe` 0x140936930) has
    /// `blur_display` (0x14095DF50) downsample `display` into the
    /// `R16G16B16A16_FLOAT` `aux_small` and blur it there, then copies it
    /// back over `display` by the blend factor; `display` is
    /// `R8G8B8A8_UNORM_SRGB` (surface table 0x1419503E0, made by
    /// 0x140917BA0), so each read decodes and the blend mixes light. Halo 3
    /// has no screen blur: its `area_screen_effect` has no blur fields, and
    /// its `blur_display` serves only a UI bitmap's `render as screen blur`.
    fn blur_space(&self) -> super::pipeline::Gen3BlurSpace {
        super::pipeline::Gen3BlurSpace::Light
    }

    /// The frame's screen settings, once a frame before the picture effects,
    /// whether or not any of them draws: for state that must see the frames
    /// an effect is off (VISR's sweep starts over when it comes back).
    fn screen_settled(&mut self, _slot: usize, _uploads: u64, _screen: &Gen3ScreenSettings) {}

    /// Over the finished picture, before its screen shaders.
    unsafe fn before_screen_shaders(
        &mut self,
        _cx: &mut Gen3Cx<'_>,
        _screen: &Gen3ScreenSettings,
        _copies: &PictureCopies,
    ) {
    }

    /// Over the finished picture, after its blur.
    unsafe fn after_blur(
        &mut self,
        _cx: &mut Gen3Cx<'_>,
        _screen: &Gen3ScreenSettings,
        _copies: &PictureCopies,
    ) {
    }

    /// Each simulation the game keeps for `slot` while it holds its
    /// `uploads`th model, by name.
    #[cfg(all(test, any(target_os = "macos", windows)))]
    fn each_simulation(
        &self,
        _slot: usize,
        _uploads: u64,
        _visit: &mut dyn FnMut(&str, &dyn std::fmt::Debug),
    ) {
    }
}

/// A gen3 game's drawing: the slot's own draw, then the gen3 pipeline with
/// `G`'s hooks. Each gen3 game has its own, which the renderer's game table
/// picks.
pub(in crate::app::model_preview) struct Gen3Pipeline<G> {
    /// The pipeline's own state, between and within frames.
    state: Gen3State,
    game: G,
}

impl<G: Gen3Game + Default> Default for Gen3Pipeline<G> {
    fn default() -> Self {
        let game = G::default();
        Self {
            state: Gen3State {
                hooks: game.pass_hooks(),
                ..Default::default()
            },
            game,
        }
    }
}

impl<G: Gen3Game> Gen3Pipeline<G> {
    /// The pipeline's state, and the game's hooks.
    fn parts(&mut self) -> (&mut Gen3State, &mut dyn Gen3Game) {
        (&mut self.state, &mut self.game)
    }
}

impl<G: Gen3Game> GameRender for Gen3Pipeline<G> {
    /// The scene's depth copy is the frame's own, made while its picture draws.
    unsafe fn prepare(&mut self, cx: &mut FrameCx<'_>) {
        // The newest shared targets, for this frame (handed back in
        // `finish`); `begin_frame` swaps them for a set that fits its scene.
        if self.state.targets.is_none() {
            self.state.targets = cx.core.gen3_targets.pop();
        }
        self.state.depth_copy = None;
        // A frame that stopped before its last sprites leaves no queue for
        // this one to draw from.
        self.state.sprite_queue = None;
    }

    /// With no gen3 shading to draw (game shaders off, a mode without maps, a
    /// context short of GLSL 4.10), the plain draw.
    unsafe fn shade(&mut self, cx: &mut FrameCx<'_>) {
        if !cx.core.gen3_draws(cx.frame) {
            return unsafe { PlainRender.shade(cx) };
        }
        self.state.frame_values = self.game.frame_values();
        unsafe {
            // Halo 3's and ODST's self shadow draws through dx9 shadow passes.
            cx.core.prepare_dx9_programs(cx.gl, cx.frame);
            // A material with translated passes draws through them; the rest
            // carry only the shadow passes, which replace nothing. A material
            // whose shader tag is missing has no render method, and the game
            // draws none of its parts (Ares `part_is_renderable`).
            let frame = cx.frame;
            cx.core
                .draw_slot_batches(cx.gl, frame, cx.slot, &|core, material| {
                    core.gen3_material(frame, material).is_some()
                        || frame
                            .textures
                            .as_ref()
                            .and_then(|textures| textures.get(material))
                            .is_some_and(|textures| textures.missing_method)
                });
            let (state, game) = self.parts();
            state.draw(cx.core, game, cx.gl, frame, cx.slot, &frame.visible_batches);
        }
    }

    unsafe fn finish(&mut self, cx: &mut FrameCx<'_>) {
        if !cx.core.gen3_draws(cx.frame) {
            unsafe {
                if cx.core.draws_object_sprites(cx.frame) {
                    use super::sprites::SpriteStage;
                    let (state, game) = self.parts();
                    state.draw_sprites(
                        cx.core,
                        game,
                        cx.gl,
                        cx.frame,
                        cx.slot,
                        SpriteStage::FartherThan(f64::NEG_INFINITY),
                    );
                    state.draw_sprites(cx.core, game, cx.gl, cx.frame, cx.slot, SpriteStage::Rest);
                }
            }
        }
        // The targets go back for the next gen3 frame, whichever game's.
        if let Some(targets) = self.state.targets.take()
            && let Some(evicted) = keep_sized(&mut cx.core.gen3_targets, targets)
        {
            unsafe { evicted.delete(cx.gl) };
        }
    }

    #[cfg(all(test, any(target_os = "macos", windows)))]
    fn each_simulation(
        &self,
        slot: usize,
        uploads: u64,
        visit: &mut dyn FnMut(&str, &dyn std::fmt::Debug),
    ) {
        self.game.each_simulation(slot, uploads, visit);
    }
}

#[cfg(test)]
mod batch_tests {
    use super::*;

    #[test]
    fn a_batch_ref_reads_its_own_batch_and_refuses_one_past_the_end() {
        let preview = Arc::new(RenderModelPreview {
            batches: vec![
                RenderModelPreviewBatch {
                    region_name: "hull".to_owned(),
                    ..Default::default()
                },
                RenderModelPreviewBatch {
                    region_name: "turret".to_owned(),
                    material_index: 3,
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        let batch = Gen3BatchRef::new(&preview, 1).expect("in range");
        assert_eq!(batch.region_name, "turret");
        assert_eq!(batch.material_index, 3);
        assert_eq!(batch.index(), 1);
        assert!(Gen3BatchRef::new(&preview, 2).is_none());
        // A copy shares the preview rather than its names.
        let copy = batch.clone();
        assert!(std::ptr::eq(&*copy, &*batch));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{Shot, ShotOptions, shoot};
    use crate::core::game::GameId;

    /// A gen3 tag from a source that names no game draws through Halo 3's
    /// hooks on the legacy route, and so draws as a Halo 3 frame does: its
    /// sprites once, from inside the gen3 pipeline, and not again after it.
    #[test]
    fn a_gen3_frame_with_no_game_draws_as_halo_3s_does() {
        let Some(source) = kit_source(GameId::Halo3) else {
            return;
        };
        let shot = Shot {
            model: "objects\\vehicles\\warthog\\warthog".to_owned(),
            shaders: true,
            lights: true,
            yaw: 0.6,
            pitch: 0.25,
            kind: Some("vehicle".to_owned()),
        };
        let options = ShotOptions {
            time: 3.0,
            ..ShotOptions::new(GameId::Halo3)
        };
        let without = ShotOptions {
            no_game: true,
            ..options.clone()
        };
        let shown = shoot(&source, &[(shot.clone(), options), (shot, without)]);
        assert!(
            shown[0].pixels.iter().any(|byte| *byte != 0),
            "the warthog drew"
        );
        assert!(
            shown[0].pixels == shown[1].pixels,
            "the frame with no game drew differently"
        );
    }
}
