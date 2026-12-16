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
//! - **The frame-end screen shaders** (S4-SCREEN,
//!   [`super::object_screen_shaders`]): each `shader_screen` the sampled
//!   effects carry at the frame's end, drawn after the composite and before
//!   the blur (`Gen3ScreenShader::at_frame_end`, `finish_picture`'s loop);
//!   attached by [`ReachObjectPost::set_screen_shaders`] (the scene builder
//!   has the kit and the translator), placed each bake.
//!
//! The camo light is not leaned by distortions (the object frame applies
//! none).
use std::sync::{Arc, Mutex, PoisonError};

use super::level_frame::is_bloom_stage;
use super::lights::screen_triangle;
use super::object_frame::ReachObjectScene;
use super::object_screen_shaders::ReachScreenShaders;
use super::object_sprites::{position, put_target};
use blam_sim::render::render_view::camera_view_frame;
use blam_sim::effects::effects::EffectOnsets;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::effects::screen_effect::gen3_screen_settings;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::VertexLayoutId;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;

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
    /// The frame-end screen shaders ([`Self::set_screen_shaders`]).
    screen_shaders: Option<ReachScreenShaders>,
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
        Some(Self { blur, camo_bloom, onsets: Mutex::new(EffectOnsets::default()), visible: Mutex::new(Vec::new()), frame_end: Mutex::new(0), screen_shaders: None, notes: own })
    }

    /// The frame-end screen shaders it draws
    /// ([`ReachScreenShaders::attach`] over the same scene); their notes
    /// join its own.
    pub fn set_screen_shaders(&mut self, shaders: Option<ReachScreenShaders>) {
        if let Some(own) = &shaders {
            self.notes.extend(own.shaders.notes.iter().cloned());
        }
        self.screen_shaders = shaders;
    }

    /// `frame`'s screen settings sampled (the GL frame's
    /// `gen3_screen_settings`, with onsets of its own), the blur set from
    /// them and the screen shaders placed for their list (globals at
    /// `size`).
    pub(in crate::app::model_preview) fn bake_at(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        let mut visible = Vec::new();
        if let Some((blur, instance)) = &self.blur {
            let mut onsets = self.onsets.lock().unwrap_or_else(PoisonError::into_inner);
            let values = |object: u8| frame.function_values_of_object(object);
            let view = camera_view_frame(&frame.camera);
            let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
            let (screen, shaders) = gen3_screen_settings(&frame.preview.gen3.screen_effects, values, &mut onsets, bones, &view, frame.time);
            let undrawn = match &self.screen_shaders {
                Some(own) => {
                    own.bake(frame, &shaders, size, screen.stops());
                    visible.extend(own.instances());
                    own.undrawn()
                }
                None => shaders.iter().filter(|shader| shader.at_frame_end()).count(),
            };
            *self.frame_end.lock().unwrap_or_else(PoisonError::into_inner) = undrawn;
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

    /// The frame-end screen shaders the last bake's settings carry that no
    /// screen shader material drew (all of them without
    /// [`Self::set_screen_shaders`]).
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn frame_end_shaders(&self) -> usize {
        *self.frame_end.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The post stages into `frame` (module doc): the camo light after the
    /// camo, its source before the bloom (whose stages then read it), and
    /// after the composite the screen shaders' slots, then the blur's copy
    /// and draw.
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
        if let Some(at) = position(frame, "composite") {
            // `render_screen_shaders`, then the blur.
            let mut after = at + 1;
            if let Some(own) = &self.screen_shaders {
                after = own.insert_stages(frame, after);
            }
            if self.blur.is_some() {
                put_target(frame, POST_BEHIND, TargetDesc { name: "reach object blur behind", format: wgpu::TextureFormat::Rgba8Unorm, size: None });
                frame.stages.splice(after..after, [blur_copy_stage(), blur_stage()]);
            }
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
            screen_shaders: None,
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

    /// With screen shaders, their slot's copy, under, draw and encode come
    /// right after the composite, then the blur's copy and draw
    /// (`render_screen_shaders`, then the blur); their targets at the fixed
    /// slots in their formats. The control: without them the blur follows
    /// the composite.
    #[test]
    fn the_screen_shaders_come_before_the_blur() {
        use super::super::object_screen_shaders::{SCREEN_SHADER_COPY, SCREEN_SHADER_LIGHT};
        use crate::app::model_preview::next::games::halo3::object_screen_shaders::{COPY_STAGES, DRAW_STAGES, ENCODE_STAGES, SCREEN_COPY_FORMAT, SCREEN_LIGHT_FORMAT, ScreenShaders, UNDER_STAGES};
        let stage = |name| StageDesc { name, ..StageDesc::default() };
        let base = || FrameDesc { stages: vec![stage("transparents"), stage("composite")], ..FrameDesc::default() };
        let post = |shaders: bool| ReachObjectPost {
            blur: Some((Arc::new(ReachBlur { values: Mutex::new([0.0; 4]), layout: screen_triangle(MaterialId(0)).layout.id(), vertex: blur_stage_source("vs_blur"), fragment: blur_stage_source("fs_blur") }), 0)),
            camo_bloom: false,
            onsets: Mutex::new(EffectOnsets::default()),
            visible: Mutex::new(Vec::new()),
            frame_end: Mutex::new(0),
            screen_shaders: shaders.then(|| ReachScreenShaders { shaders: ScreenShaders::with_slots(1) }),
            notes: Vec::new(),
        };
        let mut frame = base();
        post(true).insert_stages(&mut frame);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["transparents", "composite", COPY_STAGES[0], UNDER_STAGES[0], DRAW_STAGES[0], ENCODE_STAGES[0], BLUR_COPY_STAGE, BLUR_STAGE]);
        let slot = |target: TargetRef| match target {
            TargetRef::Frame(index) => index as usize,
            other => panic!("{other:?}"),
        };
        assert_eq!(frame.targets[slot(SCREEN_SHADER_COPY)].format, SCREEN_COPY_FORMAT);
        assert_eq!(frame.targets[slot(SCREEN_SHADER_LIGHT)].format, SCREEN_LIGHT_FORMAT);
        assert_eq!(frame.targets[slot(POST_BEHIND)].format, wgpu::TextureFormat::Rgba8Unorm, "the blur's target kept beside them");
        let mut plain = base();
        post(false).insert_stages(&mut plain);
        let names: Vec<_> = plain.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["transparents", "composite", BLUR_COPY_STAGE, BLUR_STAGE]);
    }

    /// The blur adds over the picture's colour and keeps its alpha.
    #[test]
    fn the_blur_keeps_the_pictures_coverage() {
        assert_eq!(blur_state().write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
    }
}

/// The post gates (macOS, the GL oracle). Neither stage can be dropped
/// from the GL preview on its own, so each compares our frame with and
/// without the stage: the pixels the stage changes here must match the GL
/// picture (the feature on) where they changed (and the frame without it
/// must not), the whole picture at 98 % of drawn pixels, the turned camera
/// must fail. Our frames are the features' own (`ReachObjectFeatures`, whose
/// post this is), with the post left out for the control: S4-SCREEN found
/// the round-4 gates building a second post over the features' one, so
/// "with" and "without" both drew the features' (`switch-failures-4`).
#[cfg(all(test, target_os = "macos"))]
mod gate {
    use super::super::object_screen_shaders::ReachScreenShaders;
    use super::super::object_sprites::gate::{DRAWN_MATCH, FEATURE_PIXELS, LEFT_OUT, draw, drawn_match, matches};
    use blam_sim::models::model_features::paths::GEN3_SCREEN_EFFECTS;
    use blam_render::render::render::ModelGpuFrame;
    use blam_sim::effects::screen_effect::Gen3ScreenSettings;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shot_frame};
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use blam_sim::render::render_view::DepthConvention;
    use crate::app::model_preview::next::games::reach::object_features::{ObjectFeatureSwitches, ReachObjectFeatures};
    use crate::app::model_preview::next::games::reach::object_frame::{ReachCompositeSettings, reach_object_scene};
    use crate::app::model_preview::next::games::reach::shaders::ReachShaders;
    use blam_render::rasterizer::Gpu;
    use blam_render::harness::device;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::render::FrameStats;
    use crate::core::game::GameId;
    use crate::core::source::TagSource;

    /// What the post of one of our pictures carries.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Post {
        /// The features' post left out (the control).
        Without,
        /// The features' post as it builds, no screen shaders.
        Plain,
        /// The features' post with the frame-end screen shaders.
        WithShaders,
    }

    /// The object of `frame` drawn by the Reach features with `switches`
    /// and `post` (turned 0.3 rad when asked): the picture, the stats, and
    /// notes (the post's, the screen shaders left undrawn).
    fn ours(source: &TagSource, gpu: &Gpu, frame: &ModelGpuFrame, switches: ObjectFeatureSwitches, post: Post, turned: bool) -> Result<(Vec<u8>, FrameStats, Vec<String>), String> {
        let mut shaders = ReachShaders::new(source);
        let mut built = reach_object_scene(source, frame, &mut shaders, DepthConvention::GlFixup)?;
        let mut features = ReachObjectFeatures::build(&mut built, frame, switches);
        match post {
            Post::Without => features.post = None,
            Post::Plain => {}
            Post::WithShaders => {
                let attached = ReachScreenShaders::attach(source, &mut shaders, &mut built.scene, frame, DepthConvention::GlFixup);
                if let Some(own) = features.post.as_mut() {
                    own.set_screen_shaders(attached);
                }
            }
        }
        let settings = Gen3ScreenSettings::default();
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let composite = caches.shaders.register(features.composite_stage(&ReachCompositeSettings::from_screen(&settings)));
        let desc = features.frame(composite, frame.background);
        let mut shown = frame.clone();
        if turned {
            shown.camera.yaw += 0.3;
        }
        features.bake(&built, &shown, SHOT_SIZE, &settings);
        let mut notes = Vec::new();
        if let Some(own) = &features.post {
            // The size the host bakes at (the features' own bake used the
            // unsized default; the screen shaders' globals take it here).
            own.bake_at(&shown, SHOT_SIZE);
            notes.extend(own.notes.iter().cloned());
            notes.push(format!("frame-end screen shaders undrawn: {}", own.frame_end_shaders()));
        }
        let visible = features.visible();
        let view = View::of_orbit(&shown.camera, SHOT_SIZE);
        let (pixels, stats) = draw(gpu, &mut caches, &desc, &built.scene, &visible, &view, None);
        Ok((pixels, stats, notes))
    }

    /// [`drawn_match`] over the pixels `gl` or `wgpu` draws or `also` draws
    /// (the GL picture without camo: full camo on a flat backdrop shows the
    /// backdrop, so the object's outline joins the pixels compared).
    fn drawn_match_over(gl: &[u8], wgpu: &[u8], also: &[u8], background: [u8; 3]) -> f64 {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut union, mut matched) = (0usize, 0usize);
        for ((a, b), c) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()).zip(also.as_chunks::<4>().0.iter()) {
            if drawn(a) || drawn(b) || drawn(c) {
                union += 1;
                matched += usize::from(matches(a, b));
            }
        }
        matched as f64 / union.max(1) as f64
    }

    /// The pixels where `with` and `without` differ, and how many of them
    /// match `gl` with the stage and without it.
    fn stage_pixels(with: &[u8], without: &[u8], gl: &[u8]) -> (usize, usize, usize) {
        let (mut changed, mut on_matched, mut off_matched) = (0usize, 0usize, 0usize);
        for ((a, b), g) in with.as_chunks::<4>().0.iter().zip(without.as_chunks::<4>().0.iter()).zip(gl.as_chunks::<4>().0.iter()) {
            if !matches(a, b) {
                changed += 1;
                on_matched += usize::from(matches(a, g));
                off_matched += usize::from(matches(b, g));
            }
        }
        (changed, on_matched, off_matched)
    }

    /// Where `ours` misses `gl`, over every pixel: the misses on colour, the
    /// misses on alpha alone, and the colour misses' mean step (ours − GL)
    /// per channel (F5-H4RE: the screen shaders' gate said only how many
    /// missed, not whether the coverage or the colour differs).
    fn misses(gl: &[u8], ours: &[u8]) -> (usize, usize, [f64; 3]) {
        let (mut colour, mut alpha_only, mut sum) = (0usize, 0usize, [0f64; 3]);
        for (theirs, own) in gl.as_chunks::<4>().0.iter().zip(ours.as_chunks::<4>().0.iter()) {
            if matches(theirs, own) {
                continue;
            }
            if matches(&theirs[..3], &own[..3]) {
                alpha_only += 1;
                continue;
            }
            colour += 1;
            for ((total, mine), other) in sum.iter_mut().zip(&own[..3]).zip(&theirs[..3]) {
                *total += f64::from(*mine) - f64::from(*other);
            }
        }
        (colour, alpha_only, sum.map(|total| total / colour.max(1) as f64))
    }

    /// The checks every post gate makes of one case; whether it gated.
    #[allow(clippy::too_many_arguments)]
    fn judge(failures: &mut Vec<String>, name: &str, model: &str, stats: &FrameStats, drawn: f64, turned: f64, (changed, on_matched, off_matched): (usize, usize, usize), notes: &[String]) -> bool {
        eprintln!(
            "NOTE {name} {model}: {} draws, {} failed, errors {:?}; drawn match {:.2}%; stage pixels {changed}: with matches GL at {on_matched}, without at {off_matched}; turned {:.2}%; {}",
            stats.draws,
            stats.pipelines_failed,
            stats.errors,
            100.0 * drawn,
            100.0 * turned,
            notes.join("; ")
        );
        if stats.draws == 0 || stats.pipelines_failed > 0 || !stats.errors.is_empty() {
            failures.push(format!("{model}: {} draws, {} pipelines failed: {:?}", stats.draws, stats.pipelines_failed, stats.errors));
        }
        if changed < FEATURE_PIXELS {
            eprintln!("NOTE {name} {model}: the stage changes only {changed} pixels here: not shown by this object");
            return false;
        }
        if drawn < DRAWN_MATCH {
            failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
        }
        if turned >= DRAWN_MATCH {
            failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * turned));
        }
        if on_matched * 2 < changed {
            failures.push(format!("{model}: with the stage only {on_matched} of the {changed} pixels it changes match GL"));
        }
        if off_matched * 2 >= changed {
            failures.push(format!("{model}: without the stage {off_matched} of the {changed} pixels it changes still match GL: the gate cannot see it"));
        }
        true
    }

    fn shot(model: &str, kind: &str) -> Shot {
        Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) }
    }

    /// Every sprite-gate feature left out but the screen effects.
    fn options() -> ShotOptions {
        let mut options = ShotOptions::new(GameId::HaloReach);
        options.no_prt = true;
        options.dropped = LEFT_OUT.iter().filter(|path| **path != GEN3_SCREEN_EFFECTS).map(|path| (*path).to_owned()).collect();
        options
    }

    /// `cases` (model, kind) shot by GL with `options` and drawn by ours
    /// with `switches` and `with` against `without` (the stage's control).
    fn post_gate(name: &str, cases: &[(&str, &str)], options: &ShotOptions, switches: ObjectFeatureSwitches, with: Post, without: Post) {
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
            let shot = shot(model, kind);
            let frame = shot_frame(&source, &shot, options).frame;
            let (on, stats, notes) = match ours(&source, gpu, &frame, switches, with, false) {
                Ok(drawn) => drawn,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            let gl = golden_pixels(name, &shot, options, &on);
            let Ok((off, _, _)) = ours(&source, gpu, &frame, switches, without, false) else { continue };
            let Ok((turned, _, _)) = ours(&source, gpu, &frame, switches, with, true) else { continue };
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let drawn = drawn_match(&gl, &on, background);
            let turned = drawn_match(&gl, &turned, background);
            let (colour, alpha_only, mean) = misses(&gl, &on);
            eprintln!("NOTE {name} {model}: misses: {colour} on colour (mean ours−GL {mean:.2?} steps), {alpha_only} on alpha alone");
            if with == Post::WithShaders && !notes.iter().any(|note| note.ends_with("undrawn: 0")) {
                failures.push(format!("{model}: a frame-end screen shader was left undrawn ({})", notes.join("; ")));
            }
            gated += usize::from(judge(&mut failures, name, model, &stats, drawn, turned, stage_pixels(&on, &off, &gl), &notes));
        }
        if gated == 0 {
            failures.push(format!("{name}: no kit object shows the stage: the gate checks nothing"));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The camo's bloom source: full camo with the bloom on (the spartans,
    /// the warthog), over the light theme's bright backdrop. Without the
    /// source the bloom takes the backdrop the camo lets through and blooms
    /// round the object (`halo_3_camo_with_bloom_only_adds_light`, the GL
    /// preview's own test of it, runs the light theme for that); over the
    /// dark theme's the backdrop is below the bloom's curve and the stage
    /// changed nothing (`switch-failures-4`). The full camo shows only the
    /// backdrop, so the drawn match runs over the object's outline as well
    /// (the GL picture without camo), and the camera is proven on the object
    /// without camo (ours without camo against GL's; turned, that must
    /// fail), as `reach_object_camo_matches_the_gl_preview` does.
    #[test]
    fn reach_object_camo_bloom_source_matches_the_gl_preview() {
        let name = "reach_object_camo_bloom_source_matches_the_gl_preview";
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("{name}: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(name) else {
            return;
        };
        let cases = [("objects\\characters\\spartans\\spartans", "biped"), ("objects\\vehicles\\human\\warthog\\warthog", "vehicle")];
        let mut on_options = options();
        on_options.dropped.push(GEN3_SCREEN_EFFECTS.to_owned());
        on_options.bloom = true;
        on_options.light_theme = true;
        let mut off_options = on_options.clone();
        on_options.camo = true;
        off_options.camo = false;
        let camo = ObjectFeatureSwitches { bloom: true, camo: true, ..ObjectFeatureSwitches::default() };
        let plain = ObjectFeatureSwitches { bloom: true, ..ObjectFeatureSwitches::default() };
        let mut failures = Vec::new();
        let mut gated = 0usize;
        for (model, kind) in cases {
            let shot = shot(model, kind);
            let frame = shot_frame(&source, &shot, &on_options).frame;
            let frame_off = shot_frame(&source, &shot, &off_options).frame;
            let (with, stats, notes) = match ours(&source, gpu, &frame, camo, Post::Plain, false) {
                Ok(drawn) => drawn,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            let Ok((without, _, _)) = ours(&source, gpu, &frame, camo, Post::Without, false) else { continue };
            let Ok((uncamo, _, _)) = ours(&source, gpu, &frame_off, plain, Post::Plain, false) else { continue };
            let (golden_on, golden_off) = (golden_pixels("reach_object_camo_bloom_source", &shot, &on_options, &with), golden_pixels("reach_object_camo_bloom_source", &shot, &off_options, &uncamo));
            let (gl_on, gl_off) = (&golden_on, &golden_off);
            let Ok((uncamo_turned, _, _)) = ours(&source, gpu, &frame_off, plain, Post::Plain, true) else { continue };
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let drawn = drawn_match_over(gl_on, &with, gl_off, background);
            let off_drawn = drawn_match(gl_off, &uncamo, background);
            eprintln!("NOTE {name} {model}: without camo {:.2}% of drawn pixels match the GL picture without it", 100.0 * off_drawn);
            if off_drawn < DRAWN_MATCH {
                failures.push(format!("{model}: without camo {:.2}% of drawn pixels match, under {:.0}%", 100.0 * off_drawn, 100.0 * DRAWN_MATCH));
            }
            let turned = drawn_match(gl_off, &uncamo_turned, background);
            gated += usize::from(judge(&mut failures, name, model, &stats, drawn, turned, stage_pixels(&with, &without, gl_on), &notes));
        }
        if gated == 0 {
            failures.push(format!("{name}: no kit object shows the stage: the gate checks nothing"));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The screen effect whose blurring definition the blur gate lays over
    /// its object (`flash`: horizontal and vertical blur 10, 10 units, half a
    /// second; `harness/frame_cost.rs`'s `frame_cost_blur_space` takes the
    /// same). No Reach kit object blurs at rest: the only four blurring
    /// `area_screen_effect`s hang off a damage transition
    /// (`generator_x_large`), the health pickup's (a biped's) and two
    /// cinematics, and the Forge orbs the round-4 gate tried blur nothing
    /// (every `horizontal blur` and `vertical blur` 0: `switch-failures-4`).
    const BLUR_SCREEN_EFFECT: &str = "fx\\fx_library\\explosions\\reach_test_explosion_large\\reach_test_explosion_large";

    /// The blur: the warthog under [`BLUR_SCREEN_EFFECT`]'s blurring
    /// definition (both sides through `ShotOptions::screen_effect`) at 0.2 s,
    /// inside its life and past Reach's strict delay.
    #[test]
    fn reach_object_blur_matches_the_gl_preview() {
        let mut options = options();
        options.screen_effect = Some(BLUR_SCREEN_EFFECT.to_owned());
        options.time = 0.2;
        let switches = ObjectFeatureSwitches { screen: true, ..ObjectFeatureSwitches::default() };
        post_gate("reach_object_blur_matches_the_gl_preview", &[("objects\\vehicles\\human\\warthog\\warthog", "vehicle")], &options, switches, Post::Plain, Post::Without);
    }

    /// The frame-end screen shaders (S4-SCREEN): the Forge orbs whose
    /// effects carry a `shader_screen` (`olde_timey`: the picture through
    /// `base_map`'s screen extern, scratches `detail_map_a`, tint and add;
    /// `eerie`: clouds and a warp), with their effects' composite settings
    /// on both sides. Control: the post without the screen shaders.
    #[test]
    fn reach_object_screen_shaders_match_the_gl_preview() {
        let cases = [("objects\\levels\\shared\\screen_fx_orb\\fx\\olde_timey", "crate"), ("objects\\levels\\shared\\screen_fx_orb\\fx\\eerie", "crate")];
        let switches = ObjectFeatureSwitches { screen: true, ..ObjectFeatureSwitches::default() };
        post_gate("reach_object_screen_shaders_match_the_gl_preview", &cases, &options(), switches, Post::WithShaders, Post::Plain);
    }
}
