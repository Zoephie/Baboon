//! The frame's render targets, sized to the scene.

use super::{Made, Sampling, Texels};
use crate::app::model_preview::gl::current::CurrentGl;
use eframe::glow;
use eframe::glow::HasContext as _;

/// The targets a frame draws through.
pub(in crate::app::model_preview) struct Gen3Targets {
    pub(in crate::app::model_preview) size: [i32; 2],
    /// The scene's depth-stencil renderbuffer the albedo and accumulation
    /// framebuffers attach. The scene is remade when only its texels change
    /// (a snapshot does that), so a new renderbuffer at the same size means
    /// these targets must be remade too, or they draw into a deleted one.
    pub(in crate::app::model_preview) depth: glow::NativeRenderbuffer,
    pub(in crate::app::model_preview) albedo_framebuffer: glow::NativeFramebuffer,
    pub(in crate::app::model_preview) accumulation_framebuffer: glow::NativeFramebuffer,
    pub(in crate::app::model_preview) albedo: glow::NativeTexture,
    pub(in crate::app::model_preview) normal: glow::NativeTexture,
    pub(in crate::app::model_preview) accumulation: glow::NativeTexture,
    /// A copy of the scene behind the object, for active camo.
    pub(in crate::app::model_preview) behind: glow::NativeTexture,
    /// The finished frame as light, for what draws over all of it.
    pub(in crate::app::model_preview) picture: glow::NativeTexture,
    pub(in crate::app::model_preview) picture_framebuffer: glow::NativeFramebuffer,
    /// `behind`, to blit into.
    pub(in crate::app::model_preview) behind_framebuffer: glow::NativeFramebuffer,
    /// A copy of the depth, for what fades against it.
    pub(in crate::app::model_preview) depth_copy: glow::NativeTexture,
    pub(in crate::app::model_preview) depth_copy_framebuffer: glow::NativeFramebuffer,
    /// `apply_distortions`' two: how far each pixel leans, and what it reads.
    pub(in crate::app::model_preview) distortion: glow::NativeTexture,
    pub(in crate::app::model_preview) distortion_framebuffer: glow::NativeFramebuffer,
    /// `apply_distortions`' copy of the scene; after the transparents, the
    /// bloom's source in a frame that drew camo.
    pub(in crate::app::model_preview) scene_copy: glow::NativeTexture,
    pub(in crate::app::model_preview) scene_copy_framebuffer: glow::NativeFramebuffer,
    /// The light the camo pass let through from what it hides, which the
    /// bloom leaves out, and its framebuffer with the scene's depth: made
    /// the first time camo draws with bloom on ([`Self::camo_light`]).
    camo_light: Option<(glow::NativeTexture, glow::NativeFramebuffer)>,
    /// Whether making `camo_light` failed, not retried at this size.
    camo_light_failed: bool,
}

#[cfg(test)]
thread_local! {
    /// The format this thread's new targets give `picture` and `behind`:
    /// `SRGB8_ALPHA8`, as the app makes them, unless the frame-cost
    /// harness's picture-format shot sets another (WP16-a-S4-02's evidence).
    pub(in crate::app::model_preview) static PICTURE_FORMAT: std::cell::Cell<u32> =
        const { std::cell::Cell::new(glow::SRGB8_ALPHA8) };
}

/// The internal format of `picture` and `behind`: 8-bit sRGB, as each game
/// keeps the finished picture and the copies its screen-space passes read.
/// Halo 3 MCC's surface table (`halo3.dll` 0x180967A30, specialised by
/// 0x18027526C) makes `display` and every HDR-format surface
/// (`accum_LDR`, `accum_HDR` and their `post_` copies) `R8G8B8A8_UNORM`
/// with sRGB views; ODST MCC's (`atlas_tag_test.exe` 0x1419503E0, by
/// 0x1409168D0) makes `display` and `accum_LDR` the same, and `accum_HDR`
/// a gamma-2 `R10G10B10A2_UNORM`. Reach's `display` is not sRGB: it is the
/// swap chain's buffer with views of no format of their own, and its entry
/// in `haloreach.dll`'s table (0x180BB9230) has no sRGB flag, so it holds
/// the encoded picture, as Reach's screen blur reads it
/// ([`Gen3BlurSpace::Encoded`](super::Gen3BlurSpace::Encoded)). (Ares's `g_surface_group_descriptions`,
/// once cited for Reach here, is Halo 3's.) `scene_ldr_texture` samples `accum_LDR` or
/// `post_LDR`, so what a screen shader reads decodes to linear light,
/// clamped to [0, 1] and quantised to 8 bits, as it does here; a float
/// format would keep light the game's surfaces drop (WP16-a-S4-02).
fn picture_format() -> u32 {
    #[cfg(test)]
    let format = PICTURE_FORMAT.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let format = glow::SRGB8_ALPHA8;
    format
}

impl Gen3Targets {
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(super) unsafe fn new(
        gl: &glow::Context,
        size: [i32; 2],
        depth: glow::NativeRenderbuffer,
    ) -> Option<Self> {
        // SAFETY: the context is current for this call: this fn's contract.
        let mut made = Made::current(unsafe { CurrentGl::assume_current(gl) });
        // SAFETY: as above.
        unsafe {
            let mut target =
                |internal| made.texture(size, Texels::float(internal), Sampling::NEAREST);
            let albedo = target(glow::RGBA16F)?;
            let normal = target(glow::RGBA16F)?;
            let accumulation = target(glow::RGBA16F)?;
            let behind = target(picture_format())?;
            let picture = target(picture_format())?;
            let picture_framebuffer = made.framebuffer(&[(glow::COLOR_ATTACHMENT0, picture)])?;
            let behind_framebuffer = made.framebuffer(&[(glow::COLOR_ATTACHMENT0, behind)])?;
            let albedo_framebuffer = made.framebuffer(&[
                (glow::COLOR_ATTACHMENT0, albedo),
                (glow::COLOR_ATTACHMENT1, normal),
            ])?;
            gl.draw_buffers(&[glow::COLOR_ATTACHMENT0, glow::COLOR_ATTACHMENT1]);
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_STENCIL_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(depth),
            );
            let accumulation_framebuffer =
                made.framebuffer(&[(glow::COLOR_ATTACHMENT0, accumulation)])?;
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_STENCIL_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(depth),
            );
            let depth_copy = made.depth(
                size,
                Texels::DEPTH24_STENCIL8,
                Sampling::NEAREST,
                glow::DEPTH_STENCIL_ATTACHMENT,
            )?;
            let distortion = made.color(size, Texels::float(glow::RG16F), Sampling::NEAREST)?;
            let scene_copy = made.color(size, Texels::RGBA16F, Sampling::NEAREST)?;
            made.keep();
            Some(Self {
                size,
                depth,
                albedo_framebuffer,
                accumulation_framebuffer,
                albedo,
                normal,
                accumulation,
                behind,
                picture,
                picture_framebuffer,
                behind_framebuffer,
                depth_copy: depth_copy.texture,
                depth_copy_framebuffer: depth_copy.framebuffer,
                distortion: distortion.texture,
                distortion_framebuffer: distortion.framebuffer,
                scene_copy: scene_copy.texture,
                scene_copy_framebuffer: scene_copy.framebuffer,
                camo_light: None,
                camo_light_failed: false,
            })
        }
    }

    /// The camo's light and its framebuffer, which shares the scene's depth
    /// so the camo tests as it does in the accumulation; made the first time
    /// it is asked for, as only camo with bloom on draws into it. `None` when
    /// it cannot be made, and then not tried again. May leave its
    /// framebuffer bound.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn camo_light(
        &mut self,
        gl: &glow::Context,
    ) -> Option<(glow::NativeTexture, glow::NativeFramebuffer)> {
        if self.camo_light.is_none() && !self.camo_light_failed {
            // SAFETY: the context is current for this call: this fn's contract.
            let mut made = Made::current(unsafe { CurrentGl::assume_current(gl) });
            // SAFETY: as above.
            let light = unsafe {
                made.texture(self.size, Texels::float(glow::RGBA16F), Sampling::NEAREST)
                    .and_then(|texture| {
                        let framebuffer = made.framebuffer(&[(glow::COLOR_ATTACHMENT0, texture)])?;
                        gl.framebuffer_renderbuffer(
                            glow::FRAMEBUFFER,
                            glow::DEPTH_STENCIL_ATTACHMENT,
                            glow::RENDERBUFFER,
                            Some(self.depth),
                        );
                        Some((texture, framebuffer))
                    })
            };
            if light.is_some() {
                made.keep();
            }
            self.camo_light_failed = light.is_none();
            self.camo_light = light;
        }
        self.camo_light
    }

    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn delete(self, gl: &glow::Context) {
        unsafe {
            gl.delete_framebuffer(self.albedo_framebuffer);
            gl.delete_framebuffer(self.accumulation_framebuffer);
            gl.delete_framebuffer(self.depth_copy_framebuffer);
            gl.delete_framebuffer(self.distortion_framebuffer);
            gl.delete_framebuffer(self.scene_copy_framebuffer);
            gl.delete_framebuffer(self.picture_framebuffer);
            gl.delete_framebuffer(self.behind_framebuffer);
            if let Some((texture, framebuffer)) = self.camo_light {
                gl.delete_framebuffer(framebuffer);
                gl.delete_texture(texture);
            }
            for texture in [
                self.albedo,
                self.normal,
                self.accumulation,
                self.behind,
                self.picture,
                self.depth_copy,
                self.distortion,
                self.scene_copy,
            ] {
                gl.delete_texture(texture);
            }
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod gl_tests {
    use super::{Gen3Targets, PICTURE_FORMAT};
    use crate::app::model_preview::harness::gl::headless_gl;
    use eframe::glow::{self, HasContext as _};

    /// The internal format the targets a frame makes give `picture` and
    /// `behind`.
    fn picture_and_behind_formats(gl: &glow::Context) -> (i32, i32) {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let depth = gl.create_renderbuffer().expect("a renderbuffer");
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH24_STENCIL8, 8, 8);
            let targets = Gen3Targets::new(gl, [8, 8], depth).expect("the frame's targets");
            let format = |texture| {
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.get_tex_level_parameter_i32(glow::TEXTURE_2D, 0, glow::TEXTURE_INTERNAL_FORMAT)
            };
            let formats = (format(targets.picture), format(targets.behind));
            targets.delete(gl);
            gl.delete_renderbuffer(depth);
            formats
        }
    }

    /// `picture` and `behind` are 8-bit sRGB, as the games' `display` and
    /// `accum_LDR` are (WP16-a-S4-02); the harness' float variant reads back
    /// as float, so the query sees the format the targets were made with.
    #[test]
    fn picture_and_behind_are_srgb8_as_the_games_surfaces_are() {
        let gl = headless_gl();
        let srgb = glow::SRGB8_ALPHA8 as i32;
        assert_eq!(picture_and_behind_formats(&gl), (srgb, srgb));
        PICTURE_FORMAT.with(|held| held.set(glow::RGBA16F));
        let float = picture_and_behind_formats(&gl);
        PICTURE_FORMAT.with(|held| held.set(glow::SRGB8_ALPHA8));
        // The disagreeing case: asked for float, the query reports float. A
        // driver may hand back a wider float than it was asked for (CI's
        // macOS GPU gives RGBA32F), which is still not the sRGB target.
        let is_float = |format: i32| format == glow::RGBA16F as i32 || format == glow::RGBA32F as i32;
        assert!(is_float(float.0) && is_float(float.1), "{float:?}");
    }
}
