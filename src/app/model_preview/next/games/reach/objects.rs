//! A Reach level's placed objects on the wgpu renderer: B-7's placement
//! (`halo3::objects::halo3_level_objects`, which reads the object and model
//! definitions by field name, as Reach's carry them) meshed and shaded with
//! Reach's own materials ([`ReachMaterial`]), each object lit by R-E's
//! sample of its ultimate parent (`reach_object_lighting`, MCC
//! `object_update_cached_render_lighting`).
//!
//! [`ReachObjectMeshes`] is B-5's `Halo3ObjectMeshes` for Reach: a render
//! model loaded as the object preview loads it (the GL preview's material
//! resolve), the parts its region mask draws made one skinned mesh in
//! object space. A model with more nodes than `Nodes` holds is split by
//! part, each part skinned through its own node map
//! (`object_frame::split_by_node_maps`), as the game skins a mesh.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use blam_sim::render::render_objects_static_lighting_reach::ReachObjectLight;
use blam_sim::scenario::scenario_level_assembly_reach::ReachLevelAssembly;
use blam_sim::scenario::scenario_lightmap_reach::{VmfTerms, construct_analytical_light_from_dualvmf};
use blam_tags::render_method::RenderMethod;

use super::materials::{NodeMaps, ReachMaterial, reach_skinned_layout};
use super::object_frame::{reach_skinned_vertices, split_by_node_maps};
use super::shaders::ReachShaders;
use crate::app::model_preview::data::{ModelPreviewLayer, RenderModelPreview, RenderModelPreviewMaterial};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::games::halo3::objects::{Halo3LevelObjects, Halo3ObjectModel};
use crate::app::model_preview::next::scene::bounds::Aabb;
use crate::app::model_preview::next::scene::{MaterialEntry, MaterialId, MeshDesc, MeshEntry, MeshId, MeshPart, PartKind, RegionMask, Scene, SortPoint};
use crate::app::model_preview::reach::lighting::ReachObjectLighting;
use crate::core::source::TagSource;

/// Reach's `Nodes` slots when no pass reads them (`float4 Nodes[70][3]`).
const DEFAULT_NODE_SLOTS: usize = 70;

/// The light a Reach pass reads from R-E's terms and analytical light: the
/// analytical light blended toward the vMF lobes
/// (`construct_analytical_light_from_dualvmf`, M `0x140828CD0`), its share
/// written in the second lobe's w (`terms[11]`) and the vMF's own mask full,
/// as the GL preview's `reach_object_lighting` hands them to the pass. A
/// light that names no analytical light blends toward black (the share is
/// then 0 unless the vMF is dark).
pub(in crate::app::model_preview) fn reach_pass_light(terms: &VmfTerms, analytical: Option<([f32; 3], [f32; 3])>) -> ReachObjectLighting {
    let (direction, colour) = analytical.unwrap_or(([0.0, 0.0, 1.0], [0.0; 3]));
    let (share, direction, intensity) = construct_analytical_light_from_dualvmf(terms, direction, colour);
    let mut dual_vmf = *terms;
    dual_vmf[0][3] = 1.0;
    dual_vmf[2][3] = share;
    ReachObjectLighting { dual_vmf, direction, intensity }
}

/// `light`'s pass light, its analytical light resolved through the
/// assembly (`analytical_light`: the sky's sun or an `stli` uber light).
pub(in crate::app::model_preview) fn object_pass_light(assembly: &ReachLevelAssembly, light: &ReachObjectLight) -> ReachObjectLighting {
    let analytical = assembly.analytical_light(light.analytical_light_index).map(|a| (a.vector, a.colour));
    reach_pass_light(&light.terms, analytical)
}

/// Per placed object (by [`Halo3LevelObjects::objects`] index, which is each
/// object's `light`), the light of its ultimate parent's creation
/// (`assembly.object_lights` by `Level::objects` index); the default sample
/// where R-E has none.
pub(in crate::app::model_preview) fn level_object_lights(objects: &Halo3LevelObjects, assembly: &ReachLevelAssembly) -> Vec<ReachObjectLighting> {
    let fallback = crate::app::model_preview::reach::lighting::reach_object_lighting(0.0);
    objects
        .objects
        .iter()
        .map(|object| {
            let root = objects.objects.get(object.root as usize).map_or(object.created, |root| root.created);
            assembly.object_lights.get(root as usize).map_or(fallback, |light| object_pass_light(assembly, light))
        })
        .collect()
}

/// A render model as the object preview loads it.
struct LoadedModel {
    preview: Arc<RenderModelPreview>,
}

/// One built material: its scene id, whether its parts blend, the material.
type Built = (MaterialId, bool, Arc<ReachMaterial>);

/// Reach's `ObjectMeshes` (see the module doc). Call [`Self::finish`] after
/// the last build: it hands every material the node maps and lights.
pub struct ReachObjectMeshes<'a> {
    source: &'a TagSource,
    shaders: &'a mut ReachShaders,
    depth: DepthConvention,
    names: Option<Rc<crate::core::format::TagNameIndex>>,
    models: HashMap<String, Option<Rc<LoadedModel>>>,
    materials: HashMap<String, Option<Built>>,
    /// Each split mesh part's node map, by (scene mesh, part).
    maps: NodeMaps,
    pub notes: Vec<String>,
    resolve_reader: TagReader,
    resolve_caches: crate::app::model_preview::materials::ResolveCaches,
}

impl<'a> ReachObjectMeshes<'a> {
    pub fn new(source: &'a TagSource, shaders: &'a mut ReachShaders, depth: DepthConvention) -> Self {
        Self {
            source,
            shaders,
            depth,
            names: None,
            models: HashMap::new(),
            materials: HashMap::new(),
            maps: NodeMaps::new(),
            notes: Vec::new(),
            resolve_reader: TagReader::with_game_shaders(source, true),
            resolve_caches: crate::app::model_preview::materials::resolve_caches(source),
        }
    }

    /// `model` under `regions` into `scene`: its mesh and any material not
    /// yet built, with its node frame (identity: object space).
    pub fn build(&mut self, scene: &mut Scene, model: &Halo3ObjectModel, regions: &RegionMask) -> Vec<(MeshId, [f32; 12])> {
        match self.try_build(scene, model, regions) {
            Ok(meshes) => meshes,
            Err(why) => {
                self.notes.push(format!("{}: {why}", model.render_model));
                Vec::new()
            }
        }
    }

    /// Every material built takes the split meshes' node maps, `lights`
    /// (by `InstanceLighting::Probe` index) and the level's `cubemaps`.
    pub(in crate::app::model_preview) fn finish(&self, lights: &Arc<[ReachObjectLighting]>, cubemaps: Option<&Arc<super::materials::ReachCubemapTable>>) {
        let maps = Arc::new(self.maps.clone());
        for (_, _, material) in self.materials.values().flatten() {
            material.set_node_maps(Some(Arc::clone(&maps)));
            material.set_lights(Arc::clone(lights));
            material.set_cubemaps(cubemaps.cloned());
        }
    }

    /// Every material built so far, with its scene id.
    pub fn material_ids(&self) -> Vec<(MaterialId, Arc<ReachMaterial>)> {
        self.materials.values().flatten().map(|(id, _, material)| (*id, Arc::clone(material))).collect()
    }

    /// Every material built so far.
    pub fn materials(&self) -> Vec<Arc<ReachMaterial>> {
        self.materials.values().flatten().map(|(_, _, material)| Arc::clone(material)).collect()
    }

    fn model(&mut self, path: &str) -> Result<Rc<LoadedModel>, String> {
        if let Some(known) = self.models.get(path) {
            return known.clone().ok_or_else(|| "did not load (noted at its first build)".to_owned());
        }
        let loaded = self.load_model(path);
        self.models.insert(path.to_owned(), loaded.as_ref().ok().cloned());
        loaded
    }

    fn load_model(&mut self, path: &str) -> Result<Rc<LoadedModel>, String> {
        use crate::core::format::TagNameIndexExt as _;
        let root = self.source.loose_root().ok_or("only a loose kit's objects are read")?;
        if self.names.is_none() {
            let definitions = self.source.definitions_root().ok_or("the source names no definitions")?;
            let names = crate::core::format::TagNameIndex::load_game(definitions, crate::core::game::GameId::HaloReach).map_err(|error| error.to_string())?;
            self.names = Some(Rc::new(names));
        }
        let names = self.names.clone().expect("loaded above");
        let tag = crate::app::export::load_referenced_tag_from_source(self.source, path, "render_model", *b"mode").map_err(|error| error.to_string())?;
        let key = format!("{path}.render_model");
        let entry = crate::core::source::TagEntry {
            display_path: key.clone(),
            group_tag: u32::from_be_bytes(*b"mode"),
            group_name: Some(crate::core::source::intern_group_name("render_model")),
            location: crate::core::source::TagEntryLocation::LooseFile(root.join(key.replace('\\', "/"))),
            key,
        };
        let settings = crate::app::model_preview::load::PreviewLoadSettings { game_shaders: true, ..Default::default() };
        let data = crate::app::model_preview::load::load_model_preview(&tag, &entry, &names, Some(self.source), &settings)?;
        Ok(Rc::new(LoadedModel { preview: data.preview }))
    }

    fn build_materials(&mut self, scene: &mut Scene, preview: &RenderModelPreview, wanted: &[usize]) {
        let mut fresh: Vec<usize> = Vec::new();
        for &index in wanted {
            let Some(material) = preview.materials.get(index) else { continue };
            let path = &material.shader_path;
            if !self.materials.contains_key(path) && !fresh.iter().any(|&known| preview.materials[known].shader_path == *path) {
                fresh.push(index);
            }
        }
        if fresh.is_empty() {
            return;
        }
        let subset: Vec<RenderModelPreviewMaterial> = fresh.iter().map(|&index| preview.materials[index].clone()).collect();
        let textures = crate::app::model_preview::materials::resolve_model_textures_with(&self.resolve_reader, &mut self.resolve_caches, &subset);
        let reader = TagReader::new(self.source);
        for (material, resolved) in subset.iter().zip(&textures) {
            let (shaders, depth) = (&mut *self.shaders, self.depth);
            let made = resolved
                .gen3
                .clone()
                .ok_or_else(|| "no gen3 shader".to_owned())
                .and_then(|gen3| {
                    read_method(&reader, material).and_then(|method| {
                        let dynamic = super::materials::reach_dynamic_cubemaps(&reader, &method);
                        ReachMaterial::new(shaders, &method, gen3, depth, false).map(|made| made.with_dynamic_cubemaps(dynamic))
                    })
                });
            let built = match made {
                Ok(made) => {
                    let made = Arc::new(made);
                    let blended = made.blended();
                    scene.materials.push(MaterialEntry { passes: made.clone() });
                    Some((MaterialId(scene.materials.len() as u32 - 1), blended, made))
                }
                Err(why) => {
                    self.notes.push(format!("{}: {why}", material.shader_path));
                    None
                }
            };
            self.materials.insert(material.shader_path.clone(), built);
        }
    }

    fn try_build(&mut self, scene: &mut Scene, model: &Halo3ObjectModel, regions: &RegionMask) -> Result<Vec<(MeshId, [f32; 12])>, String> {
        let loaded = self.model(&model.render_model)?;
        let preview = &*loaded.preview;
        // A region at its chosen permutation (the first where the mask says
        // nothing of it), none where it says none (B-5's rule).
        let drawn = |region: &str, permutation: &str| {
            let Some(at) = model.regions.iter().position(|(name, _)| name.eq_ignore_ascii_case(region)) else {
                return false;
            };
            let chosen = match regions.permutations.get(at) {
                Some(Some(index)) => usize::from(*index),
                Some(None) => return false,
                None => 0,
            };
            model.regions[at].1.get(chosen).is_some_and(|name| name.eq_ignore_ascii_case(permutation))
        };
        let batches: Vec<_> = preview
            .batches
            .iter()
            .filter(|batch| matches!(batch.layer, ModelPreviewLayer::Render) && drawn(&batch.region_name, &batch.permutation_name))
            .collect();
        let wanted: Vec<usize> = batches.iter().map(|batch| usize::from(batch.material_index)).collect();
        self.build_materials(scene, preview, &wanted);
        let mut parts = Vec::new();
        let mut slots = DEFAULT_NODE_SLOTS;
        for batch in batches {
            let Some(material) = preview.materials.get(usize::from(batch.material_index)) else { continue };
            let Some(Some((id, blended, made))) = self.materials.get(&material.shader_path) else { continue };
            if let Some(read) = made.node_slots() {
                slots = slots.min(read);
            }
            parts.push(MeshPart {
                index_start: batch.index_start,
                index_count: batch.index_count,
                material: *id,
                kind: if *blended { PartKind::Transparent } else { PartKind::Opaque },
                sort: batch.sort_position.map(|place| SortPoint { position: place.point }),
            });
        }
        if parts.is_empty() {
            return Ok(Vec::new());
        }
        let spare = slots.saturating_sub(1);
        let mesh = MeshId(scene.meshes.len() as u32);
        let (vertices, indices, parts) = if names_past(preview, spare) {
            let split = split_by_node_maps(&preview.vertices, &preview.indices, parts, spare)?;
            for (part, map) in split.maps.into_iter().enumerate() {
                self.maps.insert((mesh.0, part as u32), map);
            }
            (reach_skinned_vertices(&split.vertices, spare)?, split.indices, split.parts)
        } else {
            (reach_skinned_vertices(&preview.vertices, spare)?, preview.indices.clone(), parts)
        };
        scene.meshes.push(MeshEntry {
            desc: MeshDesc {
                layout: reach_skinned_layout(),
                vertices: Arc::from(vertices),
                indices: Arc::from(indices),
                parts,
                streams: Vec::new(),
                bounds: Aabb { min: preview.bounds_min, max: preview.bounds_max },
            },
        });
        Ok(vec![(mesh, IDENTITY_FRAME)])
    }
}

/// A placement's node frame when its meshes are object space.
const IDENTITY_FRAME: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

/// Whether any vertex weights a node at or past `spare`.
fn names_past(preview: &RenderModelPreview, spare: usize) -> bool {
    preview.vertices.iter().any(|vertex| vertex.node_indices.iter().zip(vertex.node_weights).any(|(index, weight)| weight > 0.0 && index.max(0.0) as usize >= spare))
}

/// `material`'s render method as the GL preview translates it.
fn read_method(reader: &TagReader, material: &RenderModelPreviewMaterial) -> Result<RenderMethod, String> {
    let extension = blam_tags::paths::group_tag_to_extension(material.shader_group).ok_or_else(|| format!("no extension for group {:08x}", material.shader_group))?;
    super::materials::reach_read_method(reader, &material.shader_path, extension, material.shader_group)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pass light keeps the terms' lobes, fills the mask, and writes the
    /// analytical share in the second lobe's w; a bright sun takes a larger
    /// share than none (the control: with no analytical light the share is
    /// 0 and the light is the vMF's own mean).
    #[test]
    fn the_pass_light_blends_the_sun_toward_the_lobes() {
        let terms: VmfTerms = [[0.0, 0.0, 1.0, 0.5], [0.2, 0.2, 0.2, 1.0], [0.0, 1.0, 0.0, 0.0], [0.1, 0.1, 0.1, 0.0]];
        let sun = reach_pass_light(&terms, Some(([1.0, 0.0, 0.0], [4.0, 4.0, 4.0])));
        assert_eq!(sun.dual_vmf[1], terms[1]);
        assert_eq!(sun.dual_vmf[0][3], 1.0);
        assert!(sun.dual_vmf[2][3] > 0.0 && sun.dual_vmf[2][3] <= 0.5, "the share, at most the mask");
        let none = reach_pass_light(&terms, None);
        assert_eq!(none.dual_vmf[2][3], 0.0);
        assert!(sun.direction[0] > none.direction[0], "the sun pulls the light toward +x");
    }
}
