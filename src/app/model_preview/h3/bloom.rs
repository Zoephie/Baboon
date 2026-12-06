//! Halo 3's bloom, as `postprocess_bloom_buffer` builds it: the frame's bright
//! part at a quarter of its size, a quarter of that twice over, then each level
//! blurred and added to the one above. The final composite adds the top level
//! ahead of its tone curve.

use crate::app::model_preview::gl::chain::{ScreenChain, SurfaceSet};
use crate::app::model_preview::gl::target::{ColorTarget, FailedAt};
use eframe::glow::{self, HasContext};

/// `globals\default.camera_fx_settings`.
const BLOOM_POINT: f32 = 1.2;
const BLOOM_INHERENT: f32 = 0.2;
const BLOOM_INTENSITY: f32 = 0.2;

/// What `bloom_point_exposure` comes to at no exposure, the tag's anti-bloom
/// having nothing to raise.
const BLOOM_POINT_EXPOSURE: f32 = 0.66943294;

const DOWNSAMPLE: i32 = 4;

const FRAGMENT: &str = include_str!("shaders/bloom.frag");

/// `aux_small`, `aux_tiny` and `aux_mini`, each followed by its second.
type Levels = SurfaceSet<6>;

/// The levels' sizes at `frame`: a quarter, a sixteenth and a sixty-fourth,
/// each twice.
fn level_sizes(frame: [i32; 2]) -> [[i32; 2]; 6] {
    let of = |level: u32| frame.map(|side| (side / DOWNSAMPLE.pow(level)).max(1));
    [of(1), of(1), of(2), of(2), of(3), of(3)]
}

pub(in crate::app::model_preview) struct H3Bloom {
    chain: ScreenChain,
    levels: Option<Levels>,
    /// The frame size the levels last failed at, not asked for again every
    /// frame, as Reach's are not.
    failed: FailedAt<[i32; 2]>,
}

impl H3Bloom {
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn new(
        gl: &glow::Context,
        nothing: Option<glow::NativeTexture>,
    ) -> Option<Self> {
        unsafe {
            Some(Self {
                chain: ScreenChain::with_fragment(gl, FRAGMENT, nothing)?,
                levels: None,
                failed: FailedAt::default(),
            })
        }
    }

    /// One step of the chain, drawing `source` through `mode` into `target`.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn step(
        &self,
        gl: &glow::Context,
        target: &ColorTarget,
        mode: i32,
        source: (glow::NativeTexture, [i32; 2]),
        added: Option<glow::NativeTexture>,
        scale: f32,
    ) {
        unsafe {
            self.chain.pass(gl, target, source.0, added, |uniform| {
                gl.uniform_1_i32(uniform("mode").as_ref(), mode);
                gl.uniform_1_f32(uniform("scale").as_ref(), scale);
                let [width, height] = target.size.map(|side| 1.0 / side as f32);
                gl.uniform_2_f32(uniform("target_texel").as_ref(), width, height);
                let [width, height] = source.1.map(|side| 1.0 / side as f32);
                gl.uniform_2_f32(uniform("source_texel").as_ref(), width, height);
            });
        }
    }

    /// `gaussian_blur_fixed`, `pair[1]` being its scratch.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    unsafe fn blur(&self, gl: &glow::Context, pair: [&ColorTarget; 2], scale: f32) {
        unsafe {
            self.step(gl, pair[1], 2, (pair[0].texture, pair[0].size), None, 1.0);
            self.step(
                gl,
                pair[0],
                3,
                (pair[1].texture, pair[1].size),
                None,
                scale,
            );
        }
    }

    /// What the final composite adds. Leaves `scene` bound, and the viewport and
    /// scissor as they were.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn build(
        &mut self,
        gl: &glow::Context,
        vertex_array: glow::NativeVertexArray,
        scene: glow::NativeFramebuffer,
        accumulation: glow::NativeTexture,
        frame: [i32; 2],
    ) -> Option<glow::NativeTexture> {
        unsafe {
            Levels::ensure_once(&mut self.levels, &mut self.failed, gl, frame, level_sizes);
            let levels = self.levels.as_ref()?;
            let run = self.chain.begin(gl, vertex_array, accumulation);
            let point = BLOOM_POINT_EXPOSURE * BLOOM_POINT;
            gl.uniform_2_f32(
                self.chain.uniform(gl, "curve").as_ref(),
                point,
                BLOOM_INHERENT,
            );

            let [small, small_sum, tiny, tiny_sum, mini, mini_sum] = &levels.targets;
            self.step(gl, small, 0, (accumulation, frame), None, 1.0);
            self.step(gl, tiny, 1, (small.texture, small.size), None, 1.0);
            self.step(gl, mini, 1, (tiny.texture, tiny.size), None, 1.0);
            self.blur(gl, [mini, mini_sum], BLOOM_INTENSITY);
            // Into the scratch of each: the level below still reads its own.
            self.step(
                gl,
                tiny_sum,
                4,
                (tiny.texture, tiny.size),
                Some(mini.texture),
                BLOOM_INTENSITY,
            );
            self.step(gl, tiny, 2, (tiny_sum.texture, tiny_sum.size), None, 1.0);
            self.step(gl, tiny_sum, 3, (tiny.texture, tiny.size), None, 1.0);
            self.step(
                gl,
                small_sum,
                4,
                (small.texture, small.size),
                Some(tiny_sum.texture),
                BLOOM_INTENSITY,
            );
            self.step(gl, small, 2, (small_sum.texture, small_sum.size), None, 1.0);
            self.step(gl, small_sum, 3, (small.texture, small.size), None, 1.0);

            self.chain.end(gl, &run, scene);
            Some(small_sum.texture)
        }
    }
}
