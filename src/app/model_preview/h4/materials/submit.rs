//! What Halo 4 sets per draw on top of a material's bake: its dynamic
//! functions re-run on the object's function values (blam-tags
//! `material::update_constants`), and a hologram's light rig.

use blam_tags::material::{
    BakedMaterial, FunctionContext, MaterialAlphaBlendMode, PIXEL_REGISTERS, TEXTURE_TRANSFORM_REGISTERS, VERTEX_REGISTERS,
    postprocess_flags, update_constants,
};

use std::sync::Arc;

use crate::app::model_preview::gen3::shaders::{Gen3Material};
use blam_sim::render_methods::render_method_types::{Gen3MaterialExtension, Gen3Texture, Gen3Value, Gen3Values};

/// `e_material_extern`s 35 to 41: a hologram's key, fill and rim light
/// directions (odd) and the scalars beside them (even).
const HOLOGRAM_EXTERNS: std::ops::RangeInclusive<u8> = 35..=41;

/// `_render_method_extern_texture_dynamic_environment_map_0`: the extern
/// the bake pushes at a bitmap parameter's register when the material sets
/// its bitmap flag 0x40 (`bitmap_flags::DYNAMIC_CUBEMAP`).
const DYNAMIC_CUBEMAP_EXTERN: u8 = 26;

/// A transform the bake left no constant for: no scale, no offset.
const IDENTITY_TRANSFORM: [f32; 4] = [1.0, 1.0, 0.0, 0.0];

/// Which of a material's draws this is: it decides the phases its functions
/// run for, a hologram's clip, and the blend state the game sets, which
/// `ps_material_blend_constant` follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum H4Draw {
    Albedo,
    /// The material's own pass, under its own blend mode.
    #[default]
    Lit,
    /// `opaque_alpha_blend`'s transparent half: `single_pass_single_probe`
    /// under `alpha_blend` (`material_submit_volatile_per_shader`, X360
    /// 0x83B08008).
    Fringe,
    /// `handle_object_part`'s pass 0, blending off.
    HologramOpaque,
    /// Its pass 2, `alpha_blend_max`.
    HologramBlend,
    /// Its pass 3, "hologram postbloom": a layer-3 hologram under its own
    /// baked blend mode, unclipped (`handle_object_part`, X360 0x83B2EB80).
    HologramPostBloom,
}

/// `SetAlphaBlendShaderConstants` (X360 0x82BC890C) with no atmosphere:
/// `(0, 1, z, w)`. z is 1 under `multiply`, `double_multiply` and
/// `multiply_add`; w is −1 under `alpha_blend` and
/// `alpha_blend_additive_transparent`. Alpha-clipped shaders
/// (`srf_char_hair`) clip below near-white under w = 1 and above it under
/// w = −1, so one material's opaque and blended halves meet.
pub(crate) fn blend_constant(state_mode: MaterialAlphaBlendMode) -> [f32; 4] {
    blend_constant_in_view(state_mode, false)
}

/// `c_rasterizer_states::set_alpha_blend_mode` (MCC halo4_tag_test
/// `0x1408576D0`): from `(0, 1, 0, 1)` (`0x141966530`), with the player
/// view's fog on (`submit_default_atmosphere`'s parameters `+384`,
/// `atmosphere`) x is 1 under `additive`, `multiply`, `alpha_blend`,
/// `double_multiply`, `pre_multiplied_alpha`, `maximum`, `multiply_add`,
/// `add_src_times_dstalpha`, `add_src_times_srcalpha`, `inv_alpha_blend`,
/// `alpha_blend_constant`, `minimum` and `alpha_blend_additive_transparent`,
/// and y 0 under `additive`, `add_src_times_srcalpha` and
/// `alpha_blend_additive_transparent` (an additive draw adds no inscatter:
/// the single-pass and particle VS scale theirs by y). z and w as
/// [`blend_constant`]. Written to the VS's and the PS's constant (ids
/// `0x1A0000`, `0x210008`).
pub(crate) fn blend_constant_in_view(state_mode: MaterialAlphaBlendMode, atmosphere: bool) -> [f32; 4] {
    use MaterialAlphaBlendMode as Mode;
    let (x, y) = if atmosphere {
        match state_mode {
            Mode::Additive | Mode::AddSrcTimesSrcAlpha | Mode::AlphaBlendAdditiveTransparent => (1.0, 0.0),
            Mode::Multiply
            | Mode::AlphaBlend
            | Mode::DoubleMultiply
            | Mode::PreMultipliedAlpha
            | Mode::Maximum
            | Mode::MultiplyAdd
            | Mode::AddSrcTimesDstAlpha
            | Mode::InvAlphaBlend
            | Mode::AlphaBlendConstant
            | Mode::Minimum => (1.0, 1.0),
            _ => (0.0, 1.0),
        }
    } else {
        (0.0, 1.0)
    };
    let z = if matches!(state_mode, Mode::Multiply | Mode::DoubleMultiply | Mode::MultiplyAdd) {
        1.0
    } else {
        0.0
    };
    let w = if matches!(state_mode, Mode::AlphaBlend | Mode::AlphaBlendAdditiveTransparent) {
        -1.0
    } else {
        1.0
    };
    [x, y, z, w]
}

/// `ps_material_object_parameters` for an object's change colours
/// (`MaterialSubmitData`, X360 0x82A886D0, MCC 0x1408CA2F0): the first
/// `count` colours as packed to 8 bits (`real_rgb_color_to_pixel32` truncates,
/// `sub_14041AE10` divides by 255) with w = 1, then white with w = 0 (MCC
/// leaves that w unwritten; the X360 build writes 0). Hologram bipeds take a
/// node matrix here instead (`setup_object_shader_parameters`, X360
/// 0x839D6580), which none of their shaders read; that is not built.
pub(crate) fn object_parameters(colors: [[f32; 3]; 4], count: u8) -> Vec<[f32; 4]> {
    let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0) as u8 as f32 / 255.0;
    (0..4)
        .map(
            |index| match colors.get(index).filter(|_| index < usize::from(count)) {
                Some(color) => [byte(color[0]), byte(color[1]), byte(color[2]), 1.0],
                None => [1.0, 1.0, 1.0, 0.0],
            },
        )
        .collect()
}

/// A Halo 4 material's per-draw state.
#[derive(Debug)]
pub(crate) struct H4Submit {
    baked: BakedMaterial,
    /// `GetEntrypointRenderPhaseMask` of the albedo pass's entry and the lit
    /// pass's.
    albedo_phases: u8,
    lit_phases: u8,
    /// `alpha_blend_mode` as baked, the state its own pass draws under.
    alpha_blend_mode: MaterialAlphaBlendMode,
    /// For a hologram, which kind: the alpha its pass 0 clips below.
    hologram: Option<HologramKind>,
    /// For a hologram, the screen materials its picture goes through.
    post: Option<Arc<H4HologramPost>>,
    /// Samplers whose image a frame-index function picks, by uniform: the
    /// function's queue index and the bitmap's image count.
    frames: Vec<(String, usize, usize)>,
}

/// Which hologram a material draws as (`shader_flags`' `IS_HOLOGRAM` and
/// `IS_BLENDED_HOLOGRAM`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HologramKind {
    /// Drawn through `RenderHolograms`, its pass 0 unclipped.
    Plain,
    /// Drawn again in the blend pass, and clipped below full alpha in pass 0.
    Blended,
}

impl HologramKind {
    /// The alpha `handle_object_part` has pass 0 clip below.
    pub(crate) fn clip(self) -> f32 {
        match self {
            Self::Plain => 0.0,
            Self::Blended => 1.0,
        }
    }
}

/// One of `rasterizer_globals`' explicit shaders that is a `material`: its
/// screen pass, its per-draw state, and its bitmaps.
#[derive(Debug)]
pub(crate) struct H4ScreenMaterial {
    pub(crate) submit: H4Submit,
    pub(crate) values: Gen3Values,
    pub(crate) textures: Vec<Gen3Texture>,
}

/// What a hologram's picture goes through (`RenderHolograms`, X360
/// 0x829B63C8; `docs/h4-preview-research/holograms.md`): explicit shader 22,
/// `globals\materials\final_combine_hologram`, onto its own surface, then 24,
/// `globals\materials\hologram_composite`, into the scene's light.
#[derive(Debug)]
pub(crate) struct H4HologramPost {
    pub(crate) combine: H4ScreenMaterial,
    pub(crate) composite: H4ScreenMaterial,
}

/// The drawn object, as a material's functions read it.
pub(crate) struct DrawnObject<'a> {
    pub(crate) values: Option<&'a blam_sim::objects::object_functions::FunctionValues>,
    pub(crate) time: f32,
    pub(crate) owner: u8,
}

impl FunctionContext for DrawnObject<'_> {
    /// What the panel and the object's functions give the name; a name they
    /// do not know reads as an idle object's.
    fn object_function(&self, name: &str) -> f32 {
        let known = self.values.and_then(|values| values.get(name)).copied();
        known.unwrap_or_else(|| blam_sim::objects::object_functions::object_input(name))
    }

    fn time(&self) -> f32 {
        self.time
    }

    fn object_index(&self) -> u32 {
        u32::from(self.owner)
    }
}

impl H4Submit {
    /// `albedo_entry` and `lit_entry` are the entry points the passes were
    /// taken from; `hologram` the kind of hologram it is, if one.
    pub(crate) fn new(
        baked: BakedMaterial,
        albedo_entry: usize,
        lit_entry: usize,
        hologram: Option<HologramKind>,
    ) -> Self {
        Self {
            alpha_blend_mode: baked.alpha_blend_mode,
            baked,
            albedo_phases: blam_tags::material::entry_point_phase_mask(albedo_entry),
            lit_phases: blam_tags::material::entry_point_phase_mask(lit_entry),
            hologram,
            post: None,
            frames: Vec::new(),
        }
    }

    /// The material's bitmaps as the postprocess binds them (parameter,
    /// bitmap path, sampler state).
    pub(crate) fn textures(&self) -> &[blam_tags::material::BakedTexture] {
        &self.baked.textures
    }

    /// Whether the pixel sampler `uniform` binds the level's dynamic cubemap
    /// in place of its own bitmap: its parameter carries bitmap flag 0x40, so
    /// the bake pushed extern 26 at its register. MCC H2A sapien.exe
    /// `sub_140C274C0` (the extern switch, cases 25/26) binds it through
    /// `sub_140C259C0` (360 debug name `MaterialSubmitDynamicCubemap`).
    /// ca_relic's scorpion and warthog `srf_pbr` materials name the near-white
    /// `sk_test_cubemap` with this flag set: the game never shows it.
    pub(crate) fn takes_dynamic_cubemap(&self, uniform: &str) -> bool {
        self.baked.externs.iter().filter(|e| e[0] == DYNAMIC_CUBEMAP_EXTERN).any(|&[_, register, _, _]| {
            self.baked.textures.iter().any(|texture| {
                !texture.vertex && texture.sampler == register & 0x1F && format!("{}Texture", texture.parameter).eq_ignore_ascii_case(uniform)
            })
        })
    }

    /// The sampler `uniform` shows the image a queued function picks, of
    /// `image_count`.
    pub(crate) fn add_frames(&mut self, uniform: String, function: usize, image_count: usize) {
        self.frames.push((uniform, function, image_count));
    }

    /// Which image `uniform` shows this draw (`MaterialSubmitGetBitmapIndex`),
    /// held to the bitmap's images; none for a sampler no function animates.
    pub(crate) fn frame(&self, uniform: &str, object: &DrawnObject<'_>) -> Option<usize> {
        let (_, function, count) = self.frames.iter().find(|(known, ..)| known == uniform)?;
        let function = &self.baked.functions.get(*function)?.function;
        let index = blam_tags::material::bitmap_index(function, object, *count);
        Some(
            usize::try_from(index)
                .unwrap_or(0)
                .min(count.saturating_sub(1)),
        )
    }

    /// A hologram's, with the screen materials its picture goes through.
    pub(crate) fn with_post(mut self, post: Option<Arc<H4HologramPost>>) -> Self {
        self.post = post;
        self
    }

    /// Whether this draws through `RenderHolograms` rather than with the scene.
    pub(crate) fn is_hologram(&self) -> bool {
        self.hologram.is_some()
    }

    /// A blended hologram (`is_blended_hologram`): drawn again in the blend
    /// pass, and clipped below full alpha in the first.
    pub(crate) fn is_blended_hologram(&self) -> bool {
        self.hologram == Some(HologramKind::Blended)
    }

    /// The blend a hologram's own baked `alpha_blend_mode` draws under in
    /// passes 1 to 3, or none for an opaque one, which `handle_object_part`
    /// leaves out of them; the scene's blend is forced opaque for every
    /// hologram, as passes 0 and 2 set their own states.
    pub(crate) fn hologram_blend(&self) -> Option<blam_sim::render::render_blend::Gen3Blend> {
        (self.alpha_blend_mode != MaterialAlphaBlendMode::Opaque)
            .then(|| super::options::h4_blend(self.alpha_blend_mode))
    }

    pub(crate) fn post(&self) -> Option<&Arc<H4HologramPost>> {
        self.post.as_ref()
    }

    /// Whether a function runs on the clock: one whose input has no name
    /// (or is `unique_id`, which also runs on it when periodic), or a ranged
    /// one whose range has none, over a curve that is not constant.
    pub(crate) fn moves(&self) -> bool {
        let clocked = |name: &str| name.is_empty() || name == "unique_id";
        self.baked
            .functions
            .iter()
            .map(|function| &function.function)
            .any(|function| {
                let Some(curve) = function.function.as_ref() else {
                    return false;
                };
                curve.as_constant().is_none()
                    && (clocked(&function.input_name)
                        || (curve.is_ranged() && clocked(&function.range_name)))
            })
    }

    /// Every name the functions read, for the object to answer.
    pub(crate) fn inputs(&self) -> impl Iterator<Item = &str> {
        let functions = self
            .baked
            .functions
            .iter()
            .map(|function| &function.function);
        let names = functions.flat_map(|function| {
            [
                &function.input_name,
                &function.range_name,
                &function.output_modifier_input,
            ]
        });
        names
            .map(String::as_str)
            .filter(|name| !name.is_empty() && *name != "unique_id")
    }

    /// The bake's constants under the names the translated source reads.
    pub(crate) fn baked_values(&self) -> Gen3Values {
        let baked = &self.baked;
        let mut values = Gen3Values::new();
        insert_registers(
            &mut values,
            "user_parameter",
            PIXEL_REGISTERS.0,
            &baked.real_vectors,
        );
        insert_registers(
            &mut values,
            "user_vertex_parameter",
            VERTEX_REGISTERS.0,
            &baked.real_vertex_vectors,
        );
        values.insert(
            "ps_material_shader_transforms".to_owned(),
            Gen3Value::FloatArray(transforms(baked)),
        );
        for bit in 0..32 {
            if baked.bools.used & (1 << bit) != 0 {
                values.insert(
                    format!("user_parameter_bool_{bit}"),
                    Gen3Value::Integer(i32::from(baked.bools.values & (1 << bit) != 0)),
                );
            }
        }
        for bit in 0..8 {
            if baked.vertex_bools.used & (1 << bit) != 0 {
                let on = i32::from(baked.vertex_bools.values & (1 << bit) != 0);
                values.insert(
                    format!("user_parameter_vertex_bool_{}", 40 + bit),
                    Gen3Value::Integer(on),
                );
            }
        }
        values
    }

    /// The phases `draw`'s functions run for and the blend state the game
    /// sets for it.
    fn phases_and_state(&self, draw: H4Draw) -> (u8, MaterialAlphaBlendMode) {
        match draw {
            H4Draw::Albedo => (self.albedo_phases, self.alpha_blend_mode),
            H4Draw::Lit => (self.lit_phases, self.alpha_blend_mode),
            H4Draw::Fringe => (
                // `single_pass_single_probe`, the fringe's entry.
                blam_tags::material::entry_point_phase_mask(super::options::ENTRY_SINGLE_PASS_SINGLE_PROBE),
                MaterialAlphaBlendMode::AlphaBlend,
            ),
            H4Draw::HologramOpaque => (self.lit_phases, MaterialAlphaBlendMode::Opaque),
            H4Draw::HologramBlend => (self.lit_phases, MaterialAlphaBlendMode::AlphaBlendMax),
            H4Draw::HologramPostBloom => (self.lit_phases, self.alpha_blend_mode),
        }
    }

    /// The blend state the game sets for `draw` (`set_alpha_blend_mode`'s
    /// argument, [`blend_constant_in_view`]).
    pub(crate) fn blend_state(&self, draw: H4Draw) -> MaterialAlphaBlendMode {
        self.phases_and_state(draw).1
    }

    /// What this draw sets over the bake: `SetMaterialVertexConstants`,
    /// `SetMaterialPixelConstants` and `SetMaterialTextureTransformConstants`
    /// (MCC 0x1408CA980), each only when the bake queued functions of its
    /// kind, and a hologram's rig. `node` is the hologram's node matrix (see
    /// [`hologram_rows`]).
    pub(crate) fn draw_values(
        &self,
        draw: H4Draw,
        object: &DrawnObject<'_>,
        node: [[f32; 4]; 3],
    ) -> Gen3Values {
        let baked = &self.baked;
        let (phases, state) = self.phases_and_state(draw);
        let mut values = Gen3Values::new();
        // `set_alpha_blend_mode` writes the VS's constant and the PS's.
        for name in ["ps_material_blend_constant", "vs_material_blend_constant"] {
            values.insert(name.to_owned(), Gen3Value::Floats(blend_constant(state)));
        }
        let queued = |flag: u16| baked.flags & flag != 0;
        if queued(postprocess_flags::VERTEX_CONSTANT_FUNCTIONS) {
            let mut vertex = registers(&baked.real_vertex_vectors, VERTEX_REGISTERS.1);
            update_constants(baked, phases, VERTEX_REGISTERS, &mut vertex, object);
            insert_registers(
                &mut values,
                "user_vertex_parameter",
                VERTEX_REGISTERS.0,
                &vertex,
            );
        }
        if queued(postprocess_flags::PIXEL_CONSTANT_FUNCTIONS) {
            let mut pixel = registers(&baked.real_vectors, PIXEL_REGISTERS.1);
            update_constants(baked, phases, PIXEL_REGISTERS, &mut pixel, object);
            insert_registers(&mut values, "user_parameter", PIXEL_REGISTERS.0, &pixel);
        }
        if queued(postprocess_flags::TEXTURE_TRANSFORM_FUNCTIONS) {
            let mut xforms = transforms(baked);
            update_constants(
                baked,
                phases,
                TEXTURE_TRANSFORM_REGISTERS,
                &mut xforms,
                object,
            );
            values.insert(
                "ps_material_shader_transforms".to_owned(),
                Gen3Value::FloatArray(xforms),
            );
        }
        if let Some(clip) = self.hologram.map(HologramKind::clip) {
            // `handle_object_part` sets the threshold in pass 0 alone.
            let clip = if matches!(draw, H4Draw::HologramBlend | H4Draw::HologramPostBloom) {
                0.0
            } else {
                clip
            };
            // `handle_object_part` runs every phase's functions for its rig.
            let mut pixel = registers(&baked.real_vectors, PIXEL_REGISTERS.1);
            if queued(postprocess_flags::PIXEL_CONSTANT_FUNCTIONS) {
                update_constants(baked, 0, PIXEL_REGISTERS, &mut pixel, object);
            }
            let rows = hologram_rows(&baked.externs, &pixel, node, clip);
            values.insert(
                "ps_material_generic_parameters".to_owned(),
                Gen3Value::FloatArray(rows.to_vec()),
            );
        }
        values
    }
}

/// The bake's registers, padded with zeros to the range's `count`.
fn registers(baked: &[[f32; 4]], count: u8) -> Vec<[f32; 4]> {
    let mut registers = baked.to_vec();
    registers.resize(usize::from(count).max(baked.len()), [0.0; 4]);
    registers
}

/// The texture transforms by sampler, those the bake left none for as
/// identity.
fn transforms(baked: &BakedMaterial) -> Vec<[f32; 4]> {
    let mut transforms = baked.texture_constants.clone();
    transforms.resize(
        usize::from(TEXTURE_TRANSFORM_REGISTERS.1),
        IDENTITY_TRANSFORM,
    );
    transforms
}

fn insert_registers(values: &mut Gen3Values, prefix: &str, start: u8, registers: &[[f32; 4]]) {
    for (index, vector) in registers.iter().enumerate() {
        values.insert(
            format!("{prefix}_{}", usize::from(start) + index),
            Gen3Value::Floats(*vector),
        );
    }
}

/// `ps_material_generic_parameters` for a hologram's pass 0
/// (`s_render_hologram_parts::handle_object_part`, X360 0x83B2EB80): rows 0
/// to 2 the key, fill and rim lights. An odd extern names a direction, the
/// three lanes from its register's lane, turned by `node` (rows of the
/// skinning matrix of the object's node 1, `min(1, count - 1)`) and
/// normalized; an even one a scalar for the row's w. Row 3's x is the alpha
/// the pass clips below (constant 203, set apart from the rig).
pub(crate) fn hologram_rows(
    externs: &[[u8; 4]],
    pixel: &[[f32; 4]],
    node: [[f32; 4]; 3],
    clip: f32,
) -> [[f32; 4]; 4] {
    let mut rows = [[0.0; 4]; 4];
    let lanes = pixel.as_flattened();
    for &[index, register, offset, _] in externs {
        if !HOLOGRAM_EXTERNS.contains(&index) {
            continue;
        }
        let row = usize::from((index - HOLOGRAM_EXTERNS.start()) / 2);
        // Row 3 is past the three the game uploads.
        let Some(row) = rows.get_mut(row).filter(|_| row < 3) else {
            continue;
        };
        let Some(start) = usize::from(register).checked_sub(usize::from(PIXEL_REGISTERS.0)) else {
            continue;
        };
        let start = start * 4 + usize::from(offset);
        if (index - HOLOGRAM_EXTERNS.start()).is_multiple_of(2) {
            let Some(&[x, y, z]) = lanes.get(start..start + 3) else {
                continue;
            };
            let turned: [f32; 3] = std::array::from_fn(|axis| {
                node[axis][0] * x + node[axis][1] * y + node[axis][2] * z
            });
            let length = turned.iter().map(|lane| lane * lane).sum::<f32>().sqrt();
            if length > 0.0 {
                row[..3].copy_from_slice(&turned.map(|lane| lane / length));
            }
        } else if let Some(&scalar) = lanes.get(start) {
            row[3] = scalar;
        }
    }
    rows[3][0] = clip;
    rows
}

impl Gen3MaterialExtension for H4Submit {
    fn moves(&self) -> bool {
        H4Submit::moves(self)
    }

    fn inputs(&self) -> Vec<&str> {
        H4Submit::inputs(self).collect()
    }

    /// A hologram's screen materials read its object's functions too.
    fn after_inputs(&self) -> Vec<&str> {
        self.post()
            .into_iter()
            .flat_map(|post| {
                post.combine
                    .submit
                    .inputs()
                    .chain(post.composite.submit.inputs())
            })
            .collect()
    }
}

impl Gen3Material {
    /// Halo 4's per-draw functions and hologram rig.
    pub(crate) fn h4(&self) -> Option<&H4Submit> {
        self.extension()?.as_any().downcast_ref()
    }

    /// Halo 4's, while the material is still its reader's alone.
    pub(crate) fn h4_mut(&mut self) -> Option<&mut H4Submit> {
        self.extension_mut()?.as_any_mut().downcast_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_root;
    use crate::core::game::GameId;

    /// The kit's material at `path` (under the tags folder `root`), baked
    /// with its shader as the game bakes it, every bitmap read as 2D.
    fn bake_kit_material(
        root: &std::path::Path,
        path: &str,
    ) -> blam_tags::material::BakedMaterial {
        let read = |path: &str| blam_tags::TagFile::read(root.join(path)).unwrap();
        let material = blam_tags::material::Material::from_tag(&read(path));
        let shader = blam_tags::material::MaterialShader::from_tag(&read(&format!(
            "{}.material_shader",
            material.shader.replace('\\', "/")
        )));
        blam_tags::material::bake(&material, &shader, &|_: &str| Some(false))
    }

    const IDENTITY: [[f32; 4]; 3] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];

    /// Pass 3 draws a hologram under its own baked blend, unclipped, and
    /// leaves an opaque one out.
    #[test]
    fn a_post_bloom_hologram_draws_by_its_own_blend() {
        use blam_sim::render::render_blend::Gen3Blend;
        let mut baked = BakedMaterial::default();
        let opaque = H4Submit::new(baked.clone(), 1, 23, Some(HologramKind::Blended));
        assert_eq!(opaque.hologram_blend(), None, "an opaque hologram skips passes 2 and 3");
        baked.alpha_blend_mode = MaterialAlphaBlendMode::AlphaBlend;
        let blended = H4Submit::new(baked, 1, 23, Some(HologramKind::Blended));
        assert_eq!(blended.hologram_blend(), Some(Gen3Blend::AlphaBlend));
        let object = DrawnObject {
            values: None,
            time: 0.0,
            owner: 0,
        };
        let drawn = blended.draw_values(H4Draw::HologramPostBloom, &object, IDENTITY);
        assert!(matches!(
            drawn.get("ps_material_blend_constant"),
            Some(Gen3Value::Floats(constant)) if *constant == blend_constant(MaterialAlphaBlendMode::AlphaBlend)
        ));
        let pass_zero = blended.draw_values(H4Draw::HologramOpaque, &object, IDENTITY);
        assert_ne!(
            format!("{:?}", drawn.get("ps_material_generic_parameters")),
            format!("{:?}", pass_zero.get("ps_material_generic_parameters")),
            "pass 0 clips a blended hologram, pass 3 does not"
        );
    }

    /// The light vectors run across register boundaries, the even externs
    /// fill w, and the blended hologram (Cortana's hair) clips below full
    /// alpha.
    #[test]
    fn a_holograms_lights_come_from_its_lgt_vectors() {
        let pixel = [
            [0.0, 0.0, 3.0, 4.0],
            [0.0, 0.5, 0.0, 0.0],
            [0.0, 0.0, 0.0, 2.0],
        ];
        // Key at c160.z (spills into c161.x), its scalar at c161.y; rim at
        // c162.w: out of lanes.
        let externs = [[35, 160, 2, 0xFF], [36, 161, 1, 0xFF], [39, 162, 3, 0xFF]];
        let rows = hologram_rows(&externs, &pixel, IDENTITY, 0.0);
        assert_eq!(rows[0], [0.6, 0.8, 0.0, 0.5]);
        assert_eq!(
            rows[2], [0.0; 4],
            "a vector past the last lane is left alone"
        );
        assert_eq!(rows[3][0], 0.0);
        assert_eq!(hologram_rows(&externs, &pixel, IDENTITY, 1.0)[3][0], 1.0);
    }

    /// The node turns the rig: a quarter turn about up takes forward to left.
    #[test]
    fn the_node_matrix_turns_the_rig() {
        let pixel = [[1.0, 0.0, 0.0, 0.0]];
        let quarter = [
            [0.0, -1.0, 0.0, 5.0],
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 0.0, 1.0, 5.0],
        ];
        let rows = hologram_rows(&[[35, 160, 0, 0xFF]], &pixel, quarter, 0.0);
        assert_eq!(
            rows[0],
            [0.0, 1.0, 0.0, 0.0],
            "a direction ignores the node's position"
        );
    }

    /// With `BLAM_TEST_H4EK`: Cortana's body runs its lights' functions on
    /// her biped's functions, so the key, fill and rim point three ways
    /// where the bake, at input 0, left them all one way.
    #[test]
    fn halo_4_cortanas_lights_follow_her_functions() {
        let Some(root) = kit_root(GameId::Halo4) else {
            return;
        };
        let root = std::path::Path::new(&root);
        let read = |path: &str| blam_tags::TagFile::read(root.join(path)).unwrap();
        let biped = read("objects/characters/storm_cortana/storm_cortana.biped");
        let functions =
            blam_sim::objects::object_functions::read_object_functions(&biped, None).unwrap();
        let baked = bake_kit_material(
            root,
            "objects/characters/storm_cortana/materials/storm_cortana_default/storm_cortana_default_body.material",
        );
        let submit = H4Submit::new(baked, 1, 23, Some(HologramKind::Plain));
        let extra: Vec<String> = submit.inputs().map(str::to_owned).collect();
        let values = functions.values(&Default::default(), 0, &extra, 0.0, 0);
        for name in &extra {
            eprintln!("NOTE input {name} = {:?}", values.get(name));
        }
        let object = DrawnObject {
            values: Some(&values),
            time: 0.0,
            owner: 0,
        };
        let drawn = submit.draw_values(H4Draw::Lit, &object, IDENTITY);
        for function in &submit.baked.functions {
            let register = function.register_index;
            let name = if function.vertex {
                format!("user_vertex_parameter_{register}")
            } else {
                format!("user_parameter_{register}")
            };
            eprintln!(
                "NOTE fn {} {:?} in {:?} range {:?} -> {name}.{} = {:?}",
                function.parameter,
                function.function.kind,
                function.function.input_name,
                function.function.range_name,
                function.register_offset,
                drawn.get(&name)
            );
        }
        let Some(Gen3Value::FloatArray(rows)) = drawn.get("ps_material_generic_parameters") else {
            panic!("no rig")
        };
        eprintln!("NOTE rig {rows:?}");
        let same = |a: [f32; 4], b: [f32; 4]| (0..3).all(|axis| (a[axis] - b[axis]).abs() < 1e-3);
        assert!(
            !same(rows[0], rows[1]) && !same(rows[0], rows[2]),
            "{rows:?}"
        );
    }

    /// With `BLAM_TEST_H4EK`: the hologram composite's maps scroll on the
    /// clock, so the preview keeps drawing; the Chief's helmet has nothing
    /// that does.
    #[test]
    fn halo_4_functions_with_no_input_keep_the_preview_drawing() {
        let Some(root) = kit_root(GameId::Halo4) else {
            return;
        };
        let root = std::path::Path::new(&root);
        let submit = |path: &str| H4Submit::new(bake_kit_material(root, path), 1, 8, None);
        assert!(submit("globals/materials/final_combine_hologram.material").moves());
        let helmet = "objects/characters/storm_masterchief/materials/storm_masterchief_default/storm_masterchief_default_armor_helm.material";
        assert!(!submit(helmet).moves());
    }

    /// The hair's halves: its own `opaque_alpha_blend` state keeps w = 1
    /// (clip below near-white), the fringe's `alpha_blend` flips it, and the
    /// multiplies set z.
    #[test]
    fn the_blend_constant_follows_the_state_drawn() {
        use MaterialAlphaBlendMode as Mode;
        assert_eq!(blend_constant(Mode::OpaqueAlphaBlend), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(blend_constant(Mode::AlphaBlend), [0.0, 1.0, 0.0, -1.0]);
        assert_eq!(blend_constant(Mode::AlphaBlendAdditiveTransparent), [0.0, 1.0, 0.0, -1.0]);
        assert_eq!(blend_constant(Mode::Multiply), [0.0, 1.0, 1.0, 1.0]);
        assert_eq!(blend_constant(Mode::DoubleMultiply), [0.0, 1.0, 1.0, 1.0]);
        assert_eq!(blend_constant(Mode::MultiplyAdd), [0.0, 1.0, 1.0, 1.0]);
        assert_eq!(blend_constant(Mode::Opaque), [0.0, 1.0, 0.0, 1.0]);
    }

    /// With the view's fog on (`set_alpha_blend_mode`, MCC `0x1408576D0`)
    /// an alpha-blended draw keeps its inscatter (y 1) and an additive one
    /// adds none (y 0); the opaque states keep `(0, 1, z, w)`. The control:
    /// with no fog every state's x is 0 and y 1.
    #[test]
    fn the_fogged_blend_constant_drops_the_additive_inscatter() {
        use MaterialAlphaBlendMode as Mode;
        assert_eq!(blend_constant_in_view(Mode::AlphaBlend, true), [1.0, 1.0, 0.0, -1.0]);
        assert_eq!(blend_constant_in_view(Mode::Additive, true), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(blend_constant_in_view(Mode::AddSrcTimesSrcAlpha, true), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(blend_constant_in_view(Mode::AlphaBlendAdditiveTransparent, true), [1.0, 0.0, 0.0, -1.0]);
        assert_eq!(blend_constant_in_view(Mode::Multiply, true), [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(blend_constant_in_view(Mode::Opaque, true), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(blend_constant_in_view(Mode::OpaqueAlphaBlend, true), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(blend_constant_in_view(Mode::AlphaBlendMax, true), [0.0, 1.0, 0.0, 1.0]);
        for mode in [Mode::AlphaBlend, Mode::Additive, Mode::Multiply, Mode::AlphaBlendAdditiveTransparent] {
            assert_eq!(blend_constant_in_view(mode, false), blend_constant(mode));
            assert_eq!(blend_constant(mode)[..2], [0.0, 1.0]);
        }
    }

    /// The draw writes the VS's blend constant beside the PS's (the
    /// single-pass VS scales its inscatter by `vs_material_blend_constant.y`;
    /// left unset it was 0 and the fogged falls only darkened). The control:
    /// the PS's was already written.
    #[test]
    fn the_draw_writes_both_blend_constants() {
        let baked = BakedMaterial { alpha_blend_mode: MaterialAlphaBlendMode::AlphaBlend, ..Default::default() };
        let submit = H4Submit::new(baked, 1, 23, None);
        let object = DrawnObject { values: None, time: 0.0, owner: 0 };
        let drawn = submit.draw_values(H4Draw::Lit, &object, IDENTITY);
        let expected = Gen3Value::Floats(blend_constant(MaterialAlphaBlendMode::AlphaBlend));
        assert_eq!(drawn.get("ps_material_blend_constant"), Some(&expected));
        assert_eq!(drawn.get("vs_material_blend_constant"), Some(&expected));
        assert_eq!(submit.blend_state(H4Draw::Fringe), MaterialAlphaBlendMode::AlphaBlend);
    }

    /// F15 H2A-VEH: the scorpion chassis' `reflection_map` (bitmap flag
    /// 0x40) takes the level's dynamic cubemap, its other samplers their
    /// own bitmaps. The control: the warthog wheel's `reflection_map`
    /// (flag 0, its own `ca_canyon_reactors_cubemap`) keeps its bitmap.
    #[test]
    fn h2amp_flagged_reflection_maps_take_the_dynamic_cubemap() {
        let Some(root) = kit_root(GameId::Halo2Amp) else { return };
        let submit = |path: &str| H4Submit::new(bake_kit_material(&root, path), 1, 23, None);
        let chassis = submit("objects/vehicles/h2a_scorpion/materials/h2a_scorpion_chassis.material");
        assert!(chassis.takes_dynamic_cubemap("reflection_mapTexture"), "the chassis' flagged reflection map");
        assert!(!chassis.takes_dynamic_cubemap("color_mapTexture"), "its colour map keeps its bitmap");
        let wheel = submit("objects/vehicles/h2a_warthog/materials/storm_warthog_default/h2a_warthog_wheel.material");
        assert!(wheel.textures().iter().any(|t| t.parameter == "reflection_map"), "the wheel binds a reflection map");
        assert!(!wheel.takes_dynamic_cubemap("reflection_mapTexture"), "control: flag 0 keeps its own cube");
    }

    /// The colours the object has come through packed to bytes; the rest
    /// read white with no weight.
    #[test]
    fn change_colors_pack_to_bytes_and_the_rest_are_white() {
        let colors = [[1.0, 0.5, 0.0], [0.2, 0.4, 0.6], [0.3; 3], [0.9; 3]];
        let packed = object_parameters(colors, 2);
        assert_eq!(
            packed[0],
            [1.0, 127.0 / 255.0, 0.0, 1.0],
            "0.5 truncates to 127"
        );
        assert_eq!(packed[1][3], 1.0);
        assert_eq!(packed[2], [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(packed[3], [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(object_parameters(colors, 0)[0], [1.0, 1.0, 1.0, 0.0]);
    }

    /// With `BLAM_TEST_H4EK`: an animated screen's frame-index function runs
    /// on the clock and walks its bitmap's images.
    #[test]
    fn halo_4_frame_index_walks_a_bitmaps_images() {
        let Some(root) = kit_root(GameId::Halo4) else {
            return;
        };
        let root = std::path::Path::new(&root);
        let read = |path: &str| blam_tags::TagFile::read(root.join(path)).unwrap();
        let baked = bake_kit_material(
            root,
            "environments/shared/materials/cinematics/screens/cin_unsc_screen_crest_anim_b.material",
        );
        let texture = baked
            .textures
            .iter()
            .find(|texture| texture.frame_index_function.is_some())
            .expect("a framed texture");
        let function = texture.frame_index_function.unwrap();
        let bitmap = read(&format!("{}.bitmap", texture.bitmap.replace('\\', "/")));
        let count =
            blam_sim::tag_files::tag_fields::elements(bitmap.root(), "bitmaps*").len();
        assert!(count > 1, "{count}");
        let mut submit = H4Submit::new(baked, 1, 8, None);
        submit.add_frames("selfillum_mapTexture".to_owned(), function, count);
        let at = |time: f32| {
            submit
                .frame(
                    "selfillum_mapTexture",
                    &DrawnObject {
                        values: None,
                        time,
                        owner: 0,
                    },
                )
                .unwrap()
        };
        let frames: std::collections::HashSet<usize> =
            (0..40).map(|step| at(step as f32 * 0.05)).collect();
        assert!(frames.len() > 1, "{frames:?}");
        assert!(frames.iter().all(|frame| *frame < count));
        assert!(
            submit
                .frame(
                    "other",
                    &DrawnObject {
                        values: None,
                        time: 0.0,
                        owner: 0
                    }
                )
                .is_none()
        );
    }
}
