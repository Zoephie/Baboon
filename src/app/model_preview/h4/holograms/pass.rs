//! The hologram pass: the screen maps uploaded and the hologram drawn.

use super::super::super::gen3::render::Gen3Cx;
use super::super::super::{ModelGpuFrame, RenderCore, clip_position};
use super::super::lighting::h4_frame_values;
use super::screen::{
    H4Holograms, HologramCamera, HologramPicture, IDENTITY_CURVE, hologram_screen, hologram_sphere,
    set_alpha_blend_max,
};
use super::{
    BloomPicture, DrawnObject, Gen3Material, Gen3Pass, Gen3State, Gen3Value, H4BloomSettings, H4Draw, H4Game,
    H4HologramPost, H4ScreenMaterial, camera_view_frame, gen3_set_cull, set_value,
    upload_image_linear,
};
use crate::app::model_preview::gl::blit::blit_depth;
use crate::app::model_preview::gl::texture::{SamplerFallbacks, bind_sampler};
use eframe::glow;
use eframe::glow::HasContext as _;
use std::collections::HashMap;
use std::sync::Arc;

/// [`H4Game::hologram_window_of`]'s copy.
const WINDOW_COPY_FRAGMENT: &str = include_str!("shaders/window_copy.frag");

impl H4Game {
    /// `window` of the held hologram bloom `held`, copied into a target of
    /// `size` for the combine to read at its own places. Leaves `framebuffer`
    /// bound.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn hologram_window_of(
        &mut self,
        gl: &glow::Context,
        vertices: glow::NativeVertexArray,
        held: glow::NativeTexture,
        window: [f32; 4],
        size: [i32; 2],
        framebuffer: glow::NativeFramebuffer,
    ) -> Option<glow::NativeTexture> {
        use crate::app::model_preview::gl::target::{ColorTarget, Sampling, Texels};
        unsafe {
            if self.pane.hologram_window.as_ref().is_none_or(|(_, target)| target.size != size) {
                let program = match self.pane.hologram_window.take() {
                    Some((program, old)) => {
                        old.delete(gl);
                        program
                    }
                    None => crate::app::model_preview::gl::program::Linked::new(
                        crate::app::model_preview::gl::screen::screen_program(gl, WINDOW_COPY_FRAGMENT)?,
                    ),
                };
                // The program lives beside its target; with no target it is
                // deleted rather than dropped, so a failing allocation does
                // not leak a program every frame.
                let Some(target) =
                    ColorTarget::new(gl, size, Texels::RGBA16F, Sampling::LINEAR_CLAMPED)
                else {
                    gl.delete_program(program.program);
                    return None;
                };
                self.pane.hologram_window = Some((program, target));
            }
            let (program, target) = self.pane.hologram_window.as_ref()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.framebuffer));
            gl.viewport(0, 0, size[0], size[1]);
            gl.disable(glow::BLEND);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::SCISSOR_TEST);
            gl.use_program(Some(program.program));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(held));
            // Each looked up once for the program's life (`Linked`).
            gl.uniform_1_i32(program.location(gl, "source").as_ref(), 0);
            gl.uniform_4_f32_slice(program.location(gl, "window").as_ref(), &window);
            gl.uniform_2_f32(program.location(gl, "size").as_ref(), size[0] as f32, size[1] as f32);
            gl.bind_vertex_array(Some(vertices));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            Some(target.texture)
        }
    }

    /// `RenderHolograms`' generate pass, after the albedo (`c_player_view::render`
    /// X360 0x82A3B5F4): the holograms into their own surface, then its bloom
    /// and `final_combine_hologram`. `scene` holds the depth to test against.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn generate_holograms(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        holograms: &[crate::app::model_preview::gen3::render::Gen3Batch],
        scene: glow::NativeFramebuffer,
        size: [i32; 2],
    ) -> Option<HologramPicture> {
        let (gl, frame, slot) = (cx.gl, cx.frame, cx.slot);
        let core: &mut RenderCore = cx.core;
        let state: &mut Gen3State = cx.state;
        let (first, material) = holograms.first()?;
        let post = Arc::clone(material.h4()?.post()?);
        let owner = frame
            .preview
            .materials
            .get(first.material_index as usize)
            .map_or(0, |material| material.object);
        let (center, radius) = hologram_sphere(frame);
        let view = camera_view_frame(&frame.camera);
        let window = |point: [f32; 3]| {
            let clip = clip_position(&frame.camera, point);
            let depth: f32 = (0..3)
                .map(|axis| (point[axis] - view.eye[axis]) * view.forward[axis])
                .sum();
            (clip[3] > 1e-4 && depth > 1e-4).then(|| {
                let ndc = [clip[0] / clip[3], clip[1] / clip[3]];
                (
                    [
                        (ndc[0] * 0.5 + 0.5) * size[0] as f32,
                        (ndc[1] * 0.5 + 0.5) * size[1] as f32,
                    ],
                    depth,
                )
            })
        };
        // The lens, from how far one unit up the view at the centre's depth
        // reaches on the picture.
        let depth: f32 = (0..3)
            .map(|axis| (center[axis] - view.eye[axis]) * view.forward[axis])
            .sum();
        let ahead: [f32; 3] =
            std::array::from_fn(|axis| view.eye[axis] + view.forward[axis] * depth.max(1e-3));
        let raised: [f32; 3] = std::array::from_fn(|axis| ahead[axis] + view.up[axis]);
        let reach = |point| {
            let clip = clip_position(&frame.camera, point);
            clip[1] / clip[3].max(1e-6)
        };
        let ndc = (reach(raised) - reach(ahead)).abs().max(1e-6);
        let vertical_fov = 2.0 * (1.0 / (depth.max(1e-3) * ndc)).atan();
        let inside = (0..3).all(|axis| (view.eye[axis] - center[axis]).abs() <= radius);
        let screen = hologram_screen(
            center,
            radius,
            window,
            HologramCamera {
                right: view.right,
                up: view.up,
                inside,
                vertical_fov,
                size,
            },
        )?;
        unsafe {
            if self
                .pane
                .surfaces
                .as_ref()
                .is_none_or(|holograms| holograms.size != size)
            {
                if let Some(old) = self.pane.surfaces.take() {
                    old.delete(gl);
                }
                self.pane.surfaces = H4Holograms::new(gl, size);
            }
            let (color, framebuffer, combined_framebuffer) = {
                let holograms = self.pane.surfaces.as_ref()?;
                (
                    holograms.color,
                    holograms.framebuffer,
                    holograms.combined_framebuffer,
                )
            };
            // MCC: the scene's depth copied in (`copy_depth`), the colour
            // cleared to nothing.
            blit_depth(gl, scene, framebuffer, size);
            let [width, height] = size;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.viewport(0, 0, width, height);
            gl.color_mask(true, true, true, true);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            let [x0, y0, x1, y1] = screen.crop;
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(x0, y0, x1 - x0, y1 - y0);
            gl.bind_vertex_array(Some(core.slots[slot].vertex_array));
            // `handle_object_part`: what sorts after the bloom (layer 3)
            // waits for it.
            let post_bloom = |material: &Gen3Material| material.sort_layer == 3;
            // Pass 0, "hologram opaque": depth written, back faces culled,
            // no blending.
            gl.disable(glow::BLEND);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(true);
            gen3_set_cull(gl, frame);
            super::super::pass_hooks::h4_pass_hooks(state).submit_draw =
                Some(H4Draw::HologramOpaque);
            for (batch, material) in holograms
                .iter()
                .filter(|(_, material)| !post_bloom(material))
            {
                state.draw_pass(core, crate::app::model_preview::gen3::pipeline::FrameSlot { gl, frame, slot }, batch, material, &material.lit, None);
            }
            super::super::pass_hooks::h4_pass_hooks(state).submit_draw = None;
            // Mode 1 (`g_disableHologramOrderIndependentTransparency`, the
            // default) then draws pass 2, "hologram blend": blended holograms
            // whose own blend is not opaque, tested but not written, through
            // `alpha_blend_max`.
            gl.enable(glow::BLEND);
            set_alpha_blend_max(gl);
            gl.depth_mask(false);
            super::super::pass_hooks::h4_pass_hooks(state).submit_draw =
                Some(H4Draw::HologramBlend);
            for (batch, material) in holograms.iter().filter(|(_, material)| {
                !post_bloom(material)
                    && material.h4().is_some_and(|submit| {
                        submit.is_blended_hologram() && submit.hologram_blend().is_some()
                    })
            }) {
                state.draw_pass(core, crate::app::model_preview::gen3::pipeline::FrameSlot { gl, frame, slot }, batch, material, &material.lit, None);
            }
            super::super::pass_hooks::h4_pass_hooks(state).submit_draw = None;
            gl.blend_equation(glow::FUNC_ADD);
            gl.disable(glow::BLEND);
            gl.disable(glow::SCISSOR_TEST);
            // Its bloom, by the hologram camera fx; held, the window of the
            // bloom the whole picture's draw built.
            let vertices = state.empty_array(gl);
            let bloom = if core.held_bloom {
                let held = self.pane.held_hologram_bloom;
                let window = core.bloom_window;
                held.and_then(|held| self.hologram_window_of(gl, vertices, held, window, size, framebuffer))
            } else {
                if self.pane.hologram_bloom.is_none() {
                    self.pane.hologram_bloom =
                        super::super::bloom::H4Bloom::new(gl, core.black_flat, core.white_volume);
                }
                let settings = H4BloomSettings::hologram(screen.bloom_scale);
                let Some(hologram_bloom) = self.pane.hologram_bloom.as_mut() else {
                    // No bloom program: what the passes above changed is put
                    // back, as the end of this draw does, before giving up.
                    gl.depth_mask(true);
                    gl.enable(glow::DEPTH_TEST);
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(scene));
                    gl.bind_vertex_array(Some(core.slots[slot].vertex_array));
                    return None;
                };
                let bloom =
                    hologram_bloom.build(
                        gl,
                        vertices,
                        BloomPicture {
                            scene: framebuffer,
                            accumulation: color,
                            size,
                        },
                        None,
                        &settings,
                    );
                self.pane.held_hologram_bloom = bloom;
                bloom
            };
            // Pass 3, "hologram postbloom": layer 3 under its own baked blend,
            // tested but not written, back faces culled, unclipped; a layer-3
            // hologram whose own blend is opaque draws nothing
            // (`handle_object_part`, X360 0x83B2EB80).
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(x0, y0, x1 - x0, y1 - y0);
            gl.bind_vertex_array(Some(core.slots[slot].vertex_array));
            gl.enable(glow::DEPTH_TEST);
            gl.depth_mask(false);
            gen3_set_cull(gl, frame);
            gl.enable(glow::BLEND);
            super::super::pass_hooks::h4_pass_hooks(state).submit_draw =
                Some(H4Draw::HologramPostBloom);
            for (batch, material) in holograms.iter().filter(|(_, material)| post_bloom(material)) {
                let Some(blend) = material.h4().and_then(|submit| submit.hologram_blend()) else {
                    continue;
                };
                super::super::super::gen3::pipeline::gen3_set_blend(gl, blend);
                state.draw_pass(core, crate::app::model_preview::gen3::pipeline::FrameSlot { gl, frame, slot }, batch, material, &material.lit, None);
            }
            super::super::pass_hooks::h4_pass_hooks(state).submit_draw = None;
            gl.disable(glow::BLEND);
            gl.color_mask(true, true, true, true);
            // `postprocess_final_composite(22)` into `_surface_hologram_temp`.
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(combined_framebuffer));
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.disable(glow::DEPTH_TEST);
            gl.depth_mask(false);
            let window_constants = [
                width as f32,
                height as f32,
                1.0 / width as f32,
                1.0 / height as f32,
            ];
            let generic = vec![screen.coverage, screen.texcoords, [0.0; 4], [0.0; 4]];
            let engine = [
                (
                    "ps_player_window_constants",
                    Gen3Value::Floats(window_constants),
                ),
                (
                    "ps_material_generic_parameters",
                    Gen3Value::FloatArray(generic),
                ),
                (
                    "ps_filmic_tone_curve_params",
                    Gen3Value::FloatArray(IDENTITY_CURVE.map(|value| [value; 4]).to_vec()),
                ),
            ];
            let textures = [
                ("ps_surface_sampler_texture", Some(color)),
                ("ps_bloom_sampler_texture", bloom.or(core.black_flat)),
            ];
            let pass = ScreenPass {
                post: &post,
                material: &post.combine,
                owner,
                engine: &engine,
                targets: &textures,
            };
            self.screen_pass(core, state, gl, frame, pass, size);
            gl.disable(glow::SCISSOR_TEST);
            gl.depth_mask(true);
            gl.enable(glow::DEPTH_TEST);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(scene));
            gl.bind_vertex_array(Some(core.slots[slot].vertex_array));
            Some(HologramPicture {
                screen,
                post,
                owner,
                distance: depth,
            })
        }
    }

    /// `hologram_apply_callback` (X360 0x83AF4CF0): `hologram_composite` over
    /// the crop into the scene's light, premultiplied (blend mode 5), with no
    /// depth. Leaves the blend off, as it found it, and depth writes off for
    /// the caller's next draw to set.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn composite_holograms(
        &mut self,
        cx: &mut Gen3Cx<'_>,
        picture: &HologramPicture,
        size: [i32; 2],
    ) {
        let (gl, frame, slot) = (cx.gl, cx.frame, cx.slot);
        let core: &mut RenderCore = cx.core;
        let state: &mut Gen3State = cx.state;
        let Some(combined) = self.pane.surfaces.as_ref().map(|holograms| holograms.combined) else {
            return;
        };
        unsafe {
            use super::super::lighting::{H4_FILMIC_CURVE, h4_filmic_params};
            let view_inverse = h4_filmic_params(H4_FILMIC_CURVE, true);
            let [x0, y0, x1, y1] = picture.screen.crop;
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(x0, y0, x1 - x0, y1 - y0);
            gl.disable(glow::DEPTH_TEST);
            gl.depth_mask(false);
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.color_mask(true, true, true, true);
            let engine = [
                (
                    "ps_filmic_tone_curve_params",
                    Gen3Value::FloatArray(view_inverse.map(|value| [value; 4]).to_vec()),
                ),
                ("ps_material_blend_constant", Gen3Value::Floats([0.0; 4])),
            ];
            let textures = [("source_samplerTexture", Some(combined))];
            let post = Arc::clone(&picture.post);
            let screen = ScreenPass {
                post: &post,
                material: &post.composite,
                owner: picture.owner,
                engine: &engine,
                targets: &textures,
            };
            self.screen_pass(core, state, gl, frame, screen, size);
            gl.disable(glow::BLEND);
            gl.disable(glow::SCISSOR_TEST);
            gl.enable(glow::DEPTH_TEST);
            gl.bind_vertex_array(Some(core.slots[slot].vertex_array));
        }
    }

    /// One screen material's pass over the picture: the engine's values
    /// first, then the frame's, then the material's functions on `owner`'s
    /// values, then its bake.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn screen_pass(
        &mut self,
        core: &mut RenderCore,
        state: &mut Gen3State,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        screen: ScreenPass<'_>,
        size: [i32; 2],
    ) {
        let ScreenPass {
            post,
            material,
            owner,
            engine,
            targets,
        } = screen;
        unsafe {
            let holograms = self.pane.surfaces.as_mut().expect("the hologram surfaces");
            if !uploaded_from(holograms.uploaded.as_ref().map(|(known, _)| known), post) {
                for texture in holograms
                    .uploaded
                    .take()
                    .into_iter()
                    .flat_map(|(_, maps)| maps)
                    .flat_map(HashMap::into_values)
                {
                    gl.delete_texture(texture);
                }
                let mut maps = [HashMap::new(), HashMap::new()];
                for (map, screen) in maps.iter_mut().zip([&post.combine, &post.composite]) {
                    for texture in &screen.textures {
                        if let Some(uploaded) = upload_image_linear(
                            gl,
                            &texture.image,
                            texture.texels,
                            texture.mips.as_deref(),
                            texture.sampler,
                        ) {
                            map.insert(texture.uniform.clone(), uploaded);
                        }
                    }
                }
                holograms.uploaded = Some((post.clone(), maps));
            }
            // This material's own bitmaps, borrowed for the draw.
            let which = usize::from(std::ptr::eq(material, &post.composite));
            let uploaded = holograms.uploaded.as_ref().map(|(_, maps)| &maps[which]);
            let pass: &Arc<Gen3Pass> = &material.pass;
            state.with_program(core, gl, pass, |state, this, program| {
                gl.use_program(Some(program.program));
                let drawn = DrawnObject {
                    values: frame.function_values_of_object(owner),
                    time: frame.time,
                    owner,
                };
                let node = [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ];
                let functions = material.submit.draw_values(H4Draw::Lit, &drawn, node);
                for (name, ty) in &pass.uniforms {
                    let location = program.location(gl, name);
                    if location.is_none() {
                        continue;
                    }
                    let value = engine
                        .iter()
                        .find(|(known, _)| known == name)
                        .map(|(_, value)| value.clone())
                        .or_else(|| h4_frame_values(frame, name, size, 0.0))
                        .or_else(|| functions.get(name).cloned())
                        .or_else(|| material.values.get(name).cloned());
                    if let Some(value) = value {
                        set_value(gl, location.as_ref(), ty, &value);
                    }
                }
                let fallbacks = SamplerFallbacks {
                    flat: this.placeholder,
                    cube: this.black_cube,
                    volume: this.black_volume,
                    array: this.black_array,
                };
                for (unit, (name, kind)) in pass.textures.iter().enumerate() {
                    gl.active_texture(glow::TEXTURE0 + unit as u32);
                    let texture = targets
                        .iter()
                        .find(|(known, _)| known == name)
                        .map(|(_, texture)| *texture)
                        .unwrap_or_else(|| uploaded.and_then(|map| map.get(name).copied()));
                    bind_sampler(gl, *kind, texture, fallbacks);
                    gl.uniform_1_i32(program.location(gl, name).as_ref(), unit as i32);
                }
                gl.active_texture(glow::TEXTURE0);
                gl.bind_vertex_array(Some(state.empty_array(gl)));
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            });
        }
    }
}

/// One screen material's pass of a hologram's post: the post, which of its
/// materials (`combine` or `composite`), the object whose values its
/// functions read (`owner`), and the engine's values and targets, which go
/// before the frame's and the material's own.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct ScreenPass<'a> {
    pub(in crate::app::model_preview) post: &'a Arc<H4HologramPost>,
    pub(in crate::app::model_preview) material: &'a H4ScreenMaterial,
    pub(in crate::app::model_preview) owner: u8,
    pub(in crate::app::model_preview) engine: &'a [(&'a str, Gen3Value)],
    pub(in crate::app::model_preview) targets: &'a [(&'a str, Option<glow::NativeTexture>)],
}

/// Whether the uploaded bitmaps are `post`'s: the same post, not one equal to
/// it, since another load's can differ after an edit.
pub(super) fn uploaded_from<T>(held: Option<&Arc<T>>, post: &Arc<T>) -> bool {
    held.is_some_and(|held| Arc::ptr_eq(held, post))
}
