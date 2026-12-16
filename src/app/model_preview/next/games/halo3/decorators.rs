//! Halo 3's decorators: E-G's bake (groups per cluster, 16-byte instances,
//! lit RGBE colours; `decorator_bake.rs`) drawn as the albedo stage's first
//! draw with the decorator explicit shaders. Package B-8. Source: 2-h3 §5.4
//! (`c_structure_renderer::render_decorators`, MCC `0x18027F8B4`).
//!
//! # The draw
//!
//! | Item | Rule |
//! |---|---|
//! | Shader | `render shader` 0..5 → explicit 47 `decorator_default`, 70 `no_wind`, 71 `static`, 72 `sun`, 73 `wavy`, 82 `shaded` (G table `0x180802F68`) |
//! | State | depth written; stencil mode `decorators`: always, replace, reference 32, write mask 32; no culling if two sided, else back faces; opaque; the PS clips `alpha·fade − 0.3` |
//! | Streams | the render model's decorator vertices with compression × 2 (the quaternion carries `√(scale/2)`; bound as `Position_Compression_Scale`, the macro's target: [`group_constants`]); the group's instances |
//! | Group constants | `instance_compression_offset/scale` = the group's bounds min and scale; `instance_data.x` = subpart 0's index count |
//! | Set constants | `LOD_constants = (0.7/(start − end), 1 − start·x)` with `start, end = S·fade`, `S = T / fov · res` ([`decorator_distance_scale`]): `T` the throttle's `decorator fade dist scale` after MCC's video setting (tags 1, × 3 twice clamped to 8 at the default and highest setting: 8), `fov` the camera's `rasterizer_camera_get_fov_scale` (0.785 · observer hfov / 70°), `res = max(w/1280, h/720)` (MCC's `decorator_res_scaled`); `wave_flow`; PS `contrast` |
//! | Cull | a group whose sphere centre is past `(1 − early cull)(S·end + radius)` from the eye, or outside the visible region |
//! | Sun | per cluster, its sky's sun (`sun_direction`, `sun_color`) |
//!
//! # Drawn here as
//!
//! The renderer has one vertex stream, so each group is expanded on the CPU:
//! every instance repeats its mesh's triangles (the subpart's strip as a
//! list, `extract_decorator_subparts`), each vertex carrying the instance's
//! 16 bytes as the PC shader reads them (`TEXCOORD1` the four position
//! words, the mesh byte and motion byte in `w`; `TEXCOORD2` the
//! quaternion, `TEXCOORD3` the colour, both bytes normalised). The shader's
//! `uint4 instance_position_int` is fed as four floats holding the words'
//! values: the translator declares every vertex input a float unless the
//! caller names it an integer (`gen3`'s `compile_for` does not pass
//! integer inputs through), and the shader's first use of it is
//! `float4 instance_position = instance_position_int`, which a float of a
//! 16-bit word reproduces exactly. The model's
//! vertices are already decompressed, so the vertex compression is
//! `(×2, +0)` and the texture compression the identity. One mesh and one
//! material per group (its constants differ), placed in its cluster; the
//! cull distance is the group's fade. Groups past [`DECORATOR_BYTES_LIMIT`]
//! are left out and counted.
//!
//! The decorator stage sets the stencil reference 32 its passes replace
//! with; the decal stages keep reference 0 and test "bit 32 clear"
//! (`decals.rs`). Each group's block is written per draw from the draw's
//! view (`transparents::ExplicitMaterial`).
//!
//! # Wind
//!
//! `render_decorators` (Ares `0x1806901A0`) takes the wind of the camera's
//! BSP (`get_wind_definition`: the scenario's `structure bsps[i].wind`, the
//! globals' `default wind settings` only outside every BSP; a BSP without
//! one updates nothing, so the constants hold, zero from the start), steps
//! it by the frame time (`s_wind_definition::update`, MCC `0x1806008F8`,
//! [`WindRule::Halo3`](crate::app::model_preview::next::games::halo4::decorators::WindRule):
//! the scroll moves along the wind, `dt` unclamped) and binds `wind_data`,
//! `wind_data2` and the gust noise (else `rasterizer_globals` default
//! bitmap 10) for every set (`setup_wind_constants`). Here the step follows
//! the scene clock, which Animate off holds; `wind_data2.w` (the wind's
//! time) is also what `decorator_wavy` waves by, so without a wind those
//! stand still too, as in the game. The decorator shaders read no other
//! wind: game-simulated disturbances (vehicles, explosions) do not reach
//! decorators and are not modelled.

use std::sync::Arc;

use blam_sim::decorators::decorator_bake::{BspDecorators, DecoratorBakeInputs, DecoratorGroup, DecoratorGroups, DecoratorSetInput};
use blam_sim::tag_files::{BackendTags, TagRef};
use blam_tags::render_model::{DecoratorSubpartGeometry, extract_decorator_subparts};

use blam_sim::render::render_view::View;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::rasterizer_states::StencilKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_sim::visibility::visibility_collection::DistanceFade;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render::render_mesh::VertexFormat;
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
use blam_render::render::render_scene::Scene;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render::render_stages::DrawOrder;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageDesc;
use blam_render::render::render_stages::StageKind;

use super::level_frame::Halo3LevelState;
use crate::app::model_preview::next::games::halo4::decorators::H4DecoratorWind;
use super::shaders::{Halo3Decorator, Halo3Explicit, Halo3Shaders};
use super::transparents::{ExplicitMaterial, FrameSlot, Layer, LayerMaterials, LayerOutput, LayerStage, LayerTargets, attribute, pick_kind, push_f32s};

/// The decorators' stage entry.
pub const DECORATOR_ENTRY: EntryName = EntryName("halo3_decorator");

/// The most vertex bytes the expanded groups may take.
pub const DECORATOR_BYTES_LIMIT: u64 = 768 << 20;

/// Bytes per expanded decorator vertex.
pub const DECORATOR_VERTEX_BYTES: u32 = 56;

/// The PC decorator vertex (`decorators_hlsl` `default_vs`): `POSITION`
/// (read as `float4`), `TEXCOORD0`, `NORMAL`, then the instance's
/// `uint4 instance_position_int : TEXCOORD1` (as four floats of the
/// words' values; module docs), quaternion `TEXCOORD2` and colour
/// `TEXCOORD3`.
#[cfg(test)]
pub fn decorator_layout() -> VertexLayout {
    decorator_layout_for(false)
}

/// [`decorator_layout`] for Halo 3 or, `odst`, ODST: ODST packs the
/// quaternion as signed bytes (`decorator_runtime_placement_pack`
/// `0x140502CA0`, `c·√s·127/√2`) and declares `TEXCOORD2` as
/// `DXGI_FORMAT_R8G8B8A8_SNORM` (31; `atlas_tag_test`'s decorator instance
/// elements at `0x14196B4E0`: `TEXCOORD1` R16G16B16A16_UINT, `TEXCOORD2`
/// R8G8B8A8_SNORM, `TEXCOORD3` R8G8B8A8_UNORM), so the shader's quaternion
/// carries `√(s/2)`. Read as unsigned bytes, every negative component
/// became a large positive one: decorators spun and grew.
pub fn decorator_layout_for(odst: bool) -> VertexLayout {
    VertexLayout {
        stride: DECORATOR_VERTEX_BYTES,
        attributes: vec![
            attribute("POSITION0", VertexFormat::Float32x3, 0),
            attribute("TEXCOORD0", VertexFormat::Float32x2, 12),
            attribute("NORMAL0", VertexFormat::Float32x3, 20),
            attribute("TEXCOORD1", VertexFormat::Float32x4, 32),
            attribute("TEXCOORD2", if odst { VertexFormat::Snorm8x4 } else { VertexFormat::Unorm8x4 }, 48),
            attribute("TEXCOORD3", VertexFormat::Unorm8x4, 52),
        ],
    }
}

/// The explicit shader of a set's `render shader`.
pub fn decorator_shader(render_shader: u8) -> Halo3Decorator {
    match render_shader {
        1 => Halo3Decorator::NoWind,
        2 => Halo3Decorator::Static,
        3 => Halo3Decorator::Sun,
        4 => Halo3Decorator::Wavy,
        5 => Halo3Decorator::Shaded,
        _ => Halo3Decorator::Default,
    }
}

/// What the draw reads of a set beyond E-G's definition: its model's
/// geometry, its texture, and the wave and contrast fields.
#[derive(Debug, Clone)]
pub struct DecoratorSetModel {
    pub geometry: DecoratorSubpartGeometry,
    pub texture: Option<String>,
    /// `wavelength X`, `wavelength Y`, `wave speed`, `wave frequency`.
    pub wave: [f32; 4],
    /// `shaded dark`, `shaded bright`.
    pub contrast: [f32; 2],
    /// `translucency A, B, C`, `translucency` (unused by the shipped HLSL).
    pub translucency: [f32; 4],
}

/// Each scenario decorator set's model, by its index in
/// [`DecoratorBakeInputs::sets`].
#[derive(Debug, Clone, Default)]
pub struct DecoratorModels {
    pub sets: Vec<Option<DecoratorSetModel>>,
    pub warnings: Vec<String>,
}

/// Read each set's tag and render model.
pub fn decorator_models_load(p: &BackendTags, inputs: &DecoratorBakeInputs) -> DecoratorModels {
    let mut out = DecoratorModels::default();
    for set in &inputs.sets {
        let model = set_model(p, set, &mut out.warnings);
        out.sets.push(model);
    }
    out
}

fn set_model(p: &BackendTags, set: &DecoratorSetInput, warnings: &mut Vec<String>) -> Option<DecoratorSetModel> {
    let reference = set.set.as_ref()?;
    let tag = p.read_tag(&reference.group, &reference.path).map_err(|e| warnings.push(format!("{}: {e:?}", reference.path))).ok()?;
    let root = tag.root();
    let real = |name: &str| root.read_real(name).unwrap_or(0.0);
    let texture = root.read_tag_ref_path("texture").filter(|p| !p.is_empty());
    let wave = [real("wavelength X"), real("wavelength Y"), real("wave speed"), real("wave frequency")];
    let contrast = [real("shaded dark"), real("shaded bright")];
    let translucency = [real("translucency A"), real("translucency B"), real("translucency C"), real("translucency")];
    let model: &TagRef = set.definition.as_ref()?.render_model.as_ref()?;
    let model_tag = p.read_tag(&model.group, &model.path).map_err(|e| warnings.push(format!("{}: {e:?}", model.path))).ok()?;
    let Some(geometry) = extract_decorator_subparts(&model_tag) else {
        warnings.push(format!("{}: no decorator geometry", model.path));
        return None;
    };
    Some(DecoratorSetModel { geometry, texture, wave, contrast, translucency })
}

/// The throttle's `decorator fade dist scale` as the tags give it: element
/// 0 (one player) of the scenario's `performance throttles`, else of
/// `globals\default.performance_throttles` (`update_current_performance_throttles`).
/// It is 1 in every Halo 3 MCC throttle tag (the kit's 22, checked).
pub const DECORATOR_TAG_THROTTLE: f32 = 1.0;

/// MCC's video quality setting that scales the decorator throttle (the
/// second byte of the settings word at `0x182D3A24C`; it also scales the
/// instance and object fades and the object LOD). 2, MCC's default
/// (`sub_180006BB0` writes `0x02020202`) and its highest.
pub const MCC_DECORATOR_QUALITY: u8 = 2;

/// The current throttle's `decorator_fade_distance_scale` after MCC's
/// `performance_throttles_apply_video_settings_mcc` (`0x1800D864A`):
/// `f` = 0.5, 1 or 3 for setting 0, 1 or 2, applied twice, each time
/// clamped to [0, 8]. The tags' 1 at setting 2 is 8.
#[allow(clippy::manual_clamp, reason = "max then min sends NaN to the lower bound; clamp would keep it NaN")]
pub fn mcc_decorator_throttle(tag: f32, setting: u8) -> f32 {
    let f = match setting {
        0 => 0.5,
        2 => 3.0,
        _ => 1.0,
    };
    let once = (tag * f).max(0.0).min(8.0);
    (once * f).max(0.0).min(8.0)
}

/// The camera's `k_single_wide_fov_scale`: the rendered vertical field of
/// view and the camera's `field_of_view_scale` are the observer's times
/// this (MCC `0x1802A628C`, Ares `render_cameras.cpp:152`).
pub const SINGLE_WIDE_FOV_SCALE: f32 = 0.785;

/// `rasterizer_camera_get_fov_scale` (MCC `0x180279E8C`) for a whole-screen
/// view: `field_of_view_scale = 0.785 · observer hfov / 70°`
/// (`observer_result_compute_parameters`, MCC `0x1801815F4`), the
/// observer's vertical field of view being the view's over 0.785 and its
/// horizontal one that at the observer's aspect, MCC Sapien's constant 4/3
/// (`camera::game_fov`), not the view's; at least 0.001.
pub fn camera_fov_scale(view: &View) -> f32 {
    use blam_sim::render::render_cameras::observer_fov_scale;
    let py = view.projection[1][1].abs();
    if py.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return 1.0;
    }
    let vfov = (2.0 * (1.0 / py).atan()).min((std::f32::consts::PI - 1e-3) * SINGLE_WIDE_FOV_SCALE);
    (SINGLE_WIDE_FOV_SCALE * observer_fov_scale(vfov, (70f32).to_radians())).max(0.001)
}

/// What `render_decorators` (MCC `0x18027F8B4`) multiplies a set's start
/// and end fade by for `view`: the throttle over the camera's fov scale,
/// times MCC's resolution scale `max(w/1280, h/720)` (`decorator_res_scaled`).
pub fn decorator_distance_scale(view: &View) -> f32 {
    let res = (view.size[0] as f32 / 1280.0).max(view.size[1] as f32 / 720.0);
    mcc_decorator_throttle(DECORATOR_TAG_THROTTLE, MCC_DECORATOR_QUALITY) / camera_fov_scale(view) * res
}

/// ODST's decorator throttle over Halo 3's: the tags' 1 (atlas_tag_test's
/// `performance_throttles_update` `0x14092DB30` calls the video-settings
/// scale `sub_140345B10` only when `sub_14014E0F0`, which returns 0,
/// agrees; the user: ODST follows atlas_tag_test) over MCC Halo 3's 8.
/// [`decorator_distance_scale`] carries Halo 3's throttle, so ODST's start
/// and end fades are multiplied by this (the same products).
pub fn odst_fade_ratio() -> f32 {
    DECORATOR_TAG_THROTTLE / mcc_decorator_throttle(DECORATOR_TAG_THROTTLE, MCC_DECORATOR_QUALITY)
}

/// The distance from the eye past which `render_decorators` skips a group
/// whose sphere has `radius`: `(1 − early cull)(scaled end + radius)`.
pub fn decorator_cull_distance(view: &View, end_fade: f32, radius: f32, early_cull: f32) -> f32 {
    (1.0 - early_cull) * (decorator_distance_scale(view) * end_fade + radius)
}

/// `LOD_constants` for fades `start`/`end` scaled by `scale`
/// ([`decorator_distance_scale`]): `(0.7/(start − end), 1 − start·x)`.
pub fn lod_constants(start_fade: f32, end_fade: f32, scale: f32) -> [f32; 4] {
    let (start, end) = (scale * start_fade, scale * end_fade);
    let x = 0.7 / (start - end).min(-1e-4);
    [x, 1.0 - start * x, 0.0, 0.0]
}

/// A group's constants by the names of the translated decorator block's
/// members. `decorators.hlsl` names three through macros
/// (`#define vertex_compression_scale Position_Compression_Scale`,
/// `vertex_compression_offset` → `Position_Compression_Offset`,
/// `texture_compression` → `UV_Compression_Scale_Offset`), so the block
/// carries the macros' targets: a value held under the macro name binds
/// nothing, and the level's default `Position_Compression_Scale` (1) drew
/// every decorator at half its size (the quaternion carries `√(scale/2)`,
/// "max scale of 2.0 is built into vertex compression"), a rope coil a
/// thin trace sunk into the floor it lies on.
pub fn group_constants(group: &DecoratorGroup, index_count: f32, model: &DecoratorSetModel, sun: ([f32; 3], [f32; 3])) -> Vec<(&'static str, Vec<f32>)> {
    let [ox, oy, oz] = group.bounds_min;
    let [sx, sy, sz] = group.bounds_scale;
    let (sun_direction, sun_color) = sun;
    vec![
        ("instance_compression_offset", vec![ox, oy, oz, 0.0]),
        ("instance_compression_scale", vec![sx, sy, sz, 0.0]),
        ("instance_data", vec![index_count, 0.0, 0.0, 0.0]),
        ("translucency", model.translucency.to_vec()),
        ("wave_flow", model.wave.to_vec()),
        ("contrast", vec![model.contrast[0], model.contrast[1], 0.0]),
        ("sun_direction", sun_direction.to_vec()),
        ("sun_color", sun_color.to_vec()),
        ("Position_Compression_Scale", vec![2.0, 2.0, 2.0, 0.0]),
        ("Position_Compression_Offset", vec![0.0; 4]),
        ("UV_Compression_Scale_Offset", vec![1.0, 1.0, 0.0, 0.0]),
        // `v_simple_light_count` and `v_simple_lights`: the view's simple
        // lights, per draw (`halo3_global`; `render_albedo` submits the
        // view's draw list before `render_decorators`).
        // `wind_data`, `wind_data2`: the level's wind, per draw
        // (`ExplicitMaterial::wind`, module doc "Wind").
    ]
}

/// A group's vertices: every instance's mesh triangles, each vertex with the
/// instance's 16 bytes (its four position words widened to floats). `None`
/// when an instance names a mesh the model lacks.
pub fn expand_group(group: &DecoratorGroup, buffer: &[u8], geometry: &DecoratorSubpartGeometry) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    for i in 0..usize::from(group.count) {
        let at = usize::try_from(group.byte_offset).ok()? + 16 * i;
        let instance: [u8; 16] = buffer.get(at..at + 16)?.try_into().ok()?;
        let triangles = geometry.subpart_indices.get(usize::from(instance[7]))?;
        for &index in triangles {
            let v = geometry.vertices.get(index as usize)?;
            push_f32s(&mut bytes, &[v.position.x, v.position.y, v.position.z, v.texcoord.x, v.texcoord.y, v.normal.i, v.normal.j, v.normal.k]);
            bytes.extend_from_slice(&instance_words(&instance));
            bytes.extend_from_slice(&instance[8..16]);
        }
    }
    Some(bytes)
}

/// An instance's four position words (`uint16`, little-endian) as the
/// floats `TEXCOORD1` feeds.
pub fn instance_words(instance: &[u8; 16]) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (word, slot) in instance[..8].as_chunks::<2>().0.iter().zip(out.as_chunks_mut::<4>().0.iter_mut()) {
        slot.copy_from_slice(&f32::from(u16::from_le_bytes([word[0], word[1]])).to_le_bytes());
    }
    out
}

/// The state decorators draw in (module table).
pub fn decorator_state(two_sided: bool) -> PassState {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Always,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Replace,
    };
    PassState {
        depth_write: true,
        cull: if two_sided { CullKey::NONE } else { CullKey::BACK },
        stencil: StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 0xFF, write_mask: 32 }),
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    }
}

/// The albedo stage's first draw.
pub fn decorator_stage(targets: &LayerTargets) -> LayerStage {
    LayerStage {
        slot: FrameSlot::AlbedoFirst,
        stage: StageDesc {
            name: "halo3 decorators",
            kind: StageKind::Draw,
            targets: targets.set(&targets.albedo),
            clear: None,
            select: Select { tags: DrawableTags::DECORATOR, pass: PassFilter::All },
            entry: DECORATOR_ENTRY,
            order: DrawOrder::StateSorted,
            state_override: None,
            // Stencil mode `decorators` replaces with 32 (2-h3 §5.4).
            stencil_reference: 32,
            depth_read_only: false,
            view: None,
            blend_constant: None,
            scissor: None,
        },
    }
}

/// What [`halo3_decorators`] added: its output and one material per set
/// drawn (each group's material shares its pass and stages).
pub struct DecoratorLayer {
    pub output: LayerOutput,
    pub templates: Vec<Arc<ExplicitMaterial>>,
}

/// [`halo3_decorators`] as a layer for the level frame. Every group's
/// material writes its block per draw (the view's globals from `level`, its
/// LOD constants at the draw's view size), so nothing is pushed per frame.
#[allow(clippy::too_many_arguments)]
pub fn halo3_decorators_layer(
    groups: &DecoratorGroups,
    inputs: &DecoratorBakeInputs,
    models: &DecoratorModels,
    shaders: &mut Halo3Shaders,
    materials: &mut dyn LayerMaterials,
    targets: &LayerTargets,
    level: &Option<Arc<Halo3LevelState>>,
    sun: &dyn Fn(u8, u16) -> Option<([f32; 3], [f32; 3])>,
    odst: bool,
    wind: Option<&Arc<H4DecoratorWind>>,
) -> Layer {
    let mut scene = Scene::default();
    let decorators = halo3_decorators(&mut scene, groups, inputs, models, shaders, materials, targets, level, sun, odst, wind);
    let stages = decorators.templates.iter().flat_map(|t| t.stages.iter().cloned()).collect();
    Layer::from_output("halo3 decorators", scene, decorators.output, stages)
}

/// `render_decorators`' sun before any cluster binds one, `(direction,
/// colour)`: (0, 0, 1), white (halo3.dll `xmmword_180847B30` / `B50`;
/// atlas_tag_test `0x141488EB0` / `EE0`, written at the top of each
/// frame's decorators).
pub const FRAME_START_SUN: ([f32; 3], [f32; 3]) = ([0.0, 0.0, 1.0], [1.0; 3]);

/// `get_sun_constants_from_sky`'s sun for a sky index that names no sky
/// with `sky lights` (out of range, no scenery, model or render model, or
/// an empty block), `(direction, colour)`: white, (0, 0, −1) (halo3.dll
/// `get_sun_constants_from_sky`; atlas_tag_test `0x140655450`).
pub const NO_SKY_LIGHT_SUN: ([f32; 3], [f32; 3]) = ([0.0, 0.0, -1.0], [1.0; 3]);

/// The decorators' sun for a cluster, `(direction, colour)`, as
/// `render_decorators` binds it (halo3.dll `0x18027F8B4`, atlas_tag_test
/// `0x14093F690`): `sky` is the cluster's zone-set visible sky index
/// (`scenario_zone_set_structure_bsp_cluster_visible_sky_index_get`,
/// atlas_tag_test `0x1404EB300`: the zone set's `visible sky indices`),
/// `skies` each scenario sky's light ([`sky_lights`](blam_sim::sky_atm::atmosphere::sky_lights), its sun
/// stored `(intensity, direction)`). The sky's last `sky lights` element
/// gives the direction and `intensity × solid angle × 0.2` the colour;
/// a sky without one [`NO_SKY_LIGHT_SUN`]. `None` for a cluster with no
/// visible sky (−1): the game binds nothing there, keeping the sun last
/// bound (the caller takes [`FRAME_START_SUN`]).
pub fn decorator_sun(sky: Option<i16>, skies: &[blam_sim::sky_atm::atmosphere::SkyLight]) -> Option<([f32; 3], [f32; 3])> {
    let sky = usize::try_from(sky?).ok()?;
    Some(skies.get(sky).and_then(|s| s.sun).map_or(NO_SKY_LIGHT_SUN, |(intensity, direction)| (direction, intensity)))
}

/// Add every active BSP's decorator groups to `scene`. `sun` gives a
/// cluster's sun direction and colour ([`decorator_sun`]), `None` where
/// the cluster binds none ([`FRAME_START_SUN`] is drawn).
#[allow(clippy::too_many_arguments)]
pub fn halo3_decorators(
    scene: &mut Scene,
    groups: &DecoratorGroups,
    inputs: &DecoratorBakeInputs,
    models: &DecoratorModels,
    shaders: &mut Halo3Shaders,
    materials: &mut dyn LayerMaterials,
    targets: &LayerTargets,
    level: &Option<Arc<Halo3LevelState>>,
    sun: &dyn Fn(u8, u16) -> Option<([f32; 3], [f32; 3])>,
    odst: bool,
    wind: Option<&Arc<H4DecoratorWind>>,
) -> DecoratorLayer {
    let mut layer = DecoratorLayer { output: LayerOutput::default(), templates: Vec::new() };
    let layout = decorator_layout_for(odst);
    let layout_id = layout.id();
    // Per scenario set: its template material (or why there is none).
    let mut templates: Vec<Option<Option<Arc<ExplicitMaterial>>>> = vec![None; inputs.sets.len()];
    let (mut over_budget, mut bad_groups, mut no_model) = (0usize, 0usize, 0usize);
    for bsp in &groups.bsps {
        let BspDecorators { bsp: bsp_index, sets, buffers, clusters, .. } = bsp;
        for (cluster, cluster_groups) in clusters.iter().enumerate() {
            for group in cluster_groups {
                let Some(&scenario_set) = sets.get(usize::from(group.set)) else {
                    bad_groups += 1;
                    continue;
                };
                let (Some(definition), Some(Some(model))) = (inputs.sets.get(scenario_set).and_then(|s| s.definition.as_ref()), models.sets.get(scenario_set)) else {
                    no_model += 1;
                    continue;
                };
                let template = templates[scenario_set].get_or_insert_with(|| {
                    let shader = Halo3Explicit::Decorator(decorator_shader(definition.render_shader));
                    match ExplicitMaterial::explicit(shaders, shader, layout_id, decorator_state(definition.two_sided), DECORATOR_ENTRY, SortLayer::NORMAL) {
                        Ok(mut material) => {
                            let bilinear = SamplerState { filter: Filter::Bilinear, ..SamplerState::wrap() };
                            material.textures = material
                                .texture_names()
                                .iter()
                                .map(|name| {
                                    // `LOCAL_SAMPLER_2D(diffuse_texture, 0)`: `LocalTexture_diffuse_texture`.
                                    let found = if super::transparents::explicit_sampler_name(name) == "diffuse_texture" { model.texture.as_deref().and_then(|t| materials.bitmap(t, bilinear)) } else { materials.frame_texture(name) };
                                    found.unwrap_or_else(|| super::transparents::missing_texture(name))
                                })
                                .collect();
                            material.globals.clone_from(level);
                            material.wind = wind.cloned();
                            let material = Arc::new(material);
                            layer.templates.push(material.clone());
                            Some(material)
                        }
                        Err(error) => {
                            layer.output.notes.push(format!("decorators: set {scenario_set}: {error}"));
                            None
                        }
                    }
                });
                let Some(template) = template.clone() else { continue };
                let Some(bytes) = buffers.get(usize::from(group.buffer)).and_then(|buffer| expand_group(group, buffer, &model.geometry)) else {
                    bad_groups += 1;
                    continue;
                };
                if layer.output.bytes + bytes.len() as u64 > DECORATOR_BYTES_LIMIT {
                    over_budget += 1;
                    continue;
                }
                let mut material = ExplicitMaterial::sharing(&template);
                // ODST draws at the tag's throttle (atlas_tag_test never
                // runs the video-settings scale), Halo 3 at MCC's 8: the
                // view's scale `S` carries Halo 3's, so ODST's fades are
                // taken in by the ratio ([`odst_fade_ratio`]).
                let k = if odst { odst_fade_ratio() } else { 1.0 };
                material.lod = Some((definition.start_fade * k, definition.end_fade * k));
                let material = Arc::new(material);
                let n = model.geometry.subpart_indices.first().map_or(0, Vec::len) as f32;
                let sun = sun(*bsp_index, cluster as u16).unwrap_or(FRAME_START_SUN);
                let values = group_constants(group, n, model, sun);
                let values: Vec<(&str, &[f32])> = values.iter().map(|(name, value)| (*name, value.as_slice())).collect();
                material.set_values(&values);
                let material_id = MaterialId(scene.materials.len() as u32);
                scene.materials.push(MaterialEntry { passes: material });
                let count = (bytes.len() / DECORATOR_VERTEX_BYTES as usize) as u32;
                layer.output.bytes += bytes.len() as u64 + u64::from(count) * 4;
                let c = group.center;
                let r = group.radius;
                let mesh = MeshId(scene.meshes.len() as u32);
                scene.meshes.push(MeshEntry {
                    desc: MeshDesc {
                        layout: layout.clone(),
                        vertices: Arc::from(bytes),
                        indices: Arc::from((0..count).collect::<Vec<u32>>()),
                        parts: vec![MeshPart { index_start: 0, index_count: count, material: material_id, kind: PartKind::Opaque, sort: None }],
                        streams: Vec::new(),
                        bounds: Aabb { min: [c[0] - r, c[1] - r, c[2] - r], max: [c[0] + r, c[1] + r, c[2] + r] },
                    },
                });
                // Culled past `(1 − early cull)(scaled end + radius)`, per view.
                let cull = DistanceFade::Halo3Decorator { end: definition.end_fade * k, radius: r, early_cull: definition.early_cull };
                scene.instances.push(Instance {
                    mesh,
                    transform: IDENTITY_TRANSFORM,
                    lighting: InstanceLighting::None,
                    cubemap: None,
                    fade: FadeRange { distance: Some(cull), ..FadeRange::default() },
                    cluster: Some((*bsp_index, cluster as u16)),
                    tags: DrawableTags::DECORATOR,
                    pick: PickId::new(pick_kind::DECORATOR, layer.output.instances as u32),
                });
                layer.output.meshes += 1;
                layer.output.instances += 1;
            }
        }
    }
    for (count, why) in [
        (over_budget, "groups past the byte limit"),
        (bad_groups, "groups naming a set, buffer or mesh that is not there"),
        (no_model, "groups of a set without a definition or model"),
    ] {
        if count > 0 {
            layer.output.notes.push(format!("decorators: {count} {why}"));
        }
    }
    if layer.output.instances > 0 {
        layer.output.stages.push(decorator_stage(targets));
    }
    layer
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::decorators::decorator_bake::{decode_position, decode_scale, encode_instance};
    use blam_tags::math::{RealPoint2d, RealPoint3d, RealQuaternion, RealVector3d};
    use blam_tags::render_model::RenderVertex;

    fn geometry() -> DecoratorSubpartGeometry {
        let v = |x: f32, z: f32| RenderVertex {
            position: RealPoint3d { x, y: 0.0, z },
            texcoord: RealPoint2d { x, y: z },
            normal: RealVector3d { i: 0.0, j: -1.0, k: 0.0 },
            tangent: RealVector3d::default(),
            binormal: RealVector3d::default(),
            node_indices: [0; 4],
            node_weights: [0.0; 4],
            lightmap_texcoord: RealPoint2d::default(),
            vert_color: RealVector3d::default(),
            texcoord1: blam_tags::math::RealPoint2d::ZERO,
        };
        // Mesh 0: one triangle; mesh 1: two.
        DecoratorSubpartGeometry { vertices: vec![v(0.0, 0.0), v(1.0, 0.0), v(0.0, 1.0), v(1.0, 1.0)], subpart_indices: vec![vec![0, 1, 2], vec![0, 1, 2, 2, 1, 3]] }
    }

    /// Each instance repeats its own mesh's triangles, and every vertex
    /// carries the instance's 16 bytes; the shader's decode of them (E-G's
    /// `decode_position`, `decode_scale`, the mesh byte as `w / 256`) gives
    /// back the instance; an instance naming a mesh the model lacks spoils
    /// the group.
    #[test]
    fn a_group_expands_to_its_instances_meshes() {
        let group = DecoratorGroup { count: 2, byte_offset: 16, bounds_min: [10.0, 20.0, 30.0], bounds_scale: [0.01; 3], ..Default::default() };
        let q = RealQuaternion { i: 0.0, j: 0.0, k: 0.0, w: 1.0 };
        let a = encode_instance([11.0, 21.0, 31.0], group.bounds_min, group.bounds_scale, 40, 1, q, 1.5, [0.5; 3], 7);
        let b = encode_instance([12.0, 22.0, 32.0], group.bounds_min, group.bounds_scale, 0, 0, q, 0.5, [0.25; 3], 0);
        let mut buffer = vec![0xEE; 16];
        buffer.extend_from_slice(&a);
        buffer.extend_from_slice(&b);
        let bytes = expand_group(&group, &buffer, &geometry()).unwrap();
        let stride = DECORATOR_VERTEX_BYTES as usize;
        assert_eq!(bytes.len(), (6 + 3) * stride, "mesh 1's six corners, then mesh 0's three");
        // The instance back from a vertex: the four floats as `uint16`
        // words (each a whole number below 65536), then the eight bytes.
        let instance_of = |vertex: usize| -> [u8; 16] {
            let at = vertex * stride;
            let mut out = [0u8; 16];
            for k in 0..4 {
                let f = f32::from_le_bytes(bytes[at + 32 + 4 * k..at + 36 + 4 * k].try_into().unwrap());
                assert!(f.fract() == 0.0 && (0.0..65536.0).contains(&f), "{f}");
                out[2 * k..2 * k + 2].copy_from_slice(&(f as u16).to_le_bytes());
            }
            out[8..].copy_from_slice(&bytes[at + 48..at + 56]);
            out
        };
        assert_eq!(instance_of(0), a);
        assert_eq!(instance_of(5), a);
        assert_eq!(instance_of(6), b);
        let p = decode_position(&instance_of(0), &group);
        assert!((p[0] - 11.0).abs() < 0.011 && (p[2] - 31.0).abs() < 0.011, "{p:?}");
        assert!((decode_scale(&instance_of(0)) - 1.5).abs() < 0.03);
        let w = u16::from_le_bytes([instance_of(0)[6], instance_of(0)[7]]);
        assert_eq!((f32::from(w) / 256.0).floor(), 1.0, "the mesh byte is w's integer part");
        // The fourth corner of mesh 1 is vertex 3: (1, 0, 1).
        let x = f32::from_le_bytes(bytes[5 * stride..5 * stride + 4].try_into().unwrap());
        let z = f32::from_le_bytes(bytes[5 * stride + 8..5 * stride + 12].try_into().unwrap());
        assert_eq!((x, z), (1.0, 1.0));
        let mut broken = buffer.clone();
        broken[16 + 7] = 9;
        assert!(expand_group(&group, &broken, &geometry()).is_none(), "mesh 9 is not in the model");
        let short = DecoratorGroup { count: 3, ..group };
        assert!(expand_group(&short, &buffer, &geometry()).is_none(), "an instance past the buffer");
    }

    /// ODST's quaternion bytes are signed (`odst_encode_instance`, the
    /// game's `0x140502CA0`) and its declaration reads them `SNORM`: read
    /// so, an instance at scale 1.5 turned by a quaternion with negative
    /// components gives back `|q|² = s/2` and its rotation's signs. The
    /// control: the same bytes through Halo 3's `UNORM` reading (what ODST
    /// drew with before) turn the negative component positive.
    #[test]
    fn odst_reads_its_signed_quaternion_bytes() {
        use blam_sim::decorators::decorator_build_odst::odst_encode_instance;
        use blam_tags::math::RealQuaternion;
        let odst = decorator_layout_for(true);
        let halo3 = decorator_layout_for(false);
        let format = |l: &VertexLayout| l.attributes.iter().find(|a| a.offset == 48).unwrap().format;
        assert_eq!(format(&odst), VertexFormat::Snorm8x4);
        assert_eq!(format(&halo3), VertexFormat::Unorm8x4, "Halo 3 keeps its reading");
        assert_eq!(odst.stride, halo3.stride);
        // A turn of −100° about (−0.6, 0.0, 0.8), w > 0.
        let (h, axis) = ((-100.0f32).to_radians() / 2.0, [-0.6f32, 0.0, 0.8]);
        let q = RealQuaternion { i: axis[0] * h.sin(), j: axis[1] * h.sin(), k: axis[2] * h.sin(), w: h.cos() };
        let scale = 1.5;
        let bytes = odst_encode_instance([0.0; 3], [0.0; 3], [1.0; 3], 0, 0, q, scale, [1.0; 3], 0);
        // wgpu's Snorm8: max(b / 127, −1); Unorm8: b / 255.
        let snorm: Vec<f32> = bytes[8..12].iter().map(|&b| (f32::from(b as i8) / 127.0).max(-1.0)).collect();
        let unorm: Vec<f32> = bytes[8..12].iter().map(|&b| f32::from(b) / 255.0).collect();
        let norm2 = |v: &[f32]| v.iter().map(|c| c * c).sum::<f32>();
        let want = [q.i, q.j, q.k, q.w].map(|c| c * (scale / 2.0f32).sqrt());
        assert!((norm2(&snorm) - scale / 2.0).abs() < 0.03, "|q|² = s/2: {snorm:?}");
        for (got, want) in snorm.iter().zip(want) {
            assert!((got - want).abs() < 0.03, "{snorm:?} vs {want:?}");
        }
        // The control: the unsigned reading loses the negative component
        // (k ≈ −0.61 reads ≈ +0.74), so the rotation is another one.
        assert!(want.iter().any(|&c| c < -0.3), "the case has a negative component: {want:?}");
        let worst = unorm.iter().zip(want).map(|(u, w)| (u - w).abs()).fold(0.0f32, f32::max);
        assert!(worst > 0.5, "the control: the unsigned reading is not the rotation: {unorm:?} vs {want:?}");
    }

    #[test]
    fn the_layout_reads_the_instance_as_the_pc_shader_does() {
        let layout = decorator_layout();
        let end = layout.attributes.iter().map(|a| a.offset + a.format.size()).max().unwrap();
        assert_eq!(end, DECORATOR_VERTEX_BYTES);
        let position = layout.attributes.iter().find(|a| a.offset == 32).unwrap();
        assert_eq!(position.format, VertexFormat::Float32x4, "instance_position_int, fed as floats");
        // The words keep their values (not normalised, not signed).
        let mut instance = [0u8; 16];
        instance[..8].copy_from_slice(&[0xFF, 0xFF, 0x00, 0x80, 0x01, 0x00, 0x28, 0x01]);
        let words = instance_words(&instance);
        let float = |k: usize| f32::from_le_bytes(words[4 * k..4 * k + 4].try_into().unwrap());
        assert_eq!([float(0), float(1), float(2), float(3)], [65535.0, 32768.0, 1.0, 296.0]);
    }

    /// Riverworld's decorators near the first player spawn (F8-FOLIAGE,
    /// where they drew black): the colour each instance carries
    /// (`TEXCOORD3`, the bake's RGBE, read back as the shader reads it) is
    /// light, not black, for nearly every instance; the black came from the
    /// frame, which did not copy the albedo target (where the decorators
    /// write their lit colour) into the lit target
    /// (`level_frame::albedo_copy_shader`). The control: the RGBE decode
    /// of a zero colour is black, so the check can fail.
    #[test]
    fn riverworld_decorators_carry_light_at_the_spawn() {
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::core::game::GameId;
        use blam_sim::decorators::decorator_bake::decode_rgbe;
        const SPAWN: [f32; 3] = [78.09, -56.76, 2.18];
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let scenario = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !scenario.is_file() {
            crate::core::test_kits::skip_missing_kit_file("halo3_mcc", &scenario);
            return;
        }
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\riverworld\\riverworld".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("riverworld loads");
        let decorators = &loaded.assembly.as_ref().expect("a Halo 3 assembly").decorators;
        let (mut all, mut all_lit, mut near, mut near_lit) = (0usize, 0usize, 0usize, 0usize);
        for bsp in &decorators.bsps {
            for group in bsp.clusters.iter().flatten() {
                let Some(buffer) = bsp.buffers.get(usize::from(group.buffer)) else { continue };
                let Ok(base) = usize::try_from(group.byte_offset) else { continue };
                let d = (0..3).map(|k| (group.center[k] - SPAWN[k]).powi(2)).sum::<f32>().sqrt();
                for i in 0..usize::from(group.count) {
                    let at = base + 16 * i;
                    let Some(colour) = buffer.get(at + 12..at + 16) else { continue };
                    let light = decode_rgbe([colour[0], colour[1], colour[2], colour[3]]);
                    let lit = light.iter().copied().fold(0.0f32, f32::max) > 1e-3;
                    all += 1;
                    all_lit += usize::from(lit);
                    if d < 60.0 + group.radius {
                        near += 1;
                        near_lit += usize::from(lit);
                    }
                }
            }
        }
        println!("riverworld decorators: {all_lit} of {all} lit; within 60 wu of the spawn {near_lit} of {near}");
        assert_eq!(decode_rgbe([0; 4]), [0.0; 3], "the control: a zero colour decodes black");
        assert!(near > 0, "riverworld has decorators near its first spawn");
        assert!(near_lit * 10 >= near * 9, "decorators near the spawn decode black: {near_lit} of {near} lit");
        assert!(all_lit * 10 >= all * 9, "decorators decode black: {all_lit} of {all} lit");
    }

    /// Every decorator shader's block names the vertex decompression by
    /// the macros' targets (`Position_Compression_Scale`, ...), and the
    /// group's constants hold them there: the × 2 the quaternion's
    /// `√(scale/2)` needs reaches the shader, so a decorator draws at its
    /// placement's scale (cyberdyne's rope coils had drawn at half size,
    /// sunk into the floor). The control: the macro names the constants
    /// were held under before are members of no decorator block, so values
    /// held there bind nothing.
    #[test]
    fn decorator_constants_bind_the_blocks_members() {
        use super::super::shaders::Halo3Explicit;
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use crate::core::game::GameId;
        let Some(root) = kit_root(GameId::Halo3) else {
            return;
        };
        let source = kit_source_at(&root, GameId::Halo3);
        let mut shaders = Halo3Shaders::new(&source);
        let model = DecoratorSetModel {
            geometry: DecoratorSubpartGeometry { vertices: Vec::new(), subpart_indices: Vec::new() },
            texture: None,
            wave: [0.0; 4],
            contrast: [0.0; 2],
            translucency: [0.0; 4],
        };
        let values = group_constants(&DecoratorGroup::default(), 3.0, &model, ([0.0, 0.0, 1.0], [1.0; 3]));
        let value = |name: &str| values.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone());
        let variants = [Halo3Decorator::Default, Halo3Decorator::NoWind, Halo3Decorator::Static, Halo3Decorator::Sun, Halo3Decorator::Wavy, Halo3Decorator::Shaded];
        let mut bound: Vec<&str> = Vec::new();
        for variant in variants {
            let pass = shaders.explicit(Halo3Explicit::Decorator(variant), &[]).unwrap_or_else(|error| panic!("{variant:?}: {error}"));
            let interface = pass.interface.as_deref().expect("an interface");
            let members: Vec<&str> = interface.block.iter().flat_map(|b| b.members.iter().map(|m| m.name.as_str())).collect();
            eprintln!("NOTE {variant:?}: members {members:?}");
            for name in ["Position_Compression_Scale", "Position_Compression_Offset"] {
                assert!(members.contains(&name), "{variant:?}: {name} not in {members:?}");
            }
            for macro_name in ["vertex_compression_scale", "vertex_compression_offset", "texture_compression"] {
                assert!(!members.contains(&macro_name), "the control: {variant:?}'s block has the macro name {macro_name}");
            }
            bound.extend(values.iter().map(|(n, _)| *n).filter(|n| members.contains(n)));
        }
        let unbound: Vec<&str> = values.iter().map(|(n, _)| *n).filter(|n| !bound.contains(n)).collect();
        // `instance_data` feeds only the Xenon vertex fetch (`#ifndef pc`).
        eprintln!("NOTE group constants in no decorator block: {unbound:?}");
        for name in ["Position_Compression_Scale", "Position_Compression_Offset", "instance_compression_offset", "instance_compression_scale"] {
            assert!(bound.contains(&name), "{name} binds in no decorator block");
        }
        assert_eq!(value("Position_Compression_Scale"), Some(vec![2.0, 2.0, 2.0, 0.0]), "the × 2 of the quaternion's √(scale/2)");
        assert!(value("vertex_compression_scale").is_none(), "held under the macro's name, it binds nothing");
    }

    /// A view whose observer (the game's camera before the 0.785) has a
    /// 70° horizontal field of view, at `size`.
    /// The level view's camera at Halo 3's 70° on a `size` view, as the app
    /// builds it (`host::input::level_fov_y`).
    fn observer_70(size: [u32; 2]) -> View {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(crate::core::game::GameId::Halo3), None, size);
        let camera = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y, speed: 1.0 };
        camera.view(size)
    }

    /// MCC draws a set's fades scaled by its video setting's throttle (8 at
    /// the default), over the camera's fov scale and times the resolution
    /// scale, and culls a block by the same scaled end. Valhalla's wild
    /// grass (start 7, end 12, no early cull) in a block of radius 5 at
    /// 100 wu draws; it had been culled at 17 wu, the tag's end plus the
    /// radius, unscaled (the control).
    #[test]
    fn decorator_distances_follow_mccs_scale() {
        use blam_sim::math::bounds::BoundingSphere;
        assert_eq!(mcc_decorator_throttle(1.0, 2), 8.0, "3 · 3 clamped to 8");
        // ODST draws at the tag's 1: its fades taken in by 1/8, so a set
        // ending at 12 culls where Halo 3's ending at 1.5 would.
        assert_eq!(odst_fade_ratio(), 0.125);
        assert_ne!(odst_fade_ratio(), 1.0, "control: not Halo 3's");
        assert_eq!(mcc_decorator_throttle(1.0, 1), 1.0, "the control: setting 1 keeps the tag's");
        assert_eq!(mcc_decorator_throttle(1.0, 0), 0.25);
        assert_eq!(mcc_decorator_throttle(0.5, 2), 4.5);
        let view = observer_70([1280, 720]);
        assert!((camera_fov_scale(&view) - 0.785).abs() < 1e-4, "{}", camera_fov_scale(&view));
        let wide = observer_70([1920, 1080]);
        assert!((camera_fov_scale(&wide) - 0.785).abs() < 1e-4, "the fov scale is the observer's, not the size's");
        // The app's 2460 × 1568 view and the owner's Sapien 2556 × 1182 one
        // keep 0.785. The control: the horizontal taken at the view's
        // aspect (the rule this replaced) gives ≈ 0.886 on the app's view,
        // its decorators fading 11% nearer than the game's.
        for size in [[2460, 1568], [2556, 1182]] {
            assert!((camera_fov_scale(&observer_70(size)) - 0.785).abs() < 1e-4, "{size:?}");
        }
        let app = observer_70([2460, 1568]);
        let (px, py) = (app.projection[0][0].abs(), app.projection[1][1].abs());
        let observer_vfov = 2.0 * (1.0 / py).atan() / SINGLE_WIDE_FOV_SCALE;
        let window_hfov = 2.0 * ((observer_vfov * 0.5).tan() * (py / px)).atan();
        let control = SINGLE_WIDE_FOV_SCALE * window_hfov / (70f32).to_radians();
        assert!((control - 0.886).abs() < 0.005, "control: at the view's aspect {control}");
        let s = decorator_distance_scale(&view);
        assert!((s - 8.0 / 0.785).abs() < 1e-3, "{s}");
        assert!((decorator_distance_scale(&wide) - 1.5 * s).abs() < 1e-3, "× 1.5 at 1080p");
        // The alpha reaches the clip's 0.3 at the scaled end.
        let lod = lod_constants(7.0, 12.0, s);
        let alpha = |d: f32| (d * lod[0] + lod[1]).clamp(0.0, 1.0);
        assert!((alpha(7.0 * s) - 1.0).abs() < 1e-5);
        assert!((alpha(12.0 * s) - 0.3).abs() < 1e-5);
        // The block's cull.
        let block = |d: f32| BoundingSphere { center: [d, 0.0, 0.0], radius: 5.0 };
        let fade = FadeRange { distance: Some(DistanceFade::Halo3Decorator { end: 12.0, radius: 5.0, early_cull: 0.0 }), ..FadeRange::default() };
        let cull = 12.0 * s + 5.0;
        assert_eq!(fade.alpha(&view, &block(100.0)), 1.0, "drawn at 100 wu");
        assert_eq!(fade.alpha(&view, &block(cull - 0.1)), 1.0);
        assert_eq!(fade.alpha(&view, &block(cull + 0.1)), 0.0, "culled past (S·end + r)");
        let early = FadeRange { distance: Some(DistanceFade::Halo3Decorator { end: 12.0, radius: 5.0, early_cull: 0.5 }), ..FadeRange::default() };
        assert_eq!(early.alpha(&view, &block(0.5 * cull + 0.1)), 0.0, "early cull halves it");
        let unscaled = FadeRange { distance: Some(DistanceFade::Linear { begin: 17.0 - 1e-3, disappear: 17.0 }), ..FadeRange::default() };
        assert_eq!(unscaled.alpha(&view, &block(100.0)), 0.0, "the control: the old cull dropped it");
    }

    #[test]
    fn lod_constants_fade_from_start_to_end() {
        let lod = lod_constants(12.0, 14.0, 1.0);
        let alpha = |d: f32| (d * lod[0] + lod[1]).clamp(0.0, 1.0);
        assert!((alpha(12.0) - 1.0).abs() < 1e-5);
        assert!((alpha(14.0) - 0.3).abs() < 1e-5, "the alpha test threshold at the end fade");
        let hd = lod_constants(12.0, 14.0, 1.5);
        assert!(((18.0 * hd[0] + hd[1]) - 1.0).abs() < 1e-5);
        assert!(((21.0 * hd[0] + hd[1]) - 0.3).abs() < 1e-5);
        assert_eq!(decorator_shader(3), Halo3Decorator::Sun);
        assert_eq!(decorator_shader(9), Halo3Decorator::Default);
        let state = decorator_state(true);
        assert!(state.depth_write && state.cull == CullKey::NONE);
        assert_eq!(state.stencil.state().write_mask, 32);
        assert_eq!(decorator_state(false).cull, CullKey::BACK);
    }

    /// Riverworld's decorators sway in its wind on the scene clock (Halo 3's
    /// rule, module doc "Wind"); controls in
    /// [`wind_moves_decorators`](crate::app::model_preview::next::games::halo4::decorators::wind_moves_decorators).
    /// Every decorator shader's block carries `wind_data` and `wind_data2`
    /// and the wind shaders sample `wind_texture`, so what the material
    /// writes reaches them.
    #[test]
    fn halo3_decorators_sway_in_the_levels_wind() {
        use crate::app::model_preview::next::games::halo4::decorators::{WindRule, wind_moves_decorators};
        use crate::core::game::GameId;
        if wind_moves_decorators(GameId::Halo3, "levels\\multi\\riverworld\\riverworld", WindRule::Halo3).is_none() {
            return;
        }
        use super::super::shaders::Halo3Explicit;
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        let Some(root) = kit_root(GameId::Halo3) else { return };
        let mut shaders = Halo3Shaders::new(&kit_source_at(&root, GameId::Halo3));
        for variant in [Halo3Decorator::Default, Halo3Decorator::Wavy] {
            let pass = shaders.explicit(Halo3Explicit::Decorator(variant), &[]).unwrap_or_else(|error| panic!("{variant:?}: {error}"));
            let interface = pass.interface.as_deref().expect("an interface");
            let members: Vec<&str> = interface.block.iter().flat_map(|b| b.members.iter().map(|m| m.name.as_str())).collect();
            assert!(members.contains(&"wind_data2"), "{variant:?}: {members:?}");
            if variant == Halo3Decorator::Default {
                assert!(members.contains(&"wind_data"), "{variant:?}: {members:?}");
                assert!(interface.textures.iter().any(|t| t.name.contains("wind_texture")), "{variant:?} samples the gust noise");
            }
        }
    }

    /// ODST's hub decorators sway in its wind, by Halo 3's rule.
    #[test]
    fn odst_decorators_sway_in_the_levels_wind() {
        use crate::app::model_preview::next::games::halo4::decorators::{WindRule, wind_moves_decorators};
        let _ = wind_moves_decorators(crate::core::game::GameId::Halo3Odst, "levels\\atlas\\h100\\h100", WindRule::Halo3);
    }

    /// sc110 at the user's camera (zone set Initial, BSP sc110_000 cluster
    /// 6, eye (-26.75, -693.50, 7.73)): violet pixels (hue 248°–310°,
    /// saturation above 0.25), as a fraction of the picture.
    #[cfg(target_os = "macos")]
    fn sc110_violet_fraction(gpu: &blam_render::rasterizer::Gpu, sun_as_stored: bool) -> f32 {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
        use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame, visible_level_layered};
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelMoment, advance_level, draw_until_ready, scene_at};
        use crate::app::model_preview::next::level::halo3_compose::DECORATOR_SUN_AS_STORED;
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::core::game::GameId;
        const SIZE: [u32; 2] = [1480, 940];
        DECORATOR_SUN_AS_STORED.set(sun_as_stored);
        let loaded = load_level(LevelRequest {
            tags_root: crate::core::test_kits::kit_tags(GameId::Halo3Odst),
            kit_root: None,
            game: GameId::Halo3Odst,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\atlas\\sc110\\sc110".to_owned(),
            document: None,
            selection: None,
        });
        DECORATOR_SUN_AS_STORED.set(false);
        let loaded = loaded.expect("sc110 loads");
        let mut camera = loaded.start_camera();
        (camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch) = (-26.75, -693.50, 7.73, -2.66, -0.5);
        let mut walk = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut walk, LevelLayers::ALL_ON);
        advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
        let timed = scene_at(&loaded.scene.scene, 0.0);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
        let view = camera.view(SIZE);
        let targets = SceneTargets::new(gpu, SIZE);
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        // The auto exposure settled, as the app's unchanging view converges.
        if let Some(halo3) = &loaded.scene.halo3 {
            let _ = halo3.state.settle_exposure(|_| {
                draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &targets);
                crate::app::model_preview::next::games::halo3::exposure::read_exposure(gpu, &mut caches, &frame, SIZE)
            });
        }
        let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
        let stats = draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &targets);
        assert_eq!(stats.draws_waiting, 0, "sc110: every draw ready");
        let pixels = read_back_rgba8(gpu, &targets.ldr);
        let violet = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| {
                let [r, g, b] = [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0);
                let (max, min) = (r.max(g).max(b), r.min(g).min(b));
                if max <= 0.0 || (max - min) / max <= 0.25 || max != b {
                    return false;
                }
                // Hue with blue the largest: 240° + 60°·(r − g)/(max − min).
                let hue = 240.0 + 60.0 * (r - g) / (max - min);
                (248.0..=310.0).contains(&hue)
            })
            .count();
        violet as f32 / (SIZE[0] * SIZE[1]) as f32
    }

    /// ODST-PURPLE: the user's sc110 view, where the decorators lit by the
    /// sun (`still + sun light only`: the tire, the kelp, the shrine rocks)
    /// drew deep violet. The level compose gave the decorators the sky's sun
    /// as `(intensity, direction)` where they take `(direction, colour)`
    /// (`render_decorators`, atlas_tag_test `0x140655450`), so the sun's
    /// direction, (−0.39, −0.59, 0.71) on sc110, became its colour. Fixed,
    /// almost nothing in the view is violet (the sand, rocks, water and
    /// decorators are warm). The control is the same view with the sun given
    /// as stored: the violet decorators come back.
    /// A cluster whose visible sky has no `sky lights` gets the game's
    /// white sun straight down (`get_sun_constants_from_sky`'s defaults),
    /// as does a sky index past the scenario's skies; a cluster with no
    /// visible sky binds none (the frame's starting sun is drawn). The
    /// control: a sky with a light gives that light, so the check tells a
    /// lit sky from an unlit one; and the old fallback (direction (0, 0, 1),
    /// colour 0) is not the game's.
    #[test]
    fn a_sky_without_lights_gives_the_games_white_sun_straight_down() {
        use blam_sim::sky_atm::atmosphere::SkyLight;
        let lit = SkyLight { probe: None, sun: Some(([0.5, 0.4, 0.3], [0.3, 0.4, 0.866])) };
        let skies = [SkyLight::default(), lit];
        assert_eq!(decorator_sun(Some(0), &skies), Some(([0.0, 0.0, -1.0], [1.0; 3])), "an unlit sky: white, straight down");
        assert_eq!(decorator_sun(Some(7), &skies), Some(NO_SKY_LIGHT_SUN), "a sky index past the scenario's skies");
        assert_eq!(decorator_sun(None, &skies), None, "no visible sky binds nothing");
        assert_eq!(decorator_sun(Some(-1), &skies), None, "a visible sky index of -1 binds nothing");
        assert_eq!(FRAME_START_SUN, ([0.0, 0.0, 1.0], [1.0; 3]));
        // Controls.
        assert_eq!(decorator_sun(Some(1), &skies), Some(([0.3, 0.4, 0.866], [0.5, 0.4, 0.3])), "control: a lit sky gives its own light, (direction, colour)");
        assert_ne!(NO_SKY_LIGHT_SUN, ([0.0, 0.0, 1.0], [0.0; 3]), "control: the old fallback is not the game's");
    }

    /// The sun follows the cluster's zone-set visible sky, not its BSP's
    /// `default sky`: on a level whose clusters see different skies, each
    /// cluster's sun is its own sky's. The control: the BSP default's sun,
    /// what was bound before, differs for those clusters.
    #[test]
    fn the_decorator_sun_follows_the_clusters_visible_sky() {
        use blam_sim::sky_atm::atmosphere::SkyLight;
        let a = SkyLight { probe: None, sun: Some(([1.0, 0.9, 0.8], [0.0, 0.6, 0.8])) };
        let b = SkyLight { probe: None, sun: Some(([0.2, 0.3, 0.9], [0.6, 0.0, 0.8])) };
        let skies = [a, b];
        // A BSP whose default sky is 0 with a cluster that sees sky 1.
        let (default_sky, visible_sky) = (0i16, 1i16);
        let picked = decorator_sun(Some(visible_sky), &skies).expect("a lit sky");
        assert_eq!(picked, ([0.6, 0.0, 0.8], [0.2, 0.3, 0.9]), "the cluster's own sky");
        let by_default = decorator_sun(Some(default_sky), &skies).expect("a lit sky");
        assert_ne!(picked, by_default, "control: the BSP default's sun differs");
    }

    /// The level compose takes each cluster's visible sky from the zone
    /// set (`PortalGraph::visible_sky`): on sc110, the clusters' visible
    /// skies are the zone set's, and where one differs from its BSP's
    /// default sky the sun follows the cluster's. Prints the clusters that
    /// differ; the control is a cluster whose visible sky is its BSP's
    /// default, where both agree.
    #[test]
    fn sc110_clusters_take_their_visible_skys_sun() {
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::core::game::GameId;
        use blam_sim::structures::structure_bsp_constants::ClusterReference;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3Odst);
        let scenario = tags.join("levels/atlas/sc110/sc110.scenario");
        if !scenario.is_file() {
            crate::core::test_kits::skip_missing_kit_file("halo3odst_mcc", &scenario);
            return;
        }
        let loaded = load_level(LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3Odst,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\atlas\\sc110\\sc110".to_owned(),
            document: None,
            selection: None,
        })
        .expect("sc110 loads");
        let skies = &loaded.scene.halo3.as_ref().expect("a Halo 3 family level").state.skies;
        let (mut same, mut differ) = (0usize, 0usize);
        for bsp in &loaded.level.bsps {
            let default_sky = loaded.level.scenario.bsps.get(usize::from(bsp.index)).and_then(|b| b.default_sky).map(|s| s as i16);
            for cluster in 0..bsp.structure.clusters.len() as u16 {
                let visible = loaded.level.portals.visible_sky(ClusterReference { bsp: bsp.index, cluster });
                let sun = decorator_sun(visible, skies);
                if visible.is_some_and(|v| v >= 0) {
                    assert!(sun.is_some(), "bsp {} cluster {cluster}: a visible sky binds a sun", bsp.index);
                }
                if visible == default_sky {
                    same += 1;
                    assert_eq!(sun, decorator_sun(default_sky, skies), "control: where the visible sky is the default, both agree");
                } else {
                    differ += 1;
                    println!("bsp {} cluster {cluster}: visible sky {visible:?}, BSP default {default_sky:?}", bsp.index);
                }
            }
        }
        println!("sc110: {same} clusters see their BSP's default sky, {differ} another");
        assert!(same > 0, "sc110 has clusters to check");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn odst_sc110_sun_decorators_are_not_violet() {
        let tags = crate::core::test_kits::kit_tags(crate::core::game::GameId::Halo3Odst);
        let scenario = tags.join("levels/atlas/sc110/sc110.scenario");
        if !scenario.is_file() {
            crate::core::test_kits::skip_missing_kit_file("halo3odst_mcc", &scenario);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("odst_sc110_sun_decorators_are_not_violet") else { return };
        let fixed = sc110_violet_fraction(gpu, false);
        let control = sc110_violet_fraction(gpu, true);
        println!("sc110 violet pixels: fixed {:.4}%, control (the sun as stored) {:.4}%", fixed * 100.0, control * 100.0);
        assert!(control > 0.02, "control: with the sun's direction as its colour the decorators draw violet ({:.4}% of the view)", control * 100.0);
        assert!(fixed < 0.002, "violet decorators at the user's sc110 view: {:.4}% of the view", fixed * 100.0);
    }
}
