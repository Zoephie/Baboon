//! Laying an opened decorator set out again: what a change of layout redoes,
//! from the placements to the upload. The set as one model is the engine's
//! (`blam_sim::decorators::decorator_set_model`).

use crate::app::model_preview::data::{ModelPreviewData, NEXT_MODEL_GEOMETRY_ID};
use blam_sim::decorators::decorator_set_model::bake_placements;
use blam_sim::decorators::decorators_halo2::geometry::bake_halo_2;
use blam_sim::models::models::LoadedRenderModel;
use blam_sim::structures::structure_detail_objects_halo1::bake_halo_ce;
use super::DecoratorSet;
use super::scatter_halo_ce;
use super::scatter_halo_2;
use super::{Layout, scatter};
use std::sync::Arc;

/// What a change of layout has to redo, from the least to the most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Redo {
    /// Only what the draw reads (the fade, the sway, a level the bake does
    /// not use): the set's layout is updated and the geometry kept.
    Draw,
    /// The instances' light, which Game Shaders packs on upload: the
    /// geometry is kept, and uploaded again (`mesh_id` is new).
    Pack,
    /// The baked model, from the placements already laid.
    Bake,
    /// The placements scattered anew, then baked.
    Scatter,
}

/// What laying `set` out as `layout` has to redo. Size, count and seed lay
/// other placements; Halo CE's scatter also colours each instance by the
/// light. Halo 2's bake lights its records; Game Shaders' instances take the
/// light when packed; the other games' bake draws the shown level.
fn redo(set: &DecoratorSet, layout: Layout) -> Redo {
    let old = set.layout;
    let light = old.light != layout.light;
    if old.size != layout.size
        || old.count != layout.count
        || old.seed != layout.seed
        || (set.halo_ce.is_some() && light)
    {
        Redo::Scatter
    } else if set.halo2.is_some() {
        if light { Redo::Bake } else { Redo::Draw }
    } else if set.halo_ce.is_some() {
        Redo::Draw
    } else if set.shown_level() != layout.level.min(set.level_count() - 1) {
        Redo::Bake
    } else if light {
        Redo::Pack
    } else {
        Redo::Draw
    }
}

/// `data`'s set laid out again as `layout` asks, if it was laid out
/// otherwise, redoing only what the change needs: a new size, count or seed
/// scatters the placements anew and bakes them, the geometry uploaded again
/// (`mesh_id` is new); a draw setting such as the fade or the sway keeps the
/// geometry and its `mesh_id`, so nothing is uploaded and the wind runs on.
/// The textures are kept either way (`textures_id` stays).
pub(in crate::app::model_preview) fn relayout(data: &mut ModelPreviewData, layout: Layout) {
    let Some(set) = data
        .preview
        .decorators
        .as_ref()
        .filter(|set| set.layout != layout)
    else {
        return;
    };
    let redo = redo(set, layout);
    if matches!(redo, Redo::Draw | Redo::Pack) {
        let mut set = (**set).clone();
        set.layout = layout;
        Arc::make_mut(&mut data.preview).decorators = Some(Arc::new(set));
        if redo == Redo::Pack {
            data.mesh_id = NEXT_MODEL_GEOMETRY_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        return;
    }
    let mut set = (**set).clone();
    set.layout = layout;
    let material = data.preview.materials.first().cloned();
    let preview = if let Some(halo2) = set.halo2.take() {
        let halo2 = if redo == Redo::Scatter {
            let mut halo2 = (*halo2).clone();
            halo2.records = scatter_halo_2(&halo2, layout);
            Arc::new(halo2)
        } else {
            halo2
        };
        let preview = bake_halo_2(&halo2, layout.light);
        set.halo2 = Some(halo2);
        preview
    } else if let Some(collection) = set.halo_ce.take() {
        let Some(material) = material else {
            return;
        };
        let mut collection = (*collection).clone();
        collection.instances = scatter_halo_ce(&collection, layout);
        let preview = bake_halo_ce(&collection, material);
        set.halo_ce = Some(Arc::new(collection));
        preview
    } else {
        let Some(material) = material else {
            return;
        };
        if redo == Redo::Scatter {
            set.placements = scatter(&set, layout);
        }
        bake_placements(&set, material)
    };
    finish_relayout(data, set, preview);
}

/// `preview`, baked from `set`, made `data`'s, as a new geometry.
fn finish_relayout(data: &mut ModelPreviewData, set: DecoratorSet, mut preview: LoadedRenderModel) {
    preview.game = data.preview.game;
    preview.generation = data.preview.generation;
    preview.decorators = Some(Arc::new(set));
    data.preview = Arc::new(preview);
    data.mesh_id = NEXT_MODEL_GEOMETRY_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use crate::app::model_preview::data::model_preview_data;
    use crate::app::model_preview::decorators::{DecoratorType, Placement};
    use super::*;
    use blam_sim::models::models::RenderModelMaterial;

    /// A Game Shaders set of one type, with one placement and its material.
    fn gen3_data() -> ModelPreviewData {
        let set = DecoratorSet {
            types: vec![DecoratorType {
                scale: [1.0, 1.0],
                ..Default::default()
            }],
            meshes: vec![Default::default()].into(),
            placements: vec![Placement {
                type_index: 0,
                position: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
                motion: 0.0,
                tint: [1.0; 3],
                ground_tint: 1.0,
            }],
            ..Default::default()
        };
        let preview = LoadedRenderModel {
            materials: vec![RenderModelMaterial::default()],
            decorators: Some(Arc::new(set)),
            ..Default::default()
        };
        model_preview_data(String::new(), String::new(), preview, Vec::new())
    }

    /// Ticking the fade or the sway changes only what the draw reads: the
    /// placements, the geometry and its `mesh_id` stay, so nothing is
    /// uploaded again and the wind is not reset. The light is packed into
    /// the instances, so it uploads again without a new scatter; a new seed
    /// scatters anew.
    #[test]
    fn a_draw_setting_keeps_the_geometry_and_a_new_seed_lays_it_again() {
        let mut data = gen3_data();
        let mesh = data.mesh_id;
        let placements = data.preview.decorators.as_ref().unwrap().placements.clone();
        let mut layout = data.preview.decorators.as_ref().unwrap().layout;
        layout.fade = !layout.fade;
        layout.sway = !layout.sway;
        relayout(&mut data, layout);
        let set = data.preview.decorators.as_ref().unwrap();
        assert_eq!(set.layout, layout, "the draw settings are the set's");
        assert_eq!(data.mesh_id, mesh, "a draw setting uploads nothing");
        assert_eq!(set.placements, placements, "a draw setting scatters nothing");

        layout.light = 0.5;
        relayout(&mut data, layout);
        let set = data.preview.decorators.as_ref().unwrap();
        assert_ne!(data.mesh_id, mesh, "the light is packed on upload");
        assert_eq!(set.placements, placements, "the light scatters nothing");

        let packed = data.mesh_id;
        layout.seed += 1;
        relayout(&mut data, layout);
        assert_ne!(data.mesh_id, packed, "a new seed lays the patch again");
        assert_ne!(
            data.preview.decorators.as_ref().unwrap().placements,
            placements,
            "a new seed scatters anew"
        );
    }
}
