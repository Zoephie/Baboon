//! Structure triangles drawn again by a pass of their own: the game's
//! `structure_visibility_build_surfaces` → `structure_render_build_dynamic_
//! triangles` → `structure_render_pass` (MCC `0x894360` for an object's
//! shadow, `0x893AF0` for a dynamic light's diffuse pass), which gathers the
//! surfaces in a box or a sphere (at most 4096) and redraws them with the
//! pass's own state, depth EQUAL against the lightmap pass.
//!
//! Here the gathered triangles of each opaque structure part become a mesh
//! of their own that shares the cluster mesh's vertex bytes (so the
//! translated vertex stages give the same depths) with a new index list, one
//! part per source part, each drawn through the material the caller makes
//! for it, placed once as an instance with the caller's tag in the source's
//! cluster. A triangle is taken when its bounds meet the region (the game
//! tests surfaces; which test it applies was not read: `[inferred]`).

use std::collections::BTreeMap;
use std::sync::Arc;

use super::structure::{STRUCTURE_STRIDE, structure_layout};
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render::render_instance::DrawableTags;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;

/// The game's cap on gathered surfaces (`structure_visibility_build_surfaces`'
/// 4096-entry buffer).
pub const MAX_SURFACES: usize = 4096;

/// One opaque structure part's triangles that meet a region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatheredPart {
    /// The structure instance (and so the cluster mesh) they come from.
    pub instance: u32,
    /// The structure material that draws them.
    pub material: MaterialId,
    /// Their indices, three a triangle, into the cluster mesh's vertices.
    pub indices: Vec<u32>,
}

/// A structure record's position (the first three floats of a
/// [`structure_layout`] vertex).
pub fn record_position(vertices: &[u8], index: u32) -> Option<[f32; 3]> {
    let at = index as usize * STRUCTURE_STRIDE as usize;
    let bytes = vertices.get(at..at + 12)?;
    let f = |k: usize| f32::from_le_bytes([bytes[k], bytes[k + 1], bytes[k + 2], bytes[k + 3]]);
    Some([f(0), f(4), f(8)])
}

/// The opaque structure triangles of `scene`'s first `structure_instances`
/// instances whose corners `meets` accepts, by part, at most
/// [`MAX_SURFACES`] triangles in all.
pub fn gather(scene: &Scene, structure_instances: u32, meets: impl Fn(&[[f32; 3]; 3]) -> bool) -> Vec<GatheredPart> {
    let layout = structure_layout().id();
    let mut out = Vec::new();
    let mut taken = 0usize;
    for index in 0..structure_instances.min(scene.instances.len() as u32) {
        let instance = &scene.instances[index as usize];
        let Some(entry) = scene.meshes.get(instance.mesh.0 as usize) else { continue };
        let desc = &entry.desc;
        if desc.layout.id() != layout {
            continue;
        }
        for part in desc.parts.iter().filter(|part| part.kind == PartKind::Opaque) {
            let end = (part.index_start + part.index_count) as usize;
            let Some(range) = desc.indices.get(part.index_start as usize..end) else { continue };
            let mut indices = Vec::new();
            for triangle in range.as_chunks::<3>().0 {
                if taken >= MAX_SURFACES {
                    break;
                }
                let corners = [triangle[0], triangle[1], triangle[2]].map(|i| record_position(&desc.vertices, i));
                let [Some(a), Some(b), Some(c)] = corners else { continue };
                if meets(&[a, b, c]) {
                    indices.extend_from_slice(triangle);
                    taken += 1;
                }
            }
            if !indices.is_empty() {
                out.push(GatheredPart { instance: index, material: part.material, indices });
            }
        }
    }
    out
}

/// Whether a triangle's bounds meet the sphere at `center` of `radius`.
pub fn meets_sphere(corners: &[[f32; 3]; 3], center: [f32; 3], radius: f32) -> bool {
    let mut d2 = 0.0;
    for k in 0..3 {
        let lo = corners.iter().map(|p| p[k]).fold(f32::INFINITY, f32::min);
        let hi = corners.iter().map(|p| p[k]).fold(f32::NEG_INFINITY, f32::max);
        let d = if center[k] < lo { lo - center[k] } else if center[k] > hi { center[k] - hi } else { 0.0 };
        d2 += d * d;
    }
    d2 <= radius * radius
}

/// Whether a triangle's bounds, in the frame of `axes` round `origin`, meet
/// the box `lower..=upper` along each axis.
pub fn meets_box(corners: &[[f32; 3]; 3], origin: [f32; 3], axes: &[[f32; 3]; 3], lower: [f32; 3], upper: [f32; 3]) -> bool {
    (0..3).all(|k| {
        let along = corners.map(|p| (p[0] - origin[0]) * axes[k][0] + (p[1] - origin[1]) * axes[k][1] + (p[2] - origin[2]) * axes[k][2]);
        let lo = along.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = along.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        hi >= lower[k] && lo <= upper[k]
    })
}

/// `parts` placed in `scene`: per source instance one mesh (the cluster
/// mesh's vertices, the gathered indices, one opaque part per entry drawn by
/// its material), placed at the identity in the source's cluster with
/// `tags`, picked as `pick_kind`. Returns the new instances.
pub fn place(scene: &mut Scene, parts: Vec<(GatheredPart, MaterialId)>, tags: DrawableTags, pick_kind: u8) -> Vec<u32> {
    let mut by_instance: BTreeMap<u32, Vec<(GatheredPart, MaterialId)>> = BTreeMap::new();
    for (part, material) in parts {
        by_instance.entry(part.instance).or_default().push((part, material));
    }
    let mut placed = Vec::new();
    for (source, list) in by_instance {
        let source_instance = &scene.instances[source as usize];
        let cluster = source_instance.cluster;
        let source_mesh = &scene.meshes[source_instance.mesh.0 as usize].desc;
        let vertices = Arc::clone(&source_mesh.vertices);
        let mut indices = Vec::new();
        let mut mesh_parts = Vec::new();
        let mut points = Vec::new();
        for (part, material) in list {
            mesh_parts.push(MeshPart { index_start: indices.len() as u32, index_count: part.indices.len() as u32, material, kind: PartKind::Opaque, sort: None });
            points.extend(part.indices.iter().filter_map(|&i| record_position(&vertices, i)));
            indices.extend(part.indices);
        }
        let bounds = Aabb::from_points(points);
        let mesh = MeshId(scene.meshes.len() as u32);
        scene.meshes.push(MeshEntry { desc: MeshDesc { layout: structure_layout(), vertices, indices: Arc::from(indices), parts: mesh_parts, streams: Vec::new(), bounds } });
        let index = scene.instances.len() as u32;
        scene.instances.push(Instance {
            mesh,
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster,
            tags,
            pick: PickId::new(pick_kind, index),
        });
        placed.push(index);
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A triangle beside the sphere meets it; one past its reach does not.
    #[test]
    fn triangles_meet_a_sphere_by_their_bounds() {
        let near = [[1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [1.0, 1.0, 0.0]];
        assert!(meets_sphere(&near, [0.0; 3], 1.5));
        assert!(!meets_sphere(&near, [0.0; 3], 0.5), "the control: out of reach");
    }

    /// The box test reads the triangle in the box's own frame.
    #[test]
    fn triangles_meet_a_box_in_its_frame() {
        let axes = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, -1.0]];
        let floor = [[0.0, 0.0, -1.0], [0.2, 0.0, -1.0], [0.0, 0.2, -1.0]];
        // One unit below: along the third axis (down) it is +1.
        assert!(meets_box(&floor, [0.0; 3], &axes, [-0.5, -0.5, -0.25], [0.5, 0.5, 2.0]));
        assert!(!meets_box(&floor, [0.0; 3], &axes, [-0.5, -0.5, -0.25], [0.5, 0.5, 0.5]), "the control: past the box's end");
    }

    #[test]
    fn records_give_their_position() {
        let mut bytes = vec![0u8; STRUCTURE_STRIDE as usize * 2];
        for (k, v) in [1.0f32, 2.0, 3.0].iter().enumerate() {
            let at = STRUCTURE_STRIDE as usize + 4 * k;
            bytes[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        assert_eq!(record_position(&bytes, 1), Some([1.0, 2.0, 3.0]));
        assert_eq!(record_position(&bytes, 2), None);
    }
}
