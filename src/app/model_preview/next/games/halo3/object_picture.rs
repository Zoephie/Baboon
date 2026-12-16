//! What Halo 3's and ODST's object view draws over its finished picture
//! besides the screen shaders and the blur: ODST's motion suck and VISR, the
//! GL preview's `H3Game::draw_picture_suck` and `draw_picture_vision`
//! (`h3/vision_pass.rs`, `suck.frag` and `vision.frag`, gone with GL), on
//! the wgpu object view.
//!
//! - **The suck** (`c_view::distortion_apply`'s `displacement_motion_blur`
//!   default_ps): where the screen effects pull the view (the sampled
//!   settings' `suck`, ODST's `motion suck` summed toward each effect,
//!   `Gen3ScreenSettings::accumulate`), each pixel smeared toward where it
//!   was before the world moved by that much: up to six steps, at most
//!   `rasterizer_globals`' `max blur` long, weighted away from the screen's
//!   centre by its `center falloff` (`H3MotionBlur`). First over the
//!   finished picture, before the screen shaders and the blur (GL's
//!   `before_screen_shaders` hook). The GL drew it with `FRAMEBUFFER_SRGB`
//!   on, reading an sRGB copy: it averages light, so the pass decodes each
//!   texel it reads and encodes what it writes, its alpha kept (GL's
//!   `color_mask(.., false)`). Only an object whose screen effects suck
//!   loads the globals' blur (`h3/object.rs`), as the GL drew it.
//! - **VISR** (`c_hud_camera_view`, `hud_camera_nightvision`'s default_ps;
//!   ODST's `vision_mode_render`, tag_test 0x14059BF10): while the vision
//!   value is above 0 (a screen effect's `vision mode`, or the View menu's
//!   VISR toggle, which is the player's: fully on), the depth's Laplacian
//!   over the game's depth (`GAME_NEAR`, `GAME_FAR`) outlines the object in
//!   its class's colours (`H3Vision`: the on-foot ping block, the class by
//!   `vision_class`), the ping sweeping out from the eye from when it came
//!   on (the GL slot's `vision_on_for`: zeroed each frame it is off, as
//!   `vision_mode_render` zeroes its sweep), all under the vision mode's
//!   `mask bitmap` over the whole picture. Last, after the blur, over the
//!   encoded picture (GL's `after_blur` with `FRAMEBUFFER_SRGB` off),
//!   blended `ONE, ONE_MINUS_SRC_ALPHA` (`_alpha_blend_multiply_add`,
//!   `odst::visr::visr_blend`). The mask goes into a frame target of its
//!   own size, written by [`VisrMaskPass`] before the stage, and is read
//!   bilinear (each texel decoded first when it is sRGB, as GL's sRGB
//!   texture filters light) with the bitmap's wrap; its top level only (a
//!   view smaller than the mask, which GL's trilinear read would minify,
//!   reads the top level here).
//!
//! A snapshot's tile places both by its window of the whole picture
//! (`held_bloom::hold_window`, GL's `bloom_window`): the suck's centre and
//! the mask are the picture's, not the tile's.
//!
//! Depth is the object view's (`DepthConvention::GlFixup`, reversed, 0
//! where nothing drew): positions come back through the inverse of the
//! view's own matrix, so the GL's depth (1 where nothing drew) reads as its
//! complement here.

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::bitmaps::bitmap_images::ImageTexels;
use blam_sim::render::render_view::camera_view_frame;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::effects::screen_effect::Gen3ScreenSettings;
use blam_sim::render::render_hud_camera_view_odst::{GAME_FAR, GAME_NEAR, H3MotionBlur, H3Vision, H3VisionConstants, inverted};
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::effects::held_bloom::hold_window;
use crate::app::model_preview::next::games::odst::visr::visr_blend;
use blam_render::rasterizer::PassState;
use crate::app::model_preview::next::host::object_view::{FramePass, FramePassCx};
use blam_render::render::FrameDesc;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;

/// The suck's stages and its copy of the picture.
pub const SUCK_COPY: &str = "picture suck copy";
pub const SUCK: &str = "picture suck";
/// VISR's stage and its mask's target.
pub const VISR: &str = "object visr";
pub const VISR_MASK: &str = "object visr mask";

/// Rows of constants each pass reads.
const SUCK_ROWS: usize = 11;
const VISR_ROWS: usize = 11;

const SUCK_WGSL: &str = r#"
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var depth: texture_2d<f32>;
struct SuckConstants {
    rows: array<vec4<f32>, 11>,
};
@group(0) @binding(2) var<uniform> k: SuckConstants;

fn decode(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

fn encode(light: vec3<f32>) -> vec3<f32> {
    let l = clamp(light, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = l * 12.92;
    let high = 1.055 * pow(l, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(high, low, l <= vec3<f32>(0.0031308));
}

@fragment
fn fs_halo3_picture_suck(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let size_i = vec2<i32>(textureDimensions(picture));
    let size = vec2<f32>(size_i);
    let at = vec2<i32>(frag.xy);
    let here = textureLoad(picture, at, 0);
    let center = decode(here.rgb);
    let window = k.rows[10];
    let whole = frag.xy / size * window.zw + window.xy;
    let from_center = (whole - vec2<f32>(0.5)) * sqrt(k.rows[9].yz);
    let weight = clamp(clamp(dot(from_center, from_center), 0.0, 1.0) - 0.1, 0.0, 1.0);
    var light = center;
    if (weight > 0.0) {
        let raw = textureLoad(depth, at, 0).r;
        let to_world = mat4x4<f32>(k.rows[0], k.rows[1], k.rows[2], k.rows[3]);
        let to_screen = mat4x4<f32>(k.rows[4], k.rows[5], k.rows[6], k.rows[7]);
        let place = to_world * vec4<f32>(frag.xy / size * 2.0 - vec2<f32>(1.0), raw * 2.0 - 1.0, 1.0);
        let before = to_screen * vec4<f32>(place.xyz / place.w + k.rows[8].xyz, 1.0);
        let delta = frag.xy - (before.xy / before.w * 0.5 + vec2<f32>(0.5)) * size;
        // Still and with no blur allowed is 0 / 0, which would poison the steps.
        let scale = clamp(k.rows[8].w / max(length(delta), 1e-6), 0.0, 1.0);
        let step_by = delta * k.rows[9].x * scale * weight;
        var sum = center;
        for (var i = 1; i <= 6; i++) {
            let there = clamp(vec2<i32>(frag.xy + step_by * f32(i)), vec2<i32>(0), size_i - vec2<i32>(1));
            sum += decode(textureLoad(picture, there, 0).rgb);
        }
        light = sum / 7.0;
    }
    return vec4<f32>(encode(light), here.a);
}
"#;

const VISR_WGSL: &str = r#"
@group(0) @binding(0) var depth: texture_2d<f32>;
@group(0) @binding(1) var mask: texture_2d<f32>;
struct VisrConstants {
    rows: array<vec4<f32>, 11>,
};
@group(0) @binding(2) var<uniform> k: VisrConstants;

fn raw_at(at: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(depth));
    return textureLoad(depth, clamp(at, vec2<i32>(0), size - vec2<i32>(1)), 0).r;
}

fn world_at(at: vec2<i32>, raw: f32) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(depth));
    let to_world = mat4x4<f32>(k.rows[0], k.rows[1], k.rows[2], k.rows[3]);
    let place = to_world * vec4<f32>((vec2<f32>(at) + vec2<f32>(0.5)) / size * 2.0 - vec2<f32>(1.0), raw * 2.0 - 1.0, 1.0);
    return place.xyz / place.w;
}

// The game's depth, which runs far to near (`vision.frag`'s `game_depth`):
// 0 where nothing drew.
fn game_depth(at: vec2<i32>) -> f32 {
    let raw = raw_at(at);
    if (raw <= 0.0) {
        return 0.0;
    }
    let along = dot(world_at(at, raw) - k.rows[4].xyz, k.rows[5].xyz);
    let near = k.rows[4].w;
    let far = k.rows[5].w;
    return near * (far - along) / (along * (far - near));
}

fn decode(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn wrapped(i: i32, n: i32, repeat: bool) -> i32 {
    if (repeat) {
        return ((i % n) + n) % n;
    }
    return clamp(i, 0, n - 1);
}

fn mask_texel(at: vec2<i32>, size: vec2<i32>) -> f32 {
    let p = vec2<i32>(wrapped(at.x, size.x, k.rows[10].y > 0.5), wrapped(at.y, size.y, k.rows[10].z > 0.5));
    let red = textureLoad(mask, p, 0).r;
    return select(red, decode(red), k.rows[10].x > 0.5);
}

// GL's LINEAR read of the mask's top level.
fn mask_at(uv: vec2<f32>) -> f32 {
    let size = vec2<i32>(textureDimensions(mask));
    let q = uv * vec2<f32>(size) - vec2<f32>(0.5);
    let base = floor(q);
    let f = q - base;
    let i = vec2<i32>(base);
    let a = mask_texel(i, size);
    let b = mask_texel(i + vec2<i32>(1, 0), size);
    let c = mask_texel(i + vec2<i32>(0, 1), size);
    let d = mask_texel(i + vec2<i32>(1, 1), size);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

@fragment
fn fs_odst_object_visr(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(frag.xy);
    let size = vec2<f32>(textureDimensions(depth));
    let raw = raw_at(at);
    let window = k.rows[9];
    let place = frag.xy / size * window.zw + window.xy;
    var cover = mask_at(vec2<f32>(place.x, 1.0 - place.y));
    if (raw <= 0.0 || cover <= 0.0) {
        discard;
    }
    let middle = game_depth(at);
    let laplacian = vec2<f32>(
        game_depth(at + vec2<i32>(1, 0)) + game_depth(at - vec2<i32>(1, 0)) - 2.0 * middle,
        game_depth(at + vec2<i32>(0, 1)) + game_depth(at - vec2<i32>(0, 1)) - 2.0 * middle);
    var gradient = clamp(length(laplacian) / middle, 0.0, 1.0);
    if (gradient <= 1.0 / 255.0) {
        discard;
    }
    let default_color = k.rows[7];
    let ping_color = k.rows[8];
    if (laplacian.x + laplacian.y > 0.0) {
        gradient = gradient * ping_color.a;
    }
    let ping = k.rows[6].yzw;
    let distance_away = length(world_at(at, raw) - k.rows[4].xyz);
    cover = cover * exp2(-pow(distance_away * k.rows[6].x, 8.0));
    let after = ping.x - distance_away;
    let boost = pow(clamp(1.0 + ping.z * after, 0.0, 1.0), 4.0) * step(distance_away, ping.x);
    cover = cover * step(distance_away, ping.y);
    return vec4<f32>(gradient * (default_color.rgb + ping_color.rgb * boost), default_color.a) * cover;
}
"#;

/// The suck's program (its values are constants, so one program).
pub fn suck_shader() -> ShaderStage {
    ShaderStage { label: "halo3 picture suck", source: StageSource::Wgsl(Arc::from(SUCK_WGSL)), entry: "fs_halo3_picture_suck".to_owned() }
}

/// VISR's program.
pub fn visr_shader() -> ShaderStage {
    ShaderStage { label: "odst object visr", source: StageSource::Wgsl(Arc::from(VISR_WGSL)), entry: "fs_odst_object_visr".to_owned() }
}

/// `matrix`'s columns as rows of a constant block.
fn columns(matrix: &[f32; 16]) -> [[f32; 4]; 4] {
    std::array::from_fn(|column| std::array::from_fn(|row| matrix[column * 4 + row]))
}

/// The view's matrix and its inverse, flattened column major; none for a
/// singular one.
fn matrices(view: &View) -> Option<([f32; 16], [f32; 16])> {
    let matrix: [f32; 16] = *view.view_projection().as_flattened().first_chunk()?;
    Some((matrix, inverted(&matrix)?))
}

/// The suck's constants: the view's way back to the world and out again,
/// what moved the view, the globals' blur and the picture's window.
pub fn suck_constants(view: &View, blur: &H3MotionBlur, moved: [f32; 3], window: [f32; 4]) -> Option<Vec<[f32; 4]>> {
    let (matrix, to_world) = matrices(view)?;
    let mut rows = Vec::with_capacity(SUCK_ROWS);
    rows.extend(columns(&to_world));
    rows.extend(columns(&matrix));
    rows.push([moved[0], moved[1], moved[2], blur.most_pixels]);
    rows.push([blur.step, blur.center_falloff[0], blur.center_falloff[1], 0.0]);
    rows.push(window);
    Some(rows)
}

/// VISR's constants: the view's way back to the world, the eye and the
/// game's planes, the ping and colours (`H3Vision::constants`), the
/// picture's window and how to read the mask.
pub fn visr_constants(view: &View, eye: [f32; 3], forward: [f32; 3], constants: &H3VisionConstants, window: [f32; 4], mask: MaskRead) -> Option<Vec<[f32; 4]>> {
    let (_, to_world) = matrices(view)?;
    let flag = |on: bool| if on { 1.0 } else { 0.0 };
    let mut rows = Vec::with_capacity(VISR_ROWS);
    rows.extend(columns(&to_world));
    rows.push([eye[0], eye[1], eye[2], GAME_NEAR]);
    rows.push([forward[0], forward[1], forward[2], GAME_FAR]);
    rows.push([constants.falloff, constants.ping[0], constants.ping[1], constants.ping[2]]);
    rows.push(constants.color);
    rows.push(constants.ping_color);
    rows.push(window);
    rows.push([flag(mask.srgb), flag(mask.repeat[0]), flag(mask.repeat[1]), 0.0]);
    Some(rows)
}

/// How the mask's texels read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MaskRead {
    pub srgb: bool,
    pub repeat: [bool; 2],
}

/// The vision mode's mask, as its frame target takes it: RGBA8, a row
/// after another from its top.
#[derive(Clone)]
pub struct VisrMask {
    pub size: [u32; 2],
    pub rgba: Arc<[u8]>,
    pub read: MaskRead,
}

impl VisrMask {
    /// `vision`'s mask bitmap, flat and whole; none otherwise (GL drew no
    /// VISR without its mask).
    pub fn of(vision: &H3Vision) -> Option<Self> {
        let (image, texels, _) = vision.mask()?;
        let Image::Flat(flat) = &**image else { return None };
        if !image.whole() || flat.width == 0 || flat.height == 0 {
            return None;
        }
        let rgba: &Vec<u8> = &flat.rgba;
        Some(Self {
            size: [flat.width as u32, flat.height as u32],
            rgba: Arc::from(&rgba[..flat.width * flat.height * 4]),
            read: MaskRead { srgb: *texels == ImageTexels::Srgb, repeat: [flat.repeat_x, flat.repeat_y] },
        })
    }
}

/// Writes the mask into its frame target, before the VISR stage reads it.
pub struct VisrMaskPass {
    pub target: TargetRef,
    pub mask: VisrMask,
}

impl FramePass for VisrMaskPass {
    fn encode(&self, cx: &mut FramePassCx<'_>) -> Result<(), String> {
        let texture = cx.texture(self.target).ok_or("the VISR mask's target is missing")?;
        let [width, height] = self.mask.size;
        if texture.width() != width || texture.height() != height {
            return Err(format!("the VISR mask's target is {}×{}, not the mask's {width}×{height}", texture.width(), texture.height()));
        }
        cx.gpu.queue.write_texture(
            texture.as_image_copy(),
            &self.mask.rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        Ok(())
    }
}

/// What a bake decided to draw over the picture.
#[derive(Clone, Default)]
pub struct PicturePlan {
    /// The suck's constants.
    pub suck: Option<Arc<[[f32; 4]]>>,
    /// VISR's constants and mask.
    pub visr: Option<(Arc<[[f32; 4]]>, VisrMask)>,
}

/// The vision clock: when VISR was last seen on, and for how long it had
/// been (the GL slot's `vision_clock`).
#[derive(Default)]
struct Clock(Option<(f32, f32)>);

impl Clock {
    /// How long VISR has been on as of `time`, the clock kept running while
    /// time goes on and started over when it goes back.
    fn on_for(&mut self, time: f32) -> f32 {
        let on_for = match self.0 {
            Some((last, seconds)) if time >= last => seconds + (time - last),
            _ => 0.0,
        };
        self.0 = Some((time, on_for));
        on_for
    }
}

/// The object's picture effects, decided at each bake (module doc).
#[derive(Default)]
pub struct Halo3PictureEffects {
    state: Mutex<(Clock, PicturePlan)>,
}

/// The vision value a frame draws VISR at: the screen effects', or fully on
/// with the View menu's toggle.
pub(in crate::app::model_preview) fn vision_amount(frame: &ModelGpuFrame, screen: &Gen3ScreenSettings) -> f32 {
    if frame.visr { screen.vision().max(1.0) } else { screen.vision() }
}

impl Halo3PictureEffects {
    /// Decide what `frame` draws over its picture, at `size`, from the
    /// screen effects' sampled `screen`.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, screen: &Gen3ScreenSettings, size: [u32; 2]) {
        let view = View::of_orbit(&frame.camera, size);
        let window = hold_window();
        let h3 = &frame.preview.h3;
        let suck = h3.motion_blur.zip(screen.suck()).and_then(|(blur, moved)| suck_constants(&view, &blur, moved, window)).map(Arc::from);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let amount = vision_amount(frame, screen);
        let visr = if amount > 0.0 && let Some(vision) = h3.vision.as_deref() {
            let on_for = state.0.on_for(frame.time);
            let looking = camera_view_frame(&frame.camera);
            VisrMask::of(vision).and_then(|mask| {
                let constants = vision.constants(amount, on_for);
                visr_constants(&view, looking.eye, looking.forward, &constants, window, mask.read).map(|rows| (Arc::from(rows), mask))
            })
        } else {
            // `vision_mode_render` zeroes its sweep on every frame VISR is
            // off, so the first sweep comes up from nothing again.
            state.0 = Clock::default();
            None
        };
        state.1 = PicturePlan { suck, visr };
    }

    /// What the last bake decided.
    pub fn plan(&self) -> PicturePlan {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).1.clone()
    }
}

/// `plan` into `desc` (module doc): the suck right after the composite
/// (before the screen shaders' slots and the blur), VISR last, reading its
/// mask's target ([`picture_mask_pass`] writes it).
pub fn add_picture_stages(desc: &mut FrameDesc, plan: &PicturePlan) {
    if let Some(constants) = &plan.suck {
        let copy = TargetRef::Frame(desc.targets.len() as u32);
        desc.targets.push(TargetDesc { name: SUCK_COPY, format: wgpu::TextureFormat::Rgba8Unorm, size: None });
        let shader = suck_shader();
        let at = desc.stages.iter().position(|stage| stage.name == "composite").map_or(desc.stages.len(), |at| at + 1);
        let stages = [
            StageDesc { name: SUCK_COPY, kind: StageKind::Copy { from: TargetRef::Ldr.index(), to: copy.index() }, ..StageDesc::default() },
            StageDesc {
                name: SUCK,
                kind: StageKind::FullScreenWith { fragment: shader.id(), constants: Arc::clone(constants) },
                targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: vec![copy, TargetRef::Depth] },
                ..StageDesc::default()
            },
        ];
        for (offset, stage) in stages.into_iter().enumerate() {
            desc.stages.insert(at + offset, stage);
        }
        desc.shaders.push(shader);
    }
    if let Some((constants, mask)) = &plan.visr {
        let target = TargetRef::Frame(desc.targets.len() as u32);
        desc.targets.push(TargetDesc { name: VISR_MASK, format: wgpu::TextureFormat::Rgba8Unorm, size: Some(mask.size) });
        let shader = visr_shader();
        desc.stages.push(StageDesc {
            name: VISR,
            kind: StageKind::FullScreenWith { fragment: shader.id(), constants: Arc::clone(constants) },
            targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: vec![TargetRef::Depth, target] },
            state_override: Some(PassState::blended(visr_blend())),
            ..StageDesc::default()
        });
        desc.shaders.push(shader);
    }
}

/// The pass that writes VISR's mask into its target, just before the VISR
/// stage of `desc` (which [`add_picture_stages`] made from `plan`).
pub(in crate::app::model_preview) fn picture_mask_pass(desc: &FrameDesc, plan: &PicturePlan) -> Option<(usize, Arc<dyn FramePass>)> {
    let (_, mask) = plan.visr.as_ref()?;
    let at = desc.stages.iter().position(|stage| stage.name == VISR)?;
    let target = desc.target_named(VISR_MASK)?;
    Some((at, Arc::new(VisrMaskPass { target, mask: mask.clone() })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::common::camera::ModelGpuCamera;
    use blam_sim::render::render_view::mat_vec;
    use crate::app::model_preview::next::games::halo3::object_features::{Halo3ObjectFeatures, halo3_featured_object_frame};
    use crate::app::model_preview::next::games::halo3::object_frame::CompositeSettings;
    use crate::app::model_preview::next::games::halo3::object_screen::{SCREEN_BLUR, add_screen_stages};

    fn validates(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("{e:?}"));
    }

    /// Both programs are valid WGSL.
    #[test]
    fn the_programs_validate() {
        validates(SUCK_WGSL);
        validates(VISR_WGSL);
    }

    fn camera() -> ModelGpuCamera {
        ModelGpuCamera { center: [1.0, -2.0, 0.5], scale: 1.7, yaw: 0.6, pitch: -0.3, clip_scale: [0.4, 0.7], clip_offset: [0.0, 0.0], depth_scale: 0.02, depth_map: [0.9, -0.1], perspective: 0.08 }
    }

    /// The shaders' way back to the world (`to_world` over the pixel's
    /// place and its stored depth, `* 2 - 1` each) undoes the object view's
    /// own projection, reversed depth and all: a point drawn at a pixel and
    /// depth comes back where it was. The control: reading the depth the
    /// GL's way round (its complement) lands elsewhere.
    #[test]
    fn the_way_back_undoes_the_object_view() {
        let size = [320, 240];
        let view = View::of_orbit(&camera(), size);
        let (_, to_world) = matrices(&view).expect("an invertible view");
        let to_world = columns(&to_world);
        let back = |pixel: [f32; 2], raw: f32| {
            let ndc = [pixel[0] / size[0] as f32 * 2.0 - 1.0, pixel[1] / size[1] as f32 * 2.0 - 1.0, raw * 2.0 - 1.0, 1.0];
            let p = mat_vec(&to_world, ndc);
            [p[0] / p[3], p[1] / p[3], p[2] / p[3]]
        };
        for point in [[1.0, -2.0, 0.5], [1.5, -1.0, 0.0], [0.2, -2.5, 1.0]] {
            let (pixel, raw) = crate::app::model_preview::next::effects::flare_occlusion::project(&view, point).expect("in front of the eye");
            assert!(raw > 0.0 && raw < 1.0, "{raw}");
            let again = back(pixel, raw);
            let off: f32 = (0..3).map(|k| (again[k] - point[k]).abs()).sum();
            assert!(off < 1e-3, "{point:?} came back at {again:?}");
            let wrong = back(pixel, 1.0 - raw);
            let off: f32 = (0..3).map(|k| (wrong[k] - point[k]).abs()).sum();
            assert!(off > 1e-2, "the GL's depth reads back the same: {wrong:?}");
        }
    }

    fn mask() -> VisrMask {
        VisrMask { size: [4, 2], rgba: Arc::from(vec![255u8; 32]), read: MaskRead::default() }
    }

    /// The suck goes right after the composite, ahead of the blur, reading
    /// its copy of the picture and the depth; VISR goes last, blended
    /// `ONE, ONE_MINUS_SRC_ALPHA`, reading the depth and its mask's target,
    /// which its pass writes just before it. The control: an empty plan
    /// adds nothing, and no pass.
    #[test]
    fn the_suck_follows_the_composite_and_visr_goes_last() {
        let plain = halo3_featured_object_frame(&Halo3ObjectFeatures::default(), &CompositeSettings::default(), [0.0; 3], [64, 64]);
        let mut frame = plain.clone();
        add_screen_stages(&mut frame, Some(([0.5, 0.5], 1.0)));
        let view = View::of_orbit(&camera(), [64, 64]);
        let blur = H3MotionBlur { most_pixels: 4.0, step: 0.5, center_falloff: [7.0, 7.0] };
        let suck = suck_constants(&view, &blur, [0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]).unwrap();
        assert_eq!(suck.len(), SUCK_ROWS);
        let constants = H3VisionConstants { falloff: 0.1, ping: [1.0, 2.0, -0.5], color: [1.0; 4], ping_color: [0.5; 4] };
        let visr = visr_constants(&view, [0.0; 3], [0.0, 1.0, 0.0], &constants, [0.0, 0.0, 1.0, 1.0], MaskRead::default()).unwrap();
        assert_eq!(visr.len(), VISR_ROWS);
        let plan = PicturePlan { suck: Some(Arc::from(suck)), visr: Some((Arc::from(visr), mask())) };
        add_picture_stages(&mut frame, &plan);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no {name} in {names:?}"));
        assert_eq!(at(SUCK_COPY), at("composite") + 1);
        assert_eq!(at(SUCK), at(SUCK_COPY) + 1);
        assert!(at(SUCK) < at(SCREEN_BLUR));
        assert_eq!(at(VISR), names.len() - 1);
        let copy = frame.target_named(SUCK_COPY).unwrap();
        assert_eq!(frame.stages[at(SUCK)].targets.inputs, [copy, TargetRef::Depth]);
        let mask_target = frame.target_named(VISR_MASK).unwrap();
        assert_eq!(frame.stages[at(VISR)].targets.inputs, [TargetRef::Depth, mask_target]);
        assert_eq!(frame.targets[mask_target.index() as usize - 3].size, Some([4, 2]));
        let blend = frame.stages[at(VISR)].state_override.as_ref().unwrap().blend[0].state().unwrap();
        assert_eq!((blend.color.src_factor, blend.color.dst_factor), (wgpu::BlendFactor::One, wgpu::BlendFactor::OneMinusSrcAlpha));
        let (pass_at, _) = picture_mask_pass(&frame, &plan).expect("the mask's pass");
        assert_eq!(pass_at, at(VISR));
        for stage in [SUCK, VISR] {
            let StageKind::FullScreenWith { fragment, .. } = &frame.stages[at(stage)].kind else { panic!("{stage}: full screen with constants") };
            assert!(frame.shaders.iter().any(|shader| shader.id() == *fragment));
        }
        let mut unchanged = plain.clone();
        add_picture_stages(&mut unchanged, &PicturePlan::default());
        assert_eq!(unchanged.stages.len(), plain.stages.len());
        assert_eq!(unchanged.targets.len(), plain.targets.len());
        assert!(picture_mask_pass(&unchanged, &PicturePlan::default()).is_none());
    }

    /// The vision clock runs on while time does and starts over when it
    /// goes back (the GL slot's `vision_on_for`).
    #[test]
    fn the_vision_clock_runs_on_and_starts_over() {
        let mut clock = Clock::default();
        assert_eq!(clock.on_for(5.0), 0.0, "it comes on");
        assert_eq!(clock.on_for(5.5), 0.5);
        assert_eq!(clock.on_for(7.0), 2.0);
        assert_eq!(clock.on_for(1.0), 0.0, "time went back");
        assert_eq!(clock.on_for(1.25), 0.25);
    }

    #[cfg(target_os = "macos")]
    mod gpu {
        use super::super::*;
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::app::model_preview::harness::shot::{Shot, ShotOptions, shot_frame};
        use blam_render::harness::device::gpu_for;
        use crate::app::model_preview::next::harness::object_shot::ObjectRig;
        use crate::core::game::GameId;

        const SIZE: [u32; 2] = [320, 240];
        const ROOKIE: &str = "objects\\characters\\odst\\odst";

        fn rookie(source: &crate::core::source::TagSource) -> ModelGpuFrame {
            let shot = Shot { model: ROOKIE.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("biped".to_owned()) };
            shot_frame(source, &shot, &ShotOptions::new(GameId::Halo3Odst)).frame
        }

        fn pixels(ldr: &[u8]) -> impl Iterator<Item = (usize, &[u8; 4])> {
            ldr.as_chunks::<4>().0.iter().enumerate()
        }

        /// VISR over ODST's Rookie, toggled on as the View menu does, three
        /// seconds after it came on: the outline adds light at the
        /// biped's edges and darkens nothing (every class of the kit's
        /// vision mode has alpha 0). The control: off draws the plain
        /// picture, the same before and after VISR was on.
        #[test]
        fn visr_outlines_an_odst_object_only_while_on() {
            let Some(source) = kit_source(GameId::Halo3Odst) else {
                eprintln!("skipping: no ODST kit");
                return;
            };
            let Some(gpu) = gpu_for("visr_outlines_an_odst_object_only_while_on") else { return };
            let mut frame = rookie(&source);
            let vision = frame.preview.h3.vision.clone().expect("ODST's globals name a vision mode");
            assert!(VisrMask::of(&vision).is_some(), "the vision mode's mask reads");
            frame.time = 3.0;
            let mut rig = ObjectRig::build(gpu, Some(&source), &frame).expect("the draws build");
            let off = rig.shoot(gpu, &frame, SIZE);
            let mut on = frame.clone();
            on.visr = true;
            on.time = 0.0;
            rig.shoot(gpu, &on, SIZE);
            on.time = 3.0;
            let visr = rig.shoot(gpu, &on, SIZE);
            assert!(visr.stats.errors.is_empty(), "{:?}", visr.stats.errors);
            let again = rig.shoot(gpu, &frame, SIZE);
            assert_eq!(off.ldr, again.ldr, "off draws the plain picture after VISR was on");
            let mut changed = 0;
            for ((_, before), (_, after)) in pixels(&off.ldr).zip(pixels(&visr.ldr)) {
                if before[..3] != after[..3] {
                    changed += 1;
                    assert!((0..3).all(|k| after[k] >= before[k]), "VISR darkened {before:?} to {after:?}");
                }
            }
            eprintln!("NOTE VISR changed {changed} of {} pixels", SIZE[0] * SIZE[1]);
            assert!(changed > 200, "VISR outlined {changed} pixels");
        }

        /// ODST's stamina effect (`motion suck` 0.15) just ahead of the eye
        /// pulls the view, and the suck smears the picture away from its
        /// centre: pixels change, none in the middle (`center falloff`,
        /// within which the weight is 0). The control: the same effect with
        /// no motion blur loaded (as an object whose effects do not suck)
        /// draws no suck.
        #[test]
        fn the_motion_suck_smears_away_from_the_centre() {
            let Some(source) = kit_source(GameId::Halo3Odst) else {
                eprintln!("skipping: no ODST kit");
                return;
            };
            let Some(gpu) = gpu_for("the_motion_suck_smears_away_from_the_centre") else { return };
            let mut frame = rookie(&source);
            let reader = crate::app::model_preview::load::TagReader::new(&source);
            let looking = camera_view_frame(&frame.camera);
            let ahead = std::array::from_fn(|k| looking.eye[k] + looking.forward[k] * 0.25);
            let effect = blam_sim::effects::screen_effect::Gen3ScreenEffectAt::sucking_at(&reader, "objects\\characters\\odst_recon\\fx\\stamina_effect\\stamina_effect", ahead).expect("the stamina effect sucks");
            let blur = blam_sim::render::render_hud_camera_view_odst::read_h3_motion_blur(&reader).expect("the globals' motion blur");
            {
                let preview = Arc::make_mut(&mut frame.preview);
                preview.gen3.screen_effects.push(effect);
                preview.h3.motion_blur = None;
            }
            frame.time = 1.0;
            let mut still = ObjectRig::build(gpu, Some(&source), &frame).expect("the draws build");
            let plain = still.shoot(gpu, &frame, SIZE);
            let mut sucking = frame.clone();
            Arc::make_mut(&mut sucking.preview).h3.motion_blur = Some(blur);
            let mut rig = ObjectRig::build(gpu, Some(&source), &sucking).expect("the draws build");
            let sucked = rig.shoot(gpu, &sucking, SIZE);
            assert!(sucked.stats.errors.is_empty(), "{:?}", sucked.stats.errors);
            let falloff = blur.center_falloff.map(f32::sqrt);
            let (mut changed, mut middle) = (0, 0);
            for ((at, before), (_, after)) in pixels(&plain.ldr).zip(pixels(&sucked.ldr)) {
                let place = [(at as u32 % SIZE[0]) as f32 + 0.5, (at as u32 / SIZE[0]) as f32 + 0.5];
                let from = [(place[0] / SIZE[0] as f32 - 0.5) * falloff[0], (place[1] / SIZE[1] as f32 - 0.5) * falloff[1]];
                let near_middle = from[0] * from[0] + from[1] * from[1] < 0.09;
                let differs = (0..3).any(|k| before[k].abs_diff(after[k]) > 1);
                changed += usize::from(differs);
                middle += usize::from(differs && near_middle);
            }
            eprintln!("NOTE the suck changed {changed} pixels, {middle} near the middle");
            assert_eq!(middle, 0, "the middle is left as it was");
            assert!(changed > 200, "the suck smeared {changed} pixels");
        }
    }
}
