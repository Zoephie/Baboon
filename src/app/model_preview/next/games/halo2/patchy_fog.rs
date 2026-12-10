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
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::pipeline::BlendKey;
use crate::app::model_preview::next::gpu::{Filter, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::{DrawContext, EntryName, MaterialPasses, PassRef, VertexKind};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::core::dxbc::{Library, Role};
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
pub const NOISE_SAMPLER: SamplerState = SamplerState { address: [wgpu::AddressMode::Repeat; 3], filter: Filter::Bilinear, anisotropy: 1, border: None };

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

/// The engine's camera frame for `view`: forward, left (minus the view
/// matrix's right row), up, the eye.
pub fn camera_frame(view: &View) -> Frame {
    let m = &view.view;
    let right = [m[0][0], m[1][0], m[2][0]];
    Frame { forward: view.forward, left: right.map(|x| -x), up: [m[0][1], m[1][1], m[2][1]], position: view.position }
}

/// The update's inputs for `view` at `time` with `render_fog`'s distance
/// bounds: the frustum's right edge over the near distance is `1/P₀₀`, its
/// height over its width `P₀₀/P₁₁`.
pub fn patchy_view(view: &View, time: f32, fog: &PatchyFog) -> PatchyFogView {
    let (p00, p11) = (view.projection[0][0], view.projection[1][1]);
    PatchyFogView {
        camera: camera_frame(view),
        time,
        z_near: 1.0,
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

    pub fn role(&self) -> Role {
        self.stage.role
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
    use crate::app::model_preview::next::camera::FreeCamera;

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

    /// The camera frame is the view's: forward, left = −right, up; a turn of
    /// the camera turns the frame (the control: the frame is not constant).
    #[test]
    fn the_camera_frame_follows_the_view() {
        let camera = FreeCamera::default();
        let view = camera.view([640, 480]);
        let frame = camera_frame(&view);
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        assert!(dot(frame.forward, frame.left).abs() < 1e-5 && dot(frame.forward, frame.up).abs() < 1e-5 && dot(frame.left, frame.up).abs() < 1e-5);
        // forward × left = up in Halo's right-handed frame.
        let f = frame.forward;
        let l = frame.left;
        let cross = [f[1] * l[2] - f[2] * l[1], f[2] * l[0] - f[0] * l[2], f[0] * l[1] - f[1] * l[0]];
        assert!(dot(cross, frame.up) > 0.99, "{frame:?}");
        let turned = FreeCamera { yaw: camera.yaw + 1.0, ..camera };
        assert_ne!(camera_frame(&turned.view([640, 480])).forward, frame.forward);
        let input = patchy_view(&view, 2.0, &PatchyFog { distance: (1.0, 9.0), ..PatchyFog::default() });
        assert!((input.aspect - 480.0 / 640.0).abs() < 1e-4, "{}", input.aspect);
    }

    /// The shared state updates once per (time, camera): asking twice gives
    /// the same layers; a later time animates them (the control).
    #[test]
    fn the_animation_runs_once_per_view() {
        let definition = PatchyFogDefinition { noise_map_scale: 2.0, noise_images: 5, animation_period: 10.0, strafing_multiplier: 1.0, zoom_multiplier: 1.0, ..PatchyFogDefinition::default() };
        let shared = H2PatchyShared::default();
        assert!(shared.layers(&FreeCamera::default().view([64, 64]), 0.0).is_none(), "no view, nothing draws");
        shared.set_view(Some(H2PatchyView { definition: Arc::new(definition), fog: PatchyFog { density: (0.1, 0.8), distance: (2.0, 40.0), ..PatchyFog::default() }, z_far: 1024.0 }));
        let view = FreeCamera::default().view([64, 64]);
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
        let library = crate::core::dxbc::scan::cached(&root);
        let mut failures = Vec::new();
        for (role, _) in PATCHY_PASSES {
            match screen_stage(&library, role) {
                Ok(stage) => {
                    let crate::app::model_preview::next::cache::shaders::StageSource::Wgsl(text) = &stage.fragment.source else { unreachable!() };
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
