//! The GL context, known to be current: what the toolkit's safe calls take.
//!
//! Every GL call is `unsafe` in glow because it is undefined behaviour with
//! no context current on the thread. [`CurrentGl`] carries that fact: it is
//! made in one `unsafe` step, [`CurrentGl::assume_current`], where the
//! caller knows the context is current (the paint callback, the test
//! harness's headless context, or an `unsafe fn` whose own contract says
//! so), and from then on the calls it offers are safe. A value holding one
//! (as [`Made`](super::target::Made) does, to delete what it made when it
//! drops) carries the invariant with it, unwinding included.
//!
//! It offers only calls that are sound whenever the context is current:
//! each takes names and sizes GL itself checks (a bad one raises a GL error,
//! not undefined behaviour), and none hands GL a pointer it could overrun.

use eframe::glow::{self, HasContext};

/// A `glow::Context` that is current on this thread for as long as `'a`.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct CurrentGl<'a>(&'a glow::Context);

impl<'a> CurrentGl<'a> {
    /// `gl`, known current.
    ///
    /// # Safety
    ///
    /// `gl`'s context must be current on this thread for all of `'a`: for as
    /// long as this value, or anything holding it, lives (the `gl` module's
    /// `# Safety` contract).
    pub(in crate::app::model_preview) unsafe fn assume_current(gl: &'a glow::Context) -> Self {
        Self(gl)
    }

    pub(in crate::app::model_preview) fn create_texture(self) -> Option<glow::NativeTexture> {
        // SAFETY: the context is current (`Self::assume_current`).
        unsafe { self.0.create_texture() }.ok()
    }

    pub(in crate::app::model_preview) fn delete_texture(self, texture: glow::NativeTexture) {
        // SAFETY: as above; GL ignores a name it does not know.
        unsafe { self.0.delete_texture(texture) }
    }

    pub(in crate::app::model_preview) fn bind_texture(
        self,
        target: u32,
        texture: Option<glow::NativeTexture>,
    ) {
        // SAFETY: as above.
        unsafe { self.0.bind_texture(target, texture) }
    }

    /// Storage for level 0 of the bound `target` of `size`, with no data
    /// (GL reads no pointer).
    pub(in crate::app::model_preview) fn tex_image_2d_empty(
        self,
        target: u32,
        internal: u32,
        size: [i32; 2],
        format: u32,
        kind: u32,
    ) {
        // SAFETY: as above; no data, so GL reads nothing of ours.
        unsafe {
            self.0.tex_image_2d(
                target,
                0,
                internal as i32,
                size[0],
                size[1],
                0,
                format,
                kind,
                glow::PixelUnpackData::Slice(None),
            );
        }
    }

    pub(in crate::app::model_preview) fn tex_parameter_i32(self, target: u32, name: u32, value: i32) {
        // SAFETY: as above.
        unsafe { self.0.tex_parameter_i32(target, name, value) }
    }

    pub(in crate::app::model_preview) fn create_renderbuffer(self) -> Option<glow::NativeRenderbuffer> {
        // SAFETY: as above.
        unsafe { self.0.create_renderbuffer() }.ok()
    }

    pub(in crate::app::model_preview) fn delete_renderbuffer(self, renderbuffer: glow::NativeRenderbuffer) {
        // SAFETY: as above.
        unsafe { self.0.delete_renderbuffer(renderbuffer) }
    }

    pub(in crate::app::model_preview) fn bind_renderbuffer(
        self,
        renderbuffer: Option<glow::NativeRenderbuffer>,
    ) {
        // SAFETY: as above.
        unsafe { self.0.bind_renderbuffer(glow::RENDERBUFFER, renderbuffer) }
    }

    pub(in crate::app::model_preview) fn renderbuffer_storage(self, format: u32, size: [i32; 2]) {
        // SAFETY: as above.
        unsafe { self.0.renderbuffer_storage(glow::RENDERBUFFER, format, size[0], size[1]) }
    }

    pub(in crate::app::model_preview) fn create_framebuffer(self) -> Option<glow::NativeFramebuffer> {
        // SAFETY: as above.
        unsafe { self.0.create_framebuffer() }.ok()
    }

    pub(in crate::app::model_preview) fn delete_framebuffer(self, framebuffer: glow::NativeFramebuffer) {
        // SAFETY: as above.
        unsafe { self.0.delete_framebuffer(framebuffer) }
    }

    pub(in crate::app::model_preview) fn bind_framebuffer(
        self,
        target: u32,
        framebuffer: Option<glow::NativeFramebuffer>,
    ) {
        // SAFETY: as above.
        unsafe { self.0.bind_framebuffer(target, framebuffer) }
    }

    /// `texture`'s level 0 at `attachment` of the bound draw framebuffer.
    pub(in crate::app::model_preview) fn attach_texture_2d(
        self,
        attachment: u32,
        texture: glow::NativeTexture,
    ) {
        // SAFETY: as above.
        unsafe {
            self.0.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                attachment,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
        }
    }

    /// `renderbuffer` at `attachment` of the bound draw framebuffer.
    pub(in crate::app::model_preview) fn attach_renderbuffer(
        self,
        attachment: u32,
        renderbuffer: glow::NativeRenderbuffer,
    ) {
        // SAFETY: as above.
        unsafe {
            self.0.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                attachment,
                glow::RENDERBUFFER,
                Some(renderbuffer),
            );
        }
    }

    /// The bound framebuffer's completeness status.
    pub(in crate::app::model_preview) fn framebuffer_status(self) -> u32 {
        // SAFETY: as above.
        unsafe { self.0.check_framebuffer_status(glow::FRAMEBUFFER) }
    }

    /// Whether the bound framebuffer is complete.
    pub(in crate::app::model_preview) fn framebuffer_complete(self) -> bool {
        self.framebuffer_status() == glow::FRAMEBUFFER_COMPLETE
    }

    pub(in crate::app::model_preview) fn draw_buffers(self, buffers: &[u32]) {
        // SAFETY: as above; glow passes the slice's own length.
        unsafe { self.0.draw_buffers(buffers) }
    }

    pub(in crate::app::model_preview) fn read_buffer(self, buffer: u32) {
        // SAFETY: as above.
        unsafe { self.0.read_buffer(buffer) }
    }

    /// The bound draw framebuffer, none for the default.
    pub(in crate::app::model_preview) fn bound_framebuffer(self) -> Option<glow::NativeFramebuffer> {
        // SAFETY: as above.
        unsafe { self.0.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING) }
    }

    /// `VIEWPORT` or `SCISSOR_BOX`: four integers, `x, y, width, height`.
    pub(in crate::app::model_preview) fn box_parameter(self, name: BoxParameter) -> [i32; 4] {
        let mut value = [0; 4];
        let name = match name {
            BoxParameter::Viewport => glow::VIEWPORT,
            BoxParameter::Scissor => glow::SCISSOR_BOX,
        };
        // SAFETY: as above; both parameters are four integers, which `value` holds.
        unsafe { self.0.get_parameter_i32_slice(name, &mut value) };
        value
    }

    pub(in crate::app::model_preview) fn viewport(self, [x, y, width, height]: [i32; 4]) {
        // SAFETY: as above.
        unsafe { self.0.viewport(x, y, width, height) }
    }

    pub(in crate::app::model_preview) fn scissor(self, [x, y, width, height]: [i32; 4]) {
        // SAFETY: as above.
        unsafe { self.0.scissor(x, y, width, height) }
    }

    pub(in crate::app::model_preview) fn is_enabled(self, capability: u32) -> bool {
        // SAFETY: as above.
        unsafe { self.0.is_enabled(capability) }
    }

    pub(in crate::app::model_preview) fn set_enabled(self, capability: u32, enabled: bool) {
        // SAFETY: as above.
        unsafe {
            if enabled {
                self.0.enable(capability);
            } else {
                self.0.disable(capability);
            }
        }
    }
}

/// The four-integer boxes [`CurrentGl::box_parameter`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum BoxParameter {
    Viewport,
    Scissor,
}
