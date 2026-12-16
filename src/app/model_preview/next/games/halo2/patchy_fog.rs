//! Halo 2's patchy fog on the wgpu renderer (W9): `rasterizer_patchy_fog_draw`
//! (M `0x934AD0`) as two full-screen passes through the kit's own compiled
//! fog shaders (H2-X's translator, roles `FogPatchyLayers*` and
//! `FogPatchyComposite*`), fed by the engine's animation
//! (`blam_sim::render::render_patchy_fog_halo2`).
//!
//! 1. **Layers** (`rasterizer_patchy_fog_layers_setup` M `0x9361F0`): shader
//!    6, or 7 under `separate layer depths`, into target 19
//!    ([`PATCHY_LAYERS_TARGET`], half the back buffer). The quad covers
//!    clip x ∈ [−1, 0], y ∈ [0, 1] (texcoord callback M `0x9360D0`, index 0:
//!    `(c.x − 1, 1 − c.y)`): the top-left quarter, here the stage's
//!    viewport. Stage `i` binds noise map image `layers[i].frame` (wrap,
//!    linear, no mips), its coordinate the layer's two rows
//!    ([`PatchyFogLayers::texcoord`]); `layers[4]` = each layer's constant.
//!    No blend, colour write RGBA, no depth.
//! 2. **Composite** (`rasterizer_patchy_fog_composite_setup` M `0x9350B0`):
//!    shader 1, or 3 under `separate layer depths`, over the picture with the
//!    fog's premultiplied blend (`BLENDFACTOR` / `INVSRCALPHA`, factor
//!    `0x00FFFFFF`); `t0` = `target_z` (point, clamp), `t2` = target 19
//!    (linear, clamp); `layer_depths` = clamp01 of each layer's depth
//!    fraction, `patchy_color` = (colour, 1), `min_density`/`max_density` =
//!    clamp01 of the density bounds; coordinates (callback M `0x934FA0`):
//!    TEXCOORD0 the screen UV, TEXCOORD1 `(z_far/(far−near), 0,
//!    −near/(far−near))` (range floored at 1e-4), TEXCOORD2 the half-texel
//!    UV × 0.5 (the quarter the layers drew).
//!
//! The animation runs once per (time, camera): whichever pass draws first
//! in a frame updates the shared state ([`H2PatchyShared::layers`]), the
//! other reads the same layers. `render_scene` draws the passes at step 17
//! when the tag sorts behind transparents, else at step 24
//! (`halo2_compose` places the stages).
//!
//! Divergence: the noise map's stored mips are bound and the sampler is
//! bilinear, where the game samples level 0 alone (mip filter none).

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::render::render_patchy_fog_halo2::{Frame, PatchyFogDefinition, PatchyFogLayers, PatchyFogState, PatchyFogView};
use blam_sim::scenario::scenario_fog_halo2::PatchyFog;

use super::level::bitmap_texture;
use super::level_frame::{Z_TARGET, fog_blend};
use super::screen::{H2ScreenStage, LINEAR_CLAMP, ScreenCoord, ScreenVertex, screen_layout, screen_stage, screen_state};
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;
use blam_shade::dxbc::{Library, Role};
use crate::core::source::TagSource;

/// Target 19 (`target_active_camo`, the patchy layers) in the level frame's
/// target list: after the water reflection's 8.
pub const PATCHY_LAYERS_INDEX: usize = 9;
pub const PATCHY_LAYERS_TARGET: TargetRef = TargetRef::Frame(PATCHY_LAYERS_INDEX as u32);

/// The four stages' entries: the layers and the composite, each in its
/// union and separate form.
pub const LAYERS_UNION: EntryName = EntryName("h2 patchy fog layers");
pub const LAYERS_SEPARATE: EntryName = EntryName("h2 patchy fog layers separate");
pub const COMPOSITE_UNION: EntryName = EntryName("h2 patchy fog");
pub const COMPOSITE_SEPARATE: EntryName = EntryName("h2 patchy fog separate");

/// Each pass's role and entry (`rasterizer_fog_set_pixel_shader(n)`: 6/7
/// layers, 1/3 composite; 2, 4 and 5 are never selected, both
/// `render_scene` calls pass (1, 1)).
pub const PATCHY_PASSES: [(Role, EntryName); 4] = [
    (Role::FogPatchyLayersUnion, LAYERS_UNION),
    (Role::FogPatchyLayersSeparate, LAYERS_SEPARATE),
    (Role::FogPatchyComposite, COMPOSITE_UNION),
    (Role::FogPatchyCompositeLayerDepths, COMPOSITE_SEPARATE),
];

/// The two entries a view draws with, by the tag's `separate layer depths`.
pub fn patchy_entries(separate: bool) -> (EntryName, EntryName) {
    if separate { (LAYERS_SEPARATE, COMPOSITE_SEPARATE) } else { (LAYERS_UNION, COMPOSITE_UNION) }
}

/// Target 19's size for a `scene`-sized frame (half the back buffer), and
/// the layer pass's viewport in it (its top-left quarter).
pub fn layers_size(scene: [u32; 2]) -> ([u32; 2], [u32; 4]) {
    let size = [(scene[0] / 2).max(1), (scene[1] / 2).max(1)];
    (size, [0, 0, (size[0] / 2).max(1), (size[1] / 2).max(1)])
}

/// The noise maps' sampler (`rasterizer_patchy_fog_layers_setup`: address
/// wrap, linear).
pub const NOISE_SAMPLER: SamplerState = SamplerState { address: [wgpu::AddressMode::Repeat; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };

/// What one view draws: the tag and `render_fog`'s patchy values.
#[derive(Debug, Clone)]
pub struct H2PatchyView {
    pub definition: Arc<PatchyFogDefinition>,
    pub fog: PatchyFog,
    pub z_far: f32,
}

#[derive(Default)]
struct PatchyInner {
    view: Option<H2PatchyView>,
    state: PatchyFogState,
    /// The (time, eye, forward) bits the layers were last updated for.
    key: Option<[u32; 7]>,
    layers: PatchyFogLayers,
}

/// The view's patchy fog and the window's animation, shared by the passes.
#[derive(Default)]
pub struct H2PatchyShared {
    inner: Mutex<PatchyInner>,
}

/// The camera the game's update takes for `view`: the view's
/// `world_to_view` (`render_projection` +0, Sapien `0x1CFB8C0`), whose
/// view space is x right, y up, z back, the same as the view matrix here
/// (`look_along`'s rows right, up, −forward): its columns as the frame's
/// three axes, its translation the position. The update's `R` is then the
/// frame's turn in view space (its angle the camera's roll). This was the
/// camera-to-world frame (forward, left, up, the eye), which made `R` the
/// turn in world space: a yaw turned the noise (colossus' window haze
/// turning as the camera turned) and the zoom and strafe read world axes.
pub fn camera_frame(view: &View) -> Frame {
    let m = &view.view;
    Frame { forward: [m[0][0], m[0][1], m[0][2]], left: [m[1][0], m[1][1], m[1][2]], up: [m[2][0], m[2][1], m[2][2]], position: [m[3][0], m[3][1], m[3][2]] }
}

/// The render camera's `z_near` the update reads (`render_camera` +0x40,
/// Sapien `0x1CFB818`): the player view's is `rasterizer_near_clip_distance`
/// (Sapien `0xF8DB3C`, 0.06; the camera build at `0x802E84` takes it). The
/// strafe scales by it over the frustum's tangent (`projection_bounds`,
/// unit distance), so a near of 1 made every turn and move drag the noise
/// 1/0.06 ≈ 17 times the game's (06b_floodzone's haze racing as the view
/// pitched).
pub const H2_PLAYER_Z_NEAR: f32 = 0.06;

/// The update's inputs for `view` at `time` with `render_fog`'s distance
/// bounds: the frustum's right edge over the near distance is `1/P₀₀`, its
/// height over its width `P₀₀/P₁₁`.
pub fn patchy_view(view: &View, time: f32, fog: &PatchyFog) -> PatchyFogView {
    let (p00, p11) = (view.projection[0][0], view.projection[1][1]);
    PatchyFogView {
        camera: camera_frame(view),
        forward_z: view.forward[2],
        time,
        z_near: H2_PLAYER_Z_NEAR,
        frustum_right: if p00 != 0.0 { 1.0 / p00 } else { 1.0 },
        aspect: if p11 != 0.0 { p00 / p11 } else { 1.0 },
        near: fog.distance.0,
        far: fog.distance.1,
    }
}

impl H2PatchyShared {
    /// This frame's tag and values (`None`: nothing draws).
    pub fn set_view(&self, view: Option<H2PatchyView>) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.view = view;
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn view(&self) -> Option<H2PatchyView> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).view.clone()
    }

    /// The layers for `view` at `time`, updating the animation the first
    /// time this (time, camera) asks.
    pub fn layers(&self, view: &View, time: f32) -> Option<(H2PatchyView, PatchyFogLayers)> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let current = inner.view.clone()?;
        let p = view.position;
        let f = view.forward;
        let key = [time.to_bits(), p[0].to_bits(), p[1].to_bits(), p[2].to_bits(), f[0].to_bits(), f[1].to_bits(), f[2].to_bits()];
        if inner.key != Some(key) {
            let input = patchy_view(view, time, &current.fog);
            inner.layers = inner.state.update(&current.definition, &input);
            inner.key = Some(key);
        }
        Some((current, inner.layers))
    }
}

/// Which pass a material is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PatchyPass {
    Layers,
    Composite,
}

/// One patchy fog pass (module doc): the kit's shader with the engine's
/// values per draw.
pub struct H2PatchyMaterial {
    entry: EntryName,
    pass: PatchyPass,
    stage: H2ScreenStage,
    pass_ref: PassRef,
    shared: Arc<H2PatchyShared>,
    source: TagSource,
}

impl H2PatchyMaterial {
    /// `role`'s pass from `library`, drawn for `entry`.
    pub fn new(library: &Library, role: Role, entry: EntryName, shared: Arc<H2PatchyShared>, source: TagSource) -> Result<Self, String> {
        let stage = screen_stage(library, role)?;
        let pass = match role {
            Role::FogPatchyLayersUnion | Role::FogPatchyLayersSeparate => PatchyPass::Layers,
            Role::FogPatchyComposite | Role::FogPatchyCompositeLayerDepths => PatchyPass::Composite,
            other => return Err(format!("{}: not a patchy fog pass", other.name())),
        };
        let state = match pass {
            PatchyPass::Layers => screen_state(BlendKey::NONE, wgpu::CompareFunction::Always),
            PatchyPass::Composite => screen_state(fog_blend().0, wgpu::CompareFunction::Always),
        };
        let pass_ref = PassRef { vertex: stage.vertex.id(), fragment: Some(stage.fragment.id()), layout: screen_layout().id(), interface: Some(stage.interface.clone()), state };
        Ok(Self { entry, pass, stage, pass_ref, shared, source })
    }

    /// The block for one draw: `cb0` then the vertex side.
    pub fn block(&self, view: &View, time: f32) -> Option<Vec<u8>> {
        let (current, layers) = self.shared.layers(view, time)?;
        let rows = self.stage.rows as usize * 16;
        let mut vertex = ScreenVertex::default();
        let constants: Vec<(&str, Vec<f32>)> = match self.pass {
            PatchyPass::Layers => {
                for (i, coord) in vertex.coords.iter_mut().take(4).enumerate() {
                    let (a, b, k) = layers.texcoord(i);
                    *coord = ScreenCoord { a: [a[0], a[1], 0.0], b: [b[0], b[1], 0.0], k: [k[0], k[1], 0.0] };
                }
                vec![("layers", layers.layers.iter().flat_map(|l| l.constant).collect())]
            }
            PatchyPass::Composite => {
                vertex = composite_vertex(&current.fog, current.z_far, view.size);
                let [r, g, b] = current.fog.color;
                let mut list = vec![
                    ("patchy_color", vec![r, g, b, 1.0]),
                    ("min_density", vec![current.fog.density.0.clamp(0.0, 1.0)]),
                    ("max_density", vec![current.fog.density.1.clamp(0.0, 1.0)]),
                ];
                if self.stage.role == Role::FogPatchyCompositeLayerDepths {
                    list.push(("layer_depths", layers.layer_depths().to_vec()));
                }
                list
            }
        };
        let values: Vec<(&str, &[f32])> = constants.iter().map(|(name, floats)| (*name, floats.as_slice())).collect();
        let mut bytes = match &self.stage.constants {
            Some(cb) => cb.pack(rows, &values).ok()?,
            None => Vec::new(),
        };
        bytes.resize(rows, 0);
        bytes.extend(vertex.bytes());
        Some(bytes)
    }

    /// The textures one draw binds, by place (`texture_slots` order).
    fn textures_for(&self, layers: Option<&(H2PatchyView, PatchyFogLayers)>) -> Vec<MaterialTexture> {
        let point = SamplerState::point_clamp();
        self.stage
            .texture_slots
            .iter()
            .map(|&slot| match self.pass {
                PatchyPass::Composite if slot == 0 => MaterialTexture::frame(Z_TARGET, point),
                PatchyPass::Composite => MaterialTexture::frame(PATCHY_LAYERS_TARGET, LINEAR_CLAMP),
                PatchyPass::Layers => {
                    let noise = layers.and_then(|(view, l)| view.definition.noise_map.as_ref().map(|map| (map.path.clone(), l.layers[slot as usize % 4].frame)));
                    let (path, frame) = noise.unwrap_or_else(|| ("rasterizer\\patchy_fog".to_owned(), 0));
                    bitmap_texture(&self.source, &path, frame, NOISE_SAMPLER)
                }
            })
            .collect()
    }
}

/// The composite's coordinates for a `size`d picture (module doc).
pub fn composite_vertex(fog: &PatchyFog, z_far: f32, size: [u32; 2]) -> ScreenVertex {
    let (near, far) = fog.distance;
    let range = (far - near).max(1e-4);
    let mut vertex = ScreenVertex::default();
    vertex.coords[1] = ScreenCoord::constant([z_far / range, 0.0, -near / range]);
    let half = ScreenCoord::half_texel(size[0], size[1]);
    vertex.coords[2] = ScreenCoord { a: half.a.map(|x| x * 0.5), b: half.b.map(|x| x * 0.5), k: half.k.map(|x| x * 0.5) };
    vertex
}

impl MaterialPasses for H2PatchyMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == self.entry).then(|| self.pass_ref.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == self.entry { self.textures_for(None) } else { Vec::new() }
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if entry != self.entry {
            return Vec::new();
        }
        let layers = self.shared.layers(draw.view, draw.scene.constants.view.time);
        self.textures_for(layers.as_ref())
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        if entry != self.entry {
            return None;
        }
        // Nothing to draw (no view set): a zero block keeps the layout.
        Some(self.block(draw.view, draw.scene.constants.view.time).unwrap_or_else(|| vec![0; self.stage.block_size()]))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.stage.vertex, &self.stage.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        (entry == self.entry && self.pass == PatchyPass::Composite).then(|| fog_blend().1)
    }
}

/// Every patchy pass from `library` sharing `shared`; the roles the kit did
/// not supply, with why.
pub fn patchy_materials(library: &Library, shared: &Arc<H2PatchyShared>, source: &TagSource) -> (Vec<Arc<H2PatchyMaterial>>, Vec<String>) {
    let (mut built, mut missing) = (Vec::new(), Vec::new());
    for (role, entry) in PATCHY_PASSES {
        match H2PatchyMaterial::new(library, role, entry, Arc::clone(shared), source.clone()) {
            Ok(material) => built.push(Arc::new(material)),
            Err(why) => missing.push(why),
        }
    }
    (built, missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::camera::flying_camera::FlyingCamera;

    /// Target 19 is half the picture and the layers draw its top-left
    /// quarter, which the composite's coordinate (half-texel UV × 0.5)
    /// reads back: at the far corner it lands at half the target.
    #[test]
    fn the_layers_draw_the_quarter_the_composite_reads() {
        let (size, viewport) = layers_size([1280, 720]);
        assert_eq!((size, viewport), ([640, 360], [0, 0, 320, 180]));
        let fog = PatchyFog { distance: (10.0, 110.0), ..PatchyFog::default() };
        let vertex = composite_vertex(&fog, 1024.0, [1280, 720]);
        let far = vertex.coords[2].at([1.0, 1.0]);
        assert!((far[0] - (0.5 + 0.25 / 1280.0)).abs() < 1e-6 && (far[1] - (0.5 + 0.25 / 720.0)).abs() < 1e-6, "{far:?}");
        // TEXCOORD1 maps the distance bounds to 0..1 of z_far's depth.
        let depth = vertex.coords[1].at([0.3, 0.6]);
        assert!(((60.0 / 1024.0) * depth[0] + depth[2] - 0.5).abs() < 1e-6, "{depth:?}");
        // The control: an empty range floors at 1e-4.
        let empty = composite_vertex(&PatchyFog { distance: (5.0, 5.0), ..PatchyFog::default() }, 1024.0, [64, 64]);
        assert_eq!(empty.coords[1].k[0], 1024.0 / 1e-4);
    }

    /// The camera is the view's `world_to_view`: the eye goes to the
    /// origin, the view's forward to −z, its right to +x; the update's
    /// noise angle stays put through a yaw (the colossus haze) and the
    /// world forward's z feeds `k`. The must-fail control: the old
    /// camera-to-world frame (forward, left, up, the eye) turned the noise
    /// by the yaw.
    #[test]
    fn the_camera_is_the_views_world_to_view() {
        use blam_sim::render::render_patchy_fog_halo2::PatchyFogDefinition;
        // Level: a yaw about world up is then a turn about the view's y.
        // (Pitched, a yaw does tilt the right axis, by `atan(sin θ · sin p
        // / cos θ)`, in the game as here.)
        let camera = FlyingCamera { pitch: 0.0, ..FlyingCamera::default() };
        let view = camera.view([640, 480]);
        let frame = camera_frame(&view);
        let eye = frame.point(view.position);
        assert!(eye.iter().all(|v| v.abs() < 1e-3), "the eye goes to the origin: {eye:?}");
        let ahead = frame.vector(view.forward);
        assert!((ahead[2] + 1.0).abs() < 1e-5, "forward is −z in view space: {ahead:?}");
        let input = patchy_view(&view, 2.0, &PatchyFog { distance: (1.0, 9.0), ..PatchyFog::default() });
        assert!((input.aspect - 480.0 / 640.0).abs() < 1e-4, "{}", input.aspect);
        assert_eq!(input.forward_z, view.forward[2]);
        let definition = PatchyFogDefinition { rotation_multiplier: 1.0, noise_images: 1, ..PatchyFogDefinition::default() };
        let fog = PatchyFog { distance: (2.0, 40.0), ..PatchyFog::default() };
        let turned = FlyingCamera { yaw: camera.yaw + 0.4, ..camera }.view([640, 480]);
        let angle_after = |old: bool| {
            let mut state = PatchyFogState::default();
            let at = |v: &View| {
                let mut input = patchy_view(v, 0.0, &fog);
                if old {
                    let m = &v.view;
                    let right = [m[0][0], m[1][0], m[2][0]];
                    input.camera = Frame { forward: v.forward, left: right.map(|x| -x), up: [m[0][1], m[1][1], m[2][1]], position: v.position };
                }
                input
            };
            state.update(&definition, &at(&view));
            state.update(&definition, &at(&turned));
            state.angle
        };
        let ours = angle_after(false);
        assert!(ours.abs() < 1e-4, "a yaw leaves the noise's angle: {ours}");
        let old = angle_after(true);
        assert!(old.abs() > 0.1, "control: the old frame turned it with the yaw: {old}");
    }

    /// A pitch sweep drags the noise as the game's strafe does: the layer
    /// offsets move by `R·(0, 0, −d)` × `0.5 · z_near / (far · tan) · (noise
    /// map scale / 2) · 35`, with the game's z_near 0.06. Split into 60 or
    /// 30 steps (a 60 fps view or the game's 30 Hz ticks) the sweep moves
    /// the offsets the same, so the repaint rate is not what races. The
    /// must-fail control is the old z_near 1, 1/0.06 times the drag.
    #[test]
    fn a_pitch_sweep_drags_the_noise_as_the_game() {
        use blam_sim::render::render_patchy_fog_halo2::PatchyFogDefinition;
        let definition = PatchyFogDefinition { noise_map_scale: 2.0, strafing_multiplier: 1.0, noise_images: 1, noise_vertical_scale_forward: 1.0, noise_vertical_scale_up: 1.0, ..PatchyFogDefinition::default() };
        let fog = PatchyFog { distance: (2.0, 42.0), ..PatchyFog::default() };
        let sweep = |steps: usize, z_near: Option<f32>| {
            let mut state = PatchyFogState::default();
            let mut first = None;
            for i in 0..=steps {
                let view = FlyingCamera { pitch: 0.3 * i as f32 / steps as f32, ..FlyingCamera::default() }.view([640, 480]);
                let mut input = patchy_view(&view, 0.0, &fog);
                if let Some(near) = z_near {
                    input.z_near = near;
                }
                state.update(&definition, &input);
                first.get_or_insert(state.offsets);
            }
            let first = first.unwrap();
            (0..4).map(|l| (state.offsets[l][1] - first[l][1]).abs()).fold(0.0f32, f32::max)
        };
        let at_60 = sweep(60, None);
        let at_30 = sweep(30, None);
        // The game's drag bound (a layer no deeper than far, 42): the
        // turn's steps move (0, 0, −d) by d·Σ sin(step) ≤ d·0.3 along y.
        let view = FlyingCamera::default().view([640, 480]);
        let tan = 1.0 / view.projection[0][0];
        let per_unit = 0.5 * H2_PLAYER_Z_NEAR / (42.0 * tan) * (2.0 * 0.5) * 35.0;
        let most = 42.0 * 0.3 * per_unit;
        println!("pitch 0.3: 60 steps {at_60}, 30 steps {at_30}, the game's bound {most}");
        assert!(at_60 > 0.0 && at_60 <= most * 1.01, "{at_60} against {most}");
        assert!((at_60 - at_30).abs() < 0.02 * at_60, "the step rate does not change the drag: {at_60} {at_30}");
        let old = sweep(60, Some(1.0));
        assert!((old / at_60 - 1.0 / H2_PLAYER_Z_NEAR).abs() < 0.5, "control: a near of 1 drags {} times as far", old / at_60);
    }

    /// The shared state updates once per (time, camera): asking twice gives
    /// the same layers; a later time animates them (the control).
    #[test]
    fn the_animation_runs_once_per_view() {
        let definition = PatchyFogDefinition { noise_map_scale: 2.0, noise_images: 5, animation_period: 10.0, strafing_multiplier: 1.0, zoom_multiplier: 1.0, ..PatchyFogDefinition::default() };
        let shared = H2PatchyShared::default();
        assert!(shared.layers(&FlyingCamera::default().view([64, 64]), 0.0).is_none(), "no view, nothing draws");
        shared.set_view(Some(H2PatchyView { definition: Arc::new(definition), fog: PatchyFog { density: (0.1, 0.8), distance: (2.0, 40.0), ..PatchyFog::default() }, z_far: 1024.0 }));
        let view = FlyingCamera::default().view([64, 64]);
        let first = shared.layers(&view, 1.0).unwrap().1;
        assert_eq!(shared.layers(&view, 1.0).unwrap().1, first);
        let later = shared.layers(&view, 4.0).unwrap().1;
        assert_ne!(later.layers.map(|l| l.constant), first.layers.map(|l| l.constant));
    }

    /// Every patchy role translates from the user's kit, re-binds, and
    /// validates in naga; the layer passes bind four textures and the
    /// composites two (`t0`, `t2`).
    #[test]
    fn kit_patchy_roles_bind_and_validate() {
        let Some(root) = crate::core::test_kits::h2ek_tags().parent().map(std::path::Path::to_path_buf).filter(|root| root.join("halo2_tag_test.exe").is_file()) else {
            eprintln!("kit_patchy_roles_bind_and_validate: kit skipped (no Halo 2 kit executables)");
            return;
        };
        let library = blam_shade::dxbc::scan::cached(&root);
        let mut failures = Vec::new();
        for (role, _) in PATCHY_PASSES {
            match screen_stage(&library, role) {
                Ok(stage) => {
                    let blam_render::rasterizer::rasterizer_shader_definitions::StageSource::Wgsl(text) = &stage.fragment.source else { unreachable!() };
                    let module = naga::front::wgsl::parse_str(text).map_err(|error| error.emit_to_string(text));
                    let checked = module.and_then(|module| {
                        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).map(|_| ()).map_err(|error| format!("{error:?}"))
                    });
                    eprintln!("NOTE {}: slots {:?}, {} rows", role.name(), stage.texture_slots, stage.rows);
                    let expected = if matches!(role, Role::FogPatchyLayersUnion | Role::FogPatchyLayersSeparate) { 4 } else { 2 };
                    if stage.texture_slots.len() != expected {
                        failures.push(format!("{}: {} textures", role.name(), stage.texture_slots.len()));
                    }
                    if let Err(why) = checked {
                        failures.push(format!("{}: {why}", role.name()));
                    }
                }
                Err(why) => failures.push(why),
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
