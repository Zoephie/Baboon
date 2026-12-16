//! Reach's area screen effects on the wgpu object frame (S2-RE): the GL
//! preview's per-frame `screen_effect_sample` (`gen3_screen_settings` over
//! the object's screen effects, `Gen3State`'s frame setup) and the final
//! composite that reads it, its noise included (`ReachGame::draw_composite`,
//! `reach/shaders/composite.frag`, MCC `final_composite` / `apply_noise`,
//! `sub_1408428C0` into `sub_140841DE0`).
//!
//! Without screen effects the object frame composites with the fixed WGSL
//! stage (`object_frame::reach_composite_stage`, the settings written in as
//! constants). With them the settings change by the frame (their effects'
//! ages, the camera's place), so the composite becomes a draw over a
//! full-screen triangle whose block carries them ([`ReachScreenComposite`]):
//!
//! - **Settings** (`gen3_screen_settings`): every screen effect of the
//!   preview from the frame's camera at its time, the onsets kept here as
//!   the GL slot keeps them. Their stops expose every pass of the frame (the
//!   materials, the lights, the shield: `ReachGame::stops`), as the GL
//!   preview hands them to `setup_camera_fx_parameters` before anything
//!   draws.
//! - **Composite**: `(accumulation + bloom) × 8`, `pow(x, ½ gamma)`, the
//!   colour matrix, clamped, then `apply_noise`: the noise map (the
//!   `rasterizer_globals` default bitmap `monochrome noise for screen effect`,
//!   `ReachFeatures::screen_noise`) tiled a texel a pixel, point sampled and
//!   wrapped (sampler 7), its blue at this frame's offset; `color × (shade ·
//!   2·bright + 1 − bright) + shade · dark` (`reach_noise_params`). With no
//!   map, no noise (`[0, 0, 1, 0]`). Alpha is 1 where the object laid depth.
//! - **The noise's frame** (`reach_noise_offset`): the GL preview counts the
//!   composites it has drawn (`noise_frame`), so its noise moves on every
//!   repaint, a still too. A still here holds one moment: the frame is
//!   `1 + ⌊60·t⌋` of the preview's time ([`noise_frame_at`]), so at rest it
//!   is the GL preview's first composite (`[not matched: a GL preview
//!   repainted at one time, whose noise moves; the gate shoots GL's first
//!   composite]`).

use std::sync::{Arc, Mutex, PoisonError};

use super::level_frame::BLOOM_RESULT;
use super::lights::screen_triangle;
use super::shadows::{DRAW_HEADER_WGSL, RECORDS_WGSL, block, wgsl_stage};
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::bitmaps::bitmap_images::ImageTexels;
use blam_sim::math::random_math::hashed_real;
use blam_sim::render::render_view::camera_view_frame;
use blam_sim::effects::effects::EffectOnsets;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::effects::screen_effect::Gen3ScreenSettings;
use blam_sim::effects::screen_effect::gen3_screen_settings;
use crate::app::model_preview::gen3::frame_values::HALF_LENS;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::cache::texture_cache::OwnedTexture;
use blam_render::cache::texture_cache::TextureKey;
use blam_render::cache::texture_cache::TextureSource;
use crate::app::model_preview::next::games::halo3::level_frame::constant_texture;
use crate::app::model_preview::next::games::halo3::object_frame::composite_state;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::TextureKind;
use blam_render::rasterizer::VertexLayoutId;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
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
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;
use blam_sim::render::render_exposure::REACH_DARK_MULTIPLIER;
use blam_sim::render::screen_postprocess_reach::{reach_composite_gamma, reach_noise_offset, reach_noise_params};
use blam_shade::interface::TextureKind as InterfaceTextureKind;

/// The composite's entry.
pub const SCREEN_COMPOSITE: EntryName = EntryName("reach_object_screen_composite");

/// The composite's triangle: a full-screen quad a game's frame draws in its
/// own stage (`DrawableTags::SCREEN`, which no other stage of the Reach
/// object frame selects).
pub const SCREEN_COMPOSITE_TAGS: DrawableTags = DrawableTags::SCREEN;

/// The noise's frame for a still at `time` (module doc).
pub fn noise_frame_at(time: f32) -> u32 {
    1 + (time.max(0.0) * 60.0).floor() as u32
}

/// What the composite reads for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompositeValues {
    /// The colour matrix's rows (`Gen3ScreenSettings::color_matrix`).
    pub hue: [[f32; 4]; 4],
    /// `gamma.z`: half the settings' gamma.
    pub gamma: f32,
    pub view_scale: f32,
    /// `noise_params` ([`reach_noise_params`]).
    pub noise_params: [f32; 4],
    /// `noise_offset` ([`reach_noise_offset`]).
    pub noise_offset: [f32; 2],
}

impl CompositeValues {
    /// `screen`'s composite, the noise drawn when the map is (`noise`) at
    /// frame `frame`.
    pub fn of(screen: &Gen3ScreenSettings, noise: bool, frame: u32) -> Self {
        let [bright, dark] = if noise { screen.noise() } else { [0.0; 2] };
        let random = [0, 1].map(|salt| hashed_real(frame as f32, salt));
        Self {
            hue: screen.color_matrix(),
            gamma: reach_composite_gamma(screen.gamma()),
            view_scale: screen.view_scale(HALF_LENS),
            noise_params: reach_noise_params(bright, dark),
            noise_offset: reach_noise_offset(frame, random),
        }
    }

    /// The block after the header, in the WGSL `Draw`'s order: the matrix
    /// by columns (WGSL's `v * M` takes column `j` for output `j`, as GL's
    /// `vec4 * hue_saturation` does with the columns it uploads), then the
    /// settings, the noise's parameters and offset.
    pub fn floats(&self, bloomed: bool) -> Vec<f32> {
        let mut out = Vec::with_capacity(16 + 12);
        // Column by column, as the shader's matrix reads them.
        for column in 0..4 {
            out.extend(self.hue.iter().map(|row| row[column]));
        }
        out.extend([self.gamma, self.view_scale, REACH_DARK_MULTIPLIER, if bloomed { 1.0 } else { 0.0 }]);
        out.extend(self.noise_params);
        out.extend([self.noise_offset[0], self.noise_offset[1], 0.0, 0.0]);
        out
    }
}

const COMPOSITE_MEMBERS: &str = r"    hue: mat4x4<f32>,
    // x: gamma.z, y: view_scale, z: the dark multiplier, w: bloomed.
    settings: vec4<f32>,
    noise_params: vec4<f32>,
    // xy: the noise's offset.
    noise_offset: vec4<f32>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var accumulation: texture_2d<f32>;
@group(1) @binding(2) var scene_depth: texture_2d<f32>;
@group(1) @binding(4) var bloom: texture_2d<f32>;
@group(1) @binding(6) var noise: texture_2d<f32>;
";

/// `composite.frag` in WGSL (as `reach_bloomed_composite_stage`, the
/// settings from the block), then `apply_noise`.
const COMPOSITE_BODY: &str = r"
struct VsOut {
    @builtin(position) clip: vec4<f32>,
};

@vertex
fn vs_composite(@location(0) position: vec3<f32>) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(position.xy, 0.0, 1.0);
    return out;
}

fn bloom_at(uv: vec2<f32>) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(bloom));
    let p = uv * vec2<f32>(size) - vec2<f32>(0.5);
    let base = floor(p);
    let f = p - base;
    let i0 = vec2<i32>(base);
    let hi = size - vec2<i32>(1);
    let a = textureLoad(bloom, clamp(i0, vec2<i32>(0), hi), 0).rgb;
    let b = textureLoad(bloom, clamp(i0 + vec2<i32>(1, 0), vec2<i32>(0), hi), 0).rgb;
    let c = textureLoad(bloom, clamp(i0 + vec2<i32>(0, 1), vec2<i32>(0), hi), 0).rgb;
    let d = textureLoad(bloom, clamp(i0 + vec2<i32>(1, 1), vec2<i32>(0), hi), 0).rgb;
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

@fragment
fn fs_composite(i: VsOut) -> @location(0) vec4<f32> {
    let frag = i.clip.xy;
    let size = vec2<f32>(textureDimensions(accumulation));
    var place = frag / size;
    place = (place - vec2<f32>(0.5)) * draw.settings.y + vec2<f32>(0.5);
    let texel = clamp(vec2<i32>(floor(place * size)), vec2<i32>(0), vec2<i32>(size) - vec2<i32>(1));
    var accumulated = textureLoad(accumulation, texel, 0);
    if (place.x < 0.0 || place.x > 1.0 || place.y < 0.0 || place.y > 1.0) {
        accumulated = vec4<f32>(0.0);
    }
    let drawn = textureLoad(scene_depth, texel, 0).r > 0.0;
    var light = accumulated.rgb;
    if (draw.settings.w > 0.5) {
        light = light + bloom_at(place);
    }
    let combined = max(light * draw.settings.z, vec3<f32>(0.0));
    let raised = select(pow(combined, vec3<f32>(draw.settings.x)), vec3<f32>(0.0), combined <= vec3<f32>(0.0));
    var color = clamp((vec4<f32>(raised, 1.0) * draw.hue).rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    // `apply_noise`: the map tiled a texel a pixel, point sampled and
    // wrapped, at this frame's offset.
    let noise_size = vec2<f32>(textureDimensions(noise));
    let at = floor(frag + draw.noise_offset.xy * noise_size);
    let wrapped = vec2<i32>(at - noise_size * floor(at / noise_size));
    let shade = textureLoad(noise, wrapped, 0).z;
    let n = shade * draw.noise_params.xy + draw.noise_params.zw;
    color = color * n.x + n.y;
    return vec4<f32>(color, select(accumulated.a, 1.0, drawn));
}
";

/// The composite's whole WGSL source.
pub fn screen_composite_source() -> String {
    format!("struct Draw {{\n{DRAW_HEADER_WGSL}{COMPOSITE_MEMBERS}{RECORDS_WGSL}{COMPOSITE_BODY}")
}

/// A flat map's top level as `upload_image_linear` stores it (its texels'
/// format), for the composite's point reads.
struct NoiseSource {
    image: Arc<Image>,
    texels: ImageTexels,
}

impl TextureSource for NoiseSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        let Image::Flat(image) = &*self.image else {
            return Err("a screen noise map that is not flat".to_owned());
        };
        if !self.image.whole() {
            return Err("a screen noise map short of its size".to_owned());
        }
        let format = match self.texels {
            ImageTexels::Linear => wgpu::TextureFormat::Rgba8Unorm,
            ImageTexels::Srgb => wgpu::TextureFormat::Rgba8UnormSrgb,
            ImageTexels::Signed => wgpu::TextureFormat::Rgba8Snorm,
        };
        Ok(OwnedTexture::Raw {
            format,
            kind: TextureKind::D2,
            width: image.width as u32,
            height: image.height as u32,
            mips: 1,
            order: blam_tags::bitmap::SubresourceOrder::ChainMajor,
            bytes: image.rgba.to_vec(),
        })
    }
}

/// The frame's noise map as the composite binds it, or none.
fn noise_texture(frame: &ModelGpuFrame) -> Option<MaterialTexture> {
    let (image, texels, _) = frame.preview.reach.screen_noise.as_ref()?;
    // The game's noise map at its own size, from its stored blocks
    // (H4-WARTHOG); the composite reads its level 0 by its own dimensions.
    if let Some((key, source)) = crate::app::model_preview::next::games::halo3::materials::stored_blocks_texture(image, *texels, false) {
        return Some(MaterialTexture { key, sampler: SamplerState::point_clamp(), source });
    }
    let key = TextureKey::new(&format!("<reach screen noise {:x}>\\{texels:?}", Arc::as_ptr(image) as usize), 0);
    Some(MaterialTexture { key, sampler: SamplerState::point_clamp(), source: Arc::new(NoiseSource { image: Arc::clone(image), texels: *texels }) })
}

/// The composite's pass over the screen.
pub struct ReachScreenComposite {
    values: Mutex<Option<CompositeValues>>,
    /// The bloom's last level, when the frame blooms.
    bloom: Option<TargetRef>,
    noise: Option<MaterialTexture>,
    layout: VertexLayoutId,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl MaterialPasses for ReachScreenComposite {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == SCREEN_COMPOSITE).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: self.layout, interface: None, state: composite_state() })
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        let point = SamplerState::point_clamp();
        let black = || constant_texture(InterfaceTextureKind::D2, [0, 0, 0, 255]);
        vec![
            MaterialTexture::frame(TargetRef::Hdr, point),
            MaterialTexture::frame(TargetRef::Depth, point),
            self.bloom.map_or_else(black, |target| MaterialTexture::frame(target, point)),
            self.noise.clone().unwrap_or_else(black),
        ]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = (entry, draw);
        let values = self.values.lock().unwrap_or_else(PoisonError::into_inner).unwrap_or_else(|| CompositeValues::of(&Gen3ScreenSettings::default(), false, 1));
        block(&values.floats(self.bloom.is_some()))
    }
}

/// The composite's stage, in place of the frame's full-screen one: onto
/// the picture cleared to `background`, premultiplied over it (Halo 3's
/// composite state, Reach's too).
pub fn screen_composite_stage(background: [f32; 3]) -> StageDesc {
    let [r, g, b] = background.map(f64::from);
    StageDesc {
        name: "composite",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: None, stencil: None }),
        select: Select { tags: SCREEN_COMPOSITE_TAGS, pass: PassFilter::All },
        entry: SCREEN_COMPOSITE,
        order: DrawOrder::StateSorted,
        state_override: Some(composite_state()),
        ..StageDesc::default()
    }
}

/// The object's area screen effects in its scene: the composite's triangle,
/// and the onsets the effects' ages count from.
pub struct ObjectScreen {
    composite: Arc<ReachScreenComposite>,
    pub instance: u32,
    onsets: Mutex<EffectOnsets>,
}

impl ObjectScreen {
    /// The composite's triangle in `scene`, if `frame`'s object has screen
    /// effects; `bloomed` binds the bloom's last level.
    pub(in crate::app::model_preview) fn build(scene: &mut Scene, frame: &ModelGpuFrame, bloomed: bool) -> Option<Self> {
        if frame.preview.gen3.screen_effects.is_empty() {
            return None;
        }
        let source: Arc<str> = Arc::from(screen_composite_source());
        let layout = screen_triangle(MaterialId(0)).layout.id();
        let composite = Arc::new(ReachScreenComposite {
            values: Mutex::new(None),
            bloom: bloomed.then_some(BLOOM_RESULT),
            noise: noise_texture(frame),
            layout,
            vertex: wgsl_stage("reach object screen composite", &source, "vs_composite"),
            fragment: wgsl_stage("reach object screen composite", &source, "fs_composite"),
        });
        let material = MaterialId(scene.materials.len() as u32);
        scene.materials.push(MaterialEntry { passes: composite.clone() });
        scene.meshes.push(MeshEntry { desc: screen_triangle(material) });
        scene.instances.push(Instance {
            mesh: MeshId((scene.meshes.len() - 1) as u32),
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: SCREEN_COMPOSITE_TAGS,
            pick: PickId::NONE,
        });
        Some(Self { composite, instance: (scene.instances.len() - 1) as u32, onsets: Mutex::new(EffectOnsets::default()) })
    }

    /// `frame`'s screen settings (`gen3_screen_settings`, module doc), the
    /// composite's values set from them.
    pub(in crate::app::model_preview) fn update(&self, frame: &ModelGpuFrame) -> Gen3ScreenSettings {
        let mut onsets = self.onsets.lock().unwrap_or_else(PoisonError::into_inner);
        let values = |object: u8| frame.function_values_of_object(object);
        let view = camera_view_frame(&frame.camera);
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let (screen, _) = gen3_screen_settings(&frame.preview.gen3.screen_effects, values, &mut onsets, bones, &view, frame.time);
        let made = CompositeValues::of(&screen, self.composite.noise.is_some(), noise_frame_at(frame.time));
        *self.composite.values.lock().unwrap_or_else(PoisonError::into_inner) = Some(made);
        screen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The composite validates in naga; its block is the matrix by columns,
    /// then the settings (the dark multiplier and the bloom flag in z and
    /// w), the noise's parameters and offset.
    #[test]
    fn the_screen_composite_validates() {
        let source = screen_composite_source();
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap_or_else(|e| panic!("{e:?}"));
        let mut screen = CompositeValues::of(&Gen3ScreenSettings::default(), false, 1);
        screen.hue[0][1] = 0.25;
        let floats = screen.floats(true);
        assert_eq!(floats.len(), 16 + 12);
        assert_eq!(floats[4], 0.25, "row 0's second entry is column 1's first");
        assert_eq!(&floats[16..20], &[0.5, 1.0, REACH_DARK_MULTIPLIER, 1.0]);
        assert_eq!(&floats[20..24], &[0.0, 0.0, 1.0, 0.0], "no noise leaves the picture alone");
        assert_eq!(screen.floats(false)[19], 0.0);
    }

    /// The noise's frame at rest is the GL preview's first composite, and it
    /// moves with the preview's time, not with repaints (two at one time
    /// agree); its offset is `reach_noise_offset`'s at that frame. Without a
    /// map the parameters are the identity (the control: with one they are
    /// the settings').
    #[test]
    fn the_noise_holds_still_at_one_time() {
        assert_eq!(noise_frame_at(0.0), 1);
        assert_eq!(noise_frame_at(0.5), 31);
        assert_eq!(noise_frame_at(0.5), noise_frame_at(0.5));
        let screen = Gen3ScreenSettings::default();
        let at = CompositeValues::of(&screen, true, 1);
        let random = [0, 1].map(|salt| hashed_real(1.0, salt));
        assert_eq!(at.noise_offset, reach_noise_offset(1, random));
        assert_ne!(CompositeValues::of(&screen, true, 2).noise_offset, at.noise_offset);
        assert_eq!(CompositeValues::of(&screen, false, 1).noise_params, [0.0, 0.0, 1.0, 0.0]);
    }

    /// The stage replaces the full-screen composite: a draw onto the
    /// picture of the composite's triangle, premultiplied over the cleared
    /// background.
    #[test]
    fn the_screen_composite_draws_its_triangle_onto_the_picture() {
        let stage = screen_composite_stage([0.1, 0.2, 0.3]);
        assert!(matches!(stage.kind, StageKind::Draw));
        assert_eq!(stage.name, "composite");
        assert_eq!((stage.targets.color.clone(), stage.targets.depth), (vec![TargetRef::Ldr], None));
        assert_eq!((stage.select.tags, stage.entry), (SCREEN_COMPOSITE_TAGS, SCREEN_COMPOSITE));
        assert_eq!(stage.state_override, Some(composite_state()));
        assert!(!SCREEN_COMPOSITE_TAGS.intersects(DrawableTags::OBJECT));
    }
}
