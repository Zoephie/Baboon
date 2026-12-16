//! Halo 4's bloom on the wgpu object frame (SW-H4): the GL preview's
//! `H4Game::bloom` (`h4::bloom::H4Bloom::build` at `VIEW_BLOOM`, the
//! preview camera fx's), added by the composite
//! ([`super::object_frame::H4Composite::with_bloom`]).
//!
//! The chain is the level's ([`super::bloom::h4_bloom_chain`]: the same
//! surfaces, passes and order) with two differences, both the object view's:
//!
//! - **Orientation.** The object frame's pictures lie in memory as the GL
//!   preview's do (row 0 is GL's bottom row: the materials' `y = −y` patch
//!   over the GL camera), so a texture coordinate means the same texel in
//!   both, and the passes take the GL preview's own offsets
//!   (`blur_11_horizontal`'s `v` −0.5, `kernel_5`'s `v` 4.1 … −3.1). The
//!   level's picture is upright, so its passes turn `v` over; drawn here
//!   they would move every blur a texel of its level (64 pixels at the
//!   smallest) the other way.
//! - **The curve.** With a colour grading lookup (the object preview has
//!   `globals\defaults\default`'s), 159's technique 1 reads its intensity
//!   from the lookup's alpha at the saturated colour × 8 (the GL preview's
//!   `graded` branch). A full-screen stage binds only targets, so that pass
//!   is a material on a screen quad ([`H4BloomCurve`]), drawn by a stage
//!   ([`curve_stage`]) in the level curve's place. With no lookup the
//!   level chain's curve stays: 159's `colorGradingCount` 0 technique, its
//!   intensity the sample's alpha (`min(a, 1/32)`), not a luminance.

use std::sync::Arc;

use super::bloom::{BLOOM_DIVISORS, H4BloomChain, H4BloomSettings, h4_bloom_chain, pass_shader};
use super::object_frame::composite_vertex_stage;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use crate::app::model_preview::next::games::halo2::screen::{screen_instance, screen_layout};
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_instance::Instance;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshId;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetSet;
use blam_shade::interface::{
    Attribute, SamplerBinding, TextureBinding, TextureKind as InterfaceTextureKind, UniformBlock, ValueType, WgpuInterface, sampler_binding, texture_binding,
};

/// The preview camera fx's bloom: the GL preview's `VIEW_BLOOM`
/// (`m80_cam_fx_global`'s `bloom_highlight` 0.05, `bloom_inherent` 0,
/// `bloom_self_illum` 5, `bloom_intensity` 3, the three colours white).
pub const OBJECT_BLOOM: H4BloomSettings = H4BloomSettings { highlight: 0.05, inherent: 0.0, self_illum: 5.0, intensity: 3.0, colors: [[1.0; 3]; 3], resolution_scaled: true };

/// The curve quad: drawn only by [`curve_stage`].
pub const BLOOM_CURVE_TAGS: DrawableTags = DrawableTags::H4_BLOOM_CURVE;

/// The curve quad's entry.
pub const BLOOM_CURVE: EntryName = EntryName("halo4_object_bloom_curve");

/// The level chain's stage the curve stage replaces.
const CURVE_STAGE: &str = "halo4 bloom curve";

/// The curve's target and its source, by place in the chain's targets
/// (`bloom_targets`: temp, small, …).
const TEMP: u32 = 0;
const SMALL: u32 = 1;

fn wgsl_float(x: f32) -> String {
    if x.is_finite() { format!("{x:?}") } else { "0.0".to_owned() }
}

fn wgsl_vec4(v: [f32; 4]) -> String {
    format!("vec4<f32>({}, {}, {}, {})", wgsl_float(v[0]), wgsl_float(v[1]), wgsl_float(v[2]), wgsl_float(v[3]))
}

/// 11 `blur_11_horizontal` at the GL preview's offsets: five taps across at
/// −4.1, −2.3, 0, 1.3, 3.1 texels, each `tex2DOffsetLinear(.., −0.5, 0.5)`
/// as GL reads it (`v` −0.5), weights 10, 120, 252, 120, 10 over 512.
pub fn object_across_shader(divisor: u32) -> ShaderStage {
    let body = r#"    let t = texel(input0);
    return (10.0 / 512.0) * bilinear(input0, uv + vec2<f32>(-4.6, -0.5) * t) + (10.0 / 512.0) * bilinear(input0, uv + vec2<f32>(2.6, -0.5) * t)
        + (120.0 / 512.0) * bilinear(input0, uv + vec2<f32>(0.8, -0.5) * t) + (120.0 / 512.0) * bilinear(input0, uv + vec2<f32>(-2.8, -0.5) * t)
        + (252.0 / 512.0) * bilinear(input0, uv + vec2<f32>(-0.5, -0.5) * t);"#;
    pass_shader("halo4 object bloom across", divisor, 1, body)
}

/// 34 `kernel_5` at the GL preview's offsets (`v` 4.1, 2.3, 0.5, −1.3,
/// −3.1), × `scale` (× the resolution scale when `scaled`).
pub fn object_down_shader(divisor: u32, scale: [f32; 4], scaled: bool) -> ShaderStage {
    let body = format!(
        r#"    let t = texel(input0);
    let a = 0.01953125 * bilinear(input0, uv + vec2<f32>(0.5, 4.1) * t) + 0.234375 * bilinear(input0, uv + vec2<f32>(0.5, 2.3) * t)
        + 0.4921875 * bilinear(input0, uv + vec2<f32>(0.5, 0.5) * t) + 0.234375 * bilinear(input0, uv + vec2<f32>(0.5, -1.3) * t)
        + 0.01953125 * bilinear(input0, uv + vec2<f32>(0.5, -3.1) * t);
    let s = {scale};
    let k = select(s, vec4<f32>(s.rgb * resolution_scale(), s.a), {scaled});
    return a * k;"#,
        scale = wgsl_vec4(scale),
    );
    pass_shader("halo4 object bloom down", divisor, 1, &body)
}

/// The object frame's chain for `settings`, its seven targets from frame
/// target `base`: the level's with the blurs at the GL preview's offsets
/// (module doc) and, when `drawn_curve`, the curve stage replaced by
/// [`curve_stage`].
pub fn h4_object_bloom_chain(settings: &H4BloomSettings, base: u32, drawn_curve: bool) -> H4BloomChain {
    let level = h4_bloom_chain(settings, base);
    let mut chain = H4BloomChain { stages: Vec::with_capacity(level.stages.len()), shaders: Vec::new() };
    for mut stage in level.stages {
        let target = stage.targets.color.first().and_then(|target| match target {
            TargetRef::Frame(k) => k.checked_sub(base),
            _ => None,
        });
        let divisor = target.and_then(|k| BLOOM_DIVISORS.get(k as usize).copied()).unwrap_or(1);
        let own = if stage.name.ends_with(" across") {
            Some(object_across_shader(divisor))
        } else if stage.name.ends_with(" down") {
            // The large blur's second pass takes the large colour (and the
            // resolution); the medium and small ones are unscaled.
            let large = stage.name.contains(" large ");
            let c = settings.colors[0];
            let scale = if large { [c[0] * settings.intensity, c[1] * settings.intensity, c[2] * settings.intensity, 1.0] } else { [1.0; 4] };
            Some(object_down_shader(divisor, scale, large && settings.resolution_scaled))
        } else {
            None
        };
        if stage.name == CURVE_STAGE && drawn_curve {
            chain.stages.push(curve_stage(base));
            continue;
        }
        let shader = match own {
            Some(shader) => {
                stage.kind = StageKind::FullScreen(shader.id());
                Some(shader)
            }
            None => match stage.kind {
                StageKind::FullScreen(id) => level.shaders.iter().find(|known| known.id() == id).cloned(),
                _ => None,
            },
        };
        if let Some(shader) = shader
            && !chain.shaders.iter().any(|known| known.id() == shader.id())
        {
            chain.shaders.push(shader);
        }
        chain.stages.push(stage);
    }
    chain
}

/// The curve as a draw of its quad: from `temp` into `small`.
pub fn curve_stage(base: u32) -> StageDesc {
    StageDesc {
        name: CURVE_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Frame(base + SMALL)], depth: None, inputs: Vec::new() },
        select: Select { tags: BLOOM_CURVE_TAGS, pass: PassFilter::All },
        entry: BLOOM_CURVE,
        ..StageDesc::default()
    }
}

/// The graded curve's fragment stage (module doc): `temp` read bilinearly
/// at the small surface's coordinate (its size by the chain's rule from the
/// scene's), saturated × 8, the self-illumination alpha at most 1/32, the
/// intensity the lookup's alpha at the colour (texel centres by
/// `grading_scale`, `grading_offset`), `c · (highlight · I + self_illum · a
/// + inherent)` with `I` in alpha.
pub fn curve_fragment_stage(settings: &H4BloomSettings, grading_scale: [f32; 3], grading_offset: [f32; 3]) -> ShaderStage {
    let v3 = |v: [f32; 3]| format!("vec3<f32>({}, {}, {})", wgsl_float(v[0]), wgsl_float(v[1]), wgsl_float(v[2]));
    let source = format!(
        r#"
@group(1) @binding({temp}) var source: texture_2d<f32>;
@group(1) @binding({scene}) var scene: texture_2d<f32>;
@group(1) @binding({grading}) var grading: texture_3d<f32>;
@group(1) @binding({grading_sampler}) var grading_sampler: sampler;

fn bilinear(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {{
    let size = vec2<i32>(textureDimensions(t));
    let p = uv * vec2<f32>(size) - vec2<f32>(0.5);
    let base = floor(p);
    let f = p - base;
    let i0 = vec2<i32>(base);
    let hi = size - vec2<i32>(1);
    let a = textureLoad(t, clamp(i0, vec2<i32>(0), hi), 0);
    let b = textureLoad(t, clamp(i0 + vec2<i32>(1, 0), vec2<i32>(0), hi), 0);
    let c = textureLoad(t, clamp(i0 + vec2<i32>(0, 1), vec2<i32>(0), hi), 0);
    let d = textureLoad(t, clamp(i0 + vec2<i32>(1, 1), vec2<i32>(0), hi), 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}}

@fragment
fn fs_h4_object_bloom_curve(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let target_size = max(floor(vec2<f32>(textureDimensions(scene)) / {divisor} + vec2<f32>(0.5)), vec2<f32>(1.0));
    let uv = frag.xy / target_size;
    let s = bilinear(source, uv);
    let c = clamp(s.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * 8.0;
    let a = min(s.a, 1.0 / 32.0);
    let intensity = textureSampleLevel(grading, grading_sampler, c * {scale} + {offset}, 0.0).a;
    let k = {highlight} * intensity + {self_illum} * a + {inherent};
    return vec4<f32>(c * k, intensity);
}}
"#,
        temp = texture_binding(0),
        scene = texture_binding(1),
        grading = texture_binding(2),
        grading_sampler = sampler_binding(2),
        divisor = wgsl_float(BLOOM_DIVISORS[SMALL as usize] as f32),
        scale = v3(grading_scale),
        offset = v3(grading_offset),
        highlight = wgsl_float(settings.highlight),
        self_illum = wgsl_float(settings.self_illum),
        inherent = wgsl_float(settings.inherent),
    );
    ShaderStage { label: "halo4 object bloom curve", source: StageSource::Wgsl(Arc::from(source)), entry: "fs_h4_object_bloom_curve".to_owned() }
}

/// The curve pass's interface: a 16-byte block (the composite vertex
/// stage's depth), `temp`, the scene (for its size) and the lookup, each
/// its own sampler slot, the corner at location 0.
fn curve_interface() -> WgpuInterface {
    let kinds = [InterfaceTextureKind::D2, InterfaceTextureKind::D2, InterfaceTextureKind::D3];
    let names = ["source", "scene", "grading"];
    WgpuInterface {
        block: Some(UniformBlock { size: 16, members: Vec::new() }),
        textures: (0..3u32).map(|k| TextureBinding { name: names[k as usize].to_owned(), kind: kinds[k as usize], binding: texture_binding(k), sampler_slot: k }).collect(),
        samplers: (0..3u32).map(|k| SamplerBinding { slot: k, binding: sampler_binding(k) }).collect(),
        buffers: Vec::new(),
        attributes: vec![Attribute { semantic: "POSITION0".to_owned(), location: 0, ty: ValueType::Vec2 }],
        varyings: Vec::new(),
    }
}

/// No blend, no depth, no culling: the curve replaces its target.
fn curve_state() -> PassState {
    PassState { depth_write: false, cull: CullKey::NONE, write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4], ..PassState::default() }
}

/// The graded curve as a material on its quad.
pub struct H4BloomCurve {
    vertex: ShaderStage,
    fragment: ShaderStage,
    pass: PassRef,
    textures: Vec<MaterialTexture>,
}

impl H4BloomCurve {
    /// From frame target `base` (the chain's first), reading `grading` (the
    /// composite's lookup texture, `super::object_frame::grading_texture`)
    /// at `grading_scale`, `grading_offset`.
    pub fn new(settings: &H4BloomSettings, base: u32, grading: MaterialTexture, grading_scale: [f32; 3], grading_offset: [f32; 3]) -> Self {
        let vertex = composite_vertex_stage();
        let fragment = curve_fragment_stage(settings, grading_scale, grading_offset);
        let pass = PassRef { vertex: vertex.id(), fragment: Some(fragment.id()), layout: screen_layout().id(), interface: Some(Arc::new(curve_interface())), state: curve_state() };
        let textures = vec![MaterialTexture::frame(TargetRef::Frame(base + TEMP), SamplerState::point_clamp()), MaterialTexture::frame(TargetRef::Hdr, SamplerState::point_clamp()), grading];
        Self { vertex, fragment, pass, textures }
    }

    pub fn register(&self, cache: &mut ShaderCache) {
        cache.register(self.vertex.clone());
        cache.register(self.fragment.clone());
    }

    /// Its quad's instance (mesh `mesh`), tagged [`BLOOM_CURVE_TAGS`].
    pub fn instance(mesh: MeshId) -> Instance {
        Instance { tags: BLOOM_CURVE_TAGS, ..screen_instance(mesh) }
    }
}

impl MaterialPasses for H4BloomCurve {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == BLOOM_CURVE).then(|| self.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == BLOOM_CURVE { self.textures.clone() } else { Vec::new() }
    }

    /// The whole block: the quad at the far plane.
    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        let _ = draw;
        (entry == BLOOM_CURVE).then(|| vec![0; 16])
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wgsl_of(stage: &ShaderStage) -> &str {
        let StageSource::Wgsl(text) = &stage.source else { panic!("a WGSL stage") };
        text
    }

    fn validates(stage: &ShaderStage) {
        let text = wgsl_of(stage);
        let module = naga::front::wgsl::parse_str(text).unwrap_or_else(|e| panic!("{}: {}", stage.label, e.emit_to_string(text)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("{}: {e:?}", stage.label));
    }

    /// The constants are the GL preview's `VIEW_BLOOM` (its fields are its
    /// module's own, so its `Debug` text is compared; the control: another
    /// intensity reads differently).
    #[test]
    fn the_object_bloom_is_the_gl_previews_view_bloom() {
        let gl = format!("{:?}", crate::app::model_preview::h4::bloom_settings::VIEW_BLOOM);
        let s = OBJECT_BLOOM;
        let c = |k: usize| format!("[{:?}, {:?}, {:?}]", s.colors[k][0], s.colors[k][1], s.colors[k][2]);
        let wanted = format!(
            "highlight: {:?}, inherent: {:?}, self_illum: {:?}, intensity: {:?}, large: {}, medium: {}, small: {}, hologram: false",
            s.highlight,
            s.inherent,
            s.self_illum,
            s.intensity,
            c(0),
            c(1),
            c(2)
        );
        assert!(gl.contains(&wanted), "{gl} / {wanted}");
        assert!(!gl.contains(&wanted.replace("intensity: 3.0", "intensity: 2.0")));
    }

    /// The level's order and targets, its blurs swapped for the GL
    /// preview's offsets (the control: the level's across pass reads `v`
    /// +0.5, ours −0.5), the curve a draw of the quad when the lookup is
    /// there, and the level's full-screen curve when it is not; every
    /// shader parses and validates.
    #[test]
    fn the_object_chain_keeps_the_gl_previews_offsets() {
        let level = h4_bloom_chain(&OBJECT_BLOOM, 6);
        let chain = h4_object_bloom_chain(&OBJECT_BLOOM, 6, true);
        let names = |c: &H4BloomChain| c.stages.iter().map(|s| (s.name, s.targets.color.clone())).collect::<Vec<_>>();
        assert_eq!(names(&chain), names(&level));
        let curve = chain.stages.iter().find(|s| s.name == CURVE_STAGE).expect("the curve");
        assert!(matches!(curve.kind, StageKind::Draw));
        assert_eq!((curve.entry, curve.select.tags), (BLOOM_CURVE, BLOOM_CURVE_TAGS));
        assert_eq!(curve.targets.color, [TargetRef::Frame(7)]);
        let plain = h4_object_bloom_chain(&OBJECT_BLOOM, 6, false);
        assert!(matches!(plain.stages.iter().find(|s| s.name == CURVE_STAGE).map(|s| &s.kind), Some(StageKind::FullScreen(_))));
        let across = |c: &H4BloomChain| {
            let id = c.stages.iter().find(|s| s.name == "halo4 bloom small across").and_then(|s| match s.kind {
                StageKind::FullScreen(id) => Some(id),
                _ => None,
            });
            c.shaders.iter().find(|s| Some(s.id()) == id).cloned().expect("the across shader")
        };
        let ours = across(&chain);
        assert!(wgsl_of(&ours).contains("vec2<f32>(-0.5, -0.5)"), "{}", wgsl_of(&ours));
        assert!(wgsl_of(&across(&level)).contains("vec2<f32>(-0.5, 0.5)"));
        for shader in chain.shaders.iter().chain(plain.shaders.iter()) {
            validates(shader);
        }
        // Every full-screen stage's shader is in the list the frame registers.
        for stage in chain.stages.iter().chain(plain.stages.iter()) {
            if let StageKind::FullScreen(id) = stage.kind {
                assert!(chain.shaders.iter().chain(plain.shaders.iter()).any(|s| s.id() == id), "{}", stage.name);
            }
        }
    }

    /// The graded curve reads the lookup's alpha at the colour × 8 and
    /// validates; its texel centres are written in (the control: another
    /// lookup size is another stage).
    #[test]
    fn the_graded_curve_reads_the_lookups_alpha() {
        let stage = curve_fragment_stage(&OBJECT_BLOOM, [15.0 / 16.0; 3], [1.0 / 32.0; 3]);
        validates(&stage);
        let text = wgsl_of(&stage);
        assert!(text.contains("textureSampleLevel(grading, grading_sampler, c * vec3<f32>(0.9375"), "{text}");
        assert!(text.contains(").a;"));
        assert_ne!(curve_fragment_stage(&OBJECT_BLOOM, [31.0 / 32.0; 3], [1.0 / 64.0; 3]).id(), stage.id());
        assert_eq!(curve_interface().textures[2].kind, InterfaceTextureKind::D3);
    }
}
