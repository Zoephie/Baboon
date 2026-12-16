//! Halo 2's decorators in a level (package H2-D): the scenario's placements
//! (H2-E's `decorators_halo2`, the cache blocks' 24-byte records) drawn
//! through each set's shader passes and the class's classification of the
//! kit's `decorator` vertex shader, translated (`decorator_stage`) and
//! linked with `shaders::link_translated`. Read from MCC `halo2_tag_test`
//! through the IDA bridge:
//!
//! - **The record** (`rasterizer_decorator_models_draw` M `0x94AE50`): word 0
//!   class 0–2, permutation 3–8, yaw 9–12, tint 13–15, scale 16–19, normal
//!   20–31; word 1 the place in its 8 wu cell; words 2 and 3 the placement's
//!   own tint and lightmap colours; word 4 the light direction; word 5 a
//!   float, the light's share. [`placement_record`] stands it as the GL
//!   preview's [`Record`], its cell counted from the octree's least corner.
//! - **The colour** (`decorator_placement_colors` M `0x6AEF00`): the
//!   permutation's two tints mixed by the tint bits (×1/7), times the own tint
//!   by the base map tint percentage (`own·b + 1 − b`), times the own
//!   lightmap colour by the lightmap tint percentage (`own·l + (1 − l)·½`),
//!   both percentages held to 0..1 ([`placement_colour`]).
//! - **A model** (`0x94AE50`): one draw per placement, five vertex rows at
//!   c203: the light direction (negated when its z ≥ 0) with `w =
//!   clamp((share − min)·k)`, `min` and `k = 1 / max(max − min, 0.001)` the
//!   set's `lighting min/max scale` with 0 read as 0.4 and 2.0
//!   (`decorator_set_postprocess` M `0x6AE5E0`, [`lighting_terms`]); c204–c206
//!   the placement's rows `[forward·S | left·S | up·S | position]`; c207 the
//!   colour, `w` 1. The vertex shader places the model itself, so a model
//!   here is the set's raw vertices drawn once per placement, its instance
//!   transform those rows.
//! - **Quads and decals**: the GL preview's `bake_halo_2`, which builds them
//!   as the cache builder does (corner offsets and axes for the vertex
//!   shader to turn), one placement at a time so each vertex takes its own
//!   placement's colour (cut to a byte, no alpha, as `bake_halo_2` packs it).
//!   Their stream positions are counted from the octree's least corner; the
//!   instance carries that corner and the bank shifts the view by it.
//! - **The view's rows** (`0x9108A0`, the view constants c0–c11): c4 the
//!   eye's right with `w` 1, c5 its up with `w` ½, c7 the eye with `w` 768
//!   ([`view_rows`]). `c53` the fade, `(k, 3, 0, 1)` with `k` 0.375, 0.1875,
//!   0.125 for close, medium, far (`0xE979C4`, `0xE979D0`), set per draw.
//!   Which fade a draw takes is the permutation's `fade distance`
//!   `[inferred: the submit's packing of the index was not read; the GL
//!   preview's reading]`. The record never relights: no lighting record.
//!
//! Drawn: by the game's own gather (`decorator_visibility_gather` M
//! `0x6D07E0`: leaf cells inside the camera ± 40 wu box and the frustum, at
//! most 256, no portals), each instance knowing its leaf; `halo2_compose`
//! draws them in their own copy of each world layer stage. The gather's clip
//! of the box to the projection's world bounds (`+244`) is not applied (the
//! frustum test stands in).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use blam_sim::decorators::decorators_halo2::{Halo2Decorators, RawPlacement, decode_placement};
#[cfg(test)]
use blam_sim::decorators::decorators_halo2::DecoratorGroup;
use blam_sim::render::render_water_halo2::Halo2Water;

use super::level::{bone_rows, engine_bank, view_axes};
use super::materials::{h2_pass_state, pass_textures, write_member};
use super::shaders::{DEPTH_BIAS_MEMBER, H2Stages, PIN_FAR_MEMBER, link_translated};
use blam_sim::math::real_math::cross;
use blam_sim::math::real_math::perpendicular;
use crate::app::model_preview::decorators::{ClassKind, Halo2Set, Record, bake_halo_2, read_halo_2_set};
use blam_sim::render::pass_animation_dx9::Dx9Clock;
use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use blam_sim::decorators::decorators_halo2::DecoratorSlot;
use crate::app::model_preview::h2::shader::level_resolve::H2LevelUse;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
use blam_sim::math::bounds::Aabb;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_mesh::SortPoint;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render::HEADER_BYTES;

/// A cell's edge, world units.
pub const CELL: f32 = 8.0;

/// Bytes of one [`decorator_layout`] vertex.
pub const DECORATOR_STRIDE: u32 = 136;

/// `0xE979C4`: the fade's rate by `fade distance` (close, medium, far).
#[cfg(test)]
pub const FADE_RATES: [f32; 3] = [0.375, 0.1875, 0.125];
/// `0xE979D0`: the fade's offset, 3 for each.
pub const FADE_OFFSET: f32 = 3.0;

/// `decorator_set_postprocess`' stand-ins for a 0 `lighting min/max scale`.
pub const DEFAULT_LIGHTING_MIN: f32 = 0.4;
pub const DEFAULT_LIGHTING_MAX: f32 = 2.0;

/// The vertex a translated decorator (or water) stage reads, every input
/// `shaders::TRANSLATED_FED` feeds at its semantic's location:
/// `POSITION0` (a quad's placement, a model's raw position, a water grid
/// point), the model frame and texcoord, node indices and weights (zero),
/// `TEXCOORD1` (zero), `COLOR0` (the baked colour), `TEXCOORD4` (a quad
/// corner's offset) and `TEXCOORD5` (its axis).
pub fn decorator_layout() -> VertexLayout {
    let at = |semantic: &str| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).expect("a semantic of the fixed table");
    let attribute = |semantic: &str, format, offset| VertexAttribute { location: at(semantic), format, offset };
    VertexLayout {
        stride: DECORATOR_STRIDE,
        attributes: vec![
            attribute("POSITION0", VertexFormat::Float32x3, 0),
            attribute("NORMAL0", VertexFormat::Float32x3, 12),
            attribute("TEXCOORD0", VertexFormat::Float32x2, 24),
            attribute("TANGENT0", VertexFormat::Float32x3, 32),
            attribute("BINORMAL0", VertexFormat::Float32x3, 44),
            attribute("BLENDINDICES0", VertexFormat::Float32x4, 56),
            attribute("BLENDWEIGHT0", VertexFormat::Float32x4, 72),
            attribute("TEXCOORD1", VertexFormat::Float32x2, 88),
            attribute("COLOR0", VertexFormat::Float32x4, 96),
            attribute("TEXCOORD4", VertexFormat::Float32x3, 112),
            attribute("TEXCOORD5", VertexFormat::Float32x3, 124),
        ],
    }
}

/// One [`decorator_layout`] vertex.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DecoratorVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub texcoord: [f32; 2],
    pub tangent: [f32; 3],
    pub binormal: [f32; 3],
    pub color: [f32; 4],
    pub offset: [f32; 3],
    pub axis: [f32; 3],
}

impl DecoratorVertex {
    pub fn write(&self, bytes: &mut Vec<u8>) {
        let zeros = [0.0f32; 10];
        let floats = self
            .position
            .iter()
            .chain(&self.normal)
            .chain(&self.texcoord)
            .chain(&self.tangent)
            .chain(&self.binormal)
            .chain(&zeros)
            .chain(&self.color)
            .chain(&self.offset)
            .chain(&self.axis);
        for value in floats {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
}

/// The octree's least corner: the root's centre (`grid origin`) less its
/// half-size. Every leaf's corner is this plus a whole number of cells.
pub fn root_corner(decorators: &Halo2Decorators) -> [f32; 3] {
    let half = decorators.root_half_size();
    decorators.grid_origin.map(|c| c - half)
}

/// `raw`, a placement of the leaf whose least corner is `corner`, as the GL
/// preview's record, its cell counted from `root` (module doc).
pub(in crate::app::model_preview) fn placement_record(raw: &RawPlacement, corner: [f32; 3], root: [f32; 3]) -> Record {
    let w0 = raw.internal;
    let w1 = raw.position;
    Record {
        class: (w0 & 0x7) as usize,
        permutation: ((w0 >> 3) & 0x3F) as usize,
        yaw: ((w0 >> 9) & 0xF) as u8,
        tint: ((w0 >> 13) & 0x7) as u8,
        scale: ((w0 >> 16) & 0xF) as u8,
        normal: [((w0 >> 20) & 0xF) as u8, ((w0 >> 24) & 0xF) as u8, ((w0 >> 28) & 0xF) as u8],
        cell: std::array::from_fn(|k| ((corner[k] - root[k]) / CELL).round() as i32),
        place: [(w1 & 0x3FF) as u16, ((w1 >> 10) & 0x3FF) as u16, ((w1 >> 20) & 0xFFF) as u16],
    }
}

/// `pixel32_to_real_rgb_color`.
pub fn pixel32_rgb(word: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| ((word >> shift) & 0xFF) as f32 / 255.0)
}

/// `decorator_placement_colors` (module doc): the permutation's `tints`,
/// its base map and lightmap tint percentages, the record's tint bits and
/// the placement's own tint and lightmap words, multiplied as the draw
/// multiplies the two.
pub fn placement_colour(tints: [[f32; 3]; 2], base_map_tint: f32, lightmap_tint: f32, tint_bits: u8, own_tint: u32, own_lightmap: u32) -> [f32; 3] {
    let held = |v: f32| if v >= 0.0 { v.min(1.0) } else { 0.0 };
    let (b, l) = (held(base_map_tint), held(lightmap_tint));
    let t = f32::from(tint_bits) * 0.142_857_15;
    let (tint, lightmap) = (pixel32_rgb(own_tint), pixel32_rgb(own_lightmap));
    std::array::from_fn(|c| {
        let mixed = (1.0 - t) * tints[0][c] + tints[1][c] * t;
        let base = mixed * (tint[c] * b + (1.0 - b));
        let light = lightmap[c] * l + (1.0 - l) * 0.5;
        base * light
    })
}

/// A colour as a vertex's `D3DCOLOR` holds it (as `bake_halo_2` packs
/// it): each channel cut to a byte, no alpha.
pub fn vertex_colour(colour: [f32; 3]) -> [f32; 4] {
    let [r, g, b] = colour.map(|c| f32::from((c * 255.0) as u8) / 255.0);
    [r, g, b, 0.0]
}

/// `decorator_set_postprocess`: the set's `lighting min scale` and the
/// reciprocal of its range (module doc).
pub fn lighting_terms(min: f32, max: f32) -> (f32, f32) {
    let min = if min.abs() < 1e-4 { DEFAULT_LIGHTING_MIN } else { min };
    let max = if max.abs() < 1e-4 { DEFAULT_LIGHTING_MAX } else { max };
    (min, 1.0 / (max - min).max(0.001))
}

/// A model's c203: its light direction (decoded, already negated where its
/// z ≥ 0) and `w`, its share past the set's least, held to 0..1 (a NaN
/// share is 0, as the draw's `>= 0` test reads it).
pub fn model_light_row(direction: [f32; 3], share: f32, (min, k): (f32, f32)) -> [f32; 4] {
    let w = (share - min) * k;
    let w = if w >= 0.0 { w.min(1.0) } else { 0.0 };
    [direction[0], direction[1], direction[2], w]
}

/// `c53` for a permutation's fade: `(k, 3, 0, 1)`; none holds the scale at 1.
pub fn fade_row(rate: Option<f32>) -> [f32; 4] {
    match rate {
        Some(k) => [k, FADE_OFFSET, 0.0, 1.0],
        None => [0.0, 1.0, 1.0, 1.0],
    }
}

/// A model placement's transform `[forward·S | left·S | up·S | position]`
/// (`0x94AE50`): the axes a yaw about up, or, aligned to the ground, about
/// the record's normal (its perpendicular and their cross turned by the yaw).
pub(in crate::app::model_preview) fn model_transform(record: &Record, align_to_normal: bool, scale: f32, position: [f32; 3]) -> [f32; 12] {
    let (sin, cos) = record.yaw().sin_cos();
    let [forward, left, up]: [[f32; 3]; 3] = if align_to_normal {
        let n = record.normal();
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let up = if length != 0.0 { n.map(|c| c / length) } else { n };
        let along = perpendicular(up);
        let across = cross(up, along);
        [std::array::from_fn(|k| across[k] * sin + along[k] * cos), std::array::from_fn(|k| across[k] * cos - along[k] * sin), up]
    } else {
        [[cos, sin, 0.0], [-sin, cos, 0.0], [0.0, 0.0, 1.0]]
    };
    let s = |v: [f32; 3]| v.map(|c| c * scale);
    let [f, l, u] = [s(forward), s(left), s(up)];
    [f[0], f[1], f[2], l[0], l[1], l[2], u[0], u[1], u[2], position[0], position[1], position[2]]
}

/// c4, c5 and c7 of the view constants (`0x9108A0`): right `w` 1, up `w` ½,
/// the eye less `shift` (the instance's corner) `w` 768.
pub fn view_rows(view: &View, shift: [f32; 3]) -> [[f32; 4]; 3] {
    let (right, up, _) = view_axes(view);
    let eye = view.position;
    [[right[0], right[1], right[2], 1.0], [up[0], up[1], up[2], 0.5], [eye[0] - shift[0], eye[1] - shift[1], eye[2] - shift[2], 768.0]]
}

/// The bank a decorator draw reads: the level's (`level::engine_bank`) with
/// the view's rows, the fade, and for a model its five rows (c203 and c207
/// from `own`, c204–c206 the transform's rows); for a quad or decal the
/// view-projection and eye shifted by the instance's translation (its
/// stream is counted from there).
pub fn decorator_bank(view: &View, transform: &[f32; 12], rigid: bool, rows: &[[f32; 4]; blam_sim::render::render_globals_dx9::DX9_TEXTURE_ROWS], own: Option<&[[f32; 4]; 2]>, fade: [f32; 4]) -> Vec<[f32; 4]> {
    let bones = bone_rows(transform);
    let (_, _, back) = view_axes(view);
    let mut bank = engine_bank(view, &bones, rows, back);
    let shift = if rigid { [0.0; 3] } else { [transform[9], transform[10], transform[11]] };
    for row in bank.iter_mut().take(4) {
        row[3] += row[0] * shift[0] + row[1] * shift[1] + row[2] * shift[2];
    }
    let [c4, c5, c7] = view_rows(view, shift);
    bank[4] = c4;
    bank[5] = c5;
    bank[7] = c7;
    bank[53] = fade;
    if rigid {
        let own = own.copied().unwrap_or([[0.0, 0.0, -1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
        bank[203] = own[0];
        bank[204..207].copy_from_slice(&bones);
        bank[207] = own[1];
    }
    bank
}

/// Each model placement's c203 and c207, by scene instance.
pub type H2DecoratorRows = Arc<OnceLock<HashMap<u32, [[f32; 4]; 2]>>>;

/// What a translated pass is drawn for.
#[derive(Clone)]
pub enum TranslatedUse {
    /// A decorator class's pass: a model (`rigid`) or a quad or decal, its
    /// permutation's fade row.
    Decorator { rigid: bool, fade: [f32; 4], rows: H2DecoratorRows },
    /// The water grid (`super::water`): its definition, the far clip its fog
    /// ramp is scaled to, and the reflection's stages.
    /// `named`: the pixel shader's constants declared by name, with their
    /// registers (`water::named_registers`).
    /// `flipbook`: the bump's `bitmap index` animation (`water::WaterFlipbook`).
    Water {
        water: Box<Halo2Water>,
        z_far: f32,
        cull: Option<blam_render::rasterizer::rasterizer_states::CullKey>,
        named: Vec<(String, u32)>,
        flipbook: Option<Arc<super::water::WaterFlipbook>>,
    },
}

/// One pass drawn through a translated vertex stage (a decorator class's,
/// the water's) as a material.
pub struct H2TranslatedMaterial {
    entry: EntryName,
    pass: Dx9DrawPass,
    stages: H2Stages,
    pass_ref: PassRef,
    textures: Vec<MaterialTexture>,
    blend_constant: Option<[f64; 4]>,
    sort_layer: u8,
    usage: TranslatedUse,
}

impl H2TranslatedMaterial {
    /// `pass` (its `vertex_source` the translated stage) drawn for `entry`.
    /// `textures` replaces bindings by texture stage (the water's
    /// reflection).
    pub(in crate::app::model_preview) fn new(pass: &Dx9DrawPass, entry: EntryName, sort_layer: u8, usage: TranslatedUse, replace: &[(u32, MaterialTexture)]) -> Result<Self, String> {
        let source = pass.vertex_source.as_deref().ok_or("the pass has no translated vertex stage")?;
        // The water projects its reflection and refraction reads from its
        // clip position: the turn goes in its bank (`block_for`).
        let stages = match &usage {
            TranslatedUse::Water { .. } => super::shaders::link_translated_turned_in_bank(source, pass.fragment.glsl())?,
            TranslatedUse::Decorator { .. } => link_translated(source, pass.fragment.glsl())?,
        };
        let (mut state, blend_constant) = h2_pass_state(pass, false);
        // The pass's own `cull state` where read (the water's is `none`).
        if let TranslatedUse::Water { cull: Some(cull), .. } = &usage {
            state.cull = *cull;
        }
        let pass_ref = PassRef { vertex: stages.vertex.id(), fragment: Some(stages.fragment.id()), layout: decorator_layout().id(), interface: Some(stages.interface.clone()), state };
        let mut textures = pass_textures(pass, &stages.interface);
        for (slot, texture) in replace {
            let name = format!("s{slot}");
            if let Some(at) = stages.interface.textures.iter().position(|b| b.name == name) {
                textures[at] = texture.clone();
            }
        }
        Ok(Self { entry, pass: pass.clone(), stages, pass_ref, textures, blend_constant, sort_layer, usage })
    }

    /// `textures` with the flipbook's stage bound to its image at `time`.
    pub(in crate::app::model_preview) fn bind_flipbook_frame(&self, textures: &mut [MaterialTexture], flipbook: &super::water::WaterFlipbook, time: f32) {
        let name = format!("s{}", flipbook.slot);
        if let (Some(at), Some(frame)) = (self.stages.interface.textures.iter().position(|b| b.name == name), flipbook.frames.get(flipbook.frame_at(time)))
            && let Some(texture) = textures.get_mut(at) {
                *texture = frame.clone();
            }
    }

    /// The block past the header for one draw at `transform` (a decorator's
    /// instance transform; the water's is its own, from the view).
    pub fn block_for(&self, view: &View, transform: &[f32; 12], time: f32, instance: u32) -> Vec<u8> {
        let Some(block) = self.stages.interface.block.as_ref() else { return Vec::new() };
        let clock = Dx9Clock { time, values: None };
        let rows = self.pass.texture_rows_at(clock, &[0.0; 4]);
        let mut pixel_overrides: Vec<(u32, [f32; 4])> = Vec::new();
        let bank = match &self.usage {
            TranslatedUse::Decorator { rigid, fade, rows: own } => {
                let own = own.get().and_then(|all| all.get(&instance));
                decorator_bank(view, transform, *rigid, &rows, own, *fade)
            }
            TranslatedUse::Water { water, z_far, .. } => {
                let placed = super::water::water_transform(water, &super::water::WaterCamera::of(view));
                let mut bank = decorator_bank(view, &placed, true, &rows, None, fade_row(None));
                // The node matrix is the grid's; no model rows.
                bank[203..208].fill([0.0; 4]);
                // The stage is linked turned in its bank (`new`).
                super::shaders::turn_bank_clip(&mut bank);
                for (k, row) in super::water::water_vertex_rows(water, *z_far).into_iter().enumerate() {
                    bank[super::water::WATER_FIRST_ROW + k] = row;
                }
                for (register, value) in super::water::water_pixel_constants(water, view.forward).into_iter().enumerate() {
                    pixel_overrides.push((register as u32, value));
                }
                bank
            }
        };
        let mut constants: HashMap<u32, [f32; 4]> = HashMap::with_capacity(self.pass.constants.len());
        for (register, value) in &self.pass.constants {
            let mut value = *value;
            self.pass.animate_constant(*register, &mut value, clock);
            constants.insert(*register, value);
        }
        constants.extend(pixel_overrides);
        let value = |name: &str| -> Option<Vec<f32>> {
            Some(match name {
                "c" => bank.as_flattened().to_vec(),
                _ if name == DEPTH_BIAS_MEMBER => vec![self.pass.depth_bias],
                _ if name == PIN_FAR_MEMBER => vec![0.0],
                _ => {
                    // A constant the pixel shader names (`bumpenv1 :
                    // register(C0)`) reads its register.
                    let named = match &self.usage {
                        TranslatedUse::Water { named, .. } => named.iter().find(|(known, _)| known == name).map(|(_, register)| *register),
                        TranslatedUse::Decorator { .. } => None,
                    };
                    let register = match named {
                        Some(register) => register,
                        None => name.strip_prefix('c')?.parse::<u32>().ok()?,
                    };
                    constants.get(&register)?.to_vec()
                }
            })
        };
        let mut bytes = vec![0u8; (block.size as usize).saturating_sub(HEADER_BYTES)];
        for member in &block.members {
            if let Some(found) = value(&member.name) {
                write_member(&mut bytes, member, &found);
            }
        }
        bytes
    }
}

impl MaterialPasses for H2TranslatedMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == self.entry).then(|| self.pass_ref.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == self.entry { self.textures.clone() } else { Vec::new() }
    }

    /// The water's bump flipbook binds the image of the scene's time
    /// (`water::WaterFlipbook`); every other binding is the material's own.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let mut textures = self.textures(entry);
        if let TranslatedUse::Water { flipbook: Some(flipbook), .. } = &self.usage {
            self.bind_flipbook_frame(&mut textures, flipbook, draw.scene.constants.view.time);
        }
        textures
    }

    /// Every draw carries its own placement.
    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != self.entry {
            return Vec::new();
        }
        let transform = draw.scene.placed(draw.instance).unwrap_or(blam_sim::math::bounds::IDENTITY_TRANSFORM);
        self.block_for(draw.view, &transform, draw.scene.constants.view.time, draw.instance)
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        let _ = entry;
        Vec::new()
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.stages.vertex, &self.stages.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        if entry == self.entry { self.blend_constant } else { None }
    }

    fn sort_layer(&self) -> SortLayer {
        SortLayer(self.sort_layer)
    }
}

/// The class's classification of the decorator vertex shader
/// (`sub_94BB80`, as `bake_halo_2` chooses it).
pub(in crate::app::model_preview) fn class_slot(kind: ClassKind) -> DecoratorSlot {
    match kind {
        ClassKind::Model => DecoratorSlot::Rigid,
        ClassKind::FloatingDecal | ClassKind::ProjectedDecal => DecoratorSlot::Decal,
        ClassKind::ScreenFacingQuad => DecoratorSlot::ScreenFacing,
        ClassKind::AxisRotatingQuad => DecoratorSlot::AxisRotating,
        ClassKind::CrossQuad => DecoratorSlot::World,
    }
}

/// A shader's transparent sort layer from its flags (M `0x6BD3F0`, as
/// `level_resolve` reads it).
fn sort_layer_of(reader: &TagReader, shader: &str) -> u8 {
    let Ok(tag) = reader.load(shader, "shader", *b"shad") else { return 3 };
    let flags: Vec<String> = tag.root().read_flag_names("flags").unwrap_or_default().into_iter().map(|(_, n)| n.to_ascii_lowercase()).collect();
    let has = |name: &str| flags.iter().any(|n| n == name);
    match (has("water"), has("sort first")) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 3,
    }
}

/// A scene instance the decorators add.
#[derive(Debug, Clone)]
pub struct DecoratorInstanceDesc {
    /// Into [`DecoratorDrawables::meshes`].
    pub mesh: usize,
    pub transform: [f32; 12],
    /// The group's cluster.
    pub cluster: u16,
    /// Its octree leaf, which the game's gather culls by.
    pub cell: u16,
    /// A model's c203 and c207.
    pub rows: Option<[[f32; 4]; 2]>,
}

/// What the decorators add to a level's scene.
#[derive(Default)]
pub struct DecoratorDrawables {
    pub meshes: Vec<MeshDesc>,
    pub instances: Vec<DecoratorInstanceDesc>,
    /// Placements read, placements drawn (a model or a quad), materials.
    pub placements: usize,
    pub drawn: usize,
    pub materials: usize,
}

/// One set, read once.
struct SetEntry {
    set: Halo2Set,
    terms: (f32, f32),
}

/// A shader's passes through one classification, by layer.
type LayerPasses = Arc<Vec<(Dx9Layer, Dx9DrawPass)>>;

/// Builds the materials of each (shader, slot, fade), pass by pass.
struct DecoratorMaterials<'a> {
    reader: &'a TagReader,
    caches: crate::app::model_preview::materials::ResolveCaches,
    rows: H2DecoratorRows,
    passes: HashMap<(String, DecoratorSlot), LayerPasses>,
    built: HashMap<(String, DecoratorSlot, usize, u32), Option<MaterialId>>,
    failures: HashMap<String, usize>,
}

impl DecoratorMaterials<'_> {
    fn passes(&mut self, shader: &str, slot: DecoratorSlot, notes: &mut Vec<String>) -> LayerPasses {
        let key = (shader.to_ascii_lowercase(), slot);
        if let Some(known) = self.passes.get(&key) {
            return Arc::clone(known);
        }
        let mut out = Vec::new();
        match self.reader.load(shader, "shader", *b"shad") {
            Ok(tag) => {
                let textures = crate::app::model_preview::h2::shader::resolve::resolve_h2_shader(self.reader, &tag, &mut self.caches, Some(slot));
                if let Some(why) = &textures.passes_dropped {
                    let note = format!("decorator shader {shader}: {why}");
                    if !notes.contains(&note) {
                        notes.push(note);
                    }
                }
                for &layer in H2LevelUse::Structure.layers() {
                    for pass in &textures.dx9_layers[layer as usize] {
                        out.push((layer, pass.clone()));
                    }
                }
            }
            Err(error) => notes.push(format!("decorator shader {shader}: {error}")),
        }
        let out = Arc::new(out);
        self.passes.insert(key, Arc::clone(&out));
        out
    }

    /// One part per pass of `shader` drawn through `slot` over `range`.
    #[allow(clippy::too_many_arguments)]
    fn parts(&mut self, scene: &mut Vec<MaterialEntry>, shader: &str, slot: DecoratorSlot, fade: [f32; 4], range: std::ops::Range<u32>, sort: [f32; 3], notes: &mut Vec<String>) -> Vec<MeshPart> {
        let passes = self.passes(shader, slot, notes);
        let mut out = Vec::new();
        for (k, (layer, pass)) in passes.iter().enumerate() {
            let Some(entry) = super::object_frame::layer_entry(*layer, None) else { continue };
            let key = (shader.to_ascii_lowercase(), slot, k, fade[0].to_bits());
            let id = match self.built.get(&key) {
                Some(id) => *id,
                None => {
                    let usage = TranslatedUse::Decorator { rigid: slot == DecoratorSlot::Rigid, fade, rows: Arc::clone(&self.rows) };
                    let id = match H2TranslatedMaterial::new(pass, entry, sort_layer_of(self.reader, shader), usage, &[]) {
                        Ok(material) => {
                            scene.push(MaterialEntry { passes: Arc::new(material) });
                            Some(MaterialId(scene.len() as u32 - 1))
                        }
                        Err(why) => {
                            *self.failures.entry(why).or_default() += 1;
                            None
                        }
                    };
                    self.built.insert(key, id);
                    id
                }
            };
            let Some(material) = id else { continue };
            let transparent = *layer == Dx9Layer::Transparent;
            out.push(MeshPart {
                index_start: range.start,
                index_count: range.end - range.start,
                material,
                kind: if transparent { PartKind::Transparent } else { PartKind::Opaque },
                sort: transparent.then_some(SortPoint { position: sort, farther: 0.0, plane: None }),
            });
        }
        out
    }
}

/// A set's model drawn as the vertex shader places it: the set's raw
/// vertices as they are, the model's triangles.
fn model_mesh(set: &Halo2Set, model: usize, parts: Vec<MeshPart>) -> Option<MeshDesc> {
    let range = set.models.get(model)?.clone();
    // A triangle naming a vertex the set lacks is left out whole, as
    // `bake_halo_2` leaves it.
    let indices: Vec<u32> = set.indices.get(range)?.as_chunks::<3>().0.iter().filter(|t| t.iter().all(|&i| (i as usize) < set.vertices.len())).flatten().copied().collect();
    if indices.is_empty() {
        return None;
    }
    let mut bytes = Vec::with_capacity(set.vertices.len() * DECORATOR_STRIDE as usize);
    for v in set.vertices.iter() {
        DecoratorVertex { position: v.position, normal: v.normal, texcoord: v.texcoord, tangent: v.tangent, binormal: v.binormal, ..DecoratorVertex::default() }.write(&mut bytes);
    }
    let bounds = Aabb::from_points(indices.iter().map(|&i| set.vertices[i as usize].position));
    let count = indices.len() as u32;
    let parts = parts.into_iter().map(|p| MeshPart { index_start: 0, index_count: count, ..p }).collect();
    Some(MeshDesc { layout: decorator_layout(), vertices: Arc::from(bytes), indices: Arc::from(indices), parts, streams: Vec::new(), bounds })
}

/// A placement waiting to be drawn.
struct Placed {
    group: usize,
    record: Record,
    raw: RawPlacement,
    corner: [f32; 3],
}

/// The parts of a run of one permutation's quads, `start..end` of the
/// cell's indices: one per pass of its shader through its class's
/// classification.
fn run_parts(materials: &mut DecoratorMaterials<'_>, run: Option<((usize, usize), u32)>, end: u32, entry: &SetEntry, scene: &mut Vec<MaterialEntry>, sort: [f32; 3], notes: &mut Vec<String>) -> Vec<MeshPart> {
    let Some(((class, permutation), start)) = run else { return Vec::new() };
    if end == start {
        return Vec::new();
    }
    let Some(class_entry) = entry.set.classes.get(class) else { return Vec::new() };
    let Some(kind) = class_entry.kind else { return Vec::new() };
    let Some(perm) = class_entry.permutations.get(permutation) else { return Vec::new() };
    let Some(shader) = perm.shader.and_then(|s| entry.set.shaders.get(s)) else { return Vec::new() };
    materials.parts(scene, shader, class_slot(kind), fade_row(perm.fade), start..end, sort, notes)
}

/// One placement as the per-set build takes it: its record, its colour
/// (`decorator_placement_colors`), and for a model its position and c203
/// row (the level decodes both from its cache record; a set opened on its
/// own gives the GL preview's).
#[derive(Debug, Clone, Copy)]
pub(in crate::app::model_preview) struct SetPlacement {
    pub record: Record,
    pub colour: [f32; 3],
    pub model: Option<([f32; 3], [f32; 4])>,
}

/// Where a run of one set's placements stands: the set's palette index,
/// its cluster and octree leaf, the octree's least corner (which the
/// records' cells count from) and the leaf's centre less it.
pub(in crate::app::model_preview) struct SetAt {
    pub set_index: u8,
    pub cluster: u16,
    pub cell: u16,
    pub root: [f32; 3],
    pub local_centre: [f32; 3],
}

/// One set's placements as meshes, materials (pushed into `scene`) and
/// instances (module doc): each model placement one draw of its
/// permutation's model, the quads and decals of the run one mesh.
#[allow(clippy::too_many_arguments)]
fn set_drawables(at: &SetAt, entry: &mut SetEntry, mut placed: Vec<SetPlacement>, materials: &mut DecoratorMaterials<'_>, model_meshes: &mut HashMap<(u8, usize, usize), Option<usize>>, scene: &mut Vec<MaterialEntry>, out: &mut DecoratorDrawables, notes: &mut Vec<String>) {
    let SetAt { set_index, cluster, cell, root, local_centre } = *at;
    placed.sort_by_key(|p| (p.record.class, p.record.permutation));
    let mut quad_bytes = Vec::new();
    let mut quad_indices: Vec<u32> = Vec::new();
    let mut quad_parts: Vec<MeshPart> = Vec::new();
    let mut quad_points: Vec<[f32; 3]> = Vec::new();
    let mut run: Option<((usize, usize), u32)> = None;
    for p in &placed {
        let (class, permutation) = (p.record.class, p.record.permutation);
        let Some(class_entry) = entry.set.classes.get(class) else { continue };
        let Some(kind) = class_entry.kind else { continue };
        let Some(perm) = class_entry.permutations.get(permutation) else { continue };
        if perm.shader.is_none_or(|s| s >= entry.set.shaders.len()) {
            continue;
        }
        let colour = p.colour;
        if kind == ClassKind::Model {
            // One draw per placement, its rows its own.
            let Some((position, light)) = p.model else { continue };
            let key = (set_index, class, permutation);
            let mesh = match model_meshes.get(&key) {
                Some(mesh) => *mesh,
                None => {
                    let shader = &entry.set.shaders[perm.shader.unwrap_or(0)];
                    let parts = materials.parts(scene, shader, DecoratorSlot::Rigid, fade_row(perm.fade), 0..0, [0.0; 3], notes);
                    let mesh = if parts.is_empty() {
                        None
                    } else {
                        model_mesh(&entry.set, perm.index, parts).map(|desc| {
                            out.meshes.push(desc);
                            out.meshes.len() - 1
                        })
                    };
                    model_meshes.insert(key, mesh);
                    mesh
                }
            };
            let Some(mesh) = mesh else { continue };
            let scale = p.record.scale(perm.scale);
            let transform = model_transform(&p.record, perm.align_to_normal, scale, position);
            let [r, g, b] = colour;
            out.instances.push(DecoratorInstanceDesc { mesh, transform, cluster, cell, rows: Some([light, [r, g, b, 1.0]]) });
            out.drawn += 1;
            continue;
        }
        // A quad or decal: the GL preview's bake of this one record.
        if run.is_none_or(|(key, _)| key != (class, permutation)) {
            let end = quad_indices.len() as u32;
            quad_parts.extend(run_parts(materials, run.take(), end, entry, scene, local_centre, notes));
            run = Some(((class, permutation), quad_indices.len() as u32));
        }
        entry.set.records = vec![p.record];
        let baked = bake_halo_2(&entry.set, 1.0);
        if baked.vertices.len() != baked.decorator_stream.len() {
            continue;
        }
        let base = (quad_bytes.len() / DECORATOR_STRIDE as usize) as u32;
        let packed = vertex_colour(colour);
        for (v, s) in baked.vertices.iter().zip(&baked.decorator_stream) {
            DecoratorVertex { position: s.origin, normal: v.normal, texcoord: v.texcoord, tangent: v.tangent, binormal: v.binormal, color: packed, offset: s.offset, axis: s.axis }.write(&mut quad_bytes);
            // A quad turns about its placement: its corners lie
            // within its offset's length of it.
            let reach = (s.offset[0] * s.offset[0] + s.offset[1] * s.offset[1] + s.offset[2] * s.offset[2]).sqrt();
            quad_points.push(s.origin.map(|c| c - reach));
            quad_points.push(s.origin.map(|c| c + reach));
        }
        quad_indices.extend(baked.indices.iter().map(|&i| base + i));
        out.drawn += 1;
    }
    let end = quad_indices.len() as u32;
    quad_parts.extend(run_parts(materials, run.take(), end, entry, scene, local_centre, notes));
    if !quad_parts.is_empty() && !quad_indices.is_empty() {
        out.meshes.push(MeshDesc {
            layout: decorator_layout(),
            vertices: Arc::from(quad_bytes),
            indices: Arc::from(quad_indices),
            parts: quad_parts,
            streams: Vec::new(),
            bounds: Aabb::from_points(quad_points),
        });
        let transform = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, root[0], root[1], root[2]];
        out.instances.push(DecoratorInstanceDesc { mesh: out.meshes.len() - 1, transform, cluster, cell, rows: None });
    }
}

/// `set` as the GL preview draws it: with the Distance card's fade off no
/// permutation fades (`c53` held at 1, as `h2::prt` leaves it); on, each
/// its own `fade distance`.
pub(in crate::app::model_preview) fn faded(set: &Halo2Set, fade: bool) -> Halo2Set {
    let mut set = set.clone();
    if !fade {
        for permutation in set.classes.iter_mut().flat_map(|class| class.permutations.iter_mut()) {
            permutation.fade = None;
        }
    }
    set
}

/// A Halo 2 set opened on its own (`blam_sim::decorators::decorator_set_patch::halo_2_decorator_set_object`): its
/// preview records of the `shown` types (`Halo2Set::type_index`) as one run
/// of one set, cluster 0, leaf 0, the records' cells counted from the
/// origin; each record's colour and a model's c203 as the GL preview's bake
/// gives them at the Lighting card's `light` (no level lightmap), faded as
/// [`faded`] says.
#[allow(clippy::too_many_arguments, reason = "the call takes each of these as the engine does")]
pub(in crate::app::model_preview) fn set_preview_drawables(
    set: &Halo2Set,
    light: f32,
    fade: bool,
    shown: &[bool],
    reader: &TagReader,
    scene: &mut Vec<MaterialEntry>,
    rows: &H2DecoratorRows,
    notes: &mut Vec<String>,
) -> DecoratorDrawables {
    use crate::app::model_preview::decorators::{PREVIEW_MODEL_LIGHT, placement_color};
    let mut out = DecoratorDrawables::default();
    let mut materials = DecoratorMaterials { reader, caches: Default::default(), rows: Arc::clone(rows), passes: HashMap::new(), built: HashMap::new(), failures: HashMap::new() };
    let mut model_meshes = HashMap::new();
    let first_material = scene.len();
    let mut entry = SetEntry { set: faded(set, fade), terms: lighting_terms(0.0, 0.0) };
    let placements: Vec<SetPlacement> = set
        .records
        .iter()
        .filter(|record| set.classes.get(record.class).is_some_and(|class| record.permutation < class.permutations.len()))
        .filter(|record| shown.get(set.type_index(record.class, record.permutation)).copied().unwrap_or(false))
        .map(|record| {
            let class = &set.classes[record.class];
            let colour = placement_color(&class.permutations[record.permutation], record, light);
            SetPlacement { record: *record, colour, model: (class.kind == Some(ClassKind::Model)).then(|| (record.position(), PREVIEW_MODEL_LIGHT)) }
        })
        .collect();
    out.placements = placements.len();
    let at = SetAt { set_index: 0, cluster: 0, cell: 0, root: [0.0; 3], local_centre: [0.0; 3] };
    set_drawables(&at, &mut entry, placements, &mut materials, &mut model_meshes, scene, &mut out, notes);
    for (why, count) in &materials.failures {
        notes.push(format!("{count} decorator passes left out: {why}"));
    }
    out.materials = scene.len() - first_material;
    out
}

/// Every placement of `decorators` as meshes, materials (pushed into
/// `scene`) and instances (module doc). `rows` receives nothing here: the
/// caller fills it from the instances' `rows` once they are numbered.
pub(in crate::app::model_preview) fn decorator_drawables(decorators: &Halo2Decorators, reader: &TagReader, scene: &mut Vec<MaterialEntry>, rows: &H2DecoratorRows, notes: &mut Vec<String>) -> DecoratorDrawables {
    let mut out = DecoratorDrawables::default();
    let root = root_corner(decorators);
    let mut sets: HashMap<u8, Option<SetEntry>> = HashMap::new();
    let mut materials = DecoratorMaterials { reader, caches: Default::default(), rows: Arc::clone(rows), passes: HashMap::new(), built: HashMap::new(), failures: HashMap::new() };
    let mut model_meshes: HashMap<(u8, usize, usize), Option<usize>> = HashMap::new();
    let first_material = scene.len();
    for (cell, corner) in decorators.leaf_cells() {
        let Some(c) = decorators.cells.get(usize::from(cell)) else { continue };
        // A cell's placements by (set, cluster), in group order.
        let mut by_key: Vec<((u8, u16), Vec<Placed>)> = Vec::new();
        for gi in c.group_start..c.group_start + u32::from(c.group_count) {
            let Some(group) = decorators.groups.get(gi as usize) else { break };
            let Some(set_index) = group.set else { continue };
            let Some(block) = group.cache_block.and_then(|b| decorators.cache_blocks.get(usize::from(b))) else { continue };
            let Ok(cluster) = u16::try_from(group.cluster) else { continue };
            for k in group.start..group.start.saturating_add(group.count) {
                let Some(raw) = block.placements.get(usize::from(k)) else { break };
                out.placements += 1;
                let placed = Placed { group: gi as usize, record: placement_record(raw, corner, root), raw: *raw, corner };
                match by_key.iter_mut().find(|(key, _)| *key == (set_index, cluster)) {
                    Some((_, list)) => list.push(placed),
                    None => by_key.push(((set_index, cluster), vec![placed])),
                }
            }
        }
        for ((set_index, cluster), placed) in by_key {
            let entry = sets.entry(set_index).or_insert_with(|| {
                let path = decorators.palette.get(usize::from(set_index)).and_then(|r| r.as_ref()).map(|r| r.path.clone())?;
                let tag = reader.load(&path, "decorator_set", *b"DECR").map_err(|e| notes.push(format!("decorator set {path}: {e}"))).ok()?;
                let root_struct = tag.root();
                let terms = lighting_terms(root_struct.read_real("lighting min scale").unwrap_or(0.0), root_struct.read_real("lighting max scale").unwrap_or(0.0));
                match read_halo_2_set(&tag, Some(reader), notes) {
                    Ok(set) => Some(SetEntry { set, terms }),
                    Err(why) => {
                        notes.push(format!("decorator set {path}: {why}"));
                        None
                    }
                }
            });
            let Some(entry) = entry.as_mut() else { continue };
            // Each placement's colour, and a model's place and light row.
            let placements: Vec<SetPlacement> = placed
                .iter()
                .filter_map(|p| {
                    let class_entry = entry.set.classes.get(p.record.class)?;
                    let perm = class_entry.permutations.get(p.record.permutation)?;
                    let colour = placement_colour(perm.tints, perm.base_map_tint, perm.lightmap_tint, p.record.tint, p.raw.tint, p.raw.lightmap);
                    let model = (class_entry.kind == Some(ClassKind::Model)).then(|| {
                        let decoded = decode_placement(p.group as u32, &decorators.groups[p.group], &p.raw, p.corner);
                        (decoded.position, model_light_row(decoded.light_direction, decoded.light_scale, entry.terms))
                    });
                    Some(SetPlacement { record: p.record, colour, model })
                })
                .collect();
            let at = SetAt { set_index, cluster, cell, root, local_centre: std::array::from_fn(|k| corner[k] + CELL * 0.5 - root[k]) };
            set_drawables(&at, entry, placements, &mut materials, &mut model_meshes, scene, &mut out, notes);
        }
    }
    for (why, count) in &materials.failures {
        notes.push(format!("{count} decorator passes left out: {why}"));
    }
    out.materials = scene.len() - first_material;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With `BLAM_TEST_H2EK`: 03a's water (`water_beach_overlay`) writes
    /// `render_water`'s pixel c0–c3 into the constants its pixel shader
    /// names (`bumpenv1..3`, `fog_color`): the bump turns and the horizon
    /// colour reach the draw. The control: without the names they stay 0,
    /// the flat, crisp mirror fogged to black at the horizon.
    #[test]
    fn kit_water_named_constants_reach_the_block() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use crate::app::model_preview::next::games::halo2::water::{water_pass, water_pixel_constants};
        use blam_tags::math::RealPoint3d;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::Halo2) else {
            eprintln!("kit_water_named_constants_reach_the_block: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let Ok(bsp) = reader.load("scenarios\\solo\\03a_oldmombasa\\earthcity_2", "scenario_structure_bsp", *b"sbsp") else {
            eprintln!("kit_water_named_constants_reach_the_block: no earthcity_2");
            return;
        };
        let water = Halo2Water::read(&bsp.root()).expect("a water definition");
        let built = water_pass(&reader, &water.shader.as_ref().expect("a shader").path).unwrap_or_else(|why| panic!("{why}"));
        assert!(built.named.iter().any(|(name, register)| name == "bumpenv1" && *register == 0), "{:?}", built.named);
        assert_eq!(built.signed, vec![0], "the bump map is v8u8");
        let view = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 2.0 }, yaw: 0.6, pitch: -0.1, ..FlyingCamera::default() }.view([64, 64]);
        let read = |named: Vec<(String, u32)>| {
            let usage = TranslatedUse::Water { water: Box::new(water.clone()), z_far: 1000.0, cull: built.cull, named, flipbook: None };
            let material = H2TranslatedMaterial::new(&built.pass, EntryName("h2 water"), 1, usage, &built.replaced_textures()).unwrap_or_else(|why| panic!("{why}"));
            let bytes = material.block_for(&view, &[0.0; 12], 0.0, 0);
            let block = material.stages.interface.block.as_ref().expect("a block");
            let member = |name: &str, width: usize| -> Vec<f32> {
                let m = block.members.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("{name}"));
                let at = m.offset as usize - HEADER_BYTES;
                (0..width).map(|k| f32::from_le_bytes(bytes[at + 4 * k..at + 4 * k + 4].try_into().unwrap())).collect()
            };
            (member("bumpenv1", 4), member("fog_color", 3))
        };
        let expected = water_pixel_constants(&water, view.forward);
        let (bump, fog) = read(built.named.clone());
        assert!(bump.iter().zip(expected[0]).all(|(a, b)| (a - b).abs() < 1e-5), "{bump:?} {:?}", expected[0]);
        assert!(bump.iter().any(|v| v.abs() > 0.05));
        assert!(fog.iter().zip(water.horizon_color).all(|(a, b)| (a - b).abs() < 1e-5), "{fog:?}");
        let (bump, fog) = read(Vec::new());
        assert!(bump.iter().chain(&fog).all(|v| *v == 0.0), "the control: unnamed, nothing is written");
    }

    /// The layout's offsets follow the record and the stride is what it
    /// takes; every location is its semantic's and below 16.
    #[test]
    fn the_vertex_follows_the_layout() {
        let layout = decorator_layout();
        assert_eq!(layout.attributes.last().map(|a| a.offset + 12), Some(DECORATOR_STRIDE));
        assert!(layout.attributes.iter().all(|a| a.location < 16));
        let mut bytes = Vec::new();
        DecoratorVertex { position: [1.0, 2.0, 3.0], color: [0.5, 0.25, 0.0, 0.0], offset: [0.0, 4.0, 5.0], axis: [0.0, 0.0, 1.0], ..DecoratorVertex::default() }.write(&mut bytes);
        assert_eq!(bytes.len(), DECORATOR_STRIDE as usize);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(0), float(8)), (1.0, 3.0));
        assert_eq!((float(96), float(100)), (0.5, 0.25), "COLOR0 at 96");
        assert_eq!((float(116), float(120)), (4.0, 5.0), "TEXCOORD4 at 112");
        assert_eq!(float(132), 1.0, "TEXCOORD5 at 124");
    }

    /// A record decodes as the draw reads it: class, permutation, yaw,
    /// tint, scale, normal and place by their bits; the cell counted from
    /// the root (the control: a leaf one cell over is one more).
    #[test]
    fn records_decode_as_the_game_reads_them() {
        let internal = 5 | (9 << 3) | (7 << 9) | (6 << 13) | (15 << 16) | (8 << 20) | (8 << 24) | (15 << 28);
        let position = 1023 | (512 << 10) | (4095 << 20);
        let raw = RawPlacement { internal, position, ..RawPlacement::default() };
        let root = [-480.0, -480.0, -32.0];
        let record = placement_record(&raw, [-472.0, -480.0, -32.0], root);
        assert_eq!((record.class, record.permutation, record.yaw, record.tint, record.scale), (5, 9, 7, 6, 15));
        assert_eq!(record.normal, [8, 8, 15]);
        assert_eq!(record.place, [1023, 512, 4095]);
        assert_eq!(record.cell, [1, 0, 0]);
        let next = placement_record(&raw, [-464.0, -480.0, -32.0], root);
        assert_eq!(next.cell, [2, 0, 0]);
        // The record's position is the engine's decode less the root.
        let g = DecoratorGroup::default();
        let decoded = decode_placement(0, &g, &raw, [-472.0, -480.0, -32.0]);
        let local = record.position();
        assert!((0..3).all(|k| (local[k] + root[k] - decoded.position[k]).abs() < 1e-3), "{local:?} {:?}", decoded.position);
    }

    /// `decorator_placement_colors`: tint bits 0 take tint 1, 7 tint 2; a
    /// base map percentage of 0 ignores the own tint and 1 takes it; a
    /// lightmap percentage of 0 gives ½ and 1 the own lightmap (the
    /// controls: each pair differs).
    #[test]
    fn colours_follow_the_game() {
        let tints = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let white = 0x00FF_FFFF;
        let first = placement_colour(tints, 0.0, 0.0, 0, white, white);
        assert_eq!(first, [0.5, 0.0, 0.0]);
        let second = placement_colour(tints, 0.0, 0.0, 7, white, white);
        assert!((second[1] - 0.5).abs() < 1e-5 && second[0].abs() < 1e-5, "{second:?}");
        let own_tint = 0x0000_0000;
        assert_eq!(placement_colour(tints, 0.0, 0.0, 0, own_tint, white), first, "base 0: own tint ignored");
        assert_eq!(placement_colour(tints, 1.0, 0.0, 0, own_tint, white), [0.0; 3], "base 1: own tint taken");
        let lit = placement_colour(tints, 0.0, 1.0, 0, white, 0x0080_8080);
        assert!((lit[0] - 128.0 / 255.0).abs() < 1e-5, "lightmap 1: the own lightmap");
        assert_eq!(placement_colour(tints, 0.0, 2.0, 0, white, 0x0080_8080), lit, "held to 1");
        assert_eq!(vertex_colour([1.5, 0.5, 0.0]), [1.0, 127.0 / 255.0, 0.0, 0.0]);
    }

    /// The light's share past the set's least, held to 0..1, NaN 0; the
    /// postprocess' defaults for 0 (the control: authored values differ).
    #[test]
    fn model_light_follows_the_postprocess() {
        let terms = lighting_terms(0.0, 0.0);
        assert!((terms.0 - 0.4).abs() < 1e-6 && (terms.1 - 1.0 / 1.6).abs() < 1e-6);
        assert_ne!(lighting_terms(0.5, 1.5), terms);
        assert!((model_light_row([0.0, 0.0, -1.0], 0.96, terms)[3] - 0.35).abs() < 1e-5);
        assert_eq!(model_light_row([0.0; 3], 0.1, terms)[3], 0.0);
        assert_eq!(model_light_row([0.0; 3], 9.0, terms)[3], 1.0);
        assert_eq!(model_light_row([0.0; 3], f32::NAN, terms)[3], 0.0);
        assert_eq!(fade_row(Some(FADE_RATES[0])), [0.375, 3.0, 0.0, 1.0]);
    }

    /// A model's rows: a yaw of a quarter turn sends forward to +y, scaled;
    /// aligned to a level ground the up axis is the normal.
    #[test]
    fn model_rows_turn_by_the_yaw() {
        let record = placement_record(&RawPlacement { internal: (8 << 20) | (8 << 24) | (15 << 28), ..RawPlacement::default() }, [0.0; 3], [0.0; 3]);
        let t = model_transform(&Record { yaw: 0, ..record }, false, 2.0, [1.0, 2.0, 3.0]);
        assert_eq!(&t[..3], &[2.0, 0.0, 0.0]);
        assert_eq!(&t[9..], &[1.0, 2.0, 3.0]);
        let quarter = Record { yaw: 15, ..record };
        let full = model_transform(&quarter, false, 1.0, [0.0; 3]);
        assert!((full[0] - 1.0).abs() < 1e-5, "15 of 15 is a whole turn");
        let aligned = model_transform(&record, true, 1.0, [0.0; 3]);
        assert!(aligned[8] > 0.99, "up along the normal: {aligned:?}");
    }

    /// The bank: a quad's local point projects as its world point does
    /// (the control: the unshifted bank does not); c4/c5 the view's right
    /// and up with their w; a model's rows at c203–c207.
    #[test]
    fn the_bank_shifts_the_view_by_the_corner() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let view = FlyingCamera { yaw: 0.4, pitch: -0.1, ..FlyingCamera::default() }.view([64, 64]);
        let rows = [[0.0; 4]; blam_sim::render::render_globals_dx9::DX9_TEXTURE_ROWS];
        let corner = [100.0, -50.0, 8.0];
        let transform = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, corner[0], corner[1], corner[2]];
        let bank = decorator_bank(&view, &transform, false, &rows, None, fade_row(None));
        let local = [3.0, 4.0, 1.0, 1.0];
        let by_bank: [f32; 4] = std::array::from_fn(|r| (0..4).map(|k| bank[r][k] * local[k]).sum());
        let by_view = view.clip([103.0, -46.0, 9.0]);
        assert!(by_bank.iter().zip(by_view).all(|(a, b)| (a - b).abs() < 1e-3), "{by_bank:?} {by_view:?}");
        let plain = decorator_bank(&view, &transform, true, &rows, None, fade_row(None));
        assert_ne!(plain[0][3], bank[0][3]);
        let (right, up, _) = view_axes(&view);
        assert_eq!((bank[4][3], bank[5][3], bank[7][3]), (1.0, 0.5, 768.0));
        assert_eq!([bank[4][0], bank[4][1], bank[4][2]], right);
        assert_eq!([bank[5][0], bank[5][1], bank[5][2]], up);
        assert_eq!(bank[7][0], view.position[0] - corner[0]);
        let own = [[0.0, 0.0, -1.0, 0.35], [0.5, 0.5, 0.5, 1.0]];
        let model = decorator_bank(&view, &transform, true, &rows, Some(&own), fade_row(Some(0.125)));
        assert_eq!((model[203], model[207], model[53]), (own[0], own[1], [0.125, 3.0, 0.0, 1.0]));
        assert_eq!(model[204][3], corner[0]);
        assert_eq!(bank[203], [0.0; 4], "a quad has no model rows");
    }

    /// With `BLAM_TEST_H2EK`: Old Mombasa's decorators build meshes,
    /// instances and materials, every placement either drawn or accounted
    /// for; the decorator classes link (the control: no placements, nothing).
    #[test]
    fn kit_decorators_build() {
        use crate::core::game::GameId;
        let Some(root) = crate::app::model_preview::harness::kit::kit_root(GameId::Halo2) else {
            eprintln!("kit_decorators_build: kit skipped (no Halo 2 kit)");
            return;
        };
        let source = crate::app::model_preview::harness::kit::kit_source_at(root, GameId::Halo2);
        let reader = TagReader::new(&source);
        let Ok(tag) = reader.load("scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa", "scenario", *b"scnr") else {
            eprintln!("kit_decorators_build: no 03a scenario");
            return;
        };
        let Some(decorators) = Halo2Decorators::read(&tag.root(), "decorators", "decorator palette", "03a") else {
            eprintln!("kit_decorators_build: 03a has no decorators block");
            return;
        };
        let rows: H2DecoratorRows = Arc::new(OnceLock::new());
        let (mut scene, mut notes) = (Vec::new(), Vec::new());
        let built = decorator_drawables(&decorators, &reader, &mut scene, &rows, &mut notes);
        eprintln!("NOTE 03a decorators: {} placements, {} drawn, {} meshes, {} instances, {} materials; notes {:?}", built.placements, built.drawn, built.meshes.len(), built.instances.len(), built.materials, notes.iter().take(8).collect::<Vec<_>>());
        assert!(built.placements > 0 && built.drawn > 0 && !built.meshes.is_empty() && built.materials > 0, "{notes:?}");
        assert!(built.instances.iter().all(|i| i.mesh < built.meshes.len()));
        assert!(built.meshes.iter().all(|m| m.parts.iter().all(|p| (p.material.0 as usize) < scene.len() && p.index_start + p.index_count <= m.indices.len() as u32)));
        let empty = Halo2Decorators::default();
        let none = decorator_drawables(&empty, &reader, &mut Vec::new(), &rows, &mut Vec::new());
        assert_eq!((none.placements, none.meshes.len()), (0, 0));
    }
}
