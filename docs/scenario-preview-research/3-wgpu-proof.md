# 3 — wgpu: proof of feasibility, item by item (2026-12-09)

"If wgpu will absolutely work then we can plan to switch to that." This file
turns the "probably" of `03-graphics-backend.md` into **proven / failed /
unproven** per item, by experiment. It does not recommend. Read-only on the
repo: nothing in it was changed, no cargo or git ran in it.

**Marks.** `[measured]` run on this machine for this report, with the output
file; `[source]` read in a crate, file:line; `[web]` a page, named;
`[inferred]` reasoned from those.

**Machine.** Apple M5 (10 cores), macOS 27.2, Metal. **Nothing was run on
Windows or Linux**; every statement about DX12, Vulkan or GL-as-a-wgpu-backend
is `[source]` or `[web]` unless it says DXC or `spirv-val`, which ran here.

**Versions.** Baboon's `Cargo.lock` copied into every scratch crate: wgpu,
wgpu-core, wgpu-hal, naga 30.0.0, wgpu-types 30.0.1, eframe / egui / egui-wgpu
0.37.0 at fork rev `ce0307b6`, glow 0.17.0, winit 0.30.13. The lock has no
entry for wgpu's per-platform back-end crates (Baboon does not build wgpu
today), so cargo added `wgpu-core-deps-apple` 30.0.2 and, for the eframe test,
15 packages in all. [measured]

**Where.** `R3` = `/private/tmp/claude-501/s/040677744439/scratchpad/r3-wgpu`
(a scratch folder; a reboot can clear it). Crate source paths are under
`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`.

**Who ran what.** Items 1, 4 and 7 (except DXC) I ran. Items 2, 3a–3i, 5, 6
and the DXC part of 7 were each run by a sub-agent in its own folder; those
sections say so. I re-ran their timed tests on a quiet machine and opened
their output files and pictures; I did not re-derive their numbers.

**Side effect.** The compile tests added about 250 MiB to this user's Metal
shader cache (`$(getconf DARWIN_USER_CACHE_DIR)/com.apple.metal`), which
macOS manages itself.

## 0. Verdicts

| # | Item | Verdict | Evidence | What would prove the rest |
| --- | --- | --- | --- | --- |
| 1 | Whole-corpus acceptance (naga front end, validator, four writers, wgpu modules, Metal pipelines) | **proven** on Metal | Every real GLSL source the preview's tests compile: 365 of 365, plus 7 hand-written files the dump lacks. All 59 Halo CE / Halo 2 pixel passes as real pairs. All 1,196 gen3 pairs and 72 depth-only passes. Class (c) "cannot be expressed": 0. Class (b) "Baboon must change how it writes it": 6 items (§1.3) | — |
| 2 | Picture equivalence, OpenGL 4.1 against wgpu/Metal | **proven** that the translation means the same: every structural difference found has a cause and a fix. **failed** as pixel identity: with the fixes 86–96% of gen3 pairs agree within 1e-3, the rest differ in isolated pixels from float rounding and mip choice at triangle edges. Halo CE and Halo 2: all 59 pairs draw on both sides with identical coverage; where they differ it is 1–41 isolated pixels of about 14,700, in 4 of 11 CE and up to 29 of 42 H2 pairs under nearest filtering | 1,156 gen3 pairs and 59 CE / H2 pairs × 3 sampler set-ups × 3 seeds drawn both ways (§2) | Goldens are re-blessed per backend, as the backend study expected |
| 3a | Flare occlusion as a fraction, no sample counts | **proven** | A resolve pass returns 1.0 / 0.5 / 0.25 / 0.0 exactly on a tap-aligned footprint, same frame; 108 of 108 checks | — |
| 3b | Buffer-texture replacement | **proven** (storage buffer and 2D `R32Uint` texture) | 131,072 points, 0 pixels differ from the CPU, both variants | — |
| 3c | Reversed-Z, `Depth32Float`, 0..1 clip | **proven** | At 10,000 units with a 0.01 near plane: resolves 0.002–0.004 units; standard Z needs 1,024–4,096 | — |
| 3d | BC uploads without CPU decode | **proven**, with two conditions | BC1–BC7 incl. BC6H, a BC3 array with mips, cube, 3D, sRGB, signed BC5 sampled and checked. BC1–BC5 hardware decode differs from a CPU decode by up to 2/255; a base size that is not a multiple of 4 is refused | — |
| 3e | 200,000 instances, 16-byte records, one draw | **proven** | 1.7 ms (4-vertex strip) to 4.0 ms (24-triangle mesh) a frame at 1920×1080; every instance verified by pixel | — |
| 3f | 16 samplers per stage | **proven** for the limit (all 7 passes fit with 1–16 shared samplers, 17 refused). **unproven** that real materials' sampler states group into 16 | The shipped Halo 3 / ODST / Reach pixel shaders bind at most 15 samplers | Grouping by state on real materials (a level's worth), in the app |
| 3g | Wireframe, depth bias, stencil, blends, MRT, sRGB / R11G11B10F targets, occlusion and timestamp queries | **proven**, 38 of 38 rows, with gaps listed in §3g | Each row read back | — |
| 3h | Multi-draw indirect; draw-call budget | **proven** | MDI callable with no feature (a CPU loop on Metal). About 43,000–49,000 `set_bind_group` + `draw_indexed` per 8 ms of CPU, one thread | — |
| 3i | Equal-depth multipass across pipelines | **proven**, on one condition: `invariant gl_Position` on every stage that shares depth. Without it: holes (12–35% of pixels in the test, 49% on real Reach terrain stages) | 592 configurations × 12 cameras; blends checked in `Rgba16Float` and `Rgba8Unorm` | — |
| 4 | Compile cost | **measured** | Cold: 124 ms a pipeline on one thread; 8 threads 3.5× faster. `create_render_pipeline` blocks; no async route; `PipelineCache` does nothing on Metal. A later process: 0.7–3 s for 2,392 pipelines | A census of one real level's distinct shader pairs, to turn the per-pipeline figure into a level figure |
| 5 | egui integration (eframe 0.37 fork, wgpu backend) | **proven**, both routes | Lit textured mesh in own `Rgba16Float` + `Depth32Float` targets, tone-mapped, shown in a panel beside widgets; read-back and window screenshot agree pixel for pixel | Baboon's own multi-viewport / tile use; Windows and Linux |
| 6 | Headless tests | **proven** on Metal (windowless device, bit-identical read-backs across processes and threads). CI runners: **unproven** | Hashes equal in 12 + 12 processes, 8 + 8 threads, 100 redraws | Run the tests on the three hosted runners |
| 7 | Windows and Linux | SPIR-V valid: **proven** (`spirv-val`, 2,954 of 2,954 modules). DXC accepts naga's HLSL: **proven** on the macOS build of DXC 1.7 (2,954 of 2,954 stages). FXC, D3D12 pipeline creation, Vulkan and GL drivers, pictures: **unproven** | §7 | Run `R3/e7-ci/wgpu-corpus-ci` (prepared, not run) on `windows-latest` and `ubuntu-latest`; then a Windows machine with a GPU |

No item failed outright and nothing needed was found inexpressible. What the
experiments did find, that a port must handle, is in §8; what stays unproven
is in §9.

## 1. Whole-corpus acceptance

### 1.1 Method

- **Inputs.** `glsl-all/`: 367 sources (240 fragment, 127 vertex), the dump of
  every source the preview's test run compiled
  (`glsl-all.log`: "1296 passed; 0 failed; 20 ignored"). Two are test fixtures
  that are not GLSL (`void main() { nonsense }`, `void main() { not glsl }`)
  and are left out of every count below: **365 real sources**. Of the 42
  hand-written shader files in `src`, the dump holds 34; I added the 7
  complete files it lacks (`ce/draw/shaders/effect.frag`, `effect.vert`,
  `h3/shaders/suck.frag`, `vision.frag`, `h4/shaders/shadow_apply.frag`,
  `shadow_horizontal.frag`, `shadow_vertical.frag`) from the tree. The 42nd,
  `dx9/stage/shaders/prt.glsl`, is a fragment of a template. [measured]
- **Rewrite.** `R3/e1-corpus/rewrite2.py`: a token-based rewrite I wrote to
  replace the backend study's line-based `rewrite.py`, which reads only the
  emitter's layout. It handles multi-line function heads, one-line helper
  definitions with `sampler2D` parameters, several declarators in one
  declaration, existing `layout(location)`, `attribute` / `varying` /
  `texture2D` / `gl_FragColor`, `precision` lines and a local that hides a
  sampler's name. On the 2,464 gen3 corpus stages its output is token-identical
  to the study's for 2,403 and differs in the other 61 only by one added
  helper overload. [measured] comparison in this session
- **Check.** `R3/e1-corpus/check/` (`corpus-check`): naga 30.0.0 in-process —
  GLSL front end, validator (all flags), WGSL, MSL 2.4, HLSL and SPIR-V
  writers, panics caught — then `Device::create_shader_module`, then
  `create_render_pipeline` so that Metal compiles the MSL: with the stage's
  real partner where one is known, else with a trivial partner stage generated
  from its interface.
- **Cross-checks.** `spirv-val --target-env vulkan1.1` on every SPIR-V module;
  `glslangValidator -V` on every rewritten stage.

### 1.2 Counts

All `[measured]`; the result files are `R3/e1-corpus/<set>-results.json`,
`<set>-spirv-val.txt`, `<set>-glslang.txt`, and one row per source in
`R3/e1-corpus/all-results.tsv`.

| Set | Stages | Front end + validator + 4 writers | wgpu module | Metal pipeline | `spirv-val` | glslang |
| --- | --- | --- | --- | --- | --- | --- |
| `glsl-all`, rewrite alone (`all-p1`) | 365 | 361 | 361 | 361 | — | — |
| `glsl-all`, with the fixes of §1.3 (`all-p3`) | 365 | **365** | 365 | 365 (generated partner) | 365 | 362 |
| 7 files from the tree (`extras-p3`) | 7 | 7 | 7 | 7 | 7 | 7 |
| Halo CE + Halo 2 pixel passes as pairs (`dx9-pairs-p3`) | 118 | 118 | 118 | **59 of 59 pairs** | 118 | 118 |
| gen3 corpus, rewrite as the study left it (`corpus-p1`) | 2,464 | 2,441 | 2,441 | 1,151 of 1,196 pairs | — | — |
| gen3 corpus, with the fixes (`corpus-p3`) | 2,464 | **2,464** | 2,464 | **1,196 of 1,196 pairs + 72 depth-only** | 2,464 | 2,464 |

- The first corpus row reproduces the backend study exactly (23 + 15 + 7
  refused).
- The 3 glslang refusals are refused in their original form too (a struct
  member named `length`); it is glslang's rule, not the rewrite's.
- The CE / H2 pairing is mine: each of the 59 pixel passes with a hand-written
  dx9 vertex stage that writes all its inputs (47 of the 53 stages get used).
  Baboon's own pairing is not in the dump.
- The 72 corpus `.vert` files without a `.frag` are Halo 4 `shadow_generate`
  passes; they are made as depth-only pipelines.

By family, `glsl-all` (all pass):

| Family | Fragment | Vertex |
| --- | --- | --- |
| Halo CE translated pixel (`model_common.h`, `.psh`) | 11 | — |
| Halo 2 translated pixel (`.psh`) | 48 | — |
| Hand-written `#version 330` (CE / H2 vertex stages, shared program, utility) | 10 | 53 |
| Hand-written `#version 410` (gen3 / H4 post-processing, sprites, particles) | 20 | 7 |
| Shared model program in dialects 100 / 120 / 140 | 3 | 3 |
| gen3 translated, as Baboon patches and links them | 146 | 64 |

### 1.3 Every failure and its class

**(a) Fixed by a mechanical rewrite, applied and re-run.** Stage counts:
`glsl-all` / gen3 corpus.

| Rewrite | Stages | Example | naga without it |
| --- | --- | --- | --- |
| `#version 450 core` | 367 / 2,464 | `#version 330` | `Invalid version` |
| Loose uniforms into one std140 block per stage | 338 / 2,423 | `uniform vec4 c0;` | `uniform/buffer blocks require layout(binding=X)` |
| `layout(location)` on attributes, varyings, outputs | 325 / 2,447 | `in vec4 v_tc0;` | `Multiple bindings at location 0` |
| Combined sampler → texture + sampler; sampler parameters → two parameters | 258 and 228 / 1,586 and 1,409 | `vec4 DX11_tex2D(sampler2D s, vec2 c)` | `Not implemented: variable qualifier` |
| `bool` uniform as `uint` | 108 / 1,582 | `uniform bool v_always_true;` | `not host-shareable` |
| Non-plain `out` argument through a temporary | 74 / 1,596 | `f(s.a)` | SPIR-V writer panic |
| `gl_VertexID` / `gl_InstanceID` | 31 and 18 / 269 and 14 | `texelFetch(b, gl_VertexID)` | `Unknown variable` |
| Buffer texture as a 2D `uint` texture | 18 / 61 | `uniform usamplerBuffer b;` | no buffer dimension |
| Closing `return` where a function can fall off its end | 3 / 23 | `vec4 f(..) { if (0 == 0) { return a; } if (0 == 1) { return b; } }` | `The return expression None does not match` |
| `attribute` / `varying` / `texture2D` / `gl_FragColor` / `precision` | 4 / 0 | `#version 100` shared program | several |
| A local that hides a sampler's name (a fault of my rewrite, not of naga) | 1 / 0 | `vec2 noise = …` under `uniform sampler2D noise` (`reach/shaders/composite.frag`) | — |

**(b) Needs a real change in how Baboon writes or emits the shader.** The
first two stop a pipeline; the next four pass every check above and draw the
wrong thing until changed, which only the picture test (§2, §3i) showed.

| # | What | Where | Minimal example | The change |
| --- | --- | --- | --- | --- |
| b1 | A `_centroid` semantic becomes part of the varying's name | 15 `static_per_pixel` passes (H3 terrain 3, ODST terrain 3, custom 9) | Fragment `in vec4 v_TEXCOORD4_CENTROID0;` against vertex `out vec4 v_TEXCOORD4;` → "Input is not provided by the earlier stage". OpenGL refuses to link the same pair (§2) | The emitter reads `_centroid` as the interpolation qualifier of `TEXCOORD4` |
| b2 | More than 16 samplers in a fragment stage | 7 passes reach 17–18 (Halo 4 `srf_ca_layered_basin_detail` × 6, Reach `terrain _0_1_1_1_1_2_1 albedo`); 25 stages declare 17–20 textures | 18 × `uniform sampler2D` → "Too many bindings of type Samplers … limit is 16" | Sampler objects shared by state (§3f); and `required_limits.max_sampled_textures_per_shader_stage` above the default 16 |
| b3 | A std140 array of `float`, `int`, `uint` or 2-vectors is laid out wrongly **by naga's MSL writer**, silently | 6 `glsl-all` sources (`h4/shaders/composite.frag` `uniform float filmic[5]`, the stipple's `uniform int u_pattern[64]`, 4 Halo 4 tracer / light-volume stages) and 14 corpus contrail / light-volume stages (`T_s_strip.m_row[8]`) | `uniform U { float a[5]; vec4 b; };` → MSL `struct type_1 { float inner[5]; }` with stride 4 and `b` straight after it; std140 says stride 16. naga's own IR and its SPIR-V (`ArrayStride 16`) are right, and its HLSL declares `float a[5]` in a cbuffer, where each element takes a 16-byte row (the member after it was not checked there) | Such arrays are written as `vec4` / `ivec4` arrays read through `.x` / `.xy` |
| b4 | A 2D-array layer is truncated by naga's GLSL front end; OpenGL rounds to nearest | 27 `glsl-all` stages, 277 corpus stages sample an array; 37 Reach pairs showed it | `texture(sampler2DArray(t, s), vec3(uv, 2.7))` reads layer 2 on wgpu, 3 on OpenGL | The layer is written `max(floor(z + 0.5), 0.0)` |
| b5 | An entry-point input left unassigned | 138 Halo 4 `static_per_vertex` / `single_pass_per_vertex` fragment stages | `T_s_vmf_sample_data hlsl_p3;` declared, never assigned, passed in: zero on wgpu (naga initialises locals), whatever is there on Apple's OpenGL | The emitter initialises it. It is undefined in OpenGL today |
| b6 | `invariant gl_Position` on every vertex stage that shares depth with another | All of them; the hand-written `renderer/shaders/model.vert` has none; the corpus's Halo 4 stages have none (dumped before `pass_of` adds it) | §3i | Keep the splice (`gen3/shaders/pass.rs:156-158`, `dx9/stage/shaders/stage.vert:1`) and extend it to every stage |

Also the application's side of the mechanical rewrites, which no shader text
shows: uniforms packed by std140 offset instead of set by name, buffer-texture
data uploaded as a 2D `R32Uint` texture or a storage buffer (§3b), and one
sampler object per state rather than per texture.

Places that hold OpenGL's conventions in arithmetic, and stay correct only if
the port keeps OpenGL's clip space through the two-line fix-up of §2.2:
`gl_FragDepth = (z / w) * 0.5 + 0.5` (`ce/draw/shaders/effect.frag`), depth
reconstruction `raw * 2.0 - 1.0` (`h3/shaders/suck.frag`, `vision.frag`),
`gl_FragCoord.xy / textureSize(..)` screen lookups (16 hand-written fragment
sources). [measured] by `grep`

**(c) Cannot be expressed in wgpu / naga at all: none** in these sources. The
backend study's list still stands for what the preview does not have yet (a
tessellation stage for Halo 3's water).

## 2. Picture equivalence (sub-agent)

Folder `R3/e2-pixeq/`; harness `pixeq/src/{main,common,gl,wg}.rs`, re-run with
`R3/e2-pixeq/run_all.sh` (about 30 s warm, 6 min cold). All `[measured]`
unless marked; report files `out/report-s0.txt`, `out/report-s6.txt`, per-row
classes `out/classes-s6-seed0.tsv`, 131 picture strips (OpenGL | wgpu |
amplified difference) under `out/look/`. I opened the report files and two
strips.

### 2.1 What was drawn

One process holds a headless CGL OpenGL 4.1 core context (glow) and a wgpu
Metal device. Each pass is drawn both ways with identical inputs: a UV sphere
and a tilted 12×12 quad (1,394 vertices, 22,116 of 65,536 pixels covered),
attributes fed by semantic name, every uniform set by name from a hash of the
name (a real view-projection, identity bone palette, unit compression),
256² 2D / 64² cube / 64²×8 array textures with full mip chains and a
65,536-word buffer (OpenGL buffer texture against a 4096-wide `R32Uint`
texture), into `RGBA32F` per output plus 32-bit float depth. Three sampler
set-ups: **A** nearest, no mips; **B** trilinear, repeat; **C** bilinear,
clamp. A pair matches when no pixel differs by more than
1e-3 · max(1, |a|, |b|), coverage is identical and no NaN / Inf disagrees.

Checks on the harness itself:

| Check | Result |
| --- | --- |
| It can disagree | wgpu's float uniforms + 0.05: 85 of 88 conclusive pairs differ over 10% of pixels; textures swapped: 80 differ |
| Each side repeats itself | OpenGL against OpenGL and wgpu against wgpu: bit-identical on 1,156 of 1,156 pairs |
| The hand-computed std140 offsets | 37,615 block members compared with naga's reflection: 0 mismatches (this did not catch b3: naga's MSL disagrees with naga's IR) |
| Vacuous pairs are not counted as matches | 58 drawn pairs are inconclusive: 33 `shadow_generate` (colour is zero by design; coverage identical, depth within 1.8e-7), 15 with no coverage (`screen`, Reach water `static_per_pixel`), 10 all-zero |

### 2.2 Conventions (all on the wgpu side; the OpenGL side is untouched)

| Convention | What makes the two agree pixel for pixel |
| --- | --- |
| Clip z: OpenGL −w..w, wgpu 0..w | Appended to the vertex `main`: `gl_Position.z = (gl_Position.z + gl_Position.w) * 0.5;` |
| Framebuffer and `gl_FragCoord` origin: OpenGL bottom-left, wgpu top-left | Appended: `gl_Position.y = -gl_Position.y;`. wgpu's row r from the top is then OpenGL's row r from the bottom, and `gl_FragCoord`, `dFdy` and screen-space fetches keep OpenGL's values |
| Winding under that flip | `FrontFace::Cw` is OpenGL's CCW (0 coverage difference; `Ccw` gives 10,112 differing pixels) |
| Textures | The same bytes, row 0 first, both sides; no flip |

Depth is never bit-identical under any of seven spellings of the z line: it
differs by at most 1.8e-7. And wgpu's *native* orientation (no flip,
`H − gl_FragCoord.y`, `−dFdy`) gives the same coverage but not the same
pixels (depth off by 1.9e-5; only 298–586 of about 1,090 pairs match): keeping
OpenGL's clip space by the two lines is what preserves today's pictures.

### 2.3 Result, gen3 (1,196 pairs: H3 172, ODST 181, Reach 252, H4 591)

**S0** = corpus and the study's rewrite exactly as handed over. **S6** = with
`invariant gl_Position` on every vertex stage (as Baboon's `pass_of` adds),
the unassigned input initialised on both sides (b5), and the rewrite's fixes
b1–b4. Matches / conclusive pairs:

| Set-up | Drawn | A (nearest) | B (trilinear) | C (bilinear) |
| --- | --- | --- | --- | --- |
| S0, seed 0 | 1,133 | 781 / 1,033 (75.6%) | 773 / 1,025 (75.4%) | 869 / 1,023 (84.9%) |
| S0, seed 1 | 1,133 | 929 / 1,030 (90.2%) | 816 / 1,030 (79.2%) | 926 / 1,030 (89.9%) |
| **S6, seed 0** | 1,156 | **1,039 / 1,098 (94.6%)** | **941 / 1,090 (86.3%)** | **1,042 / 1,087 (95.9%)** |
| S6, seed 1 | 1,156 | 1,044 / 1,092 (95.6%) | 941 / 1,092 (86.2%) | 1,051 / 1,092 (96.2%)|

Not drawn in S6: the 25 passes with more than 16 fragment samplers and the 15
`_CENTROID0` pairs — **both fail to link in OpenGL** as dumped (Apple's limit
of 16 texture units; an unmatched input), so they have no OpenGL picture to
compare. All 40 build wgpu pipelines with the fixes; the 15 draw and match
once the OpenGL original is given the same `centroid` qualifier (14 in every
set-up, 1 in class 6).

Of the S6 seed-0 pairs that differ: in A, 54 differ in under 1% of covered
pixels and 5 in over 10% (class 10 below); in B, 134 under 1%, 10 between 1
and 10%, 5 over 10%; in C, 40 under 1% and 5 over 10%. Maximum absolute
difference over conclusive pairs, S6 seed 0:

| | 0 | ≤1e-6 | ≤1e-5 | ≤1e-4 | ≤1e-3 | ≤1e-2 | ≤1e-1 | ≤1 | >1 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| A | 297 | 602 | 110 | 13 | 3 | 18 | 21 | 13 | 21 |
| B | 267 | 336 | 97 | 153 | 68 | 49 | 100 | 11 | 9 |
| C | 281 | 374 | 73 | 231 | 53 | 40 | 16 | 9 | 10 |

(">1" are HDR values up to 1e8 with a small relative difference.) Coverage is
identical except one pixel in 7 Halo 4 hair passes and the 5 class-10 passes.
Seeds 0 and 1 produce no NaN / Inf.

### 2.4 Every difference, by root cause

Pairs at seed 0, A / B / C. **Kind**: 1 harness artefact; 2 fixed in the
rewrite; 3 a real difference between the two paths.

| # | Class | S0 | S6 | Kind | Root cause |
| --- | --- | --- | --- | --- | --- |
| 1 | Array layer | 37 / 37 / 37 | 0 | 2 | b4: naga truncates, OpenGL rounds. 4,000–18,000 pixels on 37 Reach pairs; with `floor(z + 0.5)` they match to 1e-6 |
| 2 | Unassigned entry input | 18 / 18 / 18 | 0 | 3, emitter | b5: zero on wgpu, garbage on OpenGL |
| 3 | Vertex stage without `invariant` | 146 / 54 / 60 | 0 | 2 | Metal's fast-math reorders the position arithmetic: clip positions differ by up to 1.2e-6, which filtering turns into 1–150 pixels. With `invariant` they are bit-identical |
| 4 | Narrow std140 arrays | not drawable | 0 | 2, naga defect | b3: Halo 3 contrail drew nothing on wgpu, `View_Projection` being read from inside the array |
| 5 | Metal fast-math | 2 / 8 / 1 | 2 / 8 / 1 | 3 | `normalize(0)` is 0 on wgpu, NaN on OpenGL; an Inf intermediate survives on one side. wgpu-hal sets only the language version and `preserveInvariance` (`wgpu-hal-30.0.0/src/metal/device.rs:272-278` [source]); a new `MTLCompileOptions` is fast-math; wgpu 30 has no switch |
| 6 | Mip level in 2×2 blocks at triangle edges | 0 / 126 / 0 | 0 / 126 / 0 | 3 | Trilinear only; 1–583 pixels a pair in aligned 2×2 blocks, up to 1e-1; the same pairs are exact in A and C. Varyings and their derivatives are bit-identical on both sides, and an isolated sample is identical. **Mechanism not established** |
| 7 | Last-bit differences through filtering | 49 / 9 / 38 | 52 / 10 / 39 | 3 | A coordinate off by ≤ 7.2e-7 flips a texel under nearest or moves a filter weight one step; HDR gains push it over 1e-3. Median 2 pixels a pair (A), 7 (C). Classed by signature, not bisected pair by pair |
| 10 | Out-of-range index from the harness's inputs | — | 5 / 5 / 5 | 1 | 5 light-volume pairs index a small array by the test mesh's `gl_VertexID`; bit-identical with naga's bounds checks off |

Probes (75, `out/micro-summary.tsv`) agree exactly on: varying interpolation,
`gl_FragCoord`, 2D / cube / array / buffer sampling, bias, `textureLod`,
`textureOffset`, `texelFetch`, `textureSize`, derivatives, `fmod` / `mod`,
integer operations, `?:`, loops, `bool` as `uint`, `mat3` / `mat4x3` uniforms,
NaN through `min` / `max` / `clamp` / `mix`, `pow` of a negative base, 0/0.
They differ, on inputs GLSL leaves undefined: out-of-range `texelFetch`, LOD
and array index (wgpu clamps), `pow(0, 0)` (NaN on OpenGL, 1 on wgpu), integer
division by zero, shifts ≥ 32; and implicit-LOD sampling after `discard`
(no corpus pair showed it).

Not explained: the mechanism of class 6; 583 pixels and depth differences up
to 1.4e-4 in Reach water `albedo` (classed under 6 by shape only).

### 2.5 Halo CE and Halo 2

The 59 pairs of §1.2 (11 CE, 48 H2; `R3/e1-corpus/dx9-pairs-src` as OpenGL
`#version 330` sources, `dx9-pairs-p3` rewritten), drawn by the same harness
with a camera fixture for the hand-written vertex stages' own uniforms
(`u_center`, `u_scale`, `u_angles`, `u_clip_scale`, …) and 3D textures added.
No input file was changed. Re-run `R3/e2-pixeq/dx9_sweeps.sh` then
`dx9_report.py`; outputs `R3/e2-pixeq/out/dx9/` (`dx9-report.txt`,
`dx9-classes.tsv`), pictures `out/look/11-dx9-*` … `16-dx9-*`. [measured]

- All 59 build and draw on both sides, with no wgpu validation error at draw
  time. Coverage 14,701 of 65,536 pixels (22,116 for the two shadow-matrix
  stages); **coverage masks identical in every pair**; no NaN / Inf at any
  seed; depth within 7.7e-7 in most pairs (1.3e-5 at most).
- Matches / conclusive pairs, stock wgpu:

| | A (nearest) | B (trilinear) | C (bilinear) |
| --- | --- | --- | --- |
| Halo CE, seed 0 | 7 / 11 | 6 / 8 | 9 / 10 |
| Halo CE, seed 1 | 9 / 11 | 10 / 11 | 11 / 11 |
| Halo 2, seed 0 | 13 / 42 | 36 / 42 | 36 / 42 |
| Halo 2, seed 1 | 26 / 41 | 28 / 41 | 31 / 41 |

- **Every differing pair differs in a handful of isolated pixels, never a
  region**: 1–7 pixels over tolerance in A, 1–41 in B, 1–29 in C. Under
  nearest filtering one flipped texel is a difference of texel contrast (up
  to 1), which is why A's rate is the lowest.
- Root causes, 89 rows above tolerance over seeds 0 and 1:

| Class | Rows | Cause | Evidence |
| --- | --- | --- | --- |
| 3b (new) | 81 (CE 10, H2 71) | With `invariant gl_Position` declared on both sides, Apple's OpenGL and Metal still evaluate the clip position differently in the last bits (≤ 3e-7 at most pixels) | The rows vanish when a patched wgpu-hal does not set `preserveInvariance` (33 / 8 / 7 → 0 / 4 / 1), and when `invariant` is deleted from both sources (0 / 1 / 0). Metal safe math does not remove them. Which arithmetic step differs was not isolated |
| 7 | 6 (H2) | Varyings of the vertex stage, last bit through the filter: OpenGL does not fuse `a*b+c` in an invariant vertex stage, Metal does outside the position | Remain with `preserveInvariance` off; gone when neither side declares `invariant` |
| 6 | 2 (H2) | Mip level in 2×2 blocks, trilinear only | Gone under Metal safe math |

- Classes 1, 2, 4, 5 and 10 do not occur here (no arrays, no narrow uniform
  arrays, no unassigned inputs).
- Controls: wgpu's float uniforms + 0.05 → 11 of 11 CE and 40 of 42 H2 pairs
  differ over more than 10% of pixels; textures swapped → 11 of 11 and 43 of
  44.
- Inconclusive: 2 H2 pairs are black for any input (the fragment multiplies by
  1 − fog and my paired vertex stage writes fog 1); 4 H2 pairs discard
  everything with the default textures and draw with another texture
  assignment; 2 shadow-matrix pairs are a constant colour.

So `invariant` is what makes two wgpu pipelines agree on depth (§3i), and it
is also where wgpu and Apple's OpenGL part by a bit: both are true, and the
second cannot be switched off in stock wgpu 30
(`wgpu-hal-30.0.0/src/metal/device.rs:275-278`). [source]

## 3. Blocker workarounds, each in miniature on wgpu / Metal

### 3a. Flare occlusion as a fraction (sub-agent) — proven

`R3/e3-blockers/abcd/`, `a-flare.txt`, `a-sweep.tsv`. Device with no optional
feature. [measured]

- **Shape.** One encoder, one submit: the scene writes `Depth32Float`; a
  resolve pass into a 16×1 `Rgba32Float` target (a texel per flare) tests N×N
  taps against that depth and writes passed / N²; the flare's shader
  `texelFetch`es its texel (vertex or fragment stage) and scales its colour.
- **Values.** Unoccluded 1.000000, fully occluded 0.000000, half 0.500000,
  quarter 0.250000, three-quarters 0.750000, each equal to the per-pixel count
  `GL_SAMPLES_PASSED` would give; the flare's pixel equals colour × fraction.
  108 of 108 rows (9 cases × N 8 and 16 × 3 resolve variants × 2 stages).
- **Off the tap grid** the fraction is a subsample: worst gap to the per-pixel
  fraction 0.125 (8 px patch, N 8) to 0.035 (100 px, N 16), mean 0.006–0.015.
  Halo 4's `visibility` uses an absolute count with a 10-sample floor
  (`h4/flares/parameters.rs:317-330`); the count form is exact only when the
  patch side is N.
- **Latency.** Same frame, no CPU read-back: with the occluder moving, drawn
  brightness equals that frame's own fraction in 9 of 9 frames. If the CPU
  needs the number (Halo 4 decides which reflections to draw from it), an
  asynchronous read arrives one frame late at 16 ms a frame — what the OpenGL
  query gives today.
- **Depth while attached.** Sampling the depth texture while it is the pass's
  depth attachment is allowed when the attachment is read-only
  (`depth_ops: None`, pipeline `depth_write_enabled: false`); a writable one is
  refused. Needs `DownlevelFlags::READ_ONLY_DEPTH_STENCIL`: all of Metal, DX12,
  Vulkan; not wgpu's GL backend
  (`wgpu-core-30.0.0/src/command/render.rs:1388-1407`,
  `wgpu-types-30.0.1/src/limits.rs:1127`). [source]
- **Controls.** No occluder → the half-covered check fails as it should.
- **Not tested.** Multisampled depth; occluders thinner than patch / N.

### 3b. Buffer-texture replacement (sub-agent) — proven

`R3/e3-blockers/abcd/b-buftex.txt`. No optional feature, default limits.
[measured]

- 131,072 points, three words each (393,216 words, 96 rows of 4096), fetched
  in the **vertex** stage by an index from `gl_VertexIndex`, in GLSL 450
  through naga; colours include `uintBitsToFloat`. Read back from
  `Rgba32Uint`: **0 of 131,072 pixels differ** from the CPU, for both
  `layout(std430) readonly buffer B { uint words[]; }` and
  `utexture2D` + `texelFetch(t, ivec2(i & 4095, i >> 12), 0)`.
- `gl_VertexIndex` includes the base: `draw_indexed` with `base_vertex` 17 and
  indices 5.. reads 22..; `gl_InstanceIndex` includes `first_instance`.
  OpenGL's `gl_InstanceID` does not include a base instance [inferred, the
  OpenGL specification]. naga types both as `uint`, so
  `int x = gl_VertexIndex * 3;` is refused and `int(gl_VertexIndex)` is needed
  (`naga-30.0.0/src/front/glsl/variables.rs:206-215`).
- Limits here / WebGPU default: storage buffers per stage 29 / 8; storage
  binding size 4 GiB / 128 MiB; 2D size 32,768 / 8,192 (a 4096-wide texture at
  the default height holds 33.5 M words).
- Other backends [source]: vertex-stage storage buffers need
  `DownlevelFlags::VERTEX_STORAGE`
  (`wgpu-core-30.0.0/src/device/resource.rs:2910-2917`): Vulkan and DX12 have
  it; wgpu's GL backend needs GL 4.3 / ES 3.1. The 2D-texture variant has no
  such condition.
- Control: one flipped bit gives exactly one differing pixel.

### 3c. Reversed-Z (sub-agent) — proven

`R3/e3-blockers/abcd/c-revz.txt`, `c-revz-sweep.tsv`. Two quads on the same
view rays at 10,000 units, near plane 0.01, the far one `s` behind; "resolved"
= the near quad wins every one of 8,100 pixels in both draw orders at 9 base
distances. [measured]

| Set-up | Smallest `s` resolved |
| --- | --- |
| Standard Z, `Depth32Float`, far 1e5 | 4,096 |
| Standard Z, `Depth32Float`, infinite far | 1,024 |
| Standard Z, `Depth24Plus` / `Depth24PlusStencil8` | 4,096 (identical to `Depth32Float` in every cell) |
| Standard Z, 24-bit unorm emulated | 4,096 |
| **Reversed Z, `Depth32Float`, far 1e5** | **0.002** |
| Reversed Z, `Depth32Float` / `Depth32FloatStencil8`, infinite far | 0.004 |
| Reversed Z, 24-bit unorm emulated | 1,024 |

- Arithmetic agrees: standard Z, dz/dd = 1e-10 a unit, one 2^-24 step is 596
  units; reversed, one float step of z is about 1e-3 units.
- Reversed-Z needs no feature: the projection, `CompareFunction::Greater`,
  clear 0.0.
- **`Depth24Plus` is 32-bit float on this Mac** (`metal/adapter.rs:765-766,
  1659-1672`), `D24_UNORM_S8` on DX12 (`auxil/dxgi/conv.rs:66-67`) and D24
  where supported on Vulkan [source]. Reversed-Z must name `Depth32Float` or
  `Depth32FloatStencil8` (feature `DEPTH32FLOAT_STENCIL8`, granted here, always
  on DX12).
- Depth bias adds to stored depth, so its sign flips under reversal; a
  constant of 1 is one float step at the primitive's depth.
- wgpu's GL backend remaps z back to −w..w (`naga-30.0.0/src/back/glsl/writer.rs:1965`),
  losing the gain there. [source]
- Control: `s` = 0 is unresolved in every set-up.

### 3d. Block-compressed uploads (sub-agent) — proven, two conditions

`R3/e3-blockers/abcd/d-bc.txt`. Features `TEXTURE_COMPRESSION_BC` (2D, array,
cube) and `TEXTURE_COMPRESSION_BC_SLICED_3D` (3D): both granted here.
[measured]

- 64×64 textures of random blocks, every texel fetched into `Rgba32Float`
  against the `bcdec_rs` CPU decoder: BC6H (unsigned and signed, all 14 modes)
  and BC7 (all 8 modes) are **bit-exact**; **BC1 / BC2 / BC3 differ by up to
  2/255 and BC4 / BC5 by up to 1.7/255 (1.7/127 signed)** from the CPU decode, exactly as a
  model with the hardware's interpolation weights predicts (0 texels off that
  model). A BC1–BC5 texture sampled on the GPU is therefore not bit-equal to
  today's RGBA8 upload of a CPU decode.
- A **BC3 2D array, 4 layers × 6 mips**, sampled with
  `textureLod(sampler2DArray, vec3(uv, layer), mip)`: every layer and mip
  correct; BC1 cube and BC1 3D correct; sRGB variants decode to linear; signed
  BC5 correct.
- `Queue::write_texture`: `bytes_per_row` = blocks × block bytes,
  `rows_per_image` in block rows, mips below 4×4 written at their physical
  4×4.
- **A base size that is not a multiple of 4 is refused at creation** (6×10,
  2×2, 1×1: "Width 6 is not a multiple of Bc1RgbaUnorm's block width (4)",
  `wgpu-core-30.0.0/src/device/resource.rs:1436-1457`). Only the base is
  constrained. Padding to 8×12 with scaled UVs works for an unmipped, clamped
  texture (0 of 60 texels wrong); the scale is not constant down a mip chain,
  so the rest decode on the CPU.
- Other backends [source]: DX12 always has both features
  (`dx12/adapter.rs:459-474`); Vulkan only if the device reports
  `textureCompressionBC` (`vulkan/adapter.rs:745-752`); wgpu's GL backend only
  with the s3tc, rgtc and bptc extensions together.
- Controls: flipped payload bits are caught in every format.

### 3e. 200,000 instances in one draw (sub-agent; timings re-run quiet by me) — proven

`R3/e3-blockers/efgh/`, `out/e-instances.quiet.txt`; run
`target/release/e_instances`. 1920×1080 `Rgba16Float` + `Depth32Float`,
16-byte instance records in Baboon's decorator layouts
(`Uint16x4` + `Unorm8x4` + `Unorm8x4`; `Uint32` + `Uint8x4` + `Snorm8x4` +
`Unorm8x4`), `VertexStepMode::Instance`. [measured], medians of 100 frames,
load average 3–4

| Mesh | N | CPU (encode → submit) | Frame wall (to GPU done) | GPU pass (timestamps) |
| --- | --- | --- | --- | --- |
| 4-vertex strip | 50,000 | 0.01 ms | 0.58 ms | 0.37 ms |
| 4-vertex strip | **200,000** | 0.04 ms | **1.74 ms** | 1.52 ms |
| 4-vertex strip | 1,000,000 | 0.04 ms | 7.9 ms | 7.8 ms |
| 8-vertex strip | 200,000 | 0.04 ms | 2.10 ms | 1.91 ms |
| 24-triangle indexed mesh | 200,000 | 0.04 ms | 3.99 ms | 3.77 ms |
| 24-triangle indexed mesh | 1,000,000 | 0.04 ms | 19.3 ms | 19.4 ms |

- Correctness: with instance i on pixel (i mod 1920, i / 1920), covered pixels
  equal N exactly and none has a wrong colour, at 50,000, 200,000 and
  1,000,000; 0 instances cover 0 pixels. The timed scatter covers about 5
  pixels an instance.
- Re-uploading the whole 3.2 MB buffer each frame (`Queue::write_buffer`):
  0.26 ms a call; 16 MB: 1.2 ms.

### 3f. The 16-sampler limit (sub-agent) — limit proven, grouping unproven

`R3/e3-blockers/efgh/out/f-samplers.txt`, `f-shared-sampler-pipelines.tsv`,
`f-shipped-dxbc-samplers.txt`. `max_samplers_per_shader_stage` is 16 here and
is the WebGPU default; Metal hard-codes it (`metal/adapter.rs:1418`), DX12
gives 2,048 above resource-binding tier 1 (`dx12/adapter.rs:841-844`). [source]

- [measured] The 7 refused passes, with each texture sampled through
  `shared_smp_{i mod K}`: pipelines are made at K = 1, 4, 8, 16 for all 7, and
  refused at K = 17 ("limit is 16, count was 17"). Whole corpus at K = 16:
  the 7 join the 1,151.
- [measured] Pairing is real: four textures on two shared samplers
  (nearest-clamp, linear-repeat): 8 of 8 probes match the intended pairing and
  0 of 8 the opposite; swapping the sampler objects swaps the result.
- [source] Distinct states Baboon can produce: 4 address modes × 4 × 6
  filter / anisotropy states = **96** (`gl/texture.rs:142-173`), authored per
  bitmap. So a stage with 17 authored maps (the Reach terrain pass) could in
  principle need 17 states; no such case was found.
- [measured] What the game binds: the compiled `ps_5_0` blobs in the kit tags
  — Reach 28,928 shaders, at most 15 samplers and 16 textures; Halo 3 24,944,
  14 and 16; ODST 27,750, 14 and 16. The shipped shader for the Reach pass
  that reaches 17 here binds 13: Baboon's translation keeps samples the game's
  compiler removed. Halo 4's kit holds source, not bytecode.
- **Unproven:** a state-aware assignment on real materials. Round-robin proves
  the mechanism only.

### 3g. Feature / state table (sub-agent) — 38 of 38 rows pass

`R3/e3-blockers/efgh/out/g-features.txt`; run `target/release/g_features`.
Each row read back; each has a control. [measured]

| Need | wgpu name | Granted here | Result |
| --- | --- | --- | --- |
| Wireframe | `PolygonMode::Line`, feature `POLYGON_MODE_LINE` | yes | 154 edge pixels, interior empty; refused without the feature. No line-width API; lines are 1 px. DX12 always; Vulkan by `fillModeNonSolid` [source] |
| Depth bias | `DepthBiasState { constant: i32, slope_scale, clamp }`, core | — | Biased coplanar quad wins; sign flips under reversed-Z. **It is pipeline state and `constant` is an integer**: each bias is a pipeline, and `DECAL_DEPTH_BIAS * DEPTH_UNITS` (≈ −83.9) rounds. **The unit is one float step at the fragment's depth** on a float depth buffer (2^-24 at z 0.5, 2^-27 at 0.0625), so Baboon's `DEPTH_UNITS = 2^24` (`common/camera.rs:98`) holds only for z in [0.5, 1) |
| Stencil, reference, masks | Core; `Depth24PlusStencil8`, `Depth32FloatStencil8` (feature `DEPTH32FLOAT_STENCIL8`, yes) | yes | Reference is dynamic (`set_stencil_reference`); read / write masks and operations are pipeline state. `Equal` under a read mask draws the right half; `Replace` through write mask 0xf0 gives 0xf5. Both formats are `Depth32Float_Stencil8` on this Mac |
| Blending | Core | — | 17 modes equal arithmetic in `Rgba16Float`: additive, multiply, 2× multiply, MIN, MAX, SUBTRACT, REVERSE_SUBTRACT, constant colour (`set_blend_constant`), `SrcAlphaSaturated`, separate alpha, per-target masks. **No constant-alpha factor** (`wgpu-types-30.0.1/src/render.rs:48-52`): OpenGL's `CONSTANT_ALPHA` (`renderer/core.rs:575, 652`) is reproduced by a constant of (a, a, a, a); a state mixing a constant colour with a different constant alpha cannot be said |
| MRT, different formats | `max_color_attachments` 8 (default 8); `max_color_attachment_bytes_per_sample` 64 (default 32) | — | `Rgba16Float` additive + `Rgba8Unorm` masked + `Rg16Float` multiply in one pass, each correct. Albedo `Rgba8Unorm` + normal `Rgba16Float` + HDR `Rgba16Float` costs 24 bytes |
| sRGB target | Core; `view_formats` | — | Linear 0.5 stored as 188. One texture viewed as `Rgba8Unorm` and `Rgba8UnormSrgb` replaces toggling `GL_FRAMEBUFFER_SRGB` |
| `Rg11b10Ufloat` target | `RG11B10UFLOAT_RENDERABLE` | yes | Additive blend exact; refused without the feature |
| `Rgba8Snorm` target | `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES` (native-only) | yes | Works only with it |
| Occlusion query | Core | — | **0 or 1**: a 4,096-pixel, a 1,024-pixel and a 1-pixel quad all return 1 (`metal/command.rs:773-774`) |
| Timestamp query | `TIMESTAMP_QUERY` yes; `…_INSIDE_ENCODERS`, `…_INSIDE_PASSES` no | pass boundaries only | A pass measured through `timestamp_writes`; `write_timestamp` refused. DX12 and Vulkan list all three [source] |
| Other | `DEPTH_CLIP_CONTROL`, `ADDRESS_MODE_CLAMP_TO_BORDER` (both yes) | | Unclipped depth; viewport depth range and scissor; clamp / repeat / mirror / border; anisotropy 1–16; 1D, 3D, cube, array textures; 4× MSAA resolve and alpha-to-coverage; depth sampled while attached read-only |
| Mip generation | **No API** | | A downsample pass per level: 1024² `Rgba8Unorm`, 10 levels, 0.65–1.04 ms; within 0.5/255 of a box filter. 3D by a pass per slice |
| Blits and copies | `copy_texture_to_texture` | | Exact for colour and for a whole depth texture. **A partial depth copy is refused; reading `Depth24PlusStencil8`'s depth to a buffer is forbidden; a scaled or filtered blit needs a draw** |

### 3h. Multi-draw indirect and the draw-call budget (sub-agent; timings re-run quiet by me) — proven

`R3/e3-blockers/efgh/out/h-draws.quiet.txt`; run `target/release/h_draws`.

- `multi_draw_indexed_indirect` is callable with no feature; on Metal it is a
  CPU loop of indirect draws (`wgpu-hal-30.0.0/src/metal/command.rs:1608-1629`),
  native on Vulkan and DX12 [source].
  `multi_draw_indexed_indirect_count` needs `MULTI_DRAW_INDIRECT_COUNT`, not
  offered here (Metal's body is a `//TODO`, `metal/command.rs:1651-1670`).
- 10,000 meshes of 98 triangles, each read back by ID [measured]: one
  multi-draw call 0.43 ms of CPU (0.25 ms with
  `InstanceFlags::VALIDATION_INDIRECT_CALL` off; it is on by default, release
  included); 10,000 direct `draw_indexed` 0.52 ms; GPU 0.9–2.0 ms either way.
- A non-zero `first_instance` in an indirect draw needs
  `INDIRECT_FIRST_INSTANCE` (granted). **Without it the draw is dropped with
  no error** (1 of 16 cells drawn). [measured]
- **Budget** [measured], one thread, each draw `set_bind_group` (its own
  256-byte uniform) + `draw_indexed` of 98 triangles, a pipeline switch every
  50 and a buffer switch every 10, 1920×1080 `Rgba16Float` + `Depth32Float`,
  every draw verified by pixel:

| Draws | CPU (record + finish + submit) | Per draw | GPU wait |
| --- | --- | --- | --- |
| 5,000 | 0.84 ms | 0.167 µs | 0.8 ms |
| 20,000 | 3.39 ms | 0.169 µs | 2.0 ms |
| 50,000 | 9.20 ms | 0.184 µs | 4.1 ms |

  **About 43,000–49,000 draws fit in 8 ms of CPU.** Nearly all of it is
  `encoder.finish()` (wgpu 30 encodes the pass there). One bind group with a
  dynamic offset costs the same as N bind groups. Four threads with four
  encoders: 1.2–1.4×.
- A `Queue::write_buffer` of 256 bytes **per draw** costs 1.3–1.6 µs a call
  (20,000: 28 ms); one upload of the whole 5 MB buffer costs 0.47 ms.

### 3i. Equal-depth multipass across pipelines (sub-agent) — proven, with `invariant`

`R3/e3-blockers/i/`, `out/depth-summary.txt`, `out/real-summary.txt`,
`out/blend.txt`, `out/naga-invariant.txt`; re-run
`R3/e3-blockers/i/target/release/eqdepth all R3/e3-blockers/i/out` (2 min).

**(1) What naga and wgpu do with `invariant gl_Position;`.** [source], and
confirmed by printing naga's output [measured]

| Step | Fact |
| --- | --- |
| GLSL front end | Kept: `Binding::BuiltIn(BuiltIn::Position { invariant: true })` (`naga-30.0.0/src/front/glsl/variables.rs:226-242`), the same IR as WGSL's `@invariant @builtin(position)` |
| MSL writer | `[[position, invariant]]` (`back/msl/mod.rs:650-651`); MSL 2.1 or later |
| wgpu-hal, Metal | `MTLCompileOptions.preserveInvariance = true` on macOS ≥ 11, for every library (`wgpu-hal-30.0.0/src/metal/device.rs:272-278`). Nothing else is set: **every library is compiled fast-math** (measured on a new `MTLCompileOptions`: `mathMode` fast) |
| HLSL writer | `precise float4 gl_Position : SV_Position;` (`back/hlsl/writer.rs:579-582`) |
| SPIR-V writer | `OpDecorate %gl_Position Invariant` (`back/spv/writer.rs:3181-3183`) |
| wgpu validation | Requires nothing. It only logs a warning for an `Equal` / `NotEqual` pipeline whose position is not invariant (`wgpu-core-30.0.0/src/validation.rs:1688-1707`); not for `LessEqual`, and never for the depth-writing pass |

**(2) The test.** [measured] 140,911 vertices (a bumpy slanted strip from 0.4
to 904 units, six spheres), compressed positions, 256 non-identity bones with
1 / 2 / 4 influences, 1024×1024, 12 cameras. Pass A writes depth; pass B, a
different vertex and fragment stage in another pipeline, draws with `Equal`,
write off. Vertex stage A is minimal; B is shaped like the corpus's
`static_sh` (helper chain with `inout` parameters, atmosphere maths, 7
varyings, the shared uniforms at other block offsets). 32 configurations a
row: `Depth32Float` and `Depth24Plus` × standard and reversed Z × skinned and
rigid × `mat * vec` and `vec * mat` × same and different vertex layout.

| `invariant` on | Pixels A covered | **Pixels B missed** | Depth bits differing |
| --- | --- | --- | --- |
| both stages | 248,731,600 | **0** | 0 |
| neither | 248,731,584 | **30,501,380 (12.3%)** | 30,552,556 |
| A only | 248,731,600 | 85,494,208 (34.4%) | 85,625,532 |
| B only | 248,731,584 | 86,768,148 (34.9%) | 86,893,032 |

- With it on both: 0 holes in every configuration, in all 21 pairs of 9
  differently shaped stages (FMA-inviting code, struct returns, loops, reuse
  of every intermediate), in hand-written WGSL ports, and with pass B on
  `LessEqual` (what Baboon's gen3 passes mostly use). Without it 16 of the 21
  pairs leave holes.
- **One stage with it and one without is the worst case.**
- Real translated stages: Halo 3 / ODST / Reach, `albedo` against every other
  stage of each material, 479 pairs judged: 0 holes with the qualifier.
  Without it, **15 pairs leave holes: the three Reach terrain materials
  against `static_sh`, `static_per_pixel`, `static_per_vertex`,
  `static_prt_ambient`, `imposter_static_sh`, 49% of pixels each** (`albedo`
  reaches the position through another helper than the lit stages). Halo 4
  was not run.
- Controls (qualifier on both; holes expected and found):
  `P * (V * p)` against `(P * V) * p` 57%; one matrix element moved by one
  ulp 41%; bone terms summed in the other order 0.95%.

**(3) Blending for those passes.** [measured] 16 states drawn as `Equal`-depth
pass-B draws over pass A, every covered pixel compared with arithmetic:
multiply (`Dst`, `Zero`) and its other spelling, 2× multiply, additive,
destination alpha as a specular mask (`DstAlpha`, `One`, alpha kept by
`ColorWrites::COLOR` or by the alpha blend), `OneMinusDstAlpha` as a source
factor, alpha blend with separate alpha, subtract, reverse subtract, min, max,
constant, alpha-only write. **0 wrong pixels in `Rgba16Float` (exact) and in
`Rgba8Unorm` (within 0.5/255).** No feature flag. The formats differ as
expected: float keeps destination alpha unclamped (a mask of 1.5 multiplies by
1.5), unorm clamps and rounds.

Not tested: DX12, Vulkan (the writers' output above is all); Intel / AMD Macs'
`Depth24Unorm_Stencil8`; macOS < 11 (no `preserveInvariance`); Halo 4 stages;
MSAA.

## 4. Compile cost

`R3/e4-compile/` (`compile-cost`); `quiet-scaling.txt`, `quiet-full.txt`. The
corpus's 1,196 passes (1,110 distinct pairs from 629 distinct vertex and 682
distinct fragment sources), each stage given a per-run constant that changes
its code, so no cache has seen it. Load average 2–4. [measured]

| Question | Answer |
| --- | --- |
| Does `create_render_pipeline` block? | Yes. It is synchronous (`wgpu-30.0.0/src/api/device.rs:256`); the MSL is compiled inside it (`newLibraryWithSource`, `wgpu-hal-30.0.0/src/metal/device.rs:283`; `newRenderPipelineStateWithDescriptor`, `:1751`). `create_shader_module` only stores the naga module (`:1268-1279`): 1.7 ms for a pair, against 108 ms median (p95 334, max 481) for the first pipeline [source] [measured] |
| Is there an async or deferred route in wgpu 30? | No. `create_render_pipeline_async` exists only in the browser bindings (`backend/webgpu/webgpu_sys/gen_GpuDevice.rs:298`); nothing in `src/api`. The route is worker threads: `Device` is `Send + Sync` [source] |
| Do several threads scale on Metal? | Yes, partly. 240 distinct passes, cold: **31.2 s / 23.3 s / 12.8 s / 9.6 s / 8.4 s on 1 / 2 / 4 / 8 / 10 threads** (1.0 / 1.3 / 2.4 / 3.2 / 3.7×). The whole corpus with a second blend state each (2,392 pipelines): 162.5 s on one thread, **45.9 s on eight** (3.5×). Per-pipeline time rises from 108 to 264 ms median as threads are added |
| A second pipeline of compiled stages (another blend state) | 6.7 ms median, p95 34 ms |
| Does wgpu's `PipelineCache` do anything on Metal? | No. `Features::PIPELINE_CACHE` is "Unimplemented: DX12, Metal" (`wgpu-types-30.0.1/src/features.rs:1160-1172`), not offered here, and Metal's `create_pipeline_cache` returns an empty struct (`metal/device.rs:1908-1912`) [source] |
| A second process | **3.15 s on one thread, 0.73 s on eight**, for the same 2,392 pipelines: 0.5–0.9 ms a pipeline, plus naga's 1.5–2.8 ms a pair, which nothing caches. The same again within one process: 0.72 s |
| Where the cache lives | `$(getconf DARWIN_USER_CACHE_DIR)/com.apple.metal/` for a process without a bundle identifier (a bundled app gets `<bundle id>/com.apple.metal`). It grew 61 MiB for the cold corpus and 0.0 MiB on the second run. It is the system's: wgpu neither sizes nor ships it |

**A level of about 700 materials.** [inferred] from the per-pipeline figures;
the number of pipelines is the unknown. If each material brings four passes
(albedo, a lit entry, shadow, one more) and every pass were a distinct shader
pair, that is 2,800 pipelines:

| | One thread | Eight threads |
| --- | --- | --- |
| Cold (Metal has never seen the shaders) | 2,800 × 124 ms ≈ **5.8 min** | 2,800 × 35 ms ≈ **1.6 min** |
| Warm (Metal's cache holds them) | 2,800 × 2.2 ms ≈ 6 s | ≈ 1.5 s |
| Each further state variant | 7 ms cold, 0.5 ms warm | |

Materials of one template and option set share a pair, so a real level needs
fewer; how many fewer is not measured (it needs a count of distinct
(template, options, entry, vertex type) in one level). Cold happens once per
shader text per machine and per OS update; the app cannot warm it ahead except
by compiling.

**Against OpenGL, same passes, same machine** (from the picture harness's own
timing columns; sub-agent). [measured] `R3/e2-pixeq/out/first-v1.tsv`,
`out/dx9/dx9-seed0-first-run.tsv`, `out/all-s0-seed0.tsv`

| | OpenGL compile + link | wgpu modules + pipelines |
| --- | --- | --- |
| 97 gen3 pairs, first run | 0.96 s | 0.17 s + 22.1 s |
| 59 CE / H2 pairs, first run | 0.27 s | 0.08 s + 11.1 s (median 184 ms a pipeline) |
| 1,133 gen3 pairs, every later run | 11.7 s | 1.8 s + 0.8 s |

Cold, wgpu on Metal costs some 20–40 times OpenGL's compile and link; warm,
about a quarter of it, because Apple's OpenGL keeps no program binaries
(the backend study: 0 formats) and pays the same every run. Two cautions: the
OpenGL figure stops at link and does not time the first draw; and that
Metal's cache was cold for these two first runs is likely (cached pipelines
measure 0.5 ms) but not shown.

## 5. egui integration (sub-agent) — proven, both routes

`R3/e5-egui/` (`src/scene.rs`, `route_a.rs`, `route_b.rs`, `bin/e5.rs`,
`bin/shot.rs`), outputs `out/route-a.txt`, `out/route-b.txt`,
`out/route-a-window.png`; run `R3/e5-egui/run-all.sh` (each run opens a window
for about 2 s). I opened `route-a-window.png`: the lit, textured sphere and
box sit in the central panel beside the sliders, with an egui window over
them.

**Options needed.** Baboon's eframe line with `glow` swapped for `wgpu`; no
backend feature named. [measured]

```rust
let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
setup.device_descriptor = Arc::new(|adapter| wgpu::DeviceDescriptor {
    required_features: WANTED & adapter.features(),
    required_limits: adapter.limits(), ..Default::default() });
eframe::NativeOptions {
    renderer: eframe::Renderer::Wgpu,
    multisampling: 0, depth_buffer: 0, stencil_buffer: 0,
    wgpu_options: egui_wgpu::WgpuConfiguration {
        surface: egui_wgpu::SurfaceConfig { present_mode: wgpu::PresentMode::AutoVsync,
                                            desired_maximum_frame_latency: Some(1) },
        wgpu_setup: setup.into(), ..Default::default() },
    ..Default::default()
}
```

Printed: adapter "Apple M5" / Metal; target format **`Bgra8Unorm`**; all asked
features granted (`TEXTURE_COMPRESSION_BC`, `POLYGON_MODE_LINE`,
`DEPTH32FLOAT_STENCIL8`, `RG11B10UFLOAT_RENDERABLE`, `FLOAT32_FILTERABLE`,
`TIMESTAMP_QUERY`, `DEPTH_CLIP_CONTROL`, `INDIRECT_FIRST_INSTANCE`,
`TEXTURE_FORMAT_16BIT_NORM`).

**Code shape.**

```rust
// handles: cc.wgpu_render_state / frame.wgpu_render_state() -> egui_wgpu::RenderState
//   { adapter, instance, device, queue, target_format, renderer: Arc<RwLock<Renderer>> }

// Route A: a paint callback; the object is made per frame, Send + Sync + 'static
impl egui_wgpu::CallbackTrait for PreviewCallback {
    fn prepare(&self, device: &wgpu::Device, queue: &wgpu::Queue, screen: &ScreenDescriptor,
               egui_encoder: &mut wgpu::CommandEncoder, resources: &mut CallbackResources)
               -> Vec<wgpu::CommandBuffer>;   // own HDR pass + tone-map pass, own targets
    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>,
             resources: &CallbackResources);  // one textured triangle into egui's pass
}
// ui.painter().add(egui_wgpu::Callback::new_paint_callback(rect, PreviewCallback { .. }));

// Route B: render in `ui`, show as an image
let id = rs.renderer.write().register_native_texture(&rs.device, &ldr_view, FilterMode::Nearest);
scene.render(&rs.queue, &mut encoder, &targets, params);  rs.queue.submit([encoder.finish()]);
egui::Image::new(SizedTexture::new(id, rect.size())).paint_at(ui, rect);
```

**Results.** [measured]

| | Route A (callback) | Route B (registered texture) |
| --- | --- | --- |
| Read-back of own targets, 1448×1328 | sha256 `7d812334…8827` (tone-mapped), `d2424024…56c4` (HDR) | **the same two hashes** |
| Window screenshot against the offscreen target | 426,816 of 426,816 pixels identical | the same |
| Latency | None: the picture in the window is the frame's own (moving the change one frame later makes 55,112 pixels differ) | None |
| Submission | `prepare` runs before egui's pass, on egui's encoder; one `queue.submit` with egui's (`egui-wgpu/src/winit.rs:580-586, 760-762`) | Its own submit during `ui`, before egui's; 0.1–0.3 ms more CPU |
| Frame interval, AutoVsync / Immediate | 16.68 ms / 2.9 ms | 16.66 ms / 2.5 ms |
| Preview's CPU a frame | 0.006–0.035 ms | 0.10–0.29 ms |
| Clipped by a scroll area, covered by an egui window | yes | yes |
| Resize | Targets remade for the new pixel size: 0.02–0.13 ms | 0.06–0.18 ms; the texture id survives |

The windowless whole-app render that `src/app/tests/shots.rs` needs also
works: `RenderState::create(.., None, ..)`, `tessellate`,
`Renderer::update_buffers`, a pass on an own texture, read-back; three paints
gave one hash (`R3/e5-egui/src/bin/shot.rs`, `out/shot.txt`).

**Which route.** Both work and the renderer behind them is the same code.
The sub-agent's reading: route A with own targets for the live preview (one
submit, renders only when painted, its shapes replay into a fresh `Renderer`
as the record-then-shoot tests need); route B where the picture must exist
apart from painting (thumbnails, snapshots) or where the preview's state
cannot be `Send + Sync`.

**Awkward, in order of how much it would bite.**

1. **A validation error aborts the process** when it happens inside a winit
   callback: `PresentMode::Mailbox` (unsupported here: only Fifo and
   Immediate) exited with 134.
2. **Colour space.** The surface is `Bgra8Unorm` and egui treats it as gamma
   space: bytes written in `paint` are shown as they are, so the last shader
   must sRGB-encode; on an sRGB surface egui switches path, so a `paint`
   pipeline branches on `target_format.is_srgb()`
   (`egui-wgpu/src/renderer.rs:435-440`). A registered texture is sampled raw
   and blended premultiplied.
3. **Route A is tied to egui's pass**: its `paint` pipeline must match
   `multisampling` and the depth format from `depth_buffer`, or wgpu panics
   ("Incompatible sample count", "Incompatible depth-stencil attachment
   format"). With own targets, `depth_buffer: 0` and the coupling is gone.
4. `prepare` can run without `paint` (no surface frame acquired).
5. Before macOS shows the window the surface reports `Occluded` and a
   continuously repainting app spins (128 frames at 0.1 ms).
6. After a programmatic window resize `ui` ran twice a refresh in 3 of 3
   stand-alone runs, not in 5 later ones. Cause not established.
7. `CallbackTrait: Send + Sync + 'static`; one type map for all viewports.
   One `RenderState` / device for every window. No device-loss handling was
   found in eframe or egui-wgpu.
8. The fork's names differ from upstream's docs: `on_surface_status`,
   `ctx.request_screenshot(closure)`.
9. Build: 40.6 s clean release, 13.8 MB binary (10.7 MB stripped). `glutin`
   and `egui_glow` leave the tree; on Windows and Linux wgpu-hal's GL backend
   brings glow 0.17 back unless `wgpu_no_default_features` names the backends.

**The three touch points outside the preview.** `startup.rs:96-103` →
`Renderer::Wgpu` + `wgpu_options`, `depth_buffer` 0; `on_exit` →
`fn on_exit(&mut self)` (compiled and ran); `tests/shots.rs` → the windowless
render above. The fork's one commit is no longer needed.

## 6. Headless tests (sub-agent) — proven on Metal; runners unproven

`R3/e5-egui/src/bin/e6.rs`, `tests/headless.rs`, `out/e6-full.txt`,
`out/e6-processes.txt`. [measured]

- No window, no display handle, `compatible_surface: None`: three frames
  (640×400, float target, trilinear mipmapped texture, `fwidth`) drawn and
  read back give **the same hashes** in 12 sequential and 12 concurrent
  processes, 8 threads with a device each, 8 threads sharing one device, and
  100 redraws with another frame drawn between. No `glFinish` analogue was
  needed.
- `cargo test`: 5 golden-hash tests pass in release and debug, off the main
  thread; one is a disagreeing case.
- Device creation: 13–17 ms for the first in a process, 0.3–0.7 ms after.
- macOS has no software adapter: `force_fallback_adapter: true` is refused.
- A hazard that is not wgpu's: debug and release builds first gave different
  HDR hashes because the test's own `f32` `sin` / `cos` differed in 358 vertex
  bytes. Any gate hashing a float target is exposed to CPU-side float maths.

**What CI runners would offer. None of this was run.**

| Runner | Adapter | Notes |
| --- | --- | --- |
| `macos-latest` | Metal on Apple's paravirtual device | wgpu's own `gpu-test` job runs on a macOS runner with nothing provisioned; known breakage there: depth `clear_texture` crashes (wgpu issue 5016), Metal shader validation "entirely broken in the paravirtualized CI environment", `egui_kittest` polls with a 10 s timeout for "occasional infinite waits" [web: `raw.githubusercontent.com/gfx-rs/wgpu/v30.0.0/.github/workflows/ci.yml`] [source: fork `egui_kittest/src/wgpu.rs:10-16`] |
| `windows-latest` | DX12 on WARP ("Microsoft Basic Render Driver", `DeviceType::Cpu`) | Present in DXGI without installing anything; every feature asked in §5 is in wgpu's "always on DX12" set (`wgpu-hal-30.0.0/src/dx12/adapter.rs:459-485`). `Dx12Compiler::Auto` tries static DXC, then `dxcompiler.dll`, then FXC (`dx12/instance.rs:64-86`). wgpu's CI installs a newer WARP and DXC 1.8 [web: same workflow; `learn.microsoft.com/en-us/windows/win32/direct3darticles/directx-warp`] |
| `ubuntu-latest` | Nothing out of the box | Vulkan through Mesa's lavapipe from `mesa-vulkan-drivers`; wgpu hides a Vulkan driver whose conformance version is 0 unless `WGPU_ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER` is set (`vulkan/adapter.rs:2310-2326`). Or wgpu's GL backend on llvmpipe through EGL, with 16 texture units, BC only with three extensions, `POLYGON_MODE_LINE` only on desktop GL (`gles/adapter.rs:530-559, 632-634`) [source] |

Selection: `request_adapter` ranks discrete, integrated, other, virtual, CPU;
`force_fallback_adapter` keeps only CPU adapters
(`wgpu-core-30.0.0/src/instance.rs:511-526, 571-600`). `WGPU_BACKEND`,
`WGPU_DX12_COMPILER` are read only through `with_env()` / `from_env()`;
`InstanceDescriptor::new_without_display_handle()` reads no environment.
[source]

Golden hashes will not match across Metal, WARP and lavapipe; goldens would be
per adapter. [inferred]

## 7. Windows and Linux, as far as this machine allows

### 7.1 SPIR-V — proven valid

`spirv-val --target-env vulkan1.1` (SPIRV-Tools v2026.3) on every module naga
wrote: 365 + 7 + 118 + 2,464 = **2,954 of 2,954 valid**. [measured]
`R3/e1-corpus/*-spirv-val.txt`. Whether a Vulkan driver compiles and draws
them is not shown by this.

### 7.2 HLSL through real DXC (sub-agent) — proven for DXC

`R3/e7-ci/dxc/` (`run.sh`, about 3 min), `out/summary.txt`,
`out/hlsl/**` (the exact text handed to DXC). The compiler is the prebuilt
static DXC of `mach-dxcompiler-rs` 0.1.8 for `aarch64-macos` — the crate
wgpu-hal links for its `static-dxc` feature — reporting version 1.7.2308.
[measured]

- naga's HLSL writer was driven as wgpu-hal's DX12 backend drives it
  (`wgpu-hal-30.0.0/src/dx12/device.rs:328-395, 1481-1500`): the same
  `hlsl::Options` (sampler heap, special constants binding, `restrict_indexing`,
  `force_loop_bounding`), the fragment entry point passed when writing a
  paired vertex stage, bind targets derived as wgpu derives an implicit
  layout; and DXC was given wgpu-hal's arguments
  (`-E main -T {vs|ps}_6_0 -HV 2018 -no-warnings -Ges`,
  `dx12/shader_compilation.rs:382-419`). Approximated: the layouts are derived,
  not Baboon's; the binary is the macOS build.
- **2,836 of 2,836 stages compile** (365 `glsl-all`, 7 extras, 2,464 corpus;
  every family incl. Halo CE 11 and Halo 2 48), at `_6_0`, at `_6_0` with
  `-Zi -Od`, at `_6_7`, and with naga's runtime checks off. No naga HLSL-writer
  error, no DXC error. That run was on the rewrite before fixes b3 and b4; I
  re-ran the tool on the final sets and added the CE / H2 pairs (vertex stages
  written against their fragment partner): **2,954 of 2,954**, the same four
  configurations (`R3/e7-ci/dxc/out-p3/results.json`).
- DXC's validator runs in this build and the containers are hashed; for all
  1,196 pairs every pixel-shader input has a matching vertex-shader output in
  the compiled signatures.
- Controls: an injected undeclared identifier fails all stages it is put in;
  a fragment stage with 33 inputs aborts the compiler process.
- Median 32 ms a stage (max 380 ms).

How DX12 would compile, [source]: `Dx12Compiler::Auto` is the default
(`wgpu-types-30.0.1/src/backend.rs:778-857`) and egui-wgpu keeps it: static
DXC if the `static-dxc` feature is on (Windows x86_64 MSVC only; not in
wgpu's defaults, not in Baboon's lock), else a loadable `dxcompiler.dll`
(documented minimum 1.8.2502), **else FXC** at `vs_5_1` / `ps_5_1`. The HLSL
text is byte-identical at shader models 5.1, 6.0 and 6.7 for all 2,836 stages
[measured], so `out/hlsl/**` is also what FXC would be handed. On a Windows
machine with a Vulkan driver, wgpu's default order picks Vulkan before DX12
(`wgpu-core-30.0.0/src/instance.rs:84-92, 570-584`).

### 7.3 What could not be checked here

| Not checked | Why | The risk, counted |
| --- | --- | --- |
| **FXC** acceptance | `d3dcompiler_47.dll` is Windows-only; this DXC refuses `ps_5_1` | naga does not enforce derivative uniformity for GLSL input (`naga-30.0.0/src/valid/analyzer.rs:22, 32-33`). Of 1,440 fragment stages, **34 call an implicit-derivative sample inside a loop** (29 translated, with a uniform loop bound: Halo 3 / ODST cortana, ODST / Reach halogram, Reach fur) and 770 inside an `if`; 38 `dynamic_light` vertex stages store through a dynamic vector index inside a loop. FXC is known for errors on such shapes (X3570, X4014, X3500); whether it raises them here is [inferred], not established. DXC accepts them |
| The Windows DXC binaries | Not run | The 33-input abort and a crash on thread teardown seen in the macOS build |
| D3D12 pipeline-state creation, root signatures, the runtime's DXIL checks | No D3D12 device | — |
| Vulkan drivers (Mesa, NVIDIA, AMD, Intel) taking the SPIR-V | No Vulkan driver on this Mac | — |
| wgpu's GL backend | Not run | Lower limits (16 texture units); naga's GLSL *writer* was not exercised |
| Any picture on Windows or Linux | — | — |
| Uniform block size against DX12's 65,536-byte binding limit | Computed, not run | Largest block 14,848 bytes: within it [measured] |

### 7.4 The crate that would settle it (prepared, not run anywhere but here)

`R3/e7-ci/wgpu-corpus-ci/` (`README.md`, `src/main.rs`, `Cargo.lock`,
`shaders/`: 15 MB). For every adapter wgpu finds it prints the adapter,
driver, limits and features, draws and reads back one triangle, then creates a
render pipeline for each of **628 bundled shader sets** (197 gen3 passes:
every 8th, all 45 that needed a fix, 9 depth-only; all 59 CE / H2 pairs; 372
single stages with a generated partner) under validation and internal error
scopes, and prints made / tried per family with every distinct failure; exit
status 0 only if all pass. `WGPU_DX12_COMPILER=fxc` and `=static` (with
`--features static-dxc`) run the two DX12 compilers. The README has the
commands and a workflow for `windows-latest`, `ubuntu-latest` (Mesa packages)
and `macos-latest`. On this Mac: **628 of 628 on Metal**
(`R3/e7-ci/ci-run-macos.txt`). Its Windows and Linux builds are untried.

## 8. What a port must handle: every blocker and semantic difference found

None of these stops the move. Each is something the current OpenGL code gets
for free or differently.

| # | Finding | Where shown | What to do |
| --- | --- | --- | --- |
| 1 | naga's MSL writer mis-lays std140 arrays of scalars and 2-vectors, silently (Metal only) | §1.3 b3, §2.4 class 4 | No such arrays in uniform blocks: `vec4` arrays |
| 2 | naga truncates a 2D-array layer; OpenGL rounds | b4, class 1 | `floor(z + 0.5)` in the shader |
| 3 | `invariant gl_Position` is required for shared depth, on every stage; one stage without it is worse than none | §3i | Enforce it; wgpu warns only for `Equal` |
| 4 | Metal libraries are compiled fast-math with `preserveInvariance`, and wgpu 30 has no switch for either. Against Apple's OpenGL an invariant clip position differs in the last bits | §2.4 class 5, §2.5 class 3b, §3i | NaN / Inf edge cases differ from OpenGL; isolated texels flip; pictures are not bit-equal |
| 5 | Unassigned locals: zero on wgpu, garbage on OpenGL | b5 | Fix the emitter (a bug today) |
| 6 | Mip choice in 2×2 blocks at triangle edges differs under trilinear filtering; cause unknown | class 6 | None found; isolated pixels |
| 7 | wgpu's native orientation is not pixel-equal to OpenGL's | §2.2 | Keep OpenGL clip space by the two appended lines and `FrontFace::Cw`, or re-bless |
| 8 | Occlusion queries are 0 / 1 | §3g | The resolve pass of §3a |
| 9 | 16 samplers a stage; default 16 sampled textures a stage | b2, §3f | Sampler objects by state; raise `required_limits` |
| 10 | Depth bias is integer pipeline state whose unit depends on depth for float buffers | §3g | Re-derive the decal and overlay biases |
| 11 | No constant-alpha blend factor | §3g | Constant (a, a, a, a) |
| 12 | BC1–BC5 hardware decode ≠ CPU decode (≤ 2/255); BC base size must be a multiple of 4 | §3d | Expect new hashes; pad or CPU-decode odd sizes |
| 13 | `Depth24Plus` is float on Apple silicon, 24-bit unorm on DX12 | §3c | Name `Depth32Float(Stencil8)` |
| 14 | No mip-generation call; no scaled blit; partial depth copies refused | §3g | Downsample passes; draws |
| 15 | `Rgba8Snorm` as a target needs a native-only feature | §3g | Ask for it, or another format |
| 16 | `gl_InstanceIndex` includes `first_instance`; both indices are `uint` | §3b | `int(…)`; mind base instance |
| 17 | An indirect draw's `first_instance` is dropped silently without `INDIRECT_FIRST_INSTANCE` | §3h | Request the feature |
| 18 | Per-draw `Queue::write_buffer` is 1.3–1.6 µs a call | §3h | One upload a frame, dynamic offsets |
| 19 | Cold pipeline compiles block: 124 ms each | §4 | Worker threads; a loading state |
| 20 | A validation error inside a winit callback aborts; surface is gamma-space `Bgra8Unorm` | §5 | Error scopes around what can fail; encode in the last pass |
| 21 | 40 corpus passes cannot link in OpenGL today at all (25 over 16 texture units, 15 `_centroid`) | §2.3 | They work on wgpu with b1, b2 |
| 22 | Timestamps only at pass boundaries on Apple GPUs | §3g | Per-pass timing |

## 9. Not proven

- **Everything at run time on Windows and Linux**: FXC, D3D12 pipeline and
  root-signature creation, Vulkan and GL drivers, any picture, timings, cold
  compile cost, the hosted runners' adapters and their features. The crate of
  §7.4 settles pipeline creation; pictures need a machine with a GPU.
- **Pixel identity with OpenGL** (§2): disproved as stated; what holds is
  agreement within 1e-3 for 86–96% of gen3 pairs and classed, small differences
  for the rest (for CE and H2: identical coverage and a few flipped pixels).
  The class-6 mechanism and the arithmetic step behind class 3b are not known.
- **Halo CE and Halo 2 as Baboon pairs them.** The 59 pairs are my pairing by
  interface; two of them are black for any input.
- **Halo 4 in the equal-depth test** (§3i) and Halo 4 pictures with real
  per-vertex inputs.
- **Baboon's own shader pairs.** The gen3 corpus is the emitter's raw output,
  without `pass.rs`'s patches; `glsl-all` has the patched stages but not their
  pairing, so those 210 stages were accepted (§1) but not drawn (§2).
- **Sampler states on real materials** grouping into 16 a stage (§3f).
- **A level's pipeline count** (§4), so the level compile figure is a formula.
- **The pipeline-state model**: turning the imperative `PassState` into
  pipeline keys was not attempted; only that each state exists (§3g, §3i).
- **eframe's wgpu backend under Baboon's own use** (several viewports, tiles,
  repaint rules), and its resize pacing oddity (§5).
- **Intel and AMD Macs** (`Depth24Unorm_Stencil8`, another Metal compiler),
  macOS before 11, wgpu's GL fallback backend, MSAA scene depth, tessellation
  (absent from wgpu; Halo 3's water), dual-source blending, render bundles.
- **Newer naga / wgpu**: whether findings 1 and 2 of §8 are fixed after 30.0.0
  was not checked.

## 10. Where the evidence is

All under `/private/tmp/claude-501/s/040677744439/scratchpad/r3-wgpu/`.

| Folder | What |
| --- | --- |
| `e1-corpus/` | `rewrite2.py`, `check/` (corpus-check), `summarize.py`, `spirv_val.sh`; rewritten sets `all-p3`, `extras-p3`, `dx9-pairs-p3`, `corpus-p3` (earlier passes `-p1`, `-p2`) each with naga's WGSL / MSL / HLSL / SPIR-V beside every stage; `*-results.json`, `all-results.tsv`, `*-spirv-val.txt`, `*-glslang.txt`; `dx9-pairs-src/` (the CE / H2 pairs as OpenGL sources) |
| `e2-pixeq/` | The OpenGL-against-wgpu harness, `run_all.sh`, `out/report-s*.txt`, `out/all-s*.tsv`, `out/classes-*.tsv`, `out/look/` (pictures), `lab/` (probes), `rewrite_e2.py` |
| `e3-blockers/abcd/` | `a_flare`, `b_buftex`, `c_revz`, `d_bc` and their `.txt` / `.tsv` |
| `e3-blockers/efgh/` | `e_instances`, `f_samplers`, `g_features`, `h_draws`; `out/*.txt` (`*.quiet.txt` are the quiet re-runs) |
| `e3-blockers/i/` | `eqdepth/` and `out/` (depth, blend, real-stage and naga-output files, pictures) |
| `e4-compile/` | `compile-cost`; `quiet-scaling.txt`, `quiet-full.txt`, `underload-scaling.txt` |
| `e5-egui/` | The eframe app, the windowless shot, the headless tests; `out/` |
| `e7-ci/` | `wgpu-corpus-ci/` (the CI crate and README), `make_sample.py`, `ci-run-macos.txt`, `dxc/` (the DXC experiment, `fxc-check.ps1` untested) |
