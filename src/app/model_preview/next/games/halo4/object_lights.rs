//! Halo 4's object lights on the wgpu object frame (SW-H4): the GL preview's
//! `H4Game::draw_lights` (`h4::light_pass`, `MidnightLightParfait::Render`
//! X360 0x82A0A3F0) after the static lighting, before the transparents.
//!
//! Each attached `light` and `cheap_light` of the preview gives at most one
//! [`H4LitLight`] a frame (`H4Light::lit`, `H4CheapLight::lit`, on the
//! preview's clock, hidden ones left out as the GL preview's
//! `frame.shown` says). Those that add draw before those that take away
//! (the GL preview's stable sort on [`H4LightBlend`]). Each is explicit 187
//! (artistic) or 204 (physically correct)'s `tiny_position` pixel stage at
//! its technique (`H4LitLight::technique`) over the whole picture, added
//! `ONE, ONE` (reverse-subtracted for a light that takes away), colour
//! writes RGB (`RenderSSLightInternal`'s mask 7), reading the albedo, normal
//! and depth at its pixel. A light whose (physical, technique) the preview
//! did not translate a GL pass for (`ObjectPasses::h4_light_passes`) is skipped,
//! as the GL preview skips it.
//!
//! The pixel stage is the level's ([`super::lights::light_pixel_stage`]);
//! the material is the object view's own, because three things differ from
//! the level's `H4ScreenLight`:
//!
//! - the light changes every frame (functions, pose, camera fade), so the
//!   lights are slots ([`H4ObjectLightSlot`]) the bake fills in order;
//! - the pixel-to-world matrix ([`object_pixel_to_relative_world`]) is the
//!   object view's: the materials draw through the GL preview's
//!   `view_projection` with the `GlFixup` patch (`y = −y`,
//!   `z = (w − z) / 2`), so a pixel's GL clip y is `2y/h − 1` and its z is
//!   `1 − 2·depth`;
//! - every other constant is `h4_frame_values` of the frame, and the
//!   matrices the GL preview's `set_h4_matrix` sets, as `draw_lights` sets
//!   them.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use super::lights::{LIGHT, light_pixel_stage, light_vertex_stage};
use super::materials::{ALBEDO_TARGET, NORMAL_TARGET, normal_axis, write_mat3};
use super::shaders::H4Shaders;
use crate::app::model_preview::common::camera::eye_position;
use blam_sim::models::model_features::paths;
use blam_sim::math::real_math::Rows;
use blam_sim::math::real_math::rows4_inverse;
use blam_sim::math::real_math::rows_product;
use blam_render::render::render::ModelGpuFrame;
use blam_render::rasterizer::hlsl_constant_mapping_gen3::camera_to_world;
use blam_render::rasterizer::hlsl_constant_mapping_gen3::view_projection;
use blam_sim::render_methods::render_method_types::Gen3Value;
use crate::app::model_preview::h4::lighting::{h4_frame_value, h4_frame_values};
use blam_sim::objects::object_lights_halo4::H4LightBlend;
use blam_sim::objects::object_lights_halo4::H4LitLight;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use crate::app::model_preview::next::games::halo2::screen::{screen_instance, screen_layout, screen_quad};
use blam_render::render::views::render_player_view::constant_texture;
use blam_render::render_methods::render_method_submit::MemberValue;
use blam_render::render_methods::render_method_submit::write_member;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_instance::Instance;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetSet;
use blam_shade::interface::WgpuInterface;
use crate::core::source::TagSource;

/// The object lights' quad: drawn only by [`lights_stage`].
pub const OBJECT_LIGHTS: DrawableTags = DrawableTags::H4_OBJECT_LIGHTS;

/// A (physically correct, technique) pair: the GL preview's
/// `ObjectPasses::h4_light_passes` key.
pub type LightKey = (bool, usize);

/// The matrix taking `(pixel x, pixel y, stored depth, 1)` to the world less
/// `origin` in the object view (see the module doc): `view_projection` the
/// GL preview's (column major, as `gen3::frame_values::view_projection` gives
/// it), the picture `size` pixels.
pub fn object_pixel_to_relative_world(view_projection: &[f32; 16], size: [u32; 2], origin: [f32; 3]) -> Option<Rows<4>> {
    let clip: Rows<4> = std::array::from_fn(|row| std::array::from_fn(|column| view_projection[column * 4 + row]));
    let [width, height] = size.map(|side| side.max(1) as f32);
    let pixel_to_ndc: Rows<4> = [[2.0 / width, 0.0, 0.0, -1.0], [0.0, 2.0 / height, 0.0, -1.0], [0.0, 0.0, -2.0, 1.0], [0.0, 0.0, 0.0, 1.0]];
    let [x, y, z] = origin;
    let translate: Rows<4> = [[1.0, 0.0, 0.0, -x], [0.0, 1.0, 0.0, -y], [0.0, 0.0, 1.0, -z], [0.0, 0.0, 0.0, 1.0]];
    Some(rows_product(translate, rows_product(rows4_inverse(&clip)?, pixel_to_ndc)))
}

/// Additive (`ONE, ONE`), or reverse-subtracted for a light that takes
/// away; no depth, no culling, colour writes RGB.
pub fn object_light_state(subtract: bool) -> PassState {
    let component = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: if subtract { wgpu::BlendOperation::ReverseSubtract } else { wgpu::BlendOperation::Add },
    };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: component, alpha: component })); 4],
        depth_write: false,
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
        ..PassState::default()
    }
}

/// The frame's lights in slot order: those whose pass exists (`has`), the
/// ones that add before the ones that take away, at most `slots` of them,
/// the rest of the slots empty.
pub fn assign_slots(mut lit: Vec<H4LitLight>, has: impl Fn(LightKey) -> bool, slots: usize) -> Vec<Option<H4LitLight>> {
    lit.retain(|light| has((light.physical, light.technique())));
    // A stable sort: the GL preview's `sort_by_key` on the blend.
    lit.sort_by_key(|light| light.blend() == H4LightBlend::Subtract);
    let mut out: Vec<Option<H4LitLight>> = lit.into_iter().take(slots).map(Some).collect();
    out.resize(slots, None);
    out
}

/// Every Halo 4 light of `frame` lit this frame (the GL preview's
/// `frame_lights_of`), unsorted.
pub(in crate::app::model_preview) fn frame_lit_lights(frame: &ModelGpuFrame) -> Vec<H4LitLight> {
    let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
    let eye = eye_position(&frame.camera);
    let mut lit = Vec::new();
    for (index, light) in frame.preview.h4.lights.iter().enumerate() {
        if !frame.shown.is(paths::H4_LIGHTS, index) {
            continue;
        }
        let values = frame.function_values_of_object(light.object);
        let colors = frame.change_colors_of_object(light.object);
        lit.extend(light.lit(values, &colors, bones, frame.time, eye));
    }
    for (index, light) in frame.preview.h4.cheap_lights.iter().enumerate() {
        if !frame.shown.is(paths::H4_CHEAP_LIGHTS, index) {
            continue;
        }
        let values = frame.function_values_of_object(light.object);
        let colors = frame.change_colors_of_object(light.object);
        lit.extend(light.lit(values, &colors, bones, frame.time));
    }
    lit
}

/// The translated pixel stages, by key, and the quad's vertex stage.
struct LightPasses {
    vertex: ShaderStage,
    stages: BTreeMap<LightKey, (ShaderStage, Arc<WgpuInterface>)>,
}

/// What every slot's draw reads this frame besides its light.
#[derive(Debug)]
struct LightFrame {
    /// The GL preview's `view_projection` and `camera_to_world`.
    view_projection: [f32; 16],
    camera_to_world: [f32; 16],
    eye: [f32; 3],
    /// `ps_view_exposure.x`.
    exposure: f32,
    /// `h4_frame_values` of every member the passes read.
    globals: HashMap<String, Gen3Value>,
}

/// One slot's light this frame.
struct SlotLight {
    light: H4LitLight,
    frame: Arc<LightFrame>,
}

/// One of the object's light slots: a material on the lights' quad that
/// draws whichever light the bake put in it, or nothing.
pub struct H4ObjectLightSlot {
    passes: Arc<LightPasses>,
    drawn: Mutex<Option<SlotLight>>,
}

impl H4ObjectLightSlot {
    fn key(&self) -> Option<LightKey> {
        let drawn = self.drawn.lock().unwrap_or_else(PoisonError::into_inner);
        drawn.as_ref().map(|slot| (slot.light.physical, slot.light.technique()))
    }

    /// The light it draws this frame.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn light(&self) -> Option<H4LitLight> {
        self.drawn.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|slot| slot.light.clone())
    }

    fn block(&self, interface: &WgpuInterface, size: [u32; 2]) -> Vec<u8> {
        let Some(block) = interface.block.as_ref() else { return Vec::new() };
        let drawn = self.drawn.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(slot) = drawn.as_ref() else { return Vec::new() };
        let frame = &slot.frame;
        let mut bytes = vec![0u8; block.size as usize];
        let constants = object_pixel_to_relative_world(&frame.view_projection, size, slot.light.position).map(|matrix| slot.light.constants(&matrix, frame.eye, frame.exposure));
        for member in &block.members {
            match member.name.as_str() {
                "ps_screen_space_light_constants" => {
                    if let Some(constants) = constants {
                        write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::FloatArray(constants.to_vec())));
                    }
                }
                "vs_view_view_projection_matrix" => write_member(&mut bytes, member, &MemberValue::Matrix(frame.view_projection)),
                "vs_view_camera_to_world_matrix" | "ps_camera_to_world_matrix" => write_member(&mut bytes, member, &MemberValue::Matrix(frame.camera_to_world)),
                "ps_worldspace_normal_axis" => write_mat3(&mut bytes, member, &normal_axis(&frame.camera_to_world)),
                // Its blend state is additive (`draw_lights`).
                "ps_material_blend_constant" => write_member(
                    &mut bytes,
                    member,
                    &MemberValue::Value(Gen3Value::Floats(crate::app::model_preview::h4::materials::submit::blend_constant(blam_tags::material::MaterialAlphaBlendMode::Additive))),
                ),
                name => {
                    if let Some(value) = frame.globals.get(name) {
                        write_member(&mut bytes, member, &MemberValue::Value(value.clone()));
                    }
                }
            }
        }
        bytes
    }
}

impl MaterialPasses for H4ObjectLightSlot {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        if entry != LIGHT {
            return None;
        }
        let drawn = self.drawn.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = drawn.as_ref()?;
        let (fragment, interface) = self.passes.stages.get(&(slot.light.physical, slot.light.technique()))?;
        Some(PassRef {
            vertex: self.passes.vertex.id(),
            fragment: Some(fragment.id()),
            layout: screen_layout().id(),
            interface: Some(interface.clone()),
            state: object_light_state(slot.light.blend() == H4LightBlend::Subtract),
        })
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The G-buffer and the depth by name, white for the rest (the GL
    /// preview's placeholder).
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        if entry != LIGHT {
            return Vec::new();
        }
        let Some((_, interface)) = self.key().and_then(|key| self.passes.stages.get(&key)) else { return Vec::new() };
        let mut bindings: Vec<_> = interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let textures = bindings
            .iter()
            .map(|binding| match binding.name.as_str() {
                "depth_samplerTexture" => MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp()),
                "albedo_samplerTexture" => MaterialTexture::frame(ALBEDO_TARGET, SamplerState::point_clamp()),
                "normal_samplerTexture" => MaterialTexture::frame(NORMAL_TARGET, SamplerState::point_clamp()),
                _ => constant_texture(binding.kind, [255; 4]),
            })
            .collect();
        super::decorators::share_slot_samplers(&bindings, textures)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != LIGHT {
            return Vec::new();
        }
        let Some((_, interface)) = self.key().and_then(|key| self.passes.stages.get(&key)) else { return Vec::new() };
        self.block(interface, draw.view.size)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        if self.passes.vertex.id() == id {
            return Some(self.passes.vertex.clone());
        }
        self.passes.stages.values().map(|(stage, _)| stage).find(|stage| stage.id() == id).cloned()
    }
}

/// The object's lights: one slot per attached light, their quad.
pub struct H4ObjectLights {
    pub slots: Vec<Arc<H4ObjectLightSlot>>,
    passes: Arc<LightPasses>,
}

impl H4ObjectLights {
    /// A slot per attached `light` and `cheap_light` of `frame` (each gives
    /// at most one lit light a frame), the pixel stages of every key the GL
    /// preview translated (`ObjectPasses::h4_light_passes`); `None` when the
    /// object has no light. A key that does not translate is noted and its
    /// lights skipped, as the GL preview's are.
    pub(in crate::app::model_preview) fn new(shaders: &mut H4Shaders, source: &TagSource, frame: &ModelGpuFrame, notes: &mut Vec<String>) -> Option<Self> {
        let count = frame.preview.h4.lights.len() + frame.preview.h4.cheap_lights.len();
        if count == 0 {
            return None;
        }
        let mut stages = BTreeMap::new();
        for &(physical, technique) in frame.passes.h4_light_passes.keys() {
            let index = if physical { super::lights::POINT_PHYSICALLY_CORRECT } else { super::lights::GOBO_SPECULAR };
            match light_pixel_stage(shaders, source, index, technique) {
                Ok(stage) => {
                    stages.insert((physical, technique), stage);
                }
                Err(why) => notes.push(format!("Halo 4 light pass ({physical}, {technique}): {why}")),
            }
        }
        let passes = Arc::new(LightPasses { vertex: light_vertex_stage(), stages });
        let slots = (0..count).map(|_| Arc::new(H4ObjectLightSlot { passes: Arc::clone(&passes), drawn: Mutex::new(None) })).collect();
        Some(Self { slots, passes })
    }

    /// The keys whose pixel stage translated.
    pub fn keys(&self) -> Vec<LightKey> {
        self.passes.stages.keys().copied().collect()
    }

    pub fn register(&self, cache: &mut ShaderCache) {
        cache.register(self.passes.vertex.clone());
        for (stage, _) in self.passes.stages.values() {
            cache.register(stage.clone());
        }
    }

    /// The quad of the slots, materials from `first` on.
    pub fn quad(&self, first: u32) -> MeshDesc {
        let ids: Vec<MaterialId> = (0..self.slots.len() as u32).map(|k| MaterialId(first + k)).collect();
        screen_quad(&ids)
    }

    /// The quad's instance (mesh `mesh`), tagged [`OBJECT_LIGHTS`].
    pub fn instance(mesh: blam_render::render::render_mesh::MeshId) -> Instance {
        Instance { tags: OBJECT_LIGHTS, ..screen_instance(mesh) }
    }

    /// `frame`'s lights into the slots; how many draw.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame) -> usize {
        let exposure = match h4_frame_value("ps_view_exposure") {
            Some(Gen3Value::Floats(exposure)) => exposure[0],
            _ => 0.0,
        };
        let mut names: Vec<&str> = self.passes.stages.values().flat_map(|(_, interface)| interface.block.iter().flat_map(|block| block.members.iter().map(|member| member.name.as_str()))).collect();
        names.sort_unstable();
        names.dedup();
        let globals = names.into_iter().filter_map(|name| h4_frame_values(frame, name, [0, 0], 0.0).map(|value| (name.to_owned(), value))).collect();
        let shared = Arc::new(LightFrame { view_projection: view_projection(&frame.camera), camera_to_world: camera_to_world(frame), eye: eye_position(&frame.camera), exposure, globals });
        let assigned = assign_slots(frame_lit_lights(frame), |key| self.passes.stages.contains_key(&key), self.slots.len());
        let mut drawn = 0;
        for (slot, light) in self.slots.iter().zip(assigned) {
            drawn += usize::from(light.is_some());
            *slot.drawn.lock().unwrap_or_else(PoisonError::into_inner) = light.map(|light| SlotLight { light, frame: Arc::clone(&shared) });
        }
        drawn
    }
}

/// The lights' stage: the quad's slots, additive into the light, after
/// the static lighting.
pub fn lights_stage() -> StageDesc {
    StageDesc {
        name: "object lights",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: None, inputs: Vec::new() },
        select: Select { tags: OBJECT_LIGHTS, pass: PassFilter::All },
        entry: LIGHT,
        ..StageDesc::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(physical: bool, color: [f32; 3], specular: f32) -> H4LitLight {
        H4LitLight {
            physical,
            spot: false,
            specular,
            diffuse: 1.0,
            position: [0.0; 3],
            forward: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
            color,
            start: 1.0,
            end: 5.0,
            outer: 2.0 * std::f32::consts::PI,
            inner: 2.0 * std::f32::consts::PI,
        }
    }

    /// A GL perspective (column major): x and y by 1.5 and 2, depth from
    /// 0.1 to 100 into GL's [-1, 1], looking down −z, moved by (1, 2, 3).
    fn gl_view_projection() -> [f32; 16] {
        let (n, f) = (0.1f32, 100.0f32);
        let mut m = [0.0f32; 16];
        m[0] = 1.5;
        m[5] = 2.0;
        m[10] = -(f + n) / (f - n);
        m[11] = -1.0;
        m[14] = -2.0 * f * n / (f - n);
        // Then the translation by (−1, −2, −3) of the world.
        let t = [-1.0f32, -2.0, -3.0];
        for row in 0..4 {
            m[12 + row] += m[row] * t[0] + m[4 + row] * t[1] + m[8 + row] * t[2];
        }
        m
    }

    /// A world point drawn by a material (GL clip, then the `GlFixup` patch:
    /// `y = −y`, `z = (w − z) / 2`, then wgpu's viewport) lands at a pixel
    /// and stored depth that the matrix takes back to the point less the
    /// origin. The control: the level's matrix (`y` down, depth as stored)
    /// misses it.
    #[test]
    fn the_object_pixel_matrix_inverts_the_patched_projection() {
        let vp = gl_view_projection();
        let size = [640u32, 480];
        let p = [1.3f32, 2.4, -4.0];
        let clip: [f32; 4] = std::array::from_fn(|r| vp[r] * p[0] + vp[4 + r] * p[1] + vp[8 + r] * p[2] + vp[12 + r]);
        let (x, y, z, w) = (clip[0], -clip[1], (clip[3] - clip[2]) * 0.5, clip[3]);
        let pixel = [(x / w + 1.0) * 0.5 * size[0] as f32, (1.0 - y / w) * 0.5 * size[1] as f32, z / w];
        let origin = [0.5f32, 0.25, 0.0];
        let back = |m: &Rows<4>| {
            let h: [f32; 4] = std::array::from_fn(|r| m[r][0] * pixel[0] + m[r][1] * pixel[1] + m[r][2] * pixel[2] + m[r][3]);
            [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
        };
        let found = back(&object_pixel_to_relative_world(&vp, size, origin).unwrap());
        let wanted: [f32; 3] = std::array::from_fn(|k| p[k] - origin[k]);
        assert!(found.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1e-3), "{found:?} {wanted:?}");
        let columns: [[f32; 4]; 4] = std::array::from_fn(|c| std::array::from_fn(|r| vp[c * 4 + r]));
        let level = back(&super::super::lights::wgpu_pixel_to_relative_world(&columns, size, origin).unwrap());
        assert!(level.iter().zip(wanted).any(|(a, b)| (a - b).abs() > 1e-2), "the level's matrix must not agree: {level:?}");
    }

    /// Slots take the lights that add first, in their order, then those
    /// that take away; a light whose pass is missing is skipped (the GL
    /// preview's `continue`); the rest of the slots are empty. The control:
    /// without the sort a subtracting light would come first.
    #[test]
    fn slots_draw_adding_lights_first() {
        let dark = lit(false, [-1.0, 0.0, 0.0], 0.0);
        let bright = lit(false, [1.0, 1.0, 1.0], 0.0);
        let physical = lit(true, [2.0; 3], 0.0);
        let specular = lit(false, [1.0; 3], 1.0);
        let has = |key: LightKey| key != (false, 8);
        let slots = assign_slots(vec![dark.clone(), bright.clone(), specular, physical.clone()], has, 5);
        assert_eq!(slots, vec![Some(bright), Some(physical), Some(dark.clone()), None, None]);
        assert_eq!(slots[2].as_ref().map(H4LitLight::blend), Some(H4LightBlend::Subtract));
        assert_eq!(assign_slots(vec![dark.clone(), dark], |_| true, 1).len(), 1, "never more than the slots");
    }

    /// Additive and reverse-subtracting, never writing alpha or depth.
    #[test]
    fn the_light_state_adds_or_takes_away_colour_alone() {
        let add = object_light_state(false);
        let subtract = object_light_state(true);
        assert_ne!(add.blend, subtract.blend);
        assert!(!add.depth_write);
        assert_eq!(add.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
    }

    /// The stage draws only the lights' quad into the light.
    #[test]
    fn the_lights_stage_draws_the_quad_into_the_light() {
        let stage = lights_stage();
        assert_eq!((stage.entry, stage.select.tags), (LIGHT, OBJECT_LIGHTS));
        assert_eq!(stage.targets.color, [TargetRef::Hdr]);
        assert!(stage.targets.depth.is_none());
        assert!(!OBJECT_LIGHTS.intersects(DrawableTags::SCREEN.union(DrawableTags::OBJECT)));
    }
}
