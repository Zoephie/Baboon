//! `shader_transparent_water`'s ripples, as MCC draws them (`haloce_mcc_sapien.exe`,
//! `rasterizer_dx9_water.c`, read through the IDA bridge):
//!
//! - **The ripple target** (`rasterizer_water_build_bumpmap`, `sub_622740`): once a
//!   frame, before the first water draws, target 8 (128 × 128, `B8G8R8A8_UNORM`, 4
//!   levels; `rasterizer_primary_targets_initialize`'s table) is drawn level by level,
//!   `min(ripple mipmap levels, 4)` of them, each a full quad of effect 104
//!   (`convolution.vsh`, `transparent_water_bumpmap_convolution.psh`) over the
//!   level. Ripple `k` (the first four; a missing one is zeros with `map repeats` 1)
//!   is bound to stage `k` as bitmap `map index` of `ripple maps`, wrapped and
//!   trilinear, and transformed by vertex c13+2k, c14+2k: `T = (repeats·u +
//!   offset.x + velocity·t·cos(angle), repeats·v + offset.y + velocity·t·sin(angle))`,
//!   `t` the frame's time in seconds (ticks / 30). Pixel c0.a, c1.a, c2.a are
//!   `c₀/(c₀+c₁)`, `c₂/(c₂+c₃)`, `(c₀+c₁)/(c₀+c₁+c₂+c₃)` of the contribution factors
//!   (a pair both 0 takes its second as 1); c3 is `(128/255, 128/255, 1, l/(L−1) ×
//!   fade factor)` at level `l` of `L` (`(…, 0)` when `L` ≤ 1).
//! - **The surface** (`rasterizer_water_draw`, `sub_623200`, the reflection pass):
//!   vertex c10 = `(ripple scale, ripple scale, cos A·V·t, sin A·V·t)` of the
//!   shader's own `ripple animation angle` `A` and `velocity` `V`
//!   (`transparent_water_reflection.vsh`: `T0 = uv × c10.xy + c10.zw`); the target
//!   on stage 0 wrapped, trilinear, `MaxLOD = L − 1`, `MipLODBias = min(log2(view
//!   height / 480) − ripple mipmap detail bias, 3)` (a global the binary never
//!   writes adds 0).
//!
//! wgpu targets here have no levels, so the reflection pass works the target out
//! where it reads it ([`WATER_RIPPLE_GLSL`]): its own level of detail from the
//! derivatives as the sampler's (`log2` of the larger texel step, plus the bias,
//! clamped to `[0, L − 1]`), the two levels' four bilinear texels each, and each
//! texel the convolution of the four ripples at its centre as the level's draw
//! samples them (the explicit level of detail its full quad gives, `log2(ripple
//! size × repeats / level side)`), stored to 8 bits as the target stores it. One
//! quirk is kept: the water draw leaves stage 0's `MaxLOD` at `L − 1` (nothing else
//! sets it), so ripple 0's level is capped there when the next frame builds the
//! target.
//!
//! Not ported: the game builds the target from the first water shader a frame
//! draws and every water samples it; here each water samples its own ripples (the
//! kit's levels have one water shader each). Ripple maps are bound as bitmap 0 of
//! `ripple maps` (every kit water's ripples use index 0).

use super::animation::nonzero;
use blam_tags::TagStruct;

/// The levels the target holds (`RASTERIZER_TARGET_WATER_MAX_MIPMAP_LEVELS`).
pub(super) const RIPPLE_TARGET_LEVELS: i16 = 4;
/// The first pixel register the ripples take in the reflection pass (its own
/// `c0`, `c1` are the tint and the fog flag).
pub(super) const RIPPLE_FIRST_REGISTER: u32 = 2;
/// Registers `c2`..`c7`: four ripples, the weights and level count, the fade.
pub(super) const RIPPLE_REGISTERS: u32 = 6;
/// No cap on a ripple stage's level of detail (D3D11's default `MaxLOD`).
const NO_LOD_CAP: f32 = 1000.0;

/// One element of `ripples`, as `rasterizer_water_build_bumpmap` copies it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct CeRipple {
    pub(super) contribution: f32,
    pub(super) angle: f32,
    pub(super) velocity: f32,
    pub(super) offset: [f32; 2],
    pub(super) repeats: f32,
}

impl CeRipple {
    /// A ripple the block does not hold: zeros, `map repeats` 1.
    const MISSING: Self = Self { contribution: 0.0, angle: 0.0, velocity: 0.0, offset: [0.0; 2], repeats: 1.0 };

    /// Its texture transform at `time`: `(repeats, u offset, v offset)`.
    fn transform(&self, time: f32) -> [f32; 3] {
        let moved = self.velocity * time;
        [self.repeats, moved * self.angle.cos() + self.offset[0], moved * self.angle.sin() + self.offset[1]]
    }
}

/// What the water's reflection pass works out each draw for its ripples.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app::model_preview) struct CeWaterRipples {
    pub(super) ripples: [CeRipple; 4],
    /// `ripple scale` (0 → 1, the field's own default).
    pub(super) scale: f32,
    /// `ripple animation angle` and `velocity`: the surface's scroll.
    pub(super) angle: f32,
    pub(super) velocity: f32,
    /// The target's levels drawn: `min(ripple mipmap levels, 4)`, at least 1.
    pub(super) levels: i16,
    pub(super) fade: f32,
    pub(super) detail_bias: f32,
    /// The larger side of the ripple map, in texels.
    pub(super) ripple_size: f32,
}

impl CeWaterRipples {
    /// The shader's ripples, its ripple map `ripple_size` texels on its larger side.
    pub(super) fn read(root: TagStruct<'_>, ripple_size: f32) -> Self {
        let real = |name: &str| root.read_real(name).unwrap_or(0.0);
        let mut ripples = [CeRipple::MISSING; 4];
        if let Some(block) = root.field("ripples").and_then(|field| field.as_block()) {
            for (k, element) in block.iter().take(4).enumerate() {
                let offset = element.read_vec2("map offset");
                ripples[k] = CeRipple {
                    contribution: element.read_real("contribution factor").unwrap_or(0.0),
                    angle: element.read_real("animation angle").unwrap_or(0.0),
                    velocity: element.read_real("animation velocity").unwrap_or(0.0),
                    offset: [offset.i, offset.j],
                    // `ripples[ripple_index].map_repeats > 0`: 0 is the field's 1.
                    repeats: f32::from(element.read_int_any("map repeats").map_or(1, |n| n as i16).max(1)),
                };
            }
        }
        // `ripples[0].contibution_factor + ripples[1].contibution_factor > 0`: a pair
        // both at 0 takes its second as 1.
        for pair in [0, 2] {
            if ripples[pair].contribution == 0.0 && ripples[pair + 1].contribution == 0.0 {
                ripples[pair + 1].contribution = 1.0;
            }
        }
        let levels = root.read_int_any("ripple mipmap levels").map_or(1, |n| n as i16);
        Self {
            ripples,
            scale: nonzero(root.read_real("ripple scale"), 1.0),
            angle: real("ripple animation angle"),
            velocity: real("ripple animation velocity"),
            levels: levels.clamp(1, RIPPLE_TARGET_LEVELS),
            fade: real("ripple mipmap fade factor"),
            detail_bias: real("ripple mipmap detail bias"),
            ripple_size,
        }
    }

    /// The reflection pass's texture rows: `T0 = uv × scale + scroll` (the
    /// `Bumped` stage's rows 0 and 2).
    pub(super) fn apply_rows(&self, rows: &mut [[f32; 4]; super::DX9_TEXTURE_ROWS], time: f32) {
        let moved = self.velocity * time;
        rows[0] = [1.0, 1.0, 0.0, 0.0];
        rows[2] = [self.scale, self.scale, moved * self.angle.cos(), moved * self.angle.sin()];
    }

    /// The value of pixel register `register` at `time`, if it is one of the ripples'.
    pub(super) fn constant(&self, register: u32, time: f32) -> Option<[f32; 4]> {
        let index = register.checked_sub(RIPPLE_FIRST_REGISTER)?;
        let [c0, c1, c2, c3] = self.ripples.map(|ripple| ripple.contribution);
        Some(match index {
            0..=3 => {
                let [repeats, u, v] = self.ripples[index as usize].transform(time);
                // Stage 0 keeps the `MaxLOD` the water draw left on it.
                let cap = if index == 0 { f32::from(self.levels - 1) } else { NO_LOD_CAP };
                [repeats, u, v, cap]
            }
            4 => [c0 / (c0 + c1), c2 / (c2 + c3), (c0 + c1) / (c0 + c1 + c2 + c3), f32::from(self.levels)],
            5 => [self.fade, -self.detail_bias, self.ripple_size, f32::from(self.levels)],
            _ => return None,
        })
    }

    /// The registers it fills, with their values at time 0.
    pub(super) fn constants(&self) -> Vec<(u32, [f32; 4])> {
        (RIPPLE_FIRST_REGISTER..RIPPLE_FIRST_REGISTER + RIPPLE_REGISTERS)
            .filter_map(|register| Some((register, self.constant(register, 0.0)?)))
            .collect()
    }
}

/// The pixel registers the ripples take (`c2`..`c7`).
pub(in crate::app::model_preview) fn water_ripple_registers() -> std::ops::Range<u32> {
    RIPPLE_FIRST_REGISTER..RIPPLE_FIRST_REGISTER + RIPPLE_REGISTERS
}

/// What the reflection pass reads in place of target 8 (see the module doc):
/// `ce_water_bump(uv)` returns the target's trilinear sample at `uv`. Its
/// registers: `c2`–`c5` ripple `k`'s `(repeats, u offset, v offset, level cap)`,
/// `c6` the convolution's three weights and the levels `L` the target was
/// built with, `c7` `(fade factor, −detail bias, ripple map size, levels)`, the
/// last two of the water drawing (its sampler's bias and `MaxLOD + 1`); `s0`
/// the ripple map; `u_view_size` the view.
/// The convolution is `transparent_water_bumpmap_convolution.psh`'s, line for line.
pub(super) const WATER_RIPPLE_GLSL: &str = "uniform vec4 c2;
uniform vec4 c3;
uniform vec4 c4;
uniform vec4 c5;
uniform vec4 c6;
uniform vec4 c7;
uniform vec2 u_view_size;
vec4 ce_water_ripple(vec4 ripple, vec2 uv, float side) {
    float lod = min(max(log2(c7.z * ripple.x / side), 0.0), ripple.w);
    return 2.0 * textureLod(s0, uv * ripple.x + ripple.yz, lod) - 1.0;
}
vec4 ce_water_texel(vec2 uv, float level) {
    float side = 128.0 / exp2(level);
    vec4 t0 = ce_water_ripple(c2, uv, side);
    vec4 t1 = ce_water_ripple(c3, uv, side);
    vec4 t2 = ce_water_ripple(c4, uv, side);
    vec4 t3 = ce_water_ripple(c5, uv, side);
    vec4 r0 = mix(t0, t1, c6.x);
    vec4 r1 = mix(t2, t3, c6.y);
    r0 = (mix(r0, r1, c6.z) + 1.0) * 0.5;
    float fade = c6.w > 1.0 ? level / (c6.w - 1.0) * c7.x : 0.0;
    r0 = mix(r0, vec4(128.0 / 255.0, 128.0 / 255.0, 1.0, fade), fade);
    return floor(clamp(r0, 0.0, 1.0) * 255.0 + 0.5) / 255.0;
}
vec4 ce_water_level(vec2 uv, float level) {
    float side = 128.0 / exp2(level);
    vec2 p = uv * side - 0.5;
    vec2 base = floor(p);
    vec2 w = p - base;
    vec4 a = ce_water_texel((base + vec2(0.5, 0.5)) / side, level);
    vec4 b = ce_water_texel((base + vec2(1.5, 0.5)) / side, level);
    vec4 c = ce_water_texel((base + vec2(0.5, 1.5)) / side, level);
    vec4 d = ce_water_texel((base + vec2(1.5, 1.5)) / side, level);
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}
vec4 ce_water_bump(vec2 uv) {
    vec2 texels = uv * 128.0;
    float rho = max(length(dFdx(texels)), length(dFdy(texels)));
    float bias = min(log2(max(u_view_size.y, 1.0) / 480.0) + c7.y, 3.0);
    float top = max(c7.w - 1.0, 0.0);
    float lod = clamp(log2(rho) + bias, 0.0, top);
    float l0 = floor(lod);
    float l1 = min(l0 + 1.0, top);
    vec2 at = fract(uv);
    return mix(ce_water_level(at, l0), ce_water_level(at, l1), lod - l0);
}
";

/// The reflection pass's fragment `fragment` (the kit's
/// `transparent_water_reflection.psh`, translated) reading the ripples where it
/// read target 8: its one `texture(s0, …)` becomes `ce_water_bump(…)`, declared
/// after the translator's uniforms (before its helpers, which open with
/// `saturate`), so `s0` is declared first. An error when the text samples `s0`
/// other than once, or has no helpers.
pub(super) fn with_ripples(fragment: &str) -> Result<String, String> {
    const SAMPLE: &str = "texture(s0,";
    const HELPERS: &str = "float saturate(float x)";
    if fragment.matches(SAMPLE).count() != 1 {
        return Err(format!("the water reflection samples s0 {} times", fragment.matches(SAMPLE).count()));
    }
    let at = fragment.find(HELPERS).ok_or("a water reflection without the translator's helpers")?;
    let (head, rest) = fragment.split_at(at);
    Ok(format!("{head}{WATER_RIPPLE_GLSL}{}", rest.replacen(SAMPLE, "ce_water_bump(", 1)))
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use crate::app::export::load_referenced_tag_from_source;
    use crate::app::model_preview::dx9::passes::Dx9Address;
    use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
    use crate::core::game::GameId;
    use std::sync::Arc;

    const B30_WATER: &str = "levels\\b30\\shaders\\water";

    /// A `width` × `height` white map, as a ripple map's size is all the pass reads of it.
    fn map(width: usize, height: usize) -> Arc<Image> {
        Arc::new(Image::Flat(crate::app::model_preview::materials::TextureImage {
            rgba: Arc::new(vec![255; width * height * 4].into()),
            width,
            height,
            repeat_x: true,
            repeat_y: true,
            scale: [1.0, 1.0],
        }))
    }

    /// With `BLAM_TEST_HCEEK`: b30's water's passes, its maps all bound (the
    /// ripple map 256², as `waves bump` is).
    fn b30_water_passes() -> Option<Vec<Dx9DrawPass>> {
        let root = kit_root(GameId::HaloCe)?;
        let source = kit_source_at(root, GameId::HaloCe);
        let tag = load_referenced_tag_from_source(&source, B30_WATER, "shader_transparent_water", *b"swat").expect("b30's water loads");
        let passes = ce_transparent_passes(
            &crate::app::model_preview::load::TagReader::new(&source),
            tag.root(),
            *b"swat",
            &mut |path, kind| match kind {
                SamplerKind::Cube => Some(Arc::new(Image::cube_of(1, std::array::from_fn(|_| vec![0; 4])))),
                SamplerKind::Volume => None,
                SamplerKind::Texture2D if path.ends_with("waves bump") => Some(map(256, 256)),
                SamplerKind::Texture2D => Some(map(1, 1)),
            },
            &mut CeTranslated::default(),
            &mut Vec::new(),
        )
        .expect("b30's water resolves");
        Some(passes)
    }

    /// b30's water (`base map alpha modulates reflection` only): the opacity
    /// pass then the reflection. The splotch fix: the base map (`water mask`, a
    /// dark blot in a white field) is clamped as `rasterizer_water_draw` binds
    /// it, where a wrapped map repeated the blot over the open sea. The ripple
    /// map is wrapped, and the reflection reads the ripples, not a flat normal
    /// (the control: its fragment no longer samples `s0` directly).
    #[test]
    fn b30_water_clamps_its_mask_and_reads_its_ripples() {
        let Some(passes) = b30_water_passes() else { return };
        assert_eq!(passes.len(), 2, "opacity, reflection");
        let (opacity, reflection) = (&passes[0], &passes[1]);
        let slot = |pass: &Dx9DrawPass, slot: u32| pass.textures.iter().find(|t| t.slot == slot).cloned().expect("bound");
        assert_eq!(slot(opacity, 0).address, Some([Dx9Address::Clamp; 3]), "the mask is clamped");
        assert_eq!(slot(reflection, 0).address, Some([Dx9Address::Wrap; 3]), "the ripple map is wrapped");
        assert!(reflection.fragment.contains("ce_water_bump("), "{}", reflection.fragment.to_string());
        assert!(!reflection.fragment.contains("texture(s0,"));
        assert!(opacity.own_animation.is_none() && reflection.own_animation.is_some());
    }

    /// The reflection's ripple registers and scroll move with the clock (b30:
    /// velocity 0.03 at 270°, ripples 0.02–0.05 a second) and hold still
    /// without it; the levels, weights and fade do not move.
    #[test]
    fn b30_ripples_move_over_time() {
        let Some(passes) = b30_water_passes() else { return };
        let reflection = &passes[1];
        let animation = reflection.own_animation.as_ref().expect("animated");
        let outputs = [0.0; 4];
        let at = |time: f32| -> Vec<[f32; 4]> {
            (RIPPLE_FIRST_REGISTER..RIPPLE_FIRST_REGISTER + RIPPLE_REGISTERS)
                .map(|register| {
                    let mut value = [0.0; 4];
                    animation.constant(register, &mut value, time, &[[0.0; 3]; 4], &outputs);
                    value
                })
                .collect()
        };
        let rows = |time: f32| {
            let mut rows = reflection.texture_rows;
            animation.apply_rows(&mut rows, time, &outputs);
            rows
        };
        assert_eq!(at(3.0), at(3.0), "one moment, one value");
        let (early, late) = (at(0.0), at(10.0));
        for k in 0..4 {
            assert_ne!(early[k], late[k], "ripple {k} moves");
            assert_eq!(early[k][0], late[k][0], "ripple {k}'s repeats hold");
        }
        assert_eq!(early[4], late[4], "weights and levels hold");
        assert!(early[4].iter().zip([0.5, 0.5, 0.5, 4.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{:?}", early[4]);
        assert_eq!(early[5][2], 256.0, "the ripple map's size");
        assert!((early[5][1] + 0.6).abs() < 1e-6, "−detail bias");
        assert_eq!(early[0][3], 3.0, "ripple 0 is capped at the last level");
        assert!(early[1][3] > 100.0, "the other stages are not");
        let (r0, r10) = (rows(0.0), rows(10.0));
        assert_eq!(r0[2][..2], [50.0, 50.0], "ripple scale");
        // 270°: the scroll runs along −v at 0.03 a second.
        assert!(r10[2][2].abs() < 1e-5 && (r10[2][3] + 0.3).abs() < 1e-4, "{:?}", r10[2]);
    }

    /// The convolution's weights as `sub_622740` works them out, a pair both 0
    /// taking its second as 1, and a missing ripple repeating once.
    #[test]
    fn contributions_weigh_as_the_game_does() {
        let mut water = CeWaterRipples {
            ripples: [CeRipple::MISSING; 4],
            scale: 1.0,
            angle: 0.0,
            velocity: 0.0,
            levels: 1,
            fade: 0.0,
            detail_bias: 0.0,
            ripple_size: 64.0,
        };
        water.ripples[0].contribution = 0.25;
        water.ripples[1].contribution = 0.75;
        water.ripples[2].contribution = 1.0;
        water.ripples[3].contribution = 1.0;
        // c2.a = (c₀ + c₁) / (c₀ + c₁ + c₂ + c₃) (`sub_622740` 0x622EF9–0x622F08).
        assert_eq!(water.constant(6, 0.0), Some([0.25, 0.5, 1.0 / 3.0, 1.0]));
        assert_eq!(water.constant(7, 0.0), Some([0.0, 0.0, 64.0, 1.0]), "fade, −bias, map size, levels");
        assert_eq!(water.constant(2, 0.0), Some([1.0, 0.0, 0.0, 0.0]), "one level: ripple 0 capped at 0");
        assert_eq!(water.constant(8, 0.0), None);
        assert_eq!(water.constant(1, 0.0), None);
        assert_eq!(water.constants().len(), RIPPLE_REGISTERS as usize);
    }

    /// The fragment surgery: one `texture(s0,` becomes the bump, the ripple
    /// code after the uniforms; a text sampling s0 twice is refused.
    #[test]
    fn the_reflection_reads_the_bump_in_place_of_s0() {
        let text = "#version 330\nuniform sampler2D s0;\nfloat saturate(float x) { return x; }\nvoid f() { vec3 t0 = texture(s0, Tex0.xy).rgb; }\n";
        let out = with_ripples(text).unwrap();
        assert!(out.starts_with("#version 330\nuniform sampler2D s0;\nuniform vec4 c2;"), "{out}");
        assert!(out.contains("vec3 t0 = ce_water_bump( Tex0.xy).rgb;"));
        assert!(with_ripples(&text.replace("void f()", "vec4 g() { return texture(s0, v); }\nvoid f()")).is_err());
        assert!(with_ripples(&text.replace("float saturate", "float other")).is_err(), "no helpers to go before");
    }

    /// With `BLAM_TEST_HCEEK`: the reflection with its ripples is a wgpu pass:
    /// its pixel stage links with the `Bumped` object stage and naga takes it.
    #[test]
    fn the_rippled_reflection_links_for_wgpu() {
        use crate::app::model_preview::next::games::halo_ce::stages::{PIXEL_VARYINGS, link, object_vertex_stage};
        use crate::core::hlsl::emit::Stage;
        use crate::core::hlsl::wgpu_tests::naga_check;
        let Some(passes) = b30_water_passes() else { return };
        let reflection = &passes[1];
        let (pixel, interface) = crate::core::shader_translate::wgpu_pixel_stage(&reflection.fragment, &PIXEL_VARYINGS).expect("a wgpu pixel stage");
        let vertex = object_vertex_stage(Dx9VertexStage::Bumped).expect("the bumped stage");
        let linked = link(&vertex, &pixel, &interface).expect("the pass links");
        for name in ["c2", "c7", "u_view_size"] {
            assert!(linked.block.members.iter().any(|member| member.name == name), "{name} in the block");
        }
        naga_check(&linked.pixel, Stage::Pixel).unwrap_or_else(|why| panic!("{why}\n{}", linked.pixel));
        naga_check(&linked.vertex, Stage::Vertex).unwrap_or_else(|why| panic!("{why}"));
    }
}
