# Halo 2 (MCC) — carry-over items from rounds 1 and 2

Round 3 research for the scenario previewer. Closes the open lists of `1-h2-level.md` and `2-h2-placed.md`; nothing in those is repeated.

## 0. Sources, method, marks

| Mark | Meaning |
|---|---|
| `[read]` | Decompiled or disassembled. `M` = `halo2_mcc/halo2_tag_test.exe.i64` (the target). `T` = `halo2_mcc/halo2_mcc_tool.exe.i64`. `S` = `halo2_mcc/sapien.exe.i64`. |
| `[tag]` | Seen in a kit tag under `~/Halo/halo2_mcc/tags`, a kit shader source file, or `definitions/halo2_mcc/<group>.json`. |
| `[inferred]` | Follows from the above; the deciding code was not read. |

- The 2003 `halo2tagdebug.xbe.i64` was **not opened** this round; nothing here comes from it.
- Offsets are in-memory offsets (definition layout without `useless_pad`).
- 50 functions were named in `M` and the database saved (appendix B). Nothing was renamed in `T` or `S`.
- All three databases are closed.
- Scratch (decompiles, my shader lister, extracted blobs): `/private/tmp/claude-501/s/040677744439/scratchpad/r3-h2/`.

`render_fog` below is the 288-byte record of round 1 §5.2; its live copy is at `M 0x1B9CA40`.

---

## 1. The embedded fog pixel shaders, decoded again

### 1.1 Where they are, what they are `[read]`

- Table of 9 pointers `M 0xEBC55C`, sizes `M 0xD7B584`. Created by `rasterizer_fog_create_pixel_shaders` `M 0x931D30` with `ID3D11Device::CreatePixelShader`; selected by `rasterizer_fog_set_pixel_shader(n)` `M 0x931DB0`.
- Each is a DXBC container (chunks `RDEF ISGN OSGN SHEX STAT`), target **`ps_5_0`** (shader model 5.0, HLSL compiler 10.1). Not D3D9 bytecode.
- I located and extracted them without reading round 1's output, wrote my own lister (`r3-h2/sm4dis.py`), and only then compared. My nine files are byte-identical to round 1's (`cmp`).

| # | Address | Bytes | Constants (cbuffer register) | Textures |
|---|---|---|---|---|
| 0 | `0xD780F0` | 1720 | c0 `fog_atmospheric_color`, c1 `fog_atmospheric_secondary_color`, c2 `fog_sky_color` | t0, t2 |
| 1 | `0xD787A8` | 1596 | c1 `patchy_color`, c2 `min_density`, c3 `max_density` | t0, t2 |
| 2 | `0xD78DE8` | 1512 | c2 `min_density`, c3 `max_density` | t0, t2 |
| 3 | `0xD793D0` | 1796 | c0 `layer_depths`, c1 `patchy_color`, c2, c3 | t0, t2 |
| 4 | `0xD79AD8` | 1764 | c0 `layer_depths`, c2, c3 | t0, t2 |
| 5 | `0xD7A1C0` | 1104 | c0 `patchy_color` | t0 |
| 6 | `0xD7A610` | 1780 | c0..c3 `layers[4]` | t0..t3 |
| 7 | `0xD7AD08` | 1544 | c0..c3 `layers[4]` | t0..t3 |
| 8 | `0xD7B310` | 628 | c0 `fog_sky_color` | — |

Inputs are `TEXCOORD0..` in registers v3.. (v1, v2 = `COLOR0/1`, unused by the fog shaders).

### 1.2 Each shader as a formula `[read: my disassembly, r3-h2/fogps/fog_N.txt]`

`depth(uv) = d.r + d.g/256 + d.b/65536` with `d = t0.Sample(uv)`; `T1`, `T2` are texcoords 1 and 2.

| # | Formula |
|---|---|
| 0 | `z = depth(T0.xy)`; `u = z*T1.x + T1.y + T1.z`; `v = z*T2.x + T2.y + T2.z`; `g = t2.Sample(u, v)`; `fog = c0*g.b + c1*g.a` (all four channels); `out = fog + z³*(c2 − fog)` |
| 1 | `f = saturate(z*T1.x + T1.y + T1.z)`; `n = t2.Sample(T2.xy).r`; `dens = c2.x + n*(c3.x − c2.x)`; `out = c1 * f * dens` |
| 2 | as 1 without colour: `out = (dens*f).xxxx` |
| 3 | `f` as 1; `w = max(f − saturate(c0 − 0.5), 0)` (4-vector); `n = t2.Sample(T2.xy)` (rgba); `s = dot(n, w)`; `dens = c2.x + s*(c3.x − c2.x)`; `out = c1 * (dens*f)` |
| 4 | as 3 without colour: `out = (dens*f).xxxx` |
| 5 | `b = t0.Sample(T0.xy).b`; `out.rgb = b*c0.rgb`; `out.a = b` |
| 6 | `a_i = 1 − dot(t_i.Sample(T_i.xy).rgb, c_i.rgb)` for i = 0..3; `out = (1 − a0*a1*a2*a3).xxxx` |
| 7 | `out = (dot(t0.rgb, c0.rgb), dot(t1.rgb, c1.rgb), dot(t2.rgb, c2.rgb), dot(t3.rgb, c3.rgb))`, each sampled at its own `T_i.xy` |
| 8 | `out = c0` |

### 1.3 Comparison with round 1

| Shader | Round 1 | Result |
|---|---|---|
| 0 | Full formula (report §5.4 A, `r1-h2/NOTES.md`) | **Agrees** term for term: depth decode, both gradient coordinates, `c0*g.b + c1*g.a`, `lerp(fog, c2, depth³)`. |
| 8 | "output = c0" | **Agrees.** |
| 1–7 | Only the constant names; no formula was written down | Nothing to disagree with; the formulas above are new. |

Clarifications and one addition, none of them a contradiction:
- Round 1's "texcoord 2 / texcoord 3" are the fullscreen callback's indices. In shader terms they are **`TEXCOORD1` and `TEXCOORD2`**.
- The y component of both vectors is written as 0, so `u = z*T1.x + T1.z`.
- The atmospheric pass also runs when **planar separate mode** (`render_fog` +276) is set, not only in modes 1, 4, 5 `[read: rasterizer_atmospheric_fog_draw M 0x934A40, test of M 0x1B9CB54]`.
- Shaders **2, 4 and 5 are never selected** in a shipped frame (§1.7).

### 1.4 Vertex side `[read: rasterizer_fullscreen_pass_draw M 0x945310; callbacks M 0x934410, 0x934FA0, 0x9360D0, 0x9348C0; helpers M 0x9458B0, 0x9459E0, 0x9457A0]`

A fullscreen pass builds 4 vertices (triangle strip) from a callback `(index, bounds, corner, out)`: index 0 = position, 1..n = texcoord 0..n−1 (3 floats each), n+1 = colour (white). The vertex shader is `globals.rasterizer data.global vertex shaders[24 + n]` = `rasterizer\vertex_shaders_dx9\screen_<n>_stage.vertex_shader` `[read: rasterizer_set_global_vertex_shader M 0x921820]` `[tag: globals.globals]`, so the vertex side has kit source.

| Output | Value (corner c ∈ {0,1}²; bounds = viewport rectangle x0,x1,y0,y1) |
|---|---|
| position | `(2c.x − 1, −(2c.y − 1), z, 1)`; z = 1 (far), flipped to 0 because MCC uses reversed depth |
| "screen UV" (`M 0x9459E0`) | `((x0 + c.x*(x1−x0))/target_w, (y0 + c.y*(y1−y0))/target_h)` — no half-texel offset |
| "half-texel UV" (`M 0x9457A0`) | `(c.x + 0.5/(x1−x0), c.y + 0.5/(y1−y0))` |

| Pass | Stages n | TEXCOORD0 | TEXCOORD1 | TEXCOORD2 | TEXCOORD3 |
|---|---|---|---|---|---|
| Atmospheric (shader 0) | 4 | screen UV | `(z_far/(max₁−min₁), 0, −min₁/(max₁−min₁))` | same with secondary min/max | half-texel UV (unused) |
| Sky fog (shader 8) | 0 | — | | | |
| Patchy composite (1/3) | 3 | screen UV | `(z_far/(far−near), 0, −near/(far−near))`, patchy `distance` bounds | half-texel UV × 0.5 | |
| Patchy layers (6/7) | 4 | per-layer noise UV, §2.5 | | | |

Denominators are floored at 1e-4. `z_far` = `M 0x1B9C8DC`, `z_near` = `M 0x1B9C8D8`.

### 1.5 The depth-as-colour target `[read]` `[tag]`

| Item | Finding |
|---|---|
| Target | Rasterizer target 3 `target_z`, debug name `z_as_target`: full back-buffer size, **`DXGI_FORMAT_B8G8R8A8_UNORM`** (format 87), 1 mip `[read: rasterizer_secondary_targets_initialize M 0x90E580]`. |
| Writer | MRT is always on in MCC: `byte_1B9B7A9` is set unconditionally at device init (`M 0x90BD94`). A second target `render_z_as_target` (same format) is the second colour output during round 1's steps 1–3 (layers 1, 3, 5; that binding is round 1's reading, not re-read). It is cleared to **white** before the scene (`M 0x69E1E0`) and copied into target 3 with `CopySubresourceRegion` at step 14b (`M 0x69F60D`). |
| What is written | `[tag: every shader-system .psh, e.g. shaders_shader_passes_lightmap_lightmap_tex_detail_0.psh]` `linear_depth = tc7.w / zwriteout.z`; `r = floor(d*256)/256`, `g = frac(floor(d*65536)/256)`, `b = frac(floor(d*16777216)/256)`, output as `COLOR1` under `#ifdef MRT`. `tc7` = clip-space position (`output.oT7 = oPos` at the end of every vertex shader), so `tc7.w` is view depth. |
| `zwriteout` | Pixel constant c16 = `(1, 0, z_far − z_near, 1)` `[read: render_scene M 0x69EF35]`. |
| Pixels never written | Sky and anything not drawn by layers 1/3/5 keep the clear value: decoded depth = 1 + 1/256 + 1/65536 ≈ 1.0039, so `z³ ≈ 1.012` and shader 0 returns ≈ `c2` (the sky fog term). |

Two inexactnesses the game has, to keep or drop deliberately:
1. Depth is written as `w/(z_far − z_near)` but read as a fraction of `z_far`: a constant factor `z_far/(z_far − z_near)`.
2. The three digits are stored in 8-bit UNORM. A digit k/256 is stored as `round(255k/256)/255`, so the decoded depth is off by up to about 0.002 of the range (worst near half the far distance), as a sawtooth `[inferred from the UNORM conversion rule, not measured]`.

### 1.6 `rasterizer\gradients.bitmap` `[tag: processed pixel data, 5 × 16×16 a8r8g8b8, no mips]`

| Image | RGB | Alpha | Used as |
|---|---|---|---|
| 0 | S(u) | S(v) | extern 14 `GLOBAL gradient separate`; the atmospheric pass binds it directly at stage 2 |
| 1 | S(u) | ≈ S(u)·S(v) (dithered) | extern 15 `GLOBAL gradient product` |
| 2 | u linear (i×17) | v linear | images 2/3 replace 0/1 when `byte_EB9F40` is set; it is 0 and has no writer `[read: rasterizer_set_texture_extern M 0x917510]` |
| 3 | u linear | u·v | |
| 4 | debug pattern | | no reader found |

`S` is a 16-entry table, 255 × (1 − cos(π·i/15))/2: **0, 3, 11, 24, 42, 64, 88, 114, 141, 167, 191, 213, 231, 244, 252, 255**. With linear filtering and clamp addressing, texel centres sit at (i + 0.5)/16, so the factor is 0 for u ≤ 1/32 and 1 for u ≥ 31/32, piecewise linear between. A hand implementation should sample this table (or the bitmap), not a straight ramp.

This closes round 1 open item 5: both externs are `gradients.bitmap`, images 0 and 1.

### 1.7 Constants, state, and which shader runs when `[read]`

| Shader | When | Set by | Constants | State |
|---|---|---|---|---|
| 0 | fog mode 1, 4, 5, or planar separate mode | `rasterizer_atmospheric_fog_setup` `M 0x934550` | c0 = (clamp01(colour₁·density₁), clamp01(density₁)); c1 same for secondary; c2 = clamp01(sky fog colour (+92), alpha (+104)) | stage 0 = target 3, point, clamp; stage 2 = gradients image 0, linear, clamp; depth test off, no depth write, cull none |
| 8 | mode 2 or 3, and sky fog alpha > 0 | `rasterizer_sky_fog_setup` `M 0x934900` | c0 = (sky fog colour, alpha), unclamped | depth test on, `LESSEQUAL` at the far plane, no depth write |
| 6 / 7 | patchy fog, pass 1; 7 when the tag has `separate layer depths` | `rasterizer_patchy_fog_layers_setup` `M 0x9361F0` | c0..c3 = `layers[i]` (§2.5) | target 19; stages 0–3 = noise map frames, wrap, linear, no mips; no blend |
| 1 / 3 | patchy fog, pass 2; 3 when `separate layer depths` | `rasterizer_patchy_fog_composite_setup` `M 0x9350B0` | c0 = clamp01(`layers[i].w`) for i = 0..3; c1 = (patchy colour, 1); c2.x = clamp01(density lower); c3.x = clamp01(density upper) | stage 0 = target 3, point; stage 2 = target 19, linear, clamp |
| 2 / 4, then 5 | a two-step variant that parks density in texaccum's blue channel | same functions with `a2 == 0`, then `M 0x934E70` | | **never reached**: both call sites in `render_scene` pass (1, 1) `[read: M 0x69F769, 0x69F92D]` |

Blend for 0, 8, 1, 3: `SRCBLEND = BLENDFACTOR`, `DESTBLEND = INVSRCALPHA`, `BLENDOP = ADD`, blend factor = `0x00FFFFFF` (rgb 1, alpha 0), colour write RGBA. So `rgb = src.rgb + dst.rgb·(1 − src.a)` (premultiplied over) and `a = dst.a·(1 − src.a)`.

The sky fog colour really is premultiplied: the tail of `scenario_fog_compute_planar` `M 0x582AC0` writes colour (+92) = clamp01(source colour (+76) × clamp01(source density (+88))) and alpha (+104) = that density; when the eye is inside planar fog, with p = clamp01(eye density × planar max density): colour = clamp01(planar colour·p + source colour·(1 − p)·density), alpha = 1 − (1 − p)(1 − density). Values below 1e-4 snap to 0, above 0.9999 to 1.

---

## 2. Planar fog and patchy fog

### 2.1 Which planar fog applies `[read: scenario_fog_gather_planar M 0x583820]`

One planar fog per view, chosen from the **camera's cluster** only.

| Step | Rule |
|---|---|
| 1 | Default plane: normal = camera forward, d = forward · camera position; "plane valid" false. |
| 2 | Cluster `visible fog plane index` (+125) ≠ −1 → `sbsp.fog planes[i]` (24 bytes: `scenario planar fog index` +0, `plane` +4); the tag is `scenario.planar fog palette[index]` (+1240, 24 bytes, tag index +16). Plane valid. |
| 3 | Else cluster `planar fog designator` (+124): −1 → no planar fog; ≥ 0 → `designator & 0x7F` is a palette index and the camera is **immersed** (no plane); negative but not −1 → warning, no fog. |
| 4 | Tag found: `immersed` also becomes true when the plane is valid and the camera is below it (signed distance < 0). The tag's values are taken only if `do not render` is clear and (`do not render unless submerged` is clear or immersed). |
| 5 | Values taken: colour (+36), max density (+12), `opaque distance` (+16), `opaque depth` (+20), `atmospheric-planar depth` (+24, +28), `eye offset scale` (+32, clamped to [−1, 1]). Immersed with no plane: plane normal = camera forward, d = max(opaque distance, opaque depth). |
| 6 | The atmospheric fog palette's planar override (`render_fog` +200..+220): if amount > 0, colour and max density lerp toward the override by amount and the plane counts as valid. |

Not read by the game: fog plane `flags` and `priority`, and the tag's `priority`, `don't floodfill`, `aggressive floodfill`. They shape the per-cluster designators at import `[inferred]`. The camera immersion flag `invert planar fog priorities` has no reader in the gather or the compute; a wider search was not made.

### 2.2 Derived values, eye above or below `[read: scenario_fog_compute_planar M 0x582AC0]`

| Value (`render_fog` offset) | Rule |
|---|---|
| planar max density ≤ 0 | atmospheric-planar blend = 1; nothing else computed |
| eye distance to plane (+264) | signed distance d of the camera; immersed → −max depth |
| eye density (+268) | clamp01(−d / max depth), snapped; immersed → 1 |
| planar min distance (+272) | −(max(0, d) × eye offset scale / max distance) + override amount × override min distance bias |
| eye below the plane in a cluster that is not in this fog | +264 = +268 = +272 = 0 (treated as on the plane) |
| atmospheric depths (+184, +188) | the tag's bounds when upper > lower, else (1023, 1024); then lower = max(lower, 0), upper = max(upper, lower + 1e-4) |
| atmospheric-planar blend (+280) | 0 when neither atmospheric nor secondary fog has density; else clamp01((d − lower)/(upper − lower)), snapped |
| patchy fog from the planar tag | `patchy fog[0]` (60 bytes): t = clamp01((eye density − m)/(1 − m)), m = clamp(`min depth fraction`, 0, 0.9999); if t > 0 the patchy colour, density bounds and distance bounds lerp toward the block by t, and its patchy fog tag is used if none is set yet |

"Cluster is in this fog" = `structure_cluster_in_planar_fog(cluster, tag)` `M 0x4C30C0`: designator ≠ −1, and the designator's palette entry (bit 7 clear: palette index; bit 7 set: `fog planes[designator & 0x7F].scenario planar fog index`) names the same tag. The same test sets visibility flag **`0x400`** on a cluster's sections `[read: M 0x579930, 0x579E10]`, which closes round 1's inferred meaning of that bit.

### 2.3 The per-geometry `fog_planar` pass `[tag]` `[read]`

Source: `shaders\shader_passes\fog\fog_planar.shader_pass`; pixel `rasterizer\pixel_shaders_dx9\shaders_shader_passes_fog_fog_planar_{0,1,2,3}.psh`; vertex `rasterizer\vertex_shaders_dx9\fog_planar.vertex_shader`. The vertex shader tag carries `geometry classifications dx9` and `dx11`; the dx11 code differs only in declarations.

Vertex shader, world classification `[tag]`: `oT0.x = P·c12`, `oT0.y = P·c16`, `oT1.x = P·c14`, `oT1.y = P·c13` (P = position, w = 1).

Vertex constants c12–c17, set once per window by `rasterizer_fog_set_vertex_constants` `M 0x934BA0` (which also runs the patchy update); F = camera forward, E = camera position:

| Register | Value | Meaning of P·c |
|---|---|---|
| c12 | (F/(max₁−min₁), −(min₁ + E·F)/(max₁−min₁)) | atmospheric coordinate |
| c16 | same with secondary min/max | secondary coordinate |
| c14 | (F/Dmax, −(planar min distance + E·F)/Dmax), Dmax = planar max distance | planar distance coordinate |
| c13 | (−N/Hmax, d/Hmax), plane (N, d), Hmax = planar max depth | depth below the plane / max depth |
| c15 | (clamp01(−eye distance / Hmax), 0, atmospheric max density, planar max density) | not used by the world classification |
| c17 | (secondary max density, 0, 0, 0) | not used by the world classification |

Textures: stage 0 = gradients image 0 at `oT0` (rgb = S(atmospheric), a = S(secondary)); stage 1 = gradients image 1 at `oT1` (rgb = S(distance) = Pf2, a ≈ S(distance)·S(depth) = Pf1).

Pixel constants, by extern. The values are `[read: rasterizer_get_color_extern M 0x951B00, rasterizer_get_value_extern M 0x9525F0]`; which runtime case carries which tag name is `[inferred]` by matching each value against the meaning the pass listing's own comments give (e.g. `fog_secondary_max_density*(1 - a)`). The table that maps tag extern to runtime case was not read.

| Extern (`shader_pass` name) | Value |
|---|---|
| `FOG atmospheric color` / `color adj` | colour₁ / colour₁ × density₁ |
| `FOG secondary color` / `color adj` | colour₂ / colour₂ × density₂ |
| `FOG sky color` / `color adj` | sky fog source colour (+76) / × sky density (+88) |
| `FOG planar color` / `color adj` | planar colour / × planar max density |
| `FOG atmospheric max density`, `FOG secondary max density`, `FOG planar max density`, `FOG sky density` | +40, +64, +172, +88 |
| `FOG atmospheric-planar blend` b / `adj` / `adj inv` | b / b × density₁ / (1 − b) × planar max density |
| `FOG atmospheric-secondary blend` a / `adj` / `adj inv` | a / a × density₁ / (1 − a) × density₂ |
| `FOG planar eye density` e / `adj` / `adj inv` | e / e × planar max density / (1 − e) × planar max density |

Implementation 0's header binds: `C1.rgb` atmospheric color adj, `C1.a` a-adj-inv, `C2.rgb` secondary color adj, `C2.a` a-adj, `C3.a` density₁, `C4.a` density₂, `C5.a` e-adj-inv, `C6.a` e-adj, `C7.rgb` planar colour, `C7.a` b. The `.psh` files are the text to translate; the combine is the one round 1 quoted.

### 2.4 Patchy fog: fields, sources, draw

| Item | Finding |
|---|---|
| Tag `patchy_fog` (88 bytes) `[tag]` | `flags` +0 (`separate layer depths`, `sort behind transparents`); `rotation multiplier` +4; `strafing multiplier` +8; `zoom multiplier` +12; `noise map scale` +16; `noise map` +20 (index +32); `noise vertical scale forward` +36; `noise vertical scale up` +40; `noise opacity scale up` +44; `animation period` +48; `wind velocity` +52/+56; `wind period` +60/+64; `wind acceleration weight` +68; `wind perpendicular weight` +72; `wind constant velocity` +76/+80/+84 |
| Per-view values (`render_fog`) | tag +108; colour +112; density bounds +136/+140; distance bounds (near/far) +144/+148; `sort behind transparents` +152. From the fog palette entry, the sky's `patchy fog[0]` (colour +0, density +24/+28, distance +32/+36, tag index +84), or the planar tag's block (§2.2) |
| Drawn when | tag set and density upper > 0 `[read: rasterizer_patchy_fog_draw M 0x934AD0]` |
| Pass 1 | shader 6 or 7 into target 19 (`target_active_camo`, half back-buffer size, R8G8B8A8). The quad covers only clip x ∈ [−1, 0], y ∈ [0, 1], i.e. the top-left quarter of that target |
| Pass 2 | shader 1 or 3 over the frame; reads target 19 at (half-texel UV × 0.5), linear, so the noise is upsampled from a quarter-size image |
| Stage | round 1 step 17 or 24 by `sort behind transparents` |
| Kit `[tag]` | at least 10 `.patchy_fog` tags under `scenarios\skies\…` and `scenarios\multi\…`. The one inspected (`scenarios\multi\needle\water`) names its own noise map (`scenarios\bitmaps\solo\earthcity\nm\bridge_fog`), period 60 s, noise map scale 2. A `rasterizer\patchy_fog.bitmap` (5 × 64×64 x8r8g8b8) also ships; no user of it was looked for. |

### 2.5 Patchy fog animation `[read: rasterizer_patchy_fog_update M 0x9353F0, rasterizer_patchy_fog_update_wind M 0x936390, texcoord callback M 0x9360D0]`

State per player window (136 bytes, `M 0x1C54D2C`): previous camera matrix, base layer index (0–3), rotation angle, base z fraction, last time, four UV offsets, wind state. `time` = the window's time in seconds (`M 0x1B9C870`).

1. `k = cos(camera_forward.z × π)·0.5 + 0.5` (1 looking level, 0 straight up or down). `vscale = lerp(noise vertical scale up, noise vertical scale forward, k)`; `oscale = lerp(noise opacity scale up, 1, k)`.
2. First use: each offset = two random reals in [0, 1); remember the camera.
3. Wind (only if `wind velocity` upper > 0): direction = normalise(lerp(direction, target direction, `wind acceleration weight`)); speed = lerp(speed, target speed, same weight); when the current period has elapsed, pick a new target direction, a target speed in `wind velocity`, and a period in `wind period`. Wind vector = speed × direction (z = 0). The new target direction mixes the current direction and its perpendicular by a random power; the exponent operand was lost by the decompiler, so the exact use of `wind perpendicular weight` is **not settled**.
4. `R = camera_now × W × inverse(camera_previous)`, where W is a global matrix (taken to be identity `[inferred]`) with its translation set to `(wind constant velocity × 30 + wind) × dt`; store the camera.
5. Stop if far ≤ near. `spacing = (far − near)/4`.
6. `angle += atan2(R·x̂) × rotation multiplier`; (c, s) = (cos, sin) of angle.
7. `zf = base_z_fraction − zoom multiplier × R.translation.z / spacing`; its integer part moves the base layer index (mod 4) and re-randomises the offset of the layer that wrapped; the fraction is kept.
8. Frame for layer i: period ≤ 0 → frame = i mod count, t = 0. Else `x = count × phase[i] + time/period`, phase = (0, 0.7135, 0.3422, 0.5798) (`M 0xD80880`); frame = floor(x) mod count; t = clamp01(frac(x)). count = images in the noise map.
9. For n = 0..3, layer = (n + base) mod 4: `z = near + (n + zf)·spacing`; `zn = (z − near)/(far − near)`; `opacity = (1 − |2zn − 1|³)² × oscale`; `p = R·(0, 0, −z)`;
   `offset.x −= (p.y·s·vscale + p.x·c) × 0.5 × K × strafing multiplier`, `offset.y −= (p.y·c·vscale − p.x·s) × 0.5 × K × strafing multiplier`, with `K = z_near / (max(far, 1e-4) × frustum_right) × noise map scale × 0.5 × 35`.
   `layers[layer] = (clamp01((1−t)²·opacity), clamp01(2t(1−t)·opacity), clamp01(t²·opacity), clamp01(zn))`; with period 0: `(0, clamp01(opacity), 0, clamp01(zn))`.
   `m = noise map scale × z / max(far, 1e-4)`; `row0 = (0.5c·m, 0.5s·m·aspect, 0, offset.x)`; `row1 = (−0.5s·m, 0.5c·m·aspect, 0, offset.y)`; aspect = frustum height / width.
10. Layer pass UV for stage i, with X = 2c.x − 1, Y = 1 − 2c.y: `u = X·row0.x + Y·row0.y·vscale + row0.w`, `v = X·row1.x + Y·row1.y·vscale + row1.w`. Stage i binds noise map image `frame[i]`.

So each noise image carries three sub-frames in its R, G, B channels, blended quadratically over one period; shader 6 unions the four layers, shader 7 keeps them separate for the per-layer depth test in shader 3. `frustum_right` and the aspect inputs are four window globals at `M 0x1B9C9E8..F4` whose names are `[inferred]` from use.

---

## 3. Bloom and gamma

### 3.1 Defaults `[read: rasterizer_bloom_get_default_parameters M 0x90C570, rasterizer_bloom_globals_initialize M 0x90C730, rasterizer_postprocess_scene M 0x90CCA0]`

- The "two-point table" is a 52-byte game-state record (`M 0x1B049B0`): a flag byte and two sets of {time bounds, amount bounds, brightness bounds}. Initialisation zeroes it and sets the end values to 0.5. No other code writes the bounds (only the flag byte, `M 0x90C720`), so the result is constant: **amount = 0.5, brightness = 0.5** (0, 0 only at time exactly 0).
- `threshold = 0.9` (`M 0xEB9EFC`). The modifier through `M 0x1B9CB84` never applies: that pointer has no writer.
- `b = clamp01((brightness + 1) × amount × 0.5)` = **0.375**.
- Override (fog palette entry or sky `amount / threshold / brightness`, cluster-weighted, `render_fog` +224..+232): if amount o > 0, `threshold = lerp(0.9, override threshold, o)`, `b = lerp(0.375, override brightness, o)`.
- Call: `rasterizer_bloom_postprocess(blur 3.992, threshold, b, box 0.25, max 0.0, 1, scene_type == 6)`.

### 3.2 The chain `[read: rasterizer_bloom_postprocess M 0x9379C0, rasterizer_blur_target M 0x938F30, rasterizer_copy_to_target M 0x90C150, rasterizer_targets_allocate M 0x9464F0]`

The bloom shaders are **six more embedded `ps_5_0` blobs** (table `M 0xEBC81C`, sizes `M 0xD852C0`, source file `rasterizer_dx11_porn_dof.cpp`); there is no kit source for the MCC bloom chain. Vertex side: `screen_1_stage`.

| Step | Target (size; A = back-buffer width/height) | Shader | What it does |
|---|---|---|---|
| 1 threshold | 5 `bloom_downsampled` (480·A × 480) | blob 2 `0xD83A58` | source = target 39 (resolved scene), linear, clamp. 4 taps at `uv ± o`, `o = (⌊W/w₇⌋·0.25/W, ⌊H/h₇⌋·0.25/H)` (W, H scene size; w₇, h₇ target 7 size). `avg` = mean; `out.rgb = saturate((avg.rgb − threshold)·4) + avg.rgb·avg.a·c0.x·c0.y`; `out.a = 2·avg.a·c0.z·c0.x` |
| 2 copy | 6 (240·A × 240) | screen-effect blob 1 (plain copy), linear | downsample |
| 3 copy | 7 `bloom_primary` (120·A × 120) | same | downsample |
| 4 blur | 7 ↔ 8, four passes (i = 0..3 < 3.992), result in 7 | blob 0 `0xD83010` (4-tap) | per pass: taps at (±0.5·s/w, ±0.5·s/h); `rgb = mean`; `a = 1.4 × mean(a)` (0.5 × 0.7 per tap); s starts at 1 and × 1.25 per pass (1 + box) |
| 5 composite | 39 (the scene) | blob 3 `0xD84128` | `out.rgb = 2·(blur.rgb·b + blur.a·c0.w·c1.x)`; blend `SRCBLEND = INVDESTCOLOR`, `DESTBLEND = ONE`: `dst + src·(1 − dst)` |

- Constants: step 1 `c0 = (F, 0.0, 0.125, threshold)`; step 5 `c0 = (b, b, b, 1.0)`, `c1.x = F`. F = 1 only if render layer 17 "selfibloomination" began this scene (`byte_1B9D36D`, set in `render_layer_begin` case 17). With F = 1 the framebuffer **alpha** left by that layer becomes a grey bloom term: bloom alpha = 0.25 × mean alpha at step 1, × 1.4 per blur pass, added at step 5. `c0.y` is 0.0 in the image, so the `avg.rgb·avg.a` term is off.
- Blur mode `M 0x1B9B7A4` = 1 (4-tap) at every quality level; mode 2 would use the 16-tap Gaussian blob 1 (σ = 1 tap, 4×4, normalised). The `max` argument is unused in mode 1.
- When the scene type is 6, `DESTBLEND = ZERO` (bloom only).
- Blob 4 (`0xD84628`) has no user; blob 5 is depth of field.
- Whether the previewer's `h2/bloom.rs` matches this chain was not checked.

### 3.3 Gamma `[read: rasterizer_gamma_brightness_pass M 0x944AC0; blob gamma_bright 0xD86BE0, index 3 of table M 0xEBC834]`

- Shader: `out.rgb = pow(in.rgb, c0.x) + c0.y`, `out.a = in.a`.
- `c0.x = display_gamma + (gamma − 1)`; `c0.y = display_brightness`.
- `gamma` default **1.0** (`M 0x926730`; setter `M 0x926840`); with the override, `gamma = lerp(1.0, override gamma power, clamp01(amount))` when amount > 0 and there is a single full-size window; gamma < 0.1 → 1.0.
- `display_gamma` and `display_brightness` are the user's video settings: gamma ∈ {1.0, 0.833, 0.769, 0.714, 0.625, 0.556, 0.5, 0.455, 0.417, 0.385, 0.357} (`M 0x911600`), brightness ∈ {−0.15 … +0.3 in steps of 0.05} (`M 0x911510`). Their start-up value (`M 0x91C470`) was not read; a preview should use (1, 0).

### 3.4 Rasterizer targets `[read: M 0x9464F0, 0x945DD0, 0x90E580; names table M 0xEBC880]`

Format is R8G8B8A8_UNORM unless noted. `Q` = 1024 / 512 / 256 by the quality setting (`render_set_quality` `M 0x69DE90`: argument 0 / 1 / 2; argument 2 also turns object shadows off).

| # | Name | Size |
|---|---|---|
| 1 | target_t (texaccum) | back buffer |
| 3 | target_z | back buffer, B8G8R8A8 |
| 5 / 6 / 7, 8 | bloom_downsampled / downsampled2 / primary, secondary | 480·A×480 / 240·A×240 / 120·A×120 |
| 9 | shadow_buffer | Q × Q, **R32_FLOAT** |
| 10, 11, 12 | shadow, shadow_scratch1/2 | Q/4 × Q/4 |
| 13 | shadow_alias_swizzled | Q/2 × Q/2, 3 mips |
| 19 | active_camo (also patchy fog layers) | back buffer / 2 |
| 21, 22 | water_reflection, water_refraction | Q × Q/2 |
| 23 | particle_distortion | back buffer / 2 |
| 25, 26 | convolution_scratch1/2 | (480 or 240)·A × (480 or 240) |
| 39 | resolved | the scene after resolve |

Clear flags of `rasterizer_clear_target` `M 0x90B350` (round 1 item 14): 0x1 colour (all channels); 0x2 / 0x4 / 0x8 / 0x10 = one channel each, R / G / B / A, by a masked fullscreen quad; 0x20 depth; 0x40 stencil. So layers 6 and 17 clear only **alpha**.

---

## 4. Sky

### 4.1 Negative `movement scale` `[read]` `[tag]`

- The field has exactly two readers: `sky_block_postprocess` `M 0x547340` (`fixed in worldspace` → 0; else `== 0.0` → 1.0) and `render_sky_build_matrices` `M 0x6BC990` (root translation = camera position × field). **No clamp, no abs, no sign test.** Method: every caller of `scenario_get_sky_definition` (7 functions) and every `tag_get('sky ')` site (5 functions) was scanned for the offset.
- So a negative value is used as written. The sky origin relative to the camera is `camera × (scale − 1)`: 1 → centred on the camera, 0 → fixed at the world origin, **−1 → twice the parallax of a world-fixed sky**, in the direction a fixed sky moves.
- `[tag]` Census of all 73 `.sky` files in the kit (round 1 reported 28 of 50; its selection is not recorded): −1 on 44, 0 on 21, 1 on 2, 0.9 on 2, −0.05 on 2, 0.95 on 1, −2 on 1. Seven of the −1 skies and two of the 0 skies also have `fixed in worldspace`, which zeroes the field, leaving 37 skies that run with −1. That the values are deliberate (more parallax makes the dome feel nearer) is my reading, not something the code shows.

### 4.2 Readers of the sky's fog, patchy fog and lights `[read]`

| Field | Reader | Rule |
|---|---|---|
| Which sky feeds a cluster's fog | `scenario_fog_cluster_get_sky` `M 0x584E30` | cluster `scenario sky index` (+120); if −1, the `scenario visible sky index` (+122) sky unless it has `fog only affects containing clusters`; else the BSP reference's `default sky` (+80) when its flag `default sky enabled` is set |
| `atmospheric fog[0]`, `secondary fog[0]`, `sky fog[0]` | `scenario_fog_accumulate_sky` `M 0x584600` → `scenario_fog_accumulate` `M 0x581120` | base terms, weighted by what the light cones left over: atmospheric and secondary by (atmospheric remaining × secondary remaining), sky fog by its own remaining |
| `lights[i].fog[0]`, `fog opposite[0]` (44 bytes) | same | **read at run time.** For each light: θ = angle between the light's direction (`direction vector` +0, or from `direction` +12 when zero; "opposite" is the reversed horizontal direction) and the view direction; `w = clamp01((θ − cone.upper)/(cone.lower − cone.upper))` when upper > lower; the block's colour, density and distances are accumulated into atmospheric, secondary and sky fog with weights `w × atmospheric / secondary / sky fog influence` (+32/+36/+40). Each accumulation with weight w multiplies that accumulator's "remaining" by (1 − w). |
| `patchy fog[0]` | `scenario_fog_gather_atmospheric` `M 0x581880` | §2.4 |
| `lights[i].lens flare`, `flags`, `global sky rotation` | `render_sky_submit_lens_flares` `M 0x6BCD90` | lens flares |
| `lights[i].radiosity`, `outdoor ambient color` | `object_lights_sky_radiosity` `M 0x8FEA40` | round 2 §2.4 |
| `shader functions` | `render_sky` `M 0x6BC5E0` | each value forced to 1.0 |
| `animation graph`, `animations`, `cubemap`, `indoor ambient color` | none found by the method above | |

That the direction passed to the accumulation is the camera's forward vector is `[inferred]` from round 1's signature of the top function.

---

## 5. Object lighting with no lightmap

### 5.1 What the record holds `[read: render_object_get_cached_state M 0x6B5000, datum_new M 0x4A2BB0 → M 0x4A2A00 → datum_initialize M 0x4A2A80, render_object_update_cached_lighting M 0x6B5300, object_lights_get_radiosity M 0x8FF190]`

- `datum_new` always runs `datum_initialize`, which is `memset(datum, 0, size)`. A render state is therefore **zeroed** at allocation, including reuse of a freed slot. Not stale.
- A new state then gets `render_lighting_default` in its lighting record (state +68), and its two 20-byte radiosity slots (current +28, newest sample +48) stay zero.
- Without lightmaps the sampler returns success without writing, the state is marked "has sample", the zero sample is copied to the current slot, and `object_lighting_from_radiosity` runs on it. The defaults are overwritten on the first update.
- Input to the mapping: incident vector (0, 0, 0) (accuracy a = 0), diffuse colour D = 0, lightmap colour L = 0.

Result with the tag path (round 2's formulas, a = 0, L = `Lightmap brightness offset`):

| Field | Value |
|---|---|
| primary colour | clamp(L, primary min, max) × f_primary(0) |
| secondary colour | clamp(L, primary min, max) × f_secondary(0) |
| ambient | clamp(L, ambient min, max) × f_ambient(luminance(L)) × 0.56 |
| primary direction | (−1, 0, 0): the exclusion helper maps a vector with no horizontal part to +x, then it is negated |
| secondary direction | (1, 0, 0) rotated about up by `z axis rotation` |
| shadow direction | (0, 0, −1) |
| accuracy | 0 |

With the shipped `globals\global_lighting_default.chocolate_mountain` `[tag]` (offset 0; primary and secondary clamps 0..1; ambient min 0.06; functions are linear: primary 0.57→0.62, secondary 0.55→0.50, ambient 1.0→0.3 over input 0→1): **primary = secondary = black, ambient = (0.0336, 0.0336, 0.0336)**. The arithmetic is mine from the tag bytes; let the previewer's function evaluator produce it. Its two elements cover every object type, so the hard-coded fallback never runs with this tag.

Objects in such a level also draw the lightmap layer with implementation 3 (round 2 §2.6). How that implementation consumes the record was not read.

### 5.2 The two fallback details `[read: object_lighting_from_radiosity M 0x8FC300, object_lighting_exclude_from_up M 0x8FFBF0]`

| Detail | Finding |
|---|---|
| Exclusion angle | The helper takes `cos()` of its argument directly. The tag path passes `exclusion angle from up × π/180` (`M 0x8FD077`). The fallback passes the constant **15.0 unconverted** (`M 0x8FC4D4`), i.e. 15 radians: cos = −0.7597. Since \|z\| > −0.76 always holds, z is forced to −0.7597 when z ≥ 0 and +0.7597 when z < 0, and the horizontal part is rescaled to length 0.6503. An engine slip; port as written. The secondary rotation (5.0) is converted to radians. |
| Ambient factor k | 1.18 when the object type is 0, 1 or 2 (biped, vehicle, weapon), else 0.75 (flag set at `M 0x8FC35E`, read at `M 0x8FC773`). |

---

## 6. Object shadows ("lightmap_shadows")

`[read: render_lightmap_shadow_object M 0x6BA7F0, render_lightmap_shadows_collect M 0x6B8BA0, render_shadow_tracker_update M 0x6DEE90, render_shadow_tracker_limit M 0x6DF410, render_layer_begin M 0x6C5790, rasterizer_shadow_target_blur M 0x938EE0, implementation selectors M 0x6BA410 / 0x6BA100]`

| Item | Finding |
|---|---|
| Kind | Not a depth-compared shadow map. The caster's **silhouette** is drawn into target 10 (`target_shadow`, Q/4 square: 256² at the top quality, RGBA8), blurred, and projected onto receivers. Layer 10 picks target 10 when the light is "lightmap" and not "self-shadowing"; the Q² R32F target 9 is for dynamic lights and self-shadowing. |
| Limit | Up to 32 casters collected per view; a per-window tracker keeps at most **4** at full strength (`render_shadow_tracker_limit(…, 4, 0.005)`); others fade in or out over frames. The collect stores the caster's projected size, taken to be the ordering key `[inferred]`. |
| Off when | quality setting 2 (low byte of `M 0x11EDDA0` cleared), or alpha × shadow opacity ≤ 0.09, or the object has a parent. |
| Light | A static fake light definition (`M 0xE9C8E0`): type `projective`, field of view 0.00556 as stored (effectively parallel), `falloff geometry` = directional, no gel. Per caster: position = object centre; direction = the object's shadow direction; `near width` = 2·R_lat; `falloff distance` = m + r; `cutoff distance` = m + 2r, with m = max(\|dir.x\|, \|dir.y\|), r and R_lat = bounding radius grown over child objects (`M 0x6BB2F0`). Flags: casts shadows, is lightmap. |
| Pass order | layer 10 "shadow buffer generate" → blur target 10 (two 4-tap passes via scratch 11, step scale 1 then 1.5) → layer 11 "shadow buffer apply", blend factor = caster alpha. Both layers draw collection 2, the shadow's own visibility collection (`render_scene_geometry(2, 10)`, `(2, 11)`). |
| Shader passes `[tag]` | `shaders\shader_passes\shadow\shadow_generate`, implementation **0** `_light_implementation_shadow_generate` (vertex `shadow_buffer_generation_lightmap`); `shadow_apply_combined`, implementation **4** `lightmap_non_self_shadowing` (vertex `shadow_buffer_application_lightmap`); 3 `lightmap` when self-shadowing. Pixel source: `shaders_shader_passes_shadow_shadow_generate_{0..3}.psh`, `…shadow_apply_combined_{0..6}.psh`. The two selectors also take per-section arguments that were not traced: generate returns 2 instead of 0 when its first argument is false, and apply returns 2 instead of 4 unless its second argument is true and its third false. |
| Texture externs | 8 `GLOBAL target shadow` = target 10; 13 `GLOBAL shadow buffer` = target 9. |
| Apply constants | nine vertex constants at c40..c48 (`rasterizer_shadow_apply_set_constants` `M 0x9487F0`): depth normalisation along the light, target size, the sample offsets (0.5 ± 0.325)/Q, a fade plane, falloff range, two projection rows from `M 0x946960`. Not reduced to formulas. |
| Creatures | a blob quad instead (`M 0x6BC220`): bitmap = globals rasterizer data +108, blend ZERO / INVSRCALPHA, depth test on, no depth write. |

---

## 7. Scenery lightmapping policy; bucket "loaded"

### 7.1 Placement `Lightmapping policy` (+78)

- **No reader in the game.** Two scans of `M`: all 62 functions that fetch a 96-byte block element (only unrelated byte reads in the sound code), and all 51 callers of the placement accessors.
- **The reader is the lightmapper** `[read: T 0x4E062C (tool\lightmaps\lightmap_datum.cpp), called from the lightmap job T 0x4F7A2D]`. With p = placement policy (0 `Tag Default`, 1 `Dynamic`, 2 `Per-Vertex`) and t = scenery tag `lightmapping policy` (+260: 0 `Per-Vertex`, 1 `Per-Pixel (not implemented)`, 2 `Dynamic`):
  - per-vertex = (p == 2) or (p == 0 and t ≤ 1)
  - dynamic = (p == 1) or (p == 0 and t == 2)
  - a placement with non-zero `valid multiplayer games` (+94) is forced dynamic.
- The outcome is baked: a per-vertex scenery gets a `scenery object info` entry and bucket refs in the lightmap tag. At run time the game needs only the tag's policy ≠ Dynamic and a matching entry (round 2 §2.6). A previewer follows the lightmap tag.

### 7.2 What makes a bucket usable `[read]`

| Question | Answer |
|---|---|
| The "bucket loaded" test | `geometry_block_is_loaded` `M 0x528A60` calls `M 0x914510`, which in this build **returns 1 unconditionally**. Never false. |
| Who fills bucket `cache data` | `structure_lightmap_bucket_build_vertex_buffers` `M 0x540CC0`: when `cache data` is not built, makes one element with two vertex buffers. Bucket flag bit 0 → buffer 0, declaration 47, float3 incident direction from raw vertex +12, each component clamped to [−1, 1]. Bit 1 → buffer 1, declaration 46, bytes (r, g, b, 0) = colour × 255 from raw vertex +0. Then frees `raw vertices`. |
| When | Its only caller is `M 0x5410F0`, the lightmap group's second proc (group record `M 0xE64D38`, slot +0x1C), which also builds the vertex buffers of the lightmap's cluster and instance sections. Seven groups have this slot (`sbsp`, `mode`, `bitm`, `snd!`, `jmad`, `ltmp`, `weat`). For `sbsp` the calls to `geometry_section_build_vertex_buffers` sit beside that proc (`M 0x4BFFEB`, `0x4C0120`; proc `0x4C0070`), and structure vertex buffers plainly exist when the game runs from loose tags. That the slot runs at tag load is therefore `[inferred]`; its caller was not located. |
| The group's first proc (`M 0x541290`) | prepares geometry blocks (a no-op without a cache writer in the game) and projects the lighting environments to SH. |

Answer: yes, the tag build fills bucket `cache data` from `raw vertices` at load, with one inferred link. A previewer reads `raw vertices`: incident direction at +12, colour at +0.

---

## 8. Decals

### 8.1 From scenario decal to runtime decal `[read: structure_runtime_decals_update_for_pvs M 0x5F8E20, decal_new M 0x573250]`

`decal_new(palette tag, position, direction, scale 1.0, deterministic = true, sequence −1, …)`:
- direction = unit vector from (yaw × π/127, pitch × π/254);
- the random seed is set from the position's three float bit patterns XOR `0xDEADC0DE`, so a placed decal looks the same every time;
- a ray from `position − 0.01·dir` along `dir` (1 wu); the position was already moved 0.1 wu back at BSP load;
- hit on structure → built on the structure collision BSP; hit on an instance → transformed into instance space and built on that definition's collision BSP. The "also splat nearby instances and six axis directions" branch is skipped for deterministic decals.

### 8.2 Placement `[read: decal_compute_placement M 0x574FB0]`

| Step | Rule (decal tag fields) |
|---|---|
| Chain | repeats for `next decal in chain` (+8) until none (`decal_new_on_bsp` `M 0x574D30`) |
| Overlap rejection | if `max overlapping count` (+6) ≠ 0: among the last 24 decals, count those of the same tag whose spheres overlap within `radius.upper × radius overlap rejection (0 → 1) + their radius`; count ≥ max → not created |
| Normal | the hit surface normal |
| Rotation | flag `no random rotation` and the direction opposes the normal → aligned to the direction projected on the surface (with `SAPIEN- snap to axis`, snapped to one of 8 directions); otherwise a random angle in [0, 2π) about the normal |
| Sequence | bitmap (+144) has sequences → the given one, else `SAPIEN- incremental counter` cycles a per-tag counter, else random |
| Radius | r = lerp(`radius.lower` +24, `radius.upper` +28, random) × scale |
| Extents | sprite bitmap (type 3): from the sprite. Otherwise a quad of half-size r × (r·aspect), aspect = 1, or bitmap height/width with `preserve aspect`; UVs 0..1 |
| Colour | lerp(`color lower bounds` +36, `color upper bounds` +48, random), honouring `interpolate color in hsv` / `...more colors` |
| Lifetime, decay | lerp of `lifetime` (+60/+64) and `decay time` (+68/+72) by random |

### 8.3 Projection, clipping, vertices `[read: decal_clip_to_surfaces M 0x573F50, decal_build_vertices M 0x576310]`

- Flood over adjacent **collision BSP surfaces** from the hit surface (queue of 1,024), clipping each surface polygon to the decal rectangle (`M 0x571E70`, not reduced).
- Per-type constants (`M 0xC64DF8`, 16 bytes each): `scratch`, `splatter`, `burn` = (40°, 110°, 1.5, wrap on); `painted sign` = (10°, 10°, 1.5, wrap off). The first angle bounds how far a neighbouring surface's normal may deviate when surfaces are merged; the exact tests were not reduced.
- Vertices: 16 bytes = position float3 + UV as two int16 (value × 32768). Polygons are fanned into quads of 6 vertices. Positions are pushed 1/256 wu (`M 0xEB9DB4`) along the surface direction when the clipped patch is under 0.5 wu on every axis.
- Lightmap: none. `lightmap_color_at_collision` returns 0 on every path (round 2); decals are lit only by what is already in the frame.

### 8.4 Drawing `[read: rasterizer_decals_begin M 0x92EE30, rasterizer_decals_draw M 0x92F4D0]`

Per visible cluster, per decal layer (round 1 steps 6, 10, 12). Vertex shader = global vertex shader 3, `rasterizer\vertex_shaders_dx9\decal.vertex_shader` `[tag]`; vertex constant c202 = decal colour (rgba/255), c203 = 0. Pixel shaders are five embedded blobs (table `M 0xEBC4FC` → array `M 0x1C53A60`). Common state: bitmap linear with mips, clamp; colour write **RGB only**; cull CCW; depth test `LESSEQUAL`, no depth write; depth bias −1e-4.

With t = bitmap sample, v = vertex colour, α = t.a·v.a:

| Layer (`decal.layer`) | Blob | Output | Blend |
|---|---|---|---|
| 0, 1 lit alpha-blend (prelight) | `0xD76C30` | rgb = t.rgb·v.rgb·α; a = α | ONE, INVSRCALPHA |
| 2 double multiply | `0xD77398`, k = 0.5 | rgb = t.rgb·α + max(1 − α, 0)·k; a = 0 | DESTCOLOR, SRCCOLOR (2·src·dst) |
| 3 multiply | `0xD77398`, k = 1.0 | same | DESTCOLOR, ZERO |
| 4 max | `0xD76FF0` | rgb = t.rgb·v.rgb; a = 0 | ONE, ONE, BLENDOP MAX |
| 5 add | `0xD76620` | rgb = t.rgb·v.rgb·α; a = (1 − t.a)·v.a·COLOR1.z | ONE, INVSRCALPHA |
| 6 error | `0xD76A68` | (0, 0, 1, 0) | none; no depth test |

The neutral value of the two multiply layers is the constant k, which is why transparent texels leave the frame unchanged.

---

## 9. Water

`[read: render_water M 0x6B77A0, render_water_update_mesh M 0x6B84F0, render_water_set_constants M 0x6B8060 (disassembly; Hex-Rays fails on it)]` `[tag: global_water_definitions_block, 188 bytes]`

| Offset | Field | Use |
|---|---|---|
| +0 | `shader` | the pass (below) |
| +16 | `section` | the mesh; vertex buffers built on first draw |
| +68 | `sun spot color` | vertex constant c25 |
| +80, +92 | `reflection tint`, `refraction tint` | **not read** by any of the three functions |
| +104 | `horizon color` | clear colour of the reflection target; pixel constant c3 |
| +116 | `sun specular power` | **not read** |
| +120, +124, +128 | `reflection bump scale`, `refraction bump scale`, `fresnel scale` | pixel constants c0, c1 (negated), c2 |
| +132, +136 | `sun dir heading`, `pitch` | vertex constant c23, the sun direction packed as 0.5 + 0.5·component |
| +140, +144 | `fov`, `aspect` | 0 fov = no water; angular extent of the mesh |
| +148 | `height` | the water plane; the mirror plane |
| +152, +176, +180 | `farz`, `fog near`, `fog far` | c24: near′ = fog near / farz × z_far, far′ likewise; a linear fog ramp between them |
| +156 | `rotate_offset` | added to the camera heading for the bump rotation |
| +160, +168 | `center`, `extents` | c22: UV placement, 1/extents |
| +184 | `dynamic_height_bias` | plane z = height − d × bias |

- **The mesh follows the camera.** d = max(1e-4, \|camera z − height\|); the section is placed by a matrix built from the camera heading, scaled by 1.5·d (and widened when the view's field of view exceeds the definition's `fov × aspect`). It is a view-projected grid, not world-fixed geometry.
- **Pass**: the shader's template, level of detail for the platform, render layer 3 (`lightmap (indirect)`), pass 0, implementation 0, drawn as an indexed triangle list of part 0 with an all-zero lighting record. Source: the pass's `.psh` (`shaders_shader_passes_water_*_0.psh`, 13 files) and its vertex shader (`water`, `water_static`, `water_pool`, `water_pool_static`, `water_edge_blend`) `[tag]`.
- **Refraction** (extern 20 required): once per scene, the current frame is copied with linear filtering into target 22 (Q × Q/2).
- **Reflection** (extern 19 required): target 21 cleared to `horizon color`; the camera is mirrored about z = `height`; **only `render_sky()` is drawn**; then the main view is restored. No structure, no objects.
- **Bump animation inputs**: pixel constants c0..c2 are a 2×2 rotation by (camera heading + `rotate_offset`) times the three scales. It is not time-driven here (round 1 said "time-rotated"). Any scrolling comes from the shader's own animated parameters.
- Mip bias on stage 0 = log₂(viewport height / 480) + a global (`M 0x12335DC`, writer not found).
- After the draw, the alpha channel is cleared when requested (flag 0x10). Layer 6 "water alpha masks" and the `disable water` flag are as round 1.
- Not reduced: the first vertex constant (c21), the full mesh matrix.

---

## 10. `tool`, Sapien, and scenario resources

| Question | Answer |
|---|---|
| Does the cache build treat resources as authoritative? | **Yes, same code path as the game** `[read T]`. `build_cache_file` (`T 0x6D3630`) peeks the scenario with `tag_load('scnr', path, 0x44)`, then loads the map through `main_game_load_map` (`T 0x514610`) → `scenario_load` (`T 0x6C5920`) → `tag_load('scnr', name, 0)` → `scenario_postprocess(tag, for_editing = 0)` (`T 0x6B08D0`, the `scnr` group proc) → resources merge (`T 0x6B85B0` → `T 0x6B85D0`, with the same two messages as the game's function). The merge body was not re-reduced; it has the same strings and call structure. |
| The lightmapper | Same path (`T 0x4F8D02` → `main_game_load_map`). |
| Other tool loads | `tag_load('scnr', …, 7)` at `T 0x465539` (for editing: no merge). |
| Does tool split or strip? | Tool has no "Saving resource" string; no split-save was found in it. |
| Does a Sapien save strip inline blocks? | **No** `[read S]`. Save (`S 0x44DF90`) = resources save (`S 0x4943C7`: split each type with `S 0x5ED850`, then `S 0x5EE3D0` saves each resource tag and zeroes the lent blocks **in the resource tag** before unloading it), then the scenario itself is saved (`S 0x44E282` → `S 0x56BB50`; that `0x56BB50` is the generic tag save is `[inferred]` from its two uses, its body was not read). The scenario group has no save proc (record `S 0xF19860`, slot +24 = 0). The scenario keeps its blocks in memory, so they are written inline as well. |

So a scenario saved by Sapien carries both copies, and they agree at save time. A scenario whose inline block is empty while its resource is populated (round 1's 03a decals) got that way by another route `[inferred]`. The previewer rule from round 2 stands: reference set → read the resource tag; reference NONE → inline.

---

## 11. Small ones

| Item | Finding |
|---|---|
| Detail objects | **Not drawn in MCC.** `structure_bsp_postprocess` `M 0x4C0210` validates `sbsp.detail objects[0]` (sets a "valid" bit when the scenario has a `detail object collection palette` and the cells / instances / counts are present; otherwise empties them) and calls `M 0x5479A0`. No renderer: the script globals `rasterizer_detail_objects` (`M 0xEB9D70`), its offset multiplier and `debug_detail_objects` have **zero code references**, and no rasterizer source path for detail objects is referenced by code. |
| Wind | `wind_get_velocity(point, out, flags, weather palette index)` `M 0x4BB5C0`: zero unless that `sbsp.weather palette` entry's wind is active; else base vector × (1 − `local variation weight`) + noise(point, time × `local variation rate`) × magnitude × weight / 3, optionally × (1 − `damping`). Only caller: `point_physics_update`. It exists only where a weather palette entry has a `wind` tag. |
| Cloth | `cloth_update_wind` `M 0x8E3A40` uses its own random direction; it does not read the scenario wind. |
| Antennas | `antenna_update_points` exists; its wind input was not read. The only caller of the scenario wind is point physics. |
| Flocks | At BSP activation (`flocks_initialize_for_new_structure_bsp` `M 0xA32AC0`) each `scenario.flocks` element (148 bytes) whose `bsp` (+0) is the active BSP and whose `creature` (+48) is set gets a flock record with **zero boids**, active unless `flock initially stopped`. Boids are produced over time (`production frequency` +36, `boid count` +64); the update was not read. A level at rest shows none. |
| Light fixture colour / intensity / angles | Object +472..+492 are written by `light_fixture_place`. That function is the **only** one in the game that fetches an object as a light fixture (type mask 0x200), so no typed reader exists. A reader through an untyped object pointer is not excluded. |

---

## 12. Other open items closed in passing

| Item | Status |
|---|---|
| Round 1 #2, round 2 #11 — bucket `cache data` | Closed with one inferred link, §7.2. |
| Round 1 #5 — gradient externs | Closed, §1.6. |
| Round 1 #6 — planar fog plane selection, the `0x400` bit | Closed, §2.1–2.2. |
| Round 1 #7 — patchy fog animation | Closed except the wind retarget detail, §2.5. |
| Round 1 #8 — default bloom | Closed, §3.1. |
| Round 1 #9 — depth write side | Closed, §1.5. |
| Round 1 #10 — sky `movement scale` −1 | Closed: used as written, §4.1. |
| Round 1 #14 — clear flags | Closed, §3.4. |
| Round 1 #16, round 2 #5 — lightmap shadows | Closed to the level of §6. |
| Round 2 #1 — record without lightmaps | Closed, §5.1. |
| Round 2 #2 — tool merge, Sapien strip | Closed, §10. |
| Round 2 #3 — placement `Lightmapping policy` | Closed, §7.1. |
| Round 2 #6 — second caller of the fake-lightprobe build | It is entry 0x51E10B of a 26-proc table run by `M 0x51E0F0`. Which event runs the table was not read. |
| Round 2 #7 — light fixture fields | §11: no typed reader. |
| Round 2 #9 — flocks, wind, detail objects | §11. Light volumes (`rasterizer_light_volumes.cpp`) not read. |
| Round 2 #13 — who calls the structure-object create / sync | `structure_bsp_postprocess` (`M 0x4C0599`) → `M 0x546360` → `M 0x543DD0` → sync `M 0x546670`, create `M 0x544370`. It is the **sbsp** postprocess, not the scenario's. |
| Embedded shaders | 113 DXBC blobs, 51 unique, appendix A. Besides the fog nine, bloom, gamma and decals have **no kit source**. |
| Texture extern → target | 3 texaccum = target 1; 5 framebuffer = current target; 6 target z = 3; 8 target shadow = 10; 13 shadow buffer = 9; 14 / 15 gradients image 0 / 1; 19 / 20 water reflection / refraction = 21 / 22 `[read: M 0x917510]`. |

## 13. Still open

| # | Question | State |
|---|---|---|
| 1 | Patchy fog wind retarget: the exponent of the random power and where `wind perpendicular weight` enters. | Operands lost by the decompiler at `M 0x936390`; needs the disassembly around its `pow` call. |
| 2 | Decal surface-acceptance tests (`M 0x571E70`), sprite extents (`M 0x5773E0`), `maximum sprite extent`. | Constants per type known; rule unread. |
| 3 | Caller of tag-group slot +0x1C. | Not located; §7.2 rests on it. |
| 4 | Shadow projection matrices (`M 0x946960`), the meaning of c40..c48, the tracker's ordering key. | Call sites and writes only. |
| 5 | Water: vertex constant c21, the mesh matrix in full, the mip-bias global's writer. | Partly reduced. |
| 6 | How lightmap implementation 3 ("default lighting") uses the object record. | Not read. |
| 7 | Start-up value of the gamma / brightness constant (`M 0x91C470`). | Not read. |
| 8 | LOD distance scale `M 0x11EDB4C` (round 2 #12). | Three readers, no direct writer; set by a struct copy. |
| 9 | `invert planar fog priorities`; fog plane `flags` and `priority`. | No reader in the two fog functions; wider search not made. |
| 10 | Any kit level with palettised lightmaps (round 1 #12). | Not done. |
| 11 | Vertex constants c[6] and c[5].w of the lightmap vertex shaders (round 1 #4); lightmap mode 4 (round 1 #13). | Not done. |
| 12 | Object-on-object lighting sample (round 2 #4); Sapien's decal display and decorator relight (round 2 #10). | Not done. |
| 13 | Flock boid production; antenna wind; light volumes. | Not read. |
| 14 | Effect of the 8-bit depth digits on fog (§1.5). | Inferred, not measured. |
| 15 | Whether `h2/bloom.rs` matches §3.2. | Not checked. |

---

## Appendix A: embedded pixel shader tables in `M`

All `ps_5_0`. Extracted to `r3-h2/dxbc/` with a listing beside each unique blob.

| Table | Count | Contents (constant names from reflection) | Used by |
|---|---|---|---|
| `0xEBC55C` | 9 | fog, §1 | `rasterizer_fog_set_pixel_shader` |
| `0xEBC81C` | 6 | 4-tap `filter_kernel[4]`; 16-tap `filter_kernel[16]`; threshold (`constants`, `tex_size`); composite (`brightness`, `bloom_alpha_flag`); unused (`constants`, `brightness`, `bloom_alpha`); depth of field (`focus_struct`, …) | bloom, shadow-target blur |
| `0xEBC834` | 6 | tint / darken / min-max-invert (`constant_color`, `clight_darken`, `cmin_max_invert`, `ctint`); copy; `fade`; `gamma_bright`; two 2-instruction shaders | `rasterizer_screen_effect_set_pixel_shader` `M 0x940ED0`. Index 1 = copy and 3 = gamma agree with their users; the creation loop was not read. |
| `0xEBC4FC` | 5 | decals, §8.4 | `rasterizer_decals_begin` |
| `0xEBC7FC` | 4 | three single-texture shaders and `color_multiply` with two textures | not traced |
| `0xEBC280` | 4 | `tint_color_0`; a three-texture `tint0..2` / `blend_flags0..2` shader; `nonlinear` / `basicblend` / `muladd` | not traced (HUD-like) |
| `0xEB9C34`, `0xEB9B70`, `0xE953EC`, `0xEBC92C` | 4, 1, 3, 4 | `intensity`, `fade`; `tint_color_0` + `zwriteout`; `tint_colors` + `dot_factors` with four textures; `hud_fade` | not traced |
| `0xEBC940` | 1 (+1) | two vertex shaders (`vs_5_0`) | not traced |

## Appendix B: functions named in `M` this round

| Address | Name |
|---|---|
| `0x931D30` / `0x934410` | rasterizer_fog_create_pixel_shaders / rasterizer_atmospheric_fog_texcoords |
| `0x9361F0` / `0x9350B0` / `0x934E70` | rasterizer_patchy_fog_layers_setup / _composite_setup / _apply_setup |
| `0x9353F0` / `0x936390` / `0x934BA0` | rasterizer_patchy_fog_update / _update_wind / rasterizer_fog_set_vertex_constants |
| `0x583820` / `0x582AC0` / `0x4C30C0` | scenario_fog_gather_planar / scenario_fog_compute_planar / structure_cluster_in_planar_fog |
| `0x584E30` / `0x584600` / `0x581120` | scenario_fog_cluster_get_sky / scenario_fog_accumulate_sky / scenario_fog_accumulate |
| `0x938E70` / `0x90C730` / `0x938F30` / `0x90C150` | rasterizer_bloom_create_pixel_shaders / rasterizer_bloom_globals_initialize / rasterizer_blur_target / rasterizer_copy_to_target |
| `0x944F70` / `0x940ED0` / `0x921820` / `0x917510` | rasterizer_fullscreen_pass_to_target / rasterizer_screen_effect_set_pixel_shader / rasterizer_set_global_vertex_shader / rasterizer_set_texture_extern |
| `0x9464F0` / `0x945DD0` / `0x90E580` / `0x69DE90` | rasterizer_targets_allocate / rasterizer_target_allocate / rasterizer_secondary_targets_initialize / render_set_quality |
| `0x4A2A80` / `0x8FFBF0` | datum_initialize / object_lighting_exclude_from_up |
| `0x6B8BA0` / `0x6DEE90` / `0x6DF410` / `0x6BB2F0` | render_lightmap_shadows_collect / render_shadow_tracker_update / render_shadow_tracker_limit / render_lightmap_shadow_expand_bounds |
| `0x947870` / `0x9487F0` / `0x938EE0` | rasterizer_light_begin / rasterizer_shadow_apply_set_constants / rasterizer_shadow_target_blur |
| `0x540CC0` / `0x542330` / `0x5DCEC0` / `0x528A60` / `0x914510` | structure_lightmap_bucket_build_vertex_buffers / structure_lightmap_prepare_geometry_for_cache / geometry_section_prepare_for_cache / geometry_block_is_loaded / geometry_cache_block_available |
| `0x573250` / `0x574D30` / `0x574FB0` / `0x573F50` / `0x576310` | decal_new / decal_new_on_bsp / decal_compute_placement / decal_clip_to_surfaces / decal_build_vertices |
| `0x6B8060` / `0x6B84F0` | render_water_set_constants / render_water_update_mesh |
| `0x4BB5C0` / `0x4BBEC0` / `0xA32AC0` | wind_get_velocity / wind_build_variance_table / flocks_initialize_for_new_structure_bsp |

Not functions in the database, so cited by address only: the lightmap group procs `M 0x541290` and `M 0x5410F0`.

`T` (nothing renamed): build_cache_file `0x6D3630`, main_game_load_map `0x514610`, scenario_load `0x6C5920`, scenario_postprocess `0x6B08D0`, resources merge `0x6B85D0`, lightmapper scenery policy `0x4E062C`.
`S` (nothing renamed): save scenario `0x44DF90`, resources save `0x4943C7`, release `0x5EE3D0`, tag_save `0x56BB50`.
