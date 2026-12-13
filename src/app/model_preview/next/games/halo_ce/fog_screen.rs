//! Halo CE's fog screen (pass 22, `structure_render_fog_screen` MCC
//! `0x893D30`; 3-ce §A.1): up to four full-screen layers of the planar fog
//! tag's `map`, rotated with the camera's yaw, scrolled by strafing and by a
//! wind, recycled front to back as the camera walks, added over the frame
//! where the camera is inside the fog (the eye density is above 0).
//!
//! What runs, per window (the game's `_rasterizer_environment_fog_screen_begin`
//! MCC `0x849640`, `_wind_update` `0x84B340`, `_end` `0x84A940`):
//!
//! - **Who has one** (`structure_get_planar_fog` MCC `0x8977E0`, CE-E's
//!   `Halo1LevelAssembly::fog_screen`): the planar fog's tag, else sky 0's
//!   `indoor fog screen` at the external intensity.
//! - **Active** (MCC `0x84AEC0`): the primary target (never the mirror
//!   view), `layer count` > 0, a `map`, `far distance` and `far density`
//!   not 0, and an eye density above 0 ([`eye_density`]).
//! - **State** ([`FogScreenState`]): layer slot rotation, the accumulated
//!   yaw, the depth fraction `z`, the slot offsets and the wind, stepped once
//!   a frame from the camera's motion since the last frame
//!   ([`FogScreenState::step`]). Random numbers are the game's local
//!   generator (`seed × 1664525 + 1013904223`) from a fixed seed, so a frame
//!   is reproducible.
//! - **Layers** (A.1.8): per layer a depth `dist`, a density
//!   `(1 − |2t − 1|³)² × eye density × far density` split over the map's
//!   three channels by the animation fraction (quadratic Bernstein weights),
//!   and a texture transform; `psh/fog_screen.psh`'s sum `colour × (1 −
//!   Π(1 − τᵢ))` with its register order (`c1` = layer 2's weights, `c2` =
//!   layer 1's).
//! - **Depth ramp.** The game's sub-pass 0 changes no colour (every kit
//!   tag has a density gradient and screen flags 0; A.1.10). Sub-pass 1
//!   adds `colour × (1 − T) × (1 − A)`, `A` the destination alpha that the
//!   redraw of opaque structure and collected models (`psh/fog.psh`) leaves:
//!   `1 − A = lerp(near density / far density, 1, S(t))`, `S` the
//!   `rasterizer data` `planar fog density` map along `t = (view depth −
//!   near) / (far − near)`, and 1 where nothing was redrawn. Here the same
//!   ramp comes from the depth buffer in one pass (the research's one-pass
//!   form, A.1.10), so every opaque surface the depth holds gets it, the
//!   clear (sky) gets 1. Differences (A.1.10): an object whose centre is past
//!   `far distance` takes its own depth's ramp here and 1 in the game, and
//!   transparents that wrote depth (water) take theirs.
//!
//! Drawn: one quad (Reach's screen quad mesh), its own WGSL stages after the
//! sorted transparents, additive (`ONE, ONE` into colour: what
//! `INVDESTALPHA, ONE` gives once the destination alpha holds `1 − ramp`),
//! the depth attached read-only.

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::render::render_fog_halo1::{FogScreen, Halo1ViewFog};

use super::level_view::CeLevelView;
use super::materials::{clamp_bilinear, image_texture, solid};
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::decode_image;
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::Mat4;
use crate::app::model_preview::next::games::reach::screen_fog::{invert, screen_quad_layout, screen_quad_mesh};
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CompareKey, CullKey};
use crate::app::model_preview::next::gpu::{Filter, PassState, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM;
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::{
    DrawContext, DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshEntry, MeshId, PassRef, PickId,
    Scene, VertexKind,
};
use crate::app::model_preview::next::stages::desc::{PassFilter, Select, StageKind, StageView, TargetRef, TargetSet};
use crate::app::model_preview::next::stages::StageDesc;
use crate::app::model_preview::next::scene::VisibleSet;
use crate::core::shader_translate::SamplerKind;

/// The fog screen stage's entry.
pub const FOG_SCREEN: EntryName = EntryName("ce fog screen");
/// The quad's tags: drawn only by the fog screen stage, which names its one
/// instance.
pub const FOG_SCREEN_TAGS: DrawableTags = DrawableTags::SCREEN;
/// The pick kind of the quad.
pub const FOG_SCREEN_PICK_KIND: u8 = 10;

/// The animation phase of each slot (MCC table `0xB341C0`).
pub const SLOT_PHASE: [f32; 4] = [0.0, 0.7135, 0.3422, 0.5798];

/// The seed the state's generator starts from (the game's is the local,
/// non-deterministic seed; any start gives the same kind of picture).
pub const FOG_SCREEN_SEED: u32 = 0x1234_5678;

/// The game's local random numbers (A.1.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalRandom(pub u32);

impl LocalRandom {
    fn step(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0
    }

    /// `real_random`: `(seed >> 16) / 65535`.
    pub fn real(&mut self) -> f32 {
        (self.step() >> 16) as f32 / 65535.0
    }

    /// `real_random_range(a, b)`.
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + self.real() * (b - a)
    }

    /// `random_boolean`: the stepped seed is not negative.
    pub fn boolean(&mut self) -> bool {
        (self.step() as i32) >= 0
    }
}

/// The eye density (`local_fog_eye_density` MCC `0x563B4A8`, A.1.3): from
/// the external intensity in the sky case, else how far the eye sits below
/// the fog plane's `start distance` toward its `opaque depth`; `None` when
/// it is not above 0 (the screen is off).
pub fn eye_density(screen: &FogScreen, external: Option<f32>, fog: &Halo1ViewFog) -> Option<f32> {
    let density = match external {
        Some(intensity) => intensity.clamp(0.0, 1.0),
        None => {
            let [nx, ny, nz, d] = fog.planar.plane;
            let e = fog.eye;
            let depth = fog.planar.opaque_depth;
            let mut start = screen.start_distance_from_fog_plane;
            if start == -depth {
                start = 0.0001 - depth;
            }
            let height = nx * e[0] + ny * e[1] + nz * e[2] - d;
            ((height - start) / (-depth - start)).min(1.0)
        }
    };
    (density > 0.0).then_some(density)
}

/// Whether the screen can draw at all (the enable test's tag conditions,
/// MCC `0x84AEC0`): layers, a map, and non-zero far distance and density.
pub fn screen_enabled(screen: &FogScreen, map_bitmaps: usize) -> bool {
    screen.layer_count > 0 && screen.map.is_some() && map_bitmaps > 0 && screen.distance.1 != 0.0 && screen.density.1 != 0.0
}

/// A rigid world-to-view map: rows right, up, back (`render_camera_build_frustum`
/// MCC `0x827C90`: z is −forward), and the eye.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewFrame {
    pub axes: [[f32; 3]; 3],
    pub eye: [f32; 3],
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize2(v: [f32; 2]) -> [f32; 2] {
    let length = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if length < 0.0001 { [1.0, 0.0] } else { [v[0] / length, v[1] / length] }
}

impl ViewFrame {
    pub fn of(view: &View) -> Self {
        Self { axes: super::materials::view_axes(view), eye: view.position }
    }

    /// The map applied to a world vector.
    fn linear(&self, v: [f32; 3]) -> [f32; 3] {
        self.axes.map(|axis| dot3(axis, v))
    }

    /// The inverse's linear part applied to a view vector.
    fn unlinear(&self, v: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|k| self.axes[0][k] * v[0] + self.axes[1][k] * v[1] + self.axes[2][k] * v[2])
    }
}

/// `M = world_to_view(now) ∘ translate(wind) ∘ world_to_view(previous)⁻¹`
/// (A.1.6), as its linear part applied to a view vector and its
/// translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameMotion {
    pub now: ViewFrame,
    pub previous: ViewFrame,
    pub wind: [f32; 3],
}

impl FrameMotion {
    pub fn vector(&self, v: [f32; 3]) -> [f32; 3] {
        self.now.linear(self.previous.unlinear(v))
    }

    pub fn translation(&self) -> [f32; 3] {
        let moved: [f32; 3] = std::array::from_fn(|k| self.previous.eye[k] + self.wind[k] - self.now.eye[k]);
        self.now.linear(moved)
    }

    pub fn point(&self, p: [f32; 3]) -> [f32; 3] {
        let v = self.vector(p);
        let t = self.translation();
        [v[0] + t[0], v[1] + t[1], v[2] + t[2]]
    }
}

/// The wind (A.1.5): state offsets +44..+76.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FogWind {
    pub dir: [f32; 2],
    pub speed: f32,
    pub target_dir: [f32; 2],
    pub target_speed: f32,
    pub time_of_last_change: f32,
    pub period: f32,
    pub last_tick: Option<i64>,
}

/// What one frame's screen draws.
#[derive(Debug, Clone, PartialEq)]
pub struct FogScreenFrame {
    /// `XFORM_X[i]`, `XFORM_Y[i]` (c13 + 2i, c14 + 2i).
    pub xform_x: [[f32; 4]; 4],
    pub xform_y: [[f32; 4]; 4],
    /// Per layer the map's R, G, B weights (`weights[i]`; zero past the
    /// layer count, A.1.11).
    pub weights: [[f32; 3]; 4],
    /// Per layer the `map` bitmap it samples.
    pub bitmaps: [usize; 4],
    pub layers: usize,
    /// c4: the screen's `color`, else the planar fog's.
    pub color: [f32; 3],
    /// `(near distance, far distance, near density / far density)`.
    pub gradient: [f32; 3],
    /// Not `no texture-based falloff`: the ramp reads the density map.
    pub texture_falloff: bool,
}

/// The per-window state (A.1.4, 80 bytes at MCC `0x563B360`).
#[derive(Debug, Clone, PartialEq)]
pub struct FogScreenState {
    pub layer_index: u16,
    pub rotation: f32,
    pub z: f32,
    pub offsets: [[f32; 2]; 4],
    pub wind: FogWind,
    pub previous: Option<ViewFrame>,
    pub random: LocalRandom,
    /// The game time of the last step (the frame's seconds are the
    /// difference).
    pub last_time: Option<f32>,
}

impl FogScreenState {
    pub fn new(seed: u32) -> Self {
        Self { layer_index: 0, rotation: 0.0, z: 0.0, offsets: [[0.0; 2]; 4], wind: FogWind::default(), previous: None, random: LocalRandom(seed), last_time: None }
    }

    /// `rasterizer_environment_fog_screen_wind_update` (MCC `0x84B340`), at
    /// most once a game tick (30 a second); the frame's wind displacement
    /// `(dir.x, dir.y, 0) × speed × frame seconds`.
    fn wind_step(&mut self, screen: &FogScreen, time: f32, dt: f32) -> [f32; 3] {
        if screen.wind_velocity.1 <= 0.0 {
            return [0.0; 3];
        }
        let tick = (time * 30.0).floor() as i64;
        if self.wind.last_tick != Some(tick) {
            self.wind.last_tick = Some(tick);
            let w = screen.wind_acceleration_weight;
            let wind = &mut self.wind;
            wind.dir = normalize2([wind.dir[0] * (1.0 - w) + wind.target_dir[0] * w, wind.dir[1] * (1.0 - w) + wind.target_dir[1] * w]);
            wind.speed = wind.speed * (1.0 - w) + wind.target_speed * w;
            if time - wind.time_of_last_change >= wind.period {
                let p = self.random.real().powf(1.0 - screen.wind_perpendicular_weight);
                let sign = if self.random.boolean() { 1.0 } else { -1.0 };
                let wind = &mut self.wind;
                let [x, y] = wind.dir;
                wind.target_dir = normalize2([x * (1.0 - p) - y * sign * p, y * (1.0 - p) + x * sign * p]);
                wind.target_speed = self.random.range(screen.wind_velocity.0, screen.wind_velocity.1);
                self.wind.time_of_last_change = time;
                self.wind.period = self.random.range(screen.wind_period.0, screen.wind_period.1);
            }
        }
        let wind = &self.wind;
        [wind.dir[0] * wind.speed * dt, wind.dir[1] * wind.speed * dt, 0.0]
    }

    /// One frame (A.1.4–A.1.8) from `view` at game time `time` (seconds),
    /// with `map_bitmaps` bitmaps in the map and eye density `density`;
    /// `None` when the depth fraction falls outside `[0, 1)` ("base z
    /// failure": the pass is skipped).
    pub fn step(&mut self, screen: &FogScreen, view: &View, time: f32, density: f32, map_bitmaps: usize, planar_color: [f32; 3]) -> Option<FogScreenFrame> {
        let count = usize::from(screen.layer_count.clamp(1, 4));
        let now = ViewFrame::of(view);
        if self.previous.is_none() {
            // The one-time initialisation: offsets for the layers of the fog
            // active then, the previous view the current one.
            let Self { offsets, random, .. } = self;
            for offset in offsets.iter_mut().take(count) {
                *offset = [random.real(), random.real()];
            }
        }
        let previous = self.previous.unwrap_or(now);
        let dt = self.last_time.map_or(0.0, |last| (time - last).max(0.0));
        self.last_time = Some(time);
        let wind = self.wind_step(screen, time, dt);
        let motion = FrameMotion { now, previous, wind };
        self.previous = Some(now);

        let (near, far) = screen.distance;
        let spacing = (far - near) / count as f32;
        let [w, h] = view.size.map(|side| side.max(1) as f32);
        let aspect = h / w;
        // tan(fov / 2) from the projection's y scale.
        let tan_half = 1.0 / view.projection[1][1].abs().max(1e-6);
        let k = (screen.map_scale * 0.5) / (tan_half * aspect * far);
        let x_axis = motion.vector([1.0, 0.0, 0.0]);
        self.rotation += x_axis[1].atan2(x_axis[0]) * screen.rotation_multiplier;
        let (sn, cs) = self.rotation.sin_cos();
        let count16 = count as u16;
        if far - near > 0.01 {
            self.z -= screen.zoom_multiplier * motion.translation()[2] / spacing;
            let n = self.z.floor();
            if n > 0.0 {
                let slot = usize::from(self.layer_index.wrapping_sub(1) % count16);
                self.offsets[slot] = [self.random.real(), self.random.real()];
            }
            if n < 0.0 {
                let slot = usize::from(self.layer_index % count16);
                self.offsets[slot] = [self.random.real(), self.random.real()];
            }
            self.layer_index = self.layer_index.wrapping_sub(n as i32 as u16) % count16;
            self.z -= n;
            if !(0.0..1.0).contains(&self.z) {
                return None;
            }
        }
        // Animation per slot (A.1.7).
        let mut fraction = [0.0f32; 4];
        let mut slot_bitmap = [0usize; 4];
        for (j, phase) in SLOT_PHASE.iter().enumerate() {
            if screen.animation_period > 0.0 {
                let x = (map_bitmaps as f32 * phase) + time / screen.animation_period;
                fraction[j] = (x - x.floor()).clamp(0.0, 1.0);
                slot_bitmap[j] = (x.floor() as i64).rem_euclid(map_bitmaps.max(1) as i64) as usize;
            } else {
                slot_bitmap[j] = j % map_bitmaps.max(1);
            }
        }
        let mut frame = FogScreenFrame {
            xform_x: [[0.0; 4]; 4],
            xform_y: [[0.0; 4]; 4],
            weights: [[0.0; 3]; 4],
            bitmaps: [0; 4],
            layers: count,
            color: screen.color.unwrap_or(planar_color),
            gradient: [near, far, if screen.density.1 != 0.0 { screen.density.0 / screen.density.1 } else { 0.0 }],
            texture_falloff: !screen.no_texture_based_falloff,
        };
        for i in 0..count {
            let slot = (i + usize::from(self.layer_index)) % count;
            let f = fraction[slot];
            let dist = (i as f32 + self.z) * spacing + near;
            let t = if far != near { (dist - near) / (far - near) } else { 0.0 };
            let d = (1.0 - (2.0 * t - 1.0).abs().powi(3)).powi(2) * density * screen.density.1;
            frame.weights[i] = if screen.animation_period == 0.0 { [0.0, d, 0.0] } else { [(1.0 - f) * (1.0 - f) * d, 2.0 * f * (1.0 - f) * d, f * f * d] };
            let p = motion.point([0.0, 0.0, -dist]);
            self.offsets[slot][0] -= (p[1] * sn + p[0] * cs) * k * screen.strafing_multiplier;
            self.offsets[slot][1] -= (p[1] * cs - p[0] * sn) * k * screen.strafing_multiplier;
            let s = screen.map_scale * dist / far;
            frame.xform_x[i] = [s * cs / 2.0, s * sn / 2.0 * aspect, 0.0, self.offsets[slot][0]];
            frame.xform_y[i] = [-s * sn / 2.0, s * cs / 2.0 * aspect, 0.0, self.offsets[slot][1]];
            frame.bitmaps[i] = slot_bitmap[slot];
        }
        Some(frame)
    }
}

/// The screen's stages: one quad drawn over the whole target, sampling the
/// four layers, the density map and the depth.
pub const FOG_SCREEN_WGSL: &str = r#"
struct Draw {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    params: vec4<f32>,
    // The view's clip (before the y turn) to the world, homogeneous.
    inverse: mat4x4<f32>,
    forward: vec4<f32>,
    // near, 1 / (far - near), near density / far density, 1 = texture falloff.
    gradient: vec4<f32>,
    xform_x: array<vec4<f32>, 4>,
    xform_y: array<vec4<f32>, 4>,
    weights: array<vec4<f32>, 4>,
    color: vec4<f32>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var t0: texture_2d<f32>;
@group(1) @binding(1) var s0: sampler;
@group(1) @binding(2) var t1: texture_2d<f32>;
@group(1) @binding(3) var s1: sampler;
@group(1) @binding(4) var t2: texture_2d<f32>;
@group(1) @binding(5) var s2: sampler;
@group(1) @binding(6) var t3: texture_2d<f32>;
@group(1) @binding(7) var s3: sampler;
@group(1) @binding(8) var density_map: texture_2d<f32>;
@group(1) @binding(9) var density_sampler: sampler;
@group(1) @binding(10) var scene_depth: texture_2d<f32>;

struct VsIn {
    @location(0) corner: vec2<f32>,
};

@vertex
fn vs_fog_screen(v: VsIn) -> @builtin(position) vec4<f32> {
    return vec4<f32>(v.corner * 2.0 - vec2<f32>(1.0), 0.0, 1.0);
}

@fragment
fn fs_fog_screen(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let size = max(draw.params.yz, vec2<f32>(1.0));
    // The view's clip xy (y up on the picture; the stages turn y).
    let ndc = vec2<f32>(frag.x / size.x * 2.0 - 1.0, frag.y / size.y * 2.0 - 1.0);
    // convolution.vsh: the quad's texcoord is its position.
    let tc = vec4<f32>(ndc, 0.0, 1.0);
    let c0 = textureSample(t0, s0, vec2<f32>(dot(tc, draw.xform_x[0]), dot(tc, draw.xform_y[0]))).rgb;
    let c1 = textureSample(t1, s1, vec2<f32>(dot(tc, draw.xform_x[1]), dot(tc, draw.xform_y[1]))).rgb;
    let c2 = textureSample(t2, s2, vec2<f32>(dot(tc, draw.xform_x[2]), dot(tc, draw.xform_y[2]))).rgb;
    let c3 = textureSample(t3, s3, vec2<f32>(dot(tc, draw.xform_x[3]), dot(tc, draw.xform_y[3]))).rgb;
    // psh/fog_screen.psh.
    let a = dot(c0, draw.weights[0].xyz);
    let b = dot(c1, draw.weights[1].xyz);
    let c = dot(c2, draw.weights[2].xyz);
    let d = dot(c3, draw.weights[3].xyz);
    var r = (1.0 - c) * d + c;
    r = (1.0 - b) * r + b;
    let fog = a * draw.color.rgb + (1.0 - a) * r * draw.color.rgb;
    // The ramp psh/fog.psh leaves in destination alpha, from the depth.
    var g = 1.0;
    let z = textureLoad(scene_depth, vec2<i32>(frag.xy), 0).r;
    if (z > 0.0) {
        var nz = z;
        if (draw.params.x > 0.5) {
            nz = z * 2.0 - 1.0;
        }
        let h = draw.inverse * vec4<f32>(ndc.x, ndc.y, nz, 1.0);
        let p = h.xyz / h.w;
        let depth = dot(draw.forward.xyz, p - draw.eye.xyz);
        let t = clamp((depth - draw.gradient.x) * draw.gradient.y, 0.0, 1.0);
        if (draw.gradient.w > 0.5) {
            let s = textureSampleLevel(density_map, density_sampler, vec2<f32>(t, 0.5), 0.0).b;
            g = mix(draw.gradient.z, 1.0, s);
        } else {
            g = t;
        }
    }
    return vec4<f32>(fog * g, 1.0);
}
"#;

fn fog_screen_stage_source(entry: &str) -> ShaderStage {
    ShaderStage { label: "ce fog screen", source: StageSource::Wgsl(Arc::from(FOG_SCREEN_WGSL)), entry: entry.to_owned() }
}

/// The screen's pass state: no cull, depth always (attached read-only),
/// colour added (`ONE, ONE`), alpha kept.
pub fn fog_screen_pass_state() -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    let keep = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: add, alpha: keep })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
        ..PassState::default()
    }
}

/// The fog screen material: the pass, the maps of every fog tag with a
/// screen, the density map, and the window's state.
pub struct CeFogScreen {
    pass: PassRef,
    vertex: ShaderStage,
    fragment: ShaderStage,
    view: Arc<CeLevelView>,
    /// Per `Halo1LevelAssembly::fogs` index: its `map`'s bitmaps.
    maps: Vec<Vec<Arc<Image>>>,
    density: Option<Arc<Image>>,
    state: Mutex<FogScreenState>,
    last: Mutex<Option<FogScreenFrame>>,
}

/// The frame of `view` from the level view's camera cluster, when the
/// screen draws (pass 22's enable test).
pub fn fog_screen_for(view_state: &CeLevelView, maps: &[Vec<Arc<Image>>], view: &View) -> Option<(FogScreen, f32, usize, [f32; 3])> {
    let (screen, external) = view_state.assembly.fog_screen(view_state.cluster())?;
    let index = view_state.assembly.fogs.iter().position(|fog| std::ptr::eq(&fog.screen, screen))?;
    let bitmaps = maps.get(index).map_or(0, Vec::len);
    if !screen_enabled(screen, bitmaps) {
        return None;
    }
    let fog = view_state.fog(view);
    let density = eye_density(screen, external, &fog)?;
    Some((screen.clone(), density, index, fog.planar.color))
}

impl CeFogScreen {
    /// The material for `view`'s level: every fog tag's screen `map` decoded
    /// (all its bitmaps), and the globals' planar fog density map.
    pub fn new(reader: &TagReader, view: Arc<CeLevelView>, notes: &mut Vec<String>) -> Self {
        let maps = view
            .assembly
            .fogs
            .iter()
            .map(|fog| {
                let Some(map) = fog.screen.map.as_ref().filter(|_| fog.screen.layer_count > 0) else { return Vec::new() };
                let mut images = Vec::new();
                while images.len() < 64 {
                    match decode_image(reader, &map.path, SamplerKind::Texture2D, images.len()) {
                        Some(image) => images.push(Arc::new(image)),
                        None => break,
                    }
                }
                if images.is_empty() {
                    notes.push(format!("fog screen: {} did not decode", map.path));
                }
                images
            })
            .collect();
        let density = match super::structure::read_fog_maps(reader) {
            Ok([_, planar]) => Some(planar),
            Err(why) => {
                notes.push(format!("fog screen: {why}"));
                None
            }
        };
        let vertex = fog_screen_stage_source("vs_fog_screen");
        let fragment = fog_screen_stage_source("fs_fog_screen");
        let pass = PassRef { vertex: vertex.id(), fragment: Some(fragment.id()), layout: screen_quad_layout().id(), interface: None, state: fog_screen_pass_state() };
        Self { pass, vertex, fragment, view, maps, density, state: Mutex::new(FogScreenState::new(FOG_SCREEN_SEED)), last: Mutex::new(None) }
    }

    /// Whether `view` draws the screen (the frame inserts the stage only
    /// then).
    pub fn active(&self, view: &View) -> bool {
        fog_screen_for(&self.view, &self.maps, view).is_some()
    }

    /// Steps the window's state for `view` at `time` and keeps the frame.
    fn step(&self, view: &View, time: f32) -> Option<FogScreenFrame> {
        let (screen, density, index, planar_color) = fog_screen_for(&self.view, &self.maps, view)?;
        let bitmaps = self.maps.get(index).map_or(0, Vec::len);
        let frame = self.state.lock().unwrap_or_else(PoisonError::into_inner).step(&screen, view, time, density, bitmaps, planar_color);
        self.last.lock().unwrap_or_else(PoisonError::into_inner).clone_from(&frame);
        frame
    }

    fn map_index(&self) -> Option<usize> {
        let (screen, _) = self.view.assembly.fog_screen(self.view.cluster())?;
        self.view.assembly.fogs.iter().position(|fog| std::ptr::eq(&fog.screen, screen))
    }
}

fn put_floats(bytes: &mut Vec<u8>, values: &[f32]) {
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

/// The block after the header: the inverse, forward, gradient, the four
/// transforms, the weights and the colour.
pub fn fog_screen_block(view: &View, frame: &FogScreenFrame) -> Vec<u8> {
    let inverse: Mat4 = invert(&view.view_projection()).unwrap_or(crate::app::model_preview::next::camera::projection::MAT4_IDENTITY);
    let mut bytes = Vec::with_capacity(304);
    for column in inverse {
        put_floats(&mut bytes, &column);
    }
    let [fx, fy, fz] = view.forward;
    put_floats(&mut bytes, &[fx, fy, fz, 0.0]);
    let [near, far, ratio] = frame.gradient;
    let inv = if far != near { 1.0 / (far - near) } else { 0.0 };
    put_floats(&mut bytes, &[near, inv, ratio, if frame.texture_falloff { 1.0 } else { 0.0 }]);
    for row in &frame.xform_x {
        put_floats(&mut bytes, row);
    }
    for row in &frame.xform_y {
        put_floats(&mut bytes, row);
    }
    for (i, w) in frame.weights.iter().enumerate() {
        let w = if i < frame.layers { *w } else { [0.0; 3] };
        put_floats(&mut bytes, &[w[0], w[1], w[2], 0.0]);
    }
    let [r, g, b] = frame.color;
    put_floats(&mut bytes, &[r, g, b, 1.0]);
    bytes
}

impl MaterialPasses for CeFogScreen {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == FOG_SCREEN).then(|| self.pass.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The four layers' bitmaps (stepping the state: called before the
    /// block), the density map, the depth.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if entry != FOG_SCREEN {
            return Vec::new();
        }
        let frame = self.step(draw.view, draw.scene.constants.view.time);
        let images = self.map_index().and_then(|index| self.maps.get(index));
        let wrap = SamplerState { address: [wgpu::AddressMode::Repeat; 3], filter: Filter::Trilinear, anisotropy: 1, border: None, lod: [None; 2] };
        let mut textures: Vec<MaterialTexture> = (0..4)
            .map(|i| {
                let image = frame.as_ref().filter(|f| i < f.layers).and_then(|f| images.and_then(|maps| maps.get(f.bitmaps[i])));
                match image {
                    Some(image) => MaterialTexture { sampler: wrap, ..image_texture(image) },
                    None => solid(crate::core::shader_interface::TextureKind::D2, Some([0, 0, 0, 255])),
                }
            })
            .collect();
        textures.push(match &self.density {
            Some(image) => MaterialTexture { sampler: clamp_bilinear(), ..image_texture(image) },
            None => solid(crate::core::shader_interface::TextureKind::D2, None),
        });
        textures.push(MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp()));
        textures
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != FOG_SCREEN {
            return Vec::new();
        }
        let last = self.last.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let frame = last.unwrap_or(FogScreenFrame {
            xform_x: [[0.0; 4]; 4],
            xform_y: [[0.0; 4]; 4],
            weights: [[0.0; 3]; 4],
            bitmaps: [0; 4],
            layers: 0,
            color: [0.0; 3],
            gradient: [0.0, 1.0, 0.0],
            texture_falloff: false,
        });
        fog_screen_block(draw.view, &frame)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The fog screen as placed: its material and its one quad instance.
pub struct PlacedFogScreen {
    pub material: Arc<CeFogScreen>,
    pub instance: u32,
}

/// Adds the screen's quad and material to `scene`.
pub fn ce_place_fog_screen(reader: &TagReader, view: Arc<CeLevelView>, scene: &mut Scene, notes: &mut Vec<String>) -> PlacedFogScreen {
    let material = Arc::new(CeFogScreen::new(reader, view, notes));
    let id = MaterialId(scene.materials.len() as u32);
    scene.materials.push(MaterialEntry { passes: material.clone() });
    let mesh = MeshId(scene.meshes.len() as u32);
    let mut desc = screen_quad_mesh(id);
    desc.parts[0].kind = crate::app::model_preview::next::scene::PartKind::Transparent;
    scene.meshes.push(MeshEntry { desc });
    let instance = scene.instances.len() as u32;
    scene.instances.push(Instance {
        mesh,
        transform: IDENTITY_TRANSFORM,
        lighting: InstanceLighting::None,
        cubemap: None,
        fade: FadeRange::default(),
        cluster: None,
        tags: FOG_SCREEN_TAGS,
        pick: PickId::new(FOG_SCREEN_PICK_KIND, 0),
    });
    PlacedFogScreen { material, instance }
}

/// The fog screen stage of `view` (pass 22, after the sorted transparents
/// and before the lens flares): the quad over the scene target, the depth
/// read-only.
pub fn ce_fog_screen_stage(view: View, instance: u32) -> StageDesc {
    StageDesc {
        name: "fog screen",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: FOG_SCREEN_TAGS, pass: PassFilter::All },
        entry: FOG_SCREEN,
        depth_read_only: true,
        view: Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: vec![(instance, 1.0)], objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::camera::projection::{DepthConvention, look_along, reversed_infinite_projection};
    use blam_sim::render::render_fog_halo1::PlanarFogState;

    fn screen() -> FogScreen {
        FogScreen {
            no_environment_multipass: false,
            no_model_multipass: false,
            no_texture_based_falloff: false,
            layer_count: 4,
            distance: (1.0, 6.0),
            density: (0.08, 0.15),
            start_distance_from_fog_plane: 2.5,
            color: Some([0.7, 0.86, 0.85]),
            rotation_multiplier: 1.0,
            strafing_multiplier: 1.0,
            zoom_multiplier: 1.0,
            map_scale: 3.0,
            map: None,
            animation_period: 0.8,
            wind_velocity: (0.0, 0.0),
            wind_period: (1.0, 1.0),
            wind_acceleration_weight: 0.0,
            wind_perpendicular_weight: 0.0,
        }
    }

    fn fog_at(eye: [f32; 3], plane: [f32; 4], depth: f32) -> Halo1ViewFog {
        Halo1ViewFog {
            eye,
            forward: [1.0, 0.0, 0.0],
            z_far: 1024.0,
            atmospheric_color: [0.0; 3],
            atmospheric_density: 0.0,
            atmospheric_start: 0.0,
            atmospheric_end: 1.0,
            planar: PlanarFogState { mode: 1, plane, color: [1.0; 3], maximum_density: 1.0, opaque_distance: 1.0, opaque_depth: depth },
            atmosphere_dominant: false,
        }
    }

    fn view(eye: [f32; 3], forward: [f32; 3]) -> View {
        View {
            position: eye,
            view: look_along(eye, forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.2, 640.0 / 480.0, 0.05),
            size: [640, 480],
            forward,
            depth: DepthConvention::Direct,
        }
    }

    /// The eye density is 0 at `start` above the plane and 1 at `depth`
    /// below it; above `start` the screen is off (the control: a camera
    /// that would draw were the sign of the height ignored).
    #[test]
    fn the_eye_density_runs_from_start_to_the_opaque_depth() {
        let s = screen();
        let plane = [0.0, 0.0, 1.0, 10.0];
        let at = |z: f32| eye_density(&s, None, &fog_at([0.0, 0.0, z], plane, 4.0));
        assert_eq!(at(13.0), None, "above start: off");
        assert_eq!(at(12.5), None, "at start: 0, off");
        let half = at(10.0 + (2.5 - 6.5 / 2.0)).expect("between");
        assert!((half - 0.5).abs() < 1e-5, "{half}");
        assert_eq!(at(5.0), Some(1.0), "below the depth: clamped to 1");
        assert_eq!(eye_density(&s, Some(0.0), &fog_at([0.0; 3], plane, 4.0)), None, "sky case at intensity 0");
        assert_eq!(eye_density(&s, Some(0.6), &fog_at([0.0, 0.0, 99.0], plane, 4.0)), Some(0.6), "the sky case ignores the plane");
    }

    /// The game's generator: the first numbers from seed 0.
    #[test]
    fn the_local_random_steps_as_the_game_does() {
        let mut r = LocalRandom(0);
        assert_eq!(r.step(), 1_013_904_223);
        let mut r = LocalRandom(0);
        let x = r.real();
        assert!((x - (1_013_904_223u32 >> 16) as f32 / 65535.0).abs() < 1e-7);
    }

    /// Layers fade in at the far distance and out at the near one, peak
    /// between; with no motion the depth fraction stays and the weights sum
    /// to the layer's density; the weights past the layer count are zero.
    #[test]
    fn layer_densities_peak_between_near_and_far() {
        let s = screen();
        let mut state = FogScreenState::new(7);
        let v = view([0.0; 3], [1.0, 0.0, 0.0]);
        let frame = state.step(&s, &v, 0.0, 1.0, 5, [1.0; 3]).expect("a frame");
        assert_eq!(frame.layers, 4);
        // z = 0: layer i at dist = 1 + 1.25 i, t = i / 4.
        let sums: Vec<f32> = frame.weights.iter().map(|w| w[0] + w[1] + w[2]).collect();
        let expect = |t: f32| (1.0 - (2.0 * t - 1.0).abs().powi(3)).powi(2) * 0.15;
        for (i, sum) in sums.iter().enumerate() {
            assert!((sum - expect(i as f32 / 4.0)).abs() < 1e-5, "layer {i}: {sum}");
        }
        assert!(sums[0].abs() < 1e-6, "the nearest layer (t = 0) has faded out");
        assert!(sums[2] > sums[1] && sums[2] > sums[3], "{sums:?}");
        let one = FogScreen { layer_count: 1, ..s };
        let mut state = FogScreenState::new(7);
        let frame = state.step(&one, &v, 0.0, 1.0, 5, [1.0; 3]).expect("a frame");
        assert_eq!(frame.weights[1..], [[0.0; 3]; 3]);
    }

    /// Walking forward one layer spacing recycles a slot: the layer index
    /// moves and z stays in [0, 1); turning the camera accumulates the
    /// rotation by the yaw (the control: standing still changes neither).
    #[test]
    fn walking_recycles_layers_and_turning_rotates_them() {
        let s = screen();
        let mut state = FogScreenState::new(3);
        let v0 = view([0.0; 3], [1.0, 0.0, 0.0]);
        state.step(&s, &v0, 0.0, 1.0, 5, [1.0; 3]).expect("first");
        let still = state.clone();
        state.step(&s, &v0, 1.0 / 30.0, 1.0, 5, [1.0; 3]).expect("still");
        assert_eq!((state.layer_index, state.z, state.rotation), (still.layer_index, still.z, still.rotation), "no motion, no change");
        // Forward by 1.25 (one spacing) plus a little.
        let v1 = view([1.3, 0.0, 0.0], [1.0, 0.0, 0.0]);
        state.step(&s, &v1, 2.0 / 30.0, 1.0, 5, [1.0; 3]).expect("walked");
        assert_ne!(state.layer_index, still.layer_index, "a layer was recycled");
        assert!((0.0..1.0).contains(&state.z), "{}", state.z);
        // A yaw scrolls the slots (the strafe term, `p` = the spot ahead of
        // last frame's eye now off to the side) and leaves the rotation,
        // which follows the view x axis's turn into y: a roll.
        let before = state.clone();
        let turned = [0.3f32.cos(), 0.3f32.sin(), 0.0];
        state.step(&s, &view([1.3, 0.0, 0.0], turned), 3.0 / 30.0, 1.0, 5, [1.0; 3]).expect("turned");
        assert!((state.rotation - before.rotation).abs() < 1e-4, "a yaw is no roll: {} → {}", before.rotation, state.rotation);
        assert_ne!(state.offsets, before.offsets, "a yaw scrolls the layers");
        let before = state.rotation;
        let (s_a, c_a) = 0.3f32.sin_cos();
        let rolled = View { view: look_along([1.3, 0.0, 0.0], turned, [-s_a * turned[1], s_a * turned[0], c_a]), ..view([1.3, 0.0, 0.0], turned) };
        state.step(&s, &rolled, 4.0 / 30.0, 1.0, 5, [1.0; 3]).expect("rolled");
        assert!(((state.rotation - before).abs() - 0.3).abs() < 2e-3, "a roll turns the layers: {before} → {}", state.rotation);
    }

    /// The block is the size the WGSL struct reads after the header (304
    /// bytes), the weights past the layer count zero.
    #[test]
    fn the_block_matches_the_stage() {
        let s = FogScreen { layer_count: 2, ..screen() };
        let mut state = FogScreenState::new(1);
        let v = view([0.0; 3], [0.0, 1.0, 0.0]);
        let frame = state.step(&s, &v, 0.5, 1.0, 5, [1.0; 3]).expect("a frame");
        let block = fog_screen_block(&v, &frame);
        assert_eq!(block.len(), 304);
        let float = |at: usize| f32::from_le_bytes([block[at], block[at + 1], block[at + 2], block[at + 3]]);
        // weights[2] and [3] start at 64 + 16 + 16 + 64 + 64 + 32.
        for at in (256..288).step_by(4) {
            assert_eq!(float(at), 0.0);
        }
        assert!(float(224) + float(228) + float(232) > 0.0 || float(240) + float(244) + float(248) > 0.0, "the two layers carry weight");
        naga::front::wgsl::parse_str(FOG_SCREEN_WGSL).expect("the fog screen's WGSL parses");
    }
}
