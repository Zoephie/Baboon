//! An optional glow for Halo 2 materials. Bloom passes (the `selfibloomination`
//! layer) write a mask to the frame's alpha. `rasterizer_bloom_postprocess`
//! downsamples it with its third built-in shader (`off_EBC81C[2]`), which keeps
//! `0.25 * mask` (`rasterizer_selfibloomination_scale` 0.25) and none of the
//! colour under it (`..._to_bloom_amount` 0), blurs that, and its fourth adds
//! twice the blurred mask back to every channel: a white glow. The same passes
//! bloom what is brighter than a threshold, `saturate(4 * (color - threshold))`,
//! added back at twice a brightness. A level's sky or fog may override both
//! (08b's control room: 0.3 and 0.2); a lone model takes what
//! `rasterizer_postprocess_scene` uses with no override.

use crate::app::model_preview::dx9::draw::Dx9Batches;
use eframe::glow::{self, HasContext};

use crate::app::model_preview::dx9::passes::{Dx9Layer, PASS_GLSL_VERSION};
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::gl::pass_state::{PassState, TextureUnit};
use crate::app::model_preview::gl::target::{ColorTarget, Made, Sampling, Texels};
use crate::app::model_preview::renderer::RenderCore;
use super::prt::H2Binds;

/// The blur amount `rasterizer_postprocess_scene` passes, in downsampled texels.
const BLUR_RADIUS: f32 = 3.992;
/// `rasterizer_bloom_default_threshold`.
const THRESHOLD: f32 = 0.9;
/// `sub_90C570`'s default 0.5 for both, as `rasterizer_postprocess_scene`
/// mixes them: (0.5 + 1) * 0.5 * 0.5.
const BRIGHTNESS: f32 = 0.375;
/// `rasterizer_selfibloomination_scale`, halved and doubled by the downsample.
const MASK_SCALE: f32 = 0.25;
const DOWNSAMPLE: i32 = 4;
const BLUR_PASSES: usize = 2;

const VERTEX: &str = include_str!("shaders/bloom.vert");

const FRAGMENT: &str = include_str!("shaders/bloom.frag");

pub(in crate::app::model_preview) struct H2Bloom {
    program: glow::NativeProgram,
    vertex_array: glow::NativeVertexArray,
    surfaces: Option<([ColorTarget; 2], [i32; 2])>,
    uniforms: BloomUniforms,
}

/// The bloom program's uniforms, looked up once when it links rather than
/// by name every frame.
struct BloomUniforms {
    source: Option<glow::NativeUniformLocation>,
    mode: Option<glow::NativeUniformLocation>,
    brightness: Option<glow::NativeUniformLocation>,
    scale: Option<glow::NativeUniformLocation>,
    threshold: Option<glow::NativeUniformLocation>,
    step: Option<glow::NativeUniformLocation>,
    window: Option<glow::NativeUniformLocation>,
}

impl BloomUniforms {
    unsafe fn of(gl: &glow::Context, program: glow::NativeProgram) -> Self {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        let at = |name: &str| unsafe { gl.get_uniform_location(program, name) };
        Self {
            source: at("u_source"),
            mode: at("u_mode"),
            brightness: at("u_brightness"),
            scale: at("u_scale"),
            threshold: at("u_threshold"),
            step: at("u_step"),
            window: at("u_window"),
        }
    }
}

impl H2Bloom {
    /// The bloom's program and vertex array, or why they could not be made.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(in crate::app::model_preview) unsafe fn new(
        gl: &glow::Context,
        version: &str,
    ) -> Result<Self, String> {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let (vertex, fragment) = (format!("{version}{VERTEX}"), format!("{version}{FRAGMENT}"));
            let stages = [
                (glow::VERTEX_SHADER, vertex.as_str()),
                (glow::FRAGMENT_SHADER, fragment.as_str()),
            ];
            let program = crate::app::model_preview::gl::link::link(gl, &stages, &[])
                .map_err(|error| format!("the bloom did not link: {error}"))?;
            let vertex_array = match gl.create_vertex_array() {
                Ok(vertex_array) => vertex_array,
                Err(error) => {
                    gl.delete_program(program);
                    return Err(format!("the bloom has no vertex array: {error}"));
                }
            };
            Ok(Self {
                program,
                vertex_array,
                surfaces: None,
                uniforms: BloomUniforms::of(gl, program),
            })
        }
    }

    /// Add the glow of `scene`, whose alpha holds the mask, to the framebuffer
    /// bound for it; with `held`, the glow the last frame built, at the same
    /// size (`RenderCore::held_bloom`). Leaves that framebuffer bound.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(in crate::app::model_preview) unsafe fn apply(
        &mut self,
        gl: &glow::Context,
        scene: BloomScene,
        show_backfaces: bool,
        held: bool,
        window: [f32; 4],
    ) {
        let BloomScene {
            framebuffer: scene_framebuffer,
            color: scene_color,
            size,
        } = scene;
        let small = [(size[0] / DOWNSAMPLE).max(1), (size[1] / DOWNSAMPLE).max(1)];
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            // Held, it adds what the last draw built, at that draw's size.
            let keep = held && self.surfaces.is_some();
            if !keep
                && self
                    .surfaces
                    .as_ref()
                    .is_none_or(|(_, current)| *current != small)
            {
                if let Some((old, _)) = self.surfaces.take() {
                    old.into_iter().for_each(|surface| surface.delete(gl));
                }
                let mut made = Made::current(crate::app::model_preview::gl::current::CurrentGl::assume_current(gl));
                let both =
                    [(); 2].map(|_| made.color(small, Texels::RGBA8, Sampling::LINEAR_CLAMPED));
                let [Some(first), Some(second)] = both else {
                    drop(made);
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(scene_framebuffer));
                    return;
                };
                made.keep();
                self.surfaces = Some(([first, second], small));
            }
            let Some(([first, second], _)) = &self.surfaces else {
                return;
            };
            bloom_state(self.program, self.vertex_array).apply(gl);
            let uniforms = &self.uniforms;
            gl.uniform_1_i32(uniforms.source.as_ref(), 0);
            let draw = |target: glow::NativeFramebuffer, source, mode: i32| {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
                gl.bind_texture(glow::TEXTURE_2D, Some(source));
                gl.uniform_1_i32(uniforms.mode.as_ref(), mode);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            };

            gl.uniform_1_f32(uniforms.brightness.as_ref(), BRIGHTNESS);
            if !held {
                gl.viewport(0, 0, small[0], small[1]);
                gl.uniform_1_f32(uniforms.scale.as_ref(), MASK_SCALE);
                gl.uniform_1_f32(uniforms.threshold.as_ref(), THRESHOLD);
                draw(first.framebuffer, scene_color, 0);
                // The nine taps reach four texels, as far as the game's blur.
                let reach = BLUR_RADIUS / 4.0;
                for _ in 0..BLUR_PASSES {
                    gl.uniform_2_f32(uniforms.step.as_ref(), reach / small[0] as f32, 0.0);
                    draw(second.framebuffer, first.texture, 1);
                    gl.uniform_2_f32(uniforms.step.as_ref(), 0.0, reach / small[1] as f32);
                    draw(first.framebuffer, second.texture, 1);
                }
            }

            gl.viewport(0, 0, size[0], size[1]);
            add_state().apply(gl);
            gl.uniform_4_f32_slice(uniforms.window.as_ref(), &window);
            draw(scene_framebuffer, first.texture, 2);
            after_bloom_state(show_backfaces).apply(gl);
        }
    }
}

/// The scene target the glow is built from and added back to: its
/// framebuffer, its color texture (alpha holds the mask) and its size.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct BloomScene {
    pub(in crate::app::model_preview) framebuffer: glow::NativeFramebuffer,
    pub(in crate::app::model_preview) color: glow::NativeTexture,
    pub(in crate::app::model_preview) size: [i32; 2],
}

/// What the mask and blurs draw under: the bloom program and its triangle, no
/// depth test, culling or blend, every channel written, unit 0 active.
fn bloom_state(program: glow::NativeProgram, vertex_array: glow::NativeVertexArray) -> PassState {
    PassState::new()
        .use_program(program)
        .bind_vertex_array(vertex_array)
        .disable(glow::DEPTH_TEST)
        .disable(glow::CULL_FACE)
        .disable(glow::BLEND)
        .depth_mask(false)
        .color_mask([true, true, true, true])
        .active_texture(TextureUnit(0))
}

/// How the blurred mask goes onto the scene: `sub_9206D0(19, 10)`,
/// `(20, 2)`, inverse destination colour and one, alpha kept.
fn add_state() -> PassState {
    PassState::new()
        .enable(glow::BLEND)
        .blend_equation(glow::FUNC_ADD)
        .blend_func(glow::ONE_MINUS_DST_COLOR, glow::ONE)
        .color_mask([true, true, true, false])
}

/// What the bloom switched off for its full-screen passes, back for whatever
/// draws the model after.
fn after_bloom_state(show_backfaces: bool) -> PassState {
    PassState::new()
        .disable(glow::BLEND)
        .color_mask([true, true, true, true])
        .depth_mask(true)
        .enable(glow::DEPTH_TEST)
        .culling_unless(show_backfaces)
        .bind_texture(glow::TEXTURE_2D, None)
}

/// Halo 2's bloom over `order`, after the wireframe and the sprites: the
/// bloom layer written to the frame's alpha, and the glow added from it.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn draw_h2_bloom(
    core: &mut RenderCore,
    // Made on first use and kept, a failure too: it is not retried every
    // frame, and its reason goes into the frame's notes each frame, so the
    // panel says why the frame has no bloom.
    made: &mut Option<Result<H2Bloom, String>>,
    gl: &glow::Context,
    frame: &ModelGpuFrame,
    slot: usize,
    order: &[usize],
) {
    let Some(scene) = core.scene.as_ref().map(|scene| BloomScene {
        framebuffer: scene.framebuffer,
        color: scene.color,
        size: scene.size,
    }) else {
        return;
    };
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe {
        PassState::new()
            .color_mask([false, false, false, true])
            .apply(gl);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
        PassState::new().color_mask([true; 4]).apply(gl);
        core.draw_dx9_layer(gl, Dx9Batches { frame, slot, order }, Dx9Layer::Bloom, None, &H2Binds);
        // `sub_6C18F0`: the hologram shader draws while its control is up.
        let hologram = frame
            .preview
            .h2
            .hologram_control
            .as_deref()
            .is_some_and(|name| {
                frame
                    .function_values
                    .as_ref()
                    .and_then(|values| values.get(name))
                    .is_some_and(|value| *value > 0.0)
            });
        if hologram {
            core.draw_dx9_layer(
                gl,
                Dx9Batches { frame, slot, order },
                Dx9Layer::HologramBloom,
                None,
                &H2Binds,
            );
        }
        match made.get_or_insert_with(|| H2Bloom::new(gl, PASS_GLSL_VERSION)) {
            Ok(bloom) => {
                bloom.apply(gl, scene, frame.show_backfaces, core.held_bloom, core.bloom_window);
            }
            Err(error) => core.note(error.clone()),
        }
    }
}
