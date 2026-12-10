//! Halo 2's water grid (package LV-2): the geometry of `water definitions[0]`
//! and the matrix that places it each view, ported from the MCC tool's
//! `render_water.cpp` (`halo2_mcc_tool.exe`, read through the IDA bridge):
//!
//! - **The grid** (`sub_8E23E0`, run when the definition's `section` is
//!   built; the loose kit's sections are all empty, so the game and tool
//!   build them): rows of 29 vertices `(x, y, 0)` in the camera's frame at
//!   unit height. With `fov` (0 → 1), `aspect` (0 → 4/3), `farz` (0 → 256):
//!   step = fov / 25; t = tan(fov·0.5)·aspect; k = t² / ((1 + t²) − t²);
//!   for angles a from −12·step while a < π/2 − step/3, by step: a row at
//!   x = tan a, half-width r = √((x² + 1)·k), y = r − n·r/14 for n in 0..29;
//!   then, when `farz` exceeds the last x, one more row at x = farz. Indices:
//!   per pair of rows and n in 0..28, `(b+n, b+29+n, b+n+1)` and `(b+n+1,
//!   b+29+n, b+29+n+1)`, b the lower row's first vertex.
//! - **The matrix** (`render_water_update_mesh`, MCC `halo2_tag_test`
//!   `0x6B84F0`, tool `0x8E39C0`): d = max(1e-4, |camera z − height|); a
//!   basis from the camera's forward and world up (`sub_8E29E0`: up (0, 0,
//!   1), left = normalize(up × forward), forward = normalize(left × up));
//!   widen = tan(min(view fov·0.5, 0.78068578))·(width/height) against
//!   t' = tan(fov·0.5)·aspect: 1.13·that / t' when larger, else 1; then
//!   world = forward·(1.5·d·x) + left·(1.5·d·widen·y) + up·z + (camera x,
//!   camera y, height − d·`dynamic height bias`).
//!
//! Both points LV-2 left inferred are read (MCC `halo2_tag_test`, H2-D):
//!
//! - the view's fov (`0x1B9C8C0`, view `+40`) is the **vertical** one: the
//!   lens flares (`sub_952F70`) turn it horizontal as `2·atan(tan(fov·½) ·
//!   width/height)`, the rectangle's shorts being top, left, bottom, right;
//! - `sub_91C330` (×1.5 on the screen ratio) is the resolution table's
//!   widescreen flag (`rasterizer_settings.cpp`'s `g_supported_resolutions`
//!   at `0xEB9AA0`, set by `sub_910280` from `sub_911F40`): nonzero for every
//!   resolution but the 4:3 and 5:4 ones, an unlisted one included
//!   ([`widescreen`]). The view's pixel size stands for the display
//!   resolution `[inferred]`.
//!
//! **The draw** (`render_water` M `0x6B77A0`): the shader's render layer 3,
//! its first pass, implementation 0 ([`water_pass`]), through classification
//! 1 of the pass's vertex shader (`water`, `_XFORM` = c50–c52, the
//! matrix above), with an all-zero lighting record. Its constants:
//!
//! - pixel c0–c2 (`render_water` itself): the 2×2 of a turn about world up
//!   (`sub_4BA880`, axis `0xBABFB0` = (0, 0, 1)) by `atan2(forward.x,
//!   forward.y) + rotate_offset` (the x87 `_CIatan2` of the camera forward's
//!   x over its y), stored `(m00, m01, m10, m11)` = `(cos, sin, −sin, cos)`,
//!   times the reflection bump scale, −refraction bump scale and fresnel
//!   scale; c3 the horizon colour, `w` 1;
//! - vertex c21–c25 (`render_water_set_constants` M `0x6B8060`, read from
//!   its disassembly): **c21 = `xmmword_CC5BF0` = (1, −1, −1, ½)**, the
//!   screen projection's signs (`oT1 = ((x + w), (w − y)) / 2w`); c22 =
//!   `(center.x, −center.y, 1/extents.x, 1/extents.y)` (an extent ≤ 1e-4
//!   kept as it is); c23 = the sun `(cos h·sin p, sin h·sin p, cos p)·½ + ½`,
//!   `w` `0x3EFE76C9` (pitch from the zenith); c24 the fog ramp `(1/(f − n),
//!   −n/(f − n), 0, 0)` with `n, f = fog near, far / farz × the view's far
//!   clip` when farz, near, far and `far − near` all exceed 1e-4, else 0;
//!   c25 the sun spot colour, `w` 1. [`water_vertex_rows`],
//!   [`water_pixel_constants`].
//! - Textures: extern 19 `GLOBAL water reflection` is target 21 (here
//!   [`WATER_REFLECTION_TARGET`], scene-sized `[inferred]`): `render_water`
//!   clears it to the horizon colour and draws `render_sky` into it from the
//!   camera whose up is negated and whose z is mirrored about `height`
//!   (`src[7..9]` negated, `src[12] = 2h − src[12]`, then the inverse
//!   rebuilt, `sub_4B9DA0`): [`mirrored_view`]. `halo2_compose` adds that
//!   clear and sky stage before the water. Extern 20 `GLOBAL water
//!   refraction` is the frame copy.
//!
//! - The alpha clear (`render_water`, before the draw): when render layer 6
//!   holds no primitive this view (`sub_6CFC20(6)`), `rasterizer_clear_target
//!   (0x10, 0x00FFFFFF)` draws a full-screen quad writing alpha only (render
//!   state 168, mask bit 3), alpha 0 ([`H2WaterAlphaClear`]). Render layer 6
//!   is the template layer `water edge blend` (`shader_template_layer_to_
//!   render_layer` M `0x6C4020`: 14 → 6). The water's custom blend (add,
//!   `dstalpha inverse`, `dstalpha`) then shows the water where alpha is 0.
//!   `halo2_compose` draws layer 6 itself ([`water_edge_blend_passes`] over
//!   the structure parts whose template has the layer,
//!   [`template_has_water_edge_blend`]) and draws the clear only when the
//!   level has none of it `[inferred: per view the game clears whenever no
//!   such part is visible; the frame does not know the walk's set]`.
//!
//! The `+ c[18 + n]` rows the vertex shader reads besides (c20, c23's
//! neighbours) are the pass's texture rows, written before the water's own
//! `[inferred: the order of the pass's row writes against
//! render_water_set_constants']`.

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::render::render_water_halo2::Halo2Water;
use blam_tags::TagStruct;

use super::decorators::{DecoratorVertex, decorator_layout};
use crate::app::model_preview::dx9::passes::{Dx9DrawPass, Dx9Layer, animation_function};
use crate::app::model_preview::dx9::stage::Dx9VertexStage;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::pipeline::CullKey;
use crate::app::model_preview::next::gpu::{Filter, SamplerState};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::{Aabb, MeshDesc, MeshPart};

/// Vertices a grid row holds.
pub const ROW: usize = 29;

/// The grid (module doc): its vertices `(x, y, 0)` and triangle-list
/// indices.
pub fn water_grid(water: &Halo2Water) -> (Vec<[f32; 3]>, Vec<u32>) {
    let fov = if water.fov == 0.0 { 1.0 } else { water.fov };
    let aspect = if water.aspect == 0.0 { 4.0 / 3.0 } else { water.aspect };
    let farz = if water.farz == 0.0 { 256.0 } else { water.farz };
    let step = fov / 25.0;
    let slope = (fov * 0.5).tan() * aspect;
    let squared = slope * slope;
    let s = (squared + 1.0).sqrt();
    let k = squared / (s * s - squared);
    let mut vertices = Vec::new();
    let row = |vertices: &mut Vec<[f32; 3]>, x: f32| {
        let r = ((x * x + 1.0) * k).sqrt();
        for n in 0..ROW {
            vertices.push([x, -((n as f32) * (r / 14.0) - r), 0.0]);
        }
    };
    let end = std::f32::consts::FRAC_PI_2 - step / 3.0;
    let mut angle = -(step * 12.0);
    let mut last = 0.0f32;
    if end > angle {
        loop {
            last = angle.tan();
            row(&mut vertices, last);
            angle += step;
            if end <= angle {
                break;
            }
        }
    }
    if farz > last {
        row(&mut vertices, farz);
    }
    let rows = vertices.len() / ROW;
    let mut indices = Vec::with_capacity(rows.saturating_sub(1) * (ROW - 1) * 6);
    for r in 0..rows.saturating_sub(1) {
        let b = (r * ROW) as u32;
        for n in 0..(ROW - 1) as u32 {
            indices.extend_from_slice(&[b + n, b + 29 + n, b + n + 1, b + n + 1, b + 29 + n, b + 29 + n + 1]);
        }
    }
    (vertices, indices)
}

/// The view a water draw is placed for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterCamera {
    pub position: [f32; 3],
    pub forward: [f32; 3],
    /// Vertical field of view, radians.
    pub fov_y: f32,
    /// Width over height.
    pub aspect: f32,
    /// The resolution's widescreen flag (`sub_91C330`, [`widescreen`]).
    pub widescreen: bool,
}

impl WaterCamera {
    /// `view`'s: its eye and forward, the vertical fov of its projection
    /// (`2·atan(1 / p₁₁)`), its pixel ratio and flag.
    pub fn of(view: &View) -> WaterCamera {
        let p11 = view.projection[1][1];
        let fov_y = if p11 != 0.0 { 2.0 * (1.0 / p11).atan() } else { 1.0 };
        let [w, h] = view.size;
        WaterCamera { position: view.position, forward: view.forward, fov_y, aspect: w as f32 / h.max(1) as f32, widescreen: widescreen(view.size) }
    }
}

/// `g_supported_resolutions` (`0xEB9AA0`): width, height and flag; an
/// unlisted resolution takes the last entry's flag, 3.
pub const SUPPORTED_RESOLUTIONS: [(u32, u32, u32); 16] = [
    (800, 600, 0),
    (1024, 768, 0),
    (1152, 720, 2),
    (1280, 720, 1),
    (1280, 960, 0),
    (1280, 1024, 0),
    (1280, 1080, 1),
    (1408, 792, 1),
    (1408, 1056, 0),
    (1536, 864, 1),
    (1600, 900, 1),
    (1600, 1200, 0),
    (1680, 1050, 2),
    (1920, 1080, 1),
    (1920, 1200, 2),
    (3840, 2160, 1),
];

/// The flag an unlisted resolution reads (entry 16 of the table).
pub const UNLISTED_RESOLUTION_FLAG: u32 = 3;

/// `sub_911F40` → `sub_91C330`: whether the resolution's flag is nonzero.
pub fn widescreen(size: [u32; 2]) -> bool {
    SUPPORTED_RESOLUTIONS.iter().find(|(w, h, _)| [*w, *h] == size).map_or(UNLISTED_RESOLUTION_FLAG, |(_, _, flag)| *flag) != 0
}

/// The grid's placement for `camera` (module doc), as a scene transform:
/// three scaled axes, then the translation.
pub fn water_transform(water: &Halo2Water, camera: &WaterCamera) -> [f32; 12] {
    let d = (camera.position[2] - water.height).abs().max(1e-4);
    let up = [0.0, 0.0, 1.0f32];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let normalize = |v: [f32; 3]| {
        let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if (length - 0.0).abs() >= 1e-4 { v.map(|c| c / length) } else { v }
    };
    let left = normalize(cross(up, camera.forward));
    let forward = normalize(cross(left, up));
    let fov = if water.fov == 0.0 { 1.0 } else { water.fov };
    let aspect = if water.aspect == 0.0 { 4.0 / 3.0 } else { water.aspect };
    let slope = (fov * 0.5).tan() * aspect;
    let ratio = if camera.widescreen { camera.aspect * 1.5 } else { camera.aspect };
    let view = (camera.fov_y * 0.5).min(0.780_685_8).tan() * ratio;
    let widen = if view > slope { view * 1.13 / slope } else { 1.0 };
    let (sx, sy) = (1.5 * d, 1.5 * d * widen);
    [
        forward[0] * sx,
        forward[1] * sx,
        forward[2] * sx,
        left[0] * sy,
        left[1] * sy,
        left[2] * sy,
        up[0],
        up[1],
        up[2],
        camera.position[0],
        camera.position[1],
        water.height - d * water.dynamic_height_bias,
    ]
}

/// The first vertex constant `render_water_set_constants` writes.
pub const WATER_FIRST_ROW: usize = 21;

/// c21, `xmmword_CC5BF0`.
pub const WATER_SCREEN_ROW: [f32; 4] = [1.0, -1.0, -1.0, 0.5];

/// c23's `w`, `0x3EFE76C9`.
pub const WATER_SUN_W: f32 = f32::from_bits(0x3EFE_76C9);

/// The water's limit on its divisors (`dword_BAC9F8`).
const WATER_EPSILON: f32 = 1e-4;

/// `render_water_set_constants`' c21–c25 (module doc); `z_far` is the
/// view's far clip (`0x1B9C8DC`).
pub fn water_vertex_rows(water: &Halo2Water, z_far: f32) -> [[f32; 4]; 5] {
    let eps = WATER_EPSILON;
    let reciprocal = |v: f32| if v > eps { 1.0 / v } else { v };
    let c22 = [water.center[0], -water.center[1], reciprocal(water.extents[0]), reciprocal(water.extents[1])];
    let (sh, ch) = water.sun_dir_heading.sin_cos();
    let (sp, cp) = water.sun_dir_pitch.sin_cos();
    let c23 = [ch * sp * 0.5 + 0.5, sh * sp * 0.5 + 0.5, cp * 0.5 + 0.5, WATER_SUN_W];
    let (near, far, farz) = (water.fog_near, water.fog_far, water.farz);
    let c24 = if farz > eps && near > eps && far > eps && far - near > eps {
        let (n, f) = (near / farz * z_far, far / farz * z_far);
        [1.0 / (f - n), -(n / (f - n)), 0.0, 0.0]
    } else {
        [0.0; 4]
    };
    let [r, g, b] = water.sun_spot_color;
    [WATER_SCREEN_ROW, c22, c23, c24, [r, g, b, 1.0]]
}

/// `render_water`'s pixel c0–c3 for a camera looking along `forward`
/// (module doc).
pub fn water_pixel_constants(water: &Halo2Water, forward: [f32; 3]) -> [[f32; 4]; 4] {
    let angle = forward[0].atan2(forward[1]) + water.rotate_offset;
    let (sin, cos) = angle.sin_cos();
    let turn = [cos, sin, -sin, cos];
    let scaled = |k: f32| turn.map(|v| v * k);
    let [r, g, b] = water.horizon_color;
    [scaled(water.reflection_bump_scale), scaled(-water.refraction_bump_scale), scaled(water.fresnel_scale), [r, g, b, 1.0]]
}

/// The grid as a mesh of the translated stages' vertex (only `POSITION0`
/// read), drawn with `parts`; it follows the camera, so its bounds are the
/// world's.
pub fn water_mesh(water: &Halo2Water, parts: Vec<MeshPart>) -> MeshDesc {
    let (vertices, indices) = water_grid(water);
    let mut bytes = Vec::with_capacity(vertices.len() * super::decorators::DECORATOR_STRIDE as usize);
    for position in &vertices {
        DecoratorVertex { position: *position, ..DecoratorVertex::default() }.write(&mut bytes);
    }
    let count = indices.len() as u32;
    let parts = parts.into_iter().map(|p| MeshPart { index_start: 0, index_count: count, ..p }).collect();
    MeshDesc { layout: decorator_layout(), vertices: Arc::from(bytes), indices: Arc::from(indices), parts, streams: Vec::new(), bounds: Aabb { min: [-1.0e5; 3], max: [1.0e5; 3] } }
}

/// Where the reflection target sits among the level frame's own targets:
/// after `level_frame::h2_level_targets`' eight.
pub const WATER_REFLECTION_INDEX: usize = 8;
/// Target 21, the reflection (module doc).
pub const WATER_REFLECTION_TARGET: TargetRef = TargetRef::Frame(WATER_REFLECTION_INDEX as u32);

/// The reflection target as the water samples it: bilinear, clamped
/// `[inferred: the pass's address and filter states were not read]`.
pub fn reflection_texture() -> MaterialTexture {
    let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None };
    MaterialTexture::frame(WATER_REFLECTION_TARGET, sampler)
}

/// `render_water`'s reflection camera: up negated, z mirrored about
/// `height`, forward kept. As a view: `diag(1, −1, 1)` (the view space's up
/// row, `[inferred: the renderer's view y is the camera's up]`) times the
/// view times the move from the mirrored eye to the real one.
pub fn mirrored_view(view: &View, height: f32) -> View {
    let mut out = *view;
    let dz = 2.0 * (view.position[2] - height);
    for r in 0..4 {
        out.view[3][r] += view.view[2][r] * dz;
    }
    for column in out.view.iter_mut() {
        column[1] = -column[1];
    }
    out.position[2] = 2.0 * height - view.position[2];
    out
}

/// Render layer 6's entry: the `water edge blend` passes over the structure.
pub const WATER_EDGE_BLEND: crate::app::model_preview::next::scene::EntryName = crate::app::model_preview::next::scene::EntryName("h2 water edge blend");

/// The alpha clear's entry, drawn on the screen quad right before the water.
pub const ALPHA_CLEAR: crate::app::model_preview::next::scene::EntryName = crate::app::model_preview::next::scene::EntryName("h2 water alpha clear");

/// The full-screen quad's vertex (`screen::screen_layout`: the corner in
/// {0,1}² at location 0, `POSITION0`), through the translated link.
const ALPHA_CLEAR_VERTEX: &str = "#version 410 core\nuniform vec4 c[208];\nin vec4 a_POSITION0;\nvoid main() {\n    gl_Position = vec4(a_POSITION0.xy * 2.0 - 1.0, 0.0, 1.0);\n}\n";

/// Its colour: `0x00FFFFFF`, of which only alpha is written.
const ALPHA_CLEAR_PIXEL: &str = "#version 330\nout vec4 out_color;\nvec4 pixel_main() {\n    return vec4(1.0, 1.0, 1.0, 0.0);\n}\nvoid main() { out_color = pixel_main(); }\n";

/// `rasterizer_clear_target(0x10, 0x00FFFFFF)` as `render_water` calls it
/// (module doc): the screen quad, alpha 0, alpha the only channel written,
/// no depth test.
pub struct H2WaterAlphaClear {
    stages: super::shaders::H2Stages,
}

impl H2WaterAlphaClear {
    pub fn new() -> Result<Self, String> {
        Ok(Self { stages: super::shaders::link_translated(ALPHA_CLEAR_VERTEX, ALPHA_CLEAR_PIXEL)? })
    }

    /// Alpha only, unblended, depth always, no cull.
    pub fn state() -> crate::app::model_preview::next::gpu::pipeline::PassState {
        use crate::app::model_preview::next::gpu::pipeline::{CompareKey, PassState};
        PassState { depth_write: false, depth_compare: CompareKey::new(wgpu::CompareFunction::Always), cull: CullKey::NONE, write_mask: [wgpu::ColorWrites::ALPHA.bits() as u8, 0, 0, 0], ..PassState::default() }
    }
}

impl crate::app::model_preview::next::scene::MaterialPasses for H2WaterAlphaClear {
    fn pass(&self, entry: crate::app::model_preview::next::scene::EntryName, vertex: crate::app::model_preview::next::scene::VertexKind) -> Option<crate::app::model_preview::next::scene::PassRef> {
        let _ = vertex;
        (entry == ALPHA_CLEAR).then(|| crate::app::model_preview::next::scene::PassRef {
            vertex: self.stages.vertex.id(),
            fragment: Some(self.stages.fragment.id()),
            layout: super::screen::screen_layout().id(),
            interface: Some(self.stages.interface.clone()),
            state: Self::state(),
        })
    }

    fn textures(&self, entry: crate::app::model_preview::next::scene::EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        Vec::new()
    }

    /// The block past the header, zero: no bias, no pin, the bank unread.
    fn uniforms(&self, entry: crate::app::model_preview::next::scene::EntryName) -> Vec<u8> {
        if entry != ALPHA_CLEAR {
            return Vec::new();
        }
        let size = self.stages.interface.block.as_ref().map_or(0, |block| block.size as usize);
        vec![0u8; size.saturating_sub(crate::app::model_preview::next::stages::executor::HEADER_BYTES)]
    }

    fn stage(&self, id: crate::app::model_preview::next::gpu::ShaderId) -> Option<crate::app::model_preview::next::cache::shaders::ShaderStage> {
        [&self.stages.vertex, &self.stages.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// Whether the template `template` has a pass on the `water edge blend`
/// layer (LOD 0's `pass[i].layer`), which fills render layer 6.
pub(in crate::app::model_preview) fn template_has_water_edge_blend(reader: &TagReader, template: &str) -> bool {
    let Ok(tag) = reader.load(template, "shader_template", *b"stem") else { return false };
    let Some(lod) = tag.root().field("LODs").and_then(|f| f.as_block()).and_then(|b| b.element(0)) else { return false };
    lod.field("pass").and_then(|f| f.as_block()).is_some_and(|passes| passes.iter().any(|p| p.read_enum_option("layer").as_deref() == Some(WATER_EDGE_BLEND_LAYER)))
}

/// The water's pass (`render_water`: layer 3, its first pass,
/// implementation 0) with its vertex shader's classification 1 translated,
/// the texture stages bound to `GLOBAL water reflection`, and the pass's
/// own `cull state` ([`pass_cull`]).
pub(in crate::app::model_preview) fn water_pass(reader: &TagReader, shader_path: &str) -> Result<(Dx9DrawPass, Vec<u32>, Option<CullKey>), String> {
    use crate::app::model_preview::h2::shader::decorator_stage::DecoratorSlot;
    let mut passes = translated_layer_passes(reader, shader_path, Dx9Layer::Lightmap.tag_name(), DecoratorSlot::Rigid, Some(1))?;
    let (drawn, path, implementation) = passes.pop().ok_or_else(|| format!("{shader_path}: no render layer 3 pass"))?;
    // The reflection's stages, by the pass tag's own extern names.
    let mut reflection = Vec::new();
    let mut cull = None;
    if let Ok(tag) = reader.load(&path, "shader_pass", *b"spas") {
        let element = tag.root().field("implementations").and_then(|f| f.as_block()).and_then(|b| b.element(implementation));
        cull = element.as_ref().and_then(|i| i.field("cull state")).and_then(|f| f.as_block()).and_then(|b| b.element(0)).and_then(|state| pass_cull(state.read_enum_option("mode").as_deref()));
        if let Some(textures) = element.as_ref().and_then(|i| i.field("textures")).and_then(|f| f.as_block()) {
            for (slot, texture) in textures.iter().enumerate() {
                if texture.read_enum_option("source extern").as_deref() == Some("GLOBAL water reflection") {
                    reflection.push(slot as u32);
                }
            }
        }
    }
    Ok((drawn, reflection, cull))
}

/// A pass's `cull state` `mode` as the renderer's cull: `none` draws both
/// faces; `CCW` is D3D's default (the mapping every level pass already
/// takes, `CullKey::BACK`); `CW` the other side. `water_static`'s is `none`
/// (mode 0): the camera-following grid, wound clockwise from above in the
/// world (`sub_8E23E0`'s `(b+n, b+29+n, b+n+1)`: forward × −left = down),
/// is a back face under `BACK` and drew nothing.
pub fn pass_cull(mode: Option<&str>) -> Option<CullKey> {
    Some(match mode? {
        "none" => CullKey::NONE,
        // The engine's ordinary cull is CW (an empty block, `sub_6DB880`).
        "CW" => CullKey::BACK,
        "CCW" => CullKey::FRONT,
        _ => return None,
    })
}

/// The template layer render layer 6 is (`shader_template_layer_to_render_
/// layer` M `0x6C4020`: 14 → 6), drawn before `render_water`.
pub const WATER_EDGE_BLEND_LAYER: &str = "water edge blend";

/// A shader's `water edge blend` passes (implementation 0), each through
/// classification 0 of its vertex shader (`water_edge_blend` has only that
/// one: world positions through c0–c3, `oT0` the texcoord by the base map's
/// row), translated. The pass (`water_edge_blend.shader_pass`) writes alpha
/// alone (`channels` 2), unblended, depth `default transparent`: the mask the
/// water's `dstalpha` blend reads.
pub(in crate::app::model_preview) fn water_edge_blend_passes(reader: &TagReader, shader_path: &str) -> Result<Vec<Dx9DrawPass>, String> {
    use crate::app::model_preview::h2::shader::decorator_stage::DecoratorSlot;
    Ok(translated_layer_passes(reader, shader_path, WATER_EDGE_BLEND_LAYER, DecoratorSlot::World, None)?.into_iter().map(|(pass, _, _)| pass).collect())
}

/// `shader_path`'s passes on the template layer `layer` (implementation 0),
/// at most `limit` of them, each prepared with classification `slot`
/// (0 for World/Decal, 1 for Rigid) of its vertex shader translated:
/// `(pass, shader_pass path, implementation)`.
fn translated_layer_passes(
    reader: &TagReader,
    shader_path: &str,
    layer: &str,
    slot: crate::app::model_preview::h2::shader::decorator_stage::DecoratorSlot,
    limit: Option<usize>,
) -> Result<Vec<(Dx9DrawPass, String, usize)>, String> {
    use crate::app::model_preview::h2::shader::decorator_stage::decorator_vertex_source;
    use crate::app::model_preview::h2::shader::{prepare_draw_pass, resolve_h2_layer_passes};
    let shader = reader.load(shader_path, "shader", *b"shad").map_err(|e| format!("{shader_path}: {e}"))?;
    let load = |p: &str, extension: &str, group: &[u8; 4]| reader.load(p, extension, *group).ok();
    let passes = resolve_h2_layer_passes(&shader, load, layer, 0)?;
    let kit = reader.source.loose_root().ok_or("not a loose kit: no pixel shader sources")?;
    let root = shader.root();
    let specular = root.read_real("lightmap specular brightness").unwrap_or(1.0);
    let mut cases = HashMap::from(["specular", "lightmap"].map(|name| (format!("{name}_type"), root.read_int_any(&format!("{name} type")).unwrap_or(0) as i32)));
    cases.insert("light_definition_specular_enabled".to_owned(), 1);
    cases.insert("light_diffuse_contrast".to_owned(), Dx9Layer::Lightmap.diffuse_contrast());
    let template = root.read_tag_ref_path("template").filter(|p| !p.is_empty()).and_then(|t| reader.load(&t, "shader_template", *b"stem").ok());
    let scales = BitmapScales::read(root, template.as_ref().map(|t| t.root()));
    let mut out = Vec::new();
    for pass in passes.iter().take(limit.unwrap_or(usize::MAX)) {
        let file = kit.join("rasterizer").join("pixel_shaders_dx9").join(pass.pixel_shader_file());
        let psh = String::from_utf8_lossy(&std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?).into_owned();
        let source = decorator_vertex_source(reader, &pass.vertex_shader, slot)?;
        let stage = Dx9VertexStage::from_path(&pass.vertex_shader).unwrap_or(Dx9VertexStage::Default);
        let drawn = prepare_draw_pass(
            pass,
            &psh,
            cases.clone(),
            specular,
            |p, kind| crate::app::model_preview::materials::decode_image(reader, p, kind, 0).map(Arc::new),
            |name| scales.scale(name),
            Some((stage, source)),
        )
        .map_err(|e| format!("{}: {e}", pass.path))?;
        out.push((drawn, pass.path.clone(), pass.implementation));
    }
    Ok(out)
}

/// Each parameter's tiling: the shader's own animation over the
/// template's `bitmap scale` (`level_resolve`'s rule, which is
/// `resolve.rs`' `h2_bitmap_scale`).
struct BitmapScales {
    authored: HashMap<String, [Option<f32>; 2]>,
    defaults: HashMap<String, f32>,
}

impl BitmapScales {
    fn read(shader: TagStruct<'_>, template: Option<TagStruct<'_>>) -> Self {
        let mut authored = HashMap::new();
        if let Some(block) = shader.field("parameters").and_then(|f| f.as_block()) {
            for parameter in block.iter() {
                let Some(name) = parameter.read_string_id("name") else { continue };
                if authored.contains_key(&name) {
                    continue;
                }
                let Some(properties) = parameter.field("animation properties").and_then(|f| f.as_block()) else { continue };
                let value_of = |kind: &str| {
                    (0..properties.len())
                        .filter_map(|index| properties.element(index))
                        .find(|property| property.read_enum_option("type").as_deref() == Some(kind))
                        .and_then(|property| Some(animation_function(&property)?.evaluate(0.0, 0.0)))
                        .filter(|value| value.is_finite())
                };
                let uniform = value_of("bitmap scale uniform");
                let axes = [value_of("bitmap scale x").or(uniform), value_of("bitmap scale y").or(uniform)];
                if axes.iter().any(Option::is_some) {
                    authored.insert(name, axes);
                }
            }
        }
        let mut defaults = HashMap::new();
        if let Some(categories) = template.and_then(|t| t.field("categories")).and_then(|f| f.as_block()) {
            for category in categories.iter() {
                let Some(block) = category.field("parameters").and_then(|f| f.as_block()) else { continue };
                for parameter in block.iter() {
                    if let Some(name) = parameter.read_string_id("name") {
                        defaults.entry(name).or_insert_with(|| parameter.read_real("bitmap scale").unwrap_or(0.0));
                    }
                }
            }
        }
        Self { authored, defaults }
    }

    fn scale(&self, name: &str) -> [f32; 2] {
        let positive = |scale: f32| (scale.is_finite() && scale > 0.0).then_some(scale);
        let inherited = self.defaults.get(name).copied().and_then(positive).unwrap_or(1.0);
        match self.authored.get(name) {
            Some([x, y]) => [x.and_then(positive).unwrap_or(inherited), y.and_then(positive).unwrap_or(inherited)],
            None => [inherited, inherited],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kit_like() -> Halo2Water {
        Halo2Water { fov: 1.1, aspect: 1.3333, farz: 256.0, height: 2.0, ..Halo2Water::default() }
    }

    /// Rows of 29, the far row at `farz`, 168 indices a row pair (the
    /// engine's `168·rows − 168` bound), every index in range; the rows run
    /// from behind the camera out; each row's y spans ±r symmetrically. The
    /// control: a definition with a smaller fov has more rows (a finer step).
    #[test]
    fn the_grid_follows_the_tool() {
        let (vertices, indices) = water_grid(&kit_like());
        assert_eq!(vertices.len() % ROW, 0);
        let rows = vertices.len() / ROW;
        assert_eq!(indices.len(), 168 * rows - 168);
        assert!(indices.iter().all(|&i| (i as usize) < vertices.len()));
        assert!(vertices[0][0] < 0.0, "the first row starts behind the camera");
        assert_eq!(vertices[vertices.len() - 1][0], 256.0, "the last row at farz");
        let first = &vertices[..ROW];
        assert!((first[0][1] + first[ROW - 1][1]).abs() < 1e-4, "±r");
        assert!(first[0][1] > 0.0 && first[14][1].abs() < 1e-5);
        let (finer, _) = water_grid(&Halo2Water { fov: 0.5, ..kit_like() });
        assert!(finer.len() > vertices.len());
        // The tool's 10,000-index bound holds for the kit's definitions.
        assert!(indices.len() < 10_000);
    }

    /// The matrix: scaled by 1.5·d along forward (horizontal), the grid's
    /// origin under the camera at the water's height; widened only when the
    /// view is wider than the definition (the control: a narrow view keeps
    /// widen 1).
    #[test]
    fn the_matrix_follows_render_water_update_mesh() {
        let water = kit_like();
        let camera = WaterCamera { position: [10.0, 20.0, 7.0], forward: [0.6, 0.0, -0.8], fov_y: 1.0, aspect: 16.0 / 9.0, widescreen: false };
        let t = water_transform(&water, &camera);
        assert!((t[0] - 7.5).abs() < 1e-4 && t[2].abs() < 1e-6, "forward horizontal × 1.5·d (d = 5)");
        assert_eq!(&t[9..], &[10.0, 20.0, 2.0][..]);
        let narrow = water_transform(&water, &WaterCamera { fov_y: 0.3, aspect: 1.0, ..camera });
        assert!((narrow[4] - 7.5).abs() < 1e-4, "widen 1: left × 1.5·d");
        assert!(t[4] > narrow[4], "a wide view widens the grid");
        // The widescreen flag widens by 1.5 on the ratio (the control: off
        // above).
        let wide = water_transform(&water, &WaterCamera { widescreen: true, ..camera });
        assert!(wide[4] > t[4], "the widescreen ratio widens further");
        let biased = water_transform(&Halo2Water { dynamic_height_bias: 0.1, ..water.clone() }, &camera);
        assert!((biased[11] - 1.5).abs() < 1e-5);
    }

    /// c21 is `xmmword_CC5BF0`; c22 negates the centre's y and inverts the
    /// extents (one under the limit kept); c23 measures the pitch from the
    /// zenith (the control: pitch 0 puts the sun overhead, ½ + ½); c24 is
    /// the linear ramp in view depth, zero when a term is missing.
    #[test]
    fn the_vertex_rows_follow_render_water_set_constants() {
        let water = Halo2Water { center: [2.0, 3.0], extents: [4.0, 0.0], fog_near: 10.0, fog_far: 50.0, farz: 100.0, sun_spot_color: [0.1, 0.2, 0.3], ..kit_like() };
        let rows = water_vertex_rows(&water, 1000.0);
        assert_eq!(rows[0], [1.0, -1.0, -1.0, 0.5]);
        assert_eq!(rows[1], [2.0, -3.0, 0.25, 0.0]);
        assert_eq!(&rows[2][..3], &[0.5, 0.5, 1.0][..], "pitch 0: overhead");
        assert!((rows[2][3] - 0.497).abs() < 1e-3);
        let tilted = water_vertex_rows(&Halo2Water { sun_dir_pitch: std::f32::consts::FRAC_PI_2, ..water.clone() }, 1000.0);
        assert!((tilted[2][0] - 1.0).abs() < 1e-5 && (tilted[2][2] - 0.5).abs() < 1e-5, "pitch ½π, heading 0: along +x");
        // n = 100, f = 500: w = n → 0, w = f → 1.
        let [a, b, _, _] = rows[3];
        assert!((a * 100.0 + b).abs() < 1e-5 && (a * 500.0 + b - 1.0).abs() < 1e-5);
        assert_eq!(water_vertex_rows(&Halo2Water { fog_near: 0.0, ..water.clone() }, 1000.0)[3], [0.0; 4]);
        assert_eq!(rows[4], [0.1, 0.2, 0.3, 1.0]);
    }

    /// The pixel bump matrices turn by `atan2(forward.x, forward.y)` plus
    /// the offset: looking along +y is no turn (the control: along +x a
    /// quarter turn); the refraction's is negated.
    #[test]
    fn the_pixel_constants_follow_render_water() {
        let water = Halo2Water { reflection_bump_scale: 2.0, refraction_bump_scale: 1.0, fresnel_scale: 3.0, horizon_color: [0.5, 0.25, 0.0], ..kit_like() };
        let along_y = water_pixel_constants(&water, [0.0, 1.0, 0.0]);
        assert!((along_y[0][0] - 2.0).abs() < 1e-6 && along_y[0][1].abs() < 1e-6);
        assert!((along_y[1][0] + 1.0).abs() < 1e-6 && (along_y[2][3] - 3.0).abs() < 1e-6);
        let along_x = water_pixel_constants(&water, [1.0, 0.0, 0.0]);
        assert!((along_x[0][1] - 2.0).abs() < 1e-5 && (along_x[0][2] + 2.0).abs() < 1e-5, "{:?}", along_x[0]);
        assert_eq!(along_y[3], [0.5, 0.25, 0.0, 1.0]);
    }

    /// The reflection camera of a level view sees a point where the real
    /// camera sees its mirror image (the control: the real view does not);
    /// the target follows the frame's own eight.
    #[test]
    fn the_reflection_camera_mirrors_the_plane() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use blam_tags::math::RealPoint3d;
        let view = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 5.0 }, yaw: 0.0, pitch: 0.0, ..FreeCamera::default() }.view([64, 64]);
        let mirrored = mirrored_view(&view, 0.0);
        assert_eq!(mirrored.position[2], -5.0);
        let q = [10.0 * view.forward[0], 10.0 * view.forward[1] + 1.0, 7.0];
        let image = [q[0], q[1], -7.0];
        let (a, b) = (mirrored.clip(q), view.clip(image));
        assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3), "{a:?} {b:?}");
        assert!((view.clip(q)[1] - b[1]).abs() > 1e-2);
        assert_eq!(super::super::level_frame::h2_level_targets([64, 64]).len(), WATER_REFLECTION_INDEX);
    }

    /// The alpha clear links and validates, and writes alpha alone,
    /// unblended (the control: the water's own state blends).
    #[test]
    fn the_alpha_clear_writes_alpha_only() {
        use crate::app::model_preview::next::cache::shaders::StageSource;
        let clear = H2WaterAlphaClear::new().unwrap_or_else(|why| panic!("{why}"));
        for (stage, kind) in [(&clear.stages.vertex, crate::core::hlsl::emit::Stage::Vertex), (&clear.stages.fragment, crate::core::hlsl::emit::Stage::Pixel)] {
            let StageSource::Glsl { source, .. } = &stage.source else { panic!("GLSL") };
            crate::core::hlsl::wgpu_tests::naga_check(source, kind).unwrap_or_else(|why| panic!("{kind:?}: {why}"));
        }
        let state = H2WaterAlphaClear::state();
        assert_eq!(state.write_mask[0], wgpu::ColorWrites::ALPHA.bits() as u8);
        assert_eq!(state.blend[0], crate::app::model_preview::next::gpu::pipeline::BlendKey::NONE);
    }

    /// The pass's cull mode by name (the control: an unknown name keeps the
    /// pass's default).
    #[test]
    fn the_cull_state_maps_by_name() {
        assert_eq!(pass_cull(Some("none")), Some(CullKey::NONE));
        assert_eq!(pass_cull(Some("CW")), Some(CullKey::BACK), "the engine's ordinary cull");
        assert_eq!(pass_cull(Some("CCW")), Some(CullKey::FRONT));
        assert_eq!(pass_cull(Some("sideways")), None);
        assert_eq!(pass_cull(None), None);
    }

    /// The table: 4:3 and 5:4 resolutions are not widescreen, 16:9 and
    /// 16:10 are, and an unlisted one is (flag 3).
    #[test]
    fn widescreen_follows_the_resolution_table() {
        assert!(!widescreen([1024, 768]) && !widescreen([1280, 1024]));
        assert!(widescreen([1920, 1080]) && widescreen([1680, 1050]));
        assert!(widescreen([640, 360]) && widescreen([1000, 1000]));
    }

    /// The grid as a mesh: one vertex a grid point, the parts spanning
    /// every index.
    #[test]
    fn the_mesh_holds_the_grid() {
        let water = kit_like();
        let (vertices, indices) = water_grid(&water);
        let mesh = water_mesh(&water, Vec::new());
        assert_eq!(mesh.vertices.len(), vertices.len() * super::super::decorators::DECORATOR_STRIDE as usize);
        assert_eq!(mesh.indices.len(), indices.len());
        let x = f32::from_le_bytes(mesh.vertices[0..4].try_into().unwrap());
        assert_eq!(x, vertices[0][0]);
    }

    /// With `BLAM_TEST_H2EK`: Zanzibar's water shader resolves its layer-3
    /// pass with the translated classification, binds the reflection at a
    /// stage, and links through `link_translated` (the control: a shader
    /// that does not exist is refused).
    #[test]
    fn kit_water_pass_links() {
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2) else {
            eprintln!("kit_water_pass_links: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let Ok(bsp) = reader.load("scenarios\\multi\\zanzibar\\zanzibar", "scenario_structure_bsp", *b"sbsp") else {
            eprintln!("kit_water_pass_links: no zanzibar bsp");
            return;
        };
        let water = Halo2Water::read(&bsp.root()).expect("zanzibar draws water definition 0");
        let shader = water.shader.as_ref().expect("a water shader").path.clone();
        let (pass, reflection, cull) = water_pass(&reader, &shader).unwrap_or_else(|why| panic!("{why}"));
        eprintln!("NOTE water {shader}: reflection stages {reflection:?}, {} textures, cull {cull:?}", pass.textures.len());
        assert_eq!(cull, Some(CullKey::NONE), "water_static's cull state is none");
        assert!(!reflection.is_empty(), "the reflection extern is bound at a stage");
        let stages = super::super::shaders::link_translated(pass.vertex_source.as_deref().expect("translated"), pass.fragment.glsl()).unwrap_or_else(|why| panic!("{why}"));
        use crate::app::model_preview::next::cache::shaders::StageSource;
        use crate::core::hlsl::emit::Stage;
        for (stage, kind) in [(&stages.vertex, Stage::Vertex), (&stages.fragment, Stage::Pixel)] {
            let StageSource::Glsl { source, .. } = &stage.source else { panic!("not GLSL") };
            crate::core::hlsl::wgpu_tests::naga_check(source, kind).unwrap_or_else(|why| panic!("{kind:?}: {why}"));
        }
        assert!(water_pass(&reader, "shaders\\none\\such").is_err());
    }
}
