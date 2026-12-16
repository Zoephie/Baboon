//! Halo CE's dynamic lights in a level: the `light` attachments of placed
//! objects whose tag is `dynamic`, as point lights on objects and as the
//! structure's diffuse light pass (pass 8). Package W10b.
//!
//! The game (MCC `haloce_mcc_tag_test.exe`):
//!
//! - **Where a light is** (`light_new` / `light_reconnect_to_map`, 2-ce §6.3):
//!   at the first slot of its attachment's marker on the object
//!   (`object_get_marker_by_name`, the origin when the name finds none),
//!   pointing along the marker's forward with its up.
//! - **Its value**: the object's output its attachment's `primary scale`
//!   names (1 with none); colour `rgb_colors_interpolate_and_scale` of the
//!   tag's bounds by the attachment's change colour; radius `radius ×
//!   lerp(radius modifier)` (`lights_preprocess_scene` MCC `0x7FB590`).
//! - **Objects** (`find_point_lights_for_object_in_cluster` MCC `0x7F94E0`,
//!   2-ce §2.7): the two lights reaching the object's sphere (`d < radius +
//!   object radius`) with the best `brightness(colour) × (1 − d²/r²)`,
//!   skipping its own under `don't light own object`; c15–c20 of the model
//!   stages ([`ce_object_point_lights`](blam_sim::objects::lights_halo1::dynamic_light::ce_object_point_lights)).
//! - **Structure** (`lights_render_diffuse` MCC `0x7FC690`): per light the
//!   surfaces in its sphere ([`halo1_light_bounding_sphere`]) redrawn by
//!   `environment_diffuse_light.vsh` + `fx/env_diffuse_lights.psh`
//!   (`_rasterizer_environment_diffuse_lights_begin` `0x8484C0`, per light
//!   `0x847FA0`, per surface `0x8486F0`): texture 0 the bump map (none
//!   under `bump map is specular mask`), 1 the light's `primary cube map`
//!   (the gel), 2 `rasterizer data.distance attenuation` (border 0), 3
//!   `vector normalization`; c10–c12 the bump scale and the base map's
//!   animation, c13–c17 the light ([`halo1_diffuse_light_constants`], the gel
//!   turned by its yaw, pitch and roll functions); pixel c0 the light's
//!   colour, c1 the shader's `material color`. Blend ONE, ONE on RGB, alpha
//!   test above 0 (in the shader), depth EQUAL, not written, culled CCW.
//!
//! The specular pass (12) is `specular_lights`. Not here: lights made by
//! effects, and the cluster partition the game draws lights from
//! (every light reaches every surface in its sphere here; the game's
//! `sub_7F9760` limits it to the clusters its sphere touches, a superset of
//! what its attenuation lets show).

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::objects::lights_halo1::dynamic_light::CeDynamicLight;
use blam_sim::objects::object_attachments_halo1::{halo1_diffuse_light_constants, halo1_light_bounding_sphere};

use super::materials::{clamp_bilinear, image_texture, put, put_register, solid};
use super::receivers::{GatheredPart, gather, place};
use blam_sim::structures::structures_halo1::meets_sphere;
use super::structure::{
    CeEnvironmentLook, CeLinkedPass, CeStructureBuilder, CeStructureMaterial, STRUCTURE_CULL, TEXSCALE, UvAnimation, by_slot, normalization, put_component,
    put_view, structure_layout, texture_or, wrap,
};
use blam_sim::tag_files::tag_options_halo1::CeOption;
use blam_sim::bitmaps::bitmap_images::Image;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::decode_game_image;
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CompareKey};
use crate::app::model_preview::next::gpu::{Filter, PassState, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::{DrawContext, DrawableTags, EntryName, MaterialEntry, MaterialId, MaterialPasses, PassRef, Scene, VertexKind};
use blam_shade::interface::TextureKind as InterfaceTextureKind;
use blam_tags::bitmap::SamplerKind;

/// The dynamic lights' diffuse pass on structure (pass 8).
pub const LIGHT_DIFFUSE: EntryName = EntryName("ce dynamic light diffuse");
/// The structure triangles a light redraws: drawn only by the light stage.
pub const LIGHT_RECEIVER: DrawableTags = DrawableTags::LIGHT_VOLUME;
/// Their pick kind (as Halo 3's light volumes).
pub const LIGHT_PICK_KIND: u8 = 12;

const DIFFUSE_LIGHT_VERTEX: &str = "environment_diffuse_light.vsh";
const DIFFUSE_LIGHT_PIXEL: &str = "env_diffuse_lights.psh";
/// `FAKELIGHT_OFFSET`: c13–c17.
const LIGHT_REGISTERS: u32 = 13;

/// The diffuse pass's state (`0x8484C0`): ONE, ONE on RGB, depth EQUAL and
/// not written, culled CCW (D3D's winding under the y turn).
pub fn diffuse_light_state() -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    let rgb = (wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE).bits() as u8;
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: add, alpha: add })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Equal),
        write_mask: [rgb; 4],
        cull: STRUCTURE_CULL,
        ..PassState::opaque()
    }
}

/// One light's diffuse pass over one environment's triangles.
pub(in crate::app::model_preview) struct CeLightReceiverMaterial {
    linked: Arc<CeLinkedPass>,
    pass: PassRef,
    textures: Vec<MaterialTexture>,
    block: Vec<u8>,
    animation: [UvAnimation; 2],
    material_color: [f32; 3],
    pub light: Arc<CeDynamicLight>,
}

impl CeLightReceiverMaterial {
    fn new(linked: Arc<CeLinkedPass>, look: &CeEnvironmentLook, light: Arc<CeDynamicLight>, attenuation: Option<&Arc<Image>>) -> Self {
        let border = SamplerState { address: [wgpu::AddressMode::ClampToBorder; 3], filter: Filter::Bilinear, anisotropy: 1, border: Some([0.0; 4]), lod: [None; 2] };
        let units = vec![
            texture_or(look.bump.as_ref(), wrap(Filter::Trilinear, 1), [128, 128, 255, 255]),
            match &light.look.gel {
                Some(gel) => MaterialTexture { sampler: clamp_bilinear(), ..image_texture(gel) },
                None => solid(InterfaceTextureKind::Cube, Some([255; 4])),
            },
            match attenuation {
                Some(image) => MaterialTexture { sampler: border, ..image_texture(image) },
                None => solid(InterfaceTextureKind::D3, Some([0, 0, 0, 255])),
            },
            normalization(),
        ];
        let textures = by_slot(&linked.interface, &units);
        let mut block = vec![0u8; linked.block.size as usize];
        // c10 (`0x8486F0`): the bump scale, then the base rows (offsets per draw).
        put(&mut block, &linked.block, "c", TEXSCALE, &[look.bump_scale, look.bump_scale, 1.0, 1.0]);
        put(&mut block, &linked.block, "c", TEXSCALE + 1, &[1.0, 0.0, 0.0, 0.0]);
        put(&mut block, &linked.block, "c", TEXSCALE + 2, &[0.0, 1.0, 0.0, 0.0]);
        let pass = PassRef {
            vertex: linked.vertex.id(),
            fragment: Some(linked.pixel.id()),
            layout: structure_layout().id(),
            interface: Some(linked.interface.clone()),
            state: diffuse_light_state(),
        };
        Self { linked, pass, textures, block, animation: look.animation, material_color: look.material_color, light }
    }

    /// The block one draw writes at scene time `time` for `view`.
    fn block_at(&self, view: &blam_sim::render::render_view::View, time: f32) -> Vec<u8> {
        let mut bytes = self.block.clone();
        let block = &self.linked.block;
        put_view(&mut bytes, block, view);
        let [u, v] = self.animation.map(|a| a.offset(time));
        put_component(&mut bytes, block, TEXSCALE + 1, 3, u);
        put_component(&mut bytes, block, TEXSCALE + 2, 3, v);
        let light = &self.light;
        let radius = light.radius(time);
        // A light with no radius this frame lights nothing: black, which the
        // pass's alpha test drops.
        let color = if radius > 0.0 { light.color(time) } else { [0.0; 3] };
        let constants = halo1_diffuse_light_constants(light.position, radius.max(1e-4), &light.gel_basis(time));
        for (k, row) in constants.iter().enumerate() {
            put(&mut bytes, block, "c", LIGHT_REGISTERS + k as u32, row);
        }
        let shader = &self.linked.pixel_shader;
        let [r, g, b] = color;
        let [mr, mg, mb] = self.material_color;
        for (name, value) in [("c0", [r, g, b, 1.0]), ("c1", [mr, mg, mb, 1.0])] {
            if let Some(register) = shader.register(name) {
                put_register(&mut bytes, block, register, value);
            }
        }
        bytes
    }
}

impl MaterialPasses for CeLightReceiverMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == LIGHT_DIFFUSE).then(|| self.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == LIGHT_DIFFUSE { self.textures.clone() } else { Vec::new() }
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        (entry == LIGHT_DIFFUSE).then(|| self.block_at(draw.view, draw.scene.constants.view.time))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.linked.vertex, &self.linked.pixel].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// `globals\globals`' `rasterizer data` texture `name`, decoded as `kind`.
pub(super) fn rasterizer_data_map(reader: &TagReader, name: &str, kind: SamplerKind) -> Result<Arc<Image>, String> {
    let globals = reader.load("globals\\globals", "globals", *b"matg").map_err(|error| error.to_string())?;
    let data = blam_sim::tag_files::tag_fields::elements(globals.root(), "rasterizer data");
    let first = data.first().ok_or("globals has no rasterizer data")?;
    let path = first.read_tag_ref_path(name).filter(|path| !path.is_empty()).ok_or_else(|| format!("rasterizer data has no {name}"))?;
    decode_game_image(reader, &path, kind, 0).ok_or_else(|| format!("{path} did not decode"))
}

/// The lights' structure receivers, placed.
#[derive(Default)]
pub(in crate::app::model_preview) struct CeLightReceivers {
    /// The receiver instances, drawn by the light stage.
    pub instances: Vec<u32>,
    /// Per light: how many structure triangles it redraws.
    pub triangles: Vec<usize>,
    /// Per light: its receiver instances (one per cluster mesh it reaches).
    pub per_light: Vec<Vec<u32>>,
    pub notes: Vec<String>,
}

/// Every light's receivers into `scene` (module doc): per light, the
/// opaque structure triangles in its sphere at its largest radius, one
/// receiver material per (light, environment).
pub(in crate::app::model_preview) fn ce_place_light_receivers(
    builder: &mut CeStructureBuilder,
    part_scene: &mut Scene,
    structure_ids: &HashMap<u32, usize>,
    structure: &[Arc<CeStructureMaterial>],
    structure_instances: u32,
    lights: &[Arc<CeDynamicLight>],
) -> CeLightReceivers {
    let mut out = CeLightReceivers::default();
    if lights.is_empty() {
        return out;
    }
    let linked = match builder.shaders.pass(DIFFUSE_LIGHT_VERTEX, DIFFUSE_LIGHT_PIXEL) {
        Ok(linked) => linked,
        Err(why) => {
            out.notes.push(format!("dynamic lights: {why}"));
            return out;
        }
    };
    let attenuation = match rasterizer_data_map(&builder.reader, "distance attenuation", SamplerKind::Volume) {
        Ok(image) => Some(image),
        Err(why) => {
            out.notes.push(format!("dynamic lights: {why}"));
            None
        }
    };
    for light in lights {
        let mut placed: Vec<(GatheredPart, MaterialId)> = Vec::new();
        let (center, radius) = halo1_light_bounding_sphere(light.position, light.forward, light.reach(), &light.definition);
        let gathered = gather(part_scene, structure_instances, |corners| meets_sphere(corners, center, radius));
        out.triangles.push(gathered.iter().map(|g| g.indices.len() / 3).sum());
        for g in gathered {
            let Some(look) = structure_ids.get(&g.material.0).and_then(|&index| structure.get(index)).map(|m| &m.look) else { continue };
            let material = Arc::new(CeLightReceiverMaterial::new(Arc::clone(&linked), look, Arc::clone(light), attenuation.as_ref()));
            let id = MaterialId(part_scene.materials.len() as u32);
            part_scene.materials.push(MaterialEntry { passes: material });
            placed.push((g, id));
        }
        let instances = place(part_scene, placed, LIGHT_RECEIVER, LIGHT_PICK_KIND);
        out.instances.extend_from_slice(&instances);
        out.per_light.push(instances);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the CE kit: the diffuse light pair (`environment_diffuse_light.vsh`
    /// and `env_diffuse_lights.psh`) translates, links and validates in naga.
    /// The psh multiplies a `float3` by a `float4` inside `saturate`
    /// (`saturate((t1.rgb) * (t2))`), which HLSL cuts down and GLSL refuses:
    /// stretch 5's level frames failed every pipeline on it.
    #[test]
    fn the_diffuse_light_stages_validate_in_naga() {
        use crate::app::model_preview::next::cache::shaders::StageSource;
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::HaloCe) else {
            eprintln!("the_diffuse_light_stages_validate_in_naga: kit skipped (no Halo CE kit)");
            return;
        };
        let mut builder = CeStructureBuilder::new(&source).expect("a loose kit");
        let linked = builder.shaders.pass(DIFFUSE_LIGHT_VERTEX, DIFFUSE_LIGHT_PIXEL).expect("the diffuse light pair links");
        for (stage, kind) in [(&linked.vertex, Stage::Vertex), (&linked.pixel, Stage::Pixel)] {
            let StageSource::Glsl { source, .. } = &stage.source else { panic!("GLSL stages") };
            if let Err(why) = naga_check(source, kind) {
                panic!("{why}\n{source}");
            }
        }
        let registers: Vec<_> = ["c0", "c1"].into_iter().filter(|name| linked.pixel_shader.register(name).is_some()).collect();
        eprintln!("NOTE diffuse light block: {:?}; pixel registers {registers:?}", linked.block.members.iter().map(|m| &m.name).collect::<Vec<_>>());
        assert_eq!(registers.len(), 2, "the light's colour and the material colour reach the pixel stage");
    }
}
