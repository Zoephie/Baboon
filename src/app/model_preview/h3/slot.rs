//! What Halo 3 and ODST keep for each of the renderer's slots: the leaves
//! and their maps, and how long VISR has been on.

use eframe::glow::{self, HasContext as _};

use crate::app::model_preview::common::slots::GameSlot;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::particles::sprite_maps;

/// Halo 3's and ODST's state for one of the renderer's slots.
#[derive(Default)]
pub(in crate::app::model_preview) struct H3Slot {
    pub(in crate::app::model_preview) leaves: super::leaves::H3LeafField,
    /// How long VISR has been on, as of when.
    pub(in crate::app::model_preview) vision_clock: Option<(f32, f32)>,
    /// Each of `h3.leaves`' maps, one set per look, of `textures_for`.
    pub(in crate::app::model_preview) leaf_textures: Vec<Vec<[Option<glow::NativeTexture>; 4]>>,
    textures_for: Option<u64>,
    /// VISR's mask, uploaded for the geometry `mask_for` names. It lives on
    /// the slot rather than on the game because one game serves every slot:
    /// two kits side by side each have their own mask, and a model opened
    /// again after its mask bitmap was edited uploads the new one.
    vision_mask: Option<glow::NativeTexture>,
    mask_for: Option<u64>,
}

impl GameSlot for H3Slot {
    fn restart(&mut self) {
        self.leaves = Default::default();
        self.vision_clock = None;
    }
}

impl H3Slot {
    /// The leaves' maps, uploaded once per geometry.
    ///
    /// # Safety
    ///
    /// The context must be current on this thread, and the GL names used made in it.
    pub(in crate::app::model_preview) unsafe fn sync_textures(
        &mut self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
    ) {
        if self.textures_for == Some(frame.geometry_id) {
            return;
        }
        unsafe {
            for texture in self.leaf_textures.drain(..).flatten().flatten().flatten() {
                gl.delete_texture(texture);
            }
            self.leaf_textures = frame
                .preview
                .h3
                .leaves
                .iter()
                .map(|leaves| {
                    leaves
                        .looks()
                        .iter()
                        .map(|look| look.as_ref().map_or([None; 4], |look| sprite_maps(gl, look)))
                        .collect()
                })
                .collect();
        }
        self.textures_for = Some(frame.geometry_id);
    }

    /// VISR's mask for `geometry_id`: the one already uploaded if it is for
    /// that geometry, otherwise the old one deleted and `upload`'s kept.
    pub(in crate::app::model_preview) fn vision_mask(
        &mut self,
        geometry_id: u64,
        upload: impl FnOnce() -> Option<glow::NativeTexture>,
        delete: impl FnOnce(glow::NativeTexture),
    ) -> Option<glow::NativeTexture> {
        if self.mask_for != Some(geometry_id) {
            if let Some(old) = self.vision_mask.take() {
                delete(old);
            }
            self.vision_mask = upload();
            self.mask_for = Some(geometry_id);
        }
        self.vision_mask
    }

    /// VISR is off this frame: its clock starts over when it next comes on.
    pub(in crate::app::model_preview) fn vision_off(&mut self) {
        self.vision_clock = None;
    }

    /// How long VISR has been on as of `time`, the clock kept running while
    /// time goes on and started over when it goes back.
    pub(in crate::app::model_preview) fn vision_on_for(&mut self, time: f32) -> f32 {
        let on_for = match self.vision_clock {
            Some((last, seconds)) if time >= last => seconds + (time - last),
            _ => 0.0,
        };
        self.vision_clock = Some((time, on_for));
        on_for
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visr_counts_on_while_time_goes_on_and_starts_over_when_it_goes_back() {
        let mut slot = H3Slot::default();
        assert_eq!(
            slot.vision_on_for(2.0),
            0.0,
            "it counts from its first frame"
        );
        assert_eq!(slot.vision_on_for(2.5), 0.5);
        assert_eq!(slot.vision_on_for(4.0), 2.0);
        assert_eq!(
            slot.vision_on_for(1.0),
            0.0,
            "time going back starts it over"
        );
        assert_eq!(slot.vision_on_for(1.25), 0.25);
        slot.restart();
        assert_eq!(
            slot.vision_on_for(3.0),
            0.0,
            "the slot's next model starts it over"
        );
    }

    #[test]
    fn visr_turned_off_and_on_again_counts_from_nothing() {
        let mut slot = H3Slot::default();
        slot.vision_on_for(1.0);
        assert_eq!(slot.vision_on_for(2.0), 1.0);
        // Off for the frames between: nothing draws VISR then.
        slot.vision_off();
        assert_eq!(
            slot.vision_on_for(5.0),
            0.0,
            "the seconds it was off are not counted"
        );
        assert_eq!(slot.vision_on_for(5.5), 0.5);
    }

    #[test]
    fn a_slots_visr_mask_follows_its_geometry_and_the_old_one_is_deleted() {
        let texture = |name| glow::NativeTexture(std::num::NonZeroU32::new(name).unwrap());
        let mut slot = H3Slot::default();
        let mut deleted = Vec::new();
        assert_eq!(slot.vision_mask(1, || Some(texture(10)), |t| deleted.push(t)), Some(texture(10)));
        assert_eq!(
            slot.vision_mask(1, || Some(texture(11)), |t| deleted.push(t)),
            Some(texture(10)),
            "the same geometry keeps its upload"
        );
        assert_eq!(
            slot.vision_mask(2, || Some(texture(12)), |t| deleted.push(t)),
            Some(texture(12)),
            "another geometry, such as a reopened model or another kit's, uploads its own"
        );
        assert_eq!(deleted, vec![texture(10)], "the replaced mask is deleted, not leaked");
    }
}
