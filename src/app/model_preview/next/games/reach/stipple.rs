//! Reach's stipple cross-fade: the stencil pattern the frame lays and the
//! fade byte every faded draw tests against it (instances in their
//! imposter transition band, instance imposters, a decorator LOD's two
//! levels). One mechanism for every Reach layer that fades this way.
//!
//! # The pattern (`rasterizer_stipple_initialize`, X `0x827630D8`)
//!
//! `c_player_view::render` (X `0x82729D1C`) lays it twice: after the
//! initial clear (before the z prepass) and after the screen shadow buffer
//! (before the mask goes onto the single-pass output), the SSAO's stamp
//! having written the low bits (mode 32 writes 0xF7). MCC's explicit 89
//! (`explicit\stipple_pattern`) writes `((y & 2) >> 1) | ((x ^ y) & 2)` at
//! pixel `(x, y)` into the stencil: 0–3 over a 4×4 tile, bit 2 clear.
//! Here: three full-screen stages ([`pattern_stages`]) over the depth
//! target, depth untouched: the low three bits set to 0 (write 0x07), then
//! bit 0 and bit 1 replaced where the pattern has them. The game rewrites
//! the surface; here bits 3–7 are kept [inferred: nothing between the
//! clear and the second pattern needs them gone, and the objects' 0x20
//! survives for the static-lighting decals].
//!
//! # The fade (`rasterizer_stipple_set_fade_byte`, X `0x827634C8`)
//!
//! `set_fade_byte(byte, bits, inverted)` sets stencil mode 16 (or 20
//! inverted) with value `bits & 0xF8 | ((3·byte + 253) / 254) & 7` and
//! reports `inverted ? byte < 255 : byte > 0` ([`set_fade_byte`]). Mode 16
//! compares GREATER, 20 LESSEQUAL, both on the low three bits (read 0x07),
//! replacing the high five (write 0xF8) (`g_stencil_mode_settings` X
//! `0x851B6220`, rows 16 and 20). The level `L` is 0–4, so a mode 16 draw
//! keeps the pixels where `L > pattern`, a mode 20 draw where `L ≤
//! pattern`: at one byte the two never overlap and together cover every
//! pixel ([`stipple_passes`]).
//!
//! Who calls it:
//! - every structure instance part in every pass
//!   (`s_render_structure_cached<…>::handle_structure_instance_part`, X
//!   `0x826F09F0` / `0x826F9308` / `0x826F9980`), not inverted, with the
//!   instance's visibility byte (`add_single_structure_instance` X
//!   `0x82EEAB18`: `255 · pin(alpha)`) and the pass's bits: the z prepass
//!   (`render_shadows_generate` X `0x826ECC88`) 0, single-pass lighting (X
//!   `0x826EC688`) 160, albedo (X `0x826EC618`) 0, static lighting (X
//!   `0x826ECAC8`) 0;
//! - every instance imposter (`c_imposter_renderer::render_instances` X
//!   `0x8278B7E8`), inverted, bits 160, with the byte its instance stored
//!   (`add_instance_impostor` X `0x82EEAB40`, called with the same alpha
//!   when it is below 1);
//! - a decorator LOD's level and its next (`c_decorator_lod_renderer::render`
//!   X `0x8275DB00`), bits 160.
//!
//! Instances draw here in batches, not part by part, so a pass's faded
//! instances draw in stages of their own after the pass's stage, one per
//! level ([`insert_instance_stipple_stages`]), asking for the pass's
//! faded entry ([`FADED_PASSES`]): the structure material
//! (`level::StructureMaterial`) answers it with the pass's own pass, mode
//! 16 laid over its state ([`with_fade_stencil`]), and the stage sets
//! reference `bits | L`. Whole instances (`L` 4) pass mode 16 everywhere, so they
//! keep drawing in the pass's stage without a stencil test. Transparent
//! instance parts draw whole [deviation: the game's transparent instance
//! part also sets the byte, bits not read].

use std::sync::{Arc, LazyLock};

use super::level_frame::reach_stencil_mode;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::CompareKey;
use blam_render::rasterizer::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::StencilKey;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::FrameDesc;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetSet;

/// The stencil bits the pattern holds (the modes' read mask).
pub const PATTERN_BITS: u32 = 0x07;
/// The bits a fade draw writes (the modes' write mask).
pub const FADE_WRITE_BITS: u32 = 0xF8;
/// The bits the single-pass structure, the imposters and the decorators
/// pass (`160`).
pub const SINGLE_PASS_BITS: u32 = 0xA0;
/// Mode 16: the fade.
pub const MODE_FADE: u8 = 16;
/// Mode 20: the inverted fade.
pub const MODE_FADE_INVERTED: u8 = 20;

/// The pattern at pixel `(x, y)` (MCC's `explicit\stipple_pattern`): 0–3
/// over a 4×4 tile.
#[cfg(test)]
pub fn stipple_pattern(x: u32, y: u32) -> u32 {
    ((y & 2) >> 1) | ((x ^ y) & 2)
}

/// `alpha` as the visibility stores it: `255 · pin(alpha)`, truncated
/// (`add_single_structure_instance`, `add_instance_impostor`).
pub fn fade_byte(alpha: f32) -> u8 {
    (255.0 * alpha.clamp(0.0, 1.0)) as u8
}

/// The stipple level of `byte`: `((3·byte + 253) / 254) & 7`, 0–4.
pub fn fade_level(byte: u8) -> u32 {
    (3 * u32::from(byte)).div_ceil(254) & 7
}

/// The stencil value `set_fade_byte` sets: `bits & 0xF8 | level`.
pub fn fade_value(byte: u8, bits: u32) -> u32 {
    (bits & FADE_WRITE_BITS) | fade_level(byte)
}

/// What `rasterizer_stipple_set_fade_byte` decides for one draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FadeDraw {
    /// Its return: whether anything can pass (`byte > 0`, or `< 255`
    /// inverted).
    pub draws: bool,
    /// 16, or 20 inverted.
    pub mode: u8,
    /// The stencil reference ([`fade_value`]).
    pub reference: u32,
}

/// `rasterizer_stipple_set_fade_byte(byte, bits, inverted)` (X `0x827634C8`).
pub fn set_fade_byte(byte: u8, bits: u32, inverted: bool) -> FadeDraw {
    FadeDraw {
        draws: if inverted { byte < 255 } else { byte > 0 },
        mode: if inverted { MODE_FADE_INVERTED } else { MODE_FADE },
        reference: fade_value(byte, bits),
    }
}

/// Whether a draw at level `level` passes at pixel `(x, y)`: mode 16
/// `level > pattern`, mode 20 (`inverted`) `level ≤ pattern`.
#[cfg(test)]
pub fn stipple_passes(x: u32, y: u32, level: u32, inverted: bool) -> bool {
    let pattern = stipple_pattern(x, y);
    if inverted { level <= pattern } else { level > pattern }
}

/// The stencil test of `key` (both faces alike) with `reference` against
/// the stored `stencil`, as the device runs it: `(reference & read)
/// compare (stencil & read)`.
#[cfg(test)]
pub fn stencil_test(key: StencilKey, reference: u32, stencil: u32) -> bool {
    let state = key.state();
    let mask = state.read_mask;
    let (r, s) = (reference & mask, stencil & mask);
    use wgpu::CompareFunction as C;
    match state.front.compare {
        C::Never => false,
        C::Less => r < s,
        C::Equal => r == s,
        C::LessEqual => r <= s,
        C::Greater => r > s,
        C::NotEqual => r != s,
        C::GreaterEqual => r >= s,
        C::Always => true,
    }
}

// ---------------------------------------------------------------------------
// The pattern stages

const PATTERN_WGSL: &str = r#"
fn baboon_stipple_pattern(p: vec4<f32>) -> u32 {
    let q = vec2<u32>(p.xy);
    return ((q.y & 2u) >> 1u) | ((q.x ^ q.y) & 2u);
}

@fragment
fn fs_clear(@builtin(position) p: vec4<f32>) {
}

@fragment
fn fs_bit0(@builtin(position) p: vec4<f32>) {
    if (baboon_stipple_pattern(p) & 1u) == 0u {
        discard;
    }
}

@fragment
fn fs_bit1(@builtin(position) p: vec4<f32>) {
    if (baboon_stipple_pattern(p) & 2u) == 0u {
        discard;
    }
}
"#;

static PATTERN_SOURCE: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from(PATTERN_WGSL));

fn pattern_stage(entry: &str) -> ShaderStage {
    ShaderStage { label: "reach stipple pattern", source: StageSource::Wgsl(PATTERN_SOURCE.clone()), entry: entry.to_owned() }
}

/// The pattern's three fragment stages (register them with the frame):
/// the low bits cleared, bit 0, bit 1.
pub fn pattern_shaders() -> Vec<ShaderStage> {
    ["fs_clear", "fs_bit0", "fs_bit1"].into_iter().map(pattern_stage).collect()
}

/// The state a pattern stage writes `write` with: no colour, depth neither
/// tested nor written, stencil always replaced under `write`.
pub fn pattern_state(write: u32) -> PassState {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Always,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Replace,
    };
    PassState {
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        stencil: StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 0, write_mask: write }),
        cull: CullKey::NONE,
        write_mask: [0; 4],
        ..PassState::default()
    }
}

/// The pattern's stages: `(shader, write mask, reference)` per stage.
fn pattern_plan() -> [(ShaderId, u32, u32); 3] {
    let shaders = pattern_shaders();
    [(shaders[0].id(), PATTERN_BITS, 0), (shaders[1].id(), 0x01, 0x01), (shaders[2].id(), 0x02, 0x02)]
}

/// `rasterizer_stipple_initialize` as three full-screen stages over the
/// depth target (module doc); `name` tells the two calls apart.
pub fn pattern_stages(name: &'static str) -> Vec<StageDesc> {
    pattern_plan()
        .into_iter()
        .map(|(shader, write, reference)| StageDesc {
            name,
            kind: StageKind::FullScreen(shader),
            targets: TargetSet { color: Vec::new(), depth: Some(TargetRef::Depth), inputs: Vec::new() },
            state_override: Some(pattern_state(write)),
            stencil_reference: reference,
            ..StageDesc::default()
        })
        .collect()
}

/// The stencil the pattern stages leave at pixel `(x, y)` over `before`:
/// each stage's replace under its write mask where its shader keeps the
/// pixel (the CPU reference of [`pattern_stages`]).
#[cfg(test)]
pub fn pattern_after(x: u32, y: u32, before: u32) -> u32 {
    let pattern = stipple_pattern(x, y);
    let mut stencil = before;
    for (i, (_, write, reference)) in pattern_plan().into_iter().enumerate() {
        let kept = match i {
            0 => true,
            1 => pattern & 1 != 0,
            _ => pattern & 2 != 0,
        };
        if kept {
            stencil = (stencil & !write) | (reference & write);
        }
    }
    stencil
}

// ---------------------------------------------------------------------------
// Faded instances

/// A view's visible set split by the fade byte: whole (`L` 4, and every
/// object), and per level 1–3 the faded instances. Level 0 (a byte of 0)
/// passes nowhere and is left out.
#[derive(Debug, Clone, Default)]
pub struct StippleSets {
    pub whole: VisibleSet,
    /// `(level, instances)`, levels ascending, none empty.
    pub faded: Vec<(u32, VisibleSet)>,
}

impl StippleSets {
    pub fn split(visible: &VisibleSet) -> Self {
        let mut out = StippleSets { whole: VisibleSet { instances: Vec::new(), objects: visible.objects.clone() }, faded: Vec::new() };
        for &(index, alpha) in &visible.instances {
            match fade_level(fade_byte(alpha)) {
                4.. => out.whole.instances.push((index, alpha)),
                0 => {}
                level => match out.faded.iter_mut().find(|(l, _)| *l == level) {
                    Some((_, set)) => set.instances.push((index, alpha)),
                    None => out.faded.push((level, VisibleSet { instances: vec![(index, alpha)], objects: Vec::new() })),
                },
            }
        }
        out.faded.sort_by_key(|(level, _)| *level);
        out
    }
}

/// The level frame's instance passes: the stage, its entry, the faded
/// entry its faded instances' stages ask for, and the bits the pass sets
/// the fade with.
pub const FADED_PASSES: [(&str, EntryName, EntryName, u32); 5] = {
    use super::level_frame::{ALBEDO, SINGLE_PASS, SINGLE_PASS_FAR, STATIC_LIGHTING, Z_PREPASS};
    [
        ("z prepass", Z_PREPASS, EntryName("reach_stipple_z_prepass"), 0),
        ("single pass", SINGLE_PASS, EntryName("reach_stipple_single_pass"), SINGLE_PASS_BITS),
        // Far instances' single-pass draws (IGORDER): the same pass, bits 160.
        ("single pass far", SINGLE_PASS_FAR, EntryName("reach_stipple_single_pass_far"), SINGLE_PASS_BITS),
        ("albedo", ALBEDO, EntryName("reach_stipple_albedo"), 0),
        ("static lighting", STATIC_LIGHTING, EntryName("reach_stipple_static_lighting"), 0),
    ]
};

/// `entry` with a faded entry taken back to its pass's own, and whether it
/// was one.
pub fn unfade(entry: EntryName) -> (EntryName, bool) {
    FADED_PASSES.iter().find(|(_, _, faded, _)| *faded == entry).map_or((entry, false), |(_, base, _, _)| (*base, true))
}

/// `pass` drawn in mode 16 (the rest of its state kept).
pub fn with_fade_stencil(pass: PassRef) -> PassRef {
    let mut state = pass.state;
    state.stencil = reach_stencil_mode(MODE_FADE);
    PassRef { state, ..pass }
}

/// The stage the first pattern follows (it clears depth and stencil).
const FIRST_PATTERN_AFTER: &str = "z prepass";
/// The stages the second pattern goes before, the first found.
const SECOND_PATTERN_BEFORE: [&str; 2] = ["reach mask onto single pass", "static lighting"];

/// The stipple put into `frame` (a Reach level frame) for `view`:
/// the pattern after the z prepass's clear and again before the mask
/// apply (or static lighting), and for each instance pass
/// ([`FADED_PASSES`]) its stage drawing `sets.whole` followed by one
/// stage per faded level (the faded entry, reference `bits | L`). Returns how many stages were added; the pattern's shaders are
/// added to `frame.shaders`.
pub fn insert_stipple_stages(frame: &mut FrameDesc, view: &View, sets: &StippleSets) -> usize {
    let before = frame.stages.len();
    insert_instance_stipple_stages(frame, view, sets);
    if let Some(at) = frame.stages.iter().position(|s| s.name == FIRST_PATTERN_AFTER) {
        let stages = pattern_stages("reach stipple pattern");
        frame.stages.splice(at + 1..at + 1, stages);
    }
    if let Some(at) = SECOND_PATTERN_BEFORE.iter().find_map(|name| frame.stages.iter().position(|s| s.name == *name)) {
        let stages = pattern_stages("reach stipple pattern (after shadows)");
        frame.stages.splice(at..at, stages);
    }
    for shader in pattern_shaders() {
        if !frame.shaders.iter().any(|known| known.id() == shader.id()) {
            frame.shaders.push(shader);
        }
    }
    frame.stages.len() - before
}

/// The faded instances' stages alone (see [`insert_stipple_stages`]).
pub fn insert_instance_stipple_stages(frame: &mut FrameDesc, view: &View, sets: &StippleSets) {
    if sets.faded.is_empty() {
        return;
    }
    let own = |visible: &VisibleSet| Some(Arc::new(StageView { view: *view, visible: Some(visible.clone()), viewport: None }));
    for (name, _, faded_entry, bits) in FADED_PASSES {
        let Some(at) = frame.stages.iter().position(|s| s.name == name && matches!(s.kind, StageKind::Draw)) else { continue };
        let main = frame.stages[at].clone();
        frame.stages[at].view = own(&sets.whole);
        let faded: Vec<StageDesc> = sets
            .faded
            .iter()
            .map(|(level, set)| StageDesc {
                name: "reach stipple faded instances",
                clear: None,
                entry: faded_entry,
                stencil_reference: (bits & FADE_WRITE_BITS) | level,
                view: own(set),
                ..main.clone()
            })
            .collect();
        frame.stages.splice(at + 1..at + 1, faded);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::render::render_view::{DepthConvention, look_along, reversed_infinite_projection};

    /// The value `set_fade_byte` sets, per the decompile: whole is level 4,
    /// 0 is 0, the steps at 85 and 170; the bits keep only 0xF8. Control:
    /// a plain `byte / 64` gives another level at 170.
    #[test]
    fn the_fade_byte_sets_the_games_value() {
        assert_eq!(fade_value(255, 160), 0xA4);
        assert_eq!(fade_value(0, 160), 0xA0);
        assert_eq!([1u8, 84, 85, 169, 170, 254].map(fade_level), [1, 1, 2, 2, 3, 3]);
        assert_eq!(fade_value(128, 0xFF), 0xF8 | 2, "the low bits are the level's alone");
        assert_ne!(170 / 64, fade_level(170), "control: a plain quarter");
        assert_eq!(set_fade_byte(0, 0, false), FadeDraw { draws: false, mode: 16, reference: 0 });
        assert_eq!(set_fade_byte(255, 160, true), FadeDraw { draws: false, mode: 20, reference: 0xA4 });
        assert!(set_fade_byte(254, 160, true).draws && set_fade_byte(1, 0, false).draws);
        assert_eq!(fade_byte(1.0), 255);
        assert_eq!(fade_byte(0.999), 254, "truncated, not rounded");
    }

    /// Mode 16 and 20 match the X table, and at one byte an instance
    /// (mode 16, bits 0) and its imposter (mode 20, bits 160) cover each
    /// pixel of the laid pattern exactly once, for every byte. Control:
    /// two mode 16 draws overlap and leave holes.
    #[test]
    fn instance_and_imposter_cover_each_pixel_once() {
        let state = reach_stencil_mode(MODE_FADE_INVERTED).state();
        assert_eq!((state.front.compare, state.read_mask, state.write_mask), (wgpu::CompareFunction::LessEqual, 0x07, 0xF8));
        assert_eq!(state.front.pass_op, wgpu::StencilOperation::Replace);
        let (fade, inverted) = (reach_stencil_mode(MODE_FADE), reach_stencil_mode(MODE_FADE_INVERTED));
        let mut control_holes = 0;
        for byte in 0..=255u8 {
            let mut covered = 0;
            for y in 0..8 {
                for x in 0..8 {
                    // Stale high bits under the pattern, as an object leaves.
                    let stencil = pattern_after(x, y, 0xE5);
                    assert_eq!(stencil & PATTERN_BITS, stipple_pattern(x, y));
                    assert_eq!(stencil & !PATTERN_BITS, 0xE0, "the pattern keeps bits 3–7");
                    let instance = stencil_test(fade, fade_value(byte, 0), stencil);
                    let imposter = stencil_test(inverted, fade_value(byte, SINGLE_PASS_BITS), stencil);
                    assert_ne!(instance, imposter, "byte {byte} at ({x}, {y})");
                    assert_eq!(instance, stipple_passes(x, y, fade_level(byte), false));
                    covered += u32::from(instance);
                    if stencil_test(fade, fade_value(byte, 0), stencil) == stencil_test(fade, fade_value(255 - byte, 0), stencil) {
                        control_holes += 1;
                    }
                }
            }
            assert_eq!(covered, 16 * fade_level(byte), "a quarter of the pattern per level");
        }
        assert!(control_holes > 0, "control: two uninverted draws are not complementary");
    }

    fn view() -> View {
        let position = [0.0, 0.0, 0.0];
        let forward = [1.0, 0.0, 0.0];
        View {
            position,
            view: look_along(position, forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.0, 1.0, 0.01),
            size: [64, 64],
            forward,
            depth: DepthConvention::Direct,
        }
    }

    /// The faded instances draw after each instance pass, one stage per
    /// level at `bits | L` under mode 16, the pass's stage keeping the
    /// whole ones; the pattern follows the z prepass and precedes the
    /// mask apply. Control: nothing faded adds only the pattern.
    #[test]
    fn stages_follow_the_games_order() {
        use crate::app::model_preview::next::games::reach::level_frame::reach_level_frame;
        use crate::app::model_preview::next::games::reach::shadows::single_pass_mask_apply_stage;
        use crate::app::model_preview::next::games::reach::level_frame::{ReachSlot, SHADOW_MASK_TARGET};
        let visible = VisibleSet { instances: vec![(0, 1.0), (1, 0.2), (2, 0.5), (3, 0.0001), (4, 0.25)], objects: vec![9] };
        let sets = StippleSets::split(&visible);
        assert_eq!(sets.whole.instances, vec![(0, 1.0)]);
        assert_eq!(sets.whole.objects, vec![9]);
        let levels: Vec<(u32, Vec<u32>)> = sets.faded.iter().map(|(l, s)| (*l, s.instances.iter().map(|i| i.0).collect())).collect();
        assert_eq!(levels, vec![(1, vec![1, 4]), (2, vec![2])], "byte 0 draws nowhere");

        let layers = vec![(ReachSlot::MaskApply, single_pass_mask_apply_stage(SHADOW_MASK_TARGET))];
        let mut frame = reach_level_frame(ShaderId(1), layers.clone());
        let control = frame.stages.len();
        let added = insert_stipple_stages(&mut frame, &view(), &sets);
        assert_eq!(added, 6 + FADED_PASSES.len() * 2);
        let names: Vec<&str> = frame.stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap();
        assert_eq!(names[at("z prepass") + 1], "reach stipple pattern");
        assert_eq!(names[at("reach mask onto single pass") - 1], "reach stipple pattern (after shadows)");
        for (pass, base, faded_entry, bits) in FADED_PASSES {
            let i = at(pass);
            assert_eq!(frame.stages[i].entry, base);
            assert_eq!(unfade(faded_entry), (base, true));
            assert_eq!(unfade(base), (base, false), "control: the pass's own entry");
            assert_eq!(frame.stages[i].view.as_ref().and_then(|v| v.visible.clone()).map(|v| (v.instances, v.objects)), Some((sets.whole.instances.clone(), sets.whole.objects.clone())));
            let mut j = i + 1;
            while frame.stages[j].name == "reach stipple pattern" {
                j += 1;
            }
            for (k, (level, set)) in sets.faded.iter().enumerate() {
                let faded = &frame.stages[j + k];
                assert_eq!(faded.name, "reach stipple faded instances");
                assert_eq!(faded.entry, faded_entry);
                assert_eq!(faded.stencil_reference, bits | level);
                assert!(faded.clear.is_none());
                assert_eq!(faded.view.as_ref().and_then(|v| v.visible.clone()).map(|v| v.instances), Some(set.instances.clone()));
            }
        }
        assert_eq!(frame.shaders.len(), 3);

        let mut plain = reach_level_frame(ShaderId(1), layers);
        assert_eq!(insert_stipple_stages(&mut plain, &view(), &StippleSets::split(&VisibleSet { instances: vec![(0, 1.0)], objects: vec![] })), 6);
        assert_eq!(plain.stages.len(), control + 6);
    }
}
