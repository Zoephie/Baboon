//! Reach's object lens flares on the wgpu object frame (OF-RE): the GL
//! preview's `SpritePass::draw_flares` (`gen3::sprites`), the last thing its
//! sprite pass draws, after the antennas and the cheap particles, with its
//! occlusion counted by FL-CORE's resolve (`next::effects::flare_resolve`).
//!
//! - **Which flares** (`draw_flares`): every `preview.gen3.flares` entry the
//!   panel shows; a light's own flare goes out with its light (its `state`
//!   none); its event clock from its onset (`event_time`), kept here as the
//!   GL slot keeps the onsets.
//! - **Occlusion** (`sprite_occlusion_late`): the flare's patch
//!   (`Gen3FlareAt::occlusion_patch`, its radius share eased by its size on
//!   screen, `sprite_pixels` at the frame's size) drawn twice under two
//!   samples-passed queries, `LEQUAL` against the depth and `ALWAYS`; the
//!   share is passed over total, and a patch with no sample on screen draws
//!   nothing. Here each frame's patches go to the resolve
//!   ([`FlarePatch::sprite`], `sprite_quad`'s rule) at each bake, which
//!   counts both against the frame's depth after the cheap particles and
//!   writes a texel a flare into [`FLARE_RESULT`]; the draw reads it
//!   (`flare_share`). A flare without a patch takes a share of 1, as the GL's
//!   `None => Some(1.0)`. A still view holds one moment: GL reads the share
//!   a frame late and its shot repaints until it has settled, so both read
//!   the same frame's depth.
//! - **The sprite** (`Gen3FlareAt::sprite` at that share, reflection 0,
//!   image 0): Reach's sprite is not linear in the share. Its brightness is
//!   the falloff transition of the share (none at or under
//!   [`MINIMUM_VISIBLE`] when tested: `occlusion_fraction`), its radius
//!   scaled by `clamp((1 + share) / 2)` under `radius scaled by occlusion`.
//!   The sprite's other values (centre, rotation, colour, tint) do not read
//!   the share. So at each bake the CPU works the sprite at
//!   [`SHARE_STEPS`] shares across (`MINIMUM_VISIBLE`, 1] and hands the
//!   draw a table of each one's alpha and its extent over the whole
//!   share's; the vertex stage reads the flare's share, steps the table
//!   (linear between entries: the transition is the engine's 1024-entry
//!   table, itself linear between entries) and scales the corners about
//!   the centre. Corners as `sprite_quad`: turned along the view's right and
//!   up, each brought to the centre's clip depth and `w`, map `(u, 1 − v)`.
//! - **Fragment** (`flare.frag`): Reach's tint branch (`tint power` above
//!   0): `(pow(t, p) · t · modulation + t · c) · a`, alpha 1; else colour
//!   times map. `SRC_ALPHA, ONE` into colour, no depth test (Reach's sprites
//!   are not depth tested).
//!
//! `[deviation: the table steps the sprite linearly between 129 shares; the
//! GL works it at the exact share. The transition table is smooth, so the
//! difference is far under a step of 1/255]`.

use std::sync::{Arc, Mutex, PoisonError};

use crate::app::model_preview::common::camera::{PERSPECTIVE_NEAR_FRACTION, sprite_pixels};
use blam_sim::models::model_features::paths;
use blam_sim::effects::lens_flares::FlareSprite;
use blam_sim::render::render_view::ViewFrame;
use blam_sim::render::render_view::camera_view_frame;
use blam_sim::effects::effects::EffectOnsets;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::effects::lens_flares_gen3::Gen3FlareAt;
use blam_sim::effects::lens_flares_gen3::Gen3FlareFrame;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::effects::flare_resolve::{FlarePatch, FlareResolvePass, MAX_FLARES, flare_counts_wgsl, result_target};
use crate::app::model_preview::next::effects::material::map_texture;
use crate::app::model_preview::next::effects::shader::particle_layout;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use crate::app::model_preview::next::host::object_view::FramePass;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::StorageData;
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
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_mesh::SortPoint;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;
use super::object_sprites::{after_sprites, position, put_target};

/// The flares' entry and stage.
pub const FLARES: EntryName = EntryName("reach object flares");
pub const FLARES_STAGE: &str = "reach object flares";
/// The flares' tag: no other stage of the Reach object frame selects it.
pub const FLARE_TAGS: DrawableTags = DrawableTags::FLARE;
/// The frame target the resolve writes and the draw reads (a fixed slot of
/// the Reach object frame's targets, past the post stages').
pub const FLARE_RESULT: TargetRef = TargetRef::Frame(16);
/// `occlusion_fraction`'s `MINIMUM_VISIBLE` (`gen3::effects::flares`): a
/// tested flare at or under this share draws nothing.
pub const MINIMUM_VISIBLE: f32 = 0.05;
/// Shares the sprite is worked at, across (`MINIMUM_VISIBLE`, 1].
pub const SHARE_STEPS: usize = 129;
/// Floats in a corner's record (five `vec4`s).
pub const FLARE_RECORD_FLOATS: usize = 20;
/// A strip quad's two triangles.
const STRIP_TRIANGLES: [usize; 6] = [0, 1, 2, 2, 1, 3];

/// The share table step `k` stands for (the first just over the floor).
pub fn share_at(k: usize) -> f32 {
    let share = MINIMUM_VISIBLE + (1.0 - MINIMUM_VISIBLE) * k as f32 / (SHARE_STEPS - 1) as f32;
    if k == 0 { MINIMUM_VISIBLE + 1.0e-6 } else { share }
}

/// A flare's sprite across the shares: each step's alpha and its extent
/// over the whole share's, and the sprite at the whole share (or the last
/// that drew) whose corners the draw scales.
#[derive(Debug, Clone, PartialEq)]
pub struct ShareTable {
    pub steps: Vec<[f32; 2]>,
    pub base: FlareSprite,
}

/// `sprite(share)` worked at every step (module doc); none when it draws at
/// no share.
pub(in crate::app::model_preview) fn share_table(sprite: impl Fn(f32) -> Option<FlareSprite>) -> Option<ShareTable> {
    let worked: Vec<Option<FlareSprite>> = (0..SHARE_STEPS).map(|k| sprite(share_at(k))).collect();
    let base = worked.iter().rev().find_map(|step| *step)?;
    let whole = if base.extent[0].abs() > 0.0 { (base.extent[0], 0) } else { (base.extent[1], 1) };
    let steps = worked
        .iter()
        .map(|step| match step {
            Some(step) => [step.alpha, if whole.0.abs() > 0.0 { step.extent[whole.1] / whole.0 } else { 1.0 }],
            None => [0.0, 1.0],
        })
        .collect();
    Some(ShareTable { steps, base })
}

/// `sprite_quad`'s corners before they are brought to the centre's depth:
/// about the centre in the view's plane, turned by the rotation, map
/// coordinates `(u, 1 − v)`, in strip order.
pub(in crate::app::model_preview) fn sprite_corners(sprite: &FlareSprite, view: &ViewFrame) -> [[f32; 5]; 4] {
    let (sine, cosine) = sprite.rotation.sin_cos();
    let center = sprite.center;
    [[0.0, 0.0, -1.0, -1.0], [1.0, 0.0, 1.0, -1.0], [0.0, 1.0, -1.0, 1.0], [1.0, 1.0, 1.0, 1.0f32]].map(|[u, v, x, y]| {
        let across = x * sprite.extent[0];
        let upward = y * sprite.extent[1];
        let (right, up) = (across * cosine - upward * sine, across * sine + upward * cosine);
        let [a, b, c] = std::array::from_fn(|axis| center[axis] + view.right[axis] * right + view.up[axis] * up);
        [a, b, c, u, 1.0 - v]
    })
}

/// A flare's six records: corner (w: tested), map coordinates and its
/// resolve texel, colour, centre, tint.
pub(in crate::app::model_preview) fn flare_records(sprite: &FlareSprite, view: &ViewFrame, slot: u32, tested: bool, out: &mut Vec<f32>) {
    let corners = sprite_corners(sprite, view);
    let [red, green, blue] = sprite.color;
    let [modulation, power] = sprite.tint.unwrap_or([0.0; 2]);
    let [cx, cy, cz] = sprite.center;
    for corner in STRIP_TRIANGLES {
        let [x, y, z, u, v] = corners[corner];
        out.extend_from_slice(&[x, y, z, if tested { 1.0 } else { 0.0 }]);
        out.extend_from_slice(&[u, v, slot as f32, 0.0]);
        out.extend_from_slice(&[red, green, blue, sprite.alpha]);
        out.extend_from_slice(&[cx, cy, cz, 0.0]);
        out.extend_from_slice(&[modulation, power, 0.0, 0.0]);
    }
}

/// The flare program (module doc).
pub fn flare_wgsl() -> String {
    format!(
        r#"
struct Draw {{
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // x: 1 when the matrix writes OpenGL depth (apply the fix-up).
    params: vec4<f32>,
}};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var map: texture_2d<f32>;
@group(1) @binding(1) var map_sampler: sampler;
@group(1) @binding(2) var flare_result: texture_2d<f32>;

struct Record {{
    // w: 1 when the flare's patch is tested.
    position: vec4<f32>,
    // u, v, the flare's texel in the resolve.
    uv: vec4<f32>,
    color: vec4<f32>,
    center: vec4<f32>,
    // The tint's modulation and power.
    tint: vec4<f32>,
}};
@group(2) @binding(0) var<storage, read> records: array<Record>;
// Per share step: the alpha, the extent over the whole share's.
@group(2) @binding(1) var<storage, read> steps: array<vec2<f32>>;

const NEAR: f32 = {PERSPECTIVE_NEAR_FRACTION:?};
const MINIMUM_VISIBLE: f32 = {MINIMUM_VISIBLE:?};
{counts}
struct VsOut {{
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) tint: vec2<f32>,
}};

@vertex
fn vs_flare(@location(0) unused: f32, @builtin(vertex_index) index: u32) -> VsOut {{
    var out: VsOut;
    out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0) + vec4<f32>(unused * 0.0);
    out.uv = vec2<f32>(0.0);
    out.color = vec4<f32>(0.0);
    out.tint = vec2<f32>(0.0);
    let count = arrayLength(&steps);
    if (index >= arrayLength(&records) || count == 0u) {{
        return out;
    }}
    let r = records[index];
    var share = 1.0;
    if (r.position.w > 0.5) {{
        share = flare_share(u32(r.uv.z + 0.5));
        if (share < 0.0 || share <= MINIMUM_VISIBLE) {{
            return out;
        }}
    }}
    let x = clamp((share - MINIMUM_VISIBLE) / (1.0 - MINIMUM_VISIBLE), 0.0, 1.0) * f32(count - 1u);
    let i = min(u32(floor(x)), count - 1u);
    let j = min(i + 1u, count - 1u);
    let entry = mix(steps[i], steps[j], x - f32(i));
    if (entry.x <= 0.0) {{
        return out;
    }}
    let world = r.center.xyz + (r.position.xyz - r.center.xyz) * entry.y;
    // `sprite_quad`: the corner brought to the centre's w and depth.
    let middle = draw.view_proj * vec4<f32>(r.center.xyz, 1.0);
    let k = draw.view_proj * vec4<f32>(world, 1.0);
    let scale = middle.w / max(k.w, NEAR);
    var clip = vec4<f32>(k.xy * scale, middle.z, middle.w);
    if (draw.params.x > 0.5) {{
        clip.z = (clip.z + clip.w) * 0.5;
    }}
    clip.y = -clip.y;
    out.clip = clip;
    out.uv = r.uv.xy;
    out.color = vec4<f32>(r.color.rgb, entry.x);
    out.tint = r.tint.xy;
    return out;
}}

// `flare.frag`: Reach's tint, else colour times map.
@fragment
fn fs_flare(i: VsOut) -> @location(0) vec4<f32> {{
    let t = textureSample(map, map_sampler, i.uv);
    let c = i.color;
    if (i.tint.y > 0.0) {{
        let lifted = pow(t, vec4<f32>(i.tint.y)) * t;
        return vec4<f32>((lifted.rgb * i.tint.x + t.rgb * c.rgb) * c.a, 1.0);
    }}
    return vec4<f32>(c.rgb * t.rgb, c.a * t.a);
}}
"#,
        counts = flare_counts_wgsl("flare_result"),
    )
}

fn flare_stage(entry: &str) -> ShaderStage {
    ShaderStage { label: "reach object flares", source: StageSource::Wgsl(Arc::from(flare_wgsl())), entry: entry.to_owned() }
}

/// The flares' state (`flares_state`): `SRC_ALPHA, ONE` into colour, no
/// depth test, both faces.
pub fn flare_state() -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: add, alpha: add })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
        ..PassState::default()
    }
}

fn floats_bytes(floats: &[f32]) -> StorageData {
    StorageData::new(Arc::from(floats.iter().flat_map(|value| value.to_le_bytes()).collect::<Vec<u8>>()))
}

fn empty_storage() -> StorageData {
    StorageData::new(Arc::from(Vec::new()))
}

/// One flare: its map and this frame's records and share table.
pub struct FlarePart {
    map: MaterialTexture,
    state: PassState,
    drawn: Mutex<(StorageData, StorageData)>,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl FlarePart {
    fn set(&self, records: StorageData, steps: StorageData) {
        *self.drawn.lock().unwrap_or_else(PoisonError::into_inner) = (records, steps);
    }
}

impl MaterialPasses for FlarePart {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == FLARES).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: particle_layout().id(), interface: None, state: self.state.clone() })
    }

    /// The map, and the resolve's results.
    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry != FLARES {
            return Vec::new();
        }
        vec![self.map.clone(), MaterialTexture::frame(FLARE_RESULT, SamplerState::point_clamp())]
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        let _ = draw;
        if entry != FLARES {
            return Vec::new();
        }
        let (records, steps) = self.drawn.lock().unwrap_or_else(PoisonError::into_inner).clone();
        vec![records, steps]
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// A patch the resolve counts nothing of (past the far plane): the texel
/// of a flare that is not tested or not drawn.
const NO_PATCH: FlarePatch = FlarePatch { corners: [[0.0, 0.0, 2.0, 1.0]; 4] };

/// The object's flares in its scene (module doc).
pub struct ReachObjectFlares {
    /// Per flare index, its part, instance and resolve texel.
    parts: Vec<(usize, Arc<FlarePart>, u32)>,
    pass: Arc<FlareResolvePass>,
    onsets: Mutex<EffectOnsets>,
    visible: Mutex<Vec<(u32, f32)>>,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub notes: Vec<String>,
}

impl ReachObjectFlares {
    /// `frame`'s flares added to `scene` (at most [`MAX_FLARES`], the
    /// resolve's); none (said in `notes`) when it has none.
    pub(in crate::app::model_preview) fn build(scene: &mut Scene, frame: &ModelGpuFrame, notes: &mut Vec<String>) -> Option<Self> {
        let flares = &frame.preview.gen3.flares;
        if flares.is_empty() {
            return None;
        }
        let mut own = Vec::new();
        if flares.len() > MAX_FLARES as usize {
            own.push(format!("{} lens flares past the resolve's {MAX_FLARES} are not drawn", flares.len() - MAX_FLARES as usize));
        }
        let (vertex, fragment) = (flare_stage("vs_flare"), flare_stage("fs_flare"));
        let mut parts = Vec::new();
        for (index, at) in flares.iter().enumerate().take(MAX_FLARES as usize) {
            let part = Arc::new(FlarePart {
                map: map_texture(Some(at.bitmap()), None),
                state: flare_state(),
                drawn: Mutex::new((empty_storage(), empty_storage())),
                vertex: vertex.clone(),
                fragment: fragment.clone(),
            });
            let id = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: part.clone() });
            let mesh = MeshDesc {
                layout: particle_layout(),
                vertices: Arc::from(vec![0u8; 6 * 4]),
                indices: Arc::from(vec![0u32, 1, 2, 3, 4, 5]),
                parts: vec![MeshPart { index_start: 0, index_count: 6, material: id, kind: PartKind::Transparent, sort: Some(SortPoint { position: [0.0; 3], farther: 0.0, plane: None }) }],
                streams: Vec::new(),
                bounds: Aabb { min: [-1.0e5; 3], max: [1.0e5; 3] },
            };
            scene.meshes.push(MeshEntry { desc: mesh });
            scene.instances.push(Instance {
                mesh: MeshId(scene.meshes.len() as u32 - 1),
                transform: IDENTITY_TRANSFORM,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags: FLARE_TAGS,
                pick: PickId::NONE,
            });
            parts.push((index, part, scene.instances.len() as u32 - 1));
        }
        own.push(format!("flares: {}", parts.len()));
        notes.extend(own.iter().cloned());
        Some(Self { parts, pass: Arc::new(FlareResolvePass::new(FLARE_RESULT, TargetRef::Depth)), onsets: Mutex::new(EffectOnsets::default()), visible: Mutex::new(Vec::new()), notes: own })
    }

    /// `frame` drawn at `size`: each shown flare's patch handed to the
    /// resolve, its sprite worked across the shares (module doc).
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        let view = camera_view_frame(&frame.camera);
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let viewport = size.map(|side| side as i32);
        let pixels = |center: [f32; 3], half: [f32; 2]| sprite_pixels(&frame.camera, viewport, center, half);
        let clip_view = View::of_orbit(&frame.camera, size);
        let mut onsets = self.onsets.lock().unwrap_or_else(PoisonError::into_inner);
        let mut patches = Vec::with_capacity(self.parts.len());
        let mut visible = Vec::new();
        for (slot, (index, part, instance)) in self.parts.iter().enumerate() {
            let drawn = frame.preview.gen3.flares.get(*index).filter(|_| frame.shown.is(paths::GEN3_FLARES, *index)).and_then(|at| flare_draw(at, frame, &view, bones, &mut onsets, &pixels));
            let Some((table, patch)) = drawn else {
                part.set(empty_storage(), empty_storage());
                patches.push(NO_PATCH);
                continue;
            };
            let mut records = Vec::with_capacity(6 * FLARE_RECORD_FLOATS);
            flare_records(&table.base, &view, slot as u32, patch.is_some(), &mut records);
            let steps: Vec<f32> = table.steps.iter().flatten().copied().collect();
            part.set(floats_bytes(&records), floats_bytes(&steps));
            patches.push(patch.map_or(NO_PATCH, |patch| FlarePatch::sprite(&clip_view, &view, &patch)));
            visible.push((*instance, 1.0));
        }
        self.pass.set_patches(patches);
        *self.visible.lock().unwrap_or_else(PoisonError::into_inner) = visible;
    }

    /// What the last bake draws.
    pub fn instances(&self) -> Vec<(u32, f32)> {
        self.visible.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The last bake's patches, texel order.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn patches(&self) -> Vec<FlarePatch> {
        self.pass.patches().to_vec()
    }

    /// The target the resolve writes.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn result_target(&self) -> TargetRef {
        FLARE_RESULT
    }

    /// The flares' stage into `frame` after the sprites (`Rest`'s last), the
    /// resolve's target among its targets; the stage's place, where the
    /// resolve goes before it.
    pub fn insert_stages(&self, frame: &mut FrameDesc) -> usize {
        put_target(frame, FLARE_RESULT, result_target());
        let at = after_sprites(frame);
        frame.stages.insert(at, flare_stage_desc());
        at
    }

    /// The resolve as the host's pass: before the flares' stage of `frame`
    /// (`ObjectDraw::frame_passes`).
    pub(in crate::app::model_preview) fn frame_pass(&self, frame: &FrameDesc) -> Option<(usize, Arc<dyn FramePass>)> {
        let at = position(frame, FLARES_STAGE)?;
        let pass: Arc<dyn FramePass> = self.pass.clone();
        Some((at, pass))
    }
}

/// One flare's share table and patch this frame (`draw_flares`' loop), or
/// none when it draws nothing.
fn flare_draw(
    at: &Gen3FlareAt,
    frame: &ModelGpuFrame,
    view: &ViewFrame,
    bones: Option<&[[f32; 4]]>,
    onsets: &mut EffectOnsets,
    pixels: &dyn Fn([f32; 3], [f32; 2]) -> f32,
) -> Option<(ShareTable, Option<FlareSprite>)> {
    let values = frame.function_values_of_object(at.object);
    let onset = onsets.of(at.object, at.scale_name(), values, frame.time);
    let time = at.event_time(frame.time, onset);
    let colors = frame.change_colors_of_object(at.object);
    // A light's own flare goes out with its light.
    let light = match at.light().map(|light| light.state(values, &colors, frame.time, onset)) {
        Some(None) => return None,
        state => state.flatten(),
    };
    let flare_at = || Gen3FlareFrame { light, values, bones, view, time };
    let patch = at.occlusion_patch(flare_at(), pixels);
    let table = share_table(|share| at.sprite(flare_at(), share, 0))?;
    Some((table, patch))
}

/// The flares' stage: each shown flare into the accumulation, the depth
/// attached read only (they are not tested).
pub fn flare_stage_desc() -> StageDesc {
    StageDesc {
        name: FLARES_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: FLARE_TAGS, pass: PassFilter::Transparent },
        entry: FLARES,
        order: DrawOrder::StateSorted,
        depth_read_only: true,
        ..StageDesc::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sprite(alpha: f32, extent: f32) -> FlareSprite {
        FlareSprite { center: [0.0, 10.0, 0.0], extent: [extent, extent * 0.5], rotation: 0.0, color: [1.0, 0.5, 0.25], alpha, image: 0, highlight: None, tint: Some([0.5, 2.0]), depth_tested: false }
    }

    fn looking_along_y() -> ViewFrame {
        ViewFrame { eye: [0.0; 3], forward: [0.0, 1.0, 0.0], right: [1.0, 0.0, 0.0], up: [0.0, 0.0, 1.0] }
    }

    /// The program parses and validates with FL-CORE's reader in it.
    #[test]
    fn the_flare_program_validates() {
        let source = flare_wgsl();
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("the flare WGSL validates");
        assert!(source.contains("fn flare_share"));
    }

    /// The steps run from just over the floor to the whole share.
    #[test]
    fn the_shares_span_past_the_floor_to_one() {
        assert!(share_at(0) > MINIMUM_VISIBLE && share_at(0) < MINIMUM_VISIBLE + 1.0e-4);
        assert_eq!(share_at(SHARE_STEPS - 1), 1.0);
        assert!(share_at(1) > share_at(0));
    }

    /// The table holds each share's alpha and its extent over the whole
    /// share's; Reach's growth `clamp((1 + s) / 2)` reads back as itself.
    /// A share that draws nothing holds alpha 0; a flare that draws at no
    /// share has no table (the control).
    #[test]
    fn the_table_holds_each_shares_sprite() {
        let grow = |share: f32| ((1.0 + share) * 0.5).clamp(0.0, 1.0);
        let table = share_table(|share| (share > 0.5).then(|| sprite(share * 0.8, 2.0 * grow(share)))).expect("a table");
        assert_eq!(table.steps.len(), SHARE_STEPS);
        let last = table.steps[SHARE_STEPS - 1];
        assert!((last[0] - 0.8).abs() < 1e-6 && (last[1] - 1.0).abs() < 1e-6);
        let middle = SHARE_STEPS / 2;
        let share = share_at(middle);
        assert!((table.steps[middle][1] - grow(share)).abs() < 1e-5, "{:?} at {share}", table.steps[middle]);
        assert_eq!(table.steps[0], [0.0, 1.0], "under a half, nothing draws");
        assert_eq!(table.base.extent[0], 2.0);
        assert!(share_table(|_| None).is_none());
    }

    /// A flare's records carry its corners in strip order, its texel and
    /// whether it is tested, its colour, centre and tint.
    #[test]
    fn records_carry_the_flare() {
        let mut out = Vec::new();
        flare_records(&sprite(0.75, 2.0), &looking_along_y(), 7, true, &mut out);
        assert_eq!(out.len(), 6 * FLARE_RECORD_FLOATS);
        let first = &out[..FLARE_RECORD_FLOATS];
        assert_eq!(&first[..4], &[-2.0, 10.0, -1.0, 1.0], "the first corner, tested");
        assert_eq!(&first[4..8], &[0.0, 1.0, 7.0, 0.0], "map (u, 1 − v), the texel");
        assert_eq!(&first[12..16], &[0.0, 10.0, 0.0, 0.0]);
        assert_eq!(&first[16..18], &[0.5, 2.0]);
        let xs: Vec<f32> = out.chunks(FLARE_RECORD_FLOATS).map(|record| record[0]).collect();
        assert_eq!(xs, [-2.0, 2.0, -2.0, -2.0, 2.0, 2.0]);
        let mut untested = Vec::new();
        flare_records(&sprite(0.75, 2.0), &looking_along_y(), 7, false, &mut untested);
        assert_eq!(untested[3], 0.0, "the control: untested");
    }

    /// The state adds `SRC_ALPHA, ONE` into colour, untested.
    #[test]
    fn the_flares_add_untested() {
        let state = flare_state();
        assert_eq!(state.depth_compare, CompareKey::new(wgpu::CompareFunction::Always));
        assert_eq!(state.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert!(!state.depth_write);
    }

    /// The stage goes after the sprites, the result target at its slot.
    #[test]
    fn the_flares_follow_the_sprites() {
        let stage = |name| StageDesc { name, ..StageDesc::default() };
        let mut frame = FrameDesc { stages: vec![stage("transparents"), stage("particles"), stage(super::super::object_sprites::CHEAP_STAGE), stage("composite")], ..FrameDesc::default() };
        put_target(&mut frame, FLARE_RESULT, result_target());
        frame.stages.insert(after_sprites(&frame), flare_stage_desc());
        assert_eq!(position(&frame, FLARES_STAGE), Some(3));
        let TargetRef::Frame(index) = FLARE_RESULT else { unreachable!() };
        assert_eq!(frame.targets[index as usize].name, "flare occlusion");
        assert_eq!(frame.targets.len(), index as usize + 1);
    }
}

/// The flare gate (macOS, the GL oracle): the GL preview's flares against
/// these, resolved by FL-CORE between the cheap particles and the flares.
#[cfg(all(test, target_os = "macos"))]
mod gate {
    use super::super::object_sprites::SpriteKinds;
    use super::super::object_sprites::gate::{Case, Ours, gate};
    use blam_sim::models::model_features::paths::GEN3_FLARES;
    use crate::app::model_preview::next::games::reach::object_features::ObjectFeatureSwitches;

    /// The warthog's brake lights (`brakelights` forced on, its lens flares),
    /// a steady blue flare's effect scenery, and Beaver Creek's sun flare.
    /// Controls: the camera turned, and the object without its flares.
    #[test]
    fn reach_object_flares_match_the_gl_preview() {
        let cases = [
            Case { model: "objects\\vehicles\\human\\warthog\\warthog", kind: "vehicle", forced: &[("brakelights", 1.0)], time: None, framed: None },
            Case { model: "fx\\fx_library\\ambient\\lens_flares\\light_steady\\light_steady_blue_sm", kind: "effect_scenery", forced: &[], time: Some(2.0), framed: None },
            Case { model: "levels\\dlc\\cex_beaver_creek\\fx\\sun_flare", kind: "effect_scenery", forced: &[], time: Some(2.0), framed: None },
        ];
        gate("reach_object_flares_match_the_gl_preview", GEN3_FLARES, &cases, |turned| Ours { switches: ObjectFeatureSwitches::default(), sprites: SpriteKinds::NONE, flares: true, post: false, turned });
    }
}
