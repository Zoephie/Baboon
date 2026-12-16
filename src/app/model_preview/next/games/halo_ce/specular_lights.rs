//! Halo CE's dynamic lights' specular pass on structure (pass 12), after
//! the diffuse-texture pass (10) and the decal layers primary and secondary
//! (11), before the reflections (13). Package G-CE.
//!
//! The game (MCC `haloce_mcc_tag_test.exe`, `rasterizer_dx9_environment_specular_light.c`):
//!
//! - **Which lights** (`lights_render_specular` `0x7FC880`): every dynamic
//!   light the scene kept (not black, a radius above 0) whose tag is not
//!   `no specular`, gathering the structure surfaces in its sphere
//!   ([`halo1_light_bounding_sphere`]) at its radius times the run-time
//!   scale 2 ([`HALO1_SPECULAR_RADIUS_SCALE`], light +36), redrawn through
//!   `sub_894470` (`render_structure_specular_lights`).
//! - **Per light** (`0x84D320`): its form. With no cone (`cos falloff` −1)
//!   or no cube map, the point form: vertex stage
//!   `environment_specular_light.vsh`, c13 = (position, 0.5/(2r)), c14–c17
//!   = (0, 0, 0, 1) ([`halo1_specular_light_constants`]); texture 1 the
//!   `rasterizer data` `distance attenuation` volume, border-addressed
//!   (black border); pixel entry `main_T0_P1`. Otherwise the spot form
//!   (`0x84DB20`): `environment_specular_spot_light.vsh`, c13–c17 the gel
//!   frame and the distance row ([`halo1_specular_spot_light_constants`]);
//!   texture 1 the `primary cube map` (else the secondary), clamped; entry
//!   `main_T0_P0`. The light's brightness is `real_rgb_color_brightness` of
//!   its colour.
//! - **Per surface** (`0x84D510`): skipped unless the environment's specular
//!   `brightness` (+656) and the light's brightness are above 0; effect 41
//!   `env_spec_light_bumped.psh`, or 40 `env_spec_light_flat.psh` under `bump
//!   map is specular mask` (+40 bit 1); texture 0 the `bump map` (+308, wrap),
//!   2 and 3 the `vector normalization` cube; c10 = (bump scale, bump scale,
//!   1, 1), c11 = (1, 0, 0, u), c12 = (0, 1, 0, v) (the base map's animated
//!   offsets); pixel c0 = brightness × specular brightness on every
//!   component, c1 = (`perpendicular color`, 1), c2 = (`parallel color`, 1),
//!   c3 = 4 under specular `overbright` (+636 bit 0), else 2.
//! - **State** (`0x84D940`): blend DESTALPHA, ONE on RGB only (the
//!   diffuse-texture pass left the base map's alpha in the target), alpha
//!   test above 0 (in the shader: `AlphaTest_Greater00`), depth EQUAL and not
//!   written, culled CCW.
//!
//! As the diffuse pass (`dynamic_lights`), every light reaches every surface
//! in its sphere (the game's `sub_7F9760` limits it to the clusters the
//! sphere touches); lights made by effects are not here.

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::objects::object_attachments_halo1::{
    HALO1_SPECULAR_RADIUS_SCALE, halo1_light_bounding_sphere, halo1_specular_is_point, halo1_specular_light_constants, halo1_specular_spot_light_constants,
};
use blam_sim::render::render_objects_static_lighting_halo1::brightness;

use super::dynamic_lights::{CeDynamicLight, LIGHT_PICK_KIND, LIGHT_RECEIVER, rasterizer_data_map};
use super::materials::{clamp_bilinear, image_texture, put, put_register, solid};
use super::receivers::{GatheredPart, gather, meets_sphere, place};
use super::structure::{
    CeEnvironmentLook, CeLinkedPass, CeStructureBuilder, CeStructureMaterial, STRUCTURE_CULL, TEXSCALE, UvAnimation, by_slot, normalization, put_component, put_view,
    structure_layout, texture_or, wrap,
};
use blam_sim::bitmaps::bitmap_images::Image;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_shade::interface::TextureKind as InterfaceTextureKind;
use blam_tags::bitmap::SamplerKind;

/// The dynamic lights' specular pass on structure (pass 12).
pub const LIGHT_SPECULAR: EntryName = EntryName("ce dynamic light specular");

const POINT_VERTEX: &str = "environment_specular_light.vsh";
const SPOT_VERTEX: &str = "environment_specular_spot_light.vsh";
/// Effect 41 and, under `bump map is specular mask`, 40.
const BUMPED_PIXEL: &str = "env_spec_light_bumped.psh";
const FLAT_PIXEL: &str = "env_spec_light_flat.psh";
/// The technique-0 passes `rasterizer_dx11_effect_beginpass` takes: 0 for a
/// spot light, 1 for a point light.
const SPOT_ENTRY: &str = "main_T0_P0";
const POINT_ENTRY: &str = "main_T0_P1";
/// `FAKELIGHT_OFFSET`: c13–c17.
const LIGHT_REGISTERS: u32 = 13;

/// The pass's two stages for a light form and an environment.
pub fn specular_files(spot: bool, mask: bool) -> (&'static str, &'static str, &'static str) {
    let pixel = if mask { FLAT_PIXEL } else { BUMPED_PIXEL };
    if spot { (SPOT_VERTEX, pixel, SPOT_ENTRY) } else { (POINT_VERTEX, pixel, POINT_ENTRY) }
}

/// `c_multiplier` (pixel c3): 4 under the specular `overbright` flag, else 2.
pub fn specular_multiplier(overbright: bool) -> f32 {
    if overbright { 4.0 } else { 2.0 }
}

/// `c_specular_brightness` (pixel c0) for a light of `color` and `radius`
/// this frame on an environment of specular `surface` brightness: 0 for a
/// light the scene drops (black, or no radius), which the pass's alpha test
/// then drops pixel by pixel.
pub fn specular_brightness(color: [f32; 3], radius: f32, surface: f32) -> f32 {
    if radius <= 0.0 || color == [0.0; 3] { 0.0 } else { brightness(color) * surface }
}

/// The pass's state (`0x84D940`): DESTALPHA, ONE on RGB, depth EQUAL and not
/// written, culled CCW (D3D's winding under the y turn).
pub fn specular_light_state() -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::DstAlpha, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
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

/// One light's specular pass over one environment's triangles.
pub(in crate::app::model_preview) struct CeSpecularReceiverMaterial {
    linked: Arc<CeLinkedPass>,
    pass: PassRef,
    textures: Vec<MaterialTexture>,
    block: Vec<u8>,
    animation: [UvAnimation; 2],
    /// The environment's specular `brightness`.
    surface: f32,
    spot: bool,
    pub light: Arc<CeDynamicLight>,
}

impl CeSpecularReceiverMaterial {
    fn new(linked: Arc<CeLinkedPass>, look: &CeEnvironmentLook, light: Arc<CeDynamicLight>, spot: bool, light_map: Option<&Arc<Image>>) -> Self {
        let specular = &look.specular;
        let light_unit = match (spot, light_map) {
            (true, Some(gel)) => MaterialTexture { sampler: clamp_bilinear(), ..image_texture(gel) },
            (true, None) => solid(InterfaceTextureKind::Cube, Some([255; 4])),
            (false, Some(attenuation)) => {
                let border = SamplerState { address: [wgpu::AddressMode::ClampToBorder; 3], filter: Filter::Bilinear, anisotropy: 1, border: Some([0.0; 4]), lod: [None; 2] };
                MaterialTexture { sampler: border, ..image_texture(attenuation) }
            }
            (false, None) => solid(InterfaceTextureKind::D3, Some([0, 0, 0, 255])),
        };
        let units = vec![
            // A missing bump map reads the default vector map: a flat normal.
            texture_or(specular.map.as_ref(), wrap(Filter::Trilinear, 1), [128, 128, 255, 255]),
            light_unit,
            normalization(),
            normalization(),
        ];
        let textures = by_slot(&linked.interface, &units);
        let mut block = vec![0u8; linked.block.size as usize];
        put(&mut block, &linked.block, "c", TEXSCALE, &[look.bump_scale, look.bump_scale, 1.0, 1.0]);
        put(&mut block, &linked.block, "c", TEXSCALE + 1, &[1.0, 0.0, 0.0, 0.0]);
        put(&mut block, &linked.block, "c", TEXSCALE + 2, &[0.0, 1.0, 0.0, 0.0]);
        let [pr, pg, pb] = specular.perpendicular;
        let [lr, lg, lb] = specular.parallel;
        let multiplier = specular_multiplier(specular.overbright);
        for (name, value) in [
            ("c_view_perpendicular_color", [pr, pg, pb, 1.0]),
            ("c_view_parallel_color", [lr, lg, lb, 1.0]),
            ("c_multiplier", [multiplier; 4]),
        ] {
            if let Some(register) = linked.pixel_shader.register(name) {
                put_register(&mut block, &linked.block, register, value);
            }
        }
        let pass = PassRef {
            vertex: linked.vertex.id(),
            fragment: Some(linked.pixel.id()),
            layout: structure_layout().id(),
            interface: Some(linked.interface.clone()),
            state: specular_light_state(),
        };
        Self { linked, pass, textures, block, animation: look.animation, surface: specular.brightness, spot, light }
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
        let level = specular_brightness(light.color(time), radius, self.surface);
        let radius = radius.max(1e-4);
        let constants = if self.spot {
            halo1_specular_spot_light_constants(light.position, light.forward, light.up, radius)
        } else {
            halo1_specular_light_constants(light.position, radius)
        };
        for (k, row) in constants.iter().enumerate() {
            put(&mut bytes, block, "c", LIGHT_REGISTERS + k as u32, row);
        }
        if let Some(register) = self.linked.pixel_shader.register("c_specular_brightness") {
            put_register(&mut bytes, block, register, [level; 4]);
        }
        bytes
    }
}

impl MaterialPasses for CeSpecularReceiverMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == LIGHT_SPECULAR).then(|| self.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == LIGHT_SPECULAR { self.textures.clone() } else { Vec::new() }
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        (entry == LIGHT_SPECULAR).then(|| self.block_at(draw.view, draw.scene.constants.view.time))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.linked.vertex, &self.linked.pixel].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The lights' specular receivers, placed.
#[derive(Default)]
pub(in crate::app::model_preview) struct CeSpecularReceivers {
    /// The receiver instances, drawn by the specular stage.
    pub instances: Vec<u32>,
    /// Per light (of the ones given, `no specular` ones included): how many
    /// structure triangles it redraws.
    pub triangles: Vec<usize>,
    /// Per light: its receiver instances.
    pub per_light: Vec<Vec<u32>>,
    /// Lights in the spot form.
    pub spots: usize,
    pub notes: Vec<String>,
}

/// Every light's specular receivers into `scene` (module doc): per light
/// that is not `no specular`, the opaque structure triangles in its sphere
/// at twice its largest radius whose environment has a specular brightness,
/// one receiver material per (light, environment).
pub(in crate::app::model_preview) fn ce_place_specular_receivers(
    builder: &mut CeStructureBuilder,
    part_scene: &mut Scene,
    structure_ids: &HashMap<u32, usize>,
    structure: &[Arc<CeStructureMaterial>],
    structure_instances: u32,
    lights: &[Arc<CeDynamicLight>],
) -> CeSpecularReceivers {
    let mut out = CeSpecularReceivers::default();
    if lights.is_empty() {
        return out;
    }
    let mut attenuation: Option<Option<Arc<Image>>> = None;
    for light in lights {
        if light.definition.no_specular {
            out.triangles.push(0);
            out.per_light.push(Vec::new());
            continue;
        }
        let spot = !halo1_specular_is_point(&light.definition);
        let light_map = if spot {
            let secondary = light.definition.secondary_cube_map.as_ref().filter(|r| !r.path.is_empty()).map(|r| r.path.clone());
            light.look.gel.clone().or_else(|| secondary.and_then(|path| builder.image(&path, SamplerKind::Cube, 0)))
        } else {
            attenuation
                .get_or_insert_with(|| match rasterizer_data_map(&builder.reader, "distance attenuation", SamplerKind::Volume) {
                    Ok(image) => Some(image),
                    Err(why) => {
                        out.notes.push(format!("specular lights: {why}"));
                        None
                    }
                })
                .clone()
        };
        out.spots += usize::from(spot);
        let (center, radius) = halo1_light_bounding_sphere(light.position, light.forward, HALO1_SPECULAR_RADIUS_SCALE * light.reach(), &light.definition);
        let gathered = gather(part_scene, structure_instances, |corners| meets_sphere(corners, center, radius));
        let mut placed: Vec<(GatheredPart, MaterialId)> = Vec::new();
        let mut triangles = 0;
        for g in gathered {
            let Some(look) = structure_ids.get(&g.material.0).and_then(|&index| structure.get(index)).map(|m| &m.look) else { continue };
            // `0x84D510`: an environment with no specular brightness draws nothing.
            if look.specular.brightness <= 0.0 {
                continue;
            }
            let (vertex, pixel, entry) = specular_files(spot, look.specular.mask);
            let linked = match builder.shaders.pass_entry(vertex, pixel, entry) {
                Ok(linked) => linked,
                Err(why) => {
                    let note = format!("specular lights: {why}");
                    if !out.notes.contains(&note) {
                        out.notes.push(note);
                    }
                    continue;
                }
            };
            let material = Arc::new(CeSpecularReceiverMaterial::new(linked, look, Arc::clone(light), spot, light_map.as_ref()));
            let id = MaterialId(part_scene.materials.len() as u32);
            part_scene.materials.push(MaterialEntry { passes: material });
            triangles += g.indices.len() / 3;
            placed.push((g, id));
        }
        out.triangles.push(triangles);
        let instances = place(part_scene, placed, LIGHT_RECEIVER, LIGHT_PICK_KIND);
        out.instances.extend_from_slice(&instances);
        out.per_light.push(instances);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pixel constants the game sets per surface: brightness ×
    /// specular brightness, zero for a light the scene drops (the control:
    /// the same light with a radius is lit); `c_multiplier` 4 under
    /// `overbright`, else 2; the files by form and by `bump map is specular
    /// mask` (effect 40 flat, 41 bumped, read from the effect table at MCC
    /// `0xC553D8`).
    #[test]
    fn the_specular_constants_follow_the_light_and_the_surface() {
        let white = [1.0; 3];
        assert_eq!(specular_brightness(white, 0.0, 0.5), 0.0, "no radius: dropped");
        assert_eq!(specular_brightness([0.0; 3], 3.0, 0.5), 0.0, "black: dropped");
        let lit = specular_brightness(white, 3.0, 0.5);
        assert!(lit > 0.0 && (lit - brightness(white) * 0.5).abs() < 1e-6, "{lit}");
        assert_eq!(specular_multiplier(true), 4.0);
        assert_eq!(specular_multiplier(false), 2.0);
        assert_eq!(specular_files(false, false), (POINT_VERTEX, BUMPED_PIXEL, POINT_ENTRY));
        assert_eq!(specular_files(true, true), (SPOT_VERTEX, FLAT_PIXEL, SPOT_ENTRY));
        let state = specular_light_state();
        assert!(!state.depth_write);
        assert_eq!(state.write_mask[0] & wgpu::ColorWrites::ALPHA.bits() as u8, 0, "RGB only");
    }

    /// With the CE kit: every form of the pass (point and spot, bumped and
    /// flat) translates its own entry, links and validates in naga; the
    /// point entry binds the attenuation volume at `s1`, the spot entry the
    /// gel cube, and the colour and multiplier registers reach the pixel
    /// stage. The control: the whole file, both entries kept, samples both
    /// declarations of `t1` and is refused.
    #[test]
    fn the_specular_light_stages_validate_in_naga() {
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::HaloCe) else {
            eprintln!("the_specular_light_stages_validate_in_naga: kit skipped (no Halo CE kit)");
            return;
        };
        let mut builder = CeStructureBuilder::new(&source).expect("a loose kit");
        for (spot, mask) in [(false, false), (false, true), (true, false), (true, true)] {
            let (vertex, pixel, entry) = specular_files(spot, mask);
            let linked = builder.shaders.pass_entry(vertex, pixel, entry).unwrap_or_else(|why| panic!("{vertex} + {pixel}#{entry}: {why}"));
            for (stage, kind) in [(&linked.vertex, Stage::Vertex), (&linked.pixel, Stage::Pixel)] {
                let StageSource::Glsl { source, .. } = &stage.source else { panic!("GLSL stages") };
                if let Err(why) = naga_check(source, kind) {
                    panic!("{pixel}#{entry}: {why}\n{source}");
                }
            }
            let s1 = linked.interface.textures.iter().find(|t| t.name == "s1").map(|t| t.kind);
            let wanted = if spot { InterfaceTextureKind::Cube } else { InterfaceTextureKind::D3 };
            assert_eq!(s1, Some(wanted), "{pixel}#{entry}: texture 1");
            for name in ["c_specular_brightness", "c_view_perpendicular_color", "c_view_parallel_color", "c_multiplier"] {
                assert!(linked.pixel_shader.register(name).is_some(), "{pixel}#{entry}: {name}");
            }
            eprintln!("NOTE {pixel}#{entry}: block {:?}", linked.block.members.iter().map(|m| &m.name).collect::<Vec<_>>());
        }
        let refused = builder.shaders.pass(POINT_VERTEX, BUMPED_PIXEL).map(|_| ()).unwrap_err();
        assert!(refused.contains("t1 holds"), "{refused}");
    }
}
