//! Halo 3's (and ODST's) object lens flares on the wgpu renderer (OF-H3):
//! the GL preview's `SpritePass::draw_flares` (`gen3/sprites.rs`), the last
//! of the object's sprites (`SpriteStage::Rest`: after the shield impact,
//! before the bloom), over FL-CORE's occlusion resolve
//! ([`crate::app::model_preview::next::effects::flare_resolve`]).
//!
//! - **Which flares.** Each of `gen3.flares` the panel shows
//!   (`GEN3_FLARES`), its object's function values, change colours and
//!   pose, the onset of its scale from an [`EffectOnsets`] kept across
//!   bakes (the GL slot's `effect_onsets`), its event time; a light's own
//!   flare goes out with its light (`FlareLight::state` none).
//! - **Occlusion.** `occlusion_patch` (Halo 3's `lens_flare_render_occlusion`,
//!   halo3.dll 0x1806AFC60: the drawn radius at an opacity of 1, the inner
//!   share) gives the patch, or none for a flare that takes no test (its
//!   share is 1, as the GL's `None => Some(1.0)`). The GL counts the patch
//!   drawn as `sprite_quad` makes it with two samples-passed queries
//!   (`sprite_occlusion_late`); here each patch is FL-CORE's
//!   `FlarePatch::sprite` of it, counted by the resolve pass the frame
//!   encodes before the flares' stage ([`Halo3ObjectFlares::frame_pass`]),
//!   whose result texel the draw reads (`flare_share`: −1 with no sample on
//!   screen, which draws nothing, as the GL's `None` skips the flare).
//! - **The sprite from the share.** Halo 3's sprite is not linear in its
//!   share: `occlusion_fraction` runs it through the flare's falloff
//!   transition (none at or under the minimum visible), and with `radius
//!   scaled by occlusion` the radius takes the transitioned fraction twice
//!   (Ares `render/render_lens_flares.cpp` 441-446). So the GPU does not
//!   rework it: the GL preview's own `Gen3FlareAt::sprite` is run on the CPU
//!   at the share of 1 (the reference quad: centre, corners, colour, turn)
//!   and across the shares where it draws, from the cut (found by bisection:
//!   the largest share that draws nothing) to 1 in [`TABLE_STEPS`] steps,
//!   each step's alpha and radius against the reference's; the vertex stage
//!   reads the counted share, gives nothing at or under the cut, and
//!   otherwise interpolates the table and scales the reference quad about
//!   its centre. Nothing else of the sprite depends on the share (its
//!   centre, turn, colour and tint do not: `sprite`).
//! - **Quad.** `sprite_quad`'s: the corners in the view's plane about the
//!   centre, turned, each brought to the centre's clip depth and `w`
//!   (`corner_scale`, a corner's `w` held at the near fraction).
//! - **Fragment** (`flare.frag`'s tint branch, which Halo 3's sprite takes:
//!   `tint = (modulation, tint power)`): `lifted = map^power · map`,
//!   `rgb = (lifted · modulation + map · colour) · alpha`, alpha 1; a power
//!   of 0 takes the plain colour-times-map branch.
//! - **State** (`begin_flares`, `flares_state`): `SRC_ALPHA, ONE` into
//!   colour, no depth test (Halo 3's sprites are never depth tested), the
//!   shared quads' [`QuadLook::Flare`].

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::app::model_preview::common::camera::{PERSPECTIVE_NEAR_FRACTION, sprite_pixels};
use blam_sim::models::model_features::paths::GEN3_FLARES;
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
use crate::app::model_preview::next::games::halo_ce::sprite_quads::{QuadLook, flare_corners, quad_state};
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
use blam_render::render::render_stages::DrawOrder;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageKind;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render_stages::TargetSet;
use blam_render::render::FrameDesc;
use blam_render::render::StageDesc;

/// The flares' entry.
pub const HALO3_OBJECT_FLARES: EntryName = EntryName("halo3 object flares");
/// The flares' stage.
pub const FLARE_STAGE: &str = "lens flares";
/// Steps of a flare's table from its cut to a share of 1.
pub const TABLE_STEPS: usize = 256;
/// Bisection steps finding a flare's cut.
const CUT_STEPS: usize = 24;
/// Floats in a corner's record (five `vec4`s).
pub const FLARE_RECORD_FLOATS: usize = 20;
/// A quad's two triangles in strip order.
const STRIP_TRIANGLES: [usize; 6] = [0, 1, 2, 2, 1, 3];

/// How a flare's share comes to its draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FlareShare {
    /// No test: the share is 1 (`occlusion_patch` none).
    Untested,
    /// Patch `index` of the frame's resolve.
    Counted(u32),
}

/// One flare's draw this bake: its reference sprite (at a share of 1) and
/// its table.
#[derive(Debug, Clone, PartialEq)]
pub struct FlareDraw {
    pub reference: FlareSpriteParts,
    pub share: FlareShare,
    /// The largest share that draws nothing (0 for an untested flare).
    pub cut: f32,
    /// `TABLE_STEPS + 1` entries from the cut to 1: alpha, and the radius
    /// over the reference's; empty for an untested flare.
    pub table: Vec<[f32; 2]>,
}

/// What the draw needs of a `FlareSprite` (kept apart so the tests can make
/// one).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlareSpriteParts {
    pub center: [f32; 3],
    pub extent: [f32; 2],
    pub rotation: f32,
    pub color: [f32; 3],
    pub alpha: f32,
    /// `(modulation, tint power)`; a power of 0 draws colour times map.
    pub tint: [f32; 2],
}

impl FlareSpriteParts {
    pub(in crate::app::model_preview) fn of(sprite: &FlareSprite) -> Self {
        Self { center: sprite.center, extent: sprite.extent, rotation: sprite.rotation, color: sprite.color, alpha: sprite.alpha, tint: sprite.tint.unwrap_or([0.0; 2]) }
    }

    fn sprite(&self) -> FlareSprite {
        FlareSprite {
            center: self.center,
            extent: self.extent,
            rotation: self.rotation,
            color: self.color,
            alpha: self.alpha,
            image: 0,
            highlight: None,
            tint: Some(self.tint),
            depth_tested: false,
        }
    }
}

/// A sprite's radius against `reference`'s (by the wider of its axes).
fn radius_ratio(sprite: &FlareSprite, reference: &FlareSpriteParts) -> f32 {
    let axis = usize::from(reference.extent[1].abs() > reference.extent[0].abs());
    if reference.extent[axis] == 0.0 { 0.0 } else { sprite.extent[axis] / reference.extent[axis] }
}

/// The table of a flare whose sprite at share `s` is `sprite_at(s)`, given
/// its reference at 1 (module doc): the cut (bisection between a share of 0,
/// which never draws, and 1), then [`TABLE_STEPS`] + 1 steps from just above
/// the cut to 1. None where the reference does not draw.
pub(in crate::app::model_preview) fn flare_table(sprite_at: impl Fn(f32) -> Option<FlareSprite>) -> Option<(FlareSpriteParts, f32, Vec<[f32; 2]>)> {
    let reference = FlareSpriteParts::of(&sprite_at(1.0)?);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..CUT_STEPS {
        let middle = (lo + hi) * 0.5;
        if sprite_at(middle).is_some() {
            hi = middle;
        } else {
            lo = middle;
        }
    }
    let table = (0..=TABLE_STEPS)
        .map(|step| {
            let share = if step == 0 { hi } else { lo + (1.0 - lo) * step as f32 / TABLE_STEPS as f32 };
            sprite_at(share).map_or([0.0; 2], |sprite| [sprite.alpha, radius_ratio(&sprite, &reference)])
        })
        .collect();
    Some((reference, lo, table))
}

/// The table read as the vertex stage reads it: none at or under the cut,
/// else the entries either side interpolated (the shader's twin).
#[cfg(test)]
pub fn table_at(cut: f32, table: &[[f32; 2]], share: f32) -> Option<[f32; 2]> {
    if share <= cut || table.len() < 2 {
        return None;
    }
    let steps = (table.len() - 1) as f32;
    let t = ((share - cut) / (1.0 - cut)).clamp(0.0, 1.0) * steps;
    let k = (t.floor() as usize).min(table.len() - 2);
    let f = t - k as f32;
    let (a, b) = (table[k], table[k + 1]);
    Some([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f])
}

/// A flare's six records (`FLARE_RECORD_FLOATS` each): corner and patch,
/// map coordinates with its table's start and steps, colour and reference
/// alpha, centre and cut, tint and a share fixed on the CPU (`fixed`: the
/// gates' count of the drawn depth; none reads the resolve).
pub(in crate::app::model_preview) fn flare_records(draw: &FlareDraw, view: &ViewFrame, table_start: u32, fixed: Option<Option<f32>>, out: &mut Vec<f32>) {
    let sprite = draw.reference.sprite();
    let corners = flare_corners(&sprite, view);
    let patch = match draw.share {
        FlareShare::Untested => -1.0,
        FlareShare::Counted(index) => index as f32,
    };
    let steps = if draw.table.is_empty() { 0.0 } else { (draw.table.len() - 1) as f32 };
    let (fixed_share, fixed_on) = match fixed {
        Some(share) => (share.unwrap_or(-1.0), 1.0),
        None => (-1.0, 0.0),
    };
    let [red, green, blue] = draw.reference.color;
    let [x, y, z] = draw.reference.center;
    for corner in STRIP_TRIANGLES {
        let [cx, cy, cz, u, v] = corners[corner];
        out.extend_from_slice(&[cx, cy, cz, patch]);
        out.extend_from_slice(&[u, v, table_start as f32, steps]);
        out.extend_from_slice(&[red, green, blue, draw.reference.alpha]);
        out.extend_from_slice(&[x, y, z, draw.cut]);
        out.extend_from_slice(&[draw.reference.tint[0], draw.reference.tint[1], fixed_share, fixed_on]);
    }
}

/// The flare program (module doc).
pub fn flare_wgsl() -> String {
    let counts = flare_counts_wgsl("occlusion");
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
@group(1) @binding(2) var occlusion: texture_2d<f32>;

struct Record {{
    // w: the patch (below 0: untested).
    position: vec4<f32>,
    // The map coordinates, the table's start and steps.
    uv: vec4<f32>,
    // The colour, and the reference alpha.
    color: vec4<f32>,
    // The centre; w: the cut.
    center: vec4<f32>,
    // The tint (modulation, power); a share fixed on the CPU (below 0:
    // none on screen), used when w is 1.
    tint: vec4<f32>,
}};
@group(2) @binding(0) var<storage, read> records: array<Record>;
@group(2) @binding(1) var<storage, read> table: array<vec4<f32>>;
{counts}
const NEAR: f32 = {PERSPECTIVE_NEAR_FRACTION:?};

struct VsOut {{
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) tint: vec2<f32>,
}};

@vertex
fn vs_flare(@location(0) unused: f32, @builtin(vertex_index) index: u32) -> VsOut {{
    var out: VsOut;
    out.position = vec4<f32>(0.0, 0.0, 0.0, 1.0) + vec4<f32>(unused * 0.0);
    out.uv = vec2<f32>(0.0);
    out.color = vec4<f32>(0.0);
    out.tint = vec2<f32>(0.0);
    if (index >= arrayLength(&records)) {{
        return out;
    }}
    let r = records[index];
    var alpha = r.color.a;
    var ratio = 1.0;
    if (r.position.w >= 0.0) {{
        var share = flare_share(u32(r.position.w + 0.5));
        if (r.tint.w > 0.5) {{
            share = r.tint.z;
        }}
        let cut = r.center.w;
        if (share < 0.0 || share <= cut) {{
            return out;
        }}
        let steps = r.uv.w;
        let t = clamp((share - cut) / (1.0 - cut), 0.0, 1.0) * steps;
        let k = min(floor(t), steps - 1.0);
        let f = t - k;
        let start = u32(r.uv.z + 0.5) + u32(k);
        let entry = mix(table[start], table[start + 1u], vec4<f32>(f));
        alpha = entry.x;
        ratio = entry.y;
        if (alpha <= 0.0 || ratio <= 0.0) {{
            return out;
        }}
    }}
    let center = r.center.xyz;
    let world = center + (r.position.xyz - center) * ratio;
    // `sprite_quad`: the corner brought to the centre's w and depth.
    let middle = draw.view_proj * vec4<f32>(center, 1.0);
    let k = draw.view_proj * vec4<f32>(world, 1.0);
    let scale = middle.w / max(k.w, NEAR);
    var clip = vec4<f32>(k.xy * scale, middle.z, middle.w);
    if (draw.params.x > 0.5) {{
        clip.z = (clip.z + clip.w) * 0.5;
    }}
    clip.y = -clip.y;
    out.position = clip;
    out.uv = r.uv.xy;
    out.color = vec4<f32>(r.color.rgb, alpha);
    out.tint = r.tint.xy;
    return out;
}}

// `flare.frag`'s tint branch, or colour times map with no power.
@fragment
fn fs_flare(i: VsOut) -> @location(0) vec4<f32> {{
    let m = textureSample(map, map_sampler, i.uv);
    let c = i.color;
    if (i.tint.y > 0.0) {{
        let lifted = pow(m, vec4<f32>(i.tint.y)) * m;
        return vec4<f32>((lifted.rgb * i.tint.x + m.rgb * c.rgb) * c.a, 1.0);
    }}
    return vec4<f32>(c.rgb * m.rgb, c.a * m.a);
}}
"#
    )
}

#[derive(Default)]
struct FeedState {
    /// Per flare, this bake's draw (none: nothing drawn).
    draws: Vec<Option<FlareDraw>>,
    /// The camera's frame the records were made from.
    view: Option<ViewFrame>,
    /// Per flare, its records and table (none: nothing drawn).
    storage: Vec<Option<(StorageData, StorageData)>>,
    patches: Vec<FlarePatch>,
    /// Per patch, a share fixed on the CPU (the gates).
    fixed: Option<Vec<Option<f32>>>,
    onsets: EffectOnsets,
}

impl FeedState {
    /// Each flare's storage from its draw.
    fn restore(&mut self) {
        let Some(view) = self.view else { return };
        self.storage = self
            .draws
            .iter()
            .map(|draw| {
                let draw = draw.as_ref()?;
                let fixed = match (draw.share, &self.fixed) {
                    (FlareShare::Counted(index), Some(shares)) => Some(shares.get(index as usize).copied().flatten()),
                    _ => None,
                };
                let mut records = Vec::with_capacity(6 * FLARE_RECORD_FLOATS);
                flare_records(draw, &view, 0, fixed, &mut records);
                // At least one entry: a storage array is never empty.
                let mut table: Vec<f32> = draw.table.iter().flat_map(|&[alpha, ratio]| [alpha, ratio, 0.0, 0.0]).collect();
                table.extend_from_slice(&[0.0; 4]);
                let bytes = |floats: &[f32]| StorageData::new(Arc::from(floats.iter().flat_map(|value| value.to_le_bytes()).collect::<Vec<u8>>()));
                Some((bytes(&records), bytes(&table)))
            })
            .collect();
    }
}

struct FlareFeed {
    state: Mutex<FeedState>,
    /// The frame target the resolve writes, as the frame last placed it.
    target: AtomicU32,
}

impl FlareFeed {
    fn lock(&self) -> std::sync::MutexGuard<'_, FeedState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn storage(&self, index: usize) -> Option<(StorageData, StorageData)> {
        self.lock().storage.get(index).cloned().flatten()
    }
}

/// One flare's material: its map, this bake's records.
pub struct Halo3FlareMaterial {
    index: usize,
    feed: Arc<FlareFeed>,
    vertex: ShaderStage,
    fragment: ShaderStage,
    map: MaterialTexture,
    state: PassState,
}

impl MaterialPasses for Halo3FlareMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        if entry != HALO3_OBJECT_FLARES {
            return None;
        }
        self.feed.storage(self.index)?;
        Some(PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: particle_layout().id(), interface: None, state: self.state.clone() })
    }

    /// Its map, and the resolve's result target.
    fn draw_textures(&self, entry: EntryName, _draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if entry != HALO3_OBJECT_FLARES {
            return Vec::new();
        }
        let target = TargetRef::Frame(self.feed.target.load(Ordering::Relaxed));
        vec![self.map.clone(), MaterialTexture::frame(target, SamplerState::point_clamp())]
    }

    fn draw_storage(&self, entry: EntryName, _draw: &DrawContext<'_>) -> Vec<StorageData> {
        if entry != HALO3_OBJECT_FLARES {
            return Vec::new();
        }
        match self.feed.storage(self.index) {
            Some((records, table)) => vec![records, table],
            None => vec![StorageData::new(Arc::from(Vec::new())), StorageData::new(Arc::from(vec![0u8; 16]))],
        }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The object's lens flares in a scene (module doc).
pub struct Halo3ObjectFlares {
    feed: Arc<FlareFeed>,
    /// The flares' scene instance.
    pub instance: u32,
    /// The resolve pass for the result target it writes (made again when
    /// the frame moves the target).
    pass: Mutex<Option<(TargetRef, Arc<FlareResolvePass>)>>,
    pub notes: Vec<String>,
}

impl Halo3ObjectFlares {
    /// `frame`'s flares as one mesh of a part each (six records' indices),
    /// one instance tagged `OBJECT` at the identity; none without flares.
    pub(in crate::app::model_preview) fn attach(frame: &ModelGpuFrame, scene: &mut Scene) -> Option<Self> {
        let flares = &frame.preview.gen3.flares;
        if flares.is_empty() {
            return None;
        }
        let feed = Arc::new(FlareFeed { state: Mutex::new(FeedState::default()), target: AtomicU32::new(0) });
        let source: Arc<str> = Arc::from(flare_wgsl());
        let vertex = ShaderStage { label: "halo3 object flares", source: StageSource::Wgsl(Arc::clone(&source)), entry: "vs_flare".to_owned() };
        let fragment = ShaderStage { label: "halo3 object flares", source: StageSource::Wgsl(source), entry: "fs_flare".to_owned() };
        let mut parts = Vec::with_capacity(flares.len());
        let mut indices = Vec::with_capacity(flares.len() * 6);
        for (index, at) in flares.iter().enumerate() {
            let material = Arc::new(Halo3FlareMaterial {
                index,
                feed: Arc::clone(&feed),
                vertex: vertex.clone(),
                fragment: fragment.clone(),
                map: map_texture(Some(at.bitmap()), None),
                state: quad_state(QuadLook::Flare { depth_tested: false }),
            });
            let id = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: material });
            let start = indices.len() as u32;
            indices.extend(0..6u32);
            parts.push(MeshPart { index_start: start, index_count: 6, material: id, kind: PartKind::Transparent, sort: Some(SortPoint { position: [0.0; 3], farther: 0.0, plane: None }) });
        }
        let reach = 1.0e5;
        scene.meshes.push(MeshEntry {
            desc: MeshDesc { layout: particle_layout(), vertices: Arc::from(vec![0u8; 6 * 4]), indices: Arc::from(indices), parts, streams: Vec::new(), bounds: Aabb { min: [-reach; 3], max: [reach; 3] } },
        });
        scene.instances.push(Instance {
            mesh: MeshId(scene.meshes.len() as u32 - 1),
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: DrawableTags::OBJECT,
            pick: PickId::NONE,
        });
        let mut notes = Vec::new();
        if flares.len() > MAX_FLARES as usize {
            notes.push(format!("{} flares; the resolve counts the first {MAX_FLARES} patches", flares.len()));
        }
        Some(Self { feed, instance: scene.instances.len() as u32 - 1, pass: Mutex::new(None), notes })
    }

    /// The instance for the frame's visible set, drawn whole.
    pub fn visible(&self) -> Vec<(u32, f32)> {
        vec![(self.instance, 1.0)]
    }

    /// `frame` drawn at `size` (module doc): each flare's patch, reference
    /// sprite and table.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        let view = camera_view_frame(&frame.camera);
        let gpu_view = View::of_orbit(&frame.camera, size);
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let viewport = [size[0] as i32, size[1] as i32];
        let pixels = |center: [f32; 3], half: [f32; 2]| sprite_pixels(&frame.camera, viewport, center, half);
        let mut state = self.feed.lock();
        let mut draws = Vec::with_capacity(frame.preview.gen3.flares.len());
        let mut patches = Vec::new();
        for (index, at) in frame.preview.gen3.flares.iter().enumerate() {
            let draw = flare_draw(frame, index, at, &view, bones, &pixels, &mut state.onsets, |patch| {
                if patches.len() >= MAX_FLARES as usize {
                    return None;
                }
                patches.push(FlarePatch::sprite(&gpu_view, &view, patch));
                Some(patches.len() as u32 - 1)
            });
            draws.push(draw);
        }
        state.draws = draws;
        state.patches = patches;
        state.view = Some(view);
        state.fixed = None;
        state.restore();
    }

    /// The flares drawing this bake, and how many take a test.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn counts(&self) -> (usize, usize) {
        let state = self.feed.lock();
        (state.draws.iter().flatten().count(), state.patches.len())
    }

    /// This bake's patches, in resolve order.
    pub fn patches(&self) -> Vec<FlarePatch> {
        self.feed.lock().patches.clone()
    }

    /// Fix each patch's share on the CPU (the gates' count of the drawn
    /// depth, FL-CORE's `count_patch`) in place of the resolve's.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn fix_shares(&self, shares: Vec<Option<f32>>) {
        let mut state = self.feed.lock();
        state.fixed = Some(shares);
        state.restore();
    }

    /// The resolve's target and the flares' stage into `desc`: the target
    /// after the frame's own, the stage after everything that lights the
    /// scene and before the bloom (`SpriteStage::Rest`, then the bloom, in
    /// `Gen3State::draw`). Call it after every other target is added.
    pub fn add_flare_stage(&self, desc: &mut FrameDesc) {
        let target = desc.targets.len() as u32;
        desc.targets.push(result_target());
        self.feed.target.store(target, Ordering::Relaxed);
        let at = desc
            .stages
            .iter()
            .position(|stage| stage.name == "camo bloom source" || super::object_features::is_bloom_stage(stage.name) || stage.name == "composite")
            .unwrap_or(desc.stages.len());
        desc.stages.insert(at, flare_stage());
    }

    /// The resolve, encoded right before the flares' stage of `desc` (a
    /// frame [`Self::add_flare_stage`] placed them in), with this bake's
    /// patches; none without the stage or a patch.
    pub(in crate::app::model_preview) fn frame_pass(&self, desc: &FrameDesc) -> Option<(usize, Arc<dyn FramePass>)> {
        let stage = desc.stages.iter().position(|stage| stage.name == FLARE_STAGE)?;
        let target = desc.target_named("flare occlusion")?;
        let patches = self.patches();
        if patches.is_empty() {
            return None;
        }
        let mut held = self.pass.lock().unwrap_or_else(PoisonError::into_inner);
        let pass = match &*held {
            Some((known, pass)) if *known == target => Arc::clone(pass),
            _ => {
                let pass = Arc::new(FlareResolvePass::new(target, TargetRef::Depth));
                *held = Some((target, Arc::clone(&pass)));
                pass
            }
        };
        pass.set_patches(patches);
        Some((stage, pass as Arc<dyn FramePass>))
    }
}

/// `draw_flares` for flare `index` (module doc): none when it draws nothing
/// this frame; `count` takes its patch into the resolve and hands back its
/// index (none past the resolve's room).
#[allow(clippy::too_many_arguments)]
fn flare_draw(
    frame: &ModelGpuFrame,
    index: usize,
    at: &Gen3FlareAt,
    view: &ViewFrame,
    bones: Option<&[[f32; 4]]>,
    pixels: &dyn Fn([f32; 3], [f32; 2]) -> f32,
    onsets: &mut EffectOnsets,
    count: impl FnOnce(&FlareSprite) -> Option<u32>,
) -> Option<FlareDraw> {
    if !frame.shown.is(GEN3_FLARES, index) {
        return None;
    }
    let values = frame.function_values_of_object(at.object);
    let onset = onsets.of(at.object, at.scale_name(), values, frame.time);
    let event_time = at.event_time(frame.time, onset);
    // A light's own flare goes out with its light.
    let colors = frame.change_colors_of_object(at.object);
    let light = match at.light().map(|light| light.state(values, &colors, frame.time, onset)) {
        Some(None) => return None,
        state => state.flatten(),
    };
    let flare_at = Gen3FlareFrame { light, values, bones, view, time: event_time };
    match at.occlusion_patch(flare_at, pixels) {
        None => {
            let sprite = at.sprite(flare_at, 1.0, 0)?;
            Some(FlareDraw { reference: FlareSpriteParts::of(&sprite), share: FlareShare::Untested, cut: 0.0, table: Vec::new() })
        }
        Some(patch) => {
            let (reference, cut, table) = flare_table(|share| at.sprite(flare_at, share, 0))?;
            let share = FlareShare::Counted(count(&patch)?);
            Some(FlareDraw { reference, share, cut, table })
        }
    }
}

/// The flares' stage: their entry into the accumulation, the depth attached
/// read only (no test: their state compares always).
pub fn flare_stage() -> StageDesc {
    StageDesc {
        name: FLARE_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::Transparent },
        entry: HALO3_OBJECT_FLARES,
        order: DrawOrder::StateSorted,
        depth_read_only: true,
        ..StageDesc::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sprite(alpha: f32, radius: f32) -> FlareSprite {
        FlareSprite { center: [0.0, 10.0, 0.0], extent: [radius * 2.0, radius], rotation: 0.3, color: [1.0, 0.5, 0.25], alpha, image: 0, highlight: None, tint: Some([0.5, 2.0]), depth_tested: false }
    }

    /// Halo 3's shape (module doc): nothing at or under a minimum, the
    /// fraction a smooth curve, the alpha by it and the radius by
    /// `(1 + f) / 2 · f`.
    fn halo3_like(share: f32) -> Option<FlareSprite> {
        if share <= 0.05 {
            return None;
        }
        let fraction = share * share * (3.0 - 2.0 * share);
        Some(sprite(0.8 * fraction, ((1.0 + fraction) * 0.5).clamp(0.0, 1.0) * fraction))
    }

    /// The table finds the cut and reads back the sprite between its steps
    /// within a byte of its alpha and a thousandth of its radius; at and
    /// under the cut nothing. The control: a linear read of the share (the
    /// shared quads' trick) misses Halo 3's sprite by far more.
    #[test]
    fn the_table_follows_a_sprite_not_linear_in_its_share() {
        let (reference, cut, table) = flare_table(halo3_like).expect("draws at 1");
        assert!((cut - 0.05).abs() < 1e-5, "{cut}");
        assert_eq!(table.len(), TABLE_STEPS + 1);
        assert_eq!(reference.alpha, 0.8);
        assert_eq!(table_at(cut, &table, cut), None, "at the cut");
        assert_eq!(table_at(cut, &table, 0.01), None);
        assert!(table_at(cut, &table, 0.0501).is_some(), "just past it");
        let mut linear_miss = 0.0f32;
        for k in 1..200 {
            let share = 0.051 + 0.949 * k as f32 / 200.0;
            let want = halo3_like(share).unwrap();
            let [alpha, ratio] = table_at(cut, &table, share).unwrap();
            assert!((alpha - want.alpha).abs() < 0.5 / 255.0, "{share}: {alpha} against {}", want.alpha);
            assert!((ratio - want.extent[1] / reference.extent[1]).abs() < 1e-3, "{share}");
            linear_miss = linear_miss.max((reference.alpha * share - want.alpha).abs());
        }
        assert!(linear_miss > 10.0 / 255.0, "the control: {linear_miss}");
    }

    /// A flare whose reference does not draw has no table.
    #[test]
    fn a_flare_dark_at_one_has_no_table() {
        assert!(flare_table(|_| None).is_none());
    }

    /// The records carry the corner, the patch, the table's place, the
    /// reference colour and alpha, the centre and cut, the tint and the
    /// fixed share; an untested flare names no patch.
    #[test]
    fn records_carry_the_draw() {
        let view = ViewFrame { eye: [0.0; 3], forward: [0.0, 1.0, 0.0], right: [1.0, 0.0, 0.0], up: [0.0, 0.0, 1.0] };
        let draw = FlareDraw { reference: FlareSpriteParts::of(&sprite(0.8, 1.0)), share: FlareShare::Counted(3), cut: 0.05, table: vec![[0.0; 2]; TABLE_STEPS + 1] };
        let mut out = Vec::new();
        flare_records(&draw, &view, 0, Some(Some(0.5)), &mut out);
        assert_eq!(out.len(), 6 * FLARE_RECORD_FLOATS);
        assert_eq!(out[3], 3.0);
        assert_eq!(out[7], TABLE_STEPS as f32);
        assert_eq!(&out[8..12], &[1.0, 0.5, 0.25, 0.8]);
        assert_eq!(&out[12..16], &[0.0, 10.0, 0.0, 0.05]);
        assert_eq!(&out[16..20], &[0.5, 2.0, 0.5, 1.0]);
        let untested = FlareDraw { share: FlareShare::Untested, table: Vec::new(), ..draw };
        let mut plain = Vec::new();
        flare_records(&untested, &view, 0, None, &mut plain);
        assert_eq!((plain[3], plain[7], plain[19]), (-1.0, 0.0, 0.0));
    }

    /// The program validates; the stage adds into the accumulation.
    #[test]
    fn the_program_validates() {
        let source = flare_wgsl();
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("the flare WGSL validates");
        let stage = flare_stage();
        assert_eq!((stage.entry, stage.targets.color.clone()), (HALO3_OBJECT_FLARES, vec![TargetRef::Hdr]));
        assert!(stage.depth_read_only);
    }
}

/// The flare gate: the Warthog (its running headlights) and the Sentinel
/// constructor (its eye light's flare), each flare's scale forced on. The
/// share is FL-CORE's CPU count (`count_patch`) of the depth the object
/// frame drew, fixed into the draw; the GPU resolve has FL-CORE's own GPU
/// test, and the host runs it ([`Halo3ObjectFlares::frame_pass`]).
///
/// The constructor is looked at from in front (yaw −1). Its `eyelight`
/// flare (`fx\eyelight\eyelight`) has a falloff angle of 60° and a cutoff
/// of 120° about its marker's forward, which is the body's +x (the marker
/// turns 15° about y, undoing `root_body`'s rest turn). The shots' usual
/// yaw (0.6, pitch 0.25) puts the eye at (−0.55, −0.80, 0.25) of the
/// way out, 123° off that forward: past the cutoff, so
/// `lens_flare_evaluate_parameters`' cone (Ares `render_lens_flares.cpp`
/// 831-866; `Gen3FlareAt::parameters` here and in the GL) leaves it no
/// brightness, and neither picture drew it (switch failures 5: the off
/// control matched 100%). From yaw −1 the eye is 35° off (51° turned by
/// the control's 0.3), inside the falloff.
#[cfg(all(test, target_os = "macos"))]
mod gate {
    use super::super::object_volumes::sprite_gate::{Attached, SpriteCase, run_sprite_cases};
    use super::*;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::next::effects::flare_resolve::count_patch;
    use blam_render::rasterizer::rasterizer_readback::read_back_depth;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use crate::core::game::GameId;

    fn flare_scales(frame: &ModelGpuFrame) -> Vec<String> {
        frame.preview.gen3.flares.iter().flat_map(|at| at.scale_names().map(str::to_owned)).filter(|name| !name.is_empty()).collect()
    }

    fn attach(built: &mut super::super::object_frame::Halo3ObjectScene, frame: &ModelGpuFrame) -> Result<Attached, String> {
        let flares = Arc::new(Halo3ObjectFlares::attach(frame, &mut built.scene).ok_or_else(|| "the object has no flares".to_owned())?);
        let mut notes = flares.notes.clone();
        notes.push(format!("{} flares", frame.preview.gen3.flares.len()));
        let (baked, staged, counted, fixed) = (Arc::clone(&flares), Arc::clone(&flares), Arc::clone(&flares), Arc::clone(&flares));
        Ok(Attached {
            instances: flares.visible(),
            bake: Box::new(move |frame: &ModelGpuFrame| baked.bake(frame, SHOT_SIZE)),
            stages: Box::new(move |desc: &mut FrameDesc| staged.add_flare_stage(desc)),
            off_stages: None,
            drawn: Box::new(move || counted.counts().0),
            between: Some(Box::new(move |gpu: &Gpu, targets: &SceneTargets, view: &View| {
                let depth = read_back_depth(gpu, &targets.depth);
                let size = targets.size;
                let at = |texel: [i32; 2]| depth.get(texel[1] as usize * size[0] as usize + texel[0] as usize).copied().unwrap_or(0.0);
                let shares = fixed.patches().iter().map(|patch| count_patch(at, size, patch, view.depth).and_then(|counts| counts.share())).collect();
                fixed.fix_shares(shares);
            })),
            notes,
        })
    }

    #[test]
    fn halo3_object_flares_match_the_gl_preview() {
        run_sprite_cases(
            "halo3_object_flares_match_the_gl_preview",
            GameId::Halo3,
            &[
                SpriteCase { model: "objects\\vehicles\\warthog\\warthog", kind: "vehicle", keep: &["gen3.flares"], force: flare_scales, time: 0.0, yaw: 0.6, aim: None },
                SpriteCase {
                    model: "objects\\levels\\multi\\s3d_edge\\sentinel_edge\\sentinel_constructor_edge",
                    kind: "creature",
                    keep: &["gen3.flares"],
                    force: flare_scales,
                    time: 0.0,
                    // In front, inside its flare's cone (the gate's doc).
                    yaw: -1.0,
                    aim: None,
                },
            ],
            &attach,
        );
    }
}
