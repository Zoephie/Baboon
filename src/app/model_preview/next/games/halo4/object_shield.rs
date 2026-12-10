//! Halo 4's shield impact on the wgpu object frame (SW-H4b): the GL
//! preview's `H4Game::draw_shield` (`h4::composite`, `c_render_shield::
//! render_object_internal`, X360 0x83AE5FD8, MCC 0x1408EE840) through
//! `Gen3State::draw_shield_parts`.
//!
//! - **When** (`draw_shield`): the object has a `shield_impact`
//!   (`H4Features::shield`, `read_h4_shield`) and it shows at the frame's
//!   `current_shield_damage` (`ShieldSettings::showing`).
//! - **Parts** (`shield_parts`): every batch of `frame.shield_batches` whose
//!   material takes the shield (`draws_shield`: shield-only parts, and
//!   ordinary ones that do not refuse it, decals too), in their own mesh
//!   (the shield-only parts are not among the visible ones), split by node
//!   maps as the object's is when its nodes pass the skinning matrices'.
//! - **Pass** (`h4_shield_pass`): `rasterizer_globals`' explicit shader 61,
//!   technique 0 (no hit lands for technique 1's blob), its vertex stage
//!   from the `skinned` pass and its pixel stage from `_default`, both from
//!   the explicit pixel shader's `material_shader`, translated with the wgpu
//!   back end and linked ([`translate_shield_pass`]). `ComputeDepthFade`'s
//!   decode reads this frame's depth as the particles' does
//!   (`effects::halo4_material::depth_decode`, `fade_constants`: the GL
//!   preview's `rewire_depth_fade`).
//! - **Values** (`draw_pass`'s order): the view's matrices and the pose,
//!   the engine's globals (`h4_frame_values`), then the shield's own
//!   (`H4Shield::values`: vitality full, no hit, the preview's bounds'
//!   centre) and `psDepthConstants`. The part's own material's values are
//!   not read `[deviation, named: the GL preview's `draw_pass` also hands
//!   the shield pass the part's material values and submit functions; the
//!   shield pass names none of them in the kit's explicit 61]`.
//! - **Maps**: the shield's noise textures under Halo 4's names
//!   (`read_h4_shield`'s renames; a `LocalTexture_` prefix stripped as the
//!   GL binder strips it), the frame's depth for `psDepthSampler_texture`
//!   and `depth_buffer`.
//! - **State** (`shield_pass_state`): `ONE, ONE` on every channel, depth
//!   tested against everything drawn so far and not written (the stage's
//!   depth attached read only, so the pass may sample it), no face culled.
//! - **Order**: after the transparents and the fringe, before the sprites
//!   left after them and the bloom (`Gen3State::draw`: `shield_impact` then
//!   `game.shield`, then the rest of the sprites).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::materials::{H4_SKINNED_STRIDE, h4_skinned_layout, normal_axis, skinned_attributes_fed, write_mat3, write_mat4x3};
use super::object_frame::h4_skinned_vertices;
use super::shaders::H4Shaders;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::gen3::pipeline::{SHIELD_DAMAGE, camera_to_world, view_projection};
use crate::app::model_preview::gen3::shaders::{Gen3Texture, Gen3Value};
use crate::app::model_preview::gen3::shield::draws_shield;
use crate::app::model_preview::h4::lighting::h4_frame_values;
use crate::app::model_preview::h4::materials::shaders::{ExplicitStage, h4_explicit_path};
use crate::app::model_preview::h4::shield::H4Shield;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::cache::shaders::{ShaderCache, ShaderStage, StageSource};
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::effects::halo4_material::{bound_texture, fade_constants, patch_pixel, sampler_groups};
use crate::app::model_preview::next::games::halo2::screen::screen_instance;
use crate::app::model_preview::next::games::halo3::materials::{MemberValue, node_rows, patch_stage, write_member};
use crate::app::model_preview::next::games::reach::materials::mapped_pose;
use crate::app::model_preview::next::games::reach::object_frame::split_by_node_maps;
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey};
use crate::app::model_preview::next::gpu::{PassState, ShaderId, VertexLayoutId};
use crate::app::model_preview::next::scene::bounds::Aabb;
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::{DrawContext, DrawableTags, EntryName, Instance, MaterialId, MaterialPasses, MeshDesc, MeshId, MeshPart, PartKind, PassRef, VertexKind};
use crate::app::model_preview::next::stages::{DrawOrder, PassFilter, Select, StageDesc, StageKind, TargetRef, TargetSet};
use crate::core::hlsl::emit::{Backend, Stage, TranslateOptions, Translated, link, translate};
use crate::core::hlsl::parse::Program;
use crate::core::shader_interface::{TextureKind as InterfaceTextureKind, UniformBlock, ValueType, WgpuInterface};

/// `rasterizer_globals`' explicit shader 61, `shield_impact`.
pub const SHIELD_IMPACT: usize = 61;

/// The shield's mesh: drawn only by the shield stage.
pub const SHIELD_TAGS: DrawableTags = DrawableTags::SHIELD;

/// The shield's entry.
pub const SHIELD: EntryName = EntryName("halo4_object_shield");

/// `shield_pass_state`: `ONE, ONE` added on colour and alpha, every channel
/// written, depth tested (reversed: `GreaterEqual`, GL's `LEQUAL`) and not
/// written, both faces.
pub fn shield_state() -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    PassState { cull: CullKey::NONE, ..PassState::blended(BlendKey::new(Some(wgpu::BlendState { color: add, alpha: add }))) }
}

/// The shield's stage: the accumulation, the scene's depth attached read
/// only (tested, and sampled by the depth fade).
pub fn shield_stage() -> StageDesc {
    StageDesc {
        name: "halo4 shield",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: SHIELD_TAGS, pass: PassFilter::All },
        entry: SHIELD,
        order: DrawOrder::StateSorted,
        depth_read_only: true,
        ..StageDesc::default()
    }
}

/// One stage of technique `index`'s `pass` (an explicit shader's unnamed
/// techniques, picked by place: `h4::materials::shaders::translate_technique`),
/// with the wgpu back end.
fn indexed_stage(program: &Program, index: usize, pass: &str, stage: Stage, states: &[(&str, u32)]) -> Result<Translated, String> {
    let stage_name = if stage == Stage::Vertex { "vs" } else { "ps" };
    let technique = program.techniques.get(index).ok_or_else(|| format!("no technique {index}"))?;
    let (_, shaders) = technique.passes.iter().find(|(name, _)| &**name == pass).ok_or_else(|| format!("no pass {pass} in technique {index}"))?;
    let shader = shaders.iter().find(|shader| &*shader.stage == stage_name).ok_or_else(|| format!("no {stage_name} in technique {index}/{pass}"))?;
    translate(
        program,
        &shader.function,
        stage,
        &TranslateOptions { arguments: &shader.arguments, backend: Backend::Wgpu450, sampler_states: states, ..TranslateOptions::default() },
    )
}

/// The shield's translated pass: both stages as the renderer draws them and
/// what they bind.
#[derive(Clone)]
pub struct ShieldPass {
    pub vertex: ShaderStage,
    pub fragment: ShaderStage,
    pub interface: Arc<WgpuInterface>,
}

/// Explicit 61's technique 0 as `h4_shield_pass` picks it (module doc), its
/// maps sharing sampler slots by `states`, patched for `depth`, fed from
/// the Halo 4 skinned vertex.
pub fn translate_shield_pass(shaders: &mut H4Shaders, reader: &TagReader, states: &[(&str, u32)], depth: DepthConvention) -> Result<ShieldPass, String> {
    let path = h4_explicit_path(reader, SHIELD_IMPACT, ExplicitStage::Pixel)?;
    let program = shaders.program(&path)?;
    let vertex = indexed_stage(&program, 0, "skinned", Stage::Vertex, states)?;
    let pixel = indexed_stage(&program, 0, "_default", Stage::Pixel, states)?;
    let linked = link(&vertex, &pixel, states).map_err(|why| format!("{path}: {why}"))?;
    skinned_attributes_fed(&linked.interface).map_err(|why| format!("{path}: {why}"))?;
    let vertex = patch_stage(&linked.vertex, Stage::Vertex, depth).map_err(|why| format!("{path}: {why}"))?;
    let pixel = patch_pixel(&linked.pixel, depth).map_err(|why| format!("{path}: {why}"))?;
    let stage = |text: String, fragment: bool| ShaderStage { label: "halo4 shield", source: StageSource::Glsl { source: Arc::from(text), fragment }, entry: "main".to_owned() };
    Ok(ShieldPass { vertex: stage(vertex, false), fragment: stage(pixel, true), interface: Arc::new(linked.interface) })
}

/// The texture binding `name` of `kind` reads (the GL binder's order for
/// the shield pass): the frame's depth for the depth fade, else the
/// shield's own map by its name (a `LocalTexture_` prefix stripped), else
/// the fallback (`bound_texture`).
pub fn shield_texture(textures: &[Gen3Texture], name: &str, kind: InterfaceTextureKind) -> MaterialTexture {
    if name == "depth_buffer" {
        return bound_texture(textures, "psDepthSampler_texture", kind, Some(TargetRef::Depth));
    }
    let own = name.strip_prefix("LocalTexture_").filter(|stripped| textures.iter().any(|texture| texture.uniform == *stripped)).unwrap_or(name);
    bound_texture(textures, own, kind, Some(TargetRef::Depth))
}

/// The parts of `frame` that take the shield (`shield_parts`), as parts on
/// the preview's index buffer, all drawn by `material`.
pub(in crate::app::model_preview) fn shield_parts(frame: &ModelGpuFrame, material: MaterialId) -> Vec<MeshPart> {
    let Some(textures) = frame.textures.as_ref() else { return Vec::new() };
    frame
        .shield_batches
        .iter()
        .filter_map(|&index| frame.preview.batches.get(index))
        .filter(|batch| {
            let index = usize::from(batch.material_index);
            textures.get(index).is_some_and(|resolved| resolved.gen3.as_ref().is_some_and(|gen3| draws_shield(resolved.shield_only, resolved.never_shield, gen3.decal)))
        })
        .map(|batch| MeshPart { index_start: batch.index_start, index_count: batch.index_count, material, kind: PartKind::Transparent, sort: None })
        .collect()
}

/// What the shield's draws read this frame.
#[derive(Debug, Clone, Default)]
struct ShieldFrame {
    view_projection: [f32; 16],
    camera_to_world: [f32; 16],
    pose: Vec<[f32; 4]>,
    /// The engine's globals and the shield's own, by name (the shield's
    /// last, so they win).
    values: HashMap<String, Gen3Value>,
    depth_constants: [f32; 4],
}

/// The shield on the object's parts (module doc).
pub struct H4ShieldMaterial {
    shield: Arc<H4Shield>,
    pass: ShieldPass,
    textures: Vec<MaterialTexture>,
    layout: VertexLayoutId,
    /// Part `i`'s node map, when the shield mesh is split.
    maps: Option<Vec<Arc<[usize]>>>,
    frame: Mutex<Option<Arc<ShieldFrame>>>,
}

impl H4ShieldMaterial {
    pub fn register(&self, cache: &mut ShaderCache) {
        cache.register(self.pass.vertex.clone());
        cache.register(self.pass.fragment.clone());
    }

    /// Every uniform its pass reads, by name.
    pub fn uniform_names(&self) -> Vec<&str> {
        self.pass.interface.block.as_ref().map(|block| block.members.iter().map(|member| member.name.as_str()).collect()).unwrap_or_default()
    }

    fn block_bytes(&self, block: &UniformBlock, frame: &ShieldFrame, map: Option<&[usize]>) -> Vec<u8> {
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            match member.name.as_str() {
                "vs_view_view_projection_matrix" => write_member(&mut bytes, member, &MemberValue::Matrix(frame.view_projection)),
                "vs_view_camera_to_world_matrix" | "ps_camera_to_world_matrix" => write_member(&mut bytes, member, &MemberValue::Matrix(frame.camera_to_world)),
                "ps_worldspace_normal_axis" => write_mat3(&mut bytes, member, &normal_axis(&frame.camera_to_world)),
                "vs_model_skinning_matrices" => {
                    let rows = match map {
                        Some(map) => node_rows(member.count as usize, &mapped_pose(&frame.pose, map), None),
                        None => node_rows(member.count as usize, &frame.pose, None),
                    };
                    write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::FloatArray(rows)));
                }
                "psDepthConstants" => write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::Floats(frame.depth_constants))),
                name => match frame.values.get(name) {
                    Some(Gen3Value::FloatArray(rows)) if member.ty == ValueType::Mat4x3 => write_mat4x3(&mut bytes, member, rows),
                    Some(value) => write_member(&mut bytes, member, &MemberValue::Value(value.clone())),
                    None => {}
                },
            }
        }
        bytes
    }

    /// `frame`'s values drawn at `size` (module doc).
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        let size = size.map(|side| side as i32);
        let mut values: HashMap<String, Gen3Value> =
            self.uniform_names().into_iter().filter_map(|name| h4_frame_values(frame, name, size, 0.0).map(|value| (name.to_owned(), value))).collect();
        let damage = shield_damage(frame);
        let (low, high) = (frame.preview.bounds_min, frame.preview.bounds_max);
        let center = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
        for (name, value) in self.shield.values(damage, frame.time, frame.function_values.as_ref(), center) {
            values.insert(name.to_owned(), Gen3Value::Floats(value));
        }
        let view_projection = view_projection(&frame.camera);
        let camera_to_world = camera_to_world(frame);
        let depth_constants = fade_constants(&view_projection, &camera_to_world);
        let pose = frame.bones.as_deref().cloned().unwrap_or_default();
        *self.frame.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(ShieldFrame { view_projection, camera_to_world, pose, values, depth_constants }));
    }
}

impl MaterialPasses for H4ShieldMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == SHIELD).then(|| PassRef {
            vertex: self.pass.vertex.id(),
            fragment: Some(self.pass.fragment.id()),
            layout: self.layout,
            interface: Some(Arc::clone(&self.pass.interface)),
            state: shield_state(),
        })
    }

    /// Never: each draw's block holds its own part's nodes.
    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == SHIELD { self.textures.clone() } else { Vec::new() }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != SHIELD {
            return Vec::new();
        }
        let (Some(block), Some(frame)) = (self.pass.interface.block.as_ref(), self.frame.lock().unwrap_or_else(PoisonError::into_inner).clone()) else { return Vec::new() };
        let map = self.maps.as_ref().and_then(|maps| maps.get(draw.part as usize));
        self.block_bytes(block, &frame, map.map(|map| &map[..]))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.pass.vertex, &self.pass.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The frame's `current_shield_damage` (0 when nothing sets it).
pub(in crate::app::model_preview) fn shield_damage(frame: &ModelGpuFrame) -> f32 {
    frame.function_values.as_ref().and_then(|values| values.get(SHIELD_DAMAGE)).copied().unwrap_or(0.0)
}

/// Whether `frame`'s object shows its shield (`draw_shield`'s gate).
pub(in crate::app::model_preview) fn shows_shield(frame: &ModelGpuFrame) -> bool {
    frame.preview.h4.shield.as_ref().is_some_and(|shield| shield.settings.showing(shield_damage(frame)))
}

/// The object's shield: its material and mesh, placed by
/// [`H4ObjectShield::instance`].
pub struct H4ObjectShield {
    pub material: Arc<H4ShieldMaterial>,
    pub mesh: MeshDesc,
}

impl H4ObjectShield {
    /// `frame`'s shield if it shows and has parts, its pass translated
    /// through `shaders` for `depth`, its parts drawn by scene material
    /// `id`, skinned through `spare + 1` node slots (split by node maps
    /// where a part's nodes pass them); `None` with the reason in `notes`.
    pub(in crate::app::model_preview) fn new(
        source: &crate::core::source::TagSource,
        frame: &ModelGpuFrame,
        shaders: &mut H4Shaders,
        depth: DepthConvention,
        id: MaterialId,
        notes: &mut Vec<String>,
    ) -> Option<Self> {
        let shield = frame.preview.h4.shield.clone()?;
        if !shield.settings.showing(shield_damage(frame)) {
            return None;
        }
        let parts = shield_parts(frame, id);
        if parts.is_empty() {
            notes.push("the shield shows on no part".to_owned());
            return None;
        }
        let groups = sampler_groups(&shield.textures);
        let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        let reader = TagReader::new(source);
        let pass = match translate_shield_pass(shaders, &reader, &states, depth) {
            Ok(pass) => pass,
            Err(why) => {
                notes.push(format!("the shield pass does not translate: {why}"));
                return None;
            }
        };
        let slots = pass
            .interface
            .block
            .as_ref()
            .and_then(|block| block.members.iter().find(|member| member.name == "vs_model_skinning_matrices"))
            .map_or(70, |member| member.count as usize / 3);
        let spare = slots.saturating_sub(1);
        let past = frame.preview.vertices.iter().any(|vertex| vertex.node_indices.iter().zip(vertex.node_weights).any(|(index, weight)| weight > 0.0 && index.max(0.0) as usize >= spare));
        let (vertices, indices, parts, maps) = if past {
            let split = match split_by_node_maps(&frame.preview.vertices, &frame.preview.indices, parts, spare) {
                Ok(split) => split,
                Err(why) => {
                    notes.push(format!("the shield's parts do not split by node maps: {why}"));
                    return None;
                }
            };
            (h4_skinned_vertices(&split.vertices, spare), split.indices, split.parts, Some(split.maps))
        } else {
            (h4_skinned_vertices(&frame.preview.vertices, spare), frame.preview.indices.clone(), parts, None)
        };
        let vertices = match vertices {
            Ok(vertices) => vertices,
            Err(why) => {
                notes.push(format!("the shield's vertices: {why}"));
                return None;
            }
        };
        debug_assert_eq!(vertices.len() % H4_SKINNED_STRIDE as usize, 0);
        let layout = h4_skinned_layout();
        let textures = {
            let mut bindings: Vec<_> = pass.interface.textures.iter().collect();
            bindings.sort_by_key(|binding| binding.binding);
            bindings.iter().map(|binding| shield_texture(&shield.textures, &binding.name, binding.kind)).collect()
        };
        let material = Arc::new(H4ShieldMaterial { shield, pass, textures, layout: layout.id(), maps, frame: Mutex::new(None) });
        let bounds = Aabb { min: frame.preview.bounds_min, max: frame.preview.bounds_max };
        let mesh = MeshDesc { layout, vertices: Arc::from(vertices), indices: Arc::from(indices), parts, streams: Vec::new(), bounds };
        Some(Self { material, mesh })
    }

    /// The shield mesh's instance (mesh `mesh`), at the object's place.
    pub fn instance(mesh: MeshId) -> Instance {
        Instance { tags: SHIELD_TAGS, ..screen_instance(mesh) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `shield_pass_state`'s calls: `ONE, ONE` on every channel, no depth
    /// written, no face culled, depth tested; the stage attaches the depth
    /// read only (the pass samples it) over the accumulation. The control:
    /// the object lights' add culls as the model does and is not this state.
    #[test]
    fn the_shield_adds_over_the_depth_without_writing_it() {
        let state = shield_state();
        let blend = state.blend[0].state().expect("a blend");
        assert_eq!(blend.color.src_factor, wgpu::BlendFactor::One);
        assert_eq!(blend.color.dst_factor, wgpu::BlendFactor::One);
        assert_eq!(blend.color, blend.alpha);
        assert!(!state.depth_write);
        assert_eq!(state.cull, CullKey::NONE);
        assert_eq!(state.write_mask, [wgpu::ColorWrites::ALL.bits() as u8; 4]);
        assert_ne!(super::super::materials::spotlight_state(false), state);
        let stage = shield_stage();
        assert!(stage.depth_read_only);
        assert_eq!((stage.targets.color.clone(), stage.targets.depth), (vec![TargetRef::Hdr], Some(TargetRef::Depth)));
        assert_eq!((stage.select.tags, stage.entry), (SHIELD_TAGS, SHIELD));
        assert_eq!(DrawableTags::NAMED.iter().filter(|t| t.intersects(SHIELD_TAGS)).count(), 1);
    }

    /// The depth fade reads the frame's depth by either name; a map is found
    /// under its `LocalTexture_` name; an unknown one falls back (not the
    /// depth: the control).
    #[test]
    fn the_shield_binds_its_depth_and_maps_by_name() {
        let depth = shield_texture(&[], "depth_buffer", InterfaceTextureKind::D2);
        assert_eq!(depth.frame_target(), Some(TargetRef::Depth));
        let sampled = shield_texture(&[], "psDepthSampler_texture", InterfaceTextureKind::D2);
        assert_eq!(sampled.frame_target(), Some(TargetRef::Depth));
        let missing = shield_texture(&[], "shield_impact_noise_texture1_texture", InterfaceTextureKind::D2);
        assert_eq!(missing.frame_target(), None);
    }
}

/// The gate's kit check: explicit 61's pass translates, links and
/// validates in naga.
#[cfg(test)]
mod kit {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    use crate::core::hlsl::wgpu_tests::{block_disagreement, naga_check};

    /// With the Halo 4 kit: the shield pass's two stages parse and validate
    /// and agree with the interface; it reads the skinning matrices and the
    /// depth fade's constants (the control: technique 0 has no `world`
    /// vertex pass the object would draw from, which is refused).
    #[test]
    fn the_halo4_shield_pass_validates_in_naga() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("the_halo4_shield_pass_validates_in_naga: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&source);
        let reader = TagReader::new(&source);
        let pass = translate_shield_pass(&mut shaders, &reader, &[], DepthConvention::GlFixup).unwrap_or_else(|why| panic!("{why}"));
        // The stages as drawn carry the executor's header members first in
        // their block (`patch_stage`), which the interface leaves out (the
        // executor writes them): they validate, and hold the header.
        for (stage, kind) in [(&pass.vertex, Stage::Vertex), (&pass.fragment, Stage::Pixel)] {
            let StageSource::Glsl { source, .. } = &stage.source else { panic!("a GLSL stage") };
            naga_check(source, kind).unwrap_or_else(|why| panic!("{why}"));
            assert!(source.contains("mat4 baboon_draw_view_projection;"), "the drawn stage holds the executor's header");
        }
        // The linked stages, before the patch, agree with the interface
        // member by member (the materials' kit tests check the same).
        let path = h4_explicit_path(&reader, SHIELD_IMPACT, ExplicitStage::Pixel).unwrap();
        let program = shaders.program(&path).unwrap();
        let vertex = indexed_stage(&program, 0, "skinned", Stage::Vertex, &[]).unwrap_or_else(|why| panic!("{why}"));
        let pixel = indexed_stage(&program, 0, "_default", Stage::Pixel, &[]).unwrap_or_else(|why| panic!("{why}"));
        let linked = link(&vertex, &pixel, &[]).unwrap_or_else(|why| panic!("{why}"));
        for (source, kind) in [(&linked.vertex, Stage::Vertex), (&linked.pixel, Stage::Pixel)] {
            let module = naga_check(source, kind).unwrap_or_else(|why| panic!("{why}"));
            assert_eq!(block_disagreement(&module, &linked.interface), None);
        }
        let names: Vec<_> = pass.interface.block.iter().flat_map(|block| block.members.iter().map(|member| member.name.clone())).collect();
        eprintln!("NOTE shield pass uniforms: {names:?}; textures {:?}", pass.interface.textures.iter().map(|t| t.name.clone()).collect::<Vec<_>>());
        assert!(names.iter().any(|name| name == "vs_model_skinning_matrices"), "{names:?}");
        assert!(!names.iter().any(|name| name.starts_with("baboon_draw_")), "the interface leaves the header to the executor: {names:?}");
        assert!(indexed_stage(&program, 0, "no_such_pass", Stage::Vertex, &[]).is_err());
    }
}
