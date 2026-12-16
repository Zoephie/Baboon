//! Halo 4's decorators on the wgpu renderer: H4-A's rebuild
//! (`structure_bsp_build_decorators_from_scenario` M `0x1401572A0`: per
//! cluster blocks, one 16-byte instance buffer per set, the light baked in as
//! RGBk) drawn as the game draws them, then moved into the light.
//!
//! # Stage 5: the draw (`c_structure_renderer::render_decorators`, M `0x1408FA170`)
//!
//! Each set draws with explicit shader `[47, 70, 71, 72, 73, 82, 203]`
//! `[render shader]` (`rasterizer_globals.explicit shaders`, read through
//! [`h4_explicit_path`]), entry 0 (the `_default` technique's `decorator`
//! pass), z mode 0 (test and write), colour write 15 on target 0, blend 0,
//! cull mode 1 for a two-sided set (`render flags` bit 0),
//! else 2; the set's `texture` at slot 0. The pixel stage returns
//! `PackRGBk(texture × light)` into the albedo target: the light is in the
//! vertex stage (the instance's baked RGBk plus the sun term), the exposure
//! is stage 12's.
//!
//! # Stencil (read in M)
//!
//! `render_decorators` sets mode 9, but each LOD draw replaces it:
//! `c_decorator_lod_renderer::render` (M `0x1408F9E20`) calls
//! `rasterizer_stipple_set_fade_byte(fade·255, 160, inverted)` (M
//! `0x140909740`), which sets `set_stencil_mode_with_value(16 + 4·inverted,
//! 0xA0 | (fade·255 >> 4))` (M `0x140858420`). Mode 16: GREATER_EQUAL, read
//! mask 0x0F, write mask 0xF0, REPLACE; mode 20 the same with LESS_EQUAL (the
//! depth-stencil builder M `0x140909010` takes bits 7–14 as the write mask,
//! 15–22 the read mask). Bits 0–3 hold the stipple pattern
//! (`rasterizer_stipple_initialize`, run before the frame's clear, which
//! clears colour alone: flags 1), so the fade is a 16-level dissolve; bits
//! 4–7 take 0xA. The structure clears them: `draw_visible_structure` (M
//! `0x14088BAD0`) calls `set_fade_byte(255, 0, 0)` (mode 16, reference 0x0F),
//! `render_instance_mesh_part` (M `0x14088CAC0`) `set_fade_byte(fade, 0xA0 if
//! the material is single pass else 0, 0)`, objects their own value. Stage 12
//! then composites where bit 7 is set: decorators and single-pass parts.
//! Here the stipple stage ([`stipple_stage`], explicit 45's four passes)
//! writes the pattern after the clear; each decorator draw takes mode 16 or
//! 20 and its reference from the frame's view ([`lod_draw`]) — the
//! reference per draw needs the executor change in the notes (Lead); until
//! it lands every draw takes the stage's 0xAF (whole). The albedo stage
//! draws at reference 0 ([`albedo_stencil`]): where the pattern is above 0
//! its mode 16 test fails, so the structure's own reference (0x0F) is
//! needed there too (Lead).
//!
//! The instance input (`s_decorator_instance_input`, DX11) is Reach's, so the
//! vertex records are Reach's ([`reach::decorators`]'s `expand_block`, the
//! CPU expansion of each block: the renderer has one vertex stream), but for
//! the rotation's normalisation: H4-A packs `round(q·√scale·127/√5)`
//! (`compress_placement` M `0x140155830`), so `|q|² = scale/5` and the vertex
//! compression multiplies 5 back (the GL preview's `InstanceLayout::Halo4`).
//!
//! # Constants
//!
//! - per BSP (`render_decorators`' per-cluster sun, ids 0x17000C / 0x17000D):
//!   with the `Lbsp` floating-shadow flag (0x200) the direction is −(Lbsp
//!   +36) with `w = 1/max(dir.z, 0.001)` and the intensity the mean of
//!   `Lbsp +48..+56` over π on all three; else (0, 0, 1) and 0
//!   ([`decorator_sun`]);
//! - per set (ids 0x490003 ← dctr +100, 0x490004 ← +116, 0x4A0000 ← +132):
//!   `translucency` = (translucency A, B, C, translucency), `wave_flow` =
//!   (wavelength X, Y, wave speed, wave frequency), `contrast` = (shaded
//!   dark, shaded bright, unused1), as the loose tag holds them (the load's
//!   postprocess of A–C is not run: only the simple lights read them, which
//!   MCC never fills, 2-h4 §8.4);
//! - per block (id 0x490000): `instance_compression_offset/scale` = its
//!   bounds' min and size.
//!
//! # LOD (read: `render_decorators` M `0x1408FA170`)
//!
//! Per view `S = T / max(0.785, 1.718673·f)`: `T` the current throttle's
//! `decorator fade dist scale` (`sub_1408883E0`: the scenario's
//! `performance throttles` (+1896), else `rasterizer_globals.default
//! performance throttles` (+1836), else the built-in 1.0; element 0 for one
//! view; 0 draws no decorator), `f` =
//! `rasterizer_camera_get_fov_pixel_linear_scale` (M `0x140849A30`) =
//! `max(0.001, tan(vfov/2)·(H/h + W/w, integer divisions)·0.5)`, `H`, `W`
//! the backbuffer's size (1 and 1 for a whole-screen view). A
//! block is culled past `(1 − early cull)(radius + S·end point3)` (end 0:
//! never) from its sphere's centre ([`block_culled`]); its LOD is the first
//! `n` with `S·end n` > that distance (`end 0` = 0 on LOD 0: LOD 0 whole),
//! faded by `1 − clamp((d − S·start n)/(S·end n − S·start n))`, with LOD
//! `n + 1` also drawn (inverted) past `S·start n` ([`decorator_lod`]); each
//! LOD draws its own model (`Base`, `Lod2..4`). A draw the view leaves out
//! collapses (its compressions 0).
//!
//! # Wind (read: `sub_1403C2830` update, `sub_1416B39D0` setup)
//!
//! The camera BSP's `structure bsps[i].wind` (+88), else globals `default
//! wind settings`; one state for the game, stepped by the frame time:
//! `t += dt`; `direction(t)` degrees, `speed(t)`; `bend`, `oscillation`,
//! `frequency` of the scaled speed; `scroll −= (sin, cos)·frequency·dt` in 20 bits;
//! `wind_data = (scroll / 2²⁰, 1/gust size, 0)`, `wind_data2 = (sin·bend,
//! cos·bend, oscillation, t)`; the gust bitmap (else `rasterizer_globals`
//! default bitmap 10) on the wind texture ([`H4WindClock`]). The preview
//! steps at 1/30 s; every function is evaluated at range 0.5, and the speed
//! feeds the other three ÷ 6.818182 ÷ 200 (read).
//!
//! Left as the preview has them [deviations named]: the simple lights
//! (`v_simple_light_count` 0, MCC's own state, 2-h4 §8.4); `instance_data` 0
//! and no decimation (render flag 2: the game draws `int(N·a)` strip indices
//! per instance, which the per-block CPU expansion cannot cut).
//!
//! # Stage 12: the single-pass composite (`apply_lightmap_shadows_to_single_pass`, M `0x1408B55C0`)
//!
//! Read: explicit 144 (`shadow_single_pass_apply`), vertex type 7 (the
//! screen), entry 0; alpha blend 0 (opaque), z mode 2 (no depth test), stencil
//! mode 25 (`byte_1424A11CD`, 1), cull mode 1, colour write 15; slot 0 the
//! shadow mask (surface 2), slot 1 the albedo (surface 13), onto the
//! accumulation (`setup_targets_static_lighting`), after static lighting.
//! Stencil mode 25: EQUAL, KEEP, read mask 0x80, write mask 0, reference
//! 0x80. Its pixel stage writes `(UnpackRGBk(albedo) · shadow · exposure.r,
//! 0)`.

use std::sync::Arc;

use blam_sim::decorators::decorator_bake_halo4::{Halo4BspDecorators, Halo4DecoratorBlock};
use blam_sim::decorators::decorator_bake_reach::{ReachDecoratorBlock, ReachDecoratorSetDefinition};
use blam_sim::tag_files::BackendTags;
use blam_tags::render_model::{DecoratorSubpartGeometry, extract_decorator_subparts};

use super::fog::{fog_layout, fog_quad};
use super::level_frame::{ALBEDO_TARGET, SHADOW_MASK_TARGET};
use super::shaders::H4Shaders;
use blam_sim::render_methods::render_method_types::Gen3Value;
use crate::app::model_preview::h4::lighting::h4_frame_value;
use blam_shade::shader_compiler::material_shader_halo4::ExplicitStage;
use crate::app::model_preview::h4::materials::shaders::h4_explicit_path;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::DepthConvention;
use blam_render::render::views::render_player_view::BitmapSource;
use blam_render::render::views::render_player_view::constant_texture;
use blam_render::render_methods::render_method_submit::MemberValue;
use blam_render::render_methods::render_method_submit::patch_stage;
use blam_render::render_methods::render_method_submit::write_member;
use blam_render::decorators::decorators_reach::level::decorator_layout;
use blam_render::decorators::decorators_reach::level::expand_block;
use blam_render::decorators::decorators_reach::level::DECORATOR_STRIDE;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::rasterizer_states::StencilKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_sim::math::bounds::Aabb;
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
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetSet;
use blam_shade::hlsl::emit::{Backend, Stage, TranslateOptions, link, translate};
use blam_shade::interface::{TextureKind as InterfaceTextureKind, WgpuInterface};
use crate::core::source::TagSource;

/// The decorator stage's entry.
pub const DECORATOR: EntryName = EntryName("halo4_decorator");
/// Stage 12's entry.
pub const SINGLE_PASS_COMPOSITE: EntryName = EntryName("halo4_single_pass_composite");

/// `render_decorators`' explicit shaders by `render shader` (2-h4 §6.3).
pub const DECORATOR_EXPLICIT: [usize; 7] = [47, 70, 71, 72, 73, 82, 203];
/// `shadow_single_pass_apply`.
pub const SINGLE_PASS_APPLY_EXPLICIT: usize = 144;

/// The structure's mode 16 reference (`set_fade_byte(255, 0, 0)`: value 0,
/// fade nibble 15), which passes over any stipple value.
pub const ALBEDO_STENCIL_REFERENCE: u32 = 0x0F;

/// A whole decorator's mode 16 reference (`0xA0 | 255 >> 4`), and mode 25's.
pub const DECORATOR_STENCIL_REFERENCE: u32 = 0xAF;
pub const COMPOSITE_STENCIL_REFERENCE: u32 = 0x80;

/// The pick kind of a decorator block (kinds are 4 bits; the H4 sky is 14).
pub const DECORATOR_PICK_KIND: u8 = 15;

/// Expanded bytes past which blocks are left out (and counted).
pub const DECORATOR_BYTES_LIMIT: u64 = 768 << 20;

/// The vertex compression that multiplies `|q|² = scale/5` back.
pub const VERTEX_SCALE: f32 = 5.0;

/// Halo 4's stencil modes the decorators use (read: `set_stencil_mode` M
/// `0x140857E90` for 9 and 25, `set_stencil_mode_with_value` M `0x140858420`
/// for 16 and 20); any other is none here.
pub fn h4_stencil_mode(mode: u8) -> StencilKey {
    use wgpu::{CompareFunction as C, StencilOperation as O};
    let state = |compare, pass_op, read_mask, write_mask| {
        let face = wgpu::StencilFaceState { compare, fail_op: O::Keep, depth_fail_op: O::Keep, pass_op };
        StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask, write_mask })
    };
    match mode {
        9 => state(C::Always, O::Replace, 0x00, 0xA0),
        16 => state(C::GreaterEqual, O::Replace, 0x0F, 0xF0),
        20 => state(C::LessEqual, O::Replace, 0x0F, 0xF0),
        25 => state(C::Equal, O::Keep, 0x80, 0x00),
        _ => StencilKey::NONE,
    }
}

/// The stencil an ordinary albedo draw takes: mode 16, as the structure's
/// `set_fade_byte(255, 0, 0)` (M `0x14088BAD0`) sets it, clearing bits 4–7
/// where it draws, at [`ALBEDO_STENCIL_REFERENCE`] (the compose sets it on
/// the albedo stage).
pub fn albedo_stencil() -> StencilKey {
    h4_stencil_mode(16)
}

/// The decorators' state: depth tested and written, stencil mode 16, back
/// faces culled unless two sided, target 0 alone written, opaque (the
/// shader clips at its 0.5 alpha test).
pub fn decorator_state(two_sided: bool) -> PassState {
    PassState {
        depth_write: true,
        cull: if two_sided { CullKey::NONE } else { CullKey::BACK },
        stencil: h4_stencil_mode(16),
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8, 0, 0, 0],
        ..PassState::default()
    }
}

/// Stage 12's state: opaque, no depth test, stencil mode 25.
pub fn composite_state() -> PassState {
    PassState {
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        stencil: h4_stencil_mode(25),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    }
}

/// Stage 5's decorator draw: into the albedo with the depth, a whole
/// decorator's mode 16 reference.
pub fn decorator_stage() -> StageDesc {
    StageDesc {
        name: "decorators",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![ALBEDO_TARGET], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::DECORATOR, pass: PassFilter::All },
        entry: DECORATOR,
        stencil_reference: DECORATOR_STENCIL_REFERENCE,
        ..StageDesc::default()
    }
}

/// Stage 12 on scene instance `quad`: onto the accumulation, the depth
/// attached read-only for the stencil test, mode 25's reference; its own
/// visible set (the pass reads no view).
pub fn composite_stage(quad: u32) -> StageDesc {
    let visible = blam_render::render::render_visibility::VisibleSet { instances: vec![(quad, 1.0)], objects: Vec::new() };
    StageDesc {
        name: "single-pass composite",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
        entry: SINGLE_PASS_COMPOSITE,
        stencil_reference: COMPOSITE_STENCIL_REFERENCE,
        depth_read_only: true,
        view: Some(Arc::new(StageView { view: View::default(), visible: Some(visible), viewport: None })),
        ..StageDesc::default()
    }
}

/// The per-BSP sun the decorators read (module doc): `(direction with w,
/// intensity)`.
pub fn decorator_sun(baked: Option<([f32; 3], [f32; 3])>) -> ([f32; 4], [f32; 4]) {
    match baked {
        Some((d, i)) => {
            let dir = [-d[0], -d[1], -d[2]];
            let m = (i[0] + i[1] + i[2]) / 3.0 / std::f32::consts::PI;
            ([dir[0], dir[1], dir[2], 1.0 / dir[2].max(0.001)], [m, m, m, 0.0])
        }
        None => ([0.0, 0.0, 1.0, 1.0], [0.0; 4]),
    }
}

/// `rasterizer_camera_get_fov_pixel_linear_scale` for `view` (module doc):
/// the vertical fov from the projection (`1 / [1][1]` = tan(vfov/2)).
/// The game's `1080` and `1920` are the backbuffer's height and width
/// (MCC tag_test globals `0x14246EA74`, `n1280`: written at startup, 1080
/// and 1920 by default), divided by the camera window's: a whole-screen
/// view has 1 and 1 whatever the resolution, so the preview's view (the
/// whole screen of its game) takes 1 and 1. Dividing the literals by the
/// preview viewport's size gave 2 + 2 in a small panel (decorators gone at
/// half their distance) and 0 + 0 on a large one.
#[cfg(test)]
pub fn fov_pixel_linear_scale(view: &View) -> f32 {
    fov_pixel_linear_scale_of(1.0 / view.projection[1][1].max(1e-6))
}

/// [`fov_pixel_linear_scale`] of a view whose `tan(vfov/2)` is `tan_half`.
pub fn fov_pixel_linear_scale_of(tan_half: f32) -> f32 {
    let sum = WHOLE_SCREEN_WIDTH_RATIO + WHOLE_SCREEN_HEIGHT_RATIO;
    (tan_half * sum as f32 * 0.5).max(0.001)
}

/// `tan(vfov/2)` a decorator's LOD measures with: `lens` where the draws
/// have one ([`H4DecoratorWind::lens`], an object preview's), else
/// `view`'s, `1 / projection[1][1]` (a level's free camera). The object
/// preview's view is no such projection: its `[1][1]` is the clip offset
/// times the perspective (0 centred), which read as a lens measured every
/// block a million times as far, and culled every faded level.
pub fn decorator_tan_half_fov(lens: Option<f32>, view: &View) -> f32 {
    lens.unwrap_or_else(|| 1.0 / view.projection[1][1].max(1e-6))
}

/// Backbuffer over window width (an integer division) for a whole-screen view.
pub const WHOLE_SCREEN_WIDTH_RATIO: i32 = 1;
/// Backbuffer over window height for a whole-screen view.
pub const WHOLE_SCREEN_HEIGHT_RATIO: i32 = 1;

/// `S` (module doc) for throttle `t` and fov scale `f`.
pub fn lod_scale(t: f32, f: f32) -> f32 {
    t / (1.718_672_9 * f).max(0.785)
}

/// The LOD fields of one set: start and end of each level, early cull.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DecoratorLods {
    pub starts: [f32; 4],
    pub ends: [f32; 4],
    pub early_cull: f32,
}

impl DecoratorLods {
    pub fn of(definition: &ReachDecoratorSetDefinition, early_cull: f32) -> Self {
        DecoratorLods { starts: std::array::from_fn(|k| definition.lods[k].start), ends: std::array::from_fn(|k| definition.lods[k].end), early_cull }
    }
}

/// Whether a block at `distance` from the camera (its sphere's centre) is
/// culled: `(1 − early cull)(radius + S·end3)`, `end3` 0 never.
pub fn block_culled(lods: &DecoratorLods, radius: f32, distance: f32, s: f32) -> bool {
    let end = if s * lods.ends[3] == 0.0 { f32::MAX } else { s * lods.ends[3] };
    distance > (1.0 - lods.early_cull) * (radius + end)
}

/// `render_decorators`' LOD choice at `distance`: the level, its fade, and
/// whether the next level draws too (inverted); `None` past the last end.
pub fn decorator_lod(lods: &DecoratorLods, distance: f32, s: f32) -> Option<(usize, f32, bool)> {
    let mut n = 0;
    let end = loop {
        let end = s * lods.ends[n];
        if end == 0.0 && n == 0 {
            return Some((0, 1.0, false));
        }
        if end > distance {
            break end;
        }
        n += 1;
        if n > 3 {
            return None;
        }
    };
    let start = s * lods.starts[n];
    let fade = 1.0 - ((distance - start) / (end - start)).clamp(0.0, 1.0);
    Some((n, fade, distance > start && n < 3))
}

/// How LOD `level` draws for `choice` (`c_decorator_lod_renderer::render`):
/// `Some((inverted, reference))` for the chosen level (mode 16) and its next
/// (mode 20, inverted), the reference `0xA0 | (fade·255 >> 4)`
/// (`rasterizer_stipple_set_fade_byte(fade·255, 160, inverted)`); `None`
/// for any other level.
pub fn lod_draw(level: usize, choice: Option<(usize, f32, bool)>) -> Option<(bool, u32)> {
    let (n, fade, next) = choice?;
    let reference = 0xA0 | (((fade * 255.0) as i32).min(255) as u32 >> 4);
    if level == n {
        Some((false, reference))
    } else if next && level == n + 1 {
        Some((true, reference))
    } else {
        None
    }
}

/// The stipple pattern `rasterizer_stipple_initialize` (M `0x140909420`)
/// writes into stencil bits 0–3 with explicit 45 `stencil_stipple`, four
/// passes (write masks 1, 2, 4, 8; `ps_block_size` 2, 2, 1, 1; `ps_odd_bits`
/// 0, 1, 0, 1; mode 1: ALWAYS, REPLACE, reference 0xFF): at pixel `(x, y)`.
#[cfg(test)]
pub fn stipple_pattern(x: u32, y: u32) -> u32 {
    ((y >> 1) & 1) | ((((x ^ y) >> 1) & 1) << 1) | ((y & 1) << 2) | (((x ^ y) & 1) << 3)
}

/// The four stipple passes' `(write mask, ps_block_size, ps_odd_bits)`.
pub const STIPPLE_PASSES: [(u32, f32, bool); 4] = [(1, 2.0, false), (2, 2.0, true), (4, 1.0, false), (8, 1.0, true)];

/// The stipple stage's entry.
pub const STIPPLE: EntryName = EntryName("halo4_stipple");

/// One stipple pass's state: no colour, no depth, stencil mode 1 with its
/// write mask.
pub fn stipple_state(write_mask: u32) -> PassState {
    use wgpu::{CompareFunction as C, StencilOperation as O};
    let face = wgpu::StencilFaceState { compare: C::Always, fail_op: O::Keep, depth_fail_op: O::Keep, pass_op: O::Replace };
    PassState {
        depth_write: false,
        depth_compare: CompareKey::new(C::Always),
        stencil: StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 0, write_mask }),
        cull: CullKey::NONE,
        write_mask: [0; 4],
        ..PassState::default()
    }
}

/// One of explicit 45's four passes as a material on the screen quad.
pub struct H4StipplePass {
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Vec<ShaderStage>,
    block_size: f32,
    odd_bits: bool,
}

impl H4StipplePass {
    /// The four passes (one translation, four states).
    pub fn all(shaders: &mut H4Shaders, source: &TagSource) -> Result<Vec<Self>, String> {
        let reader = TagReader::new(source);
        let vertex_path = h4_explicit_path(&reader, 45, ExplicitStage::Vertex)?;
        let pixel_path = h4_explicit_path(&reader, 45, ExplicitStage::Pixel)?;
        let (stages, vertex, fragment, interface) = translated_pass(shaders, &vertex_path, &pixel_path, "_default", ("screen", "screen"), &[], &|_| 0, "halo4 stencil stipple")?;
        Ok(STIPPLE_PASSES
            .iter()
            .map(|&(mask, block_size, odd_bits)| H4StipplePass {
                pass: PassRef { vertex, fragment: Some(fragment), layout: fog_layout().id(), interface: Some(interface.clone()), state: stipple_state(mask) },
                interface: interface.clone(),
                stages: stages.clone(),
                block_size,
                odd_bits,
            })
            .collect())
    }
}

impl MaterialPasses for H4StipplePass {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == STIPPLE).then(|| self.pass.clone())
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = (entry, draw);
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            match member.name.as_str() {
                "ps_block_size" => write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::Floats([self.block_size; 4]))),
                "ps_odd_bits" => write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::Integer(i32::from(self.odd_bits)))),
                _ => {}
            }
        }
        bytes
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The stipple stage on scene instance `quad` (four parts, one per pass),
/// before the decorators: depth attached for its stencil, reference 0xFF.
pub fn stipple_stage(quad: u32) -> StageDesc {
    let visible = blam_render::render::render_visibility::VisibleSet { instances: vec![(quad, 1.0)], objects: Vec::new() };
    StageDesc {
        name: "stipple",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![ALBEDO_TARGET], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
        entry: STIPPLE,
        stencil_reference: 0xFF,
        view: Some(Arc::new(StageView { view: View::default(), visible: Some(visible), viewport: None })),
        ..StageDesc::default()
    }
}

/// A `.wind` tag as the update reads it (+0 direction, +20 speed, +40 bend,
/// +60 oscillation, +80 frequency, +100 gust size, +116 the gust bitmap).
#[derive(Debug, Clone, Default)]
pub struct H4Wind {
    pub direction: Option<blam_tags::TagFunction>,
    pub speed: Option<blam_tags::TagFunction>,
    pub bend: Option<blam_tags::TagFunction>,
    pub oscillation: Option<blam_tags::TagFunction>,
    pub frequency: Option<blam_tags::TagFunction>,
    pub gust_size: f32,
    pub gust_bitmap: Option<String>,
}

impl H4Wind {
    pub fn read(tag: &blam_tags::TagFile) -> Self {
        let root = tag.root();
        let function = |name: &str| root.descend(name).and_then(|holder| blam_sim::math::function_definitions::tag_function_at(&holder, "Mapping"));
        H4Wind {
            direction: function("direction"),
            speed: function("speed"),
            bend: function("bend"),
            oscillation: function("oscillation"),
            frequency: function("frequency"),
            gust_size: root.read_real("gust size").unwrap_or(0.0),
            gust_bitmap: root.read_tag_ref_path("gust noise bitmap").map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()),
        }
    }

    fn eval(function: &Option<blam_tags::TagFunction>, input: f32) -> f32 {
        function.as_ref().map_or(0.0, |f| f.evaluate(input, WIND_RANGE))
    }
}

/// The range every wind function is evaluated at (`xmm2` = 0.5,
/// `flt_141888C10`, before each call in M `0x1403C2830`).
pub const WIND_RANGE: f32 = 0.5;

/// The speed's scale before it feeds bend, oscillation and frequency: ÷
/// 6.818182 ÷ 200 (M `0x1403C2957`, `0x1403C2962`).
pub fn wind_speed_input(speed: f32) -> f32 {
    speed / 6.818_182 / 200.0
}

/// The preview's wind step (the game's is its frame time).
pub const WIND_STEP: f32 = 1.0 / 30.0;

/// How a game's `s_wind_definition::update` steps the gust scroll. The rest
/// of the update is the same in Halo 3, ODST, Reach and Halo 4: the time
/// (`whole + frac16/65536`) feeds the direction (degrees) and speed, the
/// speed ÷ 6.818182 ÷ 200 feeds bend, oscillation and frequency, every
/// function at range 0.5; `wind_data = (scroll/2²⁰, 1/gust size, 0)`,
/// `wind_data2 = (sin·bend, cos·bend, oscillation, time)`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WindRule {
    /// Halo 3 / ODST (`halo3.dll` M `0x1806008F8`, read by H3-DECO; Ares'
    /// `s_wind_definition::update`): `scroll += (sin, cos)·frequency·dt·2²⁰`,
    /// `dt` unclamped.
    Halo3,
    /// Reach (`haloreach.dll` M `0x18077EC2C`) and Halo 4 (M `0x1403C2830`):
    /// `scroll = 2²⁰ − (sin, cos)·frequency·dt·2²⁰ + scroll`, `dt` cut at
    /// 1024 s.
    #[default]
    Reach,
}

/// How far back a wind clock replays to reach a moment, seconds: a clock
/// started at a later moment (a still at `BABOON_LEVEL_TIME`, a second
/// view) steps from 0 as the game's would have, up to an hour of it.
const WIND_REPLAY: f32 = 3600.0;

/// `s_wind_values` (module doc): the clock and the two 20-bit scrolls.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct H4WindClock {
    /// The preview's moment the clock has stepped to.
    pub time: f32,
    /// The wind's own time as the update keeps it: whole seconds and a
    /// 16-bit fraction (`(int)(frac + dt·65536)`, carried past 0x10000).
    whole: i32,
    frac: i32,
    pub scroll: [i32; 2],
    /// The last update's `(sin, cos)` of the direction, bend, oscillation.
    last: [f32; 4],
}

impl H4WindClock {
    /// Step on to `time` (a clock that ran back starts over).
    #[cfg(test)]
    pub fn advance(&mut self, wind: &H4Wind, time: f32) {
        self.advance_by(wind, time, WindRule::Reach);
    }

    /// [`Self::advance`] by `rule`.
    pub fn advance_by(&mut self, wind: &H4Wind, time: f32, rule: WindRule) {
        if time < self.time {
            *self = Self::default();
        }
        let from = blam_sim::game::game_clock::resume_point(self.time, time, WIND_REPLAY);
        if from > self.time {
            // Past the replay: the wind's time jumps with the clock.
            self.time = from;
            self.whole = from.floor() as i32;
            self.frac = ((from - from.floor()) * 65536.0) as i32;
        }
        while self.time + WIND_STEP <= time {
            self.step_by(wind, WIND_STEP, rule);
        }
    }

    /// One update of `dt` (M `0x1403C2830`).
    #[cfg(test)]
    pub fn step(&mut self, wind: &H4Wind, dt: f32) {
        self.step_by(wind, dt, WindRule::Reach);
    }

    /// The wind's time: `whole + frac / 65536`.
    fn wind_time(&self) -> f32 {
        self.frac as f32 * (1.0 / 65536.0) + self.whole as f32
    }

    /// One update of `dt` by `rule` (Reach `0x18077EC2C`, Sapien
    /// `0x14064D900`; Ares `s_wind_definition::update` for Halo 3).
    pub fn step_by(&mut self, wind: &H4Wind, dt: f32, rule: WindRule) {
        self.time += dt;
        let dt = if rule == WindRule::Reach { dt.min(1024.0) } else { dt };
        self.frac = (dt * 65536.0 + self.frac as f32) as i32;
        if self.frac > 0x10000 {
            self.whole += self.frac / 0x10000;
            self.frac %= 0x10000;
        }
        let time = self.wind_time();
        let (sin, cos) = (H4Wind::eval(&wind.direction, time) * std::f32::consts::PI / 180.0).sin_cos();
        let speed = wind_speed_input(H4Wind::eval(&wind.speed, time));
        let bend = H4Wind::eval(&wind.bend, speed);
        let oscillation = H4Wind::eval(&wind.oscillation, speed);
        let frequency = H4Wind::eval(&wind.frequency, speed);
        const STEPS: f32 = 1_048_576.0;
        for (scroll, along) in self.scroll.iter_mut().zip([sin, cos]) {
            let moved = along * frequency * dt * STEPS;
            *scroll = match rule {
                WindRule::Reach => ((STEPS - moved) + *scroll as f32) as i32 & 0xF_FFFF,
                WindRule::Halo3 => (moved + *scroll as f32) as i32 & 0xF_FFFF,
            };
        }
        self.last = [sin, cos, bend, oscillation];
    }

    /// `wind_data`, `wind_data2`.
    pub fn constants(&self, wind: &H4Wind) -> [[f32; 4]; 2] {
        let [sin, cos, bend, oscillation] = self.last;
        let steps = 1.0 / 1_048_576.0;
        [[self.scroll[0] as f32 * steps, self.scroll[1] as f32 * steps, 1.0 / wind.gust_size, 0.0], [sin * bend, cos * bend, oscillation, self.wind_time()]]
    }
}

/// The level's winds and the clocks the decorator draws step (one a view).
#[derive(Default)]
pub struct H4DecoratorWind {
    /// Per BSP its `wind`; `default` the globals'.
    pub by_bsp: Vec<(u8, Arc<H4Wind>)>,
    pub default: Option<Arc<H4Wind>>,
    /// The gust textures, by BSP then the default's.
    pub textures: Vec<(Option<u8>, MaterialTexture)>,
    /// The camera's BSP (`Halo4Part::set_frame_cluster`).
    pub camera_bsp: std::sync::Mutex<Option<u8>>,
    /// The frame's view (`Halo4Part::set_frame_view`): each decorator draw's
    /// LOD, pass and stencil reference follow it.
    pub view: std::sync::Mutex<Option<View>>,
    /// The `tan(vfov/2)` every decorator draw's LOD measures with in place of
    /// the view's ([`decorator_tan_half_fov`]): an object preview's lens
    /// (`PERSPECTIVE_FOV_Y`), as the GL preview's decorators measured (a
    /// snapshot's tiles keep the whole picture's); `None` in a level.
    pub lens: Option<f32>,
    /// The game's scroll rule.
    pub rule: WindRule,
    /// Halo 3 / ODST / Reach `get_wind_definition`: the globals' default
    /// only where the camera is in no BSP; a BSP naming no wind updates
    /// nothing (the constants hold, zero from the start). Halo 4 as it was
    /// read: any BSP without a wind takes the default.
    pub default_outside_bsps_only: bool,
    /// `rasterizer_globals` default bitmap 10, which `setup_wind_constants`
    /// binds without a wind (or a wind without gust noise).
    pub fallback: Option<MaterialTexture>,
    /// The clocks the draws step: one per moment asked for, at most
    /// [`WIND_CLOCKS`] ([`Self::constants_at`]).
    clocks: std::sync::Mutex<Vec<H4WindClock>>,
}

/// The most wind clocks one level keeps: a view each (a split shows the
/// level twice, each view on its own clock).
const WIND_CLOCKS: usize = 4;

impl H4DecoratorWind {
    /// These winds with every decorator draw's LOD measured through `lens`
    /// (`tan(vfov/2)`, [`Self::lens`]).
    pub fn with_lens(mut self, lens: f32) -> Self {
        self.lens = Some(lens);
        self
    }

    /// The camera BSP's wind, else the default; and its texture key.
    fn current(&self) -> (Option<&Arc<H4Wind>>, Option<u8>) {
        let bsp = *self.camera_bsp.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.current_at(bsp)
    }

    /// [`Self::current`] with the camera in `bsp`.
    fn current_at(&self, bsp: Option<u8>) -> (Option<&Arc<H4Wind>>, Option<u8>) {
        match bsp.and_then(|b| self.by_bsp.iter().find(|(known, _)| *known == b)) {
            Some((b, wind)) => (Some(wind), Some(*b)),
            None if self.default_outside_bsps_only && bsp.is_some() => (None, bsp),
            None => (self.default.as_ref(), None),
        }
    }

    /// `wind_data`, `wind_data2` at `time` (zero without a wind).
    pub fn constants(&self, time: f32) -> [[f32; 4]; 2] {
        let bsp = *self.camera_bsp.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.constants_at(bsp, time)
    }

    /// [`Self::constants`] with the camera in `bsp`.
    pub fn constants_at(&self, bsp: Option<u8>, time: f32) -> [[f32; 4]; 2] {
        let (Some(wind), _) = self.current_at(bsp) else { return [[0.0; 4]; 2] };
        let mut clocks = self.clocks.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // The furthest clock not past `time` steps on to it. Every clock
        // steps the same 1/30 s grid from 0, so it reads what one clock
        // stepped all the way would. With one shared clock, two views on
        // their own clocks (a split) took turns resetting it: each frame
        // stepped only the last second of scroll and the gusts all but
        // stood still.
        let at = clocks.iter().enumerate().filter(|(_, clock)| clock.time <= time).max_by(|(_, a), (_, b)| a.time.total_cmp(&b.time)).map(|(i, _)| i);
        let index = match at {
            Some(index) => index,
            None => {
                if clocks.len() >= WIND_CLOCKS {
                    // The furthest ahead goes: the least likely to be asked for.
                    let furthest = clocks.iter().enumerate().max_by(|(_, a), (_, b)| a.time.total_cmp(&b.time)).map_or(0, |(i, _)| i);
                    clocks.swap_remove(furthest);
                }
                clocks.push(H4WindClock::default());
                clocks.len() - 1
            }
        };
        let clock = &mut clocks[index];
        clock.advance_by(wind, time, self.rule);
        clock.constants(wind)
    }

    fn texture(&self) -> Option<MaterialTexture> {
        let (_, bsp) = self.current();
        self.textures.iter().find(|(b, _)| *b == bsp).map(|(_, t)| t.clone())
    }

    /// The gust texture with the camera in `bsp` (the fallback where its
    /// wind has none, or there is no wind).
    pub fn texture_at(&self, bsp: Option<u8>) -> Option<MaterialTexture> {
        let (wind, key) = self.current_at(bsp);
        wind.and_then(|_| self.textures.iter().find(|(b, _)| *b == key).map(|(_, t)| t.clone())).or_else(|| self.fallback.clone())
    }

    /// The level's winds read for Halo 3 / ODST / Reach (`get_wind_definition`
    /// H3 M `0x1809081E0`, Reach in `render_decorators` M `0x1802A0B40`):
    /// each scenario `structure bsps[i].wind`, the globals' `default wind
    /// settings`, `rasterizer_globals` default bitmap 10; `texture` makes
    /// each gust bitmap.
    pub fn read_gen3(p: &BackendTags, scenario: &str, rule: WindRule, texture: &mut dyn FnMut(&str) -> Option<MaterialTexture>) -> Self {
        let read = |p: &BackendTags, path: &str| p.read_tag("wind", path).ok().map(|t| Arc::new(H4Wind::read(&t)));
        let mut out = H4DecoratorWind { rule, default_outside_bsps_only: true, ..H4DecoratorWind::default() };
        if let Ok(tag) = p.read_tag("scenario", scenario) {
            let paths: Vec<Option<String>> = blam_sim::tag_files::tag_fields::elements(tag.root(), "structure bsps")
                .iter()
                .map(|entry| entry.read_tag_ref_path("wind").map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()))
                .collect();
            for (k, path) in paths.into_iter().enumerate() {
                if let Some(wind) = path.and_then(|path| read(p, &path)) {
                    out.by_bsp.push((k as u8, wind));
                }
            }
        }
        let globals = p.read_tag("globals", "globals\\globals").ok();
        let default = globals.as_ref().and_then(|g| g.root().read_tag_ref_path("default wind settings")).map(|p| p.trim().to_owned()).filter(|p| !p.is_empty());
        out.default = default.and_then(|path| read(p, &path));
        let fallback = p
            .read_tag("rasterizer_globals", "globals\\rasterizer_globals")
            .ok()
            .and_then(|g| blam_sim::tag_files::tag_fields::elements(g.root(), "default bitmaps").get(10).and_then(|e| e.read_tag_ref_path("default bitmaps")))
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty());
        out.fallback = fallback.as_deref().and_then(&mut *texture);
        let mut textures = Vec::new();
        for (bsp, wind) in &out.by_bsp {
            if let Some(t) = wind.gust_bitmap.as_deref().and_then(&mut *texture) {
                textures.push((Some(*bsp), t));
            }
        }
        if let Some(t) = out.default.as_ref().and_then(|w| w.gust_bitmap.as_deref()).and_then(&mut *texture) {
            textures.push((None, t));
        }
        out.textures = textures;
        out
    }
}

/// The world-space xy a decorator vertex moves by in the wind, as
/// `decorators.hlsl`'s `DECORATOR_WIND` block computes it (shared by Halo 3,
/// ODST, Reach and Halo 4): `w = (sample(xy·wind_data.z + wind_data.xy).xy
/// · wind_data2.z + wind_data2.xy) · motion · saturate(z)`, then `w ·
/// height_scale`, `height_scale = √(h / (h + |w|²))`, `h = scale·z + 0.01`.
/// `sample` stands for the gust texture. For tests: the shader itself is
/// what draws.
#[cfg(test)]
pub fn decorator_wind_offset(constants: [[f32; 4]; 2], sample: &dyn Fn([f32; 2]) -> [f32; 2], instance_xy: [f32; 2], vertex_z: f32, motion: f32, instance_scale: f32) -> [f32; 2] {
    let [data, data2] = constants;
    let gust = sample([instance_xy[0] * data[2] + data[0], instance_xy[1] * data[2] + data[1]]);
    let motion = motion * vertex_z.clamp(0.0, 1.0);
    let wind = [(gust[0] * data2[2] + data2[0]) * motion, (gust[1] * data2[2] + data2[1]) * motion];
    let h = instance_scale * vertex_z + 0.01;
    let height_scale = (h / (h + wind[0] * wind[0] + wind[1] * wind[1])).sqrt();
    [wind[0] * height_scale, wind[1] * height_scale]
}

/// The wind test every game's decorators share (Halo 3, ODST, Reach): the
/// kit's `scenario` (BSP 0's wind) read as the level reads it, its
/// constants at two moments fed through the shader's wind
/// ([`decorator_wind_offset`]) with a gust texture that varies: a vertex
/// moves between them. Controls: a standing clock (the same moment again,
/// Animate off) gives the same offset; a level without a wind gives none;
/// and `rule`'s scroll is the game's (Halo 3 along the wind, Reach
/// against it: one step from zero of each sums to 2²⁰). `None` where the
/// kit is missing.
#[cfg(test)]
pub(crate) fn wind_moves_decorators(game: crate::core::game::GameId, scenario: &str, rule: WindRule) -> Option<()> {
    let tags = crate::core::test_kits::kit_tags(game);
    let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
    if !file.is_file() {
        crate::core::test_kits::skip_missing_kit_file(game.as_str(), &file);
        return None;
    }
    let p = crate::core::source::store::loose_tags(&tags, game, &crate::core::bundled::locate_definitions_root());
    let wind = H4DecoratorWind::read_gen3(&p, scenario, rule, &mut |_| None);
    let (_, bsp_wind) = wind.by_bsp.iter().find(|(b, _)| *b == 0).unwrap_or_else(|| panic!("{scenario}: BSP 0 names a wind"));
    assert!(wind.default.is_some(), "the globals' default wind reads");
    let gust = |uv: [f32; 2]| [(uv[0] * std::f32::consts::TAU).sin() * 0.5 + 0.5, (uv[1] * std::f32::consts::TAU).cos() * 0.5 + 0.5];
    let offset = |c: [[f32; 4]; 2]| decorator_wind_offset(c, &gust, [12.3, -4.5], 1.0, 0.8, 1.0);
    let early = wind.constants_at(Some(0), 1.0);
    let late = wind.constants_at(Some(0), 3.0);
    let held = wind.constants_at(Some(0), 3.0);
    let (a, b) = (offset(early), offset(late));
    eprintln!("{scenario}: wind_data {early:?} -> {late:?}; offset {a:?} -> {b:?}");
    assert!(early.iter().flatten().chain(late.iter().flatten()).all(|v| v.is_finite()), "finite constants");
    assert!((late[1][3] - 3.0).abs() < 0.04, "wind_data2.w is the wind's time");
    assert!(a[0].hypot(a[1]) > 1e-4 || b[0].hypot(b[1]) > 1e-4, "the wind bends the decorator");
    assert!((a[0] - b[0]).hypot(a[1] - b[1]) > 1e-4, "the decorator vertex moves between 1 s and 3 s");
    assert_eq!(late, held, "control: a standing clock holds the wind");
    // Control: a camera in a BSP naming no wind (none here) takes nothing.
    let still = H4DecoratorWind { rule, default_outside_bsps_only: true, ..H4DecoratorWind::default() };
    assert_eq!(offset(still.constants_at(Some(0), 3.0)), [0.0, 0.0], "control: no wind, no motion");
    // The scroll's sign: one step of each rule from zero.
    let (mut along, mut against) = (H4WindClock::default(), H4WindClock::default());
    along.step_by(bsp_wind, 0.25, WindRule::Halo3);
    against.step_by(bsp_wind, 0.25, WindRule::Reach);
    for k in 0..2 {
        let sum = (along.scroll[k] + against.scroll[k]) & 0xF_FFFF;
        assert!(sum <= 1 || sum == 0xF_FFFF, "the rules scroll opposite ways: {along:?} {against:?}");
    }
    Some(())
}

/// One explicit pass, both stages translated with the wgpu back end
/// (`integer_inputs` fed as integers), linked, and patched for the renderer
/// (the header in the block, y turned): `(stages, vertex id, fragment id,
/// interface)`. Textures share sampler slots by `group` (a sampler-state id
/// per texture name, as `core::hlsl::wgpu::group_sampler_states` gives the
/// other games): the stages are first translated to learn their textures,
/// then again with the groups, so a pass binds at most 16 samplers (Metal's
/// limit; the translator refuses more).
#[allow(clippy::too_many_arguments)]
pub(crate) fn translated_pass(
    shaders: &mut H4Shaders,
    vertex_path: &str,
    pixel_path: &str,
    technique: &str,
    passes: (&str, &str),
    integer_inputs: &[&str],
    group: &dyn Fn(&str) -> u32,
    label: &'static str,
) -> Result<(Vec<ShaderStage>, ShaderId, ShaderId, Arc<WgpuInterface>), String> {
    translated_pass_by(shaders, vertex_path, pixel_path, TechniqueRef::Named(technique), passes, integer_inputs, group, label)
}

/// A technique by name, or by place (explicit shaders' unnamed ones).
#[derive(Debug, Clone, Copy)]
pub(crate) enum TechniqueRef<'a> {
    Named(&'a str),
    Place(usize),
}

fn pass_shader<'p>(program: &'p blam_shade::hlsl::parse::Program, technique: TechniqueRef<'_>, pass: &str, stage: &str) -> Option<&'p blam_shade::hlsl::parse::PassShader> {
    match technique {
        TechniqueRef::Named(name) => program.pass_function(name, pass, stage),
        TechniqueRef::Place(index) => {
            let (_, shaders) = program.techniques.get(index)?.passes.iter().find(|(name, _)| &**name == pass)?;
            shaders.iter().find(|shader| &*shader.stage == stage)
        }
    }
}

/// [`translated_pass`] with the technique by name or place.
#[allow(clippy::too_many_arguments)]
pub(crate) fn translated_pass_by(
    shaders: &mut H4Shaders,
    vertex_path: &str,
    pixel_path: &str,
    technique: TechniqueRef<'_>,
    passes: (&str, &str),
    integer_inputs: &[&str],
    group: &dyn Fn(&str) -> u32,
    label: &'static str,
) -> Result<(Vec<ShaderStage>, ShaderId, ShaderId, Arc<WgpuInterface>), String> {
    translated_pass_with(shaders, vertex_path, pixel_path, technique, passes, integer_inputs, group, label, false)
}

/// [`translated_pass_by`] for a `material`'s pass, whose textures take
/// their sampler's LOD bias (`TranslateOptions::lod_bias`): every material
/// draw submits its textures through `material_submit`'s texture loop
/// (H2AMP sapien 0x140C26F20 / 0x140C210C0 → 0x140C25E20 → 0x140C269C0,
/// which packs the postprocess texture's bias mode): decals (0x14050A050,
/// "decal system") and water among them. The caller writes each
/// `<texture>_lod_bias`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn translated_material_pass_by(
    shaders: &mut H4Shaders,
    vertex_path: &str,
    pixel_path: &str,
    technique: TechniqueRef<'_>,
    passes: (&str, &str),
    integer_inputs: &[&str],
    group: &dyn Fn(&str) -> u32,
    label: &'static str,
) -> Result<(Vec<ShaderStage>, ShaderId, ShaderId, Arc<WgpuInterface>), String> {
    translated_pass_with(shaders, vertex_path, pixel_path, technique, passes, integer_inputs, group, label, true)
}

#[allow(clippy::too_many_arguments)]
fn translated_pass_with(
    shaders: &mut H4Shaders,
    vertex_path: &str,
    pixel_path: &str,
    technique: TechniqueRef<'_>,
    passes: (&str, &str),
    integer_inputs: &[&str],
    group: &dyn Fn(&str) -> u32,
    label: &'static str,
    lod_bias: bool,
) -> Result<(Vec<ShaderStage>, ShaderId, ShaderId, Arc<WgpuInterface>), String> {
    // Both translations kept on disk between runs (TAG-LOAD step 3): the
    // first learns the textures (`group` names their samplers), the second
    // is the pass. Read back, neither shader is parsed.
    let stages_with = |shaders: &mut H4Shaders, states: &[(&str, u32)]| -> Result<(blam_shade::hlsl::emit::Translated, blam_shade::hlsl::emit::Translated), String> {
        let vertex_program = shaders.program(vertex_path)?;
        let pixel_program = shaders.program(pixel_path)?;
        let vs = pass_shader(&vertex_program, technique, passes.0, "vs").ok_or_else(|| format!("{vertex_path}: no vs in {technique:?}/{}", passes.0))?;
        let ps = pass_shader(&pixel_program, technique, passes.1, "ps").ok_or_else(|| format!("{pixel_path}: no ps in {technique:?}/{}", passes.1))?;
        let vertex = translate(&vertex_program, &vs.function, Stage::Vertex, &TranslateOptions { arguments: &vs.arguments, integer_inputs, backend: Backend::Wgpu450, sampler_states: states, lod_bias })?;
        let pixel = translate(&pixel_program, &ps.function, Stage::Pixel, &TranslateOptions { arguments: &ps.arguments, integer_inputs, backend: Backend::Wgpu450, sampler_states: states, lod_bias })?;
        Ok((vertex, pixel))
    };
    let what = format!("pass|{technique:?}|{passes:?}|{integer_inputs:?}{}", if lod_bias { "|lod bias" } else { "" });
    let (first_vertex, first_pixel) = shaders.kept(&[vertex_path, pixel_path], &format!("{what}|[]"), |shaders| stages_with(shaders, &[]))?;
    let mut names: Vec<String> = first_vertex.textures.iter().chain(&first_pixel.textures).map(|(name, _)| name.clone()).collect();
    names.dedup();
    let owned: Vec<(String, u32)> = names.into_iter().map(|name| {
        let id = group(&name);
        (name, id)
    }).collect();
    let states: Vec<(&str, u32)> = owned.iter().map(|(name, id)| (name.as_str(), *id)).collect();
    let linked = shaders.kept(&[vertex_path, pixel_path], &format!("{what}|{states:?}|linked"), |shaders| {
        let (vertex, pixel) = stages_with(shaders, &states)?;
        link(&vertex, &pixel, &states)
    })?;
    let make = |text: &str, kind: Stage| -> Result<ShaderStage, String> {
        let patched = patch_stage(text, kind, DepthConvention::Direct)?;
        Ok(ShaderStage { label, source: StageSource::Glsl { source: Arc::from(patched), fragment: kind == Stage::Pixel }, entry: "main".to_owned() })
    };
    let vertex_stage = make(&linked.vertex, Stage::Vertex)?;
    let pixel_stage = make(&linked.pixel, Stage::Pixel)?;
    let (vertex_id, pixel_id) = (vertex_stage.id(), pixel_stage.id());
    Ok((vec![vertex_stage, pixel_stage], vertex_id, pixel_id, Arc::new(linked.interface)))
}

/// A decorator pass's sampler groups: the set's texture (trilinear, wrap),
/// the wind's gust noise (bilinear, wrap), and one for the rest, which bind
/// constant textures (any sampler reads them alike).
pub fn decorator_sampler_group(name: &str) -> u32 {
    if name.contains("diffuse_texture") {
        0
    } else if name.contains("wind") {
        1
    } else {
        2
    }
}

/// `textures` (in binding order, with `bindings`) given each the sampler of
/// the first texture in its sampler slot: textures that share a slot bind one
/// sampler.
#[allow(clippy::needless_range_loop)]
pub fn share_slot_samplers(bindings: &[&blam_shade::interface::TextureBinding], mut textures: Vec<MaterialTexture>) -> Vec<MaterialTexture> {
    for k in 0..textures.len().min(bindings.len()) {
        if let Some(first) = (0..k).find(|&j| bindings[j].sampler_slot == bindings[k].sampler_slot) {
            textures[k].sampler = textures[first].sampler;
        }
    }
    textures
}

/// `block` as Reach's expansion reads it (count and offset are all it
/// reads).
fn as_reach_block(block: &Halo4DecoratorBlock) -> ReachDecoratorBlock {
    ReachDecoratorBlock { count: block.count, byte_offset: block.byte_offset, ..ReachDecoratorBlock::default() }
}

/// One block's material: the set's pass and texture, the block's
/// compression, the set's and BSP's constants.
pub struct H4DecoratorMaterial {
    pass: PassRef,
    /// The same pass under mode 20 (the inverted next LOD).
    inverted: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Arc<[ShaderStage]>,
    texture: Option<MaterialTexture>,
    /// Constants by member name.
    values: Vec<(String, [f32; 4])>,
    /// This draw's LOD level, the set's LODs, the block's sphere.
    level: usize,
    lods: DecoratorLods,
    centre: [f32; 3],
    radius: f32,
    /// The current throttle's `decorator fade dist scale`.
    throttle: f32,
    wind: Arc<H4DecoratorWind>,
    /// The view's exposure (the level's camera fx per cluster).
    exposure: Arc<super::level_frame::H4Exposure>,
}

impl H4DecoratorMaterial {
    /// How this draw shows from `view` ([`lod_draw`]); `None` hidden.
    pub fn draw_now(&self, view: &View) -> Option<(bool, u32)> {
        if self.throttle == 0.0 {
            return None;
        }
        let s = lod_scale(self.throttle, fov_pixel_linear_scale_of(decorator_tan_half_fov(self.wind.lens, view)));
        let [x, y, z] = self.centre;
        let p = view.position;
        let distance = ((x - p[0]).powi(2) + (y - p[1]).powi(2) + (z - p[2]).powi(2)).sqrt();
        if block_culled(&self.lods, self.radius, distance, s) {
            return None;
        }
        lod_draw(self.level, decorator_lod(&self.lods, distance, s))
    }

    fn frame_view(&self) -> Option<View> {
        *self.wind.view.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// This draw's stencil reference for the frame's view (a whole decorator
    /// without one). For the executor's per-draw reference (notes, Lead).
    pub fn stencil_reference_now(&self) -> u32 {
        self.frame_view().and_then(|view| self.draw_now(&view)).map_or(DECORATOR_STENCIL_REFERENCE, |(_, reference)| reference)
    }

    fn value(&self, name: &str, view: &View) -> Option<MemberValue> {
        match name {
            "vs_view_view_projection_matrix" => {
                let vp = view.view_projection();
                return Some(MemberValue::Matrix(std::array::from_fn(|i| vp[i / 4][i % 4])));
            }
            "vs_view_camera_position" | "ps_camera_position" => {
                let [x, y, z] = view.position;
                return Some(MemberValue::Value(Gen3Value::Floats([x, y, z, 0.0])));
            }
            "v_simple_light_count" => return Some(MemberValue::Value(Gen3Value::Integer(0))),
            _ => {}
        }
        if let Some((_, v)) = self.values.iter().find(|(known, _)| known == name) {
            return Some(MemberValue::Value(Gen3Value::Floats(*v)));
        }
        super::level_frame::h4_level_frame_value(&self.exposure, name).map(MemberValue::Value)
    }
}

impl MaterialPasses for H4DecoratorMaterial {
    fn stencil_reference(&self, entry: EntryName) -> Option<u32> {
        (entry == DECORATOR).then(|| self.stencil_reference_now())
    }

    /// Mode 16, or mode 20 where the frame's view draws this LOD as the
    /// inverted next.
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        let inverted = self.frame_view().and_then(|view| self.draw_now(&view)).is_some_and(|(inverted, _)| inverted);
        (entry == DECORATOR).then(|| if inverted { self.inverted.clone() } else { self.pass.clone() })
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The set's texture at `diffuse_texture`; the wind's gust bitmap;
    /// white for anything else.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = (entry, draw);
        let mut bindings: Vec<_> = self.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let textures = bindings
            .iter()
            .map(|binding| {
                if binding.name.contains("diffuse_texture") {
                    self.texture.clone().unwrap_or_else(|| constant_texture(binding.kind, [255; 4]))
                } else if binding.name.contains("wind") {
                    self.wind.texture().unwrap_or_else(|| constant_texture(binding.kind, [0, 0, 0, 255]))
                } else {
                    constant_texture(binding.kind, [255; 4])
                }
            })
            .collect();
        share_slot_samplers(&bindings, textures)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        let drawn = self.draw_now(draw.view).is_some();
        let [wind_data, wind_data2] = self.wind.constants(draw.scene.constants.view.time);
        for member in &block.members {
            let value = match member.name.as_str() {
                // A draw the view leaves out collapses to its instances' origin.
                "vs_mesh_position_compression_scale" | "instance_compression_scale" if !drawn => Some(MemberValue::Value(Gen3Value::Floats([0.0; 4]))),
                "wind_data" => Some(MemberValue::Value(Gen3Value::Floats(wind_data))),
                "wind_data2" => Some(MemberValue::Value(Gen3Value::Floats(wind_data2))),
                name => self.value(name, draw.view),
            };
            if let Some(value) = value {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// Stage 12's material: explicit 144 on the screen quad.
pub struct H4SinglePassComposite {
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Vec<ShaderStage>,
}

impl H4SinglePassComposite {
    pub fn new(shaders: &mut H4Shaders, source: &TagSource) -> Result<Self, String> {
        let reader = TagReader::new(source);
        let vertex_path = h4_explicit_path(&reader, SINGLE_PASS_APPLY_EXPLICIT, ExplicitStage::Vertex)?;
        let pixel_path = h4_explicit_path(&reader, SINGLE_PASS_APPLY_EXPLICIT, ExplicitStage::Pixel)?;
        let (stages, vertex, fragment, interface) = translated_pass(shaders, &vertex_path, &pixel_path, "_default", ("screen", "screen"), &[], &|_| 0, "halo4 single-pass composite")?;
        let pass = PassRef { vertex, fragment: Some(fragment), layout: fog_layout().id(), interface: Some(interface.clone()), state: composite_state() };
        Ok(Self { pass, interface, stages })
    }
}

impl MaterialPasses for H4SinglePassComposite {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == SINGLE_PASS_COMPOSITE).then(|| self.pass.clone())
    }

    /// Slot 0 the shadow mask, slot 1 the albedo, both fetched by pixel.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = (entry, draw);
        let mut bindings: Vec<_> = self.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let textures = bindings
            .iter()
            .map(|binding| match binding.name.as_str() {
                name if name.starts_with("shadow_sampler") => MaterialTexture::frame(SHADOW_MASK_TARGET, SamplerState::point_clamp()),
                name if name.starts_with("image_sampler") => MaterialTexture::frame(ALBEDO_TARGET, SamplerState::point_clamp()),
                _ => constant_texture(binding.kind, [255; 4]),
            })
            .collect();
        share_slot_samplers(&bindings, textures)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = (entry, draw);
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            if let Some(value) = h4_frame_value(&member.name) {
                write_member(&mut bytes, member, &MemberValue::Value(value));
            }
        }
        bytes
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The composite's quad (`s_screen_vertex`, the fog's).
pub fn composite_quad(material: MaterialId) -> MeshDesc {
    fog_quad(&[material])
}

/// A set's model, texture, pass and constants, made once.
struct SetDraw {
    inverted: PassRef,
    /// Per LOD (`Base`, `Lod2..4`): its model's subparts, where it has one.
    geometries: [Option<DecoratorSubpartGeometry>; 4],
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Arc<[ShaderStage]>,
    texture: Option<MaterialTexture>,
    values: Vec<(String, [f32; 4])>,
    lods: DecoratorLods,
}

/// What [`h4_decorators_layer`] added.
#[derive(Debug, Clone, Default)]
pub struct H4DecoratorsBuilt {
    pub blocks: usize,
    pub instances: usize,
    pub bytes: u64,
    pub left_out: usize,
    pub notes: Vec<String>,
}

/// The decorator set's own constants (module doc), by offset +100, +116,
/// +132, and its `early cull` (+148).
fn set_constants(p: &BackendTags, set: &blam_sim::tag_files::TagRef) -> (Vec<(String, [f32; 4])>, f32) {
    let Ok(tag) = p.read_tag(&set.group, &set.path) else { return (Vec::new(), 0.0) };
    let root = tag.root();
    let r = |name: &str| root.read_real(name).unwrap_or(0.0);
    let values = vec![
        ("translucency".to_owned(), [r("translucency A"), r("translucency B"), r("translucency C"), r("translucency")]),
        ("wave_flow".to_owned(), [r("wavelength X"), r("wavelength Y"), r("wave speed"), r("wave frequency")]),
        ("contrast".to_owned(), [r("shaded dark"), r("shaded bright"), r("unused1"), 0.0]),
    ];
    (values, r("early cull"))
}

/// The set's draw: its model's subparts, its explicit shader, its texture.
fn set_draw(p: &BackendTags, source: &TagSource, shaders: &mut H4Shaders, set: Option<&blam_sim::tag_files::TagRef>, definition: &ReachDecoratorSetDefinition) -> Result<SetDraw, String> {
    let model = definition.render_model.as_ref().ok_or("no render model")?;
    let tag = p.read_tag(&model.group, &model.path).map_err(|e| format!("{}: {e:?}", model.path))?;
    let base = extract_decorator_subparts(&tag).ok_or_else(|| format!("{}: no decorator geometry", model.path))?;
    drop(tag);
    // A LOD draws only if its model reference is set (M 0x1408F9E20).
    let mut geometries: [Option<DecoratorSubpartGeometry>; 4] = [Some(base), None, None, None];
    for (k, lod) in definition.lod_models.iter().enumerate() {
        geometries[k + 1] = lod.as_ref().and_then(|r| p.read_tag(&r.group, &r.path).ok()).and_then(|t| extract_decorator_subparts(&t));
    }
    let index = *DECORATOR_EXPLICIT.get(usize::from(definition.render_shader)).ok_or_else(|| format!("render shader {} is no Halo 4 option", definition.render_shader))?;
    let reader = TagReader::new(source);
    let vertex_path = h4_explicit_path(&reader, index, ExplicitStage::Vertex)?;
    let pixel_path = h4_explicit_path(&reader, index, ExplicitStage::Pixel)?;
    let (stages, vertex, fragment, interface) =
        translated_pass(shaders, &vertex_path, &pixel_path, "_default", ("decorator", "decorator"), &["POSITION1"], &decorator_sampler_group, "halo4 decorator")?;
    let pass = PassRef { vertex, fragment: Some(fragment), layout: decorator_layout().id(), interface: Some(interface.clone()), state: decorator_state(definition.render_flags & 1 != 0) };
    let mut inverted_state = pass.state.clone();
    inverted_state.stencil = h4_stencil_mode(20);
    let inverted = PassRef { state: inverted_state, ..pass.clone() };
    let sampler = SamplerState { filter: Filter::Trilinear, ..SamplerState::wrap() };
    let texture = definition.texture.as_ref().map(|t| BitmapSource { source: source.clone(), path: t.path.clone(), image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler));
    let (mut values, early_cull) = set.map(|set| set_constants(p, set)).unwrap_or_default();
    values.extend([
        ("vs_mesh_position_compression_scale".to_owned(), [VERTEX_SCALE, VERTEX_SCALE, VERTEX_SCALE, 1.0]),
        ("vs_mesh_position_compression_offset".to_owned(), [0.0; 4]),
        ("vs_mesh_uv_compression_scale_offset".to_owned(), [1.0, 1.0, 0.0, 0.0]),
        ("instance_data".to_owned(), [0.0; 4]),
    ]);
    let lods = DecoratorLods::of(definition, early_cull);
    Ok(SetDraw { geometries, inverted, pass, interface, stages: Arc::from(stages), texture, values, lods })
}

/// Every BSP's decorator blocks into `scene`: a mesh and material per block
/// and LOD model, in its cluster, tagged `DECORATOR`, each draw choosing per
/// view whether it shows ([`H4DecoratorMaterial::drawn`]). `definitions` are
/// by input set (`halo4_decorator_inputs_load`'s order, which
/// `Halo4BspDecorators::sets` indexes); `sun_of` gives a BSP's baked sun;
/// `throttle` the current `decorator fade dist scale`; `wind` the level's;
/// `exposure` the view's (every draw's `ps_view_exposure`).
#[allow(clippy::too_many_arguments)]
pub fn h4_decorators_layer(
    scene: &mut Scene,
    bsps: &[Halo4BspDecorators],
    definitions: &[(Option<blam_sim::tag_files::TagRef>, Option<ReachDecoratorSetDefinition>)],
    p: &BackendTags,
    source: &TagSource,
    shaders: &mut H4Shaders,
    sun_of: &dyn Fn(u8) -> Option<([f32; 3], [f32; 3])>,
    throttle: f32,
    wind: &Arc<H4DecoratorWind>,
    exposure: &Arc<super::level_frame::H4Exposure>,
) -> H4DecoratorsBuilt {
    let mut out = H4DecoratorsBuilt::default();
    let mut sets: Vec<Option<Option<SetDraw>>> = (0..definitions.len()).map(|_| None).collect();
    let layout = decorator_layout();
    for bsp in bsps {
        let (direction, intensity) = decorator_sun(sun_of(bsp.bsp));
        for (cluster, blocks) in bsp.clusters.iter().enumerate() {
            for block in blocks {
                let Some(&input) = bsp.sets.get(usize::from(block.set)) else { continue };
                let Some((set_ref, Some(definition))) = definitions.get(input) else { continue };
                let slot = &mut sets[input];
                if slot.is_none() {
                    *slot = Some(match set_draw(p, source, shaders, set_ref.as_ref(), definition) {
                        Ok(made) => Some(made),
                        Err(why) => {
                            out.notes.push(format!("decorator set {input}: {why}"));
                            None
                        }
                    });
                }
                let Some(Some(draw)) = slot.as_ref() else { continue };
                let Some(buffer) = bsp.buffers.get(usize::from(block.set)) else { continue };
                let mut placed = false;
                for (level, geometry) in draw.geometries.iter().enumerate() {
                    let Some(geometry) = geometry else { continue };
                    let Some(vertices) = expand_block(&as_reach_block(block), buffer, geometry) else {
                        out.notes.push(format!("BSP {} cluster {cluster} LOD {level}: a block names a subpart its model lacks", bsp.bsp));
                        continue;
                    };
                    if vertices.is_empty() {
                        continue;
                    }
                    if out.bytes + vertices.len() as u64 > DECORATOR_BYTES_LIMIT {
                        out.left_out += 1;
                        continue;
                    }
                    out.bytes += vertices.len() as u64;
                    let count = vertices.len() as u32 / DECORATOR_STRIDE;
                    let mut values = draw.values.clone();
                    let [x, y, z] = block.bounds_min;
                    let [sx, sy, sz] = block.bounds_size;
                    values.push(("instance_compression_offset".to_owned(), [x, y, z, 1.0]));
                    values.push(("instance_compression_scale".to_owned(), [sx, sy, sz, 1.0]));
                    values.push(("vs_analytical_light_direction".to_owned(), direction));
                    values.push(("vs_analytical_light_intensity".to_owned(), intensity));
                    let material = MaterialId(scene.materials.len() as u32);
                    scene.materials.push(MaterialEntry {
                        passes: Arc::new(H4DecoratorMaterial {
                            pass: draw.pass.clone(),
                            inverted: draw.inverted.clone(),
                            interface: Arc::clone(&draw.interface),
                            stages: Arc::clone(&draw.stages),
                            texture: draw.texture.clone(),
                            values,
                            level,
                            lods: draw.lods,
                            centre: block.center,
                            radius: block.radius,
                            throttle,
                            wind: Arc::clone(wind),
                            exposure: Arc::clone(exposure),
                        }),
                    });
                    // The block's bounds hold every placement's model box.
                    let bounds = Aabb { min: [x, y, z], max: [x + sx, y + sy, z + sz] };
                    scene.meshes.push(MeshEntry {
                        desc: MeshDesc {
                            layout: layout.clone(),
                            vertices: Arc::from(vertices),
                            indices: Arc::from((0..count).collect::<Vec<u32>>()),
                            parts: vec![MeshPart { index_start: 0, index_count: count, material, kind: PartKind::Opaque, sort: None }],
                            streams: Vec::new(),
                            bounds,
                        },
                    });
                    scene.instances.push(Instance {
                        mesh: MeshId(scene.meshes.len() as u32 - 1),
                        transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
                        lighting: InstanceLighting::None,
                        cubemap: None,
                        fade: FadeRange::default(),
                        cluster: Some((bsp.bsp, cluster as u16)),
                        tags: DrawableTags::DECORATOR,
                        pick: PickId::new(DECORATOR_PICK_KIND, out.blocks as u32),
                    });
                    placed = true;
                }
                if !placed {
                    continue;
                }
                out.blocks += 1;
                out.instances += usize::from(block.count);
            }
        }
    }
    if out.left_out > 0 {
        out.notes.push(format!("{} decorator blocks past {} MiB left out", out.left_out, DECORATOR_BYTES_LIMIT >> 20));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stencil `state` applied as D3D/wgpu apply it to `stored` at
    /// reference `reference`: `Some(new value)` when the test passes.
    fn apply(state: &wgpu::StencilState, reference: u32, stored: u32) -> Option<u32> {
        let (r, v) = (reference & state.read_mask, stored & state.read_mask);
        let pass = match state.front.compare {
            wgpu::CompareFunction::Always => true,
            wgpu::CompareFunction::Equal => r == v,
            wgpu::CompareFunction::GreaterEqual => r >= v,
            wgpu::CompareFunction::LessEqual => r <= v,
            _ => unreachable!(),
        };
        pass.then_some(match state.front.pass_op {
            wgpu::StencilOperation::Replace => (stored & !state.write_mask) | (reference & state.write_mask),
            _ => stored,
        })
    }

    /// A whole decorator (mode 16 at 0xAF) stamps bits 4–7 with 0xA, mode 25
    /// then passes there; the structure (mode 16 at 0x0F, the albedo stage's
    /// 0 here) clears them over a decorator (the control: it is not
    /// composited), and a faded decorator under a stipple pattern above its
    /// nibble fails (the dissolve).
    #[test]
    fn decorators_stamp_what_stage_twelve_finds() {
        let decorator = h4_stencil_mode(16).state();
        assert_eq!((decorator.read_mask, decorator.write_mask), (0x0F, 0xF0));
        let stamped = apply(&decorator, DECORATOR_STENCIL_REFERENCE, 0).expect("bits 0–3 0: a whole decorator draws");
        assert_eq!(stamped, 0xA0);
        let test = h4_stencil_mode(25).state();
        assert_eq!((test.write_mask, test.front.compare), (0, wgpu::CompareFunction::Equal));
        assert!(apply(&test, COMPOSITE_STENCIL_REFERENCE, stamped).is_some(), "a decorator pixel is composited");
        assert!(apply(&test, COMPOSITE_STENCIL_REFERENCE, 0).is_none(), "an unstamped pixel keeps its static lighting");
        for reference in [0x0F, 0] {
            let over = apply(&albedo_stencil().state(), reference, stamped).expect("the structure draws over it");
            assert!(apply(&test, COMPOSITE_STENCIL_REFERENCE, over).is_none(), "structure over a decorator is not composited");
        }
        // Over the stipple pattern the structure needs its own 0x0F (the
        // control: reference 0 fails where the pattern is above 0).
        assert!(apply(&albedo_stencil().state(), ALBEDO_STENCIL_REFERENCE, 9).is_some());
        assert!(apply(&albedo_stencil().state(), 0, 9).is_none());
        assert_eq!((0..8).flat_map(|y| (0..8).map(move |x| stipple_pattern(x, y))).collect::<std::collections::BTreeSet<_>>().len(), 16, "the pattern holds all 16 levels");
        assert_eq!((stipple_pattern(0, 0), stipple_pattern(1, 0), stipple_pattern(0, 1), stipple_pattern(0, 2)), (0, 8, 4 | 8, 1 | 2));
        // A decorator faded to 0x7F (nibble 7) on stipple value 9 fails;
        // the inverted next LOD (mode 20) passes there.
        assert!(apply(&decorator, 0xA7, 9).is_none());
        assert!(apply(&h4_stencil_mode(20).state(), 0xA7, 9).is_some());
        assert_eq!(decorator_state(false).stencil, h4_stencil_mode(16));
        assert_eq!(decorator_state(true).cull, CullKey::NONE);
        assert_eq!(decorator_state(false).write_mask[1], 0, "only the albedo is written");
        assert_eq!(composite_state().depth_compare.function(), wgpu::CompareFunction::Always, "z mode 2: no depth test");
        assert_eq!(h4_stencil_mode(10), StencilKey::NONE);
    }

    /// The sun: the floating-shadow light reversed, its mean over π, `w` the
    /// inverse of z; without one, up and dark (the control).
    #[test]
    fn the_decorator_sun_follows_the_lightmap() {
        let (d, i) = decorator_sun(Some(([0.0, 0.0, -1.0], [3.0, 6.0, 9.0])));
        assert_eq!(d, [0.0, 0.0, 1.0, 1.0]);
        assert!((i[0] - 6.0 / std::f32::consts::PI).abs() < 1e-6 && i[0] == i[2]);
        let (low, _) = decorator_sun(Some(([1.0, 0.0, 0.0], [1.0; 3])));
        assert!((low[3] - 1000.0).abs() < 0.01, "w clamps at 1/0.001");
        assert_eq!(decorator_sun(None), ([0.0, 0.0, 1.0, 1.0], [0.0; 4]));
    }

    /// `render_decorators`' LOD choice: LOD 0 whole when its end is 0; else
    /// the first level whose scaled end is past the distance, its fade, the
    /// next level past its start; nothing past the last; the block cull (the
    /// controls: a nearer block keeps LOD 0, a closer one is not culled).
    #[test]
    fn lods_follow_render_decorators() {
        let mut lods = DecoratorLods::default();
        assert_eq!(decorator_lod(&lods, 1e6, 1.0), Some((0, 1.0, false)));
        lods.starts = [10.0, 30.0, 60.0, 90.0];
        lods.ends = [20.0, 50.0, 80.0, 100.0];
        assert_eq!(decorator_lod(&lods, 5.0, 1.0), Some((0, 1.0, false)));
        let (n, fade, next) = decorator_lod(&lods, 15.0, 1.0).unwrap();
        assert_eq!((n, next), (0, true));
        assert!((fade - 0.5).abs() < 1e-6);
        assert_eq!(decorator_lod(&lods, 40.0, 1.0).map(|c| (c.0, c.2)), Some((1, true)));
        assert_eq!(decorator_lod(&lods, 39.0, 2.0).map(|c| c.0), Some(0), "S 2 doubles every distance");
        assert_eq!(decorator_lod(&lods, 120.0, 1.0), None);
        assert!(block_culled(&lods, 2.0, 103.0, 1.0) && !block_culled(&lods, 2.0, 101.0, 1.0));
        lods.early_cull = 0.5;
        assert!(block_culled(&lods, 2.0, 52.0, 1.0));
        // At fade 0.5 (byte 127, nibble 7) LOD 0 draws in mode 16 and LOD 1
        // inverted in mode 20, both at 0xA7; LOD 2 not (the control).
        let half = decorator_lod(&DecoratorLods { starts: [10.0, 0.0, 0.0, 0.0], ends: [20.0, 0.0, 0.0, 0.0], early_cull: 0.0 }, 15.0, 1.0);
        assert_eq!(lod_draw(0, half), Some((false, 0xA7)));
        assert_eq!(lod_draw(1, half), Some((true, 0xA7)));
        assert_eq!(lod_draw(2, half), None);
        assert_eq!(lod_draw(0, Some((0, 1.0, false))), Some((false, 0xAF)));
        assert_eq!(lod_draw(1, Some((0, 1.0, false))), None);
        assert_eq!(lod_draw(0, None), None);
    }

    /// `f` and `S`: a whole-screen view's backbuffer quotients are 1 and 1
    /// at every size (the game divides the backbuffer's size, not 1080 and
    /// 1920, by the window's), so 1920×1080, 1280×720 and an 800×600 panel
    /// all give tan(vfov/2). The control: the old literal division gave the
    /// 800×600 panel 1.5·tan, drawing its decorators at 2/3 the distance.
    /// The LOD's lens: with one (an object preview's draws) it is what they
    /// measure with; without (a level) the free camera's view gives its own
    /// tan(vfov/2) (the control). The object preview's own view is no lens:
    /// read as one, its `[1][1]` measures a million times too far (GL-P1).
    #[test]
    fn an_object_preview_measures_through_its_lens() {
        use crate::app::model_preview::data::{model_preview_data};
        use blam_sim::models::models::LoadedRenderModel;
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::state::ModelPreviewState;
        let free = blam_sim::camera::flying_camera::FlyingCamera { fov_y: 78f32.to_radians(), ..Default::default() }.view([1280, 720]);
        assert!((decorator_tan_half_fov(None, &free) - 39f32.to_radians().tan()).abs() < 1e-4, "control: a level's view");
        let lens = (crate::app::model_preview::common::camera::PERSPECTIVE_FOV_Y * 0.5).tan();
        assert_eq!(decorator_tan_half_fov(Some(lens), &free), lens);
        let data = model_preview_data("a.model".to_owned(), "a".to_owned(), LoadedRenderModel::default(), Vec::new());
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(64.0, 64.0));
        let frame = build_frame(&data, &ModelPreviewState::default(), rect, 0.0, [0.0; 3], &[]);
        let object = View::of_orbit(&frame.camera, [64, 64]);
        assert!(decorator_tan_half_fov(None, &object) > 1000.0, "the preview's view read as a lens: {}", decorator_tan_half_fov(None, &object));
        assert_eq!(decorator_tan_half_fov(Some(lens), &object), lens);
        assert_eq!(H4DecoratorWind::default().with_lens(lens).lens, Some(lens));
    }

    #[test]
    fn the_fov_scale_divides_as_integers() {
        let view = |w, h| blam_sim::camera::flying_camera::FlyingCamera { fov_y: 78f32.to_radians(), ..Default::default() }.view([w, h]);
        let t = 39f32.to_radians().tan();
        assert!((fov_pixel_linear_scale(&view(1920, 1080)) - t).abs() < 1e-4);
        assert!((fov_pixel_linear_scale(&view(1280, 720)) - t).abs() < 1e-4);
        assert!((fov_pixel_linear_scale(&view(800, 600)) - t).abs() < 1e-4, "a small panel is still the whole screen");
        assert!((fov_pixel_linear_scale(&view(3840, 2160)) - t).abs() < 1e-4, "so is a large one");
        let literal = |w: i32, h: i32| t * (1080 / h + 1920 / w) as f32 * 0.5;
        assert!((literal(800, 600) - 1.5 * t).abs() < 1e-4, "control: the old rule");
        assert!((lod_scale(1.0, t) - 1.0 / (1.718_672_9 * t)).abs() < 1e-5);
        assert_eq!(lod_scale(1.0, 0.1), 1.0 / 0.785);
    }

    /// The wind's clock: with no functions it holds still and its first
    /// constant carries `1/gust size`; the time steps to the view's and a
    /// step is cut at 1024 s.
    #[test]
    fn the_wind_scrolls_against_its_direction() {
        let still = H4Wind { gust_size: 4.0, ..H4Wind::default() };
        let mut clock = H4WindClock::default();
        clock.advance(&still, 1.0);
        let [data, data2] = clock.constants(&still);
        assert_eq!((data[0], data[1], data[2]), (0.0, 0.0, 0.25));
        assert_eq!((data2[0], data2[1], data2[2]), (0.0, 0.0, 0.0));
        assert!((data2[3] - 1.0).abs() < 0.04, "t: whole steps to 1 s");
        // A step past 1024 s is cut to 1024 (`update`'s clamp).
        let mut long = H4WindClock::default();
        long.step(&still, 5000.0);
        assert_eq!(long.constants(&still)[1][3], 1024.0, "the wind's time");
        // The speed feeds the rest ÷ 6.818182 ÷ 200: 1363.6364 → 1.
        assert!((wind_speed_input(1_363.636_4) - 1.0).abs() < 1e-4);
        assert_ne!(wind_speed_input(1.0), 1.0);
    }

    /// The explicit table is the game's seven, in `render shader` order.
    #[test]
    fn explicit_shaders_by_render_shader() {
        assert_eq!(DECORATOR_EXPLICIT[0], 47);
        assert_eq!(DECORATOR_EXPLICIT[6], 203);
        assert_eq!(DECORATOR_EXPLICIT.get(7), None);
    }

    /// With `BLAM_TEST_H4EK`: every decorator explicit shader and 144 build
    /// their passes (naga-validated), and the decorator's integer
    /// `POSITION1` is in its layout as an integer.
    #[test]
    fn halo4_decorator_passes_build() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_decorator_passes_build: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&source);
        let reader = TagReader::new(&source);
        let mut built = 0;
        let mut failures = Vec::new();
        for (k, index) in DECORATOR_EXPLICIT.iter().enumerate() {
            let paths = h4_explicit_path(&reader, *index, ExplicitStage::Vertex).and_then(|v| Ok((v, h4_explicit_path(&reader, *index, ExplicitStage::Pixel)?)));
            let made = paths.and_then(|(v, p)| translated_pass(&mut shaders, &v, &p, "_default", ("decorator", "decorator"), &["POSITION1"], &decorator_sampler_group, "test"));
            match made {
                Ok((stages, ..)) => {
                    for stage in &stages {
                        let StageSource::Glsl { source, fragment } = &stage.source else { continue };
                        if let Err(e) = naga_check(source, if *fragment { Stage::Pixel } else { Stage::Vertex }) {
                            failures.push(format!("{k}: {e}"));
                        }
                    }
                    built += 1;
                }
                Err(e) => failures.push(format!("explicit {index}: {e}")),
            }
        }
        let composite = H4SinglePassComposite::new(&mut shaders, &source);
        eprintln!("NOTE decorators: {built} of 7 explicit passes built; composite {}", if composite.is_ok() { "built" } else { "failed" });
        for f in &failures {
            eprintln!("NOTE FAIL {f}");
        }
        assert!(failures.is_empty());
        assert!(composite.is_ok(), "{:?}", composite.err());
        let position1 = decorator_layout().attributes.iter().find(|a| a.offset == 36).map(|a| a.format);
        assert_eq!(position1, Some(blam_render::render::render_mesh::VertexFormat::Uint32));
    }

    /// Halo 4's decorators sway in the level's wind on the scene clock (its
    /// update is Reach's rule); controls in [`wind_moves_decorators`].
    #[test]
    fn halo4_decorators_sway_in_the_levels_wind() {
        let _ = wind_moves_decorators(crate::core::game::GameId::Halo4, "levels\\multi\\ca_canyon\\ca_canyon", WindRule::Reach);
    }
}
