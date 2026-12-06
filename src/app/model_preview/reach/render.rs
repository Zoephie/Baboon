//! Reach's place in the gen3 pipeline: its exposure stops, its self shadow
//! mask, its lights inline and on the screen, its camo, shield, bloom and
//! composite.

use crate::app::model_preview::gen3::pipeline::FrameValues;
use super::lighting::reach_frame_values;
use eframe::glow::{self, HasContext};

use crate::app::model_preview::common::slots::SlotSurfaces;
use crate::app::model_preview::gen3::effects::screen::Gen3ScreenSettings;
use crate::app::model_preview::gen3::pipeline::gen3_set_cull;
use crate::app::model_preview::gen3::render::Gen3Cx;
use crate::app::model_preview::gen3::render::{Gen3Batch, Gen3Game};
use super::lights::{ReachLitLight, inline_rows};

/// Reach's hooks, and the self shadow mask from its making to the lit pass.
#[derive(Default)]
pub(in crate::app::model_preview) struct ReachGame {
    mask: Option<glow::NativeTexture>,
    /// This frame's lights, from the inline lights to the screen lights.
    lit: Vec<ReachLitLight>,
    /// The shadow's apply program, its uniforms looked up once.
    pub(super) shadow_program: Option<crate::app::model_preview::gl::program::Linked>,
    /// The surfaces of the slot drawing now, traded in from `panes` around
    /// each hook that draws through them.
    pub(super) pane: ReachPane,
    /// Each slot's surfaces while another slot draws.
    panes: SlotSurfaces<ReachPane>,
    /// The final composite's program, its uniforms looked up once.
    pub(super) composite_program: Option<crate::app::model_preview::gl::program::Linked>,
    /// `rasterizer_globals`' screen noise and the image it was uploaded
    /// from, so a preview with another image (another kit, or an edited
    /// `rasterizer_globals`) uploads its own; a failed upload keeps its image
    /// with no texture, so it is not tried again every frame.
    pub(super) noise: Option<(
        std::sync::Arc<crate::app::model_preview::common::image::Image>,
        Option<glow::NativeTexture>,
    )>,
    /// The composites drawn, for the noise's frame-to-frame offset.
    pub(super) noise_frame: u32,
}

/// What Reach keeps for one pane at its size. One `ReachGame` serves every
/// Reach pane of a GL context, so each slot keeps its own (see
/// `SlotSurfaces`): two panes of different sizes would otherwise rebuild
/// them every frame.
#[derive(Default)]
pub(in crate::app::model_preview) struct ReachPane {
    /// The shadow's map and mask, kept between frames.
    pub(super) shadow: Option<super::shadow_pass::ReachShadowTargets>,
    bloom: Option<super::bloom::ReachBloom>,
}

impl ReachGame {
    /// `draw` with `slot`'s own surfaces in `self.pane`, put back after.
    fn in_pane<R>(&mut self, slot: usize, draw: impl FnOnce(&mut Self) -> R) -> R {
        self.panes.swap(slot, &mut self.pane);
        let drawn = draw(self);
        self.panes.swap(slot, &mut self.pane);
        drawn
    }
}

impl Gen3Game for ReachGame {
    /// Its `shield_impact`'s maps.
    fn shield_textures<'a>(
        &self,
        frame: &'a crate::app::model_preview::frame::ModelGpuFrame,
    ) -> Vec<&'a crate::app::model_preview::gen3::shaders::Gen3Texture> {
        frame
            .preview
            .reach
            .shield
            .iter()
            .flat_map(|shield| &shield.settings.textures)
            .collect()
    }

    fn pass_hooks(&self) -> Box<dyn crate::app::model_preview::gen3::pipeline::Gen3PassHooks> {
        Box::new(super::pass_hooks::ReachPassHooks)
    }

    /// `c_player_view::render` hands the screen effects' stops to
    /// `setup_camera_fx_parameters` before anything draws.
    fn stops(&self, screen: &Gen3ScreenSettings) -> f32 {
        screen.stops()
    }

    fn frame_values(&self) -> FrameValues {
        reach_frame_values
    }

    /// The encoded picture. `render_postprocess_blur` (`haloreach.dll`
    /// 0x18026F2B4) downsamples `display` with `downsample_4x4_block` into
    /// `aux_depth_of_field_high_rez`, blurs it there and copies it back over
    /// `display` with `copy_surface` by the blend factor. `display` is the
    /// swap chain's buffer, its views made with no format of their own
    /// (0x180266F90), and its surface table entry has no sRGB flag; the swap
    /// chain the game makes itself is `R8G8B8A8_UNORM` (0x180250C4C). So it
    /// holds the encoded picture, and every read and the blend take those
    /// values as they are. `aux_depth_of_field_high_rez` has sRGB views (surface
    /// table entry 47, 0x180BB9230 + 47 × 88, flag at +40 picks the `_SRGB`
    /// format in 0x1802669E8), which encode as it is written and decode as
    /// it is read: what was stored comes back, so the blur itself works on
    /// the encoded values too.
    fn blur_space(&self) -> crate::app::model_preview::gen3::pipeline::Gen3BlurSpace {
        crate::app::model_preview::gen3::pipeline::Gen3BlurSpace::Encoded
    }

    /// `render_fullscreen_shadow_buffer`: the mask, between the albedo and
    /// the static lighting that reads it.
    unsafe fn self_shadow(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        batches: &[Gen3Batch],
        _order: &[usize],
        _scene: glow::NativeFramebuffer,
    ) {
        self.mask = if cx.frame.self_shadow {
            self.in_pane(cx.slot, |game| unsafe { game.draw_shadow(cx, batches) })
        } else {
            None
        };
    }

    /// `build_simple_light_draw_list`, before the static pass reads it.
    fn inline_lights(&mut self, cx: &mut Gen3Cx<'_>) -> Vec<[[f32; 4]; 5]> {
        self.lit = Self::frame_lights_of(cx);
        inline_rows(&self.lit)
    }

    fn lit_values(&mut self, cx: &mut Gen3Cx<'_>) {
        let state = &mut *cx.state;
        if let Some(mask) = self.mask.take() {
            state.shadow_mask = Some(mask);
            state.pass_values.set([("shadow_mask_enabled", [1.0; 4])]);
        }
    }

    /// `c_lights_view::render`: after the static lighting, before what blends.
    unsafe fn screen_lights(&mut self, cx: &mut Gen3Cx<'_>, accumulation: glow::NativeFramebuffer) {
        let lit = std::mem::take(&mut self.lit);
        unsafe {
            Self::draw_screen_lights(cx, &lit, accumulation);
            cx.core.bind_slot_vertices(cx.gl, cx.slot);
            gen3_set_cull(cx.gl, cx.frame);
            cx.gl.depth_func(glow::LEQUAL);
            cx.gl.depth_mask(false);
            cx.gl.blend_func(glow::ONE, glow::ONE);
        }
    }

    /// Full camo, through `globals`' curves: only where the object has it.
    fn camo(&mut self, cx: &mut Gen3Cx<'_>) -> Option<bool> {
        let (frame, state) = (cx.frame, &mut *cx.state);
        let draw = frame
            .preview
            .reach
            .camo
            .as_ref()
            .map(|camo| camo.draw(1.0))?;
        let values = [
            ("k_vs_active_camo_factor", draw.factor),
            ("p_lighting_constant_9", draw.factor),
        ];
        state.pass_values.set(values);
        frame.active_camo.then_some(draw.opaque)
    }

    unsafe fn shield(&mut self, cx: &mut Gen3Cx<'_>) {
        unsafe { super::shield::draw_reach_shield(cx.state, cx.core, cx.gl, cx.frame, cx.slot) }
    }

    unsafe fn bloom(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        framebuffer: glow::NativeFramebuffer,
        accumulation: glow::NativeTexture,
        size: [i32; 2],
    ) -> Option<glow::NativeTexture> {
        self.in_pane(cx.slot, |game| unsafe {
            let vertices = cx.state.empty_array(cx.gl);
            if game.pane.bloom.is_none() {
                game.pane.bloom = super::bloom::ReachBloom::new(cx.gl, cx.core.black_flat);
            }
            game.pane
                .bloom
                .as_mut()?
                .build(cx.gl, vertices, framebuffer, accumulation, size)
        })
    }

    unsafe fn composite(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        framebuffer: glow::NativeFramebuffer,
        accumulation: glow::NativeTexture,
        bloom: Option<glow::NativeTexture>,
        screen: Gen3ScreenSettings,
        _size: [i32; 2],
    ) {
        unsafe {
            let depth = cx.state.object_depth(cx.gl, framebuffer);
            self.draw_composite(cx, accumulation, bloom, depth, screen);
        }
    }
}
