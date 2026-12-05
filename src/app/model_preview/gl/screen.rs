//! A program over the whole picture: one triangle that covers it, for any
//! fragment stage.

use super::pass_state::PassState;
use eframe::glow;

/// A screen pass laid over the picture: no depth test, blended as
/// premultiplied (what adds light covers nothing), drawn from `array`, the
/// empty vertex array. What the gen3 composites draw with.
pub(in crate::app::model_preview) fn premultiplied_over(
    array: glow::NativeVertexArray,
) -> PassState {
    PassState::new()
        .disable(glow::DEPTH_TEST)
        .enable(glow::BLEND)
        .blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA)
        .bind_vertex_array(array)
}

const COMPOSITE_VERTEX: &str = include_str!("shaders/composite.vert");

thread_local! {
    /// The fragment stages [`screen_program`] could not build, on this
    /// thread's context.
    static FAILED: std::cell::RefCell<std::collections::HashSet<String>> = Default::default();
}

/// A full-screen program for `fragment`, or none if it fails to compile or
/// link. A failure is logged once and remembered, so callers that ask again
/// each frame neither rebuild nor log it again.
///
/// # Safety
///
/// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
pub(in crate::app::model_preview) unsafe fn screen_program(
    gl: &glow::Context,
    fragment: &str,
) -> Option<glow::NativeProgram> {
    if FAILED.with(|failed| failed.borrow().contains(fragment)) {
        return None;
    }
    let fail = |log: String| {
        eprintln!("model preview: screen shader: {log}");
        FAILED.with(|failed| failed.borrow_mut().insert(fragment.to_owned()));
        None
    };
    // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
    unsafe {
        let stages = [
            (glow::VERTEX_SHADER, COMPOSITE_VERTEX),
            (glow::FRAGMENT_SHADER, fragment),
        ];
        match super::link::link(gl, &stages, &[]) {
            Ok(program) => Some(program),
            Err(log) => fail(log),
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod gl_tests {
    use super::{FAILED, screen_program};
    use crate::app::model_preview::harness::gl::headless_gl;
    use eframe::glow::HasContext as _;

    /// A fragment stage that will not build gives no program and is
    /// remembered, so asking again (every frame, for a composite) gives none
    /// without building it again; one that builds is not remembered.
    #[test]
    fn a_screen_program_that_fails_is_remembered_and_not_built_again() {
        const BROKEN: &str = "#version 410 core\nvoid main() { not glsl }\n";
        const FINE: &str = "#version 410 core\nout vec4 colour;\nvoid main() { colour = vec4(1.0); }\n";
        let gl = headless_gl();
        let failed = |fragment: &str| FAILED.with(|failed| failed.borrow().contains(fragment));
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            assert!(screen_program(&gl, BROKEN).is_none());
            assert!(failed(BROKEN), "the failure is remembered");
            assert!(screen_program(&gl, BROKEN).is_none(), "and answered from memory");
            let program = screen_program(&gl, FINE).expect("a stage that builds");
            assert!(!failed(FINE));
            gl.delete_program(program);
        }
    }
}
