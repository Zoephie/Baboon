//! A Halo 4 level's placed objects and sky on the wgpu renderer: B-7's
//! placement (`halo3::objects::halo3_level_objects`, which reads object and
//! model definitions by field name) meshed with Halo 4's materials
//! ([`H4Material`] on the skinned vertex, the level frame's entries), each
//! object lit by H4-A's sample of its ultimate parent
//! (`halo4_object_lighting`, `setup_object_lighting_for_pass`: 2-h4 §2), the
//! sky by the cleared sample (2-h4 §4: "`static_probe` under the cleared
//! sample", self-illumination only).
//!
//! [`H4ObjectMeshes`] is R-B's `ReachObjectMeshes` for Halo 4: a render
//! model loaded as the object preview loads it, the parts its region mask
//! draws made one skinned mesh in object space, split by part through node
//! maps past 69 nodes.
//!
//! What an object draw reads ([`H4ObjectLighting`], by
//! `InstanceLighting::Probe`): `ps_model_vmf_lighting` = the sample's lobes,
//! the sample BSP's baked sun and `ps_boolean_using_floating_sun`,
//! `ps_bsp_lightmap_scale_constants.y` = the objects' 0.3, and
//! `ps_model_sh_lighting[8]` as `SetLightmapSHConstants` packs the sample's
//! SH (X 0x82A7EEB0, M 0x1408C38F0: H4-A's `halo4_pack_sh_constants`); the
//! sky's is the cleared sample's packing. An analytic (`stli`)
//! light the sample names is not drawn (`ps_boolean_using_analytic_light` 0).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use blam_sim::render::render_objects_static_lighting_halo4::{Halo4ObjectLight, halo4_pack_sh_constants};
use blam_sim::scenario::scenario_lightmap_halo4::{CLEARED_VMF, Halo4Vmf, MINIMUM_DIRECT_UNDER_SHADOW};

use super::level_frame::{ALBEDO, SHADOW_MASK_TARGET, STATIC_LIGHTING, TRANSPARENT};
use super::materials::{H4LevelGlobals, H4Material, h4_skinned_layout};
use super::object_frame::{h4_skinned_vertices_with_alpha, h4_vertex_alpha};
use super::shaders::{H4Shaders, H4Vertex};
use crate::app::model_preview::data::{ModelPreviewLayer, RenderModelPreview, RenderModelPreviewMaterial};
use crate::app::model_preview::gen3::shaders::{Gen3Blend, Gen3Value};
use crate::app::model_preview::h4::lighting::{H4_DEFAULT_VMF, h4_frame_value};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::games::halo3::objects::{Halo3LevelObjects, Halo3ObjectModel, Halo3SingleObject};
use crate::app::model_preview::next::games::reach::materials::NodeMaps;
use crate::app::model_preview::next::games::reach::object_frame::split_by_node_maps;
use crate::app::model_preview::next::gpu::SamplerState;
use crate::app::model_preview::next::scene::bounds::Aabb;
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::{
    EntryName, Instance, InstanceLighting, MaterialEntry, MaterialId, MeshDesc, MeshEntry, MeshId, MeshPart, PartKind, RegionMask, Scene, SortPoint,
};
use crate::core::source::TagSource;

/// `vs_model_skinning_matrices` slots when no pass reads them (`[70][3]`).
const DEFAULT_NODE_SLOTS: usize = 70;

/// The GL preview's cleared probe (`h4::lighting::default_sh`): zero rows,
/// `[7] = (0, 0, −1, 1)`.
const DEFAULT_SH: [[f32; 4]; 8] = [[0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4], [0.0, 0.0, -1.0, 1.0]];

/// One object's light as its passes read it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct H4PassLight {
    /// `ps_model_vmf_lighting` (`ps_lighting_constants[0..4]`).
    pub vmf: Halo4Vmf,
    /// `ps_model_sh_lighting[8]`.
    pub sh: [[f32; 4]; 8],
    /// The sample BSP's baked sun: direction and intensity.
    pub sun: Option<([f32; 3], [f32; 3])>,
    pub minimum_direct: f32,
}

impl H4PassLight {
    /// The GL preview's light with no level: the default lobes, the cleared
    /// probe (`[7] = (0, 0, −1, 1)`), no sun.
    pub const DEFAULT: Self = Self { vmf: H4_DEFAULT_VMF, sh: DEFAULT_SH, sun: None, minimum_direct: MINIMUM_DIRECT_UNDER_SHADOW };

    /// The sky's: the cleared sample (`s_lightmap_sample::clear`: no SH, no
    /// normal, confidence 0), so only self-illumination shows.
    pub fn sky() -> Self {
        Self { vmf: CLEARED_VMF, sh: halo4_pack_sh_constants(&[[0.0; 9]; 3], None, 0.0), sun: None, minimum_direct: MINIMUM_DIRECT_UNDER_SHADOW }
    }

    /// H4-A's light of one object.
    pub fn of(light: &Halo4ObjectLight) -> Self {
        Self { vmf: light.vmf, sh: light.sh_constants(), sun: light.sun, minimum_direct: light.minimum_direct }
    }
}

/// Per placed object (by [`Halo3LevelObjects::objects`] index, each
/// object's `light`), the light of its ultimate parent's creation
/// (`object_lights` by `Level::objects` index); the default where H4-A has
/// none.
pub fn level_object_lights(objects: &Halo3LevelObjects, object_lights: &[Halo4ObjectLight]) -> Vec<H4PassLight> {
    objects
        .objects
        .iter()
        .map(|object| {
            let root = objects.objects.get(object.root as usize).map_or(object.created, |root| root.created);
            object_lights.get(root as usize).map_or(H4PassLight::DEFAULT, H4PassLight::of)
        })
        .collect()
}

/// [`level_object_lights`] for a single-object build: per family object (its
/// index), the light of its ultimate parent's creation, an entry of
/// `resampled` (by `Level::objects` index) before `object_lights`'. Halo 4's
/// sample of one moved object is the engine's `halo4_object_lighting` over a
/// retained context (notes-p3-f2.md, engine lines).
pub fn single_object_lights(single: &Halo3SingleObject, object_lights: &[Halo4ObjectLight], resampled: &[(u32, Halo4ObjectLight)]) -> Vec<(u32, H4PassLight)> {
    let objects = &single.objects.objects;
    single
        .family
        .iter()
        .filter_map(|&index| {
            let object = objects.get(index as usize)?;
            let root = objects.get(object.root as usize).map_or(object.created, |root| root.created);
            let light = resampled.iter().find(|(created, _)| *created == root).map(|(_, light)| light).or_else(|| object_lights.get(root as usize));
            Some((index, light.map_or(H4PassLight::DEFAULT, H4PassLight::of)))
        })
        .collect()
}

/// The [`H4LevelGlobals`] of a level's objects and sky: each draw's light
/// by its instance's `InstanceLighting::Probe` index.
pub struct H4ObjectLighting {
    pub lights: Vec<H4PassLight>,
    pub sharpen_falloff: Option<MaterialTexture>,
}

impl H4ObjectLighting {
    fn light(&self, instance: Option<&Instance>) -> H4PassLight {
        match instance.map(|instance| instance.lighting) {
            Some(InstanceLighting::Probe(index)) => self.lights.get(index as usize).copied().unwrap_or(H4PassLight::DEFAULT),
            _ => H4PassLight::DEFAULT,
        }
    }
}

impl H4LevelGlobals for H4ObjectLighting {
    fn global(&self, name: &str, view: &View, instance: Option<&Instance>) -> Option<Gen3Value> {
        let _ = view;
        let light = self.light(instance);
        let floats = |value: [f32; 4]| Some(Gen3Value::Floats(value));
        match name {
            "ps_lighting_constants" => Some(Gen3Value::FloatArray(light.vmf.to_vec())),
            "ps_model_sh_lighting" => Some(Gen3Value::FloatArray(light.sh.to_vec())),
            "ps_floating_shadow_light_direction" => light.sun.and_then(|(d, _)| floats([d[0], d[1], d[2], 0.0])),
            "ps_floating_shadow_light_intensity" => light.sun.and_then(|(_, i)| floats([i[0], i[1], i[2], 0.0])),
            "ps_boolean_using_floating_sun" => Some(Gen3Value::Integer(i32::from(light.sun.is_some()))),
            "ps_boolean_using_analytic_light" | "ps_boolean_using_analytic_light_gobo" | "ps_boolean_using_static_lightmap_only" => Some(Gen3Value::Integer(0)),
            "ps_bsp_lightmap_scale_constants" => floats([1.0, light.minimum_direct, 0.0, 0.0]),
            "ps_debug_ambient_intensity" => floats([0.0; 4]),
            _ => h4_frame_value(name),
        }
    }

    /// By the engine's names: the translated interface names the
    /// `texture_sampler_2d` pair's texture `<name>_texture`, as
    /// `H4LevelLighting` reads it. Matched whole, the sharpen falloff (the
    /// pass's `ps_lightmap_sharpen_falloff_texture`) bound the solid stand-in
    /// on every object (F18).
    fn texture(&self, name: &str, instance: Option<&Instance>) -> Option<MaterialTexture> {
        let _ = instance;
        match name.strip_suffix("_texture").unwrap_or(name) {
            "ps_view_shadow_mask" => Some(MaterialTexture::frame(SHADOW_MASK_TARGET, SamplerState::point_clamp())),
            "ps_lightmap_sharpen_falloff" => self.sharpen_falloff.clone(),
            _ => None,
        }
    }
}

/// One built material: its scene id, whether its parts blend, the material.
type Built = (MaterialId, bool, Arc<H4Material>);

/// The level entries an object material draws: `albedo` then
/// `static_probe` (opaque; `select_mesh_entry_point_for_pass` with the
/// object's probe), `single_pass_single_probe` among the transparents
/// (blended), the GL preview's choices where those are missing.
pub fn object_level_entries(blend: Gen3Blend, has: &mut dyn FnMut(&str) -> bool) -> Vec<(EntryName, &'static str)> {
    if blend == Gen3Blend::Opaque {
        let mut wanted = Vec::new();
        if has("albedo") && has("static_probe") {
            wanted.push((ALBEDO, "albedo"));
            wanted.push((STATIC_LIGHTING, "static_probe"));
        } else {
            wanted.push((STATIC_LIGHTING, "single_pass_single_probe"));
        }
        wanted
    } else if has("single_pass_single_probe") {
        vec![(TRANSPARENT, "single_pass_single_probe")]
    } else {
        vec![(TRANSPARENT, "albedo")]
    }
}

/// Halo 4's object meshes (see the module doc). Call [`Self::finish`] after
/// the last build.
pub struct H4ObjectMeshes<'a> {
    source: &'a TagSource,
    shaders: &'a mut H4Shaders,
    names: Option<Rc<crate::core::format::TagNameIndex>>,
    models: HashMap<String, Option<Arc<RenderModelPreview>>>,
    materials: HashMap<String, Option<Built>>,
    maps: NodeMaps,
    pub notes: Vec<String>,
    /// Opaque materials also build the forward spots' `midnight_spotlight`
    /// entry ([`super::materials::SPOTLIGHT`]): set when the level has
    /// forward spots (`super::forward_lights`).
    pub spotlight: bool,
    resolve_reader: TagReader,
    resolve_caches: crate::app::model_preview::materials::ResolveCaches,
    /// Whether each material (by shader path) takes a shield
    /// (`gen3::shield::draws_shield`), for [`Self::shield_source`].
    takes_shield: HashMap<String, bool>,
}

impl<'a> H4ObjectMeshes<'a> {
    pub fn new(source: &'a TagSource, shaders: &'a mut H4Shaders) -> Self {
        Self {
            source,
            shaders,
            names: None,
            models: HashMap::new(),
            materials: HashMap::new(),
            maps: NodeMaps::new(),
            notes: Vec::new(),
            spotlight: false,
            resolve_reader: TagReader::with_game_shaders(source, true),
            resolve_caches: crate::app::model_preview::materials::resolve_caches(source),
            takes_shield: HashMap::new(),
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

    /// Every material built takes the split meshes' node maps and `lighting`.
    pub fn finish(&self, lighting: &Arc<dyn H4LevelGlobals>) {
        let maps = Arc::new(self.maps.clone());
        for (_, _, material) in self.materials.values().flatten() {
            material.set_node_maps(Some(Arc::clone(&maps)));
            material.set_level(Arc::clone(lighting));
        }
    }

    /// Materials built (and those that failed).
    pub fn counts(&self) -> (usize, usize) {
        let built = self.materials.values().filter(|m| m.is_some()).count();
        (built, self.materials.len() - built)
    }

    fn model(&mut self, path: &str) -> Result<Arc<RenderModelPreview>, String> {
        if let Some(known) = self.models.get(path) {
            return known.clone().ok_or_else(|| "did not load (noted at its first build)".to_owned());
        }
        let loaded = self.load_model(path);
        self.models.insert(path.to_owned(), loaded.as_ref().ok().cloned());
        loaded
    }

    fn load_model(&mut self, path: &str) -> Result<Arc<RenderModelPreview>, String> {
        let root = self.source.loose_root().ok_or("only a loose kit's objects are read")?;
        use crate::core::format::TagNameIndexExt as _;
        if self.names.is_none() {
            let definitions = self.source.definitions_root().ok_or("the source names no definitions")?;
            let names = crate::core::format::TagNameIndex::load_game(definitions, crate::core::game::GameId::Halo4).map_err(|error| error.to_string())?;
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
        Ok(data.preview)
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
        for (material, resolved) in subset.iter().zip(&textures) {
            let takes = resolved.gen3.as_ref().is_some_and(|gen3| crate::app::model_preview::gen3::shield::draws_shield(resolved.shield_only, resolved.never_shield, gen3.decal));
            self.takes_shield.insert(material.shader_path.clone(), takes);
            let made = resolved.gen3.clone().ok_or_else(|| resolved.error.clone().unwrap_or_else(|| "no Halo 4 material".to_owned())).and_then(|gen3| {
                let tag = self.resolve_reader.load(&material.shader_path, "material", *b"mat ").map_err(|error| error.to_string())?;
                let shader = blam_tags::material::Material::from_tag(&tag).shader;
                let shaders = &mut *self.shaders;
                let mut wanted = object_level_entries(gen3.blend, &mut |technique| shaders.has_technique(&shader, technique));
                if self.spotlight && gen3.blend == Gen3Blend::Opaque && shaders.has_technique(&shader, "midnight_spotlight") {
                    wanted.push((super::materials::SPOTLIGHT, "midnight_spotlight"));
                }
                H4Material::with_entries(shaders, &shader, gen3, &wanted, &[H4Vertex::Skinned], DepthConvention::Direct, false)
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

    /// The shaders its materials translate through, which a level object's
    /// shield pass shares.
    pub(in crate::app::model_preview) fn shaders(&mut self) -> &mut H4Shaders {
        &mut *self.shaders
    }

    /// The shield's source on `model` under `regions` (posed by `pose`), as
    /// Reach's (`reach::objects::ReachObjectMeshes::shield_source`): the
    /// render parts the region mask draws whose material takes a shield
    /// (`draws_shield`: only for shields, or not refusing them and no
    /// decal). Builds the materials it has not seen.
    pub(in crate::app::model_preview) fn shield_source(
        &mut self,
        scene: &mut Scene,
        model: &Halo3ObjectModel,
        regions: &RegionMask,
        pose: Option<&[[f32; 4]]>,
    ) -> Result<crate::app::model_preview::next::games::reach::objects::ShieldSource, String> {
        let preview = self.model(&model.render_model)?;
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
        let batches: Vec<_> =
            preview.batches.iter().filter(|batch| matches!(batch.layer, ModelPreviewLayer::Render) && drawn(&batch.region_name, &batch.permutation_name)).collect();
        let wanted: Vec<usize> = batches.iter().map(|batch| usize::from(batch.material_index)).collect();
        self.build_materials(scene, &preview, &wanted);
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
        Ok(crate::app::model_preview::next::games::reach::objects::ShieldSource { vertices, indices: preview.indices.clone(), parts, bounds: Aabb { min, max } })
    }

    fn try_build(&mut self, scene: &mut Scene, model: &Halo3ObjectModel, regions: &RegionMask, pose: Option<&[[f32; 4]]>) -> Result<Vec<(MeshId, [f32; 12])>, String> {
        let preview = self.model(&model.render_model)?;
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
        let batches: Vec<_> =
            preview.batches.iter().filter(|batch| matches!(batch.layer, ModelPreviewLayer::Render) && drawn(&batch.region_name, &batch.permutation_name)).collect();
        let wanted: Vec<usize> = batches.iter().map(|batch| usize::from(batch.material_index)).collect();
        self.build_materials(scene, &preview, &wanted);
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
        let past = source_vertices.iter().any(|v| v.node_indices.iter().zip(v.node_weights).any(|(index, weight)| weight > 0.0 && index.max(0.0) as usize >= spare));
        let (vertices, indices, parts) = if past {
            let split = split_by_node_maps(source_vertices, &preview.indices, parts, spare)?;
            for (part, map) in split.maps.into_iter().enumerate() {
                self.maps.insert((mesh.0, part as u32), map);
            }
            // Position w: the raw vertex colour's red (`h4_vertex_alpha`).
            let alpha = |i: usize| split.origins.get(i).map_or(1.0, |&o| h4_vertex_alpha(&preview, o as usize));
            (h4_skinned_vertices_with_alpha(&split.vertices, &alpha, spare)?, split.indices, split.parts)
        } else {
            (h4_skinned_vertices_with_alpha(source_vertices, &|i| h4_vertex_alpha(&preview, i), spare)?, preview.indices.clone(), parts)
        };
        scene.meshes.push(MeshEntry {
            desc: MeshDesc {
                layout: h4_skinned_layout(),
                vertices: Arc::from(vertices),
                indices: Arc::from(indices),
                parts,
                streams: Vec::new(),
                bounds: Aabb { min: bounds_min, max: bounds_max },
            },
        });
        Ok(vec![(mesh, [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::scene::{DrawableTags, MeshId, PickId};

    fn instance(lighting: InstanceLighting) -> Instance {
        Instance {
            mesh: MeshId(0),
            transform: crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM,
            lighting,
            cubemap: None,
            fade: Default::default(),
            cluster: None,
            tags: DrawableTags::OBJECT,
            pick: PickId::object(0),
        }
    }

    /// A draw reads its probe's light: the lobes, row 7, the sun and its
    /// flag, the objects' 0.3; an instance with no probe (and a probe past
    /// the table) reads the GL preview's default (the control: a lit object
    /// differs from it), the sky the cleared sample.
    #[test]
    fn object_draws_read_their_probe() {
        // A probe whose SH is only a DC term: rows 0–2's w carry fC0·c0.
        let mut sh = [[0.0f32; 9]; 3];
        sh[0][0] = 1.0;
        let packed = halo4_pack_sh_constants(&sh, Some([0.0, 0.0, 1.0]), 0.5);
        let lit = H4PassLight { vmf: [[0.5; 4]; 4], sh: packed, sun: Some(([0.0, 0.0, -1.0], [2.0, 2.0, 2.0])), minimum_direct: 0.3 };
        let lighting = H4ObjectLighting { lights: vec![lit, H4PassLight::sky()], sharpen_falloff: None };
        let view = View::default();
        let (a, sky, none, past) = (instance(InstanceLighting::Probe(0)), instance(InstanceLighting::Probe(1)), instance(InstanceLighting::None), instance(InstanceLighting::Probe(9)));
        assert_eq!(lighting.global("ps_lighting_constants", &view, Some(&a)), Some(Gen3Value::FloatArray(vec![[0.5; 4]; 4])));
        assert_eq!(lighting.global("ps_boolean_using_floating_sun", &view, Some(&a)), Some(Gen3Value::Integer(1)));
        assert_eq!(lighting.global("ps_floating_shadow_light_intensity", &view, Some(&a)), Some(Gen3Value::Floats([2.0, 2.0, 2.0, 0.0])));
        assert_eq!(lighting.global("ps_bsp_lightmap_scale_constants", &view, Some(&a)), Some(Gen3Value::Floats([1.0, 0.3, 0.0, 0.0])));
        let Some(Gen3Value::FloatArray(rows)) = lighting.global("ps_model_sh_lighting", &view, Some(&a)) else { panic!("sh rows") };
        assert_eq!(rows, packed.to_vec());
        assert!(rows[0][3] > 0.0 && rows[1][3] == 0.0, "red's DC term only");
        assert_eq!(rows[7], [0.0, 0.0, -1.0, 1.0], "−normal, confidence below 1");
        // The control: the default probe's rows are the cleared ones, not the sample's.
        assert_eq!(lighting.global("ps_model_sh_lighting", &view, Some(&none)), Some(Gen3Value::FloatArray(DEFAULT_SH.to_vec())));
        assert_eq!(lighting.global("ps_lighting_constants", &view, Some(&sky)), Some(Gen3Value::FloatArray(CLEARED_VMF.to_vec())));
        for unlit in [&none, &past] {
            assert_eq!(lighting.global("ps_lighting_constants", &view, Some(unlit)), Some(Gen3Value::FloatArray(H4_DEFAULT_VMF.to_vec())));
            assert_eq!(lighting.global("ps_boolean_using_floating_sun", &view, Some(unlit)), Some(Gen3Value::Integer(0)));
        }
        assert_ne!(lighting.global("ps_lighting_constants", &view, Some(&a)), lighting.global("ps_lighting_constants", &view, Some(&none)));
        assert!(lighting.texture("ps_view_shadow_mask", Some(&a)).is_some_and(|t| t.frame_target() == Some(SHADOW_MASK_TARGET)));
    }

    /// The pass's `ps_lightmap_sharpen_falloff_texture` binds the
    /// rasterizer's falloff bitmap (F18: matched whole it fell to the solid
    /// stand-in); the mask answers by either spelling. The control: a name
    /// the objects bind nothing for stays unanswered.
    #[test]
    fn object_textures_answer_the_translated_names() {
        let falloff = MaterialTexture::frame(SHADOW_MASK_TARGET, SamplerState::point_clamp());
        let lighting = H4ObjectLighting { lights: Vec::new(), sharpen_falloff: Some(falloff.clone()) };
        let a = instance(InstanceLighting::Probe(0));
        assert_eq!(lighting.texture("ps_lightmap_sharpen_falloff_texture", Some(&a)).map(|t| t.key), Some(falloff.key));
        assert!(lighting.texture("ps_view_shadow_mask_texture", Some(&a)).is_some_and(|t| t.frame_target() == Some(SHADOW_MASK_TARGET)));
        assert!(lighting.texture("ps_bsp_lightprobe_hdr_color_texture", Some(&a)).is_none());
    }

    /// Opaque materials draw albedo + `static_probe` in the level, blended
    /// ones the single-pass probe; a shader without `static_probe` takes the
    /// single pass (the control: with it, it does not).
    #[test]
    fn object_entries_follow_the_level_passes() {
        assert_eq!(object_level_entries(Gen3Blend::Opaque, &mut |_| true), vec![(ALBEDO, "albedo"), (STATIC_LIGHTING, "static_probe")]);
        assert_eq!(object_level_entries(Gen3Blend::Opaque, &mut |t| t != "static_probe"), vec![(STATIC_LIGHTING, "single_pass_single_probe")]);
        assert_eq!(object_level_entries(Gen3Blend::AlphaBlend, &mut |_| true), vec![(TRANSPARENT, "single_pass_single_probe")]);
        assert_eq!(object_level_entries(Gen3Blend::Additive, &mut |_| false), vec![(TRANSPARENT, "albedo")]);
    }
}
