//! Reach's shield impact on the wgpu object frame (S2-RE): the GL preview's
//! `draw_reach_shield` (`reach::shield`, `c_render_shield::
//! render_object_internal`) through `Gen3State::draw_shield_parts`.
//!
//! - **When** (`draw_reach_shield`): the object has a `shield_impact`
//!   (`ReachFeatures::shield`, `read_reach_shield`, which picks it from the
//!   model's damage sections: `shield_impact_path`) and it shows at the
//!   frame's `current_shield_damage` (`ShieldSettings::showing`).
//! - **Parts** (`gen3::shield::shield_parts`): every batch of
//!   `frame.shield_batches` whose material takes the shield (`draws_shield`),
//!   in a mesh of their own (shield-only parts are not among the visible
//!   ones), split by node maps as the object's is when its nodes pass the
//!   `Nodes` slots. Halo 4's [`shield_parts`] picks the same batches.
//! - **Pass** (`ReachShield::pass`): explicit 61 (`explicit\shield_impact`),
//!   or 119 (`_procedural_uv`) when the tag asks for procedural UVs and it
//!   translates, `default` on the skinned vertex
//!   ([`ReachExplicit::ShieldImpact`], whose vertex compile binds the
//!   oscillation textures apart from the pixel stage's noise, as
//!   `shield_pass` renames them).
//! - **Depth fade** (`compute_depth_fade2`): the GL preview rewires the
//!   decode `1 / (depth_constants.z − d·depth_constants.y)` to its own
//!   window depth (`rewire_depth_decode`); here it reads this frame's depth
//!   as the Halo 4 shield and particles do
//!   ([`fade_constants`]: the distance along the view from the eye, the
//!   backward axis's length carried as the vertex's own `depth` carries it),
//!   in `depth_constants.xyz`. `.w` keeps the procedural pass's single fade
//!   (`ShieldSettings::values`' `depth_constants`).
//! - **Values** (`draw_pass`): the camera's matrices and the pose, the
//!   engine's globals (`reach_frame_values`), then the shield's own
//!   (`ShieldSettings::values`: at the frame's damage, recent and current
//!   alike, no hit, the preview's bounds' centre), which win. The part's own
//!   material values are not read `[deviation, named: GL's `draw_pass` also
//!   hands the shield pass the part's material values; explicit 61 and 119
//!   name none of them]`.
//! - **Maps**: the shield's noise textures (`Plasma Noise Texture 0/1` at
//!   the pixel stage's samplers, `Oscillation Texture 0/1` at the vertex
//!   stage's), the frame's depth at `depth_buffer`.
//! - **State** (`shield_pass_state`): `ONE, ONE` on every channel, depth
//!   tested against everything drawn so far and not written (the stage
//!   attaches the depth read only, so the pass may sample it), no face
//!   culled.
//! - **Order** (`Gen3State::draw`): after the transparents and the camo,
//!   before the particles and the bloom.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::materials::{reach_skinned_layout, skinned_attributes_fed};
use super::object_frame::{reach_skinned_vertices, split_by_node_maps, view_matrix};
use super::shaders::{ReachExplicit, ReachShaders, SHIELD_OSCILLATION};
use blam_render::render::render::ModelGpuFrame;
use blam_sim::effects::screen_effect::Gen3ScreenSettings;
use crate::app::model_preview::gen3::shield_quantities::SHIELD_DAMAGE;
use crate::app::model_preview::gen3::frame_values::{camera_to_world, view_projection};
use blam_sim::render_methods::render_method_types::{Gen3Texture, Gen3Value};
use blam_sim::models::models::RenderModelVertex;
use blam_sim::objects::object_functions::FunctionValues;
use blam_sim::render::render_exposure::stops_alt_exposure;
use blam_sim::render::render_exposure::stops_exposure;
use blam_sim::render::render_shield_reach::{OSCILLATION, PLASMA, ShieldSettings, shield_glows};
use blam_render::render::render_mesh::MeshPart;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::DepthConvention;
use crate::app::model_preview::next::effects::halo4_material::{bound_texture, fade_constants};
use crate::app::model_preview::next::games::halo3::materials::{MemberValue, node_rows, patch_stage, write_member};
use crate::app::model_preview::next::games::halo4::object_shield::shield_parts;
use crate::app::model_preview::next::games::reach::materials::mapped_pose;
use blam_render::rasterizer::BlendKey;
use blam_render::rasterizer::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::VertexLayoutId;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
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
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::DrawOrder;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;
use crate::app::model_preview::reach::lighting::reach_frame_values;
use blam_shade::hlsl::emit::Stage;
use blam_shade::interface::{TextureKind as InterfaceTextureKind, UniformBlock, ValueType};

/// The shield's mesh, drawn only by the shield's stage: the central
/// [`DrawableTags::SHIELD`], shared with Halo 4's
/// (`halo4::object_shield::SHIELD_TAGS`), the same meaning in another
/// game's scene.
pub const REACH_SHIELD_TAGS: DrawableTags = DrawableTags::SHIELD;

/// The shield's entry.
pub const SHIELD: EntryName = EntryName("reach_object_shield");

/// The `Nodes` slots a pass that names none holds.
const DEFAULT_NODE_SLOTS: usize = 70;

/// The kit's depth decode in the translated pixel stage (`compute_depth_fade2`,
/// the line the GL preview's `shield_pass` rewires).
const DEPTH_DECODE_LINE: &str = "float l_scene_depth = (1.0 / (depth_constants.z - (l_depth_value.x * depth_constants.y)));";

/// `shield_pass_state`: `ONE, ONE` added on colour and alpha, every channel
/// written, depth tested (reversed: the GL preview's `LEQUAL`) and not
/// written, both faces.
pub fn shield_state() -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    PassState { cull: CullKey::NONE, ..PassState::blended(BlendKey::new(Some(wgpu::BlendState { color: add, alpha: add }))) }
}

/// The shield's stage: into the accumulation, the scene's depth attached
/// read only (tested, and sampled by the depth fade).
pub fn shield_stage() -> StageDesc {
    StageDesc {
        name: "reach object shield",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: REACH_SHIELD_TAGS, pass: PassFilter::All },
        entry: SHIELD,
        order: DrawOrder::StateSorted,
        depth_read_only: true,
        ..StageDesc::default()
    }
}

/// The depth fade's decode for `depth`: `q`, the clip z / w the camera's
/// view projection gave the stored depth (`GlFixup` stores `(w − z) / 2w`,
/// `Direct` z / w), then the distance along the view from
/// [`fade_constants`] in `depth_constants.xyz` (`B`, `E`, `C`).
pub fn shield_depth_decode(depth: DepthConvention) -> String {
    let q = match depth {
        DepthConvention::Direct => "l_depth_value.x",
        DepthConvention::GlFixup => "(1.0 - 2.0 * l_depth_value.x)",
    };
    format!(
        "float l_window_q = {q};\nfloat l_scene_depth = (depth_constants.x + l_window_q * depth_constants.y) / (l_window_q * depth_constants.z + (1.0 - depth_constants.z));"
    )
}

/// The pixel stage with its depth decode rewired ([`shield_depth_decode`]);
/// an error when the translation no longer holds the decode (the GL
/// preview's `rewire_depth_decode` refuses it too).
pub fn rewire_shield_depth(pixel: &str, depth: DepthConvention) -> Result<String, String> {
    if !pixel.contains(DEPTH_DECODE_LINE) {
        return Err("the depth fade's decode is not where it was".to_owned());
    }
    Ok(pixel.replace(DEPTH_DECODE_LINE, &shield_depth_decode(depth)))
}

/// `depth_constants` for one frame: [`fade_constants`]' `B`, `E` and `C`
/// (its `.z`, always 1 there, is not read here), and the procedural pass's
/// fade (`ShieldSettings::values`' `.w`).
pub fn shield_depth_constants(fade: [f32; 4], procedural_fade: f32) -> [f32; 4] {
    [fade[0], fade[1], fade[3], procedural_fade]
}

/// Which of the shield's maps a texture binding of the translated pass
/// reads, by the GL preview's names (`ShieldSettings::read`'s uniforms):
/// the vertex stage's renamed oscillation samplers ([`SHIELD_OSCILLATION`])
/// read `OSCILLATION`, the pixel stage's noise `PLASMA`.
pub fn shield_map_uniform(binding: &str) -> Option<&'static str> {
    let name = blam_shade::interface::texture_binding_name(binding).1;
    for (index, (noise, oscillation)) in SHIELD_OSCILLATION.iter().enumerate() {
        if name == *oscillation {
            return Some(OSCILLATION[index]);
        }
        if name == *noise {
            return Some(PLASMA[index]);
        }
    }
    None
}

/// The texture binding `name` of `kind` reads: the frame's depth for the
/// depth fade, else the shield's own map ([`shield_map_uniform`]), else the
/// fallback.
pub fn reach_shield_texture(textures: &[Gen3Texture], name: &str, kind: InterfaceTextureKind) -> MaterialTexture {
    let (origin, bare) = blam_shade::interface::texture_binding_name(name);
    if origin != blam_shade::interface::TextureOrigin::UserParameter && bare == "depth_buffer" {
        return MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp());
    }
    bound_texture(textures, shield_map_uniform(name).unwrap_or(name), kind, None)
}

/// The frame's `current_shield_damage` (0 when nothing sets it).
pub(in crate::app::model_preview) fn reach_shield_damage(frame: &ModelGpuFrame) -> f32 {
    frame.function_values.as_ref().and_then(|values| values.get(SHIELD_DAMAGE)).copied().unwrap_or(0.0)
}

/// Whether `frame`'s object shows its shield (`draw_reach_shield`'s gate).
pub(in crate::app::model_preview) fn shows_reach_shield(frame: &ModelGpuFrame) -> bool {
    frame.preview.reach.shield.as_ref().is_some_and(|shield| shield.settings.showing(reach_shield_damage(frame)))
}

/// What the shield's draws read this frame.
#[derive(Debug, Clone, Default)]
struct ShieldFrame {
    view_projection: [f32; 16],
    view: [f32; 16],
    camera_to_world: [f32; 16],
    pose: Vec<[f32; 4]>,
    /// The placement a level object's nodes take (`None` in the object
    /// view, whose object sits at the origin).
    transform: Option<[f32; 12]>,
    /// The engine's globals and the shield's own, by name (the shield's
    /// last, so they win).
    values: HashMap<String, Gen3Value>,
}

/// A level object's started effect's shield part
/// (`level_shield`, `effects_submit_cheap_attachments`' `shit` case): what
/// `add_effect_object` keeps of it, and what the level's draws read beside
/// the view.
#[derive(Debug)]
pub struct EffectShieldSource {
    /// The event's age over its duration (the effect object's `age`).
    pub age: f32,
    /// The part's location in the world (the effect object's point).
    pub point: [f32; 3],
    /// The object's functions at rest, which the shield's functions read by
    /// name (`eval_string_id`'s fallback).
    pub values: FunctionValues,
    /// The level's exposure in stops (`f32` bits), which the view sets.
    pub stops: Arc<AtomicU32>,
    /// The object's own shield, not an effect's: `render always`, which
    /// `object_get_active_shield_render_parameters` (the 360's 0x82B96818)
    /// returns with no damage taken, drawn at rest (`state(0, ..)`, no hit,
    /// `point` the object's bounding-sphere centre) as the object view
    /// draws its own.
    pub own: bool,
}

impl EffectShieldSource {
    /// The state its draw decompresses at `time`.
    fn state<'a>(&'a self, settings: &ShieldSettings, time: f32) -> blam_sim::render::render_shield_reach::ShieldState<'a> {
        if self.own { settings.state(0.0, time, Some(&self.values)) } else { settings.effect_state(self.age, time, Some(&self.values)) }
    }
}

/// The shield on the object's parts (module doc), in the object view
/// ([`ReachShieldMaterial::bake`]) or on a level object's started effect
/// ([`ReachShieldMaterial::level_effect`]).
pub struct ReachShieldMaterial {
    settings_of: Arc<blam_sim::render::render_shield_reach::ReachShield>,
    /// The entry its pass answers: [`SHIELD`] in the object view, the level
    /// frame's transparents entry on a level (the game adds the effect
    /// object to the transparency list, `add_effect_object_to_transparency_list`).
    entry: EntryName,
    /// A level effect's source; `None` in the object view.
    effect: Option<EffectShieldSource>,
    vertex: ShaderStage,
    fragment: ShaderStage,
    interface: Arc<blam_shade::interface::WgpuInterface>,
    textures: Vec<MaterialTexture>,
    layout: VertexLayoutId,
    /// Part `i`'s node map, when the shield mesh is split.
    maps: Option<Vec<Arc<[usize]>>>,
    frame: Mutex<Option<Arc<ShieldFrame>>>,
}

impl ReachShieldMaterial {
    fn settings(&self) -> &ShieldSettings {
        &self.settings_of.settings
    }

    /// Every uniform its pass reads, by name.
    fn uniform_names(&self) -> Vec<&str> {
        self.interface.block.as_ref().map(|block| block.members.iter().map(|member| member.name.as_str()).collect()).unwrap_or_default()
    }

    fn block_bytes(&self, block: &UniformBlock, frame: &ShieldFrame, map: Option<&[usize]>) -> Vec<u8> {
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            match member.name.as_str() {
                "View_Projection" => write_member(&mut bytes, member, &MemberValue::Matrix(frame.view_projection)),
                "View" => write_member(&mut bytes, member, &MemberValue::Matrix(frame.view)),
                "Camera_To_World" => write_member(&mut bytes, member, &MemberValue::Matrix(frame.camera_to_world)),
                "Nodes" => {
                    let rows = match map {
                        Some(map) => node_rows(member.count as usize, &mapped_pose(&frame.pose, map), frame.transform.as_ref()),
                        None => node_rows(member.count as usize, &frame.pose, frame.transform.as_ref()),
                    };
                    write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::FloatArray(rows)));
                }
                name => {
                    if let Some(value) = frame.values.get(name) {
                        // A matrix the globals carry as four columns.
                        if member.ty == ValueType::Mat4
                            && let Gen3Value::FloatArray(columns) = value
                            && columns.len() == 4
                        {
                            write_member(&mut bytes, member, &MemberValue::Matrix(std::array::from_fn(|i| columns[i / 4][i % 4])));
                        } else {
                            write_member(&mut bytes, member, &MemberValue::Value(value.clone()));
                        }
                    }
                }
            }
        }
        bytes
    }

    /// `frame`'s values drawn at `size` with `screen`'s exposure stops
    /// (module doc).
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2], screen: &Gen3ScreenSettings) {
        let size = size.map(|side| side as i32);
        let stops = screen.stops();
        let mut values: HashMap<String, Gen3Value> =
            self.uniform_names().into_iter().filter_map(|name| reach_frame_values(frame, name, size, stops).map(|value| (name.to_owned(), value))).collect();
        let settings = self.settings();
        let damage = reach_shield_damage(frame);
        let (low, high) = (frame.preview.bounds_min, frame.preview.bounds_max);
        let center = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
        let state = settings.state(damage, frame.time, frame.function_values.as_ref());
        let mut procedural_fade = 0.0;
        for (name, value) in settings.values(&state, center) {
            if name == "depth_constants" {
                procedural_fade = value[3];
                continue;
            }
            values.insert(name.to_owned(), Gen3Value::Floats(value));
        }
        let view_projection = view_projection(&frame.camera);
        let camera_to_world = camera_to_world(frame);
        let fade = fade_constants(&view_projection, &camera_to_world);
        values.insert("depth_constants".to_owned(), Gen3Value::Floats(shield_depth_constants(fade, procedural_fade)));
        let pose = frame.bones.as_deref().cloned().unwrap_or_default();
        let made = ShieldFrame { view_projection, view: view_matrix(frame), camera_to_world, pose, transform: None, values };
        *self.frame.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(made));
    }

    /// A level draw's values (`render_effect_object_callback` →
    /// `render_object_internal`): the view's matrices and the level's
    /// globals at its exposure, then the shield's own at the effect's state
    /// ([`ShieldSettings::effect_state`]) with its hit at the effect's
    /// point ([`ShieldSettings::effect_impact`]); the nodes at the bind pose
    /// under the instance's placement. `None` outside a level effect.
    fn level_frame(&self, draw: &DrawContext<'_>) -> Option<ShieldFrame> {
        use crate::app::model_preview::next::games::reach::materials::reach_level_global;
        let effect = self.effect.as_ref()?;
        let view = draw.view;
        let (view_projection, view_matrix, camera_to_world) = level_view_matrices(view);
        let stops = f32::from_bits(effect.stops.load(Ordering::Relaxed));
        let mut values: HashMap<String, Gen3Value> = self
            .uniform_names()
            .into_iter()
            .filter_map(|name| {
                let value = match name {
                    "g_exposure" => Some(Gen3Value::Floats(stops_exposure(stops))),
                    "g_alt_exposure" => Some(Gen3Value::Floats(stops_alt_exposure(stops))),
                    _ => reach_level_global(name, view, None),
                };
                value.map(|value| (name.to_owned(), value))
            })
            .collect();
        let state = effect.state(self.settings(), draw.scene.constants.view.time);
        let own = self.settings().values(&state, effect.point);
        // Below the gate the game sets nothing up and draws nothing; here
        // the draw stays and adds nothing: every colour it sums is zero.
        let glows = shield_glows(&own);
        let impact = (!effect.own).then(|| self.settings().effect_impact(&state, effect.age, effect.point));
        for (name, mut value) in own.into_iter().chain(impact.into_iter().flatten()) {
            if !glows && matches!(name, "edge_glow" | "plasma_color" | "plasma_edge_color" | "impact0_color") {
                value = [0.0; 4];
            }
            values.insert(name.to_owned(), Gen3Value::Floats(value));
        }
        let procedural_fade = match values.get("depth_constants") {
            Some(Gen3Value::Floats(value)) => value[3],
            _ => 0.0,
        };
        let fade = fade_constants(&view_projection, &camera_to_world);
        values.insert("depth_constants".to_owned(), Gen3Value::Floats(shield_depth_constants(fade, procedural_fade)));
        let transform = draw.scene.placed(draw.instance);
        Some(ShieldFrame { view_projection, view: view_matrix, camera_to_world, pose: Vec::new(), transform, values })
    }

    /// `render_object_internal`'s draw gate on a level effect's shield
    /// ([`shield_glows`]) at `time`: whether any of its colours shows.
    #[cfg(test)]
    pub fn level_effect_glows(&self, time: f32) -> bool {
        let Some(effect) = self.effect.as_ref() else { return false };
        let state = effect.state(self.settings(), time);
        shield_glows(&self.settings().values(&state, effect.point))
    }

    /// A level object's started effect's shield (module doc;
    /// `level_shield`), its pass translated through `shaders` for `depth`
    /// answering `entry`; its mesh's node maps come after
    /// ([`Self::with_maps`]).
    pub(in crate::app::model_preview) fn level_effect(
        shield: Arc<blam_sim::render::render_shield_reach::ReachShield>,
        shaders: &mut ReachShaders,
        depth: DepthConvention,
        entry: EntryName,
        effect: EffectShieldSource,
    ) -> Result<Self, String> {
        let (vertex, fragment, interface) = translate_shield(shaders, shield.settings.procedural, depth)?;
        let textures = shield_textures(&interface, &shield.settings);
        Ok(Self {
            settings_of: shield,
            entry,
            effect: Some(effect),
            vertex,
            fragment,
            interface,
            textures,
            layout: reach_skinned_layout().id(),
            maps: None,
            frame: Mutex::new(None),
        })
    }

    /// The same, its mesh split with part `i` on node map `maps[i]`.
    #[must_use]
    pub fn with_maps(mut self, maps: Option<Vec<Arc<[usize]>>>) -> Self {
        self.maps = maps;
        self
    }

    /// The `Nodes` slots its pass holds, past which a mesh is split.
    pub fn node_slots(&self) -> usize {
        shield_node_slots(&self.interface)
    }

    /// Its stages, for a frame to register.
    pub fn shader_stages(&self) -> [ShaderStage; 2] {
        [self.vertex.clone(), self.fragment.clone()]
    }
}

/// A level view's `View_Projection`, `View` and `Camera_To_World`, as the
/// level's Reach materials make them (`ReachMaterial::draw_values`).
fn level_view_matrices(view: &blam_sim::render::render_view::View) -> ([f32; 16], [f32; 16], [f32; 16]) {
    use crate::app::model_preview::next::games::halo3::materials::camera_matrices;
    let vp = view.view_projection();
    let view_projection: [f32; 16] = std::array::from_fn(|i| vp[i / 4][i % 4]);
    let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
    let (view_matrix, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
    (view_projection, view_matrix, camera_to_world)
}

/// The `Nodes` slots `interface` holds ([`DEFAULT_NODE_SLOTS`] when it
/// names none).
fn shield_node_slots(interface: &blam_shade::interface::WgpuInterface) -> usize {
    interface.block.as_ref().and_then(|block| block.members.iter().find(|member| member.name == "Nodes")).map_or(DEFAULT_NODE_SLOTS, |member| member.count as usize / 3)
}

/// The shield pass's textures in binding order ([`reach_shield_texture`]).
fn shield_textures(interface: &blam_shade::interface::WgpuInterface, settings: &ShieldSettings) -> Vec<MaterialTexture> {
    let mut bindings: Vec<_> = interface.textures.iter().collect();
    bindings.sort_by_key(|binding| binding.binding);
    bindings.iter().map(|binding| reach_shield_texture(&settings.textures, &binding.name, binding.kind)).collect()
}

/// The shield's mesh over `vertices` and `indices` with `parts`: the skinned
/// vertex, split by node maps when a vertex names a node at or past the
/// pass's spare slot (`slots − 1`), as the object's mesh is. The vertices,
/// indices, parts and (when split) each part's node map.
#[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
pub(in crate::app::model_preview) fn shield_mesh(vertices: &[RenderModelVertex], indices: &[u32], parts: Vec<MeshPart>, slots: usize) -> Result<(Vec<u8>, Vec<u32>, Vec<MeshPart>, Option<Vec<Arc<[usize]>>>), String> {
    let spare = slots.saturating_sub(1);
    let past = vertices.iter().any(|vertex| vertex.node_indices.iter().zip(vertex.node_weights).any(|(index, weight)| weight > 0.0 && index.max(0.0) as usize >= spare));
    if past {
        let split = split_by_node_maps(vertices, indices, parts, spare)?;
        Ok((reach_skinned_vertices(&split.vertices, spare)?, split.indices, split.parts, Some(split.maps)))
    } else {
        Ok((reach_skinned_vertices(vertices, spare)?, indices.to_vec(), parts, None))
    }
}

impl MaterialPasses for ReachShieldMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == self.entry).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: self.layout, interface: Some(Arc::clone(&self.interface)), state: shield_state() })
    }

    /// Never: each draw's block holds its own part's nodes.
    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == self.entry { self.textures.clone() } else { Vec::new() }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != self.entry {
            return Vec::new();
        }
        let frame = match self.effect.is_some() {
            true => self.level_frame(draw).map(Arc::new),
            false => self.frame.lock().unwrap_or_else(PoisonError::into_inner).clone(),
        };
        let (Some(block), Some(frame)) = (self.interface.block.as_ref(), frame) else { return Vec::new() };
        let map = self.maps.as_ref().and_then(|maps| maps.get(draw.part as usize));
        self.block_bytes(block, &frame, map.map(|map| &map[..]))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The shield's translated pass (61, or 119 for `procedural` UVs when it
/// translates: `ReachShield::pass`), its stages patched for `depth` and its
/// depth decode rewired.
fn translate_shield(shaders: &mut ReachShaders, procedural: bool, depth: DepthConvention) -> Result<(ShaderStage, ShaderStage, Arc<blam_shade::interface::WgpuInterface>), String> {
    let translated = if procedural {
        shaders.explicit(ReachExplicit::ShieldImpact(true), &[]).or_else(|_| shaders.explicit(ReachExplicit::ShieldImpact(false), &[]))
    } else {
        shaders.explicit(ReachExplicit::ShieldImpact(false), &[])
    }?;
    let interface = translated.interface.clone().ok_or("the shield pass has no interface")?;
    skinned_attributes_fed(&interface)?;
    let text = |id: ShaderId| shaders.stage(id).map(|stage| stage.source.clone()).ok_or_else(|| "a shield stage the translator did not keep".to_owned());
    let vertex = patch_stage(&text(translated.vertex)?, Stage::Vertex, depth)?;
    let fragment_id = translated.fragment.ok_or("the shield pass has no pixel stage")?;
    let pixel = patch_stage(&rewire_shield_depth(&text(fragment_id)?, depth)?, Stage::Pixel, depth)?;
    let stage = |source: String, fragment: bool| ShaderStage { label: "reach shield", source: StageSource::Glsl { source: Arc::from(source), fragment }, entry: "main".to_owned() };
    Ok((stage(vertex, false), stage(pixel, true), interface))
}

/// The object's shield in its scene: its material, and the instance that
/// places its mesh.
pub struct ObjectShield {
    pub material: Arc<ReachShieldMaterial>,
    pub instance: u32,
}

impl ObjectShield {
    /// `frame`'s shield, if the object has one with parts that take it,
    /// its pass translated through `shaders` for `depth`: its mesh, material
    /// and instance pushed onto `scene`; `None` with the reason in `notes`.
    pub(in crate::app::model_preview) fn build(
        frame: &ModelGpuFrame,
        shaders: &mut ReachShaders,
        depth: DepthConvention,
        scene: &mut Scene,
        notes: &mut Vec<String>,
    ) -> Option<Self> {
        let shield = frame.preview.reach.shield.clone()?;
        let id = MaterialId(scene.materials.len() as u32);
        let parts = shield_parts(frame, id);
        if parts.is_empty() {
            notes.push("the shield shows on no part".to_owned());
            return None;
        }
        let (vertex, fragment, interface) = match translate_shield(shaders, shield.settings.procedural, depth) {
            Ok(made) => made,
            Err(why) => {
                notes.push(format!("the shield pass does not translate: {why}"));
                return None;
            }
        };
        let made = shield_mesh(&frame.preview.vertices, &frame.preview.indices, parts, shield_node_slots(&interface));
        let (vertices, indices, parts, maps) = match made {
            Ok(made) => made,
            Err(why) => {
                notes.push(format!("the shield's vertices: {why}"));
                return None;
            }
        };
        let layout = reach_skinned_layout();
        let textures = shield_textures(&interface, &shield.settings);
        let material = Arc::new(ReachShieldMaterial { settings_of: shield, entry: SHIELD, effect: None, vertex, fragment, interface, textures, layout: layout.id(), maps, frame: Mutex::new(None) });
        let bounds = Aabb { min: frame.preview.bounds_min, max: frame.preview.bounds_max };
        scene.materials.push(MaterialEntry { passes: material.clone() });
        scene.meshes.push(MeshEntry { desc: MeshDesc { layout, vertices: Arc::from(vertices), indices: Arc::from(indices), parts, streams: Vec::new(), bounds } });
        scene.instances.push(Instance {
            mesh: MeshId((scene.meshes.len() - 1) as u32),
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: REACH_SHIELD_TAGS,
            pick: PickId::NONE,
        });
        let instance = (scene.instances.len() - 1) as u32;
        notes.push(format!("the shield: {} parts", scene.meshes.last().map_or(0, |mesh| mesh.desc.parts.len())));
        Some(Self { material, instance })
    }

    pub fn register(&self, cache: &mut ShaderCache) {
        cache.register(self.material.vertex.clone());
        cache.register(self.material.fragment.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `shield_pass_state`: `ONE, ONE` on every channel, no depth written,
    /// no face culled; the stage attaches the depth read only over the
    /// accumulation and selects the shield's mesh alone. The control: the
    /// object's own tag is not the shield's.
    #[test]
    fn the_shield_adds_over_the_depth_without_writing_it() {
        let state = shield_state();
        let blend = state.blend[0].state().expect("a blend");
        assert_eq!((blend.color.src_factor, blend.color.dst_factor), (wgpu::BlendFactor::One, wgpu::BlendFactor::One));
        assert_eq!(blend.color, blend.alpha);
        assert!(!state.depth_write);
        assert_eq!(state.cull, CullKey::NONE);
        let stage = shield_stage();
        assert!(stage.depth_read_only);
        assert_eq!((stage.targets.color.clone(), stage.targets.depth), (vec![TargetRef::Hdr], Some(TargetRef::Depth)));
        assert_eq!((stage.select.tags, stage.entry), (REACH_SHIELD_TAGS, SHIELD));
        assert!(!REACH_SHIELD_TAGS.intersects(DrawableTags::OBJECT));
    }

    /// On a level's view (a free camera: reversed infinite, `Direct` depth)
    /// the matrices the level shield makes ([`level_view_matrices`]) give a
    /// decode that reads a stored depth back as the distance along the
    /// view (`View::depth_of`), the shader's arithmetic for `Direct`. The
    /// control: the object view's `GlFixup` reading of the same stored value
    /// misses.
    #[test]
    fn a_level_shield_reads_the_levels_depth_back() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let camera = FlyingCamera { position: blam_tags::math::RealPoint3d { x: 10.0, y: -4.0, z: 2.0 }, yaw: 0.7, pitch: -0.2, fov_y: 1.2, speed: 1.0 };
        let view = camera.view([640, 360]);
        assert_eq!(view.depth, DepthConvention::Direct);
        let (view_projection, _, camera_to_world) = level_view_matrices(&view);
        let constants = shield_depth_constants(fade_constants(&view_projection, &camera_to_world), 0.5);
        let decode = |q: f32| (constants[0] + q * constants[1]) / (q * constants[2] + (1.0 - constants[2]));
        for distance in [0.5f32, 6.0, 90.0] {
            let p: [f32; 3] = std::array::from_fn(|k| view.position[k] + view.forward[k] * distance + [0.3, -0.2, 0.1][k]);
            let clip = view.clip(p);
            let stored = clip[2] / clip[3];
            let along = view.depth_of(p);
            let decoded = decode(stored);
            assert!((decoded - along).abs() < along * 1e-3, "{distance}: {decoded} against {along}");
            let fixup = decode(1.0 - 2.0 * stored);
            assert!((fixup - along).abs() > along * 1e-2, "control: the GL reading misses ({fixup} against {along})");
        }
    }

    /// The vertex stage's renamed samplers read the oscillation maps, the
    /// pixel stage's the noise, by the GL preview's uniforms; the depth
    /// reads the frame's depth; an unknown name falls back (the control).
    #[test]
    fn the_shield_binds_oscillation_and_noise_apart() {
        assert_eq!(shield_map_uniform("GlobalTexture_shield_oscillation_texture1"), Some(OSCILLATION[0]));
        assert_eq!(shield_map_uniform("GlobalTexture_shield_oscillation_texture2"), Some(OSCILLATION[1]));
        assert_eq!(shield_map_uniform("GlobalTexture_shield_impact_noise_texture1"), Some(PLASMA[0]));
        assert_eq!(shield_map_uniform("GlobalTexture_shield_impact_noise_texture2"), Some(PLASMA[1]));
        assert_eq!(shield_map_uniform("GlobalTexture_depth_buffer"), None);
        assert_eq!(reach_shield_texture(&[], "GlobalTexture_depth_buffer", InterfaceTextureKind::D2).frame_target(), Some(TargetRef::Depth));
        assert_eq!(reach_shield_texture(&[], "GlobalTexture_shield_impact_noise_texture1", InterfaceTextureKind::D2).frame_target(), None);
    }

    /// The rewired decode gives back the distance along the view from the
    /// eye for a stored depth (the shader's arithmetic, with
    /// `depth_constants` as baked), for a reversed-depth camera; a stage
    /// without the decode is refused (the control).
    #[test]
    fn the_depth_fade_reads_the_frames_depth_back() {
        // A GL projection (near 0.1, far 100, 1:1) looking down −z from the
        // origin: the camera's backward axis is +z, of length 1.
        let (near, far) = (0.1f32, 100.0f32);
        let mut vp = [0.0f32; 16];
        vp[0] = 1.0;
        vp[5] = 1.0;
        vp[10] = -(far + near) / (far - near);
        vp[11] = -1.0;
        vp[14] = -2.0 * far * near / (far - near);
        let mut camera_to_world = [0.0f32; 16];
        for axis in 0..3 {
            camera_to_world[axis * 4 + axis] = 1.0;
        }
        camera_to_world[15] = 1.0;
        let constants = shield_depth_constants(fade_constants(&vp, &camera_to_world), 0.25);
        assert_eq!(constants[3], 0.25, "the procedural fade stays in .w");
        for distance in [0.5f32, 3.0, 40.0] {
            let z = vp[10] * -distance + vp[14];
            let w = distance;
            // `GlFixup` stores (w − z) / 2w.
            let stored = (w - z) / (2.0 * w);
            let q = 1.0 - 2.0 * stored;
            let decoded = (constants[0] + q * constants[1]) / (q * constants[2] + (1.0 - constants[2]));
            assert!((decoded - distance).abs() < distance * 1e-3, "{distance}: {decoded}");
        }
        let text = format!("void main() {{\n{DEPTH_DECODE_LINE}\n}}\n");
        let rewired = rewire_shield_depth(&text, DepthConvention::GlFixup).unwrap();
        assert!(rewired.contains("(1.0 - 2.0 * l_depth_value.x)") && !rewired.contains(DEPTH_DECODE_LINE));
        assert!(rewire_shield_depth("void main() {}\n", DepthConvention::GlFixup).is_err());
    }
}

/// The kit check: explicit 61 (and 119 where the kit has it) translates
/// on the skinned vertex, links with the oscillation samplers apart, and
/// validates in naga.
#[cfg(test)]
mod kit {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    use blam_shade::hlsl::naga_check::naga_check;

    /// With the Reach kit: the shield pass's stages, as drawn, validate; its
    /// pixel stage held the depth decode the rewire needs; its textures name
    /// the vertex stage's oscillation samplers apart from the pixel stage's
    /// noise (the control: an unrenamed pass would bind one name for both).
    #[test]
    fn the_reach_shield_pass_validates_in_naga() {
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("the_reach_shield_pass_validates_in_naga: kit skipped (no Reach kit)");
            return;
        };
        let mut shaders = ReachShaders::new(&source);
        for procedural in [false, true] {
            let made = translate_shield(&mut shaders, procedural, DepthConvention::GlFixup);
            let (vertex, fragment, interface) = match made {
                Ok(made) => made,
                Err(why) if procedural => {
                    eprintln!("NOTE the procedural shield pass: {why}");
                    continue;
                }
                Err(why) => panic!("{why}"),
            };
            for (stage, kind) in [(&vertex, Stage::Vertex), (&fragment, Stage::Pixel)] {
                let StageSource::Glsl { source, .. } = &stage.source else { panic!("a GLSL stage") };
                naga_check(source, kind).unwrap_or_else(|why| panic!("{why}"));
            }
            let names: Vec<_> = interface.textures.iter().map(|texture| texture.name.clone()).collect();
            let uniforms: Vec<_> = interface.block.iter().flat_map(|block| block.members.iter().map(|member| member.name.clone())).collect();
            eprintln!("NOTE shield pass (procedural {procedural}): textures {names:?}; uniforms {uniforms:?}");
            assert!(names.iter().any(|name| shield_map_uniform(name) == Some(OSCILLATION[0])), "{names:?}");
            assert!(names.iter().any(|name| shield_map_uniform(name) == Some(PLASMA[0])), "{names:?}");
            assert!(uniforms.iter().any(|name| name == "depth_constants"), "{uniforms:?}");
        }
    }
}
