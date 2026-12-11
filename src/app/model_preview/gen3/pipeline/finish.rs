//! The picture finished: distortion, the suck and vision effects, and the composite.
use super::FrameSlot;

use crate::app::model_preview::{renderer::RenderCore, data::RenderModelPreviewBatch};
use super::blend::gen3_set_blend;
use super::{Gen3Cx, Gen3Game, Gen3State, screen_program};
use crate::app::model_preview::gen3;
use crate::app::model_preview::gl::blit::{blit_color, blit_depth};
use crate::app::model_preview::gl::blit::empty_vertex_array;
use crate::app::model_preview::gl::program::Linked;
use eframe::glow;
use eframe::glow::HasContext as _;

/// `apply_distortions`' program (`displacement.hlsl`'s `default_ps`): the
/// target less [`GL_DISTORTION_REST`], and the scene copy read bilinear
/// and clamped at the leaned place.
const DISTORTION_FRAGMENT: &str = include_str!("shaders/distortion.frag");

/// The distortion target at rest: `setup_targets_distortion`'s clear
/// `0x00808000` (`0x80 / 0xff` in red and green; Ares
/// `rasterizer_states.cpp`, H3 MCC 0x180671240) as its `R16G16_FLOAT`
/// surface holds it, the nearest half float, `257 / 512` (exact in a half,
/// so no driver's rounding of the clear can move it). The displacements add
/// to it in the target's own precision, so a small push rounds as the game's
/// does (steps of `2^-11` of the frame); the apply subtracts it, so an
/// untouched pixel is exactly zero and is clipped. Before F7-DIST the
/// target was cleared to 0, which kept a precision the game's does not
/// have. `next::effects::distortion::DISTORTION_REST` is the same value.
pub(in crate::app::model_preview) const GL_DISTORTION_REST: f32 = 257.0 / 512.0;

#[cfg(test)]
thread_local! {
    /// Whether this thread's frames leave out `apply_distortions`: the
    /// distortion gate's GL picture without the distortion, the base its
    /// misses are split against (F7-DIST). The distortion systems draw
    /// nothing else, so the picture is the frame without them.
    pub(in crate::app::model_preview) static SKIP_DISTORTION_APPLY: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

/// `c_screen_postprocess::blur_display`, for how much of it covers the frame.
const BLUR_FRAGMENT: &str = include_str!("shaders/blur.frag");

/// What a game's screen blur (`render_postprocess_blur`) blurs and blends:
/// the light its picture holds, or the encoded values its `display` holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum Gen3BlurSpace {
    /// ODST's: its `display` has sRGB views, so the blur's
    /// `downsample_4x4_block` reads light and its blend onto `display`
    /// mixes light.
    Light,
    /// Reach's: its `display` is the swap chain's `R8G8B8A8_UNORM`, which
    /// holds the encoded picture, and the blur reads, blurs and blends those
    /// values as they are.
    Encoded,
}

#[cfg(test)]
thread_local! {
    /// The blur space this thread's frames use in place of the game's, for
    /// the harness's before-and-after shot (`frame_cost_blur_space`).
    pub(in crate::app::model_preview) static BLUR_SPACE: std::cell::Cell<Option<Gen3BlurSpace>> =
        const { std::cell::Cell::new(None) };
}

/// `game`'s blur space, or the one the harness set in its place.
fn blur_space(game: &dyn Gen3Game) -> Gen3BlurSpace {
    #[cfg(test)]
    if let Some(space) = BLUR_SPACE.with(std::cell::Cell::get) {
        return space;
    }
    game.blur_space()
}

/// The blurred copy of `picture` (`behind`, just copied from the picture)
/// over the bound picture framebuffer: spread by axis and covering by
/// `blur`'s two, in `space`. The encoded space blends with
/// `FRAMEBUFFER_SRGB` off, so the picture's stored values are mixed as they
/// are; it is left on after, as the light space needs it.
///
/// # Safety
///
/// The context must be current on this thread, and the GL names used made in it.
unsafe fn draw_blur(
    gl: &glow::Context,
    linked: &Linked,
    picture: glow::NativeTexture,
    (spread, cover): ([f32; 2], f32),
    space: Gen3BlurSpace,
    array: glow::NativeVertexArray,
) {
    let encoded = space == Gen3BlurSpace::Encoded;
    unsafe {
        let picture_at = linked.location(gl, "picture");
        let spread_at = linked.location(gl, "spread");
        let cover_at = linked.location(gl, "cover");
        let encoded_at = linked.location(gl, "encoded");
        gl.use_program(Some(linked.program));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(picture));
        gl.uniform_1_i32(picture_at.as_ref(), 0);
        gl.uniform_2_f32_slice(spread_at.as_ref(), &spread);
        gl.uniform_1_f32(cover_at.as_ref(), cover);
        gl.uniform_1_i32(encoded_at.as_ref(), i32::from(encoded));
        if encoded {
            gl.disable(glow::FRAMEBUFFER_SRGB);
        }
        gl.enable(glow::BLEND);
        gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
        gl.bind_vertex_array(Some(array));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.enable(glow::FRAMEBUFFER_SRGB);
    }
}

/// The preview lens' half angle, in `PERSPECTIVE_FOV_Y`'s terms.
pub(in crate::app::model_preview) const HALF_LENS: f32 = 30.0 * std::f32::consts::PI / 180.0;

/// The finished picture's targets, and the copies a step over it reads.
pub(in crate::app::model_preview) struct PictureCopies {
    pub(in crate::app::model_preview) size: [i32; 2],
    pub(in crate::app::model_preview) picture_framebuffer: glow::NativeFramebuffer,
    /// What `screen_copy` copies the picture into.
    pub(in crate::app::model_preview) behind: glow::NativeTexture,
    behind_framebuffer: glow::NativeFramebuffer,
    accumulation_framebuffer: glow::NativeFramebuffer,
    /// What `copy_depth` copies the scene's depth into.
    pub(in crate::app::model_preview) depth_copy: glow::NativeTexture,
    depth_copy_framebuffer: glow::NativeFramebuffer,
    /// Whether `copy_depth` has copied it this frame: nothing drawn over the
    /// finished picture writes depth, so once is enough for every reader.
    depth_copied: std::cell::Cell<bool>,
}

impl PictureCopies {
    /// The picture into `behind`. A shader reads the picture through
    /// texcoords that run top down, so it is turned over unless `upright`.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn screen_copy(
        &self,
        gl: &glow::Context,
        upright: bool,
    ) {
        let size = self.size;
        unsafe {
            gl.disable(glow::FRAMEBUFFER_SRGB);
            blit_color(gl, self.picture_framebuffer, self.behind_framebuffer, size, !upright);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.picture_framebuffer));
            gl.enable(glow::FRAMEBUFFER_SRGB);
        }
    }

    /// The scene's depth and stencil into `depth_copy`.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn copy_depth(&self, gl: &glow::Context) {
        unsafe {
            if !self.depth_copied.replace(true) {
                blit_depth(
                    gl,
                    self.accumulation_framebuffer,
                    self.depth_copy_framebuffer,
                    self.size,
                );
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.picture_framebuffer));
        }
    }
}

impl Gen3State {
    /// `apply_distortions`: each pixel the distortions leaned reads the scene
    /// from where they leaned it.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(super) unsafe fn apply_distortions(
        &mut self,
        gl: &glow::Context,
        accumulation_target: glow::NativeFramebuffer,
        size: [i32; 2],
    ) {
        #[cfg(test)]
        if SKIP_DISTORTION_APPLY.with(std::cell::Cell::get) {
            return;
        }
        unsafe {
            let linked = self
                .distortion_program
                .get_or_insert_with(|| screen_program(gl, DISTORTION_FRAGMENT).map(Linked::new));
            let (Some(linked), Some(targets)) = (linked.as_ref(), self.targets.as_ref())
            else {
                return;
            };
            let program = linked.program;
            let scene = linked.location(gl, "scene");
            let displacement = linked.location(gl, "displacement");
            blit_color(gl, accumulation_target, targets.scene_copy_framebuffer, size, false);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(accumulation_target));
            gl.use_program(Some(program));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(targets.scene_copy));
            gl.uniform_1_i32(scene.as_ref(), 0);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(targets.distortion));
            gl.uniform_1_i32(displacement.as_ref(), 1);
            gl.active_texture(glow::TEXTURE0);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::BLEND);
            gl.bind_vertex_array(Some(self.empty_array(gl)));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.enable(glow::DEPTH_TEST);
        }
    }

    /// `c_player_view`'s last steps: `render_screen_shaders`, then the blur, on
    /// a surface that holds light rather than the encoded frame, as the game's
    /// sRGB one does.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(super) unsafe fn finish_picture(
        &mut self,
        core: &mut RenderCore,
        game: &mut dyn Gen3Game,
        at: FrameSlot<'_>,
        framebuffer: glow::NativeFramebuffer,
        size: [i32; 2],
        (screen, shaders): (&gen3::effects::screen::Gen3ScreenSettings, &[gen3::effects::screen::Gen3ScreenShader]),
    ) {
        let FrameSlot { gl, frame, slot } = at;
        game.screen_settled(slot, core.slot_uploads(slot), screen);
        let blur = screen.blur();
        if !shaders
            .iter()
            .any(gen3::effects::screen::Gen3ScreenShader::at_frame_end)
            && blur.is_none()
            && !game.picture_effects(frame, screen)
        {
            return;
        }
        let Some(targets) = self.targets.as_ref() else {
            return;
        };
        let (behind, picture_framebuffer, behind_framebuffer) = (
            targets.behind,
            targets.picture_framebuffer,
            targets.behind_framebuffer,
        );
        let (accumulation_framebuffer, depth_copy, depth_copy_framebuffer) = (
            targets.accumulation_framebuffer,
            targets.depth_copy,
            targets.depth_copy_framebuffer,
        );
        unsafe {
            // Raw bytes across, so what was encoded reads back as light.
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(framebuffer));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(picture_framebuffer));
            gl.disable(glow::FRAMEBUFFER_SRGB);
            gl.blit_framebuffer(
                0,
                0,
                size[0],
                size[1],
                0,
                0,
                size[0],
                size[1],
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(picture_framebuffer));
            gl.enable(glow::FRAMEBUFFER_SRGB);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.depth_mask(false);
            gl.color_mask(true, true, true, false);
            gl.bind_vertex_array(Some(self.empty_array(gl)));
            let copies = PictureCopies {
                size,
                picture_framebuffer,
                behind,
                behind_framebuffer,
                accumulation_framebuffer,
                depth_copy,
                depth_copy_framebuffer,
                depth_copied: std::cell::Cell::new(false),
            };
            game.before_screen_shaders(
                &mut Gen3Cx {
                    gl,
                    frame,
                    core,
                    slot,
                    state: self,
                },
                screen,
                &copies,
            );
            for shader in shaders.iter().filter(|shader| shader.at_frame_end()) {
                // Recorded as the material was added (WP16a-36), not looked
                // up by path each frame.
                let textures = frame.textures.as_ref();
                let material = shader.material.and_then(|at| {
                    textures?
                        .get(at)?
                        .gen3
                        .as_ref()
                        .map(|material| (at, material))
                });
                let Some((at, material)) = material else {
                    continue;
                };
                // A batch names its material in 16 bits; one past that has none.
                let Ok(material_index) = u16::try_from(at) else {
                    continue;
                };
                copies.screen_copy(gl, false);
                gen3_set_blend(gl, material.blend);
                self.screen_alpha = Some(shader.alpha);
                let batch = RenderModelPreviewBatch {
                    material_index,
                    ..Default::default()
                };
                self.draw_pass(core, FrameSlot { gl, frame, slot }, &batch, material, &material.lit, None);
                self.screen_alpha = None;
                // `gen3_set_blend` writes alpha for a blend that adds no
                // light; masked again, so what follows leaves the picture's
                // coverage of the background as it was.
                gl.color_mask(true, true, true, false);
            }
            if let Some(blur) = blur {
                let space = blur_space(&*game);
                let array = self.empty_array(gl);
                let linked = self
                    .blur_program
                    .get_or_insert_with(|| screen_program(gl, BLUR_FRAGMENT).map(Linked::new));
                if let Some(linked) = linked.as_ref() {
                    copies.screen_copy(gl, true);
                    draw_blur(gl, linked, behind, blur, space, array);
                }
            }
            gl.disable(glow::FRAMEBUFFER_SRGB);
            game.after_blur(
                &mut Gen3Cx {
                    gl,
                    frame,
                    core,
                    slot,
                    state: self,
                },
                screen,
                &copies,
            );
            gl.color_mask(true, true, true, true);
            blit_color(gl, picture_framebuffer, framebuffer, size, false);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.enable(glow::DEPTH_TEST);
        }
    }

    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn empty_array(
        &mut self,
        gl: &glow::Context,
    ) -> glow::NativeVertexArray {
        unsafe { empty_vertex_array(gl, &mut self.empty_vertex_array) }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod gl_tests {
    use super::{BLUR_FRAGMENT, Gen3BlurSpace, draw_blur, screen_program};
    use crate::app::model_preview::gl::program::Linked;
    use crate::app::model_preview::harness::gl::headless_gl;
    use eframe::glow::{self, HasContext as _};

    const WIDTH: i32 = 32;
    const HEIGHT: i32 = 4;
    /// The column read back, whose kernel stays inside the picture.
    const COLUMN: i32 = 16;

    /// A picture of columns alternating between the stored values 0 and
    /// 255, white at even columns, as `SRGB8_ALPHA8` like the preview's.
    fn stripes() -> Vec<u8> {
        (0..WIDTH * HEIGHT)
            .flat_map(|at| {
                let value = if (at % WIDTH) % 2 == 0 { 255 } else { 0 };
                [value, value, value, 255]
            })
            .collect()
    }

    /// The stored red value at [`COLUMN`] of the stripes blurred over
    /// themselves with spread 0.5 (a sample a texel apart) and `cover`, in
    /// `space`, as `finish_picture` draws it.
    fn blurred(gl: &glow::Context, space: Gen3BlurSpace, cover: f32) -> u8 {
        let texels = stripes();
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let texture = || {
                let texture = gl.create_texture().expect("a texture");
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                for parameter in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, glow::NEAREST as i32);
                }
                for parameter in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, glow::CLAMP_TO_EDGE as i32);
                }
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::SRGB8_ALPHA8 as i32,
                    WIDTH,
                    HEIGHT,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&texels)),
                );
                texture
            };
            let (picture, behind) = (texture(), texture());
            let framebuffer = gl.create_framebuffer().expect("a framebuffer");
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(picture), 0);
            gl.viewport(0, 0, WIDTH, HEIGHT);
            gl.disable(glow::DEPTH_TEST);
            gl.enable(glow::FRAMEBUFFER_SRGB);
            let program = screen_program(gl, BLUR_FRAGMENT).expect("the blur builds");
            let linked = Linked::new(program);
            let array = gl.create_vertex_array().expect("a vertex array");
            draw_blur(gl, &linked, behind, ([0.5, 0.5], cover), space, array);
            gl.disable(glow::FRAMEBUFFER_SRGB);
            let mut pixel = [0u8; 4];
            gl.read_pixels(
                COLUMN,
                HEIGHT / 2,
                1,
                1,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut pixel)),
            );
            gl.delete_vertex_array(array);
            gl.delete_program(program);
            gl.delete_framebuffer(framebuffer);
            gl.delete_texture(picture);
            gl.delete_texture(behind);
            pixel[0]
        }
    }

    /// The share of the blur's kernel that falls on white at [`COLUMN`]:
    /// with spread 0.5 its samples sit a texel apart, so this is the
    /// blurred value of stripes of 0 and 1.
    fn white_share() -> f32 {
        let weight = |x: i32, y: i32| (-0.5 * ((x * x + y * y) as f32 / 16.0)).exp();
        let (mut white, mut total) = (0.0, 0.0);
        for y in -8..=8 {
            for x in -8..=8 {
                total += weight(x, y);
                if (COLUMN + x) % 2 == 0 {
                    white += weight(x, y);
                }
            }
        }
        white / total
    }

    fn encode(light: f32) -> f32 {
        if light <= 0.003_130_8 { light * 12.92 } else { 1.055 * light.powf(1.0 / 2.4) - 0.055 }
    }

    fn byte(value: f32) -> u8 {
        (value * 255.0).round() as u8
    }

    /// Reach blurs and blends the encoded picture, ODST the light it holds
    /// (`Gen3BlurSpace`'s evidence). Over stripes of stored 0 and 255 the
    /// encoded blur is the kernel's share of white, near 128, where light's
    /// blur is that share of light encoded, near 188; and half covering a
    /// white column mixes stored values in one and light in the other. The
    /// old linear blur gave Reach the light answers, which this rejects.
    #[test]
    fn the_blur_works_on_the_encoded_picture_for_reach_and_on_light_for_odst() {
        let gl = headless_gl();
        let share = white_share();
        assert!((share - 0.5).abs() < 0.05, "the stripes blur to about half: {share}");
        let near = |got: u8, want: u8, what: &str| {
            assert!(got.abs_diff(want) <= 2, "{what}: stored {got}, want {want}");
        };
        let encoded = blurred(&gl, Gen3BlurSpace::Encoded, 1.0);
        let light = blurred(&gl, Gen3BlurSpace::Light, 1.0);
        near(encoded, byte(share), "the encoded blur, whole");
        near(light, byte(encode(share)), "the light blur, whole");
        assert!(light.abs_diff(encoded) > 40, "the two disagree: {encoded} against {light}");
        // COLUMN is white, stored 255: half covered by the blur.
        let encoded = blurred(&gl, Gen3BlurSpace::Encoded, 0.5);
        let light = blurred(&gl, Gen3BlurSpace::Light, 0.5);
        near(encoded, byte(0.5 + 0.5 * share), "the encoded blend");
        near(light, byte(encode(0.5 + 0.5 * share)), "the light blend");
        assert!(light.abs_diff(encoded) > 20, "the two blends disagree: {encoded} against {light}");
    }
}

/// `apply_distortions`' program on live GL (F7-DIST).
#[cfg(all(test, target_os = "macos"))]
mod distortion_gl_tests {
    use super::{DISTORTION_FRAGMENT, GL_DISTORTION_REST, screen_program};
    use crate::app::model_preview::gl::program::Linked;
    use crate::app::model_preview::harness::gl::headless_gl;
    use eframe::glow::{self, HasContext as _};

    const WIDTH: i32 = 16;
    const HEIGHT: i32 = 2;
    /// What the output holds before the apply, which a clipped pixel keeps.
    const UNTOUCHED: f32 = 0.9;
    /// A half float's step in 0.5..1, where the rest lies: pushes in whole
    /// steps are exact in the `RG16F` field.
    const STEP: f32 = 1.0 / 2048.0;

    fn bytes(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|value| value.to_le_bytes()).collect()
    }

    /// The red of row 0 after the apply over a ramp (texel `x` holds
    /// `x / WIDTH`) with each `(column, push)` added to the rest in every
    /// row. The copy is given the scene copy's own sampler state, nearest
    /// and repeating, which the program must not depend on.
    fn applied(pushes: &[(i32, [f32; 2])]) -> Vec<f32> {
        let gl = headless_gl();
        let texels = (WIDTH * HEIGHT) as usize;
        let scene: Vec<f32> = (0..texels).flat_map(|at| [(at as i32 % WIDTH) as f32 / WIDTH as f32, 0.0, 0.0, 1.0]).collect();
        let blank = vec![0.0f32; texels * 4];
        let mut field = vec![GL_DISTORTION_REST; texels * 2];
        for &(column, [x, y]) in pushes {
            for row in 0..HEIGHT {
                let at = ((row * WIDTH + column) * 2) as usize;
                field[at] += x;
                field[at + 1] += y;
            }
        }
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let texture = |internal: u32, format: u32, data: &[f32]| {
                let texture = gl.create_texture().expect("a texture");
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                for parameter in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, glow::NEAREST as i32);
                }
                for parameter in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, glow::REPEAT as i32);
                }
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    internal as i32,
                    WIDTH,
                    HEIGHT,
                    0,
                    format,
                    glow::FLOAT,
                    glow::PixelUnpackData::Slice(Some(&bytes(data))),
                );
                texture
            };
            let copy = texture(glow::RGBA16F, glow::RGBA, &scene[..]);
            let displacement = texture(glow::RG16F, glow::RG, &field[..]);
            let output = texture(glow::RGBA16F, glow::RGBA, &blank[..]);
            let framebuffer = gl.create_framebuffer().expect("a framebuffer");
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(output), 0);
            gl.viewport(0, 0, WIDTH, HEIGHT);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::BLEND);
            gl.color_mask(true, true, true, true);
            gl.clear_color(UNTOUCHED, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            let program = screen_program(&gl, DISTORTION_FRAGMENT).expect("the apply builds");
            let linked = Linked::new(program);
            gl.use_program(Some(program));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(copy));
            gl.uniform_1_i32(linked.location(&gl, "scene").as_ref(), 0);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(displacement));
            gl.uniform_1_i32(linked.location(&gl, "displacement").as_ref(), 1);
            gl.active_texture(glow::TEXTURE0);
            let array = gl.create_vertex_array().expect("a vertex array");
            gl.bind_vertex_array(Some(array));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            let mut read = vec![0u8; (WIDTH * 4 * 4) as usize];
            gl.read_pixels(0, 0, WIDTH, 1, glow::RGBA, glow::FLOAT, glow::PixelPackData::Slice(Some(&mut read)));
            gl.bind_vertex_array(None);
            gl.delete_vertex_array(array);
            gl.delete_program(program);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.delete_framebuffer(framebuffer);
            for texture in [copy, displacement, output] {
                gl.delete_texture(texture);
            }
            read.as_chunks::<4>().0.iter().map(|value| f32::from_le_bytes(*value)).step_by(4).collect()
        }
    }

    /// The apply reads the copy bilinear at the leaned place (0.3125 of a
    /// texel each way: between two texels, where the old nearest read gave
    /// the texel itself, 0.5 at column 8), clamped at the edge (a whole
    /// texel past the last column reads the last, where the copy's repeat
    /// would wrap to column 0), less the rest (a field at rest is clipped:
    /// the pixel keeps what it held, the control).
    #[test]
    fn the_apply_reads_bilinear_and_clamped_less_the_rest() {
        let red = applied(&[(8, [40.0 * STEP, 0.0]), (6, [-40.0 * STEP, 0.0]), (15, [128.0 * STEP, 0.0])]);
        let near = |got: f32, want: f32, what: &str| assert!((got - want).abs() < 1e-3, "{what}: {got}, want {want}");
        near(red[8], 8.3125 / 16.0, "pushed right 0.3125 texel");
        near(red[6], 5.6875 / 16.0, "pushed left 0.3125 texel");
        near(red[15], 15.0 / 16.0, "pushed a texel past the edge, clamped");
        near(red[4], UNTOUCHED, "at rest: clipped");
        near(red[0], UNTOUCHED, "at rest at the edge: clipped");
        assert!((red[8] - 0.5).abs() > 0.01, "not the nearest texel");
    }
}
