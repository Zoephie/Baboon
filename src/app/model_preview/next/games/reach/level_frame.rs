//! Reach's level frame as data: the stage table of 4-reach-digest.md
//! section 2 (1-reach-level.md section 1.2, read in the Xbox 360 build and
//! MCC; Ares's `c_player_view::render`, `render/views/render_player_view.cpp`,
//! is the Halo 3 map it descends from), with its targets (section 6) and the
//! entries its stages ask materials for.
//!
//! | # | Stage | Here |
//! |---|---|---|
//! | 1 | clear depth, albedo, normal | the albedo stage's clear, and the single-pass stage's (which runs first) |
//! | 2 | z prepass (`shadow_generate`, opaque) | [`Z_PREPASS`], depth only |
//! | 4 | single-pass lighting: decorators, imposters, objects, sky 0, far instances | [`SINGLE_PASS`] into the accumulation and normal, laying depth |
//! | 5 | albedo: structure, objects, sky 1, decals | [`ALBEDO`] into albedo and normal |
//! | 7 | shadow mask | the mask target cleared white; per-caster stages at [`ReachSlot::ShadowMask`] |
//! | 8 | mask onto single-pass output | [`ReachSlot::MaskApply`] (explicit 144) |
//! | 9 | static lighting: objects, structure, sky 2, decals | [`STATIC_LIGHTING`], depth tested, not written |
//! | 10 | dynamic lights | [`ReachSlot::Lights`] |
//! | 11 | water | [`ReachSlot::Water`] |
//! | 12 | fog table, screen fog, planar fog | [`ReachSlot::Fog`] (explicit 128, 142) |
//! | 13 | transparents | [`TRANSPARENT`], far to near |
//! | 14 | particles, rain | [`ReachSlot::Particles`] |
//! | 16 | lens flares | [`ReachSlot::Flares`] |
//! | 17 | bloom, exposure, composite | Reach's composite ([`super::object_frame::reach_composite_stage`]) |
//!
//! Stage 4 before 5 is the game's order. The single-pass stage draws what a
//! material answers [`SINGLE_PASS`] for: parts flagged `cannot render two
//! pass` and, in MCC, instances beyond 12 wu plus their radius with no decal
//! on them (digest section 1a); the distance rule is the scene builder's
//! (which entry it hands an instance), not this table's.
//!
//! Formats: albedo `RGBA8`, normal `R10G10B10A2` (3-reach-carryover.md
//! section 5.1), the shadow mask `RGBA8`, the scene copy `RGBA16F`, the fog
//! table `RGBA16F` at 256². The accumulation is the executor's HDR target
//! (`RGBA16F`), where the game's is `R11G11B10F`: wider, and nothing reads
//! its alpha in the game (the composite reads it only where nothing drew).

use crate::app::model_preview::next::gpu::{DEPTH_CLEAR, ShaderId, StencilKey};
use crate::app::model_preview::next::scene::{DrawableTags, EntryName};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::{ClearValues, DrawOrder, FrameDesc, PassFilter, Select, StageDesc, StageKind, TargetDesc, TargetSet};

/// Stage 2: opaque parts' `shadow_generate`, depth only.
pub const Z_PREPASS: EntryName = EntryName("reach_z_prepass");
/// Stage 4: a material's single-pass entry, where it draws single-pass.
pub const SINGLE_PASS: EntryName = EntryName("reach_single_pass");
/// Stage 5: `albedo`.
pub const ALBEDO: EntryName = EntryName("albedo");
/// Stage 9: the part's static entry (`lightmaps::static_entry`).
pub const STATIC_LIGHTING: EntryName = EntryName("reach_static_lighting");
/// Stage 13: blended parts' static entry, as pass 2 (digest section 1a:
/// "Transparent structure parts draw `static_*` as pass 2").
pub const TRANSPARENT: EntryName = EntryName("reach_transparent");

/// The albedo target (frame target 0, as Halo 3's level frame keeps it).
pub const ALBEDO_TARGET: TargetRef = TargetRef::Frame(0);
/// The normal target (1).
pub const NORMAL_TARGET: TargetRef = TargetRef::Frame(1);
/// The screen shadow mask (2).
pub const SHADOW_MASK_TARGET: TargetRef = TargetRef::Frame(2);
/// The scene copy water and refraction read (`accum_resolve_camo`) (3).
pub const SCENE_COPY_TARGET: TargetRef = TargetRef::Frame(3);
/// The fog table (4).
pub const FOG_TABLE_TARGET: TargetRef = TargetRef::Frame(4);

/// The fog table's side (explicit 128's `albedo` entry, 1-reach-level.md
/// section 5.3).
pub const FOG_TABLE_SIDE: u32 = 256;

/// The frame's own targets, in [`TargetRef::Frame`] order.
pub fn frame_targets() -> Vec<TargetDesc> {
    vec![
        TargetDesc { name: "albedo", format: wgpu::TextureFormat::Rgba8Unorm, size: None },
        TargetDesc { name: "normal", format: wgpu::TextureFormat::Rgb10a2Unorm, size: None },
        TargetDesc { name: "shadow_mask", format: wgpu::TextureFormat::Rgba8Unorm, size: None },
        TargetDesc { name: "scene_copy", format: wgpu::TextureFormat::Rgba16Float, size: None },
        TargetDesc { name: "fog_table", format: wgpu::TextureFormat::Rgba16Float, size: Some([FOG_TABLE_SIDE; 2]) },
    ]
}

/// Where a layer's own stages go in the table, after the stage of the same
/// number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReachSlot {
    /// After single-pass lighting (4): decorators, imposters.
    SinglePass,
    /// After albedo (5): decals into albedo and normal.
    Albedo,
    /// Stage 7: per casting root object into the mask, SSAO.
    ShadowMask,
    /// Stage 8: the mask onto the single-pass output.
    MaskApply,
    /// After static lighting (9): lit decals.
    StaticLighting,
    /// Stage 10.
    Lights,
    /// Stage 11.
    Water,
    /// Stage 12.
    Fog,
    /// Before the sorted transparents (13): sky 3.
    Transparents,
    /// Stage 14.
    Particles,
    /// Stage 16.
    Flares,
}

/// The stencil modes Reach's frame draws with, as MCC's
/// `g_stencil_mode_settings` (M `0x142030680`, 3-reach-carryover appendix A)
/// holds them, both faces alike; the reference is the stage's
/// (`StageDesc::stencil_reference`, `set_stencil_mode_with_value`'s value).
/// Mode 0 and any mode not listed: no stencil.
///
/// - 9 (decorators, instance imposters): always, pass replace, write 0xA0.
/// - 10 (`c_decal_system` render, `sub_14019A950`): not equal, read 0x20:
///   decals stay off what set bit 5 (objects).
/// - 16 (an object's render model, `sub_14089C690` from
///   `c_object_renderer::setup_per_object_render_state` M `0x140885320`):
///   greater on the fade bits (read 0x07), pass replace, write 0xF8.
/// - 31 (object albedo decals, `sub_140881EA0`): not equal, read 0x80.
pub fn reach_stencil_mode(mode: u8) -> StencilKey {
    let face = |compare, pass_op| wgpu::StencilFaceState { compare, fail_op: wgpu::StencilOperation::Keep, depth_fail_op: wgpu::StencilOperation::Keep, pass_op };
    let state = |compare, pass_op, read_mask, write_mask| {
        let f = face(compare, pass_op);
        StencilKey::new(&wgpu::StencilState { front: f, back: f, read_mask, write_mask })
    };
    use wgpu::{CompareFunction as C, StencilOperation as O};
    match mode {
        9 => state(C::Always, O::Replace, 0x00, 0xA0),
        10 => state(C::NotEqual, O::Keep, 0x20, 0x00),
        16 => state(C::Greater, O::Replace, 0x07, 0xF8),
        31 => state(C::NotEqual, O::Keep, 0x80, 0x00),
        _ => StencilKey::NONE,
    }
}

/// The value an object's albedo draws stencil mode 16 with: the object bit
/// 0x20 (`setup_per_object_render_state` passes 32; 0xA0 only in pass 6)
/// and the fade bits of a whole object, `(255·3 + 253) / 254 & 7` = 4
/// (`sub_14089C690`).
pub const OBJECT_STENCIL_REFERENCE: u32 = 0x20 | 4;

/// The reference object albedo decals test mode 31 against.
pub const OBJECT_DECAL_STENCIL_REFERENCE: u32 = 0x80;

/// What the frame's own draw stages select.
pub const LEVEL_TAGS: DrawableTags = DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE).union(DrawableTags::OBJECT).union(DrawableTags::SKY);

fn draw(name: &'static str, targets: TargetSet, pass: PassFilter, entry: EntryName) -> StageDesc {
    StageDesc { name, kind: StageKind::Draw, targets, select: Select { tags: LEVEL_TAGS, pass }, entry, ..StageDesc::default() }
}

/// Reach's level frame (see the module doc), compositing with `composite`
/// (a [`super::object_frame::reach_composite_stage`] id) over black, with
/// `layers` (each at its slot, in the order given) in place.
pub fn reach_level_frame(composite: ShaderId, mut layers: Vec<(ReachSlot, StageDesc)>) -> FrameDesc {
    let depth = Some(TargetRef::Depth);
    let set = |color: Vec<TargetRef>, inputs: Vec<TargetRef>| TargetSet { color, depth, inputs };
    let mut take = |slot: ReachSlot| -> Vec<StageDesc> {
        let (here, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut layers).into_iter().partition(|(at, _)| *at == slot);
        layers = rest;
        here.into_iter().map(|(_, stage)| stage).collect()
    };
    let mut stages = vec![
        StageDesc {
            clear: Some(ClearValues { color: None, depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
            order: DrawOrder::FrontToBack,
            ..draw("z prepass", set(Vec::new(), Vec::new()), PassFilter::Opaque, Z_PREPASS)
        },
        StageDesc {
            clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
            ..draw("single pass", set(vec![TargetRef::Hdr, NORMAL_TARGET], Vec::new()), PassFilter::Opaque, SINGLE_PASS)
        },
    ];
    stages.extend(take(ReachSlot::SinglePass));
    stages.push(StageDesc {
        name: "clear albedo first",
        kind: StageKind::Clear,
        targets: TargetSet { color: vec![ALBEDO_TARGET], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
        ..StageDesc::default()
    });
    // No clear: the normal target keeps what the single-pass stage wrote.
    // Objects stamp their stencil bit here (mode 16 at the object value).
    stages.push(StageDesc { stencil_reference: OBJECT_STENCIL_REFERENCE, ..draw("albedo", set(vec![ALBEDO_TARGET, NORMAL_TARGET], Vec::new()), PassFilter::Opaque, ALBEDO) });
    stages.extend(take(ReachSlot::Albedo));
    stages.push(StageDesc {
        name: "shadow mask",
        kind: StageKind::Clear,
        targets: TargetSet { color: vec![SHADOW_MASK_TARGET], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([1.0; 4]), depth: None, stencil: None }),
        ..StageDesc::default()
    });
    stages.extend(take(ReachSlot::ShadowMask));
    stages.extend(take(ReachSlot::MaskApply));
    stages.push(StageDesc { depth_read_only: true, ..draw("static lighting", set(vec![TargetRef::Hdr], Vec::new()), PassFilter::Opaque, STATIC_LIGHTING) });
    stages.extend(take(ReachSlot::StaticLighting));
    stages.extend(take(ReachSlot::Lights));
    stages.extend(take(ReachSlot::Water));
    stages.extend(take(ReachSlot::Fog));
    stages.extend(take(ReachSlot::Transparents));
    stages.push(StageDesc {
        depth_read_only: true,
        order: DrawOrder::BackToFront,
        ..draw("transparents", set(vec![TargetRef::Hdr], Vec::new()), PassFilter::Transparent, TRANSPARENT)
    });
    stages.extend(take(ReachSlot::Particles));
    stages.extend(take(ReachSlot::Flares));
    stages.push(StageDesc {
        name: "composite",
        kind: StageKind::FullScreen(composite),
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: vec![TargetRef::Hdr, TargetRef::Depth] },
        clear: Some(ClearValues { color: Some([0.0, 0.0, 0.0, 1.0]), depth: None, stencil: None }),
        select: Select { tags: DrawableTags::ALL, pass: PassFilter::All },
        state_override: Some(crate::app::model_preview::next::games::halo3::object_frame::composite_state()),
        ..StageDesc::default()
    });
    FrameDesc { targets: frame_targets(), stages, shaders: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::stages::desc::TargetFormats;

    fn names(frame: &FrameDesc) -> Vec<&'static str> {
        frame.stages.iter().map(|stage| stage.name).collect()
    }

    /// The game's order: prepass, single pass before albedo (4 before 5),
    /// the mask cleared before static lighting, transparents far to near,
    /// the composite last reading the accumulation and depth.
    #[test]
    fn the_table_follows_the_games_order() {
        let frame = reach_level_frame(ShaderId(3), Vec::new());
        assert_eq!(
            names(&frame),
            ["z prepass", "single pass", "clear albedo first", "albedo", "shadow mask", "static lighting", "transparents", "composite"]
        );
        let stage = |name: &str| frame.stages.iter().find(|stage| stage.name == name).unwrap();
        assert_eq!(stage("single pass").entry, SINGLE_PASS);
        assert_eq!(stage("albedo").targets.color, [ALBEDO_TARGET, NORMAL_TARGET]);
        assert!(stage("albedo").clear.is_none(), "the normal target keeps the single-pass stage's");
        assert!(stage("static lighting").depth_read_only && stage("transparents").depth_read_only);
        assert!(!stage("albedo").depth_read_only, "albedo lays depth");
        assert_eq!(stage("transparents").order, DrawOrder::BackToFront);
        assert_eq!(stage("composite").targets.inputs, [TargetRef::Hdr, TargetRef::Depth]);
    }

    /// A layer lands after its stage and before the next; layers of one slot
    /// keep their order; the control, a layer at another slot, lands
    /// elsewhere.
    #[test]
    fn layers_land_at_their_slots() {
        let layer = |name| StageDesc { name, ..StageDesc::default() };
        let frame = reach_level_frame(
            ShaderId(3),
            vec![(ReachSlot::Water, layer("water")), (ReachSlot::Albedo, layer("decals")), (ReachSlot::Albedo, layer("decals 2")), (ReachSlot::SinglePass, layer("decorators"))],
        );
        let at = |name| names(&frame).iter().position(|known| *known == name).unwrap();
        assert!(at("single pass") < at("decorators") && at("decorators") < at("albedo"));
        assert!(at("albedo") < at("decals") && at("decals") < at("decals 2") && at("decals 2") < at("shadow mask"));
        assert!(at("static lighting") < at("water") && at("water") < at("transparents"));
    }

    /// The targets' formats are the game's (albedo RGBA8, normal
    /// R10G10B10A2), each its own texture, the fog table its own size.
    #[test]
    fn targets_are_the_games_formats() {
        let frame = reach_level_frame(ShaderId(3), Vec::new());
        let formats = TargetFormats::scene(&frame);
        assert_eq!(formats.of(ALBEDO_TARGET), Some(wgpu::TextureFormat::Rgba8Unorm));
        assert_eq!(formats.of(NORMAL_TARGET), Some(wgpu::TextureFormat::Rgb10a2Unorm));
        assert_eq!(frame.target_size(4, [800, 600]), Some([FOG_TABLE_SIDE; 2]));
        assert_eq!(frame.target_size(0, [800, 600]), Some([800, 600]));
        let ordinals = frame.target_ordinals([800, 600]);
        assert_ne!(ordinals[0], ordinals[2], "albedo and the mask share a format but not a texture");
    }

    /// The stencil as Reach runs it, simulated with the modes' states: an
    /// object's albedo (mode 16 at the object value) sets bit 5, and the
    /// decal system's test (mode 10, and Halo 3's decal stencil B-8's layer
    /// draws with: equal on bit 5 at reference 0) then fails on the object
    /// and passes on the structure. The control: with no object stamp, the
    /// decal passes on the object's pixel too.
    #[test]
    fn objects_keep_decals_off_by_their_stencil_bit() {
        fn passes(key: StencilKey, reference: u32, stored: u32) -> bool {
            let s = key.state();
            let (r, v) = (reference & s.read_mask, stored & s.read_mask);
            match s.front.compare {
                wgpu::CompareFunction::Always => true,
                wgpu::CompareFunction::Equal => r == v,
                wgpu::CompareFunction::NotEqual => r != v,
                wgpu::CompareFunction::Greater => r > v,
                other => panic!("{other:?}"),
            }
        }
        fn write(key: StencilKey, reference: u32, stored: u32) -> u32 {
            let s = key.state();
            match s.front.pass_op {
                wgpu::StencilOperation::Replace => (stored & !s.write_mask) | (reference & s.write_mask),
                _ => stored,
            }
        }
        let object = reach_stencil_mode(16);
        assert!(passes(object, OBJECT_STENCIL_REFERENCE, 0));
        let stamped = write(object, OBJECT_STENCIL_REFERENCE, 0);
        assert_eq!(stamped, 0x20);
        let decals = reach_stencil_mode(10);
        assert!(!passes(decals, 0x20, stamped), "a decal on the object");
        assert!(passes(decals, 0x20, 0), "a decal on the structure");
        // B-8's Halo 3 decal stencil: equal, read 0x20, reference 0.
        let face = wgpu::StencilFaceState { compare: wgpu::CompareFunction::Equal, fail_op: wgpu::StencilOperation::Keep, depth_fail_op: wgpu::StencilOperation::Keep, pass_op: wgpu::StencilOperation::Keep };
        let halo3 = StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 32, write_mask: 0 });
        assert!(!passes(halo3, 0, stamped) && passes(halo3, 0, 0), "Halo 3's decal test agrees with mode 10");
        assert!(passes(decals, 0x20, write(StencilKey::NONE, OBJECT_STENCIL_REFERENCE, 0)), "control: no stamp, the decal lands");
        assert!(passes(reach_stencil_mode(31), OBJECT_DECAL_STENCIL_REFERENCE, stamped), "object decals land on the object");
        let frame = reach_level_frame(ShaderId(3), Vec::new());
        assert_eq!(frame.stages.iter().find(|s| s.name == "albedo").map(|s| s.stencil_reference), Some(OBJECT_STENCIL_REFERENCE));
    }
}
