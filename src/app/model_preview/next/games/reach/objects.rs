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

use blam_sim::geometry::geometry_sampling::{LevelSampling, SamplingOptions, level_sampling_load};
use blam_sim::geometry::geometry_sampling_reach::{ReachSampling, reach_sampling_load};
use blam_sim::render::render_objects_static_lighting_reach::{ReachObjectLight, ReachObjectLightingInputs, reach_object_lighting, reach_object_lighting_inputs_load};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider;
use blam_sim::scenario::scenario_level_assembly_reach::ReachLevelAssembly;
use blam_sim::scenario::scenario_lightmap_reach::{VmfTerms, construct_analytical_light_from_dualvmf};
use blam_tags::render_method::RenderMethod;

use super::materials::{NodeMaps, ReachMaterial, reach_skinned_layout};
use super::object_frame::{reach_skinned_vertices, split_by_node_maps};
use super::shaders::ReachShaders;
use crate::app::model_preview::data::{ModelPreviewLayer, RenderModelPreview, RenderModelPreviewMaterial, RenderModelPreviewVertex};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::games::halo3::objects::{Halo3LevelObjects, Halo3ObjectModel, Halo3SingleObject};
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

/// A level instance's analytical light as the structure path sets it
/// (`c_lighting_interface::set_lightmap_analytical_light_constants`, MCC
/// `0x14087DB80`, called from
/// `update_cluster_instance_stream_and_determine_lighting_attributes` with
/// scale 1): the record's light as it is, its colour times the scale times
/// the view's weather sun scale (view `+0x114`, `1 − Σw(1 − s)/Σw` over the
/// weather settings: 1 with none, the preview's dry view), its direction the
/// light's own; NOT the object rule's blend toward the vMF lobes
/// ([`reach_pass_light`]). Index 0 (`light` `None`) binds the zero intensity
/// the game writes (`(0, 0, 0, 9876)`). The sky light's (0xFFBEEF00) cloud
/// gel terms only place the gel. `base`'s dual vMF is kept: these draws read
/// their lightmap's, not these constants. `weather_sun_scale` is the view's
/// `dim_point_light`; an omni uber light's "direction" is its position
/// (`convert_uber_light_to_analytical_light`).
pub(in crate::app::model_preview) fn level_analytical_light(base: &ReachObjectLighting, light: Option<([f32; 3], [f32; 3])>, weather_sun_scale: f32) -> ReachObjectLighting {
    match light {
        Some((direction, colour)) => ReachObjectLighting { dual_vmf: base.dual_vmf, direction, intensity: colour.map(|c| c * weather_sun_scale) },
        None => ReachObjectLighting { dual_vmf: base.dual_vmf, direction: base.direction, intensity: [0.0; 3] },
    }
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

/// What Reach's object lighting reads, loaded once, so one moved object can
/// be sampled again: the assembly's samplers and inputs
/// (`reach_level_assembly_with` loads and drops them) and the rule it maps
/// over `Level::objects` (`reach_object_lighting`, MCC
/// `object_update_cached_render_lighting`).
pub struct ReachObjectLightingContext {
    mappings: LevelSampling,
    sampling: ReachSampling,
    inputs: ReachObjectLightingInputs,
    /// What did not load.
    pub warnings: Vec<String>,
}

impl ReachObjectLightingContext {
    /// The samplers as the assembly loads them (`reach_sampling_load`, the
    /// surface mappings without albedo) and the inputs of `level`.
    pub fn load(level: &Level, p: &mut dyn TagProvider) -> Self {
        let sampling = reach_sampling_load(p, level);
        let mappings = level_sampling_load(p, level, SamplingOptions { albedo: false });
        let inputs = reach_object_lighting_inputs_load(p, level);
        let mut warnings = sampling.warnings.clone();
        warnings.extend_from_slice(&mappings.warnings);
        warnings.extend_from_slice(&inputs.warnings);
        Self { mappings, sampling, inputs, warnings }
    }

    /// Read the inputs again (they are per placement: after a palette
    /// change or an element added, removed or reordered).
    pub fn reload_inputs(&mut self, level: &Level, p: &mut dyn TagProvider) {
        self.inputs = reach_object_lighting_inputs_load(p, level);
        self.warnings.extend_from_slice(&self.inputs.warnings);
    }

    /// Created object `created`'s sample, as the assembly gives it.
    pub fn sample(&self, level: &Level, created: u32) -> Option<ReachObjectLight> {
        let object = level.objects.get(created as usize)?;
        Some(reach_object_lighting(level, &self.mappings, &self.sampling, &self.inputs, object))
    }
}

/// [`level_object_lights`] for a single-object build: per family object
/// (its index), the pass light of its ultimate parent's creation, an entry
/// of `resampled` (by `Level::objects` index) before the assembly's.
pub(in crate::app::model_preview) fn single_object_lights(
    single: &Halo3SingleObject,
    assembly: &ReachLevelAssembly,
    resampled: &[(u32, ReachObjectLight)],
) -> Vec<(u32, ReachObjectLighting)> {
    let fallback = crate::app::model_preview::reach::lighting::reach_object_lighting(0.0);
    let objects = &single.objects.objects;
    single
        .family
        .iter()
        .filter_map(|&index| {
            let object = objects.get(index as usize)?;
            let root = objects.get(object.root as usize).map_or(object.created, |root| root.created);
            let light = resampled.iter().find(|(created, _)| *created == root).map(|(_, light)| light).or_else(|| assembly.object_lights.get(root as usize));
            Some((index, light.map_or(fallback, |light| object_pass_light(assembly, light))))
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
    /// Whether a part of each built shader takes a shield (`draws_shield`
    /// of its render method's flags), by shader path.
    takes_shield: HashMap<String, bool>,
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
            takes_shield: HashMap::new(),
            notes: Vec::new(),
            resolve_reader: TagReader::with_game_shaders(source, true),
            resolve_caches: crate::app::model_preview::materials::resolve_caches(source),
        }
    }

    /// `model` under `regions` into `scene`: its mesh and any material not
    /// yet built, with its node frame (identity: object space).
    pub fn build(&mut self, scene: &mut Scene, model: &Halo3ObjectModel, regions: &RegionMask) -> Vec<(MeshId, [f32; 12])> {
        self.build_posed(scene, model, regions, None)
    }

    /// [`Self::build`] with the vertices posed by `pose` (skinning rows,
    /// object space; `halo3::objects::pose_preview_vertices`).
    pub fn build_posed(&mut self, scene: &mut Scene, model: &Halo3ObjectModel, regions: &RegionMask, pose: Option<&[[f32; 4]]>) -> Vec<(MeshId, [f32; 12])> {
        match self.try_build(scene, model, regions, pose) {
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
        // Each method read once, then the passes `ReachMaterial::new` asks
        // for translated ahead on several threads (LOAD-PERF F).
        let methods: Vec<Result<RenderMethod, String>> = subset.iter().map(|material| read_method(&reader, material)).collect();
        self.prewarm(&methods, &textures);
        for ((material, resolved), method) in subset.iter().zip(&textures).zip(methods) {
            let takes = resolved.gen3.as_ref().is_some_and(|gen3| crate::app::model_preview::gen3::shield::draws_shield(resolved.shield_only, resolved.never_shield, gen3.decal));
            self.takes_shield.insert(material.shader_path.clone(), takes);
            let (shaders, depth) = (&mut *self.shaders, self.depth);
            let made = resolved
                .gen3
                .clone()
                .ok_or_else(|| "no gen3 shader".to_owned())
                .and_then(|gen3| {
                    method.and_then(|method| {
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

    /// The passes [`ReachMaterial::new`] will ask for each of `methods`
    /// (with its resolve in `textures`), translated ahead into the load's
    /// memo (LOAD-PERF F): its entries on the skinned vertex, with its
    /// sampler states. Changes nothing it gets; outside a load's memo,
    /// nothing runs.
    fn prewarm(&mut self, methods: &[Result<RenderMethod, String>], textures: &[crate::app::model_preview::materials::MaterialTextures]) {
        use crate::app::model_preview::next::games::halo3::shaders::Halo3Shaders;
        if crate::app::model_preview::common::program_memo::current().is_none() {
            return;
        }
        let mut passes = Vec::new();
        for (method, resolved) in methods.iter().zip(textures) {
            let (Ok(method), Some(gen3)) = (method, resolved.gen3.as_ref()) else { continue };
            let Some(definition) = self.shaders.definition(&method.definition_path) else { continue };
            let wanted = if definition.is_decal() {
                super::materials::decal_entries(&definition.entry_points, gen3.after_lighting)
            } else {
                super::materials::reach_entries(&definition.entry_points, gen3.blend)
            };
            let options: Vec<usize> = method.options.iter().map(|option| (*option).max(0) as usize).collect();
            let groups = crate::app::model_preview::next::games::halo3::materials::sampler_groups(gen3);
            let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
            let vertex = super::materials::ReachVertexSpec::skinned().vertex;
            for (_, entry) in wanted.unwrap_or_default() {
                passes.extend(Halo3Shaders::prewarm_pass(&definition, &options, entry, vertex, &states));
            }
        }
        crate::app::model_preview::gen3::shaders::prewarm_passes(self.source, &passes);
    }

    fn try_build(&mut self, scene: &mut Scene, model: &Halo3ObjectModel, regions: &RegionMask, pose: Option<&[[f32; 4]]>) -> Result<Vec<(MeshId, [f32; 12])>, String> {
        let loaded = self.model(&model.render_model)?;
        let preview = &*loaded.preview;
        let posed = pose.map(|rows| crate::app::model_preview::next::games::halo3::objects::pose_preview_vertices(&preview.vertices, rows));
        let source_vertices = posed.as_deref().unwrap_or(&preview.vertices);
        let (bounds_min, bounds_max) = match &posed {
            Some(posed) => crate::app::model_preview::next::games::halo3::objects::preview_vertex_bounds(posed, (preview.bounds_min, preview.bounds_max)),
            None => (preview.bounds_min, preview.bounds_max),
        };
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
                sort: batch.sort_position.map(|place| SortPoint { position: place.point, farther: 0.0, plane: None }),
            });
        }
        if parts.is_empty() {
            return Ok(Vec::new());
        }
        let spare = slots.saturating_sub(1);
        let mesh = MeshId(scene.meshes.len() as u32);
        let (vertices, indices, parts) = if names_past(source_vertices, spare) {
            let split = split_by_node_maps(source_vertices, &preview.indices, parts, spare)?;
            for (part, map) in split.maps.into_iter().enumerate() {
                self.maps.insert((mesh.0, part as u32), map);
            }
            (reach_skinned_vertices(&split.vertices, spare)?, split.indices, split.parts)
        } else {
            (reach_skinned_vertices(source_vertices, spare)?, preview.indices.clone(), parts)
        };
        scene.meshes.push(MeshEntry {
            desc: MeshDesc {
                layout: reach_skinned_layout(),
                vertices: Arc::from(vertices),
                indices: Arc::from(indices),
                parts,
                streams: Vec::new(),
                bounds: Aabb { min: bounds_min, max: bounds_max },
            },
        });
        Ok(vec![(mesh, IDENTITY_FRAME)])
    }
}

/// What a level object's shield draws over (`s_render_shield_parts`): its
/// model's vertices (posed as its mesh is) and indices, and the parts its
/// region mask draws whose material takes the shield.
pub struct ShieldSource {
    pub vertices: Vec<RenderModelPreviewVertex>,
    pub indices: Vec<u32>,
    /// Index ranges (start, count) of the parts that take the shield.
    pub parts: Vec<(u32, u32)>,
    pub bounds: Aabb,
}

impl ReachObjectMeshes<'_> {
    /// The shaders and depth convention its materials translate through,
    /// which a level object's shield pass shares.
    pub(in crate::app::model_preview) fn shaders(&mut self) -> (&mut ReachShaders, DepthConvention) {
        (&mut *self.shaders, self.depth)
    }

    /// The shield's source on `model` under `regions` (posed by `pose`): the
    /// render parts [`Self::build_posed`] draws, and the shield-only parts
    /// it leaves out, whose shader takes a shield (`draws_shield`: only
    /// for shields, or not refusing them and no decal). Builds the
    /// materials it has not seen.
    pub(in crate::app::model_preview) fn shield_source(&mut self, scene: &mut Scene, model: &Halo3ObjectModel, regions: &RegionMask, pose: Option<&[[f32; 4]]>) -> Result<ShieldSource, String> {
        let loaded = self.model(&model.render_model)?;
        let preview = &*loaded.preview;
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
        let batches: Vec<_> = preview.batches.iter().filter(|batch| matches!(batch.layer, ModelPreviewLayer::Render) && drawn(&batch.region_name, &batch.permutation_name)).collect();
        let wanted: Vec<usize> = batches.iter().map(|batch| usize::from(batch.material_index)).collect();
        self.build_materials(scene, preview, &wanted);
        let parts = batches
            .iter()
            .filter(|batch| preview.materials.get(usize::from(batch.material_index)).is_some_and(|material| self.takes_shield.get(&material.shader_path).copied().unwrap_or(false)))
            .map(|batch| (batch.index_start, batch.index_count))
            .collect();
        let vertices = match pose {
            Some(rows) => crate::app::model_preview::next::games::halo3::objects::pose_preview_vertices(&preview.vertices, rows),
            None => preview.vertices.clone(),
        };
        let (min, max) = match pose {
            Some(_) => crate::app::model_preview::next::games::halo3::objects::preview_vertex_bounds(&vertices, (preview.bounds_min, preview.bounds_max)),
            None => (preview.bounds_min, preview.bounds_max),
        };
        Ok(ShieldSource { vertices, indices: preview.indices.clone(), parts, bounds: Aabb { min, max } })
    }
}

/// A placement's node frame when its meshes are object space.
const IDENTITY_FRAME: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

/// Whether any vertex weights a node at or past `spare`.
fn names_past(vertices: &[RenderModelPreviewVertex], spare: usize) -> bool {
    vertices.iter().any(|vertex| vertex.node_indices.iter().zip(vertex.node_weights).any(|(index, weight)| weight > 0.0 && index.max(0.0) as usize >= spare))
}

/// `material`'s render method as the GL preview translates it.
fn read_method(reader: &TagReader, material: &RenderModelPreviewMaterial) -> Result<RenderMethod, String> {
    let extension = blam_tags::paths::group_tag_to_extension(material.shader_group).ok_or_else(|| format!("no extension for group {:08x}", material.shader_group))?;
    super::materials::reach_read_method(reader, &material.shader_path, extension, material.shader_group)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F17 R-MAT: the weather sun scale (`s_rain_parameters` +0x114,
    /// `dim_point_light`) is 1 on the levels the user tested: forge_halo has
    /// no weather palette and m10's entry 0 is off (its rain is scripted).
    /// Control: an accumulated `1 − dim` of 0.5 at weight 1 normalizes to 0.5.
    #[test]
    fn the_tested_levels_have_no_weather_sun_scale() {
        use blam_sim::effects::rain_reach::{RainParameters, reach_weather_load_path};
        use crate::app::model_preview::next::level::provider::SourceProvider;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::HaloReach);
        for scenario in ["levels\\multi\\forge_halo\\forge_halo", "levels\\solo\\m10\\m10"] {
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
                return;
            }
            let mut provider = SourceProvider::loose(&tags, blam_tags::game::GameId::HaloReach, &crate::core::bundled::locate_definitions_root());
            let weather = reach_weather_load_path(&mut provider, scenario, &mut Vec::new());
            assert_eq!(weather.sample([0.0, 0.0, 0.0]).dim_point_light, 1.0, "{scenario}");
        }
        let mut wet = RainParameters { dim_point_light: 0.5, weight: 1.0, ..RainParameters::default() };
        wet.normalize();
        assert_eq!(wet.dim_point_light, 0.5, "control");
    }

    /// F17 R-MAT: a lightmapped level instance takes its record's light as
    /// `set_lightmap_analytical_light_constants` sets it (the light's own
    /// direction, its colour × 1), and index 0 binds zero intensity. Control:
    /// the object rule (`reach_pass_light`) blends the same sun toward the
    /// sky's vMF lobe, so its direction and colour differ.
    #[test]
    fn level_instances_take_their_records_analytical_light() {
        let terms: VmfTerms = [[0.0, 0.0, 1.0, 1.0], [1.2, 1.6, 1.9, 1.0], [0.0, 0.0, 1.0, 0.0], [0.1, 0.1, 0.1, 0.0]];
        let sun = ([0.47768, -0.56928, 0.66913], [3.0, 2.8235, 2.5294]);
        let sky = reach_pass_light(&terms, Some(sun));
        let lit = level_analytical_light(&sky, Some(sun), 1.0);
        assert_eq!((lit.direction, lit.intensity), sun, "the light as it is");
        assert_eq!(lit.dual_vmf, sky.dual_vmf);
        assert_eq!(level_analytical_light(&sky, Some(sun), 0.5).intensity, sun.1.map(|c| c * 0.5), "the weather's sun scale");
        let none = level_analytical_light(&sky, None, 1.0);
        assert_eq!(none.intensity, [0.0; 3], "index 0: no analytical light");
        assert!(sky.direction != sun.0 && sky.intensity != sun.1, "control: the object rule blends toward the lobe: {sky:?}");
    }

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
