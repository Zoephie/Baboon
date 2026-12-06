//! Halo 4's place in the gen3 pipeline: its holograms, full camo, self
//! shadow mask, screen lights, shield, flares, bloom and composite.

use crate::app::model_preview::gen3::pipeline::FrameValues;
use super::lighting::h4_frame_values;
use eframe::glow::{self, HasContext};

use crate::app::model_preview::common::slots::{GameSlots, SlotSurfaces};
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::gen3::effects::screen::Gen3ScreenSettings;
use crate::app::model_preview::gen3::pipeline::gen3_set_cull;
use crate::app::model_preview::gen3::render::Gen3Cx;
use crate::app::model_preview::gen3::render::{Gen3Batch, Gen3Game};
use crate::app::model_preview::gen3::shaders::Gen3Value;
use crate::app::model_preview::gen3::sprites::{Gen3Sprite, Gen3Sprites, OwnSortPlace};
use super::camo::H4CamoDraw;
use super::effects::gl::H4EffectFrame;
use super::holograms::{HologramPicture, draws_as_hologram};
use crate::app::model_preview::common::sprites::layered_distance;
use crate::app::model_preview::particles::{LiveFrame, SimFrame};

/// [`H4Game::flare_geometry`]: the reflections' vertex array and buffer,
/// laid out once for the pass and program that last drew them.
pub(super) struct FlareGeometry {
    pub(super) vertex_array: glow::NativeVertexArray,
    pub(super) buffer: glow::NativeBuffer,
    pub(super) laid_out_for: Option<(
        std::sync::Arc<crate::app::model_preview::gen3::shaders::Gen3Pass>,
        glow::NativeProgram,
    )>,
}

/// Halo 4's hooks, and what it carries through a frame: the holograms and
/// their picture, the camo and what it draws over, and the shadow mask.
#[derive(Default)]
pub(in crate::app::model_preview) struct H4Game {
    /// The shadow's horizontal, vertical and apply programs.
    pub(super) shadow_programs: Option<[Option<glow::NativeProgram>; 3]>,
    /// The surfaces of the slot drawing now, traded in from `panes` around
    /// each hook that draws through them.
    pub(super) pane: H4Pane,
    /// Each slot's surfaces while another slot draws.
    panes: SlotSurfaces<H4Pane>,
    /// The final composite's program.
    pub(super) composite_program: Option<crate::app::model_preview::gl::program::Linked>,
    /// The corners the flare reflections draw from, and the pass and
    /// program whose attributes the vertex array is laid out for (the pass
    /// held, so its address is not another's after a reload).
    pub(super) flare_geometry: Option<FlareGeometry>,
    holograms: Vec<Gen3Batch>,
    hologram: Option<HologramPicture>,
    camo: Option<H4CamoDraw>,
    camo_batches: Vec<Gen3Batch>,
    mask: Option<glow::NativeTexture>,
    /// Each of the renderer's slots' state.
    slots: GameSlots<super::slot::H4Slot>,
}

/// What Halo 4 keeps for one pane at its size: its surfaces and the bitmaps
/// uploaded for its preview. Each slot keeps its own (see `SlotSurfaces`).
#[derive(Default)]
pub(in crate::app::model_preview) struct H4Pane {
    /// The shadow's depth, blurs and mask, kept between frames.
    pub(super) shadow: Option<super::shadow_pass::H4ShadowTargets>,
    /// The hologram surfaces and the screen materials' bitmaps.
    pub(super) surfaces: Option<super::holograms::H4Holograms>,
    /// The view's bloom chain.
    pub(super) bloom: Option<super::bloom::H4Bloom>,
    /// The holograms' own bloom chain: kept apart from the view's, so a
    /// snapshot's held view bloom (`RenderCore::held_bloom`) survives the
    /// holograms building theirs.
    pub(super) hologram_bloom: Option<super::bloom::H4Bloom>,
    /// The holograms' bloom the last draw built, which a held draw reads
    /// its window of (`hologram_window`). It belongs to `hologram_bloom`'s
    /// surfaces, which is why the two live together in one pane.
    pub(super) held_hologram_bloom: Option<glow::NativeTexture>,
    /// A held draw's window of `held_hologram_bloom`, at its size, and the
    /// program that copies it.
    pub(super) hologram_window: Option<(
        crate::app::model_preview::gl::program::Linked,
        crate::app::model_preview::gl::target::ColorTarget,
    )>,
    /// The colour grading lookup and the image it was uploaded from. Holding
    /// the image keeps its address from going to a later preview's, so a new
    /// load always uploads its own. A failed upload keeps its image with no
    /// texture, so it is not tried again every frame.
    pub(super) grading: crate::app::model_preview::gl::upload::ArcKeyed<
        crate::app::model_preview::common::image::Image,
        Option<glow::NativeTexture>,
    >,
}

impl H4Game {
    /// `draw` with `slot`'s own surfaces in `self.pane`, put back after.
    fn in_pane<R>(&mut self, slot: usize, draw: impl FnOnce(&mut Self) -> R) -> R {
        self.panes.swap(slot, &mut self.pane);
        let drawn = draw(self);
        self.panes.swap(slot, &mut self.pane);
        drawn
    }
}

impl Gen3Game for H4Game {
    /// Its shield's maps.
    fn shield_textures<'a>(
        &self,
        frame: &'a ModelGpuFrame,
    ) -> Vec<&'a crate::app::model_preview::gen3::shaders::Gen3Texture> {
        frame
            .preview
            .h4
            .shield
            .iter()
            .flat_map(|shield| &shield.textures)
            .collect()
    }

    fn pass_hooks(&self) -> Box<dyn crate::app::model_preview::gen3::pipeline::Gen3PassHooks> {
        Box::new(super::pass_hooks::H4PassHooks::default())
    }

    /// Holograms draw apart from the scene (`RenderHolograms`). Full camo
    /// (`render_object_mesh_parts`): a camo object's parts draw only into the
    /// shadow and as camo, so nothing of it lands in the light; below full
    /// transparency its lit base does.
    ///
    /// The hologram and camo lists keep their buffers from frame to frame.
    fn split(&mut self, frame: &ModelGpuFrame, batches: &mut Vec<Gen3Batch>) {
        self.holograms.clear();
        self.holograms
            .extend(batches.extract_if(.., |(_, material)| draws_as_hologram(material)));
        self.camo = frame
            .preview
            .h4
            .camo
            .as_ref()
            .filter(|_| frame.active_camo)
            .map(|camo| camo.draw(1.0, frame.time));
        self.camo_batches.clear();
        match self.camo {
            Some(draw) if !draw.has_base => {
                self.camo_batches.append(batches);
                self.camo_batches.append(&mut self.holograms);
            }
            Some(_) => self.camo_batches.extend(batches.iter().cloned()),
            None => {}
        }
    }

    /// `RenderHolograms`' generate pass: after the albedo and its decals,
    /// before the lights.
    unsafe fn after_albedo(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        albedo: glow::NativeFramebuffer,
        size: [i32; 2],
    ) {
        self.hologram = if self.holograms.is_empty() {
            None
        } else {
            let holograms = std::mem::take(&mut self.holograms);
            let picture = self.in_pane(cx.slot, |game| unsafe {
                game.generate_holograms(cx, &holograms, albedo, size)
            });
            self.holograms = holograms;
            picture
        };
    }

    fn frame_values(&self) -> FrameValues {
        h4_frame_values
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
        self.mask = if cx.frame.self_shadow && self.camo.is_none_or(|draw| draw.has_base) {
            self.in_pane(cx.slot, |game| unsafe { game.draw_shadow(cx, batches) })
        } else {
            None
        };
    }

    fn lit_values(&mut self, cx: &mut Gen3Cx<'_>) {
        let state = &mut *cx.state;
        if let Some(mask) = self.mask.take() {
            state.shadow_mask = Some(mask);
            let floor = [0.0, super::shadow::DIRECT_FLOOR, 0.0, 0.0];
            state
                .pass_values
                .set([("ps_bsp_lightmap_scale_constants", floor)]);
        }
    }

    /// `MidnightLightParfait::Render`: after the static lighting, before
    /// what blends.
    unsafe fn screen_lights(&mut self, cx: &mut Gen3Cx<'_>, accumulation: glow::NativeFramebuffer) {
        unsafe {
            self.draw_lights(cx, accumulation);
            cx.core.bind_slot_vertices(cx.gl, cx.slot);
            gen3_set_cull(cx.gl, cx.frame);
            cx.gl.depth_func(glow::LEQUAL);
            cx.gl.depth_mask(false);
            cx.gl.blend_func(glow::ONE, glow::ONE);
        }
    }

    /// `QueueHologramApply`: the holograms' composite is one more
    /// transparent, at their sphere.
    unsafe fn blended(&mut self, cx: &mut Gen3Cx<'_>, nearer_than: f32, size: [i32; 2]) {
        if let Some(picture) = self
            .hologram
            .take_if(|picture| layered_distance(crate::app::model_preview::common::sprites::GlobalSortLayer::Normal, picture.distance) > nearer_than)
        {
            self.in_pane(cx.slot, |game| unsafe {
                game.composite_holograms(cx, &picture, size)
            })
        }
    }

    /// Halo 4's camo draws after the composite, not here.
    fn camo(&mut self, _cx: &mut Gen3Cx<'_>) -> Option<bool> {
        None
    }

    unsafe fn shield(&mut self, cx: &mut Gen3Cx<'_>) {
        unsafe { self.draw_shield(cx.core, cx.state, cx.gl, cx.frame, cx.slot) }
    }

    unsafe fn late_sprites(&mut self, cx: &mut Gen3Cx<'_>) {
        // The effects that did not link, said each frame they stay missing.
        let uploads = cx.core.slot_uploads(cx.slot);
        if let Some(h4) = self.slots.current(cx.slot, uploads) {
            for failure in h4.effects.failures() {
                cx.core.note(failure.clone());
            }
        }
        unsafe { self.draw_flares(cx.core, cx.state, cx.gl, cx.frame, cx.slot) }
    }

    unsafe fn bloom(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        framebuffer: glow::NativeFramebuffer,
        accumulation: glow::NativeTexture,
        size: [i32; 2],
    ) -> Option<glow::NativeTexture> {
        let (gl, frame, core) = (cx.gl, cx.frame, &mut *cx.core);
        let state = &mut *cx.state;
        self.in_pane(cx.slot, |game| unsafe {
            let vertices = state.empty_array(gl);
            let grading = game.grading_texture(gl, frame);
            if game.pane.bloom.is_none() {
                game.pane.bloom = super::bloom::H4Bloom::new(gl, core.black_flat, core.white_volume);
            }
            let settings = &super::bloom::VIEW_BLOOM;
            let picture = super::bloom::BloomPicture {
                scene: framebuffer,
                accumulation,
                size,
            };
            game.pane.bloom.as_mut()?.build(gl, vertices, picture, grading.as_ref(), settings)
        })
    }

    unsafe fn composite(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        framebuffer: glow::NativeFramebuffer,
        accumulation: glow::NativeTexture,
        bloom: Option<glow::NativeTexture>,
        screen: Gen3ScreenSettings,
        size: [i32; 2],
    ) {
        self.in_pane(cx.slot, |game| unsafe {
            let depth = cx.state.object_depth(cx.gl, framebuffer);
            game.draw_composite(cx, accumulation, bloom, depth, screen);
            if let Some(draw) = game.camo {
                let batches = std::mem::take(&mut game.camo_batches);
                game.draw_camo(cx, &batches, draw, size);
                game.camo_batches = batches;
            }
        })
    }

    /// The trailing tracers step on, and the effects' GL state follows the
    /// slot's geometry.
    unsafe fn advance_own_sprites(&mut self, cx: &mut Gen3Sprites<'_>) {
        let frame = cx.frame;
        let h4 = self.slots.of(cx.slot, cx.uploads);
        unsafe { h4.sync_effects(cx.gl, frame) };
        if frame
            .preview
            .h4
            .tracers
            .iter()
            .any(|tracer| tracer.trails())
        {
            let values = |object: u8| frame.function_values_of_object(object);
            let tracers = &frame.preview.h4.tracers;
            h4.trails.advance(
                tracers,
                values,
                cx.onsets,
                SimFrame {
                    bones: cx.bones,
                    eye: cx.view.eye,
                    time: frame.time,
                    load: frame.geometry_id,
                },
            );
        }
    }

    /// The tracers, and the light volumes and particle systems that draw
    /// through their material, from packed state.
    /// The tracers sort after the light volumes, before the particles.
    fn own_sorted_sprites(
        &self,
        frame: &ModelGpuFrame,
        bones: Option<&[[f32; 4]]>,
        eye_distance: &dyn Fn([f32; 3]) -> f32,
        place: OwnSortPlace,
    ) -> Vec<(f32, Gen3Sprite)> {
        if place != OwnSortPlace::BeforeParticles {
            return Vec::new();
        }
        let tracers = frame.preview.h4.tracers.iter().enumerate();
        tracers
            .map(|(at, tracer)| {
                let distance = eye_distance(tracer.origin(bones)) - tracer.sort_bias();
                (
                    layered_distance(tracer.sort_layer(), distance),
                    Gen3Sprite::Tracer(at),
                )
            })
            .collect()
    }

    /// The view's exposure and its self illumination's, as Halo 4's
    /// globals hold them.
    fn cheap_exposures(&self, _stops: f32) -> [f32; 2] {
        let channel = |name: &str, at: usize| match super::lighting::h4_frame_value(name) {
            Some(Gen3Value::Floats(value)) => value[at],
            _ => 1.0,
        };
        [
            channel("ps_view_exposure", 0),
            channel("ps_view_self_illum_exposure", 1),
        ]
    }

    unsafe fn draw_own_sprite(&mut self, cx: &mut Gen3Sprites<'_>, sprite: Gen3Sprite) -> bool {
        let (gl, frame, bones, view) = (cx.gl, cx.frame, cx.bones, cx.view);
        // A hidden tracer draws nothing, its sort place kept.
        if let Gen3Sprite::Tracer(index) = sprite
            && !frame
                .shown
                .is(crate::app::model_preview::common::features::paths::H4_TRACERS, index)
        {
            return true;
        }
        let h4 = self.slots.of(cx.slot, cx.uploads);
        let shared = H4EffectFrame {
            gl,
            frame,
            depth: cx.depth_copy,
            size: cx.size,
            placeholder: cx.placeholder,
        };
        let drew = unsafe {
            match sprite {
                Gen3Sprite::Tracer(index) => {
                    let at = &frame.preview.h4.tracers[index];
                    let values = frame.function_values_of_object(at.object);
                    let onset = cx.onsets.of(at.object, at.scale_name(), values, frame.time);
                    let draw = if at.trails() {
                        let to = SimFrame {
                            bones,
                            eye: view.eye,
                            time: frame.time,
                            load: frame.geometry_id,
                        };
                        h4.trails.draw(index, at, values, to, onset)
                    } else {
                        at.draw(values, bones, view.eye, frame.time, onset)
                    };
                    if let Some(draw) = draw {
                        let material = &at.definition.material;
                        let mut fx = shared.cx(&mut h4.effects, at.object);
                        super::effects::tracer_pass::draw_h4_tracer(&mut fx, material, &draw);
                        true
                    } else {
                        false
                    }
                }
                Gen3Sprite::Leaves(_) => return false,
                Gen3Sprite::Volume(index) => {
                    let at = &frame.preview.gen3.light_volumes[index];
                    let Some(material) = at.h4_material() else {
                        return false;
                    };
                    let values = frame.function_values_of_object(at.object);
                    let onset = cx.onsets.of(at.object, at.scale_name(), values, frame.time);
                    match at.h4_draw(values, bones, view, frame.time, onset) {
                        Some(draw) => {
                            let mut fx = shared.cx(&mut h4.effects, at.object);
                            super::effects::light_volume_pass::draw_h4_light_volume(
                                &mut fx, material, &draw,
                            );
                            true
                        }
                        None => false,
                    }
                }
                Gen3Sprite::System(index) => {
                    let system = &frame.preview.particles[index];
                    let Some(render) = system.look.material.as_ref().and_then(|render| {
                        render
                            .as_any()
                            .downcast_ref::<super::effects::particles::H4ParticleRender>()
                    }) else {
                        return false;
                    };
                    let values = frame.function_values_of_object(system.object);
                    let onset =
                        cx.onsets
                            .of(system.object, system.scale_name(), values, frame.time);
                    let at = LiveFrame {
                        values,
                        bones,
                        view,
                        time: frame.time,
                        onset,
                    };
                    let draws: Vec<_> = cx
                        .particles
                        .live_emitters(index, system, at)
                        .iter()
                        .map(super::effects::particle_pass::H4EmitterDraw::packed)
                        .collect();
                    if draws.is_empty() {
                        false
                    } else {
                        let mut fx = shared.cx(&mut h4.effects, system.object);
                        super::effects::particle_pass::draw_h4_particles(&mut fx, render, &draws);
                        true
                    }
                }
            }
        };
        // What drew through its own program hands the sprite program back.
        if drew {
            let flares = cx.flares;
            unsafe {
                gl.use_program(Some(flares.program));
                gl.bind_vertex_array(Some(flares.vertex_array));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(flares.buffer));
            }
        }
        // Every sprite that reaches here was this game's own, drawn or not.
        true
    }

    #[cfg(all(test, any(target_os = "macos", windows)))]
    fn each_simulation(
        &self,
        slot: usize,
        uploads: u64,
        visit: &mut dyn FnMut(&str, &dyn std::fmt::Debug),
    ) {
        if let Some(h4) = self.slots.current(slot, uploads) {
            visit("h4_trails", &h4.trails);
        }
    }
}
