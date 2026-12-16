//! Halo 4's level frame as data, and what a level draw reads.
//!
//! The stage table is 4-h4-digest.md section 2 (`c_player_view::render`,
//! X 0x82A3A9E0, M 0x1408B63C0; 1-h4-level.md section 1):
//!
//! | # | Stage | Here |
//! |---|---|---|
//! | 3 | clear depth, albedo, normal | [`h4_level_frame`]'s first stage |
//! | 5 | single-pass lighting: decorators, imposters (packed RGBk into albedo) | [`H4Slot::Decorators`] |
//! | 6 | albedo: structure, objects, sky pass 0, decals | `albedo` ([`ALBEDO`]) into albedo + normal, laying depth; decals at [`H4Slot::Albedo`] |
//! | 9 | shadow mask | cleared to (0, 1, 1, 1): MCC's clear when nothing wrote it (ARGB 0xFF00FFFF, M 0x1408B8210; H2AMP white, [`with_engine_clears`]); casters at [`H4Slot::ShadowMask`] |
//! | 10 | fog volumes | [`H4Slot::FogVolumes`] |
//! | 11 | static lighting: objects, structure, sky pass 1 | `static lighting` ([`STATIC_LIGHTING`]), depth read-only, cleared to the lit clear colour ([`default_lit_clear`]) |
//! | 12 | single-pass composite (explicit 144) | [`H4Slot::SinglePassComposite`] |
//! | 13 | screen-space lights | [`H4Slot::Lights`] |
//! | 14 | post-lighting decals, water | [`H4Slot::PostLighting`] |
//! | 15 | screen fog (explicit 128) | [`H4Slot::Fog`] |
//! | 16 | transparents: sky's, then the sorted list (with the effects and patchy fog) | [`H4Slot::Transparents`], then `transparents` ([`TRANSPARENT`], [`TRANSPARENTS_SELECT`]) far to near |
//! | 17 | distortion, lens flares | [`H4Slot::Flares`] |
//! | 18 | post: bloom, composite | Halo 4's composite on the screen quad ([`super::object_frame::H4Composite`]) |
//!
//! Formats (1-h4 §1.2): albedo `R8G8B8A8` with the sRGB flag, normal and
//! shadow mask `R10G10B10A2`, the fog table `RGBA16F` at 256². The
//! accumulation is the executor's HDR target (`RGBA16F`), where the game's
//! is `R11G11B10F`: wider.
//!
//! What a draw reads beyond its material ([`H4LevelLighting`], the
//! [`H4LevelGlobals`] of a level): per BSP the lightmap's constants and
//! textures (`SetLightmapCompressionConstants`, `SetPerBspLightmapConstants`,
//! `MaterialSubmitSetLightmapBSP`: 1-h4 §3.3–3.4, H4-A's
//! `halo4_bsp_lighting`), per instance its probe, its per-vertex offset and
//! its sun flag and its analytic `stli` light (`SetAnalyticLightConstants`),
//! the exposure (`setup_render_target_globals_with_exposure`: `(E/8, 8, E,
//! 1)`, [`H4Exposure`], per view from the camera cluster's camera fx), and
//! the default lighting where a BSP has no lightmap.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use blam_sim::scenario::scenario_lightmap_halo4::{Halo4BspLighting, Halo4Entry, Halo4InstanceLighting};
use blam_sim::structures::structure_lighting_info_halo4::Halo4AnalyticLight;
use blam_sim::geometry::geometry_definitions::LevelMesh;
use blam_tags::bitmap::BitmapFormat;

use super::materials::{H4_LEVEL_STRIDE, H4LevelGlobals, lit_bsp, tangent_sign};
use super::object_frame::COMPOSITE;
use blam_sim::render_methods::render_method_types::Gen3Value;
use crate::app::model_preview::h4::lighting::{H4_DARK_MULTIPLIER, H4_DEFAULT_VMF, H4_PREVIEW_STOPS, h4_exposure, h4_frame_value, h4_illum_scale};
use blam_render::cache::texture_cache::OwnedTexture;
use blam_render::cache::texture_cache::TextureKey;
use blam_render::cache::texture_cache::TextureSource;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::games::halo3::level_frame::BitmapSource;
use blam_render::rasterizer::DEPTH_CLEAR;
use blam_render::rasterizer::SamplerState;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;

pub use super::materials::{ALBEDO, ALBEDO_TARGET, NORMAL_TARGET};

/// Stage 11: the part's lit entry ([`structure_technique`]).
pub const STATIC_LIGHTING: EntryName = EntryName("halo4_static_lighting");
/// Stage 16: blended parts' lit entry.
pub const TRANSPARENT: EntryName = EntryName("halo4_transparent");

/// The screen shadow mask (frame target 2).
pub const SHADOW_MASK_TARGET: TargetRef = TargetRef::Frame(2);
/// The fog table (3).
pub const FOG_TABLE_TARGET: TargetRef = TargetRef::Frame(3);
/// The fog table's side (`atmosphere_fog_table_buffer`, 1-h4 §1.2).
pub const FOG_TABLE_SIDE: u32 = 256;

/// The lit clear (`render_static_lighting`, M 0x1408B8930): ARGB 0x00010408
/// with no zone-set override.
pub const DEFAULT_LIT_CLEAR: [f64; 4] = [1.0 / 255.0, 4.0 / 255.0, 8.0 / 255.0, 0.0];

/// Halo 2 Anniversary multiplayer's lit clear: ARGB 0x002080FF, (32, 128,
/// 255)/255 (`render_static_lighting`, H2AMP MCC Sapien 0x140C71050 and
/// halo2a_tag_test 0x1408B5770; the zone-set rule around it is Halo 4's).
pub const HALO2AMP_LIT_CLEAR: [f64; 4] = [32.0 / 255.0, 128.0 / 255.0, 1.0, 0.0];

/// The shadow mask's clear when nothing wrote it: Halo 4's ARGB 0xFF00FFFF
/// (M 0x1408B8210).
pub const SHADOW_MASK_CLEAR: [f64; 4] = [0.0, 1.0, 1.0, 1.0];

/// Halo 2 Anniversary multiplayer's: ARGB 0xFFFFFFFF
/// (`render_fullscreen_shadow_buffer`, H2AMP MCC Sapien 0x140C70950 and
/// halo2a_tag_test 0x1408B5070). The shaders read `r` only outside the
/// floating-shadow cascade (`apply_shadow_mask_to_vmf`, identical in both
/// kits' `vmf.fxh`).
pub const HALO2AMP_SHADOW_MASK_CLEAR: [f64; 4] = [1.0; 4];

/// The game's default lit clear: Halo 4's or H2AMP's.
pub fn default_lit_clear(game: crate::core::game::GameId) -> [f64; 4] {
    match game {
        crate::core::game::GameId::Halo2Amp => HALO2AMP_LIT_CLEAR,
        _ => DEFAULT_LIT_CLEAR,
    }
}

/// `render_static_lighting`'s zone-set rule (H2AMP MCC Sapien 0x140C71050,
/// Halo 4's the same): the current zone set's `override sky clear color`
/// (bit 4) clears to its `sky clear color` taken through
/// `gamma_to_linear` (Sapien 0x1404F8880: each channel saturated, then
/// `pow(x, 2.2)`), alpha 0; otherwise the default, or black on map ids
/// 12000 and 12100. Bit 3 `disable sky clearing` skips the clear in the
/// game; the frame here always clears (no H2AMP zone set sets it).
pub fn zone_set_lit_clear(default: [f64; 4], override_sky: Option<[f32; 3]>, map_id: i32) -> [f64; 4] {
    match override_sky {
        Some(c) => {
            let linear = |x: f32| f64::from(x.clamp(0.0, 1.0)).powf(2.2);
            [linear(c[0]), linear(c[1]), linear(c[2]), 0.0]
        }
        None if map_id == 12000 || map_id == 12100 => [0.0; 4],
        None => default,
    }
}

/// `frame` with `game`'s shadow-mask clear (the table is Halo 4's).
pub fn with_engine_clears(mut frame: FrameDesc, game: crate::core::game::GameId) -> FrameDesc {
    if game == crate::core::game::GameId::Halo2Amp
        && let Some(stage) = frame.stages.iter_mut().find(|s| s.name == "shadow mask")
        && let Some(clear) = stage.clear.as_mut()
    {
        clear.color = Some(HALO2AMP_SHADOW_MASK_CLEAR);
    }
    frame
}

/// The frame's own targets, in [`TargetRef::Frame`] order.
pub fn frame_targets() -> Vec<TargetDesc> {
    vec![
        TargetDesc { name: "albedo", format: wgpu::TextureFormat::Rgba8UnormSrgb, size: None },
        TargetDesc { name: "normal", format: wgpu::TextureFormat::Rgb10a2Unorm, size: None },
        TargetDesc { name: "shadow_mask", format: wgpu::TextureFormat::Rgb10a2Unorm, size: None },
        TargetDesc { name: "fog_table", format: wgpu::TextureFormat::Rgba16Float, size: Some([FOG_TABLE_SIDE; 2]) },
    ]
}

/// Where a layer's own stages go in the table (see the module doc).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum H4Slot {
    Decorators,
    Albedo,
    ShadowMask,
    FogVolumes,
    SinglePassComposite,
    Lights,
    PostLighting,
    Fog,
    Transparents,
    Flares,
}

/// What the frame's own draw stages select.
pub const LEVEL_TAGS: DrawableTags = DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE).union(DrawableTags::OBJECT).union(DrawableTags::SKY);

/// What the sorted transparents draw: the level's transparent parts, the
/// effects and patchy fog's apply. The engine queues them all on one
/// `c_transparency_renderer` (`add_element`'s callers in
/// `midnight_tag_debug.xex` include `c_particle_emitter::submit`,
/// `c_light_volume::submit` and `c_player_view::queue_patchy_fog`, at the
/// render camera's position + forward × the atmosphere globals'
/// `Transparent sort distance`). Their materials answer [`TRANSPARENT`]
/// through `effects::sorted`. Level objects' shields join them
/// (`level_shield`, [`DrawableTags::SHIELD`]).
pub const TRANSPARENTS_SELECT: DrawableTags = LEVEL_TAGS.union(DrawableTags::PARTICLES).union(DrawableTags::PATCHY_FOG).union(DrawableTags::SHIELD);

fn draw(name: &'static str, targets: TargetSet, pass: PassFilter, entry: EntryName) -> StageDesc {
    StageDesc { name, kind: StageKind::Draw, targets, select: Select { tags: LEVEL_TAGS, pass }, entry, ..StageDesc::default() }
}

/// Halo 4's level frame (see the module doc): the lit target cleared to
/// `lit_clear`, the composite drawn on scene instance `screen` (the screen
/// quad, given its own visible set so culling never drops it), `layers`
/// at their slots in the order given.
pub fn h4_level_frame(screen: u32, lit_clear: [f64; 4], mut layers: Vec<(H4Slot, StageDesc)>) -> FrameDesc {
    let depth = Some(TargetRef::Depth);
    let set = |color: Vec<TargetRef>| TargetSet { color, depth, inputs: Vec::new() };
    let mut take = |slot: H4Slot| -> Vec<StageDesc> {
        let (here, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut layers).into_iter().partition(|(at, _)| *at == slot);
        layers = rest;
        here.into_iter().map(|(_, stage)| stage).collect()
    };
    let mut stages = vec![StageDesc {
        name: "clear",
        kind: StageKind::Clear,
        targets: set(vec![ALBEDO_TARGET, NORMAL_TARGET]),
        clear: Some(ClearValues { color: Some([0.0; 4]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
        ..StageDesc::default()
    }];
    stages.extend(take(H4Slot::Decorators));
    stages.push(draw("albedo", set(vec![ALBEDO_TARGET, NORMAL_TARGET]), PassFilter::Opaque, ALBEDO));
    stages.extend(take(H4Slot::Albedo));
    stages.push(StageDesc {
        name: "shadow mask",
        kind: StageKind::Clear,
        targets: TargetSet { color: vec![SHADOW_MASK_TARGET], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some(SHADOW_MASK_CLEAR), depth: None, stencil: None }),
        ..StageDesc::default()
    });
    stages.extend(take(H4Slot::ShadowMask));
    stages.extend(take(H4Slot::FogVolumes));
    stages.push(StageDesc {
        clear: Some(ClearValues { color: Some(lit_clear), depth: None, stencil: None }),
        depth_read_only: true,
        ..draw("static lighting", set(vec![TargetRef::Hdr]), PassFilter::Opaque, STATIC_LIGHTING)
    });
    stages.extend(take(H4Slot::SinglePassComposite));
    stages.extend(take(H4Slot::Lights));
    stages.extend(take(H4Slot::PostLighting));
    stages.extend(take(H4Slot::Fog));
    stages.extend(take(H4Slot::Transparents));
    let mut transparents = draw("transparents", set(vec![TargetRef::Hdr]), PassFilter::Transparent, TRANSPARENT);
    transparents.select.tags = TRANSPARENTS_SELECT;
    stages.push(StageDesc { depth_read_only: true, order: DrawOrder::BackToFront, ..transparents });
    stages.extend(take(H4Slot::Flares));
    // The composite's block holds no view (`H4Composite::draw_block`), so the
    // stage's own view is only there to carry the quad's visible set.
    let screen_view = Arc::new(StageView { view: View::default(), visible: Some(VisibleSet { instances: vec![(screen, 1.0)], objects: Vec::new() }), viewport: None });
    stages.push(StageDesc {
        name: "composite",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([0.0, 0.0, 0.0, 1.0]), depth: None, stencil: None }),
        select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
        entry: COMPOSITE,
        view: Some(screen_view),
        ..StageDesc::default()
    });
    FrameDesc { targets: frame_targets(), stages, shaders: Vec::new() }
}

/// The technique a lit entry compiles as (`entry_point_enum` names, the
/// kit's `MAKE_TECHNIQUE` names); `None` for `vertex_color_lighting`, which
/// no kit material shader compiles (1-h4 §2.4).
pub fn entry_technique(entry: Halo4Entry) -> Option<&'static str> {
    Some(match entry {
        Halo4Entry::VertexColorLighting => return None,
        Halo4Entry::StaticPerPixel => "static_per_pixel",
        Halo4Entry::StaticPerPixelHybridRefinement => "static_per_pixel_hybrid_refinement",
        Halo4Entry::StaticPerPixelAnalytic => "static_per_pixel_analytic",
        Halo4Entry::StaticPerPixelAnalyticHybridRefinement => "static_per_pixel_analytic_hybrid_refinement",
        Halo4Entry::StaticPerPixelFloatingShadow => "static_per_pixel_floating_shadow",
        Halo4Entry::StaticPerVertex => "static_per_vertex",
        Halo4Entry::StaticProbe => "static_probe",
        Halo4Entry::StaticPerPixelFloatingShadowSimple => "static_per_pixel_floating_shadow_simple",
        Halo4Entry::StaticPerPixelSimple => "static_per_pixel_simple",
        Halo4Entry::StaticPerPixelAo => "static_per_pixel_ao",
        Halo4Entry::StaticPerVertexAo => "static_per_vertex_ao",
    })
}

/// What a level part's lit pass draws: the entry's technique, or for
/// `vertex_color_lighting` (no kit shader compiles it: by the code the part
/// keeps the clear colour) the chosen deviation, `static_probe` under the
/// default lighting (4-h4-digest.md section 4, "the un-lightmapped case").
/// A technique the material's shader lacks falls back the same way, and
/// the flag says so.
pub fn structure_technique(entry: Halo4Entry, has: &mut dyn FnMut(&str) -> bool) -> (&'static str, bool) {
    match entry_technique(entry) {
        Some(technique) if has(technique) => (technique, false),
        _ => ("static_probe", true),
    }
}

/// A cluster part's entry (`render_cluster_mesh_part`, M 0x14088C6F0): with
/// a valid lightmap and a material not `rmfl`, per vertex where the part
/// says so, else per pixel; without one, the mesh's lighting policy (which
/// for every sampled sbsp mesh is `vertex color`).
pub fn cluster_entry(lightmapped: bool, per_vertex_part: bool) -> Halo4Entry {
    match (lightmapped, per_vertex_part) {
        (false, _) => Halo4Entry::VertexColorLighting,
        (true, true) => Halo4Entry::StaticPerVertex,
        (true, false) => Halo4Entry::StaticPerPixel,
    }
}

/// The w a level vertex's position carries: its raw `vertex color` red,
/// clamped to 0..1. The engine's raw-to-GPU writer (`rasterizer_vertex_write`,
/// midnight X360 `0x83ACD7C0`, `rasterizer_vertex_definitions.cpp`, called by
/// `add_vertex_buffer` from the `per mesh temporary` raw vertices) writes the
/// position register as `(position, saturate(raw[+84]))`, byte 84 being
/// `vertex color`'s first float. The material source reads it as the vertex
/// alpha before the deformer resets w (`deform.fxh` `apply_transform`:
/// `vertexColor = float4(1, 1, 1, vertex.position.w)`), and `VERTEX_ALPHA`
/// materials (`srf_blinn_detail_vertalpha`: z11_valhalla's waterfall) fade
/// their edges by it.
pub fn vertex_alpha(vertex: &blam_sim::geometry::geometry_definitions::LevelVertex) -> f32 {
    if let Some(w) = vertex_alpha_control::forced() {
        return w;
    }
    vertex.color.i.clamp(0.0, 1.0)
}

/// A test's control: level vertices built with w 1 (every vertex opaque),
/// as before [`vertex_alpha`], on this thread only (a level loads on its
/// caller's thread).
pub mod vertex_alpha_control {
    #[cfg(test)]
    thread_local! {
        static FORCED: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
    }

    /// The w this thread's level vertices are forced to, if any (a test's
    /// control).
    pub fn forced() -> Option<f32> {
        #[cfg(test)]
        return FORCED.with(std::cell::Cell::get);
        #[cfg(not(test))]
        None
    }

    /// Build (`true`) or stop building (`false`) this thread's level
    /// vertices with w 1.
    #[cfg(test)]
    pub fn set_opaque(opaque: bool) {
        set_forced(opaque.then_some(1.0));
    }

    /// Build this thread's level vertices with w `w` (`None`: their own).
    #[cfg(test)]
    pub fn set_forced(w: Option<f32>) {
        FORCED.with(|cell| cell.set(w));
    }
}

/// `mesh`'s vertices as [`h4_level_layout`](super::materials::h4_level_layout)
/// records: position with the vertex alpha in w ([`vertex_alpha`]), normal
/// with w 1, the texcoord, the second UV (the raw `texcoord1`, at
/// `TEXCOORD5`: materials read it as `texcoord.zw`; zero under the
/// test control `object_frame::second_uv_control`), the tangent with the
/// handedness in w, and the lightmap UV (`uvs` when an instance has its own,
/// `per_instance_lightmap_texcoords[i]`, else the mesh's).
pub fn level_vertices(mesh: &LevelMesh, uvs: Option<&[blam_tags::math::RealPoint2d]>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(mesh.vertices.len() * H4_LEVEL_STRIDE as usize);
    for (index, v) in mesh.vertices.iter().enumerate() {
        let normal = [v.normal.i, v.normal.j, v.normal.k];
        let tangent = [v.tangent.i, v.tangent.j, v.tangent.k];
        let binormal = [v.binormal.i, v.binormal.j, v.binormal.k];
        let lightmap = uvs.and_then(|uvs| uvs.get(index)).map_or([v.lightmap_texcoord.x, v.lightmap_texcoord.y], |uv| [uv.x, uv.y]);
        let second = if super::object_frame::second_uv_control::zero() { [0.0; 2] } else { [v.texcoord1.x, v.texcoord1.y] };
        let values = [
            v.position.x,
            v.position.y,
            v.position.z,
            vertex_alpha(v),
            normal[0],
            normal[1],
            normal[2],
            1.0,
            v.texcoord.x,
            v.texcoord.y,
            second[0],
            second[1],
            tangent[0],
            tangent[1],
            tangent[2],
            tangent_sign(normal, tangent, binormal),
            lightmap[0],
            lightmap[1],
        ];
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

/// The exposure a level's passes hold, set per view
/// (`c_camera_fx_values::update`, M `0x140875C40`, over the camera
/// cluster's camera fx: `Halo4Part::set_frame_cluster`). Every Halo 4 level
/// pass reads its view exposure through [`Self::value`]; one is shared by
/// the structure, objects, fog, lights and flares of a level.
#[derive(Debug)]
pub struct H4Exposure {
    stops: AtomicU32,
    illum: AtomicU32,
    /// The view's atmosphere as `submit_default_atmosphere` leaves it for
    /// the transparents ([`H4ViewAtmosphere`]); `None` without fog. Set per
    /// view by the screen fog's layer, which computes it.
    atmosphere: std::sync::Mutex<Option<H4ViewAtmosphere>>,
    /// The Fog layer is hidden: the view submits no atmosphere (its
    /// transparents and particles draw unfogged, as with no fog).
    fog_hidden: std::sync::atomic::AtomicBool,
}

/// What `c_player_view::render_transparents` (M `0x1408B8DB0`) submits
/// before the sky's and the sorted transparents (particles among them):
/// `submit_default_atmosphere(parameters, 0)` (M `0x140890BB0`, mode 0),
/// which, with fog on (`parameters + 384`), writes the LUT
/// `s_atmosphere_constant_0..3` (id `0x8B0000`, 4 vectors from `+536`), the
/// fog light `_4..6` (`0x8B0004`, 3 from `+456`) and
/// `s_atmosphere_fog_light_enable` (bool `0x8C0000` byte 0: `+80 > 0 && +96
/// > 0`, which is fog type bit 4, M `0x14090BA90`). `s_atmosphere_fog_enable`
/// (byte 4) is the screen fog's (`submit_default_atmosphere(…, 2)` writes 1,
/// M `0x1408B63C0`), so it is on with fog. The single-pass VS
/// (`single_pass_lighting.fxh`) and the particle VS (`particle.fxh`) read
/// them with the fog table (`vs_atmosphere_fog_table`, the screen fog's
/// > table target, drawn before the transparents).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct H4ViewAtmosphere {
    /// `s_atmosphere_constant_0..6`: the LUT then the fog light rows (zero
    /// without one).
    pub constants: [[f32; 4]; 7],
    pub fog_light: bool,
}

impl H4ViewAtmosphere {
    /// `name`'s value (`s_atmosphere_constant_0..9`, the two enables);
    /// `None` for any other name.
    pub fn value(&self, name: &str) -> Option<Gen3Value> {
        if let Some(index) = name.strip_prefix("s_atmosphere_constant_").and_then(|i| i.parse::<usize>().ok()) {
            return Some(Gen3Value::Floats(self.constants.get(index).copied().unwrap_or([0.0; 4])));
        }
        match name {
            "s_atmosphere_fog_enable" => Some(Gen3Value::Integer(1)),
            "s_atmosphere_fog_light_enable" => Some(Gen3Value::Integer(i32::from(self.fog_light))),
            _ => None,
        }
    }

    /// No fog: both enables 0 and the constants zero (the view submits none).
    pub fn off_value(name: &str) -> Option<Gen3Value> {
        match name {
            "s_atmosphere_fog_enable" | "s_atmosphere_fog_light_enable" => Some(Gen3Value::Integer(0)),
            name if name.starts_with("s_atmosphere_constant_") => Some(Gen3Value::Floats([0.0; 4])),
            _ => None,
        }
    }
}

/// A test's control: level transparents and particles drawn without the
/// view's atmosphere, as before H4-FALLS, on this thread only.
pub mod atmosphere_control {
    #[cfg(test)]
    thread_local! {
        static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Whether this thread's level draws ignore the view's atmosphere.
    pub fn off() -> bool {
        #[cfg(test)]
        return OFF.with(std::cell::Cell::get);
        #[cfg(not(test))]
        false
    }

    /// Draw (`true`) or stop drawing (`false`) without the atmosphere.
    #[cfg(test)]
    pub fn set_off(off: bool) {
        OFF.with(|cell| cell.set(off));
    }
}

impl H4Exposure {
    /// At `stops`, self-illumination scaled by `illum`
    /// (`get_illum_render_scale`, X360 `0x829A1D50`).
    pub fn new(stops: f32, illum: f32) -> Self {
        Self { stops: AtomicU32::new(stops.to_bits()), illum: AtomicU32::new(illum.to_bits()), atmosphere: std::sync::Mutex::new(None), fog_hidden: std::sync::atomic::AtomicBool::new(false) }
    }

    /// This view's atmosphere (`None`: no fog).
    pub fn set_atmosphere(&self, atmosphere: Option<H4ViewAtmosphere>) {
        *self.atmosphere.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = atmosphere;
    }

    /// Hide (`true`) or show the Fog layer's atmosphere on the view's
    /// transparents and particles.
    pub fn set_fog_hidden(&self, hidden: bool) {
        self.fog_hidden.store(hidden, Ordering::Relaxed);
    }

    /// Whether the Fog layer is hidden.
    pub fn fog_hidden(&self) -> bool {
        self.fog_hidden.load(Ordering::Relaxed)
    }

    /// The atmosphere the view's transparents draw with: the view's, unless
    /// the Fog layer is hidden (or a test's control turned it off).
    fn drawn_atmosphere(&self) -> Option<H4ViewAtmosphere> {
        let atmosphere = *self.atmosphere.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        atmosphere.filter(|_| !atmosphere_control::off() && !self.fog_hidden.load(Ordering::Relaxed))
    }

    /// Whether the view's fog is on for its transparents (the player
    /// view's `+384`, which `set_alpha_blend_mode` reads for the blend
    /// constant: `blend_constant_in_view`).
    #[cfg(test)]
    pub fn atmosphere_on(&self) -> bool {
        self.drawn_atmosphere().is_some()
    }

    /// The view's atmosphere constant `name` for a level's single-pass and
    /// particle draws ([`H4ViewAtmosphere`]): the view's with fog, else off;
    /// `None` for any other name.
    pub fn atmosphere_value(&self, name: &str) -> Option<Gen3Value> {
        if !name.starts_with("s_atmosphere_") {
            return None;
        }
        match self.drawn_atmosphere() {
            Some(atmosphere) => atmosphere.value(name).or_else(|| H4ViewAtmosphere::off_value(name)),
            None => H4ViewAtmosphere::off_value(name),
        }
    }

    /// The object preview's camera fx (`H4_PREVIEW_STOPS`): where a level
    /// has no camera fx at all.
    pub fn preview() -> Self {
        Self::new(H4_PREVIEW_STOPS, h4_illum_scale(H4_PREVIEW_STOPS))
    }

    /// This view's exposure.
    pub fn set(&self, stops: f32, illum: f32) {
        self.stops.store(stops.to_bits(), Ordering::Relaxed);
        self.illum.store(illum.to_bits(), Ordering::Relaxed);
    }

    pub fn stops(&self) -> f32 {
        f32::from_bits(self.stops.load(Ordering::Relaxed))
    }

    pub fn illum(&self) -> f32 {
        f32::from_bits(self.illum.load(Ordering::Relaxed))
    }

    /// `E/8`: what the HDR target holds per unit of light (`ps_view_exposure.x`).
    pub fn dark_exposure(&self) -> f32 {
        h4_exposure(self.stops()) / H4_DARK_MULTIPLIER
    }

    /// The exposure constants by name (`setup_render_target_globals_with_
    /// exposure`; `restore_render_target_globals_with_exposure`, X360
    /// `0x82A23838`, for the self-illumination one), as the GL preview's
    /// `h4_frame_value` writes them at its fixed stops; `None` for any other.
    pub fn value(&self, name: &str) -> Option<Gen3Value> {
        let exposure = h4_exposure(self.stops());
        match name {
            "ps_view_exposure" | "vs_view_exposure" => Some(Gen3Value::Floats([exposure / H4_DARK_MULTIPLIER, H4_DARK_MULTIPLIER, exposure, 1.0])),
            "ps_view_self_illum_exposure" | "vs_view_self_illum_exposure" => {
                let illum = self.illum();
                Some(Gen3Value::Floats([illum, illum * exposure / H4_DARK_MULTIPLIER, 0.0, 1.0]))
            }
            _ => None,
        }
    }
}

impl Default for H4Exposure {
    fn default() -> Self {
        Self::preview()
    }
}

/// An engine constant of a level pass: the view exposure from `exposure`,
/// the rest as the object preview's (`h4_frame_value`).
pub fn h4_level_frame_value(exposure: &H4Exposure, name: &str) -> Option<Gen3Value> {
    exposure.value(name).or_else(|| h4_frame_value(name))
}

/// Any level [`H4LevelGlobals`] (the objects' and sky's) with the view
/// exposure of `exposure` in place of its own.
pub struct H4ExposedGlobals {
    pub inner: Arc<dyn H4LevelGlobals>,
    pub exposure: Arc<H4Exposure>,
}

impl H4LevelGlobals for H4ExposedGlobals {
    /// The exposure's, the view's atmosphere (objects' and the sky's
    /// single-pass transparents fog themselves as the structure's do:
    /// `render_transparents` submits it before the sky and the sorted
    /// transparents), then the inner globals'.
    fn global(&self, name: &str, view: &View, instance: Option<&Instance>) -> Option<Gen3Value> {
        self.exposure.value(name).or_else(|| self.exposure.atmosphere_value(name)).or_else(|| self.inner.global(name, view, instance))
    }

    fn texture(&self, name: &str, instance: Option<&Instance>) -> Option<MaterialTexture> {
        match name.strip_suffix("_texture").unwrap_or(name) {
            "vs_atmosphere_fog_table" => Some(MaterialTexture::frame(FOG_TABLE_TARGET, BILINEAR_CLAMP)),
            _ => self.inner.texture(name, instance),
        }
    }

    fn object_change_colors(&self, instance: Option<&Instance>) -> Option<([[f32; 3]; 4], u8)> {
        self.inner.object_change_colors(instance)
    }
}

/// One BSP's lightmap as draws bind it: H4-A's constants and its textures by
/// the shader's names.
pub struct H4BspBindings {
    pub lighting: Halo4BspLighting,
    pub textures: HashMap<&'static str, MaterialTexture>,
}

/// The shader names of `HALO4_TEXTURES`' slots (1-h4 §3.3), each with the
/// sampler it reads through (`ps_bsp_bilinear_sampler`,
/// `ps_bsp_point_sampler`, the vertex fetch's point).
pub const LIGHTMAP_TEXTURE_NAMES: [(&str, bool); 8] = [
    ("ps_bsp_lightprobe_hdr_color", true),
    ("ps_bsp_lightprobe_dir_and_bandwidth", true),
    ("ps_bsp_lightprobe_analytic", true),
    ("ps_bsp_lightprobe_hybrid_overlay_micro", false),
    ("ps_bsp_lightprobe_hybrid_overlay_macro", false),
    ("ps_bsp_lightprobe_hybrid_refinement", true),
    ("vs_bsp_lightprobe_data", false),
    ("vs_bsp_lightprobe_ao_data", false),
];

/// A bitmap as Halo 4's MCC upload reads it (`halo4_tag_test`
/// `0x1408D93B0`, `ImageTexels::of_halo4`): Halo 3's [`BitmapSource`],
/// whose `dxn` is BC5 unsigned, with `dxn` turned to BC5_SNORM. The
/// lightmap's direction array is `dxn` and the static lighting reads it
/// as −1..1 with no remap (`sample_lightprobe_texture`, `vmf.fxh`: "DXN
/// [-1, 1]", then `w = sqrt(1 − |d|²)`); read unsigned, |d| passes 1, the
/// root is NaN and the lit pass writes `max(NaN, 0)` = 0 over every
/// per-pixel lightmapped surface (ca_warhouse's instances read back
/// exactly 0 after static lighting). The kit's own texels agree: of
/// ca_warhouse's direction blocks, 96 % are unit vectors read signed, 12 %
/// read as 2·unorm − 1.
pub struct H4Bitmap(pub BitmapSource);

impl H4Bitmap {
    pub fn texture(self, sampler: SamplerState) -> MaterialTexture {
        let key = TextureKey::in_source(self.0.source.root_path(), &format!("{}:{:?}:halo4", self.0.path, self.0.kind), self.0.image.max(0) as u32);
        MaterialTexture { key, sampler, source: Arc::new(self) }
    }
}

/// The format Halo 4 uploads a stored `format` as (see [`H4Bitmap`]).
pub fn halo4_upload_format(format: BitmapFormat) -> BitmapFormat {
    if format == BitmapFormat::Dxn { BitmapFormat::DxnSnorm } else { format }
}

impl TextureSource for H4Bitmap {
    fn load(&self) -> Result<OwnedTexture, String> {
        let mut texture = self.0.load()?;
        if let OwnedTexture::Bitmap { format, .. } = &mut texture {
            *format = halo4_upload_format(*format);
        }
        Ok(texture)
    }
}

/// A linear, clamped sampler (`ps_bsp_bilinear_sampler`).
pub const BILINEAR_CLAMP: SamplerState =
    SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: blam_render::rasterizer::Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };

/// A level's [`H4LevelGlobals`]: per BSP its lightmap bindings, per scene
/// instance its lightmap record, the textures every draw shares.
pub struct H4LevelLighting {
    pub bsps: HashMap<u8, H4BspBindings>,
    /// By scene instance: the BSP and the instance's record (`None` for
    /// cluster parts, whose BSP the instance's cluster names, and layers).
    pub instances: Vec<Option<(u8, Halo4InstanceLighting)>>,
    /// `ps_lightmap_sharpen_falloff` (`rasterizer_globals.material
    /// textures[0]`).
    pub sharpen_falloff: Option<MaterialTexture>,
    /// By scene instance: its analytic `stli` light
    /// (`c_lighting_interface::GetAnalyticLightData`, M `0x1408C2550`, from
    /// the record's `analytical light index`; the sun index is the floating
    /// shadow's and never here).
    pub analytic: Vec<Option<Halo4AnalyticLight>>,
    /// The view's exposure.
    pub exposure: Arc<H4Exposure>,
}

impl H4LevelLighting {
    fn bsp_of(&self, instance: Option<&Instance>, index: Option<usize>) -> Option<&H4BspBindings> {
        let bsp = index.and_then(|i| self.instances.get(i).copied().flatten()).map(|(bsp, _)| bsp).or_else(|| lit_bsp(instance)).or_else(|| instance.and_then(|i| i.cluster).map(|(bsp, _)| bsp))?;
        self.bsps.get(&bsp)
    }

    /// The scene index of `instance` (a reference into the scene's own
    /// instances, by its pick) is not known here, so records are found by
    /// the instance's pick id, which the compose sets to its scene index.
    fn record(&self, instance: Option<&Instance>) -> Option<&Halo4InstanceLighting> {
        let index = instance.map(|i| i.pick.0 as usize)?;
        self.instances.get(index).and_then(|record| record.as_ref()).map(|(_, record)| record)
    }

    fn analytic_of(&self, instance: Option<&Instance>) -> Option<&Halo4AnalyticLight> {
        let index = instance.map(|i| i.pick.0 as usize)?;
        self.analytic.get(index).and_then(Option::as_ref).filter(|light| !light.is_sun)
    }
}

/// A test's control: probe instances given the cleared probe's
/// `ps_model_sh_lighting` (row 7 `w` 1, no SH) as before
/// [`probe_sh_constants`] was bound, on this thread only.
pub mod control {
    #[cfg(test)]
    thread_local! {
        static CLEARED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Whether this thread's probe instances read the cleared probe's SH.
    pub fn cleared_probe_sh() -> bool {
        #[cfg(test)]
        return CLEARED.with(std::cell::Cell::get);
        #[cfg(not(test))]
        false
    }

    /// Give (`true`) or stop giving (`false`) probe instances the cleared
    /// probe's SH on this thread's draws.
    #[cfg(test)]
    pub fn clear_probe_sh(cleared: bool) {
        CLEARED.with(|cell| cell.set(cleared));
    }
}

/// `ps_model_sh_lighting[8]` for a structure instance's probe `sh`, as
/// `update_cluster_instance_stream_and_determine_lighting_attributes` (M
/// `0x14088ECB0`) sets it: `SetLightmapSHConstants(sh, NULL, 1.0)` (M
/// `0x1408C38F0`), no normal, the confidence 1, so row 7 is `(0, 0, −1, 0)`.
pub fn probe_sh_constants(sh: &blam_sim::scenario::scenario_lightmap_halo4::Sh27) -> [[f32; 4]; 8] {
    blam_sim::render::render_objects_static_lighting_halo4::halo4_pack_sh_constants(sh, None, 1.0)
}

/// `c_structure_renderer::SetAnalyticLightConstants` (M `0x14088AD70`) for
/// one instance's light: the five vectors at id `0x22000F`
/// (`GetAnalyticLightData`): `ps_analytic_light_position` the `stli`
/// instance's origin (w 0), `ps_analytic_light_intensity` its colour ×
/// intensity (w 0, de-gammaed for Analytic instances), the gobo rows (zero:
/// no gobo, so `ps_boolean_using_analytic_light_gobo` stays 0); and
/// `ps_boolean_using_analytic_light` (boolean 1) set. No light: none of it
/// (the booleans 0, the vectors zero, so `add_analytic_light_to_light_data`
/// adds nothing).
pub fn analytic_light_value(light: Option<&Halo4AnalyticLight>, name: &str) -> Option<Gen3Value> {
    match (name, light) {
        ("ps_boolean_using_analytic_light", light) => Some(Gen3Value::Integer(i32::from(light.is_some()))),
        ("ps_analytic_light_position", Some(l)) => Some(Gen3Value::Floats([l.vector[0], l.vector[1], l.vector[2], 0.0])),
        ("ps_analytic_light_intensity", Some(l)) => Some(Gen3Value::Floats([l.colour[0], l.colour[1], l.colour[2], 0.0])),
        ("ps_analytic_light_position" | "ps_analytic_light_intensity", None) => Some(Gen3Value::Floats([0.0; 4])),
        _ => None,
    }
}

impl H4LevelGlobals for H4LevelLighting {
    fn global(&self, name: &str, view: &View, instance: Option<&Instance>) -> Option<Gen3Value> {
        let _ = view;
        let floats = |value: [f32; 4]| Some(Gen3Value::Floats(value));
        let record = self.record(instance);
        let bsp = self.bsp_of(instance, instance.map(|i| i.pick.0 as usize));
        let lighting = bsp.map(|bsp| &bsp.lighting);
        match name {
            // A single-probe instance's vMF (`set_lightmap_vmf_constants`);
            // the default lighting otherwise (`SetDefaultLighting`).
            "ps_lighting_constants" => {
                let vmf = record.and_then(|r| r.probe.as_ref()).map_or(H4_DEFAULT_VMF, |(vmf, _)| *vmf);
                Some(Gen3Value::FloatArray(vmf.to_vec()))
            }
            // A probe instance's SH (`update_cluster_instance_stream_and_
            // determine_lighting_attributes`, M `0x14088ECB0`: the probe's 27
            // halves as floats, `SetLightmapSHConstants(sh, no normal, 1.0)`,
            // so row 7 is `(0, 0, −1, 0)`). Its `w` 0 turns the vMF lobes'
            // diffuse off in the probe modes (`LinearSHClampedCosineConvolution`
            // multiplies by it); the quadratic SH, times the per-vertex
            // visibility, is their diffuse (`CompSH`). Left at the cleared
            // probe (`w` 1, no SH), the lobes lit `static_per_vertex_ao`
            // instances in full: Valhalla's boulders glowed in the cliff's
            // shadow (f15-2129).
            "ps_model_sh_lighting" => match record.and_then(|r| r.probe.as_ref()).filter(|_| !control::cleared_probe_sh()) {
                Some((_, sh)) => Some(Gen3Value::FloatArray(probe_sh_constants(sh).to_vec())),
                None => h4_level_frame_value(&self.exposure, name),
            },
            "ps_bsp_lightmap_compress_constant_1" => lighting.and_then(|l| floats(l.compress_1)),
            "ps_bsp_lightmap_compress_constant_2" => lighting.and_then(|l| floats(l.compress_2)),
            "vs_bsp_lightmap_compress_constant" => lighting.and_then(|l| floats(l.vs_compress)),
            "ps_bsp_lightmap_scale_constants" => lighting.and_then(|l| floats(l.scale_constants)),
            "ps_static_floating_shadow_sharpening" => lighting.and_then(|l| floats(l.floating_shadow_sharpening)),
            // The cascade extents (`.w`) are 0: the engine's own state when
            // floating shadows do not run, which leaves the baked sun.
            "ps_floating_shadow_light_direction" => lighting.and_then(|l| l.sun).and_then(|(direction, _)| floats([direction[0], direction[1], direction[2], 0.0])),
            "ps_floating_shadow_light_intensity" => lighting.and_then(|l| {
                let (_, intensity) = l.sun?;
                let scale = l.scale_constants[0];
                floats([intensity[0] * scale, intensity[1] * scale, intensity[2] * scale, 0.0])
            }),
            "ps_boolean_using_floating_sun" => {
                let sun = record.is_some_and(|r| r.analytical_light_index == blam_sim::scenario::scenario_lightmap_halo4::SUN_ANALYTICAL_LIGHT);
                Some(Gen3Value::Integer(i32::from(sun)))
            }
            // The record's analytic `stli` light (no gobo cube is bound).
            "ps_boolean_using_analytic_light" | "ps_analytic_light_position" | "ps_analytic_light_intensity" => analytic_light_value(self.analytic_of(instance), name),
            "ps_boolean_using_analytic_light_gobo" | "ps_boolean_using_static_lightmap_only" => Some(Gen3Value::Integer(0)),
            "vs_mesh_lightmap_compress_constant" => floats([0.0, 0.0, record.map_or(0.0, |r| r.pervertex_offset as f32), 0.0]),
            "ps_debug_ambient_intensity" => {
                let ambient = lighting.map_or(blam_sim::scenario::scenario_lightmap_halo4::DEBUG_AMBIENT_WITHOUT_LIGHTMAP, |l| l.debug_ambient);
                floats([ambient[0], ambient[1], ambient[2], 0.0])
            }
            // The view's atmosphere (`submit_default_atmosphere`, mode 0):
            // the single-pass transparents fog themselves in their VS.
            name if name.starts_with("s_atmosphere_") => self.exposure.atmosphere_value(name),
            _ => h4_level_frame_value(&self.exposure, name),
        }
    }

    fn texture(&self, name: &str, instance: Option<&Instance>) -> Option<MaterialTexture> {
        // The translated interface names a texture `<name>_texture` (the
        // HLSL `texture_sampler_2d` pair's texture); the engine's names lack
        // it. Without this every lightmap bound the solid stand-in and every
        // per-pixel lightmapped surface lit to exactly 0.
        let name = name.strip_suffix("_texture").unwrap_or(name);
        match name {
            "ps_view_shadow_mask" => return Some(MaterialTexture::frame(SHADOW_MASK_TARGET, SamplerState::point_clamp())),
            "ps_lightmap_sharpen_falloff" => return self.sharpen_falloff.clone(),
            // The screen fog's table (sampler s2), drawn before the
            // transparents that read it ([`H4ViewAtmosphere`]).
            "vs_atmosphere_fog_table" => return Some(MaterialTexture::frame(FOG_TABLE_TARGET, BILINEAR_CLAMP)),
            _ => {}
        }
        let bsp = self.bsp_of(instance, instance.map(|i| i.pick.0 as usize))?;
        bsp.textures.get(name).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the Halo 4 kit: `z11_valhalla`'s per-vertex AO bitmap (a `2D
    /// texture`) bound as `vs_bsp_lightprobe_ao_data` (an array) goes up as
    /// a one-layer array of its own 1024 × 152 texels; the boulder of the
    /// user's shot 314 (BSP instance 889, texels from 141632) reads sun 0
    /// there (before, `BitmapSource` answered the kind mismatch with white:
    /// sun 1). The control: the same image bound as a cube, still a
    /// mismatch, is the 1 × 1 zero stand-in, reported.
    #[test]
    fn valhalla_per_vertex_ao_bitmap_uploads_as_an_array() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_shade::interface::TextureKind as Interface;
        let Some(source) = kit_source(crate::core::game::GameId::Halo4) else {
            eprintln!("valhalla_per_vertex_ao_bitmap_uploads_as_an_array: kit skipped (no Halo 4 kit)");
            return;
        };
        let path = "levels\\multi\\z11_valhalla\\z11_valhalla_z11_valhalla_bsp01_dualvmf_hybrid_vertex_ao_565";
        let bitmap = || BitmapSource { source: source.clone(), path: path.to_owned(), image: 0, kind: Interface::D2Array };
        let OwnedTexture::Bitmap { format, kind, width, height, bytes, .. } = H4Bitmap(bitmap()).load().expect("the AO bitmap loads") else { panic!("the AO bitmap came back as a stand-in") };
        assert_eq!((format, kind, width, height), (BitmapFormat::R5g6b5, blam_render::rasterizer::rasterizer_textures::TextureKind::D2Array(1), 1024, 152));
        let texel = |index: usize| u16::from_le_bytes([bytes[2 * index], bytes[2 * index + 1]]);
        assert!((141_632..141_874).all(|i| texel(i) >> 11 == 0), "the shadowed boulder's vertices read sun 0");
        let control = BitmapSource { kind: Interface::Cube, ..bitmap() }.load().expect("the control loads");
        assert!(
            matches!(control, OwnedTexture::Raw { width: 1, height: 1, ref bytes, .. } if bytes.iter().all(|b| *b == 0)),
            "the control: a cube binding of a 2D image is the zero stand-in"
        );
        assert!(crate::app::model_preview::next::games::halo3::level_frame::kind_mismatches().iter().any(|(p, _, bound)| p == path && bound == "Cube"), "the control's mismatch is reported");
    }
    use blam_render::render::render_stages::TargetFormats;

    /// A level vertex carries its raw second UV (`LevelVertex::texcoord1`) at
    /// `TEXCOORD5`, offset 40, beside the texcoord at 32. The control: under
    /// `second_uv_control`, zero there, as before.
    #[test]
    fn level_vertices_carry_the_raw_second_uv() {
        use blam_sim::geometry::geometry_definitions::{LevelMesh, LevelVertex};
        use blam_tags::math::RealPoint2d;
        use crate::app::model_preview::next::games::halo4::object_frame::second_uv_control;
        let vertex = LevelVertex { texcoord: RealPoint2d { x: 0.5, y: 0.25 }, texcoord1: RealPoint2d { x: 3.5, y: -0.75 }, ..LevelVertex::default() };
        let mesh = LevelMesh { vertices: vec![vertex], ..LevelMesh::default() };
        let float = |bytes: &[u8], at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let bytes = level_vertices(&mesh, None);
        assert_eq!(bytes.len(), H4_LEVEL_STRIDE as usize);
        assert_eq!((float(&bytes, 32), float(&bytes, 36)), (0.5, 0.25), "the texcoord");
        assert_eq!((float(&bytes, 40), float(&bytes, 44)), (3.5, -0.75), "the raw second UV");
        second_uv_control::set_zero(true);
        let control = level_vertices(&mesh, None);
        second_uv_control::set_zero(false);
        assert_eq!((float(&control, 40), float(&control, 44)), (0.0, 0.0), "control: the zero second UV");
    }

    fn names(frame: &FrameDesc) -> Vec<&'static str> {
        frame.stages.iter().map(|stage| stage.name).collect()
    }

    /// Halo 4 uploads `dxn` as BC5_SNORM (the lightmap direction array
    /// reads −1..1); every other format as stored (the control: DXT5, the
    /// intensity array, and the already signed `dxn` twin).
    #[test]
    fn halo4_uploads_dxn_signed() {
        assert_eq!(halo4_upload_format(BitmapFormat::Dxn), BitmapFormat::DxnSnorm);
        assert_eq!(halo4_upload_format(BitmapFormat::DxnSnorm), BitmapFormat::DxnSnorm);
        assert_eq!(halo4_upload_format(BitmapFormat::Dxt5), BitmapFormat::Dxt5);
    }

    /// The game's order: clear, albedo, the mask cleared before static
    /// lighting, transparents far to near, the composite last on the quad
    /// with its own visible set.
    #[test]
    fn the_table_follows_the_games_order() {
        let frame = h4_level_frame(7, DEFAULT_LIT_CLEAR, Vec::new());
        assert_eq!(names(&frame), ["clear", "albedo", "shadow mask", "static lighting", "transparents", "composite"]);
        let stage = |name: &str| frame.stages.iter().find(|stage| stage.name == name).unwrap();
        assert_eq!(stage("albedo").targets.color, [ALBEDO_TARGET, NORMAL_TARGET]);
        assert!(stage("albedo").clear.is_none() && !stage("albedo").depth_read_only);
        assert!(stage("static lighting").depth_read_only && stage("transparents").depth_read_only);
        assert_eq!(stage("static lighting").clear.and_then(|c| c.color), Some(DEFAULT_LIT_CLEAR));
        assert_eq!(stage("shadow mask").clear.and_then(|c| c.color), Some([0.0, 1.0, 1.0, 1.0]), "r 0, g 1, b 1: the baked sun stands");
        assert_eq!(stage("transparents").order, DrawOrder::BackToFront);
        let composite = stage("composite");
        assert_eq!((composite.entry, composite.select.tags), (COMPOSITE, DrawableTags::SCREEN));
        assert_eq!(composite.view.as_ref().and_then(|v| v.visible.as_ref()).map(|v| v.instances.clone()), Some(vec![(7, 1.0)]));
    }

    /// H2AMP's clears (lit (32, 128, 255)/255, shadow mask white) against
    /// Halo 4's, the control: its table is unchanged.
    #[test]
    fn halo2amp_takes_its_own_clears() {
        use crate::core::game::GameId;
        let clear = |frame: &FrameDesc, name: &str| frame.stages.iter().find(|s| s.name == name).and_then(|s| s.clear.and_then(|c| c.color));
        let h2a = with_engine_clears(h4_level_frame(7, default_lit_clear(GameId::Halo2Amp), Vec::new()), GameId::Halo2Amp);
        assert_eq!(clear(&h2a, "static lighting"), Some([32.0 / 255.0, 128.0 / 255.0, 1.0, 0.0]));
        assert_eq!(clear(&h2a, "shadow mask"), Some([1.0; 4]));
        let h4 = with_engine_clears(h4_level_frame(7, default_lit_clear(GameId::Halo4), Vec::new()), GameId::Halo4);
        assert_eq!(clear(&h4, "static lighting"), Some(DEFAULT_LIT_CLEAR), "control");
        assert_eq!(clear(&h4, "shadow mask"), Some([0.0, 1.0, 1.0, 1.0]), "control");
        assert_eq!(names(&h2a), names(&h4), "the same table");
    }

    /// The zone set's override colour, gamma to linear; the default without
    /// it (the control); black on the two reserved map ids.
    #[test]
    fn the_zone_set_picks_the_lit_clear() {
        let c = zone_set_lit_clear(HALO2AMP_LIT_CLEAR, Some([0.5, 1.5, -1.0]), 15030);
        assert!((c[0] - 0.5f64.powf(2.2)).abs() < 1e-6 && c[1] == 1.0 && c[2] == 0.0 && c[3] == 0.0, "{c:?}");
        assert_eq!(zone_set_lit_clear(HALO2AMP_LIT_CLEAR, None, 15030), HALO2AMP_LIT_CLEAR, "control");
        assert_eq!(zone_set_lit_clear(HALO2AMP_LIT_CLEAR, None, 12000), [0.0; 4]);
    }

    /// Layers land after their stage and before the next.
    #[test]
    fn layers_land_at_their_slots() {
        let layer = |name| StageDesc { name, ..StageDesc::default() };
        let frame = h4_level_frame(0, DEFAULT_LIT_CLEAR, vec![(H4Slot::PostLighting, layer("water")), (H4Slot::Decorators, layer("decorators")), (H4Slot::Lights, layer("lights"))]);
        let at = |name| names(&frame).iter().position(|known| *known == name).unwrap();
        assert!(at("clear") < at("decorators") && at("decorators") < at("albedo"), "stage 5 writes the albedo before stage 6");
        assert!(at("static lighting") < at("lights") && at("lights") < at("water") && at("water") < at("transparents"));
    }

    /// The game's formats, each target its own texture.
    #[test]
    fn targets_are_the_games_formats() {
        let frame = h4_level_frame(0, DEFAULT_LIT_CLEAR, Vec::new());
        let formats = TargetFormats::scene(&frame);
        assert_eq!(formats.of(ALBEDO_TARGET), Some(wgpu::TextureFormat::Rgba8UnormSrgb));
        assert_eq!(formats.of(NORMAL_TARGET), Some(wgpu::TextureFormat::Rgb10a2Unorm));
        assert_eq!(formats.of(SHADOW_MASK_TARGET), Some(wgpu::TextureFormat::Rgb10a2Unorm));
        assert_eq!(frame.target_size(3, [800, 600]), Some([FOG_TABLE_SIDE; 2]));
    }

    /// Every lit entry names a kit technique but vertex colour lighting,
    /// which takes the deviation; a technique the shader lacks does too (the
    /// control: one it has is kept).
    #[test]
    fn entries_name_techniques_or_take_the_deviation() {
        assert_eq!(entry_technique(Halo4Entry::StaticPerPixelFloatingShadow), Some("static_per_pixel_floating_shadow"));
        assert_eq!(entry_technique(Halo4Entry::VertexColorLighting), None);
        assert_eq!(structure_technique(Halo4Entry::VertexColorLighting, &mut |_| true), ("static_probe", true));
        assert_eq!(structure_technique(Halo4Entry::StaticPerVertex, &mut |t| t == "static_per_vertex"), ("static_per_vertex", false));
        assert_eq!(structure_technique(Halo4Entry::StaticPerVertex, &mut |_| false), ("static_probe", true));
        assert_eq!(cluster_entry(true, false), Halo4Entry::StaticPerPixel);
        assert_eq!(cluster_entry(true, true), Halo4Entry::StaticPerVertex);
        assert_eq!(cluster_entry(false, false), Halo4Entry::VertexColorLighting);
    }

    /// A level draw's globals: the BSP's compress constants and sun, the
    /// probe's vMF, the per-vertex offset, the sun flag; the default
    /// lighting and debug ambient without a lightmap.
    #[test]
    fn level_globals_follow_the_bsp_and_instance() {
        let mut lighting = Halo4BspLighting { compress_1: [1.0, 2.0, 3.0, 4.0], scale_constants: [2.0, 0.3, 0.0, 0.0], sun: Some(([0.0, 0.0, -1.0], [1.0, 2.0, 3.0])), ..Halo4BspLighting::default() };
        lighting.debug_ambient = [0.0; 3];
        let probe = [[9.0; 4]; 4];
        let record = Halo4InstanceLighting {
            entry: Halo4Entry::StaticProbe,
            analytical_light_index: blam_sim::scenario::scenario_lightmap_halo4::SUN_ANALYTICAL_LIGHT,
            pervertex_offset: 17,
            pervertex_block: None,
            probe: Some((probe, [[0.0; 9]; 3])),
            has_uvs: false,
        };
        let level = H4LevelLighting {
            bsps: HashMap::from([(0, H4BspBindings { lighting, textures: HashMap::new() })]),
            instances: vec![Some((0, record)), None],
            sharpen_falloff: None,
            analytic: vec![Some(Halo4AnalyticLight { vector: [1.0, 2.0, 3.0], colour: [4.0, 5.0, 6.0], is_sun: false, index: 2 }), None],
            exposure: Arc::new(H4Exposure::new(2.0, 1.0)),
        };
        let instance = |pick: u32, cluster| Instance {
            mesh: blam_render::render::render_mesh::MeshId(0),
            transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
            lighting: blam_render::render::render_instance::InstanceLighting::None,
            cubemap: None,
            fade: Default::default(),
            cluster,
            tags: DrawableTags::INSTANCE,
            pick: blam_render::render::render_instance::PickId(pick),
        };
        let view = View::default();
        let lit = instance(0, Some((0, 0)));
        assert_eq!(level.global("ps_bsp_lightmap_compress_constant_1", &view, Some(&lit)), Some(Gen3Value::Floats([1.0, 2.0, 3.0, 4.0])));
        assert_eq!(level.global("ps_floating_shadow_light_intensity", &view, Some(&lit)), Some(Gen3Value::Floats([2.0, 4.0, 6.0, 0.0])));
        assert_eq!(level.global("ps_lighting_constants", &view, Some(&lit)), Some(Gen3Value::FloatArray(probe.to_vec())));
        assert_eq!(level.global("vs_mesh_lightmap_compress_constant", &view, Some(&lit)), Some(Gen3Value::Floats([0.0, 0.0, 17.0, 0.0])));
        assert_eq!(level.global("ps_boolean_using_floating_sun", &view, Some(&lit)), Some(Gen3Value::Integer(1)));
        assert_eq!(level.global("ps_debug_ambient_intensity", &view, Some(&lit)), Some(Gen3Value::Floats([0.0; 4])));
        // A cluster part of a BSP with no bindings: default lighting, the
        // debug ambient, no sun.
        let unlit = instance(1, Some((5, 0)));
        assert_eq!(level.global("ps_lighting_constants", &view, Some(&unlit)), Some(Gen3Value::FloatArray(H4_DEFAULT_VMF.to_vec())));
        assert_eq!(level.global("ps_debug_ambient_intensity", &view, Some(&unlit)), Some(Gen3Value::Floats([0.2, 0.2, 0.3, 0.0])));
        assert_eq!(level.global("ps_boolean_using_floating_sun", &view, Some(&unlit)), Some(Gen3Value::Integer(0)));
        assert_eq!(level.global("ps_bsp_lightmap_compress_constant_1", &view, Some(&unlit)), None);
        assert!(level.texture("ps_view_shadow_mask", Some(&unlit)).is_some_and(|t| t.frame_target() == Some(SHADOW_MASK_TARGET)));
        // The analytic `stli` light of instance 0; none (the control) for 1.
        assert_eq!(level.global("ps_boolean_using_analytic_light", &view, Some(&lit)), Some(Gen3Value::Integer(1)));
        assert_eq!(level.global("ps_analytic_light_position", &view, Some(&lit)), Some(Gen3Value::Floats([1.0, 2.0, 3.0, 0.0])));
        assert_eq!(level.global("ps_analytic_light_intensity", &view, Some(&lit)), Some(Gen3Value::Floats([4.0, 5.0, 6.0, 0.0])));
        assert_eq!(level.global("ps_boolean_using_analytic_light", &view, Some(&unlit)), Some(Gen3Value::Integer(0)));
        assert_eq!(level.global("ps_analytic_light_intensity", &view, Some(&unlit)), Some(Gen3Value::Floats([0.0; 4])));
        // The view's exposure, not the preview's (the control: 2 stops is
        // not the preview's 1).
        let Some(Gen3Value::Floats(exposure)) = level.global("ps_view_exposure", &view, Some(&lit)) else { panic!("no exposure") };
        assert!((exposure[2] - 4.0 / 1.493_801_6).abs() < 1e-5 && exposure[1] == 8.0);
        assert_ne!(level.global("ps_view_exposure", &view, Some(&lit)), h4_frame_value("ps_view_exposure"));
    }

    /// The exposure follows its last `set`; the sun's analytic record
    /// is the floating shadow's, never an analytic light (the control).
    #[test]
    fn the_exposure_follows_the_view() {
        let exposure = H4Exposure::new(0.0, 1.0);
        let at = |e: &H4Exposure| match e.value("ps_view_exposure") {
            Some(Gen3Value::Floats(v)) => v[0],
            _ => f32::NAN,
        };
        let dark = at(&exposure);
        exposure.set(1.0, 0.5);
        assert!((at(&exposure) - 2.0 * dark).abs() < 1e-6, "one stop doubles it");
        let Some(Gen3Value::Floats(illum)) = exposure.value("ps_view_self_illum_exposure") else { panic!("no self-illumination exposure") };
        assert!(illum[0] == 0.5 && (illum[1] - 0.5 * 2.0 * dark).abs() < 1e-6 && illum[3] == 1.0);
        assert_eq!(exposure.value("ps_lighting_constants"), None);
        assert!((exposure.dark_exposure() - at(&exposure)).abs() < 1e-7);
        let sun = Halo4AnalyticLight { vector: [0.0, 0.0, 1.0], colour: [1.0; 3], is_sun: true, index: 0xFFFF };
        let level = H4LevelLighting { bsps: HashMap::new(), instances: vec![None], sharpen_falloff: None, analytic: vec![Some(sun)], exposure: Arc::new(exposure) };
        let instance = Instance {
            mesh: blam_render::render::render_mesh::MeshId(0),
            transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
            lighting: blam_render::render::render_instance::InstanceLighting::None,
            cubemap: None,
            fade: Default::default(),
            cluster: None,
            tags: DrawableTags::INSTANCE,
            pick: blam_render::render::render_instance::PickId(0),
        };
        assert_eq!(level.global("ps_boolean_using_analytic_light", &View::default(), Some(&instance)), Some(Gen3Value::Integer(0)));
    }

    /// A level's objects and sky (`H4ExposedGlobals`) fog their single-pass
    /// transparents with the view's atmosphere and bind its fog table, as
    /// the structure does; with the Fog layer hidden none of them does, and
    /// the fog flag is off. The controls: the object view's globals alone
    /// (`h4_frame_value`) answer no atmosphere, and showing the layer again
    /// brings it back.
    #[test]
    fn objects_take_the_views_fog_and_the_fog_layer_hides_it() {
        struct Plain;
        impl H4LevelGlobals for Plain {
            fn global(&self, name: &str, _: &View, _: Option<&Instance>) -> Option<Gen3Value> {
                h4_frame_value(name)
            }
        }
        let exposure = Arc::new(H4Exposure::new(0.0, 1.0));
        let mut constants = [[0.0; 4]; 7];
        constants[0] = [0.5, 0.25, -10.0, 90.0];
        exposure.set_atmosphere(Some(H4ViewAtmosphere { constants, fog_light: true }));
        let objects = H4ExposedGlobals { inner: Arc::new(Plain), exposure: exposure.clone() };
        let view = View::default();
        assert_eq!(Plain.global("s_atmosphere_constant_0", &view, None), None, "the control: the object view has no atmosphere");
        assert_eq!(objects.global("s_atmosphere_constant_0", &view, None), Some(Gen3Value::Floats(constants[0])));
        assert_eq!(objects.global("s_atmosphere_fog_enable", &view, None), Some(Gen3Value::Integer(1)));
        assert_eq!(objects.global("s_atmosphere_fog_light_enable", &view, None), Some(Gen3Value::Integer(1)));
        assert!(objects.texture("vs_atmosphere_fog_table_texture", None).is_some_and(|t| t.frame_target() == Some(FOG_TABLE_TARGET)));
        assert!(exposure.atmosphere_on());
        exposure.set_fog_hidden(true);
        assert!(!exposure.atmosphere_on());
        assert_eq!(objects.global("s_atmosphere_fog_enable", &view, None), Some(Gen3Value::Integer(0)));
        assert_eq!(objects.global("s_atmosphere_constant_0", &view, None), Some(Gen3Value::Floats([0.0; 4])));
        assert_eq!(exposure.atmosphere_value("s_atmosphere_fog_light_enable"), Some(Gen3Value::Integer(0)));
        exposure.set_fog_hidden(false);
        assert_eq!(objects.global("s_atmosphere_constant_0", &view, None), Some(Gen3Value::Floats(constants[0])), "shown again: the view's");
    }
}
