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
//!   clears it to the horizon colour and draws `render_sky` into it through
//!   the frame's `world_to_view` with its world-z column negated (the
//!   world's mirror, not a turn over the camera's up) and its back
//!   translation `2h − t` (`src[7..9]` negated, `src[12] = 2h − src[12]`,
//!   then `view_to_world` rebuilt, `sub_6C7900`): [`mirrored_view`]. `halo2_compose` adds that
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

use crate::app::model_preview::gen3::materials::StoredBlocksTexture as _;
use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::render::render_water_halo2::Halo2Water;
use blam_tags::TagStruct;

use super::decorators::{DecoratorVertex, decorator_layout};
use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use blam_sim::render::pass_animation_dx9::animation_function;
use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
use crate::app::model_preview::load::TagReader;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::SamplerState;
use blam_render::render::render_stages::TargetRef;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_sim::math::bounds::Aabb;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshPart;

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

/// Target 21's size: `render_water` draws the reflection's sky through a
/// window of `(top, left, bottom, right)` = `(0, 0, 256, 512)` (halo2_mcc_tool
/// `sub_8E2C70`: `src_3[12] = 0`, `src_3[13] = 0x02000100`), so the
/// reflection is 512 × 256 whatever the screen, and the water's
/// screen-position read (`oT1`) stretches it over the view: the game's
/// softness.
pub const WATER_REFLECTION_SIZE: [u32; 2] = [512, 256];

/// The reflection target (module doc, [`WATER_REFLECTION_SIZE`]).
pub fn reflection_target() -> blam_render::render::render_stages::TargetDesc {
    blam_render::render::render_stages::TargetDesc { name: "water reflection", format: super::materials::H2_TARGET_FORMAT, size: Some(WATER_REFLECTION_SIZE) }
}

/// The reflection target as the water samples it: bilinear, clamped. The
/// pass's stage reading it (`water_static` texture 1, `GLOBAL water
/// reflection`) sets U/V/W `clamp`, mag/min/mip `linear`; the target has one
/// level, so the mip filter reads it as bilinear.
pub fn reflection_texture() -> MaterialTexture {
    let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };
    MaterialTexture::frame(WATER_REFLECTION_TARGET, sampler)
}

/// `render_water`'s reflection view (halo2_mcc_tool `sub_8E2C70`): a copy
/// of the frame's render projection whose `world_to_view` 4×3 (the first 13
/// floats, written by `sub_8DA640` as the inverse of `view_to_world`, whose
/// axes are right `f × u`, up `right × f` and back `−f`, the eye last) has
/// floats 7..9 negated and float 12 set to `2h − float 12`; `view_to_world`
/// is then rebuilt from it (`sub_6C7900`). In a `real_matrix4x3`
/// (`scale, i, j, k, translation`, a point `x·i + y·j + z·k + t`) floats
/// 7..9 are `k`, the column world z goes through: every view axis's z
/// component, so the rotation is the view's times the world's mirror
/// `diag(1, 1, −1)` (sky directions land where the true mirror camera
/// sees them, `d → (dx, dy, −dz)`), not a turn over the camera's own up.
/// Float 12 is the translation's back component. Here: the view
/// matrix's column 2 negated and its `[3][2]` replaced, as the game does
/// (the sky stage's draws read `world_to_view`, `sub_B0E8D0`).
///
/// The sky the stage draws keeps the frame's node matrices (`render_sky`
/// offsets them by the global origin, `sub_8EB100(&global_origin, …)`,
/// matrices built once from the real camera), so `position` stays the
/// real eye; `forward` is the mirrored view's.
pub fn mirrored_view(view: &View, height: f32) -> View {
    let mut out = *view;
    for r in 0..3 {
        out.view[2][r] = -view.view[2][r];
    }
    out.view[3][2] = 2.0 * height - view.view[3][2];
    out.forward = [view.forward[0], view.forward[1], -view.forward[2]];
    out
}

/// Render layer 6's entry: the `water edge blend` passes over the structure.
pub const WATER_EDGE_BLEND: blam_render::render_methods::render_method_submit::EntryName = blam_render::render_methods::render_method_submit::EntryName("h2 water edge blend");

/// The alpha clear's entry, drawn on the screen quad right before the water.
pub const ALPHA_CLEAR: blam_render::render_methods::render_method_submit::EntryName = blam_render::render_methods::render_method_submit::EntryName("h2 water alpha clear");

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
    pub fn state() -> blam_render::rasterizer::rasterizer_states::PassState {
        use blam_render::rasterizer::rasterizer_states::CompareKey;
        use blam_render::rasterizer::rasterizer_states::PassState;
        PassState { depth_write: false, depth_compare: CompareKey::new(wgpu::CompareFunction::Always), cull: CullKey::NONE, write_mask: [wgpu::ColorWrites::ALPHA.bits() as u8, 0, 0, 0], ..PassState::default() }
    }
}

impl blam_render::render_methods::render_method_submit::MaterialPasses for H2WaterAlphaClear {
    fn pass(&self, entry: blam_render::render_methods::render_method_submit::EntryName, vertex: blam_render::render_methods::render_method_submit::VertexKind) -> Option<blam_render::render_methods::render_method_submit::PassRef> {
        let _ = vertex;
        (entry == ALPHA_CLEAR).then(|| blam_render::render_methods::render_method_submit::PassRef {
            vertex: self.stages.vertex.id(),
            fragment: Some(self.stages.fragment.id()),
            layout: super::screen::screen_layout().id(),
            interface: Some(self.stages.interface.clone()),
            state: Self::state(),
        })
    }

    fn textures(&self, entry: blam_render::render_methods::render_method_submit::EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        Vec::new()
    }

    /// The block past the header, zero: no bias, no pin, the bank unread.
    fn uniforms(&self, entry: blam_render::render_methods::render_method_submit::EntryName) -> Vec<u8> {
        if entry != ALPHA_CLEAR {
            return Vec::new();
        }
        let size = self.stages.interface.block.as_ref().map_or(0, |block| block.size as usize);
        vec![0u8; size.saturating_sub(blam_render::render::render::HEADER_BYTES)]
    }

    fn stage(&self, id: blam_render::rasterizer::ShaderId) -> Option<blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage> {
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
/// and what binding it needs besides the pass's own reading.
pub(in crate::app::model_preview) struct WaterPass {
    pub pass: Dx9DrawPass,
    /// The texture stages bound to `GLOBAL water reflection`.
    pub reflection: Vec<u32>,
    /// The pass's own `cull state` ([`pass_cull`]).
    pub cull: Option<CullKey>,
    /// The pixel shader's constants declared by name (`bumpenv1 :
    /// register(C0)`, [`named_registers`]): the translation keeps the name,
    /// so a value written by register must be written by that name too.
    pub named: Vec<(String, u32)>,
    /// The stages whose bitmap is a signed format ([`SIGNED_FORMATS`]): MCC
    /// creates `v8u8` as `R8G8_SNORM` ([`signed_texture`]).
    pub signed: Vec<u32>,
    /// A signed stage's `bitmap index` animation ([`WaterFlipbook`]).
    pub flipbook: Option<Arc<WaterFlipbook>>,
    /// Each texture stage's own `address state` ([`pass_address`]), by
    /// stage. MCC sets the sampler's U/V/W from it for every stage of the
    /// pass (`rasterizer_dx11_shader_submit_new.cpp`, halo2_mcc_tool
    /// `sub_B1AB70` → `sub_B23320(stage, 1..3, …)`, the cached
    /// `D3D11_SAMPLER_DESC`'s `AddressU/V/W`). The ocean's mask
    /// (`ocean_static_opaque` stage 2, `refraction_map`) is `clamp`: past the
    /// mask's edge it reads the edge (alpha 0, the alpha test kills the
    /// water), not the far side (H2-TUNNEL: 03b's road tunnel).
    pub address: Vec<(u32, [wgpu::AddressMode; 3])>,
}

/// A shader pass texture's `address state[0]` as the sampler's U/V/W.
/// `border` is left out (`None`: the stage keeps its default) `[not read:
/// the border colour's path]`.
pub fn pass_address(texture: &TagStruct<'_>) -> Option<[wgpu::AddressMode; 3]> {
    let state = texture.field("address state").and_then(|f| f.as_block()).and_then(|b| b.element(0))?;
    let mode = |name: &str| match state.read_enum_option(name).as_deref() {
        Some("wrap") => Some(wgpu::AddressMode::Repeat),
        Some("mirror") => Some(wgpu::AddressMode::MirrorRepeat),
        Some("clamp" | "clamp to edge") => Some(wgpu::AddressMode::ClampToEdge),
        _ => None,
    };
    Some([mode("U address mode")?, mode("V address mode")?, mode("W address mode")?])
}

/// A stage's `bitmap index` flipbook: which image of its bitmap the draw
/// binds at a time (the bump's ripples: `scenarios\\bitmaps\\water\\water`,
/// 17 images, `water_beach_overlay`'s function 0 → 17 over ½ s), by the
/// game's rule (`h2::shader::level_resolve::IndexAnimation`, shared with the
/// level path).
pub struct WaterFlipbook {
    pub slot: u32,
    pub frames: Vec<MaterialTexture>,
    animation: crate::app::model_preview::h2::shader::level_resolve::IndexAnimation,
}

impl WaterFlipbook {
    /// The image bound at `time`.
    pub fn frame_at(&self, time: f32) -> usize {
        self.animation.frame_at(time, self.frames.len())
    }
}

/// The `bitmap index` flipbook of `slot`'s bitmap parameter `name` in
/// `shader_path` (its images each a signed texture), when the shader animates
/// it and the template lets it.
fn water_flipbook(reader: &TagReader, shader_path: &str, name: &str, bitmap: &str, slot: u32) -> Option<WaterFlipbook> {
    use crate::app::model_preview::h2::shader::level_resolve::IndexAnimation;
    let shader = reader.load(shader_path, "shader", *b"shad").ok()?;
    let template = shader.root().read_tag_ref_path("template").filter(|p| !p.is_empty()).and_then(|t| reader.load(&t, "shader_template", *b"stem").ok());
    let animation = IndexAnimation::read(shader.root(), template.as_ref().map(|t| t.root()), name)?;
    let count = reader.load(bitmap, "bitmap", *b"bitm").ok()?.root().field("bitmaps").and_then(|f| f.as_block()).map_or(0, |b| b.len());
    let frames: Vec<MaterialTexture> = (0..count)
        .filter_map(|i| crate::app::model_preview::materials::decode_game_image(reader, bitmap, blam_tags::bitmap::SamplerKind::Texture2D, i))
        .filter_map(|image| signed_texture(&image))
        .collect();
    (frames.len() == count && count > 1).then_some(WaterFlipbook { slot, frames, animation })
}

impl WaterPass {
    /// The bindings that replace the pass's own: the reflection target,
    /// each signed stage's image as a signed texture, and every other image
    /// stage sampled with the pass's own address modes (`address`).
    pub fn replaced_textures(&self) -> Vec<(u32, MaterialTexture)> {
        use blam_render::render_methods::render_method_submit_dx9::Dx9TextureSource;
        use blam_shade::interface::TextureKind as InterfaceTextureKind;
        let mut out: Vec<(u32, MaterialTexture)> = self.reflection.iter().map(|&slot| (slot, reflection_texture())).collect();
        let addressed = |slot: u32, mut texture: MaterialTexture| {
            if let Some((_, modes)) = self.address.iter().find(|(s, _)| *s == slot) {
                texture.sampler.address = *modes;
            }
            texture
        };
        for unit in &self.pass.textures {
            let Dx9TextureSource::Image(Some(image)) = &unit.source else { continue };
            if self.reflection.contains(&unit.slot) {
                continue;
            }
            if self.signed.contains(&unit.slot) {
                if let Some(texture) = signed_texture(image) {
                    out.push((unit.slot, addressed(unit.slot, texture)));
                }
            } else if self.address.iter().any(|(s, _)| *s == unit.slot) && matches!(&**image, blam_sim::bitmaps::bitmap_images::Image::Flat(_)) {
                out.push((unit.slot, addressed(unit.slot, super::materials::flipbook_texture(image, unit.mips.as_ref(), InterfaceTextureKind::D2))));
            }
        }
        out
    }
}

/// The pass of [`WaterPass`].
pub(in crate::app::model_preview) fn water_pass(reader: &TagReader, shader_path: &str) -> Result<WaterPass, String> {
    use blam_sim::decorators::decorators_halo2::DecoratorSlot;
    let mut passes = translated_layer_passes(reader, shader_path, Dx9Layer::Lightmap.tag_name(), DecoratorSlot::Rigid, Some(1))?;
    let (drawn, path, implementation, named) = passes.pop().ok_or_else(|| format!("{shader_path}: no render layer 3 pass"))?;
    // The reflection's stages, by the pass tag's own extern names.
    let mut reflection = Vec::new();
    let mut signed = Vec::new();
    let mut flipbook = None;
    let mut cull = None;
    let mut address = Vec::new();
    let bitmaps = shader_bitmaps(reader, shader_path);
    if let Ok(tag) = reader.load(&path, "shader_pass", *b"spas") {
        let element = tag.root().field("implementations").and_then(|f| f.as_block()).and_then(|b| b.element(implementation));
        cull = element.as_ref().and_then(|i| i.field("cull state")).and_then(|f| f.as_block()).and_then(|b| b.element(0)).and_then(|state| pass_cull(state.read_enum_option("mode").as_deref()));
        if let Some(textures) = element.as_ref().and_then(|i| i.field("textures")).and_then(|f| f.as_block()) {
            for (slot, texture) in textures.iter().enumerate() {
                if let Some(modes) = pass_address(&texture) {
                    address.push((slot as u32, modes));
                }
                if texture.read_enum_option("source extern").as_deref() == Some("GLOBAL water reflection") {
                    reflection.push(slot as u32);
                }
                let parameter = texture.read_string_id("source parameter").unwrap_or_default();
                if let Some(bitmap) = bitmaps.get(&parameter)
                    && bitmap_format(reader, bitmap).is_some_and(|format| SIGNED_FORMATS.contains(&format.as_str()))
                {
                    signed.push(slot as u32);
                    if flipbook.is_none() {
                        flipbook = water_flipbook(reader, shader_path, &parameter, bitmap, slot as u32).map(Arc::new);
                    }
                }
            }
        }
    }
    Ok(WaterPass { pass: drawn, reflection, cull, named, signed, flipbook, address })
}

/// The bitmap formats MCC creates as `_SNORM` textures
/// (`common::image::ImageTexels::of`).
pub const SIGNED_FORMATS: [&str; 3] = ["v8u8", "q8w8v8u8", "v16u16"];

/// The shader's bitmap parameters: name to bitmap path.
fn shader_bitmaps(reader: &TagReader, shader_path: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(shader) = reader.load(shader_path, "shader", *b"shad") else { return out };
    if let Some(block) = shader.root().field("parameters").and_then(|f| f.as_block()) {
        for parameter in block.iter() {
            let (Some(name), Some(bitmap)) = (parameter.read_string_id("name"), parameter.read_tag_ref_path("bitmap").filter(|p| !p.is_empty())) else { continue };
            out.entry(name).or_insert(bitmap);
        }
    }
    out
}

/// The format of a bitmap tag's first image.
fn bitmap_format(reader: &TagReader, path: &str) -> Option<String> {
    let tag = reader.load(path, "bitmap", *b"bitm").ok()?;
    tag.root().field("bitmaps").and_then(|f| f.as_block()).and_then(|b| b.element(0)).and_then(|image| image.read_enum_option("format"))
}

/// A pixel shader's constants declared by name with a register: `float4
/// bumpenv1 : register(C0);` → `("bumpenv1", 0)`. Names that are their
/// register's own (`c1`) are left out.
pub fn named_registers(psh: &str) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    for line in psh.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        let Some((declaration, binding)) = code.split_once(':') else { continue };
        let mut words = declaration.split_whitespace();
        let (Some(kind), Some(name), None) = (words.next(), words.next(), words.next()) else { continue };
        if !matches!(kind, "float" | "float2" | "float3" | "float4") {
            continue;
        }
        let Some(register) = binding.trim().strip_prefix("register(").and_then(|rest| rest.split(')').next()) else { continue };
        let Some(index) = register.strip_prefix(['c', 'C']).and_then(|n| n.parse::<u32>().ok()) else { continue };
        if name == format!("c{index}") {
            continue;
        }
        out.push((name.to_owned(), index));
    }
    out
}

/// A signed image as MCC creates it (`R8G8_SNORM` for `v8u8`): the decode
/// biases each signed byte by 128 (`blam_tags::bitmap` `v8u8`), so the
/// bytes come back by subtracting it; blue 0 and alpha 1, as an `R8G8`
/// texture samples. Its chain is the box filter of the signed values.
pub fn signed_texture(image: &Arc<blam_sim::bitmaps::bitmap_images::Image>) -> Option<MaterialTexture> {
    use blam_sim::bitmaps::bitmap_images::Image;
    let Image::Flat(flat) = &**image else { return None };
    if !flat.whole() {
        return None;
    }
    let address = Arc::as_ptr(image) as usize;
    let key = blam_render::cache::texture_cache::TextureKey::new(&format!("<halo2 signed image {address:x}>"), 0);
    let sampler = SamplerState::wrap();
    // H4-WARTHOG: the top is read when the texture is made, from the
    // bitmap's own top level at full size where its decode came from one
    // (its stored blocks, decoded signed), else from the decode.
    let blocks = crate::app::model_preview::gen3::materials::stored_blocks(image).filter(|blocks| !blocks.cube);
    Some(MaterialTexture { key, sampler, source: Arc::new(SignedSource { blocks, _image: Arc::clone(image) }) })
}

/// [`signed_texture`]'s pixels, read when the texture is made.
struct SignedSource {
    /// The bitmap's stored blocks, where the decode came from one.
    blocks: Option<Arc<crate::app::model_preview::gen3::materials::StoredBlocks>>,
    /// The image the key names by address, held so the address stays its
    /// own: a flipbook decodes its images one after another, and with each
    /// dropped once converted the next took its address, so every image
    /// shared one key and the cache bound the first for all (F16: the
    /// ripples stood still in the app).
    _image: Arc<blam_sim::bitmaps::bitmap_images::Image>,
}

impl SignedSource {
    /// The top level as signed pairs, and its size.
    fn top(&self) -> Result<(Vec<[i8; 2]>, usize, usize), String> {
        use blam_sim::bitmaps::bitmap_images::Image;
        use blam_sim::bitmaps::bitmap_images::ImageTexels;
        use blam_render::cache::texture_cache::OwnedTexture;
        if let Some(blocks) = &self.blocks
            && let OwnedTexture::Raw { bytes, width, height, .. } = blocks.viewed_as(ImageTexels::Signed).load()?
        {
            let (width, height) = (width as usize, height as usize);
            let top = bytes.get(..width * height * 4).ok_or("a signed map short of its top")?;
            return Ok((top.chunks(4).map(|px| [px[0] as i8, px[1] as i8]).collect(), width, height));
        }
        let Image::Flat(flat) = &*self._image else { return Err("a signed map that is not flat".to_owned()) };
        let top = flat.rgba[..flat.width * flat.height * 4].chunks(4).map(|px| [px[0].wrapping_sub(128) as i8, px[1].wrapping_sub(128) as i8]).collect();
        Ok((top, flat.width, flat.height))
    }
}

/// Every level of a signed two-channel image from `top`, box filtered, as
/// `Rgba8Snorm` bytes (blue 0, alpha 127): the bytes and the level count.
pub fn signed_chain(top: &[[i8; 2]], width: usize, height: usize) -> (Vec<u8>, u32) {
    let mut bytes = Vec::new();
    let mut level: Vec<[i8; 2]> = top.to_vec();
    let (mut w, mut h) = (width, height);
    let mut levels = 0;
    loop {
        for [r, g] in &level {
            bytes.extend_from_slice(&[*r as u8, *g as u8, 0, 127]);
        }
        levels += 1;
        if w == 1 && h == 1 {
            break;
        }
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = Vec::with_capacity(nw * nh);
        for y in 0..nh {
            for x in 0..nw {
                let mut sum = [0i32; 2];
                let mut n = 0;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = ((2 * x + dx).min(w - 1), (2 * y + dy).min(h - 1));
                    let p = level[sy * w + sx];
                    sum[0] += i32::from(p[0]);
                    sum[1] += i32::from(p[1]);
                    n += 1;
                }
                next.push(sum.map(|s| (s as f32 / n as f32).round() as i8));
            }
        }
        level = next;
        (w, h) = (nw, nh);
    }
    (bytes, levels)
}

impl blam_render::cache::texture_cache::TextureSource for SignedSource {
    fn load(&self) -> Result<blam_render::cache::texture_cache::OwnedTexture, String> {
        use blam_render::cache::texture_cache::OwnedTexture;
        let (top, width, height) = self.top()?;
        let (bytes, mips) = signed_chain(&top, width, height);
        Ok(OwnedTexture::Raw {
            format: wgpu::TextureFormat::Rgba8Snorm,
            kind: blam_render::rasterizer::TextureKind::D2,
            width: width as u32,
            height: height as u32,
            mips,
            order: blam_tags::bitmap::SubresourceOrder::ChainMajor,
            bytes,
        })
    }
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
    use blam_sim::decorators::decorators_halo2::DecoratorSlot;
    Ok(translated_layer_passes(reader, shader_path, WATER_EDGE_BLEND_LAYER, DecoratorSlot::World, None)?.into_iter().map(|(pass, _, _, _)| pass).collect())
}

/// `shader_path`'s passes on the template layer `layer` (implementation 0),
/// at most `limit` of them, each prepared with classification `slot`
/// (0 for World/Decal, 1 for Rigid) of its vertex shader translated:
/// `(pass, shader_pass path, implementation, named registers)`.
#[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
fn translated_layer_passes(
    reader: &TagReader,
    shader_path: &str,
    layer: &str,
    slot: blam_sim::decorators::decorators_halo2::DecoratorSlot,
    limit: Option<usize>,
) -> Result<Vec<(Dx9DrawPass, String, usize, Vec<(String, u32)>)>, String> {
    use crate::app::model_preview::h2::shader::decorator_stage::decorator_vertex_source;
    use crate::app::model_preview::h2::shader::{prepare_draw_pass, resolve_h2_layer_passes};
    let shader = reader.load(shader_path, "shader", *b"shad").map_err(|e| format!("{shader_path}: {e}"))?;
    let load = |p: &str, extension: &str, group: &[u8; 4]| reader.load(p, extension, *group).ok();
    let passes = resolve_h2_layer_passes(&shader, load, layer, 0)?;
    let kit = reader.source().loose_root().ok_or("not a loose kit: no pixel shader sources")?;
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
            |p, kind| crate::app::model_preview::materials::decode_game_image(reader, p, kind, 0),
            |name| scales.scale(name),
            Some((stage, source)),
        )
        .map_err(|e| format!("{}: {e}", pass.path))?;
        out.push((drawn, pass.path.clone(), pass.implementation, named_registers(&psh)));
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
                // Only what the template's parameter lets the compiler apply
                // (`h2::shader::template_takes_animation`); without a
                // template, everything the shader authors.
                let takes = |kind: &str| {
                    template.is_none_or(|t| crate::app::model_preview::h2::shader::template_takes_animation(crate::app::model_preview::h2::shader::template_parameter(t, &name), kind))
                };
                let value_of = |kind: &str| {
                    if !takes(kind) {
                        return None;
                    }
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
        let biased = water_transform(&Halo2Water { dynamic_height_bias: 0.1, ..water }, &camera);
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
        assert_eq!(water_vertex_rows(&Halo2Water { fog_near: 0.0, ..water }, 1000.0)[3], [0.0; 4]);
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

    /// `mirrored_view` is `sub_8E2C70`'s edit of the game's `world_to_view`
    /// 4×3: built as `sub_8DA640` builds it (view_to_world axes right
    /// `f × u`, up `right × f`, back `−f`, eye; inverted as `sub_6C7900`
    /// does, transposing the axes), floats 7..9 negated and float 12 set to
    /// `2h − float 12`, then read back as our view matrix, at a level and a
    /// pitched, yawed camera. The control: the old reading (the camera's up
    /// row negated, eye mirrored) agrees with the game only at pitch 0. The
    /// target follows the frame's own eight.
    #[test]
    #[allow(clippy::needless_range_loop, reason = "the index reads parallel arrays")]
    fn the_reflection_view_is_render_waters_edit_of_world_to_view() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_tags::math::RealPoint3d;
        let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let normalize = |v: [f32; 3]| {
            let l = dot(v, v).sqrt();
            v.map(|c| c / l)
        };
        let old = |view: &View, height: f32| {
            let mut out = *view;
            let dz = 2.0 * (view.position[2] - height);
            for r in 0..4 {
                out.view[3][r] += view.view[2][r] * dz;
            }
            for column in out.view.iter_mut() {
                column[1] = -column[1];
            }
            out
        };
        let h = -4.25;
        for (pitch, old_agrees) in [(0.0f32, true), (-0.3, false), (0.25, false)] {
            let view = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 5.0 + h }, yaw: 0.7, pitch, ..FlyingCamera::default() }.view([64, 64]);
            let (e, f) = (view.position, view.forward);
            // `sub_8DA640`: the camera's forward and up (world up for a
            // camera without roll, its own up the cross of right and f).
            let right = normalize(cross(f, [0.0, 0.0, 1.0]));
            let up = normalize(cross(right, f));
            let back = f.map(|c| -c);
            let mut w = [0.0f32; 13];
            w[0] = 1.0;
            for k in 0..3 {
                // world_to_view = the transpose: float 1 + 3k + r is axis
                // r's component k.
                for (r, axis) in [right, up, back].iter().enumerate() {
                    w[1 + 3 * k + r] = axis[k];
                }
            }
            for (r, axis) in [right, up, back].iter().enumerate() {
                w[10 + r] = -dot(*axis, e);
            }
            // `sub_8E2C70`.
            for k in 7..10 {
                w[k] = -w[k];
            }
            w[12] = 2.0 * h - w[12];
            let ours = mirrored_view(&view, h);
            for c in 0..4 {
                for r in 0..3 {
                    assert!((ours.view[c][r] - w[1 + 3 * c + r]).abs() < 1e-5, "pitch {pitch} [{c}][{r}]: {} game {}", ours.view[c][r], w[1 + 3 * c + r]);
                }
            }
            let turned = old(&view, h);
            let agrees = (0..3).all(|c| (0..3).all(|r| (turned.view[c][r] - ours.view[c][r]).abs() < 1e-5));
            assert_eq!(agrees, old_agrees, "pitch {pitch}");
        }
        assert_eq!(super::super::level_frame::h2_level_targets([64, 64]).len(), WATER_REFLECTION_INDEX);
    }

    /// The water's screen reads (`oT1`/`oT2` = `((x + w), (w − y)) / 2w`
    /// through c21, D3D's rows) land on the row the renderer stores its own
    /// pixel at, and on the row the reflection's sky stage stored the
    /// mirror image of what the pixel reflects: the stage is linked turned
    /// in its bank, so the clip the HLSL reads is the rasterized one. The
    /// control: the bank unturned (the turn after `main`, as the decorators
    /// link) puts the same pixel at the same place but reads row `1 − v`,
    /// the mirrored double image of 03a's bay.
    #[test]
    fn the_water_screen_reads_land_on_their_own_row() {
        use super::super::decorators::{decorator_bank, fade_row};
        use super::super::shaders::{BABOON_TRANSLATED_CLIP_TURNED_IN_BANK, turn_bank_clip};
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_tags::math::RealPoint3d;
        assert!(!BABOON_TRANSLATED_CLIP_TURNED_IN_BANK.contains("clip.y = -clip.y"));
        let water = kit_like();
        let view = FlyingCamera { position: RealPoint3d { x: 3.0, y: -2.0, z: 9.0 }, yaw: 0.4, pitch: 0.0, ..FlyingCamera::default() }.view([96, 64]);
        let placed = water_transform(&water, &WaterCamera::of(&view));
        let rows = [[0.0; 4]; blam_sim::render::render_globals_dx9::DX9_TEXTURE_ROWS];
        let plain = decorator_bank(&view, &placed, true, &rows, None, fade_row(None));
        let mut turned = plain.clone();
        turn_bank_clip(&mut turned);
        // A sky point above the water (far: the reflection draws the sky,
        // whose translation the game's view does not mirror exactly), its
        // image below the plane, and the water point on the ray from the
        // eye to the image.
        let (e, h) = (view.position, water.height);
        let q = [e[0] + 4.0e5 * view.forward[0] - 6.0e4, e[1] + 4.0e5 * view.forward[1] + 4.0e4, h + 1.5e5];
        let image = [q[0], q[1], 2.0 * h - q[2]];
        let t = (e[2] - h) / (e[2] - image[2]);
        let p = [e[0] + t * (image[0] - e[0]), e[1] + t * (image[1] - e[1]), h];
        let clip = |bank: &[[f32; 4]]| -> [f32; 4] { std::array::from_fn(|r| bank[r][0] * p[0] + bank[r][1] * p[1] + bank[r][2] * p[2] + bank[r][3]) };
        let (ours, unturned) = (clip(&turned), clip(&plain));
        // The rasterized position is the one the plain link turns after `main`.
        assert!((ours[1] + unturned[1]).abs() < 1e-4 && (ours[3] - unturned[3]).abs() < 1e-4);
        let real = view.clip(p);
        assert!((unturned[1] / unturned[3] - real[1] / real[3]).abs() < 1e-4, "c0..c3 are the view's rows");
        // wgpu stores NDC +1 at row 0: the pixel's own texture row.
        let row = (1.0 - ours[1] / ours[3]) * 0.5;
        let c21 = WATER_SCREEN_ROW;
        let read = |r: [f32; 4]| (r[3] * c21[2] + r[1]) * c21[1] / (r[3] * c21[0] + r[3]);
        assert!((read(ours) - row).abs() < 1e-5, "{} {row}", read(ours));
        // The sky stage stores q from the mirrored camera, turned: its row.
        let mirrored = mirrored_view(&view, h).clip(q);
        let stored = (1.0 + mirrored[1] / mirrored[3]) * 0.5;
        assert!((read(ours) - stored).abs() < 1e-4, "{} {stored}", read(ours));
        assert!((row - 0.5).abs() > 0.05, "off the centre row");
        assert!((read(unturned) - (1.0 - row)).abs() < 1e-5, "the control reads the mirror row");
    }

    /// The alpha clear links and validates, and writes alpha alone,
    /// unblended (the control: the water's own state blends).
    #[test]
    fn the_alpha_clear_writes_alpha_only() {
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        let clear = H2WaterAlphaClear::new().unwrap_or_else(|why| panic!("{why}"));
        for (stage, kind) in [(&clear.stages.vertex, blam_shade::hlsl::emit::Stage::Vertex), (&clear.stages.fragment, blam_shade::hlsl::emit::Stage::Pixel)] {
            let StageSource::Glsl { source, .. } = &stage.source else { panic!("GLSL") };
            blam_shade::hlsl::naga_check::naga_check(source, kind).unwrap_or_else(|why| panic!("{kind:?}: {why}"));
        }
        let state = H2WaterAlphaClear::state();
        assert_eq!(state.write_mask[0], wgpu::ColorWrites::ALPHA.bits() as u8);
        assert_eq!(state.blend[0], blam_render::rasterizer::rasterizer_states::BlendKey::NONE);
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

    /// With `BLAM_TEST_H2EK`: a flipbook's images are distinct textures to
    /// the cache (each its own key, each key its own pixels), so stepping
    /// the frame binds another picture. The control: the same image
    /// converted twice keeps one key.
    #[test]
    fn kit_flipbook_images_have_their_own_keys() {
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2) else {
            eprintln!("kit_flipbook_images_have_their_own_keys: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let Ok(bsp) = reader.load("scenarios\\multi\\zanzibar\\zanzibar", "scenario_structure_bsp", *b"sbsp") else {
            eprintln!("kit_flipbook_images_have_their_own_keys: no zanzibar bsp");
            return;
        };
        let water = Halo2Water::read(&bsp.root()).expect("zanzibar draws water definition 0");
        let built = water_pass(&reader, &water.shader.as_ref().expect("a shader").path).unwrap_or_else(|why| panic!("{why}"));
        let flipbook = built.flipbook.as_ref().expect("zanzibar's bump animates its bitmap index");
        let keys: std::collections::HashSet<_> = flipbook.frames.iter().map(|t| t.key.clone()).collect();
        assert_eq!(keys.len(), flipbook.frames.len(), "one key an image");
        let image = crate::app::model_preview::materials::decode_game_image(&reader, "scenarios\\bitmaps\\water\\water_mip", blam_tags::bitmap::SamplerKind::Texture2D, 0).expect("image 0");
        assert_eq!(signed_texture(&image).unwrap().key, signed_texture(&image).unwrap().key);
    }

    /// The user's report (F16, 03a): the reflection moved with the camera
    /// ("shifts up instead of down when I look up, rotates left instead of
    /// right when I look left"). Through the game's reflection view a far
    /// sky direction `d` lands where the real view sees the world's mirror
    /// of it, `(dx, dy, −dz)`, at every pitch and yaw: the reflection of
    /// the skyline stays put in the world as the camera turns. The
    /// control: turning `d` over the camera's own up (the old reading)
    /// agrees only for a level camera.
    #[test]
    fn the_reflection_shows_the_world_mirror_at_any_pitch() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_tags::math::RealPoint3d;
        let ndc = |c: [f32; 4]| [c[0] / c[3], c[1] / c[3]];
        let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3;
        for (yaw, pitch, turn_agrees) in [(0.2f32, 0.0f32, true), (0.2, -0.3, false), (-2.0, 0.35, false), (1.1, -0.1, false)] {
            let view = FlyingCamera { position: RealPoint3d { x: 3.0, y: -2.0, z: 1.0 }, yaw, pitch, ..FlyingCamera::default() }.view([64, 64]);
            let mirrored = mirrored_view(&view, -4.0);
            let up = [view.view[0][1], view.view[1][1], view.view[2][1]];
            let f = view.forward;
            // A sky direction whose mirror lies just off the view's centre.
            let m = [f[0] - 0.1 * up[0] + 0.05, f[1] - 0.1 * up[1], f[2] - 0.1 * up[2]];
            let d = [m[0], m[1], -m[2]];
            let far = |e: [f32; 3], d: [f32; 3]| [e[0] + 1.0e6 * d[0], e[1] + 1.0e6 * d[1], e[2] + 1.0e6 * d[2]];
            let seen = ndc(mirrored.clip(far(view.position, d)));
            let world = ndc(view.clip(far(view.position, [d[0], d[1], -d[2]])));
            assert!(world[0].abs() < 1.0 && world[1].abs() < 1.0, "yaw {yaw} pitch {pitch}: the mirror {world:?} is on screen");
            assert!(near(seen, world), "yaw {yaw} pitch {pitch}: {seen:?} {world:?}");
            let k = 2.0 * (d[0] * up[0] + d[1] * up[1] + d[2] * up[2]);
            let turned = ndc(view.clip(far(view.position, [d[0] - k * up[0], d[1] - k * up[1], d[2] - k * up[2]])));
            assert_eq!(near(turned, world), turn_agrees, "yaw {yaw} pitch {pitch}: turned {turned:?} world {world:?}");
        }
    }

    /// The reflection is 512 × 256 at any view size (the control: a scene
    /// target, `size: None`, would follow the view).
    #[test]
    fn the_reflection_target_is_the_games_size() {
        let target = reflection_target();
        for view in [[1230, 784], [2460, 1568], [64, 64]] {
            assert_eq!(target.size_at(view), [512, 256]);
        }
        let scene = blam_render::render::render_stages::TargetDesc { size: None, ..reflection_target() };
        assert_eq!(scene.size_at([1230, 784]), [1230, 784]);
        assert_eq!(reflection_texture().sampler.address[0], wgpu::AddressMode::ClampToEdge);
    }

    /// `sub_A7F050`'s image: 0 below 1, else the floor of the value modulo
    /// the count: steps, no blend (the control: rounding would bind image 17
    /// mod 17 = 0 at 16.6, and 1.0 is image 1, not a blend of 0 and 1).
    #[test]
    fn the_flipbook_steps_as_the_game_does() {
        assert_eq!(crate::app::model_preview::h2::shader::level_resolve::index_frame(0.0, 17), 0);
        assert_eq!(crate::app::model_preview::h2::shader::level_resolve::index_frame(0.99, 17), 0);
        assert_eq!(crate::app::model_preview::h2::shader::level_resolve::index_frame(1.0, 17), 1);
        assert_eq!(crate::app::model_preview::h2::shader::level_resolve::index_frame(16.6, 17), 16);
        assert_eq!(crate::app::model_preview::h2::shader::level_resolve::index_frame(17.0, 17), 0);
        assert_eq!(crate::app::model_preview::h2::shader::level_resolve::index_frame(18.5, 17), 1);
        assert_eq!(crate::app::model_preview::h2::shader::level_resolve::index_frame(f32::NAN, 17), 0);
        assert_eq!(crate::app::model_preview::h2::shader::level_resolve::index_frame(5.0, 0), 0);
    }

    /// With `BLAM_TEST_H2EK`: 03a's water bump is a 17-image flipbook over
    /// ½ s: its image moves with the time and holds at one time (the
    /// control: two reads at one time agree; a time ¼ s on binds another).
    #[test]
    fn kit_water_bump_flipbook_runs_on_the_clock() {
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2) else {
            eprintln!("kit_water_bump_flipbook_runs_on_the_clock: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let Ok(bsp) = reader.load("scenarios\\solo\\03a_oldmombasa\\earthcity_2", "scenario_structure_bsp", *b"sbsp") else {
            eprintln!("kit_water_bump_flipbook_runs_on_the_clock: no earthcity_2");
            return;
        };
        let water = Halo2Water::read(&bsp.root()).expect("a water definition");
        let built = water_pass(&reader, &water.shader.as_ref().expect("a shader").path).unwrap_or_else(|why| panic!("{why}"));
        let flipbook = built.flipbook.as_ref().expect("the bump animates its bitmap index");
        assert_eq!(flipbook.slot, 0);
        assert_eq!(flipbook.frames.len(), 17);
        let frames: Vec<usize> = (0..8).map(|k| flipbook.frame_at(k as f32 * 0.06)).collect();
        eprintln!("NOTE flipbook frames {frames:?}");
        assert_eq!(flipbook.frame_at(0.1), flipbook.frame_at(0.1));
        assert_ne!(flipbook.frame_at(0.1), flipbook.frame_at(0.35));
        assert!(frames.windows(2).any(|w| w[0] != w[1]));
    }

    /// The water shaders' constants declared by name read their register
    /// (`water_static`'s `bumpenv1..3` and `fog_color`); a sampler, a
    /// texture and a constant already named for its register are left out
    /// (the control: `c1` stays the translation's own name).
    #[test]
    fn named_registers_read_the_declarations() {
        let psh = "DX11_sampler2D(0);\nSamplerState s0 : register(s0);\nTexture2D s0tex : register(t0);\nfloat4 bumpenv1 : register(C0);\nfloat4 bumpenv2 : register(C1); // .r=m00\nfloat3 fog_color : register(C3);\nfloat4 c1 : register(C1);\nfloat4 zwriteout : register(c16);\nfloat4 main(float4 tc0 : TEXCOORD0) : COLOR\n";
        assert_eq!(
            named_registers(psh),
            vec![("bumpenv1".to_owned(), 0), ("bumpenv2".to_owned(), 1), ("fog_color".to_owned(), 3), ("zwriteout".to_owned(), 16)]
        );
    }

    /// The signed bump comes back from the decode's bias: 128 + u reads u
    /// (`R8G8_SNORM`, blue 0, alpha 1), and its levels average the signed
    /// values (the control: an unsigned read of the flat texel 128 would be
    /// ½, not 0, and a level of ±127 would average to 128 there, not 0).
    #[test]
    fn signed_bumps_read_as_mcc_creates_them() {
        let decoded = |u: i8, v: i8| [(i16::from(u) + 128) as u8, (i16::from(v) + 128) as u8];
        let top: Vec<[i8; 2]> = [decoded(0, 0), decoded(127, -128), decoded(-127, 64), decoded(5, -5)].iter().map(|p| [p[0].wrapping_sub(128) as i8, p[1].wrapping_sub(128) as i8]).collect();
        assert_eq!(top, vec![[0, 0], [127, -128], [-127, 64], [5, -5]]);
        let (bytes, levels) = signed_chain(&top, 2, 2);
        assert_eq!(levels, 2);
        assert_eq!(&bytes[..4], &[0, 0, 0, 127]);
        assert_eq!(&bytes[4..8], &[127, 128, 0, 127], "−128 as its byte");
        // Level 1: (0 + 127 − 127 + 5) / 4 = 1, (0 − 128 + 64 − 5) / 4 = −17.
        assert_eq!(&bytes[16..20], &[1, (-17i8) as u8, 0, 127]);
    }

    /// Diagnostic (F16 ripples), with `BLAM_TEST_H2EK`: 03a's water pass
    /// (`water_beach_overlay`): its texture rows at two times, its rows'
    /// animations, and each unit's image (size, the red and green range).
    #[test]
    fn kit_water_bump_diagnostic() {
        use blam_sim::bitmaps::bitmap_images::Image;
        use blam_render::render_methods::render_method_submit_dx9::Dx9TextureSource;
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2) else {
            eprintln!("kit_water_bump_diagnostic: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let Ok(bsp) = reader.load("scenarios\\solo\\03a_oldmombasa\\earthcity_2", "scenario_structure_bsp", *b"sbsp") else {
            eprintln!("kit_water_bump_diagnostic: no earthcity_2");
            return;
        };
        let water = Halo2Water::read(&bsp.root()).expect("a water definition");
        let shader = water.shader.as_ref().expect("a shader").path.clone();
        let built = water_pass(&reader, &shader).unwrap_or_else(|why| panic!("{why}"));
        let pass = &built.pass;
        eprintln!("DIAG {shader}: stage {:?}, reflection stages {:?}, named {:?}, signed {:?}", pass.stage, built.reflection, built.named, built.signed);
        eprintln!("DIAG rows {:?}", pass.texture_rows);
        for time in [0.0f32, 0.37] {
            let rows = pass.texture_rows_at(blam_sim::render::pass_animation_dx9::Dx9Clock { time, values: None }, &[0.0; 4]);
            eprintln!("DIAG rows at {time}: {:?}", &rows[..4]);
        }
        eprintln!("DIAG animated rows {}, row values {}", pass.animated_rows.len(), pass.animated_row_values.len());
        eprintln!("DIAG constants {:?}", pass.constants);
        for unit in &pass.textures {
            let what = match &unit.source {
                Dx9TextureSource::Image(Some(image)) => match &**image {
                    Image::Flat(flat) => {
                        let (mut lo, mut hi) = ([255u8; 2], [0u8; 2]);
                        for px in flat.rgba.chunks(4) {
                            for c in 0..2 {
                                lo[c] = lo[c].min(px[c]);
                                hi[c] = hi[c].max(px[c]);
                            }
                        }
                        format!("flat {}x{} r {}..{} g {}..{}", flat.width, flat.height, lo[0], hi[0], lo[1], hi[1])
                    }
                    Image::Cube { size, .. } => format!("cube {size}"),
                    Image::Volume { .. } => "volume".to_owned(),
                },
                other => format!("{:?}", std::mem::discriminant(other)),
            };
            eprintln!("DIAG unit s{} {what}", unit.slot);
        }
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
        let WaterPass { pass, reflection, cull, .. } = water_pass(&reader, &shader).unwrap_or_else(|why| panic!("{why}"));
        eprintln!("NOTE water {shader}: reflection stages {reflection:?}, {} textures, cull {cull:?}", pass.textures.len());
        assert_eq!(cull, Some(CullKey::NONE), "water_static's cull state is none");
        assert!(!reflection.is_empty(), "the reflection extern is bound at a stage");
        let stages = super::super::shaders::link_translated(pass.vertex_source.as_deref().expect("translated"), pass.fragment.glsl()).unwrap_or_else(|why| panic!("{why}"));
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        use blam_shade::hlsl::emit::Stage;
        for (stage, kind) in [(&stages.vertex, Stage::Vertex), (&stages.fragment, Stage::Pixel)] {
            let StageSource::Glsl { source, .. } = &stage.source else { panic!("not GLSL") };
            blam_shade::hlsl::naga_check::naga_check(source, kind).unwrap_or_else(|why| panic!("{kind:?}: {why}"));
        }
        assert!(water_pass(&reader, "shaders\\none\\such").is_err());
    }

    /// H2-TUNNEL (03b, zone set Initial, `earthcity_3b` cluster 44, camera
    /// (171.52, 317.94, −10.88)): the ocean (`ec_ocean`, height −13) passes
    /// over the road tunnel, whose road lies at about −15. `water_static`'s
    /// oT2 places the mask (`refraction_map` = `ec_ocean_alpha`) over
    /// `center ± extents`: `((x, −y) − (cx, −cy)) / extents · ½ + ½`. The
    /// tunnel's far road (199.9, 315.2) falls past the mask's right edge
    /// (u ≈ 1.02). Stage 2's address state is `clamp`, so it reads the
    /// edge (alpha 0) and the alpha test (`greater` 0) kills the water; the
    /// control, the bitmap's own wrap (the draw before), reads the far left
    /// edge (opaque) and drew the ripples. The bay at the mask's centre
    /// keeps its water under both.
    #[test]
    fn kit_the_ocean_mask_clamps_at_the_tunnel() {
        use blam_sim::bitmaps::bitmap_images::Image;
        use blam_render::render_methods::render_method_submit_dx9::Dx9TextureSource;
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo2) else {
            eprintln!("kit_the_ocean_mask_clamps_at_the_tunnel: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let Ok(bsp) = reader.load("scenarios\\solo\\03a_oldmombasa\\earthcity_3b", "scenario_structure_bsp", *b"sbsp") else {
            eprintln!("kit_the_ocean_mask_clamps_at_the_tunnel: no earthcity_3b");
            return;
        };
        let water = Halo2Water::read(&bsp.root()).expect("earthcity_3b draws water definition 0");
        let shader = water.shader.as_ref().expect("a water shader").path.clone();
        let built = water_pass(&reader, &shader).unwrap_or_else(|why| panic!("{why}"));
        let clamp = [wgpu::AddressMode::ClampToEdge; 3];
        assert!(built.address.contains(&(2, clamp)), "ocean_static_opaque stage 2 is clamped: {:?}", built.address);
        let replaced = built.replaced_textures();
        let mask = replaced.iter().find(|(slot, _)| *slot == 2).expect("stage 2 is bound with its address state");
        assert_eq!(mask.1.sampler.address, clamp);
        // The mask's texels, and the bitmap's own wrap (the control).
        let unit = built.pass.textures.iter().find(|unit| unit.slot == 2).expect("stage 2");
        let Dx9TextureSource::Image(Some(image)) = &unit.source else { panic!("stage 2 has an image") };
        let Image::Flat(flat) = &**image else { panic!("a 2D mask") };
        assert!(flat.repeat_x, "the control: the bitmap alone wraps");
        let rows = water_vertex_rows(&water, 1000.0);
        let (c21, c22) = (rows[0], rows[1]);
        let uv = |x: f32, y: f32| [(x * c21[0] - c22[0]) * c22[2] * 0.5 + 0.5, (y * c21[1] - c22[1]) * c22[3] * 0.5 + 0.5];
        let alpha = |[u, v]: [f32; 2], wrap: bool| {
            let texel = |t: f32, n: usize| {
                let i = (t * n as f32).floor() as i64;
                if wrap { i.rem_euclid(n as i64) as usize } else { i.clamp(0, n as i64 - 1) as usize }
            };
            let (x, y) = (texel(u, flat.width), texel(v, flat.height));
            flat.rgba[(y * flat.width + x) * 4 + 3]
        };
        let tunnel = uv(199.9, 315.2);
        assert!(tunnel[0] > 1.0, "the tunnel's far road lies past the mask's edge: {tunnel:?}");
        assert_eq!(alpha(tunnel, false), 0, "clamped: the edge, no water in the tunnel");
        assert!(alpha(tunnel, true) > 0, "the control (wrapped) drew water in the tunnel");
        let bay = uv(-130.0, 360.0);
        assert!(alpha(bay, false) > 0, "the bay keeps its water");
    }
}
