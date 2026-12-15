//! Every placement's mesh copied into one model: what Solid and Textured
//! draw, which have no instancing (their program falls back as far as GLSL
//! 1.20). Game Shaders draws the placements instanced instead.

use crate::app::model_preview::common::geometry::{Overflow, VertexBase, expand_preview_bounds_local};
use crate::app::model_preview::data::{ModelPreviewData, NEXT_MODEL_GEOMETRY_ID};
use crate::app::model_preview::data::RenderModelPreview;
use crate::app::model_preview::data::RenderModelPreviewBatch;
use crate::app::model_preview::data::RenderModelPreviewMaterial;
use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
use crate::app::model_preview::data::RenderModelPreviewVertex;
use super::DecoratorSet;
use super::halo_ce::{bake_halo_ce, scatter_halo_ce};
use super::halo2::{bake_halo_2, scatter_halo_2};
use super::layout::rotate;
use super::layout::{Layout, scatter};
use std::sync::Arc;

/// Each type's one permutation: a type is a region of its own, so every type
/// shows at once, as a model shows a permutation of each region.
pub(crate) const PERMUTATION: &str = "default";

/// `set`'s placements as a model: a region and batch per type, drawn with the set's
/// texture (`material`). A two-sided set also draws each triangle's back,
/// facing the other way, since the preview culls by its view settings
/// rather than by material.
pub(in crate::app::model_preview) fn bake_placements(
    set: &DecoratorSet,
    material: RenderModelPreviewMaterial,
) -> RenderModelPreview {
    let mut preview = RenderModelPreview {
        bounds_min: [f32::INFINITY; 3],
        bounds_max: [f32::NEG_INFINITY; 3],
        materials: vec![material],
        ..Default::default()
    };
    let meshes = set.level_meshes(set.shown_level()).unwrap_or(&set.meshes);
    for (type_index, (kind, mesh)) in set.types.iter().zip(meshes).enumerate() {
        let name = type_name(type_index, &kind.mesh_name);
        preview.regions.push(RenderModelPreviewRegion {
            name: name.clone(),
            permutations: vec![PERMUTATION.to_owned()],
        });
        let index_start = preview.indices.len() as u32;
        for placement in set
            .placements
            .iter()
            .filter(|placement| placement.type_index == type_index)
        {
            let Some(base) = VertexBase::of(
                preview.vertices.len(),
                mesh.positions.len() * 2,
                Overflow::RefusesAppend,
            ) else {
                break;
            };
            let sides: &[f32] = if set.two_sided { &[1.0, -1.0] } else { &[1.0] };
            for (side, facing) in sides.iter().enumerate() {
                let first = (side * mesh.positions.len()) as u32;
                for ((position, normal), texcoord) in mesh
                    .positions
                    .iter()
                    .zip(&mesh.normals)
                    .zip(&mesh.texcoords)
                {
                    let turned = rotate(
                        placement.rotation,
                        position.map(|value| value * placement.scale),
                    );
                    let position: [f32; 3] =
                        std::array::from_fn(|axis| placement.position[axis] + turned[axis]);
                    expand_preview_bounds_local(
                        &mut preview.bounds_min,
                        &mut preview.bounds_max,
                        position,
                    );
                    preview.vertices.push(RenderModelPreviewVertex {
                        position,
                        normal: rotate(placement.rotation, *normal).map(|value| value * facing),
                        texcoord: *texcoord,
                        ..Default::default()
                    });
                }
                for triangle in mesh.indices.as_chunks::<3>().0.iter() {
                    let corners = triangle.iter().map(|&index| base.offset(first + index));
                    if *facing > 0.0 {
                        preview.indices.extend(corners);
                    } else {
                        preview.indices.extend(corners.rev());
                    }
                }
            }
        }
        let index_count = preview.indices.len() as u32 - index_start;
        if index_count > 0 {
            preview.batches.push(RenderModelPreviewBatch {
                region_name: name,
                permutation_name: PERMUTATION.to_owned(),
                material_index: 0,
                index_start,
                index_count,
                ..Default::default()
            });
        }
    }
    preview
}

/// A type as the sidebar lists it: its mesh's name, numbered, as two types
/// may draw the same mesh.
pub(crate) fn type_name(type_index: usize, mesh_name: &str) -> String {
    if mesh_name.is_empty() {
        format!("{type_index}")
    } else {
        format!("{type_index}: {mesh_name}")
    }
}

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
fn finish_relayout(data: &mut ModelPreviewData, set: DecoratorSet, mut preview: RenderModelPreview) {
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
        let preview = RenderModelPreview {
            materials: vec![RenderModelPreviewMaterial::default()],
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
