//! Distortion on the wgpu renderer (package W3): the distortion target, the
//! stage that adds distortion particles' displacement into it, and the
//! stages that bend the picture by it, as functions any game frame adds.
//!
//! The game (Ares, MCC 2014 addresses; the kit's own
//! `shaders/displacement_hlsl` and `particle_render_hlsl` sources):
//! - **Which particles.** `c_particle_system::calculate_pass` (`0x180489550`)
//!   sends a system whose particle has `distortion active` to
//!   `_effect_pass_distortion`; the emitter's submit then sets
//!   `c_render_globals::set_distortion_visible(true)`. A distortion particle
//!   is one whose shader's `specialized_rendering` is not `none`
//!   (`IS_DISTORTION_PARTICLE`); its pixel shader writes its displacement,
//!   not colour (`compute_normalized_distortion`, the particle program's
//!   distortion branch in [`super::shader`]). Its material answers
//!   [`DISTORTION_ENTRY`] ([`super::material`]).
//! - **Accumulate.** `c_player_view::submit_distortions` (`0x18068B5F0`),
//!   right after `render_albedo`, renders `_effect_pass_distortion` through
//!   `generate_distortions` (`0x18068B810`: `c_transparency_renderer::render`)
//!   after `c_rasterizer::setup_targets_distortion` (`0x180671240`): no depth
//!   target and the z test off, render target 0 `_surface_distortion`
//!   (`DXGI_FORMAT_R16G16_FLOAT`, half the screen each way:
//!   `rasterizer_render_targets.cpp`'s table), cleared to `0x00808000`
//!   (red and green `0x80`), viewport and scissor the window's pixel bounds
//!   halved. Displacements add into it ([`distortion_state`]: the target holds
//!   the rest value plus the sum, which only an add keeps; the GL preview
//!   draws them `ONE, ONE` too). [`distortion_stage`] is that stage at the
//!   frame's size; [`half_distortion_stage`] draws it into the game's half
//!   viewport.
//! - **Apply.** `c_player_view::apply_distortions` (`0x18068B8B0`), after
//!   `render_transparents` and before the lens flares, when a distortion was
//!   drawn: `stretch_rect(_surface_accum_LDR, _surface_post_LDR)`, then
//!   `c_rasterizer::draw_full_window_displacement` (`0x18069B670`): opaque,
//!   z off, the distortion (sampler 0) and `post_LDR` (sampler 1) both
//!   bilinear and clamped, into the accumulation (`LDR_ONLY`: the colour
//!   target alone, not the dark one). `displacement.hlsl`'s `default_ps`:
//!   `displacement = 0.5 × 2 × max_displacement × screen_constants.zw ×
//!   (sample − 0x80 / 0xff)` (the screenshot scales are 1 outside a tiled
//!   screenshot), `clip(dot > 0)`, `colour = sample(ldr, texcoord +
//!   displacement)`. [`apply_stages`] is the copy and that pass.
//!
//! Choices a reader should know:
//! - The rest value. `0x80 / 0xff` "is the exact 0 displacement for 16-bit.
//!   Need to get it exact for the clip to work." A float target stores the
//!   clear as the nearest half float, `257 / 512` ([`DISTORTION_REST`]); the
//!   apply subtracts that, so an untouched pixel is exactly zero and is
//!   clipped, as the comment intends (subtracting `128 / 255` itself would
//!   leave `7.7e-6` everywhere and shift the whole picture by a hundredth of
//!   a pixel: `[inferred]` what MCC's PC float target does; not measured).
//! - Bilinear reads are four loads and a lerp in the apply program (a
//!   full-screen stage's inputs are unfilterable), each texel less the rest
//!   first, so a field at rest interpolates to exactly zero.
//! - The targets keep OpenGL's rows (finding 7): the game's texture `v`
//!   runs down the frame, these up, so the apply reads `v − displacement.y`.
//! - Motion blur shares `draw_full_window_displacement`; a still camera has
//!   none (`apply_distortions` turns it off once the camera has not moved).
//!   The HUD's turbulence (`chud_apply_distortion`) is the HUD's, not the
//!   level's.
//!
//! Halo 2's frame distortion (`effect_shader_alphablend_distortion`) is not
//! this pass: it reads a copy of the frame where it draws, as colour. The
//! frame makes the copy before its particles ([`frame_copy_stage`]; the game
//! copies before each such draw, `sub_915630`, the GL preview's
//! `copy_frame`) and attaches its particles with
//! [`EffectsLayer::attach_reading`](super::layer::EffectsLayer::attach_reading).

use std::sync::{Arc, LazyLock};

use super::layer::PARTICLES;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::BlendKey;
use blam_render::rasterizer::CompareKey;
use blam_render::rasterizer::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetDesc;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;

/// The entry point distortion particles answer.
pub const DISTORTION_ENTRY: EntryName = EntryName("fx_distortion");

/// `_surface_distortion`'s format, `DXGI_FORMAT_R16G16_FLOAT`.
pub const DISTORTION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;

/// The distortion target at rest: `setup_targets_distortion`'s clear
/// `0x00808000` (`0x80 / 0xff` in red and green) as the half-float target
/// stores it (module doc).
pub const DISTORTION_REST: f32 = 257.0 / 512.0;

/// How much of the frame the distortion target is drawn at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistortionResolution {
    /// The frame's own size: one displacement a pixel.
    Full,
    /// The game's: half the frame each way (`submit_distortions`' halved
    /// pixel bounds), read back bilinear across the frame.
    Half,
}

impl DistortionResolution {
    /// The share of the distortion target, each way, the stage draws into.
    pub fn span(self) -> f32 {
        match self {
            Self::Full => 1.0,
            Self::Half => 0.5,
        }
    }
}

/// The distortion target a frame adds to its own (its size the frame's).
pub fn distortion_target() -> TargetDesc {
    TargetDesc { name: "fx distortion", format: DISTORTION_FORMAT, size: None }
}

/// A distortion particle's draw state: added into the target, no depth test
/// or write (`setup_targets_distortion(.., false)`), both faces.
pub fn distortion_state() -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: add, alpha: add })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    }
}

/// How Halo 2's frame distortion samples the copy of the frame: linear and
/// clamped (the GL preview's `copy_frame` target, `Sampling::LINEAR_CLAMPED`).
pub fn frame_copy_sampler() -> SamplerState {
    SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] }
}

/// The game's distortion viewport in a frame of `size`: its pixel bounds
/// halved, from the corner.
pub fn half_viewport(size: [u32; 2]) -> [u32; 4] {
    [0, 0, (size[0] / 2).max(1), (size[1] / 2).max(1)]
}

/// The accumulate stage at the frame's size, from the frame's view and
/// visible set: the particles' distortion entry added into `distortion`,
/// cleared to [`DISTORTION_REST`] first, no depth attached.
pub fn distortion_stage(distortion: TargetRef) -> StageDesc {
    StageDesc {
        name: "fx distortion",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![distortion], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([f64::from(DISTORTION_REST), f64::from(DISTORTION_REST), 0.0, 0.0]), depth: None, stencil: None }),
        select: Select { tags: PARTICLES, pass: PassFilter::Transparent },
        entry: DISTORTION_ENTRY,
        order: DrawOrder::BackToFront,
        ..StageDesc::default()
    }
}

/// The accumulate stage as the game draws it: into the top-left half of
/// `distortion` each way ([`half_viewport`] of `view`'s size), from `view`
/// at that size (the particle program scales its pixel back to the depth's
/// for the soft fade), drawing `visible` (`None`: the frame's visible set).
/// Pair it with [`apply_stages`] at [`DistortionResolution::Half`].
pub fn half_distortion_stage(distortion: TargetRef, view: &View, visible: Option<VisibleSet>) -> StageDesc {
    let viewport = half_viewport(view.size);
    let half = View { size: [viewport[2], viewport[3]], ..*view };
    StageDesc { view: Some(Arc::new(StageView { view: half, visible, viewport: Some(viewport) })), ..distortion_stage(distortion) }
}

/// The targets the apply reads and writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DistortionTargets {
    /// The colour bent (`_surface_accum_LDR`: Halo 3's lit colour target).
    pub color: TargetRef,
    /// A target of `color`'s format and size the colour is copied into
    /// (`_surface_post_LDR`).
    pub copy: TargetRef,
    /// The distortion target ([`distortion_target`]).
    pub distortion: TargetRef,
}

/// `apply_distortions`: the colour copied (`stretch_rect`), then the
/// displacement pass reading the distortion target (drawn at `resolution`)
/// and the copy, writing the colour where a displacement is not zero.
/// The apply program ([`apply_shader`] at `resolution`) must be in the
/// frame's shaders ([`distortion_shaders`]).
pub fn apply_stages(targets: &DistortionTargets, resolution: DistortionResolution) -> [StageDesc; 2] {
    [
        StageDesc {
            name: "fx distortion copy",
            kind: StageKind::Copy { from: targets.color.index(), to: targets.copy.index() },
            ..StageDesc::default()
        },
        StageDesc {
            name: "fx distortion apply",
            kind: StageKind::FullScreen(apply_shader(resolution).id()),
            targets: TargetSet { color: vec![targets.color], depth: None, inputs: vec![targets.distortion, targets.copy] },
            entry: EntryName("fx_distortion_apply"),
            ..StageDesc::default()
        },
    ]
}

/// Halo 2's copy of the frame before its particles (`GLOBAL particle
/// distortion`): `from` into `to`, a target of its format and size.
pub fn frame_copy_stage(from: TargetRef, to: TargetRef) -> StageDesc {
    StageDesc { name: "fx frame copy", kind: StageKind::Copy { from: from.index(), to: to.index() }, ..StageDesc::default() }
}

/// The apply program (`displacement.hlsl`'s `default_ps`), its rest value
/// and the share of the distortion target drawn written in.
const APPLY_WGSL: &str = r#"
@group(0) @binding(0) var displacement_map: texture_2d<f32>;
@group(0) @binding(1) var scene_copy: texture_2d<f32>;

// `distortion_offset` as the half-float target holds it.
const REST: f32 = $REST;
// The share of the distortion target the distortion stage drew into.
const SPAN: f32 = $SPAN;

// One texel of `map`'s top-left `extent`, clamped inside it, less `rest`.
fn texel(map: texture_2d<f32>, at: vec2<i32>, extent: vec2<i32>, rest: vec4<f32>) -> vec4<f32> {
    return textureLoad(map, clamp(at, vec2<i32>(0), extent - vec2<i32>(1)), 0) - rest;
}

// A bilinear, clamped read of `map`'s top-left `extent` texels at `uv`
// (0..1 across them), each texel less `rest` first, so a field at rest
// reads exactly zero.
fn bilinear(map: texture_2d<f32>, uv: vec2<f32>, extent: vec2<i32>, rest: vec4<f32>) -> vec4<f32> {
    let p = uv * vec2<f32>(extent) - vec2<f32>(0.5);
    let base = floor(p);
    let f = p - base;
    let i = vec2<i32>(base);
    let a = texel(map, i, extent, rest);
    let b = texel(map, i + vec2<i32>(1, 0), extent, rest);
    let c = texel(map, i + vec2<i32>(0, 1), extent, rest);
    let d = texel(map, i + vec2<i32>(1, 1), extent, rest);
    return mix(mix(a, b, vec4<f32>(f.x)), mix(c, d, vec4<f32>(f.x)), vec4<f32>(f.y));
}

@fragment
fn fs_distortion_apply(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let full = vec2<i32>(textureDimensions(scene_copy));
    let uv = frag.xy / vec2<f32>(full);
    let drawn = max(vec2<i32>(vec2<f32>(textureDimensions(displacement_map)) * SPAN), vec2<i32>(1));
    // `0.5 × 2 × max_displacement × screen_constants.zw × (sample − offset)`,
    // the screenshot scales 1.
    let displacement = bilinear(displacement_map, uv, drawn, vec4<f32>(REST, REST, 0.0, 0.0)).xy;
    if (dot(displacement, displacement) <= 0.0) {
        discard;
    }
    // The game's v runs down the frame, these rows up.
    return bilinear(scene_copy, uv + vec2<f32>(displacement.x, -displacement.y), full, vec4<f32>(0.0));
}
"#;

/// The apply program's source for `resolution`.
pub fn apply_wgsl(resolution: DistortionResolution) -> String {
    APPLY_WGSL.replace("$REST", &format!("{DISTORTION_REST:?}")).replace("$SPAN", &format!("{:?}", resolution.span()))
}

static SOURCES: LazyLock<[Arc<str>; 2]> =
    LazyLock::new(|| [Arc::from(apply_wgsl(DistortionResolution::Full)), Arc::from(apply_wgsl(DistortionResolution::Half))]);

/// The apply program's fragment stage for `resolution`.
pub fn apply_shader(resolution: DistortionResolution) -> ShaderStage {
    let source = match resolution {
        DistortionResolution::Full => SOURCES[0].clone(),
        DistortionResolution::Half => SOURCES[1].clone(),
    };
    ShaderStage { label: "fx distortion apply", source: StageSource::Wgsl(source), entry: "fs_distortion_apply".to_owned() }
}

/// Both apply programs, for a frame's shaders.
pub fn distortion_shaders() -> Vec<ShaderStage> {
    vec![apply_shader(DistortionResolution::Full), apply_shader(DistortionResolution::Half)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::bitmaps::bitmap_images::Image;
    use blam_sim::bitmaps::bitmap_images::ImageTexels;
    use blam_sim::render::render_blend::Gen3Blend;
    use blam_sim::bitmaps::bitmap_texels::TextureImage;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use crate::app::model_preview::next::effects::layer::{add_part, particle_stage, placeholder_mesh};
    use crate::app::model_preview::next::effects::material::{CornerFeed, MaterialFeed, ParticleMaterial};
    use crate::app::model_preview::next::effects::shader::{DISTORTION_PC_RANGE, pack_corners, screen_constants};
    use blam_sim::render::render_view::view_frame_of;
    use blam_tags::math::half_to_f32;
    use blam_sim::math::bounds::Aabb;
    use blam_render::render_methods::render_method_submit::StorageData;
    use blam_render::render_methods::render_method_submit::MaterialEntry;
    use blam_render::render_methods::render_method_submit::MaterialId;
    use blam_render::render::render_scene::Scene;
    use blam_render::render_methods::render_method_submit::VertexKind;
    use blam_render::render::FrameDesc;
    use blam_render::render::render_stages::TargetFormats;
    use blam_render::render::render::plan_frame;
    use blam_sim::effects::particles::ParticleCorner;
    use blam_sim::effects::particles::SpriteShader;
    use blam_tags::math::RealPoint3d;

    /// Both apply programs validate in naga with their constants written in.
    #[test]
    fn the_apply_programs_validate() {
        for resolution in [DistortionResolution::Full, DistortionResolution::Half] {
            let source = apply_wgsl(resolution);
            assert!(!source.contains('$'), "every constant is written in");
            let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{e:?}"));
        }
        assert!(apply_wgsl(DistortionResolution::Half).contains("SPAN: f32 = 0.5;"));
        assert_ne!(apply_shader(DistortionResolution::Full).id(), apply_shader(DistortionResolution::Half).id());
    }

    /// The rest value is `0x80 / 0xff` rounded to the nearest half float
    /// (the step is `2^-11` in 0.5..1); `128 / 255` itself is not what the
    /// target holds (the control: subtracting it would not cancel).
    #[test]
    fn the_rest_value_is_the_clear_as_a_half_float() {
        let clear = 128.0f64 / 255.0;
        let step = 2f64.powi(-11);
        let stored = 0.5 + ((clear - 0.5) / step).round() * step;
        assert_eq!(f64::from(DISTORTION_REST), stored);
        assert_ne!(f64::from(DISTORTION_REST), clear);
        // Half-float bits 0x3804: 0.5 plus four steps.
        assert_eq!(half_to_f32(0x3804), DISTORTION_REST);
    }

    /// The stages are the game's: the accumulate draws only the particles'
    /// distortion entry into the distortion target alone, cleared to rest,
    /// no depth; the half stage draws into the halved viewport from the view
    /// at that size; the apply copies the colour then reads the distortion
    /// and the copy into the colour.
    #[test]
    fn the_stages_follow_the_game() {
        let target = TargetRef::Frame(9);
        let stage = distortion_stage(target);
        assert_eq!(stage.targets, TargetSet { color: vec![target], depth: None, inputs: Vec::new() });
        let rest = f64::from(DISTORTION_REST);
        assert_eq!(stage.clear.and_then(|c| c.color), Some([rest, rest, 0.0, 0.0]));
        assert_eq!((stage.select.tags, stage.select.pass, stage.entry), (PARTICLES, PassFilter::Transparent, DISTORTION_ENTRY));
        assert!(stage.view.is_none());
        let view = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 1.0, speed: 1.0 }.view([641, 361]);
        let half = half_distortion_stage(target, &view, None);
        let own = half.view.as_ref().expect("its own view");
        assert_eq!(own.viewport, Some([0, 0, 320, 180]));
        assert_eq!(own.view.size, [320, 180]);
        assert_eq!(own.view.view_projection(), view.view_projection(), "the same camera");
        let targets = DistortionTargets { color: TargetRef::Hdr, copy: TargetRef::Frame(6), distortion: target };
        let [copy, apply] = apply_stages(&targets, DistortionResolution::Half);
        assert!(matches!(copy.kind, StageKind::Copy { from: 0, to } if to == TargetRef::Frame(6).index()));
        assert!(matches!(apply.kind, StageKind::FullScreen(id) if id == apply_shader(DistortionResolution::Half).id()));
        assert_eq!(apply.targets.inputs, vec![target, TargetRef::Frame(6)]);
        assert_eq!(apply.targets.color, vec![TargetRef::Hdr]);
        let state = distortion_state();
        assert_eq!(state.blend[0].state().map(|b| (b.color.src_factor, b.color.dst_factor)), Some((wgpu::BlendFactor::One, wgpu::BlendFactor::One)));
    }

    /// A fixed list of corners for every part and view.
    struct Fixed(Vec<u8>);

    impl CornerFeed for Fixed {
        fn corners(&self, part: usize, view: &View) -> StorageData {
            let _ = (part, view);
            StorageData::new(Arc::from(self.0.clone()))
        }
    }

    /// A one-texel unsigned map of `texel`'s red and green. MCC's DX11
    /// particle program reads an unsigned map as sampled, `0..1` (no
    /// `× 255/127 − 128/127`: that is its DX9 build's): `(255, 0)` pushes
    /// along `u` alone.
    fn unsigned_map(texel: [u8; 2]) -> (Arc<Image>, ImageTexels, Option<Arc<[Image]>>) {
        let rgba = vec![texel[0], texel[1], 0, 255];
        let image = TextureImage { rgba: Arc::new(rgba.into()), width: 1, height: 1, repeat_x: true, repeat_y: true, scale: [1.0; 2] };
        (Arc::new(Image::Flat(image)), ImageTexels::Linear, None)
    }

    /// A look that distorts by `scale` (or draws colour with `None`) by the
    /// unsigned map `texel`.
    fn look_of(scale: Option<f32>, texel: [u8; 2]) -> SpriteShader {
        let mut look = SpriteShader::plain(Gen3Blend::Additive);
        look.distortion = scale;
        look.base_map = Some(unsigned_map(texel));
        look
    }

    /// A look pushing along `u` by `scale` ([`look_of`] `(255, 0)`).
    fn look(scale: Option<f32>) -> SpriteShader {
        look_of(scale, [255, 0])
    }

    /// A one-unit square facing `view`, `distance` ahead, its sides the
    /// camera's right and up at one unit (the distortion's lean).
    fn facing_square(view: &View, distance: f32) -> Vec<ParticleCorner> {
        let frame = view_frame_of(view);
        let at = |u: f32, v: f32| -> ParticleCorner {
            let place = std::array::from_fn(|k| frame.eye[k] + frame.forward[k] * distance + frame.right[k] * (u - 0.5) + frame.up[k] * (v - 0.5));
            ParticleCorner { place, sprite: [u, 1.0 - v], billboard: [u, 1.0 - v], color: [1.0; 4], lean: [frame.right, frame.up], ..ParticleCorner::default() }
        };
        vec![at(0.0, 0.0), at(1.0, 0.0), at(1.0, 1.0), at(0.0, 0.0), at(1.0, 1.0), at(0.0, 1.0)]
    }

    /// A scene of one particle part of `look`'s material drawing `corners`.
    fn one_part(look: SpriteShader, corners: &[ParticleCorner]) -> Scene {
        let mut scene = Scene::default();
        let fed = MaterialFeed { feed: Arc::new(Fixed(pack_corners(corners))), part: 0, sort_offset: 0.0 };
        scene.materials.push(MaterialEntry { passes: Arc::new(ParticleMaterial::new(Arc::new(look), [[0.0; 4]; 10], 0.0, None, fed)) });
        let centre = corners.first().map_or([0.0; 3], |c| c.place);
        let bounds = Aabb::from_points(corners.iter().map(|c| c.place));
        add_part(&mut scene, placeholder_mesh(12, MaterialId(0), centre, bounds), None);
        scene
    }

    /// The distortion stage draws a distortion part and the particle stage
    /// does not; a colour part the other way about.
    #[test]
    fn the_distortion_stage_draws_only_distortions() {
        let view = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 1.0, speed: 1.0 }.view([320, 240]);
        let corners = facing_square(&view, 4.0);
        let desc = FrameDesc { targets: vec![distortion_target()], stages: vec![distortion_stage(TargetRef::Frame(0)), particle_stage(TargetRef::Hdr, TargetRef::Depth)], shaders: Vec::new() };
        let vis = VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() };
        let counts = |scene: &Scene| {
            let plan = plan_frame(&desc, scene, &vis, &view, &TargetFormats::scene(&desc));
            (plan.stages[0].batches.len(), plan.stages[1].batches.len())
        };
        let bends = one_part(look(Some(2.0)), &corners);
        assert!(bends.materials[0].passes.pass(DISTORTION_ENTRY, VertexKind::World).is_some());
        assert_eq!(counts(&bends), (1, 0), "a distortion: the distortion stage only");
        assert_eq!(counts(&one_part(look(None), &corners)), (0, 1), "colour: the particle stage only");
    }

    /// **GPU gate**: a distortion particle bends a synthetic picture. The
    /// picture holds each pixel's own place (red its x, green its y); a
    /// square pushing along `u` (`distortion_scale` 4, one unit across, four
    /// ahead) moves what the pixels at its centre show by the game's amount,
    /// `scale × side × screen_constants.z / depth × 1024 / 32767` pixels to
    /// the right (6.9 here) and none up or down; pixels away from it are
    /// untouched. The game's half-size target gives the same move. The map
    /// is unsigned `(255, 0)`, read as MCC's DX11 program reads it, `(1, 0)`
    /// (F16-DISTORT: the DX9 unpack Baboon used read it `(1, −1.008)` and
    /// moved it up too). Controls that must disagree: `distortion_scale` 0
    /// moves nothing (the target stays at rest and every pixel is clipped),
    /// nor does an unsigned map of 0 (the unpack read it `−1.008` each way,
    /// a full push: Avalanche's `distortion_exhaust` on its mostly-black
    /// `force_arc` drew the second rock pillar so).
    #[test]
    fn a_distortion_bends_a_synthetic_picture() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot_into;
        use blam_render::render::run_frame;
        const SIZE: [u32; 2] = [320, 240];
        const DISTANCE: f32 = 4.0;
        const SCALE: f32 = 4.0;
        let Some(gpu) = device::gpu_for("a_distortion_bends_a_synthetic_picture") else {
            return;
        };
        let view = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 1.0, speed: 1.0 }.view(SIZE);
        let ramp = ShaderStage {
            label: "test ramp",
            source: StageSource::Wgsl(Arc::from(
                "@fragment\nfn fs_ramp(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {\n    return vec4<f32>(frag.x, frag.y, 0.25, 1.0);\n}\n",
            )),
            entry: "fs_ramp".to_owned(),
        };
        let ramp_stage = StageDesc {
            name: "ramp",
            kind: StageKind::FullScreen(ramp.id()),
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: None, inputs: Vec::new() },
            ..StageDesc::default()
        };
        let (distortion, copy) = (TargetRef::Frame(0), TargetRef::Frame(1));
        let frame_targets = vec![distortion_target(), TargetDesc { name: "copy", format: wgpu::TextureFormat::Rgba16Float, size: None }];
        let targets = DistortionTargets { color: TargetRef::Hdr, copy, distortion };
        let frame = |resolution: Option<DistortionResolution>| {
            let mut stages = vec![ramp_stage.clone()];
            if let Some(resolution) = resolution {
                stages.push(match resolution {
                    DistortionResolution::Full => distortion_stage(distortion),
                    DistortionResolution::Half => half_distortion_stage(distortion, &view, None),
                });
                stages.extend(apply_stages(&targets, resolution));
            }
            let mut shaders = vec![ramp.clone()];
            shaders.extend(distortion_shaders());
            FrameDesc { targets: frame_targets.clone(), stages, shaders }
        };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let vis = VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() };
        let corners = facing_square(&view, DISTANCE);
        let mut draw = |scene: &Scene, desc: &FrameDesc| -> Vec<u16> {
            let out = SceneTargets::new(gpu, SIZE);
            let mut last = Vec::new();
            for _ in 0..8 {
                let shot = shoot_into(gpu, &out, |encoder| run_frame(gpu, desc, scene, &vis, &mut caches, &view, encoder, &out));
                assert!(shot.stats.errors.is_empty(), "{:?}", shot.stats.errors);
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = shot.hdr;
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last
        };
        let at = |hdr: &[u16], x: usize, y: usize, channel: usize| half_to_f32(hdr[(y * SIZE[0] as usize + x) * 4 + channel]);
        let bending = one_part(look(Some(SCALE)), &corners);
        let still = one_part(look(Some(0.0)), &corners);
        let black = one_part(look_of(Some(SCALE), [0, 0]), &corners);
        let base = draw(&bending, &frame(None));
        let (cx, cy) = (SIZE[0] as usize / 2, SIZE[1] as usize / 2);
        assert!((at(&base, cx, cy, 0) - (cx as f32 + 0.5)).abs() < 0.2, "the ramp holds each pixel's place");
        // The square spans ±(0.5 / 4) × screen_constants.z ≈ ±27 px.
        let [_, _, pixels] = screen_constants(&view);
        let expected = SCALE * 1.0 * pixels / DISTANCE * DISTORTION_PC_RANGE;
        let reach = (0.5 / DISTANCE * pixels).ceil() as usize + 3;
        println!("expected move {expected:.3} px; the square reaches {reach} px from the centre");
        for resolution in [DistortionResolution::Full, DistortionResolution::Half] {
            let bent = draw(&bending, &frame(Some(resolution)));
            let mut moves = Vec::new();
            for (dx, dy) in [(0i32, 0i32), (-6, 3), (5, -4)] {
                let (x, y) = ((cx as i32 + dx) as usize, (cy as i32 + dy) as usize);
                let across = at(&bent, x, y, 0) - at(&base, x, y, 0);
                let along = at(&bent, x, y, 1) - at(&base, x, y, 1);
                moves.push((across, along));
                assert!((across - expected).abs() < 0.5, "{resolution:?}: the centre moves {across:.3} px across, {expected:.3} expected");
                assert!(along.abs() < 0.5, "{resolution:?}: no move up or down ({along:.3})");
            }
            let mut outside = 0;
            for y in 0..SIZE[1] as usize {
                for x in 0..SIZE[0] as usize {
                    let differs = (0..4).any(|c| at(&bent, x, y, c) != at(&base, x, y, c));
                    if differs && (x.abs_diff(cx) > reach || y.abs_diff(cy) > reach) {
                        outside += 1;
                    }
                }
            }
            println!("{resolution:?}: moves {moves:?}; {outside} pixels changed outside the square");
            assert_eq!(outside, 0, "{resolution:?}: nothing away from the square changes");
            // The control: the same square at scale 0 moves nothing.
            let unmoved = draw(&still, &frame(Some(resolution)));
            let changed = base.iter().zip(&unmoved).filter(|(a, b)| a != b).count();
            assert_eq!(changed, 0, "{resolution:?}: distortion scale 0 changes nothing ({changed} channels)");
            let unpushed = draw(&black, &frame(Some(resolution)));
            let changed = base.iter().zip(&unpushed).filter(|(a, b)| a != b).count();
            assert_eq!(changed, 0, "{resolution:?}: an unsigned map of 0 pushes nothing ({changed} channels)");
        }
    }

    /// **Kit + GPU gate**: a Halo 3 level's distortion effect bends the level
    /// picture. Docks places `broiler_steam` (its `distortion_shimmer`
    /// particle), s3d_avalanche `av_haze_small`; the first level whose
    /// effect scenery composes a distortion is drawn from cameras four units
    /// off each such set on four sides and five above (one side can be
    /// behind a wall), aimed at it, with the distortion stages added the way
    /// the compose notes give them (the accumulate before the particles, at
    /// the game's half size, the apply after the transparents). Control that
    /// must disagree: the same stages with nothing to accumulate leave the
    /// picture exactly as without them.
    #[test]
    fn halo3_distortion_bends_the_level_picture() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::SceneTargets;
        use crate::app::model_preview::next::games::halo3::level_frame::SCENE_COPY;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot_into;
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, engine_point, visible_level};
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use blam_render::render::run_frame;
        use crate::core::game::GameId;
        const SIZE: [u32; 2] = [640, 360];
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let levels = ["levels\\dlc\\docks\\docks", "levels\\multi\\s3d_avalanche\\s3d_avalanche"];
        let first = tags.join("levels/dlc/docks/docks.scenario");
        if !first.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &first);
            return;
        }
        let Some(gpu) = device::gpu_for("halo3_distortion_bends_the_level_picture") else {
            return;
        };
        let mut found = None;
        for scenario in levels {
            let request = LevelRequest {
                tags_root: tags.clone(),
                kit_root: None,
                game: GameId::Halo3,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: scenario.to_owned(),
                document: None,
                selection: None,
            };
            let Ok(loaded) = load_level(request) else {
                println!("{scenario}: did not load");
                continue;
            };
            let counts = loaded.scene.halo3.as_ref().and_then(|h| h.frame.effects.as_ref()).map(|e| e.counts);
            println!("{scenario}: effects {counts:?}");
            if counts.is_some_and(|c| c.distortions > 0) {
                found = Some((scenario, loaded));
                break;
            }
        }
        let (scenario, loaded) = found.expect("a Halo 3 level composes a distortion particle");
        let halo3 = loaded.scene.halo3.as_ref().expect("its game frame");
        let effects = halo3.frame.effects.as_ref().expect("its particles");
        let scene = &loaded.scene.scene;
        let bends = |instance: u32| {
            let mesh = &scene.meshes[scene.instances[instance as usize].mesh.0 as usize];
            mesh.desc.parts.iter().any(|part| scene.materials[part.material.0 as usize].passes.pass(DISTORTION_ENTRY, VertexKind::World).is_some())
        };
        let places: Vec<[f32; 3]> = effects.scenery.iter().filter(|(_, list)| list.iter().any(|&i| bends(i))).map(|(place, _)| *place).take(6).collect();
        println!("{scenario}: {} effect scenery sets distort", places.len());
        assert!(!places.is_empty(), "{scenario}: a placed set distorts");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        // 0: without the distortion stages; 1: with them; 2: with them and
        // nothing to accumulate.
        let mut draw = |camera: FlyingCamera, with: u8| -> Vec<u8> {
            let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, true, &mut walk);
            let view = camera.view(SIZE);
            let mut frame: FrameDesc = loaded.scene.frame(DebugColour::Game);
            // Whatever distortion stages the compose already adds are
            // replaced by the test's own.
            frame.stages.retain(|s| !s.name.starts_with("fx distortion"));
            if with > 0 {
                let distortion = TargetRef::Frame(frame.targets.len() as u32);
                frame.targets.push(distortion_target());
                let accumulate = VisibleSet { instances: if with == 1 { effects.drawn(None) } else { Vec::new() }, objects: Vec::new() };
                let transparents = frame.stages.iter().position(|s| s.name == "halo3 transparents").expect("the transparents stage");
                let targets = DistortionTargets { color: TargetRef::Hdr, copy: SCENE_COPY, distortion };
                for (k, stage) in apply_stages(&targets, DistortionResolution::Half).into_iter().enumerate() {
                    frame.stages.insert(transparents + 1 + k, stage);
                }
                let particles = frame.stages.iter().position(|s| s.name == "particles").unwrap_or(transparents);
                frame.stages.insert(particles, half_distortion_stage(distortion, &view, Some(accumulate)));
                frame.shaders.extend(distortion_shaders());
            }
            let out = SceneTargets::new(gpu, SIZE);
            let mut last = Vec::new();
            for _ in 0..12 {
                let shot = shoot_into(gpu, &out, |encoder| run_frame(gpu, &frame, scene, &visible.visible, &mut caches, &view, encoder, &out));
                if with == 1 && !shot.stats.errors.is_empty() {
                    println!("  errors {:?}", shot.stats.errors);
                }
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = shot.ldr;
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last
        };
        let differing = |a: &[u8], b: &[u8]| a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| x != y).count();
        let mut best = 0;
        // Docks' steam stands in its broiler room: a camera from one side
        // can stand behind a wall, where the soft fade (the scene's depth in
        // front of the particle) kills every pixel. Each set is looked at
        // from four sides and from above, aimed at it.
        let offsets: [[f32; 3]; 5] = [[-4.0, 0.0, 1.0], [4.0, 0.0, 1.0], [0.0, -4.0, 1.0], [0.0, 4.0, 1.0], [0.5, 0.0, 5.0]];
        for place in &places {
            for offset in offsets {
                let eye = [place[0] + offset[0], place[1] + offset[1], place[2] + offset[2]];
                let yaw = (-offset[1]).atan2(-offset[0]);
                let pitch = (-offset[2]).atan2(offset[0].hypot(offset[1]));
                let camera = FlyingCamera { position: engine_point(eye), yaw, pitch, fov_y: 1.2, speed: 1.0 };
                let without = draw(camera, 0);
                let with = draw(camera, 1);
                let empty = draw(camera, 2);
                let changed = differing(&with, &without);
                let control = differing(&empty, &without);
                println!("  at {place:?} from {offset:?}: the distortion changes {changed} px; nothing accumulated changes {control} px");
                if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                    let path = std::path::Path::new(&dir).join(format!("level_halo3_distortion_{:.0}_{:.0}_{:.0}_{:.0}.png", place[0], place[1], offset[0], offset[1]));
                    if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                        let _ = image.save(&path);
                    }
                }
                assert_eq!(control, 0, "with nothing accumulated the stages must change nothing ({control} px)");
                best = best.max(changed);
            }
        }
        assert!(best >= 100, "no camera saw the distortion bend the picture (best {best} px)");
    }
}
