//! A Reach level composed into the level view's scene, on the load's
//! worker (LV-R), as `halo3_compose` composes Halo 3's: R-E's
//! `reach_level_assembly` and R-B's level frame (`reach::level_frame`, the
//! stage table of 4-reach-digest.md section 2; Ares `c_player_view::render`
//! as its map).
//!
//! What the scene holds, in order:
//!
//! 1. **Structure** (`reach::level`): every cluster's and placed instance's
//!    parts, each lit by R-E's draw bindings: per pixel (the Lbsp's
//!    dual-vMF maps and scalar), per vertex (the block as a storage buffer,
//!    the cluster's probes from its record's offset), its probe, or the
//!    default (`static_sh` with the sky's `default dual vmf` and sun).
//! 2. **Objects** (`reach::objects`): B-7's placements meshed with Reach's
//!    materials, each lit by R-E's sample of its ultimate parent
//!    (`construct_analytical_light_from_dualvmf` over its analytical light);
//!    their pre-lighting decals in the albedo decals' stage.
//! 3. **The sky**: the scenario's `skies[0]` object at the origin (only the
//!    frame's first sky draws, `expand_sky_object`), lit by its own
//!    `default dual vmf` and sun.
//! 4. **The screen fog** (`reach::screen_fog`, stage 12): explicit 128's fog
//!    table and strip, their constants per view from R-E's atmosphere.
//!
//! Every Reach material shares one light table (objects, the sky, then the
//! instances' probes) and the exposure of the camera effects at the
//! starting camera's cluster (`camera_fx_values` over R-E's chain, the
//! palette's bloom override by Reach's rule, `reach_bloom_override_applies`).
//! The frame is `reach_level_frame` with Reach's composite.
//!
//! Cubemaps by checksum: every structure and object draw binds its
//! instance's image of its BSP's cubemap bitmap at the method's dynamic
//! environment maps (`ReachCubemapTable`: a placed instance's `cubemap
//! sample 0`, a cluster's first list element, else the cluster's), the
//! default cube where there is none.
//!
//! Not composed yet (named in [`ReachPart::notes`]): the shadow mask,
//! `stli` lights and flares, decorators, water, runtime decals, bloom, and a
//! camera-fx exposure that follows the camera.

use std::sync::Arc;

use blam_sim::scenario::scenario_level_assembly_reach::{ReachLevelAssembly, reach_bloom_override_applies};
use blam_sim::scenario::scenario_lightmap_reach::ReachInstanceLighting;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_tags::render_model::GeometryPartType;

use super::debug_frame::material_colour;
use super::provider::SourceProvider;
use super::scene_build::{InstanceOrigin, LevelScene, MeshOrigin, Timings, build_level_scene, starting_camera};
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::games::halo3::camera_fx::{CameraFxLayer, CameraFxValues, PaletteOverride, camera_fx_values};
use crate::app::model_preview::next::games::halo3::decals::halo3_decals_layer;
use crate::app::model_preview::next::games::halo3::level_frame::{Halo3LayerMaterials, Halo3LevelState, LevelSource};
use crate::app::model_preview::next::games::halo3::transparents::{FrameSlot, Layer, LayerTargets};
use crate::app::model_preview::next::games::halo3::water::{halo3_water_layer, water_inputs_load};
use blam_sim::structures::structure_runtime_decals::runtime_decal_inputs_load;
use crate::app::model_preview::next::games::halo3::objects::{
    Halo3ObjectInputs, Halo3ObjectModel, PlacedObjects, cluster_at, halo3_level_objects, halo3_object_definition, halo3_place_object_meshes,
};
use crate::app::model_preview::next::games::halo3::shaders::Halo3Vertex;
use crate::app::model_preview::next::games::reach::level::{
    BspBindings, ReachPartLighting, ReachStructureBuilder, StructureBuildStats, cluster_part_lighting, instance_part_lighting, reach_level_vertices,
};
use crate::app::model_preview::next::games::reach::level_frame::{LEVEL_TAGS, ReachSlot, reach_level_frame};
use crate::app::model_preview::next::games::reach::materials::{ReachCubemapTable, ReachMaterial};
use crate::app::model_preview::next::games::reach::object_frame::{ReachCompositeSettings, albedo_decals_stage, reach_composite_stage};
use crate::app::model_preview::next::games::reach::objects::{ReachObjectMeshes, level_object_lights, reach_pass_light};
use crate::app::model_preview::next::games::reach::decorators::{decorator_stage, reach_decorators_layer};
use crate::app::model_preview::next::games::reach::screen_fog::{ReachScreenFog, SCREEN_FOG_TAGS, fog_table_stage, screen_fog_stage, screen_quad_mesh};
use crate::app::model_preview::next::games::reach::shaders::ReachShaders;
use crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM;
use crate::app::model_preview::next::scene::{
    Aabb, DrawableTags, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MeshDesc, MeshEntry, MeshId, MeshPart, PartKind, PickId, RegionMask, Scene, SortPoint,
};
use crate::app::model_preview::next::stages::{FrameDesc, StageDesc};
use crate::app::model_preview::reach::lighting::{ReachObjectLighting, reach_object_lighting};

/// The pick kind of the composed sky (B-8's kinds are 3–6, the rig's 10–12).
const SKY_PICK_KIND: u8 = 13;
/// The pick kind of the screen fog's quad.
const SCREEN_FOG_PICK_KIND: u8 = 14;

/// What the Reach frame adds to a level's scene.
pub struct ReachPart {
    /// Every Reach material of the structure and objects (the gates' controls
    /// reach them: cubemaps off, exposure).
    pub materials: Vec<Arc<ReachMaterial>>,
    /// Instances on a placed cubemap whose shader samples a dynamic
    /// environment map (what the cubemap gate frames).
    pub cubemap_instances: Vec<u32>,
    /// The level's cubemaps by checksum, as every material binds them.
    pub cubemaps: Option<Arc<ReachCubemapTable>>,
    /// Stages layers added, by slot.
    pub stages: Vec<(ReachSlot, StageDesc)>,
    /// Stages the layers' materials name (registered with the frame).
    pub shaders: Vec<ShaderStage>,
    /// Reach's composite at the level's screen settings.
    pub composite: ShaderStage,
    pub structure: StructureBuildStats,
    pub placed: PlacedObjects,
    /// The camera effects the frame's exposure comes from.
    pub camera_fx: CameraFxValues,
    /// Entries in the shared light table.
    pub lights: usize,
    /// Layer names, in the order added (`InstanceOrigin::Layer::layer`).
    pub layers: Vec<&'static str>,
    /// What was left out, and why.
    pub notes: Vec<String>,
    /// Wall time per step.
    pub timings: Vec<(&'static str, std::time::Duration)>,
}

impl ReachPart {
    /// The frame a Reach level draws in the game colouring.
    pub fn frame(&self) -> FrameDesc {
        let mut frame = reach_level_frame(self.composite.id(), self.stages.clone());
        frame.shaders.push(self.composite.clone());
        frame.shaders.extend(self.shaders.iter().cloned());
        frame
    }
}

/// The parts of a Reach structure mesh: lightmap-only and water parts left
/// out (`part_is_renderable`; water is stage 11's), each part's material
/// from `material`.
fn structure_parts(mesh: &blam_sim::geometry::geometry_definitions::LevelMesh, mut material: impl FnMut(&blam_sim::geometry::geometry_definitions::LevelPart) -> u32) -> Vec<MeshPart> {
    mesh.parts
        .iter()
        .filter(|part| part.part_type != GeometryPartType::LightmapOnly && !part.part_flags.is_water_surface)
        .map(|part| MeshPart {
            index_start: part.index_start,
            index_count: part.index_count,
            material: MaterialId(material(part)),
            kind: if part.part_flags.transparent { PartKind::Transparent } else { PartKind::Opaque },
            sort: part.sort.map(|s| SortPoint { position: [s.position.x, s.position.y, s.position.z] }),
        })
        .collect()
}

/// The sky's pass light: its `default dual vmf` with its sun (1-reach
/// §3.6–3.7, `get_0th_scenario_sky_light`), the preview's default sample
/// where the sky has none.
fn sky_light(assembly: &ReachLevelAssembly) -> ReachObjectLighting {
    let sky = assembly.skies.first();
    match sky.and_then(|s| s.dual_vmf) {
        Some(terms) => reach_pass_light(&terms, sky.and_then(|s| s.sun)),
        None => reach_object_lighting(0.0),
    }
}

/// The camera effects a view in `cluster` holds: each parameter over the
/// cluster's, the scenario's and the globals' tags, then the cluster
/// palette entry's overrides, its bloom override by Reach's rule.
pub fn reach_camera_fx(assembly: &ReachLevelAssembly, cluster: Option<ClusterReference>) -> CameraFxValues {
    let chain = assembly.camera_fx_chain(cluster);
    let layer = |settings: Option<&blam_sim::render::camera_fx_settings::CameraFxSettings>| settings.map(CameraFxLayer::from_tag);
    let (own, scenario, default) = (layer(chain.cluster), layer(chain.scenario), layer(chain.default));
    let palette = chain.palette_entry.map(|e| PaletteOverride {
        force_exposure: e.force_exposure,
        force_auto_exposure: e.force_auto_exposure,
        override_exposure_bounds: e.override_exposure_bounds,
        override_inherent_bloom: reach_bloom_override_applies(e),
        forced_exposure: e.forced_exposure,
        exposure_min: e.exposure_bounds.0,
        exposure_max: e.exposure_bounds.1,
        inherent_bloom: e.inherent_bloom,
        bloom_intensity: e.bloom_intensity,
    });
    camera_fx_values(own.as_ref(), scenario.as_ref(), default.as_ref(), palette.as_ref())
}

/// `level`'s scene with Reach's frame (module doc), from R-E's `assembly`.
/// The lead's `LevelScene` carries it as `reach`.
pub fn build_reach_level_scene(level: &Level, source: &LevelSource, assembly: &ReachLevelAssembly) -> LevelScene {
    let mut out = build_level_scene(level);
    let part = dress_reach(level, &mut out, source, assembly);
    out.reach = Some(part);
    out
}

/// Replace `out`'s plain meshes and materials with Reach's, instance for
/// instance, then add the objects and the sky.
pub fn dress_reach(level: &Level, out: &mut LevelScene, source: &LevelSource, assembly: &ReachLevelAssembly) -> ReachPart {
    let mut timings = Timings::start();
    let mut notes: Vec<String> = assembly.warnings.iter().map(|w| format!("assembly: {w}")).collect();
    let tag_source = source.tag_source();
    let mut provider = SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
    let mut shaders = ReachShaders::new(&tag_source);

    // The light table: the objects' (by object index), the sky's, then the
    // instances' probes as the structure walk finds them.
    let objects = halo3_level_objects(level, &Halo3ObjectInputs { lighting: &[], cubemaps: &[] }, &mut provider);
    notes.extend(objects.warnings.iter().map(|w| format!("objects: {w}")));
    let mut lights: Vec<ReachObjectLighting> = level_object_lights(&objects, assembly);
    let sky_index = lights.len() as u32;
    lights.push(sky_light(assembly));
    timings.step("reach objects placed, lights");

    // 1. Structure.
    let mut builder = ReachStructureBuilder::new(&tag_source, &source.definitions_root);
    let mut meshes: Vec<MeshEntry> = Vec::new();
    let mut mesh_origins: Vec<MeshOrigin> = Vec::new();
    let mut shared: std::collections::HashMap<(u8, u16), Arc<[u8]>> = std::collections::HashMap::new();
    let mut instances = std::mem::take(&mut out.scene.instances);
    for (i, instance) in instances.iter_mut().enumerate() {
        let Some(origin) = out.origins.get(i).copied() else { continue };
        let (bsp_index, mesh_index) = match origin {
            InstanceOrigin::Layer { .. } => continue,
            InstanceOrigin::Cluster { bsp, cluster } => {
                let Some(b) = level.bsps.iter().find(|b| b.index == bsp) else { continue };
                let Some(mesh) = b.structure.clusters.get(usize::from(cluster)).and_then(|c| c.mesh) else { continue };
                (bsp, mesh)
            }
            InstanceOrigin::Instance { bsp, index } => {
                let Some(b) = level.bsps.iter().find(|b| b.index == bsp) else { continue };
                let info = &b.structure.instances[usize::from(index)];
                let definition = info.definition.and_then(|d| b.structure.definitions.get(usize::from(d)));
                let Some(mesh) = definition.and_then(|d| d.mesh).or(info.mesh) else { continue };
                (bsp, mesh)
            }
        };
        let (Some(loaded), Some(bsp)) = (level.bsps.iter().find(|b| b.index == bsp_index), assembly.bsp(bsp_index)) else { continue };
        let Some(mesh) = loaded.geometry.meshes.get(usize::from(mesh_index)) else { continue };
        let bounds = out.scene.meshes.get(instance.mesh.0 as usize).map_or(Aabb::EMPTY, |m| m.desc.bounds);
        let method = |material: u16| loaded.structure.materials.get(usize::from(material));
        let first_material = out.material_base.iter().find(|(b, _)| *b == bsp_index).map_or(0, |&(_, first)| first);
        let colour = |material: u16| material_colour(first_material + u32::from(material));
        let indices: Arc<[u32]> = Arc::from(mesh.indices.as_slice());
        let base = shared.entry((bsp_index, mesh_index)).or_insert_with(|| Arc::from(reach_level_vertices(mesh, None))).clone();
        let mut push = |desc: MeshDesc| {
            meshes.push(MeshEntry { desc });
            mesh_origins.push(MeshOrigin { bsp: bsp_index, mesh: mesh_index, layer: None });
            MeshId(meshes.len() as u32 - 1)
        };
        match origin {
            InstanceOrigin::Layer { .. } => continue,
            InstanceOrigin::Cluster { cluster, .. } => {
                let mut per_vertex = None;
                let parts = structure_parts(mesh, |part| {
                    let lighting = cluster_part_lighting(part, &bsp.lighting, usize::from(cluster));
                    if matches!(lighting, ReachPartLighting::PerVertex { .. }) {
                        per_vertex = bsp.lighting.clusters.get(usize::from(cluster)).copied().flatten();
                    }
                    builder.request(bsp_index, part.material, method(part.material), lighting, Halo3Vertex::World, part.part_flags.cannot_render_two_pass, colour(part.material))
                });
                instance.mesh = push(MeshDesc { layout: crate::app::model_preview::next::games::reach::level::reach_level_layout(), vertices: base, indices, parts, streams: Vec::new(), bounds });
                // `render_method_submit_dynamic_cubemap`: the cluster list's first image.
                instance.cubemap = bsp.cubemaps.cluster_image(usize::from(cluster));
                instance.lighting = match (per_vertex, bsp.lighting.per_pixel.is_some()) {
                    // The offset rides as its bits (`level_uniform` reads it back signed).
                    (Some(binding), _) => InstanceLighting::PerVertex { bsp: bsp_index, offset: binding.offset as u32 },
                    (None, true) => InstanceLighting::PerPixel { bsp: bsp_index },
                    (None, false) => InstanceLighting::None,
                };
            }
            InstanceOrigin::Instance { index, .. } => {
                let index = usize::from(index);
                let (record, analytical) = bsp.lighting.instances.get(index).map_or((None, 0), |(record, light)| (Some(record), *light));
                let uvs = loaded
                    .lightmap
                    .as_ref()
                    .and_then(|l| l.per_instance_uvs.get(index))
                    .filter(|u| !u.uvs.is_empty() && u.uvs.len() == mesh.vertices.len());
                let lighting = instance_part_lighting(record, uvs.is_some(), bsp.lighting.per_pixel.is_some());
                // Its `cubemap sample 0` (M `0x14081F390`).
                instance.cubemap = bsp.instance_cubemaps.get(index).copied().flatten().map(|sample| sample.bitmap_index);
                let parts = structure_parts(mesh, |part| {
                    builder.request(bsp_index, part.material, method(part.material), lighting, Halo3Vertex::Rigid, part.part_flags.cannot_render_two_pass, colour(part.material))
                });
                let vertices = match (lighting, uvs) {
                    (ReachPartLighting::PerPixel, Some(uvs)) => Arc::from(reach_level_vertices(mesh, Some(&uvs.uvs))),
                    _ => base,
                };
                instance.mesh = push(MeshDesc { layout: crate::app::model_preview::next::games::reach::level::reach_level_layout(), vertices, indices, parts, streams: Vec::new(), bounds });
                instance.lighting = match (lighting, record) {
                    (ReachPartLighting::Probe, Some(ReachInstanceLighting::Probe { terms, .. })) => {
                        let sun = assembly.analytical_light(analytical).map(|a| (a.vector, a.colour));
                        lights.push(reach_pass_light(terms, sun));
                        InstanceLighting::Probe(lights.len() as u32 - 1)
                    }
                    (ReachPartLighting::PerVertex { .. }, _) => InstanceLighting::PerVertex { bsp: bsp_index, offset: 0 },
                    (ReachPartLighting::PerPixel, _) => InstanceLighting::PerPixel { bsp: bsp_index },
                    _ => InstanceLighting::None,
                };
            }
        }
    }
    timings.step("reach structure meshes and material requests");
    let bindings: Vec<BspBindings> = assembly.bsps.iter().map(|b| BspBindings { bsp: b.index, lighting: b.lighting.clone() }).collect();
    let (built, structure) = builder.finish(&mut shaders, &bindings, Some(sky_index));
    // Scene materials whose passes sample a dynamic environment map.
    let mut dynamic_materials: std::collections::HashSet<u32> =
        built.iter().enumerate().filter(|(_, m)| m.game.as_ref().is_some_and(|g| g.reads_dynamic_cubemaps())).map(|(i, _)| i as u32).collect();
    let structure_materials: Vec<Arc<ReachMaterial>> = built.iter().filter_map(|m| m.game.clone()).collect();
    out.scene.instances = instances;
    out.scene.meshes = meshes;
    out.meshes = mesh_origins;
    out.scene.materials = ReachStructureBuilder::entries(built);
    let cubemaps = Arc::new(ReachCubemapTable {
        source: Some(tag_source.clone()),
        bsps: assembly
            .bsps
            .iter()
            .map(|b| (b.index, b.cubemap_bitmap.as_ref().map(|r| r.path.clone()), (0..b.cubemaps.clusters.len()).map(|c| b.cubemaps.cluster_image(c)).collect()))
            .collect(),
    });
    for material in &structure_materials {
        material.set_cubemaps(Some(Arc::clone(&cubemaps)));
    }
    timings.step("reach structure materials (resolved, translated)");

    // 2. Objects, 3. the sky.
    let mut layers: Vec<&'static str> = Vec::new();
    let mut object_materials: Vec<Arc<ReachMaterial>> = Vec::new();
    let placed;
    {
        let mut builder = ReachObjectMeshes::new(&tag_source, &mut shaders, DepthConvention::Direct);
        let first_mesh = out.scene.meshes.len() as u32;
        {
            let mut build = |s: &mut Scene, m: &Halo3ObjectModel, r: &RegionMask| -> Vec<(MeshId, [f32; 12])> { builder.build(s, m, r) };
            placed = halo3_place_object_meshes(&mut out.scene, &objects, &mut build);
        }
        name_layer(out, layers.len() as u16, placed.instances.clone(), first_mesh);
        layers.push("reach objects");
        let first_instance = out.scene.instances.len() as u32;
        let first_mesh = out.scene.meshes.len() as u32;
        add_sky(level, &mut provider, &mut out.scene, &mut builder, sky_index, &mut notes);
        name_layer(out, layers.len() as u16, first_instance..out.scene.instances.len() as u32, first_mesh);
        layers.push("reach sky");
        let table: Arc<[ReachObjectLighting]> = Arc::from(lights.as_slice());
        builder.finish(&table, Some(&cubemaps));
        object_materials.extend(builder.materials());
        dynamic_materials.extend(builder.material_ids().into_iter().filter(|(_, m)| m.reads_dynamic_cubemaps()).map(|(id, _)| id.0));
        notes.extend(builder.notes.iter().cloned());
        for material in &structure_materials {
            material.set_lights(Arc::clone(&table));
        }
    }
    timings.step("reach objects and sky (meshed, shaded)");

    // The exposure: the camera effects at the starting camera's cluster.
    let camera = starting_camera(&out.scene);
    let cluster = cluster_at(level, [camera.position.x, camera.position.y, camera.position.z]).map(|(bsp, cluster)| ClusterReference { bsp, cluster });
    let camera_fx = reach_camera_fx(assembly, cluster);
    let stops = camera_fx.stops();
    for material in structure_materials.iter().chain(&object_materials) {
        material.set_exposure_stops(stops);
    }
    // 4. The screen fog (stage 12): the fog table, then the strip.
    let mut stages = vec![(ReachSlot::Albedo, albedo_decals_stage(LEVEL_TAGS))];
    let mut layer_shaders: Vec<ShaderStage> = Vec::new();
    let cluster_atmosphere = cluster.and_then(|c| assembly.cluster_atmosphere(c));
    let eye = blam_tags::math::RealPoint3d { x: camera.position.x, y: camera.position.y, z: camera.position.z };
    let with_lights = assembly.atmosphere.sample(cluster_atmosphere, eye).is_some_and(|(_, _, constants)| constants.fog_type == 2);
    match ReachScreenFog::new(&mut shaders, assembly.atmosphere.clone(), cluster_atmosphere, stops, with_lights) {
        Ok(fog) => {
            let material = MaterialId(out.scene.materials.len() as u32);
            out.scene.materials.push(MaterialEntry { passes: Arc::new(fog) });
            let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
            out.scene.meshes.push(MeshEntry { desc: screen_quad_mesh(material) });
            out.scene.instances.push(Instance {
                mesh: MeshId(first_mesh),
                transform: IDENTITY_TRANSFORM,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags: SCREEN_FOG_TAGS,
                pick: PickId::new(SCREEN_FOG_PICK_KIND, 0),
            });
            name_layer(out, layers.len() as u16, first_instance..first_instance + 1, first_mesh);
            layers.push("reach screen fog");
            stages.push((ReachSlot::Fog, fog_table_stage()));
            stages.push((ReachSlot::Fog, screen_fog_stage()));
        }
        Err(why) => notes.push(format!("screen fog: {why}")),
    }
    timings.step("reach screen fog");

    // 5a. Decorators (stage 4): R-E's blocks with the sets' own shaders.
    {
        let sun = assembly.skies.first().and_then(|s| s.sun).unwrap_or(([0.0, 0.0, 1.0], [0.0; 3]));
        let (first_instance, first_mesh) = (out.scene.instances.len() as u32, out.scene.meshes.len() as u32);
        let built = reach_decorators_layer(&mut out.scene, &assembly.decorators, &mut provider, &tag_source, &mut shaders, sun, stops);
        name_layer(out, layers.len() as u16, first_instance..out.scene.instances.len() as u32, first_mesh);
        layers.push("reach decorators");
        stages.push((ReachSlot::SinglePass, decorator_stage()));
        notes.extend(built.notes.iter().map(|n| format!("decorators: {n}")));
        notes.push(format!("decorators: {} blocks, {} instances, {} MiB expanded", built.blocks, built.instances, built.bytes >> 20));
        for stage in built.stages {
            if !layer_shaders.iter().any(|known| known.id() == stage.id()) {
                layer_shaders.push(stage);
            }
        }
    }
    timings.step("reach decorators");

    // 5. Runtime decals and water through B-8's layers (Halo 3's builders:
    // R-E's decals are Halo 3's projector's meshes; Reach's water parts are
    // the BSP's `water` surfaces), their materials translated from Reach's
    // methods by the Halo 3 layer materials (which read the kit's own
    // dialect), the level state empty (no Halo 3 probes or fog: decals and
    // water read their method's own values and the view's).
    {
        let targets = reach_layer_targets();
        let mut materials = Halo3LayerMaterials::new(&tag_source, &source.definitions_root, Arc::new(Halo3LevelState::default()));
        let systems = runtime_decal_inputs_load(&mut provider, level);
        let decals = halo3_decals_layer(&assembly.decals, &systems, &mut materials, &targets);
        merge_layer(out, decals, "reach runtime decals", &mut layers, &mut stages, &mut layer_shaders, &mut notes);
        let water = water_inputs_load(&mut provider, level);
        let layer = halo3_water_layer(level, &water, &mut materials, &targets);
        merge_layer(out, layer, "reach water", &mut layers, &mut stages, &mut layer_shaders, &mut notes);
        notes.extend(materials.failures.iter().map(|f| format!("layers: {f}")));
        for stage in std::mem::take(&mut materials.stages) {
            if !layer_shaders.iter().any(|known| known.id() == stage.id()) {
                layer_shaders.push(stage);
            }
        }
    }
    timings.step("reach runtime decals and water");
    notes.push("not composed yet: shadow mask, stli lights and flares, bloom".to_owned());
    notes.extend(structure.failures.iter().map(|f| format!("structure: {f}")));
    timings.step("reach camera fx");
    let materials: Vec<Arc<ReachMaterial>> = structure_materials.iter().chain(&object_materials).cloned().collect();
    let cubemap_instances: Vec<u32> = out
        .scene
        .instances
        .iter()
        .enumerate()
        .filter(|(_, i)| cubemaps.choice(i.cluster, i.cubemap).is_some())
        .filter(|(_, i)| out.scene.meshes[i.mesh.0 as usize].desc.parts.iter().any(|p| dynamic_materials.contains(&p.material.0)))
        .map(|(index, _)| index as u32)
        .collect();
    ReachPart {
        materials,
        cubemap_instances,
        cubemaps: Some(cubemaps),
        stages,
        shaders: layer_shaders,
        composite: reach_composite_stage(&ReachCompositeSettings::default()),
        structure,
        placed,
        camera_fx,
        lights: lights.len(),
        layers,
        notes,
        timings: timings.done(),
    }
}

/// Name the instances `instances` and the meshes from `first_mesh` on as
/// layer `layer`'s, so the origins cover the scene (picking names layer
/// drawables by them).
fn name_layer(out: &mut LevelScene, layer: u16, instances: std::ops::Range<u32>, first_mesh: u32) {
    for i in instances {
        if out.origins.len() == i as usize {
            let pick = out.scene.instances[i as usize].pick;
            out.origins.push(InstanceOrigin::Layer { layer, pick });
        }
    }
    for (local, m) in (first_mesh..out.scene.meshes.len() as u32).enumerate() {
        if out.meshes.len() == m as usize {
            out.meshes.push(MeshOrigin { bsp: 0, mesh: u16::try_from(local).unwrap_or(u16::MAX), layer: Some(layer) });
        }
    }
}

/// The scenario's `skies[0]` object at the origin, its default variant's
/// regions, lit by the sky light `light` (the table's index), tagged `SKY`.
fn add_sky(level: &Level, provider: &mut SourceProvider, scene: &mut Scene, meshes: &mut ReachObjectMeshes<'_>, light: u32, notes: &mut Vec<String>) {
    let Some(reference) = level.scenario.skies.first().and_then(|s| s.sky.as_ref()) else {
        notes.push("sky: the scenario has none".to_owned());
        return;
    };
    let mut warnings = Vec::new();
    let found = halo3_object_definition(provider, reference, &mut warnings);
    notes.extend(warnings.into_iter().map(|w| format!("sky: {w}")));
    let Some((definition, Some(model))) = found else {
        notes.push(format!("sky: {} has no model", reference.path));
        return;
    };
    let variant = definition.variants.iter().find(|v| v.name == definition.default_variant);
    let regions = model.region_mask(variant);
    for (k, (mesh, node)) in meshes.build(scene, &model, &regions).into_iter().enumerate() {
        let transform = crate::app::model_preview::next::games::halo3::objects::compose(&IDENTITY_TRANSFORM, &node);
        scene.instances.push(Instance {
            mesh,
            transform,
            lighting: InstanceLighting::Probe(light),
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: DrawableTags::SKY,
            pick: PickId::new(SKY_PICK_KIND, k as u32),
        });
    }
}

/// Reach's frame targets as B-8's layer stages use them: albedo and normal
/// (frame 0, 1), the accumulation, the depth, the scene copy (frame 3).
pub fn reach_layer_targets() -> LayerTargets {
    use crate::app::model_preview::next::games::reach::level_frame::{ALBEDO_TARGET, NORMAL_TARGET, SCENE_COPY_TARGET};
    use crate::app::model_preview::next::stages::desc::TargetRef;
    LayerTargets { albedo: vec![ALBEDO_TARGET, NORMAL_TARGET], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: SCENE_COPY_TARGET }
}

/// B-8's slot in Reach's table: decorators draw with the single-pass stage
/// (digest section 2, stage 4), decals after albedo (5) and static lighting
/// (9), water at stage 11, the transparents' sort at 13.
pub fn reach_slot(slot: FrameSlot) -> ReachSlot {
    match slot {
        FrameSlot::AlbedoFirst => ReachSlot::SinglePass,
        FrameSlot::AlbedoDecals => ReachSlot::Albedo,
        FrameSlot::StaticLightingDecals => ReachSlot::StaticLighting,
        FrameSlot::Water => ReachSlot::Water,
        FrameSlot::Transparents => ReachSlot::Transparents,
    }
}

/// Append B-8's `layer` to `out` (its mesh and material ids moved past the
/// scene's, as `Halo3Scene::add_layer` moves them), named `name`, its stages
/// at Reach's slots.
#[allow(clippy::too_many_arguments)]
fn merge_layer(
    out: &mut LevelScene,
    layer: Layer,
    name: &'static str,
    layers: &mut Vec<&'static str>,
    stages: &mut Vec<(ReachSlot, StageDesc)>,
    shaders: &mut Vec<ShaderStage>,
    notes: &mut Vec<String>,
) {
    let (mesh_base, instance_base, material_base) = (out.scene.meshes.len() as u32, out.scene.instances.len() as u32, out.scene.materials.len() as u32);
    notes.extend(layer.notes.iter().map(|n| format!("{name}: {n}")));
    for mut mesh in layer.scene.meshes {
        for part in &mut mesh.desc.parts {
            part.material = MaterialId(part.material.0 + material_base);
        }
        out.scene.bounds = out.scene.bounds.union(mesh.desc.bounds);
        out.scene.meshes.push(mesh);
    }
    out.scene.materials.extend(layer.scene.materials);
    for mut instance in layer.scene.instances {
        instance.mesh.0 += mesh_base;
        out.scene.instances.push(instance);
    }
    stages.extend(layer.stages.into_iter().map(|s| (reach_slot(s.slot), s.stage)));
    shaders.extend(layer.shaders);
    let instances = instance_base..out.scene.instances.len() as u32;
    name_layer(out, layers.len() as u16, instances, mesh_base);
    layers.push(name);
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::objects::object_placement::CreationOptions;
    use blam_sim::scenario::scenario_level_assembly_reach::reach_level_assembly;
    use blam_sim::scenario::scenario_zone_state::level_load;
    use blam_tags::game::GameId;
    use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
    use crate::app::model_preview::next::camera::View;
    use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
    use crate::app::model_preview::next::harness::shot::shoot_into;
    use crate::app::model_preview::next::scene::VisibleSet;
    use crate::app::model_preview::next::stages::{FrameStats, run_frame};

    const SIZE: [u32; 2] = [640, 360];

    /// The frame's table with the albedo decals after albedo, the composite
    /// registered with the frame; the control: a frame without the part's
    /// stages has no decal stage.
    #[test]
    fn the_reach_frame_carries_its_decal_stage_and_composite() {
        let part = ReachPart {
            materials: Vec::new(),
            cubemap_instances: Vec::new(),
            cubemaps: None,
            shaders: Vec::new(),
            stages: vec![(ReachSlot::Albedo, albedo_decals_stage(LEVEL_TAGS))],
            composite: reach_composite_stage(&ReachCompositeSettings::default()),
            structure: StructureBuildStats::default(),
            placed: PlacedObjects::default(),
            camera_fx: CameraFxValues::default(),
            lights: 0,
            layers: Vec::new(),
            notes: Vec::new(),
            timings: Vec::new(),
        };
        let frame = part.frame();
        let names: Vec<_> = frame.stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name);
        assert!(at("albedo").unwrap() < at("albedo decals").unwrap() && at("albedo decals").unwrap() < at("static lighting").unwrap());
        assert_eq!(frame.shaders.iter().map(ShaderStage::id).collect::<Vec<_>>(), [part.composite.id()]);
        let bare = reach_level_frame(part.composite.id(), Vec::new());
        assert!(bare.stages.iter().all(|s| s.name != "albedo decals"));
    }

    /// A palette entry's forced exposure wins over the tags; Reach applies
    /// its bloom override (Halo 3's rule would not for Reach's game id);
    /// with no entry the default tag's exposure stands.
    #[test]
    fn camera_fx_take_the_palette_entry_by_reachs_rule() {
        use blam_sim::scenario::scenario_level_assembly::CameraFxPaletteEntry;
        let entry = CameraFxPaletteEntry {
            name: None,
            settings: None,
            force_exposure: true,
            force_auto_exposure: false,
            override_exposure_bounds: false,
            override_inherent_bloom: true,
            override_bloom_intensity: false,
            forced_exposure: 2.5,
            exposure_bounds: (-6.0, 6.0),
            inherent_bloom: 0.7,
            bloom_intensity: 0.9,
        };
        assert!(reach_bloom_override_applies(&entry));
        assert!(!entry.bloom_override_applies(GameId::HaloReach), "Halo 3's rule says no for Reach: the control");
        let palette = PaletteOverride {
            force_exposure: entry.force_exposure,
            override_exposure_bounds: true,
            override_inherent_bloom: reach_bloom_override_applies(&entry),
            forced_exposure: entry.forced_exposure,
            exposure_min: -6.0,
            exposure_max: 6.0,
            inherent_bloom: entry.inherent_bloom,
            bloom_intensity: entry.bloom_intensity,
            ..PaletteOverride::default()
        };
        let values = camera_fx_values(None, None, None, Some(&palette));
        assert_eq!((values.stops(), values.bloom_inherent), (2.5, 0.7));
        assert_ne!(camera_fx_values(None, None, None, None).stops(), 2.5);
    }

    fn draw(gpu: &Gpu, caches: &mut ResourceCaches, frame: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SIZE);
        let mut last = None;
        for _ in 0..40 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, frame, scene, visible, caches, view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(x, y)| x[..3] != y[..3]).count()
    }

    /// For each group of instances, a camera framing them alone
    /// (`aim_at_bounds`): prints how many are in the culled set and how many
    /// pixels leaving them out changes; returns how many groups changed
    /// their own view (structure may hide some).
    #[allow(clippy::too_many_arguments)]
    fn own_views_change(level: &Level, scene: &LevelScene, frame: &FrameDesc, gpu: &Gpu, caches: &mut ResourceCaches, groups: &[Vec<u32>], what: &str) -> usize {
        let mut shown = 0;
        for own in groups {
            let bounds = group_bounds(scene, own);
            let mut cameras = vec![super::super::scene_build::aim_at_bounds(&bounds)];
            // A flat drawable (a decal on a wall) seen from the framing
            // camera's side may be the wall's back: look along its normal too,
            // from both sides.
            if let Some(normal) = own.first().and_then(|&i| first_normal(scene, i)) {
                cameras.extend([1.0f32, -1.0].map(|side| facing_camera(&bounds, normal.map(|c| c * side))));
            }
            let mut best = (0, 0);
            for near in &cameras {
                let mut state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
                let culled = super::super::debug_frame::visible_level(level, scene, near, SIZE, true, &mut state).visible;
                let in_set = culled.instances.iter().filter(|(i, _)| own.contains(i)).count();
                let near_view = near.view(SIZE);
                let (with, _) = draw(gpu, caches, frame, &scene.scene, &culled, &near_view);
                let rest = VisibleSet { instances: culled.instances.iter().copied().filter(|(i, _)| !own.contains(i)).collect(), objects: culled.objects.clone() };
                let (without_it, _) = draw(gpu, caches, frame, &scene.scene, &rest, &near_view);
                let changed = differing(&with, &without_it);
                if changed >= best.1 {
                    best = (in_set, changed);
                }
                if changed > 0 {
                    break;
                }
            }
            println!("  {what} {:?}: {} instances, {} in the culled set, {} px differ without it ({} cameras)", own.first(), own.len(), best.0, best.1, cameras.len());
            if best.1 > 0 {
                shown += 1;
            }
        }
        shown
    }

    /// The world bounds of the instances `own`.
    fn group_bounds(scene: &LevelScene, own: &[u32]) -> Aabb {
        own.iter()
            .map(|&i| {
                let instance = &scene.scene.instances[i as usize];
                scene.scene.meshes[instance.mesh.0 as usize].desc.bounds.transformed(&instance.transform)
            })
            .fold(Aabb::EMPTY, Aabb::union)
    }

    /// The unit normal of instance `i`'s first triangle, world space.
    fn first_normal(scene: &LevelScene, i: u32) -> Option<[f32; 3]> {
        let instance = scene.scene.instances.get(i as usize)?;
        let desc = &scene.scene.meshes.get(instance.mesh.0 as usize)?.desc;
        let part = desc.parts.first()?;
        let at = |k: u32| -> Option<[f32; 3]> {
            let index = *desc.indices.get((part.index_start + k) as usize)?;
            let p = super::super::scene_build::mesh_vertex_position(desc, index as usize);
            Some(crate::app::model_preview::next::scene::bounds::transform_point(&instance.transform, p))
        };
        let (a, b, c) = (at(0)?, at(1)?, at(2)?);
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        (length > 1e-12).then(|| n.map(|c| c / length))
    }

    /// A camera on `normal`'s side of `bounds`, looking back at its centre.
    fn facing_camera(bounds: &Aabb, normal: [f32; 3]) -> crate::app::model_preview::next::camera::FreeCamera {
        let mut camera = super::super::scene_build::aim_at_bounds(bounds);
        let centre = bounds.center();
        let distance = (bounds.radius() * 3.0).max(1.0);
        let at = [centre[0] + normal[0] * distance, centre[1] + normal[1] * distance, centre[2] + normal[2] * distance];
        camera.position = super::super::scene_build::point3d(at);
        camera.yaw = (-normal[1]).atan2(-normal[0]);
        camera.pitch = (-normal[2]).clamp(-1.0, 1.0).asin();
        camera
    }

    /// Up to `count` instances tagged `tags`, each alone.
    fn tagged(scene: &LevelScene, tags: DrawableTags, count: usize) -> Vec<Vec<u32>> {
        scene.scene.instances.iter().enumerate().filter(|(_, i)| i.tags.intersects(tags)).take(count).map(|(i, _)| vec![i as u32]).collect()
    }

    /// One level loaded, assembled and composed from the kit, drawn from its
    /// starting camera with every cluster through Reach's frame. Prints the
    /// structure's lighting paths, materials built and refused, objects
    /// placed, the light table, the camera fx and the frame's stats.
    /// Fails on: no structure material built, a failed pipeline or frame
    /// error, a picture of few colours, and each control agreeing: the frame
    /// with the structure left out of the culled set, and (where objects
    /// were placed) with the objects left out, must differ.
    fn reach_level_gate(scenario: &str, expect_per_vertex: bool, expect_fog: bool, expect_cubemaps: bool, expect_decals: bool) {
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return;
        }
        let source = LevelSource { tags_root: tags.clone(), game: GameId::HaloReach, definitions_root: crate::core::bundled::locate_definitions_root() };
        let mut provider = SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
        let assembly = reach_level_assembly(&level, &mut provider);
        let scene = build_reach_level_scene(&level, &source, &assembly);
        let part = scene.reach.as_ref().expect("a Reach part");
        let mut paths = [0usize; 4];
        for instance in &scene.scene.instances {
            match instance.lighting {
                InstanceLighting::PerVertex { .. } => paths[0] += 1,
                InstanceLighting::Probe(_) => paths[1] += 1,
                InstanceLighting::PerPixel { .. } => paths[2] += 1,
                _ => paths[3] += 1,
            }
        }
        println!(
            "{scenario}: {} instances [pv, probe, pp, none] {paths:?}, {} meshes, {} materials ({} structure: {} built), {} objects placed ({} builds, {} empty), {} lights, stops {}, layers {:?}",
            scene.scene.instances.len(),
            scene.scene.meshes.len(),
            scene.scene.materials.len(),
            part.structure.materials,
            part.structure.built,
            part.placed.instances.len(),
            part.placed.builds,
            part.placed.empty,
            part.lights,
            part.camera_fx.stops(),
            part.layers
        );
        for note in part.notes.iter().take(30) {
            println!("  note: {note}");
        }
        for (step, time) in &part.timings {
            println!("  step {step}: {time:.2?}");
        }
        assert!(part.structure.built > 0, "{scenario}: no structure material built");
        assert_eq!(scene.origins.len(), scene.scene.instances.len(), "every instance is named");
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len(), "every mesh is named");
        if expect_per_vertex {
            assert!(paths[0] > 0, "{scenario}: no per-vertex draw although the assembly has per-vertex instances");
        }
        let Ok(gpu) = Gpu::windowless() else {
            eprintln!("{scenario}: skip the frame: no wgpu adapter");
            return;
        };
        let camera = starting_camera(&scene.scene);
        let mut state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let visible = super::super::debug_frame::visible_level(&level, &scene, &camera, SIZE, true, &mut state).visible;
        let view = camera.view(SIZE);
        let frame = part.frame();
        let mut caches = ResourceCaches::new(&gpu, Budget { limit_bytes: u64::MAX });
        let (picture, stats) = draw(&gpu, &mut caches, &frame, &scene.scene, &visible, &view);
        let colours = picture.chunks_exact(4).map(|p| [p[0], p[1], p[2]]).collect::<std::collections::HashSet<_>>().len();
        println!(
            "  frame: {} visible, {} draws, {} triangles, {} waiting, {} failed, {} without pass, {} layout mismatches, {} missing textures, {colours} colours, errors {:?}",
            visible.instances.len(),
            stats.draws,
            stats.triangles,
            stats.draws_waiting,
            stats.pipelines_failed,
            stats.parts_without_pass,
            stats.layout_mismatches,
            stats.missing_textures,
            stats.errors.iter().take(8).collect::<Vec<_>>()
        );
        assert!(stats.draws > 0, "{scenario}: the frame drew nothing");
        assert_eq!(stats.pipelines_failed, 0, "{scenario}: pipelines failed: {:?}", stats.errors);
        assert!(stats.errors.is_empty(), "{scenario}: {:?}", stats.errors);
        assert!(colours > 64, "{scenario}: {colours} colours: the level did not draw");
        let without = |tags: DrawableTags| VisibleSet {
            instances: visible.instances.iter().copied().filter(|(i, _)| !scene.scene.instances[*i as usize].tags.intersects(tags)).collect(),
            objects: visible.objects.clone(),
        };
        let (bare, _) = draw(&gpu, &mut caches, &frame, &scene.scene, &without(DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE)), &view);
        let structure = differing(&picture, &bare);
        println!("  control: {structure} px differ with the structure left out");
        assert!(structure > (SIZE[0] * SIZE[1] / 100) as usize, "{scenario}: the structure's control agrees: {structure} px");
        if !part.placed.instances.is_empty() {
            // From the level's framing camera the objects are under the 30
            // pixels Halo 3's object fade keeps (`FadeRange::halo3_object`),
            // so each object is tested from a camera framing it alone
            // (`aim_at_bounds`, as P2-F's 040_voi gate looks beside one):
            // its instances must be in the culled set and leaving them out
            // must change the picture. Structure may hide some; one must show.
            let mut picks: Vec<PickId> = Vec::new();
            for i in part.placed.instances.clone() {
                let pick = scene.scene.instances[i as usize].pick;
                if !picks.contains(&pick) {
                    picks.push(pick);
                }
            }
            let groups: Vec<Vec<u32>> = picks.iter().take(8).map(|pick| part.placed.instances.clone().filter(|&i| scene.scene.instances[i as usize].pick == *pick).collect()).collect();
            let shown = own_views_change(&level, &scene, &frame, &gpu, &mut caches, &groups, "object");
            println!("  control: {shown} of {} objects tested change the picture", picks.len().min(8));
            assert!(shown > 0, "{scenario}: the objects' control agrees: no object changed its own view");
        }
        // Cubemaps by checksum: draws on a placed cubemap, and (where the
        // level places any) the picture with every material on the default
        // cube must differ.
        let placed_cubes = scene.scene.instances.iter().filter(|i| part.cubemaps.as_ref().is_some_and(|t| t.choice(i.cluster, i.cubemap).is_some())).count();
        println!("  cubemaps: {placed_cubes} instances bind a placed cubemap");
        if expect_cubemaps {
            assert!(placed_cubes > 0, "{scenario}: no instance binds a placed cubemap");
            // Only a pass that samples a dynamic environment map reads them:
            // each such instance framed alone, with and without the level's
            // cubemaps.
            println!("  cubemaps: {} instances on a placed cubemap whose shader reads one", part.cubemap_instances.len());
            assert!(!part.cubemap_instances.is_empty(), "{scenario}: no drawn instance's shader reads a dynamic environment map on a placed cubemap");
            let mut shown = 0;
            for &i in part.cubemap_instances.iter().take(6) {
                let near = super::super::scene_build::aim_at_bounds(&group_bounds(&scene, &[i]));
                let mut state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
                let culled = super::super::debug_frame::visible_level(&level, &scene, &near, SIZE, true, &mut state).visible;
                let near_view = near.view(SIZE);
                let (placed, _) = draw(&gpu, &mut caches, &frame, &scene.scene, &culled, &near_view);
                for material in &part.materials {
                    material.set_cubemaps(None);
                }
                let (default_cubes, _) = draw(&gpu, &mut caches, &frame, &scene.scene, &culled, &near_view);
                for material in &part.materials {
                    material.set_cubemaps(part.cubemaps.clone());
                }
                let cubes = differing(&placed, &default_cubes);
                println!("  cubemap instance {i}: {cubes} px differ on the default cube");
                if cubes > 0 {
                    shown += 1;
                }
            }
            assert!(shown > 0, "{scenario}: the cubemaps' control agrees");
        }
        // Runtime decals and water: each tested from a camera framing it.
        for (what, tags, expected) in [("decal", DrawableTags::DECAL.union(DrawableTags::DECAL_LIT).union(DrawableTags::DECAL_BUMP), expect_decals), ("water", DrawableTags::WATER, false), ("decorator block", DrawableTags::DECORATOR, assembly.decorators.bsps.iter().any(|b| b.placed > 0))] {
            let groups = tagged(&scene, tags, 6);
            println!("  {what}s: {} instances in the scene", scene.scene.instances.iter().filter(|i| i.tags.intersects(tags)).count());
            if groups.is_empty() {
                assert!(!expected, "{scenario}: no {what} composed: {:?}", part.notes.iter().filter(|n| n.contains("layers") || n.contains("decals")).take(5).collect::<Vec<_>>());
                continue;
            }
            let shown = own_views_change(&level, &scene, &frame, &gpu, &mut caches, &groups, what);
            println!("  control: {shown} of {} {what}s change their own view", groups.len());
            assert!(shown > 0, "{scenario}: the {what}s' control agrees: none changed its own view");
        }
        let fogged = part.layers.contains(&"reach screen fog");
        if fogged {
            let (clear, _) = draw(&gpu, &mut caches, &frame, &scene.scene, &without(DrawableTags::SCREEN), &view);
            let fog = differing(&picture, &clear);
            println!("  control: {fog} px differ with the screen fog left out");
            if expect_fog {
                assert!(fog > 0, "{scenario}: the screen fog's control agrees: the fog changed nothing");
            }
        } else {
            assert!(!expect_fog, "{scenario}: the screen fog was not composed: {:?}", part.notes.iter().find(|n| n.starts_with("screen fog")));
        }
        if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
            let name = scenario.rsplit('\\').next().unwrap_or("reach");
            let path = std::path::Path::new(&dir).join(format!("level_reach_{name}.png"));
            if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], picture) {
                let _ = image.save(&path);
            }
        }
    }

    #[test]
    fn forge_halo_composes_through_reachs_frame() {
        reach_level_gate("levels\\multi\\forge_halo\\forge_halo", true, true, true, false);
    }

    #[test]
    fn m35_composes_through_reachs_frame() {
        reach_level_gate("levels\\solo\\m35\\m35", true, false, false, true);
    }

    #[test]
    fn sword_slayer_composes_through_reachs_frame() {
        reach_level_gate("levels\\multi\\20_sword_slayer\\20_sword_slayer", false, false, false, false);
    }
}
