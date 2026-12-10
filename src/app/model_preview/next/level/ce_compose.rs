//! A Halo CE level composed for the level view, on the load's worker, from
//! the level and CE-E's assembly (`halo1_level_assembly`), as
//! `halo3_compose` composes Halo 3's. Owned by LV-C.
//!
//! The scene, in `render_window`'s order (MCC `0x827110`, 1-ce §1.2;
//! `games::halo_ce::structure::ce_level_frame`):
//!
//! - the sky the camera's cluster sees (pass 1), drawn by the view's own
//!   stage at the camera, scaled 1/1024, depth test off
//!   (`games::halo_ce::level_objects`);
//! - placed objects (pass 3), each model meshed once, lit by the engine's
//!   `render_lighting` for the object, their transparent parts in the
//!   shared sort;
//! - the structure: lightmaps (5), the diffuse multiply (10), the
//!   submitted transparents (14) and the fog pass (15), its transparent
//!   materials sorted from their stored `centroid`s and in their shader's
//!   slot (`draw before water`, water, the rest: 18, 21);
//! - the runtime decals by layer (9, 11, 19; `games::halo_ce::decals`);
//! - cleared to the view's atmospheric fog colour, which the level view's
//!   camera sets each frame ([`CePart::update`]), as it sets the fog every
//!   fogged pass reads.
//!
//! The colour-correction blit (`_rasterizer_windows_end` MCC `0x83F9B0`,
//! 1-ce §7) is the identity unless `scenario.flags` sets `color correction`,
//! which no kit scenario does: it is left out, and a level that sets it is
//! noted. Not composed yet: reflections and mirrors (13, 1-ce §9.2), the
//! fog screen (22), detail objects (20), weather (17), lens flares (23),
//! dynamic lights and shadows (7, 8, 12), transparents' fog fade `F`.

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::scenario::scenario_level_assembly_halo1::Halo1LevelAssembly;
use blam_sim::scenario::scenario_zone_state::Level;

use super::provider::SourceProvider;
use super::scene_build::{InstanceOrigin, LevelScene, MeshOrigin, Timings, build_level_scene};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::games::halo3::level_frame::LevelSource;
use crate::app::model_preview::next::games::halo_ce::decals::{PlacedDecals, ce_place_decals};
use crate::app::model_preview::next::games::halo_ce::level_objects::{CeLevelObjects, CeObjectBuilder, ce_place_level_objects};
use crate::app::model_preview::next::games::halo_ce::level_view::CeLevelView;
use crate::app::model_preview::next::games::halo_ce::structure::{CeLevelPart, CeStructureBuilder, ce_bsp_structure, ce_level_frame, ce_sky_stage};
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::games::halo3::materials::skinned_layout;
use crate::app::model_preview::next::games::halo_ce::materials::{DECAL, OPAQUE, TRANSPARENT};
use crate::app::model_preview::next::games::halo_ce::structure::{DIFFUSE, IMMEDIATE, LIGHTMAP, TRANSPARENT_WATER, structure_layout};
use crate::app::model_preview::next::gpu::{ShaderId, VertexLayoutId};
use crate::app::model_preview::next::level::debug_frame::material_colour;
use crate::app::model_preview::next::scene::material::{DrawContext, MaterialTexture, SortLayer, StorageData};
use crate::app::model_preview::next::scene::{EntryName, MaterialPasses, PassRef, PickId, VertexKind};
use crate::app::model_preview::next::stages::FrameDesc;
use crate::app::model_preview::next::stages::plain::PlainMaterial;

/// The pick kind of a decal batch's instances.
pub const DECAL_PICK_KIND: u8 = 8;

/// Layer names, by `InstanceOrigin::Layer::layer`.
pub const CE_LAYERS: [&str; 2] = ["objects and skies", "decals"];

/// What the Halo CE frame adds to a level's scene.
pub struct CePart {
    /// The per-view state every fogged material and the frame read.
    pub view: Arc<CeLevelView>,
    /// Built environments (each with lightmap, diffuse and fog passes).
    pub environments: usize,
    /// Transparent structure pass materials.
    pub transparent_passes: usize,
    /// Structure instances (`0..structure_instances` of the scene).
    pub structure_instances: u32,
    pub objects: CeLevelObjects,
    pub decals: PlacedDecals,
    /// What was left out, and why.
    pub notes: Vec<String>,
    /// Wall time per step.
    pub timings: Vec<(&'static str, std::time::Duration)>,
}

impl CePart {
    /// The level frame of the last view: cleared to its atmospheric fog
    /// colour, with the sky stage when the camera's cluster sees a sky that
    /// built.
    pub fn frame(&self) -> FrameDesc {
        let mut frame = ce_level_frame(self.view.clear_color());
        if let Some(values) = self.view.values()
            && let Some(sky) = self.view.visible_sky()
            && let Some((_, instances)) = self.objects.skies.iter().find(|(index, _)| *index == sky)
        {
            frame.stages.insert(1, ce_sky_stage(values.view, instances));
        }
        frame
    }

    /// The camera of this frame (the level view calls it each frame).
    pub fn update(&self, level: &Level, view: &View) {
        self.view.update(level, view);
    }
}

/// The game entries a CE level's materials answer, in the order a
/// material's vertex layout is looked up by.
const GAME_ENTRIES: [EntryName; 7] = [LIGHTMAP, DIFFUSE, OPAQUE, DECAL, TRANSPARENT, IMMEDIATE, TRANSPARENT_WATER];

/// The layout of the meshes `material` draws, from its first game entry,
/// when that layout feeds the plain stage (position, normal and uv at
/// locations 0, 1 and 2).
fn game_layout(material: &dyn MaterialPasses) -> Option<VertexLayoutId> {
    let layout = GAME_ENTRIES.iter().find_map(|&entry| material.pass(entry, VertexKind::World))?.layout;
    [structure_layout().id(), skinned_layout().id()].contains(&layout).then_some(layout)
}

/// A CE material that also answers the debug colourings' plain entries
/// (as Reach's `StructureMaterial` and Halo 3's level materials do), drawn
/// on its own meshes' vertices.
struct CeDebugEntries {
    inner: Arc<dyn MaterialPasses>,
    plain: PlainMaterial,
    layout: VertexLayoutId,
}

fn is_plain(entry: EntryName) -> bool {
    entry.0.starts_with("plain_")
}

impl MaterialPasses for CeDebugEntries {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        if is_plain(entry) {
            return self.plain.pass(entry, vertex).map(|pass| PassRef { layout: self.layout, ..pass });
        }
        self.inner.pass(entry, vertex)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if is_plain(entry) { self.plain.textures(entry) } else { self.inner.textures(entry) }
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        if is_plain(entry) { self.plain.uniforms(entry) } else { self.inner.uniforms(entry) }
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        is_plain(entry) || self.inner.merges_instances(entry)
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        if is_plain(entry) { None } else { self.inner.draw_block(entry, draw) }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id).or_else(|| self.plain.stage(id))
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if is_plain(entry) { self.plain.textures(entry) } else { self.inner.draw_textures(entry, draw) }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if is_plain(entry) { self.plain.uniforms(entry) } else { self.inner.draw_uniforms(entry, draw) }
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        if is_plain(entry) { Vec::new() } else { self.inner.draw_storage(entry, draw) }
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        if is_plain(entry) { None } else { self.inner.blend_constant(entry) }
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }

    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset()
    }
}

/// `level`'s scene with Halo CE's game frame, from CE-E's `assembly` and
/// the kit at `source` (module doc). Without a kit root (a packed map) the
/// structure cannot translate its shaders: the scene is then empty and
/// says why.
pub fn build_halo1_level_scene(level: &Level, source: &LevelSource, assembly: Halo1LevelAssembly) -> LevelScene {
    let mut timings = Timings::start();
    let assembly = Arc::new(assembly);
    let view = Arc::new(CeLevelView::new(Arc::clone(&assembly)));
    let tag_source = source.tag_source();
    let mut notes: Vec<String> = assembly.warnings.clone();
    let mut part = CeLevelPart::new();
    let mut objects = CeLevelObjects::default();
    let mut decals = PlacedDecals::default();
    let mut structure_instances = 0;
    match CeStructureBuilder::new(&tag_source) {
        None => notes.push("the structure's passes read the kit's shader source, and this source has no kit".to_owned()),
        Some(builder) => {
            let mut builder = builder.with_fog(Arc::clone(&view));
            for bsp in &level.bsps {
                let materials = assembly.bsp(bsp.index).map(|b| b.materials.as_slice());
                ce_bsp_structure(&mut builder, bsp.index, &bsp.structure, &bsp.geometry, bsp.lightmap.as_ref(), materials, &mut part);
            }
            structure_instances = part.scene.instances.len() as u32;
            timings.step("ce structure (lightmap, diffuse, fog, transparents)");
            let mut provider = SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
            let mut object_builder = CeObjectBuilder::new(&tag_source);
            objects = ce_place_level_objects(level, &assembly, &mut object_builder, &mut provider, &mut part.scene);
            timings.step("ce objects and skies");
            decals = ce_place_decals(&mut builder, &assembly.decals.meshes, &mut part.scene, |i| PickId::new(DECAL_PICK_KIND, i));
            timings.step("ce decals");
            notes.append(&mut builder.notes);
        }
    }
    notes.extend(objects.notes.iter().cloned());
    notes.extend(decals.notes.iter().cloned());
    if assembly.color_correction {
        notes.push("scenario flag `color correction (ntsc->srgb)` is set: the colour-correction blit is not composed".to_owned());
    }

    // Where each mesh and instance came from: structure first (cluster
    // meshes), then objects and skies (layer 0), then decals (layer 1).
    let structure_meshes = part.meshes.len();
    let decal_meshes: std::collections::HashSet<u32> =
        decals.instances.clone().filter_map(|i| part.scene.instances.get(i as usize)).map(|instance| instance.mesh.0).collect();
    let mut layer_counts = [0u16; 2];
    let mut meshes: Vec<MeshOrigin> = part.meshes.iter().map(|&(bsp, mesh)| MeshOrigin { bsp, mesh, layer: None }).collect();
    for index in structure_meshes..part.scene.meshes.len() {
        let layer = usize::from(decal_meshes.contains(&(index as u32)));
        meshes.push(MeshOrigin { bsp: 0, mesh: layer_counts[layer], layer: Some(layer as u16) });
        layer_counts[layer] += 1;
    }
    let mut origins = Vec::with_capacity(part.scene.instances.len());
    for (index, instance) in part.scene.instances.iter().enumerate() {
        let index = index as u32;
        origins.push(if index < structure_instances {
            let (bsp, cluster) = part.clusters[index as usize];
            InstanceOrigin::Cluster { bsp, cluster }
        } else if decals.instances.contains(&index) {
            InstanceOrigin::Layer { layer: 1, pick: instance.pick }
        } else {
            InstanceOrigin::Layer { layer: 0, pick: instance.pick }
        });
    }
    let environments = part.structure.len();
    let transparent_passes = part.transparent.len();
    // The debug colourings on the game's own vertices: every material whose
    // mesh feeds the plain stage's locations (structure and object records:
    // position 0, normal 1, base uv 2) answers the plain entries too, with
    // its index's flat colour. Decal batches (no normal) answer none.
    // The sky's materials stay out: placed per view, its mesh at the
    // identity would fill the debug picture.
    let sky_materials: std::collections::HashSet<u32> = objects
        .skies
        .iter()
        .flat_map(|(_, instances)| instances.iter())
        .filter_map(|&i| part.scene.instances.get(i as usize))
        .flat_map(|instance| part.scene.meshes[instance.mesh.0 as usize].desc.parts.iter().map(|p| p.material.0))
        .collect();
    for (index, entry) in part.scene.materials.iter_mut().enumerate() {
        if sky_materials.contains(&(index as u32)) {
            continue;
        }
        if let Some(layout) = game_layout(entry.passes.as_ref()) {
            let plain = PlainMaterial::new(material_colour(index as u32));
            entry.passes = Arc::new(CeDebugEntries { inner: Arc::clone(&entry.passes), plain, layout });
        }
    }
    timings.step("ce scene origins");
    let ce = CePart {
        view,
        environments,
        transparent_passes,
        structure_instances,
        objects,
        decals,
        notes,
        timings: timings.done(),
    };
    // `build_level_scene`'s cluster counts stay; its plain scene is
    // replaced (Halo CE has no instanced geometry, so no buckets).
    let mut out = build_level_scene(level);
    out.scene = part.scene;
    out.meshes = meshes;
    out.origins = origins;
    out.material_base = level.bsps.iter().map(|bsp| (bsp.index, 0)).collect();
    out.bucket_instances = HashMap::new();
    out.ce = Some(ce);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::scene::bounds::{cross, dot, normalize, sub};
    use crate::app::model_preview::next::scene::{DrawableTags, VisibleSet};

    /// The kit's levels the gates load: (scenario, name).
    const LEVELS: [(&str, &str); 5] = [
        ("levels\\a10\\a10", "a10"),
        ("levels\\a30\\a30", "a30"),
        ("levels\\b30\\b30", "b30"),
        ("levels\\b40\\b40", "b40"),
        ("levels\\test\\bloodgulch\\bloodgulch", "bloodgulch"),
    ];

    const SIZE: [u32; 2] = [640, 480];

    /// `scenario` loaded from the CE kit (Sapien's first selection),
    /// assembled and composed; `None` when the kit is missing.
    fn compose(scenario: &str) -> Option<(Level, LevelScene)> {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo1::halo1_level_assembly;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::HaloCe);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HCEEK", &file);
            return None;
        }
        let source = LevelSource { tags_root: tags, game: blam_tags::game::GameId::HaloCe, definitions_root: crate::core::bundled::locate_definitions_root() };
        let mut provider = SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).expect("the level loads");
        let assembly = halo1_level_assembly(&level, &mut provider);
        let scene = build_halo1_level_scene(&level, &source, assembly);
        Some((level, scene))
    }

    /// A camera `back` units from `target` along `from` (a unit direction
    /// toward the camera), looking at it.
    fn camera_at(target: [f32; 3], from: [f32; 3], back: f32) -> crate::app::model_preview::next::camera::FreeCamera {
        let position = [0, 1, 2].map(|k| target[k] + from[k] * back);
        let to = [0, 1, 2].map(|k| target[k] - position[k]);
        let flat = (to[0] * to[0] + to[1] * to[1]).sqrt();
        crate::app::model_preview::next::camera::FreeCamera {
            position: blam_tags::math::RealPoint3d { x: position[0], y: position[1], z: position[2] },
            yaw: to[1].atan2(to[0]),
            pitch: to[2].atan2(flat.max(1e-6)),
            fov_y: 0.0,
            speed: 1.0,
        }
    }

    /// Which way the structure's triangles wind toward their front: +1 when
    /// `(b − a) × (c − a)` points along the stored vertex normal (the
    /// 76-byte structure records, normal at byte 12), −1 when against.
    fn structure_winding(scene: &LevelScene, structure_instances: u32) -> f32 {
        let float = |bytes: &[u8], at: usize| bytes.get(at..at + 4).map_or(0.0, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let mut sum = 0.0f32;
        for instance in scene.scene.instances.iter().take(structure_instances as usize) {
            let desc = &scene.scene.meshes[instance.mesh.0 as usize].desc;
            if desc.layout.stride != crate::app::model_preview::next::games::halo_ce::structure::STRUCTURE_STRIDE {
                continue;
            }
            let stride = desc.layout.stride as usize;
            let read = |vertex: u32, offset: usize| [0, 1, 2].map(|k| float(&desc.vertices, vertex as usize * stride + offset + 4 * k));
            for tri in desc.indices.chunks_exact(3).take(256) {
                let (a, b, c) = (read(tri[0], 0), read(tri[1], 0), read(tri[2], 0));
                sum += dot(cross(sub(b, a), sub(c, a)), read(tri[0], 12));
            }
        }
        if sum >= 0.0 { 1.0 } else { -1.0 }
    }

    /// The scene's instances of `tags` whose cluster is set.
    fn tagged(scene: &LevelScene, tags: DrawableTags) -> Vec<u32> {
        (0..scene.scene.instances.len() as u32)
            .filter(|&i| {
                let instance = &scene.scene.instances[i as usize];
                instance.tags.intersects(tags) && instance.cluster.is_some()
            })
            .collect()
    }

    /// The scene's origins and mesh origins cover it, and the layers name
    /// what they hold; the frame of a part that has seen no view clears to
    /// black and has no sky stage.
    #[test]
    fn the_scene_names_every_instance_and_mesh() {
        let Some((_, scene)) = compose(LEVELS[0].0) else { return };
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        let ce = scene.ce.as_ref().expect("a CE part");
        let structure = scene.origins.iter().filter(|o| matches!(o, InstanceOrigin::Cluster { .. })).count();
        assert_eq!(structure as u32, ce.structure_instances);
        let frame = ce.frame();
        assert_eq!(frame.stages[0].clear.and_then(|c| c.color), Some([0.0, 0.0, 0.0, 1.0]));
        assert!(!frame.stages.iter().any(|s| s.name == "sky"), "no view yet, no sky");
        for (i, instance) in scene.scene.instances.iter().enumerate() {
            if instance.tags.intersects(DrawableTags::OBJECT) {
                assert!(matches!(scene.origins[i], InstanceOrigin::Layer { layer: 0, .. }));
            }
            if instance.tags.intersects(DrawableTags::DECAL) {
                assert!(matches!(scene.origins[i], InstanceOrigin::Layer { layer: 1, .. }));
            }
        }
    }

    /// The gates (CE kit and a GPU), on a10, a30, b30, b40 and bloodgulch:
    /// each level composes structure, objects and decals and draws its
    /// frame with no failed pipeline and no validation error; from a camera
    /// beside an object, the frame without the objects must differ (the
    /// control that would pass were objects not drawn); from above a decal,
    /// the frame without decals must differ on some level; the fog stage
    /// must change pixels on some level; the sky stage must change pixels
    /// on some level whose camera cluster sees a sky. Each level's counts,
    /// notes and timings are printed. `BABOON_APP_SHOTS` saves the frames.
    #[test]
    fn ce_levels_compose_and_draw() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::harness::shot::shoot_into;
        use crate::app::model_preview::next::stages::{FrameStats, run_frame};
        let Some(gpu) = device::gpu_for("ce_levels_compose_and_draw") else { return };
        let mut failures = Vec::new();
        let (mut fog_changed, mut sky_changed, mut decal_changed, mut levels) = (false, false, false, 0);
        for (scenario, name) in LEVELS {
            let Some((level, scene)) = compose(scenario) else { continue };
            levels += 1;
            let ce = scene.ce.as_ref().expect("a CE part");
            let objects = tagged(&scene, DrawableTags::OBJECT);
            let decal_instances = tagged(&scene, DrawableTags::DECAL).len();
            eprintln!(
                "NOTE {name}: {} instances ({} structure), {} environments, {} transparent passes, {} objects placed ({} models, {} materials), {} skies, {} decals in {} batches; {:?}",
                scene.scene.instances.len(),
                ce.structure_instances,
                ce.environments,
                ce.transparent_passes,
                ce.objects.placed,
                ce.objects.models,
                ce.objects.materials.len(),
                ce.objects.skies.len(),
                ce.decals.decals,
                ce.decals.materials.len(),
                ce.timings
            );
            for note in ce.notes.iter().take(12) {
                eprintln!("NOTE {name}:   {note}");
            }
            if ce.structure_instances == 0 || ce.environments == 0 {
                failures.push(format!("{name}: no structure composed"));
                continue;
            }
            if ce.decals.decals > 0 && decal_instances == 0 {
                failures.push(format!("{name}: {} decals placed in no cluster", ce.decals.decals));
            }
            if objects.is_empty() {
                failures.push(format!("{name}: no object placed in a cluster"));
                continue;
            }
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let targets = SceneTargets::new(gpu, SIZE);
            let mut draw = |frame: &FrameDesc, visible: &VisibleSet, view: &View| -> (Vec<u8>, FrameStats) {
                let mut last = None;
                for _ in 0..8 {
                    let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, frame, &scene.scene, visible, &mut caches, view, encoder, &targets));
                    let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                    last = Some((shot.ldr, shot.stats));
                    if settled {
                        break;
                    }
                    caches.pipelines.wait_idle();
                }
                last.expect("a round")
            };
            let differing = |a: &[u8], b: &[u8]| a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(x, y)| x[..3].iter().zip(&y[..3]).any(|(p, q)| p.abs_diff(*q) > 2)).count();
            let check = |stats: &FrameStats, what: &str, failures: &mut Vec<String>| {
                eprintln!(
                    "NOTE {name} {what}: {} draws, {} waiting, {} failed, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
                    stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.errors
                );
                if stats.draws == 0 || stats.pipelines_failed > 0 || !stats.errors.is_empty() || stats.layout_mismatches > 0 {
                    failures.push(format!("{name} {what}: {} draws, {} failed pipelines, {} layout mismatches, {:?}", stats.draws, stats.pipelines_failed, stats.layout_mismatches, stats.errors));
                }
            };

            // Beside the first placed object, a little above.
            let object = &scene.scene.instances[objects[0] as usize];
            let bounds = scene.scene.meshes[object.mesh.0 as usize].desc.bounds.transformed(&object.transform);
            let radius = bounds.radius().max(0.5);
            let camera = camera_at(bounds.center(), [-0.7, -0.5, 0.5], radius * 3.0 + 1.0);
            let view = camera.view(SIZE);
            ce.update(&level, &view);
            let mut state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let visible = super::super::debug_frame::visible_level(&level, &scene, &camera, SIZE, false, &mut state).visible;
            let visible = if visible.instances.is_empty() {
                // Outside every leaf: every instance (the frustum culls nothing here).
                VisibleSet { instances: (0..scene.scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() }
            } else {
                visible
            };
            let frame = ce.frame();
            let stages: Vec<&str> = frame.stages.iter().map(|s| s.name).collect();
            eprintln!("NOTE {name}: camera cluster {:?}, sky {:?}, stages {stages:?}", ce.view.cluster(), ce.view.visible_sky());
            let (full, stats) = draw(&frame, &visible, &view);
            check(&stats, "object view", &mut failures);
            if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
                let dir = std::path::PathBuf::from(dir);
                let _ = std::fs::create_dir_all(&dir);
                if let Some(picture) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], full.clone()) {
                    let _ = picture.save(dir.join(format!("level_ce_{name}.png")));
                }
            }
            let without_objects = VisibleSet {
                instances: visible.instances.iter().copied().filter(|&(i, _)| !scene.scene.instances[i as usize].tags.intersects(DrawableTags::OBJECT)).collect(),
                objects: Vec::new(),
            };
            let (control, _) = draw(&frame, &without_objects, &view);
            let objects_changed = differing(&full, &control);
            eprintln!("NOTE {name}: the objects change {objects_changed} pixels");
            if objects_changed < 50 {
                failures.push(format!("{name}: the frame without objects differs in only {objects_changed} pixels: objects were not drawn"));
            }
            let mut no_fog = frame.clone();
            no_fog.stages.retain(|s| s.name != "fog");
            let (unfogged, _) = draw(&no_fog, &visible, &view);
            let fogged = differing(&full, &unfogged);
            eprintln!("NOTE {name}: the fog pass changes {fogged} pixels");
            fog_changed |= fogged > 100;
            if frame.stages.iter().any(|s| s.name == "sky") {
                let mut no_sky = frame.clone();
                no_sky.stages.retain(|s| s.name != "sky");
                let (skyless, _) = draw(&no_sky, &visible, &view);
                let sky = differing(&full, &skyless);
                eprintln!("NOTE {name}: the sky changes {sky} pixels");
                sky_changed |= sky > 100;
            }

            // In front of the largest decal, along its face's front side:
            // a batch's bounds span its cluster, so aiming at them (as this
            // gate first did) put the camera tens of units off, outside the
            // structure, where every decal is sub-pixel or hidden. The front
            // side is the side the structure's own winding calls front
            // (`structure_winding`, both culled CCW by the game). The objects
            // stay out of both frames so none stands in the way.
            let assembly = &ce.view.assembly;
            let chosen = assembly
                .decals
                .meshes
                .iter()
                .filter(|m| m.indices.len() >= 3 && !m.vertices.is_empty())
                .max_by(|a, b| a.radius.total_cmp(&b.radius));
            if let Some(mesh) = chosen {
                let count = mesh.vertices.len() as f32;
                let center = mesh.vertices.iter().fold([0.0f32; 3], |sum, v| [0, 1, 2].map(|k| sum[k] + v.position[k] / count));
                let corner = |k: usize| mesh.vertices[mesh.indices[k] as usize].position;
                let winding = structure_winding(&scene, ce.structure_instances);
                let face = normalize(cross(sub(corner(1), corner(0)), sub(corner(2), corner(0)))).map(|c| c * winding);
                let toward = assembly.decals.runtime.get(mesh.runtime_decal as usize).map_or(0.0, |rd| -dot(face, rd.direction));
                eprintln!(
                    "NOTE {name}: decal {} (layer {}, blend {}, radius {}), front face · −projection {toward:.3} (positive: wound as the structure is)",
                    mesh.definition.path, mesh.layer, mesh.blend_function, mesh.radius
                );
                let camera = camera_at(center, face, mesh.radius.max(0.1) * 2.5 + 0.3);
                let view = camera.view(SIZE);
                ce.update(&level, &view);
                let frame = ce.frame();
                let keep = |tags: DrawableTags| !tags.intersects(DrawableTags::OBJECT);
                let with_decals = VisibleSet {
                    instances: (0..scene.scene.instances.len() as u32).filter(|&i| keep(scene.scene.instances[i as usize].tags)).map(|i| (i, 1.0)).collect(),
                    objects: Vec::new(),
                };
                let (with, stats) = draw(&frame, &with_decals, &view);
                check(&stats, "decal view", &mut failures);
                let without = VisibleSet {
                    instances: with_decals.instances.iter().copied().filter(|&(i, _)| !scene.scene.instances[i as usize].tags.intersects(DrawableTags::DECAL)).collect(),
                    objects: Vec::new(),
                };
                let (bare, _) = draw(&frame, &without, &view);
                let changed = differing(&with, &bare);
                eprintln!("NOTE {name}: the decals change {changed} pixels");
                decal_changed |= changed > 20;
            } else if !ce.decals.instances.is_empty() {
                failures.push(format!("{name}: decal batches but no decal mesh"));
            }
        }
        if levels == 0 {
            eprintln!("ce_levels_compose_and_draw: kit skipped (no Halo CE kit)");
            return;
        }
        if !fog_changed {
            failures.push("the fog pass changed no level's pixels".to_owned());
        }
        if !sky_changed {
            failures.push("no level drew a sky that changed its pixels".to_owned());
        }
        if !decal_changed {
            failures.push("no level's decals changed its pixels".to_owned());
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
