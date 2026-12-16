//! Baboon as blam-render's host (`blam_render::host::RenderHost`, handed to
//! the renderer as [`render_host`]): loads read
//! through the tag store's instance table (open documents and all) with the
//! preview's rules; objects load as the object view loads them (materials
//! resolve as the renderer resolves them); Halo 2 objects pose at rest
//! through the preview's player.

use std::any::Any;
use std::path::Path;
use std::sync::Arc;

use blam_render::host::{RenderHost, RestSkinning};
use blam_sim::game::game_rules_gen3::Gen3Rules;
use blam_sim::models::models::{LoadedObject, RenderModelVertex};
use blam_sim::objects::object_rest_pose_halo2::{GroundRay, Halo2RestPose};
use blam_sim::tag_files::BackendTags;
use blam_sim::tag_files::object_load::{HostObject, ObjectLoadSettings};
use blam_sim::tag_files::tag_loader::TagLoader;
use blam_sim::tag_files::tag_reads::TagReads;
use blam_tags::TagFile;
use blam_tags::text::TagNameIndex;

use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::load::PreviewLoadSettings;
use crate::app::model_preview::state::ModelPreviewState;
use crate::core::game::GameId;
use crate::core::source::{TagEntry, TagSource};

/// Baboon as blam-render's host: the handle every load and draw Baboon
/// starts passes to the renderer.
pub(in crate::app) fn render_host() -> blam_render::host::Host {
    blam_render::host::Host::new(BaboonRenderHost)
}

struct BaboonRenderHost;

/// A preview the object view loaded, as blam-render holds it.
struct PreviewObject(ModelPreviewData);

impl HostObject for PreviewObject {
    fn object(&self) -> &LoadedObject {
        &self.0.object
    }

    fn geometry_id(&self) -> u64 {
        self.0.geometry_id
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn preview_of(object: &dyn HostObject) -> Result<&ModelPreviewData, String> {
    object.as_any().downcast_ref::<PreviewObject>().map(|preview| &preview.0).ok_or_else(|| "not an object Baboon loaded".to_owned())
}

/// A player state showing `data` in `variant`.
fn state_in(data: &ModelPreviewData, variant: Option<usize>) -> ModelPreviewState {
    let mut state = ModelPreviewState::default();
    crate::app::model_preview::selection::reset_model_preview_selection(&mut state, data, variant);
    state
}

/// Tags as the export reads them (open documents first), the bundled
/// definitions.
impl TagReads for BaboonRenderHost {
    fn read_tag(&self, source: &TagSource, reference: &str, extension: &str, group: [u8; 4]) -> anyhow::Result<TagFile> {
        crate::app::export::load_referenced_tag_from_source(source, reference, extension, group)
    }

    fn definitions_root(&self) -> std::path::PathBuf {
        crate::core::bundled::locate_definitions_root()
    }
}

impl RenderHost for BaboonRenderHost {
    /// The tag store's shared parse: the renderer's bitmap reads share it.
    fn read_shared_tag(&self, source: &TagSource, reference: &str, extension: &str, group: [u8; 4]) -> Result<Arc<TagFile>, String> {
        crate::app::export::load_referenced_tag_shared(source, reference, extension, group).map_err(|error| format!("{error:#}"))
    }

    fn loader(&self, source: &TagSource, game_shaders: bool) -> TagLoader {
        TagLoader::new(
            Arc::new(source.clone()),
            crate::core::game_cache::bundled_definitions_root(),
            &super::rules(source.game()).sim,
            game_shaders,
        )
        .with_instances(crate::core::source::store::instances().clone(), crate::core::source::store::current)
    }

    fn gen3_rules(&self, game: Option<GameId>) -> Gen3Rules {
        super::rules(game).gen3
    }

    fn loose_tags(&self, tags: &Path, game: GameId, definitions: &Path) -> BackendTags {
        crate::core::source::store::loose_tags(tags, game, definitions)
    }

    fn source_tags(&self, source: TagSource, game: GameId, definitions: &Path) -> BackendTags {
        crate::core::source::store::source_tags(source, game, definitions)
    }

    fn load_object(
        &self,
        tag: &TagFile,
        entry: &TagEntry,
        names: &TagNameIndex,
        source: &TagSource,
        settings: &ObjectLoadSettings,
    ) -> Result<Arc<dyn HostObject>, String> {
        let settings = PreviewLoadSettings {
            game_shaders: settings.game_shaders,
            kit_root: settings.kit_root.clone(),
            variant_children: settings.variant_children.clone(),
            ..PreviewLoadSettings::default()
        };
        let data = super::load_model_preview(tag, entry, names, Some(source), &settings)?;
        Ok(Arc::new(PreviewObject(data)))
    }

    fn rest_skinning(
        &self,
        source: &TagSource,
        entry: &TagEntry,
        tag: &TagFile,
        object: &dyn HostObject,
        variant: Option<usize>,
        rest: &Halo2RestPose,
    ) -> Result<RestSkinning, String> {
        use crate::app::model_preview::next::games::halo2::rest_pose::rest_skinning;
        let data = preview_of(object)?;
        let mut state = state_in(data, variant);
        rest_skinning(source, entry, tag, data, &mut state, rest).map(|skinning| RestSkinning { rows: skinning.rows, clip: skinning.clip, frame: skinning.frame })
    }

    fn vehicle_rest_skinning(
        &self,
        source: &TagSource,
        entry: &TagEntry,
        tag: &TagFile,
        object: &dyn HostObject,
        variant: Option<usize>,
        rest: &Halo2RestPose,
        transform: &[f32; 12],
        ground: &mut dyn FnMut([f32; 3], [f32; 3]) -> GroundRay,
    ) -> Result<RestSkinning, String> {
        use crate::app::model_preview::next::games::halo2::rest_pose::vehicle_rest_skinning;
        let data = preview_of(object)?;
        let mut state = state_in(data, variant);
        vehicle_rest_skinning(source, entry, tag, data, &mut state, rest, transform, ground)
            .map(|skinning| RestSkinning { rows: skinning.rows, clip: skinning.clip, frame: skinning.frame })
    }

    fn list_model_animations(&self, source: &TagSource, entry: &TagEntry) -> Result<Vec<blam_sim::animations::animation_playback::PreviewAnimationEntry>, String> {
        crate::app::model_preview::animation::list_model_animations(source, entry)
    }

    fn decode_held_animation(
        &self,
        source: &TagSource,
        entry: &TagEntry,
        index: usize,
        layers: &[blam_sim::units::unit_animation::PoseLayer],
    ) -> Result<blam_sim::animations::animation_pose::DecodedAnimationPose, String> {
        crate::app::model_preview::animation::decode_held_animation(source, entry, index, layers)
    }

    fn decode_overlays_at_rest(
        &self,
        source: &TagSource,
        entry: &TagEntry,
        overlays: &[(usize, f32)],
    ) -> Result<blam_sim::animations::animation_pose::DecodedAnimationPose, String> {
        use crate::app::model_preview::animation::RestOverlay;
        let overlays: Vec<RestOverlay> = overlays.iter().map(|&(animation_index, ratio)| RestOverlay { animation_index, ratio }).collect();
        crate::app::model_preview::animation::decode_overlays_at_rest(source, entry, &overlays)
    }

    fn lay_overlay_frame(
        &self,
        source: &TagSource,
        entry: &TagEntry,
        index: usize,
        frame: usize,
        skeleton_names: &[String],
        frames: &mut [Vec<blam_sim::animations::animation_pose::PreviewNodeTransform>],
    ) -> Result<(), String> {
        crate::app::model_preview::animation::lay_overlay_frame(source, entry, index, frame, skeleton_names, frames)
    }

    fn next_geometry_id(&self) -> u64 {
        crate::app::model_preview::data::NEXT_MODEL_GEOMETRY_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    fn visible_batches(&self, object: &dyn HostObject, variant: Option<usize>) -> Vec<usize> {
        let Ok(data) = preview_of(object) else { return Vec::new() };
        crate::app::model_preview::frame::visible_batch_indices(&data.model, &state_in(data, variant))
    }

    fn skin_vertices(&self, vertices: &[RenderModelVertex], rows: &[[f32; 4]]) -> (Vec<RenderModelVertex>, [f32; 3], [f32; 3]) {
        crate::app::model_preview::next::games::halo2::rest_pose::skin_vertices(vertices, rows)
    }
}
