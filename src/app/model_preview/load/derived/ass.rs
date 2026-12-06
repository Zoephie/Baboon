//! ASS scenes as preview geometry: one region per layer, instances placed.

use crate::app::model_preview::data::{
    RenderModelPreview, RenderModelPreviewBatch, RenderModelPreviewMaterial,
    RenderModelPreviewVertex,
};
use super::{
    COLLISION_COLOR, COLLISION_REGION, Overflow, PORTAL_COLOR, VertexBase,
    WEATHER_COLOR, empty_preview, ensure_preview_region, place, point, rotate, to_world,
};
use crate::app::model_preview::common::geometry::expand_preview_bounds_local;
use blam_tags::{AssFile, AssObjectPayload, AssTriangle};

/// Which preview region an ASS object belongs to, read off its materials.
/// The ASS builders name recompile-marker layers by convention: `+portal` for
/// cluster portals, `@` for the sealed collision BSP (each surface on `@` and
/// its collision material's shader, or `@collision_only`), `+weather` for
/// weather polyhedra.
fn ass_object_region(ass: &AssFile, triangles: &[AssTriangle]) -> &'static str {
    let mut region = None;
    for triangle in triangles {
        let name = ass
            .materials
            .get(triangle.material.max(0) as usize)
            .map(|material| material.name.as_str())
            .unwrap_or("");
        let layer = if name.starts_with("+portal") {
            "portals"
        } else if name.starts_with('@') {
            COLLISION_REGION
        } else if name.starts_with("+weather") {
            "weather"
        } else {
            "render"
        };
        match region {
            None => region = Some(layer),
            Some(existing) if existing != layer => return "render",
            Some(_) => {}
        }
    }
    region.unwrap_or("render")
}

fn layer_color(region: &str) -> Option<[u8; 3]> {
    match region {
        r if r == COLLISION_REGION => Some(COLLISION_COLOR),
        "portals" => Some(PORTAL_COLOR),
        "weather" => Some(WEATHER_COLOR),
        _ => None,
    }
}

/// The collision material an ASS material names, for the Inspect box and
/// the faces' colour: an `@` material's shader name (`@rock` is `rock`), and
/// nothing for the `@collision_only` marker, whose surfaces name no
/// collision material, or for any other material.
fn collision_surface(name: &str) -> &str {
    match name.strip_prefix('@') {
        Some("collision_only") | None => "",
        Some(shader) => shader,
    }
}

/// Convert an in-memory ASS scene (the sbsp exporters' output) into preview
/// geometry: every placed mesh instance transformed into world units, batched
/// per material, and grouped into `render` / `collision` / `portals` /
/// `weather` regions so each layer gets its own toggle.
pub(super) fn ass_to_preview(ass: &AssFile, render_only: bool) -> RenderModelPreview {
    let mut preview = empty_preview();
    // One preview material per ASS material, so the flat palette still varies
    // across a BSP's shaders. Untextured on purpose: the ASS keeps shader
    // basenames, not resolvable tag paths.
    preview.materials = ass
        .materials
        .iter()
        .map(|material| RenderModelPreviewMaterial {
            surface: collision_surface(&material.name).to_owned(),
            ..Default::default()
        })
        .collect();
    if preview.materials.is_empty() {
        preview
            .materials
            .push(RenderModelPreviewMaterial::default());
    }

    for instance in &ass.instances {
        let Some(object) = usize::try_from(instance.object_index)
            .ok()
            .and_then(|index| ass.objects.get(index))
        else {
            continue;
        };
        let AssObjectPayload::Mesh {
            vertices,
            triangles,
        } = &object.payload
        else {
            continue;
        };
        if vertices.is_empty() || triangles.is_empty() {
            continue;
        }
        let region = ass_object_region(ass, triangles);
        if render_only && region != "render" {
            continue;
        }
        let color = layer_color(region);

        let Some(vertex_base) = VertexBase::of(
            preview.vertices.len(),
            vertices.len(),
            Overflow::RefusesAppend,
        ) else {
            break;
        };
        for vertex in vertices {
            let p = point(&vertex.position);
            let scaled = [
                p[0] * instance.local_scale,
                p[1] * instance.local_scale,
                p[2] * instance.local_scale,
            ];
            let translation = point(&instance.local_translation);
            let position = to_world(place(&instance.local_rotation, translation, scaled));
            let normal = rotate(
                &instance.local_rotation,
                [vertex.normal.i, vertex.normal.j, vertex.normal.k],
            );
            expand_preview_bounds_local(&mut preview.bounds_min, &mut preview.bounds_max, position);
            preview.vertices.push(RenderModelPreviewVertex {
                position,
                normal,
                ..Default::default()
            });
        }

        // Batch per material run, so per-shader palette colors survive.
        let mut by_material: Vec<(i32, Vec<u32>)> = Vec::new();
        for triangle in triangles {
            if triangle.v.iter().any(|&v| v as usize >= vertices.len()) {
                continue;
            }
            let position = by_material
                .iter()
                .position(|(material, _)| *material == triangle.material)
                .unwrap_or_else(|| {
                    by_material.push((triangle.material, Vec::new()));
                    by_material.len() - 1
                });
            let slot = &mut by_material[position].1;
            slot.extend(triangle.v.iter().map(|&v| vertex_base.offset(v)));
        }
        for (material, indices) in by_material {
            if indices.is_empty() {
                continue;
            }
            let material_index = material.clamp(0, preview.materials.len() as i32 - 1) as u16;
            // Collision faces by their collision material, as a tag-built
            // BSP's and a `coll` tag's are; the marker's keep collision pink.
            let flat_color = if region == COLLISION_REGION {
                Some(super::collision::collision_material_color(
                    &preview.materials[usize::from(material_index)].surface,
                ))
            } else {
                color
            };
            let index_start = preview.indices.len() as u32;
            let index_count = indices.len() as u32;
            preview.indices.extend(indices);
            preview.batches.push(RenderModelPreviewBatch {
                region_name: region.to_owned(),
                permutation_name: "default".to_owned(),
                material_index,
                index_start,
                index_count,
                flat_color,
                layer: super::region_layer(region),
                outline: Default::default(),
                sort_position: None,
            });
        }
        ensure_preview_region(&mut preview, region);
    }
    preview
}
