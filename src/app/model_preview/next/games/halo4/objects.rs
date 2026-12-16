//! A Halo 4 level's placed objects and sky on the wgpu renderer: B-7's
//! placement (`halo3::objects::halo3_level_objects`, which reads object and
//! model definitions by field name) meshed with Halo 4's materials
//! ([`H4Material`] on the skinned vertex, the level frame's entries), each
//! object lit by H4-A's sample of its ultimate parent
//! (`halo4_object_lighting`, `setup_object_lighting_for_pass`: 2-h4 §2), the
//! sky, never sampled, by its render state's template sample: the default
//! lobes ([`H4PassLight::sky`]).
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
//! sky's SH is the cleared sample's packing. An analytic (`stli`)
//! light the sample names is not drawn (`ps_boolean_using_analytic_light` 0).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use blam_sim::render::render_objects_static_lighting_halo4::{Halo4ObjectLight, halo4_pack_sh_constants};
use blam_sim::scenario::scenario_lightmap_halo4::{DEFAULT_LIGHTING, Halo4Vmf, MINIMUM_DIRECT_UNDER_SHADOW};

use super::level_frame::{ALBEDO, SHADOW_MASK_TARGET, STATIC_LIGHTING, TRANSPARENT};
use super::materials::{H4_DYNAMIC_CUBEMAP, H4LevelGlobals, H4Material, h4_skinned_layout};
use blam_render::cubemaps::cubemap::CubemapSource;
use blam_render::cubemaps::cubemap::cubemap_sampler;
use blam_sim::cubemaps::cubemap::{CubemapChoice, Halo3Cubemaps};
use blam_render::render::views::render_player_view::LevelSource;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::BackendTags;
use super::object_frame::{H4VertexExtra, h4_skinned_vertices_with, h4_vertex_extra};
use super::shaders::{H4Shaders, H4Vertex};
use blam_sim::models::models::LoadedRenderModel;
use blam_sim::models::models::{RenderModelLayer, RenderModelMaterial};
use blam_sim::render::render_blend::Gen3Blend;
use blam_sim::render_methods::render_method_types::Gen3Value;
use crate::app::model_preview::h4::lighting::{H4_DEFAULT_VMF, h4_frame_value};
use crate::app::model_preview::load::TagReader;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::DepthConvention;
use crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects;
use blam_sim::objects::object_definitions::Halo3ObjectModel;
use blam_render::render_methods::render_method_submit_reach::NodeMaps;
use blam_render::render::views::object_view_reach::split_by_node_maps;
use blam_render::rasterizer::SamplerState;
use blam_sim::math::bounds::Aabb;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render::render_objects::RegionMask;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_mesh::SortPoint;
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

    /// The sky's. A sky is never sampled (`object_update_cached_render_
    /// lighting` returns for type-6 objects with flag bit 2 at +0x470, 2-h4
    /// §2.2), so it keeps the sample its render state was made with:
    /// `object_get_cached_render_state` (M 0x1408A7B37) → M 0x1408A2180
    /// copies the template `unk_14512CBE0` into the state's sample, and the
    /// static initialiser M 0x140038900 builds that template with
    /// `s_lightmap_sample::clear` then M 0x1408E6BD0, which ends in
    /// `SetDefaultLighting`'s values. `setup_object_lighting_for_pass` sends
    /// those lobes (sample + 0x20): the default lighting, not the cleared
    /// sample's zero colour. H2AMP is the same (A 0x1400387C0, A 0x140893FA0,
    /// A 0x1408E4350). The SH stays the cleared packing. A sky material that
    /// reads the lobes (H2AMP's `water_io_relic` on ca_relic's sky) drew
    /// black under the cleared ones; self-illuminated ones never read them.
    pub fn sky() -> Self {
        Self { vmf: DEFAULT_LIGHTING, sh: halo4_pack_sh_constants(&[[0.0; 9]; 3], None, 0.0), sun: None, minimum_direct: MINIMUM_DIRECT_UNDER_SHADOW }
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

/// The [`H4LevelGlobals`] of a level's objects and sky: each draw's light
/// by its instance's `InstanceLighting::Probe` index.
pub struct H4ObjectLighting {
    pub lights: Vec<H4PassLight>,
    pub sharpen_falloff: Option<MaterialTexture>,
    /// Per placed object, by the same index as `lights`: its change colours
    /// and how many it has ([`level_object_change_colors`]).
    pub change_colors: Vec<([[f32; 3]; 4], u8)>,
    /// What each object's dynamic-cubemap samplers bind.
    pub dynamic_cubemaps: H4DynamicCubemaps,
}

/// The cube a Halo 4 / H2AMP object's dynamic-cubemap sampler binds
/// ([`H4_DYNAMIC_CUBEMAP`]; MCC H2A sapien.exe `sub_140C259C0`, the 360
/// debug build's `MaterialSubmitDynamicCubemap`): image `index` of the
/// `bsp specific cubemap` (scenario `structure bsps` element +72, its index
/// read at +84) of the BSP of the object's cluster. The index is the
/// object's `c_dynamic_cubemap_sample`: the nearest entry of its cluster's
/// `cluster cubemaps` list, 0 when the list is empty (no H2AMP scenario has
/// `cubemaps`, and no kit sbsp a cluster list). No cluster, no bitmap, or
/// an index past the bitmap's images: nothing (the material's own bitmap
/// stays bound).
#[derive(Debug, Clone, Default)]
pub struct H4DynamicCubemaps {
    pub cubemaps: Halo3Cubemaps,
    /// Where the cubes are read from.
    pub source: Option<LevelSource>,
}

impl H4DynamicCubemaps {
    /// `level`'s BSP cubemaps with their image counts read; warnings for
    /// those that would not read.
    pub fn load(level: &Level, source: &LevelSource, provider: &BackendTags) -> (Self, Vec<String>) {
        let mut cubemaps = Halo3Cubemaps::new(level);
        let warnings = cubemaps.read_image_counts(provider);
        (Self { cubemaps, source: Some(source.clone()) }, warnings)
    }

    /// The cube `instance` binds, if any (see the type).
    pub fn texture(&self, instance: Option<&Instance>) -> Option<MaterialTexture> {
        let instance = instance?;
        let (bsp, _) = instance.cluster?;
        let choice = self.cubemaps.resolve(bsp, Some(instance.cubemap.unwrap_or(0)));
        if choice == CubemapChoice::Default {
            return None;
        }
        let source = self.source.as_ref()?;
        Some(MaterialTexture {
            key: blam_render::cubemaps::cubemap::cubemap_texture_key(&source.tags_root, &choice),
            sampler: cubemap_sampler(),
            source: Arc::new(CubemapSource { tags_root: source.tags_root.clone(), game: source.game, definitions_root: source.definitions_root.clone(), choice }),
        })
    }
}

/// Per placed object (by [`Halo3LevelObjects::objects`] index, as
/// [`level_object_lights`]): its change colours as B-7 resolves them, and its
/// definition's change colour count (at most 4).
///
/// For example, ca_relic's spawn points (`objects\multi\spawning\*.scenery`)
/// have one change colour. Its only weighted initial permutation is blue,
/// which their `srf_constant_change_color` materials read as primary_cc:
/// Sapien draws them blue.
pub fn level_object_change_colors(objects: &Halo3LevelObjects) -> Vec<([[f32; 3]; 4], u8)> {
    (0..objects.objects.len())
        .map(|index| {
            let count = objects.definition_of(index).map_or(0, |definition| definition.change_colors.len().min(4) as u8);
            (objects.objects[index].change_colors, count)
        })
        .collect()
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
        match name.strip_suffix("_texture").unwrap_or(name) {
            "ps_view_shadow_mask" => Some(MaterialTexture::frame(SHADOW_MASK_TARGET, SamplerState::point_clamp())),
            "ps_lightmap_sharpen_falloff" => self.sharpen_falloff.clone(),
            H4_DYNAMIC_CUBEMAP => self.dynamic_cubemaps.texture(instance),
            _ => None,
        }
    }

    fn object_change_colors(&self, instance: Option<&Instance>) -> Option<([[f32; 3]; 4], u8)> {
        match instance.map(|instance| instance.lighting) {
            Some(InstanceLighting::Probe(index)) => self.change_colors.get(index as usize).copied(),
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
    models: HashMap<String, Option<Arc<LoadedRenderModel>>>,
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

    /// Every material built poses the level's turning devices per draw.
    pub fn set_device_animations(&self, devices: &blam_render::render::render_objects::DeviceAnimations) {
        for (_, _, material) in self.materials.values().flatten() {
            material.set_device_animations(Arc::clone(devices));
        }
    }

    /// Every material built reads the level's objects' function values
    /// (`H4Material::set_level_objects`).
    pub fn set_level_objects(&self, objects: &Arc<[blam_render::render_methods::render_method_submit::Halo3LevelObjectState]>) {
        for (_, _, material) in self.materials.values().flatten() {
            material.set_level_objects(Arc::clone(objects));
        }
    }

    /// Every material built moves the camera-attached sky instances of
    /// `follow` with the camera.
    pub fn set_sky_follow(&self, follow: &Arc<blam_render::render_methods::render_method_submit_reach::SkyFollow>) {
        for (_, _, material) in self.materials.values().flatten() {
            material.set_sky_follow(Arc::clone(follow));
        }
    }

    /// Materials built (and those that failed).
    pub fn counts(&self) -> (usize, usize) {
        let built = self.materials.values().filter(|m| m.is_some()).count();
        (built, self.materials.len() - built)
    }

    fn model(&mut self, path: &str) -> Result<Arc<LoadedRenderModel>, String> {
        if let Some(known) = self.models.get(path) {
            return known.clone().ok_or_else(|| "did not load (noted at its first build)".to_owned());
        }
        let loaded = self.load_model(path);
        self.models.insert(path.to_owned(), loaded.as_ref().ok().cloned());
        loaded
    }

    fn load_model(&mut self, path: &str) -> Result<Arc<LoadedRenderModel>, String> {
        // A placed object's cloth, as a model of its own (`effects::cloth`).
        if let Some((group, object)) = blam_render::objects::cloth::cloth_object_of(path) {
            return blam_render::objects::cloth::load_cloth_preview(self.source, crate::app::model_preview::next::games::halo4::engine_game(self.source.game()), group, object).map(Arc::new);
        }
        let root = self.source.loose_root().ok_or("only a loose kit's objects are read")?;
        use crate::core::format::TagNameIndexExt as _;
        if self.names.is_none() {
            let definitions = self.source.definitions_root().ok_or("the source names no definitions")?;
            let names = crate::core::format::TagNameIndex::load_game(definitions, crate::app::model_preview::next::games::halo4::engine_game(self.source.game())).map_err(|error| error.to_string())?;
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
        Ok(data.object.model)
    }

    fn build_materials(&mut self, scene: &mut Scene, preview: &LoadedRenderModel, wanted: &[usize]) {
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
        let subset: Vec<RenderModelMaterial> = fresh.iter().map(|&index| preview.materials[index].clone()).collect();
        let textures = crate::app::model_preview::materials::resolve_model_textures_with(&self.resolve_reader, &mut self.resolve_caches, &subset);
        for (material, resolved) in subset.iter().zip(&textures) {
            let takes = resolved.gen3.as_ref().is_some_and(|gen3| blam_sim::render::render_shield_reach::draws_shield(resolved.shield_only, resolved.never_shield, gen3.decal));
            self.takes_shield.insert(material.shader_path.clone(), takes);
            let made = resolved.gen3.clone().ok_or_else(|| resolved.error.clone().unwrap_or_else(|| "no Halo 4 material".to_owned())).and_then(|gen3| {
                let tag = self.resolve_reader.load(&material.shader_path, "material", *b"mat ").map_err(|error| error.to_string())?;
                let shader = blam_tags::material::Material::from_tag(&tag).shader;
                let shaders = &mut *self.shaders;
                let mut wanted = object_level_entries(gen3.blend, &mut |technique| shaders.has_technique(&shader, technique));
                if self.spotlight && gen3.blend == Gen3Blend::Opaque && shaders.has_technique(&shader, "midnight_spotlight") {
                    wanted.push((super::materials::SPOTLIGHT, "midnight_spotlight"));
                }
                // The shader's own alpha-tested shadow pass, where it has one.
                H4Material::with_entries(shaders, &shader, gen3, &wanted, &[H4Vertex::Skinned], DepthConvention::Direct, false)
                    .map(|made| made.with_shadow_generate(shaders, &shader, DepthConvention::Direct))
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
    ) -> Result<blam_render::render::render_objects_reach::ShieldSource, String> {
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
            preview.batches.iter().filter(|batch| matches!(batch.layer, RenderModelLayer::Render) && drawn(&batch.region_name, &batch.permutation_name)).collect();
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
        Ok(blam_render::render::render_objects_reach::ShieldSource { vertices, indices: preview.indices.clone(), parts, bounds: Aabb { min, max } })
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
            preview.batches.iter().filter(|batch| matches!(batch.layer, RenderModelLayer::Render) && drawn(&batch.region_name, &batch.permutation_name)).collect();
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
            // Position w: the raw vertex colour's red; TEXCOORD5: the raw
            // second UV (`h4_vertex_extra`).
            let extra = |i: usize| split.origins.get(i).map_or(H4VertexExtra::NONE, |&o| h4_vertex_extra(&preview, o as usize));
            (h4_skinned_vertices_with(&split.vertices, &extra, spare)?, split.indices, split.parts)
        } else {
            (h4_skinned_vertices_with(source_vertices, &|i| h4_vertex_extra(&preview, i), spare)?, preview.indices.clone(), parts)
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
    use blam_render::render::render_instance::DrawableTags;
    use blam_render::render::render_mesh::MeshId;
    use blam_render::render::render_instance::PickId;

    fn instance(lighting: InstanceLighting) -> Instance {
        Instance {
            mesh: MeshId(0),
            transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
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
    /// differs from it), the sky its template's default lobes.
    #[test]
    fn object_draws_read_their_probe() {
        // A probe whose SH is only a DC term: rows 0–2's w carry fC0·c0.
        let mut sh = [[0.0f32; 9]; 3];
        sh[0][0] = 1.0;
        let packed = halo4_pack_sh_constants(&sh, Some([0.0, 0.0, 1.0]), 0.5);
        let lit = H4PassLight { vmf: [[0.5; 4]; 4], sh: packed, sun: Some(([0.0, 0.0, -1.0], [2.0, 2.0, 2.0])), minimum_direct: 0.3 };
        let lighting = H4ObjectLighting { lights: vec![lit, H4PassLight::sky()], sharpen_falloff: None, change_colors: Vec::new(), dynamic_cubemaps: H4DynamicCubemaps::default() };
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
        assert_eq!(lighting.global("ps_lighting_constants", &view, Some(&sky)), Some(Gen3Value::FloatArray(DEFAULT_LIGHTING.to_vec())));
        assert_ne!(DEFAULT_LIGHTING, blam_sim::scenario::scenario_lightmap_halo4::CLEARED_VMF, "control: the template's lobes are not the cleared sample's");
        for unlit in [&none, &past] {
            assert_eq!(lighting.global("ps_lighting_constants", &view, Some(unlit)), Some(Gen3Value::FloatArray(H4_DEFAULT_VMF.to_vec())));
            assert_eq!(lighting.global("ps_boolean_using_floating_sun", &view, Some(unlit)), Some(Gen3Value::Integer(0)));
        }
        assert_ne!(lighting.global("ps_lighting_constants", &view, Some(&a)), lighting.global("ps_lighting_constants", &view, Some(&none)));
        assert!(lighting.texture("ps_view_shadow_mask", Some(&a)).is_some_and(|t| t.frame_target() == Some(SHADOW_MASK_TARGET)));
    }

    /// A placed object's draw reads its own change colours and count.
    /// The control is a draw with no object (no probe) and one past the
    /// table: both stay unanswered, so `draw_values` keeps white and a count of 0.
    #[test]
    fn object_draws_read_their_change_colors() {
        let blue = [[0.095, 0.216, 0.527], [1.0; 3], [1.0; 3], [1.0; 3]];
        let lighting = H4ObjectLighting { lights: vec![H4PassLight::DEFAULT], sharpen_falloff: None, change_colors: vec![(blue, 1)], dynamic_cubemaps: H4DynamicCubemaps::default() };
        let (a, none, past) = (instance(InstanceLighting::Probe(0)), instance(InstanceLighting::None), instance(InstanceLighting::Probe(9)));
        assert_eq!(lighting.object_change_colors(Some(&a)), Some((blue, 1)));
        assert_eq!(lighting.object_change_colors(Some(&none)), None);
        assert_eq!(lighting.object_change_colors(Some(&past)), None);
        assert_eq!(lighting.object_change_colors(None), None);
    }

    /// Diagnostic for the over-lit H2AMP vehicles: ca_relic's scorpion and
    /// warthog, the rule that lit each (`Halo4LightingSource`), its sample,
    /// and the lobes and SH it binds. It prints only.
    #[test]
    fn h2amp_relic_vehicle_lighting_sources() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo4::Halo4ObjectLightingSampler;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        if !tags.join("levels/sway/ca_relic/ca_relic.scenario").exists() {
            eprintln!("BLAM_TEST_H2AEK unset, skipped");
            return;
        }
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2Amp, &crate::core::bundled::locate_definitions_root());
        let level = level_load(&provider, "levels\\sway\\ca_relic\\ca_relic", None, &CreationOptions::default()).expect("ca_relic loads");
        let sampler = Halo4ObjectLightingSampler::load(&level, &provider);
        for (created, object) in level.objects.iter().enumerate() {
            let Some(p) = level.scenario.placements.get(object.placement as usize) else { continue };
            let Some(definition) = &p.definition else { continue };
            if !(definition.path.contains("scorpion") || definition.path.contains("warthog")) {
                continue;
            }
            let Some(light) = sampler.sample(&level, created as u32) else { continue };
            let s = light.sample.as_ref();
            println!(
                "vehicle {} at ({:.2}, {:.2}, {:.2}): source {:?}; sample at {:?} normal {:?} pure probe {:?} bsp {:?}; vmf {:?}; sh dc {:?}",
                definition.path,
                p.position.x,
                p.position.y,
                p.position.z,
                light.source,
                s.map(|s| (s.position.x, s.position.y, s.position.z)),
                s.map(|s| s.normal),
                s.map(|s| s.pure_air_probe),
                s.and_then(|s| s.bsp),
                light.vmf,
                light.sh.map(|c| c[0]),
            );
        }
    }

    /// H2AMP's `initial_spawn_point` (the user's ca_relic shore, which
    /// Sapien draws blue): one change colour, whose only weighted initial
    /// permutation is blue. It reaches `ps_material_object_parameters[0]`
    /// as blue with w 1. The control is the second slot, which the object
    /// lacks: white with w 0.
    #[test]
    fn h2amp_spawn_points_take_their_blue_change_color() {
        use crate::app::model_preview::h4::materials::submit::object_parameters;
        use blam_sim::objects::object_change_colors::definition_change_colors;
        use blam_sim::objects::object_definitions::halo3_object_definition;
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2Amp) else { return };
        let provider = crate::core::source::store::source_tags(source, GameId::Halo2Amp, &crate::core::bundled::locate_definitions_root());
        let reference = blam_sim::tag_files::TagRef { group: "scenery".into(), path: "objects\\multi\\spawning\\initial_spawn_point".into() };
        let (definition, _) = halo3_object_definition(&provider, &reference, &mut Vec::new()).expect("the spawn point reads");
        assert_eq!(definition.change_colors.len(), 1);
        let colors = definition_change_colors(Some(&definition), "", None);
        let blue = [0.095_307_47, 0.215_860_5, 0.527_115_1];
        assert!(colors[0].iter().zip(blue).all(|(a, b)| (a - b).abs() < 1e-4), "primary {:?}", colors[0]);
        let parameters = object_parameters(colors, definition.change_colors.len() as u8);
        assert!(parameters[0][2] > parameters[0][0] * 4.0 && parameters[0][3] == 1.0, "blue, counted: {:?}", parameters[0]);
        assert_eq!(parameters[1], [1.0, 1.0, 1.0, 0.0], "control: an absent slot stays white, uncounted");
        assert_eq!(object_parameters(colors, 0)[0], [1.0, 1.0, 1.0, 0.0], "control: uncounted, as the level drew it before");
    }

    /// The pass's `ps_lightmap_sharpen_falloff_texture` binds the
    /// rasterizer's falloff bitmap (F18: matched whole it fell to the solid
    /// stand-in); the mask answers by either spelling. The control: a name
    /// the objects bind nothing for stays unanswered.
    #[test]
    fn object_textures_answer_the_translated_names() {
        let falloff = MaterialTexture::frame(SHADOW_MASK_TARGET, SamplerState::point_clamp());
        let lighting = H4ObjectLighting { lights: Vec::new(), sharpen_falloff: Some(falloff.clone()), change_colors: Vec::new(), dynamic_cubemaps: H4DynamicCubemaps::default() };
        let a = instance(InstanceLighting::Probe(0));
        assert_eq!(lighting.texture("ps_lightmap_sharpen_falloff_texture", Some(&a)).map(|t| t.key), Some(falloff.key));
        assert!(lighting.texture("ps_view_shadow_mask_texture", Some(&a)).is_some_and(|t| t.frame_target() == Some(SHADOW_MASK_TARGET)));
        assert!(lighting.texture("ps_bsp_lightprobe_hdr_color_texture", Some(&a)).is_none());
    }

    /// An object binds image `cubemap` (0 without a sample) of its cluster's
    /// BSP's `bsp specific cubemap`. The controls: no cluster, a BSP without
    /// a cubemap, and an index past the bitmap's images bind nothing.
    #[test]
    fn objects_bind_their_bsps_cubemap() {
        use blam_sim::cubemaps::cubemap::BspCubemaps;
        use blam_sim::tag_files::TagRef;
        let source = LevelSource { tags_root: "/h2a/tags".into(), game: blam_tags::game::GameId::Halo2Amp, definitions_root: "/defs".into(), kit_root: None };
        let cube = TagRef { group: "bitmap".into(), path: "levels\\sway\\ca_relic\\textures\\ca_relic_cubemap".into() };
        let cubemaps = H4DynamicCubemaps {
            cubemaps: Halo3Cubemaps { bsps: vec![BspCubemaps { bsp: 0, bitmap: Some(cube.clone()), images: Some(1) }, BspCubemaps { bsp: 1, bitmap: None, images: None }] },
            source: Some(source.clone()),
        };
        let at = |cluster: Option<(u8, u16)>, cubemap: Option<u16>| Instance { cluster, cubemap, ..instance(InstanceLighting::Probe(0)) };
        let bound = cubemaps.texture(Some(&at(Some((0, 1)), None))).expect("the BSP's cube");
        assert_eq!(bound.key, blam_render::cubemaps::cubemap::cubemap_texture_key(&source.tags_root, &CubemapChoice::Bitmap { path: cube.path, image: 0 }));
        assert_eq!(bound.sampler, cubemap_sampler());
        assert!(cubemaps.texture(Some(&at(None, None))).is_none(), "control: no cluster");
        assert!(cubemaps.texture(Some(&at(Some((1, 0)), None))).is_none(), "control: a BSP without a cubemap");
        assert!(cubemaps.texture(Some(&at(Some((0, 1)), Some(1)))).is_none(), "control: past the bitmap's one image");
        assert!(cubemaps.texture(None).is_none());
        let lighting = H4ObjectLighting { lights: Vec::new(), sharpen_falloff: None, change_colors: Vec::new(), dynamic_cubemaps: cubemaps };
        assert_eq!(lighting.texture(H4_DYNAMIC_CUBEMAP, Some(&at(Some((0, 1)), None))).map(|t| t.key), Some(bound.key));
    }

    /// F15 H2A-VEH: ca_relic's scorpion from the user's Sapien camera (shot
    /// 428, camera (36.21, −0.70, −0.46)). There its hull reads 45–51 in
    /// luma beside ground at 48–59: a ratio of 0.8–1.0. Its `srf_pbr`
    /// reflection now takes the BSP's cube, so the ratio must stay under 1.5.
    /// The control is the same pixels with the material's own
    /// `sk_test_cubemap` bound (near white, alpha 1, so ×11): it must sit
    /// clearly above Sapien's band, over the same 1.5.
    #[cfg(target_os = "macos")]
    #[test]
    fn h2amp_relic_scorpion_is_lit_like_sapien() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
        use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame};
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_render::render::render::LevelMoment;
        use blam_render::render::render::advance_level;
        use blam_render::render::render::draw_until_ready;
        use blam_render::render::render::scene_at;
        use blam_render::render::render_visibility::visible_level;
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::core::game::GameId;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        const SIZE: [u32; 2] = [1476, 946];
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        if !tags.join("levels/sway/ca_relic/ca_relic.scenario").exists() {
            eprintln!("BLAM_TEST_H2AEK unset, skipped");
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("h2amp_relic_scorpion_is_lit_like_sapien") else { return };
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\sway\\ca_relic\\ca_relic".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("ca_relic loads");
        let mut camera = loaded.start_camera();
        (camera.position.x, camera.position.y, camera.position.z) = (36.21, -0.70, -0.46);
        (camera.yaw, camera.pitch) = (-0.12, -0.30);
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::Halo2Amp), None, SIZE);
        let shoot = |own: bool| -> Vec<u8> {
            super::super::materials::OWN_REFLECTION.with(|c| c.set(own));
            // Fresh caches: no bind group of the other binding is kept.
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let mut state = CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut state);
            advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
            let timed = scene_at(&loaded.scene.scene, 0.0);
            let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
            let targets = SceneTargets::new(gpu, SIZE);
            let stats = draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &camera.view(SIZE), &targets);
            super::super::materials::OWN_REFLECTION.with(|c| c.set(false));
            assert_eq!(stats.draws_waiting, 0, "the frame drew whole");
            read_back_rgba8(gpu, &targets.ldr)
        };
        // Mean of the RGB over 17×17 patches: the hull's deck and treads,
        // and the ground right of the tank.
        let luma = |picture: &[u8], patches: &[(u32, u32)]| -> f32 {
            let mut sum = 0.0;
            let mut n = 0.0;
            for &(cx, cy) in patches {
                for y in cy - 8..=cy + 8 {
                    for x in cx - 8..=cx + 8 {
                        let at = ((y * SIZE[0] + x) * 4) as usize;
                        sum += picture[at..at + 3].iter().map(|&c| f32::from(c)).sum::<f32>() / 3.0;
                        n += 1.0;
                    }
                }
            }
            sum / n
        };
        let hull = [(550, 630), (650, 680), (560, 560)];
        let ground = [(1200, 700), (1300, 820), (1150, 880)];
        let fixed = shoot(false);
        let own = shoot(true);
        let ratio = |picture: &[u8]| luma(picture, &hull) / luma(picture, &ground);
        println!("hull/ground: BSP cube {:.2} (hull {:.1}), own cube {:.2} (hull {:.1})", ratio(&fixed), luma(&fixed, &hull), ratio(&own), luma(&own, &hull));
        assert!(ratio(&fixed) < 1.5, "the scorpion is lit as Sapien lights it: {:.2}", ratio(&fixed));
        assert!(ratio(&own) > 1.5, "control: the test cube floods it white: {:.2}", ratio(&own));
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
