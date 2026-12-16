//! Halo 2's lens flares on the wgpu renderer (W9c; G-FL's sources and
//! occlusion): `lens_flares_draw` (M `0x92E4A0`, `render_scene` step 26)
//! drawing flares through the kit's `lens_flare.flare` blob (H2-X's
//! translator), fed by the engine's
//! `blam_sim::render::render_lens_flares_halo2` (whose module doc holds the
//! rules and what is not ported).
//!
//! - **Which flares** ([`H2FlareSource`]): the lights of the sky
//!   `render_scene` draws (`render_sky_submit_lens_flares` M `0x6BCD90`;
//!   `Code_26` taken as the view's `render_fog` sky, `[inferred]`), each
//!   light with a `lens flare`, at most 64; and (G-FL) scenario lights with a
//!   `lens flare` (`light_submit_lens_flares` M `0x8EC8C0`, the engine's
//!   `scenario_light_lens_flares`), fixed in the world. Objects' flares
//!   (attachments, their lights', their effects' parts) come from
//!   `games::halo2::objects` at the rest pose's markers (G-H2d), as light
//!   sources.
//! - **One material per reflection**: the pixel shader reads its colour and
//!   alpha (`color0`, `c16`) and the tint (`tint_factor.w`, `c17`) as
//!   constants set per sprite (`lens_flare_draw_callback` M `0x92C920`:
//!   `sub_6A0620(…, 16, …, 2)`), so each (flare, reflection) is its own
//!   material and placeholder instance; one draw works the submission and
//!   its sprites from the view and keeps its own. A sprite that does not
//!   draw this view writes transparent corners.
//! - **Pixel side** (`lens_flare.flare`): `rgb = t·c + (1 − c)·tint·t⁶`,
//!   `a = c.a`, `t` the flare bitmap's image `bitmap index` (`sub_9373A0`;
//!   a reflection naming no image draws nothing, as the bind fails), its
//!   alpha then scaled by the sprite's occlusion result
//!   ([`occluded_fragment_source`]).
//! - **Vertex side** ([`lens_flare_vertex_stage`], the weather's corners
//!   plus the occlusion): the quad `rasterizer_widget_draw_sprite3d` (M
//!   `0x936EC0`) builds in screen space is a quad in the view plane at the
//!   sprite's depth, so its corners are worked out in world space on the CPU
//!   (`lens_flare_sprite_corners`, both occlusion results taken as 1) and
//!   read from a storage buffer.
//! - **State** (`lens_flares_draw`): SRCALPHA / ONE, colour write RGB, no
//!   cull, no depth write, depth test off except for reflections
//!   `occluded by solid objects` (render state 7 per sprite; LESSEQUAL,
//!   reversed here to `GreaterEqual`).
//! - **Occlusion** (G-FL; `lens_flare_occlusion_callback` M `0x92DCD0`,
//!   `rasterizer_occlusion_get_result` M `0x9432B0`): the game draws the
//!   flare's outer square (and an inner one chained under it) under
//!   occlusion queries at step 23 and reads the passed share at step 26,
//!   filtered over frames. Here each square (the engine's
//!   `lens_flare_occlusion_patches`, projected by
//!   `effects::flare_occlusion::camera_facing_patch`) is measured in the
//!   vertex stage with the shared taps against this frame's depth (one
//!   moment: the filter's steady state), passed over the whole square (the
//!   callback's expected count is the unclipped area). Result 0 = outer ×
//!   inner, result 1 = outer; a flare whose result 0 is not above 0 draws
//!   nothing; a reflection reads result 1 under `not affected by inner
//!   occlusion`, else result 0, as its alpha factor; `radius scaled by
//!   occlusion` grows the sprite by `clamp(r₀/2 + ½)` about its centre. A
//!   `sun` square is tested at the far plane, sized at the flare's own
//!   distance `[deviation: the projection has no far plane]`. The sky flare
//!   fade (`dword_11EDCD8`) is 0.

use std::fmt::Write as _;
use std::sync::Arc;

use blam_sim::render::render_lens_flares_halo2::{
    FlareCamera, LensFlareDefinition, LensFlareSprite, LensFlareSubmit, SPRITE_TRIANGLES, SkyLensFlare, lens_flare_occlusion_patches, lens_flare_sprite_corners,
    reflection_flags, sky_lens_flares, submit_view_sprites,
};

use super::level::bitmap_texture;
use super::screen::{H2ScreenStage, LINEAR_CLAMP, screen_stage};
use super::weather::CORNER_FLOATS;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_render::render::render_lens_flares::OcclusionPatch;
use blam_render::render::render_lens_flares::TAPS;
use blam_render::render::render_lens_flares::camera_facing_patch;
use blam_render::render::render_lens_flares::flare_taps_wgsl;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;
use blam_shade::dxbc::{Library, Role};
use blam_shade::interface::{
    Attribute, SamplerBinding, StorageBinding, TextureBinding, TextureKind as InterfaceTextureKind, UniformBlock, ValueType, sampler_binding, texture_binding,
};
use crate::core::source::TagSource;

/// The lens flare stage's entry.
pub const LENS_FLARE_ENTRY: EntryName = EntryName("h2 lens flares");
/// The stage's name.
pub const LENS_FLARE_STAGE: &str = "h2 lens flares";

/// Corners one sprite's placeholder holds (two triangles).
pub const SPRITE_CORNERS: usize = SPRITE_TRIANGLES.len();

/// The flare bitmap's sampler `[inferred: the bind (sub_9373A0) sets the
/// bitmap's own state, not read; clamped, bilinear]`.
pub const FLARE_SAMPLER: SamplerState = LINEAR_CLAMP;

/// The varying that carries a sprite's occlusion result to the wrapped
/// pixel shader: past every location the vertex stage writes (colours 1–2,
/// `TEXCOORD0–7` at 3–10).
pub const OCCLUSION_LOCATION: u32 = 11;

/// Bytes of the occlusion rows after the view-projection (five rows:
/// module doc).
pub const OCCLUSION_BYTES: usize = 5 * 16;

/// The pass state (module doc); `depth_tested` for reflections
/// `occluded by solid objects`.
pub fn lens_flare_state(depth_tested: bool) -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    let rgb = (wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE).bits() as u8;
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: add, alpha: add })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(if depth_tested { wgpu::CompareFunction::GreaterEqual } else { wgpu::CompareFunction::Always }),
        cull: CullKey::NONE,
        write_mask: [rgb; 4],
        ..PassState::default()
    }
}

/// The view's camera as the flare code reads it: position, forward, and
/// the screen's right and up (the view matrix's first two rows).
pub fn flare_camera(view: &View) -> FlareCamera {
    let m = &view.view;
    FlareCamera { position: view.position, forward: view.forward, right: [m[0][0], m[1][0], m[2][0]], up: [m[0][1], m[1][1], m[2][1]] }
}

/// The storage buffer's floats for one sprite (position, uv, colour and
/// alpha per corner, [`SPRITE_CORNERS`] corners in triangle order); all
/// zero (transparent, degenerate) when it draws nothing.
pub fn sprite_corner_bytes(sprite: Option<&LensFlareSprite>, camera: &FlareCamera) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(SPRITE_CORNERS * CORNER_FLOATS * 4);
    if let Some((sprite, quad)) = sprite.and_then(|s| lens_flare_sprite_corners(s, camera).map(|q| (s, q))) {
        for &i in &SPRITE_TRIANGLES {
            let corner = quad[i];
            let colour = [sprite.color[0], sprite.color[1], sprite.color[2], sprite.alpha];
            for value in corner.position.iter().chain(&corner.uv).chain(&colour) {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    bytes.resize(SPRITE_CORNERS * CORNER_FLOATS * 4, 0);
    bytes
}

/// What a flare material hangs from.
#[derive(Debug, Clone, PartialEq)]
pub enum H2FlareSource {
    /// A sky light's flare under the sky's `global sky rotation` (radians),
    /// submitted each view at the camera (`render_sky_submit_lens_flares`).
    Sky { flare: SkyLensFlare, rotation: f32 },
    /// A light's flare, fixed in the world (`light_submit_lens_flares`).
    Light(LensFlareSubmit),
}

impl H2FlareSource {
    /// This view's submission (a sky's at fade 0: module doc).
    pub fn submit(&self, camera: &FlareCamera) -> Option<LensFlareSubmit> {
        match self {
            Self::Sky { flare, rotation } => sky_lens_flares(std::slice::from_ref(flare), *rotation, camera, 0.0).into_iter().next(),
            Self::Light(submit) => Some(submit.clone()),
        }
    }
}

/// One square's rectangle as the vertex stage reads it: (centre, half), or
/// a negative half for a square seen nowhere (behind the eye, or of no size).
fn patch_row(patch: Option<&OcclusionPatch>) -> [f32; 4] {
    patch.map_or([0.0, 0.0, -1.0, -1.0], |p| [p.center[0], p.center[1], p.half[0], p.half[1]])
}

/// The five occlusion rows for `reflection` of `definition` from `view`
/// (module doc): the outer and inner squares on screen, their depths and
/// the tap count, the flags (tested, has an inner square, reads the outer
/// result alone, radius by occlusion), and the sprite's centre (w 1 when it
/// draws).
pub fn occlusion_rows(definition: &LensFlareDefinition, submit: Option<&LensFlareSubmit>, reflection: usize, sprite: Option<&LensFlareSprite>, view: &View) -> [[f32; 4]; 5] {
    let camera = flare_camera(view);
    let squares = submit.and_then(|s| lens_flare_occlusion_patches(definition, s, &camera));
    let on_screen = |p: &blam_sim::render::render_lens_flares_halo2::LensFlareOcclusionPatch| {
        camera_facing_patch(view, p.center, p.radius).map(|mut q| {
            // A sun's square is tested on the far plane (reversed: 0).
            if p.at_far_plane {
                q.depth = 0.0;
            }
            q
        })
    };
    let outer = squares.as_ref().and_then(|(o, _)| on_screen(o));
    let inner = squares.as_ref().and_then(|(_, i)| i.as_ref()).and_then(on_screen);
    let flags = definition.reflections.get(reflection).map_or(0, |r| r.flags);
    let flag = |b: bool| if b { 1.0 } else { 0.0 };
    let tested = squares.is_some();
    let has_inner = squares.as_ref().is_some_and(|(_, i)| i.is_some());
    let centre = sprite.map_or([0.0; 4], |s| [s.position[0], s.position[1], s.position[2], 1.0]);
    [
        patch_row(outer.as_ref()),
        patch_row(inner.as_ref()),
        [outer.map_or(0.0, |p| p.depth), inner.map_or(0.0, |p| p.depth), TAPS as f32, 0.0],
        [
            flag(tested),
            flag(has_inner),
            flag(flags & reflection_flags::NOT_AFFECTED_BY_INNER_OCCLUSION != 0),
            flag(flags & reflection_flags::RADIUS_SCALED_BY_OCCLUSION != 0),
        ],
        centre,
    ]
}

/// The flare's vertex stage for a pixel shader of `rows` `cb0` rows: the
/// weather's corners from storage, then the occlusion (module doc) measured
/// against the depth at texture place `depth_place`, the result handed to
/// the pixel shader at [`OCCLUSION_LOCATION`].
pub fn lens_flare_vertex_stage(rows: u32, depth_place: u32) -> ShaderStage {
    let pad = if rows > 0 { format!("    pixel_rows: array<vec4<f32>, {rows}>,\n") } else { String::new() };
    let mut outputs = String::new();
    let mut writes = String::new();
    for n in 0..8 {
        let _ = writeln!(outputs, "    @location({}) tc{n}: vec4<f32>,", 3 + n);
        let _ = writeln!(writes, "    out.tc{n} = vec4<f32>(uv, 0.0, 1.0);");
    }
    let depth_binding = texture_binding(depth_place);
    let taps = flare_taps_wgsl("flare_depth", false);
    let source = format!(
        r#"struct FlareBlock {{
{pad}    view_projection: mat4x4<f32>,
    // The outer and inner squares: centre and half extent in pixels; a
    // negative half is seen nowhere.
    outer: vec4<f32>,
    inner: vec4<f32>,
    // x, y: their depths; z: taps a side.
    depths: vec4<f32>,
    // x: tested; y: has an inner square; z: reads the outer result alone
    // (`not affected by inner occlusion`); w: radius scaled by occlusion.
    flags: vec4<f32>,
    // The sprite's centre; w 1 when it draws.
    center: vec4<f32>,
}}
@group(0) @binding(0) var<uniform> flare: FlareBlock;
@group(1) @binding({depth_binding}) var flare_depth: texture_2d<f32>;
@group(2) @binding(0) var<storage, read> corners: array<f32>;
{taps}
struct VsOut {{
    @builtin(position) position: vec4<f32>,
    @location(1) color0: vec4<f32>,
    @location(2) color1: vec4<f32>,
{outputs}    @location({OCCLUSION_LOCATION}) @interpolate(flat) occlusion: f32,
}}

fn seen(rect: vec4<f32>, depth: f32) -> f32 {{
    if (rect.z < 0.0) {{
        return 0.0;
    }}
    return flare_occlusion_visible(flare_occlusion_taps(rect.xy, rect.zw, depth, u32(flare.depths.z)));
}}

@vertex
fn vs_h2_lens_flare(@builtin(vertex_index) index: u32) -> VsOut {{
    var out: VsOut;
    // rasterizer_occlusion_get_result(record, 0) and (record, 1).
    var result0 = 1.0;
    var result1 = 1.0;
    if (flare.flags.x > 0.5) {{
        let outer = seen(flare.outer, flare.depths.x);
        var inner = 1.0;
        if (flare.flags.y > 0.5) {{
            inner = seen(flare.inner, flare.depths.y);
        }}
        result0 = outer * inner;
        result1 = outer;
    }}
    var occlusion = result0;
    if (flare.flags.z > 0.5) {{
        occlusion = result1;
    }}
    let base = index * {CORNER_FLOATS}u;
    var position = vec3<f32>(corners[base], corners[base + 1u], corners[base + 2u]);
    if (flare.flags.w > 0.5 && flare.center.w > 0.5) {{
        position = flare.center.xyz + (position - flare.center.xyz) * clamp(result0 * 0.5 + 0.5, 0.0, 1.0);
    }}
    let uv = vec2<f32>(corners[base + 3u], corners[base + 4u]);
    var clip = flare.view_projection * vec4<f32>(position, 1.0);
    clip.y = -clip.y;
    // `lens_flare_draw_callback` draws nothing of a flare whose result 0
    // is not above 0.
    if (result0 <= 0.0) {{
        clip = vec4<f32>(0.0);
    }}
    out.position = clip;
    out.color0 = vec4<f32>(corners[base + 5u], corners[base + 6u], corners[base + 7u], corners[base + 8u]);
    out.color1 = vec4<f32>(1.0);
{writes}    out.occlusion = occlusion;
    return out;
}}
"#
    );
    ShaderStage { label: "halo 2 lens flare vertex", source: StageSource::Wgsl(Arc::from(source)), entry: "vs_h2_lens_flare".to_owned() }
}

/// The translated `lens_flare.flare` pixel shader with its alpha scaled by
/// the occlusion result: the translator's `ps_main` renamed and called from
/// a new `ps_main` that also takes the varying at [`OCCLUSION_LOCATION`].
/// The blend is `SRCALPHA, ONE` with an RGB write, so the alpha is only the
/// blend factor: scaling it is `lens_flare_draw_callback`'s `alpha ×
/// occlusion`. An error when the translation is not in the form the
/// translator writes.
pub fn occluded_fragment_source(translated: &str) -> Result<String, String> {
    const ENTRY: &str = "@fragment\nfn ps_main(input: In) -> Out {";
    if translated.matches(ENTRY).count() != 1 {
        return Err("the translation does not declare `ps_main(input: In) -> Out` once".to_owned());
    }
    let out_struct = translated.split("struct Out {").nth(1).ok_or("the translation declares no `Out`")?;
    let out_struct = out_struct.split('}').next().unwrap_or_default();
    let target = out_struct
        .lines()
        .find_map(|line| line.trim().strip_prefix("@location(0) ").and_then(|rest| rest.split(':').next()).map(|name| name.trim().to_owned()))
        .ok_or("the translation writes no colour target 0")?;
    let mut text = translated.replacen(ENTRY, "fn ps_main_unoccluded(input: In) -> Out {", 1);
    let _ = write!(
        text,
        "\n@fragment\nfn ps_main(input: In, @location({OCCLUSION_LOCATION}) @interpolate(flat) flare_occlusion: f32) -> Out {{\n    var out = ps_main_unoccluded(input);\n    out.{target}.w = out.{target}.w * flare_occlusion;\n    return out;\n}}\n"
    );
    Ok(text)
}

/// One reflection of one flare as a material.
pub struct H2LensFlareMaterial {
    source: H2FlareSource,
    definition: Arc<LensFlareDefinition>,
    reflection: usize,
    stage: H2ScreenStage,
    vertex: ShaderStage,
    fragment: ShaderStage,
    pass_ref: PassRef,
    textures: Vec<MaterialTexture>,
}

impl H2LensFlareMaterial {
    /// Reflection `reflection` of `definition`, the flare of sky light
    /// `flare` under the sky's `rotation`, from `library`; an error when the
    /// reflection names no image of the flare's bitmap (the game skips its
    /// draw) or the blob does not take the constants.
    pub fn new(library: &Library, source: &TagSource, flare: SkyLensFlare, rotation: f32, definition: Arc<LensFlareDefinition>, reflection: usize) -> Result<Self, String> {
        Self::with_source(library, source, H2FlareSource::Sky { flare, rotation }, definition, reflection)
    }

    /// [`Self::new`] for a light's flare (`light_submit_lens_flares`).
    pub fn new_light(library: &Library, source: &TagSource, submit: LensFlareSubmit, definition: Arc<LensFlareDefinition>, reflection: usize) -> Result<Self, String> {
        Self::with_source(library, source, H2FlareSource::Light(submit), definition, reflection)
    }

    /// [`Self::new`] for any source.
    pub fn with_source(library: &Library, tags: &TagSource, source: H2FlareSource, definition: Arc<LensFlareDefinition>, reflection: usize) -> Result<Self, String> {
        let r = definition.reflections.get(reflection).ok_or_else(|| format!("{}: no reflection {reflection}", definition.tag.path))?;
        let bitmap = definition.bitmap.as_ref().filter(|b| !b.path.is_empty()).ok_or_else(|| format!("{}: no bitmap", definition.tag.path))?;
        let image = usize::try_from(r.bitmap_index).ok().filter(|&i| i < definition.bitmap_images).ok_or_else(|| {
            format!("{} reflection {reflection}: bitmap index {} of {} images draws nothing", definition.tag.path, r.bitmap_index, definition.bitmap_images)
        })?;
        let stage = screen_stage(library, Role::LensFlare)?;
        let StageSource::Wgsl(translated) = &stage.fragment.source else { return Err(format!("{}: the pixel shader is not WGSL", stage.role.name())) };
        let fragment = ShaderStage {
            label: stage.fragment.label,
            source: StageSource::Wgsl(Arc::from(occluded_fragment_source(translated).map_err(|why| format!("{}: {why}", stage.role.name()))?)),
            entry: stage.fragment.entry.clone(),
        };
        // The depth the occlusion taps read: the place after the pixel
        // shader's own textures.
        let depth_place = stage.texture_slots.len() as u32;
        let vertex = lens_flare_vertex_stage(stage.rows, depth_place);
        let mut interface = (*stage.interface).clone();
        interface.block = Some(UniformBlock { size: (stage.rows as usize * 16 + 64 + OCCLUSION_BYTES) as u32, members: Vec::new() });
        interface.attributes = vec![Attribute { semantic: "POSITION0".to_owned(), location: 0, ty: ValueType::Float }];
        interface.buffers = vec![StorageBinding { name: "corners".to_owned(), binding: 0 }];
        interface.textures.push(TextureBinding { name: "flare_depth".to_owned(), kind: InterfaceTextureKind::D2, binding: texture_binding(depth_place), sampler_slot: depth_place });
        interface.samplers.push(SamplerBinding { slot: depth_place, binding: sampler_binding(depth_place) });
        let pass_ref = PassRef {
            vertex: vertex.id(),
            fragment: Some(fragment.id()),
            layout: blam_render::effects::particle_emitter::particle_layout().id(),
            interface: Some(Arc::new(interface)),
            state: lens_flare_state(r.flags & reflection_flags::OCCLUDED_BY_SOLID_OBJECTS != 0),
        };
        let texture = bitmap_texture(tags, &bitmap.path, image, FLARE_SAMPLER);
        let mut textures: Vec<MaterialTexture> = stage.texture_slots.iter().map(|_| texture.clone()).collect();
        textures.push(MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp()));
        let material = Self { source, definition, reflection, stage, vertex, fragment, pass_ref, textures };
        material.pixel_constants(None)?;
        Ok(material)
    }

    /// This reflection's sprite from `view` with both occlusion results 1
    /// (the GPU applies the measured ones: module doc), when it draws.
    pub fn sprite(&self, view: &View) -> Option<LensFlareSprite> {
        let camera = flare_camera(view);
        let submit = self.source.submit(&camera)?;
        submit_view_sprites(&self.definition, &submit, &camera, (1.0, 1.0)).into_iter().find(|s| s.reflection == self.reflection)
    }

    /// `cb0` for `sprite` (`color0` = colour and alpha, `tint_factor.w` =
    /// the tint; zero for none).
    pub fn pixel_constants(&self, sprite: Option<&LensFlareSprite>) -> Result<Vec<u8>, String> {
        let rows = self.stage.rows as usize * 16;
        let Some(cb) = &self.stage.constants else { return Err(format!("{}: no constant buffer", self.stage.role.name())) };
        let (color, tint) = sprite.map_or(([0.0; 4], 0.0), |s| ([s.color[0], s.color[1], s.color[2], s.alpha], s.tint));
        let mut bytes = cb.pack(rows, &[("color0", &color), ("tint_factor", &[0.0, 0.0, 0.0, tint])]).map_err(|error| format!("{}: {error}", self.stage.role.name()))?;
        bytes.resize(rows, 0);
        Ok(bytes)
    }

    /// The block for one draw: `cb0`, the view-projection, then the
    /// occlusion rows.
    pub fn block_for(&self, view: &View) -> Vec<u8> {
        let camera = flare_camera(view);
        let submit = self.source.submit(&camera);
        let sprite = self.sprite(view);
        let mut bytes = self.pixel_constants(sprite.as_ref()).unwrap_or_else(|_| vec![0; self.stage.rows as usize * 16]);
        for value in view.view_projection().iter().flatten() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in occlusion_rows(&self.definition, submit.as_ref(), self.reflection, sprite.as_ref(), view).iter().flatten() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    /// The corners one draw from `view` reads.
    pub fn corners(&self, view: &View) -> Vec<u8> {
        sprite_corner_bytes(self.sprite(view).as_ref(), &flare_camera(view))
    }
}

impl MaterialPasses for H2LensFlareMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == LENS_FLARE_ENTRY).then(|| self.pass_ref.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == LENS_FLARE_ENTRY { self.textures.clone() } else { Vec::new() }
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        (entry == LENS_FLARE_ENTRY).then(|| self.block_for(draw.view))
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        if entry != LENS_FLARE_ENTRY {
            return Vec::new();
        }
        vec![StorageData::new(Arc::from(self.corners(draw.view)))]
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The `h2 lens flares` stage (step 26) of `view` drawing `instances`
/// alone: into the LDR target, the depth attached read-only (the
/// occlusion taps sample it; reflections `occluded by solid objects` test
/// it).
pub fn lens_flare_stage(view: View, instances: Vec<u32>) -> StageDesc {
    let visible = VisibleSet { instances: instances.into_iter().map(|i| (i, 1.0)).collect(), objects: Vec::new() };
    StageDesc {
        name: LENS_FLARE_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: super::screen::H2_SCREEN, pass: PassFilter::All },
        entry: LENS_FLARE_ENTRY,
        order: DrawOrder::StateSorted,
        view: Some(Arc::new(StageView { view, visible: Some(visible), viewport: None })),
        depth_read_only: true,
        ..StageDesc::default()
    }
}

/// Insert the `h2 lens flares` stage (step 26) right before the
/// postprocess's first `resolve` copy, drawing `instances` alone; false
/// (and nothing added) without either.
pub fn lens_flare_stage_at(frame: &mut FrameDesc, view: View, instances: Vec<u32>) -> bool {
    let Some(at) = frame.stages.iter().position(|stage| stage.name == "resolve") else { return false };
    if instances.is_empty() {
        return false;
    }
    frame.stages.insert(at, lens_flare_stage(view, instances));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    /// Additive by alpha, RGB only, nothing culled or written to depth;
    /// the depth test only for reflections occluded by solid objects (the
    /// control: the two states differ in nothing else).
    #[test]
    fn the_state_is_lens_flares_draws() {
        let open = lens_flare_state(false);
        let tested = lens_flare_state(true);
        assert_eq!(open.depth_compare.function(), wgpu::CompareFunction::Always);
        assert_eq!(tested.depth_compare.function(), wgpu::CompareFunction::GreaterEqual);
        assert!(!open.depth_write && open.cull == CullKey::NONE);
        assert_eq!(open.write_mask[0], (wgpu::ColorWrites::ALL.bits() & !wgpu::ColorWrites::ALPHA.bits()) as u8);
        assert_eq!(PassState { depth_compare: open.depth_compare, ..tested }, open);
    }

    /// The camera's right and up are the view's screen axes: unit,
    /// orthogonal to forward, and `right × up = −forward` (Halo's frame:
    /// forward x, right −y, up z). The control: a turned camera's right
    /// differs.
    #[test]
    fn the_flare_camera_is_the_views() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let view = FlyingCamera::default().view([640, 480]);
        let c = flare_camera(&view);
        assert!(dot(c.right, c.forward).abs() < 1e-5 && dot(c.up, c.forward).abs() < 1e-5 && dot(c.right, c.up).abs() < 1e-5);
        assert!((dot(c.right, c.right) - 1.0).abs() < 1e-4 && (dot(c.up, c.up) - 1.0).abs() < 1e-4);
        let cross = [c.right[1] * c.up[2] - c.right[2] * c.up[1], c.right[2] * c.up[0] - c.right[0] * c.up[2], c.right[0] * c.up[1] - c.right[1] * c.up[0]];
        assert!((dot(cross, c.forward) + 1.0).abs() < 1e-4, "right × up = −forward");
        let turned = flare_camera(&FlyingCamera { yaw: 1.0, ..FlyingCamera::default() }.view([640, 480]));
        assert!(dot(turned.right, c.right) < 0.99);
    }

    /// A drawn sprite fills six corners of its quad with its colour and
    /// alpha, centred on it; none writes the same size, all zero (the
    /// control).
    #[test]
    fn sprite_corners_pack_in_triangle_order() {
        let camera = FlareCamera { position: [0.0; 3], forward: [1.0, 0.0, 0.0], right: [0.0, -1.0, 0.0], up: [0.0, 0.0, 1.0] };
        let sprite = LensFlareSprite { reflection: 0, bitmap_index: 0, position: [10.0, 0.0, 0.0], width: 1.0, height: 2.0, rotation: 0.0, color: [1.0, 0.5, 0.25], alpha: 0.75, tint: 0.0, depth_tested: false };
        let bytes = sprite_corner_bytes(Some(&sprite), &camera);
        assert_eq!(bytes.len(), SPRITE_CORNERS * CORNER_FLOATS * 4);
        let float = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        let mut sum = [0.0f32; 3];
        for corner in 0..SPRITE_CORNERS {
            let at = corner * CORNER_FLOATS;
            for (k, s) in sum.iter_mut().enumerate() {
                *s += float(at + k);
            }
            assert_eq!([float(at + 5), float(at + 6), float(at + 7), float(at + 8)], [1.0, 0.5, 0.25, 0.75]);
        }
        // Triangles (0,1,2) and (2,1,3): corners 1 and 2 twice, so the sum is
        // 6·centre only along x (all corners share the view depth).
        assert!((sum[0] - 60.0).abs() < 1e-4);
        assert_eq!((float(3), float(4)), (1.0, 0.0), "corner 0's uv");
        let none = sprite_corner_bytes(None, &camera);
        assert_eq!(none.len(), bytes.len());
        assert!(none.iter().all(|&b| b == 0));
    }

    /// The stage goes right before the postprocess's first resolve and
    /// draws only the flares' instances (the controls: no instances, or a
    /// frame with no resolve, add nothing).
    #[test]
    fn the_stage_sits_before_the_postprocess() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let view = FlyingCamera::default().view([64, 64]);
        let resolve = || StageDesc { name: "resolve", kind: StageKind::Copy { from: 0, to: 1 }, ..StageDesc::default() };
        let mut frame = FrameDesc { targets: Vec::new(), stages: vec![StageDesc { name: "h2 transparent", ..StageDesc::default() }, resolve(), resolve()], shaders: Vec::new() };
        assert!(lens_flare_stage_at(&mut frame, view, vec![4, 5]));
        let names: Vec<&str> = frame.stages.iter().map(|s| s.name).collect();
        assert_eq!(names, ["h2 transparent", LENS_FLARE_STAGE, "resolve", "resolve"]);
        let stage = &frame.stages[1];
        assert!(stage.depth_read_only && stage.entry == LENS_FLARE_ENTRY);
        let drawn: Vec<u32> = stage.view.as_ref().and_then(|v| v.visible.as_ref()).map(|v| v.instances.iter().map(|(i, _)| *i).collect()).unwrap_or_default();
        assert_eq!(drawn, [4, 5]);
        assert!(!lens_flare_stage_at(&mut frame, view, Vec::new()));
        let mut bare = FrameDesc { targets: Vec::new(), stages: vec![StageDesc { name: "h2 transparent", ..StageDesc::default() }], shaders: Vec::new() };
        assert!(!lens_flare_stage_at(&mut bare, view, vec![1]));
        assert_eq!(bare.stages.len(), 1);
    }

    /// The kit's `lens_flare.flare` translates and re-binds: one texture,
    /// 18 rows, `color0` written at byte 256 and the tint at 284 (the
    /// control: a sprite of alpha 0 writes 0 there).
    #[test]
    fn kit_flare_role_binds() {
        let Some(root) = crate::core::test_kits::h2ek_tags().parent().map(std::path::Path::to_path_buf).filter(|root| root.join("halo2_tag_test.exe").is_file()) else {
            eprintln!("kit_flare_role_binds: kit skipped (no Halo 2 kit executables)");
            return;
        };
        let library = blam_shade::dxbc::scan::cached(&root);
        let stage = screen_stage(&library, Role::LensFlare).expect("lens_flare.flare");
        eprintln!("NOTE lens_flare.flare slots {:?} rows {}", stage.texture_slots, stage.rows);
        assert_eq!(stage.texture_slots.len(), 1);
        assert_eq!(stage.rows, 18);
        let definition = Arc::new(LensFlareDefinition {
            bitmap: Some(blam_sim::tag_files::TagRef { group: "bitmap".to_owned(), path: "effects\\bitmaps\\lens_flares\\flares_generic".to_owned() }),
            bitmap_images: 1,
            reflections: vec![blam_sim::render::render_lens_flares_halo2::LensFlareReflection { radius: (1.0, 1.0), brightness: (1.0, 1.0), ..Default::default() }],
            ..LensFlareDefinition::default()
        });
        let flare = SkyLensFlare { light: 0, flare: definition.tag.clone(), direction: [1.0, 0.0, 0.0] };
        let source = TagSource::LooseFolder { root: crate::core::test_kits::h2ek_tags(), game: Some(blam_tags::game::GameId::Halo2), definitions_root: crate::core::bundled::locate_definitions_root() };
        let material = H2LensFlareMaterial::new(&library, &source, flare.clone(), 0.0, Arc::clone(&definition), 0).expect("a material");
        let sprite = LensFlareSprite { reflection: 0, bitmap_index: 0, position: [0.0; 3], width: 1.0, height: 1.0, rotation: 0.0, color: [1.0, 0.5, 0.25], alpha: 0.5, tint: 0.75, depth_tested: false };
        let bytes = material.pixel_constants(Some(&sprite)).expect("constants");
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(bytes.len(), 18 * 16);
        assert_eq!([float(256), float(260), float(264), float(268), float(284)], [1.0, 0.5, 0.25, 0.5, 0.75]);
        let dark = material.pixel_constants(Some(&LensFlareSprite { alpha: 0.0, ..sprite })).expect("constants");
        assert_eq!(f32::from_le_bytes(dark[268..272].try_into().unwrap()), 0.0);
        // The occluded pixel shader and the occlusion vertex stage validate
        // over the kit's translation; the material binds the depth after the
        // bitmap.
        let StageSource::Wgsl(translated) = &stage.fragment.source else { panic!("WGSL") };
        validate(&occluded_fragment_source(translated).expect("the translation wraps"));
        validate_stage(&material.vertex);
        assert_eq!(material.textures(LENS_FLARE_ENTRY).len(), 2);
        assert_eq!(material.block_for(&blam_sim::camera::flying_camera::FlyingCamera::default().view([64, 64])).len(), 18 * 16 + 64 + OCCLUSION_BYTES);
        // A reflection naming an image the bitmap lacks builds no material.
        let past = Arc::new(LensFlareDefinition { bitmap_images: 0, ..(*definition).clone() });
        assert!(H2LensFlareMaterial::new(&library, &source, flare, 0.0, past, 0).is_err());
    }

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("{e:?}\n{source}"));
    }

    fn validate_stage(stage: &ShaderStage) {
        let StageSource::Wgsl(source) = &stage.source else { panic!("WGSL") };
        validate(source);
    }

    /// A translation in the translator's form: its entry renamed, a new
    /// `ps_main` scaling target 0's alpha by the varying (the control: a
    /// text with no such entry is refused). The result validates.
    #[test]
    fn the_pixel_shader_takes_the_occlusion() {
        let translated = "struct In {\n    @location(3) v0: vec4<f32>,\n    @builtin(position) position: vec4<f32>,\n}\nstruct Out {\n    @location(0) o0: vec4<f32>,\n}\n@fragment\nfn ps_main(input: In) -> Out {\n    return Out(input.v0);\n}\n";
        let wrapped = occluded_fragment_source(translated).expect("wraps");
        assert!(wrapped.contains("fn ps_main_unoccluded(input: In) -> Out {"));
        assert!(wrapped.contains("out.o0.w = out.o0.w * flare_occlusion;"));
        assert_eq!(wrapped.matches("@fragment").count(), 1);
        validate(&wrapped);
        assert!(occluded_fragment_source("fn main() {}").is_err());
        validate_stage(&lens_flare_vertex_stage(18, 1));
        validate_stage(&lens_flare_vertex_stage(0, 1));
    }

    fn definition(flags: u16, inner_scale: i16) -> LensFlareDefinition {
        let mut d = LensFlareDefinition {
            occlusion_radius: 0.5,
            occlusion_inner_radius_scale: inner_scale,
            flags,
            reflections: vec![
                blam_sim::render::render_lens_flares_halo2::LensFlareReflection { radius: (1.0, 1.0), brightness: (1.0, 1.0), color: [1.0; 3], ..Default::default() },
                blam_sim::render::render_lens_flares_halo2::LensFlareReflection {
                    radius: (1.0, 1.0),
                    brightness: (1.0, 1.0),
                    color: [1.0; 3],
                    flags: reflection_flags::NOT_AFFECTED_BY_INNER_OCCLUSION | reflection_flags::RADIUS_SCALED_BY_OCCLUSION,
                    ..Default::default()
                },
            ],
            ..LensFlareDefinition::default()
        };
        blam_sim::render::render_lens_flares_halo2::lens_flare_postprocess(&mut d);
        d
    }

    fn light_ahead() -> LensFlareSubmit {
        blam_sim::render::render_lens_flares_halo2::light_lens_flare_submit(
            &blam_sim::tag_files::TagRef { group: "lens_flare".to_owned(), path: "test".to_owned() },
            [10.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [1.0; 3],
            0.0,
            1.0,
        )
    }

    /// The occlusion rows of a light's flare ahead: the outer square at the
    /// screen's centre (moved toward the viewer, so a little larger and
    /// nearer than the flare), the inner a quarter of it, the flags per
    /// reflection. The controls: `no occlusion test` writes no square and
    /// tested 0; a `sun` square is tested at the far plane (depth 0).
    #[test]
    fn occlusion_rows_carry_the_squares_and_flags() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let view = FlyingCamera { fov_y: std::f32::consts::FRAC_PI_2, ..FlyingCamera::default() }.view([200, 100]);
        let camera = flare_camera(&view);
        let at = |p: [f32; 3]| blam_sim::render::render_lens_flares_halo2::LensFlareSubmit { position: [view.position[0] + p[0], view.position[1] + p[1], view.position[2] + p[2]], ..light_ahead() };
        let d = definition(0, 2);
        let forward = camera.forward;
        let s = at(forward.map(|v| v * 10.0));
        let rows = occlusion_rows(&d, Some(&s), 0, None, &view);
        assert!((rows[0][0] - 100.0).abs() < 1e-2 && (rows[0][1] - 50.0).abs() < 1e-2, "{rows:?}");
        assert!((rows[1][2] - rows[0][2] * 0.25 * (9.5 / 9.875)).abs() < 1e-3, "inner: a quarter, a little farther: {rows:?}");
        assert_eq!(rows[3], [1.0, 1.0, 0.0, 0.0]);
        assert_eq!(occlusion_rows(&d, Some(&s), 1, None, &view)[3], [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(rows[2][2], TAPS as f32);
        let untested = occlusion_rows(&definition(blam_sim::render::render_lens_flares_halo2::flare_flags::NO_OCCLUSION_TEST, 2), Some(&s), 0, None, &view);
        assert_eq!((untested[0][2], untested[3][0]), (-1.0, 0.0));
        let mut sun = definition(0, 0);
        sun.occlusion_radius = 50.0;
        blam_sim::render::render_lens_flares_halo2::lens_flare_postprocess(&mut sun);
        let far = at(forward.map(|v| v * 1000.0));
        let rows = occlusion_rows(&sun, Some(&far), 0, None, &view);
        assert_eq!((rows[2][0], rows[3][1]), (0.0, 0.0), "a sun's square at the far plane, no inner square");
        assert!(rows[0][2] > 0.0);
    }

    /// GPU gate (kit library): a light's flare 10 units ahead. With a wall
    /// between the eye and the flare the flare stage changes no pixel (its
    /// occlusion square is hidden); with the wall moved aside the same flare
    /// draws (the control that must disagree).
    #[test]
    fn a_wall_hides_a_flare_and_the_open_view_shows_it() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_sim::math::bounds::Aabb;
        use blam_render::render::render_instance::DrawableTags;
        use blam_sim::visibility::visibility_collection::FadeRange;
        use blam_render::render::render_instance::Instance;
        use blam_render::render::render_instance::InstanceLighting;
        use blam_render::render_methods::render_method_submit::MaterialEntry;
        use blam_render::render_methods::render_method_submit::MaterialId;
        use blam_render::render::render_mesh::MeshDesc;
        use blam_render::render::render_mesh::MeshEntry;
        use blam_render::render::render_mesh::MeshId;
        use blam_render::render::render_mesh::MeshPart;
        use blam_render::render::render_mesh::PartKind;
        use blam_render::render::render_instance::PickId;
        use blam_render::render::render_scene::Scene;
        use blam_render::render::render_mesh::VertexLayout;
        use blam_render::render::render_plain::PlainColour;
        use blam_render::render::render_plain::PlainMaterial;
        use blam_render::render::render_plain::plain_frame;
        let Some(root) = crate::core::test_kits::h2ek_tags().parent().map(std::path::Path::to_path_buf).filter(|root| root.join("halo2_tag_test.exe").is_file()) else {
            eprintln!("a_wall_hides_a_flare_and_the_open_view_shows_it: kit skipped (no Halo 2 kit executables)");
            return;
        };
        let Some(_gpu) = blam_render::harness::device::gpu_for("a_wall_hides_a_flare_and_the_open_view_shows_it") else { return };
        let library = blam_shade::dxbc::scan::cached(&root);
        let source = TagSource::LooseFolder { root: crate::core::test_kits::h2ek_tags(), game: Some(blam_tags::game::GameId::Halo2), definitions_root: crate::core::bundled::locate_definitions_root() };
        let mut d = definition(0, 0);
        d.bitmap = Some(blam_sim::tag_files::TagRef { group: "bitmap".to_owned(), path: "effects\\bitmaps\\lens_flares\\flares_generic".to_owned() });
        d.bitmap_images = 7;
        d.reflections.truncate(1);
        let d = Arc::new(d);
        let material = H2LensFlareMaterial::new_light(&library, &source, light_ahead(), Arc::clone(&d), 0).expect("a material");
        // A wall at x = 5, 6 × 6, facing the eye, a plain white material.
        let wall = {
            let corners = [[5.0f32, -3.0, -3.0], [5.0, 3.0, -3.0], [5.0, 3.0, 3.0], [5.0, -3.0, 3.0]];
            let mut vertices = Vec::new();
            for c in &corners {
                for v in c.iter().chain([-1.0f32, 0.0, 0.0].iter()).chain([0.0f32, 0.0].iter()) {
                    vertices.extend_from_slice(&v.to_le_bytes());
                }
            }
            MeshDesc {
                layout: VertexLayout::plain(),
                vertices: Arc::from(vertices),
                indices: Arc::from(vec![0u32, 1, 2, 0, 2, 3]),
                parts: vec![MeshPart { index_start: 0, index_count: 6, material: MaterialId(0), kind: PartKind::Opaque, sort: None }],
                streams: Vec::new(),
                bounds: Aabb::from_points(corners),
            }
        };
        let mut flare = blam_render::effects::effects::placeholder_mesh(SPRITE_CORNERS as u32, MaterialId(1), [0.0; 3], Aabb { min: [-1.0e6; 3], max: [1.0e6; 3] });
        for part in &mut flare.parts {
            part.kind = PartKind::Opaque;
            part.sort = None;
        }
        let place = |mesh: u32, y: f32, tags: DrawableTags| Instance {
            mesh: MeshId(mesh),
            transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, y, 0.0],
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags,
            pick: PickId::NONE,
        };
        let material: Arc<dyn MaterialPasses> = Arc::new(material);
        let scene = |wall_y: f32| Scene {
            bounds: Aabb { min: [-10.0; 3], max: [20.0; 3] },
            meshes: vec![MeshEntry { desc: wall.clone() }, MeshEntry { desc: flare.clone() }],
            materials: vec![MaterialEntry { passes: Arc::new(PlainMaterial::new([0.2, 0.2, 0.2, 1.0])) }, MaterialEntry { passes: Arc::clone(&material) }],
            // STRUCTURE, not ALL: `scene::cull` skips every instance with a
            // rig bit (ALL holds them all), so a wall tagged ALL was never
            // drawn and the depth stayed clear (stretch 5 run 7: 353 px both
            // ways).
            instances: vec![place(0, wall_y, DrawableTags::STRUCTURE), place(1, 0.0, super::super::screen::H2_SCREEN)],
            ..Scene::default()
        };
        // `harness::shot::shoot` takes a frame as settled when no pipeline
        // is pending after its read-back, which the workers finish during:
        // the first frame (drawn with every pipeline waiting) came back.
        // Redraw until a frame draws with none waiting.
        fn settled_shot(scene: &Scene, frame: &FrameDesc, view: &View) -> blam_render::harness::shot::Shot {
            use blam_render::cache::Budget;
            use blam_render::cache::ResourceCaches;
            let gpu = blam_render::harness::device::gpu().expect("a windowless adapter");
            let targets = blam_render::rasterizer::SceneTargets::new(gpu, view.size);
            let mut caches = ResourceCaches::new(gpu, Budget::UNLIMITED);
            let visible = blam_render::render::render_visibility::cull(scene, view, None);
            let mut last = None;
            for _ in 0..16 {
                let shot = blam_render::harness::shot::shoot_into(gpu, &targets, |encoder| {
                    blam_render::render::run_frame(gpu, frame, scene, &visible, &mut caches, view, encoder, &targets)
                });
                if shot.stats.draws_waiting == 0 {
                    return shot;
                }
                last = Some(shot);
                caches.pipelines.wait_idle();
            }
            last.expect("a frame was drawn")
        }
        let size = [128u32, 128];
        let view = FlyingCamera { fov_y: 1.0, ..FlyingCamera::default() }.view(size);
        // What the CPU expects: the sprite's corners on screen (pixels; the
        // rows taken both ways up, so the box holds the sprite whichever way
        // the shot's rows run) and the occlusion rows.
        let camera = flare_camera(&view);
        let sprite = submit_view_sprites(&d, &light_ahead(), &camera, (1.0, 1.0)).into_iter().next().expect("the flare's sprite");
        let quad = lens_flare_sprite_corners(&sprite, &camera).expect("the sprite's corners");
        let mut sprite_box = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for corner in &quad {
            let (pixel, _) = blam_render::render::render_lens_flares::project(&view, corner.position).expect("the corner is ahead");
            let flipped = size[1] as f32 - pixel[1];
            sprite_box = [sprite_box[0].min(pixel[0]), sprite_box[1].min(pixel[1]).min(flipped), sprite_box[2].max(pixel[0]), sprite_box[3].max(pixel[1]).max(flipped)];
        }
        let rows = occlusion_rows(&d, Some(&light_ahead()), 0, Some(&sprite), &view);
        println!("h2 flare occlusion gate: sprite {sprite:?}; on screen x {:.1}..{:.1}, rows {:.1}..{:.1}; occlusion rows {rows:?}", sprite_box[0], sprite_box[2], sprite_box[1], sprite_box[3]);
        let frame = |with: bool| {
            let mut f = plain_frame(PlainColour::Material, false);
            if with {
                f.stages.push(lens_flare_stage(view, vec![1]));
            }
            f
        };
        // The pixels the flare changes, and those outside its sprite (by 2
        // pixels' margin), each run's stats and sample pixels printed.
        let changed = |wall_y: f32| {
            let s = scene(wall_y);
            let on = settled_shot(&s, &frame(true), &view);
            let off = settled_shot(&s, &frame(false), &view);
            for (name, shot) in [("with the flare", &on), ("without", &off)] {
                let st = &shot.stats;
                println!(
                    "  wall at y {wall_y}, {name}: draws {}, waiting {}, failed {}, frame textures {}, missing textures {}, errors {:?}; centre pixel {:?}, corner pixel {:?}",
                    st.draws,
                    st.draws_waiting,
                    st.pipelines_failed,
                    st.frame_textures,
                    st.missing_textures,
                    st.errors.iter().take(4).collect::<Vec<_>>(),
                    &shot.ldr[((64 * 128 + 64) * 4)..((64 * 128 + 64) * 4 + 4)],
                    &shot.ldr[0..4],
                );
            }
            assert_eq!(on.stats.pipelines_failed, 0, "{:?}", on.stats.errors);
            assert_eq!((on.stats.draws_waiting, off.stats.draws_waiting), (0, 0), "every pipeline settled");
            let (mut count, mut outside) = (0usize, 0usize);
            for (i, (a, b)) in on.ldr.chunks(4).zip(off.ldr.chunks(4)).enumerate() {
                if a != b {
                    count += 1;
                    let (x, y) = ((i % size[0] as usize) as f32 + 0.5, (i / size[0] as usize) as f32 + 0.5);
                    if x < sprite_box[0] - 2.0 || x > sprite_box[2] + 2.0 || y < sprite_box[1] - 2.0 || y > sprite_box[3] + 2.0 {
                        outside += 1;
                    }
                }
            }
            (count, outside, off.stats.draws, off.ldr[((64 * 128 + 64) * 4)..((64 * 128 + 64) * 4 + 4)].to_vec())
        };
        let ((hidden, hidden_outside, wall_draws, wall_centre), (open, open_outside, aside_draws, aside_centre)) = (changed(0.0), changed(50.0));
        // The wall must be drawn where it stands in view, filling the centre
        // (else the hidden case proves nothing), and culled when moved aside.
        assert!(wall_draws > 0 && wall_centre != aside_centre, "the wall in view is drawn ({wall_draws} draws, centre {wall_centre:?} against {aside_centre:?})");
        assert_eq!(aside_draws, 0, "the wall moved aside is out of view");
        println!("h2 flare occlusion gate: {hidden} pixels change behind the wall ({hidden_outside} outside the sprite), {open} with it moved aside ({open_outside} outside)");
        assert_eq!(open_outside, 0, "the flare changes only pixels of its sprite");
        assert!(open > 20, "in view the flare draws");
        assert!(hidden <= 2, "behind the wall the flare draws nothing");
    }
}
