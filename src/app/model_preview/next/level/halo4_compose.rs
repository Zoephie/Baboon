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
//! Not composed yet (each its own step of the digest's section 9): placed and
//! `structure_meta` objects, the sky (an object), decorators, decals, water,
//! Dynamic `stli` lights and light cones, the atmosphere and its fog table,
//! patchy and volume fog, flares, the per-cluster camera fx. Analytic
//! (`stli`) instance lights draw without their light
//! (`ps_boolean_using_analytic_light` 0); a single probe's SH is left at the
//! cleared probe (its vMF is set).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use blam_sim::scenario::scenario_lightmap_halo4::{Halo4BspEntryLighting, Halo4Entry, halo4_bsp_lighting, uvs_of};
use blam_sim::scenario::scenario_zone_state::Level;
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
use crate::app::model_preview::next::games::halo4::object_frame::{H4Composite, H4CompositeSettings};
use crate::app::model_preview::next::games::halo4::shaders::{H4Shaders, H4Vertex};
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
}

/// A Halo 4 level's game part of its [`LevelScene`].
pub struct Halo4Part {
    /// The level's frame (static: the composite's quad has its own visible
    /// set, and no stage reads the view).
    pub frame: FrameDesc,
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
    let mut out = super::scene_build::build_level_scene(level);
    let part = dress_halo4(level, &mut out, source);
    out.halo4 = Some(part);
    out
}

/// Dress `scene` (built from `level` by `build_level_scene`) for Halo 4's
/// frame, reading tags from `source`.
pub fn dress_halo4(level: &Level, scene: &mut LevelScene, source: &LevelSource) -> Halo4Part {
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
        let lighting = halo4_bsp_lighting(bsp.index, &bsp.structure, bsp.lightmap.as_ref(), &Halo4BspEntryLighting::default());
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
    let frame = h4_level_frame(screen, DEFAULT_LIT_CLEAR, Vec::new());
    step("halo4 frame", &mut timings);
    if stats.deviations > 0 {
        notes.push(format!("{} parts draw static_probe under the default lighting (vertex_color_lighting, or a technique the shader lacks)", stats.deviations));
    }
    notes.push("not composed yet: objects, sky, decorators, decals, water, lights, light cones, fog, flares, camera fx per cluster".to_owned());
    Halo4Part { frame, lighting, stats, notes, timings }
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
            let part = dress_halo4(level, &mut scene, &source);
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
