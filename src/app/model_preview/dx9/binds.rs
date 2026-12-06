//! What a game binds on a dx9 pass beside the shared uniforms: its own
//! lights, whether its light follows the camera, and its own vertex
//! lighting. The shared binder calls each where the game's own used to sit,
//! so the uniforms go in the order they did.

use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::gl::program::Linked;
use super::passes::{Dx9DrawPass, Dx9Light};
use eframe::glow;

/// A game's own part of a dx9 pass's uniforms. Each does nothing unless the
/// game has its own.
pub(in crate::app::model_preview) trait Dx9Binds {
    /// First of a pass's uniforms: the game's own lights on `material`.
    ///
    /// # Safety
    ///
    /// `program` must be in use, in the current context.
    unsafe fn bind_own_lights(
        &self,
        _gl: &glow::Context,
        _frame: &ModelGpuFrame,
        _material: usize,
        _program: &Linked,
        _pass: &Dx9DrawPass,
    ) {
    }

    /// Right after the game's lights: the constant block its own vertex
    /// stage reads (Halo 2's decorators, Halo CE's detail objects).
    ///
    /// # Safety
    ///
    /// `program` must be in use, in the current context.
    unsafe fn bind_own_stage(
        &self,
        _gl: &glow::Context,
        _frame: &ModelGpuFrame,
        _program: &Linked,
        _pass: &Dx9DrawPass,
    ) {
    }

    /// After a pass's textures, before its states: the game's own constants
    /// for batch `batch` (a Halo 2 decorator's fade and placement).
    ///
    /// # Safety
    ///
    /// `program` must be in use, in the current context.
    unsafe fn bind_own_batch(
        &self,
        _gl: &glow::Context,
        _frame: &ModelGpuFrame,
        _batch: usize,
        _program: &Linked,
        _pass: &Dx9DrawPass,
    ) {
    }

    /// Where constant `register` landed in a program of the game's own
    /// translation that does not name it `c{register}` (Halo CE's game
    /// shaders keep their registers in one array). Asked once per program
    /// and register.
    ///
    /// # Safety
    ///
    /// The program's context must be current.
    unsafe fn own_register_location(
        &self,
        _gl: &glow::Context,
        _program: glow::NativeProgram,
        _register: u32,
    ) -> Option<glow::NativeUniformLocation> {
        None
    }

    /// Whether `pass`'s direct light is the camera's rather than its own.
    fn light_follows_camera(&self, _frame: &ModelGpuFrame, _pass: &Dx9DrawPass) -> bool {
        false
    }

    /// After the view's axes: the game's own vertex lighting, lit by
    /// `light` when one is drawing.
    ///
    /// # Safety
    ///
    /// `program` must be in use, in the current context.
    unsafe fn bind_own_vertex_lighting(
        &self,
        _gl: &glow::Context,
        _frame: &ModelGpuFrame,
        _program: &Linked,
        _light: Option<&Dx9Light>,
    ) {
    }
}

/// A drawing with nothing of its own to bind, such as the shadow passes a
/// game outside dx9 borrows.
pub(in crate::app::model_preview) struct NoOwnBinds;

impl Dx9Binds for NoOwnBinds {}
