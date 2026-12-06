//! A chain of full-screen passes through one program: what every gen3 bloom
//! does around its own passes.

use eframe::glow::{self, HasContext};

use super::pass_state::{PassState, TextureUnit};
use super::program::Linked;
use super::scope::PostScope;
use super::screen::screen_program;
use super::target::{ColorTarget, FailedAt, Made, Sampling, Texels};

/// The program a chain draws every pass with, its uniforms looked up once,
/// and what a pass that adds nothing leaves bound (the program samples
/// `added` regardless).
pub(in crate::app::model_preview) struct ScreenChain {
    pub(in crate::app::model_preview) program: Linked,
    pub(in crate::app::model_preview) nothing: Option<glow::NativeTexture>,
}

/// A chain under way: the state it found, and the frame it reads.
pub(in crate::app::model_preview) struct ChainRun {
    scope: PostScope,
    input: glow::NativeTexture,
}

/// A bloom's surfaces, every one RGBA16F and filtered at its edge-clamped
/// texels, made in the order of `sizes` and deleted in that order, and the
/// frame they were sized for.
pub(in crate::app::model_preview) struct SurfaceSet<const N: usize> {
    pub(in crate::app::model_preview) targets: [ColorTarget; N],
    pub(in crate::app::model_preview) frame: [i32; 2],
}

impl<const N: usize> SurfaceSet<N> {
    /// The surfaces for `frame`, of `sizes`, or none (and nothing left made)
    /// when one cannot be made.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread.
    pub(in crate::app::model_preview) unsafe fn new(
        gl: &glow::Context,
        frame: [i32; 2],
        sizes: [[i32; 2]; N],
    ) -> Option<Self> {
        // SAFETY: the context is current for this call: this fn's contract.
        let mut made = Made::current(unsafe { super::current::CurrentGl::assume_current(gl) });
        let mut targets = Vec::with_capacity(N);
        for size in sizes {
            targets.push(made.color(size, Texels::RGBA16F, Sampling::LINEAR_CLAMPED)?);
        }
        let targets = targets.try_into().ok()?;
        made.keep();
        Some(Self { targets, frame })
    }

    /// Keeps surfaces for `frame` in `slot`: those held when they are that
    /// size, otherwise the held ones deleted and new ones made of
    /// `sizes(frame)` (none when they fail; a size that fails is asked for
    /// again next time).
    ///
    /// # Safety
    ///
    /// The context must be current on this thread.
    pub(in crate::app::model_preview) unsafe fn ensure(
        slot: &mut Option<Self>,
        gl: &glow::Context,
        frame: [i32; 2],
        sizes: impl FnOnce([i32; 2]) -> [[i32; 2]; N],
    ) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe { Self::ensure_once(slot, &mut FailedAt::default(), gl, frame, sizes) };
    }

    /// [`Self::ensure`], but a frame size whose surfaces failed is not asked
    /// for again until the frame changes size (`failed` remembers it).
    ///
    /// # Safety
    ///
    /// The context must be current on this thread.
    pub(in crate::app::model_preview) unsafe fn ensure_once(
        slot: &mut Option<Self>,
        failed: &mut FailedAt<[i32; 2]>,
        gl: &glow::Context,
        frame: [i32; 2],
        sizes: impl FnOnce([i32; 2]) -> [[i32; 2]; N],
    ) {
        if slot.as_ref().is_none_or(|held| held.frame != frame) {
            if let Some(old) = slot.take() {
                // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
                unsafe { old.delete(gl) };
            }
            // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
            *slot = failed.make(frame, || unsafe { Self::new(gl, frame, sizes(frame)) });
        }
    }

    /// # Safety
    ///
    /// The context must be current on this thread.
    pub(in crate::app::model_preview) unsafe fn delete(self, gl: &glow::Context) {
        for target in self.targets {
            // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
            unsafe { target.delete(gl) };
        }
    }
}

impl ScreenChain {
    /// A chain drawing every pass through the full-screen program of
    /// `fragment`, `nothing` bound where a pass adds nothing; none when the
    /// program does not build.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread.
    pub(in crate::app::model_preview) unsafe fn with_fragment(
        gl: &glow::Context,
        fragment: &str,
        nothing: Option<glow::NativeTexture>,
    ) -> Option<Self> {
        Some(Self {
            // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
            program: Linked::new(unsafe { screen_program(gl, fragment) }?),
            nothing,
        })
    }

    /// Begin a run reading `input`: the state found is kept, then no
    /// scissor, depth test or blend, every channel written, the program and
    /// `vertex_array` bound, `source` on unit 0 and `added` on unit 1, and
    /// `input` filtered, as the game's first taps lean on bilinear filtering
    /// where the preview reads it by texel elsewhere.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread.
    pub(in crate::app::model_preview) unsafe fn begin(
        &self,
        gl: &glow::Context,
        vertex_array: glow::NativeVertexArray,
        input: glow::NativeTexture,
    ) -> ChainRun {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let scope = PostScope::capture(super::current::CurrentGl::assume_current(gl));
            chain_state(self.program.program, vertex_array).apply(gl);
            gl.uniform_1_i32(self.uniform(gl, "source").as_ref(), 0);
            gl.uniform_1_i32(self.uniform(gl, "added").as_ref(), 1);
            gl.bind_texture(glow::TEXTURE_2D, Some(input));
            for name in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, glow::LINEAR as i32);
            }
            ChainRun { scope, input }
        }
    }

    /// The program's uniform `name`, asked of GL the first time only.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread.
    pub(in crate::app::model_preview) unsafe fn uniform(
        &self,
        gl: &glow::Context,
        name: &str,
    ) -> Option<glow::NativeUniformLocation> {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe { self.program.location(gl, name) }
    }

    /// One pass into `target`, at its size: `source` on unit 0, `added` (or
    /// nothing) on unit 1, the pass's own uniforms set by `uniforms`.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, inside a run.
    pub(in crate::app::model_preview) unsafe fn pass(
        &self,
        gl: &glow::Context,
        target: &ColorTarget,
        source: glow::NativeTexture,
        added: Option<glow::NativeTexture>,
        uniforms: impl FnOnce(&dyn Fn(&str) -> Option<glow::NativeUniformLocation>),
    ) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.framebuffer));
            gl.viewport(0, 0, target.size[0], target.size[1]);
            PassState::new()
                .texture_on(TextureUnit(1), glow::TEXTURE_2D, added.or(self.nothing))
                .bind_texture(glow::TEXTURE_2D, Some(source))
                .apply(gl);
            uniforms(&|name| self.uniform(gl, name));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
    }

    /// A pass of a program that picks its pass by `pass`: `source` (and
    /// `added`) into `target` scaled by `scale`, with the target's size and
    /// the source's texel (`c_screen_postprocess::copy` and
    /// `apply_binary_op_ex`, as Reach's and Halo 4's blooms run them).
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, inside a run.
    pub(in crate::app::model_preview) unsafe fn indexed_pass(
        &self,
        gl: &glow::Context,
        target: &ColorTarget,
        pass: impl Into<i32>,
        source: (glow::NativeTexture, [i32; 2]),
        added: Option<glow::NativeTexture>,
        scale: [f32; 4],
    ) {
        let pass = pass.into();
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            self.pass(gl, target, source.0, added, |uniform| {
                gl.uniform_1_i32(uniform("pass").as_ref(), pass);
                gl.uniform_4_f32_slice(uniform("scale").as_ref(), &scale);
                gl.uniform_2_f32(
                    uniform("target_size").as_ref(),
                    target.size[0] as f32,
                    target.size[1] as f32,
                );
                let [width, height] = source.1.map(|side| 1.0 / side as f32);
                gl.uniform_2_f32(uniform("source_texel").as_ref(), width, height);
            });
        }
    }

    /// `gaussian_blur_fixed`: `surface` blurred across into `scratch` by the
    /// `horizontal` pass, and back down by the `kernel` pass, scaled.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, inside a run.
    pub(in crate::app::model_preview) unsafe fn blur(
        &self,
        gl: &glow::Context,
        surface: &ColorTarget,
        scratch: &ColorTarget,
        [horizontal, kernel]: [impl Into<i32>; 2],
        scale: [f32; 4],
    ) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            self.indexed_pass(
                gl,
                scratch,
                horizontal,
                (surface.texture, surface.size),
                None,
                [1.0; 4],
            );
            self.indexed_pass(
                gl,
                surface,
                kernel,
                (scratch.texture, scratch.size),
                None,
                scale,
            );
        }
    }

    /// End `run`: units 0 and 1 emptied, the input read by texel again, the
    /// state found put back, and `scene` bound (making the chain's targets
    /// may have left one of theirs bound when the run began).
    ///
    /// # Safety
    ///
    /// The context must be current on this thread.
    pub(in crate::app::model_preview) unsafe fn end(
        &self,
        gl: &glow::Context,
        run: &ChainRun,
        scene: glow::NativeFramebuffer,
    ) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            PassState::new()
                .texture_on(TextureUnit(1), glow::TEXTURE_2D, None)
                .bind_texture(glow::TEXTURE_2D, Some(run.input))
                .apply(gl);
            for name in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, glow::NEAREST as i32);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            run.scope.restore(super::current::CurrentGl::assume_current(gl));
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(scene));
        }
    }
}

/// What a chain's passes draw under: no scissor, depth test or blend, every
/// channel written, its program and the screen triangle's vertex array.
fn chain_state(program: glow::NativeProgram, vertex_array: glow::NativeVertexArray) -> PassState {
    PassState::new()
        .disable(glow::SCISSOR_TEST)
        .disable(glow::DEPTH_TEST)
        .disable(glow::BLEND)
        .color_mask([true, true, true, true])
        .use_program(program)
        .bind_vertex_array(vertex_array)
}

#[cfg(all(test, target_os = "macos"))]
mod gl_tests {
    use crate::app::model_preview::harness::gl::headless_gl;
    use eframe::glow::{self, HasContext as _};

    /// A [`ScreenChain`](crate::app::model_preview::gl::chain::ScreenChain) run puts back the
    /// scissor and viewport it found, binds the scene, reads its input by texel
    /// again, and leaves no texture on the units its passes use.
    #[test]
    fn a_screen_chain_run_leaves_the_state_it_found() {
        use crate::app::model_preview::gl::chain::ScreenChain;
        use crate::app::model_preview::gl::link::link;
        use crate::app::model_preview::gl::target::{ColorTarget, Sampling, Texels};
        const VERTEX: &str = concat!(
            "#version 410\n",
            "void main() { gl_Position = vec4(vec2(gl_VertexID & 1, gl_VertexID >> 1) * 4.0 - 1.0, 0.0, 1.0); }\n",
        );
        const FRAGMENT: &str = concat!(
            "#version 410\n",
            "uniform sampler2D source;\n",
            "uniform sampler2D added;\n",
            "out vec4 colour;\n",
            "void main() { colour = texelFetch(source, ivec2(0), 0) + texelFetch(added, ivec2(0), 0); }\n",
        );
        let gl = headless_gl();
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let program = link(
                &gl,
                &[
                    (glow::VERTEX_SHADER, VERTEX),
                    (glow::FRAGMENT_SHADER, FRAGMENT),
                ],
                &[],
            )
            .unwrap();
            let chain = ScreenChain {
                program: crate::app::model_preview::gl::program::Linked::new(program),
                nothing: None,
            };
            let vertex_array = gl.create_vertex_array().unwrap();
            let [scene, input, target] = [(); 3]
                .map(|_| ColorTarget::new(crate::app::model_preview::gl::current::CurrentGl::assume_current(&gl), [4, 4], Texels::RGBA8, Sampling::NEAREST).unwrap());
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.framebuffer));
            gl.viewport(1, 1, 2, 2);
            gl.enable(glow::SCISSOR_TEST);
            let run = chain.begin(&gl, vertex_array, input.texture);
            assert!(!gl.is_enabled(glow::SCISSOR_TEST));
            chain.pass(&gl, &target, input.texture, Some(scene.texture), |_| {});
            chain.end(&gl, &run, scene.framebuffer);
            let mut viewport = [0; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            assert_eq!(viewport, [1, 1, 2, 2]);
            assert!(gl.is_enabled(glow::SCISSOR_TEST));
            assert_eq!(
                gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING),
                Some(scene.framebuffer)
            );
            for unit in [glow::TEXTURE0, glow::TEXTURE1] {
                gl.active_texture(unit);
                assert_eq!(
                    gl.get_parameter_texture(glow::TEXTURE_BINDING_2D),
                    None,
                    "unit {unit:#x}"
                );
            }
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(input.texture));
            let filter = gl.get_tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER);
            assert_eq!(
                filter,
                glow::NEAREST as i32,
                "the input is read by texel again"
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            for made in [scene, input, target] {
                made.delete(&gl);
            }
            gl.delete_vertex_array(vertex_array);
            gl.delete_program(program);
        }
    }
}

/// `frame` divided down to a bloom surface's size, at least a pixel each way.
pub(in crate::app::model_preview) fn divided(frame: [i32; 2], divisor: f32) -> [i32; 2] {
    frame.map(|side| ((side as f32 / divisor + 0.5).floor() as i32).max(1))
}
