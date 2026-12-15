//! The preview data a load produces: the renderer-facing geometry, its
//! materials, markers and nodes, and the resolved variants beside it.

use crate::app::model_preview::materials::ResolvedMaterial;
use blam_sim::animations::animation_playback::PreviewAnimationEntry;
use blam_sim::models::models::{LoadedObject, LoadedRenderModel, ModelVariant};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewRegion;

#[allow(unused_imports)]
use blam_sim::models::render_model_markers::{RenderModelPreviewMarker, RenderModelPreviewNode};

pub(super) static NEXT_MODEL_GEOMETRY_ID: AtomicU64 = AtomicU64::new(1);

pub(super) fn model_preview_data(
    source_key: String,
    render_model_path: String,
    preview: LoadedRenderModel,
    variants: Vec<ModelVariant>,
) -> ModelPreviewData {
    ModelPreviewData::of(source_key, LoadedObject::new(render_model_path, preview, variants))
}

#[derive(Clone)]
/// One open tag's preview: the engine's load result ([`LoadedObject`], which
/// it derefs to) and what the preview keeps beside it: the document it was
/// loaded for, the GPU slots' identities, the resolved textures, what its
/// worker read since, and the UI's memos.
pub(in crate::app) struct ModelPreviewData {
    /// What the load produced.
    pub(in crate::app) object: LoadedObject,
    pub(in crate::app) source_key: String,
    /// Monotonic identity of this load of the preview: what the GL slot,
    /// the running effects and the function inputs belong to. Unlike a
    /// pointer, it cannot be accidentally reused after a preview reload. Kept
    /// when collision/physics overlays merge in, so they reset nothing.
    pub(in crate::app) geometry_id: u64,
    /// Identity of the vertices and indices: `geometry_id` when loaded, new
    /// each time overlays merge in, so the slot re-uploads its buffers.
    pub(in crate::app) mesh_id: u64,
    /// Identity of the material list `textures` is resolved against. Set when
    /// the preview loads and kept when collision/physics overlays merge in:
    /// the merge only appends flat-coloured materials after the model's own,
    /// so textures resolved for it (or still resolving) stay right. Keyed to
    /// `geometry_id` instead, every merge threw away a resolve in flight and
    /// re-uploaded textures already on the GPU.
    pub(in crate::app) textures_id: u64,
    /// One entry per `LoadedRenderModel::materials`, once the worker has
    /// resolved them. `None` while that job is still running — the panel shows
    /// its spinner rather than drawing the model untextured, so a model never
    /// appears half-shaded and then changes under the cursor.
    pub(in crate::app) textures: Option<std::sync::Arc<Vec<ResolvedMaterial>>>,
    /// Whether `textures` were resolved with what only Game Shaders draws
    /// (see `resolve_model_textures`). Plain ones stay drawn with Game Shaders
    /// off; turned on, they are resolved again.
    pub(in crate::app) textures_game_shaders: bool,
    /// An opened Halo CE object's own: its functions, what it brings with
    /// it and what it can hold.
    pub(in crate::app) ce: super::ce::object::CeObjectData,
    /// Halo 2 and later units: what they can hold.
    pub(in crate::app) weapons: Option<blam_sim::units::units::UnitWeapons>,
    /// Halo 2 and later units: what they hold.
    pub(in crate::app) attached: Vec<blam_sim::objects::objects::AttachedObject>,
    /// `.model` tags only: the linked animation graph's animation list, once
    /// the worker has read it. `None` elsewhere and before it lands.
    pub(in crate::app) animations: Option<std::sync::Arc<Vec<PreviewAnimationEntry>>>,
    /// The names each object's shaders, lights and effects read
    /// (`frame::shader_input_names`), worked out once for the preview and
    /// textures they were read from rather than on every paint.
    pub(in crate::app::model_preview) shader_inputs: PreviewMemo<Arc<[String]>>,
    /// The Material Editor's list of the preview's shaders, which it and the
    /// frame's highlight ask for on every paint.
    pub(in crate::app::model_preview) editor_materials:
        PreviewMemo<Arc<[super::material_editor::EditorMaterial]>>,
    /// The passes the preview's lights and flares draw through, compiled
    /// once the load has read them (`passes::compile_object_passes`).
    pub(in crate::app::model_preview) passes: Arc<super::passes::ObjectPasses>,
}

impl std::ops::Deref for ModelPreviewData {
    type Target = LoadedObject;

    fn deref(&self) -> &LoadedObject {
        &self.object
    }
}

impl std::ops::DerefMut for ModelPreviewData {
    fn deref_mut(&mut self) -> &mut LoadedObject {
        &mut self.object
    }
}

impl ModelPreviewData {
    /// The preview of `object`, loaded for the document `source_key`:
    /// nothing resolved or read beside it yet, under a new identity.
    pub(in crate::app) fn of(source_key: String, object: LoadedObject) -> Self {
        let geometry_id = NEXT_MODEL_GEOMETRY_ID.fetch_add(1, Ordering::Relaxed);
        Self {
            object,
            source_key,
            geometry_id,
            mesh_id: geometry_id,
            textures_id: geometry_id,
            textures: None,
            textures_game_shaders: false,
            ce: Default::default(),
            weapons: None,
            attached: Vec::new(),
            animations: None,
            shader_inputs: Default::default(),
            editor_materials: Default::default(),
            passes: Default::default(),
        }
    }
}

/// What was worked out from one preview and one set of textures, by object:
/// `frame::shader_input_names`' lists, the Material Editor's materials. Those
/// are immutable behind their `Arc`s, so what was found for them stays right
/// until either is replaced. The memo holds them weakly: that frees nothing
/// it should not keep, yet keeps their allocations from being reused, so a
/// replacement can never pass for what it replaced. A clone of the data
/// shares the memo, and the key keeps one clone from reading another's.
pub(in crate::app::model_preview) struct PreviewMemo<T>(Arc<std::sync::Mutex<Option<PreviewMemoEntries<T>>>>);

impl<T> Clone for PreviewMemo<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Default for PreviewMemo<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

/// The preview and textures the entries were found for, and the entries by
/// object.
struct PreviewMemoEntries<T> {
    preview: std::sync::Weak<LoadedRenderModel>,
    textures: Option<std::sync::Weak<Vec<ResolvedMaterial>>>,
    entries: Vec<(u8, T)>,
}

impl<T> PreviewMemoEntries<T> {
    fn found_for(&self, data: &ModelPreviewData) -> bool {
        std::ptr::eq(self.preview.as_ptr(), Arc::as_ptr(&data.model))
            && match (&self.textures, &data.textures) {
                (None, None) => true,
                (Some(held), Some(textures)) => std::ptr::eq(held.as_ptr(), Arc::as_ptr(textures)),
                _ => false,
            }
    }
}

impl<T: Clone> PreviewMemo<T> {
    /// The entry for `object` of `data`, found by `find` the first time it is
    /// asked for this preview and these textures.
    pub(in crate::app::model_preview) fn get_or_find(
        &self,
        data: &ModelPreviewData,
        object: u8,
        find: impl FnOnce() -> T,
    ) -> T {
        // A poisoned lock only means another paint panicked mid-insert; a
        // stale or partial memo is rebuilt below.
        let mut memo = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !memo.as_ref().is_some_and(|memo| memo.found_for(data)) {
            *memo = Some(PreviewMemoEntries {
                preview: Arc::downgrade(&data.model),
                textures: data.textures.as_ref().map(Arc::downgrade),
                entries: Vec::new(),
            });
        }
        let Some(memo) = memo.as_mut() else {
            return find();
        };
        if let Some((_, found)) = memo.entries.iter().find(|(owner, _)| *owner == object) {
            return found.clone();
        }
        let found = find();
        memo.entries.push((object, found.clone()));
        found
    }
}

impl ModelPreviewData {
    /// The textures, if they were resolved for a preview with `game_shaders`
    /// as it is: ones resolved for Game Shaders serve it off as well.
    pub(in crate::app) fn textures_for(
        &self,
        game_shaders: bool,
    ) -> Option<&std::sync::Arc<Vec<ResolvedMaterial>>> {
        self.textures
            .as_ref()
            .filter(|_| self.textures_game_shaders || !game_shaders)
    }

    /// Take `textures`, resolved for `game_shaders`, unless it holds ones
    /// for Game Shaders and these are plain: off, those draw as plain ones.
    /// Whether it took them. Replacing what the GPU holds under
    /// `textures_id`, they take a new one, so the renderer uploads them.
    pub(in crate::app) fn set_textures(
        &mut self,
        textures: Vec<ResolvedMaterial>,
        game_shaders: bool,
    ) -> bool {
        if self.textures_game_shaders && !game_shaders {
            return false;
        }
        if self.textures.is_some() {
            self.textures_id = NEXT_MODEL_GEOMETRY_ID.fetch_add(1, Ordering::Relaxed);
        }
        self.textures = Some(Arc::new(textures));
        self.textures_game_shaders = game_shaders;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(count: usize) -> Vec<ResolvedMaterial> {
        (0..count).map(|_| ResolvedMaterial::default()).collect()
    }

    /// Plain textures serve the preview only with Game Shaders off; ones for
    /// Game Shaders replace them under a new `textures_id`, so the renderer
    /// uploads them, and plain ones never replace those.
    #[test]
    fn textures_for_game_shaders_replace_plain_ones_and_are_kept_over_them() {
        let mut data = model_preview_data(
            "a.model".to_owned(),
            "a".to_owned(),
            LoadedRenderModel::default(),
            Vec::new(),
        );
        assert!(data.textures_for(false).is_none(), "nothing resolved yet");
        let first = data.textures_id;
        assert!(data.set_textures(resolved(1), false));
        assert_eq!(data.textures_id, first, "the first resolve keeps the load's id");
        assert!(data.textures_for(false).is_some());
        assert!(data.textures_for(true).is_none(), "Game Shaders wait for their own");

        assert!(data.set_textures(resolved(2), true));
        assert_ne!(data.textures_id, first, "replaced, so uploaded again");
        assert_eq!(data.textures_for(true).map(|t| t.len()), Some(2));
        assert_eq!(data.textures_for(false).map(|t| t.len()), Some(2), "and serve off too");

        let kept = data.textures_id;
        assert!(!data.set_textures(resolved(3), false), "plain ones are dropped");
        assert_eq!(data.textures_id, kept);
        assert_eq!(data.textures_for(true).map(|t| t.len()), Some(2));
    }
}
