//! Halo 4's lens flares on the lit frame (`lens_flares_render`, X360
//! 0x82A708D0, MCC 0x1408D1030): after the transparents, before the bloom,
//! each flare's occlusion patch counted against the depth, then its
//! reflections added through explicit shader 46.

use crate::app::model_preview::gen3::state::Gen3State;
use crate::app::model_preview::h4::render::{FlareGeometry, H4Game};
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};
use crate::app::model_preview::common::lazy::Tried;
use eframe::glow::{self, HasContext};

use crate::app::model_preview::gen3::shaders::Gen3Value;

use crate::app::model_preview::common::camera::{ModelGpuCamera, clip_position};
use crate::app::model_preview::common::sprite_gl::link_sprite_gl;
use crate::app::model_preview::common::view::camera_view_frame;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::gl::buffer::slice_bytes;
use crate::app::model_preview::renderer::RenderCore;
use crate::app::model_preview::h4::flares::{H4FlareDraw, H4FlareView};
use crate::app::model_preview::common::image::Sampler;

/// The camera as the flares read it: a point's normalized device position,
/// and the projection's scale there that `LensFlareProjectBillboard` hands
/// the shader, so a size over the point's depth times it is the size on
/// screen.
fn project(
    camera: &ModelGpuCamera,
    eye: [f32; 3],
    forward: [f32; 3],
    point: [f32; 3],
) -> Option<([f32; 2], [f32; 2])> {
    let clip = clip_position(camera, point);
    let depth: f32 = (0..3)
        .map(|axis| (point[axis] - eye[axis]) * forward[axis])
        .sum();
    if clip[3] <= 1e-6 || depth <= 1e-6 {
        return None;
    }
    let focal = [0, 1].map(|axis| camera.scale * camera.clip_scale[axis] * depth / clip[3]);
    Some(([clip[0] / clip[3], clip[1] / clip[3]], focal))
}

/// Each distinct flare's images, uploaded once however many markers it is
/// on, and which of those each flare instance draws; after Halo 3's and
/// Reach's in the slot's.
///
/// # Safety
///
/// The context must be current on this thread, and the GL names used made in it.
pub(in crate::app::model_preview) unsafe fn h4_flare_images(
    gl: &glow::Context,
    frame: &ModelGpuFrame,
) -> (Vec<Vec<Option<glow::NativeTexture>>>, Vec<usize>) {
    // `rasterizer_draw_screen_facing_lens_flare`: clamped, bilinear.
    let sampler = Sampler {
        address: [BitmapAddressMode::Clamp; 2],
        filter: BitmapFilterMode::Bilinear,
    };
    crate::app::model_preview::gl::upload::upload_distinct(
        &frame.preview.h4.flares,
        |at| std::sync::Arc::as_ptr(&at.flare) as usize,
        |at| {
            at.flare
                .images
                .iter()
                .map(|(image, texels, mips)| unsafe {
                    crate::app::model_preview::gl::texture::upload_image_linear(
                        gl,
                        image,
                        *texels,
                        mips.as_deref(),
                        Some(sampler),
                    )
                })
                .collect()
        },
    )
}

impl H4Game {
    /// `lens_flares_submit_occlusions` and `lens_flares_render` for the
    /// object's flares, into the bound light target, which holds the
    /// object's depth. Each patch's count is read a frame or more late, as
    /// the game reads it (`gl::occlusion`); the viewport paints again while a
    /// result is owed.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn draw_flares(
        &mut self,
        core: &mut RenderCore,
        state: &mut Gen3State,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        slot: usize,
    ) {
        let Some(pass) = frame.preview.h4.flare_pass.clone() else {
            return;
        };
        if frame.preview.h4.flares.is_empty() {
            return;
        }
        unsafe {
            let program = core.program;
            core.sprite_gl.get_or_try(|| link_sprite_gl(gl, program));
            let Some(flares) = core.sprite_gl.take_made() else {
                return;
            };
            let camera = &frame.camera;
            let view = camera_view_frame(camera);
            let viewport = state
                .targets
                .as_ref()
                .map_or([1, 1], |targets| targets.size)
                .map(|side| side as f32);
            let projector = |point: [f32; 3]| project(camera, view.eye, view.forward, point);
            let flare_view = H4FlareView {
                eye: view.eye,
                forward: view.forward,
                right: view.right,
                up: view.up,
                viewport,
                project: &projector,
            };
            let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
            let shown = |index: usize| {
                frame.shown.is(
                    crate::app::model_preview::common::features::paths::H4_FLARES,
                    index,
                )
            };
            // The patches: depth tested, nothing written.
            gl.use_program(Some(flares.program));
            gl.bind_vertex_array(Some(flares.vertex_array));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(flares.buffer));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, core.placeholder);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(false);
            gl.disable(glow::CULL_FACE);
            gl.color_mask(false, false, false, false);
            let mut drawn: Vec<(usize, Vec<H4FlareDraw>)> = Vec::new();
            let occlusion = &mut core.slots[slot].flare_occlusion;
            let mut backend = crate::app::model_preview::gl::occlusion::GlQueries::new(gl);
            occlusion.begin_frame(&mut backend);
            for (index, at) in frame.preview.h4.flares.iter().enumerate() {
                if !shown(index) {
                    continue;
                }
                let values = frame.function_values_of_object(at.object);
                let colors = frame.change_colors_of_object(at.object);
                let passed = at
                    .occlusion_patch(values, &colors, bones, &flare_view, frame.time)
                    .map(|patch| {
                        let [a, b, c, d] = patch.corners.map(|corner| {
                            let [x, y, z, w] = clip_position(camera, corner);
                            [x, y, z, w, 0.0, 0.0]
                        });
                        let strip = [a, d, b, c];
                        // The last count that came back, 0 before the first.
                        let samples = occlusion
                            .sample(&mut backend, index, 1, |queries| {
                                gl.buffer_data_u8_slice(
                                    glow::ARRAY_BUFFER,
                                    slice_bytes(&strip),
                                    glow::STREAM_DRAW,
                                );
                                gl.begin_query(glow::SAMPLES_PASSED, queries[0]);
                                gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                                gl.end_query(glow::SAMPLES_PASSED);
                            })
                            .map_or(0, |counts| counts[0]);
                        (samples as f32, patch.expected)
                    });
                let visibility = at.visibility(passed);
                let draws = at.draws(values, &colors, bones, &flare_view, frame.time, visibility);
                if !draws.is_empty() {
                    drawn.push((index, draws));
                }
            }
            core.sprite_gl = Tried::Made(flares);
            gl.color_mask(true, true, true, false);
            gl.disable(glow::DEPTH_TEST);
            // Whether or not any flare draws, or its program links, the
            // patches' program and vertex array are put back below.
            let _ = (!drawn.is_empty()).then(|| state.with_program(core, gl, &pass, |state, this, program| {
                // `draw_textured_screen_quad`'s corners and texture coordinates.
                if self.flare_geometry.is_none() {
                    let (Ok(vertex_array), Ok(buffer)) =
                        (gl.create_vertex_array(), gl.create_buffer())
                    else {
                        return;
                    };
                    self.flare_geometry = Some(FlareGeometry {
                        vertex_array,
                        buffer,
                        laid_out_for: None,
                    });
                }
                let Some(geometry) = self.flare_geometry.as_mut() else {
                    return;
                };
                let buffer = geometry.buffer;
                gl.bind_vertex_array(Some(geometry.vertex_array));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
                // The attributes are the vertex array's own: laid out once
                // for each pass and program, not every frame.
                let laid_out = geometry.laid_out_for.as_ref().is_some_and(|(known, linked)| {
                    std::sync::Arc::ptr_eq(known, &pass) && *linked == program.program
                });
                if !laid_out {
                    for (attribute, offset) in [("a_POSITION0", 0), ("a_TEXCOORD0", 8)] {
                        if let Some(location) = gl.get_attrib_location(program.program, attribute) {
                            gl.enable_vertex_attrib_array(location);
                            gl.vertex_attrib_pointer_f32(location, 2, glow::FLOAT, false, 16, offset);
                        }
                    }
                    geometry.laid_out_for = Some((std::sync::Arc::clone(&pass), program.program));
                }
                gl.use_program(Some(program.program));
                // `set_alpha_blend_mode(1)`: added.
                gl.enable(glow::BLEND);
                gl.blend_equation(glow::FUNC_ADD);
                gl.blend_func(glow::ONE, glow::ONE);
                let size = state
                    .targets
                    .as_ref()
                    .map_or([1, 1], |targets| targets.size);
                let first = frame.preview.gen3.flares.len();
                for (index, draws) in drawn {
                    let images = this.slots[slot].flare_images(first + index);
                    for draw in draws {
                        let Some(texture) = images
                            .and_then(|images| images.get(draw.image))
                            .copied()
                            .flatten()
                        else {
                            continue;
                        };
                        let [flip_u, flip_v] = draw.flip.map(f32::from);
                        let corner = |x: f32, y: f32| {
                            let u = (x + 1.0) * 0.5;
                            let v = (1.0 - y) * 0.5;
                            [x, y, (u - flip_u).abs(), (v - flip_v).abs()]
                        };
                        let quad = [
                            corner(-1.0, -1.0),
                            corner(1.0, -1.0),
                            corner(-1.0, 1.0),
                            corner(1.0, 1.0),
                        ];
                        gl.buffer_data_u8_slice(
                            glow::ARRAY_BUFFER,
                            slice_bytes(&quad),
                            glow::STREAM_DRAW,
                        );
                        for (name, ty) in &pass.uniforms {
                            let location = program.location(gl, name);
                            if location.is_none() {
                                continue;
                            }
                            let floats = |value: [f32; 4]| Some(Gen3Value::Floats(value));
                            let value = match name.as_str() {
                                "centerRotation" => floats(draw.center_rotation),
                                "flareScale" => floats(draw.scale),
                                "flareOrigin_offsetBounds" => floats(draw.origin_bounds),
                                "transformedAxes" => floats(draw.axes),
                                "mirrorReflectionAcrossFlare" => Some(Gen3Value::Integer(0)),
                                "modulationFactor" => floats(draw.modulation),
                                "tintColor" => floats(draw.tint),
                                // `c_surface::get_alpha_multiplier`: 1 here.
                                "ps_scale" => floats([1.0; 4]),
                                other => {
                                    crate::app::model_preview::h4::lighting::h4_frame_values(frame, other, size, 0.0)
                                }
                            };
                            if let Some(value) = value {
                                crate::app::model_preview::gen3::pipeline::set_value(
                                    gl,
                                    location.as_ref(),
                                    ty,
                                    &value,
                                );
                            }
                        }
                        for (unit, (name, _)) in pass.textures.iter().enumerate() {
                            gl.active_texture(glow::TEXTURE0 + unit as u32);
                            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                            gl.uniform_1_i32(program.location(gl, name).as_ref(), unit as i32);
                        }
                        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                        // `mirror across flare`: again, reflected through it.
                        if draw.mirror {
                            let location = program.location(gl, "mirrorReflectionAcrossFlare");
                            gl.uniform_1_i32(location.as_ref(), 1);
                            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                        }
                    }
                }
            }));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_vertex_array(Some(core.slots[slot].vertex_array));
            gl.use_program(Some(core.program));
        }
    }
}
