//! Reach's object frame on the wgpu renderer: the GL preview's gen3 pipeline
//! with Reach's hooks (`reach::render::ReachGame`) as a [`FrameDesc`], and the
//! object preview's model built into a [`Scene`] of [`ReachMaterial`]s, so the
//! GL preview is its pixel oracle (as B-5's Halo 3 object frame).
//!
//! The stages are Halo 3's object frame (`halo3_object_frame`: albedo, static
//! lighting, transparents) with Reach's composite in place of Halo 3's:
//!
//! - **composite** (`ReachGame::draw_composite`, `reach/shaders/composite.frag`,
//!   MCC `final_composite`): `(accumulation + bloom) × 8`
//!   (`REACH_DARK_MULTIPLIER`), raised to half the screen gamma
//!   (`convert_output_gamma2`, `reach_composite_gamma`), through the colour
//!   matrix, clamped; no tone curve (its call is commented out in the
//!   source), no sRGB encode (Reach's `display` holds the encoded picture).
//!   Alpha is 1 wherever the object laid depth, else the accumulation's
//!   (Reach's lit target keeps its anti-aliasing blur in alpha). Laid
//!   premultiplied over the background.
//! - **albedo decals** (`render_albedo_decals`, between albedo and static
//!   lighting): a decal family's `default` into the albedo target with the
//!   decal bias, its RGB alone unless its specular modulates
//!   ([`albedo_decals_stage`], `materials::decal_state`). The spartans'
//!   paint and emblem decals draw here; while they were left out, the gate's
//!   misses sat on the helmet and knee materials they lie on.
//!
//! The self shadow, the object's lights (inline and screen space) and the
//! bloom are SW-RE's, in [`super::object_features`]
//! ([`super::object_features::reach_object_frame_with`] adds their stages to
//! this frame; [`ReachObjectScene::bake_with`] hands the materials the inline
//! lights and the mask), with the particles and the camo (SW-REb; the camo's
//! passes are added here, by [`ReachMaterial::add_camo`], when the preview's
//! camo is on). S2-RE adds the PRT parts here ([`reach_object_scene`]: a
//! part whose mesh baked `PRT Ambient` draws its material's
//! [`PRT_AMBIENT`] pass over the coefficients bound as a second stream,
//! [`ReachPrtPart`]) and the shield impact's mesh
//! ([`super::object_shield`]), and the area screen effects' composite with
//! its noise ([`super::object_screen`]). Not ported (see
//! `super::object_features`' doc): the sprites other than particle
//! systems, and frame-end screen shaders.

use std::collections::HashMap;
use std::sync::Arc;

use crate::app::model_preview::next::effects::cloth::ClothPatch;
use super::materials::{DECAL, LIT, NodeMaps, PRT_AMBIENT, REACH_SKINNED_STRIDE, ReachMaterial, ReachObjectValues, handedness_w, reach_prt_layout_id, reach_skinned_layout};
use super::object_shield::{ObjectShield, shows_reach_shield};
use super::shaders::ReachShaders;
use crate::app::model_preview::common::camera::{eye_position, unrotate_view_vector};
use blam_sim::models::models::{RenderModelMaterial, RenderModelVertex};
use blam_render::render::render::ModelGpuFrame;
use blam_sim::effects::screen_effect::Gen3ScreenSettings;
use crate::app::model_preview::gen3::frame_values::{HALF_LENS, camera_to_world, view_projection};
use blam_sim::render_methods::render_method_types::Gen3Value;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::DepthConvention;
use crate::app::model_preview::next::games::halo3::object_frame::halo3_object_frame;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use crate::app::model_preview::next::games::halo3::materials::prt_stream;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_mesh::SortPoint;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::VertexKind;
#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(unused_imports, reason = "used only by the macOS-only tests"))]
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetSet;
use blam_sim::render::render_exposure::REACH_DARK_MULTIPLIER;
use blam_sim::render::screen_postprocess_reach::reach_composite_gamma;
use crate::app::model_preview::reach::lighting::reach_frame_values;
use crate::core::source::TagSource;
use blam_tags::render_method::RenderMethod;

/// The node slots Reach's `Nodes` holds when no pass reads them:
/// `float4 Nodes[70][3]`, as Halo 3's.
const DEFAULT_NODE_SLOTS: usize = 70;

/// What Reach's composite reads of the screen effects.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReachCompositeSettings {
    /// `gamma.z`: half the screen effects' gamma.
    pub gamma: f32,
    /// `hue_saturation`, rows as `Gen3ScreenSettings::color_matrix` gives them.
    pub hue_saturation: [[f32; 4]; 4],
    pub view_scale: f32,
}

impl ReachCompositeSettings {
    pub fn from_screen(screen: &Gen3ScreenSettings) -> Self {
        Self { gamma: reach_composite_gamma(screen.gamma()), hue_saturation: screen.color_matrix(), view_scale: screen.view_scale(HALF_LENS) }
    }
}

impl Default for ReachCompositeSettings {
    fn default() -> Self {
        Self::from_screen(&Gen3ScreenSettings::default())
    }
}

/// `value` as a WGSL float literal that reads back the same `f32`.
fn literal(value: f32) -> String {
    if value.is_finite() { format!("{value:?}") } else { "0.0".to_owned() }
}

/// Reach's composite fragment stage for `settings` (see the module doc), its
/// uniforms written in as constants, reading the accumulation and the depth
/// (inputs 0 and 1) at the texel the GL preview samples at its centre. Depth
/// is reversed here (cleared to 0), so "drawn" is depth above 0 where GL's
/// is below 1.
pub fn reach_composite_stage(settings: &ReachCompositeSettings) -> ShaderStage {
    let m = settings.hue_saturation;
    let column = |c: usize| format!("vec4<f32>({}, {}, {}, {})", literal(m[0][c]), literal(m[1][c]), literal(m[2][c]), literal(m[3][c]));
    let source = format!(
        r#"
@group(0) @binding(0) var accumulation: texture_2d<f32>;
@group(0) @binding(1) var scene_depth: texture_2d<f32>;

const HUE: mat4x4<f32> = mat4x4<f32>({c0}, {c1}, {c2}, {c3});

@fragment
fn fs_reach_composite(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let size = vec2<f32>(textureDimensions(accumulation));
    var place = frag.xy / size;
    place = (place - vec2<f32>(0.5)) * {view_scale} + vec2<f32>(0.5);
    let texel = clamp(vec2<i32>(floor(place * size)), vec2<i32>(0), vec2<i32>(size) - vec2<i32>(1));
    var accumulated = textureLoad(accumulation, texel, 0);
    if (place.x < 0.0 || place.x > 1.0 || place.y < 0.0 || place.y > 1.0) {{
        accumulated = vec4<f32>(0.0);
    }}
    let drawn = textureLoad(scene_depth, texel, 0).r > 0.0;
    // No bloom: the GL preview binds black.
    let combined = max(accumulated.rgb * {dark}, vec3<f32>(0.0));
    let raised = select(pow(combined, vec3<f32>({gamma})), vec3<f32>(0.0), combined <= vec3<f32>(0.0));
    let color = clamp((vec4<f32>(raised, 1.0) * HUE).rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(color, select(accumulated.a, 1.0, drawn));
}}
"#,
        c0 = column(0),
        c1 = column(1),
        c2 = column(2),
        c3 = column(3),
        view_scale = literal(settings.view_scale),
        dark = literal(REACH_DARK_MULTIPLIER),
        gamma = literal(settings.gamma),
    );
    ShaderStage { label: "reach composite", source: StageSource::Wgsl(Arc::from(source)), entry: "fs_reach_composite".to_owned() }
}

/// Reach's composite with its bloom (the level frame's,
/// `final_composite_base` with the bloom chain's last level bound): as
/// [`reach_composite_stage`], `(accumulation + bloom) × 8` where the bloom
/// (input 2, the level frame's `aux_small2`, of its own size) is sampled
/// bilinearly at the pixel's place, as the GL preview's `composite.frag`
/// samples its bloom texture.
pub fn reach_bloomed_composite_stage(settings: &ReachCompositeSettings) -> ShaderStage {
    bloomed_composite(Some(settings))
}

/// [`reach_bloomed_composite_stage`] for a level whose area screen effects
/// move its settings as the camera moves (`level_screen`): one shader, the
/// settings read from its constants block ([`reach_composite_constants`],
/// binding 3, `StageKind::FullScreenWith`), as the game sets them each
/// frame. Written into the source, each frame's were a new shader and a
/// new pipeline still being built when drawn (H3-ORBS).
pub fn reach_screen_composite_stage() -> ShaderStage {
    bloomed_composite(None)
}

/// The constants [`reach_screen_composite_stage`] reads for `settings`: the
/// colour matrix's columns, then `(view scale, gamma, 0, 0)`.
pub fn reach_composite_constants(settings: &ReachCompositeSettings) -> Vec<[f32; 4]> {
    let m = settings.hue_saturation;
    let mut rows: Vec<[f32; 4]> = (0..4).map(|c| [m[0][c], m[1][c], m[2][c], m[3][c]]).collect();
    rows.push([settings.view_scale, settings.gamma, 0.0, 0.0]);
    rows
}

/// The bloomed composite, its settings written in (`Some`) or read from
/// its constants block (`None`).
fn bloomed_composite(settings: Option<&ReachCompositeSettings>) -> ShaderStage {
    let (hue_decl, view_scale, gamma) = match settings {
        Some(settings) => {
            let m = settings.hue_saturation;
            let column = |c: usize| format!("vec4<f32>({}, {}, {}, {})", literal(m[0][c]), literal(m[1][c]), literal(m[2][c]), literal(m[3][c]));
            (
                format!("const HUE: mat4x4<f32> = mat4x4<f32>({}, {}, {}, {});", column(0), column(1), column(2), column(3)),
                literal(settings.view_scale),
                literal(settings.gamma),
            )
        }
        None => (
            "struct CompositeConstants {\n    rows: array<vec4<f32>, 5>,\n};\n@group(0) @binding(3) var<uniform> constants: CompositeConstants;\n\
             fn hue() -> mat4x4<f32> {\n    return mat4x4<f32>(constants.rows[0], constants.rows[1], constants.rows[2], constants.rows[3]);\n}\n"
                .to_owned(),
            "constants.rows[4].x".to_owned(),
            "constants.rows[4].y".to_owned(),
        ),
    };
    let hue = if settings.is_some() { "HUE" } else { "hue()" };
    let source = format!(
        r#"
@group(0) @binding(0) var accumulation: texture_2d<f32>;
@group(0) @binding(1) var scene_depth: texture_2d<f32>;
@group(0) @binding(2) var bloom: texture_2d<f32>;

{hue_decl}

fn bloom_at(uv: vec2<f32>) -> vec3<f32> {{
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
}}

@fragment
fn fs_reach_composite(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let size = vec2<f32>(textureDimensions(accumulation));
    var place = frag.xy / size;
    place = (place - vec2<f32>(0.5)) * {view_scale} + vec2<f32>(0.5);
    let texel = clamp(vec2<i32>(floor(place * size)), vec2<i32>(0), vec2<i32>(size) - vec2<i32>(1));
    var accumulated = textureLoad(accumulation, texel, 0);
    if (place.x < 0.0 || place.x > 1.0 || place.y < 0.0 || place.y > 1.0) {{
        accumulated = vec4<f32>(0.0);
    }}
    let drawn = textureLoad(scene_depth, texel, 0).r > 0.0;
    let combined = max((accumulated.rgb + bloom_at(place)) * {dark}, vec3<f32>(0.0));
    let raised = select(pow(combined, vec3<f32>({gamma})), vec3<f32>(0.0), combined <= vec3<f32>(0.0));
    let color = clamp((vec4<f32>(raised, 1.0) * {hue}).rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(color, select(accumulated.a, 1.0, drawn));
}}
"#,
        dark = literal(REACH_DARK_MULTIPLIER),
    );
    ShaderStage { label: "reach bloomed composite", source: StageSource::Wgsl(Arc::from(source)), entry: "fs_reach_composite".to_owned() }
}

/// Reach's object frame: Halo 3's albedo, static lighting and transparents
/// stages (which select by our entries), the albedo decals between albedo
/// and static lighting ([`albedo_decals_stage`]), Reach's composite reading
/// the accumulation and the depth.
pub fn reach_object_frame(composite: ShaderId, background: [f32; 3]) -> FrameDesc {
    let mut frame = halo3_object_frame(composite, background);
    for stage in &mut frame.stages {
        match stage.name {
            "static lighting" | "transparents" => stage.entry = LIT,
            // Halo 3's composite state (premultiplied over) is Reach's too.
            "composite" => stage.targets.inputs = vec![TargetRef::Hdr, TargetRef::Depth],
            _ => {}
        }
    }
    // The albedo stage stamps the object's stencil value (mode 16).
    for stage in frame.stages.iter_mut().filter(|stage| stage.name == "albedo") {
        stage.stencil_reference = super::level_frame::OBJECT_STENCIL_REFERENCE;
    }
    let after_albedo = frame.stages.iter().position(|stage| stage.name == "albedo").map_or(0, |at| at + 1);
    frame.stages.insert(after_albedo, albedo_decals_stage(DrawableTags::OBJECT));
    frame
}

/// `render_albedo_decals` (`gen3::pipeline::stages::albedo_decals`): the
/// decals of drawables tagged `tags` ([`DECAL`] entries) into the albedo
/// and normal targets (the normal masked off by [`super::materials::decal_state`]),
/// depth tested against what the albedo pass laid, in the parts' order.
pub fn albedo_decals_stage(tags: DrawableTags) -> StageDesc {
    StageDesc {
        name: "albedo decals",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Frame(0), TargetRef::Frame(1)], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags, pass: PassFilter::All },
        entry: DECAL,
        order: DrawOrder::StateSorted,
        // Mode 31's reference (`sub_140881EA0`).
        stencil_reference: super::level_frame::OBJECT_DECAL_STENCIL_REFERENCE,
        ..StageDesc::default()
    }
}

/// `View`: forward, left, up and the eye in its columns (the GL preview's
/// `view_matrix`, private to its module).
pub(super) fn view_matrix(frame: &ModelGpuFrame) -> [f32; 16] {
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

/// The preview's vertices as [`reach_skinned_layout`] records, the position's
/// w the binormal's handedness ([`handedness_w`]). A vertex with no weight
/// rides the spare node `spare`; a weighted index the slots cannot hold is
/// refused.
pub(in crate::app::model_preview) fn reach_skinned_vertices(vertices: &[RenderModelVertex], spare: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(vertices.len() * REACH_SKINNED_STRIDE as usize);
    let put = |bytes: &mut Vec<u8>, value: f32| bytes.extend_from_slice(&value.to_le_bytes());
    for vertex in vertices {
        for value in vertex.position {
            put(&mut bytes, value);
        }
        put(&mut bytes, handedness_w(vertex.normal, vertex.tangent, vertex.binormal));
        for value in vertex.normal.iter().chain(&vertex.texcoord).chain(&vertex.tangent) {
            put(&mut bytes, *value);
        }
        let weights = vertex.node_weights;
        if weights.iter().sum::<f32>() <= 0.0 {
            for value in [spare as f32; 4].into_iter().chain([1.0f32, 0.0, 0.0, 0.0]) {
                put(&mut bytes, value);
            }
            continue;
        }
        for (index, weight) in vertex.node_indices.iter().zip(weights) {
            let node = index.max(0.0) as usize;
            if weight > 0.0 && node >= spare {
                return Err(format!("node {node} is past the {spare} nodes Reach's `Nodes` holds before its spare"));
            }
            put(&mut bytes, node.min(spare) as f32);
        }
        for value in weights {
            put(&mut bytes, value);
        }
    }
    Ok(bytes)
}

/// Whether any vertex weights a node at or past `spare`.
fn names_past(vertices: &[RenderModelVertex], spare: usize) -> bool {
    vertices.iter().any(|vertex| vertex.node_indices.iter().zip(vertex.node_weights).any(|(index, weight)| weight > 0.0 && index.max(0.0) as usize >= spare))
}

/// The preview's mesh with every part on its own node map.
pub(in crate::app::model_preview) struct SplitMesh {
    pub vertices: Vec<RenderModelVertex>,
    pub indices: Vec<u32>,
    pub parts: Vec<MeshPart>,
    /// Part `i`'s map: slot `k` is model node `maps[i][k]`.
    pub maps: Vec<Arc<[usize]>>,
    /// Each copied vertex's index in the source vertices (what a stream
    /// parallel to them, the PRT coefficients, is copied by).
    pub origins: Vec<u32>,
}

/// Each part's vertices copied out with node indices local to the part's own
/// map (the weighted nodes in first-use order), and its indices onto those
/// copies, as the game skins a mesh through its node map. A part whose map
/// passes `spare` slots is refused.
pub(in crate::app::model_preview) fn split_by_node_maps(vertices: &[RenderModelVertex], indices: &[u32], parts: Vec<MeshPart>, spare: usize) -> Result<SplitMesh, String> {
    let mut split = SplitMesh { vertices: Vec::new(), indices: Vec::new(), parts: Vec::with_capacity(parts.len()), maps: Vec::with_capacity(parts.len()), origins: Vec::new() };
    for part in parts {
        let range = part.index_start as usize..(part.index_start + part.index_count) as usize;
        let source = indices.get(range).ok_or("a part past the index buffer")?;
        let mut copied: HashMap<u32, u32> = HashMap::new();
        let mut map: Vec<usize> = Vec::new();
        let start = split.indices.len() as u32;
        for &index in source {
            let local = match copied.get(&index) {
                Some(&local) => local,
                None => {
                    let mut vertex = *vertices.get(index as usize).ok_or("an index past the vertices")?;
                    for (node, weight) in vertex.node_indices.iter_mut().zip(vertex.node_weights) {
                        if weight <= 0.0 {
                            *node = 0.0;
                            continue;
                        }
                        let model = node.max(0.0) as usize;
                        let slot = map.iter().position(|known| *known == model).unwrap_or_else(|| {
                            map.push(model);
                            map.len() - 1
                        });
                        *node = slot as f32;
                    }
                    let local = split.vertices.len() as u32;
                    split.vertices.push(vertex);
                    split.origins.push(index);
                    copied.insert(index, local);
                    local
                }
            };
            split.indices.push(local);
        }
        if map.len() > spare {
            return Err(format!("a part weights {} nodes, past the {spare} Reach's `Nodes` holds before its spare", map.len()));
        }
        split.parts.push(MeshPart { index_start: start, index_count: source.len() as u32, ..part });
        split.maps.push(Arc::from(map));
    }
    Ok(split)
}

/// `material`'s render method as the GL preview translates it (version
/// update and reference template: `blam_sim::tag_files::tag_loader::reach_read_method`).
fn read_method(reader: &TagReader, material: &RenderModelMaterial) -> Result<RenderMethod, String> {
    let extension = blam_tags::paths::group_tag_to_extension(material.shader_group).ok_or_else(|| format!("no extension for group {:08x}", material.shader_group))?;
    blam_sim::tag_files::tag_loader::reach_read_method(reader, &material.shader_path, extension, material.shader_group)
}

/// What the object's features hand its passes for one frame
/// ([`ReachObjectScene::bake_with`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjectFrameGlobals {
    /// `build_simple_light_draw_list`'s rows (`reach::lights::inline_rows`).
    pub inline_lights: Vec<[[f32; 4]; 5]>,
    /// Whether the self shadow's mask was drawn this frame.
    pub shadow_mask: bool,
    /// The shadow map's `View_Projection` for the casters' depth pass.
    pub shadow_view_projection: Option<[f32; 16]>,
    /// The camo's factor for the [`super::materials::CAMO`] draws
    /// (`ReachGame::camo`), when the camo draws this frame.
    pub camo_factor: Option<[f32; 4]>,
}

/// An object preview's model as a scene of Reach materials.
pub struct ReachObjectScene {
    pub scene: Scene,
    /// Each scene material, with the preview material it draws. With the
    /// PRT stream bound the scene's own entries are [`ReachPrtPart`]s over
    /// these (the same index), the PRT parts' entries after them.
    pub materials: Vec<(usize, Arc<ReachMaterial>)>,
    pub notes: Vec<String>,
    /// How many parts draw [`PRT_AMBIENT`] in place of their lit pass (0
    /// without the frame's PRT or with no PRT part).
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub prt_parts: usize,
    /// The shield impact's mesh and pass, when the frame shows the shield
    /// ([`super::object_shield`]); its instance is in the scene, drawn only
    /// by the shield's stage.
    pub shield: Option<ObjectShield>,
    /// The object's cloth in the mesh, stepped each bake (`effects::cloth`).
    pub(in crate::app::model_preview) cloth: Option<ClothPatch>,
}

/// One of a PRT mesh's scene materials: `material` with every pass on the
/// skinned vertex with the PRT stream beside it ([`reach_prt_layout_id`]:
/// a pass that does not read the stream draws the same with it bound), and
/// for a part whose mesh baked `PRT Ambient` (`prt`) the lit entry answered
/// with the material's [`PRT_AMBIENT`] pass (`gen3_lit_pass`).
pub struct ReachPrtPart {
    pub material: Arc<ReachMaterial>,
    pub prt: bool,
}

impl ReachPrtPart {
    fn mapped(&self, entry: EntryName) -> EntryName {
        if self.prt && entry == LIT { PRT_AMBIENT } else { entry }
    }
}

impl MaterialPasses for ReachPrtPart {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        self.material.pass(self.mapped(entry), vertex).map(|pass| PassRef { layout: reach_prt_layout_id(), ..pass })
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        self.material.merges_instances(self.mapped(entry))
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        self.material.draw_textures(self.mapped(entry), draw)
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        self.material.draw_storage(self.mapped(entry), draw)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        self.material.draw_uniforms(self.mapped(entry), draw)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.material.stage(id)
    }

    fn sort_layer(&self) -> SortLayer {
        self.material.sort_layer()
    }
}

/// The PRT coefficients of `origins` (each copied vertex's source index) as
/// the stream's bytes: nine little-endian floats a vertex (Halo 3's `PRT_STRIDE`).
fn prt_bytes(coefficients: &[[f32; blam_sim::geometry::geometry_definitions::COEFFICIENTS]], origins: impl Iterator<Item = u32>) -> Arc<[u8]> {
    let mut bytes = Vec::new();
    for origin in origins {
        let vertex = coefficients.get(origin as usize).copied().unwrap_or_default();
        for value in vertex {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    Arc::from(bytes)
}

/// The model `frame` shows as one skinned mesh placed once, tagged `OBJECT`,
/// each material with a gen3 shader a [`ReachMaterial`] built for `depth`; a
/// batch whose material does not build is left out and noted.
///
/// With the frame's PRT (`frame.prt` and coefficients for every vertex) a
/// part whose mesh baked `PRT Ambient` (`Gen3Prt::kind_at` of its first
/// index, `gen3_lit_pass`) draws its material's [`PRT_AMBIENT`] pass, the
/// coefficients bound as a per-vertex stream ([`prt_stream`]). With the
/// shield showing (`draw_reach_shield`'s gate) its mesh and pass are built
/// too ([`ObjectShield`]).
pub(in crate::app::model_preview) fn reach_object_scene(source: &TagSource, frame: &ModelGpuFrame, shaders: &mut ReachShaders, depth: DepthConvention) -> Result<ReachObjectScene, String> {
    let textures = frame.textures.as_ref().ok_or("the preview's materials are not resolved")?;
    let reader = TagReader::new(source);
    let mut notes = Vec::new();
    let mut materials: Vec<(usize, Arc<ReachMaterial>)> = Vec::new();
    let mut by_preview: HashMap<usize, MaterialId> = HashMap::new();
    // `ReachGame::camo`: with the preview's camo on and `globals`' curves
    // read, every material with an `active_camo` pass draws it, opaque at
    // full transparency.
    let camo = frame.preview.reach.camo.as_ref().filter(|_| frame.active_camo).map(|camo| camo.draw(1.0));
    // `gen3_lit_pass`: the frame's PRT, when the preview read a coefficient
    // for every vertex.
    let prt = frame.preview.gen3.prt.as_ref().filter(|_| frame.prt);
    let prt = match prt {
        Some(prt) if prt.vertices.len() != frame.preview.vertices.len() => {
            notes.push(format!("PRT: {} coefficient vertices for {} vertices; the parts draw their lit pass", prt.vertices.len(), frame.preview.vertices.len()));
            None
        }
        other => other,
    };
    for (index, resolved) in textures.iter().enumerate() {
        let (Some(gen3), Some(preview)) = (resolved.gen3.clone(), frame.preview.materials.get(index)) else {
            continue;
        };
        let made = read_method(&reader, preview).and_then(|method| ReachMaterial::new(shaders, &method, gen3, depth, frame.show_backfaces).map(|material| (method, material)));
        match made {
            Ok((method, mut material)) => {
                // The self shadow's casters (`shadow_casters`), for a caster
                // object (`reach_shadow_caster`).
                if let Some(caster) = frame.preview.reach.shadow_caster {
                    material.add_object_shadow_generate(super::object_features::object_shadow_generate_state(caster.depth_bias, caster.slope_bias, frame.show_backfaces));
                }
                if let Some(draw) = camo
                    && let Err(why) = material.add_camo(shaders, &method, depth, frame.show_backfaces, draw.opaque)
                {
                    notes.push(format!("{}: active camo not drawn: {why}", preview.shader_path));
                }
                // `compile_passes` fails the whole material when a PRT pass
                // does not compile; here the part keeps its lit pass, noted.
                if prt.is_some()
                    && let Err(why) = material.add_prt(shaders, &method, depth, frame.show_backfaces)
                {
                    notes.push(format!("{}: PRT pass not drawn: {why}", preview.shader_path));
                }
                by_preview.insert(index, MaterialId(materials.len() as u32));
                materials.push((index, Arc::new(material)));
            }
            Err(why) => notes.push(format!("{}: {why}", preview.shader_path)),
        }
    }
    let mut parts = Vec::new();
    let mut left_out = 0;
    // Each PRT part's own scene material, by its material, after the
    // materials' own entries.
    let mut prt_entries: Vec<MaterialId> = Vec::new();
    let mut prt_parts = 0;
    for &batch in &frame.visible_batches {
        let Some(batch) = frame.preview.batches.get(batch) else { continue };
        let Some(&material) = by_preview.get(&usize::from(batch.material_index)) else {
            left_out += 1;
            continue;
        };
        let own = &materials[material.0 as usize].1;
        let blended = own.blended();
        let first = frame.preview.indices.get(batch.index_start as usize).copied().unwrap_or(0);
        let ambient = prt.is_some_and(|prt| prt.kind_at(first) == blam_sim::geometry::geometry_definitions::Gen3PrtKind::Ambient);
        let drawn = if ambient && own.has_prt() {
            prt_parts += 1;
            let at = prt_entries.iter().position(|of| *of == material).unwrap_or_else(|| {
                prt_entries.push(material);
                prt_entries.len() - 1
            });
            MaterialId((materials.len() + at) as u32)
        } else {
            material
        };
        parts.push(MeshPart {
            index_start: batch.index_start,
            index_count: batch.index_count,
            material: drawn,
            kind: if blended { PartKind::Transparent } else { PartKind::Opaque },
            sort: batch.sort_position.map(|place| SortPoint { position: place.point, farther: 0.0, plane: None }),
        });
    }
    if left_out > 0 {
        notes.push(format!("{left_out} visible batches have no Reach material and are left out"));
    }
    if prt.is_some() {
        notes.push(format!("PRT: {prt_parts} parts draw their PRT pass ({} materials)", prt_entries.len()));
    }
    let slots = materials.iter().find_map(|(_, material)| material.node_slots()).unwrap_or(DEFAULT_NODE_SLOTS);
    let spare = slots.saturating_sub(1);
    let (vertices, indices, parts, origins) = if names_past(&frame.preview.vertices, spare) {
        // The preview names the skeleton's nodes; Reach's `Nodes` holds one
        // mesh's map at a time, so each part gets its own map.
        let split = split_by_node_maps(&frame.preview.vertices, &frame.preview.indices, parts, spare)?;
        let maps: NodeMaps = split.maps.into_iter().enumerate().map(|(part, map)| ((0, part as u32), map)).collect();
        let maps = Arc::new(maps);
        for (_, material) in &materials {
            material.set_node_maps(Some(Arc::clone(&maps)));
        }
        notes.push(format!("{} nodes: each part skinned through its own node map", frame.preview.nodes.len()));
        (reach_skinned_vertices(&split.vertices, spare)?, split.indices, split.parts, Some(split.origins))
    } else {
        (reach_skinned_vertices(&frame.preview.vertices, spare)?, frame.preview.indices.clone(), parts, None)
    };
    // The stream only where some part reads it: every pass of the mesh then
    // names the layout with it.
    let streams = match prt.filter(|_| prt_parts > 0) {
        Some(prt) => {
            let bytes = match &origins {
                Some(origins) => prt_bytes(&prt.vertices, origins.iter().copied()),
                None => prt_bytes(&prt.vertices, 0..frame.preview.vertices.len() as u32),
            };
            vec![prt_stream(Some(bytes))]
        }
        None => Vec::new(),
    };
    let with_stream = !streams.is_empty();
    let cloth = ClothPatch::new(frame, origins.as_deref(), u64::from(REACH_SKINNED_STRIDE), Box::new(move |vertices, _| reach_skinned_vertices(vertices, spare)));
    let bounds = Aabb { min: frame.preview.bounds_min, max: frame.preview.bounds_max };
    let mesh = MeshDesc { layout: reach_skinned_layout(), vertices: Arc::from(vertices), indices: Arc::from(indices), parts, streams, bounds };
    let own: Vec<MaterialEntry> = if with_stream {
        let wrapped = materials.iter().map(|(_, material)| MaterialEntry { passes: Arc::new(ReachPrtPart { material: Arc::clone(material), prt: false }) });
        let prt_own = prt_entries.iter().map(|material| MaterialEntry { passes: Arc::new(ReachPrtPart { material: Arc::clone(&materials[material.0 as usize].1), prt: true }) });
        wrapped.chain(prt_own).collect()
    } else {
        materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() }).collect()
    };
    let mut scene = Scene {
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
        materials: own,
        constants: Default::default(),
        bounds,
        moving: Default::default(),
    };
    let shield = if shows_reach_shield(frame) { ObjectShield::build(frame, shaders, depth, &mut scene, &mut notes) } else { None };
    Ok(ReachObjectScene { scene, materials, notes, prt_parts, shield, cloth })
}

impl ReachObjectScene {
    pub fn register(&self, cache: &mut ShaderCache) {
        for (_, material) in &self.materials {
            material.register(cache);
        }
        if let Some(shield) = &self.shield {
            shield.register(cache);
        }
    }

    /// Every material's values for `frame` drawn at `size` with `screen`'s
    /// exposure stops, as `draw_pass` resolves them for Reach:
    /// `simple_light_count` 0 (no inline lights) ahead of the engine's
    /// globals (`reach_frame_values`), the camera's matrices, the pose, the
    /// owner's change colours and functions, and `bound_sphere` from the
    /// preview's bounds.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2], screen: &Gen3ScreenSettings) {
        self.bake_with(frame, size, screen, &ObjectFrameGlobals::default());
    }

    /// [`Self::bake`] with what the object's features hand the passes
    /// (`ReachGame::inline_lights` and `lit_values`): the inline lights as
    /// `simple_light_count` and `simple_lights` (`ReachPassHooks`), the self
    /// shadow's mask enabled (`shadow_mask_enabled`, for every material but a
    /// pre-lighting decal, which the GL preview draws before the mask is
    /// made), and the shadow map's camera for the casters' depth.
    pub(in crate::app::model_preview) fn bake_with(&self, frame: &ModelGpuFrame, size: [u32; 2], screen: &Gen3ScreenSettings, extra: &ObjectFrameGlobals) {
        let size = size.map(|side| side as i32);
        let stops = screen.stops();
        let (low, high) = (frame.preview.bounds_min, frame.preview.bounds_max);
        let center: [f32; 3] = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
        let extent: [f32; 3] = std::array::from_fn(|axis| high[axis] - center[axis]);
        let radius = (extent[0] * extent[0] + extent[1] * extent[1] + extent[2] * extent[2]).sqrt();
        let pose = frame.bones.as_deref().cloned().unwrap_or_default();
        for (index, material) in &self.materials {
            let globals = material
                .uniform_names()
                .into_iter()
                .filter_map(|name| {
                    let value = if name == "simple_light_count" {
                        Some(Gen3Value::Integer(extra.inline_lights.len() as i32))
                    } else if super::materials::is_simple_lights(name) && !extra.inline_lights.is_empty() {
                        Some(Gen3Value::FloatArray(extra.inline_lights.iter().flatten().copied().collect()))
                    } else if name == "shadow_mask_enabled" && extra.shadow_mask && !material.albedo_decal() {
                        Some(Gen3Value::Integer(1))
                    } else {
                        reach_frame_values(frame, name, size, stops)
                    };
                    value.map(|value| (name.to_owned(), value))
                })
                .collect();
            material.set_object(ReachObjectValues {
                view_projection: view_projection(&frame.camera),
                view: view_matrix(frame),
                camera_to_world: camera_to_world(frame),
                pose: pose.clone(),
                transform: None,
                change_colors: frame.change_colors_of(*index),
                globals,
                bound_sphere: [center[0], center[1], center[2], radius],
                time: frame.time,
                owner: frame.preview.materials.get(*index).map_or(0, |material| u16::from(material.object)),
                functions: frame.function_values_of(*index).cloned(),
                shadow_view_projection: extra.shadow_view_projection,
                camo_factor: extra.camo_factor,
                view_height: size[1].max(1) as u32,
                gel: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Halo 3's stage order with Reach's entries and the albedo decals after
    /// albedo, and the composite reads the accumulation and the depth onto
    /// the LDR target.
    #[test]
    fn the_reach_object_frame_reads_depth_in_its_composite() {
        let frame = reach_object_frame(ShaderId(9), [0.1, 0.2, 0.3]);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["albedo", "albedo decals", "static lighting", "transparents", "composite"]);
        assert_eq!(frame.stages[0].entry, crate::app::model_preview::next::games::halo3::materials::ALBEDO);
        let decals = &frame.stages[1];
        assert_eq!(decals.entry, DECAL);
        assert_eq!(decals.targets.color, [TargetRef::Frame(0), TargetRef::Frame(1)]);
        assert!(decals.clear.is_none(), "the decals land on what the albedo pass laid");
        assert_eq!((frame.stages[2].entry, frame.stages[3].entry), (LIT, LIT));
        let composite = &frame.stages[4];
        assert!(matches!(composite.kind, StageKind::FullScreen(ShaderId(9))));
        assert_eq!(composite.targets.inputs, [TargetRef::Hdr, TargetRef::Depth]);
        assert_eq!(composite.targets.color, [TargetRef::Ldr]);
    }

    /// At rest the composite raises to 0.5 under the identity matrix; another
    /// gamma is another stage, and the text has no tone curve and no sRGB
    /// encode (the control: Halo 3's composite has both).
    #[test]
    fn the_reach_composite_has_no_tone_curve() {
        let settings = ReachCompositeSettings::default();
        assert_eq!((settings.gamma, settings.view_scale), (0.5, 1.0));
        assert_eq!(settings.hue_saturation[1], [0.0, 1.0, 0.0, 0.0]);
        let stage = reach_composite_stage(&settings);
        assert_ne!(stage.id(), reach_composite_stage(&ReachCompositeSettings { gamma: 1.0, ..settings }).id());
        let StageSource::Wgsl(text) = &stage.source else { panic!("a WGSL stage") };
        assert!(text.contains("* 8.0") && text.contains("vec3<f32>(0.5)"), "{text}");
        assert!(!text.contains("TONE") && !text.contains("12.92"));
        let halo3 = crate::app::model_preview::next::games::halo3::object_frame::composite_stage(&Default::default());
        let StageSource::Wgsl(halo3_text) = &halo3.source else { panic!("a WGSL stage") };
        assert!(halo3_text.contains("12.92"), "Halo 3's composite encodes; ours must not");
    }

    fn vertex(binormal: [f32; 3], indices: [f32; 4], weights: [f32; 4]) -> RenderModelVertex {
        RenderModelVertex {
            position: [1.0, 2.0, 3.0],
            normal: [0.0, 0.0, 1.0],
            texcoord: [0.5, 0.25],
            tangent: [1.0, 0.0, 0.0],
            binormal,
            node_indices: indices,
            node_weights: weights,
        }
    }

    /// Two parts weighting nodes 71 and 3, and 3 and 80: each copies its
    /// vertices with slots of its own map, its indices onto its copies; a
    /// shared vertex is copied into both. The control: the unsplit vertices
    /// are refused at 69 slots.
    #[test]
    fn parts_are_skinned_through_their_own_node_maps() {
        let weighted = |nodes: [f32; 2]| vertex([0.0, 1.0, 0.0], [nodes[0], nodes[1], 0.0, 0.0], [0.5, 0.5, 0.0, 0.0]);
        let vertices = [weighted([71.0, 3.0]), weighted([3.0, 80.0]), weighted([3.0, 3.0])];
        let part = |start, count| MeshPart { index_start: start, index_count: count, material: MaterialId(0), kind: PartKind::Opaque, sort: None };
        let indices = [0, 2, 2, 1, 2, 2];
        assert!(reach_skinned_vertices(&vertices, 69).is_err(), "unsplit, node 71 does not fit");
        let split = split_by_node_maps(&vertices, &indices, vec![part(0, 3), part(3, 3)], 69).unwrap();
        assert_eq!(&*split.maps[0], &[71, 3]);
        assert_eq!(&*split.maps[1], &[3, 80]);
        assert_eq!(split.vertices.len(), 4, "vertex 2 is copied into both parts");
        assert_eq!(split.indices, [0, 1, 1, 2, 3, 3]);
        assert_eq!(split.origins, [0, 2, 1, 2], "each copy remembers its source vertex (the PRT stream follows it)");
        assert_eq!((split.parts[1].index_start, split.parts[1].index_count), (3, 3));
        assert_eq!(split.vertices[0].node_indices[..2], [0.0, 1.0], "71 → slot 0, 3 → slot 1");
        assert_eq!(split.vertices[2].node_indices[..2], [0.0, 1.0], "3 → slot 0, 80 → slot 1");
        assert!(reach_skinned_vertices(&split.vertices, 69).is_ok());
        assert!(split_by_node_maps(&vertices, &indices, vec![part(0, 3)], 1).is_err(), "a map past the slots is refused");
    }

    /// The PRT stream copies each vertex's nine coefficients by its source
    /// index, 36 bytes a vertex; an index past them reads zeros.
    #[test]
    fn the_prt_stream_follows_the_copies() {
        let mut coefficients = vec![[0.0f32; 9]; 3];
        coefficients[2][0] = 0.75;
        coefficients[1][8] = 2.0;
        let bytes = prt_bytes(&coefficients, [2u32, 1, 9].into_iter());
        assert_eq!(bytes.len(), 3 * 36);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(float(0), 0.75, "the first copy is vertex 2");
        assert_eq!(float(36 + 32), 2.0, "the second is vertex 1, its ninth coefficient");
        assert!((72..108).step_by(4).all(|at| float(at) == 0.0));
    }

    /// 80-byte records: the position's w is the handedness (1 on `N × T`'s
    /// side, 0 mirrored); a weightless vertex rides the spare; a weighted
    /// index past it is refused.
    #[test]
    fn reach_vertices_carry_handedness_in_w() {
        let bytes = reach_skinned_vertices(
            &[vertex([0.0, 1.0, 0.0], [3.0, 1.0, 0.0, 0.0], [0.75, 0.25, 0.0, 0.0]), vertex([0.0, -1.0, 0.0], [0.0; 4], [0.0; 4])],
            69,
        )
        .unwrap();
        let stride = REACH_SKINNED_STRIDE as usize;
        assert_eq!(bytes.len(), 2 * stride);
        let float = |bytes: &[u8], at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(&bytes, 8), float(&bytes, 12)), (3.0, 1.0), "z, then w = 1");
        assert_eq!(float(&bytes, 16 + 8), 1.0, "normal z after the position");
        assert_eq!((float(&bytes, 48), float(&bytes, 64)), (3.0, 0.75));
        let second = &bytes[stride..];
        assert_eq!(float(second, 12), 0.0, "mirrored: w = 0");
        assert_eq!((float(second, 48), float(second, 64)), (69.0, 1.0));
        assert!(reach_skinned_vertices(&[vertex([0.0, 1.0, 0.0], [69.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0])], 69).is_err());
    }
}

/// The gate: Reach objects drawn by the GL preview and by this frame from the
/// same loaded frame and camera, in the plain look (PRT off, the object's
/// Reach lights and cheap lights dropped from both, no bloom, shadow or
/// camo), compared pixel by pixel as B-5's gate compares Halo 3's: a pixel
/// matches when every channel is within one 8-bit step; over the pixels
/// either picture draws at least [`DRAWN_MATCH`] must match. The control,
/// which must fail it, is the frame from a camera turned 0.3 radians.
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

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;

    const OBJECTS: [(&str, &str); 2] = [("objects\\characters\\spartans\\spartans", "biped"), ("objects\\vehicles\\human\\warthog\\warthog", "vehicle")];

    fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let visible = VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() };
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, &visible, caches, view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, usize) {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut union, mut matched) = (0, 0);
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

    /// Per scene material, how many drawn pixels differ where removing that
    /// material changes the wgpu picture (what to look at first).
    #[allow(clippy::too_many_arguments)]
    fn breakdown(model: &str, built: &ReachObjectScene, frame: &ModelGpuFrame, gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, view: &View, gl: &[u8], ours: &[u8]) {
        let tolerance = (TOLERANCE * 255.0).floor() as u8;
        let differs = |at: usize| gl[at * 4..at * 4 + 4].iter().zip(&ours[at * 4..at * 4 + 4]).any(|(x, y)| x.abs_diff(*y) > tolerance);
        let mut counted = vec![false; ours.len() / 4];
        for material in 0..built.materials.len() as u32 {
            let desc_mesh = &built.scene.meshes[0].desc;
            let parts = desc_mesh.parts.iter().filter(|part| part.material.0 != material).cloned().collect();
            let scene = Scene {
                meshes: vec![MeshEntry { desc: MeshDesc { parts, ..desc_mesh.clone() } }],
                instances: built.scene.instances.clone(),
                objects: Vec::new(),
                materials: built.materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() }).collect(),
                constants: Default::default(),
                bounds: built.scene.bounds,
                moving: Default::default(),
            };
            let (missing, _) = draw_scene(gpu, caches, desc, &scene, view);
            let mut owned_differing = 0;
            for (at, seen) in counted.iter_mut().enumerate() {
                if !*seen && ours[at * 4..at * 4 + 4] != missing[at * 4..at * 4 + 4] {
                    *seen = true;
                    if differs(at) {
                        owned_differing += 1;
                    }
                }
            }
            if owned_differing > 0 {
                let (index, material) = &built.materials[material as usize];
                let path = frame.preview.materials.get(*index).map_or("?", |known| known.shader_path.as_str());
                eprintln!("NOTE {model}:   {owned_differing} differing pixels: {path} {:?}", material.entries());
            }
        }
    }

    #[test]
    fn reach_objects_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::HaloReach) else {
            eprintln!("reach_objects_match_the_gl_preview: kit skipped (no Reach kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("reach_objects_match_the_gl_preview") else {
            return;
        };
        let mut failures = Vec::new();
        for (model, kind) in OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::HaloReach);
            options.no_prt = true;
            options.dropped = vec!["reach.lights".to_owned(), "reach.cheap_lights".to_owned()];
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            let mut shaders = ReachShaders::new(&source);
            let built = match reach_object_scene(&source, frame, &mut shaders, DepthConvention::GlFixup) {
                Ok(built) => built,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            for note in &built.notes {
                eprintln!("NOTE {model}: {note}");
            }
            eprintln!(
                "NOTE {model}: {} materials, {} parts, {} screen effects",
                built.materials.len(),
                built.scene.meshes[0].desc.parts.len(),
                frame.preview.gen3.screen_effects.len()
            );
            let screen = Gen3ScreenSettings::default();
            built.bake(frame, SHOT_SIZE, &screen);
            let background = frame.background;
            let view = View::of_orbit(&frame.camera, SHOT_SIZE);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            built.register(&mut caches.shaders);
            let composite = caches.shaders.register(reach_composite_stage(&ReachCompositeSettings::from_screen(&screen)));
            let desc = reach_object_frame(composite, background);
            let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built.scene, &view);
            let gl = golden_pixels("reach_objects", &shot, &options, &ours);
            eprintln!(
                "NOTE {model}: {} draws, {} waiting, {} failed, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
                stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.errors
            );
            let background_bytes = background.map(|channel| (channel * 255.0).round() as u8);
            let whole = compare(&gl, &ours, TOLERANCE);
            let (union, matched) = drawn_match(&gl, &ours, background_bytes);
            let drawn = matched as f64 / union.max(1) as f64;
            eprintln!(
                "NOTE {model}: {} of {} pixels within {TOLERANCE}, largest {:.4}; drawn: {matched} of {union} ({:.2}%)",
                whole.pixels - whole.differing,
                whole.pixels,
                whole.max,
                100.0 * drawn
            );
            let mut turned = frame.clone();
            turned.camera.yaw += 0.3;
            built.bake(&turned, SHOT_SIZE, &screen);
            let (control, _) = draw_scene(gpu, &mut caches, &desc, &built.scene, &View::of_orbit(&turned.camera, SHOT_SIZE));
            built.bake(frame, SHOT_SIZE, &screen);
            let (control_union, control_matched) = drawn_match(&gl, &control, background_bytes);
            let control_drawn = control_matched as f64 / control_union.max(1) as f64;
            eprintln!("NOTE {model}: control (turned 0.3 rad) drawn match {:.2}%", 100.0 * control_drawn);
            if stats.draws > 0 && drawn < DRAWN_MATCH {
                breakdown(model, &built, frame, gpu, &mut caches, &desc, &view, &gl, &ours);
            }
            if stats.draws == 0 {
                failures.push(format!("{model}: the wgpu picture drew nothing"));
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
