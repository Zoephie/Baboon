//! A cloth sheet as preview geometry: its vertices appended to the model's,
//! and the cloth-only view.

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::object_block;
#[allow(unused_imports)]
use crate::app::model_preview::common::geometry::{Overflow, VertexBase};
#[allow(unused_imports)]
use blam_sim::render::render_view::posed_on;
#[allow(unused_imports)]
use blam_sim::effects::effects::marker_name;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::MarkerFrame;
#[allow(unused_imports)]
use blam_sim::math::real_math::cross;
#[allow(unused_imports)]
use blam_sim::math::real_math::dot;
#[allow(unused_imports)]
use blam_sim::math::real_math::minus;
#[allow(unused_imports)]
use blam_sim::math::real_math::unit_or_unchanged;
#[allow(unused_imports)]
use blam_sim::math::random_math::lcg_step;
#[allow(unused_imports)]
use crate::app::model_preview::cloth::rules::*;
#[allow(unused_imports)]
use crate::app::model_preview::cloth::wind::*;
#[allow(unused_imports)]
use crate::app::model_preview::cloth::links::*;
#[allow(unused_imports)]
use crate::app::model_preview::cloth::read::*;
#[allow(unused_imports)]
use crate::app::model_preview::cloth::sim::*;

use crate::app::model_preview::data::ModelPreviewLayer;
use crate::app::model_preview::data::RenderModelPreview;
use crate::app::model_preview::data::RenderModelPreviewBatch;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use crate::app::model_preview::data::RenderModelPreviewMaterial;
use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
use crate::app::model_preview::data::RenderModelPreviewVertex;
use blam_sim::objects::cloth::rules::ClothGame;
use blam_sim::objects::cloth::rules::ClothSheetBasis;
use super::*;

/// `cloth_render_opaque`'s mesh: both sides, to be written over each frame.
pub(super) fn sheet_vertices(uvs: &[[f32; 2]], game: ClothGame) -> Vec<RenderModelPreviewVertex> {
    [1.0, -1.0]
        .iter()
        .flat_map(|side| {
            let (tangent, binormal) = match game.rules().sheet_basis {
                ClothSheetBasis::TurnsOver => ([1.0 * side, 0.0, 0.0], [0.0, 0.0, 1.0 * side]),
                ClothSheetBasis::BinormalTurns => ([1.0, 0.0, 0.0], [0.0, *side, 0.0]),
                ClothSheetBasis::RestNormal => ([1.0, 0.0, 0.0], forward_binormal([0.0, 1.0, 0.0])),
            };
            uvs.iter().map(move |uv| RenderModelPreviewVertex {
                texcoord: *uv,
                tangent,
                binormal,
                ..Default::default()
            })
        })
        .collect()
}

/// An object's cloth, added to its model as a mesh of its own, drawn with the
/// tag's shader from the first active permutation of a region of its own.
/// `center` is the middle of the object's bounding sphere, in its own space,
/// where Reach starts a sheet; the other games start one at its first pin.
pub(in crate::app::model_preview) fn read_cloth<
    F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
>(
    cx: &crate::app::model_preview::load::LoadCx<'_, F>,
    preview: &mut RenderModelPreview,
    game: ClothGame,
    center: [f32; 3],
) {
    let crate::app::model_preview::load::LoadCx {
        reader,
        object,
        owner,
        markers,
        frame,
        ..
    } = *cx;
    for path in cloth_tags(object) {
        let Ok(tag) = reader.load(&path, "cloth", *b"clwd") else {
            continue;
        };
        let root = tag.root();
        let Some((shader_group, shader_path)) = root.read_tag_ref_with_group("Shader") else {
            continue;
        };
        let Some((mut cloth, uvs, under)) = read_cloth_tag(root, markers, &frame, game, center)
        else {
            continue;
        };
        cloth.first_vertex = preview.vertices.len();
        let sheet = sheet_vertices(&uvs, game);
        let Some(base) = VertexBase::of(cloth.first_vertex, sheet.len(), Overflow::RefusesAppend)
        else {
            continue;
        };
        let count = cloth.places.len() as u32;
        let index_start = preview.indices.len() as u32;
        preview.vertices.extend(sheet);
        // The sides face apart, as `cloth_render_opaque`'s cull modes have it.
        preview
            .indices
            .extend(cloth.indices.iter().map(|index| base.offset(*index as u32)));
        preview
            .indices
            .extend(cloth.indices.as_chunks::<3>().0.iter().rev().flat_map(|triangle| {
                [triangle[2], triangle[1], triangle[0]]
                    .map(|index| base.offset(index as u32) + count)
            }));
        let name = cloth_region_name(&path, game);
        preview.materials.push(RenderModelPreviewMaterial {
            shader_path,
            shader_group,
            object: owner,
            ..Default::default()
        });
        // On the opened object it follows the region of the marker it hangs
        // from; an attached object's regions are renamed when it is merged.
        let (name, permutation) = match under.filter(|_| owner == 0) {
            Some(under) => under,
            None => {
                let permutation = "cloth".to_owned();
                preview.regions.push(RenderModelPreviewRegion {
                    name: name.clone(),
                    permutations: vec![permutation.clone()],
                });
                (name, permutation)
            }
        };
        preview.batches.push(RenderModelPreviewBatch {
            region_name: name,
            permutation_name: permutation,
            material_index: (preview.materials.len() - 1) as u16,
            index_start,
            index_count: cloth.indices.len() as u32 * 2,
            flat_color: None,
            layer: ModelPreviewLayer::Render,
            outline: Default::default(),
            sort_position: None,
        });
        // The games' per-vertex streams stay parallel to the vertices.
        crate::app::model_preview::load::pad_vertex_streams(preview, cloth.places.len() * 2);
        preview.cloth.push(cloth);
    }
}

/// The cloth of `preview` alone, as a model of its own for a level's
/// placements (each placement steps its own sheet in a mesh of its own):
/// the sheets' vertices, settled at rest ([`super::ClothField::advance`]
/// from a fresh field, unposed), their batches under one region `cloth`
/// of one permutation `cloth`, their materials, and the sheets rebased.
/// Two vertices no index draws close the bounds about where a sheet can
/// swing (its rest place, a sheet's size each way), which a level culls
/// and a posed build measures by. `None` without cloth.
pub(crate) fn cloth_only_preview(preview: &RenderModelPreview) -> Option<RenderModelPreview> {
    if preview.cloth.is_empty() {
        return None;
    }
    let mut out = RenderModelPreview {
        game: preview.game,
        generation: preview.generation,
        regions: vec![RenderModelPreviewRegion { name: CLOTH_ONLY_REGION.to_owned(), permutations: vec![CLOTH_ONLY_REGION.to_owned()] }],
        ..Default::default()
    };
    for cloth in &preview.cloth {
        let (first, count) = cloth.vertex_range();
        let Some(sheet) = preview.vertices.get(first..first + count) else { continue };
        let base = out.vertices.len();
        out.vertices.extend_from_slice(sheet);
        let on_sheet = |vertex: u32| (first..first + count).contains(&(vertex as usize));
        for batch in &preview.batches {
            let start = batch.index_start as usize;
            let Some(indices) = preview.indices.get(start..start + batch.index_count as usize) else { continue };
            if !indices.first().is_some_and(|&vertex| on_sheet(vertex)) {
                continue;
            }
            let Some(material) = preview.materials.get(usize::from(batch.material_index)) else { continue };
            let index_start = out.indices.len() as u32;
            out.indices.extend(indices.iter().map(|&vertex| (vertex as usize - first + base) as u32));
            out.materials.push(material.clone());
            out.batches.push(RenderModelPreviewBatch {
                region_name: CLOTH_ONLY_REGION.to_owned(),
                permutation_name: CLOTH_ONLY_REGION.to_owned(),
                material_index: (out.materials.len() - 1) as u16,
                index_start,
                index_count: indices.len() as u32,
                ..batch.clone()
            });
        }
        out.cloth.push(ClothAt { first_vertex: base, ..cloth.clone() });
    }
    if out.batches.is_empty() {
        return None;
    }
    // At rest, as a new sheet settles before it is seen.
    let mut field = blam_sim::objects::cloth::ClothField::default();
    for (first, moved) in field.advance(&out.cloth, None, 0.0, 0) {
        for (vertex, (place, normal, binormal)) in out.vertices[first..].iter_mut().zip(moved) {
            vertex.position = place;
            vertex.normal = normal;
            if let Some(binormal) = binormal {
                vertex.binormal = binormal;
            }
        }
    }
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for vertex in &out.vertices {
        for axis in 0..3 {
            low[axis] = low[axis].min(vertex.position[axis]);
            high[axis] = high[axis].max(vertex.position[axis]);
        }
    }
    let reach = out
        .cloth
        .iter()
        .map(|cloth| {
            let (mut a, mut b) = ([f32::MAX; 3], [f32::MIN; 3]);
            for place in &cloth.places {
                for axis in 0..3 {
                    a[axis] = a[axis].min(place[axis]);
                    b[axis] = b[axis].max(place[axis]);
                }
            }
            (0..3).map(|axis| (b[axis] - a[axis]).max(0.0)).fold(0.0, f32::max)
        })
        .fold(0.0, f32::max);
    let low: [f32; 3] = std::array::from_fn(|axis| low[axis] - reach);
    let high: [f32; 3] = std::array::from_fn(|axis| high[axis] + reach);
    for corner in [low, high] {
        out.vertices.push(RenderModelPreviewVertex { position: corner, ..Default::default() });
    }
    (out.bounds_min, out.bounds_max) = (low, high);
    Some(out)
}

/// The one region and permutation of [`cloth_only_preview`]'s model.
pub(crate) const CLOTH_ONLY_REGION: &str = "cloth";
