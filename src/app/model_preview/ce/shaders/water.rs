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
//!
//! Moved to `blam_sim::effects::halo1::shader_water`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::effects::halo1::shader_water::*;

mod own_tests;
