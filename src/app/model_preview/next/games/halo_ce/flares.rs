//! Halo CE's lens flares in a level (pass 23, `rasterizer_lens_flares_draw`
//! MCC `0x839E40`; 1-ce §9.1, 2-ce §6.3): the visible sky's lights (queued
//! by `render_sky` MCC `0x831FC0` through `lights_queue_lens_flare`) and the
//! structure's baked markers (`rasterizer_lens_flare_submit_for_cluster`
//! MCC `0x839B60`), each a run of camera-facing sprites along the line
//! through the flare and the screen's centre.
//!
//! The rules, read from MCC (`haloce_mcc_tag_test.exe`):
//!
//! - **Sources.** A sky light with a `lens flare` sits at `eye + direction ×
//!   1023.875`, facing the eye, white, at function value 1 (`v6[35] = 255`)
//!   and scale 1. A structure marker sits at its `position`, facing its
//!   direction bytes ÷ 127, white (`0xFFFFFFFF`), value 0, scale 1, its flare
//!   `lens flares[marker.lens flare index]`.
//! - **Submit** (`rasterizer_lens_flare_submit` MCC `0x839890`): dropped by
//!   `only render in first person` in this third-person view, or when `far
//!   fade distance` is set and not beyond the flare's view depth.
//! - **Draw.** Per flare: brightness = occlusion × distance fade
//!   `clamp((d − far) / (near − far))` × the colour's alpha (`d` the view
//!   depth); the three angle scales from the runtime falloff and cutoff
//!   cosines; the corona's turn (`sub_839370`); then per reflection its
//!   brightness `lerp(bounds, value) × scale[brightness scaled by] ×` the
//!   running brightness, which the first reflection replaces with its own;
//!   radius `lerp(bounds, value) × scale`, times the occlusion's `(o + 1)/2`
//!   (`radius scaled by occlusion factor`) and the view depth (`radius NOT
//!   scaled by distance`); rotation `rotation offset` (+ the corona's on the
//!   first, + the screen angle with `align rotation with screen center`);
//!   the first reflection stretched by the flare's horizontal and vertical
//!   scale; colour the source's with a tint factor 1 when the reflection's
//!   tint and bounds are all zero, else its tint (times its animated colour)
//!   with the tint's alpha as the factor.
//! - **Sprite** (`rasterizer_dx9_widgets.c`, `sub_8620E0` type 5 and
//!   `sub_862470`): its centre and radius projected to pixels, the corners
//!   rotated in pixel space then stretched; `fx/widget_sprite.psh`
//!   `main_T0_P0` (`rgb = t⁶ · tint + D0 · t`, `a = D0.a · t.a`), blend
//!   `SRCALPHA, ONE`, colour RGB, no depth test (`ZENABLE = a2 & 1`, 0 for
//!   the draw on a device with occlusion queries).
//! - **Occlusion** (`rasterizer_lens_flares_submit_occlusion_tests` MCC
//!   `0x83A9A0`): a camera-facing square of the flare's `occlusion radius`
//!   at the flare (moved toward the viewer by the radius, along the marker's
//!   forward by √2 × the radius, or not, by `occlusion offset direction`),
//!   depth tested `GE`; the game counts its pixels with a query and filters
//!   the share into a history byte (`sub_83AD70`, not read). Here the share
//!   is measured in the vertex stage: 8 × 8 taps of the square against the
//!   depth buffer through G-FL's shared loop (`effects::flare_occlusion`).
//! - **Expected count** (G-CE3, read in MCC): the test (`sub_834B30` →
//!   `rasterizer_widget_submit_occlusion_test` `0x862CB0`) projects the
//!   square (`sub_863450`; none behind the eye: count 0), clamps its half
//!   extents to at least a pixel, and returns its whole rectangle's area,
//!   `(x₁ − x₀)(y₁ − y₀)` on floored pixel corners, **not clipped to the
//!   window** (the hardware clips the drawn quad, so off-screen pixels never
//!   pass). The history (`sub_83AD70`) takes `(count/2 + 255 · passed) /
//!   count`, raising its byte by a quarter and lowering it by a half of the
//!   gap a frame: its steady state is that share. So CE's rule is Halo 3's
//!   and Halo 2's: passed taps over every tap (`flare_occlusion_visible`),
//!   the off-screen part of a square counting as hidden, a square wholly
//!   off screen drawing nothing. `no occlusion test` takes 1.
//! - **Lights** (G-CE3, `lights_preprocess_scene` MCC `0x7FB590`, HCEX
//!   `0x836F94E8`): every light datum in the rendered clusters (the `light`
//!   attachments of objects, dynamic or not: `light_new` makes one for a
//!   light with a lens flare or `dynamic`) whose definition has a `lens
//!   flare` and whose colour this frame is not black submits one flare at
//!   each instance of its attachment's marker (`object_get_marker_by_name`,
//!   up to 8; no name is the object's origin, a name the model lacks
//!   submits none): colour the light's (`rgb_colors_interpolate_and_scale`
//!   of its bounds by its value and change colour), bytes `(int)(c · 255)`,
//!   alpha `1 − camouflage` (1 at rest); value `(int)(v · 255)` of the
//!   object's output its `primary scale` names (`sub_837F80`); scale the
//!   marker's under the flare's `scale by marker` (`+48` bit 6), else 1.
//!   A light black at rest (an output at 0 over black lower bounds) submits
//!   nothing, as the game: lights off at rest stay off.
//!
//! The sun glow (`sub_850360`, for `sun` flares and occlusion radius 50,
//! drawn after the flares) is `sun_glow`. Not done: first-person flares (no
//! first person in a level view: the held weapon's markers and the
//! first-person depth range `0.967` of the window byte's top bit), lights
//! made by effects (unattached, with a lifetime; the effect simulations do
//! not hand their lights here), and the 128-light cap of
//! `structure_visibility_find_objects` (every light flare in front of the
//! eye is a candidate here; the occlusion taps hide what walls hide).

use std::sync::Arc;

use blam_sim::scenario::scenario_level_assembly_halo1::Halo1LevelAssembly;
use blam_sim::objects::lights_halo1::level_flare::{
    CeFlareTag, CeLightFlare, FlareCamera, FlarePlace, FlareSource, FlareTable, ce_flare_sprites, occlusion_square, read_ce_flare,
};
use super::materials::{image_texture, solid};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::effects::flare_occlusion::flare_taps_wgsl;
#[cfg(test)]
use crate::app::model_preview::next::effects::flare_occlusion::{OcclusionPatch, project};
#[cfg(test)]
use crate::app::model_preview::next::effects::flare_occlusion::flare_taps;
use crate::app::model_preview::next::games::reach::screen_fog::screen_quad_layout;
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CompareKey, CullKey};
use crate::app::model_preview::next::gpu::{PassState, SamplerState, ShaderId};
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::mesh::{MeshDesc, MeshPart};
use crate::app::model_preview::next::scene::{
    DrawContext, DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshEntry, MeshId, PartKind, PassRef,
    PickId, Scene, VertexKind, VisibleSet,
};
use crate::app::model_preview::next::stages::StageDesc;
use crate::app::model_preview::next::stages::desc::{PassFilter, Select, StageKind, StageView, TargetRef, TargetSet};
use blam_sim::math::real_math::dot;
use blam_sim::math::real_math::minus as sub;

/// The lens flare stage's entry.
pub const LENS_FLARE: EntryName = EntryName("ce lens flare");
/// What a flare instance is tagged.
pub const FLARE_TAGS: DrawableTags = DrawableTags::FLARE;
/// The pick kind of flare instances.
pub const FLARE_PICK_KIND: u8 = 11;
/// Taps a side of the occlusion square.
#[cfg(test)]
pub const OCCLUSION_TAPS: u32 = 8;

/// The occlusion share the vertex stage measures, on the CPU (the tests'
/// reference): the square's 8 × 8 taps against `depth_at` (a texel of a
/// `view.size` target), half extents at least a pixel, passed over every
/// tap (`0x862CB0`'s unclipped count, module doc); `None` behind the eye.
#[cfg(test)]
pub fn ce_occlusion_share(tag: &CeFlareTag, source: &FlareSource, view: &View, depth_at: impl Fn([i32; 2]) -> f32) -> Option<f32> {
    let (centre, r) = occlusion_square(tag, source, &FlareCamera::of(view));
    let w = view.clip(centre)[3];
    let (pixel, depth) = project(view, centre)?;
    let [width, height] = view.size.map(|side| side as f32);
    let half = [(r * view.projection[0][0].abs() / w * width * 0.5).max(1.0), (r * view.projection[1][1].abs() / w * height * 0.5).max(1.0)];
    Some(flare_taps(depth_at, view.size, &OcclusionPatch { center: pixel, half, depth }, OCCLUSION_TAPS).visible())
}

/// The flare stages: the sprite's corners from the block, the occlusion
/// share from the depth taps in the vertex stage, `widget_sprite.psh` in the
/// fragment stage.
pub const FLARE_WGSL: &str = r#"
struct Draw {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    params: vec4<f32>,
    // The sprite's centre (view ndc xy), z 1 when drawn, w its alpha before
    // the occlusion share.
    center: vec4<f32>,
    // The corners' ndc offsets: (0,0) and (1,0), then (0,1) and (1,1).
    corners01: vec4<f32>,
    corners23: vec4<f32>,
    color: vec4<f32>,
    // tint factor, 1 = radius by occlusion, 1 = no occlusion test.
    tint: vec4<f32>,
    // The occlusion square's centre (view clip) and its ndc half extents.
    occlusion_square: vec4<f32>,
    square_extent: vec4<f32>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var map: texture_2d<f32>;
@group(1) @binding(1) var map_sampler: sampler;
@group(1) @binding(2) var scene_depth: texture_2d<f32>;

struct VsIn {
    @location(0) corner: vec2<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) tint: f32,
};

// The share of the square's taps the depth does not hide (the square's
// depth at least the scene's: reversed depth, GE), an off-screen tap hidden;
// -1 when the square is behind the eye (the game's count 0).
fn occlusion_share() -> f32 {
    let p = draw.occlusion_square;
    if (p.w <= 0.0) {
        return -1.0;
    }
    var z = p.z / p.w;
    if (draw.params.x > 0.5) {
        z = (z + 1.0) * 0.5;
    }
    // The shared taps (effects::flare_occlusion), 8 x 8, over the square's
    // pixels, its half extents at least a pixel (0x862CB0); passed over
    // every tap, as the game's expected count is the unclipped rectangle
    // (off-screen taps hidden; a square wholly off screen gives 0).
    let size = vec2<f32>(textureDimensions(scene_depth));
    let centre = (p.xy / p.w + vec2<f32>(1.0)) * 0.5 * size;
    let half = max(draw.square_extent.xy * 0.5 * size, vec2<f32>(1.0));
    return flare_occlusion_visible(flare_occlusion_taps(centre, half, z, 8u));
}

@vertex
fn vs_flare(v: VsIn) -> VsOut {
    var out: VsOut;
    var share = occlusion_share();
    let drawn = draw.center.z > 0.5 && share >= 0.0;
    if (draw.tint.z > 0.5) {
        share = 1.0;
    }
    share = max(share, 0.0);
    var grow = 1.0;
    if (draw.tint.y > 0.5) {
        grow = clamp(share * 0.5 + 0.5, 0.0, 1.0);
    }
    let index = u32(v.corner.x + 0.5) + 2u * u32(v.corner.y + 0.5);
    var offset = draw.corners01.xy;
    if (index == 1u) {
        offset = draw.corners01.zw;
    } else if (index == 2u) {
        offset = draw.corners23.xy;
    } else if (index == 3u) {
        offset = draw.corners23.zw;
    }
    let ndc = draw.center.xy + offset * grow;
    var w = 1.0;
    if (!drawn) {
        w = 0.0;
    }
    out.clip = vec4<f32>(ndc.x * w, -ndc.y * w, 0.0, w);
    out.uv = v.corner;
    out.color = vec4<f32>(draw.color.rgb, clamp(draw.center.w * share, 0.0, 1.0));
    out.tint = draw.tint.x;
    return out;
}

// fx/widget_sprite.psh, main_T0_P0.
@fragment
fn fs_flare(i: VsOut) -> @location(0) vec4<f32> {
    let t = textureSample(map, map_sampler, i.uv);
    let square = t * t;
    let sixth = square * square * square;
    let rgb = sixth.rgb * i.tint + i.color.rgb * t.rgb;
    return vec4<f32>(rgb, i.color.a * t.a);
}
"#;

/// [`FLARE_WGSL`] with the shared occlusion taps it calls
/// (`effects::flare_occlusion`).
pub fn flare_wgsl() -> String {
    format!("{FLARE_WGSL}{}", flare_taps_wgsl("scene_depth", false))
}

fn flare_stage_source(entry: &str) -> ShaderStage {
    ShaderStage { label: "ce lens flare", source: StageSource::Wgsl(Arc::from(flare_wgsl())), entry: entry.to_owned() }
}

/// The widget sprite state: `SRCALPHA, ONE` into colour, no cull, no depth
/// test (the depth attached read-only for the taps).
pub fn flare_pass_state() -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    let keep = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: add, alpha: keep })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
        ..PassState::default()
    }
}

/// One flare tag's material: a part per reflection.
pub struct CeFlareMaterial {
    tag: usize,
    table: Arc<FlareTable>,
    pass: PassRef,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

fn put_floats(bytes: &mut Vec<u8>, values: &[f32]) {
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

/// The block after the header for reflection `part` of `source` (112
/// bytes; not drawn when the reflection makes no sprite).
pub fn flare_block(tag: &CeFlareTag, source: &FlareSource, part: usize, view: &View, time: f32) -> Vec<u8> {
    let sprite = ce_flare_sprites(tag, source, view, time).into_iter().find(|sprite| sprite.reflection == part);
    let [w, h] = view.size.map(|side| side.max(1) as f32);
    let to_ndc = |p: [f32; 2]| [p[0] / w * 2.0 - 1.0, 1.0 - p[1] / h * 2.0];
    let offset_ndc = |d: [f32; 2]| [d[0] / w * 2.0, -d[1] / h * 2.0];
    let mut bytes = Vec::with_capacity(112);
    match &sprite {
        Some(sprite) => {
            let [x, y] = to_ndc(sprite.center);
            put_floats(&mut bytes, &[x, y, 1.0, sprite.alpha]);
            let c = sprite.corners.map(offset_ndc);
            put_floats(&mut bytes, &[c[0][0], c[0][1], c[1][0], c[1][1]]);
            put_floats(&mut bytes, &[c[2][0], c[2][1], c[3][0], c[3][1]]);
            let [r, g, b] = sprite.color;
            put_floats(&mut bytes, &[r, g, b, 1.0]);
            put_floats(&mut bytes, &[sprite.tint, if sprite.by_occlusion { 1.0 } else { 0.0 }, if tag.no_occlusion_test { 1.0 } else { 0.0 }, 0.0]);
        }
        None => put_floats(&mut bytes, &[0.0; 20]),
    }
    let camera = FlareCamera::of(view);
    let (centre, r) = occlusion_square(tag, source, &camera);
    let clip = view.clip(centre);
    put_floats(&mut bytes, &clip);
    let (ex, ey) = if clip[3] > 0.0 { (r * view.projection[0][0].abs() / clip[3], r * view.projection[1][1].abs() / clip[3]) } else { (0.0, 0.0) };
    put_floats(&mut bytes, &[ex, ey, 0.0, 0.0]);
    bytes
}

impl CeFlareMaterial {
    fn source(&self, instance: u32, time: f32) -> Option<FlareSource> {
        let index = instance.checked_sub(self.table.first_instance)? as usize;
        self.table.source_at(index, time).filter(|source| source.tag == self.tag)
    }
}

impl MaterialPasses for CeFlareMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == LENS_FLARE).then(|| self.pass.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if entry != LENS_FLARE {
            return Vec::new();
        }
        let tag = &self.table.tags[self.tag];
        let image = tag.reflections.get(draw.part as usize).and_then(|r| r.image).and_then(|i| tag.images.get(i));
        let map = match image {
            Some(image) => {
                // Sampler 0 of type 5 (`sub_8620E0`): address 4, D3D9's
                // BORDER (black), linear. Clamped to the edge here: a flare
                // map's edge texels are black, so the two agree.
                let mut texture = image_texture(image);
                texture.sampler.address = [wgpu::AddressMode::ClampToEdge; 3];
                texture
            }
            None => solid(blam_shade::interface::TextureKind::D2, Some([0, 0, 0, 0])),
        };
        vec![map, MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp())]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != LENS_FLARE {
            return Vec::new();
        }
        let tag = &self.table.tags[self.tag];
        let time = draw.scene.constants.view.time;
        match self.source(draw.instance, time) {
            Some(source) => flare_block(tag, &source, draw.part as usize, draw.view, time),
            None => vec![0u8; 112],
        }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// A level's flares as placed.
#[derive(Default)]
pub struct CeFlares {
    pub table: Option<Arc<FlareTable>>,
    /// The scene instances of the sources (`first..first + sources`).
    pub instances: std::ops::Range<u32>,
    pub notes: Vec<String>,
}

impl CeFlares {
    /// The instances a view draws: the sky lights of the sky the camera's
    /// cluster sees, and every structure marker of the active BSPs and
    /// object light in front of the eye and inside its flare's far fade (the
    /// occlusion taps hide what walls hide; the game submits only the
    /// rendered clusters').
    pub fn visible(&self, view: &View, sky: Option<u16>) -> Vec<u32> {
        let Some(table) = &self.table else { return Vec::new() };
        let camera = FlareCamera::of(view);
        table
            .sources
            .iter()
            .enumerate()
            .filter(|(_, source)| match source.place {
                FlarePlace::Sky { .. } => source.sky.is_some() && source.sky == sky,
                FlarePlace::Marker { position, .. } | FlarePlace::Light { position, .. } => {
                    let depth = dot(sub(position, camera.eye), camera.forward);
                    let far = table.tags[source.tag].far_fade;
                    depth > 0.0 && (far == 0.0 || depth < far)
                }
            })
            .map(|(i, _)| table.first_instance + i as u32)
            .collect()
    }
}

/// The flares of `assembly` and of the objects' `lights` placed into
/// `scene`: one material and one mesh (a quad a reflection) per flare tag,
/// one instance per source.
pub(in crate::app::model_preview) fn ce_place_flares(reader: &TagReader, assembly: &Halo1LevelAssembly, lights: Vec<CeLightFlare>, scene: &mut Scene) -> CeFlares {
    let mut out = CeFlares::default();
    let mut tags: Vec<CeFlareTag> = Vec::new();
    let mut by_path: std::collections::HashMap<String, Option<usize>> = std::collections::HashMap::new();
    let mut tag_of = |path: &str, notes: &mut Vec<String>| -> Option<usize> {
        *by_path.entry(path.to_ascii_lowercase()).or_insert_with(|| match read_ce_flare(reader, path) {
            Ok(tag) if !tag.reflections.is_empty() => {
                tags.push(tag);
                Some(tags.len() - 1)
            }
            Ok(_) => None,
            Err(why) => {
                notes.push(format!("lens flare {path}: {why}"));
                None
            }
        })
    };
    let mut sources = Vec::new();
    for (index, sky) in assembly.skies.iter().enumerate() {
        let Some(sky) = sky else { continue };
        for light in &sky.lights {
            let Some(flare) = light.lens_flare.as_ref() else { continue };
            if !light.lens_flare_marker_name.is_empty() {
                out.notes.push(format!("{}: a light at marker `{}` (the sky model's markers are not read); placed by its direction", sky.tag.path, light.lens_flare_marker_name));
            }
            let Some(tag) = tag_of(&flare.path, &mut out.notes) else { continue };
            sources.push(FlareSource { place: FlarePlace::Sky { direction: light.direction }, tag, color: [1.0; 4], value: 1.0, scale: 1.0, sky: Some(index as u16) });
        }
    }
    for bsp in &assembly.bsps {
        for marker in &bsp.lens_flare_markers {
            let Some(Some(flare)) = bsp.lens_flares.get(usize::from(marker.lens_flare)) else { continue };
            let Some(tag) = tag_of(&flare.path, &mut out.notes) else { continue };
            sources.push(FlareSource { place: FlarePlace::Marker { position: marker.position, forward: marker.direction }, tag, color: [1.0; 4], value: 0.0, scale: 1.0, sky: None });
        }
    }
    // The objects' lights (`lights_preprocess_scene`): colour, value and
    // scale read at the draw's time (`FlareTable::source_at`).
    let mut kept_lights = Vec::new();
    for light in lights {
        let Some(flare) = light.light.definition.lens_flare.as_ref() else { continue };
        let Some(tag) = tag_of(&flare.path, &mut out.notes) else { continue };
        let place = FlarePlace::Light { position: light.light.position, forward: light.light.forward, light: kept_lights.len() as u32 };
        sources.push(FlareSource { place, tag, color: [1.0; 4], value: 0.0, scale: 1.0, sky: None });
        kept_lights.push(light);
    }
    if !kept_lights.is_empty() {
        let lit = kept_lights.iter().filter(|l| l.light.color(0.0) != [0.0; 3]).count();
        out.notes.push(format!("lens flares: {} object light flares ({lit} lit at rest)", kept_lights.len()));
    }
    if sources.is_empty() {
        return out;
    }
    let first = scene.instances.len() as u32;
    let table = Arc::new(FlareTable { tags, sources, first_instance: first, lights: kept_lights });
    let vertex = flare_stage_source("vs_flare");
    let fragment = flare_stage_source("fs_flare");
    let pass = PassRef { vertex: vertex.id(), fragment: Some(fragment.id()), layout: screen_quad_layout().id(), interface: None, state: flare_pass_state() };
    let mut meshes = Vec::with_capacity(table.tags.len());
    for (index, tag) in table.tags.iter().enumerate() {
        let material = MaterialId(scene.materials.len() as u32);
        scene.materials.push(MaterialEntry {
            passes: Arc::new(CeFlareMaterial { tag: index, table: Arc::clone(&table), pass: pass.clone(), vertex: vertex.clone(), fragment: fragment.clone() }),
        });
        // A quad a reflection: corners (0,0) (1,0) (0,1) (1,1), two
        // triangles.
        let mut vertices: Vec<u8> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut parts = Vec::new();
        for k in 0..tag.reflections.len() as u32 {
            for corner in [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]] {
                vertices.extend(corner.iter().flat_map(|v| v.to_le_bytes()));
            }
            let base = 4 * k;
            let start = indices.len() as u32;
            indices.extend([base, base + 1, base + 2, base + 2, base + 1, base + 3]);
            parts.push(MeshPart { index_start: start, index_count: 6, material, kind: PartKind::Transparent, sort: None });
        }
        let mesh = MeshId(scene.meshes.len() as u32);
        scene.meshes.push(MeshEntry {
            desc: MeshDesc { layout: screen_quad_layout(), vertices: Arc::from(vertices), indices: Arc::from(indices), parts, streams: Vec::new(), bounds: Aabb { min: [-1.0; 3], max: [1.0; 3] } },
        });
        meshes.push(mesh);
    }
    for (i, source) in table.sources.iter().enumerate() {
        let mut transform = IDENTITY_TRANSFORM;
        if let FlarePlace::Marker { position, .. } | FlarePlace::Light { position, .. } = source.place {
            transform[9..12].copy_from_slice(&position);
        }
        scene.instances.push(Instance {
            mesh: meshes[source.tag],
            transform,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: FLARE_TAGS,
            pick: PickId::new(FLARE_PICK_KIND, i as u32),
        });
    }
    out.instances = first..scene.instances.len() as u32;
    out.table = Some(table);
    out
}

/// The lens flare stage of `view` (pass 23, last): `instances` drawn, the
/// depth read-only for the occlusion taps.
pub fn ce_flare_stage(view: View, instances: Vec<u32>) -> StageDesc {
    StageDesc {
        name: "lens flares",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: FLARE_TAGS, pass: PassFilter::All },
        entry: LENS_FLARE,
        depth_read_only: true,
        view: Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: instances.into_iter().map(|i| (i, 1.0)).collect(), objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::objects::lights_halo1::level_flare::{CeCoronaRotation, CeFlareReflection, CeOcclusionOffset};
    use blam_sim::render::render_view::{DepthConvention, look_along, reversed_infinite_projection};

    fn view(forward: [f32; 3]) -> View {
        View {
            position: [0.0; 3],
            view: look_along([0.0; 3], forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.2, 640.0 / 480.0, 0.05),
            size: [640, 480],
            forward,
            depth: DepthConvention::Direct,
        }
    }

    fn tag(reflections: Vec<CeFlareReflection>) -> CeFlareTag {
        CeFlareTag {
            path: "test".to_owned(),
            cos_falloff: 1.0,
            cos_cutoff: 0.0,
            occlusion_radius: 0.5,
            occlusion_offset: CeOcclusionOffset::TowardViewer,
            near_fade: 0.0,
            far_fade: 0.0,
            no_occlusion_test: false,
            first_person_only: false,
            sun: false,
            scale_by_marker: false,
            rotation_function: CeCoronaRotation::None,
            rotation_scale: std::f32::consts::TAU,
            corona_scale: [1.0, 1.0],
            reflections,
            images: Vec::new(),
        }
    }

    /// CE's occlusion share is the gen3 games' (passed over every tap, the
    /// expected count the unclipped rectangle, 0x862CB0): open, 1; behind a
    /// nearer wall, 0; a square centred on the screen's right edge, half
    /// its taps off screen, 0.5, where the old on-screen share said 1 (the
    /// control that the two rules differ).
    #[test]
    fn the_occlusion_share_counts_the_whole_square() {
        use crate::app::model_preview::next::effects::flare_occlusion::camera_facing_patch;
        let v = view([1.0, 0.0, 0.0]);
        let t = tag(Vec::new());
        let at = |p: [f32; 3]| FlareSource { place: FlarePlace::Marker { position: p, forward: [-1.0, 0.0, 0.0] }, tag: 0, color: [1.0; 4], value: 0.0, scale: 1.0, sky: None };
        let open = |_: [i32; 2]| 0.0f32;
        let wall = |_: [i32; 2]| 1.0f32;
        assert_eq!(ce_occlusion_share(&t, &at([10.5, 0.0, 0.0]), &v, open), Some(1.0));
        assert_eq!(ce_occlusion_share(&t, &at([10.5, 0.0, 0.0]), &v, wall), Some(0.0), "behind a wall");
        assert_eq!(ce_occlusion_share(&t, &at([-10.0, 0.0, 0.0]), &v, open), None, "behind the eye");
        // The square (moved 0.5 toward the viewer to x = 10) centred on the
        // right edge: the side whose centre lands at 640 pixels.
        let reach = 10.0 * (0.6f32).tan() * 640.0 / 480.0;
        let edge = [reach, -reach]
            .into_iter()
            .map(|y| at([10.5, y, 0.0]))
            .find(|s| camera_facing_patch(&v, occlusion_square(&t, s, &FlareCamera::of(&v)).0, 0.5).is_some_and(|p| (p.center[0] - 640.0).abs() < 0.01))
            .expect("one side's square is centred on the right edge");
        let share = ce_occlusion_share(&t, &edge, &v, open).expect("in front");
        assert!((share - 0.5).abs() < 1e-6, "half the taps off screen count hidden: {share}");
        let patch = camera_facing_patch(&v, occlusion_square(&t, &edge, &FlareCamera::of(&v)).0, 0.5).expect("in front");
        let taps = flare_taps(open, v.size, &patch, OCCLUSION_TAPS);
        assert_eq!(taps.visible_on_screen(), Some(1.0), "the on-screen share disagrees");
    }
}
