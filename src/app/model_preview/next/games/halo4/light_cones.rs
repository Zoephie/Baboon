//! Halo 4's light cones on the wgpu renderer: the `structure_meta` cones H4-A
//! carries at their flags (`Halo4LightCone`), each a transparent element
//! drawn with its `licn`'s material among the level's transparents.
//!
//! Read in MCC:
//! - `LightConeInstance::SubmitAll` (M `0x1403AE540`): per `scenario
//!   attached light cones` element whose flag's BSP is active (not throttled
//!   by bit 10), a transparent element at the flag's position, sphere radius
//!   `|size|`, drawn by
//! - `LightConeInstance::RenderCallback` (M `0x1403AE0F0`): intensity `I` =
//!   the element's (1 when ≤ 1e-4) × its `intensity curve` (`crvs`
//!   `function`) at the game time in seconds, range 1 (`sub_1400C94C0`,
//!   then the function's evaluate with 1.0 as its third argument);
//!   with `far fade cutoff` (`licn` +84) > 1e-4, × clamp((cutoff − |camera −
//!   flag|) / `far fade range` (+80), 0, 1); nothing when `I` ≤ 1e-4 or (flag
//!   bit 0, `disabled in split-screen`) more than one view. The material
//!   (`licn` +4, `actual material?`) on vertex type 7 (the screen vertex),
//!   entry 0, with five vectors at id 0x790000: `(flag position, 0)`,
//!   `(forward of the flag's facing, 0)`, `(I·r, I·g, I·b, a)`, `(size, 0, 0)`,
//!   `(angle fade range, angle fade cutoff)` in radians (`licn` +72, +76 ×
//!   π/180); cull mode 1; four strip vertices `(−0.5, 0 | 0, 0)`, `(0.5, 0 |
//!   1, 0)`, `(0.5, 1 | 1, 1)`, `(−0.5, 1 | 0, 1)` (position | texcoord,
//!   white).
//! - `StructureMetadata::CopyMarkers` (M `0x140162460`): `size` = (smet
//!   `width`, `length`).
//!
//! The shader (`fx/entrypoints/light_cone.fxh`, `[source]`) turns the quad to
//! face the camera about the cone's axis (`vs_position`, `vs_direction`,
//! `vs_size`), fades it by the view angle, and returns `ps_apply_exposure`
//! of its texture times the colour under the material's blend.
//!
//! The game time is the preview's clock. Not read here [deviations, named]:
//! the atmosphere fog the
//! effect constants could carry is off (`s_atmosphere_fog_enable` 0, as the
//! GL preview's effects); the depth fade reads the level's depth through
//! [`depth_constants`].

use std::sync::Arc;

use blam_sim::scenario::scenario_level_assembly_halo4::Halo4LightCone;

use super::decorators::{share_slot_samplers, translated_pass};
use super::fog::fog_layout;
use super::materials::LIT;
use super::shaders::H4Shaders;
use crate::app::model_preview::gen3::shaders::{Gen3Material};
use blam_sim::render_methods::render_method_types::{Gen3MaterialDialect, Gen3Value, Gen3Values};
use crate::app::model_preview::h4::materials::{h4_blend, resolve_h4_effect_material};
use crate::app::model_preview::h4::materials::submit::{DrawnObject, H4Draw, blend_constant};
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_render::render::views::render_player_view::constant_texture;
use blam_render::render_methods::render_method_submit::MemberValue;
use blam_render::render_methods::render_method_submit::camera_matrices;
use blam_render::render_methods::render_method_submit::material_texture;
use blam_render::render_methods::render_method_submit::pass_state;
use blam_render::render_methods::render_method_submit::sampler_groups;
use blam_render::render_methods::render_method_submit::write_member;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_sim::math::bounds::Aabb;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_mesh::SortPoint;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;
use blam_shade::interface::WgpuInterface;
use crate::core::source::TagSource;

/// The pick kind of a light cone.
pub const LIGHT_CONE_PICK_KIND: u8 = 13;

/// What a cone's `licn` gives its draw (`light_cone_struct_definition`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LightConeFades {
    /// `angle fade range`, `angle fade cutoff`, degrees.
    pub angle_range: f32,
    pub angle_cutoff: f32,
    /// `far fade range`, `far fade cutoff`, world units.
    pub far_range: f32,
    pub far_cutoff: f32,
}

/// The forward of a flag's facing (yaw, pitch, roll), as
/// `RenderCallback`'s call (M `0x1400A8660`) builds it [the body is not
/// read: the engine's yaw–pitch convention].
pub fn cone_forward(facing: [f32; 3]) -> [f32; 3] {
    let [yaw, pitch, _] = facing;
    [yaw.cos() * pitch.cos(), yaw.sin() * pitch.cos(), pitch.sin()]
}

/// `I` for a camera `distance` from the flag (module doc), `curve` the
/// intensity curve's value (1 without one); at or under 1e-4 the cone draws
/// nothing.
pub fn cone_intensity(intensity: f32, curve: f32, fades: &LightConeFades, distance: f32) -> f32 {
    let mut i = (if intensity <= 1e-4 { 1.0 } else { intensity }) * curve;
    if fades.far_cutoff > 1e-4 {
        i *= ((fades.far_cutoff - distance) / fades.far_range).clamp(0.0, 1.0);
    }
    i
}

/// The five vectors at id 0x790000 for `cone` seen from `eye`; `None` when
/// it draws nothing.
pub fn cone_constants(cone: &Halo4LightCone, curve: f32, fades: &LightConeFades, eye: [f32; 3]) -> Option<[[f32; 4]; 5]> {
    let [x, y, z] = cone.position;
    let distance = ((eye[0] - x).powi(2) + (eye[1] - y).powi(2) + (eye[2] - z).powi(2)).sqrt();
    let i = cone_intensity(cone.intensity, curve, fades, distance);
    if i <= 1e-4 {
        return None;
    }
    let [a, r, g, b] = cone.color;
    let f = cone_forward(cone.facing);
    let radians = std::f32::consts::PI / 180.0;
    Some([
        [x, y, z, 0.0],
        [f[0], f[1], f[2], 0.0],
        [i * r, i * g, i * b, a],
        [cone.width, cone.length, 0.0, 0.0],
        [fades.angle_range * radians, fades.angle_cutoff * radians, 0.0, 0.0],
    ])
}

/// `psDepthConstants` for `view`: `ComputeDepthFade` takes the scene's
/// distance as `1 / ((x + y) − y·d)` from the stored depth `d`; with the
/// view's `d = −A + B / z` (its projection's z row: `A` = `[2][2]`, `B` =
/// `[3][2]`), `x = (A + 1)/B`, `y = −1/B`; `z` 1 (whole pixels).
pub fn depth_constants(view: &View) -> [f32; 4] {
    let a = view.projection[2][2];
    let b = view.projection[3][2];
    if b.abs() < 1e-12 {
        return [0.0, 0.0, 1.0, 0.0];
    }
    [(a + 1.0) / b, -1.0 / b, 1.0, 0.0]
}

/// One `licn`: its resolved material, pass and fades, made once.
struct ConeDefinition {
    gen3: Arc<Gen3Material>,
    blend_mode: blam_tags::material::MaterialAlphaBlendMode,
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Arc<[ShaderStage]>,
    fades: LightConeFades,
}

fn read_definition(shaders: &mut H4Shaders, source: &TagSource, path: &str) -> Result<ConeDefinition, String> {
    let reader = TagReader::new(source);
    let tag = reader.load(path, "light_cone", *b"licn").map_err(|e| format!("{path}: {e}"))?;
    let root = tag.root();
    let real = |name: &str| root.read_real(name).unwrap_or(0.0);
    let fades = LightConeFades { angle_range: real("angle fade range"), angle_cutoff: real("angle fade cutoff"), far_range: real("far fade range"), far_cutoff: real("far fade cutoff") };
    let material = blam_tags::material::Material::from_struct(&root.descend("actual material?").ok_or("no actual material")?);
    let effect = resolve_h4_effect_material(&reader, &material, "screen")?;
    let blend_mode = effect.blend_mode;
    let gen3 = Gen3Material {
        dialect: Gen3MaterialDialect::Halo4(Arc::new(effect.submit)),
        albedo: None,
        lit: effect.pass,
        fringe: None,
        screen_maps: Vec::new(),
        decal: false,
        decal_modulates_specular: false,
        after_lighting: false,
        sort_layer: blam_sim::render::render_quads::GlobalSortLayer::Invalid,
        prt: [None, None, None],
        camo: None,
        shadow_generate: None,
        dynamic_light: None,
        blend: h4_blend(blend_mode),
        values: effect.values,
        textures: effect.textures,
        change_colors: Vec::new(),
        animations: Vec::new(),
        shield: None,
        decorator: false,
    };
    // The material's maps by their sampler states (`sampler_groups`), the
    // depth (point, clamped) one more, the engine's constant textures one.
    let groups = sampler_groups(&gen3);
    let base = groups.iter().map(|(_, id)| id + 1).max().unwrap_or(0);
    let group = |name: &str| -> u32 {
        match groups.iter().find(|(known, _)| known == name) {
            Some((_, id)) => *id,
            None if name.starts_with("psDepthSampler") => base,
            None => base + 1,
        }
    };
    let (stages, vertex, fragment, interface) = translated_pass(shaders, &material.shader, &material.shader, "_default", ("screen", "_default"), &[], &group, "halo4 light cone")?;
    let pass = PassRef { vertex, fragment: Some(fragment), layout: fog_layout().id(), interface: Some(interface.clone()), state: pass_state(LIT, gen3.blend, true) };
    Ok(ConeDefinition { gen3: Arc::new(gen3), blend_mode, pass, interface, stages: Arc::from(stages), fades })
}

/// One cone as a material on its own quad.
pub struct H4LightConeMaterial {
    cone: Halo4LightCone,
    definition: Arc<ConeDefinition>,
    /// The `intensity curve`'s function.
    curve: Option<Arc<blam_tags::TagFunction>>,
    /// The view's exposure (the level's camera fx per cluster).
    exposure: Arc<super::level_frame::H4Exposure>,
}

impl H4LightConeMaterial {
    fn block(&self, draw: &DrawContext<'_>) -> Vec<u8> {
        let Some(block) = self.definition.interface.block.as_ref() else { return Vec::new() };
        let view = draw.view;
        let mut bytes = vec![0u8; block.size as usize];
        // A cone that draws nothing collapses to no area (size 0).
        let curve = self.curve.as_ref().map_or(1.0, |f| f.evaluate(draw.scene.constants.view.time, 1.0));
        let constants = cone_constants(&self.cone, curve, &self.definition.fades, view.position).unwrap_or_else(|| {
            let mut none = [[0.0; 4]; 5];
            none[0] = [self.cone.position[0], self.cone.position[1], self.cone.position[2], 0.0];
            none[1] = [0.0, 0.0, 1.0, 0.0];
            none
        });
        let vp = view.view_projection();
        let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
        let (_, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
        let mode = self.definition.blend_mode;
        let drawn = self.definition.gen3.h4().map_or_else(Gen3Values::new, |submit| {
            let object = DrawnObject { values: None, time: draw.scene.constants.view.time, owner: 0 };
            submit.draw_values(H4Draw::Lit, &object, [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]])
        });
        let floats = |v: [f32; 4]| MemberValue::Value(Gen3Value::Floats(v));
        for member in &block.members {
            let value = match member.name.as_str() {
                "vs_position" => Some(floats(constants[0])),
                "vs_direction" => Some(floats(constants[1])),
                "vs_color" => Some(floats(constants[2])),
                "vs_size" => Some(floats(constants[3])),
                "vs_angleFadeRangeCutoff" => Some(floats(constants[4])),
                "vs_view_view_projection_matrix" => Some(MemberValue::Matrix(std::array::from_fn(|i| vp[i / 4][i % 4]))),
                "vs_view_camera_to_world_matrix" | "ps_camera_to_world_matrix" => Some(MemberValue::Matrix(camera_to_world)),
                "vs_view_camera_position" | "ps_camera_position" => Some(floats([view.position[0], view.position[1], view.position[2], 0.0])),
                "vs_view_camera_backward" => Some(floats([-view.forward[0], -view.forward[1], -view.forward[2], 0.0])),
                // The GL preview's effect constants (`h4::effects::gl::shared_value`).
                "vs_material_blend_constant" | "ps_material_blend_constant" => Some(floats(blend_constant(mode))),
                "vs_bungie_exposure" => self.exposure.value("ps_view_exposure").map(MemberValue::Value),
                "vs_bungie_additive_scale_and_exposure" => self.exposure.value("ps_view_self_illum_exposure").map(MemberValue::Value),
                "vs_alpha_blend_mode" | "ps_alpha_blend_mode" => Some(floats([f32::from(mode as u8), 0.0, 0.0, 0.0])),
                "ps_tiling_vpos_offset" => Some(floats([0.0; 4])),
                "psDepthConstants" => Some(floats(depth_constants(view))),
                "s_atmosphere_fog_enable" | "s_atmosphere_fog_light_enable" => Some(MemberValue::Value(Gen3Value::Integer(0))),
                name => drawn.get(name).or_else(|| self.definition.gen3.values.get(name)).cloned().or_else(|| super::level_frame::h4_level_frame_value(&self.exposure, name)).map(MemberValue::Value),
            };
            if let Some(value) = value {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }
}

impl MaterialPasses for H4LightConeMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == super::level_frame::TRANSPARENT).then(|| self.definition.pass.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The material's maps; the level's depth for the depth fade.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = (entry, draw);
        let mut bindings: Vec<_> = self.definition.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let textures = bindings
            .iter()
            .map(|binding| {
                if binding.name.starts_with("psDepthSampler") {
                    return MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp());
                }
                if self.definition.gen3.textures.iter().any(|t| t.uniform == binding.name) {
                    let (key, source, sampler) = material_texture(&self.definition.gen3, &binding.name, binding.kind, None);
                    return MaterialTexture { key, sampler, source };
                }
                constant_texture(binding.kind, [255; 4])
            })
            .collect();
        share_slot_samplers(&bindings, textures)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        self.block(draw)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.definition.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The fan's two triangles as a list ([`cone_quad`]).
pub const CONE_FAN: [u32; 6] = [0, 1, 2, 0, 2, 3];

/// Bytes of one quad vertex ([`fog_layout`]).
const CONE_STRIDE: usize = 32;

/// The cone's quad (module doc), as the two triangles of the fan the
/// callback draws, bounded by the game's sphere: `centre` ± `radius`.
/// `RenderCallback` draws its four vertices with primitive type 4, two
/// primitives: a triangle fan (Ares `_primitive_type_triangle_fan`); MCC's
/// `draw_primitive_up` (M `0x1408C99F0`) sends a two-triangle fan as the
/// strip 0 1 3 2 (D3D11 topology 5), i.e. the triangles (0 1 2) (0 2 3).
/// Drawn as the strip 0 1 2 3 instead, the triangles (0 1 2) (2 1 3) cross:
/// the right half twice, the left wedge never, the user's "X" (z11_valhalla
/// f15, shots 339 and 340).
pub fn cone_quad(material: MaterialId, centre: [f32; 3], radius: f32) -> MeshDesc {
    let corners: [[f32; 4]; 4] = [[-0.5, 0.0, 0.0, 0.0], [0.5, 0.0, 1.0, 0.0], [0.5, 1.0, 1.0, 1.0], [-0.5, 1.0, 0.0, 1.0]];
    let mut bytes = Vec::with_capacity(4 * CONE_STRIDE);
    for c in corners {
        for value in [c[0], c[1], c[2], c[3], 1.0, 1.0, 1.0, 1.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    let r = radius.max(1e-3);
    MeshDesc {
        layout: fog_layout(),
        vertices: Arc::from(bytes),
        // The fan (0 1 2) (0 2 3) as a list.
        indices: Arc::from(CONE_FAN.as_slice()),
        parts: vec![MeshPart { index_start: 0, index_count: 6, material, kind: PartKind::Transparent, sort: Some(SortPoint { position: centre, farther: 0.0, plane: None }) }],
        streams: Vec::new(),
        bounds: Aabb { min: [centre[0] - r, centre[1] - r, centre[2] - r], max: [centre[0] + r, centre[1] + r, centre[2] + r] },
    }
}

/// What [`h4_light_cones_layer`] added.
#[derive(Debug, Clone, Default)]
pub struct H4LightConesBuilt {
    pub cones: usize,
    pub left_out: usize,
    pub notes: Vec<String>,
}

/// Every cone into `scene`: one material, quad and instance each, tagged
/// `OBJECT` so the transparents stage sorts it with the rest.
pub fn h4_light_cones_layer(
    scene: &mut Scene,
    cones: &[Halo4LightCone],
    source: &TagSource,
    shaders: &mut H4Shaders,
    exposure: &Arc<super::level_frame::H4Exposure>,
) -> H4LightConesBuilt {
    let mut out = H4LightConesBuilt::default();
    let mut definitions: Vec<(String, Option<Arc<ConeDefinition>>)> = Vec::new();
    let mut curves: Vec<(String, Option<Arc<blam_tags::TagFunction>>)> = Vec::new();
    let reader = TagReader::new(source);
    for cone in cones {
        let Some(reference) = cone.light_cone.as_ref() else {
            out.left_out += 1;
            continue;
        };
        let key = reference.path.to_ascii_lowercase();
        let definition = match definitions.iter().find(|(known, _)| *known == key) {
            Some((_, made)) => made.clone(),
            None => {
                let made = read_definition(shaders, source, &reference.path).map(Arc::new).map_err(|why| out.notes.push(format!("light cone {}: {why}", reference.path))).ok();
                definitions.push((key, made.clone()));
                made
            }
        };
        let Some(definition) = definition else {
            out.left_out += 1;
            continue;
        };
        let curve = cone.intensity_curve.as_ref().and_then(|r| {
            let key = r.path.to_ascii_lowercase();
            if let Some((_, known)) = curves.iter().find(|(k, _)| *k == key) {
                return known.clone();
            }
            let made = reader
                .load(&r.path, "curve_scalar", *b"crvs")
                .ok()
                .and_then(|t| t.root().descend("function").and_then(|holder| blam_sim::math::function_definitions::tag_function_at(&holder, "function")))
                .map(Arc::new);
            if made.is_none() {
                out.notes.push(format!("light cone intensity curve {} did not read: taken as 1", r.path));
            }
            curves.push((key, made.clone()));
            made
        });
        let material = MaterialId(scene.materials.len() as u32);
        scene.materials.push(MaterialEntry { passes: Arc::new(H4LightConeMaterial { cone: cone.clone(), definition, curve, exposure: Arc::clone(exposure) }) });
        let radius = (cone.width * cone.width + cone.length * cone.length).sqrt();
        scene.meshes.push(MeshEntry { desc: cone_quad(material, cone.position, radius) });
        scene.instances.push(Instance {
            mesh: MeshId(scene.meshes.len() as u32 - 1),
            transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: DrawableTags::OBJECT,
            pick: PickId::new(LIGHT_CONE_PICK_KIND, out.cones as u32),
        });
        out.cones += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cone(intensity: f32) -> Halo4LightCone {
        Halo4LightCone {
            bsp: 0,
            position: [10.0, 0.0, 0.0],
            facing: [0.0, 0.0, 0.0],
            light_cone: None,
            color: [0.5, 1.0, 0.5, 0.25],
            length: 4.0,
            width: 2.0,
            intensity,
            intensity_curve: None,
        }
    }

    /// The constants as `RenderCallback` lays them: position, forward,
    /// colour × I with alpha unscaled, (width, length), the angles in
    /// radians; a zero intensity reads as 1 (the control: 0.5 halves it).
    #[test]
    fn constants_follow_the_render_callback() {
        let fades = LightConeFades { angle_range: 90.0, angle_cutoff: 45.0, ..LightConeFades::default() };
        let c = cone_constants(&cone(0.0), 1.0, &fades, [0.0; 3]).unwrap();
        assert_eq!(c[0], [10.0, 0.0, 0.0, 0.0]);
        assert_eq!(c[1], [1.0, 0.0, 0.0, 0.0], "yaw 0, pitch 0 looks down x");
        assert_eq!(c[2], [1.0, 0.5, 0.25, 0.5], "a ≤ 1e-4 intensity is 1; alpha unscaled");
        assert_eq!(c[3], [2.0, 4.0, 0.0, 0.0], "size = (width, length)");
        assert!((c[4][0] - std::f32::consts::FRAC_PI_2).abs() < 1e-6 && (c[4][1] - std::f32::consts::FRAC_PI_4).abs() < 1e-6);
        let half = cone_constants(&cone(0.5), 1.0, &fades, [0.0; 3]).unwrap();
        assert_eq!(half[2][0], 0.5);
        let up = cone_forward([0.0, std::f32::consts::FRAC_PI_2, 0.0]);
        assert!(up[2] > 0.999, "pitch up looks up");
    }

    /// The far fade: whole inside `cutoff − range`, none past the cutoff
    /// (the cone draws nothing), off when the cutoff is 0 (the control).
    #[test]
    fn the_far_fade_cuts_distant_cones() {
        let fades = LightConeFades { far_range: 10.0, far_cutoff: 50.0, ..LightConeFades::default() };
        assert_eq!(cone_intensity(2.0, 1.0, &fades, 30.0), 2.0);
        assert_eq!(cone_intensity(2.0, 1.0, &fades, 45.0), 1.0);
        assert_eq!(cone_intensity(2.0, 0.25, &fades, 30.0), 0.5, "the curve scales it");
        assert_eq!(cone_intensity(0.0, 0.25, &fades, 30.0), 0.25, "a ≤ 1e-4 intensity is 1 before the curve");
        assert!(cone_constants(&cone(2.0), 0.0, &fades, [10.0, 0.0, 0.0]).is_none(), "a curve at 0 draws nothing");
        assert!(cone_constants(&cone(2.0), 1.0, &fades, [70.0, 0.0, 0.0]).is_none(), "60 wu away: past the cutoff");
        assert_eq!(cone_intensity(2.0, 1.0, &LightConeFades::default(), 1e6), 2.0);
    }

    /// The depth fade's constants give back a point's distance from its
    /// stored depth (the control: GL's 2z − 1 mapping does not).
    #[test]
    fn depth_constants_decode_the_level_depth() {
        let camera = blam_sim::camera::flying_camera::FlyingCamera { fov_y: 1.0, ..Default::default() };
        let view = camera.view([200, 100]);
        let p = [view.position[0] + 7.0 * view.forward[0], view.position[1] + 7.0 * view.forward[1], view.position[2] + 7.0 * view.forward[2]];
        let clip = view.clip(p);
        let d = clip[2] / clip[3];
        let k = depth_constants(&view);
        let distance = 1.0 / ((k[0] + k[1]) - k[1] * d);
        assert!((distance - view.depth_of(p)).abs() < 1e-2, "{distance} vs {}", view.depth_of(p));
        let gl = 1.0 / ((k[0] + k[1]) - k[1] * (2.0 * d - 1.0));
        assert!((gl - view.depth_of(p)).abs() > 1e-1);
    }

    /// The quad is the callback's strip: x across −0.5..0.5, y along 0..1,
    /// texcoords at the corners; one transparent part sorted at the flag,
    /// bounded by the sphere.
    #[test]
    fn the_quad_is_the_callbacks_strip() {
        let quad = cone_quad(MaterialId(3), [1.0, 2.0, 3.0], 5.0);
        let float = |at: usize| f32::from_le_bytes(quad.vertices[at..at + 4].try_into().unwrap());
        assert_eq!((float(0), float(4), float(8), float(12)), (-0.5, 0.0, 0.0, 0.0));
        assert_eq!((float(2 * 32), float(2 * 32 + 4), float(2 * 32 + 8)), (0.5, 1.0, 1.0));
        assert_eq!(quad.parts[0].kind, PartKind::Transparent);
        assert_eq!(quad.parts[0].sort.as_ref().map(|s| s.position), Some([1.0, 2.0, 3.0]));
        assert_eq!(quad.bounds.min, [-4.0, -3.0, -2.0]);
    }

    /// The fan covers the quad once everywhere (`draw_primitive_up`'s type 4,
    /// M `0x1408C99F0`): every point of a grid over −0.5..0.5 × 0..1 lies in
    /// exactly one triangle. The control: the strip reading (0 1 2) (2 1 3),
    /// the old indices, covers part of it twice and leaves a wedge bare (the
    /// X of z11_valhalla's base light cones).
    #[test]
    fn the_cone_quad_is_covered_once() {
        let quad = cone_quad(MaterialId(0), [0.0; 3], 1.0);
        let corner = |i: u32| {
            let at = i as usize * CONE_STRIDE;
            let f = |k: usize| f32::from_le_bytes(quad.vertices[at + k * 4..at + k * 4 + 4].try_into().unwrap());
            [f(0), f(1)]
        };
        let inside = |p: [f32; 2], t: &[u32]| {
            let [a, b, c] = [corner(t[0]), corner(t[1]), corner(t[2])];
            let side = |u: [f32; 2], v: [f32; 2]| (v[0] - u[0]) * (p[1] - u[1]) - (v[1] - u[1]) * (p[0] - u[0]);
            let (s0, s1, s2) = (side(a, b), side(b, c), side(c, a));
            (s0 >= 0.0 && s1 >= 0.0 && s2 >= 0.0) || (s0 <= 0.0 && s1 <= 0.0 && s2 <= 0.0)
        };
        let coverage = |indices: &[u32]| {
            let mut counts = Vec::new();
            for i in 0..20 {
                for j in 0..20 {
                    // Off the diagonals, so no point sits on a shared edge.
                    let p = [-0.5 + (i as f32 + 0.37) / 20.0, (j as f32 + 0.61) / 20.0];
                    counts.push(indices.chunks(3).filter(|t| inside(p, t)).count());
                }
            }
            counts
        };
        assert_eq!(&*quad.indices, CONE_FAN.as_slice());
        assert!(coverage(&quad.indices).iter().all(|&n| n == 1), "the fan covers each point once");
        let strip = coverage(&[0, 1, 2, 2, 1, 3]);
        assert!(strip.contains(&2) && strip.contains(&0), "the control: the strip reading double-covers and misses");
    }
}
