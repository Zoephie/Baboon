//! Halo 3's and ODST's place in the gen3 pipeline: their self shadow, from
//! a map generated through dx9 shadow passes and applied after the opaque
//! pass; their object lights; VISR and the motion suck over the finished
//! picture; their leaves; and their bloom and composite.

use crate::app::model_preview::dx9::draw::Dx9Batches;
use eframe::glow::{self, HasContext};

use crate::app::model_preview::common::slots::{GameSlots, SlotSurfaces};
use crate::app::model_preview::common::sprites::layered_distance;
use crate::app::model_preview::dx9::binds::NoOwnBinds;
use crate::app::model_preview::dx9::passes::Dx9Layer;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::gen3::effects::screen::Gen3ScreenSettings;
use crate::app::model_preview::gen3::pipeline::PictureCopies;
use crate::app::model_preview::gen3::pipeline::gen3_lighting_constants;
use crate::app::model_preview::gl::pass_state::PassState;
use crate::app::model_preview::gen3::render::Gen3Cx;
use crate::app::model_preview::gen3::render::{Gen3Batch, Gen3Game};
use crate::app::model_preview::gen3::sprites::{Gen3Sprite, Gen3Sprites, OwnSortPlace};
use crate::app::model_preview::particles::{ParticleLight, ParticleMaps, particle_floats};
use super::bloom::H3Bloom;
use super::light_pass::draw_dynamic_lights;
use super::shadow::h3_shadow_style;
use super::slot::H3Slot;

/// Halo 3's and ODST's hooks: the pipeline's defaults, the self shadow, and
/// their bloom and composite.
#[derive(Default)]
pub(in crate::app::model_preview) struct H3Game {
    /// Each slot's bloom chain, whose surfaces follow the slot's size: one
    /// `H3Game` serves every pane of a GL context, and one chain for all of
    /// them would be rebuilt every frame by two panes of different sizes.
    blooms: SlotSurfaces<Option<H3Bloom>>,
    /// The final composite's program.
    pub(super) composite_program: Option<crate::app::model_preview::gl::program::Linked>,
    /// Each of the renderer's slots' state.
    pub(super) slots: GameSlots<H3Slot>,
    /// Whether this frame's self shadow drew its map, for the apply.
    shadowed: bool,
    /// VISR's and the motion suck's programs. VISR's mask is the slot's.
    pub(super) vision_program: Option<crate::app::model_preview::gl::program::Linked>,
    pub(super) suck_program: Option<crate::app::model_preview::gl::program::Linked>,
}

impl Gen3Game for H3Game {
    /// Each object light's gel, by the light.
    fn light_gels<'a>(
        &self,
        frame: &'a ModelGpuFrame,
    ) -> Vec<Option<&'a crate::app::model_preview::common::image::Image>> {
        frame
            .preview
            .h3
            .lights
            .iter()
            .map(|light| light.gel.as_deref())
            .collect()
    }

    /// The `shield_impact` the object's model names.
    fn shield_settings<'a>(
        &self,
        frame: &'a ModelGpuFrame,
    ) -> Option<&'a crate::app::model_preview::gen3::shaders::Gen3ShieldSettings> {
        frame.preview.h3.shield.as_deref()
    }

    /// Each object's own shield: Halo 3's and ODST's rule.
    fn object_shields<'a>(
        &self,
        frame: &'a ModelGpuFrame,
    ) -> Option<&'a [crate::app::model_preview::gen3::shaders::Gen3ObjectShield]> {
        Some(&frame.preview.h3.object_shields)
    }

    /// The leaves step on, and their maps follow the slot's geometry.
    unsafe fn advance_own_sprites(&mut self, cx: &mut Gen3Sprites<'_>) {
        let h3 = self.slots.of(cx.slot, cx.uploads);
        unsafe { h3.sync_textures(cx.gl, cx.frame) };
        h3.leaves
            .advance(&cx.frame.preview.h3.leaves, cx.frame.time, cx.frame.geometry_id);
    }

    /// The leaves, through the particle program.
    /// The leaves sort last, after the strips.
    fn own_sorted_sprites(
        &self,
        frame: &ModelGpuFrame,
        _bones: Option<&[[f32; 4]]>,
        eye_distance: &dyn Fn([f32; 3]) -> f32,
        place: OwnSortPlace,
    ) -> Vec<(f32, Gen3Sprite)> {
        if place != OwnSortPlace::Last {
            return Vec::new();
        }
        let leaves = frame.preview.h3.leaves.iter().enumerate();
        leaves
            .map(|(at, leaves)| {
                (
                    layered_distance(
                        crate::app::model_preview::common::sprites::GlobalSortLayer::Normal,
                        eye_distance(leaves.origin()),
                    ),
                    Gen3Sprite::Leaves(at),
                )
            })
            .collect()
    }

    unsafe fn draw_own_sprite(&mut self, cx: &mut Gen3Sprites<'_>, sprite: Gen3Sprite) -> bool {
        let Gen3Sprite::Leaves(index) = sprite else {
            return false;
        };
        let frame = cx.frame;
        let leaves = &frame.preview.h3.leaves[index];
        let Some(particles) = cx.particle_gl else {
            return true;
        };
        let h3 = self.slots.of(cx.slot, cx.uploads);
        let lighting = gen3_lighting_constants(frame);
        let camera = &frame.camera;
        let (no_map, depth, stops) = (cx.no_map, cx.depth_copy, cx.stops);
        // One draw per image, each type's leaves with its own sprite's map.
        for (look, shader) in leaves.looks().iter().enumerate() {
            let Some(shader) = shader else {
                continue;
            };
            let drawn = h3.leaves.vertices(index, leaves, &lighting, look);
            if drawn.is_empty() {
                continue;
            }
            let vertices = particle_floats(camera, &drawn);
            let textures = h3
                .leaf_textures
                .get(index)
                .and_then(|looks| looks.get(look))
                .copied()
                .unwrap_or_default();
            unsafe {
                particles.draw(
                    cx.gl,
                    shader,
                    &vertices,
                    ParticleMaps {
                        stages: textures,
                        no_map,
                        depth,
                    },
                    camera,
                    ParticleLight {
                        lighting: &lighting,
                        stops,
                    },
                )
            };
        }
        true
    }

    fn picture_effects(&self, frame: &ModelGpuFrame, screen: &Gen3ScreenSettings) -> bool {
        Self::draws_picture_effects(frame, screen)
    }

    /// `vision_mode_render` (ODST tag_test 0x14059BF10) zeroes its sweep
    /// state on every frame VISR is off, so the first sweep comes up from
    /// nothing again when it comes back.
    fn screen_settled(&mut self, slot: usize, uploads: u64, screen: &Gen3ScreenSettings) {
        if screen.vision() <= 0.0 {
            self.slots.of(slot, uploads).vision_off();
        }
    }

    unsafe fn before_screen_shaders(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        screen: &Gen3ScreenSettings,
        copies: &PictureCopies,
    ) {
        unsafe { self.draw_picture_suck(cx, screen, copies) }
    }

    unsafe fn after_blur(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        screen: &Gen3ScreenSettings,
        copies: &PictureCopies,
    ) {
        unsafe { self.draw_picture_vision(cx, screen, copies) }
    }

    #[cfg(all(test, any(target_os = "macos", windows)))]
    fn each_simulation(
        &self,
        slot: usize,
        uploads: u64,
        visit: &mut dyn FnMut(&str, &dyn std::fmt::Debug),
    ) {
        if let Some(h3) = self.slots.current(slot, uploads) {
            visit("h3_leaves", &h3.leaves);
            visit("h3_vision_clock", &h3.vision_clock);
        }
    }

    unsafe fn self_shadow(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        _batches: &[Gen3Batch],
        order: &[usize],
        scene: glow::NativeFramebuffer,
    ) {
        self.shadowed = cx.frame.self_shadow
            && unsafe {
                // Generated from the light, for the apply pass after the opaque one.
                cx.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(scene));
                let drawn = cx.core.draw_dx9_shadow(
                    cx.gl,
                    cx.frame,
                    cx.slot,
                    order,
                    h3_shadow_style(cx.frame, cx.state.targets.as_ref()),
                    &NoOwnBinds,
                );
                cx.core.bind_slot_vertices(cx.gl, cx.slot);
                drawn
            };
    }

    /// The self shadow's apply, through the dx9 shadow passes, if its map
    /// was drawn.
    unsafe fn after_opaque(&mut self, cx: &mut Gen3Cx<'_>, order: &[usize]) {
        if !self.shadowed {
            return;
        }
        let (gl, frame, slot) = (cx.gl, cx.frame, cx.slot);
        unsafe {
            cx.core.draw_dx9_layer(
                gl,
                Dx9Batches { frame, slot, order },
                Dx9Layer::ShadowApply,
                None,
                &NoOwnBinds,
            );
            back_to_scene_state(cx.core.slots[slot].vertex_array, frame.show_backfaces).apply(gl);
        }
    }

    unsafe fn dynamic_lights(&mut self, cx: &mut Gen3Cx<'_>, batches: &[Gen3Batch]) {
        unsafe { draw_dynamic_lights(cx, batches) }
    }

    unsafe fn bloom(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        framebuffer: glow::NativeFramebuffer,
        accumulation: glow::NativeTexture,
        size: [i32; 2],
    ) -> Option<glow::NativeTexture> {
        let mut bloom = None;
        self.blooms.swap(cx.slot, &mut bloom);
        let built = unsafe {
            let vertices = cx.state.empty_array(cx.gl);
            if bloom.is_none() {
                bloom = H3Bloom::new(cx.gl, cx.core.black_flat);
            }
            bloom
                .as_mut()
                .and_then(|bloom| bloom.build(cx.gl, vertices, framebuffer, accumulation, size))
        };
        self.blooms.swap(cx.slot, &mut bloom);
        built
    }

    unsafe fn composite(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        _framebuffer: glow::NativeFramebuffer,
        accumulation: glow::NativeTexture,
        bloom: Option<glow::NativeTexture>,
        screen: Gen3ScreenSettings,
        _size: [i32; 2],
    ) {
        unsafe { self.draw_composite(cx, accumulation, bloom, screen) }
    }
}

/// What the self shadow's apply hands the passes after it: the model's
/// vertices, the depth tested as the scene tests it, and faces culled as the
/// model shows them (`gen3_set_cull`'s rule).
fn back_to_scene_state(vertex_array: glow::NativeVertexArray, show_backfaces: bool) -> PassState {
    PassState::new()
        .bind_vertex_array(vertex_array)
        .enable(glow::DEPTH_TEST)
        .depth_func(glow::LEQUAL)
        .cull_back_unless(show_backfaces)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WP16b-28: the hand-back after the self shadow, as raw calls and
    /// `gen3_set_cull` made it, now one named `PassState`: the same calls, in
    /// the same order.
    #[test]
    fn the_self_shadow_hands_back_the_scene_state() {
        use crate::app::model_preview::gl::pass_state::StateCall::*;
        let array = glow::NativeVertexArray(std::num::NonZeroU32::new(3).unwrap());
        let start = [BindVertexArray(Some(array)), Enable(glow::DEPTH_TEST), DepthFunc(glow::LEQUAL)];
        let culled: Vec<_> = start.into_iter().chain([Enable(glow::CULL_FACE), CullFace(glow::BACK)]).collect();
        assert_eq!(back_to_scene_state(array, false).calls(), culled);
        let shown: Vec<_> = start.into_iter().chain([Disable(glow::CULL_FACE)]).collect();
        assert_eq!(back_to_scene_state(array, true).calls(), shown);
    }
}
