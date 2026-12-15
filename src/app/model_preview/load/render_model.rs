//! Render models and particle models as preview geometry.

use crate::app::model_preview::data::BatchSortPosition;
use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::data::ModelPreviewLayer;
use crate::app::model_preview::data::RenderModelPreview;
use crate::app::model_preview::data::RenderModelPreviewBatch;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use crate::app::model_preview::data::RenderModelPreviewMaterial;
use blam_sim::models::render_model_markers::RenderModelPreviewNode;
use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
use crate::app::model_preview::data::RenderModelPreviewVertex;
use crate::app::model_preview::data::model_preview_data;
use crate::app::model_preview::common;
use crate::app::TagEntry;
use crate::app::TagSource;
use crate::app::editor::is_object_family_group;
use crate::app::editor::object_reference;
use crate::app::export::load_referenced_tag_from_source;
use crate::app::tag_path;
use std::collections::HashMap;
use blam_tags::{RenderModel, TagFile};
use super::errors::append_model_errors;
use crate::app::model_preview::common::geometry::{Overflow, empty_preview, push_vertices};
use crate::core::game::GameId;
use blam_tags::math::{RealPoint3d, RealQuaternion, RealVector3d};
use blam_tags::render_model::{Marker, Node, RenderMesh};

/// `particle_model` carries its geometry inline with no wrapper, but
/// it is not a render_model: no regions, no permutations, no
/// materials, no nodes. Its objects are the entries of the JMI the
/// artist imported, so each becomes a preview region and gets its own
/// toggle in the region list.
pub(super) fn load_particle_model(
    model_tag: &TagFile,
    entry: &TagEntry,
) -> Result<ModelPreviewData, String> {
    let stem = preview_tag_stem(entry);
    let preview = build_particle_model_preview(model_tag, &stem)?;
    if preview.batches.is_empty() {
        return Err("This particle_model has no previewable geometry.".to_owned());
    }
    Ok(model_preview_data(
        entry.key.clone(),
        entry.display_path.clone(),
        preview,
        Vec::new(),
    ))
}

/// Halo CE `gbxmodel` (mod2) and a bare `render_model` (mode) ARE the
/// render geometry — there is no `.model` (hlmt) wrapper carrying a
/// "render model" reference, so preview the tag itself. `game` is the kit's
/// game, where known.
pub(super) fn load_render_tag(
    model_tag: &TagFile,
    entry: &TagEntry,
    game: Option<GameId>,
    detail_level: Option<usize>,
) -> Result<ModelPreviewData, String> {
    let preview = build_render_preview_at(model_tag, game, detail_level)?;
    if preview.batches.is_empty() {
        return Err("This render tag has no previewable draw batches.".to_owned());
    }
    Ok(model_preview_data(
        entry.key.clone(),
        entry.display_path.clone(),
        preview,
        Vec::new(),
    ))
}

/// The `.model` an object stands for. `None` for any other tag, which is its
/// own model, and for a Halo CE object, which has no `.model` to name.
pub(in crate::app::model_preview) fn preview_model_tag(
    source: &TagSource,
    tag: &TagFile,
) -> Result<Option<TagFile>, String> {
    if !is_object_family_group(tag.header.group_tag, source.game())
        || blam_tags::game::Game::of(tag) == blam_tags::game::Game::Halo1
    {
        return Ok(None);
    }
    let reference = object_reference(tag, "model").ok_or("This object references no model.")?;
    load_referenced_tag_from_source(source, &reference, "model", *b"hlmt")
        .map(Some)
        .map_err(|error| format!("Could not load {reference}.model: {error}"))
}

/// Tag basename, used to name gen3 particle objects (`pmdf` stores no
/// object names — see `blam_tags::particle_model`). Falls back to the
/// entry key when the display path has no usable leaf.
pub(super) fn preview_tag_stem(entry: &TagEntry) -> String {
    // Only the last extension goes, as the JMI extract's file stem drops
    // it: `spark.v2.particle_model` names its objects `spark.v2`.
    Some(tag_path::without_extension(tag_path::name(&entry.display_path)))
        .filter(|stem| !stem.is_empty())
        .unwrap_or("particle_model")
        .to_owned()
}

/// Build preview geometry from a `particle_model` (`pmdf` or Halo 2
/// `PRTM`).
///
/// blam-tags does the decode — splitting the merged strip at the
/// `m_gpu_data/m_variants` boundaries (gen3) or the `models[]` ranges
/// (Halo 2), decompressing positions through the compression bounds, and
/// compacting each object to its own vertex set. Each object lands as a
/// one-permutation region so the existing region list doubles as an
/// object toggle, which is the closest thing the tag has to structure.
pub(in crate::app::model_preview) fn build_particle_model_preview(
    tag: &TagFile,
    stem: &str,
) -> Result<RenderModelPreview, String> {
    let meshes = blam_tags::particle_model_meshes(tag, stem).map_err(|e| e.to_string())?;

    let mut preview = empty_preview();

    for mesh in &meshes {
        let vertices = mesh.vertices.iter().map(|vertex| RenderModelPreviewVertex {
            position: [vertex.position.x, vertex.position.y, vertex.position.z],
            normal: [vertex.normal.i, vertex.normal.j, vertex.normal.k],
            // Particle models carry no tangent frame, and this path has no
            // materials to texture with — the defaults leave it unshaded.
            ..Default::default()
        });
        let Some(vertex_base) = push_vertices(&mut preview, vertices, Overflow::RefusesAppend) else {
            continue;
        };

        let Ok(index_start) = u32::try_from(preview.indices.len()) else {
            continue;
        };
        preview
            .indices
            .extend(mesh.indices.iter().map(|&index| vertex_base.offset(index)));
        let Ok(index_end) = u32::try_from(preview.indices.len()) else {
            continue;
        };
        let index_count = index_end - index_start;
        if index_count == 0 {
            continue;
        }

        preview.regions.push(RenderModelPreviewRegion {
            name: mesh.name.clone(),
            permutations: vec![PARTICLE_OBJECT_PERMUTATION.to_owned()],
        });
        preview.batches.push(RenderModelPreviewBatch {
            region_name: mesh.name.clone(),
            permutation_name: PARTICLE_OBJECT_PERMUTATION.to_owned(),
            material_index: 0,
            index_start,
            index_count,
            flat_color: None,
            layer: ModelPreviewLayer::Render,
            outline: Default::default(),
            sort_position: None,
        });
    }

    if preview.vertices.is_empty() {
        preview.bounds_min = [0.0; 3];
        preview.bounds_max = [0.0; 3];
    }
    Ok(preview)
}

/// A particle object has no permutations; the region list still needs a
/// selectable entry per region, so every object gets this single one.
pub(super) const PARTICLE_OBJECT_PERMUTATION: &str = "default";

/// Build preview geometry from a render-geometry tag — a `render_model`
/// (`mode`), a Halo CE `gbxmodel` (`mod2`), or a Halo 2 `render_model`.
///
/// One tag→geometry path for every engine: blam-tags' `RenderModel::from_tag`
/// / `derive_render_meshes` game-dispatch (H3 reads `render geometry`, H2 the
/// `sections`, Halo CE the gbxmodel `geometries`), so batches carry the render
/// model's own region/permutation names and stay in sync with the variant
/// selection. JMS is export-only — never used for rendering.
///
/// `game` is the kit's game, where known: the tag alone does not tell Reach
/// from Halo 4, which sort their transparent parts differently ([`PartSort`]).
pub(in crate::app) fn build_render_preview(
    render_tag: &TagFile,
    game: Option<GameId>,
) -> Result<RenderModelPreview, String> {
    build_render_preview_at(render_tag, game, None)
}

/// [`build_render_preview`] at a Halo CE or Halo 2 level of detail, by
/// index, lowest first; `None` for the highest.
pub(in crate::app::model_preview) fn build_render_preview_at(
    render_tag: &TagFile,
    game: Option<GameId>,
    detail_level: Option<usize>,
) -> Result<RenderModelPreview, String> {
    let mut render_model = RenderModel::from_tag(render_tag).map_err(|error| error.to_string())?;
    let render_meshes =
        RenderModel::derive_render_meshes(render_tag).map_err(|error| error.to_string())?;
    let detail_levels = super::detail::apply_detail_level(
        render_tag,
        &mut render_model,
        render_meshes.len(),
        detail_level,
    );
    let generation = blam_tags::game::Game::of(render_tag);
    let mut preview = render_model_to_preview(
        &render_model,
        &render_meshes,
        PartRule::of_tag(render_tag),
        &PartSort::of_tag(render_tag, &render_meshes, game),
    );
    preview.detail_levels = detail_levels;
    super::games::finish_render_preview(generation, render_tag, &mut preview);
    super::games::read_render_prt(render_tag, &render_model, &render_meshes, &mut preview);
    append_model_errors(render_tag, &mut preview, ModelPreviewLayer::Render);
    Ok(preview)
}

/// Whether a render model is Halo 3's or ODST's: of the generation that
/// shares their geometry, the one whose parts carry no `specialized render`
/// (see [`parts_have_specialized_render`]).
fn is_halo3_or_odst(render_tag: &TagFile) -> bool {
    blam_tags::game::Game::of(render_tag) == blam_tags::game::Game::Halo3
        && !parts_have_specialized_render(render_tag)
}

/// Whether the tag's mesh parts carry a `specialized render` field, as
/// Reach's, Halo 4's and H2A's do and Halo 3's and ODST's do not.
fn parts_have_specialized_render(render_tag: &TagFile) -> bool {
    let Some(part) = render_tag
        .root()
        .field("render geometry")
        .and_then(|field| field.as_struct())
        .and_then(|geometry| geometry.field("meshes"))
        .and_then(|field| field.as_block())
        .and_then(|meshes| meshes.element(0))
        .and_then(|mesh| mesh.field("parts"))
        .and_then(|field| field.as_block())
        .and_then(|parts| parts.element(0))
    else {
        return false;
    };
    part.field_names()
        .any(|name| blam_tags::clean_field_name(name) == "specialized render")
}

/// Which mesh parts a preview draws.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app::model_preview) enum PartRule {
    /// Every part with triangles, as Halo CE, Halo 2 and the Campaign
    /// Evolved reconstruction have always been drawn.
    Every,
    /// The Halo 3 family's `part_is_renderable` (see [`part_draws`]).
    Renderable,
}

impl PartRule {
    /// The rule a render model of `generation` is drawn by: the Halo 3
    /// family's geometry carries the part types and render-method indices
    /// `part_is_renderable` reads; the older generations are left as they
    /// were.
    pub(in crate::app::model_preview) fn of(generation: blam_tags::game::Game) -> Self {
        match generation {
            blam_tags::game::Game::Halo3 => Self::Renderable,
            _ => Self::Every,
        }
    }

    /// [`Self::of`] for a render model tag, narrowed to Halo 3 and ODST.
    /// Reach, Halo 4 and H2A share the generation but not the rule: their
    /// `part_is_renderable` (Reach X360 0x82674F20, Halo 4 0x82AA0000) skips
    /// a part whose `specialized render` is set, which those parts' own
    /// renderers (fur, decal, shield, water, hologram) draw instead, and
    /// Reach drops the part-type test. Their parts are the ones carrying
    /// that field, so a tag whose parts have it keeps every part drawn.
    pub(in crate::app::model_preview) fn of_tag(render_tag: &TagFile) -> Self {
        if is_halo3_or_odst(render_tag) {
            return Self::Renderable;
        }
        match blam_tags::game::Game::of(render_tag) {
            blam_tags::game::Game::Halo3 => Self::Every,
            generation => Self::of(generation),
        }
    }

    fn draws(
        self,
        part: &blam_tags::render_model::RenderMeshPart,
        materials: &[RenderModelPreviewMaterial],
    ) -> bool {
        self == Self::Every || part_draws(part, materials)
    }
}

/// Whether the game's colour passes draw `part`. Halo 3's
/// `part_is_renderable` (halo3.dll 0x18069EB90; Ares
/// `render/render_mesh.cpp:414-423`) refuses a lightmap-only part (the
/// invisible surfaces baked only to feed the lightmapper), and a part whose
/// render method is NONE or names no shader. It is the only part-type test on
/// the structure, object and instance paths, so the not-drawn and
/// shadow-only types still draw.
pub(in crate::app::model_preview) fn part_draws(
    part: &blam_tags::render_model::RenderMeshPart,
    materials: &[RenderModelPreviewMaterial],
) -> bool {
    part.part_type != blam_tags::render_model::GeometryPartType::LightmapOnly
        && materials
            .get(usize::from(part.material_index))
            .is_some_and(|material| !material.shader_path.trim().is_empty())
}

/// Where a render model's parts sort among the transparents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::model_preview) enum PartSort {
    /// Nowhere of their own: the sort measures each batch where it is posed.
    /// Halo 4's, H2A's and Halo 2's, whose rules are not carried (Halo 4's
    /// `add_transparent_mesh_part`, X360 0x83b211b0, also adds its
    /// material's transparent sort offset), and a Reach-format tag whose
    /// kit's game is not known.
    Unsorted,
    /// At the engine's sorting position, on its first node: Halo CE's part
    /// centroid, and whatever the Campaign Evolved reconstruction carries.
    Authored,
    /// Halo 3's and ODST's (`c_object_renderer::submit_object_mesh_parts`
    /// and `add_transparent_mesh_part`, Ares `render/render_objects.cpp`
    /// 541-551 and 661-700): the part's positioning point, or the origin when
    /// it has none or its mesh sorts by region index, through its region's
    /// first skinning matrix, taken `region_index * 0.1` farther. ODST's
    /// (atlas_tag_test 0x140976760 and its caller 0x14097a460) is the same,
    /// and so is Reach's (`add_transparent_mesh_part` X360 0x82742f80, its
    /// caller's origin choice and `render_model_build_skinning` 0x83046d20
    /// match Ares). By mesh, the node that matrix poses
    /// ([`region_first_node`]).
    Region(Vec<usize>),
}

impl PartSort {
    /// How `render_tag`'s game sorts its parts; `meshes` are its derived
    /// meshes, in the tag's order, and `game` the kit's game where known
    /// (only Reach needs it: its tags are Halo 4's shape).
    pub(in crate::app::model_preview) fn of_tag(
        render_tag: &TagFile,
        meshes: &[RenderMesh],
        game: Option<GameId>,
    ) -> Self {
        if blam_tags::game::Game::of(render_tag) == blam_tags::game::Game::Halo1 {
            return Self::Authored;
        }
        if !is_halo3_or_odst(render_tag) && game != Some(GameId::HaloReach) {
            return Self::Unsorted;
        }
        let node_maps = render_tag
            .root()
            .field("render geometry")
            .and_then(|field| field.as_struct())
            .and_then(|geometry| geometry.field("per mesh node map"))
            .and_then(|field| field.as_block());
        let has_node_maps = node_maps.as_ref().is_some_and(|maps| !maps.is_empty());
        let first_mapped = |mesh: usize| -> Option<u8> {
            let map = node_maps.as_ref()?.element(mesh)?;
            let nodes = map.field("node map")?.as_block()?;
            let first = nodes.element(0)?;
            first.read_int_any("node index").map(|node| node as u8)
        };
        Self::Region(
            meshes
                .iter()
                .enumerate()
                .map(|(index, mesh)| {
                    region_first_node(has_node_maps, first_mapped(index), mesh.rigid_node_index)
                })
                .collect(),
        )
    }

    /// How the parts of mesh `mesh_index`, in region `region_index`, sort.
    fn of_mesh(&self, region_index: usize, mesh_index: usize) -> MeshSort {
        match self {
            Self::Unsorted => MeshSort::Unsorted,
            Self::Authored => MeshSort::Authored,
            Self::Region(nodes) => MeshSort::Region {
                region_index,
                node: nodes.get(mesh_index).copied().unwrap_or(0),
            },
        }
    }
}

/// The node whose skinning matrix comes first in a mesh's region, as Halo
/// 3's `render_model_build_skinning` lays them out (Ares
/// `models/model_skinning.cpp:196-237`): the mesh's first node-map entry when
/// the geometry has node maps at all, else its rigid node, else node 0 (the
/// skeleton's own matrices, from the first). A mesh with an empty map in
/// geometry that has them takes node 0.
fn region_first_node(has_node_maps: bool, first_mapped: Option<u8>, rigid: Option<i16>) -> usize {
    if has_node_maps {
        return first_mapped.map_or(0, usize::from);
    }
    rigid.and_then(|node| usize::try_from(node).ok()).unwrap_or(0)
}

/// [`PartSort`] for one mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
enum MeshSort {
    Unsorted,
    Authored,
    Region { region_index: usize, node: usize },
}

impl MeshSort {
    /// Where `part`, of `mesh`, sorts.
    fn part(self, mesh: &RenderMesh, part: &blam_tags::render_model::RenderMeshPart) -> Option<BatchSortPosition> {
        match self {
            Self::Unsorted => None,
            Self::Authored => part.sort_position.map(|at| BatchSortPosition {
                point: point3_to_array(at.position),
                node: usize::from(at.node_indices[0]),
                farther: 0.0,
            }),
            Self::Region { region_index, node } => Some(BatchSortPosition {
                point: part
                    .sort_position
                    .filter(|_| !mesh.use_region_index_for_sorting)
                    .map_or([0.0; 3], |at| point3_to_array(at.position)),
                node,
                farther: region_index as f32 * 0.1,
            }),
        }
    }
}

/// Build flat preview geometry with draw batches grouped by region and
/// permutation. Ported from blam-tags so the GUI owns its preview type; the
/// render meshes are derived separately via `RenderModel::derive_render_meshes`.
/// `rule` says which parts draw, and `sort` where they sort.
pub(in crate::app::model_preview) fn render_model_to_preview(
    model: &RenderModel,
    render_meshes: &[RenderMesh],
    rule: PartRule,
    sort: &PartSort,
) -> RenderModelPreview {
    let node_world = preview_node_world_transforms(&model.nodes);
    let mut preview = RenderModelPreview {
        regions: model
            .regions
            .iter()
            .map(|region| RenderModelPreviewRegion {
                name: region.name.clone(),
                permutations: region
                    .permutations
                    .iter()
                    .map(|permutation| permutation.name.clone())
                    .collect(),
            })
            .collect(),
        // Index-aligned with `RenderMeshPart::material_index`, which is what
        // the batches carry, so a batch's shader is `materials[index]`.
        materials: model
            .materials
            .iter()
            .map(|material| RenderModelPreviewMaterial {
                shader_path: material.render_method.clone(),
                shader_group: material.render_method_group,
                ce: Default::default(),
                h2: Default::default(),
                object: 0,
                surface: String::new(),
            })
            .collect(),
        nodes: preview_skeleton_nodes(&model.nodes),
        ..empty_preview()
    };

    for (region_index, permutation, mesh_index) in preview_mesh_order(model, render_meshes.len()) {
        let (region, permutation) = (
            &model.regions[region_index],
            &model.regions[region_index].permutations[permutation],
        );
        append_render_mesh_to_preview(
            &mut preview,
            &render_meshes[mesh_index],
            &region.name,
            &permutation.name,
            rule,
            sort.of_mesh(region_index, mesh_index),
        );
    }

    append_instances_to_preview(&mut preview, model, render_meshes, rule);

    if preview.vertices.is_empty() {
        preview.bounds_min = [0.0; 3];
        preview.bounds_max = [0.0; 3];
    }

    for group in &model.marker_groups {
        for marker in &group.markers {
            preview.markers.push(RenderModelPreviewMarker {
                name: group.name.clone(),
                node_index: marker.node_index,
                position: transform_preview_marker_position(marker, &node_world),
                scale: marker.scale,
                axes: transform_preview_marker_axes(marker, &node_world),
                only_under: marker_permutation(model, marker),
            });
        }
    }

    preview
}

fn marker_permutation(
    model: &RenderModel,
    marker: &blam_tags::render_model::Marker,
) -> Option<(String, String)> {
    let region = model
        .regions
        .get(usize::try_from(marker.region_index).ok()?)?;
    let permutation = region
        .permutations
        .get(usize::try_from(marker.permutation_index).ok()?)?;
    Some((region.name.clone(), permutation.name.clone()))
}

/// The meshes a preview holds, in the order its vertices lie: by region and
/// permutation, which is not the tag's. Anything parallel to the vertices has
/// to walk this too. Each is a region, permutation and mesh index.
pub(in crate::app::model_preview) fn preview_mesh_order(
    model: &RenderModel,
    mesh_count: usize,
) -> Vec<(usize, usize, usize)> {
    let mut order = Vec::new();
    for (region_index, region) in model.regions.iter().enumerate() {
        for (permutation_index, permutation) in region.permutations.iter().enumerate() {
            // NONE, whatever its count says: a permutation with no geometry.
            let Ok(first_mesh) = usize::try_from(permutation.mesh_index) else {
                continue;
            };
            let count = permutation.mesh_count.max(0) as usize;
            for mesh_index in first_mesh..first_mesh.saturating_add(count) {
                if mesh_index < mesh_count {
                    order.push((region_index, permutation_index, mesh_index));
                }
            }
        }
    }
    order
}

/// `render_object_context_instances`: each placement draws its subpart of the
/// instance mesh, carried from there into the model by its own transform and
/// riding its node from then on. A mirrored one winds backward.
fn append_instances_to_preview(
    preview: &mut RenderModelPreview,
    model: &RenderModel,
    render_meshes: &[RenderMesh],
    rule: PartRule,
) {
    let instances = &mut preview.instances;
    instances.empty_regions = model
        .regions
        .iter()
        .filter(|region| {
            region
                .permutations
                .iter()
                .all(|permutation| permutation.mesh_index < 0)
        })
        .map(|region| region.name.clone())
        .collect();
    for region in &model.regions {
        for permutation in &region.permutations {
            let mask = permutation
                .instance_mask
                .iter()
                .rev()
                .fold(0u128, |mask, word| mask << 32 | *word as u128);
            instances
                .masks
                .entry(region.name.clone())
                .or_default()
                .insert(permutation.name.clone(), mask);
        }
    }
    instances.names = model
        .instance_placements
        .iter()
        .map(|placement| placement.name.clone())
        .collect();
    let Some(mesh) = model
        .instance_mesh_index
        .and_then(|mesh| render_meshes.get(mesh))
    else {
        return;
    };
    let first_vertex = preview.vertices.len();
    for (instance, (placement, subpart)) in model
        .instance_placements
        .iter()
        .zip(&mesh.subparts)
        .enumerate()
    {
        let (Some(part), Ok(node)) = (
            mesh.parts.get(subpart.part_index as usize),
            usize::try_from(placement.node_index),
        ) else {
            continue;
        };
        if !rule.draws(part, &preview.materials) {
            continue;
        }
        let start = subpart.index_start as usize;
        let Some(source) = mesh
            .indices
            .get(start..start + subpart.index_count as usize)
        else {
            continue;
        };
        let scale = placement.scale;
        let axes = [placement.forward, placement.left, placement.up].map(vector3_to_array);
        let turned = |vector: [f32; 3]| blam_sim::math::real_math::basis_apply(&axes, vector);
        let direction = |vector: [f32; 3]| turned(vector).map(|value| value * scale.signum());
        let origin = point3_to_array(placement.position);
        // Each vertex the triangles name is added once, numbered from 0 in
        // the order they are first named.
        let mut remapped = HashMap::new();
        let mut vertices = Vec::new();
        let mut indices = Vec::with_capacity(source.len());
        for index in common::geometry::valid_triangles(source, mesh.vertices.len()).flatten() {
            let next = remapped.len() as u32;
            let at = *remapped.entry(index).or_insert(next);
            if at == next {
                let vertex = &mesh.vertices[index as usize];
                let placed = turned(point3_to_array(vertex.position));
                vertices.push(RenderModelPreviewVertex {
                    position: std::array::from_fn(|axis| placed[axis] * scale + origin[axis]),
                    normal: direction(vector3_to_array(vertex.normal)),
                    texcoord: [vertex.texcoord.x, vertex.texcoord.y],
                    tangent: direction(vector3_to_array(vertex.tangent)),
                    binormal: direction(vector3_to_array(vertex.binormal)),
                    node_indices: [node as f32, 0.0, 0.0, 0.0],
                    node_weights: [1.0, 0.0, 0.0, 0.0],
                });
            }
            indices.push(at);
        }
        let Some(vertex_base) = common::geometry::push_vertices(
            preview,
            vertices.into_iter(),
            common::geometry::Overflow::RefusesAppend,
        ) else {
            continue;
        };
        for index in &mut indices {
            *index = vertex_base.offset(*index);
        }
        if scale < 0.0 {
            indices
                .as_chunks_mut::<3>().0.iter_mut()
                .for_each(|triangle| triangle.swap(1, 2));
        }
        let index_start = preview.indices.len() as u32;
        preview.indices.extend_from_slice(&indices);
        instances_batch(
            preview,
            instance,
            part.material_index,
            index_start,
            indices.len() as u32,
        );
    }
    preview.instances.vertex_count = preview.vertices.len() - first_vertex;
}

fn instances_batch(
    preview: &mut RenderModelPreview,
    instance: usize,
    material_index: u16,
    index_start: u32,
    index_count: u32,
) {
    preview
        .instances
        .batches
        .insert(preview.batches.len(), instance);
    preview.batches.push(RenderModelPreviewBatch {
        region_name: String::new(),
        permutation_name: String::new(),
        material_index,
        index_start,
        index_count,
        flat_color: None,
        layer: ModelPreviewLayer::Render,
        outline: Default::default(),
        sort_position: None,
    });
}

/// Append one render mesh without flattening every triangle into three unique
/// vertices. The GPU renderer consumes indexed `u32` geometry directly, so
/// retaining the source topology is both faithful and dramatically smaller for
/// dense Campaign Evolved Nanite previews.
fn append_render_mesh_to_preview(
    preview: &mut RenderModelPreview,
    mesh: &RenderMesh,
    region_name: &str,
    permutation_name: &str,
    rule: PartRule,
    sort: MeshSort,
) {
    let vertices = mesh.vertices.iter().map(|vertex| RenderModelPreviewVertex {
        position: point3_to_array(vertex.position),
        normal: vector3_to_array(vertex.normal),
        // Already decompressed: `derive_render_meshes` applies the mesh's
        // compression bounds, so these are real UVs rather than the packed
        // [0,1] the buffer stores for the UShort2N formats.
        texcoord: [vertex.texcoord.x, vertex.texcoord.y],
        tangent: vector3_to_array(vertex.tangent),
        binormal: vector3_to_array(vertex.binormal),
        // Global skeleton indices — blam-tags resolves the per-mesh
        // palettes, and rigid meshes arrive as a single full-weight
        // influence, so animation needs no rigid special case.
        node_indices: vertex.node_indices.map(|index| index as f32),
        node_weights: vertex.node_weights,
    });
    let first_vertex = preview.vertices.len();
    let Some(vertex_base) =
        common::geometry::push_vertices(preview, vertices, common::geometry::Overflow::DropsTriangle)
    else {
        return;
    };
    // Every mesh's raw colour red, saturated, beside its vertices: Halo 4's
    // position w (`rasterizer_vertex_write`; `h4_vertex_alpha`).
    let alpha = &mut preview.h4.vertex_alpha;
    alpha.resize(first_vertex, 1.0);
    alpha.extend(mesh.vertices.iter().map(|vertex| vertex.vert_color.i.clamp(0.0, 1.0)));
    // And each one's second UV: Halo 4's `TEXCOORD5` (`h4_vertex_extra`).
    let second = &mut preview.h4.texcoord1;
    second.resize(first_vertex, [0.0; 2]);
    second.extend(mesh.vertices.iter().map(|vertex| [vertex.texcoord1.x, vertex.texcoord1.y]));
    // A vertex-coloured mesh's colours, beside its vertices (`mesh has vertex
    // color`; Halo 3's sky meshes bake them, black included).
    if mesh.has_vertex_color {
        let colors = &mut preview.h3.vertex_colors;
        colors.resize(first_vertex, [0.0; 3]);
        colors.extend(mesh.vertices.iter().map(|vertex| [vertex.vert_color.i, vertex.vert_color.j, vertex.vert_color.k]));
    }

    for part in &mesh.parts {
        if !rule.draws(part, &preview.materials) {
            continue;
        }
        let source_indices = common::geometry::part_indices(
            &mesh.indices,
            part.index_start as usize,
            part.index_count as usize,
        );
        let Ok(index_start) = u32::try_from(preview.indices.len()) else {
            continue;
        };
        for triangle in common::geometry::valid_triangles(source_indices, mesh.vertices.len()) {
            if let [Some(a), Some(b), Some(c)] = triangle.map(|index| vertex_base.checked_offset(index)) {
                preview.indices.extend_from_slice(&[a, b, c]);
            }
        }
        let Ok(index_end) = u32::try_from(preview.indices.len()) else {
            continue;
        };
        let index_count = index_end - index_start;
        if index_count > 0 {
            let sort_position = sort.part(mesh, part);
            if mesh.has_vertex_color {
                preview.h3.vertex_color_batches.push(preview.batches.len());
            }
            preview.batches.push(RenderModelPreviewBatch {
                region_name: region_name.to_owned(),
                permutation_name: permutation_name.to_owned(),
                material_index: part.material_index,
                index_start,
                index_count,
                flat_color: None,
                layer: ModelPreviewLayer::Render,
                outline: Default::default(),
                sort_position,
            });
        }
    }
}

/// The preview's copy of the skeleton: parent-local bind pose plus the
/// inverse of the accumulated bind world transform, ready for skinning.
pub(in crate::app::model_preview) fn preview_skeleton_nodes(
    nodes: &[Node],
) -> Vec<RenderModelPreviewNode> {
    let world = preview_node_world_transforms(nodes);
    nodes
        .iter()
        .zip(&world)
        .map(|(node, (world_rot, world_trans))| {
            let bind_world =
                blam_tags::math::Matrix4::from_loc_rot_scale(*world_trans, *world_rot, 1.0);
            let inverse = bind_world.inverse();
            RenderModelPreviewNode {
                name: node.name.clone(),
                parent: node.parent_node,
                bind_rotation: node.default_rotation.normalized().to_array(),
                bind_translation: point3_to_array(node.default_translation),
                inverse_bind: [inverse.m[0], inverse.m[1], inverse.m[2]],
            }
        })
        .collect()
}

pub(in crate::app::model_preview) fn preview_node_world_transforms(
    nodes: &[Node],
) -> Vec<(RealQuaternion, RealPoint3d)> {
    let mut world: Vec<(RealQuaternion, RealPoint3d)> = Vec::with_capacity(nodes.len());
    for node in nodes {
        let local_rot = node.default_rotation.normalized();
        let local_trans = node.default_translation;
        if node.parent_node >= 0
            && let Some((parent_rot, parent_trans)) = world.get(node.parent_node as usize).copied()
        {
            let rot = (parent_rot * local_rot).normalized();
            let trans = parent_trans + (parent_rot * local_trans.as_vector());
            world.push((rot, trans));
            continue;
        }
        world.push((local_rot, local_trans));
    }
    world
}

pub(in crate::app::model_preview) fn transform_preview_marker_position(
    marker: &Marker,
    node_world: &[(RealQuaternion, RealPoint3d)],
) -> [f32; 3] {
    let local = marker.translation;
    let world = if marker.node_index >= 0 {
        node_world
            .get(marker.node_index as usize)
            .map(|(rot, trans)| *trans + (*rot * local.as_vector()))
            .unwrap_or(local)
    } else {
        local
    };
    point3_to_array(world)
}

pub(in crate::app::model_preview) fn transform_preview_marker_axes(
    marker: &Marker,
    node_world: &[(RealQuaternion, RealPoint3d)],
) -> [[f32; 3]; 3] {
    let local_rot = marker.rotation.normalized();
    let world_rot = if marker.node_index >= 0 {
        node_world
            .get(marker.node_index as usize)
            .map(|(rot, _)| (*rot * local_rot).normalized())
            .unwrap_or(local_rot)
    } else {
        local_rot
    };
    [
        vector3_to_array(
            world_rot
                * RealVector3d {
                    i: 1.0,
                    j: 0.0,
                    k: 0.0,
                },
        ),
        vector3_to_array(
            world_rot
                * RealVector3d {
                    i: 0.0,
                    j: 1.0,
                    k: 0.0,
                },
        ),
        vector3_to_array(
            world_rot
                * RealVector3d {
                    i: 0.0,
                    j: 0.0,
                    k: 1.0,
                },
        ),
    ]
}

pub(in crate::app::model_preview) fn point3_to_array(p: RealPoint3d) -> [f32; 3] {
    [p.x, p.y, p.z]
}

pub(in crate::app::model_preview) fn vector3_to_array(v: RealVector3d) -> [f32; 3] {
    [v.i, v.j, v.k]
}

#[cfg(test)]
mod tests {
    use blam_tags::RenderModel;
    use super::*;
    use blam_tags::math::{RealPoint2d, RealPoint3d, RealVector3d};
    use blam_tags::render_model::RenderMesh;
    use blam_tags::render_model::{GeometryPartType, RenderMeshPart, RenderVertex};

    #[test]
    fn indexed_preview_keeps_shared_vertices_and_part_batches() {
        let vertex = |x, y| RenderVertex {
            position: RealPoint3d { x, y, z: 0.0 },
            texcoord: RealPoint2d { x, y },
            normal: RealVector3d {
                i: 0.0,
                j: 0.0,
                k: 1.0,
            },
            tangent: RealVector3d::ZERO,
            binormal: RealVector3d::ZERO,
            node_indices: [0; 4],
            node_weights: [0.0; 4],
            lightmap_texcoord: RealPoint2d { x: 0.0, y: 0.0 },
            vert_color: RealVector3d::ZERO,
            texcoord1: blam_tags::math::RealPoint2d::ZERO,
        };
        let part = |index_start| RenderMeshPart {
            material_index: index_start as u16 / 3,
            index_start,
            index_count: 3,
            part_type: GeometryPartType::OpaqueNonShadowing,
            sort_position: None,
        };
        let mesh = RenderMesh {
            vertices: vec![
                vertex(0.0, 0.0),
                vertex(1.0, 0.0),
                vertex(1.0, 1.0),
                vertex(0.0, 1.0),
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            parts: vec![part(0), part(3)],
            subparts: Vec::new(),
            rigid_node_index: None,
            use_region_index_for_sorting: false,
            has_vertex_color: false,
        };
        let mut preview = empty_preview();

        append_render_mesh_to_preview(&mut preview, &mesh, "body", "default", PartRule::Every, MeshSort::Unsorted);

        assert_eq!(preview.vertices.len(), 4);
        assert_eq!(preview.indices, vec![0, 1, 2, 0, 2, 3]);
        assert_eq!(preview.batches.len(), 2);
        assert_eq!(
            (
                preview.batches[0].index_start,
                preview.batches[0].index_count
            ),
            (0, 3)
        );
        assert_eq!(
            (
                preview.batches[1].index_start,
                preview.batches[1].index_count
            ),
            (3, 3)
        );
    }

    /// WP16a-S2-04: Halo 3 sorts a transparent part by its positioning point
    /// through its region's first skinning matrix, a tenth farther per region
    /// (Ares `render/render_objects.cpp` 541-551, 661-700); the point is the
    /// origin when the part has none or its mesh sorts by region index.
    #[test]
    fn halo_3_parts_sort_by_their_positioning_point_on_the_regions_first_node() {
        let vertex = |x, y| RenderVertex {
            position: RealPoint3d { x, y, z: 0.0 },
            texcoord: RealPoint2d { x, y },
            normal: RealVector3d { i: 0.0, j: 0.0, k: 1.0 },
            tangent: RealVector3d::ZERO,
            binormal: RealVector3d::ZERO,
            node_indices: [0; 4],
            node_weights: [0.0; 4],
            lightmap_texcoord: RealPoint2d { x: 0.0, y: 0.0 },
            vert_color: RealVector3d::ZERO,
            texcoord1: blam_tags::math::RealPoint2d::ZERO,
        };
        let positioned = blam_tags::render_model::SortingPosition {
            position: RealPoint3d { x: 1.0, y: 2.0, z: 3.0 },
            plane: Default::default(),
            radius: 0.0,
            node_indices: [7, 0, 0, 0],
            node_weights: [1.0, 0.0, 0.0],
        };
        let part = |index_start, sort_position: Option<blam_tags::render_model::SortingPosition>| RenderMeshPart {
            material_index: 0,
            index_start,
            index_count: 3,
            part_type: GeometryPartType::Transparent,
            sort_position,
        };
        let mesh = |by_region| {
            let mut mesh = RenderMesh::new(
                vec![vertex(0.0, 0.0), vertex(1.0, 0.0), vertex(1.0, 1.0)],
                vec![0, 1, 2, 0, 1, 2],
                vec![part(0, Some(positioned)), part(3, None)],
                None,
            );
            mesh.use_region_index_for_sorting = by_region;
            mesh
        };
        let sorts = |mesh: &RenderMesh, sort| {
            let mut preview = empty_preview();
            append_render_mesh_to_preview(&mut preview, mesh, "body", "default", PartRule::Every, sort);
            preview.batches.iter().map(|batch| batch.sort_position).collect::<Vec<_>>()
        };
        let at = |point, node, farther| Some(BatchSortPosition { point, node, farther });
        let region = MeshSort::Region { region_index: 2, node: 5 };
        assert_eq!(
            sorts(&mesh(false), region),
            [at([1.0, 2.0, 3.0], 5, 0.2), at([0.0; 3], 5, 0.2)],
            "the positioning point, or the origin, on the region's node and not the point's own"
        );
        assert_eq!(
            sorts(&mesh(true), region),
            [at([0.0; 3], 5, 0.2), at([0.0; 3], 5, 0.2)],
            "a mesh that sorts by region index sorts every part from the origin"
        );
        assert_eq!(
            sorts(&mesh(false), MeshSort::Authored),
            [at([1.0, 2.0, 3.0], 7, 0.0), None],
            "Halo CE keeps its centroid on its own node"
        );
        assert_eq!(sorts(&mesh(false), MeshSort::Unsorted), [None, None]);
        assert_eq!(
            PartSort::Region(vec![4, 9]).of_mesh(3, 1),
            MeshSort::Region { region_index: 3, node: 9 }
        );
    }

    /// The node a Halo 3 region's first skinning matrix poses: the mesh's
    /// first node-map entry once the geometry has node maps, whatever its
    /// rigid node; else its rigid node; else node 0.
    #[test]
    fn a_halo_3_regions_first_matrix_is_its_first_mapped_node_else_its_rigid_node() {
        assert_eq!(region_first_node(true, Some(12), Some(3)), 12);
        assert_eq!(region_first_node(true, None, Some(3)), 0);
        assert_eq!(region_first_node(false, Some(12), Some(3)), 3);
        assert_eq!(region_first_node(false, None, None), 0);
    }

    #[test]
    fn halo_3_parts_the_colour_passes_skip_are_not_drawn() {
        let part = |part_type, material_index| RenderMeshPart {
            material_index,
            index_start: 0,
            index_count: 3,
            part_type,
            sort_position: None,
        };
        let material = |shader: &str| RenderModelPreviewMaterial {
            shader_path: shader.to_owned(),
            ..Default::default()
        };
        let materials = [material(r"levels\shaders\floor"), material("")];
        // Lightmap-only, an empty shader and a material past the end all
        // stay out; the not-drawn and shadow-only types still draw.
        assert!(!part_draws(&part(GeometryPartType::LightmapOnly, 0), &materials));
        assert!(!part_draws(&part(GeometryPartType::OpaqueShadowCasting, 1), &materials));
        assert!(!part_draws(&part(GeometryPartType::OpaqueShadowCasting, 2), &materials));
        assert!(part_draws(&part(GeometryPartType::OpaqueNotDrawn, 0), &materials));
        assert!(part_draws(&part(GeometryPartType::OpaqueShadowOnly, 0), &materials));
        assert!(part_draws(&part(GeometryPartType::Transparent, 0), &materials));
        // Only the Halo 3 family goes by it.
        let lightmap = part(GeometryPartType::LightmapOnly, 0);
        assert!(!PartRule::of(blam_tags::game::Game::Halo3).draws(&lightmap, &materials));
        assert!(PartRule::of(blam_tags::game::Game::Halo2).draws(&lightmap, &materials));
        assert!(PartRule::of(blam_tags::game::Game::Halo1).draws(&lightmap, &materials));
    }

    #[test]
    fn a_permutation_of_mesh_none_draws_nothing_whatever_its_count() {
        let permutation = |mesh_index, mesh_count| blam_tags::Permutation {
            name: String::new(),
            mesh_index,
            mesh_count,
            instance_mask: [0; 4],
        };
        let region = |permutations| blam_tags::Region {
            name: String::new(),
            permutations,
        };
        let model = RenderModel {
            regions: vec![
                region(vec![permutation(0, 1)]),
                region(vec![permutation(-1, 1)]),
                region(vec![permutation(1, 2)]),
            ],
            ..Default::default()
        };
        assert_eq!(
            preview_mesh_order(&model, 3),
            [(0, 0, 0), (2, 0, 1), (2, 0, 2)]
        );
    }

    /// Halo 3 parts follow `part_is_renderable`; a Reach render model, whose
    /// parts carry `specialized render`, keeps every part, since Reach's rule
    /// differs and those parts have renderers of their own.
    #[test]
    fn the_halo_3_part_rule_stays_with_halo_3_render_models() {
        use crate::core::game::GameId;
        let mode = u32::from_be_bytes(*b"mode");
        let cases = [
            (crate::core::test_kits::h3ek_tags(), GameId::Halo3, r"objects\vehicles\warthog\warthog", PartRule::Renderable),
            (crate::core::test_kits::hrek_tags(), GameId::HaloReach, r"objects\vehicles\human\warthog\warthog", PartRule::Every),
        ];
        let mut ran = 0;
        for (tags, game, path, expected) in cases {
            let file = tags.join(path.replace('\\', "/")).with_extension("render_model");
            if !file.is_file() {
                eprintln!("skipping {game:?}: {} not found", file.display());
                continue;
            }
            let tag = crate::core::source::read_tag_at_path(&file, Some(game), None, mode).expect("read the render model");
            assert_eq!(PartRule::of_tag(&tag), expected, "{game:?}");
            ran += 1;
        }
        eprintln!("ran {ran}");
    }

    /// A Reach kit's render model sorts its transparent parts as Halo 3's
    /// do (the region rule), while the same tag with no known game, or a
    /// Halo 4 kit's, stays on the posed-middle rule (h3sort: Reach matches
    /// Halo 3 per IDA; Halo 4 adds a material offset not carried).
    #[test]
    fn a_reach_render_model_sorts_by_region_and_halo_4s_does_not() {
        use crate::core::game::GameId;
        let mode = u32::from_be_bytes(*b"mode");
        let cases = [
            (crate::core::test_kits::hrek_tags(), GameId::HaloReach, r"objects\vehicles\human\warthog\warthog"),
            (crate::core::test_kits::kit_tags(GameId::Halo4), GameId::Halo4, r"objects\vehicles\human\warthog\warthog"),
        ];
        let mut ran = 0;
        for (tags, game, path) in cases {
            let file = tags.join(path.replace('\\', "/")).with_extension("render_model");
            if !file.is_file() {
                eprintln!("skipping {game:?}: {} not found", file.display());
                continue;
            }
            let tag = crate::core::source::read_tag_at_path(&file, Some(game), None, mode).expect("read the render model");
            let meshes = RenderModel::derive_render_meshes(&tag).expect("derive the meshes");
            let region = matches!(PartSort::of_tag(&tag, &meshes, Some(game)), PartSort::Region(_));
            assert_eq!(region, game == GameId::HaloReach, "{game:?}");
            assert_eq!(PartSort::of_tag(&tag, &meshes, None), PartSort::Unsorted, "{game:?} with no game");
            ran += 1;
        }
        eprintln!("ran {ran}");
    }

}
