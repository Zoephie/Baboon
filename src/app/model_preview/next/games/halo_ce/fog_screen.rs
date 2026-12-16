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

use blam_sim::render::render_fog_halo1::{FogScreen, fog_screen_active, fog_screen_eye_density};
use blam_sim::render::render_fog_screen_halo1::{FOG_SCREEN_SEED, FogScreenFrame, FogScreenState};

use super::level_view::CeLevelView;
use super::materials::{clamp_bilinear, image_texture, solid};
use blam_sim::bitmaps::bitmap_images::Image;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::decode_image;
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::Mat4;
use crate::app::model_preview::next::games::reach::screen_fog::{invert, screen_quad_layout, screen_quad_mesh};
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CompareKey, CullKey};
use crate::app::model_preview::next::gpu::{Filter, PassState, SamplerState, ShaderId};
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::{
    DrawContext, DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshEntry, MeshId, PassRef, PickId,
    Scene, VertexKind,
};
use crate::app::model_preview::next::stages::desc::{PassFilter, Select, StageKind, StageView, TargetRef, TargetSet};
use crate::app::model_preview::next::stages::StageDesc;
use crate::app::model_preview::next::scene::VisibleSet;
use blam_tags::bitmap::SamplerKind;

/// The fog screen stage's entry.
pub const FOG_SCREEN: EntryName = EntryName("ce fog screen");
/// The quad's tags: drawn only by the fog screen stage, which names its one
/// instance.
pub const FOG_SCREEN_TAGS: DrawableTags = DrawableTags::SCREEN;
/// The pick kind of the quad.
pub const FOG_SCREEN_PICK_KIND: u8 = 10;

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
    let fog = view_state.fog(view);
    let density = fog_screen_eye_density(&fog, screen, external);
    // the game's enable test, and a map that decoded
    if bitmaps == 0 || !fog_screen_active(screen, density) {
        return None;
    }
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
        let density = match blam_sim::render::render_fog_halo1::read_fog_maps(reader) {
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
    let inverse: Mat4 = invert(&view.view_projection()).unwrap_or(blam_sim::render::render_view::MAT4_IDENTITY);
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
                    None => solid(blam_shade::interface::TextureKind::D2, Some([0, 0, 0, 255])),
                }
            })
            .collect();
        textures.push(match &self.density {
            Some(image) => MaterialTexture { sampler: clamp_bilinear(), ..image_texture(image) },
            None => solid(blam_shade::interface::TextureKind::D2, None),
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
    use blam_sim::render::render_view::{DepthConvention, look_along, reversed_infinite_projection};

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
