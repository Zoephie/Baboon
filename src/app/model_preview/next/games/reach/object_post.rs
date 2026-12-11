//! Reach's object frame after the scene (OF-RE): the camo's bloom source and
//! the frame-end screen blur, as the GL preview's `Gen3State::draw` and
//! `finish_picture` do them, so the GL preview is their pixel oracle.
//!
//! - **The camo's bloom source** (`draw_camo`, `camo_bloom_source`,
//!   `gen3/pipeline/shaders/camo_bloom.frag`): with the bloom and the camo
//!   both on, the GL preview draws the camo a second time, over nothing
//!   (`camo_light`, cleared to 0) under the same state and depth, so that
//!   target holds the light the camo let through from what it hides; the
//!   bloom then takes `max(accumulation − camo light, 0)` as its source
//!   (into `scene_copy`), as the preview's backdrop blooms nowhere else.
//!   Here: [`CAMO_LIGHT`] cleared and the camo's pass drawn into it right
//!   after the camo stage (the same entry, its target the accumulation's
//!   format, so the same pipeline), the source full-screen into
//!   [`BLOOM_SOURCE`] before the bloom chain, and every bloom stage that
//!   read the accumulation reading it instead.
//! - **The blur** (`finish_picture`'s blur, `c_screen_postprocess::
//!   blur_display`, `shaders/blur.frag`, Reach's `Gen3BlurSpace::Encoded`):
//!   when the frame's area screen effects blur (`Gen3ScreenSettings::blur`:
//!   spread and cover), the finished picture is copied (`screen_copy`,
//!   upright) into [`POST_BEHIND`] and a 17 × 17 gaussian of it (weights
//!   `exp(−½|k/4|²)`, taps `k · spread · 8` pixels apart) is blended over
//!   the picture by `cover` (`SRC_ALPHA, ONE_MINUS_SRC_ALPHA`, colour only).
//!   Reach's picture holds the encoded values and the blur works on them
//!   as they are; `behind` is `NEAREST` and wraps (`Sampling::NEAREST`, no
//!   clamp), so a tap reads the texel under it, wrapped, in GL's window rows
//!   (from the bottom: turned here).
//!   The settings are sampled here as the GL frame samples them
//!   (`gen3_screen_settings`, its own onsets).
//!
//! Not ported `[named]`: the frame-end screen shaders
//! (`Gen3ScreenShader::at_frame_end`, each a `shader_screen` material's lit
//! pass over the picture at its alpha): they need a Reach material built
//! for the screen vertex (`notes-of-re.md` has the plan); a frame whose
//! effects carry one says so in [`ReachObjectPost::frame_end_shaders`]. The
//! camo light is not leaned by distortions (the object frame applies none).

use std::sync::{Arc, Mutex, PoisonError};

use super::level_frame::is_bloom_stage;
use super::lights::screen_triangle;
use super::materials::CAMO;
use super::object_frame::ReachObjectScene;
use super::object_sprites::{position, put_target};
use crate::app::model_preview::common::view::camera_view_frame;
use crate::app::model_preview::effects::EffectOnsets;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::gen3::effects::screen::gen3_screen_settings;
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey};
use crate::app::model_preview::next::gpu::{PassState, SamplerState, ShaderId, VertexLayoutId};
use crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM;
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::{
    DrawContext, DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshEntry, MeshId, PassRef, PickId, VertexKind,
};
use crate::app::model_preview::next::stages::{ClearValues, DrawOrder, FrameDesc, PassFilter, Select, StageDesc, StageKind, TargetDesc, TargetRef, TargetSet};

/// The picture copied for the blur (`behind`).
pub const POST_BEHIND: TargetRef = TargetRef::Frame(13);
/// The light the camo let through (`camo_light`).
pub const CAMO_LIGHT: TargetRef = TargetRef::Frame(14);
/// The bloom's source in a frame with camo (`scene_copy`).
pub const BLOOM_SOURCE: TargetRef = TargetRef::Frame(15);
/// The blur's entry, and its triangle's tag (the screen composite's: no
/// other stage asks it for this entry).
pub const BLUR: EntryName = EntryName("reach object blur");
pub const BLUR_TAGS: DrawableTags = DrawableTags::SCREEN;
pub const BLUR_STAGE: &str = "reach object blur";
pub const BLUR_COPY_STAGE: &str = "reach object blur copy";
pub const CAMO_LIGHT_CLEAR_STAGE: &str = "reach object camo light clear";
pub const CAMO_LIGHT_STAGE: &str = "reach object camo light";
pub const BLOOM_SOURCE_STAGE: &str = "reach object camo bloom source";

/// `camo_bloom.frag` in WGSL: the accumulation (input 0) less the camo's
/// light (input 1), not below 0.
pub const BLOOM_SOURCE_WGSL: &str = r#"
@group(0) @binding(0) var input0: texture_2d<f32>;
@group(0) @binding(1) var input1: texture_2d<f32>;

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(frag.xy);
    return max(textureLoad(input0, at, 0) - textureLoad(input1, at, 0), vec4<f32>(0.0));
}
"#;

/// The bloom source's fragment stage.
pub fn bloom_source_shader() -> ShaderStage {
    ShaderStage { label: "reach object camo bloom source", source: StageSource::Wgsl(Arc::from(BLOOM_SOURCE_WGSL)), entry: "fs_main".to_owned() }
}

/// `blur.frag` in WGSL, Reach's encoded space (module doc).
pub const BLUR_WGSL: &str = r#"
struct Draw {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    params: vec4<f32>,
    // xy: the spread, z: the cover.
    blur: vec4<f32>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var behind: texture_2d<f32>;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
};

@vertex
fn vs_blur(@location(0) position: vec3<f32>) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(position.xy, 0.0, 1.0);
    return out;
}

// The texel GL's nearest, wrapping sample at window place `p` (rows from
// the bottom) reads, in this target's rows.
fn texel_at(p: vec2<f32>, size: vec2<i32>) -> vec2<i32> {
    let at = vec2<i32>(floor(p));
    let wrapped = ((at % size) + size) % size;
    return vec2<i32>(wrapped.x, size.y - 1 - wrapped.y);
}

@fragment
fn fs_blur(i: VsOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(behind));
    // `gl_FragCoord` in GL's window rows.
    let frag = vec2<f32>(i.clip.x, f32(size.y) - i.clip.y);
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var y = -8; y <= 8; y++) {
        for (var x = -8; x <= 8; x++) {
            let at = vec2<f32>(f32(x), f32(y)) / 4.0;
            let weight = exp(-0.5 * dot(at, at));
            sum += textureLoad(behind, texel_at(frag + at * draw.blur.xy * 8.0, size), 0).rgb * weight;
            total += weight;
        }
    }
    return vec4<f32>(sum / total, draw.blur.z);
}
"#;

fn blur_stage_source(entry: &str) -> ShaderStage {
    ShaderStage { label: "reach object blur", source: StageSource::Wgsl(Arc::from(BLUR_WGSL)), entry: entry.to_owned() }
}

/// `draw_blur`'s state: `SRC_ALPHA, ONE_MINUS_SRC_ALPHA` into colour (the
/// picture's alpha, its coverage, kept), no depth.
pub fn blur_state() -> PassState {
    let over = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: over, alpha: over })); 4],
        depth_write: false,
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
        ..PassState::default()
    }
}

/// The blur's triangle: this frame's spread and cover.
pub struct ReachBlur {
    values: Mutex<[f32; 4]>,
    layout: VertexLayoutId,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl MaterialPasses for ReachBlur {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == BLUR).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: self.layout, interface: None, state: blur_state() })
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == BLUR { vec![MaterialTexture::frame(POST_BEHIND, SamplerState::point_clamp())] } else { Vec::new() }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = draw;
        if entry != BLUR {
            return Vec::new();
        }
        self.values.lock().unwrap_or_else(PoisonError::into_inner).iter().flat_map(|value| value.to_le_bytes()).collect()
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The post stages a Reach object frame carries.
pub struct ReachObjectPost {
    /// The blur's triangle and instance, for an object with screen effects.
    blur: Option<(Arc<ReachBlur>, u32)>,
    /// Whether the camo's bloom source is drawn (camo and bloom both on).
    camo_bloom: bool,
    onsets: Mutex<EffectOnsets>,
    visible: Mutex<Vec<(u32, f32)>>,
    frame_end: Mutex<usize>,
    pub notes: Vec<String>,
}

impl ReachObjectPost {
    /// The post stages for `frame`'s object in `built`: the blur where it
    /// has screen effects, the camo's bloom source when `camo_bloom` (the
    /// features' camo and bloom both on). None with neither.
    pub(in crate::app::model_preview) fn build(built: &mut ReachObjectScene, frame: &ModelGpuFrame, camo_bloom: bool, notes: &mut Vec<String>) -> Option<Self> {
        let camo_bloom = camo_bloom && built.materials.iter().any(|(_, material)| material.has_camo());
        let blur = (!frame.preview.gen3.screen_effects.is_empty()).then(|| {
            let scene = &mut built.scene;
            let layout = screen_triangle(MaterialId(0)).layout.id();
            let blur = Arc::new(ReachBlur { values: Mutex::new([0.0; 4]), layout, vertex: blur_stage_source("vs_blur"), fragment: blur_stage_source("fs_blur") });
            let material = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: blur.clone() });
            scene.meshes.push(MeshEntry { desc: screen_triangle(material) });
            scene.instances.push(Instance {
                mesh: MeshId(scene.meshes.len() as u32 - 1),
                transform: IDENTITY_TRANSFORM,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags: BLUR_TAGS,
                pick: PickId::NONE,
            });
            (blur, scene.instances.len() as u32 - 1)
        });
        if blur.is_none() && !camo_bloom {
            return None;
        }
        let own = vec![format!("post: blur {}, camo bloom source {camo_bloom}", blur.is_some())];
        notes.extend(own.iter().cloned());
        Some(Self { blur, camo_bloom, onsets: Mutex::new(EffectOnsets::default()), visible: Mutex::new(Vec::new()), frame_end: Mutex::new(0), notes: own })
    }

    /// `frame`'s screen settings sampled (the GL frame's
    /// `gen3_screen_settings`, with onsets of its own), the blur set from
    /// them.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame) {
        let mut visible = Vec::new();
        if let Some((blur, instance)) = &self.blur {
            let mut onsets = self.onsets.lock().unwrap_or_else(PoisonError::into_inner);
            let values = |object: u8| frame.function_values_of_object(object);
            let view = camera_view_frame(&frame.camera);
            let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
            let (screen, shaders) = gen3_screen_settings(&frame.preview.gen3.screen_effects, values, &mut onsets, bones, &view, frame.time);
            *self.frame_end.lock().unwrap_or_else(PoisonError::into_inner) = shaders.iter().filter(|shader| shader.at_frame_end()).count();
            if let Some(([across, down], cover)) = screen.blur() {
                *blur.values.lock().unwrap_or_else(PoisonError::into_inner) = [across, down, cover, 0.0];
                visible.push((*instance, 1.0));
            }
        }
        *self.visible.lock().unwrap_or_else(PoisonError::into_inner) = visible;
    }

    /// What the last bake draws.
    pub fn instances(&self) -> Vec<(u32, f32)> {
        self.visible.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The frame-end screen shaders the last bake's settings carry, which
    /// are not drawn (module doc).
    pub fn frame_end_shaders(&self) -> usize {
        *self.frame_end.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The post stages into `frame` (module doc): the camo light after the
    /// camo, its source before the bloom (whose stages then read it), and
    /// the blur's copy and draw after the composite.
    pub fn insert_stages(&self, frame: &mut FrameDesc) {
        let first_bloom = frame.stages.iter().position(|stage| is_bloom_stage(stage.name));
        if self.camo_bloom
            && let (Some(camo), Some(_)) = (position(frame, "reach object camo"), first_bloom)
        {
            put_target(frame, CAMO_LIGHT, TargetDesc { name: "reach object camo light", format: wgpu::TextureFormat::Rgba16Float, size: None });
            put_target(frame, BLOOM_SOURCE, TargetDesc { name: "reach object camo bloom source", format: wgpu::TextureFormat::Rgba16Float, size: None });
            let camo_stage = frame.stages[camo].clone();
            frame.stages.splice(camo + 1..camo + 1, [camo_light_clear_stage(), camo_light_stage(&camo_stage)]);
            let shader = bloom_source_shader();
            if let Some(at) = frame.stages.iter().position(|stage| is_bloom_stage(stage.name)) {
                frame.stages.insert(at, bloom_source_stage(shader.id()));
            }
            for stage in frame.stages.iter_mut().filter(|stage| is_bloom_stage(stage.name)) {
                for input in &mut stage.targets.inputs {
                    if *input == TargetRef::Hdr {
                        *input = BLOOM_SOURCE;
                    }
                }
            }
            frame.shaders.push(shader);
        }
        if self.blur.is_some()
            && let Some(at) = position(frame, "composite")
        {
            put_target(frame, POST_BEHIND, TargetDesc { name: "reach object blur behind", format: wgpu::TextureFormat::Rgba8Unorm, size: None });
            frame.stages.splice(at + 1..at + 1, [blur_copy_stage(), blur_stage()]);
        }
    }
}

/// [`CAMO_LIGHT`] cleared to nothing.
fn camo_light_clear_stage() -> StageDesc {
    StageDesc {
        name: CAMO_LIGHT_CLEAR_STAGE,
        kind: StageKind::Clear,
        targets: TargetSet { color: vec![CAMO_LIGHT], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
        ..StageDesc::default()
    }
}

/// The camo stage again, into [`CAMO_LIGHT`] over the same depth.
fn camo_light_stage(camo: &StageDesc) -> StageDesc {
    StageDesc {
        name: CAMO_LIGHT_STAGE,
        targets: TargetSet { color: vec![CAMO_LIGHT], depth: camo.targets.depth, inputs: Vec::new() },
        clear: None,
        ..camo.clone()
    }
}

/// The bloom's source, full screen.
fn bloom_source_stage(shader: ShaderId) -> StageDesc {
    StageDesc {
        name: BLOOM_SOURCE_STAGE,
        kind: StageKind::FullScreen(shader),
        targets: TargetSet { color: vec![BLOOM_SOURCE], depth: None, inputs: vec![TargetRef::Hdr, CAMO_LIGHT] },
        select: Select { tags: DrawableTags(0), pass: PassFilter::All },
        ..StageDesc::default()
    }
}

/// `screen_copy`: the picture into [`POST_BEHIND`].
fn blur_copy_stage() -> StageDesc {
    StageDesc { name: BLUR_COPY_STAGE, kind: StageKind::Copy { from: TargetRef::Ldr.index(), to: POST_BEHIND.index() }, ..StageDesc::default() }
}

/// The blur over the picture.
fn blur_stage() -> StageDesc {
    StageDesc {
        name: BLUR_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: Vec::new() },
        select: Select { tags: BLUR_TAGS, pass: PassFilter::All },
        entry: BLUR,
        order: DrawOrder::StateSorted,
        ..StageDesc::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("the WGSL validates");
    }

    #[test]
    fn the_post_programs_validate() {
        validate(BLUR_WGSL);
        validate(BLOOM_SOURCE_WGSL);
    }

    /// The blur kernel's CPU twin: a tap's texel wraps and its rows turn;
    /// over stripes of 0 and 1 a column's blur is the white share of the
    /// kernel (about a half), the GL test's reading of the encoded space.
    #[test]
    fn the_blur_wraps_and_turns_rows_as_gl_reads_them() {
        let texel_at = |p: [f32; 2], size: [i32; 2]| {
            let at = [p[0].floor() as i32, p[1].floor() as i32];
            let wrapped = [at[0].rem_euclid(size[0]), at[1].rem_euclid(size[1])];
            [wrapped[0], size[1] - 1 - wrapped[1]]
        };
        assert_eq!(texel_at([-0.5, 0.5], [32, 4]), [31, 3], "left of the picture wraps to its right; GL's row 0 is our last");
        assert_eq!(texel_at([3.5, 4.5], [32, 4]), [3, 3], "a row past the top wraps to the bottom");
        let stripes = |x: i32| if x % 2 == 0 { 1.0 } else { 0.0 };
        let (mut sum, mut total) = (0.0f32, 0.0f32);
        for y in -8..=8 {
            for x in -8..=8 {
                let at = [x as f32 / 4.0, y as f32 / 4.0];
                let weight = (-0.5 * (at[0] * at[0] + at[1] * at[1])).exp();
                // Spread 0.5: taps a texel apart.
                let texel = texel_at([16.5 + at[0] * 0.5 * 8.0, 2.5 + at[1] * 0.5 * 8.0], [32, 4]);
                sum += stripes(texel[0]) * weight;
                total += weight;
            }
        }
        let share = sum / total;
        assert!((share - 0.5).abs() < 0.05, "{share}");
    }

    /// With camo and bloom: the camo light after the camo, its source before
    /// the bloom, the bloom stages reading it, the composite still reading
    /// the accumulation; with the blur, the copy and the blur after the
    /// composite. The control: without camo bloom the chain reads the
    /// accumulation.
    #[test]
    fn the_post_stages_take_their_places() {
        let stage = |name, inputs: Vec<TargetRef>| StageDesc { name, targets: TargetSet { inputs, ..TargetSet::default() }, ..StageDesc::default() };
        let base = || FrameDesc {
            stages: vec![
                stage("transparents", Vec::new()),
                stage("reach object camo", Vec::new()),
                stage("reach bloom downsample", vec![TargetRef::Hdr]),
                stage("reach bloom curve", vec![TargetRef::Frame(11)]),
                stage("composite", vec![TargetRef::Hdr, TargetRef::Depth]),
            ],
            ..FrameDesc::default()
        };
        let post = |camo_bloom: bool, blur: bool| ReachObjectPost {
            blur: blur.then(|| {
                (Arc::new(ReachBlur { values: Mutex::new([0.0; 4]), layout: screen_triangle(MaterialId(0)).layout.id(), vertex: blur_stage_source("vs_blur"), fragment: blur_stage_source("fs_blur") }), 0)
            }),
            camo_bloom,
            onsets: Mutex::new(EffectOnsets::default()),
            visible: Mutex::new(Vec::new()),
            frame_end: Mutex::new(0),
            notes: Vec::new(),
        };
        let mut frame = base();
        post(true, true).insert_stages(&mut frame);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(
            names,
            ["transparents", "reach object camo", CAMO_LIGHT_CLEAR_STAGE, CAMO_LIGHT_STAGE, BLOOM_SOURCE_STAGE, "reach bloom downsample", "reach bloom curve", "composite", BLUR_COPY_STAGE, BLUR_STAGE]
        );
        let find = |frame: &FrameDesc, name: &str| frame.stages.iter().find(|stage| stage.name == name).cloned().unwrap();
        assert_eq!(find(&frame, "reach bloom downsample").targets.inputs, [BLOOM_SOURCE]);
        assert_eq!(find(&frame, "composite").targets.inputs, [TargetRef::Hdr, TargetRef::Depth]);
        assert_eq!(find(&frame, CAMO_LIGHT_STAGE).targets.color, [CAMO_LIGHT]);
        assert_eq!(frame.shaders.len(), 1);
        let TargetRef::Frame(behind) = POST_BEHIND else { unreachable!() };
        assert_eq!(frame.targets[behind as usize].format, wgpu::TextureFormat::Rgba8Unorm, "the copy needs the picture's format");
        let mut plain = base();
        post(false, false).insert_stages(&mut plain);
        assert_eq!(find(&plain, "reach bloom downsample").targets.inputs, [TargetRef::Hdr]);
        assert_eq!(plain.stages.len(), 5);
    }

    /// The blur adds over the picture's colour and keeps its alpha.
    #[test]
    fn the_blur_keeps_the_pictures_coverage() {
        assert_eq!(blur_state().write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
    }
}

/// The post gates (macOS, the GL oracle). Neither feature can be dropped
/// from the GL preview on its own, so each compares our frame with and
/// without the stage: the pixels the stage changes here must match the GL
/// picture (the feature on) where they changed, the whole picture at 98 %
/// of drawn pixels, the turned camera must fail.
#[cfg(all(test, target_os = "macos"))]
mod gate {
    use super::super::object_sprites::SpriteKinds;
    use super::super::object_sprites::gate::{DRAWN_MATCH, FEATURE_PIXELS, LEFT_OUT, Ours, drawn_match, matches, ours};
    use crate::app::model_preview::common::features::paths::GEN3_SCREEN_EFFECTS;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{Shot, ShotOptions, shot_frame};
    use crate::app::model_preview::next::games::reach::object_features::ObjectFeatureSwitches;
    use crate::app::model_preview::next::harness::device;
    use crate::app::model_preview::next::harness::gl_oracle::gl_pictures;
    use crate::core::game::GameId;

    /// `cases` (model, kind) shot by GL with `options` and drawn by ours
    /// with `switches`, with and without the post stages.
    fn post_gate(name: &str, cases: &[(&str, &str)], options: impl Fn(&mut ShotOptions), switches: ObjectFeatureSwitches) {
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("{name}: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(name) else {
            return;
        };
        let mut failures = Vec::new();
        let mut gated = 0usize;
        for (model, kind) in cases {
            let shot = Shot { model: (*model).to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some((*kind).to_owned()) };
            let mut on = ShotOptions::new(GameId::HaloReach);
            on.no_prt = true;
            on.dropped = LEFT_OUT.iter().filter(|path| **path != GEN3_SCREEN_EFFECTS).map(|path| (*path).to_owned()).collect();
            options(&mut on);
            let gl = gl_pictures(&source, &[(shot.clone(), on.clone())]).remove(0);
            let frame = shot_frame(&source, &shot, &on).frame;
            let part = |post: bool, turned: bool| Ours { switches, sprites: SpriteKinds::NONE, flares: false, post, turned };
            let (with, stats, extra, notes) = match ours(&source, gpu, &frame, part(true, false)) {
                Ok(drawn) => drawn,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            let Ok((without, _, _, _)) = ours(&source, gpu, &frame, part(false, false)) else { continue };
            let Ok((turned, _, _, _)) = ours(&source, gpu, &frame, part(true, true)) else { continue };
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let drawn = drawn_match(&gl, &with, background);
            let turned_drawn = drawn_match(&gl, &turned, background);
            let (mut changed, mut on_matched, mut off_matched) = (0usize, 0usize, 0usize);
            for ((a, b), g) in with.as_chunks::<4>().0.iter().zip(without.as_chunks::<4>().0.iter()).zip(gl.as_chunks::<4>().0.iter()) {
                if !matches(a, b) {
                    changed += 1;
                    on_matched += usize::from(matches(a, g));
                    off_matched += usize::from(matches(b, g));
                }
            }
            eprintln!(
                "NOTE {name} {model}: {extra} feature instances; {} draws, {} failed, errors {:?}; drawn match {:.2}%; stage pixels {changed}: with matches GL at {on_matched}, without at {off_matched}; turned {:.2}%; {}",
                stats.draws,
                stats.pipelines_failed,
                stats.errors,
                100.0 * drawn,
                100.0 * turned_drawn,
                notes.join("; ")
            );
            if stats.draws == 0 || stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} draws, {} pipelines failed: {:?}", stats.draws, stats.pipelines_failed, stats.errors));
            }
            if changed < FEATURE_PIXELS {
                eprintln!("NOTE {name} {model}: the stage changes only {changed} pixels here: not shown by this object");
                continue;
            }
            gated += 1;
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * turned_drawn));
            }
            if on_matched * 2 < changed {
                failures.push(format!("{model}: with the stage only {on_matched} of the {changed} pixels it changes match GL"));
            }
            if off_matched * 2 >= changed {
                failures.push(format!("{model}: without the stage {off_matched} of the {changed} pixels it changes still match GL: the gate cannot see it"));
            }
        }
        if gated == 0 {
            failures.push(format!("{name}: no kit object shows the stage: the gate checks nothing"));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The camo's bloom source: full camo with the bloom on (the spartans,
    /// the warthog).
    #[test]
    fn reach_object_camo_bloom_source_matches_the_gl_preview() {
        let cases = [("objects\\characters\\spartans\\spartans", "biped"), ("objects\\vehicles\\human\\warthog\\warthog", "vehicle")];
        let switches = ObjectFeatureSwitches { bloom: true, camo: true, ..ObjectFeatureSwitches::default() };
        post_gate(
            "reach_object_camo_bloom_source_matches_the_gl_preview",
            &cases,
            |options| {
                options.camo = true;
                options.bloom = true;
                options.dropped.push(GEN3_SCREEN_EFFECTS.to_owned());
            },
            switches,
        );
    }

    /// The blur: the Forge screen effect orbs whose effects blur, and the
    /// m45 holo globe. An orb whose effects also carry a frame-end screen
    /// shader (not ported) is reported, not gated, by its notes.
    #[test]
    fn reach_object_blur_matches_the_gl_preview() {
        let orbs = ["gloomy", "dusk", "pen_and_ink", "golden_hour", "nova", "colorblind", "juicy"].map(|orb| (format!("objects\\levels\\shared\\screen_fx_orb\\fx\\{orb}"), "crate"));
        let mut cases: Vec<(&str, &str)> = orbs.iter().map(|(model, kind)| (model.as_str(), *kind)).collect();
        cases.push(("objects\\levels\\solo\\m45\\m45_corvette_holo_globe\\m45_corvette_holo_globe", "scenery"));
        let switches = ObjectFeatureSwitches { screen: true, ..ObjectFeatureSwitches::default() };
        post_gate("reach_object_blur_matches_the_gl_preview", &cases, |_| {}, switches);
    }
}
