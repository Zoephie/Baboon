# 6 — Halo 2 MCC's compiled pixel shaders, converted at run time (2026-12-09)

**The question.** Can the `ps_5_0` blobs that Halo 2 MCC ships with no kit source (fog, bloom, gamma, decals and the rest) be converted while Baboon runs into shaders that wgpu 30 / naga 30 accept, faithfully enough to replace the hand-written stand-ins?

## Verdict and recommendation

**Yes.** A small native Rust translator (DXBC → WGSL text → naga → wgpu) handles every one of the 51 unique blobs. naga validates all 51, and on this Mac Metal builds a pipeline for each `[measured]`. On random inputs, the converted pixel shaders give the same output as an independent DXBC interpreter. They also match the formulas that round 3 read out of the engine. The few differences each have a measured cause: GPU filtering precision, and a deliberately bit-sensitive depth digit (§5).

**Recommended route: (a), a native translator that emits WGSL text.** The blobs use only 25 SM4/5 instruction opcodes, plus 9 kinds of declaration. There is no `discard`, no derivative, no depth output, no gather, no UAV and no explicit-LOD sample. Every resource is a float `Texture2D` with a default sampler, and every interpolant is `linear`. The prototype's decoder and emitter come to about 1,080 lines of Rust (plus a 440-line test harness). A production version, with a role manifest, Baboon's binding conventions and tests, is roughly **2,000–2,500 lines** `[inferred]`. It adds no dependencies beyond what Baboon will already link (naga, wgpu, sha2). The blobs are read from the user's own kit executables and identified by container checksum, not by address (§4).

Route (b), vkd3d-shader, is LGPL-2.1+ C with about 37,000 lines in the relevant files. It needs Bison ≥ 3, and its SPIR-V would go through naga's least-exercised front end. It is far more machinery than 51 short shaders need (§3).

---

## 0. Sources, marks, what ran

| Mark | Meaning |
|---|---|
| `[read]` | Decompiled or disassembled in `M` = `~/Halo/halo2_mcc/halo2_tag_test.exe.i64`, through the ida_bridge |
| `[blob]` | Read from the DXBC containers themselves (my Rust decoder and the session-3 `sm4dis.py`) |
| `[measured]` | Run on this machine (Apple M5, macOS 27.2, Metal) for this report |
| `[web]` | A public page, named |
| `[inferred]` | Reasoned from the above |

- **Background read, not redone:** 3-h2-carryover §1, §3.1–3.3, §8.4 and appendix A; 4-h2-digest; 3-wgpu-proof.
- **Prototype crate** (its own `[workspace]`, Baboon's wgpu 30.0.0 / naga 30.0.0 lock, built `--release --offline`): `/Users/camden/Source/Baboon-local/todo/scenario-preview/h2-dxbc/proto/`.
  - `src/dxbc.rs` (584 lines): container, checksum, RDEF, signatures, SM4/5 tokens.
  - `src/wgsl.rs` (491 lines): emitter and fingerprint.
  - `src/main.rs` (439 lines): `scan`, `translate`, `run`.
- **Proof scripts and reports, kept:** `/Users/camden/Source/Baboon-local/todo/scenario-preview/h2-dxbc/proof/`.
  - `py/dxbcscan.py`: the container scanner.
  - `py/interp.py`: the reference interpreter.
  - `py/formulas.py`: the engine formulas.
  - `wgsl/` (the 51 generated `.wgsl` files and `translate.json`), `listings/`, and the `*-report.json` files.
- The raw render dumps (15 MB and 4 MB) stayed in `/private/tmp/claude-501/s/356252300144/scratchpad/h2-dxbc/`.
- **Download:** the vkd3d 2.2 source tarball (and its `.sign`, not checked) went to `/Users/camden/Source/Baboon-local/todo/scenario-preview/h2-dxbc/vkd3d/`. Its `configure` script ran there, and `make` stopped at Bison (§3b). Nothing else was fetched.
- **IDA:** only `halo2_tag_test.exe.i64` was opened, through the bridge. 13 functions were renamed (list in §1.3), the database was saved and closed, and `bridge.py ls` reports none open. No other database was opened.
- **Repo:** no cargo or git ran in Baboon or blam-tags. Nothing in the kit was changed.

---

## 1. Inventory

### 1.1 Where they are `[blob]` `[measured]`

- `halo2_tag_test.exe` holds **113** DXBC containers. Each one passes its own container checksum (the MD5-variant, implemented here in Python and in Rust).
- By SHA-256 they are **51 unique**. The 51 match last session's extraction byte for byte, and the file names (addresses) match where the containers sit (PE image base `0x400000`).
- Many copies are dead duplicates with no pointer to them. They are header arrays compiled into several translation units `[inferred]`.
- The tables below were found by scanning `.rdata`/`.data` for dwords equal to each blob's address. I then took the IDA cross-references to each table to find its creator.

### 1.2 Every unique blob

"Need" = whether a level preview needs it. "Kit" = whether a kit `.psh` covers it. That was checked by a file-name search of all 521 `rasterizer\pixel_shaders_dx9\*.psh` for bloom/gamma/fog/decal/flare/sun/widget/weather/rain/snow/screen/copy/blur/text/hud/motion/load/dof/depth/fade/tint.

| Blob (first copy) | SHA-256 | Table [index] → creator `[read]` | What it does `[blob]` | Need | Kit |
|---|---|---|---|---|---|
| `d780f0` | 5aa8e391d658 | `0xEBC55C`[0] → `rasterizer_fog_create_pixel_shaders` | atmospheric fog (3-h2 §1.2 row 0) | **yes** | no |
| `d787a8` | 16db6687df2b | fog [1] | patchy composite, colour | **yes** | no |
| `d78de8` | 99d7596b3855 | fog [2] | patchy composite, density only | never selected (3-h2 §1.7) | no |
| `d793d0` | 4c437875ec5e | fog [3] | patchy composite, separate layer depths | **yes** | no |
| `d79ad8` | f820edd3b7e1 | fog [4] | as [3] without colour | never selected | no |
| `d7a1c0` | 9f0988c204a5 | fog [5] | density from texaccum blue | never selected | no |
| `d7a610` | b239acc80a0d | fog [6] | patchy layers, union | **yes** | no |
| `d7ad08` | 165adf6620cf | fog [7] | patchy layers, separate | **yes** | no |
| `d7b310` | 6be5ff174c00 | fog [8] | sky fog, `out = c0` | **yes** | no |
| `d83010` | a0ce6fadea3d | `0xEBC81C`[0] → `rasterizer_bloom_create_pixel_shaders` | 4-tap blur, `filter_kernel[4]`, a loop with a dynamic constant index | **yes** | no |
| `d83558` | 4b21eb0ec77e | bloom [1] | 16-tap blur, `filter_kernel[16]`, loop | no (blur mode 2 is never set; shadow blur) | no |
| `d83a58` | 6dd76a88e375 | bloom [2] | bloom threshold, 4 diagonal taps | **yes** | no |
| `d84128` | c0c3da0c89c8 | bloom [3] | bloom composite; `o0.w = 0` | **yes** | no |
| `d84628` | 0dadc412daad | bloom [4] | threshold variant | no user (3-h2 §3.2) | no |
| `d84ba8` | 027129665ab6 | bloom [5] | depth of field: depth digits, a branch on `camera_center_depth < 0`, one `div` | no | no |
| `d63ff8` | e339f7b62709 | `0xEBC834`[0] → `rasterizer_screen_effect_create_pixel_shaders` | screen flash (tint / darken / min-max-invert); drawn by `rasterizer_screen_flash_draw` (types 1–6) | no (gameplay) | no |
| `d644a0` | 16190a39542c | screen [1] | copy | **yes** (bloom downsample) | trivial |
| `d64800` | 26346957460a | screen [2] | fade: `tex × fade` | no | no |
| `d64c40` | 31eba833e7a6 | screen [3] | gamma: `pow(rgb, c0.x) + c0.y` (as `exp2(log2·)`) | **yes** | no |
| `d650d8` | aeb4b68027e6 | screen [4] | `out = (0,0,0,1)` | no user found | — |
| `d652a0` | 5e080475d5e7 | screen [5] | `out = 0` | no user found | — |
| `d76620` | 5b8a82760282 | `0xEBC4FC`[0] → `rasterizer_decals_create_resources` | decal "add" (layer 5) | **yes** | no |
| `d76a68` | a6ed40dc7a8a | decals [1] | decal "error", `(0,0,1,0)` | debug only | — |
| `d76c30` | 5535d2ad4b83 | decals [2] | lit alpha-blend (layers 0, 1) | **yes** | no |
| `d76ff0` | 610feb8234cc | decals [3] | max (layer 4) | **yes** | no |
| `d77398` | 35e5282a6420 | decals [4] | double multiply / multiply (layers 2, 3; `decal_scalar` 0.5 / 1.0) | **yes** | no |
| `cb9f20` | 63a32ab2ee0f | `0xEBC4CC`[0] → `rasterizer_lens_flares_create_pixel_shaders` | lens flare: `tex·color0 + (1−color0)·tint.w·tex⁸`, alpha = `color0.a` | yes, if the preview draws lens flares | no |
| `cba758` | f5519c838308 | lens flares [2] | `sunTexture`: `tex.a × (4,4,4,1.506)` | same | no |
| `cbaaf0` | 8e2410bdb9af | lens flares [3] | `sunshine`: four taps in two pairs, weighted by `COLOR0.a` | same | no |
| `cbb008` | 9118e2df9bc4 | lens flares [4] | tinted texture, alpha = `COLOR0.a` | same | no |
| `cba470` | a7f95dc43e29 | lens flares [1], text [1], loading [3], weather [1], debug [1] | `out = COLOR0` | yes (shared) | trivial |
| `cbcbc8` | 73ac4b36591e | `0xE953EC`[0] → `particle_system_lite_create_pixel_shaders` (weather) | `t3 × COLOR0` | yes, if weather is drawn | no |
| `cbd248` | db75adb6a13d | weather [2] | rain/snow: three masked layers, depth-digit fade | same | no |
| `d80890` | 1484a53a73b5 | `0xEBC7FC`[0] → `rasterizer_widget_create_pixel_shaders` | `widget_additive_simple` | likely (object widgets) `[inferred]` | no |
| `d80c20` | fc627d45d539 | widget [1] | `widget_opaque_flatshaded` | same | no |
| `d80fc8` | d49de96fd434 | widget [2] | `widget_multiply`, two textures | same | no |
| `d814e8` | 94c116681179 | widget [3] | `widget_light_volume` | same | no |
| `d68d20` | 903307a08f19 | `0xEB9B70` → `rasterizer_default_pixel_shader_create` (lazy) | depth as colour digits from `TEXCOORD7.w / zwriteout.z` | covered: every shader-system `.psh` writes the same digits (3-h2 §1.5) | in effect |
| `d71130` | db5c03b6148c | `0xEBC280`[0] → `rasterizer_text_initialize` | text | no | no |
| `d71af0` | b19d717bb30e | `0xEBC288`[0] → `rasterizer_dynavobgeom_create_pixel_shaders` | three tinted layers with blend flags | no (interface `[inferred]`) | no |
| `d72748` | 21808353a597 | dynavobgeom [1] | `nonlinear / basicblend / muladd / alphathingy / doblend` | no | no |
| `d69b20` | 6b71309de6ac | `0xEB9C34`[0] → `rasterizer_loading_initialize` | loading screen | no | no |
| `d69ec8` | a93480083eb5 | loading [1] | loading, `intensity` | no | no |
| `d6a328` | df81a81c72c3 | loading [2] | loading, `fade` | no | no |
| `d70128` | 20c838c3315d | `0xEBC1D0`[0] → `rasterizer_debug_create_pixel_shaders` | debug lines | no | no |
| `d8a900`, `d8ad60`, `d8b1d8`, `d8b610` | b861b5a499c2, 760b8636f257, e320585a3233, 7466baf70054 | `0xEBC92C`[0..3] → `rasterizer_motion_sensor_initialize` | motion sensor, `hud_fade` | no (HUD) | no |
| `d8bfc0`, `d8c808` (`vs_5_0`) | e801271bc1c0, 22921647e3c4 | `0xEBC940` / `0xEBC94C` (12-byte rows) → `rasterizer_vertex_shaders_initialize` | built-in vertex shaders: `c[208]`, a 4×4 transform from `c177..c180`, outputs `o1..o10` | no (kit vertex sources exist) | — |

The sum is 9 + 6 + 6 + 5 + 4 (lens) + 1 (`cba470`) + 2 (weather) + 4 (widget) + 1 + 1 + 2 + 3 + 1 + 4 + 2 = **51**.

What a level preview needs:
- **Fog:** the 6 that run.
- **Bloom:** threshold, 4-tap blur, composite, plus the copy.
- **Gamma.**
- **Decals:** 4 (5 with "error").
- **Probably:** lens flares (4 plus `cba470`), weather (2) and widgets (4).

That is about 26.

**Screen effects:** the scenario's `screen_effect` tags do **not** use these blobs. The kit ships their passes as source (`effects_screen_effects_desaturate`, `..._copy_fb_to_texaccum`, `..._copy_texaccum_to_fb`, sniper scope) `[tag: file names]`. The blob table drives only the copy, the fade, gamma and the gameplay screen flash.
- The callers of `rasterizer_screen_effect_set_pixel_shader` pass 1 (copy), 2 (fade) and 3 (gamma); index 0 is bound directly by `rasterizer_screen_flash_draw` `[read]`.
- Indices 4 and 5 have no other cross-reference.

### 1.3 Functions named in `M` this round `[read]`

| Address | Name |
|---|---|
| `0x940DE0` / `0x940F30` | rasterizer_screen_effect_create_pixel_shaders / rasterizer_screen_flash_draw |
| `0x937650` / `0x92D720` | rasterizer_widget_create_pixel_shaders / rasterizer_lens_flares_create_pixel_shaders |
| `0x6AE2D0` | particle_system_lite_create_pixel_shaders |
| `0x9258B0` / `0x925A70` | rasterizer_text_initialize / rasterizer_dynavobgeom_create_pixel_shaders |
| `0x923670` / `0x951230` | rasterizer_debug_create_pixel_shaders / rasterizer_motion_sensor_initialize |
| `0x9515D0` / `0x91B2E0` | rasterizer_vertex_shaders_initialize / rasterizer_loading_initialize |
| `0x92F870` / `0x915D30` | rasterizer_decals_create_resources / rasterizer_default_pixel_shader_create |

Each name comes from the function's own assertion text: the source path, or the `CreatePixelShader(rasterizer_widget[i], …)` / `rasterizer_text[i]` strings. The one exception is `0x915D30`: it lazily creates the `pShaderBytecode` shader, and the name says what it does.

---

## 2. What the conversion must handle `[blob]`

All 51 were disassembled twice: by `sm4dis.py`, unchanged (its output is identical to last session's listings), and by the new Rust decoder. The Rust decoder checks every instruction's length and refuses any token it does not know.

**Opcodes** (number of blobs that use each):

| Group | Opcodes |
|---|---|
| Float ALU | `mul` 40, `mov` 34, `add` 22, `mad` 20, `max` 7, `dp3` 4 (+ `_sat` 5), `dp4` 3, `dp2` 2, `div` 2, `frc` 1, `round_ni` 1, `exp` 1, `log` 1, `movc` 1, `lt` 2 |
| Saturate modifier | on `mul`, `mad`, `add`, `dp3` |
| Integer | `iadd` 2, `ige` 2: the two blur loop counters only; the immediates are just `1`, `4`, `16` |
| Flow | `loop` / `breakc_nz` / `endloop` 2 (blurs); `if_nz` / `else` / `endif` 1 (depth of field, uniform condition from a cbuffer); `ret` |
| Texture | `sample` only (implicit LOD), 66 uses in 41 blobs. Never `sample_l/b/d/c`, `ld`, `gather`, `resinfo`; no sample offsets. Two implicit-LOD samples sit in non-straight-line code: inside the blur loops, and inside the depth-of-field `if` |
| **Absent** | `discard`, `deriv_rtx/rty`, `oDepth`, UAVs, indexable temps, the immediate constant buffer, double, min-precision, geometry or tessellation stages |

**Declarations:**

| Item | Finding |
|---|---|
| Global flags | `refactoringAllowed` only (no forced early depth) |
| Constant buffers | One per shader, `$Globals` at `cb0`, in 34 blobs. Sizes 1–17 rows for pixel shaders, 182 for the vertex shaders. RDEF gives each variable's name, byte offset, size, element count and a used flag. Dynamic row indexing (`cb0[r1.x]`) only in the two blur loops |
| Resources | 59 `Texture2D`, all float4 return; slots t0–t3 |
| Samplers | 59, all mode default (no comparison); slots s0–s3. Filter and address state is set by engine code, not by the blob |
| Pixel inputs | All `linear` (perspective, centre); none centroid, sample or flat. Semantics `COLOR0/1` (v1, v2) and `TEXCOORD0..7` (v3..v10). `SV_POSITION` is declared but **no pixel shader reads it** |
| Pixel outputs | `SV_Target0` only, float4 |
| Vertex shaders (2) | inputs v0..v3; `SV_Position` plus `o1..o10` |

**Awkward for naga / WGSL, and how the prototype deals with each:**

| Item | Treatment | Result |
|---|---|---|
| Untyped registers (an integer counter and floats in one register) | Every temp is `vec4<u32>`; each op bit-casts its sources to the type it defines and stores bits | Exact; no float-NaN canonicalisation of integer patterns |
| Write masks (WGSL cannot assign `v.xy = …`) | One temp, then lane-by-lane assignment | — |
| `sample` inside `loop` / `if` | `textureSample` as is | naga's uniformity analysis accepted all three: a counter loop and a cbuffer-only branch `[measured]` |
| Dynamic cbuffer row | `cb0.v[u32(i32(base) + bitcast<i32>(r.x))]` in `var<uniform>` | Accepted |
| `_sat`, `min`/`max` with NaN, denormal flush | `clamp` and `min`/`max`; NaN and denormal rules **not** emulated | No difference seen on these inputs; D3D's NaN-to-0 saturate is a known gap `[inferred]` |
| An entry point with no varyings (`out = c0`) | Adds an unused `@builtin(position)` | Fixed after the first run (5 blobs) |
| Linking | Locations by **semantic**: `COLOR n` → 1 + n, `TEXCOORD n` → 3 + n; bindings cb n → n, t n → 16 + n, s n → 32 + n | Equals the registers here; Baboon's kit vertex stages must use the same map |

---

## 3. Routes compared

| Route | Effort | Covers §2 | Run-time cost | Risk |
|---|---|---|---|---|
| **(a) Native Rust DXBC → WGSL text → naga** | Prototype: about 1,080 lines (decoder + emitter), written and debugged this session. Production about 2,000–2,500 lines with the manifest, Baboon's binding / packing conventions and tests `[inferred]` | **All 51** (51 / 51 validate and build pipelines). The decoder also accepts a wider SM4 ALU set (bitwise ops, shifts, `itof`, `sincos`, `discard`, derivatives, `sample_l/b`) that these blobs do not use; anything else is refused by opcode number | Translation median **31 µs**, max 179 µs; 2.0 ms for all 51. Decode + translate + naga + module + Metal pipeline: median 41 ms, 1.95 s for all 51, almost all of it Metal's compile `[measured]` | Low. The 51 are fixed and known; a new build that adds an op fails loudly and falls back. Emitting naga IR directly instead of WGSL text would save only the parse |
| **(b) vkd3d-shader via FFI, then naga's SPIR-V front end** | vkd3d 2.2: `tpf.c` 4.6k, `ir.c` 16.4k, `spirv.c` 10.9k lines (plus `glsl.c` 3k, `msl.c` 2.5k, and the HLSL front end, which is always built) `[read: tarball]`. The build needs autotools, Vulkan headers (≥ 1.3.228) and **Bison ≥ 3**. On this Mac it stopped at `preproc.y: invalid directive %code` under macOS's Bison 2.3 `[measured]`. It would also need Windows and Linux builds and a C FFI with descriptor-mapping structures | All of SM4/5 and more | A C library call per shader, then naga `spv-in` | **LGPL-2.1+** `[read: LICENSE]`: ship it as a separately replaceable dynamic library on three platforms, or give users the means to relink. naga's SPIR-V front end has not been tried on vkd3d's output (not run: the build failed). vkd3d also has GLSL and MSL targets (MSL since 1.14), but those bypass naga, and Baboon's wgpu path is built on naga |
| **(c) DXVK's DXBC compiler, or a newer standalone one** | DXVK's `dxbc` compiler (zlib licence) is woven into DXVK's own SPIR-V builder and D3D11 binding model `[inferred]`. doitsujin's newer standalone `dxbc-spirv` ("IR and translation library for older D3D shader models", MIT per an index; it lowers to **SPIR-V 1.6 with the Vulkan memory model**) `[web]`. Unity's HLSLcc (DXBC → GLSL / MSL, MIT, last pushed July 2024) `[web]` | All | C++ build in Baboon on three platforms | SPIR-V 1.6 / Vulkan memory model through naga `spv-in` is untested and a likely mismatch `[inferred]`. HLSLcc is unmaintained, and its GLSL would still go through naga's GLSL front end (3-wgpu-proof b3, b4) |
| **(d1) Hand-written WGSL, checked against the blobs** | Status quo, plus the checking harness from §5 | The formulas in 3-h2 | None | Each stand-in is only as right as its transcription; but the §5 interpreter could check any hand-written shader against the user's blob at test time |
| (d2) Ship pre-translated WGSL | Trivial | All | None | **Ruled out** by the owner's rule: it ships text derived from Bungie-compiled code |

(a) is the only route that is small, permissive, cross-platform, and already proven end to end on the real blobs.

Note on today's stand-in, the reason for the question `[read: src/app/model_preview/h2/shaders/bloom.frag]`. Today's bloom thresholds one tap where the game averages four diagonal taps. It blurs with a 9-tap separable Gaussian where the game uses four passes of a 4-tap diagonal box whose spread grows ×1.25 per pass, with alpha ×1.4. And it writes alpha 1 where the game writes 0. The converted blobs carry the game's version by construction.

---

## 4. Run-time sourcing

**Which files hold them.** Every file in `~/Halo/halo2_mcc` that could hold code was scanned for the magic `DXBC`, a sane size field and a valid container checksum. That is every `.exe`; the IDA databases and `H2EK.7z` were not scanned. It was done twice: by `py/dxbcscan.py`, and by the prototype's `scan`, which takes 10 ms for one executable `[measured]`.

| File | Containers (all valid) | Unique | Same 51? |
|---|---|---|---|
| `halo2_tag_test.exe` | 113 | 51 | yes |
| `sapien.exe` | 113 | 51 | yes |
| `tool.exe` | 113 | 51 | yes |
| `halo2_mcc_tool.exe` | 113 | 51 | yes |
| `halo2_mcc_guerilla.exe` | 113 | 51 | yes |
| `tool_fast.exe` | 50 | 46 | a subset: the 5 decal blobs are missing |
| `~/Halo/halo2amp_mcc/sapien.exe` (H2A MP) | 0 | — | another renderer |

- **The game binary:** not on this machine. `find / -iname halo2.dll` returned nothing, and no MCC game install is under `~/Halo`. So whether the retail game embeds the same 51 is **unchecked**.
- **Kit users:** every Baboon user with the Halo 2 kit has five executables carrying the full set.

**Identifying each one without addresses.**
1. **Scan** the chosen executable (prefer `halo2_tag_test.exe`, then `sapien.exe`, then `tool.exe`) for containers. Accept only those whose container checksum (bytes 4–20, the MD5-variant over bytes 20..end) verifies. Cache the result by file size and modification time.
2. **Match** each container's checksum (or its SHA-256) against a manifest of 51 entries: checksum → role, e.g. `fog.atmospheric`, `bloom.threshold`, `decal.multiply`. The manifest holds hashes and role names only, no Bungie code.
3. **Bind constants by RDEF name and offset**, not by register: `fog_atmospheric_color` at +0, `filter_kernel[4]` at +0, `tex_size` at +16, `gamma_bright` at +0. A rebuild that moves a variable still gets the right value.
4. **On a miss** (a new build), fall back to a structural match, then to the hand-written stand-in, and log it. How far structure alone gets `[measured]`:
   - RDEF names + used flags + element counts: 36 groups for 51 blobs. The ambiguous groups are the cbuffer-less ones: decals, copy, constant colours, motion sensor, the two vertex shaders, patchy 6 / 7.
   - Adding declarations and the opcode sequence: 48 groups. The remaining ambiguity is between blobs that differ only in operands (`d69b20` loading vs `d76ff0` decal max; the three constant-colour shaders).
   - So the checksum is the identity. Structure is a sanity check for roles that have unique constant names (fog, bloom, gamma, depth of field), and a diagnostic for the rest.

Structural fingerprints that collide even with names `[measured]`:
- 9 name-only fingerprints cover 27 of the 51 hashes.
- Example: `filter_kernel@0` covers both blurs, because the element count (4 against 16) is not part of the name-only fingerprint.

---

## 5. Proof

**Pipeline acceptance** `[measured]`, `proof/wgsl/translate.json`. For all **51 of 51** blobs:
- the decode succeeds;
- WGSL is emitted;
- the naga 30.0.0 WGSL front end and validator (`ValidationFlags::all()`) accept it;
- naga's SPIR-V and HLSL writers succeed;
- wgpu 30.0.0 creates the module and builds a **Metal render pipeline**. Each of the 49 pixel shaders is paired with a generated vertex stage; each of the 2 vertex shaders with a generated fragment stage, and Float32x4 vertex buffers on its declared inputs.

**Meaning, against an independent interpreter** (`proof/py/interp.py`, `proof/interp-report.json`).
- **The interpreter.** Pure Python. It reads `sm4dis.py`'s text listings, which come from a decoder written last session and share no code with the Rust decoder. It runs every pixel with each result rounded to float32, including bilinear or nearest sampling with clamp-to-edge.
- **Inputs, per pixel shader.** Two seeded input sets:
  - constants uniform in [−1, 1.5] (both branches of `lt` covered);
  - each texture 8×8 RGBA8 with bytes 1–255;
  - each varying affine in screen (u, v) with random coefficients, so UVs run about −1.3 to 2.3 and exercise the clamping.
- **Runs.** Each input set drawn with **nearest** and with **linear** filtering, to 32×32 `Rgba32Float`, and read back. In all: 49 shaders × 2 × 2 = **196 runs of 1,024 pixels**.

| Result | Runs |
|---|---|
| Within tolerance (nearest: 1e-4 relative, absolute below 1; linear: 2e-2) | **192 of 196** |
| Largest error under nearest, the 47 other shaders | 5.0e-6 (relative 3.3e-6, `d71af0`); most are 0 to 2.4e-7 |
| Largest error under linear | 1.8e-2 (fog 0 on random data); typically 1e-3 to 5e-3, consistent with the GPU's bilinear weights being quantised to about 1/256 `[inferred]` |
| `d68d20` (default depth-as-colour shader): 3 runs over | Only the **third depth digit** (`frac(floor(d·2²⁴)/256)`), in 1/256 steps or a wrap, plus twice the second digit. That digit reads float32 bits below the interpolant's and the divide's last-ulp agreement, so it is noise by construction. The game stores it in 8-bit UNORM (3-h2 §1.5); D3D on another GPU would not reproduce it either `[inferred]` |
| `d71af0` (UI, linear): 1 run, 2 pixels | The shader branches on `0.5 < r1.y`. At those two pixels the interpreter's `r1.y` is 0.49999 and 0.50040 `[measured]`: filter rounding flips the branch |

**Meaning, against the engine-decoded formulas** (`proof/py/formulas.py`, `proof/formula-report.json`).
- **The formulas.** Written from 3-h2-carryover's text, not from bytecode, with their own sampler:

| Shader | Source |
|---|---|
| Bloom threshold `d83a58` | §3.2 step 1 |
| 4-tap blur `d83010` | step 4 |
| Composite `d84128` | step 5, rgb only; the document gives no alpha, and the blob writes 0 |
| Gamma `d64c40` | §3.3 |
| Atmospheric fog `d780f0` | §1.2 row 0 |
| Decals `d76c30` (lit alpha-blend) and `d77398` (multiply) | §8.4 |

- **Constants: the engine's.**

| Shader | Values |
|---|---|
| Threshold | `c0 = (F = 1, 0, 0.125, threshold)`, with threshold 0.6 (the override range) so that the bright branch fires on 64–995 of 1,024 pixels per run, and tap offsets `c1 = (0.028, 0.05)` |
| Blur | rows `(±0.078, ±0.078, 0.25, 0.7)`, i.e. spread 1.25 on an 8-texel source |
| Composite | `c0 = (0.375, 0.375, 0.375, 1)`, `c1.x = 1` |
| Gamma | `(0.714, 0.1)`, a real menu gamma and brightness |
| Fog | colours in [0.1, 0.8] |
| Decal | `decal_scalar` 0.5 |

- **Runs.** 4 seeds × 2 filters × 7 shaders = **56 runs**, 57,344 pixels.

| Result | Value |
|---|---|
| Pixels over tolerance (nearest 1e-5, linear 2e-2) | **0** in all 56 runs |
| Largest error, nearest | 3.1e-7 relative |
| Largest error, linear | 4.4e-3 |
| Interpreter on the same 56 runs | 56 of 56 within tolerance |

So on these inputs the converted bloom chain, gamma, fog and decals compute what the engine reading says they compute, and also what the bytecode says.

**Not compared:**
- the two vertex shaders' outputs (compiled only);
- non-uniform branches (none exist in these blobs);
- NaN, infinity and denormal inputs;
- real game frames.

---

## 6. Still open, and what would settle each

| # | Open | What settles it |
|---|---|---|
| 1 | Windows (D3D12, through naga's HLSL and DXC) and Linux (Vulkan, SPIR-V): only the writers ran here | Run `proto translate` (plus `run` and `interp.py`) on the hosted runners or a Windows machine; the crate builds anywhere wgpu does |
| 2 | Whether the retail game's `halo2.dll` carries the same 51 | Scan an MCC install with `proto scan`; not needed for kit users |
| 3 | Behaviour after an MCC patch that recompiles a blob | The manifest misses, the stand-in stays and a log line names the role; re-run `scan`, review, and add the new checksum |
| 4 | vkd3d as a cross-check, and naga `spv-in` on its output | Build with Bison ≥ 3 (for example a local Bison 3 build under `h2-dxbc/vkd3d/`), run `vkd3d-compiler -b dxbc-tpf -x spirv-binary` on the 51, and feed naga. Only worth doing if (a) is ever doubted |
| 5 | Vertex shader semantics (`d8bfc0`, `d8c808`) | Not needed for the preview; if wanted, draw points with a pass-through fragment stage and compare with the interpreter extended to vertex inputs |
| 6 | D3D rules not emulated: saturate of NaN = 0, `min`/`max` with NaN, denormal flush | Add a WGSL helper for `_sat` (`select(clamp(x), 0, x != x)`) if a scene ever shows NaN; none of the 51 should produce one on finite inputs |
| 7 | State outside the blobs: sampler filter / address per stage, blend, depth, targets | Already in 3-h2 §1.7, §3.2, §8.4; the translator supplies shaders only |
| 8 | Lens flares, weather and widgets: how they are driven (tags, vertex data, constants) | Not read; translating their shaders is now free, but feeding them is not |
| 9 | Picture parity with the game | A captured frame of a known level on Windows against the preview |
