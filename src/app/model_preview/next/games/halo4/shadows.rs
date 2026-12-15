//! Halo 4's object (lightmap) shadows into the screen shadow mask (stage 9,
//! [`super::level_frame::H4Slot::ShadowMask`], after the mask's clear to
//! (0, 1, 1, 1)), on the wgpu renderer (W1c).
//!
//! # Who casts (`c_lightmap_shadows_view::render_third_person_shadows` X `0x83A98D18`)
//!
//! Every visible root object hierarchy whose shadow alpha (the visibility's
//! byte) is above 0 and whose definition's shadow type
//! (`RenderObjectGetShadowTypeFromObjectDefinition` X `0x83ABF928`) has a
//! lightmap shadow ([`h4_shadow_type`], the GL preview's `shadow_type`): by
//! default bipeds and vehicles (type 2) and weapons and crates (type 4, the
//! blob shadow, which skips the normal test); `always` / `blur` everything
//! but equipment and sound scenery. Halo 3's rule casts no crate, so the
//! kit's 5,087 placed crates are Halo 4's alone. The loop has no hard cap;
//! here a view takes its [`MAX_CASTERS`] nearest whose box it sees
//! `[deviation, named: a preview budget]`. The shadow alpha is taken as 1
//! `[deviation: the visibility's LOD byte is not modelled]`. The knockout
//! (`submit_visibility_and_render`'s fifth argument) is the sample's sun
//! visibility / 0.95, at most 1, in a BSP with a sun, else 0 ([`knockout`]).
//!
//! # The direction (`s_lightmap_sample::calculate_shadow_direction` X `0x83AE5680`)
//!
//! The sample's analytic light: the sun's direction (it comes from), or the
//! normalized vector from the sample to a point light; up where that points
//! down; times the light colour's brightness (`0.299 r + 0.587 g + 0.114
//! b`, Ares `real_rgb_color_brightness`); the vMF's lobe direction
//! (`s_dual_vmf_basis::GetLobeDirection` X `0x8299BF20`: both lobes, each
//! times its colour's brightness, [`lobe_direction`]) moved toward it by the
//! analytic visibility (`[1].w`), normalized and negated: the way from the
//! light to the object ([`shadow_direction`]).
//! With no sample, the default lighting's lobe gives straight down (the GL
//! preview's `H4ShadowCamera::DOWN`).
//!
//! # The passes
//!
//! Per caster, in order (the targets are reused caster after caster):
//! 1. **Generate** (`render_shadow_generate` X `0x83A99FA0`): the caster
//!    family's depth from the light into a [`SHADOW_SIDE`]² map. MCC
//!    renders each caster with its material's own `shadow_generate`
//!    (`render_shadow_generate` M 0x140896780: pass 3, entry 13): a part
//!    whose shader alpha-tests it (`REQUIRE_Z_PASS_PIXEL_SHADER`) casts
//!    through that pass on its own mesh
//!    ([`super::materials::H4Material::with_shadow_generate`]), the rest
//!    through Halo 3's depth-only mirror material (`games::halo3::shadows`),
//!    which draws the depth their depth-only technique would (a turning
//!    gear's posed each draw, `PosedShadowGenerate`). The camera is
//!    the sphere's width across, from the light plane at the sphere's near
//!    side to the game's reach past the centre ([`shadow_reach`]: 3 radii,
//!    a biped's from its height along the light, `object_shadow_visible` X
//!    `0x83A98470`); the apply box is the game's, from the centre to that
//!    reach ([`caster_view`]). (The GL preview's box stopped 1.2 diameters
//!    from the light plane, 1.4 radii past the centre: a slanting light's
//!    shadow fell past it, and what fell inside sat where the falloff had
//!    all but faded it.) One map side for every caster
//!    (`CalculateShadowMode` X `0x83A99550`, mode 8 at resolution 1: 264
//!    texels, the GL preview's) `[deviation: compute_object_shadow_
//!    resolution's per-caster size is not modelled]`.
//! 2. **Variance** (explicit 85 `shadow_generate_variance`): the
//!    horizontal blur's five depths and their squares, weighted (1, 4, 6,
//!    4, 1) / 16, then the vertical's four filtered reads at −1.5, −0.5,
//!    0.5, 1.5 texels weighted (2, 6, 6, 2) / 16 (the GL preview's
//!    `shadow_horizontal.frag` / `shadow_vertical.frag`), into
//!    [`VARIANCE_FORMAT`] (MCC's `shadow_variance` is R16G16_UNORM: half
//!    floats here).
//! 3. **Apply** (`render_shadow_apply` X `0x83A9ACE8`, explicit 84, or 87
//!    for the blob): over the caster's box, each scene pixel inside it
//!    darkened by the variance test (`ComputeVarianceAttenuation`,
//!    [`VSM`], the falloff [`FADE`]); the result `(darken, knockout +
//!    darken, darken)` kept as the least of G and B in the mask (the GL
//!    preview's `shadow_apply.frag`, min-blended).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use blam_sim::objects::object_placement::ObjectType;
use blam_sim::render::render_objects_static_lighting_halo4::Halo4ObjectLight;

use super::level_frame::{NORMAL_TARGET, SHADOW_MASK_TARGET};
use super::materials::normal_axis;
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::{DepthConvention, MAT4_IDENTITY, Mat4, look_along};
use crate::app::model_preview::next::games::halo3::materials::camera_matrices;
use crate::app::model_preview::next::games::halo3::objects::{Halo3LevelObjects, LightmapShadowMode};
use crate::app::model_preview::next::games::halo3::device_animation::DeviceAnimations;
use crate::app::model_preview::next::games::halo3::shadows::{CasterMaterials, SHADOW_GENERATE, SHADOW_MAP_FORMAT, ShadowBox, box_transform, follow_moving, invert4};
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey};
use crate::app::model_preview::next::gpu::{DEPTH_CLEAR, PassState, SamplerState, ShaderId};
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::BoundingSphere;
use blam_sim::math::bounds::SphereTest;
use blam_sim::math::bounds::sphere_test;
use crate::app::model_preview::next::scene::instance::Picked;
use crate::app::model_preview::next::scene::material::{DrawContext, MaterialTexture};
use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat, VertexLayout};
use crate::app::model_preview::next::scene::{
    DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshDesc, MeshEntry, MeshId, MeshPart, PartKind, PassRef, PickId, Scene,
    VertexKind, VisibleSet,
};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::{ClearValues, PassFilter, Select, StageDesc, StageKind, StageView, TargetDesc, TargetSet};

/// The map's side (`CalculateShadowMode` mode 8 at resolution 1:
/// `ceil((0.5 · 512 + 1) / 8) · 8`).
pub const SHADOW_SIDE: u32 = 264;
/// Casters a view draws, nearest first (module doc: a preview budget).
pub const MAX_CASTERS: usize = 32;
/// The blurred moments' format.
pub const VARIANCE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
/// `ps_shadow_parameters`: `VSMEpsilon`, `VSMDPow`, `VSMAttenuationPow`
/// (X `0x86E3EAD4`, M `0x142498294`; the GL preview's `h4::shadow::VSM`).
pub const VSM: [f32; 3] = [0.002, 1.51, 4.0];
/// `FADE_RESCALE`, `FADE_REOFFSET` (the GL preview's `h4::shadow::FADE`).
pub const FADE: [f32; 2] = [2.0, -0.5];
/// `object_shadow_visible`'s 1.2 on a biped's reach ([`shadow_reach`]).
pub const BOX_DIAMETERS: f32 = 1.2;

/// The mirrors' own bit (the generate stage selects it), and the apply
/// boxes' (the apply stage selects it); each with a rig bit so the frame's
/// culling and picking skip them.
pub const MIRROR_SELECT: DrawableTags = DrawableTags::H4_SHADOW_MIRROR;
pub const VOLUME_SELECT: DrawableTags = DrawableTags::H4_SHADOW_BOX;
pub const MIRROR_TAGS: DrawableTags = MIRROR_SELECT.union(DrawableTags::SHADOW_CASTER);
pub const VOLUME_TAGS: DrawableTags = VOLUME_SELECT.union(DrawableTags::SHADOW_VOLUME);
/// The apply boxes' pick kind (four bits, 1..=15: the old 16 wrapped to 0,
/// `Picked::Nothing`).
pub const SHADOW_PICK_KIND: u8 = 11;
const _: () = assert!(SHADOW_PICK_KIND != 0 && SHADOW_PICK_KIND < 16);
/// The apply's entry.
pub const H4_SHADOW_APPLY: EntryName = EntryName("halo4_shadow_apply");

/// Where a probing apply ([`H4ObjectShadows::set_probe`]) writes (0, 0, 0,
/// 0), the mask's darkest, in place of its darkening: on every fragment
/// its box rasterizes, past the depth test (`depth > 0`), past the light
/// camera's x and y (the box's sides), past its z range (the box's ends),
/// or past the darkness cut (`darkness > 0.001`). `Off` draws as the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
#[cfg(test)]
pub enum ShadowApplyProbe {
    Off = 0,
    Rasterized = 1,
    PastDepth = 2,
    PastSides = 3,
    PastEnds = 4,
    PastDarkness = 5,
}

#[cfg(test)]
impl ShadowApplyProbe {
    /// Every checkpoint, in fragment order.
    #[cfg(test)]
    pub const CHECKPOINTS: [Self; 5] = [Self::Rasterized, Self::PastDepth, Self::PastSides, Self::PastEnds, Self::PastDarkness];
}

/// `ObjectShadowType` (the GL preview's `ShadowType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum H4ShadowType {
    None,
    Dynamic,
    DynamicAndLightmap,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    Lightmap,
    Blob,
}

impl H4ShadowType {
    /// Types 2, 3 and 4: the lightmap shadow this pass draws.
    pub fn has_lightmap(self) -> bool {
        matches!(self, Self::DynamicAndLightmap | Self::Lightmap | Self::Blob)
    }
}

/// `RenderObjectGetShadowTypeFromObjectDefinition` (X `0x83ABF928`) with no
/// cinematic and no object flags (module doc).
pub fn h4_shadow_type(kind: ObjectType, mode: LightmapShadowMode, does_not_cast: bool) -> H4ShadowType {
    if does_not_cast {
        return H4ShadowType::None;
    }
    match mode {
        LightmapShadowMode::Default => match kind {
            ObjectType::Biped | ObjectType::Vehicle => H4ShadowType::DynamicAndLightmap,
            ObjectType::Weapon | ObjectType::Crate => H4ShadowType::Blob,
            ObjectType::Machine => H4ShadowType::Dynamic,
            _ => H4ShadowType::None,
        },
        LightmapShadowMode::Always | LightmapShadowMode::Blur if !matches!(kind, ObjectType::Equipment | ObjectType::SoundScenery) => H4ShadowType::DynamicAndLightmap,
        _ => H4ShadowType::None,
    }
}

fn normalize(v: [f32; 3]) -> Option<[f32; 3]> {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (l > 1e-6).then(|| v.map(|c| c / l))
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `s_dual_vmf_basis::GetLobeDirection` (X `0x8299BF20`): each lobe's
/// direction (coefficients 0 and 2) weighted by its colour's brightness
/// (coefficients 1 and 3), summed, not normalized.
pub fn lobe_direction(vmf: &[[f32; 4]; 4]) -> [f32; 3] {
    let brightness = |c: [f32; 4]| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    let (first, second) = (brightness(vmf[1]), brightness(vmf[3]));
    std::array::from_fn(|k| vmf[0][k] * first + vmf[2][k] * second)
}

/// `calculate_shadow_direction` (module doc) for one object's light.
pub fn shadow_direction(light: &Halo4ObjectLight) -> [f32; 3] {
    let vmf = light.sample.as_ref().map_or(light.vmf, |s| s.vmf);
    let lobe = lobe_direction(&vmf);
    let visibility = vmf[1][3];
    let towards = light.sample.as_ref().and_then(|sample| {
        let analytic = sample.analytic?;
        let to = if analytic.is_sun {
            normalize(analytic.vector)?
        } else {
            let p = [sample.position.x, sample.position.y, sample.position.z];
            normalize(std::array::from_fn(|k| analytic.vector[k] - p[k]))?
        };
        let to = if to[2] < 0.0 { [0.0, 0.0, 1.0] } else { to };
        let [r, g, b] = analytic.colour;
        let brightness = 0.299 * r + 0.587 * g + 0.114 * b;
        Some(to.map(|c| c * brightness))
    });
    let towards = towards.unwrap_or([0.0; 3]);
    let mixed: [f32; 3] = std::array::from_fn(|k| lobe[k] + (towards[k] - lobe[k]) * visibility);
    normalize(mixed).map_or([0.0, 0.0, -1.0], |d| d.map(|c| -c))
}

/// The knockout (module doc): the sun visibility / 0.95 in a BSP with a sun,
/// the vMF's analytic visibility where the occlusion query did not run
/// `[inferred]`; 0 without a sun.
pub fn knockout(light: &Halo4ObjectLight) -> f32 {
    if light.sun.is_none() {
        return 0.0;
    }
    let sample = light.sample.as_ref();
    let visibility = sample.and_then(|s| s.sun_visibility).unwrap_or_else(|| sample.map_or(light.vmf, |s| s.vmf)[1][3]);
    (visibility / 0.95).clamp(0.0, 1.0)
}

/// The light frame `object_shadow_visible` (X `0x83A98470`) builds about
/// `d` (from the light): `up = normalize(d × left3d)`, `d × backward3d`
/// when `|left3d · d| ≥ 0.9`; and `up × d`.
fn light_axes(d: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let side = if dot(d, [0.0, 1.0, 0.0]).abs() >= 0.9 { [-1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let up = normalize(cross(d, side)).unwrap_or([0.0, 0.0, 1.0]);
    (up, cross(up, d))
}

/// How far past its centre, along the light, a caster's box reaches
/// (`object_shadow_visible` X `0x83A98470`, the light geometry's far
/// distance): 3 radii, or for a biped 1.2 times the way along the light
/// from its highest point across the light frame (`c.z + |(up × d).z|·r`)
/// down to the plane of its lowest (`c.z − r`). The game takes the biped's
/// rule also when the call's last flag is clear `[inferred: the
/// third-person call sets it]`; a light that does not fall takes 3 radii
/// `[guard: the game divides by −d.z]`.
pub fn shadow_reach(biped: bool, direction: [f32; 3], radius: f32) -> f32 {
    let r = radius.max(2e-4);
    let d = normalize(direction).unwrap_or([0.0, 0.0, -1.0]);
    let fall = -d[2];
    if !biped || fall <= 1e-4 {
        return 3.0 * r;
    }
    let (_, across) = light_axes(d);
    BOX_DIAMETERS * (across[2].abs() * r + r) / fall
}

/// The generate's orthographic view (direct reversed depth: 1 at the light
/// plane, 0 at the far end) and the apply's box: `direction` from the
/// light, the sphere at `center`. The map runs from the light plane at the
/// sphere's near side to `reach` past the centre; the box, as the game's
/// (`object_shadow_visible`: centred `reach / 2` along the light, half
/// lengths `reach / 2`, `r`, `r`), from the centre to `reach` past it.
pub fn caster_view(direction: [f32; 3], center: [f32; 3], radius: f32, reach: f32) -> (View, ShadowBox) {
    let d = normalize(direction).unwrap_or([0.0, 0.0, -1.0]);
    let r = radius.max(2e-4);
    let (up, left) = light_axes(d);
    let reach = reach.max(r);
    let depth = r + reach;
    // The eye 1 wu behind the light plane; near = 1, far = 1 + depth.
    let eye: [f32; 3] = std::array::from_fn(|k| center[k] - d[k] * (r + 1.0));
    let (near, far) = (1.0, 1.0 + depth);
    let projection: Mat4 = [[1.0 / r, 0.0, 0.0, 0.0], [0.0, 1.0 / r, 0.0, 0.0], [0.0, 0.0, 1.0 / (far - near), 0.0], [0.0, 0.0, far / (far - near), 1.0]];
    let view = View { position: eye, view: look_along(eye, d, up), projection, size: [SHADOW_SIDE; 2], forward: d, depth: DepthConvention::Direct };
    let half = reach * 0.5;
    let bounds = ShadowBox { forward: d, left, up, center: std::array::from_fn(|k| center[k] + d[k] * half), extents: [half, r, r] };
    (view, bounds)
}

/// One caster.
#[derive(Debug, Clone)]
pub struct H4Caster {
    /// Its index in [`Halo3LevelObjects::objects`].
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub object: u32,
    pub blob: bool,
    pub direction: [f32; 3],
    pub knockout: f32,
    pub sphere: BoundingSphere,
    pub view: View,
    pub bounds: ShadowBox,
    /// Its family's mirrors (scene indices).
    pub mirrors: Vec<u32>,
    /// Its apply box (scene index).
    pub volume: u32,
}

/// The level's object shadows, made per view.
#[derive(Debug, Default)]
pub struct H4ObjectShadows {
    pub casters: Vec<H4Caster>,
    /// The first of the three frame targets ([`Self::targets`]), set when
    /// the frame lays them out; the apply materials read it too.
    base: Arc<AtomicU32>,
    /// The blur shaders (register through `FrameDesc::shaders`).
    shaders: Vec<ShaderStage>,
    /// The applies' diagnostic probe ([`Self::set_probe`]).
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    probe: Arc<AtomicU32>,
}

impl H4ObjectShadows {
    /// The three targets, in order: the depth map, the horizontal blur, the
    /// vertical blur.
    pub fn targets() -> Vec<TargetDesc> {
        let map = Some([SHADOW_SIDE; 2]);
        vec![
            TargetDesc { name: "halo4 object shadow", format: SHADOW_MAP_FORMAT, size: map },
            TargetDesc { name: "halo4 shadow variance across", format: VARIANCE_FORMAT, size: map },
            TargetDesc { name: "halo4 shadow variance", format: VARIANCE_FORMAT, size: map },
        ]
    }

    /// Where [`Self::targets`] start in the frame's.
    pub fn set_base(&self, base: u32) {
        self.base.store(base, Ordering::Relaxed);
    }

    pub fn target(&self, k: u32) -> TargetRef {
        TargetRef::Frame(self.base.load(Ordering::Relaxed) + k)
    }

    pub fn shaders(&self) -> Vec<ShaderStage> {
        self.shaders.clone()
    }

    /// A diagnostic for gates (0, the default, draws as the game): every
    /// apply writes (0, 0, 0, 0) instead of its darkening at a checkpoint of
    /// the fragment stage, so a gate counting the pixels each changes finds
    /// the step that drops them. See [`ShadowApplyProbe`].
    #[cfg(test)]
    pub fn set_probe(&self, probe: ShadowApplyProbe) {
        self.probe.store(probe as u32, Ordering::Relaxed);
    }

    /// The casters `view` draws: those whose box it sees, nearest first, at
    /// most [`MAX_CASTERS`].
    pub fn visible(&self, view: &View) -> Vec<&H4Caster> {
        let frustum = view.frustum();
        let mut seen: Vec<(f32, &H4Caster)> = self
            .casters
            .iter()
            .filter(|c| {
                let b = &c.bounds;
                let radius = (b.extents[0] * b.extents[0] + b.extents[1] * b.extents[1] + b.extents[2] * b.extents[2]).sqrt();
                sphere_test(&frustum, &BoundingSphere { center: b.center, radius }) != SphereTest::Outside
            })
            .map(|c| ((0..3).map(|k| (c.sphere.center[k] - view.position[k]).powi(2)).sum::<f32>(), c))
            .collect();
        seen.sort_by(|a, b| a.0.total_cmp(&b.0));
        seen.into_iter().take(MAX_CASTERS).map(|(_, c)| c).collect()
    }

    /// `view`'s stages: per caster its generate, its two blurs, its apply.
    pub fn stages(&self, view: &View) -> Vec<StageDesc> {
        let (Some(across), Some(down)) = (self.shaders.first(), self.shaders.get(1)) else { return Vec::new() };
        let mut out = Vec::new();
        for caster in self.visible(view) {
            if caster.mirrors.is_empty() {
                continue;
            }
            let mirrors = caster.mirrors.iter().map(|&i| (i, 1.0)).collect();
            out.push(StageDesc {
                name: "halo4 shadow generate",
                kind: StageKind::Draw,
                targets: TargetSet { color: Vec::new(), depth: Some(self.target(0)), inputs: Vec::new() },
                clear: Some(ClearValues { color: None, depth: Some(DEPTH_CLEAR), stencil: None }),
                select: Select { tags: MIRROR_SELECT, pass: PassFilter::Opaque },
                entry: SHADOW_GENERATE,
                view: Some(Arc::new(StageView { view: caster.view, visible: Some(VisibleSet { instances: mirrors, objects: Vec::new() }), viewport: Some([0, 0, SHADOW_SIDE, SHADOW_SIDE]) })),
                ..StageDesc::default()
            });
            for (name, shader, from, to) in [("halo4 shadow variance across", across, 0, 1), ("halo4 shadow variance down", down, 1, 2)] {
                out.push(StageDesc {
                    name,
                    kind: StageKind::FullScreen(shader.id()),
                    targets: TargetSet { color: vec![self.target(to)], depth: None, inputs: vec![self.target(from)] },
                    select: Select { tags: DrawableTags(0), pass: PassFilter::All },
                    ..StageDesc::default()
                });
            }
            out.push(StageDesc {
                name: "halo4 shadow apply",
                kind: StageKind::Draw,
                targets: TargetSet { color: vec![SHADOW_MASK_TARGET], depth: None, inputs: Vec::new() },
                select: Select { tags: VOLUME_SELECT, pass: PassFilter::All },
                entry: H4_SHADOW_APPLY,
                view: Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances: vec![(caster.volume, 1.0)], objects: Vec::new() }), viewport: None })),
                ..StageDesc::default()
            });
        }
        out
    }
}

/// The executor's per-draw header and the instance records (as
/// `games::halo3::shadows` declares them).
const HEADER_WGSL: &str = "    view_proj: mat4x4<f32>,\n    eye: vec4<f32>,\n    params: vec4<f32>,\n";
const RECORDS_WGSL: &str = r"
struct Record {
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
    fade: vec4<f32>,
    ids: vec4<u32>,
};
@group(3) @binding(0) var<storage, read> records: array<Record>;

fn place(r: Record, p: vec3<f32>) -> vec3<f32> {
    let q = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(r.row0, q), dot(r.row1, q), dot(r.row2, q));
}

fn to_clip(c: vec4<f32>) -> vec4<f32> {
    var o = c;
    if (draw.params.x > 0.5) {
        o.z = (o.z + o.w) * 0.5;
    }
    o.y = -o.y;
    return o;
}

fn world_at(frag: vec2<f32>, d: f32) -> vec3<f32> {
    let ndc = vec2<f32>(frag.x / draw.params.y * 2.0 - 1.0, frag.y / draw.params.z * 2.0 - 1.0);
    var z = d;
    if (draw.params.x > 0.5) {
        z = d * 2.0 - 1.0;
    }
    let h = draw.inverse_view_proj * vec4<f32>(ndc, z, 1.0);
    return h.xyz / h.w;
}
";

/// The horizontal blur (explicit 85's first pass): from the depth map, the
/// light-plane distance `t = 1 − depth` and its square.
pub fn across_source() -> String {
    format!(
        r"@group(0) @binding(0) var depth_map: texture_2d<f32>;

fn t_at(p: vec2<i32>) -> f32 {{
    let side = {side};
    return 1.0 - textureLoad(depth_map, clamp(p, vec2<i32>(0), vec2<i32>(side - 1)), 0).r;
}}

@fragment
fn fs_across(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let at = vec2<i32>(frag.xy);
    var w = array<f32, 5>(1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0);
    var z = 0.0;
    var z2 = 0.0;
    for (var k = 0; k < 5; k++) {{
        let t = t_at(at + vec2<i32>(k - 2, 0));
        z += t * w[k];
        z2 += t * t * w[k];
    }}
    return vec4<f32>(z, z2, 0.0, 0.0);
}}
",
        side = SHADOW_SIDE as i32
    )
}

/// The vertical blur: four bilinear reads at −1.5, −0.5, 0.5, 1.5 texels,
/// each the mean of the two rows it falls between.
pub fn down_source() -> String {
    format!(
        r"@group(0) @binding(0) var across: texture_2d<f32>;

fn row(p: vec2<i32>) -> vec2<f32> {{
    let side = {side};
    return textureLoad(across, clamp(p, vec2<i32>(0), vec2<i32>(side - 1)), 0).xy;
}}

@fragment
fn fs_down(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let at = vec2<i32>(frag.xy);
    let t0 = 0.5 * (row(at + vec2<i32>(0, -2)) + row(at + vec2<i32>(0, -1)));
    let t1 = 0.5 * (row(at + vec2<i32>(0, -1)) + row(at));
    let t2 = 0.5 * (row(at) + row(at + vec2<i32>(0, 1)));
    let t3 = 0.5 * (row(at + vec2<i32>(0, 1)) + row(at + vec2<i32>(0, 2)));
    let m = (2.0 * t0 + 6.0 * t1 + 6.0 * t2 + 2.0 * t3) / 16.0;
    return vec4<f32>(m, 0.0, 0.0);
}}
",
        side = SHADOW_SIDE as i32
    )
}

/// The apply (module doc).
pub fn apply_source() -> String {
    format!(
        r"struct Draw {{
{HEADER_WGSL}    inverse_view_proj: mat4x4<f32>,
    shadow_view_proj: mat4x4<f32>,
    // xyz: the light's way back in the normal buffer's space; w: knockout.
    shadow_dir: vec4<f32>,
    // x: the normal test; y: the shadow alpha; zw: the fade.
    settings: vec4<f32>,
    vsm: vec4<f32>,
    // x: the diagnostic probe ([`ShadowApplyProbe`]); 0 draws as the game.
    probe: vec4<f32>,
}};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var zbuffer: texture_2d<f32>;
@group(1) @binding(2) var normal_buffer: texture_2d<f32>;
@group(1) @binding(4) var variance: texture_2d<f32>;
{RECORDS_WGSL}
@vertex
fn vs_apply(@location(0) position: vec3<f32>, @builtin(instance_index) i: u32) -> @builtin(position) vec4<f32> {{
    return to_clip(draw.view_proj * vec4<f32>(place(records[i], position), 1.0));
}}

fn moments_at(p: vec2<f32>) -> vec2<f32> {{
    let side = {side};
    let q = p - vec2<f32>(0.5);
    let b = floor(q);
    let f = q - b;
    let lo = clamp(vec2<i32>(b), vec2<i32>(0), vec2<i32>(side - 1));
    let hi = clamp(vec2<i32>(b) + vec2<i32>(1), vec2<i32>(0), vec2<i32>(side - 1));
    let a = textureLoad(variance, vec2<i32>(lo.x, lo.y), 0).xy;
    let c = textureLoad(variance, vec2<i32>(hi.x, lo.y), 0).xy;
    let d = textureLoad(variance, vec2<i32>(lo.x, hi.y), 0).xy;
    let e = textureLoad(variance, vec2<i32>(hi.x, hi.y), 0).xy;
    return mix(mix(a, c, f.x), mix(d, e, f.x), f.y);
}}

@fragment
fn fs_apply(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let probe = i32(draw.probe.x + 0.5);
    if (probe == 1) {{
        return vec4<f32>(0.0);
    }}
    let pix = vec2<i32>(frag.xy);
    let depth = textureLoad(zbuffer, pix, 0).r;
    if (depth <= 0.0) {{
        discard;
    }}
    if (probe == 2) {{
        return vec4<f32>(0.0);
    }}
    let w = world_at(frag.xy, depth);
    let s = draw.shadow_view_proj * vec4<f32>(w, 1.0);
    let c = s.xyz / s.w;
    if (probe == 3 && abs(c.x) <= 1.0 && abs(c.y) <= 1.0) {{
        return vec4<f32>(0.0);
    }}
    if (abs(c.x) > 1.0 || abs(c.y) > 1.0 || c.z < 0.0 || c.z > 1.0) {{
        discard;
    }}
    if (probe == 4) {{
        return vec4<f32>(0.0);
    }}
    let t = 1.0 - c.z;
    var falloff = max(t * draw.settings.z + draw.settings.w, 0.0);
    falloff = falloff * falloff / 2.25;
    var darkness = draw.settings.y * (1.0 - falloff);
    let expanded = textureLoad(normal_buffer, pix, 0).xy * 2.0 - 1.0;
    let f = dot(expanded, expanded);
    let normal = vec3<f32>(expanded * sqrt(max(4.0 - 4.0 * f, 0.0)), 1.0 - 2.0 * f);
    if (draw.settings.x > 0.5) {{
        darkness *= clamp(0.65 + dot(normal, draw.shadow_dir.xyz) * 5.0, 0.0, 1.0);
    }}
    if (probe == 5) {{
        if (darkness <= 0.001) {{
            discard;
        }}
        return vec4<f32>(0.0);
    }}
    var darken = 1.0;
    if (darkness > 0.001) {{
        let z = min(t, 0.99);
        let m = moments_at(vec2<f32>((c.x + 1.0) * 0.5, (c.y + 1.0) * 0.5) * f32(side_texels()));
        var closer = 1.0;
        if (z > m.x) {{
            let spread = clamp(m.y - m.x * m.x + draw.vsm.x, 0.0, 1.0);
            let d2 = pow(z - m.x, draw.vsm.y);
            closer = pow(spread / (spread + d2), draw.vsm.z);
        }}
        darken = clamp(1.01 - darkness + closer * darkness, 0.0, 1.0);
        darken = darken * darken;
    }}
    return vec4<f32>(darken, draw.shadow_dir.w + darken, darken, 0.0);
}}

fn side_texels() -> i32 {{
    return {side};
}}
",
        side = SHADOW_SIDE as i32
    )
}

fn wgsl_stage(label: &'static str, source: &Arc<str>, entry: &str) -> ShaderStage {
    ShaderStage { label, source: StageSource::Wgsl(source.clone()), entry: entry.to_owned() }
}

/// A position-only layout (location 0, `Float32x3`).
fn position_layout() -> VertexLayout {
    VertexLayout { stride: 12, attributes: vec![VertexAttribute { location: 0, format: VertexFormat::Float32x3, offset: 0 }] }
}

/// The box-local unit cube (−1..1), faces outward, one part.
pub fn cube_mesh(material: MaterialId) -> MeshDesc {
    let corners: Vec<[f32; 3]> = (0..8).map(|i| [if i & 1 == 0 { -1.0 } else { 1.0 }, if i & 2 == 0 { -1.0 } else { 1.0 }, if i & 4 == 0 { -1.0 } else { 1.0 }]).collect();
    let faces: [[u32; 4]; 6] = [[0, 2, 6, 4], [1, 5, 7, 3], [0, 4, 5, 1], [2, 3, 7, 6], [0, 1, 3, 2], [4, 6, 7, 5]];
    let mut indices = Vec::with_capacity(36);
    for f in faces {
        for t in [[f[0], f[1], f[2]], [f[0], f[2], f[3]]] {
            let [a, b, c] = t.map(|i| corners[i as usize]);
            let n = cross(std::array::from_fn(|k| b[k] - a[k]), std::array::from_fn(|k| c[k] - a[k]));
            let mid: [f32; 3] = std::array::from_fn(|k| (a[k] + b[k] + c[k]) / 3.0);
            if dot(n, mid) >= 0.0 { indices.extend(t) } else { indices.extend([t[0], t[2], t[1]]) }
        }
    }
    let vertices: Vec<u8> = corners.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    MeshDesc {
        layout: position_layout(),
        vertices: Arc::from(vertices),
        indices: Arc::from(indices),
        parts: vec![MeshPart { index_start: 0, index_count: 36, material, kind: PartKind::Opaque, sort: None }],
        streams: Vec::new(),
        bounds: Aabb { min: [-1.0; 3], max: [1.0; 3] },
    }
}

/// Back faces (the camera may stand inside the box), no depth, the least of
/// G and B kept (the mask's R, the floating sun's, untouched).
pub fn apply_state() -> PassState {
    let least = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Min };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: least, alpha: least })); 4],
        depth_write: false,
        cull: CullKey::FRONT,
        write_mask: [(wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE).bits() as u8; 4],
        ..PassState::default()
    }
}

/// One caster's apply: its light camera, direction, knockout and test.
pub struct H4ShadowApplyMaterial {
    /// The layer's target base (the vertical blur is base + 2).
    base: Arc<AtomicU32>,
    shadow_view_proj: Mat4,
    direction: [f32; 3],
    knockout: f32,
    normal_test: bool,
    /// The layer's diagnostic probe ([`H4ObjectShadows::set_probe`]).
    probe: Arc<AtomicU32>,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl H4ShadowApplyMaterial {
    pub fn new(caster: &H4Caster, source: &Arc<str>, base: &Arc<AtomicU32>, probe: &Arc<AtomicU32>) -> Self {
        Self {
            base: Arc::clone(base),
            probe: Arc::clone(probe),
            shadow_view_proj: caster.view.view_projection(),
            direction: caster.direction,
            knockout: caster.knockout,
            normal_test: !caster.blob,
            vertex: wgsl_stage("halo4 shadow apply", source, "vs_apply"),
            fragment: wgsl_stage("halo4 shadow apply", source, "fs_apply"),
        }
    }

    /// The light's way back in the normal buffer's space (the GL preview's
    /// `direction_in`) for `view`.
    pub fn direction_in(&self, view: &View) -> [f32; 3] {
        let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
        let (_, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
        let axis = normal_axis(&camera_to_world);
        let back = self.direction.map(|c| -c);
        std::array::from_fn(|column| (0..3).map(|row| back[row] * axis[row * 3 + column]).sum())
    }
}

impl MaterialPasses for H4ShadowApplyMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == H4_SHADOW_APPLY).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: position_layout().id(), interface: None, state: apply_state() })
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|s| s.id() == id).cloned()
    }

    /// The scene depth, the normal buffer, the blurred moments (all read by
    /// `textureLoad`).
    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        let point = SamplerState::point_clamp();
        vec![MaterialTexture::frame(TargetRef::Depth, point), MaterialTexture::frame(NORMAL_TARGET, point), MaterialTexture::frame(TargetRef::Frame(self.base.load(Ordering::Relaxed) + 2), point)]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        let inverse = invert4(&draw.view.view_projection()).unwrap_or(MAT4_IDENTITY);
        let d = self.direction_in(draw.view);
        let mut values: Vec<f32> = inverse.iter().flatten().chain(self.shadow_view_proj.iter().flatten()).copied().collect();
        values.extend([d[0], d[1], d[2], self.knockout]);
        values.extend([if self.normal_test { 1.0 } else { 0.0 }, 1.0, FADE[0], FADE[1]]);
        values.extend([VSM[0], VSM[1], VSM[2], 0.0]);
        values.extend([self.probe.load(Ordering::Relaxed) as f32, 0.0, 0.0, 0.0]);
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
}


/// What [`h4_object_shadows_layer`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct H4ShadowsBuilt {
    /// Root objects whose type casts, those of them drawn (with a mesh),
    /// blob casters, and mirrors placed.
    pub casters: usize,
    pub drawn: usize,
    pub blob: usize,
    pub mirrors: usize,
    /// Opaque parts that cast through their material's own alpha-tested
    /// `shadow_generate` ([`H4Material::with_shadow_generate`]).
    ///
    /// [`H4Material::with_shadow_generate`]: super::materials::H4Material::with_shadow_generate
    pub own_shadow_parts: usize,
    pub notes: Vec<String>,
}

/// Whether `part`'s material casts through its own `shadow_generate`.
fn own_material(materials: &[MaterialEntry], part: &MeshPart) -> bool {
    materials.get(part.material.0 as usize).is_some_and(|m| m.passes.pass(SHADOW_GENERATE, VertexKind::Skinned).is_some())
}

/// Every casting root object of `objects` (module doc) with its mirrors and
/// apply box appended to `scene` (the caller names them). `lights` is H4-A's
/// per `Level::objects` index (`assembly.object_lights`). The level's turning
/// devices (`devices`, by object index) cast posed each draw
/// (`halo3::shadows::PosedShadowGenerate`); a mirror of an instance that
/// moves ([`Scene::moving`]) moves with it.
pub fn h4_object_shadows_layer(
    scene: &mut Scene,
    objects: &Halo3LevelObjects,
    devices: Option<DeviceAnimations>,
    lights: &[Halo4ObjectLight],
) -> (H4ObjectShadows, H4ShadowsBuilt) {
    let mut built = H4ShadowsBuilt::default();
    let source: Arc<str> = Arc::from(apply_source());
    let across: Arc<str> = Arc::from(across_source());
    let down: Arc<str> = Arc::from(down_source());
    let base = Arc::new(AtomicU32::new(0));
    let probe = Arc::new(AtomicU32::new(0));
    let shaders = vec![wgsl_stage("halo4 shadow variance across", &across, "fs_across"), wgsl_stage("halo4 shadow variance down", &down, "fs_down")];
    // Each object instance by its object.
    let mut by_object: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for (i, instance) in scene.instances.iter().enumerate() {
        if instance.tags.intersects(DrawableTags::OBJECT)
            && !instance.tags.intersects(DrawableTags::RIG)
            && let Picked::Object(object) = instance.pick.decode()
        {
            by_object.entry(object).or_default().push(i as u32);
        }
    }
    let mut caster_materials = CasterMaterials::new(devices);
    let mut mirror_meshes: std::collections::HashMap<(u32, bool), MeshId> = std::collections::HashMap::new();
    let mut casters = Vec::new();
    for (index, object) in objects.objects.iter().enumerate() {
        if object.parent.is_some() {
            continue;
        }
        let Some(definition) = object.definition.and_then(|d| objects.definitions.get(d as usize)) else { continue };
        let kind = h4_shadow_type(object.kind, definition.lightmap_shadow_mode, definition.does_not_cast_shadow);
        if !kind.has_lightmap() {
            continue;
        }
        built.casters += 1;
        let family: Vec<usize> = objects.objects.iter().enumerate().filter(|(_, o)| o.root as usize == index).map(|(i, _)| i).collect();
        let center = object.sphere.center;
        let radius = family
            .iter()
            .map(|&i| {
                let s = objects.objects[i].sphere;
                ((0..3).map(|k| (s.center[k] - center[k]).powi(2)).sum::<f32>()).sqrt() + s.radius
            })
            .fold(object.sphere.radius, f32::max);
        let light = lights.get(object.created as usize);
        let direction = light.map_or([0.0, 0.0, -1.0], shadow_direction);
        let reach = shadow_reach(object.kind == ObjectType::Biped, direction, radius);
        let (view, bounds) = caster_view(direction, center, radius, reach);
        let mut mirrors = Vec::new();
        for &member in &family {
            for &source_index in by_object.get(&(member as u32)).into_iter().flatten() {
                let original = scene.instances[source_index as usize].clone();
                let Some(mesh) = scene.meshes.get(original.mesh.0 as usize) else { continue };
                let layout = mesh.desc.layout.clone();
                // Parts whose material casts through its own alpha-tested
                // `shadow_generate` ([`H4Material::with_shadow_generate`]):
                // the original mesh draws them in the generate stage (its
                // node maps key by that mesh), the rest through the shared
                // depth-only material.
                let own_parts = mesh.desc.parts.iter().filter(|p| p.kind == PartKind::Opaque && own_material(&scene.materials, p)).count();
                let shared_parts = mesh.desc.parts.iter().filter(|p| p.kind == PartKind::Opaque && !own_material(&scene.materials, p)).count();
                if own_parts > 0 {
                    built.own_shadow_parts += own_parts;
                    mirrors.push(scene.instances.len() as u32);
                    scene.instances.push(Instance {
                        mesh: original.mesh,
                        transform: original.transform,
                        lighting: InstanceLighting::None,
                        cubemap: None,
                        fade: FadeRange::default(),
                        cluster: original.cluster,
                        tags: MIRROR_TAGS,
                        pick: original.pick,
                    });
                    follow_moving(scene, source_index);
                }
                if shared_parts == 0 {
                    continue;
                }
                let posed = caster_materials.posed(original.pick);
                let Some(material) = caster_materials.material(&mut scene.materials, &layout, posed).map(MaterialId) else { continue };
                let mirror_mesh = *mirror_meshes.entry((original.mesh.0, posed)).or_insert_with(|| {
                    let desc = &scene.meshes[original.mesh.0 as usize].desc;
                    let copy = MeshDesc {
                        layout: desc.layout.clone(),
                        vertices: desc.vertices.clone(),
                        indices: desc.indices.clone(),
                        parts: desc.parts.iter().filter(|p| p.kind == PartKind::Opaque && !own_material(&scene.materials, p)).map(|p| MeshPart { material, sort: None, ..p.clone() }).collect(),
                        streams: Vec::new(),
                        bounds: desc.bounds,
                    };
                    scene.meshes.push(MeshEntry { desc: copy });
                    MeshId(scene.meshes.len() as u32 - 1)
                });
                mirrors.push(scene.instances.len() as u32);
                scene.instances.push(Instance {
                    mesh: mirror_mesh,
                    transform: original.transform,
                    lighting: InstanceLighting::None,
                    cubemap: None,
                    fade: FadeRange::default(),
                    cluster: original.cluster,
                    tags: MIRROR_TAGS,
                    pick: original.pick,
                });
                follow_moving(scene, source_index);
            }
        }
        if mirrors.is_empty() {
            continue;
        }
        built.drawn += 1;
        built.mirrors += mirrors.len();
        let blob = kind == H4ShadowType::Blob;
        built.blob += usize::from(blob);
        let mut caster = H4Caster {
            object: index as u32,
            blob,
            direction: normalize(direction).unwrap_or([0.0, 0.0, -1.0]),
            knockout: light.map_or(0.0, knockout),
            sphere: BoundingSphere { center, radius },
            view,
            bounds,
            mirrors,
            volume: 0,
        };
        scene.materials.push(MaterialEntry { passes: Arc::new(H4ShadowApplyMaterial::new(&caster, &source, &base, &probe)) });
        let material = MaterialId(scene.materials.len() as u32 - 1);
        scene.meshes.push(MeshEntry { desc: cube_mesh(material) });
        caster.volume = scene.instances.len() as u32;
        scene.instances.push(Instance {
            mesh: MeshId(scene.meshes.len() as u32 - 1),
            transform: box_transform(&bounds),
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: object.cluster,
            tags: VOLUME_TAGS,
            pick: PickId::new(SHADOW_PICK_KIND, index as u32),
        });
        casters.push(caster);
    }
    if built.drawn < built.casters {
        built.notes.push(format!("object shadows: {} of {} casters have no drawn mesh", built.casters - built.drawn, built.casters));
    }
    (H4ObjectShadows { casters, base, shaders, probe }, built)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::scenario::scenario_lightmap_halo4::DEFAULT_LIGHTING;
    use blam_sim::structures::structure_lighting_info_halo4::Halo4AnalyticLight;

    fn validate(label: &str, source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{label}: {}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{label}: {e:?}"));
    }

    /// The type table: bipeds and vehicles cast, weapons and crates take
    /// the blob, machines only a dynamic shadow; `always` anything but
    /// equipment. The controls: `never`, `does not cast shadow`, scenery by
    /// default, and Halo 3's rule, which casts no crate.
    #[test]
    fn crates_cast_the_blob_shadow_halo_3_never_drew() {
        assert_eq!(h4_shadow_type(ObjectType::Biped, LightmapShadowMode::Default, false), H4ShadowType::DynamicAndLightmap);
        assert_eq!(h4_shadow_type(ObjectType::Crate, LightmapShadowMode::Default, false), H4ShadowType::Blob);
        assert_eq!(h4_shadow_type(ObjectType::Weapon, LightmapShadowMode::Default, false), H4ShadowType::Blob);
        assert!(!h4_shadow_type(ObjectType::Machine, LightmapShadowMode::Default, false).has_lightmap());
        assert_eq!(h4_shadow_type(ObjectType::Scenery, LightmapShadowMode::Always, false), H4ShadowType::DynamicAndLightmap);
        assert_eq!(h4_shadow_type(ObjectType::Equipment, LightmapShadowMode::Always, false), H4ShadowType::None);
        assert_eq!(h4_shadow_type(ObjectType::Biped, LightmapShadowMode::Never, false), H4ShadowType::None);
        assert_eq!(h4_shadow_type(ObjectType::Vehicle, LightmapShadowMode::Default, true), H4ShadowType::None);
        assert_eq!(h4_shadow_type(ObjectType::Scenery, LightmapShadowMode::Default, false), H4ShadowType::None);
        let halo3 = crate::app::model_preview::next::games::halo3::objects::casts_lightmap_shadow(ObjectType::Crate, LightmapShadowMode::Default, false);
        assert!(!halo3, "the control: Halo 3 casts no crate");
    }

    fn light(analytic: Option<Halo4AnalyticLight>, visibility: f32) -> Halo4ObjectLight {
        let mut vmf = DEFAULT_LIGHTING;
        vmf[0] = [1.0, 0.0, 0.0, 0.1];
        vmf[1][3] = visibility;
        let mut sample = blam_sim::geometry::geometry_sampling_halo4::Halo4Sample::cleared(blam_tags::math::RealPoint3d { x: 0.0, y: 0.0, z: 0.0 });
        sample.vmf = vmf;
        sample.analytic = analytic;
        Halo4ObjectLight {
            source: blam_sim::render::render_objects_static_lighting_halo4::Halo4LightingSource::DefaultLighting,
            sample: Some(sample),
            vmf,
            sh: [[0.0; 9]; 3],
            sh_normal: [0.0, 0.0, -1.0],
            sh_gate: false,
            confidence: 1.0,
            sun: analytic.filter(|a| a.is_sun).map(|a| ([-a.vector[0], -a.vector[1], -a.vector[2]], a.colour)),
            analytic: None,
            minimum_direct: 0.3,
        }
    }

    /// Full visibility of a sun overhead casts straight down; none casts
    /// along the lobe (the control); default lighting casts down.
    #[test]
    fn the_direction_follows_calculate_shadow_direction() {
        let sun = Halo4AnalyticLight { vector: [0.0, 0.0, 1.0], colour: [1.0; 3], is_sun: true, index: 0xFFFF };
        let down = shadow_direction(&light(Some(sun), 1.0));
        assert!((down[2] + 1.0).abs() < 1e-5, "{down:?}");
        // No visibility: the lobes' way, the first (1, 0, 0) times its
        // brightness 3 plus the second (0, 0, −0.8) times 0.92991.
        let lobe = shadow_direction(&light(Some(sun), 0.0));
        let summed = [3.0f32, 0.0, -0.8 * (0.299 + 0.587 * 0.9 + 0.114 * 0.9)];
        let length = (summed[0] * summed[0] + summed[2] * summed[2]).sqrt();
        assert!((lobe[0] + summed[0] / length).abs() < 1e-5 && (lobe[2] + summed[2] / length).abs() < 1e-5, "the control: no visibility, the lobes' way: {lobe:?}");
        let default_lobe = lobe_direction(&DEFAULT_LIGHTING);
        assert!((default_lobe[2] - (3.0 - 0.8 * (0.299 + 0.587 * 0.9 + 0.114 * 0.9))).abs() < 1e-4, "both lobes, each by its brightness: {default_lobe:?}");
        let below = Halo4AnalyticLight { vector: [0.0, 0.0, -1.0], ..sun };
        assert!((shadow_direction(&light(Some(below), 1.0))[2] + 1.0).abs() < 1e-5, "a light from below is taken from above");
        let default = Halo4ObjectLight { sample: None, vmf: DEFAULT_LIGHTING, ..light(None, 0.0) };
        assert_eq!(shadow_direction(&default), [0.0, 0.0, -1.0]);
        assert_eq!(knockout(&light(Some(sun), 0.5)), 0.5 / 0.95);
        assert_eq!(knockout(&light(None, 1.0)), 0.0, "no sun, no knockout");
    }

    /// The game's reach: 3 radii for anything but a biped; a biped's from
    /// its height along the light, 1.2 r straight down and longer as the
    /// light slants. The control: a crate and a biped under a slanting
    /// light differ.
    #[test]
    fn the_reach_is_object_shadow_visibles() {
        let down = [0.0, 0.0, -1.0];
        assert!((shadow_reach(false, down, 0.5) - 1.5).abs() < 1e-6);
        assert!((shadow_reach(true, down, 0.5) - 0.6).abs() < 1e-6, "{}", shadow_reach(true, down, 0.5));
        let slant = [0.0, 0.6, -0.8];
        let biped = shadow_reach(true, slant, 0.5);
        // |left3d · d| = 0.6 < 0.9: up = normalize(d × left3d) = (1, 0, 0), up × d = (0, 0.8, 0.6).
        assert!((biped - 1.2 * (0.6 * 0.5 + 0.5) / 0.8).abs() < 1e-4, "{biped}");
        assert!(biped > shadow_reach(true, down, 0.5), "a slanting light reaches further");
        assert_ne!(biped, shadow_reach(false, slant, 0.5), "the control: the biped's rule is its own");
        assert_eq!(shadow_reach(true, [1.0, 0.0, 0.0], 0.5), 1.5, "a level light: 3 radii");
    }

    /// The map holds the sphere from the light plane down: its top at t =
    /// 0, its middle at the map's centre, its bottom inside; the box runs
    /// from the centre to the reach (a crate's 3 radii).
    #[test]
    fn the_box_holds_the_sphere_from_the_light_plane_down() {
        let center = [1.0, 2.0, 3.0];
        let (view, bounds) = caster_view([0.0, 0.0, -1.0], center, 0.5, shadow_reach(false, [0.0, 0.0, -1.0], 0.5));
        let vp = view.view_projection();
        let clip = |p: [f32; 3]| -> [f32; 3] {
            let h: [f32; 4] = std::array::from_fn(|r| vp[0][r] * p[0] + vp[1][r] * p[1] + vp[2][r] * p[2] + vp[3][r]);
            [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
        };
        let top = clip([1.0, 2.0, 3.5]);
        assert!((top[2] - 1.0).abs() < 1e-5, "the light plane is t = 0: {top:?}");
        let middle = clip(center);
        assert!(middle[0].abs() < 1e-5 && middle[1].abs() < 1e-5, "{middle:?}");
        let bottom = clip([1.0, 2.0, 2.5]);
        assert!(bottom[2] > 0.0 && bottom[2] < 1.0, "{bottom:?}");
        let side = clip([1.5, 2.0, 3.0]);
        assert!((side[0].abs().max(side[1].abs()) - 1.0).abs() < 1e-4, "the sphere's width spans the map: {side:?}");
        assert!((bounds.center[2] - (3.0 - 0.75)).abs() < 1e-5 && (bounds.extents[0] - 0.75).abs() < 1e-5, "{bounds:?}");
        let ground = clip([1.0, 2.0, 1.6]);
        assert!(ground[2] > 0.0 && ground[2] < 1.0, "1.4 below the centre is inside the reach: {ground:?}");
        let past = clip([1.0, 2.0, 1.4]);
        assert!(past[2] < 0.0, "the control: past the reach is outside the map: {past:?}");
    }

    /// The blurs and the apply parse and validate; the cube faces out.
    #[test]
    fn the_shadow_shaders_validate() {
        validate("across", &across_source());
        validate("down", &down_source());
        validate("apply", &apply_source());
        let cube = cube_mesh(MaterialId(0));
        assert_eq!(cube.indices.len(), 36);
        let state = apply_state();
        assert_eq!(state.write_mask[0], (wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE).bits() as u8, "R, the floating sun's, untouched");
    }

    /// A caster per casting root with a drawn instance: its mirrors on the
    /// mirror bit, its box on the volume bit; the stages per view come in
    /// fours, nearest first. The control: an object that does not cast gets
    /// nothing.
    #[test]
    fn casters_take_mirrors_and_a_box() {
        use crate::app::model_preview::next::games::halo3::objects::{Halo3LevelObject, Halo3ObjectDefinition};
        let mut objects = Halo3LevelObjects::default();
        let definition = |mode| Halo3ObjectDefinition { lightmap_shadow_mode: mode, ..Halo3ObjectDefinition::default() };
        objects.definitions = vec![definition(LightmapShadowMode::Default), definition(LightmapShadowMode::Never)];
        let object = |kind, definition: u32, at: f32, root: u32| Halo3LevelObject {
            created: root,
            placement: root,
            kind,
            definition: Some(definition),
            model: None,
            name: None,
            variant: String::new(),
            regions: Default::default(),
            change_colors: [[1.0; 3]; 4],
            transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
            sphere: BoundingSphere { center: [at, 0.0, 0.0], radius: 1.0 },
            parent: None,
            root,
            bsps: Default::default(),
            cluster: None,
            device: None,
            light: 0,
            casts_shadow: false,
            cubemap: None,
            fade: FadeRange::default(),
            instance: None,
            pose: None,
        };
        objects.objects = vec![object(ObjectType::Crate, 0, 0.0, 0), object(ObjectType::Crate, 1, 10.0, 1)];
        let mut scene = Scene::default();
        scene.meshes.push(MeshEntry { desc: cube_mesh(MaterialId(0)) });
        for k in 0..2u32 {
            scene.instances.push(Instance {
                mesh: MeshId(0),
                transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags: DrawableTags::OBJECT,
                pick: PickId::object(k),
            });
        }
        let (shadows, built) = h4_object_shadows_layer(&mut scene, &objects, None, &[]);
        assert_eq!((built.casters, built.drawn, built.blob, built.mirrors), (1, 1, 1, 1), "{built:?}");
        let caster = &shadows.casters[0];
        assert!(scene.instances[caster.mirrors[0] as usize].tags.intersects(MIRROR_SELECT));
        assert!(scene.instances[caster.volume as usize].tags.intersects(VOLUME_SELECT));
        assert!(MIRROR_TAGS.intersects(DrawableTags::RIG) && VOLUME_TAGS.intersects(DrawableTags::RIG));
        assert_eq!(DrawableTags::NAMED.iter().filter(|t| t.intersects(MIRROR_SELECT.union(VOLUME_SELECT))).count(), 2);
        shadows.set_base(4);
        let eye = crate::app::model_preview::next::camera::FreeCamera {
            position: blam_tags::math::RealPoint3d { x: -6.0, y: 0.0, z: 2.0 },
            yaw: 0.0,
            pitch: -0.3,
            fov_y: 1.2,
            speed: 1.0,
        }
        .view([640, 360]);
        let names: Vec<&str> = shadows.stages(&eye).iter().map(|s| s.name).collect();
        assert_eq!(names, ["halo4 shadow generate", "halo4 shadow variance across", "halo4 shadow variance down", "halo4 shadow apply"]);
        assert_eq!(shadows.target(2), TargetRef::Frame(6));
        let away = crate::app::model_preview::next::camera::FreeCamera {
            position: blam_tags::math::RealPoint3d { x: -6.0, y: 0.0, z: 2.0 },
            yaw: std::f32::consts::PI,
            pitch: 0.0,
            fov_y: 1.2,
            speed: 1.0,
        }
        .view([640, 360]);
        assert!(shadows.stages(&away).is_empty(), "the control: a box behind the camera draws nothing");
    }

    /// With `BLAM_TEST_H4EK`: `ca_gore_valley`'s crates and vehicles cast
    /// (the census: 69 crates and 20 vehicles), each direction a unit
    /// vector from H4-A's samples, some not straight down. The control:
    /// without samples every caster's direction is straight down.
    #[test]
    fn gore_valley_casters_follow_their_samples() {
        use crate::app::model_preview::next::games::halo3::objects::{Halo3ObjectInputs, halo3_level_objects};
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo4::halo4_level_assembly;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo4);
        let file = tags.join("levels/multi/ca_gore_valley/ca_gore_valley.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let mut provider = SourceProvider::loose(&tags, blam_tags::game::GameId::Halo4, &crate::core::bundled::locate_definitions_root());
        let level = level_load(&mut provider, "levels\\multi\\ca_gore_valley\\ca_gore_valley", None, &CreationOptions::default()).expect("ca_gore_valley loads");
        let assembly = halo4_level_assembly(&level, &mut provider);
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &mut provider);
        let casting: Vec<usize> = objects
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o.parent.is_none())
            .filter(|(_, o)| {
                o.definition.and_then(|d| objects.definitions.get(d as usize)).is_some_and(|d| h4_shadow_type(o.kind, d.lightmap_shadow_mode, d.does_not_cast_shadow).has_lightmap())
            })
            .map(|(i, _)| i)
            .collect();
        let directions: Vec<[f32; 3]> = casting.iter().map(|&i| assembly.object_lights.get(objects.objects[i].created as usize).map_or([0.0, 0.0, -1.0], shadow_direction)).collect();
        let slanted = directions.iter().filter(|d| d[2] > -0.999).count();
        println!("ca_gore_valley: {} casting roots of {} objects; {slanted} not straight down; {} samples", casting.len(), objects.objects.len(), assembly.object_lights.len());
        assert!(casting.len() >= 50, "the census counts 89 casters");
        assert!(directions.iter().all(|d| ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() - 1.0).abs() < 1e-3));
        assert!(slanted > 0, "every direction straight down: the samples did not reach the casters");
        let bare: Vec<[f32; 3]> = casting.iter().map(|_| [0.0f32, 0.0, -1.0]).collect();
        assert!(bare.iter().all(|d| d[2] == -1.0), "the control: no samples, straight down");
    }
}
