//! Halo 3's object frame on the wgpu renderer (B-5): the GL preview's gen3
//! pipeline for an object (`gen3::pipeline::stages`, `Gen3State::draw`) as a
//! [`FrameDesc`], and the object preview's model built into a [`Scene`] of
//! [`Halo3Material`]s, so the GL preview is its pixel oracle.
//!
//! The stages, in `Gen3State::draw`'s order:
//!
//! 1. **albedo** (`albedo_pass`): opaque parts' `albedo` entry into the albedo
//!    and normal targets, cleared to zero, laying depth.
//! 2. **static lighting** (`static_lighting`): opaque parts' lit entry into
//!    the accumulation (the HDR target), cleared to zero, meeting the albedo
//!    pass's depth; the lit passes read the albedo targets.
//! 3. **transparents** (`blended_transparents`): blended parts' lit entry, far
//!    to near.
//! 4. **composite** (`H3Game::draw_composite`, `h3/shaders/composite.frag`):
//!    the accumulation through exposure, the hue and saturation matrix, the
//!    contrast and the tone curve, sRGB-encoded, laid premultiplied over the
//!    background on the LDR target.
//!
//! This is the plain look. [`super::object_features`] (SW-H3, SW-H3b) builds
//! on it: albedo decals, the self shadow and its apply
//! ([`super::self_shadow`]), the object's dynamic lights, particles and
//! bloom ([`halo3_object_scene_with`] builds the materials those need,
//! [`Halo3ObjectScene::bake_lit`] hands them the frame's lights and self
//! shadow), SW-H3c's PRT parts and active camo, and S2-H3's camo sort
//! (the blended parts split against the camo) and shield impact
//! ([`shield_draw`]). Not ported anywhere yet: the frame-end screen
//! shaders, and the sprite features (flares, light volumes, strips,
//! leaves, distortion); Halo 3
//! draws no screen lights (`H3Game` keeps `Gen3Game::screen_lights`' empty
//! default).

use std::collections::HashMap;
use std::sync::Arc;

use crate::app::model_preview::next::effects::cloth::ClothPatch;
use super::materials::{ALBEDO, Halo3CamoSortedPart, Halo3Material, Halo3MaterialExtras, Halo3NodeMaps, Halo3ObjectValues, Halo3PassLight, Halo3PrtPart, Halo3ShieldDraw, LIT, SKINNED_STRIDE, prt_slot, prt_stream, skinned_layout, vertex_color_stream};
use blam_sim::render::render_objects_static_lighting::Halo3ObjectLight;
use blam_sim::objects::object_definitions::Halo3ObjectModel;
use super::self_shadow::Halo3SelfShadow;
use super::shaders::Halo3Shaders;
use crate::app::model_preview::common::camera::{eye_position, unrotate_view_vector};
use blam_sim::render::render_quads::GlobalSortLayer;
use blam_sim::render::render_quads::layered_distance;
use blam_sim::render::render_view::camera_view_frame;
use blam_sim::render::render_view::posed_on;
use blam_sim::models::models::{BatchSortPosition, RenderModelMaterial, RenderModelVertex};
use blam_render::render::render::ModelGpuFrame;
use blam_sim::effects::screen_effect::Gen3ScreenSettings;
use crate::app::model_preview::gen3::frame_values::{HALF_LENS, camera_to_world, plain_frame_values, view_projection};
use crate::app::model_preview::gen3::shield_quantities::{gen3_bound_sphere, gen3_shield_quantities, gen3_shield_showing, object_shield_of};
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::DepthConvention;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::DEPTH_CLEAR;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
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
use blam_render::render::render_objects::RegionMask;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_mesh::SortPoint;
use blam_render::render::render_visibility::VisibleSet;
use crate::app::model_preview::next::games::reach::object_frame::split_by_node_maps;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;
use crate::core::source::TagSource;
use blam_tags::render_method::RenderMethod;

/// The albedo target: `Gen3Targets`' `RGBA16F`.
pub const ALBEDO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The normal target: `RGBA16F` too (the executor keeps each frame target
/// its own texture, whatever their formats).
pub const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The node slots Halo 3's `Nodes` holds when no pass of the object reads
/// them: `float4 Nodes[70][3]`.
const DEFAULT_NODE_SLOTS: usize = 70;

/// What the composite reads of the screen effects: `H3Game::draw_composite`'s
/// uniforms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompositeSettings {
    pub exposure: f32,
    pub contrast: f32,
    /// `hue_saturation`, rows as `Gen3ScreenSettings::color_matrix` gives them
    /// (a colour on the left of it).
    pub hue_saturation: [[f32; 4]; 4],
    pub view_scale: f32,
}

impl CompositeSettings {
    /// As `draw_composite` reads `screen`.
    pub fn from_screen(screen: &Gen3ScreenSettings) -> Self {
        Self {
            exposure: screen.exposure(),
            contrast: screen.gamma(),
            hue_saturation: screen.color_matrix(),
            view_scale: screen.view_scale(HALF_LENS),
        }
    }
}

impl Default for CompositeSettings {
    /// No screen effect (`set_defaults`).
    fn default() -> Self {
        Self::from_screen(&Gen3ScreenSettings::default())
    }
}

/// `final_composite`'s `tone_curve_constants` at a white point of one, as
/// `h3/composite.rs` computes them.
const fn tone_curve() -> [f32; 4] {
    let scale = 1.493_801_6;
    [1.493_801_6 / scale, 1.004_149_4 * scale, 0.0, -0.15 * scale * scale * scale]
}

/// `value` as a WGSL float literal that reads back the same `f32`.
fn literal(value: f32) -> String {
    if value.is_finite() { format!("{value:?}") } else { "0.0".to_owned() }
}

/// The composite's fragment stage for `settings`: `composite.frag` in WGSL,
/// its uniforms written in as constants (a full-screen stage binds only its
/// input targets), reading the accumulation at the texel the GL preview's
/// `texture` call samples at its centre.
pub fn composite_stage(settings: &CompositeSettings) -> ShaderStage {
    composite_stage_bloomed(settings, false)
}

/// [`composite_stage`], adding the bloom (its second input, read filtered
/// at the same place) to the accumulation ahead of the exposure, as
/// `composite.frag` adds `texture(bloom, place)` (SW-H3's frame with bloom).
pub fn composite_stage_bloomed(settings: &CompositeSettings, bloom: bool) -> ShaderStage {
    let m = settings.hue_saturation;
    let column = |c: usize| format!("vec4<f32>({}, {}, {}, {})", literal(m[0][c]), literal(m[1][c]), literal(m[2][c]), literal(m[3][c]));
    let [limit, first, second, third] = tone_curve().map(literal);
    let (bloom_binding, bloom_read) = if bloom {
        (
            r#"@group(0) @binding(1) var bloom: texture_2d<f32>;

// GL's LINEAR filter with CLAMP_TO_EDGE, at a coordinate of the picture's
// own orientation (the bloom is drawn the same way up).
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
"#,
            " + bloom_at(place)",
        )
    } else {
        ("", "")
    };
    let source = format!(
        r#"
@group(0) @binding(0) var accumulation: texture_2d<f32>;
{bloom_binding}
const TONE: vec4<f32> = vec4<f32>({limit}, {first}, {second}, {third});
const HUE: mat4x4<f32> = mat4x4<f32>({c0}, {c1}, {c2}, {c3});

@fragment
fn fs_halo3_composite(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let size = vec2<f32>(textureDimensions(accumulation));
    var place = frag.xy / size;
    // A wider lens frames the same picture smaller, about the middle.
    place = (place - vec2<f32>(0.5)) * {view_scale} + vec2<f32>(0.5);
    var accumulated = vec4<f32>(0.0);
    if (place.x >= 0.0 && place.x <= 1.0 && place.y >= 0.0 && place.y <= 1.0) {{
        let texel = min(vec2<i32>(floor(place * size)), vec2<i32>(size) - vec2<i32>(1));
        accumulated = textureLoad(accumulation, texel, 0);
    }}
    var blend = (accumulated.rgb{bloom_read}) * {exposure};
    blend = (vec4<f32>(blend, 1.0) * HUE).rgb;
    let luminance = dot(blend, vec3<f32>(0.333));
    if (luminance > 0.0) {{
        blend = blend * (pow(luminance, {contrast}) / luminance);
    }}
    let clamped = min(blend, TONE.xxx);
    var toned = ((clamped * TONE.w + TONE.z) * clamped + TONE.y) * clamped;
    // The game's surfaces are sRGB, so this happens as it writes.
    toned = clamp(toned, vec3<f32>(0.0), vec3<f32>(1.0));
    let encoded = mix(12.92 * toned, 1.055 * pow(toned, vec3<f32>(1.0 / 2.4)) - 0.055, step(vec3<f32>(0.0031308), toned));
    return vec4<f32>(encoded, accumulated.a);
}}
"#,
        c0 = column(0),
        c1 = column(1),
        c2 = column(2),
        c3 = column(3),
        view_scale = literal(settings.view_scale),
        exposure = literal(settings.exposure),
        contrast = literal(settings.contrast),
    );
    ShaderStage { label: "halo3 composite", source: StageSource::Wgsl(Arc::from(source)), entry: "fs_halo3_composite".to_owned() }
}

/// The composite's state: `premultiplied_over` (`ONE, ONE_MINUS_SRC_ALPHA`,
/// no depth), every channel written.
pub fn composite_state() -> PassState {
    let over = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: over, alpha: over })); 4],
        depth_write: false,
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    }
}

/// Halo 3's object frame (see the module doc), compositing with the stage
/// `composite` ([`composite_stage`]'s id) over `background` (the theme's
/// panel fill, as the GL preview clears to it).
pub fn halo3_object_frame(composite: ShaderId, background: [f32; 3]) -> FrameDesc {
    let accumulation = TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() };
    let objects = |pass| Select { tags: DrawableTags::OBJECT, pass };
    let [r, g, b] = background.map(f64::from);
    FrameDesc {
        targets: vec![TargetDesc { name: "albedo", format: ALBEDO_FORMAT, size: None }, TargetDesc { name: "normal", format: NORMAL_FORMAT, size: None }],
        stages: vec![
            StageDesc {
                name: "albedo",
                kind: StageKind::Draw,
                targets: TargetSet { color: vec![TargetRef::Frame(0), TargetRef::Frame(1)], depth: Some(TargetRef::Depth), inputs: Vec::new() },
                clear: Some(ClearValues { color: Some([0.0; 4]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
                select: objects(PassFilter::Opaque),
                entry: ALBEDO,
                order: DrawOrder::StateSorted,
                state_override: None,
                stencil_reference: 0,
                depth_read_only: false,
                view: None,
                blend_constant: None,
                scissor: None,
            },
            StageDesc {
                name: "static lighting",
                kind: StageKind::Draw,
                targets: accumulation.clone(),
                clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
                select: objects(PassFilter::Opaque),
                entry: LIT,
                order: DrawOrder::StateSorted,
                state_override: None,
                stencil_reference: 0,
                depth_read_only: false,
                view: None,
                blend_constant: None,
                scissor: None,
            },
            StageDesc {
                name: "transparents",
                kind: StageKind::Draw,
                targets: accumulation,
                clear: None,
                select: objects(PassFilter::Transparent),
                entry: LIT,
                order: DrawOrder::BackToFront,
                state_override: None,
                stencil_reference: 0,
                depth_read_only: false,
                view: None,
                blend_constant: None,
                scissor: None,
            },
            StageDesc {
                name: "composite",
                kind: StageKind::FullScreen(composite),
                targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: vec![TargetRef::Hdr] },
                clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: None, stencil: None }),
                select: Select { tags: DrawableTags::ALL, pass: PassFilter::All },
                entry: EntryName(""),
                order: DrawOrder::StateSorted,
                state_override: Some(composite_state()),
                stencil_reference: 0,
                depth_read_only: false,
                view: None,
                blend_constant: None,
                scissor: None,
            },
        ],
        shaders: Vec::new(),
    }
}

/// `View`: forward, left, up and the eye in its columns, rowed for HLSL
/// (`gen3::pipeline::uniforms::view_matrix`, which is private to its module).
fn view_matrix(frame: &ModelGpuFrame) -> [f32; 16] {
    let (yaw, pitch) = (frame.camera.yaw, frame.camera.pitch);
    let forward = unrotate_view_vector(yaw, pitch, [0.0, 1.0, 0.0]);
    let left = unrotate_view_vector(yaw, pitch, [-1.0, 0.0, 0.0]);
    let up = unrotate_view_vector(yaw, pitch, [0.0, 0.0, 1.0]);
    let eye = eye_position(&frame.camera);
    let mut matrix = [0.0; 16];
    for row in 0..3 {
        matrix[row * 4] = forward[row];
        matrix[row * 4 + 1] = left[row];
        matrix[row * 4 + 2] = up[row];
        matrix[row * 4 + 3] = eye[row];
    }
    matrix[15] = 1.0;
    matrix
}

/// The preview's vertices as [`skinned_layout`] records. A vertex with no
/// weight rides the spare node `spare` (the GL preview's `NODE_WEIGHTS`
/// patch: weights `(1, 0, 0, 0)` on `STILL_NODE_SLOT`); an index the slots
/// cannot hold is refused.
pub(in crate::app::model_preview) fn skinned_vertices(vertices: &[RenderModelVertex], spare: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(vertices.len() * SKINNED_STRIDE as usize);
    for vertex in vertices {
        for value in vertex.position.iter().chain(&vertex.normal).chain(&vertex.texcoord).chain(&vertex.tangent).chain(&vertex.binormal) {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let weights = vertex.node_weights;
        if weights.iter().sum::<f32>() <= 0.0 {
            for value in [spare as f32; 4].into_iter().chain([1.0f32, 0.0, 0.0, 0.0]) {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            continue;
        }
        for (index, weight) in vertex.node_indices.iter().zip(weights) {
            let node = index.max(0.0) as usize;
            if weight > 0.0 && node >= spare {
                return Err(format!("node {node} is past the {spare} nodes Halo 3's `Nodes` holds before its spare"));
            }
            bytes.extend_from_slice(&(node.min(spare) as f32).to_le_bytes());
        }
        for value in weights {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    Ok(bytes)
}

/// `material`'s render method, read from the kit.
fn read_method(reader: &TagReader, material: &RenderModelMaterial) -> Result<RenderMethod, String> {
    let extension = blam_tags::paths::group_tag_to_extension(material.shader_group)
        .ok_or_else(|| format!("no extension for group {:08x}", material.shader_group))?;
    let tag = reader.load(&material.shader_path, extension, material.shader_group.to_be_bytes()).map_err(|error| error.to_string())?;
    RenderMethod::from_tag(&tag).map_err(|error| format!("{error:?}"))
}

/// An object preview's model as a scene of Halo 3 materials.
pub struct Halo3ObjectScene {
    pub scene: Scene,
    /// Each scene material, with the preview material it draws.
    pub materials: Vec<(usize, Arc<Halo3Material>)>,
    /// What was left out, and why.
    pub notes: Vec<String>,
    /// The node slots the mesh's vertices index, the last the spare (what
    /// the self shadow's block holds the pose in).
    pub node_slots: usize,
    /// How many parts draw a PRT pass in place of their lit pass (SW-H3c;
    /// 0 without the frame's PRT). Their material entries come after
    /// [`Self::materials`]' own in the scene.
    pub prt_parts: usize,
    /// The blended parts of an object whose materials draw camo, each its
    /// own material entry after the PRT parts', split each frame against
    /// the camo element as the GL preview's blended sort splits them
    /// ([`Self::bake_lit`]).
    camo_sorted: Vec<CamoSorted>,
    /// The object's cloth in the mesh, stepped each bake (`effects::cloth`).
    pub(in crate::app::model_preview) cloth: Option<ClothPatch>,
}

/// A blended part the camo sort places, and where it sorts from: the
/// batch's own sort point (posed on its node, plus its `farther`), else its
/// vertices' bind-space middle.
struct CamoSorted {
    part: Arc<Halo3CamoSortedPart>,
    sort: Option<BatchSortPosition>,
    middle: [f32; 3],
    layer: GlobalSortLayer,
}

/// Whether the GL preview's blended sort draws a part at `part` ahead of
/// the camo at `camo` (both `layered_distance`s): `far_to_near` sorts
/// greater first, and the camo is pushed after every part, so a tie keeps
/// the part first (`blended_transparents`, `camo_sort_distance`).
pub fn draws_behind_camo(part: f64, camo: f64) -> bool {
    part >= camo
}

/// The camo element's place in the blended sort for `frame`'s camera
/// (`camo_sort_distance`: the object's origin, in the normal layer).
pub(in crate::app::model_preview) fn camo_sort_distance(frame: &ModelGpuFrame) -> f64 {
    let view = camera_view_frame(&frame.camera);
    let along: f32 = (0..3).map(|axis| -view.eye[axis] * view.forward[axis]).sum();
    layered_distance(GlobalSortLayer::Normal, along)
}

/// The bind-space middle of the vertices `range` of `indices` names.
fn part_middle(vertices: &[RenderModelVertex], indices: &[u32], start: u32, count: u32) -> [f32; 3] {
    let start = start as usize;
    let end = (start + count as usize).min(indices.len());
    let mut sum = [0.0f32; 3];
    let mut seen = 0u32;
    for &index in indices.get(start..end).unwrap_or(&[]) {
        if let Some(vertex) = vertices.get(index as usize) {
            for (total, value) in sum.iter_mut().zip(vertex.position) {
                *total += value;
            }
            seen += 1;
        }
    }
    sum.map(|total| total / seen.max(1) as f32)
}

/// The model `frame` shows (its visible batches, the GL preview's resolved
/// materials) as one skinned mesh placed once, tagged `OBJECT`: each
/// material with a gen3 shader becomes a [`Halo3Material`] built for
/// `depth`; a batch whose material has none, or whose material does not
/// build, is left out and noted.
#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
pub(in crate::app::model_preview) fn halo3_object_scene(source: &TagSource, frame: &ModelGpuFrame, shaders: &mut Halo3Shaders, depth: DepthConvention) -> Result<Halo3ObjectScene, String> {
    halo3_object_scene_with(source, frame, shaders, depth, Halo3MaterialExtras::default())
}

/// [`halo3_object_scene`] with the materials built for `extras` (SW-H3's
/// featured frame: decals and the object lights' passes).
pub(in crate::app::model_preview) fn halo3_object_scene_with(
    source: &TagSource,
    frame: &ModelGpuFrame,
    shaders: &mut Halo3Shaders,
    depth: DepthConvention,
    extras: Halo3MaterialExtras,
) -> Result<Halo3ObjectScene, String> {
    let textures = frame.textures.as_ref().ok_or("the preview's materials are not resolved")?;
    let reader = TagReader::new(source);
    let mut notes = Vec::new();
    // `gen3_lit_pass`: the frame's PRT (`frame.prt`, the preview's
    // coefficients), which the materials then read beside the vertex.
    let asked_prt = extras.prt;
    let prt = asked_prt.then(|| frame.preview.gen3.prt.as_ref().filter(|_| frame.prt)).flatten();
    let prt = match prt {
        Some(prt) if prt.vertices.len() != frame.preview.vertices.len() => {
            notes.push(format!("PRT: {} coefficient vertices for {} vertices; the parts draw their lit pass", prt.vertices.len(), frame.preview.vertices.len()));
            None
        }
        other => other,
    };
    let extras = Halo3MaterialExtras { prt: prt.is_some(), ..extras };
    let mut materials: Vec<(usize, Arc<Halo3Material>)> = Vec::new();
    let mut by_preview: HashMap<usize, MaterialId> = HashMap::new();
    for (index, resolved) in textures.iter().enumerate() {
        let (Some(gen3), Some(preview)) = (resolved.gen3.clone(), frame.preview.materials.get(index)) else {
            continue;
        };
        let built = read_method(&reader, preview).and_then(|method| Halo3Material::new_with(shaders, &method, gen3, depth, frame.show_backfaces, extras));
        match built {
            Ok(material) => {
                notes.extend(material.skipped().iter().map(|why| format!("{}: {why}", preview.shader_path)));
                by_preview.insert(index, MaterialId(materials.len() as u32));
                materials.push((index, Arc::new(material)));
            }
            Err(why) => notes.push(format!("{}: {why}", preview.shader_path)),
        }
    }
    let mut parts = Vec::new();
    let mut left_out = 0;
    // A PRT part's own material entry, by (material, slot), after the
    // materials' own (`Halo3PrtPart`).
    let mut prt_entries: Vec<(MaterialId, usize, EntryName)> = Vec::new();
    let mut prt_parts = 0;
    // `blended_transparents` sorts the camo among the blended parts: with
    // camo built, each blended part gets its own entry to be split by.
    let camo_sorting = extras.camo && materials.iter().any(|(_, material)| material.draws_camo());
    let mut camo_parts: Vec<(usize, MaterialId, Option<BatchSortPosition>, [f32; 3])> = Vec::new();
    for &batch in &frame.visible_batches {
        let Some(batch) = frame.preview.batches.get(batch) else { continue };
        let Some(&material) = by_preview.get(&usize::from(batch.material_index)) else {
            left_out += 1;
            continue;
        };
        let built = &materials[material.0 as usize].1;
        let blended = built.blended();
        let vertex = frame.preview.indices.get(batch.index_start as usize).copied().unwrap_or(0);
        let slot = prt.and_then(|prt| prt_slot(prt.kind_at(vertex)));
        let drawn = match slot.and_then(|slot| built.prt_entry(slot).map(|entry| (slot, entry))) {
            Some((slot, entry)) => {
                prt_parts += 1;
                let at = prt_entries.iter().position(|(of, known, _)| *of == material && *known == slot).unwrap_or_else(|| {
                    prt_entries.push((material, slot, entry));
                    prt_entries.len() - 1
                });
                MaterialId((materials.len() + at) as u32)
            }
            None => material,
        };
        if camo_sorting && blended && drawn == material {
            let middle = part_middle(&frame.preview.vertices, &frame.preview.indices, batch.index_start, batch.index_count);
            camo_parts.push((parts.len(), material, batch.sort_position, middle));
        }
        parts.push(MeshPart {
            index_start: batch.index_start,
            index_count: batch.index_count,
            material: drawn,
            kind: if blended { PartKind::Transparent } else { PartKind::Opaque },
            sort: batch.sort_position.map(|place| SortPoint { position: place.point, farther: place.farther, plane: None }),
        });
    }
    if left_out > 0 {
        notes.push(format!("{left_out} visible batches have no Halo 3 material and are left out"));
    }
    // The camo-sorted parts' entries follow the PRT parts'.
    let camo_base = materials.len() + prt_entries.len();
    let mut camo_sorted = Vec::with_capacity(camo_parts.len());
    for (offset, &(part, material, sort, middle)) in camo_parts.iter().enumerate() {
        parts[part].material = MaterialId((camo_base + offset) as u32);
        let built = &materials[material.0 as usize].1;
        camo_sorted.push(CamoSorted { part: Arc::new(Halo3CamoSortedPart::new(Arc::clone(built))), sort, middle, layer: built.gl_sort_layer() });
    }
    if prt.is_some() {
        notes.push(format!("PRT: {prt_parts} parts draw static_prt_* ({} material slots)", prt_entries.len()));
    } else if frame.prt && frame.preview.gen3.prt.is_some() && !asked_prt {
        notes.push("PRT: the parts draw with their plain lit entry (the materials were not built with static_prt_*)".to_owned());
    }
    let slots = materials.iter().find_map(|(_, material)| material.node_slots()).unwrap_or(DEFAULT_NODE_SLOTS);
    let spare = slots.saturating_sub(1);
    let (vertices, indices, parts, origins) = if names_past(&frame.preview.vertices, spare) {
        // The preview names the skeleton's own nodes; the game's `Nodes[70]`
        // holds one mesh's node map at a time (`per mesh node map`, uploaded
        // a mesh at a time), so each part is skinned through its own map
        // (Reach's `split_by_node_maps`). The GL preview grows its palette to
        // the whole skeleton instead (`gen3::shaders::pass`'s `NODE_SLOTS`);
        // the pose each vertex takes is the same either way.
        let split = split_by_node_maps(&frame.preview.vertices, &frame.preview.indices, parts, spare).map_err(|why| format!("Halo 3 node maps: {why}"))?;
        let maps: Halo3NodeMaps = split.maps.into_iter().enumerate().map(|(part, map)| ((0, part as u32), map)).collect();
        let maps = Arc::new(maps);
        for (_, material) in &materials {
            material.set_node_maps(Some(Arc::clone(&maps)));
        }
        notes.push(format!("{} nodes: each part skinned through its own node map", frame.preview.nodes.len()));
        (skinned_vertices(&split.vertices, spare)?, split.indices, split.parts, Some(split.origins))
    } else {
        (skinned_vertices(&frame.preview.vertices, spare)?, frame.preview.indices.clone(), parts, None)
    };
    let bounds = Aabb { min: frame.preview.bounds_min, max: frame.preview.bounds_max };
    let cloth = ClothPatch::new(frame, origins.as_deref(), u64::from(SKINNED_STRIDE), Box::new(move |vertices, _| skinned_vertices(vertices, spare)));
    let streams = prt.map(|prt| vec![prt_stream(Some(prt_bytes(&prt.vertices, origins.as_deref())))]).unwrap_or_default();
    let mesh = MeshDesc {
        layout: skinned_layout(),
        vertices: Arc::from(vertices),
        indices: Arc::from(indices),
        parts,
        streams,
        bounds,
    };
    let own: Vec<MaterialEntry> = materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() }).collect();
    let prt_own = prt_entries.iter().map(|&(material, _, entry)| MaterialEntry {
        passes: Arc::new(Halo3PrtPart { material: Arc::clone(&materials[material.0 as usize].1), entry }),
    });
    let scene = Scene {
        meshes: vec![MeshEntry { desc: mesh }],
        instances: vec![Instance {
            mesh: MeshId(0),
            transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: DrawableTags::OBJECT,
            pick: PickId::object(0),
        }],
        objects: Vec::new(),
        materials: own.into_iter().chain(prt_own).chain(camo_sorted.iter().map(|sorted| MaterialEntry { passes: sorted.part.clone() })).collect(),
        constants: Default::default(),
        bounds,
        moving: Default::default(),
    };
    Ok(Halo3ObjectScene { scene, materials, notes, node_slots: slots, prt_parts, camo_sorted, cloth })
}

/// The PRT coefficients as the stream's bytes: nine little-endian floats a
/// vertex, as `Gen3PrtStream` uploads them; with `origins` (a split mesh's
/// copied vertices, each its source index) in the copies' order.
fn prt_bytes(vertices: &[[f32; blam_sim::geometry::geometry_definitions::COEFFICIENTS]], origins: Option<&[u32]>) -> Arc<[u8]> {
    match origins {
        Some(origins) => origins
            .iter()
            .flat_map(|&origin| vertices.get(origin as usize).copied().unwrap_or([0.0; blam_sim::geometry::geometry_definitions::COEFFICIENTS]))
            .flat_map(f32::to_le_bytes)
            .collect(),
        None => vertices.iter().flatten().flat_map(|value| value.to_le_bytes()).collect(),
    }
}

/// Whether any vertex weights a node at or past `spare`, which the
/// `Nodes` block cannot hold whole.
fn names_past(vertices: &[RenderModelVertex], spare: usize) -> bool {
    vertices.iter().any(|vertex| vertex.node_indices.iter().zip(vertex.node_weights).any(|(index, weight)| weight > 0.0 && index.max(0.0) as usize >= spare))
}

impl Halo3ObjectScene {
    /// Every material's stages into `cache`.
    pub fn register(&self, cache: &mut ShaderCache) {
        for (_, material) in &self.materials {
            material.register(cache);
        }
    }

    /// How many blended parts the camo sort splits (0 unless the materials
    /// were built with camo and one draws it).
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn camo_sorted_parts(&self) -> usize {
        self.camo_sorted.len()
    }

    /// Whether any part draws the shield impact for `frame`: a material
    /// built with it whose object's shield shows ([`shield_draw`]).
    pub(in crate::app::model_preview) fn shield_showing(&self, frame: &ModelGpuFrame) -> bool {
        self.materials.iter().any(|(index, material)| shield_draw(frame, *index, material).is_some())
    }

    /// How many of them draw ahead of the camo as last baked.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn parts_behind_camo(&self) -> usize {
        self.camo_sorted.iter().filter(|sorted| sorted.part.behind()).count()
    }

    /// The one placement, drawn whole: the object view draws its object
    /// whatever its bounds (a posed object can leave its bind-pose box).
    pub fn visible(&self) -> VisibleSet {
        VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() }
    }

    /// Every material's values for `frame` drawn at `size`, as
    /// the GL preview's `draw_pass` resolves them: the camera's matrices, the
    /// pose, the owner's change colours and function values, the engine's
    /// globals (`plain_frame_values`), and `bound_sphere` from the preview's
    /// bounds (the GL preview's fallback for an object with no sphere).
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        self.bake_lit(frame, size, &Arc::from([]));
    }

    /// [`Self::bake`], the materials' `dynamic_light` passes drawing
    /// `lights` (the frame's lit object lights, in stage order), and their
    /// self shadow passes the frame's self shadow
    /// ([`Halo3SelfShadow::of_frame`]: off unless `frame.self_shadow`).
    pub(in crate::app::model_preview) fn bake_lit(&self, frame: &ModelGpuFrame, size: [u32; 2], lights: &Arc<[Halo3PassLight]>) {
        self.bake_shadowed(frame, size, lights, Halo3SelfShadow::of_frame(frame, self.node_slots));
    }

    /// [`Self::bake_lit`] with `self_shadow` in place of the frame's own
    /// (the self shadow gate's bias measurement).
    pub(in crate::app::model_preview) fn bake_shadowed(&self, frame: &ModelGpuFrame, size: [u32; 2], lights: &Arc<[Halo3PassLight]>, self_shadow: Option<Halo3SelfShadow>) {
        // Where the featured frame keeps what the object hides, when it
        // draws camo (`Halo3ObjectFeatures::of`'s rule).
        let shadowed = frame.self_shadow && self.materials.iter().any(|(_, material)| material.casts_self_shadow());
        let camo = frame.active_camo && self.materials.iter().any(|(_, material)| material.draws_camo());
        let behind = camo.then(|| super::object_features::camo_behind_target(shadowed));
        self.sort_against_camo(frame, camo);
        let size = size.map(|side| side as i32);
        let (low, high) = (frame.preview.bounds_min, frame.preview.bounds_max);
        let center: [f32; 3] = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
        let reach: [f32; 3] = std::array::from_fn(|axis| high[axis] - center[axis]);
        let radius = (reach[0] * reach[0] + reach[1] * reach[1] + reach[2] * reach[2]).sqrt();
        let pose = frame.bones.as_deref().cloned().unwrap_or_default();
        for (index, material) in &self.materials {
            let globals = material
                .uniform_names()
                .into_iter()
                .filter_map(|name| object_global(frame, name, size).map(|value| (name.to_owned(), value)))
                .collect();
            let values = Halo3ObjectValues {
                view_projection: view_projection(&frame.camera),
                view: view_matrix(frame),
                camera_to_world: camera_to_world(frame),
                pose: pose.clone(),
                transform: None,
                change_colors: frame.change_colors_of(*index),
                globals,
                bound_sphere: [center[0], center[1], center[2], radius],
                time: frame.time,
                owner: frame.preview.materials.get(*index).map_or(0, |material| material.object),
                functions: frame.function_values_of(*index).cloned(),
                lights: Arc::clone(lights),
                self_shadow,
                behind,
                shield: shield_draw(frame, *index, material),
            };
            material.set_object(values);
        }
    }
}

impl Halo3ObjectScene {
    /// Each camo-sorted part marked ahead of the camo or after it for
    /// `frame`'s camera (`blended_transparents`): its `layered_distance`
    /// from its posed sort point against the camo's at the origin. With no
    /// camo drawn (`camo` false) every part draws among the transparents.
    fn sort_against_camo(&self, frame: &ModelGpuFrame, camo: bool) {
        if !camo {
            for sorted in &self.camo_sorted {
                sorted.part.set_behind(false);
            }
            return;
        }
        let view = camera_view_frame(&frame.camera);
        let along = |point: [f32; 3]| -> f32 { (0..3).map(|axis| (point[axis] - view.eye[axis]) * view.forward[axis]).sum() };
        let camo_at = camo_sort_distance(frame);
        let bones = frame.bones.as_deref().map(Vec::as_slice);
        for sorted in &self.camo_sorted {
            let (point, farther) = match sorted.sort {
                Some(sort) => (posed_on(sort.node, sort.point, [1.0, 0.0, 0.0], bones).0, sort.farther),
                None => (sorted.middle, 0.0),
            };
            sorted.part.set_behind(draws_behind_camo(layered_distance(sorted.layer, along(point) + farther), camo_at));
        }
    }
}

/// The shield impact preview material `index` (built as `material`) draws
/// for `frame`, as `shield_impact` chooses it: by its object's own rule
/// (Halo 3's and ODST's `object_shields`: a unit whose model has a shield
/// impact effect and takes damage, or any overshield; `gen3_shield_showing`),
/// on the settings that win (the object's model's override, else the global
/// ones), with `shield_dynamic_quantities` and the object's posed sphere.
/// `None` where the material draws no shield or its object's shows none.
pub(in crate::app::model_preview) fn shield_draw(frame: &ModelGpuFrame, index: usize, material: &Halo3Material) -> Option<Halo3ShieldDraw> {
    if !material.draws_shield() {
        return None;
    }
    let global = material.shield_settings()?;
    let shields = frame.preview.h3.object_shields.as_slice();
    let owner = frame.preview.materials.get(index).map_or(0, |known| known.object);
    let object = object_shield_of(shields, owner);
    let values = frame.function_values_of(index);
    if !gen3_shield_showing(values, Some(object)) {
        return None;
    }
    Some(Halo3ShieldDraw {
        settings: object.settings.clone().unwrap_or_else(|| Arc::clone(global)),
        quantities: gen3_shield_quantities(frame.time, values, Some(object)),
        bound: gen3_bound_sphere(shields, object.object, frame.bones.as_deref().map(Vec::as_slice)),
    })
}

/// The engine's global `name` for an object view of `frame` at `size`: the
/// GL preview's (`plain_frame_values`), but `k_ps_active_camo_factor` as the
/// game sets it ([`super::materials::ACTIVE_CAMO_FACTOR`]: the GL preview
/// turns its refraction's y over for a screen that runs up; wgpu's runs
/// down, as the game's does).
fn object_global(frame: &ModelGpuFrame, name: &str, size: [i32; 2]) -> Option<blam_sim::render_methods::render_method_types::Gen3Value> {
    if name == "k_ps_active_camo_factor" {
        return Some(blam_sim::render_methods::render_method_types::Gen3Value::Floats(super::materials::ACTIVE_CAMO_FACTOR));
    }
    plain_frame_values(frame, name, size, 0.0)
}

/// A placement's node frame when its meshes are object space: identity.
const IDENTITY_FRAME: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

/// B-7's `ObjectMeshes` for Halo 3: a placed object's render model loaded as
/// the object preview loads it (`load_model_preview`, the GL preview's
/// material resolve), the parts of the regions and permutations its mask
/// draws made one skinned mesh in object space (node frame identity: the
/// placement reaches the vertex stage as every node's frame), drawn with
/// [`Halo3Material`]s shared by every object of one render method, each
/// draw lit by its instance's probe. Call it from
/// `halo3_place_object_meshes(scene, objects, &mut |scene, model, regions|
/// meshes.build(scene, model, regions))`.
pub struct Halo3ObjectMeshes<'a> {
    source: &'a TagSource,
    shaders: &'a mut Halo3Shaders,
    depth: DepthConvention,
    lights: Option<Arc<[Halo3ObjectLight]>>,
    /// Per level object, its draws' own values ([`Self::with_objects`]).
    objects: Option<Arc<[super::materials::Halo3LevelObjectState]>>,
    /// The level view whose atmosphere and exposure the materials take
    /// ([`Self::with_level`]); none in the object view.
    level: Option<Arc<super::level_frame::Halo3LevelState>>,
    names: Option<std::rc::Rc<crate::core::format::TagNameIndex>>,
    /// Each render model loaded, by path (once, whatever masks its
    /// placements draw), or `None` where it did not load.
    models: HashMap<String, Option<std::rc::Rc<LoadedModel>>>,
    /// Each render method built, by path and whether it is built for a
    /// vertex-coloured mesh ([`Halo3MaterialExtras::vertex_color`]): its
    /// scene material and whether it blends, or `None` where it did not
    /// build.
    materials: HashMap<(String, bool), Option<(MaterialId, bool)>>,
    /// What was left out, and why.
    pub notes: Vec<String>,
    /// Where the builds' time went.
    pub stats: Halo3ObjectMeshStats,
    /// One reader and one set of resolve caches for every model of the
    /// level: each bitmap decoded, each GL pass translated and the kit's
    /// names read once (`resolve_model_textures_with`).
    resolve_reader: TagReader,
    resolve_caches: crate::app::model_preview::materials::ResolveCaches,
    /// Each material built, for the tests to read its entries.
    #[cfg(test)]
    built: Vec<(MaterialId, Arc<Halo3Material>)>,
}

/// A render model as the object preview loads it, and its vertices and
/// indices as every mesh of it shares them (one GPU upload: the mesh cache
/// keys by these arrays).
struct LoadedModel {
    preview: Arc<blam_sim::models::models::LoadedRenderModel>,
    vertices: Arc<[u8]>,
    indices: Arc<[u32]>,
    /// The vertex colour stream ([`vertex_color_bytes`]) when a mesh is
    /// flagged `mesh has vertex color`.
    vertex_colors: Option<Arc<[u8]>>,
}

/// The preview's vertex colours as the stream's bytes: three little-endian
/// floats a vertex, black past the colours' end; `None` when no batch is a
/// vertex-coloured mesh's.
fn vertex_color_bytes(preview: &blam_sim::models::models::LoadedRenderModel) -> Option<Arc<[u8]>> {
    if preview.h3.vertex_color_batches.is_empty() {
        return None;
    }
    let colors = &preview.h3.vertex_colors;
    Some((0..preview.vertices.len()).flat_map(|at| colors.get(at).copied().unwrap_or([0.0; 3])).flat_map(f32::to_le_bytes).collect())
}

/// Where [`Halo3ObjectMeshes`]' time went, summed over its builds.
#[derive(Debug, Clone, Default)]
pub struct Halo3ObjectMeshStats {
    /// Calls of [`Halo3ObjectMeshes::build`] (one per distinct model and mask).
    pub builds: u32,
    /// Render models loaded (one per distinct model).
    pub models_loaded: u32,
    /// Reading each model's tag, the object preview's load, packing its vertices.
    pub load: std::time::Duration,
    /// Materials resolved (the GL preview's resolve: maps decoded, its GL
    /// passes translated, values read), each render method once, through
    /// caches shared by the level, so a bitmap or pass two methods share is
    /// made once.
    pub materials_resolved: u32,
    pub resolve: std::time::Duration,
    /// Materials built (passes translated and patched).
    pub materials_built: u32,
    pub materials: std::time::Duration,
    /// Selecting each mask's parts and making its mesh.
    pub meshes: std::time::Duration,
}

impl std::fmt::Display for Halo3ObjectMeshStats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} builds; {} models loaded in {:.2?}; {} materials resolved in {:.2?}; {} built in {:.2?}; meshes {:.2?}",
            self.builds, self.models_loaded, self.load, self.materials_resolved, self.resolve, self.materials_built, self.materials, self.meshes
        )
    }
}

impl<'a> Halo3ObjectMeshes<'a> {
    /// A builder reading `source` (a loose kit), translating through
    /// `shaders` for `depth` (a level view: `Direct`), its materials lit by
    /// `lights` (B-7's `Halo3LevelObjects::lights`, by probe index).
    pub fn new(source: &'a TagSource, shaders: &'a mut Halo3Shaders, depth: DepthConvention, lights: Option<Arc<[Halo3ObjectLight]>>) -> Self {
        Self {
            source,
            shaders,
            depth,
            lights,
            objects: None,
            level: None,
            names: None,
            models: HashMap::new(),
            materials: HashMap::new(),
            notes: Vec::new(),
            stats: Halo3ObjectMeshStats::default(),
            resolve_reader: TagReader::with_game_shaders(source, true),
            resolve_caches: crate::app::model_preview::materials::resolve_caches(source),
            #[cfg(test)]
            built: Vec::new(),
        }
    }

    /// Every material built reads each level object's change colours,
    /// sphere and function values from `objects` (by object index).
    pub fn with_objects(mut self, objects: Arc<[super::materials::Halo3LevelObjectState]>) -> Self {
        self.objects = Some(objects);
        self
    }

    /// Every material built takes the level view's atmosphere (as its
    /// method fogs) and exposure (`Halo3Material::set_level`).
    pub fn with_level(mut self, state: Arc<super::level_frame::Halo3LevelState>) -> Self {
        self.level = Some(state);
        self
    }

    /// `model` under `regions` into `scene`: its mesh and any material not
    /// yet built; the mesh with its node frame (none when nothing draws).
    #[cfg(test)]
    pub fn build(&mut self, scene: &mut Scene, model: &Halo3ObjectModel, regions: &RegionMask) -> Vec<(MeshId, [f32; 12])> {
        self.build_posed(scene, model, regions, None)
    }

    /// [`Self::build`] with the vertices posed by `pose` (skinning rows,
    /// object space; `objects::pose_preview_vertices`) in meshes of their own.
    pub fn build_posed(&mut self, scene: &mut Scene, model: &Halo3ObjectModel, regions: &RegionMask, pose: Option<&[[f32; 4]]>) -> Vec<(MeshId, [f32; 12])> {
        match self.try_build(scene, model, regions, pose) {
            Ok(meshes) => meshes,
            Err(why) => {
                self.notes.push(format!("{}: {why}", model.render_model));
                Vec::new()
            }
        }
    }

    /// `path` as the object preview loads it, once: later asks (another
    /// mask, another placement) take the same load.
    fn model(&mut self, path: &str) -> Result<std::rc::Rc<LoadedModel>, String> {
        if let Some(known) = self.models.get(path) {
            return known.clone().ok_or_else(|| "did not load (noted at its first build)".to_owned());
        }
        let started = std::time::Instant::now();
        let loaded = self.load_model(path);
        self.stats.load += started.elapsed();
        self.models.insert(path.to_owned(), loaded.as_ref().ok().cloned());
        loaded
    }

    fn load_model(&mut self, path: &str) -> Result<std::rc::Rc<LoadedModel>, String> {
        use crate::core::format::TagNameIndexExt as _;
        // A placed object's cloth, as a model of its own (`effects::cloth`).
        if let Some((group, object)) = crate::app::model_preview::next::effects::cloth::cloth_object_of(path) {
            let preview = crate::app::model_preview::next::effects::cloth::load_cloth_preview(self.source, crate::core::game::GameId::Halo3, group, object)?;
            return Ok(std::rc::Rc::new(LoadedModel {
                vertices: Arc::from(skinned_vertices(&preview.vertices, DEFAULT_NODE_SLOTS - 1)?),
                indices: Arc::from(preview.indices.as_slice()),
                vertex_colors: None,
                preview: Arc::new(preview),
            }));
        }
        let root = self.source.loose_root().ok_or("only a loose kit's objects are read")?;
        if self.names.is_none() {
            let definitions = self.source.definitions_root().ok_or("the source names no definitions")?;
            let names = crate::core::format::TagNameIndex::load_game(definitions, crate::core::game::GameId::Halo3).map_err(|error| error.to_string())?;
            self.names = Some(std::rc::Rc::new(names));
        }
        let names = self.names.clone().expect("loaded above");
        let tag = crate::app::export::load_referenced_tag_from_source(self.source, path, "render_model", *b"mode").map_err(|error| error.to_string())?;
        let key = format!("{path}.render_model");
        let entry = crate::core::source::TagEntry {
            display_path: key.clone(),
            group_tag: u32::from_be_bytes(*b"mode"),
            group_name: Some(crate::core::source::intern_group_name("render_model")),
            location: crate::core::source::TagEntryLocation::LooseFile(root.join(key.replace('\\', "/"))),
            key,
        };
        let settings = crate::app::model_preview::load::PreviewLoadSettings { game_shaders: true, ..Default::default() };
        let data = crate::app::model_preview::load::load_model_preview(&tag, &entry, &names, Some(self.source), &settings)?;
        // Halo 3's `Nodes[70]`: the last slot is the spare.
        let vertices = skinned_vertices(&data.model.vertices, DEFAULT_NODE_SLOTS - 1)?;
        self.stats.models_loaded += 1;
        Ok(std::rc::Rc::new(LoadedModel {
            vertices: Arc::from(vertices),
            indices: Arc::from(data.model.indices.as_slice()),
            vertex_colors: vertex_color_bytes(&data.model),
            preview: data.object.model,
        }))
    }

    /// The scene materials of `wanted` (preview material indices of `preview`)
    /// not built yet: each render method resolved and built once, whatever
    /// model or mask first asks for it.
    fn build_materials(&mut self, scene: &mut Scene, preview: &blam_sim::models::models::LoadedRenderModel, wanted: &[(usize, bool)]) {
        let mut fresh: Vec<(usize, bool)> = Vec::new();
        for &(index, colored) in wanted {
            let Some(material) = preview.materials.get(index) else { continue };
            let path = &material.shader_path;
            if !self.materials.contains_key(&(path.clone(), colored)) && !fresh.iter().any(|&(known, known_colored)| known_colored == colored && preview.materials[known].shader_path == *path) {
                fresh.push((index, colored));
            }
        }
        if fresh.is_empty() {
            return;
        }
        let subset: Vec<_> = fresh.iter().map(|&(index, _)| preview.materials[index].clone()).collect();
        let started = std::time::Instant::now();
        let textures = crate::app::model_preview::materials::resolve_model_textures_with(&self.resolve_reader, &mut self.resolve_caches, &subset);
        self.stats.resolve += started.elapsed();
        self.stats.materials_resolved += subset.len() as u32;
        let started = std::time::Instant::now();
        let reader = TagReader::new(self.source);
        for ((material, resolved), &(_, colored)) in subset.iter().zip(&textures).zip(&fresh) {
            let (shaders, depth) = (&mut *self.shaders, self.depth);
            // A decal part draws: its pre-lighting pass in the level's
            // object albedo decals (`level_frame::OBJECT_ALBEDO_DECALS_STAGE`),
            // a post-lighting one as its lit pass.
            let extras = Halo3MaterialExtras { vertex_color: colored, decals: true, ..Halo3MaterialExtras::default() };
            let made = resolved
                .gen3
                .clone()
                .ok_or_else(|| "no Halo 3 shader".to_owned())
                .and_then(|gen3| read_method(&reader, material).and_then(|method| Halo3Material::new_with(shaders, &method, gen3, depth, false, extras)));
            let built = match made {
                Ok(made) => {
                    if let Some(lights) = &self.lights {
                        made.set_lights(Arc::clone(lights));
                    }
                    if let Some(objects) = &self.objects {
                        made.set_objects(Arc::clone(objects));
                    }
                    if let Some(level) = &self.level {
                        made.set_level(Arc::clone(level));
                    }
                    let blended = made.blended();
                    let made = Arc::new(made);
                    #[cfg(test)]
                    self.built.push((MaterialId(scene.materials.len() as u32), Arc::clone(&made)));
                    scene.materials.push(MaterialEntry { passes: made });
                    self.stats.materials_built += 1;
                    Some((MaterialId(scene.materials.len() as u32 - 1), blended))
                }
                Err(why) => {
                    self.notes.push(format!("{}: {why}", material.shader_path));
                    None
                }
            };
            self.materials.insert((material.shader_path.clone(), colored), built);
        }
        self.stats.materials += started.elapsed();
    }

    fn try_build(&mut self, scene: &mut Scene, model: &Halo3ObjectModel, regions: &RegionMask, pose: Option<&[[f32; 4]]>) -> Result<Vec<(MeshId, [f32; 12])>, String> {
        self.stats.builds += 1;
        let loaded = self.model(&model.render_model)?;
        let preview = &*loaded.preview;
        let (vertices, bounds) = match pose {
            Some(rows) => {
                let posed = super::objects::pose_preview_vertices(&preview.vertices, rows);
                let (min, max) = super::objects::preview_vertex_bounds(&posed, (preview.bounds_min, preview.bounds_max));
                (Arc::from(skinned_vertices(&posed, DEFAULT_NODE_SLOTS - 1)?), Aabb { min, max })
            }
            None => (Arc::clone(&loaded.vertices), Aabb { min: preview.bounds_min, max: preview.bounds_max }),
        };
        // The batches the mask draws: a region at its chosen permutation (the
        // first where the mask says nothing of it), none where it says none.
        let drawn = |region: &str, permutation: &str| {
            let Some(at) = model.regions.iter().position(|(name, _)| name.eq_ignore_ascii_case(region)) else {
                return false;
            };
            let chosen = match regions.permutations.get(at) {
                Some(Some(index)) => usize::from(*index),
                Some(None) => return false,
                None => 0,
            };
            model.regions[at].1.get(chosen).is_some_and(|name| name.eq_ignore_ascii_case(permutation))
        };
        // Each drawn batch, and whether its mesh is vertex coloured (its
        // parts draw `static_per_vertex_color` from the colour stream).
        let batches: Vec<_> = preview
            .batches
            .iter()
            .enumerate()
            .filter(|(_, batch)| matches!(batch.layer, blam_sim::models::models::RenderModelLayer::Render) && drawn(&batch.region_name, &batch.permutation_name))
            .map(|(at, batch)| (batch, loaded.vertex_colors.is_some() && preview.h3.vertex_color_batches.contains(&at)))
            .collect();
        let wanted: Vec<(usize, bool)> = batches.iter().map(|(batch, colored)| (usize::from(batch.material_index), *colored)).collect();
        self.build_materials(scene, preview, &wanted);
        let started = std::time::Instant::now();
        // The plain parts, and the vertex-coloured parts in a mesh of their
        // own with the colour stream bound (a pass draws only a mesh of its
        // layout).
        let (mut parts, mut colored_parts) = (Vec::new(), Vec::new());
        for (batch, colored) in batches {
            let Some(material) = preview.materials.get(usize::from(batch.material_index)) else { continue };
            let Some(Some((id, blended))) = self.materials.get(&(material.shader_path.clone(), colored)).copied() else { continue };
            let part = MeshPart {
                index_start: batch.index_start,
                index_count: batch.index_count,
                material: id,
                kind: if blended { PartKind::Transparent } else { PartKind::Opaque },
                sort: batch.sort_position.map(|place| SortPoint { position: place.point, farther: place.farther, plane: None }),
            };
            if colored { colored_parts.push(part) } else { parts.push(part) }
        }
        let mut meshes = Vec::new();
        for (parts, streams) in [(parts, Vec::new()), (colored_parts, loaded.vertex_colors.iter().map(|bytes| vertex_color_stream(Some(Arc::clone(bytes)))).collect())] {
            if parts.is_empty() {
                continue;
            }
            scene.meshes.push(MeshEntry {
                desc: MeshDesc {
                    layout: skinned_layout(),
                    vertices: Arc::clone(&vertices),
                    indices: Arc::clone(&loaded.indices),
                    parts,
                    streams,
                    bounds,
                },
            });
            meshes.push((MeshId(scene.meshes.len() as u32 - 1), IDENTITY_FRAME));
        }
        self.stats.meshes += started.elapsed();
        Ok(meshes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frame is the GL pipeline's order, its albedo stage writes both
    /// targets (`RGBA16F`, as the GL preview's), and
    /// the composite reads the accumulation onto the LDR target cleared to
    /// the background.
    #[test]
    fn the_object_frame_follows_the_gl_pipeline() {
        let frame = halo3_object_frame(ShaderId(7), [0.1, 0.2, 0.3]);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["albedo", "static lighting", "transparents", "composite"]);
        assert_eq!((frame.targets[0].format, frame.targets[1].format), (ALBEDO_FORMAT, NORMAL_FORMAT));
        assert_eq!(NORMAL_FORMAT, wgpu::TextureFormat::Rgba16Float, "the GL preview's RGBA16F");
        assert_eq!(frame.stages[0].entry, ALBEDO);
        assert_eq!(frame.stages[1].entry, LIT);
        assert_eq!(frame.stages[2].order, DrawOrder::BackToFront);
        let composite = &frame.stages[3];
        assert!(matches!(composite.kind, StageKind::FullScreen(ShaderId(7))));
        assert_eq!(composite.targets.inputs, [TargetRef::Hdr]);
        assert_eq!(composite.clear.and_then(|clear| clear.color), Some([0.1f32 as f64, 0.2f32 as f64, 0.3f32 as f64, 1.0]));
    }

    /// The camo sort as `blended_transparents` runs it: `far_to_near` over
    /// `layered_distance`s, the camo pushed last at the origin in the
    /// normal layer. A normal part farther than the origin draws ahead of
    /// the camo, a nearer one after; a tie keeps the part first; a pre-pass
    /// part is ahead however near, a post-pass one after however far. The
    /// control: plain distance (no layers) would put the near pre-pass part
    /// after the camo.
    #[test]
    fn the_camo_splits_the_blended_sort_as_gl_does() {
        let camo = layered_distance(GlobalSortLayer::Normal, 5.0);
        let part = |layer, distance| draws_behind_camo(layered_distance(layer, distance), camo);
        assert!(part(GlobalSortLayer::Normal, 7.0));
        assert!(!part(GlobalSortLayer::Normal, 3.0));
        assert!(part(GlobalSortLayer::Normal, 5.0), "a tie keeps the part ahead");
        assert!(part(GlobalSortLayer::PrePass, 0.5));
        assert!(!part(GlobalSortLayer::PostPass, 500.0));
        assert!(!draws_behind_camo(0.5, 5.0), "the control: distance alone");
        // The same answer as sorting the elements the GL way.
        let mut elements: Vec<(f64, &str)> = vec![(layered_distance(GlobalSortLayer::Normal, 7.0), "far"), (layered_distance(GlobalSortLayer::Normal, 3.0), "near"), (camo, "camo")];
        elements.sort_by(|(a, _), (b, _)| b.total_cmp(a));
        assert_eq!(elements.iter().map(|(_, name)| *name).collect::<Vec<_>>(), ["far", "camo", "near"]);
    }

    /// The default composite is the identity colour matrix at unit exposure
    /// and contrast, and its tone curve takes white to white as
    /// `h3/composite.rs` pins; another exposure is another stage.
    #[test]
    fn the_composite_carries_its_settings() {
        let settings = CompositeSettings::default();
        assert_eq!((settings.exposure, settings.contrast, settings.view_scale), (1.0, 1.0, 1.0));
        assert_eq!(settings.hue_saturation[0], [1.0, 0.0, 0.0, 0.0]);
        let [limit, first, second, third] = tone_curve();
        let toned = |value: f32| {
            let value = value.min(limit);
            ((value * third + second) * value + first) * value
        };
        assert!((toned(1.0) - 1.0).abs() < 1e-4);
        let stage = composite_stage(&settings);
        let brighter = composite_stage(&CompositeSettings { exposure: 2.0, ..settings });
        assert_ne!(stage.id(), brighter.id());
        let StageSource::Wgsl(text) = &stage.source else { panic!("a WGSL stage") };
        assert!(text.contains("fn fs_halo3_composite") && !text.contains("inf") && !text.contains("NaN"));
        assert_eq!(literal(0.1), "0.1");
    }

    /// B-7's builder on the kit: the Chief's render model under an empty
    /// mask (each region at its first permutation) makes one mesh with
    /// parts and materials; built again it adds a mesh but no material (one
    /// material per render method); a mask that draws no region adds nothing.
    #[test]
    fn object_meshes_build_once_per_render_method() {
        use crate::app::model_preview::harness::kit::kit_source;
        let Some(source) = kit_source(crate::core::game::GameId::Halo3) else {
            eprintln!("object_meshes_build_once_per_render_method: kit skipped");
            return;
        };
        let mut shaders = Halo3Shaders::new(&source);
        let mut meshes = Halo3ObjectMeshes::new(&source, &mut shaders, DepthConvention::Direct, None);
        let model = Halo3ObjectModel {
            render_model: "objects\\characters\\masterchief\\masterchief".to_owned(),
            lod_render_model: None,
            regions: Vec::new(),
            markers: Vec::new(),
            missing_marker_gives_none: false,
            nodes: Vec::new(),
        };
        let mut scene = Scene::default();
        // No region list: no region is known, so nothing draws.
        assert!(meshes.build(&mut scene, &model, &RegionMask::default()).is_empty());
        // The regions as the preview names them, each at its first permutation.
        let preview_regions = {
            let tag = crate::app::export::load_referenced_tag_from_source(&source, &model.render_model, "render_model", *b"mode").expect("the Chief reads");
            let regions = blam_sim::tag_files::tag_fields::elements(tag.root(), "regions");
            regions
                .into_iter()
                .map(|region| {
                    let name = region.read_string_id("name").unwrap_or_default();
                    let permutations = blam_sim::tag_files::tag_fields::elements(region, "permutations")
                        .into_iter()
                        .map(|permutation| permutation.read_string_id("name").unwrap_or_default())
                        .collect();
                    (name, permutations)
                })
                .collect::<Vec<(String, Vec<String>)>>()
        };
        let model = Halo3ObjectModel { regions: preview_regions, ..model };
        let first = meshes.build(&mut scene, &model, &RegionMask::default());
        for note in &meshes.notes {
            eprintln!("NOTE {note}");
        }
        assert_eq!(first.len(), 1, "one mesh");
        assert_eq!(first[0].1, IDENTITY_FRAME);
        let parts = scene.meshes[0].desc.parts.len();
        let materials = scene.materials.len();
        eprintln!("NOTE masterchief: {parts} parts, {materials} materials");
        assert!(parts > 0 && materials > 0);
        let again = meshes.build(&mut scene, &model, &RegionMask::default());
        assert_eq!((again.len(), scene.meshes.len(), scene.materials.len()), (1, 2, materials), "materials are shared");
        // A second placement (another mask) of the same model: loaded once,
        // its arrays shared (one GPU upload), no material resolved again.
        let resolved = meshes.stats.materials_resolved;
        let first_region_only = RegionMask { permutations: (0..model.regions.len()).map(|at| (at == 0).then_some(0)).collect() };
        let other = meshes.build(&mut scene, &model, &first_region_only);
        eprintln!("NOTE {}", meshes.stats);
        assert_eq!(meshes.stats.models_loaded, 1, "two placements of one model load it once");
        assert_eq!(meshes.stats.materials_resolved, resolved, "no render method resolved twice");
        if let Some((mesh, _)) = other.first() {
            let (a, b) = (&scene.meshes[first[0].0.0 as usize].desc, &scene.meshes[mesh.0 as usize].desc);
            assert!(Arc::ptr_eq(&a.vertices, &b.vertices) && Arc::ptr_eq(&a.indices, &b.indices), "one vertex array for every mesh of a model");
            assert!(b.parts.len() <= a.parts.len());
        }
        let none = RegionMask { permutations: vec![None; model.regions.len()] };
        assert!(meshes.build(&mut scene, &model, &none).is_empty(), "a mask drawing no region draws nothing");
        assert_eq!(meshes.stats.models_loaded, 1);
    }

    /// zanzibar's container (`crate_tech_semi_short_closed`): its TRAXUS logo
    /// is a part drawn with `panel_logo_decal`, a pre-lighting decal. A
    /// level object's materials build decals, so the logo answers the decal
    /// pass the level's object albedo decals stage draws
    /// (`c_object_renderer::render_albedo_decals`); before, the method was
    /// refused and the logo never drew. Control: the body's `panel_crate`
    /// draws its albedo pass and no decal pass.
    #[test]
    fn a_level_object_draws_its_decal_parts() {
        use super::super::materials::{ALBEDO, DECAL};
        use crate::app::model_preview::harness::kit::kit_source;
        let Some(source) = kit_source(crate::core::game::GameId::Halo3) else {
            eprintln!("a_level_object_draws_its_decal_parts: kit skipped");
            return;
        };
        let render_model = "objects\\gear\\human\\industrial\\crate_tech_semi_short_closed\\crate_tech_semi_short_closed".to_owned();
        let regions = vec![("default".to_owned(), vec!["default".to_owned()])];
        let model = Halo3ObjectModel { render_model, lod_render_model: None, regions, markers: Vec::new(), missing_marker_gives_none: false, nodes: Vec::new() };
        let mut shaders = Halo3Shaders::new(&source);
        let mut meshes = Halo3ObjectMeshes::new(&source, &mut shaders, DepthConvention::Direct, None);
        let mut scene = Scene::default();
        assert_eq!(meshes.build(&mut scene, &model, &RegionMask::default()).len(), 1, "{:?}", meshes.notes);
        assert!(!meshes.notes.iter().any(|note| note.contains("panel_logo_decal")), "the logo is refused: {:?}", meshes.notes);
        let method = |name: &str| {
            let at = meshes.materials.iter().find(|((path, _), _)| path.rsplit('\\').next().and_then(|last| last.split('.').next()) == Some(name)).and_then(|(_, made)| *made).map(|(id, _)| id);
            let at = at.unwrap_or_else(|| panic!("{name} built: {:?}", meshes.notes));
            meshes.built.iter().find(|(id, _)| *id == at).map(|(_, m)| Arc::clone(m)).expect("kept")
        };
        let logo = method("panel_logo_decal");
        assert!(logo.decal(), "the logo draws as a pre-lighting decal");
        let body = method("panel_crate");
        assert!(!body.decal() && body.entries().iter().any(|(entry, _)| *entry == ALBEDO), "control: the body is opaque");
        assert!(!body.entries().iter().any(|(entry, _)| *entry == DECAL));
    }

    /// salvation's sky (`levels\multi\salvation\sky\sky`): its mesh 1,
    /// `tower_shadow` (alpha blend, a pure blue albedo with the shadow in its
    /// alpha), is flagged `mesh has vertex color` and bakes every vertex
    /// black. The game draws it with `static_per_vertex_color` (`vert_color
    /// · albedo`: black, so the blend only darkens the sand), so its parts
    /// build in a mesh of their own with the colour stream bound and their
    /// material's lit pass is that entry, on the colour stream's layout.
    /// Control: a plain mesh's material (the tower, `salvation_tower`, mesh
    /// 3) keeps its probe-lit `static_sh` on the plain layout, which lit
    /// the shadow's blue albedo by the bright sky probe.
    #[test]
    fn a_vertex_coloured_sky_mesh_draws_static_per_vertex_color() {
        use super::super::materials::{VERTEX_COLOR_ENTRY_SOURCE, vertex_color_layout_id};
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_render::render::render_mesh::StreamKind;
        use blam_render::render_methods::render_method_submit::VertexKind;
        let Some(source) = kit_source(crate::core::game::GameId::Halo3) else {
            eprintln!("a_vertex_coloured_sky_mesh_draws_static_per_vertex_color: kit skipped");
            return;
        };
        let render_model = "levels\\multi\\salvation\\sky\\sky".to_owned();
        let tag = crate::app::export::load_referenced_tag_from_source(&source, &render_model, "render_model", *b"mode").expect("the sky reads");
        let regions: Vec<(String, Vec<String>)> = blam_sim::tag_files::tag_fields::elements(tag.root(), "regions")
            .into_iter()
            .map(|region| {
                let permutations = blam_sim::tag_files::tag_fields::elements(region, "permutations").into_iter().map(|p| p.read_string_id("name").unwrap_or_default()).collect();
                (region.read_string_id("name").unwrap_or_default(), permutations)
            })
            .collect();
        let model = Halo3ObjectModel { render_model, lod_render_model: None, regions, markers: Vec::new(), missing_marker_gives_none: false, nodes: Vec::new() };
        let mut shaders = Halo3Shaders::new(&source);
        let mut meshes = Halo3ObjectMeshes::new(&source, &mut shaders, DepthConvention::Direct, None);
        let mut scene = Scene::default();
        let built = meshes.build(&mut scene, &model, &RegionMask::default());
        for note in &meshes.notes {
            eprintln!("NOTE {note}");
        }
        assert_eq!(built.len(), 2, "a plain mesh and a vertex-coloured one");
        let built_of = |material: MaterialId| meshes.built.iter().find(|(id, _)| *id == material).map(|(_, m)| Arc::clone(m));
        let source_of = |material: MaterialId, entry: EntryName| -> Option<String> {
            built_of(material)?.entries().iter().find(|(known, _)| *known == entry).map(|(_, name)| name.clone())
        };
        let plain = &scene.meshes[built[0].0.0 as usize].desc;
        let colored = &scene.meshes[built[1].0.0 as usize].desc;
        assert!(plain.streams.is_empty(), "control: the plain mesh binds no stream");
        assert_eq!(colored.streams.len(), 1);
        assert_eq!(colored.streams[0].kind, Some(StreamKind::VertexColor));
        let colors = colored.streams[0].bytes.as_ref().expect("bound");
        assert_eq!(colors.len(), colored.vertices.len() / SKINNED_STRIDE as usize * 12, "a colour a vertex");
        let loaded = meshes.models.get(&model.render_model).cloned().flatten().expect("loaded");
        let preview = &loaded.preview;
        // The tower shadow's parts: every vertex they name is black.
        let shadow = preview.materials.iter().position(|m| m.shader_path.ends_with("tower_shadow")).expect("the tower shadow's material");
        let shadow_batches: Vec<_> = preview.h3.vertex_color_batches.iter().filter(|&&at| usize::from(preview.batches[at].material_index) == shadow).collect();
        assert!(!shadow_batches.is_empty(), "the tower shadow is a vertex-coloured mesh's");
        for &&at in &shadow_batches {
            let batch = &preview.batches[at];
            for &vertex in &preview.indices[batch.index_start as usize..(batch.index_start + batch.index_count) as usize] {
                assert_eq!(preview.h3.vertex_colors[vertex as usize], [0.0; 3], "the shadow bakes black");
            }
        }
        let shadow_part = colored.parts.iter().find(|part| built_of(part.material).is_some_and(|m| m.blended())).expect("a blended vertex-coloured part");
        assert_eq!(source_of(shadow_part.material, LIT).as_deref(), Some(VERTEX_COLOR_ENTRY_SOURCE));
        let lit_layout = |material: MaterialId| scene.materials[material.0 as usize].passes.pass(LIT, VertexKind::Skinned).map(|pass| pass.layout);
        assert_eq!(lit_layout(shadow_part.material), Some(vertex_color_layout_id()));
        // Control: the plain mesh's parts keep the probe-lit entry.
        let plain_part = plain.parts.first().expect("plain parts");
        assert_eq!(source_of(plain_part.material, LIT).as_deref(), Some("static_sh"));
        assert_eq!(lit_layout(plain_part.material), Some(skinned_layout().id()));
    }

    fn vertex(indices: [f32; 4], weights: [f32; 4]) -> RenderModelVertex {
        RenderModelVertex {
            position: [1.0, 2.0, 3.0],
            normal: [0.0, 0.0, 1.0],
            texcoord: [0.5, 0.25],
            tangent: [1.0, 0.0, 0.0],
            binormal: [0.0, 1.0, 0.0],
            node_indices: indices,
            node_weights: weights,
        }
    }

    /// Records are 88 bytes; a weightless vertex rides the spare node at
    /// full weight; a weighted index at or past the spare is refused.
    #[test]
    fn vertices_pack_with_a_spare_for_the_weightless() {
        let bytes = skinned_vertices(&[vertex([3.0, 1.0, 0.0, 0.0], [0.75, 0.25, 0.0, 0.0]), vertex([0.0; 4], [0.0; 4])], 69).unwrap();
        assert_eq!(bytes.len(), 2 * SKINNED_STRIDE as usize);
        let float = |bytes: &[u8], at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(&bytes, 56), float(&bytes, 60), float(&bytes, 64)), (3.0, 1.0, 0.0));
        assert_eq!(float(&bytes, 72), 0.75);
        let second = &bytes[SKINNED_STRIDE as usize..];
        assert_eq!((float(second, 56), float(second, 68)), (69.0, 69.0));
        assert_eq!(float(second, 72), 1.0);
        assert!(skinned_vertices(&[vertex([69.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0])], 69).is_err());
        assert!(skinned_vertices(&[vertex([80.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0])], 69).is_ok(), "an unweighted index is never read");
    }

    /// A skeleton past what `Nodes` holds before its spare (ODST's Engineer
    /// weights node 84, switch-failures-3) is split by part: `names_past`
    /// finds it, and the PRT stream follows the copied vertices to their
    /// sources. The controls: a vertex within the block, or an unweighted
    /// index past it, needs no split; without a split the stream is as it was.
    #[test]
    fn a_skeleton_past_the_block_splits_by_part() {
        use blam_sim::geometry::geometry_definitions::COEFFICIENTS;
        let vertices = [vertex([84.0, 2.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0]), vertex([2.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0])];
        assert!(names_past(&vertices, 69));
        assert!(!names_past(&vertices[1..], 69), "the control: within the block");
        assert!(!names_past(&[vertex([84.0, 0.0, 0.0, 0.0], [0.0; 4])], 69), "an unweighted index is never read");
        let prt: Vec<[f32; COEFFICIENTS]> = (0..3).map(|v| [v as f32; COEFFICIENTS]).collect();
        let float = |bytes: &[u8], at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let split = prt_bytes(&prt, Some(&[2, 0]));
        assert_eq!(split.len(), 2 * COEFFICIENTS * 4);
        assert_eq!((float(&split, 0), float(&split, COEFFICIENTS * 4)), (2.0, 0.0));
        let whole = prt_bytes(&prt, None);
        assert_eq!(whole.len(), 3 * COEFFICIENTS * 4);
        assert_eq!(float(&whole, COEFFICIENTS * 4), 1.0);
    }
}

/// The gate (B-5): each Halo 3 object of the GL preview's `PIXEL_SET` drawn
/// by the GL preview and by this frame, from the same loaded frame and
/// camera, in the `plain` look with PRT off (not ported), compared pixel by
/// pixel. A pixel matches when every channel is within one 8-bit step: the
/// pictures are read back as bytes, so a float rounding that lands on the
/// neighbouring byte is the finest difference this can see (the proof
/// round's 1e-3 compared float targets). The first run at 1e-3 found
/// 10,062 of phantom's 10,214 misses at exactly 1 byte, GL brighter and
/// darker alike. Over the pixels either picture draws (not the cleared
/// background), at least [`DRAWN_MATCH`] must match; the fraction over the
/// whole picture is printed beside it.
/// The control, which must fail the same threshold, is the frame drawn with
/// the camera turned 0.3 radians: a mis-posed object.
#[cfg(all(test, target_os = "macos"))]
mod gate {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shot_frame};
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::gates::compare;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::FrameStats;
    use blam_render::render::run_frame;
    use crate::core::game::GameId;

    /// The share of drawn pixels that must match.
    const DRAWN_MATCH: f64 = 0.98;
    /// A pixel matches within this, per channel, in 0..1: one byte step
    /// (1/255) with room for the comparison's own float rounding.
    const TOLERANCE: f32 = 1.5 / 255.0;

    const OBJECTS: [(&str, &str); 2] = [("objects\\characters\\masterchief\\masterchief", "biped"), ("objects\\vehicles\\phantom\\phantom", "vehicle")];

    /// The object frame's caches for `built`, its stages registered, and
    /// the frame compositing over `background`.
    fn caches_for(gpu: &Gpu, built: &Halo3ObjectScene, background: [f32; 3]) -> (ResourceCaches, FrameDesc) {
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let composite = caches.shaders.register(composite_stage(&CompositeSettings::default()));
        (caches, halo3_object_frame(composite, background))
    }

    /// `scene` drawn by `desc` from `view`, redrawn until a frame draws with
    /// nothing waiting and nothing pending (as `harness::shot::shoot`).
    fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let visible = VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() };
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, &visible, caches, view, encoder, &targets));
            // Settled only once a frame drew with nothing waiting: a frame
            // whose pipelines finished just after it skipped those draws.
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    /// `built`'s scene with the parts of scene material `left` taken out.
    fn without(built: &Halo3ObjectScene, left: u32) -> Scene {
        let desc = &built.scene.meshes[0].desc;
        let parts = desc.parts.iter().filter(|part| part.material.0 != left).cloned().collect();
        Scene {
            meshes: vec![MeshEntry { desc: MeshDesc { parts, ..desc.clone() } }],
            instances: built.scene.instances.clone(),
            objects: Vec::new(),
            materials: built.materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() }).collect(),
            constants: Default::default(),
            bounds: built.scene.bounds,
            moving: Default::default(),
        }
    }

    /// The largest channel difference of two pixels, in bytes.
    fn pixel_diff(a: &[u8], b: &[u8]) -> u8 {
        a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
    }

    /// Where the drawn pixels that do not match lie, printed: a histogram
    /// of their largest channel difference; whether the GL picture is the
    /// brighter (light the wgpu frame does not draw: object lights, effects);
    /// and, by scene material, how many of its pixels differ and how many of
    /// those sit on an edge (a neighbour owned by another material or by
    /// nothing: rasterization). A pixel's owner is the material whose
    /// removal changes the wgpu picture there (`owners`, one per pixel;
    /// `u32::MAX` for none).
    fn breakdown(model: &str, built: &Halo3ObjectScene, frame: &ModelGpuFrame, gl: &[u8], ours: &[u8], owners: &[u32], background: [u8; 3]) {
        let [width, height] = SHOT_SIZE.map(|side| side as usize);
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let tolerance = (TOLERANCE * 255.0).floor() as u8;
        let mut histogram = [0usize; 6];
        let (mut brighter, mut darker) = (0usize, 0usize);
        // Per owner: pixels owned, differing, differing on an edge, largest difference.
        let mut by_owner: HashMap<u32, [usize; 4]> = HashMap::new();
        for y in 0..height {
            for x in 0..width {
                let at = y * width + x;
                let (a, b) = (&gl[at * 4..at * 4 + 4], &ours[at * 4..at * 4 + 4]);
                let owner = owners[at];
                let entry = by_owner.entry(owner).or_insert([0; 4]);
                entry[0] += 1;
                if !(drawn(a) || drawn(b)) {
                    continue;
                }
                let diff = pixel_diff(a, b);
                if diff <= tolerance {
                    continue;
                }
                let bucket = match diff {
                    1 => 0,
                    2 => 1,
                    3..=4 => 2,
                    5..=8 => 3,
                    9..=16 => 4,
                    _ => 5,
                };
                histogram[bucket] += 1;
                let sum = |pixel: &[u8]| pixel[..3].iter().map(|&c| u32::from(c)).sum::<u32>();
                if sum(a) > sum(b) {
                    brighter += 1;
                } else {
                    darker += 1;
                }
                let edge = (y.saturating_sub(1)..(y + 2).min(height))
                    .any(|ny| (x.saturating_sub(1)..(x + 2).min(width)).any(|nx| owners[ny * width + nx] != owner));
                entry[1] += 1;
                if edge {
                    entry[2] += 1;
                }
                entry[3] = entry[3].max(usize::from(diff));
            }
        }
        eprintln!(
            "NOTE {model}: differing drawn pixels by largest byte difference: 1: {}, 2: {}, 3-4: {}, 5-8: {}, 9-16: {}, 17+: {}; GL brighter {brighter}, darker {darker}",
            histogram[0], histogram[1], histogram[2], histogram[3], histogram[4], histogram[5]
        );
        let mut rows: Vec<_> = by_owner.into_iter().filter(|(_, counts)| counts[1] > 0).collect();
        rows.sort_by_key(|(_, counts)| std::cmp::Reverse(counts[1]));
        for (owner, [owned, differing, edge, largest]) in rows.into_iter().take(20) {
            let name = built
                .materials
                .get(owner as usize)
                .and_then(|(index, material)| Some(format!("{} {:?}", frame.preview.materials.get(*index)?.shader_path, material.entries())))
                .unwrap_or_else(|| "(no wgpu material: background, or what only GL draws)".to_owned());
            eprintln!("NOTE {model}:   {differing} differ ({edge} on edges, largest {largest}) of {owned} pixels: {name}");
        }
    }

    /// How many pixels either picture draws, and how many of those match.
    fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, usize) {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let mut union = 0;
        let mut matched = 0;
        for (a, b) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()) {
            if drawn(a) || drawn(b) {
                union += 1;
                if a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE) {
                    matched += 1;
                }
            }
        }
        (union, matched)
    }

    #[test]
    fn halo3_objects_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::Halo3) else {
            eprintln!("halo3_objects_match_the_gl_preview: kit skipped (no Halo 3 kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("halo3_objects_match_the_gl_preview") else {
            return;
        };
        let mut failures = Vec::new();
        for (model, kind) in OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::Halo3);
            options.no_prt = true;
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            let mut shaders = Halo3Shaders::new(&source);
            let built = match halo3_object_scene(&source, frame, &mut shaders, DepthConvention::GlFixup) {
                Ok(built) => built,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            for note in &built.notes {
                eprintln!("NOTE {model}: {note}");
            }
            eprintln!("NOTE {model}: {} materials, {} parts, {} object lights in the preview", built.materials.len(), built.scene.meshes[0].desc.parts.len(), frame.preview.h3.lights.len());
            built.bake(frame, SHOT_SIZE);
            let background = frame.background;
            let view = View::of_orbit(&frame.camera, SHOT_SIZE);
            let (mut caches, desc) = caches_for(gpu, &built, background);
            let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built.scene, &view);
            let gl = golden_pixels("halo3_objects", &shot, &options, &ours);
            eprintln!(
                "NOTE {model}: {} draws, {} waiting, {} failed, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
                stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.errors
            );
            let background_bytes = background.map(|channel| (channel * 255.0).round() as u8);
            let whole = compare(&gl, &ours, TOLERANCE);
            let (union, matched) = drawn_match(&gl, &ours, background_bytes);
            let drawn = matched as f64 / union.max(1) as f64;
            eprintln!(
                "NOTE {model}: {} of {} pixels within {TOLERANCE} ({:.2}%), largest {:.4}; drawn: {matched} of {union} ({:.2}%)",
                whole.pixels - whole.differing,
                whole.pixels,
                100.0 * (whole.pixels - whole.differing) as f64 / whole.pixels as f64,
                whole.max,
                100.0 * drawn
            );
            // The control: the same frame from a camera turned 0.3 radians.
            let mut turned = frame.clone();
            turned.camera.yaw += 0.3;
            built.bake(&turned, SHOT_SIZE);
            let (control, _) = draw_scene(gpu, &mut caches, &desc, &built.scene, &View::of_orbit(&turned.camera, SHOT_SIZE));
            built.bake(frame, SHOT_SIZE);
            let (control_union, control_matched) = drawn_match(&gl, &control, background_bytes);
            let control_drawn = control_matched as f64 / control_union.max(1) as f64;
            eprintln!("NOTE {model}: control (turned 0.3 rad) drawn match {:.2}%", 100.0 * control_drawn);
            // Who owns each pixel: the first material whose removal changes it.
            if stats.draws > 0 && drawn < 1.0 {
                let mut owners = vec![u32::MAX; ours.len() / 4];
                for material in 0..built.materials.len() as u32 {
                    let (missing, _) = draw_scene(gpu, &mut caches, &desc, &without(&built, material), &view);
                    for (at, owner) in owners.iter_mut().enumerate() {
                        if *owner == u32::MAX && ours[at * 4..at * 4 + 4] != missing[at * 4..at * 4 + 4] {
                            *owner = material;
                        }
                    }
                }
                breakdown(model, &built, frame, &gl, &ours, &owners, background_bytes);
            }
            if stats.draws == 0 {
                failures.push(format!("{model}: the wgpu picture drew nothing ({} parts, {} materials)", built.scene.meshes[0].desc.parts.len(), built.materials.len()));
                continue;
            }
            if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
            }
            if union < 1000 {
                failures.push(format!("{model}: only {union} pixels drawn"));
            }
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if control_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * control_drawn));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
