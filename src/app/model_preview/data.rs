//! The preview data a load produces: the renderer-facing geometry, its
//! materials, markers and nodes, and the resolved variants beside it.

use crate::app::GameId;
use blam_sim::objects::object_functions::ChangeColors;
use crate::app::model_preview::materials::MaterialTextures;
use blam_sim::animations::animation_playback::PreviewAnimationEntry;
use blam_sim::objects::antennas;
use crate::app::model_preview::ce;
use crate::app::model_preview::gen3;
use crate::app::model_preview::h2;
use crate::app::model_preview::h3;
use crate::app::model_preview::h4;
use blam_sim::effects::particles;
use crate::app::model_preview::reach;
use blam_sim::models::models::{
    ModelErrorPrimitive, ModelVariant, RenderModelBatch, RenderModelInstances, RenderModelMaterial,
    RenderModelVertex,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Renderer-facing preview geometry derived from a [`RenderModel`]. Lives in
/// Baboon (not blam-tags) since it is purely a GUI concern.
#[derive(Debug, Clone, Default)]
pub(crate) struct RenderModelPreview {
    /// Halo CE's and Halo 2's levels of detail, and the one drawn.
    pub detail_levels: Option<blam_sim::models::render_model_definitions_dx9::DetailLevels>,
    /// Halo 3's and ODST's LOD render model, which the Other menu's LOD Model
    /// swaps in for the render model.
    pub lod_model: Option<blam_sim::models::model_definitions::StandIn>,
    /// Reach's and Halo 2 Anniversary's imposter, which the Imposter toggle
    /// shows where the model is.
    pub imposter: Option<blam_sim::models::model_definitions::StandIn>,
    /// The game the opened tag is from: the tag's own generation for Halo CE
    /// and Halo 2, else its kit's. None for geometry no game's tag gave.
    pub game: Option<GameId>,
    /// The opened tag's engine generation, which a preview of no game is
    /// drawn by. None for geometry no tag gave.
    pub generation: Option<blam_tags::game::Game>,
    pub regions: Vec<RenderModelPreviewRegion>,
    pub vertices: Vec<RenderModelVertex>,
    pub indices: Vec<u32>,
    pub batches: Vec<RenderModelBatch>,
    /// One entry per `RenderModelBatch::material_index`, naming the
    /// shader tag that batch draws with. Kept as the raw reference rather than
    /// resolved textures: resolving reads other tags off disk, which belongs on
    /// a worker rather than in the geometry walk.
    pub materials: Vec<RenderModelMaterial>,
    pub markers: Vec<RenderModelPreviewMarker>,
    /// The render model's skeleton, for animation playback. Empty on derived
    /// previews (collision, physics, BSPs, particles), which cannot animate.
    pub nodes: Vec<RenderModelPreviewNode>,
    /// Import-tool diagnostics carried by render, collision, and physics
    /// tags. They stay separate from draw batches so the UI can paint them as
    /// an always-legible overlay and attach hover text to each primitive.
    pub errors: Vec<ModelErrorPrimitive>,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    /// Where a held weapon pulls the unit's hands, in every game that holds
    /// weapons.
    pub weapon_ik: Vec<blam_sim::animations::animation_ik::weapon::WeaponIk>,
    /// The physics model's joint limits, which posing by hand keeps to.
    pub joint_limits: Vec<blam_sim::animations::animation_pose_solver::JointLimit>,
    pub particles: Vec<Arc<particles::ParticleSystem>>,
    pub cloth: Vec<blam_sim::objects::cloth::ClothAt>,
    pub instances: RenderModelInstances,
    /// Antennas, on the markers of the opened object.
    pub antennas: Vec<antennas::Antenna>,
    /// An opened decorator set, whose placements its batches bake.
    pub decorators: Option<Arc<super::decorators::DecoratorSet>>,
    /// A Halo 2 decorator set's or Halo CE detail object collection's
    /// placements, a vertex each beside `vertices`, for their vertex
    /// shaders; empty for anything else.
    pub decorator_stream: Vec<blam_sim::models::render_models_dx9::DecoratorStreamVertex>,
    /// Halo 2's own features.
    pub h2: h2::H2Features,
    /// What more than one gen3 game shares.
    pub gen3: gen3::Gen3Features,
    /// Halo 3's and ODST's own features.
    pub h3: h3::H3Features,
    /// Reach's own features.
    pub reach: reach::ReachFeatures,
    /// Halo 4's own features.
    pub h4: h4::H4Features,
    /// Halo CE's own features. Last, as its fields were: the load gate's
    /// lines for a group read as if its fields were inline here.
    pub ce: ce::CeFeatures,
}

#[allow(unused_imports)]
use blam_sim::models::render_model_markers::RenderModelPreviewRegion;

#[allow(unused_imports)]
use blam_sim::models::render_model_markers::{RenderModelPreviewMarker, RenderModelPreviewNode};

pub(super) static NEXT_MODEL_GEOMETRY_ID: AtomicU64 = AtomicU64::new(1);

pub(super) fn model_preview_data(
    source_key: String,
    render_model_path: String,
    preview: RenderModelPreview,
    variants: Vec<ModelVariant>,
) -> ModelPreviewData {
    let geometry_id = NEXT_MODEL_GEOMETRY_ID.fetch_add(1, Ordering::Relaxed);
    ModelPreviewData {
        source_key,
        render_model_path,
        preview: Arc::new(preview),
        geometry_id,
        mesh_id: geometry_id,
        textures_id: geometry_id,
        textures: None,
        textures_game_shaders: false,
        variants,
        default_variant: None,
        change_colors: Default::default(),
        ce: Default::default(),
        object_functions: None,
        shield: None,
        weapons: None,
        attached: Vec::new(),
        scenario_bsps: Vec::new(),
        animations: None,
        notes: Vec::new(),
        shader_inputs: Default::default(),
        editor_materials: Default::default(),
        passes: Default::default(),
    }
}

#[derive(Clone)]
/// Source geometry and resolved variants used by the shared GPU renderer.
pub(in crate::app) struct ModelPreviewData {
    pub(in crate::app) source_key: String,
    pub(in crate::app) render_model_path: String,
    /// Shared so the deferred Glow callback can retain the immutable source
    /// geometry without cloning dense vertex/index buffers every frame.
    pub(in crate::app) preview: std::sync::Arc<RenderModelPreview>,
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
    /// One entry per `RenderModelPreview::materials`, once the worker has
    /// resolved them. `None` while that job is still running — the panel shows
    /// its spinner rather than drawing the model untextured, so a model never
    /// appears half-shaded and then changes under the cursor.
    pub(in crate::app) textures: Option<std::sync::Arc<Vec<MaterialTextures>>>,
    /// Whether `textures` were resolved with what only Game Shaders draws
    /// (see `resolve_model_textures`). Plain ones stay drawn with Game Shaders
    /// off; turned on, they are resolved again.
    pub(in crate::app) textures_game_shaders: bool,
    pub(in crate::app) variants: Vec<ModelVariant>,
    /// The variant an object tag starts in, when it names one.
    pub(in crate::app) default_variant: Option<String>,
    /// The object beside this model's change colors; empty otherwise.
    pub(in crate::app) change_colors: ChangeColors,
    /// An opened Halo CE object's own: its functions, what it brings with
    /// it and what it can hold.
    pub(in crate::app) ce: super::ce::object::CeObjectData,
    /// Halo 2 and later: the functions of an opened object.
    pub(in crate::app) object_functions: Option<blam_sim::objects::object_functions::ObjectFunctions>,
    /// Halo 3 and ODST: what the object's model says of its shield, which a
    /// play of its shield effects runs (`functions::shield`).
    pub(in crate::app) shield: Option<blam_sim::objects::object_functions::ShieldRules>,
    /// Halo 2 and later units: what they can hold.
    pub(in crate::app) weapons: Option<super::weapons::UnitWeapons>,
    /// Halo 2 and later units: what they hold.
    pub(in crate::app) attached: Vec<super::weapons::attached::AttachedObject>,
    /// Scenario tags only: the `structure bsps` block's references (one per
    /// element, `None` where the reference is empty), driving the per-BSP
    /// checkbox list. Empty for every other tag group.
    pub(in crate::app) scenario_bsps: Vec<Option<String>>,
    /// `.model` tags only: the linked animation graph's animation list, once
    /// the worker has read it. `None` elsewhere and before it lands.
    pub(in crate::app) animations: Option<std::sync::Arc<Vec<PreviewAnimationEntry>>>,
    /// What the preview shows without, and why: a feature whose tags would
    /// not read, a weapon that would not attach. The geometry is still there.
    pub(in crate::app) notes: Vec<String>,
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
    preview: std::sync::Weak<RenderModelPreview>,
    textures: Option<std::sync::Weak<Vec<MaterialTextures>>>,
    entries: Vec<(u8, T)>,
}

impl<T> PreviewMemoEntries<T> {
    fn found_for(&self, data: &ModelPreviewData) -> bool {
        std::ptr::eq(self.preview.as_ptr(), Arc::as_ptr(&data.preview))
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
                preview: Arc::downgrade(&data.preview),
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
    ) -> Option<&std::sync::Arc<Vec<MaterialTextures>>> {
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
        textures: Vec<MaterialTextures>,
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

    fn resolved(count: usize) -> Vec<MaterialTextures> {
        (0..count).map(|_| MaterialTextures::default()).collect()
    }

    /// Plain textures serve the preview only with Game Shaders off; ones for
    /// Game Shaders replace them under a new `textures_id`, so the renderer
    /// uploads them, and plain ones never replace those.
    #[test]
    fn textures_for_game_shaders_replace_plain_ones_and_are_kept_over_them() {
        let mut data = model_preview_data(
            "a.model".to_owned(),
            "a".to_owned(),
            RenderModelPreview::default(),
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
