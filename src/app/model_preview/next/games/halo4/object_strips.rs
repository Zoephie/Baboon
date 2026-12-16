//! Halo 4's light volumes and point-to-point tracers on the wgpu object frame
//! (S2-H4): the GL preview's state-strip effects (`H4Game::draw_own_sprite`'s
//! `Gen3Sprite::Volume` and `Gen3Sprite::Tracer`, through
//! `h4::effects::gl::draw_state_effect`), each drawn through its material's
//! own pass translated with the wgpu back end, as FX-4's particles are
//! (`effects::halo4_material`).
//!
//! - **Light volumes** (`c_light_volume_gpu::render`, X360 0x829E5DA0, MCC
//!   0x1408ECFD0; `h4::effects::light_volume_pass`): every
//!   `preview.gen3.light_volumes` entry with a Halo 4 material
//!   (`Gen3LightVolumeAt::h4_material`), shown, and drawing this frame
//!   (`h4_draw`). The material's `_default` technique, its `light_volume`
//!   vertex pass and `_default` pixel pass. One four-vertex strip per
//!   profile (`DefaultLightVolumeVS`: `input.index = instance_id · 4 +
//!   quad_index`, `quad_index = vertex_id ^ ((vertex_id & 2) >> 1)`): here a
//!   list of every profile's strip (`billboard_indices`) with `SV_InstanceID`
//!   read as 0, so `SV_VertexID` runs over every profile's corners and the
//!   shader's own split finds the profile (the particles' rule).
//!   `vs_lightVolumeOverallState` member by member (`SetMaterialState`, X360
//!   0x82B96320, the GL preview's `each_overall_member`), the strip's rows
//!   in order, `light_volume_index_range` = (0, profiles).
//! - **Tracers** (`TracerGpu::Render`, X360 0x83B3E870, MCC 0x1408E9A10;
//!   `h4::effects::tracer_pass`): every point-to-point
//!   `preview.h4.tracers` entry, shown, drawing this frame
//!   (`H4TracerAt::draw`, a pure function of the frame) with more than one
//!   profile. The `tracer` vertex pass. `strips` instances of a `2N`-vertex
//!   strip (`DefaultTracerVS`: `input.index = instance_index · N · 2 +
//!   raw_index`): here a list of every strip's triangles (`model_indices`)
//!   with the instance read as 0. `vs_tracerOverallState` member by member
//!   (`SetMaterialState`, X360 0x829E14B0), its first eighteen inputs.
//! - **Shared** (`draw_state_effect`): what every Halo 4 effect gives a
//!   uniform (`halo4_material::object_effect_value`: the view's matrices and
//!   globals, the blend constant, the exposures, the soft fade's decode),
//!   the material's per-draw values (`material_functions`: its submit at
//!   `H4Draw::Lit` for the owner) and its bake; its maps and the scene's
//!   depth by name; its state (`H4EffectGl::begin`: the material's blend,
//!   depth tested and not written, both faces, colour without alpha).
//! - **Order**: drawn among the object's transparent parts, far to near by
//!   sort layer, each at its origin (a tracer's pulled nearer by its sort
//!   bias): the GL preview's `Gen3State::transparents` draws, before each
//!   blended part, every sprite farther than it (`draw_sprites(..,
//!   SpriteStage::FartherThan(distance))`, the volumes and own sprites
//!   sorted by `SpritePass::sorted`), so a nearer alpha-blended part lies
//!   over the volume. Here the strip's instance is an object's
//!   ([`STRIP_TAGS`]) answering the transparents' entry ([`STRIP_ENTRY`]),
//!   so the transparents stage sorts it with the parts (the stage's depth
//!   attached read only: the pass samples it, and GL's blended parts write
//!   none, `blended_material_state`) `[F3-H4RE: in the particle stage, after
//!   every transparent, the plasma turret's tripod volume lay over its
//!   alpha-blended lights, ui and plasma parts: 20.58% matched on its
//!   pixels, ours brighter by 11-14 steps]`.
//!
//! The states go in the storage buffer the pass names, each element as wide
//! as the translated loader reads it (`hlsl_load_…_<buffer>`'s `i * N`),
//! padded with zero states to the mesh's capacity (a zero profile has no
//! size and no colour).
//!
//! Not carried `[named]`: trailing tracers (their profiles come from the GL
//! preview's trail simulation, `h4.trails`, run frame by frame: a still
//! frame has no history to lay them from); an attachment's onset is 0, as a
//! still frame's functions have been as they are from the first frame
//! (`EffectOnsets::of` on its first call); a volume whose profile count grows
//! past twice its count at attach, or a tracer whose strips or profiles
//! change after attach, draws what the attach's mesh holds.

#[allow(unused_imports)]
use crate::app::model_preview::h4::tracers::{H4TracerDraws as _, H4TracerFieldDraw as _, H4TracerMaterial as _};
use crate::app::model_preview::h4::effects::light_volumes::H4LightVolume as _;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use blam_tags::material::MaterialAlphaBlendMode;

use super::materials::{H4ObjectValues, LIT, normal_axis, write_mat3};
use super::shaders::H4Shaders;
use blam_sim::models::model_features::paths;
use blam_sim::render::render_quads::GlobalSortLayer;
use blam_sim::render::render_view::camera_view_frame;
use blam_render::render::render::ModelGpuFrame;
use blam_render::rasterizer::hlsl_constant_mapping_gen3::camera_to_world;
use blam_render::rasterizer::hlsl_constant_mapping_gen3::view_projection;
use blam_sim::render_methods::render_method_types::{Gen3Value, Gen3Values};
use crate::app::model_preview::h4::lighting::h4_frame_values;
use crate::app::model_preview::h4::materials::H4EffectMaterial;
use crate::app::model_preview::h4::materials::submit::{DrawnObject, H4Draw};
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::DepthConvention;
use blam_render::gpu_particle::particle_emitter_gpu_halo4::ParticlePass;
use blam_render::gpu_particle::particle_emitter_gpu_halo4::billboard_indices;
use blam_render::gpu_particle::particle_emitter_gpu_halo4::model_indices;
use blam_render::gpu_particle::particle_emitter_gpu_halo4::object_effect_value;
use blam_render::gpu_particle::particle_emitter_gpu_halo4::particle_state;
use blam_render::gpu_particle::particle_emitter_gpu_halo4::pass_textures;
use blam_render::gpu_particle::particle_emitter_gpu_halo4::sampler_groups;
use blam_render::gpu_particle::particle_emitter_gpu_halo4::translate_effect_pass;
use blam_render::gpu_particle::particle_emitter_gpu_halo4::write_floats;
use blam_render::effects::effects::add_part;
use blam_render::effects::particle_emitter::particle_layout;
use blam_render::render_methods::render_method_submit::MemberValue;
use blam_render::render_methods::render_method_submit::write_member;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render::render_mesh::SortPoint;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::TargetRef;
use blam_shade::interface::{UniformBlock, UniformMember, ValueType};

/// A strip's instance: an object's, so the transparents stage (which selects
/// the object's transparent parts) sorts it among them (module doc). No
/// other object stage draws it: its part is transparent and it answers only
/// [`STRIP_ENTRY`].
pub const STRIP_TAGS: DrawableTags = DrawableTags::OBJECT;

/// The entry a strip answers: the transparents stage's.
pub const STRIP_ENTRY: EntryName = LIT;

/// `k_maxRowsPerStrip`: a strip's rows (`h4::effects::gl::ROWS_PER_STRIP`).
pub const ROWS_PER_STRIP: usize = 8;

/// `vs_tracerOverallState.inputs`' members `SetMaterialState` sends: the
/// first eighteen (`inputs[18]`, the invalid state, is past the registers).
const TRACER_INPUTS: usize = 18;

/// Which state-strip effect a material draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripKind {
    /// `preview.gen3.light_volumes[i]`.
    Volume(usize),
    /// `preview.h4.tracers[i]`.
    Tracer(usize),
}

impl StripKind {
    /// The vertex pass of the material's `_default` technique it draws.
    pub fn pass(self) -> &'static str {
        match self {
            Self::Volume(_) => "light_volume",
            Self::Tracer(_) => "tracer",
        }
    }

    /// The storage buffer its states go in.
    pub fn buffer(self) -> &'static str {
        match self {
            Self::Volume(_) => "vs_light_volume_state_buffer",
            Self::Tracer(_) => "vs_tracer_profile_state_buffer",
        }
    }

    /// Its strip's uniform.
    pub fn strip(self) -> &'static str {
        match self {
            Self::Volume(_) => "vs_lightVolumeStrip",
            Self::Tracer(_) => "vs_tracerStrip",
        }
    }

    /// Words of one packed state as the GL preview packs it
    /// (`pack_profile_state`'s eight, a tracer profile's sixteen).
    pub fn words(self) -> usize {
        match self {
            Self::Volume(_) => 8,
            Self::Tracer(_) => 16,
        }
    }
}

/// One effect's draw this frame, its own types left behind: the overall
/// state's members by full name, the index range, the states' words, and
/// the strip's layout.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StripDraw {
    pub members: Vec<(String, Vec<f32>)>,
    pub index_range: Option<[u32; 2]>,
    /// Each state's words, `words()` of them.
    pub states: Vec<Vec<u32>>,
    /// Instances of the strip (a volume's profiles, a tracer's strips).
    pub instances: u32,
    /// Vertices of one instance's strip (4 for a volume, `2N` for a tracer).
    pub vertices: u32,
    pub origin: [f32; 3],
    pub object: u8,
}

/// The frame's pose, as the draws read it.
fn bones_of(frame: &ModelGpuFrame) -> Option<&[[f32; 4]]> {
    frame.bones.as_ref().map(|bones| bones.as_slice())
}

/// `preview.gen3.light_volumes[index]`'s draw this frame (module doc), or
/// none while it is hidden, has no Halo 4 material or draws nothing.
pub(in crate::app::model_preview) fn volume_draw(frame: &ModelGpuFrame, index: usize) -> Option<StripDraw> {
    let at = frame.preview.gen3.light_volumes.get(index)?;
    if !frame.shown.is(paths::GEN3_LIGHT_VOLUMES, index) {
        return None;
    }
    let values = frame.function_values_of_object(at.object);
    volume_strip_draw(at, values, bones_of(frame), &camera_view_frame(&frame.camera), frame.time)
}

/// `at`'s draw seen from `view` at `time` (module doc), or none when it has
/// no Halo 4 material or draws nothing; the object view's and a level's.
pub(in crate::app::model_preview) fn volume_strip_draw(
    at: &crate::app::model_preview::gen3::effects::light_volumes::Gen3LightVolumeAt,
    values: Option<&blam_sim::objects::object_functions::FunctionValues>,
    bones: Option<&[[f32; 4]]>,
    view: &blam_sim::render::render_view::ViewFrame,
    time: f32,
) -> Option<StripDraw> {
    at.h4_material()?;
    let draw = at.h4_draw(values, bones, view, time, 0.0)?;
    if draw.states.is_empty() {
        return None;
    }
    let overall = "vs_lightVolumeOverallState";
    let mut members: Vec<(String, Vec<f32>)> = vec![
        (format!("{overall}.appearanceFlags"), vec![draw.appearance]),
        (format!("{overall}.brightnessRatio"), vec![draw.brightness_ratio]),
        (format!("{overall}.offset"), vec![draw.offset]),
        (format!("{overall}.numProfiles"), vec![draw.profiles]),
        (format!("{overall}.profileDistance"), vec![draw.distance]),
        (format!("{overall}.profileLength"), vec![draw.side_length]),
        (format!("{overall}.origin"), draw.origin.to_vec()),
        (format!("{overall}.direction"), draw.direction.to_vec()),
    ];
    members.extend(draw.inputs.iter().enumerate().map(|(at, value)| (format!("{overall}.inputs[{at}].value"), vec![*value])));
    let count = draw.states.len() as u32;
    Some(StripDraw {
        members,
        index_range: Some([0, count]),
        states: draw.states.iter().map(|state| state.to_vec()).collect(),
        instances: count,
        vertices: 4,
        origin: at.origin(bones),
        object: at.object,
    })
}

/// `preview.h4.tracers[index]`'s draw this frame (module doc), or none while
/// it is hidden, trails, or draws one profile or fewer (`Render` skips it).
pub(in crate::app::model_preview) fn tracer_draw(frame: &ModelGpuFrame, index: usize) -> Option<StripDraw> {
    let at = frame.preview.h4.tracers.get(index)?;
    if !frame.shown.is(paths::H4_TRACERS, index) {
        return None;
    }
    let values = frame.function_values_of_object(at.object);
    tracer_strip_draw(at, values, bones_of(frame), camera_view_frame(&frame.camera).eye, frame.time)
}

/// `at`'s draw seen from `eye` at `time` (module doc), or none while it
/// trails or draws one profile or fewer; the object view's and a level's.
pub(in crate::app::model_preview) fn tracer_strip_draw(
    at: &crate::app::model_preview::h4::tracers::H4TracerAt,
    values: Option<&blam_sim::objects::object_functions::FunctionValues>,
    bones: Option<&[[f32; 4]]>,
    eye: [f32; 3],
    time: f32,
) -> Option<StripDraw> {
    if at.trails() {
        return None;
    }
    let draw = at.draw(values, bones, eye, time, 0.0)?;
    let count = draw.states.len();
    if count <= 1 || draw.strips == 0 {
        return None;
    }
    let overall = "vs_tracerOverallState";
    let mut members: Vec<(String, Vec<f32>)> = vec![
        (format!("{overall}.profileShape"), vec![draw.shape]),
        (format!("{overall}.ngonSides"), vec![draw.ngon_sides]),
        (format!("{overall}.appearanceFlags"), vec![draw.appearance]),
        (format!("{overall}.numProfiles"), vec![count as f32]),
        (format!("{overall}.percentileStep"), vec![draw.percentile_step]),
        (format!("{overall}.cappedLength"), vec![draw.capped_length]),
        (format!("{overall}.offset"), vec![draw.offset]),
        (format!("{overall}.localSpaceOffset_gameTime"), vec![0.0, 0.0, 0.0, draw.game_time]),
        (format!("{overall}.uvTilingRate"), draw.uv_tiling.to_vec()),
        (format!("{overall}.uvScrollRate"), draw.uv_scroll.to_vec()),
        (format!("{overall}.uvOffset"), draw.uv_offset.to_vec()),
        (format!("{overall}.origin"), draw.origin.to_vec()),
        (format!("{overall}.direction"), draw.direction.to_vec()),
        (format!("{overall}.fade._originRange_originCutoff_edgeRange_edgeCutoff"), draw.fade.to_vec()),
    ];
    members.extend(draw.inputs.iter().take(TRACER_INPUTS).enumerate().map(|(at, value)| (format!("{overall}.inputs[{at}].value"), vec![*value])));
    Some(StripDraw {
        members,
        index_range: None,
        states: draw.states.iter().map(|state| state.to_vec()).collect(),
        instances: draw.strips,
        vertices: 2 * count as u32,
        origin: at.origin(bones),
        object: at.object,
    })
}

/// The material `kind` draws through.
fn material_of(frame: &ModelGpuFrame, kind: StripKind) -> Option<&H4EffectMaterial> {
    match kind {
        StripKind::Volume(index) => frame.preview.gen3.light_volumes.get(index)?.h4_material(),
        StripKind::Tracer(index) => frame.preview.h4.tracers.get(index).map(|at| at.definition.h4_material()),
    }
}

/// `kind`'s draw this frame.
fn draw_of(frame: &ModelGpuFrame, kind: StripKind) -> Option<StripDraw> {
    match kind {
        StripKind::Volume(index) => volume_draw(frame, index),
        StripKind::Tracer(index) => tracer_draw(frame, index),
    }
}

/// The words of one element the translated loader of `buffer` reads
/// (`int w = i * N;` in `hlsl_load_…_<buffer>`), or none when the text has
/// no such loader.
pub fn element_words(text: &str, buffer: &str) -> Option<usize> {
    let at = text.find(&format!("_{buffer}(int i)"))?;
    let rest = &text[at..];
    let key = "int w = i * ";
    let start = rest.find(key)? + key.len();
    let digits: String = rest[start..].chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// `states` as the storage buffer holds them: each `words` wide (cut or
/// padded with zero words), padded with zero states to `capacity`.
pub fn strip_state_bytes(states: &[Vec<u32>], words: usize, capacity: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(words * capacity.max(states.len()) * 4);
    for state in states.iter().take(capacity.max(1)) {
        for at in 0..words {
            bytes.extend_from_slice(&state.get(at).copied().unwrap_or(0).to_le_bytes());
        }
    }
    let kept = states.len().min(capacity.max(1));
    bytes.resize(bytes.len() + capacity.saturating_sub(kept) * words * 4, 0);
    bytes
}

/// Four bytes at `at`, where the block has room.
fn put(bytes: &mut [u8], at: usize, word: [u8; 4]) {
    if let Some(slot) = bytes.get_mut(at..at + 4) {
        slot.copy_from_slice(&word);
    }
}

/// The strip's rows (`strip_rows`: row `n` is buffer row `n`) into `member`,
/// a `<strip>.row` member whose name ends `rest` (`[n]` names its first
/// row; nothing, row 0), one row an element.
fn write_rows(bytes: &mut [u8], member: &UniformMember, rest: &str) {
    let first = rest.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')).and_then(|index| index.parse::<usize>().ok()).unwrap_or(0);
    let count = member.count.max(1) as usize;
    let stride = if count > 1 { member.stride.max(16) as usize } else { 0 };
    for element in 0..count {
        let row = first + element;
        if row >= ROWS_PER_STRIP {
            break;
        }
        let at = member.offset as usize + element * stride;
        let word = match member.ty {
            ValueType::Int => (row as i32).to_le_bytes(),
            ValueType::UInt => (row as u32).to_le_bytes(),
            _ => (row as f32).to_le_bytes(),
        };
        put(bytes, at, word);
    }
}

/// What one strip's draws read this frame.
struct StripFrame {
    values: H4ObjectValues,
    functions: Gen3Values,
    baked: Gen3Values,
    mode: MaterialAlphaBlendMode,
    draw: StripDraw,
    states: StorageData,
}

/// What every strip of one effect material shares: its pass, state and maps,
/// and the width of one state in its storage buffer.
pub(super) struct StripPass {
    pub(super) pass: ParticlePass,
    pub(super) state: PassState,
    pub(super) textures: Vec<MaterialTexture>,
    pub(super) words: usize,
}

/// `material`'s pass for `kind` translated through `shaders` for `depth`,
/// its maps bound, the scene's depth for its soft fade.
pub(super) fn strip_pass(shaders: &mut H4Shaders, material: &H4EffectMaterial, kind: StripKind, depth: DepthConvention) -> Result<Arc<StripPass>, String> {
    let groups = sampler_groups(&material.textures);
    let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
    translate_effect_pass(shaders, &material.shader, kind.pass(), &states, depth).map(|pass| {
        let StageSource::Glsl { source, .. } = &pass.vertex.source else { unreachable!("the effect's stages are GLSL") };
        let words = element_words(source, kind.buffer()).unwrap_or_else(|| kind.words());
        let textures = pass_textures(&pass.interface, &material.textures, Some(TargetRef::Depth));
        Arc::new(StripPass { state: particle_state(material.blend_mode), pass, textures, words })
    })
}

/// `draw` carried from its object's space into the world by `transform`:
/// each state's place (its first three words, in both layouts), the
/// overall state's origin and direction, the sort origin. A volume's
/// profiles and a point-to-point tracer's hold no other vector (a
/// point-to-point tracer is stateless: no velocity).
pub(in crate::app::model_preview) fn placed_strip(mut draw: StripDraw, transform: &[f32; 12]) -> StripDraw {
    use blam_sim::math::bounds::normalize;
    use blam_sim::math::bounds::transform_point;
    use blam_sim::math::bounds::transform_vector;
    for state in &mut draw.states {
        if state.len() >= 3 {
            let place = transform_point(transform, [0, 1, 2].map(|at| f32::from_bits(state[at])));
            for (at, value) in place.into_iter().enumerate() {
                state[at] = value.to_bits();
            }
        }
    }
    for (name, value) in &mut draw.members {
        if value.len() >= 3 && name.ends_with(".origin") {
            let place = transform_point(transform, [value[0], value[1], value[2]]);
            value[..3].copy_from_slice(&place);
        } else if value.len() >= 3 && name.ends_with(".direction") {
            let turned = normalize(transform_vector(transform, [value[0], value[1], value[2]]));
            value[..3].copy_from_slice(&turned);
        }
    }
    draw.origin = transform_point(transform, draw.origin);
    draw
}

/// One strip draw's block: `draw`'s own members, the strip's rows, the index
/// range, the view's matrices (`values`), then `value` for the rest.
pub(super) fn strip_block_bytes(block: &UniformBlock, kind: StripKind, draw: &StripDraw, values: &H4ObjectValues, value: impl Fn(&str) -> Option<Gen3Value>) -> Vec<u8> {
    let mut bytes = vec![0u8; block.size as usize];
    let own: HashMap<&str, &[f32]> = draw.members.iter().map(|(name, value)| (name.as_str(), value.as_slice())).collect();
    let strip = kind.strip();
    for member in &block.members {
        let name = member.name.as_str();
        if let Some(value) = own.get(name) {
            write_floats(&mut bytes, member, value);
            continue;
        }
        if let Some(rest) = name.strip_prefix(strip).and_then(|rest| rest.strip_prefix(".row")) {
            write_rows(&mut bytes, member, rest);
            continue;
        }
        match name {
            "light_volume_index_range" => {
                if let Some([low, high]) = draw.index_range {
                    put(&mut bytes, member.offset as usize, low.to_le_bytes());
                    put(&mut bytes, member.offset as usize + 4, high.to_le_bytes());
                }
                continue;
            }
            "vs_view_view_projection_matrix" => {
                write_member(&mut bytes, member, &MemberValue::Matrix(values.view_projection));
                continue;
            }
            "vs_view_camera_to_world_matrix" | "ps_camera_to_world_matrix" => {
                write_member(&mut bytes, member, &MemberValue::Matrix(values.camera_to_world));
                continue;
            }
            "ps_worldspace_normal_axis" => {
                write_mat3(&mut bytes, member, &normal_axis(&values.camera_to_world));
                continue;
            }
            _ => {}
        }
        if let Some(value) = value(name) {
            write_member(&mut bytes, member, &MemberValue::Value(value));
        }
    }
    bytes
}

/// One light volume or tracer (module doc).
pub struct H4StripMaterial {
    pub kind: StripKind,
    shared: Arc<StripPass>,
    /// States the mesh holds room for.
    capacity: usize,
    sort_layer: SortLayer,
    sort_offset: f32,
    frame: Mutex<Option<Arc<StripFrame>>>,
}

impl H4StripMaterial {
    /// Every uniform its pass reads, by name.
    pub fn uniform_names(&self) -> Vec<&str> {
        self.shared.pass.interface.block.as_ref().map(|block| block.members.iter().map(|member| member.name.as_str()).collect()).unwrap_or_default()
    }

    /// `frame`'s values drawn at `size` (module doc); a strip that draws
    /// nothing this frame keeps its last members over zero states.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        let Some(material) = material_of(frame, self.kind) else { return };
        let last = self.frame.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let draw = draw_of(frame, self.kind).unwrap_or_else(|| StripDraw { states: Vec::new(), ..last.as_ref().map(|last| last.draw.clone()).unwrap_or_default() });
        let object = draw.object;
        let size = size.map(|side| side as i32);
        let globals = self.uniform_names().into_iter().filter_map(|name| h4_frame_values(frame, name, size, 0.0).map(|value| (name.to_owned(), value))).collect();
        let values = H4ObjectValues {
            view_projection: view_projection(&frame.camera),
            camera_to_world: camera_to_world(frame),
            globals,
            time: frame.time,
            owner: object,
            functions: frame.function_values_of_object(object).cloned(),
            ..H4ObjectValues::default()
        };
        // `material_functions`: the material's submit for the owner's draw.
        let drawn = DrawnObject { values: frame.function_values_of_object(object), time: frame.time, owner: object };
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let functions = material.submit.draw_values(H4Draw::Lit, &drawn, identity);
        let states = StorageData::new(Arc::from(strip_state_bytes(&draw.states, self.shared.words, self.capacity)));
        let made = StripFrame { values, functions, baked: material.values.clone(), mode: material.blend_mode, draw, states };
        *self.frame.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(made));
    }

    fn block_bytes(&self, block: &UniformBlock, frame: &StripFrame) -> Vec<u8> {
        strip_block_bytes(block, self.kind, &frame.draw, &frame.values, |name| object_effect_value(name, &frame.values, &frame.functions, &frame.baked, frame.mode))
    }
}

impl MaterialPasses for H4StripMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == STRIP_ENTRY).then(|| PassRef {
            vertex: self.shared.pass.vertex.id(),
            fragment: Some(self.shared.pass.fragment.id()),
            layout: particle_layout().id(),
            interface: Some(Arc::clone(&self.shared.pass.interface)),
            state: self.shared.state.clone(),
        })
    }

    /// Never: each draw's block holds its own effect.
    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == STRIP_ENTRY { self.shared.textures.clone() } else { Vec::new() }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = draw;
        if entry != STRIP_ENTRY {
            return Vec::new();
        }
        let (Some(block), Some(frame)) = (self.shared.pass.interface.block.as_ref(), self.frame.lock().unwrap_or_else(PoisonError::into_inner).clone()) else { return Vec::new() };
        self.block_bytes(block, &frame)
    }

    /// The pass's storage buffers in its interface's order: the states; an
    /// empty buffer for anything else.
    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        let _ = draw;
        if entry != STRIP_ENTRY {
            return Vec::new();
        }
        let frame = self.frame.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let mut buffers: Vec<_> = self.shared.pass.interface.buffers.iter().collect();
        buffers.sort_by_key(|buffer| buffer.binding);
        buffers
            .iter()
            .map(|buffer| match (&frame, buffer.name == self.kind.buffer()) {
                (Some(frame), true) => frame.states.clone(),
                _ => StorageData::new(Arc::from(Vec::new())),
            })
            .collect()
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.shared.pass.vertex, &self.shared.pass.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn sort_layer(&self) -> SortLayer {
        self.sort_layer
    }

    fn sort_offset(&self) -> f32 {
        self.sort_offset
    }
}

/// `gen3_sort_layer`'s layer as the renderer's.
pub(super) fn sort_layer_of(layer: GlobalSortLayer) -> SortLayer {
    match layer {
        GlobalSortLayer::PrePass => SortLayer::PRE,
        GlobalSortLayer::PostPass => SortLayer::POST,
        _ => SortLayer::NORMAL,
    }
}

/// The placeholder mesh of `instances` strips of `vertices` each, as one
/// transparent part sorting from `origin` (`list` the strips' triangles).
pub(super) fn strip_mesh(list: Vec<u32>, vertices: usize, material: MaterialId, origin: [f32; 3], bounds: Aabb) -> MeshDesc {
    MeshDesc {
        layout: particle_layout(),
        vertices: Arc::from(vec![0u8; vertices * 4]),
        parts: vec![MeshPart { index_start: 0, index_count: list.len() as u32, material, kind: PartKind::Transparent, sort: Some(SortPoint { position: origin, farther: 0.0, plane: None }) }],
        indices: Arc::from(list),
        streams: Vec::new(),
        bounds,
    }
}

/// Where a draw's profiles lie (each state's first three words, a place in
/// both layouts), grown by a unit `[inferred bound: a profile's size is no
/// more than its length or thickness, read on the GPU]`, or its origin.
pub(super) fn reach_of(draw: &StripDraw) -> Aabb {
    let mut points: Vec<[f32; 3]> = draw.states.iter().filter(|state| state.len() >= 3).map(|state| [0, 1, 2].map(|at| f32::from_bits(state[at]))).filter(|point| point.iter().all(|v| v.is_finite())).collect();
    points.push(draw.origin);
    let boxed = Aabb::from_points(points);
    Aabb { min: boxed.min.map(|v| v - 1.0), max: boxed.max.map(|v| v + 1.0) }
}

/// The object's light volumes and tracers in its scene (module doc).
pub struct H4ObjectStrips {
    pub materials: Vec<Arc<H4StripMaterial>>,
    instances: Vec<u32>,
    pub notes: Vec<String>,
}

impl H4ObjectStrips {
    /// Every light volume and point-to-point tracer of `frame` that draws,
    /// added to `scene` (tagged [`STRIP_TAGS`], drawn by the transparents
    /// stage among the object's transparent parts),
    /// each pass translated through `shaders` for `depth`, the soft fade
    /// reading the scene's depth. `None` (said in `notes`) with none drawn.
    pub(in crate::app::model_preview) fn attach(frame: &ModelGpuFrame, scene: &mut Scene, shaders: &mut H4Shaders, depth: DepthConvention, notes: &mut Vec<String>) -> Option<Self> {
        let mut strips = Self { materials: Vec::new(), instances: Vec::new(), notes: Vec::new() };
        let mut passes: HashMap<usize, Result<Arc<StripPass>, String>> = HashMap::new();
        let kinds = (0..frame.preview.gen3.light_volumes.len()).map(StripKind::Volume).chain((0..frame.preview.h4.tracers.len()).map(StripKind::Tracer));
        let mut trailing = 0;
        for kind in kinds {
            if let StripKind::Tracer(index) = kind
                && frame.preview.h4.tracers[index].trails()
            {
                trailing += 1;
                continue;
            }
            let (Some(material), Some(draw)) = (material_of(frame, kind), draw_of(frame, kind)) else { continue };
            let key = std::ptr::from_ref(material) as usize;
            let shared = passes
                .entry(key)
                .or_insert_with(|| strip_pass(shaders, material, kind, depth))
                .clone();
            let shared = match shared {
                Ok(shared) => shared,
                Err(why) => {
                    if !strips.notes.contains(&why) {
                        strips.notes.push(why);
                    }
                    continue;
                }
            };
            if shared.words != kind.words() {
                strips.notes.push(format!("{kind:?}: the pass reads {} words a state where the GL preview packs {}", shared.words, kind.words()));
            }
            // A volume's profiles may grow with the view (its count is the
            // view's): room for twice them. A tracer's strips stay.
            let (capacity, instances) = match kind {
                StripKind::Volume(_) => {
                    let room = (2 * draw.instances).max(1);
                    (room as usize, room)
                }
                StripKind::Tracer(_) => (draw.states.len(), draw.instances),
            };
            let list = match kind {
                StripKind::Volume(_) => billboard_indices(instances),
                StripKind::Tracer(_) => model_indices(instances, draw.vertices),
            };
            let (sort_layer, sort_offset) = match kind {
                StripKind::Volume(index) => (sort_layer_of(frame.preview.gen3.light_volumes[index].sort_layer()), 0.0),
                StripKind::Tracer(index) => {
                    let at = &frame.preview.h4.tracers[index];
                    // GL sorts it at `distance − bias`; the executor's
                    // `z_sort` is `−depth − offset`, so the offset is −bias.
                    (sort_layer_of(at.sort_layer()), -at.sort_bias())
                }
            };
            let made = Arc::new(H4StripMaterial { kind, shared, capacity, sort_layer, sort_offset, frame: Mutex::new(None) });
            scene.materials.push(MaterialEntry { passes: made.clone() });
            let id = MaterialId(scene.materials.len() as u32 - 1);
            let mesh = strip_mesh(list, (instances * draw.vertices) as usize, id, draw.origin, reach_of(&draw));
            let instance = add_part(scene, mesh, None);
            scene.instances[instance as usize].tags = STRIP_TAGS;
            strips.instances.push(instance);
            strips.materials.push(made);
        }
        if trailing > 0 {
            strips.notes.push(format!("{trailing} trailing tracers are not drawn (the GL preview's trail simulation is not ported)"));
        }
        let volumes = strips.materials.iter().filter(|material| matches!(material.kind, StripKind::Volume(_))).count();
        strips.notes.push(format!("strips: {volumes} light volumes, {} tracers", strips.materials.len() - volumes));
        notes.extend(strips.notes.iter().cloned());
        if strips.materials.is_empty() {
            notes.push("no light volume or tracer draws".to_owned());
            return None;
        }
        Some(strips)
    }

    /// Every strip's instance, whole.
    pub fn instances(&self) -> Vec<(u32, f32)> {
        self.instances.iter().map(|&instance| (instance, 1.0)).collect()
    }

    pub fn register(&self, cache: &mut ShaderCache) {
        for material in &self.materials {
            cache.register(material.shared.pass.vertex.clone());
            cache.register(material.shared.pass.fragment.clone());
        }
    }

    /// Every strip's values for `frame` drawn at `size`.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        for material in &self.materials {
            material.bake(frame, size);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(name: &str, ty: ValueType, offset: u32, stride: u32, count: u32) -> UniformMember {
        UniformMember { name: name.to_owned(), ty, offset, stride, count }
    }

    /// The loader's width is read off its text, by buffer (the control: a
    /// text without that buffer's loader gives none).
    #[test]
    fn element_words_read_the_loader() {
        let text = "T_s hlsl_load_T_s_vs_light_volume_state_buffer(int i) {\n    T_s r;\n    int w = i * 8;\n    return r;\n}\n";
        assert_eq!(element_words(text, "vs_light_volume_state_buffer"), Some(8));
        assert_eq!(element_words(text, "vs_tracer_profile_state_buffer"), None);
    }

    /// States are cut or padded to the loader's width, then zero states fill
    /// the capacity; states past it are dropped.
    #[test]
    fn states_pack_to_the_loaders_width() {
        let states = vec![vec![1, 2, 3], vec![4, 5, 6]];
        let bytes = strip_state_bytes(&states, 2, 3);
        let words: Vec<u32> = bytes.chunks(4).map(|chunk| u32::from_le_bytes(chunk.try_into().unwrap())).collect();
        assert_eq!(words, [1, 2, 4, 5, 0, 0]);
        let cut = strip_state_bytes(&states, 4, 1);
        assert_eq!(cut.len(), 16, "one state of four words: the second is dropped");
        assert_ne!(strip_state_bytes(&states, 3, 2), bytes);
    }

    /// The strip's rows go in order, by element or by named row, as floats
    /// or integers; rows past the strip's eight are not written.
    #[test]
    fn strip_rows_go_in_order() {
        let mut bytes = vec![0u8; 8 * 16];
        write_rows(&mut bytes, &member("vs_lightVolumeStrip.row", ValueType::Float, 0, 16, 8), "");
        let float = |bytes: &[u8], at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(&bytes, 0), float(&bytes, 16), float(&bytes, 112)), (0.0, 1.0, 7.0));
        let mut one = vec![0u8; 4];
        write_rows(&mut one, &member("vs_tracerStrip.row[3]", ValueType::Int, 0, 0, 1), "[3]");
        assert_eq!(i32::from_le_bytes(one[..4].try_into().unwrap()), 3);
        let mut past = vec![0u8; 4];
        write_rows(&mut past, &member("vs_tracerStrip.row[9]", ValueType::Float, 0, 0, 1), "[9]");
        assert_eq!(past, [0; 4]);
    }

    /// Each kind names its own pass, buffer and strip (the control: the
    /// two kinds differ in each).
    #[test]
    fn each_kind_names_its_own_pass() {
        let (volume, tracer) = (StripKind::Volume(0), StripKind::Tracer(0));
        assert_eq!((volume.pass(), volume.buffer(), volume.strip(), volume.words()), ("light_volume", "vs_light_volume_state_buffer", "vs_lightVolumeStrip", 8));
        assert_ne!(volume.pass(), tracer.pass());
        assert_ne!(volume.buffer(), tracer.buffer());
        assert_ne!(volume.strip(), tracer.strip());
    }
}

/// The kit check: the plasma turret's tripod light volume translates,
/// links, validates in naga and names its state buffer and overall state.
#[cfg(test)]
mod kit {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    use blam_shade::hlsl::emit::Stage;
    use blam_shade::hlsl::naga_check::naga_check;

    #[test]
    fn the_halo4_light_volume_pass_translates_for_wgpu() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("the_halo4_light_volume_pass_translates_for_wgpu: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&source);
        let mut failures = Vec::new();
        for (shader, pass, buffer) in [
            ("shaders\\material_shaders\\fx\\light_volume_smooth", "light_volume", "vs_light_volume_state_buffer"),
            ("shaders\\material_shaders\\fx\\light_volume_textured", "light_volume", "vs_light_volume_state_buffer"),
            ("shaders\\material_shaders\\fx\\tracer_palettized", "tracer", "vs_tracer_profile_state_buffer"),
        ] {
            let pass_made = match translate_effect_pass(&mut shaders, shader, pass, &[], DepthConvention::GlFixup) {
                Ok(made) => made,
                Err(why) => {
                    failures.push(format!("{shader}: {why}"));
                    continue;
                }
            };
            for (stage, kind, label) in [(&pass_made.vertex, Stage::Vertex, "vertex"), (&pass_made.fragment, Stage::Pixel, "pixel")] {
                let StageSource::Glsl { source, .. } = &stage.source else { panic!("a GLSL stage") };
                if let Err(why) = naga_check(source, kind) {
                    failures.push(format!("{shader} {label}: {why}"));
                }
            }
            let StageSource::Glsl { source: vertex, .. } = &pass_made.vertex.source else { panic!("a GLSL stage") };
            let words = element_words(vertex, buffer);
            let names: Vec<_> = pass_made.interface.block.iter().flat_map(|block| block.members.iter().map(|member| member.name.clone())).collect();
            let buffers: Vec<_> = pass_made.interface.buffers.iter().map(|buffer| buffer.name.clone()).collect();
            eprintln!("NOTE {shader}: {words:?} words a state; buffers {buffers:?}; strip members {:?}", names.iter().filter(|name| name.contains("Strip") || name.contains("index_range")).collect::<Vec<_>>());
            if !buffers.iter().any(|name| name == buffer) {
                failures.push(format!("{shader}: no {buffer} among {buffers:?}"));
            }
            if words.is_none() {
                failures.push(format!("{shader}: no loader of {buffer}"));
            }
        }
        // The control: a pass the material does not have is refused.
        assert!(translate_effect_pass(&mut shaders, "shaders\\material_shaders\\fx\\light_volume_smooth", "no_such_pass", &[], DepthConvention::GlFixup).is_err());
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
