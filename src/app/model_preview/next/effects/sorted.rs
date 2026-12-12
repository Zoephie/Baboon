//! Materials that put a level's effects and patchy fog into its game's one
//! sorted transparent list.
//!
//! Halo 3, ODST, Reach and Halo 4 queue every particle emitter, beam, light
//! volume, contrail (Halo 4: tracer, light cone) and the patchy fog quad on
//! the same `c_transparency_renderer` as the structure's and objects'
//! transparent parts, each at its own sort point and sort layer, and draw
//! that list once, far to near (Halo 3: Ares `particle_emitter.cpp:486`,
//! `beams.cpp:877`, `light_volumes.cpp:873`, `contrails.cpp:1065`,
//! `render_player_view.cpp:957`; Reach `haloreach_tag_debug.xex` and Halo 4
//! `midnight_tag_debug.xex`: `c_transparency_renderer::add_element`'s
//! callers include `c_particle_emitter::submit`, `c_light_volume::submit`
//! and `c_player_view::queue_patchy_fog`). Drawn in stages of their own
//! before or after that list, every effect lay under patchy fog, or over
//! nearer glass (guardian's man cannon beam, cut wherever the scene behind
//! it was far).
//!
//! - [`SortedEffect`]: an effect's material answering the sorted stage's
//!   entry with its own pass, and no longer its own entry (so a stage left
//!   for other particles, Reach's rain, does not draw it twice).
//! - [`ViewSorted`]: a material sorting `distance` ahead of each view's eye
//!   (`queue_patchy_fog`: the render camera's `position + forward ×
//!   transparent sort distance`), for a quad built once, for another camera.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::ShaderId;
use crate::app::model_preview::next::scene::material::{DrawContext, MaterialTexture, SortLayer};
use crate::app::model_preview::next::scene::{DrawableTags, EntryName, MaterialPasses, PassRef, Scene, StorageData, VertexKind};

/// An entry mapping: `sorted` (the sorted list's entry) answered with the
/// inner material's `own`; `own` itself answered by nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortedEntry {
    pub sorted: EntryName,
    pub own: EntryName,
}

impl SortedEntry {
    fn map(self, entry: EntryName) -> Option<EntryName> {
        if entry == self.sorted {
            Some(self.own)
        } else if entry == self.own {
            None
        } else {
            Some(entry)
        }
    }
}

/// An effect's material in a sorted transparent list ([module doc](self)).
/// The list's stage may draw into more targets than the effect's own stage
/// did: the pass writes the first `written` alone (`fs_particle` has one
/// output), leaving the rest as they were.
pub struct SortedEffect {
    pub inner: Arc<dyn MaterialPasses>,
    pub entry: SortedEntry,
    pub written: usize,
}

impl MaterialPasses for SortedEffect {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let mut pass = self.inner.pass(self.entry.map(entry)?, vertex)?;
        if entry == self.entry.sorted {
            for mask in pass.state.write_mask.iter_mut().skip(self.written) {
                *mask = 0;
            }
        }
        Some(pass)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.entry.map(entry).map(|e| self.inner.textures(e)).unwrap_or_default()
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        self.entry.map(entry).map(|e| self.inner.uniforms(e)).unwrap_or_default()
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        self.entry.map(entry).is_none_or(|e| self.inner.merges_instances(e))
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        self.inner.draw_block(self.entry.map(entry)?, draw)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id)
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        self.entry.map(entry).map(|e| self.inner.draw_textures(e, draw)).unwrap_or_default()
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        self.entry.map(entry).map(|e| self.inner.draw_uniforms(e, draw)).unwrap_or_default()
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        self.entry.map(entry).map(|e| self.inner.draw_storage(e, draw)).unwrap_or_default()
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        self.inner.blend_constant(self.entry.map(entry)?)
    }

    fn stencil_reference(&self, entry: EntryName) -> Option<u32> {
        self.inner.stencil_reference(self.entry.map(entry)?)
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }

    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset()
    }
}

/// Put the materials of `scene`'s instances from `first` on that `admit`
/// (by index and tags) under [`SortedEffect`]; a material is wrapped once.
pub fn sort_effects(scene: &mut Scene, first: u32, entry: SortedEntry, written: usize, admit: impl Fn(u32, DrawableTags) -> bool) {
    let mut wrapped = std::collections::HashSet::new();
    for (index, instance) in scene.instances.iter().enumerate().skip(first as usize) {
        if !admit(index as u32, instance.tags) {
            continue;
        }
        let Some(mesh) = scene.meshes.get(instance.mesh.0 as usize) else { continue };
        for part in &mesh.desc.parts {
            let at = part.material.0 as usize;
            if !wrapped.insert(at) {
                continue;
            }
            if let Some(material) = scene.materials.get_mut(at) {
                material.passes = Arc::new(SortedEffect { inner: Arc::clone(&material.passes), entry, written });
            }
        }
    }
}

/// A material sorting `distance` ahead of the eye of the view
/// [`Self::follow`] last saw, whatever its part's sort point (`point`, the
/// built quad's); with `entry`, answering the sorted list's entry with its
/// own pass ([`SortedEntry`]). The sort key is `−forward · (point − eye) −
/// offset` (`SortKey::new`), so an offset of `distance − forward · (point −
/// eye)` makes it `−distance`: the game's key.
pub struct ViewSorted {
    pub inner: Arc<dyn MaterialPasses>,
    pub point: [f32; 3],
    pub distance: f32,
    pub layer: Option<SortLayer>,
    pub entry: Option<SortedEntry>,
    /// The view's correction, `f32` bits.
    offset: AtomicU32,
    /// Whether the element is queued for the view ([`Self::set_shown`]).
    shown: AtomicBool,
}

impl ViewSorted {
    pub fn new(inner: Arc<dyn MaterialPasses>, point: [f32; 3], distance: f32) -> Self {
        ViewSorted { inner, point, distance, layer: None, entry: None, offset: AtomicU32::new(0f32.to_bits()), shown: AtomicBool::new(true) }
    }

    /// Whether the view queues the element (Reach's patchy fog draws only
    /// where `render_patchy_fog`'s checks pass): while not, no entry is
    /// answered.
    pub fn set_shown(&self, shown: bool) {
        self.shown.store(shown, Ordering::Relaxed);
    }

    /// Sort as the element queued for `view`: `distance` ahead of its eye.
    pub fn follow(&self, view: &View) {
        self.follow_at(view, self.distance);
    }

    /// Sort `distance` ahead of `view`'s eye (an element whose distance is
    /// the view's own: Halo 4's volume fog at its nearest part).
    pub fn follow_at(&self, view: &View, distance: f32) {
        let ahead: f32 = (0..3).map(|k| view.forward[k] * (self.point[k] - view.position[k])).sum();
        self.offset.store((distance - ahead).to_bits(), Ordering::Relaxed);
    }

    fn map(&self, entry: EntryName) -> Option<EntryName> {
        if !self.shown.load(Ordering::Relaxed) {
            return None;
        }
        match self.entry {
            Some(mapping) => mapping.map(entry),
            None => Some(entry),
        }
    }
}

impl MaterialPasses for ViewSorted {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        self.inner.pass(self.map(entry)?, vertex)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.map(entry).map(|e| self.inner.textures(e)).unwrap_or_default()
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        self.map(entry).map(|e| self.inner.uniforms(e)).unwrap_or_default()
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        self.map(entry).is_none_or(|e| self.inner.merges_instances(e))
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        self.inner.draw_block(self.map(entry)?, draw)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id)
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        self.map(entry).map(|e| self.inner.draw_textures(e, draw)).unwrap_or_default()
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        self.map(entry).map(|e| self.inner.draw_uniforms(e, draw)).unwrap_or_default()
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        self.map(entry).map(|e| self.inner.draw_storage(e, draw)).unwrap_or_default()
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        self.inner.blend_constant(self.map(entry)?)
    }

    fn stencil_reference(&self, entry: EntryName) -> Option<u32> {
        self.inner.stencil_reference(self.map(entry)?)
    }

    fn sort_layer(&self) -> SortLayer {
        self.layer.unwrap_or_else(|| self.inner.sort_layer())
    }

    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset() + f32::from_bits(self.offset.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::stages::plain::{MATERIAL, PlainMaterial};

    struct Answers(EntryName);

    impl MaterialPasses for Answers {
        fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
            (entry == self.0).then(|| PlainMaterial::new([1.0; 4]).pass(MATERIAL, vertex)).flatten()
        }
    }

    const SORTED: EntryName = EntryName("sorted");
    const OWN: EntryName = EntryName("own");

    /// The sorted entry draws the inner material's own pass, writing only
    /// its first target; the own entry is answered by nothing, so a stage
    /// left over for it draws the effect no second time. The control, the
    /// bare material, answers its own entry and not the sorted list's.
    #[test]
    fn a_sorted_effect_answers_the_list_and_not_its_own_stage() {
        let inner: Arc<dyn MaterialPasses> = Arc::new(Answers(OWN));
        assert!(inner.pass(OWN, VertexKind::World).is_some() && inner.pass(SORTED, VertexKind::World).is_none(), "the control");
        let sorted = SortedEffect { inner: Arc::clone(&inner), entry: SortedEntry { sorted: SORTED, own: OWN }, written: 1 };
        let pass = sorted.pass(SORTED, VertexKind::World).expect("the list's entry");
        assert_eq!(pass.state.write_mask[0], inner.pass(OWN, VertexKind::World).expect("own").state.write_mask[0]);
        assert!(pass.state.write_mask[1..].iter().all(|&m| m == 0));
        assert!(sorted.pass(OWN, VertexKind::World).is_none(), "not twice");
    }
}
