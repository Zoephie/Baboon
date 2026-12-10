//! A Halo 4 level dressed for its game frame, on the load's worker (H4-B).
//!
//! After `scene_build::build_level_scene` (every active BSP's meshes, its
//! clusters and its instances, the prefab merge already in the structure):
//!
//! 1. **Lightmaps.** Per BSP, H4-A's `halo4_bsp_lighting` (the `Lbsp` the
//!    loader kept as valid, or none): the compress, scale and sun constants,
//!    each instance's entry (`update_cluster_instance_stream_and_determine_
//!    lighting_attributes`, M 0x14088ECB0), and the six per-pixel and two
//!    per-vertex textures (`MaterialSubmitSetLightmapBSP`: 1-h4 §3.3), bound
//!    by the shader's names; `ps_lightmap_sharpen_falloff` is
//!    `rasterizer_globals.material textures[0]`.
//! 2. **Materials.** Each BSP material (a `material` tag) resolved as the GL
//!    preview resolves it (`resolve_h4_material`: the bake, the maps, the
//!    per-draw functions), then one [`H4Material`] per (material, lit
//!    technique, vertex type): `albedo` and the part's lit entry for opaque
//!    materials, the single-pass twin for blended ones (`world` for cluster
//!    parts, `rigid` for instances: 1-h4 §3.6). A cluster part takes
//!    per-pixel or per-vertex by its `per vertex lightmap part` flag
//!    (`render_cluster_mesh_part`, M 0x14088C6F0); an instance takes its
//!    record's entry. `vertex_color_lighting` (entry 17), which no kit shader
//!    compiles, takes the chosen deviation: `static_probe` under the default
//!    lighting (4-h4-digest.md section 4).
//! 3. **Meshes.** Every mesh re-laid as Halo 4's level vertex
//!    (`h4_level_layout`); a cluster's mesh takes its parts' materials; an
//!    instance whose entry reads the lightmap's UVs gets its own copy of its
//!    mesh with its `per_instance_lightmap_texcoords` in `TEXCOORD1` (the
//!    executor binds no second stream yet), the others share one copy per
//!    (mesh, entry).
//! 4. **The frame.** `h4_level_frame` with Halo 4's composite on the screen
//!    quad (the preview's camera fx: `H4_PREVIEW_STOPS`, the filmic curve,
//!    `globals\defaults\default`'s grading).
//!
//! 5. **Decorators** (H4-C, `games::halo4::decorators`): H4-A's rebuilt
//!    blocks drawn in stage 5 into the albedo under stencil mode 9, moved into
//!    the light by stage 12 (explicit 144, stencil mode 25). The set
//!    definitions are read again over the scenario tree
//!    (`halo4_decorator_inputs_load`), as the assembly's are.
//! 6. **Light cones** (H4-C, `games::halo4::light_cones`): each
//!    `structure_meta` cone a quad with its `licn` material among the
//!    transparents.
//!
//! Not composed yet: decals, water, forward lights, patchy and volume fog,
//! flares, the per-cluster camera fx. Analytic (`stli`) instance lights draw
//! without their light (`ps_boolean_using_analytic_light` 0).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use blam_sim::scenario::scenario_lightmap_halo4::{Halo4BspEntryLighting, Halo4Entry, halo4_bsp_lighting, uvs_of};
use blam_sim::scenario::scenario_level_assembly_halo4::{Halo4LevelAssembly, halo4_level_assembly};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider;
use blam_tags::render_model::GeometryPartType;

use super::scene_build::{InstanceOrigin, LevelScene};
use crate::app::model_preview::common::fields::elements;
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::gen3::effects::screen::Gen3ScreenSettings;
use crate::app::model_preview::gen3::shaders::{Gen3Blend, Gen3Material};
use crate::app::model_preview::h4::lighting::read_h4_color_grading;
use crate::app::model_preview::h4::materials::resolve_h4_material;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::resolve_caches;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::games::halo2::screen::{screen_instance, screen_quad};
use crate::app::model_preview::next::games::halo3::level_frame::{BitmapSource, LevelSource};
use crate::app::model_preview::next::games::halo4::level_frame::{
    ALBEDO, BILINEAR_CLAMP, DEFAULT_LIT_CLEAR, H4BspBindings, H4LevelLighting, LIGHTMAP_TEXTURE_NAMES, STATIC_LIGHTING, TRANSPARENT, cluster_entry,
    entry_technique, h4_level_frame, level_vertices, structure_technique,
};
use crate::app::model_preview::next::games::halo4::materials::{H4LevelGlobals, H4Material, h4_level_layout};
use crate::app::model_preview::next::games::halo4::decorators::{H4SinglePassComposite, composite_quad, composite_stage, decorator_stage, h4_decorators_layer};
use crate::app::model_preview::next::games::halo4::level_frame::H4Slot;
use crate::app::model_preview::next::games::halo4::light_cones::h4_light_cones_layer;
use crate::app::model_preview::next::games::halo4::object_frame::{H4Composite, H4CompositeSettings};
use crate::app::model_preview::next::games::halo4::fog::{FOG_PASSES, H4FogPass, fog_entries, fog_quad};
use crate::app::model_preview::next::games::halo4::level_frame::FOG_TABLE_TARGET;
use crate::app::model_preview::next::games::halo4::lights::{H4ScreenLight, LIGHT, drawn_technique, dynamic_lit_light};
use crate::app::model_preview::next::games::halo4::objects::{H4ObjectLighting, H4ObjectMeshes, H4PassLight, level_object_lights};
use crate::app::model_preview::next::games::halo4::shaders::{H4Shaders, H4Vertex};
use crate::app::model_preview::next::games::halo3::objects::{Halo3ObjectInputs, Halo3ObjectModel, compose, halo3_level_objects, halo3_object_definition, halo3_place_object_meshes};
use crate::app::model_preview::next::scene::{DrawableTags, FadeRange, Instance, PickId, RegionMask, Scene};
use crate::app::model_preview::next::gpu::SamplerState;
use crate::app::model_preview::next::scene::{EntryName, InstanceLighting, MaterialEntry, MaterialId, MeshDesc, MeshEntry, MeshId, PartKind};
use crate::app::model_preview::next::stages::FrameDesc;
use crate::core::shader_interface::TextureKind as InterfaceTextureKind;

/// What dressing a Halo 4 level made of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Halo4ComposeStats {
    /// BSP materials resolved, and those that did not resolve or build.
    pub materials: usize,
    pub materials_failed: usize,
    /// Distinct (material, technique, vertex) materials built.
    pub built: usize,
    /// Parts or instances that took the `static_probe` deviation.
    pub deviations: usize,
    /// Instances given their own mesh for their lightmap UVs.
    pub uv_copies: usize,
    /// BSPs with a valid lightmap.
    pub lightmapped_bsps: usize,
    /// Dynamic `stli` lights drawn screen-space, and those left out
    /// (forward, too dark, or their pass did not build).
    pub lights: usize,
    pub lights_left_out: usize,
    /// Screen fog passes built (of six).
    pub fog_passes: usize,
    /// Object instances placed, sky instances, object materials built and
    /// failed, and `Level::objects` H4-A sampled (not default lighting).
    pub objects: usize,
    pub sky: usize,
    pub object_materials: usize,
    pub object_materials_failed: usize,
    pub lit_objects: usize,
    /// Decorator blocks placed, the placements they hold, blocks left out
    /// (past the byte budget or a set that did not build), and whether the
    /// single-pass composite built.
    pub decorator_blocks: usize,
    pub decorator_instances: usize,
    pub decorator_blocks_left_out: usize,
    pub single_pass_composite: bool,
    /// The throttle's `decorator fade dist scale`, ×1000.
    pub decorator_throttle_milli: i32,
    /// Light cones placed, and those left out (no tag, or the `licn` did not
    /// build).
    pub light_cones: usize,
    pub light_cones_left_out: usize,
}

/// A Halo 4 level's game part of its [`LevelScene`].
pub struct Halo4Part {
    /// The level's frame without the per-view stages (the composite's quad
    /// has its own visible set); [`Self::frame_now`] adds the lights.
    pub frame: FrameDesc,
    /// The Dynamic lights' screen quad (a scene instance), when any light
    /// built.
    pub lights_quad: Option<u32>,
    /// The last view ([`Self::set_frame_view`]): the lights' stage draws
    /// from it (their constants rebuild the world from the pixel).
    pub view: std::sync::Mutex<Option<crate::app::model_preview::next::camera::View>>,
    /// The screen fog (stage 15), when the level has an atmosphere and its
    /// passes built.
    pub fog: Option<H4FogLayer>,
    /// The camera's cluster (`VisibleLevel::start`), for the fog's
    /// atmosphere palette entry ([`Self::set_frame_cluster`]).
    pub cluster: std::sync::Mutex<Option<(u8, u16)>>,
    /// The decorators' winds and clock: the camera's BSP picks the wind.
    pub decorator_wind: Option<Arc<crate::app::model_preview::next::games::halo4::decorators::H4DecoratorWind>>,
    /// What the materials' draws read beyond themselves.
    pub lighting: Arc<H4LevelLighting>,
    pub stats: Halo4ComposeStats,
    pub notes: Vec<String>,
    pub timings: Vec<(&'static str, std::time::Duration)>,
}

/// The materials of one BSP material, by (lit technique, vertex type).
#[derive(Default)]
struct Built {
    resolved: Option<(Arc<Gen3Material>, String)>,
    by_entry: HashMap<(&'static str, H4Vertex), Option<MaterialId>>,
}

/// The lit technique a part of `blend` draws with for lighting `entry`:
/// opaque parts their static entry; blended parts the single-pass twin of
/// its kind (pass 7's map: per-pixel → 21, per-vertex → 22, probe → 23,
/// 1-h4 §2.4).
fn lit_technique(blend: Gen3Blend, entry: Halo4Entry, has: &mut dyn FnMut(&str) -> bool) -> (&'static str, bool) {
    if blend == Gen3Blend::Opaque {
        return structure_technique(entry, has);
    }
    let twin = match entry {
        Halo4Entry::StaticPerVertex | Halo4Entry::StaticPerVertexAo => "single_pass_per_vertex",
        Halo4Entry::StaticProbe | Halo4Entry::VertexColorLighting => "single_pass_single_probe",
        _ => "single_pass_per_pixel",
    };
    if has(twin) { (twin, entry == Halo4Entry::VertexColorLighting) } else { ("single_pass_single_probe", true) }
}

/// Whether `technique` reads the lightmap's UV stream (entries 2–6, 9, 10,
/// 21, 34–36: `render_submit_vertex_streams`, M 0x1408AB4B0).
fn reads_lightmap_uvs(technique: &str) -> bool {
    technique.starts_with("static_per_pixel") || technique == "single_pass_per_pixel"
}

/// `level`'s scene with Halo 4's frame (module doc). The lead's
/// `LevelScene` carries it as `halo4`.
pub fn build_halo4_level_scene(level: &Level, source: &LevelSource) -> LevelScene {
    let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
    let started = Instant::now();
    let assembly = halo4_level_assembly(level, &mut provider);
    let assembled = started.elapsed();
    let mut out = super::scene_build::build_level_scene(level);
    let mut part = dress_halo4(level, &mut out, source, Some(&assembly));
    part.timings.insert(0, ("halo4 level assembly (engine)", assembled));
    part.notes.extend(assembly.warnings.iter().take(20).map(|w| format!("assembly: {w}")));
    out.halo4 = Some(part);
    out
}

/// Dress `scene` (built from `level` by `build_level_scene`) for Halo 4's
/// frame, reading tags from `source`; with H4-A's `assembly`, its BSP
/// lighting (the scenario entries' authored probe and sharpening read) and
/// the placed objects and sky lit by it.
pub fn dress_halo4(level: &Level, scene: &mut LevelScene, source: &LevelSource, assembly: Option<&Halo4LevelAssembly>) -> Halo4Part {
    let mut timings = Vec::new();
    let mut started = Instant::now();
    let mut step = |name: &'static str, timings: &mut Vec<(&'static str, std::time::Duration)>| {
        timings.push((name, started.elapsed()));
        started = Instant::now();
    };
    let tag_source = source.tag_source();
    let reader = TagReader::new(&tag_source);
    let mut caches = resolve_caches(&tag_source);
    let mut shaders = H4Shaders::new(&tag_source);
    let mut notes = Vec::new();
    let mut stats = Halo4ComposeStats::default();

    // 1. Lightmaps.
    let mut bsps = HashMap::new();
    for bsp in &level.bsps {
        let lighting = assembly
            .and_then(|a| a.bsps.iter().find(|b| b.index == bsp.index))
            .map(|b| b.lighting.clone())
            .unwrap_or_else(|| halo4_bsp_lighting(bsp.index, &bsp.structure, bsp.lightmap.as_ref(), &Halo4BspEntryLighting::default()));
        stats.lightmapped_bsps += usize::from(lighting.valid);
        let mut textures = HashMap::new();
        for (slot, reference) in lighting.textures.iter().enumerate() {
            let Some(&(name, bilinear)) = LIGHTMAP_TEXTURE_NAMES.get(slot) else { continue };
            if reference.path.is_empty() {
                continue;
            }
            let kind = if [0, 1, 6, 7].contains(&slot) { InterfaceTextureKind::D2Array } else { InterfaceTextureKind::D2 };
            let sampler = if bilinear { BILINEAR_CLAMP } else { SamplerState::point_clamp() };
            textures.insert(name, BitmapSource { source: tag_source.clone(), path: reference.path.clone(), image: 0, kind }.texture(sampler));
        }
        bsps.insert(bsp.index, H4BspBindings { lighting, textures });
    }
    let sharpen_falloff = reader
        .load("globals\\rasterizer_globals", "rasterizer_globals", *b"rasg")
        .ok()
        .and_then(|globals| elements(globals.root(), "material textures").first().and_then(|first| first.read_tag_ref_path("material textures")))
        .filter(|path| !path.is_empty())
        .map(|path| BitmapSource { source: tag_source.clone(), path, image: 0, kind: InterfaceTextureKind::D2 }.texture(BILINEAR_CLAMP));
    if sharpen_falloff.is_none() {
        notes.push("rasterizer_globals names no lightmap falloff sharpening texture".to_owned());
    }
    step("halo4 lightmaps", &mut timings);

    // Each scene instance's record, by its pick (its scene index).
    let mut records = vec![None; scene.scene.instances.len()];
    for (index, origin) in scene.origins.iter().enumerate() {
        if let InstanceOrigin::Instance { bsp, index: instance } = *origin
            && let Some(record) = bsps.get(&bsp).and_then(|b: &H4BspBindings| b.lighting.instances.get(usize::from(instance)))
            && let Some(slot) = records.get_mut(index)
        {
            *slot = Some((bsp, *record));
        }
    }
    let lighting = Arc::new(H4LevelLighting { bsps, instances: records, sharpen_falloff });
    let globals: Arc<dyn H4LevelGlobals> = lighting.clone();

    // 2. Materials, resolved on first use.
    let mut built: HashMap<(u8, u16), Built> = HashMap::new();
    let mut material_for = |scene: &mut LevelScene, stats: &mut Halo4ComposeStats, notes: &mut Vec<String>, bsp: u8, material: u16, entry: Halo4Entry, vertex: H4Vertex| -> Option<(MaterialId, PartKind, bool)> {
        let slot = built.entry((bsp, material)).or_insert_with(|| {
            stats.materials += 1;
            let reference = level.bsps.iter().find(|b| b.index == bsp).and_then(|b| b.structure.materials.get(usize::from(material)));
            let resolved = reference.and_then(|reference| {
                let tag = reader.load(&reference.path, "material", *b"mat ").map_err(|error| notes.push(format!("{}: {error}", reference.path))).ok()?;
                let resolved = resolve_h4_material(&reader, &tag, &mut caches);
                let shader = blam_tags::material::Material::from_tag(&tag).shader;
                match resolved.gen3 {
                    Some(gen3) if !shader.is_empty() => Some((gen3, shader)),
                    _ => {
                        notes.push(format!("{}: {}", reference.path, resolved.error.unwrap_or_else(|| "not drawn".to_owned())));
                        None
                    }
                }
            });
            if resolved.is_none() {
                stats.materials_failed += 1;
            }
            Built { resolved, by_entry: HashMap::new() }
        });
        let (gen3, shader) = slot.resolved.clone()?;
        let (technique, deviation) = lit_technique(gen3.blend, entry, &mut |technique| shaders.has_technique(&shader, technique));
        let kind = if gen3.blend == Gen3Blend::Opaque { PartKind::Opaque } else { PartKind::Transparent };
        let id = (*slot.by_entry.entry((technique, vertex)).or_insert_with(|| {
            let mut wanted: Vec<(EntryName, &'static str)> = Vec::new();
            if kind == PartKind::Opaque {
                if shaders.has_technique(&shader, "albedo") {
                    wanted.push((ALBEDO, "albedo"));
                }
                wanted.push((STATIC_LIGHTING, technique));
            } else {
                wanted.push((TRANSPARENT, technique));
            }
            match H4Material::with_entries(&mut shaders, &shader, gen3.clone(), &wanted, &[vertex], DepthConvention::Direct, false) {
                Ok(material) => {
                    material.set_level(globals.clone());
                    stats.built += 1;
                    let id = MaterialId(scene.scene.materials.len() as u32);
                    scene.scene.materials.push(MaterialEntry { passes: Arc::new(material) });
                    Some(id)
                }
                Err(why) => {
                    notes.push(format!("{shader} {technique}: {why}"));
                    None
                }
            }
        }))?;
        Some((id, kind, deviation))
    };

    // 3. Meshes: clusters' own, instances' by entry (or their own UVs).
    let level_layout = h4_level_layout();
    let mut variants: HashMap<(u32, &'static str), MeshId> = HashMap::new();
    for index in 0..scene.scene.instances.len() {
        let Some(origin) = scene.origins.get(index).copied() else { continue };
        let Some(instance_mesh) = scene.scene.instances.get(index).map(|instance| instance.mesh) else { continue };
        let Some(mesh_origin) = scene.meshes.get(instance_mesh.0 as usize).copied() else { continue };
        let Some(bsp) = level.bsps.iter().find(|b| b.index == mesh_origin.bsp) else { continue };
        let Some(level_mesh) = bsp.geometry.meshes.get(usize::from(mesh_origin.mesh)) else { continue };
        let lightmapped = lighting.bsps.get(&bsp.index).is_some_and(|b| b.lighting.valid);
        let (entry, vertex, uvs) = match origin {
            InstanceOrigin::Cluster { .. } => (None, H4Vertex::World, None),
            InstanceOrigin::Instance { index: instance_index, .. } => {
                let record = lighting.instances.get(index).copied().flatten().map(|(_, record)| record);
                let entry = record.map_or(Halo4Entry::VertexColorLighting, |r| r.entry);
                let uvs = bsp.lightmap.as_ref().and_then(|lm| uvs_of(lm, usize::from(instance_index)));
                (Some(entry), H4Vertex::Rigid, uvs)
            }
            InstanceOrigin::Layer { .. } => continue,
        };
        let mut parts = Vec::new();
        let mut instance_entry = None;
        for part in level_mesh.parts.iter().filter(|part| part.part_type != GeometryPartType::LightmapOnly) {
            let part_entry = entry.unwrap_or_else(|| cluster_entry(lightmapped, part.part_flags.per_vertex_lightmap_part));
            let Some((material, kind, deviation)) = material_for(scene, &mut stats, &mut notes, bsp.index, part.material, part_entry, vertex) else { continue };
            stats.deviations += usize::from(deviation);
            instance_entry.get_or_insert(part_entry);
            parts.push(crate::app::model_preview::next::scene::MeshPart {
                index_start: part.index_start,
                index_count: part.index_count,
                material,
                kind,
                sort: part.sort.map(|s| crate::app::model_preview::next::scene::SortPoint { position: [s.position.x, s.position.y, s.position.z] }),
            });
        }
        let own_uvs = uvs.filter(|_| instance_entry.and_then(entry_technique).is_some_and(reads_lightmap_uvs));
        let entry_key = instance_entry.and_then(entry_technique).unwrap_or("deviation");
        let cluster = matches!(origin, InstanceOrigin::Cluster { .. });
        let reuse = if own_uvs.is_some() || cluster { None } else { variants.get(&(instance_mesh.0, entry_key)).copied() };
        let mesh = match reuse {
            Some(mesh) => mesh,
            None => {
                let base = &scene.scene.meshes[instance_mesh.0 as usize].desc;
                let desc = MeshDesc {
                    layout: level_layout.clone(),
                    vertices: Arc::from(level_vertices(level_mesh, own_uvs)),
                    indices: base.indices.clone(),
                    parts,
                    streams: Vec::new(),
                    bounds: base.bounds,
                };
                stats.uv_copies += usize::from(own_uvs.is_some());
                if cluster {
                    // A cluster's mesh is its own: re-laid in place.
                    scene.scene.meshes[instance_mesh.0 as usize].desc = desc;
                    instance_mesh
                } else {
                    let id = MeshId(scene.scene.meshes.len() as u32);
                    scene.scene.meshes.push(MeshEntry { desc });
                    scene.meshes.push(mesh_origin);
                    if own_uvs.is_none() {
                        variants.insert((instance_mesh.0, entry_key), id);
                    }
                    id
                }
            }
        };
        let lighting_kind = match (instance_entry, origin) {
            (Some(Halo4Entry::StaticPerVertex | Halo4Entry::StaticPerVertexAo), InstanceOrigin::Instance { .. }) => {
                let offset = lighting.instances.get(index).copied().flatten().map_or(0, |(_, r)| r.pervertex_offset.max(0) as u32);
                InstanceLighting::PerVertex { bsp: bsp.index, offset }
            }
            (Some(Halo4Entry::StaticProbe | Halo4Entry::VertexColorLighting) | None, _) => InstanceLighting::None,
            _ => InstanceLighting::PerPixel { bsp: bsp.index },
        };
        if let Some(placed) = scene.scene.instances.get_mut(index) {
            placed.mesh = mesh;
            placed.lighting = lighting_kind;
        }
    }
    step("halo4 materials and meshes", &mut timings);

    // Objects and the sky, lit by H4-A's samples.
    if let Some(assembly) = assembly {
        let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
        let objects = halo3_level_objects(level, &Halo3ObjectInputs { lighting: &[], cubemaps: &[] }, &mut provider);
        notes.extend(objects.warnings.iter().take(20).map(|w| format!("objects: {w}")));
        let mut lights = level_object_lights(&objects, &assembly.object_lights);
        let sky_light = lights.len() as u32;
        lights.push(H4PassLight::sky());
        let mut builder = H4ObjectMeshes::new(&tag_source, &mut shaders);
        let layer = 1u16;
        let first_mesh = scene.scene.meshes.len() as u32;
        let first_instance = scene.scene.instances.len() as u32;
        let placed = {
            let mut build = |s: &mut Scene, m: &Halo3ObjectModel, r: &RegionMask| -> Vec<(MeshId, [f32; 12])> { builder.build(s, m, r) };
            halo3_place_object_meshes(&mut scene.scene, &objects, &mut build)
        };
        stats.objects = placed.instances.len();
        add_sky(level, &mut provider, &mut scene.scene, &mut builder, sky_light, &mut notes);
        stats.sky = scene.scene.instances.len() - first_instance as usize - stats.objects;
        name_layer(scene, layer, first_instance..scene.scene.instances.len() as u32, first_mesh);
        let object_lighting: Arc<dyn H4LevelGlobals> = Arc::new(H4ObjectLighting { lights, sharpen_falloff: lighting.sharpen_falloff.clone() });
        builder.finish(&object_lighting);
        (stats.object_materials, stats.object_materials_failed) = builder.counts();
        stats.lit_objects = assembly.object_lights.iter().filter(|l| l.sample.is_some()).count();
        notes.extend(builder.notes.iter().take(20).cloned());
        step("halo4 objects and sky", &mut timings);
    }

    // Dynamic `stli` lights (stage 13): one material each on their quad,
    // those that add first.
    let mut lights_quad = None;
    if let Some(assembly) = assembly {
        let mut built: Vec<H4ScreenLight> = Vec::new();
        for light in assembly.bsps.iter().flat_map(|b| b.lights.iter()) {
            let Some(lit) = dynamic_lit_light(light) else {
                stats.lights_left_out += 1;
                continue;
            };
            match H4ScreenLight::new(&mut shaders, &tag_source, lit, drawn_technique(light)) {
                Ok(made) => built.push(made),
                Err(why) => {
                    stats.lights_left_out += 1;
                    notes.push(format!("light {}: {why}", light.instance));
                }
            }
        }
        built.sort_by_key(H4ScreenLight::subtracts);
        stats.lights = built.len();
        if !built.is_empty() {
            let first = scene.scene.materials.len() as u32;
            let ids: Vec<MaterialId> = (0..built.len() as u32).map(|k| MaterialId(first + k)).collect();
            scene.scene.materials.extend(built.into_iter().map(|light| MaterialEntry { passes: Arc::new(light) }));
            let mesh = MeshId(scene.scene.meshes.len() as u32);
            scene.scene.meshes.push(MeshEntry { desc: screen_quad(&ids) });
            scene.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: 0, layer: Some(2) });
            lights_quad = Some(scene.scene.instances.len() as u32);
            scene.scene.instances.push(screen_instance(mesh));
            scene.origins.push(InstanceOrigin::Layer { layer: 2, pick: PickId::NONE });
        }
        step("halo4 dynamic lights", &mut timings);
    }

    // The screen fog (stage 15): explicit `screen_atmospheric_fog`, found by
    // its path among `rasterizer_globals`' explicit shaders.
    let mut fog = None;
    if let Some(assembly) = assembly {
        let index = reader.load("globals\\rasterizer_globals", "rasterizer_globals", *b"rasg").ok().and_then(|globals| {
            elements(globals.root(), "explicit shaders").iter().position(|entry| {
                entry.read_tag_ref_path("explicit pixel shader").is_some_and(|path| path.to_ascii_lowercase().ends_with("postprocess\\screen_atmospheric_fog"))
            })
        });
        match index {
            Some(index) => {
                let mut passes = Vec::new();
                for (entry, technique) in FOG_PASSES {
                    match H4FogPass::new(&mut shaders, &tag_source, index, entry, technique) {
                        Ok(pass) => passes.push(Arc::new(pass)),
                        Err(why) => notes.push(format!("screen fog technique {technique}: {why}")),
                    }
                }
                if !passes.is_empty() {
                    let first = scene.scene.materials.len() as u32;
                    let ids: Vec<MaterialId> = (0..passes.len() as u32).map(|k| MaterialId(first + k)).collect();
                    scene.scene.materials.extend(passes.iter().map(|pass| MaterialEntry { passes: pass.clone() }));
                    let mesh = MeshId(scene.scene.meshes.len() as u32);
                    scene.scene.meshes.push(MeshEntry { desc: fog_quad(&ids) });
                    scene.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: 0, layer: Some(3) });
                    let quad = scene.scene.instances.len() as u32;
                    scene.scene.instances.push(screen_instance(mesh));
                    scene.origins.push(InstanceOrigin::Layer { layer: 3, pick: PickId::NONE });
                    let sun = assembly.bsps.iter().find_map(|b| b.lighting.sun);
                    stats.fog_passes = passes.len();
                    let atmosphere_index = assembly.bsps.iter().map(|b| (b.index, b.atmosphere.clone())).collect();
                    fog = Some(H4FogLayer { atmosphere: assembly.atmosphere.clone(), sun, atmosphere_index, quad, passes });
                }
            }
            None => notes.push("rasterizer_globals names no screen_atmospheric_fog".to_owned()),
        }
        step("halo4 screen fog", &mut timings);
    }

    // 5. Decorators (stage 5) and the single-pass composite (stage 12).
    let mut layers = Vec::new();
    let mut decorator_wind_held = None;
    if let Some(assembly) = assembly
        && assembly.decorators.bsps.iter().any(|b| b.placed > 0)
    {
        let mut provider = super::provider::SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
        let tree = scenario_layers(level, &mut provider, &mut notes);
        let inputs = blam_sim::decorators::decorator_bake_halo4::halo4_decorator_inputs_load(&mut provider, &tree);
        drop(tree);
        let definitions: Vec<_> = inputs.sets.iter().map(|set| (set.set.clone(), set.definition.clone())).collect();
        let (first_mesh, first_instance) = (scene.scene.meshes.len() as u32, scene.scene.instances.len() as u32);
        let sun_of = |bsp: u8| lighting.bsps.get(&bsp).and_then(|b| b.lighting.sun);
        let throttle = decorator_throttle(&reader, level);
        let wind = Arc::new(decorator_wind(&reader, &tag_source, level));
        stats.decorator_throttle_milli = (throttle * 1000.0) as i32;
        let built = h4_decorators_layer(&mut scene.scene, &assembly.decorators.bsps, &definitions, &mut provider, &tag_source, &mut shaders, &sun_of, throttle, &wind);
        decorator_wind_held = Some(wind);
        name_layer(scene, 4, first_instance..scene.scene.instances.len() as u32, first_mesh);
        stats.decorator_blocks = built.blocks;
        stats.decorator_instances = built.instances;
        stats.decorator_blocks_left_out = built.left_out;
        notes.extend(built.notes.into_iter().take(20));
        if built.blocks > 0 {
            // `rasterizer_stipple_initialize`'s pattern first (explicit 45).
            match crate::app::model_preview::next::games::halo4::decorators::H4StipplePass::all(&mut shaders, &tag_source) {
                Ok(passes) => {
                    let first = scene.scene.materials.len() as u32;
                    let ids: Vec<MaterialId> = (0..passes.len() as u32).map(|k| MaterialId(first + k)).collect();
                    scene.scene.materials.extend(passes.into_iter().map(|pass| MaterialEntry { passes: Arc::new(pass) }));
                    let mesh = MeshId(scene.scene.meshes.len() as u32);
                    scene.scene.meshes.push(MeshEntry { desc: fog_quad(&ids) });
                    scene.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: 0, layer: Some(7) });
                    let quad = scene.scene.instances.len() as u32;
                    scene.scene.instances.push(screen_instance(mesh));
                    scene.origins.push(InstanceOrigin::Layer { layer: 7, pick: PickId::NONE });
                    layers.push((H4Slot::Decorators, crate::app::model_preview::next::games::halo4::decorators::stipple_stage(quad)));
                }
                Err(why) => notes.push(format!("stencil stipple (explicit 45): {why}")),
            }
            layers.push((H4Slot::Decorators, decorator_stage()));
            match H4SinglePassComposite::new(&mut shaders, &tag_source) {
                Ok(made) => {
                    let material = MaterialId(scene.scene.materials.len() as u32);
                    scene.scene.materials.push(MaterialEntry { passes: Arc::new(made) });
                    let mesh = MeshId(scene.scene.meshes.len() as u32);
                    scene.scene.meshes.push(MeshEntry { desc: composite_quad(material) });
                    scene.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: 0, layer: Some(6) });
                    let quad = scene.scene.instances.len() as u32;
                    scene.scene.instances.push(screen_instance(mesh));
                    scene.origins.push(InstanceOrigin::Layer { layer: 6, pick: PickId::NONE });
                    layers.push((H4Slot::SinglePassComposite, composite_stage(quad)));
                    stats.single_pass_composite = true;
                }
                Err(why) => notes.push(format!("single-pass composite (explicit 144): {why}")),
            }
        }
        step("halo4 decorators", &mut timings);
    }

    // 6. Light cones, among the transparents.
    if let Some(assembly) = assembly
        && !assembly.light_cones.is_empty()
    {
        let (first_mesh, first_instance) = (scene.scene.meshes.len() as u32, scene.scene.instances.len() as u32);
        let built = h4_light_cones_layer(&mut scene.scene, &assembly.light_cones, &tag_source, &mut shaders);
        name_layer(scene, 5, first_instance..scene.scene.instances.len() as u32, first_mesh);
        stats.light_cones = built.cones;
        stats.light_cones_left_out = built.left_out;
        notes.extend(built.notes.into_iter().take(20));
        step("halo4 light cones", &mut timings);
    }

    // 4. The screen quad, its composite, and the frame.
    let grading = read_h4_color_grading(&reader).map(|(image, ..)| image);
    let size = grading.as_deref().and_then(|image| match image {
        Image::Volume { width, height, depth, .. } => Some([*width, *height, *depth]),
        _ => None,
    });
    let composite = Arc::new(H4Composite::new(&H4CompositeSettings::new(&Gen3ScreenSettings::default(), size), grading));
    let composite_id = MaterialId(scene.scene.materials.len() as u32);
    scene.scene.materials.push(MaterialEntry { passes: composite });
    let quad = MeshId(scene.scene.meshes.len() as u32);
    scene.scene.meshes.push(MeshEntry { desc: screen_quad(&[composite_id]) });
    scene.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: 0, layer: Some(0) });
    let screen = scene.scene.instances.len() as u32;
    scene.scene.instances.push(screen_instance(quad));
    scene.origins.push(InstanceOrigin::Layer { layer: 0, pick: crate::app::model_preview::next::scene::PickId::NONE });
    let mut frame = h4_level_frame(screen, DEFAULT_LIT_CLEAR, layers);
    // The albedo draws' mode 16 reference: the structure's (M 0x14088BAD0).
    for stage in frame.stages.iter_mut().filter(|s| s.name == "albedo") {
        stage.stencil_reference = crate::app::model_preview::next::games::halo4::decorators::ALBEDO_STENCIL_REFERENCE;
    }
    step("halo4 frame", &mut timings);
    if stats.deviations > 0 {
        notes.push(format!("{} parts draw static_probe under the default lighting (vertex_color_lighting, or a technique the shader lacks)", stats.deviations));
    }
    notes.push("not composed yet: decals, water, forward lights, patchy and volume fog, flares, camera fx per cluster".to_owned());
    Halo4Part { frame, lights_quad, view: std::sync::Mutex::new(None), fog, cluster: std::sync::Mutex::new(None), decorator_wind: decorator_wind_held, lighting, stats, notes, timings }
}

impl Halo4Part {
    /// The view the next frame draws from (the lead calls it where the
    /// level's visible set is made each frame).
    pub fn set_frame_view(&self, view: crate::app::model_preview::next::camera::View) {
        if let Ok(mut held) = self.view.lock() {
            *held = Some(view);
        }
        if let Some(wind) = &self.decorator_wind
            && let Ok(mut held) = wind.view.lock()
        {
            *held = Some(view);
        }
    }

    /// The cluster the camera stands in (BSP, cluster), `None` outside every
    /// leaf: the lead calls it beside [`Self::set_frame_view`].
    pub fn set_frame_cluster(&self, cluster: Option<(u8, u16)>) {
        if let Ok(mut held) = self.cluster.lock() {
            *held = cluster;
        }
        if let Some(wind) = &self.decorator_wind
            && let Ok(mut bsp) = wind.camera_bsp.lock()
        {
            *bsp = cluster.map(|(bsp, _)| bsp);
        }
    }

    /// The frame with the per-view stages: the Dynamic lights after static
    /// lighting (stage 13), drawn from the last view over their own quad.
    pub fn frame_now(&self) -> FrameDesc {
        let view = self.view.lock().ok().and_then(|held| *held);
        let Some(view) = view else { return self.frame.clone() };
        let mut frame = self.frame.clone();
        if let Some(quad) = self.lights_quad {
            let at = frame.stages.iter().position(|s| s.name == "static lighting").map_or(frame.stages.len(), |i| i + 1);
            frame.stages.insert(at, lights_stage(quad, view));
        }
        if let Some(fog) = &self.fog {
            let cluster = self.cluster.lock().ok().and_then(|held| *held);
            let at = frame.stages.iter().position(|s| s.name == "transparents").unwrap_or(frame.stages.len());
            for (k, stage) in fog.stages(view, cluster).into_iter().enumerate() {
                frame.stages.insert(at + k, stage);
            }
        }
        frame
    }
}

/// The level's screen fog: H4-A's atmosphere, the camera BSP's sun, the
/// four passes on their quad.
pub struct H4FogLayer {
    pub atmosphere: blam_sim::sky_atm::atmosphere_fog_halo4::Halo4Atmosphere,
    pub sun: Option<([f32; 3], [f32; 3])>,
    /// Per BSP, each cluster's atmosphere palette entry (H4-A's nearest-
    /// centroid rebuild of `scenario cluster data`, 2-h4 §9).
    pub atmosphere_index: Vec<(u8, Vec<Option<u16>>)>,
    pub quad: u32,
    pub passes: Vec<Arc<H4FogPass>>,
}

impl H4FogLayer {
    /// Stage 15 for `view`: the table, then its apply, each pass given this
    /// view's constants (`Halo4Atmosphere::sample` at the eye, with the
    /// camera cluster's atmosphere index: `compute_atmosphere_values_from_
    /// camera`, X 0x82990CE8). None without fog.
    pub fn stages(&self, view: crate::app::model_preview::next::camera::View, cluster: Option<(u8, u16)>) -> Vec<crate::app::model_preview::next::stages::StageDesc> {
        use crate::app::model_preview::next::stages::{PassFilter, Select, StageDesc, StageKind, StageView, TargetRef, TargetSet};
        let eye = blam_tags::math::RealPoint3d { x: view.position[0], y: view.position[1], z: view.position[2] };
        let (weights, blend, constants) = self.atmosphere.sample(self.palette_entry(cluster), eye, self.sun);
        let functions = self.atmosphere.function_tables(&weights, &blend);
        let Some((table, apply)) = fog_entries(&constants, functions.is_some()) else { return Vec::new() };
        for pass in &self.passes {
            pass.set_constants(constants);
            pass.set_functions(functions.clone());
        }
        let visible = crate::app::model_preview::next::scene::VisibleSet { instances: vec![(self.quad, 1.0)], objects: Vec::new() };
        let stage_view = Arc::new(StageView { view, visible: Some(visible), viewport: None });
        let stage = |name: &'static str, entry, target| StageDesc {
            name,
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![target], depth: None, inputs: Vec::new() },
            select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
            entry,
            view: Some(stage_view.clone()),
            ..StageDesc::default()
        };
        vec![stage("fog table", table, FOG_TABLE_TARGET), stage("screen fog", apply, TargetRef::Hdr)]
    }

    /// The camera cluster's atmosphere palette entry; `None` outside every
    /// cluster or where the cluster names none.
    pub fn palette_entry(&self, cluster: Option<(u8, u16)>) -> Option<u16> {
        let (bsp, cluster) = cluster?;
        let (_, clusters) = self.atmosphere_index.iter().find(|(b, _)| *b == bsp)?;
        clusters.get(usize::from(cluster)).copied().flatten()
    }
}

/// Stage 13: the lights' quad, additive into the light, from `view`.
pub fn lights_stage(quad: u32, view: crate::app::model_preview::next::camera::View) -> crate::app::model_preview::next::stages::StageDesc {
    use crate::app::model_preview::next::stages::{PassFilter, Select, StageDesc, StageKind, StageView, TargetRef, TargetSet};
    let visible = crate::app::model_preview::next::scene::VisibleSet { instances: vec![(quad, 1.0)], objects: Vec::new() };
    StageDesc {
        name: "dynamic lights",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: None, inputs: Vec::new() },
        select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
        entry: LIGHT,
        view: Some(Arc::new(StageView { view, visible: Some(visible), viewport: None })),
        ..StageDesc::default()
    }
}

/// The current throttle's `decorator fade dist scale` (`sub_1408883E0`):
/// element 0 (one view) of the scenario's `performance throttles`, else of
/// `rasterizer_globals.default performance throttles`, else the built-in 1.0
/// (M `0x142492EB0` + 8).
fn decorator_throttle(reader: &TagReader, level: &Level) -> f32 {
    let scale = |path: &str| -> Option<f32> {
        let tag = reader.load(path, "performance_throttles", *b"perf").ok()?;
        let first = elements(tag.root(), "Performance Throttles").into_iter().next()?;
        first.read_real("decorator fade dist scale")
    };
    let scenario = reader.load(&level.scenario.path, "scenario", *b"scnr").ok().and_then(|t| t.root().read_tag_ref_path("performance throttles")).filter(|p| !p.is_empty());
    let globals = || {
        reader.load("globals\\rasterizer_globals", "rasterizer_globals", *b"rasg").ok().and_then(|t| t.root().read_tag_ref_path("default performance throttles")).filter(|p| !p.is_empty())
    };
    match scenario.or_else(globals) {
        Some(path) => scale(&path).unwrap_or(1.0),
        None => 1.0,
    }
}

/// The level's decorator winds (`get_wind_definition` M `0x1416B3960`): each
/// scenario BSP entry's `wind` (+88), the globals' `default wind settings`,
/// and their gust bitmaps (else `rasterizer_globals` default bitmap 10, as
/// `setup_wind_constants` M `0x1416B39D0` binds it).
fn decorator_wind(reader: &TagReader, source: &crate::core::source::TagSource, level: &Level) -> crate::app::model_preview::next::games::halo4::decorators::H4DecoratorWind {
    use crate::app::model_preview::next::games::halo4::decorators::{H4DecoratorWind, H4Wind};
    let read = |path: &str| reader.load(path, "wind", *b"wind").ok().map(|t| Arc::new(H4Wind::read(&t)));
    let mut out = H4DecoratorWind::default();
    if let Ok(scenario) = reader.load(&level.scenario.path, "scenario", *b"scnr") {
        for (k, entry) in elements(scenario.root(), "structure bsps").iter().enumerate() {
            if let Some(path) = entry.read_tag_ref_path("wind").filter(|p| !p.is_empty())
                && let Some(wind) = read(&path)
            {
                out.by_bsp.push((k as u8, wind));
            }
        }
    }
    out.default = reader.load("globals\\globals", "globals", *b"matg").ok().and_then(|g| g.root().read_tag_ref_path("default wind settings")).filter(|p| !p.is_empty()).and_then(|p| read(&p));
    let fallback = reader
        .load("globals\\rasterizer_globals", "rasterizer_globals", *b"rasg")
        .ok()
        .and_then(|g| elements(g.root(), "default bitmaps").get(10).and_then(|e| e.read_tag_ref_path("default bitmaps")))
        .filter(|p| !p.is_empty());
    let sampler = SamplerState { filter: crate::app::model_preview::next::gpu::Filter::Bilinear, ..SamplerState::wrap() };
    let texture = |wind: &H4Wind| {
        wind.gust_bitmap.clone().or_else(|| fallback.clone()).map(|path| BitmapSource { source: source.clone(), path, image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler))
    };
    let mut textures = Vec::new();
    for (bsp, wind) in &out.by_bsp {
        if let Some(t) = texture(wind) {
            textures.push((Some(*bsp), t));
        }
    }
    if let Some(t) = out.default.as_deref().and_then(texture) {
        textures.push((None, t));
    }
    out.textures = textures;
    out
}

/// The root scenario then each merged child, in merge order: the tree the
/// assembly reads its decorators over (`scenario_level_assembly_halo4`'s
/// own `scenario_layers`, which is private).
fn scenario_layers(level: &Level, provider: &mut dyn TagProvider, notes: &mut Vec<String>) -> Vec<blam_tags::TagFile> {
    let mut paths = vec![level.scenario.path.clone()];
    paths.extend(level.scenario.merges.sources.iter().filter(|s| s.group == "scenario").map(|s| s.path.clone()));
    let mut out = Vec::new();
    for path in paths {
        match provider.read_tag("scenario", &path) {
            Ok(tag) => out.push(tag),
            Err(e) => notes.push(format!("decorators: scenario {path}: {e}")),
        }
    }
    out
}

/// The pick kind of the composed sky (B-8's kinds are 3–6, the rig's 10–12,
/// Reach's sky 13).
pub const H4_SKY_PICK_KIND: u8 = 14;

/// Name the instances and meshes a layer added (R-B's `name_layer`).
fn name_layer(out: &mut LevelScene, layer: u16, instances: std::ops::Range<u32>, first_mesh: u32) {
    for i in instances {
        if out.origins.len() == i as usize {
            let pick = out.scene.instances[i as usize].pick;
            out.origins.push(InstanceOrigin::Layer { layer, pick });
        }
    }
    for (local, m) in (first_mesh..out.scene.meshes.len() as u32).enumerate() {
        if out.meshes.len() == m as usize {
            out.meshes.push(super::scene_build::MeshOrigin { bsp: 0, mesh: u16::try_from(local).unwrap_or(u16::MAX), layer: Some(layer) });
        }
    }
}

/// The scenario's `skies[0]` object at the origin, its default variant's
/// regions, lit by `light` (the cleared sample), tagged `SKY` (2-h4 §4: the
/// ordinary object loop, no scale; per view the camera BSP's `default sky`
/// picks among the skies, which a still view takes as the first).
fn add_sky(level: &Level, provider: &mut super::provider::SourceProvider, scene: &mut Scene, meshes: &mut H4ObjectMeshes<'_>, light: u32, notes: &mut Vec<String>) {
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
        scene.instances.push(Instance {
            mesh,
            transform: compose(&crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM, &node),
            lighting: InstanceLighting::Probe(light),
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: DrawableTags::SKY,
            pick: PickId::new(H4_SKY_PICK_KIND, k as u32),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opaque parts take their static entry; blended ones the single-pass
    /// twin of its kind; a missing twin, or vertex colour lighting, the
    /// single probe and the deviation flag (the control: a twin the shader
    /// has is kept).
    #[test]
    fn blended_parts_take_the_single_pass_twin() {
        assert_eq!(lit_technique(Gen3Blend::Opaque, Halo4Entry::StaticPerPixel, &mut |_| true), ("static_per_pixel", false));
        assert_eq!(lit_technique(Gen3Blend::AlphaBlend, Halo4Entry::StaticPerPixelFloatingShadow, &mut |_| true), ("single_pass_per_pixel", false));
        assert_eq!(lit_technique(Gen3Blend::AlphaBlend, Halo4Entry::StaticPerVertex, &mut |_| true), ("single_pass_per_vertex", false));
        assert_eq!(lit_technique(Gen3Blend::Additive, Halo4Entry::VertexColorLighting, &mut |_| true), ("single_pass_single_probe", true));
        assert_eq!(lit_technique(Gen3Blend::AlphaBlend, Halo4Entry::StaticPerPixel, &mut |t| t != "single_pass_per_pixel"), ("single_pass_single_probe", true));
    }

    /// With the Halo 4 kit: `ca_blood_crash` (a valid `Lbsp`) dresses for the
    /// Halo 4 frame: its BSP lightmapped, materials built on `world` and
    /// `rigid`, per-pixel instances on their own UVs, every mesh and
    /// instance still named. The control, the same level with its lightmaps
    /// taken away, must disagree: no BSP lightmapped, no per-pixel instance,
    /// every part on the `static_probe` deviation.
    #[test]
    fn ca_blood_crash_dresses_for_the_halo4_frame() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_blood_crash/ca_blood_crash.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
        let mut level = level_load(&mut provider, "levels\\multi\\ca_blood_crash\\ca_blood_crash", None, &CreationOptions::default()).expect("ca_blood_crash loads");
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root };
        let dress = |level: &Level| {
            let mut scene = super::super::scene_build::build_level_scene(level);
            let part = dress_halo4(level, &mut scene, &source, None);
            (scene, part)
        };
        let (scene, part) = dress(&level);
        let per_pixel = scene.scene.instances.iter().filter(|i| matches!(i.lighting, InstanceLighting::PerPixel { .. })).count();
        println!("ca_blood_crash: {} bsps, {:?}, {per_pixel} per-pixel instances, timings {:?}", level.bsps.len(), part.stats, part.timings);
        for note in part.notes.iter().take(20) {
            println!("NOTE {note}");
        }
        assert!(part.stats.lightmapped_bsps > 0, "ca_blood_crash's Lbsp is valid");
        assert!(part.stats.built > 0, "no Halo 4 material built");
        assert!(part.stats.materials_failed < part.stats.materials, "every material failed");
        assert!(per_pixel > 0 && part.stats.uv_copies > 0, "no per-pixel instance on its own UVs");
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        assert!(matches!(part.frame.stages.last().map(|s| s.entry), Some(super::super::super::games::halo4::object_frame::COMPOSITE)));
        for bsp in &mut level.bsps {
            bsp.lightmap = None;
        }
        let (unlit_scene, unlit) = dress(&level);
        let unlit_per_pixel = unlit_scene.scene.instances.iter().filter(|i| matches!(i.lighting, InstanceLighting::PerPixel { .. })).count();
        println!("ca_blood_crash without lightmaps: {:?}, {unlit_per_pixel} per-pixel", unlit.stats);
        assert_eq!((unlit.stats.lightmapped_bsps, unlit_per_pixel, unlit.stats.uv_copies), (0, 0, 0));
        assert!(unlit.stats.deviations > part.stats.deviations, "without a lightmap every part takes the deviation");
    }

    /// With the Halo 4 kit: `ca_gore_valley` with H4-A's assembly places its
    /// objects and sky through Halo 4's materials, each object lit by its
    /// root's sample. The control: the same objects with no H4-A lights all
    /// take the default light, where with them some do not.
    #[test]
    fn gore_valley_places_lit_objects_and_its_sky() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&mut provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let assembly = halo4_level_assembly(&level, &mut provider);
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root };
        let mut scene = super::super::scene_build::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly));
        println!("ca_gore_valley: {:?}, timings {:?}", part.stats, part.timings);
        for note in part.notes.iter().take(30) {
            println!("NOTE {note}");
        }
        assert!(part.stats.objects > 0, "no object placed");
        assert!(part.stats.object_materials > 0, "no object material built");
        assert!(part.stats.sky > 0, "the sky did not place");
        assert!(scene.scene.instances.iter().any(|i| i.tags.intersects(DrawableTags::SKY) && matches!(i.lighting, InstanceLighting::Probe(_))));
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs { lighting: &[], cubemaps: &[] }, &mut provider);
        let lit = level_object_lights(&objects, &assembly.object_lights);
        let unlit = level_object_lights(&objects, &[]);
        let differing = lit.iter().filter(|l| **l != H4PassLight::DEFAULT).count();
        println!("ca_gore_valley: {} of {} objects lit by a sample; H4-A sampled {}", differing, lit.len(), part.stats.lit_objects);
        assert!(differing > 0, "every object took the default light: H4-A's samples did not reach the objects");
        assert!(unlit.iter().all(|l| *l == H4PassLight::DEFAULT), "the control: no samples, every object default");
    }

    /// With the Halo 4 kit: `ca_gore_valley`'s decorators dress as stage 5
    /// draws (one per block, tagged `DECORATOR`) with the stage before the
    /// albedo and explicit 144 after static lighting. The control: the same
    /// level with H4-A's decorators emptied gets neither stage and no block.
    #[test]
    fn gore_valley_dresses_its_decorators() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let mut provider = super::super::provider::SourceProvider::loose(&tags, GameId::Halo4, &definitions_root);
        let level = level_load(&mut provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let mut assembly = halo4_level_assembly(&level, &mut provider);
        let placed: usize = assembly.decorators.bsps.iter().map(|b| b.placed).sum();
        let source = LevelSource { tags_root: tags, game: GameId::Halo4, definitions_root };
        let mut scene = super::super::scene_build::build_level_scene(&level);
        let part = dress_halo4(&level, &mut scene, &source, Some(&assembly));
        println!("ca_gore_valley decorators: {placed} placed by H4-A; {:?}", part.stats);
        for note in part.notes.iter().filter(|n| n.contains("decorator") || n.contains("144")).take(20) {
            println!("NOTE {note}");
        }
        assert!(placed > 0, "H4-A placed no decorator in ca_gore_valley");
        assert!(part.stats.decorator_blocks > 0, "no decorator block dressed");
        assert!(part.stats.single_pass_composite, "explicit 144 did not build");
        // One instance per block and LOD model, one pick per block.
        let picks: std::collections::BTreeSet<u32> = scene.scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::DECORATOR)).map(|i| i.pick.0).collect();
        assert_eq!(picks.len(), part.stats.decorator_blocks);
        let names: Vec<&str> = part.frame.stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no {name} stage in {names:?}"));
        assert!(at("clear") < at("decorators") && at("decorators") < at("albedo"));
        assert!(at("clear") < at("stipple") && at("stipple") < at("decorators"), "the stipple pattern before the decorators");
        assert!(at("static lighting") < at("single-pass composite") && at("single-pass composite") < at("transparents"));
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        for b in &mut assembly.decorators.bsps {
            b.clusters.iter_mut().for_each(Vec::clear);
            b.placed = 0;
        }
        let mut bare = super::super::scene_build::build_level_scene(&level);
        let control = dress_halo4(&level, &mut bare, &source, Some(&assembly));
        assert_eq!(control.stats.decorator_blocks, 0);
        assert!(!control.frame.stages.iter().any(|s| s.name == "decorators" || s.name == "single-pass composite"), "the control has no decorator stage");
    }

    /// One frame of `loaded` from `camera`: `edit` changes the frame,
    /// `keep` filters the visible instances. Redrawn until the pipelines
    /// settle.
    fn level_shot(
        loaded: &super::super::load::LoadedLevel,
        camera: crate::app::model_preview::next::camera::FreeCamera,
        edit: &dyn Fn(&mut FrameDesc, &crate::app::model_preview::next::camera::View),
        keep: &dyn Fn(u32) -> bool,
        caches: &mut crate::app::model_preview::next::cache::ResourceCaches,
        size: [u32; 2],
    ) -> Vec<u8> {
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::harness::{device, shot::shoot_into};
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, visible_level};
        use crate::app::model_preview::next::stages::run_frame;
        let gpu = device::gpu().expect("a windowless adapter");
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let mut visible = visible_level(&loaded.level, &loaded.scene, &camera, size, true, &mut walk).visible;
        visible.instances.retain(|(i, _)| keep(*i));
        let view = camera.view(size);
        let mut frame = loaded.scene.frame(DebugColour::Game);
        edit(&mut frame, &view);
        let targets = SceneTargets::new(gpu, size);
        let mut last = Vec::new();
        for _ in 0..12 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &loaded.scene.scene, &visible, caches, &view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            if !shot.stats.errors.is_empty() {
                println!("  errors {:?}", shot.stats.errors.iter().take(4).collect::<Vec<_>>());
            }
            last = shot.ldr;
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last
    }

    fn load_halo4(scenario: &str, test: &str) -> Option<Arc<super::super::load::LoadedLevel>> {
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return None;
        }
        device::gpu_for(test)?;
        let request = LevelRequest {
            tags_root: tags,
            game: GameId::Halo4,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).expect("the level loads"))
    }

    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| x != y).count()
    }

    /// With the Halo 4 kit and a GPU: from cameras framing `ca_gore_valley`'s
    /// decorator blocks, the decorators change the picture (stages 5 and 12
    /// against neither). The control: stage 5 with nothing visible and stage
    /// 12 kept must equal neither (stage 12 composites only what mode 9
    /// stamped).
    #[test]
    fn gore_valley_decorators_change_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use crate::app::model_preview::next::scene::VisibleSet;
        use crate::app::model_preview::next::stages::StageView;
        let Some(loaded) = load_halo4("levels\\multi\\ca_gore_valley\\ca_gore_valley", "gore_valley_decorators_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_gore_valley: {:?}", halo4.stats);
        let scene = &loaded.scene.scene;
        let blocks: Vec<[f32; 3]> = scene
            .instances
            .iter()
            .filter(|i| i.tags.intersects(DrawableTags::DECORATOR))
            .map(|i| {
                let b = scene.meshes[i.mesh.0 as usize].desc.bounds;
                std::array::from_fn(|k| (b.min[k] + b.max[k]) / 2.0)
            })
            .collect();
        assert!(!blocks.is_empty(), "no decorator block in the scene");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let all = |_: u32| true;
        let neither = |frame: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| frame.stages.retain(|s| s.name != "decorators" && s.name != "single-pass composite");
        let empty = |frame: &mut FrameDesc, view: &crate::app::model_preview::next::camera::View| {
            for stage in frame.stages.iter_mut().filter(|s| s.name == "decorators") {
                stage.view = Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet::default()), viewport: None }));
            }
        };
        let mut best = 0;
        let step = (blocks.len() / 6).max(1);
        for place in blocks.iter().step_by(step).take(6) {
            // 1280×720: the game's fov scale divides its 1920×1080 by the
            // window in whole numbers, so a small window shortens every LOD.
            const SIZE: [u32; 2] = [1280, 720];
            let camera = FreeCamera { position: engine_point([place[0] - 3.0, place[1], place[2] + 1.0]), yaw: 0.0, pitch: -0.32, fov_y: 1.2, speed: 1.0 };
            let with = level_shot(&loaded, camera, &|_, _| {}, &all, &mut caches, SIZE);
            let without = level_shot(&loaded, camera, &neither, &all, &mut caches, SIZE);
            let control = level_shot(&loaded, camera, &empty, &all, &mut caches, SIZE);
            let (changed, agreed) = (differing(&with, &without), differing(&control, &without));
            println!("  at {place:?}: decorators change {changed} px; the empty control {agreed} px");
            assert!(agreed <= 4, "stage 12 drew where stage 5 stamped nothing ({agreed} px)");
            best = best.max(changed);
        }
        assert!(best >= 200, "no camera saw the decorators change the picture (best {best} px)");
    }

    /// With the Halo 4 kit and a GPU: `ca_warhouse`'s `structure_meta` light
    /// cones change the picture from a camera framing one (the cone
    /// instance kept against dropped alone). The control: the camera turned
    /// round, that cone behind it, must see no change.
    #[test]
    fn warhouse_light_cones_change_the_picture() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::games::halo4::light_cones::LIGHT_CONE_PICK_KIND;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::level::debug_frame::engine_point;
        use crate::app::model_preview::next::scene::instance::Picked;
        let Some(loaded) = load_halo4("levels\\multi\\ca_warhouse\\ca_warhouse", "warhouse_light_cones_change_the_picture") else { return };
        let gpu = device::gpu().expect("a windowless adapter");
        let halo4 = loaded.scene.halo4.as_ref().expect("a Halo 4 level has its game frame");
        println!("ca_warhouse: {:?}", halo4.stats);
        for note in halo4.notes.iter().filter(|n| n.contains("light cone")).take(10) {
            println!("NOTE {note}");
        }
        let scene = &loaded.scene.scene;
        let is_cone = |i: u32| matches!(scene.instances[i as usize].pick.decode(), Picked::Other(kind, _) if kind == LIGHT_CONE_PICK_KIND);
        let cones: Vec<(u32, [f32; 3])> = (0..scene.instances.len() as u32)
            .filter(|i| is_cone(*i))
            .map(|i| {
                let b = scene.meshes[scene.instances[i as usize].mesh.0 as usize].desc.bounds;
                (i, std::array::from_fn(|k| (b.min[k] + b.max[k]) / 2.0))
            })
            .collect();
        assert!(halo4.stats.light_cones > 0 && !cones.is_empty(), "no light cone placed in ca_warhouse");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let none = |_: &mut FrameDesc, _: &crate::app::model_preview::next::camera::View| {};
        let all = |_: u32| true;
        let mut best = 0;
        let step = (cones.len() / 6).max(1);
        // Each framed cone against the frame without it alone (others may
        // stand anywhere, the turned camera's view included).
        for (target, place) in cones.iter().step_by(step).take(6) {
            let no_cones = |i: u32| i != *target;
            for (offset, yaw) in [([-5.0, 0.0], 0.0f32), ([0.0, -5.0], std::f32::consts::FRAC_PI_2)] {
                let position = engine_point([place[0] + offset[0], place[1] + offset[1], place[2]]);
                let camera = FreeCamera { position, yaw, pitch: 0.0, fov_y: 1.2, speed: 1.0 };
                const SIZE: [u32; 2] = [640, 360];
                let changed = differing(&level_shot(&loaded, camera, &none, &all, &mut caches, SIZE), &level_shot(&loaded, camera, &none, &no_cones, &mut caches, SIZE));
                let behind = FreeCamera { yaw: yaw + std::f32::consts::PI, ..camera };
                let control = differing(&level_shot(&loaded, behind, &none, &all, &mut caches, SIZE), &level_shot(&loaded, behind, &none, &no_cones, &mut caches, SIZE));
                println!("  cone {target} at {place:?} from {offset:?}: changes {changed} px; turned round {control} px");
                assert!(control <= 4, "a cone behind the camera changed the picture ({control} px)");
                best = best.max(changed);
            }
        }
        assert!(best >= 100, "no camera saw a light cone change the picture (best {best} px)");
    }

    /// The camera cluster picks its BSP's palette entry; outside every
    /// cluster, past the clusters, or in another BSP, none (the control).
    #[test]
    fn the_camera_cluster_picks_the_fog_palette_entry() {
        let fog = H4FogLayer {
            atmosphere: Default::default(),
            sun: None,
            atmosphere_index: vec![(0, vec![None, Some(3)]), (2, vec![Some(1)])],
            quad: 0,
            passes: Vec::new(),
        };
        assert_eq!(fog.palette_entry(Some((0, 1))), Some(3));
        assert_eq!(fog.palette_entry(Some((2, 0))), Some(1));
        assert_eq!(fog.palette_entry(Some((0, 0))), None);
        assert_eq!(fog.palette_entry(Some((0, 9))), None);
        assert_eq!(fog.palette_entry(Some((1, 0))), None);
        assert_eq!(fog.palette_entry(None), None);
    }

    /// The per-pixel entries and their single-pass twin read the lightmap's
    /// UVs; per-vertex and probe entries do not.
    #[test]
    fn only_per_pixel_techniques_read_lightmap_uvs() {
        assert!(reads_lightmap_uvs("static_per_pixel_floating_shadow_simple"));
        assert!(reads_lightmap_uvs("single_pass_per_pixel"));
        assert!(!reads_lightmap_uvs("static_per_vertex"));
        assert!(!reads_lightmap_uvs("static_probe"));
    }
}
