//! What Halo 2 keeps for each of the renderer's slots: its contrails'
//! simulation, and the maps its flares, light volumes, liquids, contrails
//! and gels draw with.

use std::sync::Arc;

use eframe::glow::{self, HasContext as _};

use super::super::common::image::Image;
use super::super::common::slots::GameSlot;
use super::super::frame::ModelGpuFrame;
use crate::app::model_preview::gl::texture::upload_image;

/// The maps Halo 2's sprites draw with, uploaded once per geometry.
#[derive(Default)]
pub(in crate::app::model_preview) struct H2Textures {
    /// Each flare's images, of `h2.flares`.
    pub(in crate::app::model_preview) flares: Vec<Vec<Option<glow::NativeTexture>>>,
    /// Each of `h2.light_volumes`' bitmaps, by volume.
    pub(in crate::app::model_preview) light_volumes: Vec<Vec<Option<glow::NativeTexture>>>,
    /// Each of `h2.liquids`' arcs' bitmaps.
    pub(in crate::app::model_preview) liquids: Vec<Vec<Option<glow::NativeTexture>>>,
    pub(in crate::app::model_preview) contrails: Vec<Option<glow::NativeTexture>>,
}

impl H2Textures {
    /// Every map held, deleted.
    unsafe fn delete(&mut self, gl: &glow::Context) {
        let Self {
            flares,
            light_volumes,
            liquids,
            contrails,
        } = std::mem::take(self);
        let deleted = flares
            .into_iter()
            .chain(light_volumes)
            .chain(liquids)
            .flatten()
            .chain(contrails)
            .flatten();
        for texture in deleted {
            // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
            unsafe { gl.delete_texture(texture) };
        }
    }

    /// The maps of what `frame`'s geometry draws.
    unsafe fn upload(gl: &glow::Context, frame: &ModelGpuFrame) -> Self {
        let preview = &frame.preview;
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        let image = |image: &Arc<Image>| unsafe { upload_image(gl, image) };
        Self {
            flares: preview
                .h2
                .flares
                .iter()
                .map(|at| at.flare.images.iter().map(image).collect())
                .collect(),
            light_volumes: preview
                .h2
                .light_volumes
                .iter()
                .map(|at| {
                    at.volumes()
                        .iter()
                        .map(|volume| volume.bitmap().and_then(image))
                        .collect()
                })
                .collect(),
            liquids: preview
                .h2
                .liquids
                .iter()
                .map(|at| {
                    at.arcs()
                        .iter()
                        .map(|arc| arc.bitmap().and_then(image))
                        .collect()
                })
                .collect(),
            contrails: preview
                .h2
                .contrails
                .iter()
                .map(|at| at.bitmap().and_then(image))
                .collect(),
        }
    }
}

/// Halo 2's state for one of the renderer's slots.
#[derive(Default)]
pub(in crate::app::model_preview) struct H2Slot {
    pub(in crate::app::model_preview) contrails: super::contrails::H2ContrailField,
    /// The geometry `textures` are for.
    textures_for: Option<u64>,
    pub(in crate::app::model_preview) textures: H2Textures,
    /// Each of `h2.gel_lights`' gels, of `gels_for`.
    gels: Vec<Option<glow::NativeTexture>>,
    gels_for: Option<u64>,
}

impl GameSlot for H2Slot {
    fn restart(&mut self) {
        self.contrails = Default::default();
    }
}

impl H2Slot {
    /// The maps of what `frame`'s geometry draws, uploaded once per geometry.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(in crate::app::model_preview) unsafe fn sync_textures(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
    ) {
        if self.textures_for == Some(frame.geometry_id) {
            return;
        }
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            self.textures.delete(gl);
            self.textures = H2Textures::upload(gl, frame);
        }
        self.textures_for = Some(frame.geometry_id);
    }

    /// The gel lights' maps, uploaded once per geometry.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(in crate::app::model_preview) unsafe fn gels(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
    ) -> &[Option<glow::NativeTexture>] {
        if self.gels_for != Some(frame.geometry_id) {
            for texture in self.gels.drain(..).flatten() {
                // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
                unsafe { gl.delete_texture(texture) };
            }
            let gels = frame.preview.h2.gel_lights.iter().map(|light| light.gel());
            self.gels = gels
                // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
                .map(|gel| gel.and_then(|gel| unsafe { upload_image(gl, gel) }))
                .collect();
            self.gels_for = Some(frame.geometry_id);
        }
        &self.gels
    }

    /// Every map and gel held, deleted: the slot took another model, of
    /// Halo 2 or another game, and the next Halo 2 frame in it uploads its
    /// own again.
    ///
    /// # Safety
    ///
    /// The GL context `gl` names must be current on this thread: the `gl` module's `# Safety` contract.
    pub(in crate::app::model_preview) unsafe fn release_textures(&mut self, gl: &glow::Context) {
        if self.textures_for.take().is_some() {
            // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
            unsafe { self.textures.delete(gl) };
        }
        self.gels_for = None;
        for texture in self.gels.drain(..).flatten() {
            // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
            unsafe { gl.delete_texture(texture) };
        }
    }
}

// Only where the harness makes a GL context.
#[cfg(all(test, any(target_os = "macos", windows)))]
mod tests {
    use super::*;

    /// A slot released lets go of its sprite maps and gels, and forgets
    /// which geometry they were for, so the next Halo 2 frame uploads again.
    #[test]
    fn a_released_slot_deletes_its_maps_and_gels() {
        let gl = crate::app::model_preview::harness::gl::headless_gl();
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            let (map, gel) = (gl.create_texture().unwrap(), gl.create_texture().unwrap());
            // A name is a texture once bound.
            for texture in [map, gel] {
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            let mut slot = H2Slot {
                textures_for: Some(7),
                textures: H2Textures {
                    contrails: vec![Some(map)],
                    ..Default::default()
                },
                gels: vec![Some(gel)],
                gels_for: Some(7),
                ..Default::default()
            };
            slot.release_textures(&gl);
            assert!(!gl.is_texture(map) && !gl.is_texture(gel));
            assert!(slot.textures_for.is_none() && slot.gels_for.is_none());
            assert!(slot.gels.is_empty() && slot.textures.contrails.is_empty());
        }
    }
}
