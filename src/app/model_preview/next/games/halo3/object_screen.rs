//! Halo 3's (and ODST's) object screen effects on the wgpu renderer
//! (OF-H3): the GL preview's `screen_effect_sample` ahead of the scene
//! (`gen3/pipeline/stages.rs`) and the frame's end, `finish_picture`
//! (`gen3/pipeline/finish.rs`: `render_screen_shaders`, then the blur).
//!
//! - **Sample.** [`Halo3ScreenEffects::sample`] runs the GL preview's own
//!   `gen3_screen_settings` over the object's `gen3.screen_effects` from the
//!   frame's camera, with the object's function values and pose and an
//!   [`EffectOnsets`] kept across frames (the GL slot's `effect_onsets`).
//!   Its settings feed the composite (`H3Game::draw_composite`'s exposure,
//!   gamma, hue and saturation, view scale: [`CompositeSettings::from_screen`]),
//!   and its blur and `shader_screen` list feed the frame's end.
//! - **Blur** (`c_player_view::render_postprocess_blur`; ODST's
//!   `horizontal blur` and `vertical blur`, which Halo 3's definitions do
//!   not have): the finished picture copied upright, then `blur.frag` over
//!   it, a 17 × 17 Gaussian of taps `spread · 8 / 4` texels apart, mixed
//!   over the picture by its cover. Halo 3 and ODST blur light
//!   (`Gen3BlurSpace::Light`: the GL's `SRGB8_ALPHA8` copy decodes on its
//!   filtered reads and the blend runs with `FRAMEBUFFER_SRGB` on). The LDR
//!   target here holds the encoded picture in `Rgba8Unorm`, so the pass
//!   decodes each texel before its bilinear read (a full-screen input is
//!   read by `textureLoad`), mixes in light against the picture's own pixel
//!   (read from the copy, which is the picture), and writes the encoded
//!   result with the alpha kept (`color_mask(.., false)`): the GL's blend,
//!   done in the shader. The kernel is symmetric, so the GL's bottom-up rows
//!   read the same taps.
//! - **Screen shaders** (S4-SCREEN, [`super::object_screen_shaders`]): each
//!   `shader_screen` at the frame's end (ODST's; Halo 3's definitions name
//!   none) draws its material's `default` pass over the picture, before the
//!   blur, at the definition's falloff as the material's `alpha`, over a
//!   fresh copy of the picture: [`Halo3ScreenEffects::with_shaders`] carries
//!   them, [`Halo3ScreenEffects::bake_shaders`] places them each bake, and
//!   [`Halo3ScreenEffects::add_shader_stages`] puts their slots after the
//!   composite ([`add_screen_stages`] then puts the blur after them).
use std::sync::{Arc, Mutex, PoisonError};

use super::object_frame::CompositeSettings;
use super::object_screen_shaders::{Halo3ScreenShaders, is_screen_shader_stage};
use blam_sim::render::render_view::camera_view_frame;
use blam_sim::effects::effects::EffectOnsets;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::effects::screen_effect::Gen3ScreenSettings;
use blam_sim::effects::screen_effect::Gen3ScreenShader;
use blam_sim::effects::screen_effect::gen3_screen_settings;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_render::render::FrameDesc;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;

/// The copy of the finished picture the frame's end reads.
pub const SCREEN_COPY: &str = "screen copy";
/// The blur's stages.
pub const SCREEN_BLUR_COPY: &str = "screen blur copy";
pub const SCREEN_BLUR: &str = "screen blur";

#[derive(Default)]
struct Sampled {
    onsets: EffectOnsets,
    settings: Option<Gen3ScreenSettings>,
    shaders: Vec<Gen3ScreenShader>,
}

/// The object's screen effects as last sampled (module doc), with its
/// screen shaders when it has any.
#[derive(Default)]
pub struct Halo3ScreenEffects {
    state: Mutex<Sampled>,
    shaders: Option<Halo3ScreenShaders>,
}

impl Halo3ScreenEffects {
    /// Effects drawing `shaders` at the frame's end
    /// ([`Halo3ScreenShaders::attach`]; none: no screen shader drawn).
    pub fn with_shaders(shaders: Option<Halo3ScreenShaders>) -> Self {
        Self { state: Mutex::default(), shaders }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Sampled> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `screen_effect_sample` for `frame` (module doc).
    pub(in crate::app::model_preview) fn sample(&self, frame: &ModelGpuFrame) {
        let view = camera_view_frame(&frame.camera);
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let values = |object: u8| frame.function_values_of_object(object);
        let mut state = self.lock();
        let (settings, shaders) = gen3_screen_settings(&frame.preview.gen3.screen_effects, values, &mut state.onsets, bones, &view, frame.time);
        state.settings = Some(settings);
        state.shaders = shaders;
    }

    /// The settings last sampled (the defaults before the first).
    pub(in crate::app::model_preview) fn settings(&self) -> Gen3ScreenSettings {
        self.lock().settings.unwrap_or_default()
    }

    /// What the composite reads of them.
    pub fn composite_settings(&self) -> CompositeSettings {
        CompositeSettings::from_screen(&self.settings())
    }

    /// The blur's spread by axis and cover, if any.
    pub fn blur(&self) -> Option<([f32; 2], f32)> {
        self.settings().blur()
    }

    /// The `shader_screen`s drawing at the frame's end that the last bake
    /// left undrawn: every one without screen shader materials, else those
    /// [`Self::bake_shaders`] placed none for.
    #[cfg(test)]
    pub fn screen_shaders(&self) -> usize {
        let ends = self.lock().shaders.iter().filter(|shader| shader.at_frame_end()).count();
        self.shaders.as_ref().map_or(ends, |own| own.shaders.undrawn())
    }

    /// The screen shaders placed for the last sample's list, with the
    /// engine's globals at `size` (call after [`Self::sample`]).
    pub(in crate::app::model_preview) fn bake_shaders(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        if let Some(own) = &self.shaders {
            let shaders = self.lock().shaders.clone();
            own.bake(frame, &shaders, size);
        }
    }

    /// The screen shaders' triangles the last bake draws.
    pub fn shader_instances(&self) -> Vec<(u32, f32)> {
        self.shaders.as_ref().map(|own| own.shaders.instances()).unwrap_or_default()
    }

    /// The screen shaders' slots after the composite of `desc` (before
    /// [`add_screen_stages`], which puts the blur after them).
    pub fn add_shader_stages(&self, desc: &mut FrameDesc) {
        if let Some(own) = &self.shaders {
            own.insert_stages(desc);
        }
    }
}

fn literal(value: f32) -> String {
    if value.is_finite() { format!("{value:?}") } else { "0.0".to_owned() }
}

/// `blur.frag` in light, blended in the shader (module doc), at `spread`
/// and `cover`.
pub fn blur_wgsl(spread: [f32; 2], cover: f32) -> String {
    format!(
        r#"@group(0) @binding(0) var picture: texture_2d<f32>;

const SPREAD: vec2<f32> = vec2<f32>({sx}, {sy});
const COVER: f32 = {cover};

fn decode(c: vec3<f32>) -> vec3<f32> {{
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}}

fn encode(light: vec3<f32>) -> vec3<f32> {{
    let l = clamp(light, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = l * 12.92;
    let high = 1.055 * pow(l, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(high, low, l <= vec3<f32>(0.0031308));
}}

fn texel(at: vec2<i32>, size: vec2<i32>) -> vec3<f32> {{
    return decode(textureLoad(picture, clamp(at, vec2<i32>(0), size - vec2<i32>(1)), 0).rgb);
}}

// An sRGB texture's LINEAR, CLAMP_TO_EDGE read: each texel decoded, then
// filtered.
fn bilinear(uv: vec2<f32>, size: vec2<i32>) -> vec3<f32> {{
    let q = uv * vec2<f32>(size) - vec2<f32>(0.5);
    let base = floor(q);
    let f = q - base;
    let i = vec2<i32>(base);
    let a = texel(i, size);
    let b = texel(i + vec2<i32>(1, 0), size);
    let c = texel(i + vec2<i32>(0, 1), size);
    let d = texel(i + vec2<i32>(1, 1), size);
    return mix(mix(a, b, vec3<f32>(f.x)), mix(c, d, vec3<f32>(f.x)), vec3<f32>(f.y));
}}

@fragment
fn fs_halo3_screen_blur(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let size = vec2<i32>(textureDimensions(picture));
    let pixel = vec2<f32>(1.0) / vec2<f32>(size);
    let place = frag.xy * pixel;
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var y = -8; y <= 8; y++) {{
        for (var x = -8; x <= 8; x++) {{
            let at = vec2<f32>(f32(x), f32(y)) / 4.0;
            let weight = exp(-0.5 * dot(at, at));
            sum += bilinear(place + at * SPREAD * pixel * 8.0, size) * weight;
            total += weight;
        }}
    }}
    let here = textureLoad(picture, vec2<i32>(frag.xy), 0);
    let light = mix(decode(here.rgb), sum / total, vec3<f32>(COVER));
    return vec4<f32>(encode(light), here.a);
}}
"#,
        sx = literal(spread[0]),
        sy = literal(spread[1]),
        cover = literal(cover),
    )
}

/// The blur's program at `spread` and `cover`.
pub fn blur_shader(spread: [f32; 2], cover: f32) -> ShaderStage {
    ShaderStage { label: "halo3 screen blur", source: StageSource::Wgsl(Arc::from(blur_wgsl(spread, cover))), entry: "fs_halo3_screen_blur".to_owned() }
}

/// The frame's end into `desc` (module doc): with a blur, the picture's
/// copy target after the frame's own, then after the composite (and the
/// screen shaders' slots) the copy and the blur over the LDR target.
/// Nothing without one.
pub fn add_screen_stages(desc: &mut FrameDesc, blur: Option<([f32; 2], f32)>) {
    let Some((spread, cover)) = blur else { return };
    let copy = TargetRef::Frame(desc.targets.len() as u32);
    desc.targets.push(TargetDesc { name: SCREEN_COPY, format: wgpu::TextureFormat::Rgba8Unorm, size: None });
    let shader = blur_shader(spread, cover);
    // After the composite, and after the screen shaders' slots
    // (`render_screen_shaders` before `render_postprocess_blur`).
    let at = desc
        .stages
        .iter()
        .rposition(|stage| is_screen_shader_stage(stage.name))
        .or_else(|| desc.stages.iter().position(|stage| stage.name == "composite"))
        .map_or(desc.stages.len(), |at| at + 1);
    let stages = [
        StageDesc { name: SCREEN_BLUR_COPY, kind: StageKind::Copy { from: TargetRef::Ldr.index(), to: copy.index() }, ..StageDesc::default() },
        StageDesc { name: SCREEN_BLUR, kind: StageKind::FullScreen(shader.id()), targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: vec![copy] }, ..StageDesc::default() },
    ];
    for (offset, stage) in stages.into_iter().enumerate() {
        desc.stages.insert(at + offset, stage);
    }
    desc.shaders.push(shader);
}

/// The blur on the CPU, at one pixel of a picture of encoded bytes (`at`
/// reads a clamped texel), as `blur.frag` in light and the GL's blend give
/// it: the shader's twin, for the tests.
#[cfg(test)]
pub fn blur_pixel(at: impl Fn([i32; 2]) -> [f32; 3], size: [u32; 2], pixel: [i32; 2], spread: [f32; 2], cover: f32) -> [f32; 3] {
    let decode = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    let encode = |l: f32| {
        let l = l.clamp(0.0, 1.0);
        if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
    };
    let texel = |x: i32, y: i32| {
        let c = at([x.clamp(0, size[0] as i32 - 1), y.clamp(0, size[1] as i32 - 1)]);
        c.map(decode)
    };
    let bilinear = |u: f32, v: f32| {
        let (qx, qy) = (u * size[0] as f32 - 0.5, v * size[1] as f32 - 0.5);
        let (bx, by) = (qx.floor(), qy.floor());
        let (fx, fy) = (qx - bx, qy - by);
        let (ix, iy) = (bx as i32, by as i32);
        let (a, b, c, d) = (texel(ix, iy), texel(ix + 1, iy), texel(ix, iy + 1), texel(ix + 1, iy + 1));
        std::array::from_fn::<f32, 3, _>(|k| {
            let top = a[k] + (b[k] - a[k]) * fx;
            let bottom = c[k] + (d[k] - c[k]) * fx;
            top + (bottom - top) * fy
        })
    };
    let step = [1.0 / size[0] as f32, 1.0 / size[1] as f32];
    let place = [(pixel[0] as f32 + 0.5) * step[0], (pixel[1] as f32 + 0.5) * step[1]];
    let (mut sum, mut total) = ([0.0f32; 3], 0.0f32);
    for y in -8..=8 {
        for x in -8..=8 {
            let tap = [x as f32 / 4.0, y as f32 / 4.0];
            let weight = (-0.5 * (tap[0] * tap[0] + tap[1] * tap[1])).exp();
            let read = bilinear(place[0] + tap[0] * spread[0] * step[0] * 8.0, place[1] + tap[1] * spread[1] * step[1] * 8.0);
            for k in 0..3 {
                sum[k] += read[k] * weight;
            }
            total += weight;
        }
    }
    let here = texel(pixel[0], pixel[1]);
    std::array::from_fn(|k| encode(here[k] + (sum[k] / total - here[k]) * cover))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::games::halo3::object_features::{Halo3ObjectFeatures, halo3_featured_object_frame};

    /// The program validates with its constants written in.
    #[test]
    fn the_blur_validates() {
        let source = blur_wgsl([0.5, 1.25], 0.75);
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("the blur validates");
    }

    /// The copy and the blur go right after the composite, reading the copy
    /// into the LDR target; no blur adds nothing (the control).
    #[test]
    fn the_blur_follows_the_composite() {
        let plain = halo3_featured_object_frame(&Halo3ObjectFeatures::default(), &CompositeSettings::default(), [0.0; 3], [64, 64]);
        let mut frame = plain.clone();
        add_screen_stages(&mut frame, Some(([0.5, 0.5], 1.0)));
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["albedo", "static lighting", "transparents", "composite", SCREEN_BLUR_COPY, SCREEN_BLUR]);
        let copy = frame.target_named(SCREEN_COPY).unwrap();
        assert_eq!(frame.stages[5].targets.inputs, [copy]);
        assert_eq!(frame.stages[5].targets.color, [TargetRef::Ldr]);
        let StageKind::FullScreen(id) = frame.stages[5].kind else { panic!("full screen") };
        assert!(frame.shaders.iter().any(|shader| shader.id() == id));
        let mut unblurred = plain.clone();
        add_screen_stages(&mut unblurred, None);
        assert_eq!(unblurred.stages.len(), plain.stages.len());
        assert_eq!(unblurred.targets.len(), plain.targets.len());
    }

    /// With screen shader slots after the composite, the blur goes after
    /// them (`render_screen_shaders`, then the blur). The control: without
    /// slots it follows the composite.
    #[test]
    fn the_blur_follows_the_screen_shaders() {
        use super::super::object_screen_shaders::{ENCODE_STAGES, ScreenShaderTargets, insert_slot_stages};
        let mut frame = halo3_featured_object_frame(&Halo3ObjectFeatures::default(), &CompositeSettings::default(), [0.0; 3], [64, 64]);
        let composite = frame.stages.iter().position(|stage| stage.name == "composite").unwrap();
        let targets = ScreenShaderTargets { copy: TargetRef::Frame(frame.targets.len() as u32), light: TargetRef::Frame(frame.targets.len() as u32 + 1) };
        let end = insert_slot_stages(&mut frame, composite + 1, 1, targets);
        add_screen_stages(&mut frame, Some(([0.5, 0.5], 1.0)));
        assert_eq!(frame.stages[end - 1].name, ENCODE_STAGES[0]);
        assert_eq!(frame.stages[end].name, SCREEN_BLUR_COPY);
        assert_eq!(frame.stages[end + 1].name, SCREEN_BLUR);
    }

    /// Over stripes of stored 0 and 1 (white at even columns), a blur a
    /// texel apart in light: the kernel's share of white encoded, near 188 in
    /// bytes, as `finish.rs`'s GL test measures for the light space; half
    /// covering a white column mixes light. The control: the encoded mean
    /// (near 128) is far off.
    #[test]
    fn the_blur_works_in_light() {
        let stripes = |at: [i32; 2]| if at[0] % 2 == 0 { [1.0; 3] } else { [0.0; 3] };
        let size = [32, 4];
        let whole = blur_pixel(stripes, size, [16, 2], [0.5, 0.5], 1.0)[0];
        let byte = (whole * 255.0).round() as i32;
        assert!((byte - 188).abs() <= 3, "{byte}");
        assert!((byte - 128).abs() > 40, "the control: the encoded mean");
        let half = blur_pixel(stripes, size, [16, 2], [0.5, 0.5], 0.5)[0];
        assert!(half > whole && half < 1.0, "half cover over white: {half}");
        let none = blur_pixel(stripes, size, [17, 2], [0.5, 0.5], 0.0)[0];
        assert_eq!(none, 0.0, "no cover leaves the picture");
    }

    /// Before any sample, the defaults: no blur, the default composite.
    #[test]
    fn unsampled_is_the_default() {
        let effects = Halo3ScreenEffects::default();
        assert_eq!(effects.blur(), None);
        assert_eq!(effects.composite_settings(), CompositeSettings::default());
        assert_eq!(effects.screen_shaders(), 0);
    }
}
