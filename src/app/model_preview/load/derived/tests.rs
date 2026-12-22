use blam_sim::models::models::MODEL_ERROR_FALLBACK_COLOR;
use blam_sim::models::models::ModelErrorPoint;
use blam_sim::models::models::ModelErrorPrimitive;
use blam_sim::models::models::ModelErrorShape;
use blam_sim::models::models::RenderModelLayer;
use blam_sim::models::models::LoadedRenderModel;
use blam_sim::models::models::RenderModelMaterial;
use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
use crate::app::model_preview::state::ModelPreviewState;
use crate::app::model_preview::materials::TextureSlot;
use crate::app::model_preview::materials::resolve_model_textures;
use crate::app::TagSource;
use crate::app::model_preview::load::merge::merge_preview_append;
use crate::app::model_preview::load::overlays::hlmt_collision_overlay;
use crate::app::model_preview::load::scenario::bsp_display_name;
use blam_sim::geometry::derived_geometry::{physics_model_geometry as build_physics_preview, structure_bsp_geometry as build_sbsp_preview};
use blam_sim::scenario::scenario::{bsp_region_name, rebrand_model_region as rebrand_preview_region};
use blam_sim::geometry::derived_geometry::ass_scene::ass_scene_geometry as ass_to_preview;
use super::*;
use blam_tags::JmsFile;
use blam_sim::models::render_models::empty_preview;
use blam_tags::math::{RealPoint3d, RealQuaternion, RealVector3d};
use crate::app::model_preview::harness::kit::kit_root;
use crate::core::game::GameId;
use blam_tags::geometry::CompressionBounds;
use blam_tags::math::RealRgbColor;
use blam_tags::{AssFile, AssObjectPayload, AssTriangle};
use blam_tags::{
    AssInstance, AssMaterial, AssObject, AssVertex, JmsMaterial, JmsNode, JmsTriangle, JmsVertex,
};

/// An overlay the model names but that will not load says why, where it
/// used to come back as no overlay at all.
#[test]
fn an_overlay_that_will_not_load_says_why() {
    let Some(tags) = kit_root(GameId::Halo3) else {
        return;
    };
    let rel = "objects/vehicles/warthog/warthog.model";
    if !tags.join(rel).is_file() {
        eprintln!("skipping: BLAM_TEST_H3EK has no {rel}");
        return;
    }
    // The model alone, so its collision model has nothing to find.
    // Removed on drop too, so a failed assertion leaves nothing behind.
    let guard = crate::core::test_kits::guarded_temp_dir("lone-tag");
    let file = guard.join(rel);
    std::fs::create_dir_all(file.parent().expect("a tag path has a folder")).unwrap();
    std::fs::copy(tags.join(rel), &file).unwrap();
    let root = guard.to_path_buf();
    let model = blam_tags::TagFile::read(root.join(rel)).unwrap();
    let source = TagSource::LooseFolder {
        root: root.clone(),
        game: Some(crate::core::game::GameId::Halo3),
        definitions_root: crate::core::bundled::locate_definitions_root(),
    };
    let overlay = hlmt_collision_overlay(
        &model,
        &crate::app::model_preview::load::TagReader::new(&source),
        &Default::default(),
    );
    std::fs::remove_dir_all(&root).ok();
    let error = overlay.expect_err("a missing collision model is an error, not no overlay");
    assert!(error.starts_with("Could not load"), "{error}");
}

/// Sidewinder's collision has 54,540 edges, indexed in 16 bits past
/// 32767: every surface still closes its ring of edges into triangles.
#[test]
fn a_collision_bsp_past_32767_edges_keeps_every_surface() {
    let Some(root) = kit_root(GameId::Halo3) else {
        return;
    };
    let path =
        std::path::Path::new(&root).join("levels/dlc/sidewinder/sidewinder.scenario_structure_bsp");
    if !path.is_file() {
        eprintln!("skipping: BLAM_TEST_H3EK has no {}", path.display());
        return;
    }
    let tag = blam_tags::TagFile::read(&path).unwrap();
    let block = tag
        .root()
        .field_path("resource interface/raw_resources[0]/raw_items/collision bsp");
    let bsp = block
        .and_then(|field| field.as_block())
        .and_then(|block| block.element(0))
        .unwrap();
    let edges = bsp
        .field_path("edges")
        .and_then(|field| field.as_block())
        .unwrap()
        .len();
    let surfaces = bsp
        .field_path("surfaces")
        .and_then(|field| field.as_block())
        .unwrap()
        .len();
    assert!(edges > 32768, "{edges} edges");
    let mut by_material = std::collections::BTreeMap::new();
    // Counted ring by ring: a triangle total would let large rings hide
    // surfaces that were dropped.
    let closed = append_collision_bsp_triangles(&bsp, &mut by_material);
    assert_eq!(closed, surfaces, "surfaces whose ring closed");
}

/// With `BLAM_TEST_H3EK`: a native Halo 3 BSP's collision layer is a batch
/// per collision material, each named by its render method, so Inspect names
/// the material under the pointer, where one unnamed pink batch named none.
#[test]
fn a_bsps_collision_is_batched_by_its_collision_materials() {
    let Some(root) = kit_root(GameId::Halo3) else {
        return;
    };
    let path = std::path::Path::new(&root).join("levels/dlc/sidewinder/sidewinder.scenario_structure_bsp");
    if !path.is_file() {
        eprintln!("skipping: BLAM_TEST_H3EK has no {}", path.display());
        return;
    }
    let tag = blam_tags::TagFile::read(&path).unwrap();
    let preview = build_sbsp_preview(&tag, false, &mut Vec::new()).unwrap();
    let collision: Vec<_> = preview.batches.iter().filter(|batch| batch.region_name == COLLISION_REGION).collect();
    assert!(collision.len() > 1, "{} collision batches", collision.len());
    let surfaces: std::collections::HashSet<&str> = collision
        .iter()
        .map(|batch| preview.materials[usize::from(batch.material_index)].surface.as_str())
        .collect();
    assert_eq!(surfaces.len(), collision.len(), "one batch per material name");
    assert!(surfaces.iter().any(|surface| !surface.is_empty()), "named: {surfaces:?}");
    for batch in &collision {
        let surface = &preview.materials[usize::from(batch.material_index)].surface;
        assert_eq!(batch.layer, RenderModelLayer::Collision);
        assert_eq!(batch.flat_color, Some(collision_material_color(surface)));
        assert!(!surface.contains('\\'), "a basename, not a path: {surface}");
    }
}

/// Surface 0's ring: edge 0 leads to 1, 1 to 2, and 2 back to 1, so the walk
/// circles without ever returning to its first edge.
fn ring_edges(last_forward: i128) -> impl Fn(i128) -> Option<EdgeRow> {
    move |at| match at {
        0 => Some((0, 1, 1, -1, 0, 1)),
        1 => Some((1, 2, 2, -1, 0, 1)),
        2 => Some((2, 0, last_forward, -1, 0, 1)),
        _ => None,
    }
}

fn ring_vertex(at: i128) -> Option<[f32; 3]> {
    [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        .get(usize::try_from(at).ok()?)
        .copied()
}

#[test]
fn a_surface_ring_that_skips_its_first_edge_draws_nothing() {
    assert_eq!(surface_ring(0, 0, 14, ring_edges(1), ring_vertex), None);
}

#[test]
fn a_surface_ring_that_comes_back_to_its_first_edge_keeps_every_corner() {
    assert_eq!(
        surface_ring(0, 0, 14, ring_edges(0), ring_vertex),
        Some(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]])
    );
}

// The derived-preview builders' non-drawing halves: JMS/ASS scenes into
// preview geometry, physics primitives into meshes, and the merge/rename
// plumbing the hlmt overlays and the scenario composite stand on.
//
// Everything here is pure geometry — no tag files, no GL — because that is
// the half that can be wrong quietly: a missed ÷100 draws a BSP a hundred
// times too big, a bad winding turns a hull inside out, and both look like
// "the preview is broken" with no error anywhere.

fn jms_vertex(x: f32, y: f32, z: f32) -> JmsVertex {
    JmsVertex {
        position: RealPoint3d { x, y, z },
        normal: RealVector3d {
            i: 0.0,
            j: 0.0,
            k: 1.0,
        },
        tangent: None,
        binormal: None,
        node_sets: Vec::new(),
        uvs: Vec::new(),
        color: None,
    }
}

/// A Halo CE structure BSP's collision JMS lands as a batch per collision
/// material, each named and coloured by it, faces of one material together
/// though they come apart; a face naming no material takes no name and
/// collision's pink.
#[test]
fn a_ce_bsps_collision_is_batched_by_material() {
    let material = |name: &str| JmsMaterial { name: name.to_owned(), material_name: String::new() };
    let face = |material: i32, first: u32| JmsTriangle { material, v: [first, first + 1, first + 2], region: 0 };
    let jms = JmsFile {
        materials: vec![material("metal"), material("grass")],
        vertices: (0..12).map(|index| jms_vertex(index as f32 * 100.0, (index % 3) as f32 * 100.0, 0.0)).collect(),
        triangles: vec![face(0, 0), face(1, 3), face(0, 6), face(-1, 9)],
        ..Default::default()
    };
    let mut preview = empty_preview();
    append_jms_collision_by_material(&mut preview, &jms);
    let batches: Vec<(&str, u32, Option<[u8; 3]>)> = preview
        .batches
        .iter()
        .map(|batch| {
            let surface = preview.materials[usize::from(batch.material_index)].surface.as_str();
            (surface, batch.index_count, batch.flat_color)
        })
        .collect();
    assert_eq!(
        batches,
        [
            ("metal", 6, Some(collision_material_color("metal"))),
            ("grass", 3, Some(collision_material_color("grass"))),
            ("", 3, Some(COLLISION_COLOR)),
        ]
    );
    assert!(preview.batches.iter().all(|batch| batch.region_name == COLLISION_REGION
        && batch.layer == RenderModelLayer::Collision));
    assert_eq!(preview.regions.len(), 1, "one toggle for the layer");
}

#[test]
fn collision_cells_keep_variant_names_and_remap_bones_by_name() {
    let mut vertices = vec![
        jms_vertex(0.0, 0.0, 0.0),
        jms_vertex(100.0, 0.0, 0.0),
        jms_vertex(0.0, 100.0, 0.0),
    ];
    for vertex in &mut vertices {
        vertex.node_sets = vec![(0, 1.0)];
    }
    let collision_node = JmsNode {
        name: "spine".to_owned(),
        parent: -1,
        rotation: RealQuaternion::IDENTITY,
        translation: RealPoint3d::ZERO,
    };
    let target_skeleton = vec![
        JmsNode {
            name: "pelvis".to_owned(),
            ..collision_node.clone()
        },
        collision_node.clone(),
    ];
    let jms = JmsFile {
        nodes: vec![collision_node],
        // CE JMS keeps its region table for file output as well as carrying
        // the permutation/region cell in the material label. The cell label
        // must win or every triangle becomes the first region + `default`.
        regions: vec!["wrong fallback".to_owned()],
        materials: vec![JmsMaterial {
            name: "metal".to_owned(),
            material_name: "(1) major armor".to_owned(),
        }],
        vertices,
        triangles: vec![JmsTriangle {
            material: 0,
            v: [0, 1, 2],
            region: 0,
        }],
        ..Default::default()
    };
    let mut preview = empty_preview();
    append_collision_jms(&mut preview, &jms, Some(&target_skeleton));

    assert_eq!(preview.batches[0].region_name, "armor");
    assert_eq!(preview.batches[0].permutation_name, "major");
    assert_eq!(preview.batches[0].layer, RenderModelLayer::Collision);
    assert_eq!(preview.vertices[0].node_indices[0], 1.0);
    assert_eq!(preview.vertices[0].node_weights[0], 1.0);
}

/// A face with no material (a negative index) has no surface name: it does
/// not take material 0's name and colour.
#[test]
fn a_collision_face_with_no_material_takes_no_surface() {
    let jms = JmsFile {
        materials: vec![JmsMaterial {
            name: "metal".to_owned(),
            material_name: "default default".to_owned(),
        }],
        vertices: vec![
            jms_vertex(0.0, 0.0, 0.0),
            jms_vertex(100.0, 0.0, 0.0),
            jms_vertex(0.0, 100.0, 0.0),
        ],
        triangles: vec![JmsTriangle {
            material: -1,
            v: [0, 1, 2],
            region: 0,
        }],
        ..Default::default()
    };
    let mut preview = empty_preview();
    append_collision_jms(&mut preview, &jms, None);
    assert_eq!(preview.batches.len(), 1);
    let material = preview.batches[0].material_index as usize;
    assert_eq!(preview.materials[material].surface, "", "not material 0's name");
}

#[test]
fn collision_error_points_follow_the_same_bind_pose_as_the_mesh() {
    let half_turn = std::f32::consts::FRAC_1_SQRT_2;
    let collision = JmsFile {
        nodes: vec![JmsNode {
            name: "spine".to_owned(),
            parent: -1,
            rotation: RealQuaternion::IDENTITY,
            translation: RealPoint3d::ZERO,
        }],
        ..Default::default()
    };
    let skeleton = vec![
        JmsNode {
            name: "pelvis".to_owned(),
            parent: -1,
            rotation: RealQuaternion::IDENTITY,
            translation: RealPoint3d::ZERO,
        },
        JmsNode {
            name: "spine".to_owned(),
            parent: 0,
            rotation: RealQuaternion {
                i: half_turn,
                j: 0.0,
                k: 0.0,
                w: half_turn,
            },
            translation: RealPoint3d {
                x: 100.0,
                y: 200.0,
                z: 300.0,
            },
        },
    ];
    let point = ModelErrorPoint {
        position: [0.0, 1.0, 0.0],
        node_indices: [0, -1, -1, -1],
        node_weights: [1.0, 0.0, 0.0, 0.0],
    };
    let mut errors = vec![ModelErrorPrimitive {
        label: "open edge".into(),
        non_critical: false,
        color: MODEL_ERROR_FALLBACK_COLOR,
        layer: RenderModelLayer::Collision,
        shape: ModelErrorShape::Vector {
            point,
            normal: [0.0, 1.0, 0.0],
            length: 1.0,
        },
    }];

    pose_collision_errors(&mut errors, &collision, &skeleton);

    let ModelErrorShape::Vector { point, normal, .. } = &errors[0].shape else {
        panic!("expected vector error");
    };
    assert_eq!(point.node_indices[0], 1, "bone remapped by name");
    assert!((point.position[0] - 1.0).abs() < 0.001);
    assert!((point.position[1] - 2.0).abs() < 0.001);
    assert!((point.position[2] - 4.0).abs() < 0.001);
    assert!(normal[1].abs() < 0.001 && (normal[2] - 1.0).abs() < 0.001);
}

#[test]
fn physics_shapes_are_placed_and_weighted_by_their_parent_bone() {
    let source_node = JmsNode {
        name: "spine".to_owned(),
        parent: -1,
        rotation: RealQuaternion::IDENTITY,
        translation: RealPoint3d {
            x: 100.0,
            y: 0.0,
            z: 0.0,
        },
    };
    let target_skeleton = vec![
        JmsNode {
            name: "pelvis".to_owned(),
            ..source_node.clone()
        },
        source_node.clone(),
    ];
    let jms = JmsFile {
        nodes: vec![source_node],
        ..Default::default()
    };
    let mut vertices = Vec::new();
    append_physics_shape(
        &mut vertices,
        &[([0.25, 0.0, 0.0], [0.0, 0.0, 1.0])],
        0,
        &jms,
        Some(&target_skeleton),
    );

    assert_eq!(vertices[0].position, [1.25, 0.0, 0.0]);
    assert_eq!(vertices[0].node_indices[0], 1.0);
    assert_eq!(vertices[0].node_weights[0], 1.0);
}

#[test]
fn a_sphere_tessellates_onto_its_own_surface() {
    let mut triples = Vec::new();
    push_sphere(
        &mut triples,
        &RealQuaternion::IDENTITY,
        [100.0, 0.0, 0.0],
        50.0,
    );
    assert!(!triples.is_empty());
    for (position, normal) in &triples {
        // Centered at 1.0 world units, radius 0.5.
        let d = ((position[0] - 1.0).powi(2) + position[1].powi(2) + position[2].powi(2)).sqrt();
        assert!(
            (d - 0.5).abs() < 0.01,
            "vertex off the sphere: {position:?}"
        );
        let len = (normal[0].powi(2) + normal[1].powi(2) + normal[2].powi(2)).sqrt();
        assert!((len - 1.0).abs() < 0.01, "non-unit normal");
    }
}

#[test]
fn a_box_tessellates_to_its_full_extents() {
    let shape = blam_tags::JmsBox {
        name: String::new(),
        parent: -1,
        material: 0,
        rotation: RealQuaternion::IDENTITY,
        translation: RealPoint3d {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        width: 200.0,
        length: 100.0,
        height: 50.0,
    };
    let mut triples = Vec::new();
    push_box(&mut triples, &shape);
    assert_eq!(triples.len(), 36, "6 faces × 2 triangles × 3 vertices");
    let max = |axis: usize| {
        triples
            .iter()
            .map(|(p, _)| p[axis].abs())
            .fold(0.0f32, f32::max)
    };
    // Full extents 200/100/50 cm → half extents 1.0/0.5/0.25 world units.
    assert!((max(0) - 1.0).abs() < 1e-4);
    assert!((max(1) - 0.5).abs() < 1e-4);
    assert!((max(2) - 0.25).abs() < 1e-4);
}

#[test]
fn a_capsule_spans_bottom_cap_to_top_cap() {
    let capsule = blam_tags::JmsCapsule {
        name: String::new(),
        parent: -1,
        material: 0,
        rotation: RealQuaternion::IDENTITY,
        translation: RealPoint3d {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        height: 100.0,
        radius: 25.0,
    };
    let mut triples = Vec::new();
    push_capsule(&mut triples, &capsule);
    assert!(!triples.is_empty());
    let (mut min_z, mut max_z) = (f32::INFINITY, f32::NEG_INFINITY);
    for (position, _) in &triples {
        min_z = min_z.min(position[2]);
        max_z = max_z.max(position[2]);
    }
    // Anchored at the bottom-cap center: caps extend a radius past each end.
    assert!((min_z - -0.25).abs() < 0.01, "bottom cap at {min_z}");
    assert!((max_z - 1.25).abs() < 0.01, "top cap at {max_z}");
}

/// Every hull face must point away from the shape's centroid — an inside-out
/// hull culls to nothing and reads as "physics preview is empty".
#[test]
fn a_convex_hull_winds_every_face_outward() {
    let corners = [
        [-100.0, -100.0, -100.0],
        [100.0, -100.0, -100.0],
        [-100.0, 100.0, -100.0],
        [100.0, 100.0, -100.0],
        [-100.0, -100.0, 100.0],
        [100.0, -100.0, 100.0],
        [-100.0, 100.0, 100.0],
        [100.0, 100.0, 100.0],
    ];
    let convex = blam_tags::JmsConvex {
        name: String::new(),
        parent: -1,
        material: 0,
        rotation: RealQuaternion::IDENTITY,
        translation: RealPoint3d {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        vertices: corners
            .iter()
            .map(|[x, y, z]| RealPoint3d {
                x: *x,
                y: *y,
                z: *z,
            })
            .collect(),
    };
    let mut triples = Vec::new();
    push_convex(&mut triples, &convex);
    assert!(!triples.is_empty(), "a cube's corners must produce a hull");
    for face in triples.as_chunks::<3>().0.iter() {
        let (a, b, c) = (face[0].0, face[1].0, face[2].0);
        let normal = face[0].1;
        let center = [
            (a[0] + b[0] + c[0]) / 3.0,
            (a[1] + b[1] + c[1]) / 3.0,
            (a[2] + b[2] + c[2]) / 3.0,
        ];
        // The hull is centered on the origin, so outward == away from origin.
        let outward = center[0] * normal[0] + center[1] * normal[1] + center[2] * normal[2];
        assert!(outward > 0.0, "face wound inward: {center:?} {normal:?}");
    }
}

fn ass_vertex(x: f32, y: f32, z: f32) -> AssVertex {
    AssVertex {
        position: RealPoint3d { x, y, z },
        normal: RealVector3d {
            i: 0.0,
            j: 0.0,
            k: 1.0,
        },
        color: RealRgbColor {
            red: 0.0,
            green: 0.0,
            blue: 0.0,
        },
        node_set: Vec::new(),
        uvs: Vec::new(),
    }
}

fn ass_mesh(material: i32) -> AssObject {
    AssObject {
        xref_filepath: String::new(),
        xref_objectname: String::new(),
        payload: AssObjectPayload::Mesh {
            vertices: vec![
                ass_vertex(0.0, 0.0, 0.0),
                ass_vertex(100.0, 0.0, 0.0),
                ass_vertex(0.0, 100.0, 0.0),
            ],
            triangles: vec![AssTriangle {
                material,
                v: [0, 1, 2],
            }],
        },
    }
}

fn ass_material(name: &str) -> AssMaterial {
    AssMaterial {
        name: name.to_owned(),
        material_name: String::new(),
        bm_strings: Vec::new(),
    }
}

/// The special ASS layers land in their own regions with their own colors;
/// ordinary shaders land in `render`, scaled and placed by their instance.
#[test]
fn ass_scenes_split_into_layer_regions_and_apply_instance_transforms() {
    let ass = AssFile {
        materials: vec![ass_material("some_shader"), ass_material("+portal")],
        objects: vec![ass_mesh(0), ass_mesh(1)],
        instances: vec![
            AssInstance {
                object_index: 0,
                local_translation: RealPoint3d {
                    x: 100.0,
                    y: 0.0,
                    z: 0.0,
                },
                ..Default::default()
            },
            AssInstance {
                object_index: 1,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let preview = ass_to_preview(&ass, false);

    let regions: Vec<&str> = preview
        .regions
        .iter()
        .map(|region| region.name.as_str())
        .collect();
    assert_eq!(regions, ["render", "portals"]);
    // The render instance sits 100 cm along X: its first vertex lands ÷100 at
    // exactly one world unit.
    assert_eq!(preview.vertices[0].position, [1.0, 0.0, 0.0]);
    let portal_batch = preview
        .batches
        .iter()
        .find(|batch| batch.region_name == "portals")
        .expect("portal layer batch");
    assert!(
        portal_batch.flat_color.is_some(),
        "layers keep fixed colors"
    );
    let render_batch = preview
        .batches
        .iter()
        .find(|batch| batch.region_name == "render")
        .expect("render batch");
    assert_eq!(render_batch.flat_color, None, "shaders use the palette");

    // The scenario composite asks for render only.
    let render_only = ass_to_preview(&ass, true);
    assert!(
        render_only
            .batches
            .iter()
            .all(|batch| batch.region_name == "render"),
        "render_only must drop the marker layers"
    );
}

/// The @collision_only layer is what the standalone sbsp preview shows as its
/// collision toggle.
#[test]
fn the_ass_collision_layer_becomes_the_collision_region() {
    let ass = AssFile {
        materials: vec![ass_material("@collision_only")],
        objects: vec![ass_mesh(0)],
        instances: vec![AssInstance::default()],
        ..Default::default()
    };
    let preview = ass_to_preview(&ass, false);
    assert_eq!(preview.regions.len(), 1);
    assert_eq!(preview.regions[0].name, COLLISION_REGION);
    // Drawn as the collision overlay, as a tag-built BSP's collision is.
    assert!(!preview.batches.is_empty());
    assert!(
        preview
            .batches
            .iter()
            .all(|batch| batch.layer == RenderModelLayer::Collision)
    );
}

/// An ASS-built BSP's collision (Halo 2's, every structure BSP drawn
/// through the ASS builder) is drawn per collision material, as a tag-built
/// BSP's is: each `@` material's faces name its shader and take its colour,
/// the `@collision_only` marker's name nothing and keep collision pink, and
/// all of them stay in the collision region (PR142-D-preview-09).
#[test]
fn ass_collision_faces_are_coloured_and_named_by_collision_material() {
    use blam_sim::geometry::derived_geometry::collision_material_color;
    let ass = AssFile {
        materials: vec![ass_material("@rock"), ass_material("@metal"), ass_material("@collision_only"), ass_material("stone")],
        objects: vec![ass_mesh(0), ass_mesh(1), ass_mesh(2), ass_mesh(3)],
        instances: (0..4).map(|object_index| AssInstance { object_index, ..AssInstance::default() }).collect(),
        ..Default::default()
    };
    let preview = ass_to_preview(&ass, false);
    let collision: Vec<(&str, Option<[u8; 3]>)> = preview
        .batches
        .iter()
        .filter(|batch| batch.region_name == COLLISION_REGION)
        .map(|batch| (preview.materials[usize::from(batch.material_index)].surface.as_str(), batch.flat_color))
        .collect();
    assert_eq!(
        collision,
        [
            ("rock", Some(collision_material_color("rock"))),
            ("metal", Some(collision_material_color("metal"))),
            ("", Some(COLLISION_COLOR)),
        ]
    );
    assert_ne!(collision_material_color("rock"), collision_material_color("metal"), "the two materials draw apart");
    // A render shader is neither collision nor named as a collision material.
    let render = preview.batches.iter().find(|batch| batch.region_name == "render").expect("the render face");
    assert_eq!(render.flat_color, None);
    assert_eq!(preview.materials[usize::from(render.material_index)].surface, "");
}

/// Merging offsets vertices, indices, and material references — an overlay
/// whose indices still pointed at its own vertex 0 would draw garbage out of
/// the render model's buffer.
#[test]
fn merging_an_overlay_offsets_every_reference() {
    let triangle = |z: f32| [([0.0, 0.0, z], [0.0, 0.0, 1.0]), ([1.0, 0.0, z], [0.0, 0.0, 1.0]), ([0.0, 1.0, z], [0.0, 0.0, 1.0])];
    let mut dst = empty_preview();
    push_derived_batch(&mut dst, "render", None, &triangle(0.0));
    let mut src = empty_preview();
    push_derived_batch(&mut src, COLLISION_REGION, Some(COLLISION_COLOR), &triangle(2.0));

    merge_preview_append(&mut dst, &src);

    assert_eq!(dst.vertices.len(), 6);
    assert_eq!(dst.batches.len(), 2);
    let merged = &dst.batches[1];
    assert_eq!(merged.region_name, COLLISION_REGION);
    assert_eq!(merged.material_index, 1, "materials must offset");
    let first_index = dst.indices[merged.index_start as usize];
    assert_eq!(first_index, 3, "indices must offset past dst's vertices");
    assert_eq!(
        dst.regions.len(),
        2,
        "the overlay's region joins the region list as its toggle"
    );

    // A region both have keeps the render model's permutations: the
    // overlay's would be choices that show nothing of the render model.
    dst.regions[0].permutations = vec!["default".to_owned()];
    let mut overlay = empty_preview();
    overlay.regions = vec![RenderModelPreviewRegion {
        name: dst.regions[0].name.clone(),
        permutations: vec!["damaged".to_owned()],
    }];
    merge_preview_append(&mut dst, &overlay);
    assert_eq!(dst.regions[0].permutations, ["default"]);
    assert!(dst.bounds_max[2] >= 2.0 - 1e-4, "bounds must expand");
}

/// One triangle drawn with the second of two materials.
fn two_material_triangle() -> LoadedRenderModel {
    let mut src = empty_preview();
    src.materials = vec![RenderModelMaterial::default(); 2];
    src.vertices = vec![blam_sim::models::models::RenderModelVertex::default(); 3];
    src.indices = vec![0, 1, 2];
    src.batches = vec![blam_sim::models::models::RenderModelBatch {
        index_count: 3,
        material_index: 1,
        ..Default::default()
    }];
    src
}

#[test]
fn a_merge_whose_materials_overflow_sixteen_bits_is_refused() {
    let full = || {
        let mut dst = empty_preview();
        dst.materials = vec![RenderModelMaterial::default(); usize::from(u16::MAX)];
        dst
    };
    let mut dst = full();
    merge_preview_append(&mut dst, &two_material_triangle());
    assert_eq!(dst.materials.len(), usize::from(u16::MAX), "nothing joins");
    assert!(dst.batches.is_empty(), "no batch points at a clamped material");

    let mut dst = full();
    crate::app::model_preview::load::merge::merge_attached(
        &mut dst,
        two_material_triangle(),
        blam_sim::objects::object_markers::MarkerFrame::ORIGIN,
        blam_sim::objects::object_markers::MarkerFrame::ORIGIN,
        1,
        "gun",
        None,
    );
    assert_eq!(dst.materials.len(), usize::from(u16::MAX), "nothing attaches");
    assert!(dst.batches.is_empty() && dst.vertices.is_empty());
}

/// An attached object's instance placements draw as its variant chooses
/// them: the placements its variant's instance group picks that the
/// permutation it shows allows, under the region that allows them. They
/// used to keep no placement key and an empty region, so none drew.
#[test]
fn an_attached_objects_chosen_instances_draw_with_it() {
    use blam_sim::models::render_model_markers::ModelRegionSelection;
    use blam_sim::models::models::ModelVariant;
    use blam_sim::models::models::RenderModelBatch;
    use blam_sim::models::render_models_merge::{AttachedVariant, merge_attached};
    // Each batch draws its own triangle: batch `at` the indices from 3 * at.
    let batch = |at: u32, region: &str| RenderModelBatch {
        region_name: region.to_owned(),
        permutation_name: if region.is_empty() { String::new() } else { "base".to_owned() },
        index_start: 3 * at,
        index_count: 3,
        ..Default::default()
    };
    let mut other = empty_preview();
    other.vertices = vec![blam_sim::models::models::RenderModelVertex::default(); 3];
    other.indices = [0, 1, 2].repeat(4);
    other.materials = vec![RenderModelMaterial::default()];
    other.regions = vec![RenderModelPreviewRegion {
        name: "hull".to_owned(),
        permutations: vec!["base".to_owned(), "alt".to_owned()],
    }];
    // The hull, then one batch for each of placements 0, 1 and 2.
    other.batches = vec![batch(0, "hull"), batch(1, ""), batch(2, ""), batch(3, "")];
    for placement in 0..3 {
        other.instances.batches.insert(placement + 1, placement);
    }
    other.instances.names = vec!["a".to_owned(), "b".to_owned(), "c".to_owned()];
    let masks = other.instances.masks.entry("hull".to_owned()).or_default();
    masks.insert("base".to_owned(), 0b011);
    masks.insert("alt".to_owned(), 0b100);
    let variant = ModelVariant {
        name: "default".to_owned(),
        regions: [("hull".to_owned(), "base".to_owned())].into(),
        hidden_regions: Default::default(),
        muted_nodes: Vec::new(),
    };
    // The group picks 1 and 2; `base` allows 0 and 1: placement 1 alone.
    let chosen = AttachedVariant {
        variant: Some(variant),
        instances: 0b110,
        region_sort_orders: Default::default(),
    };
    let origin = blam_sim::objects::object_markers::MarkerFrame::ORIGIN;
    let mut dst = empty_preview();
    merge_attached(&mut dst, other, origin, origin, 1, "gun", Some(&chosen));
    let drawn: Vec<_> = dst
        .batches
        .iter()
        .map(|batch| (batch.region_name.as_str(), batch.permutation_name.as_str()))
        .collect();
    assert_eq!(drawn, [("gun: hull", "base"), ("gun: hull", "base")]);
    assert_eq!(dst.batches[1].index_start, 6, "placement 1's own triangles");
    assert!(dst.instances.batches.is_empty(), "the parent's mask never chooses them");

    let mut state = ModelPreviewState::default();
    state.region_selections.insert(
        "gun: hull".to_owned(),
        ModelRegionSelection { enabled: true, permutation: "base".to_owned() },
    );
    let visible = crate::app::model_preview::frame::visible_batch_indices(&dst, &state);
    assert_eq!(visible, [0, 1]);
}

#[test]
fn a_merge_that_just_fits_sixteen_bits_keeps_its_material() {
    let mut dst = empty_preview();
    dst.materials = vec![RenderModelMaterial::default(); usize::from(u16::MAX) - 1];
    merge_preview_append(&mut dst, &two_material_triangle());
    assert_eq!(dst.batches.len(), 1);
    assert_eq!(dst.batches[0].material_index, u16::MAX);
}

#[test]
fn rebranding_collapses_a_bsp_into_one_toggle() {
    let ass = AssFile {
        materials: vec![ass_material("shader"), ass_material("+portal")],
        objects: vec![ass_mesh(0), ass_mesh(1)],
        instances: vec![
            AssInstance {
                object_index: 0,
                ..Default::default()
            },
            AssInstance {
                object_index: 1,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mut preview = ass_to_preview(&ass, false);
    rebrand_preview_region(&mut preview, "010_jungle");
    assert_eq!(preview.regions.len(), 1);
    assert_eq!(preview.regions[0].name, "010_jungle");
    assert!(
        preview
            .batches
            .iter()
            .all(|batch| batch.region_name == "010_jungle")
    );
}

/// Instanced geometry lands where its basis puts it — a swapped basis or a
/// missed scale scatters a level's crates and railings into the wrong rooms.
#[test]
fn an_instance_placement_applies_basis_scale_and_position() {
    let placement = InstancePlacement {
        // A quarter-turn: local X maps to world Y, local Y to world -X.
        forward: [0.0, 1.0, 0.0],
        left: [-1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
        position: [10.0, 20.0, 30.0],
        scale: 2.0,
    };
    assert_eq!(placement.apply([1.0, 0.0, 0.0]), [10.0, 22.0, 30.0]);
    assert_eq!(placement.apply([0.0, 1.0, 0.0]), [8.0, 20.0, 30.0]);
    // Normals rotate but never scale or translate.
    assert_eq!(placement.rotate([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]);

    // A zero or garbage scale falls back to 1 rather than collapsing the
    // instance into a point.
    let degenerate = InstancePlacement {
        scale: 0.0,
        ..InstancePlacement::identity()
    };
    assert_eq!(degenerate.apply([3.0, 0.0, 0.0]), [3.0, 0.0, 0.0]);
}

/// Winding flips only when an ODD number of compression axes mirror.
#[test]
fn compression_mirroring_flips_winding_only_on_odd_axes() {
    let mut bounds = CompressionBounds::identity();
    assert!(!bounds_axis_flip(&bounds), "identity never flips");

    bounds.pos_compressed = true;
    assert!(!bounds_axis_flip(&bounds), "no mirrored axis");
    (bounds.px_min, bounds.px_max) = (1.0, -1.0);
    assert!(bounds_axis_flip(&bounds), "one mirrored axis flips");
    (bounds.py_min, bounds.py_max) = (1.0, -1.0);
    assert!(!bounds_axis_flip(&bounds), "two mirrors cancel");
}

#[test]
fn a_bsp_toggle_shows_the_reference_leaf() {
    assert_eq!(
        bsp_display_name("levels\\solo\\010_jungle\\010_jungle"),
        "010_jungle"
    );
    assert_eq!(bsp_display_name("010_jungle"), "010_jungle");
}

#[test]
fn two_bsps_sharing_a_leaf_land_in_two_regions() {
    let bsps = vec![
        Some(r"levels\a\x\bsp".to_owned()),
        Some(r"levels\b\x\BSP".to_owned()),
        Some(r"levels\a\x\other".to_owned()),
        None,
    ];
    assert_eq!(bsp_region_name(&bsps, 0), "levels\\a\\x\\bsp");
    assert_eq!(bsp_region_name(&bsps, 1), "levels\\b\\x\\BSP");
    assert_eq!(bsp_region_name(&bsps, 2), "other");
}

/// The scenario BSP selection invalidates the cached preview; the overlay
/// toggles must NOT — they are draw-time filters over geometry a worker
/// merged in once, and re-parsing collision and physics tags on the UI
/// thread for every tick is exactly the freeze this design removed.
#[test]
fn overlay_toggles_never_invalidate_but_the_bsp_selection_does() {
    let mut state = ModelPreviewState {
        loaded_key: Some("file:a.model".to_owned()),
        data: Some(Err("placeholder".to_owned())),
        ..Default::default()
    };
    state.campaign_evolved.loaded_high_detail = state.campaign_evolved.high_detail;
    assert!(!state.needs_preview_load("file:a.model"));

    state.show_collision = true;
    state.show_physics = true;
    state.show_render = false;
    assert!(
        !state.needs_preview_load("file:a.model"),
        "overlay toggles are frame-level filters, never rebuilds"
    );

    state.scenario_bsp_selection.insert(2);
    assert!(state.needs_preview_load("file:a.model"));
    state.loaded.scenario_selection.insert(2);
    assert!(!state.needs_preview_load("file:a.model"));

    assert!(state.needs_preview_load("file:b.model"), "a different tag");
}

/// Point this at an editing kit's `tags` folder to run the derived builders
/// against real collision, physics, and BSP tags. Absent, this self-skips.
const KIT_TAGS_ENV: &str = "BABOON_MODEL_KIT";

#[test]
fn real_kit_collision_physics_and_bsp_tags_build_previews() {
    let Some(tags_root) = std::env::var_os(KIT_TAGS_ENV).map(std::path::PathBuf::from) else {
        eprintln!("skipping: set {KIT_TAGS_ENV} to an editing kit's tags folder");
        return;
    };
    if !tags_root.is_dir() {
        eprintln!("skipping: {} is not a folder", tags_root.display());
        return;
    }

    let mut built = 0usize;
    let collect = |extension: &str, take: usize| -> Vec<std::path::PathBuf> {
        walkdir::WalkDir::new(&tags_root)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|found| {
                found.file_type().is_file()
                    && found
                        .path()
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
            })
            .map(|found| found.path().to_path_buf())
            .take(take)
            .collect()
    };

    for path in collect("collision_model", 10) {
        let Ok(tag) =
            crate::core::source::read_tag_at_path(&path, None, None, u32::from_be_bytes(*b"coll"))
        else {
            continue;
        };
        if let Ok(preview) = build_collision_preview(&tag, None) {
            assert!(!preview.vertices.is_empty(), "{}", path.display());
            built += 1;
        }
    }
    for path in collect("physics_model", 10) {
        let Ok(tag) =
            crate::core::source::read_tag_at_path(&path, None, None, u32::from_be_bytes(*b"phmo"))
        else {
            continue;
        };
        if let Ok(preview) = build_physics_preview(&tag, None) {
            assert!(!preview.vertices.is_empty(), "{}", path.display());
            built += 1;
        }
    }
    for path in collect("scenario_structure_bsp", 2) {
        let Ok(tag) =
            crate::core::source::read_tag_at_path(&path, None, None, u32::from_be_bytes(*b"sbsp"))
        else {
            continue;
        };
        if let Ok(preview) = build_sbsp_preview(&tag, false, &mut Vec::new()) {
            assert!(!preview.vertices.is_empty(), "{}", path.display());
            assert!(
                preview.regions.iter().any(|region| region.name == "render"),
                "{} produced no render layer",
                path.display()
            );
            built += 1;
        }
    }
    assert!(
        built > 0,
        "nothing under {} built a preview",
        tags_root.display()
    );
    eprintln!("built {built} derived previews from the real kit");
}

// The textured BSP contract against a real kit: the native H3 decode must
// keep UVs, tangent frames, and the materials block's shader paths — the
// three things the ASS text path lost, and the three things diffuse, normal
// mapping, and alpha-test each depend on.

/// Point `BABOON_MODEL_KIT` at an H3-family kit's `tags` folder to run this
/// against real BSPs; absent, it self-skips like the other fixture tests.
///
/// Several candidates rather than the first found: a working kit accumulates
/// converted and experimental BSPs whose materials are legitimately empty, and
/// the contract only claims that a *shipped* BSP keeps its shading inputs — so
/// one candidate passing the full chain is the assertion.
#[test]
fn a_real_bsps_render_layer_keeps_uvs_tangents_and_shader_paths() {
    let Some(tags_root) = std::env::var_os(KIT_TAGS_ENV).map(std::path::PathBuf::from) else {
        eprintln!("skipping: set {KIT_TAGS_ENV} to an editing kit's tags folder");
        return;
    };
    let candidates: Vec<std::path::PathBuf> = walkdir::WalkDir::new(&tags_root)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|found| {
            found.file_type().is_file()
                && found.path().extension().is_some_and(|extension| {
                    extension.eq_ignore_ascii_case("scenario_structure_bsp")
                })
        })
        .map(|found| found.path().to_path_buf())
        .take(8)
        .collect();
    if candidates.is_empty() {
        eprintln!(
            "skipping: no .scenario_structure_bsp under {}",
            tags_root.display()
        );
        return;
    }

    let source = TagSource::LooseFolder {
        root: tags_root.clone(),
        game: Some(GameId::Halo3),
        definitions_root: std::path::PathBuf::new(),
    };
    for path in &candidates {
        let Ok(tag) =
            crate::core::source::read_tag_at_path(path, None, None, u32::from_be_bytes(*b"sbsp"))
        else {
            continue;
        };
        let Ok(preview) = build_sbsp_preview(&tag, false, &mut Vec::new()) else {
            continue;
        };
        let with_shader = preview
            .materials
            .iter()
            .filter(|material| !material.shader_path.is_empty())
            .count();
        eprintln!(
            "{}: {} vertices, {} batches, {with_shader}/{} materials with shaders",
            path.display(),
            preview.vertices.len(),
            preview.batches.len(),
            preview.materials.len(),
        );
        if with_shader == 0 {
            continue;
        }

        // UVs must not all be zero, or every texture would smear one texel.
        let nonzero_uv = preview
            .vertices
            .iter()
            .filter(|vertex| vertex.texcoord[0].abs() > 0.001 || vertex.texcoord[1].abs() > 0.001)
            .count();
        assert!(
            nonzero_uv > preview.vertices.len() / 4,
            "{}: UVs did not survive the decode",
            path.display()
        );
        // Tangent frames must survive for normal mapping to perturb.
        let with_tangent = preview
            .vertices
            .iter()
            .filter(|vertex| {
                let t = vertex.tangent;
                (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt() > 0.5
            })
            .count();
        assert!(
            with_tangent > preview.vertices.len() / 4,
            "{}: tangent frames did not survive the decode",
            path.display()
        );

        let sample: Vec<RenderModelMaterial> =
            preview.materials.iter().take(12).cloned().collect();
        let resolved = resolve_model_textures(&source, None, &sample, true);
        let base = resolved
            .iter()
            .filter(|material| material.get(TextureSlot::Base).is_some())
            .count();
        let bump = resolved
            .iter()
            .filter(|material| material.get(TextureSlot::Bump).is_some())
            .count();
        eprintln!(
            "  of {} sampled materials: {base} diffuse, {bump} normal maps resolved",
            sample.len()
        );
        assert!(base > 0, "{}: no diffuse maps resolved", path.display());
        assert!(bump > 0, "{}: no normal maps resolved", path.display());
        return;
    }
    panic!(
        "none of {} candidate BSPs under {} carried shader materials",
        candidates.len(),
        tags_root.display()
    );
}

/// With `BLAM_TEST_HCEEK` (issue 17): a Halo CE structure BSP opened on its
/// own previews its render geometry a batch per lightmap material, each
/// naming that material's `shader` with the vertices' UVs, so every shader
/// resolves to CE passes and none is reported untextured. The JMS path drew
/// one shaderless batch: "1 of 1 materials untextured", and the CE game frame
/// had no passes to build. The control: the collision layer's materials name
/// no shader and resolve to none, and the note leaves them out.
#[test]
fn a_halo_ce_bsp_draws_its_lightmap_materials_shaders() {
    use crate::app::model_preview::harness::kit::{kit_entry, kit_names, kit_source};
    use crate::app::model_preview::panel::texture_resolve_note;
    let Some(source) = kit_source(GameId::HaloCe) else {
        return;
    };
    let names = kit_names(source.definitions_root().unwrap(), GameId::HaloCe).unwrap();
    let root = source.loose_root().unwrap().to_path_buf();
    for path in [r"levels\test\bloodgulch\bloodgulch", r"levels\a10\a10a", r"levels\c40\c40_a"] {
        let entry = kit_entry(&root, path, "scenario_structure_bsp", *b"sbsp");
        let tag = crate::app::export::load_referenced_tag_from_source(&source, path, "scenario_structure_bsp", *b"sbsp")
            .unwrap_or_else(|error| panic!("{path}: {error}"));
        let data = crate::app::model_preview::load::load_model_preview(
            &tag,
            &entry,
            &names,
            Some(&source),
            &crate::app::model_preview::load::PreviewLoadSettings::default(),
        )
        .unwrap_or_else(|error| panic!("{path}: {error}"));
        let preview = &data.model;
        let render: Vec<usize> = preview
            .batches
            .iter()
            .filter(|batch| batch.layer == RenderModelLayer::Render)
            .map(|batch| usize::from(batch.material_index))
            .collect();
        assert!(render.len() > 1, "{path}: one render batch per lightmap material, not {}", render.len());
        assert!(
            render.iter().all(|&material| !preview.materials[material].shader_path.is_empty()),
            "{path}: a render batch names no shader"
        );
        // The render layer's corners only: the collision layer's carry none.
        let corners: Vec<u32> = preview
            .batches
            .iter()
            .filter(|batch| batch.layer == RenderModelLayer::Render)
            .flat_map(|batch| &preview.indices[batch.index_start as usize..][..batch.index_count as usize])
            .copied()
            .collect();
        let textured =
            corners.iter().filter(|&&index| preview.vertices[index as usize].texcoord != [0.0, 0.0]).count();
        assert!(textured > corners.len() / 2, "{path}: the UVs did not survive");

        let textures = resolve_model_textures(&source, None, &preview.materials, true);
        for &material in &render {
            let resolved = &textures[material];
            let path_of = &preview.materials[material].shader_path;
            assert_eq!(resolved.error, None, "{path}: {path_of}");
            assert!(resolved.dx9_layers.iter().any(|layer| !layer.is_empty()), "{path}: {path_of} has no CE passes");
        }
        // The control: collision materials name no shader and resolve to
        // none — and are no textured material's failure.
        let collision: Vec<usize> = preview
            .batches
            .iter()
            .filter(|batch| batch.layer == RenderModelLayer::Collision)
            .map(|batch| usize::from(batch.material_index))
            .collect();
        assert!(!collision.is_empty(), "{path}: the collision layer is there");
        assert!(collision.iter().all(|&material| textures[material].error.is_some()));
        let note = texture_resolve_note(&textures, &preview.materials, &preview.batches, true);
        assert_eq!(note, None, "{path}: {note:?}");
        eprintln!("{path}: {} render batches, {} collision", render.len(), collision.len());
    }
}

/// A pentagonal prism outlines its fifteen edges: its end caps' chords lie
/// in three of the hull's coplanar triangles and stay hidden.
#[test]
fn a_pentagonal_prism_outlines_its_edges_alone() {
    let mut corners = Vec::new();
    for z in [-50.0, 50.0] {
        for step in 0..5 {
            let angle = step as f32 * std::f32::consts::TAU / 5.0;
            corners.push(RealPoint3d {
                x: 100.0 * angle.cos(),
                y: 100.0 * angle.sin(),
                z,
            });
        }
    }
    let convex = blam_tags::JmsConvex {
        name: String::new(),
        parent: -1,
        material: 0,
        rotation: RealQuaternion::IDENTITY,
        translation: RealPoint3d {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        vertices: corners,
    };
    let mut triples = Vec::new();
    push_convex(&mut triples, &convex);
    let lines = crease_lines(&triples);
    assert_eq!(lines.len(), 30, "15 edges × 2 points");
}

/// A box outlines its twelve edges, not the diagonals that split its sides.
#[test]
fn a_box_outlines_its_edges_alone() {
    let shape = blam_tags::JmsBox {
        name: String::new(),
        parent: -1,
        material: 0,
        rotation: RealQuaternion::IDENTITY,
        translation: RealPoint3d {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        width: 200.0,
        length: 100.0,
        height: 50.0,
    };
    let mut triples = Vec::new();
    push_box(&mut triples, &shape);
    let lines = crease_lines(&triples);
    assert_eq!(lines.len(), 24, "12 edges × 2 points");
    // Each edge runs along one axis: its ends differ in one coordinate.
    for pair in lines.as_chunks::<2>().0.iter() {
        let differing = (0..3)
            .filter(|&axis| (pair[0].0[axis] - pair[1].0[axis]).abs() > 1e-4)
            .count();
        assert_eq!(differing, 1, "{pair:?}");
    }
}

/// A pill's outline lies on the pill: every point a radius from its axis
/// segment, and its ends reach a radius past the body.
#[test]
fn a_capsule_outline_lies_on_the_pill() {
    let capsule = blam_tags::JmsCapsule {
        name: String::new(),
        parent: -1,
        material: 0,
        rotation: RealQuaternion::IDENTITY,
        translation: RealPoint3d {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        height: 100.0,
        radius: 25.0,
    };
    let mut lines = Vec::new();
    push_capsule_outline(&mut lines, &capsule);
    assert!(!lines.is_empty() && lines.len() % 2 == 0);
    let (mut min_z, mut max_z) = (f32::INFINITY, f32::NEG_INFINITY);
    for (point, _) in &lines {
        let along = point[2].clamp(0.0, 1.0);
        let distance = (point[0].powi(2) + point[1].powi(2) + (point[2] - along).powi(2)).sqrt();
        assert!((distance - 0.25).abs() < 1e-4, "{point:?} is {distance} from the axis");
        min_z = min_z.min(point[2]);
        max_z = max_z.max(point[2]);
    }
    assert!((min_z - -0.25).abs() < 1e-4 && (max_z - 1.25).abs() < 1e-4);
}

#[test]
fn collision_materials_take_steady_colours_clear_of_pink() {
    use blam_sim::geometry::derived_geometry::collision_material_color;
    // Unnamed faces keep collision's pink; a name gives the same colour
    // each time, whatever its case.
    assert_eq!(collision_material_color(""), COLLISION_COLOR);
    assert_eq!(collision_material_color("cyborg_armor"), collision_material_color("Cyborg_Armor"));
    let names = ["cyborg_armor", "cyborg_flesh", "hard_metal_thin", "glass", "dirt", "wood", "energy_shield"];
    let colors = names.map(collision_material_color);
    assert!(colors.iter().any(|color| *color != colors[0]), "{colors:?}");
    for name in (0..500).map(|index| format!("material_{index}")) {
        let [r, g, b] = collision_material_color(&name).map(|channel| f32::from(channel) / 255.0);
        // The hue, in degrees: collision's pink is about 320.
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let hue = if max == r {
            60.0 * ((g - b) / (max - min)).rem_euclid(6.0)
        } else if max == g {
            60.0 * ((b - r) / (max - min) + 2.0)
        } else {
            60.0 * ((r - g) / (max - min) + 4.0)
        };
        assert!(!(291.0..349.0).contains(&hue), "{name}: hue {hue}");
    }
}
